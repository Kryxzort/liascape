//! GPU frames between processes (`docs/player/spikes/dmabuf.md` §2, §9):
//! a texture exported once as a dmabuf (`EGL_MESA_image_dma_buf_export`), imported once on the
//! other side (`EGL_EXT_image_dma_buf_import_modifiers` + `glEGLImageTargetTexture2DOES`),
//! and `sync_file` fences both ways (`EGL_ANDROID_native_fence_sync`). Methods on [`Gfx`]
//! (in their own file rather than `egl.rs`). Every
//! entry point the extensions add is fetched by name once per process.

use std::ffi::c_void;
use std::os::fd::{FromRawFd, IntoRawFd, OwnedFd};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use glow::HasContext;
use khronos_egl as egl;
use serde::{Deserialize, Serialize};

use super::egl::{Gfx, GlKeepAlive};
use super::gl::Tex;

/// `DRM_FORMAT_ABGR8888` (`AB24`) — what a `GL_RGBA8` texture exports as.
pub const DRM_FORMAT_ABGR8888: u32 = u32::from_le_bytes(*b"AB24");

const GL_TEXTURE_2D_TARGET: egl::Enum = 0x30B1; // EGL_GL_TEXTURE_2D
const GL_TEXTURE_LEVEL: egl::Attrib = 0x30BC;
const LINUX_DMA_BUF: egl::Enum = 0x3270;
const LINUX_DRM_FOURCC: egl::Attrib = 0x3271;
const SYNC_NATIVE_FENCE: egl::Enum = 0x3144;
const SYNC_NATIVE_FENCE_FD: egl::Attrib = 0x3145;
const NO_NATIVE_FENCE_FD: egl::Attrib = -1isize as egl::Attrib;
/// Per plane: FD, OFFSET, PITCH, MODIFIER_LO, MODIFIER_HI.
const PLANE_ATTRS: [[egl::Attrib; 5]; 4] = [
    [0x3272, 0x3273, 0x3274, 0x3443, 0x3444],
    [0x3275, 0x3276, 0x3277, 0x3445, 0x3446],
    [0x3278, 0x3279, 0x327A, 0x3447, 0x3448],
    [0x3440, 0x3441, 0x3442, 0x3449, 0x344A],
];

/// One dmabuf plane's layout (its fd travels separately).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plane {
    pub offset: u32,
    pub stride: u32,
}

/// What an importer needs besides the fds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DmabufDesc {
    pub w: u32,
    pub h: u32,
    pub fourcc: u32,
    pub modifier: u64,
    pub planes: Vec<Plane>,
}

/// An `EGLImage`, destroyed on drop (no GL context needed for that).
pub struct EglImage {
    display: egl::Display,
    image: egl::Image,
}

impl EglImage {
    pub fn as_ptr(&self) -> *mut c_void {
        self.image.as_ptr()
    }
}

impl Drop for EglImage {
    fn drop(&mut self) {
        let _ = egl::Instance::new(egl::Static).destroy_image(self.display, self.image);
    }
}

/// A texture exported as a dmabuf: its layout, one fd per plane, and the `EGLImage` it was
/// exported through (kept for the texture's life, like the spike's producer).
pub struct Exported {
    pub desc: DmabufDesc,
    pub fds: Vec<OwnedFd>,
    pub image: EglImage,
}

/// A dmabuf imported as a sampleable `GL_TEXTURE_2D`. Owns the texture and the `EGLImage`;
/// the memory stays valid after the exporter dies (`docs/player/spikes/dmabuf.md` §6). Dropped on its own context.
pub struct ImportedTex {
    tex: Tex,
    image: Option<EglImage>,
    keep: GlKeepAlive,
}

impl ImportedTex {
    pub fn tex(&self) -> &Tex {
        &self.tex
    }
}

impl Drop for ImportedTex {
    fn drop(&mut self) {
        let guard = self.keep.make_current();
        if guard.is_current() {
            self.keep.delete_texture(&self.tex);
        }
        drop(guard);
        if let Some(image) = self.image.take() {
            free_image_off_thread(image);
        }
    }
}

