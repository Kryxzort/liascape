//! The cards' moving pictures: one small libmpv core per card in view, playing the item's preview clip (the backend's
//! own, `ClipStore`), else its animated preview, else its still, looped and silent, rendered into the card's texture
//! through the render API on the switcher's own GL context (as `liascape-player`'s sources render: the same
//! `glFenceSync` stub, FLIP_Y = 0, the render context freed with GL current before its core). Each core is made and
//! initialized on an opener thread (`OPENERS` at once: `mpv_create` and `mpv_initialize` take tens of ms); the loop only
//! gives it its render context, its file and its texture, one a frame after the carousel first shows, so neither a
//! dozen shader compiles nor a core's start hold up the open or a frame. Ones out of view a while close in two steps
//! (`Tiles::retire`): the core is told to stop and its render context freed only once the core is idle, so the free never
//! waits on the core's thread; then the core goes to the player's reaper thread (`mpv_terminate_destroy` can take tens
//! of ms).

use std::collections::VecDeque;
use std::ffi::c_void;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use liascape_player::mpv::ffi::mpv_event_id::MPV_EVENT_IDLE;
use liascape_player::mpv::{EndReason, Event, Handle, RenderContext};
use liascape_player::sources::mpv::{CLIPBOARD_OFF, SCRIPT_TRIMS, get_proc_address, on_wake, reset_gl, set_optional};

use crate::render::{Target, delete_target, target};

/// Cores kept open at most (the 7 in view and the next few either side), the ones still being made and the ones letting
/// go of their render context (`Dying`) included.
const KEEP: usize = 12;
/// How long a stopped core may take to go idle before its render context is freed anyway (a free then waits on it).
/// The close waits for `MPV_EVENT_IDLE`, which libmpv still sends after `stop` though it is deprecated; should a libmpv
/// stop sending it, this limit is the fallback, and every close costs the slow free again (`scripts/test-switcher.sh`
/// "previews' closes" then fails).
const DYING_LIMIT: Duration = Duration::from_secs(2);
/// Opener threads, and cores asked of them at once: a scroll that lands names a few new cards, and a long queue would
/// make cores for cards already scrolled past.
const OPENERS: usize = 2;

pub struct Tile {
    pub item: usize,
    files: Vec<String>,
    at: usize,
    /// The opener job making its core; `None` once the core is here (or it failed).
    job: Option<u64>,
    core: Option<Handle>,
    /// Its core was made on the loop's thread (the trace's `made_on_loop`: never, Guard: scripts/test-switcher.sh § drive
    /// "as a fast scroll lands").
    made_on_loop: bool,
    ctx: Option<RenderContext>,
    pub target: Option<Target>,
    /// When its first frame was drawn (ms on the switcher's clock): the picture fades in from there.
    pub shown_at: Option<f64>,
    /// No file of its chain plays: the card keeps its plain fill.
    pub failed: bool,
    used: u64,
}

impl Tile {
    fn new(item: usize, files: Vec<String>, used: u64) -> Tile {
        Tile {
            item,
            files,
            at: 0,
            job: None,
            core: None,
            made_on_loop: false,
            ctx: None,
            target: None,
            shown_at: None,
            failed: false,
            used,
        }
    }

    /// Its core is made and waits for its render context.
    fn unstarted(&self) -> bool {
        self.core.is_some() && self.ctx.is_none() && !self.failed
    }
}

/// A closed card's core, told to stop, and its render context, freed once the core is idle (`Tiles::retire`).
struct Dying {
    core: Handle,
    ctx: RenderContext,
    target: Option<Target>,
    since: Instant,
}

/// A core made on an opener thread, on its way to the loop, and whether that thread was the loop's after all.
struct Made(Handle, bool);

// SAFETY: libmpv's client API is thread-safe (client.h); the opener never touches a handle again once it has sent it,
// and no render context exists for it yet (that is made on the loop, the GL thread).
unsafe impl Send for Made {}

type Answer = (u64, Result<Made, String>);

