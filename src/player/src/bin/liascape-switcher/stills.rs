//! The grid's pictures: each card's still (a JPEG or a PNG) decoded on two worker threads and scaled there to cover the
//! grid card, then uploaded as a plain texture on the loop: no libmpv core per card. A card with no JPEG or PNG (only a
//! GIF, a WebP or a video) gets a first frame of it, made by the CLI on the same workers (`data::first_frame`, the
//! Library's own cache), so at most two ffmpeg runs at once and the loop never waits on one. Only the cards in view and the
//! rows beside them are asked for, the picked card's first, and the textures stay under `BUDGET_BYTES` (those longest
//! out of view go first). With the one live preview of the picked card (`tiles.rs`), that bounds what the grid holds in
//! VRAM. Guard: scripts/test-switcher.sh § drive "the grid: …stills"

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex};

use calloop::channel::Sender;

use crate::app::Msg;
use crate::data::Preview;
use crate::render::{Texture, delete_texture, texture};

/// What a card's picture comes from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pic<'a> {
    /// A JPEG or a PNG, decoded as it is.
    Still(&'a str),
    /// A GIF, a WebP or a video: its first frame, made first.
    FrameOf(&'a str),
}

impl<'a> Pic<'a> {
    /// A card's picture: its JPEG or PNG, else a first frame of what it has. Guard: tests::a_card_without_a_jpeg_*
    pub fn of(p: &'a Preview) -> Option<Pic<'a>> {
        p.card.as_deref().map(Pic::Still).or(p.frame_of.as_deref().map(Pic::FrameOf))
    }
}

/// The still textures' memory at most (RGBA8 at the grid card's size: about 180 KB a card on a 1080p screen, 260 such
/// cards; 750 KB and 64 cards at 4K and scale 2, more than a 4K grid shows).
pub const BUDGET_BYTES: usize = 48 << 20;
/// A still bigger than this is never read (a picture wallpaper's own file can be one): its card keeps its fill.
const MAX_FILE: u64 = 32 << 20;
const WORKERS: usize = 2;

pub struct Still {
    pub tex: Texture,
    /// When it arrived (ms on the switcher's clock): the picture fades in from there.
    pub shown_at: f64,
    used: u64,
}

struct Queue {
    /// What the workers decode next, the nearest the picked card first.
    want: VecDeque<(usize, String, bool)>,
    size: (u32, u32),
}

pub struct Stills {
    size: (u32, u32),
    done: HashMap<usize, Still>,
    /// No still, or one that won't decode: the card keeps its fill.
    failed: HashSet<usize>,
    /// Queued or being decoded.
    asked: HashSet<usize>,
    queue: Arc<(Mutex<Queue>, Condvar)>,
    tx: Sender<Msg>,
    started: bool,
    tick: u64,
    last_want: Vec<usize>,
}

impl Stills {
    pub fn new(tx: Sender<Msg>) -> Stills {
        Stills {
            size: (16, 9),
            done: HashMap::new(),
            failed: HashSet::new(),
            asked: HashSet::new(),
            queue: Arc::new((
                Mutex::new(Queue {
                    want: VecDeque::new(),
                    size: (16, 9),
                }),
                Condvar::new(),
            )),
            tx,
            started: false,
            tick: 0,
            last_want: Vec::new(),
        }
    }

    pub fn get(&self, item: usize) -> Option<&Still> {
        self.done.get(&item)
    }

    pub fn count(&self) -> usize {
        self.done.len()
    }

    /// How many stills fit the budget at the current size.
    pub fn cap(&self) -> usize {
        cap(self.size)
    }

    /// The grid card's size (px): a change drops every still, to be decoded again at the new size.
    pub fn set_size(&mut self, gl: &glow::Context, w: u32, h: u32) {
        let size = (w.max(16), h.max(9));
        if size == self.size {
            return;
        }
        self.size = size;
        for (_, s) in self.done.drain() {
            delete_texture(gl, s.tex);
        }
        self.failed.clear();
        self.asked.clear();
        self.last_want.clear();
        let mut q = self.queue.0.lock().unwrap_or_else(|e| e.into_inner());
        q.want.clear();
        q.size = size;
    }

    /// The cards to show, each with its still's file, nearest the picked card first: the first `cap` are kept and the
    /// ones not decoded yet asked for (in that order); the rest wait their turn. Call it once a frame the grid draws.
    pub fn want(&mut self, wanted: &[(usize, Pic)]) {
        self.tick += 1;
        let wanted = &wanted[..wanted.len().min(self.cap())];
        for (i, _) in wanted {
            if let Some(s) = self.done.get_mut(i) {
                s.used = self.tick;
            }
        }
        let ids: Vec<usize> = wanted.iter().map(|w| w.0).collect();
        if ids == self.last_want {
            return;
        }
        self.last_want = ids;
        if !self.started {
            self.started = true;
            for _ in 0..WORKERS {
                let (queue, tx) = (self.queue.clone(), self.tx.clone());
                std::thread::spawn(move || work(&queue, &tx));
            }
        }
        let (lock, cv) = &*self.queue;
        let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
        // what the queue still held is decided again: asked for anew below if it is still wanted
        for (i, _, _) in &q.want {
            self.asked.remove(i);
        }
        q.want = wanted
            .iter()
            .filter(|(i, _)| !self.done.contains_key(i) && !self.failed.contains(i) && !self.asked.contains(i))
            .map(|&(i, pic)| match pic {
                Pic::Still(f) => (i, f.to_string(), false),
                Pic::FrameOf(f) => (i, f.to_string(), true),
            })
            .collect();
        for (i, _, _) in &q.want {
            self.asked.insert(*i);
        }
        q.size = self.size;
        cv.notify_all();
    }

    /// A worker's answer (`Msg::Still`): upload it, making room within the budget by dropping the still longest out of
    /// view; one decoded for an old size is dropped. GL must be current. Whether a card's picture changed.
    pub fn arrived(
        &mut self,
        gl: &glow::Context,
        item: usize,
        size: (u32, u32),
        px: Result<Vec<u8>, String>,
        now: f64,
    ) -> bool {
        self.asked.remove(&item);
        if size != self.size || self.done.contains_key(&item) {
            return false;
        }
        let px = match px {
            Ok(px) if px.len() == size.0 as usize * size.1 as usize * 4 => px,
            _ => {
                self.failed.insert(item);
                return false;
            }
        };
        while self.done.len() >= self.cap() {
            let Some((&old, s)) = self.done.iter().min_by_key(|(_, s)| s.used) else {
                break;
            };
            if s.used == self.tick {
                return false; // every one kept is in view: this one waits for room
            }
            if let Some(s) = self.done.remove(&old) {
                delete_texture(gl, s.tex);
            }
        }
        let tex = texture(gl, size.0, size.1, glow::RGBA8, glow::RGBA, Some(&px));
        self.done.insert(
            item,
            Still {
                tex,
                shown_at: now,
                used: self.tick,
            },
        );
        true
    }
}

fn cap(size: (u32, u32)) -> usize {
    (BUDGET_BYTES / (size.0 as usize * size.1 as usize * 4).max(1)).max(1)
}

/// A worker: the queue's first file, decoded and scaled, back to the loop; it sleeps while the queue is empty.
fn work(queue: &(Mutex<Queue>, Condvar), tx: &Sender<Msg>) {
    loop {
        let (item, file, frame, size) = {
            let (lock, cv) = queue;
            let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some((i, f, frame)) = q.want.pop_front() {
                    break (i, f, frame, q.size);
                }
                q = cv.wait(q).unwrap_or_else(|e| e.into_inner());
            }
        };
        let file = if frame { crate::data::first_frame(&file) } else { Ok(file) };
        let px = file.and_then(|f| read(&f)).and_then(|b| decode_cover(&b, size.0, size.1));
        if tx.send(Msg::Still { item, size, px }).is_err() {
            return;
        }
    }
}

fn read(file: &str) -> Result<Vec<u8>, String> {
    let len = std::fs::metadata(file).map_err(|e| e.to_string())?.len();
    if len > MAX_FILE {
        return Err(format!("{len} bytes: too big for a card"));
    }
    std::fs::read(file).map_err(|e| e.to_string())
}

/// A JPEG or PNG's picture scaled to cover `w`×`h` (cropped to its aspect from the middle, as the previews' `panscan`
/// crops): RGBA8, rows top-down, opaque. Guard: tests::*
pub fn decode_cover(bytes: &[u8], w: u32, h: u32) -> Result<Vec<u8>, String> {
    let (sw, sh, rgb) = if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        png_rgb(bytes)?
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        jpeg_rgb(bytes, w, h)?
    } else {
        return Err("not a JPEG or a PNG".into());
    };
    if sw == 0 || sh == 0 {
        return Err("an empty picture".into());
    }
    Ok(cover(&rgb, sw, sh, w as usize, h as usize))
}

