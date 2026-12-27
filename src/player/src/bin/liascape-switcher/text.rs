//! The switcher's words: the fonts the app's own text uses (`Inter, system-ui, sans-serif`, as
//! `app/ui/src/index.css` asks for them), found through fontconfig like any desktop app, with fontconfig's own
//! fallbacks for what Inter lacks (a Japanese or Chinese title). A title is split into bidi runs (`unicode-bidi`),
//! each run into stretches of one face, and each stretch shaped (`rustybuzz`) before it is rasterized on the CPU
//! (ab_glyph) into a coverage bitmap plus its blurred copy: the drop shadow that keeps text over a picture readable (the UI's
//! `filter: drop-shadow(0 0 3.5px #000)` over the live wallpaper).

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_void};

use std::ops::Range;

use ab_glyph::{Font, FontRef, GlyphId, PxScale, ScaleFont, VariableFont, point};
use rustybuzz as hb;
use unicode_bidi::BidiInfo;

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

/// A face the rasterizer reads and, once a title needs shaping, the shaper's view of the same mapped bytes.
struct Loaded {
    font: FontRef<'static>,
    data: &'static [u8],
    /// `None` until first asked for; then `Some(None)` when rustybuzz can't read the face. Built lazily so loading a
    /// 20-40 MB fallback face stays the few pages `map` promises.
    shaper: Option<Option<hb::Face<'static>>>,
}

struct Chain {
    weight: Weight,
    cands: Vec<Candidate>,
    loaded: HashMap<usize, Option<Loaded>>,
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
    fn loaded(&mut self, i: usize) -> Option<&mut Loaded> {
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
                Some(Loaded {
                    font: f,
                    data,
                    shaper: None,
                })
            })
            .as_mut()
    }

    fn face(&mut self, i: usize) -> Option<&FontRef<'static>> {
        self.loaded(i).map(|l| &l.font)
    }

    /// The shaper's view of face `i`, on the same weight axis as the rasterizer's.
    fn shaper(&mut self, i: usize) -> Option<&hb::Face<'static>> {
        let weight = self.weight.css();
        let index = self.cands.get(i)?.index;
        let l = self.loaded(i)?;
        l.shaper
            .get_or_insert_with(|| {
                let mut f = hb::Face::from_slice(l.data, index)?;
                f.set_variations(&[hb::Variation {
                    tag: hb::ttf_parser::Tag::from_bytes(b"wght"),
                    value: weight,
                }]);
                Some(f)
            })
            .as_ref()
    }

    /// Font units to pixels for face `i` at a CSS font size of `px`.
    fn unit_px(&mut self, i: usize, px: f32) -> f32 {
        px / self.face(i).and_then(|f| f.units_per_em()).unwrap_or(1000.0)
    }

    fn covers(&mut self, i: usize, c: char) -> bool {
        self.face(i).is_some_and(|f| f.glyph_id(c) != GlyphId(0))
    }

    /// Which face draws `c`: the first in fontconfig's order that has it, else none.
    fn face_for(&mut self, c: char) -> Option<usize> {
        if self.covers(0, c) {
            return Some(0);
        }
        for i in 1..self.cands.len() {
            // SAFETY: the charset belongs to a font set that is never freed
            if self.cands[i].charset.is_null() || unsafe { FcCharSetHasChar(self.cands[i].charset, c as u32) } == 0 {
                continue;
            }
            if self.covers(i, c) {
                return Some(i);
            }
        }
        None
    }
}

/// A glyph placed on the line, in pixels: its face, id, advance and offsets from the pen (y up), and the byte offset its
/// cluster starts at in the text that was shaped.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Placed {
    face: usize,
    id: u16,
    adv: f32,
    dx: f32,
    dy: f32,
    cluster: usize,
}

/// A shaped line, glyphs in visual order left to right.
struct Line {
    glyphs: Vec<Placed>,
    /// Where every cluster starts, as a byte offset into the text that was shaped (any order).
    clusters: Vec<usize>,
}

