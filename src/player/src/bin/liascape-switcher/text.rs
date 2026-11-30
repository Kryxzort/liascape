//! The switcher's words: the fonts the app's own text uses (`Inter, system-ui, sans-serif`, as
//! `app/ui/src/index.css` asks for them), found through fontconfig like any desktop app, with fontconfig's own
//! fallbacks for what Inter lacks (a Japanese or Chinese title). Each label is rasterized on the CPU (ab_glyph) into
//! a coverage bitmap plus its blurred copy: the drop shadow that keeps text over a picture readable (the UI's
//! `filter: drop-shadow(0 0 3.5px #000)` over the live wallpaper).

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_void};

use ab_glyph::{Font, FontRef, GlyphId, PxScale, ScaleFont, VariableFont, point};

#[repr(C)]
struct FcFontSet {
    nfont: c_int,
    sfont: c_int,
    fonts: *mut *mut c_void,
}

// fontconfig: linked for this binary only (build.rs `switcher_link`)
unsafe extern "C" {
    fn FcInitLoadConfigAndFonts() -> *mut c_void;
    fn FcNameParse(name: *const c_char) -> *mut c_void;
    fn FcConfigSubstitute(config: *mut c_void, p: *mut c_void, kind: c_int) -> c_int;
    fn FcDefaultSubstitute(p: *mut c_void);
    fn FcFontSort(
        config: *mut c_void,
        p: *mut c_void,
        trim: c_int,
        csp: *mut *mut c_void,
        result: *mut c_int,
    ) -> *mut FcFontSet;
    fn FcPatternGetString(p: *const c_void, object: *const c_char, n: c_int, s: *mut *const c_char) -> c_int;
    fn FcPatternGetInteger(p: *const c_void, object: *const c_char, n: c_int, i: *mut c_int) -> c_int;
    fn FcPatternGetCharSet(p: *const c_void, object: *const c_char, n: c_int, c: *mut *mut c_void) -> c_int;
    fn FcCharSetHasChar(fcs: *const c_void, ucs4: u32) -> c_int;
    fn FcPatternDestroy(p: *mut c_void);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Weight {
    Regular,
    Medium,
    SemiBold,
}

impl Weight {
    fn css(self) -> f32 {
        match self {
            Weight::Regular => 400.0,
            Weight::Medium => 500.0,
            Weight::SemiBold => 600.0,
        }
    }
    fn fontconfig(self) -> u32 {
        match self {
            Weight::Regular => 80,
            Weight::Medium => 100,
            Weight::SemiBold => 180,
        }
    }
}

struct Candidate {
    path: String,
    index: u32,
    /// Owned by the font set fontconfig sorted, which lives as long as the process.
    charset: *const c_void,
}

struct Chain {
    weight: Weight,
    cands: Vec<Candidate>,
    loaded: HashMap<usize, Option<FontRef<'static>>>,
}

/// Every font chain the labels use, one per weight, its faces loaded as they are first needed.
pub struct Fonts {
    chains: Vec<Chain>,
}

// The fontconfig pointers are only read, from one thread at a time (built on the loader, then used by the loop).
unsafe impl Send for Fonts {}

impl Fonts {
    /// Ask fontconfig (tens of ms the first time: the caller runs it beside the window's start).
    pub fn load() -> Result<Fonts, String> {
        // SAFETY: plain fontconfig calls; the config and the sorted sets are never freed (they live for the process)
        let config = unsafe { FcInitLoadConfigAndFonts() };
        if config.is_null() {
            return Err("fontconfig couldn't load its configuration".into());
        }
        let mut chains = Vec::new();
        for weight in [Weight::Regular, Weight::Medium, Weight::SemiBold] {
            let name = CString::new(format!("Inter,system-ui,sans-serif:weight={}", weight.fontconfig())).unwrap();
            let mut cands = Vec::new();
            unsafe {
                let pat = FcNameParse(name.as_ptr());
                if pat.is_null() {
                    continue;
                }
                FcConfigSubstitute(config, pat, 0);
                FcDefaultSubstitute(pat);
                let mut result = 0;
                let set = FcFontSort(config, pat, 1, std::ptr::null_mut(), &mut result);
                FcPatternDestroy(pat);
                if set.is_null() {
                    continue;
                }
                for i in 0..(*set).nfont.max(0) as usize {
                    let f = *(*set).fonts.add(i);
                    let mut file: *const c_char = std::ptr::null();
                    if FcPatternGetString(f, c"file".as_ptr(), 0, &mut file) != 0 || file.is_null() {
                        continue;
                    }
                    let mut index = 0;
                    FcPatternGetInteger(f, c"index".as_ptr(), 0, &mut index);
                    let mut cs: *mut c_void = std::ptr::null_mut();
                    FcPatternGetCharSet(f, c"charset".as_ptr(), 0, &mut cs);
                    let path = CStr::from_ptr(file).to_string_lossy().into_owned();
                    // a colour-bitmap emoji font has no outlines to draw
                    if path.to_ascii_lowercase().contains("emoji") {
                        continue;
                    }
                    cands.push(Candidate {
                        path,
                        index: index.max(0) as u32,
                        charset: cs,
                    });
                }
            }
            if cands.is_empty() {
                continue;
            }
            chains.push(Chain {
                weight,
                cands,
                loaded: HashMap::new(),
            });
        }
        if chains.is_empty() {
            return Err("fontconfig found no font for Inter or sans-serif".into());
        }
        let mut f = Fonts { chains };
        // the first face of each chain now, off the loop
        for c in &mut f.chains {
            c.face(0);
        }
        if f.chains.iter_mut().all(|c| c.face(0).is_none()) {
            return Err("no font fontconfig named could be read".into());
        }
        Ok(f)
    }

    fn chain(&mut self, w: Weight) -> &mut Chain {
        let i = self.chains.iter().position(|c| c.weight == w).unwrap_or(0);
        &mut self.chains[i]
    }
}

impl Chain {
    fn face(&mut self, i: usize) -> Option<&FontRef<'static>> {
        let weight = self.weight.css();
        let cand = self.cands.get(i)?;
        self.loaded
            .entry(i)
            .or_insert_with(|| {
                let data = map(&cand.path)?;
                let Ok(mut f) = FontRef::try_from_slice_and_index(data, cand.index) else {
                    unmap(data);
                    return None;
                };
                // a variable font (Inter's own): its weight axis; a static one ignores it
                f.set_variation(b"wght", weight);
                Some(f)
            })
            .as_ref()
    }

    /// Which face draws `c`: the first in fontconfig's order that has it, else none.
    fn face_for(&mut self, c: char) -> Option<usize> {
        if let Some(f) = self.face(0)
            && f.glyph_id(c) != GlyphId(0)
        {
            return Some(0);
        }
        for i in 1..self.cands.len() {
            // SAFETY: the charset belongs to a font set that is never freed
            if self.cands[i].charset.is_null() || unsafe { FcCharSetHasChar(self.cands[i].charset, c as u32) } == 0 {
                continue;
            }
            if let Some(f) = self.face(i)
                && f.glyph_id(c) != GlyphId(0)
            {
                return Some(i);
            }
        }
        None
    }
}

