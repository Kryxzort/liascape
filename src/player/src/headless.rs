//! Outputs (spec §4.2 "Output", §9 "headless deterministic mode"): the [`OutputBackend`]
//! abstraction the runtime renders through, and its first implementation — [`Headless`],
//! virtual outputs rendered offscreen. The Wayland backend (`crate::wl`:
//! one layer-shell surface per `wl_output`, its own fd in the loop, presents paced by
//! frame callbacks) implements the same trait and feeds the same hotplug path.
//!
//! Headless outputs are named `VIRTUAL-1`, `VIRTUAL-2`, … in `--outputs` order; the
//! `headless.add_output` / `headless.remove_output` verbs hotplug more at any time.
//! Presenting is a no-op: an output's picture is its offscreen texture, which `capture`
//! writes to PNG.

use std::time::Instant;

use glow::HasContext;

use crate::gfx::{Fbo, Gfx, Tex};
use crate::graph::ApiError;
use crate::screen_latency::ScreenLatency;
use crate::signal::covered::{Cover, CoverMap, CoverState};

/// One output as the backend sees it.
#[derive(Debug, Clone, PartialEq)]
pub struct OutputInfo {
    /// Connector name (`DP-1`, `VIRTUAL-1`); the graph node is `out:<name>`.
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// Refresh rounded to whole Hz (the graph's `refresh_hz`).
    pub hz: u32,
    /// Exact refresh in mHz (`wl_output` mode; headless: `hz × 1000`) — frame pacing.
    pub refresh_mhz: u32,
    /// Who made the monitor and what the compositor calls it (`wl_output` geometry and
    /// description; `""` when unreported): with the connector, its identity — remembered
    /// output props come back only on the same make + model.
    pub make: String,
    pub model: String,
    pub description: String,
    /// Its place on the desktop, logical pixels (the compositor's layout).
    pub x: i32,
    pub y: i32,
    /// Its size there, in the same logical pixels: `width`×`height` over the compositor's scale.
    pub logical_width: u32,
    pub logical_height: u32,
}

impl OutputInfo {
    /// A monitor with no identity at the origin (headless).
    pub fn plain(name: String, width: u32, height: u32, hz: u32) -> OutputInfo {
        OutputInfo {
            name,
            width,
            height,
            hz,
            refresh_mhz: hz.saturating_mul(1000),
            make: String::new(),
            model: String::new(),
            description: String::new(),
            x: 0,
            y: 0,
            logical_width: width,
            logical_height: height,
        }
    }
}

/// Hotplug, as the runtime consumes it ([`OutputBackend::take_changes`]).
#[derive(Debug, Clone, PartialEq)]
pub enum OutputChange {
    Added(OutputInfo),
    Removed(String),
    /// Same output, new size/refresh (a mode change, a configure with another size).
    Changed(OutputInfo),
}

/// Frame pacing state of one output on a paced backend ([`OutputBackend::frame_state`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameState {
    /// It can take a frame now: configured, a render target exists, no frame callback
    /// outstanding.
    pub ready: bool,
    /// A frame callback is outstanding (the last present hasn't been shown yet).
    pub pending: bool,
    /// Frame callbacks received so far.
    pub callbacks: u64,
    /// When the latest one was dispatched (a vblank, give or take the loop's delay): the
    /// scenes shown there tick on its grid (`crate::vsync`).
    pub last_callback: Option<Instant>,
    /// Presents that failed (`eglSwapBuffers`) since the output appeared.
    pub failures: u64,
    /// After a failed present the output backs off (100 ms, then 1 s while it keeps
    /// failing): how long until it may try again; `None` = not backing off.
    pub retry_in_ms: Option<f64>,
}

/// The pointer over an output's surface ([`OutputBackend::take_pointer`]): surface
/// pixels, buttons as a bitmask (bit 0 left, 1 right, 2 middle, 3 side, 4 extra).
#[derive(Debug, Clone, PartialEq)]
pub struct PointerSample {
    pub output: String,
    pub x: f64,
    pub y: f64,
    pub buttons: u32,
    /// The pointer entered the output here (Wayland `enter`): it arrived, it didn't move here —
    /// a scene draws no stroke from where it left (`ToWorker::Pointer.jump`).
    pub entered: bool,
}

