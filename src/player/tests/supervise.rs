//! The supervisor + the state snapshot, end to end. Every test spawns the real
//! binary **supervised** (`liascape-player serve --headless --outputs 640x360@60,320x180@60
//! --clock real --ao null`, no `--no-supervise`) with a temp `XDG_RUNTIME_DIR` /
//! `XDG_STATE_HOME`, crashes or stops the compositor child (`hello.pid`), and checks what
//! the restarted child shows. The guard kills the supervisor on drop (the child then gets
//! its `PR_SET_PDEATHSIG` SIGTERM; it is SIGKILLed if it lingers), every spawned process
//! has `PR_SET_PDEATHSIG(SIGKILL)` towards the test and `RLIMIT_CORE` 1 (the deliberate
//! crashes reach no core dump handler). Skips (prints `SKIP: …`) only without an EGL device or a
//! `transitions/` catalogue — fails instead under `LIASCAPE_REQUIRE_GPU=1` (`common::skip_gpu`).
//! One server at a time.

mod common;

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use common::come_up::ComeUp;
use common::{ClipSpec, ensure_clip, headless_gl};
use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_liascape-player");
static SERIAL: Mutex<()> = Mutex::new(());
static N: AtomicU32 = AtomicU32::new(0);
/// The restarted player answers `hello` within this.
const RESTART_BUDGET: Duration = Duration::from_millis(1500);
/// How long a test waits for a snapshot it needs on disk (a precondition — `wait_snapshot`
/// returns the moment it matches). Written 250 ms after a change, but `fsync`ed twice (file +
/// dir): under IO load (other builds; 4 fsync writers) that took > 1 s — the old 300 ms / 1 s
/// waits failed 11 of 14 runs there.
const SNAPSHOT_WAIT: Duration = Duration::from_secs(20);
/// `liascape_player::supervise::TEST_CRASH_ENV` (black-box: spelled out).
const TEST_CRASH_ENV: &str = "LIASCAPE_PLAYER_TEST_CRASH";
/// `liascape_player::supervise::EXIT_GAVE_UP`.
const EXIT_GAVE_UP: i32 = 4;
/// `liascape_player::supervise::TEST_COMPOSITOR_WAIT_ENV` (black-box: spelled out).
const TEST_COMPOSITOR_WAIT_ENV: &str = "LIASCAPE_PLAYER_TEST_COMPOSITOR_WAIT_MS";

/// `LIASCAPE_REQUIRE_GPU=1` turns a skip into a failure (`common::skip_gpu`).
fn can_run() -> bool {
    headless_gl().is_some() && common::catalogue_dir().is_some()
}

fn new_root() -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "liascape-sup-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("run")).unwrap();
    std::fs::create_dir_all(root.join("state")).unwrap();
    root
}

fn state_dir(root: &Path) -> PathBuf {
    root.join("state/liascape/liascape-player")
}

/// `PR_SET_PDEATHSIG(SIGKILL)` (no stray supervisor outlives an aborted test run) and no
/// core dump handling of the deliberate crashes: `RLIMIT_CORE` = 1 (inherited by the
/// children) makes the kernel skip a piped `core_pattern` entirely ("RLIMIT_CORE is set to
/// 1, aborting core") — with 0, systemd-coredump still runs and the desktop's crash handler
/// (DrKonqi) pops a notification per crash (measured).
fn guard(c: &mut Command) {
    use std::os::unix::process::CommandExt;
    // Hermetic VRAM — the low-VRAM rule never sees this machine's real GPU (a test
    // that drives it sets `fake:<file>` after this).
    c.env("LIASCAPE_PLAYER_VRAM_PROBE", "none");
    unsafe {
        c.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            let one = libc::rlimit {
                rlim_cur: 1,
                rlim_max: 1,
            };
            libc::setrlimit(libc::RLIMIT_CORE, &one);
            Ok(())
        });
    }
}

