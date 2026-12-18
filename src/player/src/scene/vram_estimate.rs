//! What a Wallpaper Engine scene's worker will use of video memory, estimated from its files
//! before it ever plays (`docs/player/modules/scene-gpu-budget.md` § What a scene will use): the
//! low-VRAM guard judges an unplayed scene by it — the prewarm's start, `switch` mode's next item —
//! until the worker was measured (`Runtime::prewarm_vram`, `Runtime::vram_switch`). No GPU and no
//! image decode: the TEX headers say each texture's mip sizes and format, `scene.json` each layer's
//! size, so a read is the package's entry table, a few hundred bytes per texture and each
//! `autosize` puppet's MDL.
//!
//! What the worker holds, after LWE's own allocations: every texture once (an encoded PNG / JPEG
//! mip decodes to RGBA8, a raw one is uploaded as stored, DXT included; a video texture is one
//! RGBA8 frame plus its decoder's surfaces), two composite targets per image layer at its size in
//! the scene's format (`CImage`: half float when `bloom` and `hdr` are both literally true), a text
//! layer's own target, each effect's declared FBOs at the layer's size over their `scale`, each
//! particle system's buffers and a REFRACT system's copy of the scene ([`particles_of`]), each
//! video texture's decoder, the scene-size targets (the scene, its copies, the export ring) and a
//! fixed base (context, LWE's own textures). A puppet layer with `autosize` counts its composites and FBOs at the canvas its
//! posed mesh grows to ([`super::puppet_canvas`]), which can dwarf the rest of the scene. The
//! weights are a least-absolute-error fit to 96 measured Workshop scenes (each alone at 1920×1080,
//! the worker's NVML peak): the doc's section says how close it comes.
//!
//! [`Estimator`] keeps the reads off the loop (`lia-vram-est`) and caches each scene by its
//! files' sizes and mtimes. Guards: the unit tests below, `tests/api.rs`
//! `prewarm_judges_an_unplayed_scene_by_its_estimate`, `tests/program.rs`
//! `low_vram_switch_judges_an_unplayed_scene_by_its_estimate`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use serde_json::Value;

use super::pkg::Pkg;

const MIB: f64 = 1024.0 * 1024.0;

/// The fitted weights (see the module doc): MiB of base, and a factor per byte counted.
pub const BASE_MIB: f64 = 60.0;
pub const TEXTURE_FACTOR: f64 = 1.0;
pub const VIDEO_FACTOR: f64 = 8.25;
pub const COMPOSITE_FACTOR: f64 = 1.3;
pub const TEXT_FACTOR: f64 = 4.85;
pub const EFFECT_FBO_FACTOR: f64 = 1.7;
pub const SCENE_FACTOR: f64 = 3.35;
pub const PARTICLE_FACTOR: f64 = 1.0;
/// MiB per video texture's decoder, and once for the device a scene's videos share (the GPU's
/// primary CUDA context on NVIDIA, where the weights were fitted).
pub const VIDEO_EACH_MIB: f64 = 20.0;
pub const VIDEO_DEVICE_MIB: f64 = 150.0;

/// A scene's size when `scene.json` names none (WE's default canvas).
const DEFAULT_SCENE: (f64, f64) = (1920.0, 1080.0);
/// Bounds against a corrupt file: images and mips per texture, textures in a loose folder.
const MAX_IMAGES: u32 = 4096;
const MAX_MIPS: u32 = 32;
const MAX_LOOSE_FILES: usize = 20_000;
/// How deep LWE parses a particle system's children (`ObjectParser::parseParticleChild`).
const MAX_CHILD_DEPTH: u32 = 4;
/// LWE's `FIF_MP4` (FreeImage's WEBP slot) and `TextureFlags_Video`.
const FIF_MP4: i32 = 35;
const FLAG_VIDEO: u32 = 32;
/// A folder whose read panics: the panic recovery's test.
#[cfg(test)]
const PANICS: &str = "vram-est-panics";
/// Tests: a folder whose path holds this takes 100 ms to answer, cached or not (a read in flight).
#[cfg(test)]
const SLOW: &str = "vram-est-slow";

/// One texture's video memory as LWE uploads it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TexSize {
    /// Bytes on the GPU over every image and mip (0 for a video texture).
    pub bytes: u64,
    /// A video texture: one RGBA8 frame of `width × height` (its TEX's texture size).
    pub video_bytes: u64,
    /// The image's size (what a layer without its own `size` is drawn at).
    pub width: u32,
    pub height: u32,
}

fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

fn u32_of(r: &mut impl Read) -> io::Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn magic_of(r: &mut impl Read) -> io::Result<[u8; 9]> {
    let mut b = [0u8; 9];
    r.read_exact(&mut b)?;
    Ok(b)
}

fn skip_cstring(r: &mut impl Read) -> io::Result<()> {
    let mut b = [0u8; 1];
    for _ in 0..(1 << 20) {
        r.read_exact(&mut b)?;
        if b[0] == 0 {
            return Ok(());
        }
    }
    Err(bad("unterminated mip json"))
}

/// `r` read no further than `end` (one package entry): reads past it see the end of the file.
struct Bounded<'a, R> {
    r: &'a mut R,
    at: u64,
    end: u64,
}

impl<R: Read> Read for Bounded<'_, R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = usize::try_from(self.end.saturating_sub(self.at)).unwrap_or(usize::MAX);
        let n = buf.len().min(left);
        let got = self.r.read(&mut buf[..n])?;
        self.at += got as u64;
        Ok(got)
    }
}

impl<R: Seek> Seek for Bounded<'_, R> {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        self.at = self.r.seek(to)?;
        Ok(self.at)
    }

    // known without a seek, which would drop a `BufReader`'s buffer
    fn stream_position(&mut self) -> io::Result<u64> {
        Ok(self.at)
    }
}

/// The video memory of the TEX file at `r`'s position, `len` bytes long: its headers read, each
/// mip's data skipped (LWE's `TextureParser`). Bytes per mip: an encoded image (`freeImageFormat`
/// set) decodes to RGBA8, `width × height × 4`; a raw one is uploaded as stored (its uncompressed
/// size: DXT stays compressed on the GPU).
pub fn tex_size(r: &mut (impl Read + Seek), len: u64) -> io::Result<TexSize> {
    let start = r.stream_position()?;
    let end = start
        .checked_add(len)
        .ok_or_else(|| bad("texture length overflows"))?;
    // a header cut short reads as the end of the texture, never as the entry behind it
    let r = &mut Bounded { r, at: start, end };
    if &magic_of(r)?[..8] != b"TEXV0005" {
        return Err(bad("not a TEXV0005 texture"));
    }
    if &magic_of(r)?[..8] != b"TEXI0001" {
        return Err(bad("not a TEXI0001 texture"));
    }
    let _format = u32_of(r)?;
    let flags = u32_of(r)?;
    let (tex_w, tex_h) = (u32_of(r)?, u32_of(r)?);
    let (width, height) = (u32_of(r)?, u32_of(r)?);
    let _ = u32_of(r)?;
    let container = magic_of(r)?;
    let images = u32_of(r)?;
    let mut fif = -1i32;
    let mut mp4 = false;
    // which mip layout: TEXB0004 only for a video (LWE reads any other TEXB0004 as TEXB0003)
    let mut v4 = false;
    let sized = match &container[..8] {
        b"TEXB0004" => {
            fif = u32_of(r)? as i32;
            mp4 = u32_of(r)? == 1;
            if fif == -1 && mp4 {
                fif = FIF_MP4;
            }
            v4 = fif == FIF_MP4;
            true
        }
        b"TEXB0003" => {
            fif = u32_of(r)? as i32;
            true
        }
        b"TEXB0002" => true,
        b"TEXB0001" => false,
        _ => return Err(bad("unknown texture container")),
    };
    if mp4 || fif == FIF_MP4 || flags & FLAG_VIDEO != 0 {
        let frame = u64::from(tex_w)
            .checked_mul(u64::from(tex_h))
            .and_then(|p| p.checked_mul(4))
            .ok_or_else(|| bad("video frame size overflows"))?;
        return Ok(TexSize {
            bytes: 0,
            video_bytes: frame,
            width,
            height,
        });
    }
    if images > MAX_IMAGES {
        return Err(bad(format!("{images} images")));
    }
    let mut bytes = 0u64;
    for _ in 0..images {
        let mips = u32_of(r)?;
        if mips > MAX_MIPS {
            return Err(bad(format!("{mips} mips")));
        }
        for _ in 0..mips {
            if v4 {
                let _ = (u32_of(r)?, u32_of(r)?);
                skip_cstring(r)?;
                let _ = u32_of(r)?;
            }
            let (w, h) = (u32_of(r)? as u64, u32_of(r)? as u64);
            let (compressed, mut uncompressed) = if sized {
                (u32_of(r)?, u32_of(r)? as u64)
            } else {
                (0, 0)
            };
            let stored = u32_of(r)? as u64;
            if compressed == 0 {
                uncompressed = stored;
            }
            let at = r.stream_position()?;
            if at + stored > end {
                return Err(bad("mip data runs past the texture"));
            }
            r.seek(SeekFrom::Start(at + stored))?;
            // a corrupt header can name sizes no card holds: an error, never an overflow
            let mip = if fif != -1 {
                w.checked_mul(h).and_then(|p| p.checked_mul(4))
            } else {
                Some(uncompressed)
            };
            bytes = mip
                .and_then(|m| bytes.checked_add(m))
                .ok_or_else(|| bad("mip sizes overflow"))?;
        }
    }
    Ok(TexSize {
        bytes,
        video_bytes: 0,
        width,
        height,
    })
}