/// What the runtime needs from a set of outputs. One implementation per platform:
/// [`Headless`] and the Wayland backend (`crate::wl::Wayland`).
pub trait OutputBackend {
    /// `"headless"` / `"wayland"` (for `hello`/`state`).
    fn kind(&self) -> &'static str;
    /// Every output currently present.
    fn outputs(&self) -> Vec<OutputInfo>;
    /// Outputs added/removed since the last call, in order.
    fn take_changes(&mut self) -> Vec<OutputChange>;
    /// The framebuffer the compositor draws output `name` into.
    fn target(&self, name: &str) -> Option<&Fbo>;
    /// Output `name`'s current picture (what `capture` writes).
    fn picture(&self, name: &str) -> Option<&Tex>;
    /// Show what was just drawn into [`target`](Self::target) (headless: nothing to do).
    fn present(&mut self, gfx: &Gfx, name: &str) -> Result<(), String>;
    /// Presents are paced by the compositor (Wayland frame callbacks): the runtime then
    /// draws an output only when [`frame_state`](Self::frame_state) says it can take a
    /// frame and its picture changed (`crate::redraw`). `false` (headless) = compose every
    /// output on every tick.
    fn paced(&self) -> bool {
        false
    }
    /// Pacing state of output `name` (`None` on an unpaced backend).
    fn frame_state(&self, _name: &str) -> Option<FrameState> {
        None
    }
    /// How long after a present output `name`'s picture reaches the screen, or why that isn't known.
    fn screen_latency(&self, _name: &str) -> Result<&ScreenLatency, String> {
        Err("this output is drawn offscreen, never on a screen".into())
    }
    /// Do the GPU-side work hotplug and configures left pending (create/resize window
    /// targets, free removed outputs with the context current). Called before every
    /// [`take_changes`](Self::take_changes).
    fn process(&mut self, _gfx: &Gfx) {}
    /// Outputs that need a fresh frame whatever their content (configured, resized,
    /// re-created surface), since the last call.
    fn take_redraws(&mut self) -> Vec<String> {
        Vec::new()
    }
    /// Move output `name` to compositor layer `layer` (`background|bottom|top|overlay`),
    /// live (`out:<c>.layer`). Headless: nothing to move.
    fn set_layer(&mut self, _name: &str, _layer: &str) -> Result<(), String> {
        Ok(())
    }
    /// Show output `name`'s picture or not (`out:<c>.enabled`): Wayland destroys its layer
    /// surface (the compositor's own background shows there) and makes a new one on `true`;
    /// headless stops composing it and leaves its picture transparent.
    fn set_shown(&mut self, _gfx: &Gfx, _name: &str, _shown: bool) {}
    /// Pointer samples since the last call (`out:<c>.pointer`).
    fn take_pointer(&mut self) -> Vec<PointerSample> {
        Vec::new()
    }
    /// Output `name`'s place on the desktop, `[x, y, w, h]` in logical pixels (Wayland: its
    /// xdg-output position and size — the space Hyprland's `cursorpos` is in): the desktop
    /// pointer (`signal::cursor`) maps through it. `None` = unknown.
    fn desktop_rect(&self, _name: &str) -> Option<[f64; 4]> {
        None
    }
    /// The backend's own cover source (`crate::signal`) — wlr-foreign-toplevel
    /// on Wayland, `headless.cover` headless: its name, or why there is none.
    fn cover_source(&self) -> Result<&'static str, String> {
        Err("this output backend has no window-state source".into())
    }
    /// The backend's cover map, when it changed since the last call (`None` = no change).
    fn take_cover(&mut self) -> Option<CoverMap> {
        None
    }
    /// The headless backend, for the `headless.*` verbs.
    fn as_headless_mut(&mut self) -> Option<&mut Headless> {
        None
    }
    /// The Wayland backend, for its event-queue dispatch.
    fn as_wayland_mut(&mut self) -> Option<&mut crate::wl::Wayland> {
        None
    }
}