fn alive(pid: u32) -> bool {
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

struct Sup {
    child: Option<Child>,
    root: PathBuf,
    sock: PathBuf,
    /// The compositor child's pid (from `hello`).
    pid: u32,
    _serial: Option<MutexGuard<'static, ()>>,
}

impl Sup {
    fn start(extra: &[&str]) -> Option<Sup> {
        let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        if !can_run() {
            return None;
        }
        Some(Sup::spawn_in(new_root(), extra, &[], Some(serial), true))
    }

    fn spawn_in(
        root: PathBuf,
        extra: &[&str],
        env: &[(&str, &str)],
        serial: Option<MutexGuard<'static, ()>>,
        wait_up: bool,
    ) -> Sup {
        let mut c = Command::new(BIN);
        guard(&mut c);
        common::private_shader_cache(&mut c, &root);
        c.args([
            "serve",
            "--headless",
            "--outputs",
            "640x360@60,320x180@60",
            "--clock",
            "real",
            "--ao",
            "null",
        ])
        .args(extra)
        .env("XDG_RUNTIME_DIR", root.join("run"))
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env_remove(TEST_CRASH_ENV)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(
            std::fs::File::create(root.join("stderr.log")).unwrap(),
        ));
        for (k, v) in env {
            c.env(k, v);
        }
        let child = c.spawn().expect("spawn liascape-player serve");
        let sock = root.join("run/liascape/liascape-player.sock");
        let mut s = Sup {
            child: Some(child),
            root,
            sock,
            pid: 0,
            _serial: serial,
        };
        if wait_up {
            let mut up = ComeUp::new(s.supervisor_pid());
            loop {
                if let Some(h) = s.hello() {
                    s.pid = h["pid"].as_u64().unwrap() as u32;
                    break;
                }
                if let Some(st) = s.child.as_mut().unwrap().try_wait().unwrap() {
                    panic!("supervisor exited early ({st}): {}", s.stderr());
                }
                assert!(
                    up.waiting(Duration::from_secs(15)),
                    "never came up ({}): {}",
                    up.describe(),
                    s.stderr()
                );
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        s
    }

    fn supervisor_pid(&self) -> u32 {
        self.child.as_ref().unwrap().id()
    }

    fn stderr(&self) -> String {
        std::fs::read_to_string(self.root.join("stderr.log")).unwrap_or_default()
    }

    /// `hello` over a fresh connection, or `None` if nothing answers right now.
    fn hello(&self) -> Option<Value> {
        let st = UnixStream::connect(&self.sock).ok()?;
        st.set_read_timeout(Some(Duration::from_secs(2))).ok()?;
        let mut c = Client::from(st);
        let r = c.call("hello", json!({}))?;
        (r["ok"] == json!(true)).then(|| r["result"].clone())
    }

    fn client(&self) -> Client {
        let st = UnixStream::connect(&self.sock).expect("connect");
        st.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        Client::from(st)
    }

    fn wait_exit(&mut self, timeout: Duration) -> Option<ExitStatus> {
        let t = Instant::now();
        while t.elapsed() < timeout {
            if let Some(st) = self.child.as_mut().unwrap().try_wait().unwrap() {
                return Some(st);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        None
    }

    /// Every record of the shared event log (the children's and the supervisor's).
    fn events(&self) -> Vec<Value> {
        std::fs::read_to_string(state_dir(&self.root).join("events.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    }

    fn kinds(&self, kind: &str) -> Vec<Value> {
        self.events()
            .into_iter()
            .filter(|e| e["kind"] == kind)
            .collect()
    }

    fn snapshot(&self) -> Option<Value> {
        let b = std::fs::read(state_dir(&self.root).join("snapshot.json")).ok()?;
        serde_json::from_slice(&b).ok()
    }

    /// Poll the snapshot file until `pred` holds (≤ `within`).
    fn wait_snapshot(&self, within: Duration, pred: impl Fn(&Value) -> bool) -> Value {
        let t = Instant::now();
        loop {
            if let Some(s) = self.snapshot()
                && pred(&s)
            {
                return s;
            }
            assert!(
                t.elapsed() < within,
                "snapshot never matched within {within:?}: {:?}",
                self.snapshot()
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// `kill -<sig>` the compositor child; wait until `hello` answers from a new pid.
    /// Returns the new hello and how long that took.
    fn crash(&mut self, sig: i32) -> (Value, Duration) {
        let old = self.pid;
        let t = Instant::now();
        let mut up = ComeUp::new(self.supervisor_pid());
        assert_eq!(unsafe { libc::kill(old as i32, sig) }, 0, "kill {old}");
        loop {
            if let Some(h) = self.hello()
                && h["pid"].as_u64() != Some(old as u64)
            {
                self.pid = h["pid"].as_u64().unwrap() as u32;
                return (h, t.elapsed());
            }
            assert!(
                up.waiting(Duration::from_secs(10)),
                "no restarted player after signal {sig} ({}): {}",
                up.describe(),
                self.stderr()
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for Sup {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        // The child got SIGTERM (PDEATHSIG) and quits cleanly; don't let it linger.
        let t = Instant::now();
        while self.pid != 0 && alive(self.pid) && t.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(10));
        }
        if self.pid != 0 && alive(self.pid) {
            unsafe { libc::kill(self.pid as i32, libc::SIGKILL) };
        }
        // A failed test keeps its event log, snapshot and stderr: the children's own story of it.
        if std::thread::panicking() {
            eprintln!("kept {} (events.jsonl, snapshot.json, stderr.log)", self.root.display());
            return;
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct Client {
    w: UnixStream,
    r: BufReader<UnixStream>,
    id: u64,
}

impl From<UnixStream> for Client {
    fn from(w: UnixStream) -> Client {
        let r = BufReader::new(w.try_clone().unwrap());
        Client { w, r, id: 0 }
    }
}

impl Client {
    fn call(&mut self, cmd: &str, args: Value) -> Option<Value> {
        self.id += 1;
        let line = json!({"id": self.id, "cmd": cmd, "args": args}).to_string();
        self.w.write_all(line.as_bytes()).ok()?;
        self.w.write_all(b"\n").ok()?;
        loop {
            let mut buf = String::new();
            if self.r.read_line(&mut buf).ok()? == 0 {
                return None;
            }
            let m: Value = serde_json::from_str(&buf).ok()?;
            if m.get("event").is_none() && m["id"] == json!(self.id) {
                return Some(m);
            }
        }
    }

    fn ok(&mut self, cmd: &str, args: Value) -> Value {
        let r = self
            .call(cmd, args.clone())
            .unwrap_or_else(|| panic!("no reply to {cmd} {args}"));
        assert_eq!(r["ok"], json!(true), "{cmd} {args} failed: {r}");
        r["result"].clone()
    }

    fn create(&mut self, props: Value) -> String {
        self.ok("create", json!({"kind": "source", "props": props}))["id"]
            .as_str()
            .unwrap()
            .to_string()
    }

    fn show(&mut self, layer: &str, id: &str) {
        self.ok(
            "set",
            json!({"path": format!("{layer}.content"), "value": id}),
        );
    }

    fn get(&mut self, path: &str) -> Value {
        self.ok("get", json!({ "path": path }))["value"].clone()
    }

    fn state(&mut self) -> Value {
        self.ok("state", json!({}))
    }

    fn logs(&mut self, prefix: &str) -> Vec<Value> {
        self.ok("logs", json!({"kind_prefix": prefix}))["events"]
            .as_array()
            .unwrap()
            .clone()
    }
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

/// Source nodes in a `state.graph` (recognised by `gain_effective_db`), id → node.
fn sources(state: &Value) -> Vec<(String, Value)> {
    state["graph"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, n)| n.get("gain_effective_db").is_some())
        .map(|(id, n)| (id.clone(), n.clone()))
        .collect()
}

fn content(state: &Value, conn: &str) -> String {
    state["graph"][format!("lay:{conn}:main")]["content"]
        .as_str()
        .unwrap_or("")
        .to_string()
}

/// Poll `state` until `pred` holds (≤ `within`), returning it.
fn wait_state(c: &mut Client, within: Duration, pred: impl Fn(&Value) -> bool) -> Value {
    let t = Instant::now();
    loop {
        let st = c.state();
        if pred(&st) {
            return st;
        }
        assert!(t.elapsed() < within, "state never matched: {st}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn snap_has_path(snap: &Value, path: &str) -> bool {
    snap["sources"]
        .as_object()
        .is_some_and(|m| m.values().any(|s| s["path"] == path))
}

fn frame_index() -> PathBuf {
    ensure_clip("frame_index_120", ClipSpec::FrameIndex { frames: 120 })
}

// ---------------------------------------------------------------- tests

/// The come-up waits (`common::come_up`) outlast their deadline only while the process moves: a
/// process that does nothing (a start stuck on a lock) fails [`QUIET`] after the deadline, a
/// busy one (a start paging in) is still waited for then, and nothing past [`CEILING`].
#[test]
fn come_up_waits_for_progress_not_for_a_stuck_start() {
    use common::come_up::{CEILING, QUIET};
    let spawn = |script: &str| {
        Command::new("sh")
            .args(["-c", script])
            .stdin(Stdio::null())
            .spawn()
            .unwrap()
    };
    let mut idle = spawn("exec sleep 60");
    let mut busy = spawn("while :; do :; done");
    let limit = Duration::from_secs(1);
    let (mut w_idle, mut w_busy) = (ComeUp::new(idle.id()), ComeUp::new(busy.id()));
    let t = Instant::now();
    let mut idle_gave_up = None;
    while t.elapsed() < limit + QUIET + Duration::from_secs(3) {
        if idle_gave_up.is_none() && !w_idle.waiting(limit) {
            idle_gave_up = Some(t.elapsed());
        }
        assert!(
            w_busy.waiting(limit),
            "a busy start given up: {}",
            w_busy.describe()
        );
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = (idle.kill(), busy.kill(), idle.wait(), busy.wait());
    let gave_up = idle_gave_up.expect("an idle start waited for past its deadline + QUIET");
    assert!(
        gave_up >= QUIET,
        "an idle start given up before QUIET: {gave_up:?}"
    );
    assert!(CEILING > limit + QUIET, "the ceiling bounds a moving start");
}

/// A SEGV of the compositor → the supervisor restarts it with
/// `--restore` → within 1.5 s `hello` answers from a new pid, the same clip plays on both
/// outputs from ≥ the saved position, and the child logged `supervisor.restart` with the
/// signal.
#[test]
fn crash_restores() {
    let Some(mut sup) = Sup::start(&[]) else {
        return;
    };
    let clip = frame_index();
    let mut c = sup.client();
    let h = c.ok("hello", json!({}));
    assert_eq!(h["supervisor_pid"], json!(sup.supervisor_pid()), "{h}");
    assert_eq!(h["restart"], Value::Null);
    let id = c.create(json!({"path": s(&clip), "loop": true, "position": 2.0}));
    c.ok("set", json!({"path": "lay:*:main.content", "value": id}));
    // Precondition: the debounced snapshot (250 ms after the first change) is on disk.
    sup.wait_snapshot(SNAPSHOT_WAIT, |sn| snap_has_path(sn, s(&clip)));
    drop(c);

    let old = sup.pid;
    let (h2, latency) = sup.crash(libc::SIGSEGV);
    println!("restart latency (SIGSEGV → hello from the new child): {latency:?}");
    assert!(
        latency <= RESTART_BUDGET,
        "hello answered {latency:?} after the crash (budget {RESTART_BUDGET:?})"
    );
    assert_ne!(h2["pid"], json!(old));
    assert_eq!(
        h2["supervisor_pid"],
        json!(sup.supervisor_pid()),
        "same supervisor"
    );
    assert_eq!(h2["restart"]["signal"], json!(libc::SIGSEGV), "{h2}");

    let mut c = sup.client();
    // The position the restore started at: the first `time_pos` the restored source reports
    // (it can play on for seconds before `ready` under load — a 4 s clip would wrap past it,
    // so the position is read here, not at `ready`). Load-proof waits: the restart's LATENCY is the budget asserted above; these only converge.
    let st = wait_state(&mut c, Duration::from_secs(20), |st| {
        sources(st).iter().any(|(_, n)| {
            n["path"] == s(&clip) && n["time_pos"].as_f64().is_some_and(|t| t > 0.0)
        })
    });
    let (nid, node) = sources(&st)
        .into_iter()
        .find(|(_, n)| n["path"] == s(&clip))
        .unwrap();
    let pos = node["time_pos"].as_f64().unwrap();
    println!("restored {nid}: time_pos {pos:.3} s (saved position ≥ 2.0)");
    assert!(pos >= 2.0, "position {pos} < 2.0: {node}");
    // A restored layer shows its source from its `Ready` on (the tick after it, at most).
    let st = wait_state(&mut c, Duration::from_secs(20), |st| {
        st["graph"][&nid]["ready"] == json!(true)
            && ["VIRTUAL-1", "VIRTUAL-2"].iter().all(|o| content(st, o) == nid)
    });
    let node = st["graph"][&nid].clone();
    assert_eq!(node["paused"], json!(false));
    assert_eq!(node["loop"], json!(true));
    for conn in ["VIRTUAL-1", "VIRTUAL-2"] {
        assert_eq!(content(&st, conn), nid, "{conn} shows the restored clip");
    }
    let r = c.logs("supervisor.restart");
    assert_eq!(r.len(), 1, "{r:?}");
    assert_eq!(r[0]["signal"], json!(libc::SIGSEGV), "{:?}", r[0]);
    assert_eq!(r[0]["count"], json!(1));
    assert_eq!(r[0]["prev_pid"], json!(old));
    assert!(r[0]["since_ms"].as_f64().unwrap() < RESTART_BUDGET.as_millis() as f64);
    let restored = c.logs("snapshot.restored");
    assert_eq!(restored.len(), 1, "{restored:?}");
    assert_eq!(restored[0]["sources"], json!(1));
    // The supervisor logged the death in the shared event log.
    let died = sup.kinds("supervisor.child_exited");
    assert!(
        died.iter()
            .any(|e| e["pid"] == json!(old) && e["signal"] == json!(libc::SIGSEGV)),
        "{died:?}"
    );
    // Audio-follows-picture plumbing: the restored (audible) clip ramps in to 0 dB.
    let st = wait_state(&mut c, Duration::from_secs(2), |st| {
        st["graph"][&nid]["gain_effective_db"].as_f64() == Some(0.0)
    });
    assert_eq!(st["graph"][&nid]["gain"]["anticlick"], json!(0.0));
}

/// A clip with loop off that ended (holding its last frame) comes back on that frame, ended, and
/// stays there: its `time_pos` is the last frame's (never the graph's 0.0 default), it reports
/// `source.ended` again, and the restarted player's own snapshot saves the end, so a second
/// restart can't fall back to 0. 61 frames at 30 fps put the last frame at exactly 2.000 s: mpv
/// reports the restore's seek target and the frame it lands on as the same value, the case where
/// the only `time-pos` change arrives before the load's restart.
#[test]
fn loop_off_clip_restored_on_its_last_frame_stays_there() {
    let Some(mut sup) = Sup::start(&[]) else {
        return;
    };
    let clip = ensure_clip("sup_last_frame_at_2s", ClipSpec::FrameIndex { frames: 61 });
    const FRAME: f64 = 1.0 / 30.0;
    let mut c = sup.client();
    let id = c.create(json!({"path": s(&clip), "loop": false, "position": 1.5}));
    c.ok("set", json!({"path": "lay:*:main.content", "value": id}));
    let ended = |c: &mut Client, id: &str| {
        c.logs("source.ended").iter().any(|e| e["id"] == json!(id))
    };
    let t = Instant::now();
    while !ended(&mut c, &id) {
        assert!(t.elapsed() < Duration::from_secs(20), "the clip never ended");
        std::thread::sleep(Duration::from_millis(20));
    }
    let end = c.get(&format!("{id}.time_pos")).as_f64().unwrap();
    assert!((end - 2.0).abs() < 1e-6, "ended at {end}, not its last frame at 2.0");
    sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
        sn["sources"].as_object().is_some_and(|m| {
            m.values()
                .any(|v| v["path"] == s(&clip) && v["position"].as_f64() == Some(end))
        })
    });
    drop(c);
    sup.crash(libc::SIGSEGV);

    let mut c = sup.client();
    let st = wait_state(&mut c, Duration::from_secs(20), |st| {
        sources(st)
            .iter()
            .any(|(_, n)| n["path"] == s(&clip) && n["ready"] == json!(true))
    });
    let (nid, node) = sources(&st)
        .into_iter()
        .find(|(_, n)| n["path"] == s(&clip))
        .unwrap();
    assert_eq!(node["loop"], json!(false), "{node}");
    let ready_unix_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    let t = Instant::now();
    while !ended(&mut c, &nid) {
        assert!(t.elapsed() < Duration::from_secs(5), "the restored clip never reported its end");
        std::thread::sleep(Duration::from_millis(20));
    }
    // A second apart: on its last frame the whole time, never at 0 and never playing on.
    for _ in 0..10 {
        let n = c.state()["graph"][&nid].clone();
        let tp = n["time_pos"].as_f64().unwrap();
        assert!(
            (tp - end).abs() <= FRAME,
            "restored at {tp}, not on its last frame ({end}): {n}"
        );
        assert_eq!(n["paused"], json!(false), "{n}");
        std::thread::sleep(Duration::from_millis(100));
    }
    for conn in ["VIRTUAL-1", "VIRTUAL-2"] {
        assert_eq!(content(&c.state(), conn), nid, "{conn} shows the restored clip");
    }
    // The restarted player saves where its clip is (the 2 s refresh), not 0.
    let sn = sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
        sn["saved_unix_ms"].as_u64().unwrap_or(0) > ready_unix_ms + 500 && snap_has_path(sn, s(&clip))
    });
    let saved = sn["sources"]
        .as_object()
        .unwrap()
        .values()
        .find(|v| v["path"] == s(&clip))
        .unwrap()
        .clone();
    let pos = saved["position"].as_f64().unwrap();
    assert!((pos - end).abs() <= FRAME, "re-saved at {pos}, not {end}: {saved}");
}

/// SIGKILLing the supervisor must orphan nothing — its
/// `PR_SET_PDEATHSIG(SIGTERM)` (set between fork and exec) fires from the kernel's own
/// notice of the parent's death, not from any cleanup code of ours. Asserted directly
/// (no fallback kill anywhere in this test masking a regression), in two parts:
/// - **the signal, within 300 ms** — the bound that is the point: the child logs
///   `player.quitting {why: "signal"}` stamped ≤ 300 ms after the SIGKILL (nothing else signals
///   it: its supervisor is dead and forwarded nothing). Measured 3.6–10.3 ms in 57 runs under
///   CPU and IO load.
/// - **the exit, on its own** — no kill of ours. That is the clean quit (stop, teardown, the
///   final snapshot written + `fsync`ed) and takes real time under IO load: 0.4–9.8 s, twice
///   > 10 s, with 4 fsync writers on the same disk (the old 300 ms bound on the whole exit failed
///   there and at load ~25 with other builds running). Bounded by [`ORPHAN_EXIT_WITHIN`].
#[test]
fn supervisor_sigkill_reaps_child_fast() {
    let Some(sup) = Sup::start(&[]) else {
        return;
    };
    let child = sup.pid;
    assert!(alive(child), "precondition: the compositor is up");
    let sup_pid = sup.supervisor_pid();
    let kill_wall = wall_s();
    assert_eq!(
        unsafe { libc::kill(sup_pid as i32, libc::SIGKILL) },
        0,
        "kill -9 {sup_pid}"
    );
    let t = Instant::now();
    let quitting = loop {
        if let Some(e) = sup
            .kinds("player.quitting")
            .into_iter()
            .find(|e| e["why"] == "signal")
        {
            break e;
        }
        assert!(
            t.elapsed() < ORPHAN_EXIT_WITHIN,
            "compositor pid {child} never logged player.quitting {{why: signal}} after \
             SIGKILLing the supervisor (pid {sup_pid}) — no PR_SET_PDEATHSIG SIGTERM reached it"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    let signal_ms = (wall_of(quitting["t_wall"].as_str().unwrap()) - kill_wall) * 1000.0;
    assert!(
        signal_ms <= 300.0,
        "the child's SIGTERM came {signal_ms:.1} ms after SIGKILLing the supervisor (pid \
         {sup_pid}) — PR_SET_PDEATHSIG should deliver it almost immediately"
    );
    while alive(child) && t.elapsed() < ORPHAN_EXIT_WITHIN {
        std::thread::sleep(Duration::from_millis(5));
    }
    let elapsed = t.elapsed();
    assert!(
        !alive(child),
        "compositor pid {child} still alive {elapsed:?} after SIGKILLing the supervisor \
         (pid {sup_pid}), {signal_ms:.1} ms after its PDEATHSIG SIGTERM"
    );
    println!(
        "child signalled {signal_ms:.1} ms and gone {elapsed:?} after SIGKILLing the supervisor"
    );
}

/// How long an orphaned child's clean quit may take (`supervisor_sigkill_reaps_child_fast`):
/// its final snapshot is `fsync`ed, which took up to > 10 s under IO load.
const ORPHAN_EXIT_WITHIN: Duration = Duration::from_secs(30);

/// Now, as seconds of the UTC day (to compare with an event's `t_wall`).
fn wall_s() -> f64 {
    let d = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    (d.as_secs() % 86_400) as f64 + d.subsec_nanos() as f64 / 1e9
}

/// An event's `t_wall` (`2026-10-27T10:22:10.875123Z`) as seconds of its UTC day.
fn wall_of(t: &str) -> f64 {
    let hms = &t[11..t.len() - 1];
    let mut it = hms.split(':');
    let h: f64 = it.next().unwrap().parse().unwrap();
    let m: f64 = it.next().unwrap().parse().unwrap();
    let s: f64 = it.next().unwrap().parse().unwrap();
    h * 3600.0 + m * 60.0 + s
}

/// A clean exit is never restarted: `quit`, SIGTERM to the supervisor (forwarded), and
/// SIGTERM to the child all end supervision with exit 0.
#[test]
fn clean_quit_not_restarted() {
    let Some(mut sup) = Sup::start(&[]) else {
        return;
    };
    let mut c = sup.client();
    c.create(json!({"kind": "color", "color": [255, 0, 0]}));
    c.ok("quit", json!({}));
    let st = sup
        .wait_exit(Duration::from_secs(5))
        .expect("no exit after quit");
    assert_eq!(st.code(), Some(0), "{st}: {}", sup.stderr());
    assert!(sup.kinds("supervisor.restart").is_empty());
    assert!(sup.kinds("supervisor.child_exited").is_empty());
    assert!(!sup.sock.exists(), "socket removed");
    let serial = sup._serial.take();
    drop(sup);

    // SIGTERM to the supervisor: forwarded, the child quits, exit 0.
    let mut sup = Sup::spawn_in(new_root(), &[], &[], serial, true);
    let child = sup.pid;
    unsafe { libc::kill(sup.supervisor_pid() as i32, libc::SIGTERM) };
    let st = sup
        .wait_exit(Duration::from_secs(5))
        .expect("no exit on SIGTERM");
    assert_eq!(st.code(), Some(0), "{st}: {}", sup.stderr());
    assert!(!alive(child), "the child is gone with it");
    assert!(
        sup.kinds("player.exit").len() == 1,
        "the child exited cleanly"
    );
    let serial = sup._serial.take();
    drop(sup);

    // SIGTERM to the child: a clean quit (exit 0) → supervision ends, no restart.
    let mut sup = Sup::spawn_in(new_root(), &[], &[], serial, true);
    unsafe { libc::kill(sup.pid as i32, libc::SIGTERM) };
    let st = sup.wait_exit(Duration::from_secs(5)).expect("no exit");
    assert_eq!(st.code(), Some(0), "{st}: {}", sup.stderr());
    assert!(sup.kinds("supervisor.restart").is_empty());
}

/// Test knob `LIASCAPE_PLAYER_TEST_CRASH=startup`: every child aborts at startup → 5 restarts
/// (the first three with `--restore`, then without), then `supervisor.giving_up` and exit
/// 4.
#[test]
fn gives_up_after_5_in_60s() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let root = new_root();
    let t = Instant::now();
    let mut sup = Sup::spawn_in(
        root,
        &[],
        &[(TEST_CRASH_ENV, "startup")],
        Some(serial),
        false,
    );
    let st = sup
        .wait_exit(Duration::from_secs(30))
        .expect("the supervisor never gave up");
    println!("gave up after {:?}", t.elapsed());
    assert_eq!(st.code(), Some(EXIT_GAVE_UP), "{st}: {}", sup.stderr());
    assert!(st.signal().is_none());
    let exited = sup.kinds("supervisor.child_exited");
    assert_eq!(exited.len(), 6, "the first child + 5 restarts: {exited:?}");
    assert!(exited.iter().all(|e| e["signal"] == json!(libc::SIGABRT)));
    let restarts = sup.kinds("supervisor.restart");
    let counts: Vec<u64> = restarts
        .iter()
        .map(|e| e["count"].as_u64().unwrap())
        .collect();
    assert_eq!(counts, [1, 2, 3, 4, 5], "{restarts:?}");
    let restore: Vec<bool> = restarts
        .iter()
        .map(|e| e["restore"].as_bool().unwrap())
        .collect();
    assert_eq!(restore, [true, true, true, false, false]);
    assert!(restarts.iter().all(|e| e["signal"] == json!(libc::SIGABRT)));
    let gave_up = sup.kinds("supervisor.giving_up");
    assert_eq!(gave_up.len(), 1, "{gave_up:?}");
    assert_eq!(gave_up[0]["restarts"], json!(5));
    assert_eq!(gave_up[0]["comp"], json!("supervisor"));
    assert!(
        t.elapsed() < Duration::from_secs(15),
        "restarts are immediate"
    );
    assert!(sup.stderr().contains("giving up"), "{}", sup.stderr());
}

/// "compositor/EGL not available yet" (here: Wayland mode, a bogus
/// `WAYLAND_DISPLAY`) is its own startup-failure class, distinct from "already running" —
/// the supervisor retries it with backoff instead of passing the exit code straight
/// through. `TEST_COMPOSITOR_WAIT_ENV` shortens the real 30 s budget so the test doesn't
/// really wait that long: with it at 1600 ms the schedule is 500 ms (waited 500 ≤ 1600),
/// 1000 ms (waited 1500 ≤ 1600), then the next 2000 ms would push the total to 3500 ms —
/// past the budget — so it gives up after exactly those two retries. Not `Sup` (its
/// `--headless` is hardcoded; this needs the Wayland path), so it drives the raw process
/// and the shared event log directly, the way `tests/api.rs`'s own missing-compositor
/// test does for the un-supervised case.
#[test]
fn gives_up_without_compositor_after_backoff() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    let root = new_root();
    let mut c = Command::new(BIN);
    guard(&mut c);
    common::private_shader_cache(&mut c, &root);
    c.args(["serve", "--ao", "null"])
        .env("XDG_RUNTIME_DIR", root.join("run"))
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("WAYLAND_DISPLAY", "no-such-wayland-9")
        .env(TEST_COMPOSITOR_WAIT_ENV, "1600")
        .env_remove("WAYLAND_SOCKET")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    let t = Instant::now();
    let mut child = c.spawn().expect("run liascape-player");
    // Each attempt is a cold child start (seconds when paging in from a busy disk): a hang is a
    // supervisor that stops moving, not one whose children start slowly.
    let mut up = ComeUp::new(child.id());
    while child.try_wait().unwrap().is_none() {
        assert!(
            up.waiting(Duration::from_secs(10)),
            "no hang ({})",
            up.describe()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let out = child.wait_with_output().expect("liascape-player's output");
    let elapsed = t.elapsed();
    println!("gave up without a compositor after {elapsed:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(EXIT_GAVE_UP), "{err}");

    let events: Vec<Value> = std::fs::read_to_string(state_dir(&root).join("events.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let waiting: Vec<&Value> = events
        .iter()
        .filter(|e| e["kind"] == "supervisor.waiting_for_compositor")
        .collect();
    assert_eq!(waiting.len(), 2, "{events:?}");
    let delays: Vec<f64> = waiting
        .iter()
        .map(|e| e["delay_ms"].as_f64().unwrap())
        .collect();
    assert_eq!(delays, [500.0, 1000.0], "the backoff doubles: {waiting:?}");
    let gave_up: Vec<&Value> = events
        .iter()
        .filter(|e| e["kind"] == "supervisor.giving_up")
        .collect();
    assert_eq!(gave_up.len(), 1, "{events:?}");
    assert_eq!(
        gave_up[0]["reason"],
        json!("no_compositor"),
        "{:?}",
        gave_up[0]
    );
    assert!(err.contains("compositor"), "giving-up message: {err}");
    // Never counted against the real crash-loop budget: no `supervisor.restart` and no
    // `supervisor.child_exited` (those are the crash-loop's own events) at all.
    assert!(
        !events
            .iter()
            .any(|e| e["kind"] == "supervisor.restart" || e["kind"] == "supervisor.child_exited"),
        "{events:?}"
    );
    drop(serial);
}

/// A SIGTERM while the supervisor sits in its no-compositor backoff
/// ends it at once (exit 0, `supervisor.stopped`) — never a multi-second "hung" stop.
#[test]
fn sigterm_during_compositor_backoff_exits_at_once() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    let root = new_root();
    let mut c = Command::new(BIN);
    guard(&mut c);
    common::private_shader_cache(&mut c, &root);
    c.args(["serve", "--ao", "null"])
        .env("XDG_RUNTIME_DIR", root.join("run"))
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("WAYLAND_DISPLAY", "no-such-wayland-9")
        .env(TEST_COMPOSITOR_WAIT_ENV, "60000")
        .env_remove("WAYLAND_SOCKET")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut child = c.spawn().expect("spawn liascape-player");
    let log = state_dir(&root).join("events.jsonl");
    let mut up = ComeUp::new(child.id());
    loop {
        let waiting = std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|e| e["kind"] == "supervisor.waiting_for_compositor")
            .count();
        // The second wait is 1 s long: SIGTERM lands inside it.
        if waiting >= 2 {
            break;
        }
        assert!(
            up.waiting(Duration::from_secs(10)),
            "never entered the backoff ({})",
            up.describe()
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(100));
    unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGTERM) };
    let t = Instant::now();
    let st = loop {
        if let Some(st) = child.try_wait().unwrap() {
            break st;
        }
        assert!(
            t.elapsed() < Duration::from_millis(500),
            "SIGTERM during the backoff must end the supervisor at once"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    println!("supervisor gone {:?} after SIGTERM", t.elapsed());
    assert_eq!(st.code(), Some(0), "{st:?}");
    let stopped = std::fs::read_to_string(&log)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .any(|e| e["kind"] == "supervisor.stopped");
    assert!(stopped, "supervisor.stopped logged");
    drop(serial);
}

/// A corrupt or unknown-version snapshot → `snapshot.invalid {reason}`, an empty player
/// (and the file moved aside) — never a crash.
#[test]
fn corrupt_snapshot_starts_empty() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    let mut serial = Some(serial);
    for (bytes, want) in [
        (&b"{not json"[..], "not JSON"),
        (
            &br#"{"version": 99, "sources": {}}"#[..],
            "unknown version 99",
        ),
    ] {
        let root = new_root();
        std::fs::create_dir_all(state_dir(&root)).unwrap();
        std::fs::write(state_dir(&root).join("snapshot.json"), bytes).unwrap();
        let mut sup = Sup::spawn_in(root, &["--restore"], &[], serial.take(), true);
        let mut c = sup.client();
        let inv = c.logs("snapshot.invalid");
        assert_eq!(inv.len(), 1, "{inv:?}");
        let reason = inv[0]["reason"].as_str().unwrap();
        assert!(reason.contains(want), "{reason}");
        assert!(sources(&c.state()).is_empty(), "started empty");
        assert!(state_dir(&sup.root).join("snapshot.invalid.json").exists());
        // It keeps working, and the next snapshot is a valid (empty) one.
        let id = c.create(json!({"kind": "color", "color": [0, 255, 0]}));
        c.ok("set", json!({"path": "lay:*:main.content", "value": id}));
        let sn = sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
            sn["outputs"]["VIRTUAL-1"]["content"].is_string()
        });
        assert_eq!(sn["version"], json!(1));
        // A crash now restores that one: no crash loop over the bad file.
        drop(c);
        sup.crash(libc::SIGKILL);
        let mut c = sup.client();
        assert!(c.logs("snapshot.invalid").is_empty());
        let st = c.state();
        assert_eq!(sources(&st).len(), 1, "{st}");
        serial = sup._serial.take();
    }
}

/// A transition in flight is saved as its target B: after a crash mid-effect the
/// restarted player shows B on every output it covered — no effect, no transition, no A.
#[test]
fn transition_in_flight_restores_as_b() {
    let Some(mut sup) = Sup::start(&[]) else {
        return;
    };
    let clip = frame_index();
    let mut c = sup.client();
    let red = c.create(json!({"kind": "color", "color": [255, 0, 0]}));
    c.ok("set", json!({"path": "lay:*:main.content", "value": red}));
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"path": s(&clip), "loop": true},
               "effect_id": "fade", "duration_ms": 8000, "method": "full-live"}),
    );
    let b = r["to"].as_str().unwrap().to_string();
    wait_state(&mut c, Duration::from_secs(5), |st| {
        st["transitions"][0]["phase"] == "running"
    });
    let sn = sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
        sn["sources"]
            .as_object()
            .is_some_and(|m| m.values().any(|s| s["transition_target"] == json!(true)))
    });
    assert!(snap_has_path(&sn, s(&clip)), "{sn}");
    assert_eq!(sn["sources"].as_object().unwrap().len(), 1, "only B: {sn}");
    drop(c);
    sup.crash(libc::SIGSEGV);

    let mut c = sup.client();
    let st = wait_state(&mut c, Duration::from_secs(5), |st| {
        sources(st).iter().any(|(id, n)| {
            n["path"] == s(&clip) && n["ready"] == json!(true) && content(st, "VIRTUAL-1") == *id
        })
    });
    assert_eq!(st["transitions"], json!([]), "nothing in flight");
    assert!(
        !st["graph"]
            .as_object()
            .unwrap()
            .values()
            .any(|n| n.get("effect_id").is_some()),
        "no effect node: {st}"
    );
    let srcs = sources(&st);
    assert_eq!(srcs.len(), 1, "only B: {srcs:?}");
    let (nb, node) = &srcs[0];
    assert_eq!(node["path"], json!(s(&clip)));
    assert_eq!(node["paused"], json!(false), "B plays");
    assert!(
        node["gain"].get("xfade").is_none(),
        "no transition gain: {node}"
    );
    for conn in ["VIRTUAL-1", "VIRTUAL-2"] {
        assert_eq!(&content(&st, conn), nb, "{conn} shows B ({b} before)");
    }
}

/// The parked wallpaper survives a restart: (1) a saved connector that's missing after
/// the restart parks what only it showed, and shows it again when it appears; (2) a
/// wallpaper parked because no output was left is shown on the outputs that exist after
/// the restart.
#[test]
fn parked_restores_parked() {
    let Some(mut sup) = Sup::start(&[]) else {
        return;
    };
    let clip = frame_index();
    let mut c = sup.client();
    let a = c.create(json!({"path": s(&clip), "loop": true}));
    c.ok("set", json!({"path": "lay:*:main.content", "value": a}));
    c.ok(
        "headless.add_output",
        json!({"name": "VIRTUAL-3", "width": 640, "height": 360}),
    );
    let x = c.create(json!({"kind": "color", "color": [0, 255, 0]}));
    c.show("lay:VIRTUAL-3:main", &x);
    sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
        let id = sn["outputs"]["VIRTUAL-3"]["content"].as_str().unwrap_or("");
        sn["sources"][id]["kind"] == "color"
    });
    drop(c);
    sup.crash(libc::SIGSEGV);

    // VIRTUAL-3 isn't there after the restart: its green is parked, for VIRTUAL-3. The others
    // show the clip from its `Ready` on.
    let mut c = sup.client();
    let st = wait_state(&mut c, Duration::from_secs(10), |st| {
        !content(st, "VIRTUAL-1").is_empty()
    });
    let green = |n: &Value| n["kind"] == "color" && n["color"] == json!([0.0, 255.0, 0.0]);
    let (xp, xnode) = sources(&st)
        .into_iter()
        .find(|(_, n)| green(n))
        .expect("green");
    assert_eq!(st["parked"], json!(xp), "{st}");
    assert_eq!(xnode["paused"], json!(true), "parked = paused");
    let restored = c.logs("snapshot.restored");
    assert_eq!(restored[0]["parked"], json!(xp));
    let ap = content(&st, "VIRTUAL-1");
    assert_eq!(st["graph"][&ap]["path"], json!(s(&clip)));
    assert_eq!(content(&st, "VIRTUAL-2"), ap);
    c.ok(
        "headless.add_output",
        json!({"name": "VIRTUAL-3", "width": 640, "height": 360}),
    );
    let st = wait_state(&mut c, Duration::from_secs(1), |st| {
        st["graph"][&xp]["paused"] == json!(false)
    });
    assert_eq!(
        content(&st, "VIRTUAL-3"),
        xp,
        "its own connector shows it again"
    );
    assert_eq!(st["parked"], Value::Null);
    assert_eq!(content(&st, "VIRTUAL-1"), ap, "the others are untouched");

    // (2) No output left → the last wallpaper (green, on VIRTUAL-3) is parked.
    for o in ["VIRTUAL-1", "VIRTUAL-2", "VIRTUAL-3"] {
        c.ok("headless.remove_output", json!({ "name": o }));
    }
    let st = c.state();
    assert_eq!(st["parked"], json!(xp), "{st}");
    sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
        sn["outputs"].as_object().is_some_and(|o| o.is_empty()) && sn["parked"]["id"].is_string()
    });
    drop(c);
    sup.crash(libc::SIGSEGV);
    let mut c = sup.client();
    // The outputs show it from its `Ready` on.
    let st = wait_state(&mut c, Duration::from_secs(5), |st| {
        !content(st, "VIRTUAL-1").is_empty()
    });
    assert_eq!(
        st["parked"],
        Value::Null,
        "outputs exist again: shown, not parked"
    );
    let g1 = content(&st, "VIRTUAL-1");
    assert!(green(&st["graph"][&g1]), "{st}");
    assert_eq!(content(&st, "VIRTUAL-2"), g1);
    assert_eq!(st["graph"][&g1]["paused"], json!(false));
}

/// A crash with VIRTUAL-3 (group `s3`) showing green alone, VIRTUAL-1 and VIRTUAL-2 set by
/// `before`: the restarted player has only those two, green parked for VIRTUAL-3.
fn crashed_with_a_third(before: &[(&str, Value)], group3: &str) -> Option<Sup> {
    let mut sup = Sup::start(&[])?;
    let mut c = sup.client();
    c.ok(
        "headless.add_output",
        json!({"name": "VIRTUAL-3", "width": 640, "height": 360}),
    );
    c.ok(
        "set",
        json!({"path": "out:VIRTUAL-3.group", "value": group3}),
    );
    for (path, value) in before {
        c.ok("set", json!({"path": path, "value": value}));
    }
    let x = c.create(json!({"kind": "color", "color": [0, 255, 0]}));
    c.show("lay:VIRTUAL-3:main", &x);
    sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
        let id = sn["outputs"]["VIRTUAL-3"]["content"].as_str().unwrap_or("");
        sn["sources"][id]["kind"] == "color"
    });
    drop(c);
    sup.crash(libc::SIGSEGV);
    Some(sup)
}

/// A wallpaper parked for a connector that is gone waits for it while another output is in use:
/// an output of another group plugged in meanwhile doesn't take it.
#[test]
fn a_park_for_a_connector_is_not_taken_by_another_group() {
    let group = |c: &str| (format!("out:{c}.group"), json!("s1"));
    let (g1, g2) = (group("VIRTUAL-1"), group("VIRTUAL-2"));
    let Some(sup) = crashed_with_a_third(&[(&g1.0, g1.1), (&g2.0, g2.1)], "s3") else {
        return;
    };
    let mut c = sup.client();
    let parked = c.state()["parked"].clone();
    assert!(parked.is_string(), "precondition: green is parked");
    c.ok(
        "headless.add_output",
        json!({"name": "VIRTUAL-4", "width": 640, "height": 360}),
    );
    let st = c.state();
    assert_eq!(st["parked"], parked, "VIRTUAL-4 took VIRTUAL-3's: {st}");
    assert_eq!(content(&st, "VIRTUAL-4"), "");
    c.ok(
        "headless.add_output",
        json!({"name": "VIRTUAL-3", "width": 640, "height": 360}),
    );
    let st = wait_state(&mut c, Duration::from_secs(2), |st| {
        !content(st, "VIRTUAL-3").is_empty()
    });
    assert_eq!(json!(content(&st, "VIRTUAL-3")), parked, "{st}");
}

/// A wallpaper parked for a connector that is gone, then the last output goes too: what that showed
/// is parked, and the first one isn't left behind with nothing to show it.
#[test]
fn a_second_park_leaves_nothing_behind() {
    let Some(sup) = crashed_with_a_third(&[], "s3") else {
        return;
    };
    let mut c = sup.client();
    let green = c.state()["parked"].as_str().expect("precondition: green is parked").to_string();
    let red = c.create(json!({"kind": "color", "color": [255, 0, 0]}));
    c.ok("set", json!({"path": "lay:*:main.content", "value": red}));
    for o in ["VIRTUAL-1", "VIRTUAL-2"] {
        c.ok("headless.remove_output", json!({ "name": o }));
    }
    let st = wait_state(&mut c, Duration::from_secs(2), |st| st["graph"].get(&green).is_none());
    assert_eq!(st["parked"], json!(red), "{st}");
    assert_eq!(sources(&st).len(), 1, "{st}");
}

/// Restored with only outputs out of use connected: the one put in use shows the wallpaper of its
/// group that the missing output had, never a blank screen.
#[test]
fn an_output_put_in_use_at_the_restore_shows_its_groups_wallpaper() {
    let off = json!(false);
    let Some(sup) = crashed_with_a_third(
        &[
            ("out:VIRTUAL-1.enabled", off.clone()),
            ("out:VIRTUAL-2.enabled", off),
        ],
        "all",
    ) else {
        return;
    };
    let mut c = sup.client();
    assert_eq!(c.get("out:VIRTUAL-1.enabled"), json!(true), "one in use");
    let st = wait_state(&mut c, Duration::from_secs(5), |st| {
        !content(st, "VIRTUAL-1").is_empty()
    });
    let node = &st["graph"][&content(&st, "VIRTUAL-1")];
    assert_eq!(node["color"], json!([0.0, 255.0, 0.0]), "{st}");
    assert_eq!(node["paused"], json!(false));
    assert_eq!(st["parked"], Value::Null);
    assert_eq!(content(&st, "VIRTUAL-2"), "", "VIRTUAL-2 stays out of use");
}

/// Output props persist: a re-plugged connector gets its `layer` and its picture's fit back, and a
/// restart restores every output's (present ones and remembered ones).
#[test]
fn output_props_survive_replug() {
    let Some(mut sup) = Sup::start(&[]) else {
        return;
    };
    let mut c = sup.client();
    c.ok(
        "set",
        json!({"path": "out:VIRTUAL-1.layer", "value": "top"}),
    );
    c.ok(
        "set",
        json!({"path": "out:VIRTUAL-2.layer", "value": "overlay"}),
    );
    c.ok("set", json!({"path": "lay:VIRTUAL-2:main.fit", "value": "fit"}));
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-2"}));
    c.ok(
        "headless.add_output",
        json!({"name": "VIRTUAL-2", "width": 320, "height": 180}),
    );
    assert_eq!(
        c.get("out:VIRTUAL-2.layer"),
        json!("overlay"),
        "replug keeps it"
    );
    assert_eq!(c.get("lay:VIRTUAL-2:main.fit"), json!("fit"), "and the fit");
    c.ok(
        "headless.add_output",
        json!({"name": "VIRTUAL-9", "width": 64, "height": 64}),
    );
    assert_eq!(
        c.get("out:VIRTUAL-9.layer"),
        json!("background"),
        "a new one: default"
    );
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-2"}));
    sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
        sn["output_props"]["VIRTUAL-2"]["layer"] == "overlay"
            && sn["outputs"]["VIRTUAL-1"]["props"]["layer"] == "top"
    });
    drop(c);
    sup.crash(libc::SIGSEGV);
    let mut c = sup.client();
    assert_eq!(c.get("out:VIRTUAL-1.layer"), json!("top"));
    assert_eq!(
        c.get("out:VIRTUAL-2.layer"),
        json!("overlay"),
        "present again after the restart: its remembered layer"
    );
    assert_eq!(c.get("lay:VIRTUAL-2:main.fit"), json!("fit"), "and the fit");
}

/// A fit is all a screen has set, and the player restarts while it is unplugged: the same monitor has
/// it back, another one on that connector starts at the default.
#[test]
fn a_fit_kept_over_a_restart_needs_the_same_monitor() {
    let Some(mut sup) = Sup::start(&[]) else {
        return;
    };
    let plug = |c: &mut Client, model: &str| {
        c.ok(
            "headless.add_output",
            json!({"name": "VIRTUAL-3", "width": 320, "height": 180, "make": "Acme", "model": model}),
        );
    };
    let mut c = sup.client();
    // there again at each restart: what is saved for a monitor that is present
    c.ok("set", json!({"path": "lay:VIRTUAL-2:main.fit", "value": "stretch"}));
    plug(&mut c, "X1");
    for (back, want) in [("X1", "fit"), ("Y2", "fill")] {
        c.ok("set", json!({"path": "lay:VIRTUAL-3:main.fit", "value": "fit"}));
        sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
            sn["outputs"]["VIRTUAL-3"]["layer"]["fit"] == "fit"
                && sn["outputs"]["VIRTUAL-2"]["layer"]["fit"] == "stretch"
        });
        drop(c);
        sup.crash(libc::SIGSEGV);
        c = sup.client();
        assert_eq!(c.get("lay:VIRTUAL-2:main.fit"), json!("stretch"), "present at the restart");
        let outs = c.ok("state", json!({}))["outputs"].clone();
        let there = outs.as_array().unwrap().iter().any(|o| o["name"] == "VIRTUAL-3");
        assert!(!there, "precondition: VIRTUAL-3 is gone at the restart: {outs}");
        plug(&mut c, back);
        assert_eq!(c.get("lay:VIRTUAL-3:main.fit"), json!(want), "{back} where X1 was");
    }
}

/// VIRTUAL-1 plays a clip as All's, VIRTUAL-2 a scene of its own (group `s1`): no playlist.
struct Two {
    sup: Sup,
    c: Client,
    clip: String,
    scene: String,
}

/// `model` "": no identity, as the outputs of a restarted headless player.
fn plug(c: &mut Client, conn: &str, model: &str) {
    let make = if model.is_empty() { "" } else { "Acme" };
    c.ok(
        "headless.add_output",
        json!({"name": conn, "width": 320, "height": 180, "make": make, "model": model}),
    );
}