/// An imported dmabuf's `EGLImage` on its way to [`free_image_off_thread`]'s thread.
struct DoomedImage(EglImage, u64);

// SAFETY: EGL 1.5 entry points are thread-safe (`eglDestroyImage` included), and an image
// handed over here is never touched by its old owner again: its texture sibling was deleted
// on the owner's context first, so nothing but this destroy names it any more.
unsafe impl Send for DoomedImage {}

/// How many images were handed to the `lia-egl-free` thread and not destroyed yet.
static IMAGES_PENDING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Destroy an imported dmabuf's `EGLImage` on one background thread
/// (`lia-egl-free`, started on first use, lives as long as the process), never on the
/// caller's. On NVIDIA `eglDestroyImage` of an import frees and unmaps the buffer's memory
/// through the kernel driver's resource manager, whose calls all take one **global** lock
/// (`rmapiLockAcquire`, an rwsem shared by every process on the GPU): while another process
/// allocates or frees (a game starting, another player's context going away) the destroy
/// sleeps on that lock, 0.2–1 ms per image, a dying scene's ring three to six images —
/// measured as off-CPU stacks of the loop thread (`perf` on `sched_switch`). The
/// texture itself is deleted on its own context first (cheap: the image still holds the
/// memory), so the free happens here. No context is needed. A thread that can't be started
/// leaves the destroy on the caller (the old behaviour). A destroy never races an
/// `eglTerminate` (both under the display lifecycle lock), and one queued before a terminate
/// is skipped (the terminate freed it).
pub fn free_image_off_thread(image: EglImage) {
    use std::sync::Mutex;
    use std::sync::atomic::Ordering;
    use std::sync::mpsc::{self, Sender};
    static TX: Mutex<Option<Sender<DoomedImage>>> = Mutex::new(None);
    let mut tx = TX.lock().unwrap_or_else(|e| e.into_inner());
    if tx.is_none() {
        let (t, rx) = mpsc::channel::<DoomedImage>();
        let started = std::thread::Builder::new()
            .name("lia-egl-free".into())
            .spawn(move || {
                while let Ok(DoomedImage(image, epoch)) = rx.recv() {
                    // A display terminated since the hand-over freed the image with it
                    // (and its handle may name another image now): never destroy it again.
                    let mut image = Some(image);
                    super::egl::while_display_unterminated(epoch, || drop(image.take()));
                    std::mem::forget(image);
                    IMAGES_PENDING.fetch_sub(1, Ordering::SeqCst);
                }
            })
            .is_ok();
        if started {
            *tx = Some(t);
        }
    }
    let Some(t) = tx.as_ref() else {
        return drop(image);
    };
    IMAGES_PENDING.fetch_add(1, Ordering::SeqCst);
    // The image's owner still holds its display (an `ImportedTex` keeps its `Gfx`): this
    // epoch is the display's own.
    let epoch = super::egl::display_epoch();
    if let Err(mpsc::SendError(DoomedImage(image, _))) = t.send(DoomedImage(image, epoch)) {
        IMAGES_PENDING.fetch_sub(1, Ordering::SeqCst);
        drop(image);
    }
}

/// Imported images handed to [`free_image_off_thread`] and not destroyed yet (probes, tests).
pub fn images_pending_free() -> usize {
    IMAGES_PENDING.load(std::sync::atomic::Ordering::SeqCst)
}

/// Where one import on `lia-egl-import` stands.
enum JobState {
    Queued,
    Landed(Result<SendImage, String>),
    /// Its [`PendingImport`] was dropped first (a stale slot, a teardown): the image was never
    /// made, or was destroyed (or handed to `lia-egl-free`) once it was.
    Cancelled,
    Taken,
}

/// An `EGLImage` moving between `lia-egl-import` and the loop.
struct SendImage(EglImage);

// SAFETY: EGL 1.5 entry points are thread-safe (the spec's "Multiple Threads"), an image is a
// display-level object no context owns, and this one moves through its job's mutex: one thread
// at a time ever touches it.
unsafe impl Send for SendImage {}

