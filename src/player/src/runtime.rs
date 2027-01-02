//! The running player (spec §4.1/§4.2): one calloop loop that owns the graph, the
//! animator, the clock, the live sources, the transition recipe, the compositor and the
//! outputs, and serves the command API (`api/`). `liascape-player serve` is [`serve`].
//!
//! **Loop sources.** The listening socket + one edge-triggered source per client
//! (`api::server`), one level-triggered source per mpv wake eventfd (a `dup` of the
//! source's own fd, so dropping a source never leaves a dangling registration), a ping for
//! log events from other threads, a signalfd (SIGINT/SIGTERM → clean quit), — real
//! clock only — a timer at the max output refresh, and on Wayland the connection's fd
//! (`calloop-wayland-source`; frame callbacks, hotplug, configures, pointer).
//!
//! **Presenting.** Headless outputs compose on every tick. Wayland outputs are *paced*
//! (`OutputBackend::paced`): after every dispatch (and at the end of a tick) each output
//! that can take a frame (its last frame callback arrived) is composed + presented only if
//! its picture changed or something animates (`crate::redraw`) — else it stays idle.
//!
//! **Who runs what.** The timer tick is the one place animation and the recipes
//! advance: `Animator::tick` → `Graph::set` → `drain_changes` → `SourceHost::sync` →
//! `SourceHost::update` → `Transitions::tick` (with every source event since the last
//! tick) → compose + present every output — the same order as
//! `tests/common/harness.rs`. An mpv wake only syncs + updates the sources (textures,
//! events); ticking on wakes would self-sustain (every gain push's reply wakes the fd).
//!
//! **Stepped clock.** No timer: `step {ms}` advances the `SteppedClock`, runs the
//! animator + `sync`, seeks every video source to its own virtual media time (paused,
//! `seek <t> absolute exact`), waits (≤ [`STEP_TIMEOUT`], without blocking the loop) until
//! each one's frame is the texture, then runs the rest of the tick and replies — the same
//! command script always produces the same captures.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::os::fd::{FromRawFd, OwnedFd, RawFd};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use calloop::generic::Generic;
use calloop::timer::{TimeoutAction, Timer};
use calloop::{EventLoop, Interest, LoopHandle, Mode, PostAction, RegistrationToken};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::anim::{AnimUnit, Animation, Animator, Curve, PropPath};
use crate::api::server::{ClientFd, EventTap, Server};
use crate::api::{handlers, proto};
use crate::audio::Audio;
use crate::clock::{Clock, MonoClock, SteppedClock};
use crate::gfx::{Catalogue, Composer, Gfx};
use crate::graph::{ApiError, Graph, NodeKind, PropValue};
use crate::headless::{Headless, OutputBackend, OutputChange, OutputInfo};
use crate::log::{self, CorrId, Level};
use crate::onset::{self, ONSET_TIMEOUT, Onsets, PendingOnset};
use crate::probe::dropout::{self, GainHistory, PendingWindows};
use crate::probe::frames::FrameStats;
use crate::recipes::program::{ProgCfg, ProgramAction, Programs, Reason, SetState, VramNext};
use crate::recipes::transition::{ANTICLICK, AUDIO_SETTLE_TAIL, Align};
use crate::recipes::{TransitionEventKind, Transitions};
use crate::redraw::{self, Redraw};
use crate::screen_memory::{self, IDENTITY, Shown, forget_shown, remember_span};
use crate::snapshot::{self, Snapshot};
use crate::sources::{SourceEvent, SourceHost, StepStatus, reaper};
use crate::supervise::{self, RestartInfo};
use crate::units::{SILENT_DB, db_to_lin, lin_to_db};

/// The longest a `step` waits for every video source's frame.
pub const STEP_TIMEOUT: Duration = Duration::from_secs(2);
/// How long `quit` waits for the mpv reaper to destroy the last cores.
pub const REAPER_WAIT: Duration = Duration::from_secs(2);
/// Anti-click ramp used by `stop`/`quit` before sources are destroyed (invariant #4).
const STOP_RAMP: Duration = Duration::from_millis(30);
/// `serve`'s bounded wait (from the bus thread's start, after the bind and the compositor
/// connection) for the audio bus's first session before the loop runs (an unbounded wait
/// on a cold boot answers nothing and fails the backend's probe). Long enough that a normal start opens its sources straight
/// onto the bus — its setup measured ~0.2 s and runs beside EGL and the catalogue —,
/// short enough that a boot whose PipeWire/WirePlumber isn't ready yet delays the first
/// answer by at most this — under the backend's 1 s spawn probe (`LiascapePlayerClient.
/// Reachable`'s `hello`, whose timeout opens its 3 s stall breaker: what failed the cold
/// boot's restore). A bus that comes up later moves the sources onto it.
pub const BUS_STARTUP_WAIT: Duration = Duration::from_millis(500);
/// The fast gain-only timer's period — independent of the output
/// refresh (which can be a single 60 Hz monitor), this is what turns a ≤ 30 ms
/// anti-click ramp (invariant #4) into a genuinely smooth push sequence in the real
/// audio output instead of the 1–2 `Animator::tick` evaluations a 60 Hz main tick alone
/// gives it (measured at the main tick alone: held steps then an abrupt final jump, 5–7 ms
/// `micro_gaps`). See `docs/player/modules/runtime.md` § The fast gain timer.
const GAIN_TICK_PERIOD: Duration = Duration::from_millis(1);
/// How many recent fast-timer gain pushes the `loop` probe keeps — a test/
/// diagnostic hook for counting or inspecting real pushes within a ramp without logging
/// one event per 1 kHz tick (which would allocate a JSON object even below the log
/// level threshold, exactly the per-tick cost this timer must keep bounded).
const GAIN_PUSH_HISTORY: usize = 256;
/// How often a `capture`'s GPU readback is polled while it is in flight.
const CAPTURE_POLL: Duration = Duration::from_millis(1);
/// Steps that may wait behind the running one (one per client at most, by the FIFO).
pub const STEP_QUEUE_MAX: usize = 64;
/// Repeated warnings (same key) are logged at most this often (`warn_limited`).
const WARN_EVERY: Duration = Duration::from_secs(5);
/// Tick durations the `loop` probe keeps.
const TICK_HISTORY: usize = 64;

/// A synchronous loop stretch at least this long is logged (`loop.long_busy`, debug).
const LONG_BUSY: Duration = Duration::from_millis(50);
/// How long a restored layer waits for its source's picture (`Runtime::show_pending`): a
/// switch's B gets as long (`READY_TIMEOUT`, `LOADING_READY_TIMEOUT` while a scene's worker
/// reports its load). `LIASCAPE_PLAYER_TEST_PENDING_TIMEOUT_MS` replaces both (tests).
fn pending_timeout(loading: bool) -> Duration {
    static TEST: std::sync::OnceLock<Option<Duration>> = std::sync::OnceLock::new();
    let test = TEST.get_or_init(|| {
        std::env::var("LIASCAPE_PLAYER_TEST_PENDING_TIMEOUT_MS")
            .ok()
            .and_then(|v| v.parse().ok())
            .map(Duration::from_millis)
    });
    test.unwrap_or(if loading {
        crate::recipes::transition::LOADING_READY_TIMEOUT
    } else {
        crate::recipes::transition::READY_TIMEOUT
    })
}

/// How long after the restore a wallpaper `--switch-follows` left unopened stays so (`Skipped`): with
/// nothing on its screen by then (no switch came, its file is slow, a scene loads) it opens and
/// shows until the switch's does. Counted once, from the restore: no switch moves it.
/// `LIASCAPE_PLAYER_TEST_SWITCH_WAIT_MS` replaces it (tests).
fn switch_wait() -> Duration {
    static TEST: std::sync::OnceLock<Option<Duration>> = std::sync::OnceLock::new();
    TEST.get_or_init(|| {
        std::env::var("LIASCAPE_PLAYER_TEST_SWITCH_WAIT_MS")
            .ok()
            .and_then(|v| v.parse().ok())
            .map(Duration::from_millis)
    })
    .unwrap_or(Duration::from_secs(1))
}

/// An output in `Runtime::awaiting_switch`.
struct AwaitingSwitch {
    /// The source it showed when it was regrouped.
    shown: String,
    /// The switch reached it: from then on it waits for that switch, not until `until`.
    asked: bool,
    until: Instant,
}

/// The corr of a restored source's pending fade-in (`Runtime::fade_in`).
const RESTORE_FADE: &str = "restore-fade";

/// `--clock`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClockMode {
    Real,
    Stepped,
}

/// What `liascape-player serve` was asked to run.
#[derive(Debug, Clone)]
pub struct ServeOpts {
    /// The virtual outputs (`--outputs`), headless only.
    pub outputs: Vec<OutputInfo>,
    pub clock: ClockMode,
    /// mpv `ao` for every source (`--ao null` in tests); `None` = mpv's default
    /// for liascape-player (`pipewire`).
    pub ao: Option<String>,
    pub socket: PathBuf,
    /// The socket's directory is ours to `chmod 0700` even if it exists (the default
    /// `$XDG_RUNTIME_DIR/liascape`); `false` for `--socket`/`LIASCAPE_PLAYER_SOCKET`.
    pub own_socket_dir: bool,
    pub state_dir: PathBuf,
    pub log_level: Level,
    /// Real outputs: one layer-shell surface per `wl_output` (`crate::wl`); `false` =
    /// headless virtual outputs from [`outputs`](Self::outputs).
    pub wayland: bool,
    /// `--restore`: recreate what `<state>/snapshot.json` saved (`crate::snapshot`).
    pub restore: bool,
    /// `--session-start` (with `--restore`; a boot / `liascape restore`, never a crash
    /// restart — the supervisor gives it to its first child only): each restored program
    /// starts per its `start_mode` (`docs/player/modules/programs.md` § Playlist start and resume points) instead of where it was.
    pub session_start: bool,
    /// `--switch-follows <outputs>` (with `--restore`; the supervisor gives it to its first child
    /// only): the caller switches these outputs at once, so what they showed is restored but not
    /// opened ([`Skipped`]).
    pub switch_follows: Option<String>,
    /// Run by the supervisor (`--supervised`, `crate::supervise`): its pid, and why this is
    /// a restart (`--restarted`).
    pub supervised: Option<Supervised>,
    /// Headless only: `--redraw-policy content` (present only on picture changes, like
    /// Wayland) instead of composing every output every tick.
    pub redraw_content: bool,
    /// `--debug`: starts with `player.debug = true` (the dropout probe's
    /// auto-trigger after every `transition.done`); equivalent to `set player.debug true`
    /// once running.
    pub debug: bool,
    /// `--render-worker on|off` (env `LIASCAPE_PLAYER_RENDER_WORKER`): render mpv sources
    /// on the `lia-render` worker thread (`docs/player/modules/sources.md` § Render worker). Real clock only — the
    /// stepped clock renders on the loop whatever this says.
    pub render_worker: bool,
}

/// Whether the render worker runs when neither `--render-worker` nor
/// `LIASCAPE_PLAYER_RENDER_WORKER` says (`docs/player/modules/sources.md` § Render worker). On by
/// default because, measured against rendering on the loop: the switch loop's warm median max_busy 16.3 → 1.3–3.6 ms, missed frames at 2× content on a
/// 240 Hz output 2.2–3.3 → 1.8–2.5/s, full suite green with it on and off, the UI matrix
/// 682/0 with it on. `off` stays the escape hatch.
pub const RENDER_WORKER_DEFAULT: bool = true;

/// The env knob for the render worker (`on`/`off`); `--render-worker` wins over it.
pub const RENDER_WORKER_ENV: &str = "LIASCAPE_PLAYER_RENDER_WORKER";

/// `on|off` (also `1|0`, `true|false`, `yes|no`).
pub fn parse_on_off(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "on" | "1" | "true" | "yes" => Some(true),
        "off" | "0" | "false" | "no" => Some(false),
        _ => None,
    }
}

/// `--render-worker` (if given), else `LIASCAPE_PLAYER_RENDER_WORKER` (an unparsable value is
/// ignored with a stderr note), else [`RENDER_WORKER_DEFAULT`].
pub fn render_worker_enabled(flag: Option<bool>) -> bool {
    if let Some(f) = flag {
        return f;
    }
    match std::env::var(RENDER_WORKER_ENV) {
        Ok(v) if !v.is_empty() => parse_on_off(&v).unwrap_or_else(|| {
            eprintln!("liascape-player serve: {RENDER_WORKER_ENV}={v:?} ignored (expected on|off)");
            RENDER_WORKER_DEFAULT
        }),
        _ => RENDER_WORKER_DEFAULT,
    }
}

/// This compositor runs under the supervisor.
#[derive(Debug, Clone)]
pub struct Supervised {
    pub pid: u32,
    /// Set when this child replaces one that crashed.
    pub restart: Option<RestartInfo>,
}

/// Why `serve` failed: at startup, never retried by the supervisor — another instance
/// already holds the lock, or the socket/state dir is unusable (exit 1); at startup, but
/// worth retrying — the compositor/EGL genuinely isn't available *yet* (no
/// Wayland compositor running, EGL init failing before a GPU driver/device is ready; exit
/// [`supervise::EXIT_NO_COMPOSITOR`], backed off and eventually given up on by the
/// supervisor, `docs/player/modules/persistence.md` § Supervisor); or while running (the compositor
/// connection was lost: exit [`supervise::EXIT_RUNTIME`] — restarted).
#[derive(Debug)]
pub enum ServeError {
    Startup(String),
    NoCompositor(String),
    Runtime(String),
}

impl ServeError {
    pub fn exit_code(&self) -> u8 {
        match self {
            ServeError::Startup(_) => 1,
            ServeError::NoCompositor(_) => supervise::EXIT_NO_COMPOSITOR,
            ServeError::Runtime(_) => supervise::EXIT_RUNTIME,
        }
    }
}

impl std::fmt::Display for ServeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ServeError::Startup(m) | ServeError::NoCompositor(m) | ServeError::Runtime(m) => {
                f.write_str(m)
            }
        }
    }
}

impl From<String> for ServeError {
    fn from(m: String) -> ServeError {
        ServeError::Startup(m)
    }
}

/// A clock with intervals cut out of the base clock: frozen, it stays where it was; thawed,
/// it carries on from there — never jumps (the same algebra as [`crate::clock::OutputClock`],
/// over a base time passed in).
#[derive(Default)]
struct Excised {
    /// `Some(base time at the freeze)` while frozen.
    frozen_at: Option<Duration>,
    /// Total time excised across every completed freeze.
    offset: Duration,
}

impl Excised {
    fn set_frozen(&mut self, frozen: bool, base: Duration) {
        if frozen {
            self.frozen_at.get_or_insert(base);
        } else if let Some(at) = self.frozen_at.take() {
            self.offset += base.saturating_sub(at);
        }
    }

    fn now(&self, base: Duration) -> Duration {
        self.frozen_at.unwrap_or(base).saturating_sub(self.offset)
    }
}

enum ClockKind {
    Real(MonoClock),
    Stepped(SteppedClock),
}

impl ClockKind {
    fn now(&self) -> Duration {
        match self {
            ClockKind::Real(c) => c.now(),
            ClockKind::Stepped(c) => c.now(),
        }
    }
}

/// Per-video-source virtual media time in stepped mode.
#[derive(Debug, Clone)]
pub(crate) struct LocalTime {
    /// Media seconds the source should show.
    pub t: f64,
    /// Steps it has been part of (it advances only from its second step on).
    pub steps: u64,
    /// A `position`/`path`/`scene_dir` change since the last step: start over from here.
    pub reset: Option<f64>,
}

/// One source a step waits on.
#[derive(Debug)]
struct StepWait {
    id: String,
    t: f64,
    video: bool,
    seeked: bool,
    done: bool,
    /// This step waited for the source to become ready (a fresh source opening).
    opened: bool,
}

/// A `step` in progress (the reply is sent when every wait is done).
struct PendingStep {
    client: u64,
    req: Value,
    deadline: Instant,
    waits: Vec<StepWait>,
    timer: Option<RegistrationToken>,
    /// Synchronous work so far (the waiting excluded) — the tick duration.
    work: Spent,
    /// Of that, the source sync (where dropped sources are torn down).
    sync: Duration,
}

/// The wallpaper kept while no output exists.
#[derive(Debug, Clone)]
pub(crate) struct Parked {
    pub id: String,
    /// Its pause state to restore (a pending B always resumes playing).
    resume_paused: bool,
    /// When its park ramp is over (then it's paused); `None` = settled. On the *unpaused*
    /// base clock (a park ramp completes even while the player is paused).
    settle_at: Option<Duration>,
    /// The ramp end has been reached once (its final value sent): pause next.
    armed: bool,
    /// The connector it was parked for (a restored snapshot's output that isn't present):
    /// that connector shows it when it appears, whatever else is on screen. `None` = the
    /// "no output left" park (the next output of its `group` shows it).
    pub connector: Option<String>,
    /// The group of the outputs it was last shown on; `None` = any output's.
    pub group: Option<String>,
}

/// Parking `id` ends the wait of what is parked now: there is one place, and a source nobody will show
/// again would keep its decoder or scene worker for the rest of the session. → the one to retire.
fn displaced(parked: Option<&Parked>, id: &str) -> Option<String> {
    parked.filter(|pk| pk.id != id).map(|pk| pk.id.clone())
}

impl Parked {
    /// It is an output of `group`'s to show: last shown on that group, or kept for a missing connector
    /// of it (`kept` = what the missing ones keep, `Runtime::out_props`).
    fn is_for(&self, group: &str, g: &Graph, kept: &BTreeMap<String, Map<String, Value>>) -> bool {
        parked_for(self.connector.as_deref(), self.group.as_deref(), group, g, kept)
    }
}

/// [`Parked::is_for`] of one with this `connector` and `last` group, a saved one too.
fn parked_for(
    connector: Option<&str>,
    last: Option<&str>,
    group: &str,
    g: &Graph,
    kept: &BTreeMap<String, Map<String, Value>>,
) -> bool {
    let of = match connector {
        Some(c) => group_of_alias(&format!("out:{c}"), g, kept),
        None => last.map(str::to_string),
    };
    of.is_none_or(|g| g == group)
}

/// The group a request for `outputs` plays on; `None` = any (`out:*`). A connector that is there has its own, a
/// missing one what it kept. Guard: `tests/supervise.rs`
/// `two_screens_missing_at_a_restart_and_back_at_the_next_each_have_their_own`.
fn group_of_alias(
    outputs: &str,
    g: &Graph,
    kept: &BTreeMap<String, Map<String, Value>>,
) -> Option<String> {
    if let Some(group) = outputs.strip_prefix("outs:") {
        return Some(group.to_string());
    }
    let conn = outputs.strip_prefix("out:").filter(|c| *c != "*")?;
    if let Ok(PropValue::Str(own)) = g.get(&p(&format!("out:{conn}.group"))) {
        return Some(own);
    }
    let group = kept.get(conn).and_then(|m| m.get("group")).and_then(Value::as_str);
    Some(group.unwrap_or("all").to_string())
}

/// An `align: end` transition requested while no output exists — its
/// B already replaced the parked wallpaper; its handoff is reported when an output comes
/// back and shows it (the parked A is paused, so its end can't come before), or it is
/// superseded by the next parked request.
#[derive(Debug, Clone)]
pub(crate) struct ParkedReq {
    pub corr: CorrId,
    pub b: String,
    pub from: Option<String>,
}

/// A restored source's fade-in waiting to start (`Runtime::fade_in`): it starts once
/// the source is `Ready` **and** its audio flows — or `ONSET_TIMEOUT` after `Ready`.
#[derive(Debug, Clone, Default)]
struct FadeWait {
    ready_at: Option<Duration>,
    flowed: bool,
}

/// A restored wallpaper that isn't opened because a switch is about to replace it
/// (`--switch-follows`): its node, its layers' wait (`Runtime::pending_show`) and its program are
/// restored as ever, only its file or scene isn't opened. A switch that takes its layers leaves it
/// standing by until its own picture shows there: it opens when the switch fails, and at
/// `opens_at` when the switch is slow, to show meanwhile as the switch's A.
/// `docs/player/modules/persistence.md` § Snapshot.
#[derive(Debug, Clone)]
struct Skipped {
    /// The connectors it was restored on (one drops out by showing something, or by going).
    conns: BTreeSet<String>,
    /// When it opens, if a layer it was on is still empty then ([`switch_wait`]).
    opens_at: Instant,
    opened: bool,
    /// Connector → what lies there differently with the restored source its layer waits for: the
    /// property (the output's `span`, the layer's `fit`), its value with this one, with that one.
    /// Guards: `tests/supervise.rs` `a_crash_brings_the_old_wallpaper_back_in_its_own_place`,
    /// `a_crash_shows_the_old_wallpaper_beside_a_slow_one`.
    places: BTreeMap<String, Vec<(PropPath, PropValue, PropValue)>>,
}

/// When the snapshot is written (`docs/player/modules/persistence.md`): `due` = 250 ms after the first unsaved
/// change, `last_write` for the 2 s refresh while a video plays, `frozen` once the final
/// (clean-exit) snapshot is queued.
pub(crate) struct SnapState {
    pub writer: snapshot::Writer,
    pub due: Option<Instant>,
    pub last_write: Option<Instant>,
    pub seen_rev: u64,
    pub frozen: bool,
    timer: Option<RegistrationToken>,
}

/// Per-stretch scheduler accounting on (docs/player/modules/runtime.md) — off by default (it costs four syscalls
/// per loop stretch; F6b counts the loop's syscalls per worker frame), turned on for the
/// process by `probe loop {"account": true}`.
static ACCOUNT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn set_accounting(on: bool) {
    ACCOUNT.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn accounting() -> bool {
    ACCOUNT.load(std::sync::atomic::Ordering::Relaxed)
}

/// What the scheduler says about the calling thread so far.
#[derive(Clone, Copy, Default)]
struct Usage {
    /// CPU time (`CLOCK_THREAD_CPUTIME_ID`, ns — includes the running slice; `getrusage`'s
    /// times lag by up to a scheduler tick).
    cpu: Duration,
    /// Time runnable but waiting for a core (`/proc/thread-self/schedstat`'s run delay, ns).
    run_delay: Duration,
    /// Involuntary / voluntary context switches (`getrusage(RUSAGE_THREAD)`).
    preempt: i64,
    block: i64,
}

thread_local! {
    /// This thread's own schedstat, opened once (`thread-self` resolves at open), read with
    /// `pread` at 0 — the file is regenerated on every read.
    static SCHEDSTAT: Option<std::fs::File> = std::fs::File::open("/proc/thread-self/schedstat").ok();
}

fn run_delay() -> Duration {
    use std::os::unix::fs::FileExt;
    SCHEDSTAT.with(|f| {
        let Some(f) = f else { return Duration::ZERO };
        let mut buf = [0u8; 96];
        let Ok(n) = f.read_at(&mut buf, 0) else {
            return Duration::ZERO;
        };
        std::str::from_utf8(&buf[..n])
            .ok()
            .and_then(|s| s.split_whitespace().nth(1)?.parse::<u64>().ok())
            .map(Duration::from_nanos)
            .unwrap_or_default()
    })
}

fn thread_usage() -> Usage {
    // SAFETY: both calls only write the struct they are given.
    let mut ts: libc::timespec = unsafe { std::mem::zeroed() };
    let cpu = if unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) } == 0 {
        Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
    } else {
        Duration::ZERO
    };
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    let (preempt, block) = if unsafe { libc::getrusage(libc::RUSAGE_THREAD, &mut ru) } == 0 {
        (ru.ru_nivcsw, ru.ru_nvcsw)
    } else {
        (0, 0)
    };
    Usage {
        cpu,
        run_delay: run_delay(),
        preempt,
        block,
    }
}

thread_local! {
    /// This thread's time asleep inside [`driver_call`]s so far (accounting on).
    static DRIVER_BLOCKED: std::cell::Cell<Duration> = const { std::cell::Cell::new(Duration::ZERO) };
}

/// Run one GPU driver call whose sleeps are the driver's, not ours: with
/// accounting on, the time the calling thread spent asleep in it (wall − CPU − runnable
/// wait) is added to the running stretch's `driver_blocked`, which the `loop` probe's
/// `max_busy_self_ms` leaves out. **Only** for calls the driver can block in for reasons
/// outside the player: a dmabuf import's bind (`glEGLImageTargetTexture2DOES`; its
/// `eglCreateImage` runs on `lia-egl-import`, `gfx::dmabuf::PendingImport`), whose
/// resource-manager ioctls take NVIDIA's one global lock (`rmapiLockAcquire`, an rwsem
/// shared by every process on the GPU) and sleep on it while another process allocates or frees — 0.2–4 ms per slot, measured as the loop thread's off-CPU stacks.
/// The CPU it spends still counts, and so does everything else.
pub(crate) fn driver_call<R>(f: impl FnOnce() -> R) -> R {
    if !accounting() {
        return f();
    }
    let u0 = thread_usage();
    let t = Instant::now();
    let r = f();
    let wall = t.elapsed();
    let u = thread_usage();
    let asleep = wall
        .saturating_sub(u.cpu.saturating_sub(u0.cpu))
        .saturating_sub(u.run_delay.saturating_sub(u0.run_delay));
    DRIVER_BLOCKED.with(|c| c.set(c.get() + asleep));
    r
}

/// The start of one synchronous loop stretch: the wall clock, plus (with [`accounting`]) the
/// loop thread's scheduler counters, so the `loop` probe can tell the loop's own time —
/// working or blocked in a call — from the thread sitting runnable while another process
/// has its core (a loaded machine).
#[derive(Clone, Copy)]
pub(crate) struct Stretch {
    wall: Instant,
    usage: Option<Usage>,
    driver: Duration,
}

impl Stretch {
    pub(crate) fn start() -> Self {
        Self {
            usage: accounting().then(thread_usage),
            driver: DRIVER_BLOCKED.with(|c| c.get()),
            wall: Instant::now(),
        }
    }

    pub(crate) fn elapsed(&self) -> Spent {
        let wall = self.wall.elapsed();
        let Some(u0) = self.usage else {
            return Spent {
                wall,
                ..Spent::default()
            };
        };
        let u = thread_usage();
        Spent {
            wall,
            cpu: u.cpu.saturating_sub(u0.cpu),
            waited: u.run_delay.saturating_sub(u0.run_delay).min(wall),
            preempted: (u.preempt - u0.preempt).max(0) as u64,
            blocked: (u.block - u0.block).max(0) as u64,
            driver: DRIVER_BLOCKED
                .with(|c| c.get())
                .saturating_sub(self.driver)
                .min(wall),
            accounted: true,
        }
    }
}

/// What one stretch (or several, summed) cost: wall time; with accounting on, the loop
/// thread's CPU time in it, the time it sat runnable without a core (`waited`), how often the
/// kernel took its core away (`preempted`, involuntary switches) and how often it slept in a
/// call (`blocked`, voluntary switches). `wall − waited` is the stretch's own time: work plus
/// any blocking call — what the loop would cost on an idle machine.
#[derive(Clone, Copy, Default, Debug)]
pub(crate) struct Spent {
    pub wall: Duration,
    pub cpu: Duration,
    pub waited: Duration,
    pub preempted: u64,
    pub blocked: u64,
    /// Asleep inside [`driver_call`]s (the GPU driver's global lock).
    pub driver: Duration,
    /// Both ends were read with accounting on (else only `wall` is known).
    pub accounted: bool,
}

impl Spent {
    fn own(&self) -> Duration {
        self.wall.saturating_sub(self.waited)
    }

    /// `own` without the sleeps inside driver calls ([`driver_call`]): the player's part.
    fn own_self(&self) -> Duration {
        self.own().saturating_sub(self.driver)
    }

    fn json(&self) -> Value {
        json!({ "wall_ms": ms(self.wall), "own_ms": ms(self.own()), "cpu_ms": ms(self.cpu),
                "waited_ms": ms(self.waited), "preempted": self.preempted,
                "blocked": self.blocked, "driver_blocked_ms": ms(self.driver),
                "self_ms": ms(self.own_self()) })
    }
}

impl std::ops::Add for Spent {
    type Output = Spent;
    fn add(self, o: Spent) -> Spent {
        Spent {
            wall: self.wall + o.wall,
            cpu: self.cpu + o.cpu,
            waited: self.waited + o.waited,
            preempted: self.preempted + o.preempted,
            blocked: self.blocked + o.blocked,
            driver: self.driver + o.driver,
            accounted: self.accounted && o.accounted,
        }
    }
}

impl std::ops::AddAssign for Spent {
    fn add_assign(&mut self, o: Spent) {
        *self = *self + o;
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// Counters for the `loop` probe.
#[derive(Default)]
pub(crate) struct LoopStats {
    pub ticks: u64,
    pub wakes: u64,
    pub last_ticks: VecDeque<f64>,
    pub tick_times: VecDeque<Instant>,
    pub last_phases: Map<String, Value>,
    /// Longest stretch of synchronous loop work (a tick, a step, the post-dispatch
    /// source sync/update, one client's requests) since the last `probe loop {"reset": true}`.
    pub max_busy_ms: f64,
    /// With accounting on (`probe loop {"account": true}`; else 0 / `null`): the
    /// longest stretch's **own** time (wall minus the time the loop thread sat runnable
    /// without a core — work plus blocking calls, what an idle machine would see) and its
    /// CPU time, since the last reset.
    pub max_busy_own_ms: f64,
    /// The longest stretch's own time without its sleeps inside driver calls
    /// ([`driver_call`]: NVIDIA's global resource-manager lock), and that stretch.
    pub max_busy_self_ms: f64,
    pub max_busy_self_at: Value,
    pub max_busy_cpu_ms: f64,
    /// The stretch behind `max_busy_ms` / behind `max_busy_own_ms`: `{site, wall_ms, own_ms,
    /// cpu_ms, waited_ms, preempted, blocked, open_ms}` (+ `phases` for a tick, `cmds` for a
    /// client's requests); `null` until one ran.
    pub max_busy_at: Value,
    pub max_busy_own_at: Value,
    /// The requests handled in the stretch being measured (`[cmd, ms]`, at most 8) — named in
    /// `max_busy_at.cmds` when that stretch is the longest.
    stretch_cmds: Vec<(String, f64)>,
    /// The slowest single request handler (its verb) since the last reset — a client that
    /// waited on a reply sees this, whatever else the loop was doing (speed storm).
    pub max_request_ms: f64,
    pub max_request_cmd: String,
    /// The same with the synchronous source opens taken out (`max_open_ms` is those).
    pub max_busy_excl_open_ms: f64,
    pub max_open_ms: f64,
    pub iterations: u64,
    /// The fast gain timer's own fire count (armed periods only) and
    /// how many gain values it actually forwarded to a hosted source — the `loop`
    /// probe's own evidence that the fast path is doing (bounded) work, or sitting
    /// idle while disarmed.
    pub gain_ticks: u64,
    pub gain_pushes: u64,
    /// The last few `(t_mono_ms, db)` actually forwarded, capped at
    /// [`GAIN_PUSH_HISTORY`] — a test/diagnostic hook for counting or inspecting real
    /// pushes within a ramp.
    pub recent_gain_pushes: VecDeque<(f64, f64)>,
}

impl LoopStats {
    fn record(&mut self, spent: Spent, open: Duration, phases: Map<String, Value>) {
        let d = spent.wall;
        self.ticks += 1;
        self.last_ticks.push_back(d.as_secs_f64() * 1000.0);
        if self.last_ticks.len() > TICK_HISTORY {
            self.last_ticks.pop_front();
        }
        let now = Instant::now();
        self.tick_times.push_back(now);
        while self
            .tick_times
            .front()
            .is_some_and(|t| now.duration_since(*t) > Duration::from_secs(1))
        {
            self.tick_times.pop_front();
        }
        let longest = ms(d) > self.max_busy_ms;
        let longest_own = spent.accounted && ms(spent.own()) > self.max_busy_own_ms;
        let longest_self = spent.accounted && ms(spent.own_self()) > self.max_busy_self_ms;
        self.busy(spent, open, "tick");
        if longest {
            self.max_busy_at["phases"] = Value::Object(phases.clone());
        }
        if longest_own {
            self.max_busy_own_at["phases"] = Value::Object(phases.clone());
        }
        if longest_self {
            self.max_busy_self_at["phases"] = Value::Object(phases.clone());
        }
        self.last_phases = phases;
    }

    /// One synchronous stretch, of which `open` went into source opens; `site` = which kind
    /// (`tick`, `client`, `dispatch`).
    pub(crate) fn busy(&mut self, spent: Spent, open: Duration, site: &str) {
        let d = spent.wall;
        let account = spent.accounted;
        let at = |cmds: &[(String, f64)]| {
            let mut v = if account {
                spent.json()
            } else {
                json!({ "wall_ms": ms(d) })
            };
            v["site"] = json!(site);
            v["open_ms"] = json!(ms(open));
            if !cmds.is_empty() {
                v["cmds"] = json!(cmds);
            }
            v
        };
        // A stretch long enough to cost frames: on the log timeline (debug) so a hitch can be
        // lined up with what else happened then (`render_worker.attach`, `source.open`, …).
        if d >= LONG_BUSY {
            let mut v = at(&self.stretch_cmds);
            v["ms"] = json!(ms(d));
            log::event("runtime", Level::Debug, "loop.long_busy", None, v);
        }
        if ms(d) > self.max_busy_ms {
            self.max_busy_at = at(&self.stretch_cmds);
        }
        if account && ms(spent.own()) > self.max_busy_own_ms {
            self.max_busy_own_ms = ms(spent.own());
            self.max_busy_own_at = at(&self.stretch_cmds);
        }
        if account && ms(spent.own_self()) > self.max_busy_self_ms {
            self.max_busy_self_ms = ms(spent.own_self());
            self.max_busy_self_at = at(&self.stretch_cmds);
        }
        self.stretch_cmds.clear();
        self.max_busy_ms = self.max_busy_ms.max(ms(d));
        self.max_busy_cpu_ms = self.max_busy_cpu_ms.max(ms(spent.cpu));
        self.max_busy_excl_open_ms = self.max_busy_excl_open_ms.max(ms(d.saturating_sub(open)));
        self.max_open_ms = self.max_open_ms.max(ms(open));
    }

    /// One request handler's run time.
    pub(crate) fn request(&mut self, d: Duration, cmd: &str) {
        let ms = d.as_secs_f64() * 1000.0;
        if self.stretch_cmds.len() < 8 {
            self.stretch_cmds.push((cmd.to_string(), ms));
        }
        if ms > self.max_request_ms {
            self.max_request_ms = ms;
            self.max_request_cmd = cmd.to_string();
        }
    }

    /// Records one fast-timer gain push (bounded history, [`GAIN_PUSH_HISTORY`]).
    pub(crate) fn record_gain_push(&mut self, t_mono_ms: f64, db: f64) {
        self.gain_pushes += 1;
        self.recent_gain_pushes.push_back((t_mono_ms, db));
        if self.recent_gain_pushes.len() > GAIN_PUSH_HISTORY {
            self.recent_gain_pushes.pop_front();
        }
    }
}

/// The player process's state. Fields are crate-visible for the verb handlers and probes.
pub struct Runtime {
    pub(crate) gfx: Gfx,
    pub(crate) cat: Catalogue,
    pub(crate) composer: Composer,
    pub(crate) graph: Graph,
    pub(crate) anim: Animator,
    clock: ClockKind,
    pub(crate) host: SourceHost,
    pub(crate) tr: Transitions,
    /// The rotations (`recipes::program`), ticked after `Transitions::tick`.
    pub(crate) programs: Programs,
    /// Transition events drained outside the tick (the `transition`/`cancel` verbs, an
    /// output removed): the programs see them with the next tick's.
    tr_backlog: Vec<crate::recipes::TransitionEvent>,
    pub(crate) backend: Box<dyn OutputBackend>,
    pub(crate) server: Server,
    pub(crate) tap: Arc<EventTap>,
    pub(crate) handle: LoopHandle<'static, Runtime>,
    pub(crate) stats: LoopStats,
    pub(crate) tick_period: Duration,
    /// Every source event since the last tick (handed to `Transitions::tick`).
    src_events: Vec<(String, SourceEvent)>,
    /// Last event per source, for the `sources` probe.
    pub(crate) last_event: BTreeMap<String, String>,
    wake_regs: BTreeMap<String, (RawFd, RegistrationToken)>,
    pub(crate) wake_pending: bool,
    /// F6b: the sources whose wake fd fired since the last update — `after_dispatch` updates
    /// only these (a worker frame wakes one source, not all of them); the tick updates all.
    woken: Vec<Rc<str>>,
    /// Each output's vblank grid (`crate::vsync`) and the callback count it was last fed at.
    vsync: BTreeMap<String, (u64, crate::vsync::VsyncGrid)>,
    /// The scene pace timer ([`Runtime::arm_scene_pace`]) and its deadline.
    pace_timer: Option<(RegistrationToken, Instant)>,
    /// F6b: the graph's `demand_rev` at the last `sync_sources` (`sync_due`).
    synced_demand_rev: (u64, u64),
    step: Option<PendingStep>,
    step_queue: VecDeque<(u64, Value, Duration)>,
    /// `capture`'s readbacks in flight + `lia-capture` (encode + write); its replies are
    /// deferred (`api::capture`).
    pub(crate) capture: crate::api::capture::Capturer,
    /// The 1 ms timer polling a capture's GPU readback is armed.
    capture_timer: bool,
    pub(crate) local: BTreeMap<String, LocalTime>,
    /// `stop`/`quit`: sources to destroy once their anti-click ramp is over.
    /// `(ramp end, id, armed)`: armed at the first tick at/after the ramp end — whose sync
    /// sends the final −96 dB to the live source — and destroyed at the next one. The ramp
    /// end is on the *unpaused* base clock: teardown completes while paused.
    pending_destroy: Vec<(Duration, String, bool)>,
    /// Teardown ramps — `retire` (destroy / stop / output removal) and
    /// `park` — on the **unpaused** base clock (`ClockKind::now`), so they finish while
    /// the player is paused (the main Animator's `Runtime::now` freezes then). Only ever
    /// holds `gain.anticlick` ramps of sources being retired/parked; a source in here is
    /// excluded from the player-pause composition until its ramp is done (it keeps
    /// playing into silence, then goes).
    teardown_anim: Animator,
    /// `animate` on a user-setting gain slot (`GainSlot::is_setting` — the backend's mute
    /// ramp, a volume fade) — on the **unpaused** base clock like `teardown_anim`: a setting
    /// changed while the player is paused must land (on the main Animator's frozen clock a
    /// keybind mute reached no source until the resume, then raced the pause gate's
    /// ramp-in). Inaudible meanwhile: the pause gate holds every playing source silent. One
    /// writer per path: adding here cancels the main Animator's ramp on it and vice versa.
    pub(crate) setting_anim: Animator,
    /// The runtime's own held onsets (unpark) — `crate::onset`.
    onsets: Onsets,
    /// An `align: end` request made while no output exists, waiting for one.
    parked_req: Option<ParkedReq>,
    /// The bus route (`Bus::route`) the sources were last pointed at.
    pub(crate) bus_route: (bool, u64),
    /// `quit` requested: exit once the ramps are done (or this instant passes).
    quit_at: Option<Instant>,
    /// The wallpaper parked while no output exists.
    pub(crate) parked: Option<Parked>,
    /// Rate-limited warnings: key → (last emitted, suppressed since).
    warned: BTreeMap<String, (Instant, u64)>,
    tap_dropped_seen: u64,
    pub(crate) started: Instant,
    /// Which paced outputs need a frame.
    pub(crate) redraw: Redraw,
    /// F6b: what each output shows, cached per routing change (`redraw::Routes`).
    routes: crate::redraw::Routes,
    /// Present timing per output (the `frames` probe).
    pub(crate) frames: BTreeMap<String, FrameStats>,
    /// The player audio bus + its meter, or why there is none.
    pub(crate) audio: Audio,
    /// What connectors that are not present keep (`screen_memory`: their settable props, their main
    /// layer's fit) — re-applied when the connector comes back.
    pub(crate) out_props: BTreeMap<String, Map<String, Value>>,
    pub(crate) snap: SnapState,
    pub(crate) supervised: Option<Supervised>,
    /// The `supervisor.restart` fields this child logged at startup (`hello.restart`).
    pub(crate) restart_event: Option<Value>,
    /// Restored sources that start silent and ramp in over 30 ms once ready: each has a
    /// not-yet-started `gain.anticlick` animation to 0 dB ([`RESTORE_FADE`] corr), so a
    /// recipe recording its gains sees the 0 dB it is heading to.
    fade_in: BTreeMap<String, FadeWait>,
    /// Restored sources (and a not-yet-ready one a plugged-in output takes over) → the
    /// connectors whose main layer shows them once they have a picture
    /// (`Runtime::show_when_ready`), never before: a layer must not compose a hole. `cur:`,
    /// `srcs:`, `state` and the snapshot count them as shown meanwhile. A command that changes
    /// the layer, the output going, the source failing or the timeout ends the wait.
    /// `docs/player/modules/persistence.md` § Snapshot.
    pub(crate) pending_show: BTreeMap<String, BTreeSet<String>>,
    /// Connector → the picture its layer keeps showing while it waits (`show_when_ready` on a
    /// layer that shows something: a regroup onto a peer whose source is still loading).
    pending_behind: BTreeMap<String, String>,
    /// Outputs whose rejoin waits for their program's switch to settle (`retry_rejoins`), each
    /// with what its layer showed then: an output moved in from another group still shows that
    /// group's picture, which no switch of its new group replaced.
    rejoin_due: BTreeMap<String, String>,
    /// Outputs moved to another group ahead of a switch of it, still showing the picture they
    /// came with ([`Runtime::settle_awaiting`]).
    awaiting_switch: BTreeMap<String, AwaitingSwitch>,
    /// When each `pending_show` entry started waiting (moved on while a hold keeps sources
    /// from loading): past `pending_timeout` it is given up.
    pending_since: BTreeMap<String, Instant>,
    /// The restored wallpapers a switch replaces, by source id ([`Skipped`]).
    skipped: BTreeMap<String, Skipped>,
    /// The last `player.paused` [`Runtime::sync_sources`] saw — mirrors
    /// the graph's `player.paused` so [`Runtime::now`] and `SourceHost` don't have to
    /// read the graph on every call.
    pub(crate) player_paused: bool,
    /// The last user pause (`player.paused` in the graph) [`Runtime::update_player_paused`] saw: its edge is the
    /// `player.user_paused` event, which a hold (low VRAM, cover) never makes.
    user_paused: bool,
    /// [`Runtime::now`]: frozen while paused, except while a switch made in a user pause
    /// plays its effect on the still frames (`Transitions::plays_on_still_frames`).
    play_clock: Excised,
    /// [`Runtime::rotation_now`]: frozen whenever the player is paused, effects or not.
    rotation_clock: Excised,
    /// Per-source `effective_gain_db` history, one entry per tick — what
    /// `probe::dropout::expected_envelope` weights decoded source audio by. Recorded on
    /// the log's real `t_mono_ms` clock (`log::mono_now()`, see `record_gain_history`) —
    /// the same time base the bus meter's samples use — never `Runtime::now()`, which is
    /// the paused-adjusted animation/transition clock and would disagree with the
    /// meter during a player-level pause.
    pub(crate) gain_history: GainHistory,
    /// Each scene's own pre-gain envelope (its worker's `Envelope`) — a
    /// scene's dropout reference (it has no file to decode). Same clock and bounds rules.
    pub(crate) scene_envelopes: dropout::SceneEnvelopes,
    /// Recent transitions' audio windows (`transition.started`/`.done`), for the
    /// dropout probe's auto-trigger and its on-demand `probe dropout` verb.
    pub(crate) dropout_windows: PendingWindows,
    /// Dropout analyses waiting for their window's post-roll to be captured
    /// (`probe::dropout::request_analysis`/`run_due`).
    pub(crate) dropout_due: Vec<dropout::DueAnalysis>,
    /// Per-source anticlick gate for player-level pause/resume — see
    /// [`PauseGate`]. Real wall-clock timed (`Instant`, never `Runtime::now()`, which
    /// freezes the instant `player.paused` does): the Animator/graph clock can't drive a
    /// ramp that has to run *while* time is otherwise frozen.
    pause_gates: BTreeMap<String, PauseGate>,
    /// The last `player_paused` [`Runtime::update_pause_gates`] itself saw — its own edge
    /// detection, independent of `update_player_paused`'s bookkeeping.
    pause_gate_prev: bool,
    /// The dropout-probe `corr` minted for each gate still open, from `Pausing` through
    /// `Resuming` — same pattern as `retire`'s own window, so `ctl probe
    /// '{"name":"dropout","args":{"corr":…}}'` can check a whole pause/resume cycle once
    /// it's done (`source.player_pause_gate`'s log event carries it).
    pause_gate_corr: BTreeMap<String, CorrId>,
    /// Whether the fast (≥ 1 kHz) gain-only timer is currently
    /// registered with the event loop. Armed the moment any `gain.*` animation exists
    /// (`arm_gain_timer_if_needed`, checked from `sync_sources` — after every
    /// graph/animator change reaches it) and self-disarms (`TimeoutAction::Drop`, from
    /// inside its own callback) the instant none remain; never armed under the stepped
    /// clock (gains there are evaluated at step boundaries exactly like every other
    /// property — nothing "between steps" for a 1 ms timer to drive).
    gain_timer_armed: bool,
    /// The visualiser's system-audio capture, while ≥ 1 live scene wants
    /// audio input; dropped (off the loop) when none does.
    pub(crate) sysmon: Option<crate::audio::sysmon::SysMon>,
    /// The `player.scene_assets` value the scene base opts were resolved for.
    scene_assets_for: Option<String>,
    /// When the scenes' GPU budgets are fed next (`budget::OBSERVE_EVERY`).
    next_budget: Instant,
    /// VRAM measurement, the per-scene limit and the low-VRAM rule.
    pub(crate) vram: VramState,
    /// The covered Signal and the cover hold (`crate::signal`).
    pub(crate) cover: crate::signal::CoverRt,
    /// The desktop pointer — the cursor over windows and other monitors
    /// too, like WE's `GetCursorPos` (`crate::signal::cursor`).
    pub(crate) desktop_pointer: crate::signal::cursor::PointerRt,
    /// The in-player auto-mute Signal (`crate::signal::automute`; on unless
    /// `LIASCAPE_PLAYER_AUTOMUTE=0`).
    pub(crate) automute: crate::signal::automute::AutoMuteRt,
    /// Which screens are heard (`crate::heard`).
    pub(crate) heard: crate::heard::HeardRt,
}

/// The runtime's side of `crate::vram` (`Runtime::vram_tick`).
pub(crate) struct VramState {
    /// The `lia-vram` sampler, while a rule needs it.
    pub(crate) monitor: Option<crate::vram::Monitor>,
    pub(crate) timing: crate::vram::Timing,
    /// The last sample seen (`Monitor::latest`'s seq).
    seen: u64,
    pub(crate) low: crate::vram::LowVram,
    /// The rule holding the player (paused; in `stop` mode the media suspended).
    pub(crate) hold: Option<VramHold>,
    /// Scene id → since when its worker is over `player.scene_vram_limit_mib`.
    pub(crate) over_since: BTreeMap<String, Instant>,
    /// The newest sample (or why there is none) and when it was taken.
    pub(crate) last: Option<(Instant, Result<crate::vram::Sample, String>)>,
    /// The pids the sampler was last given.
    pids: Vec<u32>,
    /// (Scene path, the folder its worker loaded) → the most VRAM that worker was seen using
    /// (MiB, ≤ `VRAM_NEEDS_MAX` entries): what `switch` mode and the prewarm judge an item's fit
    /// by. Keyed by the folder too: a preset given another base scene is another load, never
    /// judged by the old one's measure (Guard: `tests/api.rs`
    /// `prewarm_never_judges_a_folder_by_another_folders_measure`).
    pub(crate) needs: BTreeMap<(String, String), f64>,
    /// A scene never measured: its package's estimate, by scene folder (`scene::vram_estimate`).
    pub(crate) estimates: crate::scene::vram_estimate::Estimator,
    /// `switch` mode's lighter item, while its rotation still shows or brings it.
    pub(crate) note: Option<VramNote>,
}

/// `hello.vram_hold` / `state.vram_hold` ([`Runtime::vram_hold_info`]): what the low-VRAM hold
/// keeps from playing, why, and how much free VRAM it waits for.
#[derive(Debug, Serialize, schemars::JsonSchema)]
#[schemars(rename = "VramHold")]
pub struct VramHoldInfo {
    pub reason: &'static str,
    pub stand_in: Option<&'static str>,
    pub mode: &'static str,
    pub phase: &'static str,
    pub sources: Vec<String>,
    pub free_mib: Option<f64>,
    pub needed_mib: Option<f64>,
    pub since_ms: f64,
}

/// `hello.vram_switch` / `state.vram_switch` ([`Runtime::vram_switch_info`]): `switch` mode's
/// lighter item, while its rotation shows or brings it.
#[derive(Debug, Serialize, schemars::JsonSchema)]
#[schemars(rename = "VramSwitch")]
pub struct VramSwitchInfo {
    pub program: String,
    pub from: String,
    pub to: String,
    pub reason: &'static str,
}

/// `output.added`: a monitor came (or came back).
#[derive(Serialize, schemars::JsonSchema)]
pub struct OutputAddedEvent {
    /// Its node, `out:<connector>`.
    pub output: String,
    pub width: u32,
    pub height: u32,
    pub hz: u32,
    /// The source it shows or waits for.
    pub content: Option<String>,
    /// `false` when it is out of use; left out otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
}

/// `output.changed`: the same monitor's size, refresh or place moved.
#[derive(Serialize, schemars::JsonSchema)]
pub struct OutputChangedEvent {
    pub output: String,
    pub width: u32,
    pub height: u32,
    pub hz: u32,
    pub refresh_mhz: u32,
    pub x: i32,
    pub y: i32,
}

/// `output.removed`.
#[derive(Serialize, schemars::JsonSchema)]
pub struct OutputRemovedEvent {
    pub output: String,
    /// The `corr`s of the switches that ended on their B because it went.
    pub committed: Vec<String>,
}

/// `player.user_paused`: the user's pause (`player.paused`) changed. Unlike `player.paused` (the effective pause, which a
/// cover hold or the low-VRAM hold also moves) it never fires for a hold.
#[derive(Serialize, schemars::JsonSchema)]
pub struct UserPausedEvent {
    pub paused: bool,
}

/// `vram.held` (and `vram.waiting`, its moving numbers): the low-VRAM hold took the wallpapers.
#[derive(Serialize, schemars::JsonSchema)]
pub struct VramHeldEvent {
    pub sources: Vec<String>,
    pub reason: &'static str,
    /// `stop` | `pause`.
    pub mode: &'static str,
    pub stand_in: Option<&'static str>,
    pub free_mib: f64,
    pub needed_mib: f64,
    pub total_mib: f64,
}

/// `vram.released`: the hold let go.
#[derive(Serialize, schemars::JsonSchema)]
pub struct VramReleasedEvent {
    /// `switched` when `switch` mode's lighter item took over.
    pub reason: String,
    pub sources: Vec<String>,
    /// What came back at once (a hold cleared without waiting for the sources to resume).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reopened: Option<Vec<String>>,
    pub held_ms: f64,
    pub mode: &'static str,
}

/// `vram.switched`: `switch` mode plays a lighter item in a held one's place (or, with none,
/// keeps the hold's still: `stand_in`).
#[derive(Serialize, schemars::JsonSchema)]
pub struct VramSwitchedEvent {
    pub from: Option<String>,
    pub to: Option<String>,
    pub reason: &'static str,
    pub free_mib: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    /// The VRAM the pick had to fit in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub room_mib: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stand_in: Option<&'static str>,
    /// Why the still stays: `nothing_fits` | `no_rotation`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sources: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needed_mib: Option<f64>,
}

/// `vram.switch_ended`.
#[derive(Serialize, schemars::JsonSchema)]
pub struct VramSwitchEndedEvent {
    pub reason: String,
    pub program: String,
    pub from: String,
    pub to: String,
}

/// `switch` mode put `to` in `from`'s place in `program` (`vram.switched`).
pub(crate) struct VramNote {
    program: String,
    from: String,
    to: String,
}

pub(crate) struct VramHold {
    /// `stop` | `pause`.
    pub(crate) mode: &'static str,
    pub(crate) phase: HoldPhase,
    pub(crate) since: Instant,
    /// What the hold keeps from playing now: `stop`'s suspended sources that can still come back
    /// (not those being replaced or retired, `Runtime::vram_gone`); `pause`'s media sources.
    pub(crate) suspended: Vec<String>,
    /// Our processes' VRAM in the sample that engaged it.
    engaged: EngagedUse,
    /// What `stop` suspended, and when (each one's share of the reserve is measured `settle`
    /// later).
    stopped: Option<(Instant, Vec<String>)>,
    /// Each stopped source's part of the reserve (MiB), once measured.
    shares: Option<BTreeMap<String, f64>>,
    /// The reserve last handed to the rule (`LowVram::set_reserve`).
    reserve: Option<f64>,
    /// What `vram.held` / `vram.waiting` last said ((sources, needed MiB), free MiB).
    announced: Option<((Vec<String>, i64), f64)>,
    /// Why it lets go (`vram.released`), once released.
    released: Option<String>,
    /// `switch` mode found nothing lighter to play: `still` (the hold's still stays).
    stand_in: Option<&'static str>,
    /// `switch` mode asked for its rotations' scenes' estimates (`Runtime::rotation_estimates`).
    estimates_asked: bool,
    /// Since when an estimate `switch` mode judges by has been seen still being read (none once
    /// all are known): its wait (`VRAM_ESTIMATE_WAIT`) counts from here.
    reading_since: Option<Instant>,
}

/// Our own processes' VRAM when the low-VRAM hold engaged (matched by pid: nothing but this
/// compositor, its scene workers and its spare).
#[derive(Default)]
struct EngagedUse {
    /// The sample's per-process numbers (`None` = the probe has none).
    procs: Option<BTreeMap<u32, f64>>,
    /// Scene source id → its worker's pid.
    scenes: Vec<(String, u32)>,
    spare: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum HoldPhase {
    /// Paused; in `stop` mode waiting for the pause gates to ramp out before suspending.
    Pausing { at: Instant },
    /// Holding (paused; `stop`: media suspended).
    Held,
    /// Released: the suspended media reopened, waiting for their first frames (≤
    /// `VRAM_RESUME_WAIT`) before the pause lets go.
    Resuming { at: Instant },
}

impl HoldPhase {
    pub(crate) fn name(&self) -> &'static str {
        match self {
            HoldPhase::Pausing { .. } => "pausing",
            HoldPhase::Held => "held",
            HoldPhase::Resuming { .. } => "resuming",
        }
    }
}

/// How long a resume waits for the reopened sources' first frames before un-pausing
/// anyway.
const VRAM_RESUME_WAIT: Duration = Duration::from_secs(5);

/// How long `stop` waits for an effect on screen to finish before it frees anyway (an effect
/// lasts its duration; this only bounds one that can't end).
const VRAM_EFFECT_WAIT: Duration = Duration::from_secs(10);

/// The guard's guess of what an item no worker was measured for takes (MiB): a scene with no
/// estimate from its package (`scene::vram_estimate`; 82 % of 96 measured Workshop scenes use at
/// most 1 GiB, `docs/player/modules/scene-gpu-budget.md`), anything else (a video's decoder and
/// textures, a picture).
const VRAM_SCENE_GUESS_MIB: f64 = 1024.0;
/// How long past `switch_after` `switch` mode waits for a scene's estimate still being read.
const VRAM_ESTIMATE_WAIT: Duration = Duration::from_secs(5);
const VRAM_MEDIA_GUESS_MIB: f64 = 256.0;
/// How many scene paths `VramState::needs` remembers.
const VRAM_NEEDS_MAX: usize = 256;

/// `vram.waiting` is said once free VRAM moved this far (MiB) from what was last said.
const VRAM_HELD_FREE_STEP: f64 = 32.0;

/// Sources the low-VRAM hold reopened lose the end it gave them as a still
/// (`Transitions::forget_held_end`): an `align: end` off one waits for its real end again.
fn forget_held_ends(tr: &mut Transitions, reopened: &[String]) {
    for id in reopened {
        tr.forget_held_end(id);
    }
}

/// See `pause_gates`' doc and `docs/player/modules/runtime.md` § Three clocks for gains. The gate ramps its **own**
/// slot, `gain.pause` — never `gain.anticlick`, which the recipe, retire and park ramp on
/// other clocks — so it composes with every transition phase (a source waiting on an
/// `align: end` switch, both sides of a full-live crossfade, a ramping grave) and nothing
/// ever has to be restored when a transition takes a gated source over.
enum PauseGate {
    /// Ramping `gain.pause` toward [`SILENT_DB`] from `from_lin`; excluded from the
    /// `player_paused` OR composition (`SourceHost::set_pause_exclusions`) until done.
    Pausing { started: Instant, from_lin: f64 },
    /// Silent and actually paused (`gain.pause` −96; mpv paused).
    Paused,
    /// Un-paused (`force_paused(id, false)` already sent); waiting for
    /// [`SourceEvent::AudioFlowing`] (bounded by [`ONSET_TIMEOUT`]) — `crate::onset`.
    AwaitingFlow { requested: Instant },
    /// Ramping `gain.pause` back toward 0 dB from `from_lin`; removed once done.
    Resuming { started: Instant, from_lin: f64 },
}

impl PauseGate {
    /// Its `gain.pause` value now (wall clock), for a ramping state.
    fn ramp_db(&self) -> Option<f64> {
        match self {
            PauseGate::Pausing { started, from_lin } => {
                let t = (started.elapsed().as_secs_f64() / ANTICLICK.as_secs_f64()).min(1.0);
                Some(if t >= 1.0 {
                    SILENT_DB
                } else {
                    lin_to_db(*from_lin * (1.0 - t))
                })
            }
            PauseGate::Resuming { started, from_lin } => {
                let t = (started.elapsed().as_secs_f64() / ANTICLICK.as_secs_f64()).min(1.0);
                Some(lin_to_db(*from_lin + (1.0 - *from_lin) * t))
            }
            PauseGate::AwaitingFlow { .. } | PauseGate::Paused => None,
        }
    }

    /// Audio still flows through it (mpv not paused) while the player is paused.
    fn flowing(&self) -> bool {
        matches!(self, PauseGate::Pausing { .. } | PauseGate::Resuming { .. })
    }
}

fn p(s: &str) -> PropPath {
    PropPath(s.to_string())
}

/// The present gate of scene source `src` on output `out` (connector name):
/// `1 / eff(out:<c>.scene_fps, refresh)`; `None` for any other source (never gated), and for a
/// scene ticking on a vblank grid no faster than this output may show it: its frames already
/// come one per slot, and a gate on its own time grid (1 / the rounded rate) drifts against the
/// vblank's and would hold a frame to a slot that fell a refresh late.
fn scene_gate_period(
    host: &crate::sources::SourceHost,
    src: &str,
    route: &crate::redraw::OutRoute,
    frame_callbacks: bool,
) -> Option<Duration> {
    let sc = host.scene(src)?;
    let eff = crate::sources::scene::eff_fps(route.scene_fps, route.refresh_hz);
    if frame_callbacks
        && sc.pace().is_some()
        && sc.tick_hz() <= eff * (1.0 + crate::vsync::LOCK_TOL)
    {
        return None;
    }
    crate::redraw::scene_gate_period(route.scene_fps, route.refresh_hz, frame_callbacks)
}

/// Output `out` (with frame callbacks) shows a playing scene that renders at
/// its refresh (`scene_fps` 0 or ≥ the refresh, not throttled below it) — so it presents on
/// every frame callback, like an animation. Presenting only when a new frame had latched left
/// the output idle at every callback that came just before one (a scene off the vblank grid —
/// another output's, or not harmonic to this refresh), and the next frame then presented off the
/// callback (measured on a 240 Hz output: ~100 idle gaps/s, paced intervals 3.4 ms on a 4.17 ms
/// display — two presents inside one refresh, one of them never shown). A scene on this output's
/// grid (`crate::vsync`) has a new frame at every callback.
fn scene_paces_output(
    host: &crate::sources::SourceHost,
    route: &crate::redraw::OutRoute,
    frame_callbacks: bool,
) -> bool {
    if !frame_callbacks {
        return false;
    }
    let refresh = route.refresh_hz;
    route.shown.iter().any(|s| {
        host.scene(s).is_some_and(|sc| {
            sc.clock_running()
                && sc.tick_hz() + 0.5 >= refresh
                && scene_gate_period(host, s, route, true).is_none()
        })
    })
}

impl Runtime {
    pub(crate) fn stepped(&self) -> bool {
        matches!(self.clock, ClockKind::Stepped(_))
    }

    /// The player's own virtual time: [`ClockKind::now`], with every interval spent
    /// paused excised — never just frozen-and-jumped. This is what the Animator and
    /// `Transitions::tick` read, so a transition's progress, gain ramps, `align:end` waits
    /// and handoff timers all stop and resume exactly where they were. One exception: a
    /// switch requested while the user paused plays its effect on the still frames
    /// (`Transitions::plays_on_still_frames`), so this clock runs until it is done while
    /// every source stays paused — unless a rule holds the player (cover, low VRAM).
    pub(crate) fn now(&self) -> Duration {
        self.play_clock.now(self.clock.now())
    }

    /// The rotations' clock (`Programs` play time and countdown): every interval spent
    /// paused excised, a still-frame effect's included — the countdown stays paused through
    /// a switch made in a pause. Guard: `tests/program.rs::paused_next_plays_its_effect_on_still_frames`.
    pub(crate) fn rotation_now(&self) -> Duration {
        self.rotation_clock.now(self.clock.now())
    }

    /// The **unpaused** base clock: what teardown ramps (`teardown_anim`), their
    /// destroy deadlines and park settling run on, so they complete while paused.
    pub(crate) fn base_now(&self) -> Duration {
        self.clock.now()
    }

    /// C1 / long-run bounds: the size of every per-source collection (`loop` probe).
    pub(crate) fn bounds(&self) -> Value {
        let (gh_tracks, gh_samples) = self.gain_history.stats();
        let (se_tracks, se_samples) = self.scene_envelopes.stats();
        let (active, graves, ended, restore_onsets) = self.tr.bounds();
        json!({
            "graph_nodes": self.graph.node_count(),
            "gain_history_tracks": gh_tracks,
            "gain_history_samples": gh_samples,
            "scene_envelope_tracks": se_tracks,
            "scene_envelope_samples": se_samples,
            "anim_entries": self.anim.len(),
            "teardown_anim_entries": self.teardown_anim.len(),
            "setting_anim_entries": self.setting_anim.len(),
            "pending_destroy": self.pending_destroy.len(),
            "onsets": self.onsets.len(),
            "fade_in": self.fade_in.len(),
            "pending_show": self.pending_show.len(),
            "pending_since": self.pending_since.len(),
            "skipped": self.skipped.len(),
            "dropout_windows": self.dropout_windows.len(),
            "dropout_due": self.dropout_due.len(),
            "pause_gates": self.pause_gates.len(),
            "pause_gate_corr": self.pause_gate_corr.len(),
            "last_event": self.last_event.len(),
            "local": self.local.len(),
            "wake_regs": self.wake_regs.len(),
            "warned": self.warned.len(),
            "hosted": self.host.ids().len(),
            "opening": self.host.opening(),
            "open_queued": crate::sources::host::open_queued(),
            "captures_in_flight": self.capture.in_flight(),
            "dying": self.host.dying(),
            // the prewarm's jobs asked for this run and waiting (`worker::prewarm::KNOWN_MAX`)
            "prewarm_known": self.host.prewarm_lens().0,
            "prewarm_queued": self.host.prewarm_lens().1,
            "transitions": active,
            "graves": graves,
            "ended": ended,
            "restore_onsets": restore_onsets,
            // the low-VRAM hold's per-source lists (0 without a hold)
            "vram_held": self.vram.hold.as_ref().map_or(0, |h| h.suspended.len()),
            "vram_stopped": self.vram.hold.as_ref().and_then(|h| h.stopped.as_ref()).map_or(0, |s| s.1.len()),
            "vram_shares": self.vram.hold.as_ref().and_then(|h| h.shares.as_ref()).map_or(0, BTreeMap::len),
            "vram_engaged_scenes": self.vram.hold.as_ref().map_or(0, |h| h.engaged.scenes.len()),
            "vram_over_since": self.vram.over_since.len(),
            "vram_needs": self.vram.needs.len(),
            "vram_estimates": self.vram.estimates.len(),
            "vram_estimates_asking": self.vram.estimates.asking(),
        })
    }

    pub(crate) fn clock_name(&self) -> &'static str {
        if self.stepped() { "stepped" } else { "real" }
    }

    pub(crate) fn player_paused(&self) -> bool {
        self.player_paused
    }

    /// Whether the fast gain timer is currently armed (the `loop` probe).
    pub(crate) fn gain_timer_armed(&self) -> bool {
        self.gain_timer_armed
    }

    /// How many player-pause anticlick gates (`PauseGate`) are currently open (the
    /// `loop` probe) — a destroyed/retired gated source must leave this at 0 for it,
    /// never leaked.
    pub(crate) fn pause_gate_count(&self) -> usize {
        self.pause_gates.len()
    }

    /// Reacts to a `player.paused` change: freezes/unfreezes [`Runtime::now`] and
    /// [`Runtime::rotation_now`]. Called at the very top of [`Runtime::tick`]/`begin_step` —
    /// *before* `now` is read for `run_anims`/`destroy_due` — so a pause applied this
    /// tick/step freezes it too, never one tick later (the effective-pause push to every
    /// hosted source still happens in [`Runtime::sync_sources`], which reads the now-current
    /// `self.player_paused` this set). Cheap when nothing changed (one graph read, a scan of
    /// the in-flight transitions).
    fn update_player_paused(&mut self) {
        // The low-VRAM rule holds the player paused too, and the cover hold
        // (composed, never written to `player.paused` — the user's own pause is untouched and
        // survives both).
        let user_paused = matches!(
            self.graph.get(&p("player.paused")),
            Ok(PropValue::Bool(true))
        );
        let now_paused = user_paused || self.held();
        // The user's own pause, apart from the effective one below (which also follows a hold, a window over the
        // wallpaper): a client that shows the pause (the tray) follows this edge, whatever a hold does meanwhile.
        if user_paused != self.user_paused {
            self.user_paused = user_paused;
            log::event(
                "runtime",
                Level::Info,
                "player.user_paused",
                None,
                log::fields_of(&UserPausedEvent {
                    paused: user_paused,
                }),
            );
        }
        let base = self.clock.now();
        // A switch made in a user pause runs its effect on the still frames (no rule
        // holding the player): only the play clock thaws for it, the media stay paused.
        // Guard: `tests/api.rs::paused_switch_plays_its_effect_on_still_frames`.
        // An effect already on screen when the low-VRAM hold engages finishes the same way
        // (frozen half-way, it stayed so for as long as memory stayed low; `stop` frees only
        // after it, `drive_vram_hold`). Guard: `tests/api.rs::low_vram_lets_a_running_transition_finish`.
        let still_fx = now_paused
            && if self.held() {
                self.vram.hold.is_some() && !self.cover_held() && self.tr.effect_on_screen()
            } else {
                self.tr.plays_on_still_frames()
            };
        self.play_clock.set_frozen(now_paused && !still_fx, base);
        self.rotation_clock.set_frozen(now_paused, base);
        if now_paused != self.player_paused {
            self.player_paused = now_paused;
            log::event(
                "runtime",
                Level::Info,
                "player.paused",
                None,
                json!({ "paused": now_paused, "vram_hold": self.vram.hold.is_some(),
                        "cover_hold": self.cover_held() }),
            );
        }
    }

    /// A rule holds the player paused (the low-VRAM hold, the cover hold) — what
    /// `effective_paused` adds to `player.paused`.
    pub(crate) fn held(&self) -> bool {
        self.vram.hold.is_some() || self.cover_held()
    }

    /// `player.debug` (gates the dropout probe's auto-trigger after
    /// `transition.done`; `serve --debug` or `set player.debug true`).
    pub(crate) fn debug_mode(&self) -> bool {
        matches!(
            self.graph.get(&p("player.debug")),
            Ok(PropValue::Bool(true))
        )
    }

    // ------------------------------------------------------------------ one tick

    /// One full iteration (real clock: the timer; stepped: the end of a `step`).
    pub(crate) fn tick(&mut self) {
        let t = Stretch::start();
        self.cover_tick();
        self.automute_tick();
        self.update_player_paused();
        self.track_bus_route();
        let now = self.now();
        self.run_anims(now);
        self.record_gain_history();
        self.destroy_due(self.base_now());
        let t_sync = Instant::now();
        self.sync_sources();
        let sync_ms = t_sync.elapsed();
        self.finish_tick(t.elapsed(), sync_ms);
        self.feed_scene_budgets();
        self.vram_tick();
        dropout::run_due(self);
    }

    // ------------------------------------------------------------ GPU budget, VRAM

    /// Every `budget::OBSERVE_EVERY`: each scene's GPU budget gets the worst miss rate (paced
    /// presents over the `frames` probe's 2 s window) of **every** output — the GPU is shared,
    /// so a heavy worker on one output starves another's presents
    /// (`frames::worst_missed_pct`) — and
    /// `player.scene_throttle` (off = fixed fps, any cap lifted). Real clock only.
    fn feed_scene_budgets(&mut self) {
        let now = Instant::now();
        if self.stepped() || now < self.next_budget {
            return;
        }
        self.next_budget = now + crate::scene::budget::OBSERVE_EVERY;
        let auto = !matches!(
            self.graph.get(&p("player.scene_throttle")),
            Ok(PropValue::Bool(false))
        );
        let at = now.saturating_duration_since(self.started);
        let missed = crate::probe::frames::worst_missed_pct(self.frames.values(), now);
        for id in self.host.scene_ids() {
            if let Some(sc) = self.host.scene_mut(&id) {
                sc.observe_budget(at, missed, auto);
            }
        }
    }

    /// The VRAM rules (`crate::vram`), every tick (cheap when off): run the sampler
    /// while a rule needs it (low-VRAM mode not `off`, or a per-scene limit with a scene
    /// playing), apply each new sample — scene workers over `player.scene_vram_limit_mib` for
    /// `scene_hold` are stopped (`SceneSource::stop_for_vram`), the low rule engages/releases
    /// the hold — and move the hold through its phases. Inert under the stepped clock (tests'
    /// determinism; the rule's holds are wall-clock).
    pub(crate) fn vram_tick(&mut self) {
        if self.stepped() {
            return;
        }
        self.vram_reopen_kept();
        // the note follows its rotation whether or not a rule still samples
        self.vram_note_follow();
        // The reserve follows what changed since the last tick (a cancelled switch's A wanted
        // again) before this tick's sample can release on it; again at the end for this tick's.
        self.vram_follow_hold();
        let mode = match self.str_prop("player", "vram_low_mode").as_str() {
            "pause" => "pause",
            "switch" => "switch",
            "off" => "off",
            _ => "stop",
        };
        let limit = match self.graph.get(&p("player.scene_vram_limit_mib")) {
            Ok(PropValue::F64(f)) => f,
            _ => 0.0,
        };
        let scenes = self.host.scene_ids();
        let blank = self.str_prop("player", "scene_vram_stop_shows") == "nothing";
        for id in &scenes {
            if let Some(sc) = self.host.scene_mut(id) {
                sc.set_vram_blank(blank);
            }
        }
        // a prewarm waiting or running is judged by the guard's reading (`prewarm_vram`)
        let need = mode != "off"
            || (limit > 0.0 && !scenes.is_empty())
            || self.vram.hold.is_some()
            || self.host.prewarm_pending();
        if !need {
            if self.vram.monitor.take().is_some() {
                self.vram.seen = 0;
                self.vram.last = None;
                // a new sampler starts with no pids: hand it ours again, or the reserve can't
                // count our processes (Guard: `tests/program.rs::low_vram_switch_goes_to_the_next_item_that_fits`,
                // its rule turned off and on)
                self.vram.pids.clear();
            }
            self.vram.over_since.clear();
            return;
        }
        let interval = self.vram.timing.interval;
        let monitor = self
            .vram
            .monitor
            .get_or_insert_with(|| crate::vram::Monitor::start(crate::vram::probe_from_env(), interval));
        // Our own processes: the compositor and every scene worker still running.
        let mut pids = vec![std::process::id()];
        let mut scene_pids = Vec::new();
        for id in &scenes {
            if let Some(sc) = self.host.scene(id)
                && sc.vram_stopped().is_none()
                && let Some(pid) = sc.pid()
            {
                pids.push(pid);
                scene_pids.push((id.clone(), pid));
            }
        }
        // the spare worker's context is ours too (freed with the rest by a `stop` hold)
        let spare = self.host.spare_pid();
        pids.extend(spare);
        if pids != self.vram.pids {
            monitor.set_pids(pids.clone());
            self.vram.pids = pids.clone();
        }
        let latest = monitor.latest();
        if let Some((seq, at, r)) = latest
            && seq != self.vram.seen
        {
            self.vram.seen = seq;
            let t = at.saturating_duration_since(self.started);
            let action = match &r {
                Ok(s) => {
                    self.scene_vram_guard(s, limit, &scene_pids, at);
                    self.note_scene_needs(s, &scene_pids);
                    if mode == "off" {
                        None
                    } else {
                        let ours = s
                            .procs
                            .as_ref()
                            .map(|m| pids.iter().filter_map(|p| m.get(p)).sum::<f64>());
                        self.vram
                            .low
                            .observe(t, s.total_mib, s.free_mib, ours, mode != "pause")
                    }
                }
                Err(_) => self.vram.low.unavailable(t),
            };
            if let Ok(s) = &r {
                match action {
                    Some(crate::vram::Action::Engage) => {
                        let engaged = EngagedUse {
                            procs: s.procs.clone(),
                            scenes: scene_pids.clone(),
                            spare,
                        };
                        self.vram_engage(mode, s, engaged)
                    }
                    Some(crate::vram::Action::Release) => self.vram_release("free", Some(s)),
                    None => {}
                }
            } else if action == Some(crate::vram::Action::Release) {
                self.vram_release("no_sample", None);
            }
            self.vram.last = Some((at, r));
        }
        if mode == "off" && self.vram.low.engaged() {
            self.vram.low.release(Instant::now().saturating_duration_since(self.started));
            self.vram_release("off", None);
        }
        self.drive_vram_hold(mode);
        // this sample's shares first: the pick must not see a sample whose shares aren't recorded
        self.vram_follow_hold();
        self.vram_switch();
        self.vram_follow_hold();
    }

    /// Each running scene worker's VRAM in a sample, kept per (scene path, the folder it loads)
    /// as the most seen (`VramState::needs`, what `switch` mode judges an item by).
    fn note_scene_needs(&mut self, s: &crate::vram::Sample, scene_pids: &[(String, u32)]) {
        let Some(procs) = &s.procs else {
            return;
        };
        for (id, pid) in scene_pids {
            let (Some(used), path) = (procs.get(pid).copied(), self.str_prop(id, "path")) else {
                continue;
            };
            if path.is_empty() {
                continue;
            }
            let dir = Some(self.str_prop(id, "scene_dir")).filter(|d| !d.is_empty());
            let key = (path.clone(), dir.unwrap_or(path));
            if !self.vram.needs.contains_key(&key) && self.vram.needs.len() >= VRAM_NEEDS_MAX {
                self.vram.needs.pop_first();
            }
            let e = self.vram.needs.entry(key).or_insert(0.0);
            *e = e.max(used);
        }
    }

    /// `player.vram_low_mode` `switch`: once the hold has held for `switch_after` (it acts as
    /// `stop` until then), each rotating program showing a held source goes on to its next item
    /// that fits — its scene's measured VRAM, else its package's estimate, else a guess by kind
    /// (`Runtime::item_need`), within the free memory less
    /// the resume bar and what the other held sources take back (`Programs::vram_next`) — and
    /// the hold lets go for it (`vram.switched`, then `vram.released {reason: switched}`); with
    /// none (no rotation, or nothing fits) the hold's still stays (`stand_in: still`) until memory
    /// allows. Decided once per hold. `docs/decisions.md` § "Switch to the playlist's next item
    /// that fits, else show a still, when video memory stays low". Guards:
    /// `tests/program.rs::low_vram_switch_goes_to_the_next_item_that_fits`,
    /// `low_vram_switch_judges_an_unplayed_scene_by_its_estimate`,
    /// `low_vram_switch_waits_for_an_estimate_being_read`,
    /// `tests/api.rs::low_vram_switch_shows_a_still_without_a_rotation`.
    fn vram_switch(&mut self) {
        // The rotations' unmeasured scenes' estimates are asked for once a hold is in `switch`
        // mode (read off the loop): known by the time `switch_after` has passed.
        let ask = (self.vram.hold.as_ref())
            .is_some_and(|h| h.mode == "switch" && !h.estimates_asked);
        if ask {
            let (_, pending) = self.rotation_estimates();
            if let Some(h) = self.vram.hold.as_mut() {
                h.estimates_asked = true;
                if pending {
                    h.reading_since.get_or_insert_with(Instant::now);
                }
            }
        }
        // Judged on a sample from after the stop's memory freed and on the sources' measured
        // shares of the reserve (`vram_follow_hold` sets them from the first such sample, a tick
        // after it arrives): a stop that came late (an effect finishing first) must not be judged
        // on a sample from before it. Shares that stay unmeasurable (no reserve to split) wait
        // `switch_after` more after the settle, then the pick goes ahead without them.
        let settle = self.vram.timing.settle;
        let fresh = |h: &VramHold| {
            matches!((&h.stopped, &self.vram.last), (Some((at, _)), Some((t, Ok(_)))) if *t >= *at + settle)
        };
        let due = self.vram.hold.as_ref().is_some_and(|h| {
            let since = h.since.elapsed();
            let after_stop = h.stopped.as_ref().map_or(Duration::ZERO, |(at, _)| at.elapsed());
            h.mode == "switch"
                && matches!(h.phase, HoldPhase::Held)
                && h.stand_in.is_none()
                && fresh(h)
                && since >= self.vram.timing.switch_after
                && (h.shares.is_some() || after_stop >= settle + self.vram.timing.switch_after)
        });
        let s = match (&self.vram.last, due) {
            (Some((_, Ok(s))), true) => s.clone(),
            _ => return,
        };
        let (estimates, pending) = self.rotation_estimates();
        let switch_after = self.vram.timing.switch_after;
        let h = self.vram.hold.as_mut().expect("held");
        // The switch is made once per hold: one still being read (milliseconds, normally) is
        // waited for, never judged by the guess in its place; a read that hangs, only so long —
        // counted from the later of the switch coming due and the ask, so an estimate asked late
        // (`switch` chosen after a long `stop`, a scene added to the rotation) gets it too.
        // Guard: `tests/program.rs` `low_vram_switch_turned_on_late_waits_for_its_estimates`.
        if pending {
            let asked = *h.reading_since.get_or_insert_with(Instant::now);
            if asked.max(h.since + switch_after).elapsed() < VRAM_ESTIMATE_WAIT {
                return;
            }
        } else {
            h.reading_since = None;
        }
        let held: BTreeSet<String> = h.suspended.iter().cloned().collect();
        let shares = h.shares.clone().unwrap_or_default();
        let base = s.free_mib - crate::vram::resume_mib(s.total_mib);
        let (mut switches, mut not_yet, mut fits_none) = (Vec::new(), false, None);
        // what the picks so far take: one budget over every program's pick
        let mut spent = 0.0;
        for id in self.programs.ids() {
            let cur = self.programs.current_src(&id).map(str::to_string);
            let others: f64 = held
                .iter()
                .filter(|x| Some(x.as_str()) != cur.as_deref())
                .filter_map(|x| shares.get(x))
                .sum();
            let room = base - others - spent;
            // the planner takes the first item that fits: the last need that fitted is the pick's
            let picked = std::cell::Cell::new(0.0);
            let fits = |path: &str, scene: bool| {
                let guess = if scene { VRAM_SCENE_GUESS_MIB } else { VRAM_MEDIA_GUESS_MIB };
                // a scene's measure or estimate (`rotation_estimates`); only scenes are measured
                let known = estimates.get(path).copied().filter(|_| scene);
                let need = known.unwrap_or(guess);
                let ok = need <= room;
                if ok {
                    picked.set(need);
                }
                ok
            };
            let cat = &self.cat;
            match self.programs.vram_next(&id, &held, &fits, &|e| cat.defaults(e)) {
                VramNext::NotYet => not_yet = true,
                VramNext::NoRotation => {}
                VramNext::NothingFits(from) => fits_none = Some(from),
                VramNext::Switch { from, to, acts } => {
                    spent += picked.get();
                    switches.push((id, from, to, acts, room));
                }
            }
        }
        if not_yet && switches.is_empty() {
            return;
        }
        let mut switched = false;
        for (id, from, to, acts, room) in switches {
            if self.run_program_actions(acts).is_none() {
                continue;
            }
            log::event(
                "vram",
                Level::Warn,
                "vram.switched",
                None,
                log::fields_of(&VramSwitchedEvent {
                    from: Some(from.clone()),
                    to: Some(to.clone()),
                    reason: "low_vram",
                    free_mib: s.free_mib,
                    program: Some(id.clone()),
                    room_mib: Some(room),
                    stand_in: None,
                    why: None,
                    sources: None,
                    needed_mib: None,
                }),
            );
            if !switched {
                self.vram_note_end("switched_again");
                self.vram.note = Some(VramNote { program: id, from, to });
            }
            switched = true;
        }
        if switched {
            // The lighter item plays on the memory there is now: the switched-off sources are on
            // their way out (`vram_gone`), never reopened.
            self.vram
                .low
                .release(Instant::now().saturating_duration_since(self.started));
            self.vram_release("switched", Some(&s));
            return;
        }
        let needed = crate::vram::resume_mib(s.total_mib) + self.vram.low.reserve().unwrap_or(0.0);
        let h = self.vram.hold.as_mut().expect("held");
        h.stand_in = Some("still");
        log::event(
            "vram",
            Level::Warn,
            "vram.switched",
            None,
            log::fields_of(&VramSwitchedEvent {
                why: Some(if fits_none.is_some() {
                    "nothing_fits"
                } else {
                    "no_rotation"
                }),
                from: fits_none,
                to: None,
                reason: "low_vram",
                free_mib: s.free_mib,
                program: None,
                room_mib: None,
                stand_in: Some("still"),
                sources: Some(h.suspended.clone()),
                needed_mib: Some(needed),
            }),
        );
    }

    /// `switch` mode's note goes once its rotation no longer shows or brings the lighter item.
    fn vram_note_follow(&mut self) {
        let gone = self
            .vram
            .note
            .as_ref()
            .is_some_and(|n| !self.programs.shows_or_brings(&n.program, &n.to));
        if gone {
            self.vram_note_end("moved_on");
        }
    }

    /// `switch` mode's note ends (`vram.switch_ended {reason}`).
    fn vram_note_end(&mut self, reason: &str) {
        let Some(n) = self.vram.note.take() else {
            return;
        };
        log::event(
            "vram",
            Level::Info,
            "vram.switch_ended",
            None,
            log::fields_of(&VramSwitchEndedEvent {
                reason: reason.to_string(),
                program: n.program,
                from: n.from,
                to: n.to,
            }),
        );
    }

    /// The running rotations' scene items, by path → their needs known so far (`item_need`: the
    /// measure of the folder each loads, else its package's estimate; the rest are asked for), and
    /// whether an estimate is still being read.
    fn rotation_estimates(&mut self) -> (BTreeMap<String, f64>, bool) {
        use crate::scene::vram_estimate::Need;
        let (mut out, mut pending) = (BTreeMap::new(), false);
        for job in self.programs.scene_jobs() {
            match self.item_need(&job.path, Some(&job.dir)) {
                (Some(n), _) | (None, Need::Known(n)) => {
                    out.insert(job.path, n);
                }
                (None, Need::Pending) => pending = true,
                (None, Need::Unknown) => {}
            }
        }
        (out, pending)
    }

    /// A scene item's need as the guard knows it before the guess: its most measured VRAM over
    /// the folder its worker loads, `dir` (`VramState::needs`), and else that folder's package's
    /// estimate (`scene::vram_estimate`), asked for here and read off the loop (`Need::Pending`
    /// until then, `Need::Unknown` with no package to read, or when measured).
    fn item_need(
        &mut self,
        path: &str,
        dir: Option<&str>,
    ) -> (Option<f64>, crate::scene::vram_estimate::Need) {
        use crate::scene::vram_estimate::Need;
        let dir = dir.filter(|d| !d.is_empty()).unwrap_or(path);
        if let Some(n) = self.vram.needs.get(&(path.to_string(), dir.to_string())) {
            return (Some(*n), Need::Unknown);
        }
        (None, self.vram.estimates.need(dir, Instant::now()))
    }

    /// The low-VRAM guard's verdict on the next prewarm (`worker::prewarm::VramGate`): none
    /// under the hold or its switch; else the newest reading's free VRAM less the guard's
    /// reserve against the next job's need (its scene's most measured VRAM, `VramState::needs`;
    /// else its package's estimate, `scene::vram_estimate`, waited for while it is read; else
    /// [`VRAM_SCENE_GUESS_MIB`]). It fails closed: no reading (no probe here, a failed or
    /// stale one, the stepped clock, where the guard is inert) starts nothing. Guards:
    /// `tests/api.rs` `prewarm_waits_for_video_memory`, `prewarm_needs_a_vram_reading`,
    /// `prewarm_judges_an_unplayed_scene_by_its_estimate`,
    /// `tests/program.rs` `prewarm_waits_out_a_low_vram_switch`.
    fn prewarm_vram(&mut self) -> crate::worker::prewarm::VramGate {
        use crate::scene::vram_estimate::Need;
        use crate::worker::prewarm::VramGate;
        if self.vram.hold.is_some() {
            return VramGate::Held("low VRAM hold");
        }
        if self.vram.note.is_some() {
            return VramGate::Held("low VRAM switch");
        }
        if self.stepped() {
            return VramGate::NoReading;
        }
        // nothing to judge (a job asked for later is judged at the next sync)
        let Some((path, dir)) = self.host.prewarm_front_job() else {
            return VramGate::Waiting;
        };
        let (path, dir) = (path.to_string(), dir.to_string());
        let need = match self.item_need(&path, Some(&dir)) {
            (Some(n), _) => Some((n, "measured")),
            (None, Need::Known(n)) => Some((n, "estimate")),
            // still being read: judged at a later sync, never on the guess
            (None, Need::Pending) => None,
            (None, Need::Unknown) => Some((VRAM_SCENE_GUESS_MIB, "guess")),
        };
        // The sampler's interval (`vram::INTERVAL`, 1 s) is under the prewarm's settle (2 s of
        // nothing loading): the reading judged was taken after the last load came up. One older
        // than a few intervals (a loop stall, a sampler that stopped and starts again) is no
        // reading: another program may have taken the memory since.
        let fresh = self.vram.timing.interval * 3;
        match &self.vram.last {
            None => VramGate::Waiting,
            Some((at, _)) if at.elapsed() > fresh => VramGate::Waiting,
            Some((_, Err(_))) => VramGate::NoReading,
            Some((_, Ok(s))) => match need {
                None => VramGate::Waiting,
                Some((need_mib, need_by)) => VramGate::Room {
                    room_mib: s.free_mib - self.vram.low.reserve().unwrap_or(0.0),
                    need_mib,
                    need_by,
                },
            },
        }
    }

    /// `switch` mode's lighter item for `hello` / `state` (`vram_switch`): `{program, from, to}`
    /// while its rotation shows or brings it, else null.
    pub(crate) fn vram_switch_info(&self) -> Option<VramSwitchInfo> {
        self.vram.note.as_ref().map(|n| VramSwitchInfo {
            program: n.program.clone(),
            from: n.from.clone(),
            to: n.to.clone(),
            reason: "low_vram",
        })
    }

    /// What the low-VRAM hold never reopens nor reserves memory for: the sources on their way
    /// out — replaced by a live transition (`Transitions::replaced_sources`), in its graveyard,
    /// retired (`pending_destroy`, a `stop` among them) — and suspended ids whose node went.
    fn vram_gone(&self) -> BTreeSet<String> {
        let mut gone = self.tr.replaced_sources(&self.graph);
        gone.extend(self.tr.held_sources().1);
        gone.extend(self.pending_destroy.iter().map(|(_, id, _)| id.clone()));
        gone.extend(
            self.host
                .suspended_ids()
                .into_iter()
                .filter(|id| self.graph.kind_of(id) != Some(NodeKind::Source)),
        );
        gone
    }

    /// No hold, yet a source the last one kept as a still because it was being replaced is
    /// wanted again (its switch failed or was cancelled): it reopens now.
    fn vram_reopen_kept(&mut self) {
        if self.vram.hold.is_some() || self.host.suspended_ids().is_empty() {
            return;
        }
        let gone = self.vram_gone();
        if self.host.suspended_ids().iter().all(|id| gone.contains(id)) {
            return;
        }
        let reopened = self.host.resume_media(&gone);
        forget_held_ends(&mut self.tr, &reopened);
        log::event(
            "vram",
            Level::Info,
            "vram.resuming",
            None,
            json!({ "sources": reopened, "reason": "wanted_again" }),
        );
    }

    /// While the hold is `Held`: keep its reserve to the sources that can still come back
    /// (re-judged on every tick, so a switch, a destroy or a replace counts at once, never
    /// waiting for a timer), and say what it holds and why (`vram.held`) whenever that
    /// changes. Guards: `tests/api.rs::low_vram_apply_while_held_plays_once_memory_allows`,
    /// `low_vram_replaced_source_drops_its_reserve`.
    fn vram_follow_hold(&mut self) {
        if !self
            .vram
            .hold
            .as_ref()
            .is_some_and(|h| matches!(h.phase, HoldPhase::Held))
        {
            return;
        }
        let gone = self.vram_gone();
        let sample = match &self.vram.last {
            Some((at, Ok(s))) => Some((*at, s.clone())),
            _ => None,
        };
        let settle = self.vram.timing.settle;
        let h = self.vram.hold.as_ref().expect("held");
        let held: Vec<String> = if h.mode != "pause" {
            self.host
                .suspended_ids()
                .into_iter()
                .filter(|id| !gone.contains(id))
                .collect()
        } else {
            self.host.media_ids()
        };
        let shares = match (&h.shares, &h.stopped, &sample) {
            (None, Some((at, ids)), Some((t, s))) if *t >= *at + settle => {
                self.vram_shares(&h.engaged, ids, s)
            }
            _ => None,
        };
        let h = self.vram.hold.as_mut().expect("held");
        if shares.is_some() {
            h.shares = shares;
        }
        h.suspended = held.clone();
        let Some((_, s)) = sample else {
            return;
        };
        if let Some(sh) = &h.shares {
            let r: f64 = held.iter().filter_map(|id| sh.get(id)).sum();
            if h.reserve != Some(r) {
                h.reserve = Some(r);
                let now = Instant::now().saturating_duration_since(self.started);
                self.vram.low.set_reserve(now, s.total_mib, s.free_mib, r);
            }
        }
        let needed = crate::vram::resume_mib(s.total_mib) + self.vram.low.reserve().unwrap_or(0.0);
        let h = self.vram.hold.as_mut().expect("held");
        let key = (held.clone(), needed.round() as i64);
        // Said once per hold (and again when what it holds changes): free VRAM drifts every sample,
        // so a re-announce on every move would fill the event log through a long hold. Its
        // moving numbers go to subscribers only (`vram.waiting`, Debug: never the file or the ring),
        // once needed or free moved by `VRAM_HELD_FREE_STEP`. Guard: `tests/api.rs::low_vram_stop_clears_the_hold`.
        let first = h.announced.as_ref().is_none_or(|(k, _)| k.0 != key.0);
        let moved = h.announced.as_ref().is_some_and(|(k, free)| {
            k.1 != key.1 || (free - s.free_mib).abs() >= VRAM_HELD_FREE_STEP
        });
        if first || moved {
            h.announced = Some((key, s.free_mib));
            let (level, kind) = if first {
                (Level::Warn, "vram.held")
            } else {
                (Level::Debug, "vram.waiting")
            };
            log::event(
                "vram",
                level,
                kind,
                None,
                log::fields_of(&VramHeldEvent {
                    sources: held,
                    reason: "low_vram",
                    mode: h.mode,
                    stand_in: h.stand_in,
                    free_mib: s.free_mib,
                    needed_mib: needed,
                    total_mib: s.total_mib,
                }),
            );
        }
    }

    /// Each stopped source's part of the reserve, from a sample taken `settle` after the stop:
    /// with per-process numbers a scene gets its worker's VRAM at the engage, and what the
    /// compositor freed (its use then − now) plus the spare's is split over the rest (the
    /// videos and images it decoded; over the scenes when there are none); without them the
    /// rule's measured reserve is split evenly. `None` = not measurable yet.
    fn vram_shares(
        &self,
        engaged: &EngagedUse,
        stopped: &[String],
        s: &crate::vram::Sample,
    ) -> Option<BTreeMap<String, f64>> {
        let mut shares = BTreeMap::new();
        if stopped.is_empty() {
            return Some(shares);
        }
        match (&engaged.procs, &s.procs) {
            (Some(then), Some(now)) => {
                let use_of = |m: &BTreeMap<u32, f64>, p: u32| m.get(&p).copied().unwrap_or(0.0);
                for (id, pid) in &engaged.scenes {
                    if stopped.contains(id) {
                        shares.insert(id.clone(), use_of(then, *pid));
                    }
                }
                let me = std::process::id();
                let pool = (use_of(then, me) - use_of(now, me)).max(0.0)
                    + engaged.spare.map_or(0.0, |p| use_of(then, p));
                let rest: Vec<String> = stopped
                    .iter()
                    .filter(|id| !shares.contains_key(*id))
                    .cloned()
                    .collect();
                let over = if rest.is_empty() {
                    shares.keys().cloned().collect()
                } else {
                    rest
                };
                let each = pool / over.len().max(1) as f64;
                for id in over {
                    *shares.entry(id).or_insert(0.0) += each;
                }
            }
            _ => {
                let total = self.vram.low.reserve()?;
                let each = total / stopped.len() as f64;
                for id in stopped {
                    shares.insert(id.clone(), each);
                }
            }
        }
        Some(shares)
    }

    /// The hold for `hello` / `state` (`vram_hold`): what it keeps from playing, why, and how much
    /// free VRAM it waits for (`needed_mib` = the resume bar + the reserve); null when none.
    pub(crate) fn vram_hold_info(&self) -> Option<VramHoldInfo> {
        let h = self.vram.hold.as_ref()?;
        let s = match &self.vram.last {
            Some((_, Ok(s))) => Some(s),
            _ => None,
        };
        Some(VramHoldInfo {
            reason: "low_vram",
            stand_in: h.stand_in,
            mode: h.mode,
            phase: h.phase.name(),
            sources: h.suspended.clone(),
            free_mib: s.map(|s| s.free_mib),
            needed_mib: s.map(|s| {
                crate::vram::resume_mib(s.total_mib) + self.vram.low.reserve().unwrap_or(0.0)
            }),
            since_ms: h.since.elapsed().as_secs_f64() * 1e3,
        })
    }

    /// `stop` ended the session: the hold goes at once (nothing it suspended can come back) and
    /// the rule starts over, so the next wallpaper is judged on its own. Guard:
    /// `tests/api.rs::low_vram_stop_clears_the_hold`.
    fn vram_clear(&mut self, reason: &str) {
        let Some(h) = self.vram.hold.take() else {
            return;
        };
        self.vram
            .low
            .release(Instant::now().saturating_duration_since(self.started));
        let gone = self.vram_gone();
        let reopened = self.host.resume_media(&gone);
        forget_held_ends(&mut self.tr, &reopened);
        log::event(
            "vram",
            Level::Info,
            "vram.released",
            None,
            log::fields_of(&VramReleasedEvent {
                reason: reason.to_string(),
                sources: h.suspended,
                reopened: Some(reopened),
                held_ms: h.since.elapsed().as_secs_f64() * 1e3,
                mode: h.mode,
            }),
        );
        let _ = self
            .graph
            .set_observed(&p("player.vram_low_active"), PropValue::Bool(false));
        self.update_player_paused();
    }

    /// The per-scene limit on one sample: a worker over it for `scene_hold` is stopped.
    fn scene_vram_guard(
        &mut self,
        s: &crate::vram::Sample,
        limit: f64,
        scene_pids: &[(String, u32)],
        at: Instant,
    ) {
        if limit <= 0.0 {
            self.vram.over_since.clear();
            return;
        }
        let hold = self.vram.timing.scene_hold;
        for (id, pid) in scene_pids {
            let used = s.procs.as_ref().and_then(|m| m.get(pid)).copied();
            match used {
                Some(u) if u > limit => {
                    let since = *self.vram.over_since.entry(id.clone()).or_insert(at);
                    if at.saturating_duration_since(since) >= hold {
                        self.vram.over_since.remove(id);
                        if let Some(sc) = self.host.scene_mut(id) {
                            sc.stop_for_vram(u, limit);
                        }
                    }
                }
                _ => {
                    self.vram.over_since.remove(id);
                }
            }
        }
        self.vram
            .over_since
            .retain(|id, _| scene_pids.iter().any(|(i, _)| i == id));
    }

    fn vram_engage(&mut self, mode: &'static str, s: &crate::vram::Sample, engaged: EngagedUse) {
        log::event(
            "vram",
            Level::Warn,
            "vram.low",
            None,
            json!({
                "mode": mode,
                "free_mib": s.free_mib,
                "total_mib": s.total_mib,
                "low_mib": crate::vram::low_mib(s.total_mib),
                "resume_mib": crate::vram::resume_mib(s.total_mib),
                "resume_hold_ms": self.vram.low.resume_hold().as_millis() as u64,
            }),
        );
        let now = Instant::now();
        self.vram_note_end("low_again");
        match &mut self.vram.hold {
            // Still holding from a release in progress: back to holding.
            Some(h) => {
                h.mode = mode;
                h.stand_in = None;
                if !matches!(h.phase, HoldPhase::Held) || !h.suspended.is_empty() {
                    h.phase = HoldPhase::Pausing { at: now };
                }
                h.engaged = engaged;
                h.stopped = None;
                h.shares = None;
                h.reserve = None;
                h.released = None;
            }
            None => {
                self.vram.hold = Some(VramHold {
                    mode,
                    phase: HoldPhase::Pausing { at: now },
                    since: now,
                    suspended: Vec::new(),
                    engaged,
                    stopped: None,
                    shares: None,
                    reserve: None,
                    announced: None,
                    released: None,
                    stand_in: None,
                    estimates_asked: false,
                    reading_since: None,
                });
            }
        }
        let _ = self
            .graph
            .set_observed(&p("player.vram_low_active"), PropValue::Bool(true));
        self.update_player_paused();
    }

    fn vram_release(&mut self, reason: &str, s: Option<&crate::vram::Sample>) {
        let Some(h) = &mut self.vram.hold else {
            return;
        };
        log::event(
            "vram",
            Level::Info,
            "vram.recovered",
            None,
            json!({
                "reason": reason,
                "free_mib": s.map(|s| s.free_mib),
                "total_mib": s.map(|s| s.total_mib),
                "held_ms": h.since.elapsed().as_secs_f64() * 1e3,
                "mode": h.mode,
            }),
        );
        h.phase = HoldPhase::Resuming { at: Instant::now() };
        h.released = Some(reason.to_string());
        // A source being replaced stays the still it is (it never reopens to be dropped): to an
        // `align: end` switch off it, it has ended.
        let gone = self.vram_gone();
        let now = self.now();
        for id in self.host.suspended_ids() {
            if gone.contains(&id) {
                self.tr.note_ended(&self.graph, &id, now);
            }
        }
        let reopened = self.host.resume_media(&gone);
        forget_held_ends(&mut self.tr, &reopened);
        // what resumes is what reopened (a source switched off or replaced stays its still)
        if let Some(h) = self.vram.hold.as_mut().filter(|h| h.mode != "pause") {
            h.suspended = reopened.clone();
        }
        if !reopened.is_empty() {
            log::event(
                "vram",
                Level::Info,
                "vram.resuming",
                None,
                json!({ "sources": reopened }),
            );
        }
    }

    /// Move the hold on: `Pausing` → (`stop`: once every pause gate ramped out, the media
    /// suspended) `Held`; `Resuming` → done once the reopened sources showed a frame (or
    /// `VRAM_RESUME_WAIT`), the pause let go. A mode change while held applies at once.
    fn drive_vram_hold(&mut self, mode: &'static str) {
        let switch = self.vram.hold.as_ref().is_some_and(|h| {
            matches!(h.phase, HoldPhase::Held) && h.mode != mode && mode != "off"
        });
        let gone = if switch && mode == "pause" {
            self.vram_gone()
        } else {
            BTreeSet::new()
        };
        let Some(h) = &mut self.vram.hold else {
            return;
        };
        if switch {
            // stop → pause: give the sources back, stay paused; pause → stop: free now; stop ↔
            // switch: both free, so only the mode changes (and a still found for `switch` goes).
            let both_free = h.mode != "pause" && mode != "pause";
            h.mode = mode;
            if mode != "switch" {
                h.stand_in = None;
            }
            if mode == "pause" {
                h.suspended.clear();
                h.stopped = None;
                h.shares = None;
                let reopened = self.host.resume_media(&gone);
                forget_held_ends(&mut self.tr, &reopened);
            } else if !both_free {
                h.phase = HoldPhase::Pausing { at: Instant::now() };
            }
        }
        let gates_settled = !self
            .pause_gates
            .values()
            .any(|g| matches!(g, PauseGate::Pausing { .. }));
        match h.phase {
            HoldPhase::Pausing { at } => {
                if h.mode == "pause" {
                    h.phase = HoldPhase::Held;
                } else if gates_settled
                    && at.elapsed() >= ANTICLICK + AUDIO_SETTLE_TAIL
                    && (!self.tr.effect_on_screen() || at.elapsed() >= VRAM_EFFECT_WAIT)
                {
                    let ids = self.host.suspend_media(&self.gfx);
                    log::event(
                        "vram",
                        Level::Warn,
                        "vram.stopped",
                        None,
                        json!({ "sources": ids, "ms": at.elapsed().as_secs_f64() * 1e3 }),
                    );
                    let h = self.vram.hold.as_mut().expect("held");
                    h.suspended.extend(ids.iter().cloned());
                    h.stopped = Some((Instant::now(), ids));
                    h.phase = HoldPhase::Held;
                }
            }
            HoldPhase::Held => {}
            HoldPhase::Resuming { at } => {
                let pending = self.host.resuming_count();
                if pending == 0 || at.elapsed() >= VRAM_RESUME_WAIT {
                    let since = h.since;
                    let resumed = std::mem::take(&mut h.suspended);
                    let reason = h.released.take().unwrap_or_else(|| "free".into());
                    let held_mode = h.mode;
                    self.vram.hold = None;
                    log::event(
                        "vram",
                        Level::Info,
                        "vram.resumed",
                        None,
                        json!({
                            "sources": resumed,
                            "pending": pending,
                            "resume_ms": at.elapsed().as_secs_f64() * 1e3,
                            "held_ms": since.elapsed().as_secs_f64() * 1e3,
                        }),
                    );
                    log::event(
                        "vram",
                        Level::Info,
                        "vram.released",
                        None,
                        log::fields_of(&VramReleasedEvent {
                            reason: reason.clone(),
                            sources: resumed.clone(),
                            reopened: None,
                            held_ms: since.elapsed().as_secs_f64() * 1e3,
                            mode: held_mode,
                        }),
                    );
                    let _ = self
                        .graph
                        .set_observed(&p("player.vram_low_active"), PropValue::Bool(false));
                    self.update_player_paused();
                }
            }
        }
    }

    /// The bus lost its PipeWire connection (down — sources go to mpv's
    /// default device so they keep playing) or was re-created after one (up, a new
    /// generation — every source back onto the bus, the meter resumes on its own). Every
    /// hosted mpv source gets an async `audio-device` set, new ones open with the route.
    fn track_bus_route(&mut self) {
        let Some(bus) = &self.audio.bus else {
            return;
        };
        let route = bus.route();
        if route == self.bus_route {
            return;
        }
        let dev = route.0.then(|| bus.device());
        self.bus_route = route;
        let ids = self.host.set_audio_route(dev.clone());
        // The re-route rebuilds each source's audio chain (its output died with the
        // server): invariant #8 — silent until its audio really flows, then 30 ms in, on
        // its own `gain.pause` slot (a player-pause gate, if one is open, owns that slot and
        // its resume does the same).
        let now = self.now();
        let mut held = 0;
        for id in &ids {
            // Down: the server is gone, nothing can flow until it's back (and the bus with
            // it — the up re-route holds the ramp then).
            if !route.0
                || self.player_paused
                || self.pause_gates.contains_key(id)
                || self.bool_prop(id, "paused")
                || !onset::has_audio(&self.graph, id)
            {
                continue;
            }
            let _ = self
                .graph
                .set(&p(&format!("{id}.gain.pause")), PropValue::F64(SILENT_DB));
            self.onsets.schedule(
                &self.graph,
                &mut self.anim,
                PendingOnset {
                    id: id.clone(),
                    slot: "pause",
                    from: 0.0,
                    to: 1.0,
                    dur: STOP_RAMP,
                    curve: Curve::Linear,
                    requested: now,
                    corr: None,
                },
                now,
            );
            held += 1;
        }
        log::event(
            "audio",
            Level::Info,
            "audio.bus.sources_rerouted",
            None,
            json!({ "device": dev.unwrap_or_else(|| "auto".into()), "sources": ids.len(),
                    "onsets_held": held, "generation": route.1 }),
        );
    }

    /// Every scene's new envelope entries into [`dropout::SceneEnvelopes`] (dead
    /// scenes linger for their post-roll analysis, then go).
    fn record_scene_envelopes(&mut self) {
        let Some(now) = log::mono_now() else { return };
        let ids = self.host.scene_ids();
        self.record_scene_envelopes_of(ids.iter().map(String::as_str));
        self.scene_envelopes.retain_live(&ids, now);
    }

    fn record_scene_envelopes_of<'a>(&mut self, ids: impl Iterator<Item = &'a str>) {
        let Some(now) = log::mono_now() else { return };
        for id in ids {
            if let Some(sc) = self.host.scene_mut(id) {
                let env = sc.take_envelope();
                if !env.is_empty() {
                    self.scene_envelopes.record(id, env, now);
                }
            }
        }
    }

    /// One `effective_gain_db` reading per live `Source` node per tick, on the log's
    /// real `t_mono_ms` clock — **not** `self.now()`, which may be the stepped/virtual
    /// clock and would disagree with the bus meter's real-time samples.
    fn record_gain_history(&mut self) {
        let t = log::mono_now().unwrap_or_default();
        self.gain_history.record(t, self.graph.source_gains_db());
    }

    /// The second half of a tick: update sources, run the recipes on every source event
    /// since the last tick, compose + present every output.
    fn finish_tick(&mut self, before: Spent, sync: Duration) {
        let t = Stretch::start();
        let now = self.now();
        self.update_sources();
        let t_tr = Instant::now();
        let evs = std::mem::take(&mut self.src_events);
        self.drive_onsets(&evs, now);
        self.tr.tick(&mut self.graph, &mut self.anim, &evs, now);
        // Already in the event log → subscribers via the tap; the dropout probe
        // also watches for Started/Done here to track each transition's audio window.
        let mut tr_events = std::mem::take(&mut self.tr_backlog);
        let drained = self.tr.drain_events();
        self.note_scheduled(&drained);
        tr_events.extend(drained);
        self.record_dropout_windows(&tr_events);
        self.tick_programs(&tr_events, &evs, self.rotation_now());
        self.settle_awaiting();
        self.tick_skipped();
        self.refresh_srcs();
        // Resolve any `AwaitingFlow` gate against this tick's events —
        // the other half runs earlier, from `sync_sources` (see its doc).
        self.drive_pause_gates_post_update(&evs);
        let tr_d = t_tr.elapsed();
        let t_r = Instant::now();
        self.render();
        let render_d = t_r.elapsed();
        let total = before + t.elapsed();
        let mut phases = Map::new();
        let ms = |d: Duration| json!(d.as_secs_f64() * 1000.0);
        phases.insert("sync_ms".into(), ms(sync));
        phases.insert("transitions_ms".into(), ms(tr_d));
        phases.insert("render_ms".into(), ms(render_d));
        phases.insert("total_ms".into(), ms(total.wall));
        let open = self.host.take_open_time();
        self.stats.record(total, open, phases);
    }

    fn run_anims(&mut self, now: Duration) {
        let mut moved = BTreeSet::new();
        for (path, v) in self.anim.tick(now) {
            if !redraw::audio_only(&path) {
                moved.insert(redraw::node_of(&path).to_string());
            }
            // Not a `picture_rev` move: only the outputs showing the node redraw (below).
            if let Err(e) = self.graph.set_animated(&path, PropValue::F64(v)) {
                // The node went away under the animation (destroyed, output unplugged).
                self.anim.cancel_target(&path);
                log::event(
                    "runtime",
                    Level::Debug,
                    "anim.dropped",
                    None,
                    json!({ "path": path.0, "error": e.to_string() }),
                );
            }
        }
        // Teardown ramps on the unpaused base clock (gain-only, never a redraw).
        for (path, v) in self.teardown_anim.tick(self.base_now()) {
            if self.graph.set_animated(&path, PropValue::F64(v)).is_err() {
                self.teardown_anim.cancel_target(&path);
            }
        }
        self.teardown_anim.finished();
        // user-setting ramps on the unpaused clock too (`setting_anim`)
        for (path, v) in self.setting_anim.tick(self.base_now()) {
            if self.graph.set_animated(&path, PropValue::F64(v)).is_err() {
                self.setting_anim.cancel_target(&path);
            }
        }
        // An animation on a node that is gone never emits again (a placeholder that
        // never started would otherwise sit — and keep the gain timer armed — forever).
        let g = &self.graph;
        let alive = |p: &PropPath| g.kind_of(redraw::node_of(p)).is_some();
        self.anim.retain_targets(alive);
        self.teardown_anim.retain_targets(alive);
        self.setting_anim.retain_targets(alive);
        self.redraw.mark_nodes(self.routes.of(&self.graph), &moved);
        let done: Vec<_> = self
            .anim
            .finished()
            .into_iter()
            .chain(self.setting_anim.finished())
            .collect();
        for (_, corr) in done {
            if let Some(c) = corr
                && c.0.starts_with("an-")
            {
                log::event("runtime", Level::Info, "anim.done", Some(c), json!({}));
            }
        }
    }

    /// Drain the transition outbox outside the tick (already logged → subscribers via the
    /// tap); the programs get these events with the next tick's.
    pub(crate) fn stash_tr_events(&mut self) {
        let evs = self.tr.drain_events();
        self.note_scheduled(&evs);
        self.tr_backlog.extend(evs);
    }

    /// The programs' tick (loop order, module docs: after `Transitions::tick`, before
    /// `refresh_srcs`) and the switches it asks for.
    fn tick_programs(
        &mut self,
        tr_events: &[crate::recipes::TransitionEvent],
        src_events: &[(String, SourceEvent)],
        now: Duration,
    ) {
        if self.programs.is_empty() {
            return;
        }
        let no_output = self.graph.ids_of(NodeKind::Output).is_empty();
        let parked = self.parked.as_ref().map(|pk| pk.id.clone());
        let owned = parked
            .as_deref()
            .and_then(|id| self.programs.showing(id))
            .is_some();
        let empty: BTreeSet<String> = self
            .programs
            .aliases()
            .into_iter()
            .filter(|a| !self.any_in_use(a))
            .collect();
        // the parked wallpaper's program goes on under `while_parked`; every other one holds.
        // A parked wallpaper no program shows (a commit not seen yet) counts as All's, unless it is
        // another group's. Guard: `tests/supervise.rs::a_playlist_leaves_the_other_screens_wallpaper_alone`.
        let alls = self.parked.as_ref().is_none_or(|pk| pk.is_for("all", &self.graph, &self.out_props));
        let set_state = |cfg: &ProgCfg, cur: Option<&str>| {
            if no_output {
                let owner = match (&parked, cur) {
                    (Some(pk), Some(c)) if pk == c => true,
                    _ => !owned && alls && matches!(cfg.outputs.as_str(), "out:*" | "outs:all"),
                };
                SetState::Parked { owner }
            } else if empty.contains(&cfg.outputs) {
                SetState::Empty
            } else {
                SetState::Shown
            }
        };
        let active: Vec<(CorrId, Vec<String>)> =
            self.tr.status().into_iter().map(|s| (s.corr, s.outputs)).collect();
        let held = self.player_paused() || self.held();
        // the aliases with an output whose rejoin waits (`rejoin_due`) or whose group's switch
        // is still to come (`awaiting_switch`): what it shows is the group it left, not another
        // client's switch
        let rejoining: BTreeSet<String> = self
            .programs
            .aliases()
            .into_iter()
            .filter(|a| {
                self.graph.resolve(a).iter().any(|o| {
                    o.strip_prefix("out:")
                        .is_some_and(|c| {
                            self.rejoin_due.contains_key(c) || self.awaiting_switch.contains_key(c)
                        })
                })
            })
            .collect();
        let unopened = self.unopened();
        let skipped: BTreeSet<String> = self.skipped.keys().cloned().collect();
        let cat = &self.cat;
        let acts = self.programs.tick(
            &mut self.graph,
            tr_events,
            src_events,
            now,
            &set_state,
            &active,
            held,
            &rejoining,
            &unopened,
            &skipped,
            &|id| cat.defaults(id),
        );
        self.run_program_actions(acts);
        if !self.rejoin_due.is_empty() {
            self.retry_rejoins();
        }
    }

    /// Run what a program asks for — through the same `Transitions::start` the `transition`
    /// verb uses (or `transition_parked` with no output). The last switch started: its corr
    /// and B's path (a verb's reply).
    pub(crate) fn run_program_actions(
        &mut self,
        acts: Vec<ProgramAction>,
    ) -> Option<(CorrId, String)> {
        if acts.is_empty() {
            return None;
        }
        let mut last = None;
        for a in acts {
            match a {
                ProgramAction::Start { id, req, step, reason } => {
                    let path = step.path.clone();
                    let parked = (req.outputs.starts_with("out:")
                        || req.outputs.starts_with("outs:"))
                        && self.graph.ids_of(NodeKind::Output).is_empty();
                    let (on, position) = (req.outputs.clone(), req.to.get("position").and_then(Value::as_f64));
                    // on every output, only its start is a choice made for the gone ones too. Guard:
                    // `tests/supervise.rs::a_playlist_moving_on_leaves_a_gone_screens_wallpaper_alone`
                    let chosen = (reason == Reason::Play || req.outputs != "out:*").then(|| req.outputs.clone());
                    let res = if parked {
                        self.transition_parked(req).map(|(c, b)| (c, Some(b)))
                    } else {
                        let (outputs, end) = (req.outputs.clone(), req.align == Align::End);
                        self.start_switch(&outputs, end, |rt| {
                            let now = rt.now();
                            rt.tr.start(req, &mut rt.graph, &mut rt.anim, now)
                        })
                        .map(|c| {
                            let b = self.tr.status().into_iter().find(|t| t.corr == c).map(|t| t.to);
                            (c, b)
                        })
                    };
                    let now = self.rotation_now();
                    match res {
                        Ok((corr, b)) => {
                            if let Some(outputs) = chosen {
                                forget_shown(&mut self.out_props, Some(&outputs));
                            }
                            self.programs.on_requested(
                                &id,
                                corr.clone(),
                                b,
                                step,
                                reason,
                                parked,
                                &self.graph,
                                now,
                            );
                            last = Some((corr, path));
                        }
                        Err(_) if !self.any_in_use(&on) => self.programs.on_no_output(&id, reason, position),
                        Err(e) => self.programs.on_request_failed(&id, step, &e, now),
                    }
                }
                ProgramAction::Cancel { corr } => {
                    let now = self.now();
                    let _ = self.tr.cancel(&corr, &mut self.graph, &mut self.anim, now);
                }
            }
        }
        self.stash_tr_events();
        self.refresh_srcs();
        last
    }

    /// Track each transition's audio window from its own
    /// `transition.started`/`.done` events, and — once `done` arrives, if `player.debug`
    /// is on — kick off the dropout probe's auto-trigger (never blocks: it only snapshots
    /// cheap data and spawns a worker thread, `probe::dropout::spawn_analysis`).
    fn record_dropout_windows(&mut self, events: &[crate::recipes::TransitionEvent]) {
        if events.is_empty() {
            return;
        }
        let mono = log::mono_now().unwrap_or_default();
        for ev in events {
            match &ev.kind {
                TransitionEventKind::Started { a, b, .. } => {
                    self.dropout_windows
                        .started(ev.corr.0.clone(), mono, a.clone(), b.clone());
                }
                TransitionEventKind::Done { .. } => {
                    self.dropout_windows.done(&ev.corr.0, mono);
                    if self.debug_mode() {
                        // Deferred until the window's post-roll is captured.
                        dropout::request_analysis(self, ev.corr.clone(), None);
                    }
                }
                _ => {}
            }
        }
    }

    /// Forward graph changes to the live sources (and keep the wake-fd registrations in
    /// line with the hosted sources).
    pub(crate) fn sync_sources(&mut self) {
        // A source created while auto-muted (a handler's `create`, a program's or a
        // transition's B) comes up at −96 — set before its first sync opens it.
        if self.automute.muted {
            self.automute_enforce();
        }
        // Catch a `player.paused` change promptly even between ticks/steps — this
        // runs after every dispatch (`after_dispatch`), not only on a timer/`step`, so a
        // plain `set` pushes the effective pause to every source at once (a no-op if
        // `tick`/`begin_step` already called this for `now`'s sake this iteration).
        self.update_player_paused();
        self.update_scene_assets();
        self.prune_pending();
        // A new source's `gain.heard` before its first sync opens it, as `gain.automute` above.
        self.update_heard();
        let changes = self.graph.drain_changes();
        if !changes.is_empty() || self.graph.picture_rev() != self.snap.seen_rev {
            self.snap.seen_rev = self.graph.picture_rev();
            self.snapshot_dirty();
        }
        if self.stepped() {
            for (path, v) in &changes {
                if let Some((id, prop)) = path.0.split_once('.')
                    && let Some(lt) = self.local.get_mut(id)
                {
                    match (prop, v) {
                        ("position", PropValue::F64(t)) => lt.reset = Some(*t),
                        ("path" | "scene_dir", _) => lt.reset = Some(0.0),
                        _ => {}
                    }
                }
            }
        }
        for (path, v) in &changes {
            if let Some((id, "layer")) = path.0.split_once('.')
                && let Some(name) = id.strip_prefix("out:")
                && let PropValue::Str(layer) = v
                && let Err(e) = self.backend.set_layer(name, layer)
            {
                log::event(
                    "output",
                    Level::Warn,
                    "output.layer_failed",
                    None,
                    json!({ "output": id, "layer": layer, "error": e }),
                );
            }
        }
        // `update_player_paused` already ran at the top of this tick/step, before `now`
        // was read for `run_anims` — a pause applied this iteration freezes it too.
        // The pause-ramp gate's exclusion set must land *before* `sync`
        // composes `player_paused` for every source — a tick that both applies the edge
        // and calls `sync` (every tick does) must never let `sync` see an un-excluded
        // newly-eligible id even once, or it pauses it instantly before the gate exists.
        let mut exclude = self.drive_pause_gates_pre_sync();
        // A source ramping out (retire) or into its park keeps playing into silence on
        // the unpaused clock — a pause landing mid-ramp must not cut it.
        exclude.extend(self.pending_destroy.iter().map(|(_, id, _)| id.clone()));
        if let Some(pk) = &self.parked
            && pk.settle_at.is_some()
        {
            exclude.insert(pk.id.clone());
        }
        self.host.set_pause_exclusions(exclude);
        // The spare scene worker: `player.scene_spare`, a new spare's start waits for every
        // transition to finish (its EGL setup would compete with the effect's frames), and a
        // rotation holding a scene starts one before its first scene plays.
        let spare_on = self.bool_prop("player", "scene_spare");
        self.host.set_spare_policy(
            spare_on,
            self.tr.bounds().0 == 0,
            self.programs.rotation_scenes(),
        );
        // The rotations' scenes are built ahead of their first apply (`worker::prewarm`).
        let programs = &self.programs;
        self.host.prewarm_rotation(|| programs.scene_jobs());
        let gate = self.prewarm_vram();
        let judged = self.host.prewarm_front_key();
        self.host.set_prewarm_vram(gate, judged);
        self.synced_demand_rev = self.graph.demand_rev();
        self.host
            .sync(&self.gfx, &self.graph, &changes, self.player_paused);
        self.sync_wake_regs();
        self.arm_gain_timer_if_needed();
    }

    /// Arms the fast (≥ 1 kHz) gain-only timer if it isn't already and
    /// at least one `gain.*` animation exists *or* a pause gate is mid-ramp (the
    /// gate's own ramp isn't an Animator animation at all, so it needs its
    /// own arming condition — `has_active_pause_gate_ramp`). A no-op under the stepped
    /// clock (`self.stepped()`) — gains there are evaluated at step boundaries exactly
    /// like every other property (`begin_step`'s own `run_anims` call), never between
    /// them; there's no "real time" for a 1 ms timer to tick against anyway (and a
    /// gate never exists under stepped either, `docs/player/invariants.md` #7). Called from
    /// `sync_sources` (both the main tick's own call and `after_dispatch`'s), so a gain
    /// animation a handler just added (`animate`, `transition`) or the recipe just added
    /// (`Transitions::tick`, one loop iteration later) is armed promptly. Cheap when
    /// it's a no-op: one bounded scan of the `Animator`'s own (small) entry list plus
    /// one of `pause_gates` (equally small), no allocation.
    pub(crate) fn arm_gain_timer_if_needed(&mut self) {
        if self.gain_timer_armed || self.stepped() || !self.gain_work_pending() {
            return;
        }
        self.gain_timer_armed = true;
        if let Err(e) = self.handle.insert_source(
            Timer::from_duration(GAIN_TICK_PERIOD),
            |deadline, _, rt: &mut Runtime| rt.gain_fast_tick(deadline),
        ) {
            self.gain_timer_armed = false;
            log::event(
                "runtime",
                Level::Warn,
                "loop.gain_timer_failed",
                None,
                json!({ "error": e.to_string() }),
            );
        }
    }

    /// Whether the fast gain timer has anything to push: a gain
    /// animation that is live **and moving** — started or starting within one main tick
    /// (the next main tick re-checks), and not frozen by the player pause (the main
    /// Animator's clock stops then; a teardown ramp's doesn't) — or a pause gate mid-ramp.
    /// A placeholder far in the future (a restored source's fade-in before `Ready`) or a
    /// transition paused mid-ramp no longer keeps 1000 wakeups/s going.
    fn gain_work_pending(&self) -> bool {
        let horizon = self.tick_period;
        (!self.player_paused && self.anim.has_live_gain(self.now(), horizon))
            || self.teardown_anim.has_live_gain(self.base_now(), horizon)
            || self.setting_anim.has_live_gain(self.base_now(), horizon)
            || self.has_active_pause_gate_ramp()
    }

    /// One fire of the fast gain timer — evaluates only `gain.*` animations at the
    /// current (pause-adjusted) [`Runtime::now`], `graph.set`s each, then forwards just
    /// those changes straight to their hosted sources (`SourceHost::push_gain`, the same
    /// direct-apply bypass pattern as the pause gate's `force_paused`) instead of
    /// the ordinary per-tick `sync` — which would also scan for opened/gone sources and
    /// compose `player_paused`, neither of which a gain push needs — then removes them
    /// from the pending-changes queue (`Graph::drain_gain_changes`) so the next ordinary
    /// `sync_sources` never replays what this call already hand-delivered. The main
    /// timer keeps doing everything else at the output refresh (the loop order is unchanged — this
    /// timer only ever touches gain paths).
    ///
    /// **Pause (invariant #7).** While `player.paused`, [`Runtime::now`] is frozen
    /// (excised, never merely stopped-and-later-jumped) — calling `tick_gains` with an
    /// unchanged `now` would just keep re-emitting the same already-sent value, so
    /// *that* loop skips evaluating entirely while paused: zero Animator pushes for the
    /// whole pause. [`push_pause_gate_ramps`](Self::push_pause_gate_ramps) still runs
    /// unconditionally, though — a `Pausing` gate's ramp exists *because* the player is
    /// paused, and is deliberately wall-clock timed for exactly that reason.
    ///
    /// **Self-disarm.** The instant no `gain.*` animation remains *and* no pause gate
    /// is mid-ramp — including whichever of the two armed this very call, finishing on
    /// it — this returns `TimeoutAction::Drop`, removing its own calloop registration;
    /// `arm_gain_timer_if_needed` re-inserts a fresh one the next time either appears.
    fn gain_fast_tick(&mut self, deadline: Instant) -> TimeoutAction {
        self.stats.gain_ticks += 1;
        // A `set player.paused` reaching the graph and `Runtime::sync_sources` noticing
        // it (which is what actually freezes `now()` via `update_player_paused`) are two
        // separate steps in the main tick/`after_dispatch` path, but this timer is its
        // own calloop source: if it fires within the same dispatch batch as the client
        // request that just paused, *before* `after_dispatch` gets to run
        // `sync_sources`, the cached `self.player_paused` field would still read stale
        // (`false`) and `self.now()` would hand back the real, still-advancing clock
        // instead of the frozen one — exactly the race `drive_pause_gates_pre_sync`'s
        // own doc warns about for the gate. Calling this directly (cheap: one graph
        // read, a no-op if nothing changed) closes it the same way the main `tick()`
        // does as its own first line.
        self.update_player_paused();
        // Teardown ramps run on the unpaused clock — pushed whether paused or not.
        for (path, v) in self.teardown_anim.tick_gains(self.base_now()) {
            if self.graph.set_animated(&path, PropValue::F64(v)).is_err() {
                self.teardown_anim.cancel_target(&path);
            }
        }
        for (path, v) in self.setting_anim.tick_gains(self.base_now()) {
            if self.graph.set_animated(&path, PropValue::F64(v)).is_err() {
                self.setting_anim.cancel_target(&path);
            }
        }
        if !self.player_paused {
            let now = self.now();
            for (path, v) in self.anim.tick_gains(now) {
                if let Err(e) = self.graph.set_animated(&path, PropValue::F64(v)) {
                    // The node went away under the animation (destroyed, output
                    // unplugged) — same handling as `run_anims`.
                    self.anim.cancel_target(&path);
                    log::event(
                        "runtime",
                        Level::Debug,
                        "anim.dropped",
                        None,
                        json!({ "path": path.0, "error": e.to_string() }),
                    );
                }
            }
        }
        // The pause gate's own ramp is deliberately *not* an
        // Animator animation at all (its `Pausing` state exists only while
        // `player.paused` — which is exactly what freezes `Runtime::now()` — so it
        // has to be wall-clock timed) — `tick_gains` above never touches it. Push its
        // current value here too, unconditionally (never gated on `player_paused`: a
        // `Pausing` ramp runs *while* paused, and a `Resuming` one starts the instant
        // it's un-paused, which can be before the next main tick even notices).
        self.push_pause_gate_ramps();

        let gains = self.graph.drain_gain_changes();
        if !gains.is_empty() {
            let t_mono_ms = log::mono_now().unwrap_or_default().as_secs_f64() * 1000.0;
            for (path, v) in &gains {
                let Some((id, prop)) = path.0.split_once('.') else {
                    continue;
                };
                self.host.push_gain(id, prop, v);
                if let PropValue::F64(db) = v {
                    self.stats.record_gain_push(t_mono_ms, *db);
                }
            }
            // The dropout detector's `GainHistory` must be sampled at
            // the same (fast) rate as what's actually pushed, or its "expected"
            // envelope — held at the *coarse* bin's last recorded value for the
            // `drops` check (`gain_at`, nearest-previous) — goes stale mid-ramp:
            // measured on-machine, a 60 Hz `record_gain_history` (main tick only)
            // against a now-1 kHz-smooth real ramp produced false `drops` of 10–30 ms
            // / 16–52 dB at the exact point `GainLinear`'s dB curve steepens (most of
            // a linear-amplitude ramp's dB range lands in its last ~30% of progress —
            // invariant #2). Recording here too keeps the two in lockstep: only while
            // a gain animation or gate ramp is actually pushing (bounded bursts, same
            // lifetime as the fast timer itself), never a sustained 1 kHz cost.
            self.record_gain_history();
        }
        if !self.gain_work_pending() {
            self.gain_timer_armed = false;
            return TimeoutAction::Drop;
        }
        let next = deadline + GAIN_TICK_PERIOD;
        let now = Instant::now();
        TimeoutAction::ToInstant(if next <= now {
            now + GAIN_TICK_PERIOD
        } else {
            next
        })
    }

    /// Whether any pause gate is currently mid-ramp (`Pausing` or
    /// `Resuming`) — the fast gain timer's other arming condition alongside
    /// `Animator::has_live_gain`, since the gate's ramp isn't an Animator animation.
    fn has_active_pause_gate_ramp(&self) -> bool {
        self.pause_gates.values().any(PauseGate::flowing)
    }

    /// Pushes the current wall-clock-computed `gain.pause` value for every
    /// open `Pausing`/`Resuming` gate — the same formula (`PauseGate::ramp_db`)
    /// `drive_pause_gates_pre_sync` uses for its own per-tick write, so the two never
    /// disagree. State transitions stay `drive_pause_gates_pre_sync`'s job alone.
    fn push_pause_gate_ramps(&mut self) {
        for (id, st) in &self.pause_gates {
            if let Some(db) = st.ramp_db() {
                let _ = self
                    .graph
                    .set(&p(&format!("{id}.gain.pause")), PropValue::F64(db));
            }
        }
    }

    fn sync_wake_regs(&mut self) {
        let live: BTreeMap<String, RawFd> = self.host.wake_fds_by_id().into_iter().collect();
        let gone: Vec<String> = self
            .wake_regs
            .iter()
            .filter(|(id, (fd, _))| live.get(*id) != Some(fd))
            .map(|(id, _)| id.clone())
            .collect();
        for id in gone {
            if let Some((_, tok)) = self.wake_regs.remove(&id) {
                self.handle.remove(tok);
            }
        }
        for (id, fd) in live {
            if self.wake_regs.contains_key(&id) {
                continue;
            }
            // A dup: the registration owns its own fd, so the source closing its eventfd
            // can never leave a dangling (or reused-number) registration behind.
            let dup = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 0) };
            if dup < 0 {
                continue;
            }
            let owned = unsafe { OwnedFd::from_raw_fd(dup) };
            let src = Generic::new(owned, Interest::READ, Mode::Level);
            let woke: Rc<str> = Rc::from(id.as_str());
            match self.handle.insert_source(src, move |_, _, rt: &mut Runtime| {
                rt.wake_pending = true;
                if !rt.woken.iter().any(|w| Rc::ptr_eq(w, &woke)) {
                    rt.woken.push(woke.clone());
                }
                rt.stats.wakes += 1;
                Ok(PostAction::Continue)
            }) {
                Ok(tok) => {
                    self.wake_regs.insert(id, (fd, tok));
                }
                Err(e) => log::event(
                    "runtime",
                    Level::Warn,
                    "loop.register_failed",
                    None,
                    json!({ "id": id, "error": e.to_string() }),
                ),
            }
        }
    }

    /// Update every source (render pending frames, never blocks), log + collect events.
    pub(crate) fn update_sources(&mut self) {
        self.woken.clear();
        self.feed_visualisers();
        self.host.update(&self.gfx, &mut self.graph);
        self.record_scene_envelopes();
        self.after_update(true);
    }

    /// F6b: a wake's update — only the sources whose wake fd fired (`woken`); the
    /// per-source bookkeeping of every other source waits for the next tick.
    fn update_woken_sources(&mut self) {
        let woken = std::mem::take(&mut self.woken);
        self.feed_visualisers_of(Some(&woken));
        self.host.update_only(&self.gfx, &mut self.graph, &woken);
        self.record_scene_envelopes_of(woken.iter().map(|w| &**w));
        self.woken = woken;
        self.woken.clear();
        self.after_update(false);
    }

    /// What follows a source update: the redraw marks of the sources that changed, their
    /// events (logged, queued for the recipes); `all` = a full pass (also forgets the
    /// per-source state of sources that are gone).
    fn after_update(&mut self, all: bool) {
        self.place_first_pointers();
        let changed = self.host.take_changed();
        // A scene's new frame wakes each output at most at that output's
        // `eff(scene_fps, refresh)` (one worker serves every output showing it).
        let host = &self.host;
        let callbacks = self.backend.kind() == "wayland";
        self.redraw.mark_shown_gated(
            self.routes.of(&self.graph),
            &changed,
            Instant::now(),
            |src, _, route| scene_gate_period(host, src, route, callbacks),
        );
        let mut errored = false;
        for (id, ev) in self.host.events() {
            let (kind, level, fields) = match &ev {
                SourceEvent::Ready => ("source.ready", Level::Info, json!({ "id": id })),
                SourceEvent::Ended => ("source.ended", Level::Info, json!({ "id": id })),
                SourceEvent::Position(t) => {
                    ("source.position", Level::Debug, json!({ "id": id, "t": t }))
                }
                // SourceHost already logged these (`source.error`/`source.rejected`).
                SourceEvent::Error { reason } => ("", Level::Warn, json!({ "reason": reason })),
                SourceEvent::Rejected { prop, reason } => {
                    ("", Level::Warn, json!({ "prop": prop, "reason": reason }))
                }
                // Logged at debug — common (every un-pause) and only
                // interesting when hunting an onset-timeout.
                SourceEvent::AudioFlowing => {
                    ("source.audio_flowing", Level::Debug, json!({ "id": id }))
                }
            };
            if !kind.is_empty() {
                log::event("source", level, kind, None, fields);
            }
            let name = match &ev {
                SourceEvent::Ready => "ready".to_string(),
                SourceEvent::Ended => "ended".to_string(),
                SourceEvent::Position(t) => format!("position {t:.3}"),
                SourceEvent::Error { reason } => format!("error: {reason}"),
                SourceEvent::Rejected { prop, reason } => format!("rejected {prop}: {reason}"),
                SourceEvent::AudioFlowing => "audio_flowing".to_string(),
            };
            self.last_event.insert(id.clone(), name);
            // A source that broke (a scene past its restart budget is saved
            // `broken`) is news for the snapshot even when no graph change came with it.
            errored |= matches!(ev, SourceEvent::Error { .. });
            self.src_events.push((id, ev));
        }
        if errored {
            self.snapshot_dirty();
        }
        if all {
            self.last_event
                .retain(|id, _| self.graph.kind_of(id) == Some(NodeKind::Source));
            self.fade_in
                .retain(|id, _| self.graph.kind_of(id) == Some(NodeKind::Source));
        }
    }

    /// Resolve this iteration's held onsets — the runtime's own
    /// (`onsets`: unpark) and every restored source's fade-in (`fade_in`), which starts
    /// once the source is `Ready` **and** its audio flows (or `ONSET_TIMEOUT` after
    /// `Ready`; at once for a source with no audio). A restored source that errors
    /// instead has its placeholder dropped.
    fn drive_onsets(&mut self, evs: &[(String, SourceEvent)], now: Duration) {
        let g = &self.graph;
        self.onsets
            .retain(|id| g.kind_of(id) == Some(NodeKind::Source));
        self.onsets.tick(evs, &mut self.anim, now, "runtime");
        self.show_pending(evs);
        if self.fade_in.is_empty() {
            return;
        }
        // one standing by behind a switch stays silent until it shows
        let behind: BTreeSet<String> = self
            .skipped
            .keys()
            .filter(|id| !self.shown_anywhere(id))
            .cloned()
            .collect();
        let mut start = Vec::new();
        let mut failed = Vec::new();
        for (id, w) in self.fade_in.iter_mut() {
            for (eid, ev) in evs {
                if eid != id {
                    continue;
                }
                match ev {
                    SourceEvent::Ready => {
                        w.ready_at.get_or_insert(now);
                    }
                    SourceEvent::AudioFlowing => w.flowed = true,
                    SourceEvent::Error { .. } => failed.push(id.clone()),
                    _ => {}
                }
            }
            let Some(ready_at) = w.ready_at else {
                continue;
            };
            if behind.contains(id) {
                continue;
            }
            let no_audio = !onset::has_audio(&self.graph, id);
            if w.flowed || no_audio {
                start.push((id.clone(), if no_audio { "no_audio" } else { "flowed" }));
            } else if now >= ready_at + ONSET_TIMEOUT {
                log::event(
                    "runtime",
                    Level::Warn,
                    "runtime.onset_timeout",
                    Some(CorrId(RESTORE_FADE.into())),
                    json!({ "id": id, "slot": "anticlick" }),
                );
                start.push((id.clone(), "timeout"));
            }
        }
        for id in failed {
            self.fade_in.remove(&id);
            if self.restore_fade_pending(&id) {
                self.anim.cancel_target(&p(&format!("{id}.gain.anticlick")));
            }
        }
        for (id, reason) in start {
            self.fade_in.remove(&id);
            self.start_restore_fade(&id, reason);
        }
    }

    /// Advance every player-pause anticlick gate (see [`PauseGate`]) and
    /// return the ids to exclude from the `player_paused` composition this sync (the
    /// gates still ramping down). Runs from [`Runtime::sync_sources`], *before*
    /// `SourceHost::sync` — a tick that both applies a `player.paused` edge and calls
    /// `sync` must never let `sync` compose the plain, un-excluded `player_paused` for a
    /// newly-eligible id even once, or it gets paused instantly, before the gate
    /// protecting it exists. Resolving `AwaitingFlow` needs this tick's events, so it
    /// stays in `drive_pause_gates_post_update` (from `finish_tick`).
    ///
    /// **Eligibility.** Every source with audio that is playing (not
    /// node-paused — a source the recipe holds paused is silent already), not being
    /// retired, not parked. The gate ramps its own `gain.pause` slot, so it composes with
    /// whatever the recipe does to the same source on `xfade`/`anticlick` (a pending
    /// `align: end` switch's A, both sides of a running full-live crossfade, a ramping
    /// grave): the recipe's clock is frozen while paused, the gate's isn't, and the slots
    /// sum. At the pause edge a playing, ready source gets a `Pausing` ramp; a source
    /// that becomes eligible later (opened, un-paused by the recipe, unparked — all while
    /// the player is already paused, so composed paused at once) starts `Paused`
    /// (`gain.pause` −96, silent), so its resume is a flow-gated ramp in like every other.
    fn drive_pause_gates_pre_sync(&mut self) -> BTreeSet<String> {
        // Explicitly inert under the stepped clock — mpv stays paused for good there
        // and the gate's wall-clock ramp has nothing to pace against.
        if self.stepped() {
            return BTreeSet::new();
        }
        let want_paused = self.player_paused();
        let edge = want_paused != self.pause_gate_prev;
        self.pause_gate_prev = want_paused;

        let destroying: BTreeSet<String> = self
            .pending_destroy
            .iter()
            .map(|(_, id, _)| id.clone())
            .collect();
        let parked = self.parked.as_ref().map(|pk| pk.id.clone());
        // A gate never outlives its node, and never competes with a teardown/park.
        let abandoned: Vec<String> = self
            .pause_gates
            .keys()
            .filter(|id| {
                self.graph.kind_of(id) != Some(NodeKind::Source)
                    || destroying.contains(*id)
                    || parked.as_deref() == Some(id.as_str())
            })
            .cloned()
            .collect();
        for id in abandoned {
            self.abandon_pause_gate(&id);
        }

        if want_paused {
            if edge {
                // A gate still resuming from the previous pause turns straight back.
                let mut repause = Vec::new();
                for (id, st) in self.pause_gates.iter_mut() {
                    match st {
                        PauseGate::Resuming { .. } => {
                            let from_lin = db_to_lin(st.ramp_db().unwrap_or(0.0));
                            *st = PauseGate::Pausing {
                                started: Instant::now(),
                                from_lin,
                            };
                        }
                        PauseGate::AwaitingFlow { .. } => {
                            repause.push(id.clone());
                            *st = PauseGate::Paused;
                        }
                        PauseGate::Pausing { .. } | PauseGate::Paused => {}
                    }
                }
                for id in repause {
                    self.host.force_paused(&id, true);
                }
            }
            for id in self.graph.ids_of(NodeKind::Source) {
                if self.pause_gates.contains_key(&id)
                    || destroying.contains(&id)
                    || parked.as_deref() == Some(id.as_str())
                    || !onset::has_audio(&self.graph, &id)
                    || self.bool_prop(&id, "paused")
                {
                    continue;
                }
                let corr = log::new_corr("pp");
                let mono = log::mono_now().unwrap_or_default();
                let a = crate::recipes::transition::snapshot_source(&self.graph, &id);
                let b = crate::recipes::transition::AudioSourceSnapshot {
                    id: String::new(),
                    path: String::new(),
                    position: 0.0,
                    speed: 1.0,
                    loop_: false,
                    duration: None,
                };
                self.dropout_windows
                    .started(corr.0.clone(), mono, vec![a], b);
                log::event(
                    "runtime",
                    Level::Debug,
                    "player.pause_gate_opened",
                    Some(corr.clone()),
                    json!({ "id": id, "playing": edge && self.bool_prop(&id, "ready") }),
                );
                self.pause_gate_corr.insert(id.clone(), corr);
                let st = if edge && self.bool_prop(&id, "ready") {
                    let from_db = match self.graph.get(&p(&format!("{id}.gain.pause"))) {
                        Ok(PropValue::F64(db)) => db,
                        _ => 0.0,
                    };
                    PauseGate::Pausing {
                        started: Instant::now(),
                        from_lin: db_to_lin(from_db),
                    }
                } else {
                    // Composed paused already (or never played): silent — hold it at −96
                    // so the resume ramps it in on flowing audio.
                    let _ = self
                        .graph
                        .set(&p(&format!("{id}.gain.pause")), PropValue::F64(SILENT_DB));
                    PauseGate::Paused
                };
                self.pause_gates.insert(id, st);
            }
        } else if edge {
            // Resume: every `Paused` gate un-pauses and waits for real audio (unless its
            // own node got paused meanwhile — a park — then it's silent for good: drop it,
            // `gain.pause` back to 0 dB while mpv stays paused); a `Pausing` one that never
            // reached its pause ramps back from where it is.
            let mut unpause_now = Vec::new();
            let mut drop_now = Vec::new();
            let node_paused: BTreeSet<String> = self
                .pause_gates
                .keys()
                .filter(|id| self.bool_prop(id, "paused"))
                .cloned()
                .collect();
            for (id, st) in self.pause_gates.iter_mut() {
                match st {
                    PauseGate::Paused if node_paused.contains(id) => drop_now.push(id.clone()),
                    PauseGate::Paused => {
                        unpause_now.push(id.clone());
                        *st = PauseGate::AwaitingFlow {
                            requested: Instant::now(),
                        };
                    }
                    PauseGate::Pausing { .. } => {
                        let from_lin = db_to_lin(st.ramp_db().unwrap_or(SILENT_DB));
                        *st = PauseGate::Resuming {
                            started: Instant::now(),
                            from_lin,
                        };
                    }
                    PauseGate::AwaitingFlow { .. } | PauseGate::Resuming { .. } => {}
                }
            }
            for id in unpause_now {
                onset::held(&id, "pause", self.pause_gate_corr.get(&id).cloned());
                self.host.force_paused(&id, false);
            }
            for id in drop_now {
                self.abandon_pause_gate(&id);
                let _ = self
                    .graph
                    .set(&p(&format!("{id}.gain.pause")), PropValue::F64(0.0));
            }
        }

        let mut exclude = BTreeSet::new();
        let mut to_pause = Vec::new();
        let mut to_drop = Vec::new();
        for (id, st) in &self.pause_gates {
            let Some(db) = st.ramp_db() else {
                continue;
            };
            let _ = self
                .graph
                .set(&p(&format!("{id}.gain.pause")), PropValue::F64(db));
            match st {
                PauseGate::Pausing { started, .. } => {
                    exclude.insert(id.clone());
                    // Requirement #2: the ramp's own 30 ms plus a settle tail before the
                    // source is actually paused (gain pushes are async).
                    if started.elapsed() >= ANTICLICK + AUDIO_SETTLE_TAIL {
                        to_pause.push(id.clone());
                    }
                }
                PauseGate::Resuming { started, .. } if started.elapsed() >= ANTICLICK => {
                    to_drop.push(id.clone());
                }
                _ => {}
            }
        }
        for id in to_pause {
            self.host.force_paused(&id, true);
            self.pause_gates.insert(id.clone(), PauseGate::Paused);
            exclude.remove(&id);
        }
        for id in to_drop {
            // The exact final value: this tick's `ramp_db` read the clock just before the
            // `elapsed() >= ANTICLICK` check did, so it can be a hair under 0 dB (−0.0003
            // measured under load) and nothing would ever write the slot again.
            let _ = self
                .graph
                .set(&p(&format!("{id}.gain.pause")), PropValue::F64(0.0));
            self.pause_gates.remove(&id);
            if let Some(corr) = self.pause_gate_corr.remove(&id) {
                let mono = log::mono_now().unwrap_or_default();
                self.dropout_windows.done(&corr.0, mono);
                log::event(
                    "runtime",
                    Level::Debug,
                    "player.pause_gate",
                    Some(corr),
                    json!({ "id": id }),
                );
            }
        }
        exclude
    }

    /// The other half of the gate (see `drive_pause_gates_pre_sync`'s doc): resolve
    /// any `AwaitingFlow` gate against this tick's source events — the same flow test and
    /// bound as every onset (`crate::onset`), on the gate's own wall clock; logged
    /// `player.pause_resume_onset_timeout` if the bound is hit.
    fn drive_pause_gates_post_update(&mut self, evs: &[(String, SourceEvent)]) {
        if self.pause_gates.is_empty() {
            return;
        }
        for (id, st) in &mut self.pause_gates {
            let PauseGate::AwaitingFlow { requested } = st else {
                continue;
            };
            let flowing = onset::flowed(evs, id);
            let timed_out = requested.elapsed() >= ONSET_TIMEOUT;
            if !flowing && !timed_out {
                continue;
            }
            if !flowing {
                log::event(
                    "runtime",
                    Level::Warn,
                    "player.pause_resume_onset_timeout",
                    None,
                    json!({ "id": id, "waited_ms": requested.elapsed().as_secs_f64() * 1000.0 }),
                );
            }
            onset::started(
                id,
                "pause",
                if flowing { "flowed" } else { "timeout" },
                requested.elapsed(),
                self.pause_gate_corr.get(id).cloned(),
            );
            *st = PauseGate::Resuming {
                started: Instant::now(),
                from_lin: 0.0,
            };
        }
    }

    /// Feed the transition recipe's held sources into the `srcs:` alias.
    pub(crate) fn refresh_srcs(&mut self) {
        let (by_output, graves) = self.tr.held_sources();
        self.graph.set_transition_sources(by_output, graves);
        for (out, v) in self.tr.take_due_spans() {
            self.put_span(&out, v);
            self.snapshot_dirty();
        }
        let framings = self.tr.framings(&self.graph);
        self.graph.set_framings(framings);
    }

    /// Compose + present every output (a paced backend: only those due, see
    /// [`render_paced`](Self::render_paced)).
    fn render(&mut self) {
        if self.backend.paced() {
            self.render_paced();
            return;
        }
        let host = &self.host;
        let textures = |id: &str| host.texture(id);
        for o in self.backend.outputs() {
            let Some(fbo) = self.backend.target(&o.name) else {
                continue;
            };
            let id = format!("out:{}", o.name);
            let composed = self.composer.compose_output(
                &self.gfx,
                &self.graph,
                &mut self.cat,
                &id,
                &textures,
                fbo,
            );
            if composed.is_ok() {
                note_composed(
                    &mut self.frames,
                    &o.name,
                    o.refresh_mhz,
                    self.composer.last_missing(),
                    host,
                );
            }
            if let Err(e) = composed {
                let key = format!("compose.failed {id} {e}");
                warn_limited(
                    &mut self.warned,
                    key,
                    "compose",
                    "compose.failed",
                    json!({ "output": id, "error": e }),
                );
            }
        }
        let now = Instant::now();
        for o in self.backend.outputs() {
            match self.backend.present(&self.gfx, &o.name) {
                Ok(()) => self
                    .frames
                    .entry(o.name.clone())
                    .or_insert_with(|| FrameStats::new(o.refresh_mhz, now))
                    .on_present(now),
                Err(e) => {
                    if let Some(st) = self.frames.get_mut(&o.name) {
                        st.on_present_failed(&e);
                    }
                    log::event(
                        "output",
                        Level::Warn,
                        "output.present_failed",
                        None,
                        json!({ "output": o.name, "error": e }),
                    )
                }
            }
        }
    }

    /// Paced presenting (Wayland): every output that can take a frame (its last frame
    /// callback arrived) is composed + presented if its picture changed since its last
    /// present or something animates on it (`crate::redraw`); otherwise it goes idle. Runs
    /// after every dispatch and at the end of each tick.
    pub(crate) fn render_paced(&mut self) {
        self.feed_vsync();
        let now = self.now();
        self.redraw.promote_due(Instant::now());
        let rev = self.graph.picture_rev();
        let callbacks = self.backend.kind() == "wayland";
        for o in self.backend.outputs() {
            let Some(fs) = self.backend.frame_state(&o.name) else {
                continue;
            };
            if !fs.ready {
                if let Some(st) = self.frames.get_mut(&o.name) {
                    st.on_not_ready(&fs);
                }
                continue;
            }
            let route = self.routes.of(&self.graph).get(&o.name);
            let animating = redraw::animating_on(&self.anim, now, route)
                || route.is_some_and(|r| scene_paces_output(&self.host, r, callbacks));
            let stats = self
                .frames
                .entry(o.name.clone())
                .or_insert_with(|| FrameStats::new(o.refresh_mhz, Instant::now()));
            if !self.redraw.wants(&o.name, rev, animating) {
                stats.on_idle();
                continue;
            }
            let id = format!("out:{}", o.name);
            {
                let Some(fbo) = self.backend.target(&o.name) else {
                    continue;
                };
                let host = &self.host;
                let textures = |sid: &str| host.texture(sid);
                let composed = self.composer.compose_output(
                    &self.gfx,
                    &self.graph,
                    &mut self.cat,
                    &id,
                    &textures,
                    fbo,
                );
                if composed.is_ok() {
                    note_composed(
                        &mut self.frames,
                        &o.name,
                        o.refresh_mhz,
                        self.composer.last_missing(),
                        host,
                    );
                }
                if let Err(e) = composed {
                    warn_limited(
                        &mut self.warned,
                        format!("compose.failed {id} {e}"),
                        "compose",
                        "compose.failed",
                        json!({ "output": id, "error": e }),
                    );
                }
            }
            match self.backend.present(&self.gfx, &o.name) {
                Ok(()) => {
                    let latched = route.and_then(|r| {
                        r.shown
                            .iter()
                            .find_map(|s| self.host.scene(s).map(|sc| sc.stats().latched))
                    });
                    if let Some(st) = self.frames.get_mut(&o.name) {
                        st.on_present(Instant::now());
                        st.on_scene_present(latched);
                    }
                    self.redraw.drawn(&o.name, rev);
                }
                Err(e) => {
                    if let Some(st) = self.frames.get_mut(&o.name) {
                        st.on_present_failed(&e);
                    }
                    warn_limited(
                        &mut self.warned,
                        format!("output.present_failed {id}"),
                        "output",
                        "output.present_failed",
                        json!({ "output": id, "error": e }),
                    )
                }
            }
        }
        self.arm_scene_pace();
    }

    /// Each output's frame callbacks set its vblank grid (`crate::vsync`), handed to the scenes
    /// shown there: a scene whose tick rate is a multiple or divisor of the exact refresh ticks
    /// on that grid instead of the main tick's rounded one.
    fn feed_vsync(&mut self) {
        for o in self.backend.outputs() {
            let Some(fs) = self.backend.frame_state(&o.name) else {
                continue;
            };
            let (Some(at), Some(period)) = (
                fs.last_callback,
                crate::vsync::VsyncGrid::period_of(o.refresh_mhz),
            ) else {
                continue;
            };
            let grid = match self.vsync.get_mut(&o.name) {
                Some(e) if e.0 == fs.callbacks => continue,
                Some(e) => {
                    e.0 = fs.callbacks;
                    e.1.observe(at, period);
                    if let Some(st) = self.frames.get_mut(&o.name) {
                        st.on_callback(at);
                    }
                    e.1
                }
                None => {
                    let g = crate::vsync::VsyncGrid::new(at, period);
                    self.vsync.insert(o.name.clone(), (fs.callbacks, g));
                    if let Some(st) = self.frames.get_mut(&o.name) {
                        st.on_callback(at);
                    }
                    g
                }
            };
            self.host.set_vsync(&o.name, grid);
        }
    }

    /// Wake the loop when a scene locked to a vblank grid has its next tick due
    /// (`SourceHost::paced_ticks`): the main tick runs on the rounded refresh and would send it
    /// up to a refresh late, off the grid. One-shot, re-armed after every dispatch; the fire only
    /// flags the locked scenes as woken, so `after_dispatch` updates them like a worker wake.
    fn arm_scene_pace(&mut self) {
        let Some(at) = self.host.paced_ticks().0 else {
            return;
        };
        if self.pace_timer.is_some_and(|(_, d)| d <= at) {
            return;
        }
        if let Some((tok, _)) = self.pace_timer.take() {
            self.handle.remove(tok);
        }
        match self.handle.insert_source(Timer::from_deadline(at), |_, _, rt: &mut Runtime| {
            rt.pace_timer = None;
            for id in rt.host.paced_ticks().1 {
                if !rt.woken.iter().any(|w| **w == *id) {
                    rt.woken.push(id);
                }
            }
            rt.wake_pending = true;
            TimeoutAction::Drop
        }) {
            Ok(tok) => self.pace_timer = Some((tok, at)),
            Err(e) => warn_limited(
                &mut self.warned,
                "loop.pace_timer_failed".to_string(),
                "runtime",
                "loop.pace_timer_failed",
                json!({ "error": e.to_string() }),
            ),
        }
    }

    /// Audit C6: start the desktop pointer's source (`signal::cursor`) — Hyprland's `cursorpos`
    /// on `lia-cursor`, else the surface pointer as before.
    pub(crate) fn start_desktop_pointer(&mut self) {
        let headless = self.backend.kind() == "headless";
        let choice = crate::signal::cursor::choose_from_env(headless);
        self.desktop_pointer = crate::signal::cursor::PointerRt::start(choice.clone());
        log::event(
            "signal",
            Level::Info,
            "pointer.source",
            None,
            json!({ "source": self.desktop_pointer.source,
                    "reason": self.desktop_pointer.reason,
                    "choice": format!("{choice:?}") }),
        );
    }

    /// Pointer samples from the backend → `out:<c>.pointer` `[x, y, buttons]` (observed), and
    /// (mouse on) every scene on that output — both sides mid-transition (the
    /// `srcs:<c>` alias) — gets it in its own native pixels, mapped back through the main
    /// layer's fit/viewport (`scene::pointer`); a point in a letterbox bar reaches nobody.
    /// Audit C6: while the desktop pointer has a reading, scenes get **its** position instead
    /// (the surface's samples give only the buttons) — [`Runtime::desktop_pointer_forward`].
    /// Returns the scene ids reached.
    pub(crate) fn pointer_events(&mut self) -> Vec<String> {
        let desktop = self
            .desktop_pointer
            .feed
            .as_ref()
            .and_then(crate::signal::cursor::Desktop::usable);
        let mut reached = Vec::new();
        for s in self.backend.take_pointer() {
            self.desktop_pointer
                .surface
                .insert(s.output.clone(), (s.x, s.y, s.buttons));
            let _ = self.graph.set_observed(
                &p(&format!("out:{}.pointer", s.output)),
                PropValue::List(vec![s.x, s.y, s.buttons as f64]),
            );
            if desktop.is_some() {
                let dp = &mut self.desktop_pointer;
                if dp.buttons.insert(s.output.clone(), s.buttons) != Some(s.buttons) {
                    dp.buttons_dirty = true;
                    // each at once: a tap's press and release come in one batch
                    reached.extend(self.desktop_pointer_forward(desktop));
                }
                continue;
            }
            let entered = s.entered || std::mem::take(&mut self.desktop_pointer.surface_jump);
            let got = self.forward_pointer(&s.output, (s.x, s.y), s.buttons, entered);
            if s.buttons == 0 {
                self.let_go_elsewhere(&got);
            }
            reached.extend(got);
        }
        reached.extend(self.desktop_pointer_forward(desktop));
        reached
    }

    /// Audit C6: the desktop pointer → every scene, like WE's per-frame `GetCursorPos` →
    /// `ScreenToClient`: the desktop point mapped into each output's pixels through its desktop
    /// rect (`OutputBackend::desktop_rect`), then into the scene through the layer's fit — **not
    /// clamped** (on the other monitor it lies off the scene, as WE's lies outside 0..1). A scene
    /// on several outputs (one worker) takes the output the cursor is on, else its first. Runs
    /// when the reading changed, the buttons changed, or every `REFRESH` (a new scene is placed,
    /// the poll rate follows the scenes' rate); otherwise one atomic load. A scene's first
    /// position is a jump (placed, not moved); while the desktop pointer reads, nothing else is.
    fn desktop_pointer_forward(&mut self, desktop: Option<(f64, f64)>) -> Vec<String> {
        use crate::signal::cursor::{REFRESH, desktop_to_output};
        let Some(feed) = self.desktop_pointer.feed.clone() else {
            return Vec::new();
        };
        let now = Instant::now();
        let refresh = self.desktop_pointer.next_refresh.is_none_or(|t| now >= t);
        if refresh {
            self.desktop_pointer.next_refresh = Some(now + REFRESH);
            // Poll at the fastest unpaused scene's rate (WE reads once per frame); none → park.
            let hz = self
                .host
                .scene_ids()
                .iter()
                .filter_map(|id| self.host.scene(id))
                .filter(|sc| !sc.is_paused())
                .map(crate::sources::scene::SceneSource::demand_hz)
                .fold(0.0, f64::max);
            feed.set_rate(hz);
        }
        let Some(g) = desktop else {
            if self.desktop_pointer.live {
                self.desktop_pointer.live = false;
                self.desktop_pointer.surface_jump = true;
                let st = feed.status();
                log::event(
                    "signal",
                    Level::Warn,
                    "pointer.desktop_lost",
                    None,
                    json!({ "reason": st.reason }),
                );
            }
            return Vec::new();
        };
        let first = !self.desktop_pointer.live;
        if first {
            self.desktop_pointer.live = true;
            log::event(
                "signal",
                Level::Info,
                "pointer.desktop",
                None,
                json!({ "source": self.desktop_pointer.source, "pos": [g.0, g.1] }),
            );
        }
        let v = feed.version();
        if !(first
            || refresh
            || v != self.desktop_pointer.seen
            || self.desktop_pointer.buttons_dirty)
        {
            return Vec::new();
        }
        self.desktop_pointer.seen = v;
        self.desktop_pointer.buttons_dirty = false;
        // scene id → (output, output pixels, the cursor is on that output)
        let mut chosen: BTreeMap<String, (String, (f64, f64), bool)> = BTreeMap::new();
        let mut outs = self.backend.outputs();
        outs.sort_by(|a, b| a.name.cmp(&b.name));
        self.desktop_pointer
            .buttons
            .retain(|o, _| outs.iter().any(|i| i.name == *o));
        // The buttons of the outputs that show it: a press belongs to the screen it was made on, or a
        // wallpaper on another one, off the pointer, would play its click too.
        let mut pressed: BTreeMap<String, u32> = BTreeMap::new();
        for info in outs {
            let name = info.name;
            let down = self.desktop_pointer.buttons.get(&name).copied().unwrap_or(0);
            let Some(rect) = self.backend.desktop_rect(&name) else {
                continue;
            };
            let size = (info.width as f64, info.height as f64);
            let Some(px) = desktop_to_output(g, rect, size) else {
                continue;
            };
            let on = (0.0..size.0).contains(&px.0) && (0.0..size.1).contains(&px.1);
            for id in self.graph.resolve(&format!("srcs:{name}")) {
                if self.host.scene(&id).is_none() {
                    continue;
                }
                *pressed.entry(id.clone()).or_default() |= down;
                match chosen.get(&id) {
                    Some((_, _, true)) => {}
                    Some(_) if !on => {}
                    _ => {
                        chosen.insert(id, (name.clone(), px, on));
                    }
                }
            }
        }
        let mut reached = Vec::new();
        for (id, (output, px, _)) in chosen {
            let Some(n) = self.scene_px(&output, &id, px, false) else {
                continue;
            };
            let Some(sc) = self.host.scene_mut(&id) else {
                continue;
            };
            let buttons = pressed.get(&id).copied().unwrap_or(0);
            let jump = first || sc.pointer().is_none();
            if sc.pointer() != Some((n.0, n.1, buttons)) {
                self.desktop_pointer.forwards += 1;
                self.desktop_pointer.jumps += u64::from(jump);
            }
            sc.set_pointer(n.0, n.1, buttons, jump);
            reached.push(id);
        }
        reached
    }

    /// A scene that just readied with nothing on screen and no pointer (it maps only once the
    /// native size is known) gets the pointer now, before its first tick: WE's first frame sees
    /// the cursor, a move from the top-left corner (audit C6, `SceneSource::wants_first_pointer`). The
    /// desktop pointer's reading, else the output's last surface pointer; none → the tick goes
    /// with the scene's centre. Guard: tests/api.rs
    /// `a_fresh_scenes_first_pointer_is_a_move_a_restarts_a_jump`.
    fn place_first_pointers(&mut self) {
        let ids: Vec<Rc<str>> = self
            .host
            .scene_ids()
            .into_iter()
            .filter(|id| self.host.scene(id).is_some_and(crate::sources::scene::SceneSource::wants_first_pointer))
            .map(Rc::from)
            .collect();
        if ids.is_empty() {
            return;
        }
        let desktop = self
            .desktop_pointer
            .feed
            .as_ref()
            .and_then(crate::signal::cursor::Desktop::usable);
        if desktop.is_some() {
            self.desktop_pointer.next_refresh = None;
            self.desktop_pointer_forward(desktop);
        } else {
            let outputs: std::collections::HashSet<String> =
                self.backend.outputs().into_iter().map(|o| o.name).collect();
            self.desktop_pointer.surface.retain(|o, _| outputs.contains(o));
            let last: Vec<_> = (self.desktop_pointer.surface.iter())
                .map(|(o, &(x, y, b))| (o.clone(), (x, y), b))
                .collect();
            for (output, xy, b) in last {
                self.forward_pointer(&output, xy, b, false);
            }
        }
        for id in &ids {
            if let Some(sc) = self.host.scene_mut(id) {
                sc.release_pointer_hold();
            }
        }
        // their first tick now, not at the next wake
        self.host.update_only(&self.gfx, &mut self.graph, &ids);
    }

    /// No button is down on the output the pointer is on: a scene that sample didn't reach (it let
    /// go on a letterbox bar, or the output shows another wallpaper by now) lets go too, where it
    /// last had the pointer. Guard:
    /// `tests/api.rs::a_button_let_go_off_the_scene_reaches_it`.
    fn let_go_elsewhere(&mut self, reached: &[String]) {
        for id in self.host.scene_ids() {
            if !reached.contains(&id)
                && let Some(sc) = self.host.scene_mut(&id)
                && let Some((x, y, _)) = sc.pointer()
            {
                sc.set_pointer(x, y, 0, false);
            }
        }
    }

    /// `entered` = the pointer came onto the output here (no stroke from where it left).
    fn forward_pointer(
        &mut self,
        output: &str,
        (x, y): (f64, f64),
        buttons: u32,
        entered: bool,
    ) -> Vec<String> {
        let mut reached = Vec::new();
        for id in self.graph.resolve(&format!("srcs:{output}")) {
            let Some(n) = self.scene_px(output, &id, (x, y), true) else {
                continue;
            };
            if let Some(sc) = self.host.scene_mut(&id) {
                sc.set_pointer(n.0, n.1, buttons, entered);
                reached.push(id);
            }
        }
        reached
    }

    /// Output `output`'s pixel `(x, y)` → scene `id`'s native pixels through the main layer's
    /// fit/viewport; `clamp` = `None` for a point off the drawn picture (a letterbox bar).
    fn scene_px(
        &self,
        output: &str,
        id: &str,
        (x, y): (f64, f64),
        clamp: bool,
    ) -> Option<(f64, f64)> {
        let num = |g: &Graph, path: String| match g.get(&p(&path)) {
            Ok(PropValue::I64(i)) => i as f64,
            Ok(PropValue::F64(f)) => f,
            _ => 0.0,
        };
        let (ow, oh) = (
            num(&self.graph, format!("out:{output}.width")),
            num(&self.graph, format!("out:{output}.height")),
        );
        if ow < 1.0 || oh < 1.0 {
            return None;
        }
        let crate::graph::Framing { span, fit, .. } =
            self.graph.framing(&format!("out:{output}"), id);
        let viewport = match self.graph.get(&p(&format!("lay:{output}:main.viewport"))) {
            Ok(PropValue::List(v)) if v.len() == 4 => [v[0], v[1], v[2], v[3]],
            _ => [0.0, 0.0, 1.0, 1.0],
        };
        let native = self.host.scene(id)?.native()?;
        let native_size = (native[0], native[1]);
        // A spanned output: the point on the canvas, in the picture as it lies on the canvas.
        let (rect, (x, y)) = match span {
            Some(s) => (
                s.fit(native_size, fit, viewport),
                s.to_canvas((ow, oh), (x, y)),
            ),
            None => (
                crate::gfx::fit_rect(native_size, (ow as u32, oh as u32), fit, viewport),
                (x, y),
            ),
        };
        let uv = if clamp {
            crate::scene::pointer::to_source_uv(&rect, x, y)
        } else {
            crate::scene::pointer::to_source_uv_unclamped(&rect, x, y)
        }?;
        Some(crate::scene::pointer::to_native_px(uv, native))
    }

    /// Every live scene that wants audio input gets the latest frame of
    /// the system-audio mix (`audio::sysmon`) on its next tick. The capture runs only while
    /// at least one does; the last one gone drops it on a helper thread (its PipeWire thread
    /// is joined there, never on the loop).
    pub(crate) fn feed_visualisers(&mut self) {
        self.feed_visualisers_of(None);
    }

    /// `only` = a wake's update (F6b): just those sources get the latest samples (the
    /// monitor keeps running — the tick's full pass decides whether anyone still wants it).
    fn feed_visualisers_of(&mut self, only: Option<&[Rc<str>]>) {
        let wants = |id: &str| {
            self.host
                .scene(id)
                .is_some_and(crate::sources::scene::SceneSource::wants_audio_input)
        };
        let want: Vec<String> = match only {
            Some(ids) => ids
                .iter()
                .filter(|id| wants(id))
                .map(|id| id.to_string())
                .collect(),
            None => self
                .host
                .scene_ids()
                .into_iter()
                .filter(|id| wants(id))
                .collect(),
        };
        if want.is_empty() {
            if only.is_some() {
                return;
            }
            // the auto-mute Signal shares the capture: it keeps it running
            if self.automute_wants_monitor() {
                if let Some(m) = &self.sysmon {
                    m.set_visual(false);
                }
                return;
            }
            if let Some(m) = self.sysmon.take() {
                let _ = std::thread::Builder::new()
                    .name("lia-sysmon-stop".into())
                    .spawn(move || drop(m));
            }
            return;
        }
        let mon = self
            .sysmon
            .get_or_insert_with(crate::audio::sysmon::SysMon::start);
        mon.set_visual(true);
        for id in want {
            if let Some(s) = self.host.scene_mut(&id) {
                let (v, cursor) = mon.visual_since(s.input_cursor());
                s.set_input(&v, cursor);
            }
        }
    }

    /// `player.scene_assets` → the scenes' base opts. Re-resolved whenever
    /// the prop changes ("" = auto: `LIASCAPE_WE_ASSETS_DIR`, then every Steam library); the result
    /// is `player.scene_assets_resolved` ("" = none — a scene then errors naming
    /// `LIASCAPE_WE_ASSETS_DIR` / `player.scene_assets`, and `hello` offers no `scene`).
    pub(crate) fn update_scene_assets(&mut self) {
        let want = match self.graph.get(&p("player.scene_assets")) {
            Ok(PropValue::Str(s)) => s,
            _ => String::new(),
        };
        if self.scene_assets_for.as_ref() == Some(&want) {
            return;
        }
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let explicit = (!want.is_empty()).then(|| PathBuf::from(&want));
        let r = crate::scene::assets::resolve(explicit.as_deref(), &home);
        let resolved = match &r {
            Ok(d) => {
                self.host
                    .set_base_opt("scene_assets", Some(json!(d.display().to_string())));
                self.host.set_base_opt("scene_assets_error", None);
                d.display().to_string()
            }
            Err(e) => {
                self.host.set_base_opt("scene_assets", None);
                self.host.set_base_opt("scene_assets_error", Some(json!(e)));
                String::new()
            }
        };
        log::event(
            "scene",
            if r.is_ok() { Level::Info } else { Level::Warn },
            "scene.assets",
            None,
            json!({ "requested": want, "resolved": r.as_ref().ok(), "error": r.as_ref().err() }),
        );
        let _ = self
            .graph
            .set_observed(&p("player.scene_assets_resolved"), PropValue::Str(resolved));
        self.scene_assets_for = Some(want);
    }

    /// Whether `kind: scene` sources can play here: the worker binary resolves, and WE's
    /// assets dir does (unless synthetic test scenes are allowed), and no worker failed to load the
    /// scene renderer since the last one did (`worker::renderer`). `Err` = why not.
    pub fn scenes_available(&self) -> Result<(), String> {
        if crate::paths::scene_worker_bin().is_none() {
            return Err(
                "liascape-scene-worker not found (LIASCAPE_SCENE_WORKER_BIN, next to liascape-player, \
                        PATH)"
                    .into(),
            );
        }
        if let Some((reason, detail)) = crate::worker::renderer::missing() {
            return Err(format!("{reason} ({detail})"));
        }
        if self.host.base_opt("allow_synthetic").is_some()
            || self.host.base_opt("scene_assets").is_some()
        {
            return Ok(());
        }
        Err(self
            .host
            .base_opt("scene_assets_error")
            .and_then(Value::as_str)
            .unwrap_or(crate::scene::assets::HINT)
            .to_string())
    }

    // ------------------------------------------------------------------ outputs

    /// Apply the backend's hotplug (graph `out:<name>` + its main layer; the timer period
    /// follows the max refresh).
    ///
    /// **Added:** its remembered output props (`layer`, …) are re-applied. If the parked wallpaper was parked *for this connector* (a restored snapshot's
    /// output that wasn't present), it shows that; else it joins the live transition
    /// covering the first other output, if any (`Transitions::adopt_output` — it shows
    /// what that transition shows and goes through cancel/commit/handoff with it); else it
    /// shows `cur:` of the first output that has one; else, if a wallpaper is parked (no
    /// output was left), it shows that, unpaused and ramped back in over 30 ms.
    ///
    /// **Removed:** the node + layer go; every live transition forgets the output
    /// (`Transitions::drop_output` — one left with no output is committed); then whatever
    /// that output alone showed or held (not shown by another layer, not held by a
    /// transition) is ramped to silence and destroyed (`retire`) — except, when no output
    /// is left at all, the last current wallpaper (a committed transition's B, else what
    /// the output showed), which is parked.
    pub(crate) fn apply_output_changes(&mut self) {
        self.backend.process(&self.gfx);
        let changes = self.backend.take_changes();
        // only then: another change's new size isn't in the graph yet, and a pointer mapped now would land beside it
        if changes.iter().any(|c| matches!(c, OutputChange::Removed(_))) {
            // a gone output's last samples (a held button let go) while the graph still says what
            // it showed. Guard: `scripts/test-screen-unused.sh` § a held button
            self.pointer_events();
        }
        for ch in changes {
            match ch {
                OutputChange::Added(info) => {
                    self.redraw.forget(&info.name);
                    self.frames.insert(
                        info.name.clone(),
                        FrameStats::new(info.refresh_mhz, Instant::now()),
                    );
                    self.output_added(info)
                }
                OutputChange::Removed(name) => {
                    self.redraw.forget(&name);
                    self.frames.remove(&name);
                    self.vsync.remove(&name);
                    self.output_removed(&name)
                }
                OutputChange::Changed(info) => self.output_changed(info),
            }
        }
        for name in self.backend.take_redraws() {
            self.redraw.mark(&name);
        }
        self.refresh_srcs();
        let max_hz = self
            .backend
            .outputs()
            .iter()
            .map(|o| o.hz)
            .max()
            .unwrap_or(60)
            .max(1);
        self.tick_period = Duration::from_secs_f64(1.0 / max_hz as f64);
    }

    fn output_added(&mut self, info: OutputInfo) {
        let id = format!("out:{}", info.name);
        let others = self.graph.ids_of(NodeKind::Output);
        let mut props = Map::new();
        props.insert("name".into(), json!(info.name));
        props.insert("width".into(), json!(info.width));
        props.insert("height".into(), json!(info.height));
        props.insert("refresh_hz".into(), json!(info.hz));
        props.insert("make".into(), json!(info.make));
        props.insert("model".into(), json!(info.model));
        props.insert("description".into(), json!(info.description));
        props.insert("x".into(), json!(info.x));
        props.insert("y".into(), json!(info.y));
        props.insert("logical_width".into(), json!(info.logical_width));
        props.insert("logical_height".into(), json!(info.logical_height));
        if let Err(e) = self.graph.create(NodeKind::Output, Some(id.clone()), props) {
            log::event(
                "output",
                Level::Warn,
                "output.graph_error",
                None,
                json!({ "output": id, "error": e.to_string() }),
            );
            return;
        }
        self.seat_monitor(&info.name, &screen_memory::monitor(&info.make, &info.model));
        let mut kept = None;
        if let Some(props) = self.out_props.remove(&info.name) {
            kept = self.apply_remembered(&id, &props);
            self.join_canvas(&info.name);
        }
        if !self.in_use(&info.name) {
            if others.iter().any(|o| self.bool_prop(o, "enabled")) {
                self.backend.set_shown(&self.gfx, &info.name, false);
                self.cover_mirror();
                log::event(
                    "output",
                    Level::Info,
                    "output.added",
                    None,
                    log::fields_of(&OutputAddedEvent {
                        output: id,
                        width: info.width,
                        height: info.height,
                        hz: info.hz,
                        content: None,
                        enabled: Some(false),
                    }),
                );
                return;
            }
            // at least one output stays in use: the only one comes back in use
            let _ = self
                .graph
                .set(&p(&format!("{id}.enabled")), PropValue::Bool(true));
        }
        let own_parked = self
            .parked
            .as_ref()
            .is_some_and(|pk| pk.connector.as_deref() == Some(info.name.as_str()));
        let mut adopted = None;
        let content = if own_parked && let Some(pk) = self.unpark() {
            self.show_when_ready(&info.name, &pk);
            Some(pk)
        } else {
            match self.join_peers(&info.name) {
                (Some(corr), content) => {
                    adopted = Some(corr);
                    content
                }
                (None, Some(cur)) => Some(cur),
                (None, None) => {
                    let conn = info.name.as_str();
                    let alone = !others.iter().any(|o| self.bool_prop(o, "enabled"));
                    // its own group's wallpaper first, then the one it had; the only output in use
                    // shows another group's rather than nothing
                    let own = self.rejoin_group(conn)
                        || self.rejoin_due.contains_key(conn)
                        || self.show_kept(conn, kept);
                    if !own
                        && alone
                        && let Some(pk) = self.unpark()
                    {
                        self.show_when_ready(conn, &pk);
                    }
                    let shown = self.str_prop(&format!("lay:{conn}:main"), "content");
                    Some(self.pending_on(conn).map_or(shown, str::to_string))
                }
            }
        };
        self.cover_mirror();
        log::event(
            "output",
            Level::Info,
            "output.added",
            adopted,
            log::fields_of(&OutputAddedEvent {
                output: id,
                width: info.width,
                height: info.height,
                hz: info.hz,
                content,
                enabled: None,
            }),
        );
    }

    /// Monitor `here` was plugged into `conn`: what another one kept there makes way (`screen_memory::makes_way`),
    /// and what this one kept when another took its connector comes to `conn`. Guards: `tests/supervise.rs`
    /// `another_monitor_at_a_restart_is_a_screen_of_its_own`, `a_wallpaper_kept_for_a_screen_needs_the_same_monitor`.
    fn seat_monitor(&mut self, conn: &str, here: &screen_memory::Monitor) {
        let way = self.out_props.get(conn).and_then(|m| screen_memory::makes_way(conn, m, here));
        if let Some(to) = way {
            self.rekey_kept(conn, &to);
        }
        if !self.out_props.contains_key(conn)
            && let Some(from) = screen_memory::moved(self.out_props.iter(), conn, here)
        {
            self.rekey_kept(&from, conn);
        }
    }

    /// What `out_props` has under `from`, and the wallpaper parked for it, are `to`'s.
    fn rekey_kept(&mut self, from: &str, to: &str) {
        if let Some(props) = self.out_props.remove(from) {
            self.out_props.insert(to.to_string(), props);
        }
        if let Some(c) = self.parked.as_mut().and_then(|pk| pk.connector.as_mut()).filter(|c| c.as_str() == from) {
            *c = to.to_string();
        }
        log::event("output", Level::Info, "output.kept_moved", None, json!({ "from": from, "to": to }));
    }

    /// Output `conn` shows the wallpaper it kept while it was gone (`apply_remembered`), if it kept one. Guards:
    /// `tests/supervise.rs::two_screens_each_get_their_own_wallpaper_back`,
    /// `a_wallpaper_kept_for_a_screen_comes_back_muted`.
    fn show_kept(&mut self, conn: &str, kept: Option<Shown>) -> bool {
        let Some(Shown { mut source, at_ms }) = kept else {
            return false;
        };
        let mute = crate::paths::user_mute_file().and_then(|f| snapshot::user_mute(&f, at_ms));
        if let Some(muted) = mute {
            source.gains.insert("mute".into(), if muted { SILENT_DB } else { 0.0 });
        }
        let id = self.recreated(conn, &source);
        if let Some(id) = &id {
            self.show_when_ready(conn, id);
        }
        id.is_some()
    }

    /// The parked wallpaper is output `conn`'s to show: last shown on its group, or parked for a
    /// missing connector of it (one of another group waits for that). Guards:
    /// `tests/supervise.rs::a_park_for_a_connector_is_not_taken_by_another_group`,
    /// `an_output_put_in_use_at_the_restore_shows_its_groups_wallpaper`,
    /// `tests/program.rs::the_first_output_back_gets_its_own_playlist`.
    fn park_fits(&self, conn: &str) -> bool {
        let Some(pk) = &self.parked else {
            return false;
        };
        pk.is_for(&self.str_prop(&format!("out:{conn}"), "group"), &self.graph, &self.out_props)
    }

    /// Output `conn` is in use (`out:<c>.enabled`).
    pub(crate) fn in_use(&self, conn: &str) -> bool {
        self.bool_prop(&format!("out:{conn}"), "enabled")
    }

    /// Alias `outputs` names an output in use.
    fn any_in_use(&self, outputs: &str) -> bool {
        self.graph.resolve(outputs).iter().any(|o| self.bool_prop(o, "enabled"))
    }

    /// The outputs `conn` shows the same picture as: every other output in use of its group.
    fn peers_of(&self, conn: &str) -> Vec<String> {
        let me = format!("out:{conn}");
        let group = self.str_prop(&me, "group");
        self.graph
            .ids_of(NodeKind::Output)
            .into_iter()
            .filter(|o| {
                *o != me && self.bool_prop(o, "enabled") && self.str_prop(o, "group") == group
            })
            .collect()
    }

    /// Output `conn`, back with its part of a canvas a peer draws from too, fits the picture to it as
    /// that peer does: one picture has one fit, whatever it kept from before. Guard:
    /// `tests/api.rs::an_output_back_on_a_canvas_has_its_fit`.
    fn join_canvas(&mut self, conn: &str) {
        let on = |o: &str| crate::graph::Framing::now(&self.graph, o);
        let Some(mine) = on(&format!("out:{conn}")).span else {
            return;
        };
        let peer = self.peers_of(conn).into_iter().map(|o| on(&o));
        let fit = peer
            .filter(|f| f.span.is_some_and(|s| s.same_canvas(&mine)))
            .map(|f| f.fit)
            .next();
        if let Some(fit) = fit {
            let at = p(&format!("lay:{conn}:main.fit"));
            let _ = self.graph.set(&at, PropValue::Str(fit.as_str().into()));
        }
    }

    /// What `conn`'s group shows: `cur:` of the first peer that shows something.
    fn current_in_group(&self, conn: &str) -> Option<String> {
        self.peers_of(conn)
            .iter()
            .filter_map(|o| o.strip_prefix("out:"))
            .find_map(|c| self.graph.resolve(&format!("cur:{c}")).into_iter().next())
    }

    /// No peer shows `conn`'s group: its wallpaper, parked since its last output went, shows here;
    /// else the program on that group (or on `out:<conn>` itself) puts
    /// its item back on it (`Programs::rejoin`). → whether either did. One whose switch is still on
    /// its way does it once that settles ([`Runtime::retry_rejoins`]). Guards:
    /// `tests/program.rs::reenabling_a_peerless_output_rejoins_its_program`,
    /// `an_output_back_before_a_pending_switch_settles_rejoins`.
    fn rejoin_group(&mut self, conn: &str) -> bool {
        if self.park_fits(conn)
            && let Some(pk) = self.unpark()
        {
            self.show_when_ready(conn, &pk);
            return true;
        }
        let aliases = [
            format!("outs:{}", self.str_prop(&format!("out:{conn}"), "group")),
            format!("out:{conn}"),
        ];
        let cat = &self.cat;
        let mut acts = Vec::new();
        for a in &aliases {
            acts = self.programs.rejoin(a, &|id| cat.defaults(id));
            if !acts.is_empty() {
                break;
            }
        }
        if acts.is_empty() {
            if aliases.iter().any(|a| self.programs.busy_on(a)) {
                // the wait for the group it left (a restored source still loading) isn't this
                // group's: dropped, so the program's item comes back once its switch settles —
                // never the old group's picture, which the program would read as a takeover
                for orphan in self.unpend(&BTreeSet::from([conn.to_string()])) {
                    self.retire_unused(&orphan);
                }
                let shown = self.str_prop(&format!("lay:{conn}:main"), "content");
                self.rejoin_due.insert(conn.to_string(), shown);
            }
            return false;
        }
        self.run_program_actions(acts);
        true
    }

    /// The rejoins a busy program put off ([`Runtime::rejoin_group`]): once the output still
    /// shows what it showed then (nothing, or the picture of the group it left) and waits for
    /// nothing, try again; one whose picture changed by then (the switch reached it) needs none.
    /// Guards: `tests/program.rs::an_output_joining_a_busy_group_gets_its_program_item`,
    /// `tests/api.rs::an_output_waiting_for_its_old_group_rejoins_a_busy_program`.
    fn retry_rejoins(&mut self) {
        for (conn, then) in std::mem::take(&mut self.rejoin_due) {
            let shown = self.str_prop(&format!("lay:{conn}:main"), "content");
            if self.graph.kind_of(&format!("out:{conn}")) != Some(NodeKind::Output)
                || !self.in_use(&conn)
                || shown != then
            {
                continue;
            }
            if self.pending_on(&conn).is_some() {
                // still waiting for a picture: the rejoin waits with it
                self.rejoin_due.insert(conn, then);
            } else {
                self.rejoin_group(&conn);
            }
        }
    }

    /// Output `conn` shows what its peers show: their live transition (`adopt_output`), else
    /// the first one's `cur:` (once it has a picture). → the transition it joined, and what its
    /// main layer shows or waits for.
    fn join_peers(&mut self, conn: &str) -> (Option<CorrId>, Option<String>) {
        let id = format!("out:{conn}");
        let peers = self.peers_of(conn);
        if let Some(corr) = peers
            .iter()
            .find_map(|o| self.tr.adopt_output(&id, o, &mut self.graph))
        {
            self.join_skipped(conn, &peers);
            let shown = self.str_prop(&format!("lay:{conn}:main"), "content");
            return (Some(corr), Some(shown));
        }
        let cur = peers
            .iter()
            .filter_map(|o| o.strip_prefix("out:"))
            .find_map(|c| self.graph.resolve(&format!("cur:{c}")).into_iter().next());
        if let Some(cur) = &cur {
            self.show_when_ready(conn, cur);
        }
        (None, cur)
    }

    /// The outputs a `set` of `path` to `value` would move between groups or in / out of use,
    /// as `(connector, enabled, group)` before it — the caller hands each to
    /// [`Runtime::output_membership_changed`] after the set. Refuses (nothing changed) taking
    /// the last output in use out of use.
    pub(crate) fn membership_before(
        &self,
        path: &str,
        value: &Value,
    ) -> Result<Vec<(String, bool, String)>, ApiError> {
        let Some((node_ref, prop)) = path.split_once('.') else {
            return Ok(Vec::new());
        };
        if prop != "group" && prop != "enabled" {
            return Ok(Vec::new());
        }
        let before: Vec<(String, bool, String)> = self
            .graph
            .resolve(node_ref)
            .into_iter()
            .filter(|t| self.graph.kind_of(t) == Some(NodeKind::Output))
            .filter_map(|t| {
                let c = t.strip_prefix("out:")?.to_string();
                Some((c, self.bool_prop(&t, "enabled"), self.str_prop(&t, "group")))
            })
            .collect();
        if prop == "enabled" && value == &Value::Bool(false) && !before.is_empty() {
            let stays = self.graph.ids_of(NodeKind::Output).iter().any(|o| {
                self.bool_prop(o, "enabled")
                    && !before
                        .iter()
                        .any(|(c, _, _)| o.strip_prefix("out:") == Some(c))
            });
            if !stays {
                return Err(ApiError {
                    code: "unsupported",
                    message: format!("{path}: at least one output stays in use"),
                    hint: "put another output in use first (`set out:<c>.enabled true`);                            `liascape-player ctl state` lists each output's `enabled`"
                        .into(),
                });
            }
        }
        Ok(before)
    }

    /// Output `conn`'s `enabled` or `group` was set (`was` = both before): out of use, it shows
    /// nothing — it leaves every transition and what only it showed is ramped out
    /// ([`Runtime::release_output`]); back in use, it shows what its peers show. Runs inside the
    /// request (handlers change only the graph and the recipes); the sources follow in the
    /// iteration's `sync_sources`. Guards: `tests/api.rs::disabled_output_shows_nothing_and_is_never_a_target`,
    /// `reenabled_output_shows_what_its_group_shows`, `disabling_an_output_retires_what_only_it_showed`.
    ///
    /// `switch_follows`: the caller sends a switch of the new group right after ([`Runtime::regroup`]).
    pub(crate) fn output_membership_changed(
        &mut self,
        conn: &str,
        was: (bool, String),
        switch_follows: bool,
    ) {
        let id = format!("out:{conn}");
        if self.graph.kind_of(&id) != Some(NodeKind::Output) {
            return;
        }
        let enabled = self.bool_prop(&id, "enabled");
        if enabled == was.0 {
            if enabled && self.str_prop(&id, "group") != was.1 {
                self.regroup(conn, &was.1, switch_follows);
                self.refresh_srcs();
                self.cover_mirror();
            }
            return;
        }
        log::event(
            "output",
            Level::Info,
            "output.enabled",
            None,
            json!({ "output": id, "enabled": enabled }),
        );
        self.backend.set_shown(&self.gfx, conn, enabled);
        if !enabled {
            self.pointer_events(); // a held button let go, before its layer empties
        }
        self.redraw.mark(conn);
        if enabled {
            let (corr, content) = self.join_peers(conn);
            let rejoined = corr.is_none() && content.is_none() && self.rejoin_group(conn);
            log::event(
                "output",
                Level::Info,
                "output.joined",
                corr,
                json!({ "output": id, "content": content, "rejoined": rejoined }),
            );
        } else {
            self.release_output(conn);
        }
        self.refresh_srcs();
        self.cover_mirror();
    }

    /// Output `conn` (in use) moved from group `old` to its group now: it leaves the live
    /// transitions of its old group (`drop_output`; one also covering other groups, an `out:*`
    /// request, keeps it) still showing what it showed — never a hole — then shows what its new
    /// group shows: a peer's live transition or `cur:` ([`Runtime::join_peers`]), else that
    /// group's program puts its item back ([`Runtime::rejoin_group`]), else it keeps its
    /// picture. What only it showed before is ramped out. Guards:
    /// `tests/program.rs::leaving_a_group_mid_effect_drops_the_output`,
    /// `joining_a_group_mid_effect_joins_the_effect`, `a_program_whose_set_empties_holds_and_rejoins`.
    ///
    /// `switch_follows`: it keeps the picture it shows for that switch to start from, else the
    /// new group's old wallpaper would flash up in between ([`Runtime::settle_awaiting`]).
    fn regroup(&mut self, conn: &str, old: &str, switch_follows: bool) {
        self.awaiting_switch.remove(conn);
        let (id, layer) = (format!("out:{conn}"), format!("lay:{conn}:main"));
        let group = self.str_prop(&id, "group");
        log::event(
            "output",
            Level::Info,
            "output.group",
            None,
            json!({ "output": id, "group": group, "was": old }),
        );
        // a switch it was the only output of ends here as a newer request would end it, never
        // committed unseen (`Transitions::settle_output`): the output keeps showing its picture
        if self
            .tr
            .status()
            .iter()
            .any(|s| s.outputs.len() == 1 && s.outputs[0] == id)
        {
            let now = self.now();
            let _ = self
                .tr
                .settle_output(&id, &mut self.graph, &mut self.anim, now);
            self.stash_tr_events();
            self.refresh_srcs();
        }
        let cur_before = self
            .graph
            .resolve(&format!("cur:{conn}"))
            .into_iter()
            .next();
        let mut candidates: BTreeSet<String> = self.shown_by(&layer);
        let on: Vec<_> = self
            .tr
            .status()
            .into_iter()
            .filter(|s| s.outputs.contains(&id))
            .collect();
        let spans = on.iter().any(|s| {
            s.outputs
                .iter()
                .any(|o| *o != id && self.str_prop(o, "group") != old)
        });
        if !on.is_empty() && !spans {
            let (held, _) = self.tr.held_sources();
            candidates.extend(held.get(&id).cloned().unwrap_or_default());
            let now = self.now();
            let committed = self
                .tr
                .drop_output(&id, &mut self.graph, &mut self.anim, now);
            if let Some(c) = &cur_before
                && self.graph.kind_of(c) == Some(NodeKind::Source)
            {
                let _ = self
                    .graph
                    .set(&p(&format!("{layer}.content")), PropValue::Str(c.clone()));
            }
            self.stash_tr_events();
            self.refresh_srcs();
            candidates.extend(committed.into_iter().map(|(_, b)| b));
        }
        let shown = self.str_prop(&layer, "content");
        if switch_follows
            && self.graph.kind_of(&shown) == Some(NodeKind::Source)
            && self.pending_on(conn).is_none()
            && !self.switching(&id)
        {
            self.stash_tr_events(); // a switch asked for before the wait isn't the one it waits for
            let wait = AwaitingSwitch { shown, asked: false, until: Instant::now() + switch_wait() };
            self.awaiting_switch.insert(conn.to_string(), wait);
        } else {
            let (corr, content) = self.join_peers(conn);
            if corr.is_none() && content.is_none() {
                self.rejoin_group(conn);
            }
        }
        for c in candidates {
            if self.str_prop(&c, "kind") != "snapshot" {
                self.retire_unused(&c);
            }
        }
    }

    /// A live transition covers output `id`.
    fn switching(&self, id: &str) -> bool {
        self.tr.status().iter().any(|s| s.outputs.iter().any(|o| o == id))
    }

    /// Every switch asked for, as its events are drained: the outputs of `awaiting_switch` it
    /// reaches have theirs. One that fails as it loads can begin and end within a tick, and
    /// [`Runtime::settle_awaiting`] would never find it live.
    fn note_scheduled(&mut self, events: &[crate::recipes::TransitionEvent]) {
        for e in events {
            let TransitionEventKind::Scheduled { outputs, .. } = &e.kind else { continue };
            for conn in outputs.iter().filter_map(|o| o.strip_prefix("out:")) {
                if let Some(wait) = self.awaiting_switch.get_mut(conn) {
                    wait.asked = true;
                }
            }
        }
    }

    /// The outputs regrouped ahead of a switch ([`Runtime::regroup`]): done once their picture
    /// changed (it started). One whose switch failed, or never came within [`switch_wait`], shows
    /// what its new group shows. Guards: `tests/api.rs`
    /// `an_output_regrouped_for_a_switch_keeps_its_picture_until_it`,
    /// `an_output_regrouped_for_a_switch_that_never_shows_joins_its_group`.
    fn settle_awaiting(&mut self) {
        for (conn, mut wait) in std::mem::take(&mut self.awaiting_switch) {
            let id = format!("out:{conn}");
            if self.graph.kind_of(&id) != Some(NodeKind::Output)
                || !self.in_use(&conn)
                || self.str_prop(&format!("lay:{conn}:main"), "content") != wait.shown
            {
                continue;
            }
            if self.switching(&id) {
                wait.asked = true;
                self.awaiting_switch.insert(conn, wait);
            } else if !wait.asked && Instant::now() < wait.until {
                self.awaiting_switch.insert(conn, wait);
            } else {
                let (corr, content) = self.join_peers(&conn);
                if corr.is_none() && content.is_none() {
                    self.rejoin_group(&conn);
                }
                self.retire_unused(&wait.shown);
                self.cover_mirror();
            }
        }
    }

    /// Output `conn` stops showing anything while it stays: it leaves every live transition
    /// (`drop_output`; one left with no output is committed), its main layer empties and
    /// stops waiting, and whatever only it showed or held is ramped out and destroyed.
    fn release_output(&mut self, conn: &str) {
        let (id, layer) = (format!("out:{conn}"), format!("lay:{conn}:main"));
        let mut candidates: BTreeSet<String> = self.shown_by(&layer);
        let (held, _) = self.tr.held_sources();
        candidates.extend(held.get(&id).cloned().unwrap_or_default());
        candidates.extend(self.unpend(&BTreeSet::from([conn.to_string()])));
        let now = self.now();
        let committed = self
            .tr
            .drop_output(&id, &mut self.graph, &mut self.anim, now);
        let _ = self.graph.set(
            &p(&format!("{layer}.content")),
            PropValue::Str(String::new()),
        );
        self.stash_tr_events();
        self.refresh_srcs();
        candidates.extend(committed.into_iter().map(|(_, b)| b));
        for c in candidates {
            if self.str_prop(&c, "kind") != "snapshot" {
                self.retire_unused(&c);
            }
        }
    }

    /// Same output, new size/refresh/place: the graph's read-only props follow (observed).
    fn output_changed(&mut self, info: OutputInfo) {
        let id = format!("out:{}", info.name);
        for (prop, v) in [
            ("width", info.width as i64),
            ("height", info.height as i64),
            ("refresh_hz", info.hz as i64),
            ("x", info.x as i64),
            ("y", info.y as i64),
            ("logical_width", info.logical_width as i64),
            ("logical_height", info.logical_height as i64),
        ] {
            let _ = self
                .graph
                .set_observed(&p(&format!("{id}.{prop}")), PropValue::I64(v));
        }
        if let Some(st) = self.frames.get_mut(&info.name) {
            st.set_refresh(info.refresh_mhz);
        }
        self.redraw.mark(&info.name);
        log::event(
            "output",
            Level::Info,
            "output.changed",
            None,
            log::fields_of(&OutputChangedEvent {
                output: id,
                width: info.width,
                height: info.height,
                hz: info.hz,
                refresh_mhz: info.refresh_mhz,
                x: info.x,
                y: info.y,
            }),
        );
    }

    /// The monitor output `id` is.
    fn monitor_on(&self, id: &str) -> screen_memory::Monitor {
        screen_memory::monitor(&self.str_prop(id, "make"), &self.str_prop(id, "model"))
    }

    /// What says that `props` were saved for another monitor than output `id`'s now, if any.
    fn other_monitor(&self, id: &str, props: &Map<String, Value>) -> Option<&'static str> {
        IDENTITY.into_iter().find(|k| {
            props
                .get(*k)
                .and_then(Value::as_str)
                .is_some_and(|v| v != self.str_prop(id, k))
        })
    }

    fn apply_props(&mut self, id: &str, props: &Map<String, Value>) {
        screen_memory::apply(&mut self.graph, id, props);
    }

    /// Re-apply what output `id` kept (`screen_memory`: its props, its layer's fit) — only on the monitor they
    /// were saved with: another monitor plugged into the connector starts at the defaults.
    /// Props saved without an identity apply as they are. → the wallpaper it kept, the caller's to show. Guards:
    /// `tests/api.rs::remembered_output_props_need_the_same_monitor`,
    /// `tests/supervise.rs::a_wallpaper_kept_for_a_screen_needs_the_same_monitor`.
    fn apply_remembered(&mut self, id: &str, props: &Map<String, Value>) -> Option<Shown> {
        if let Some(k) = self.other_monitor(id, props) {
            log::event(
                "output",
                Level::Info,
                "output.props_forgotten",
                None,
                json!({ "output": id, "differs": k, "props": props }),
            );
            return None;
        }
        screen_memory::recall(&mut self.graph, id.strip_prefix("out:").unwrap_or(id), props);
        screen_memory::shown(props)
    }

    /// `outputs.span`: every connector's rectangle in `spans`, checked before any is set. One not
    /// connected has its remembered props changed instead (`out_props`: the monitor they belong to
    /// still has to match). A switch that waits to move one of them takes them all
    /// (`Transitions::respan`).
    pub(crate) fn set_spans(
        &mut self,
        spans: &Map<String, Value>,
    ) -> Result<crate::api::schema::OutputsSpanResult, ApiError> {
        let (mut targets, mut waiting) = (Vec::new(), Vec::new());
        let spans = crate::graph::typed_spans(spans)?;
        let with = self.tr.respan(&spans, &self.graph).map(|c| c.0);
        for (id, v) in spans {
            let here = if with.is_some() {
                self.graph.kind_of(&id) == Some(NodeKind::Output)
            } else {
                self.put_span(&id, v)
            };
            if here {
                targets.push(id);
            } else {
                waiting.push(id.strip_prefix("out:").unwrap_or(&id).to_string());
            }
        }
        self.refresh_srcs(); // the waiting switch's picture is made for its place
        self.snapshot_dirty();
        Ok(crate::api::schema::OutputsSpanResult { targets, waiting, with })
    }

    /// Output `id`'s (`out:<c>`) checked `span`; `false` = it isn't there, and has it once it is.
    fn put_span(&mut self, id: &str, v: PropValue) -> bool {
        if self.graph.kind_of(id) == Some(NodeKind::Output) {
            let _ = self.graph.set(&p(&format!("{id}.span")), v);
            return true;
        }
        let conn = id.strip_prefix("out:").unwrap_or(id);
        remember_span(&mut self.out_props, conn, &v);
        false
    }

    fn output_removed(&mut self, name: &str) {
        let id = format!("out:{name}");
        let layer = format!("lay:{name}:main");
        // Its settings and its wallpaper outlive it: they are back with this connector.
        let props = screen_memory::of(&self.graph, name, &self.capture_snapshot());
        if props.is_empty() {
            self.out_props.remove(name);
        } else {
            self.out_props.insert(name.to_string(), props);
        }
        // The last output in use going while others stay out of use: one of them comes into use
        // and shows what this one showed (`keep_one_in_use`), so a switch only this output had
        // ends as a newer request would end it, never committed unseen with B paused and silent
        // (`Transitions::settle_output`).
        let outs = self.graph.ids_of(NodeKind::Output);
        if outs.iter().any(|o| *o != id)
            && !outs
                .iter()
                .any(|o| *o != id && self.bool_prop(o, "enabled"))
        {
            let now = self.now();
            let _ = self
                .tr
                .settle_output(&id, &mut self.graph, &mut self.anim, now);
            self.stash_tr_events();
            self.refresh_srcs();
        }
        let group = self.str_prop(&id, "group");
        // What only this output may have shown or held.
        let mut candidates: BTreeSet<String> = self.shown_by(&layer);
        let (held, _) = self.tr.held_sources();
        candidates.extend(held.get(&id).cloned().unwrap_or_default());
        let cur_before = self
            .graph
            .resolve(&format!("cur:{name}"))
            .into_iter()
            .next();
        let _ = self.graph.destroy(&id);
        // A restored source it waited for stays a candidate (parked or retired below).
        candidates.extend(self.unpend(&BTreeSet::from([name.to_string()])));
        let now = self.now();
        let committed = self
            .tr
            .drop_output(&id, &mut self.graph, &mut self.anim, now);
        self.stash_tr_events();
        self.refresh_srcs();
        log::event(
            "output",
            Level::Info,
            "output.removed",
            None,
            log::fields_of(&OutputRemovedEvent {
                output: id.clone(),
                committed: committed.iter().map(|(c, _)| c.0.clone()).collect(),
            }),
        );
        if self.graph.ids_of(NodeKind::Output).is_empty() {
            let last = committed
                .last()
                .map(|(_, b)| (b.clone(), true))
                .or(cur_before.map(|c| (c, false)));
            if let Some((pk, was_pending)) = last
                && self.graph.kind_of(&pk) == Some(NodeKind::Source)
            {
                self.park(&pk, was_pending, None, Some(group));
                candidates.remove(&pk);
            }
        } else {
            for (_, b) in &committed {
                candidates.insert(b.clone());
            }
            let shown = committed.last().map(|(_, b)| b.clone()).or(cur_before);
            self.keep_one_in_use(shown);
        }
        let (held, graves) = self.tr.held_sources();
        let held: BTreeSet<String> = held.into_values().flatten().chain(graves).collect();
        for c in candidates {
            let is_src = self.graph.kind_of(&c) == Some(NodeKind::Source);
            if !is_src
                || self.parked.as_ref().is_some_and(|pk| pk.id == c)
                || self.pending_show.contains_key(&c)
                || held.contains(&c)
                || self.str_prop(&c, "kind") == "snapshot"
                || self.shown_anywhere(&c)
            {
                continue;
            }
            self.retire(&c);
        }
    }

    /// At least one output stays in use: the last one in use went while others stay out of use,
    /// so the first of them comes into use and shows `shown` (what the gone one showed: the
    /// same source moves over, nothing new starts). Guards:
    /// `tests/api.rs::removing_the_last_output_in_use_brings_another_into_use`,
    /// `the_output_brought_into_use_waits_for_a_loading_source`.
    fn keep_one_in_use(&mut self, shown: Option<String>) {
        let mut outs = self.graph.ids_of(NodeKind::Output);
        if outs.is_empty() || outs.iter().any(|o| self.bool_prop(o, "enabled")) {
            return;
        }
        outs.sort();
        let id = outs[0].clone();
        let conn = id.strip_prefix("out:").unwrap_or(&id).to_string();
        let _ = self
            .graph
            .set(&p(&format!("{id}.enabled")), PropValue::Bool(true));
        self.backend.set_shown(&self.gfx, &conn, true);
        self.redraw.mark(&conn);
        // a source still loading (a restored one the gone output waited for) is waited for here
        // too: a ready one moves over at once
        if let Some(src) = &shown
            && self.graph.kind_of(src) == Some(NodeKind::Source)
        {
            self.show_when_ready(&conn, src);
        }
        log::event(
            "output",
            Level::Info,
            "output.enabled",
            None,
            json!({ "output": id, "enabled": true, "content": shown }),
        );
        self.refresh_srcs();
        self.cover_mirror();
    }

    pub(crate) fn str_prop(&self, id: &str, prop: &str) -> String {
        match self.graph.get(&p(&format!("{id}.{prop}"))) {
            Ok(PropValue::Str(s)) => s,
            _ => String::new(),
        }
    }

    pub(crate) fn bool_prop(&self, id: &str, prop: &str) -> bool {
        matches!(
            self.graph.get(&p(&format!("{id}.{prop}"))),
            Ok(PropValue::Bool(true))
        )
    }

    /// The sources layer `layer` shows (directly, or as either side of its effect).
    pub(crate) fn shown_by(&self, layer: &str) -> BTreeSet<String> {
        redraw::shown_by(&self.graph, layer)
    }

    fn shown_anywhere(&self, id: &str) -> bool {
        self.graph
            .ids_of(NodeKind::Layer)
            .iter()
            .any(|l| self.shown_by(l).contains(id))
    }

    /// Show source `id` on `conn`'s main layer: now if it has a picture (`has_picture`, or a
    /// scene restored broken, which shows its preview), else once it has one (`pending_show`,
    /// `show_pending`) — a layer never composes a source with nothing to draw, as a switch's B
    /// never shows before its first frame.
    fn show_when_ready(&mut self, conn: &str, id: &str) {
        let conns = BTreeSet::from([conn.to_string()]);
        let orphans = self.unpend(&conns);
        // it is `id` that comes back here now, if `id` is a skipped one, and no other
        for (other, s) in &mut self.skipped {
            if other == id {
                s.conns.insert(conn.to_string());
            } else {
                s.conns.remove(conn); // `tick_skipped` retires one left with none
            }
        }
        let layer = format!("lay:{conn}:main");
        let shown = self.str_prop(&layer, "content");
        self.pending_behind.remove(conn);
        if self.has_picture(id) || self.bool_prop(id, "broken") {
            let _ = self.graph.set(
                &p(&format!("{layer}.content")),
                PropValue::Str(id.to_string()),
            );
        } else {
            // a layer that shows something keeps it until `id` has a picture (never a hole);
            // `prune_pending` keeps such a wait while that picture stays. Guard:
            // `tests/api.rs::regrouping_onto_a_waiting_peer_waits_behind_its_picture`
            if !shown.is_empty() && shown != id {
                self.pending_behind.insert(conn.to_string(), shown);
            }
            self.pending_show.entry(id.to_string()).or_default().insert(conn.to_string());
            self.pending_since.entry(id.to_string()).or_insert_with(Instant::now);
            self.mirror_pending();
        }
        for o in orphans.into_iter().filter(|o| o != id) {
            self.retire_unused(&o);
        }
    }

    /// The source `conn`'s main layer waits for, if any (`state`'s `pending`).
    pub(crate) fn pending_on(&self, conn: &str) -> Option<&str> {
        self.pending_show
            .iter()
            .find(|(_, cs)| cs.contains(conn))
            .map(|(id, _)| id.as_str())
    }

    /// `id` would draw something now: not a source, or the host has its texture (a frame, the
    /// preview a scene shows while its worker restarts or once it broke, a low-VRAM still) — or
    /// a VRAM stop under `nothing` hides its frame on purpose, a blank that is its display (a
    /// layer waiting for it would time out and stay empty when `last_frame` brings it back).
    fn has_picture(&self, id: &str) -> bool {
        self.graph.kind_of(id) != Some(NodeKind::Source)
            || self.host.texture(id).is_some()
            || self.host.scene(id).is_some_and(|sc| sc.hides_a_picture())
    }

    /// The graph's copy (`cur:`, `srcs:`).
    fn mirror_pending(&mut self) {
        let waiting = &self.pending_show;
        self.pending_since.retain(|id, _| waiting.contains_key(id));
        let by_conn = self
            .pending_show
            .iter()
            .flat_map(|(id, cs)| cs.iter().map(move |c| (c.clone(), id.clone())))
            .collect();
        self.graph.set_pending_show(by_conn);
    }

    /// These connectors' layers stop waiting. Returns the sources no layer waits for any more
    /// (the caller retires, parks or keeps them).
    fn unpend(&mut self, conns: &BTreeSet<String>) -> Vec<String> {
        if self.pending_show.is_empty() {
            return Vec::new();
        }
        let mut orphans = Vec::new();
        self.pending_show.retain(|id, cs| {
            cs.retain(|c| !conns.contains(c));
            if cs.is_empty() {
                orphans.push(id.clone());
            }
            !cs.is_empty()
        });
        self.mirror_pending();
        orphans
    }

    /// A `set` of these connectors' layers' `content` took them over: they stop waiting, and a
    /// source no layer waits for any more goes — it never pops in after the newer request.
    pub(crate) fn drop_pending(&mut self, conns: impl IntoIterator<Item = String>) {
        let conns: BTreeSet<String> = conns.into_iter().collect();
        let mut orphans = self.unpend(&conns);
        // nor does one standing by there come back over what the caller put on the layer
        self.unskip(&conns, &mut orphans);
        self.retire_dropped(orphans, &conns);
    }

    fn retire_dropped(&mut self, orphans: Vec<String>, conns: &BTreeSet<String>) {
        for id in orphans {
            log::event(
                "snapshot",
                Level::Info,
                "snapshot.pending_dropped",
                None,
                json!({ "id": id, "outputs": conns }),
            );
            self.retire_unused(&id);
        }
    }

    /// A switch on `outputs` (`start` runs `Transitions::start`) over layers that may still wait
    /// for a restored source. An `align: end` request keeps a waiting video as its A: it shows at
    /// its `Ready` and the switch waits for its end, as it would have before the restart. Any
    /// other request — and an `align: end` one whose waiting A never ends (a scene or a still,
    /// which starts at once) — takes the layers over: the wait ends before the recipe looks for
    /// an A (no picture yet, so none: a cut), and a source no layer waits for any more goes once
    /// the request is accepted, never popping in after it. A refused request changes nothing.
    pub(crate) fn start_switch<T>(
        &mut self,
        outputs: &str,
        align_end: bool,
        start: impl FnOnce(&mut Runtime) -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let conns: BTreeSet<String> = self
            .connectors_of(outputs)
            .into_iter()
            .filter(|c| self.pending_on(c).is_some())
            .collect();
        let keep = align_end
            && conns.iter().all(|c| {
                self.pending_on(c).is_some_and(|id| {
                    !crate::recipes::transition::never_ends(&self.graph, id)
                })
            });
        if conns.is_empty() || keep {
            return start(self);
        }
        // The start times too: a wait put back must still time out from when it began.
        let saved = (self.pending_show.clone(), self.pending_since.clone());
        // a restored source goes with the place it brought: the one standing by is the switch's A
        let laid: Vec<String> =
            conns.iter().filter(|c| self.lay_standby(c, true)).cloned().collect();
        let orphans = self.unpend(&conns);
        let res = start(self);
        if res.is_err() {
            (self.pending_show, self.pending_since) = saved;
            for c in &laid {
                self.lay_standby(c, false);
            }
            self.mirror_pending();
        } else {
            // one `--switch-follows` skipped stands by until the switch shows (`tick_skipped`)
            let gone = orphans.into_iter().filter(|id| !self.skipped.contains_key(id)).collect();
            self.retire_dropped(gone, &conns);
        }
        res
    }

    // ---- a wallpaper a switch is about to replace (`--switch-follows`) ----

    /// Leave unopened every restored source only `alias`'s layers wait for: the switch that
    /// follows replaces it there. One another output waits for too opens as ever.
    fn skip_for_switch(&mut self, alias: &str) {
        let conns: BTreeSet<String> = self.connectors_of(alias).into_iter().collect();
        let opens_at = Instant::now() + switch_wait();
        // One wallpaper stands by per output: the B of a switch the last player went with, not
        // what that switch was replacing.
        for s in self.skipped.values_mut() {
            s.conns.retain(|c| !conns.contains(c)); // `tick_skipped` retires one left with none
        }
        for (id, cs) in &self.pending_show {
            if cs.is_subset(&conns) {
                // it may stand by elsewhere already, behind a switch the last player went with. Guard:
                // `tests/supervise.rs` `a_start_for_a_switch_keeps_what_stands_by_on_another_screen`
                let s = self.skipped.entry(id.clone()).or_insert_with(|| Skipped {
                    conns: BTreeSet::new(),
                    opens_at,
                    opened: false,
                    places: BTreeMap::new(),
                });
                s.conns.extend(cs.iter().cloned());
                s.opened = false;
            }
        }
        self.sync_unopened();
        log::event(
            "snapshot",
            Level::Info,
            "snapshot.skipped",
            None,
            json!({ "ids": self.skipped.keys().collect::<Vec<_>>(), "for": alias,
                    "outputs": conns }),
        );
    }

    /// Output `conn` joined its `peers`' switch: the skipped source standing by for them stands by
    /// for it too, instead of whatever it waited for itself. Guard: `tests/supervise.rs`
    /// `a_screen_plugged_in_during_the_wait_gets_the_skipped_wallpaper_too`.
    fn join_skipped(&mut self, conn: &str, peers: &[String]) {
        let mut joined = false;
        for s in self.skipped.values_mut() {
            let theirs = peers
                .iter()
                .filter_map(|o| o.strip_prefix("out:"))
                .any(|c| s.conns.contains(c));
            if theirs {
                s.conns.insert(conn.to_string());
                joined = true;
            } else {
                s.conns.remove(conn);
            }
        }
        if joined {
            for id in self.unpend(&BTreeSet::from([conn.to_string()])) {
                self.retire_unused(&id);
            }
        }
    }

    /// `conns` need no skipped source any more; one no connector is left for joins `orphans`.
    fn unskip(&mut self, conns: &BTreeSet<String>, orphans: &mut Vec<String>) {
        self.skipped.retain(|id, s| {
            s.conns.retain(|c| !conns.contains(c));
            if s.conns.is_empty() && !orphans.contains(id) {
                orphans.push(id.clone());
            }
            !s.conns.is_empty()
        });
        self.sync_unopened();
    }

    /// The skipped sources not opened yet.
    fn unopened(&self) -> BTreeSet<String> {
        self.skipped
            .iter()
            .filter(|(_, s)| !s.opened)
            .map(|(id, _)| id.clone())
            .collect()
    }

    fn sync_unopened(&mut self) {
        let ids = self.unopened();
        self.host.set_unopened(ids);
    }

    /// Skipped source `id` opens now, its wait timed from here.
    fn open_skipped(&mut self, id: &str, why: &str) {
        let Some(s) = self.skipped.get_mut(id) else {
            return;
        };
        if std::mem::replace(&mut s.opened, true) {
            return;
        }
        if let Some(t) = self.pending_since.get_mut(id) {
            *t = Instant::now();
        }
        self.sync_unopened();
        log::event(
            "snapshot",
            Level::Info,
            "snapshot.skipped_opened",
            None,
            json!({ "id": id, "why": why }),
        );
    }

    /// A request that puts a wallpaper on screen was answered: a skipped one whose layers it left
    /// waiting (a Play resumed where the restored playlist is, a refused request, a switch
    /// elsewhere) is what shows, so it opens at once.
    pub(crate) fn switch_answered(&mut self) {
        let left: Vec<String> = self
            .skipped
            .keys()
            .filter(|id| self.pending_show.contains_key(*id))
            .cloned()
            .collect();
        for id in left {
            self.open_skipped(&id, "kept");
        }
    }

    /// The skipped source `conn` shows if the switch on its way there fails (`state`'s `standby`,
    /// the snapshot's).
    pub(crate) fn standby_on(&self, conn: &str) -> Option<&str> {
        self.skipped
            .iter()
            .find(|(id, s)| s.conns.contains(conn) && !self.done_with(conn, id))
            .map(|(id, _)| id.as_str())
    }

    /// `conn` lies as it does with the wallpaper standing by there (`old`), or as with the restored
    /// source its layer waits for: only what the last such change left alone, a newer word on it
    /// holds. → whether something moved.
    fn lay_standby(&mut self, conn: &str, old: bool) -> bool {
        let on = self.skipped.values().filter(|s| s.conns.contains(conn));
        let places: Vec<_> = on.filter_map(|s| s.places.get(conn)).flatten().cloned().collect();
        let mut moved = false;
        for (at, a, b) in places {
            let (from, to) = if old { (b, a) } else { (a, b) };
            if self.graph.get(&at).is_ok_and(|v| v == from) {
                moved |= self.graph.set(&at, to).is_ok();
            }
        }
        moved
    }

    /// `conn`'s wallpaper standing by, for the snapshot.
    fn standby_snap(&self, conn: &str) -> Option<snapshot::Standby> {
        let id = self.standby_on(conn)?.to_string();
        let ats = [p(&format!("out:{conn}.span")), p(&format!("lay:{conn}:main.fit"))];
        let now = ats.clone().map(|at| self.graph.get(&at).unwrap_or(PropValue::Null));
        let places = self.skipped.get(&id).and_then(|s| s.places.get(conn));
        let place = |at: &PropPath| places.into_iter().flatten().find(|(x, ..)| x == at);
        let (mut layout, mut waited) = (now.clone(), now);
        for (i, at) in ats.iter().enumerate() {
            if let Some(before) = self.tr.replaced(at) {
                layout[i] = before.clone();
            } else if let Some((_, a, b)) = place(at)
                && (layout[i] == *a || layout[i] == *b)
            {
                (layout[i], waited[i]) = (a.clone(), b.clone());
            }
        }
        let waits = self.pending_on(conn).is_some_and(|w| w != id);
        Some(snapshot::Standby { id, layout, waited: waits.then_some(waited) })
    }

    /// `conn` needs skipped source `id` no more: it shows something else, or `id` with no switch
    /// left to fail, or it is gone or out of use.
    fn done_with(&self, conn: &str, id: &str) -> bool {
        let out = format!("out:{conn}");
        if self.graph.kind_of(&out).is_none() || !self.in_use(conn) {
            return true;
        }
        let shown = self.str_prop(&format!("lay:{conn}:main"), "content");
        if shown.is_empty() || self.pending_on(conn) == Some(id) {
            return false;
        }
        let waiting = |t: &crate::recipes::transition::TransitionStatus| {
            t.phase.pre_running() && t.outputs.contains(&out)
        };
        // a restored source it shows beside can still fail to come
        shown != id || !(self.pending_on(conn).is_some() || self.tr.status().iter().any(waiting))
    }

    /// Resolve the skipped sources, once per tick, after the recipes. One goes when every layer it
    /// was on shows the switch's picture; it comes back at once where a switch ended with nothing on
    /// the layer (it failed, it was cancelled); at `opens_at` it opens for every layer still empty,
    /// where it waits (`pending_show`) beside a switch still loading and shows as its A
    /// (`show_pending`), or shows beside the restored source the layer waits for, which waits on
    /// behind its picture (`pending_behind`).
    /// Guards: `tests/supervise.rs` `a_start_for_a_switch_skips_only_the_wallpaper_it_replaces`,
    /// `a_failed_switch_brings_the_skipped_wallpaper_back`,
    /// `a_timed_out_switch_brings_the_skipped_wallpaper_back`,
    /// `a_cancelled_switch_brings_the_skipped_wallpaper_back`,
    /// `a_replaced_switch_leaves_the_skipped_wallpapers_time_alone`,
    /// `a_skipped_wallpaper_opens_when_no_switch_comes`,
    /// `a_slow_switch_shows_the_skipped_wallpaper_meanwhile`,
    /// `a_fast_switch_never_opens_the_skipped_wallpaper`,
    /// `a_switch_of_some_screens_brings_the_skipped_wallpaper_back_on_the_others`,
    /// `a_screen_that_joins_during_the_wait_gets_the_skipped_wallpaper_too`.
    fn tick_skipped(&mut self) {
        if self.skipped.is_empty() {
            return;
        }
        use crate::recipes::transition::Phase;
        let now = Instant::now();
        let status = self.tr.status();
        let on = |phase: fn(Phase) -> bool| -> BTreeSet<String> {
            status
                .iter()
                .filter(|t| phase(t.phase))
                .flat_map(|t| &t.outputs)
                .filter_map(|o| o.strip_prefix("out:").map(str::to_string))
                .collect()
        };
        let switching = on(|p| p != Phase::Done);
        // its effect is on the layer, but a cancel or a dying B still empties that again (an effect
        // over outputs of which this one showed nothing). Guard: `tests/supervise.rs`
        // `a_switch_cancelled_mid_effect_brings_the_skipped_wallpaper_back`
        let running = on(|p| p == Phase::Running);
        for (id, s) in self.skipped.clone() {
            let gone = self.graph.kind_of(&id) != Some(NodeKind::Source)
                || self.pending_destroy.iter().any(|(_, x, _)| *x == id)
                || self.parked.as_ref().is_some_and(|pk| pk.id == id);
            let due = now >= s.opens_at;
            let mut wanted = false;
            let mut back = Vec::new();
            let mut meanwhile = Vec::new();
            let mut beside = Vec::new();
            for c in &s.conns {
                let empty = self.str_prop(&format!("lay:{c}:main"), "content").is_empty();
                if running.contains(c) {
                    wanted = true;
                } else if self.done_with(c, &id) {
                    continue;
                } else if let Some(waited) = self.pending_on(c) {
                    wanted = true;
                    if due && empty && waited != id {
                        beside.push(c.clone());
                    }
                } else if switching.contains(c) {
                    wanted = true;
                    if due && empty && self.tr.may_show_a(&format!("out:{c}"), &id, &self.graph) {
                        meanwhile.push(c.clone());
                    }
                } else {
                    back.push(c.clone());
                }
            }
            if gone || (!wanted && back.is_empty()) {
                self.skipped.remove(&id);
                self.sync_unopened();
                self.retire_unused(&id);
                continue;
            }
            if !back.is_empty() {
                log::event(
                    "snapshot",
                    Level::Info,
                    "snapshot.skipped_back",
                    None,
                    json!({ "id": id, "outputs": back }),
                );
                self.open_skipped(&id, "switch_ended");
                for c in back {
                    self.lay_standby(&c, true);
                    self.show_when_ready(&c, &id);
                }
                self.snapshot_dirty();
            } else if due && meanwhile.is_empty() && self.pending_show.contains_key(&id) {
                self.open_skipped(&id, "no_switch");
            }
            if !beside.is_empty() {
                self.open_skipped(&id, "slow_restore");
                if self.has_picture(&id) {
                    self.show_beside(&id, beside);
                }
            }
            if !meanwhile.is_empty() {
                self.open_skipped(&id, "slow_switch");
                self.pending_show.entry(id.clone()).or_default().extend(meanwhile);
                self.pending_since.entry(id.clone()).or_insert(now);
                self.mirror_pending();
            }
        }
    }

    /// Skipped source `id` shows on `conns`, in its own place, until the restored source each still
    /// waits for has its picture. Guard: `tests/supervise.rs`
    /// `a_crash_shows_the_old_wallpaper_beside_a_slow_one`.
    fn show_beside(&mut self, id: &str, conns: Vec<String>) {
        for c in &conns {
            self.lay_standby(c, true);
            let _ = self.graph.set(
                &p(&format!("lay:{c}:main.content")),
                PropValue::Str(id.to_string()),
            );
            self.pending_behind.insert(c.clone(), id.to_string());
        }
        log::event(
            "snapshot",
            Level::Info,
            "snapshot.pending_shown",
            None,
            json!({ "id": id, "outputs": conns, "ready": self.bool_prop(id, "ready"),
                    "broken": self.bool_prop(id, "broken") }),
        );
        self.snapshot_dirty();
    }

    /// Waits that no longer apply: the source or the output is gone, or something else is on
    /// that layer now (a hotplug's adopted transition, a direct `set`) — but the picture a wait
    /// started behind (`pending_behind`).
    fn prune_pending(&mut self) {
        let waiting = &self.pending_show;
        self.pending_behind
            .retain(|c, _| waiting.values().any(|cs| cs.contains(c)));
        let mut stale = BTreeSet::new();
        for (id, cs) in &self.pending_show {
            let gone = self.graph.kind_of(id) != Some(NodeKind::Source);
            for c in cs {
                let shown = self.str_prop(&format!("lay:{c}:main"), "content");
                if gone
                    || self.graph.kind_of(&format!("out:{c}")).is_none()
                    || (!shown.is_empty() && self.pending_behind.get(c) != Some(&shown))
                {
                    stale.insert(c.clone());
                }
            }
        }
        if !stale.is_empty() {
            // a skipped one is `tick_skipped`'s: the effect on its layer can still be cancelled
            let mut orphans = self.unpend(&stale);
            orphans.retain(|id| !self.skipped.contains_key(id));
            self.retire_dropped(orphans, &stale);
        }
    }

    /// `conn`'s layer, waiting for skipped source `id`, may show it now: it still shows what the
    /// wait began with, and no switch is about to put its own picture there.
    fn may_show_skipped(&self, conn: &str, id: &str) -> bool {
        let shown = self.str_prop(&format!("lay:{conn}:main"), "content");
        (shown.is_empty() || self.pending_behind.get(conn) == Some(&shown))
            && self.tr.may_show_a(&format!("out:{conn}"), id, &self.graph)
    }

    /// Resolve the waits, once per tick:
    /// - a source with a picture (`has_picture`) shows on every layer waiting for it;
    /// - a scene past its restart budget (`broken`) whose preview isn't still coming shows its
    ///   broken display (the preview, or nothing when it has none): it stays referenced, so the
    ///   next snapshot saves it `broken` and a restart restores it without a worker;
    /// - one that failed with no picture (`Error`: a file that won't open, a VRAM stop) leaves
    ///   its layers empty and goes — what shows then is the backend's call;
    /// - one that took longer than `pending_timeout` is given up the same way. A hold (low
    ///   VRAM, covered) keeps sources from loading, so its time doesn't count.
    fn show_pending(&mut self, evs: &[(String, SourceEvent)]) {
        if self.pending_show.is_empty() {
            return;
        }
        let now = Instant::now();
        let held = self.held();
        for (id, t) in &mut self.pending_since {
            // an unopened one's time counts from when it opens
            if held || self.skipped.get(id).is_some_and(|s| !s.opened) {
                *t = now;
            }
        }
        let errored: BTreeSet<&String> = evs
            .iter()
            .filter(|(_, ev)| matches!(ev, SourceEvent::Error { .. }))
            .map(|(id, _)| id)
            .collect();
        let mut show = Vec::new();
        let mut give_up = Vec::new();
        for id in self.pending_show.keys() {
            let broken = self.bool_prop(id, "broken");
            let preview_coming = self.host.scene(id).is_some_and(|sc| sc.preview_coming());
            let loading = self.bool_prop(id, "loading");
            let waited = self.pending_since.get(id).map_or(Duration::ZERO, |t| now - *t);
            if self.has_picture(id) || (broken && !preview_coming) {
                show.push(id.clone());
            } else if errored.contains(id) && !broken {
                give_up.push((id.clone(), "snapshot.pending_failed", waited, loading));
            } else if waited > pending_timeout(loading) {
                give_up.push((id.clone(), "snapshot.pending_timeout", waited, loading));
            }
        }
        for (id, kind, waited, loading) in give_up {
            let conns = self.pending_show.remove(&id).unwrap_or_default();
            self.mirror_pending();
            if self.skipped.remove(&id).is_some() {
                self.sync_unopened();
            }
            log::event(
                "snapshot",
                Level::Warn,
                kind,
                None,
                json!({ "id": id, "outputs": conns, "loading": loading,
                        "waited_ms": waited.as_secs_f64() * 1000.0 }),
            );
            self.retire_unused(&id);
            // the only screen in use shows another's rather than nothing (`output_added`), but never in a
            // playlist's or a switch's place. Guards: `tests/supervise.rs`
            // `a_lone_screen_whose_file_is_gone_shows_the_parked_wallpaper_or_its_playlists_next`,
            // `a_wallpaper_kept_for_a_screen_needs_the_same_monitor`
            let mut used = self.graph.ids_of(NodeKind::Output);
            used.retain(|o| self.bool_prop(o, "enabled"));
            if let [only] = &used[..]
                && let Some(c) = only.strip_prefix("out:").filter(|c| conns.contains(*c))
                && self.str_prop(&format!("lay:{c}:main"), "content").is_empty()
                && !self.programs.runs_on(&self.graph, only)
                && !self.switching(only)
                && let Some(pk) = self.unpark()
            {
                self.show_when_ready(c, &pk);
            }
            // one something else still uses goes on
            let gone = self.graph.kind_of(&id) != Some(NodeKind::Source)
                || self.pending_destroy.iter().any(|(_, x, _)| *x == id);
            if gone && kind == "snapshot.pending_timeout" {
                let now = self.rotation_now();
                self.programs.on_source_given_up(&id, now);
            }
        }
        if show.is_empty() {
            return;
        }
        let mut behind = Vec::new();
        for id in show {
            let mut conns = self.pending_show.remove(&id).unwrap_or_default();
            if self.skipped.contains_key(&id) {
                // not where the switch it waits beside shows its own next: that wait ends there
                let (here, not): (BTreeSet<String>, BTreeSet<String>) = conns
                    .into_iter()
                    .partition(|c| self.may_show_skipped(c, &id));
                conns = here;
                if !not.is_empty() {
                    self.pending_show.insert(id.clone(), not);
                }
                if conns.is_empty() {
                    continue;
                }
            }
            for c in &conns {
                if !self.skipped.contains_key(&id) {
                    self.lay_standby(c, false); // the one shown beside it lay its own way
                }
                behind.extend(self.pending_behind.remove(c));
                let _ = self.graph.set(
                    &p(&format!("lay:{c}:main.content")),
                    PropValue::Str(id.clone()),
                );
                if self.skipped.contains_key(&id) {
                    self.tr.adopt_a(&format!("out:{c}"), &id, &self.graph);
                }
            }
            log::event(
                "snapshot",
                Level::Info,
                "snapshot.pending_shown",
                None,
                json!({ "id": id, "outputs": conns, "ready": self.bool_prop(&id, "ready"),
                        "broken": self.bool_prop(&id, "broken") }),
            );
        }
        self.mirror_pending();
        // what those layers showed while they waited goes unless it shows elsewhere
        for old in behind {
            self.retire_unused(&old);
        }
    }

    /// Retire `id` unless something still uses it: a layer shows it, a layer waits for it, it
    /// stands by behind a switch, it is parked, or a transition holds it.
    fn retire_unused(&mut self, id: &str) {
        if self.graph.kind_of(id) != Some(NodeKind::Source)
            || self.shown_anywhere(id)
            || self.pending_show.contains_key(id)
            || self.skipped.contains_key(id)
            || self.parked.as_ref().is_some_and(|pk| pk.id == id)
        {
            return;
        }
        let (held, graves) = self.tr.held_sources();
        if graves.contains(id) || held.values().any(|s| s.contains(id)) {
            return;
        }
        self.retire(id);
    }

    /// The connectors of the outputs `alias` names (`out:*`, `out:<c>`).
    fn connectors_of(&self, alias: &str) -> Vec<String> {
        self.graph
            .resolve(alias)
            .iter()
            .filter_map(|o| o.strip_prefix("out:"))
            .map(str::to_string)
            .collect()
    }

    /// Ramp `id`'s `gain.anticlick` from its current value to silence over 30 ms on
    /// the **unpaused** base clock (`teardown_anim`) — the retire/park teardown, which
    /// must finish while the player is paused. The main Animator's ramp on the same slot
    /// (and any held onset of it) is dropped: one writer.
    fn teardown_ramp(&mut self, id: &str) {
        let path = p(&format!("{id}.gain.anticlick"));
        let cur = match self.graph.get(&path) {
            Ok(PropValue::F64(f)) => f,
            _ => 0.0,
        };
        self.anim.cancel_target(&path);
        self.onsets.cancel(id);
        self.tr.cancel_restore_onset(id);
        let now = self.base_now();
        self.teardown_anim.add(Animation {
            target: path,
            from: db_to_lin(cur),
            to: 0.0,
            start: now,
            duration: STOP_RAMP,
            curve: Curve::Linear,
            unit: AnimUnit::GainLinear,
            corr: None,
        });
    }

    /// Drop every animation and held onset on `id` (it's going now).
    fn forget_source_anims(&mut self, id: &str) {
        for slot in crate::units::GainSlot::ALL {
            let path = p(&format!("{id}.gain.{}", slot.as_str()));
            self.anim.cancel_target(&path);
            self.teardown_anim.cancel_target(&path);
            self.setting_anim.cancel_target(&path);
        }
        self.onsets.cancel(id);
        self.tr.cancel_restore_onset(id);
        self.fade_in.remove(id);
    }

    /// Drop `id`'s player-pause gate (if any) outright —
    /// closing its own dropout-probe window — wherever a gated source is retired,
    /// destroyed or parked. The gate's `gain.pause` value is left as it is (the caller
    /// decides: retire/park ramp `anticlick` to silence on top of it; a resume on a
    /// node-paused source resets it while silent).
    fn abandon_pause_gate(&mut self, id: &str) {
        if self.pause_gates.remove(id).is_none() {
            return;
        }
        if let Some(corr) = self.pause_gate_corr.remove(id) {
            let mono = log::mono_now().unwrap_or_default();
            self.dropout_windows.done(&corr.0, mono);
        }
    }

    /// Remove a source without a click (core invariant, item 10): an audible one is ramped
    /// to −96 over 30 ms (`gain.anticlick`) and destroyed when the ramp is over; a silent
    /// one — including one the player-level pause holds paused — goes at once.
    /// Returns the ramp length. Used by `destroy`, `stop`, output removal. The ramp runs on
    /// the unpaused clock and the source is kept out of the pause composition meanwhile,
    /// so a retire completes (and frees its decoder) while the player is paused.
    pub(crate) fn retire(&mut self, id: &str) -> Duration {
        if let Some((at, _, _)) = self.pending_destroy.iter().find(|(_, i, _)| i == id) {
            return at.saturating_sub(self.base_now()); // already on its way out
        }
        // Its audio still flows while paused only through a gate mid-ramp — decided
        // before the gate goes (retire becomes the sole writer from here).
        let flowing_gate = self.pause_gates.get(id).is_some_and(PauseGate::flowing);
        self.abandon_pause_gate(id);
        if self.graph.kind_of(id) != Some(NodeKind::Source) {
            let _ = self.graph.destroy(id);
            return Duration::ZERO;
        }
        if self.parked.as_ref().is_some_and(|pk| pk.id == id) {
            self.parked = None;
            self.graph.set_parked(None);
        }
        let effectively_paused = self.player_paused && !flowing_gate;
        let mut corr = None;
        let ramp = if !onset::audible(&self.graph, id, effectively_paused) {
            self.forget_source_anims(id);
            let _ = self.graph.destroy(id);
            Duration::ZERO
        } else {
            // A plain retire's own 30 ms anti-click ramp is a dropout-probe window
            // too — same mechanism as a transition's A, with a silent/empty "B".
            let a = crate::recipes::transition::snapshot_source(&self.graph, id);
            let b = crate::recipes::transition::AudioSourceSnapshot {
                id: String::new(),
                path: String::new(),
                position: 0.0,
                speed: 1.0,
                loop_: false,
                duration: None,
            };
            let mono = log::mono_now().unwrap_or_default();
            let c = log::new_corr("rt");
            self.dropout_windows.started(c.0.clone(), mono, vec![a], b);
            // Real time: the ramp runs on the unpaused clock.
            self.dropout_windows.done(&c.0, mono + STOP_RAMP);
            corr = Some(c);
            self.teardown_ramp(id);
            let at = self.base_now() + STOP_RAMP;
            self.pending_destroy.push((at, id.to_string(), false));
            STOP_RAMP
        };
        log::event(
            "runtime",
            Level::Debug,
            "source.retire",
            corr,
            json!({ "id": id, "ramp_ms": ramp.as_secs_f64() * 1000.0 }),
        );
        ramp
    }

    /// No output is left — keep the current wallpaper, silent and paused, until one
    /// comes back. `pending_b`: it's a transition's B that was never shown (it starts
    /// playing when unparked, whatever its pause state now). `connector`: parked for that
    /// connector (a restored output that isn't present) — shown when it appears. `group`: the
    /// gone output's, whose next one shows it. The park
    /// ramp runs on the unpaused clock.
    fn park(
        &mut self,
        id: &str,
        pending_b: bool,
        connector: Option<String>,
        group: Option<String>,
    ) {
        if self.fade_in.remove(id).is_some() && self.restore_fade_pending(id) {
            // Parked = silent; unpark ramps it in from −96.
            self.anim.cancel_target(&p(&format!("{id}.gain.anticlick")));
        }
        if let Some(old) = displaced(self.parked.as_ref(), id) {
            self.retire(&old); // `parked` is free again
            self.finish_parked_req(id);
        }
        let flowing_gate = self.pause_gates.get(id).is_some_and(PauseGate::flowing);
        self.abandon_pause_gate(id);
        self.onsets.cancel(id);
        let resume_paused = !pending_b && self.bool_prop(id, "paused");
        let silent = !onset::audible(&self.graph, id, self.player_paused && !flowing_gate);
        if silent {
            self.anim.cancel_target(&p(&format!("{id}.gain.anticlick")));
            let _ = self.graph.set(
                &p(&format!("{id}.gain.anticlick")),
                PropValue::F64(SILENT_DB),
            );
        } else {
            self.teardown_ramp(id);
        }
        let settle_at = self.base_now() + if silent { Duration::ZERO } else { STOP_RAMP };
        self.parked = Some(Parked {
            id: id.to_string(),
            resume_paused,
            settle_at: Some(settle_at),
            armed: silent,
            connector,
            group,
        });
        self.graph.set_parked(Some(id.to_string()));
        self.settle_parked(self.base_now());
        log::event(
            "runtime",
            Level::Info,
            "source.parked",
            None,
            json!({ "id": id, "resume_paused": resume_paused,
                    "connector": self.parked.as_ref().and_then(|pk| pk.connector.clone()) }),
        );
    }

    /// Once the park ramp is over: pause it, and put a transition's `xfade` at its final
    /// 0 dB (silent anyway at anticlick −96) so unparking only has to ramp anticlick back.
    /// `now` is the unpaused base clock.
    fn settle_parked(&mut self, now: Duration) {
        let Some(pk) = self.parked.as_mut() else {
            return;
        };
        if pk.settle_at.is_none_or(|at| at > now) {
            return;
        }
        if !pk.armed {
            pk.armed = true; // this tick sends the final −96; pause on the next one
            return;
        }
        pk.settle_at = None;
        let id = pk.id.clone();
        let _ = self
            .graph
            .set(&p(&format!("{id}.paused")), PropValue::Bool(true));
        let xf = p(&format!("{id}.gain.xfade"));
        self.anim.cancel_target(&xf);
        let _ = self.graph.set(&xf, PropValue::F64(0.0));
    }

    /// Show the parked wallpaper again: unpaused (unless it was paused before), ramped
    /// back in over 30 ms — on audio that is actually flowing (the ramp waits for
    /// `AudioFlowing`, bounded). Returns its id.
    fn unpark(&mut self) -> Option<String> {
        let pk = self.parked.take()?;
        self.graph.set_parked(None);
        if self.graph.kind_of(&pk.id) != Some(NodeKind::Source) {
            return None;
        }
        let id = pk.id.clone();
        let anticlick = p(&format!("{id}.gain.anticlick"));
        // The park ramp (if it's still running) stops here; `gain.pause` (a gate it had)
        // goes back to 0 dB while anticlick still holds it silent.
        self.teardown_anim.cancel_target(&anticlick);
        let _ = self
            .graph
            .set(&p(&format!("{id}.gain.pause")), PropValue::F64(0.0));
        let was_held = self.bool_prop(&id, "paused");
        let _ = self.graph.set(
            &p(&format!("{id}.paused")),
            PropValue::Bool(pk.resume_paused),
        );
        let now = self.now();
        let cur = match self.graph.get(&anticlick) {
            Ok(PropValue::F64(f)) => f,
            _ => SILENT_DB,
        };
        if was_held && !pk.resume_paused {
            // A real un-pause: silent until its audio flows, then 30 ms in.
            let _ = self.graph.set(&anticlick, PropValue::F64(SILENT_DB));
            self.onsets.schedule(
                &self.graph,
                &mut self.anim,
                PendingOnset {
                    id: id.clone(),
                    slot: "anticlick",
                    from: 0.0,
                    to: 1.0,
                    dur: STOP_RAMP,
                    curve: Curve::Linear,
                    requested: now,
                    corr: None,
                },
                now,
            );
        } else {
            // Unparked mid-park-ramp (still playing) or staying paused: ramp back from
            // where it is — no un-pause, nothing to wait for.
            self.anim.add(Animation {
                target: anticlick,
                from: db_to_lin(cur),
                to: 1.0,
                start: now,
                duration: STOP_RAMP,
                curve: Curve::Linear,
                unit: AnimUnit::GainLinear,
                corr: None,
            });
        }
        log::event(
            "runtime",
            Level::Info,
            "source.unparked",
            None,
            json!({ "id": id }),
        );
        self.finish_parked_req(&id);
        Some(id)
    }

    /// The `align: end` request parked with `b` is handed off now (an output shows
    /// it), or cancelled if `b` is no longer the parked wallpaper.
    fn finish_parked_req(&mut self, shown: &str) {
        let Some(req) = self.parked_req.take() else {
            return;
        };
        let at_ms = self.now().as_secs_f64() * 1000.0;
        if req.b == shown {
            log::event(
                "transition",
                Level::Info,
                "transition.handoff",
                Some(req.corr.clone()),
                json!({ "at_ms": at_ms, "to": req.b, "from": req.from.into_iter().collect::<Vec<_>>(),
                        "committed": true, "parked": true }),
            );
            log::event(
                "transition",
                Level::Info,
                "transition.done",
                Some(req.corr),
                json!({ "at_ms": at_ms, "to": req.b, "parked": true }),
            );
        } else {
            log::event(
                "transition",
                Level::Info,
                "transition.cancelled",
                Some(req.corr),
                json!({ "at_ms": at_ms, "reason": "superseded", "parked": true }),
            );
        }
    }

    /// A `transition` while **no output exists** (parked). It is
    /// accepted: B is created paused and silent and becomes the parked wallpaper (the old
    /// one is retired — it's paused and silent, so it goes at once), so a rotation keeps
    /// its place and the *last* target is what an output shows when one comes back. An
    /// `align: now` request is handed off at once; an `align: end` one waits for that
    /// output (the parked A is paused — its end can't come before) unless the parked A
    /// never ends (a scene or a still: `Now`), and a newer parked
    /// request supersedes it. Events: `transition.scheduled` → `.handoff {committed,
    /// parked}` → `.done` (or `.cancelled {reason: "superseded"}`), corr `tr-<n>`.
    pub(crate) fn transition_parked(
        &mut self,
        req: crate::recipes::TransitionReq,
    ) -> Result<(CorrId, String), ApiError> {
        let kind = req.to.get("kind").and_then(Value::as_str).unwrap_or("");
        let path = req.to.get("path").and_then(Value::as_str).unwrap_or("");
        let hint =
            "see docs/player/modules/runtime.md \u{a7} Outputs, hotplug and parking; `liascape-player ctl state`";
        if req.effect_id.as_deref() == Some("") {
            return Err(ApiError {
                code: "out_of_range",
                message: "effect_id must be a catalogue id, or null for a cut".into(),
                hint: hint.into(),
            });
        }
        if kind == "snapshot" {
            return Err(ApiError {
                code: "unsupported",
                message: "a transition's target can't be a snapshot source".into(),
                hint: hint.into(),
            });
        }
        if kind != "color" && path.is_empty() {
            return Err(ApiError {
                code: "out_of_range",
                message: "to.path must name a file (or set to.kind = \"color\")".into(),
                hint: hint.into(),
            });
        }
        let spans = crate::graph::typed_spans(req.spans.as_ref().unwrap_or(&Map::new()))?;
        let mut props = req.to.clone();
        props.insert("paused".into(), json!(true));
        props.insert("gain.anticlick".into(), json!(SILENT_DB));
        let b = self.graph.create(NodeKind::Source, None, props)?;
        // B is what an output shows when one is back: its layout waits for them with it. (Its `fit`
        // has no layer to go to; an output that comes back has the one it kept.)
        for (out, v) in spans {
            self.put_span(&out, v);
        }
        let corr = log::new_corr("tr");
        let at_ms = self.now().as_secs_f64() * 1000.0;
        log::event(
            "transition",
            Level::Info,
            "transition.scheduled",
            Some(corr.clone()),
            json!({ "at_ms": at_ms, "outputs": [], "to": b, "path": path, "method": req.method,
                    "align": req.align, "effect_id": req.effect_id,
                    "duration_ms": req.duration_ms, "parked": true, "origin": req.origin }),
        );
        let old = self.parked.take().map(|pk| pk.id);
        // A parked A that never ends (a scene, a still) has no end to wait
        // for — `align: end` is `Now`, exactly as in the recipe (`never_ends`).
        let wait_end = req.align == crate::recipes::transition::Align::End
            && !old
                .as_deref()
                .is_some_and(|o| crate::recipes::transition::never_ends(&self.graph, o));
        self.graph.set_parked(None);
        if let Some(prev) = self.parked_req.take() {
            log::event(
                "transition",
                Level::Info,
                "transition.cancelled",
                Some(prev.corr),
                json!({ "at_ms": at_ms, "reason": "superseded", "parked": true }),
            );
        }
        self.parked = Some(Parked {
            id: b.clone(),
            resume_paused: false,
            settle_at: None,
            armed: true,
            connector: None,
            group: group_of_alias(&req.outputs, &self.graph, &self.out_props),
        });
        self.graph.set_parked(Some(b.clone()));
        if let Some(old) = &old
            && old != &b
        {
            self.retire(old);
        }
        if wait_end {
            self.parked_req = Some(ParkedReq {
                corr: corr.clone(),
                b: b.clone(),
                from: old,
            });
        } else {
            log::event(
                "transition",
                Level::Info,
                "transition.handoff",
                Some(corr.clone()),
                json!({ "at_ms": at_ms, "to": b, "from": old.into_iter().collect::<Vec<_>>(),
                        "committed": true, "parked": true }),
            );
            log::event(
                "transition",
                Level::Info,
                "transition.done",
                Some(corr.clone()),
                json!({ "at_ms": at_ms, "to": b, "parked": true }),
            );
        }
        log::event(
            "runtime",
            Level::Info,
            "source.parked",
            Some(corr.clone()),
            json!({ "id": b, "resume_paused": false, "connector": null, "replaced": true }),
        );
        Ok((corr, b))
    }

    // ------------------------------------------------------------------ stop / quit

    /// `stop`: every in-flight transition is dropped (`transition.cancelled {reason:
    /// "stopped"}`), every layer emptied, every source ramped to silence over 30 ms
    /// (invariant #4) and then destroyed — a source the player pause holds paused is
    /// silent and goes at once. Then `player.paused` is cleared:
    /// a stop ends the session, so the next wallpaper starts playing.
    /// `instant` (stepped clock / quit): silence and destroy now — virtual time won't move
    /// on by itself.
    pub(crate) fn stop_all(&mut self, instant: bool) -> Vec<String> {
        let now = self.now();
        // The session ends — every program goes (its pending switches with the
        // transitions below).
        for id in self.programs.destroy_all(&self.graph) {
            let _ = self.graph.destroy(&id);
        }
        for st in self.tr.status() {
            log::event(
                "transition",
                Level::Info,
                "transition.cancelled",
                Some(st.corr.clone()),
                json!({ "reason": "stopped", "at_ms": now.as_secs_f64() * 1000.0 }),
            );
        }
        if let Some(req) = self.parked_req.take() {
            log::event(
                "transition",
                Level::Info,
                "transition.cancelled",
                Some(req.corr),
                json!({ "reason": "stopped", "at_ms": now.as_secs_f64() * 1000.0, "parked": true }),
            );
        }
        self.tr = Transitions::new();
        self.anim = Animator::new();
        self.setting_anim = Animator::new();
        self.onsets = Onsets::new();
        for l in self.graph.ids_of(NodeKind::Layer) {
            let _ = self
                .graph
                .set(&p(&format!("{l}.content")), PropValue::Str(String::new()));
        }
        for fx in self.graph.ids_of(NodeKind::Effect) {
            let _ = self.graph.destroy(&fx);
        }
        let ids = self.graph.ids_of(NodeKind::Source);
        forget_shown(&mut self.out_props, None);
        let corr = log::new_corr("stop");
        self.parked = None;
        self.graph.set_parked(None);
        self.pending_show.clear();
        self.mirror_pending();
        self.skipped.clear();
        self.sync_unopened();
        if instant {
            for id in &ids {
                let path = p(&format!("{id}.gain.anticlick"));
                let _ = self.graph.set(&path, PropValue::F64(SILENT_DB));
            }
            self.sync_sources(); // the −96 reaches mpv before the source goes
            for id in &ids {
                self.forget_source_anims(id);
                let _ = self.graph.destroy(id);
            }
            self.pending_destroy.clear();
            self.teardown_anim = Animator::new();
            self.sync_sources();
        } else {
            for id in &ids {
                self.retire(id);
            }
        }
        // Nothing the low-VRAM hold kept can come back now: it goes with the session.
        self.vram_clear("stopped");
        self.vram_note_end("stopped");
        // The session ends here — whatever comes next plays (the stop ramps above
        // run on the unpaused clock, so they complete either way).
        let _ = self.graph.set(&p("player.paused"), PropValue::Bool(false));
        // Nothing plays: scenes aren't in use until the next one starts.
        self.host.stop_spare("stop");
        self.refresh_srcs();
        log::event(
            "runtime",
            Level::Info,
            "player.stopped",
            Some(corr),
            json!({ "sources": ids }),
        );
        ids
    }

    /// Destroy every retired source whose ramp is over — `now` is the unpaused base
    /// clock — then settle a parked wallpaper whose park ramp is over.
    fn destroy_due(&mut self, now: Duration) {
        let mut due = Vec::new();
        for (at, id, armed) in &mut self.pending_destroy {
            if *at <= now {
                if *armed {
                    due.push(id.clone());
                } else {
                    *armed = true; // this tick's sync carries the final −96 dB
                }
            }
        }
        self.pending_destroy.retain(|(_, id, _)| !due.contains(id));
        for id in due {
            self.forget_source_anims(&id);
            let _ = self.graph.destroy(&id);
        }
        self.settle_parked(now);
    }

    /// `quit`: stop (ramped on the real clock), then exit once that's done.
    pub(crate) fn begin_quit(&mut self, why: &str) {
        if self.quit_at.is_some() {
            return;
        }
        log::event(
            "runtime",
            Level::Info,
            "player.quitting",
            None,
            json!({ "why": why }),
        );
        // What was on screen, not the empty graph `stop` leaves (a later `--restore`).
        self.snapshot_final();
        let instant = self.stepped();
        self.stop_all(instant);
        self.quit_at = Some(Instant::now() + STOP_RAMP * 4);
    }

    fn should_exit(&self) -> bool {
        self.quit_at
            .is_some_and(|at| self.pending_destroy.is_empty() || Instant::now() >= at)
    }

    /// Final teardown: every source gone (cores to the reaper), the reaper joined with a
    /// bounded wait, stragglers logged. Returns the number of stragglers.
    fn shutdown(&mut self) -> usize {
        for id in self.graph.ids_of(NodeKind::Source) {
            let _ = self.graph.destroy(&id);
        }
        self.pending_destroy.clear();
        self.sync_sources();
        self.host.stop_spare("player stop");
        // a requested capture is still written (each bounded by its encode)
        self.capture.shutdown(&self.gfx);
        let t = Instant::now();
        self.host.finish_teardown(Duration::from_millis(500));
        // The render worker frees every render context it still holds (each before
        // its core goes to the reaper) and exits; one it couldn't free is a straggler too.
        let render_left = self.host.render_worker().map_or(0, |w| {
            let t = Instant::now();
            let left = w.shutdown(REAPER_WAIT);
            log::event(
                "runtime",
                if left > 0 { Level::Warn } else { Level::Info },
                "render_worker.stopped",
                None,
                json!({ "left": left, "waited_ms": t.elapsed().as_secs_f64() * 1000.0 }),
            );
            left
        });
        // An async open still creating its core counts like a reaper straggler.
        let left =
            reaper::shutdown(REAPER_WAIT) + crate::sources::host::opening_pending() + render_left;
        if left > 0 {
            log::event(
                "runtime",
                Level::Warn,
                "mpv.reaper_stragglers",
                None,
                json!({ "count": left, "waited_ms": t.elapsed().as_secs_f64() * 1000.0 }),
            );
        }
        // Kills any in-flight dropout-probe ffmpeg decode
        // outright and joins its analysis thread, bounded the same way as the mpv
        // reaper above.
        let t_dropout = Instant::now();
        let dropout_left = dropout::shutdown(REAPER_WAIT);
        if dropout_left > 0 {
            log::event(
                "runtime",
                Level::Warn,
                "probe.dropout_analysis_stragglers",
                None,
                json!({
                    "count": dropout_left,
                    "waited_ms": t_dropout.elapsed().as_secs_f64() * 1000.0,
                }),
            );
        }
        // Every stream is gone: now the bus can go (nothing gets moved to the default sink).
        self.audio.close();
        // The final snapshot is on disk: its fsync is the disk's time, not the player's (0.1–
        // 11.8 s under heavy I/O), so `player.exit` reports it apart from the rest.
        let t_snap = Instant::now();
        self.snap.writer.finish();
        let snapshot_wait_ms = t_snap.elapsed().as_secs_f64() * 1000.0;
        if let Some(tok) = self.snap.timer.take() {
            self.handle.remove(tok);
        }
        log::event(
            "runtime",
            Level::Info,
            "player.exit",
            None,
            json!({ "reaper_wait_ms": t.elapsed().as_secs_f64() * 1000.0,
                    "snapshot_wait_ms": snapshot_wait_ms }),
        );
        self.flush_tap();
        for c in self.server.clients.values_mut() {
            c.flush();
        }
        left
    }

    // ------------------------------------------------------------------ snapshot

    /// A graph change: save [`snapshot::DEBOUNCE`] after the first unsaved one (a burst of
    /// changes = one write; a continuous animation can't postpone it).
    fn snapshot_dirty(&mut self) {
        if self.snap.frozen || self.snap.due.is_some() {
            return;
        }
        self.snap.due = Some(Instant::now() + snapshot::DEBOUNCE);
        if self.snap.timer.is_none() {
            // Only wakes the loop (the stepped clock has no tick timer); `after_dispatch`
            // writes it.
            self.snap.timer = self
                .handle
                .insert_source(
                    Timer::from_duration(snapshot::DEBOUNCE),
                    |_, _, rt: &mut Runtime| {
                        rt.snap.timer = None;
                        TimeoutAction::Drop
                    },
                )
                .ok();
        }
    }

    /// Write the snapshot if it's due: the debounce is over, or [`snapshot::REFRESH`]
    /// passed while a video plays (positions move without graph changes).
    pub(crate) fn snapshot_maybe(&mut self) {
        if self.snap.frozen {
            return;
        }
        if self.programs.def_dirty() || self.programs.resume_dirty() {
            self.snapshot_dirty(); // program.json / resume.json go with the next write
        }
        let now = Instant::now();
        let due = match self.snap.due {
            Some(d) => now >= d,
            None => {
                self.snap
                    .last_write
                    .is_none_or(|t| now.duration_since(t) >= snapshot::REFRESH)
                    && self.media_playing()
            }
        };
        if due {
            self.write_snapshot();
        }
    }

    /// A video or scene is playing: its position moves without graph changes, so the
    /// snapshot refreshes every `snapshot::REFRESH` — so does a program's play time.
    fn media_playing(&self) -> bool {
        (self.programs.any_started() && !self.player_paused)
            || self.graph.ids_of(NodeKind::Source).iter().any(|id| {
            onset::kind_has_audio(&self.str_prop(id, "kind"))
                && self.bool_prop(id, "ready")
                && !self.bool_prop(id, "paused")
        })
    }

    /// What `snapshot.json` would hold now (`crate::snapshot::capture`).
    pub(crate) fn capture_snapshot(&self) -> Snapshot {
        let status = self.tr.status();
        let standby: BTreeMap<String, snapshot::Standby> = self
            .skipped
            .values()
            .flat_map(|s| &s.conns)
            .filter_map(|c| Some((c.clone(), self.standby_snap(c)?)))
            .collect();
        let mut snap = snapshot::capture(&snapshot::Capture {
            graph: &self.graph,
            anim: &self.anim,
            setting_anim: &self.setting_anim,
            transitions: &status,
            parked: self.parked.as_ref().map(|pk| snapshot::ParkedSnap {
                id: pk.id.clone(),
                resume_paused: pk.resume_paused,
                connector: pk.connector.clone(),
                group: pk.group.clone(),
            }),
            remembered: &self.out_props,
            pending: &self.pending_show,
            standby: &standby,
        });
        // what `restore_programs` will find on a program's outputs
        let saved = |outputs: &str| {
            let first = self.graph.resolve(outputs).into_iter().next();
            first
                .and_then(|o| snap.outputs.get(o.strip_prefix("out:")?)?.content.clone())
                .or_else(|| snap.parked.as_ref().map(|pk| pk.id.clone()))
        };
        snap.programs = self.programs.snaps(&saved);
        snap
    }

    fn write_snapshot(&mut self) {
        // `program.json` first (a definition changed), then the snapshot whose
        // program state names that revision.
        if self.programs.def_dirty() {
            let f = self.programs.program_file(&self.graph);
            self.snap
                .writer
                .send_file(crate::recipes::program::store::FILE, f.to_bytes());
        }
        if self.programs.resume_dirty() {
            let b = self.programs.resume_bytes();
            self.snap
                .writer
                .send_file(crate::recipes::program::resume::FILE, b);
        }
        let bytes = self.capture_snapshot().to_bytes();
        self.snap.writer.send(bytes);
        self.snap.last_write = Some(Instant::now());
        self.snap.due = None;
        if let Some(tok) = self.snap.timer.take() {
            self.handle.remove(tok);
        }
    }

    /// Exit (quit / SIGTERM / a lost compositor): queue the snapshot of what is on screen
    /// now and write no more — the teardown that follows empties the graph.
    fn snapshot_final(&mut self) {
        if self.snap.frozen {
            return;
        }
        self.programs.mark_def_dirty();
        self.programs.put_all_points(&self.graph); // quit: each playlist's resume point
        self.write_snapshot();
        self.snap.frozen = true;
    }

    /// `--restore`: load `<state>/snapshot.json` and recreate it; a corrupt or
    /// unknown-version file is moved aside (`snapshot.invalid.json`) and the player starts
    /// empty — never a crash loop over a bad file.
    fn restore_from_disk(&mut self, opts: &ServeOpts) {
        let dir = &opts.state_dir;
        match snapshot::load(dir) {
            Ok(Some(s)) => {
                self.restore_snapshot(s, opts.session_start, opts.switch_follows.as_deref())
            }
            Ok(None) => log::event(
                "snapshot",
                Level::Info,
                "snapshot.none",
                None,
                json!({ "dir": dir.display().to_string() }),
            ),
            Err(reason) => {
                let moved = snapshot::set_aside(dir);
                log::event(
                    "snapshot",
                    Level::Warn,
                    "snapshot.invalid",
                    None,
                    json!({ "reason": reason,
                            "moved_to": moved.map(|m| m.display().to_string()),
                            "hint": "starting empty; the next snapshot replaces it" }),
                );
            }
        }
    }

    /// Recreate a snapshot (`docs/player/modules/persistence.md`): player props; each saved connector that is
    /// present gets its output props, main-layer settings and content (fresh source ids,
    /// at the saved positions); a saved connector that is missing keeps its props and its
    /// content for when it appears (`screen_memory`; so does one with another monitor on it, which shows what
    /// All does), and the first such content — unless a
    /// present output shows it or one is parked already — is parked for it; the saved parked
    /// wallpaper is shown on the outputs that show nothing and kept nothing of their own, else
    /// parked again; a present connector the snapshot
    /// didn't know shows the current wallpaper (as hotplug would); one in use whose group nothing
    /// shows gets the wallpaper parked for a missing connector of that group. Audible sources start
    /// silent and ramp in over 30 ms once ready. `switch_follows`: what these outputs show isn't
    /// opened yet ([`Skipped`]).
    fn restore_snapshot(
        &mut self,
        mut snap: Snapshot,
        session_start: bool,
        switch_follows: Option<&str>,
    ) {
        // `docs/player/modules/programs.md` § Playlist start and resume points: a session start of a `start_over` program never shows the item
        // it was on — that item isn't restored at all (the program starts afresh below).
        let starting_over = if session_start {
            self.starting_over(&mut snap)
        } else {
            BTreeMap::new()
        };
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        let age_ms = now_ms.saturating_sub(snap.saved_unix_ms);
        // A mute or unmute while no player ran reached nobody: the backend's correction needs its reconnect (up to 5 s
        // later, never with the app closed), and what plays would be heard until then.
        // Guard: tests/api.rs a_mute_while_the_player_is_away_is_never_heard
        let mute_db = crate::paths::user_mute_file()
            .and_then(|f| snapshot::user_mute(&f, snap.saved_unix_ms))
            .map(|muted| if muted { SILENT_DB } else { 0.0 });
        if let Some(db) = mute_db {
            for s in snap.sources.values_mut() {
                s.gains.insert("mute".into(), db);
            }
        }
        self.apply_props("player", &snap.player);
        let monitors: BTreeMap<String, screen_memory::Monitor> = self
            .graph
            .ids_of(NodeKind::Output)
            .iter()
            .filter_map(|o| Some((o.strip_prefix("out:")?.to_string(), self.monitor_on(o))))
            .collect();
        let present: BTreeSet<String> = monitors.keys().cloned().collect();
        // another monitor where one was is a screen of its own. Guard: `tests/supervise.rs`
        // `another_monitor_at_a_restart_is_a_screen_of_its_own`
        let strangers = screen_memory::seat(&mut snap, &monitors);
        let empty = |rt: &Runtime, c: &str| {
            rt.str_prop(&format!("lay:{c}:main"), "content").is_empty()
                && !rt.pending_show.values().any(|cs| cs.contains(c))
        };
        let mut made: BTreeMap<String, String> = BTreeMap::new();
        let mut standby: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut places = BTreeMap::new();
        let mut outputs = Vec::new();
        let mut missing = Vec::new();
        for (conn, o) in &snap.outputs {
            if present.contains(conn) {
                self.apply_remembered(&format!("out:{conn}"), &o.props);
            }
        }
        let mut kept = BTreeMap::new();
        for (conn, props) in &snap.output_props {
            if present.contains(conn) {
                kept.extend(self.apply_remembered(&format!("out:{conn}"), props).map(|s| (conn, s)));
            } else {
                self.out_props.insert(conn.clone(), props.clone());
            }
        }
        if !present.is_empty() && !present.iter().any(|c| self.in_use(c)) {
            // at least one output stays in use
            let first = present.iter().next().cloned().unwrap_or_default();
            let _ = self
                .graph
                .set(&p(&format!("out:{first}.enabled")), PropValue::Bool(true));
        }
        let unused: Vec<String> = present
            .iter()
            .filter(|c| !self.in_use(c))
            .cloned()
            .collect();
        for c in unused {
            self.backend.set_shown(&self.gfx, &c, false);
        }
        for (conn, o) in &snap.outputs {
            if !present.contains(conn) {
                let props = screen_memory::of_saved(&snap, conn, o);
                if !props.is_empty() {
                    self.out_props.insert(conn.clone(), props);
                }
                if let Some(c) = &o.content {
                    missing.push((conn.clone(), c.clone()));
                }
                continue;
            }
            self.apply_props(&format!("lay:{conn}:main"), &o.layer);
            if let Some(c) = &o.content
                && self.in_use(conn)
                && let Some(id) = self.restored_source(&snap, c, &mut made)
            {
                self.show_when_ready(conn, &id);
            }
            if let Some(k) = &o.standby
                && self.in_use(conn)
            {
                standby.entry(k.clone()).or_default().insert(conn.clone());
                places.insert(conn.clone(), self.standby_places(conn, &o.standby_layout));
            }
            outputs.push(conn.clone());
        }
        // what All shows, in the fit it has there (the app's own for that screen comes with its first sync)
        let (content, fit) = screen_memory::alls(&snap, &monitors);
        let fit: Map<String, Value> = fit.into_iter().map(|f| ("fit".to_string(), f)).collect();
        for conn in &strangers {
            self.apply_props(&format!("lay:{conn}:main"), &fit);
            if let Some(id) = content.as_deref().and_then(|c| self.restored_source(&snap, c, &mut made)) {
                self.show_when_ready(conn, &id);
            }
        }
        // The player went while a switch was still bringing its B: B comes back in its place, and
        // what it was to replace stands by again. Guard: `tests/supervise.rs`
        // `a_crash_while_the_switch_loads_keeps_the_skipped_wallpaper`,
        // `a_crash_shows_the_old_wallpaper_on_the_one_screen_that_waits`.
        for (k, conns) in standby {
            let opened = made.contains_key(&k); // another output shows it
            if let Some(id) = self.restored_source(&snap, &k, &mut made) {
                let opens_at = Instant::now() + switch_wait();
                let places =
                    conns.iter().filter_map(|c| Some((c.clone(), places.remove(c)?))).collect();
                self.skipped.insert(id, Skipped { conns, opens_at, opened, places });
            }
        }
        self.sync_unopened();
        if let Some(pk) = &snap.parked
            && !made.contains_key(&pk.id)
        {
            // one that kept its own shows that, unless this is its group's newer one
            let its = |c: &String| {
                let group = self.str_prop(&format!("out:{c}"), "group");
                pk.connector.as_ref() == Some(c)
                    || parked_for(
                        pk.connector.as_deref(),
                        pk.group.as_deref(),
                        &group,
                        &self.graph,
                        &self.out_props,
                    )
            };
            let blank: Vec<String> = present
                .iter()
                .filter(|c| empty(self, c) && self.in_use(c) && (!kept.contains_key(c) || its(c)))
                .cloned()
                .collect();
            if !blank.is_empty() {
                if let Some(id) = self.restored_source(&snap, &pk.id, &mut made) {
                    for c in blank {
                        self.show_when_ready(&c, &id);
                    }
                }
            } else if let Some(id) = self.restored_source(&snap, &pk.id, &mut made) {
                self.park(&id, false, pk.connector.clone(), pk.group.clone());
            }
        }
        // one missing output's wallpaper is kept open, every other one's only as data (`out_props`). Guard:
        // `tests/supervise.rs::two_screens_missing_at_a_restart_each_get_their_own_back`
        for (conn, c) in missing {
            if self.parked.is_none()
                && !made.contains_key(&c) // a present output shows it
                && let Some(id) = self.restored_source(&snap, &c, &mut made)
            {
                self.park(&id, false, Some(conn), None);
            }
        }
        for conn in &present {
            if !empty(self, conn) || !self.in_use(conn) {
                continue;
            }
            if let Some(cur) = self.current_in_group(conn) {
                if !snap.outputs.contains_key(conn) {
                    self.show_when_ready(conn, &cur);
                }
            } else if self.park_fits(conn)
                && let Some(pk) = self.unpark()
            {
                // the outputs that showed its group's wallpaper are gone: this one shows it now
                self.show_when_ready(conn, &pk);
            } else if !self.show_kept(conn, kept.remove(conn))
                && strangers.contains(conn)
                && present.iter().filter(|c| self.in_use(c)).count() == 1
                && let Some(pk) = self.unpark()
            {
                // the only one in use: another group's rather than nothing, as when it is plugged in
                self.show_when_ready(conn, &pk);
            }
        }
        log::event(
            "snapshot",
            Level::Info,
            "snapshot.restored",
            None,
            json!({ "sources": made.len(), "outputs": outputs, "age_ms": age_ms,
                    "parked": self.parked.as_ref().map(|pk| pk.id.clone()), "ids": made,
                    "user_mute_db": mute_db }),
        );
        if let Some(alias) = switch_follows {
            self.skip_for_switch(alias);
        }
        self.restore_programs(&snap, &starting_over, session_start, mute_db);
    }

    /// [`Skipped::places`] of `conn`, whose layout is that of the source its layer waits for:
    /// `saved` = how the one standing by lay there (`OutputSnap::standby_layout`).
    fn standby_places(
        &self,
        conn: &str,
        saved: &Map<String, Value>,
    ) -> Vec<(PropPath, PropValue, PropValue)> {
        let out = format!("out:{conn}");
        if self.other_monitor(&out, saved).is_some() {
            return Vec::new();
        }
        let ats = [
            (NodeKind::Output, "span", p(&format!("{out}.span"))),
            (NodeKind::Layer, "fit", p(&format!("lay:{conn}:main.fit"))),
        ];
        ats.into_iter()
            .filter_map(|(kind, prop, at)| {
                let old = Graph::typed_for_set(kind, prop, saved.get(prop)?).ok()?;
                let new = self.graph.get(&at).ok()?;
                (old != new).then_some((at, old, new))
            })
            .collect()
    }

    /// `--session-start`: every `program.json` program whose `start_mode` is `start_over`
    /// → the item it was on (id → path), and that item taken off the snapshot's outputs and its parked
    /// slot, so it is never created. What a gone output kept goes at the start (`forget_shown`), or its
    /// group's playlist comes before it (`rejoin_group`). Guard:
    /// `tests/program.rs::session_start_start_over_never_shows_a_gone_screens_old_item`
    fn starting_over(&self, snap: &mut Snapshot) -> BTreeMap<String, Option<String>> {
        use crate::recipes::program::store;
        let mut out = BTreeMap::new();
        let Ok(Some(file)) = store::load(&self.snap.writer.dir) else {
            return out;
        };
        for def in &file.programs {
            if def.props.get("start_mode").and_then(Value::as_str) == Some("resume") {
                continue;
            }
            let last = snap
                .programs
                .iter()
                .find(|x| x.id == def.id)
                .and_then(|x| x.current_path.clone());
            if let Some(path) = &last {
                let ids: BTreeSet<String> = snap
                    .sources
                    .iter()
                    .filter(|(_, s)| &s.path == path)
                    .map(|(k, _)| k.clone())
                    .collect();
                for o in snap.outputs.values_mut() {
                    if o.content.as_ref().is_some_and(|c| ids.contains(c)) {
                        o.content = None;
                    }
                }
                if snap.parked.as_ref().is_some_and(|pk| ids.contains(&pk.id)) {
                    snap.parked = None;
                }
            }
            out.insert(def.id.clone(), last);
        }
        out
    }

    /// `recipes::program::store`: after the snapshot's sources, every program of
    /// `<state>/program.json` is created again and given its saved state
    /// (`Programs::restore`): current = what its first output shows (or the parked
    /// wallpaper) when that is its saved item. `mute_db`: the user's mute, newer than what was
    /// saved — the next wallpapers start with it too.
    fn restore_programs(
        &mut self,
        snap: &Snapshot,
        starting_over: &BTreeMap<String, Option<String>>,
        session_start: bool,
        mute_db: Option<f64>,
    ) {
        use crate::recipes::program::store;
        let mut file = match store::load(&self.snap.writer.dir) {
            Ok(Some(f)) => f,
            Ok(None) => return,
            Err(reason) => {
                log::event(
                    "program",
                    Level::Warn,
                    "program.restore_failed",
                    None,
                    json!({ "reason": reason, "hint": "starting without programs" }),
                );
                return;
            }
        };
        if let Some(db) = mute_db {
            for def in &mut file.programs {
                let defaults = def.props.entry("defaults").or_insert_with(|| json!({}));
                if let Some(d) = defaults.as_object_mut() {
                    d.insert("gain.mute".into(), json!(db));
                }
            }
        }
        for def in &file.programs {
            if let Err(e) = self
                .graph
                .create(NodeKind::Program, Some(def.id.clone()), def.props.clone())
            {
                log::event(
                    "program",
                    Level::Warn,
                    "program.restore_failed",
                    None,
                    json!({ "id": def.id, "reason": e.to_string() }),
                );
                continue;
            }
            let _ = self.programs.configure(&def.id, &mut self.graph);
            let outputs = match self.graph.get(&p(&format!("{}.outputs", def.id))) {
                Ok(PropValue::Str(s)) => s,
                _ => "out:*".to_string(),
            };
            let first = self.graph.resolve(&outputs).into_iter().next();
            let conn = first.as_deref().and_then(|o| o.strip_prefix("out:"));
            // the parked one is its item only when it is its group's: it waits for its own outputs beside
            // another's. Guard: `tests/supervise.rs::a_playlist_missing_at_a_restart_goes_on_when_its_screen_is_back`
            let group = group_of_alias(&outputs, &self.graph, &self.out_props);
            let its = |pk: &&Parked| group.as_ref().is_none_or(|g| pk.is_for(g, &self.graph, &self.out_props));
            let shown = conn
                .and_then(|c| self.graph.resolve(&format!("cur:{c}")).into_iter().next())
                .or_else(|| self.parked.as_ref().filter(its).map(|pk| pk.id.clone()));
            let saved = snap.programs.iter().find(|x| x.id == def.id);
            // another client's switch was on its way: until its B shows the program is on its item,
            // which stands by
            let its = |id: &str| {
                let path = saved.and_then(|s| s.current_path.as_deref());
                path == Some(self.str_prop(id, "path").as_str())
            };
            let standby = conn.and_then(|c| self.standby_on(c)).filter(|id| its(id));
            let shown = match (shown, standby) {
                (Some(b), Some(a)) if !its(&b) => Some(a.to_string()),
                (shown, _) => shown,
            };
            self.programs.restore_rng(&def.id, saved.and_then(|s| s.rng));
            let now = self.rotation_now();
            if let Some(last) = starting_over.get(&def.id) {
                // a session start, start over: its order only, then a fresh start (a cut)
                self.programs
                    .restore(&def.id, def, None, file.rev, None, &mut self.graph);
                let cat = &self.cat;
                let acts = self.programs.session_start(
                    &def.id,
                    last.as_deref(),
                    now,
                    &|e| cat.defaults(e),
                );
                self.run_program_actions(acts);
                continue;
            }
            self.programs
                .restore(&def.id, def, saved, file.rev, shown, &mut self.graph);
            self.programs.arm_ladder(&def.id, now);
            if session_start {
                let cat = &self.cat;
                let acts =
                    self.programs
                        .session_start(&def.id, None, now, &|e| cat.defaults(e));
                self.run_program_actions(acts);
            }
        }
    }

    /// Whether `id`'s `gain.anticlick` animation is still the restore fade-in (not
    /// superseded by a recipe's or a park's ramp).
    fn restore_fade_pending(&self, id: &str) -> bool {
        self.anim
            .corr_of(&p(&format!("{id}.gain.anticlick")))
            .is_some_and(|c| c.0 == RESTORE_FADE)
    }

    /// A restored source is ready: start its 30 ms ramp in — unless something else took
    /// its `gain.anticlick` meanwhile (a transition's hold ramp: that one rules).
    fn start_restore_fade(&mut self, id: &str, reason: &str) {
        if !self.restore_fade_pending(id) {
            return;
        }
        onset::started(
            id,
            "anticlick",
            reason,
            Duration::ZERO,
            Some(CorrId(RESTORE_FADE.into())),
        );
        self.anim.add(Animation {
            target: p(&format!("{id}.gain.anticlick")),
            from: db_to_lin(SILENT_DB),
            to: 1.0,
            start: self.now(),
            duration: STOP_RAMP,
            curve: Curve::Linear,
            unit: AnimUnit::GainLinear,
            corr: Some(CorrId(RESTORE_FADE.into())),
        });
    }

    /// Create (once per saved id) the source the snapshot saved as `saved`. An audible one
    /// (a playing video) starts at `gain.anticlick` −96 and ramps in over 30 ms once ready
    /// (core invariant: a stream that will be heard starts silent): until then a
    /// not-yet-started animation to 0 dB holds its place (`fade_in`).
    fn restored_source(
        &mut self,
        snap: &Snapshot,
        saved: &str,
        made: &mut BTreeMap<String, String>,
    ) -> Option<String> {
        if let Some(id) = made.get(saved) {
            return Some(id.clone());
        }
        let id = self.recreated(saved, snap.sources.get(saved)?)?;
        made.insert(saved.to_string(), id.clone());
        Some(id)
    }

    /// The source `s` was, made again (`from`: whose, for the log).
    fn recreated(&mut self, from: &str, s: &snapshot::SourceSnap) -> Option<String> {
        let mut props = s.create_props();
        // A video or a scene (its worker's stream) will be heard — not a scene
        // restored broken (its preview, no worker, nothing to fade in).
        let audible = onset::kind_has_audio(&s.kind) && !s.paused && !s.broken;
        if audible {
            props.insert("gain.anticlick".into(), json!(SILENT_DB));
        }
        match self.graph.create(NodeKind::Source, None, props) {
            Ok(id) => {
                if audible {
                    // Starts "never" until `start_restore_fade` re-adds it at Ready.
                    self.anim.add(Animation {
                        target: p(&format!("{id}.gain.anticlick")),
                        from: db_to_lin(SILENT_DB),
                        to: 1.0,
                        start: self.now() + Duration::from_secs(365 * 24 * 3600),
                        duration: STOP_RAMP,
                        curve: Curve::Linear,
                        unit: AnimUnit::GainLinear,
                        corr: Some(CorrId(RESTORE_FADE.into())),
                    });
                    self.fade_in.insert(id.clone(), FadeWait::default());
                }
                Some(id)
            }
            Err(e) => {
                log::event(
                    "snapshot",
                    Level::Warn,
                    "snapshot.source_failed",
                    None,
                    json!({ "source": from, "path": s.path, "error": e.to_string() }),
                );
                None
            }
        }
    }

    // ------------------------------------------------------------------ stepped mode

    /// `step {ms}` (stepped clock only). The reply is deferred until the step is done;
    /// meanwhile the client's later requests wait (per-client FIFO). At most
    /// [`STEP_QUEUE_MAX`] steps wait behind the running one.
    pub(crate) fn queue_step(
        &mut self,
        client: u64,
        req: Value,
        dt: Duration,
    ) -> Result<(), ApiError> {
        if self.step_queue.len() >= STEP_QUEUE_MAX {
            return Err(ApiError {
                code: "busy",
                message: format!("{STEP_QUEUE_MAX} steps are already queued"),
                hint: "wait for each `step` reply before sending the next".into(),
            });
        }
        self.step_queue.push_back((client, req, dt));
        self.advance_step();
        Ok(())
    }

    fn begin_step(&mut self, client: u64, req: Value, dt: Duration) {
        let t = Stretch::start();
        if let ClockKind::Stepped(c) = &self.clock {
            c.step(dt);
        }
        self.cover_tick();
        self.automute_tick();
        self.update_player_paused();
        // the desktop pointer's newest reading (and any queued surface samples) before the step
        self.pointer_events();
        let now = self.now();
        self.run_anims(now);
        self.destroy_due(now);
        let t_sync = Instant::now();
        self.sync_sources();
        let sync_d = t_sync.elapsed();
        self.update_sources();

        let dt_s = dt.as_secs_f64();
        let mut waits = Vec::new();
        for id in self.host.ids() {
            // A scene gets the same virtual time (no duration: never clamped
            // or wrapped) and ticks exactly it (`SceneSource::step_to`).
            let scene = self.host.scene(&id).is_some();
            let video = match self.host.mpv(&id) {
                Some(m) => crate::sources::Source::kind(m) == "video",
                None if scene => false,
                None => continue,
            };
            let num = |prop: &str| match self.graph.get(&p(&format!("{id}.{prop}"))) {
                Ok(PropValue::F64(f)) => f,
                Ok(PropValue::I64(i)) => i as f64,
                _ => 0.0,
            };
            let flag = |prop: &str| {
                matches!(
                    self.graph.get(&p(&format!("{id}.{prop}"))),
                    Ok(PropValue::Bool(true))
                )
            };
            let (paused, looped, speed, dur) =
                (flag("paused"), flag("loop"), num("speed"), num("duration"));
            let start = num("position");
            let lt = self.local.entry(id.clone()).or_insert(LocalTime {
                t: start,
                steps: 0,
                reset: None,
            });
            if let Some(r) = lt.reset.take() {
                lt.t = r;
            } else if lt.steps > 0 && !paused && !self.player_paused {
                // Player-level pause freezes virtual media time too, same as a
                // node-level pause — `step_seek` below then sees an unchanged target and
                // skips the seek entirely (`docs/player/modules/runtime.md` § Stepped clock).
                lt.t += dt_s * speed;
            }
            lt.steps += 1;
            if dur > 0.0 {
                if looped {
                    lt.t = lt.t.rem_euclid(dur);
                } else {
                    lt.t = lt.t.clamp(0.0, dur);
                }
            }
            let at_end = video && !looped && dur > 0.0 && lt.t >= dur;
            let t_now = lt.t;
            if let Some(s) = self.host.scene_mut(&id) {
                s.step_to(t_now);
                let opened = !s.is_ready();
                waits.push(StepWait {
                    id,
                    t: t_now,
                    video: false,
                    seeked: true,
                    done: false,
                    opened,
                });
                continue;
            }
            if let Some(m) = self.host.mpv_mut(&id) {
                m.step_end(at_end);
            }
            waits.push(StepWait {
                id,
                t: t_now,
                video,
                seeked: false,
                done: false,
                opened: false,
            });
        }
        let hosted: BTreeSet<String> = self.host.ids().into_iter().collect();
        self.local.retain(|id, _| hosted.contains(id));

        let timer = self
            .handle
            // Only wakes the loop: `after_dispatch` → `advance_step` sees the deadline.
            .insert_source(
                Timer::from_duration(STEP_TIMEOUT),
                |_, _, _: &mut Runtime| TimeoutAction::Drop,
            )
            .ok();
        self.step = Some(PendingStep {
            client,
            req,
            deadline: Instant::now() + STEP_TIMEOUT,
            waits,
            timer,
            work: t.elapsed(),
            sync: sync_d,
        });
    }

    /// Run the step machinery as far as it goes now — iteratively: start the next queued
    /// step whenever none is running, re-check the running one, repeat while they finish.
    pub(crate) fn advance_step(&mut self) {
        loop {
            if self.step.is_none() {
                match self.step_queue.pop_front() {
                    Some((c, r, dt)) => self.begin_step(c, r, dt),
                    None => return,
                }
            }
            if !self.check_step() {
                return; // still waiting for frames
            }
        }
    }

    /// Re-check the running step: seek ready sources; when every frame is in (or the
    /// deadline passed) finish its tick and reply. `true` = it finished.
    fn check_step(&mut self) -> bool {
        let Some(mut st) = self.step.take() else {
            return true;
        };
        let t = Stretch::start();
        self.update_sources();
        let mut opened_now = false;
        for w in st.waits.iter_mut().filter(|w| !w.done) {
            if let Some(s) = self.host.scene(&w.id) {
                let status = s.step_status();
                // Its worker came up during this step: the frame gets a STEP_TIMEOUT of its own.
                if w.opened && !matches!(status, StepStatus::Pending("ready")) {
                    w.opened = false;
                    opened_now = true;
                }
                if matches!(status, StepStatus::Done | StepStatus::Broken(_)) {
                    w.done = true;
                }
                continue;
            }
            let Some(m) = self.host.mpv_mut(&w.id) else {
                w.done = true; // gone meanwhile
                continue;
            };
            if !w.seeked {
                match m.step_status() {
                    StepStatus::Broken(_) => {
                        w.done = true;
                        continue;
                    }
                    _ if !m.is_ready() => {
                        w.opened = true;
                        continue;
                    }
                    _ => {}
                }
                w.seeked = true;
                opened_now |= w.opened;
                if w.video
                    && m.step_target() != Some(w.t)
                    && let Err(e) = m.step_seek(w.t)
                {
                    log::event(
                        "runtime",
                        Level::Warn,
                        "step.seek_failed",
                        None,
                        json!({ "id": w.id, "error": e.to_string() }),
                    );
                    w.done = true;
                    continue;
                }
            }
            match m.step_status() {
                StepStatus::Done | StepStatus::Broken(_) => w.done = true,
                StepStatus::Pending(_) => {}
            }
        }
        st.work += t.elapsed();
        // A fresh source's open (core, demux, first decoded frame) is not its frame's wait: once
        // it is ready, its seek gets a STEP_TIMEOUT of its own. Under load an open alone took
        // ~2 s, and the seek it then sent timed out at once (`t=0.000s, waiting for seek reply`).
        // Still bounded: a source not ready at the first deadline times out there (`ready`).
        if opened_now {
            st.deadline = Instant::now() + STEP_TIMEOUT;
            if let Some(tok) = st.timer.take() {
                self.handle.remove(tok);
            }
            st.timer = self
                .handle
                .insert_source(
                    Timer::from_duration(STEP_TIMEOUT),
                    |_, _, _: &mut Runtime| TimeoutAction::Drop,
                )
                .ok();
        }
        let all_done = st.waits.iter().all(|w| w.done);
        if !all_done && Instant::now() < st.deadline {
            self.step = Some(st);
            return false;
        }
        if let Some(tok) = st.timer.take() {
            self.handle.remove(tok);
        }
        let result = if all_done {
            Ok(())
        } else {
            let pending: Vec<String> = st
                .waits
                .iter()
                .filter(|w| !w.done)
                .map(|w| {
                    let status = self
                        .host
                        .mpv(&w.id)
                        .map(|m| m.step_status())
                        .or_else(|| self.host.scene(&w.id).map(|s| s.step_status()));
                    let what = match status {
                        Some(StepStatus::Pending(what)) => what,
                        _ => "?",
                    };
                    format!("{} (t={:.3}s, waiting for {what})", w.id, w.t)
                })
                .collect();
            Err(ApiError {
                code: "timeout",
                message: format!(
                    "step: no frame within {} s from {}",
                    STEP_TIMEOUT.as_secs(),
                    pending.join(", ")
                ),
                hint: "`liascape-player ctl probe '{\"name\":\"sources\"}'` shows each source's \
                       state; `ctl logs '{\"kind_prefix\":\"source.\"}'` its events"
                    .into(),
            })
        };
        if let Err(e) = &result {
            log::event(
                "runtime",
                Level::Warn,
                "step.timeout",
                None,
                json!({ "error": e.message }),
            );
        }
        self.finish_tick(st.work, st.sync);
        let now_ms = self.now().as_secs_f64() * 1000.0;
        self.respond(
            st.client,
            &st.req,
            result.map(|()| json!({ "now_ms": now_ms })),
        );
        // The client's requests queued behind this step may proceed now.
        if let Some(c) = self.server.clients.get_mut(&st.client) {
            c.awaiting = false;
            c.more_input = true;
        }
        true
    }

    // ------------------------------------------------------------------ API plumbing

    /// Route queued log events to subscribers (before any reply, so a command's events
    /// reach its own connection before its result).
    pub(crate) fn flush_tap(&mut self) {
        let dropped = self.tap.dropped();
        if dropped > self.tap_dropped_seen {
            self.tap_dropped_seen = dropped;
            warn_limited(
                &mut self.warned,
                "api.tap_overflow".into(),
                "api",
                "api.tap_overflow",
                json!({ "dropped_total": dropped,
                        "hint": "a subscriber's events outran the loop; narrow its topics" }),
            );
        }
        for _ in 0..8 {
            let evs = self.tap.drain();
            if evs.is_empty() {
                break;
            }
            self.server.route(&evs);
        }
    }

    /// Send a reply to `client`.
    pub(crate) fn respond(&mut self, client: u64, id: &Value, r: Result<Value, ApiError>) {
        self.flush_tap();
        let line = match &r {
            Ok(v) => proto::ok_line(id, v.clone()),
            Err(e) => proto::err_line(id, e),
        };
        if let Some(c) = self.server.clients.get_mut(&client) {
            c.send_line(&line);
        }
    }

    /// Read + handle what client `cid` sent; flush its output.
    pub(crate) fn client_io(&mut self, cid: u64, readable: bool, writable: bool) {
        if readable {
            let lines = match self.server.clients.get_mut(&cid) {
                // FIFO: nothing more is read while a deferred reply is outstanding.
                Some(c) if c.awaiting => Vec::new(),
                Some(c) => c.read_lines(),
                None => return,
            };
            let mut lines = lines.into_iter();
            while let Some(line) = lines.next() {
                let Some(c) = self.server.clients.get_mut(&cid) else {
                    return;
                };
                if c.dead.is_some() {
                    break;
                }
                if c.awaiting {
                    // Wait for the deferred reply; keep the rest, in order, for later.
                    c.unread(std::iter::once(line).chain(lines.by_ref()).collect());
                    break;
                }
                if line.iter().all(u8::is_ascii_whitespace) {
                    continue;
                }
                match proto::parse(&line) {
                    Ok(req) => match {
                        let t = Instant::now();
                        let r = handlers::handle(self, cid, &req);
                        self.stats.request(t.elapsed(), &req.cmd);
                        r
                    } {
                        Some(r) => self.respond(cid, &req.id, r),
                        None => {
                            // Deferred (`step`, `capture`) — unless answered at once.
                            if (self.step_pending_for(cid, &req.id)
                                || self.capture.pending_for(cid, &req.id))
                                && let Some(c) = self.server.clients.get_mut(&cid)
                            {
                                c.awaiting = true;
                            }
                        }
                    },
                    Err((id, e)) => self.respond(cid, &id, Err(e)),
                }
            }
        }
        if writable && let Some(c) = self.server.clients.get_mut(&cid) {
            c.flush();
        }
    }

    /// Register a freshly accepted client with the loop (edge-triggered, read + write).
    fn register_client(&mut self, cid: u64) {
        let Some(c) = self.server.clients.get_mut(&cid) else {
            return;
        };
        let src = Generic::new(ClientFd(c.raw_fd()), Interest::BOTH, Mode::Edge);
        match self
            .handle
            .insert_source(src, move |r, _, rt: &mut Runtime| {
                let t = Stretch::start();
                rt.client_io(cid, r.readable || r.error, r.writable);
                let open = rt.host.take_open_time();
                rt.stats.busy(t.elapsed(), open, "client");
                Ok(PostAction::Continue)
            }) {
            Ok(tok) => c.token = Some(tok),
            Err(e) => c.dead = Some(format!("loop registration failed: {e}")),
        }
    }

    /// After every dispatch: forward + update sources if mpv woke us, advance a pending
    /// step, read clients with input left, deliver events, drop dead clients.
    fn after_dispatch(&mut self) {
        let t = Stretch::start();
        self.stats.iterations += 1;
        // Changes from handlers reach the sources promptly; mpv wakes update textures.
        if self.sync_due() {
            self.sync_sources();
        } else {
            self.arm_gain_timer_if_needed();
        }
        if self.wake_pending {
            self.wake_pending = false;
            self.update_woken_sources();
        }
        self.advance_step();
        if self.capture.in_flight() > 0 {
            self.pump_captures();
        }
        self.capture.expire_spare(&self.gfx);
        let more: Vec<u64> = self
            .server
            .clients
            .iter()
            .filter(|(_, c)| c.more_input && !c.awaiting && c.dead.is_none())
            .map(|(id, _)| *id)
            .collect();
        for cid in more {
            self.client_io(cid, true, false);
        }
        let open = self.host.take_open_time();
        self.stats.busy(t.elapsed(), open, "dispatch");
        self.flush_tap();
        for c in self.server.clients.values_mut() {
            c.flush();
            c.finish_eof();
        }
        let dead = self.server.take_dead();
        for mut c in dead {
            if let Some(tok) = c.token.take() {
                self.handle.remove(tok);
            }
            drop(c); // closes the socket, after its registration is gone
        }
        self.tap.set_topics(self.server.topics());
        self.snapshot_maybe();
    }

    /// F6b: whether this iteration's `sync_sources` could do anything the tick's own (every
    /// tick, at the highest refresh) wouldn't — a change to forward (a handler's `set`, a
    /// recipe's step), a node created or destroyed or re-routed, an async open finished, a
    /// low-VRAM stop/resume, a pause gate, a retire or a park in flight. Not on an iteration
    /// that only brought a worker frame (each one is a wake) or a fast gain push (which
    /// forwards its own changes): those `sync_sources` walked every source for nothing, and
    /// each worker frame paid for every worker. The stepped clock always syncs.
    fn sync_due(&self) -> bool {
        self.stepped()
            || self.graph.has_changes()
            || self.graph.picture_rev() != self.snap.seen_rev
            || self.graph.demand_rev() != self.synced_demand_rev
            || self.host.sync_pending()
            || !self.pause_gates.is_empty()
            || !self.pending_destroy.is_empty()
            || self.parked.as_ref().is_some_and(|pk| pk.settle_at.is_some())
    }

    fn has_more_input(&self) -> bool {
        self.server
            .clients
            .values()
            .any(|c| c.more_input && !c.awaiting && c.dead.is_none())
    }

    /// Hand finished GPU readbacks of `capture` to `lia-capture`; while one is still on the
    /// GPU a 1 ms timer re-polls it (a stepped loop has no tick to do it).
    pub(crate) fn pump_captures(&mut self) {
        self.capture.pump(&self.gfx, None);
        self.finish_captures();
        if self.capture_timer || !self.capture.waiting_gpu() {
            return;
        }
        self.capture_timer = true;
        if let Err(e) = self.handle.insert_source(
            Timer::from_duration(CAPTURE_POLL),
            |_, _, rt: &mut Runtime| {
                rt.capture.pump(&rt.gfx, None);
                rt.finish_captures();
                if rt.capture.waiting_gpu() {
                    TimeoutAction::ToDuration(CAPTURE_POLL)
                } else {
                    rt.capture_timer = false;
                    TimeoutAction::Drop
                }
            },
        ) {
            // every dispatch still pumps: a capture finishes at the next wake-up
            self.capture_timer = false;
            log::event(
                "runtime",
                Level::Warn,
                "loop.capture_timer_failed",
                None,
                json!({ "error": e.to_string() }),
            );
        }
    }

    /// Answer every `capture` whose file `lia-capture` finished writing (its buffer unmapped
    /// first); its client's later requests may proceed (a client has at most one deferred
    /// reply: nothing more is read from it meanwhile).
    pub(crate) fn finish_captures(&mut self) {
        for d in self.capture.take_done(&self.gfx) {
            self.respond(d.client, &d.id, d.result);
            if let Some(c) = self.server.clients.get_mut(&d.client) {
                c.awaiting = false;
                c.more_input = true;
            }
        }
    }

    /// Whether client `cid`'s request `req` is a step still running or queued.
    fn step_pending_for(&self, cid: u64, req: &Value) -> bool {
        self.step
            .as_ref()
            .is_some_and(|s| s.client == cid && &s.req == req)
            || self
                .step_queue
                .iter()
                .any(|(c, r, _)| *c == cid && r == req)
    }
}

/// Emit a warning at most once per [`WARN_EVERY`] per `key` (e.g. node + reason); the
/// next one carries `suppressed`: how many were swallowed meanwhile.

/// The seam probe (design §11; `probe::frames` module doc): count a composed frame of
/// `output` that drew `missing` as transparent, and log each run of such frames once —
/// `output.seam {output, missing}` (warn) when it starts, `output.seam_end {output, frames}`
/// (info) at the next whole frame. A scene that draws nothing on purpose (a VRAM stop under
/// `player.scene_vram_stop_shows` `nothing`) is no hole. Guard:
/// `tests/api.rs::scene_over_vram_limit_can_show_nothing`.
fn note_composed(
    frames: &mut BTreeMap<String, FrameStats>,
    output: &str,
    refresh_mhz: u32,
    missing: &[String],
    host: &SourceHost,
) {
    let holes: Vec<String>;
    let shows_nothing = |id: &str| host.scene(id).is_some_and(|s| s.shows_nothing());
    let missing = if missing.iter().any(|m| shows_nothing(m)) {
        holes = missing.iter().filter(|m| !shows_nothing(m)).cloned().collect();
        &holes[..]
    } else {
        missing
    };
    let st = frames
        .entry(output.to_string())
        .or_insert_with(|| FrameStats::new(refresh_mhz, Instant::now()));
    match st.on_composed(missing) {
        crate::probe::frames::SeamEdge::None => {}
        crate::probe::frames::SeamEdge::Started => log::event(
            "compose",
            Level::Warn,
            "output.seam",
            None,
            json!({ "output": format!("out:{output}"), "missing": missing }),
        ),
        crate::probe::frames::SeamEdge::Ended(n) => log::event(
            "compose",
            Level::Info,
            "output.seam_end",
            None,
            json!({ "output": format!("out:{output}"), "frames": n }),
        ),
    }
}

fn warn_limited(
    warned: &mut BTreeMap<String, (Instant, u64)>,
    key: String,
    comp: &'static str,
    kind: &str,
    mut fields: Value,
) {
    let now = Instant::now();
    match warned.get_mut(&key) {
        Some((at, n)) if now.duration_since(*at) < WARN_EVERY => {
            *n += 1;
        }
        e => {
            let suppressed = e.map_or(0, |(_, n)| *n);
            if let Value::Object(m) = &mut fields {
                m.insert("suppressed".into(), json!(suppressed));
            }
            log::event(comp, Level::Warn, kind, None, fields);
            warned.insert(key, (now, 0));
        }
    }
    if warned.len() > 1024 {
        warned.retain(|_, (at, _)| now.duration_since(*at) < WARN_EVERY);
    }
}

/// Block SIGINT/SIGTERM for the whole process (before any thread exists) and return a
/// signalfd that reports them — a clean `quit` instead of a kill.
fn signal_fd() -> Result<OwnedFd, String> {
    unsafe {
        let mut set: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut set);
        libc::sigaddset(&mut set, libc::SIGINT);
        libc::sigaddset(&mut set, libc::SIGTERM);
        if libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut()) != 0 {
            return Err("pthread_sigmask failed".into());
        }
        let fd = libc::signalfd(-1, &set, libc::SFD_NONBLOCK | libc::SFD_CLOEXEC);
        if fd < 0 {
            return Err(format!("signalfd: {}", std::io::Error::last_os_error()));
        }
        Ok(OwnedFd::from_raw_fd(fd))
    }
}

/// `liascape-player serve [--headless …]`: run until `quit` / SIGINT / SIGTERM (or the Wayland
/// connection is lost — then every source is silenced and torn down, and it returns `Err`).
pub fn serve(opts: ServeOpts) -> Result<(), ServeError> {
    crate::mem::apply_policy(); // Allocator policy, first thing (before the mpv cores exist)
    // Before any EGL/GL, ours or mpv's: NVIDIA uses its shader cache dir only if it exists.
    // Guard: tests/api.rs serve_creates_the_shader_cache_dir.
    let shader_cache = crate::gfx::shader_cache::ensure_from_env();
    if opts.wayland {
        crate::wl::apply_driver_env(); // Before any thread (setenv) and before EGL
    }
    supervise::make_sent_faults_fatal(); // `kill -SEGV` crashes, never shrugged off
    let sigfd = signal_fd()?;
    log::init(&opts.state_dir, opts.log_level).map_err(|e| {
        format!(
            "event log in {}: {e} (set XDG_STATE_HOME to a writable directory)",
            opts.state_dir.display()
        )
    })?;
    crate::mem::log_policy();
    if opts.wayland {
        crate::wl::log_driver_env();
    }
    // A restarted child says why, first thing (the supervisor has no socket).
    let restart_event = opts
        .supervised
        .as_ref()
        .and_then(|s| s.restart.as_ref())
        .map(|r| r.event_fields(supervise::mono_ms()));
    if let Some(f) = &restart_event {
        log::event(
            "supervisor",
            Level::Warn,
            "supervisor.restart",
            None,
            f.clone(),
        );
    }
    crate::gfx::shader_cache::log_outcome(&shader_cache);
    if std::env::var(supervise::TEST_CRASH_ENV).as_deref() == Ok("startup") {
        log::event(
            "runtime",
            Level::Warn,
            "test.crash",
            None,
            json!({ "env": supervise::TEST_CRASH_ENV }),
        );
        std::process::abort(); // test knob (tests/supervise.rs): crash at startup
    }
    let (listener, mut socket_file) = crate::api::server::bind(&opts.socket, opts.own_socket_dir)?;
    // Wayland: connect first (EGL needs the wl_display), then the context on it. Both
    // failure classes here are "compositor/EGL not available yet" — the
    // supervisor retries these with backoff, unlike `bind`'s "already running" above.
    let wl = if opts.wayland {
        Some(crate::wl::Wayland::connect().map_err(ServeError::NoCompositor)?)
    } else {
        None
    };
    // The bus comes after the socket (a second instance exits above without touching
    // PipeWire) and the compositor connection (a start waiting for its compositor doesn't
    // load and unload a sink in the user's session on every retry). Its thread connects in
    // the background (never blocking serve on the audio server, which may not be up on a cold boot)
    // while EGL and the catalogue come up; sources play into it unless `--ao` routes them
    // elsewhere (then there's none).
    let audio_started = Instant::now();
    let audio = Audio::start(opts.ao.as_deref());
    let (gfx, wl_source) = if let Some((wl, src)) = wl {
        let gfx = Gfx::new_wayland(wl.display_ptr())
            .map_err(|e| ServeError::NoCompositor(format!("EGL on Wayland: {e}")))?;
        (gfx, Some((wl, src)))
    } else {
        let gfx = Gfx::new_offscreen()
            .map_err(|e| ServeError::NoCompositor(format!("no EGL device: {e}")))?;
        (gfx, None)
    };
    crate::health::warm(); // the VRAM check, off the loop (hello.health)
    let cat = match Catalogue::resolve_dir() {
        Some(dir) => Catalogue::load(&dir).map_err(|e| format!("effect catalogue: {e}"))?,
        None => {
            log::event(
                "runtime",
                Level::Warn,
                "effects.missing",
                None,
                json!({ "hint": "no transitions/ directory resolved (LIASCAPE_TRANSITIONS_DIR, \
                                 ~/.local/lib/liascape/transitions, the repo); \
                                 only cuts are available" }),
            );
            Catalogue::empty()
        }
    };
    let composer = Composer::new(&gfx)?;

    let mut event_loop: EventLoop<'static, Runtime> =
        EventLoop::try_new().map_err(|e| format!("event loop: {e}"))?;
    let handle = event_loop.handle();
    let (ping, ping_src) = calloop::ping::make_ping().map_err(|e| format!("ping: {e}"))?;
    let tap = Arc::new(EventTap::new(ping));
    log::set_tap(Some(tap.clone()));

    // A bounded wait for the bus's first session, so a normal start (setup ~0.2 s, mostly
    // overlapped with the startup above) opens its sources straight onto the bus; past
    // `BUS_STARTUP_WAIT` from the start the loop runs anyway, sources open on mpv's default
    // device and move onto the bus when it comes up (`track_bus_route`).
    let bus_route = audio.wait_bus(audio_started, audio_started + BUS_STARTUP_WAIT);
    let mut base = Map::new();
    if let Some(ao) = &opts.ao {
        base.insert("ao".into(), json!(ao));
    }
    if let (Some(bus), Some((true, _))) = (&audio.bus, bus_route) {
        base.insert("audio_device".into(), json!(bus.device()));
    }
    // mpv's GL shader cache under the player's state dir (repeat opens skip the
    // shader compile that otherwise dominates a switch's loop time).
    let shader_cache = opts.state_dir.join("shader-cache");
    if std::fs::create_dir_all(&shader_cache).is_ok() {
        base.insert(
            "shader_cache_dir".into(),
            json!(shader_cache.display().to_string()),
        );
    }
    // `kind: scene` sources. The worker binary (none → a scene's open fails
    // naming it; `hello` has no `scene` capability), crash records under the state dir, and
    // the synthetic test renderer only when this process runs with
    // `LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES=1` (production never sets it).
    if let Some(bin) = crate::paths::scene_worker_bin() {
        base.insert("scene_worker".into(), json!(bin));
    }
    base.insert(
        "scene_crash_dir".into(),
        json!(opts.state_dir.join("crashes")),
    );
    if std::env::var("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES").as_deref() == Ok("1") {
        base.insert("allow_synthetic".into(), json!(true));
    }
    let clock = match opts.clock {
        ClockMode::Real => ClockKind::Real(MonoClock::new()),
        ClockMode::Stepped => {
            base.insert("stepped".into(), json!(true));
            ClockKind::Stepped(SteppedClock::new())
        }
    };
    let (backend, wl_source): (Box<dyn OutputBackend>, _) = match wl_source {
        Some((wl, src)) => (Box::new(wl), Some(src)),
        None => {
            let mut h = Headless::new(&gfx, &opts.outputs);
            h.set_content_paced(opts.redraw_content);
            (Box::new(h), None)
        }
    };
    // `capture` encodes on `lia-capture`; a finished one wakes the loop, which answers it.
    let (capture_ping, capture_ping_src) =
        calloop::ping::make_ping().map_err(|e| format!("ping: {e}"))?;
    handle
        .insert_source(capture_ping_src, |_, _, rt: &mut Runtime| {
            rt.finish_captures()
        })
        .map_err(|e| format!("event loop: {}", e.error))?;
    let mut rt = Runtime {
        gfx,
        cat,
        composer,
        graph: Graph::new(),
        anim: Animator::new(),
        clock,
        host: SourceHost::new(base),
        tr: Transitions::new(),
        programs: Programs::new(),
        tr_backlog: Vec::new(),
        backend,
        server: Server::default(),
        tap,
        handle: handle.clone(),
        stats: LoopStats::default(),
        tick_period: Duration::from_secs_f64(1.0 / 60.0),
        src_events: Vec::new(),
        last_event: BTreeMap::new(),
        wake_regs: BTreeMap::new(),
        wake_pending: false,
        woken: Vec::new(),
        vsync: BTreeMap::new(),
        pace_timer: None,
        synced_demand_rev: (0, 0),
        step: None,
        step_queue: VecDeque::new(),
        capture: crate::api::capture::Capturer::new(Arc::new(move || capture_ping.ping())),
        capture_timer: false,
        local: BTreeMap::new(),
        pending_destroy: Vec::new(),
        teardown_anim: Animator::new(),
        setting_anim: Animator::new(),
        onsets: Onsets::new(),
        parked_req: None,
        bus_route: bus_route.unwrap_or((false, 0)),
        quit_at: None,
        parked: None,
        warned: BTreeMap::new(),
        tap_dropped_seen: 0,
        started: Instant::now(),
        redraw: Redraw::new(),
        routes: crate::redraw::Routes::default(),
        frames: BTreeMap::new(),
        audio,
        out_props: BTreeMap::new(),
        snap: SnapState {
            writer: snapshot::Writer::start(&opts.state_dir),
            due: None,
            last_write: None,
            seen_rev: 0,
            frozen: false,
            timer: None,
        },
        supervised: opts.supervised.clone(),
        restart_event,
        fade_in: BTreeMap::new(),
        pending_show: BTreeMap::new(),
        pending_behind: BTreeMap::new(),
        rejoin_due: BTreeMap::new(),
        awaiting_switch: BTreeMap::new(),
        pending_since: BTreeMap::new(),
        skipped: BTreeMap::new(),
        player_paused: false,
        user_paused: false,
        play_clock: Excised::default(),
        rotation_clock: Excised::default(),
        gain_history: GainHistory::new(),
        scene_envelopes: dropout::SceneEnvelopes::new(),
        dropout_windows: PendingWindows::new(),
        dropout_due: Vec::new(),
        pause_gates: BTreeMap::new(),
        pause_gate_prev: false,
        pause_gate_corr: BTreeMap::new(),
        gain_timer_armed: false,
        sysmon: None,
        scene_assets_for: None,
        next_budget: Instant::now(),
        vram: VramState {
            monitor: None,
            timing: crate::vram::Timing::from_env(),
            seen: 0,
            low: crate::vram::LowVram::new(crate::vram::Timing::from_env()),
            needs: BTreeMap::new(),
            estimates: Default::default(),
            note: None,
            hold: None,
            over_since: BTreeMap::new(),
            last: None,
            pids: Vec::new(),
        },
        cover: crate::signal::CoverRt::idle(),
        desktop_pointer: crate::signal::cursor::PointerRt::idle(),
        heard: Default::default(),
        automute: crate::signal::automute::AutoMuteRt::new(
            crate::signal::automute::env_enabled(),
        ),
    };
    // The backend's outbox (`<state>/outbox.jsonl`), compacted on `lia-snapshot`
    let runner = rt.snap.writer.runner();
    crate::outbox::install(crate::outbox::Outbox::open(
        &opts.state_dir,
        runner.map(|r| Box::new(move |f| r.run(f)) as crate::outbox::Spawner),
    ));
    rt.update_scene_assets();
    rt.start_cover();
    rt.start_desktop_pointer();
    rt.start_automute();
    if opts.debug {
        let _ = rt.graph.set(&p("player.debug"), PropValue::Bool(true));
    }
    rt.apply_output_changes();
    // The per-playlist resume points, restore or not (`docs/player/modules/programs.md`
    // § Playlist start and resume points)
    rt.programs.load_resume(&opts.state_dir);
    if opts.restore {
        rt.restore_from_disk(&opts);
    }
    // Always save the starting state soon: a crash right after a fresh (non-restore) start
    // must not bring back an older session's snapshot.
    rt.snapshot_dirty();

    let ins = |e: calloop::InsertError<_>| format!("event loop: {}", e.error);
    handle
        .insert_source(
            Generic::new(listener, Interest::READ, Mode::Level),
            |_, l, rt: &mut Runtime| {
                for cid in rt.server.accept(l) {
                    rt.register_client(cid);
                }
                Ok(PostAction::Continue)
            },
        )
        .map_err(ins)?;
    handle
        .insert_source(ping_src, |_, _, _: &mut Runtime| {})
        .map_err(|e| format!("event loop: {}", e.error))?;
    handle
        .insert_source(
            Generic::new(sigfd, Interest::READ, Mode::Level),
            |_, fd, rt: &mut Runtime| {
                let mut info = [0u8; 128];
                let fd = std::os::fd::AsRawFd::as_raw_fd(&**fd);
                unsafe { libc::read(fd, info.as_mut_ptr().cast(), info.len()) };
                rt.begin_quit("signal");
                Ok(PostAction::Continue)
            },
        )
        .map_err(|e| format!("event loop: {}", e.error))?;
    if let Some(src) = wl_source {
        // The queue dispatches into the backend's sctk state; hotplug/configures/frame
        // callbacks are applied after the dispatch (`apply_output_changes`, `render_paced`).
        handle
            .insert_source(src, |_, queue, rt: &mut Runtime| {
                match rt.backend.as_wayland_mut() {
                    Some(w) => queue.dispatch_pending(&mut w.state),
                    None => Ok(0),
                }
            })
            .map_err(|e| format!("event loop: {}", e.error))?;
    }
    if opts.clock == ClockMode::Real {
        // mpv cores are created on a worker thread; its ping wakes the
        // loop, whose next `sync_sources` opens the source (GL half on this thread).
        // Stepped mode keeps synchronous opens (its frames must be deterministic).
        let (open_ping, open_ping_src) =
            calloop::ping::make_ping().map_err(|e| format!("ping: {e}"))?;
        handle
            .insert_source(open_ping_src, |_, _, _: &mut Runtime| {})
            .map_err(|e| format!("event loop: {}", e.error))?;
        rt.host
            .set_async_open(Some(Arc::new(move || open_ping.ping())));
        // Render contexts (creation, first render, every frame) on `lia-render`.
        // Real clock only, like the async opens it rides on.
        if opts.render_worker {
            match crate::sources::RenderWorker::start(&rt.gfx) {
                Ok(w) => {
                    log::event(
                        "render",
                        Level::Info,
                        "render_worker.started",
                        None,
                        json!({}),
                    );
                    rt.host.set_render_worker(Some(w));
                }
                Err(e) => log::event(
                    "render",
                    Level::Warn,
                    "render_worker.unavailable",
                    None,
                    json!({ "reason": e, "hint": "mpv sources render on the loop" }),
                ),
            }
        }
        let period = rt.tick_period;
        handle
            .insert_source(
                Timer::from_duration(period),
                |deadline, _, rt: &mut Runtime| {
                    rt.tick();
                    let next = deadline + rt.tick_period;
                    let now = Instant::now();
                    TimeoutAction::ToInstant(if next <= now {
                        now + rt.tick_period
                    } else {
                        next
                    })
                },
            )
            .map_err(|e| format!("event loop: {}", e.error))?;
    } else {
        // Stepped: render once so captures before the first step see the empty outputs.
        rt.tick();
    }
    log::event(
        "runtime",
        Level::Info,
        "player.started",
        None,
        json!({
            "pid": std::process::id(),
            "version": env!("CARGO_PKG_VERSION"),
            "socket": opts.socket.display().to_string(),
            "clock": rt.clock_name(),
            "backend": rt.backend.kind(),
            "outputs": rt.backend.outputs().iter().map(|o| o.name.clone()).collect::<Vec<_>>(),
            "effects": rt.cat.ids().len(),
        }),
    );

    let mut fatal = None;
    loop {
        let timeout = if rt.has_more_input() {
            Some(Duration::ZERO)
        } else if rt.quit_at.is_some() {
            Some(Duration::from_millis(5))
        } else {
            None
        };
        if let Err(e) = event_loop.dispatch(timeout, &mut rt) {
            // E.g. the compositor went away: silence + tear down like a quit, then fail.
            log::event(
                "runtime",
                Level::Error,
                "loop.failed",
                None,
                json!({ "error": e.to_string(), "backend": rt.backend.kind() }),
            );
            fatal = Some(format!("event loop ({} backend): {e}", rt.backend.kind()));
            rt.snapshot_final(); // the restarted player (exit 3) restores what was shown
            rt.stop_all(true);
            break;
        }
        rt.after_dispatch();
        // The render worker died (a panic on `lia-render`): every mpv picture would
        // freeze and every open wait out the attach timeout — fail like a lost compositor
        // instead (silenced + torn down, exit 3: the supervisor restarts with `--restore`).
        if rt.quit_at.is_none()
            && let Some(reason) = rt.host.render_worker().and_then(|w| w.died())
        {
            log::event(
                "runtime",
                Level::Error,
                "loop.failed",
                None,
                json!({ "error": format!("render worker died: {reason}"),
                        "backend": rt.backend.kind() }),
            );
            fatal = Some(format!("render worker died: {reason}"));
            rt.snapshot_final();
            rt.stop_all(true);
            break;
        }
        rt.apply_output_changes();
        rt.pointer_events();
        if rt.backend.paced() {
            rt.render_paced();
        }
        if rt.should_exit() {
            break;
        }
    }
    let stragglers = rt.shutdown();
    log::set_tap(None);
    if stragglers > 0 {
        // An mpv core is still being destroyed on the reaper thread: a normal exit would
        // run atexit/static destructors (libmpv, ffmpeg, EGL) under it. The log is already
        // on disk (every event is flushed), so remove the socket + lock and leave now with
        // the status a normal return would give (item 16) — a failed loop's EXIT_RUNTIME,
        // never 0: the supervisor ends supervision on 0, so a failure must not read as one.
        socket_file.remove_now();
        let code = if fatal.is_some() {
            i32::from(supervise::EXIT_RUNTIME)
        } else {
            0
        };
        unsafe { libc::_exit(code) };
    }
    drop(socket_file);
    fatal.map_or(Ok(()), |m| Err(ServeError::Runtime(m)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parked(id: &str) -> Parked {
        Parked {
            id: id.into(),
            resume_paused: false,
            settle_at: None,
            armed: true,
            connector: Some("DP-2".into()),
            group: None,
        }
    }

    /// Two screens with a playlist each, both gone: the first one back doesn't take what the other
    /// showed last.
    #[test]
    fn a_parked_wallpaper_is_for_the_group_it_showed_on() {
        let kept = json!({"group": "s1"}).as_object().unwrap().clone();
        let kept = BTreeMap::from([("DP-2".to_string(), kept)]);
        let none = Graph::new(); // DP-2 is missing
        let last = |group: Option<&str>| Parked {
            connector: None,
            group: group.map(str::to_string),
            ..parked("src3")
        };
        assert!(!last(Some("s1")).is_for("all", &none, &kept), "All's screen has its own");
        assert!(last(Some("s1")).is_for("s1", &none, &kept));
        assert!(last(None).is_for("all", &none, &kept), "a request for every output");
        assert!(parked("src3").is_for("s1", &none, &kept) && !parked("src3").is_for("all", &none, &kept));
    }

    #[test]
    fn a_request_with_no_output_names_its_group() {
        let kept = json!({"group": "s1"}).as_object().unwrap().clone();
        let kept = BTreeMap::from([("DP-2".to_string(), kept)]);
        let of = |a: &str| group_of_alias(a, &Graph::new(), &kept);
        assert_eq!(of("outs:s1").as_deref(), Some("s1"));
        assert_eq!(of("out:DP-2").as_deref(), Some("s1"));
        assert_eq!(of("out:DP-1").as_deref(), Some("all"));
        assert_eq!(of("out:*"), None);
    }

    /// The last output goes while another one's wallpaper waits for its connector: that one makes room.
    #[test]
    fn a_second_park_names_the_first() {
        assert_eq!(displaced(Some(&parked("src3")), "src7").as_deref(), Some("src3"));
        assert_eq!(displaced(Some(&parked("src7")), "src7"), None, "itself");
        assert_eq!(displaced(None, "src7"), None);
    }
}
