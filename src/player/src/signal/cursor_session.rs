//! The desktop pointer from ext-image-copy-capture's **cursor sessions** (source
//! `cursor-session`): Sway 1.11+ (wlroots 0.19+) and any other compositor with the protocol.
//!
//! - **Why this protocol:** a Wayland client sees `wl_pointer` only over its own surface, and
//!   nothing else in Sway reads the global pointer without root: wlr-virtual-pointer and
//!   pointer-warp only write it, a layer-shell overlay with an empty input region gets no
//!   events (with a full one it steals every click), ext-foreign-toplevel has no pointer, Sway's
//!   IPC has none (`get_seats` carries no position; `seat … cursor` only moves it), libinput/evdev
//!   needs the `input` group and gives deltas, not the compositor's position. A cursor session
//!   (`ext_image_copy_capture_manager_v1.create_pointer_cursor_session` on an output's capture
//!   source) sends `position` — the cursor's hotspot in that output's pixels, in the orientation
//!   the user sees — whenever the cursor moves on that output, over any window. Nothing is
//!   captured: no capture session is made, so no frame is copied and the compositor keeps its
//!   hardware cursor.
//! - **One session per output**, on its own Wayland connection on the `lia-cursor` thread (never
//!   the loop's), made once the seat has a pointer; outputs plugged later get theirs. Each
//!   `position` is mapped to the desktop (logical px, Hyprland's `cursorpos` space) through that
//!   output's xdg-output rect ([`session_to_desktop`]); the newest one is the reading.
//! - **Rate:** like the Hyprland poll — at the fastest unpaused scene's rate the thread reads
//!   what arrived and publishes the newest position; parked (no scene) it sleeps until a scene
//!   needs it or the socket has something (`park`), and still drains that without publishing, at
//!   most every `HOLD`: the compositor's queue never grows, a scene that comes later starts at the
//!   last known position, a still pointer wakes nothing and a moving one no more than twice a second.
//! - **Limits:** wlroots reports only a cursor on a hardware cursor plane — with software cursors
//!   (`WLR_NO_HARDWARE_CURSORS=1`) no position comes; a session reports nothing before the first
//!   move after it is made. No reading → the surface pointer, as before. A compositor without the
//!   protocol (or one that hides it from a sandboxed client) → the surface pointer, with why.
//!
//! Guard: `tests/api.rs::desktop_pointer_from_a_headless_sway` (a private headless Sway, the
//! moves over a fullscreen window). See `docs/player/modules/scene-source.md` § Assets, properties, inputs.

use std::os::fd::{AsFd, BorrowedFd};
use std::sync::Arc;
use std::time::{Duration, Instant};

use smithay_client_toolkit as sctk;
use sctk::dispatch2::Dispatch2;
use sctk::output::{OutputHandler, OutputInfo, OutputState};
use sctk::reexports::client::backend::WaylandError;
use sctk::reexports::client::globals::registry_queue_init;
use sctk::reexports::client::protocol::{wl_output, wl_pointer, wl_seat};
use sctk::reexports::client::{Connection, EventQueue, QueueHandle};
use sctk::reexports::protocols::ext::image_capture_source::v1::client::{
    ext_image_capture_source_v1::ExtImageCaptureSourceV1,
    ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
};
use sctk::reexports::protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_cursor_session_v1::{self as cs, ExtImageCopyCaptureCursorSessionV1},
    ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1,
};
use sctk::registry::{ProvidesRegistryState, RegistryState};
use sctk::seat::{Capability, SeatHandler, SeatState};

use super::cursor::{Desktop, RETRY};
use super::wait::Stop;

/// While parked, the socket is left alone this long after a read: a moving pointer sends an event
/// per move, up to thousands a second, and nobody needs them yet.
const HOLD: Duration = Duration::from_millis(500);

