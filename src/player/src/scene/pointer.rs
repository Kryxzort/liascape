//! The pointer over an output → a scene's own coordinates (mouse on): the
//! inverse of [`fit_rect`](crate::gfx::compose::fit_rect) for a plain source layer, so a
//! scene filled (cropped) or fitted (letterboxed) onto an output still sees the cursor where
//! it is drawn; and a press or release in a frame of its own ([`Clicks`]). Pure.

use std::collections::VecDeque;

use crate::gfx::compose::UvRect;

/// Presses and releases kept waiting at most.
const CLICKS_MAX: usize = 8;

/// A pointer position in native pixels, its buttons, and whether it is a jump.
pub type Sample = (f64, f64, u32, bool);

/// A scene reads the pointer once a frame, so at a low "Scene frame rate" a press and its release
/// could both come between two frames and the click be lost: each waits until a frame has shown the
/// one before it.
#[derive(Debug, Default)]
pub struct Clicks {
    /// The first tick that carries the last press or release; None = a frame has shown it.
    unseen: Option<u64>,
    later: VecDeque<Sample>,
}

impl Clicks {
    /// The buttons of the newest sample still waiting, with its place.
    pub fn last(&self) -> Option<(f64, f64, u32)> {
        self.later.back().map(|s| (s.0, s.1, s.2))
    }

    /// `s` to a scene that has the buttons `has` and whose next tick is `next`: what to send now.
    pub fn offer(&mut self, has: u32, s: Sample, next: u64) -> Option<Sample> {
        if let Some(l) = self.later.back_mut()
            && l.2 == s.2
        {
            *l = (s.0, s.1, s.2, l.3 || s.3);
            return None;
        }
        if !self.later.is_empty() || (self.unseen.is_some() && has != s.2) {
            if self.later.len() == CLICKS_MAX {
                self.later.drain(..2); // the oldest press and release
            }
            self.later.push_back(s);
            return None;
        }
        if has != s.2 {
            self.unseen = Some(next);
        }
        Some(s)
    }

    /// The frame of tick `seq` came: what to send now, seen by tick `next` on.
    pub fn framed(&mut self, seq: u64, next: u64) -> Option<Sample> {
        if self.unseen.is_none_or(|u| seq < u) {
            return None;
        }
        self.unseen = None;
        let s = self.later.pop_front()?;
        self.unseen = Some(next);
        Some(s)
    }

    /// No frames for now (a pause, a new worker): only the newest counts, no old click later.
    pub fn settle(&mut self) -> Option<Sample> {
        self.unseen = None;
        let jump = self.later.iter().any(|s| s.3);
        let s = self.later.pop_back();
        self.later.clear();
        s.map(|s| (s.0, s.1, s.2, jump))
    }
}

/// Output surface pixel `(px, py)` (origin top-left, like `out:<c>.pointer`) → the source's
/// normalised `(u, v)` (origin = the image's top-left), or `None` when the point is
/// outside the drawn rectangle (a letterbox bar).
///
/// `rect` is [`fit_rect`](crate::gfx::compose::fit_rect)'s result for that layer. Its `dst`
/// is GL bottom-left based, but `fit_rect` always centres the drawn rectangle on both axes,
/// so its distance from the top equals `dst.y`; the plain-source draw maps the output's top
/// to `uv.y` (the flip in `compose::draw_rect`), so `v` grows downwards like `py`.
pub fn to_source_uv(rect: &UvRect, px: f64, py: f64) -> Option<(f64, f64)> {
    let [dx, dy, dw, dh] = rect.dst;
    if dw <= 0.0 || dh <= 0.0 {
        return None;
    }
    let fx = (px - dx) / dw;
    let fy = (py - dy) / dh;
    if !(0.0..=1.0).contains(&fx) || !(0.0..=1.0).contains(&fy) {
        return None;
    }
    let [ux, uy, uw, uh] = rect.uv;
    Some((ux + fx * uw, uy + fy * uh))
}

/// [`to_source_uv`] without the bounds: a point off the drawn rectangle (another monitor, a
/// letterbox bar) maps on along the same line — the desktop pointer, like WE's `ScreenToClient`
/// ÷ the window size, which goes outside 0..1 off the window. `None` only for an empty rect.
pub fn to_source_uv_unclamped(rect: &UvRect, px: f64, py: f64) -> Option<(f64, f64)> {
    let [dx, dy, dw, dh] = rect.dst;
    if dw <= 0.0 || dh <= 0.0 {
        return None;
    }
    let [ux, uy, uw, uh] = rect.uv;
    Some((ux + (px - dx) / dw * uw, uy + (py - dy) / dh * uh))
}