impl Line {
    fn width(&self) -> f32 {
        self.glyphs.iter().map(|g| g.adv).sum()
    }
}

/// The text's bidi runs in visual order, each with whether it runs right to left (unicode-bidi's own paragraph
/// direction from the first strong character, as a browser's `dir=auto`).
fn bidi_runs(text: &str) -> Vec<(Range<usize>, bool)> {
    let info = BidiInfo::new(text, None);
    let mut out = Vec::new();
    for para in &info.paragraphs {
        let (levels, runs) = info.visual_runs(para, para.range.clone());
        for run in runs {
            let rtl = levels[run.start].is_rtl();
            out.push((run, rtl));
        }
    }
    out
}

/// Characters no font draws but that steer shaping (joiners, bidi marks, variation selectors): they stay in the
/// stretch they are in, the shaper hides them.
fn ignorable(c: char) -> bool {
    matches!(c,
        '\u{AD}' | '\u{34F}' | '\u{61C}' | '\u{180B}'..='\u{180F}' | '\u{200B}'..='\u{200F}'
        | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FE00}'..='\u{FE0F}' | '\u{FEFF}'
        | '\u{E0100}'..='\u{E01EF}')
}

/// Characters that take the face of the stretch they follow when it has them, so a space or a hyphen inside a title
/// doesn't cut one script's word into pieces shaped apart.
fn sticky(c: char) -> bool {
    c.is_whitespace() || c.is_ascii_punctuation() || c == '\u{25CC}'
}

/// Split `range` of `text` into stretches drawn by one face, in logical order. A character no font has is left out
/// (and ends its stretch: it is never drawn as a box).
fn face_runs(chain: &mut Chain, text: &str, range: Range<usize>) -> Vec<(usize, Range<usize>)> {
    let mut out: Vec<(usize, Range<usize>)> = Vec::new();
    let mut open = false; // whether the last stretch still touches the next character
    for (i, c) in text[range.clone()].char_indices() {
        let at = range.start + i;
        let cur = out.last().map(|r| r.0).filter(|_| open);
        let face = if ignorable(c) {
            cur
        } else if sticky(c) && cur.is_some_and(|f| chain.covers(f, c)) {
            cur
        } else {
            chain.face_for(c)
        };
        let Some(face) = face else {
            open = false;
            continue;
        };
        match out.last_mut() {
            Some(last) if open && last.0 == face => last.1.end = at + c.len_utf8(),
            _ => out.push((face, at..at + c.len_utf8())),
        }
        open = true;
    }
    out
}

/// Shape one stretch of a single face and direction: glyphs in visual order (left to right), and the byte offset
/// (into `seg`) each glyph's cluster starts at.
fn shape_stretch(chain: &mut Chain, face: usize, seg: &str, rtl: bool, px: f32) -> (Vec<Placed>, Vec<usize>) {
    let k = chain.unit_px(face, px);
    let mut glyphs = Vec::new();
    let mut clusters = Vec::new();
    if let Some(shaper) = chain.shaper(face) {
        let mut buf = hb::UnicodeBuffer::new();
        buf.push_str(seg);
        // the direction first: guessing only fills in what is not set
        buf.set_direction(if rtl {
            hb::Direction::RightToLeft
        } else {
            hb::Direction::LeftToRight
        });
        buf.guess_segment_properties();
        let out = hb::shape(shaper, &[], buf);
        for (info, pos) in out.glyph_infos().iter().zip(out.glyph_positions()) {
            clusters.push(info.cluster as usize);
            // glyph 0 is the font's box for what it lacks: draw nothing
            if info.glyph_id != 0 {
                glyphs.push(Placed {
                    face,
                    id: info.glyph_id as u16,
                    adv: pos.x_advance as f32 * k,
                    dx: pos.x_offset as f32 * k,
                    dy: pos.y_offset as f32 * k,
                    cluster: info.cluster as usize,
                });
            }
        }
        return (glyphs, clusters);
    }
    // a face rustybuzz can't read: one glyph a character, as before shaping existed
    let Some(f) = chain.face(face) else {
        return (glyphs, clusters);
    };
    let s = f.as_scaled(PxScale::from(px * f.height_unscaled() / f.units_per_em().unwrap_or(1000.0)));
    for (i, c) in seg.char_indices() {
        let id = f.glyph_id(c);
        clusters.push(i);
        glyphs.push(Placed {
            face,
            id: id.0,
            adv: s.h_advance(id),
            dx: 0.0,
            dy: 0.0,
            cluster: i,
        });
    }
    if rtl {
        glyphs.reverse();
    }
    (glyphs, clusters)
}

