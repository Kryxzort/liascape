//! The prewarm (`docs/player/modules/scene-worker.md` § The prewarm): a scene's first-ever load
//! pays for its shader work (the core's WE text passes, glslang + SPIRV-Cross, the driver's
//! compile and link: 200–370 ms of a large scene's apply → first frame), and only the first.
//! So the player builds the scenes it expects to play ahead of time, hidden, one at a time
//! (`liascape-scene-worker --prewarm`, which exits after the build's first frame): their later
//! first apply is a warm one.
//!
//! **What.** The scene items of the running rotations (`Programs::scene_jobs`) and whatever the
//! `scene.prewarm` verb asks for, each once per run ([`Prewarm::request`]); a scene whose warm mark
//! is there (`scene::warm`: a load or a prewarm of it already filled the caches) ends before
//! any GL work, so asking again after a restart costs a process start.
//!
//! **When.** Only while nothing competes, as the spare's refill ([`Want::quiet`]: no scene
//! loading, no video before its first frame, no async open, no transition in flight) for
//! [`Timing::settle`], scenes can play here, neither the low-VRAM hold nor its switch is on and
//! the player isn't paused (by the user or a hold: a fullscreen game covering the wallpaper) and
//! the machine isn't on its battery ([`Battery`]).
//! One that runs when that stops holding is killed at once and asked again first
//! (`worker.prewarm_stopped`): an apply never shares the machine with a hidden build. Past
//! [`Timing::limit`] it is killed and counted failed. A failure is never a crash of anything:
//! nothing is restarted or marked.
//!
//! **Memory.** A build holds its scene's textures until the process exits, right after its first
//! frame. So one starts only when the low-VRAM guard's newest reading leaves room for it: free
//! VRAM less the guard's reserve ≥ the scene's need (its most measured VRAM, else the guard's
//! guess for a scene) + [`VRAM_MARGIN_MIB`] ([`VramGate`], `Runtime::prewarm_vram`). The guard
//! samples while a prewarm waits. It fails closed: with no reading (no probe on this machine, a
//! reading that failed or went stale, the stepped clock) none starts. A job that doesn't fit goes
//! to the back of the queue.

use std::collections::{HashSet, VecDeque};
use std::io::Read;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use super::spare::Launch;
use crate::log::{self, Level};

/// The most jobs one run asks for (a program's item cap): past it a new one is refused, so the
/// pool stays bounded (`probe loop` → `bounds`).
pub const KNOWN_MAX: usize = crate::graph::props::PROGRAM_ITEMS_MAX;

/// What a prewarm leaves free beyond its scene's need: the margin a playing scene keeps.
pub const VRAM_MARGIN_MIB: f64 = 512.0;

/// How often a waiting prewarm asks the host for a sync of its own ([`Prewarm::wants_sync`]).
pub const LOOK_EVERY: Duration = Duration::from_millis(250);

/// What the low-VRAM guard says about memory for the next prewarm (`Runtime::prewarm_vram`).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum VramGate {
    /// No reading to judge by (no probe on this machine, a failed reading, the stepped clock,
    /// where the guard is inert): none starts. Guard: `tests/api.rs`
    /// `prewarm_needs_a_vram_reading`.
    #[default]
    NoReading,
    /// The guard samples but has no fresh reading for the next job yet.
    Waiting,
    /// The low-VRAM hold or its switch is on (`low VRAM hold` / `low VRAM switch`): none starts,
    /// a running one is stopped.
    Held(&'static str),
    /// Free VRAM less the guard's reserve, and the next job's need (MiB) and where it comes from
    /// (`measured`, `estimate` from its package, `guess`).
    Room {
        room_mib: f64,
        need_mib: f64,
        need_by: &'static str,
    },
}

impl VramGate {
    /// The next job may start.
    pub fn fits(&self) -> bool {
        match *self {
            VramGate::Room {
                room_mib, need_mib, ..
            } => room_mib >= need_mib + VRAM_MARGIN_MIB,
            VramGate::NoReading | VramGate::Waiting | VramGate::Held(_) => false,
        }
    }

    fn to_json(self) -> Value {
        match self {
            VramGate::NoReading => json!("no reading"),
            VramGate::Waiting => json!("waiting"),
            VramGate::Held(why) => json!(why),
            VramGate::Room {
                room_mib,
                need_mib,
                need_by,
            } => json!({
                "room_mib": room_mib, "need_mib": need_mib, "need_by": need_by,
                "margin_mib": VRAM_MARGIN_MIB}),
        }
    }
}

