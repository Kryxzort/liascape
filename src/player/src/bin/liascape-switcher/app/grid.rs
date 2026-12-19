//! The grid's drawing (Down from the strip): its two tabs, the cards in rows with their stills and titles, the
//! picked card's live preview over its still, the Library tab's marks on the playlist's cards. Its state is
//! `model.rs`'s, its geometry `layout.rs`'s `Grid`, its pictures `stills.rs` and, for the picked card, `tiles.rs`.

use std::collections::HashSet;

use crate::anim::{self, ease_out, progress, spring_soft_at};
use crate::data::Look;
use crate::layout::Rect;
use crate::model::{Tab, View};
use crate::render::{Card, delete_texture, hex, pm};
use crate::stills::Pic;
use crate::text::Weight;

use super::{App, Slot};

/// Card titles laid out a frame at most: the grid's first frame never waits on thirty shapings; the rest follow on the
/// next frames.
const NEW_TITLES: usize = 6;
/// Card titles kept laid out at most; past this the ones out of view go.
const KEEP_TITLES: usize = 160;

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
        self.stills.set_size(gl, gr.card_w as u32, gr.card_h as u32);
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
                let still = self.stills.get(item);
                let still_a = still.map(|st| progress(now, st.shown_at, fade) as f32).unwrap_or(0.0);
                let glows = look.glows && picked;
                let card = Card {
                    x: r.x,
                    y: r.y,
                    w: r.w,
                    h: r.h,
                    radius,
                    fill: pm(surface0, 1.0),
                    tex_a: still_a,
                    dim: if picked {
                        0.0
                    } else if hovered {
                        0.05
                    } else {
                        0.18
                    },
                    border_w: if picked { 2.0 * s } else { 1.0 * s },
                    border: if picked {
                        pm(accent, 0.95)
                    } else if hovered {
                        pm(surface2, 1.0)
                    } else {
                        pm(surface1, 0.9)
                    },
                    glow: if glows { pm(accent, 0.42) } else { [0.0; 4] },
                    glow_r: if glows { 22.0 * s } else { 0.0 },
                    shadow_a: 0.4,
                    shadow_r: 20.0 * s,
                    shadow_y: 8.0 * s,
                    opacity,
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
                if !self.labels.contains_key(&slot) {
                    if new_titles == 0 {
                        self.dirty = true;
                        continue;
                    }
                    new_titles -= 1;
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
                    r.w,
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

        // nothing to show: say why where the cards would be
        if m.shown.is_empty() {
            let msg = match (m.query.trim().is_empty(), m.tab) {
                (true, Tab::Library) => "Your library is empty: add wallpapers in Liascape first.".to_string(),
                (true, Tab::Playlist) => format!("{} is empty.", m.playlist_label()),
                (false, Tab::Library) => format!("Nothing in your library matches “{}”.", m.query.trim()),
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