/// What an estimate counted, in MiB before the weights (the `scene-vram-estimate` CLI prints it).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Parts {
    pub textures_mib: f64,
    pub video_mib: f64,
    pub composites_mib: f64,
    pub text_mib: f64,
    pub effect_fbos_mib: f64,
    pub scene_mib: f64,
    /// Every particle system's vertex and index buffers and each REFRACT system's copy of its
    /// target ([`particles_of`]).
    pub particles_mib: f64,
    /// Video textures: each starts a decoder whose surfaces its frame size doesn't tell.
    pub videos: u32,
}

impl Parts {
    /// The worker's expected peak (MiB): the weighted parts plus the base.
    pub fn need_mib(&self) -> f64 {
        BASE_MIB
            + TEXTURE_FACTOR * self.textures_mib
            + VIDEO_FACTOR * self.video_mib
            + COMPOSITE_FACTOR * self.composites_mib
            + TEXT_FACTOR * self.text_mib
            + EFFECT_FBO_FACTOR * self.effect_fbos_mib
            + SCENE_FACTOR * self.scene_mib
            + PARTICLE_FACTOR * self.particles_mib
            + VIDEO_EACH_MIB * f64::from(self.videos)
            + if self.videos > 0 {
                VIDEO_DEVICE_MIB
            } else {
                0.0
            }
    }
}

/// A scene's files: its `scene.pkg`, else the loose folder.
enum Files {
    Pkg(Pkg),
    Loose(PathBuf),
}

impl Files {
    fn read(&self, name: &str) -> Option<Vec<u8>> {
        match self {
            Files::Pkg(p) => p.find(name).and_then(|e| p.read(e).ok()),
            Files::Loose(dir) => {
                read_file(&dir.join(name.trim_start_matches("./").trim_start_matches('/')))
            }
        }
    }

    fn json(&self, name: &str) -> Option<Value> {
        serde_json::from_slice(&self.read(name)?).ok()
    }

    /// Every `.tex` file: (name inside the scene, its size).
    fn textures(&self) -> io::Result<Vec<(String, TexSize)>> {
        let mut out = Vec::new();
        match self {
            Files::Pkg(p) => {
                let mut f = BufReader::new(File::open(&p.path)?);
                for e in p.entries.iter().filter(|e| is_tex(&e.name)) {
                    f.seek(SeekFrom::Start(e.offset))?;
                    if let Ok(t) = tex_size(&mut f, e.len) {
                        out.push((e.name.clone(), t));
                    }
                }
            }
            Files::Loose(dir) => {
                // A walk that can't see every file is no estimate (an error: the guess), never
                // the part it saw: the textures it missed could be the heaviest.
                let mut todo = vec![dir.clone()];
                let mut seen = 0usize;
                while let Some(d) = todo.pop() {
                    for e in std::fs::read_dir(&d)? {
                        let e = e?;
                        seen += 1;
                        if seen > MAX_LOOSE_FILES {
                            return Err(bad(format!("over {MAX_LOOSE_FILES} files")));
                        }
                        let path = e.path();
                        // the entry itself: a linked folder is not walked
                        if e.metadata()?.is_dir() {
                            todo.push(path);
                            continue;
                        }
                        if !is_tex(&path.to_string_lossy()) {
                            continue;
                        }
                        // through a link: only a regular file is opened (a fifo's open blocks);
                        // a dangling link is no texture, as it is none to LWE
                        match std::fs::metadata(&path) {
                            Ok(m) if m.is_file() => {}
                            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                            _ => continue,
                        }
                        let file = File::open(&path)?;
                        // the opened file's length: a link's own is its target's name
                        let len = file.metadata()?.len();
                        let mut f = BufReader::new(file);
                        // a damaged texture is skipped, as in a package
                        if let Ok(t) = tex_size(&mut f, len) {
                            let rel = path.strip_prefix(dir).unwrap_or(&path);
                            out.push((rel.to_string_lossy().into_owned(), t));
                        }
                    }
                }
            }
        }
        Ok(out)
    }
}

fn is_tex(name: &str) -> bool {
    let b = name.as_bytes();
    b.len() > 4 && b[b.len() - 4..].eq_ignore_ascii_case(b".tex")
}

/// A regular file's bytes (through a symlink); never opens a fifo or a device, whose read could
/// block the thread for good.
fn read_file(path: &Path) -> Option<Vec<u8>> {
    std::fs::metadata(path)
        .ok()
        .filter(|m| m.is_file())
        .and_then(|_| std::fs::read(path).ok())
}

/// A texture's name as a material names it: under `materials/`, without `.tex`, lower case.
fn texture_key(name: &str) -> String {
    let n = name.to_ascii_lowercase();
    let n = n.strip_prefix("materials/").unwrap_or(&n);
    n.strip_suffix(".tex").unwrap_or(n).to_string()
}

/// `"w h"` (or a user property's `{"value": "w h"}`) as a size.
fn size_of(v: Option<&Value>) -> Option<(f64, f64)> {
    let v = v?;
    let s = v
        .as_str()
        .or_else(|| v.get("value").and_then(Value::as_str))?;
    let mut it = s.split_whitespace().map(|x| x.parse::<f64>().ok());
    match (it.next().flatten(), it.next().flatten()) {
        (Some(w), Some(h)) if w.is_finite() && h.is_finite() => Some((w, h)),
        _ => None,
    }
}

/// A number (or a user property's `{"value": n}`; `true` is 1).
fn num_of(v: Option<&Value>) -> Option<f64> {
    let v = v?;
    let v = v.get("value").unwrap_or(v);
    v.as_f64()
        .or_else(|| v.as_bool().map(f64::from))
        .filter(|x| x.is_finite())
}

