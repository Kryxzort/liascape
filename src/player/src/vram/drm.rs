//! The DRM VRAM probe (`docs/player/modules/scene-gpu-budget.md` § Measuring VRAM): AMD's
//! `mem_info_vram_{total,used}` sysfs; Intel's memory-region query ioctl on the card's render node
//! (xe `DRM_XE_DEVICE_QUERY_MEM_REGIONS`, i915 `DRM_I915_QUERY_MEMORY_REGIONS` — neither driver has a
//! sysfs total); per process `/proc/<pid>/fdinfo` (DRM client stats).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::{Probe, Sample};

const MIB: f64 = 1024.0 * 1024.0;

/// One memory region from an Intel driver's region query.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MemRegion {
    /// Device-local memory (VRAM), not system RAM.
    pub vram: bool,
    pub total: u64,
    /// Bytes in use; `None` when the driver won't tell this process. i915 reports a region as all
    /// free without CAP_PERFMON, and a device with a display never has 0 VRAM in use, so 0 reads
    /// as unknown on both drivers.
    pub used: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IntelDriver {
    Xe,
    I915,
}

impl IntelDriver {
    fn name(self) -> &'static str {
        match self {
            IntelDriver::Xe => "xe",
            IntelDriver::I915 => "i915",
        }
    }
}

/// Asks the driver for its memory regions: an open render node in the player, a fake in tests.
pub type RegionQuery = Box<dyn FnMut() -> Result<Vec<MemRegion>, String> + Send>;

enum Kind {
    Amd { device: PathBuf },
    Intel { query: RegionQuery, pdev: String },
}

/// The DRM card with the most VRAM: its totals, plus `fdinfo` per process.
pub struct DrmProbe {
    kind: Kind,
    proc_root: PathBuf,
}

impl DrmProbe {
    /// The card with the most VRAM, or why there is none. An integrated Intel GPU has no VRAM (its
    /// graphics memory is system RAM), so it gives no total and neither VRAM rule acts on it.
    pub fn find() -> Result<DrmProbe, String> {
        DrmProbe::find_in(
            Path::new("/sys/class/drm"),
            Path::new("/proc"),
            &ioctl::open,
        )
    }

    /// [`DrmProbe::find`] over a `/sys/class/drm` and `/proc` tree, with `open` making an Intel
    /// card's region query from its render node.
    pub fn find_in(
        drm: &Path,
        proc_root: &Path,
        open: &dyn Fn(&Path, IntelDriver) -> Option<RegionQuery>,
    ) -> Result<DrmProbe, String> {
        let mut names: Vec<String> = std::fs::read_dir(drm)
            .map_err(|e| format!("{}: {e}", drm.display()))?
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("card") && !n.contains('-'))
            .collect();
        names.sort();
        let mut best: Option<(u64, Kind)> = None;
        let mut integrated = None;
        for name in names {
            let dev = drm.join(name).join("device");
            let (total, kind) = if let Some(t) = read_u64(&dev.join("mem_info_vram_total")) {
                (t, Kind::Amd { device: dev })
            } else {
                let driver = match link_name(&dev.join("driver")).as_deref() {
                    Some("xe") => IntelDriver::Xe,
                    Some("i915") => IntelDriver::I915,
                    _ => continue,
                };
                let (Some(node), Some(pdev)) = (render_node(&dev), link_target_name(&dev)) else {
                    continue;
                };
                let Some(mut query) = open(&node, driver) else {
                    continue;
                };
                let Ok(regions) = query() else {
                    continue;
                };
                let total: u64 = regions.iter().filter(|r| r.vram).map(|r| r.total).sum();
                if total == 0 {
                    integrated = Some(driver);
                    continue;
                }
                (total, Kind::Intel { query, pdev })
            };
            if best.as_ref().is_none_or(|(b, _)| total > *b) {
                best = Some((total, kind));
            }
        }
        match (best, integrated) {
            (Some((_, kind)), _) => Ok(DrmProbe {
                kind,
                proc_root: proc_root.to_path_buf(),
            }),
            (None, Some(d)) => Err(format!(
                "integrated Intel GPU ({}): its graphics memory is shared system RAM, no VRAM total",
                d.name()
            )),
            (None, None) => {
                Err("no AMD mem_info_vram_* or Intel VRAM region in /sys/class/drm".into())
            }
        }
    }
}

