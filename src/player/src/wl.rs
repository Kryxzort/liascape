//! Wayland outputs (spec §4.2 "Output", §5.1 "Graphics"): one
//! `zwlr_layer_surface_v1` per `wl_output`, rendered through the one EGL context
//! ([`Gfx::new_wayland`]) and presented on each output's own frame callbacks.
//!
//! - **Surface:** namespace `liascape-player`, layer from `out:<c>.layer` (default `background`;
//!   moved live with `set_layer` — layer-shell v2+, else the surface is re-created),
//!   anchored to all four edges, exclusive zone −1 (ignores other surfaces' zones, covers
//!   the whole output), keyboard interactivity none, input region = the whole surface
//!   (pointer accepted for mouse-reactive sources), opaque region = the whole
//!   surface (every pixel is written with alpha 1).
//! - **Names** come from `wl_output` v4 `name` (`DP-1`); without one, `WL-<global id>`.
//!   Size = the current mode (rotated by the transform), refresh = the current mode's
//!   mHz rounded to Hz (`refresh_hz`, 143 981 mHz → 144); the exact mHz paces the probe.
//! - **Rendering:** each output owns an offscreen RGBA8 texture + FBO (`target` — the
//!   composer draws there; also `picture` for `capture`) and a [`WindowTarget`] on its
//!   `wl_surface` (swap interval 0). `present` blits the FBO to the window's back buffer,
//!   forces alpha to 1, requests a frame callback and swaps (which commits). The output
//!   can take its next frame when that callback arrives ([`FrameState::ready`]). A failed
//!   swap (no commit) keeps the one requested callback for the next commit — never a
//!   second request — and backs off ([`present_backoff`]: 100 ms, then 1 s while it keeps
//!   failing; `frames` probe `present_failed`/`retry_in_ms`).
//! - **No undispatched event queue:** `serve` turns NVIDIA's EGL explicit sync
//!   off unless the caller set `__NV_DISABLE_EXPLICIT_SYNC` ([`apply_driver_env`]) and
//!   [`OutputBackend::process`] dispatches libwayland's default queue every iteration —
//!   otherwise each present left one `wl_buffer.release` (~224 B) queued for good.
//! - **Hotplug:** a new `wl_output` → a surface + [`OutputChange::Added`]; a removed one →
//!   [`OutputChange::Removed`] and its GPU side freed in [`OutputBackend::process`] with the
//!   context current (surfaceless), window target before `wl_surface`. A `closed` layer
//!   surface whose output still exists is re-created. The runtime runs the same add/remove
//!   path as headless hotplug (adopt the live transition / retire or park).
//! - **Pointer:** enter/leave/motion/press/release → [`PointerSample`]s (the runtime stores
//!   `out:<c>.pointer` `[x, y, buttons]`) and `input.pointer` debug events (motion at most
//!   10/s per output, `suppressed` counts the rest). The cursor is set to the default
//!   shape on enter (`wp_cursor_shape_v1` when the compositor has it).
//!
//! - **Present to screen:** each present asks `wp_presentation` (when the compositor has it) when its
//!   frame was shown; the answers feed the output's [`ScreenLatency`] ([`OutputBackend::screen_latency`]).
//!
//! - **Cover:** when the cover source is wlr-foreign-toplevel (neither
//!   Hyprland nor Sway IPC — `crate::signal::choose_from_env`), `zwlr_foreign_toplevel_manager_v1`
//!   v1–3 is bound if advertised. Each handle's `app_id`/`state`/`output_enter`/`output_leave`
//!   accumulate and apply on `done` into a [`Toplevels`]; [`OutputBackend::take_cover`] hands the
//!   per-connector map over when it changed. Not advertised → the source is unavailable.
//!
//! See `docs/player/modules/wayland.md`.

use std::ffi::c_void;
use std::time::{Duration, Instant};

use glow::HasContext;
use serde_json::json;
use smithay_client_toolkit as sctk;

use sctk::compositor::{CompositorHandler, CompositorState, FrameCallbackData, Region};
use sctk::output::{OutputHandler, OutputState};
use sctk::reexports::calloop_wayland_source::WaylandSource;
use sctk::reexports::client::globals::registry_queue_init;
use sctk::reexports::client::protocol::{wl_output, wl_pointer, wl_seat, wl_surface};
use sctk::reexports::client::{Connection, Proxy, QueueHandle, WEnum};
use sctk::reexports::protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::{
    Shape, WpCursorShapeDeviceV1,
};
use sctk::reexports::protocols::wp::presentation_time::client::{
    wp_presentation, wp_presentation_feedback,
};
use sctk::registry::{ProvidesRegistryState, RegistryState};
use sctk::seat::pointer::cursor_shape::CursorShapeManager;
use sctk::seat::pointer::{PointerEvent, PointerEventKind, PointerHandler};
use sctk::seat::{Capability, SeatHandler, SeatState};
use sctk::shell::WaylandSurface;
use sctk::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
    LayerSurfaceConfigure, SurfaceKind,
};

use crate::gfx::{Fbo, Gfx, Tex, WindowTarget};
use crate::headless::{FrameState, OutputBackend, OutputChange, OutputInfo, PointerSample};
use crate::log::{self, Level};
use crate::screen_latency::{self, ScreenLatency};
use crate::signal::covered::{CoverMap, Toplevel, Toplevels, ft_states};
use sctk::dispatch2::Dispatch2;
use sctk::reexports::client::backend::ObjectId;
use sctk::reexports::protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1 as fth, zwlr_foreign_toplevel_manager_v1 as ftm,
};

/// The layer-shell namespace every liascape-player surface uses (`hyprctl layers`).
pub const NAMESPACE: &str = "liascape-player";
/// Pointer motion events logged per output at most this often.
const MOTION_LOG_EVERY: Duration = Duration::from_millis(100);

// ------------------------------------------------------------------ pure mappings

/// The connector name for an output: `wl_output` v4 `name`, made safe for a node id
/// (`.`, `:`, `*` and whitespace → `-`); `WL-<global id>` when there is none.
pub fn output_name(name: Option<&str>, global_id: u32) -> String {
    match name.map(str::trim) {
        Some(n) if !n.is_empty() => n
            .chars()
            .map(|c| {
                if c == '.' || c == ':' || c == '*' || c.is_whitespace() {
                    '-'
                } else {
                    c
                }
            })
            .collect(),
        _ => format!("WL-{global_id}"),
    }
}

/// Hyprland's stand-in while no monitor is enabled (headless, shown to nobody). It is not an
/// output: with it the player would render for no one and never park, and a program's
/// `while_parked: hold` would keep rotating.
pub fn is_placeholder_output(name: &str) -> bool {
    name == "FALLBACK"
}

/// Whole Hz from a mode's mHz (143 981 → 144, 239 760 → 240); unknown (≤ 0) → 60.
pub fn hz_from_mhz(mhz: i32) -> u32 {
    if mhz <= 0 {
        60
    } else {
        ((mhz as f64 / 1000.0).round() as u32).max(1)
    }
}

/// The exact refresh in mHz; unknown (≤ 0) → 60 000.
pub fn mhz_or_default(mhz: i32) -> u32 {
    if mhz <= 0 { 60_000 } else { mhz as u32 }
}

/// A mode's pixel size as the surface sees it: swapped for a 90°/270° transform.
pub fn oriented_dims(dims: (i32, i32), transform: wl_output::Transform) -> (u32, u32) {
    use wl_output::Transform as T;
    let (w, h) = (dims.0.max(0) as u32, dims.1.max(0) as u32);
    match transform {
        T::_90 | T::_270 | T::Flipped90 | T::Flipped270 => (h, w),
        _ => (w, h),
    }
}

