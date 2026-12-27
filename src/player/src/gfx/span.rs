//! One picture across several outputs: `out:<c>.span` = `[x, y, w, h, canvas_w, canvas_h]`, the
//! output's rectangle within a shared canvas, origin top-left, in whatever unit the caller lays
//! its screens out in — an output's own pixel size and scale play no part. The picture is fitted
//! to the canvas and each output draws the part its rectangle covers; a transition's effect runs
//! in the canvas's coordinates, so it crosses from one output to the next.
//!
//! Pure geometry (no GL). How it is drawn: `docs/player/modules/composition.md` § Spanned outputs.

use super::compose::{UvRect, fit_rect_in};
use crate::anim::PropPath;
use crate::graph::{Fit, Graph, PropValue};

/// One output's part of the canvas (module doc). Only [`Span::from_list`] makes one, so its
/// sizes are always positive and its rectangle lies in the canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    /// `[x, y, w, h]`, top-left origin.
    rect: [f64; 4],
    canvas: [f64; 2],
}

impl Span {
    /// `None` unless `v` is six finite numbers with a canvas and a rectangle of some size, the
    /// rectangle within the canvas (a millionth of slack: a caller's own rounding).
    pub fn from_list(v: &[f64]) -> Option<Span> {
        let &[x, y, w, h, cw, ch] = v else {
            return None;
        };
        let fits = |at: f64, len: f64, all: f64| {
            at >= 0.0 && len > 0.0 && all > 0.0 && at + len <= all * (1.0 + 1e-6)
        };
        (v.iter().all(|n| n.is_finite()) && fits(x, w, cw) && fits(y, h, ch)).then_some(Span {
            rect: [x, y, w, h],
            canvas: [cw, ch],
        })
    }

    /// Output `out_id`'s (`out:<c>`) rectangle; `None` = it shows the whole picture.
    pub fn of(graph: &Graph, out_id: &str) -> Option<Span> {
        graph
            .get(&PropPath(format!("{out_id}.span")))
            .ok()
            .and_then(|v| Span::from_value(&v))
    }

    /// A `span` property's value.
    pub fn from_value(v: &PropValue) -> Option<Span> {
        match v {
            PropValue::List(v) => Span::from_list(v),
            _ => None,
        }
    }

    /// An output of `out` pixels by itself: a canvas it covers.
    pub fn whole(out: (u32, u32)) -> Span {
        let (w, h) = (out.0 as f64, out.1 as f64);
        Span {
            rect: [0.0, 0.0, w, h],
            canvas: [w, h],
        }
    }

    /// `src` fitted to the whole canvas: `dst` in canvas units.
    pub fn fit(&self, src: (u32, u32), fit: Fit, viewport: [f64; 4]) -> UvRect {
        fit_rect_in(src, (self.canvas[0], self.canvas[1]), fit, viewport)
    }

    /// The part of `src` this output (`out` pixels) draws, and where: `dst` in GL pixels. `None` =
    /// the picture doesn't reach it (it lies in `fit`'s bars).
    pub fn place(
        &self,
        src: (u32, u32),
        out: (u32, u32),
        fit: Fit,
        viewport: [f64; 4],
    ) -> Option<UvRect> {
        let whole = self.fit(src, fit, viewport);
        // per axis: (uv start, uv length, output pixels from the top/left, output pixels)
        let part = |i: usize, px: u32| {
            let (at, len) = (whole.dst[i], whole.dst[i + 2]);
            let from = at.max(self.rect[i]);
            let to = (at + len).min(self.rect[i] + self.rect[i + 2]);
            let per_unit = px as f64 / self.rect[i + 2];
            (to > from).then(|| {
                (
                    whole.uv[i] + (from - at) / len * whole.uv[i + 2],
                    (to - from) / len * whole.uv[i + 2],
                    (from - self.rect[i]) * per_unit,
                    (to - from) * per_unit,
                )
            })
        };
        let (u, uw, x, w) = part(0, out.0)?;
        let (v, vh, top, h) = part(1, out.1)?;
        Some(UvRect {
            uv: [u, v, uw, vh],
            dst: [x, out.1 as f64 - top - h, w, h],
        })
    }

    /// The part of the canvas this output shows as an effect sees it: `[x, y, w, h]` in 0–1, `y`
    /// up.
    pub fn effect_domain(&self) -> [f64; 4] {
        let ([x, y, w, h], [cw, ch]) = (self.rect, self.canvas);
        [x / cw, 1.0 - (y + h) / ch, w / cw, h / ch]
    }