fn read_u64(p: &Path) -> Option<u64> {
    std::fs::read_to_string(p).ok()?.trim().parse().ok()
}

/// The last component of where a symlink points (`device/driver` → `xe`).
fn link_name(p: &Path) -> Option<String> {
    Some(
        std::fs::read_link(p)
            .ok()?
            .file_name()?
            .to_string_lossy()
            .into_owned(),
    )
}

/// The card's PCI address (`device` resolves to `…/0000:03:00.0`), what fdinfo's `drm-pdev` names.
fn link_target_name(dev: &Path) -> Option<String> {
    Some(
        std::fs::canonicalize(dev)
            .ok()?
            .file_name()?
            .to_string_lossy()
            .into_owned(),
    )
}

/// The card's render node (`device/drm/renderD128` → `/dev/dri/renderD128`).
fn render_node(dev: &Path) -> Option<PathBuf> {
    std::fs::read_dir(dev.join("drm"))
        .ok()?
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .find(|n| n.starts_with("renderD"))
        .map(|n| Path::new("/dev/dri").join(n))
}

impl Probe for DrmProbe {
    fn name(&self) -> &'static str {
        "drm"
    }
    fn sample(&mut self, pids: &[u32]) -> Result<Sample, String> {
        let (total, used) = match &mut self.kind {
            Kind::Amd { device } => (
                read_u64(&device.join("mem_info_vram_total"))
                    .ok_or("mem_info_vram_total unreadable")? as f64
                    / MIB,
                read_u64(&device.join("mem_info_vram_used"))
                    .ok_or("mem_info_vram_used unreadable")? as f64
                    / MIB,
            ),
            Kind::Intel { query, pdev } => {
                let vram: Vec<MemRegion> = query()?.into_iter().filter(|r| r.vram).collect();
                let total = vram.iter().map(|r| r.total).sum::<u64>();
                if total == 0 {
                    return Err("the Intel GPU reports no VRAM region".into());
                }
                let used = match vram.iter().map(|r| r.used).sum::<Option<u64>>() {
                    Some(u) => u as f64 / MIB,
                    None => device_used_mib(&self.proc_root, pdev),
                };
                (total as f64 / MIB, used)
            }
        };
        let procs = pids
            .iter()
            .filter_map(|&p| fdinfo_vram_mib_in(&self.proc_root, p).map(|m| (p, m)))
            .collect();
        Ok(Sample {
            total_mib: total,
            free_mib: (total - used).max(0.0),
            procs: Some(procs),
        })
    }
}

/// The device's VRAM in use as the sum of every DRM client on it this process can read (each
/// counted once), for a driver that won't tell an unprivileged process. Other users' clients
/// (a root Xorg) and the kernel's own allocations are missing, so it reads low, never high.
fn device_used_mib(proc_root: &Path, pdev: &str) -> f64 {
    let mut clients: BTreeMap<String, f64> = BTreeMap::new();
    let Ok(procs) = std::fs::read_dir(proc_root) else {
        return 0.0;
    };
    for p in procs.flatten() {
        if !p
            .file_name()
            .to_string_lossy()
            .bytes()
            .all(|b| b.is_ascii_digit())
        {
            continue;
        }
        let Ok(fds) = std::fs::read_dir(p.path().join("fd")) else {
            continue;
        };
        for fd in fds.flatten() {
            // only fds on a DRM node: reading every fdinfo of every process costs far more
            if !std::fs::read_link(fd.path()).is_ok_and(|t| t.starts_with("/dev/dri")) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(p.path().join("fdinfo").join(fd.file_name()))
            else {
                continue;
            };
            if fdinfo_value(&text, "drm-pdev") != Some(pdev) {
                continue;
            }
            if let Some((client, mib)) = parse_fdinfo(&text) {
                let c = clients.entry(client).or_insert(0.0);
                *c = c.max(mib);
            }
        }
    }
    clients.values().sum()
}

fn fdinfo_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines()
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.trim() == key)
        .map(|(_, v)| v.trim())
}

/// A process's VRAM from `/proc/<pid>/fdinfo/*` (DRM client stats: `drm-memory-vram` on amdgpu,
/// `drm-total-local0`/`drm-resident-*` on i915/xe, …), each DRM client counted once.
pub fn fdinfo_vram_mib(pid: u32) -> Option<f64> {
    fdinfo_vram_mib_in(Path::new("/proc"), pid)
}