fn unplug(c: &mut Client, conn: &str) {
    c.ok("headless.remove_output", json!({ "name": conn }));
}

fn switch_to(c: &mut Client, outputs: &str, to: Value) {
    c.ok("transition", json!({"outputs": outputs, "to": to}));
}

/// What output `conn` shows, by its file; "" = nothing.
fn path_on(st: &Value, conn: &str) -> String {
    let path = &st["graph"][content(st, conn)]["path"];
    path.as_str().unwrap_or("").to_string()
}

impl Two {
    fn start() -> Option<Two> {
        let sup = sup_scenes(&[])?;
        let clip = prog_clip("two", 60.0);
        let scene = s(&common::synthetic_scene(
            "sup-two",
            &liascape_player::scene::synthetic::SyntheticSpec::default(),
        ))
        .to_string();
        let c = sup.client();
        let mut t = Two { sup, c, clip, scene };
        for conn in ["VIRTUAL-1", "VIRTUAL-2"] {
            unplug(&mut t.c, conn);
            plug(&mut t.c, conn, "X1");
        }
        t.each_own();
        Some(t)
    }

    fn own(&self, conn: &str) -> String {
        if conn == "VIRTUAL-1" { self.clip.clone() } else { self.scene.clone() }
    }

    fn each_own(&mut self) {
        self.c.ok("set", json!({"path": "out:VIRTUAL-2.group", "value": "s1"}));
        switch_to(&mut self.c, "outs:all", json!({"path": self.clip, "loop": true}));
        switch_to(&mut self.c, "outs:s1", json!({"kind": "scene", "path": self.scene}));
        self.shows("VIRTUAL-1", &self.own("VIRTUAL-1"));
        self.shows("VIRTUAL-2", &self.own("VIRTUAL-2"));
        wait_state(&mut self.c, Duration::from_secs(5), |st| st["transitions"] == json!([]));
    }

    /// `conn` comes to show the file `path`, and it plays.
    fn shows(&mut self, conn: &str, path: &str) -> Value {
        wait_state(&mut self.c, Duration::from_secs(10), |st| {
            let node = &st["graph"][content(st, conn)];
            path_on(st, conn) == path && node["ready"] == json!(true) && node["paused"] == json!(false)
        })
    }

    /// Both go, in that order. Only the last one's wallpaper keeps its decoder or worker, paused.
    fn gone(&mut self, order: [&str; 2]) {
        for conn in order {
            unplug(&mut self.c, conn);
        }
        let last = self.own(order[1]);
        let scenes = usize::from(last == self.scene);
        let st = wait_state(&mut self.c, Duration::from_secs(8), |st| {
            sources(st).len() == 1 && st["workers"].as_array().unwrap().len() == scenes
        });
        assert_eq!(sources(&st)[0].1["path"], json!(last), "{st}");
    }

    /// The restarted headless outputs report no monitor: the same ones as these from now on.
    fn same_after_a_restart(&mut self) {
        for conn in ["VIRTUAL-1", "VIRTUAL-2"] {
            unplug(&mut self.c, conn);
            plug(&mut self.c, conn, "");
        }
        self.each_own();
    }

    fn restart(&mut self) {
        self.sup.crash(libc::SIGSEGV);
        self.c = self.sup.client();
    }

    /// Quits, and starts a new one (`extra`) on the snapshot it left, as `change` makes it.
    fn start_again(&mut self, extra: &[&str], change: impl FnOnce(&mut Value)) {
        self.c.ok("quit", json!({}));
        assert!(self.sup.wait_exit(Duration::from_secs(20)).is_some(), "it never quit");
        let mut sn = self.sup.snapshot().expect("a snapshot");
        change(&mut sn);
        let root = new_root();
        std::fs::create_dir_all(state_dir(&root)).unwrap();
        std::fs::write(state_dir(&root).join("snapshot.json"), serde_json::to_vec(&sn).unwrap()).unwrap();
        let program = state_dir(&self.sup.root).join("program.json");
        if program.exists() {
            std::fs::copy(program, state_dir(&root).join("program.json")).unwrap();
        }
        let env = [("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", "1")];
        let serial = self.sup._serial.take();
        self.sup = Sup::spawn_in(root, &[&["--restore"], extra].concat(), &env, serial, true);
        self.c = self.sup.client();
        assert!(self.c.logs("snapshot.invalid").is_empty(), "{:?}", self.c.logs("snapshot.invalid"));
    }
}

const BOTH: [[&str; 2]; 2] = [["VIRTUAL-1", "VIRTUAL-2"], ["VIRTUAL-2", "VIRTUAL-1"]];

/// Two screens with a wallpaper of their own each go to sleep and wake, with no app to put anything back:
/// each has its own again, whichever went or came back first, and nothing plays for one still gone.
#[test]
fn two_screens_each_get_their_own_wallpaper_back() {
    let Some(mut t) = Two::start() else { return };
    for gone in BOTH {
        for back in BOTH {
            t.gone(gone);
            for conn in back {
                plug(&mut t.c, conn, "X1");
                let st = t.shows(conn, &t.own(conn));
                let first = back[0];
                assert_eq!(path_on(&st, first), t.own(first), "{gone:?} gone, {back:?} back: {st}");
            }
            let st = t.c.state();
            assert_eq!((sources(&st).len(), &st["parked"]), (2, &Value::Null), "{st}");
        }
    }
}

/// The wallpaper kept for a screen is that monitor's: another one on its connector shows what All shows, and
/// with nothing of All's there what the other screen showed.
#[test]
fn a_wallpaper_kept_for_a_screen_needs_the_same_monitor() {
    let Some(mut t) = Two::start() else { return };
    t.gone(["VIRTUAL-1", "VIRTUAL-2"]);
    plug(&mut t.c, "VIRTUAL-1", "Y2");
    t.shows("VIRTUAL-1", &t.own("VIRTUAL-2"));
    plug(&mut t.c, "VIRTUAL-2", "X1");
    t.shows("VIRTUAL-2", &t.own("VIRTUAL-2"));
    unplug(&mut t.c, "VIRTUAL-1");
    plug(&mut t.c, "VIRTUAL-1", "X1");
    t.each_own();
    t.gone(["VIRTUAL-2", "VIRTUAL-1"]);
    plug(&mut t.c, "VIRTUAL-1", "X1");
    t.shows("VIRTUAL-1", &t.own("VIRTUAL-1"));
    plug(&mut t.c, "VIRTUAL-2", "Y2");
    t.shows("VIRTUAL-2", &t.own("VIRTUAL-1"));
    unplug(&mut t.c, "VIRTUAL-2");
    plug(&mut t.c, "VIRTUAL-2", "X1");
    t.shows("VIRTUAL-2", &t.own("VIRTUAL-2"));
    // one whose file was deleted meanwhile leaves no blank screen either
    let gone = t.sup.root.join("deleted.mp4");
    std::fs::copy(&t.clip, &gone).unwrap();
    switch_to(&mut t.c, "outs:all", json!({"path": s(&gone), "loop": true}));
    t.shows("VIRTUAL-1", s(&gone));
    t.c.ok("set", json!({"path": "out:VIRTUAL-2.group", "value": "s1"}));
    switch_to(&mut t.c, "outs:s1", json!({"kind": "scene", "path": t.scene}));
    t.shows("VIRTUAL-2", &t.own("VIRTUAL-2"));
    t.gone(["VIRTUAL-1", "VIRTUAL-2"]);
    std::fs::remove_file(&gone).unwrap();
    plug(&mut t.c, "VIRTUAL-1", "X1");
    t.shows("VIRTUAL-1", &t.own("VIRTUAL-2"));
}

/// Another monitor on a connector at a restart (Y2 where X1 was), a quit or a crash before it: it shows what All shows
/// in All's fit, never the wallpaper, group or fit of the one before it. That one has its own back once it is there, on
/// its connector or another, a scene or a video, after another restart too.
#[test]
fn another_monitor_at_a_restart_is_a_screen_of_its_own() {
    const X: &str = "320x180@60:Acme:X1";
    const Y: &str = "320x180@60:Acme:Y2";
    const Z: &str = "320x180@60:Acme:Z3";
    let fit = |t: &mut Two, conn: &str| t.c.get(&format!("lay:{conn}:main.fit"));
    let group = |t: &mut Two, conn: &str| t.c.get(&format!("out:{conn}.group"));
    for back_on in ["VIRTUAL-2", "VIRTUAL-3"] {
        let Some(mut t) = Two::start() else { return };
        unplug(&mut t.c, "VIRTUAL-1");
        plug(&mut t.c, "VIRTUAL-1", "Z3");
        t.each_own();
        t.c.ok("set", json!({"path": "lay:VIRTUAL-1:main.fit", "value": "fit"}));
        t.c.ok("set", json!({"path": "lay:VIRTUAL-2:main.fit", "value": "stretch"}));
        // the own screen's monitor is another one
        t.start_again(&["--outputs", &format!("{Z},{Y}")], |_| {});
        let st = t.shows("VIRTUAL-2", &t.own("VIRTUAL-1"));
        assert_eq!(content(&st, "VIRTUAL-1"), content(&st, "VIRTUAL-2"), "one picture, one source: {st}");
        assert_eq!((fit(&mut t, "VIRTUAL-2"), group(&mut t, "VIRTUAL-2")), (json!("fit"), json!("all")));
        // …through another restart, which keeps what the first one left
        t.start_again(&["--outputs", &format!("{Z},{Y}")], |_| {});
        t.shows("VIRTUAL-2", &t.own("VIRTUAL-1"));
        if back_on == "VIRTUAL-2" {
            unplug(&mut t.c, "VIRTUAL-2");
        }
        plug(&mut t.c, back_on, "X1");
        t.shows(back_on, &t.own("VIRTUAL-2"));
        assert_eq!((fit(&mut t, back_on), group(&mut t, back_on)), (json!("stretch"), json!("s1")));
        // …or there at a restart, on a connector it never was on
        t.start_again(&["--outputs", &format!("{Y},{Z},{X}")], |_| {});
        t.shows("VIRTUAL-3", &t.own("VIRTUAL-2"));
        t.shows("VIRTUAL-2", &t.own("VIRTUAL-1"));
        t.shows("VIRTUAL-1", &t.own("VIRTUAL-1"));
    }
    // the only monitor, All's or with its own wallpaper: another one in its place isn't blank, and a pause holds
    for group in ["all", "s9"] {
        let Some(mut t) = Two::start() else { return };
        unplug(&mut t.c, "VIRTUAL-2");
        t.c.ok("set", json!({"path": "out:VIRTUAL-1.group", "value": group}));
        switch_to(&mut t.c, &format!("outs:{group}"), json!({"kind": "scene", "path": t.scene}));
        t.shows("VIRTUAL-1", &t.own("VIRTUAL-2"));
        t.c.ok("set", json!({"path": "player.paused", "value": true}));
        t.start_again(&["--outputs", Y], |_| {});
        let scene = t.scene.clone();
        wait_state(&mut t.c, Duration::from_secs(10), |st| {
            path_on(st, "VIRTUAL-1") == scene && st["graph"][content(st, "VIRTUAL-1")]["ready"] == json!(true)
        });
        assert_eq!((t.c.get("out:VIRTUAL-1.group"), t.c.get("player.paused")), (json!("all"), json!(true)), "{group}");
    }
}

/// A monitor that doesn't name itself on a connector at a restart goes on with what was there.
#[test]
fn a_monitor_without_a_name_at_a_restart_goes_on() {
    let Some(mut t) = Two::start() else { return };
    t.start_again(&["--outputs", "320x180@60,320x180@60:Acme:X1"], |_| {});
    for conn in ["VIRTUAL-1", "VIRTUAL-2"] {
        t.shows(conn, &t.own(conn));
    }
}

/// A stop, or a new wallpaper for the screen or for every screen, while both are gone: the one kept from
/// before never comes back. One for the other screen leaves it alone.
#[test]
fn a_wallpaper_kept_for_a_screen_goes_with_a_stop_or_a_new_one() {
    let Some(mut t) = Two::start() else { return };
    let new = prog_clip("two_new", 10.0);
    for on in ["stop", "out:*", "outs:s1", "out:VIRTUAL-2", "outs:all"] {
        t.gone(["VIRTUAL-2", "VIRTUAL-1"]);
        if on == "stop" {
            t.c.ok("stop", json!({}));
        } else {
            switch_to(&mut t.c, on, json!({"path": new, "loop": true}));
        }
        let (all, own) = match on {
            "stop" => (String::new(), String::new()),
            "out:*" => (new.clone(), new.clone()),
            "outs:all" => (new.clone(), t.own("VIRTUAL-2")),
            _ => (t.own("VIRTUAL-1"), new.clone()),
        };
        for (conn, want) in [("VIRTUAL-1", &all), ("VIRTUAL-2", &own)] {
            plug(&mut t.c, conn, "X1");
            if want.is_empty() {
                std::thread::sleep(Duration::from_millis(500));
                let st = t.c.state();
                assert_eq!((sources(&st).len(), path_on(&st, conn)), (0, String::new()), "{on}: {st}");
            } else {
                println!("{on}: {conn}");
                t.shows(conn, want);
            }
        }
        t.each_own();
    }
}

/// The same, chosen while only one of the two was back: the other one comes back with the new one, never with
/// its old one, whichever screen that is and whether the one that got it is still there or gone again.
#[test]
fn a_wallpaper_chosen_with_one_screen_back_wins_over_the_kept_one() {
    let Some(mut t) = Two::start() else { return };
    let new = prog_clip("two_new", 10.0);
    let group = |t: &mut Two, conn: &str, g: &str| {
        t.c.ok("set", json!({"path": format!("out:{conn}.group"), "value": g}));
    };
    for [back, late] in BOTH {
        for shared in [false, true] {
            for gone_again in [false, true] {
                // one wallpaper for both (All's), or each its own and the new one for every screen
                group(&mut t, "VIRTUAL-2", if shared { "all" } else { "s1" });
                if shared {
                    switch_to(&mut t.c, "outs:all", json!({"path": t.clip, "loop": true}));
                    t.shows("VIRTUAL-1", &t.own("VIRTUAL-1"));
                    t.shows("VIRTUAL-2", &t.own("VIRTUAL-1"));
                } else {
                    t.each_own();
                }
                unplug(&mut t.c, late);
                unplug(&mut t.c, back);
                plug(&mut t.c, back, "X1");
                let old = if shared { t.own("VIRTUAL-1") } else { t.own(back) };
                t.shows(back, &old);
                // as the app applies on All: the screens that are there follow it first
                group(&mut t, back, "all");
                switch_to(&mut t.c, if shared { "outs:all" } else { "out:*" }, json!({"path": new, "loop": true}));
                t.shows(back, &new);
                if gone_again {
                    unplug(&mut t.c, back);
                }
                println!("{back} back first, one for both: {shared}, gone again: {gone_again}");
                plug(&mut t.c, late, "X1");
                t.shows(late, &new);
                if gone_again {
                    plug(&mut t.c, back, "X1");
                    t.shows(back, &new);
                }
            }
        }
    }
}

/// The player restarts while both are gone, and both are there again: each has its own.
#[test]
fn a_restart_while_both_screens_are_gone_keeps_both_wallpapers() {
    let Some(mut t) = Two::start() else { return };
    for gone in BOTH {
        t.same_after_a_restart();
        t.gone(gone);
        let last = t.own(gone[1]);
        t.sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
            let pk = sn["parked"]["id"].as_str().unwrap_or("");
            sn["outputs"] == json!({}) && sn["sources"][pk]["path"] == json!(last)
        });
        t.restart();
        for conn in gone {
            let st = t.shows(conn, &t.own(conn));
            assert_eq!(st["parked"], Value::Null, "{st}");
        }
    }
}

/// Two screens there when the player crashed and missing when it restarts: neither's wallpaper is lost,
/// and only one is kept open.
#[test]
fn two_screens_missing_at_a_restart_each_get_their_own_back() {
    let Some(mut t) = Two::start() else { return };
    for conn in ["VIRTUAL-3", "VIRTUAL-4"] {
        plug(&mut t.c, conn, "X1");
        t.c.ok("set", json!({"path": format!("out:{conn}.group"), "value": conn}));
    }
    let (three, four) = (prog_clip("two_three", 10.0), prog_clip("two_four", 10.0));
    for (conn, path) in [("VIRTUAL-3", &three), ("VIRTUAL-4", &four)] {
        switch_to(&mut t.c, &format!("outs:{conn}"), json!({"path": path, "loop": true}));
        t.shows(conn, path);
    }
    t.sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
        snap_has_path(sn, &three) && snap_has_path(sn, &four) && sn["outputs"].as_object().unwrap().len() == 4
    });
    t.restart();
    let st = t.c.state();
    let open = sources(&st).iter().filter(|(_, n)| n["path"] == three.as_str() || n["path"] == four.as_str()).count();
    assert!(open <= 1, "{st}");
    for (conn, path) in [("VIRTUAL-4", &four), ("VIRTUAL-3", &three)] {
        plug(&mut t.c, conn, "X1");
        t.shows(conn, path);
    }
}

/// Both missing at one restart, which keeps the first one's wallpaper open, and both there at the next: the
/// open one is still only that screen's, and All's screen has its own.
#[test]
fn two_screens_missing_at_a_restart_and_back_at_the_next_each_have_their_own() {
    let Some(mut t) = Two::start() else { return };
    t.same_after_a_restart();
    t.c.ok("set", json!({"path": "out:VIRTUAL-1.group", "value": "s2"}));
    let (three, four) = (prog_clip("two_three", 10.0), prog_clip("two_four", 10.0));
    for (conn, group, path) in [("VIRTUAL-3", "s3", &three), ("VIRTUAL-4", "all", &four)] {
        plug(&mut t.c, conn, "");
        t.c.ok("set", json!({"path": format!("out:{conn}.group"), "value": group}));
        switch_to(&mut t.c, &format!("outs:{group}"), json!({"path": path, "loop": true}));
        t.shows(conn, path);
    }
    t.start_again(&[], |_| {});
    t.start_again(&["--outputs", "320x180@60,320x180@60,320x180@60,320x180@60"], |sn| {
        assert_eq!(sn["parked"]["connector"], "VIRTUAL-3", "proves nothing: {}", sn["parked"]);
    });
    t.shows("VIRTUAL-3", &three);
    t.shows("VIRTUAL-4", &four);
}

/// The only screen there at a restart, its file deleted meanwhile, shows the other one's wallpaper rather than
/// nothing; with a playlist on it, the playlist's next item and never that one in between.
#[test]
fn a_lone_screen_whose_file_is_gone_shows_the_parked_wallpaper_or_its_playlists_next() {
    for playlist in [false, true] {
        let Some(mut t) = Two::start() else { return };
        let (gone, next) = (t.sup.root.join("deleted.mp4"), prog_clip("two_b", 20.0));
        std::fs::copy(&t.clip, &gone).unwrap();
        if playlist {
            let props = json!({"mode": "timer", "interval_ms": 600_000, "outputs": "outs:all"});
            create_program(&mut t.c, &[s(&gone), &next], props);
            t.c.ok("program.play", json!({"id": "prog:main"}));
        } else {
            switch_to(&mut t.c, "outs:all", json!({"path": s(&gone), "loop": true}));
        }
        t.shows("VIRTUAL-1", s(&gone));
        wait_state(&mut t.c, Duration::from_secs(5), |st| st["transitions"] == json!([]));
        std::fs::remove_file(&gone).unwrap();
        let scene = t.scene.clone();
        t.start_again(&["--outputs", "320x180@60"], |_| {});
        if !playlist {
            t.shows("VIRTUAL-1", &scene);
            continue;
        }
        wait_state(&mut t.c, Duration::from_secs(20), |st| {
            assert_ne!(path_on(st, "VIRTUAL-1"), scene, "the other screen's in between: {st}");
            path_on(st, "VIRTUAL-1") == next
        });
        assert_eq!(t.c.logs("snapshot.pending_failed").len(), 1, "it never failed: proves nothing");
    }
}

/// A snapshot from a player that kept no wallpaper for a gone screen loads as it did: the parked one shows.
#[test]
fn a_snapshot_without_a_kept_wallpaper_still_restores() {
    let Some(mut t) = Two::start() else { return };
    t.gone(["VIRTUAL-1", "VIRTUAL-2"]);
    t.sup.wait_snapshot(SNAPSHOT_WAIT, |sn| sn["outputs"] == json!({}) && sn["parked"]["id"].is_string());
    t.start_again(&[], |sn| {
        for kept in sn["output_props"].as_object_mut().unwrap().values_mut() {
            let kept = kept.as_object_mut().unwrap();
            kept.remove("shown");
            kept.extend([("make".into(), json!("")), ("model".into(), json!(""))]);
        }
    });
    t.shows("VIRTUAL-2", &t.own("VIRTUAL-2"));
    t.shows("VIRTUAL-1", &t.own("VIRTUAL-2"));
}