/// A session's `position` (output pixels as the user sees them) → the desktop (logical px), for
/// an output at `rect` = `[x, y, w, h]` (logical) drawn at `pixels`. The inverse of
/// [`super::cursor::desktop_to_output`].
pub fn session_to_desktop(
    pos: (i32, i32),
    rect: [f64; 4],
    pixels: (f64, f64),
) -> Option<(f64, f64)> {
    let [x, y, w, h] = rect;
    if pixels.0 <= 0.0 || pixels.1 <= 0.0 {
        return None;
    }
    Some((
        x + f64::from(pos.0) * w / pixels.0,
        y + f64::from(pos.1) * h / pixels.1,
    ))
}

/// An output's desktop rect and its pixels as the user sees them (the current mode, turned by
/// the output's transform; no mode → the logical size × the integer scale).
fn geometry(i: &OutputInfo) -> Option<([f64; 4], (f64, f64))> {
    let (x, y) = i.logical_position?;
    let (w, h) = i.logical_size?;
    let (pw, ph) = match i.modes.iter().find(|m| m.current).or(i.modes.first()) {
        Some(m) => crate::wl::oriented_dims(m.dimensions, i.transform),
        None => {
            let s = i.scale_factor.max(1);
            ((w * s).max(0) as u32, (h * s).max(0) as u32)
        }
    };
    Some((
        [f64::from(x), f64::from(y), f64::from(w), f64::from(h)],
        (f64::from(pw), f64::from(ph)),
    ))
}

/// Start `lia-cursor` on the compositor `WAYLAND_DISPLAY` names.
pub fn spawn(feed: Desktop, stop: Arc<Stop>) -> std::io::Result<()> {
    super::cursor::spawn_thread(move || run(&feed, &stop))
}

/// Why a connection ended: `Fatal` = the compositor lacks the protocol (no retry).
enum End {
    Fatal(String),
    Retry(String),
}

fn run(feed: &Desktop, stop: &Stop) {
    while !stop.stopped() {
        match Session::connect().and_then(|mut s| s.serve(feed, stop)) {
            Ok(()) => return,
            Err(End::Fatal(e)) => {
                feed.fail(e);
                return;
            }
            Err(End::Retry(e)) => feed.fail(e),
        }
        stop.pause(RETRY);
    }
}

/// Sleep until a scene needs the pointer, the stop, or something to read on `sock`, which is not
/// looked at before `held`.
fn park(feed: &Desktop, stop: &Stop, sock: BorrowedFd, held: Instant) -> std::io::Result<()> {
    while !stop.stopped() && feed.rate() <= 0.0 {
        let hold = Instant::now() < held;
        if stop.wait((!hold).then_some(sock), hold.then_some(held))? {
            break;
        }
    }
    Ok(())
}

struct Session {
    queue: EventQueue<St>,
    st: St,
}

/// The most events read in one drain before publishing (a mouse at 8 kHz never starves it).
const DRAIN_MAX: usize = 64;

impl Session {
    fn connect() -> Result<Session, End> {
        let conn = Connection::connect_to_env().map_err(|e| {
            End::Retry(format!(
                "can't connect to the Wayland display (WAYLAND_DISPLAY={:?}): {e}",
                std::env::var("WAYLAND_DISPLAY").unwrap_or_default()
            ))
        })?;
        let (globals, mut queue) = registry_queue_init::<St>(&conn)
            .map_err(|e| End::Retry(format!("wl_registry: {e}")))?;
        let qh = queue.handle();
        let missing = |what: &str| {
            End::Fatal(format!(
                "the compositor has no {what} (ext-image-copy-capture's cursor sessions: Sway 1.11+ \
                 / wlroots 0.19+): the scene sees the pointer only over the bare desktop"
            ))
        };
        let manager = globals
            .bind::<ExtImageCopyCaptureManagerV1, _, _>(&qh, 1..=1, Inert)
            .map_err(|_| missing("ext_image_copy_capture_manager_v1"))?;
        let sources = globals
            .bind::<ExtOutputImageCaptureSourceManagerV1, _, _>(&qh, 1..=1, Inert)
            .map_err(|_| missing("ext_output_image_capture_source_manager_v1"))?;
        let mut st = St {
            registry: RegistryState::new(&globals),
            output_state: OutputState::new(&globals, &qh),
            seat_state: SeatState::new(&globals, &qh),
            manager,
            sources,
            pointer: Held::default(),
            lost: false,
            outs: Vec::new(),
            latest: None,
        };
        // The outputs' geometry and the seat's capabilities.
        for _ in 0..2 {
            queue
                .roundtrip(&mut st)
                .map_err(|e| End::Retry(format!("Wayland roundtrip: {e}")))?;
        }
        st.sync(&qh);
        Ok(Session { queue, st })
    }