struct VOut {
    info: OutputInfo,
    tex: Tex,
    fbo: Fbo,
    /// Its desktop position (logical px): right of the outputs before it unless
    /// `headless.add_output` placed it.
    pos: (f64, f64),
    /// Out of use (`OutputBackend::set_shown`): never composed, its picture transparent.
    hidden: bool,
}

/// Virtual outputs, each an offscreen RGBA8 texture + FBO.
pub struct Headless {
    outs: Vec<VOut>,
    changes: Vec<OutputChange>,
    /// `--redraw-policy content`: pace like Wayland — present only when the redraw
    /// policy (`crate::redraw`) says the picture changed; every output can always take a
    /// frame (there are no frame callbacks). Default: compose every output every tick.
    content_paced: bool,
    /// `headless.pointer` samples not taken yet (a virtual pointer for scenes).
    pointer: Vec<PointerSample>,
    /// The fake cover source (`headless.cover`), and whether it changed.
    cover: CoverMap,
    cover_dirty: bool,
}

fn bad(msg: String) -> ApiError {
    ApiError {
        code: "out_of_range",
        message: msg,
        hint: "outputs are `<W>x<H>@<Hz>` with W,H in 1–16384 and Hz in 1–1000; names are \
               non-empty, without `.`, `:`, `*` or spaces; `liascape-player ctl state` lists them"
            .into(),
    }
}

/// Parse `--outputs` (`1920x1080@60,640x360@144:Acme:X1`: size, refresh and the monitor's make and model, none
/// unless given) into `VIRTUAL-1`, `VIRTUAL-2`, ….
pub fn parse_outputs(s: &str) -> Result<Vec<OutputInfo>, String> {
    let mut out = Vec::new();
    for part in s.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let err = || format!("bad output {part:?}: expected <W>x<H>@<Hz>[:<make>:<model>], e.g. 1920x1080@60");
        let (mode, monitor) = part.split_once(':').unwrap_or((part, ":"));
        let (make, model) = monitor.split_once(':').ok_or_else(err)?;
        let (size, hz) = mode.split_once('@').ok_or_else(err)?;
        let (w, h) = size.split_once('x').ok_or_else(err)?;
        let (w, h, hz): (u32, u32, u32) = (
            w.parse().map_err(|_| err())?,
            h.parse().map_err(|_| err())?,
            hz.parse().map_err(|_| err())?,
        );
        check_dims(w, h, hz).map_err(|e| e.message)?;
        let mut info = OutputInfo::plain(format!("VIRTUAL-{}", out.len() + 1), w, h, hz);
        (info.make, info.model) = (make.into(), model.into());
        out.push(info);
    }
    if out.is_empty() {
        return Err("--outputs needs at least one <W>x<H>@<Hz>".into());
    }
    Ok(out)
}

fn check_dims(w: u32, h: u32, hz: u32) -> Result<(), ApiError> {
    if !(1..=16384).contains(&w) || !(1..=16384).contains(&h) || !(1..=1000).contains(&hz) {
        return Err(bad(format!("output {w}x{h}@{hz} is out of range")));
    }
    Ok(())
}

impl Headless {
    /// `specs` ([`parse_outputs`]), each queued as an [`OutputChange::Added`].
    pub fn new(gfx: &Gfx, specs: &[OutputInfo]) -> Headless {
        let mut h = Headless {
            outs: Vec::new(),
            changes: Vec::new(),
            content_paced: false,
            pointer: Vec::new(),
            cover: CoverMap::new(),
            cover_dirty: false,
        };
        for info in specs {
            h.add(gfx, info.clone()).expect("validated by parse_outputs");
        }
        h
    }

    /// Use the content redraw policy instead of composing every tick (`--redraw-policy
    /// content`; a test/diagnostic knob for the policy without a compositor).
    pub fn set_content_paced(&mut self, on: bool) {
        self.content_paced = on;
    }