/// All's playlist, whose screen is gone too, never takes the place of the wallpaper kept for the other one.
#[test]
fn a_playlist_leaves_the_other_screens_wallpaper_alone() {
    let Some(mut t) = Two::start() else { return };
    let items = [prog_clip("two_a", 20.0), prog_clip("two_b", 20.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    let props = json!({"mode": "timer", "interval_ms": 1500, "outputs": "outs:all", "while_parked": "rotate"});
    create_program(&mut t.c, &items, props);
    t.c.ok("program.play", json!({"id": "prog:main"}));
    t.shows("VIRTUAL-1", items[0]);
    for conn in ["VIRTUAL-1", "VIRTUAL-2"] {
        unplug(&mut t.c, conn);
    }
    std::thread::sleep(Duration::from_secs(4)); // more than two of its intervals
    let st = t.c.state();
    let parked = st["parked"].as_str().unwrap_or("");
    assert_eq!(st["graph"][parked]["path"], json!(t.scene), "{st}");
}

/// A playlist on every output (`out:*`) that only moves on chooses nothing new: a screen gone meanwhile keeps its
/// own wallpaper and its group. Started while that screen is gone, it is the newer choice.
#[test]
fn a_playlist_moving_on_leaves_a_gone_screens_wallpaper_alone() {
    let Some(mut t) = Two::start() else { return };
    let items = [prog_clip("two_a", 20.0), prog_clip("two_b", 20.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    create_program(&mut t.c, &items, json!({"mode": "timer", "interval_ms": 600_000, "outputs": "out:*"}));
    t.c.ok("program.play", json!({"id": "prog:main"}));
    t.shows("VIRTUAL-1", items[0]);
    switch_to(&mut t.c, "outs:s1", json!({"kind": "scene", "path": t.scene}));
    t.shows("VIRTUAL-2", &t.own("VIRTUAL-2"));
    unplug(&mut t.c, "VIRTUAL-2");
    t.c.ok("set", json!({"path": "prog:main.interval_ms", "value": 500}));
    t.shows("VIRTUAL-1", items[1]);
    t.c.ok("set", json!({"path": "prog:main.interval_ms", "value": 600_000}));
    plug(&mut t.c, "VIRTUAL-2", "X1");
    t.shows("VIRTUAL-2", &t.own("VIRTUAL-2"));
    assert_eq!(t.c.get("out:VIRTUAL-2.group"), json!("s1"));
    unplug(&mut t.c, "VIRTUAL-2");
    t.c.ok("program.play", json!({"id": "prog:main", "index": 0}));
    t.shows("VIRTUAL-1", items[0]);
    plug(&mut t.c, "VIRTUAL-2", "X1");
    t.shows("VIRTUAL-2", items[0]);
}

/// The player restarts with the playlist's screen and the other one still missing: the playlist goes on
/// once its screen is back, whichever of the two wallpapers the restarted player keeps open.
#[test]
fn a_playlist_missing_at_a_restart_goes_on_when_its_screen_is_back() {
    let Some(mut t) = Two::start() else { return };
    let items = [prog_clip("two_a", 20.0), prog_clip("two_b", 20.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    let single = prog_clip("two_three", 10.0);
    for (list, other) in [("VIRTUAL-3", "VIRTUAL-4"), ("VIRTUAL-4", "VIRTUAL-3")] {
        for conn in [list, other] {
            plug(&mut t.c, conn, "X1");
            t.c.ok("set", json!({"path": format!("out:{conn}.group"), "value": conn}));
        }
        switch_to(&mut t.c, &format!("outs:{other}"), json!({"path": single, "loop": true}));
        let props = json!({"mode": "timer", "interval_ms": 600_000, "outputs": format!("outs:{list}")});
        create_program(&mut t.c, &items, props);
        t.c.ok("program.play", json!({"id": "prog:main"}));
        t.shows(other, &single);
        t.shows(list, items[0]);
        t.sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
            // where each is too: the last round's snapshot has them the other way round
            let on = |conn: &str| &sn["sources"][sn["outputs"][conn]["content"].as_str().unwrap_or("")]["path"];
            snap_program(sn, items[0], 0.0) && on(list) == items[0] && on(other) == single.as_str()
        });
        t.restart();
        println!("the playlist on {list}");
        for conn in [other, list] {
            plug(&mut t.c, conn, "X1");
        }
        t.shows(other, &single);
        t.shows(list, items[0]);
        t.c.ok("set", json!({"path": "prog:main.interval_ms", "value": 500}));
        t.shows(list, items[1]);
        t.c.ok("destroy", json!({"id": "prog:main"}));
        for conn in [list, other] {
            unplug(&mut t.c, conn);
        }
    }
}

/// A playlist on one screen and a single wallpaper on the other: both come back, whichever went first,
/// a restart of the player in between or not, and the playlist goes on.
#[test]
fn a_playlist_and_a_wallpaper_each_come_back() {
    let Some(mut t) = Two::start() else { return };
    let items = [prog_clip("two_a", 20.0), prog_clip("two_b", 20.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    for conn in ["VIRTUAL-1", "VIRTUAL-2"] {
        unplug(&mut t.c, conn);
        plug(&mut t.c, conn, "");
    }
    t.c.ok("set", json!({"path": "out:VIRTUAL-2.group", "value": "s1"}));
    switch_to(&mut t.c, "outs:s1", json!({"kind": "scene", "path": t.scene}));
    let props = json!({"mode": "timer", "interval_ms": 600_000, "outputs": "outs:all", "while_parked": "hold"});
    create_program(&mut t.c, &items, props);
    t.c.ok("program.play", json!({"id": "prog:main"}));
    for restart in [false, true] {
        for gone in BOTH {
            t.shows("VIRTUAL-1", items[0]);
            t.shows("VIRTUAL-2", &t.own("VIRTUAL-2"));
            wait_state(&mut t.c, Duration::from_secs(5), |st| st["programs"][0]["phase"] == "playing");
            for conn in gone {
                unplug(&mut t.c, conn);
            }
            if restart {
                // this round's: the last one to go is the parked one
                let last = if gone[1] == "VIRTUAL-1" { items[0].to_string() } else { t.own("VIRTUAL-2") };
                t.sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
                    let pk = sn["parked"]["id"].as_str().unwrap_or("");
                    sn["outputs"] == json!({}) && sn["sources"][pk]["path"] == last.as_str()
                });
                t.restart();
            } else {
                for conn in gone {
                    plug(&mut t.c, conn, "");
                }
            }
            println!("{gone:?} gone, restart: {restart}");
            t.shows("VIRTUAL-1", items[0]);
            t.shows("VIRTUAL-2", &t.own("VIRTUAL-2"));
            wait_state(&mut t.c, Duration::from_secs(5), |st| st["programs"][0]["phase"] == "playing");
        }
    }
    t.c.ok("set", json!({"path": "prog:main.interval_ms", "value": 500}));
    t.shows("VIRTUAL-1", items[1]);
}

/// A mute while a screen is unplugged holds for the wallpaper it comes back with.
#[test]
fn a_wallpaper_kept_for_a_screen_comes_back_muted() {
    let Some(mut t) = Two::start() else { return };
    t.gone(["VIRTUAL-1", "VIRTUAL-2"]);
    let file = t.sup.root.join("config/liascape/user_mute.state");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "true").unwrap();
    plug(&mut t.c, "VIRTUAL-1", "X1");
    let st = t.shows("VIRTUAL-1", &t.own("VIRTUAL-1"));
    assert_eq!(st["graph"][content(&st, "VIRTUAL-1")]["gain"]["mute"], json!(-96.0), "{st}");
}

/// A scene shown when the compositor crashes is saved at its scene time
/// (`time_pos`, refreshed while it plays) and restored there by the restarted child, on a
/// fresh worker (the old one died with its compositor: PDEATHSIG).
#[test]
fn scene_snapshot_restores_at_position() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    let mut sup = Sup::spawn_in(
        new_root(),
        &[],
        &[("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", "1")],
        Some(serial),
        true,
    );
    let dir = common::synthetic_scene(
        "sup-scene",
        &liascape_player::scene::synthetic::SyntheticSpec::default(),
    );
    let mut c = sup.client();
    let id = c.create(json!({"kind": "scene", "path": s(&dir), "position": 3.0}));
    c.ok("set", json!({"path": "lay:*:main.content", "value": id}));
    wait_state(&mut c, Duration::from_secs(10), |st| {
        st["graph"][&id]["time_pos"].as_f64().unwrap_or(0.0) >= 4.5
    });
    let old_worker = c.state()["workers"][0]["pid"].as_u64().expect("a worker");
    // The periodic refresh (2 s while a scene plays) saved a position past the start.
    let snap = sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
        sn["sources"].as_object().is_some_and(|m| {
            m.values()
                .any(|s| s["path"] == s_json(&dir) && s["position"].as_f64().unwrap_or(0.0) >= 4.0)
        })
    });
    let saved = snap["sources"]
        .as_object()
        .unwrap()
        .values()
        .find(|s| s["path"] == s_json(&dir))
        .unwrap()
        .clone();
    assert_eq!(saved["kind"], json!("scene"), "{saved}");
    assert_eq!(saved["playing"], json!(true), "{saved}");
    let saved_pos = saved["position"].as_f64().unwrap();
    drop(c);
    let (_h, latency) = sup.crash(libc::SIGSEGV);
    println!("restart latency {latency:?}; saved scene position {saved_pos:.3}");
    let mut c = sup.client();
    let st = wait_state(&mut c, Duration::from_secs(10), |st| {
        sources(st).iter().any(|(id, n)| {
            n["path"] == s_json(&dir) && n["ready"] == json!(true) && content(st, "VIRTUAL-2") == *id
        })
    });
    let (nid, node) = sources(&st)
        .into_iter()
        .find(|(_, n)| n["path"] == s_json(&dir))
        .unwrap();
    assert_eq!(node["kind"], json!("scene"), "{node}");
    let pos = node["time_pos"].as_f64().unwrap();
    println!("restored {nid}: time_pos {pos:.3} (saved {saved_pos:.3})");
    assert!(
        (pos - saved_pos).abs() <= 2.0,
        "restored at {pos}, saved {saved_pos}"
    );
    for conn in ["VIRTUAL-1", "VIRTUAL-2"] {
        assert_eq!(content(&st, conn), nid, "{conn} shows the restored scene");
    }
    let w = &st["workers"][0];
    let new_worker = w["pid"].as_u64().expect("a new worker");
    assert_ne!(new_worker, old_worker);
    assert!(
        !alive(old_worker as u32),
        "the old worker died with its compositor"
    );
}