    fn serve(&mut self, feed: &Desktop, stop: &Stop) -> Result<(), End> {
        let mut next = Instant::now();
        while !stop.stopped() {
            let hz = feed.rate();
            let t0 = Instant::now();
            self.drain().map_err(End::Retry)?;
            if std::mem::take(&mut self.st.lost) {
                feed.invalidate();
            }
            if hz <= 0.0 {
                park(feed, stop, self.queue.as_fd(), t0 + HOLD)
                    .map_err(|e| End::Retry(format!("waiting for the compositor: {e}")))?;
                next = Instant::now();
                continue;
            }
            if let Some(p) = self.st.latest {
                feed.publish(p, t0.elapsed());
            }
            next += Duration::from_secs_f64(1.0 / hz);
            let now = Instant::now();
            if next <= now {
                next = now;
            } else {
                std::thread::sleep(next - now);
            }
        }
        Ok(())
    }

    /// Reads and handles what the compositor sent, never blocking.
    fn drain(&mut self) -> Result<(), String> {
        let err = |e: WaylandError| format!("the Wayland connection failed: {e}");
        for _ in 0..DRAIN_MAX {
            self.queue
                .dispatch_pending(&mut self.st)
                .map_err(|e| format!("Wayland dispatch: {e}"))?;
            self.queue.flush().map_err(err)?;
            let Some(guard) = self.queue.prepare_read() else {
                continue; // events already queued: handle them first
            };
            match guard.read() {
                Ok(_) => {}
                Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                Err(e) => return Err(err(e)),
            }
        }
        let qh = self.queue.handle();
        self.st.sync(&qh);
        self.queue
            .dispatch_pending(&mut self.st)
            .map_err(|e| format!("Wayland dispatch: {e}"))?;
        // A request left in the buffer would wait for the next drain, which may wait for its answer
        self.queue.flush().map_err(err)
    }
}

struct Out {
    output: wl_output::WlOutput,
    source: ExtImageCaptureSourceV1,
    session: Option<ExtImageCopyCaptureCursorSessionV1>,
}

struct St {
    registry: RegistryState,
    output_state: OutputState,
    seat_state: SeatState,
    manager: ExtImageCopyCaptureManagerV1,
    sources: ExtOutputImageCaptureSourceManagerV1,
    /// The pointer the sessions follow, with the seat it came from.
    pointer: Held<wl_seat::WlSeat, wl_pointer::WlPointer>,
    /// The sessions were dropped since the loop last looked: the reading they gave is void.
    lost: bool,
    outs: Vec<Out>,
    /// The newest position on the desktop (logical px).
    latest: Option<(f64, f64)>,
}

impl St {
    /// Every output gets its capture source, and — once the seat has a pointer — its session.
    fn sync(&mut self, qh: &QueueHandle<St>) {
        for output in self.output_state.outputs() {
            if !self.outs.iter().any(|o| o.output == output) {
                let source = self.sources.create_source(&output, qh, Inert);
                self.outs.push(Out {
                    output,
                    source,
                    session: None,
                });
            }
        }
        let Some(pointer) = self.pointer.get() else {
            return;
        };
        for o in self.outs.iter_mut().filter(|o| o.session.is_none()) {
            o.session = Some(self.manager.create_pointer_cursor_session(
                &o.source,
                pointer,
                qh,
                SessionOf(o.output.clone()),
            ));
        }
    }

    /// The source is gone: no session, so no position — a cached one would keep passing for a
    /// reading and hold off the surface pointer.
    fn drop_sessions(&mut self) {
        self.latest = None;
        self.lost = true;
        for o in &mut self.outs {
            if let Some(s) = o.session.take() {
                s.destroy();
            }
        }
    }
}

/// A value (the pointer) and the owner (its seat) it came from: only the owner may take it back.
struct Held<S, P>(Option<(S, P)>);