    /// Hotplug a virtual output (`headless.add_output`), right of the outputs before it
    /// (`info.x`/`y` are ignored: [`Headless::set_position`] places it).
    pub fn add(&mut self, gfx: &Gfx, mut info: OutputInfo) -> Result<(), ApiError> {
        let n = &info.name;
        if n.is_empty() || n.contains(['.', ':', '*', ' ', '\t', '\n']) {
            return Err(bad(format!(
                "output name {n:?} is not a valid connector name"
            )));
        }
        check_dims(info.width, info.height, info.hz)?;
        if self.outs.iter().any(|o| &o.info.name == n) {
            return Err(ApiError {
                code: "unsupported",
                message: format!("output {n:?} already exists"),
                hint: "`liascape-player ctl state` lists the outputs; remove it first with \
                       headless.remove_output"
                    .into(),
            });
        }
        let tex = gfx.tex(info.width, info.height);
        let fbo = gfx.fbo(&tex);
        let x = self
            .outs
            .iter()
            .map(|o| o.pos.0 + o.info.logical_width as f64)
            .fold(0.0, f64::max);
        (info.x, info.y) = (x.round() as i32, 0);
        self.changes.push(OutputChange::Added(info.clone()));
        self.outs.push(VOut {
            info,
            tex,
            fbo,
            pos: (x, 0.0),
            hidden: false,
        });
        Ok(())
    }

    /// Place output `name` on the desktop at `(x, y)` (logical px; `headless.add_output`).
    pub fn set_position(&mut self, name: &str, x: f64, y: f64) -> Result<(), ApiError> {
        if !x.is_finite() || !y.is_finite() {
            return Err(bad(format!("position ({x}, {y}) is not a position")));
        }
        let o = self
            .outs
            .iter_mut()
            .find(|o| o.info.name == name)
            .ok_or_else(|| bad(format!("no headless output {name:?}")))?;
        o.pos = (x, y);
        (o.info.x, o.info.y) = (x.round() as i32, y.round() as i32);
        self.changes.push(OutputChange::Changed(o.info.clone()));
        Ok(())
    }

    /// A virtual pointer over output `name` (`headless.pointer`): surface pixels from
    /// the top-left, buttons as in `out:<c>.pointer`.
    pub fn pointer(
        &mut self,
        name: &str,
        (x, y): (f64, f64),
        buttons: u32,
        entered: bool,
    ) -> Result<(), ApiError> {
        if !self.outs.iter().any(|o| o.info.name == name) {
            return Err(ApiError {
                code: "no_such_node",
                message: format!("no headless output {name:?}"),
                hint: "`liascape-player ctl state` lists the outputs (`out:<name>`)".into(),
            });
        }
        if !x.is_finite() || !y.is_finite() {
            return Err(bad(format!("pointer ({x}, {y}) is not a position")));
        }
        self.pointer.push(PointerSample {
            output: name.to_string(),
            x,
            y,
            buttons,
            entered,
        });
        Ok(())
    }

    /// Cover output `name` (`"*"` = every output) — `headless.cover`, the tests' fake cover
    /// source: `state` `none|maximized|fullscreen`, the covering window's `app_id`/`pid`.
    pub fn set_cover(
        &mut self,
        name: &str,
        state: &str,
        app_id: Option<String>,
        pid: Option<u32>,
    ) -> Result<(), ApiError> {
        let state = CoverState::parse(state).ok_or_else(|| ApiError {
            code: "bad_request",
            message: format!("cover state {state:?} is not none|maximized|fullscreen"),
            hint: "`liascape-player ctl headless.cover '{\"output\":\"*\",\"state\":\"fullscreen\"}'`".into(),
        })?;
        let names: Vec<String> = if name == "*" {
            self.outs.iter().map(|o| o.info.name.clone()).collect()
        } else if self.outs.iter().any(|o| o.info.name == name) {
            vec![name.to_string()]
        } else {
            return Err(ApiError {
                code: "no_such_node",
                message: format!("no headless output {name:?}"),
                hint: "`liascape-player ctl state` lists the outputs (`out:<name>`)".into(),
            });
        };
        let cover = match state {
            CoverState::None => Cover::default(),
            s => Cover::by(s, app_id, pid),
        };
        for n in names {
            self.cover.insert(n, cover.clone());
        }
        self.cover_dirty = true;
        Ok(())
    }