/// After a crash the screen that was heard is heard again and no other: its scene takes seconds to load
/// while the other screen's video is back at once, which stays silent meanwhile.
#[test]
fn a_restart_keeps_the_same_screen_heard() {
    use liascape_player::scene::synthetic::SyntheticSpec;
    let Some(mut sup) = sup_scenes(&[]) else {
        return;
    };
    let spec = |load_ms| SyntheticSpec {
        has_audio: true,
        load_ms,
        load_busy: true,
        ..Default::default()
    };
    let dir = common::synthetic_scene("sup-heard", &spec(0));
    let clip = ensure_clip(
        "sup_heard_10s",
        ClipSpec::Solid {
            rgb: [0, 0, 255],
            secs: 10.0,
            tone_hz: 440.0,
            tone_dbfs: -20.0,
        },
    );
    let mut c = sup.client();
    c.ok("set", json!({"path": "out:VIRTUAL-2.group", "value": "s2"}));
    c.ok(
        "set",
        json!({"path": "player.sound_from", "value":
            {"order": ["VIRTUAL-1", "VIRTUAL-2"], "screens": ["VIRTUAL-1", "VIRTUAL-2"]}}),
    );
    let a = c.create(json!({"kind": "scene", "path": s(&dir)}));
    let b = c.create(json!({"path": s(&clip), "loop": true}));
    c.show("lay:VIRTUAL-1:main", &a);
    c.show("lay:VIRTUAL-2:main", &b);
    let gain = |st: &Value, id: &str| st["graph"][id]["gain"]["heard"].as_f64().unwrap_or(0.0);
    wait_state(&mut c, Duration::from_secs(20), |st| {
        [&a, &b].iter().all(|id| st["graph"][*id]["ready"] == json!(true))
            && (gain(st, &a), gain(st, &b)) == (0.0, -96.0)
    });
    sup.wait_snapshot(SNAPSHOT_WAIT, |sn| snap_has_path(sn, s(&dir)) && snap_has_path(sn, s(&clip)));
    drop(c);
    common::synthetic_scene("sup-heard", &spec(3000));
    sup.crash(libc::SIGSEGV);
    let mut c = sup.client();
    let on2 = |st: &Value| content(st, "VIRTUAL-2");
    let st = wait_state(&mut c, Duration::from_secs(10), |st| {
        !on2(st).is_empty() && st["graph"][on2(st)]["ready"] == json!(true)
    });
    assert_eq!(content(&st, "VIRTUAL-1"), "", "the scene still loads, else this proves nothing: {st}");
    let st = wait_state(&mut c, Duration::from_secs(20), |st| {
        assert_eq!(gain(st, &on2(st)), -96.0, "VIRTUAL-2 is heard: {st}");
        !content(st, "VIRTUAL-1").is_empty()
    });
    for _ in 0..10 {
        let st = c.state();
        assert_eq!(gain(&st, &on2(&st)), -96.0, "VIRTUAL-2 is heard after it: {st}");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(gain(&st, &content(&st, "VIRTUAL-1")), 0.0, "{st}");
    assert_eq!(c.get("out:VIRTUAL-1.heard"), json!(true));
    assert_eq!(c.get("out:VIRTUAL-2.heard"), json!(false));
}

/// A preset's scene source (`path` = the preset's folder, `scene_dir` = its base scene) is
/// saved with both and restored after a supervised restart under the same `path`, still loading
/// the base scene: its picture on every output. Failure it catches: `scene_dir` left out of the
/// snapshot (the restored source loads the empty preset folder → an error, no picture).
#[test]
fn scene_dir_survives_a_restore() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    let mut sup = Sup::spawn_in(
        new_root(),
        &[],
        &[("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", "1")],
        Some(serial),
        true,
    );
    let base = common::synthetic_scene(
        "sup-sdir-base",
        &liascape_player::scene::synthetic::SyntheticSpec {
            pattern: liascape_player::scene::synthetic::Pattern::Solid,
            rgb: [0, 0, 255],
            ..Default::default()
        },
    );
    let preset = sup.root.join("presets/900000301");
    std::fs::create_dir_all(&preset).unwrap();
    let mut c = sup.client();
    let id = c.create(json!({"kind": "scene", "path": s(&preset), "scene_dir": s(&base)}));
    c.ok("set", json!({"path": "lay:*:main.content", "value": id}));
    wait_state(&mut c, Duration::from_secs(10), |st| {
        st["graph"][&id]["ready"] == json!(true)
    });
    let snap = sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
        sn["sources"]
            .as_object()
            .is_some_and(|m| m.values().any(|s| s["path"] == s_json(&preset)))
    });
    let saved = snap["sources"]
        .as_object()
        .unwrap()
        .values()
        .find(|s| s["path"] == s_json(&preset))
        .unwrap()
        .clone();
    assert_eq!(saved["props"]["scene_dir"], s_json(&base), "{saved}");
    drop(c);
    let (_h, latency) = sup.crash(libc::SIGSEGV);
    println!("restart latency {latency:?}");
    let mut c = sup.client();
    let st = wait_state(&mut c, Duration::from_secs(10), |st| {
        sources(st).iter().any(|(id, n)| {
            n["path"] == s_json(&preset)
                && n["ready"] == json!(true)
                && content(st, "VIRTUAL-2") == *id
        })
    });
    let (nid, node) = sources(&st)
        .into_iter()
        .find(|(_, n)| n["path"] == s_json(&preset))
        .unwrap();
    assert_eq!(node["scene_dir"], s_json(&base), "{node}");
    for conn in ["VIRTUAL-1", "VIRTUAL-2"] {
        assert_eq!(content(&st, conn), nid, "{conn} shows the restored preset");
    }
    let shot = sup.root.join("sdir-restored.png");
    let t = Instant::now();
    loop {
        c.ok("capture", json!({"target": "out:VIRTUAL-1", "path": s(&shot)}));
        let px = png_rgb(&shot, 320, 180);
        if px[0] <= 3 && px[1] <= 3 && px[2] >= 252 {
            break;
        }
        assert!(
            t.elapsed() < Duration::from_secs(5),
            "the restored preset shows {px:?}, not its base scene"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The fake VRAM sampler's next reading (`LIASCAPE_PLAYER_VRAM_PROBE=fake:<file>`): an 8 GiB card
/// with `free` MiB free, written via a rename (a sample never reads half a file).
fn write_vram(file: &Path, free: f64) {
    write_vram_procs(file, free, &[]);
}

/// `write_vram` with per-process use (pid, MiB): what our own processes hold.
fn write_vram_procs(file: &Path, free: f64, procs: &[(u64, f64)]) {
    let procs: serde_json::Map<String, Value> =
        procs.iter().map(|(p, m)| (p.to_string(), json!(m))).collect();
    let tmp = file.with_extension("tmp");
    std::fs::write(&tmp, json!({"total_mib": 8192, "free_mib": free, "procs": procs}).to_string())
        .unwrap();
    std::fs::rename(&tmp, file).unwrap();
}

/// `hello` until `pred` holds (≤ `within`), the last answer in the failure.
fn wait_hello(sup: &Sup, within: Duration, what: &str, pred: impl Fn(&Value) -> bool) -> Value {
    let t = Instant::now();
    let mut last = Value::Null;
    loop {
        if let Some(h) = sup.hello() {
            if pred(&h) {
                return h;
            }
            last = h;
        }
        assert!(t.elapsed() < within, "{what}: never within {within:?}; last hello {last}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `logs` until `n` events of `kind` are in the player's ring (≤ 10 s).
fn wait_log(c: &mut Client, kind: &str, n: usize, what: &str) {
    let t = Instant::now();
    while c.logs(kind).len() < n {
        assert!(t.elapsed() < Duration::from_secs(10), "{what}: no {kind}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The running scene worker's pid (`probe workers`), once it has one.
fn worker_pid(c: &mut Client) -> u64 {
    let t = Instant::now();
    loop {
        let w = c.ok("probe", json!({"name": "workers"}));
        if let Some(p) = w["workers"][0]["pid"].as_u64().filter(|p| *p != 0) {
            return p;
        }
        assert!(t.elapsed() < Duration::from_secs(10), "no scene worker: {w}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The low-VRAM rule across a player restart: nothing of it is saved, so the restarted player
/// judges memory afresh. (a) A crash while the hold holds (`stop` mode), memory still low: the
/// new player holds again. (b) A crash while `switch` mode's lighter item plays (its note in
/// `hello.vram_switch`), memory free enough: the new player restores the lighter item and
/// keeps no note (`vram_switch` null, so the backend's hello on the restart clears the
/// now-playing line's notice) and no hold.
#[test]
fn low_vram_hold_and_switch_note_across_a_restart() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    let root = new_root();
    let file = root.join("vram.json");
    write_vram(&file, 6000.0);
    let probe = format!("fake:{}", file.display());
    let mut sup = Sup::spawn_in(
        root,
        &[],
        &[
            ("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", "1"),
            ("LIASCAPE_PLAYER_VRAM_PROBE", &probe),
            ("LIASCAPE_PLAYER_VRAM_TIMING", "50,300,600,200,1000,1500"),
        ],
        Some(serial),
        true,
    );
    use liascape_player::scene::synthetic::SyntheticSpec;
    let scene = common::synthetic_scene("sup-vram-restart", &SyntheticSpec::default());
    let (scene, pic) = (s(&scene).to_string(), s(&common::solid_png("sup_vram_restart", [255, 0, 0])).to_string());
    let mut c = sup.client();
    c.ok(
        "create",
        json!({"kind": "program", "id": "prog:main", "props": {
            "items": [{"path": scene, "props": {"kind": "scene"}}, {"path": pic}],
            "seed": 1, "mode": "timer", "interval_ms": 60000,
        }}),
    );
    c.ok("program.play", json!({"id": "prog:main", "from": "index", "index": 0}));
    let pid = worker_pid(&mut c);
    sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
        snap_has_path(sn, &scene) && sn["programs"].as_array().is_some_and(|p| !p.is_empty())
    });

    // (a) held (`stop`, the default), then the crash with memory still low
    write_vram_procs(&file, 300.0, &[(pid, 3600.0)]);
    wait_hello(&sup, Duration::from_secs(5), "the hold", |h| !h["vram_hold"].is_null());
    drop(c);
    sup.crash(libc::SIGSEGV);
    let mut c = sup.client();
    let h = wait_hello(&sup, Duration::from_secs(10), "the hold again after the restart", |h| {
        !h["vram_hold"].is_null()
    });
    assert_eq!(h["pid"].as_u64(), Some(sup.pid as u64), "held by the restarted player: {h}");
    wait_log(&mut c, "vram.held", 1, "the restarted player saying it holds");

    // free again → it lets go; then `switch` mode puts the picture in the scene's place
    write_vram(&file, 6000.0);
    wait_hello(&sup, Duration::from_secs(10), "the release", |h| h["vram_hold"].is_null());
    c.ok("set", json!({"path": "player.vram_low_mode", "value": "switch"}));
    let pid = worker_pid(&mut c);
    write_vram_procs(&file, 300.0, &[(pid, 3600.0)]);
    // this player's second stop (its first was the hold after the restart)
    wait_log(&mut c, "vram.stopped", 2, "the stop under low VRAM");
    write_vram(&file, 1500.0);
    let h = wait_hello(&sup, Duration::from_secs(10), "the lighter item's note", |h| {
        h["vram_switch"]["to"] == json!(pic) && h["vram_hold"].is_null()
    });
    assert_eq!(h["vram_switch"]["from"], json!(scene), "{h}");
    sup.wait_snapshot(SNAPSHOT_WAIT, |sn| snap_has_path(sn, &pic) && !snap_has_path(sn, &scene));

    // (b) the crash while the note shows, memory not low (1500 of 8192 free)
    drop(c);
    let (h, _) = sup.crash(libc::SIGSEGV);
    assert_eq!((&h["vram_switch"], &h["vram_hold"]), (&Value::Null, &Value::Null), "no note over a restart: {h}");
    let mut c = sup.client();
    // past the enter hold and switch_after: still no hold, no note, the picture plays on
    std::thread::sleep(Duration::from_millis(2000));
    let h = sup.hello().expect("hello");
    assert_eq!((&h["vram_switch"], &h["vram_hold"]), (&Value::Null, &Value::Null), "{h}");
    assert!(c.logs("vram.").is_empty(), "the restarted player's rule stayed quiet: {:?}", c.logs("vram."));
    let st = c.state();
    assert!(
        ["VIRTUAL-1", "VIRTUAL-2"].iter().all(|o| {
            let id = content(&st, o);
            !id.is_empty() && st["graph"][&id]["path"] == json!(pic)
        }),
        "the lighter item restored: {st}"
    );
}

/// A low-VRAM hold that engages while a restored layer waits for its scene keeps the wait
/// alive (its time doesn't count toward the wait's timeout, shortened here to 1.5 s): the layer
/// stays empty through the hold and fills once the hold releases and the scene's first frame
/// comes.
#[test]
fn restore_wait_survives_a_low_vram_hold() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    let root = new_root();
    let file = root.join("vram.json");
    write_vram(&file, 6000.0);
    let probe = format!("fake:{}", file.display());
    let mut sup = Sup::spawn_in(
        root,
        &[],
        &[
            ("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", "1"),
            ("LIASCAPE_PLAYER_VRAM_PROBE", &probe),
            ("LIASCAPE_PLAYER_VRAM_TIMING", "50,300,600,200,1000"),
            ("LIASCAPE_PLAYER_TEST_PENDING_TIMEOUT_MS", "1500"),
        ],
        Some(serial),
        true,
    );
    use liascape_player::scene::synthetic::SyntheticSpec;
    let dir = common::synthetic_scene("sup-restore-vram", &SyntheticSpec::default());
    let mut c = sup.client();
    let id = c.create(json!({"kind": "scene", "path": s(&dir)}));
    c.ok("set", json!({"path": "lay:*:main.content", "value": id}));
    wait_state(&mut c, Duration::from_secs(10), |st| {
        st["graph"][&id]["ready"] == json!(true)
    });
    sup.wait_snapshot(SNAPSHOT_WAIT, |sn| snap_has_path(sn, s(&dir)));
    drop(c);
    // The restarted player's load is slow, and VRAM is low from its start.
    common::synthetic_scene(
        "sup-restore-vram",
        &SyntheticSpec {
            load_ms: 2000,
            ..Default::default()
        },
    );
    write_vram(&file, 300.0);
    sup.crash(libc::SIGSEGV);
    let mut c = sup.client();
    let st = wait_state(&mut c, Duration::from_secs(10), |st| !st["vram_hold"].is_null());
    let (nid, _) = sources(&st)
        .into_iter()
        .find(|(_, n)| n["path"] == s_json(&dir))
        .expect("the restored scene");
    let pending = |st: &Value| {
        st["outputs"]
            .as_array()
            .unwrap()
            .iter()
            .all(|o| o["pending"] == json!(nid))
    };
    assert!(pending(&st), "it waits through the hold: {st}");
    // Past the wait's timeout and the scene's load: still waiting, nothing shown.
    std::thread::sleep(Duration::from_millis(3000));
    let st = c.state();
    assert!(pending(&st), "still waiting: {st}");
    assert_eq!(content(&st, "VIRTUAL-1"), "", "{st}");
    assert!(c.logs("snapshot.pending_timeout").is_empty(), "the hold's time counted");
    write_vram(&file, 6000.0);
    let st = wait_state(&mut c, Duration::from_secs(20), |st| {
        st["vram_hold"].is_null()
            && st["graph"][&nid]["ready"] == json!(true)
            && ["VIRTUAL-1", "VIRTUAL-2"].iter().all(|o| content(st, o) == nid)
    });
    assert!(
        st["outputs"].as_array().unwrap().iter().all(|o| o["pending"].is_null()),
        "{st}"
    );
}

fn s_json(p: &Path) -> Value {
    json!(s(p))
}

fn png_rgb(path: &Path, x: u32, y: u32) -> [u8; 3] {
    let dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()));
    let mut rd = dec.read_info().unwrap();
    let mut buf = vec![0; rd.output_buffer_size().unwrap()];
    let info = rd.next_frame(&mut buf).unwrap();
    let i = ((y * info.width + x) * 4) as usize;
    [buf[i], buf[i + 1], buf[i + 2]]
}

/// A broken scene (its every worker crashed before a first frame: past the
/// restart budget, showing its preview) is saved `broken: true`, and the restarted compositor
/// restores it as its preview — `broken` again, **no worker** (none spawned for it), the
/// preview on every output — instead of crash-looping a fresh worker through a new budget.
#[test]
fn broken_scene_restores_as_preview() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    let mut sup = Sup::spawn_in(
        new_root(),
        &[],
        &[("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", "1")],
        Some(serial),
        true,
    );
    let png = common::solid_png("sup-t10-preview", [0, 255, 0]);
    let dir = common::synthetic_scene(
        "sup-t10-broken",
        &liascape_player::scene::synthetic::SyntheticSpec {
            crash_after_ms: Some(0),
            ..Default::default()
        },
    );
    let mut c = sup.client();
    let id = c.create(json!({"kind": "scene", "path": s(&dir), "preview": s(&png)}));
    c.ok("set", json!({"path": "lay:*:main.content", "value": id}));
    wait_state(&mut c, Duration::from_secs(20), |st| {
        st["graph"][&id]["broken"] == json!(true)
    });
    let snap = sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
        sn["sources"]
            .as_object()
            .is_some_and(|m| m.values().any(|s| s["path"] == s_json(&dir) && s["broken"] == true))
    });
    let saved = snap["sources"]
        .as_object()
        .unwrap()
        .values()
        .find(|s| s["path"] == s_json(&dir))
        .unwrap()
        .clone();
    assert_eq!(saved["kind"], json!("scene"), "{saved}");
    assert_eq!(saved["props"]["preview"], s_json(&png), "{saved}");
    drop(c);
    let (_h, latency) = sup.crash(libc::SIGSEGV);
    println!("restart latency {latency:?}");
    let mut c = sup.client();
    let st = wait_state(&mut c, Duration::from_secs(10), |st| {
        sources(st).iter().any(|(_, n)| n["path"] == s_json(&dir))
    });
    let (nid, node) = sources(&st)
        .into_iter()
        .find(|(_, n)| n["path"] == s_json(&dir))
        .unwrap();
    assert_eq!(node["kind"], json!("scene"), "{node}");
    assert_eq!(node["broken"], json!(true), "restored broken: {node}");
    for conn in ["VIRTUAL-1", "VIRTUAL-2"] {
        assert_eq!(content(&st, conn), nid, "{conn} shows the restored scene");
    }
    // The preview shows (the image opens on the restored source).
    let shot = sup.root.join("t10-restored.png");
    let t = Instant::now();
    loop {
        c.ok("capture", json!({"target": "out:VIRTUAL-1", "path": s(&shot)}));
        let px = png_rgb(&shot, 320, 180);
        if px[0] <= 3 && px[1] >= 252 && px[2] <= 3 {
            break;
        }
        assert!(
            t.elapsed() < Duration::from_secs(5),
            "the restored broken scene shows {px:?}, not its preview"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    std::thread::sleep(Duration::from_millis(500));
    let st = c.state();
    let w = st["workers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"] == json!(nid))
        .cloned()
        .expect("a workers entry");
    assert!(w["pid"].is_null(), "no worker for a restored broken scene: {w}");
    assert_eq!(w["state"], "broken", "{w}");
    let spawned: Vec<Value> = c
        .logs("worker.spawned")
        .into_iter()
        .filter(|e| e["id"] == json!(nid))
        .collect();
    assert!(spawned.is_empty(), "spawned {spawned:?}");
}

// ---------------------------------------------------------------- programs

fn prog_clip(name: &str, secs: f64) -> String {
    let frames = (secs * 30.0).round() as u32;
    s(&ensure_clip(
        &format!("sup_prog_{name}_{frames}f"),
        ClipSpec::FrameIndex { frames },
    ))
    .to_string()
}

/// A program's item: a folder is a scene.
fn prog_item(path: &str) -> Value {
    if Path::new(path).is_dir() {
        return json!({"path": path, "props": {"kind": "scene"}});
    }
    json!({ "path": path })
}

fn create_program(c: &mut Client, items: &[&str], props: Value) {
    let mut p = json!({
        "items": items.iter().map(|i| prog_item(i)).collect::<Vec<_>>(),
        "seed": 1,
    });
    for (k, v) in props.as_object().unwrap() {
        p[k] = v.clone();
    }
    c.ok(
        "create",
        json!({"kind": "program", "id": "prog:main", "props": p}),
    );
}

fn program0(c: &mut Client) -> Value {
    c.state()["programs"][0].clone()
}

/// The snapshot's program part has played `ms` or more of the item at `path`.
fn snap_program(snap: &Value, path: &str, ms: f64) -> bool {
    snap["programs"][0]["current_path"] == path
        && snap["programs"][0]["played_ms"].as_f64().unwrap_or(0.0) >= ms
}

#[test]
fn program_survives_a_crash() {
    let Some(mut sup) = Sup::start(&[]) else {
        return;
    };
    let items = [prog_clip("cr_a", 10.0), prog_clip("cr_b", 10.0), prog_clip("cr_c", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    let mut c = sup.client();
    create_program(&mut c, &items, json!({"mode": "timer", "interval_ms": 3000}));
    c.ok("program.play", json!({"id": "prog:main"}));
    // 2 switches, then 1.5 s into the third item. Read while it plays (not `switching`): the
    // order's history already lists a requested next item, and a slow read can land after the
    // 3 s timer asked for it.
    let p = wait_state(&mut c, Duration::from_secs(15), |st| {
        st["programs"][0]["path"] == items[2] && st["programs"][0]["phase"] == "playing"
    });
    assert_eq!(p["programs"][0]["history"], json!(items[..3]));
    sup.wait_snapshot(SNAPSHOT_WAIT, |sn| snap_program(sn, items[2], 1500.0));
    let before = program0(&mut c);
    drop(c);
    sup.crash(libc::SIGSEGV);
    let mut c = sup.client();
    let after = wait_state(&mut c, Duration::from_secs(5), |st| {
        st["programs"][0]["phase"] == "playing"
    })["programs"][0]
        .clone();
    assert_eq!(after["order"], before["order"], "{after}");
    assert_eq!(after["history"], before["history"]);
    assert_eq!(after["path"], json!(items[2]));
    let (a, b) = (
        after["played_ms"].as_f64().unwrap(),
        before["played_ms"].as_f64().unwrap(),
    );
    assert!((a - b).abs() <= 2500.0, "played {b} → {a}");
    // the rotation goes on: the next switch to the next item, from the program
    let st = wait_state(&mut c, Duration::from_secs(6), |st| {
        st["programs"][0]["path"] == items[0]
    });
    assert_eq!(st["programs"][0]["history"][3], json!(items[0]));
    let sch = c.logs("transition.scheduled");
    assert!(
        sch.iter()
            .any(|e| e["origin"] == "program:prog:main" && e["path"] == items[0]),
        "{sch:?}"
    );
}

/// Writes how long the synthetic scene at `dir` loads: read by the next worker that loads it.
fn set_load_ms(dir: &str, load_ms: u64) {
    let spec = liascape_player::scene::synthetic::SyntheticSpec {
        load_ms,
        load_busy: true,
        ..Default::default()
    };
    let f = Path::new(dir).join("liascape-synthetic.json");
    std::fs::write(f, serde_json::to_vec(&spec).unwrap()).unwrap();
}

fn sup_scenes(extra: &[&str]) -> Option<Sup> {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let env = [("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", "1")];
    can_run().then(|| Sup::spawn_in(new_root(), extra, &env, Some(serial), true))
}

fn program(st: &Value, id: &str) -> Value {
    let all = st["programs"].as_array().unwrap();
    all.iter().find(|p| p["id"] == id).cloned().unwrap_or(Value::Null)
}

/// Kills the player while program `id`'s switch to a scene that loads "for ever" is on its way and
/// the snapshot on disk already holds that scene as what `conn` shows; `scenes` load at once for
/// the restarted player. → the program before the crash (`path` still the old item, `next` the scene).
fn crash_while_the_next_loads(sup: &mut Sup, id: &str, conn: &str, scenes: &[&str]) -> Value {
    let mut c = sup.client();
    let st = wait_state(&mut c, Duration::from_secs(10), |st| {
        let p = program(st, id);
        // not a first Play's own switch, whose item the program already names
        p["phase"] == "switching" && p["next"] != p["path"]
    });
    let before = program(&st, id);
    let (old, next) = (before["path"].clone(), before["next"].clone());
    let mut history = before["history"].as_array().unwrap().clone();
    history.push(next.clone());
    let snap = sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
        let src = sn["outputs"][conn]["content"].as_str().unwrap_or("");
        // this switch's own snapshot, which holds the program as the switch leaves it: one of when the same item came
        // up earlier can still be the newest on disk, with a source the graph hasn't dropped yet
        let saved = sn["programs"].as_array().and_then(|ps| ps.iter().find(|p| p["id"] == id));
        sn["sources"][src]["path"] == next && saved.is_some_and(|p| p["history"] == json!(history))
    });
    let src = snap["outputs"][conn]["content"].as_str().unwrap();
    assert_eq!(snap["sources"][src]["transition_target"], json!(true), "{snap}");
    // still in the window: the switch is on its way and hasn't started, the old wallpaper shows
    let st = c.state();
    assert_eq!(program(&st, id)["corr"], before["corr"], "the crash would miss the load: proved nothing");
    assert_eq!(st["graph"][content(&st, conn)]["path"], old, "the old wallpaper stays until the next is ready");
    let started = c.logs("transition.started");
    assert!(started.iter().all(|e| e["corr"] != before["corr"]), "it started: proved nothing");
    for d in scenes {
        set_load_ms(d, 0);
    }
    drop(c);
    sup.crash(libc::SIGSEGV);
    before
}

/// `conn` shows the item that was loading at the crash and program `id` plays it as its current one.
fn wait_incoming_plays(c: &mut Client, id: &str, conn: &str, before: &Value) -> Value {
    let t = Instant::now();
    loop {
        let st = c.state();
        let (p, shown) = (program(&st, id), content(&st, conn));
        assert_ne!(p["phase"], "idle", "the rotation stands after the restart: {p}");
        if !shown.is_empty() {
            assert_eq!(st["graph"][&shown]["path"], before["next"], "nothing else shows first");
            if st["graph"][&shown]["ready"] == json!(true) {
                assert_eq!(p["path"], before["next"], "{p}");
                assert!(p["played_ms"].as_f64().unwrap() < 10_000.0, "its own play time: {p}");
                return p;
            }
        }
        assert!(t.elapsed() < Duration::from_secs(10), "{conn} shows nothing: {st}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A crash while the timer's next item still loads: the restarted player shows that item as the
/// rotation's current one and moves on from it.
#[test]
fn a_crash_while_a_timer_switch_loads_keeps_the_rotation() {
    let Some(mut sup) = sup_scenes(&[]) else {
        return;
    };
    let slow = common::synthetic_scene("sup-timer-load", &Default::default());
    set_load_ms(s(&slow), 60_000);
    let items = [prog_clip("tl_a", 10.0), s(&slow).to_string(), prog_clip("tl_c", 10.0)];
    let mut c = sup.client();
    let list: Vec<&str> = items.iter().map(String::as_str).collect();
    create_program(&mut c, &list, json!({"mode": "timer", "interval_ms": 2500}));
    c.ok("program.play", json!({"id": "prog:main"}));
    drop(c);
    let before = crash_while_the_next_loads(&mut sup, "prog:main", "VIRTUAL-1", &[&items[1]]);
    assert_eq!((&before["path"], &before["next"]), (&json!(items[0]), &json!(items[1])));
    let mut c = sup.client();
    let p = wait_incoming_plays(&mut c, "prog:main", "VIRTUAL-1", &before);
    assert_eq!(p["history"], json!(items[..2]));
    wait_state(&mut c, Duration::from_secs(10), |st| {
        program(st, "prog:main")["path"] == items[2]
    });
    let cur: Vec<Value> = c.logs("program.current").iter().map(|e| e["path"].clone()).collect();
    assert_eq!(cur, [json!(items[2])], "nothing skipped, nothing twice");
}

/// The same crash after the loading item was removed from the playlist: that item still comes up,
/// as in a player that didn't crash, and the rotation goes on with the one that came after it. The
/// restored player took it for a stranger's wallpaper and never switched again.
#[test]
fn a_crash_after_the_loading_item_is_removed_keeps_the_rotation() {
    let Some(mut sup) = sup_scenes(&[]) else {
        return;
    };
    let slow = common::synthetic_scene("sup-removed-load", &Default::default());
    set_load_ms(s(&slow), 60_000);
    let items = [prog_clip("rl_a", 10.0), s(&slow).to_string(), prog_clip("rl_c", 10.0), prog_clip("rl_d", 10.0)];
    let mut c = sup.client();
    let list: Vec<&str> = items.iter().map(String::as_str).collect();
    create_program(&mut c, &list, json!({"mode": "timer", "interval_ms": 2500}));
    c.ok("program.play", json!({"id": "prog:main"}));
    wait_state(&mut c, Duration::from_secs(10), |st| {
        let p = program(st, "prog:main");
        p["phase"] == "switching" && p["path"] == items[0] && p["next"] == items[1]
    });
    let left: Vec<Value> = [0, 2, 3].iter().map(|&i| prog_item(&items[i])).collect();
    c.ok("set", json!({"path": "prog:main.items", "value": left}));
    drop(c);
    // both files hold the edit: `program.json` the shorter list, the snapshot its revision
    let def = state_dir(&sup.root).join("program.json");
    sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
        let f: Option<Value> = std::fs::read(&def).ok().and_then(|b| serde_json::from_slice(&b).ok());
        f.is_some_and(|f| {
            f["programs"][0]["props"]["items"].as_array().is_some_and(|i| i.len() == 3)
                && f["rev"] == sn["programs"][0]["rev"]
        })
    });
    let before = crash_while_the_next_loads(&mut sup, "prog:main", "VIRTUAL-1", &[&items[1]]);
    assert_eq!((&before["path"], &before["next"]), (&json!(items[0]), &json!(items[1])));
    let mut c = sup.client();
    let p = wait_incoming_plays(&mut c, "prog:main", "VIRTUAL-1", &before);
    assert_eq!(p["index"], json!(-1), "it left the items: {p}");
    wait_state(&mut c, Duration::from_secs(15), |st| {
        program(st, "prog:main")["path"] == items[3]
    });
    let cur: Vec<Value> = c.logs("program.current").iter().map(|e| e["path"].clone()).collect();
    assert_eq!(cur, [json!(items[2]), json!(items[3])], "nothing skipped, nothing twice");
}

/// The same crash with a Next on a screen's own shuffled playlist, at a cycle's end (the incoming
/// item is the first of a fresh shuffle that no file holds yet): the new cycle goes on from it,
/// every item once, and All's playlist on the other screen is untouched.
#[test]
fn a_crash_while_a_next_loads_keeps_a_screens_shuffle() {
    let Some(mut sup) = sup_scenes(&[]) else {
        return;
    };
    let items: Vec<String> = (0..4)
        .map(|i| s(&common::synthetic_scene(&format!("sup-next-load-{i}"), &Default::default())).to_string())
        .collect();
    let scenes: Vec<&str> = items.iter().map(String::as_str).collect();
    let clip = prog_clip("nl_all", 10.0);
    let mut c = sup.client();
    c.ok("set", json!({"path": "out:VIRTUAL-2.group", "value": "s2"}));
    let still = json!({"mode": "timer", "interval_ms": 3_600_000, "outputs": "outs:all"});
    create_program(&mut c, &[&clip, scenes[0]], still);
    c.ok("program.play", json!({"id": "prog:main"}));
    let list: Vec<Value> = items.iter().map(|p| prog_item(p)).collect();
    c.ok(
        "create",
        json!({"kind": "program", "id": "prog:s2", "props": {
            "items": list, "seed": 3, "order": "shuffle", "mode": "timer",
            "interval_ms": 3_600_000, "outputs": "outs:s2"}}),
    );
    c.ok("program.play", json!({"id": "prog:s2"}));
    let next = |c: &mut Client, path: &Value| {
        wait_state(c, Duration::from_secs(10), |st| {
            let p = program(st, "prog:s2");
            p["path"] == *path && p["phase"] == "playing"
        });
    };
    let order = program(&c.state(), "prog:s2")["order"].clone();
    next(&mut c, &order[0]);
    for i in 1..items.len() {
        c.ok("program.next", json!({"id": "prog:s2"}));
        next(&mut c, &order[i]);
    }
    for d in &scenes {
        set_load_ms(d, 60_000);
    }
    c.ok("program.next", json!({"id": "prog:s2"}));
    drop(c);
    let before = crash_while_the_next_loads(&mut sup, "prog:s2", "VIRTUAL-2", &scenes);
    assert_eq!(before["path"], order[3], "{before}");
    let mut c = sup.client();
    let p = wait_incoming_plays(&mut c, "prog:s2", "VIRTUAL-2", &before);
    let mut history = before["history"].as_array().unwrap().clone();
    history.push(before["next"].clone());
    assert_eq!(p["history"], json!(history), "{p}");
    let fresh = p["order"].clone();
    assert_eq!(fresh[0], before["next"], "the fresh shuffle: {p}");
    for i in 1..items.len() {
        c.ok("program.next", json!({"id": "prog:s2"}));
        next(&mut c, &fresh[i]);
    }
    let mut cycle: Vec<&str> = fresh.as_array().unwrap().iter().filter_map(Value::as_str).collect();
    cycle.sort();
    assert_eq!(cycle, scenes, "every item once");
    let main = program(&c.state(), "prog:main");
    assert_eq!((&main["path"], &main["phase"]), (&json!(clip), &json!("playing")), "{main}");
}

/// A restart while a rotation waits for its video's end (nearly always, with "Switch when video ends"), then the
/// rotation ended with its picture kept ("Play the playlist" off): the video goes on looping, as without the
/// restart. The wait had turned its loop off, and only that wait's end turns it on again.
#[test]
fn a_rotation_ended_after_a_restart_leaves_its_video_looping() {
    let Some(mut sup) = Sup::start(&[]) else {
        return;
    };
    let items = [prog_clip("ra_a", 6.0), prog_clip("ra_b", 6.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    let armed = |st: &Value| st["programs"][0]["phase"] == "armed";
    let looped = |st: &Value| -> Vec<Value> {
        let shown = sources(st).into_iter().filter(|(_, n)| n["path"] == items[0]);
        shown.map(|(_, n)| n["loop"].clone()).collect()
    };
    let mut c = sup.client();
    create_program(&mut c, &items, json!({"mode": "on_end", "defaults": {"loop": true}}));
    c.ok("program.play", json!({"id": "prog:main"}));
    let st = wait_state(&mut c, Duration::from_secs(5), armed);
    assert_eq!(looped(&st), [json!(false)], "armed: its last pass");
    sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
        snap_program(sn, items[0], 2000.0) && snap_has_path(sn, items[0])
    });
    drop(c);
    sup.crash(libc::SIGSEGV);
    let mut c = sup.client();
    wait_state(&mut c, Duration::from_secs(5), armed);
    c.ok("destroy", json!({"id": "prog:main"}));
    let st = c.state();
    assert_eq!(looped(&st), [json!(true)], "it plays on: {st}");
}

#[test]
fn restored_armed_program_rearms_at_a_end() {
    let Some(mut sup) = Sup::start(&[]) else {
        return;
    };
    let items = [prog_clip("ra_a", 6.0), prog_clip("ra_b", 6.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    let mut c = sup.client();
    create_program(&mut c, &items, json!({"mode": "on_end"}));
    c.ok("program.play", json!({"id": "prog:main"}));
    wait_state(&mut c, Duration::from_secs(5), |st| {
        st["programs"][0]["phase"] == "armed"
    });
    sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
        snap_program(sn, items[0], 2000.0) && snap_has_path(sn, items[0])
    });
    drop(c);
    sup.crash(libc::SIGSEGV);
    let mut c = sup.client();
    let st = wait_state(&mut c, Duration::from_secs(5), |st| {
        st["programs"][0]["phase"] == "armed"
    });
    assert_eq!(st["programs"][0]["path"], json!(items[0]), "A restored");
    assert_eq!(st["programs"][0]["next"], json!(items[1]));
    let (nid, _) = sources(&st)
        .into_iter()
        .find(|(_, n)| n["path"] == items[0])
        .expect("A");
    let st = wait_state(&mut c, Duration::from_secs(5), |st| {
        st["graph"][&nid]["ready"] == json!(true) && content(st, "VIRTUAL-1") == nid
    });
    let node = st["graph"][&nid].clone();
    let sch = c.logs("transition.scheduled");
    assert!(!sch.is_empty());
    assert!(sch.iter().all(|e| e["align"] == "end"), "no align:now: {sch:?}");
    assert_eq!(content(&st, "VIRTUAL-1"), nid, "B is not shown early");
    let tp = node["time_pos"].as_f64().unwrap_or(0.0);
    assert!(tp >= 1.5, "A where it played: {tp}");
    // the handoff at A's end
    let t = Instant::now();
    wait_state(&mut c, Duration::from_secs(8), |st| {
        st["programs"][0]["path"] == items[1]
    });
    let left = 6.0 - tp;
    println!("handoff {:?} after the restore (A had {left:.2} s left)", t.elapsed());
    let h = c.logs("transition.handoff");
    assert!(!h.is_empty());
    assert!(
        c.logs("program.current")
            .iter()
            .any(|e| e["reason"] == "end" && e["path"] == items[1])
    );
}

#[test]
fn quit_then_restore_resumes_the_program() {
    let Some(mut sup) = Sup::start(&[]) else {
        return;
    };
    let items = [prog_clip("qr_a", 10.0), prog_clip("qr_b", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    let mut c = sup.client();
    create_program(&mut c, &items, json!({"mode": "timer", "interval_ms": 30_000}));
    c.ok("program.play", json!({"id": "prog:main", "index": 1}));
    wait_state(&mut c, Duration::from_secs(5), |st| {
        sources(st)
            .iter()
            .any(|(_, n)| n["path"] == items[1] && n["time_pos"].as_f64().unwrap_or(0.0) >= 3.0)
    });
    let before = program0(&mut c);
    c.ok("quit", json!({}));
    drop(c);
    let st = sup.wait_exit(Duration::from_secs(30)).expect("quit");
    assert_eq!(st.code(), Some(0));
    let root = std::mem::take(&mut sup.root);
    let serial = sup._serial.take();
    sup.pid = 0;
    let sup2 = Sup::spawn_in(root, &["--restore"], &[], serial, true);
    let mut c = sup2.client();
    let st = wait_state(&mut c, Duration::from_secs(5), |st| {
        st["programs"][0]["phase"] == "playing"
            && sources(st)
                .iter()
                .any(|(_, n)| n["path"] == items[1] && n["ready"] == json!(true))
    });
    let p = &st["programs"][0];
    assert_eq!(p["path"], json!(items[1]), "{p}");
    let (a, b) = (
        p["played_ms"].as_f64().unwrap(),
        before["played_ms"].as_f64().unwrap(),
    );
    assert!((a - b).abs() <= 2000.0, "played {b} → {a}");
    let (_, node) = sources(&st)
        .into_iter()
        .find(|(_, n)| n["path"] == items[1])
        .unwrap();
    assert!(node["time_pos"].as_f64().unwrap() >= 2.0, "{node}");
    // the rotation continues
    c.ok("program.next", json!({"id": "prog:main"}));
    wait_state(&mut c, Duration::from_secs(5), |st| {
        st["programs"][0]["path"] == items[0]
    });
}

/// The supervisor's 4th restart within a minute starts without `--restore` (a snapshot that
/// crashes the player at startup can't loop): no program comes back — documented; the
/// backend re-sends it (its reconciliation after a restart).
#[test]
fn fourth_restart_in_a_minute_starts_without_program() {
    let Some(mut sup) = Sup::start(&[]) else {
        return;
    };
    let items = [prog_clip("fr_a", 10.0), prog_clip("fr_b", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    let mut c = sup.client();
    create_program(&mut c, &items, json!({"mode": "timer", "interval_ms": 30_000}));
    c.ok("program.play", json!({"id": "prog:main"}));
    sup.wait_snapshot(SNAPSHOT_WAIT, |sn| snap_program(sn, items[0], 0.0));
    drop(c);
    for k in 1..=4 {
        sup.crash(libc::SIGSEGV);
        let mut c = sup.client();
        if k <= 3 {
            let st = wait_state(&mut c, Duration::from_secs(5), |st| {
                st["programs"].as_array().is_some_and(|p| p.len() == 1)
            });
            assert_eq!(st["programs"][0]["path"], json!(items[0]), "restart {k}");
            sup.wait_snapshot(SNAPSHOT_WAIT, |sn| snap_program(sn, items[0], 0.0));
        } else {
            std::thread::sleep(Duration::from_millis(500));
            let st = c.state();
            assert_eq!(st["programs"], json!([]), "restart {k}: {st}");
        }
    }
}

/// A crash restart is a recovery, never a start — a `start_over` program
/// comes back on its item at its position, and the supervisor never forwards
/// `--session-start` to a restarted child.
#[test]
fn crash_restore_ignores_start_mode() {
    let Some(mut sup) = Sup::start(&["--session-start"]) else {
        return;
    };
    let items = [prog_clip("cs_a", 10.0), prog_clip("cs_b", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    let mut c = sup.client();
    create_program(
        &mut c,
        &items,
        json!({"mode": "timer", "interval_ms": 60_000, "key": "name:A",
               "start_mode": "start_over"}),
    );
    c.ok("program.play", json!({"id": "prog:main", "index": 1}));
    sup.wait_snapshot(SNAPSHOT_WAIT, |sn| snap_program(sn, items[1], 2000.0));
    drop(c);
    sup.crash(libc::SIGSEGV);
    let mut c = sup.client();
    let st = wait_state(&mut c, Duration::from_secs(5), |st| {
        st["programs"][0]["phase"] == "playing"
            && sources(st)
                .iter()
                .any(|(_, n)| n["path"] == items[1] && n["ready"] == json!(true))
    });
    assert_eq!(st["programs"][0]["path"], json!(items[1]), "the same item");
    assert!(st["programs"][0]["played_ms"].as_f64().unwrap() >= 1500.0);
    let (_, node) = sources(&st)
        .into_iter()
        .find(|(_, n)| n["path"] == items[1])
        .unwrap();
    assert!(node["time_pos"].as_f64().unwrap() >= 1.5, "its position: {node}");
    assert!(
        sources(&st).iter().all(|(_, n)| n["path"] != items[0]),
        "item 1 never started"
    );
}

/// A state file of `sup` as JSON (null: none, or not whole).
fn state_file(sup: &Sup, name: &str) -> Value {
    std::fs::read(state_dir(&sup.root).join(name))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null)
}

/// `resume.json`'s points: each one's key and the item it is at. Whole once the player quit.
fn stored_points(sup: &Sup) -> Vec<(String, String)> {
    let str = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let file = state_file(sup, "resume.json");
    let points = file["points"].as_array().cloned().unwrap_or_default();
    points.iter().map(|e| (str(&e[0]), str(&e[1]["path"]))).collect()
}

/// `quit`, and the player gone: its state files are final.
fn quit(sup: &mut Sup, mut c: Client) {
    c.ok("quit", json!({}));
    drop(c);
    let st = sup.wait_exit(Duration::from_secs(30)).expect("no exit after quit");
    assert_eq!(st.code(), Some(0), "{st}: {}", sup.stderr());
}

/// A playing playlist renamed (`program.rekey`), then a crash once that is written: it plays on
/// under the new name, and the backend's repeat of its log changes nothing. A crash before or
/// between the writes: `rekey_recovers_from_any_mix_of_the_state_files`.
#[test]
fn rekey_survives_a_crash_after_its_write() {
    let Some(mut sup) = Sup::start(&[]) else {
        return;
    };
    let items = [prog_clip("rkc_a", 10.0), prog_clip("rkc_b", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    let moves = json!({"moves": [{"seq": 7, "from": "name:A", "to": "name:B"}]});
    let mut c = sup.client();
    create_program(
        &mut c,
        &items,
        json!({"mode": "timer", "interval_ms": 60_000, "key": "name:A", "start_mode": "resume"}),
    );
    c.ok("program.play", json!({"id": "prog:main", "index": 1}));
    sup.wait_snapshot(SNAPSHOT_WAIT, |sn| snap_program(sn, items[1], 500.0));
    assert_eq!(c.ok("program.rekey", moves.clone())["applied"], json!(1));
    let t = Instant::now();
    while state_file(&sup, "resume.json")["moved_seq"] != json!(7)
        || state_file(&sup, "program.json")["programs"][0]["props"]["key"] != json!("name:B")
    {
        assert!(t.elapsed() < SNAPSHOT_WAIT, "never written: {}", state_file(&sup, "resume.json"));
        std::thread::sleep(Duration::from_millis(20));
    }
    sup.crash(libc::SIGSEGV);
    let mut c = sup.client();
    let st = wait_state(&mut c, Duration::from_secs(10), |st| {
        st["programs"][0]["phase"] == "playing"
    });
    assert_eq!(st["programs"][0]["path"], json!(items[1]), "it plays on");
    assert_eq!(c.get("prog:main.key"), json!("name:B"));
    assert_eq!(c.ok("program.rekey", moves)["applied"], json!(0), "a repeat");
    c.ok("stop", json!({}));
    quit(&mut sup, c);
    assert_eq!(stored_points(&sup), [("name:B".to_string(), items[1].to_string())]);
}

/// `program.json` and `resume.json` are two writes, so a crash (or one that failed) can leave a
/// rename A → B in either, both or none. A player started on each such pair, the files made by
/// hand: the backend's repeat of the move leaves the restored program and its next point under B,
/// and a new playlist A that was loaded since stays A.
#[test]
fn rekey_recovers_from_any_mix_of_the_state_files() {
    let Some(mut sup) = Sup::start(&[]) else {
        return;
    };
    let items = [prog_clip("rkm_a", 10.0), prog_clip("rkm_b", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    let mut c = sup.client();
    create_program(
        &mut c,
        &items,
        json!({"mode": "timer", "interval_ms": 60_000, "key": "name:A", "start_mode": "resume"}),
    );
    c.ok("program.play", json!({"id": "prog:main", "index": 1}));
    wait_state(&mut c, Duration::from_secs(10), |st| st["programs"][0]["phase"] == "playing");
    // a clean quit: every file whole, a point under A
    quit(&mut sup, c);
    let program = state_file(&sup, "program.json");
    let resume = state_file(&sup, "resume.json");
    let snapshot = state_file(&sup, "snapshot.json");
    assert_eq!(program["programs"][0]["props"]["key"], json!("name:A"), "{program}");
    assert_eq!(resume["points"][0][0], json!("name:A"), "{resume}");
    // program.json's key and count, resume.json's → the key after the repeat
    for (what, (key, key_seq), (point, moved_seq), want) in [
        ("neither written", ("name:A", 0), ("name:A", 0), "name:B"),
        ("only resume.json", ("name:A", 0), ("name:B", 7), "name:B"),
        ("only program.json", ("name:B", 7), ("name:A", 0), "name:B"),
        ("only program.json, a new A", ("name:A", 7), ("name:A", 0), "name:A"),
        ("both, a new A", ("name:A", 7), ("name:B", 7), "name:A"),
    ] {
        let mut program = program.clone();
        program["programs"][0]["props"]["key"] = json!(key);
        program["programs"][0]["playing_key"] = json!(key);
        program["programs"][0]["key_seq"] = json!(key_seq);
        let mut resume = resume.clone();
        resume["points"][0][0] = json!(point);
        resume["moved_seq"] = json!(moved_seq);
        let dir = state_dir(&sup.root);
        for (name, v) in [
            ("program.json", &program),
            ("resume.json", &resume),
            ("snapshot.json", &snapshot),
        ] {
            std::fs::write(dir.join(name), v.to_string()).unwrap();
        }
        let root = std::mem::take(&mut sup.root);
        let serial = sup._serial.take();
        sup.pid = 0;
        sup = Sup::spawn_in(root, &["--restore"], &[], serial, true);
        let mut c = sup.client();
        let st = wait_state(&mut c, Duration::from_secs(10), |st| {
            st["programs"][0]["phase"] == "playing"
        });
        assert_eq!(st["programs"][0]["path"], json!(items[1]), "{what}: restored");
        assert_eq!(c.get("prog:main.key"), json!(key), "{what}: as its file says");
        c.ok("program.rekey", json!({"moves": [{"seq": 7, "from": "name:A", "to": "name:B"}]}));
        assert_eq!(c.get("prog:main.key"), json!(want), "{what}");
        // on to the other item, so its next point is told from the one in the file
        c.ok("program.next", json!({"id": "prog:main"}));
        wait_state(&mut c, Duration::from_secs(10), |st| st["programs"][0]["path"] == items[0]);
        c.ok("stop", json!({}));
        quit(&mut sup, c);
        let at = |key: &str, item: &str| (key.to_string(), item.to_string());
        let points = if want == "name:B" {
            vec![at("name:B", items[0])]
        } else {
            vec![at("name:B", items[1]), at("name:A", items[0])] // the renamed one's, the new A's
        };
        assert_eq!(stored_points(&sup), points, "{what}");
    }
}

/// The spare scene worker (`worker::spare`) across a crash of the compositor child: it dies with
/// its player (no orphan worker waits on), `player.scene_spare` comes back from the snapshot, the
/// restored scene starts in a worker of its own (no spare yet in a fresh process) and a new spare
/// follows it.
#[test]
fn spare_worker_dies_with_the_player_and_returns_after_the_restore() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    let mut sup = Sup::spawn_in(
        new_root(),
        &[],
        &[
            ("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", "1"),
            ("LIASCAPE_PLAYER_SPARE_TIMING", "0,3600000,50,200"),
        ],
        Some(serial),
        true,
    );
    let dir = common::synthetic_scene(
        "sup-spare",
        &liascape_player::scene::synthetic::SyntheticSpec::default(),
    );
    let mut c = sup.client();
    c.ok("set", json!({"path": "player.scene_spare", "value": true}));
    let id = c.create(json!({"kind": "scene", "path": s(&dir)}));
    c.ok("set", json!({"path": "lay:*:main.content", "value": id}));
    let spare_up = |c: &mut Client| {
        let t = Instant::now();
        loop {
            let sp = c.ok("probe", json!({"name": "workers"}))["spare"].clone();
            if sp["hello"] == json!(true) {
                return sp["pid"].as_u64().unwrap() as u32;
            }
            assert!(t.elapsed() < Duration::from_secs(15), "no spare: {sp}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let old_spare = spare_up(&mut c);
    sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
        sn["player"]["scene_spare"] == json!(true)
            && sn["sources"]
                .as_object()
                .is_some_and(|m| m.values().any(|s| s["path"] == s_json(&dir)))
    });
    drop(c);
    sup.crash(libc::SIGSEGV);
    let t = Instant::now();
    while alive(old_spare) && t.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!alive(old_spare), "the spare {old_spare} outlived its player");
    let mut c = sup.client();
    assert_eq!(c.ok("get", json!({"path": "player.scene_spare"}))["value"], json!(true));
    let st = wait_state(&mut c, Duration::from_secs(10), |st| {
        sources(st).iter().any(|(_, n)| n["path"] == s_json(&dir))
    });
    let (nid, _) = sources(&st)
        .into_iter()
        .find(|(_, n)| n["path"] == s_json(&dir))
        .unwrap();
    let new_spare = spare_up(&mut c);
    assert_ne!(new_spare, old_spare);
    let w = c.ok("probe", json!({"name": "workers"}))["workers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"] == json!(nid))
        .cloned()
        .expect("the restored scene's worker");
    assert_eq!(w["spares_taken"], json!(0), "a fresh player had no spare to give: {w}");
    assert_eq!(w["state"], json!("running"), "{w}");
    assert_ne!(w["pid"].as_u64(), Some(new_spare as u64), "{w}");
}

/// A rotation that holds a scene starts the spare before its first scene (`worker::spare`,
/// `Programs::rotation_scenes`); after a crash of the compositor child the restore brings the
/// rotation back and a new spare follows it, with still no scene played.
#[test]
fn spare_worker_follows_a_restored_rotation_with_a_scene() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    let mut sup = Sup::spawn_in(
        new_root(),
        &[],
        &[
            ("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", "1"),
            ("LIASCAPE_PLAYER_SPARE_TIMING", "0,3600000,50,200"),
        ],
        Some(serial),
        true,
    );
    let dir = common::synthetic_scene(
        "sup-spare-rot",
        &liascape_player::scene::synthetic::SyntheticSpec::default(),
    );
    let video = prog_clip("spare_rot", 10.0);
    let mut c = sup.client();
    c.ok("set", json!({"path": "player.scene_spare", "value": true}));
    c.ok(
        "create",
        json!({"kind": "program", "id": "prog:main", "props": {
            "items": [{"path": video}, {"path": s(&dir), "props": {"kind": "scene"}}],
            "seed": 1, "interval_ms": 3_600_000}}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    let spare_up = |c: &mut Client| {
        let t = Instant::now();
        loop {
            let sp = c.ok("probe", json!({"name": "workers"}))["spare"].clone();
            if sp["hello"] == json!(true) {
                return sp["pid"].as_u64().unwrap() as u32;
            }
            assert!(t.elapsed() < Duration::from_secs(15), "no spare: {sp}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    let no_scene = |st: &Value| sources(st).iter().all(|(_, n)| n["kind"] != json!("scene"));
    let old_spare = spare_up(&mut c);
    assert!(no_scene(&c.state()), "no scene played");
    sup.wait_snapshot(SNAPSHOT_WAIT, |sn| snap_program(sn, &video, 0.0));
    drop(c);
    sup.crash(libc::SIGSEGV);
    let t = Instant::now();
    while alive(old_spare) && t.elapsed() < Duration::from_secs(3) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!alive(old_spare), "the spare {old_spare} outlived its player");
    let mut c = sup.client();
    wait_state(&mut c, Duration::from_secs(10), |st| {
        st["programs"][0]["path"] == json!(video)
    });
    let new_spare = spare_up(&mut c);
    assert_ne!(new_spare, old_spare);
    let st = c.state();
    assert!(no_scene(&st), "still no scene played");
    let sp = c.ok("probe", json!({"name": "workers"}))["spare"].clone();
    assert_eq!(sp["rotation_scenes"], json!(true), "{sp}");
}

/// A crash with one picture across two outputs: the restarted player's first frame already shows
/// each output its own part, never the whole picture first.
#[test]
fn spans_come_back_with_the_first_frame() {
    let Some(mut sup) = Sup::start(&[]) else {
        return;
    };
    let mut c = sup.client();
    // Left half red over yellow, right half green over blue.
    let img = common::drawn_png("span-quarters", (640, 180), |x, y| match (x < 320, y < 90) {
        (true, true) => [255, 0, 0],
        (false, true) => [0, 255, 0],
        (true, false) => [255, 255, 0],
        (false, false) => [0, 0, 255],
    });
    let id = c.create(json!({"kind": "image", "path": s(&img)}));
    c.ok("set", json!({"path": "lay:*:main.content", "value": id}));
    let (left, right) = (json!([0, 0, 1, 1, 2, 1]), json!([1, 0, 1, 1, 2, 1]));
    c.ok("outputs.span", json!({"spans": {"VIRTUAL-1": left, "VIRTUAL-2": right}}));
    sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
        sn["outputs"]["VIRTUAL-1"]["props"]["span"].is_array()
            && sn["outputs"]["VIRTUAL-2"]["props"]["span"].is_array()
            && sn["outputs"]["VIRTUAL-1"]["content"] == json!(id)
    });
    drop(c);
    sup.crash(libc::SIGSEGV);
    let mut c = sup.client();
    for (out, (w, h), top, bottom) in [
        ("VIRTUAL-1", (640, 360), [255, 0, 0], [255, 255, 0]),
        ("VIRTUAL-2", (320, 180), [0, 255, 0], [0, 0, 255]),
    ] {
        let t = Instant::now();
        let mut shown = 0;
        // The frames from the first one with a picture on, looked at at both ends of each row: the
        // whole picture would have the other half's colour at one of them.
        while shown < 5 {
            assert!(t.elapsed() < Duration::from_secs(15), "{out} never showed the picture");
            let shot = sup.root.join(format!("{out}.png"));
            let r = c.call("capture", json!({"target": format!("out:{out}"), "path": s(&shot)}));
            if r.is_some_and(|r| r["ok"] == json!(true)) {
                for (y, want) in [(h / 4, top), (h * 3 / 4, bottom)] {
                    for x in [w / 20, w - w / 20] {
                        let px = png_rgb(&shot, x, y);
                        if px == [0, 0, 0] {
                            continue; // nothing drawn yet
                        }
                        shown += 1;
                        assert!(
                            (0..3).all(|i| px[i].abs_diff(want[i]) <= 3),
                            "{out} ({x}, {y}): {px:?}, its own part has {want:?}"
                        );
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    assert_eq!(c.get("out:VIRTUAL-1.span"), json!([0.0, 0.0, 1.0, 1.0, 2.0, 1.0]));
}

/// A crash during a switch that brings a layout: the restarted player has the new picture in the new
/// place once its effect ran, the old one in the old place while it still waited for the old one's
/// end — never one with the other's.
#[test]
fn a_crash_mid_switch_restores_a_picture_with_its_own_layout() {
    let Some(mut sup) = Sup::start(&[]) else {
        return;
    };
    let old = common::solid_png("sup-relayout-old", [255, 0, 0]);
    let new = common::solid_png("sup-relayout-new", [0, 0, 255]);
    let clip = ensure_clip("tr_red_10s", ClipSpec::Solid {
        rgb: [255, 0, 0],
        secs: 10.0,
        tone_hz: 440.0,
        tone_dbfs: -20.0,
    });
    for aligned in [false, true] {
        let mut c = sup.client();
        let before = json!([1.0, 0.0, 1.0, 1.0, 2.0, 1.0]);
        // an `align: end` one waits only for a video's end
        let a = if aligned {
            c.create(json!({"path": s(&clip), "loop": true}))
        } else {
            c.create(json!({"kind": "image", "path": s(&old)}))
        };
        c.ok("set", json!({"path": "lay:*:main.content", "value": a}));
        c.ok("set", json!({"path": "lay:*:main.fit", "value": "stretch"}));
        c.ok("outputs.span", json!({"spans": {"VIRTUAL-1": before, "VIRTUAL-2": null}}));
        wait_state(&mut c, Duration::from_secs(10), |st| st["graph"][&a]["ready"] == json!(true));
        let r = c.ok(
            "transition",
            json!({"outputs": "out:*", "to": {"kind": "image", "path": s(&new)}, "effect_id": "fade",
                   "duration_ms": if aligned { 1000 } else { 6000 },
                   "align": if aligned { "end" } else { "now" }, "fit": "fill",
                   "spans": {"VIRTUAL-1": null, "VIRTUAL-2": before}}),
        );
        let b = r["to"].clone();
        let phase = if aligned { "waiting_start" } else { "running" };
        wait_state(&mut c, Duration::from_secs(10), |st| {
            st["transitions"][0]["phase"] == json!(phase)
        });
        let shown = if aligned { json!(a) } else { b };
        std::thread::sleep(Duration::from_millis(300)); // a write queued before the phase is out
        let sn = sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
            sn["outputs"]["VIRTUAL-1"]["content"] == shown
        });
        let (one, two, fit) = if aligned {
            (before.clone(), Value::Null, "stretch")
        } else {
            (Value::Null, before.clone(), "fill")
        };
        assert_eq!(sn["outputs"]["VIRTUAL-1"]["props"]["span"], one, "{aligned}: {sn}");
        assert_eq!(sn["outputs"]["VIRTUAL-2"]["props"]["span"], two, "{aligned}: {sn}");
        assert_eq!(sn["outputs"]["VIRTUAL-1"]["layer"]["fit"], fit, "{aligned}: {sn}");
        drop(c);
        sup.crash(libc::SIGSEGV);
        let mut c = sup.client();
        assert_eq!(c.get("out:VIRTUAL-1.span"), one, "{aligned}");
        assert_eq!(c.get("out:VIRTUAL-2.span"), two, "{aligned}");
        assert_eq!(c.get("lay:VIRTUAL-1:main.fit"), json!(fit), "{aligned}");
    }
}

// ---- `--switch-follows`: the wallpaper a switch is about to replace isn't opened

/// When a skipped wallpaper opens over a screen still empty (`liascape_player::runtime`'s
/// `switch_wait`), in ms after the restore.
const OPENS_AFTER: &str = "LIASCAPE_PLAYER_TEST_SWITCH_WAIT_MS";
/// Past any test: only another rule may open the skipped wallpaper.
const NO_DEADLINE: (&str, &str) = (OPENS_AFTER, "600000");

/// Quits `sup` and starts it again on the same state with `extra` and `env`, logging what it opens
/// (`source.open` is a debug event); also what it saved.
fn start_again(mut sup: Sup, c: Client, extra: &[&str], env: &[(&str, &str)]) -> (Sup, Value) {
    quit(&mut sup, c);
    let snap = sup.snapshot().expect("a snapshot");
    let root = std::mem::take(&mut sup.root);
    let serial = sup._serial.take();
    sup.pid = 0;
    let args = [&["--log-level", "debug"][..], extra].concat();
    (Sup::spawn_in(root, &args, env, serial, true), snap)
}

/// `clip` looping on both screens past 1 s, then the player started again for a switch of both.
/// → the player, the clip's restored source and its saved position.
fn skipped_on_both(clip: &str, env: &[(&str, &str)]) -> Option<(Sup, String, f64)> {
    let sup = sup_scenes(&[])?;
    let mut c = sup.client();
    let id = c.create(json!({"path": clip, "loop": true}));
    c.show("lay:*:main", &id);
    wait_state(&mut c, Duration::from_secs(10), |st| {
        st["graph"][&id]["time_pos"].as_f64().unwrap_or(0.0) >= 1.0
    });
    let mut envs = vec![("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", "1")];
    envs.extend_from_slice(env);
    let (sup, snap) = start_again(sup, c, &["--restore", "--switch-follows", "out:*"], &envs);
    let saved = snap["outputs"]["VIRTUAL-1"]["content"].as_str().unwrap();
    let position = snap["sources"][saved]["position"].as_f64().unwrap();
    assert!(position >= 1.0, "nothing to resume: {snap}");
    let (id, _) = playing(&sup.client().state(), clip).expect("the wallpaper's node is restored");
    Some((sup, id, position))
}

/// The source node of `path`, if any.
fn playing(st: &Value, path: &str) -> Option<(String, Value)> {
    sources(st).into_iter().find(|(_, n)| n["path"] == path)
}

/// How often this player process opened source `id`.
fn opens(c: &mut Client, id: &str) -> usize {
    c.logs("source.open").iter().filter(|e| e["id"] == id).count()
}

/// Source `id` was never opened, in a log that names what was: another source's opening is waited for.
fn never_opened(c: &mut Client, id: &str) {
    let t = Instant::now();
    while c.logs("source.open").iter().all(|e| e["id"] == id) {
        assert_eq!(opens(c, id), 0, "{id} was opened");
        assert!(t.elapsed() < Duration::from_secs(5), "nothing was opened: proved nothing");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(opens(c, id), 0, "{id} was opened");
}

fn output(st: &Value, conn: &str) -> Value {
    let all = st["outputs"].as_array().unwrap();
    all.iter().find(|o| o["name"] == conn).cloned().unwrap_or(Value::Null)
}

/// Screens `outs` show source `id` (its grey frames, on screen too), playing on from `saved`, not from
/// its start.
fn wait_back_on(sup: &Sup, c: &mut Client, outs: &[&str], id: &str, saved: f64) {
    let st = wait_state(c, Duration::from_secs(8), |st| {
        outs.iter().all(|o| content(st, o) == id) && st["graph"][id]["ready"] == json!(true)
    });
    let at = st["graph"][id]["time_pos"].as_f64().unwrap();
    assert!((saved - 0.2..saved + 5.0).contains(&at), "back at {at}, saved at {saved}");
    for o in outs {
        let shot = sup.root.join(format!("back-{o}.png"));
        let (x, y) = if *o == "VIRTUAL-1" { (320, 180) } else { (160, 90) }; // each one's middle
        let t = Instant::now();
        loop {
            c.ok("capture", json!({"target": format!("out:{o}"), "path": s(&shot)}));
            let px = png_rgb(&shot, x, y);
            if px.iter().all(|v| v.abs_diff(128) <= 4) {
                break;
            }
            assert!(t.elapsed() < Duration::from_secs(5), "{o} shows {px:?}, not the old wallpaper");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    // and it can be heard again: not left behind the ramp it was restored with
    wait_state(c, Duration::from_secs(5), |st| {
        st["graph"][id]["gain_effective_db"].as_f64().unwrap_or(-96.0) > -90.0
    });
}

fn wait_back(sup: &Sup, c: &mut Client, id: &str, saved: f64) {
    wait_back_on(sup, c, &["VIRTUAL-1", "VIRTUAL-2"], id, saved);
}

/// The one switch that ended as `ended` had source `id` on screen again soon after: a file opened,
/// not a further wait. → that event.
fn soon_back(c: &mut Client, ended: &str, id: &str) -> Value {
    let evs = c.logs(ended);
    assert_eq!(evs.len(), 1, "{ended}: {evs:?}");
    let shown = c.logs("snapshot.pending_shown");
    let shown = shown.iter().find(|e| e["id"] == id).unwrap_or_else(|| panic!("{id} not shown: {shown:?}"));
    let ms = shown["t_mono_ms"].as_f64().unwrap() - evs[0]["t_mono_ms"].as_f64().unwrap();
    assert!((0.0..3000.0).contains(&ms), "back {ms} ms after {ended}");
    evs[0].clone()
}

/// Both screens wait for a switch with source `id` standing by, not opened.
fn standing_by(c: &mut Client, id: &str) {
    let st = c.state();
    for o in ["VIRTUAL-1", "VIRTUAL-2"] {
        assert_eq!(output(&st, o)["standby"], json!(id), "{o}: {st}");
        assert_eq!(content(&st, o), "", "{o} shows something: proved nothing");
    }
    never_opened(c, id);
}

/// A scene that takes `load_ms` to its first frame.
fn slow_scene(name: &str, load_ms: u64) -> String {
    let dir = common::synthetic_scene(name, &Default::default());
    set_load_ms(s(&dir), load_ms);
    s(&dir).to_string()
}

/// A cut of both screens to `to` → its corr.
fn cut_both(c: &mut Client, to: Value) -> Value {
    c.ok("transition", json!({"outputs": "out:*", "to": to, "effect_id": null, "align": "now"}))["corr"].clone()
}

/// Everything a restore brings back but the skipped screen's picture: each screen's wallpaper with
/// its volume, speed and loop, the playlist's place, the pause.
fn restored(c: &mut Client) -> Value {
    let mut v = json!({"paused": c.get("player.paused")});
    for o in ["VIRTUAL-1", "VIRTUAL-2"] {
        for prop in ["path", "gain.user", "speed", "loop"] {
            v[o][prop] = c.get(&format!("cur:{o}.{prop}"));
        }
        v[o]["group"] = c.get(&format!("out:{o}.group"));
    }
    let p = program(&c.state(), "prog:main");
    for f in ["path", "index", "order", "history", "mode", "outputs", "key"] {
        v["program"][f] = p[f].clone();
    }
    v
}

/// A start for one screen's switch brings back what a full restore does (the other screen's
/// wallpaper, volumes, speeds, the playlist and its place, the pause), and only the wallpaper about
/// to be replaced isn't opened, before the switch or after it.
#[test]
fn a_start_for_a_switch_skips_only_the_wallpaper_it_replaces() {
    let Some(sup) = Sup::start(&[]) else {
        return;
    };
    let items = [prog_clip("sk_a", 10.0), prog_clip("sk_b", 10.0)];
    let (other, new) = (prog_clip("sk_other", 10.0), prog_clip("sk_new", 10.0));
    let mut c = sup.client();
    c.ok("set", json!({"path": "out:VIRTUAL-2.group", "value": "s2"}));
    let id = c.create(json!({"path": other, "loop": true, "speed": 1.5}));
    c.show("lay:VIRTUAL-2:main", &id);
    c.ok("set", json!({"path": format!("{id}.gain.user"), "value": -7.0}));
    let list: Vec<&str> = items.iter().map(String::as_str).collect();
    create_program(
        &mut c,
        &list,
        json!({"mode": "timer", "interval_ms": 3_600_000, "outputs": "outs:all", "key": "name:A"}),
    );
    c.ok("program.play", json!({"id": "prog:main", "index": 1}));
    wait_state(&mut c, Duration::from_secs(10), |st| {
        program(st, "prog:main")["phase"] == "playing"
            && playing(st, &items[1]).is_some_and(|(_, n)| n["time_pos"].as_f64().unwrap_or(0.0) >= 1.0)
    });
    c.ok("set", json!({"path": "cur:VIRTUAL-1.gain.user", "value": -12.0}));
    c.ok("set", json!({"path": "player.paused", "value": true}));

    let (sup, _) = start_again(sup, c, &["--restore"], &[]);
    let mut c = sup.client();
    wait_state(&mut c, Duration::from_secs(10), |st| {
        ["VIRTUAL-1", "VIRTUAL-2"].iter().all(|o| !content(st, o).is_empty())
    });
    let full = restored(&mut c);
    assert_eq!(full["VIRTUAL-1"]["path"], json!(items[1]), "the full restore: {full}");
    assert_eq!(full["VIRTUAL-1"]["gain.user"], json!(-12.0), "{full}");
    assert_eq!((&full["paused"], &full["program"]["path"]), (&json!(true), &json!(items[1])), "{full}");

    let follows = ["--restore", "--switch-follows", "outs:all"];
    let (sup, _) = start_again(sup, c, &follows, &[NO_DEADLINE]);
    let mut c = sup.client();
    let st = wait_state(&mut c, Duration::from_secs(10), |st| !content(st, "VIRTUAL-2").is_empty());
    let kept = content(&st, "VIRTUAL-2");
    assert_eq!(restored(&mut c), full);
    let (skipped, node) = playing(&st, &items[1]).expect("its node is restored");
    assert_eq!(output(&st, "VIRTUAL-1")["pending"], json!(skipped), "{st}");
    assert_eq!(node["ready"], json!(false), "{node}");
    assert_eq!((opens(&mut c, &kept), opens(&mut c, &skipped)), (1, 0), "only the other screen's opens");

    c.ok(
        "transition",
        json!({"outputs": "outs:all", "to": {"path": new, "loop": true}, "effect_id": null, "align": "now"}),
    );
    let st = wait_state(&mut c, Duration::from_secs(10), |st| {
        let on = content(st, "VIRTUAL-1");
        !on.is_empty() && playing(st, &items[1]).is_none()
    });
    assert_eq!(st["graph"][content(&st, "VIRTUAL-1")]["path"], json!(new), "{st}");
    assert_eq!(content(&st, "VIRTUAL-2"), kept, "the other screen plays on");
    assert_eq!(output(&st, "VIRTUAL-1")["standby"], Value::Null, "{st}");
    never_opened(&mut c, &skipped);
    assert_eq!(c.get("player.paused"), json!(true));
}

/// The switch a start was for goes wrong after the player took it (its file won't open): the
/// wallpaper it was to replace is back on every screen where it was, never an empty desktop.
#[test]
fn a_failed_switch_brings_the_skipped_wallpaper_back() {
    let Some((sup, id, saved)) = skipped_on_both(&prog_clip("sf_a", 10.0), &[NO_DEADLINE]) else {
        return;
    };
    let mut c = sup.client();
    c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"path": "/nonexistent/clip.mp4"}, "effect_id": null, "align": "now"}),
    );
    wait_back(&sup, &mut c, &id, saved);
    soon_back(&mut c, "transition.failed", &id);
    assert_eq!(c.logs("snapshot.skipped_back").len(), 1);
    wait_state(&mut c, Duration::from_secs(5), |st| sources(st).len() == 1); // nothing left of the switch
    // an ordinary wallpaper again: the next switch replaces it
    let next = prog_clip("sf_b", 10.0);
    c.ok("transition", json!({"outputs": "out:*", "to": {"path": next}, "effect_id": null, "align": "now"}));
    wait_state(&mut c, Duration::from_secs(10), |st| {
        playing(st, &next).is_some_and(|(b, _)| content(st, "VIRTUAL-1") == b)
            && !st["graph"].as_object().unwrap().contains_key(&id)
    });
}

/// `id` was put on screen once, by one opening: neither gone and back nor flashed up twice.
fn shown_once(c: &mut Client, id: &str) {
    assert_eq!(opens(c, id), 1);
    let shown = c.logs("snapshot.pending_shown");
    assert_eq!(shown.iter().filter(|e| e["id"] == id).count(), 1, "{shown:?}");
}

/// A switch to something slow: about a second after the start the old wallpaper is on screen where
/// it was, and the switch goes on from it, once, with the effect asked for.
#[test]
fn a_slow_switch_shows_the_skipped_wallpaper_meanwhile() {
    let Some((sup, id, saved)) = skipped_on_both(&prog_clip("sl_a", 10.0), &[]) else {
        return;
    };
    let slow = slow_scene("sup-skipped-slow", 9_000);
    let mut c = sup.client();
    c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"kind": "scene", "path": slow}, "effect_id": "fade",
               "duration_ms": 500, "align": "now"}),
    );
    wait_back(&sup, &mut c, &id, saved);
    assert!(c.logs("transition.started").is_empty(), "the scene loaded already: proved nothing");
    let opened = c.logs("snapshot.skipped_opened");
    let after = opened[0]["t_mono_ms"].as_f64().unwrap()
        - c.logs("snapshot.skipped")[0]["t_mono_ms"].as_f64().unwrap();
    assert!((900.0..2000.0).contains(&after), "opened {after} ms after the restore");
    let st = wait_state(&mut c, Duration::from_secs(20), |st| {
        for o in ["VIRTUAL-1", "VIRTUAL-2"] {
            assert_ne!(content(st, o), "", "{o} is empty: {st}");
        }
        !st["graph"].as_object().unwrap().contains_key(&id)
    });
    for o in ["VIRTUAL-1", "VIRTUAL-2"] {
        assert_eq!(st["graph"][content(&st, o)]["path"], json!(slow), "{o}: {st}");
    }
    let started = c.logs("transition.started");
    assert_eq!(started.len(), 1, "{started:?}");
    assert_eq!(started[0]["effect_id"], json!("fade"), "{started:?}");
    shown_once(&mut c, &id);
}

/// While a slow switch loads for an empty screen, "Sound from" goes by the switch's wallpaper, also
/// once the old, soundless one opens to stand in: another screen isn't raised for it before it shows.
/// On screen it counts, and the switch's own takes the sound when it comes.
#[test]
fn a_slow_switch_and_its_stand_in_are_heard_as_they_show() {
    use liascape_player::scene::synthetic::SyntheticSpec;
    let Some(sup) = sup_scenes(&[]) else { return };
    let scene = |name: &str, has_audio, load_ms| {
        let spec = SyntheticSpec { has_audio, load_ms, load_busy: true, ..Default::default() };
        s(&common::synthetic_scene(name, &spec)).to_string()
    };
    let (old, other) = (scene("sup-stand-old", false, 0), scene("sup-stand-other", true, 0));
    let mut c = sup.client();
    c.ok("set", json!({"path": "out:VIRTUAL-2.group", "value": "s2"}));
    c.ok(
        "set",
        json!({"path": "player.sound_from", "value":
            {"order": ["VIRTUAL-1", "VIRTUAL-2"], "screens": ["VIRTUAL-1", "VIRTUAL-2"]}}),
    );
    let a = c.create(json!({"kind": "scene", "path": old}));
    let x = c.create(json!({"kind": "scene", "path": other}));
    c.show("lay:VIRTUAL-1:main", &a);
    c.show("lay:VIRTUAL-2:main", &x);
    wait_state(&mut c, Duration::from_secs(20), |st| {
        [&a, &x].iter().all(|id| st["graph"][*id]["ready"] == json!(true))
    });
    scene("sup-stand-old", false, 4000);
    scene("sup-stand-other", true, 2000);
    let new = scene("sup-stand-new", true, 9000);
    let (sup, _) = start_again(
        sup,
        c,
        &["--restore", "--switch-follows", "outs:all"],
        &[("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", "1")],
    );
    let mut c = sup.client();
    let (a, _) = playing(&c.state(), &old).expect("the old one is restored");
    c.ok("set", json!({"path": format!("{a}.loudness_lufs"), "value": -96.0}));
    c.ok(
        "transition",
        json!({"outputs": "outs:all", "to": {"kind": "scene", "path": new}, "effect_id": null}),
    );
    let heard = |st: &Value| st["graph"][content(st, "VIRTUAL-2")]["gain"]["heard"].as_f64();
    let opened = std::cell::Cell::new(0);
    wait_state(&mut c, Duration::from_secs(15), |st| {
        if !content(st, "VIRTUAL-1").is_empty() {
            return true;
        }
        if !content(st, "VIRTUAL-2").is_empty() {
            assert_eq!(heard(st), Some(-96.0), "VIRTUAL-2 is raised for a stand-in not there yet: {st}");
            opened.set(opened.get() + 1);
        }
        false
    });
    assert!(opened.get() > 5, "VIRTUAL-2 never showed beside the empty screen: proved nothing");
    assert_eq!(c.logs("snapshot.skipped_opened").len(), 1);
    let on = content(&c.state(), "VIRTUAL-1");
    if on != a {
        let why = ["snapshot.", "worker.", "scene."].map(|k| c.logs(k));
        panic!("{on} came before the stand-in {a}: {why:?}");
    }
    wait_state(&mut c, Duration::from_secs(3), |st| heard(st) == Some(0.0));
    let st = wait_state(&mut c, Duration::from_secs(20), |st| {
        let on = content(st, "VIRTUAL-1");
        st["graph"][on]["path"] == json!(new) && heard(st) == Some(-96.0)
    });
    // the state leaves a gain at 0 out
    let own = st["graph"][content(&st, "VIRTUAL-1")]["gain"]["heard"].as_f64();
    assert_eq!(own.unwrap_or(0.0), 0.0, "{st}");
}

/// A switch that shows in time: the old wallpaper is never opened, not when its time comes either.
#[test]
fn a_fast_switch_never_opens_the_skipped_wallpaper() {
    let Some((sup, id, _)) = skipped_on_both(&prog_clip("sq_a", 10.0), &[(OPENS_AFTER, "4000")]) else {
        return;
    };
    let new = prog_clip("sq_b", 10.0);
    let mut c = sup.client();
    cut_both(&mut c, json!({"path": new, "loop": true}));
    let st = wait_state(&mut c, Duration::from_secs(4), |st| !content(st, "VIRTUAL-1").is_empty());
    assert_eq!(st["graph"][content(&st, "VIRTUAL-1")]["path"], json!(new), "{st}");
    std::thread::sleep(Duration::from_millis(4500));
    let st = c.state();
    for o in ["VIRTUAL-1", "VIRTUAL-2"] {
        assert_eq!(st["graph"][content(&st, o)]["path"], json!(new), "{o}: {st}");
    }
    assert!(!st["graph"].as_object().unwrap().contains_key(&id), "the old one is gone: {st}");
    never_opened(&mut c, &id);
    assert!(c.logs("snapshot.skipped_opened").is_empty());
}

/// The old wallpaper can't be opened either when its time comes (its file is gone): it is given up,
/// and the slow switch goes on to its own picture.
#[test]
fn a_dead_skipped_wallpaper_leaves_a_slow_switch_alone() {
    let clip = std::env::temp_dir().join(format!("liascape-sup-dead-{}.mp4", std::process::id()));
    std::fs::copy(prog_clip("sd_a", 10.0), &clip).unwrap();
    let Some((sup, id, _)) = skipped_on_both(s(&clip), &[(OPENS_AFTER, "3000")]) else {
        let _ = std::fs::remove_file(&clip);
        return;
    };
    std::fs::remove_file(&clip).unwrap();
    let slow = slow_scene("sup-skipped-dead", 7_000);
    let mut c = sup.client();
    assert_eq!(opens(&mut c, &id), 0, "opened before its file went: proved nothing");
    cut_both(&mut c, json!({"kind": "scene", "path": slow}));
    let st = wait_state(&mut c, Duration::from_secs(20), |st| {
        ["VIRTUAL-1", "VIRTUAL-2"].iter().all(|o| !content(st, o).is_empty())
    });
    assert_eq!(st["graph"][content(&st, "VIRTUAL-1")]["path"], json!(slow), "{st}");
    let failed = c.logs("snapshot.pending_failed");
    assert!(failed.iter().any(|e| e["id"] == json!(id)), "it was never tried: {failed:?}");
    assert_eq!(c.logs("transition.started").len(), 1);
}

/// The same with a playlist's item as the old wallpaper: the playlist doesn't put its next item in
/// the slow switch's place, now or once its wait after a failure is over.
#[test]
fn a_dead_playlist_item_leaves_a_slow_switch_alone() {
    let Some(sup) = sup_scenes(&[]) else {
        return;
    };
    let clip = sup.root.join("dead-item.mp4");
    std::fs::copy(prog_clip("si_a", 10.0), &clip).unwrap();
    let good = prog_clip("si_b", 10.0);
    let mut c = sup.client();
    create_program(
        &mut c,
        &[s(&clip), &good],
        json!({"mode": "timer", "interval_ms": 3_600_000, "key": "name:A"}),
    );
    c.ok("program.play", json!({"id": "prog:main", "index": 0}));
    wait_state(&mut c, Duration::from_secs(10), |st| program(st, "prog:main")["phase"] == "playing");
    let env = [("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", "1"), (OPENS_AFTER, "3000")];
    let (sup, _) = start_again(sup, c, &["--restore", "--switch-follows", "out:*"], &env);
    std::fs::remove_file(&clip).unwrap();
    let slow = slow_scene("sup-skipped-dead-item", 9_000);
    let mut c = sup.client();
    let st = c.state();
    let (id, _) = playing(&st, s(&clip)).expect("the item's node is restored");
    assert_eq!(program(&st, "prog:main")["path"], json!(s(&clip)), "the playlist isn't on it: {st}");
    cut_both(&mut c, json!({"kind": "scene", "path": slow}));
    let st = wait_state(&mut c, Duration::from_secs(20), |st| {
        ["VIRTUAL-1", "VIRTUAL-2"].iter().all(|o| !content(st, o).is_empty())
    });
    assert_eq!(st["graph"][content(&st, "VIRTUAL-1")]["path"], json!(slow), "{st}");
    let failed = c.logs("snapshot.pending_failed");
    assert!(failed.iter().any(|e| e["id"] == json!(id)), "it was never tried: {failed:?}");
    assert!(c.logs("program.requested").is_empty(), "the playlist switched");
    wait_state(&mut c, Duration::from_secs(5), |st| program(st, "prog:main")["phase"] == "idle");
}

/// A switch whose wallpaper never comes and never fails (a file that gives nothing: a FIFO nobody
/// writes to): the old wallpaper is on screen from about a second after the start, and stays there
/// when the player gives the switch up after 10 s.
#[test]
fn a_timed_out_switch_brings_the_skipped_wallpaper_back() {
    let Some((sup, id, saved)) = skipped_on_both(&prog_clip("st_a", 10.0), &[]) else {
        return;
    };
    let stuck = sup.root.join("stuck.mp4");
    let name = std::ffi::CString::new(s(&stuck)).unwrap();
    assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0, "mkfifo");
    // both ends held: opening it never blocks, reading it always does
    let _held = std::fs::OpenOptions::new().read(true).write(true).open(&stuck).unwrap();
    let mut c = sup.client();
    cut_both(&mut c, json!({"path": s(&stuck)}));
    wait_back(&sup, &mut c, &id, saved);
    assert!(c.logs("transition.failed").is_empty(), "back only at the timeout");
    let on_screen = |c: &mut Client| {
        let st = c.state();
        for o in ["VIRTUAL-1", "VIRTUAL-2"] {
            assert_eq!(content(&st, o), id, "{o}: {st}");
        }
    };
    let t = Instant::now();
    while c.logs("transition.failed").is_empty() {
        on_screen(&mut c);
        assert!(t.elapsed() < Duration::from_secs(20), "never given up: {}", c.state());
        std::thread::sleep(Duration::from_millis(20));
    }
    let reason = c.logs("transition.failed")[0]["reason"].as_str().unwrap_or("").to_string();
    assert!(reason.contains("no first frame"), "no timeout: proved nothing: {reason}");
    for _ in 0..25 {
        on_screen(&mut c);
        std::thread::sleep(Duration::from_millis(20));
    }
    shown_once(&mut c, &id);
}

/// A switch cancelled while its wallpaper loads: before the old one's time it is back at once,
/// where it was; after it, it is on screen already and stays.
#[test]
fn a_cancelled_switch_brings_the_skipped_wallpaper_back() {
    for late in [false, true] {
        let env = if late { vec![] } else { vec![NO_DEADLINE] };
        let Some((sup, id, saved)) = skipped_on_both(&prog_clip("sx_a", 10.0), &env) else {
            return;
        };
        let slow = slow_scene("sup-skipped-cancel", 60_000);
        let mut c = sup.client();
        let corr = cut_both(&mut c, json!({"kind": "scene", "path": slow}));
        if late {
            wait_back(&sup, &mut c, &id, saved);
            c.ok("cancel", json!({"corr": corr}));
            std::thread::sleep(Duration::from_millis(500));
            let st = c.state();
            for o in ["VIRTUAL-1", "VIRTUAL-2"] {
                assert_eq!(content(&st, o), id, "{o}: {st}");
            }
        } else {
            std::thread::sleep(Duration::from_millis(300));
            standing_by(&mut c, &id);
            c.ok("cancel", json!({"corr": corr}));
            wait_back(&sup, &mut c, &id, saved);
            soon_back(&mut c, "transition.cancelled", &id);
        }
        shown_once(&mut c, &id);
        assert!(playing(&c.state(), &slow).is_none(), "the cancelled wallpaper is gone");
    }
}

/// A newer switch of the same screens takes over from one still loading: the old wallpaper stays
/// skipped, its time doesn't move (it opens as long after the start as with one switch), and a third
/// switch replaces it.
#[test]
fn a_replaced_switch_leaves_the_skipped_wallpapers_time_alone() {
    let Some((sup, id, saved)) = skipped_on_both(&prog_clip("sw_a", 10.0), &[(OPENS_AFTER, "5000")]) else {
        return;
    };
    let (first, second) = (slow_scene("sup-skipped-first", 60_000), slow_scene("sup-skipped-second", 60_000));
    let new = prog_clip("sw_b", 10.0);
    let mut c = sup.client();
    cut_both(&mut c, json!({"kind": "scene", "path": first}));
    std::thread::sleep(Duration::from_millis(1500));
    cut_both(&mut c, json!({"kind": "scene", "path": second}));
    std::thread::sleep(Duration::from_millis(300));
    assert!(playing(&c.state(), &first).is_none(), "the first switch still runs: proved nothing");
    standing_by(&mut c, &id);
    wait_back(&sup, &mut c, &id, saved);
    let opened = c.logs("snapshot.skipped_opened")[0]["t_mono_ms"].as_f64().unwrap();
    let after = opened - c.logs("snapshot.skipped")[0]["t_mono_ms"].as_f64().unwrap();
    assert!((4900.0..6000.0).contains(&after), "opened {after} ms after the restore");
    cut_both(&mut c, json!({"path": new, "loop": true}));
    let st = wait_state(&mut c, Duration::from_secs(10), |st| {
        !st["graph"].as_object().unwrap().contains_key(&id)
    });
    for o in ["VIRTUAL-1", "VIRTUAL-2"] {
        assert_eq!(st["graph"][content(&st, o)]["path"], json!(new), "{o}: {st}");
    }
    shown_once(&mut c, &id);
}

/// A newer switch of one of the two screens the first was for: that screen gets the newer one's
/// wallpaper, the other its old one back at once, where it was.
#[test]
fn a_switch_of_some_screens_brings_the_skipped_wallpaper_back_on_the_others() {
    let Some((sup, id, saved)) = skipped_on_both(&prog_clip("so_a", 10.0), &[NO_DEADLINE]) else {
        return;
    };
    let slow = slow_scene("sup-skipped-some", 60_000);
    let new = prog_clip("so_b", 10.0);
    let mut c = sup.client();
    cut_both(&mut c, json!({"kind": "scene", "path": slow}));
    std::thread::sleep(Duration::from_millis(300));
    standing_by(&mut c, &id);
    c.ok(
        "transition",
        json!({"outputs": "out:VIRTUAL-1", "to": {"path": new, "loop": true}, "effect_id": null, "align": "now"}),
    );
    wait_back_on(&sup, &mut c, &["VIRTUAL-2"], &id, saved);
    soon_back(&mut c, "transition.cancelled", &id);
    let st = wait_state(&mut c, Duration::from_secs(10), |st| !content(st, "VIRTUAL-1").is_empty());
    assert_eq!(st["graph"][content(&st, "VIRTUAL-1")]["path"], json!(new), "{st}");
    let shown = c.logs("snapshot.pending_shown");
    assert_eq!(shown[0]["outputs"], json!(["VIRTUAL-2"]), "the old one flashed on the other screen");
    shown_once(&mut c, &id);
    std::thread::sleep(Duration::from_millis(500));
    let st = c.state();
    assert_eq!(content(&st, "VIRTUAL-2"), id, "it stays: {st}");
}

/// A switch of every screen, one of which plays on: it brings its effect, and a cancel in the
/// middle of that takes the new picture off the other screen again, whose skipped wallpaper is back.
#[test]
fn a_switch_cancelled_mid_effect_brings_the_skipped_wallpaper_back() {
    let Some(sup) = Sup::start(&[]) else {
        return;
    };
    let (old, other, new) = (prog_clip("se_a", 10.0), prog_clip("se_other", 10.0), prog_clip("se_new", 10.0));
    let mut c = sup.client();
    c.ok("set", json!({"path": "out:VIRTUAL-2.group", "value": "s2"}));
    for (o, path) in [("VIRTUAL-1", &old), ("VIRTUAL-2", &other)] {
        let id = c.create(json!({"path": path, "loop": true}));
        c.show(&format!("lay:{o}:main"), &id);
        wait_state(&mut c, Duration::from_secs(10), |st| {
            st["graph"][&id]["time_pos"].as_f64().unwrap_or(0.0) >= 1.0
        });
    }
    let follows = ["--restore", "--switch-follows", "outs:all"];
    let (sup, snap) = start_again(sup, c, &follows, &[NO_DEADLINE]);
    let on = snap["outputs"]["VIRTUAL-1"]["content"].as_str().unwrap();
    let saved = snap["sources"][on]["position"].as_f64().unwrap();
    let mut c = sup.client();
    let st = wait_state(&mut c, Duration::from_secs(10), |st| !content(st, "VIRTUAL-2").is_empty());
    let (kept, (id, _)) = (content(&st, "VIRTUAL-2"), playing(&st, &old).unwrap());
    let corr = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"path": new, "loop": true}, "effect_id": "fade",
               "duration_ms": 8000, "align": "now"}),
    )["corr"]
        .clone();
    wait_state(&mut c, Duration::from_secs(10), |st| st["transitions"][0]["phase"] == "running");
    std::thread::sleep(Duration::from_millis(300)); // ticks with the effect on both layers
    assert_ne!(content(&c.state(), "VIRTUAL-1"), "", "no effect there: proved nothing");
    never_opened(&mut c, &id);
    c.ok("cancel", json!({"corr": corr}));
    wait_back_on(&sup, &mut c, &["VIRTUAL-1"], &id, saved);
    soon_back(&mut c, "transition.cancelled", &id);
    assert_eq!(content(&c.state(), "VIRTUAL-2"), kept, "the other screen plays on");
}

/// A switch the player refuses changes nothing, so the wallpaper it was to replace opens at once.
#[test]
fn a_refused_switch_opens_the_skipped_wallpaper() {
    let Some((sup, id, saved)) = skipped_on_both(&prog_clip("sr_a", 10.0), &[NO_DEADLINE]) else {
        return;
    };
    let mut c = sup.client();
    assert_eq!(opens(&mut c, &id), 0, "open before the switch: proved nothing");
    let r = c
        .call("transition", json!({"outputs": "out:*", "to": {"kind": "snapshot", "path": "/nowhere"}, "effect_id": null}))
        .unwrap();
    assert_eq!(r["ok"], json!(false), "{r}");
    wait_back(&sup, &mut c, &id, saved);
    shown_once(&mut c, &id);
}

/// No switch ever comes (the backend that started the player died): the wallpaper opens by itself.
#[test]
fn a_skipped_wallpaper_opens_when_no_switch_comes() {
    let wait = [(OPENS_AFTER, "1500")];
    let Some((sup, id, saved)) = skipped_on_both(&prog_clip("sn_a", 10.0), &wait) else {
        return;
    };
    let mut c = sup.client();
    wait_back(&sup, &mut c, &id, saved);
    let why: Vec<Value> = c.logs("snapshot.skipped_opened").iter().map(|e| e["why"].clone()).collect();
    assert_eq!(why, [json!("no_switch")]);
}

/// A playlist whose first item won't open: the wallpaper stands in while the playlist waits to try
/// its next one, which then replaces it.
#[test]
fn a_skipped_wallpaper_stands_in_for_a_playlists_broken_item() {
    let Some((sup, id, saved)) = skipped_on_both(&prog_clip("sp_a", 10.0), &[NO_DEADLINE]) else {
        return;
    };
    let good = prog_clip("sp_b", 10.0);
    let mut c = sup.client();
    create_program(
        &mut c,
        &["/nonexistent/clip.mp4", &good],
        json!({"mode": "timer", "interval_ms": 3_600_000, "key": "name:B"}),
    );
    c.ok("program.play", json!({"id": "prog:main", "index": 0}));
    wait_state(&mut c, Duration::from_secs(8), |st| content(st, "VIRTUAL-1") == id);
    let at = c.get(&format!("{id}.time_pos")).as_f64().unwrap();
    assert!(at >= saved - 0.2, "back at {at}, saved at {saved}");
    wait_state(&mut c, Duration::from_secs(15), |st| {
        playing(st, &good).is_some_and(|(b, _)| content(st, "VIRTUAL-1") == b)
            && !st["graph"].as_object().unwrap().contains_key(&id)
    });
}

/// Playlist `name:A` at its second item past 1.5 s, then the player started again for a switch.
fn skipped_playlist(tag: &str) -> Option<(Sup, String, f64)> {
    let sup = Sup::start(&[])?;
    let items = [prog_clip(&format!("{tag}_a"), 10.0), prog_clip(&format!("{tag}_b"), 10.0)];
    let list: Vec<&str> = items.iter().map(String::as_str).collect();
    let mut c = sup.client();
    create_program(&mut c, &list, json!({"mode": "timer", "interval_ms": 3_600_000, "key": "name:A"}));
    c.ok("program.play", json!({"id": "prog:main", "index": 1}));
    wait_state(&mut c, Duration::from_secs(10), |st| {
        program(st, "prog:main")["phase"] == "playing"
            && playing(st, &items[1]).is_some_and(|(_, n)| n["time_pos"].as_f64().unwrap_or(0.0) >= 1.5)
    });
    let (sup, snap) = start_again(sup, c, &["--restore", "--switch-follows", "out:*"], &[NO_DEADLINE]);
    let saved = snap["outputs"]["VIRTUAL-1"]["content"].as_str().unwrap();
    let position = snap["sources"][saved]["position"].as_f64().unwrap();
    assert!(position >= 1.5, "{snap}");
    Some((sup, items[1].clone(), position))
}

/// A Play that resumes the very playlist the restored wallpaper belongs to starts no switch: the
/// wallpaper opens at once, where it was.
#[test]
fn a_resumed_play_opens_the_skipped_wallpaper_where_it_was() {
    let Some((sup, item, saved)) = skipped_playlist("rp") else {
        return;
    };
    let mut c = sup.client();
    let (id, _) = playing(&c.state(), &item).unwrap();
    assert_eq!(opens(&mut c, &id), 0, "open before the Play: proved nothing");
    let r = c.ok("program.play", json!({"id": "prog:main", "from": "resume"}));
    assert_eq!((&r["resumed"], &r["path"]), (&json!(true), &json!(item)), "{r}");
    let st = wait_state(&mut c, Duration::from_secs(8), |st| {
        content(st, "VIRTUAL-1") == id && st["graph"][&id]["ready"] == json!(true)
    });
    let at = st["graph"][&id]["time_pos"].as_f64().unwrap();
    assert!((saved - 0.2..saved + 5.0).contains(&at), "at {at}, saved at {saved}");
    assert!(c.logs("transition.").is_empty(), "no switch");
    shown_once(&mut c, &id);
}

/// Another playlist's Play replaces a playlist whose wallpaper was never opened: that playlist's
/// own place stays where it was saved, not at the start of its item.
#[test]
fn a_skipped_playlist_keeps_its_resume_point() {
    let Some((mut sup, item, saved)) = skipped_playlist("kp") else {
        return;
    };
    let mut c = sup.client();
    let (id, _) = playing(&c.state(), &item).unwrap();
    let new = prog_clip("kp_new", 10.0);
    c.ok("set", json!({"path": "prog:main.key", "value": "name:B"}));
    c.ok("set", json!({"path": "prog:main.items", "value": [prog_item(&new)]}));
    c.ok("program.play", json!({"id": "prog:main", "from": "start"}));
    wait_state(&mut c, Duration::from_secs(10), |st| {
        playing(st, &new).is_some_and(|(b, _)| content(st, "VIRTUAL-1") == b)
    });
    never_opened(&mut c, &id);
    quit(&mut sup, c);
    let file = state_file(&sup, "resume.json");
    let points = file["points"].as_array().cloned().unwrap_or_default();
    let point = points.iter().find(|e| e[0] == "name:A").unwrap_or_else(|| panic!("no point: {file}"));
    assert_eq!(point[1]["path"], json!(item), "{file}");
    let at = point[1]["time_pos"].as_f64().unwrap();
    assert!((at - saved).abs() < 0.2, "at {at}, saved at {saved}: {file}");
}

/// A crash while the switch still loads: the wallpaper it replaces is on disk beside it, the
/// restarted player (started without `--switch-follows`: it opens what it restores) goes on with the
/// switch's wallpaper, and brings the old one back when that one never comes.
#[test]
fn a_crash_while_the_switch_loads_keeps_the_skipped_wallpaper() {
    let clip = prog_clip("sc_a", 10.0);
    let env = [NO_DEADLINE, ("LIASCAPE_PLAYER_TEST_PENDING_TIMEOUT_MS", "2500")];
    let Some((mut sup, _, saved)) = skipped_on_both(&clip, &env) else {
        return;
    };
    let slow = common::synthetic_scene("sup-skipped-load", &Default::default());
    set_load_ms(s(&slow), 60_000);
    let mut c = sup.client();
    c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"kind": "scene", "path": s(&slow)}, "effect_id": null, "align": "now"}),
    );
    let snap = sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
        let src = sn["outputs"]["VIRTUAL-1"]["content"].as_str().unwrap_or("");
        sn["sources"][src]["path"] == s_json(&slow)
    });
    let standby = snap["outputs"]["VIRTUAL-1"]["standby"].as_str().unwrap_or("");
    assert_eq!(snap["sources"][standby]["path"], json!(clip), "the old wallpaper is lost: {snap}");
    drop(c);
    sup.crash(libc::SIGSEGV);
    let args = std::fs::read_to_string(format!("/proc/{}/cmdline", sup.pid)).unwrap();
    assert!(args.contains("--restore") && !args.contains("--switch-follows"), "{args}");
    let mut c = sup.client();
    let st = c.state();
    let (a, _) = playing(&st, &clip).expect("the old wallpaper is restored too");
    let (b, _) = playing(&st, s(&slow)).expect("the switch's wallpaper is restored");
    let out = output(&st, "VIRTUAL-1");
    assert_eq!((&out["pending"], &out["standby"]), (&json!(b), &json!(a)), "{out}");
    wait_back(&sup, &mut c, &a, saved);
}