/// Bytes of the particle system in `file` and of its child systems, as LWE's `CParticle` holds
/// them: each drawn system's vertex and index buffers for its pool (`maxcount` × the object's
/// `count` override, LWE's 1000 when that is 0), a sprite 4 vertices of 17 floats and 6 indices, a
/// rope (n − 1) × (subdivision + 1) pieces of 4 vertices of 26 floats and 6 indices; and with a
/// REFRACT material a copy of the target it draws into (`target` bytes: the scene's, in its
/// format). Each child entry is a system of its own (its file's `maxcount`, the parent's
/// override), an event entry's renderer drawing up to its `maxcount` instances' sprites at once;
/// LWE parses children `MAX_CHILD_DEPTH` deep, which cuts a cycle. A file or material LWE can't
/// read builds nothing.
fn particles_of(
    files: &Files,
    file: &str,
    count: f64,
    instances: f64,
    depth: u32,
    target: f64,
) -> f64 {
    const SPRITE: f64 = (4 * 17 * 4 + 6 * 4) as f64;
    const ROPE_PIECE: f64 = (4 * 26 * 4 + 6 * 4) as f64;
    let Some(system) = files.json(file) else {
        return 0.0;
    };
    let Some(material) = system
        .get("material")
        .and_then(Value::as_str)
        .and_then(|m| files.json(m))
    else {
        return 0.0;
    };
    // `as` saturates: a negative pool is 0, a huge one stays finite
    let pool = (num_of(system.get("maxcount")).unwrap_or(0.0) * count) as u32;
    let pool = if pool == 0 { 1000.0 } else { f64::from(pool) };
    let renderer = system.get("renderers").and_then(|r| r.get(0));
    let kind = renderer.and_then(|r| r.get("name")).and_then(Value::as_str);
    let rope = matches!(kind, Some("rope" | "ropetrail"));
    let one = if rope {
        let default = if kind == Some("rope") { 4.0 } else { 1.0 };
        let sub = renderer.and_then(|r| num_of(r.get("subdivision")));
        let pieces = sub.unwrap_or(default).max(0.0).trunc() + 1.0;
        (pool - 1.0).max(1.0) * pieces * ROPE_PIECE
    } else {
        // an event entry's sprites from every instance go through one renderer's buffers
        instances * pool * SPRITE
    };
    let combos = material
        .get("passes")
        .and_then(|p| p.get(0))
        .and_then(|p| p.get("combos"));
    let refract = num_of(combos.and_then(|c| c.get("REFRACT"))).is_some_and(|r| r != 0.0);
    let mut bytes = one + if refract { target } else { 0.0 };
    if depth < MAX_CHILD_DEPTH {
        let children = system.get("children").and_then(Value::as_array);
        for c in children.into_iter().flatten() {
            let Some(name) = c.get("name").and_then(Value::as_str) else {
                continue;
            };
            let event = c
                .get("type")
                .and_then(Value::as_str)
                .is_some_and(|t| t.starts_with("event"));
            let instances = if event {
                num_of(c.get("maxcount")).unwrap_or(10.0).max(1.0).trunc()
            } else {
                1.0
            };
            bytes += particles_of(files, name, count, instances, depth + 1, target);
        }
    }
    bytes
}

/// The scene file `project.json` names (`scene.json` when it names none).
fn scene_file(dir: &Path) -> String {
    read_file(&dir.join("project.json"))
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|p| p.get("file").and_then(Value::as_str).map(str::to_string))
        .filter(|f| !f.is_empty())
        .unwrap_or_else(|| "scene.json".into())
}

/// The estimate's parts for the scene in `dir` (its `scene.pkg`, else its loose files). An error:
/// no scene file to read (not a WE scene, a corrupt package), a loose folder not read whole, sizes
/// that overflow.
pub fn parts(dir: &Path) -> io::Result<Parts> {
    let pkg_path = dir.join("scene.pkg");
    let files = if pkg_path.is_file() {
        Files::Pkg(Pkg::open(&pkg_path)?)
    } else {
        Files::Loose(dir.to_path_buf())
    };
    let name = scene_file(dir);
    let scene = files
        .json(&name)
        .ok_or_else(|| bad(format!("no readable {name}")))?;
    let mut p = Parts::default();
    let mut dims: HashMap<String, (f64, f64)> = HashMap::new();
    for (name, t) in files.textures()? {
        p.textures_mib += t.bytes as f64 / MIB;
        p.video_mib += t.video_bytes as f64 / MIB;
        p.videos += u32::from(t.video_bytes > 0);
        dims.insert(texture_key(&name), (t.width as f64, t.height as f64));
    }
    let general = scene.get("general");
    let (sw, sh) = general
        .and_then(|g| g.get("orthogonalprojection"))
        .and_then(|o| {
            let w = o.get("width")?.as_f64()?;
            let h = o.get("height")?.as_f64()?;
            Some((w, h))
        })
        .filter(|(w, h)| w.is_finite() && h.is_finite() && *w > 0.0 && *h > 0.0)
        .unwrap_or(DEFAULT_SCENE);
    // LWE's HDR gate (`WallpaperParser`, `CScene`): both literally true
    let literal = |k: &str| general.and_then(|g| g.get(k)) == Some(&Value::Bool(true));
    let bpp = if literal("bloom") && literal("hdr") {
        8.0
    } else {
        4.0
    };
    p.scene_mib = sw * sh * bpp / MIB;
    let objects = scene.get("objects").and_then(Value::as_array);
    for o in objects.into_iter().flatten() {
        let image = o.get("image").and_then(Value::as_str);
        let text = o.get("text").is_some_and(|t| !t.is_null());
        if let Some(particle) = o.get("particle").and_then(Value::as_str) {
            let count = num_of(o.get("instanceoverride").and_then(|i| i.get("count")));
            let target = sw * sh * bpp;
            p.particles_mib +=
                particles_of(&files, particle, count.unwrap_or(1.0), 1.0, 0, target) / MIB;
        }
        if image.is_none() && !text {
            continue;
        }
        let model = image.and_then(|m| files.json(m));
        let size = size_of(o.get("size"))
            .or_else(|| {
                let m = model.as_ref()?;
                if m.get("fullscreen") == Some(&Value::Bool(true)) {
                    return Some((sw, sh));
                }
                let (w, h) = (m.get("width")?.as_f64()?, m.get("height")?.as_f64()?);
                Some((w, h))
            })
            .or_else(|| {
                let mat = files.json(model.as_ref()?.get("material")?.as_str()?)?;
                let tex = mat
                    .get("passes")?
                    .get(0)?
                    .get("textures")?
                    .get(0)?
                    .as_str()?;
                dims.get(&tex.to_ascii_lowercase()).copied()
            })
            .unwrap_or((sw, sh));
        let (mut w, mut h) = (size.0.max(1.0), size.1.max(1.0));
        // a puppet with `autosize` grows its canvas to hold its posed mesh, and its composites
        // and effect FBOs take that size (`CImage`'s setup)
        let autosize = model.as_ref().and_then(|m| m.get("autosize")) == Some(&Value::Bool(true));
        let puppet = model
            .as_ref()
            .and_then(|m| m.get("puppet")?.as_str())
            .filter(|_| autosize)
            .and_then(|f| files.read(f));
        if let Some(mdl) = puppet {
            (w, h) = super::puppet_canvas::canvas(&mdl, (w, h));
        }
        p.composites_mib += 2.0 * w * h * bpp / MIB;
        if text {
            p.text_mib += w * h * 4.0 / MIB;
        }
        let effects = o.get("effects").and_then(Value::as_array);
        for e in effects.into_iter().flatten() {
            let Some(effect) = e
                .get("file")
                .and_then(Value::as_str)
                .and_then(|f| files.json(f))
            else {
                continue;
            };
            let fbos = effect.get("fbos").and_then(Value::as_array);
            for fbo in fbos.into_iter().flatten() {
                let scale = fbo
                    .get("scale")
                    .and_then(Value::as_f64)
                    .filter(|s| *s > 0.0);
                let scale = scale.unwrap_or(1.0);
                p.effect_fbos_mib += (w / scale) * (h / scale) * bpp / MIB;
            }
        }
    }
    // sizes no card holds (a tiny FBO scale, a huge layer) overflow to infinity: no estimate,
    // never one no budget fits
    if !p.need_mib().is_finite() {
        return Err(bad("the scene's sizes overflow"));
    }
    Ok(p)
}