/// `LIASCAPE_PLAYER_PREWARM_TIMING=<settle_ms>,<limit_ms>` (tests).
pub const TIMING_ENV: &str = "LIASCAPE_PLAYER_PREWARM_TIMING";

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timing {
    /// How long nothing must compete before a prewarm starts.
    pub settle: Duration,
    /// The longest a prewarm may take (a cold build of the largest scenes takes ~1–3 s).
    pub limit: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Timing {
            settle: Duration::from_secs(2),
            limit: Duration::from_secs(120),
        }
    }
}

impl Timing {
    pub fn from_env(v: Option<&str>) -> Timing {
        let mut t = Timing::default();
        let Some(v) = v else { return t };
        let at = |i: usize| {
            v.split(',')
                .nth(i)
                .and_then(|x| x.trim().parse::<u64>().ok())
                .map(Duration::from_millis)
        };
        t.settle = at(0).unwrap_or(t.settle);
        t.limit = at(1).unwrap_or(t.limit);
        t
    }
}

/// One scene to build: `path` names it (events, the probe), `dir` is the folder the worker
/// loads (a preset's base scene, as `SceneOpts::load_path`), `props` its user properties (the
/// `scene_props` an apply sends: combos can follow them).
#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub path: String,
    pub dir: String,
    pub props: Map<String, Value>,
}

impl Job {
    fn id(&self) -> String {
        format!(
            "{}\0{}\0{}",
            self.path,
            self.dir,
            Value::Object(self.props.clone())
        )
    }
}

/// What became of a [`Prewarm::request`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asked {
    Queued,
    /// Asked for already this run.
    Already,
    /// [`KNOWN_MAX`] jobs were asked for this run: no more.
    Full,
}

/// What the pool is told each sync.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Want {
    /// How a scene worker is launched now; `None` = scenes can't play here.
    pub launch: Option<Launch>,
    /// WE's assets dir the scene workers get.
    pub assets: Option<String>,
    /// Nothing competes (the spare's `Want::quiet`).
    pub quiet: bool,
    /// Memory for the next job (the low-VRAM guard's reading, its hold and switch).
    pub vram: VramGate,
    /// The job [`VramGate::Room`] judged (the queue's front then): a verdict on another job
    /// never admits this one.
    pub vram_for: Option<String>,
    /// The player is paused (the user's pause, or a hold: a fullscreen game covering the
    /// wallpaper must not meet a hidden scene build).
    pub paused: bool,
    /// The machine runs on its battery ([`Battery`]).
    pub battery: bool,
}

/// Where the power supplies are read (`/sys/class/power_supply`); tests point it elsewhere.
pub const POWER_SUPPLY_DIR_ENV: &str = "LIASCAPE_PLAYER_POWER_SUPPLY_DIR";

/// The machine runs on a battery under `dir`: one of its own batteries discharges (`type`
/// `Battery`, `status` `Discharging`) and no mains supply is `online`. A battery whose `scope` is
/// `Device` belongs to a peripheral (a wireless mouse or headset through HID++), not the machine:
/// the kernel's power_supply ABI and upower tell system batteries apart that way, and counting
/// one would hold prewarms forever on a desktop. No folder or nothing readable is mains.
pub fn discharging(dir: &std::path::Path) -> bool {
    let read = |p: &std::path::Path, f: &str| std::fs::read_to_string(p.join(f)).unwrap_or_default();
    let supplies: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    let mains_online = supplies
        .iter()
        .any(|p| read(p, "type").trim() == "Mains" && read(p, "online").trim() == "1");
    !mains_online
        && supplies.iter().any(|p| {
            read(p, "type").trim() == "Battery"
                && read(p, "scope").trim() != "Device"
                && read(p, "status").trim() == "Discharging"
        })
}

/// Whether the machine runs on its battery: [`discharging`] under [`POWER_SUPPLY_DIR_ENV`]
/// (else `/sys/class/power_supply`), read every [`Battery::EVERY`] by a thread of its own that
/// publishes the answer in an atomic. A power-supply read can block in the kernel (the ACPI
/// battery driver waits on firmware and a mutex) and the pool looks each runtime-loop sync, so
/// [`Battery::on`] only loads what was published; it never touches sysfs. Until the first
/// reading it answers "on battery": prewarming is speculative work, so an unknown power state
/// holds it (a moment, or for as long as a stuck read lasts) rather than spend a battery's
/// charge on work the user never asked for. The thread stops when the `Battery` is dropped (it
/// is not joined: a read stuck in the kernel must not hold the owner up).
/// Guards: units `battery_on_never_waits_for_a_blocked_read`,
/// `battery_follows_the_supply_and_stops_with_its_owner`, `on_battery_none_starts_until_mains`,
/// `discharging_reads_the_power_supplies`, `a_peripherals_battery_is_not_the_machines`.
pub struct Battery {
    published: Arc<AtomicU8>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::Thread>,
}