impl<S, P> Default for Held<S, P> {
    fn default() -> Self {
        Held(None)
    }
}

impl<S: PartialEq, P> Held<S, P> {
    fn is_none(&self) -> bool {
        self.0.is_none()
    }

    fn get(&self) -> Option<&P> {
        self.0.as_ref().map(|(_, p)| p)
    }

    fn set(&mut self, owner: S, value: P) {
        self.0 = Some((owner, value));
    }

    /// The value, if `owner` is the one it came from; any other owner's removal takes nothing.
    fn release_from(&mut self, owner: &S) -> Option<P> {
        if self.0.as_ref().is_some_and(|(o, _)| o == owner) {
            self.0.take().map(|(_, p)| p)
        } else {
            None
        }
    }
}

/// User data of the objects whose events say nothing we need.
struct Inert;

impl Dispatch2<ExtImageCopyCaptureManagerV1, St> for Inert {
    fn event(
        &self,
        _: &mut St,
        _: &ExtImageCopyCaptureManagerV1,
        _: <ExtImageCopyCaptureManagerV1 as sctk::reexports::client::Proxy>::Event,
        _: &Connection,
        _: &QueueHandle<St>,
    ) {
    }
}

impl Dispatch2<ExtOutputImageCaptureSourceManagerV1, St> for Inert {
    fn event(
        &self,
        _: &mut St,
        _: &ExtOutputImageCaptureSourceManagerV1,
        _: <ExtOutputImageCaptureSourceManagerV1 as sctk::reexports::client::Proxy>::Event,
        _: &Connection,
        _: &QueueHandle<St>,
    ) {
    }
}

impl Dispatch2<ExtImageCaptureSourceV1, St> for Inert {
    fn event(
        &self,
        _: &mut St,
        _: &ExtImageCaptureSourceV1,
        _: <ExtImageCaptureSourceV1 as sctk::reexports::client::Proxy>::Event,
        _: &Connection,
        _: &QueueHandle<St>,
    ) {
    }
}

/// Our `wl_pointer` has no surface, so it never gets an event; it only names the seat.
impl Dispatch2<wl_pointer::WlPointer, St> for Inert {
    fn event(
        &self,
        _: &mut St,
        _: &wl_pointer::WlPointer,
        _: wl_pointer::Event,
        _: &Connection,
        _: &QueueHandle<St>,
    ) {
    }
}

/// A cursor session's output.
struct SessionOf(wl_output::WlOutput);

impl Dispatch2<ExtImageCopyCaptureCursorSessionV1, St> for SessionOf {
    fn event(
        &self,
        st: &mut St,
        _: &ExtImageCopyCaptureCursorSessionV1,
        event: cs::Event,
        _: &Connection,
        _: &QueueHandle<St>,
    ) {
        if let cs::Event::Position { x, y } = event
            && let Some((rect, px)) = st.output_state.info(&self.0).as_ref().and_then(geometry)
            && let Some(g) = session_to_desktop((x, y), rect, px)
        {
            st.latest = Some(g);
        }
    }
}

impl OutputHandler for St {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }

    fn new_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, _: wl_output::WlOutput) {
        self.sync(qh);
    }

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}

    fn output_destroyed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        output: wl_output::WlOutput,
    ) {
        self.outs.retain(|o| {
            if o.output != output {
                return true;
            }
            if let Some(s) = &o.session {
                s.destroy();
            }
            o.source.destroy();
            false
        });
    }
}