/// An output's size on the desktop: what xdg-output reports (the user's orientation, a fractional
/// scale's too), else its oriented pixels over the integer scale.
fn logical_dims(reported: Option<(i32, i32)>, px: (u32, u32), scale: i32) -> (u32, u32) {
    match reported {
        Some((w, h)) if w > 0 && h > 0 => (w as u32, h as u32),
        _ => (px.0 / scale.max(1) as u32, px.1 / scale.max(1) as u32),
    }
}

/// A window target's buffer: its size in pixels, and the buffer scale its surface was given for it.
type Buffer = ((u32, u32), u32);

/// The buffer a surface configured at `logical` needs on an output of `scale`, unless its window target
/// is that already (`has`) or couldn't be made so (`failed`). The scale counts by itself: a 4K output
/// going from scale 1 to 2 keeps its pixels, and at the old scale the compositor would show a quarter
/// of the picture (from 2 to 1: the picture in a quarter of the screen).
fn buffer_due(
    logical: (u32, u32),
    scale: i32,
    has: Option<Buffer>,
    failed: Option<Buffer>,
) -> Option<Buffer> {
    let scale = scale.max(1) as u32;
    let due = ((logical.0 * scale, logical.1 * scale), scale);
    let drawable = due.0.0 > 0 && due.0.1 > 0;
    (drawable && has != Some(due) && failed != Some(due)).then_some(due)
}

/// An output's size in the pixels the player draws: its window target's `buffer` once there is one
/// (a fractional scale renders at the ceiling integer scale, more than the mode has), else its `mode`.
fn drawn_px(buffer: Option<(u32, u32)>, mode: (u32, u32)) -> (u32, u32) {
    buffer.unwrap_or(mode)
}

/// `out:<c>.layer` → the layer-shell layer.
pub fn layer_from_str(s: &str) -> Option<Layer> {
    match s {
        "background" => Some(Layer::Background),
        "bottom" => Some(Layer::Bottom),
        "top" => Some(Layer::Top),
        "overlay" => Some(Layer::Overlay),
        _ => None,
    }
}

/// A Linux input button code (`BTN_*`) → its bit in `out:<c>.pointer`'s mask.
/// How long an output waits before presenting again after `streak` failed presents in a
/// row: 100 ms after the first, then 1 s (no swap storm at the refresh rate).
pub fn present_backoff(streak: u32) -> Duration {
    match streak {
        0 => Duration::ZERO,
        1 => Duration::from_millis(100),
        _ => Duration::from_secs(1),
    }
}

pub fn button_bit(code: u32) -> u32 {
    match code {
        0x110 => 1,  // BTN_LEFT
        0x111 => 2,  // BTN_RIGHT
        0x112 => 4,  // BTN_MIDDLE
        0x113 => 8,  // BTN_SIDE
        0x114 => 16, // BTN_EXTRA
        _ => 0,
    }
}

// ------------------------------------------------------------------ driver environment

/// NVIDIA's explicit-sync switch: egl-wayland and egl-wayland2 read it when a Wayland
/// `EGLDisplay` is initialized (`__NV_DISABLE_EXPLICIT_SYNC=1` → implicit/CPU sync).
pub const NV_DISABLE_EXPLICIT_SYNC: &str = "__NV_DISABLE_EXPLICIT_SYNC";

/// Who decided [`NV_DISABLE_EXPLICIT_SYNC`] for this process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExplicitSync {
    /// It was unset: `serve` set it to `1` (the leak workaround, [`apply_driver_env`]).
    Policy,
    /// The caller's own value, kept as is (`0` keeps explicit sync on).
    Env(String),
}

/// The choice for the environment's current value (pure; `None` = unset).
pub fn explicit_sync_choice(current: Option<&std::ffi::OsStr>) -> ExplicitSync {
    match current {
        // Set-but-empty is treated as unset: the driver may read "" as false (explicit sync
        // on), which would bring the leak back without anyone having chosen it.
        None => ExplicitSync::Policy,
        Some(v) if v.is_empty() => ExplicitSync::Policy,
        Some(v) => ExplicitSync::Env(v.to_string_lossy().into_owned()),
    }
}

static DRIVER_ENV: std::sync::OnceLock<ExplicitSync> = std::sync::OnceLock::new();

/// Turn NVIDIA's EGL explicit sync off for this process unless the caller chose.
///
/// egl-wayland2 ≤ 1.0.2 (NVIDIA 595's) creates its `wl_buffer`s on a per-swapchain event
/// queue that it only dispatches without explicit sync; with explicit sync on, every
/// `wl_buffer.release` the compositor sends (Hyprland sends one per present) stays queued
/// there forever — one ~224 B `wl_closure` per present, read off the socket by our own
/// `wl_display_read_events` (measured 224 B/present; the 1 h live soak's ~2 MiB/min).
/// Without explicit sync it waits for the GPU at each swap instead (`glFinish`, the server
/// being on an NVIDIA GPU too) and dispatches that queue itself. Measured cost, two outputs
/// at 240/144 Hz mid-crosswarp: loop tick p99 0.1–0.3 → ~1.6 ms, max ≤ 3.5 ms, no missed
/// frame, same CPU. Mesa ignores the variable. Call first thing in `serve`, before any
/// thread exists (it may `setenv`).
pub fn apply_driver_env() {
    let choice = explicit_sync_choice(std::env::var_os(NV_DISABLE_EXPLICIT_SYNC).as_deref());
    if choice == ExplicitSync::Policy {
        // SAFETY: `runtime::serve` calls this before it spawns any thread; nothing reads
        // the environment concurrently.
        unsafe { std::env::set_var(NV_DISABLE_EXPLICIT_SYNC, "1") };
    }
    let _ = DRIVER_ENV.set(choice);
}

/// `{env, value, source: policy|env}` (`null` before [`apply_driver_env`] — headless).
pub fn driver_env_json() -> serde_json::Value {
    match DRIVER_ENV.get() {
        None => serde_json::Value::Null,
        Some(c) => json!({
            "env": NV_DISABLE_EXPLICIT_SYNC,
            "value": std::env::var(NV_DISABLE_EXPLICIT_SYNC).ok(),
            "source": match c { ExplicitSync::Policy => "policy", ExplicitSync::Env(_) => "env" },
        }),
    }
}

/// `wl.driver_env` once the log is open.
pub fn log_driver_env() {
    log::event("wl", Level::Info, "wl.driver_env", None, driver_env_json());
}

#[link(name = "wayland-client")]
unsafe extern "C" {
    /// libwayland: dispatch the display's *default* queue (no read). wayland-rs never
    /// dispatches it — every proxy it creates lives on its own queue.
    fn wl_display_dispatch_pending(display: *mut c_void) -> std::ffi::c_int;
}

// ------------------------------------------------------------------ state

/// The GPU side of one output's surface. Dropped before the surface it renders to
/// (field order in [`WlOut`] / [`Dead`]): the `wl_egl_window` must go first.
struct Gl {
    target: WindowTarget,
    tex: Tex,
    fbo: Fbo,
    /// Buffer size in pixels.
    size: (u32, u32),
    /// The surface's buffer scale.
    scale: u32,
}

/// A surface on its way out (output removed, or the compositor closed it): freed in
/// `process` with the context current.
struct Dead {
    gl: Option<Gl>,
    _surface: Option<LayerSurface>,
}