/// A font file mapped read-only for the rest of the process, as FreeType maps fonts: a face then costs the pages its
/// tables and glyphs touch, never a read of the whole file on the loop the first time a title needs it (a CJK fallback
/// is 20-40 MB). Never unmapped once it holds a face: the process `_exit`s. A font file rewritten in place while mapped
/// would fault; packages replace theirs (a new file), which leaves the mapping valid.
/// Guard: tests::a_fallback_face_is_mapped_not_read_whole
fn map(path: &str) -> Option<&'static [u8]> {
    use std::os::fd::AsRawFd;
    let f = std::fs::File::open(path).ok()?;
    let len = usize::try_from(f.metadata().ok()?.len()).ok().filter(|&l| l > 0)?;
    // SAFETY: a private read-only mapping of the whole file; it outlives the fd, and is never unmapped while a face
    // borrows it, so the 'static slice stays valid
    let p = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            len,
            libc::PROT_READ,
            libc::MAP_PRIVATE,
            f.as_raw_fd(),
            0,
        )
    };
    if p == libc::MAP_FAILED {
        return None;
    }
    Some(unsafe { std::slice::from_raw_parts(p.cast::<u8>(), len) })
}

/// Give back a mapping no face took (a file the rasterizer can't read).
fn unmap(data: &'static [u8]) {
    // SAFETY: `data` is a whole mapping from `map` that nothing else borrows
    unsafe { libc::munmap(data.as_ptr().cast_mut().cast(), data.len()) };
}

/// One rasterized line of text: `data` is 2 bytes a pixel, the coverage and its blurred shadow, `pad` pixels of room
/// on every side for the shadow. `w`/`h` include the pad.
pub struct Label {
    pub w: u32,
    pub h: u32,
    pub pad: u32,
    /// The text's own width (no pad), after any ellipsis.
    pub text_w: f32,
    pub data: Vec<u8>,
}

