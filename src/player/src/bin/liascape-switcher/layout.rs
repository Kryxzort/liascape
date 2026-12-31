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

/// The card drawn on top at (`px`, `py`) in `view`, from the rects a frame drew its cards at (each with the view it was
/// drawn for, in draw order): a picked card grown and lifted, a hovered one lifted, answers where it shows, not where
/// its slot is; the view fading out (the grid closing over the strip, the strip under the grid coming in) never
/// answers. Guards: tests::a_click_finds_the_card_where_it_is_drawn, tests::a_click_hits_only_the_view_coming_in
pub fn topmost<V: PartialEq>(drawn: &[(V, usize, Rect)], view: V, px: f32, py: f32) -> Option<usize> {
    drawn.iter().rev().find(|(v, _, r)| *v == view && r.contains(px, py)).map(|&(_, i, _)| i)
}

/// The card a click or hover at (`px`, `py`) hits in `view`: where a frame drew it (`topmost`) once one drew that view,
/// so a lifted card's exposed slot below it hits nothing; before the first frame drew it (the rects are emptied when the
/// list or the view changes) the card's slot (`slot`). Guard: tests::a_click_below_a_lifted_card_hits_nothing
pub fn hit_drawn<V: PartialEq>(
    drawn: &[(V, usize, Rect)],
    view: V,
    px: f32,
    py: f32,
    slot: impl FnOnce() -> Option<usize>,
) -> Option<usize> {
    if drawn.iter().any(|(v, _, _)| *v == view) { topmost(drawn, view, px, py) } else { slot() }
}

/// The pointer over the switcher and the card it hovers (an index into the cards shown). The compositor speaks only when
/// the pointer moves, so what the cards do under a still one is told here: while they glide or change none is hovered,
/// and once they rest the one that came under it is. Guard: tests::a_hover_never_outlives_what_the_pointer_is_over
#[derive(Debug, Default)]
pub struct Pointer {
    /// Where it is (logical px), while it is over the switcher.
    at: Option<(f64, f64)>,
    card: Option<usize>,
    /// The cards moved under it since it was last placed.
    moved_under: bool,
}

impl Pointer {
    pub fn card(&self) -> Option<usize> {
        self.card
    }

    /// It is at `at`, over `card`: whether another card is hovered now.
    pub fn over(&mut self, at: (f64, f64), card: Option<usize>) -> bool {
        self.at = Some(at);
        std::mem::replace(&mut self.card, card) != card
    }

    /// It left the switcher (or its mouse went): whether a card was hovered.
    pub fn left(&mut self) -> bool {
        self.at = None;
        self.card.take().is_some()
    }

    /// The cards move or change under it.
    pub fn cards_move(&mut self) {
        self.card = None;
        self.moved_under = true;
    }