impl Battery {
    const EVERY: Duration = Duration::from_secs(5);
    const UNREAD: u8 = 0;
    const MAINS: u8 = 1;
    const BATTERY: u8 = 2;

    pub fn from_env() -> Battery {
        let dir: std::path::PathBuf = std::env::var_os(POWER_SUPPLY_DIR_ENV)
            .map(Into::into)
            .unwrap_or_else(|| "/sys/class/power_supply".into());
        Battery::with_reader(Self::EVERY, move || discharging(&dir))
    }

    /// `reader` runs on a thread of its own, now and then every `every`.
    fn with_reader(every: Duration, reader: impl Fn() -> bool + Send + 'static) -> Battery {
        let published = Arc::new(AtomicU8::new(Self::UNREAD));
        let stop = Arc::new(AtomicBool::new(false));
        let (out, quit) = (published.clone(), stop.clone());
        // No thread (spawn failed): the reading stays unread, which holds prewarms.
        let thread = std::thread::Builder::new()
            .name("lia-battery".into())
            .spawn(move || {
                while !quit.load(Ordering::Acquire) {
                    let on = reader();
                    out.store(if on { Self::BATTERY } else { Self::MAINS }, Ordering::Release);
                    std::thread::park_timeout(every);
                }
            })
            .ok()
            .map(|h| h.thread().clone());
        Battery { published, stop, thread }
    }

    /// The last reading (on battery before the first), never a read of its own.
    pub fn on(&self) -> bool {
        self.published.load(Ordering::Acquire) != Self::MAINS
    }
}

impl Drop for Battery {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = &self.thread {
            t.unpark();
        }
    }
}

struct Running {
    child: Child,
    job: Job,
    started: Instant,
}

#[derive(Debug, Default, Clone, Copy)]
struct Stats {
    started: u64,
    built: u64,
    warm: u64,
    failed: u64,
    stopped: u64,
}

pub struct Prewarm {
    timing: Timing,
    queue: VecDeque<Job>,
    /// Every job asked for this run (queued, running or done): asked once.
    known: HashSet<String>,
    running: Option<Running>,
    quiet_since: Option<Instant>,
    /// The last [`maintain`](Self::maintain) ([`wants_sync`](Self::wants_sync)).
    looked: Option<Instant>,
    /// A prewarm killed but maybe not gone yet (a driver wait can outlast a SIGKILL): the next
    /// one waits for it, so two builds never hold the card at once. Foreground work never waits.
    stopping: Option<u32>,
    why: &'static str,
    /// The memory verdict the last [`maintain`](Self::maintain) had (the probe's `vram`).
    vram: VramGate,
    stats: Stats,
}

impl Default for Prewarm {
    fn default() -> Self {
        Prewarm::new(Timing::from_env(std::env::var(TIMING_ENV).ok().as_deref()))
    }
}

impl Prewarm {
    pub fn new(timing: Timing) -> Prewarm {
        Prewarm {
            timing,
            queue: VecDeque::new(),
            known: HashSet::new(),
            running: None,
            quiet_since: None,
            looked: None,
            stopping: None,
            why: "nothing to warm",
            vram: VramGate::NoReading,
            stats: Stats::default(),
        }
    }

    /// Queue `job` unless it was asked for already this run; `true` = queued.
    /// The path of the job that starts next: its need is what [`VramGate::Room`] judges.
    pub fn front(&self) -> Option<&str> {
        self.queue.front().map(|j| j.path.as_str())
    }

    /// What a VRAM verdict on the job that starts next is for ([`Want::vram_for`]): its path and
    /// folder apart by a NUL, the one byte no path holds (a newline can be a path's own).
    pub fn front_key(&self) -> Option<String> {
        self.queue.front().map(|j| format!("{}\0{}", j.path, j.dir))
    }

    /// The job that starts next as (path, the folder its worker loads: what its estimate reads).
    pub fn front_job(&self) -> Option<(&str, &str)> {
        self.queue.front().map(|j| (j.path.as_str(), j.dir.as_str()))
    }

    /// A prewarm waits or runs: the low-VRAM guard samples for it.
    pub fn pending(&self) -> bool {
        self.running.is_some() || !self.queue.is_empty()
    }