struct WlOut {
    info: OutputInfo,
    wl_output: wl_output::WlOutput,
    scale: i32,
    layer: Layer,
    // `gl` before `surface`: drop order.
    gl: Option<Gl>,
    surface: Option<LayerSurface>,
    /// Surface size from the last configure (logical); `None` until the first.
    configured: Option<(u32, u32)>,
    frame_pending: bool,
    /// A frame callback was requested on the surface but no commit has carried it yet
    /// (the swap failed): the next present must not request another one.
    frame_armed: bool,
    callbacks: u64,
    last_callback: Option<Instant>,
    /// Present to screen, from the compositor's feedback.
    screen: ScreenLatency,
    /// Failed presents in a row, total, and when the next attempt may run.
    fail_streak: u32,
    failures: u64,
    retry_at: Option<Instant>,
    /// The buffer a window target last failed to build at (not retried until another is
    /// due — no error storm).
    gl_failed: Option<Buffer>,
    /// Wants a fresh frame (reported once via `take_redraws`).
    redraw: bool,
    buttons: u32,
    /// The pointer's last place on the surface (pixels).
    pointer: (f64, f64),
    motion_logged: Option<Instant>,
    motion_suppressed: u64,
    /// Out of use (`out:<c>.enabled false`, `OutputBackend::set_shown`): no layer surface, so
    /// the compositor's own background shows; `process` makes none until it is shown again.
    hidden: bool,
}

impl WlOut {
    fn is_surface(&self, s: &wl_surface::WlSurface) -> bool {
        self.surface.as_ref().is_some_and(|l| l.wl_surface() == s)
    }

    /// A present failed: back off ([`present_backoff`]) and say when it retries.
    fn present_failed(&mut self, e: String) -> String {
        self.fail_streak += 1;
        self.failures += 1;
        let back = present_backoff(self.fail_streak);
        self.retry_at = Some(Instant::now() + back);
        format!(
            "{e} (failure {} in a row; retrying in {} ms)",
            self.fail_streak,
            back.as_millis()
        )
    }

    /// The surface is new (or re-created): nothing pending, nothing armed.
    fn reset_frames(&mut self) {
        self.screen.clear();
        self.frame_pending = false;
        self.frame_armed = false;
        self.retry_at = None;
        self.fail_streak = 0;
    }
}

/// The sctk handler state (the event queue's data): outputs, seats, pointer.
pub struct WlState {
    registry: RegistryState,
    output_state: OutputState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    seat_state: SeatState,
    cursor_shape: Option<CursorShapeManager>,
    presentation: Option<wp_presentation::WpPresentation>,
    /// The clock its times are on (`clock_id`, sent once at the bind).
    presentation_clock: Option<u32>,
    qh: QueueHandle<WlState>,
    outs: Vec<WlOut>,
    dead: Vec<Dead>,
    changes: Vec<OutputChange>,
    pointers: Vec<(wl_pointer::WlPointer, Option<WpCursorShapeDeviceV1>)>,
    samples: Vec<PointerSample>,
    /// Wlr-foreign-toplevel, when it is the cover source and advertised.
    ft: Option<Ft>,
}

/// The wlr-foreign-toplevel tracker (the cover fallback source).
struct Ft {
    _manager: ftm::ZwlrForeignToplevelManagerV1,
    /// Per handle, the state being accumulated until its `done`.
    pending: std::collections::HashMap<ObjectId, Toplevel>,
    committed: Toplevels,
    /// The map changed (a `done`, a `closed`, an output added/removed) since `take_cover`.
    dirty: bool,
    /// The compositor sent `finished`: no more events.
    finished: bool,
}

/// The Wayland [`OutputBackend`].
pub struct Wayland {
    conn: Connection,
    pub(crate) state: WlState,
    /// Events dispatched from libwayland's default queue ([`Wayland::dispatch_default_queue`]).
    default_queue_dispatched: u64,
    default_queue_failed: bool,
}

fn wl_err(what: &str, e: impl std::fmt::Display) -> String {
    format!("{what}: {e}")
}

impl Wayland {
    /// Connect to `$WAYLAND_DISPLAY`, bind the globals, and create a surface per output
    /// already present (two roundtrips: output info, then the first configures). The
    /// returned event source goes into the runtime's loop; its queue dispatches into
    /// [`Wayland::state`] (`as_wayland_mut`).
    pub fn connect() -> Result<(Wayland, WaylandSource<WlState>), String> {
        let conn = Connection::connect_to_env().map_err(|e| {
            format!(
                "can't connect to the Wayland display (WAYLAND_DISPLAY={:?}): {e}; run \
                 inside a Wayland session, or use `serve --headless`",
                std::env::var("WAYLAND_DISPLAY").unwrap_or_default()
            )
        })?;
        let (globals, mut queue) =
            registry_queue_init::<WlState>(&conn).map_err(|e| wl_err("wl_registry", e))?;
        let qh = queue.handle();
        let compositor =
            CompositorState::bind(&globals, &qh).map_err(|e| wl_err("wl_compositor", e))?;
        let layer_shell = LayerShell::bind(&globals, &qh).map_err(|e| {
            format!(
                "the compositor has no zwlr_layer_shell_v1 ({e}); liascape-player needs a \
                 wlr-layer-shell compositor (Hyprland, Sway, river, Wayfire, KDE) — or run \
                 `serve --headless`"
            )
        })?;
        let cursor_shape = CursorShapeManager::bind(&globals, &qh).ok();
        // Version 1: its `refresh` is 0 on an output with a variable refresh rate.
        let presentation = globals
            .bind::<wp_presentation::WpPresentation, _, _>(&qh, 1..=1, PresentationData)
            .ok();
        // Wlr-ft only as the fallback cover source (Hyprland/Sway use their IPC).
        let ft = (crate::signal::choose_from_env(false) == crate::signal::Choice::Foreign)
            .then(|| globals.bind::<ftm::ZwlrForeignToplevelManagerV1, _, _>(&qh, 1..=3, FtManagerData))
            .and_then(Result::ok)
            .map(|m| Ft {
                _manager: m,
                pending: Default::default(),
                committed: Toplevels::default(),
                dirty: true,
                finished: false,
            });
        let mut state = WlState {
            registry: RegistryState::new(&globals),
            output_state: OutputState::new(&globals, &qh),
            compositor,
            layer_shell,
            seat_state: SeatState::new(&globals, &qh),
            cursor_shape,
            presentation,
            presentation_clock: None,
            qh,
            outs: Vec::new(),
            dead: Vec::new(),
            changes: Vec::new(),
            pointers: Vec::new(),
            samples: Vec::new(),
            ft,
        };
        for _ in 0..2 {
            queue
                .roundtrip(&mut state)
                .map_err(|e| wl_err("initial roundtrip", e))?;
        }
        log::event(
            "wl",
            Level::Info,
            "wl.connected",
            None,
            json!({
                "outputs": state.outs.iter().map(|o| o.info.name.clone()).collect::<Vec<_>>(),
                "cursor_shape": state.cursor_shape.is_some(),
                "presentation_clock": state.presentation_clock,
            }),
        );
        let source = WaylandSource::new(conn.clone(), queue);
        let wl = Wayland {
            conn,
            state,
            default_queue_dispatched: 0,
            default_queue_failed: false,
        };
        Ok((wl, source))
    }

    /// The raw `wl_display*` for [`Gfx::new_wayland`].
    pub fn display_ptr(&self) -> *mut c_void {
        self.conn.backend().display_ptr().cast()
    }

