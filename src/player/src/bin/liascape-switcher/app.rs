//! The switcher itself: its state, what a key or a click does, and each frame's drawing. Wayland's callbacks
//! (`wl.rs`) only record and call in here; the loop (`main.rs`) runs [`App::after_dispatch`] after each dispatch.

use std::collections::HashMap;
use std::time::Instant;

use calloop::LoopHandle;
use calloop::channel::Sender;
use liascape_player::gfx::{Gfx, WindowTarget};
use sctk::compositor::{CompositorState, FrameCallbackData, Region};
use sctk::output::OutputState;
use sctk::reexports::client::protocol::{
    wl_keyboard::WlKeyboard, wl_output, wl_pointer::WlPointer, wl_seat::WlSeat, wl_shm,
};
use sctk::reexports::client::{Connection, QueueHandle};
use sctk::reexports::protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::WpCursorShapeDeviceV1;
use sctk::reexports::protocols::wp::text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3;
use sctk::reexports::protocols::wp::text_input::zv3::client::zwp_text_input_v3::ChangeCause;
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
use crate::ime::Ime;
use crate::layout::{Geo, Pointer, REACH, Rect, hit_drawn};
use crate::model::{Early, Model, Step, Tab, View};
use crate::render::{Card, Renderer, Texture, delete_texture, hex, pm, texture, texture_of};
use crate::stills::Stills;
use crate::text::{self, Fonts, Weight};
use crate::tiles::Tiles;
use crate::turn::{self, Uv};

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
        px: Result<crate::stills::Decoded, String>,
    },
    /// The playing wallpaper's picture, or why not (`wallpaper.rs`).
    Wallpaper(Result<crate::wallpaper::Picture, String>),
}

/// The playing wallpaper's picture for Settings → "Quick switcher background" → Wallpaper (`wallpaper.rs`).
pub enum Wall {
    Unasked,
    Asked,
    Done { tex: Texture, at: f64 },
    Failed,
}

/// The desktop behind, captured once (wlr-screencopy, or KWin's screenshot: `kwin_capture.rs`) and blurred.
#[allow(clippy::large_enum_variant)] // one, in the App
pub enum Capture {
    /// The compositor can't (no screencopy and no session bus to ask KWin on): the backdrop is the dim alone.
    Unavailable,
    /// Waiting for the surface to land on an output.
    Waiting,
    Copying {
        frame: ZwlrScreencopyFrameV1,
        buf: Option<(RawPool, sctk::reexports::client::protocol::wl_buffer::WlBuffer)>,
        /// The shm format, size and stride offered.
        offer: Option<(wl_shm::Format, u32, u32, u32)>,
        y_invert: bool,
        /// The output's transform and its current mode: whether the copy comes turned (`turn.rs`).
        output: (wl_output::Transform, Option<(i32, i32)>),
    },
    /// KWin has been asked for the screen (`kwin_capture.rs`): it has no wlr-screencopy.
    Asking,
    Done {
        /// The copy blurred, at `sigma` (buffer px).
        tex: Texture,
        sigma: f32,
        /// The copy as it came: blurred again at once when the blur's strength changes.
        raw: Texture,
        uv: Uv,
        at: f64,
    },
    Failed,
}

/// One rasterized line, cached until its text, size or weight changes.
struct LabelTex {
    key: LabelKey,
    tex: Texture,
    h: f32,
    pad: f32,
    text_w: f32,
}

/// Where a label is kept: a fixed place (the header, the picked title, the query) or a grid card's title, one per
/// item (the grid shows dozens at once).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Slot {
    Fixed(&'static str),
    Card(usize),
}

impl From<&'static str> for Slot {
    fn from(s: &'static str) -> Slot {
        Slot::Fixed(s)
    }
}

const ICON: Slot = Slot::Fixed("icon");