/// RGB8 rows of a PNG (any colour type and depth; alpha dropped: a card is opaque).
fn png_rgb(bytes: &[u8]) -> Result<(usize, usize, Vec<u8>), String> {
    let mut d = png::Decoder::new(std::io::Cursor::new(bytes));
    d.set_transformations(png::Transformations::normalize_to_color8());
    let mut r = d.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; r.output_buffer_size().ok_or("a PNG too big to decode")?];
    let info = r.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let ch = match info.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => return Err("a palette PNG left unexpanded".into()),
    };
    let (w, h) = (info.width as usize, info.height as usize);
    let mut rgb = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        let row = &buf[y * info.line_size..];
        for x in 0..w {
            let p = &row[x * ch..x * ch + ch];
            if ch < 3 {
                rgb.extend_from_slice(&[p[0], p[0], p[0]]);
            } else {
                rgb.extend_from_slice(&p[..3]);
            }
        }
    }
    Ok((w, h, rgb))
}

/// RGB8 rows of a JPEG, decoded at the smallest DCT scale still covering `w`×`h` (a 1080p Workshop preview decodes at
/// a quarter of its pixels for a grid card).
fn jpeg_rgb(bytes: &[u8], w: u32, h: u32) -> Result<(usize, usize, Vec<u8>), String> {
    let mut d = jpeg_decoder::Decoder::new(bytes);
    d.read_info().map_err(|e| e.to_string())?;
    d.scale(w.min(u16::MAX as u32) as u16, h.min(u16::MAX as u32) as u16)
        .map_err(|e| e.to_string())?;
    let px = d.decode().map_err(|e| e.to_string())?;
    let info = d.info().ok_or("a JPEG without its header")?;
    let (w, h) = (info.width as usize, info.height as usize);
    let rgb = match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => px,
        jpeg_decoder::PixelFormat::L8 => px.iter().flat_map(|&g| [g, g, g]).collect(),
        f => return Err(format!("a {f:?} JPEG")),
    };
    if rgb.len() < w * h * 3 {
        return Err("a JPEG shorter than its size".into());
    }
    Ok((w, h, rgb))
}