    /// Unplug a virtual output (`headless.remove_output`).
    pub fn remove(&mut self, gfx: &Gfx, name: &str) -> Result<(), ApiError> {
        let Some(i) = self.outs.iter().position(|o| o.info.name == name) else {
            return Err(ApiError {
                code: "no_such_node",
                message: format!("no headless output {name:?}"),
                hint: "`liascape-player ctl state` lists the outputs (`out:<name>`)".into(),
            });
        };
        let o = self.outs.remove(i);
        unsafe {
            gfx.gl.delete_framebuffer(o.fbo.id);
            gfx.gl.delete_texture(o.tex.id);
        }
        self.changes.push(OutputChange::Removed(name.to_string()));
        if self.cover.remove(name).is_some() {
            self.cover_dirty = true;
        }
        Ok(())
    }
}

impl OutputBackend for Headless {
    fn kind(&self) -> &'static str {
        "headless"
    }

    fn outputs(&self) -> Vec<OutputInfo> {
        self.outs.iter().map(|o| o.info.clone()).collect()
    }

    fn take_changes(&mut self) -> Vec<OutputChange> {
        std::mem::take(&mut self.changes)
    }

    fn target(&self, name: &str) -> Option<&Fbo> {
        self.outs
            .iter()
            .find(|o| o.info.name == name && !o.hidden)
            .map(|o| &o.fbo)
    }

    fn set_shown(&mut self, gfx: &Gfx, name: &str, shown: bool) {
        let Some(o) = self.outs.iter_mut().find(|o| o.info.name == name) else {
            return;
        };
        o.hidden = !shown;
        if !shown {
            // SAFETY: standard `gl.*` precondition (the loop's context is current).
            unsafe {
                gfx.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(o.fbo.id));
                gfx.gl.disable(glow::SCISSOR_TEST);
                gfx.gl
                    .viewport(0, 0, o.info.width as i32, o.info.height as i32);
                gfx.gl.clear_color(0.0, 0.0, 0.0, 0.0);
                gfx.gl.clear(glow::COLOR_BUFFER_BIT);
            }
        }
    }

    fn picture(&self, name: &str) -> Option<&Tex> {
        self.outs
            .iter()
            .find(|o| o.info.name == name)
            .map(|o| &o.tex)
    }

    fn present(&mut self, _gfx: &Gfx, _name: &str) -> Result<(), String> {
        Ok(())
    }

    fn paced(&self) -> bool {
        self.content_paced
    }

    fn frame_state(&self, name: &str) -> Option<FrameState> {
        (self.content_paced && self.outs.iter().any(|o| o.info.name == name)).then_some(
            FrameState {
                ready: true,
                pending: false,
                callbacks: 0,
                last_callback: None,
                failures: 0,
                retry_in_ms: None,
            },
        )
    }

    fn take_pointer(&mut self) -> Vec<PointerSample> {
        std::mem::take(&mut self.pointer)
    }

    fn desktop_rect(&self, name: &str) -> Option<[f64; 4]> {
        let o = self.outs.iter().find(|o| o.info.name == name)?;
        let (w, h) = (o.info.logical_width, o.info.logical_height);
        Some([o.pos.0, o.pos.1, w as f64, h as f64])
    }

    fn cover_source(&self) -> Result<&'static str, String> {
        Ok("headless")
    }

    fn take_cover(&mut self) -> Option<CoverMap> {
        std::mem::take(&mut self.cover_dirty).then(|| self.cover.clone())
    }

    fn as_headless_mut(&mut self) -> Option<&mut Headless> {
        Some(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_outputs_forms() {
        let mut two = [("VIRTUAL-1", 640, 360, 60), ("VIRTUAL-2", 320, 180, 144)]
            .map(|(n, w, h, hz)| OutputInfo::plain(n.into(), w, h, hz));
        (two[1].make, two[1].model) = ("Acme".into(), "X1".into());
        assert_eq!(parse_outputs("640x360@60,320x180@144:Acme:X1").unwrap(), two);
        assert!(parse_outputs("640x360@60:Acme").is_err());
        assert!(parse_outputs("").is_err());
        assert!(parse_outputs("640x360").is_err());
        assert!(parse_outputs("0x360@60").is_err());
        assert!(parse_outputs("640x360@0").is_err());
    }
}
