//! The switcher itself: its state, what a key or a click does, and each frame's drawing. Wayland's callbacks
//! (`wl.rs`) only record and call in here; the loop (`main.rs`) runs [`App::after_dispatch`] after each dispatch.

use std::collections::HashMap;
use std::time::Instant;

use calloop::LoopHandle;
use calloop::channel::Sender;
use liascape_player::gfx::{Gfx, WindowTarget};
use sctk::compositor::{CompositorState, FrameCallbackData, Region};
use sctk::output::OutputState;
use sctk::reexports::client::protocol::{wl_keyboard::WlKeyboard, wl_pointer::WlPointer, wl_seat::WlSeat, wl_shm};
use sctk::reexports::client::{Connection, QueueHandle};
use sctk::reexports::protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::WpCursorShapeDeviceV1;
use sctk::reexports::protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1, zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1,
};
use sctk::registry::RegistryState;
use sctk::seat::SeatState;
use sctk::seat::keyboard::{KeyEvent, Keysym, Modifiers};
use sctk::seat::pointer::cursor_shape::CursorShapeManager;
use sctk::shell::WaylandSurface;
use sctk::shell::wlr_layer::{KeyboardInteractivity, LayerSurface};
use sctk::shm::Shm;
use sctk::shm::raw::RawPool;
use serde_json::json;
use smithay_client_toolkit as sctk;

use crate::anim::{self, Spring, ease_out, progress, spring_soft_at};
use crate::data::{self, Listing, Look};
use crate::layout::{Geo, REACH};
use crate::model::Model;
use crate::render::{Card, Renderer, Texture, delete_texture, hex, pm, texture, texture_of};
use crate::stills::Stills;
use crate::text::{self, Fonts, Weight};
use crate::tiles::Tiles;

/// What the loop hands the app from its threads.
pub enum Msg {
    Listing(Result<Listing, String>),
    Fonts(Result<Fonts, String>),
    /// The look again: settings.json changed while open.
    Look(Look),
    Picked(Result<(), String>),
    /// The desktop's reduce-motion, read at the start.
    ReduceMotion(bool),
    /// A grid card's still, decoded at `size` (RGBA8), or why not (`stills.rs`).
    Still {
        item: usize,
        size: (u32, u32),
        px: Result<Vec<u8>, String>,
    },
}

/// The desktop behind, captured once (wlr-screencopy) and blurred.
#[allow(clippy::large_enum_variant)] // one, in the App
pub enum Capture {
    /// The compositor can't (KDE, GNOME): the backdrop is the dim alone.
    Unavailable,
    /// Waiting for the surface to land on an output.
    Waiting,
    Copying {
        frame: ZwlrScreencopyFrameV1,
        buf: Option<(RawPool, sctk::reexports::client::protocol::wl_buffer::WlBuffer)>,
        /// The shm format, size and stride offered.
        offer: Option<(wl_shm::Format, u32, u32, u32)>,
        y_invert: bool,
    },
    Done {
        tex: Texture,
        y_invert: bool,
        at: f64,
    },
    Failed,
}

/// One rasterized line, cached until its text, size or weight changes.
struct LabelTex {
    key: (String, u32, Weight, u32, u32),
    tex: Texture,
    h: f32,
    pad: f32,
    text_w: f32,
}

pub struct App {
    pub conn: Connection,
    pub qh: QueueHandle<App>,
    pub handle: LoopHandle<'static, App>,
    pub registry: RegistryState,
    pub outputs: OutputState,
    pub seats: SeatState,
    pub compositor: CompositorState,
    pub layer: LayerSurface,
    pub shm: Option<Shm>,
    pub screencopy: Option<ZwlrScreencopyManagerV1>,
    pub cursor_shape: Option<CursorShapeManager>,
    /// The keyboard and the pointer it reads, each with the seat it came from.
    pub keyboard: Option<(WlKeyboard, WlSeat)>,
    pub pointers: Vec<(WlPointer, Option<WpCursorShapeDeviceV1>, WlSeat)>,
    pub mods: Modifiers,

    pub gfx: Gfx,
    pub win: Option<WindowTarget>,
    pub r: Renderer,
    /// The surface's size in logical px (0 until configured).
    pub logical: (u32, u32),
    pub scale: i32,
    pub configured: bool,
    pub frame_pending: bool,
    pub dirty: bool,

    pub model: Option<Model>,
    pub mode: String,
    pub look: Option<Look>,
    /// The desktop asks for less motion (`desktop_motion`; None until read): fades, as with "Smooth window animations"
    /// off.
    pub reduce_motion: Option<bool>,
    pub list_err: Option<String>,
    pub fonts: Option<Fonts>,
    labels: HashMap<&'static str, LabelTex>,
    pub tiles: Tiles,
    /// The grid's still pictures (no core per card).
    stills: Stills,
    pub tiles_woken: bool,
    more_tiles: bool,

    pos: Spring,
    pub opened_at: Option<f64>,
    /// Motion as it was when the open began: a preference arriving mid-entrance applies to later motion only, so the
    /// cards never jump from a fade into a rise.
    pub entrance_motion: Option<bool>,
    closing_at: Option<f64>,
    swap_at: Option<f64>,
    /// When the selection last moved (ms): previews wait for the strip to rest (`anim::SCROLL_REST_MS`).
    stepped_at: f64,
    /// What the strip showed before the swap (its cards, where it stood, the picked one): it fades out under the new.
    swap_from: Option<(Vec<usize>, f32, usize)>,
    last_frame: Option<f64>,
    /// The loop's work on the previews' frames since the last frame (ms): the trace's `frame` counts it with the frame's own.
    tiles_ms: f64,
    hover: Option<usize>,
    pub ptr: Option<(f64, f64)>,
    wheel: f64,