/// A screen that had its own wallpaper follows the others again after the restore and before the
/// switch: it is one of the skipped wallpaper's screens from then on. The old wallpaper is back there
/// too, on a cancel before its time and beside a slow switch, and in the snapshot meanwhile.
#[test]
fn a_screen_that_joins_during_the_wait_gets_the_skipped_wallpaper_too() {
    for late in [false, true] {
        let Some(sup) = sup_scenes(&[]) else {
            return;
        };
        let clip = prog_clip("sj_a", 10.0);
        let own = slow_scene("sup-skipped-own", 0);
        let mut c = sup.client();
        c.ok("set", json!({"path": "out:VIRTUAL-2.group", "value": "s2"}));
        for (o, props) in [
            ("VIRTUAL-1", json!({"path": clip, "loop": true})),
            ("VIRTUAL-2", json!({"kind": "scene", "path": own})),
        ] {
            let id = c.create(props);
            c.show(&format!("lay:{o}:main"), &id);
            wait_state(&mut c, Duration::from_secs(10), |st| {
                let n = &st["graph"][&id];
                n["ready"] == json!(true)
                    && (o == "VIRTUAL-2" || n["time_pos"].as_f64().unwrap_or(0.0) >= 1.0)
            });
        }
        // its own wallpaper has no picture yet when it leaves it
        set_load_ms(&own, 60_000);
        let at = if late { "5000" } else { NO_DEADLINE.1 };
        let env = [("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", "1"), (OPENS_AFTER, at)];
        let (sup, snap) = start_again(sup, c, &["--restore", "--switch-follows", "outs:all"], &env);
        let on = snap["outputs"]["VIRTUAL-1"]["content"].as_str().unwrap();
        let saved = snap["sources"][on]["position"].as_f64().unwrap();
        let mut c = sup.client();
        let (id, _) = playing(&c.state(), &clip).unwrap();
        c.ok("set", json!({"path": "out:VIRTUAL-2.group", "value": "all"}));
        let slow = slow_scene("sup-skipped-join", 60_000);
        let corr = c.ok(
            "transition",
            json!({"outputs": "outs:all", "to": {"kind": "scene", "path": slow}, "effect_id": null, "align": "now"}),
        )["corr"]
            .clone();
        standing_by(&mut c, &id);
        let snap = sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
            let b = sn["outputs"]["VIRTUAL-2"]["content"].as_str().unwrap_or("");
            sn["sources"][b]["path"] == slow
        });
        let kept = snap["outputs"]["VIRTUAL-2"]["standby"].as_str().unwrap_or("");
        assert_eq!(snap["sources"][kept]["path"], json!(clip), "{snap}");
        if late {
            wait_back(&sup, &mut c, &id, saved);
            assert!(c.logs("transition.cancelled").is_empty(), "the switch is over: proved nothing");
        } else {
            c.ok("cancel", json!({"corr": corr}));
            wait_back(&sup, &mut c, &id, saved);
            soon_back(&mut c, "transition.cancelled", &id);
        }
        shown_once(&mut c, &id);
    }
}