    /// Dispatch what C code on our connection (the EGL platform library) left on
    /// libwayland's default queue. Every event is read off the socket into its proxy's
    /// queue by whoever reads (usually our `WaylandSource`); one nobody dispatches piles up
    /// for good. A normal libwayland app dispatches the default queue in its main loop and
    /// EGL relies on that: egl-wayland2's fix for its own leak (upstream 6235dd8, after
    /// 1.0.2) moves explicit-sync `wl_buffer`s to the default queue, and without this their
    /// `release` events leaked 224 B/present here (built from upstream, measured). Events
    /// on proxies with no listener are just freed. Runs once per loop iteration
    /// ([`OutputBackend::process`]), never while a read is prepared.
    fn dispatch_default_queue(&mut self) {
        // SAFETY: the display outlives `self.conn`; libwayland locks it; we are its only
        // dispatcher thread.
        let n = unsafe { wl_display_dispatch_pending(self.display_ptr()) };
        if n > 0 {
            self.default_queue_dispatched += n as u64;
        } else if n < 0 && !self.default_queue_failed {
            // A protocol error; wayland-rs reports it on its own next dispatch (loop.failed).
            self.default_queue_failed = true;
            log::event(
                "wl",
                Level::Warn,
                "wl.default_queue_failed",
                None,
                json!({ "error": std::io::Error::last_os_error().to_string() }),
            );
        }
    }

    /// Events dispatched from the default queue so far (`frames` probe).
    pub fn default_queue_dispatched(&self) -> u64 {
        self.default_queue_dispatched
    }

    fn out(&self, name: &str) -> Option<&WlOut> {
        self.state.outs.iter().find(|o| o.info.name == name)
    }
}

impl WlState {
    fn out_mut(&mut self, name: &str) -> Option<&mut WlOut> {
        self.outs.iter_mut().find(|o| o.info.name == name)
    }

    /// `wp_presentation` and its clock, when this system can read that clock; else why frames can't be timed.
    fn presentation(&self) -> Result<(&wp_presentation::WpPresentation, u32), String> {
        let p = self
            .presentation
            .as_ref()
            .ok_or("the compositor has no wp_presentation: it doesn't say when a frame is shown")?;
        let clock = self
            .presentation_clock
            .ok_or("the compositor hasn't named its presentation clock")?;
        if screen_latency::clock_ns(clock).is_none() {
            return Err(format!("the compositor's presentation clock ({clock}) can't be read here"));
        }
        Ok((p, clock))
    }

    /// Info for `output` from sctk's [`OutputState`]: name, oriented size, refresh.
    fn info_of(&self, output: &wl_output::WlOutput) -> Option<(OutputInfo, i32)> {
        let i = self.output_state.info(output)?;
        let mode = i.modes.iter().find(|m| m.current).or(i.modes.first());
        let (width, height, mhz) = match mode {
            Some(m) => {
                let (w, h) = oriented_dims(m.dimensions, i.transform);
                (w, h, m.refresh_rate)
            }
            None => {
                let (w, h) = i.logical_size.unwrap_or((0, 0));
                let s = i.scale_factor.max(1);
                ((w * s).max(0) as u32, (h * s).max(0) as u32, 0)
            }
        };
        let logical = logical_dims(i.logical_size, (width, height), i.scale_factor);
        Some((
            OutputInfo {
                name: output_name(i.name.as_deref(), i.id),
                width,
                height,
                hz: hz_from_mhz(mhz),
                refresh_mhz: mhz_or_default(mhz),
                make: i.make.clone(),
                model: i.model.clone(),
                description: i.description.clone().unwrap_or_default(),
                x: i.logical_position.unwrap_or(i.location).0,
                y: i.logical_position.unwrap_or(i.location).1,
                logical_width: logical.0,
                logical_height: logical.1,
            },
            i.scale_factor.max(1),
        ))
    }

    /// A fresh layer surface for `output` on `layer` (initial commit: no buffer).
    fn make_surface(&self, output: &wl_output::WlOutput, layer: Layer) -> LayerSurface {
        let qh = &self.qh;
        let surface = self.compositor.create_surface(qh);
        let ls = self.layer_shell.create_layer_surface(
            qh,
            surface,
            layer,
            Some(NAMESPACE),
            Some(output),
        );
        ls.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        ls.set_exclusive_zone(-1);
        ls.set_keyboard_interactivity(KeyboardInteractivity::None);
        ls.set_size(0, 0);
        // Input region: left at the default (infinite = the whole surface) — pointer in.
        ls.commit();
        ls
    }

    /// Output `i`'s surface goes (freed in `process`, window target first); a new one starts
    /// from nothing, a failed window target tried again. A button held on it is let go here: no
    /// release or leave finds an output whose surface is gone, and its scene, still on another
    /// screen, would see the button down until the pointer came back. Guard:
    /// `scripts/test-screen-unused.sh` § a held button.
    fn bury(&mut self, i: usize) {
        let o = &mut self.outs[i];
        let (gl, surface) = (o.gl.take(), o.surface.take());
        o.configured = None;
        o.gl_failed = None;
        o.reset_frames();
        if std::mem::take(&mut o.buttons) != 0 {
            self.samples.push(PointerSample {
                output: o.info.name.clone(),
                x: o.pointer.0,
                y: o.pointer.1,
                buttons: 0,
                entered: false,
            });
        }
        if gl.is_some() || surface.is_some() {
            self.dead.push(Dead {
                gl,
                _surface: surface,
            });
        }
    }

    fn pointer_log(&mut self, idx: usize, what: &str, x: f64, y: f64, button: Option<u32>) {
        let o = &mut self.outs[idx];
        if what == "motion" {
            let now = Instant::now();
            if o.motion_logged
                .is_some_and(|t| now.duration_since(t) < MOTION_LOG_EVERY)
            {
                o.motion_suppressed += 1;
                return;
            }
            o.motion_logged = Some(now);
        }
        let suppressed = std::mem::take(&mut o.motion_suppressed);
        log::event(
            "wl",
            Level::Debug,
            "input.pointer",
            None,
            json!({ "output": o.info.name, "event": what, "x": x, "y": y,
                    "buttons": o.buttons, "button": button, "suppressed": suppressed }),
        );
    }
}

// ------------------------------------------------------------------ OutputBackend