    pub capture: Capture,
    pub enter_at: Option<f64>,

    error: Option<String>,
    picking: bool,
    pub tx: Sender<Msg>,
    /// Set once the switcher is done: the exit code.
    pub exit: Option<i32>,
    t0: Instant,
    shown_logged: bool,
    trace: bool,
}

/// How long to wait for the desktop's picture before opening on the dim alone.
const CAPTURE_WAIT_MS: f64 = 150.0;

impl App {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        conn: Connection,
        qh: QueueHandle<App>,
        handle: LoopHandle<'static, App>,
        registry: RegistryState,
        outputs: OutputState,
        seats: SeatState,
        compositor: CompositorState,
        layer: LayerSurface,
        shm: Option<Shm>,
        screencopy: Option<ZwlrScreencopyManagerV1>,
        cursor_shape: Option<CursorShapeManager>,
        gfx: Gfx,
        r: Renderer,
        tiles: Tiles,
        tx: Sender<Msg>,
        t0: Instant,
    ) -> App {
        let capture = if screencopy.is_some() && shm.is_some() {
            Capture::Waiting
        } else {
            Capture::Unavailable
        };
        App {
            conn,
            qh,
            handle,
            registry,
            outputs,
            seats,
            compositor,
            layer,
            shm,
            screencopy,
            cursor_shape,
            keyboard: None,
            pointers: Vec::new(),
            mods: Modifiers::default(),
            gfx,
            win: None,
            r,
            logical: (0, 0),
            scale: 1,
            configured: false,
            frame_pending: false,
            dirty: true,
            model: None,
            mode: String::new(),
            look: None,
            reduce_motion: None,
            list_err: None,
            fonts: None,
            labels: HashMap::new(),
            tiles,
            stills: Stills::new(tx.clone()),
            tiles_woken: false,
            more_tiles: false,
            pos: Spring::soft(0.0),
            opened_at: None,
            entrance_motion: None,
            closing_at: None,
            swap_at: None,
            stepped_at: f64::NEG_INFINITY,
            swap_from: None,
            last_frame: None,
            tiles_ms: 0.0,
            hover: None,
            ptr: None,
            wheel: 0.0,
            capture,
            enter_at: None,
            error: None,
            picking: false,
            tx,
            exit: None,
            t0,
            shown_logged: false,
            trace: std::env::var_os("LIASCAPE_SWITCHER_TRACE").is_some_and(|v| v == "1"),
        }
    }

    pub fn now(&self) -> f64 {
        self.t0.elapsed().as_secs_f64() * 1000.0
    }

    /// One line of JSON on stderr for the tests (`LIASCAPE_SWITCHER_TRACE=1`).
    fn trace(&self, ev: &str, mut fields: serde_json::Value) {
        if !self.trace {
            return;
        }
        fields["ev"] = json!(ev);
        fields["ms"] = json!((self.now() * 10.0).round() / 10.0);
        eprintln!("{fields}");
    }

    /// The open's own motion: what it was when it began, else the live value.
    fn entrance_motion(&self) -> bool {
        entrance_motion(self.entrance_motion, self.motion())
    }

    fn motion(&self) -> bool {
        motion_on(self.reduce_motion, self.look.as_ref())
    }

    pub fn msg(&mut self, m: Msg) {
        match m {
            Msg::Listing(Ok(l)) => {
                self.mode = l.mode.clone();
                self.look = Some(l.look.clone());
                let m = Model::new(l);
                self.pos.snap(m.sel as f64);
                self.model = Some(m);
                self.trace_selection();
            }
            Msg::Listing(Err(e)) => {
                eprintln!("liascape-switcher: {e}");
                self.list_err = Some(e);
            }
            Msg::ReduceMotion(r) => self.reduce_motion = Some(r),
            Msg::Still { item, size, px } => {
                if let Some(win) = &self.win {
                    let _ = win.make_current(&self.gfx);
                }
                let now = self.now();
                if !self.stills.arrived(&self.gfx.gl, item, size, px, now) {
                    return;
                }
            }
            Msg::Fonts(Ok(f)) => self.fonts = Some(f),
            Msg::Fonts(Err(e)) => eprintln!("liascape-switcher: no text: {e}"),
            Msg::Look(l) => {
                let fields = json!({
                    "accent": l.theme.accent, "motion": l.motion, "glows": l.glows, "translucent": l.translucent,
                });
                self.trace("look", fields);
                self.look = Some(l);
                for (_, old) in self.labels.drain() {
                    delete_texture(&self.gfx.gl, old.tex);
                }
            }
            Msg::Picked(Ok(())) => {
                self.trace("picked", json!({ "ok": true }));
                self.picking = false;
                self.exit_when_closed(0);
            }
            Msg::Picked(Err(e)) => {
                self.trace("picked", json!({ "ok": false, "error": e }));
                self.picking = false;
                // back, with why
                self.error = Some(e);
                self.closing_at = None;
                self.opened_at = Some(self.now());
                self.entrance_motion = Some(self.motion());
                self.layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
                self.layer.wl_surface().set_input_region(None);
            }
        }
        self.dirty = true;
    }

    fn exit_when_closed(&mut self, code: i32) {
        if self.closing_at.is_none() {
            self.closing_at = Some(self.now());
        }
        self.exit.get_or_insert(code);
    }

    pub fn close(&mut self) {
        if self.closing_at.is_none() {
            self.trace("close", json!({}));
            self.closing_at = Some(self.now());
            self.dirty = true;
        }
    }

    fn closed(&self, now: f64) -> bool {
        let len = if self.motion() { anim::CLOSE_MS } else { anim::FADE_MS };
        self.closing_at.is_some_and(|t| now - t >= len)
    }

    /// Whether the loop should come back on its own soon (a wait with a deadline is running).
    pub fn waiting(&self) -> bool {
        self.opened_at.is_none() || self.closing_at.is_some()
    }

    /// After each dispatch: open once everything needed is in, pump the previews, draw if something changed.
    /// Returns the exit code once the switcher is done.
    pub fn after_dispatch(&mut self) -> Option<i32> {
        let now = self.now();
        if self.tiles_woken {
            self.tiles_woken = false;
            self.tiles.drain_wake();
            if self.tiles.pump(&self.gfx.gl, now) {
                self.dirty = true;
            }
            self.tiles_ms += self.now() - now;
        }
        if self.opened_at.is_none() && self.configured && (self.model.is_some() || self.list_err.is_some()) {
            let ready = match &self.capture {
                Capture::Unavailable | Capture::Done { .. } | Capture::Failed => true,
                _ => self.enter_at.is_some_and(|t| now - t > CAPTURE_WAIT_MS) || now > 3.0 * CAPTURE_WAIT_MS,
            };
            if ready {
                if matches!(self.capture, Capture::Waiting | Capture::Copying { .. }) {
                    // too late: a picture copied from now on could hold the switcher's own dim
                    if let Capture::Copying { frame, buf, .. } = std::mem::replace(&mut self.capture, Capture::Failed) {
                        frame.destroy();
                        if let Some((_, b)) = buf {
                            b.destroy();
                        }
                    }
                }
                self.opened_at = Some(now);
                self.entrance_motion = Some(self.motion());
                self.dirty = true;
            }
        }
        if self.closing_at.is_some() && self.closed(now) && !self.picking {
            if self.exit.is_none() {
                self.exit = Some(0);
            }
            return self.exit;
        }
        if self.closing_at.is_some() && !self.closed(now) {
            self.dirty = true;
        }
        if self.dirty && !self.frame_pending {
            self.draw();
        }
        None
    }

    /// The frame callback: draw again if anything still moves.
    pub fn frame_done(&mut self) {
        self.frame_pending = false;
        if self.dirty || self.animating(self.now()) {
            self.draw();
        }
    }

    fn animating(&self, now: f64) -> bool {
        let motion = self.motion();
        let open_len = if self.entrance_motion() {
            anim::OPEN_MS + 6.0 * anim::STAGGER_MS + 300.0
        } else {
            anim::FADE_MS
        };
        let fade = if motion { anim::PREVIEW_FADE_MS } else { anim::FADE_MS };
        self.opened_at.is_some_and(|t| now - t < open_len)
            || self.closing_at.is_some()
            || !self.pos.settled()
            || self.swap_at.is_some_and(|t| now - t < anim::SWAP_MS.max(anim::FADE_MS))
            || self.more_tiles
            || matches!(&self.capture, Capture::Done { at, .. } if now - at < fade)
    }

    // ------------------------------------------------------------------ input

    pub fn key(&mut self, ev: &KeyEvent, repeat: bool) {
        if self.closing_at.is_some() || self.opened_at.is_none() {
            if !repeat && ev.keysym == Keysym::Escape {
                self.close();
            }
            return;
        }
        let ctrl = self.mods.ctrl;
        let Some(m) = &mut self.model else {
            if ev.keysym == Keysym::Escape {
                self.close();
            }
            return;
        };
        let before = (m.shown.clone(), m.sel, m.query.clone());
        match ev.keysym {
            Keysym::Escape => return self.close(),
            Keysym::Return | Keysym::KP_Enter if !repeat => return self.pick(),
            Keysym::Left | Keysym::KP_Left | Keysym::ISO_Left_Tab | Keysym::Up => {
                m.move_by(-1);
            }
            Keysym::Right | Keysym::KP_Right | Keysym::Tab | Keysym::Down => {
                m.move_by(1);
            }
            Keysym::Home if m.query.is_empty() => {
                m.select(0);
            }
            Keysym::End if m.query.is_empty() => {
                m.select(m.shown.len().saturating_sub(1));
            }
            Keysym::BackSpace if ctrl => {
                m.delete_word();
            }
            Keysym::BackSpace => {
                m.backspace();
            }
            Keysym::u if ctrl => {
                m.set_query("");
            }
            _ => {
                if !ctrl
                    && !self.mods.alt
                    && !self.mods.logo
                    && let Some(t) = ev.utf8.as_deref().filter(|t| t.chars().any(|c| !c.is_control()))
                {
                    m.type_text(t);
                }
            }
        }
        self.after_model_change(before);
    }

    /// Glide (or, with motion off, fade) to the new selection; a new set of cards fades in.
    fn after_model_change(&mut self, before: (Vec<usize>, usize, String)) {
        let Some(m) = &self.model else { return };
        let now = self.now();
        let from = (before.0.clone(), self.pos.x as f32, before.1);
        if m.query != before.2 {
            self.trace(
                "query",
                json!({ "q": m.query, "titles": m.shown.iter().map(|&i| &m.items[i].title).collect::<Vec<_>>() }),
            );
            // the search box's text, at least
            self.dirty = true;
        }
        if m.shown != before.0 {
            self.pos.snap(m.sel as f64);
            self.swap_at = Some(now);
            self.swap_from = Some(from);
            self.error = None;
        } else if m.sel != before.1 {
            if self.motion() {
                self.pos.target = m.sel as f64;
            } else {
                // motion off: no glide; the strip cross-fades to where it now stands
                self.pos.snap(m.sel as f64);
                self.swap_at = Some(now);
                self.swap_from = Some(from);
            }
        } else {
            return;
        }
        self.stepped_at = now;
        self.trace_selection();
        self.dirty = true;
    }

    fn trace_selection(&self) {
        if let Some(m) = &self.model {
            self.trace(
                "selected",
                json!({ "index": m.sel, "title": m.picked().map(|i| i.title.clone()), "mode": self.mode }),
            );
        }
    }

    /// Enter: play the picked one. The switcher fades away and gives the keyboard back at once; if it can't play,
    /// it comes back saying why.
    pub fn pick(&mut self) {
        if self.picking {
            return;
        }
        let Some(m) = self.model.as_ref() else { return };
        let Some(path) = m.picked().map(|i| i.path.clone()) else {
            return;
        };
        let playlist = m.pick_playlist().map(str::to_string);
        self.trace("pick", json!({ "path": path, "playlist": playlist }));
        self.picking = true;
        self.error = None;
        self.closing_at = Some(self.now());
        self.layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        if let Ok(empty) = Region::new(&self.compositor) {
            self.layer.wl_surface().set_input_region(Some(empty.wl_region()));
        }
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Picked(data::pick(&path, playlist.as_deref())));
        });
        self.dirty = true;
    }

    fn geo(&self) -> Geo {
        let s = self.scale.max(1) as f32;
        Geo {
            w: self.logical.0 as f32 * s,
            h: self.logical.1 as f32 * s,
            s,
        }
    }

    /// The pointer moved to (`x`, `y`) logical px: hover the card under it.
    pub fn pointer_at(&mut self, x: f64, y: f64) {
        self.ptr = Some((x, y));
        let hover = self.card_at(x, y);
        if hover != self.hover {
            self.hover = hover;
            self.dirty = true;
        }
    }

    fn card_at(&self, x: f64, y: f64) -> Option<usize> {
        let m = self.model.as_ref()?;
        let s = self.scale.max(1) as f64;
        self.geo()
            .hit(self.pos.x as f32, m.shown.len(), (x * s) as f32, (y * s) as f32)
    }

    /// A left click: the centre card plays, a side one comes to the centre, the search box keeps it open, anywhere
    /// else closes.
    pub fn click(&mut self, x: f64, y: f64) {
        if self.closing_at.is_some() || self.opened_at.is_none() {
            return;
        }
        let s = self.scale.max(1) as f64;
        if self.geo().search().contains((x * s) as f32, (y * s) as f32) {
            return;
        }
        let Some(i) = self.card_at(x, y) else {
            return self.close();
        };
        let Some(m) = &mut self.model else { return };
        if i == m.sel {
            return self.pick();
        }
        let before = (m.shown.clone(), m.sel, m.query.clone());
        m.select(i);
        self.after_model_change(before);
    }

    /// The wheel (either axis): one card a notch (a high-resolution wheel's fractions add up to it) or 40 px of a
    /// touchpad's scroll.
    pub fn scroll(&mut self, notches: f64, px: f64) {
        if self.closing_at.is_some() {
            return;
        }
        self.wheel += if notches != 0.0 { notches } else { px / 40.0 };
        let d = self.wheel.trunc();
        if d == 0.0 {
            return;
        }
        self.wheel -= d;
        let Some(m) = &mut self.model else { return };
        let before = (m.shown.clone(), m.sel, m.query.clone());
        m.move_by(d as i64);
        self.after_model_change(before);
    }

    // ------------------------------------------------------------------ drawing

    /// A label for `slot`, rasterized again only when its text, size or width limit changes.
    #[allow(clippy::too_many_arguments)]
    fn label<'a>(
        labels: &'a mut HashMap<&'static str, LabelTex>,
        fonts: &mut Option<Fonts>,
        gl: &glow::Context,
        slot: &'static str,
        text: &str,
        px: f32,
        weight: Weight,
        max_w: f32,
        shadow: f32,
    ) -> Option<&'a LabelTex> {
        let fonts = fonts.as_mut()?;
        let key = (
            text.to_string(),
            (px * 100.0) as u32,
            weight,
            max_w as u32,
            (shadow * 100.0) as u32,
        );
        if labels.get(slot).is_none_or(|l| l.key != key) {
            if let Some(old) = labels.remove(slot) {
                delete_texture(gl, old.tex);
            }
            let l = text::label(fonts, text, px, weight, max_w, shadow);
            let tex = texture(gl, l.w, l.h, glow::RG8, glow::RG, Some(&l.data));
            labels.insert(
                slot,
                LabelTex {
                    key,
                    tex,
                    h: l.h as f32,
                    pad: l.pad as f32,
                    text_w: l.text_w,
                },
            );
        }
        labels.get(slot)
    }

    pub fn draw(&mut self) {
        let Some(win) = &self.win else { return };
        if !self.configured {
            return;
        }
        let now = self.now();
        let gap = self.last_frame.map(|t| now - t);
        let mut want_ms = 0.0;
        let dt = self
            .last_frame
            .map(|t| ((now - t) / 1000.0).clamp(0.0, 0.1))
            .unwrap_or(0.0);
        self.last_frame = Some(now);
        if let Err(e) = win.make_current(&self.gfx) {
            eprintln!("liascape-switcher: {e}");
            return;
        }
        let g = self.geo();
        let (bw, bh) = (g.w as u32, g.h as u32);
        let gl = &self.gfx.gl;
        self.r.begin_window(gl, bw, bh);
        self.dirty = false;
        if self.motion() {
            self.pos.step(dt);
        } else {
            let t = self.pos.target;
            self.pos.snap(t);
        }

        let motion = self.motion();
        let entrance = self.entrance_motion();
        let showing = self.opened_at.is_some();
        if showing && let Some(look) = self.look.clone() {
            let t = &look.theme;
            let opened = self.opened_at.unwrap_or(now);
            let open_p = progress(now, opened, if entrance { anim::OPEN_MS } else { anim::FADE_MS });
            let close_p = self
                .closing_at
                .map(|c| 1.0 - progress(now, c, if motion { anim::CLOSE_MS } else { anim::FADE_MS }))
                .unwrap_or(1.0);
            let vis = (if entrance { ease_out(open_p) } else { open_p } * close_p) as f32;
            let s = g.s;

            // the desktop, blurred, under the theme's darkest colour
            let dim_a = if look.translucent { 0.58 } else { 0.86 };
            let blurred = match &self.capture {
                Capture::Done { tex, y_invert, at } => {
                    let fade = if motion { anim::PREVIEW_FADE_MS } else { anim::FADE_MS };
                    Some((tex, *y_invert, progress(now, *at, fade) as f32))
                }
                _ => None,
            };
            let blur_a = blurred.map(|b| b.2).unwrap_or(0.0) * vis;
            self.r.backdrop(
                gl,
                blurred.map(|b| (b.0, b.1)),
                blur_a,
                pm(hex(&t.bg_crust), dim_a * vis),
            );

            let accent = hex(&t.accent);
            let text_c = hex(&t.text_color);
            let subtext = hex(&t.subtext);
            let muted = hex(&t.muted);
            let surface0 = hex(&t.surface0);
            let surface1 = hex(&t.surface1);
            let surface2 = hex(&t.surface2);
            // the words' halo: the theme's backdrop colour, light on a light theme (a black one smudges dark text)
            let shadow_c = hex(&t.bg_crust);
            let fill_a = if look.translucent { 0.65 } else { 1.0 };
            let (cw, ch) = g.card();
            self.tiles.set_size(gl, cw as u32, ch as u32);
            let swap = self
                .swap_at
                .map(|t| progress(now, t, if motion { anim::SWAP_MS } else { anim::FADE_MS }) as f32)
                .unwrap_or(1.0);

            if swap >= 1.0 {
                self.swap_from = None;
            }
            let mut wanted = Vec::new();
            if let Some(m) = &self.model {
                // a swap draws the strip it replaces first, fading out, then the new one over it, fading in
                let mut passes = Vec::with_capacity(2);
                if let Some((shown, pos, sel)) = &self.swap_from {
                    passes.push((shown.as_slice(), *pos, *sel, 1.0 - swap, false));
                }
                passes.push((m.shown.as_slice(), self.pos.x as f32, m.sel, swap, true));
                for (shown, pos, sel, pass_a, current) in passes {
                    let n = shown.len();
                    let lo = (pos - REACH - 1.0).floor().max(0.0) as usize;
                    let hi = ((pos + REACH + 1.0).ceil().max(0.0) as usize).min(n.saturating_sub(1));
                    let mut order: Vec<usize> = if n == 0 { Vec::new() } else { (lo..=hi).collect() };
                    order.sort_by(|a, b| {
                        let (da, db) = ((*a as f32 - pos).abs(), (*b as f32 - pos).abs());
                        db.total_cmp(&da)
                    });
                    for &i in &order {
                        let d = i as f32 - pos;
                        let slot = g.slot(d);
                        if slot.alpha <= 0.0 {
                            continue;
                        }
                        let item = shown[i];
                        let place = (i as f32 - sel as f32).abs();
                        // the open: each card rises into place, the outer ones a little later
                        let (rise, card_a) = if entrance {
                            let t = ((now - opened) - anim::STAGGER_MS * place.min(4.0) as f64) / 1000.0;
                            let k = if t <= 0.0 { 0.0 } else { spring_soft_at(t) as f32 };
                            let a = ease_out(
                                ((now - opened - anim::STAGGER_MS * place.min(4.0) as f64) / anim::OPEN_MS)
                                    .clamp(0.0, 1.0),
                            ) as f32;
                            (card_rise(k, close_p as f32, s, motion), a * close_p as f32)
                        } else {
                            (0.0, vis)
                        };
                        let mut r = slot.rect;
                        r.y += rise;
                        let centre = d.abs() < 0.5;
                        let hovered = current && self.hover == Some(i) && !centre;
                        let tile = self.tiles.get(item);
                        let tex = tile
                            .and_then(|t| t.target.as_ref())
                            .filter(|_| tile.is_some_and(|t| t.shown_at.is_some()));
                        let tex_a = tile
                            .and_then(|t| t.shown_at)
                            .map(|at| {
                                progress(now, at, if motion { anim::PREVIEW_FADE_MS } else { anim::FADE_MS }) as f32
                            })
                            .unwrap_or(0.0);
                        let glows = look.glows && centre;
                        let card = Card {
                            x: r.x,
                            y: r.y,
                            w: r.w,
                            h: r.h,
                            radius: 14.0 * s * (r.w / cw).max(0.5),
                            fill: pm(surface0, 1.0),
                            tex_a,
                            dim: (slot.depth * 0.2).min(0.6) * if hovered { 0.4 } else { 1.0 },
                            border_w: if centre { 2.0 * s } else { 1.0 * s },
                            border: if centre {
                                pm(accent, 0.95)
                            } else if hovered {
                                pm(surface2, 1.0)
                            } else {
                                pm(surface1, 0.9)
                            },
                            glow: if glows { pm(accent, 0.42) } else { [0.0; 4] },
                            glow_r: if glows { 26.0 * s } else { 0.0 },
                            shadow_a: 0.45,
                            shadow_r: 26.0 * s,
                            shadow_y: 10.0 * s,
                            opacity: card_a * slot.alpha * pass_a,
                        };
                        self.r.card(gl, &card, tex.map(|t| &t.tex));
                        if current && place <= REACH + 1.0 {
                            wanted.push((place, item));
                        }
                    }
                }
                wanted.sort_by(|a, b| a.0.total_cmp(&b.0));

                // over the strip: where the list comes from
                let header = if !m.query.is_empty() {
                    match m.shown.len() {
                        0 => String::new(),
                        1 => "Library · 1 match".to_string(),
                        k => format!("Library · {k} matches"),
                    }
                } else {
                    match self.mode.as_str() {
                        "sequential" => "Playlist".to_string(),
                        "shuffle" => "Playlist · shuffled".to_string(),
                        _ => "Library".to_string(),
                    }
                };
                let centre_top = g.mid_y() - ch * 0.5;
                if let Some(l) = Self::label(
                    &mut self.labels,
                    &mut self.fonts,
                    gl,
                    "header",
                    &header,
                    13.0 * s,
                    Weight::Medium,
                    g.w * 0.8,
                    3.5 * s,
                ) {
                    let x = (g.w - l.text_w) * 0.5 - l.pad;
                    self.r.label(
                        gl,
                        &l.tex,
                        x,
                        centre_top - 30.0 * s - l.h * 0.5,
                        pm(subtext, vis),
                        pm(shadow_c, 0.9 * vis),
                    );
                }

                // under the centre card: its title, then what it is (motion off: a swap cross-fades the old one out)
                if let Some(&now_i) = m.shown.get(m.sel) {
                    let mut titles = Vec::with_capacity(2);
                    let old = if motion {
                        None
                    } else {
                        self.swap_from
                            .as_ref()
                            .and_then(|(shown, _, sel)| shown.get(*sel).copied())
                    };
                    if let Some(i) = old.filter(|&i| i != now_i && swap < 1.0) {
                        titles.push((i, vis * (1.0 - swap), "title0", "meta0"));
                    }
                    let fade_in = if motion || old == Some(now_i) { 1.0 } else { swap };
                    titles.push((now_i, vis * fade_in, "title", "meta"));
                    for (i, title_a, title_slot, meta_slot) in titles {
                        let it = &m.items[i];
                        let mut y = g.title_top();
                        if let Some(l) = Self::label(
                            &mut self.labels,
                            &mut self.fonts,
                            gl,
                            title_slot,
                            &it.title,
                            22.0 * s,
                            Weight::SemiBold,
                            cw * 1.6,
                            3.5 * s,
                        ) {
                            self.r.label(
                                gl,
                                &l.tex,
                                (g.w - l.text_w) * 0.5 - l.pad,
                                y - l.pad,
                                pm(text_c, title_a),
                                pm(shadow_c, title_a),
                            );
                            y += l.h - 2.0 * l.pad + 4.0 * s;
                        }
                        let kind = if it.scene {
                            "Scene"
                        } else if is_picture(&it.path) {
                            "Picture"
                        } else {
                            "Video"
                        };
                        let meta = if m.current == Some(i) {
                            format!("{kind} · Playing now")
                        } else {
                            kind.to_string()
                        };
                        if let Some(l) = Self::label(
                            &mut self.labels,
                            &mut self.fonts,
                            gl,
                            meta_slot,
                            &meta,
                            13.0 * s,
                            Weight::Regular,
                            cw * 1.6,
                            3.0 * s,
                        ) {
                            self.r.label(
                                gl,
                                &l.tex,
                                (g.w - l.text_w) * 0.5 - l.pad,
                                y - l.pad,
                                pm(subtext, title_a),
                                pm(shadow_c, title_a * 0.9),
                            );
                        }
                    }
                } else {
                    let msg = if m.query.is_empty() {
                        "Your library is empty: add wallpapers in Liascape first.".to_string()
                    } else {
                        format!("Nothing in your library matches “{}”.", m.query.trim())
                    };
                    if let Some(l) = Self::label(
                        &mut self.labels,
                        &mut self.fonts,
                        gl,
                        "title",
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
                            g.mid_y() - l.h * 0.5,
                            pm(subtext, vis),
                            pm(shadow_c, vis),
                        );
                    }
                }

                // the search box: always where typing goes
                let b = g.search();
                let focus_glow = look.glows;
                let boxc = Card {
                    border_w: 1.5 * s,
                    border: pm(accent, if m.query.is_empty() { 0.45 } else { 0.85 }),
                    glow: if focus_glow { pm(accent, 0.22) } else { [0.0; 4] },
                    glow_r: if focus_glow { 12.0 * s } else { 0.0 },
                    shadow_a: 0.3,
                    shadow_r: 16.0 * s,
                    shadow_y: 4.0 * s,
                    opacity: vis,
                    ..Card::plain(b.x, b.y, b.w, b.h, b.h * 0.5, pm(surface0, fill_a))
                };
                self.r.card(gl, &boxc, None);
                let icon = (18.0 * s).round();
                if let Some(l) = Self::icon(&mut self.labels, gl, icon as u32) {
                    self.r.label(
                        gl,
                        &l.tex,
                        b.x + 16.0 * s,
                        b.y + (b.h - icon) * 0.5,
                        pm(muted, vis),
                        [0.0; 4],
                    );
                }
                let tx = b.x + 16.0 * s + icon + 10.0 * s;
                let room = b.x + b.w - 16.0 * s - tx;
                let (q, qc) = if m.query.is_empty() {
                    ("Search library…".to_string(), muted)
                } else {
                    (m.query.clone(), text_c)
                };
                let mut caret_x = tx;
                if let Some(l) = Self::label(
                    &mut self.labels,
                    &mut self.fonts,
                    gl,
                    "query",
                    &q,
                    15.0 * s,
                    Weight::Regular,
                    room,
                    0.0,
                ) {
                    self.r
                        .label(gl, &l.tex, tx - l.pad, b.y + (b.h - l.h) * 0.5, pm(qc, vis), [0.0; 4]);
                    if !m.query.is_empty() {
                        caret_x = tx + l.text_w + 1.0 * s;
                    }
                }
                let caret = Card::plain(
                    caret_x.round(),
                    b.y + b.h * 0.27,
                    (1.5 * s).max(1.0),
                    b.h * 0.46,
                    0.0,
                    pm(accent, vis),
                );
                self.r.card(gl, &caret, None);

                if let Some(e) = &self.error
                    && let Some(l) = Self::label(
                        &mut self.labels,
                        &mut self.fonts,
                        gl,
                        "error",
                        e,
                        13.0 * s,
                        Weight::Medium,
                        g.w * 0.8,
                        3.0 * s,
                    )
                {
                    self.r.label(
                        gl,
                        &l.tex,
                        (g.w - l.text_w) * 0.5 - l.pad,
                        b.y + b.h + 12.0 * s,
                        pm(hex(&t.danger), vis),
                        pm(shadow_c, vis),
                    );
                }
            } else if let Some(e) = &self.list_err {
                let msg = format!("The switcher can't list your wallpapers: {e}");
                if let Some(l) = Self::label(
                    &mut self.labels,
                    &mut self.fonts,
                    gl,
                    "error",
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
                        g.mid_y(),
                        pm(hex(&t.danger), vis),
                        pm(shadow_c, vis),
                    );
                }
            }

            // the previews, nearest first: one core opens a frame
            let want: Vec<(usize, Vec<String>)> = wanted
                .iter()
                .filter_map(|&(_, item)| self.model.as_ref().map(|m| (item, m.items[item].preview.order())))
                .collect();
            if self.shown_logged {
                let t = self.now();
                let resting = now - self.stepped_at >= anim::SCROLL_REST_MS && (self.pos.x - self.pos.target).abs() < 0.5;
                self.tiles.want(gl, &want, resting);
                want_ms = self.now() - t;
            }
            self.more_tiles = want.iter().any(|(i, f)| !f.is_empty() && self.tiles.get(*i).is_none());
        } else if showing {
            // the list failed to parse its look: plain dim
            self.r.backdrop(gl, None, 0.0, pm([0.0, 0.0, 0.0, 1.0], 0.6));
        }

        // the frame callback rides on the swap's commit
        let surface = self.layer.wl_surface().clone();
        surface.frame(&self.qh, FrameCallbackData(surface.clone()));
        surface.set_buffer_scale(self.scale.max(1));
        match win.swap(&self.gfx) {
            Ok(()) => self.frame_pending = true,
            Err(e) => eprintln!("liascape-switcher: {e}"),
        }
        // how long the loop worked for this frame (its drawing and the previews' since the last), and the wait since
        // the last: the fast-scroll bound reads them (Guard: scripts/test-switcher.sh § drive "a fast scroll")
        let r1 = |v: f64| (v * 10.0).round() / 10.0;
        self.trace(
            "frame",
            json!({ "work_ms": r1(self.now() - now + self.tiles_ms), "tiles_ms": r1(self.tiles_ms + want_ms), "gap_ms": gap.map(r1) }),
        );
        self.tiles_ms = 0.0;
        if showing && !self.shown_logged {
            self.shown_logged = true;
            let wall = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            let items = self.model.as_ref().map(|m| m.shown.len());
            self.trace(
                "shown",
                json!({ "wall_ms": wall, "capture": self.capture_name(), "items": items }),
            );
            self.dirty = true; // the previews start opening on the next frame
        }
    }

    fn capture_name(&self) -> &'static str {
        match self.capture {
            Capture::Unavailable => "unavailable",
            Capture::Waiting => "waiting",
            Capture::Copying { .. } => "copying",
            Capture::Done { .. } => "done",
            Capture::Failed => "failed",
        }
    }

    fn icon<'a>(
        labels: &'a mut HashMap<&'static str, LabelTex>,
        gl: &glow::Context,
        size: u32,
    ) -> Option<&'a LabelTex> {
        let key = (String::new(), size, Weight::Regular, 0, 0);
        if labels.get("icon").is_none_or(|l| l.key != key) {
            if let Some(old) = labels.remove("icon") {
                delete_texture(gl, old.tex);
            }
            let l = text::search_icon(size);
            let tex = texture(gl, l.w, l.h, glow::RG8, glow::RG, Some(&l.data));
            labels.insert(
                "icon",
                LabelTex {
                    key,
                    tex,
                    h: l.h as f32,
                    pad: 0.0,
                    text_w: l.w as f32,
                },
            );
        }
        labels.get("icon")
    }

    /// The copied desktop is in: upload it and blur it.
    pub fn captured(
        &mut self,
        pool: &mut RawPool,
        (format, w, h, stride): (wl_shm::Format, u32, u32, u32),
        y_invert: bool,
    ) {
        let gl = &self.gfx.gl;
        if let Some(win) = &self.win {
            let _ = win.make_current(&self.gfx);
        }
        let Some((bpp, gl_format, gl_type)) = upload_format(format) else {
            self.capture = Capture::Failed;
            return;
        };
        let bytes = pool.mmap();
        // tightly packed rows for the upload
        let row_len = w as usize * bpp;
        let mut px = Vec::with_capacity(row_len * h as usize);
        for row in 0..h as usize {
            let at = row * stride as usize;
            px.extend_from_slice(&bytes[at..at + row_len]);
        }
        let src = texture_of(gl, w, h, glow::RGBA8, gl_format, gl_type, Some(&px));
        let sigma = 30.0 * self.scale.max(1) as f32;
        let res = self.r.blur(gl, &src, false, sigma);
        delete_texture(gl, src);
        self.capture = match res {
            Ok(tex) => Capture::Done {
                tex,
                y_invert,
                at: self.now(),
            },
            Err(e) => {
                eprintln!("liascape-switcher: the desktop's blur: {e}");
                Capture::Failed
            }
        };
        self.dirty = true;
    }
}