    /// The host's `sync` should run for the pool even if nothing else changed: a prewarm runs
    /// (its end is collected there), or one waits and the last look is [`LOOK_EVERY`] old (a
    /// queue that waits long — no memory, no reading — costs a look 4 times a second, not a sync
    /// every tick).
    pub fn wants_sync(&self, now: Instant) -> bool {
        self.running.is_some()
            || (!self.queue.is_empty()
                && self
                    .looked
                    .is_none_or(|t| now.saturating_duration_since(t) >= LOOK_EVERY))
    }

    pub fn request(&mut self, job: Job) -> Asked {
        let id = job.id();
        if self.known.contains(&id) {
            return Asked::Already;
        }
        if self.known.len() >= KNOWN_MAX {
            return Asked::Full;
        }
        self.known.insert(id);
        self.queue.push_back(job);
        Asked::Queued
    }

    /// Run the pool as the module docs say. Never blocks: a spawn is a `posix_spawn` on this
    /// (the loop) thread, so the worker's death signal follows the player; a kill goes to the
    /// reaper thread.
    pub fn maintain(&mut self, want: &Want, now: Instant) {
        self.vram = want.vram;
        self.looked = Some(now);
        let held = matches!(want.vram, VramGate::Held(_));
        let may = want.launch.is_some() && !held && !want.paused && !want.battery && want.quiet;
        if !want.quiet || held || want.paused || want.battery {
            self.quiet_since = None;
        } else if self.quiet_since.is_none() {
            self.quiet_since = Some(now);
        }
        if let Some(mut r) = self.running.take() {
            match r.child.try_wait() {
                Ok(Some(status)) => self.ended(r, status, now),
                Ok(None) if !may => {
                    self.kill(
                        &r,
                        "worker.prewarm_stopped",
                        "something needs the machine",
                        now,
                    );
                    self.stats.stopped += 1;
                    self.queue.push_front(r.job);
                }
                Ok(None) if now.saturating_duration_since(r.started) > self.timing.limit => {
                    self.kill(&r, "worker.prewarm_failed", "over the time limit", now);
                    self.stats.failed += 1;
                }
                Ok(None) => {
                    self.running = Some(r);
                    return;
                }
                Err(e) => {
                    self.stats.failed += 1;
                    log::event(
                        "worker",
                        Level::Warn,
                        "worker.prewarm_failed",
                        None,
                        json!({"path": r.job.path, "error": format!("wait: {e}")}),
                    );
                }
            }
        }
        self.why = if want.launch.is_none() {
            "scenes can't play"
        } else if let VramGate::Held(why) = want.vram {
            why
        } else if want.paused {
            "the player is paused"
        } else if want.battery {
            "on battery"
        } else if !want.quiet {
            "waiting for loads and transitions"
        } else if self.stopping.take_if(|pid| gone(*pid)).is_none() && self.stopping.is_some() {
            "waiting for the stopped prewarm to go"
        } else if self.queue.is_empty() {
            "nothing to warm"
        } else if self
            .quiet_since
            .is_some_and(|t| now.saturating_duration_since(t) < self.timing.settle)
        {
            "settling"
        } else if want.vram == VramGate::NoReading {
            "no VRAM reading"
        } else if want.vram == VramGate::Waiting
            // a verdict on another job (the queue moved since it was judged): wait for this one's
            || (matches!(want.vram, VramGate::Room { .. })
                && want.vram_for != self.front_key())
        {
            "waiting for a VRAM reading"
        } else if !want.vram.fits() {
            // the guard judged the front job: a lighter one behind it may fit at the next sync
            if let Some(j) = self.queue.pop_front() {
                self.queue.push_back(j);
            }
            "not enough video memory"
        } else {
            ""
        };
        if self.why.is_empty() {
            let job = self.queue.pop_front().unwrap();
            self.spawn(want, job, now);
        }
    }