fn fdinfo_vram_mib_in(proc_root: &Path, pid: u32) -> Option<f64> {
    let dir = std::fs::read_dir(proc_root.join(pid.to_string()).join("fdinfo")).ok()?;
    let mut clients: BTreeMap<String, f64> = BTreeMap::new();
    for e in dir.flatten() {
        let Ok(text) = std::fs::read_to_string(e.path()) else {
            continue;
        };
        if let Some((client, mib)) = parse_fdinfo(&text) {
            let c = clients.entry(client).or_insert(0.0);
            *c = c.max(mib);
        }
    }
    (!clients.is_empty()).then(|| clients.values().sum())
}

/// One fdinfo file → `(drm-client-id, VRAM MiB)`, or `None` if it isn't a DRM client. Per
/// region (a key's last `-` part: `vram`, `vram0`, `local0`…) the resident number wins over the
/// legacy `drm-memory-` one, which wins over `drm-total-`; regions summed.
pub fn parse_fdinfo(text: &str) -> Option<(String, f64)> {
    let mut client = None;
    // region → (rank, MiB)
    let mut regions: BTreeMap<String, (u8, f64)> = BTreeMap::new();
    for line in text.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let (k, v) = (k.trim(), v.trim());
        if k == "drm-client-id" {
            client = Some(v.to_string());
            continue;
        }
        let (rank, region) = if let Some(r) = k.strip_prefix("drm-resident-") {
            (3, r)
        } else if let Some(r) = k.strip_prefix("drm-memory-") {
            (2, r)
        } else if let Some(r) = k.strip_prefix("drm-total-") {
            (1, r)
        } else {
            continue;
        };
        if !(region.starts_with("vram") || region.starts_with("local")) {
            continue;
        }
        let mut it = v.split_whitespace();
        let Some(n) = it.next().and_then(|n| n.parse::<f64>().ok()) else {
            continue;
        };
        let mib = match it.next().unwrap_or("") {
            "KiB" => n / 1024.0,
            "MiB" => n,
            "GiB" => n * 1024.0,
            _ => n / (1024.0 * 1024.0), // bytes
        };
        let e = regions.entry(region.to_string()).or_insert((0, 0.0));
        if rank > e.0 {
            *e = (rank, mib);
        }
    }
    let client = client?;
    Some((client, regions.values().map(|(_, m)| m).sum()))
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}
fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}
fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// Both drivers' region records are 88 bytes: class at 0, the size at 8, used / unallocated at 16.
const REGION_LEN: usize = 88;
/// `DRM_XE_MEM_REGION_CLASS_VRAM` and `I915_MEMORY_CLASS_DEVICE`.
const CLASS_VRAM: u16 = 1;

/// xe's `struct drm_xe_query_mem_regions`: `{u32 num_mem_regions, u32 pad}`, then each
/// `drm_xe_mem_region {u16 mem_class, u16 instance, u32 min_page_size, u64 total_size, u64 used, …}`.
fn parse_xe_regions(b: &[u8]) -> Option<Vec<MemRegion>> {
    let n = u32_at(b, 0)? as usize;
    (0..n)
        .map(|i| {
            let at = 8 + i * REGION_LEN;
            b.get(at..at + REGION_LEN)?;
            Some(MemRegion {
                vram: u16_at(b, at)? == CLASS_VRAM,
                total: u64_at(b, at + 8)?,
                used: Some(u64_at(b, at + 16)?).filter(|&u| u > 0),
            })
        })
        .collect()
}

/// i915's `struct drm_i915_query_memory_regions`: `{u32 num_regions, u32 rsvd[3]}`, then each
/// `drm_i915_memory_region_info {u16 class, u16 instance, u32 rsvd0, u64 probed_size,
/// u64 unallocated_size, …}`; unallocated equals probed without CAP_PERFMON (unknown).
fn parse_i915_regions(b: &[u8]) -> Option<Vec<MemRegion>> {
    let n = u32_at(b, 0)? as usize;
    (0..n)
        .map(|i| {
            let at = 16 + i * REGION_LEN;
            b.get(at..at + REGION_LEN)?;
            let total = u64_at(b, at + 8)?;
            Some(MemRegion {
                vram: u16_at(b, at)? == CLASS_VRAM,
                total,
                used: Some(total.saturating_sub(u64_at(b, at + 16)?)).filter(|&u| u > 0),
            })
        })
        .collect()
}