/// How a desktop copy in shm format `f` uploads: bytes a pixel, GL format and type. The formats compositors offer for
/// an output's copy: 8-bit with and without padding (wlroots' headless and pixman outputs offer 24-bit BGR888) and
/// 10-bit (a 10-bit monitor). DRM's names count from the top bit of a little-endian word: XRGB8888 is B, G, R, X in
/// memory.
/// Guard: scripts/test-switcher.sh § drive (its copy of a headless Sway's output).
pub fn upload_format(f: wl_shm::Format) -> Option<(usize, u32, u32)> {
    use wl_shm::Format as F;
    Some(match f {
        F::Xrgb8888 | F::Argb8888 => (4, glow::BGRA, glow::UNSIGNED_BYTE),
        F::Xbgr8888 | F::Abgr8888 => (4, glow::RGBA, glow::UNSIGNED_BYTE),
        F::Bgr888 => (3, glow::RGB, glow::UNSIGNED_BYTE),
        F::Rgb888 => (3, glow::BGR, glow::UNSIGNED_BYTE),
        F::Xrgb2101010 | F::Argb2101010 => (4, glow::BGRA, glow::UNSIGNED_INT_2_10_10_10_REV),
        F::Xbgr2101010 | F::Abgr2101010 => (4, glow::RGBA, glow::UNSIGNED_INT_2_10_10_10_REV),
        _ => return None,
    })
}