impl SeatHandler for St {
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
        if capability == Capability::Pointer && self.pointer.is_none() {
            let pointer = seat.get_pointer(qh, Inert);
            self.pointer.set(seat, pointer);
            self.sync(qh);
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        // Another seat losing its pointer leaves ours (and its sessions) alone.
        if capability == Capability::Pointer
            && let Some(p) = self.pointer.release_from(&seat)
        {
            self.drop_sessions();
            p.release();
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl ProvidesRegistryState for St {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }

    sctk::registry_handlers![OutputState, SeatState];
}

sctk::delegate_registry!(St);
sctk::delegate_dispatch2!(St);

#[cfg(test)]
mod tests {
    use super::super::wait::tests::{Watched, wait_for};
    use super::*;
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// Parked, only the socket wakes the thread, and a stream of events no more often than `HOLD`.
    #[test]
    fn parked_it_wakes_for_the_socket_and_not_for_every_event() {
        let stop = Stop::new().unwrap();
        let feed = Desktop::new(stop.clone());
        let (mut ours, mut theirs) = UnixStream::pair().unwrap();
        ours.set_nonblocking(true).unwrap();
        let reads = Arc::new(AtomicU32::new(0));
        let (f, s, r) = (feed.clone(), stop.clone(), reads.clone());
        let thread = Watched::spawn(move || {
            while !s.stopped() {
                park(&f, &s, ours.as_fd(), Instant::now() + HOLD).unwrap();
                if ours.read(&mut [0u8; 4096]).is_ok() {
                    r.fetch_add(1, Ordering::SeqCst);
                }
            }
        });
        // Past the first hold
        std::thread::sleep(HOLD + Duration::from_millis(100));
        thread.assert_idle_for(HOLD * 6);
        assert_eq!(reads.load(Ordering::SeqCst), 0);

        let t = Instant::now();
        for _ in 0..200 {
            theirs.write_all(b"move").unwrap();
            std::thread::sleep(Duration::from_millis(10));
        }
        wait_for("a read", || reads.load(Ordering::SeqCst) > 0);
        let n = reads.load(Ordering::SeqCst);
        let most = 1 + t.elapsed().as_millis().div_ceil(HOLD.as_millis()) as u32;
        assert!(n <= most, "{n} reads in {:?}", t.elapsed());

        stop.stop();
        thread.assert_ends();
    }

    /// A scene is served at once, also while the socket is left alone.
    #[test]
    fn a_scene_ends_the_park_within_the_hold() {
        let stop = Stop::new().unwrap();
        let feed = Desktop::new(stop.clone());
        let (ours, _theirs) = UnixStream::pair().unwrap();
        let (f, s) = (feed.clone(), stop.clone());
        let held = Instant::now() + Duration::from_secs(3600);
        let thread = Watched::spawn(move || park(&f, &s, ours.as_fd(), held).unwrap());
        thread.assert_idle();
        feed.set_rate(60.0);
        thread.assert_ends();
    }

    #[test]
    fn only_the_owning_seat_takes_the_pointer_back() {
        let mut h: Held<u32, &str> = Held::default();
        assert!(h.is_none());
        h.set(1, "ptr");
        assert_eq!(h.release_from(&2), None, "another seat's removal");
        assert_eq!(h.get(), Some(&"ptr"));
        assert_eq!(h.release_from(&1), Some("ptr"));
        assert!(h.is_none());
    }

    #[test]
    fn maps_a_sessions_position_to_the_desktop() {
        // As measured on a headless Sway 1.12: HEADLESS-1 a 1280×720 mode turned 90° at scale 2
        // (logical 360×640 at 0,0, its pixels 720×1280), HEADLESS-2 800×600 at 360,0, scale 1.
        let turned = ([0.0, 0.0, 360.0, 640.0], (720.0, 1280.0));
        assert_eq!(
            session_to_desktop((200, 100), turned.0, turned.1),
            Some((100.0, 50.0))
        );
        assert_eq!(
            session_to_desktop((20, 1200), turned.0, turned.1),
            Some((10.0, 600.0))
        );
        assert_eq!(
            session_to_desktop((40, 20), [360.0, 0.0, 800.0, 600.0], (800.0, 600.0)),
            Some((400.0, 20.0))
        );
        // Round trip with the runtime's mapping.
        let rect = [-1920.0, 0.0, 1920.0, 1080.0];
        let g = session_to_desktop((960, 540), rect, (3840.0, 2160.0)).unwrap();
        assert_eq!(
            super::super::cursor::desktop_to_output(g, rect, (3840.0, 2160.0)),
            Some((960.0, 540.0))
        );
        assert_eq!(session_to_desktop((1, 1), rect, (0.0, 1.0)), None);
    }
}