impl OutputBackend for Wayland {
    fn kind(&self) -> &'static str {
        "wayland"
    }

    fn outputs(&self) -> Vec<OutputInfo> {
        self.state.outs.iter().map(|o| o.info.clone()).collect()
    }

    fn take_changes(&mut self) -> Vec<OutputChange> {
        std::mem::take(&mut self.state.changes)
    }

    fn target(&self, name: &str) -> Option<&Fbo> {
        self.out(name)?.gl.as_ref().map(|g| &g.fbo)
    }

    fn picture(&self, name: &str) -> Option<&Tex> {
        self.out(name)?.gl.as_ref().map(|g| &g.tex)
    }

    fn present(&mut self, gfx: &Gfx, name: &str) -> Result<(), String> {
        let qh = self.state.qh.clone();
        let presentation = self.state.presentation().ok().map(|(p, clock)| (p.clone(), clock));
        // The figure starts here, not at the commit: with explicit sync off the swap waits for the GPU first.
        let began = presentation.as_ref().and_then(|(_, c)| screen_latency::clock_ns(*c));
        let o = self
            .state
            .out_mut(name)
            .ok_or_else(|| format!("no output {name:?}"))?;
        let (Some(gl), Some(surface)) = (o.gl.as_ref(), o.surface.as_ref()) else {
            return Err(format!("output {name:?} has no surface yet"));
        };
        if let Err(e) = gl.target.make_current(gfx) {
            return Err(o.present_failed(e));
        }
        let (w, h) = (gl.size.0 as i32, gl.size.1 as i32);
        unsafe {
            let g = &gfx.gl;
            // compose_output leaves the viewport/scissor/blend wherever its last draw was.
            g.disable(glow::SCISSOR_TEST);
            g.viewport(0, 0, w, h);
            g.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(gl.fbo.id));
            g.bind_framebuffer(glow::DRAW_FRAMEBUFFER, None);
            // The context was first made current surfaceless (`Gfx::new_wayland`), so the
            // default framebuffer's draw/read buffers start as GL_NONE and stay so when a
            // window surface is bound later (EGL_KHR_surfaceless_context): every write to
            // FBO 0 was silently dropped (measured: back buffer read back all zeros).
            g.draw_buffer(glow::BACK);
            g.blit_framebuffer(
                0,
                0,
                w,
                h,
                0,
                0,
                w,
                h,
                glow::COLOR_BUFFER_BIT,
                glow::NEAREST,
            );
            g.bind_framebuffer(glow::FRAMEBUFFER, None);
            // The composite is premultiplied over transparent black: its RGB already is
            // the picture over black. Force alpha 1 so the compositor never blends what's
            // below (the opaque region promises it).
            g.color_mask(false, false, false, true);
            g.clear_color(0.0, 0.0, 0.0, 1.0);
            g.clear(glow::COLOR_BUFFER_BIT);
            g.color_mask(true, true, true, true);
        }
        // `wl_surface.frame` is double-buffered state: it must be requested before the
        // commit that eglSwapBuffers makes, and it rides on that commit. If the swap fails
        // (no commit), the request stays pending for the next commit — so request it only
        // when none is armed, and count the frame as pending only once a commit succeeded.
        if !o.frame_armed {
            let ws = surface.wl_surface();
            ws.frame(&qh, FrameCallbackData(ws.clone()));
        }
        // Presentation feedback rides on that commit the same way.
        if let Some((p, _)) = &presentation
            && let Some(serial) = o.screen.request(Instant::now())
        {
            p.feedback(surface.wl_surface(), &qh, FeedbackData(serial));
        }
        let swapped = gl.target.swap(gfx);
        o.frame_armed = true;
        match swapped {
            Ok(()) => {
                o.frame_armed = false;
                o.frame_pending = true;
                let committed = presentation.and_then(|(_, c)| screen_latency::clock_ns(c));
                if let (Some(began), Some(committed)) = (began, committed) {
                    o.screen.on_commit(began, committed, Instant::now());
                }
                o.fail_streak = 0;
                o.retry_at = None;
                Ok(())
            }
            Err(e) => Err(o.present_failed(e)),
        }
    }

    fn paced(&self) -> bool {
        true
    }

    fn frame_state(&self, name: &str) -> Option<FrameState> {
        let o = self.out(name)?;
        let usable = o.gl.is_some() && o.surface.is_some() && o.configured.is_some();
        let now = Instant::now();
        let retry_in = o.retry_at.filter(|t| *t > now).map(|t| t - now);
        Some(FrameState {
            ready: usable && !o.frame_pending && retry_in.is_none(),
            pending: o.frame_pending,
            callbacks: o.callbacks,
            last_callback: o.last_callback,
            failures: o.failures,
            retry_in_ms: retry_in.map(|d| d.as_secs_f64() * 1000.0),
        })
    }

    fn screen_latency(&self, name: &str) -> Result<&ScreenLatency, String> {
        self.state.presentation()?;
        let o = self.out(name).ok_or_else(|| format!("no output {name:?}"))?;
        Ok(&o.screen)
    }

    fn process(&mut self, gfx: &Gfx) {
        // 0. libwayland's default queue (EGL's objects), every iteration (`docs/decisions.md`
        //    § Default `__NV_DISABLE_EXPLICIT_SYNC=1` and drain libwayland's default queue every iteration).
        self.dispatch_default_queue();
        let st = &mut self.state;
        // 1. Free what's dead — window target (EGL surface + wl_egl_window) before its
        //    wl_surface, with the context current but on no surface.
        if !st.dead.is_empty() {
            if st.dead.iter().any(|d| d.gl.is_some())
                && let Err(e) = gfx.make_current_surfaceless()
            {
                log::event(
                    "wl",
                    Level::Warn,
                    "wl.gl_error",
                    None,
                    json!({ "error": e }),
                );
            }
            for d in st.dead.drain(..) {
                if let Some(gl) = d.gl {
                    unsafe {
                        gfx.gl.delete_framebuffer(gl.fbo.id);
                        gfx.gl.delete_texture(gl.tex.id);
                    }
                    drop(gl.target);
                }
            }
        }
        // 2. Re-create surfaces the compositor closed (the output is still there).
        for i in 0..st.outs.len() {
            if st.outs[i].surface.is_none() && !st.outs[i].hidden {
                let ls = st.make_surface(&st.outs[i].wl_output, st.outs[i].layer);
                let o = &mut st.outs[i];
                o.surface = Some(ls);
                o.configured = None;
                o.reset_frames();
                log::event(
                    "wl",
                    Level::Info,
                    "wl.surface_recreated",
                    None,
                    json!({ "output": o.info.name }),
                );
            }
        }
        // 3. Window targets for configured surfaces; resize on a new size or scale.
        let compositor = st.compositor.clone();
        for o in &mut st.outs {
            let (Some((lw, lh)), Some(surface)) = (o.configured, o.surface.as_ref()) else {
                continue;
            };
            let has = o.gl.as_ref().map(|g| (g.size, g.scale));
            let Some((size, scale)) = buffer_due((lw, lh), o.scale, has, o.gl_failed) else {
                continue;
            };
            let ws = surface.wl_surface();
            ws.set_buffer_scale(scale as i32);
            if let Ok(region) = Region::new(&compositor) {
                region.add(0, 0, lw as i32, lh as i32);
                ws.set_opaque_region(Some(region.wl_region()));
            }
            let r = match o.gl.take() {
                Some(mut gl) => {
                    gl.target.resize(size.0, size.1);
                    // The FBO/texture deletes + creates need the context current: make it
                    // explicitly this window's (it is on whatever surface presented last,
                    // or surfaceless) — never rely on what happens to be bound (review d).
                    match gl.target.make_current(gfx) {
                        Ok(()) => {
                            unsafe {
                                gfx.gl.delete_framebuffer(gl.fbo.id);
                                gfx.gl.delete_texture(gl.tex.id);
                            }
                            gl.tex = gfx.tex(size.0, size.1);
                            gl.fbo = gfx.fbo(&gl.tex);
                            (gl.size, gl.scale) = (size, scale);
                            Ok(gl)
                        }
                        Err(e) => {
                            o.gl = Some(gl); // keep the old size's targets
                            Err(e)
                        }
                    }
                }
                // `set_swap_interval` makes the new window current before tex/fbo are made.
                None => gfx
                    .window_target(ws.id().as_ptr().cast(), size.0, size.1)
                    .and_then(|target| {
                        target.set_swap_interval(gfx, 0)?;
                        let tex = gfx.tex(size.0, size.1);
                        let fbo = gfx.fbo(&tex);
                        Ok(Gl {
                            target,
                            tex,
                            fbo,
                            size,
                            scale,
                        })
                    }),
            };
            match r {
                Ok(gl) => {
                    o.gl = Some(gl);
                    o.gl_failed = None;
                    o.redraw = true;
                    o.reset_frames();
                    log::event(
                        "wl",
                        Level::Info,
                        "wl.surface_ready",
                        None,
                        json!({ "output": o.info.name, "width": size.0, "height": size.1,
                                "scale": scale, "layer": format!("{:?}", o.layer) }),
                    );
                    if (o.info.width, o.info.height) != size {
                        o.info.width = size.0;
                        o.info.height = size.1;
                        st.changes.push(OutputChange::Changed(o.info.clone()));
                    }
                }
                Err(e) => {
                    o.gl_failed = Some((size, scale));
                    log::event(
                        "wl",
                        Level::Error,
                        "wl.gl_error",
                        None,
                        json!({ "output": o.info.name, "width": size.0, "height": size.1,
                                "error": e }),
                    )
                }
            }
        }
    }

    fn take_redraws(&mut self) -> Vec<String> {
        self.state
            .outs
            .iter_mut()
            .filter_map(|o| std::mem::take(&mut o.redraw).then(|| o.info.name.clone()))
            .collect()
    }

    fn set_layer(&mut self, name: &str, layer: &str) -> Result<(), String> {
        let l = layer_from_str(layer).ok_or_else(|| format!("unknown layer {layer:?}"))?;
        let st = &mut self.state;
        let Some(i) = st.outs.iter().position(|o| o.info.name == name) else {
            return Err(format!("no output {name:?}"));
        };
        let o = &mut st.outs[i];
        if o.layer == l {
            return Ok(());
        }
        o.layer = l;
        let v2 = o.surface.as_ref().is_some_and(|s| match s.kind() {
            SurfaceKind::Wlr(w) => w.version() >= 2,
            _ => false,
        });
        // Not mapped yet (no configure / no first frame): a `set_layer` + bare commit then
        // was lost on Hyprland 0.56 (a re-plugged output whose remembered layer was applied
        // right after the surface was made stayed on background — measured). Re-create
        // the surface on the new layer instead: nothing is on screen yet.
        let mapped = o.configured.is_some() && o.gl.is_some();
        if v2 && mapped {
            let s = o.surface.as_ref().expect("checked");
            s.set_layer(l);
            s.commit(); // double-buffered: applies at this commit, the buffer is kept
            o.redraw = true;
        } else {
            // layer-shell v1 has no set_layer (or not mapped yet): re-create the surface
            // on the new layer (`process`).
            st.bury(i);
        }
        log::event(
            "wl",
            Level::Info,
            "wl.layer",
            None,
            json!({ "output": name, "layer": layer, "recreated": !(v2 && mapped) }),
        );
        Ok(())
    }

    fn take_pointer(&mut self) -> Vec<PointerSample> {
        std::mem::take(&mut self.state.samples)
    }

    fn set_shown(&mut self, _gfx: &Gfx, name: &str, shown: bool) {
        let st = &mut self.state;
        let Some(i) = st.outs.iter().position(|o| o.info.name == name) else {
            return;
        };
        let o = &mut st.outs[i];
        if o.hidden == !shown {
            return;
        }
        o.hidden = !shown;
        if !shown {
            st.bury(i); // a new surface comes on show (`process`)
        }
        log::event(
            "wl",
            Level::Info,
            "wl.shown",
            None,
            json!({ "output": name, "shown": shown }),
        );
    }

    fn desktop_rect(&self, name: &str) -> Option<[f64; 4]> {
        let o = self.state.outs.iter().find(|o| o.info.name == name)?;
        let i = self.state.output_state.info(&o.wl_output)?;
        let (x, y) = i.logical_position?;
        let (w, h) = i.logical_size?;
        Some([x as f64, y as f64, w as f64, h as f64])
    }

    fn cover_source(&self) -> Result<&'static str, String> {
        if self.state.ft.is_some() {
            return Ok("wlr-foreign-toplevel");
        }
        Err(
            "the compositor has no zwlr_foreign_toplevel_manager_v1 and no Hyprland/Sway IPC \
             (GNOME and KDE don't give a client window states)"
                .into(),
        )
    }

    fn take_cover(&mut self) -> Option<CoverMap> {
        let st = &mut self.state;
        let ft = st.ft.as_mut().filter(|ft| ft.dirty)?;
        ft.dirty = false;
        Some(ft.committed.cover_map(st.outs.iter().map(|o| o.info.name.as_str())))
    }

    fn as_wayland_mut(&mut self) -> Option<&mut Wayland> {
        Some(self)
    }
}