    /// Both are rectangles of one canvas.
    pub fn same_canvas(&self, other: &Span) -> bool {
        self.canvas == other.canvas
    }

    /// The canvas's aspect (an effect's `ratio`).
    pub fn ratio(&self) -> f64 {
        self.canvas[0] / self.canvas[1]
    }

    /// `[x, y, w, h]` of this canvas as fractions of `area`'s, the two laid over each other so that
    /// the output's rectangle is the same in both (top-left origin).
    fn onto(&self, area: &Span, r: [f64; 4]) -> [f64; 4] {
        let along = |i: usize| {
            if self == area {
                return (r[i] / self.canvas[i], r[i + 2] / self.canvas[i]); // exactly
            }
            let scale = area.rect[i + 2] / self.rect[i + 2];
            (
                (area.rect[i] + (r[i] - self.rect[i]) * scale) / area.canvas[i],
                r[i + 2] * scale / area.canvas[i],
            )
        };
        let ((x, w), (y, h)) = (along(0), along(1));
        [x, y, w, h]
    }

    /// `src` as it lies on this output under this span, seen in the coordinates of the canvas an
    /// effect runs over (`area`, another span of the same output): `dst` in its fractions.
    pub fn placed_on(
        &self,
        area: &Span,
        src: (u32, u32),
        fit: Fit,
        viewport: [f64; 4],
    ) -> UvRect {
        let UvRect { uv, dst } = self.fit(src, fit, viewport);
        UvRect {
            uv,
            dst: self.onto(area, dst),
        }
    }

    /// This whole canvas in those coordinates.
    pub fn canvas_on(&self, area: &Span) -> [f64; 4] {
        self.onto(area, [0.0, 0.0, self.canvas[0], self.canvas[1]])
    }

    /// The whole canvas in this output's own pixels: what a source has to cover to be as sharp
    /// here as the output can show.
    pub fn canvas_px(&self, out: (u32, u32)) -> (u32, u32) {
        let px = |i: usize, n: u32| {
            let all = (n as f64 * self.canvas[i] / self.rect[i + 2]).round();
            // the scene worker hands it on as an i32 screen size
            all.clamp(1.0, 65_535.0) as u32
        };
        (px(0, out.0), px(1, out.1))
    }

    /// Pixel `(x, y)` of this output (`out` pixels), top-left origin → the canvas; a point off
    /// the output goes on along the same line.
    pub fn to_canvas(&self, out: (f64, f64), (x, y): (f64, f64)) -> (f64, f64) {
        let [rx, ry, rw, rh] = self.rect;
        (rx + x / out.0 * rw, ry + y / out.1 * rh)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: [f64; 4] = [0.0, 0.0, 1.0, 1.0];

    fn span(v: [f64; 6]) -> Span {
        Span::from_list(&v).unwrap_or_else(|| panic!("{v:?} is a rectangle"))
    }

    fn near(got: [f64; 4], want: [f64; 4], what: &str) {
        assert!(
            got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-9),
            "{what}: {got:?}, want {want:?}"
        );
    }

    #[test]
    fn from_list_refuses_nonsense() {
        for bad in [
            &[][..],
            &[0.0, 0.0, 1.0, 1.0],
            &[0.0, 0.0, 0.0, 1.0, 2.0, 1.0],
            &[0.0, 0.0, 1.0, -1.0, 2.0, 1.0],
            &[0.0, 0.0, 1.0, 1.0, 0.0, 1.0],
            &[-0.1, 0.0, 1.0, 1.0, 2.0, 1.0],
            &[1.5, 0.0, 1.0, 1.0, 2.0, 1.0],
            &[0.0, 0.5, 1.0, 1.0, 2.0, 1.0],
            &[0.0, 0.0, 1e308, 1.0, 1.0, 1.0],
            &[1e308, 0.0, 1e308, 1.0, 1e308, 1.0],
            &[0.0, 0.0, f64::NAN, 1.0, 2.0, 1.0],
            &[0.0, 0.0, 1.0, 1.0, f64::INFINITY, 1.0],
        ] {
            assert_eq!(Span::from_list(bad), None, "{bad:?}");
        }
        // thirds never sum exactly
        assert!(Span::from_list(&[2.0 / 3.0, 0.0, 1.0 / 3.0 + 1e-9, 1.0, 1.0, 1.0]).is_some());
    }

