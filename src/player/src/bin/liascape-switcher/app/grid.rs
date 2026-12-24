//! The grid's drawing (Down from the strip): its two tabs, the cards in rows with their stills and titles, the
//! picked card's live preview over its still, the Library tab's marks on the playlist's cards. Its state is
//! `model.rs`'s, its geometry `layout.rs`'s `Grid`, its pictures `stills.rs` and, for the picked card, `tiles.rs`.

use std::collections::{HashMap, HashSet};

use crate::anim::{self, Spring, Tween, ease_out, progress, spring_soft_at};
use crate::data::Look;
use crate::layout::Rect;
use crate::model::{Tab, View};
use crate::render::{Card, delete_texture, hex, pm};
use crate::stills::Pic;
use crate::text::Weight;

use serde_json::json;

use super::{App, Slot, TitleStep, label_key, label_stale, title_step};

/// Card titles laid out a frame at most: the grid's first frame never waits on thirty shapings; the rest follow on the
/// next frames.
const NEW_TITLES: usize = 6;
/// Card titles kept laid out at most; past this the ones out of view go.
const KEEP_TITLES: usize = 160;

/// A card's own motion, as a Library card's: picked (its lift, its growth and the deeper shadow on the soft spring) and
/// hovered (the lift over `anim::HOVER_MS`, the shadow and glow over `anim::SHADOW_MS`). Motion off nothing moves: the
/// picked card is lifted at once (a state, as `.card.focused`), a hover only glows, fading in `anim::FADE_MS`.
pub struct Lift {
    pick: Spring,
    hover: Tween,
    glow: Tween,
    /// The frame (its `now`) that last drew the card
    drawn: f64,
}

impl Lift {
    pub(super) fn new() -> Lift {
        Lift {
            pick: Spring::soft(0.0),
            hover: Tween::new(0.0),
            glow: Tween::new(0.0),
            drawn: f64::NAN,
        }
    }

    /// Head for picked / hovered; (picked, hover's lift, hover's glow) now.
    pub(super) fn step(&mut self, picked: bool, hovered: bool, now: f64, dt: f64, motion: bool) -> (f32, f32, f32) {
        let p = if picked { 1.0 } else { 0.0 };
        let h = if hovered { 1.0 } else { 0.0 };
        self.drawn = now;
        if motion {
            self.pick.target = p;
            self.pick.step(dt);
            self.hover.set(h, now, anim::HOVER_MS);
            self.glow.set(h, now, anim::SHADOW_MS);
        } else {
            self.pick.snap(p);
            self.hover.set(0.0, now, 0.0);
            self.glow.set(h, now, anim::FADE_MS);
        }
        (self.pick.x as f32, self.hover.at(now), self.glow.at(now))
    }

    /// Still moving: a frame is wanted.
    pub(super) fn moving(&self, now: f64) -> bool {
        !self.pick.settled() || !self.hover.done(now) || !self.glow.done(now)
    }

    /// At rest unpicked and unhovered: nothing to keep. A card no longer drawn this frame (a search hid it, it scrolled
    /// out) goes too, moving or not: nothing steps it, and kept it would ask for frames for ever.
    pub(super) fn resting(&self, now: f64) -> bool {
        self.pick.settled()
            && self.pick.target == 0.0
            && self.hover.done(now)
            && self.glow.done(now)
            && self.hover.target() == 0.0
            && self.glow.target() == 0.0
    }
}

/// `a` to `b` by `k`.
pub(super) fn mix(a: f32, b: f32, k: f32) -> f32 {
    a + (b - a) * k
}

pub(super) fn mix4(a: [f32; 4], b: [f32; 4], k: f32) -> [f32; 4] {
    [
        mix(a[0], b[0], k),
        mix(a[1], b[1], k),
        mix(a[2], b[2], k),
        mix(a[3], b[3], k),
    ]
}