// ------------------------------------------------------------------ sctk handlers

impl CompositorHandler for WlState {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: i32,
    ) {
        // The output's own scale is tracked through `update_output`.
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        _: u32,
    ) {
        if let Some(o) = self.outs.iter_mut().find(|o| o.is_surface(surface)) {
            o.frame_pending = false;
            o.frame_armed = false;
            o.callbacks += 1;
            o.last_callback = Some(Instant::now());
        }
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl OutputHandler for WlState {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
        let Some((info, scale)) = self.info_of(&output) else {
            return;
        };
        if is_placeholder_output(&info.name) {
            log::event(
                "wl",
                Level::Info,
                "wl.placeholder_output",
                None,
                json!({ "output": info.name }),
            );
            return;
        }
        if self.outs.iter().any(|o| o.info.name == info.name) {
            log::event(
                "wl",
                Level::Warn,
                "wl.duplicate_output",
                None,
                json!({ "output": info.name }),
            );
            return;
        }
        let surface = self.make_surface(&output, Layer::Background);
        self.changes.push(OutputChange::Added(info.clone()));
        if let Some(ft) = &mut self.ft {
            ft.dirty = true;
        }
        self.outs.push(WlOut {
            info,
            wl_output: output,
            scale,
            layer: Layer::Background,
            gl: None,
            surface: Some(surface),
            configured: None,
            frame_pending: false,
            frame_armed: false,
            callbacks: 0,
            last_callback: None,
            screen: ScreenLatency::default(),
            fail_streak: 0,
            failures: 0,
            retry_at: None,
            gl_failed: None,
            redraw: true,
            buttons: 0,
            pointer: (0.0, 0.0),
            motion_logged: None,
            motion_suppressed: 0,
            hidden: false,
        });
    }

    fn update_output(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        let Some((info, scale)) = self.info_of(&output) else {
            return;
        };
        let Some(o) = self.outs.iter_mut().find(|o| o.wl_output == output) else {
            return;
        };
        o.scale = scale;
        // a new mode reaches the window target with its configure (`process`), and the size with it:
        // the mode's own beside the old buffer would draw the picture over a part of it
        let px = drawn_px(o.gl.as_ref().map(|g| g.size), (info.width, info.height));
        let same = info.hz == o.info.hz
            && info.refresh_mhz == o.info.refresh_mhz
            && px == (o.info.width, o.info.height);
        // another place or size on the desktop is no new picture: it only updates `out:<c>.x`/`y` and
        // `logical_width`/`logical_height`
        let place = |i: &OutputInfo| (i.x, i.y, i.logical_width, i.logical_height);
        let moved = place(&info) != place(&o.info);
        (o.info.x, o.info.y) = (info.x, info.y);
        (o.info.logical_width, o.info.logical_height) = (info.logical_width, info.logical_height);
        if info.refresh_mhz != o.info.refresh_mhz {
            o.screen.clear();
        }
        if !same {
            o.info.hz = info.hz;
            o.info.refresh_mhz = info.refresh_mhz;
            (o.info.width, o.info.height) = px;
            o.redraw = true;
        }
        if !same || moved {
            self.changes.push(OutputChange::Changed(o.info.clone()));
        }
    }

    fn output_destroyed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        let Some(i) = self.outs.iter().position(|o| o.wl_output == output) else {
            return;
        };
        self.bury(i);
        let o = self.outs.remove(i);
        self.changes.push(OutputChange::Removed(o.info.name));
        if let Some(ft) = &mut self.ft {
            ft.dirty = true;
        }
    }
}