/// What the previews cost the loop since the last frame, by part (ms; the trace's `frame` fields of the same names).
#[derive(Default, Clone, Copy)]
pub struct Cost {
    /// `Tiles::pump`, all of it.
    pub pump_ms: f64,
    /// Frames rendered (`mpv_render_context_render`), and how long they took; a render context's first one apart.
    pub renders: usize,
    pub render_ms: f64,
    pub first_ms: f64,
    /// Render contexts freed (`mpv_render_context_free`), and how long they took.
    pub frees: usize,
    pub free_ms: f64,
    /// Textures made and deleted for the cards (`render::target`, `delete_target`).
    pub target_ms: f64,
}

fn ms_since(t0: Instant) -> f64 {
    t0.elapsed().as_secs_f64() * 1000.0
}

/// The jobs waiting for an opener, by id.
type Queue = Arc<(Mutex<VecDeque<u64>>, Condvar)>;

pub struct Tiles {
    tiles: Vec<Tile>,
    /// Closed cards whose render context waits for its core to go idle.
    dying: Vec<Dying>,
    wake: OwnedFd,
    size: (u32, u32),
    tick: u64,
    queue: Queue,
    tx: mpsc::Sender<Answer>,
    rx: mpsc::Receiver<Answer>,
    /// Opener threads running: `None` until the first `ask` starts them.
    openers: Option<usize>,
    /// Spawn no opener thread (a test's stand-in for a system that refuses threads).
    #[cfg(test)]
    no_threads: bool,
    next_job: u64,
    /// Jobs queued or being made (their answers not in yet).
    in_flight: usize,
    /// How long the last `want` spent on the loop starting a preview (ms; the trace's `open_ms`).
    pub open_ms: f64,
    /// Previews the last `want` started (the trace's `opened`).
    pub opened: usize,
    /// Of those, the ones whose core was made on the loop's thread (the trace's `made_on_loop`).
    pub made_on_loop: usize,
    /// The previews' cost by part since the caller last took it (`take_cost`).
    cost: Cost,
    loop_thread: ThreadId,
}