/// `src` (RGB8, `sw`×`sh`) cropped to `w`:`h` from the middle and scaled to `w`×`h`: each pixel the mean of the source
/// pixels it covers (the nearest one when it enlarges).
fn cover(src: &[u8], sw: usize, sh: usize, w: usize, h: usize) -> Vec<u8> {
    let (w, h) = (w.max(1), h.max(1));
    let (cw, ch) = if sw * h > sh * w {
        ((sh * w / h).max(1), sh)
    } else {
        (sw, (sw * h / w).max(1))
    };
    let (x0, y0) = ((sw - cw) / 2, (sh - ch) / 2);
    let span = |i: usize, n: usize, len: usize, at: usize| {
        let a = at + i * len / n;
        (a, (at + (i + 1) * len / n).max(a + 1))
    };
    let mut out = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let (ya, yb) = span(y, h, ch, y0);
        for x in 0..w {
            let (xa, xb) = span(x, w, cw, x0);
            let mut sum = [0u32; 3];
            for sy in ya..yb {
                for sx in xa..xb {
                    let p = (sy * sw + sx) * 3;
                    for (c, v) in sum.iter_mut().enumerate() {
                        *v += src[p + c] as u32;
                    }
                }
            }
            let n = ((yb - ya) * (xb - xa)) as u32;
            out.extend_from_slice(&[(sum[0] / n) as u8, (sum[1] / n) as u8, (sum[2] / n) as u8, 255]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_picture_is_cropped_from_the_middle() {
        // 8×2: the left half red, the right half blue; a square card shows the middle two columns
        let mut src = Vec::new();
        for _ in 0..2 {
            for x in 0..8 {
                src.extend_from_slice(if x < 4 { &[255, 0, 0] } else { &[0, 0, 255] });
            }
        }
        let out = cover(&src, 8, 2, 2, 2);
        assert_eq!(&out[0..4], &[255, 0, 0, 255]);
        assert_eq!(&out[4..8], &[0, 0, 255, 255]);
        assert_eq!(out.len(), 2 * 2 * 4);
    }

    #[test]
    fn a_tall_picture_is_cropped_from_the_middle_and_a_shrink_averages() {
        // 2×8 → 1×1: the middle 2×2 (rows 3, 4), its mean
        let mut src = Vec::new();
        for y in 0..8 {
            for _ in 0..2 {
                src.extend_from_slice(if y == 3 { &[200, 0, 0] } else if y == 4 { &[0, 0, 100] } else { &[9, 9, 9] });
            }
        }
        assert_eq!(cover(&src, 2, 8, 1, 1), vec![100, 0, 50, 255]);
        // a 4×4 checker to one pixel: grey
        let src: Vec<u8> = (0..16).flat_map(|i| if (i + i / 4) % 2 == 0 { [0u8; 3] } else { [255u8; 3] }).collect();
        assert_eq!(&cover(&src, 4, 4, 1, 1)[..3], &[127, 127, 127]);
    }

    #[test]
    fn an_enlarged_picture_repeats_its_pixels() {
        let src = [10, 20, 30];
        assert_eq!(cover(&src, 1, 1, 2, 1), vec![10, 20, 30, 255, 10, 20, 30, 255]);
    }

    #[test]
    fn a_png_decodes_and_covers_the_card() {
        let mut bytes = Vec::new();
        {
            let mut e = png::Encoder::new(&mut bytes, 2, 1);
            e.set_color(png::ColorType::Rgba);
            e.set_depth(png::BitDepth::Eight);
            let mut w = e.write_header().unwrap();
            w.write_image_data(&[255, 0, 0, 255, 0, 255, 0, 128]).unwrap();
            w.finish().unwrap();
        }
        assert_eq!(decode_cover(&bytes, 2, 1).unwrap(), vec![255, 0, 0, 255, 0, 255, 0, 255], "alpha dropped");
    }

    #[test]
    fn a_jpeg_decodes_and_covers_the_card() {
        let out = decode_cover(include_bytes!("testdata/red.jpg"), 16, 9).unwrap();
        assert_eq!(out.len(), 16 * 9 * 4);
        let (r, g, b) = (out[0], out[1], out[2]);
        assert!(r > 200 && g < 60 && b < 60, "red: {r} {g} {b}");
    }

    #[test]
    fn anything_else_is_refused() {
        assert!(decode_cover(b"GIF89a....", 16, 9).is_err());
        assert!(decode_cover(&[0xFF, 0xD8, 0, 0], 16, 9).is_err(), "a broken JPEG");
    }

    #[test]
    fn a_card_without_a_jpeg_or_png_asks_for_a_first_frame() {
        let p = |card: Option<&str>, frame_of: Option<&str>| Preview {
            card: card.map(String::from),
            frame_of: frame_of.map(String::from),
            ..Preview::default()
        };
        assert_eq!(Pic::of(&p(Some("/a.jpg"), None)), Some(Pic::Still("/a.jpg")));
        assert_eq!(Pic::of(&p(None, Some("/a.gif"))), Some(Pic::FrameOf("/a.gif")));
        assert_eq!(Pic::of(&p(None, None)), None, "nothing to show: the card keeps its fill");
    }

    #[test]
    fn the_budget_holds_a_whole_4k_grid() {
        // a 4K screen at scale 2: about 560×315 px cards, 6 columns, at most 5 rows drawn
        assert!(cap((560, 315)) >= 6 * 5, "{}", cap((560, 315)));
        assert!(cap((560, 315)) * 560 * 315 * 4 <= BUDGET_BYTES);
    }
}