impl LayerShellHandler for WlState {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        let Some(i) = self
            .outs
            .iter()
            .position(|o| o.surface.as_ref() == Some(layer))
        else {
            return;
        };
        log::event(
            "wl",
            Level::Info,
            "wl.surface_closed",
            None,
            json!({ "output": self.outs[i].info.name }),
        );
        self.bury(i); // re-created in `process` if the output stays
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        layer: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _: u32,
    ) {
        let Some(o) = self
            .outs
            .iter_mut()
            .find(|o| o.surface.as_ref() == Some(layer))
        else {
            return;
        };
        let scale = o.scale.max(1) as u32;
        let (mut w, mut h) = configure.new_size;
        if w == 0 {
            w = (o.info.width / scale).max(1);
        }
        if h == 0 {
            h = (o.info.height / scale).max(1);
        }
        if o.configured != Some((w, h)) {
            o.configured = Some((w, h));
            o.redraw = true;
        }
    }
}

impl SeatHandler for WlState {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability != Capability::Pointer {
            return; // keyboard interactivity is none: never a keyboard
        }
        match self.seat_state.get_pointer(qh, &seat) {
            Ok(p) => {
                let shape = self
                    .cursor_shape
                    .as_ref()
                    .map(|m| m.get_shape_device(&p, qh));
                self.pointers.push((p, shape));
            }
            Err(e) => log::event(
                "wl",
                Level::Warn,
                "wl.pointer_error",
                None,
                json!({ "error": e.to_string() }),
            ),
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer {
            for (p, shape) in self.pointers.drain(..) {
                if let Some(s) = shape {
                    s.destroy();
                }
                p.release();
            }
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for WlState {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        pointer: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for ev in events {
            let Some(i) = self.outs.iter().position(|o| o.is_surface(&ev.surface)) else {
                continue;
            };
            let scale = self.outs[i].scale.max(1) as f64;
            let (x, y) = (ev.position.0 * scale, ev.position.1 * scale);
            let (what, button) = match ev.kind {
                PointerEventKind::Enter { serial } => {
                    if let Some((_, Some(dev))) = self.pointers.iter().find(|(p, _)| p == pointer) {
                        dev.set_shape(serial, Shape::Default);
                    }
                    ("enter", None)
                }
                PointerEventKind::Leave { .. } => {
                    self.outs[i].buttons = 0;
                    ("leave", None)
                }
                PointerEventKind::Motion { .. } => ("motion", None),
                PointerEventKind::Press { button, .. } => {
                    self.outs[i].buttons |= button_bit(button);
                    ("press", Some(button))
                }
                PointerEventKind::Release { button, .. } => {
                    self.outs[i].buttons &= !button_bit(button);
                    ("release", Some(button))
                }
                PointerEventKind::Axis { .. } => continue,
            };
            self.outs[i].pointer = (x, y);
            self.samples.push(PointerSample {
                output: self.outs[i].info.name.clone(),
                x,
                y,
                buttons: self.outs[i].buttons,
                entered: what == "enter",
            });
            self.pointer_log(i, what, x, y, button);
        }
    }
}

impl ProvidesRegistryState for WlState {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    sctk::registry_handlers![OutputState, SeatState];
}

// ------------------------------------------------------------------ wp_presentation

/// User data of the `wp_presentation`.
struct PresentationData;
/// User data of each `wp_presentation_feedback`: its request's serial ([`ScreenLatency::request`]).
struct FeedbackData(u64);

impl Dispatch2<wp_presentation::WpPresentation, WlState> for PresentationData {
    fn event(
        &self,
        state: &mut WlState,
        _: &wp_presentation::WpPresentation,
        event: wp_presentation::Event,
        _: &Connection,
        _: &QueueHandle<WlState>,
    ) {
        if let wp_presentation::Event::ClockId { clk_id } = event {
            state.presentation_clock = Some(clk_id);
        }
    }
}

impl Dispatch2<wp_presentation_feedback::WpPresentationFeedback, WlState> for FeedbackData {
    fn event(
        &self,
        state: &mut WlState,
        _: &wp_presentation_feedback::WpPresentationFeedback,
        event: wp_presentation_feedback::Event,
        _: &Connection,
        _: &QueueHandle<WlState>,
    ) {
        use wp_presentation_feedback::Event;
        match event {
            Event::Presented { tv_sec_hi, tv_sec_lo, tv_nsec, refresh, flags, .. } => {
                let at = screen_latency::event_ns(tv_sec_hi, tv_sec_lo, tv_nsec);
                let kind = match flags {
                    WEnum::Value(k) => k.bits(),
                    WEnum::Unknown(k) => k,
                };
                let now = Instant::now();
                for o in &mut state.outs {
                    if o.screen.on_presented(self.0, at, refresh, kind, now) {
                        break;
                    }
                }
            }
            Event::Discarded => {
                for o in &mut state.outs {
                    if o.screen.on_discarded(self.0) {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
}

// ------------------------------------------------------------------ wlr-foreign-toplevel

/// User data of the `zwlr_foreign_toplevel_manager_v1` (its `toplevel` event creates handles).
struct FtManagerData;
/// User data of each `zwlr_foreign_toplevel_handle_v1`.
#[derive(Default)]
struct FtHandleData;

impl WlState {
    /// The connector name of a `wl_output` a toplevel entered/left.
    fn connector_of(&self, output: &wl_output::WlOutput) -> String {
        self.outs
            .iter()
            .find(|o| &o.wl_output == output)
            .map(|o| o.info.name.clone())
            .or_else(|| self.info_of(output).map(|(i, _)| i.name))
            .unwrap_or_else(|| output_name(None, output.id().protocol_id()))
    }
}

impl Dispatch2<ftm::ZwlrForeignToplevelManagerV1, WlState> for FtManagerData {
    fn event(
        &self,
        state: &mut WlState,
        _: &ftm::ZwlrForeignToplevelManagerV1,
        event: ftm::Event,
        _: &Connection,
        _: &QueueHandle<WlState>,
    ) {
        let Some(ft) = &mut state.ft else { return };
        match event {
            ftm::Event::Toplevel { toplevel } => {
                ft.pending.insert(toplevel.id(), Toplevel::default());
            }
            ftm::Event::Finished => {
                ft.finished = true;
                log::event("wl", Level::Warn, "wl.foreign_toplevel_finished", None, json!({}));
            }
            _ => {}
        }
    }

    sctk::reexports::client::event_created_child!(WlState, ftm::ZwlrForeignToplevelManagerV1, [
        ftm::EVT_TOPLEVEL_OPCODE => (fth::ZwlrForeignToplevelHandleV1, FtHandleData)
    ]);
}

impl Dispatch2<fth::ZwlrForeignToplevelHandleV1, WlState> for FtHandleData {
    fn event(
        &self,
        state: &mut WlState,
        handle: &fth::ZwlrForeignToplevelHandleV1,
        event: fth::Event,
        _: &Connection,
        _: &QueueHandle<WlState>,
    ) {
        let entered = match &event {
            fth::Event::OutputEnter { output } | fth::Event::OutputLeave { output } => {
                Some(state.connector_of(output))
            }
            _ => None,
        };
        let Some(ft) = &mut state.ft else { return };
        let id = handle.id();
        let key = id.protocol_id();
        match event {
            fth::Event::Closed => {
                ft.pending.remove(&id);
                ft.committed.remove(key);
                ft.dirty = true;
                handle.destroy();
                return;
            }
            fth::Event::Done => {
                if let Some(t) = ft.pending.get(&id) {
                    ft.committed.upsert(key, t.clone());
                    ft.dirty = true;
                }
                return;
            }
            _ => {}
        }
        let t = ft.pending.entry(id).or_default();
        match event {
            fth::Event::AppId { app_id } => t.app_id = app_id,
            fth::Event::State { state } => {
                (t.maximized, t.minimized, t.activated, t.fullscreen) = ft_states(&state);
            }
            fth::Event::OutputEnter { .. } => {
                t.outputs.extend(entered);
            }
            fth::Event::OutputLeave { .. } => {
                if let Some(c) = entered {
                    t.outputs.remove(&c);
                }
            }
            _ => {}
        }
    }
}

sctk::delegate_registry!(WlState);
sctk::delegate_dispatch2!(WlState);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_compositors_placeholder_output_is_not_an_output() {
        assert!(is_placeholder_output("FALLBACK"));
        for name in ["DP-1", "HDMI-A-1", "WL-7", "HEADLESS-1", "fallback"] {
            assert!(!is_placeholder_output(name), "{name}");
        }
    }

    #[test]
    fn explicit_sync_policy_keeps_the_callers_value() {
        use std::ffi::OsStr;
        assert_eq!(explicit_sync_choice(None), ExplicitSync::Policy);
        // Set-but-empty counts as unset (the driver may read "" as explicit sync on).
        assert_eq!(
            explicit_sync_choice(Some(OsStr::new(""))),
            ExplicitSync::Policy
        );
        for v in ["0", "1"] {
            assert_eq!(
                explicit_sync_choice(Some(OsStr::new(v))),
                ExplicitSync::Env(v.to_string()),
                "a set value ({v:?}) is the caller's choice"
            );
        }
    }

    #[test]
    fn names_come_from_wl_output_v4_name() {
        assert_eq!(output_name(Some("DP-1"), 42), "DP-1");
        assert_eq!(output_name(Some("HDMI-A-1"), 7), "HDMI-A-1");
        assert_eq!(output_name(None, 42), "WL-42", "no v4 name");
        assert_eq!(output_name(Some("  "), 3), "WL-3");
        assert_eq!(
            output_name(Some("odd name.v:2*"), 1),
            "odd-name-v-2-",
            "node ids can't hold `.`, `:`, `*` or spaces"
        );
    }

    #[test]
    fn refresh_maps_from_the_current_mode_mhz() {
        assert_eq!(hz_from_mhz(143_981), 144);
        assert_eq!(hz_from_mhz(239_760), 240);
        assert_eq!(hz_from_mhz(59_940), 60);
        assert_eq!(hz_from_mhz(60_000), 60);
        assert_eq!(hz_from_mhz(0), 60, "virtual output without a refresh");
        assert_eq!(hz_from_mhz(-1), 60);
        assert_eq!(hz_from_mhz(400), 1, "never 0 Hz");
        assert_eq!(mhz_or_default(143_981), 143_981);
        assert_eq!(mhz_or_default(0), 60_000);
    }

    #[test]
    fn rotated_outputs_swap_dims() {
        use wl_output::Transform as T;
        assert_eq!(oriented_dims((1920, 1080), T::Normal), (1920, 1080));
        assert_eq!(oriented_dims((1920, 1080), T::_90), (1080, 1920));
        assert_eq!(oriented_dims((1920, 1080), T::Flipped270), (1080, 1920));
        assert_eq!(oriented_dims((1920, 1080), T::_180), (1920, 1080));
    }

    /// The desktop size beside the desktop place: as reported (a fractional scale, a turned
    /// monitor), else the pixels over the integer scale.
    #[test]
    fn logical_dims_follow_the_compositor() {
        assert_eq!(logical_dims(Some((1707, 960)), (2560, 1440), 2), (1707, 960));
        assert_eq!(logical_dims(Some((960, 1707)), (1440, 2560), 2), (960, 1707));
        assert_eq!(logical_dims(None, (3840, 2160), 2), (1920, 1080));
        assert_eq!(logical_dims(Some((0, 0)), (1920, 1080), 1), (1920, 1080));
    }

    /// A new scale is a new buffer even where the pixels stay (4K, 1 ↔ 2): the surface's buffer
    /// scale goes with it.
    #[test]
    fn a_new_scale_is_a_new_buffer() {
        let uhd = (3840, 2160);
        assert_eq!(buffer_due(uhd, 1, None, None), Some((uhd, 1)), "the first");
        assert_eq!(buffer_due(uhd, 1, Some((uhd, 1)), None), None, "nothing new");
        assert_eq!(buffer_due((1920, 1080), 2, Some((uhd, 1)), None), Some((uhd, 2)), "1 to 2");
        assert_eq!(buffer_due(uhd, 1, Some((uhd, 2)), None), Some((uhd, 1)), "2 to 1");
        assert_eq!(buffer_due((2560, 1440), 1, Some((uhd, 1)), None), Some(((2560, 1440), 1)));
        // a failed one waits for another
        assert_eq!(buffer_due(uhd, 1, None, Some((uhd, 1))), None);
        assert_eq!(buffer_due((1920, 1080), 2, None, Some((uhd, 1))), Some((uhd, 2)));
        assert_eq!(buffer_due((0, 1080), 1, None, None), None, "no size yet");
    }

    /// News of an output (its place, its refresh) never puts the mode's size over the buffer's: at
    /// scale 1.5 a 4K output draws 5120 x 2880.
    #[test]
    fn an_output_keeps_the_size_it_draws() {
        let uhd = (3840, 2160);
        let ((w, h), _) = buffer_due((2560, 1440), 2, None, None).unwrap();
        assert_eq!((w, h), (5120, 2880));
        assert_eq!(drawn_px(Some((w, h)), uhd), (5120, 2880));
        assert_eq!(drawn_px(None, uhd), uhd, "no window target yet, or out of use");
    }

    #[test]
    fn layers_and_buttons() {
        assert_eq!(layer_from_str("background"), Some(Layer::Background));
        assert_eq!(layer_from_str("bottom"), Some(Layer::Bottom));
        assert_eq!(layer_from_str("top"), Some(Layer::Top));
        assert_eq!(layer_from_str("overlay"), Some(Layer::Overlay));
        assert_eq!(layer_from_str("Overlay"), None);
        // Every schema variant maps (the graph and the backend can't drift apart).
        let schema = crate::graph::props::schema_for_kind(crate::graph::NodeKind::Output);
        let (_, def) = schema
            .iter()
            .find(|(n, _)| *n == "layer")
            .expect("layer prop");
        if let crate::graph::PropType::Enum(vs) = def.ty {
            for v in vs {
                assert!(layer_from_str(v).is_some(), "{v} has no layer-shell layer");
            }
        } else {
            panic!("layer is an enum");
        }
        assert_eq!(button_bit(0x110), 1);
        assert_eq!(button_bit(0x111), 2);
        assert_eq!(button_bit(0x112), 4);
        assert_eq!(button_bit(0x113), 8);
        assert_eq!(button_bit(0x114), 16);
        assert_eq!(button_bit(0x115), 0);
    }

    #[test]
    fn failed_presents_back_off() {
        assert_eq!(present_backoff(0), Duration::ZERO);
        assert_eq!(present_backoff(1), Duration::from_millis(100));
        assert_eq!(present_backoff(2), Duration::from_secs(1));
        assert_eq!(present_backoff(50), Duration::from_secs(1));
    }
}