/// A monitor plugged in while the switch loads joins it: the skipped wallpaper is back there too.
#[test]
fn a_screen_plugged_in_during_the_wait_gets_the_skipped_wallpaper_too() {
    let Some((sup, id, saved)) = skipped_on_both(&prog_clip("sh_a", 10.0), &[NO_DEADLINE]) else {
        return;
    };
    let slow = slow_scene("sup-skipped-plug", 60_000);
    let mut c = sup.client();
    let corr = cut_both(&mut c, json!({"kind": "scene", "path": slow}));
    c.ok("headless.add_output", json!({"name": "VIRTUAL-3", "width": 320, "height": 180}));
    standing_by(&mut c, &id);
    assert_eq!(output(&c.state(), "VIRTUAL-3")["standby"], json!(id));
    c.ok("cancel", json!({"corr": corr}));
    wait_back_on(&sup, &mut c, &["VIRTUAL-1", "VIRTUAL-2", "VIRTUAL-3"], &id, saved);
    shown_once(&mut c, &id);
}

/// The player crashes while a cold Play loads its first item, which then never shows: the old
/// wallpaper stands in, the playlist isn't taken for replaced by it and goes on to its next item.
/// With no other item it stays on that one, to try it again; another client's switch still ends it.
#[test]
fn a_playlist_goes_on_after_its_first_item_is_lost_in_a_crash() {
    for alone in [false, true] {
        let env = [NO_DEADLINE, ("LIASCAPE_PLAYER_TEST_PENDING_TIMEOUT_MS", "2500")];
        let Some((mut sup, _, saved)) = skipped_on_both(&prog_clip("sg_a", 10.0), &env) else {
            return;
        };
        let (slow, good) = (slow_scene("sup-skipped-lost", 60_000), prog_clip("sg_b", 10.0));
        let items = if alone { vec![slow.as_str()] } else { vec![slow.as_str(), good.as_str()] };
        let mut c = sup.client();
        create_program(&mut c, &items, json!({"mode": "timer", "interval_ms": 3_600_000, "key": "name:B"}));
        c.ok("program.play", json!({"id": "prog:main", "index": 0}));
        sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
            let b = sn["outputs"]["VIRTUAL-1"]["content"].as_str().unwrap_or("");
            sn["sources"][b]["path"] == slow && sn["programs"][0]["current_path"] == slow
        });
        drop(c);
        sup.crash(libc::SIGSEGV);
        let mut c = sup.client();
        let st = c.state();
        assert_eq!(program(&st, "prog:main")["path"], json!(slow), "not restored on it: {st}");
        let (a, _) = playing(&st, &prog_clip("sg_a", 10.0)).expect("the old wallpaper is restored too");
        if alone {
            wait_back(&sup, &mut c, &a, saved);
            // well past the tick the old wallpaper stops being a skipped one
            std::thread::sleep(Duration::from_millis(700));
            assert!(c.logs("program.idle").is_empty(), "taken for another client's switch");
            let other = prog_clip("sg_c", 10.0);
            cut_both(&mut c, json!({"path": other, "loop": true}));
            wait_state(&mut c, Duration::from_secs(10), |st| program(st, "prog:main")["phase"] == "idle");
            let idle = c.logs("program.idle");
            assert_eq!(idle[0]["shown"], json!(other), "{idle:?}");
        } else {
            wait_state(&mut c, Duration::from_secs(20), |st| {
                let p = program(st, "prog:main");
                p["path"] == good && p["phase"] == "playing" && st["graph"][content(st, "VIRTUAL-1")]["path"] == good
            });
            assert_eq!(c.logs("snapshot.skipped_back").len(), 1, "the old one never stood in: proved nothing");
            assert!(c.logs("program.idle").is_empty());
        }
    }
}