impl Tiles {
    pub fn new() -> Result<Tiles, String> {
        let fd = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) };
        if fd < 0 {
            return Err(format!("eventfd: {}", std::io::Error::last_os_error()));
        }
        let (tx, rx) = mpsc::channel();
        Ok(Tiles {
            tiles: Vec::new(),
            dying: Vec::new(),
            wake: unsafe { OwnedFd::from_raw_fd(fd) },
            size: (16, 9),
            tick: 0,
            queue: Arc::new((Mutex::new(VecDeque::new()), Condvar::new())),
            tx,
            rx,
            openers: None,
            #[cfg(test)]
            no_threads: false,
            next_job: 0,
            in_flight: 0,
            open_ms: 0.0,
            opened: 0,
            made_on_loop: 0,
            cost: Cost::default(),
            loop_thread: std::thread::current().id(),
        })
    }

    /// The previews' cost by part since the last call.
    pub fn take_cost(&mut self) -> Cost {
        std::mem::take(&mut self.cost)
    }

    /// A second fd on the same eventfd, for the loop to wait on.
    pub fn wake_dup(&self) -> Result<OwnedFd, String> {
        self.wake.try_clone().map_err(|e| format!("dup: {e}"))
    }

    pub fn drain_wake(&self) {
        let mut v = 0u64;
        unsafe { libc::read(self.wake.as_raw_fd(), &mut v as *mut u64 as *mut c_void, 8) };
    }

    pub fn get(&self, item: usize) -> Option<&Tile> {
        self.tiles.iter().find(|t| t.item == item)
    }

    /// The cores open, being made or letting go of their render context (the trace's `cores`: the grid keeps one).
    pub fn count(&self) -> usize {
        self.tiles.len() + self.dying.len()
    }

    /// A core made for one of `wanted` waits for a frame to start it: the loop keeps drawing until it has. One made for a
    /// card no longer wanted (scrolled past, hidden by a search) waits without a frame: `want` starts only wanted ones,
    /// so counting it would keep the loop drawing for ever (Guard: scripts/test-switcher.sh § drive "a search with no
    /// match while previews are made").
    pub fn unstarted(&self, wanted: &[(usize, Vec<String>)]) -> bool {
        self.tiles
            .iter()
            .any(|t| t.unstarted() && wanted.iter().any(|(i, _)| *i == t.item))
    }

    /// Whether a wanted card's first frame came less than `ms` ago (its picture is still fading in: frames must keep
    /// coming). A clip's own next frames would bring them, a still picture sends no other. Guard:
    /// tests::a_still_preview_that_just_showed_keeps_frames_coming
    pub fn fading(&self, now: f64, ms: f64) -> bool {
        self.tiles
            .iter()
            .any(|t| t.used == self.tick && t.shown_at.is_some_and(|at| now - at < ms))
    }

    /// Cards whose core is being made or waits for its start (the trace's `waiting`).
    pub fn waiting(&self) -> usize {
        self.tiles.iter().filter(|t| t.job.is_some() || t.unstarted()).count()
    }

    /// Close one core the last `want` didn't name (the grid plays only its picked card live; one a frame, as they open,
    /// so leaving the strip never closes a dozen render contexts in one frame). Whether one closed.
    pub fn close_unwanted(&mut self, gl: &glow::Context) -> bool {
        let Some(at) = self.tiles.iter().position(|t| t.used != self.tick) else {
            return false;
        };
        self.close_at(gl, at);
        true
    }

    /// Cards are drawn from textures this size (px; the centre card's): a change re-renders each one's frame.
    pub fn set_size(&mut self, gl: &glow::Context, w: u32, h: u32) {
        let (w, h) = (w.max(16), h.max(9));
        if (w, h) == self.size {
            return;
        }
        self.size = (w, h);
        for t in &mut self.tiles {
            let t0 = Instant::now();
            if let Some(old) = t.target.take() {
                delete_target(gl, old);
            }
            if t.ctx.is_some() {
                t.target = target(gl, w, h).ok().inspect(|tg| mip(gl, tg));
                self.cost.target_ms += ms_since(t0);
                // the current frame again, at the new size (a still never sends another)
                render(gl, t, self.size, &mut self.cost);
            } else {
                self.cost.target_ms += ms_since(t0);
            }
        }
    }

    /// Start one made core among `wanted` (items, nearest first: its render context, its file, its texture) and ask an
    /// opener for a core for the first of `wanted` that has none, keeping `KEEP` at most (those longest out of
    /// `wanted` close first). The caller calls it once a frame. `may_open` false (the strip still moving,
    /// `anim::SCROLL_REST_MS`) only keeps the wanted ones from closing.
    pub fn want(&mut self, gl: &glow::Context, wanted: &[(usize, Vec<String>)], may_open: bool) {
        self.tick += 1;
        self.open_ms = 0.0;
        self.opened = 0;
        self.made_on_loop = 0;
        self.free_idle(gl);
        for (item, _) in wanted {
            if let Some(t) = self.tiles.iter_mut().find(|t| t.item == *item) {
                t.used = self.tick;
            }
        }
        if !may_open {
            return;
        }
        // nearest first: the order of `wanted`
        let ready = wanted
            .iter()
            .find_map(|(item, _)| self.tiles.iter().position(|t| t.item == *item && t.unstarted()));
        if let Some(at) = ready {
            let t0 = Instant::now();
            let t = &mut self.tiles[at];
            let started = start(gl, t, self.wake.as_raw_fd(), self.size, &mut self.cost);
            if let Err(e) = &started {
                eprintln!("liascape-switcher: a preview won't play: {e}");
                // what it opened goes as a closed tile's does: the core on the reaper, never torn down on the loop
                release(gl, t, &mut self.cost);
                t.failed = true;
            }
            // a failed start's time counts, the preview doesn't
            self.open_ms = t0.elapsed().as_secs_f64() * 1000.0;
            self.opened = usize::from(started.is_ok());
            self.made_on_loop = usize::from(started.is_ok() && self.tiles[at].made_on_loop);
        }
        if self.in_flight >= OPENERS {
            return;
        }
        let Some((item, files)) = wanted.iter().find(|(i, f)| !f.is_empty() && self.get(*i).is_none()) else {
            return;
        };
        while self.count() >= KEEP {
            let Some(old) = self
                .tiles
                .iter()
                .enumerate()
                .min_by_key(|(_, t)| t.used)
                .map(|(i, _)| i)
            else {
                return; // every slot lets go of a render context: the new core is asked once one has
            };
            if self.tiles[old].used == self.tick {
                return; // all wanted now
            }
            let retiring = self.tiles[old].ctx.is_some();
            self.close_at(gl, old);
            if retiring {
                // its slot frees once its core is idle (`free_idle`); one retires a frame
                return;
            }
        }
        let mut t = Tile::new(*item, files.clone(), self.tick);
        t.job = Some(self.ask());
        self.tiles.push(t);
    }

    /// Queue a core's making for an opener (started on first use): its job id. With no opener thread at all the core is
    /// made here, on the loop (the trace's `made_on_loop`), and answered as an opener's would be: a queued job no thread
    /// takes would keep the loop drawing for it for ever (`more_tiles`). Guard: tests::with_no_opener_thread_a_core_is_still_made.
    fn ask(&mut self) -> u64 {
        let (wake, loop_thread) = (self.wake.as_raw_fd(), self.loop_thread);
        if self.openers.is_none() {
            let mut running = 0;
            for n in 0..OPENERS {
                let (queue, tx) = (self.queue.clone(), self.tx.clone());
                #[cfg(test)]
                if self.no_threads {
                    continue;
                }
                match std::thread::Builder::new()
                    .name(format!("sw-open-{n}"))
                    .spawn(move || make_cores(&queue, &tx, wake, loop_thread))
                {
                    Ok(_) => running += 1,
                    Err(e) => eprintln!("liascape-switcher: no opener thread: {e}"),
                }
            }
            self.openers = Some(running);
        }
        let openers = self.openers.unwrap_or(0);
        self.next_job += 1;
        self.in_flight += 1;
        if openers == 0 {
            let made = make_core(wake).map(|core| Made(core, true));
            let _ = self.tx.send((self.next_job, made));
            // SAFETY: as the cores' wakeup callback (`make_core`): the eventfd outlives the switcher's threads
            unsafe { on_wake(wake as usize as *mut c_void) };
            return self.next_job;
        }
        let (lock, cv) = &*self.queue;
        lock.lock().unwrap_or_else(|e| e.into_inner()).push_back(self.next_job);
        cv.notify_one();
        self.next_job
    }

    /// Close the tile at `at`: a job still queued for it is taken back; one being made is let go when its answer comes
    /// (`pump`).
    fn close_at(&mut self, gl: &glow::Context, at: usize) {
        let t = self.tiles.swap_remove(at);
        if let Some(job) = t.job {
            let mut q = self.queue.0.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(i) = q.iter().position(|j| *j == job) {
                q.remove(i);
                self.in_flight -= 1;
            }
        }
        retire(gl, t, &mut self.dying, &mut self.cost);
    }

    /// Free the render contexts of the closed cards whose core has gone idle (or never did within `DYING_LIMIT`), each
    /// with GL current and before its core, which then goes to the reaper. Whether one was freed.
    fn free_idle(&mut self, gl: &glow::Context) -> bool {
        let mut freed = false;
        let mut i = 0;
        while i < self.dying.len() {
            let d = &self.dying[i];
            let mut idle = false;
            loop {
                match d.core.wait_event(0.0) {
                    Event::None => break,
                    Event::Other(id) if id == MPV_EVENT_IDLE => idle = true,
                    _ => {}
                }
            }
            // serve the render thread's queue (the VO's and the decoder's last calls) while the core lets go
            let _ = d.ctx.frame_pending();
            if !idle && d.since.elapsed() < DYING_LIMIT {
                i += 1;
                continue;
            }
            let d = self.dying.swap_remove(i);
            let t0 = Instant::now();
            drop(d.ctx);
            reset_gl(gl);
            self.cost.frees += 1;
            self.cost.free_ms += ms_since(t0);
            if let Some(tg) = d.target {
                let t0 = Instant::now();
                delete_target(gl, tg);
                self.cost.target_ms += ms_since(t0);
            }
            unsafe { d.core.set_wakeup_callback(None, std::ptr::null_mut()) };
            liascape_player::sources::reaper::reap(d.core);
            freed = true;
        }
        freed
    }

    /// After a wake: the openers' cores taken in (one whose card is gone goes to the reaper; it has no render context, so
    /// nothing of it touches GL), each core's events (a file that failed moves to the next of its chain), each new frame
    /// rendered. Whether a card the last `want` named changed (a core made for one counts: the next frame starts it);
    /// one it didn't name isn't drawn, so its frames never cost the loop a frame (Guard: scripts/test-switcher.sh § drive
    /// "a search with no match while previews are made").
    pub fn pump(&mut self, gl: &glow::Context, now_ms: f64) -> bool {
        let t0 = Instant::now();
        let changed = self.pump_inner(gl, now_ms);
        self.cost.pump_ms += ms_since(t0);
        changed
    }

    fn pump_inner(&mut self, gl: &glow::Context, now_ms: f64) -> bool {
        // a slot freed: the next frame asks for a core for a card that has none
        let mut changed = self.free_idle(gl);
        let tick = self.tick;
        while let Ok((job, made)) = self.rx.try_recv() {
            self.in_flight = self.in_flight.saturating_sub(1);
            match (self.tiles.iter_mut().find(|t| t.job == Some(job)), made) {
                (Some(t), Ok(Made(core, on_loop))) => {
                    t.job = None;
                    t.core = Some(core);
                    t.made_on_loop = on_loop;
                    changed |= t.used == tick;
                }
                (Some(t), Err(e)) => {
                    eprintln!("liascape-switcher: a preview won't play: {e}");
                    t.job = None;
                    t.failed = true;
                }
                (None, Ok(Made(core, _))) => {
                    unsafe { core.set_wakeup_callback(None, std::ptr::null_mut()) };
                    liascape_player::sources::reaper::reap(core);
                }
                (None, Err(_)) => {}
            }
        }
        let size = self.size;
        let (cost, dying) = (&mut self.cost, &mut self.dying);
        for t in &mut self.tiles {
            let (mut next, mut idle) = (false, false);
            if let (Some(core), Some(_)) = (&t.core, &t.ctx) {
                loop {
                    match core.wait_event(0.0) {
                        Event::None => break,
                        Event::Other(id) if id == MPV_EVENT_IDLE => idle = true,
                        Event::EndFile {
                            reason: EndReason::Error,
                            ..
                        } => next = true,
                        // a `loadfile` mpv refused outright
                        Event::CommandReply { error, .. } if error < 0 => next = true,
                        _ => {}
                    }
                }
            }
            if next {
                t.at += 1;
                if t.at < t.files.len()
                    && let Some(core) = &t.core
                    && core.command_async(0, &["loadfile", &t.files[t.at]]).is_ok()
                {
                    continue;
                }
                let mut gone = Tile::new(t.item, Vec::new(), t.used);
                gone.failed = true;
                let doomed = std::mem::replace(t, gone);
                if idle {
                    // it has let go of its picture already: its free waits on nothing
                    close(gl, doomed, cost);
                } else {
                    retire(gl, doomed, dying, cost);
                }
                changed |= t.used == tick;
                continue;
            }
            if t.ctx.as_ref().is_some_and(|c| c.frame_pending()) && render(gl, t, size, cost) {
                if t.shown_at.is_none() {
                    t.shown_at = Some(now_ms);
                }
                changed |= t.used == tick;
            }
        }
        changed
    }
}