fn is_picture(path: &str) -> bool {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif" | "avif" | "jxl" | "tif" | "tiff"
    )
}

/// Motion (the glide and rise) only once the desktop's preference is known to allow it: until it is read the entrance
/// fades, so a late "reduce" never follows a rise that already started.
pub fn motion_on(reduce: Option<bool>, look: Option<&Look>) -> bool {
    reduce == Some(false) && look.is_none_or(|l| l.motion)
}

/// The entrance keeps the motion it began with; before it began, the live value.
pub fn entrance_motion(latched: Option<bool>, live: bool) -> bool {
    latched.unwrap_or(live)
}

/// A card's downward offset in the entrance's frame: the opening rise (`k` the spring's progress, latched with the
/// entrance) plus the closing displacement (`close_p` falling 1 to 0), which follows the live `motion` so a switcher
/// whose motion went off after it opened only fades out.
pub fn card_rise(k: f32, close_p: f32, s: f32, motion: bool) -> f32 {
    let closing = if motion { (1.0 - close_p) * 18.0 * s } else { 0.0 };
    (1.0 - k) * 48.0 * s + closing
}

#[cfg(test)]
mod motion_tests {
    use super::*;

    #[test]
    fn the_close_only_fades_once_motion_went_off_after_the_open() {
        // opened with motion (entrance latched on), motion then turns off through a Look message
        let live = motion_on(Some(true), None);
        let entrance = entrance_motion(Some(true), live);
        assert!(entrance && !live, "the opening rise keeps its latch, the live value is off");
        assert_eq!(card_rise(1.0, 0.5, 2.0, live), 0.0, "no displacement while closing");
        assert_eq!(card_rise(1.0, 0.0, 2.0, live), 0.0);
        // the rise before it settles is still the entrance's
        assert_eq!(card_rise(0.5, 1.0, 2.0, live), 48.0);
        // with motion on, the close displaces by up to 18 px (scaled)
        assert_eq!(card_rise(1.0, 0.0, 2.0, true), 36.0);
    }

    #[test]
    fn a_preference_arriving_mid_fade_leaves_the_entrance_a_fade() {
        // opens before the answer: fade; the answer "animations on" lands after the first visible frame
        let latched = Some(motion_on(None, None));
        assert!(!entrance_motion(latched, motion_on(Some(false), None)));
        // later motion (the glide, the close) follows the live value
        assert!(motion_on(Some(false), None));
        // opened with the answer in: it keeps moving
        assert!(entrance_motion(Some(motion_on(Some(false), None)), motion_on(Some(true), None)));
    }

    #[test]
    fn motion_waits_for_the_desktop_and_follows_it() {
        assert!(!motion_on(None, None), "unresolved: fade");
        assert!(!motion_on(Some(true), None), "reduce: fade");
        assert!(motion_on(Some(false), None));
    }
}