/// `VIRTUAL-1` and `VIRTUAL-2` side by side on one canvas.
fn side_by_side() -> [Value; 2] {
    [json!([0.0, 0.0, 1.0, 1.0, 2.0, 1.0]), json!([1.0, 0.0, 1.0, 1.0, 2.0, 1.0])]
}

/// The skipped wallpaper lies as `a` (each screen's `span`, the `fit`), then a switch to the scene
/// `slow` that brings `b` is on its way, on disk too.
fn relaid_switch(sup: &Sup, slow: &str, a: &([Value; 2], &str), b: &([Value; 2], &str)) {
    let mut c = sup.client();
    let spans = |v: &[Value; 2]| json!({"VIRTUAL-1": v[0], "VIRTUAL-2": v[1]});
    c.ok("outputs.span", json!({"spans": spans(&a.0)}));
    c.ok("set", json!({"path": "lay:*:main.fit", "value": a.1}));
    c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"kind": "scene", "path": slow}, "effect_id": null, "align": "now",
               "spans": spans(&b.0), "fit": b.1}),
    );
    sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
        let o = &sn["outputs"]["VIRTUAL-1"];
        sn["sources"][o["content"].as_str().unwrap_or("")]["path"] == slow && o["standby"].is_string()
    });
}

/// Both screens' `span` and `fit`.
fn laid(c: &mut Client) -> ([Value; 2], String) {
    let span = ["VIRTUAL-1", "VIRTUAL-2"].map(|o| c.get(&format!("out:{o}.span")));
    let fit = ["VIRTUAL-1", "VIRTUAL-2"].map(|o| c.get(&format!("lay:{o}:main.fit")));
    assert_eq!(fit[0], fit[1]);
    (span, fit[0].as_str().unwrap().to_string())
}

/// The player crashes while a wallpaper with another layout loads, and that one never shows: the old
/// one is back in the layout it had, across the screens or on each of them.
#[test]
fn a_crash_brings_the_old_wallpaper_back_in_its_own_place() {
    let across = (side_by_side(), "fill");
    let whole = ([Value::Null, Value::Null], "stretch");
    for (a, b) in [(&across, &whole), (&whole, &across)] {
        let env = [NO_DEADLINE, ("LIASCAPE_PLAYER_TEST_PENDING_TIMEOUT_MS", "2500")];
        let Some((mut sup, _, saved)) = skipped_on_both(&prog_clip("sb_a", 10.0), &env) else {
            return;
        };
        relaid_switch(&sup, &slow_scene("sup-skipped-relaid", 60_000), a, b);
        sup.crash(libc::SIGSEGV);
        let mut c = sup.client();
        assert_eq!(laid(&mut c), (b.0.clone(), b.1.to_string()), "the switch's own layout");
        let (id, _) = playing(&c.state(), &prog_clip("sb_a", 10.0)).expect("the old one is restored");
        wait_back(&sup, &mut c, &id, saved);
        assert_eq!(laid(&mut c), (a.0.clone(), a.1.to_string()), "back in the lost one's layout");
    }
}

/// After such a crash the screens don't stay empty while the new wallpaper loads again: the old one
/// shows in its own layout about a second after the restart, still saved beside the new one, which
/// then takes its place.
#[test]
fn a_crash_shows_the_old_wallpaper_beside_a_slow_one() {
    let clip = prog_clip("sw_a", 10.0);
    let (a, b) = ((side_by_side(), "fill"), ([Value::Null, Value::Null], "stretch"));
    let Some((mut sup, _, saved)) = skipped_on_both(&clip, &[]) else {
        return;
    };
    let slow = slow_scene("sup-skipped-again", 60_000);
    relaid_switch(&sup, &slow, &a, &b);
    set_load_ms(&slow, 9_000);
    sup.crash(libc::SIGSEGV);
    let mut c = sup.client();
    let st = c.state();
    let (old, _) = playing(&st, &clip).expect("the old one is restored");
    let (new, _) = playing(&st, &slow).expect("the new one is restored");
    wait_back(&sup, &mut c, &old, saved);
    assert_eq!(laid(&mut c), (a.0.clone(), a.1.to_string()));
    let on = output(&c.state(), "VIRTUAL-1");
    assert_eq!((&on["pending"], &on["standby"]), (&json!(new), &json!(old)), "the new one loaded: proved nothing");
    let sn = sup.wait_snapshot(SNAPSHOT_WAIT, |sn| sn["sources"][&old]["path"] == clip);
    let on = &sn["outputs"]["VIRTUAL-1"];
    assert_eq!((&on["content"], &on["standby"]), (&json!(new), &json!(old)), "{sn}");
    assert_eq!((&on["props"]["span"], &on["layer"]["fit"]), (&Value::Null, &json!("stretch")), "{sn}");
    assert_eq!((&on["standby_layout"]["span"], &on["standby_layout"]["fit"]), (&a.0[0], &json!("fill")), "{sn}");
    wait_state(&mut c, Duration::from_secs(20), |st| {
        for o in ["VIRTUAL-1", "VIRTUAL-2"] {
            assert_ne!(content(st, o), "", "{o} is empty: {st}");
        }
        content(st, "VIRTUAL-1") == new && !st["graph"].as_object().unwrap().contains_key(&old)
    });
    assert_eq!(laid(&mut c), (b.0.clone(), b.1.to_string()), "in the old one's layout");
}

/// Both screens' skipped `clip` on VIRTUAL-2 again and standing by on VIRTUAL-1, whose own switch to
/// the scene `slow` is on its way, on disk too. → the clip's saved position.
fn waits_on_one_screen(sup: &Sup, clip: &str, slow: &str) -> f64 {
    let mut c = sup.client();
    let to = json!({"kind": "scene", "path": slow});
    c.ok("transition", json!({"outputs": "out:VIRTUAL-1", "to": to, "effect_id": null, "align": "now"}));
    let sn = sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
        let on = |o: &str| sn["outputs"][o]["content"].as_str().unwrap_or("").to_string();
        let path = |o: &str| sn["sources"][on(o)]["path"].clone();
        path("VIRTUAL-1") == slow && path("VIRTUAL-2") == clip
            && sn["outputs"]["VIRTUAL-1"]["standby"] == json!(on("VIRTUAL-2"))
    });
    sn["sources"][sn["outputs"]["VIRTUAL-2"]["content"].as_str().unwrap()]["position"].as_f64().unwrap()
}

/// The player crashes while a wallpaper loads for one screen and the other shows the old one: the old
/// one is back on both about a second later, not only where it showed.
#[test]
fn a_crash_shows_the_old_wallpaper_on_the_one_screen_that_waits() {
    let clip = prog_clip("sx_a", 10.0);
    let Some((mut sup, _, _)) = skipped_on_both(&clip, &[]) else {
        return;
    };
    let slow = slow_scene("sup-skipped-one", 60_000);
    let saved = waits_on_one_screen(&sup, &clip, &slow);
    set_load_ms(&slow, 9_000);
    sup.crash(libc::SIGSEGV);
    let mut c = sup.client();
    let (old, _) = playing(&c.state(), &clip).expect("the old one is restored");
    wait_back(&sup, &mut c, &old, saved);
    let on = output(&c.state(), "VIRTUAL-1");
    assert_eq!(on["standby"], json!(old), "the new one loaded: proved nothing");
    wait_state(&mut c, Duration::from_secs(20), |st| {
        assert_eq!(content(st, "VIRTUAL-2"), old, "{st}");
        assert_ne!(content(st, "VIRTUAL-1"), "", "{st}");
        st["graph"][content(st, "VIRTUAL-1")]["path"] == slow
    });
}

/// A start for a switch of the screen that shows the old wallpaper, while it stands by on the other
/// one: the other screen still gets it meanwhile.
#[test]
fn a_start_for_a_switch_keeps_what_stands_by_on_another_screen() {
    let clip = prog_clip("sy_a", 10.0);
    let Some((sup, _, _)) = skipped_on_both(&clip, &[]) else {
        return;
    };
    let slow = slow_scene("sup-skipped-two", 60_000);
    waits_on_one_screen(&sup, &clip, &slow);
    set_load_ms(&slow, 9_000);
    let c = sup.client();
    let env = [("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", "1")];
    let (sup, _) = start_again(sup, c, &["--restore", "--switch-follows", "out:VIRTUAL-2"], &env);
    let mut c = sup.client();
    let (old, _) = playing(&c.state(), &clip).expect("the old one is restored");
    let new = prog_clip("sy_b", 10.0);
    c.ok(
        "transition",
        json!({"outputs": "out:VIRTUAL-2", "to": {"path": new, "loop": true}, "effect_id": null, "align": "now"}),
    );
    wait_state(&mut c, Duration::from_secs(8), |st| {
        let on = content(st, "VIRTUAL-1");
        assert_ne!(st["graph"][&on]["path"], json!(slow), "empty until the slow one came");
        on == old && st["graph"][content(st, "VIRTUAL-2")]["path"] == new
    });
}

/// The old wallpaper stands in for a playlist's lost item when the player restarts again, in a pause:
/// the playlist is still on that item, and tries again once the pause ends.
#[test]
fn a_restart_while_the_old_wallpaper_stands_in_keeps_the_playlist() {
    let clip = prog_clip("sz_a", 10.0);
    let env = [NO_DEADLINE, ("LIASCAPE_PLAYER_TEST_PENDING_TIMEOUT_MS", "2500")];
    let Some((mut sup, _, _)) = skipped_on_both(&clip, &env) else {
        return;
    };
    let slow = slow_scene("sup-skipped-only", 60_000);
    let mut c = sup.client();
    create_program(&mut c, &[&slow], json!({"mode": "timer", "interval_ms": 3_600_000, "key": "name:B"}));
    c.ok("program.play", json!({"id": "prog:main", "index": 0}));
    sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
        let b = sn["outputs"]["VIRTUAL-1"]["content"].as_str().unwrap_or("");
        sn["sources"][b]["path"] == slow && sn["programs"][0]["current_path"] == slow
    });
    drop(c);
    sup.crash(libc::SIGSEGV);
    let mut c = sup.client();
    let (a, _) = playing(&c.state(), &clip).expect("the old wallpaper is restored");
    wait_state(&mut c, Duration::from_secs(10), |st| content(st, "VIRTUAL-1") == a);
    c.ok("set", json!({"path": "player.paused", "value": true}));
    sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
        let on = sn["outputs"]["VIRTUAL-1"]["content"].as_str().unwrap_or("");
        sn["player"]["paused"] == json!(true) && sn["sources"][on]["path"] == clip
    });
    drop(c);
    sup.crash(libc::SIGSEGV);
    let mut c = sup.client();
    std::thread::sleep(Duration::from_millis(2500));
    let p = program(&c.state(), "prog:main");
    assert_eq!(p["path"], json!(slow), "the playlist stopped: {p}");
    assert!(c.logs("program.restore_mismatch").is_empty());
    assert!(c.logs("program.requested").is_empty(), "it switched in the pause");
    c.ok("set", json!({"path": "player.paused", "value": false}));
    let t = Instant::now();
    while c.logs("program.requested").is_empty() {
        assert!(t.elapsed() < Duration::from_secs(10), "it never tries again: {}", c.state());
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(c.logs("program.idle").is_empty());
}

/// The player crashes while another client's wallpaper loads over a playlist's: the playlist goes on
/// if that one never comes, and ends as without the crash once it shows.
#[test]
fn a_crash_while_another_clients_switch_loads_keeps_the_playlist() {
    for comes in [false, true] {
        let Some(sup) = sup_scenes(&[]) else {
            return;
        };
        let items = [prog_clip("sv_a", 10.0), prog_clip("sv_b", 10.0)];
        let mut c = sup.client();
        create_program(
            &mut c,
            &[&items[0], &items[1]],
            json!({"mode": "timer", "interval_ms": 3_600_000, "key": "name:A"}),
        );
        c.ok("program.play", json!({"id": "prog:main", "index": 0}));
        wait_state(&mut c, Duration::from_secs(10), |st| program(st, "prog:main")["phase"] == "playing");
        let mut env = vec![("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", "1"), NO_DEADLINE];
        if !comes {
            env.push(("LIASCAPE_PLAYER_TEST_PENDING_TIMEOUT_MS", "2500"));
        }
        let (mut sup, _) = start_again(sup, c, &["--restore", "--switch-follows", "out:*"], &env);
        let slow = slow_scene("sup-skipped-other", 60_000);
        let mut c = sup.client();
        cut_both(&mut c, json!({"kind": "scene", "path": slow}));
        sup.wait_snapshot(SNAPSHOT_WAIT, |sn| {
            let o = &sn["outputs"]["VIRTUAL-1"];
            sn["sources"][o["content"].as_str().unwrap_or("")]["path"] == slow && o["standby"].is_string()
        });
        drop(c);
        if comes {
            set_load_ms(&slow, 3_000);
        }
        sup.crash(libc::SIGSEGV);
        let mut c = sup.client();
        std::thread::sleep(Duration::from_millis(500));
        let st = c.state();
        assert_eq!(content(&st, "VIRTUAL-1"), "", "it shows already: proved nothing");
        assert_eq!(program(&st, "prog:main")["path"], json!(items[0]), "the playlist stopped: {st}");
        if comes {
            wait_state(&mut c, Duration::from_secs(20), |st| {
                st["graph"][content(st, "VIRTUAL-1")]["path"] == slow && program(st, "prog:main")["phase"] == "idle"
            });
            continue;
        }
        wait_state(&mut c, Duration::from_secs(10), |st| st["graph"][content(st, "VIRTUAL-1")]["path"] == items[0]);
        std::thread::sleep(Duration::from_millis(500));
        assert!(c.logs("program.idle").is_empty(), "taken for the other client's");
        assert_eq!(program(&c.state(), "prog:main")["phase"], "playing");
        c.ok("program.next", json!({"id": "prog:main"}));
        wait_state(&mut c, Duration::from_secs(10), |st| st["graph"][content(st, "VIRTUAL-1")]["path"] == items[1]);
    }
}