/// An opener thread: makes a core for each job, in turn, and hands it to the loop (waking it) until the switcher ends.
fn make_cores(queue: &Queue, tx: &mpsc::Sender<Answer>, wake: i32, loop_thread: ThreadId) {
    loop {
        let job = {
            let (lock, cv) = &**queue;
            let mut q = lock.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(job) = q.pop_front() {
                    break job;
                }
                q = cv.wait(q).unwrap_or_else(|e| e.into_inner());
            }
        };
        let on_loop = std::thread::current().id() == loop_thread;
        if tx.send((job, make_core(wake).map(|core| Made(core, on_loop)))).is_err() {
            return;
        }
        // SAFETY: as the cores' wakeup callback (`make_core`): the eventfd outlives the switcher's threads
        unsafe { on_wake(wake as usize as *mut c_void) };
    }
}

/// `mpv_create`, the options, `mpv_initialize` and the wakeup callback: all of a core that needs no GL context. Its
/// file loads only once its render context exists (`start`): vo_libmpv gives up on a core with none.
fn make_core(wake: i32) -> Result<Handle, String> {
    let core = Handle::create().map_err(|e| e.to_string())?;
    let vd_threads = "2";
    for (k, v) in [
        ("vo", "libmpv"),
        ("config", "no"),
        ("terminal", "no"),
        ("idle", "yes"),
        ("keep-open", "yes"),
        ("keep-open-pause", "no"),
        ("loop-file", "inf"),
        ("image-display-duration", "inf"),
        // cover the card: keep the aspect and crop what overflows
        ("keepaspect", "yes"),
        ("panscan", "1.0"),
        ("aid", "no"),
        ("ao", "null"),
        ("hwdec", "no"),
        ("gpu-hwdec-interop", "no"),
        // required by the glFenceSync stub (liascape_player::sources::mpv's `stub_fence_sync`)
        ("opengl-pbo", "no"),
        ("dither", "ordered"),
        ("osd-level", "0"),
        ("input-default-bindings", "no"),
        ("vd-lavc-threads", vd_threads),
        ("demuxer-max-bytes", "8MiB"),
        ("demuxer-max-back-bytes", "1MiB"),
    ] {
        core.set_option(k, v).map_err(|e| format!("{k}: {e}"))?;
    }
    set_optional(&core, &SCRIPT_TRIMS);
    set_optional(&core, &CLIPBOARD_OFF);
    core.initialize().map_err(|e| e.to_string())?;
    // SAFETY: the eventfd outlives every core (Tiles owns it and the process ends without dropping it, `main.rs` `run`);
    // a core whose card went before it came is let go with the callback cleared (`Tiles::pump`)
    unsafe { core.set_wakeup_callback(Some(on_wake), wake as usize as *mut c_void) };
    Ok(core)
}