    #[test]
    fn place_gives_each_output_its_own_part() {
        // 32:9 across a 1920×1080 at scale 1 and a 3840×2160 at scale 2, side by side.
        let left = span([0.0, 0.0, 1920.0, 1080.0, 3840.0, 1080.0]);
        let right = span([1920.0, 0.0, 1920.0, 1080.0, 3840.0, 1080.0]);
        let src = (3840, 1080);
        let l = left.place(src, (1920, 1080), Fit::Fill, FULL).unwrap();
        near(l.uv, [0.0, 0.0, 0.5, 1.0], "left uv");
        near(l.dst, [0.0, 0.0, 1920.0, 1080.0], "left dst");
        let r = right.place(src, (3840, 2160), Fit::Fill, FULL).unwrap();
        near(r.uv, [0.5, 0.0, 0.5, 1.0], "right uv");
        near(r.dst, [0.0, 0.0, 3840.0, 2160.0], "right dst, in its own pixels");
        // A 16:9 picture filled over the 32:9 canvas: the canvas crops it, not each output.
        let l = left.place((1920, 1080), (1920, 1080), Fit::Fill, FULL).unwrap();
        near(l.uv, [0.0, 0.25, 0.5, 0.5], "cropped to the canvas");
        // Fitted: bars left and right of the canvas, the picture meeting at the seam.
        let l = left.place((1920, 1080), (1920, 1080), Fit::Fit, FULL).unwrap();
        near(l.dst, [960.0, 0.0, 960.0, 1080.0], "left: the bar is on the outside");
        let r = right.place((1920, 1080), (3840, 2160), Fit::Fit, FULL).unwrap();
        near(r.dst, [0.0, 0.0, 1920.0, 2160.0], "right: the bar is on the outside");
    }

    #[test]
    fn place_counts_rows_from_the_top_and_leaves_an_unreached_output_empty() {
        // Three stacked, the picture fitted as a square in the middle of a 1×3 canvas.
        let at = |y: f64| span([0.0, y, 100.0, 100.0, 100.0, 300.0]);
        assert_eq!(at(0.0).place((64, 64), (100, 100), Fit::Fit, FULL), None);
        near(
            at(100.0).place((64, 64), (100, 100), Fit::Fit, FULL).unwrap().dst,
            [0.0, 0.0, 100.0, 100.0],
            "the middle one",
        );
        // An output reaching into the picture from above draws it at its bottom (GL y 0).
        let r = at(50.0).place((64, 64), (100, 100), Fit::Fit, FULL).unwrap();
        near(r.uv, [0.0, 0.0, 1.0, 0.5], "the picture's top half");
        near(r.dst, [0.0, 0.0, 100.0, 50.0], "at the output's bottom");
        near(at(0.0).effect_domain(), [0.0, 2.0 / 3.0, 1.0, 1.0 / 3.0], "top = y up");
    }

    #[test]
    fn placed_on_keeps_the_picture_where_the_output_shows_it() {
        // The right half of a 2×1 canvas leaving it: the canvas reaches one screen further left.
        let right = span([1920.0, 0.0, 1920.0, 1080.0, 3840.0, 1080.0]);
        let own = Span::whole((3840, 2160));
        near(right.canvas_on(&own), [-1.0, 0.0, 2.0, 1.0], "the canvas over the output");
        near(own.canvas_on(&right), [0.5, 0.0, 0.5, 1.0], "the output over the canvas");
        let r = right.placed_on(&own, (1920, 1080), Fit::Fit, FULL);
        near(r.dst, [-0.5, 0.0, 1.0, 1.0], "a 16:9 picture in the canvas's middle");
        near(own.canvas_on(&own), [0.0, 0.0, 1.0, 1.0], "itself");
    }

    #[test]
    fn canvas_px_and_to_canvas() {
        let right = span([1920.0, 0.0, 1920.0, 1080.0, 3840.0, 1080.0]);
        assert_eq!(right.canvas_px((3840, 2160)), (7680, 2160));
        assert_eq!(right.to_canvas((3840.0, 2160.0), (1920.0, 1080.0)), (2880.0, 540.0));
        assert_eq!(right.to_canvas((3840.0, 2160.0), (-3840.0, 0.0)), (0.0, 0.0));
        let sliver = span([0.0, 0.0, 1e-9, 1.0, 1.0, 1.0]);
        assert_eq!(sliver.canvas_px((3840, 2160)).0, 65_535);
    }
}