/// The scene in `dir`'s estimated need (MiB): [`parts`]' [`Parts::need_mib`].
pub fn need_mib(dir: &Path) -> io::Result<f64> {
    Ok(parts(dir)?.need_mib())
}

/// A packaged scene's files' (size, mtime in ns), `None` when missing; a loose scene's whole tree.
type Stamp = String;

/// What an estimate is keyed by: the size and mtime of each file it reads first.
fn stamp(dir: &Path) -> Stamp {
    let of = |name: &str| {
        let m = std::fs::metadata(dir.join(name)).ok()?;
        let t = m.modified().ok()?;
        let ns = match t.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => d.as_nanos() as i128,
            Err(e) => -(e.duration().as_nanos() as i128),
        };
        Some((m.len(), ns))
    };
    if !dir.join("scene.pkg").is_file() {
        // a loose scene: any texture or layer file may change
        return super::warm::tree_stamp(dir);
    }
    let scene = scene_file(dir);
    format!("{:?}", [of("project.json"), of("scene.pkg"), of(&scene)])
}

/// An estimate as the loop sees it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Need {
    Known(f64),
    /// Asked, not answered yet.
    Pending,
    /// None to give: no scene file read (a synthetic test scene, a corrupt package).
    Unknown,
}

struct Entry {
    need: Need,
    asked: Instant,
}

/// How many scene folders the loop's side remembers (as `Runtime`'s measured needs).
pub const ESTIMATES_MAX: usize = 256;
/// How many asks wait on the thread at once: a slow folder never queues a backlog behind it.
pub const IN_FLIGHT_MAX: usize = ESTIMATES_MAX / 4;
/// A known estimate is asked again this often: the thread answers from its cache unless the
/// scene's files changed (a Workshop update).
pub const REFRESH: Duration = Duration::from_secs(60);
/// `LIASCAPE_PLAYER_TEST_VRAM_ESTIMATE_MS=<ms>`: every read takes this much longer (tests: an estimate
/// still being read when the guard judges).
pub const DELAY_ENV: &str = "LIASCAPE_PLAYER_TEST_VRAM_ESTIMATE_MS";

/// The estimates, computed on the `lia-vram-est` thread (started at the first ask, ended when this
/// drops) so no package read runs on the loop. [`need`](Self::need) never blocks: it answers what
/// is known and asks for the rest.
pub struct Estimator {
    refresh: Duration,
    ask: Option<mpsc::Sender<PathBuf>>,
    answers: Option<mpsc::Receiver<(PathBuf, Need)>>,
    known: BTreeMap<String, Entry>,
    /// Folders asked for and not answered yet (≤ [`IN_FLIGHT_MAX`]): one answer each.
    in_flight: HashSet<String>,
    computed: Arc<AtomicUsize>,
    failed_to_start: bool,
    /// Asks sent to the thread: tests.
    #[cfg(test)]
    sent: usize,
}

impl Default for Estimator {
    fn default() -> Self {
        Estimator::new(REFRESH)
    }
}

impl Estimator {
    pub fn new(refresh: Duration) -> Estimator {
        Estimator {
            refresh,
            ask: None,
            answers: None,
            known: BTreeMap::new(),
            in_flight: HashSet::new(),
            computed: Arc::new(AtomicUsize::new(0)),
            failed_to_start: false,
            #[cfg(test)]
            sent: 0,
        }
    }

    /// Scene folders remembered (`probe loop` → `bounds`).
    pub fn len(&self) -> usize {
        self.known.len()
    }

    /// Asks waiting on the thread (`probe loop` → `bounds`).
    pub fn asking(&self) -> usize {
        self.in_flight.len()
    }

    pub fn is_empty(&self) -> bool {
        self.known.is_empty()
    }

    /// Package reads done (a cached answer is none): tests.
    pub fn computed(&self) -> usize {
        self.computed.load(Ordering::Relaxed)
    }