/// Give `t`'s made core its render context, its file and its target, each kept in `t` as soon as it exists, so a failure
/// part-way leaves them for `release`.
fn start(gl: &glow::Context, t: &mut Tile, wake: i32, size: (u32, u32), cost: &mut Cost) -> Result<(), String> {
    let Some(core) = &t.core else {
        return Err("no core".into());
    };
    // SAFETY: the switcher's one GL context is current on this (its only GL) thread; the context drops before the
    // core (`close`) with it current
    let ctx = unsafe { RenderContext::create(core, get_proc_address) }.map_err(|e| e.to_string())?;
    unsafe { ctx.set_update_callback(Some(on_wake), wake as usize as *mut c_void) };
    t.ctx = Some(ctx);
    reset_gl(gl);
    // asynchronous: a synchronous command waits for the core's thread, and so would the loop (`pump` takes a file that
    // won't play from its `EndFile` error or the command's refusal)
    core.command_async(0, &["loadfile", &t.files[0]])
        .map_err(|e| e.to_string())?;
    let t0 = Instant::now();
    let made = target(gl, size.0, size.1).inspect(|tg| mip(gl, tg));
    cost.target_ms += ms_since(t0);
    t.target = Some(made?);
    Ok(())
}

/// A preview's picture is drawn smaller than it is made (the strip's side cards, the grid's picked card): sampled from
/// its mip levels, made again after each frame, it stays sharp without shimmering; never a second render at another
/// size, whose first frame costs the loop tens of ms. Guard: scripts/test-switcher.sh § drive "grid frames"
fn mip(gl: &glow::Context, tg: &Target) {
    use glow::HasContext;
    unsafe {
        gl.bind_texture(glow::TEXTURE_2D, Some(tg.tex.id));
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR_MIPMAP_LINEAR as i32);
        gl.generate_mipmap(glow::TEXTURE_2D);
        gl.bind_texture(glow::TEXTURE_2D, None);
    }
}