/// Lay `text` out on one line at `px` (CSS px × the output's scale), cut with "…" past `max_w`, and rasterize it with a
/// shadow blurred by `shadow` px (0 = none).
pub fn label(fonts: &mut Fonts, text: &str, px: f32, weight: Weight, max_w: f32, shadow: f32) -> Label {
    let chain = fonts.chain(weight);
    let Some(primary) = chain.face(0) else {
        return Label {
            w: 1,
            h: 1,
            pad: 0,
            text_w: 0.0,
            data: vec![0, 0],
        };
    };
    // CSS font-size is the em; ab_glyph's PxScale is the ascent-to-descent height
    let em_to_scale = |f: &FontRef| px * f.height_unscaled() / f.units_per_em().unwrap_or(1000.0);
    let (ascent, descent) = {
        let s = primary.as_scaled(PxScale::from(em_to_scale(primary)));
        (s.ascent(), s.descent())
    };
    // (face, glyph, advance) for every char that some font draws
    let mut glyphs: Vec<(usize, GlyphId, f32)> = Vec::new();
    for c in text.chars().filter(|c| !c.is_control()) {
        let Some(fi) = chain.face_for(c) else { continue };
        let f = chain.face(fi).expect("loaded by face_for");
        let s = f.as_scaled(PxScale::from(em_to_scale(f)));
        let id = f.glyph_id(c);
        glyphs.push((fi, id, s.h_advance(id)));
    }
    let width = |g: &[(usize, GlyphId, f32)], chain: &mut Chain| -> f32 {
        let mut w = 0.0;
        for (i, &(fi, id, adv)) in g.iter().enumerate() {
            w += adv;
            if let Some(&(fj, next, _)) = g.get(i + 1)
                && fj == fi
                && let Some(f) = chain.face(fi)
            {
                w += f.as_scaled(PxScale::from(em_to_scale(f))).kern(id, next);
            }
        }
        w
    };
    let mut text_w = width(&glyphs, chain);
    if text_w > max_w && max_w > 0.0 {
        let ell = chain.face_for('…').map(|fi| {
            let f = chain.face(fi).unwrap();
            let id = f.glyph_id('…');
            (fi, id, f.as_scaled(PxScale::from(em_to_scale(f))).h_advance(id))
        });
        let ell_w = ell.map(|e| e.2).unwrap_or(0.0);
        while !glyphs.is_empty() && width(&glyphs, chain) + ell_w > max_w {
            glyphs.pop();
        }
        // no space before the ellipsis
        while glyphs
            .last()
            .is_some_and(|&(fi, id, _)| chain.face(fi).is_some_and(|f| f.glyph_id(' ') == id))
        {
            glyphs.pop();
        }
        if let Some(e) = ell {
            glyphs.push(e);
        }
        text_w = width(&glyphs, chain);
    }
    let pad = if shadow > 0.0 {
        (shadow * 2.5).ceil() as u32 + 1
    } else {
        1
    };
    let line_h = (ascent - descent).ceil().max(1.0);
    let (w, h) = (text_w.ceil() as u32 + 2 * pad + 1, line_h as u32 + 2 * pad);
    let mut cov = vec![0u8; (w * h) as usize];
    let baseline = pad as f32 + ascent;
    let mut x = pad as f32;
    for (i, &(fi, id, adv)) in glyphs.iter().enumerate() {
        let f = chain.face(fi).expect("loaded");
        let scale = PxScale::from(em_to_scale(f));
        let g = id.with_scale_and_position(scale, point(x, baseline));
        if let Some(o) = f.outline_glyph(g) {
            let b = o.px_bounds();
            o.draw(|gx, gy, c| {
                let (px_, py) = (b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32);
                if px_ >= 0 && py >= 0 && (px_ as u32) < w && (py as u32) < h {
                    let at = (py as u32 * w + px_ as u32) as usize;
                    cov[at] = cov[at].max((c.clamp(0.0, 1.0) * 255.0).round() as u8);
                }
            });
        }
        x += adv;
        if let Some(&(fj, next, _)) = glyphs.get(i + 1)
            && fj == fi
        {
            x += f.as_scaled(scale).kern(id, next);
        }
    }
    let shadow_map = if shadow > 0.0 {
        blur(&cov, w as usize, h as usize, shadow)
    } else {
        vec![0; cov.len()]
    };
    let mut data = Vec::with_capacity(cov.len() * 2);
    for (c, s) in cov.iter().zip(&shadow_map) {
        data.push(*c);
        data.push(*s);
    }
    Label {
        w,
        h,
        pad,
        text_w,
        data,
    }
}

/// A gaussian blur of standard deviation `sigma` px, as three box blurs (each pass both ways).
pub fn blur(src: &[u8], w: usize, h: usize, sigma: f32) -> Vec<u8> {
    let r = (((12.0 * sigma * sigma / 3.0) + 1.0).sqrt() / 2.0).round().max(1.0) as usize;
    let mut a: Vec<f32> = src.iter().map(|&v| v as f32).collect();
    let mut b = vec![0f32; a.len()];
    for _ in 0..3 {
        box_pass(&a, &mut b, w, h, r, true);
        box_pass(&b, &mut a, w, h, r, false);
    }
    a.iter().map(|&v| v.round().clamp(0.0, 255.0) as u8).collect()
}

