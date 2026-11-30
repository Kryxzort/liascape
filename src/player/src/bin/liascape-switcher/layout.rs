//! Where things sit on the screen: the carousel's cards (the centre one largest, each further one smaller and
//! tucked a little behind its neighbour), the title and the search box under it. All in px of the surface's
//! buffer; `s` is the output's scale (CSS px → px).

/// A card's size against the centre card's, by its distance from the centre (0, 1, 2, 3 places).
const SCALE: [f32; 4] = [1.0, 0.78, 0.62, 0.5];
/// Its centre's distance from the screen's centre, in centre-card widths.
const OFFSET: [f32; 4] = [0.0, 0.7, 1.15, 1.45];
/// Past this many places a card fades out (fully gone 0.6 later): 7 in view.
pub const REACH: f32 = 3.0;

#[derive(Debug, Clone, Copy)]
pub struct Geo {
    pub w: f32,
    pub h: f32,
    pub s: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Slot {
    pub rect: Rect,
    /// How far from the centre (places, ≥ 0).
    pub depth: f32,
    /// Its fade at the carousel's ends.
    pub alpha: f32,
}

/// A table's value at `d` (piecewise linear; past its end it carries on along the last step).
fn at(t: &[f32; 4], d: f32) -> f32 {
    let i = (d.floor() as usize).min(2);
    t[i] + (t[i + 1] - t[i]) * (d - i as f32)
}

impl Geo {
    /// The centre card's size: about 28 % of the width, 16:9, no taller than 40 % of the height.
    pub fn card(&self) -> (f32, f32) {
        let w = (self.w * 0.28).min(self.h * 0.40 * 16.0 / 9.0).max(160.0 * self.s);
        (w.round(), (w * 9.0 / 16.0).round())
    }

    /// The carousel's vertical centre.
    pub fn mid_y(&self) -> f32 {
        (self.h * 0.42).round()
    }

    /// Where the card `d` places from the centre sits (`d` < 0: left).
    pub fn slot(&self, d: f32) -> Slot {
        let (cw, ch) = self.card();
        let a = d.abs();
        let k = at(&SCALE, a).max(0.2);
        let off = at(&OFFSET, a) * cw * d.signum();
        let (w, h) = (cw * k, ch * k);
        let cx = self.w * 0.5 + off;
        let alpha = 1.0 - ((a - REACH) / 0.6).clamp(0.0, 1.0);
        Slot {
            rect: Rect {
                x: cx - w * 0.5,
                y: self.mid_y() - h * 0.5,
                w,
                h,
            },
            depth: a,
            alpha,
        }
    }

    /// The title's baseline row: under the centre card.
    pub fn title_top(&self) -> f32 {
        let (_, ch) = self.card();
        self.mid_y() + ch * 0.5 + 18.0 * self.s
    }

    pub fn search(&self) -> Rect {
        let (w, h) = ((440.0 * self.s).min(self.w - 32.0 * self.s), 44.0 * self.s);
        Rect {
            x: ((self.w - w) * 0.5).round(),
            y: (self.title_top() + 66.0 * self.s).round(),
            w: w.round(),
            h: h.round(),
        }
    }

    /// The card under (`px`, `py`) when `n` cards show with `pos` at the centre: the nearest the centre wins where
    /// two overlap (it is drawn on top).
    pub fn hit(&self, pos: f32, n: usize, px: f32, py: f32) -> Option<usize> {
        let lo = (pos - REACH - 1.0).floor().max(0.0) as usize;
        let hi = ((pos + REACH + 1.0).ceil() as usize).min(n.saturating_sub(1));
        (lo..=hi.min(n.saturating_sub(1)))
            .filter(|&i| i < n)
            .map(|i| (i, self.slot(i as f32 - pos)))
            .filter(|(_, s)| s.alpha > 0.0 && s.rect.contains(px, py))
            .min_by(|a, b| a.1.depth.total_cmp(&b.1.depth))
            .map(|(i, _)| i)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const G: Geo = Geo {
        w: 1920.0,
        h: 1080.0,
        s: 1.0,
    };

    #[test]
    fn seven_cards_fit_the_screen_and_shrink_outwards() {
        let mut last_w = f32::MAX;
        for d in 0..=3 {
            let r = G.slot(d as f32).rect;
            let l = G.slot(-(d as f32)).rect;
            assert!(r.x + r.w <= G.w && l.x >= 0.0, "card {d} on screen: {r:?} {l:?}");
            assert!(r.w < last_w, "smaller outwards");
            last_w = r.w;
            assert_eq!(G.slot(d as f32).alpha, 1.0);
        }
        assert_eq!(G.slot(3.65).alpha, 0.0, "the fourth one out is gone");
        assert!((G.slot(0.0).rect.w - 1920.0 * 0.28).abs() < 1.0);
    }

    #[test]
    fn the_search_box_sits_under_the_title_under_the_cards() {
        let c = G.slot(0.0).rect;
        let s = G.search();
        assert!(G.title_top() > c.y + c.h);
        assert!(s.y > G.title_top() + 20.0 && s.y + s.h < G.h);
        assert!((s.x + s.w * 0.5 - G.w * 0.5).abs() < 1.0);
    }

    #[test]
    fn a_click_finds_the_card_on_top() {
        // 10 cards, the 5th (index 4) in the centre
        let c = G.slot(0.0).rect;
        assert_eq!(G.hit(4.0, 10, c.x + c.w * 0.5, c.y + c.h * 0.5), Some(4));
        // where the centre card overlaps its right neighbour, the centre wins
        let r = G.slot(1.0).rect;
        assert_eq!(G.hit(4.0, 10, r.x + 2.0, r.y + r.h * 0.5), Some(4));
        assert_eq!(G.hit(4.0, 10, r.x + r.w - 2.0, r.y + r.h * 0.5), Some(5));
        // above the cards: nothing
        assert_eq!(G.hit(4.0, 10, G.w * 0.5, 5.0), None);
        // no card past the list's end
        assert_eq!(G.hit(9.0, 10, r.x + r.w - 2.0, r.y + r.h * 0.5), None);
    }
}