/// `(u, v)` → the scene's native pixels (what LWE's mouse callbacks hand `CScene`, which
/// divides by its own width/height).
pub fn to_native_px(uv: (f64, f64), native: [u32; 2]) -> (f64, f64) {
    (uv.0 * native[0] as f64, uv.1 * native[1] as f64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gfx::compose::fit_rect;
    use crate::graph::Fit;

    const FULL: [f64; 4] = [0.0, 0.0, 1.0, 1.0];

    #[test]
    fn pointer_maps_through_fill_and_viewport() {
        // A 2:1 scene filled into 16:9: the sides are cropped.
        let r = fit_rect((3840, 1920), (1920, 1080), Fit::Fill, FULL);
        let (u, v) = to_source_uv(&r, 960.0, 540.0).unwrap();
        assert!((u - 0.5).abs() < 1e-9 && (v - 0.5).abs() < 1e-9, "{u} {v}");
        let (u, v) = to_source_uv(&r, 0.0, 540.0).unwrap();
        assert!((u - 0.0556).abs() < 1e-3, "left edge u {u}");
        assert!((v - 0.5).abs() < 1e-9);
        let (_, v) = to_source_uv(&r, 960.0, 0.0).unwrap();
        assert!(v.abs() < 1e-9, "the output's top is the image's top: {v}");
        // Fitted (letterboxed): a point in the top bar is outside the picture.
        let r = fit_rect((3840, 1920), (1920, 1080), Fit::Fit, FULL);
        assert_eq!(to_source_uv(&r, 960.0, 10.0), None);
        let (_, v) = to_source_uv(&r, 960.0, 60.0).unwrap();
        assert!(
            v.abs() < 1e-9,
            "the picture starts below the 60 px bar: {v}"
        );
        // A viewport (the right half of a source spanned over two outputs).
        let r = fit_rect((3840, 1080), (1920, 1080), Fit::Fill, [0.5, 0.0, 0.5, 1.0]);
        let (u, _) = to_source_uv(&r, 0.0, 540.0).unwrap();
        assert!((u - 0.5).abs() < 1e-9, "{u}");
        let (u, _) = to_source_uv(&r, 1920.0, 540.0).unwrap();
        assert!((u - 1.0).abs() < 1e-9, "{u}");
        assert_eq!(to_native_px((0.5, 0.25), [3840, 2160]), (1920.0, 540.0));
    }

    #[test]
    fn a_press_and_its_release_each_get_a_frame() {
        let mut c = Clicks::default();
        // moves go at once
        assert_eq!(c.offer(0, (1.0, 1.0, 0, false), 5), Some((1.0, 1.0, 0, false)));
        assert_eq!(c.offer(0, (2.0, 1.0, 1, false), 5), Some((2.0, 1.0, 1, false)));
        assert_eq!(c.offer(1, (2.5, 1.0, 1, false), 5), Some((2.5, 1.0, 1, false)), "a drag");
        assert_eq!(c.offer(1, (3.0, 1.0, 0, false), 5), None, "no frame showed the press yet");
        assert_eq!(c.offer(1, (4.0, 1.0, 0, false), 5), None, "it moves on, released");
        assert_eq!(c.last(), Some((4.0, 1.0, 0)));
        assert_eq!(c.framed(4, 6), None, "a frame ticked before the press");
        assert_eq!(c.framed(5, 6), Some((4.0, 1.0, 0, false)));
        assert_eq!(c.framed(6, 7), None);
        assert_eq!(c.offer(0, (4.0, 1.0, 1, false), 7), Some((4.0, 1.0, 1, false)), "the next click");
    }

    #[test]
    fn a_pause_forgets_a_waiting_click_and_the_queue_is_bounded() {
        let mut c = Clicks::default();
        let mut has = 0;
        for i in 0..40 {
            if let Some(s) = c.offer(has, (f64::from(i), 0.0, u32::from(i % 2 == 0), i == 38), 1) {
                has = s.2;
            }
        }
        assert!(c.later.len() <= CLICKS_MAX);
        assert_eq!(c.settle(), Some((39.0, 0.0, 0, true)), "the newest, with the jump on the way");
        assert_eq!(c.settle(), None);
        assert_eq!(c.framed(9, 10), None);
    }

    #[test]
    fn unclamped_goes_on_past_the_edges() {
        let r = fit_rect((3840, 1920), (1920, 1080), Fit::Fill, FULL);
        let inside = to_source_uv(&r, 960.0, 540.0).unwrap();
        assert_eq!(to_source_uv_unclamped(&r, 960.0, 540.0), Some(inside));
        // One output width to the left (the cursor on the other monitor): u < 0, same line.
        let (u0, _) = to_source_uv_unclamped(&r, 0.0, 540.0).unwrap();
        let (u1, v1) = to_source_uv_unclamped(&r, -1920.0, 540.0).unwrap();
        assert!(
            u1 < 0.0 && (u0 - u1 - (inside.0 - u0) * 2.0).abs() < 1e-9,
            "{u0} {u1}"
        );
        assert!((v1 - 0.5).abs() < 1e-9);
        assert_eq!(to_source_uv(&r, -1920.0, 540.0), None);
    }
}