/// Render `t`'s pending frame into its target: whether it drew.
fn render(gl: &glow::Context, t: &mut Tile, size: (u32, u32), cost: &mut Cost) -> bool {
    let (Some(ctx), Some(tg)) = (&t.ctx, &t.target) else {
        return false;
    };
    let t0 = Instant::now();
    let res = unsafe { ctx.render(tg.fbo.0.get(), size.0, size.1, glow::RGBA8, false) };
    reset_gl(gl);
    if res.is_ok() {
        mip(gl, tg);
    }
    let took = ms_since(t0);
    cost.renders += 1;
    cost.render_ms += took;
    if t.shown_at.is_none() {
        cost.first_ms += took;
    }
    res.is_ok()
}

fn close(gl: &glow::Context, mut t: Tile, cost: &mut Cost) {
    release(gl, &mut t, cost);
}

/// Close `t`: a started one's core is told to stop and its render context kept in `dying` until the core is idle
/// (`Tiles::free_idle`): `mpv_render_context_free` with the VO still up waits on the core's thread until it has torn
/// the VO down, tens of ms of the loop. Anything else goes at once (`release`). Guard: scripts/test-switcher.sh § drive
/// "previews' closes".
fn retire(gl: &glow::Context, mut t: Tile, dying: &mut Vec<Dying>, cost: &mut Cost) {
    if let Some(core) = &t.core {
        // what it said before the stop: an `Idle` from before can't tell the stop's
        while !matches!(core.wait_event(0.0), Event::None) {}
    }
    if t.ctx.is_some()
        && let Some(core) = &t.core
        && core.command_async(0, &["stop"]).is_ok()
        && let (Some(ctx), Some(core)) = (t.ctx.take(), t.core.take())
    {
        dying.push(Dying {
            core,
            ctx,
            target: t.target.take(),
            since: Instant::now(),
        });
        return;
    }
    release(gl, &mut t, cost);
}