    fn spawn(&mut self, want: &Want, job: Job, now: Instant) {
        let launch = want.launch.as_ref().unwrap();
        let mut cmd = Command::new(&launch.bin);
        cmd.arg("--prewarm")
            .arg(&job.dir)
            .arg("--parent-pid")
            .arg(std::process::id().to_string());
        if let Some(a) = &want.assets {
            cmd.arg("--assets").arg(a);
        }
        if let Some(s) = crate::scene::assets::steam_root_of_item(std::path::Path::new(&job.dir)) {
            cmd.arg("--steam").arg(s);
        }
        if !job.props.is_empty() {
            cmd.arg("--props")
                .arg(Value::Object(job.props.clone()).to_string());
        }
        cmd.envs(launch.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        match cmd.spawn() {
            Ok(child) => {
                self.stats.started += 1;
                log::event(
                    "worker",
                    Level::Info,
                    "worker.prewarm_started",
                    None,
                    json!({"path": job.path, "pid": child.id()}),
                );
                self.running = Some(Running {
                    child,
                    job,
                    started: now,
                });
            }
            Err(e) => {
                self.stats.failed += 1;
                log::event(
                    "worker",
                    Level::Warn,
                    "worker.prewarm_failed",
                    None,
                    json!({"path": job.path, "error": format!("spawn: {e}")}),
                );
            }
        }
    }

    fn ended(&mut self, mut r: Running, status: std::process::ExitStatus, now: Instant) {
        // The line is in the pipe before the process ended; read what is there without waiting
        // for EOF, which a helper holding the pipe's other end would put off (never block the
        // loop).
        let mut bytes = Vec::new();
        let mut unread = None;
        if let Some(mut o) = r.child.stdout.take() {
            use std::os::fd::AsRawFd;
            let fd = o.as_raw_fd();
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
            // a pipe that can't be made nonblocking is never read (a read could wait for EOF)
            let set = || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) };
            if flags < 0 || set() < 0 {
                let e = std::io::Error::last_os_error();
                unread = Some(format!("can't read its result: {e}"));
            } else {
                let mut buf = [0u8; 4096];
                while bytes.len() < 1 << 16 {
                    match o.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => bytes.extend_from_slice(&buf[..n]),
                    }
                }
            }
        }
        let out = String::from_utf8_lossy(&bytes);
        let line: Value = out
            .lines()
            .rev()
            .find_map(|l| serde_json::from_str(l).ok())
            .unwrap_or(Value::Null);
        let ms = now.saturating_duration_since(r.started).as_secs_f64() * 1e3;
        if unread.is_none() && status.success() && line["ok"] == json!(true) {
            let warm = line["warm"] == json!(true);
            if warm {
                self.stats.warm += 1;
            } else {
                self.stats.built += 1;
            }
            log::event(
                "worker",
                Level::Info,
                "worker.prewarm_done",
                None,
                json!({"path": r.job.path, "warm": warm, "ms": ms,
                              "build_ms": line.get("build_ms")}),
            );
        } else {
            self.stats.failed += 1;
            let error = unread.unwrap_or_else(|| {
                line["error"]
                    .as_str()
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("{status}"))
            });
            log::event(
                "worker",
                Level::Warn,
                "worker.prewarm_failed",
                None,
                json!({"path": r.job.path, "error": error}),
            );
        }
    }

    /// SIGKILL `r` (reaped by the reaper thread) and say so: a stop (`worker.prewarm_stopped`,
    /// `why`) or a failure (`worker.prewarm_failed`, `error`, as every failure says it). The next
    /// prewarm waits until it is gone ([`Prewarm::stopping`]).
    fn kill(&mut self, r: &Running, kind: &str, reason: &str, now: Instant) {
        let pid = r.child.id() as libc::pid_t;
        unsafe { libc::kill(pid, libc::SIGKILL) };
        // ours: its SIGKILL is never read as a crash (Guard: `a_stopped_prewarm_is_no_crash`)
        super::reap::hand_off_killed(pid, now);
        self.stopping = Some(pid as u32);
        let field = if kind == "worker.prewarm_failed" { "error" } else { "why" };
        log::event(
            "worker",
            Level::Info,
            kind,
            None,
            json!({"path": r.job.path, "pid": pid, field: reason}),
        );
    }

    /// Something is about to start in the foreground (a source opens, a scene's worker spawns):
    /// stop a running prewarm first and ask for it again, so the two never share the machine.
    pub fn yield_now(&mut self, why: &str, now: Instant) {
        if let Some(mut r) = self.running.take() {
            if let Ok(Some(status)) = r.child.try_wait() {
                // it finished meanwhile: its result counts
                self.ended(r, status, now);
            } else {
                self.kill(&r, "worker.prewarm_stopped", why, now);
                self.stats.stopped += 1;
                self.queue.push_front(r.job);
            }
        }
        self.quiet_since = None;
    }

    /// Nothing waits or runs (the host skips [`maintain`](Self::maintain) then): forget when
    /// things went quiet, so a job asked for later settles from its own first look.
    pub fn rest(&mut self) {
        self.quiet_since = None;
        self.why = "nothing to warm";
    }

    /// `(asked for this run, waiting)` — the `loop` probe's bounds.
    pub fn lens(&self) -> (usize, usize) {
        (self.known.len(), self.queue.len())
    }

    /// The running prewarm's pid.
    pub fn pid(&self) -> Option<u32> {
        self.running.as_ref().map(|r| r.child.id())
    }

    /// The `workers` probe's `prewarm`: `state` `running` (`path`, `pid`) or `idle` (`why`), what
    /// waits, and the counters.
    pub fn info(&self, now: Instant) -> Value {
        let r = self.running.as_ref();
        json!({
            "state": if r.is_some() { "running" } else { "idle" },
            "path": r.map(|r| r.job.path.clone()),
            "pid": self.pid(),
            "age_ms": r.map(|r| now.saturating_duration_since(r.started).as_secs_f64() * 1e3),
            "why": if r.is_some() { "" } else { self.why },
            "vram": self.vram.to_json(),
            "queued": self.queue.iter().map(|j| j.path.clone()).collect::<Vec<_>>(),
            "started": self.stats.started,
            "built": self.stats.built,
            "warm": self.stats.warm,
            "failed": self.stats.failed,
            "stopped": self.stats.stopped,
        })
    }
}