/// Shape `text` as one line at `px`: bidi runs in visual order, in each its face stretches, each shaped.
fn shape_line(chain: &mut Chain, text: &str, px: f32) -> Line {
    let mut line = Line {
        glyphs: Vec::new(),
        clusters: Vec::new(),
    };
    for (run, rtl) in bidi_runs(text) {
        let mut stretches = face_runs(chain, text, run);
        if rtl {
            stretches.reverse(); // logical order -> left to right
        }
        for (face, range) in stretches {
            let (g, c) = shape_stretch(chain, face, &text[range.clone()], rtl, px);
            line.glyphs.extend(g.into_iter().map(|g| Placed {
                cluster: range.start + g.cluster,
                ..g
            }));
            line.clusters.extend(c.into_iter().map(|c| range.start + c));
        }
    }
    line
}

/// The byte offsets of `text` a cut may fall at: where a cluster starts, never inside one (0 and the end excluded).
fn cut_points(clusters: &[usize], len: usize) -> Vec<usize> {
    let mut v: Vec<usize> = clusters.iter().copied().filter(|&c| c > 0 && c < len).collect();
    v.sort_unstable();
    v.dedup();
    v
}

/// The largest of `points` (ascending) at which `fits` holds, or 0 when none does; `fits` is taken to hold up to
/// some point and fail after it (a longer prefix is never narrower).
fn largest_fitting(points: &[usize], mut fits: impl FnMut(usize) -> bool) -> usize {
    let (mut lo, mut hi) = (0, points.len()); // points[..lo] fit, points[hi..] don't
    while lo < hi {
        let mid = (lo + hi) / 2;
        if fits(points[mid]) {
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    if lo == 0 { 0 } else { points[lo - 1] }
}

/// `text` shaped as one line, cut with "…" when wider than `max_w`: the longest prefix, ending at a cluster start and
/// without trailing spaces, whose shaped width with the "…" fits (the ellipsis is shaped with the prefix, so a joined
/// script's last letter takes the form it has before it). Also how many bytes of `text` are kept.
fn fit_line(chain: &mut Chain, text: &str, px: f32, max_w: f32) -> (Line, usize) {
    let full = shape_line(chain, text, px);
    if full.width() <= max_w || max_w <= 0.0 {
        return (full, text.len());
    }
    let cut = |chain: &mut Chain, k: usize| -> (Line, usize) {
        let kept = text[..k].trim_end();
        let line = shape_line(chain, &format!("{kept}…"), px);
        (line, kept.len())
    };
    let mut points = cut_points(&full.clusters, text.len());
    points.retain(|&k| text.is_char_boundary(k));
    let k = largest_fitting(&points, |k| {
        let (l, _) = cut(chain, k);
        l.width() <= max_w
    });
    let (line, kept) = cut(chain, k);
    (line, kept)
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
/// shadow blurred by `shadow` px (0 = none). Each run is shaped in its bidi order (`shape_line`), so Arabic joins,
/// Hebrew runs right to left and Indic clusters form; the width and the cut come from the shaped advances.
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
    let clean: String = text.chars().filter(|c| !c.is_control()).collect();
    let (line, _) = fit_line(chain, &clean, px, max_w);
    let text_w = line.width();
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
    for g in &line.glyphs {
        let f = chain.face(g.face).expect("loaded");
        let scale = PxScale::from(em_to_scale(f));
        let at = point(x + g.dx, baseline - g.dy);
        if let Some(o) = f.outline_glyph(GlyphId(g.id).with_scale_and_position(scale, at)) {
            let b = o.px_bounds();
            o.draw(|gx, gy, c| {
                let (px_, py) = (b.min.x as i32 + gx as i32, b.min.y as i32 + gy as i32);
                if px_ >= 0 && py >= 0 && (px_ as u32) < w && (py as u32) < h {
                    let at = (py as u32 * w + px_ as u32) as usize;
                    cov[at] = cov[at].max((c.clamp(0.0, 1.0) * 255.0).round() as u8);
                }
            });
        }
        x += g.adv;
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

/// Where the bytes `range` of `text` sit on the line `label` draws of it with the same size and limit: `(from, to)` px
/// from the text's left edge, left to right. One stretch, or more where the text turns direction inside the range. A
/// character shaped into one glyph with its neighbours counts whole, and what the "…" stands for counts as the "…".
pub fn spans(
    fonts: &mut Fonts,
    text: &str,
    px: f32,
    weight: Weight,
    max_w: f32,
    range: Range<usize>,
) -> Vec<(f32, f32)> {
    let mut out: Vec<(f32, f32)> = Vec::new();
    if range.is_empty() {
        return out;
    }
    let (line, _) = fit_line(fonts.chain(weight), text, px, max_w);
    // the cluster the range starts in
    let from = line.clusters.iter().copied().filter(|&c| c <= range.start).max().unwrap_or(0);
    let mut x = 0.0;
    for g in &line.glyphs {
        if g.cluster >= from && g.cluster < range.end {
            match out.last_mut() {
                Some(last) if last.1 == x => last.1 = x + g.adv,
                _ => out.push((x, x + g.adv)),
            }
        }
        x += g.adv;
    }
    out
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

    /// The fonts of this machine when some face covers every character of `sample`; else a SKIP line and none.
    fn fonts_for(sample: &str) -> Option<Fonts> {
        let Ok(mut fonts) = Fonts::load() else {
            eprintln!("SKIP: fontconfig names no font here");
            return None;
        };
        let chain = fonts.chain(Weight::Regular);
        if let Some(c) = sample.chars().find(|&c| chain.face_for(c).is_none()) {
            eprintln!("SKIP: no font here has U+{:04X}", c as u32);
            return None;
        }
        Some(fonts)
    }

    /// (face, glyph id) of `c` as a plain cmap lookup, no shaping.
    fn cmap(chain: &mut Chain, c: char) -> (usize, u16) {
        let fi = chain.face_for(c).expect("covered");
        (fi, chain.face(fi).unwrap().glyph_id(c).0)
    }

    fn ids(line: &Line) -> Vec<(usize, u16)> {
        line.glyphs.iter().map(|g| (g.face, g.id)).collect()
    }

    #[test]
    fn bidi_runs_come_out_in_visual_order() {
        assert_eq!(bidi_runs("abc"), vec![(0..3, false)]);
        assert_eq!(bidi_runs("שלום"), vec![(0..8, true)]);
        // a left to right paragraph with a Hebrew word: three runs, left to right as they read
        assert_eq!(
            bidi_runs("abc שלום def"),
            vec![(0..4, false), (4..12, true), (12..16, false)]
        );
        // a right to left paragraph (its first strong character is Hebrew) with a Latin word at its end: the Latin
        // run is drawn to the left of the Hebrew one
        assert_eq!(bidi_runs("שלום abc"), vec![(9..12, false), (0..9, true)]);
        assert!(bidi_runs("").is_empty());
    }

    #[test]
    fn a_cut_falls_only_on_a_cluster_start() {
        // glyph clusters as the shaper reports them: a ligature of two characters (4 bytes) shares one start
        assert_eq!(cut_points(&[4, 0, 0, 8, 4], 12), vec![4, 8]);
        assert_eq!(cut_points(&[0, 12, 3], 12), vec![3], "neither end is a cut");
        assert!(cut_points(&[], 5).is_empty());
    }

    #[test]
    fn the_largest_cut_that_fits_is_found() {
        let points = [2, 5, 9, 14, 20];
        for limit in 0..25 {
            let got = largest_fitting(&points, |k| k <= limit);
            let want = points.iter().copied().filter(|&k| k <= limit).max().unwrap_or(0);
            assert_eq!(got, want, "limit {limit}");
        }
        assert_eq!(largest_fitting(&[], |_| true), 0);
    }

    #[test]
    fn joiners_and_spaces_stay_in_their_stretch() {
        assert!(ignorable('\u{200D}') && ignorable('\u{200C}') && ignorable('\u{200F}') && ignorable('\u{FE0F}'));
        assert!(!ignorable('a') && !ignorable('ل'));
        assert!(sticky(' ') && sticky('-') && !sticky('a') && !sticky('ل'));
    }

    #[test]
    fn arabic_letters_join_and_ligate() {
        let Some(mut fonts) = fonts_for("لاسلام") else { return };
        let chain = fonts.chain(Weight::Regular);
        // lam + alef is one ligature glyph in every Arabic font, never two letters side by side
        let lam_alef = shape_line(chain, "لا", 32.0);
        assert_eq!(lam_alef.glyphs.len(), 1, "one ligature glyph: {:?}", lam_alef.glyphs);
        // the letters of a word take their joined forms: other glyphs than the isolated ones a cmap lookup gives,
        // and right to left (the first letter is the rightmost glyph)
        let word = shape_line(chain, "سلام", 32.0);
        let isolated: Vec<_> = "سلام".chars().rev().map(|c| cmap(chain, c)).collect();
        assert_ne!(ids(&word), isolated, "joined forms, not the isolated ones");
        assert_ne!(word.glyphs.last().unwrap().id, isolated.last().unwrap().1, "the first letter takes its initial form");
    }

    #[test]
    fn hebrew_is_laid_right_to_left() {
        let Some(mut fonts) = fonts_for("אבג") else { return };
        let chain = fonts.chain(Weight::Regular);
        let line = shape_line(chain, "אבג", 32.0);
        let want: Vec<_> = "גבא".chars().map(|c| cmap(chain, c)).collect();
        assert_eq!(ids(&line), want, "the first letter is the rightmost glyph");
        assert!(line.glyphs.iter().all(|g| g.adv > 0.0));
    }

    #[test]
    fn a_mixed_title_follows_the_bidi_order() {
        let Some(mut fonts) = fonts_for("abc אבג def") else { return };
        let chain = fonts.chain(Weight::Regular);
        let line = shape_line(chain, "abc אבג def", 32.0);
        let want: Vec<_> = "abc גבא def".chars().map(|c| cmap(chain, c)).collect();
        assert_eq!(ids(&line), want);
        // and a right to left paragraph: the Latin word at its end sits on the left
        let Some(_) = fonts_for("אבג abc") else { return };
        let line = shape_line(chain, "אבג abc", 32.0);
        let mut want: Vec<_> = "abc גבא".chars().map(|c| cmap(chain, c)).collect();
        // the space between them belongs to the Hebrew run (the right to left paragraph's), so it takes that run's
        // face when it has a space, which keeps the run's stretch whole
        let hebrew = want[4].0;
        if chain.covers(hebrew, ' ') {
            want[3] = (hebrew, chain.face(hebrew).unwrap().glyph_id(' ').0);
        }
        assert_eq!(ids(&line), want);
    }

    #[test]
    fn a_right_to_left_title_puts_its_first_word_on_the_right_and_its_ellipsis_on_the_left() {
        for title in ["שלום עולם יפה ונהדר מאוד", "السلام عليكم ورحمة الله وبركاته"] {
            let Some(mut fonts) = fonts_for(&format!("{title}…")) else { continue };
            let chain = fonts.chain(Weight::Regular);
            let px = 20.0;
            let words: Vec<&str> = title.split(' ').collect();
            let full = ids(&shape_line(chain, title, px));
            let first = ids(&shape_line(chain, words[0], px));
            let last = ids(&shape_line(chain, words[words.len() - 1], px));
            // the line, left to right, starts with the last word and ends with the first
            assert_eq!(full[..last.len()], last[..], "{title}: the last word is on the left");
            assert_eq!(full[full.len() - first.len()..], first[..], "{title}: the first word is on the right");
            // cut: the first words stay on the right and the ellipsis is the leftmost glyph
            let max_w = shape_line(chain, title, px).width() * 0.6;
            let (cut, kept) = fit_line(chain, title, px, max_w);
            let cut = ids(&cut);
            assert!(kept < title.len());
            assert_eq!(cut[0], cmap(chain, '…'), "{title}: the ellipsis is the leftmost glyph");
            assert_eq!(cut[cut.len() - first.len()..], first[..], "{title}: the first word is still on the right");
        }
    }

    #[test]
    fn clusters_are_byte_offsets_of_the_shaped_text() {
        let Some(mut fonts) = fonts_for("אבג") else { return };
        let chain = fonts.chain(Weight::Regular);
        let line = shape_line(chain, "אבג", 32.0);
        let mut c = line.clusters.clone();
        c.sort_unstable();
        assert_eq!(c, vec![0, 2, 4], "each letter is two bytes");
    }

    /// `spans` of `range` in `text` at 20 px, no limit.
    fn at(fonts: &mut Fonts, text: &str, range: Range<usize>) -> Vec<(f32, f32)> {
        spans(fonts, text, 20.0, Weight::Regular, f32::MAX, range)
    }

    fn close(got: &[(f32, f32)], want: &[(f32, f32)]) {
        let near = |a: f32, b: f32| (a - b).abs() < 0.01;
        assert!(
            got.len() == want.len() && got.iter().zip(want).all(|(g, w)| near(g.0, w.0) && near(g.1, w.1)),
            "{got:?}, want {want:?}"
        );
    }

    #[test]
    fn a_marked_range_sits_under_its_own_characters() {
        let Some(mut fonts) = fonts_for("にほんご") else { return };
        let text = "にほんご";
        let w = |fonts: &mut Fonts, s: &str| shape_line(fonts.chain(Weight::Regular), s, 20.0).width();
        let (one, three, all) = (w(&mut fonts, "に"), w(&mut fonts, "にほん"), w(&mut fonts, text));
        assert!(one > 0.0 && one < three && three < all);
        close(&at(&mut fonts, text, 3..9), &[(one, three)]);
        close(&at(&mut fonts, text, 0..text.len()), &[(0.0, all)]);
        close(&at(&mut fonts, text, 9..12), &[(three, all)]);
        assert!(at(&mut fonts, text, 3..3).is_empty(), "an empty range marks nothing");
        assert!(at(&mut fonts, "", 0..0).is_empty());
        // a range that starts inside a character takes it whole, never a panic
        close(&at(&mut fonts, text, 4..9), &[(one, three)]);
    }

    #[test]
    fn a_marked_range_follows_the_bidi_order() {
        let Some(mut fonts) = fonts_for("abc אבג") else { return };
        let ls = |fonts: &mut Fonts, s: &str| shape_line(fonts.chain(Weight::Regular), s, 20.0).glyphs;
        let hebrew = ls(&mut fonts, "אבג");
        let all: f32 = hebrew.iter().map(|g| g.adv).sum();
        // the first letter is the rightmost one
        close(&at(&mut fonts, "אבג", 0..2), &[(all - hebrew[2].adv, all)]);
        // "c " and the first Hebrew letter: apart on the line, two stretches
        let two = at(&mut fonts, "abc אבג", 2..6);
        assert_eq!(two.len(), 2, "{two:?}");
        assert!(two[0].1 < two[1].0);
    }

    #[test]
    fn a_marked_range_stays_on_a_cut_line() {
        let Some(mut fonts) = fonts_for("にほんご…") else { return };
        let text = "にほんご".repeat(6);
        let max_w = 120.0;
        let (line, kept) = fit_line(fonts.chain(Weight::Regular), &text, 20.0, max_w);
        let w = line.width();
        assert!(kept < text.len() && w <= max_w);
        let whole = spans(&mut fonts, &text, 20.0, Weight::Regular, max_w, 0..text.len());
        close(&whole, &[(0.0, w)]);
        // only the part past the cut: the ellipsis stands for it
        let past = spans(&mut fonts, &text, 20.0, Weight::Regular, max_w, text.len() - 3..text.len());
        close(&past, &[(w - line.glyphs.last().unwrap().adv, w)]);
    }

    #[test]
    fn the_label_is_as_wide_as_its_shaped_advances() {
        let Some(mut fonts) = fonts_for("لا سلام abc אבג") else { return };
        let title = "لا سلام abc אבג";
        let want = shape_line(fonts.chain(Weight::Regular), title, 20.0).width();
        let l = label(&mut fonts, title, 20.0, Weight::Regular, f32::MAX, 0.0);
        assert!((l.text_w - want).abs() < 1e-3, "{} vs {want}", l.text_w);
        assert!(l.w as f32 >= want, "the bitmap holds the whole line");
    }

    /// Cut `title` at several widths and check what the cut promises: it fits, ends in the ellipsis, keeps no space
    /// before it, is the longest that fits, and falls on a cluster start (`step` is the bytes a cluster must be a
    /// multiple of, 1 for none).
    fn check_cuts(title: &str, step: usize) {
        let mut fonts = fonts_for(&format!("{title}…")).expect("checked by the caller");
        let chain = fonts.chain(Weight::Regular);
        let px = 20.0;
        let full = shape_line(chain, title, px);
        let points = cut_points(&full.clusters, title.len());
        let ell = cmap(chain, '…');
        for tenth in 2..10 {
            let max_w = full.width() * tenth as f32 / 10.0;
            let (line, kept) = fit_line(chain, title, px, max_w);
            assert!(line.width() <= max_w + 1e-3, "{title}: {} > {max_w}", line.width());
            assert!(kept < title.len(), "{title}: cut at {tenth}/10");
            assert!(kept % step == 0, "{title}: cut at byte {kept} splits a cluster");
            assert!(kept == 0 || points.contains(&kept), "{title}: byte {kept} is not a cluster start");
            assert_eq!(&title[..kept], title[..kept].trim_end(),"{title}: a space before the ellipsis");
            let got = ids(&line);
            assert!(
                got.first() == Some(&ell) || got.last() == Some(&ell),
                "{title}: the ellipsis is at the line's end edge"
            );
            // the longest cut: the next cluster start doesn't fit
            if let Some(&next) = points.iter().find(|&&p| p > kept) {
                let longer = shape_line(chain, &format!("{}…", title[..next].trim_end()), px);
                assert!(
                    longer.width() > max_w || title[..next].trim_end().len() == kept,
                    "{title}: byte {next} would fit in {max_w}"
                );
            }
        }
        // wide enough: nothing is cut
        let (line, kept) = fit_line(chain, title, px, full.width() + 1.0);
        assert_eq!((kept, line.glyphs.len()), (title.len(), full.glyphs.len()));
    }

    #[test]
    fn a_latin_title_is_cut_with_an_ellipsis() {
        let t = "Hello wonderful world of wallpapers";
        if fonts_for(t).is_some() {
            check_cuts(t, 1);
        }
    }

    #[test]
    fn an_arabic_cut_never_splits_a_ligature() {
        // every pair is a lam-alef ligature: a cut between its letters would split a cluster of 4 bytes
        let t = "لالالالالالالالا";
        if fonts_for(&format!("{t}…")).is_some() {
            check_cuts(t, 4);
        }
        let t = "السلام عليكم ورحمة الله وبركاته";
        if fonts_for(&format!("{t}…")).is_some() {
            check_cuts(t, 1);
        }
    }

    #[test]
    fn indic_and_thai_titles_are_cut_between_clusters() {
        for t in ["क्षत्रिय क्षत्रिय क्षत्रिय", "ที่นี่คือบ้านของฉันที่นี่"] {
            if fonts_for(&format!("{t}…")).is_some() {
                check_cuts(t, 1);
            }
        }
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