/// One import handed to `lia-egl-import`.
struct ImportReq {
    job: Arc<Mutex<JobState>>,
    wake: Arc<OwnedFd>,
    display: egl::Display,
    desc: DmabufDesc,
    fds: Vec<OwnedFd>,
    epoch: u64,
}

// SAFETY: `display` is an `EGLDisplay`, valid on every thread of the process (EGL 1.5
// "Multiple Threads"); the import runs only while it is unterminated (`epoch`).
unsafe impl Send for ImportReq {}

fn lock(job: &Mutex<JobState>) -> std::sync::MutexGuard<'_, JobState> {
    job.lock().unwrap_or_else(|e| e.into_inner())
}

/// Imports started and not finished on `lia-egl-import` yet.
static IMPORTS_IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);

/// Every import waits this long on `lia-egl-import` before its `eglCreateImage` (0 = none).
static IMPORT_DELAY_MS: AtomicU64 = AtomicU64::new(0);

/// Tests only: hold every dmabuf import this long before it is made — a stand-in for the
/// driver lock it sleeps on under contention, which a headless run can't produce.
#[doc(hidden)]
pub fn set_import_delay(d: Duration) {
    IMPORT_DELAY_MS.store(d.as_millis() as u64, Ordering::SeqCst);
}

/// Imports started ([`Gfx::import_dmabuf`]) whose `eglCreateImage` hasn't finished or been
/// skipped yet (probes, tests).
pub fn imports_in_flight() -> usize {
    IMPORTS_IN_FLIGHT.load(Ordering::SeqCst)
}