mod grid;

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
    /// The compositor is Hyprland (`turn.rs`: which way up its copies come).
    pub hyprland: bool,
    pub cursor_shape: Option<CursorShapeManager>,
    /// The input method, when the compositor offers one (`ime.rs`).
    pub ime: Option<Ime>,
    /// Where the search box's caret was drawn last (`x, y, w, h` in buffer px): the IME's candidate window follows it.
    pub caret: Option<[f32; 4]>,
    /// The keyboard and the pointer it reads, each with the seat it came from.
    pub keyboard: Option<(WlKeyboard, WlSeat)>,
    pub pointers: Vec<(WlPointer, Option<WpCursorShapeDeviceV1>, WlSeat)>,
    pub mods: Modifiers,
    /// Keys pressed before it opened, each with the modifiers held then.
    early: Early<(KeyEvent, Modifiers)>,

    pub gfx: Gfx,
    pub win: Option<WindowTarget>,
    pub r: Renderer,
    /// The surface's size in logical px (0 until configured).
    pub logical: (u32, u32),
    pub scale: i32,
    pub configured: bool,
    pub frame_pending: bool,
    pub dirty: bool,
    frames: anim::Frames,

    pub model: Option<Model>,
    pub look: Option<Look>,
    /// The desktop asks for less motion (`desktop_motion`; None until read): fades, as with "Smooth window animations"
    /// off.
    pub reduce_motion: Option<bool>,
    pub list_err: Option<String>,
    pub fonts: Option<Fonts>,
    labels: HashMap<Slot, LabelTex>,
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
    pub closing_at: Option<f64>,
    swap_at: Option<f64>,
    /// When the selection last moved (ms): previews wait for the strip to rest (`anim::SCROLL_REST_MS`).
    stepped_at: f64,
    /// What the strip showed before the swap (its cards, where it stood, the picked one): it fades out under the new.
    swap_from: Option<(Vec<usize>, f32, usize)>,
    /// When the strip and the grid last traded places (ms).
    view_at: Option<f64>,
    /// How far the grid had come in (0-1) when they last traded places: a change reversed mid-way goes on from there.
    view_from: f32,
    /// The grid's scroll, in rows (glides with motion on).
    grid_y: Spring,
    /// The tabs' underline: 0 under the playlist's tab, 1 under the Library's.
    tab_x: Spring,
    /// The grid's highlight (the picked card's accent ring and glow): its column and row, gliding to the picked card.
    ring_c: Spring,
    ring_r: Spring,
    /// Each card's own motion (picked, hovered), by item: gone once it rests.
    lifts: HashMap<usize, grid::Lift>,
    /// Where the last frame drew the current list's cards (the view drawn, index in `shown`, its rect as drawn), in draw
    /// order: what a click in that view hits. Emptied when the list or the view changes until the next frame.
    drawn: Vec<(View, usize, Rect)>,
    /// The time this frame steps its springs by (s).
    dt: f64,
    /// The grid's first frame since it opened has been traced (`grid_shown`).
    grid_traced: bool,
    /// The tabs as last drawn, for a click.
    tab_rects: [Option<Rect>; 2],
    last_frame: Option<f64>,
    /// The loop's work on the previews' frames since the last frame (ms): the trace's `frame` counts it with the frame's own.
    tiles_ms: f64,
    pub ptr: Pointer,
    wheel: f64,

    pub capture: Capture,
    pub enter_at: Option<f64>,
    /// The output the switcher opened on (none: the compositor didn't name it).
    pub opened_on: Option<data::Screen>,
    /// Told `opened_on` once, for the list (`data::fetch`).
    pub opened_tx: std::sync::mpsc::Sender<Option<data::Screen>>,
    pub wall: Wall,
    /// The background's mode before a live change, and when it changed: the old one fades out under the new.
    bg_from: Option<(String, f64)>,
    /// What the backdrop last drew, for the trace.
    bg_traced: String,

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
        hyprland: bool,
        cursor_shape: Option<CursorShapeManager>,
        text_input: Option<ZwpTextInputManagerV3>,
        gfx: Gfx,
        r: Renderer,
        tiles: Tiles,
        tx: Sender<Msg>,
        opened_tx: std::sync::mpsc::Sender<Option<data::Screen>>,
        t0: Instant,
    ) -> App {
        let capture = if (screencopy.is_some() && shm.is_some()) || crate::kwin_capture::possible() {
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
            hyprland,
            cursor_shape,
            ime: text_input.map(Ime::new),
            caret: None,
            keyboard: None,
            pointers: Vec::new(),
            mods: Modifiers::default(),
            early: Early::default(),
            gfx,
            win: None,
            r,
            logical: (0, 0),
            scale: 1,
            configured: false,
            frame_pending: false,
            dirty: true,
            frames: anim::Frames::default(),
            model: None,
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
            view_at: None,
            view_from: 0.0,
            grid_y: Spring::soft(0.0),
            tab_x: Spring::soft(0.0),
            ring_c: Spring::soft(0.0),
            ring_r: Spring::soft(0.0),
            lifts: HashMap::new(),
            drawn: Vec::new(),
            dt: 0.0,
            grid_traced: true,
            tab_rects: [None; 2],
            last_frame: None,
            tiles_ms: 0.0,
            ptr: Pointer::default(),
            wheel: 0.0,
            capture,
            enter_at: None,
            opened_on: None,
            opened_tx,
            wall: Wall::Unasked,
            bg_from: None,
            bg_traced: String::new(),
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
    pub fn trace(&self, ev: &str, mut fields: serde_json::Value) {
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
                self.look = Some(l.look.clone());
                let m = Model::new(l);
                self.pos.snap(m.sel as f64);
                self.error = m.left_out().map(str::to_string);
                self.model = Some(m);
                self.trace_selection();
            }
            Msg::Listing(Err(e)) => {
                eprintln!("liascape-switcher: {e}");
                self.list_err = Some(e);
            }
            Msg::ReduceMotion(r) => self.reduce_motion = Some(r),
            Msg::Still { item, size, px } => {
                // no GL to upload into: the picture is asked for again once a frame can draw
                if let Some(win) = &self.win
                    && win.make_current(&self.gfx).is_err()
                {
                    self.stills.forget(item);
                    return;
                }
                let now = self.now();
                if !self.stills.arrived(&self.gfx.gl, item, size, &px, now) {
                    return;
                }
                // the picture's size and where it came from: a grid card's is sharp at its own size (Guard:
                // scripts/test-switcher.sh § drive "the grid: … sharp")
                if let (Some(m), Ok(d)) = (&self.model, &px) {
                    let file = std::path::Path::new(&d.file)
                        .file_name()
                        .map(|f| f.to_string_lossy().into_owned());
                    self.trace(
                        "still",
                        json!({ "title": m.items.get(item).map(|i| i.title.clone()), "w": size.0, "h": size.1,
                                "file": file, "src_w": d.src.0, "src_h": d.src.1 }),
                    );
                }
            }
            Msg::Wallpaper(w) => {
                if let Some(win) = &self.win {
                    let _ = win.make_current(&self.gfx);
                }
                self.wall = match w {
                    Ok(p) => {
                        let tex = texture(&self.gfx.gl, p.w, p.h, glow::RGBA8, glow::RGBA, Some(&p.px));
                        Wall::Done { tex, at: self.now() }
                    }
                    Err(e) => {
                        eprintln!("liascape-switcher: the wallpaper's picture: {e}");
                        Wall::Failed
                    }
                };
            }
            Msg::Fonts(Ok(f)) => self.fonts = Some(f),
            Msg::Fonts(Err(e)) => eprintln!("liascape-switcher: no text: {e}"),
            Msg::Look(l) => {
                let fields = json!({
                    "accent": l.theme.accent, "motion": l.motion, "glows": l.glows, "translucent": l.translucent,
                    "background": l.background.mode, "blur_px": l.background.blur_px, "dim": l.background.dim,
                });
                self.trace("look", fields);
                if let Some(old) = self.look.as_ref().map(|o| o.background.mode.clone())
                    && old != l.background.mode
                {
                    self.bg_from = Some((old, self.now()));
                }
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
        let listed = self.model.is_some() || self.list_err.is_some();
        if self.configured && may_open(self.opened_at, self.closing_at, listed) {
            let ready = match &self.capture {
                Capture::Unavailable | Capture::Done { .. } | Capture::Failed => true,
                _ => self.enter_at.is_some_and(|t| now - t > CAPTURE_WAIT_MS) || now > 3.0 * CAPTURE_WAIT_MS,
            };
            if ready {
                if matches!(
                    self.capture,
                    Capture::Waiting | Capture::Copying { .. } | Capture::Asking
                ) {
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
                self.early_keys();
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
        self.ime_flush();
        None
    }

    /// The frame callback: draw again if anything still moves.
    pub fn frame_done(&mut self) {
        self.frame_pending = false;
        if self.dirty || self.frames.again(self.animating(self.now())) {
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
            || !self.grid_y.settled()
            || !self.tab_x.settled()
            || !self.ring_c.settled()
            || !self.ring_r.settled()
            || self.lifts.values().any(|l| l.moving(now))
            || self
                .view_at
                .is_some_and(|t| now - t < anim::VIEW_MS + 6.0 * anim::STAGGER_MS + 300.0)
            || self.swap_at.is_some_and(|t| now - t < anim::SWAP_MS.max(anim::FADE_MS))
            || self.more_tiles
            || self.stills.fading(now, fade)
            || self.tiles.fading(now, fade)
            || matches!(&self.capture, Capture::Done { at, .. } if now - at < fade)
            || matches!(&self.wall, Wall::Done { at, .. } if now - at < fade)
            || self
                .bg_from
                .as_ref()
                .is_some_and(|(_, at)| now - at < anim::SWAP_MS.max(anim::FADE_MS))
    }

    /// How far the grid has come in: 0 the strip alone, 1 the grid alone; between, the two trade places (eased in
    /// `VIEW_MS` with motion on, a linear `FADE_MS` cross-fade off).
    fn grid_amount(&self, now: f64) -> f32 {
        let Some(m) = &self.model else { return 0.0 };
        self.amount_in(m.view, now)
    }

    /// [`Self::grid_amount`] as it runs towards `view`.
    fn amount_in(&self, view: View, now: f64) -> f32 {
        let motion = self.motion();
        let p = self
            .view_at
            .map(|t| progress(now, t, if motion { anim::VIEW_MS } else { anim::FADE_MS }))
            .unwrap_or(1.0);
        let p = (if motion { ease_out(p) } else { p }) as f32;
        anim::view_amount(self.view_from, view == View::Grid, p)
    }

    // ------------------------------------------------------------------ input

    /// It just opened: do what was typed before that. One that closes it (Enter) leaves the rest undone, as when open.
    /// Guard: scripts/test-switcher.sh § drive "keys pressed before it opens"
    fn early_keys(&mut self) {
        for (ev, mods) in self.early.opened() {
            let held = std::mem::replace(&mut self.mods, mods);
            self.key(&ev, false);
            self.mods = held;
        }
    }

    pub fn key(&mut self, ev: &KeyEvent, repeat: bool) {
        if self.closing_at.is_some() || self.opened_at.is_none() {
            if !repeat && ev.keysym == Keysym::Escape {
                self.close();
            } else if !repeat && self.closing_at.is_none() {
                self.early.keep((ev.clone(), self.mods));
            }
            return;
        }
        let ctrl = self.mods.ctrl;
        // Shift+Tab arrives as ISO_Left_Tab, Ctrl+Shift+Tab too on most keymaps
        let back = self.mods.shift || ev.keysym == Keysym::ISO_Left_Tab;
        let cols = self.geo().grid().cols;
        let Some(m) = &mut self.model else {
            if ev.keysym == Keysym::Escape {
                self.close();
            }
            return;
        };
        let before = (m.shown.clone(), m.sel, m.query.clone());
        let place = (m.view, m.tab, m.pl);
        let grid = m.view == View::Grid;
        // Guard for every path below: scripts/test-switcher.sh § drive "the grid: …"
        match ev.keysym {
            // a held Esc never closes the switcher after it closed the grid
            Keysym::Escape if repeat => return,
            Keysym::Escape if grid => {
                m.close_grid();
            }
            Keysym::Escape => return self.close(),
            Keysym::Return | Keysym::KP_Enter if !repeat => return self.pick(),
            Keysym::Tab | Keysym::ISO_Left_Tab if ctrl => {
                m.next_playlist(if back { -1 } else { 1 });
            }
            Keysym::Tab | Keysym::ISO_Left_Tab if grid => {
                m.next_tab();
            }
            Keysym::Left | Keysym::KP_Left if grid => {
                m.grid_move(-1, 0, cols);
            }
            Keysym::Right | Keysym::KP_Right if grid => {
                m.grid_move(1, 0, cols);
            }
            // a held Up stops at the top row: only a press goes back to the strip
            Keysym::Up | Keysym::KP_Up if grid => {
                if m.grid_move(0, -1, cols) == Step::ToStrip && !repeat {
                    m.close_grid();
                }
            }
            Keysym::Down | Keysym::KP_Down if grid => {
                m.grid_move(0, 1, cols);
            }
            Keysym::Down | Keysym::KP_Down => {
                if !repeat {
                    m.open_grid();
                }
            }
            Keysym::Left | Keysym::KP_Left | Keysym::ISO_Left_Tab => {
                m.move_by(-1);
            }
            Keysym::Right | Keysym::KP_Right | Keysym::Tab => {
                m.move_by(1);
            }
            Keysym::Home if !m.searching() => {
                m.select(0);
            }
            Keysym::End if !m.searching() => {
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
        self.after_change(place, before);
    }

    /// An input method's batch: `delete_before` bytes of the query before its end, then `text`, typed in whatever view
    /// shows, as a key's text is. Whether the search changed.
    pub fn edit_search(&mut self, delete_before: usize, text: &str) -> bool {
        let Some(m) = &mut self.model else { return false };
        let before = (m.shown.clone(), m.sel, m.query.clone());
        let place = (m.view, m.tab, m.pl);
        let cut = delete_before > 0 && m.delete_before(delete_before);
        let typed = !text.is_empty() && m.type_text(text);
        if cut || typed {
            self.after_change(place, before);
        }
        cut || typed
    }

    /// After a key or a click: the strip and the grid trade places when the view changed, else the cards glide or
    /// swap ([`Self::after_model_change`]); a new view, tab or playlist is traced (`view`).
    fn after_change(&mut self, place: (View, Tab, usize), before: (Vec<usize>, usize, String)) {
        let Some((view, tab, pl, sel)) = self.model.as_ref().map(|m| (m.view, m.tab, m.pl, m.sel)) else {
            return;
        };
        let tab_at = if tab == Tab::Library { 1.0 } else { 0.0 };
        if self.model.as_ref().is_some_and(|m| m.unchanged(place, &before)) {
            // a key that did nothing leaves the drawn rects a click hits as they are: no frame follows to redraw them
            return;
        }
        self.drawn.clear();
        if view != place.0 {
            let now = self.now();
            // from where the grid stands now, as the old view was running: a reversed change never restarts at full
            self.view_from = self.amount_in(place.0, now);
            self.view_at = Some(now);
            self.swap_at = None;
            self.swap_from = None;
            self.ptr.cards_move();
            self.error = None;
            self.pos.snap(sel as f64);
            let g = self.geo().grid();
            self.grid_y.snap(g.follow(sel, 0.0) as f64);
            self.ring_c.snap((sel % g.cols) as f64);
            self.ring_r.snap((sel / g.cols) as f64);
            self.tab_x.snap(tab_at);
            self.grid_traced = view != View::Grid;
            self.stepped_at = now;
            self.trace_selection();
            self.dirty = true;
        } else {
            if self.motion() {
                self.tab_x.target = tab_at;
            } else {
                self.tab_x.snap(tab_at);
            }
            self.after_model_change(before);
        }
        if (view, tab, pl) != place {
            self.trace_view();
            self.dirty = true;
        }
    }

    /// Glide (or, with motion off, fade) to the new selection; a new set of cards fades in. In the grid the scroll
    /// follows the picked row the same way.
    fn after_model_change(&mut self, before: (Vec<usize>, usize, String)) {
        self.drawn.clear();
        let Some(m) = &self.model else { return };
        let now = self.now();
        let grid = m.view == View::Grid;
        let from = (
            before.0.clone(),
            if grid { self.grid_y.x as f32 } else { self.pos.x as f32 },
            before.1,
        );
        if m.query != before.2 {
            self.trace(
                "query",
                json!({ "q": m.query, "titles": m.shown.iter().map(|&i| &m.items[i].title).collect::<Vec<_>>() }),
            );
            // the search box's text, at least
            self.dirty = true;
            if let Some(i) = &mut self.ime {
                // a key did it; the IME's own batch (`ime_done`) says otherwise after this returns
                i.dirty = Some(ChangeCause::Other);
            }
        }
        let g = self.geo().grid();
        if m.shown != before.0 {
            self.pos.snap(m.sel as f64);
            self.grid_y.snap(g.follow(m.sel, 0.0) as f64);
            self.ring_c.snap((m.sel % g.cols) as f64);
            self.ring_r.snap((m.sel / g.cols) as f64);
            self.swap_at = Some(now);
            self.swap_from = Some(from);
            self.ptr.cards_move();
            self.error = None;
        } else if m.sel != before.1 {
            if grid {
                // the strip stands where it comes back to; the grid scrolls only when the picked row would leave it
                self.pos.snap(m.sel as f64);
                let to = g.follow(m.sel, self.grid_y.target as f32) as f64;
                let (c, r) = ((m.sel % g.cols) as f64, (m.sel / g.cols) as f64);
                if to != self.grid_y.target {
                    self.ptr.cards_move();
                }
                if self.motion() {
                    // the highlight glides to the card moved to (Guard: scripts/test-switcher.sh § drive "the grid:
                    // …the highlight glides")
                    self.grid_y.target = to;
                    self.ring_c.target = c;
                    self.ring_r.target = r;
                } else {
                    // motion off: the highlight is on the card moved to at once
                    self.ring_c.snap(c);
                    self.ring_r.snap(r);
                }
                if !self.motion() && to != self.grid_y.target {
                    // motion off: no glide; the grid cross-fades to where it now stands
                    self.grid_y.snap(to);
                    self.swap_at = Some(now);
                    self.swap_from = Some(from);
                }
            } else {
                self.ptr.cards_move();
                if self.motion() {
                    self.pos.target = m.sel as f64;
                } else {
                    // motion off: no glide; the strip cross-fades to where it now stands
                    self.pos.snap(m.sel as f64);
                    self.swap_at = Some(now);
                    self.swap_from = Some(from);
                }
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
                json!({
                    "index": m.sel, "title": m.picked().map(|i| i.title.clone()),
                    "mode": m.playlists[m.pl].mode, "view": view_name(m.view),
                    // where the grid scrolls to (rows; a fraction: the next row cut at the screen's edge)
                    "scroll": (self.grid_y.target * 100.0).round() / 100.0,
                }),
            );
        }
    }

    /// Where the switcher is now: the view, the grid's tab, the playlist, the grid's columns, what it lists and which
    /// of those the Library tab marks as the playlist's.
    fn trace_view(&self) {
        let Some(m) = &self.model else { return };
        let titles: Vec<&str> = m.shown.iter().map(|&i| m.items[i].title.as_str()).collect();
        let marked: Vec<usize> = (0..m.shown.len()).filter(|&k| m.in_playlist(m.shown[k])).collect();
        self.trace(
            "view",
            json!({
                "view": view_name(m.view),
                "tab": if m.tab == Tab::Library { "library" } else { "playlist" },
                "playlist": m.playlist_label(), "cols": self.geo().grid().cols, "titles": titles, "marked": marked,
            }),
        );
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
        let screen = self.opened_on.clone();
        self.trace("pick", json!({ "path": path, "playlist": playlist, "screen": screen }));
        self.picking = true;
        self.error = None;
        self.closing_at = Some(self.now());
        self.layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        if let Ok(empty) = Region::new(&self.compositor) {
            self.layer.wl_surface().set_input_region(Some(empty.wl_region()));
        }
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Msg::Picked(data::pick(&path, playlist.as_deref(), screen.as_ref())));
        });
        self.dirty = true;
    }

    pub fn geo(&self) -> Geo {
        let s = self.scale.max(1) as f32;
        Geo {
            w: self.logical.0 as f32 * s,
            h: self.logical.1 as f32 * s,
            s,
        }
    }

    /// The pointer moved to (`x`, `y`) logical px: hover the card under it.
    pub fn pointer_at(&mut self, x: f64, y: f64) {
        let card = self.card_at(x, y);
        if self.ptr.over((x, y), card) {
            self.trace_hover();
            self.dirty = true;
        }
    }

    /// The pointer left the switcher, or its mouse is gone: no card stays lifted.
    pub fn pointer_left(&mut self) {
        if self.ptr.left() {
            self.trace_hover();
            self.dirty = true;
        }
    }

    fn trace_hover(&self) {
        let title = self.model.as_ref().and_then(|m| {
            let item = *m.shown.get(self.ptr.card()?)?;
            Some(m.items[item].title.clone())
        });
        self.trace("hover", json!({ "title": title }));
    }

    fn card_at(&self, x: f64, y: f64) -> Option<usize> {
        let m = self.model.as_ref()?;
        let s = self.scale.max(1) as f64;
        let (px, py) = ((x * s) as f32, (y * s) as f32);
        // where a card is drawn (lifted, grown); its slot only before a frame drew this view
        hit_drawn(&self.drawn, m.view, px, py, || match m.view {
            View::Strip => self.geo().hit(self.pos.x as f32, m.shown.len(), px, py),
            View::Grid => self.geo().grid().hit(self.grid_y.x as f32, m.shown.len(), px, py),
        })
        .filter(|&i| i < m.shown.len())
    }

    /// A left click: the centre card (the grid's picked one) plays, another comes to the centre (is picked), the search
    /// box keeps it open, a grid tab switches to it; anywhere else the strip closes (the grid stays).
    pub fn click(&mut self, x: f64, y: f64) {
        if self.closing_at.is_some() || self.opened_at.is_none() {
            return;
        }
        let s = self.scale.max(1) as f64;
        let (px, py) = ((x * s) as f32, (y * s) as f32);
        let Some(view) = self.model.as_ref().map(|m| m.view) else {
            return self.close();
        };
        let g = self.geo();
        if search_hit(g, self.grid_amount(self.now()), self.motion(), px, py) {
            return;
        }
        if view == View::Grid
            && let Some(k) = self.tab_rects.iter().position(|r| r.is_some_and(|r| r.contains(px, py)))
        {
            let Some(m) = &mut self.model else { return };
            let before = (m.shown.clone(), m.sel, m.query.clone());
            let place = (m.view, m.tab, m.pl);
            if (k == 1) != (m.tab == Tab::Library) {
                m.next_tab();
            }
            return self.after_change(place, before);
        }
        let Some(i) = self.card_at(x, y) else {
            if view == View::Strip {
                self.close();
            }
            return;
        };
        let Some(m) = &mut self.model else { return };
        if i == m.sel {
            return self.pick();
        }
        let before = (m.shown.clone(), m.sel, m.query.clone());
        m.select(i);
        self.after_model_change(before);
    }

    /// The wheel (either axis): one card a notch in the strip, one row in the grid (a high-resolution wheel's fractions
    /// add up to it), or 40 px of a touchpad's scroll.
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
        let cols = self.geo().grid().cols as i64;
        let Some(m) = &mut self.model else { return };
        let before = (m.shown.clone(), m.sel, m.query.clone());
        m.move_by(d as i64 * if m.view == View::Grid { cols } else { 1 });
        self.after_model_change(before);
    }

    // ------------------------------------------------------------------ drawing

    /// A label for `slot`, rasterized again only when its text, size or width limit changes (each one counted in the
    /// frame trace's `labels_made`).
    #[allow(clippy::too_many_arguments)]
    fn label<'a>(
        labels: &'a mut HashMap<Slot, LabelTex>,
        fonts: &mut Option<Fonts>,
        gl: &glow::Context,
        slot: impl Into<Slot>,
        text: &str,
        px: f32,
        weight: Weight,
        max_w: f32,
        shadow: f32,
    ) -> Option<&'a LabelTex> {
        let fonts = fonts.as_mut()?;
        let slot = slot.into();
        let key = label_key(text, px, weight, max_w, shadow);
        if label_stale(labels.get(&slot).map(|l| &l.key), &key) {
            LABELS_MADE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if let Some(old) = labels.remove(&slot) {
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
        labels.get(&slot)
    }

    pub fn draw(&mut self) {
        let Some(win) = &self.win else { return };
        if !self.configured {
            return;
        }
        let now = self.now();
        self.drawn.clear();
        let (mut grid_ms, mut swap_ms) = (0.0, 0.0);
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
        self.dt = dt;
        for spring in [
            &mut self.pos,
            &mut self.grid_y,
            &mut self.tab_x,
            &mut self.ring_c,
            &mut self.ring_r,
        ] {
            if motion_on(self.reduce_motion, self.look.as_ref()) {
                spring.step(dt);
            } else {
                let t = spring.target;
                spring.snap(t);
            }
        }

        let motion = self.motion();
        let entrance = self.entrance_motion();
        let showing = self.opened_at.is_some();
        // how far the grid has come in (0: the strip alone, 1: the grid alone)
        let grid_in = self.grid_amount(now);
        let strip_in = 1.0 - grid_in;
        let mut grid_focus = None;
        if showing && let Some(look) = look_drawn(self.look.as_ref(), self.list_err.is_some()) {
            let t = &look.theme;
            let opened = self.opened_at.unwrap_or(now);
            let open_p = progress(now, opened, if entrance { anim::OPEN_MS } else { anim::FADE_MS });
            let close_p = self
                .closing_at
                .map(|c| 1.0 - progress(now, c, if motion { anim::CLOSE_MS } else { anim::FADE_MS }))
                .unwrap_or(1.0);
            let vis = (if entrance { ease_out(open_p) } else { open_p } * close_p) as f32;
            let s = g.s;

            // the background (Settings → "Quick switcher background"): after a live change the old one fades out under
            // the new
            self.want_wallpaper();
            self.reblur(&look);
            let gl = &self.gfx.gl;
            let bg = &look.background;
            let mut layers = Vec::with_capacity(2);
            if let Some((old, at)) = &self.bg_from {
                let k = progress(now, *at, if motion { anim::SWAP_MS } else { anim::FADE_MS }) as f32;
                if k < 1.0 {
                    layers.push((old.as_str(), 1.0));
                }
                layers.push((bg.mode.as_str(), k));
            } else {
                layers.push((bg.mode.as_str(), 1.0));
            }
            let mut drawn = (String::new(), "", 0.0);
            for (mode, opacity) in layers {
                let (tex, tex_a, dim_a, shows) = backdrop_layer(mode, &look, &self.capture, &self.wall, now, motion);
                self.r
                    .backdrop(gl, tex, tex_a * vis, pm(hex(&t.bg_crust), dim_a * vis), opacity);
                drawn = (mode.to_string(), shows, dim_a);
            }
            // what the backdrop shows once it changes: the test reads a live change by it (Guard:
            // scripts/test-switcher.sh § drive "the background")
            let sigma = match &self.capture {
                Capture::Done { sigma, .. } => Some(*sigma),
                _ => None,
            };
            let key = format!("{} {} {:.2} {sigma:?}", drawn.0, drawn.1, drawn.2);
            if key != self.bg_traced {
                let r2 = |v: f32| (v * 100.0).round() / 100.0;
                self.trace(
                    "backdrop",
                    json!({ "mode": drawn.0, "shows": drawn.1, "dim": r2(drawn.2), "sigma": sigma }),
                );
                self.bg_traced = key;
            }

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
            if let Some(m) = &self.model
                && strip_in > 0.0
            {
                // a swap draws the strip it replaces first, fading out, then the new one over it, fading in
                let mut passes = Vec::with_capacity(2);
                if let Some((shown, pos, sel)) = self.swap_from.as_ref().filter(|_| m.view == View::Strip) {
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
                        // the grid coming in: the strip sinks away under it (motion on), fading
                        r.y += rise + if motion { grid_in * 24.0 * s } else { 0.0 };
                        let centre = d.abs() < 0.5;
                        let hovered = current && self.ptr.card() == Some(i) && !centre;
                        // a hovered card lifts and glows as a Library card does
                        let (_, hl, hg) = if current {
                            self.lifts
                                .entry(item)
                                .or_insert_with(grid::Lift::new)
                                .step(false, hovered, now, self.dt, motion)
                        } else {
                            (0.0, 0.0, 0.0)
                        };
                        r.y -= anim::LIFT_PX * s * hl;
                        if current {
                            self.drawn.push((View::Strip, i, r));
                        }
                        let hover_edge = if look.glows {
                            pm(accent, 0.55)
                        } else {
                            pm(surface2, 1.0)
                        };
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
                            dim: (slot.depth * 0.2).min(0.6) * grid::mix(1.0, 0.4, hg),
                            border_w: if centre { 2.0 * s } else { 1.0 * s },
                            border: if centre {
                                pm(accent, 0.95)
                            } else {
                                grid::mix4(pm(surface1, 0.9), hover_edge, hg)
                            },
                            glow: if glows {
                                pm(accent, 0.42)
                            } else if look.glows {
                                pm(accent, 0.35 * hg)
                            } else {
                                [0.0; 4]
                            },
                            glow_r: if glows { 26.0 * s } else { 22.0 * s },
                            shadow_a: 0.45,
                            shadow_r: 26.0 * s,
                            shadow_y: 10.0 * s,
                            opacity: card_a * slot.alpha * pass_a * strip_in,
                            hollow: false,
                        };
                        self.r.card(gl, &card, tex.map(|t| &t.tex));
                        if current && place <= REACH + 1.0 {
                            wanted.push((place, item));
                        }
                    }
                }
                wanted.sort_by(|a, b| a.0.total_cmp(&b.0));

                // the strip's words fade with it as the grid comes in
                let svis = vis * strip_in;
                // over the strip: where the list comes from
                let header = m.header();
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
                        pm(subtext, svis),
                        pm(shadow_c, 0.9 * svis),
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
                        titles.push((i, svis * (1.0 - swap), "title0", "meta0"));
                    }
                    let fade_in = if motion || old == Some(now_i) { 1.0 } else { swap };
                    titles.push((now_i, svis * fade_in, "title", "meta"));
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
                    let msg = m.empty_words(false);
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
                            pm(subtext, svis),
                            pm(shadow_c, svis),
                        );
                    }
                }
            }

            // the grid, over the strip as it comes in
            if grid_in > 0.0 {
                let t = self.now();
                grid_focus = self.draw_grid(&look, now, vis, grid_in);
                grid_ms = self.now() - t;
            }
            let gl = &self.gfx.gl;
            if let Some(m) = &self.model {
                // the search box: always where typing goes, under the strip or atop the grid
                let (b, vis) = search_place(g, grid_in, motion, vis);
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
                // what an input method is composing: at the caret, underlined, not yet in the search
                let pre = self
                    .ime
                    .as_ref()
                    .and_then(|i| i.state.preedit.as_ref())
                    .map(|p| (p.text.clone(), p.cursor, p.marked()));
                let (q, qc) = if m.query.is_empty() {
                    (search_hint(m), muted)
                } else {
                    (m.query.clone(), text_c)
                };
                let mut caret_x = tx;
                // the placeholder gives way to what is being composed
                if (!m.query.is_empty() || pre.is_none())
                    && let Some(l) = Self::label(
                        &mut self.labels,
                        &mut self.fonts,
                        gl,
                        "query",
                        &q,
                        15.0 * s,
                        Weight::Regular,
                        room,
                        0.0,
                    )
                {
                    self.r
                        .label(gl, &l.tex, tx - l.pad, b.y + (b.h - l.h) * 0.5, pm(qc, vis), [0.0; 4]);
                    if !m.query.is_empty() {
                        caret_x = tx + l.text_w + 1.0 * s;
                    }
                }
                let mut show_caret = true;
                if let Some((text, cursor, marked)) = &pre {
                    let left = room - (caret_x - tx);
                    let drawn = if left > 8.0 * s
                        && let Some(l) = Self::label(
                            &mut self.labels,
                            &mut self.fonts,
                            gl,
                            "preedit",
                            text,
                            15.0 * s,
                            Weight::Regular,
                            left,
                            0.0,
                        ) {
                        self.r.label(
                            gl,
                            &l.tex,
                            caret_x - l.pad,
                            b.y + (b.h - l.h) * 0.5,
                            pm(text_c, vis),
                            [0.0; 4],
                        );
                        let line = Card::plain(
                            caret_x.round(),
                            (b.y + b.h * 0.72).round(),
                            l.text_w.ceil(),
                            (1.5 * s).round().max(1.0),
                            0.0,
                            pm(text_c, vis * 0.9),
                        );
                        self.r.card(gl, &line, None);
                        // the part the IME highlights, inverted: the box's colour on the words'
                        if let (Some(range), Some(fonts)) = (marked, self.fonts.as_mut()) {
                            let top = (b.y + (b.h - l.h) * 0.5).round();
                            for (from, to) in text::spans(fonts, text, 15.0 * s, Weight::Regular, left, range.clone()) {
                                let x = (caret_x + from).round();
                                let w = ((caret_x + to).round() - x).max(1.0);
                                self.r
                                    .card(gl, &Card::plain(x, top, w, l.h, 0.0, pm(text_c, vis)), None);
                                self.r
                                    .label_in(gl, &l.tex, caret_x - l.pad, top, pm(surface0, vis), [x, top, w, l.h]);
                            }
                        }
                        Some(l.text_w)
                    } else {
                        None
                    };
                    if let Some(w) = drawn {
                        // the IME's own caret inside what it composes (hidden when it says so)
                        let at = match cursor {
                            Some((c, _)) if *c > 0 && *c < text.len() => Self::label(
                                &mut self.labels,
                                &mut self.fonts,
                                gl,
                                "preedit-head",
                                &text[..*c],
                                15.0 * s,
                                Weight::Regular,
                                left,
                                0.0,
                            )
                            .map_or(w, |l| l.text_w),
                            Some((0, _)) => 0.0,
                            _ => w,
                        };
                        // a highlight is its own caret; the candidate window still goes to where it starts
                        show_caret = cursor.is_some() && marked.is_none();
                        caret_x += at;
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
                if show_caret {
                    self.r.card(gl, &caret, None);
                }
                self.caret = Some([caret.x, caret.y, caret.w, caret.h]);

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

            // the previews, nearest first: one core opens a frame; the grid plays its picked card alone, and once the
            // strip has gone its other cores close, one a frame
            let mut want: Vec<(usize, Vec<String>)> = wanted
                .iter()
                .filter_map(|&(_, item)| self.model.as_ref().map(|m| (item, m.items[item].preview.order())))
                .collect();
            if let Some(item) = grid_focus.filter(|i| !want.iter().any(|w| w.0 == *i))
                && let Some(m) = &self.model
            {
                want.insert(0, (item, m.items[item].preview.order()));
            }
            if self.shown_logged {
                let t = self.now();
                let resting = now - self.stepped_at >= anim::SCROLL_REST_MS
                    && (self.pos.x - self.pos.target).abs() < 0.5
                    && (self.grid_y.x - self.grid_y.target).abs() < 0.5;
                self.tiles.want(gl, &want, resting);
                if grid_in >= 1.0 && self.tiles.close_unwanted(gl) {
                    self.dirty = true;
                }
                want_ms = self.now() - t;
            }
            self.more_tiles =
                want.iter().any(|(i, f)| !f.is_empty() && self.tiles.get(*i).is_none()) || self.tiles.unstarted(&want);
        }

        // a card that rests unpicked and unhovered needs no state
        grid::retire(&mut self.lifts, now);
        let moving = self.animating(now);
        self.frames.drawn(moving);
        // at rest: the card now under a pointer the cards moved under is the hovered one
        if !moving && let Some((x, y)) = self.ptr.cards_rest() {
            self.pointer_at(x, y);
        }

        // the frame callback rides on the swap's commit
        let surface = self.layer.wl_surface().clone();
        surface.frame(&self.qh, FrameCallbackData(surface.clone()));
        surface.set_buffer_scale(self.scale.max(1));
        if let Some(win) = &self.win {
            let t = self.now();
            match win.swap(&self.gfx) {
                Ok(()) => self.frame_pending = true,
                Err(e) => eprintln!("liascape-switcher: {e}"),
            }
            swap_ms = self.now() - t;
        }
        // how long the loop worked for this frame (its drawing and the previews' since the last), and the wait since
        // the last: the fast-scroll bound reads them (Guard: scripts/test-switcher.sh § drive "a fast scroll")
        let r1 = |v: f64| (v * 10.0).round() / 10.0;
        let c = self.tiles.take_cost();
        self.trace(
            "frame",
            json!({
                "work_ms": r1(self.now() - now + self.tiles_ms), "tiles_ms": r1(self.tiles_ms + want_ms), "gap_ms": gap.map(r1),
                "open_ms": r1(self.tiles.open_ms), "opened": self.tiles.opened,
                "made_on_loop": self.tiles.made_on_loop, "waiting": self.tiles.waiting(),
                "cores": self.tiles.count(), "stills": self.stills.count(),
                "pump_ms": r1(c.pump_ms), "renders": c.renders, "render_ms": r1(c.render_ms),
                "first_ms": r1(c.first_ms), "frees": c.frees, "grid_ms": r1(grid_ms), "swap_ms": r1(swap_ms),
                "labels_made": LABELS_MADE.swap(0, std::sync::atomic::Ordering::Relaxed), "free_ms": r1(c.free_ms), "target_ms": r1(c.target_ms),
            }),
        );
        self.tiles_ms = 0.0;
        // the grid's first frame: how long Down took to show it (Guard: scripts/test-switcher.sh § drive "the grid opens")
        if showing && grid_in > 0.0 && !self.grid_traced {
            self.grid_traced = true;
            self.trace("grid_shown", json!({ "wall_ms": wall_ms() }));
        }
        if showing && !self.shown_logged {
            self.shown_logged = true;
            let items = self.model.as_ref().map(|m| m.shown.len());
            self.trace(
                "shown",
                json!({ "wall_ms": wall_ms(), "capture": self.capture_name(), "items": items }),
            );
            self.dirty = true; // the previews start opening on the next frame
        }
    }

    /// The blur's sigma in buffer px: Settings' strength (CSS px) at the output's scale.
    fn blur_sigma(&self) -> f32 {
        let px = self.look.as_ref().map(|l| l.background.blur_px).unwrap_or(30.0);
        px.clamp(1.0, 120.0) * self.scale.max(1) as f32
    }

    /// The desktop's copy blurred again when the blur's strength changed (live, while open). GL must be current.
    fn reblur(&mut self, look: &Look) {
        let sigma = self.blur_sigma();
        if look.background.mode != "blur" {
            return;
        }
        let gl = &self.gfx.gl;
        if let Capture::Done {
            tex, sigma: had, raw, ..
        } = &mut self.capture
            && *had != sigma
            && let Ok(new) = self.r.blur(gl, raw, false, sigma)
        {
            delete_texture(gl, std::mem::replace(tex, new));
            *had = sigma;
        }
    }

    /// The wallpaper's picture asked for once the background wants it and the output is known.
    fn want_wallpaper(&mut self) {
        let wants = self.look.as_ref().is_some_and(|l| l.background.mode == "wallpaper");
        if wants && matches!(self.wall, Wall::Unasked) && self.enter_at.is_some() {
            self.wall = Wall::Asked;
            crate::wallpaper::fetch(self.opened_on.as_ref().map(|s| s.connector.clone()), self.tx.clone());
        }
    }

    fn capture_name(&self) -> &'static str {
        match self.capture {
            Capture::Unavailable => "unavailable",
            Capture::Waiting => "waiting",
            Capture::Copying { .. } => "copying",
            Capture::Asking => "asking",
            Capture::Done { .. } => "done",
            Capture::Failed => "failed",
        }
    }

    fn icon<'a>(
        labels: &'a mut HashMap<Slot, LabelTex>,
        gl: &glow::Context,
        size: u32,
    ) -> Option<&'a LabelTex> {
        let key = (String::new(), size, Weight::Regular, 0, 0);
        if labels.get(&ICON).is_none_or(|l| l.key != key) {
            if let Some(old) = labels.remove(&ICON) {
                delete_texture(gl, old.tex);
            }
            let l = text::search_icon(size);
            let tex = texture(gl, l.w, l.h, glow::RG8, glow::RG, Some(&l.data));
            labels.insert(
                ICON,
                LabelTex {
                    key,
                    tex,
                    h: l.h as f32,
                    pad: 0.0,
                    text_w: l.w as f32,
                },
            );
        }
        labels.get(&ICON)
    }

    /// The copied desktop is in, from an output with this transform and mode: upload it and blur it.
    pub fn captured(
        &mut self,
        pool: &mut RawPool,
        (format, w, h, stride): (wl_shm::Format, u32, u32, u32),
        y_invert: bool,
        (transform, mode): (wl_output::Transform, Option<(i32, i32)>),
    ) {
        let hyprland = self.hyprland;
        let left = turn::left_in(transform, mode, (w, h), || hyprland && turn::hyprland_copies_upright());
        self.blur_desktop(pool.mmap(), (format, w, h, stride), Uv::of(left, y_invert));
    }

    /// The desktop's picture (`bytes`, rows `stride` apart, in shm `format`, upright when read by `uv`): upload it and
    /// blur it.
    pub fn blur_desktop(
        &mut self,
        bytes: &[u8],
        (format, w, h, stride): (wl_shm::Format, u32, u32, u32),
        uv: Uv,
    ) {
        let gl = &self.gfx.gl;
        if let Some(win) = &self.win {
            let _ = win.make_current(&self.gfx);
        }
        let Some((bpp, gl_format, gl_type)) = upload_format(format) else {
            self.capture = Capture::Failed;
            return;
        };
        // tightly packed rows for the upload
        let row_len = w as usize * bpp;
        let mut px = Vec::with_capacity(row_len * h as usize);
        for row in 0..h as usize {
            let at = row * stride as usize;
            px.extend_from_slice(&bytes[at..at + row_len]);
        }
        let raw = texture_of(gl, w, h, glow::RGBA8, gl_format, gl_type, Some(&px));
        let sigma = self.blur_sigma();
        let res = self.r.blur(gl, &raw, false, sigma);
        self.capture = match res {
            Ok(tex) => Capture::Done {
                tex,
                sigma,
                raw,
                uv,
                at: self.now(),
            },
            Err(e) => {
                eprintln!("liascape-switcher: the desktop's blur: {e}");
                delete_texture(gl, raw);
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
/// Labels rasterized since the last frame's trace (`labels_made`). Guard: scripts/test-switcher.sh § drive "no title
/// made again as the cards glide"
static LABELS_MADE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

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

/// The wall clock in ms, for the trace's open times (compared with the test's own clock).
/// One background `mode`'s layer: its picture (and how it is read upright), the picture's and the dim's amounts, and
/// what it shows (for the trace). Blur: the desktop's copy blurred under the theme's darkest colour. Dim: no picture
/// at all, the dim alone at Settings' amount, so the compositor shows the desktop itself through it, live. Wallpaper:
/// the wallpaper's picture fading in over the blur's dim, which it then replaces; the blur's dim alone while it
/// comes and when it can't. Without a desktop copy (`Capture`: none possible, refused, too late) blur is its dim alone.
/// Guard: scripts/test-switcher.sh § drive and § kwin "the background"
fn backdrop_layer<'a>(
    mode: &str,
    look: &Look,
    capture: &'a Capture,
    wall: &'a Wall,
    now: f64,
    motion: bool,
) -> (Option<(&'a Texture, Uv)>, f32, f32, &'static str) {
    let fade = if motion { anim::PREVIEW_FADE_MS } else { anim::FADE_MS };
    let dim_a = if look.translucent { 0.58 } else { 0.86 };
    match mode {
        "dim" => (None, 0.0, (look.background.dim / 100.0).clamp(0.0, 0.9), "desktop"),
        "wallpaper" => match wall {
            Wall::Done { tex, at } => {
                let k = progress(now, *at, fade) as f32;
                (Some((tex, Uv::UPRIGHT)), k, dim_a * (1.0 - k), "wallpaper")
            }
            _ => (None, 0.0, dim_a, "dim"),
        },
        _ => match capture {
            Capture::Done { tex, uv, at, .. } => {
                (Some((tex, *uv)), progress(now, *at, fade) as f32, dim_a, "blur")
            }
            _ => (None, 0.0, dim_a, "dim"),
        },
    }
}

fn wall_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn view_name(v: View) -> &'static str {
    match v {
        View::Strip => "strip",
        View::Grid => "grid",
    }
}

/// The search box's place and fade `grid_in` of the way to the grid: with motion on it glides from under the strip to
/// the grid's top (one box, one caret); off, it fades out at one place and in at the other.
fn search_place(g: Geo, grid_in: f32, motion: bool, vis: f32) -> (Rect, f32) {
    let (a, b) = (g.search(), g.grid_search());
    if motion {
        let mix = |x: f32, y: f32| (x + (y - x) * grid_in).round();
        (
            Rect {
                x: mix(a.x, b.x),
                y: mix(a.y, b.y),
                w: mix(a.w, b.w),
                h: mix(a.h, b.h),
            },
            vis,
        )
    } else if grid_in < 0.5 {
        (a, vis * (1.0 - 2.0 * grid_in))
    } else {
        (b, vis * (2.0 * grid_in - 1.0))
    }
}

/// Whether (`px`, `py`) is on the search box where it is drawn now (`search_place`, `grid_in` of the way to the grid),
/// not at either end's place: with motion off, only while it shows more than half. Guard:
/// tests::the_search_box_is_hit_where_it_is_drawn
fn search_hit(g: Geo, grid_in: f32, motion: bool, px: f32, py: f32) -> bool {
    let (r, shown) = search_place(g, grid_in, motion, 1.0);
    shown > 0.5 && r.contains(px, py)
}

/// What decides a title's picture: its text, size, weight, width limit and shadow (`LabelTex::key`).
type LabelKey = (String, u32, Weight, u32, u32);

fn label_key(text: &str, px: f32, weight: Weight, max_w: f32, shadow: f32) -> LabelKey {
    (text.to_string(), (px * 100.0) as u32, weight, max_w as u32, (shadow * 100.0) as u32)
}

/// Whether a label needs rasterizing: none yet, or one made for another text, size or limit. Guard:
/// tests::a_title_made_again_counts_against_the_frames_budget
fn label_stale(have: Option<&LabelKey>, want: &LabelKey) -> bool {
    have != Some(want)
}

#[derive(Debug, PartialEq, Eq)]
enum TitleStep {
    /// Already made: draw it.
    Have,
    /// Make it this frame (one of the frame's few).
    Make,
    /// Over the frame's budget: the next frame makes it.
    Wait,
    /// No fonts (not loaded, or failed): nothing to make, nothing to come back for.
    Skip,
}

/// What to do with a grid card's title this frame, `left` of the frame's new titles still allowed. Guard:
/// tests::a_title_made_again_counts_against_the_frames_budget
fn title_step(left: &mut usize, stale: bool, has_fonts: bool) -> TitleStep {
    if !stale {
        return TitleStep::Have;
    }
    if !has_fonts {
        return TitleStep::Skip;
    }
    if *left == 0 {
        return TitleStep::Wait;
    }
    *left -= 1;
    TitleStep::Make
}

/// The empty search box's words: what typing searches there.
fn search_hint(m: &Model) -> String {
    if m.view == View::Grid && m.tab == Tab::Playlist {
        format!("Search {}…", m.playlist_label())
    } else {
        "Search library…".to_string()
    }
}

fn is_picture(path: &str) -> bool {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "bmp" | "gif" | "avif" | "jxl" | "tif" | "tiff"
    )
}

/// The look a frame is drawn with. The listing brings it; one that failed brought none, and its reason has to be read all
/// the same, so it is drawn in the app's default one. Guard: tests::a_failed_listing_still_has_a_look_to_say_why_in
fn look_drawn(look: Option<&Look>, list_failed: bool) -> Option<Look> {
    look.cloned().or_else(|| list_failed.then(Look::default))
}

/// Whether it opens now: the list is in and it neither opened nor closes. A list that comes in after Esc or the shortcut
/// closed it opens nothing: the switcher would flash up on its way out.
/// Guard: tests::a_list_that_comes_in_as_it_closes_opens_nothing
fn may_open(opened_at: Option<f64>, closing_at: Option<f64>, listed: bool) -> bool {
    listed && opened_at.is_none() && closing_at.is_none()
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
    fn every_background_has_its_fallback_without_a_desktop_copy() {
        // no screencopy and no KWin screenshot; a player that can't capture leaves the wallpaper unshown
        let mut look = crate::data::parse(include_str!("testdata/listing.json")).unwrap().look;
        look.translucent = false;
        let layer = |look: &Look, mode: &str, wall: &Wall| {
            let (tex, tex_a, dim, shows) = backdrop_layer(mode, look, &Capture::Unavailable, wall, 1000.0, true);
            (tex.is_some(), tex_a, dim, shows)
        };
        assert_eq!(
            layer(&look, "blur", &Wall::Unasked),
            (false, 0.0, 0.86, "dim"),
            "blur: the dim alone"
        );
        look.background.dim = 40.0;
        assert_eq!(
            layer(&look, "dim", &Wall::Unasked),
            (false, 0.0, 0.4, "desktop"),
            "dim needs no copy at all"
        );
        look.background.dim = 100.0;
        assert_eq!(layer(&look, "dim", &Wall::Unasked).2, 0.9, "never a full black");
        assert_eq!(
            layer(&look, "wallpaper", &Wall::Failed),
            (false, 0.0, 0.86, "dim"),
            "no picture: the blur's dim"
        );
        assert_eq!(layer(&look, "wallpaper", &Wall::Asked).3, "dim", "…and while it comes");
        look.translucent = true;
        assert_eq!(
            layer(&look, "nonsense", &Wall::Unasked).2,
            0.58,
            "an unknown mode is blur, translucency's dim"
        );
    }

    #[test]
    fn a_failed_listing_still_has_a_look_to_say_why_in() {
        let drawn = look_drawn(None, true).expect("a frame with nothing on it: the reason is never seen");
        // every colour one the renderer reads (a bad one draws magenta)
        let t = &drawn.theme;
        for c in [
            &t.bg_crust, &t.surface0, &t.surface1, &t.surface2, &t.text_color, &t.subtext, &t.muted, &t.accent, &t.danger,
        ] {
            assert_ne!(hex(c), hex("bad"), "{c}");
        }
        assert!(look_drawn(None, false).is_none(), "nothing to draw before the list is in");
        // the listing's own look wins (settings.json changed while it says why)
        let mine = crate::data::parse(include_str!("testdata/listing.json")).unwrap().look;
        assert_eq!(look_drawn(Some(&mine), true).unwrap().theme.accent, mine.theme.accent);
    }

    #[test]
    fn a_list_that_comes_in_as_it_closes_opens_nothing() {
        assert!(may_open(None, None, true), "the list is in");
        assert!(!may_open(None, None, false), "not yet");
        assert!(!may_open(Some(80.0), None, true), "once");
        // Esc at 60 ms, the list at 100 ms, the last of the close at 60 ms + CLOSE_MS
        assert!(!may_open(None, Some(60.0), true), "closed before it opened: it flashes up");
    }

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
    fn the_search_box_is_hit_where_it_is_drawn() {
        let g = Geo { w: 1920.0, h: 1080.0, s: 1.0 };
        let mid = |r: Rect| (r.x + r.w * 0.5, r.y + r.h * 0.5);
        // motion on, a third of the way: the box glides between its two places and is hit where it is
        let (r, _) = search_place(g, 0.3, true, 1.0);
        let (x, y) = mid(r);
        assert!(search_hit(g, 0.3, true, x, y));
        let (gx, gy) = mid(g.grid_search());
        assert!(!search_hit(g, 0.3, true, gx, gy), "not at the grid's place yet");
        let (sx, sy) = mid(g.search());
        assert!(!search_hit(g, 0.3, true, sx, sy), "nor at the strip's");
        // at rest
        assert!(search_hit(g, 1.0, true, gx, gy) && search_hit(g, 0.0, true, sx, sy));
        // motion off: it fades out at one place and in at the other, hit only while it shows more than half
        assert!(search_hit(g, 0.1, false, sx, sy), "fading out, 80 % shown");
        assert!(!search_hit(g, 0.3, false, sx, sy), "fading out, 40 % shown");
        assert!(!search_hit(g, 0.7, false, gx, gy), "fading in, 40 % shown");
        assert!(search_hit(g, 0.9, false, gx, gy));
    }

    #[test]
    fn a_title_made_again_counts_against_the_frames_budget() {
        let k = |w: f32| label_key("Title", 13.0, Weight::Medium, w, 3.0);
        assert!(label_stale(None, &k(200.0)), "none made yet");
        assert!(!label_stale(Some(&k(200.0)), &k(200.0)));
        assert!(label_stale(Some(&k(200.0)), &k(240.0)), "a new width limit makes it again");
        assert!(label_stale(Some(&label_key("Other", 13.0, Weight::Medium, 200.0, 3.0)), &k(200.0)));
        let mut left = 1;
        assert_eq!(title_step(&mut left, false, true), TitleStep::Have);
        assert_eq!(title_step(&mut left, true, true), TitleStep::Make);
        assert_eq!(left, 0);
        assert_eq!(title_step(&mut left, true, true), TitleStep::Wait, "over the budget: next frame");
        assert_eq!(title_step(&mut left, false, true), TitleStep::Have, "a made one is free");
        // no fonts: nothing will ever be made, so no frame is asked for
        assert_eq!(title_step(&mut left, true, false), TitleStep::Skip);
        let mut left = 6;
        assert_eq!(title_step(&mut left, true, false), TitleStep::Skip);
        assert_eq!(left, 6, "a skipped title takes none of the budget");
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