/// The region query ioctls (`include/uapi/drm/xe_drm.h`, `i915_drm.h`).
mod ioctl {
    use std::fs::File;
    use std::os::fd::AsRawFd;
    use std::path::Path;

    use super::{IntelDriver, RegionQuery, parse_i915_regions, parse_xe_regions};

    const fn iowr(nr: u64, size: usize) -> u64 {
        (3 << 30) | ((size as u64) << 16) | ((b'd' as u64) << 8) | nr
    }
    const DRM_COMMAND_BASE: u64 = 0x40;

    #[repr(C)]
    struct XeDeviceQuery {
        extensions: u64,
        query: u32,
        size: u32,
        data: u64,
        reserved: [u64; 2],
    }
    pub(super) const XE_DEVICE_QUERY: u64 = iowr(DRM_COMMAND_BASE, size_of::<XeDeviceQuery>());
    const XE_QUERY_MEM_REGIONS: u32 = 1;

    #[repr(C)]
    struct I915QueryItem {
        query_id: u64,
        length: i32,
        flags: u32,
        data_ptr: u64,
    }
    #[repr(C)]
    struct I915Query {
        num_items: u32,
        flags: u32,
        items_ptr: u64,
    }
    pub(super) const I915_QUERY: u64 = iowr(DRM_COMMAND_BASE + 0x39, size_of::<I915Query>());
    const I915_QUERY_MEMORY_REGIONS: u64 = 4;

    /// The region query on `node`, kept open for every sample.
    pub fn open(node: &Path, driver: IntelDriver) -> Option<RegionQuery> {
        let f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(node)
            .ok()?;
        Some(Box::new(move || match driver {
            IntelDriver::Xe => xe(&f),
            IntelDriver::I915 => i915(&f),
        }))
    }

    fn call<T>(f: &File, req: u64, arg: &mut T) -> Result<(), String> {
        loop {
            // SAFETY: `arg` is the `#[repr(C)]` struct `req` encodes; the kernel writes only
            // within it and the buffer its pointer field names, which the caller sized.
            let r = unsafe { libc::ioctl(f.as_raw_fd(), req as _, arg as *mut T) };
            if r == 0 {
                return Ok(());
            }
            let e = std::io::Error::last_os_error();
            if !matches!(e.raw_os_error(), Some(libc::EINTR | libc::EAGAIN)) {
                return Err(format!("memory region query: {e}"));
            }
        }
    }

    fn xe(f: &File) -> Result<Vec<super::MemRegion>, String> {
        let mut q = XeDeviceQuery {
            extensions: 0,
            query: XE_QUERY_MEM_REGIONS,
            size: 0,
            data: 0,
            reserved: [0; 2],
        };
        call(f, XE_DEVICE_QUERY, &mut q)?; // size 0: the kernel says how big
        let mut buf = vec![0u8; q.size as usize];
        q.data = buf.as_mut_ptr() as u64;
        call(f, XE_DEVICE_QUERY, &mut q)?;
        parse_xe_regions(&buf).ok_or_else(|| "xe memory regions: short reply".into())
    }

    fn i915(f: &File) -> Result<Vec<super::MemRegion>, String> {
        let mut item = I915QueryItem {
            query_id: I915_QUERY_MEMORY_REGIONS,
            length: 0,
            flags: 0,
            data_ptr: 0,
        };
        let mut q = I915Query {
            num_items: 1,
            flags: 0,
            items_ptr: &raw mut item as u64,
        };
        call(f, I915_QUERY, &mut q)?; // length 0: the kernel says how big
        if item.length <= 0 {
            return Err(format!("i915 memory regions: {}", item.length));
        }
        let mut buf = vec![0u8; item.length as usize];
        item.data_ptr = buf.as_mut_ptr() as u64;
        call(f, I915_QUERY, &mut q)?;
        if item.length <= 0 {
            return Err(format!("i915 memory regions: {}", item.length));
        }
        parse_i915_regions(&buf).ok_or_else(|| "i915 memory regions: short reply".into())
    }
}

#[cfg(test)]
mod tests {
    use super::super::{LowVram, Timing};
    use super::*;
    use std::fs::{create_dir_all, write};
    use std::os::unix::fs::symlink;
    use std::time::Duration;

    const GIB: u64 = 1 << 30;

    fn tree(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vram-drm-{name}"));
        let _ = std::fs::remove_dir_all(&d);
        create_dir_all(d.join("class")).unwrap();
        create_dir_all(d.join("proc")).unwrap();
        d
    }