fn eventfd() -> Result<OwnedFd, String> {
    let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
    if fd < 0 {
        return Err(format!("eventfd: {}", std::io::Error::last_os_error()));
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// `eglCreateImage(EGL_LINUX_DMA_BUF_EXT)`. Needs no current context, so any thread may make
/// it: `EGL_EXT_image_dma_buf_import` requires `ctx` = `EGL_NO_CONTEXT` for this target (the
/// image belongs to the display, and any context of it may bind it later).
fn create_dmabuf_image(
    display: egl::Display,
    desc: &DmabufDesc,
    fds: Vec<OwnedFd>,
) -> Result<EglImage, String> {
    use std::os::fd::AsRawFd;
    let mut a: Vec<egl::Attrib> = vec![
        egl::WIDTH as egl::Attrib,
        desc.w as egl::Attrib,
        egl::HEIGHT as egl::Attrib,
        desc.h as egl::Attrib,
        LINUX_DRM_FOURCC,
        desc.fourcc as egl::Attrib,
    ];
    for (i, p) in desc.planes.iter().enumerate() {
        let k = PLANE_ATTRS[i];
        a.extend_from_slice(&[
            k[0],
            fds[i].as_raw_fd() as egl::Attrib,
            k[1],
            p.offset as egl::Attrib,
            k[2],
            p.stride as egl::Attrib,
            k[3],
            (desc.modifier & 0xffff_ffff) as egl::Attrib,
            k[4],
            (desc.modifier >> 32) as egl::Attrib,
        ]);
    }
    a.push(egl::ATTRIB_NONE);
    let image = egl::Instance::new(egl::Static)
        .create_image(
            display,
            unsafe { egl::Context::from_ptr(egl::NO_CONTEXT) },
            LINUX_DMA_BUF,
            unsafe { egl::ClientBuffer::from_ptr(std::ptr::null_mut()) },
            &a,
        )
        .map_err(|e| {
            format!(
                "eglCreateImage(EGL_LINUX_DMA_BUF_EXT) {}x{} fourcc {:#x} modifier {:#018x}: {e}",
                desc.w, desc.h, desc.fourcc, desc.modifier
            )
        })?;
    drop(fds);
    Ok(EglImage { display, image })
}

/// Hand `req` to `lia-egl-import` (one thread, started on first use, living as long as the
/// process; imports run in order). A thread that can't be started leaves the import on the
/// caller (the old behaviour).
fn start_import(req: ImportReq) {
    use std::sync::mpsc::{self, Sender};
    static TX: Mutex<Option<Sender<ImportReq>>> = Mutex::new(None);
    IMPORTS_IN_FLIGHT.fetch_add(1, Ordering::SeqCst);
    let mut tx = TX.lock().unwrap_or_else(|e| e.into_inner());
    if tx.is_none() {
        let (t, rx) = mpsc::channel::<ImportReq>();
        let started = std::thread::Builder::new()
            .name("lia-egl-import".into())
            .spawn(move || {
                while let Ok(req) = rx.recv() {
                    run_import(req);
                }
            })
            .is_ok();
        if started {
            *tx = Some(t);
        }
    }
    let Some(t) = tx.as_ref() else {
        drop(tx);
        return run_import(req);
    };
    if let Err(mpsc::SendError(req)) = t.send(req) {
        drop(tx);
        run_import(req);
    }
}

/// Make one import's image, unless its [`PendingImport`] is gone already, then wake its owner.
/// The image is made and stored under the display lifecycle lock, so an `eglTerminate` never
/// runs in between; a display terminated since the import started makes nothing (its fds
/// close).
fn run_import(req: ImportReq) {
    let ImportReq {
        job,
        wake,
        display,
        desc,
        fds,
        epoch,
    } = req;
    let delay = IMPORT_DELAY_MS.load(Ordering::SeqCst);
    if delay > 0 && !matches!(*lock(&job), JobState::Cancelled) {
        std::thread::sleep(Duration::from_millis(delay));
    }
    let mut fds = Some(fds);
    super::egl::while_display_unterminated(epoch, || {
        if matches!(*lock(&job), JobState::Cancelled) {
            return;
        }
        let r = create_dmabuf_image(display, &desc, fds.take().unwrap_or_default());
        let mut s = lock(&job);
        if matches!(*s, JobState::Cancelled) {
            // Dropped while it was being made: destroyed here, the display still alive.
            drop(s);
            drop(r);
        } else {
            *s = JobState::Landed(r.map(SendImage));
        }
    });
    {
        let mut s = lock(&job);
        if matches!(*s, JobState::Queued) {
            *s = JobState::Landed(Err(
                "the EGL display was terminated before the import".into()
            ));
        }
    }
    IMPORTS_IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
    use std::os::fd::AsRawFd;
    let one = 1u64;
    let _ = unsafe { libc::write(wake.as_raw_fd(), (&raw const one).cast(), 8) };
}

/// A dmabuf import on its way ([`Gfx::import_dmabuf`]): its image is made on `lia-egl-import`;
/// [`land`](Self::land) turns it into a texture once it exists. Dropping it cancels the
/// import: one not started is never made, one made is destroyed off the caller's thread.
pub struct PendingImport {
    job: Arc<Mutex<JobState>>,
    wake: Arc<OwnedFd>,
    desc: DmabufDesc,
    /// The display stays initialised while an image may still come back to this side.
    _keep: GlKeepAlive,
}

impl PendingImport {
    /// Polls readable once the import is done (made, failed or skipped).
    pub fn wake_fd(&self) -> std::os::fd::RawFd {
        use std::os::fd::AsRawFd;
        self.wake.as_raw_fd()
    }

    pub fn desc(&self) -> &DmabufDesc {
        &self.desc
    }

    /// Whether [`land`](Self::land) has a result.
    pub fn landed(&self) -> bool {
        matches!(*lock(&self.job), JobState::Landed(_))
    }

    /// The imported texture, bound on `gfx` (its context current), once the image exists;
    /// `None` while it is still being made (and after it was taken).
    pub fn land(&mut self, gfx: &Gfx) -> Option<Result<ImportedTex, String>> {
        let r = {
            let mut s = lock(&self.job);
            if !matches!(*s, JobState::Landed(_)) {
                return None;
            }
            match std::mem::replace(&mut *s, JobState::Taken) {
                JobState::Landed(r) => r,
                _ => unreachable!("checked above"),
            }
        };
        Some(r.and_then(|SendImage(image)| gfx.bind_dmabuf_image(image, &self.desc)))
    }
}

impl Drop for PendingImport {
    fn drop(&mut self) {
        let was = std::mem::replace(&mut *lock(&self.job), JobState::Cancelled);
        if let JobState::Landed(Ok(SendImage(image))) = was {
            free_image_off_thread(image);
        }
    }
}

/// An EGL extension function, looked up once per process.
fn proc(cell: &'static OnceLock<usize>, gfx: &Gfx, name: &str) -> Option<usize> {
    let p = *cell.get_or_init(|| {
        gfx.egl_parts()
            .0
            .get_proc_address(name)
            .map_or(0, |f| f as usize)
    });
    (p != 0).then_some(p)
}

impl Gfx {
    /// `EGL_ANDROID_native_fence_sync` on this display (fences as `sync_file` fds).
    pub fn has_native_fences(&self) -> bool {
        self.has_display_ext("EGL_ANDROID_native_fence_sync")
    }

    /// Export `tex` (this context's) as a dmabuf, once: `eglCreateImage(EGL_GL_TEXTURE_2D)`
    /// → `eglExportDMABUFImageQueryMESA` + `eglExportDMABUFImageMESA`. NVIDIA may hand back
    /// the same fd for every plane — each plane gets its own fd here either way.
    pub fn export_dmabuf(&self, tex: &Tex) -> Result<Exported, String> {
        static QUERY: OnceLock<usize> = OnceLock::new();
        static EXPORT: OnceLock<usize> = OnceLock::new();
        type QueryFn = unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *mut i32,
            *mut i32,
            *mut u64,
        ) -> u32;
        type ExportFn = unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *mut i32,
            *mut i32,
            *mut i32,
        ) -> u32;
        let (Some(q), Some(x)) = (
            proc(&QUERY, self, "eglExportDMABUFImageQueryMESA"),
            proc(&EXPORT, self, "eglExportDMABUFImageMESA"),
        ) else {
            return Err("EGL_MESA_image_dma_buf_export missing on this display".into());
        };
        let (egl, display, context) = self.egl_parts();
        let image = egl
            .create_image(
                display,
                context,
                GL_TEXTURE_2D_TARGET,
                unsafe { egl::ClientBuffer::from_ptr(tex.id.0.get() as usize as *mut c_void) },
                &[GL_TEXTURE_LEVEL, 0, egl::ATTRIB_NONE],
            )
            .map_err(|e| format!("eglCreateImage(EGL_GL_TEXTURE_2D): {e}"))?;
        let image = EglImage { display, image };
        let (mut fourcc, mut nplanes) = (0i32, 0i32);
        let mut mods = [0u64; 4];
        let ok = unsafe {
            std::mem::transmute::<usize, QueryFn>(q)(
                display.as_ptr(),
                image.as_ptr(),
                &mut fourcc,
                &mut nplanes,
                mods.as_mut_ptr(),
            )
        };
        if ok == 0 || !(1..=4).contains(&nplanes) {
            return Err(format!(
                "eglExportDMABUFImageQueryMESA failed ({nplanes} planes)"
            ));
        }
        let (mut fds, mut strides, mut offsets) = ([-1i32; 4], [0i32; 4], [0i32; 4]);
        let ok = unsafe {
            std::mem::transmute::<usize, ExportFn>(x)(
                display.as_ptr(),
                image.as_ptr(),
                fds.as_mut_ptr(),
                strides.as_mut_ptr(),
                offsets.as_mut_ptr(),
            )
        };
        // Own every distinct fd returned, even on failure.
        let mut owned: Vec<(i32, OwnedFd)> = Vec::new();
        for &fd in fds.iter().take(nplanes as usize) {
            if fd >= 0 && !owned.iter().any(|(r, _)| *r == fd) {
                owned.push((fd, unsafe { OwnedFd::from_raw_fd(fd) }));
            }
        }
        if ok == 0 || owned.is_empty() {
            return Err("eglExportDMABUFImageMESA failed".into());
        }
        let mut plane_fds = Vec::new();
        for &fd in fds.iter().take(nplanes as usize) {
            let src = owned
                .iter()
                .find(|(r, _)| *r == fd)
                .map_or(&owned[0].1, |(_, o)| o);
            plane_fds.push(src.try_clone().map_err(|e| format!("dup dmabuf fd: {e}"))?);
        }
        Ok(Exported {
            desc: DmabufDesc {
                w: tex.w,
                h: tex.h,
                fourcc: fourcc as u32,
                modifier: mods[0],
                planes: (0..nplanes as usize)
                    .map(|i| Plane {
                        offset: offsets[i] as u32,
                        stride: strides[i] as u32,
                    })
                    .collect(),
            },
            fds: plane_fds,
            image,
        })
    }

    /// Start importing a dmabuf as a `GL_TEXTURE_2D` on this context. Its `EGLImage`
    /// (`eglCreateImage(EGL_LINUX_DMA_BUF_EXT)` with the modifier) is made on the
    /// `lia-egl-import` thread, never the caller's: on NVIDIA it takes the kernel driver's
    /// global resource-manager lock and sleeps on it while another process allocates or frees,
    /// 0.2–4 ms per slot, three slots on every scene create and resize. Once the import's
    /// [`wake_fd`](PendingImport::wake_fd) polls readable, [`PendingImport::land`] binds the
    /// image to a texture (`glEGLImageTargetTexture2DOES`) on the caller's context. The fds are
    /// closed once the image exists (it holds its own reference). Validate `{fourcc, modifier}`
    /// first (`worker::dmabuf::validate_modifier`).
    pub fn import_dmabuf(
        &self,
        desc: &DmabufDesc,
        fds: Vec<OwnedFd>,
    ) -> Result<PendingImport, String> {
        let n = desc.planes.len();
        if n == 0 || n > 4 || fds.len() < n {
            return Err(format!("dmabuf with {n} planes and {} fds", fds.len()));
        }
        let wake = Arc::new(eventfd()?);
        let job = Arc::new(Mutex::new(JobState::Queued));
        let (_, display, _) = self.egl_parts();
        start_import(ImportReq {
            job: job.clone(),
            wake: wake.clone(),
            display,
            desc: desc.clone(),
            fds,
            // The caller's `Gfx` holds the display: this epoch is the display's own.
            epoch: super::egl::display_epoch(),
        });
        Ok(PendingImport {
            job,
            wake,
            desc: desc.clone(),
            _keep: self.keep_alive(),
        })
    }

    /// Make `image` a `GL_TEXTURE_2D` of this context (`glEGLImageTargetTexture2DOES`).
    fn bind_dmabuf_image(&self, image: EglImage, desc: &DmabufDesc) -> Result<ImportedTex, String> {
        static TARGET: OnceLock<usize> = OnceLock::new();
        type TargetFn = unsafe extern "system" fn(u32, *mut c_void);
        let Some(target) = proc(&TARGET, self, "glEGLImageTargetTexture2DOES") else {
            free_image_off_thread(image);
            return Err("glEGLImageTargetTexture2DOES missing (GL_OES_EGL_image)".into());
        };
        let gl = &self.gl;
        let tex = unsafe {
            let id = match gl.create_texture() {
                Ok(id) => id,
                Err(e) => {
                    free_image_off_thread(image);
                    return Err(format!("glGenTextures: {e}"));
                }
            };
            gl.bind_texture(glow::TEXTURE_2D, Some(id));
            for (k, v) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
            }
            std::mem::transmute::<usize, TargetFn>(target)(glow::TEXTURE_2D, image.as_ptr());
            let err = gl.get_error();
            gl.bind_texture(glow::TEXTURE_2D, None);
            if err != glow::NO_ERROR {
                gl.delete_texture(id);
                free_image_off_thread(image);
                return Err(format!("glEGLImageTargetTexture2DOES: GL error {err:#x}"));
            }
            Tex {
                id,
                w: desc.w,
                h: desc.h,
            }
        };
        Ok(ImportedTex {
            tex,
            image: Some(image),
            keep: self.keep_alive(),
        })
    }

    /// The modifiers this display imports `fourcc` with, and whether each is external-only
    /// (`eglQueryDmaBufModifiersEXT`); empty without the extension.
    pub fn dmabuf_modifiers(&self, fourcc: u32) -> Vec<(u64, bool)> {
        static QUERY: OnceLock<usize> = OnceLock::new();
        type QueryFn =
            unsafe extern "system" fn(*mut c_void, i32, i32, *mut u64, *mut u32, *mut i32) -> u32;
        let Some(q) = proc(&QUERY, self, "eglQueryDmaBufModifiersEXT") else {
            return Vec::new();
        };
        let q = unsafe { std::mem::transmute::<usize, QueryFn>(q) };
        let display = self.egl_parts().1.as_ptr();
        let mut n = 0i32;
        if unsafe {
            q(
                display,
                fourcc as i32,
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut n,
            )
        } == 0
            || n <= 0
        {
            return Vec::new();
        }
        let mut mods = vec![0u64; n as usize];
        let mut ext = vec![0u32; n as usize];
        if unsafe {
            q(
                display,
                fourcc as i32,
                n,
                mods.as_mut_ptr(),
                ext.as_mut_ptr(),
                &mut n,
            )
        } == 0
        {
            return Vec::new();
        }
        mods.truncate(n.max(0) as usize);
        mods.into_iter()
            .zip(ext.into_iter().map(|e| e != 0))
            .collect()
    }

    /// A `sync_file` fd that signals once every GL command issued so far on this context has
    /// completed: `eglCreateSync(EGL_SYNC_NATIVE_FENCE_ANDROID)` + `glFlush` (**before** the
    /// dup — the fd only exists once the fence command is flushed) +
    /// `eglDupNativeFenceFDANDROID`. Never waits.
    pub fn native_fence(&self) -> Result<OwnedFd, String> {
        static DUP: OnceLock<usize> = OnceLock::new();
        type DupFn = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
        let Some(dup) = proc(&DUP, self, "eglDupNativeFenceFDANDROID") else {
            return Err("EGL_ANDROID_native_fence_sync missing".into());
        };
        let (egl, display, _) = self.egl_parts();
        let sync = unsafe {
            egl.create_sync(
                display,
                SYNC_NATIVE_FENCE,
                &[SYNC_NATIVE_FENCE_FD, NO_NATIVE_FENCE_FD, egl::ATTRIB_NONE],
            )
        }
        .map_err(|e| format!("eglCreateSync(EGL_SYNC_NATIVE_FENCE_ANDROID): {e}"))?;
        unsafe { self.gl.flush() };
        let fd =
            unsafe { std::mem::transmute::<usize, DupFn>(dup)(display.as_ptr(), sync.as_ptr()) };
        let _ = unsafe { egl.destroy_sync(display, sync) };
        if fd < 0 {
            return Err("eglDupNativeFenceFDANDROID failed".into());
        }
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }

    /// Make this context's GPU queue wait for `fence` (a `sync_file`) — `eglWaitSync`, the
    /// CPU never waits. EGL takes the fd; on failure it is closed here.
    pub fn gpu_wait_fence(&self, fence: OwnedFd) -> Result<(), String> {
        let (egl, display, _) = self.egl_parts();
        let raw = fence.into_raw_fd();
        let sync = match unsafe {
            egl.create_sync(
                display,
                SYNC_NATIVE_FENCE,
                &[SYNC_NATIVE_FENCE_FD, raw as egl::Attrib, egl::ATTRIB_NONE],
            )
        } {
            Ok(s) => s,
            Err(e) => {
                drop(unsafe { OwnedFd::from_raw_fd(raw) });
                return Err(format!("eglCreateSync(native fence fd): {e}"));
            }
        };
        let r = egl
            .wait_sync(display, sync, 0)
            .map_err(|e| format!("eglWaitSync: {e}"));
        let _ = unsafe { egl.destroy_sync(display, sync) };
        r
    }
}