/// A process is gone: no longer in `/proc`, or a zombie (its memory is freed at exit, the
/// reaper only collects its status). Guard: `the_next_prewarm_waits_for_a_stopped_one_to_go`.
fn gone(pid: u32) -> bool {
    match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
        Err(_) => true,
        Ok(stat) => stat
            .rsplit_once(") ")
            .and_then(|(_, rest)| rest.split_whitespace().next())
            .is_none_or(|state| state == "Z" || state == "X"),
    }
}

impl Drop for Prewarm {
    fn drop(&mut self) {
        if let Some(r) = self.running.take() {
            self.kill(&r, "worker.prewarm_stopped", "player stop", Instant::now());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn job(path: &str) -> Job {
        Job {
            path: path.into(),
            dir: path.into(),
            props: Map::new(),
        }
    }

    /// A verdict judged for one job never admits another: the queue moved since (a job ended, a
    /// short one went to the back), so the front waits for its own. A missing worker binary makes
    /// every start a counted failure, so `failed` counts the starts tried.
    /// A pool that took [`KNOWN_MAX`] jobs says it is full, apart from a repeat of one it has.
    #[test]
    fn a_full_pool_says_so_apart_from_a_repeat() {
        let mut p = Prewarm::new(Timing::default());
        for i in 0..KNOWN_MAX {
            assert_eq!(p.request(job(&format!("/{i}"))), Asked::Queued);
        }
        assert_eq!(p.request(job("/0")), Asked::Already);
        assert_eq!(p.request(job("/new")), Asked::Full, "a new scene refused as a repeat");
    }

    /// A prewarm the pool kills is reaped as killed, never as a crash (`worker.exit_crash`).
    #[test]
    fn a_stopped_prewarm_is_no_crash() {
        let mut p = Prewarm::new(Timing::default());
        let child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id() as libc::pid_t;
        p.running = Some(Running {
            child,
            job: job("/a"),
            started: Instant::now(),
        });
        p.yield_now("a test", Instant::now());
        let t = Instant::now();
        let end = loop {
            if let Some(e) = super::super::reap::ended(pid) {
                break e;
            }
            assert!(t.elapsed() < Duration::from_secs(5), "never reaped");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert!(!end.crashed(), "a stopped prewarm reaped as a crash: {end:?}");
    }

    #[test]
    fn a_vram_verdict_admits_only_the_job_it_judged() {
        let mut p = Prewarm::new(Timing {
            settle: Duration::ZERO,
            limit: Duration::from_secs(60),
        });
        p.request(job("/a"));
        p.request(job("/b"));
        let mut want = Want {
            launch: Some(Launch {
                bin: "/nonexistent/liascape-scene-worker".into(),
                args: Vec::new(),
                env: Vec::new(),
            }),
            assets: None,
            quiet: true,
            vram: VramGate::Room {
                room_mib: 2000.0,
                need_mib: 128.0,
                need_by: "guess",
            },
            vram_for: Some("/b\0/b".into()),
            paused: false,
            battery: false,
        };
        let now = Instant::now();
        p.maintain(&want, now);
        assert_eq!((p.stats.started, p.stats.failed), (0, 0), "/b's verdict started /a");
        assert_eq!(p.info(now)["why"], json!("waiting for a VRAM reading"));
        want.vram_for = Some("/a\0/a".into());
        p.maintain(&want, now);
        assert_eq!(p.stats.failed, 1, "its own verdict starts it");
        assert_eq!(p.front(), Some("/b"));
    }

    /// On battery no prewarm starts and a running one stops, put back first; back on mains the
    /// queue goes on.
    #[test]
    fn on_battery_none_starts_until_mains() {
        let mut p = Prewarm::new(Timing {
            settle: Duration::ZERO,
            limit: Duration::from_secs(60),
        });
        p.request(job("/a"));
        let mut want = Want {
            launch: Some(Launch {
                bin: "/nonexistent/liascape-scene-worker".into(),
                args: Vec::new(),
                env: Vec::new(),
            }),
            assets: None,
            quiet: true,
            vram: VramGate::Room {
                room_mib: 2000.0,
                need_mib: 128.0,
                need_by: "guess",
            },
            vram_for: Some("/a\0/a".into()),
            paused: false,
            battery: true,
        };
        let now = Instant::now();
        p.maintain(&want, now);
        assert_eq!(p.stats.failed, 0, "started on battery");
        assert_eq!(p.info(now)["why"], json!("on battery"));
        let child = Command::new("sleep").arg("30").spawn().unwrap();
        let pid = child.id();
        p.running = Some(Running {
            child,
            job: job("/b"),
            started: now,
        });
        p.maintain(&want, now);
        assert!(p.running.is_none(), "a running prewarm kept on battery");
        assert_eq!((p.stats.stopped, p.front()), (1, Some("/b")));
        let t = Instant::now();
        while !gone(pid) {
            assert!(t.elapsed() < Duration::from_secs(5), "the stopped prewarm never went");
            std::thread::sleep(Duration::from_millis(5));
        }
        want.battery = false;
        want.vram_for = Some("/b\0/b".into());
        p.maintain(&want, now);
        assert_eq!(p.stats.failed, 1, "on mains the queue goes on");
    }

    /// A power-supply read can block in the kernel (the ACPI battery driver waits on firmware
    /// and a mutex): `Battery::on` runs on the runtime loop, so it never reads, it returns what
    /// a background thread last published. Until the first reading it holds (on battery), the
    /// cautious side of a speculative job; the reading lands later.
    #[test]
    fn battery_on_never_waits_for_a_blocked_read() {
        let b = Battery::with_reader(Duration::from_millis(50), || {
            std::thread::sleep(Duration::from_secs(2));
            false
        });
        let t = Instant::now();
        assert!(b.on(), "no reading yet: hold");
        assert!(t.elapsed() < Duration::from_millis(200), "on() waited for the read: {:?}", t.elapsed());
        let deadline = Instant::now() + Duration::from_secs(10);
        while b.on() {
            assert!(Instant::now() < deadline, "the reading never arrived");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The reading is taken again every period, so a machine plugged in or unplugged is noticed.
    #[test]
    fn battery_follows_the_supply_and_stops_with_its_owner() {
        use std::sync::atomic::AtomicUsize;
        let on_battery = Arc::new(AtomicBool::new(true));
        let reads = Arc::new(AtomicUsize::new(0));
        let (flag, count) = (on_battery.clone(), reads.clone());
        let b = Battery::with_reader(Duration::from_millis(10), move || {
            count.fetch_add(1, Ordering::SeqCst);
            flag.load(Ordering::SeqCst)
        });
        let wait_for = |b: &Battery, want: bool| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while b.on() != want {
                assert!(Instant::now() < deadline, "never read {want}");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait_for(&b, true);
        on_battery.store(false, Ordering::SeqCst);
        wait_for(&b, false);
        drop(b);
        std::thread::sleep(Duration::from_millis(100));
        let after_drop = reads.load(Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(reads.load(Ordering::SeqCst), after_drop, "the reader thread outlived its Battery");
    }

    /// A power supply of type `Battery` whose status is `Discharging` is the battery; a charging
    /// one, mains alone or no folder at all are not.
    #[test]
    fn discharging_reads_the_power_supplies() {
        let root = std::env::temp_dir().join(format!("liascape-psu-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let supply = |name: &str, kind: &str, status: Option<&str>| {
            let d = root.join(name);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("type"), format!("{kind}\n")).unwrap();
            if let Some(s) = status {
                std::fs::write(d.join("status"), format!("{s}\n")).unwrap();
            }
        };
        assert!(!discharging(&root), "no folder");
        supply("AC", "Mains", None);
        assert!(!discharging(&root), "mains alone");
        supply("BAT0", "Battery", Some("Charging"));
        assert!(!discharging(&root), "a charging battery");
        supply("BAT0", "Battery", Some("Discharging"));
        assert!(discharging(&root), "a discharging battery");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// A desktop on mains with a wireless mouse or headset: its driver (HID++) shows the
    /// peripheral as a `Battery` with `scope` `Device`, discharging. Not the machine's battery, so
    /// no hold; nor is a system battery reading `Discharging` while mains is online.
    #[test]
    fn a_peripherals_battery_is_not_the_machines() {
        let root = std::env::temp_dir().join(format!("liascape-psu-dev-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let supply = |name: &str, files: &[(&str, &str)]| {
            let d = root.join(name);
            std::fs::create_dir_all(&d).unwrap();
            for (f, v) in files {
                std::fs::write(d.join(f), format!("{v}\n")).unwrap();
            }
        };
        supply("hidpp_battery_0", &[("type", "Battery"), ("status", "Discharging"), ("scope", "Device")]);
        assert!(!discharging(&root), "a peripheral's battery alone");
        supply("AC", &[("type", "Mains"), ("online", "1")]);
        assert!(!discharging(&root), "a peripheral's battery beside mains online");
        supply("BAT0", &[("type", "Battery"), ("status", "Discharging")]);
        assert!(!discharging(&root), "a system battery read as discharging while mains is online");
        supply("AC", &[("type", "Mains"), ("online", "0")]);
        assert!(discharging(&root), "the system battery once mains is off");
        std::fs::remove_dir_all(&root).unwrap();
    }

    /// Two jobs of one path that load other folders (a preset's base scene and the scene) need
    /// their own verdicts: their estimates read their folders.
    #[test]
    fn a_verdict_on_one_folder_never_admits_another_of_the_same_path() {
        let mut p = Prewarm::new(Timing {
            settle: Duration::ZERO,
            limit: Duration::from_secs(60),
        });
        let mut heavy = job("/p");
        heavy.dir = "/heavy".into();
        let mut light = job("/p");
        light.dir = "/light".into();
        // judged while the light one was the front, the heavy one is the front now
        let mut judged = Prewarm::new(Timing::default());
        judged.request(light.clone());
        let judged = judged.front_key();
        p.request(heavy);
        p.request(light);
        let want = Want {
            launch: Some(Launch {
                bin: "/nonexistent/liascape-scene-worker".into(),
                args: Vec::new(),
                env: Vec::new(),
            }),
            assets: None,
            quiet: true,
            vram: VramGate::Room {
                room_mib: 2000.0,
                need_mib: 128.0,
                need_by: "estimate",
            },
            vram_for: judged,
            paused: false,
            battery: false,
        };
        let now = Instant::now();
        p.maintain(&want, now);
        let (started, failed) = (p.stats.started, p.stats.failed);
        assert_eq!((started, failed), (0, 0), "the light one's verdict started the heavy one");
        assert_eq!(p.info(now)["why"], json!("waiting for a VRAM reading"));
    }

    /// A stopped prewarm still alive (a driver wait outlasting its SIGKILL; here a process that
    /// simply lives on) holds the slot: the next one waits until it is gone.
    #[test]
    fn the_next_prewarm_waits_for_a_stopped_one_to_go() {
        let mut p = Prewarm::new(Timing {
            settle: Duration::ZERO,
            limit: Duration::from_secs(60),
        });
        p.request(job("/a"));
        let want = Want {
            launch: Some(Launch {
                bin: "/nonexistent/liascape-scene-worker".into(),
                args: Vec::new(),
                env: Vec::new(),
            }),
            assets: None,
            quiet: true,
            vram: VramGate::Room {
                room_mib: 2000.0,
                need_mib: 128.0,
                need_by: "guess",
            },
            vram_for: Some("/a\0/a".into()),
            paused: false,
            battery: false,
        };
        let mut lingering = Command::new("sleep").arg("30").spawn().unwrap();
        p.stopping = Some(lingering.id());
        let now = Instant::now();
        p.maintain(&want, now);
        assert_eq!(p.stats.failed, 0, "started beside a stopped one still alive");
        assert_eq!(p.info(now)["why"], json!("waiting for the stopped prewarm to go"));
        lingering.kill().unwrap();
        lingering.wait().unwrap();
        p.maintain(&want, now);
        assert_eq!(p.stats.failed, 1, "once it is gone the next starts");
    }

    /// A newline is a path's own character: jobs of other (path, folder) pairs that would join
    /// to the same text keep their own verdicts and are both asked for.
    #[test]
    fn a_verdict_key_never_joins_two_pairs_into_one() {
        let mut a = job("/a");
        a.dir = "/b\n/c".into();
        let mut b = job("/a\n/b");
        b.dir = "/c".into();
        let mut p = Prewarm::new(Timing::default());
        p.request(a);
        let mut q = Prewarm::new(Timing::default());
        q.request(b.clone());
        assert_ne!(p.front_key(), q.front_key());
        assert!(matches!(p.request(b), Asked::Queued), "another job, asked for too");
    }
}