    /// The cards rest: where to look for the card under it again, once a move.
    pub fn cards_rest(&mut self) -> Option<(f64, f64)> {
        std::mem::take(&mut self.moved_under).then_some(self.at).flatten()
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

/// The grid (Down from the strip): its two tabs and the search box at the top, then the cards in rows, 16:9 with the
/// title under each, as many columns as fit cards about 270 CSS px wide (2 to 8), scrolled by whole rows.
#[derive(Debug, Clone, Copy)]
pub struct Grid {
    pub cols: usize,
    pub card_w: f32,
    pub card_h: f32,
    /// The first column's left edge.
    pub left: f32,
    /// The cards' area: the first row's top unscrolled, and where the picked row's title may end at most (the cards
    /// themselves go on to `edge`, the screen's bottom, past which the last row shown is cut: more follows below).
    pub top: f32,
    pub bottom: f32,
    pub edge: f32,
    pub gap: f32,
    /// The title's room under each card.
    pub label_h: f32,
}

impl Grid {
    fn pitch_x(&self) -> f32 {
        self.card_w + self.gap
    }

    pub fn pitch_y(&self) -> f32 {
        self.card_h + self.label_h + self.gap
    }

    /// The rows the area shows whole (at least one).
    #[cfg(test)]
    pub fn rows_in_view(&self) -> usize {
        ((self.bottom - self.top + self.gap) / self.pitch_y()).floor().max(1.0) as usize
    }

    /// How far (rows) the picked row's top may sit below the area's top with its title still above `bottom`.
    fn last_row_at(&self) -> f32 {
        ((self.bottom - self.top - self.card_h - self.label_h) / self.pitch_y()).max(0.0)
    }

    /// Card `i`'s picture with the grid scrolled `scroll` rows down.
    pub fn card(&self, i: usize, scroll: f32) -> Rect {
        let (row, col) = (i / self.cols, i % self.cols);
        Rect {
            x: self.left + col as f32 * self.pitch_x(),
            y: (self.top + (row as f32 - scroll) * self.pitch_y()).round(),
            w: self.card_w,
            h: self.card_h,
        }
    }

    /// The scroll (rows, a fraction too) that shows `sel`'s row whole, from `scroll`: unchanged while it shows, else
    /// just enough, so the next row still shows cut at the screen's edge. Guard:
    /// tests::the_grid_scrolls_just_enough_to_show_the_picked_row
    pub fn follow(&self, sel: usize, scroll: f32) -> f32 {
        let row = (sel / self.cols) as f32;
        let last_top = row - self.last_row_at();
        if row < scroll {
            row
        } else if scroll < last_top {
            last_top
        } else {
            scroll
        }
    }

    /// A card's fade at the area's top: whole below it, gone a quarter of a row past it (under the search box: a scroll
    /// stopping a fraction of a row down leaves little of the row above showing there). At the bottom none: the screen's
    /// edge cuts the last row shown, a sign that more follows. Guard: tests::the_last_row_runs_past_the_screens_edge
    pub fn edge_alpha(&self, r: &Rect) -> f32 {
        let fade = self.pitch_y() * 0.25;
        let over_top = (self.top - r.y).max(0.0);
        let on_screen = if r.y < self.edge { 1.0 } else { 0.0 };
        (1.0 - over_top / fade).clamp(0.0, 1.0) * on_screen
    }

    /// The cards a scroll draws (some only partly): whole rows from the one above the area to the one the screen's edge
    /// cuts, and one more (a scroll's glide brings it in).
    pub fn visible(&self, scroll: f32, n: usize) -> std::ops::Range<usize> {
        let first = (scroll - 1.0).floor().max(0.0) as usize;
        let last = (scroll + (self.edge - self.top) / self.pitch_y() + 1.0).ceil() as usize;
        (first * self.cols).min(n)..((last + 1) * self.cols).min(n)
    }

    /// The card under (`px`, `py`), its title included, where it shows at all.
    pub fn hit(&self, scroll: f32, n: usize, px: f32, py: f32) -> Option<usize> {
        self.visible(scroll, n).find(|&i| {
            let r = self.card(i, scroll);
            self.edge_alpha(&r) > 0.5
                && Rect {
                    h: r.h + self.label_h,
                    ..r
                }
                .contains(px, py)
        })
    }
}

impl Geo {
    /// The grid's tabs: their row's middle.
    pub fn tabs_y(&self) -> f32 {
        (40.0 * self.s).round()
    }

    /// The grid's search box: under the tabs, the strip's size.
    pub fn grid_search(&self) -> Rect {
        let b = self.search();
        Rect {
            y: (72.0 * self.s).round(),
            ..b
        }
    }

    pub fn grid(&self) -> Grid {
        let s = self.s;
        let gap = (22.0 * s).round();
        let avail = self.w - 2.0 * (48.0 * s).round();
        let cols = ((avail + gap) / (270.0 * s + gap)).floor().clamp(2.0, 8.0) as usize;
        let card_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).floor().max(16.0);
        let used = cols as f32 * card_w + (cols as f32 - 1.0) * gap;
        let b = self.grid_search();
        Grid {
            cols,
            card_w,
            card_h: (card_w * 9.0 / 16.0).round(),
            left: ((self.w - used) * 0.5).round(),
            top: (b.y + b.h + 28.0 * s).round(),
            bottom: self.h - (20.0 * s).round(),
            edge: self.h,
            gap,
            label_h: (30.0 * s).round(),
        }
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
    fn a_hover_never_outlives_what_the_pointer_is_over() {
        let mut p = Pointer::default();
        assert!(p.over((10.0, 10.0), Some(4)) && !p.over((11.0, 10.0), Some(4)));
        // out over another monitor, or off the switcher's edge: the card it was on drops
        assert!(p.left(), "a frame shows it");
        assert_eq!(p.card(), None);
        assert!(!p.left());
        // the wheel: the grid scrolls under a still pointer, card 4 glides away from it
        p.over((10.0, 10.0), Some(4));
        p.cards_move();
        assert_eq!(p.card(), None, "card 4 is somewhere else now");
        assert_eq!(p.cards_rest(), Some((10.0, 10.0)), "looked for again where the pointer is");
        assert_eq!(p.cards_rest(), None, "once");
        // gone meanwhile: nothing to look for
        p.cards_move();
        p.left();
        assert_eq!(p.cards_rest(), None);
    }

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

    #[test]
    fn the_grid_fills_the_width_in_columns_of_16_9_cards_under_its_search_box() {
        let g = G.grid();
        assert_eq!(g.cols, 6);
        assert!((g.card_h - g.card_w * 9.0 / 16.0).abs() <= 0.5);
        let last = g.card(g.cols - 1, 0.0);
        assert!(g.left >= 48.0 && last.x + last.w <= G.w - 48.0, "{g:?}");
        assert!((g.left - (G.w - last.x - last.w)).abs() <= 1.0, "centred");
        let b = G.grid_search();
        assert!(b.y > G.tabs_y() && g.top > b.y + b.h, "tabs, then search, then cards");
        assert_eq!(g.rows_in_view(), 4);
        let small = Geo {
            w: 1280.0,
            h: 720.0,
            s: 1.0,
        };
        assert_eq!(small.grid().cols, 4);
        let tiny = Geo {
            w: 400.0,
            h: 300.0,
            s: 1.0,
        };
        assert_eq!((tiny.grid().cols, tiny.grid().rows_in_view()), (2, 1), "at least two columns, one row");
    }

    #[test]
    fn the_grid_scrolls_just_enough_to_show_the_picked_row() {
        let g = G.grid(); // 6 columns, 4 rows in view
        assert_eq!(g.follow(0, 0.0), 0.0);
        assert_eq!(g.follow(3 * 6, 0.0), 0.0, "the fourth row shows");
        let to5 = g.follow(4 * 6, 0.0);
        assert!(
            to5 > 0.0 && to5 < 1.0,
            "the fifth: down just enough, not a whole row: {to5}"
        );
        let r = g.card(4 * 6, to5);
        assert!(
            (r.y + r.h + g.label_h - g.bottom).abs() <= 1.0,
            "its title at the area's end: {r:?}"
        );
        assert_eq!(g.follow(6, 3.0), 1.0, "back up: that row at the top");
        assert_eq!(g.follow(4 * 6 + 5, 2.0), 2.0, "already in view: unchanged");
    }

    #[test]
    fn a_click_in_the_grid_finds_the_card_or_its_title() {
        let g = G.grid();
        let r = g.card(7, 0.0); // the second row's second card
        assert_eq!(g.hit(0.0, 20, r.x + r.w * 0.5, r.y + r.h * 0.5), Some(7));
        assert_eq!(g.hit(0.0, 20, r.x + r.w * 0.5, r.y + r.h + g.label_h * 0.5), Some(7), "its title");
        assert_eq!(g.hit(0.0, 20, r.x - g.gap * 0.5, r.y + r.h * 0.5), None, "between cards");
        assert_eq!(g.hit(0.0, 7, r.x + r.w * 0.5, r.y + r.h * 0.5), None, "past the list's end");
        // scrolled a row down: the first row is above the area, gone
        let above = g.card(0, 1.0);
        assert_eq!(g.edge_alpha(&above), 0.0);
        assert_eq!(g.hit(1.0, 20, above.x + 5.0, above.y + above.h - 5.0), None);
        assert_eq!(g.edge_alpha(&g.card(7, 1.0)), 1.0);
        assert_eq!(
            g.visible(0.0, 100),
            0..42,
            "the rows in view, the one the edge cuts and one past"
        );
    }

    #[test]
    fn a_click_finds_the_card_where_it_is_drawn() {
        let at = |x: f32, y: f32| Rect { x, y, w: 100.0, h: 50.0 };
        // card 4 lifted 6 px and grown over card 5's edge, drawn after it
        let drawn = [(0, 5, at(100.0, 0.0)), (0, 4, Rect { x: 0.0, y: -6.0, w: 104.0, h: 52.0 })];
        assert_eq!(topmost(&drawn, 0, 50.0, -3.0), Some(4), "the lifted part above its slot");
        assert_eq!(topmost(&drawn, 0, 102.0, 20.0), Some(4), "the grown part over its neighbour (on top)");
        assert_eq!(topmost(&drawn, 0, 150.0, 20.0), Some(5));
        assert_eq!(topmost(&drawn, 0, 50.0, 80.0), None);
    }

    #[test]
    fn a_click_below_a_lifted_card_hits_nothing() {
        let (strip, grid) = (0, 1);
        // card 4 lifted 6 px: drawn at y -6..44, its slot (0..50) is exposed from 44 down
        let drawn = [(strip, 4, Rect { x: 0.0, y: -6.0, w: 100.0, h: 50.0 })];
        let slot = |i: usize| move || Some(i);
        assert_eq!(hit_drawn(&drawn, strip, 50.0, 20.0, slot(4)), Some(4));
        assert_eq!(hit_drawn(&drawn, strip, 50.0, 47.0, slot(4)), None, "the exposed strip under the lifted card");
        // nothing drawn for the view yet (just changed): the slot answers
        assert_eq!(hit_drawn(&drawn, grid, 50.0, 47.0, slot(4)), Some(4));
        assert_eq!(hit_drawn::<i32>(&[], strip, 50.0, 47.0, slot(4)), Some(4));
    }

    #[test]
    fn a_click_hits_only_the_view_coming_in() {
        // the grid closing: its card 9, all but faded out, drawn after (over) the strip's centre card 0
        let (strip, grid) = (0, 1);
        let drawn = [(strip, 0, Rect { x: 0.0, y: 0.0, w: 100.0, h: 60.0 }), (grid, 9, Rect { x: 10.0, y: 10.0, w: 50.0, h: 30.0 })];
        assert_eq!(topmost(&drawn, strip, 20.0, 20.0), Some(0), "the strip's card, not the grid going away");
        assert_eq!(topmost(&drawn, grid, 20.0, 20.0), Some(9));
    }

    #[test]
    fn the_last_row_runs_past_the_screens_edge() {
        let g = G.grid(); // 4 rows whole, the fifth cut by the screen's bottom
        let cut = g.card(4 * 6, 0.0);
        assert!(
            cut.y < G.h && cut.y + cut.h > G.h,
            "the fifth row's cards cross the edge: {cut:?}"
        );
        assert_eq!(
            g.edge_alpha(&cut),
            1.0,
            "drawn whole up to the edge, never faded out short of it"
        );
        assert_eq!(g.edge, G.h);
        assert_eq!(
            g.edge_alpha(&g.card(5 * 6, 0.0)),
            0.0,
            "the row below the edge: not drawn"
        );
        assert!(g.visible(0.0, 100).contains(&(4 * 6)), "the cut row is drawn");
        let to5 = g.follow(4 * 6, 0.0);
        assert!(g.edge_alpha(&g.card(0, to5)) < 0.15, "scrolled to show the cut row, the top row all but gone");
    }

    #[test]
    fn a_short_surface_still_takes_a_click_on_the_picked_card_and_the_first_row() {
        // 1920x300 and every height between: the area under the search box can be shorter than one row with its title
        for h in (100..=1080).step_by(10) {
            let g = Geo { h: h as f32, ..G }.grid();
            for sel in 0..40 {
                let scroll = g.follow(sel, 0.0);
                let r = g.card(sel, scroll);
                // a card whose top is on the surface can be clicked there
                if r.y + 4.0 < h as f32 {
                    assert_eq!(
                        g.hit(scroll, 40, r.x + r.w * 0.5, r.y + 2.0),
                        Some(sel),
                        "h {h}: the picked card {sel} ({r:?}, scroll {scroll})"
                    );
                }
            }
            for i in 0..g.cols {
                let r = g.card(i, 0.0);
                if r.y + 4.0 < h as f32 {
                    assert_eq!(g.hit(0.0, 40, r.x + r.w * 0.5, r.y + 2.0), Some(i), "h {h}: first-row card {i}");
                }
            }
        }
    }
}