/// Let go of what `t` holds: the render context first, with GL current (it frees GL objects), then the core off this
/// thread (`mpv_terminate_destroy` can take tens of ms).
fn release(gl: &glow::Context, t: &mut Tile, cost: &mut Cost) {
    if let Some(core) = &t.core {
        unsafe { core.set_wakeup_callback(None, std::ptr::null_mut()) };
    }
    if let Some(ctx) = t.ctx.take() {
        let t0 = Instant::now();
        drop(ctx);
        reset_gl(gl);
        cost.frees += 1;
        cost.free_ms += ms_since(t0);
    }
    if let Some(tg) = t.target.take() {
        let t0 = Instant::now();
        delete_target(gl, tg);
        cost.target_ms += ms_since(t0);
    }
    if let Some(core) = t.core.take() {
        liascape_player::sources::reaper::reap(core);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_still_preview_that_just_showed_keeps_frames_coming() {
        // a picture wallpaper's (or a scene's) only preview is a still: one frame, so nothing else asks for the frames
        // its fade needs
        let mut tiles = Tiles::new().unwrap();
        tiles.tick = 1;
        let mut t = Tile::new(0, vec!["/a.png".into()], 1);
        t.shown_at = Some(1000.0);
        tiles.tiles.push(t);
        assert!(tiles.fading(1000.0, 180.0) && tiles.fading(1179.0, 180.0));
        assert!(!tiles.fading(1180.0, 180.0), "faded in: the loop rests");
        // scrolled past: not drawn, so its fade asks for nothing
        tiles.tick = 2;
        assert!(!tiles.fading(1010.0, 180.0));
    }

    #[test]
    fn with_no_opener_thread_a_core_is_still_made() {
        let mut tiles = Tiles::new().unwrap();
        tiles.no_threads = true;
        let job = tiles.ask();
        assert_eq!(tiles.openers, Some(0));
        let (answered, made) = tiles
            .rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("a job no opener takes is never answered");
        assert_eq!(answered, job);
        let Made(core, on_loop) = made.expect("a core made on the loop");
        assert!(on_loop, "named as made on the loop");
        unsafe { core.set_wakeup_callback(None, std::ptr::null_mut()) };
        liascape_player::sources::reaper::reap(core);
    }
}
