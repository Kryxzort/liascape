//! A **private, hermetic** PipeWire + WirePlumber for tests that need real audio flow (shared
//! by every test target): their own
//! runtime/config/state dirs, no session D-Bus, WirePlumber's `policy` profile — no ALSA/Bluetooth/
//! V4L2 monitors, so no real device is ever touched; one null sink (`hermetic-sink`) as the
//! only output. The owner's PipeWire is never involved: `PIPEWIRE_RUNTIME_DIR` points every
//! client of a test (the bus, mpv's AO, a scene worker's stream) at the private socket.
//!
//! **The daemon runs its graph real-time, like a desktop session's** (`libpipewire-module-rt` via rtkit
//! on the system bus — hence `support.dbus = true`; the session bus stays unreachable; the same
//! config as `tests/onmachine/scenes.sh`). Its data thread drives the graph (the null sink's
//! timer), and this machine's `client.conf.d/99-lowlatency.conf` asks every client stream for
//! `node.latency = 64/48000`, so a cycle is 1.33 ms. Without RT that thread runs SCHED_OTHER at
//! the test's nice level and loses whole cycles whenever it wakes late — the driver skipping a
//! period (`pw-profiler`: position +128, `Dummy-Driver` and the bus playback xrun), each one
//! 64 frames of exact silence at the sink, mostly as a stream joins or leaves the graph: "lost
//! cycles" in the recording tests (`tests/api.rs::*_never_skips_bus_cycles`) that aren't the
//! player's (measured: `mpv_source_teardown_never_skips_bus_cycles` failed 5 of 26 runs quiet
//! and every run under CPU load without RT; 0 of 20 quiet, 0–1 loaded with it). rtkit can refuse
//! (a burst limit the suite's own streams reach, [`RT_WAIT`]): a refused daemon is started again,
//! and the recording tests fail rather than record on a graph that isn't real-time.
#![allow(dead_code)]

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct PrivatePw {
    dir: PathBuf,
    procs: Vec<Child>,
}

fn die_with_parent(c: &mut Command) {
    use std::os::unix::process::CommandExt;
    unsafe {
        c.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            Ok(())
        });
    }
}

/// The daemon to run: `LIASCAPE_TEST_PIPEWIRE` (scripts/test-player.sh sets it to the flake's `test-pipewire`, a
/// PipeWire with the upstream fix for an async link's stale quantum: flake.nix, docs/decisions.md), else `pipewire`
/// on PATH, which can sound the old quantum after a path change, a seek or a pause.
pub fn daemon_bin() -> String {
    std::env::var("LIASCAPE_TEST_PIPEWIRE")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "pipewire".into())
}