impl App {
    /// The grid, `amount` of the way in (the strip and the grid trading places), `vis` the switcher's own open / close
    /// fade. Returns the picked card's item: its live preview is the only one that plays.
    pub(super) fn draw_grid(&mut self, look: &Look, now: f64, vis: f32, amount: f32) -> Option<usize> {
        let g = self.geo();
        let gr = g.grid();
        let s = g.s;
        let motion = self.motion();
        let since = self.view_at.map(|t| now - t).unwrap_or(f64::INFINITY);
        let gl = &self.gfx.gl;
        // the stills at the card's own pixels (the output's scale in), grown as when picked: sharp at rest, and the rest
        // a hair smaller than their picture, never enlarged
        let k = 1.0 + anim::PICK_SCALE;
        self.stills
            .set_size(gl, (gr.card_w * k).round() as u32, (gr.card_h * k).round() as u32);
        let m = self.model.as_ref()?;
        let entering = m.view == View::Grid;
        let t = &look.theme;
        let accent = hex(&t.accent);
        let text_c = hex(&t.text_color);
        let subtext = hex(&t.subtext);
        let surface0 = hex(&t.surface0);
        let surface1 = hex(&t.surface1);
        let surface2 = hex(&t.surface2);
        let shadow_c = hex(&t.bg_crust);
        let a = vis * amount;
        if a <= 0.0 {
            return None;
        }
        // going: the grid sinks a little as it fades (motion on)
        let sink = if motion && !entering { (1.0 - amount) * 18.0 * s } else { 0.0 };

        // the tabs: the playlist's name and the Library, the lit one in the text colour over the accent's underline,
        // which glides between them (motion on)
        let names = [m.playlist_label(), "Library".to_string()];
        let mut sizes = [(0.0f32, 0.0f32, 0.0f32); 2];
        for (k, name) in names.iter().enumerate() {
            let slot = if k == 0 { "tab0" } else { "tab1" };
            if let Some(l) = Self::label(
                &mut self.labels,
                &mut self.fonts,
                gl,
                slot,
                name,
                15.0 * s,
                Weight::SemiBold,
                g.w * 0.35,
                3.5 * s,
            ) {
                sizes[k] = (l.text_w, l.pad, l.h);
            }
        }
        let tab_gap = 36.0 * s;
        let mut x = ((g.w - sizes[0].0 - tab_gap - sizes[1].0) * 0.5).round();
        let ty = g.tabs_y() + sink;
        let lit = if m.tab == Tab::Library { 1 } else { 0 };
        let mut rects = [None; 2];
        for (k, &(w, pad, h)) in sizes.iter().enumerate() {
            let slot = if k == 0 { "tab0" } else { "tab1" };
            if let Some(l) = Self::label(
                &mut self.labels,
                &mut self.fonts,
                gl,
                slot,
                &names[k],
                15.0 * s,
                Weight::SemiBold,
                g.w * 0.35,
                3.5 * s,
            ) {
                let c = if k == lit { text_c } else { subtext };
                self.r
                    .label(gl, &l.tex, x - pad, ty - h * 0.5, pm(c, a), pm(shadow_c, a * 0.9));
            }
            rects[k] = Some(Rect {
                x: x - 10.0 * s,
                y: ty - 18.0 * s,
                w: w + 20.0 * s,
                h: 36.0 * s,
            });
            x += w + tab_gap;
        }
        self.tab_rects = rects;
        if let (Some(r0), Some(r1)) = (rects[0], rects[1]) {
            let k = self.tab_x.x as f32;
            let ux = r0.x + (r1.x - r0.x) * k + 10.0 * s;
            let uw = (r0.w + (r1.w - r0.w) * k - 20.0 * s).max(8.0 * s);
            let glow = look.glows;
            let underline = Card {
                glow: if glow { pm(accent, 0.45) } else { [0.0; 4] },
                glow_r: if glow { 10.0 * s } else { 0.0 },
                opacity: a,
                ..Card::plain(ux, ty + 13.0 * s, uw, (2.5 * s).max(2.0), 1.5 * s, pm(accent, 1.0))
            };
            self.r.card(gl, &underline, None);
        }

        // the cards: a swap (a tab, a playlist, a search, a jump with motion off) draws the ones it replaces first,
        // fading out, then the new ones over them, fading in
        let swap = self
            .swap_at
            .map(|t0| progress(now, t0, if motion { anim::SWAP_MS } else { anim::FADE_MS }) as f32)
            .unwrap_or(1.0);
        let mut passes = Vec::with_capacity(2);
        if let Some((shown, scroll, sel)) = self.swap_from.as_ref().filter(|_| entering) {
            passes.push((shown.as_slice(), *scroll, *sel, 1.0 - swap, false));
        }
        passes.push((m.shown.as_slice(), self.grid_y.x as f32, m.sel, swap, true));
        let fade = if motion { anim::PREVIEW_FADE_MS } else { anim::FADE_MS };
        let mut wanted: Vec<(usize, usize, Pic)> = Vec::new();
        let mut titled = HashSet::new();
        let mut new_titles = NEW_TITLES;
        let mut focus = None;
        let radius = 12.0 * s;
        let dt = self.dt;
        // the picked card's rise, opacity and pick, for its highlight
        let mut sel_at = None;
        for (shown, scroll, sel, pass_a, current) in passes {
            let (sel_row, sel_col) = (sel / gr.cols, sel % gr.cols);
            for i in gr.visible(scroll, shown.len()) {
                let item = shown[i];
                let (row, col) = (i / gr.cols, i % gr.cols);
                let dist = row.abs_diff(sel_row) + col.abs_diff(sel_col);
                if current && let Some(pic) = Pic::of(&m.items[item].preview) {
                    // a row past the area's edge too, so a scroll finds its pictures ready
                    wanted.push((dist, item, pic));
                }
                let mut r = gr.card(i, scroll);
                let edge = gr.edge_alpha(&r);
                if edge <= 0.0 {
                    continue;
                }
                // coming in: each card rises into place on the soft spring, staggered outwards from the picked one
                let (rise, card_a) = if motion && entering {
                    let t = since - anim::STAGGER_MS * dist.min(4) as f64;
                    let k = if t <= 0.0 { 0.0 } else { spring_soft_at(t / 1000.0) as f32 };
                    let fade_in = ease_out((t / anim::VIEW_MS).clamp(0.0, 1.0)) as f32;
                    ((1.0 - k) * 32.0 * s, vis * fade_in)
                } else {
                    (sink, a)
                };
                r.y += rise;
                let opacity = card_a * edge * pass_a;
                if opacity <= 0.0 {
                    continue;
                }
                let picked = current && i == sel;
                let hovered = current && !picked && self.hover == Some(i);
                // the card picked lifts and grows on the soft spring, a hovered one lifts as a Library card does
                let (pk, hl, hg) = if current {
                    self.lifts
                        .entry(item)
                        .or_insert_with(Lift::new)
                        .step(picked, hovered, now, dt, motion)
                } else {
                    (0.0, 0.0, 0.0)
                };
                let up = pk.max(hl);
                let deep = pk.clamp(0.0, 1.0).max(hg);
                let grow = 1.0 + anim::PICK_SCALE * pk;
                // the title's width limit: the slot's, never the card as it grows (a limit that changes makes the title
                // again, shaped and uploaded, every frame of a glide)
                let title_w = r.w;
                let r = Rect {
                    x: r.x - r.w * (grow - 1.0) * 0.5,
                    y: r.y - r.h * (grow - 1.0) * 0.5 - anim::LIFT_PX * s * up,
                    w: r.w * grow,
                    h: r.h * grow,
                };
                if picked {
                    sel_at = Some((rise, opacity, pk));
                }
                // what a click hits: the card as drawn, its title under it (`Grid::hit`), where it isn't faded out
                if current && edge > 0.5 {
                    self.drawn.push((View::Grid, i, Rect { h: r.h + gr.label_h, ..r }));
                }
                let still = self.stills.get(item);
                let still_a = still.map(|st| progress(now, st.shown_at, fade) as f32).unwrap_or(0.0);
                // a hover's edge: the Library's glow ring (the accent at 55 %), or with glow off a lighter edge
                let hover_edge = if look.glows {
                    pm(accent, 0.55)
                } else {
                    pm(surface2, 1.0)
                };
                let card = Card {
                    x: r.x,
                    y: r.y,
                    w: r.w,
                    h: r.h,
                    radius,
                    fill: pm(surface0, 1.0),
                    tex_a: still_a,
                    dim: mix(0.18, 0.05, hg) * (1.0 - pk.clamp(0.0, 1.0)),
                    border_w: 1.0 * s,
                    border: mix4(pm(surface1, 0.9), hover_edge, hg),
                    glow: if look.glows { pm(accent, 0.35 * hg) } else { [0.0; 4] },
                    glow_r: if look.glows { 22.0 * s } else { 0.0 },
                    // the Library card's shadow: `0 1px 3px` (.4) at rest, `0 8px 24px` (.5) lifted
                    shadow_a: mix(0.4, 0.5, deep),
                    shadow_r: mix(3.0, 24.0, deep) * s,
                    shadow_y: mix(1.0, 8.0, deep) * s,
                    opacity,
                    hollow: false,
                };
                self.r.card(gl, &card, still.map(|st| &st.tex));
                if picked {
                    focus = Some(item);
                    // its live preview over the still, inside the border, fading in from its first frame
                    if let Some((tex, at)) = self
                        .tiles
                        .get(item)
                        .and_then(|tile| Some((tile.target.as_ref()?, tile.shown_at?)))
                    {
                        let bw = card.border_w;
                        let over = Card {
                            tex_a: progress(now, at, fade) as f32,
                            opacity,
                            ..Card::plain(r.x + bw, r.y + bw, r.w - 2.0 * bw, r.h - 2.0 * bw, radius - bw, [0.0; 4])
                        };
                        self.r.card(gl, &over, Some(&tex.tex));
                    }
                }
                // the Library tab: the playlist's cards carry the accent's dot
                if current && m.view == View::Grid && m.tab == Tab::Library && m.in_playlist(item) {
                    let d = (14.0 * s).round();
                    let dot = Card {
                        border_w: 2.0 * s,
                        border: pm(shadow_c, 0.85),
                        shadow_a: 0.35,
                        shadow_r: 6.0 * s,
                        shadow_y: 1.0 * s,
                        opacity,
                        ..Card::plain(r.x + r.w - d - 8.0 * s, r.y + 8.0 * s, d, d, d * 0.5, pm(accent, 1.0))
                    };
                    self.r.card(gl, &dot, None);
                }
                // its title under it, shaped like every title (`text::label`); a few new ones a frame
                let slot = Slot::Card(item);
                let key = label_key(&m.items[item].title, 13.0 * s, Weight::Medium, title_w, 3.0 * s);
                let stale = label_stale(self.labels.get(&slot).map(|l| &l.key), &key);
                match title_step(&mut new_titles, stale, self.fonts.is_some()) {
                    TitleStep::Have | TitleStep::Make => {}
                    // the rest follow on the next frames
                    TitleStep::Wait => {
                        self.dirty = true;
                        continue;
                    }
                    // fonts still loading arrive with a frame of their own (`Msg::Fonts`); failed, never
                    TitleStep::Skip => continue,
                }
                titled.insert(item);
                if let Some(l) = Self::label(
                    &mut self.labels,
                    &mut self.fonts,
                    gl,
                    slot,
                    &m.items[item].title,
                    13.0 * s,
                    Weight::Medium,
                    title_w,
                    3.0 * s,
                ) {
                    let c = if picked { text_c } else { subtext };
                    self.r.label(
                        gl,
                        &l.tex,
                        r.x + (r.w - l.text_w) * 0.5 - l.pad,
                        r.y + r.h + 8.0 * s - l.pad,
                        pm(c, opacity),
                        pm(shadow_c, opacity * 0.9),
                    );
                }
            }
        }

        // the highlight: the accent ring and its glow, gliding from the card left to the card picked (motion on) and
        // there lifted and grown as the card is (Guard: scripts/test-switcher.sh § drive "the grid: …the highlight
        // glides")
        if let Some((rise, opacity, pk)) = sel_at {
            let at = Rect {
                x: gr.left + self.ring_c.x as f32 * (gr.card_w + gr.gap),
                y: gr.top + (self.ring_r.x as f32 - self.grid_y.x as f32) * gr.pitch_y() + rise,
                w: gr.card_w,
                h: gr.card_h,
            };
            let grow = 1.0 + anim::PICK_SCALE * pk;
            let glows = look.glows;
            let ring = Card {
                border_w: 2.0 * s,
                border: pm(accent, 0.95),
                // `.card.focused`'s `0 0 26px -2px` accent glow
                glow: if glows { pm(accent, 0.42) } else { [0.0; 4] },
                glow_r: if glows { 26.0 * s } else { 0.0 },
                opacity,
                hollow: true,
                ..Card::plain(
                    at.x - at.w * (grow - 1.0) * 0.5,
                    (at.y - at.h * (grow - 1.0) * 0.5 - anim::LIFT_PX * s * pk).round(),
                    at.w * grow,
                    at.h * grow,
                    radius,
                    [0.0; 4],
                )
            };
            self.r.card(gl, &ring, None);
            let (c, row) = (self.ring_c.x, self.ring_r.x);
            if !self.ring_c.settled() || !self.ring_r.settled() {
                self.trace(
                    "ring",
                    json!({ "c": (c * 100.0).round() / 100.0, "r": (row * 100.0).round() / 100.0 }),
                );
            }
        }
        // nothing to show: say why where the cards would be
        if m.shown.is_empty() {
            let msg = match (m.query.trim().is_empty(), m.tab) {
                (true, Tab::Library) => "Your library is empty: add wallpapers in Liascape first.".to_string(),
                (true, Tab::Playlist) => format!("{} is empty.", m.playlist_label()),
                (false, Tab::Library) => {
                    format!("Nothing in your library matches “{}”.", m.query.trim())
                }
                (false, Tab::Playlist) => format!("Nothing in {} matches “{}”.", m.playlist_label(), m.query.trim()),
            };
            if let Some(l) = Self::label(
                &mut self.labels,
                &mut self.fonts,
                gl,
                "grid_empty",
                &msg,
                15.0 * s,
                Weight::Medium,
                g.w * 0.8,
                3.5 * s,
            ) {
                self.r.label(
                    gl,
                    &l.tex,
                    (g.w - l.text_w) * 0.5 - l.pad,
                    gr.top + 48.0 * s + sink,
                    pm(subtext, a),
                    pm(shadow_c, a),
                );
            }
        }

        // the stills, the picked card's first, then outwards
        wanted.sort_by_key(|w| w.0);
        let list: Vec<(usize, Pic)> = wanted.iter().map(|w| (w.1, w.2)).collect();
        self.stills.want(&list);

        // the titles out of view go once there are many
        if self.labels.keys().filter(|k| matches!(k, Slot::Card(_))).count() > KEEP_TITLES {
            let gone: Vec<Slot> = self
                .labels
                .keys()
                .copied()
                .filter(|k| matches!(k, Slot::Card(i) if !titled.contains(i)))
                .collect();
            for k in gone {
                if let Some(l) = self.labels.remove(&k) {
                    delete_texture(gl, l.tex);
                }
            }
        }
        focus
    }
}

/// After a frame (its `now`): drop the lifts with nothing to keep. Guard: tests::a_lift_whose_card_is_no_longer_drawn_goes
pub(super) fn retire(lifts: &mut HashMap<usize, Lift>, now: f64) {
    lifts.retain(|_, l| l.drawn == now && !l.resting(now));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lift_whose_card_is_no_longer_drawn_goes() {
        let mut lifts = HashMap::new();
        lifts.entry(1).or_insert_with(Lift::new).step(true, false, 0.0, 1.0 / 60.0, true);
        lifts.entry(2).or_insert_with(Lift::new).step(true, false, 0.0, 1.0 / 60.0, true);
        // the next frame draws card 2 only (card 1 hidden by a search, its spring still moving)
        lifts.get_mut(&2).unwrap().step(true, false, 16.0, 1.0 / 60.0, true);
        assert!(lifts[&1].moving(16.0));
        retire(&mut lifts, 16.0);
        assert!(!lifts.contains_key(&1), "an undrawn card's lift keeps no frames coming");
        assert!(lifts.contains_key(&2), "a drawn one moving stays");
        assert!(!lifts.values().any(|l| l.moving(16.0) && l.drawn != 16.0));
    }
}