    /// A fake `/sys/class/drm/cardN` (plus a connector entry the probe skips): `device` links to
    /// `devices/<pdev>`, which carries the driver link and the render node, as sysfs lays them out.
    fn card(root: &Path, n: u32, pdev: &str, driver: &str) -> PathBuf {
        let dev = root.join("devices").join(pdev);
        create_dir_all(dev.join("drm").join(format!("renderD{}", 128 + n))).unwrap();
        create_dir_all(root.join("drivers").join(driver)).unwrap();
        symlink(root.join("drivers").join(driver), dev.join("driver")).unwrap();
        let c = root.join("class").join(format!("card{n}"));
        create_dir_all(&c).unwrap();
        symlink(&dev, c.join("device")).unwrap();
        create_dir_all(root.join("class").join(format!("card{n}-DP-1"))).unwrap();
        dev
    }

    /// A fake `/proc/<pid>` holding one fd on a render node, with `fdinfo` text.
    fn client(root: &Path, pid: u32, fd: u32, fdinfo: &str) {
        let p = root.join("proc").join(pid.to_string());
        create_dir_all(p.join("fd")).unwrap();
        create_dir_all(p.join("fdinfo")).unwrap();
        symlink("/dev/dri/renderD128", p.join("fd").join(fd.to_string())).unwrap();
        write(p.join("fdinfo").join(fd.to_string()), fdinfo).unwrap();
    }

    /// A region query that answers `regions` for `driver` (and fails the test for any other).
    fn fake(
        driver: IntelDriver,
        regions: Vec<MemRegion>,
    ) -> impl Fn(&Path, IntelDriver) -> Option<RegionQuery> {
        move |node, d| {
            assert!(node.starts_with("/dev/dri"), "{}", node.display());
            assert_eq!(d, driver, "the card's own driver");
            let r = regions.clone();
            Some(Box::new(move || Ok(r.clone())))
        }
    }

    fn sys(total: u64, used: u64) -> MemRegion {
        MemRegion {
            vram: false,
            total,
            used: Some(used),
        }
    }

    #[test]
    fn ioctl_numbers_match_the_kernel_headers() {
        // DRM_IOWR(DRM_COMMAND_BASE + nr, struct): xe_drm.h / i915_drm.h
        assert_eq!(ioctl::XE_DEVICE_QUERY, 0xc028_6440);
        assert_eq!(ioctl::I915_QUERY, 0xc010_6479);
    }

    #[test]
    fn region_queries_decode() {
        // xe: {u32 num, u32 pad} then 88-byte drm_xe_mem_region {u16 class, u16 instance,
        // u32 min_page_size, u64 total_size, u64 used, …}
        let mut xe = vec![0u8; 8 + 2 * 88];
        xe[0] = 2;
        let r1 = 8 + 88;
        xe[r1] = 1; // DRM_XE_MEM_REGION_CLASS_VRAM
        xe[r1 + 8..r1 + 16].copy_from_slice(&(16 * GIB).to_le_bytes());
        xe[r1 + 16..r1 + 24].copy_from_slice(&(4 * GIB).to_le_bytes());
        let got = parse_xe_regions(&xe).unwrap();
        assert_eq!(
            got[1],
            MemRegion {
                vram: true,
                total: 16 * GIB,
                used: Some(4 * GIB)
            }
        );
        assert!(!got[0].vram);
        // i915: {u32 num, u32 rsvd[3]} then 88-byte drm_i915_memory_region_info {u16 class,
        // u16 instance, u32 rsvd0, u64 probed_size, u64 unallocated_size, …}
        let mut i9 = vec![0u8; 16 + 88];
        i9[0] = 1;
        i9[16] = 1; // I915_MEMORY_CLASS_DEVICE
        i9[24..32].copy_from_slice(&(8 * GIB).to_le_bytes());
        i9[32..40].copy_from_slice(&(6 * GIB).to_le_bytes());
        let got = parse_i915_regions(&i9).unwrap();
        assert_eq!(
            got[0],
            MemRegion {
                vram: true,
                total: 8 * GIB,
                used: Some(2 * GIB)
            }
        );
        // without CAP_PERFMON i915 reports unallocated = probed: unknown, not empty
        i9[32..40].copy_from_slice(&(8 * GIB).to_le_bytes());
        assert_eq!(parse_i915_regions(&i9).unwrap()[0].used, None);
        assert!(parse_xe_regions(&xe[..8 + 88]).is_none(), "truncated");
    }