impl PrivatePw {
    /// The `pipewire` and `wireplumber` binaries are there (else the caller prints SKIP).
    pub fn available() -> bool {
        ["pipewire", "wireplumber"].iter().all(|b| {
            Command::new(b)
                .arg("--version")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success())
        })
    }

    pub fn new(dir: PathBuf) -> PrivatePw {
        for d in ["run", "state", "cfg/wireplumber/wireplumber.conf.d"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(dir.join("run"), std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::write(
            dir.join("pw.conf"),
            r#"context.properties = { core.daemon = true core.name = pipewire-0
  default.clock.rate = 48000 support.dbus = true log.level = 1 }
context.spa-libs = { audio.convert.* = audioconvert/libspa-audioconvert support.* = support/libspa-support }
context.modules = [
  { name = libpipewire-module-rt args = { nice.level = -11 rt.prio = 88 } flags = [ ifexists nofail ] }
  { name = libpipewire-module-protocol-native } { name = libpipewire-module-profiler }
  { name = libpipewire-module-access } { name = libpipewire-module-metadata }
  { name = libpipewire-module-spa-device-factory } { name = libpipewire-module-spa-node-factory }
  { name = libpipewire-module-client-node } { name = libpipewire-module-client-device }
  { name = libpipewire-module-adapter } { name = libpipewire-module-link-factory } ]
context.objects = [
  { factory = spa-node-factory args = { factory.name = support.node.driver node.name = Dummy-Driver
      node.group = pipewire.dummy priority.driver = 20000 } }
  { factory = adapter args = { factory.name = support.null-audio-sink node.name = hermetic-sink
      node.description = "hermetic sink" media.class = Audio/Sink audio.position = [ FL FR ]
      monitor.channel-volumes = true node.group = pipewire.dummy priority.driver = 21000 } } ]
"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("cfg/wireplumber/wireplumber.conf.d/99-hermetic.conf"),
            "wireplumber.profiles = { policy = { support.reserve-device = disabled \
             monitor.alsa.reserve-device = disabled support.portal-permissionstore = disabled \
             script.client.access-portal = disabled support.logind = disabled \
             monitor.bluez.seat-monitoring = disabled hooks.device.profile.state = disabled \
             hooks.device.routes.state = disabled } }\n",
        )
        .unwrap();
        PrivatePw {
            dir,
            procs: Vec::new(),
        }
    }

    pub fn run_dir(&self) -> PathBuf {
        self.dir.join("run")
    }

    /// A command against the private instance only (`pw-cat`, `pw-dump`, …).
    pub fn spawn(&self, bin: &str, args: &[&str]) -> Child {
        let mut c = self.command(bin);
        c.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        c.spawn().expect("spawn private pipewire")
    }

    /// `bin` with only the private instance's environment (dies with the test).
    pub fn command(&self, bin: &str) -> Command {
        let mut c = Command::new(bin);
        die_with_parent(&mut c);
        c.env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.dir)
            .env("XDG_RUNTIME_DIR", self.run_dir())
            .env("PIPEWIRE_RUNTIME_DIR", self.run_dir())
            .env("XDG_CONFIG_HOME", self.dir.join("cfg"))
            .env("XDG_STATE_HOME", self.dir.join("state"))
            .env("DBUS_SESSION_BUS_ADDRESS", "unix:path=/nonexistent");
        c
    }

    pub fn start(&mut self) {
        self.start_daemon();
        self.start_session_manager();
    }

    /// Only the `pipewire` daemon, no session manager: clients connect, but nothing links
    /// a stream to a sink (a boot where WirePlumber isn't up yet). Its graph thread is
    /// real-time when this returns, unless rtkit kept refusing for [`RT_WAIT`] (printed;
    /// tests that need it check [`PrivatePw::graph_policy`]): a refused daemon is started
    /// again, before any client connects (see [`rt_refused_retry`]).
    pub fn start_daemon(&mut self) {
        let conf = self.dir.join("pw.conf");
        let t = Instant::now();
        loop {
            let pw = self.spawn(&daemon_bin(), &["-c", conf.to_str().unwrap()]);
            let sock = self.run_dir().join("pipewire-0");
            let t_sock = Instant::now();
            while !sock.exists() {
                assert!(
                    t_sock.elapsed() < Duration::from_secs(5),
                    "timed out waiting for the private pipewire socket"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
            self.procs.push(pw);
            let policy = settled_policy(|| self.graph_policy());
            if !rt_refused_retry("the private pipewire's graph thread", policy, t) {
                return;
            }
            let mut pw = self.procs.pop().unwrap();
            let _ = pw.kill();
            let _ = pw.wait();
            let _ = std::fs::remove_file(&sock);
        }
    }

    /// WirePlumber on the running daemon ([`PrivatePw::start_daemon`] first).
    pub fn start_session_manager(&mut self) {
        let wp = self.spawn("wireplumber", &["-p", "policy"]);
        self.procs.push(wp);
        std::thread::sleep(Duration::from_millis(700));
    }

    /// The audio server "restarts": both daemons die at once.
    pub fn kill(&mut self) {
        for mut p in self.procs.drain(..) {
            let _ = p.kill();
            let _ = p.wait();
        }
    }

    /// The daemon's graph thread's (`data-loop.0`) scheduling policy: `other` | `fifo` | `rr`
    /// (the names the bus probe's `meter.callback_policy` uses), `None` while it can't be read.
    pub fn graph_policy(&self) -> Option<&'static str> {
        let pid = self.procs.first()?.id();
        for t in std::fs::read_dir(format!("/proc/{pid}/task")).ok()? {
            let p = t.ok()?.path();
            if std::fs::read_to_string(p.join("comm")).ok()?.trim() != "data-loop.0" {
                continue;
            }
            return stat_policy(&p);
        }
        None
    }

    /// `pw-dump` of the private instance (`[]` when it can't be read).
    pub fn dump(&self) -> serde_json::Value {
        let out = self.command("pw-dump").output().expect("pw-dump");
        serde_json::from_slice(&out.stdout).unwrap_or(serde_json::json!([]))
    }
}