fn box_pass(src: &[f32], dst: &mut [f32], w: usize, h: usize, r: usize, horizontal: bool) {
    let (n, lines) = if horizontal { (w, h) } else { (h, w) };
    let at = |line: usize, i: usize| if horizontal { line * w + i } else { i * w + line };
    let norm = 1.0 / (2 * r + 1) as f32;
    for line in 0..lines {
        let mut sum = 0.0;
        for i in 0..=r.min(n.saturating_sub(1)) {
            sum += src[at(line, i)];
        }
        for i in 0..n {
            dst[at(line, i)] = sum * norm;
            if i + r + 1 < n {
                sum += src[at(line, i + r + 1)];
            }
            if i >= r {
                sum -= src[at(line, i - r)];
            }
        }
    }
}

/// lucide's `search` icon (a circle r 8 at 11,11 and a stroke from 16.65,16.65 to 21,21 in a 24-unit box, 2 wide,
/// round caps) as coverage, `size` px square, in the label layout (2 bytes a pixel, no shadow).
pub fn search_icon(size: u32) -> Label {
    let s = size as f32 / 24.0;
    let mut data = Vec::with_capacity((size * size * 2) as usize);
    for y in 0..size {
        for x in 0..size {
            let (px, py) = ((x as f32 + 0.5) / s, (y as f32 + 0.5) / s);
            let ring = (((px - 11.0).powi(2) + (py - 11.0).powi(2)).sqrt() - 8.0).abs() - 1.0;
            let seg = {
                let (ax, ay, bx, by) = (16.65f32, 16.65f32, 21.0f32, 21.0f32);
                let (dx, dy) = (bx - ax, by - ay);
                let t = (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                ((px - ax - t * dx).powi(2) + (py - ay - t * dy).powi(2)).sqrt() - 1.0
            };
            let d = ring.min(seg) * s; // in px
            let c = (0.5 - d).clamp(0.0, 1.0);
            data.push((c * 255.0).round() as u8);
            data.push(0);
        }
    }
    Label {
        w: size,
        h: size,
        pad: 0,
        text_w: size as f32,
        data,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bytes this thread has read through read(2) and its kin (`/proc/thread-self/io`); a mapped file's pages don't
    /// count.
    fn read_bytes() -> u64 {
        std::fs::read_to_string("/proc/thread-self/io")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find_map(|l| l.strip_prefix("rchar: ").and_then(|v| v.trim().parse().ok()))
            })
            .expect("/proc/thread-self/io")
    }

    #[test]
    fn a_fallback_face_is_mapped_not_read_whole() {
        // A face loads on the loop the first time a title needs a character the first face lacks (a CJK title: a
        // 20-40 MB font): it must cost the pages its tables touch, not a read of the whole file.
        let Ok(mut fonts) = Fonts::load() else {
            eprintln!("SKIP: fontconfig names no font here");
            return;
        };
        let chain = &mut fonts.chains[0];
        let mut by_size: Vec<(usize, u64)> = (1..chain.cands.len())
            .filter_map(|i| std::fs::metadata(&chain.cands[i].path).ok().map(|m| (i, m.len())))
            .filter(|&(_, size)| size >= 256 * 1024)
            .collect();
        by_size.sort_by_key(|&(_, size)| std::cmp::Reverse(size));
        for (i, size) in by_size {
            let before = read_bytes();
            if chain.face(i).is_none() {
                continue; // a format the rasterizer can't read: the next one
            }
            let read = read_bytes() - before;
            assert!(
                read < size / 8,
                "loading {} ({size} bytes) read {read} bytes: map the file instead",
                chain.cands[i].path
            );
            return;
        }
        eprintln!("SKIP: no fallback face of 256 KiB or more that loads here");
    }

    #[test]
    fn blur_keeps_the_ink_and_spreads_it() {
        let (w, h) = (21, 21);
        let mut src = vec![0u8; w * h];
        src[10 * w + 10] = 255;
        let out = blur(&src, w, h, 2.0);
        let total: u32 = out.iter().map(|&v| v as u32).sum();
        assert!((200..=300).contains(&total), "the ink stays about the same: {total}");
        assert!(out[10 * w + 10] < 255 && out[10 * w + 12] > 0, "spread around the dot");
        assert_eq!(out[0], 0, "but not far");
    }

    #[test]
    fn the_search_icon_draws_a_ring_and_its_handle() {
        let l = search_icon(24);
        let at = |x: u32, y: u32| l.data[((y * 24 + x) * 2) as usize];
        assert!(at(11, 3) > 200, "the ring's top");
        assert!(at(11, 11) == 0, "the ring's middle is empty");
        assert!(at(19, 19) > 200, "the handle");
    }
}