    #[test]
    fn xe_dgpu_has_a_total_and_the_rules_act() {
        let t = tree("xe");
        card(&t, 0, "0000:03:00.0", "xe");
        let vram = MemRegion {
            vram: true,
            total: 16 * GIB,
            used: Some(15 * GIB + GIB / 2),
        };
        client(
            &t,
            77,
            5,
            "drm-driver:\txe\ndrm-client-id:\t9\ndrm-pdev:\t0000:03:00.0\n\
             drm-total-vram0:\t2097152 KiB\ndrm-resident-vram0:\t1048576 KiB\n",
        );
        let open = fake(IntelDriver::Xe, vec![sys(32 * GIB, GIB), vram]);
        let mut p = DrmProbe::find_in(&t.join("class"), &t.join("proc"), &open).expect("xe dGPU");
        let s = p.sample(&[77]).unwrap();
        assert_eq!((s.total_mib, s.free_mib), (16384.0, 512.0));
        assert_eq!(
            s.procs.unwrap().get(&77),
            Some(&1024.0),
            "the scene limit's per-process number"
        );
        // the low-VRAM rule engages on it (free 512 < 5 % of 16 GiB = 819)
        let mut low = LowVram::new(Timing::default());
        let hold = Timing::default().enter_hold;
        assert_eq!(
            low.observe(Duration::ZERO, s.total_mib, s.free_mib, Some(1024.0), true),
            None
        );
        assert!(
            low.observe(hold, s.total_mib, s.free_mib, Some(1024.0), true)
                .is_some()
        );
    }

    #[test]
    fn i915_dgpu_without_perfmon_counts_used_from_every_client() {
        let t = tree("i915");
        card(&t, 0, "0000:03:00.0", "i915");
        let vram = MemRegion {
            vram: true,
            total: 8 * GIB,
            used: None,
        };
        let on = |id: u32, mib: u32, pdev: &str| {
            format!(
                "drm-driver: i915\ndrm-client-id: {id}\ndrm-pdev: {pdev}\n\
                 drm-total-local0: {} KiB\ndrm-resident-local0: {} KiB\ndrm-resident-system0: 99 MiB\n",
                mib * 2048,
                mib * 1024
            )
        };
        client(&t, 10, 3, &on(1, 1024, "0000:03:00.0"));
        client(&t, 11, 4, &on(1, 1024, "0000:03:00.0")); // the same client's fd shared after a fork
        client(&t, 12, 3, &on(2, 512, "0000:03:00.0"));
        client(&t, 13, 3, &on(3, 2048, "0000:00:02.0")); // another GPU
        let open = fake(IntelDriver::I915, vec![sys(32 * GIB, 0), vram]);
        let mut p = DrmProbe::find_in(&t.join("class"), &t.join("proc"), &open).expect("i915 dGPU");
        let s = p.sample(&[12]).unwrap();
        assert_eq!((s.total_mib, s.free_mib), (8192.0, 8192.0 - 1536.0));
        assert_eq!(s.procs.unwrap().get(&12), Some(&512.0));
    }

    #[test]
    fn integrated_intel_is_an_explicit_unknown() {
        let t = tree("igpu");
        card(&t, 0, "0000:00:02.0", "i915");
        let open = fake(IntelDriver::I915, vec![sys(32 * GIB, GIB)]);
        let e = DrmProbe::find_in(&t.join("class"), &t.join("proc"), &open)
            .err()
            .expect("no total");
        assert!(e.contains("integrated Intel GPU"), "{e}");
    }

    #[test]
    fn amd_reads_its_sysfs_beside_an_intel_igpu() {
        let t = tree("amd");
        card(&t, 0, "0000:00:02.0", "i915");
        let dev = card(&t, 1, "0000:03:00.0", "amdgpu");
        write(dev.join("mem_info_vram_total"), (8 * GIB).to_string()).unwrap();
        write(dev.join("mem_info_vram_used"), (2 * GIB).to_string()).unwrap();
        let open = fake(IntelDriver::I915, vec![sys(32 * GIB, GIB)]);
        let mut p =
            DrmProbe::find_in(&t.join("class"), &t.join("proc"), &open).expect("the AMD card");
        let s = p.sample(&[]).unwrap();
        assert_eq!((s.total_mib, s.free_mib), (8192.0, 6144.0));
    }
}