/// How long a test keeps asking for a real-time graph thread. rtkit refuses every request of
/// a user past 25 in 20 s (`actions-per-burst-max` / `actions-burst-sec`), and the suite itself
/// makes that many: every graph client (each mpv AO, each scene worker's stream, `pw-record`)
/// asks once, so a test that switches 20 times leaves the next one's daemon and player refused.
pub const RT_WAIT: Duration = Duration::from_secs(45);

/// A graph thread's policy once it has one: `module-rt` sets it through rtkit (a D-Bus round
/// trip) just after the thread starts, so `other` is only final after a moment.
pub fn settled_policy(mut read: impl FnMut() -> Option<&'static str>) -> Option<&'static str> {
    let t = Instant::now();
    loop {
        let p = read();
        if matches!(p, Some("rr" | "fifo")) || t.elapsed() > Duration::from_secs(2) {
            return p;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Whether to start `what` again for a real-time thread: it runs `other` (rtkit refused it), rtkit
/// runs on this machine (without it nothing would ever change), and `since` is under [`RT_WAIT`]
/// ago. Waits a moment first (the burst window frees up by itself). Prints each refusal.
pub fn rt_refused_retry(what: &str, policy: Option<&'static str>, since: Instant) -> bool {
    if policy != Some("other") || !rtkit_running() {
        return false;
    }
    if since.elapsed() >= RT_WAIT {
        println!("{what} is still not real-time after {RT_WAIT:?} (rtkit refusing): going on without");
        return false;
    }
    println!(
        "{what} runs SCHED_OTHER (rtkit refused it, {:.1} s in): starting it again",
        since.elapsed().as_secs_f64()
    );
    std::thread::sleep(Duration::from_secs(2));
    true
}

/// A thread's scheduling policy from its `/proc/<pid>/task/<tid>` dir: `other` | `fifo` | `rr`.
fn stat_policy(task: &std::path::Path) -> Option<&'static str> {
    let stat = std::fs::read_to_string(task.join("stat")).ok()?;
    // field 41 (`policy`), counted from the first field after the `(comm)`, which is field 3
    let policy: i32 = stat.rsplit_once(')')?.1.split_whitespace().nth(38)?.parse().ok()?;
    Some(match policy & !libc::SCHED_RESET_ON_FORK {
        0 => "other",
        1 => "fifo",
        2 => "rr",
        _ => "unknown",
    })
}

/// Every PipeWire graph thread of `pid` (`data-loop.*`, one per PipeWire context: the bus's,
/// each mpv AO's) with its policy, read off `/proc` — not what the process says about itself.
pub fn data_loop_policies(pid: u32) -> Vec<(u32, &'static str)> {
    let Ok(dir) = std::fs::read_dir(format!("/proc/{pid}/task")) else {
        return Vec::new();
    };
    dir.flatten()
        .filter(|t| {
            std::fs::read_to_string(t.path().join("comm"))
                .is_ok_and(|c| c.trim().starts_with("data-loop"))
        })
        .filter_map(|t| {
            let tid = t.file_name().to_str()?.parse().ok()?;
            Some((tid, stat_policy(&t.path())?))
        })
        .collect()
}

/// This user's rtkit burst budget used up on purpose, the way a session login or the suite's
/// own streams do: `MakeThreadHighPriorityWithPID` (nice 0 on the flooding thread itself — a
/// no-op for the system) 30 times a second until [`RtkitFlood::stop`] or `max`. rtkit then
/// refuses every real-time request of the user (the desktop's too) until its 20 s window ends:
/// keep floods short and few.
pub struct RtkitFlood {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    refused: std::sync::Arc<std::sync::atomic::AtomicU64>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl RtkitFlood {
    /// `None` without rtkit or a system bus (nothing to flood).
    pub fn start(max: Duration) -> Option<RtkitFlood> {
        use std::sync::atomic::Ordering;
        if !rtkit_running() {
            return None;
        }
        let conn = zbus::blocking::Connection::system().ok()?;
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let refused = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let (st, rf) = (stop.clone(), refused.clone());
        let thread = std::thread::spawn(move || {
            let pid = u64::from(std::process::id());
            // SAFETY: plain syscall.
            let tid = unsafe { libc::gettid() } as u64;
            let t = Instant::now();
            while !st.load(Ordering::SeqCst) && t.elapsed() < max {
                let r = conn.call_method(
                    Some("org.freedesktop.RealtimeKit1"),
                    "/org/freedesktop/RealtimeKit1",
                    Some("org.freedesktop.RealtimeKit1"),
                    "MakeThreadHighPriorityWithPID",
                    &(pid, tid, 0i32),
                );
                if r.is_err() {
                    rf.fetch_add(1, Ordering::SeqCst);
                }
                std::thread::sleep(Duration::from_millis(33));
            }
        });
        Some(RtkitFlood {
            stop,
            refused,
            thread: Some(thread),
        })
    }

    /// Requests rtkit refused so far (the budget is used up from the first one).
    pub fn refused(&self) -> u64 {
        self.refused.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn stop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for RtkitFlood {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn rtkit_running() -> bool {
    std::fs::read_dir("/proc").into_iter().flatten().flatten().any(|e| {
        std::fs::read_to_string(e.path().join("comm")).is_ok_and(|c| c.trim() == "rtkit-daemon")
    })
}

impl Drop for PrivatePw {
    fn drop(&mut self) {
        self.kill();
    }
}

/// A recording of `hermetic-sink` (its monitor's left channel) whose every buffer carries the graph cycle it was
/// recorded in (`pw_buffer.time`, CLOCK_MONOTONIC ns): when each sample was at the sink, on the clock every process
/// of the machine reads. `pw-record`'s file only counts samples (a lost cycle moves everything after it), and the
/// player's bus meter sits hops before the sink. Before anything else plays it puts a click into the sink from a
/// stream of its own and finds it in the recording: PipeWire says that click leaves the sink at its cycle's time plus
/// the stream's delay (`pw_time`, what mpv's AO reads too), and the difference is how far the recording's times run
/// behind that ([`TimedSinkRecording::lag_ns`]), so a sample leaves the sink at its buffer's time less it.
pub struct TimedSinkRecording {
    quit: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    rec: Arc<Mutex<Timed>>,
}

/// What a [`TimedSinkRecording`] recorded.
#[derive(Default)]
pub struct Timed {
    /// Each buffer: its graph cycle (ns) and the index of its first sample in `left`.
    pub blocks: Vec<(i64, usize)>,
    pub left: Vec<f32>,
    /// When the calibration click leaves the sink, by PipeWire's account (ns): its cycle plus its stream's delay.
    pub click_ns: Option<i64>,
}

/// The calibration click's level: louder than any test clip (their chirps peak at 0.25).
const CLICK: f32 = 0.9;

impl TimedSinkRecording {
    /// Starts recording the private instance under `run_dir`; returns once the click was recorded.
    pub fn start(run_dir: &std::path::Path) -> TimedSinkRecording {
        let quit = Arc::new(AtomicBool::new(false));
        let rec = Arc::new(Mutex::new(Timed { left: Vec::with_capacity(48_000 * 30), ..Timed::default() }));
        let remote = run_dir.join("pipewire-0").display().to_string();
        let (q, r) = (quit.clone(), rec.clone());
        let thread = std::thread::spawn(move || record_timed(&remote, &q, &r));
        let me = TimedSinkRecording { quit, thread: Some(thread), rec };
        let t = Instant::now();
        while me.lag_ns().is_none() {
            assert!(t.elapsed() < Duration::from_secs(10), "the calibration click never reached the recording");
            std::thread::sleep(Duration::from_millis(20));
        }
        me
    }

    /// How far the recording's buffer times run behind when PipeWire says their samples leave the sink (ns).
    pub fn lag_ns(&self) -> Option<i64> {
        let r = self.rec.lock().unwrap();
        let at = r.left.iter().position(|v| v.abs() > CLICK * 0.7)?;
        Some(r.time_of(at)? - r.click_ns?)
    }

    /// Stops recording: what it recorded and its lag (ns).
    pub fn stop(mut self) -> (Timed, i64) {
        let lag = self.lag_ns().expect("calibrated at start");
        self.end();
        (std::mem::take(&mut *self.rec.lock().unwrap()), lag)
    }

    fn end(&mut self) {
        self.quit.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for TimedSinkRecording {
    fn drop(&mut self) {
        self.end();
    }
}

impl Timed {
    /// The buffer time of sample `i` (ns).
    pub fn time_of(&self, i: usize) -> Option<i64> {
        let k = self.blocks.partition_point(|(_, s)| *s <= i).checked_sub(1)?;
        let (t, s) = self.blocks[k];
        Some(t + (i - s) as i64 * 1_000_000_000 / 48_000)
    }

    /// The sample whose buffer time is `t` (ns), when the recording has one (not in a lost cycle).
    pub fn sample_at(&self, t: i64) -> Option<usize> {
        let k = self.blocks.partition_point(|(bt, _)| *bt <= t).checked_sub(1)?;
        let (bt, s) = self.blocks[k];
        let i = s + ((t - bt) * 48_000 / 1_000_000_000) as usize;
        let end = self.blocks.get(k + 1).map_or(self.left.len(), |b| b.1);
        (i < end).then_some(i)
    }
}

/// The interleaved F32 stereo samples of a dequeued buffer's first data plane.
///
/// # Safety
/// `b` is a buffer just dequeued from a mapped (`MAP_BUFFERS`) stream.
unsafe fn plane<'a>(b: *mut pipewire::sys::pw_buffer) -> Option<(&'a mut pipewire::spa::sys::spa_data, usize)> {
    unsafe {
        let sb = (*b).buffer;
        if sb.is_null() || (*sb).n_datas == 0 || (*sb).datas.is_null() {
            return None;
        }
        let d = &mut *(*sb).datas;
        (!d.data.is_null() && !d.chunk.is_null()).then(|| {
            let max = d.maxsize as usize / 8;
            (d, max)
        })
    }
}

fn record_timed(remote: &str, quit: &AtomicBool, rec: &Arc<Mutex<Timed>>) {
    use pipewire as pw;
    use pw::properties::properties;
    pw::init();
    let ml = pw::main_loop::MainLoopRc::new(None).unwrap();
    let ctx = pw::context::ContextRc::new(&ml, None).unwrap();
    let core = ctx
        .connect_rc(Some(properties! { "remote.name" => remote }))
        .expect("recorder: connect to the private PipeWire");
    // Both on PipeWire's real-time data thread: a main-loop callback at quantum 64 wakes late and loses cycles.
    let flags = pw::stream::StreamFlags::AUTOCONNECT
        | pw::stream::StreamFlags::MAP_BUFFERS
        | pw::stream::StreamFlags::RT_PROCESS;
    let cap = pw::stream::StreamRc::new(
        core.clone(),
        "test.sink-recorder",
        properties! {
            "media.type" => "Audio",
            "media.category" => "Capture",
            "node.name" => "test.sink-recorder",
            "target.object" => "hermetic-sink",
            "stream.capture.sink" => "true",
            "node.dont-reconnect" => "true",
        },
    )
    .unwrap();
    let r = rec.clone();
    let _cl = cap
        .add_local_listener_with_user_data(())
        .process(move |st, _| unsafe {
            let b = st.dequeue_raw_buffer();
            if b.is_null() {
                return;
            }
            if let Some((d, _)) = plane(b) {
                let c = &*d.chunk;
                let off = c.offset as usize;
                let size = (c.size as usize).min(d.maxsize as usize - off);
                let s = std::slice::from_raw_parts((d.data as *const u8).add(off) as *const f32, size / 4);
                let mut r = r.lock().unwrap();
                let at = r.left.len();
                r.blocks.push(((*b).time as i64, at));
                r.left.extend(s.chunks_exact(2).map(|f| f[0]));
            }
            st.queue_raw_buffer(b);
        })
        .register()
        .unwrap();
    liascape_player::audio::bus::connect_with(&cap, pw::spa::utils::Direction::Input, flags).unwrap();
    let click = pw::stream::StreamRc::new(
        core.clone(),
        "test.sink-click",
        properties! {
            "media.type" => "Audio",
            "media.category" => "Playback",
            "node.name" => "test.sink-click",
            "target.object" => "hermetic-sink",
            "node.dont-reconnect" => "true",
        },
    )
    .unwrap();
    let r = rec.clone();
    let mut first: Option<i64> = None;
    let _kl = click
        .add_local_listener_with_user_data(())
        .process(move |st, _| unsafe {
            let b = st.dequeue_raw_buffer();
            if b.is_null() {
                return;
            }
            if let Some((d, max)) = plane(b) {
                let req = (*b).requested as usize;
                let n = if req > 0 { req.min(max) } else { max.min(1024) };
                let out = std::slice::from_raw_parts_mut(d.data as *mut f32, n * 2);
                out.fill(0.0);
                if let Ok(time) = st.time() {
                    let raw = time.as_raw();
                    let f = *first.get_or_insert(raw.now);
                    let mut r = r.lock().unwrap();
                    // 300 ms in, with the recorder's buffers already coming: both links are surely up.
                    if r.click_ns.is_none() && raw.now - f > 300_000_000 && !r.blocks.is_empty() {
                        out[0] = CLICK;
                        out[1] = CLICK;
                        let (num, den) = (i64::from(raw.rate.num.max(1)), i64::from(raw.rate.denom.max(1)));
                        r.click_ns = Some(raw.now + raw.delay * 1_000_000_000 * num / den);
                        println!(
                            "calibration click: delay {} × {num}/{den} s, queued {}, buffered {}",
                            raw.delay, raw.queued, raw.buffered
                        );
                    }
                }
                let c = &mut *d.chunk;
                c.offset = 0;
                c.stride = 8;
                c.size = (n * 8) as u32;
            }
            st.queue_raw_buffer(b);
        })
        .register()
        .unwrap();
    liascape_player::audio::bus::connect_with(&click, pw::spa::utils::Direction::Output, flags).unwrap();
    while !quit.load(Ordering::SeqCst) {
        ml.loop_().iterate(pw::loop_::Timeout::Finite(Duration::from_millis(20)));
    }
    let _ = click.disconnect();
    let _ = cap.disconnect();
}