    fn start(&mut self) -> bool {
        if self.ask.is_some() {
            return true;
        }
        if self.failed_to_start {
            return false;
        }
        let (ask, asks) = mpsc::channel::<PathBuf>();
        let (answer, answers) = mpsc::channel();
        let computed = self.computed.clone();
        let spawned = std::thread::Builder::new()
            .name("lia-vram-est".into())
            .spawn(move || {
                let mut cache: HashMap<PathBuf, (Stamp, Need)> = HashMap::new();
                let delay = std::env::var(DELAY_ENV)
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .map(Duration::from_millis);
                while let Ok(dir) = asks.recv() {
                    #[cfg(test)]
                    if dir.to_string_lossy().contains(SLOW) {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    let st = stamp(&dir);
                    let need = match cache.get(&dir) {
                        Some((s, n)) if *s == st => *n,
                        _ => {
                            computed.fetch_add(1, Ordering::Relaxed);
                            if let Some(d) = delay {
                                std::thread::sleep(d);
                            }
                            // a read that panics (a file no check foresaw) answers none and the
                            // thread goes on: a dead one would leave every ask pending
                            let read = std::panic::catch_unwind(|| {
                                #[cfg(test)]
                                if dir.to_string_lossy().ends_with(PANICS) {
                                    panic!("a read that panics (test)");
                                }
                                need_mib(&dir)
                            });
                            let n = match read {
                                Ok(Ok(n)) => Need::Known(n),
                                Ok(Err(_)) | Err(_) => Need::Unknown,
                            };
                            if cache.len() >= 4 * ESTIMATES_MAX {
                                cache.clear();
                            }
                            cache.insert(dir.clone(), (st, n));
                            n
                        }
                    };
                    if answer.send((dir, need)).is_err() {
                        return;
                    }
                }
            });
        match spawned {
            Ok(_) => {
                self.ask = Some(ask);
                self.answers = Some(answers);
                true
            }
            Err(_) => {
                self.failed_to_start = true;
                false
            }
        }
    }

    fn drain(&mut self) {
        loop {
            let Some(rx) = &self.answers else { return };
            match rx.try_recv() {
                Ok((dir, need)) => {
                    let dir = dir.to_string_lossy().into_owned();
                    self.in_flight.remove(&dir);
                    match self.known.get_mut(&dir) {
                        Some(e) => e.need = need,
                        // pushed out while read: the fresh answer is remembered again
                        None => self.remember(dir, need, Instant::now()),
                    }
                }
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => return self.lost_thread(),
            }
        }
    }

    /// The thread is gone: what it was asked answers none (the guess), the next ask starts another.
    fn lost_thread(&mut self) {
        self.ask = None;
        self.answers = None;
        self.in_flight.clear();
        for e in self.known.values_mut() {
            if e.need == Need::Pending {
                e.need = Need::Unknown;
            }
        }
    }

    /// The scene folder `dir`'s estimate: known (a known one is asked again every
    /// [`REFRESH`], answering the old value meanwhile), else asked for now.
    pub fn need(&mut self, dir: &str, now: Instant) -> Need {
        self.drain();
        if dir.is_empty() {
            return Need::Unknown;
        }
        let refresh = self.refresh;
        // A folder being read is never asked again (a refresh due meanwhile, its entry pushed out
        // of the map): its answer is on its way.
        let reading = self.in_flight.contains(dir);
        let (need, ask) = match self.known.get(dir) {
            Some(e) => {
                let due = !reading
                    && e.need != Need::Pending
                    && now.saturating_duration_since(e.asked) >= refresh;
                (e.need, due)
            }
            None => (Need::Pending, !reading),
        };
        // Asks in flight are bounded: one over the bound is asked at a later call, once answers
        // made room (a new folder is remembered only once asked).
        if !ask || self.in_flight.len() >= IN_FLIGHT_MAX {
            return need;
        }
        if !self.start() {
            self.known.remove(dir);
            return Need::Unknown;
        }
        let sent = self
            .ask
            .as_ref()
            .is_some_and(|tx| tx.send(PathBuf::from(dir)).is_ok());
        if !sent {
            self.lost_thread();
            return Need::Unknown;
        }
        #[cfg(test)]
        {
            self.sent += 1;
        }
        self.in_flight.insert(dir.to_string());
        match self.known.get_mut(dir) {
            Some(e) => e.asked = now,
            None => self.remember(dir.to_string(), Need::Pending, now),
        }
        need
    }

    /// `dir`'s entry, the first folder pushed out when the map is full.
    fn remember(&mut self, dir: String, need: Need, asked: Instant) {
        if !self.known.contains_key(&dir) && self.known.len() >= ESTIMATES_MAX {
            self.known.pop_first();
        }
        self.known.insert(dir, Entry { need, asked });
    }
}

/// A TEX file (test fixtures and the estimate's own tests): `container` `TEXB0001…4`, `fif` the
/// encoded image format (-1 raw), each image's mips as (width, height, stored bytes, uncompressed
/// bytes — 0 = not LZ4-compressed). The mip data is zeros.
pub fn build_tex(
    container: &str,
    format: u32,
    flags: u32,
    size: (u32, u32),
    fif: i32,
    mp4: bool,
    images: &[Vec<(u32, u32, u32, u32)>],
) -> Vec<u8> {
    let mut b = Vec::new();
    let magic = |b: &mut Vec<u8>, m: &str| {
        b.extend_from_slice(m.as_bytes());
        b.push(0);
    };
    let u = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
    magic(&mut b, "TEXV0005");
    magic(&mut b, "TEXI0001");
    u(&mut b, format);
    u(&mut b, flags);
    u(&mut b, size.0.next_power_of_two());
    u(&mut b, size.1.next_power_of_two());
    u(&mut b, size.0);
    u(&mut b, size.1);
    u(&mut b, 0);
    magic(&mut b, container);
    u(&mut b, images.len() as u32);
    let v4 = container == "TEXB0004" && (fif == FIF_MP4 || (fif == -1 && mp4));
    match container {
        "TEXB0004" => {
            u(&mut b, fif as u32);
            u(&mut b, mp4 as u32);
        }
        "TEXB0003" => u(&mut b, fif as u32),
        _ => {}
    }
    for mips in images {
        u(&mut b, mips.len() as u32);
        for &(w, h, stored, uncompressed) in mips {
            if v4 {
                u(&mut b, 0);
                u(&mut b, 0);
                b.extend_from_slice(b"{}\0");
                u(&mut b, 0);
            }
            u(&mut b, w);
            u(&mut b, h);
            if container != "TEXB0001" {
                u(&mut b, (uncompressed != 0) as u32);
                u(&mut b, uncompressed);
            }
            u(&mut b, stored);
            b.extend(std::iter::repeat_n(0u8, stored as usize));
        }
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Cursor;

    fn size(b: &[u8]) -> TexSize {
        tex_size(&mut Cursor::new(b), b.len() as u64).unwrap()
    }

    #[test]
    fn an_encoded_texture_counts_each_mip_decoded_to_rgba8() {
        // a PNG (FreeImage 13) with three mips, stored far smaller than decoded
        let t = build_tex(
            "TEXB0003",
            0,
            2,
            (2100, 2100),
            13,
            false,
            &[vec![
                (2100, 2100, 300, 0),
                (1050, 1050, 100, 0),
                (525, 525, 50, 0),
            ]],
        );
        let s = size(&t);
        assert_eq!(s.bytes, 4 * (2100 * 2100 + 1050 * 1050 + 525 * 525));
        assert_eq!((s.video_bytes, s.width, s.height), (0, 2100, 2100));
    }

    #[test]
    fn a_raw_texture_counts_what_it_uploads() {
        // DXT5 (format 4): stored bytes are the GPU's; an LZ4 mip counts its uncompressed size
        let t = build_tex(
            "TEXB0002",
            4,
            0,
            (1024, 1024),
            -1,
            false,
            &[vec![
                (1024, 1024, 4096, 1024 * 1024),
                (512, 512, 512 * 512, 0),
            ]],
        );
        assert_eq!(size(&t).bytes, 1024 * 1024 + 512 * 512);
        // TEXB0001 has no compression fields: the stored size
        let t = build_tex(
            "TEXB0001",
            0,
            0,
            (64, 64),
            -1,
            false,
            &[vec![(64, 64, 64 * 64 * 4, 0)]],
        );
        assert_eq!(size(&t).bytes, 64 * 64 * 4);
        // two images (a sprite sheet's frames) both count
        let t = build_tex(
            "TEXB0003",
            9,
            0,
            (100, 100),
            -1,
            false,
            &[vec![(100, 100, 10_000, 0)], vec![(100, 100, 10_000, 0)]],
        );
        assert_eq!(size(&t).bytes, 20_000);
    }

    #[test]
    fn a_texb0004_picture_reads_as_texb0003_and_a_video_as_one_frame() {
        let t = build_tex(
            "TEXB0004",
            0,
            0,
            (800, 600),
            2,
            false,
            &[vec![(800, 600, 1000, 0)]],
        );
        assert_eq!(size(&t).bytes, 800 * 600 * 4);
        let v = build_tex(
            "TEXB0004",
            0,
            0,
            (1920, 1080),
            -1,
            true,
            &[vec![(1920, 1080, 5000, 0)]],
        );
        let s = size(&v);
        assert_eq!(
            (s.bytes, s.video_bytes),
            (0, 2048 * 2048 * 4),
            "the TEX's texture size"
        );
        // the video flag alone
        let v = build_tex(
            "TEXB0003",
            0,
            32,
            (640, 360),
            -1,
            false,
            &[vec![(640, 360, 100, 0)]],
        );
        assert_eq!(size(&v).video_bytes, 1024 * 512 * 4);
    }

    #[test]
    fn a_damaged_texture_is_an_error() {
        let t = build_tex(
            "TEXB0003",
            0,
            0,
            (64, 64),
            13,
            false,
            &[vec![(64, 64, 100, 0)]],
        );
        assert!(tex_size(&mut Cursor::new(&t[..t.len() - 1]), t.len() as u64 - 1).is_err());
        assert!(tex_size(&mut Cursor::new(b"TEXV0004\0garbage"), 16).is_err());
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("vram-est-{name}"));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn scene_json() -> Value {
        json!({
            "general": {"orthogonalprojection": {"width": 2048, "height": 1024}},
            "objects": [
                // its own size
                {"image": "models/a.json", "size": "1000.0 500.0",
                 "effects": [{"file": "effects/blur/effect.json"}, {"file": "effects/none/effect.json"}]},
                // no size: its material's texture's
                {"image": "models/b.json"},
                // a full-screen layer: the scene's
                {"image": "models/full.json"},
                // a text layer: its size, and its own target
                {"text": {"value": "hi"}, "size": {"value": "200 100"}},
                // a particle system whose file isn't there: nothing
                {"particle": "particles/p.json"},
            ]
        })
    }

    fn entries() -> Vec<(&'static str, Vec<u8>)> {
        let png = build_tex(
            "TEXB0003",
            0,
            2,
            (300, 200),
            13,
            false,
            &[vec![(300, 200, 10, 0)]],
        );
        let video = build_tex(
            "TEXB0004",
            0,
            0,
            (512, 512),
            -1,
            true,
            &[vec![(512, 512, 10, 0)]],
        );
        vec![
            ("scene.json", serde_json::to_vec(&scene_json()).unwrap()),
            (
                "models/a.json",
                br#"{"material": "materials/a.json"}"#.to_vec(),
            ),
            (
                "models/b.json",
                br#"{"material": "materials/b.json"}"#.to_vec(),
            ),
            (
                "materials/b.json",
                br#"{"passes": [{"textures": ["B"]}]}"#.to_vec(),
            ),
            ("models/full.json", br#"{"fullscreen": true}"#.to_vec()),
            (
                "effects/blur/effect.json",
                br#"{"fbos": [{"name": "q1", "scale": 4}, {"name": "f"}]}"#.to_vec(),
            ),
            ("materials/b.tex", png),
            ("materials/v.tex", video),
        ]
    }

    /// The parts `entries()` gives: 2048×1024 LDR scene.
    fn expected() -> Parts {
        let px = |w: f64, h: f64| w * h * 4.0 / MIB;
        Parts {
            textures_mib: px(300.0, 200.0),
            video_mib: px(512.0, 512.0),
            composites_mib: 2.0
                * (px(1000.0, 500.0) + px(300.0, 200.0) + px(2048.0, 1024.0) + px(200.0, 100.0)),
            text_mib: px(200.0, 100.0),
            effect_fbos_mib: px(250.0, 125.0) + px(1000.0, 500.0),
            scene_mib: px(2048.0, 1024.0),
            particles_mib: 0.0,
            videos: 1,
        }
    }

    fn close(a: Parts, b: Parts) {
        let d = [
            a.textures_mib - b.textures_mib,
            a.video_mib - b.video_mib,
            a.composites_mib - b.composites_mib,
            a.text_mib - b.text_mib,
            a.effect_fbos_mib - b.effect_fbos_mib,
            a.scene_mib - b.scene_mib,
            a.particles_mib - b.particles_mib,
        ];
        assert!(d.iter().all(|x| x.abs() < 1e-9), "{a:?} vs {b:?}");
        assert_eq!(a.videos, b.videos, "{a:?} vs {b:?}");
    }

    #[test]
    fn a_packaged_scene_counts_its_textures_layers_effects_and_canvas() {
        let d = tmp("pkg");
        let e = entries();
        let refs: Vec<(&str, &[u8])> = e.iter().map(|(n, b)| (*n, b.as_slice())).collect();
        std::fs::write(
            d.join("scene.pkg"),
            super::super::pkg::build("PKGV0021", &refs),
        )
        .unwrap();
        std::fs::write(
            d.join("project.json"),
            br#"{"file": "scene.json", "type": "scene"}"#,
        )
        .unwrap();
        let p = parts(&d).unwrap();
        close(p, expected());
        let want = BASE_MIB
            + TEXTURE_FACTOR * p.textures_mib
            + VIDEO_FACTOR * p.video_mib
            + COMPOSITE_FACTOR * p.composites_mib
            + TEXT_FACTOR * p.text_mib
            + EFFECT_FBO_FACTOR * p.effect_fbos_mib
            + SCENE_FACTOR * p.scene_mib
            + PARTICLE_FACTOR * p.particles_mib
            // one video: its decoder and the device it opens
            + VIDEO_EACH_MIB
            + VIDEO_DEVICE_MIB;
        assert_eq!(need_mib(&d).unwrap(), want);
        // a second video shares the device
        let two = Parts { videos: 2, ..p };
        assert!((two.need_mib() - p.need_mib() - VIDEO_EACH_MIB).abs() < 1e-9);
    }

    #[test]
    fn a_loose_scene_reads_the_same_from_its_folder() {
        let d = tmp("loose");
        for (n, b) in entries() {
            let n = if n == "scene.json" {
                "my scene.json"
            } else {
                n
            };
            std::fs::create_dir_all(d.join(n).parent().unwrap()).unwrap();
            std::fs::write(d.join(n), b).unwrap();
        }
        std::fs::write(d.join("project.json"), br#"{"file": "my scene.json"}"#).unwrap();
        close(parts(&d).unwrap(), expected());
    }

    #[test]
    fn an_hdr_scene_counts_half_float_targets() {
        let d = tmp("hdr");
        let scene = json!({"general": {"bloom": true, "hdr": true,
            "orthogonalprojection": {"width": 1000, "height": 1000}},
            "objects": [{"image": "models/x.json", "size": "100 100"}]});
        std::fs::write(d.join("scene.json"), scene.to_string()).unwrap();
        let p = parts(&d).unwrap();
        assert_eq!(p.scene_mib, 1000.0 * 1000.0 * 8.0 / MIB);
        assert_eq!(p.composites_mib, 2.0 * 100.0 * 100.0 * 8.0 / MIB);
        // a user property's bloom isn't literally true: LDR
        let scene = json!({"general": {"bloom": {"user": "b", "value": true}, "hdr": true}});
        std::fs::write(d.join("scene.json"), scene.to_string()).unwrap();
        assert_eq!(parts(&d).unwrap().scene_mib, 1920.0 * 1080.0 * 4.0 / MIB);
    }

    #[test]
    fn a_puppet_layer_counts_its_targets_at_its_grown_canvas() {
        use super::super::puppet_canvas::build_mdl;
        // a quad of ±50 × ±25 on one bone that an animation moves 100 to the right: LWE's canvas
        // for a 100 × 50 layer with `autosize` is 300 × 50
        let v = |x: f32, y: f32| ([x, y, 0.0], [0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]);
        let quad = [
            v(-50.0, -25.0),
            v(50.0, -25.0),
            v(50.0, 25.0),
            v(-50.0, -25.0),
            v(50.0, 25.0),
            v(-50.0, 25.0),
        ];
        let id = [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
        ];
        let key = |x: f32| [x, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let mdl = build_mdl(
            &quad,
            &[(-1, id, None)],
            &[(30.0, vec![(0, vec![key(0.0), key(100.0), key(0.0)])])],
        );
        let d = tmp("puppet");
        let scene = json!({"general": {"orthogonalprojection": {"width": 2048, "height": 1024}},
        "objects": [
            {"image": "models/p.json", "size": "100 50",
             "effects": [{"file": "effects/half/effect.json"}]},
            // the same puppet without `autosize`: drawn at its editor size
            {"image": "models/q.json", "size": "100 50"},
        ]});
        let files: Vec<(&str, Vec<u8>)> = vec![
            ("scene.json", scene.to_string().into_bytes()),
            (
                "models/p.json",
                br#"{"autosize": true, "material": "materials/p.json", "puppet": "models/p.mdl"}"#
                    .to_vec(),
            ),
            (
                "models/q.json",
                br#"{"material": "materials/p.json", "puppet": "models/p.mdl"}"#.to_vec(),
            ),
            ("models/p.mdl", mdl),
            (
                "effects/half/effect.json",
                br#"{"fbos": [{"name": "h", "scale": 2}]}"#.to_vec(),
            ),
        ];
        let refs: Vec<(&str, &[u8])> = files.iter().map(|(n, b)| (*n, b.as_slice())).collect();
        std::fs::write(
            d.join("scene.pkg"),
            super::super::pkg::build("PKGV0021", &refs),
        )
        .unwrap();
        let p = parts(&d).unwrap();
        let px = |w: f64, h: f64| w * h * 4.0 / MIB;
        let want = 2.0 * (px(300.0, 50.0) + px(100.0, 50.0));
        assert!((p.composites_mib - want).abs() < 1e-9, "{p:?}");
        assert!((p.effect_fbos_mib - px(150.0, 25.0)).abs() < 1e-9, "{p:?}");
    }

    fn write_all(d: &Path, files: &[(&str, String)]) {
        for (n, b) in files {
            std::fs::create_dir_all(d.join(n).parent().unwrap()).unwrap();
            std::fs::write(d.join(n), b).unwrap();
        }
    }

    /// One sprite's share of a system's buffers: 4 vertices of 17 floats, 6 indices.
    const SPRITE: f64 = 4.0 * 17.0 * 4.0 + 6.0 * 4.0;

    #[test]
    fn a_particle_system_counts_its_buffers_refract_copy_and_children() {
        // LWE's `CParticle`: maxcount × the count override sprites, a rope's (n − 1) × pieces of 4
        // vertices (26 floats) and 6 indices; a REFRACT material copies the scene's
        // target; each child entry is a system of its own, its own file's maxcount and the
        // parent's override
        let d = tmp("particles");
        let mut scene = json!({"general": {"orthogonalprojection": {"width": 2000, "height": 1000}},
        "objects": [
            {"particle": "particles/rain.json", "instanceoverride": {"id": 9, "count": 0.5}},
            // no file, no material: LWE builds neither
            {"particle": "particles/gone.json"},
            {"particle": "particles/bare.json"},
        ]});
        write_all(
            &d,
            &[
                ("scene.json", scene.to_string()),
                (
                    "particles/rain.json",
                    json!({"maxcount": 2000, "material": "materials/rain.json",
                        "renderers": [{"name": "sprite"}],
                        "children": [{"name": "particles/splash.json", "type": "eventdeath",
                            "maxcount": 50},
                            {"name": "particles/spark.json", "type": "eventspawn", "maxcount": 5}]})
                    .to_string(),
                ),
                // an event child of sprites: one renderer draws every instance's particles
                (
                    "particles/spark.json",
                    json!({"maxcount": 20, "material": "materials/splash.json"}).to_string(),
                ),
                (
                    "materials/rain.json",
                    json!({"passes": [{"combos": {"REFRACT": 1}}]}).to_string(),
                ),
                // maxcount 0 (× 0.5 still 0) takes LWE's 1000
                (
                    "particles/splash.json",
                    json!({"maxcount": {"user": "n", "value": 0},
                        "material": "materials/splash.json",
                        "renderers": [{"name": "rope", "subdivision": 3}]})
                    .to_string(),
                ),
                (
                    "materials/splash.json",
                    json!({"passes": [{"combos": {"REFRACT": 0}}]}).to_string(),
                ),
                ("particles/bare.json", json!({"maxcount": 100}).to_string()),
            ],
        );
        let rain = 1000.0 * SPRITE + 2000.0 * 1000.0 * 4.0;
        // a rope's pieces per segment: subdivision + 1; one instance drawn at a time
        let splash = 999.0 * 4.0 * (4.0 * 26.0 * 4.0 + 6.0 * 4.0) + 5.0 * 10.0 * SPRITE;
        let p = parts(&d).unwrap();
        assert!(
            (p.particles_mib - (rain + splash) / MIB).abs() < 1e-9,
            "{p:?}"
        );
        // an HDR scene's copy is half float, as its target
        scene["general"]["bloom"] = json!(true);
        scene["general"]["hdr"] = json!(true);
        write_all(&d, &[("scene.json", scene.to_string())]);
        let p = parts(&d).unwrap();
        let rain = rain + 2000.0 * 1000.0 * 4.0;
        assert!(
            (p.particles_mib - (rain + splash) / MIB).abs() < 1e-9,
            "{p:?}"
        );
    }

    #[test]
    fn a_child_system_that_names_itself_stops_at_lwe_s_depth() {
        // LWE cuts a cycle of children at depth 4: the system and four generations below it
        let d = tmp("particle-cycle");
        write_all(
            &d,
            &[
                (
                    "scene.json",
                    json!({"objects": [{"particle": "particles/loop.json"}]}).to_string(),
                ),
                (
                    "particles/loop.json",
                    json!({"maxcount": 10, "material": "materials/m.json",
                        "children": [{"name": "particles/loop.json"}, {"name": "particles/loop.json"}]})
                    .to_string(),
                ),
                ("materials/m.json", r#"{"passes": [{}]}"#.to_string()),
            ],
        );
        // 1 + 2 + 4 + 8 + 16 systems
        let p = parts(&d).unwrap();
        assert!(
            (p.particles_mib - 31.0 * 10.0 * SPRITE / MIB).abs() < 1e-9,
            "{p:?}"
        );
    }

    #[test]
    fn no_scene_file_is_no_estimate() {
        let d = tmp("none");
        assert!(parts(&d).is_err());
        // the synthetic test scenes' placeholder package
        std::fs::write(d.join("scene.pkg"), [0u8; 16]).unwrap();
        assert!(parts(&d).is_err());
    }

    /// A file replaced whole (temp + rename): the estimator, asking again all the time here, must
    /// never meet it half-written (a real read then is corrected at the next refresh).
    fn put(path: &Path, bytes: &[u8]) {
        let tmp = path.with_extension("tmp-put");
        std::fs::write(&tmp, bytes).unwrap();
        std::fs::rename(&tmp, path).unwrap();
    }

    /// Asks until the answer is `want` (≤ 5 s); returns the last answer.
    fn wait_for(e: &mut Estimator, dir: &str, want: Need) -> Need {
        let t = Instant::now();
        loop {
            let now = e.need(dir, Instant::now());
            if now == want || t.elapsed() > Duration::from_secs(5) {
                return now;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn wait_known(e: &mut Estimator, dir: &str) -> Need {
        let t = Instant::now();
        loop {
            match e.need(dir, Instant::now()) {
                Need::Pending if t.elapsed() < Duration::from_secs(5) => {
                    std::thread::sleep(Duration::from_millis(5))
                }
                n => return n,
            }
        }
    }

    #[test]
    fn the_estimator_answers_off_the_caller_and_rereads_only_changed_files() {
        let d = tmp("cache");
        let ds = d.to_string_lossy().into_owned();
        let write = |w: u32| {
            let s = json!({"general": {"orthogonalprojection": {"width": w, "height": 1000}}});
            put(&d.join("scene.json"), s.to_string().as_bytes());
        };
        write(1000);
        let mut e = Estimator::new(Duration::ZERO);
        assert_eq!(
            e.need(&ds, Instant::now()),
            Need::Pending,
            "asked, never read on the caller"
        );
        let first = wait_known(&mut e, &ds);
        assert_eq!(first, Need::Known(need_mib(&d).unwrap()));
        assert_eq!(e.computed(), 1);
        // asked again (refresh 0): the same files answer from the thread's cache
        for _ in 0..3 {
            e.need(&ds, Instant::now());
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(e.computed(), 1, "unchanged files are not read again");
        // the scene changes (another size and mtime): read again
        write(30000);
        let want = Need::Known(need_mib(&d).unwrap());
        assert_ne!(want, first, "the change changes the estimate");
        assert_eq!(wait_for(&mut e, &ds, want), want);
        assert!(e.computed() >= 2);
        // no scene: none to give
        let none = tmp("cache-none").to_string_lossy().into_owned();
        assert_eq!(wait_known(&mut e, &none), Need::Unknown);
        assert_eq!(e.need("", Instant::now()), Need::Unknown);
    }

    #[test]
    fn the_estimator_remembers_a_bounded_number_of_scenes() {
        let mut e = Estimator::new(REFRESH);
        for i in 0..ESTIMATES_MAX + 10 {
            // each answered before the next (asks in flight are bounded apart)
            assert_eq!(wait_known(&mut e, &format!("/nonexistent/scene-{i}")), Need::Unknown);
        }
        assert_eq!(e.len(), ESTIMATES_MAX);
    }

    #[test]
    fn an_impossible_mip_size_is_an_error_not_an_overflow() {
        let t = build_tex(
            "TEXB0003",
            0,
            0,
            (64, 64),
            13,
            false,
            &[vec![(1 << 31, 1 << 31, 1, 0)]],
        );
        assert!(tex_size(&mut Cursor::new(&t), t.len() as u64).is_err());
    }

    #[test]
    fn a_nonpositive_canvas_takes_the_default() {
        let d = tmp("canvas");
        let scene = json!({"general": {"orthogonalprojection": {"width": -4096, "height": 4096}}});
        std::fs::write(d.join("scene.json"), scene.to_string()).unwrap();
        let p = parts(&d).unwrap();
        assert_eq!(p.scene_mib, 1920.0 * 1080.0 * 4.0 / MIB);
        assert!(p.need_mib() >= BASE_MIB);
    }

    #[test]
    fn a_loose_scene_skips_other_files_whatever_their_names() {
        let d = tmp("names");
        std::fs::write(d.join("scene.json"), "{}").unwrap();
        std::fs::write(d.join("你好"), b"x").unwrap();
        // a fifo named like a texture: opening it would block the read for good
        let fifo = std::ffi::CString::new(d.join("wait.tex").to_string_lossy().as_bytes()).unwrap();
        assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o600) }, 0);
        let (tx, rx) = mpsc::channel();
        let dd = d.clone();
        std::thread::spawn(move || {
            let _ = tx.send(parts(&dd).map(|p| p.textures_mib));
        });
        let got = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("the read never ended");
        assert_eq!(got.unwrap(), 0.0);
    }

    #[test]
    fn a_loose_scenes_changed_texture_is_read_again() {
        let d = tmp("loose-change");
        std::fs::write(d.join("scene.json"), "{}").unwrap();
        std::fs::create_dir_all(d.join("materials")).unwrap();
        let tex = |w: u32| build_tex("TEXB0003", 0, 0, (w, w), 13, false, &[vec![(w, w, 1, 0)]]);
        std::fs::write(d.join("materials/a.tex"), tex(64)).unwrap();
        let ds = d.to_string_lossy().into_owned();
        let mut e = Estimator::new(Duration::ZERO);
        let first = wait_known(&mut e, &ds);
        put(&d.join("materials/a.tex"), &tex(4096));
        let want = Need::Known(need_mib(&d).unwrap());
        assert_ne!(want, first, "the change changes the estimate");
        assert_eq!(wait_for(&mut e, &ds, want), want);
    }

    #[test]
    fn a_read_that_panics_answers_none_and_the_next_still_reads() {
        let bad = tmp(PANICS).to_string_lossy().into_owned();
        let good = tmp("after-panic");
        std::fs::write(good.join("scene.json"), "{}").unwrap();
        let mut e = Estimator::new(REFRESH);
        assert_eq!(wait_known(&mut e, &bad), Need::Unknown);
        let good = good.to_string_lossy().into_owned();
        assert!(matches!(wait_known(&mut e, &good), Need::Known(_)));
    }

    #[test]
    fn a_video_texture_too_large_is_an_error_not_an_overflow() {
        let t = build_tex("TEXB0003", 0, FLAG_VIDEO, (1 << 31, 1 << 31), -1, false, &[]);
        assert!(tex_size(&mut Cursor::new(&t), t.len() as u64).is_err());
    }

    /// An entry cut short after its magics never reads its header from the entry behind it.
    #[test]
    fn a_truncated_texture_never_reads_past_its_entry() {
        // the whole header of a texture of no images: what follows the cut parses as one
        let t = build_tex("TEXB0003", 0, 0, (64, 64), 13, false, &[]);
        assert!(tex_size(&mut Cursor::new(&t), t.len() as u64).is_ok());
        assert!(tex_size(&mut Cursor::new(&t), 18).is_err());
    }

    /// A texture linked into a loose scene counts at its target's length, not the link's.
    #[test]
    fn a_linked_texture_counts_its_target() {
        let d = tmp("linked-tex");
        let outside = tmp("linked-tex-target");
        std::fs::write(d.join("scene.json"), "{}").unwrap();
        std::fs::create_dir_all(d.join("materials")).unwrap();
        let t = build_tex("TEXB0003", 0, 0, (512, 512), 13, false, &[vec![(512, 512, 4096, 0)]]);
        std::fs::write(outside.join("a.tex"), &t).unwrap();
        std::os::unix::fs::symlink(outside.join("a.tex"), d.join("materials/a.tex")).unwrap();
        let p = parts(&d).unwrap();
        assert_eq!(p.textures_mib, 512.0 * 512.0 * 4.0 / MIB);
    }

    /// An FBO scale that overflows the target's size to infinity is no estimate (the guess),
    /// never one no budget fits.
    #[test]
    fn an_overflowing_size_is_no_estimate() {
        let d = tmp("overflow");
        let scene = json!({"objects": [{"image": "models/l.json", "size": "1920 1080",
                                        "effects": [{"file": "effects/e.json"}]}]});
        write_all(
            &d,
            &[
                ("scene.json", scene.to_string()),
                ("effects/e.json", json!({"fbos": [{"scale": 1e-200}]}).to_string()),
            ],
        );
        assert!(need_mib(&d).is_err(), "{:?}", parts(&d));
    }

    /// A loose scene's walk that can't see every file is no estimate: the textures it missed
    /// could be the heaviest.
    #[test]
    fn a_loose_scene_read_in_part_is_no_estimate() {
        use std::os::unix::fs::PermissionsExt;
        let d = tmp("unreadable");
        std::fs::write(d.join("scene.json"), "{}").unwrap();
        let hidden = d.join("materials/hidden");
        std::fs::create_dir_all(&hidden).unwrap();
        std::fs::set_permissions(&hidden, std::fs::Permissions::from_mode(0o000)).unwrap();
        // root reads it anyway: then there is nothing to show
        let readable = std::fs::read_dir(&hidden).is_ok();
        let got = parts(&d);
        std::fs::set_permissions(&hidden, std::fs::Permissions::from_mode(0o755)).unwrap();
        if !readable {
            assert!(got.is_err(), "an unreadable folder: {got:?}");
        }
        let many = tmp("many-files");
        std::fs::write(many.join("scene.json"), "{}").unwrap();
        std::fs::create_dir_all(many.join("m")).unwrap();
        for i in 0..MAX_LOOSE_FILES {
            std::fs::File::create(many.join(format!("m/{i}"))).unwrap();
        }
        assert!(parts(&many).is_err(), "more files than the walk reads");
    }

    /// A read in flight is never asked for again: not by a refresh coming due, nor after its
    /// entry was pushed out of the bounded map.
    #[test]
    fn the_estimator_never_asks_twice_for_a_read_in_flight() {
        let slow = tmp(SLOW);
        std::fs::write(slow.join("scene.json"), "{}").unwrap();
        let slow = slow.to_string_lossy().into_owned();
        let mut e = Estimator::new(Duration::ZERO);
        assert!(matches!(wait_known(&mut e, &slow), Need::Known(_)));
        let sent = e.sent;
        for _ in 0..20 {
            e.need(&slow, Instant::now());
        }
        assert!(e.sent <= sent + 1, "one refresh in flight: {} asks", e.sent - sent);

        let mut e = Estimator::new(REFRESH);
        let now = Instant::now();
        assert_eq!(e.need(&slow, now), Need::Pending);
        // these sort after it: the map pushes it out first
        for i in 0..ESTIMATES_MAX {
            e.need(&format!("{slow}/z/{i}"), now);
        }
        let sent = e.sent;
        assert_eq!(e.need(&slow, now), Need::Pending);
        assert_eq!(e.sent, sent, "pushed out while read, it is still being read");
    }

    /// However many folders are asked for while reads are slow, the asks in flight stay bounded.
    #[test]
    fn the_estimator_bounds_its_asks_in_flight() {
        let mut e = Estimator::new(REFRESH);
        let now = Instant::now();
        for i in 0..4 * ESTIMATES_MAX {
            e.need(&format!("/nonexistent/{SLOW}/{i}"), now);
        }
        assert!(e.sent <= IN_FLIGHT_MAX, "{} asks in flight", e.sent);
    }
}
