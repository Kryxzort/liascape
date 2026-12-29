//! The runtime + command API end to end. Every test spawns the real binary —
//! `liascape-player serve --no-supervise --headless --outputs 640x360@60,320x180@60 --clock
//! stepped --ao null` — with a temp `XDG_RUNTIME_DIR` / `XDG_STATE_HOME` (never the real
//! ones), talks JSON lines over its socket, and kills the child on drop (also on panic).
//! `--no-supervise`: the spawned process *is* the compositor (pid checks, lock
//! owner, SIGTERM); supervision has its own suite (`tests/supervise.rs`). Skips (prints
//! `SKIP: …`) only without an EGL device or a `transitions/` catalogue — fails instead
//! under `LIASCAPE_REQUIRE_GPU=1` (`common::skip_gpu`).
//!
//! One server at a time (a process-wide lock): parallel 1080p decoders starve each other
//! and the teardown-timing test measures the loop itself.

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use common::pw::PrivatePw;
use common::{ClipSpec, ensure_clip, headless_gl};
use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_liascape-player");
static SERIAL: Mutex<()> = Mutex::new(());
static N: AtomicU32 = AtomicU32::new(0);
/// `liascape_player::supervise::EXIT_NO_COMPOSITOR` (black-box: spelled out).
const EXIT_NO_COMPOSITOR: i32 = 5;

// ---------------------------------------------------------------- server + client

struct Serve {
    child: Option<Child>,
    root: PathBuf,
    sock: PathBuf,
    _serial: Option<MutexGuard<'static, ()>>,
}

/// `LIASCAPE_REQUIRE_GPU=1` turns a skip into a failure (`common::skip_gpu`).
fn can_run() -> bool {
    headless_gl().is_some() && common::catalogue_dir().is_some()
}

fn new_root() -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "liascape-api-{}-{}",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("run")).unwrap();
    std::fs::create_dir_all(root.join("state")).unwrap();
    root
}

/// Kill the child if the spawning test thread goes away without its `Drop` (an abort,
/// a killed test run): `PR_SET_PDEATHSIG` — no stray `serve` ever outlives its test.
fn die_with_parent(c: &mut Command) {
    use std::os::unix::process::CommandExt;
    // Hermetic VRAM — the low-VRAM rule never sees this machine's real GPU (a test
    // that drives it sets `fake:<file>` after this).
    c.env("LIASCAPE_PLAYER_VRAM_PROBE", "none");
    // Hermetic power: a laptop running the suite on its battery still prewarms.
    c.env("LIASCAPE_PLAYER_POWER_SUPPLY_DIR", "/nonexistent");
    unsafe {
        c.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            Ok(())
        });
    }
}

fn serve_cmd(root: &Path, extra: &[&str]) -> Command {
    let mut c = Command::new(BIN);
    die_with_parent(&mut c);
    common::private_shader_cache(&mut c, root);
    c.args([
        "serve",
        "--no-supervise",
        "--headless",
        "--outputs",
        "640x360@60,320x180@60",
        "--clock",
        "stepped",
        "--ao",
        "null",
    ])
    .args(extra)
    .env("XDG_RUNTIME_DIR", root.join("run"))
    .env("XDG_STATE_HOME", root.join("state"))
    .env("XDG_CONFIG_HOME", root.join("config"))
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::from(
        std::fs::File::create(
            root.join(format!("stderr-{}.log", N.fetch_add(1, Ordering::Relaxed))),
        )
        .unwrap(),
    ));
    c
}

impl Serve {
    fn start() -> Option<Serve> {
        Serve::start_with(&[])
    }

    fn start_with(extra: &[&str]) -> Option<Serve> {
        let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        if !can_run() {
            return None;
        }
        let root = new_root();
        Some(Serve::spawn_in(root, extra, Some(serial)))
    }

    fn spawn_in(root: PathBuf, extra: &[&str], serial: Option<MutexGuard<'static, ()>>) -> Serve {
        Serve::spawn_env(root, extra, &[], serial)
    }

    /// [`Serve::spawn_in`] with extra environment variables for the child.
    fn spawn_env(
        root: PathBuf,
        extra: &[&str],
        env: &[(&str, &Path)],
        serial: Option<MutexGuard<'static, ()>>,
    ) -> Serve {
        Serve::spawn_env_without(root, extra, env, &[], serial)
    }

    /// [`Serve::spawn_env`] that also removes `unset` from the child's environment.
    fn spawn_env_without(
        root: PathBuf,
        extra: &[&str],
        env: &[(&str, &Path)],
        unset: &[&str],
        serial: Option<MutexGuard<'static, ()>>,
    ) -> Serve {
        let mut cmd = serve_cmd(&root, extra);
        for (k, v) in env {
            cmd.env(k, v);
        }
        for k in unset {
            cmd.env_remove(k);
        }
        let child = cmd.spawn().expect("spawn liascape-player serve");
        let sock = root.join("run/liascape/liascape-player.sock");
        let mut s = Serve {
            child: Some(child),
            root,
            sock,
            _serial: serial,
        };
        s.wait_up();
        s
    }

    fn wait_up(&mut self) {
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(15) {
            if UnixStream::connect(&self.sock).is_ok() {
                return;
            }
            if let Some(st) = self.child.as_mut().unwrap().try_wait().unwrap() {
                panic!("serve exited early ({st}): {}", self.stderr());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!("serve socket never came up: {}", self.stderr());
    }

    fn stderr(&self) -> String {
        let mut out = String::new();
        if let Ok(rd) = std::fs::read_dir(&self.root) {
            for e in rd.flatten() {
                if e.file_name().to_string_lossy().starts_with("stderr") {
                    out.push_str(&std::fs::read_to_string(e.path()).unwrap_or_default());
                }
            }
        }
        out
    }

    fn client(&self) -> Client {
        Client::connect(&self.sock)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    /// Kill the server and start it again on the same root (socket, state) with `extra` and `env`.
    fn respawn(&mut self, extra: &[&str], env: &[(&str, &Path)]) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        let mut cmd = serve_cmd(&self.root, extra);
        for (k, v) in env {
            cmd.env(k, v);
        }
        self.child = Some(cmd.spawn().expect("spawn liascape-player serve"));
        self.wait_up();
    }

    /// A failing test's evidence, printed before the server is killed: whether `serve` is still
    /// alive (a dead player and a stalled one fail the same "no response"), the tail of its
    /// stderr and of its event log.
    fn print_failure_story(&mut self) {
        let status = match self.child.as_mut().map(|c| c.try_wait()) {
            Some(Ok(None)) => "alive".to_string(),
            Some(Ok(Some(st))) => format!("EXITED ({st})"),
            Some(Err(e)) => format!("unknown ({e})"),
            None => "already reaped".to_string(),
        };
        let tail = |text: &str, n: usize| {
            let lines: Vec<&str> = text.lines().collect();
            lines[lines.len().saturating_sub(n)..].join("\n")
        };
        eprintln!("--- player at the failure: {status}");
        eprintln!("--- player stderr (tail):\n{}", tail(&self.stderr(), 30));
        let log = self
            .root
            .join("state/liascape/liascape-player/events.jsonl");
        if let Ok(text) = std::fs::read_to_string(&log) {
            eprintln!("--- player event log (tail):\n{}", tail(&text, 30));
        }
    }

    /// Wait for the child to exit on its own (after `quit`).
    fn wait_exit(&mut self, timeout: Duration) -> Option<std::process::ExitStatus> {
        let t = Instant::now();
        while t.elapsed() < timeout {
            if let Some(st) = self.child.as_mut().unwrap().try_wait().unwrap() {
                return Some(st);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        None
    }
}

impl Drop for Serve {
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.print_failure_story();
        }
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

struct Client {
    w: UnixStream,
    r: BufReader<UnixStream>,
    id: u64,
    events: std::collections::VecDeque<Value>,
}

impl Client {
    fn connect(sock: &Path) -> Client {
        let w = UnixStream::connect(sock).expect("connect");
        w.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        let r = BufReader::new(w.try_clone().unwrap());
        Client {
            w,
            r,
            id: 0,
            events: Default::default(),
        }
    }

    fn read_msg(&mut self) -> Option<Value> {
        let mut line = String::new();
        match self.r.read_line(&mut line) {
            Ok(0) => None,
            Ok(_) => Some(serde_json::from_str(&line).unwrap_or_else(|e| {
                panic!("server sent non-JSON {line:?}: {e}");
            })),
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => None,
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => None,
            // A unix socket closed with our unread bytes still queued reports a reset
            // after the data it did send: a disconnect.
            Err(e) if e.kind() == std::io::ErrorKind::ConnectionReset => None,
            Err(e) => panic!("read: {e}"),
        }
    }

    /// One request → its full response object (events seen meanwhile are queued).
    fn call(&mut self, cmd: &str, args: Value) -> Value {
        self.id += 1;
        let id = self.id;
        let line = json!({"id": id, "cmd": cmd, "args": args}).to_string();
        self.w.write_all(line.as_bytes()).unwrap();
        self.w.write_all(b"\n").unwrap();
        loop {
            let m = self
                .read_msg()
                .unwrap_or_else(|| panic!("no response to {cmd} {line}"));
            if m.get("event").is_some() {
                self.events.push_back(m);
            } else if m["id"] == json!(id) {
                return m;
            } else {
                panic!("response for another id: {m}");
            }
        }
    }

    fn ok(&mut self, cmd: &str, args: Value) -> Value {
        let r = self.call(cmd, args.clone());
        assert_eq!(r["ok"], json!(true), "{cmd} {args} failed: {r}");
        r["result"].clone()
    }

    /// Every request in ONE write (the server handles them in one dispatch, ≤ 32 per wake)
    /// → their results, in order; each must succeed.
    fn ok_batch(&mut self, reqs: &[(&str, Value)]) -> Vec<Value> {
        let first = self.id + 1;
        let mut out = String::new();
        for (cmd, args) in reqs {
            self.id += 1;
            out.push_str(&json!({"id": self.id, "cmd": cmd, "args": args}).to_string());
            out.push('\n');
        }
        self.w.write_all(out.as_bytes()).unwrap();
        let mut results = Vec::new();
        for id in first..=self.id {
            loop {
                let m = self
                    .read_msg()
                    .unwrap_or_else(|| panic!("no response to id {id}"));
                if m.get("event").is_some() {
                    self.events.push_back(m);
                    continue;
                }
                assert_eq!(m["id"], json!(id), "responses out of order: {m}");
                assert_eq!(m["ok"], json!(true), "request {id} failed: {m}");
                results.push(m["result"].clone());
                break;
            }
        }
        results
    }

    fn err(&mut self, cmd: &str, args: Value) -> Value {
        let r = self.call(cmd, args.clone());
        assert_eq!(r["ok"], json!(false), "{cmd} {args} should fail: {r}");
        r["error"].clone()
    }

    fn step(&mut self, ms: u64) {
        let r = self.call("step", json!({ "ms": ms }));
        if r["ok"] != json!(true) {
            // A step timeout names the source and what it waits for; its story is in the
            // log (the source's events, the seek/frame order) — keep it with the failure.
            let probe = self.call("probe", json!({"name": "sources"}));
            let logs = self.call("logs", json!({"limit": 300}));
            panic!("step {ms} failed: {r}\nsources: {probe}\nlogs: {logs}");
        }
    }

    /// Every event received so far (queued + whatever is already buffered).
    fn drain_events(&mut self) -> Vec<Value> {
        self.w
            .set_read_timeout(Some(Duration::from_millis(50)))
            .unwrap();
        while let Some(m) = self.read_msg() {
            if m.get("event").is_some() {
                self.events.push_back(m);
            }
        }
        self.w
            .set_read_timeout(Some(Duration::from_secs(30)))
            .unwrap();
        self.events.drain(..).collect()
    }

    /// Step `ms` at a time until an event named `name` (for `corr`, if given) has arrived.
    fn step_until_event(&mut self, ms: u64, max_steps: u32, name: &str, corr: &str) -> Vec<Value> {
        let mut seen = Vec::new();
        for _ in 0..max_steps {
            self.step(ms);
            seen.extend(self.events.drain(..));
            if seen.iter().any(|e| e["event"] == name && e["corr"] == corr) {
                return seen;
            }
        }
        panic!("no {name} for {corr} within {max_steps} steps of {ms} ms; saw {seen:?}");
    }
}

// ---------------------------------------------------------------- helpers

fn png_pixel(path: &Path, x: u32, y: u32) -> [u8; 4] {
    let dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()));
    let mut rd = dec.read_info().unwrap();
    let mut buf = vec![0; rd.output_buffer_size().unwrap()];
    let info = rd.next_frame(&mut buf).unwrap();
    let i = ((y * info.width + x) * 4) as usize;
    [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]]
}

/// Row `y` of the PNG at `path`: one decode for all its pixels.
fn png_row(path: &Path, y: u32) -> Vec<[u8; 4]> {
    let dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()));
    let mut rd = dec.read_info().unwrap();
    let mut buf = vec![0; rd.output_buffer_size().unwrap()];
    let info = rd.next_frame(&mut buf).unwrap();
    let row = (info.width * 4) as usize;
    let from = y as usize * row;
    buf[from..from + row].chunks(4).map(|p| [p[0], p[1], p[2], p[3]]).collect()
}

fn near(got: [u8; 4], want: [u8; 3], tol: u8, what: &str) {
    for c in 0..3 {
        assert!(
            got[c].abs_diff(want[c]) <= tol,
            "{what}: {got:?} vs {want:?} ± {tol}"
        );
    }
}

fn color(c: &mut Client, rgb: [u8; 3]) -> String {
    let r = c.ok(
        "create",
        json!({"kind": "source", "props": {"kind": "color", "color": rgb}}),
    );
    r["id"].as_str().unwrap().to_string()
}

fn show_all(c: &mut Client, id: &str) {
    c.ok("set", json!({"path": "lay:*:main.content", "value": id}));
}

fn names(evs: &[Value], corr: &str) -> Vec<String> {
    evs.iter()
        .filter(|e| e["corr"] == corr)
        .map(|e| e["event"].as_str().unwrap_or("").to_string())
        .collect()
}

/// A red → blue colour transition over `out:*` (fade, `ms`), stepped to `transition.done`
/// (subscribes `c` to `transition.` to see it).
fn color_transition(c: &mut Client, ms: u32) -> (String, Vec<Value>) {
    c.ok("subscribe", json!({"topics": ["transition."]}));
    let a = color(c, [255, 0, 0]);
    show_all(c, &a);
    c.step(16);
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"kind": "color", "color": [0, 0, 255]},
               "effect_id": "fade", "duration_ms": ms}),
    );
    let corr = r["corr"].as_str().expect("transition → {corr}").to_string();
    let evs = c.step_until_event(16, 200, "transition.done", &corr);
    (corr, evs)
}

const RED_3S: ClipSpec = ClipSpec::Solid {
    rgb: [255, 0, 0],
    secs: 3.0,
    tone_hz: 440.0,
    tone_dbfs: -20.0,
};
const BLUE_3S: ClipSpec = ClipSpec::Solid {
    rgb: [0, 0, 255],
    secs: 3.0,
    tone_hz: 660.0,
    tone_dbfs: -20.0,
};
const RED_10S: ClipSpec = ClipSpec::Solid {
    rgb: [255, 0, 0],
    secs: 10.0,
    tone_hz: 440.0,
    tone_dbfs: -20.0,
};
const BLUE_10S: ClipSpec = ClipSpec::Solid {
    rgb: [0, 0, 255],
    secs: 10.0,
    tone_hz: 660.0,
    tone_dbfs: -20.0,
};

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

// ---------------------------------------------------------------- core verbs and transitions

#[test]
fn hello_and_state() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let h = c.ok("hello", json!({}));
    let caps: Vec<&str> = h["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    for want in ["video", "image", "color", "transition", "headless"] {
        assert!(caps.contains(&want), "capabilities {caps:?} lack {want}");
    }
    assert!(h["pid"].as_u64().unwrap() > 0);
    assert_eq!(h["version"], env!("CARGO_PKG_VERSION"));
    let st = c.ok("state", json!({}));
    let g = &st["graph"];
    assert_eq!(g["out:VIRTUAL-1"]["width"], 640, "{st}");
    assert_eq!(g["out:VIRTUAL-1"]["height"], 360);
    assert_eq!(g["out:VIRTUAL-1"]["refresh_hz"], 60);
    assert_eq!(g["out:VIRTUAL-2"]["width"], 320);
    assert_eq!(g["lay:VIRTUAL-2:main"]["kind"], "layer");
    assert_eq!(st["clock"]["mode"], "stepped");
}

#[test]
fn error_shape() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let e = c.err("set", json!({"path": "nope.x", "value": 1}));
    assert_eq!(e["code"], "no_such_node", "{e}");
    assert!(!e["message"].as_str().unwrap().is_empty());
    assert!(!e["hint"].as_str().unwrap().is_empty(), "{e}");
    // A global setting broadcast to nobody is fine — but still type-checked.
    let r = c.ok("set", json!({"path": "srcs:*.gain.user", "value": -3}));
    assert_eq!(r["targets"], json!([]));
    let e = c.err("set", json!({"path": "srcs:*.speed", "value": 99}));
    assert_eq!(e["code"], "out_of_range", "{e}");
    let e = c.err("set", json!({"path": "srcs:*.nope", "value": 1}));
    assert_eq!(e["code"], "no_such_prop", "{e}");
    // An unknown verb names the verb list.
    let e = c.err("frobnicate", json!({}));
    assert_eq!(e["code"], "no_such_verb", "{e}");
    assert!(e["hint"].as_str().unwrap().contains("docs/player/modules/command-api.md"), "{e}");
    // step needs the stepped clock — it's on here; a bad arg is still bad_request.
    let e = c.err("step", json!({"ms": "x"}));
    assert_eq!(e["code"], "bad_request", "{e}");
}

#[test]
fn color_capture() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let id = color(&mut c, [0, 255, 0]);
    show_all(&mut c, &id);
    c.step(16);
    let p = srv.path("x.png");
    let r = c.ok("capture", json!({"target": "out:VIRTUAL-1", "path": s(&p)}));
    assert_eq!(r["width"], 640);
    near(png_pixel(&p, 320, 180), [0, 255, 0], 1, "VIRTUAL-1 centre");
    let p2 = srv.path("y.png");
    c.ok(
        "capture",
        json!({"target": "out:VIRTUAL-2", "path": s(&p2)}),
    );
    near(png_pixel(&p2, 160, 90), [0, 255, 0], 1, "VIRTUAL-2 centre");
    // A source captures as its own texture (a colour is 1×1).
    let p3 = srv.path("src.png");
    let r = c.ok("capture", json!({"target": id, "path": s(&p3)}));
    assert_eq!(
        (r["width"].clone(), r["height"].clone()),
        (json!(1), json!(1))
    );
    near(png_pixel(&p3, 0, 0), [0, 255, 0], 0, "source capture");
    let e = c.err("capture", json!({"target": "out:NOPE", "path": s(&p3)}));
    assert_eq!(e["code"], "no_such_node", "{e}");
    let e = c.err("capture", json!({"target": id, "path": "rel.png"}));
    assert_eq!(e["code"], "bad_request", "{e}");
}

/// `animate` moves a number on the virtual clock and reports `anim.done`; `stop` silences
/// and removes every source and empties the layers.
#[test]
fn animate_then_stop() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["anim.", "player."]}));
    let id = color(&mut c, [255, 255, 255]);
    show_all(&mut c, &id);
    c.step(16);
    let r = c.ok(
        "animate",
        json!({"path": "lay:VIRTUAL-1:main.opacity", "to": 0.0, "duration_ms": 100}),
    );
    let corr = r["corr"].as_str().unwrap().to_string();
    c.step(50);
    let v = c.ok("get", json!({"path": "lay:VIRTUAL-1:main.opacity"}))["value"]
        .as_f64()
        .unwrap();
    assert!((v - 0.5).abs() < 1e-9, "opacity at 50 of 100 ms: {v}");
    let p = srv.path("half.png");
    c.ok("capture", json!({"target": "out:VIRTUAL-1", "path": s(&p)}));
    near(
        png_pixel(&p, 320, 180),
        [127, 127, 127],
        2,
        "half-opacity white",
    );
    let evs = c.step_until_event(16, 10, "anim.done", &corr);
    assert!(evs.iter().any(|e| e["event"] == "anim.done"));
    assert_eq!(
        c.ok("get", json!({"path": "lay:VIRTUAL-1:main.opacity"}))["value"],
        json!(0.0)
    );
    // Not a number → bad_type; unknown curve → bad_request.
    let e = c.err(
        "animate",
        json!({"path": "lay:VIRTUAL-1:main.fit", "to": 1, "duration_ms": 10}),
    );
    assert_eq!(e["code"], "bad_type", "{e}");
    let e = c.err(
        "animate",
        json!({"path": "lay:VIRTUAL-1:main.opacity", "to": 1, "duration_ms": 10, "curve": "x"}),
    );
    assert_eq!(e["code"], "bad_request", "{e}");

    let r = c.ok("stop", json!({}));
    assert_eq!(r["stopping"], json!([id]));
    c.step(16);
    let st = c.ok("state", json!({}));
    assert!(st["sources"].as_array().unwrap().is_empty(), "{st}");
    assert_eq!(st["graph"]["lay:VIRTUAL-1:main"]["content"], "");
    assert!(st["graph"].get(&id).is_none(), "{st}");
}

/// The real clock: the timer drives the recipe (no `step`), events arrive in order.
#[test]
fn real_clock_transition() {
    let Some(mut srv) = Serve::start() else {
        return;
    };
    let serial = srv._serial.take();
    drop(srv);
    let srv = Serve::spawn_in(new_root(), &["--clock", "real"], serial);
    let mut c = srv.client();
    assert_eq!(c.ok("hello", json!({}))["clock"], "real");
    c.ok("subscribe", json!({"topics": ["transition."]}));
    let a = color(&mut c, [255, 0, 0]);
    show_all(&mut c, &a);
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"kind": "color", "color": [0, 0, 255]},
               "effect_id": "fade", "duration_ms": 200}),
    );
    let corr = r["corr"].as_str().unwrap().to_string();
    let t = Instant::now();
    let mut evs = Vec::new();
    while !evs.iter().any(|e: &Value| e["event"] == "transition.done") {
        assert!(t.elapsed() < Duration::from_secs(5), "no done: {evs:?}");
        evs.extend(c.drain_events());
    }
    assert_eq!(
        names(&evs, &corr),
        [
            "transition.scheduled",
            "transition.started",
            "transition.handoff",
            "transition.done"
        ]
    );
    let e = c.err("step", json!({"ms": 16}));
    assert_eq!(e["code"], "unsupported", "{e}");
    assert!(
        e["hint"].as_str().unwrap().contains("--clock stepped"),
        "{e}"
    );
    std::thread::sleep(Duration::from_millis(50));
    let p = srv.path("rt.png");
    c.ok("capture", json!({"target": "out:VIRTUAL-1", "path": s(&p)}));
    near(
        png_pixel(&p, 320, 180),
        [0, 0, 255],
        1,
        "real clock: B on screen",
    );
}

#[test]
fn transition_events_in_order() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let sub = c.ok("subscribe", json!({"topics": ["transition."]}));
    assert_eq!(sub["topics"], json!(["transition."]));
    let (corr, evs) = color_transition(&mut c, 200);
    let n: Vec<String> = names(&evs, &corr)
        .into_iter()
        .filter(|n| {
            [
                "transition.scheduled",
                "transition.started",
                "transition.handoff",
                "transition.done",
                "transition.cancelled",
                "transition.failed",
            ]
            .contains(&n.as_str())
        })
        .collect();
    assert_eq!(
        n,
        [
            "transition.scheduled",
            "transition.started",
            "transition.handoff",
            "transition.done"
        ],
        "{evs:?}"
    );
    for e in &evs {
        assert!(
            e["event"].as_str().unwrap().starts_with("transition."),
            "subscription leaked {e}"
        );
        assert!(e["t_mono_ms"].as_f64().is_some(), "{e}");
        assert!(e.get("corr").is_some(), "{e}");
    }
}

#[test]
fn logs_by_corr() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let (corr1, _) = color_transition(&mut c, 100);
    let (corr2, _) = color_transition(&mut c, 100);
    assert_ne!(corr1, corr2);
    let r = c.ok("logs", json!({"corr": corr1}));
    let evs = r["events"].as_array().unwrap();
    assert!(!evs.is_empty());
    for e in evs {
        assert_eq!(e["corr"], json!(corr1), "{e}");
    }
    let kinds: Vec<&str> = evs.iter().map(|e| e["kind"].as_str().unwrap()).collect();
    for want in [
        "transition.scheduled",
        "transition.started",
        "transition.handoff",
        "transition.done",
    ] {
        assert!(kinds.contains(&want), "{kinds:?} lacks {want}");
    }
}

#[test]
fn hotplug_mid_transition() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["transition.", "output."]}));
    let a = color(&mut c, [255, 0, 0]);
    show_all(&mut c, &a);
    c.step(16);
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"kind": "color", "color": [0, 0, 255]},
               "effect_id": "fade", "duration_ms": 500}),
    );
    let corr = r["corr"].as_str().unwrap().to_string();
    let b = r["to"].as_str().unwrap().to_string();
    c.step_until_event(16, 50, "transition.started", &corr);
    for _ in 0..5 {
        c.step(16);
    }
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-2"}));
    let st = c.ok("state", json!({}));
    assert!(st["graph"].get("out:VIRTUAL-2").is_none(), "{st}");
    let evs = c.step_until_event(16, 200, "transition.done", &corr);
    assert!(
        !names(&evs, &corr)
            .iter()
            .any(|n| n == "transition.failed" || n == "transition.cancelled"),
        "{evs:?}"
    );
    assert!(
        c.drain_events()
            .iter()
            .chain(evs.iter())
            .any(|e| e["event"] == "output.removed"),
        "no output.removed event"
    );
    c.step(16);
    let p = srv.path("v1.png");
    c.ok("capture", json!({"target": "out:VIRTUAL-1", "path": s(&p)}));
    near(png_pixel(&p, 320, 180), [0, 0, 255], 1, "VIRTUAL-1 shows B");

    c.ok(
        "headless.add_output",
        json!({"name": "VIRTUAL-3", "width": 320, "height": 180, "hz": 60}),
    );
    c.step(16);
    let got = c.ok("get", json!({"path": "lay:VIRTUAL-3:main.content"}));
    assert_eq!(got["value"], json!(b), "new output shows B");
    let p3 = srv.path("v3.png");
    c.ok(
        "capture",
        json!({"target": "out:VIRTUAL-3", "path": s(&p3)}),
    );
    near(png_pixel(&p3, 160, 90), [0, 0, 255], 1, "VIRTUAL-3 shows B");
}

// ---------------------------------------------------------------- recipe, player pause, client isolation, ctl

/// Effect ids are checked against the catalogue; the error says how to list them.
#[test]
fn unknown_effect_rejected() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let ids = c.ok("effects", json!({}));
    let ids: Vec<&str> = ids["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(ids.len() > 100 && ids.contains(&"fade"), "{ids:?}");
    let a = color(&mut c, [255, 0, 0]);
    show_all(&mut c, &a);
    let before = c.ok("state", json!({}))["graph"].clone();
    let e = c.err(
        "transition",
        json!({"outputs": "out:*", "to": {"kind": "color", "color": [0, 0, 255]},
               "effect_id": "no_such_effect_xyz", "duration_ms": 100}),
    );
    assert_eq!(e["code"], "no_such_effect", "{e}");
    assert!(e["hint"].as_str().unwrap().contains("effects"), "{e}");
    assert_eq!(
        c.ok("state", json!({}))["graph"],
        before,
        "a rejected transition changed the graph"
    );
}

/// Same command script twice → byte-identical captures; the frame is the one the
/// virtual clock says (frame-index marker).
#[test]
fn stepped_is_deterministic() {
    let Some(mut srv1) = Serve::start() else {
        return;
    };
    let clip = ensure_clip("frame_index_120", ClipSpec::FrameIndex { frames: 120 });
    let run = |srv: &Serve| -> (Vec<u8>, Vec<u8>, u8, u8) {
        let mut c = srv.client();
        let r = c.ok(
            "create",
            json!({"kind": "source", "props": {"path": s(&clip)}}),
        );
        let id = r["id"].as_str().unwrap().to_string();
        show_all(&mut c, &id);
        for _ in 0..20 {
            c.step(16); // opened at step 1 (t = 0), then 19 × 16 ms → 0.304 s → frame 9
        }
        let p1 = srv.path("d1.png");
        c.ok(
            "capture",
            json!({"target": "out:VIRTUAL-1", "path": s(&p1)}),
        );
        c.ok(
            "set",
            json!({"path": format!("{id}.position"), "value": 2.0}),
        );
        for _ in 0..3 {
            c.step(16); // t = 2.0 at the first, 2.032 at the third → frame 60
        }
        let p2 = srv.path("d2.png");
        c.ok(
            "capture",
            json!({"target": "out:VIRTUAL-1", "path": s(&p2)}),
        );
        (
            std::fs::read(&p1).unwrap(),
            std::fs::read(&p2).unwrap(),
            png_pixel(&p1, 5, 5)[0],
            png_pixel(&p2, 5, 5)[0],
        )
    };
    let (a1, a2, m1, m2) = run(&srv1);
    // The second server inherits the first's lock (no other test runs in between).
    let serial = srv1._serial.take();
    drop(srv1);
    let srv2 = Serve::spawn_in(new_root(), &[], serial);
    let (b1, b2, _, _) = run(&srv2);
    assert!(
        m1.abs_diff(9) <= 1,
        "frame marker {m1} at t=0.304 s (want 9 ± 1)"
    );
    assert!(
        m2.abs_diff(60) <= 1,
        "frame marker {m2} at t=2.032 s (want 60 ± 1)"
    );
    assert!(a1 == b1, "capture 1 differs between runs");
    assert!(a2 == b2, "capture 2 differs between runs");
}

/// A global setting sent to `srcs:*` reaches the pending B of an in-flight
/// transition (not just what's on screen), in the graph and in mpv.
#[test]
fn settings_reach_pending_b() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["transition."]}));
    let a_clip = ensure_clip("tr_red_3s", RED_3S);
    let b_clip = ensure_clip("tr_blue_10s", BLUE_10S);
    let a = c.ok(
        "create",
        json!({"kind": "source", "props": {"path": s(&a_clip), "loop": true}}),
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    show_all(&mut c, &a);
    for _ in 0..3 {
        c.step(16);
    }
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"path": s(&b_clip), "loop": true},
               "effect_id": "fade", "duration_ms": 500, "method": "full-live", "align": "end"}),
    );
    let corr = r["corr"].as_str().unwrap().to_string();
    let b = r["to"].as_str().unwrap().to_string();
    for _ in 0..5 {
        c.step(16);
    }
    let st = c.ok("state", json!({}));
    let tr = &st["transitions"][0];
    assert_eq!(tr["phase"], "waiting_start", "{st}");
    // srcs:* = what's on screen (A) + the pending B.
    let r = c.ok("set", json!({"path": "srcs:*.gain.user", "value": -6.0}));
    let mut targets: Vec<String> = r["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    targets.sort();
    let mut want = vec![a.clone(), b.clone()];
    want.sort();
    assert_eq!(targets, want);
    for id in [&a, &b] {
        let v = c.ok("get", json!({"path": format!("{id}.gain.user")}));
        assert_eq!(v["value"], json!(-6.0), "{id}");
    }
    c.step(16);
    let probe = c.ok("probe", json!({"name": "sources"}));
    let src = |p: &Value, id: &str| -> Value {
        p["sources"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == id)
            .cloned()
            .unwrap_or_else(|| panic!("{id} not in {p}"))
    };
    let pb = src(&probe, &b);
    assert_eq!(pb["gains"]["user"], json!(-6.0), "B's live source: {pb}");
    assert!(
        (pb["mpv_volume_gain"].as_f64().unwrap() - (-96.0)).abs() < 0.01,
        "pending B is silent: {pb}"
    );
    let pa = src(&probe, &a);
    assert!(
        (pa["mpv_volume_gain"].as_f64().unwrap() - (-6.0)).abs() < 0.01,
        "A at -6 dB: {pa}"
    );
    // Through A's end (3 s) and the handoff: B keeps the setting at full level.
    c.step_until_event(100, 60, "transition.done", &corr);
    c.step(16);
    let probe = c.ok("probe", json!({"name": "sources"}));
    let pb = src(&probe, &b);
    assert!(
        (pb["mpv_volume_gain"].as_f64().unwrap() - (-6.0)).abs() < 0.01,
        "B after handoff: {pb}"
    );
    assert_eq!(pb["gain_effective_db"], json!(-6.0), "{pb}");
}

/// Stepped mode composes with the recipe's `align: end`: a non-looping A reaches its end
/// on the virtual clock (`source.ended`, last frame held), and a reveal transition aligned
/// to that end starts there.
#[test]
fn stepped_align_end_reveal() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok(
        "subscribe",
        json!({"topics": ["transition.", "source.ended"]}),
    );
    let clip = ensure_clip("tr_frame_index_90", ClipSpec::FrameIndex { frames: 90 });
    let b_clip = ensure_clip("tr_blue_10s", BLUE_10S);
    let a = c.ok(
        "create",
        json!({"kind": "source", "props": {"path": s(&clip), "loop": true}}),
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    show_all(&mut c, &a);
    for _ in 0..3 {
        c.step(100); // A at 0.2 s
    }
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"path": s(&b_clip), "loop": true},
               "effect_id": "fade", "duration_ms": 300, "method": "reveal", "align": "end"}),
    );
    let corr = r["corr"].as_str().unwrap().to_string();
    // A (3 s, loop turned off by align:end) ends at its 3 s; the effect starts there.
    let evs = c.step_until_event(100, 60, "transition.started", &corr);
    let ended = evs
        .iter()
        .position(|e| e["event"] == "source.ended" && e["id"] == a)
        .expect("A's source.ended");
    let started = evs
        .iter()
        .position(|e| e["event"] == "transition.started" && e["corr"] == corr)
        .unwrap();
    assert!(ended <= started, "started before A ended: {evs:?}");
    let at = evs[started]["at_ms"].as_f64().unwrap();
    assert!(
        (at - 3000.0).abs() <= 150.0,
        "started at {at} ms, A ends at 3000: {evs:?}"
    );
    c.step_until_event(100, 30, "transition.done", &corr);
}

/// A speed-up inside the last D of an `align:end` wait / a global speed change
/// mid-effect, real libmpv on the virtual clock: a 1.5 s full-live fade aligned to the end
/// of a 3 s A, A sped up 4× (`srcs:*.speed`, the backend's global path) 300 ms into the
/// effect — the effect is compressed and hands off at A's new end. Failure it catches: a
/// handoff at the requested 1.5 s, ~0.9 s after A ended (A frozen on its last frame meanwhile).
#[test]
fn align_end_speed_up_mid_effect_hands_off_at_a_end() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["transition."]}));
    let a = create_src(
        &mut c,
        json!({"path": s(&ensure_clip("tr_red_3s", RED_3S)), "loop": true}),
    );
    show_all(&mut c, &a);
    for _ in 0..3 {
        c.step(100);
    }
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"path": s(&ensure_clip("tr_blue_10s", BLUE_10S)), "loop": true},
               "effect_id": "fade", "duration_ms": 1500, "method": "full-live", "align": "end"}),
    );
    let corr = r["corr"].as_str().unwrap().to_string();
    let evs = c.step_until_event(16, 300, "transition.started", &corr);
    let started = evs
        .iter()
        .find(|e| e["event"] == "transition.started")
        .unwrap()["at_ms"]
        .as_f64()
        .unwrap();
    for _ in 0..19 {
        c.step(16);
    }
    let now = c.ok("state", json!({}))["clock"]["now_ms"]
        .as_f64()
        .unwrap();
    let tp = get(&mut c, &format!("{a}.time_pos"))["result"]["value"]
        .as_f64()
        .unwrap();
    let t = c.ok("set", json!({"path": "srcs:*.speed", "value": 4.0}));
    assert!(
        t["targets"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x == &json!(a)),
        "{t}"
    );
    let a_end = now + (3.0 - tp) / 4.0 * 1000.0;
    let evs = c.step_until_event(16, 300, "transition.handoff", &corr);
    let handoff = evs
        .iter()
        .find(|e| e["event"] == "transition.handoff")
        .unwrap()["at_ms"]
        .as_f64()
        .unwrap();
    assert!(
        (handoff - a_end).abs() <= 40.0,
        "handoff {:+.0} ms vs A's end (effect started at {started:.0}, A sped up at {now:.0}, \
         time_pos {tp:.3}; RED: the full 1.5 s)",
        handoff - a_end
    );
    c.step_until_event(16, 100, "transition.done", &corr);
}

/// Finds `id` in a `probe sources` reply.
fn probe_source<'a>(probe: &'a Value, id: &str) -> &'a Value {
    probe["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == id)
        .unwrap_or_else(|| panic!("{id} not in {probe}"))
}

/// Player-level pause freezes the Animator and `Transitions` — a
/// full-live transition's effect progress, both sides' `gain.xfade` and both sides'
/// `time_pos` all stay exactly where they were through a full second of stepped time,
/// and both are *effectively* paused (`probe sources`) even though neither side's own
/// `paused` node prop ever changes (full-live never pauses either side). (d):
/// `player.paused` is reflected in `get`, `state` and `probe sources` throughout. On
/// resume the transition continues forward from where it paused (never restarts) and
/// completes normally.
#[test]
fn player_pause_freezes_full_live_transition() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["transition."]}));
    let a_clip = ensure_clip("tr_red_10s", RED_10S);
    let b_clip = ensure_clip("tr_blue_10s", BLUE_10S);
    let a = c.ok(
        "create",
        json!({"kind": "source", "props": {"path": s(&a_clip), "loop": true}}),
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    show_all(&mut c, &a);
    for _ in 0..5 {
        c.step(16);
    }

    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"path": s(&b_clip), "loop": true},
               "effect_id": "fade", "duration_ms": 2000, "method": "full-live",
               "align": "now"}),
    );
    let corr = r["corr"].as_str().unwrap().to_string();
    let b = r["to"].as_str().unwrap().to_string();
    c.step_until_event(16, 60, "transition.started", &corr);
    let fx = content(&mut c, "VIRTUAL-1");

    // Advance to ~50% progress.
    loop {
        let p = get(&mut c, &format!("{fx}.progress"))["result"]["value"]
            .as_f64()
            .unwrap();
        if p >= 0.45 {
            break;
        }
        c.step(32);
    }

    let progress_before = get(&mut c, &format!("{fx}.progress"))["result"]["value"]
        .as_f64()
        .unwrap();
    let a_gain_before = get(&mut c, &format!("{a}.gain.xfade"))["result"]["value"].clone();
    let b_gain_before = get(&mut c, &format!("{b}.gain.xfade"))["result"]["value"].clone();
    let a_pos_before = get(&mut c, &format!("{a}.time_pos"))["result"]["value"].clone();
    let b_pos_before = get(&mut c, &format!("{b}.time_pos"))["result"]["value"].clone();

    c.ok("set", json!({"path": "player.paused", "value": true}));

    // (d) visible via get/state/probe sources.
    assert_eq!(get(&mut c, "player.paused")["result"]["value"], json!(true));
    let st = c.ok("state", json!({}));
    assert_eq!(st["graph"]["player"]["paused"], json!(true), "{st}");
    let probe = c.ok("probe", json!({"name": "sources"}));
    for id in [&a, &b] {
        let src = probe_source(&probe, id);
        assert_eq!(
            src["paused"],
            json!(false),
            "the node's own paused is untouched: {src}"
        );
        assert_eq!(src["effective_paused"], json!(true), "{src}");
    }

    // A full second (stepped): nothing moves.
    for _ in 0..32 {
        c.step(32);
    }
    assert_eq!(
        get(&mut c, &format!("{fx}.progress"))["result"]["value"],
        json!(progress_before)
    );
    assert_eq!(
        get(&mut c, &format!("{a}.gain.xfade"))["result"]["value"],
        a_gain_before
    );
    assert_eq!(
        get(&mut c, &format!("{b}.gain.xfade"))["result"]["value"],
        b_gain_before
    );
    assert_eq!(
        get(&mut c, &format!("{a}.time_pos"))["result"]["value"],
        a_pos_before
    );
    assert_eq!(
        get(&mut c, &format!("{b}.time_pos"))["result"]["value"],
        b_pos_before
    );

    // Resume: continues forward from here (never restarts), then completes.
    c.ok("set", json!({"path": "player.paused", "value": false}));
    c.step(32);
    let progress_after = get(&mut c, &format!("{fx}.progress"))["result"]["value"]
        .as_f64()
        .unwrap();
    assert!(
        progress_after > progress_before,
        "must continue forward from where it paused, not restart: \
         {progress_before} -> {progress_after}"
    );
    c.step_until_event(32, 300, "transition.done", &corr);
}

/// Pausing mid-`frozen` hold must not disturb the recipe's own hold — A
/// and B are already held (`paused: true`) by the method itself, the player-level
/// override is a no-op on top of that, and the handoff (driven by the frozen clock) must
/// not fire while paused even once real step-time well past `duration_ms` has gone by.
/// Resuming lets it complete normally, at which point B's own handoff unpauses it
/// (never the player-pause override).
#[test]
fn player_pause_freezes_frozen_hold() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["transition."]}));
    let a_clip = ensure_clip("tr_red_10s", RED_10S);
    let b_clip = ensure_clip("tr_blue_10s", BLUE_10S);
    let a = c.ok(
        "create",
        json!({"kind": "source", "props": {"path": s(&a_clip), "loop": true}}),
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    show_all(&mut c, &a);
    for _ in 0..5 {
        c.step(16);
    }

    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"path": s(&b_clip), "loop": true},
               "effect_id": "fade", "duration_ms": 300, "method": "frozen",
               "align": "now"}),
    );
    let corr = r["corr"].as_str().unwrap().to_string();
    let b = r["to"].as_str().unwrap().to_string();
    c.step_until_event(16, 60, "transition.started", &corr);
    // Frozen holds both A and B paused through the effect (the method itself, nothing to
    // do with player.paused yet) — A pauses once its 30 ms anti-click ramp lands.
    for _ in 0..5 {
        c.step(16);
    }
    assert_eq!(
        get(&mut c, &format!("{a}.paused"))["result"]["value"],
        json!(true)
    );
    assert_eq!(
        get(&mut c, &format!("{b}.paused"))["result"]["value"],
        json!(true)
    );

    c.ok("set", json!({"path": "player.paused", "value": true}));
    let probe = c.ok("probe", json!({"name": "sources"}));
    for id in [&a, &b] {
        let src = probe_source(&probe, id);
        assert_eq!(src["paused"], json!(true), "recipe-held already: {src}");
        assert_eq!(src["effective_paused"], json!(true), "{src}");
    }

    // Step well past the 300 ms duration while paused: the handoff must not fire.
    c.drain_events();
    for _ in 0..40 {
        c.step(100); // 4 s of (frozen) virtual time
    }
    let evs = c.drain_events();
    assert!(
        !evs.iter()
            .any(|e| e["event"] == "transition.handoff" && e["corr"] == corr),
        "handoff fired while paused: {evs:?}"
    );
    assert_eq!(
        get(&mut c, &format!("{a}.paused"))["result"]["value"],
        json!(true),
        "still held exactly as the method wants"
    );
    assert_eq!(
        get(&mut c, &format!("{b}.paused"))["result"]["value"],
        json!(true)
    );

    // Resume: it completes, and B's own handoff (not the player-pause override) unpauses it.
    c.ok("set", json!({"path": "player.paused", "value": false}));
    c.step_until_event(32, 60, "transition.handoff", &corr);
    c.step_until_event(32, 60, "transition.done", &corr);
    assert_eq!(
        get(&mut c, &format!("{b}.paused"))["result"]["value"],
        json!(false),
        "B's own handoff unpauses it once the effect is over"
    );
}

/// Pausing during an `align: end` wait holds A (via the generic
/// effective-pause override, not anything the recipe itself does) so it never reaches
/// its own natural end while paused — the wait must not fire — and resumes once
/// unpaused.
#[test]
fn player_pause_freezes_align_end_wait() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok(
        "subscribe",
        json!({"topics": ["transition.", "source.ended"]}),
    );
    let a_clip = ensure_clip("tr_red_3s", RED_3S);
    let b_clip = ensure_clip("tr_blue_10s", BLUE_10S);
    let a = c.ok(
        "create",
        json!({"kind": "source", "props": {"path": s(&a_clip)}}),
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    show_all(&mut c, &a);
    for _ in 0..3 {
        c.step(100); // A at 0.3 s
    }

    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"path": s(&b_clip), "loop": true},
               "effect_id": "fade", "duration_ms": 300, "method": "reveal",
               "align": "end"}),
    );
    let corr = r["corr"].as_str().unwrap().to_string();
    for _ in 0..5 {
        c.step(50); // B becomes ready; still waiting on A's own end (3 s)
    }
    let st = c.ok("state", json!({}));
    assert_eq!(st["transitions"][0]["phase"], "waiting_start", "{st}");

    c.ok("set", json!({"path": "player.paused", "value": true}));
    let probe = c.ok("probe", json!({"name": "sources"}));
    let src = probe_source(&probe, &a);
    assert_eq!(src["paused"], json!(false), "A's own intent: still playing");
    assert_eq!(src["effective_paused"], json!(true), "{src}");
    let a_pos_before = get(&mut c, &format!("{a}.time_pos"))["result"]["value"].clone();

    c.drain_events();
    // Well past A's 3 s end, if it moved at all.
    for _ in 0..40 {
        c.step(100);
    }
    assert_eq!(
        get(&mut c, &format!("{a}.time_pos"))["result"]["value"],
        a_pos_before,
        "A must never reach its own end while paused"
    );
    let evs = c.drain_events();
    assert!(
        !evs.iter()
            .any(|e| e["event"] == "transition.started" && e["corr"] == corr),
        "the align:end wait fired while paused: {evs:?}"
    );

    c.ok("set", json!({"path": "player.paused", "value": false}));
    let evs = c.step_until_event(100, 60, "transition.started", &corr);
    assert!(
        evs.iter()
            .any(|e| e["event"] == "source.ended" && e["id"] == a),
        "{evs:?}"
    );
}

/// Player-level pause/resume on a *plain* source (not part of any
/// transition) ramps `gain.anticlick` to silence over the ANTICLICK + settle-tail window
/// before the source is actually paused, and — on resume — un-pauses immediately then
/// ramps back in once real audio is confirmed flowing. Real clock (not stepped): the gate
/// is timed off the wall clock on purpose (never the player clock, which freezes the
/// instant `player.paused` does), so it needs real time to pace against, the same
/// reason `destroy_ramps_audible_source_out` (above) uses `--clock real` too.
#[test]
fn player_pause_ramps_a_plain_source() {
    let Some(mut srv) = Serve::start() else {
        return;
    };
    let serial = srv._serial.take();
    drop(srv);
    let srv = Serve::spawn_in(new_root(), &["--clock", "real"], serial);
    let mut c = srv.client();
    let id = create_src(
        &mut c,
        json!({"path": s(&ensure_clip("tr_red_10s", RED_10S)), "loop": true}),
    );
    show_all(&mut c, &id);
    let t = Instant::now();
    loop {
        let v = get(&mut c, &format!("{id}.time_pos"))["result"]["value"]
            .as_f64()
            .unwrap_or(0.0);
        if v >= 0.3 {
            break;
        }
        assert!(
            t.elapsed() < Duration::from_secs(5),
            "never started playing"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    c.ok("set", json!({"path": "player.paused", "value": true}));

    // `probe sources`: `mpv_pause` is a synchronous, real read of mpv's own property —
    // unlike `get id.paused` (the *node's* raw intent, deliberately never touched by player-level pause
    // and so never reflects the gate either, same as the existing
    // `player_pause_freezes_*` tests' own `src["paused"]` checks).
    let mpv_paused = |c: &mut Client| -> bool {
        let p = c.ok("probe", json!({"name": "sources"}));
        probe_source(&p, &id)["mpv_pause"].as_str() == Some("yes")
    };

    // Must see the anticlick ramp genuinely under way *while the source is still
    // un-paused* — never jumping straight from 0 dB to paused=true.
    let mut saw_ramping_while_unpaused = false;
    let mut saw_paused = false;
    let t = Instant::now();
    while !saw_paused {
        assert!(t.elapsed() < Duration::from_secs(2), "never paused");
        let anticlick = get(&mut c, &format!("{id}.gain.pause"))["result"]["value"]
            .as_f64()
            .unwrap();
        let paused = mpv_paused(&mut c);
        if !paused && anticlick < -0.5 && anticlick > -95.0 {
            saw_ramping_while_unpaused = true;
        }
        if paused {
            saw_paused = true;
            assert!(
                anticlick <= -95.9,
                "paused before the ramp reached silence: {anticlick} dB"
            );
        }
    }
    assert!(
        saw_ramping_while_unpaused,
        "never observed a mid-ramp, still-unpaused sample — pause must not be instant"
    );
    let probe = c.ok("probe", json!({"name": "sources"}));
    assert_eq!(
        probe_source(&probe, &id)["effective_paused"],
        json!(true),
        "{probe}"
    );

    // Frozen: time_pos must not move once actually paused.
    let held = get(&mut c, &format!("{id}.time_pos"))["result"]["value"]
        .as_f64()
        .unwrap();
    std::thread::sleep(Duration::from_millis(80));
    assert_eq!(
        get(&mut c, &format!("{id}.time_pos"))["result"]["value"]
            .as_f64()
            .unwrap(),
        held,
        "picture moved while player-paused"
    );

    // Resume: un-pauses right away (not held hostage by the onset wait), then ramps back
    // in once real audio is confirmed flowing.
    c.ok("set", json!({"path": "player.paused", "value": false}));
    let t = Instant::now();
    loop {
        if !mpv_paused(&mut c) {
            break;
        }
        assert!(t.elapsed() < Duration::from_millis(500), "never un-paused");
    }
    let t = Instant::now();
    loop {
        let anticlick = get(&mut c, &format!("{id}.gain.pause"))["result"]["value"]
            .as_f64()
            .unwrap();
        if (anticlick - 0.0).abs() < 1e-6 {
            break;
        }
        assert!(
            t.elapsed() < Duration::from_millis(500),
            "never ramped back in: {anticlick} dB"
        );
    }
    let before = get(&mut c, &format!("{id}.time_pos"))["result"]["value"]
        .as_f64()
        .unwrap();
    std::thread::sleep(Duration::from_millis(100));
    assert!(
        get(&mut c, &format!("{id}.time_pos"))["result"]["value"]
            .as_f64()
            .unwrap()
            > before,
        "picture never resumed"
    );
}

/// Destroying a plain source while its player-pause
/// anticlick gate is still open — in any of its four states (`Pausing`, `Paused`,
/// `AwaitingFlow`, `Resuming`) — must never leak the gate or its dropout-probe window,
/// and `retire`'s own 30 ms ramp must be the *only* writer left touching
/// `gain.anticlick` from that point on (reaching silence cleanly, not fought over by a
/// gate that kept writing underneath it). `--clock real`: the gate is wall-clock timed.
#[test]
fn r93_destroy_mid_gate_never_leaks() {
    let Some(mut srv) = Serve::start() else {
        return;
    };
    let serial = srv._serial.take();
    drop(srv);
    let srv = Serve::spawn_in(new_root(), &["--clock", "real"], serial);
    let mut c = srv.client();

    let mpv_paused = |c: &mut Client, id: &str| -> bool {
        let p = c.ok("probe", json!({"name": "sources"}));
        probe_source(&p, id)["mpv_pause"].as_str() == Some("yes")
    };
    // The gate ramps its own slot.
    let anticlick = |c: &mut Client, id: &str| -> f64 {
        get(c, &format!("{id}.gain.pause"))["result"]["value"]
            .as_f64()
            .unwrap()
    };
    let loop_probe = |c: &mut Client| c.ok("probe", json!({"name": "loop"}));

    for state in ["Pausing", "Paused", "AwaitingFlow", "Resuming"] {
        let base = loop_probe(&mut c);
        let open_before = base["dropout_windows_open"].as_u64().unwrap();

        let id = create_src(
            &mut c,
            json!({"path": s(&ensure_clip("tr_red_10s", RED_10S)), "loop": true}),
        );
        show_all(&mut c, &id);
        let t = Instant::now();
        loop {
            let v = get(&mut c, &format!("{id}.time_pos"))["result"]["value"]
                .as_f64()
                .unwrap_or(0.0);
            if v >= 0.3 {
                break;
            }
            assert!(
                t.elapsed() < Duration::from_secs(5),
                "never started playing"
            );
            std::thread::sleep(Duration::from_millis(10));
        }

        c.ok("set", json!({"path": "player.paused", "value": true}));
        match state {
            "Pausing" => {
                // No wait at all: destroy while the gate is still mid-ramp-down (< the
                // 45 ms ANTICLICK + AUDIO_SETTLE_TAIL window).
            }
            "Paused" | "AwaitingFlow" | "Resuming" => {
                let t = Instant::now();
                while !mpv_paused(&mut c, &id) {
                    assert!(t.elapsed() < Duration::from_secs(2), "never paused");
                }
                if state == "Paused" {
                    // Destroy right here, fully paused, gate idle but still open.
                } else {
                    c.ok("set", json!({"path": "player.paused", "value": false}));
                    if state == "Resuming" {
                        // Wait for AudioFlowing to confirm (anticlick starts rising from
                        // SILENT_DB) before destroying — lands mid-ramp-in.
                        let t = Instant::now();
                        while anticlick(&mut c, &id) <= -95.0 {
                            assert!(
                                t.elapsed() < Duration::from_secs(1),
                                "never started resuming"
                            );
                        }
                    }
                    // AwaitingFlow: destroy immediately after the resume request, well
                    // before AudioFlowing can confirm.
                }
            }
            _ => unreachable!(),
        }

        c.ok("destroy", json!({ "id": id }));
        // The teardown runs on the unpaused clock — "Pausing"/"Paused"
        // left the player paused, and the destroy must still complete (decoder freed)
        // without a resume.

        // The node must actually go (retire's own ramp, or an instant destroy).
        let t = Instant::now();
        loop {
            if get(&mut c, &format!("{id}.gain.anticlick"))["ok"] != json!(true) {
                break;
            }
            assert!(
                t.elapsed() < Duration::from_secs(2),
                "{state}: source never destroyed"
            );
        }

        let after = loop_probe(&mut c);
        assert_eq!(
            after["pause_gates"],
            json!(0),
            "{state}: a gate leaked: {after}"
        );
        let open_after = after["dropout_windows_open"].as_u64().unwrap();
        assert!(
            open_after <= open_before,
            "{state}: a dropout window was left open (before {open_before}, after \
             {open_after}): {after}"
        );

        // retire's own ramp was the only writer left: the teardown's reported level is
        // clean silence, same evidence `destroy_ramps_audible_source_out` uses.
        let t = Instant::now();
        let teardown = loop {
            let l = c.ok("logs", json!({"kind_prefix": "source.teardown"}));
            if let Some(e) = l["events"]
                .as_array()
                .unwrap()
                .iter()
                .rev()
                .find(|e| e["id"] == id)
            {
                break e.clone();
            }
            assert!(
                t.elapsed() < Duration::from_secs(2),
                "{state}: no source.teardown"
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(
            teardown["gain_db"].as_f64().unwrap() <= -95.9,
            "{state}: torn down while still audible (a second writer fought the ramp): \
             {teardown}"
        );
        // Fully torn down while (still) paused: no longer hosted.
        let t = Instant::now();
        loop {
            let p = c.ok("probe", json!({"name": "sources"}));
            let hosted = p["sources"]
                .as_array()
                .unwrap()
                .iter()
                .any(|s| s["id"] == json!(id));
            if !hosted {
                break;
            }
            assert!(
                t.elapsed() < Duration::from_secs(2),
                "{state}: still hosted"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        c.ok("set", json!({"path": "player.paused", "value": false}));
    }
}

/// Under the stepped clock, `player.paused`
/// must never open a pause gate for a plain source at all — mpv itself stays paused for
/// good there (`docs/player/modules/runtime.md` § Stepped clock), and the gate's wall-clock (`Instant`) ramp has
/// nothing meaningful to pace against. Pausing/resuming stays the ordinary, instant player-level pause
/// composition (`node.paused || player.paused`, `docs/player/invariants.md` #7) — no ramp, `gain.
/// anticlick` untouched, `probe loop`'s `pause_gates` stays 0 throughout. Default
/// `Serve::start()` (`--clock stepped`).
#[test]
fn stepped_player_pause_never_opens_a_gate() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let id = create_src(
        &mut c,
        json!({"path": s(&ensure_clip("tr_red_10s", RED_10S)), "loop": true}),
    );
    show_all(&mut c, &id);
    c.step(16);
    c.step(16);
    let anticlick_before = get(&mut c, &format!("{id}.gain.anticlick"))["result"]["value"]
        .as_f64()
        .unwrap();

    c.ok("set", json!({"path": "player.paused", "value": true}));
    c.step(16);
    let lp = c.ok("probe", json!({"name": "loop"}));
    assert_eq!(
        lp["pause_gates"],
        json!(0),
        "a gate opened under stepped: {lp}"
    );
    let probe = c.ok("probe", json!({"name": "sources"}));
    let src = probe["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == json!(id))
        .unwrap();
    assert_eq!(
        src["effective_paused"],
        json!(true),
        "instant R75 composition, same step: {src}"
    );
    assert_eq!(
        get(&mut c, &format!("{id}.gain.anticlick"))["result"]["value"].as_f64(),
        Some(anticlick_before),
        "no gate means no gain ramp at all"
    );

    c.ok("set", json!({"path": "player.paused", "value": false}));
    c.step(16);
    let lp = c.ok("probe", json!({"name": "loop"}));
    assert_eq!(lp["pause_gates"], json!(0), "{lp}");
}

/// A frozen transition onto a B that is a real `video`
/// with literally no audio stream (`ClipSpec::FrameIndex`, generated with no `-c:a`/
/// audio input at all — not `no_audio`, which is our own request) must complete
/// quickly, never waiting the full `ONSET_TIMEOUT` (150 ms) or logging
/// `transition.onset_timeout` — `has_audio` resolves `false` once mpv loads the file,
/// so `b_has_audio` already treats it like a colour/image B (the no-audio fast path).
/// `--clock real`: the whole point is real wall-clock timing of the onset wait.
#[test]
fn r92_transition_onto_video_with_no_audio_skips_onset_wait() {
    let Some(srv) = Serve::start_with(&["--clock", "real"]) else {
        return;
    };
    let mut c = srv.client();
    let a = create_src(
        &mut c,
        json!({"path": s(&ensure_clip("tr_red_10s", RED_10S)), "loop": true}),
    );
    show_all(&mut c, &a);
    let t0 = Instant::now();
    loop {
        let v = get(&mut c, &format!("{a}.time_pos"))["result"]["value"]
            .as_f64()
            .unwrap_or(0.0);
        if v >= 0.3 {
            break;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(5),
            "A never started playing"
        );
        std::thread::sleep(Duration::from_millis(10));
    }

    let r = c.ok(
        "transition",
        json!({"outputs": "out:*",
               "to": {"path": s(&ensure_clip("frame_index_120", ClipSpec::FrameIndex { frames: 120 })),
                      "loop": true},
               "effect_id": "fade", "duration_ms": 300, "method": "frozen"}),
    );
    let corr = r["corr"].as_str().unwrap().to_string();

    let t = Instant::now();
    let mut handoff_at = None;
    let mut done_at = None;
    loop {
        let logs = c.ok("logs", json!({"corr": corr}));
        for e in logs["events"].as_array().unwrap() {
            match e["kind"].as_str().unwrap_or("") {
                "transition.handoff" if handoff_at.is_none() => handoff_at = Some(t.elapsed()),
                "transition.done" if done_at.is_none() => done_at = Some(t.elapsed()),
                "transition.onset_timeout" => {
                    panic!("must never time out for a B known to have no audio: {logs}")
                }
                _ => {}
            }
        }
        if done_at.is_some() {
            break;
        }
        assert!(
            t.elapsed() < Duration::from_secs(3),
            "transition never completed: {logs}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let handoff_at = handoff_at.expect("handoff must have fired before done");
    let gap = done_at.unwrap().saturating_sub(handoff_at);
    println!("R92: handoff->done gap {gap:?} (the old bug would have been >= 150 ms)");
    assert!(
        gap < Duration::from_millis(100),
        "done took {gap:?} after handoff — looks like it still waited for an onset \
         confirmation that could never arrive"
    );
}

/// `transition.onset_timeout` on audio-less videos: EVERY
/// method × align onto a B that has nothing (more) to play — no audio stream at all, or a
/// selected audio track that ends 30 ms in (the trap: a confirmation that needs a SECOND
/// `audio-pts` change ≥ 40 ms after the first never comes, so every one of these would
/// wait out `ONSET_TIMEOUT` and warn) — must hand off without the timeout. A has audio
/// (a 3 s clip, so `align: end` arrives quickly); `--clock real`. Then a `/next` storm.
#[test]
fn audio_less_b_never_times_out_its_onset_any_method_or_align() {
    let Some(srv) = Serve::start_with(&["--clock", "real"]) else {
        return;
    };
    let mut c = srv.client();
    let b_clip = ensure_clip("frame_index_120", ClipSpec::FrameIndex { frames: 120 });
    let short = ensure_clip(
        "api_short_audio_4s",
        ClipSpec::ShortAudio {
            rgb: [0, 0, 255],
            secs: 4.0,
            audio_secs: 0.03,
        },
    );
    let mut timeouts = Vec::new();
    for (bname, bpath) in [("no-audio", &b_clip), ("short-audio", &short)] {
        for method in ["full-live", "reveal", "frozen"] {
            for align in ["now", "end"] {
                let a = create_src(
                    &mut c,
                    json!({"path": s(&ensure_clip("api_red_3s", RED_3S)), "loop": true}),
                );
                show_all(&mut c, &a);
                let t0 = Instant::now();
                while get(&mut c, &format!("{a}.time_pos"))["result"]["value"]
                    .as_f64()
                    .unwrap_or(0.0)
                    < 0.3
                {
                    assert!(t0.elapsed() < Duration::from_secs(5), "A never started");
                    std::thread::sleep(Duration::from_millis(10));
                }
                let r = c.ok(
                    "transition",
                    json!({"outputs": "out:*", "to": {"path": s(bpath), "loop": true},
                       "effect_id": "fade", "duration_ms": 300, "method": method, "align": align}),
                );
                let corr = r["corr"].as_str().unwrap().to_string();
                let t = Instant::now();
                loop {
                    let logs = c.ok("logs", json!({"corr": corr}));
                    let evs = logs["events"].as_array().unwrap();
                    if evs.iter().any(|e| e["kind"] == "transition.onset_timeout") {
                        timeouts.push(format!("{bname} {method}/{align}"));
                    }
                    if evs.iter().any(|e| e["kind"] == "transition.done") {
                        break;
                    }
                    assert!(
                        t.elapsed() < Duration::from_secs(8),
                        "{bname} {method}/{align}: no transition.done: {logs}"
                    );
                    std::thread::sleep(Duration::from_millis(10));
                }
                c.ok("stop", json!({}));
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
    // a /next storm (the battery's fast cells): audio-less ↔ audio-less, every request
    // superseding or committing the previous one, 60–120 ms apart
    let b2 = ensure_clip("frame_index_90", ClipSpec::FrameIndex { frames: 90 });
    let first = create_src(&mut c, json!({"path": s(&b_clip), "loop": true}));
    show_all(&mut c, &first);
    std::thread::sleep(Duration::from_millis(500));
    let mut corrs = Vec::new();
    for i in 0..16 {
        let to = if i % 2 == 0 { &b2 } else { &b_clip };
        let method = ["full-live", "reveal", "frozen"][i % 3];
        let r = c.ok(
            "transition",
            json!({"outputs": "out:*", "to": {"path": s(to), "loop": true},
                   "effect_id": "fade", "duration_ms": 200, "method": method, "align": "now"}),
        );
        corrs.push(r["corr"].as_str().unwrap().to_string());
        std::thread::sleep(Duration::from_millis(60 + 15 * (i as u64 % 4)));
    }
    std::thread::sleep(Duration::from_millis(1500));
    for corr in &corrs {
        let logs = c.ok("logs", json!({"corr": corr}));
        if logs["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["kind"] == "transition.onset_timeout")
        {
            timeouts.push(format!("storm {corr}"));
        }
    }
    let rt = c.ok("logs", json!({"kind_prefix": "runtime.onset_timeout"}));
    for e in rt["events"].as_array().unwrap() {
        timeouts.push(format!("runtime {}", e));
    }
    timeouts.dedup();
    assert!(
        timeouts.is_empty(),
        "transition.onset_timeout onto a B with no audio track: {timeouts:?}"
    );
}

/// A plain (non-transition) playing source with no audio track must pause and
/// resume *instantly* on `player.paused` — `source_has_audio` must be false for it, so
/// `Runtime`'s anticlick gate never opens at all (no ramp, no `player.pause_gate` log
/// event), exactly like a colour/image source.
#[test]
fn r92_pause_gate_skips_video_with_no_audio() {
    let Some(srv) = Serve::start_with(&["--clock", "real"]) else {
        return;
    };
    let mut c = srv.client();
    let id = create_src(
        &mut c,
        json!({"path": s(&ensure_clip("frame_index_120", ClipSpec::FrameIndex { frames: 120 })),
               "loop": true}),
    );
    show_all(&mut c, &id);
    let t0 = Instant::now();
    loop {
        let v = get(&mut c, &format!("{id}.time_pos"))["result"]["value"]
            .as_f64()
            .unwrap_or(0.0);
        if v >= 0.3 {
            break;
        }
        assert!(
            t0.elapsed() < Duration::from_secs(5),
            "never started playing"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    // Let `has_audio` resolve to false (the file loaded well before this point already).
    std::thread::sleep(Duration::from_millis(50));

    c.ok("set", json!({"path": "player.paused", "value": true}));
    let mpv_paused = |c: &mut Client| -> bool {
        let p = c.ok("probe", json!({"name": "sources"}));
        probe_source(&p, &id)["mpv_pause"].as_str() == Some("yes")
    };
    let t = Instant::now();
    loop {
        if mpv_paused(&mut c) {
            break;
        }
        assert!(
            t.elapsed() < Duration::from_millis(100),
            "never paused — if a gate opened for a no-audio source, this is why"
        );
    }
    let logs = c.ok("logs", json!({"kind_prefix": "player.pause_gate"}));
    assert!(
        logs["events"].as_array().unwrap().is_empty(),
        "no gate should ever open for a source with no audio track: {logs}"
    );

    c.ok("set", json!({"path": "player.paused", "value": false}));
    let t = Instant::now();
    loop {
        if !mpv_paused(&mut c) {
            break;
        }
        assert!(t.elapsed() < Duration::from_millis(100), "never resumed");
    }
}

/// `probe sources`' `effective_paused` must read `player.paused`
/// straight off the graph, never the runtime's own cached field — which is only refreshed
/// at the top of the next tick/step. A `set player.paused true` immediately followed by
/// `probe sources`, *pipelined on the wire* (both written before either reply is read, so
/// the server very likely handles both within the same dispatch), must already see the
/// new value.
#[test]
fn effective_paused_is_live_even_pipelined() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let a_clip = ensure_clip("tr_red_10s", RED_10S);
    let a = create_src(&mut c, json!({"path": s(&a_clip), "loop": true}));
    show_all(&mut c, &a);
    for _ in 0..3 {
        c.step(16);
    }

    // Pipeline: write both requests before reading either reply.
    let id1 = c.id + 1;
    let id2 = c.id + 2;
    c.id = id2;
    let l1 = json!({"id": id1, "cmd": "set", "args": {"path": "player.paused", "value": true}})
        .to_string();
    let l2 = json!({"id": id2, "cmd": "probe", "args": {"name": "sources"}}).to_string();
    c.w.write_all(l1.as_bytes()).unwrap();
    c.w.write_all(b"\n").unwrap();
    c.w.write_all(l2.as_bytes()).unwrap();
    c.w.write_all(b"\n").unwrap();

    let mut r1 = None;
    let mut r2 = None;
    while r1.is_none() || r2.is_none() {
        let m = c.read_msg().unwrap_or_else(|| panic!("no response"));
        if m.get("event").is_some() {
            continue;
        } else if m["id"] == json!(id1) {
            r1 = Some(m);
        } else if m["id"] == json!(id2) {
            r2 = Some(m);
        }
    }
    let r1 = r1.unwrap();
    let r2 = r2.unwrap();
    assert_eq!(r1["ok"], json!(true), "{r1}");
    assert_eq!(r2["ok"], json!(true), "{r2}");
    let src = probe_source(&r2["result"], &a);
    assert_eq!(
        src["effective_paused"],
        json!(true),
        "pipelined probe saw a stale effective_paused: {src}"
    );
}

/// One bad client never affects another: garbage JSON gets an error (connection kept), a
/// line over 1 MiB or a mid-line disconnect gets dropped, a client that never reads its
/// replies is dropped once its bounded queue overflows — the good client is answered
/// promptly throughout.
#[test]
fn bad_client_isolated() {
    let Some(srv) = Serve::start() else { return };
    let mut good = srv.client();
    good.ok("subscribe", json!({"topics": ["api."]}));

    // Garbage: an error naming the problem, and the connection still works.
    let mut bad = srv.client();
    bad.w.write_all(b"this is not json{{{\n").unwrap();
    let m = bad.read_msg().expect("error reply to garbage");
    assert_eq!(m["ok"], json!(false), "{m}");
    assert_eq!(m["id"], Value::Null);
    assert_eq!(m["error"]["code"], "bad_request", "{m}");
    assert!(!m["error"]["hint"].as_str().unwrap().is_empty());
    bad.ok("hello", json!({}));

    // A huge line (written slowly, in 64 KiB chunks): the good client is answered
    // meanwhile; the huge one gets an error, then a disconnect.
    let mut huge = srv.client();
    let mut hw = huge.w.try_clone().unwrap();
    let writer = std::thread::spawn(move || {
        let chunk = vec![b'a'; 64 * 1024];
        for _ in 0..32 {
            if hw.write_all(&chunk).is_err() {
                break; // the server hung up mid-line
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    });
    let mut worst_huge = Duration::ZERO;
    for _ in 0..20 {
        let t = Instant::now();
        good.ok("hello", json!({}));
        worst_huge = worst_huge.max(t.elapsed());
        std::thread::sleep(Duration::from_millis(5));
    }
    writer.join().unwrap();
    assert!(
        worst_huge < Duration::from_millis(200),
        "good client waited {worst_huge:?} while a huge line came in"
    );
    let m = huge.read_msg().expect("error reply to an oversized line");
    assert_eq!(m["error"]["code"], "bad_request", "{m}");
    assert!(
        huge.read_msg().is_none(),
        "oversized client not disconnected"
    );

    // Half a line, then gone: dropped (logged as such), everyone else unaffected.
    {
        let mut half = UnixStream::connect(&srv.sock).unwrap();
        half.write_all(br#"{"id":1,"cmd":"hel"#).unwrap();
    }
    let t = Instant::now();
    loop {
        let l = good.ok("logs", json!({"kind_prefix": "api.client_dropped"}));
        if l["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["reason"].as_str().unwrap_or("").contains("mid-line"))
        {
            break;
        }
        assert!(
            t.elapsed() < Duration::from_secs(3),
            "no mid-line drop: {l}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    good.ok("hello", json!({}));
    bad.ok("hello", json!({}));

    // A client that floods requests and never reads: dropped on overflow.
    let flood_sock = srv.sock.clone();
    let flood = std::thread::spawn(move || {
        let mut f = UnixStream::connect(&flood_sock).unwrap();
        let mut sent = 0;
        let line = br#"{"id":1,"cmd":"state"}
"#;
        for _ in 0..40_000 {
            if f.write_all(line).is_err() {
                break;
            }
            sent += 1;
        }
        sent
    });
    // The good client keeps getting prompt answers while that happens.
    let mut worst = Duration::ZERO;
    let t_end = Instant::now() + Duration::from_secs(3);
    while Instant::now() < t_end {
        let t = Instant::now();
        good.ok("hello", json!({}));
        worst = worst.max(t.elapsed());
        std::thread::sleep(Duration::from_millis(20));
    }
    let sent = flood.join().unwrap();
    assert!(
        worst < Duration::from_millis(500),
        "good client waited {worst:?}"
    );
    assert!(sent < 40_000, "flooding client was never dropped");
    let logs = good.ok("logs", json!({"kind_prefix": "api.client_dropped"}));
    let reasons: Vec<String> = logs["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["reason"].as_str().unwrap_or("").to_string())
        .collect();
    assert!(
        reasons.iter().any(|r| r.contains("overflow")),
        "{reasons:?}"
    );
    assert!(reasons.iter().any(|r| r.contains("1 MiB")), "{reasons:?}");
    good.ok("hello", json!({}));
}

/// Destroying a playing video never stalls the loop (mpv core teardown runs on the
/// reaper thread; only the render context is freed on the GL thread).
#[test]
fn destroy_never_stalls_the_loop() {
    let Some(mut srv) = Serve::start() else {
        return;
    };
    let mut c = srv.client();
    let clip = ensure_clip("tr_red_10s", RED_10S);
    let id = c.ok(
        "create",
        json!({"kind": "source", "props": {"path": s(&clip)}}),
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    show_all(&mut c, &id);
    for _ in 0..5 {
        c.step(16);
    }
    c.ok("destroy", json!({"id": id}));
    c.step(16);
    c.step(16); // 30 ms ramp out (item 10)…
    // …then the source goes: from here, the longest synchronous stretch anywhere (the
    // post-dispatch sync that drops it, the step after).
    c.ok("probe", json!({"name": "loop", "args": {"reset": true}}));
    c.step(16);
    c.step(16);
    let lp = c.ok("probe", json!({"name": "loop"}));
    let busy = lp["max_busy_ms"].as_f64().expect("max_busy_ms");
    println!("R51 stepped: max busy {busy:.2} ms around the destroy");
    assert!(
        busy < 8.0,
        "the loop was busy {busy} ms around the destroy: {lp}"
    );
    let last = lp["last_tick_ms"].as_f64().expect("last_tick_ms");
    assert!(last < 8.0, "a tick after the destroy took {last} ms: {lp}");
    let probe = c.ok("probe", json!({"name": "sources"}));
    assert!(probe["sources"].as_array().unwrap().is_empty(), "{probe}");

    // The same on the real clock, with the video actually playing.
    let serial = srv._serial.take();
    drop(srv);
    let srv = Serve::spawn_in(new_root(), &["--clock", "real"], serial);
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["source.ready"]}));
    let id = c.ok(
        "create",
        json!({"kind": "source", "props": {"path": s(&clip)}}),
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    show_all(&mut c, &id);
    let t = Instant::now();
    while !c
        .events
        .iter()
        .any(|e| e["event"] == "source.ready" && e["id"] == id)
    {
        assert!(t.elapsed() < Duration::from_secs(5), "never ready");
        c.drain_events()
            .into_iter()
            .for_each(|e| c.events.push_back(e));
    }
    std::thread::sleep(Duration::from_millis(300));
    let tp = c.ok("get", json!({"path": format!("{id}.time_pos")}))["value"]
        .as_f64()
        .unwrap();
    assert!(tp > 0.1, "not playing: time_pos {tp}");
    // `tick_hz_last_s` counts the last second's ticks: a player up for less than ~1.3 s at the probe below
    // (a source Ready fast) can't have 50 of them, however well it ticks
    wait_for(Duration::from_secs(5), "the player's first second", || {
        (c.ok("probe", json!({"name": "loop"}))["uptime_ms"].as_f64().unwrap() >= 1000.0).then_some(())
    });
    c.ok("probe", json!({"name": "loop", "args": {"reset": true}}));
    c.ok("destroy", json!({"id": id}));
    std::thread::sleep(Duration::from_millis(300));
    let lp = c.ok("probe", json!({"name": "loop"}));
    let busy = lp["max_busy_ms"].as_f64().unwrap();
    println!("R51 real clock: max busy {busy:.2} ms around the destroy");
    assert!(
        busy < 8.0,
        "real clock: the loop was busy {busy} ms around the destroy: {lp}"
    );
    assert!(
        lp["tick_hz_last_s"].as_u64().unwrap() >= 50,
        "real clock: the timer kept ticking at ~60 Hz: {lp}"
    );
}

// ---------------------------------------------------------------- ctl + lifecycle

fn ctl(srv: &Serve, args: &[&str]) -> (i32, String) {
    let out = Command::new(BIN)
        .arg("ctl")
        .args(args)
        .env("XDG_RUNTIME_DIR", srv.root.join("run"))
        .output()
        .unwrap();
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
    )
}

#[test]
fn ctl_cli() {
    let Some(srv) = Serve::start() else { return };
    let (code, out) = ctl(&srv, &["hello"]);
    assert_eq!(code, 0, "{out}");
    let v: Value = serde_json::from_str(&out).unwrap();
    assert!(v["pid"].as_u64().is_some(), "{v}");
    assert!(out.contains("\n  "), "result is pretty-printed: {out}");

    let (code, out) = ctl(&srv, &["set", r#"{"path":"nope.x","value":1}"#]);
    assert_eq!(code, 1, "{out}");
    let e: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(e["code"], "no_such_node", "{e}");
    assert!(!e["hint"].as_str().unwrap().is_empty());

    let (code, out) = ctl(&srv, &["set", "{not json"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("hint"), "{out}");

    // ctl subscribe streams events one per line until killed.
    let mut sub = Command::new(BIN);
    die_with_parent(&mut sub);
    let mut sub = sub
        .args(["ctl", "subscribe", "transition."])
        .env("XDG_RUNTIME_DIR", srv.root.join("run"))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut c = srv.client();
    let t = Instant::now();
    while !c.ok("probe", json!({"name": "loop"}))["subscribed_topics"]
        .as_array()
        .unwrap()
        .contains(&json!("transition."))
    {
        assert!(
            t.elapsed() < Duration::from_secs(5),
            "ctl subscribe never subscribed"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    let (corr, _) = color_transition(&mut c, 50);
    let mut out = sub.stdout.take().unwrap();
    let rd = std::thread::spawn(move || {
        let mut s = String::new();
        let mut buf = [0u8; 4096];
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(5) && !s.contains("transition.done") {
            match out.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => s.push_str(&String::from_utf8_lossy(&buf[..n])),
            }
        }
        s
    });
    let got = rd.join().unwrap();
    let _ = sub.kill();
    let _ = sub.wait();
    let lines: Vec<Value> = got
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{l:?}: {e}")))
        .collect();
    assert!(
        lines
            .iter()
            .any(|e| e["event"] == "transition.done" && e["corr"] == corr),
        "{got}"
    );
}

#[test]
fn single_instance_stale_socket_and_quit() {
    let Some(mut srv) = Serve::start() else {
        return;
    };
    let mut c = srv.client();
    let pid = c.ok("hello", json!({}))["pid"].as_u64().unwrap();
    // A second server on the same socket refuses to start, naming the running one.
    let out = serve_cmd(&srv.root, &[])
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(!out.status.success());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(
        err.contains(&format!("already running (pid {pid})")),
        "{err}"
    );
    // The socket is private.
    use std::os::unix::fs::PermissionsExt;
    let mode = std::fs::metadata(&srv.sock).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "socket mode {mode:o}");
    let dmode = std::fs::metadata(srv.sock.parent().unwrap())
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(dmode, 0o700, "socket dir mode {dmode:o}");
    // quit: clean exit, socket removed.
    c.ok("quit", json!({}));
    let st = srv
        .wait_exit(Duration::from_secs(5))
        .expect("quit didn't exit");
    assert!(st.success(), "{st}");
    assert!(!srv.sock.exists(), "socket left behind");
    // A stale socket (nobody listening) is replaced.
    drop(std::os::unix::net::UnixListener::bind(&srv.sock).unwrap());
    assert!(srv.sock.exists());
    srv.child = Some(serve_cmd(&srv.root, &[]).spawn().unwrap());
    srv.wait_up();
    srv.client().ok("hello", json!({}));
}

// ---------------------------------------------------------------- hotplug, teardown, steps, capture, single instance

fn create_src(c: &mut Client, props: Value) -> String {
    c.ok("create", json!({"kind": "source", "props": props}))["id"]
        .as_str()
        .unwrap()
        .to_string()
}

/// The raw `get` reply (ok or not).
fn get(c: &mut Client, path: &str) -> Value {
    c.call("get", json!({ "path": path }))
}

fn exists(c: &mut Client, id: &str) -> bool {
    c.ok("state", json!({}))["graph"].get(id).is_some()
}

fn content(c: &mut Client, output: &str) -> String {
    c.ok("get", json!({"path": format!("lay:{output}:main.content")}))["value"]
        .as_str()
        .unwrap()
        .to_string()
}

/// Video sources that are playing and not silent.
fn audible(c: &mut Client) -> Vec<String> {
    let st = c.ok("state", json!({}));
    let mut out = Vec::new();
    for (id, n) in st["graph"].as_object().unwrap() {
        // A source node's snapshot `kind` is its Source kind (video/image/color/snapshot);
        // only sources carry `gain_effective_db`.
        if n.get("gain_effective_db").is_some()
            && n["kind"] == "video"
            && n["paused"] == json!(false)
            && n["gain_effective_db"].as_f64().unwrap_or(-96.0) > -95.99
        {
            out.push(id.clone());
        }
    }
    out
}

fn srcs_targets(c: &mut Client, prop: &str, v: Value) -> Vec<String> {
    let r = c.ok("set", json!({"path": format!("srcs:*.{prop}"), "value": v}));
    let mut t: Vec<String> = r["targets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    t.sort();
    t
}

/// An output added before the transition runs joins it — at `done` every output
/// shows B, A is gone, exactly one source is audible.
#[test]
fn hotplug_added_before_running_joins_transition() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["transition."]}));
    let a = create_src(
        &mut c,
        json!({"path": s(&ensure_clip("tr_red_10s", RED_10S)), "loop": true}),
    );
    show_all(&mut c, &a);
    for _ in 0..3 {
        c.step(16);
    }
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"path": s(&ensure_clip("tr_blue_10s", BLUE_10S)), "loop": true},
               "effect_id": "fade", "duration_ms": 300}),
    );
    let corr = r["corr"].as_str().unwrap().to_string();
    let b = r["to"].as_str().unwrap().to_string();
    c.ok(
        "headless.add_output",
        json!({"name": "VIRTUAL-3", "width": 320, "height": 180, "hz": 60}),
    );
    assert_eq!(content(&mut c, "VIRTUAL-3"), a, "before Running: shows A");
    let st = c.ok("state", json!({}));
    assert!(
        st["transitions"][0]["outputs"]
            .as_array()
            .unwrap()
            .contains(&json!("out:VIRTUAL-3")),
        "VIRTUAL-3 joined the transition: {st}"
    );
    c.step_until_event(16, 100, "transition.done", &corr);
    c.step(16);
    for o in ["VIRTUAL-1", "VIRTUAL-2", "VIRTUAL-3"] {
        assert_eq!(content(&mut c, o), b, "{o} shows B at done");
    }
    assert!(!exists(&mut c, &a), "A destroyed");
    assert_eq!(
        audible(&mut c),
        vec![b.clone()],
        "exactly one audible source"
    );
}

/// An output added while the effect runs shows the effect; a cancel snaps every
/// output back to A, B is destroyed, nothing dangles.
#[test]
fn hotplug_added_during_running_then_cancel() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["transition."]}));
    let a = create_src(
        &mut c,
        json!({"path": s(&ensure_clip("tr_red_10s", RED_10S)), "loop": true}),
    );
    show_all(&mut c, &a);
    for _ in 0..3 {
        c.step(16);
    }
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"path": s(&ensure_clip("tr_blue_10s", BLUE_10S)), "loop": true},
               "effect_id": "fade", "duration_ms": 1000}),
    );
    let corr = r["corr"].as_str().unwrap().to_string();
    let b = r["to"].as_str().unwrap().to_string();
    c.step_until_event(16, 100, "transition.started", &corr);
    c.ok(
        "headless.add_output",
        json!({"name": "VIRTUAL-3", "width": 320, "height": 180, "hz": 60}),
    );
    let fx = content(&mut c, "VIRTUAL-1");
    assert!(fx.starts_with("fx"), "VIRTUAL-1 shows the effect: {fx}");
    assert_eq!(
        content(&mut c, "VIRTUAL-3"),
        fx,
        "during Running: shows the effect"
    );
    for _ in 0..3 {
        c.step(16);
    }
    c.ok("cancel", json!({ "corr": corr }));
    for _ in 0..5 {
        c.step(16);
    }
    for o in ["VIRTUAL-1", "VIRTUAL-2", "VIRTUAL-3"] {
        assert_eq!(content(&mut c, o), a, "{o} back on A");
    }
    assert!(!exists(&mut c, &b), "B destroyed");
    assert!(!exists(&mut c, &fx), "effect destroyed");
    assert_eq!(audible(&mut c), vec![a.clone()]);
}

/// `outs:<group>` is every output in use (`enabled`) whose `group` is `<group>`; one
/// matching nothing is a broadcast (type-checked, `targets: []`).
#[test]
fn outs_alias_resolves_enabled_outputs_by_group() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok("set", json!({"path": "out:VIRTUAL-2.group", "value": "s1"}));
    let r = c.ok("set", json!({"path": "outs:all.scene_fps", "value": 30}));
    assert_eq!(r["targets"], json!(["out:VIRTUAL-1"]), "{r}");
    let r = c.ok("set", json!({"path": "outs:s1.scene_fps", "value": 20}));
    assert_eq!(r["targets"], json!(["out:VIRTUAL-2"]), "{r}");
    c.ok(
        "set",
        json!({"path": "out:VIRTUAL-2.enabled", "value": false}),
    );
    let r = c.ok("set", json!({"path": "outs:s1.scene_fps", "value": 20}));
    assert_eq!(
        r["targets"],
        json!([]),
        "an output out of use is in no group: {r}"
    );
    let r = c.ok("set", json!({"path": "outs:nope.scene_fps", "value": 1}));
    assert_eq!(r["targets"], json!([]), "{r}");
    let e = c.err("set", json!({"path": "outs:all.scene_fps", "value": "x"}));
    assert_eq!(e["code"], "bad_type", "{e}");
    let e = c.err(
        "set",
        json!({"path": "out:VIRTUAL-1.group", "value": "a.b"}),
    );
    assert_eq!(e["code"], "out_of_range", "a group can't hold a `.`: {e}");
}

/// Each output carries who made it (make, model, the compositor's description) and where
/// the compositor put it at which size, read-only; its group and whether it is in use are settable.
#[test]
fn state_outputs_carry_identity_and_position() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok(
        "headless.add_output",
        json!({"name": "VIRTUAL-3", "width": 320, "height": 180, "make": "Acme", "model": "X1",
               "description": "Acme X1 SN42 (VIRTUAL-3)", "x": 2000, "y": 0, "scale": 1.5}),
    );
    let st = c.ok("state", json!({}));
    let o = st["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["name"] == "VIRTUAL-3")
        .cloned()
        .unwrap_or_else(|| panic!("no VIRTUAL-3 in {st}"));
    assert_eq!(o["make"], "Acme", "{o}");
    assert_eq!(o["model"], "X1", "{o}");
    assert_eq!(o["description"], "Acme X1 SN42 (VIRTUAL-3)", "{o}");
    assert_eq!(
        (o["x"].clone(), o["y"].clone()),
        (json!(2000), json!(0)),
        "{o}"
    );
    // a scaled monitor: its pixels, and its size on the desktop (what its place counts in)
    let size = |a: &str, b: &str| (o[a].clone(), o[b].clone());
    assert_eq!(size("width", "height"), (json!(320), json!(180)), "{o}");
    assert_eq!(
        size("logical_width", "logical_height"),
        (json!(213), json!(120)),
        "{o}"
    );
    assert_eq!(o["group"], "all", "{o}");
    assert_eq!(o["enabled"], true, "{o}");
    assert_eq!(get(&mut c, "out:VIRTUAL-3.make")["result"]["value"], "Acme");
    assert_eq!(get(&mut c, "out:VIRTUAL-3.x")["result"]["value"], 2000);
    let e = c.err("set", json!({"path": "out:VIRTUAL-3.make", "value": "B"}));
    assert_eq!(e["code"], "read_only", "{e}");
}

/// A connector's remembered props come back only on the same monitor (make + model): another
/// monitor plugged into it starts at the defaults.
#[test]
fn remembered_output_props_need_the_same_monitor() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let add = |c: &mut Client, model: &str| {
        c.ok(
            "headless.add_output",
            json!({"name": "VIRTUAL-3", "width": 320, "height": 180, "make": "Acme",
                   "model": model}),
        );
    };
    add(&mut c, "X1");
    c.ok("set", json!({"path": "out:VIRTUAL-3.group", "value": "s1"}));
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-3"}));
    add(&mut c, "X1");
    assert_eq!(
        get(&mut c, "out:VIRTUAL-3.group")["result"]["value"],
        "s1",
        "same monitor"
    );
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-3"}));
    add(&mut c, "Y2");
    assert_eq!(
        get(&mut c, "out:VIRTUAL-3.group")["result"]["value"],
        "all",
        "another monitor"
    );
}

/// An output out of use (`enabled false`) shows nothing (the compositor's own background
/// shows through) and is never a transition's output, through any alias.
#[test]
fn disabled_output_shows_nothing_and_is_never_a_target() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let (_, _) = color_transition(&mut c, 100);
    c.ok("subscribe", json!({"topics": ["transition.", "output."]}));
    c.drain_events();
    c.ok(
        "set",
        json!({"path": "out:VIRTUAL-2.enabled", "value": false}),
    );
    assert_eq!(content(&mut c, "VIRTUAL-2"), "", "nothing on it");
    let evs = c.drain_events();
    assert!(
        evs.iter().any(|e| e["event"] == "output.enabled"
            && e["output"] == "out:VIRTUAL-2"
            && e["enabled"] == false),
        "an output.enabled event: {evs:?}"
    );
    c.step(16);
    let p = srv.path("off.png");
    c.ok("capture", json!({"target": "out:VIRTUAL-2", "path": s(&p)}));
    for (x, y) in [(0, 0), (160, 90), (319, 179)] {
        assert_eq!(png_pixel(&p, x, y)[3], 0, "transparent at {x},{y}");
    }
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"kind": "color", "color": [0, 255, 0]}}),
    );
    let corr = r["corr"].as_str().unwrap().to_string();
    let evs = c.step_until_event(16, 50, "transition.done", &corr);
    let sched = evs
        .iter()
        .find(|e| e["event"] == "transition.scheduled" && e["corr"] == corr.as_str())
        .unwrap_or_else(|| panic!("no transition.scheduled: {evs:?}"));
    assert_eq!(sched["outputs"], json!(["out:VIRTUAL-1"]), "{sched}");
    assert_eq!(content(&mut c, "VIRTUAL-2"), "", "still nothing on it");
    let e = c.err(
        "transition",
        json!({"outputs": "out:VIRTUAL-2", "to": {"kind": "color", "color": [0, 255, 0]}}),
    );
    assert_eq!(e["code"], "unsupported", "{e}");
}

/// Back in use, an output shows what its group shows: the same source, none made for it.
#[test]
fn reenabled_output_shows_what_its_group_shows() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let (_, _) = color_transition(&mut c, 100);
    c.ok(
        "set",
        json!({"path": "out:VIRTUAL-2.enabled", "value": false}),
    );
    let b = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"kind": "color", "color": [0, 255, 0]}}),
    );
    let corr = b["corr"].as_str().unwrap().to_string();
    c.step_until_event(16, 50, "transition.done", &corr);
    assert_eq!(content(&mut c, "VIRTUAL-2"), "", "out of use first");
    for _ in 0..4 {
        c.step(16); // the old picture's ramp out and destroy
    }
    let sources = c.ok("state", json!({}))["sources"].clone();
    c.ok(
        "set",
        json!({"path": "out:VIRTUAL-2.enabled", "value": true}),
    );
    c.step(16);
    assert_eq!(
        content(&mut c, "VIRTUAL-2"),
        content(&mut c, "VIRTUAL-1"),
        "shows its group's picture"
    );
    assert_eq!(
        c.ok("state", json!({}))["sources"],
        sources,
        "no new source"
    );
}

/// VIRTUAL-1 shows its group's (`all`) picture, VIRTUAL-2 another in a group of its own.
fn all_beside_own(c: &mut Client) -> (String, String) {
    color_transition(c, 100);
    c.ok("set", json!({"path": "out:VIRTUAL-2.group", "value": "s1"}));
    let r = c.ok(
        "transition",
        json!({"outputs": "outs:s1", "to": {"kind": "color", "color": [0, 255, 0]}}),
    );
    c.step_until_event(16, 60, "transition.done", r["corr"].as_str().unwrap());
    let (all, own) = (content(c, "VIRTUAL-1"), content(c, "VIRTUAL-2"));
    assert_ne!(all, own, "two pictures first");
    (all, own)
}

/// Back in `all` ahead of a switch of it (`switch_follows`: a wallpaper put on All while a screen has
/// its own), an output keeps its picture until that switch starts, which starts from it: the group's
/// old picture never shows there.
#[test]
fn an_output_regrouped_for_a_switch_keeps_its_picture_until_it() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let (all, own) = all_beside_own(&mut c);
    c.ok(
        "set",
        json!({"path": "out:VIRTUAL-2.group", "value": "all", "switch_follows": true}),
    );
    for _ in 0..5 {
        c.step(16);
        assert_eq!(content(&mut c, "VIRTUAL-2"), own, "its picture until the switch");
    }
    let r = c.ok(
        "transition",
        json!({"outputs": "outs:all", "to": {"kind": "color", "color": [255, 255, 0]},
               "effect_id": "fade", "duration_ms": 200}),
    );
    let corr = r["corr"].as_str().unwrap().to_string();
    let evs = c.step_until_event(16, 60, "transition.started", &corr);
    let started = evs.iter().find(|e| e["event"] == "transition.started").unwrap();
    let mut from: Vec<&str> =
        started["a"].as_array().unwrap().iter().filter_map(|a| a["id"].as_str()).collect();
    from.sort_unstable();
    let mut both = vec![all.as_str(), own.as_str()];
    both.sort_unstable();
    assert_eq!(from, both, "the switch starts from each output's own picture");
    c.step_until_event(16, 60, "transition.done", &corr);
    for _ in 0..4 {
        c.step(16);
    }
    let b = r["to"].as_str().unwrap();
    assert_eq!(content(&mut c, "VIRTUAL-1"), b);
    assert_eq!(content(&mut c, "VIRTUAL-2"), b);
    assert!(!exists(&mut c, &own), "its old picture goes");
}

/// …and one whose switch never comes, or fails, shows what its group shows after all.
#[test]
fn an_output_regrouped_for_a_switch_that_never_shows_joins_its_group() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let (all, own) = all_beside_own(&mut c);
    let regroup = |c: &mut Client| {
        c.ok(
            "set",
            json!({"path": "out:VIRTUAL-2.group", "value": "all", "switch_follows": true}),
        );
        c.step(16);
        assert_ne!(content(c, "VIRTUAL-2"), all, "it waits for the switch first");
    };
    regroup(&mut c);
    wait_for(Duration::from_secs(5), "it joins its group", || {
        c.step(16);
        (content(&mut c, "VIRTUAL-2") == all).then_some(())
    });
    for _ in 0..4 {
        c.step(16);
    }
    assert!(!exists(&mut c, &own), "its old picture goes");

    // the switch comes and fails
    c.ok("set", json!({"path": "out:VIRTUAL-2.group", "value": "s1"}));
    let r = c.ok(
        "transition",
        json!({"outputs": "outs:s1", "to": {"kind": "color", "color": [0, 255, 0]}}),
    );
    c.step_until_event(16, 60, "transition.done", r["corr"].as_str().unwrap());
    regroup(&mut c);
    let r = c.ok(
        "transition",
        json!({"outputs": "outs:all", "to": {"kind": "image", "path": "/nonexistent/picture.png"}}),
    );
    c.step_until_event(16, 400, "transition.failed", r["corr"].as_str().unwrap());
    c.step(16);
    c.step(16);
    assert_eq!(content(&mut c, "VIRTUAL-2"), all, "the group's after the failure");

    // one asked for in the group it left, ended by the move, isn't the switch it waits for
    c.ok("set", json!({"path": "out:VIRTUAL-2.group", "value": "s1"}));
    let switch = |c: &mut Client, rgb: [u8; 3]| {
        c.ok("transition", json!({"outputs": "outs:s1", "to": {"kind": "color", "color": rgb}}))
    };
    let r = switch(&mut c, [0, 255, 0]);
    c.step_until_event(16, 60, "transition.done", r["corr"].as_str().unwrap());
    switch(&mut c, [0, 0, 255]);
    regroup(&mut c);
}

/// "Sound from" (`player.sound_from`): the first entry that applies is heard, the others sit at `gain.heard`
/// −96, each change a ramp; a switch to a wallpaper without sound hands the sound to the next entry at its
/// start and a switch back takes it again, with no backend there to say so.
#[test]
fn the_sound_list_picks_who_is_heard() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["transition.", "sound."]}));
    let show = |c: &mut Client, group: &str, to: Value| -> String {
        let r = c.ok(
            "transition",
            json!({"outputs": format!("outs:{group}"), "to": to}),
        );
        let corr = r["corr"].as_str().unwrap().to_string();
        c.step_until_event(16, 400, "transition.done", &corr);
        r["to"].as_str().unwrap().to_string()
    };
    let heard = |c: &mut Client, id: &str| {
        c.ok("state", json!({}))["graph"][id]["gain"]["heard"]
            .as_f64()
            .unwrap_or(0.0)
    };
    let red = json!({"path": s(&ensure_clip("tr_red_10s", RED_10S)), "loop": true});
    let blue = json!({"path": s(&ensure_clip("tr_blue_10s", BLUE_10S)), "loop": true});
    c.ok("set", json!({"path": "out:VIRTUAL-2.group", "value": "s2"}));
    let list = |o: [&str; 4]| json!({"path": "player.sound_from", "value": {"order": o, "screens": ["VIRTUAL-1", "VIRTUAL-2"]}});
    c.ok("set", list(["VIRTUAL-1", "VIRTUAL-2", "all", "loudest"]));
    let a = show(&mut c, "all", red.clone());
    let b = show(&mut c, "s2", blue);
    for _ in 0..4 {
        c.step(16);
    }
    assert_eq!(
        (heard(&mut c, &a), heard(&mut c, &b)),
        (0.0, -96.0),
        "Only VIRTUAL-1"
    );
    assert_eq!(
        get(&mut c, "player.sound_by")["result"]["value"],
        "VIRTUAL-1"
    );
    assert_eq!(get(&mut c, "out:VIRTUAL-2.heard")["result"]["value"], false);

    // reordered: a ramp, never a step
    c.ok("set", list(["VIRTUAL-2", "VIRTUAL-1", "all", "loudest"]));
    c.step(10);
    let (ga, gb) = (heard(&mut c, &a), heard(&mut c, &b));
    assert!(
        ga < 0.0 && ga > -90.0 && gb < 0.0 && gb > -90.0,
        "mid-ramp: {ga} / {gb}"
    );
    c.step(40);
    assert_eq!(
        (heard(&mut c, &a), heard(&mut c, &b)),
        (-96.0, 0.0),
        "Only VIRTUAL-2"
    );

    // VIRTUAL-2 to a picture without sound and back
    show(&mut c, "s2", json!({"kind": "color", "color": [0, 255, 0]}));
    c.step(40);
    assert_eq!(
        heard(&mut c, &a),
        0.0,
        "VIRTUAL-2 has no sound: the next entry"
    );
    let b = show(
        &mut c,
        "s2",
        json!({"path": s(&ensure_clip("tr_blue_10s", BLUE_10S)), "loop": true}),
    );
    c.step(40);
    assert_eq!(
        (heard(&mut c, &a), heard(&mut c, &b)),
        (-96.0, 0.0),
        "and back"
    );

    // the loudest by its set volume; at the floor its track is silent
    c.ok("set", list(["loudest", "VIRTUAL-1", "VIRTUAL-2", "all"]));
    c.step(40);
    assert_eq!(
        (heard(&mut c, &a), heard(&mut c, &b)),
        (0.0, -96.0),
        "a tie: the first screen"
    );
    c.ok(
        "set",
        json!({"path": format!("{a}.gain.user"), "value": -10}),
    );
    c.step(40);
    assert_eq!(
        (heard(&mut c, &a), heard(&mut c, &b)),
        (-96.0, 0.0),
        "turned down: the other"
    );
    c.ok(
        "set",
        json!({"path": format!("{b}.loudness_lufs"), "value": -120}),
    );
    c.step(40);
    assert_eq!(
        (heard(&mut c, &a), heard(&mut c, &b)),
        (0.0, -96.0),
        "a silent track"
    );

    // a screen out of use, and all on one group again
    c.ok("set", list(["VIRTUAL-1", "VIRTUAL-2", "all", "loudest"]));
    c.ok(
        "set",
        json!({"path": format!("{b}.loudness_lufs"), "value": -14}),
    );
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-1"}));
    c.step(40);
    assert_eq!(heard(&mut c, &b), 0.0, "VIRTUAL-1 unplugged");
    assert_eq!(get(&mut c, "player.sound_by")["result"]["value"], "");
}

/// An effect on one screen that moves the sound to or from another takes the other's sound out or in over
/// the whole effect, as its own two sides: a 30 ms step would leave a dip (or both at once). The wallpaper
/// it takes away keeps its `gain.heard`: raised, an unheard one would burst in for the effect's length.
#[test]
fn a_fade_hands_the_sound_to_another_screen() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["transition."]}));
    let clip = |name: &str, spec| s(&ensure_clip(name, spec)).to_string();
    let (red, blue) = (clip("tr_red_10s", RED_10S), clip("tr_blue_10s", BLUE_10S));
    let video = |path: &str, db: f64| json!({"path": path, "loop": true, "gain.user": db});
    c.ok("set", json!({"path": "out:VIRTUAL-2.group", "value": "s2"}));
    let list = |o: [&str; 2]| json!({"path": "player.sound_from", "value": {"order": o, "screens": ["VIRTUAL-1", "VIRTUAL-2"]}});
    c.ok("set", list(["VIRTUAL-1", "VIRTUAL-2"]));
    let heard = |c: &mut Client, id: &str| {
        c.ok("state", json!({}))["graph"][id]["gain"]["heard"]
            .as_f64()
            .unwrap_or(0.0)
    };
    // Switches `group` with a 1 s fade. → B, and `watch`'s `gain.heard` early, half-way and after it
    let fade = |c: &mut Client, group: &str, to: Value, watch: &str| -> (String, [f64; 3]) {
        let r = c.ok(
            "transition",
            json!({"outputs": format!("outs:{group}"), "to": to, "effect_id": "fade", "duration_ms": 1000}),
        );
        let corr = r["corr"].as_str().unwrap().to_string();
        c.step_until_event(16, 400, "transition.started", &corr);
        let mut at = [0.0; 3];
        for (v, n) in at.iter_mut().zip([5, 26]) {
            for _ in 0..n {
                c.step(16);
            }
            *v = heard(c, watch);
        }
        c.step_until_event(16, 400, "transition.done", &corr);
        c.step(40);
        at[2] = heard(c, watch);
        (r["to"].as_str().unwrap().to_string(), at)
    };
    let green = json!({"kind": "color", "color": [0, 255, 0]});
    fade(&mut c, "all", green.clone(), "");
    let (b, _) = fade(&mut c, "s2", video(&blue, 0.0), "");
    assert_eq!(heard(&mut c, &b), 0.0, "VIRTUAL-1 shows no sound: VIRTUAL-2's");

    // equal power half-way is -3 dB; the steps land a little off it
    let (a, [early, mid, end]) = fade(&mut c, "all", video(&red, 0.0), &b);
    assert!(early > -1.0 && early < 0.0, "VIRTUAL-2's leaves with the fade: {early}");
    assert!(mid > -6.0 && mid < -1.5, "half-way: {mid}");
    assert_eq!((end, heard(&mut c, &a)), (-96.0, 0.0), "the fade is over");

    let (_, [early, mid, end]) = fade(&mut c, "all", green, &b);
    assert!(early < -12.0 && early > -96.0, "VIRTUAL-2's comes back with the fade: {early}");
    assert!(mid > -6.0 && mid < -1.5, "half-way: {mid}");
    assert_eq!(end, 0.0);

    // the unheard one leaves, a louder one comes: it stays unheard to its end
    c.ok("set", list(["loudest", "VIRTUAL-1"]));
    let (quiet, _) = fade(&mut c, "all", video(&red, -30.0), &b);
    assert_eq!((heard(&mut c, &quiet), heard(&mut c, &b)), (-96.0, 0.0), "VIRTUAL-2 is louder");
    let (_, [early, mid, _]) = fade(&mut c, "all", video(&red, 10.0), &quiet);
    assert_eq!((early, mid), (-96.0, -96.0), "the leaving one is never heard");
}

/// VIRTUAL-1 (group `all`) plays red and is heard, VIRTUAL-2 (`s2`) plays blue, silenced. → (red, blue)
fn two_sounding_screens(c: &mut Client) -> (String, String) {
    c.ok("subscribe", json!({"topics": ["transition."]}));
    c.ok("set", json!({"path": "out:VIRTUAL-2.group", "value": "s2"}));
    c.ok("set", sound_from(["VIRTUAL-1", "VIRTUAL-2"]));
    let (red, blue) = (
        ensure_clip("tr_red_10s", RED_10S),
        ensure_clip("tr_blue_10s", BLUE_10S),
    );
    let mut show = |group: &str, path: &Path| {
        let r = c.ok(
            "transition",
            json!({"outputs": format!("outs:{group}"), "to": {"path": s(path), "loop": true}}),
        );
        c.step_until_event(16, 400, "transition.done", r["corr"].as_str().unwrap());
        c.step(40);
        r["to"].as_str().unwrap().to_string()
    };
    let ids = (show("all", &red), show("s2", &blue));
    assert_eq!((heard_db(c, &ids.0), heard_db(c, &ids.1)), (0.0, -96.0));
    ids
}

fn sound_from(order: [&str; 2]) -> Value {
    json!({"path": "player.sound_from",
           "value": {"order": order, "screens": ["VIRTUAL-1", "VIRTUAL-2", "VIRTUAL-3"]}})
}

fn heard_db(c: &mut Client, id: &str) -> f64 {
    let v = c.ok("get", json!({"path": format!("{id}.gain.heard")}));
    v["value"].as_f64().unwrap()
}

/// Start `group`'s switch to a silent colour and step until its effect runs. → its corr
fn start_silent(c: &mut Client, group: &str, method: &str, duration_ms: u64) -> String {
    let r = c.ok(
        "transition",
        json!({"outputs": format!("outs:{group}"), "to": {"kind": "color", "color": [0, 255, 0]},
               "effect_id": "fade", "duration_ms": duration_ms, "method": method}),
    );
    let corr = r["corr"].as_str().unwrap().to_string();
    c.step_until_event(16, 400, "transition.started", &corr);
    corr
}

/// Reveal and frozen take the old wallpaper's sound out in 30 ms: the screen heard next comes as
/// fast, or the sound has a hole for most of the effect.
#[test]
fn a_reveal_hands_the_sound_over_at_once() {
    for method in ["reveal", "frozen"] {
        let Some(srv) = Serve::start() else { return };
        let mut c = srv.client();
        let (_, blue) = two_sounding_screens(&mut c);
        start_silent(&mut c, "all", method, 4000);
        for _ in 0..5 {
            c.step(16);
        }
        assert_eq!(heard_db(&mut c, &blue), 0.0, "{method}: VIRTUAL-2's is there at once");
    }
}

/// A full-live handover goes with the effect that causes it: its length whatever another screen
/// runs, held by a pause, over when the effect is cut short. A new "Sound from" order doesn't wait
/// for it.
#[test]
fn a_handover_keeps_to_its_own_effect() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok(
        "headless.add_output",
        json!({"name": "VIRTUAL-3", "width": 320, "height": 180, "hz": 60}),
    );
    c.ok("set", json!({"path": "out:VIRTUAL-3.group", "value": "s3"}));
    let (_, blue) = two_sounding_screens(&mut c);
    let red = json!({"path": s(&ensure_clip("tr_red_10s", RED_10S)), "loop": true});
    let steps = |c: &mut Client, n: usize| (0..n).for_each(|_| c.step(16));
    // red back on VIRTUAL-1, by a cut
    let back = |c: &mut Client| {
        let r = c.ok("transition", json!({"outputs": "outs:all", "to": red}));
        c.step_until_event(16, 400, "transition.done", r["corr"].as_str().unwrap());
        c.step(40);
        assert_eq!(heard_db(c, &blue), -96.0);
        r["to"].as_str().unwrap().to_string()
    };

    // another screen's long effect (its first wallpaper comes by a cut: nothing to fade from)
    let first = start_silent(&mut c, "s3", "full-live", 100);
    c.step_until_event(16, 400, "transition.done", &first);
    start_silent(&mut c, "s3", "full-live", 8000);
    let short = start_silent(&mut c, "all", "full-live", 1000);
    steps(&mut c, 31);
    let mid = heard_db(&mut c, &blue);
    assert!(mid > -6.0 && mid < -1.5, "half-way in its own effect: {mid}");

    // a pause
    c.ok("set", json!({"path": "player.paused", "value": true}));
    c.step(16);
    let held = heard_db(&mut c, &blue);
    steps(&mut c, 60);
    assert_eq!(heard_db(&mut c, &blue), held, "a pause holds it with the effect");
    c.ok("set", json!({"path": "player.paused", "value": false}));
    steps(&mut c, 8);
    let on = heard_db(&mut c, &blue);
    assert!(on > held && on < 0.0, "it goes on from there: {held} -> {on}");
    c.step_until_event(16, 400, "transition.done", &short);
    assert_eq!(heard_db(&mut c, &blue), 0.0);

    // cut short: a cut to another silent colour replaces it a little way in
    back(&mut c);
    start_silent(&mut c, "all", "full-live", 8000);
    steps(&mut c, 10);
    let early = heard_db(&mut c, &blue);
    assert!(early < -12.0, "only begun: {early}");
    c.ok(
        "transition",
        json!({"outputs": "outs:all", "to": {"kind": "color", "color": [0, 0, 255]}}),
    );
    steps(&mut c, 6);
    assert_eq!(heard_db(&mut c, &blue), 0.0, "not the 8 s of the effect that is gone");

    // the order changes mid-effect: the outgoing wallpaper isn't heard under the new one
    let red = back(&mut c);
    start_silent(&mut c, "all", "full-live", 8000);
    steps(&mut c, 10);
    assert_eq!(heard_db(&mut c, &red), 0.0, "the transition alone fades it out");
    c.ok("set", sound_from(["VIRTUAL-2", "VIRTUAL-1"]));
    steps(&mut c, 6);
    assert_eq!((heard_db(&mut c, &red), heard_db(&mut c, &blue)), (-96.0, 0.0));
}

/// At least one output stays in use: disabling the last one is refused and changes nothing.
#[test]
fn the_last_output_in_use_cannot_be_disabled() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok(
        "set",
        json!({"path": "out:VIRTUAL-2.enabled", "value": false}),
    );
    let e = c.err(
        "set",
        json!({"path": "out:VIRTUAL-1.enabled", "value": false}),
    );
    assert_eq!(e["code"], "unsupported", "{e}");
    assert!(
        e["message"]
            .as_str()
            .unwrap()
            .contains("at least one output stays in use"),
        "{e}"
    );
    assert_eq!(
        get(&mut c, "out:VIRTUAL-1.enabled")["result"]["value"],
        true
    );
    let e = c.err("set", json!({"path": "out:*.enabled", "value": false}));
    assert_eq!(e["code"], "unsupported", "{e}");
    assert_eq!(
        get(&mut c, "out:VIRTUAL-1.enabled")["result"]["value"],
        true
    );
    // a broadcast over two outputs in use is checked as a whole: refused, neither changes
    c.ok(
        "set",
        json!({"path": "out:VIRTUAL-2.enabled", "value": true}),
    );
    let e = c.err("set", json!({"path": "out:*.enabled", "value": false}));
    assert_eq!(e["code"], "unsupported", "{e}");
    for o in ["VIRTUAL-1", "VIRTUAL-2"] {
        assert_eq!(
            get(&mut c, &format!("out:{o}.enabled"))["result"]["value"],
            true,
            "{o}"
        );
    }
}

/// With no output at all, a transition on a group alias is parked like one on `out:*`.
#[test]
fn a_parked_transition_on_a_group_alias_is_accepted() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-1"}));
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-2"}));
    let r = c.ok(
        "transition",
        json!({"outputs": "outs:all", "to": {"kind": "color", "color": [32, 48, 64]}, "align": "now"}),
    );
    assert_eq!(r["parked"], json!(true), "{r}");
    let st = c.ok("state", json!({}));
    assert_eq!(st["parked"], r["to"], "{st}");
}

/// An output moving into a group whose picture is still loading waits for it behind the
/// picture it showed, then shows it (the wait is never dropped for the layer not being empty),
/// and what it showed before goes.
#[test]
fn regrouping_onto_a_waiting_peer_waits_behind_its_picture() {
    let Some((srv, _dir, id)) =
        restore_scene("api-regroup-wait", slow_scene(), json!({}), &[], |_| {})
    else {
        return;
    };
    let mut c = srv.client();
    c.ok("set", json!({"path": "out:VIRTUAL-2.group", "value": "s1"}));
    let r = c.ok(
        "transition",
        json!({"outputs": "outs:s1", "to": {"kind": "color", "color": [30, 60, 90]}}),
    );
    let own = r["to"].as_str().unwrap().to_string();
    wait_for(Duration::from_secs(5), "VIRTUAL-2 shows its own", || {
        (content(&mut c, "VIRTUAL-2") == own).then_some(())
    });
    not_ready_yet(&c.ok("state", json!({})), &id);
    c.ok(
        "set",
        json!({"path": "out:VIRTUAL-2.group", "value": "all"}),
    );
    std::thread::sleep(Duration::from_millis(200));
    let st = c.ok("state", json!({}));
    not_ready_yet(&st, &id);
    assert_eq!(
        state_output(&st, "VIRTUAL-2")["pending"],
        json!(id),
        "it waits: {st}"
    );
    assert_eq!(content(&mut c, "VIRTUAL-2"), own, "behind its picture");
    wait_for(Duration::from_secs(20), "it shows All's", || {
        (content(&mut c, "VIRTUAL-2") == id).then_some(())
    });
    wait_for(Duration::from_secs(5), "its own picture goes", || {
        let st = c.ok("state", json!({}));
        st["graph"].get(&own).is_none().then_some(())
    });
}

/// The last output in use unplugged while the others stay out of use: the first of them comes
/// into use and shows the wallpaper the removed one showed (the same source, never a new one).
#[test]
fn removing_the_last_output_in_use_brings_another_into_use() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let sv = create_src(
        &mut c,
        json!({"path": s(&ensure_clip("tr_red_10s", RED_10S)), "loop": true}),
    );
    c.ok(
        "set",
        json!({"path": "lay:VIRTUAL-1:main.content", "value": sv}),
    );
    c.ok(
        "set",
        json!({"path": "out:VIRTUAL-2.enabled", "value": false}),
    );
    for _ in 0..3 {
        c.step(16);
    }
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-1"}));
    for _ in 0..3 {
        c.step(16);
    }
    assert_eq!(
        get(&mut c, "out:VIRTUAL-2.enabled")["result"]["value"],
        true
    );
    assert_eq!(
        content(&mut c, "VIRTUAL-2"),
        sv,
        "the same source, moved over"
    );
    assert!(exists(&mut c, &sv));
}

/// The last output in use unplugged while it waits for a restored source still loading: the
/// output brought into use waits for that picture too, never composes the source before it has
/// one.
#[test]
fn the_output_brought_into_use_waits_for_a_loading_source() {
    let Some((srv, _dir, id)) =
        restore_scene("api-keep-one-wait", slow_scene(), json!({}), &[], |_| {})
    else {
        return;
    };
    let mut c = srv.client();
    c.ok(
        "set",
        json!({"path": "out:VIRTUAL-2.enabled", "value": false}),
    );
    not_ready_yet(&c.ok("state", json!({})), &id);
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-1"}));
    std::thread::sleep(Duration::from_millis(200));
    let st = c.ok("state", json!({}));
    not_ready_yet(&st, &id);
    assert_eq!(
        get(&mut c, "out:VIRTUAL-2.enabled")["result"]["value"],
        true
    );
    assert_ne!(
        content(&mut c, "VIRTUAL-2"),
        id,
        "the source before its picture: {st}"
    );
    assert_eq!(
        state_output(&st, "VIRTUAL-2")["pending"],
        json!(id),
        "it waits: {st}"
    );
    wait_for(Duration::from_secs(20), "it shows it", || {
        (content(&mut c, "VIRTUAL-2") == id).then_some(())
    });
}

/// An output still waiting for the group it left (a restored source loading) moved into a group
/// whose program has a switch on its way: the old wait is dropped and the program's item comes
/// back once its switch settles — never the old group's picture.
#[test]
fn an_output_waiting_for_its_old_group_rejoins_a_busy_program() {
    let spec = SyntheticSpec {
        load_ms: 8000,
        ..synth(Pattern::FrameIndex)
    };
    let Some((srv, _dir, id)) = restore_scene("api-rejoin-waiting", spec, json!({}), &[], |_| {})
    else {
        return;
    };
    let mut c = srv.client();
    let items: Vec<Value> = (0..2u8)
        .map(|i| json!({"path": s(&common::solid_png(&format!("api-rw{i}"), [40 * i, 200, 60]))}))
        .collect();
    let s1_path = |c: &mut Client| -> String {
        let st = c.ok("state", json!({}));
        st["programs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == "prog:s1")
            .and_then(|p| p["path"].as_str())
            .unwrap_or("")
            .to_string()
    };
    let path_on = |c: &mut Client, o: &str| -> String {
        let cv = content(c, o);
        if cv.is_empty() {
            return cv;
        }
        get(c, &format!("{cv}.path"))["result"]["value"]
            .as_str()
            .unwrap_or("")
            .to_string()
    };
    c.ok("set", json!({"path": "out:VIRTUAL-2.group", "value": "s1"}));
    c.ok(
        "create",
        json!({"kind": "program", "id": "prog:s1", "props": {
            "items": items, "seed": 1, "outputs": "outs:s1", "mode": "timer", "interval_ms": 60_000,
            "transition": {"enabled": true, "effects": ["fade"], "duration_ms": 800, "method": "full-live"}}}),
    );
    c.ok("program.play", json!({"id": "prog:s1"}));
    wait_for(Duration::from_secs(5), "prog:s1 plays on VIRTUAL-2", || {
        let p = s1_path(&mut c);
        (!p.is_empty() && path_on(&mut c, "VIRTUAL-2") == p).then_some(())
    });
    c.ok("program.next", json!({"id": "prog:s1"}));
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-2"}));
    c.ok("set", json!({"path": "out:VIRTUAL-1.group", "value": "s1"}));
    let st = c.ok("state", json!({}));
    let shows_s1 = wait_for(
        Duration::from_secs(12),
        "VIRTUAL-1 shows prog:s1's item",
        || {
            let (p, on) = (s1_path(&mut c), path_on(&mut c, "VIRTUAL-1"));
            assert_ne!(
                content(&mut c, "VIRTUAL-1"),
                id,
                "VIRTUAL-1 shows the group it left (moved at {st})"
            );
            (!p.is_empty() && on == p).then_some(on)
        },
    );
    // past the restored source's load: still prog:s1's
    std::thread::sleep(Duration::from_millis(9000u64.saturating_sub(2000)));
    assert_eq!(
        path_on(&mut c, "VIRTUAL-1"),
        shows_s1,
        "{}",
        c.ok("state", json!({}))
    );
}

/// A `frozen` effect running on VIRTUAL-1 alone, from A to B (both 10 s clips) → B's id.
fn frozen_on_virtual_1(c: &mut Client) -> String {
    c.ok("subscribe", json!({"topics": ["transition."]}));
    let a_clip = ensure_clip("tr_red_10s", RED_10S);
    let b_clip = ensure_clip("tr_blue_10s", BLUE_10S);
    let a = c.ok(
        "create",
        json!({"kind": "source", "props": {"path": s(&a_clip), "loop": true}}),
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    show_all(c, &a);
    for _ in 0..5 {
        c.step(16);
    }
    let r = c.ok(
        "transition",
        json!({"outputs": "out:VIRTUAL-1", "to": {"path": s(&b_clip), "loop": true},
               "effect_id": "fade", "duration_ms": 3000, "method": "frozen", "align": "now"}),
    );
    let corr = r["corr"].as_str().unwrap().to_string();
    let b = r["to"].as_str().unwrap().to_string();
    c.step_until_event(16, 60, "transition.started", &corr);
    for _ in 0..5 {
        c.step(16);
    }
    assert_eq!(
        get(c, &format!("{b}.paused"))["result"]["value"],
        json!(true),
        "frozen"
    );
    b
}

/// `output` shows B, playing, and B's gains come up to unity.
fn plays_audibly(c: &mut Client, output: &str, b: &str) {
    for _ in 0..40 {
        c.step(16);
    }
    assert_eq!(content(c, output), b, "B shows on {output}");
    assert_eq!(
        get(c, &format!("{b}.paused"))["result"]["value"],
        json!(false),
        "B plays"
    );
    let mut t = 0;
    loop {
        let x = get(c, &format!("{b}.gain.xfade"))["result"]["value"].as_f64();
        let k = get(c, &format!("{b}.gain.anticlick"))["result"]["value"].as_f64();
        if x == Some(0.0) && k == Some(0.0) {
            break;
        }
        assert!(
            t < 3000,
            "B still silent {t} ms after: xfade {x:?}, anticlick {k:?}"
        );
        c.step(16);
        t += 16;
    }
}

/// A `frozen` effect running on a group's only output, and that output moved to a group with no
/// peer and no program: the switch ends there as a newer request would end it — B shows,
/// playing and audible — never committed unseen with B paused and silent on a screen that still
/// shows it.
#[test]
fn a_lone_output_leaving_its_group_mid_freeze_plays_its_b() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let b = frozen_on_virtual_1(&mut c);
    c.ok(
        "set",
        json!({"path": "out:VIRTUAL-1.group", "value": "lone"}),
    );
    plays_audibly(&mut c, "VIRTUAL-1", &b);
}

/// The last output in use removed mid-`frozen` effect while another stays out of use: that one
/// comes into use showing B, playing and audible — never B committed unseen, paused and silent.
#[test]
fn removing_the_last_output_in_use_mid_freeze_plays_its_b() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok(
        "set",
        json!({"path": "out:VIRTUAL-2.enabled", "value": false}),
    );
    let b = frozen_on_virtual_1(&mut c);
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-1"}));
    assert_eq!(
        get(&mut c, "out:VIRTUAL-2.enabled")["result"]["value"],
        true
    );
    plays_audibly(&mut c, "VIRTUAL-2", &b);
}

/// A switch still before its effect (waiting for A's end) on a group's only output, and that
/// output moved to a group with no peer and no program: the switch is cancelled there and A
/// stays on screen, playing — never released while the output still shows it.
#[test]
fn a_lone_output_leaving_its_group_before_the_effect_keeps_a() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let a_clip = ensure_clip("tr_red_10s", RED_10S);
    let b_clip = ensure_clip("tr_blue_10s", BLUE_10S);
    let a = c.ok(
        "create",
        json!({"kind": "source", "props": {"path": s(&a_clip), "loop": true}}),
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    c.ok(
        "set",
        json!({"path": "lay:VIRTUAL-1:main.content", "value": a}),
    );
    for _ in 0..3 {
        c.step(16);
    }
    let r = c.ok(
        "transition",
        json!({"outputs": "out:VIRTUAL-1", "to": {"path": s(&b_clip), "loop": true},
               "effect_id": "fade", "duration_ms": 500, "method": "full-live", "align": "end"}),
    );
    let b = r["to"].as_str().unwrap().to_string();
    for _ in 0..5 {
        c.step(16);
    }
    let st = c.ok("state", json!({}));
    assert_eq!(st["transitions"][0]["phase"], "waiting_start", "{st}");
    c.ok(
        "set",
        json!({"path": "out:VIRTUAL-1.group", "value": "lone"}),
    );
    for _ in 0..60 {
        c.step(16);
    }
    let st = c.ok("state", json!({}));
    assert_eq!(content(&mut c, "VIRTUAL-1"), a, "A stays: {st}");
    assert!(exists(&mut c, &a), "A is still a source: {st}");
    assert_eq!(
        get(&mut c, &format!("{a}.paused"))["result"]["value"],
        json!(false),
        "A plays"
    );
    assert!(!exists(&mut c, &b), "the cancelled B goes: {st}");
}

/// The last output in use removed while a switch on it still waits for A's end, another output
/// out of use: that one comes into use showing A, playing — never A ramped out and the unloaded
/// B moved over paused and silent.
#[test]
fn removing_the_last_output_in_use_before_the_effect_keeps_a() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok(
        "set",
        json!({"path": "out:VIRTUAL-2.enabled", "value": false}),
    );
    let a_clip = ensure_clip("tr_red_10s", RED_10S);
    let b_clip = ensure_clip("tr_blue_10s", BLUE_10S);
    let a = c.ok(
        "create",
        json!({"kind": "source", "props": {"path": s(&a_clip), "loop": true}}),
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    c.ok(
        "set",
        json!({"path": "lay:VIRTUAL-1:main.content", "value": a}),
    );
    for _ in 0..3 {
        c.step(16);
    }
    let r = c.ok(
        "transition",
        json!({"outputs": "out:VIRTUAL-1", "to": {"path": s(&b_clip), "loop": true},
               "effect_id": "fade", "duration_ms": 500, "method": "full-live", "align": "end"}),
    );
    let b = r["to"].as_str().unwrap().to_string();
    for _ in 0..5 {
        c.step(16);
    }
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-1"}));
    for _ in 0..60 {
        c.step(16);
    }
    let st = c.ok("state", json!({}));
    assert_eq!(content(&mut c, "VIRTUAL-2"), a, "A moves over: {st}");
    assert_eq!(
        get(&mut c, &format!("{a}.paused"))["result"]["value"],
        json!(false),
        "A plays"
    );
    assert!(!exists(&mut c, &b), "the cancelled B goes: {st}");
}

/// What only a disabled output showed is ramped out and destroyed, never cut audible.
#[test]
fn disabling_an_output_retires_what_only_it_showed() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let x = color(&mut c, [0, 255, 0]);
    c.ok(
        "set",
        json!({"path": "lay:VIRTUAL-1:main.content", "value": x}),
    );
    let sv = create_src(
        &mut c,
        json!({"path": s(&ensure_clip("tr_red_10s", RED_10S)), "loop": true}),
    );
    c.ok(
        "set",
        json!({"path": "lay:VIRTUAL-2:main.content", "value": sv}),
    );
    for _ in 0..3 {
        c.step(16);
    }
    c.ok(
        "set",
        json!({"path": "out:VIRTUAL-2.enabled", "value": false}),
    );
    c.step(16);
    assert!(exists(&mut c, &sv), "ramping, not cut");
    let ac = get(&mut c, &format!("{sv}.gain.anticlick"))["result"]["value"]
        .as_f64()
        .unwrap();
    assert!(ac < -1.0 && ac > -96.0, "mid-ramp anticlick {ac}");
    c.step(16);
    c.step(16);
    assert!(!exists(&mut c, &sv), "destroyed after its ramp");
    assert_eq!(
        content(&mut c, "VIRTUAL-1"),
        x,
        "the other output is untouched"
    );
}

/// A removed output's own wallpaper (shown nowhere else) is ramped out and
/// destroyed; `srcs:*` never targets it.
#[test]
fn remove_output_retires_what_only_it_showed() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let x = color(&mut c, [0, 255, 0]);
    c.ok(
        "set",
        json!({"path": "lay:VIRTUAL-1:main.content", "value": x}),
    );
    let sv = create_src(
        &mut c,
        json!({"path": s(&ensure_clip("tr_red_10s", RED_10S)), "loop": true}),
    );
    c.ok(
        "set",
        json!({"path": "lay:VIRTUAL-2:main.content", "value": sv}),
    );
    for _ in 0..3 {
        c.step(16);
    }
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-2"}));
    assert_eq!(
        srcs_targets(&mut c, "gain.user", json!(-3)),
        vec![x.clone()]
    );
    c.step(16);
    assert!(exists(&mut c, &sv), "ramping, not cut");
    let ac = get(&mut c, &format!("{sv}.gain.anticlick"))["result"]["value"]
        .as_f64()
        .unwrap();
    assert!(ac < -1.0 && ac > -96.0, "mid-ramp anticlick {ac}");
    c.step(16);
    c.step(16);
    assert!(!exists(&mut c, &sv), "destroyed after its ramp");
    let p = c.ok("probe", json!({"name": "sources"}));
    assert!(
        !p["sources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["id"] == sv),
        "{p}"
    );
    assert_eq!(
        content(&mut c, "VIRTUAL-1"),
        x,
        "the other output is untouched"
    );
}

/// With no output left the current wallpaper is parked (paused, silent, reachable by
/// `srcs:*`); the next output shows it and it plays again.
#[test]
fn remove_all_outputs_parks_and_readd_resumes() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let sv = create_src(
        &mut c,
        json!({"path": s(&ensure_clip("tr_red_10s", RED_10S)), "loop": true}),
    );
    show_all(&mut c, &sv);
    for _ in 0..3 {
        c.step(16);
    }
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-1"}));
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-2"}));
    for _ in 0..3 {
        c.step(16);
    }
    assert!(exists(&mut c, &sv), "parked, not destroyed");
    assert_eq!(
        get(&mut c, &format!("{sv}.paused"))["result"]["value"],
        json!(true)
    );
    assert_eq!(
        c.ok("state", json!({}))["graph"][&sv]["gain_effective_db"],
        json!(-96.0),
        "parked = silent"
    );
    assert_eq!(
        srcs_targets(&mut c, "gain.user", json!(-4)),
        vec![sv.clone()]
    );
    c.ok(
        "headless.add_output",
        json!({"name": "VIRTUAL-3", "width": 320, "height": 180, "hz": 60}),
    );
    assert_eq!(
        content(&mut c, "VIRTUAL-3"),
        sv,
        "the parked wallpaper is shown"
    );
    for _ in 0..3 {
        c.step(16);
    }
    assert_eq!(
        get(&mut c, &format!("{sv}.paused"))["result"]["value"],
        json!(false)
    );
    let st = c.ok("state", json!({}));
    assert_eq!(st["graph"][&sv]["gain_effective_db"], json!(-4.0), "{st}");
    let t1 = c.ok("probe", json!({"name": "sources"}))["sources"][0]["virtual_t"]
        .as_f64()
        .unwrap();
    c.step(100);
    let t2 = c.ok("probe", json!({"name": "sources"}))["sources"][0]["virtual_t"]
        .as_f64()
        .unwrap();
    assert!(t2 > t1 + 0.05, "it plays again: {t1} → {t2}");
}

/// A transition whose outputs all disappear is committed; its B is parked.
#[test]
fn remove_all_outputs_mid_transition_commits_and_parks_b() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["transition."]}));
    let a = create_src(
        &mut c,
        json!({"path": s(&ensure_clip("tr_red_10s", RED_10S)), "loop": true}),
    );
    show_all(&mut c, &a);
    for _ in 0..3 {
        c.step(16);
    }
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"path": s(&ensure_clip("tr_blue_10s", BLUE_10S)), "loop": true},
               "effect_id": "fade", "duration_ms": 1000}),
    );
    let corr = r["corr"].as_str().unwrap().to_string();
    let b = r["to"].as_str().unwrap().to_string();
    c.step_until_event(16, 100, "transition.started", &corr);
    c.step(16);
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-1"}));
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-2"}));
    let evs = c.step_until_event(16, 20, "transition.done", &corr);
    let handoff = evs
        .iter()
        .find(|e| e["event"] == "transition.handoff" && e["corr"] == corr)
        .unwrap_or_else(|| panic!("no handoff: {evs:?}"));
    assert_eq!(handoff["committed"], json!(true), "{handoff}");
    for _ in 0..3 {
        c.step(16);
    }
    assert!(!exists(&mut c, &a), "A destroyed");
    assert!(exists(&mut c, &b), "B parked");
    assert_eq!(
        get(&mut c, &format!("{b}.paused"))["result"]["value"],
        json!(true)
    );
    assert_eq!(srcs_targets(&mut c, "gain.user", json!(0)), vec![b.clone()]);
    assert!(audible(&mut c).is_empty());
    c.ok(
        "headless.add_output",
        json!({"name": "VIRTUAL-3", "width": 320, "height": 180, "hz": 60}),
    );
    for _ in 0..3 {
        c.step(16);
    }
    assert_eq!(content(&mut c, "VIRTUAL-3"), b);
    assert_eq!(audible(&mut c), vec![b]);
}

/// Item 10: `destroy` of an audible source ramps it to silence before it goes.
#[test]
fn destroy_ramps_audible_source_out() {
    let Some(mut srv) = Serve::start() else {
        return;
    };
    let serial = srv._serial.take();
    drop(srv);
    let srv = Serve::spawn_in(new_root(), &["--clock", "real"], serial);
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["source."]}));
    let id = create_src(
        &mut c,
        json!({"path": s(&ensure_clip("tr_red_10s", RED_10S))}),
    );
    show_all(&mut c, &id);
    let t = Instant::now();
    while !c
        .events
        .iter()
        .any(|e| e["event"] == "source.ready" && e["id"] == id)
    {
        assert!(t.elapsed() < Duration::from_secs(5), "never ready");
        let evs = c.drain_events();
        c.events.extend(evs);
    }
    std::thread::sleep(Duration::from_millis(200));
    c.ok("destroy", json!({ "id": id }));
    let mut seen = Vec::new();
    let t = Instant::now();
    loop {
        let r = get(&mut c, &format!("{id}.gain.anticlick"));
        if r["ok"] != json!(true) {
            break;
        }
        seen.push(r["result"]["value"].as_f64().unwrap());
        assert!(
            t.elapsed() < Duration::from_secs(2),
            "never destroyed: {seen:?}"
        );
    }
    assert!(
        seen.iter().any(|v| *v < -0.5 && *v > -95.0),
        "no ramp seen between destroy and removal: {seen:?}"
    );
    let t = Instant::now();
    let teardown = loop {
        let l = c.ok("logs", json!({"kind_prefix": "source.teardown"}));
        if let Some(e) = l["events"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["id"] == id)
        {
            break e.clone();
        }
        assert!(t.elapsed() < Duration::from_secs(2), "no source.teardown");
        std::thread::sleep(Duration::from_millis(10));
    };
    assert!(
        teardown["gain_db"].as_f64().unwrap() <= -95.9,
        "torn down while audible: {teardown}"
    );
}

/// Item 14: create + destroy at once, 20× (destroyed before the VO is up), never stalls
/// the loop and leaves nothing behind.
#[test]
fn rapid_create_destroy_never_stalls() {
    let Some(mut srv) = Serve::start() else {
        return;
    };
    let serial = srv._serial.take();
    drop(srv);
    let srv = Serve::spawn_in(new_root(), &["--clock", "real"], serial);
    let mut c = srv.client();
    let clip = ensure_clip("tr_red_10s", RED_10S);
    c.ok("probe", json!({"name": "loop", "args": {"reset": true}}));
    for _ in 0..20 {
        let id = create_src(&mut c, json!({"path": s(&clip)}));
        show_all(&mut c, &id);
        c.ok("destroy", json!({ "id": id }));
    }
    let t = Instant::now();
    loop {
        let p = c.ok("probe", json!({"name": "sources"}));
        if p["sources"].as_array().unwrap().is_empty() && p["dying"] == json!(0) {
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(5), "left behind: {p}");
        std::thread::sleep(Duration::from_millis(20));
    }
    let lp = c.ok("probe", json!({"name": "loop"}));
    // Opening is synchronous (mpv init — a known cost, reported apart as max_open_ms);
    // everything else, teardown included, stays under the bound.
    let busy = lp["max_busy_excl_open_ms"].as_f64().unwrap();
    println!(
        "rapid create/destroy: max busy {busy:.2} ms excl. opens (opens ≤ {} ms)",
        lp["max_open_ms"]
    );
    assert!(busy < 8.0, "loop busy {busy} ms: {lp}");
}

/// Item 8: a client's requests after a pending `step` are answered after it — a pipelined
/// step + capture captures the post-step frame.
#[test]
fn pipelined_step_then_capture() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    // A video on VIRTUAL-2 makes every step wait for its frame (a deferred reply).
    let v = create_src(
        &mut c,
        json!({"path": s(&ensure_clip("frame_index_120", ClipSpec::FrameIndex { frames: 120 }))}),
    );
    c.ok(
        "set",
        json!({"path": "lay:VIRTUAL-2:main.content", "value": v}),
    );
    c.step(16);
    let id = color(&mut c, [0, 255, 0]);
    let p = srv.path("pipe.png");
    let batch = format!(
        "{}\n{}\n{}\n",
        json!({"id": 101, "cmd": "set", "args": {"path": "lay:VIRTUAL-1:main.content", "value": id}}),
        json!({"id": 102, "cmd": "step", "args": {"ms": 16}}),
        json!({"id": 103, "cmd": "capture", "args": {"target": "out:VIRTUAL-1", "path": s(&p)}}),
    );
    c.w.write_all(batch.as_bytes()).unwrap();
    let mut ids = Vec::new();
    while ids.len() < 3 {
        let m = c.read_msg().expect("reply");
        if m.get("event").is_none() {
            assert_eq!(m["ok"], json!(true), "{m}");
            ids.push(m["id"].as_u64().unwrap());
        }
    }
    assert_eq!(ids, [101, 102, 103], "replies in request order");
    near(
        png_pixel(&p, 320, 180),
        [0, 255, 0],
        1,
        "capture after the step",
    );
}

/// `capture` never stalls the loop: the loop
/// only starts the GPU readback into a pixel-pack buffer; the PNG encode and the write run on
/// `lia-capture` straight from the mapped buffer, the reply comes once the file is complete,
/// and a request pipelined behind the capture is answered after it (per-client FIFO, like
/// `step`). Both targets (a 3840×1080 output, a 1920×1080 source), twice each: the first
/// capture at a size makes its buffer (the driver pins its memory: < 10 ms, once), a repeat's
/// request reuses it (< 1 ms — a synchronous readback alone took 2.5–3.0); the loop's longest
/// stretch around each < 10 ms (the encode on the loop took 810).
#[test]
fn capture_encodes_off_the_loop() {
    let Some(srv) = Serve::start_with(&["--clock", "real", "--outputs", "3840x1080@60"]) else {
        return;
    };
    let mut c = srv.client();
    let id = create_src(
        &mut c,
        json!({"path": s(&ensure_clip("tr_red_10s", RED_10S)), "loop": true}),
    );
    show_all(&mut c, &id);
    wait_playing(&mut c, &id, 0.3);
    let targets = ["out:VIRTUAL-1", "out:VIRTUAL-1", id.as_str(), id.as_str()];
    for (n, target) in targets.into_iter().enumerate() {
        let p = srv.path(&format!("big-{n}.png"));
        c.ok("probe", json!({"name": "loop", "args": {"reset": true}}));
        let batch = format!(
            "{}\n{}\n",
            json!({"id": 201, "cmd": "capture", "args": {"target": target, "path": s(&p)}}),
            json!({"id": 202, "cmd": "probe", "args": {"name": "loop"}}),
        );
        let t = Instant::now();
        c.w.write_all(batch.as_bytes()).unwrap();
        let mut replies = Vec::new();
        while replies.len() < 2 {
            let m = c.read_msg().expect("reply");
            if m.get("event").is_none() {
                assert_eq!(m["ok"], json!(true), "{m}");
                if m["id"] == 201 {
                    // the reply means the file is complete
                    let px = png_pixel(&p, 100, 100);
                    near(px, [255, 0, 0], 3, "the capture, read at its reply");
                    let w = if target == id { 1920 } else { 3840 };
                    assert_eq!(m["result"]["width"], w, "{m}");
                }
                replies.push(m);
            }
        }
        let took = t.elapsed();
        assert_eq!(
            replies
                .iter()
                .map(|m| m["id"].as_u64().unwrap())
                .collect::<Vec<_>>(),
            [201, 202],
            "replies in request order"
        );
        // the window since the reset covers the capture: every loop stretch and request
        let lp = c.ok("probe", json!({"name": "loop"}));
        let busy = lp["max_busy_ms"].as_f64().expect("max_busy_ms");
        let request = lp["max_request_ms"].as_f64().expect("max_request_ms");
        println!(
            "capture {target}: reply after {:.1} ms, loop max busy {busy:.2} ms (slowest \
             request {} {request:.3} ms)",
            took.as_secs_f64() * 1e3,
            lp["max_request_cmd"],
        );
        // The capture's own share of the loop: its request (≥ the slowest request's time)…
        let (bound, what) = if n % 2 == 0 {
            (10.0, "a first capture at its size")
        } else {
            (1.0, "a repeat capture")
        };
        assert!(
            request < bound,
            "{what} of {target} held the loop {request} ms: {lp}"
        );
        // …and nothing else stalls it meanwhile (the map/unmap/reply run in other dispatches;
        // the loop's own ticks compose 3840×1080 at 60 Hz in this debug build: ~1–2 ms).
        assert!(
            busy < 10.0,
            "the loop was busy {busy} ms during {what} of {target}: {lp}"
        );
    }
}

/// Item 8: a client that half-closes after a `step` still gets the (deferred) reply.
#[test]
fn half_closed_client_gets_step_reply() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let id = create_src(
        &mut c,
        json!({"path": s(&ensure_clip("frame_index_120", ClipSpec::FrameIndex { frames: 120 }))}),
    );
    show_all(&mut c, &id);
    c.step(16);
    let mut h = srv.client();
    h.w.write_all(format!("{}\n", json!({"id": 7, "cmd": "step", "args": {"ms": 500}})).as_bytes())
        .unwrap();
    h.w.shutdown(std::net::Shutdown::Write).unwrap();
    let m = h
        .read_msg()
        .expect("the deferred step reply before the close");
    assert_eq!(
        (m["id"].clone(), m["ok"].clone()),
        (json!(7), json!(true)),
        "{m}"
    );
    assert!(h.read_msg().is_none(), "closed after the reply");
}

/// Item 4: two servers started at once on one socket → exactly one serves; the other
/// names it.
#[test]
fn concurrent_starts_one_serves() {
    let Some(_srv) = Serve::start() else { return };
    for round in 0..5 {
        let root = new_root();
        let mut a = serve_cmd(&root, &[])
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut b = serve_cmd(&root, &[])
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // The loser exits quickly; the winner keeps serving.
        let t = Instant::now();
        let (loser, mut winner) = loop {
            if let Some(st) = a.try_wait().unwrap() {
                break ((a, st), b);
            }
            if let Some(st) = b.try_wait().unwrap() {
                break ((b, st), a);
            }
            assert!(
                t.elapsed() < Duration::from_secs(10),
                "round {round}: both still up"
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        let (mut lchild, lst) = loser;
        let mut err = String::new();
        lchild
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut err)
            .unwrap();
        assert!(!lst.success(), "round {round}: loser exit {lst}");
        let sock = root.join("run/liascape/liascape-player.sock");
        let t = Instant::now();
        let mut c = loop {
            if let Ok(s) = UnixStream::connect(&sock) {
                drop(s);
                break Client::connect(&sock);
            }
            assert!(
                winner.try_wait().unwrap().is_none(),
                "round {round}: winner died too; loser said {err}"
            );
            assert!(
                t.elapsed() < Duration::from_secs(10),
                "round {round}: no socket"
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        let pid = c.ok("hello", json!({}))["pid"].as_u64().unwrap();
        assert_eq!(pid, winner.id() as u64);
        assert!(
            err.contains(&format!("already running (pid {pid})")),
            "round {round}: {err}"
        );
        let _ = winner.kill();
        let _ = winner.wait();
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// Item 15: SIGTERM is a clean quit — exit 0, socket and lock file removed.
#[test]
fn sigterm_is_a_clean_exit() {
    let Some(mut srv) = Serve::start() else {
        return;
    };
    let mut c = srv.client();
    let id = create_src(
        &mut c,
        json!({"path": s(&ensure_clip("tr_red_10s", RED_10S))}),
    );
    show_all(&mut c, &id);
    c.step(16);
    let lock = srv.sock.with_extension("lock");
    assert!(lock.exists(), "lock file next to the socket");
    let pid = srv.child.as_ref().unwrap().id() as i32;
    unsafe { libc::kill(pid, libc::SIGTERM) };
    let st = srv
        .wait_exit(Duration::from_secs(5))
        .expect("no exit on SIGTERM");
    assert!(st.success(), "{st}");
    assert!(!srv.sock.exists(), "socket left behind");
    assert!(!lock.exists(), "lock left behind");
}

/// Item 15: a source capture is upright (top-red / bottom-blue clip).
#[test]
fn source_capture_is_upright() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let clip = ensure_clip(
        "split_red_over_blue",
        ClipSpec::SplitV {
            top: [255, 0, 0],
            bottom: [0, 0, 255],
            secs: 1.0,
        },
    );
    let id = create_src(&mut c, json!({ "path": s(&clip) }));
    show_all(&mut c, &id);
    c.step(16);
    c.step(16);
    let p = srv.path("split.png");
    let r = c.ok("capture", json!({"target": id, "path": s(&p)}));
    let h = r["height"].as_u64().unwrap() as u32;
    near(png_pixel(&p, 100, 10), [255, 0, 0], 3, "source capture top");
    near(
        png_pixel(&p, 100, h - 10),
        [0, 0, 255],
        3,
        "source capture bottom",
    );
    let p2 = srv.path("split_out.png");
    c.ok(
        "capture",
        json!({"target": "out:VIRTUAL-1", "path": s(&p2)}),
    );
    near(png_pixel(&p2, 320, 10), [255, 0, 0], 3, "output top");
    near(png_pixel(&p2, 320, 350), [0, 0, 255], 3, "output bottom");
}

/// Items 6, 11, 12: effect ids checked on create/set too; animate's `from`/`unit`
/// checked; `srcs:<connector>` on an idle output is an empty broadcast.
#[test]
fn validation_round_1() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let e = c.err(
        "create",
        json!({"kind": "effect", "props": {"effect_id": "no_such_effect_xyz"}}),
    );
    assert_eq!(e["code"], "no_such_effect", "{e}");
    let fx = c.ok(
        "create",
        json!({"kind": "effect", "props": {"effect_id": "fade"}}),
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    let e = c.err(
        "set",
        json!({"path": format!("{fx}.effect_id"), "value": "nope_xyz"}),
    );
    assert_eq!(e["code"], "no_such_effect", "{e}");
    assert!(e["hint"].as_str().unwrap().contains("effects"), "{e}");
    c.ok(
        "set",
        json!({"path": format!("{fx}.effect_id"), "value": "fade"}),
    );

    let e = c.err(
        "animate",
        json!({"path": "lay:VIRTUAL-1:main.opacity", "to": 0.5, "from": 2.0, "duration_ms": 10}),
    );
    assert_eq!(e["code"], "out_of_range", "{e}");
    let e = c.err(
        "animate",
        json!({"path": "lay:VIRTUAL-1:main.opacity", "to": 0.5, "duration_ms": 10, "unit": "gain_linear"}),
    );
    assert_eq!(e["code"], "bad_request", "{e}");

    let r = c.ok(
        "set",
        json!({"path": "srcs:VIRTUAL-1.gain.user", "value": -2}),
    );
    assert_eq!(r["targets"], json!([]));
    let e = c.err("set", json!({"path": "srcs:NOPE.gain.user", "value": -2}));
    assert_eq!(e["code"], "no_such_node", "{e}");
}

/// Item 9: `ctl` gives up after `--timeout-ms` with a timeout error (and a hint).
#[test]
fn ctl_times_out() {
    let root = new_root();
    let sock = root.join("hang.sock");
    let _l = std::os::unix::net::UnixListener::bind(&sock).unwrap(); // accepts, never answers
    let t = Instant::now();
    let out = Command::new(BIN)
        .args(["ctl", "--timeout-ms", "300", "hello"])
        .env("LIASCAPE_PLAYER_SOCKET", &sock)
        .output()
        .unwrap();
    assert!(t.elapsed() < Duration::from_secs(3), "{:?}", t.elapsed());
    assert_eq!(out.status.code(), Some(1));
    let e: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(e["code"], "timeout", "{e}");
    assert!(e["hint"].as_str().unwrap().contains("--timeout-ms"), "{e}");
    let _ = std::fs::remove_dir_all(&root);
}

/// The `frames` probe. Headless outputs compose on every tick (policy
/// `every_tick`, never idle): both outputs report paced present intervals at the 60 Hz
/// tick; `reset` clears the windows after reading.
#[test]
fn frames_probe_reports_present_intervals() {
    let Some(srv) = Serve::start_with(&["--clock", "real"]) else {
        return;
    };
    let mut c = srv.client();
    let list = c.ok("probe", json!({"name": "list"}));
    assert!(
        list["probes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["name"] == "frames"),
        "{list}"
    );
    std::thread::sleep(Duration::from_millis(700));
    let f = c.ok("probe", json!({"name": "frames", "args": {"reset": true}}));
    assert_eq!(f["policy"], "every_tick", "{f}");
    assert_eq!(f["backend"], "headless");
    let outs = f["outputs"].as_array().unwrap();
    let names: Vec<&str> = outs.iter().map(|o| o["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["VIRTUAL-1", "VIRTUAL-2"], "{f}");
    let mut before = 0;
    for o in outs {
        assert_eq!(o["refresh_mhz"], 60_000, "{o}");
        assert!(
            (o["period_ms"].as_f64().unwrap() - 16.667).abs() < 0.01,
            "{o}"
        );
        assert_eq!(o["idle"], false, "headless never idles: {o}");
        let p = &o["paced"];
        let n = p["count"].as_u64().unwrap();
        assert!(n >= 20, "≥ 20 paced intervals in 0.7 s at 60 Hz: {o}");
        let mean = p["mean_ms"].as_f64().unwrap();
        assert!(
            (12.0..=22.0).contains(&mean),
            "mean {mean} ms at a 60 Hz tick: {o}"
        );
        for k in ["p50_ms", "p95_ms", "max_ms"] {
            assert!(p[k].as_f64().unwrap() > 0.0, "{k}: {o}");
        }
        assert!(o["totals"]["presents"].as_u64().unwrap() > n);
        before = before.max(n);
    }
    let f2 = c.ok("probe", json!({"name": "frames"}));
    for o in f2["outputs"].as_array().unwrap() {
        let n = o["paced"]["count"].as_u64().unwrap();
        assert!(
            n < before,
            "reset cleared the window ({n} vs {before}): {o}"
        );
    }
}

/// Mixed content under the content redraw policy.
/// Headless composes every tick by default, so this forces the Wayland policy with
/// `--redraw-policy content` (no frame callbacks: an output that wants a frame presents on
/// the next loop pass). A 30 fps video on VIRTUAL-1 presents at its frame rate while a
/// static colour on VIRTUAL-2 stays idle — 0 presents — also while an opacity animation
/// runs on VIRTUAL-1's layer only (an animation counts for the outputs showing its node).
#[test]
fn mixed_content_static_output_stays_idle() {
    let Some(srv) = Serve::start_with(&["--clock", "real", "--redraw-policy", "content"]) else {
        return;
    };
    let mut c = srv.client();
    let clip = ensure_clip("frame_index_120", ClipSpec::FrameIndex { frames: 120 });
    let v = create_src(&mut c, json!({"path": s(&clip), "loop": true}));
    let blue = color(&mut c, [0, 0, 255]);
    c.ok(
        "set",
        json!({"path": "lay:VIRTUAL-1:main.content", "value": v}),
    );
    c.ok(
        "set",
        json!({"path": "lay:VIRTUAL-2:main.content", "value": blue}),
    );
    let t = Instant::now();
    while get(&mut c, &format!("{v}.ready"))["result"]["value"] != json!(true) {
        assert!(t.elapsed() < Duration::from_secs(5), "video never ready");
        std::thread::sleep(Duration::from_millis(20));
    }
    std::thread::sleep(Duration::from_millis(400));
    let presents = |f: &Value, o: &str| {
        f["outputs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["name"] == o)
            .unwrap_or_else(|| panic!("no {o}: {f}"))["totals"]["presents"]
            .as_u64()
            .unwrap()
    };
    let window = |c: &mut Client| {
        let f0 = c.ok("probe", json!({"name": "frames"}));
        std::thread::sleep(Duration::from_millis(1000));
        let f1 = c.ok("probe", json!({"name": "frames"}));
        assert_eq!(f1["policy"], "content", "{f1}");
        let d = |o: &str| presents(&f1, o) - presents(&f0, o);
        (d("VIRTUAL-1"), d("VIRTUAL-2"), f1)
    };
    let (video, still, f) = window(&mut c);
    println!("content policy, 1 s: video output {video} presents, colour output {still}");
    assert!(
        (20..=45).contains(&video),
        "a 30 fps clip presents ≈ 30/s, got {video}: {f}"
    );
    assert_eq!(still, 0, "the static colour output stays idle: {f}");
    let v2 = f["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == "VIRTUAL-2")
        .unwrap();
    assert_eq!(v2["idle"], true, "{v2}");

    c.ok(
        "animate",
        json!({"path": "lay:VIRTUAL-1:main.opacity", "from": 1.0, "to": 0.5, "duration_ms": 4000}),
    );
    std::thread::sleep(Duration::from_millis(200));
    let (anim, still, f) = window(&mut c);
    println!("opacity animation on VIRTUAL-1, 1 s: {anim} presents there, {still} on VIRTUAL-2");
    assert!(
        anim >= 50,
        "an animating output presents every pass (≥ the 60 Hz tick): {anim}: {f}"
    );
    assert_eq!(
        still, 0,
        "VIRTUAL-1's animation doesn't wake VIRTUAL-2: {f}"
    );
}

/// `serve` without `--headless` is the Wayland backend. `--outputs` is
/// headless-only (exit 2), and an unreachable compositor is "not available yet" (exit
/// [`EXIT_NO_COMPOSITOR`], not 1 — 1 is reserved for "never worth retrying",
/// e.g. already running) with a hint, socket + lock removed — never a hang or a panic.
/// `--no-supervise`: this checks the bare child's own behavior; the supervisor's retry
/// of this same exit code has its own test, `tests/supervise.rs::
/// gives_up_without_compositor_after_backoff`. (The real compositor is only touched by
/// `tests/onmachine/outputs.sh`.)
#[test]
fn wayland_serve_args_and_missing_compositor() {
    let root = new_root();
    let run = |args: &[&str]| {
        let mut c = Command::new(BIN);
        die_with_parent(&mut c);
        common::private_shader_cache(&mut c, &root);
        c.args(args)
            .env("XDG_RUNTIME_DIR", root.join("run"))
            .env("XDG_STATE_HOME", root.join("state"))
            .env("XDG_CONFIG_HOME", root.join("config"))
            .env("WAYLAND_DISPLAY", root.join("no-such-wayland-0"))
            .env_remove("WAYLAND_SOCKET")
            .stdin(Stdio::null())
            .output()
            .expect("run liascape-player")
    };
    let out = run(&["serve", "--outputs", "640x360@60"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{err}");
    assert!(
        err.contains("--outputs only applies with --headless"),
        "{err}"
    );

    let t = Instant::now();
    let out = run(&["serve", "--no-supervise", "--ao", "null"]);
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(EXIT_NO_COMPOSITOR), "{err}");
    assert!(
        err.contains("can't connect to the Wayland display"),
        "{err}"
    );
    assert!(
        err.contains("--headless"),
        "the hint names the alternative: {err}"
    );
    assert!(t.elapsed() < Duration::from_secs(10), "no hang");
    let sock = root.join("run/liascape/liascape-player.sock");
    assert!(!sock.exists(), "socket left behind");
    assert!(!sock.with_extension("lock").exists(), "lock left behind");
}

// ---------------------------------------------------------------- audio bus

/// The bus fallback (spec §5.3): when the bus can't be set up — here PipeWire is
/// unreachable (an empty `PIPEWIRE_RUNTIME_DIR` and a socket name that doesn't exist) —
/// `serve` still runs, logs `audio.bus.down {reason}`, the `bus` probe says `down` with a
/// reason and `connecting: true`, sources open on the default device (mpv `audio-device`
/// `auto`, `audio-delay` only its start bias), and the meter reports itself unavailable instead of
/// passing silently. The first failure isn't final:
/// the bus keeps retrying with the I7 backoff (`audio.bus.reconnecting` /
/// `.reconnect_failed`) — `bus_comes_up_when_pipewire_starts_after_the_player` shows it come
/// up. Default AO (`pipewire`, not `null`): that's what would route through the bus.
/// The source is an image (no audio track), so the run stays silent (as every test run should).
#[test]
fn bus_down_falls_back_to_default_device() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    let root = new_root();
    let no_pw = root.join("no-pipewire");
    std::fs::create_dir_all(&no_pw).unwrap();
    let srv = Serve::spawn_env(
        root,
        &["--ao", "pipewire"],
        &[
            ("PIPEWIRE_RUNTIME_DIR", no_pw.as_path()),
            (
                "PIPEWIRE_REMOTE",
                Path::new("liascape-player-test-no-such-socket"),
            ),
        ],
        Some(serial),
    );
    let mut c = srv.client();

    let down = c.ok("logs", json!({"kind_prefix": "audio.bus."}));
    let evs = down["events"].as_array().unwrap();
    let ev = evs
        .iter()
        .find(|e| e["kind"] == "audio.bus.down")
        .unwrap_or_else(|| panic!("no audio.bus.down logged: {down}"));
    let reason = ev["reason"].as_str().expect("audio.bus.down {reason}");
    assert!(reason.contains("PipeWire"), "reason: {reason}");
    assert!(
        !evs.iter().any(|e| e["kind"] == "audio.bus.up"),
        "bus up although PipeWire is unreachable: {down}"
    );

    let bus = c.ok("probe", json!({"name": "bus"}));
    assert_eq!(bus["state"], "down", "{bus}");
    assert!(
        bus["reason"].as_str().is_some_and(|r| r.contains("PipeWire")),
        "{bus}"
    );
    assert_eq!(bus["connecting"], json!(true), "{bus}");
    assert_eq!(bus["meter"]["available"], json!(false), "{bus}");

    let e = c.err(
        "probe",
        json!({"name": "meter.window", "args": {"last_ms": 1000}}),
    );
    assert_eq!(e["code"], "unsupported", "{e}");
    assert!(
        e["message"].as_str().unwrap().contains("unavailable"),
        "{e}"
    );
    assert!(e["hint"].as_str().unwrap().contains("bus"), "{e}");

    let img = ensure_clip("bus_fallback_image", ClipSpec::Image { rgb: [10, 200, 30] });
    let id = c.ok(
        "create",
        json!({"kind": "source", "props": {"path": s(&img)}}),
    )["id"]
        .as_str()
        .unwrap()
        .to_string();
    show_all(&mut c, &id);
    c.step(16);
    let probe = c.ok("probe", json!({"name": "sources"}));
    let src = &probe["sources"][0];
    assert_eq!(src["id"], json!(id), "{probe}");
    assert_eq!(src["mpv_audio_device"], "auto", "{probe}");
    // mpv keeps `audio-delay` as a C float.
    let bias = f64::from(liascape_player::sources::mpv::AUDIO_DELAY_BIAS as f32);
    assert_eq!(src["mpv_audio_delay"], json!(bias), "{probe}");

    // Not final: it retries (first after 0.5 s), still down, still on the default device.
    let evs = wait_for(Duration::from_secs(5), "a reconnect attempt", || {
        let evs = c.ok("logs", json!({"kind_prefix": "audio.bus."}))["events"]
            .as_array()
            .unwrap()
            .clone();
        evs.iter()
            .any(|e| e["kind"] == "audio.bus.reconnect_failed")
            .then_some(evs)
    });
    assert!(
        evs.iter().any(|e| e["kind"] == "audio.bus.reconnecting"),
        "{evs:?}"
    );
    assert!(!evs.iter().any(|e| e["kind"] == "audio.bus.up"), "{evs:?}");
    let bus = c.ok("probe", json!({"name": "bus"}));
    assert_eq!(bus["state"], "down", "{bus}");
    assert_eq!(bus["connecting"], json!(true), "{bus}");
}

/// `--ao null` (every other test): nothing would play through PipeWire, so no bus is
/// created at all (nothing appears in the owner's session) — `bus` says why.
#[test]
fn ao_null_runs_without_bus() {
    let Some(srv) = Serve::start() else {
        return;
    };
    let mut c = srv.client();
    let bus = c.ok("probe", json!({"name": "bus"}));
    assert_eq!(bus["state"], "down", "{bus}");
    assert!(
        bus["reason"].as_str().unwrap_or("").contains("--ao null"),
        "{bus}"
    );
    let logs = c.ok("logs", json!({"kind_prefix": "audio.bus.down"}));
    assert_eq!(logs["events"].as_array().unwrap().len(), 1, "{logs}");
}

// ---------------------------------------------------------------- The fast
// (>= 1 kHz) gain-only timer, independent of the output refresh.

/// `gain_fast_timer_dense_pushes_at_60hz`'s floor: 5× the 2–3 evaluations a 30 ms ramp
/// gets from a 60 Hz main timer alone.
const MIN_FAST_PUSHES: u64 = 15;

/// A 30 ms anti-click gain ramp must land as a genuinely dense push sequence, not
/// the 1-2 `Animator::tick` evaluations a 60 Hz main tick alone would give it (measured:
/// held steps then an abrupt final jump). `--clock real`, the
/// default headless outputs (`640x360@60,320x180@60`) — 60 Hz, the case
/// that needs the fast timer most. A colour source needs no mpv/audio device at all, so this is a pure,
/// fast check of the push *mechanism* (graph.set + forward), independent
/// of real audio hardware (the on-machine `dropout.sh` covers the real-audio case).
#[test]
fn gain_fast_timer_dense_pushes_at_60hz() {
    let Some(srv) = Serve::start_with(&["--clock", "real"]) else {
        return;
    };
    let mut c = srv.client();
    let id = color(&mut c, [255, 0, 0]);

    // Idle before any gain animation exists: never armed.
    let idle = c.ok("probe", json!({"name": "loop"}));
    assert_eq!(idle["gain_timer_armed"], json!(false), "{idle}");

    c.ok(
        "animate",
        json!({"path": format!("{id}.gain.anticlick"), "from": 0.0, "to": 1.0,
               "duration_ms": 30, "unit": "gain_linear"}),
    );

    // Give the ramp (30 ms) + a generous margin time to fully run and self-disarm.
    std::thread::sleep(Duration::from_millis(150));

    let lp = c.ok("probe", json!({"name": "loop"}));
    let pushes = lp["gain_pushes"].as_u64().expect("gain_pushes");
    println!("R90: {pushes} gain pushes over a 30 ms ramp at 60 Hz output: {lp}");
    // Unloaded: 29–30 (one per ms). The bound is what proves the fast timer runs — the main timer alone
    // gives a 30 ms ramp at most 2–3 evaluations at 60 Hz — while tolerating the single
    // loop thread being busy for a few ms at a time on a loaded machine (a late fire
    // pushes the value for *now*, it just skips the missed ms): measured once in seven
    // full `tests/api.rs` runs with the owner's desktop busy, < 25.
    assert!(
        pushes >= MIN_FAST_PUSHES,
        "expected >= {MIN_FAST_PUSHES} distinct pushes, got {pushes}: {lp}"
    );
    assert!(
        lp["gain_ticks"].as_u64().unwrap() >= pushes,
        "fast-tick count must be >= pushes: {lp}"
    );

    let recent = lp["recent_gain_pushes"]
        .as_array()
        .expect("recent_gain_pushes");
    let dbs: Vec<f64> = recent.iter().map(|p| p[1].as_f64().unwrap()).collect();
    let distinct: std::collections::BTreeSet<i64> =
        dbs.iter().map(|db| (db * 1e6) as i64).collect();
    assert!(
        distinct.len() >= MIN_FAST_PUSHES as usize,
        "expected >= {MIN_FAST_PUSHES} distinct values, got {}: {dbs:?}",
        distinct.len()
    );
    // The count above can't tell 500 Hz from 1 kHz — the median
    // interval between consecutive pushes can: ≤ 1.5 ms (1 kHz; a 500 Hz timer is 2 ms).
    let ts: Vec<f64> = recent.iter().map(|p| p[0].as_f64().unwrap()).collect();
    let mut gaps: Vec<f64> = ts.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let median = gaps[gaps.len() / 2];
    println!(
        "R90: median inter-push interval {median:.3} ms over {} gaps",
        gaps.len()
    );
    assert!(
        median <= 1.5,
        "median inter-push interval {median:.3} ms > 1.5 ms (not a 1 kHz timer): {ts:?}"
    );
    // A linear-amplitude ramp to 0 dB (unity) is monotonically increasing in dB too.
    for w in dbs.windows(2) {
        assert!(w[1] >= w[0] - 1e-9, "not monotonic: {dbs:?}");
    }
    assert!(
        (*dbs.last().unwrap() - 0.0).abs() < 1e-6,
        "must settle at 0 dB: {dbs:?}"
    );

    // Self-disarm: nothing left to drive.
    assert_eq!(
        lp["gain_timer_armed"],
        json!(false),
        "must disarm once the ramp finished: {lp}"
    );
    assert_eq!(
        get(&mut c, &format!("{id}.gain.anticlick"))["result"]["value"],
        json!(0.0)
    );
}

/// While `player.paused`, the fast gain timer must make no progress at all on an
/// in-flight ramp — `Runtime::now` is frozen (invariant #7), so re-evaluating with
/// an unchanged `now` must push nothing new. Resuming must let it continue and finish.
#[test]
fn gain_fast_timer_paused_makes_no_progress() {
    let Some(srv) = Serve::start_with(&["--clock", "real"]) else {
        return;
    };
    let mut c = srv.client();
    let id = color(&mut c, [0, 255, 0]);

    c.ok(
        "animate",
        json!({"path": format!("{id}.gain.anticlick"), "from": 0.0, "to": 1.0,
               "duration_ms": 300, "unit": "gain_linear"}),
    );
    // Let it get genuinely under way before pausing.
    std::thread::sleep(Duration::from_millis(60));
    c.ok("set", json!({"path": "player.paused", "value": true}));
    // Settle past the pause edge itself (the fast timer may legitimately fire once
    // more, still unpaused, if it was already queued in the same dispatch batch as the
    // `set` — the same race `drive_pause_gates_pre_sync`'s own doc describes for the pause
    // gate) before taking the "now it's frozen" baseline below.
    std::thread::sleep(Duration::from_millis(30));

    let before = c.ok("probe", json!({"name": "loop"}));
    let pushes_baseline = before["gain_pushes"].as_u64().unwrap();
    let value_baseline = get(&mut c, &format!("{id}.gain.anticlick"))["result"]["value"]
        .as_f64()
        .unwrap();
    // A gain animation frozen by the player pause isn't moving — the
    // 1 kHz timer disarms for the pause instead of firing 1000×/s for nothing.
    assert!(
        before["gain_timer_armed"] == json!(false),
        "paused mid-ramp: the fast timer must be disarmed: {before}"
    );

    // Sample repeatedly across a 160 ms window: every sample must match the settled
    // baseline exactly (frozen `now()` is bit-for-bit deterministic) — not just the
    // first and last point, which would miss a slow trickle a single before/after pair
    // could average away.
    for _ in 0..8 {
        std::thread::sleep(Duration::from_millis(20));
        let v = get(&mut c, &format!("{id}.gain.anticlick"))["result"]["value"]
            .as_f64()
            .unwrap();
        let p = c.ok("probe", json!({"name": "loop"}))["gain_pushes"]
            .as_u64()
            .unwrap();
        assert_eq!(p, pushes_baseline, "no new pushes while paused");
        let armed = c.ok("probe", json!({"name": "loop"}))["gain_timer_armed"].clone();
        assert_eq!(armed, json!(false), "still disarmed while paused");
        assert!(
            (v - value_baseline).abs() < 1e-9,
            "gain.anticlick must not move while paused: {value_baseline} vs {v}"
        );
    }

    c.ok("set", json!({"path": "player.paused", "value": false}));
    let t = Instant::now();
    loop {
        let v = get(&mut c, &format!("{id}.gain.anticlick"))["result"]["value"]
            .as_f64()
            .unwrap();
        if (v - 0.0).abs() < 1e-6 {
            break;
        }
        assert!(
            t.elapsed() < Duration::from_secs(2),
            "ramp never finished resuming"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(20));
    let done = c.ok("probe", json!({"name": "loop"}));
    assert!(
        done["gain_pushes"].as_u64().unwrap() > pushes_baseline,
        "resume must push new values: {done}"
    );
    assert_eq!(
        done["gain_timer_armed"],
        json!(false),
        "disarmed once finished: {done}"
    );
}

/// UI × player-state matrix: a user setting ramped while the player is paused lands —
/// the backend mutes with `animate srcs:*.gain.mute` over 30 ms, and on the pause-excised
/// clock that ramp stood still until the resume (a keybind mute while paused reached no
/// source; at the resume it raced the pause gate's ramp-in). Setting slots (user/override/
/// normalize/mute/automute) ramp on the unpaused clock; the recipe's own slots stay frozen.
#[test]
fn setting_gain_ramp_lands_while_paused() {
    let Some(srv) = Serve::start_with(&["--clock", "real"]) else {
        return;
    };
    let mut c = srv.client();
    let id = color(&mut c, [0, 255, 0]);
    c.ok("set", json!({"path": "player.paused", "value": true}));
    std::thread::sleep(Duration::from_millis(30));
    c.ok(
        "animate",
        json!({"path": format!("{id}.gain.mute"), "to": -96.0, "duration_ms": 30}),
    );
    c.ok(
        "animate",
        json!({"path": format!("{id}.gain.user"), "to": -6.0, "duration_ms": 30}),
    );
    c.ok(
        "animate",
        json!({"path": format!("{id}.gain.anticlick"), "to": -40.0, "duration_ms": 30}),
    );
    let read = |c: &mut Client, slot: &str| {
        get(c, &format!("{id}.gain.{slot}"))["result"]["value"]
            .as_f64()
            .unwrap()
    };
    wait_for(
        Duration::from_secs(1),
        "gain.mute/user to land while paused",
        || {
            ((read(&mut c, "mute") + 96.0).abs() < 1e-6
                && (read(&mut c, "user") + 6.0).abs() < 1e-6)
                .then_some(())
        },
    );
    // the recipe's slot keeps the player clock: still where it was while paused
    std::thread::sleep(Duration::from_millis(60));
    assert!(
        read(&mut c, "anticlick").abs() < 1e-6,
        "anticlick moved while paused"
    );
    c.ok("set", json!({"path": "player.paused", "value": false}));
    wait_for(Duration::from_secs(1), "anticlick after the resume", || {
        ((read(&mut c, "anticlick") + 40.0).abs() < 1e-6).then_some(())
    });
    std::thread::sleep(Duration::from_millis(20));
    let done = c.ok("probe", json!({"name": "loop"}));
    assert_eq!(
        done["gain_timer_armed"],
        json!(false),
        "disarmed once finished: {done}"
    );
}

// ---------------------------------------------------------------- real-clock long runs, pause while switching, onsets, opens

/// Poll `f` every 5 ms until it returns `Some`, failing after `limit`.
fn wait_for<T>(limit: Duration, what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let t = Instant::now();
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(
            t.elapsed() < limit,
            "timed out after {limit:?} waiting for {what}"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn f64_of(c: &mut Client, path: &str) -> Option<f64> {
    get(c, path)["result"]["value"].as_f64()
}

/// A real-clock server (`extra` appended, e.g. `--log-level debug`).
fn real_serve(extra: &[&str]) -> Option<Serve> {
    let mut srv = Serve::start()?;
    let serial = srv._serial.take();
    drop(srv);
    let mut args = vec!["--clock", "real"];
    args.extend_from_slice(extra);
    Some(Serve::spawn_in(new_root(), &args, serial))
}

/// Wait until `id` has played past `t` seconds.
fn wait_playing(c: &mut Client, id: &str, t: f64) {
    wait_for(Duration::from_secs(5), "playback", || {
        (f64_of(c, &format!("{id}.time_pos")).unwrap_or(0.0) >= t).then_some(())
    });
}

fn mpv_pause_of(c: &mut Client, id: &str) -> Option<String> {
    let p = c.ok("probe", json!({"name": "sources"}));
    p["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == json!(id))
        .and_then(|s| s["mpv_pause"].as_str().map(str::to_string))
}

/// 200 create → transition → destroy cycles; every per-source
/// collection the `loop` probe's `bounds` reports stays bounded — `GainHistory` (tracks
/// and samples) by its caps, everything else back to a handful.
#[test]
fn c1_long_run_switches_stay_bounded() {
    let Some(srv) = real_serve(&[]) else { return };
    let mut c = srv.client();
    let first = color(&mut c, [10, 10, 10]);
    show_all(&mut c, &first);
    for i in 0..200u32 {
        let rgb = [(i % 250) as u8, 0, 255 - (i % 250) as u8];
        let corr = c.ok(
            "transition",
            json!({"outputs": "out:*", "to": {"kind": "color", "color": rgb},
                   "effect_id": null}),
        )["corr"]
            .as_str()
            .unwrap()
            .to_string();
        wait_for(Duration::from_secs(5), "transition done", || {
            let st = c.ok("state", json!({}));
            let live = st["transitions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["corr"] == json!(corr));
            (!live).then_some(())
        });
        if i % 10 == 9 {
            // and an explicit destroy of something created and never shown
            let x = color(&mut c, [1, 2, 3]);
            c.ok("destroy", json!({ "id": x }));
        }
    }
    std::thread::sleep(Duration::from_millis(200));
    let b = c.ok("probe", json!({"name": "loop"}))["bounds"].clone();
    println!("C1 bounds after 200 switches: {b}");
    let n = |k: &str| b[k].as_u64().unwrap_or_else(|| panic!("bounds.{k}: {b}"));
    // GainHistory: dead tracks linger (post-roll analysis) but never past the caps.
    assert!(n("gain_history_tracks") <= 64, "{b}");
    assert!(n("gain_history_samples") <= 131_072, "{b}");
    // The graph holds 2 outputs + 2 layers + the player + the one current source.
    assert!(n("graph_nodes") <= 8, "{b}");
    for k in [
        "anim_entries",
        "teardown_anim_entries",
        "pending_destroy",
        "onsets",
        "fade_in",
        "pause_gates",
        "transitions",
        "graves",
        "ended",
        "restore_onsets",
        "dying",
        "open_queued",
        "vram_held",
        "vram_stopped",
        "vram_shares",
        "vram_engaged_scenes",
        "vram_over_since",
    ] {
        assert!(n(k) <= 4, "bounds.{k} grew: {b}");
    }
    assert!(n("hosted") <= 2, "{b}");
    assert!(n("last_event") <= 4, "{b}");
    assert!(n("dropout_windows") <= 64, "{b}");
}

/// `stop` ends the session's pause — pause → stop → a new switch plays
/// and is audible, and the stop's teardown finishes while paused.
#[test]
fn i1_pause_stop_then_switch_plays() {
    let Some(srv) = real_serve(&[]) else { return };
    let mut c = srv.client();
    let a = create_src(
        &mut c,
        json!({"path": s(&ensure_clip("tr_red_10s", RED_10S)), "loop": true}),
    );
    show_all(&mut c, &a);
    wait_playing(&mut c, &a, 0.3);
    c.ok("set", json!({"path": "player.paused", "value": true}));
    wait_for(Duration::from_secs(2), "A paused", || {
        (mpv_pause_of(&mut c, &a).as_deref() == Some("yes")).then_some(())
    });
    c.ok("stop", json!({}));
    assert_eq!(
        get(&mut c, "player.paused")["result"]["value"],
        json!(false),
        "stop clears player.paused"
    );
    // The teardown completed although the player had been paused.
    wait_for(Duration::from_secs(2), "A torn down", || {
        let p = c.ok("probe", json!({"name": "sources"}));
        p["sources"].as_array().unwrap().is_empty().then_some(())
    });
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"path": s(&ensure_clip("tr_blue_10s", BLUE_10S)),
               "loop": true}, "effect_id": "fade", "duration_ms": 200}),
    );
    let b = r["to"].as_str().unwrap().to_string();
    wait_playing(&mut c, &b, 0.5);
    wait_for(Duration::from_secs(2), "B audible", || {
        let st = c.ok("state", json!({}));
        (st["graph"][&b]["gain_effective_db"] == json!(0.0)).then_some(())
    });
    assert_eq!(mpv_pause_of(&mut c, &b).as_deref(), Some("no"));
    assert_eq!(content(&mut c, "VIRTUAL-1"), b);
}

/// I2 (a): a source waiting on a pending `align: end` switch (the advance-on-end mode)
/// is playing and audible — a pause ramps it out (gain.pause mid-ramp while mpv still
/// plays) and a resume ramps it back in, never an unramped cut or onset. The pending
/// switch stays pending throughout.
#[test]
fn i2_pause_while_align_end_pending_is_ramped_both_ways() {
    let Some(srv) = real_serve(&[]) else { return };
    let mut c = srv.client();
    let a = create_src(
        &mut c,
        json!({"path": s(&ensure_clip("tr_red_10s", RED_10S)), "loop": true}),
    );
    show_all(&mut c, &a);
    wait_playing(&mut c, &a, 0.3);
    let corr = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"path": s(&ensure_clip("tr_blue_10s", BLUE_10S))},
               "effect_id": "fade", "duration_ms": 500, "align": "end"}),
    )["corr"]
        .as_str()
        .unwrap()
        .to_string();
    wait_for(Duration::from_secs(5), "waiting_start", || {
        let st = c.ok("state", json!({}));
        (st["transitions"][0]["phase"] == json!("waiting_start")).then_some(())
    });
    c.ok("set", json!({"path": "player.paused", "value": true}));
    let mut mid_down = false;
    wait_for(Duration::from_secs(2), "A paused", || {
        let g = f64_of(&mut c, &format!("{a}.gain.pause")).unwrap_or(0.0);
        let paused = mpv_pause_of(&mut c, &a).as_deref() == Some("yes");
        if !paused && g < -0.5 && g > -95.0 {
            mid_down = true;
        }
        if paused {
            assert!(g <= -95.9, "paused before the ramp reached silence: {g}");
        }
        paused.then_some(())
    });
    assert!(mid_down, "A paused without a ramp (an unramped cut)");
    c.ok("set", json!({"path": "player.paused", "value": false}));
    let mut mid_up = false;
    wait_for(Duration::from_secs(2), "A back", || {
        let g = f64_of(&mut c, &format!("{a}.gain.pause")).unwrap_or(-96.0);
        if g > -95.0 && g < -0.5 {
            mid_up = true;
        }
        (g.abs() < 1e-6).then_some(())
    });
    assert!(mid_up, "A resumed without a ramp (an unramped onset)");
    let st = c.ok("state", json!({}));
    assert_eq!(st["transitions"][0]["corr"], json!(corr));
    assert_eq!(
        st["transitions"][0]["phase"],
        json!("waiting_start"),
        "{st}"
    );
    assert_eq!(st["graph"][&a]["gain_effective_db"], json!(0.0), "{st}");
}

/// `StayPausedWhenSwitching` (the backend's "stay paused" on a user switch): a cut requested while
/// the player is paused swaps at once and B shows its first frame, still paused. A's 30 ms
/// anti-click ramp ran on the frozen clock, so the swap — and the picture — waited for the
/// resume; an A the pause gate already holds silent needs no ramp. Then a second cut while
/// still paused (A = the first cut's B), and a cut that interrupts a paused fade.
#[test]
fn cut_while_paused_swaps_at_once() {
    let Some(srv) = real_serve(&[]) else { return };
    let mut c = srv.client();
    let red = s(&ensure_clip("tr_red_10s", RED_10S)).to_string();
    let blue = s(&ensure_clip("tr_blue_10s", BLUE_10S)).to_string();
    let a = create_src(&mut c, json!({"path": red, "loop": true}));
    show_all(&mut c, &a);
    wait_playing(&mut c, &a, 0.3);
    c.ok("set", json!({"path": "player.paused", "value": true}));
    wait_for(Duration::from_secs(2), "A gated and paused", || {
        (mpv_pause_of(&mut c, &a).as_deref() == Some("yes")).then_some(())
    });
    let mut prev = a.clone();
    for (path, effect) in [(&blue, Value::Null), (&red, Value::Null)] {
        let r = c.ok(
            "transition",
            json!({"outputs": "out:*", "to": {"path": path, "loop": true}, "effect_id": effect}),
        );
        let b = r["to"].as_str().unwrap().to_string();
        wait_for(
            Duration::from_secs(2),
            "the cut to swap while paused",
            || {
                let st = c.ok("state", json!({}));
                let shows = ["lay:VIRTUAL-1:main", "lay:VIRTUAL-2:main"]
                    .iter()
                    .all(|l| st["graph"][l]["content"] == json!(b));
                (shows && st["graph"][&prev].is_null()).then_some(())
            },
        );
        assert_eq!(get(&mut c, "player.paused")["result"]["value"], json!(true));
        assert_eq!(
            mpv_pause_of(&mut c, &b).as_deref(),
            Some("yes"),
            "B plays while paused"
        );
        prev = b;
    }
    // a paused fade, then a cut: the fade commits, the cut swaps, nothing waits for the resume
    c.ok("set", json!({"path": "player.paused", "value": false}));
    wait_playing(&mut c, &prev, 0.3);
    c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"path": blue, "loop": true}, "effect_id": "fade", "duration_ms": 3000}),
    );
    wait_for(Duration::from_secs(5), "the fade running", || {
        let st = c.ok("state", json!({}));
        (st["transitions"][0]["phase"] == json!("running")).then_some(())
    });
    c.ok("set", json!({"path": "player.paused", "value": true}));
    std::thread::sleep(Duration::from_millis(150));
    let b = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"path": red, "loop": true}, "effect_id": null}),
    )["to"]
        .as_str()
        .unwrap()
        .to_string();
    wait_for(
        Duration::from_secs(2),
        "the cut over a paused fade to swap",
        || {
            let st = c.ok("state", json!({}));
            let shows = ["lay:VIRTUAL-1:main", "lay:VIRTUAL-2:main"]
                .iter()
                .all(|l| st["graph"][l]["content"] == json!(b));
            let effects = st["graph"]
                .as_object()
                .unwrap()
                .values()
                .any(|n| n["kind"] == json!("effect"));
            (shows && !effects).then_some(())
        },
    );
    // and it all plays again on the resume
    c.ok("set", json!({"path": "player.paused", "value": false}));
    wait_for(Duration::from_secs(3), "B audible after the resume", || {
        let st = c.ok("state", json!({}));
        (st["graph"][&b]["gain_effective_db"] == json!(0.0)).then_some(())
    });
}

/// One item of [`paused_switch_plays_its_effect_on_still_frames`]: a video clip or a
/// synthetic solid-colour scene, and the colour it shows.
fn still_item(scene: bool, rgb: [u8; 3]) -> Value {
    if scene {
        let spec = SyntheticSpec {
            pattern: Pattern::Solid,
            rgb,
            ..SyntheticSpec::default()
        };
        let dir = common::synthetic_scene(&format!("api-still-{}-{}-{}", rgb[0], rgb[1], rgb[2]), &spec);
        json!({"kind": "scene", "path": s(&dir)})
    } else {
        let spec = ClipSpec::Solid {
            rgb,
            secs: 10.0,
            tone_hz: 440.0,
            tone_dbfs: -20.0,
        };
        let clip = ensure_clip(&format!("still_{}_{}_{}", rgb[0], rgb[1], rgb[2]), spec);
        json!({"path": s(&clip), "loop": true})
    }
}

/// `StayPausedWhenSwitching` (the backend leaves a user pause on for a next/prev/random): a
/// switch requested while the user paused plays its effect exactly like an unpaused one — same
/// effect, method and duration — on still frames: the effect's progress runs through to the
/// handoff and `done`, the output shows a blend mid-way, A never moves off the frame it paused on,
/// B never moves off its first frame, the player stays paused and B is left shown, paused, on that
/// frame. A resume plays B on from there. V→V, V→S, S→S, S→V × full-live / reveal / frozen.
#[test]
fn paused_switch_plays_its_effect_on_still_frames() {
    let Some(srv) = scene_serve(&[]) else { return };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["transition."]}));
    // consecutive items differ in colour; kinds give V→V, V→S, S→S, S→V per method
    let palette: [(bool, [u8; 3]); 4] = [
        (false, [0, 0, 255]),
        (true, [0, 255, 0]),
        (true, [255, 0, 255]),
        (false, [255, 0, 0]),
    ];
    let first = still_item(false, [255, 0, 0]);
    let mut a = create_src(&mut c, first);
    let mut a_rgb = [255u8, 0, 0];
    let mut a_scene = false;
    show_all(&mut c, &a);
    for _ in 0..20 {
        c.step(16);
    }
    let cap = srv.path("still-mid.png");
    for method in ["full-live", "reveal", "frozen"] {
        for (b_scene, b_rgb) in palette {
            let combo = format!(
                "{} → {} {method}",
                if a_scene { "S" } else { "V" },
                if b_scene { "S" } else { "V" }
            );
            assert!(time_pos(&mut c, &a) > 0.1, "{combo}: A plays before the pause");
            c.ok("set", json!({"path": "player.paused", "value": true}));
            for _ in 0..3 {
                c.step(16);
            }
            let a_tp = time_pos(&mut c, &a);
            let to = still_item(b_scene, b_rgb);
            let r = c.ok(
                "transition",
                json!({"outputs": "out:*", "to": to, "effect_id": "fade",
                       "duration_ms": 400, "method": method}),
            );
            let corr = r["corr"].as_str().unwrap().to_string();
            let b = r["to"].as_str().unwrap().to_string();
            let mut progress: Vec<f64> = Vec::new();
            let mut b_tp: Option<f64> = None;
            let mut mid: Option<[u8; 4]> = None;
            let mut seen = Vec::new();
            for i in 0.. {
                assert!(i < 400, "{combo}: no transition.done within 400 steps while paused; progress {progress:?}, saw {seen:?}");
                c.step(16);
                seen.extend(c.drain_events());
                if seen.iter().any(|e| e["event"] == "transition.done" && e["corr"] == corr) {
                    break;
                }
                assert!(bool_of(&mut c, "player.paused"), "{combo}: the pause stays");
                if exists(&mut c, &a) {
                    assert_eq!(time_pos(&mut c, &a), a_tp, "{combo}: A moved off its paused frame");
                }
                if bool_of(&mut c, &format!("{b}.ready")) {
                    let t = time_pos(&mut c, &b);
                    let t0 = *b_tp.get_or_insert(t);
                    assert_eq!(t, t0, "{combo}: B moved off its first frame");
                }
                let shown = content(&mut c, "VIRTUAL-1");
                if shown != a && shown != b {
                    if let Some(p) = f64_of(&mut c, &format!("{shown}.progress")) {
                        progress.push(p);
                        if mid.is_none() && (0.35..=0.65).contains(&p) {
                            c.ok("capture", json!({"target": "out:VIRTUAL-1", "path": s(&cap)}));
                            mid = Some(png_pixel(&cap, 320, 180));
                        }
                    }
                }
            }
            assert!(
                seen.iter().any(|e| e["event"] == "transition.handoff" && e["corr"] == corr),
                "{combo}: no handoff: {seen:?}"
            );
            let sched = seen
                .iter()
                .find(|e| e["event"] == "transition.scheduled" && e["corr"] == corr)
                .unwrap();
            assert_eq!(sched["still"], json!(true), "{combo}: {sched}");
            assert!(
                progress.iter().any(|p| *p > 0.1 && *p < 0.9),
                "{combo}: the effect never ran mid-way: {progress:?}"
            );
            assert!(
                progress.windows(2).all(|w| w[1] >= w[0]),
                "{combo}: progress went back: {progress:?}"
            );
            let px = mid.unwrap_or_else(|| panic!("{combo}: never captured mid-effect: {progress:?}"));
            let off = |rgb: [u8; 3]| (0..3).map(|k| px[k].abs_diff(rgb[k])).max().unwrap();
            assert!(
                off(a_rgb) > 40 && off(b_rgb) > 40,
                "{combo}: mid-effect pixel {px:?} is not a blend of {a_rgb:?} and {b_rgb:?}"
            );
            // after: B shown, paused on its first frame
            for _ in 0..3 {
                c.step(16);
            }
            for o in ["VIRTUAL-1", "VIRTUAL-2"] {
                assert_eq!(content(&mut c, o), b, "{combo}: {o} shows B");
            }
            let b_first = b_tp.unwrap_or_else(|| panic!("{combo}: B never ready"));
            assert_eq!(time_pos(&mut c, &b), b_first, "{combo}: B left its first frame");
            assert!(b_first < 0.05, "{combo}: B's first frame is at {b_first}");
            let p = c.ok("probe", json!({"name": "sources"}));
            assert_eq!(probe_source(&p, &b)["effective_paused"], json!(true), "{combo}");
            let live = c.ok("state", json!({}))["transitions"].clone();
            assert_eq!(live, json!([]), "{combo}: still in flight");
            // the resume plays B on from its first frame
            c.ok("set", json!({"path": "player.paused", "value": false}));
            for _ in 0..20 {
                c.step(16);
            }
            let t = time_pos(&mut c, &b);
            assert!(t > b_first + 0.15, "{combo}: B didn't play after the resume ({b_first} → {t})");
            let st = c.ok("state", json!({}));
            assert_eq!(st["graph"][&b]["gain_effective_db"], json!(0.0), "{combo}: {}", st["graph"][&b]);
            (a, a_rgb, a_scene) = (b, b_rgb, b_scene);
        }
    }
}

/// A rule's hold (here the cover hold) keeps a paused switch's effect frozen like any other
/// transition; once the hold lifts it plays on the still frames while the user pause stays.
#[test]
fn paused_switch_waits_out_a_cover_hold() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["transition."]}));
    c.ok("set", json!({"path": "player.pause_when_covered", "value": "maximized"}));
    let a = create_src(&mut c, json!({"path": s(&ensure_clip("tr_red_10s", RED_10S)), "loop": true}));
    show_all(&mut c, &a);
    for _ in 0..10 {
        c.step(16);
    }
    c.ok("set", json!({"path": "player.paused", "value": true}));
    cover(&mut c, "*", "fullscreen");
    let mut t = 0;
    while !bool_of(&mut c, "player.cover_hold_active") {
        assert!(t < 2000, "the hold never engaged");
        c.step(20);
        t += 20;
    }
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"path": s(&ensure_clip("tr_blue_10s", BLUE_10S)), "loop": true},
               "effect_id": "fade", "duration_ms": 400, "method": "reveal"}),
    );
    let corr = r["corr"].as_str().unwrap().to_string();
    let mut seen = Vec::new();
    for _ in 0..100 {
        c.step(16);
        seen.extend(c.drain_events());
    }
    assert!(
        !seen.iter().any(|e| e["event"] == "transition.handoff" && e["corr"] == corr),
        "the effect ran under the cover hold: {seen:?}"
    );
    cover(&mut c, "*", "none");
    let evs = c.step_until_event(16, 200, "transition.done", &corr);
    assert!(evs.iter().any(|e| e["event"] == "transition.handoff" && e["corr"] == corr));
    assert!(bool_of(&mut c, "player.paused"), "the user pause stays");
    assert_eq!(content(&mut c, "VIRTUAL-1"), r["to"].as_str().unwrap());
}

/// I2 (b): pause mid-gate, then a switch that fails / is cancelled / is superseded while
/// paused — after the resume nothing that plays is left silent (no `anticlick` −96 on a
/// playing source), and the current wallpaper is audible.
#[test]
fn i2_switch_while_gated_never_leaves_a_playing_source_silent() {
    let Some(srv) = real_serve(&[]) else { return };
    let mut c = srv.client();
    let red = s(&ensure_clip("tr_red_10s", RED_10S)).to_string();
    let blue = s(&ensure_clip("tr_blue_10s", BLUE_10S)).to_string();
    let a = create_src(&mut c, json!({"path": red, "loop": true}));
    show_all(&mut c, &a);
    wait_playing(&mut c, &a, 0.3);
    for case in ["failed", "cancelled", "superseded"] {
        c.ok("set", json!({"path": "player.paused", "value": true}));
        let cur = content(&mut c, "VIRTUAL-1");
        wait_for(Duration::from_secs(2), "gated", || {
            (mpv_pause_of(&mut c, &cur).as_deref() == Some("yes")).then_some(())
        });
        match case {
            "failed" => {
                c.ok(
                    "transition",
                    json!({"outputs": "out:*", "to": {"path": "/no/such/file.mkv"},
                           "effect_id": "fade", "duration_ms": 300, "method": "reveal"}),
                );
                std::thread::sleep(Duration::from_millis(300));
            }
            "cancelled" => {
                let corr = c.ok(
                    "transition",
                    json!({"outputs": "out:*", "to": {"path": blue, "loop": true},
                           "effect_id": "fade", "duration_ms": 400}),
                )["corr"]
                    .as_str()
                    .unwrap()
                    .to_string();
                std::thread::sleep(Duration::from_millis(300));
                c.ok("cancel", json!({ "corr": corr }));
            }
            _ => {
                c.ok(
                    "transition",
                    json!({"outputs": "out:*", "to": {"path": blue, "loop": true},
                           "effect_id": "fade", "duration_ms": 400, "method": "reveal",
                           "align": "end"}),
                );
                std::thread::sleep(Duration::from_millis(100));
                c.ok(
                    "transition",
                    json!({"outputs": "out:*", "to": {"path": red, "loop": true},
                           "effect_id": null}),
                );
            }
        }
        std::thread::sleep(Duration::from_millis(100));
        c.ok("set", json!({"path": "player.paused", "value": false}));
        // Every transition settles; then whatever is shown plays at 0 dB.
        wait_for(Duration::from_secs(5), "settled", || {
            let st = c.ok("state", json!({}));
            st["transitions"]
                .as_array()
                .unwrap()
                .is_empty()
                .then_some(())
        });
        std::thread::sleep(Duration::from_millis(300));
        let st = c.ok("state", json!({}));
        let shown = content(&mut c, "VIRTUAL-1");
        assert_eq!(
            st["graph"][&shown]["gain_effective_db"],
            json!(0.0),
            "{case}: the current wallpaper must be audible: {st}"
        );
        for (id, n) in st["graph"].as_object().unwrap() {
            if n.get("gain_effective_db").is_some() && n["paused"] == json!(false) {
                assert!(
                    n["gain_effective_db"].as_f64().unwrap() > -95.0,
                    "{case}: {id} plays at −96 (a gate left its slot silent): {st}"
                );
            }
        }
        assert_eq!(
            mpv_pause_of(&mut c, &shown).as_deref(),
            Some("no"),
            "{case}"
        );
    }
}

/// With no output at all, `transition` is accepted — each target
/// replaces the parked wallpaper — and when an output comes back the LAST target is shown
/// (from its first frame on) and plays; an `align: end` request made meanwhile hands off only then.
#[test]
fn i4_transitions_while_no_output_replace_the_parked_wallpaper() {
    let Some(srv) = real_serve(&[]) else { return };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["transition."]}));
    let red = s(&ensure_clip("tr_red_10s", RED_10S)).to_string();
    let blue = s(&ensure_clip("tr_blue_10s", BLUE_10S)).to_string();
    let a = create_src(&mut c, json!({"path": red, "loop": true}));
    show_all(&mut c, &a);
    wait_playing(&mut c, &a, 0.3);
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-1"}));
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-2"}));
    std::thread::sleep(Duration::from_millis(100));
    let mut last = String::new();
    let mut corrs = Vec::new();
    for (i, path) in [&blue, &red, &blue].into_iter().enumerate() {
        let r = c.ok(
            "transition",
            json!({"outputs": "out:*", "to": {"path": path, "loop": true},
                   "effect_id": "fade", "duration_ms": 300,
                   "align": if i == 2 { "end" } else { "now" }}),
        );
        assert_eq!(r["parked"], json!(true), "{r}");
        last = r["to"].as_str().unwrap().to_string();
        corrs.push(r["corr"].as_str().unwrap().to_string());
        std::thread::sleep(Duration::from_millis(50));
    }
    let st = c.ok("state", json!({}));
    assert_eq!(st["parked"], json!(last), "the last target is parked: {st}");
    let sources: Vec<&String> = st["graph"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, n)| n.get("gain_effective_db").is_some())
        .map(|(id, _)| id)
        .collect();
    assert_eq!(sources, vec![&last], "every earlier target retired: {st}");
    let evs = c.drain_events();
    let handed = |evs: &[Value], corr: &str| {
        evs.iter()
            .any(|e| e["corr"] == json!(corr) && e["event"] == "transition.handoff")
    };
    assert!(
        handed(&evs, &corrs[0]) && handed(&evs, &corrs[1]),
        "{evs:?}"
    );
    assert!(
        !handed(&evs, &corrs[2]),
        "align:end waits for an output: {evs:?}"
    );
    c.ok(
        "headless.add_output",
        json!({"name": "VIRTUAL-3", "width": 320, "height": 180, "hz": 60}),
    );
    // It counts as shown at once and goes on the layer at its first frame (never a hole).
    let cur = c.ok("get", json!({"path": "cur:VIRTUAL-3.path"}))["value"].clone();
    assert_eq!(cur, json!(blue), "cur:VIRTUAL-3");
    wait_for(Duration::from_secs(5), "the layer shows it", || {
        (content(&mut c, "VIRTUAL-3") == last).then_some(())
    });
    wait_playing(&mut c, &last, 0.3);
    wait_for(Duration::from_secs(2), "audible", || {
        let st = c.ok("state", json!({}));
        (st["graph"][&last]["gain_effective_db"] == json!(0.0)).then_some(())
    });
    let evs = c.drain_events();
    assert!(handed(&evs, &corrs[2]), "handed off once shown: {evs:?}");
}

/// The `onset.started` record for `id` (and the last `source.audio_flowing` of `id`
/// before it): invariant #8 — the ramp-in began on flowing audio, never before.
fn onset_after_flow(c: &mut Client, id: &str, slot: &str, after_ms: f64) -> Value {
    wait_for(Duration::from_secs(3), "onset.started", || {
        let evs = c.ok(
            "logs",
            json!({"kind_prefix": "", "min_level": "debug", "limit": 10000}),
        )["events"]
            .as_array()
            .unwrap()
            .clone();
        let started = evs.iter().find(|e| {
            e["kind"] == "onset.started"
                && e["id"] == json!(id)
                && e["slot"] == json!(slot)
                && e["t_mono_ms"].as_f64().unwrap() > after_ms
        })?;
        let t = started["t_mono_ms"].as_f64().unwrap();
        let flowed = evs.iter().any(|e| {
            e["kind"] == "source.audio_flowing"
                && e["id"] == json!(id)
                && (after_ms..=t).contains(&e["t_mono_ms"].as_f64().unwrap())
        });
        assert_eq!(
            started["reason"],
            json!("flowed"),
            "{id}/{slot}: the ramp-in didn't wait for flowing audio: {started}"
        );
        assert!(
            flowed,
            "{id}/{slot}: started before any source.audio_flowing: {started}"
        );
        Some(started.clone())
    })
}

fn now_ms(c: &mut Client) -> f64 {
    c.ok("probe", json!({"name": "loop"}))["uptime_ms"]
        .as_f64()
        .unwrap()
}

/// Every un-pause-then-ramp-in path holds its ramp until the source's
/// audio flows — unpark, snap-back (`restore_a`), the resume, a frozen B's onset, and
/// a restored source's fade-in — checked through `onset.started {reason}` against the
/// source's own `source.audio_flowing`, with the slot silent meanwhile.
#[test]
fn i6_every_onset_waits_for_flowing_audio() {
    let Some(srv) = real_serve(&["--log-level", "debug"]) else {
        return;
    };
    let mut c = srv.client();
    let red = s(&ensure_clip("tr_red_10s", RED_10S)).to_string();
    let blue = s(&ensure_clip("tr_blue_10s", BLUE_10S)).to_string();
    let a = create_src(&mut c, json!({"path": red, "loop": true}));
    show_all(&mut c, &a);
    wait_playing(&mut c, &a, 0.3);

    // Unpark.
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-1"}));
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-2"}));
    wait_for(Duration::from_secs(2), "parked + paused", || {
        (mpv_pause_of(&mut c, &a).as_deref() == Some("yes")).then_some(())
    });
    let t0 = now_ms(&mut c);
    c.ok(
        "headless.add_output",
        json!({"name": "VIRTUAL-1", "width": 640, "height": 360, "hz": 60}),
    );
    assert_eq!(
        f64_of(&mut c, &format!("{a}.gain.anticlick")),
        Some(-96.0),
        "unpark: silent until the audio flows"
    );
    onset_after_flow(&mut c, &a, "anticlick", t0);

    // Snap-back of a reveal (A held paused, then restored).
    wait_for(Duration::from_secs(2), "A audible", || {
        (c.ok("state", json!({}))["graph"][&a]["gain_effective_db"] == json!(0.0)).then_some(())
    });
    let corr = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"path": blue, "loop": true},
               "effect_id": "fade", "duration_ms": 3000, "method": "reveal"}),
    )["corr"]
        .as_str()
        .unwrap()
        .to_string();
    wait_for(Duration::from_secs(3), "A held", || {
        (mpv_pause_of(&mut c, &a).as_deref() == Some("yes")).then_some(())
    });
    let t1 = now_ms(&mut c);
    c.ok("cancel", json!({ "corr": corr }));
    onset_after_flow(&mut c, &a, "anticlick", t1);

    // The pause gate's resume.
    wait_for(Duration::from_secs(3), "settled", || {
        let st = c.ok("state", json!({}));
        st["transitions"]
            .as_array()
            .unwrap()
            .is_empty()
            .then_some(())
    });
    c.ok("set", json!({"path": "player.paused", "value": true}));
    wait_for(Duration::from_secs(2), "gated", || {
        (mpv_pause_of(&mut c, &a).as_deref() == Some("yes")).then_some(())
    });
    let t2 = now_ms(&mut c);
    c.ok("set", json!({"path": "player.paused", "value": false}));
    onset_after_flow(&mut c, &a, "pause", t2);

    // A frozen B's onset at handoff.
    let t3 = now_ms(&mut c);
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"path": blue, "loop": true},
               "effect_id": "fade", "duration_ms": 200, "method": "frozen"}),
    );
    let b = r["to"].as_str().unwrap().to_string();
    onset_after_flow(&mut c, &b, "anticlick", t3);

    // A restored source's fade-in (quit → serve --restore on the same state dir).
    wait_for(Duration::from_secs(3), "settled", || {
        let st = c.ok("state", json!({}));
        st["transitions"]
            .as_array()
            .unwrap()
            .is_empty()
            .then_some(())
    });
    wait_playing(&mut c, &b, 0.5);
    drop(c);
    let mut srv = srv;
    srv.client().ok("quit", json!({}));
    assert!(srv.wait_exit(Duration::from_secs(5)).is_some(), "quit");
    let root = srv.root.clone();
    let serial = srv._serial.take();
    srv.child = None;
    std::mem::forget(srv); // keep the state dir for the restore
    let srv2 = Serve::spawn_in(
        root,
        &["--clock", "real", "--log-level", "debug", "--restore"],
        serial,
    );
    let mut c2 = srv2.client();
    let restored = wait_for(Duration::from_secs(5), "restored source", || {
        let v = content(&mut c2, "VIRTUAL-1");
        (!v.is_empty()).then_some(v)
    });
    let st = onset_after_flow(&mut c2, &restored, "anticlick", 0.0);
    println!("restore fade-in: {st}");
}

/// What one switch costs the loop — per switch, the longest
/// synchronous stretch (`max_busy_ms`) and the synchronous source-open share
/// (`max_open_ms`) around a cut to a fresh 1080p video. Prints every switch (the report's
/// before/after numbers); asserts the bound the async open buys: with the core created on
/// a worker, the open share is small and a warm switch never blocks presentation for
/// more than a few frames' worth.
#[test]
fn i5_switch_loop_busy() {
    let Some(srv) = real_serve(&[]) else { return };
    let mut c = srv.client();
    let (busy, open) = switch_loop_busy(&mut c);
    println!("I5 per-switch max_busy_ms: {busy:.1?}");
    println!("I5 per-switch max_open_ms: {open:.1?}");
    let warm = sorted(&busy[1..]);
    println!(
        "I5 warm median max_busy_ms {:.1}, worst {:.1}",
        warm[warm.len() / 2],
        warm[warm.len() - 1]
    );
    if std::env::var("LIASCAPE_I5_BASELINE").is_err() {
        // Before (sync open, fruit dither): opens 3–14 ms, per-switch busy 32–54 ms
        // (median 36–44). After: the core is made on a worker (opens 1–8 ms: render
        // context + applies + loadfile) and the first render is cheaper.
        assert!(
            open.iter().all(|o| *o < 12.0),
            "the mpv core open must be off the loop: {open:?}"
        );
        assert!(
            warm[warm.len() / 2] < 30.0,
            "a warm switch still blocks the loop: {busy:?}"
        );
    }
}

fn sorted(v: &[f64]) -> Vec<f64> {
    let mut v = v.to_vec();
    v.sort_by(|x, y| x.partial_cmp(y).unwrap());
    v
}

/// 10 switches (cuts and 300 ms fades, alternating two fresh 1080p clips) on a real-clock
/// server: per switch, the loop probe's `max_busy_ms` and `max_open_ms` (reset before each).
fn switch_loop_busy(c: &mut Client) -> (Vec<f64>, Vec<f64>) {
    let red = s(&ensure_clip("tr_red_10s", RED_10S)).to_string();
    let blue = s(&ensure_clip("tr_blue_10s", BLUE_10S)).to_string();
    let a = create_src(c, json!({"path": red, "loop": true}));
    show_all(c, &a);
    wait_playing(c, &a, 0.3);
    let mut busy = Vec::new();
    let mut open = Vec::new();
    for i in 0..10 {
        std::thread::sleep(Duration::from_millis(300));
        c.ok("probe", json!({"name": "loop", "args": {"reset": true}}));
        let path = if i % 2 == 0 { &blue } else { &red };
        let r = c.ok(
            "transition",
            json!({"outputs": "out:*", "to": {"path": path, "loop": true},
                   "effect_id": if i % 4 < 2 { json!(null) } else { json!("fade") },
                   "duration_ms": 300}),
        );
        let b = r["to"].as_str().unwrap().to_string();
        wait_playing(c, &b, 0.2);
        wait_for(Duration::from_secs(5), "done", || {
            let st = c.ok("state", json!({}));
            st["transitions"]
                .as_array()
                .unwrap()
                .is_empty()
                .then_some(())
        });
        let lp = c.ok("probe", json!({"name": "loop"}));
        busy.push(lp["max_busy_ms"].as_f64().unwrap());
        open.push(lp["max_open_ms"].as_f64().unwrap());
    }
    (busy, open)
}

/// `liascape_player::sources::host::MAX_OPEN_WORKERS` (black-box: spelled out).
const OPEN_WORKERS_CAP: u64 = 2;

/// A burst of creates starts at most [`OPEN_WORKERS_CAP`] core-making workers at once, the rest
/// wait in order and none is lost; a node destroyed while queued never opens (its job is
/// skipped — no core made), a prop changed while queued still reaches the source it opens
/// (opened from the node's CURRENT props); quit with a burst still queued stays bounded and
/// clean (no `mpv.reaper_stragglers`). Without the cap: 16 `lia-open` threads at once.
#[test]
fn i5_open_burst_is_capped_and_none_lost() {
    let Some(mut srv) = real_serve(&[]) else {
        return;
    };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["source.open"]}));
    let red = s(&ensure_clip("tr_red_10s", RED_10S)).to_string();
    const N: usize = 16;
    let burst = |c: &mut Client| -> Vec<String> {
        let reqs: Vec<(&str, Value)> = (0..N)
            .map(|_| {
                (
                    "create",
                    json!({"kind": "source", "props": {"path": red, "loop": true, "paused": true}}),
                )
            })
            .collect();
        c.ok_batch(&reqs)
            .iter()
            .map(|r| r["id"].as_str().unwrap().to_string())
            .collect()
    };
    let ids = burst(&mut c);
    // The back of the burst is still waiting for a worker (2–8 ms per core at the cap).
    let gone: Vec<String> = ids[N - 3..].to_vec();
    let changed = ids[N - 4].clone();
    let mut reqs: Vec<(&str, Value)> = gone
        .iter()
        .map(|id| ("destroy", json!({ "id": id })))
        .collect();
    reqs.push((
        "set",
        json!({"path": format!("{changed}.paused"), "value": false}),
    ));
    c.ok_batch(&reqs);
    let kept: Vec<String> = ids[..N - 3].to_vec();
    let t = Instant::now();
    wait_for(Duration::from_secs(20), "every kept source ready", || {
        let st = c.ok("state", json!({}));
        kept.iter()
            .all(|id| st["graph"][id]["ready"] == json!(true))
            .then_some(())
    });
    println!("I5 burst of {N}: all kept ready after {:?}", t.elapsed());
    let p = c.ok("probe", json!({"name": "sources"}));
    let pool = p["open_pool"].clone();
    println!("I5 burst open_pool {pool}");
    let peak = pool["peak"].as_u64().unwrap();
    assert!(
        (1..=OPEN_WORKERS_CAP).contains(&peak),
        "lia-open workers at once: {peak} (cap {OPEN_WORKERS_CAP}): {pool}"
    );
    assert_eq!(
        pool["workers"],
        json!(0),
        "workers left after the burst: {pool}"
    );
    assert_eq!(
        pool["queued"],
        json!(0),
        "jobs left after the burst: {pool}"
    );
    let opened: std::collections::BTreeSet<String> = c
        .drain_events()
        .iter()
        .filter(|e| e["event"] == "source.open")
        .filter_map(|e| e["id"].as_str().map(str::to_string))
        .collect();
    for id in &kept {
        assert!(opened.contains(id), "{id} never opened: {opened:?}");
    }
    let hosted = p["sources"].as_array().unwrap();
    for id in &gone {
        assert!(
            hosted.iter().all(|s| s["id"] != json!(id)),
            "{id} was destroyed but is hosted"
        );
    }
    // Each destroyed one was skipped in the queue or (it got its worker first) opened and
    // retired — never both, never neither.
    let skipped = pool["skipped"].as_u64().unwrap() as usize;
    let gone_opened = gone.iter().filter(|id| opened.contains(*id)).count();
    assert_eq!(skipped + gone_opened, gone.len(), "{pool} {opened:?}");
    assert_eq!(mpv_pause_of(&mut c, &changed).as_deref(), Some("no"));
    assert_eq!(mpv_pause_of(&mut c, &kept[0]).as_deref(), Some("yes"));

    // Quit with a second burst still queued (nothing else left to tear down).
    for id in &kept {
        c.ok("destroy", json!({ "id": id }));
    }
    wait_for(Duration::from_secs(10), "the first burst torn down", || {
        let p = c.ok("probe", json!({"name": "sources"}));
        (p["sources"].as_array().unwrap().is_empty()
            && p["dying"] == json!(0)
            && p["reaper_pending"] == json!(0))
        .then_some(())
    });
    burst(&mut c);
    let t = Instant::now();
    c.ok("quit", json!({}));
    let st = srv
        .wait_exit(Duration::from_secs(6))
        .expect("quit with opens queued must exit");
    println!("I5 quit with a burst queued: exit after {:?}", t.elapsed());
    assert!(st.success(), "{st}");
    let log = std::fs::read_to_string(srv.path("state/liascape/liascape-player/events.jsonl")).unwrap();
    assert!(
        !log.contains("mpv.reaper_stragglers"),
        "straggler at quit: {}",
        log.lines()
            .filter(|l| l.contains("stragglers"))
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// The I5 switch bound must hold whatever `hwdec` says. Two NVIDIA traps,
/// both on the loop thread: (1) mpv's render context loads the CUDA GL interop eagerly
/// whenever `libcuda.so.1` is loadable from libmpv (the flake wrapper's `LD_LIBRARY_PATH`,
/// or once libavutil has loaded it for `nvdec-copy`) — CUDA context creation inside
/// `mpv_render_context_create`, 65–90 ms per switch, *even with `hwdec=no`*; (2) without it
/// mpv's `auto` resolves to `vulkan-copy`, whose per-core `vkCreateDevice` (mpv's core
/// thread) holds an NVIDIA driver lock our GL calls wait on — 230–320 ms per switch, but
/// only when no X server is reachable (with the session's Xwayland in `DISPLAY` it doesn't
/// contend; measured). Scenario A = the dev binary's environment, B = the packaged one
/// (libcuda on the library path); both without `DISPLAY`/`WAYLAND_DISPLAY` (hermetic, and
/// the X-less case is the one that stalls). Per switch: the loop's longest synchronous
/// stretch, and what mpv really decodes with: a LOOP-rendered source never a GL interop mode
/// (`no` or a `-copy` mode, `sources::mpv::mpv_hwdec`); a source on the render worker with the
/// worker's interop loaded (`hwdec_interop`, `docs/player/modules/sources.md` § Hardware decoding) decodes zero-copy
/// — the interop's init (a CUDA context) runs on an `lia-render` lane, so the same bound must
/// hold — and still asks for the copy twin as its fallback. Runs in both render modes
/// (`LIASCAPE_PLAYER_RENDER_WORKER`).
#[test]
fn t20d_hwdec_switch_never_stalls_the_loop() {
    // SKIP (no EGL / no catalogue — e.g. a machine without a GPU, which may have no ffmpeg either)
    // before generating any clip.
    let Some(probe) = Serve::start() else {
        return;
    };
    drop(probe);
    let red = s(&ensure_clip("tr_red_10s", RED_10S)).to_string();
    let blue = s(&ensure_clip("tr_blue_10s", BLUE_10S)).to_string();
    let driver = Path::new("/run/opengl-driver/lib");
    let mut cuda_env: Vec<(&str, &Path)> = Vec::new();
    if driver.is_dir() {
        cuda_env.push(("LD_LIBRARY_PATH", driver));
    }
    type Env<'a> = &'a [(&'a str, &'a Path)];
    let scenarios: [(&str, Env, &[&str]); 2] = [
        ("dev env", &[], &["auto"]),
        ("libcuda on the path", &cuda_env, &["auto", "no", "nvdec"]),
    ];
    let mut failures = Vec::new();
    for (label, env, modes) in scenarios {
        let Some(mut srv) = Serve::start() else {
            return;
        };
        let serial = srv._serial.take();
        drop(srv);
        let srv = Serve::spawn_env_without(
            new_root(),
            &["--clock", "real"],
            env,
            &["DISPLAY", "WAYLAND_DISPLAY"],
            serial,
        );
        let mut c = srv.client();
        let a = create_src(&mut c, json!({"path": red, "loop": true, "hwdec": "no"}));
        show_all(&mut c, &a);
        wait_playing(&mut c, &a, 0.3);
        let mut i = 0usize;
        for hwdec in modes {
            let mut busy = Vec::new();
            let mut picked = Vec::new();
            let mut interop = Vec::new();
            for _ in 0..6 {
                std::thread::sleep(Duration::from_millis(300));
                c.ok("probe", json!({"name": "loop", "args": {"reset": true}}));
                let path = if i.is_multiple_of(2) { &blue } else { &red };
                i += 1;
                let r = c.ok(
                    "transition",
                    json!({"outputs": "out:*", "to": {"path": path, "loop": true, "hwdec": hwdec},
                           "effect_id": "fade", "duration_ms": 300}),
                );
                let b = r["to"].as_str().unwrap().to_string();
                wait_playing(&mut c, &b, 0.2);
                wait_for(Duration::from_secs(5), "done", || {
                    let st = c.ok("state", json!({}));
                    st["transitions"]
                        .as_array()
                        .unwrap()
                        .is_empty()
                        .then_some(())
                });
                let lp = c.ok("probe", json!({"name": "loop"}));
                busy.push(lp["max_busy_ms"].as_f64().unwrap());
                let p = c.ok("probe", json!({"name": "sources"}));
                let src = p["sources"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|s| s["id"] == json!(b));
                let cur = src
                    .map(|s| s["mpv_hwdec_current"].as_str().unwrap_or("?").to_string())
                    .unwrap_or_default();
                // What we asked mpv for: a hardware hwdec must ask for a copy mode (a decoder
                // that silently fell back to software reports `no` above — this catches a
                // mapping that stopped asking for hardware at all).
                let asked = src
                    .map(|s| s["mpv_hwdec"].as_str().unwrap_or("?").to_string())
                    .unwrap_or_default();
                if *hwdec != "no" && !asked.split(',').any(|e| e.ends_with("-copy")) {
                    failures.push(format!(
                        "{label}, hwdec={hwdec}: mpv was asked for {asked:?}, not a copy mode"
                    ));
                }
                // The render context's interop: only ever on the worker, only for a hardware
                // hwdec (the async open skips it for `no`).
                let mode = src.map(|s| s["render_mode"].clone()).unwrap_or_default();
                let io = src.and_then(|s| s["hwdec_interop"].as_str().map(str::to_string));
                if io.is_some() && (mode != json!("worker") || *hwdec == "no") {
                    failures.push(format!(
                        "{label}, hwdec={hwdec}: interop {io:?} loaded on a {mode} source"
                    ));
                }
                // NVIDIA with the CUDA interop loaded: zero-copy really in use (a silent
                // fallback to the copy would keep the CPU cost this exists to remove).
                if io.as_deref() == Some("cuda") && cur != "nvdec" {
                    failures.push(format!(
                        "{label}, hwdec={hwdec}: CUDA interop loaded but mpv decodes with {cur:?}"
                    ));
                }
                picked.push(cur);
                interop.push(io);
            }
            let mut warm = busy[1..].to_vec();
            warm.sort_by(|x, y| x.partial_cmp(y).unwrap());
            let median = warm[warm.len() / 2];
            println!(
                "T20d {label}, hwdec={hwdec}: max_busy_ms {busy:.1?} (warm median {median:.1}), \
                 mpv decodes with {picked:?}, interop {interop:?}"
            );
            // Fixed, every mode costs what `hwdec=no` does (8–26 ms per switch; medians
            // 16–36 ms here with the full suite and other GPU work running); the traps this
            // guards cost >= 65 ms. 50 keeps both margins.
            if median >= 50.0 {
                failures.push(format!(
                    "{label}, hwdec={hwdec}: a warm switch blocks the loop {median:.1} ms \
                     (median; bound 50): {busy:.1?}, decoder {picked:?}"
                ));
            }
            // A zero-copy decoder only where its interop was loaded (the worker).
            if let Some((bad, _)) = picked
                .iter()
                .zip(&interop)
                .find(|(h, io)| *h != "no" && !h.ends_with("-copy") && io.is_none())
            {
                failures.push(format!(
                    "{label}, hwdec={hwdec}: mpv decodes with GL interop mode {bad:?} without \
                     the worker's interop — its init runs in a render context on the loop"
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Per-switch allocator retention — a soak's RSS slope without the allocator policy (6.4 MiB/min
/// with malloc's in-use bytes flat). Fade between two playing 1080p clips: after `WARM`
/// switches, `MEASURE` more must leave RSS nearly flat, and an on-demand `malloc_trim(0)`
/// (`probe memory {trim: true}`) must find little to give back — glibc keeping freed
/// frame buffers resident in its arenas is exactly the bug (`mem::apply_policy`). Both
/// checks are ratios of the process's own RSS, not absolute sizes. Old behaviour on
/// demand: `LIASCAPE_PLAYER_MALLOC=glibc cargo test --test api t20b` (RED).
#[test]
fn t20b_switch_loop_rss_stays_flat() {
    const WARM: usize = 4;
    const MEASURE: usize = 16;
    let Some(srv) = real_serve(&[]) else { return };
    let mut c = srv.client();
    let red = s(&ensure_clip("tr_red_10s", RED_10S)).to_string();
    let blue = s(&ensure_clip("tr_blue_10s", BLUE_10S)).to_string();
    let a = create_src(&mut c, json!({"path": red, "loop": true}));
    show_all(&mut c, &a);
    wait_playing(&mut c, &a, 0.3);
    let switch = |c: &mut Client, i: usize| {
        let path = if i.is_multiple_of(2) { &blue } else { &red };
        let r = c.ok(
            "transition",
            json!({"outputs": "out:*", "to": {"path": path, "loop": true},
                   "effect_id": "fade", "duration_ms": 300}),
        );
        let b = r["to"].as_str().unwrap().to_string();
        wait_playing(c, &b, 0.2);
        wait_for(Duration::from_secs(5), "transition done", || {
            let st = c.ok("state", json!({}));
            st["transitions"]
                .as_array()
                .unwrap()
                .is_empty()
                .then_some(())
        });
    };
    // Every old core destroyed (and the reaper's trim after it run) before a reading.
    let settled = |c: &mut Client| {
        wait_for(Duration::from_secs(5), "reaper idle", || {
            let m = c.ok("probe", json!({"name": "memory"}));
            (m["reaper_pending"] == json!(0) && m["dying_sources"] == json!(0)).then_some(())
        });
        // `reaper_pending` only drops to 0 after the batch's trim (reaper.rs), so no sleep.
    };
    for i in 0..WARM {
        switch(&mut c, i);
    }
    settled(&mut c);
    let m0 = c.ok("probe", json!({"name": "memory"}));
    for i in WARM..WARM + MEASURE {
        switch(&mut c, i);
    }
    settled(&mut c);
    let m1 = c.ok("probe", json!({"name": "memory", "args": {"trim": true}}));
    let kib = |v: &Value| v.as_u64().unwrap_or_else(|| panic!("rss: {v}")) as f64;
    let (r0, r1) = (kib(&m0["proc"]["rss_kib"]), kib(&m1["proc"]["rss_kib"]));
    let trimmed = kib(&m1["trim"]["proc_after"]["rss_kib"]);
    let growth = (r1 - r0) / r0;
    let retained = (r1 - trimmed) / r1;
    println!(
        "T20b rss after {WARM} switches {:.0} MiB, after {} {:.0} MiB (growth {:.1} %), \
         trim gives back {:.0} MiB ({:.1} %); malloc {} -> {}; policy {}",
        r0 / 1024.0,
        WARM + MEASURE,
        r1 / 1024.0,
        growth * 100.0,
        (r1 - trimmed) / 1024.0,
        retained * 100.0,
        m0["malloc"],
        m1["malloc"],
        m1["policy"],
    );
    // Near-vacuous under the policy (the reaper already trimmed); it is the RED detector for
    // `LIASCAPE_PLAYER_MALLOC=glibc`. The growth check below is the meaningful one.
    assert!(
        retained < 0.05,
        "malloc keeps {:.0} MiB of freed memory resident ({:.1} % of RSS) after {} switches — \
         allocator retention (mem::apply_policy): {m1}",
        (r1 - trimmed) / 1024.0,
        retained * 100.0,
        WARM + MEASURE
    );
    assert!(
        growth < 0.10,
        "RSS grew {:.1} % over {MEASURE} warm switches ({:.0} -> {:.0} MiB): {m1}",
        growth * 100.0,
        r0 / 1024.0,
        r1 / 1024.0
    );
}

/// The live soak's in-use heap grew ~2 MiB/min (headless runs flat). Cause: every
/// present on Wayland leaves one `wl_buffer.release` event (a ~224 B `wl_closure`) queued
/// on an event queue nobody dispatches — NVIDIA egl-wayland2 ≤ 1.0.2 keeps its buffers on
/// a per-swapchain queue it never dispatches under explicit sync, and upstream's fix moves
/// them to libwayland's *default* queue, which wayland-rs never dispatches either. A long
/// colour fade on every output (each output redraws every refresh, no decoder in the heap)
/// must leave the heap flat per present (`wl::apply_driver_env` + the default-queue drain in
/// `Wayland::process`). Opt-in — it draws on a real compositor's outputs for ~25 s:
/// `LIASCAPE_PLAYER_TEST_WAYLAND=<absolute wayland socket path> cargo test --test api t20e` (absolute: the
/// test runs with its own `XDG_RUNTIME_DIR`). Old behaviour on demand:
/// add `__NV_DISABLE_EXPLICIT_SYNC=0` (RED on egl-wayland2 ≤ 1.0.2).
#[test]
fn t20e_wayland_present_heap_stays_flat() {
    let Some(display) = std::env::var_os("LIASCAPE_PLAYER_TEST_WAYLAND") else {
        println!(
            "SKIP: set LIASCAPE_PLAYER_TEST_WAYLAND=<absolute wayland socket path> to run (draws on that \
             compositor's outputs for ~25 s)"
        );
        return;
    };
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if common::catalogue_dir().is_none() {
        return;
    }
    let root = new_root();
    let mut cmd = Command::new(BIN);
    die_with_parent(&mut cmd);
    common::private_shader_cache(&mut cmd, &root);
    cmd.args(["serve", "--no-supervise", "--clock", "real", "--ao", "null"])
        .env("XDG_RUNTIME_DIR", root.join("run"))
        .env("XDG_STATE_HOME", root.join("state"))
        .env("XDG_CONFIG_HOME", root.join("config"))
        .env("WAYLAND_DISPLAY", &display)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(
            std::fs::File::create(root.join("stderr-wayland.log")).unwrap(),
        ));
    let mut srv = Serve {
        child: Some(cmd.spawn().expect("spawn liascape-player serve (wayland)")),
        sock: root.join("run/liascape/liascape-player.sock"),
        root,
        _serial: Some(serial),
    };
    srv.wait_up();
    let mut c = srv.client();
    let fade = |c: &mut Client, rgb: [u8; 3], ms: u32| {
        c.ok(
            "transition",
            json!({"outputs": "out:*", "to": {"kind": "color", "color": rgb},
                   "effect_id": "fade", "duration_ms": ms}),
        );
    };
    fade(&mut c, [255, 0, 0], 100);
    std::thread::sleep(Duration::from_millis(500));
    fade(&mut c, [0, 0, 255], 60_000); // redraws every output at its refresh rate
    // A one-off ~0.4 MiB (the first frames' allocations) is freed within ~8 s; then the
    // heap is flat to the byte when nothing leaks (measured).
    std::thread::sleep(Duration::from_secs(10));
    let read = |c: &mut Client| {
        let m = c.ok("probe", json!({"name": "memory"}));
        let f = c.ok("probe", json!({"name": "frames"}));
        let presents: u64 = f["outputs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["totals"]["presents"].as_u64().unwrap())
            .sum();
        (m["malloc"]["in_use_bytes"].as_f64().unwrap(), presents, f)
    };
    let (m0, p0, _) = read(&mut c);
    std::thread::sleep(Duration::from_secs(10));
    let (m1, p1, f) = read(&mut c);
    let presents = p1 - p0;
    let per_present = (m1 - m0) / presents.max(1) as f64;
    println!(
        "T20e heap {:+.0} KiB over {presents} presents ({per_present:.1} B/present); \
         explicit sync: {}, default queue dispatched: {}",
        (m1 - m0) / 1024.0,
        f["explicit_sync"],
        f["default_queue_dispatched"]
    );
    assert!(
        presents >= 300,
        "only {presents} presents in 10 s — is the compositor giving frame callbacks? {f}"
    );
    assert!(
        per_present < 32.0,
        "the heap grew {per_present:.1} B per present ({:+.0} KiB over {presents}) — an \
         undispatched Wayland event queue (wl::apply_driver_env, Wayland::process): {f}",
        (m1 - m0) / 1024.0
    );
}

/// A PipeWire kill under a playing clip: the bus goes down, the source moves to mpv's default
/// device and, once PipeWire is back, onto the bus again with its ramp-in held on flowing audio.
/// The clip keeps playing throughout: each audio reload against the dead server starts and stops
/// a PipeWire thread loop inside mpv, and libpipewire's stop can hang for good on one that has only
/// just started (`mpv::pw_loop_stop`), freezing the core. On the private PipeWire
/// (`common::pw::PrivatePw`). Nothing reads mpv synchronously until the end (`probe sources
/// {mpv: false}`): such a read waits for the core's own thread and holds the loop with it.
#[test]
fn i7_bus_reconnects_after_pipewire_restart() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    if !PrivatePw::available() {
        println!("SKIP: no pipewire/wireplumber binaries for a private instance");
        return;
    }
    let root = new_root();
    let mut pw = PrivatePw::new(root.join("pw"));
    pw.start();
    let run = pw.run_dir();
    let srv = Serve::spawn_env(
        root,
        &[
            "--ao",
            "pipewire",
            "--clock",
            "real",
            "--log-level",
            "debug",
        ],
        &[("PIPEWIRE_RUNTIME_DIR", run.as_path())],
        Some(serial),
    );
    let mut c = srv.client();
    let bus_state = |c: &mut Client| c.ok("probe", json!({"name": "bus"}))["state"].clone();
    wait_for(Duration::from_secs(5), "bus up", || {
        (bus_state(&mut c) == json!("up")).then_some(())
    });
    let id = create_src(
        &mut c,
        json!({"path": s(&ensure_clip("tr_red_10s", RED_10S)), "loop": true}),
    );
    show_all(&mut c, &id);
    wait_playing(&mut c, &id, 0.3);
    let loud = |c: &mut Client| {
        let r = c.call(
            "probe",
            json!({"name": "meter.window", "args": {"last_ms": 200, "samples": false}}),
        );
        r["result"]["median_db"]
            .as_f64()
            .is_some_and(|db| db > -40.0)
    };
    // The device the source was last routed to (the player's own record, no core call).
    let device = |c: &mut Client, id: &str| {
        let p = c.ok("probe", json!({"name": "sources", "args": {"mpv": false}}));
        p["sources"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == json!(id))
            .map(|s| s["audio_device"].clone())
    };
    let positions_after = |c: &mut Client, t: f64| {
        c.ok(
            "logs",
            json!({"kind_prefix": "source.position", "min_level": "debug", "limit": 10000}),
        )["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["t_mono_ms"].as_f64().unwrap() > t)
            .count()
    };
    // A live core reports its position every 100 ms, PipeWire or not.
    let assert_alive = |c: &mut Client, t: f64, when: &str| {
        let start = Instant::now();
        while positions_after(c, t) < 3 {
            assert!(
                start.elapsed() < Duration::from_secs(4),
                "the clip's mpv core stopped playing {when} (no source.position for 4 s): \
                 wedged in its audio reload (mpv::pw_loop_stop)"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    wait_for(Duration::from_secs(3), "the tone on the bus", || {
        loud(&mut c).then_some(())
    });

    pw.kill();
    wait_for(Duration::from_secs(3), "bus down", || {
        (bus_state(&mut c) == json!("down")).then_some(())
    });
    wait_for(Duration::from_secs(2), "re-routed to mpv's default", || {
        (device(&mut c, &id) == Some(json!("auto"))).then_some(())
    });
    let t_down = now_ms(&mut c);
    assert_alive(&mut c, t_down, "with PipeWire down");

    pw.start();
    wait_for(Duration::from_secs(10), "bus back up", || {
        (bus_state(&mut c) == json!("up")).then_some(())
    });
    let t_up = now_ms(&mut c);
    wait_for(Duration::from_secs(3), "re-routed to the bus", || {
        (device(&mut c, &id) == Some(json!("pipewire/liascape-player-bus"))).then_some(())
    });
    assert_alive(&mut c, t_up, "after PipeWire came back");
    wait_for(Duration::from_secs(5), "the tone on the bus again", || {
        loud(&mut c).then_some(())
    });
    // The core really has a PipeWire output again (read last: it waits for the core).
    let ao = c.ok("probe", json!({"name": "sources"}))["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == json!(id))
        .map(|s| (s["mpv_audio_device"].clone(), s["mpv_current_ao"].clone()));
    assert_eq!(
        ao,
        Some((json!("pipewire/liascape-player-bus"), json!("pipewire"))),
        "mpv's audio output after the reconnect"
    );
    let evs = c.ok("logs", json!({"kind_prefix": "audio.bus.", "limit": 1000}))["events"]
        .as_array()
        .unwrap()
        .clone();
    let kinds: Vec<&str> = evs.iter().map(|e| e["kind"].as_str().unwrap()).collect();
    println!("I7 bus events: {kinds:?}");
    // A normal start: the first session is up within serve's startup wait (sources open
    // straight onto the bus), `reconnected: false`; the later one is the reconnect.
    let first = evs
        .iter()
        .find(|e| e["kind"] == "audio.bus.up" && e["generation"] == json!(1))
        .unwrap_or_else(|| panic!("no first session up: {kinds:?}"));
    println!(
        "I7 first session: setup {} ms, up at t_mono {} ms",
        first["setup_ms"], first["t_mono_ms"]
    );
    assert_eq!(first["reconnected"], json!(false), "{first}");
    assert!(!kinds.contains(&"audio.bus.not_ready"), "{kinds:?}");
    let pos = |k: &str| kinds.iter().position(|x| *x == k);
    assert!(pos("audio.bus.down").is_some(), "{kinds:?}");
    assert!(
        evs.iter()
            .any(|e| e["kind"] == "audio.bus.up" && e["reconnected"] == json!(true)),
        "{evs:?}"
    );
    assert!(
        pos("audio.bus.reconnecting") > pos("audio.bus.down"),
        "{kinds:?}"
    );
    // The re-routed source ramps back in on flowing audio (invariant #8).
    onset_after_flow(&mut c, &id, "pause", t_down);
    // mpv's audio reloads stopped their thread loops through the player's wrapper.
    let stops =
        c.ok("probe", json!({"name": "sources", "args": {"mpv": false}}))["pw_thread_loop_stops"]
            .clone();
    println!("I7 thread-loop stops: {stops}");
    assert!(
        stops["calls"].as_u64().unwrap() > 0,
        "libmpv's pw_thread_loop_stop isn't the player's (build.rs export): {stops}"
    );
}

/// Cold boot: `serve` started before the audio server was ready. It must answer
/// at once (never wait on PipeWire), play on mpv's default device meanwhile, and bring the
/// bus up **on its own** once PipeWire is there — the sources moving onto it through the I7
/// route tracking, ramped in on flowing audio. `session_manager_first`: false = nothing
/// running at spawn (connect refused, then the daemon + WirePlumber start); true = the
/// daemon runs but WirePlumber doesn't yet, so the loopback can't link (the owner's boot).
fn bus_comes_up_after_a_late_audio_server(daemon_first: bool) {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    if !PrivatePw::available() {
        println!("SKIP: no pipewire/wireplumber binaries for a private instance");
        return;
    }
    let root = new_root();
    let mut pw = PrivatePw::new(root.join("pw"));
    if daemon_first {
        pw.start_daemon();
    }
    let run = pw.run_dir();
    let spawned = Instant::now();
    let srv = Serve::spawn_env(
        root,
        &[
            "--ao",
            "pipewire",
            "--clock",
            "real",
            "--log-level",
            "debug",
        ],
        &[("PIPEWIRE_RUNTIME_DIR", run.as_path())],
        Some(serial),
    );
    let mut c = srv.client();
    let hello = c.ok("hello", json!({}));
    let hello_ms = spawned.elapsed().as_secs_f64() * 1000.0;
    println!("late audio server (daemon first: {daemon_first}): hello {hello_ms:.0} ms after spawn");
    assert!(
        hello_ms < 2000.0,
        "hello answered {hello_ms:.0} ms after spawn — serve waited on PipeWire: {hello}"
    );
    let bus = c.ok("probe", json!({"name": "bus"}));
    assert_eq!(bus["state"], "down", "{bus}");
    assert!(bus["reason"].as_str().is_some_and(|r| !r.is_empty()), "{bus}");
    assert_eq!(bus["connecting"], json!(true), "{bus}");
    assert_eq!(bus["meter"]["available"], json!(false), "{bus}");

    let id = create_src(
        &mut c,
        json!({"path": s(&ensure_clip("tr_red_10s", RED_10S)), "loop": true}),
    );
    show_all(&mut c, &id);
    if daemon_first {
        // mpv's own stream on the daemon isn't linked either until WirePlumber runs, so its
        // clock (the audio's) stands still: the first frame shows, playback waits for it.
        wait_for(Duration::from_secs(5), "the video ready", || {
            (get(&mut c, &format!("{id}.ready"))["result"]["value"] == json!(true)).then_some(())
        });
    } else {
        wait_playing(&mut c, &id, 0.3);
    }
    let png = srv.path("late-bus.png");
    wait_for(Duration::from_secs(3), "the video on screen", || {
        c.ok("capture", json!({"target": "out:VIRTUAL-1", "path": png}));
        let px = png_pixel(&png, 320, 180);
        (px[..3].iter().zip([255u8, 0, 0]).all(|(a, b)| a.abs_diff(b) <= 3)).then_some(())
    });
    let device = |c: &mut Client, id: &str| {
        let p = source_probe(c, id);
        (p["mpv_audio_device"].clone(), p["mpv_current_ao"].clone())
    };
    assert_eq!(device(&mut c, &id).0, json!("auto"), "plays on mpv's default meanwhile");

    let t_start = now_ms(&mut c);
    if daemon_first {
        pw.start_session_manager();
    } else {
        pw.start();
    }
    let up_at = Instant::now();
    wait_for(Duration::from_secs(20), "the bus up on its own", || {
        (c.ok("probe", json!({"name": "bus"}))["state"] == json!("up")).then_some(())
    });
    println!(
        "late audio server: bus up {:.0} ms after the start call returned",
        up_at.elapsed().as_secs_f64() * 1000.0
    );
    wait_for(Duration::from_secs(3), "re-routed to the bus", || {
        let d = device(&mut c, &id);
        (d.0 == json!("pipewire/liascape-player-bus") && d.1 == json!("pipewire")).then_some(())
    });
    let t = f64_of(&mut c, &format!("{id}.time_pos")).unwrap_or(0.0);
    wait_playing(&mut c, &id, t + 0.3);
    wait_for(Duration::from_secs(5), "the tone on the bus", || {
        let r = c.call(
            "probe",
            json!({"name": "meter.window", "args": {"last_ms": 200, "samples": false}}),
        );
        r["result"]["median_db"]
            .as_f64()
            .is_some_and(|db| db > -40.0)
            .then_some(())
    });
    let evs = c.ok("logs", json!({"kind_prefix": "audio.bus.", "limit": 1000}))["events"]
        .as_array()
        .unwrap()
        .clone();
    let kinds: Vec<&str> = evs.iter().map(|e| e["kind"].as_str().unwrap()).collect();
    println!("late audio server bus events: {kinds:?}");
    let up = evs
        .iter()
        .find(|e| e["kind"] == "audio.bus.up" && !e["generation"].is_null())
        .unwrap_or_else(|| panic!("no session audio.bus.up: {kinds:?}"));
    assert_eq!(up["reconnected"], json!(true), "{up}");
    assert!(up["generation"].as_u64().is_some_and(|g| g >= 1), "{up}");
    // The re-routed source ramps in on flowing audio (invariant #8).
    onset_after_flow(&mut c, &id, "pause", t_start);
}

#[test]
fn bus_comes_up_when_pipewire_starts_after_the_player() {
    bus_comes_up_after_a_late_audio_server(false);
}

#[test]
fn serve_answers_at_once_while_wireplumber_isnt_up_yet() {
    bus_comes_up_after_a_late_audio_server(true);
}

/// How long a test waits for `serve` to exit after `quit` before calling it stuck. A quit ends
/// with the final snapshot's fsync, which takes the disk's time (0.1–11.8 s measured under
/// heavy I/O; `LIASCAPE_PLAYER_TEST_SNAPSHOT_WRITE_MS` stands in for it): a bound on the quit
/// itself goes on [`quit_timeline`]'s own time.
const QUIT_EXIT_GUARD: Duration = Duration::from_secs(60);

/// A finished quit's own time in ms — `player.quitting` → `player.exit` minus the final
/// snapshot's write (its `snapshot_wait_ms`) — and every event from the quit on (ms after it);
/// infinite when either event is missing.
fn quit_timeline(srv: &Serve) -> (f64, Vec<String>) {
    let log = std::fs::read_to_string(srv.path("state/liascape/liascape-player/events.jsonl"))
        .unwrap_or_default();
    let evs: Vec<Value> = log
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    let at = |kind: &str| evs.iter().find(|e| e["kind"] == kind);
    let t0 = at("player.quitting").and_then(|e| e["t_mono_ms"].as_f64());
    let steps = evs
        .iter()
        .filter_map(|e| {
            let ms = e["t_mono_ms"].as_f64()? - t0?;
            (ms >= 0.0).then(|| format!("{ms:.0} {}", e["kind"].as_str().unwrap_or("?")))
        })
        .collect();
    let own = at("player.exit")
        .and_then(|e| Some(e["t_mono_ms"].as_f64()? - t0? - e["snapshot_wait_ms"].as_f64()?))
        .unwrap_or(f64::INFINITY);
    (own, steps)
}

/// A quit while the bus's first session still waits for a session manager to link its
/// loopback exits at once (the setup's waits end on the `Bus` drop), exit 0.
#[test]
fn quit_while_the_bus_waits_for_wireplumber_is_prompt() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    if !PrivatePw::available() {
        println!("SKIP: no pipewire/wireplumber binaries for a private instance");
        return;
    }
    let root = new_root();
    let mut pw = PrivatePw::new(root.join("pw"));
    pw.start_daemon();
    let run = pw.run_dir();
    let mut srv = Serve::spawn_env(
        root,
        &["--ao", "pipewire", "--clock", "real"],
        &[("PIPEWIRE_RUNTIME_DIR", run.as_path())],
        Some(serial),
    );
    let mut c = srv.client();
    let bus = c.ok("probe", json!({"name": "bus"}));
    assert_eq!(bus["state"], "down", "{bus}");
    assert!(
        bus["reason"].as_str().is_some_and(|r| r.contains("session manager")),
        "says what it waits for: {bus}"
    );
    let t = Instant::now();
    c.ok("quit", json!({}));
    let st = srv.wait_exit(QUIT_EXIT_GUARD);
    let took = t.elapsed();
    let (own, steps) = quit_timeline(&srv);
    println!("quit during the bus setup: exited in {took:?}, {own:.0} ms its own; {steps:?}");
    let st = st.unwrap_or_else(|| panic!("serve never exited after quit: {steps:?}"));
    assert!(st.success(), "{st}");
    assert!(
        own < 3000.0,
        "the quit took {own:.0} ms (its final snapshot's write aside): {steps:?}"
    );
}

/// PipeWire dying while the bus's session waits for a session manager to link its loopback (a
/// private PipeWire restarted under the player, or a boot's audio server crashing) ends that
/// session without crashing the player: the loopback module unloads itself on the core error, so
/// the session's way out must not destroy it again (it was a double free: SIGSEGV in
/// `pw_impl_module_destroy`).
#[test]
fn pipewire_dying_while_the_bus_waits_for_wireplumber_never_crashes() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    if !PrivatePw::available() {
        println!("SKIP: no pipewire/wireplumber binaries for a private instance");
        return;
    }
    let root = new_root();
    let mut pw = PrivatePw::new(root.join("pw"));
    pw.start_daemon();
    let run = pw.run_dir();
    let mut srv = Serve::spawn_env(
        root,
        &["--ao", "pipewire", "--clock", "real"],
        &[("PIPEWIRE_RUNTIME_DIR", run.as_path())],
        Some(serial),
    );
    let mut c = srv.client();
    let bus = c.ok("probe", json!({"name": "bus"}));
    assert!(
        bus["reason"]
            .as_str()
            .is_some_and(|r| r.contains("session manager")),
        "the session waits for a session manager: {bus}"
    );
    pw.kill();
    wait_for(Duration::from_secs(5), "the bus session ended", || {
        let evs = c.ok("logs", json!({"kind_prefix": "audio.bus.", "limit": 100}))["events"]
            .as_array()
            .unwrap()
            .clone();
        evs.iter()
            .any(|e| e["kind"] == "audio.bus.reconnecting")
            .then_some(())
    });
    std::thread::sleep(Duration::from_millis(300));
    let st = srv.child.as_mut().unwrap().try_wait().unwrap();
    assert!(
        st.is_none(),
        "the player died as PipeWire went away: {st:?}"
    );
    assert_eq!(c.ok("probe", json!({"name": "bus"}))["state"], "down");
}

/// `animate` on a broadcast alias that matches nothing is a broadcast
/// to nobody — `{targets: []}`, exactly like `set` — after the same schema check.
#[test]
fn m13_animate_and_set_agree_on_an_empty_wildcard() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let set = c.ok("set", json!({"path": "srcs:*.gain.mute", "value": -96.0}));
    assert_eq!(set["targets"], json!([]));
    let an = c.ok(
        "animate",
        json!({"path": "srcs:*.gain.mute", "to": -96.0, "duration_ms": 30}),
    );
    assert_eq!(an["targets"], json!([]), "{an}");
    let e = c.err(
        "animate",
        json!({"path": "srcs:*.path", "to": 1.0, "duration_ms": 30}),
    );
    assert_eq!(e["code"], "bad_type", "{e}");
    let e = c.err(
        "animate",
        json!({"path": "src999.gain.mute", "to": 0.0, "duration_ms": 30}),
    );
    assert_eq!(
        e["code"], "no_such_node",
        "a concrete id still has to exist: {e}"
    );
}

// ---------------------------------------------------------------- render worker

/// A real-clock server with extra environment for the child.
fn real_serve_env(extra: &[&str], env: &[(&str, &Path)]) -> Option<Serve> {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return None;
    }
    let mut args = vec!["--clock", "real"];
    args.extend_from_slice(extra);
    Some(Serve::spawn_env(new_root(), &args, env, Some(serial)))
}

fn source_probe(c: &mut Client, id: &str) -> Value {
    let p = c.ok("probe", json!({"name": "sources"}));
    p["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == json!(id))
        .cloned()
        .unwrap_or_else(|| panic!("{id} not hosted: {p}"))
}

/// `docs/player/modules/sources.md` § Render worker: `serve --render-worker on|off` (else
/// `LIASCAPE_PLAYER_RENDER_WORKER`) decides where a real-clock player's mpv sources render — the
/// flag wins over the environment —, a stepped player always renders on the loop (its
/// captures stay deterministic), and the `sources` probe says which (`render_mode`, the
/// per-source `render` stats, top-level `render_worker`). The picture is the same either way.
#[test]
fn render_worker_switch_picks_where_sources_render() {
    let red = s(&ensure_clip("tr_red_10s", RED_10S)).to_string();
    for (flag, want) in [("on", "worker"), ("off", "loop")] {
        let Some(srv) = real_serve(&["--render-worker", flag]) else {
            return;
        };
        let mut c = srv.client();
        let a = create_src(&mut c, json!({"path": red, "loop": true}));
        show_all(&mut c, &a);
        wait_playing(&mut c, &a, 0.3);
        let src = source_probe(&mut c, &a);
        let p = c.ok("probe", json!({"name": "sources"}));
        println!(
            "render worker {flag}: {} / {}",
            src["render"], p["render_worker"]
        );
        assert_eq!(src["render_mode"], json!(want), "{src}");
        if want == "worker" {
            assert!(src["render"]["adopted"].as_u64().unwrap() > 3, "{src}");
            assert!(p["render_worker"]["renders"].as_u64().unwrap() > 3, "{p}");
            assert_eq!(p["render_worker"]["slots"], json!(1), "{p}");
        } else {
            assert!(src["render"].is_null(), "{src}");
            assert!(p["render_worker"].is_null(), "{p}");
        }
        let png = srv.path("out.png");
        c.ok("capture", json!({"target": "out:VIRTUAL-1", "path": png}));
        near(png_pixel(&png, 320, 180), [255, 0, 0], 3, "red on screen");
    }
    let Some(srv) = Serve::start_with(&["--render-worker", "on"]) else {
        return;
    };
    let mut c = srv.client();
    let a = create_src(&mut c, json!({"path": red, "loop": true}));
    show_all(&mut c, &a);
    let r = c.call("step", json!({"ms": 100}));
    if r["ok"] != json!(true) {
        // Seen once in ~10 runs (never in 60 loops of the same sequence): the first step's
        // seek reply not in within 2 s — stepped mode, which never uses the worker. Keep the
        // whole story for when it recurs.
        let logs = c.ok("logs", json!({"limit": 200}));
        let probe = c.ok("probe", json!({"name": "sources"}));
        panic!("stepped: step failed: {r}\nsources: {probe}\nlogs: {logs}");
    }
    let src = source_probe(&mut c, &a);
    let p = c.ok("probe", json!({"name": "sources"}));
    assert_eq!(src["render_mode"], json!("loop"), "stepped: {src}");
    assert!(p["render_worker"].is_null(), "stepped: {p}");
}

/// Both Flash clips' length in frames.
const FLASH_FRAMES: u32 = 56;
const FLASH_A: ClipSpec = ClipSpec::Flash {
    w: 128,
    h: 72,
    fps: 30,
    frames: FLASH_FRAMES,
};
const FLASH_B: ClipSpec = ClipSpec::Flash {
    w: 192,
    h: 108,
    fps: 24,
    frames: FLASH_FRAMES,
};

/// A captured PNG's Flash frame index if the picture is ONE frame (every pixel within ±3 of
/// the first, on the ladder), else why not.
fn flash_frame(path: &Path) -> Result<u32, String> {
    let dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()));
    let mut rd = dec.read_info().unwrap();
    let mut buf = vec![0; rd.output_buffer_size().unwrap()];
    let info = rd.next_frame(&mut buf).unwrap();
    let px = |i: usize| [buf[i], buf[i + 1], buf[i + 2], buf[i + 3]];
    let first = px(0);
    let n = common::flash_index(first).ok_or_else(|| format!("off the ladder: {first:?}"))?;
    for i in (0..info.buffer_size()).step_by(4) {
        let p = px(i);
        if (0..3).any(|k| p[k].abs_diff(first[k]) > 3) {
            let (x, y) = ((i / 4) as u32 % info.width, (i / 4) as u32 / info.width);
            return Err(format!("not uniform: {first:?} at 0,0 vs {p:?} at {x},{y}"));
        }
    }
    Ok(n)
}

/// How many different Flash frames before the last one target `i` showed, over every pass
/// (each pass a fresh pair played from frame 0).
fn distinct_playing(passes: &[([String; 3], Vec<Vec<u32>>)], i: usize) -> usize {
    passes
        .iter()
        .map(|(_, s)| {
            let mut d: Vec<u32> = s[i]
                .iter()
                .copied()
                .filter(|&n| n < FLASH_FRAMES - 1)
                .collect();
            d.sort_unstable();
            d.dedup();
            d.len()
        })
        .sum()
}

/// The loop never samples a frame the render worker hasn't finished. Two Flash clips
/// (every frame one uniform grey, a level per frame) at two sizes play on the two outputs,
/// one under speed jitter, while the test captures both sources and an output back to back:
/// every capture must be ONE frame (a partial frame isn't uniform), on the ladder (an
/// uninitialised texture isn't) and never older than the one before it on that target (a
/// stale, recycled texture is). Runs twice: as is, and with the worker's `slow-flush` test
/// fault — every frame stays unfinished on the GPU for 30 ms, so only the fences keep it out
/// of sight. RED: `LIASCAPE_PLAYER_TEST_RENDER_WORKER_FAULT=publish-early` (each target handed to the
/// loop before the worker renders into it). `no-fence` (frames published unfenced, before
/// their flush) stays GREEN on NVIDIA 595: the driver serializes shared-texture access itself.
/// Each case also with `hwdec: auto` — zero-copy through the worker's GL interop
/// (`docs/player/modules/sources.md` § Hardware decoding: CUDA writes mpv's textures, the lane renders them into ours, the fence
/// covers both) — the two sources on two lanes.
#[test]
fn render_worker_never_composes_a_torn_frame() {
    let a_clip = s(&ensure_clip("flash_128x72_30", FLASH_A)).to_string();
    let b_clip = s(&ensure_clip("flash_192x108_24", FLASH_B)).to_string();
    let inherited = std::env::var("LIASCAPE_PLAYER_TEST_RENDER_WORKER_FAULT").unwrap_or_default();
    for (extra, hw) in [
        ("", ""),
        ("slow-flush", ""),
        ("", "auto"),
        ("slow-flush", "auto"),
    ] {
        let fault: Vec<&str> = [inherited.as_str(), extra]
            .into_iter()
            .filter(|f| !f.is_empty())
            .collect();
        let fault = fault.join(",");
        let Some(srv) = real_serve_env(
            &["--render-worker", "on"],
            &[("LIASCAPE_PLAYER_TEST_RENDER_WORKER_FAULT", Path::new(&fault))],
        ) else {
            return;
        };
        let mut c = srv.client();
        // The clips run ~2 s; a loaded machine captures only a few times in that (a debug-build
        // PNG encode per capture; seen 2–11 rounds under 40 busy loops) and mpv drops frames
        // there, too few to tell playback from a held frame. So the test plays them as often as
        // it takes — each pass a fresh pair from frame 0 to both clips' end (`source.ended`;
        // the last frame shown may be a dropped one's predecessor) — until every target showed
        // MIN_DISTINCT different frames before the last. A fast machine gets them in one pass.
        const MIN_DISTINCT: usize = 8;
        let last = FLASH_FRAMES - 1;
        let speeds = [1.4, 0.6, 1.0, 1.25, 0.8, 1.5, 0.7];
        // per pass: the targets' names and what each capture showed
        let mut passes: Vec<([String; 3], Vec<Vec<u32>>)> = Vec::new();
        let mut bad = Vec::new();
        let mut k = 0usize;
        let mut old: Option<(String, String)> = None;
        let t_all = Instant::now();
        loop {
            let a = create_src(&mut c, json!({"path": a_clip, "paused": true, "hwdec": hw}));
            let b = create_src(&mut c, json!({"path": b_clip, "paused": true, "hwdec": hw}));
            c.ok(
                "set",
                json!({"path": "lay:VIRTUAL-1:main.content", "value": a}),
            );
            c.ok(
                "set",
                json!({"path": "lay:VIRTUAL-2:main.content", "value": b}),
            );
            if let Some((pa, pb)) = old.take() {
                c.ok_batch(&[
                    ("destroy", json!({ "id": pa })),
                    ("destroy", json!({ "id": pb })),
                ]);
            }
            wait_for(Duration::from_secs(10), "both ready", || {
                let st = c.ok("state", json!({}));
                (st["graph"][&a]["ready"] == json!(true) && st["graph"][&b]["ready"] == json!(true))
                    .then_some(())
            });
            c.ok_batch(&[
                (
                    "set",
                    json!({"path": format!("{a}.paused"), "value": false}),
                ),
                (
                    "set",
                    json!({"path": format!("{b}.paused"), "value": false}),
                ),
            ]);
            // The output composes on its own frame clock: right after the unpause it may not
            // have composed B yet (a black capture, nothing torn — or, from the second pass,
            // the previous B held on its last frame). Wait for this B's first composed frame.
            wait_for(Duration::from_secs(5), "the output's first frame", || {
                let png = srv.path("cap-first.png");
                c.ok("capture", json!({"target": "out:VIRTUAL-2", "path": png}));
                flash_frame(&png).ok().filter(|&n| n < last)
            });
            let targets = [a.clone(), b.clone(), "out:VIRTUAL-2".to_string()];
            let mut seen: Vec<Vec<u32>> = vec![Vec::new(); targets.len()];
            // until both clips ended — and one capture round after (bounded against a clip that
            // never ends)
            let ended = |c: &mut Client| {
                let evs = c.ok("logs", json!({"kind_prefix": "source.ended", "limit": 100}));
                let evs = evs["events"].as_array().cloned().unwrap_or_default();
                [&a, &b]
                    .iter()
                    .all(|id| evs.iter().any(|e| e["id"] == json!(id)))
            };
            let t = Instant::now();
            let mut done = false;
            while !done {
                done = ended(&mut c);
                if t.elapsed() > Duration::from_secs(30) {
                    let logs = c.ok("logs", json!({"limit": 300}));
                    panic!(
                        "[{fault} hwdec={hw}] the clips never ended: {seen:?}\n\
                         a: {}\nb: {}\nlogs: {logs}",
                        source_probe(&mut c, &a),
                        source_probe(&mut c, &b)
                    );
                }
                if k.is_multiple_of(6) {
                    let v = speeds[(k / 6) % speeds.len()];
                    c.ok("set", json!({"path": format!("{b}.speed"), "value": v}));
                }
                for (i, target) in targets.iter().enumerate() {
                    // The output (320×180, a debug-build PNG encode per capture) every 3rd round.
                    if i == 2 && !k.is_multiple_of(3) {
                        continue;
                    }
                    let png = srv.path(&format!("cap-{i}.png"));
                    c.ok("capture", json!({"target": target, "path": png}));
                    match flash_frame(&png) {
                        Ok(n) => {
                            if let Some(&prev) = seen[i].last()
                                && n < prev
                            {
                                bad.push(format!("{target} #{k}: frame {n} after {prev}"));
                            }
                            seen[i].push(n);
                        }
                        Err(e) => bad.push(format!("{target} #{k}: {e}")),
                    }
                }
                k += 1;
            }
            let p = c.ok("probe", json!({"name": "sources"}));
            println!(
                "torn-frame [{fault} hwdec={hw}] pass {}: {:?}; worker {}; a {}; b {}",
                passes.len() + 1,
                seen.iter().map(Vec::len).collect::<Vec<_>>(),
                p["render_worker"],
                source_probe(&mut c, &a)["render"],
                source_probe(&mut c, &b)["render"],
            );
            if passes.is_empty() {
                let decoders =
                    [&a, &b].map(|id| source_probe(&mut c, id)["mpv_hwdec_current"].clone());
                println!("torn-frame [{fault} hwdec={hw}]: decoders {decoders:?}");
            }
            passes.push((targets, seen));
            old = Some((a, b));
            if (0..3).all(|i| distinct_playing(&passes, i) >= MIN_DISTINCT) || !bad.is_empty() {
                break;
            }
            // The captures follow the playback (not one frame held throughout): a picture that
            // never moves never gets there.
            assert!(
                t_all.elapsed() < Duration::from_secs(150),
                "[{fault} hwdec={hw}] fewer than {MIN_DISTINCT} different frames per target in \
                 {} passes: {:?}",
                passes.len(),
                passes.iter().map(|(_, s)| s).collect::<Vec<_>>()
            );
        }
        let total: usize = passes
            .iter()
            .map(|(_, s)| s.iter().map(Vec::len).sum::<usize>())
            .sum();
        println!(
            "torn-frame [{fault} hwdec={hw}]: {k} rounds in {} pass(es), {:.1} s",
            passes.len(),
            t_all.elapsed().as_secs_f64()
        );
        assert!(
            bad.is_empty(),
            "[{fault} hwdec={hw}] {} bad captures of {}: {:#?}",
            bad.len(),
            total + bad.len(),
            &bad[..bad.len().min(20)]
        );
        println!(
            "torn-frame [{fault} hwdec={hw}]: different frames before the last {:?}",
            (0..3)
                .map(|i| distinct_playing(&passes, i))
                .collect::<Vec<_>>()
        );
    }
}

/// With the render worker on, a switch costs the loop about a frame. The render
/// context's creation and its first render (shader compile, scaler LUTs, FBO setup) — 6–20 ms
/// on the loop before, the bulk of `i5_switch_loop_busy`'s per-switch busy — run on the
/// worker; the loop only adopts finished textures. Same 10 switches as I5. `LIASCAPE_RW_SWITCH=off`
/// runs it with the worker off (the A/B and the RED run).
#[test]
fn render_worker_switch_keeps_the_loop_free() {
    let flag = std::env::var("LIASCAPE_RW_SWITCH").unwrap_or_else(|_| "on".into());
    let Some(srv) = real_serve(&["--render-worker", &flag]) else {
        return;
    };
    let mut c = srv.client();
    let (busy, open) = switch_loop_busy(&mut c);
    let warm = sorted(&busy[1..]);
    let (median, worst) = (warm[warm.len() / 2], warm[warm.len() - 1]);
    println!("render worker {flag}: per-switch max_busy_ms {busy:.1?}");
    println!("render worker {flag}: per-switch max_open_ms {open:.1?}");
    println!("render worker {flag}: warm median {median:.1}, worst {worst:.1}");
    let p = c.ok("probe", json!({"name": "sources"}));
    println!("render worker {flag}: {}", p["render_worker"]);
    assert!(
        median < 8.0,
        "a warm switch blocks the loop for {median:.1} ms (median): {busy:?}"
    );
}

/// Quit stays bounded and clean with the worker on, with sources playing, being
/// opened (a burst of creates, cores still attaching) and torn down at once: exit 0 well
/// within the bounds, the worker frees every render context (`render_worker.stopped {left:
/// 0}`) and no `mpv.reaper_stragglers`.
#[test]
fn render_worker_quit_is_bounded() {
    let Some(mut srv) = real_serve(&["--render-worker", "on"]) else {
        return;
    };
    let mut c = srv.client();
    let red = s(&ensure_clip("tr_red_10s", RED_10S)).to_string();
    let blue = s(&ensure_clip("tr_blue_10s", BLUE_10S)).to_string();
    let a = create_src(&mut c, json!({"path": red, "loop": true}));
    let b = create_src(&mut c, json!({"path": blue, "loop": true}));
    c.ok(
        "set",
        json!({"path": "lay:VIRTUAL-1:main.content", "value": a}),
    );
    c.ok(
        "set",
        json!({"path": "lay:VIRTUAL-2:main.content", "value": b}),
    );
    wait_playing(&mut c, &a, 0.3);
    wait_playing(&mut c, &b, 0.3);
    let mut reqs: Vec<(&str, Value)> = (0..6)
        .map(|i| {
            let path = if i % 2 == 0 { &red } else { &blue };
            (
                "create",
                json!({"kind": "source", "props": {"path": path, "loop": true}}),
            )
        })
        .collect();
    reqs.push(("destroy", json!({ "id": b })));
    c.ok_batch(&reqs);
    std::thread::sleep(Duration::from_millis(15));
    let t = Instant::now();
    c.ok("quit", json!({}));
    let st = srv.wait_exit(QUIT_EXIT_GUARD);
    let took = t.elapsed();
    let (own, steps) = quit_timeline(&srv);
    println!("render worker quit: exit after {took:?}, {own:.0} ms its own; {steps:?}");
    let st = st.unwrap_or_else(|| panic!("quit with the worker on must exit: {steps:?}"));
    assert!(st.success(), "{st}");
    assert!(
        own < 3000.0,
        "quit took {own:.0} ms (its final snapshot's write aside): {steps:?}"
    );
    let log = std::fs::read_to_string(srv.path("state/liascape/liascape-player/events.jsonl")).unwrap();
    let stopped: Vec<&str> = log
        .lines()
        .filter(|l| l.contains("render_worker.stopped"))
        .collect();
    println!("{stopped:?}");
    assert_eq!(stopped.len(), 1, "{stopped:?}");
    let v: Value = serde_json::from_str(stopped[0]).unwrap();
    assert_eq!(v["left"], json!(0), "{v}");
    assert!(
        !log.contains("mpv.reaper_stragglers"),
        "straggler at quit: {}",
        log.lines()
            .filter(|l| l.contains("stragglers"))
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// A render worker that can't start (its shared context fails — test fault
/// `no-context`: the `lia-render` thread reports a failed start after creating it) never takes
/// the player down: `render_worker.unavailable` is logged, every mpv source renders on the
/// loop (`render_mode: loop`, no `render_worker` in the probe) and the picture is right.
#[test]
fn render_worker_unavailable_falls_back_to_the_loop() {
    let Some(srv) = real_serve_env(
        &["--render-worker", "on"],
        &[(
            "LIASCAPE_PLAYER_TEST_RENDER_WORKER_FAULT",
            Path::new("no-context"),
        )],
    ) else {
        return;
    };
    let mut c = srv.client();
    let red = s(&ensure_clip("tr_red_10s", RED_10S)).to_string();
    let a = create_src(&mut c, json!({"path": red, "loop": true}));
    show_all(&mut c, &a);
    wait_playing(&mut c, &a, 0.3);
    let src = source_probe(&mut c, &a);
    let p = c.ok("probe", json!({"name": "sources"}));
    assert_eq!(src["render_mode"], json!("loop"), "{src}");
    assert!(p["render_worker"].is_null(), "{p}");
    let logs = c.ok("logs", json!({"kind_prefix": "render_worker."}));
    let kinds: Vec<&str> = logs["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["kind"].as_str())
        .collect();
    assert!(kinds.contains(&"render_worker.unavailable"), "{logs}");
    assert!(!kinds.contains(&"render_worker.started"), "{logs}");
    let png = srv.path("out.png");
    c.ok("capture", json!({"target": "out:VIRTUAL-1", "path": png}));
    near(png_pixel(&png, 320, 180), [255, 0, 0], 3, "red on screen");
}

/// A switch's B is Ready as soon as mpv has its first frame: that frame is rendered at a stand-in size
/// before mpv tells the size (`docs/player/modules/sources.md` § The first frame before its size), and
/// the size comes with the restart that render unblocks — while the render is still on the GPU, so the
/// render worker's pass that the size woke skips the slot, and only a later wake (mpv's next frame,
/// the 100 ms idle backstop) rendered it at its size. A skipped slot now makes the worker pass again
/// once its frame is out. Measured as the player's own `transition.scheduled` → B's `source.ready`
/// (median of 4 switches, the `slow-idle` fault keeping the backstop out of it): ~70 ms here, ~290 ms
/// with the redraw left to a later wake, 250+ ms with no stand-in render (mpv's 200 ms flip timeout).
#[test]
fn a_switchs_b_readies_as_soon_as_mpv_has_its_first_frame() {
    let clips = [
        s(&ensure_clip("solid_red_3s", RED_3S)).to_string(),
        s(&ensure_clip("solid_blue_3s", BLUE_3S)).to_string(),
    ];
    let Some(srv) = real_serve_env(
        &["--render-worker", "on"],
        &[("LIASCAPE_PLAYER_TEST_RENDER_WORKER_FAULT", Path::new("slow-idle"))],
    ) else {
        return;
    };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["transition.", "source.ready"]}));
    let mut seen: Vec<Value> = Vec::new();
    let mut waits = Vec::new();
    for round in 0..4 {
        let r = c.ok(
            "transition",
            json!({"outputs": "out:*", "align": "now", "effect_id": null,
                   "to": {"path": clips[round % 2], "kind": "video", "loop": true, "hwdec": "no"}}),
        );
        let corr = r["corr"].as_str().expect("transition → {corr}").to_string();
        wait_for(Duration::from_secs(5), "the switch's handoff", || {
            seen.extend(c.drain_events());
            seen.iter()
                .any(|e| e["event"] == "transition.handoff" && e["corr"] == json!(corr))
                .then_some(())
        });
        let sch = seen
            .iter()
            .find(|e| e["event"] == "transition.scheduled" && e["corr"] == json!(corr))
            .unwrap_or_else(|| panic!("no transition.scheduled for {corr}: {seen:?}"));
        let b = sch["to"].clone();
        let ready = seen
            .iter()
            .find(|e| e["event"] == "source.ready" && e["id"] == b)
            .unwrap_or_else(|| panic!("no source.ready for B {b}: {seen:?}"));
        let ms = |e: &Value| e["t_mono_ms"].as_f64().unwrap_or_else(|| panic!("no t_mono_ms: {e}"));
        waits.push(ms(ready) - ms(sch));
    }
    eprintln!("scheduled → B Ready, ms: {waits:?}");
    let mut sorted = waits.clone();
    sorted.sort_by(f64::total_cmp);
    let median = (sorted[1] + sorted[2]) / 2.0;
    assert!(
        median < 150.0,
        "B became Ready {median:.0} ms (median) after its switch was scheduled: {waits:?}"
    );
}

/// The render worker dying (a panic on `lia-render` — test fault `panic`, at its first
/// render) is a runtime failure like a lost compositor, never a silent freeze: before, the
/// thread just ended — every picture froze on its last frame, each new open waited out the 3 s
/// attach timeout, freed cores leaked — and the player kept serving. Now the loop sees it
/// (`render_worker.died {reason}`), silences + tears down like `loop.failed` and exits
/// `EXIT_RUNTIME` (3) — the supervisor restarts it with `--restore` — also when a leaked core
/// makes it leave through `_exit` (exit 0 there would end supervision).
#[test]
fn render_worker_death_fails_the_player() {
    let Some(mut srv) = real_serve_env(
        &["--render-worker", "on"],
        &[("LIASCAPE_PLAYER_TEST_RENDER_WORKER_FAULT", Path::new("panic"))],
    ) else {
        return;
    };
    let mut c = srv.client();
    let red = s(&ensure_clip("tr_red_10s", RED_10S)).to_string();
    let a = create_src(&mut c, json!({"path": red, "loop": true}));
    show_all(&mut c, &a);
    let st = srv
        .wait_exit(Duration::from_secs(8))
        .expect("a dead render worker must fail the player");
    assert_eq!(st.code(), Some(3), "{st}: {}", srv.stderr());
    let log = std::fs::read_to_string(srv.path("state/liascape/liascape-player/events.jsonl")).unwrap();
    let died: Vec<&str> = log
        .lines()
        .filter(|l| l.contains("\"render_worker.died\""))
        .collect();
    assert_eq!(died.len(), 1, "{log}");
    assert!(died[0].contains("test fault"), "{}", died[0]);
    assert!(
        log.lines().any(|l| l.contains("\"loop.failed\"")),
        "no loop.failed: {log}"
    );
    // Its core was leaked (no worker left to free its render context): the `_exit` path.
    assert!(
        log.lines().any(|l| l.contains("\"mpv.reaper_stragglers\"")),
        "the leaked core isn't a straggler: {log}"
    );
    assert!(
        !srv.path("run/liascape/liascape-player.sock").exists(),
        "socket left behind"
    );
}

// ------------------------------------------------- render worker A/B (measurement)

const BENCH_1080P30: ClipSpec = ClipSpec::TestSrc {
    w: 1920,
    h: 1080,
    fps: 30,
    secs: 10,
};
const BENCH_4K60: ClipSpec = ClipSpec::TestSrc {
    w: 3840,
    h: 2160,
    fps: 60,
    secs: 6,
};
const BENCH_1080P120: ClipSpec = ClipSpec::TestSrc {
    w: 1920,
    h: 1080,
    fps: 120,
    secs: 6,
};

/// Per thread of `pid`: (comm, utime + stime in clock ticks).
fn thread_ticks(pid: u32) -> std::collections::BTreeMap<u32, (String, u64)> {
    let mut out = std::collections::BTreeMap::new();
    let Ok(rd) = std::fs::read_dir(format!("/proc/{pid}/task")) else {
        return out;
    };
    for e in rd.flatten() {
        let Ok(tid) = e.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let Ok(stat) = std::fs::read_to_string(e.path().join("stat")) else {
            continue;
        };
        let (Some(l), Some(r)) = (stat.find('('), stat.rfind(')')) else {
            continue;
        };
        let comm = stat[l + 1..r].to_string();
        let f: Vec<&str> = stat[r + 2..].split_whitespace().collect();
        let ticks = f[11].parse::<u64>().unwrap_or(0) + f[12].parse::<u64>().unwrap_or(0);
        out.insert(tid, (comm, ticks));
    }
    out
}

/// CPU over `secs` as % of one core: (the loop thread, `lia-render`, the whole process).
fn cpu_split(pid: u32, secs: f64) -> (f64, f64, f64) {
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64;
    let a = thread_ticks(pid);
    std::thread::sleep(Duration::from_secs_f64(secs));
    let b = thread_ticks(pid);
    let (mut main, mut render, mut total) = (0u64, 0u64, 0u64);
    for (tid, (comm, t1)) in &b {
        let t0 = a.get(tid).map_or(0, |(_, t)| *t);
        let d = t1.saturating_sub(t0);
        total += d;
        if *tid == pid {
            main += d;
        } else if comm == "lia-render" {
            render += d;
        }
    }
    let pct = |t: u64| t as f64 / hz / secs * 100.0;
    (pct(main), pct(render), pct(total))
}

/// The `frames` probe's first output, `all` window (reset after reading).
fn frames_all(c: &mut Client) -> Value {
    let f = c.ok("probe", json!({"name": "frames", "args": {"reset": true}}));
    f["outputs"][0]["all"].clone()
}

/// A measurement (not a check — `cargo test --release --test api -- --ignored
/// bench_render_worker_ab --nocapture`; rounds `LIASCAPE_BENCH_ROUNDS`, default 3): the render
/// worker off vs on, interleaved (off/on, then on/off, …), each run on a fresh server.
/// Prints one `BENCH {json}` line per run:
/// - `switch`: the I5 switch loop (`switch_loop_busy`, 640×360 + 320×180): per-switch
///   `max_busy_ms` (warm median, worst), `max_open_ms` (worst);
/// - `cpu`: steady state on two 1920×1080@60 outputs, % of one core for the loop thread,
///   `lia-render` and the process — a 1080p30 clip (`hwdec` no) and a 4K60 one (`nvdec-copy`);
/// - `pace`: one 1920×1080@240 output, `--redraw-policy content`, a 1080p120 clip at 2× (240
///   fps content), then 2× ± 0.05 every 90 ms, then a random 1.6–2.4× every 90 ms (192–288
///   fps: every content interval < 1.5 refresh periods, so each `missed` is a hitch, never a
///   slow frame rate): the `frames` probe's `all` window per 2 s (`missed` = intervals > 1.5
///   refresh periods, `fps`, p95, max) and the loop's `max_busy_ms`.
///
/// `LIASCAPE_BENCH_ONLY=switch,cpu,pace` runs a subset.
#[test]
#[ignore]
fn bench_render_worker_ab() {
    let rounds: usize = std::env::var("LIASCAPE_BENCH_ROUNDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3);
    let c1080 = s(&ensure_clip("bench_testsrc_1080p30", BENCH_1080P30)).to_string();
    let c4k = s(&ensure_clip("bench_testsrc_4k60", BENCH_4K60)).to_string();
    let c120 = s(&ensure_clip("bench_testsrc_1080p120", BENCH_1080P120)).to_string();
    for round in 0..rounds {
        let order = if round % 2 == 0 {
            ["off", "on"]
        } else {
            ["on", "off"]
        };
        let only = std::env::var("LIASCAPE_BENCH_ONLY").unwrap_or_default();
        let run = |k: &str| only.is_empty() || only.split(',').any(|o| o == k);
        for mode in order {
            // 1. Switch cost.
            if run("switch") {
                let Some(srv) = real_serve(&["--render-worker", mode]) else {
                    return;
                };
                let mut c = srv.client();
                let (busy, open) = switch_loop_busy(&mut c);
                let warm = sorted(&busy[1..]);
                println!(
                    "BENCH {}",
                    json!({"round": round, "mode": mode, "kind": "switch",
                       "busy": busy, "open": open,
                       "warm_median": warm[warm.len() / 2], "warm_worst": warm[warm.len() - 1],
                       "open_worst": sorted(&open)[open.len() - 1]})
                );
                drop(c);
                drop(srv);
            }

            // 2. Steady-state CPU.
            if run("cpu") {
                let Some(srv) = real_serve(&[
                    "--render-worker",
                    mode,
                    "--outputs",
                    "1920x1080@60,1920x1080@60",
                ]) else {
                    return;
                };
                let pid = srv.child.as_ref().unwrap().id();
                let mut c = srv.client();
                for (name, clip, hwdec) in [("1080p30", &c1080, ""), ("4k60", &c4k, "nvdec-copy")] {
                    let r = c.ok(
                        "transition",
                        json!({"outputs": "out:*",
                           "to": {"path": clip, "loop": true, "hwdec": hwdec}}),
                    );
                    let b = r["to"].as_str().unwrap().to_string();
                    wait_playing(&mut c, &b, 0.5);
                    std::thread::sleep(Duration::from_millis(1500));
                    c.ok("probe", json!({"name": "loop", "args": {"reset": true}}));
                    let (main, render, total) = cpu_split(pid, 6.0);
                    let lp = c.ok("probe", json!({"name": "loop"}));
                    let src = source_probe(&mut c, &b);
                    println!(
                        "BENCH {}",
                        json!({"round": round, "mode": mode, "kind": "cpu", "clip": name,
                           "loop_pct": main, "render_pct": render, "total_pct": total,
                           "max_busy_ms": lp["max_busy_ms"], "render": src["render"],
                           "hwdec_current": src["mpv_hwdec_current"]})
                    );
                }
                drop(c);
                drop(srv);
            }

            // 3. Pacing with high-fps content under speed jitter.
            if !run("pace") {
                continue;
            }
            let Some(srv) = real_serve(&[
                "--render-worker",
                mode,
                "--outputs",
                "1920x1080@240",
                "--redraw-policy",
                "content",
            ]) else {
                return;
            };
            let mut c = srv.client();
            let a = create_src(&mut c, json!({"path": c120, "loop": true, "speed": 2.0}));
            show_all(&mut c, &a);
            wait_playing(&mut c, &a, 0.5);
            std::thread::sleep(Duration::from_millis(1000));
            let speed_path = format!("{a}.speed");
            let mut seed = 0x9e37_79b9_u32.wrapping_add(round as u32);
            let mut rnd = move || {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                seed as f64 / u32::MAX as f64
            };
            for phase in ["steady2x", "jitter2x", "random"] {
                let _ = frames_all(&mut c);
                c.ok("probe", json!({"name": "loop", "args": {"reset": true}}));
                let mut windows = Vec::new();
                for _ in 0..3 {
                    let t = Instant::now();
                    let mut k = 0u32;
                    while t.elapsed() < Duration::from_secs(2) {
                        let v = match phase {
                            "steady2x" => None,
                            "jitter2x" => Some(if k.is_multiple_of(2) { 2.05 } else { 1.95 }),
                            _ => Some(1.6 + 0.8 * rnd()),
                        };
                        if let Some(v) = v {
                            c.ok("set", json!({"path": speed_path, "value": v}));
                        }
                        k += 1;
                        std::thread::sleep(Duration::from_millis(90));
                    }
                    windows.push(frames_all(&mut c));
                }
                let lp = c.ok("probe", json!({"name": "loop"}));
                let missed: Vec<u64> = windows
                    .iter()
                    .map(|w| w["missed"].as_u64().unwrap_or(0))
                    .collect();
                println!(
                    "BENCH {}",
                    json!({"round": round, "mode": mode, "kind": "pace", "phase": phase,
                           "missed_per_2s": missed,
                           "missed_per_s": missed.iter().sum::<u64>() as f64 / 6.0,
                           "fps": windows.iter().map(|w| w["fps"].clone()).collect::<Vec<_>>(),
                           "p95_ms": windows.iter().map(|w| w["p95_ms"].clone()).collect::<Vec<_>>(),
                           "max_ms": windows.iter().map(|w| w["max_ms"].clone()).collect::<Vec<_>>(),
                           "max_busy_ms": lp["max_busy_ms"]})
                );
                if phase != "random" {
                    c.ok("set", json!({"path": speed_path, "value": 2.0}));
                }
            }
        }
    }
}

/// The videos the server `pid` decodes behind a queue: mpv's own thread for each (`dec/video`,
/// filters/f_decoder_wrapper.c), whatever its options read.
fn decoder_threads(pid: u32) -> usize {
    thread_ticks(pid).values().filter(|(comm, _)| comm == "dec/video").count()
}

/// A measurement (not a check — `cargo test --release --test api -- --ignored bench_wrap_hold --nocapture`): whether a
/// fast loop's picture holds at its wraps (`sources::ahead`), and what the frames decoded ahead cost. One 1080p120 clip,
/// two, and one on both of two 1920×1080@240 outputs, for each way to decode (software, copied from the GPU,
/// zero-copy), each on a fresh server. `LIASCAPE_BENCH_ROUNDS`, default 1; `LIASCAPE_BENCH_SPEED`, default 2;
/// `LIASCAPE_BENCH_CLIP` `1080p120`, `b-frames` (the same with B-frames) or `4k60`; `LIASCAPE_BENCH_DECODING` one way
/// to decode. One `BENCH {json}` line per run:
/// - `asked`, `decoder` (mpv's `hwdec-current`), `interop` (`cuda` = NVIDIA, `vaapi` = Intel / AMD), `ahead` (the frames
///   asked of the decoder's queue) and `queues` (those mpv runs);
/// - `wraps` seen, and `wrap` / `between`: over ~0.5 s windows of the first output (of two sharing the source, the worse
///   one) with and without a wrap in them, how many windows, the missed refreshes in all and per window, the longest
///   interval. A hold at the wraps is `wrap` above `between`;
/// - `vram_mib` and `rss_mib`: the player process's video memory and its ordinary one, the medians of a sample per
///   window.
#[test]
#[ignore]
fn bench_wrap_hold() {
    let env = |k: &str, or: &str| std::env::var(k).unwrap_or_else(|_| or.into());
    let rounds: usize = env("LIASCAPE_BENCH_ROUNDS", "1").parse().expect("rounds");
    let speed: f64 = env("LIASCAPE_BENCH_SPEED", "2").parse().expect("a speed");
    let only = env("LIASCAPE_BENCH_DECODING", "");
    let clip = match env("LIASCAPE_BENCH_CLIP", "1080p120").as_str() {
        "4k60" => ensure_clip("bench_testsrc_4k60", BENCH_4K60),
        "b-frames" => ensure_clip("bench_bframes_1080p120", ClipSpec::BFrames { w: 1920, h: 1080, fps: 120, secs: 6 }),
        _ => ensure_clip("bench_testsrc_1080p120", BENCH_1080P120),
    };
    let mut gpu = liascape_player::vram::probe_from_env();
    let modes = [("software", "no"), ("copy", "auto-copy"), ("zero-copy", "auto")];
    let cases = (0..rounds)
        .flat_map(|round| modes.into_iter().filter(|m| only.is_empty() || only == m.0).map(move |m| (round, m)))
        .flat_map(|(round, m)| [(1, 1), (2, 2), (1, 2)].map(|n| (round, m, n)));
    for (round, (how, hwdec), (videos, outputs)) in cases {
        let args = ["--render-worker", "on", "--outputs", "1920x1080@240,1920x1080@240", "--redraw-policy", "content"];
        let Some(srv) = real_serve_env(&args, &[]) else { return };
        let pid = srv.child.as_ref().unwrap().id();
        let mut c = srv.client();
        let mut ids = Vec::new();
        for out in ["VIRTUAL-1", "VIRTUAL-2"].iter().take(videos) {
            let id = create_src(&mut c, json!({"path": s(&clip), "loop": true, "speed": speed, "hwdec": hwdec}));
            c.ok("set", json!({"path": format!("lay:{out}:main.content"), "value": id}));
            wait_playing(&mut c, &id, 0.5);
            ids.push(id);
        }
        let shared = outputs > videos;
        if shared {
            c.ok("set", json!({"path": "lay:VIRTUAL-2:main.content", "value": ids[0]}));
        }
        std::thread::sleep(Duration::from_secs(1));
        // Per kind of window: (windows, missed, longest ms).
        let (mut wrap, mut between) = ((0u32, 0u64, 0f64), (0u32, 0u64, 0f64));
        let (mut vram, mut rss, mut wraps) = (Vec::new(), Vec::new(), 0u32);
        let pos = format!("{}.time_pos", ids[0]);
        let _ = frames_all(&mut c);
        let mut from = f64_of(&mut c, &pos).unwrap_or(0.0);
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_millis(500));
            let f = c.ok("probe", json!({"name": "frames", "args": {"reset": true}}));
            let of: Vec<&Value> = (0..if shared { 2 } else { 1 }).map(|i| &f["outputs"][i]["all"]).collect();
            let to = f64_of(&mut c, &pos).unwrap_or(0.0);
            // Too near an end to say which window the wrap fell in: the hold may be in the next one.
            wraps += u32::from(to < from);
            let near = !(0.1..=5.9).contains(&to);
            let w = if to < from || near { &mut wrap } else { &mut between };
            *w = (
                w.0 + 1,
                w.1 + of.iter().filter_map(|f| f["missed"].as_u64()).max().unwrap_or(0),
                of.iter().filter_map(|f| f["max_ms"].as_f64()).fold(w.2, f64::max),
            );
            from = to;
            vram.extend(gpu.sample(&[pid]).ok().and_then(|x| x.procs?.get(&pid).copied()));
            let pages = std::fs::read_to_string(format!("/proc/{pid}/statm")).unwrap_or_default();
            rss.extend(pages.split(' ').nth(1).and_then(|n| n.parse::<f64>().ok()).map(|n| n / 256.0));
        }
        let line = |(n, missed, max): (u32, u64, f64)| {
            json!({"windows": n, "missed": missed, "per_window": missed as f64 / f64::from(n.max(1)), "max_ms": max})
        };
        let mid = |v: &[f64]| sorted(v).get(v.len() / 2).copied();
        let p = source_probe(&mut c, &ids[0]);
        println!(
            "BENCH {}",
            json!({"round": round, "kind": "wrap_hold", "speed": speed, "asked": how, "decoder": p["mpv_hwdec_current"],
                   "interop": p["hwdec_interop"], "skips_frames": p["frame_skip"]["on"], "videos": videos,
                   "outputs": outputs, "ahead": p["decoded_ahead"], "queues": decoder_threads(pid), "wraps": wraps,
                   "wrap": line(wrap), "between": line(between), "vram_probe": gpu.name(), "vram_mib": mid(&vram),
                   "rss_mib": mid(&rss)})
        );
    }
}

/// A measurement (not a check — `LIASCAPE_BENCH_CLIP=<video> cargo test --release --test api --
/// --ignored bench_heavy_video_speed --nocapture`; skipped without the clip): a video too heavy for
/// the hardware decoder at high speeds (e.g. 3840×2160@120 H.264 at ~100 Mbps) on one
/// `LIASCAPE_BENCH_OUTPUT` output (default 1920x1080@144), `--redraw-policy content`, at each
/// speed of `LIASCAPE_BENCH_SPEEDS` (default 1,1.5,2,3, up then down). Per speed, after 2 s of
/// settling, one `BENCH {json}` line over 4 s: the speed mpv really plays at (`time_pos` per wall
/// second), frames the worker rendered per second, mpv's VO and decoder drops per second, and
/// the `frames` probe's content presents (`fps`, `p95_ms`, `max_ms`, per 2 s window).
#[test]
#[ignore]
fn bench_heavy_video_speed() {
    let Ok(clip) = std::env::var("LIASCAPE_BENCH_CLIP") else {
        println!("SKIP: set LIASCAPE_BENCH_CLIP=<video> to run");
        return;
    };
    let output =
        std::env::var("LIASCAPE_BENCH_OUTPUT").unwrap_or_else(|_| "1920x1080@144".to_string());
    let speeds: Vec<f64> = std::env::var("LIASCAPE_BENCH_SPEEDS")
        .unwrap_or_else(|_| "1,1.5,2,3,2,1.5,1".to_string())
        .split(',')
        .filter_map(|v| v.trim().parse().ok())
        .collect();
    let Some(srv) = real_serve(&["--outputs", &output, "--redraw-policy", "content"]) else {
        return;
    };
    let mut c = srv.client();
    let a = create_src(&mut c, json!({"path": clip, "loop": true, "hwdec": "auto"}));
    show_all(&mut c, &a);
    let t = Instant::now();
    while f64_of(&mut c, &format!("{a}.time_pos")).unwrap_or(0.0) < 0.5 {
        assert!(
            t.elapsed() < Duration::from_secs(15),
            "never played: {}",
            c.ok("probe", json!({"name": "sources"}))
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let speed_path = format!("{a}.speed");
    let sample = |c: &mut Client| {
        let p = source_probe(c, &a);
        let n = |v: &Value| v.as_f64().unwrap_or(0.0);
        (
            Instant::now(),
            f64_of(c, &format!("{a}.time_pos")).unwrap_or(0.0),
            n(&p["render"]["renders"]),
            n(&p["mpv_frame_drops"]["vo"]),
            n(&p["mpv_frame_drops"]["decoder"]),
            p,
        )
    };
    for speed in speeds {
        c.ok("set", json!({"path": speed_path, "value": speed}));
        std::thread::sleep(Duration::from_secs(2));
        let _ = frames_all(&mut c);
        let (t0, pos0, r0, vo0, dec0, _) = sample(&mut c);
        let mut windows = Vec::new();
        for _ in 0..2 {
            std::thread::sleep(Duration::from_secs(2));
            windows.push(frames_all(&mut c));
        }
        let (t1, pos1, r1, vo1, dec1, p) = sample(&mut c);
        let secs = (t1 - t0).as_secs_f64();
        // A loop wrap inside the window: count the clip's length back in.
        let dur = f64_of(&mut c, &format!("{a}.duration")).unwrap_or(0.0);
        let dpos = if pos1 < pos0 { pos1 + dur - pos0 } else { pos1 - pos0 };
        println!(
            "BENCH {}",
            json!({"speed": speed, "played_speed": dpos / secs,
                   "rendered_fps": (r1 - r0) / secs,
                   "vo_drops_per_s": (vo1 - vo0) / secs,
                   "decoder_drops_per_s": (dec1 - dec0) / secs,
                   "estimated_vf_fps": p["mpv_frame_drops"]["estimated_vf_fps"],
                   "skipframe": p["mpv_frame_drops"]["skipframe"],
                   "frame_skip": p["frame_skip"],
                   "hwdec_current": p["mpv_hwdec_current"],
                   "fps": windows.iter().map(|w| w["fps"].clone()).collect::<Vec<_>>(),
                   "p95_ms": windows.iter().map(|w| w["p95_ms"].clone()).collect::<Vec<_>>(),
                   "max_ms": windows.iter().map(|w| w["max_ms"].clone()).collect::<Vec<_>>()})
        );
    }
}

/// `docs/player/modules/sources.md` § Fast speeds: a video whose `speed` asks for more frames
/// than the source can take skips its non-reference frames in the decoder — evenly paced at the
/// asked speed, mpv's VO no longer dropping — and plays every frame again when `speed` comes
/// back down, live both ways. The limit is fault-injected (`slow-render`: ≤ ~80 frames/s through
/// the render worker); the clip is 640×360@60 with every second frame a non-reference one
/// (`ClipSpec::BFrames`), so 2× asks for 120 frames/s and skipping leaves 60. RED without the
/// skipping (`MpvSource::frame_skip_tick` returning at once): mpv's VO drops ~40 frames/s at 2×.
#[test]
fn a_fast_speed_the_decoder_cant_sustain_skips_frames_evenly() {
    let clip = s(&ensure_clip(
        "bframes_360p60",
        ClipSpec::BFrames {
            w: 640,
            h: 360,
            fps: 60,
            secs: 6,
        },
    ))
    .to_string();
    let Some(srv) = real_serve_env(
        &[
            "--render-worker",
            "on",
            "--outputs",
            "640x360@240",
            "--redraw-policy",
            "content",
        ],
        &[("LIASCAPE_PLAYER_TEST_RENDER_WORKER_FAULT", Path::new("slow-render"))],
    ) else {
        return;
    };
    let mut c = srv.client();
    let a = create_src(&mut c, json!({"path": clip, "loop": true, "hwdec": "no"}));
    show_all(&mut c, &a);
    wait_playing(&mut c, &a, 0.5);
    let speed_path = format!("{a}.speed");
    let skip_of = |c: &mut Client| {
        let p = source_probe(c, &a);
        (
            p["frame_skip"]["on"] == json!(true),
            p["mpv_frame_drops"]["skipframe"].as_str().unwrap_or("").to_string(),
        )
    };
    // One measured window: (VO drops per second, the speed mpv really plays at, the frames
    // probe's content presents).
    let measure = |c: &mut Client| {
        let drops = |c: &mut Client| source_probe(c, &a)["mpv_frame_drops"]["vo"].as_f64();
        let pos = |c: &mut Client| f64_of(c, &format!("{a}.time_pos")).unwrap_or(0.0);
        let _ = frames_all(c);
        let (t0, d0, p0) = (Instant::now(), drops(c), pos(c));
        std::thread::sleep(Duration::from_millis(1500));
        let (d1, p1) = (drops(c), pos(c));
        let secs = t0.elapsed().as_secs_f64();
        let frames = frames_all(c);
        let dur = f64_of(c, &format!("{a}.duration")).unwrap_or(0.0);
        let dpos = if p1 < p0 { p1 + dur - p0 } else { p1 - p0 };
        // A counter mpv restarted mid-window (a loop wrap) counts as no drops.
        let dropped = match (d0, d1) {
            (Some(d0), Some(d1)) if d1 >= d0 => d1 - d0,
            _ => 0.0,
        };
        (dropped / secs, dpos / secs, frames)
    };

    // 1×: every frame, never skipping (normal speed is never touched).
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(skip_of(&mut c), (false, "default".to_string()), "1× skips");
    for round in 0..2 {
        // 2×: the source can't take 120 frames/s; within a few seconds it skips…
        c.ok("set", json!({"path": speed_path, "value": 2.0}));
        wait_for(Duration::from_secs(6), "skipping at 2×", || {
            (skip_of(&mut c) == (true, "nonref".to_string())).then_some(())
        });
        std::thread::sleep(Duration::from_millis(1000));
        // …and then plays at 2× with nothing dropped, evenly paced.
        let (drops, played, frames) = measure(&mut c);
        let (p50, p95) = (
            frames["p50_ms"].as_f64().unwrap_or(f64::MAX),
            frames["p95_ms"].as_f64().unwrap_or(f64::MAX),
        );
        assert!(
            drops <= 3.0,
            "round {round}: mpv still drops {drops:.1} frames/s at 2× while skipping"
        );
        assert!(
            (1.8..=2.2).contains(&played),
            "round {round}: plays at {played:.2}× instead of 2×"
        );
        assert!(
            frames["fps"].as_f64().unwrap_or(0.0) >= 45.0 && p95 <= 1.6 * p50,
            "round {round}: presents aren't even at 2× (≈ 60/s expected): {frames}"
        );
        // Back to 1×: every frame again, at once.
        c.ok("set", json!({"path": speed_path, "value": 1.0}));
        wait_for(Duration::from_secs(1), "no skipping at 1×", || {
            (skip_of(&mut c) == (false, "default".to_string())).then_some(())
        });
    }
}

/// The render worker on a real compositor (opt-in like t20e — it draws on that compositor's outputs for
/// ~10 s: `LIASCAPE_PLAYER_TEST_WAYLAND=<absolute wayland socket path>`; a nested headless sway is
/// enough): with the render worker off and on, a video plays on every output (`render_mode`
/// as asked, the right picture in `capture`, frame callbacks keep presents going), a fade to
/// another clip completes, and quit exits 0 with every render context freed. The worker's
/// context shares a Wayland-platform `EGLDisplay` here (headless tests only ever exercise the
/// surfaceless one).
#[test]
fn wayland_render_worker_plays_video() {
    let Some(display) = std::env::var_os("LIASCAPE_PLAYER_TEST_WAYLAND") else {
        println!("SKIP: set LIASCAPE_PLAYER_TEST_WAYLAND=<absolute wayland socket path> to run");
        return;
    };
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if common::catalogue_dir().is_none() {
        return;
    }
    let red = s(&ensure_clip("tr_red_10s", RED_10S)).to_string();
    let moving = s(&ensure_clip("bench_testsrc_1080p30", BENCH_1080P30)).to_string();
    let mut serial = Some(serial);
    for mode in ["off", "on"] {
        let root = new_root();
        let mut cmd = Command::new(BIN);
        die_with_parent(&mut cmd);
        common::private_shader_cache(&mut cmd, &root);
        cmd.args(["serve", "--no-supervise", "--clock", "real", "--ao", "null"])
            .args(["--render-worker", mode])
            .env("XDG_RUNTIME_DIR", root.join("run"))
            .env("XDG_STATE_HOME", root.join("state"))
            .env("XDG_CONFIG_HOME", root.join("config"))
            .env("WAYLAND_DISPLAY", &display)
            .env_remove("DISPLAY")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::from(
                std::fs::File::create(root.join("stderr-wayland.log")).unwrap(),
            ));
        let mut srv = Serve {
            child: Some(cmd.spawn().expect("spawn liascape-player serve (wayland)")),
            sock: root.join("run/liascape/liascape-player.sock"),
            root,
            _serial: serial.take(),
        };
        srv.wait_up();
        let mut c = srv.client();
        let st = c.ok("state", json!({}));
        let out = st["outputs"][0]["name"].as_str().unwrap().to_string();
        let a = create_src(&mut c, json!({"path": red, "loop": true}));
        show_all(&mut c, &a);
        wait_playing(&mut c, &a, 0.5);
        let want = if mode == "on" { "worker" } else { "loop" };
        assert_eq!(source_probe(&mut c, &a)["render_mode"], json!(want));
        let png = srv.path("out.png");
        c.ok(
            "capture",
            json!({"target": format!("out:{out}"), "path": png}),
        );
        let (w, h) = (
            st["outputs"][0]["width"].as_u64().unwrap() as u32,
            st["outputs"][0]["height"].as_u64().unwrap() as u32,
        );
        near(
            png_pixel(&png, w / 2, h / 2),
            [255, 0, 0],
            3,
            "red on the output",
        );
        c.ok("probe", json!({"name": "frames", "args": {"reset": true}}));
        let r = c.ok(
            "transition",
            json!({"outputs": "out:*", "to": {"path": moving, "loop": true},
                   "effect_id": "fade", "duration_ms": 500}),
        );
        let b = r["to"].as_str().unwrap().to_string();
        wait_playing(&mut c, &b, 0.5);
        wait_for(Duration::from_secs(5), "fade done", || {
            let st = c.ok("state", json!({}));
            st["transitions"]
                .as_array()
                .unwrap()
                .is_empty()
                .then_some(())
        });
        std::thread::sleep(Duration::from_millis(1500));
        let f = c.ok("probe", json!({"name": "frames"}));
        let lp = c.ok("probe", json!({"name": "loop"}));
        let fps = f["outputs"][0]["all"]["fps"].as_f64().unwrap();
        println!(
            "wayland render worker {mode}: {out} fps {fps:.1}, paced {}, loop max_busy {} ms, \
             render {}",
            f["outputs"][0]["paced"],
            lp["max_busy_ms"],
            source_probe(&mut c, &b)["render"]
        );
        assert_eq!(source_probe(&mut c, &b)["render_mode"], json!(want));
        assert!(fps > 20.0, "a 30 fps clip presents ~30/s: {f}");
        c.ok("quit", json!({}));
        let st = srv.wait_exit(Duration::from_secs(5)).expect("quit exits");
        assert!(st.success(), "{st}: {}", srv.stderr());
        let log =
            std::fs::read_to_string(srv.path("state/liascape/liascape-player/events.jsonl")).unwrap();
        assert!(log.contains("\"wl.connected\""), "not on Wayland?");
        if mode == "on" {
            assert!(
                log.lines()
                    .any(|l| l.contains("render_worker.stopped") && l.contains("\"left\":0")),
                "render contexts left at quit"
            );
        }
        serial = srv._serial.take();
    }
}

// ---------------------------------------------------------------- the X server going away

/// A private X server for one test, on a display nothing else uses (no lock file, no socket
/// path, no live abstract socket). `None` (the test skips) without `Xvfb` on the PATH.
/// **Never `-displayfd`:** measured here, `Xvfb -displayfd` came up as `:1` while the
/// session's Xwayland held `/tmp/.X1-lock` for `:1` (Hyprland's Xwayland has no abstract
/// socket, and its `/tmp/.X11-unix/X1` path was gone) — and libxcb tries the abstract socket
/// first, so the session's new X clients reached the test's server until it exited.
struct Xvfb {
    child: Child,
    display: String,
}

impl Xvfb {
    fn start() -> Option<Xvfb> {
        use std::os::linux::net::SocketAddrExt;
        use std::os::unix::net::SocketAddr;
        let abstract_live = |n: u32| {
            SocketAddr::from_abstract_name(format!("/tmp/.X11-unix/X{n}"))
                .is_ok_and(|a| UnixStream::connect_addr(&a).is_ok())
        };
        let base = 200 + std::process::id() % 400;
        for n in (base..base + 40).map(|n| 200 + (n - 200) % 400) {
            if Path::new(&format!("/tmp/.X11-unix/X{n}")).exists()
                || Path::new(&format!("/tmp/.X{n}-lock")).exists()
                || abstract_live(n)
            {
                continue;
            }
            let mut c = Command::new("Xvfb");
            die_with_parent(&mut c);
            c.args([
                &format!(":{n}"),
                "-nolisten",
                "tcp",
                "-screen",
                "0",
                "64x64x24",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
            let mut child = c.spawn().ok()?;
            let t = Instant::now();
            while t.elapsed() < Duration::from_secs(10) {
                if abstract_live(n) {
                    return Some(Xvfb {
                        child,
                        display: format!(":{n}"),
                    });
                }
                if child.try_wait().ok().flatten().is_some() {
                    break; // lost a race for that display: the next one
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        None
    }

    /// The X server goes away (a session's Xwayland restarting, a logout): every client's
    /// connection breaks at once. SIGTERM, so it removes its socket and lock file (a
    /// SIGKILLed Xvfb leaves both behind); SIGKILL if it lingers.
    fn kill(&mut self) {
        if self.child.try_wait().ok().flatten().is_some() {
            return;
        }
        unsafe { libc::kill(self.child.id() as i32, libc::SIGTERM) };
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(5) {
            if self.child.try_wait().ok().flatten().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for Xvfb {
    fn drop(&mut self) {
        self.kill();
    }
}

/// mpv ≥ 0.40 gives every core a native clipboard — without `WAYLAND_DISPLAY` its own X
/// connection. When that X server goes away, mpv's clipboard thread hits `XCloseDisplay` →
/// `_XIOError` → Xlib's default handler → `exit(1)`, whose atexit handlers tear NVIDIA's EGL
/// down under the loop (SIGSEGV in `glBindFramebuffer`; stderr `X connection to :N broken`).
/// A headless wallpaper player must not die with an X server it never needed.
/// Here: a video plays (`DISPLAY` = a private `Xvfb`, no `WAYLAND_DISPLAY`), the X server
/// goes away, the player plays on, switches and quits cleanly.
#[test]
fn losing_the_x_server_never_kills_the_player() {
    let Some(mut probe) = Serve::start() else {
        return;
    };
    let serial = probe._serial.take();
    drop(probe);
    let Some(mut x) = Xvfb::start() else {
        println!("SKIP: no Xvfb on the PATH");
        return;
    };
    let red = s(&ensure_clip("tr_red_10s", RED_10S)).to_string();
    let blue = s(&ensure_clip("tr_blue_10s", BLUE_10S)).to_string();
    let mut srv = Serve::spawn_env_without(
        new_root(),
        &["--clock", "real"],
        &[("DISPLAY", Path::new(&x.display))],
        &["WAYLAND_DISPLAY", "WAYLAND_SOCKET"],
        serial,
    );
    let mut c = srv.client();
    let pid = c.ok("hello", json!({}))["pid"].clone();
    let a = create_src(&mut c, json!({"path": red, "loop": true, "hwdec": "auto"}));
    show_all(&mut c, &a);
    wait_playing(&mut c, &a, 0.3);

    x.kill();
    std::thread::sleep(Duration::from_millis(1000));
    if let Some(st) = srv.child.as_mut().unwrap().try_wait().unwrap() {
        panic!("the player died with the X server ({st}): {}", srv.stderr());
    }
    assert_eq!(c.ok("hello", json!({}))["pid"], pid);
    // It plays on and still switches.
    let t0 = f64_of(&mut c, &format!("{a}.time_pos")).unwrap_or(0.0);
    wait_playing(&mut c, &a, t0 + 0.2);
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"path": blue, "loop": true, "hwdec": "auto"},
               "effect_id": "fade", "duration_ms": 200}),
    );
    let b = r["to"].as_str().unwrap().to_string();
    wait_playing(&mut c, &b, 0.2);
    wait_for(
        Duration::from_secs(10),
        "the switch after the X loss",
        || {
            let st = c.ok("state", json!({}));
            st["transitions"]
                .as_array()
                .unwrap()
                .is_empty()
                .then_some(())
        },
    );
    assert_eq!(content(&mut c, "VIRTUAL-1"), b);
    c.ok("quit", json!({}));
    let st = srv.wait_exit(Duration::from_secs(5)).expect("quit exits");
    assert!(st.success(), "{st}: {}", srv.stderr());
    assert!(!srv.stderr().contains("X connection"), "{}", srv.stderr());
}

// ---------------------------------------------------------------- scenes

use liascape_player::scene::fonts::StandIn;
use liascape_player::scene::synthetic::{Pattern, SyntheticSpec, marker_rgb};

/// A server whose scene sources may play the synthetic renderer
/// (`LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES=1`, test-only).
fn scene_serve(extra: &[&str]) -> Option<Serve> {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return None;
    }
    Some(scene_serve_in(extra, Some(serial)))
}

fn scene_serve_in(extra: &[&str], serial: Option<MutexGuard<'static, ()>>) -> Serve {
    Serve::spawn_env(
        new_root(),
        extra,
        &[("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", Path::new("1"))],
        serial,
    )
}

fn synth(pattern: Pattern) -> SyntheticSpec {
    SyntheticSpec {
        pattern,
        ..SyntheticSpec::default()
    }
}

/// A synthetic scene folder as a `kind: scene` source (`extra` props merged).
fn create_scene(c: &mut Client, name: &str, spec: &SyntheticSpec, extra: Value) -> String {
    let dir = common::synthetic_scene(name, spec);
    let mut props = extra.as_object().cloned().unwrap_or_default();
    props.insert("kind".into(), json!("scene"));
    props.insert("path".into(), json!(s(&dir)));
    create_src(c, Value::Object(props))
}

/// `id`'s entry in the `workers` probe.
fn worker_of(c: &mut Client, id: &str) -> Value {
    let p = c.ok("probe", json!({"name": "workers"}));
    p["workers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"] == json!(id))
        .cloned()
        .unwrap_or_else(|| panic!("no worker for {id}: {p}"))
}

fn pid_alive(pid: u64) -> bool {
    unsafe { libc::kill(pid as i32, 0) == 0 }
}

/// `hello` offers `scene`; a scene source readies on a step; `state.workers`, the `workers`
/// probe and the `sources` probe all show its worker.
#[test]
fn scene_capability_state_and_workers_probe() {
    let Some(srv) = scene_serve(&[]) else { return };
    let mut c = srv.client();
    let h = c.ok("hello", json!({}));
    assert!(
        h["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("scene")),
        "{h}"
    );
    let id = create_scene(&mut c, "api-caps", &synth(Pattern::FrameIndex), json!({}));
    show_all(&mut c, &id);
    c.step(16);
    assert_eq!(
        get(&mut c, &format!("{id}.ready"))["result"]["value"],
        json!(true)
    );
    let st = c.ok("state", json!({}));
    assert_eq!(st["graph"][&id]["kind"], json!("scene"), "{st}");
    let w = &st["workers"][0];
    assert_eq!(w["id"], json!(id), "{st}");
    let pid = w["pid"].as_u64().expect("a worker pid");
    assert!(pid_alive(pid));
    let w = worker_of(&mut c, &id);
    for (k, v) in [
        ("state", json!("running")),
        ("sync", json!("fence")),
        ("fourcc", json!("AB24")),
        ("size", json!([640, 360])),
        ("native", json!([1920, 1080])),
        ("max_size", json!([640, 360])),
        ("stepped", json!(true)),
        ("ready", json!(true)),
        ("restarts_60s", json!(0)),
    ] {
        assert_eq!(w[k], v, "workers.{k}: {w}");
    }
    let p = c.ok("probe", json!({"name": "sources"}));
    let src = probe_source(&p, &id);
    assert_eq!(src["live_kind"], json!("scene"), "{src}");
    assert_eq!(src["pid"], json!(pid));
    assert_eq!(src["step_status"], json!("Done"));
}

/// The stand-ins a scene worker reports in its `Ready` (the system fonts its text shows with
/// another family) reach the backend's sidebar data: a `scene.fonts` event naming the scene's
/// path at every load (an empty list too, so an old report is cleared), and the `workers` probe.
#[test]
fn scene_font_stand_ins_reach_the_event_and_probe() {
    let Some(srv) = scene_serve(&[]) else { return };
    let mut c = srv.client();
    let spec = SyntheticSpec {
        fonts: vec![StandIn {
            font: "Consolas".into(),
            shown: "Cascadia Mono".into(),
        }],
        ..synth(Pattern::FrameIndex)
    };
    let a = create_scene(&mut c, "fonts-standin", &spec, json!({}));
    show_all(&mut c, &a);
    let b = create_scene(&mut c, "fonts-none", &synth(Pattern::FrameIndex), json!({}));
    show_all(&mut c, &b);
    step_until_ready(&mut c, &a);
    step_until_ready(&mut c, &b);
    let path_of = |c: &mut Client, id: &str| get(c, &format!("{id}.path"))["result"]["value"].clone();
    let (pa, pb) = (path_of(&mut c, &a), path_of(&mut c, &b));
    let ev = logs_of(&mut c, "scene.fonts");
    let of = |p: &Value| ev.iter().find(|e| e["path"] == *p).cloned();
    let ea = of(&pa).unwrap_or_else(|| panic!("no scene.fonts for {pa}: {ev:?}"));
    assert_eq!(ea["id"], json!(a), "{ea}");
    assert_eq!(
        ea["stand_ins"],
        json!([{"font": "Consolas", "shown": "Cascadia Mono"}]),
        "{ea}"
    );
    let eb = of(&pb).unwrap_or_else(|| panic!("no scene.fonts for {pb} (an empty one clears): {ev:?}"));
    assert_eq!(eb["stand_ins"], json!([]), "{eb}");
    assert_eq!(
        worker_of(&mut c, &a)["font_stand_ins"],
        json!([{"font": "Consolas", "shown": "Cascadia Mono"}])
    );
    assert_eq!(worker_of(&mut c, &b)["font_stand_ins"], json!([]));
}

/// The soft `RLIMIT_CORE` of process `pid` (`/proc/<pid>/limits`; "unlimited" = u64::MAX).
fn core_limit_of(pid: u64) -> u64 {
    let limits = std::fs::read_to_string(format!("/proc/{pid}/limits")).unwrap();
    let line = limits
        .lines()
        .find(|l| l.starts_with("Max core file size"))
        .unwrap_or_else(|| panic!("no core line: {limits}"));
    let soft = line["Max core file size".len()..].split_whitespace().next().unwrap();
    if soft == "unlimited" {
        u64::MAX
    } else {
        soft.parse().unwrap()
    }
}

/// A crashing scene must not go through systemd-coredump and a desktop crash notification
/// each time: a scene worker runs with a soft
/// `RLIMIT_CORE` of 1 — the kernel then skips a piped `core_pattern` — unless
/// `LIASCAPE_SCENE_WORKER_COREDUMP=1` keeps the inherited limit for debugging. A crash is already
/// recorded (crash record + log tail); it's an expected, handled event, not a desktop alert.
#[test]
fn scene_worker_crashes_skip_the_core_handler() {
    let Some(mut srv) = scene_serve(&[]) else {
        return;
    };
    let mut ours = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    unsafe { libc::getrlimit(libc::RLIMIT_CORE, &mut ours) };
    let worker_pid = |srv: &Serve| -> u64 {
        let mut c = srv.client();
        let id = create_scene(&mut c, "api-core", &synth(Pattern::Solid), json!({}));
        show_all(&mut c, &id);
        c.step(16);
        worker_of(&mut c, &id)["pid"].as_u64().expect("a worker pid")
    };
    let pid = worker_pid(&srv);
    let expect = 1.min(ours.rlim_max);
    assert_eq!(
        core_limit_of(pid),
        expect,
        "worker {pid}: soft core limit (ours: {} / {})",
        ours.rlim_cur,
        ours.rlim_max
    );
    let serial = srv._serial.take();
    drop(srv);
    let srv = Serve::spawn_env(
        new_root(),
        &[],
        &[
            ("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", Path::new("1")),
            ("LIASCAPE_SCENE_WORKER_COREDUMP", Path::new("1")),
        ],
        serial,
    );
    let pid = worker_pid(&srv);
    let inherited = if ours.rlim_cur == libc::RLIM_INFINITY {
        u64::MAX
    } else {
        ours.rlim_cur
    };
    assert_eq!(core_limit_of(pid), inherited, "opted out: inherited");
}

/// Player-level pause for scenes: `player.paused` freezes `time_pos` and the picture (no latch), the
/// node's own `paused` untouched, `effective_paused` in the probe; resuming continues.
#[test]
fn player_pause_freezes_scene() {
    let Some(mut srv) = scene_serve(&[]) else {
        return;
    };
    let serial = srv._serial.take();
    drop(srv);
    let srv = scene_serve_in(&["--clock", "real"], serial);
    let mut c = srv.client();
    let id = create_scene(&mut c, "api-ppause", &synth(Pattern::FrameIndex), json!({}));
    show_all(&mut c, &id);
    wait_playing(&mut c, &id, 0.3);
    c.ok("set", json!({"path": "player.paused", "value": true}));
    std::thread::sleep(Duration::from_millis(50));
    let t1 = f64_of(&mut c, &format!("{id}.time_pos")).unwrap();
    let l1 = worker_of(&mut c, &id)["latched"].as_u64().unwrap();
    std::thread::sleep(Duration::from_millis(400));
    let t2 = f64_of(&mut c, &format!("{id}.time_pos")).unwrap();
    let w = worker_of(&mut c, &id);
    assert_eq!(t2, t1, "time_pos frozen");
    assert_eq!(w["latched"].as_u64().unwrap(), l1, "no frame latched: {w}");
    assert_eq!(w["paused"], json!(true), "the worker side is paused: {w}");
    let p = c.ok("probe", json!({"name": "sources"}));
    let src = probe_source(&p, &id);
    assert_eq!(src["paused"], json!(false), "the node's own paused: {src}");
    assert_eq!(src["effective_paused"], json!(true), "{src}");
    c.ok("set", json!({"path": "player.paused", "value": false}));
    std::thread::sleep(Duration::from_millis(300));
    let t3 = f64_of(&mut c, &format!("{id}.time_pos")).unwrap();
    assert!(
        t3 > t2 + 0.15 && t3 < t2 + 0.6,
        "continues from where it stopped: {t2} → {t3}"
    );
    assert!(worker_of(&mut c, &id)["latched"].as_u64().unwrap() > l1);
}

/// Stepped mode ticks exactly each step's scene time: two servers, the same script →
/// byte-identical captures (frame_index: the marker is the tick's seq).
#[test]
fn stepped_scene_is_deterministic() {
    let Some(mut srv1) = scene_serve(&[]) else {
        return;
    };
    let run = |srv: &Serve| -> (Vec<u8>, Value) {
        let mut c = srv.client();
        let id = create_scene(&mut c, "api-det", &synth(Pattern::FrameIndex), json!({}));
        show_all(&mut c, &id);
        let t = Instant::now();
        for _ in 0..60 {
            c.step(16);
        }
        // A frame whose fence signals after its `Frame` wakes the loop (no timer in stepped
        // mode): before, such a step finished only at its 2 s deadline (155 s for this test).
        let took = t.elapsed();
        assert!(took < Duration::from_secs(15), "60 steps took {took:?}");
        let p = srv.path("det.png");
        c.ok("capture", json!({"target": "out:VIRTUAL-1", "path": s(&p)}));
        let w = worker_of(&mut c, &id);
        (std::fs::read(&p).unwrap(), w)
    };
    let (a, wa) = run(&srv1);
    let serial = srv1._serial.take();
    drop(srv1);
    let srv2 = scene_serve_in(&[], serial);
    let (b, wb) = run(&srv2);
    // Opened at step 1 (t = 0), then 59 × 16 ms; one tick per step.
    for w in [&wa, &wb] {
        let t = w["latched_t"].as_f64().unwrap();
        assert!((t - 59.0 * 0.016).abs() < 1e-9, "latched_t {t}: {w}");
        assert_eq!(w["ticks_sent"], json!(60), "{w}");
    }
    assert!(a == b, "captures differ between runs");
}

/// Creating (spawn, imports) and destroying (quit, reap off the loop) a scene never stalls
/// the loop; the worker is gone soon after the destroy.
///
/// The bound is on each loop stretch's **own** time (`max_busy_own_ms`: wall minus the time the
/// loop thread sat runnable without a core — work plus any blocking call), not its wall time:
/// under the parallel suite the longest wall stretch was the loop descheduled
/// mid-stretch (3.4 ms wall = 0.75 ms own + 2.7 ms waiting for a core, the stretch being this
/// test's own `probe`), which no code on the loop can fix. A real stall — CPU on the loop or a
/// blocking call — still counts in full (RED with a 5 ms spin or a 5 ms sleep injected into a
/// scene's teardown).
///
/// It is `max_busy_self_ms` — own time minus the sleeps inside a dmabuf import
/// (`runtime::driver_call`), and nothing else. Off-CPU stacks of the loop thread showed every
/// remaining blocked stretch asleep in NVIDIA's kernel driver on its global resource-manager
/// lock (`rmapiLockAcquire` → `rwsem_down_*_slowpath`), taken by every process using the GPU:
/// the imports (`eglCreateImage`, 0.2–4 ms per slot while another process allocates) are
/// excluded as a driver limit; the dying scene's image frees, the other site, now run off the
/// loop (`dmabuf::free_image_off_thread`).
#[test]
fn scene_create_and_destroy_never_stall_the_loop() {
    let Some(mut srv) = scene_serve(&[]) else {
        return;
    };
    let serial = srv._serial.take();
    drop(srv);
    let srv = scene_serve_in(&["--clock", "real"], serial);
    let mut c = srv.client();
    // Warm up (first EGL import paths, the clip cache) so the measurement is the scene's.
    let warm = create_scene(&mut c, "api-stall-warm", &synth(Pattern::Solid), json!({}));
    show_all(&mut c, &warm);
    wait_playing(&mut c, &warm, 0.1);
    let l = c.ok("probe", json!({"name": "loop", "args": {"reset": true, "account": true}}));
    assert_eq!(l["accounting"], json!(true), "{l}");
    let id = create_scene(&mut c, "api-stall", &synth(Pattern::FrameIndex), json!({}));
    show_all(&mut c, &id);
    wait_playing(&mut c, &id, 0.2);
    let busy = |l: &Value| {
        let own = l["max_busy_self_ms"].as_f64().unwrap();
        let what = format!(
            "self {own:.2} ms (own {:.2}, wall {:.2}); longest self {}, longest own {}, longest wall {}",
            l["max_busy_own_ms"].as_f64().unwrap(),
            l["max_busy_ms"].as_f64().unwrap(),
            l["max_busy_self_at"],
            l["max_busy_own_at"],
            l["max_busy_at"]
        );
        (own, what)
    };
    let (own_create, create) = busy(&c.ok("probe", json!({"name": "loop", "args": {"reset": true}})));
    // The test's own `workers` probe (a large reply: 1.5–2 ms of CPU, 2.8 ms with its client
    // stretch under a shared machine) stays out of the destroy window: reset after it.
    let pid = worker_of(&mut c, &id)["pid"].as_u64().unwrap();
    c.ok("probe", json!({"name": "loop", "args": {"reset": true}}));
    c.ok("set", json!({"path": "lay:*:main.content", "value": ""}));
    c.ok("destroy", json!({"id": id}));
    let t = Instant::now();
    while pid_alive(pid) && t.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(5));
    }
    let gone = t.elapsed();
    std::thread::sleep(Duration::from_millis(50));
    let (own_destroy, destroy) = busy(&c.ok("probe", json!({"name": "loop"})));
    println!("loop busy around create: {create}");
    println!("loop busy around destroy: {destroy}; worker gone after {gone:?}");
    assert!(own_create <= 3.0, "create: {create}");
    assert!(own_destroy <= 3.0, "destroy: {destroy}");
    assert!(
        gone <= Duration::from_millis(600),
        "worker still there after {gone:?}"
    );
    assert!(!exists(&mut c, &id));
}

/// Review Focus #4: every output gone while a scene plays → parked (paused, silent, no
/// ticks, worker kept); an output back → unparked, ticking again, same worker.
#[test]
fn scene_parks_and_resumes_on_hotplug() {
    let Some(srv) = scene_serve(&[]) else { return };
    let mut c = srv.client();
    let id = create_scene(&mut c, "api-park", &synth(Pattern::FrameIndex), json!({}));
    show_all(&mut c, &id);
    for _ in 0..3 {
        c.step(16);
    }
    let pid = worker_of(&mut c, &id)["pid"].clone();
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-1"}));
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-2"}));
    for _ in 0..3 {
        c.step(16);
    }
    let st = c.ok("state", json!({}));
    assert_eq!(st["parked"], json!(id), "{st}");
    assert_eq!(st["graph"][&id]["paused"], json!(true));
    assert_eq!(
        st["graph"][&id]["gain_effective_db"],
        json!(-96.0),
        "parked = silent"
    );
    let ticks = worker_of(&mut c, &id)["ticks_sent"].clone();
    for _ in 0..5 {
        c.step(16);
    }
    let w = worker_of(&mut c, &id);
    assert_eq!(w["ticks_sent"], ticks, "no ticks while parked: {w}");
    assert_eq!(w["pid"], pid, "worker kept");
    assert!(pid_alive(pid.as_u64().unwrap()));
    c.ok(
        "headless.add_output",
        json!({"name": "VIRTUAL-3", "width": 320, "height": 180, "hz": 60}),
    );
    assert_eq!(
        content(&mut c, "VIRTUAL-3"),
        id,
        "the parked scene is shown"
    );
    for _ in 0..3 {
        c.step(16);
    }
    let st = c.ok("state", json!({}));
    assert_eq!(st["graph"][&id]["paused"], json!(false));
    assert_eq!(st["parked"], Value::Null);
    let w = worker_of(&mut c, &id);
    assert!(
        w["ticks_sent"].as_u64().unwrap() > ticks.as_u64().unwrap(),
        "ticking again: {w}"
    );
    assert_eq!(w["pid"], pid, "same worker");
}

/// Orientation for scenes: a captured scene source (and the output showing it) is upright — the
/// scene's top row is the image's top.
#[test]
fn capture_scene_source_is_upright() {
    let Some(srv) = scene_serve(&[]) else { return };
    let mut c = srv.client();
    let id = create_scene(&mut c, "api-upright", &synth(Pattern::SplitTb), json!({}));
    show_all(&mut c, &id);
    c.step(16);
    c.step(16);
    let p = srv.path("scene.png");
    let r = c.ok("capture", json!({"target": id, "path": s(&p)}));
    let h = r["height"].as_u64().unwrap() as u32;
    near(png_pixel(&p, 100, 10), [255, 0, 0], 0, "scene capture top");
    near(
        png_pixel(&p, 100, h - 10),
        [0, 0, 255],
        0,
        "scene capture bottom",
    );
    let p2 = srv.path("scene_out.png");
    c.ok(
        "capture",
        json!({"target": "out:VIRTUAL-1", "path": s(&p2)}),
    );
    near(png_pixel(&p2, 320, 10), [255, 0, 0], 0, "output top");
    near(png_pixel(&p2, 320, 350), [0, 0, 255], 0, "output bottom");
    let _ = marker_rgb(0);
}

// ---------------------------------------------------------------- real scenes

/// `patches/lwe/tests/fixtures/<name>` (real LWE projects that need no WE assets).
fn lwe_fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../patches/lwe/tests/fixtures")
        .join(name)
}

/// A directory that passes for WE's `assets/` (the probe file the resolver looks for).
fn fake_assets(root: &Path) -> PathBuf {
    let a = root.join("we-assets");
    std::fs::create_dir_all(a.join("shaders")).unwrap();
    std::fs::write(a.join("shaders/genericimage2.vert"), "// probe").unwrap();
    a
}

/// `logs` records of `kind_prefix` (oldest first).
fn logs_of(c: &mut Client, kind_prefix: &str) -> Vec<Value> {
    c.ok("logs", json!({"kind_prefix": kind_prefix, "limit": 1000}))["events"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

fn crash_files(srv: &Serve) -> usize {
    std::fs::read_dir(srv.path("state/liascape/liascape-player/crashes"))
        .map(|r| r.flatten().count())
        .unwrap_or(0)
}

/// Review Focus #2: no WE assets (no Steam under `$HOME`, no `LIASCAPE_WE_ASSETS_DIR`) → no `scene`
/// capability, `scene-check` exits 1 with the reason, and a scene created anyway errors with a
/// hint naming `LIASCAPE_WE_ASSETS_DIR` / `player.scene_assets` — no worker, no 1×1 render loop.
/// Setting `player.scene_assets` brings scenes back live.
#[test]
fn no_assets_dir_hides_scenes_and_errors_with_hint() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    let root = new_root();
    let home = root.join("home");
    std::fs::create_dir_all(&home).unwrap();
    let unset = ["LIASCAPE_WE_ASSETS_DIR", "LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES"];
    let srv = Serve::spawn_env_without(
        root.clone(),
        &[],
        &[("HOME", home.as_path())],
        &unset,
        Some(serial),
    );
    let mut c = srv.client();
    let caps = c.ok("hello", json!({}))["capabilities"].clone();
    assert!(
        !caps.as_array().unwrap().contains(&json!("scene")),
        "{caps}"
    );
    assert_eq!(
        get(&mut c, "player.scene_assets_resolved")["result"]["value"],
        json!("")
    );
    // `liascape-player scene-check` says the same, exit 1.
    let out = Command::new(BIN)
        .arg("scene-check")
        .env("HOME", &home)
        .env_remove("LIASCAPE_WE_ASSETS_DIR")
        .env_remove("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES")
        .output()
        .unwrap();
    let j: Value = serde_json::from_slice(&out.stdout).expect("one JSON line");
    assert_eq!(out.status.code(), Some(1), "{j}");
    assert_eq!(j["ok"], json!(false));
    assert!(
        j["reason"].as_str().unwrap().contains("LIASCAPE_WE_ASSETS_DIR"),
        "{j}"
    );
    // A scene anyway: an error with the hint, no worker.
    let id = create_src(
        &mut c,
        json!({"kind": "scene", "path": s(&lwe_fixture("min-scene"))}),
    );
    show_all(&mut c, &id);
    let _ = c.call("step", json!({"ms": 16}));
    let errs: Vec<Value> = logs_of(&mut c, "source.error")
        .into_iter()
        .filter(|e| e["id"] == json!(id))
        .collect();
    let reason = errs
        .first()
        .and_then(|e| e["reason"].as_str())
        .unwrap_or_else(|| panic!("no source.error for {id}"))
        .to_string();
    assert!(
        reason.contains("LIASCAPE_WE_ASSETS_DIR") && reason.contains("player.scene_assets"),
        "{reason}"
    );
    let st = c.ok("state", json!({}));
    assert!(
        st["workers"].as_array().unwrap().is_empty(),
        "no worker: {}",
        st["workers"]
    );
    // Live: point the player at an assets dir.
    let assets = fake_assets(&root);
    c.ok(
        "set",
        json!({"path": "player.scene_assets", "value": s(&assets)}),
    );
    assert_eq!(
        get(&mut c, "player.scene_assets_resolved")["result"]["value"],
        json!(s(&assets))
    );
    let caps = c.ok("hello", json!({}))["capabilities"].clone();
    assert!(caps.as_array().unwrap().contains(&json!("scene")), "{caps}");
}

/// Review Focus #1: a scene folder that is gone (deleted, a dangling `local/<id>` link, Steam
/// still syncing) fails cleanly — `source.error` "load failed", no crash record, no worker
/// restart.
#[test]
fn missing_scene_folder_fails_without_crash_record() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    let root = new_root();
    let assets = fake_assets(&root);
    let srv = Serve::spawn_env(
        root.clone(),
        &[],
        &[("LIASCAPE_WE_ASSETS_DIR", assets.as_path())],
        Some(serial),
    );
    let mut c = srv.client();
    let gone = root.join("library/local/2371103399");
    let id = create_src(&mut c, json!({"kind": "scene", "path": s(&gone)}));
    show_all(&mut c, &id);
    let reason = wait_for(Duration::from_secs(10), "source.error", || {
        let _ = c.call("step", json!({"ms": 16}));
        logs_of(&mut c, "source.error")
            .into_iter()
            .find(|e| e["id"] == json!(id))
            .and_then(|e| e["reason"].as_str().map(str::to_string))
    });
    assert!(reason.contains("load failed"), "{reason}");
    for _ in 0..5 {
        let _ = c.call("step", json!({"ms": 100}));
    }
    assert!(logs_of(&mut c, "worker.restart").is_empty());
    assert!(logs_of(&mut c, "worker.broken").is_empty());
    assert_eq!(crash_files(&srv), 0, "no crash record");
    // `probe workers {"log_tail": true}` keeps the stopped worker's output — its
    // fatal line, written to stderr just before the `Error` that stopped it (drained at the
    // stop, not lost with the pipe). Without the flag the entry has no tail.
    let w = worker_of(&mut c, &id);
    assert!(w.get("log_tail").is_none(), "{w}");
    let p = c.ok("probe", json!({"name": "workers", "args": {"log_tail": true}}));
    let w = p["workers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|w| w["id"] == json!(id))
        .cloned()
        .unwrap_or_else(|| panic!("no worker for {id}: {p}"));
    let tail = w["log_tail"].as_array().expect("log_tail");
    assert!(
        tail.iter()
            .any(|l| l.as_str().is_some_and(|l| l.contains("load failed"))),
        "{w}"
    );
}

/// A copy of the scene worker that the dynamic loader can't start: its RUNPATH names a core dir
/// that doesn't exist, as after a Nix garbage collection took the devShell's `lwe-core`. `None`
/// (skip) without the `lwe` feature (the worker then links no core).
fn worker_without_its_core(root: &Path) -> Option<PathBuf> {
    if !cfg!(feature = "lwe") {
        println!("SKIP: built without the `lwe` feature");
        return None;
    }
    let mut bin = std::fs::read(env!("CARGO_BIN_EXE_liascape-scene-worker")).unwrap();
    // The same length, one letter of the core dir's name changed: a dir that doesn't exist.
    // An `$ORIGIN` RUNPATH (LIASCAPE_LWE_RPATH) needs no change: the copy has no core beside it.
    if let Some(core) = std::env::var("LIASCAPE_LWE_CORE_DIR").ok().filter(|d| !d.is_empty()) {
        let core = core.trim_end_matches('/');
        let rpath = format!("{core}/lib").into_bytes();
        let at = core.rfind('/').unwrap() + 1;
        let mut gone = rpath.clone();
        gone[at] = if gone[at] == b'_' { b'-' } else { b'_' };
        let mut i = 0;
        while let Some(off) = bin[i..].windows(rpath.len()).position(|w| w == rpath) {
            let off = i + off;
            bin[off..off + rpath.len()].copy_from_slice(&gone);
            i = off + rpath.len();
        }
    }
    let dir = root.join("broken-install");
    std::fs::create_dir_all(&dir).unwrap();
    let worker = dir.join("liascape-scene-worker");
    std::fs::write(&worker, &bin).unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&worker, std::fs::Permissions::from_mode(0o755)).unwrap();
    let out = Command::new(&worker)
        .arg("--features")
        .env_remove("LD_LIBRARY_PATH")
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(liascape_player::worker::LOADER_FAILED),
        "the broken copy still starts — this test would prove nothing: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Some(worker)
}

/// Puts the real worker where [`worker_without_its_core`] put the broken copy (a rename: a probe
/// may be running the old file): the core loads again, as after the devShell realised it.
fn repair_worker(worker: &Path) {
    let tmp = worker.with_extension("new");
    std::fs::copy(env!("CARGO_BIN_EXE_liascape-scene-worker"), &tmp).unwrap();
    std::fs::rename(&tmp, worker).unwrap();
}

/// `hello`'s word on the renderer: (`scene_renderer_missing`, the `scene` capability, `health.scenes.reason`).
fn renderer_word(c: &mut Client) -> (Value, bool, Value) {
    let h = c.ok("hello", json!({}));
    let scene = h["capabilities"]
        .as_array()
        .unwrap()
        .iter()
        .any(|x| x == "scene");
    (
        h["scene_renderer_missing"].clone(),
        scene,
        h["health"]["scenes"]["reason"].clone(),
    )
}

/// A worker that can't load LWE's core (exit 127 before `Hello`) can't play any scene, and that
/// is no crash of the scene: one fatal `source.error` and `scene.renderer_missing` (an outbox fact)
/// naming the reason, no restart, no `source.broken`, no crash record — so the backend marks nothing
/// crashed. Until a worker loads again the player says so in `hello` (no `scene` capability,
/// `scene_renderer_missing`); the next worker's `Hello` clears it (`scene.renderer_found`).
#[test]
fn worker_without_its_core_fails_without_crash_record() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    let root = new_root();
    let Some(worker) = worker_without_its_core(&root) else {
        return;
    };
    let srv = Serve::spawn_env(
        root.clone(),
        &[],
        &[
            ("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", Path::new("1")),
            ("LIASCAPE_SCENE_WORKER_BIN", worker.as_path()),
            // the probe stays out of it: here the scene's own worker finds the renderer again
            ("LIASCAPE_SCENE_RENDERER_RECHECK_MS", Path::new("600000")),
        ],
        Some(serial),
    );
    let mut c = srv.client();
    c.ok("set", json!({"path": "player.scene_spare", "value": false}));
    let (m0, scene0, _) = renderer_word(&mut c);
    assert!(m0.is_null() && scene0, "before any worker: {m0}, scene {scene0}");
    let dir = common::synthetic_scene("api-nocore-900000021", &synth(Pattern::Solid));
    let id = create_src(&mut c, json!({"kind": "scene", "path": s(&dir)}));
    show_all(&mut c, &id);
    let reason = wait_for(Duration::from_secs(10), "source.error", || {
        let _ = c.call("step", json!({"ms": 16}));
        logs_of(&mut c, "source.error")
            .into_iter()
            .find(|e| e["id"] == json!(id))
            .and_then(|e| e["reason"].as_str().map(str::to_string))
    });
    assert!(
        reason.contains(liascape_player::worker::RENDERER_MISSING)
            && reason.contains("liblinux-wallpaperengine-core"),
        "{reason}"
    );
    let ev = logs_of(&mut c, "scene.renderer_missing")
        .into_iter()
        .find(|e| e["id"] == json!(id))
        .unwrap_or_else(|| panic!("no scene.renderer_missing for {id}"));
    assert_eq!(ev["path"], json!(s(&dir)), "{ev}");
    assert_eq!(ev["scene_id"], json!("api-nocore-900000021"), "{ev}");
    assert_eq!(
        ev["reason"],
        json!(liascape_player::worker::RENDERER_MISSING),
        "{ev}"
    );
    assert!(
        ev["detail"]
            .as_str()
            .is_some_and(|d| d.contains("error while loading shared libraries")),
        "{ev}"
    );
    assert!(ev["outbox_seq"].is_u64(), "not an outbox fact: {ev}");
    let (m, scene, why) = renderer_word(&mut c);
    assert_eq!(
        m["reason"],
        json!(liascape_player::worker::RENDERER_MISSING),
        "{m}"
    );
    assert!(!scene, "the scene capability stays while the renderer is missing");
    assert!(
        why.as_str()
            .is_some_and(|w| w.starts_with(liascape_player::worker::RENDERER_MISSING)),
        "{why}"
    );
    for _ in 0..5 {
        let _ = c.call("step", json!({"ms": 100}));
    }
    assert!(logs_of(&mut c, "worker.restart").is_empty());
    assert!(logs_of(&mut c, "worker.broken").is_empty());
    assert!(logs_of(&mut c, "source.broken").is_empty());
    assert_eq!(crash_files(&srv), 0, "no crash record");
    // Another scene while it is still missing: its event again, but no second outbox fact (only the change is one).
    let dir1 = common::synthetic_scene("api-nocore-900000024", &synth(Pattern::Solid));
    let id1 = create_src(&mut c, json!({"kind": "scene", "path": s(&dir1)}));
    show_all(&mut c, &id1);
    let again = wait_for(Duration::from_secs(10), "a second scene.renderer_missing", || {
        let _ = c.call("step", json!({"ms": 16}));
        logs_of(&mut c, "scene.renderer_missing")
            .into_iter()
            .find(|e| e["id"] == json!(id1))
    });
    assert!(again.get("outbox_seq").is_none(), "an outbox fact per failure: {again}");
    let out = Command::new(BIN)
        .arg("scene-check")
        .env("HOME", &root)
        .env_remove("LIASCAPE_WE_ASSETS_DIR")
        .env("LIASCAPE_SCENE_WORKER_BIN", &worker)
        .env("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", "1")
        .env_remove("LD_LIBRARY_PATH")
        .output()
        .unwrap();
    let j: Value = serde_json::from_slice(&out.stdout).expect("one JSON line");
    assert_eq!(out.status.code(), Some(1), "{j}");
    assert!(
        j["reason"]
            .as_str()
            .is_some_and(|r| r.starts_with(liascape_player::worker::RENDERER_MISSING)
                && r.contains("liblinux-wallpaperengine-core")),
        "{j}"
    );
    assert_eq!(
        j["renderer_missing"]["reason"],
        json!(liascape_player::worker::RENDERER_MISSING),
        "{j}"
    );
    // The core is back (no rebuild: the same path realised again): the next scene's worker says
    // `Hello`, which clears it — the scene plays, the capability returns.
    repair_worker(&worker);
    let dir2 = common::synthetic_scene("api-nocore-900000022", &synth(Pattern::Solid));
    let id2 = create_src(&mut c, json!({"kind": "scene", "path": s(&dir2)}));
    show_all(&mut c, &id2);
    let found = wait_for(Duration::from_secs(10), "scene.renderer_found", || {
        let _ = c.call("step", json!({"ms": 16}));
        logs_of(&mut c, "scene.renderer_found").into_iter().next()
    });
    assert_eq!(found["via"], json!("worker"), "{found}");
    assert!(found["outbox_seq"].is_u64(), "not an outbox fact: {found}");
    wait_for(Duration::from_secs(10), "source.ready", || {
        let _ = c.call("step", json!({"ms": 16}));
        logs_of(&mut c, "source.ready")
            .into_iter()
            .find(|e| e["id"] == json!(id2))
    });
    let (m, scene, _) = renderer_word(&mut c);
    assert!(m.is_null() && scene, "after a worker loaded: {m}, scene {scene}");
}

/// While the renderer is missing nothing may start a worker (the backend greys every scene), so the
/// player looks for it itself (`worker::renderer`'s probe, every `LIASCAPE_SCENE_RENDERER_RECHECK_MS`):
/// once the worker binary starts again, `scene.renderer_found {via: "probe"}` and the capability returns.
#[test]
fn missing_renderer_is_found_again_by_the_probe() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    let root = new_root();
    let Some(worker) = worker_without_its_core(&root) else {
        return;
    };
    let srv = Serve::spawn_env(
        root.clone(),
        &[],
        &[
            ("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", Path::new("1")),
            ("LIASCAPE_SCENE_WORKER_BIN", worker.as_path()),
            ("LIASCAPE_SCENE_RENDERER_RECHECK_MS", Path::new("200")),
        ],
        Some(serial),
    );
    let mut c = srv.client();
    c.ok("set", json!({"path": "player.scene_spare", "value": false}));
    let dir = common::synthetic_scene("api-nocore-900000023", &synth(Pattern::Solid));
    let id = create_src(&mut c, json!({"kind": "scene", "path": s(&dir)}));
    show_all(&mut c, &id);
    wait_for(Duration::from_secs(10), "scene.renderer_missing", || {
        let _ = c.call("step", json!({"ms": 16}));
        logs_of(&mut c, "scene.renderer_missing").into_iter().next()
    });
    // still broken: the probe's tries change nothing
    std::thread::sleep(Duration::from_millis(700));
    assert!(logs_of(&mut c, "scene.renderer_found").is_empty());
    assert!(!renderer_word(&mut c).1, "the scene capability while still missing");
    repair_worker(&worker);
    let found = wait_for(Duration::from_secs(10), "scene.renderer_found", || {
        logs_of(&mut c, "scene.renderer_found").into_iter().next()
    });
    assert_eq!(found["via"], json!("probe"), "{found}");
    let (m, scene, _) = renderer_word(&mut c);
    assert!(m.is_null() && scene, "after the probe: {m}, scene {scene}");
}

/// A scene whose worker crashes past its
/// restart budget logs ONE `source.broken {id, path, scene_id, reason, restarts, record, signal}`
/// — the backend adapter marks the item crashed from it and advances a rotation.
#[test]
fn source_broken_event_names_the_scene() {
    let Some(mut srv) = scene_serve(&[]) else {
        return;
    };
    let serial = srv._serial.take();
    drop(srv);
    let srv = scene_serve_in(&["--clock", "real"], serial);
    let mut c = srv.client();
    let spec = SyntheticSpec {
        crash_after_ms: Some(100),
        ..synth(Pattern::Solid)
    };
    let dir = common::synthetic_scene("api-broken-900000003", &spec);
    let id = create_src(&mut c, json!({"kind": "scene", "path": s(&dir)}));
    show_all(&mut c, &id);
    let ev = wait_for(Duration::from_secs(20), "source.broken", || {
        logs_of(&mut c, "source.broken")
            .into_iter()
            .find(|e| e["id"] == json!(id))
    });
    assert_eq!(ev["path"], json!(s(&dir)), "{ev}");
    assert_eq!(ev["scene_id"], json!("api-broken-900000003"), "{ev}");
    assert_eq!(ev["restarts"], json!(3), "{ev}");
    assert_eq!(ev["signal"], json!(libc::SIGABRT), "{ev}");
    assert!(ev["reason"].as_str().is_some_and(|r| !r.is_empty()), "{ev}");
    let record = ev["record"].as_str().expect("record path");
    assert!(Path::new(record).is_file(), "the crash record exists: {ev}");
    std::thread::sleep(Duration::from_millis(300));
    let n = logs_of(&mut c, "source.broken")
        .into_iter()
        .filter(|e| e["id"] == json!(id))
        .count();
    assert_eq!(n, 1, "one source.broken per break");
}

// ---------------------------------------------------------------- crash policy

/// A real-clock synthetic-scene server (`extra` args, `envs` added to its environment).
fn scene_serve_real_env(extra: &[&str], envs: &[(&str, &Path)]) -> Option<Serve> {
    let mut srv = scene_serve(&[])?;
    let serial = srv._serial.take();
    drop(srv);
    let mut env = vec![("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", Path::new("1"))];
    env.extend_from_slice(envs);
    let mut args = vec!["--clock", "real"];
    args.extend_from_slice(extra);
    Some(Serve::spawn_env(new_root(), &args, &env, serial))
}

/// `name`'s `all` window in the `frames` probe result `f`.
fn frames_window(f: &Value, name: &str) -> Value {
    f["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["name"] == name)
        .unwrap_or_else(|| panic!("no {name}: {f}"))["all"]
        .clone()
}

/// A scene worker killed again and again (3 restarts, then broken) never touches another
/// output: VIRTUAL-1's video keeps presenting a new frame every frame (content redraw policy:
/// one present per new video frame — measured against its own baseline window), its
/// `time_pos` advances at 1×, its gains/paused/loop and what VIRTUAL-1 shows never change,
/// and the loop never stalls (`max_busy` ≤ 5 ms around the kills, restarts and the break; with the
/// render worker off — the video rendering on the loop — ≤ 5 ms over its own no-kill maximum).
#[test]
fn crash_never_touches_other_outputs() {
    let Some(srv) = scene_serve_real_env(&["--redraw-policy", "content"], &[]) else {
        return;
    };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["source.", "worker."]}));
    let clip = ensure_clip("frame_index_120", ClipSpec::FrameIndex { frames: 120 });
    let v = create_src(&mut c, json!({"path": s(&clip), "loop": true}));
    c.ok("set", json!({"path": "lay:VIRTUAL-1:main.content", "value": v}));
    let sc = create_scene(&mut c, "api-t10-iso", &synth(Pattern::FrameIndex), json!({}));
    c.ok("set", json!({"path": "lay:VIRTUAL-2:main.content", "value": sc}));
    wait_playing(&mut c, &v, 0.5);
    wait_playing(&mut c, &sc, 0.5);
    let keep = |n: &Value| {
        json!({"gain": n["gain"], "gain_effective_db": n["gain_effective_db"],
               "paused": n["paused"], "loop": n["loop"], "speed": n["speed"]})
    };
    let before = keep(&c.ok("state", json!({}))["graph"][&v]);
    let frames = |c: &mut Client| {
        let f = c.ok("probe", json!({"name": "frames", "args": {"reset": true}}));
        frames_window(&f, "VIRTUAL-1")
    };
    frames(&mut c);
    std::thread::sleep(Duration::from_millis(1500));
    let base = frames(&mut c);
    println!("VIRTUAL-1 baseline: {base}");
    // The loop's own worst stretch without kills, over as long as the kills take: with the
    // render worker off the video renders ON the loop (`docs/player/modules/sources.md` § Render worker), several ms
    // per frame, and a kill's handling lands in the same tick — then the plan's 5 ms is what the
    // kills may ADD to that stretch; with it on, nothing over 5 ms at all.
    let worker_on = !c.ok("probe", json!({"name": "sources"}))["render_worker"].is_null();
    c.ok("probe", json!({"name": "loop", "args": {"reset": true}}));
    std::thread::sleep(Duration::from_millis(4800));
    let base_busy = c.ok("probe", json!({"name": "loop"}))["max_busy_ms"]
        .as_f64()
        .unwrap();
    let busy_bound = if worker_on {
        5.0
    } else {
        base_busy + 5.0
    };
    c.ok("probe", json!({"name": "loop", "args": {"reset": true}}));
    c.drain_events(); // its open/ready/flowing: only what the kills cause counts below
    let mut tps: Vec<(Instant, f64)> = Vec::new();
    let mut windows = Vec::new();
    let mut kills = 0;
    loop {
        let w = worker_of(&mut c, &sc);
        if w["state"] == "broken" {
            break;
        }
        assert!(kills < 4, "still not broken after {kills} kills: {w}");
        let pid = w["pid"].as_u64().expect("a live worker");
        unsafe { libc::kill(pid as i32, libc::SIGKILL) };
        kills += 1;
        // The restart (or the break) runs meanwhile; VIRTUAL-1 is sampled throughout.
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(1200) {
            tps.push((Instant::now(), f64_of(&mut c, &format!("{v}.time_pos")).unwrap()));
            std::thread::sleep(Duration::from_millis(20));
        }
        windows.push(frames(&mut c));
    }
    let busy = c.ok("probe", json!({"name": "loop"}))["max_busy_ms"]
        .as_f64()
        .unwrap();
    println!(
        "{kills} kills; loop max busy {busy:.2} ms (without kills {base_busy:.2}, render worker {worker_on}); VIRTUAL-1 windows: {windows:?}"
    );
    assert_eq!(kills, 4, "3 restarts, then broken");
    let fps = |w: &Value| w["fps"].as_f64().unwrap();
    let max_ms = |w: &Value| w["max_ms"].as_f64().unwrap();
    for w in &windows {
        assert!(
            (fps(w) - fps(&base)).abs() <= 2.0,
            "VIRTUAL-1 presented {} frames/s around a kill, {} before",
            fps(w),
            fps(&base)
        );
        // No frame held longer than in the baseline window (+ one 60 Hz tick of jitter).
        assert!(
            max_ms(w) <= max_ms(&base).max(2.0 * 1000.0 / 60.0) + 1000.0 / 60.0 + 1.0,
            "VIRTUAL-1 held a frame {} ms around a kill (baseline max {} ms)",
            max_ms(w),
            max_ms(&base)
        );
    }
    for p in tps.windows(2) {
        let (dw, dt) = (
            p[1].0.duration_since(p[0].0).as_secs_f64(),
            p[1].1 - p[0].1,
        );
        // A looping 4 s clip: a wrap is the only way back.
        if dt < -3.0 {
            continue;
        }
        assert!(
            dt >= 0.0 && dt <= dw + 0.1,
            "VIRTUAL-1's time_pos {:.3} → {:.3} in {dw:.3} s",
            p[0].1,
            p[1].1
        );
    }
    let advanced: f64 = tps
        .windows(2)
        .map(|p| p[1].1 - p[0].1)
        .filter(|d| *d >= 0.0)
        .sum();
    let wall = tps.last().unwrap().0.duration_since(tps[0].0).as_secs_f64();
    assert!(
        (advanced - wall).abs() <= 0.25,
        "VIRTUAL-1 played {advanced:.2} s in {wall:.2} s"
    );
    assert!(
        busy <= busy_bound,
        "loop max busy {busy} ms around the kills (bound {busy_bound}, without kills {base_busy})"
    );
    let st = c.ok("state", json!({}));
    assert_eq!(keep(&st["graph"][&v]), before, "VIRTUAL-1's source was touched");
    assert_eq!(st["graph"]["lay:VIRTUAL-1:main"]["content"], json!(v));
    let evs = c.drain_events();
    let touched: Vec<&Value> = evs
        .iter()
        .filter(|e| e["id"] == json!(v) && e["event"] != "source.position")
        .collect();
    assert!(touched.is_empty(), "events about VIRTUAL-1's source: {touched:?}");
}

/// The hang timeout is the `LIASCAPE_SCENE_WORKER_HANG_MS` knob (300 here; else 2 s): a worker that
/// stops answering (`hang_after_ms`) is seen as hung within it, SIGKILLed, gone, and restarted
/// — the frame held, then playing on from it. Without the knob: `waited_ms` ≈ 2000.
#[test]
fn hang_is_killed_and_restarted() {
    let Some(srv) = scene_serve_real_env(&[], &[("LIASCAPE_SCENE_WORKER_HANG_MS", Path::new("300"))])
    else {
        return;
    };
    let mut c = srv.client();
    let sp = SyntheticSpec {
        hang_after_ms: Some(1500),
        ..synth(Pattern::FrameIndex)
    };
    let id = create_scene(&mut c, "api-t10-hang", &sp, json!({}));
    show_all(&mut c, &id);
    wait_playing(&mut c, &id, 0.2);
    let pid = worker_of(&mut c, &id)["pid"].as_u64().unwrap();
    let hung = wait_for(Duration::from_secs(5), "worker.hung", || {
        logs_of(&mut c, "worker.hung")
            .into_iter()
            .find(|e| e["id"] == json!(id))
    });
    let waited = hung["waited_ms"].as_f64().unwrap();
    println!("hung after {waited} ms: {hung}");
    assert_eq!(hung["pid"], json!(pid), "{hung}");
    assert!(
        (300.0..600.0).contains(&waited),
        "hang seen after {waited} ms (LIASCAPE_SCENE_WORKER_HANG_MS=300)"
    );
    let restart = wait_for(Duration::from_secs(5), "worker.restart", || {
        logs_of(&mut c, "worker.restart")
            .into_iter()
            .find(|e| e["id"] == json!(id))
    });
    assert_eq!(restart["prev_pid"], json!(pid), "{restart}");
    assert!(
        restart["why"].as_str().is_some_and(|w| w.contains("hung")),
        "{restart}"
    );
    let held = worker_of(&mut c, &id)["latched_t"].as_f64().unwrap();
    wait_for(Duration::from_secs(5), "frames from the new worker", || {
        let w = worker_of(&mut c, &id);
        (w["pid"].as_u64().is_some_and(|p| p != pid)
            && w["latched_t"].as_f64().is_some_and(|t| t > held + 0.1))
        .then_some(())
    });
    assert!(!pid_alive(pid), "the hung worker is gone");
    assert!(worker_of(&mut c, &id)["last_error"].is_null());
}

/// Past the restart budget (3 within 60 s) a scene is broken: ONE `source.broken {restarts:
/// 3}`, a crash record with every field (scene id, source id, path, reason, signal, restarts,
/// total, uptime, wall time, the worker's last log lines), a `source.error` naming it,
/// `broken` observed, no worker and no further spawn — and a single wallpaper keeps its last
/// frame (it played before each crash), silent (no worker, no stream).
#[test]
fn broken_after_three_restarts_in_60s() {
    let Some(srv) = scene_serve_real_env(&[], &[]) else {
        return;
    };
    let mut c = srv.client();
    let png = common::solid_png("api-t10-preview", [0, 255, 0]);
    let sp = SyntheticSpec {
        crash_after_ms: Some(700),
        rgb: [255, 0, 0],
        ..synth(Pattern::Solid)
    };
    let id = create_scene(&mut c, "api-t10-broken-1234567", &sp, json!({"preview": s(&png)}));
    show_all(&mut c, &id);
    let ev = wait_for(Duration::from_secs(20), "source.broken", || {
        logs_of(&mut c, "source.broken")
            .into_iter()
            .find(|e| e["id"] == json!(id))
    });
    assert_eq!(ev["restarts"], json!(3), "{ev}");
    assert_eq!(ev["signal"], json!(libc::SIGABRT), "{ev}");
    assert_eq!(ev["total_restarts"], json!(3), "{ev}");
    assert_eq!(ev["shows"], json!("last_frame"), "{ev}");
    let rec: Value = serde_json::from_slice(
        &std::fs::read(ev["record"].as_str().expect("record path")).expect("the record"),
    )
    .unwrap();
    println!("record: {rec}");
    assert_eq!(rec["scene_id"], json!("api-t10-broken-1234567"), "{rec}");
    assert_eq!(rec["id"], json!(id), "{rec}");
    assert_eq!(rec["path"], ev["path"], "{rec}");
    assert_eq!(rec["signal"], json!(libc::SIGABRT), "{rec}");
    assert_eq!(rec["restarts"], json!(3), "{rec}");
    assert_eq!(rec["total_restarts"], json!(3), "{rec}");
    assert!(rec["uptime_ms"].as_f64().is_some_and(|u| u >= 600.0), "{rec}");
    assert!(rec["t_wall"].as_str().is_some_and(|t| t.contains('T')), "{rec}");
    assert!(
        rec["reason"].as_str().is_some_and(|r| r.contains("3 restarts within 60 s")),
        "{rec}"
    );
    let tail: Vec<&str> = rec["log_tail"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(tail.iter().any(|l| l.contains("stub: crashing")), "{tail:?}");
    assert!(tail.iter().any(|l| l.contains("restart 3")), "{tail:?}");
    let err = logs_of(&mut c, "source.error")
        .into_iter()
        .find(|e| e["id"] == json!(id))
        .expect("a source.error");
    assert!(
        err["reason"].as_str().is_some_and(|r| r.contains("broken")),
        "{err}"
    );
    std::thread::sleep(Duration::from_millis(500));
    let st = c.ok("state", json!({}));
    assert_eq!(st["graph"][&id]["broken"], json!(true), "{}", st["graph"][&id]);
    let w = worker_of(&mut c, &id);
    assert_eq!(w["state"], "broken", "{w}");
    assert!(w["pid"].is_null(), "{w}");
    let spawned = logs_of(&mut c, "worker.spawned")
        .into_iter()
        .filter(|e| e["id"] == json!(id))
        .count();
    assert_eq!(spawned, 4, "the first worker + 3 restarts, nothing after the break");
    let n = logs_of(&mut c, "source.broken")
        .into_iter()
        .filter(|e| e["id"] == json!(id))
        .count();
    assert_eq!(n, 1, "one source.broken");
    let p = srv.path("t10-broken.png");
    c.ok("capture", json!({"target": "out:VIRTUAL-1", "path": s(&p)}));
    near(png_pixel(&p, 320, 180), [255, 0, 0], 2, "the last frame, not the preview");
}

/// A button pressed on a scene and let go where the scene isn't (a letterbox bar; its screen shows
/// another wallpaper by then, the scene still on the other screen) is let go for the scene too.
#[test]
fn a_button_let_go_off_the_scene_reaches_it() {
    let Some(srv) = scene_serve(&[]) else { return };
    let mut c = srv.client();
    let id = create_scene(&mut c, "api-ptr-letgo", &synth(Pattern::PointerDot), json!({}));
    show_all(&mut c, &id);
    let point = |c: &mut Client, out: &str, x: i32, buttons: u32| -> Value {
        c.ok("headless.pointer", json!({"output": out, "x": x, "y": 90, "buttons": buttons}));
        for _ in 0..3 {
            c.step(16);
        }
        worker_of(c, &id)["pointer"].clone()
    };
    c.step(16);
    c.step(16);
    let down = point(&mut c, "VIRTUAL-1", 160, 1);
    assert_eq!(down[2], json!(1), "pressed: {down}");
    let bar = point(&mut c, "VIRTUAL-1", -5, 1);
    assert_eq!(bar, down, "dragged off the picture, still held");
    let up = point(&mut c, "VIRTUAL-1", -5, 0);
    assert_eq!(up, json!([down[0], down[1], 0]), "let go off the picture");

    let down = point(&mut c, "VIRTUAL-2", 160, 1);
    assert_eq!(down[2], json!(1), "pressed on VIRTUAL-2: {down}");
    let other = create_scene(&mut c, "api-ptr-letgo-b", &synth(Pattern::PointerDot), json!({}));
    c.ok("set", json!({"path": "lay:VIRTUAL-2:main.content", "value": other}));
    let up = point(&mut c, "VIRTUAL-2", 160, 0);
    assert_eq!(up, json!([down[0], down[1], 0]), "let go over VIRTUAL-2's new wallpaper");

    // a press still waiting for its frame: let go where it was made, no drag from there to an older one
    let send = |c: &mut Client, x: i32, buttons: u32| {
        c.ok("headless.pointer", json!({"output": "VIRTUAL-1", "x": x, "y": 90, "buttons": buttons}));
    };
    send(&mut c, 160, 1);
    send(&mut c, 160, 0);
    send(&mut c, 200, 1);
    send(&mut c, -5, 0);
    for _ in 0..6 {
        c.step(16);
    }
    let up = worker_of(&mut c, &id)["pointer"].clone();
    assert_eq!(up, json!([600.0, 270.0, 0]), "let go at the newest press");
}

/// Mouse on: `headless.pointer` over an output reaches the scene in its own coordinates (the
/// pointer_dot scene draws its dot there), and during a fade both sides see it.
#[test]
fn pointer_reaches_scene_in_source_coords() {
    let Some(srv) = scene_serve(&[]) else { return };
    let mut c = srv.client();
    let dot = SyntheticSpec {
        pattern: Pattern::PointerDot,
        rgb: [255, 0, 0],
        rgb2: [0, 0, 255],
        ..SyntheticSpec::default()
    };
    let a = create_scene(&mut c, "api-ptr-a", &dot, json!({}));
    show_all(&mut c, &a);
    c.step(16);
    c.step(16);
    // VIRTUAL-1 is 640×360 showing a 1920×1080 scene (exported 640×360): (160, 90) on the
    // output = (480, 270) in the scene's native pixels = (160, 90) in the export.
    let r = c.ok(
        "headless.pointer",
        json!({"output": "VIRTUAL-1", "x": 160, "y": 90}),
    );
    assert_eq!(r["scenes"], json!([a]), "{r}");
    c.step(16);
    c.step(16);
    assert_eq!(worker_of(&mut c, &a)["pointer"], json!([480.0, 270.0, 0]));
    let p = srv.path("ptr-a.png");
    c.ok("capture", json!({"target": a, "path": s(&p)}));
    near(
        png_pixel(&p, 160, 90),
        [255, 0, 0],
        0,
        "the dot under the pointer",
    );
    near(
        png_pixel(&p, 160 + 14, 90),
        [255, 0, 0],
        0,
        "inside its radius",
    );
    near(png_pixel(&p, 480, 270), [0, 0, 255], 0, "elsewhere");
    // A fade to another scene: both sides get the pointer.
    let dir_b = common::synthetic_scene("api-ptr-b", &dot);
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"kind": "scene", "path": s(&dir_b)},
               "effect_id": "fade", "duration_ms": 5000}),
    );
    let b = r["to"].as_str().unwrap().to_string();
    for _ in 0..6 {
        c.step(16);
    }
    let r = c.ok(
        "headless.pointer",
        json!({"output": "VIRTUAL-1", "x": 480, "y": 270}),
    );
    let mut reached: Vec<String> = serde_json::from_value(r["scenes"].clone()).unwrap();
    reached.sort();
    let mut want = vec![a.clone(), b.clone()];
    want.sort();
    assert_eq!(reached, want, "both sides of the fade");
    c.step(16);
    c.step(16);
    for id in [&a, &b] {
        let p = srv.path(&format!("ptr-{id}.png"));
        c.ok("capture", json!({"target": id, "path": s(&p)}));
        near(
            png_pixel(&p, 480, 270),
            [255, 0, 0],
            0,
            &format!("{id}: dot"),
        );
        near(
            png_pixel(&p, 160, 90),
            [0, 0, 255],
            0,
            &format!("{id}: moved"),
        );
    }
    // A point outside the output's picture reaches nobody (VIRTUAL-2 is 320×180).
    let r = c.ok(
        "headless.pointer",
        json!({"output": "VIRTUAL-2", "x": -5, "y": 10}),
    );
    assert_eq!(r["scenes"], json!([]));
}

/// A press and its release between two frames (a quick click at a low "Scene frame rate") are both seen:
/// one frame with the button down, the next with it up.
#[test]
fn a_click_between_two_frames_reaches_the_scene() {
    let Some(srv) = scene_serve(&[]) else { return };
    let mut c = srv.client();
    let id = create_scene(&mut c, "api-ptr-click", &synth(Pattern::PointerDot), json!({}));
    show_all(&mut c, &id);
    c.step(16);
    let buttons = |c: &mut Client, b: u32| {
        c.ok(
            "headless.pointer",
            json!({"output": "VIRTUAL-1", "x": 160, "y": 90, "buttons": b}),
        );
    };
    buttons(&mut c, 0);
    c.step(16);
    c.step(16);
    buttons(&mut c, 1);
    buttons(&mut c, 0);
    let dot = |c: &mut Client, what: &str| {
        c.step(16);
        let p = srv.path("ptr-click.png");
        c.ok("capture", json!({"target": id, "path": s(&p)}));
        (png_pixel(&p, 160, 90), what.to_string())
    };
    let (px, what) = dot(&mut c, "the press (the dot inverted)");
    near(px, [0, 255, 255], 0, &what);
    let (px, what) = dot(&mut c, "the release");
    near(px, [255, 0, 0], 0, &what);
}

/// The cursorripple fix's player side: a pointer that **entered** the output (Wayland `enter`)
/// goes to the worker as a jump — Wallpaper Engine sees the cursor on the whole desktop, so it
/// never jumps there and its ripple strokes no line along one — and a move after it doesn't;
/// the worker is told the rate the outputs ask for (`Rate`, what the scene's simulation effects
/// step at), not a throttled one. (unpatched: no jump, no rate — an entering pointer stroked a
/// saturated line from where it left)
#[test]
fn pointer_enter_is_a_jump_and_rate_is_the_demand() {
    let Some(srv) = scene_serve(&[]) else { return };
    let mut c = srv.client();
    let id = create_scene(&mut c, "api-ptr-jump", &synth(Pattern::PointerDot), json!({}));
    show_all(&mut c, &id);
    c.step(16);
    c.step(16);
    let w = worker_of(&mut c, &id);
    assert_eq!(w["pointer_jumps"], json!(0), "{w}");
    assert!(
        w["rate_sent"].as_f64().is_some_and(|r| r > 0.0) && w["rate_sent"] == w["fps_target"],
        "the outputs' rate went to the worker: {w}"
    );
    c.ok(
        "headless.pointer",
        json!({"output": "VIRTUAL-1", "x": 10, "y": 20, "entered": true}),
    );
    c.ok(
        "headless.pointer",
        json!({"output": "VIRTUAL-1", "x": 160, "y": 90}),
    );
    c.step(16);
    c.step(16);
    let w = worker_of(&mut c, &id);
    assert_eq!(w["pointer_jumps"], json!(1), "the enter is a jump, the move isn't: {w}");
    assert_eq!(w["pointer"], json!([480.0, 270.0, 0]));
}

/// A freshly loaded scene's first pointer is a move from the top-left corner, as in WE (its
/// `g_PointerPositionLast` starts at 0 0, so cursorripple strokes water from the corner to the
/// cursor on the first frame: `docs/player/spikes/we-lwe-gap-audit.md` C6): the pointer, which
/// maps into the scene only once its Ready gives the native size, reaches it before its first
/// tick, as no jump. A worker restarted over a shown picture is placed there (a jump): WE never
/// restarts a scene mid-play.
#[test]
fn a_fresh_scenes_first_pointer_is_a_move_a_restarts_a_jump() {
    let Some(srv) = scene_serve(&[]) else { return };
    let mut c = srv.client();
    // the pointer is over the output before the scene exists (it can't map into it yet)
    c.ok(
        "headless.pointer",
        json!({"output": "VIRTUAL-1", "x": 160, "y": 90, "entered": true}),
    );
    c.step(16);
    let id = create_scene(&mut c, "api-ptr-first", &synth(Pattern::PointerDot), json!({}));
    show_all(&mut c, &id);
    let t = Instant::now();
    let w = loop {
        c.step(16);
        let w = worker_of(&mut c, &id);
        if w["ready"] == json!(true) {
            break w;
        }
        assert!(t.elapsed() < Duration::from_secs(10), "never ready: {w}");
    };
    assert_eq!(w["pointer"], json!([480.0, 270.0, 0]), "placed before its first frame: {w}");
    assert_eq!(w["pointer_jumps"], json!(0), "the first position is a move, not a jump: {w}");
    assert_eq!(w["pointer_from_corner"], json!(1), "sent before the first tick: {w}");
    let pid = w["pid"].as_u64().unwrap();
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
    let t = Instant::now();
    let w = loop {
        c.step(16);
        let w = worker_of(&mut c, &id);
        if w["pid"].as_u64() != Some(pid) && w["pointer_jumps"] == json!(1) {
            break w;
        }
        assert!(t.elapsed() < Duration::from_secs(15), "a restart placed at the pointer: {w}");
    };
    assert_eq!(w["pointer"], json!([480.0, 270.0, 0]), "{w}");
    assert_eq!(w["pointer_from_corner"], json!(1), "a restart is no fresh load: {w}");
}

/// WE's `fps` (decoded from wallpaper64.exe's render loop; `docs/decisions.md` § Default
/// `scene_fps` to WE's own `fps` (15), not capped by the refresh rate): a scene ticks at
/// `out:<c>.scene_fps` even above the output's refresh — WE sleeps to `fps` and presents without
/// vsync — and its simulations step at that rate (`rate_sent`); the default is WE's own 15.
#[test]
fn scene_fps_is_wes_rate_above_the_refresh() {
    let Some(srv) = scene_serve(&[]) else { return };
    let mut c = srv.client();
    let id = create_scene(&mut c, "api-fps-we", &synth(Pattern::PointerDot), json!({}));
    show_all(&mut c, &id);
    c.step(16);
    c.step(16);
    let w = worker_of(&mut c, &id);
    assert_eq!(w["fps_target"], json!(15.0), "WE's default fps: {w}");
    assert_eq!(w["rate_sent"], json!(15.0), "{w}");
    c.ok("set", json!({"path": "out:*.scene_fps", "value": 240}));
    c.step(16);
    c.step(16);
    let w = worker_of(&mut c, &id);
    assert_eq!(w["fps_target"], json!(240.0), "not capped by the 60 Hz refresh: {w}");
    assert_eq!(w["rate_sent"], json!(240.0), "{w}");
}

/// The scene properties' worker side: `scene_props` (name → value) is applied at open and
/// live (`wp_project_property_set_*` through the protocol; synthetic: `rgb`), same worker; an
/// unknown property is reported, not fatal.
#[test]
fn scene_props_apply_at_open_and_live() {
    let Some(srv) = scene_serve(&[]) else { return };
    let mut c = srv.client();
    let id = create_scene(
        &mut c,
        "api-props",
        &synth(Pattern::Solid),
        json!({"scene_props": {"rgb": [0, 0, 255]}}),
    );
    show_all(&mut c, &id);
    c.step(16);
    c.step(16);
    let cap = |c: &mut Client, n: &str| {
        let p = srv.path(n);
        c.ok("capture", json!({"target": id, "path": s(&p)}));
        png_pixel(&p, 100, 100)
    };
    near(cap(&mut c, "props0.png"), [0, 0, 255], 0, "applied at open");
    let pid = worker_of(&mut c, &id)["pid"].clone();
    c.ok(
        "set",
        json!({"path": format!("{id}.scene_props"), "value": {"rgb": [0, 255, 0]}}),
    );
    c.step(16);
    c.step(16);
    near(cap(&mut c, "props1.png"), [0, 255, 0], 0, "live");
    let w = worker_of(&mut c, &id);
    assert_eq!(w["pid"], pid, "same worker");
    assert_eq!(w["properties"]["rgb"]["ok"], json!(true), "{w}");
    c.ok(
        "set",
        json!({"path": format!("{id}.scene_props"),
               "value": {"rgb": [0, 255, 0], "no_such": 1}}),
    );
    c.step(16);
    c.step(16);
    let w = worker_of(&mut c, &id);
    assert_eq!(w["properties"]["no_such"]["ok"], json!(false), "{w}");
    let ev = logs_of(&mut c, "scene.property");
    assert!(
        ev.iter()
            .any(|e| e["name"] == json!("no_such") && e["ok"] == json!(false)),
        "{ev:?}"
    );
    near(cap(&mut c, "props2.png"), [0, 255, 0], 0, "still playing");
    assert_eq!(
        get(&mut c, &format!("{id}.ready"))["result"]["value"],
        json!(true)
    );
}

// ------------------------------------------------- scene_dir (a preset over its base scene)

/// An empty folder under the server's root standing for a preset item (its own identity; the
/// worker loads the base scene named by `scene_dir`).
fn preset_dir(srv: &Serve, name: &str) -> PathBuf {
    let d = srv.path(&format!("presets/{name}"));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A scene source whose `path` is an (empty) preset folder and whose `scene_dir` is the synthetic
/// base scene plays the base scene's picture with the source's `scene_props`, while everything
/// naming the source names the preset: `get path`, the `workers` probe; `get scene_dir` is the
/// base. Failure it catches: the worker loading `path` (an empty folder → `source.error`).
#[test]
fn scene_dir_plays_under_its_own_path() {
    let Some(srv) = scene_serve(&[]) else { return };
    let mut c = srv.client();
    let preset = preset_dir(&srv, "api-sdir-900000010");
    let base = common::synthetic_scene("api-sdir-base", &synth(Pattern::Solid));
    let id = create_src(
        &mut c,
        json!({"kind": "scene", "path": s(&preset), "scene_dir": s(&base),
               "scene_props": {"rgb": [0, 0, 255]}}),
    );
    show_all(&mut c, &id);
    c.step(16);
    c.step(16);
    let p = srv.path("sdir0.png");
    c.ok("capture", json!({"target": id, "path": s(&p)}));
    near(png_pixel(&p, 100, 100), [0, 0, 255], 0, "the base scene with the props");
    assert_eq!(
        get(&mut c, &format!("{id}.ready"))["result"]["value"],
        json!(true)
    );
    assert_eq!(get(&mut c, &format!("{id}.path"))["result"]["value"], json!(s(&preset)));
    assert_eq!(get(&mut c, &format!("{id}.scene_dir"))["result"]["value"], json!(s(&base)));
    let w = worker_of(&mut c, &id);
    assert_eq!(w["path"], json!(s(&preset)), "the probe names the preset: {w}");
    assert!(
        logs_of(&mut c, "source.ready").iter().any(|e| e["id"] == json!(id)),
        "source.ready"
    );
    let errs: Vec<Value> = logs_of(&mut c, "source.error")
        .into_iter()
        .filter(|e| e["id"] == json!(id))
        .collect();
    assert!(errs.is_empty(), "{errs:?}");
}

/// Two presets of one scene (same `scene_dir`, paths A and B) are two sources: two workers, each
/// output showing its own source's props. Failure it catches: sources keyed by the loaded folder
/// (one worker, one colour).
#[test]
fn two_paths_over_one_scene_dir_are_two_sources() {
    let Some(srv) = scene_serve(&[]) else { return };
    let mut c = srv.client();
    let base = common::synthetic_scene("api-sdir-two", &synth(Pattern::Solid));
    let pa = preset_dir(&srv, "api-sdir-900000011");
    let pb = preset_dir(&srv, "api-sdir-900000012");
    let a = create_src(
        &mut c,
        json!({"kind": "scene", "path": s(&pa), "scene_dir": s(&base),
               "scene_props": {"rgb": [255, 0, 0]}}),
    );
    let b = create_src(
        &mut c,
        json!({"kind": "scene", "path": s(&pb), "scene_dir": s(&base),
               "scene_props": {"rgb": [0, 255, 0]}}),
    );
    c.ok("set", json!({"path": "lay:VIRTUAL-1:main.content", "value": a}));
    c.ok("set", json!({"path": "lay:VIRTUAL-2:main.content", "value": b}));
    for _ in 0..3 {
        c.step(16);
    }
    let pid_a = worker_of(&mut c, &a)["pid"].as_u64().expect("a's worker");
    let pid_b = worker_of(&mut c, &b)["pid"].as_u64().expect("b's worker");
    assert_ne!(pid_a, pid_b, "two workers");
    for (out, want, n) in [("VIRTUAL-1", [255, 0, 0], "sdir-a.png"), ("VIRTUAL-2", [0, 255, 0], "sdir-b.png")] {
        let p = srv.path(n);
        c.ok("capture", json!({"target": format!("out:{out}"), "path": s(&p)}));
        near(png_pixel(&p, 100, 100), want, 0, out);
    }
}

/// Presets of one scene measure their loudness apart: the book keys on `path`, never the loaded
/// folder — both measure at once (each the head of its own measurement), B starts from nothing
/// though A already measured seconds of the same scene, and each report carries its own path.
/// Failure it catches: a book keyed by `scene_dir` (B pending behind A, or B continuing A's seconds).
#[test]
fn presets_of_one_scene_measure_apart() {
    let Some(srv) = loudness_serve("2") else {
        return;
    };
    let mut c = srv.client();
    let tone = tone_scene(1000.0);
    let base = common::synthetic_scene("api-loud-sdir", &tone);
    let pa = preset_dir(&srv, "api-loud-900000013");
    let pb = preset_dir(&srv, "api-loud-900000014");
    let a = create_src(&mut c, json!({"kind": "scene", "path": s(&pa), "scene_dir": s(&base)}));
    c.ok("set", json!({"path": "lay:VIRTUAL-1:main.content", "value": a}));
    let wa = wait_for(Duration::from_secs(15), "a's window report", || {
        loudness_events(&mut c, Some(&a)).into_iter().next()
    });
    assert_eq!(wa["path"], json!(s(&pa)), "{wa}");
    let sa = audible_s(&mut c, &a);
    assert!(sa >= 2.0, "a measured its window: {sa}");
    let t_b = Instant::now();
    let b = create_src(&mut c, json!({"kind": "scene", "path": s(&pb), "scene_dir": s(&base)}));
    let pb0 = loudness_progress(&mut c, &b);
    assert!(
        pb0["seconds"].as_f64().unwrap_or(-1.0) < 1e-6,
        "b shares nothing with a: {pb0}"
    );
    c.ok("set", json!({"path": "lay:VIRTUAL-2:main.content", "value": b}));
    wait_for(Duration::from_secs(10), "b measuring", || {
        (loudness_progress(&mut c, &b)["measuring"] == json!(true)).then_some(())
    });
    assert_eq!(
        loudness_progress(&mut c, &a)["measuring"],
        json!(true),
        "a still measures its own"
    );
    let wb = wait_for(Duration::from_secs(15), "b's window report", || {
        loudness_events(&mut c, Some(&b)).into_iter().next()
    });
    assert_eq!(wb["path"], json!(s(&pb)), "{wb}");
    let since_b = t_b.elapsed().as_secs_f64();
    assert!(
        wb["seconds"].as_f64().unwrap() <= since_b && wb["seed_s"].as_f64().unwrap_or(0.0) < 1e-6,
        "b counts only its own play ({since_b:.1} s since its create): {wb}"
    );
    assert!(audible_s(&mut c, &a) > sa, "a goes on");
    c.ok("destroy", json!({"id": b}));
    c.ok("destroy", json!({"id": a}));
}

/// A live `scene_dir` change is a new worker on the new folder (a new pid, the new picture) under
/// the same `path`, never a crash: no `worker.restart`, no `worker.broken`, no crash record.
#[test]
fn scene_dir_change_is_a_new_worker_not_a_crash() {
    let Some(srv) = scene_serve(&[]) else { return };
    let mut c = srv.client();
    let preset = preset_dir(&srv, "api-sdir-900000015");
    let red = common::synthetic_scene(
        "api-sdir-red",
        &SyntheticSpec { rgb: [255, 0, 0], ..synth(Pattern::Solid) },
    );
    let green = common::synthetic_scene(
        "api-sdir-green",
        &SyntheticSpec { rgb: [0, 255, 0], ..synth(Pattern::Solid) },
    );
    let id = create_src(&mut c, json!({"kind": "scene", "path": s(&preset), "scene_dir": s(&red)}));
    show_all(&mut c, &id);
    c.step(16);
    c.step(16);
    let cap = |c: &mut Client, n: &str| {
        let p = srv.path(n);
        c.ok("capture", json!({"target": id, "path": s(&p)}));
        png_pixel(&p, 100, 100)
    };
    near(cap(&mut c, "sdir-red.png"), [255, 0, 0], 0, "the first base");
    let pid = worker_of(&mut c, &id)["pid"].as_u64().expect("a worker");
    c.ok("set", json!({"path": format!("{id}.scene_dir"), "value": s(&green)}));
    wait_for(Duration::from_secs(10), "the new base's picture", || {
        c.step(16);
        (cap(&mut c, "sdir-green.png")[..3] == [0, 255, 0]).then_some(())
    });
    let w = worker_of(&mut c, &id);
    assert_ne!(w["pid"].as_u64(), Some(pid), "a new worker: {w}");
    assert_eq!(w["path"], json!(s(&preset)), "the same identity: {w}");
    assert_eq!(get(&mut c, &format!("{id}.path"))["result"]["value"], json!(s(&preset)));
    wait_for(Duration::from_secs(5), "the old worker gone", || {
        (!pid_alive(pid)).then_some(())
    });
    assert!(logs_of(&mut c, "worker.restart").is_empty());
    assert!(logs_of(&mut c, "worker.broken").is_empty());
    assert_eq!(crash_files(&srv), 0, "no crash record");
}

/// A preset whose base scene crash-loops breaks under the preset's identity: `source.broken` and
/// the crash record name the preset's folder and id, never the base scene's (the backend marks
/// the preset's card crashed, not the base's).
#[test]
fn scene_dir_crash_record_names_the_preset() {
    let Some(srv) = scene_serve_real_env(&[], &[]) else {
        return;
    };
    let mut c = srv.client();
    let preset = preset_dir(&srv, "api-sdir-900000016");
    let base = common::synthetic_scene(
        "api-sdir-crash-900000017",
        &SyntheticSpec { crash_after_ms: Some(100), ..synth(Pattern::Solid) },
    );
    let id = create_src(&mut c, json!({"kind": "scene", "path": s(&preset), "scene_dir": s(&base)}));
    show_all(&mut c, &id);
    let ev = wait_for(Duration::from_secs(20), "source.broken", || {
        logs_of(&mut c, "source.broken")
            .into_iter()
            .find(|e| e["id"] == json!(id))
    });
    assert_eq!(ev["path"], json!(s(&preset)), "{ev}");
    assert_eq!(ev["scene_id"], json!("api-sdir-900000016"), "{ev}");
    let record = ev["record"].as_str().expect("record path");
    let rec: Value = serde_json::from_slice(&std::fs::read(record).unwrap()).unwrap();
    assert_eq!(rec["path"], json!(s(&preset)), "{rec}");
    assert_eq!(rec["scene_id"], json!("api-sdir-900000016"), "{rec}");
}

/// A 10 s 440 Hz −6 dBFS stereo s16 WAV.
fn tone_wav(path: &Path) {
    let rate = 48_000u32;
    let n = rate * 10;
    let mut b = Vec::with_capacity(44 + n as usize * 4);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + n * 4).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 4).to_le_bytes());
    b.extend_from_slice(&4u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&(n * 4).to_le_bytes());
    for i in 0..n {
        let v = (0.5
            * (2.0 * std::f64::consts::PI * 440.0 * i as f64 / rate as f64).sin()
            * 32767.0) as i16;
        b.extend_from_slice(&v.to_le_bytes());
        b.extend_from_slice(&v.to_le_bytes());
    }
    std::fs::write(path, b).unwrap();
}

/// The `node.name`s of the private PipeWire's nodes.
fn pw_nodes(pw: &PrivatePw) -> Vec<String> {
    let v = pw.dump();
    v.as_array()
        .unwrap()
        .iter()
        .filter_map(|o| o["info"]["props"]["node.name"].as_str().map(str::to_string))
        .collect()
}

/// The visualiser input is the system's audio (a mix of PipeWire playback streams) — a tone
/// played by another app reaches a scene that wants audio input (`input_level`), a scene
/// without the flag gets none, and no capture stream exists while no scene wants one
/// (private PipeWire; SKIP without the binaries).
#[test]
fn visualiser_input_reaches_only_scenes_that_want_it() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    if !PrivatePw::available() {
        println!("SKIP: no pipewire/wireplumber binaries for a private instance");
        return;
    }
    let root = new_root();
    let mut pw = PrivatePw::new(root.join("pw"));
    pw.start();
    let run = pw.run_dir();
    let srv = Serve::spawn_env(
        root.clone(),
        &["--clock", "real"],
        &[
            ("PIPEWIRE_RUNTIME_DIR", run.as_path()),
            ("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", Path::new("1")),
        ],
        Some(serial),
    );
    let mut c = srv.client();
    let has_capture = |pw: &PrivatePw| {
        pw_nodes(pw)
            .iter()
            .any(|n| n.starts_with("liascape-player-visualiser."))
    };
    let b = create_scene(&mut c, "api-vis-b", &synth(Pattern::Solid), json!({}));
    c.ok(
        "set",
        json!({"path": "lay:VIRTUAL-2:main.content", "value": b}),
    );
    wait_playing(&mut c, &b, 0.3);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(worker_of(&mut c, &b)["wants_audio_input"], json!(false));
    assert!(
        !has_capture(&pw),
        "no capture without a scene that wants it"
    );
    let wav = root.join("tone.wav");
    tone_wav(&wav);
    let mut tone = pw.spawn("pw-cat", &["--playback", wav.to_str().unwrap()]);
    let a = create_scene(&mut c, "api-vis-a", &synth(Pattern::InputLevel), json!({}));
    c.ok(
        "set",
        json!({"path": "lay:VIRTUAL-1:main.content", "value": a}),
    );
    let db = wait_for(Duration::from_secs(8), "the tone at the scene", || {
        let w = worker_of(&mut c, &a);
        w["input_dbfs"].as_f64().filter(|d| *d > -30.0)
    });
    println!("visualiser input: {db:.1} dBFS");
    assert!(has_capture(&pw), "a capture stream while A wants input");
    let wb = worker_of(&mut c, &b);
    assert_eq!(wb["input_dbfs"], Value::Null, "B gets none: {wb}");
    let p = srv.path("vis.png");
    c.ok("capture", json!({"target": a, "path": s(&p)}));
    let lvl = png_pixel(&p, 10, 10)[0];
    assert!(lvl > 40, "the input_level scene shows the level: {lvl}");
    // A goes: the capture stops.
    c.ok(
        "set",
        json!({"path": "lay:VIRTUAL-1:main.content", "value": ""}),
    );
    c.ok("destroy", json!({"id": a}));
    wait_for(Duration::from_secs(5), "the capture to stop", || {
        (!has_capture(&pw)).then_some(())
    });
    let _ = tone.kill();
    let _ = tone.wait();
}

// ------------------------------------------------------------ scene audio

/// A synthetic scene that plays a tone (`hz`, −20 dBFS peak → −23 on the bus meter).
fn tone_scene(hz: f64) -> SyntheticSpec {
    SyntheticSpec {
        pattern: Pattern::Solid,
        has_audio: true,
        tone_hz: hz,
        tone_dbfs: -20.0,
        ..SyntheticSpec::default()
    }
}

/// A real-clock server on a private PipeWire (bus up), synthetic scenes allowed.
fn scene_audio_serve(pw: &PrivatePw, root: PathBuf, serial: MutexGuard<'static, ()>) -> Serve {
    scene_audio_serve_at(pw, root, serial, &[])
}

/// [`scene_audio_serve`] with extra `serve` arguments (e.g. `--outputs 1920x1080@144`).
fn scene_audio_serve_at(
    pw: &PrivatePw,
    root: PathBuf,
    serial: MutexGuard<'static, ()>,
    extra: &[&str],
) -> Serve {
    scene_audio_serve_env(pw, root, serial, extra, &[])
}

/// [`scene_audio_serve_at`] with extra environment (`LIASCAPE_WE_ASSETS_DIR` for a real scene).
fn scene_audio_serve_env(
    pw: &PrivatePw,
    root: PathBuf,
    serial: MutexGuard<'static, ()>,
    extra: &[&str],
    envs: &[(&str, &Path)],
) -> Serve {
    let run = pw.run_dir();
    let mut args = vec![
        "--ao",
        "pipewire",
        "--clock",
        "real",
        "--log-level",
        "debug",
    ];
    args.extend_from_slice(extra);
    let mut env = vec![
        ("PIPEWIRE_RUNTIME_DIR", run.as_path()),
        ("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", Path::new("1")),
    ];
    env.extend_from_slice(envs);
    let mut srv = Serve::spawn_env(root, &args, &env, Some(serial));
    // The player's graph thread (the bus and its meter) asks rtkit for real-time like the
    // daemon's; a refusal (the suite's own burst, `common::pw::rt_wait`) is retried the same way.
    let t = Instant::now();
    loop {
        let mut c = srv.client();
        wait_for(Duration::from_secs(5), "bus up and metering", || {
            let b = c.ok("probe", json!({"name": "bus"}));
            (b["state"] == json!("up") && b["meter"]["available"] == json!(true)).then_some(())
        });
        let policy = common::pw::settled_policy(|| player_graph_policy(&mut c));
        if !common::pw::rt_refused_retry("the player's graph thread", policy, t) {
            return srv;
        }
        srv.respawn(&args, &env);
    }
}

/// The player's graph thread's scheduling policy (the bus meter's capture callback runs on
/// it): `other` | `fifo` | `rr`, `None` before its first callback.
fn player_graph_policy(c: &mut Client) -> Option<&'static str> {
    match c.ok("probe", json!({"name": "bus"}))["meter"]["callback_policy"].as_str()? {
        "other" => Some("other"),
        "fifo" => Some("fifo"),
        "rr" => Some("rr"),
        _ => Some("unknown"),
    }
}

/// The recording tests count lost graph cycles at the sink: they need the whole graph
/// real-time (the private daemon's thread and the player's). A SCHED_OTHER graph thread loses
/// cycles to the scheduler under load, wherever they fall — they would be counted as the
/// player's. When rtkit refused for all of `common::pw::rt_wait`: `false`, the test skipped by name,
/// if rtkit's answers prove no real-time place is free on this machine ([`refused_for_no_place`]), else it fails.
#[must_use]
fn rt_graph_or_skip(pw: &PrivatePw, c: &mut Client) -> bool {
    let (daemon, player) = (pw.graph_policy(), player_graph_policy(c));
    println!("graph threads: the private pipewire's {daemon:?}, the player's {player:?}");
    let rt = |p: Option<&str>| matches!(p, Some("rr" | "fifo"));
    if rt(daemon) && rt(player) {
        return true;
    }
    let Err(why) = refused_for_no_place(pw, "a recording needs a real-time graph") else {
        return false;
    };
    panic!(
        "the graph isn't real-time (the private pipewire's thread {daemon:?}, the player's \
         {player:?}): rtkit refused it for {:?}; a recording would count the scheduler's lost cycles ({why})",
        common::pw::rt_wait()
    );
}

/// Skips the test (`Ok`) when a player asks for its graph thread as it should and rtkit has no place: the test's own
/// player asked the system's rtkit unseen, so a second one on the same private PipeWire asks through a stand-in that
/// hands on and keeps the answer (`common::pw::skip_for_full_rtkit`). `Err`: what else it was.
fn refused_for_no_place(pw: &PrivatePw, what: &str) -> Result<(), String> {
    let rtkit = common::pw::FakeRtkit::start().ok_or("no rtkit, or no dbus-daemon for its stand-in")?;
    let run = pw.run_dir();
    let [system_bus, session_bus] = rtkit.env();
    let env = [("PIPEWIRE_RUNTIME_DIR", run.as_path()), system_bus, session_bus];
    let srv = Serve::spawn_env(new_root(), &["--ao", "pipewire", "--clock", "real"], &env, None);
    let mut c = srv.client();
    let pid = c.ok("hello", json!({}))["pid"].as_u64().expect("hello.pid") as u32;
    wait_for(Duration::from_secs(10), "the second player's bus up", || {
        (c.ok("probe", json!({"name": "bus"}))["state"] == json!("up")).then_some(())
    });
    common::pw::settled_policy(|| graph_policy_of(pid));
    common::pw::skip_for_full_rtkit(what, &rtkit, pid)
}

/// The player's own graph thread runs real-time, which the stand-in rtkit's tests of a scene's sound start from.
/// `false`: the test is skipped by name, no real-time place being free on this machine.
#[must_use]
fn player_rt_or_skip(c: &mut Client, rtkit: &common::pw::FakeRtkit) -> bool {
    let policy = player_graph_policy(c);
    if matches!(policy, Some("rr" | "fifo")) {
        return true;
    }
    let pid = c.ok("hello", json!({}))["pid"].as_u64().expect("hello.pid") as u32;
    match common::pw::skip_for_full_rtkit("the player's own graph thread needs real-time first", rtkit, pid) {
        Ok(()) => false,
        Err(why) => panic!("the player's graph thread runs {policy:?}, so it proves nothing about a scene's: {why}"),
    }
}

/// A player started inside an rtkit burst (a session login, many graph clients at once) gets
/// its graph thread refused by `module-rt` (`nofail`: silently SCHED_OTHER). It must notice,
/// say so in `hello.health.realtime` while it's off, and ask rtkit again once the burst window
/// is over — ending real-time within a bound, read off `/proc`, not off the player's word.
/// The refusals come from a stand-in rtkit on a private system bus (`common::pw::FakeRtkit`),
/// which hands the requests made once it stops refusing to the system's rtkit.
#[test]
fn a_graph_thread_refused_real_time_asks_rtkit_again() {
    let Some((serial, root, pw)) = private_pw_without_rt() else {
        return;
    };
    let Some(rtkit) = common::pw::FakeRtkit::start() else {
        println!("SKIP: no rtkit on the system bus, or no dbus-daemon for its stand-in");
        return;
    };
    rtkit.refuse(true);
    let run = pw.run_dir();
    let [system_bus, session_bus] = rtkit.env();
    let env = [("PIPEWIRE_RUNTIME_DIR", run.as_path()), system_bus, session_bus];
    let args = ["--ao", "pipewire", "--clock", "real", "--log-level", "debug"];
    let srv = Serve::spawn_env(root, &args, &env, Some(serial));
    let started = Instant::now();
    let mut c = srv.client();
    let pid = c.ok("hello", json!({}))["pid"].as_u64().expect("hello.pid") as u32;
    wait_for(Duration::from_secs(10), "the bus up", || {
        (c.ok("probe", json!({"name": "bus"}))["state"] == json!("up")).then_some(())
    });
    let threads = common::pw::settled_policy(|| graph_policy_of(pid));
    let refused = refused_by(&rtkit, pid);
    rtkit.refuse(false);
    assert!(
        threads == Some("other") && refused,
        "the player's graph thread wasn't refused by the stand-in rtkit ({:?}, requests {:?}): \
         the test proved nothing",
        common::pw::data_loop_policies(pid),
        rtkit.requests()
    );
    let realtime = |c: &mut Client| c.ok("hello", json!({}))["health"]["realtime"].clone();
    let mut seen_off = None;
    let mut refusals = 0;
    let rt = loop {
        let h = realtime(&mut c);
        if h["state"] == json!("off") && seen_off.is_none() {
            seen_off = Some(h.clone());
        }
        let p = common::pw::data_loop_policies(pid);
        if !p.is_empty() && p.iter().all(|(_, p)| matches!(*p, "rr" | "fifo")) {
            break Some(p);
        }
        if asked_and_refused(&rtkit, pid) > refusals {
            // The player did its part, at its own pace: what is left is the system's to give.
            refusals = asked_and_refused(&rtkit, pid);
            assert_asked_again(&rtkit, pid);
            match common::pw::skip_for_full_rtkit("asked rtkit again, and the system's refused it", &rtkit, pid) {
                Ok(()) => {
                    assert!(seen_off.is_some(), "hello.health.realtime never said `off` while refused");
                    return;
                }
                Err(why) => println!("asked again, refused by the system's rtkit: {why}"),
            }
        }
        if started.elapsed() > Duration::from_secs(75) {
            break None;
        }
        std::thread::sleep(Duration::from_millis(250));
    };
    println!(
        "graph threads after {:.1} s: {rt:?}; health while off: {seen_off:?}",
        started.elapsed().as_secs_f64()
    );
    assert!(
        rt.is_some(),
        "the player's graph thread still runs SCHED_OTHER {:.0} s after rtkit refused it \
         ({:?}): it asked again {} times, each refused by the system's rtkit",
        started.elapsed().as_secs_f64(),
        common::pw::data_loop_policies(pid),
        asked_and_refused(&rtkit, pid)
    );
    assert_asked_again(&rtkit, pid);
    let off = seen_off.expect("hello.health.realtime never said `off` while the graph thread ran SCHED_OTHER");
    assert_eq!(off["ok"], json!(false), "health.realtime while off: {off}");
    wait_for(Duration::from_secs(5), "health.realtime `on` once real-time", || {
        let h = realtime(&mut c);
        (h["state"] == json!("on") && h["ok"] == json!(true)).then_some(())
    });
}

/// The graph threads of process `pid` (`data-loop.*`, read off `/proc`): `rr` once every one runs
/// real-time, `other` while any doesn't, `None` before the first starts.
fn graph_policy_of(pid: u32) -> Option<&'static str> {
    let p = common::pw::data_loop_policies(pid);
    if p.is_empty() {
        None
    } else if p.iter().all(|(_, p)| matches!(*p, "rr" | "fifo")) {
        Some("rr")
    } else {
        Some("other")
    }
}

/// The stand-in rtkit refused a real-time request for a thread of `pid` (`module-rt`'s, as the
/// thread started): the process asked it, not the system's rtkit.
fn refused_by(rtkit: &common::pw::FakeRtkit, pid: u32) -> bool {
    rtkit.requests().iter().any(|r| {
        r.pid == u64::from(pid) && r.method == "MakeThreadRealtimeWithPID" && !r.granted
    })
}

/// Every thread of `pid` the stand-in rtkit refused was asked for again once, past rtkit's 20 s
/// burst window (the watcher's first step) — never retried inside the window, where rtkit would
/// only refuse again. Whether it was granted is the system's rtkit's answer ([`asked_and_refused`]).
fn assert_asked_again(rtkit: &common::pw::FakeRtkit, pid: u32) {
    let mine: Vec<common::pw::RtRequest> = rtkit
        .requests()
        .into_iter()
        .filter(|r| r.pid == u64::from(pid) && r.method == "MakeThreadRealtimeWithPID")
        .collect();
    let mut refused_tids: Vec<u64> = mine.iter().filter(|r| !r.granted).map(|r| r.tid).collect();
    refused_tids.sort_unstable();
    refused_tids.dedup();
    assert!(!refused_tids.is_empty(), "nothing of {pid} was refused: {mine:?}");
    for tid in refused_tids {
        let of: Vec<&common::pw::RtRequest> = mine.iter().filter(|r| r.tid == tid).collect();
        let again = of.windows(2).find(|w| !w[0].granted).map(|w| (w[0].at, w[1]));
        let Some((refused, next)) = again else {
            panic!("thread {tid} of {pid} was never asked for again after its refusal: {mine:?}");
        };
        let after = next.at.saturating_duration_since(refused);
        println!("thread {tid} of {pid} asked for again {:.1} s after its refusal", after.as_secs_f64());
        assert!(
            after >= Duration::from_secs(20),
            "thread {tid} of {pid} asked for again {after:?} after its refusal (granted: {}): \
             inside rtkit's burst window, which only refuses again: {mine:?}",
            next.granted
        );
    }
}

/// How many requests for a thread of `pid` the system's rtkit refused, handed on to it by the stand-in: those past
/// the stand-in's own refusal of the same thread, the first for each.
fn asked_and_refused(rtkit: &common::pw::FakeRtkit, pid: u32) -> usize {
    let (mut seen, mut again) = (std::collections::HashSet::new(), 0);
    for r in rtkit.requests() {
        if r.pid == u64::from(pid) && r.method == "MakeThreadRealtimeWithPID" && !r.granted && !seen.insert(r.tid) {
            again += 1;
        }
    }
    again
}

/// Whether to start the scene `id` again because its sound's graph thread (the worker's own
/// PipeWire stream) runs SCHED_OTHER: rtkit refused it inside a burst the suite made (the worker
/// asks again only past rtkit's 20 s window), and the scheduler's lost cycles under load would
/// read as the scene's own silence. Bounded by `common::pw::rt_wait` from `since`.
fn scene_sound_refused_rt(c: &mut Client, id: &str, since: Instant) -> bool {
    let pid = worker_of(c, id)["pid"].as_u64().expect("the worker's pid") as u32;
    let policy = common::pw::settled_policy(|| graph_policy_of(pid));
    common::pw::rt_refused_retry("the scene worker's sound thread", policy, since)
}

/// A scene whose sound starts inside an rtkit burst (a session login, a playlist's switches)
/// gets its stream's graph thread refused by the worker's `module-rt` (`nofail`: silently
/// SCHED_OTHER), like the player's own. The worker asks rtkit again once the burst window is
/// over, so the scene's sound doesn't lose cycles under load for its whole life — read off
/// `/proc`, not off the worker's word. The refusals come from a stand-in rtkit on a private
/// system bus (`common::pw::FakeRtkit`), which grants the player's own thread at its start and
/// hands the requests made once it stops refusing to the system's rtkit.
#[test]
fn a_scene_workers_sound_thread_refused_real_time_asks_rtkit_again() {
    let Some((serial, root, pw)) = private_pw_without_rt() else {
        return;
    };
    let Some(rtkit) = common::pw::FakeRtkit::start() else {
        println!("SKIP: no rtkit on the system bus, or no dbus-daemon for its stand-in");
        return;
    };
    let srv = scene_audio_serve_env(&pw, root, serial, &[], &rtkit.env());
    let mut c = srv.client();
    if !player_rt_or_skip(&mut c, &rtkit) {
        return;
    }
    rtkit.refuse(true);
    let started = Instant::now();
    let id = playing_tone_scene(&mut c, "api-worker-rt", 1000.0);
    let pid = worker_of(&mut c, &id)["pid"].as_u64().expect("the worker's pid") as u32;
    let threads = common::pw::settled_policy(|| graph_policy_of(pid));
    let refused = refused_by(&rtkit, pid);
    rtkit.refuse(false);
    assert!(
        threads == Some("other") && refused,
        "the worker's sound thread wasn't refused by the stand-in rtkit ({:?}, requests {:?}): \
         the test proved nothing",
        common::pw::data_loop_policies(pid),
        rtkit.requests()
    );
    // While the sound thread runs SCHED_OTHER the player says so: `hello.health.realtime` (the
    // player's own graph thread is granted, so only the scene's sound is off) and the `workers`
    // probe's entry for the scene.
    let (mut seen_health, mut seen_probe) = (None, None);
    let mut refusals = 0;
    let rt = loop {
        let h = c.ok("hello", json!({}))["health"]["realtime"].clone();
        if h["state"] == json!("off") && seen_health.is_none() {
            seen_health = Some(h);
        }
        let w = worker_of(&mut c, &id)["audio"]["realtime"].clone();
        if w["state"] == json!("off") && seen_probe.is_none() {
            seen_probe = Some(w);
        }
        if graph_policy_of(pid) == Some("rr") {
            break Some(common::pw::data_loop_policies(pid));
        }
        if asked_and_refused(&rtkit, pid) > refusals {
            // The player did its part, at its own pace: what is left is the system's to give.
            refusals = asked_and_refused(&rtkit, pid);
            assert_asked_again(&rtkit, pid);
            match common::pw::skip_for_full_rtkit("asked rtkit again, and the system's refused it", &rtkit, pid) {
                Ok(()) => {
                    let named = seen_health.is_some_and(|h| h["scenes"][0]["id"] == json!(id));
                    assert!(named && seen_probe.is_some(), "the scene's sound was never told off while refused");
                    return;
                }
                Err(why) => println!("asked again, refused by the system's rtkit: {why}"),
            }
        }
        if started.elapsed() > Duration::from_secs(75) {
            break None;
        }
        std::thread::sleep(Duration::from_millis(250));
    };
    println!(
        "the worker's graph threads after {:.1} s: {rt:?}; health while off: {seen_health:?}; \
         workers probe while off: {seen_probe:?}",
        started.elapsed().as_secs_f64()
    );
    assert!(
        rt.is_some(),
        "the scene worker's sound thread still runs SCHED_OTHER {:.0} s after rtkit refused it \
         ({:?}): it asked again {} times, each refused by the system's rtkit",
        started.elapsed().as_secs_f64(),
        common::pw::data_loop_policies(pid),
        asked_and_refused(&rtkit, pid)
    );
    assert_asked_again(&rtkit, pid);
    let off = seen_health
        .expect("hello.health.realtime never said `off` while the scene's sound thread ran SCHED_OTHER");
    assert_eq!(off["ok"], json!(false), "health.realtime while off: {off}");
    assert_eq!(
        off["scenes"][0]["id"],
        json!(id),
        "health.realtime doesn't name the scene whose sound is off: {off}"
    );
    assert!(
        off["reason"].as_str().is_some_and(|r| r.contains("scene")),
        "health.realtime's reason doesn't say it is a scene's sound: {off}"
    );
    let probe = seen_probe.expect("the workers probe never showed the scene's sound off");
    assert!(
        probe["off"].as_u64() >= Some(1) && probe["off_for_ms"].is_u64(),
        "workers probe's audio.realtime while off: {probe}"
    );
    // Granted: the line goes away, the compositor's and the scene's.
    wait_for(Duration::from_secs(5), "health.realtime `on` once the scene's sound is real-time", || {
        let h = c.ok("hello", json!({}))["health"]["realtime"].clone();
        (h["state"] == json!("on") && h["ok"] == json!(true) && h["scenes"] == json!([])).then_some(())
    });
    let on = worker_of(&mut c, &id)["audio"]["realtime"].clone();
    assert_eq!(on["state"], json!("on"), "workers probe once granted: {on}");
    assert!(
        bus_db(&mut c, 200.0) > -26.0,
        "the tone still on the bus once real-time"
    );
}

/// `hello.health.realtime` counts each scene whose sound rtkit refused, and only while there is
/// sound to drop out: two refused scenes both count, a muted or paused one doesn't until it is
/// heard again, and a worker's state goes with it when it dies (its successor is granted here) or
/// its scene is destroyed. All inside the watcher's first wait, so nothing but these changes it.
#[test]
fn a_refused_scene_sound_counts_only_while_its_worker_plays_it() {
    let Some((serial, root, pw)) = private_pw_without_rt() else {
        return;
    };
    let Some(rtkit) = common::pw::FakeRtkit::start() else {
        println!("SKIP: no rtkit on the system bus, or no dbus-daemon for its stand-in");
        return;
    };
    let srv = scene_audio_serve_env(&pw, root, serial, &[], &rtkit.env());
    let mut c = srv.client();
    if !player_rt_or_skip(&mut c, &rtkit) {
        return;
    }
    let health = |c: &mut Client| c.ok("hello", json!({}))["health"]["realtime"].clone();
    let off_ids = |h: &Value| -> Vec<String> {
        let mut ids: Vec<String> = h["scenes"]
            .as_array()
            .map(|s| s.iter().filter_map(|x| x["id"].as_str().map(String::from)).collect())
            .unwrap_or_default();
        ids.sort();
        ids
    };
    let expect = |c: &mut Client, what: &str, want: &[&str]| {
        let mut want: Vec<String> = want.iter().map(|s| s.to_string()).collect();
        want.sort();
        let t = Instant::now();
        loop {
            let h = health(c);
            if off_ids(&h) == want && h["ok"] == json!(want.is_empty()) {
                println!("{what}: {h}");
                return;
            }
            assert!(t.elapsed() < Duration::from_secs(5), "{what}: want {want:?} off, got {h}");
            std::thread::sleep(Duration::from_millis(20));
        }
    };

    rtkit.refuse(true);
    let a = playing_tone_scene(&mut c, "api-rt-count-a", 1000.0);
    let b = create_scene(&mut c, "api-rt-count-b", &tone_scene(500.0), json!({}));
    c.ok("set", json!({"path": "lay:VIRTUAL-2:main.content", "value": b}));
    let state = |c: &mut Client, id: &str| worker_of(c, id)["audio"]["realtime"].clone();
    wait_for(Duration::from_secs(10), "both workers' sound threads refused", || {
        [&a, &b].iter().all(|id| state(&mut c, id)["state"] == json!("off")).then_some(())
    });
    rtkit.refuse(false);
    expect(&mut c, "two scenes refused", &[&a, &b]);

    c.ok("set", json!({"path": format!("{b}.gain.mute"), "value": -96.0}));
    expect(&mut c, "one muted", &[&a]);
    c.ok("set", json!({"path": format!("{a}.paused"), "value": true}));
    expect(&mut c, "the other paused", &[]);
    assert_eq!(state(&mut c, &b)["state"], json!("off"), "the workers probe still shows a muted one");
    c.ok("set", json!({"path": format!("{b}.gain.mute"), "value": 0.0}));
    c.ok("set", json!({"path": format!("{a}.paused"), "value": false}));
    expect(&mut c, "both heard again", &[&a, &b]);

    // The dead worker's refusal goes with it: nothing is told until its successor reports (on a slow machine it already has).
    let pid = worker_of(&mut c, &a)["pid"].as_u64().expect("the worker's pid");
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
    let gone = wait_for(Duration::from_secs(5), "the killed worker noticed", || {
        let w = worker_of(&mut c, &a);
        (w["pid"] != json!(pid)).then_some(w)
    });
    let told = &gone["audio"]["realtime"]["state"];
    assert!(told.is_null() || *told == json!("on"), "a dead worker's state is still told: {gone}");
    expect(&mut c, "one worker killed", &[&b]);
    let t = Instant::now();
    while state(&mut c, &a)["state"] != json!("on") {
        if t.elapsed() > Duration::from_secs(10) {
            let pid = worker_of(&mut c, &a)["pid"].as_u64().expect("the worker's pid") as u32;
            match common::pw::skip_for_full_rtkit("the restarted worker's sound needs real-time", &rtkit, pid) {
                Ok(()) => return,
                Err(why) => panic!("the restarted worker's sound never got real-time: {why}"),
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    expect(&mut c, "its successor granted", &[&b]);

    c.ok("destroy", json!({"id": b}));
    expect(&mut c, "the refused scene destroyed", &[]);
}

/// A full rtkit excuses only a process that asked for its graph thread, as rtkit wants it, and was answered busy by the
/// system's: never one that didn't ask, asked for another thread or wrongly, or was refused for anything else.
#[test]
fn only_a_proper_request_answered_busy_is_excused() {
    use common::pw::{RtRequest, refused_as_busy};
    let ask = |pid, tid, system_busy, proper| RtRequest {
        at: Instant::now(),
        method: "MakeThreadRealtimeWithPID",
        pid,
        tid,
        granted: false,
        system_busy,
        proper,
    };
    let good = ask(7, 8, true, true);
    let judge = |r: &[RtRequest]| refused_as_busy(r, 7, &[8]);
    assert_eq!(judge(&[ask(7, 8, false, true), good.clone()]), Ok(()), "refused by the stand-in, then asked again");
    let nice = RtRequest { method: "MakeThreadHighPriorityWithPID", ..good.clone() };
    for (what, r) in [
        ("never asked", vec![]),
        ("asked only for a nice level", vec![nice]),
        ("asked for another thread", vec![ask(7, 9, true, true)]),
        ("asked for another process", vec![ask(6, 8, true, true)]),
        ("asked wrongly", vec![ask(7, 8, true, false)]),
        ("refused for something else", vec![good.clone(), ask(7, 8, false, true)]),
    ] {
        assert!(judge(&r).is_err(), "{what}: excused");
    }
    assert!(refused_as_busy(&[good.clone()], 7, &[8, 9]).is_err(), "one of two threads never asked for: excused");
    assert!(refused_as_busy(&[good], 7, &[]).is_err(), "nothing without real-time: excused");
}

/// On a machine with no real-time place free (a desktop session holding every one rtkit gives a user), a test that
/// needs one is skipped by name, neither a failure of the player's nor a pass: at its set-up (a recording's graph, the
/// player's own thread) and once the player has asked again as it should. Nor does it skip for anything else: a burst
/// that ends, or a run that can't record a skip. The system's rtkit is a stand-in refusing in its words, for this
/// binary's own tests in a process each, so nothing here depends on what the machine has free.
#[test]
fn a_full_rtkit_skips_by_name() {
    let _serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    let (true, Some(rtkit)) = (PrivatePw::available(), common::pw::FakeRtkit::start()) else {
        println!("SKIP: no pipewire/wireplumber, or no rtkit on the system bus, or no dbus-daemon for its stand-in");
        return;
    };
    let window = Duration::from_secs(3);
    rtkit.have_place();
    assert_eq!(rtkit.full(window), None, "a place was free");
    rtkit.refuse(true);
    std::thread::scope(|s| {
        s.spawn(|| {
            std::thread::sleep(Duration::from_millis(1500));
            rtkit.have_place();
        });
        assert_eq!(rtkit.full(window), None, "a burst that ended is no full rtkit");
    });
    rtkit.refuse(true);
    assert!(rtkit.full(window).is_some(), "refused as busy throughout");

    // the child makes its own temp root beside this process's, not in it: its sockets' paths have a length limit
    let tmp = std::env::temp_dir();
    let run = |test: &str, skips: &Path, attempt: &str| {
        let t = Instant::now();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", test, "--nocapture"])
            .env("TMPDIR", tmp.parent().unwrap())
            .env(rtkit.env()[0].0, rtkit.env()[0].1)
            .env("LIASCAPE_TEST_RT_WAIT_S", window.as_secs().to_string())
            .env("LIASCAPE_LOAD_SKIPS", skips)
            .env("NEXTEST_ATTEMPT", attempt)
            .output()
            .unwrap();
        let said = std::fs::read_to_string(skips).unwrap_or_default();
        println!("{test}, try {attempt}: {} in {:.1} s, recorded {said:?}", out.status, t.elapsed().as_secs_f64());
        let all = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        (out.status.success(), said, all)
    };
    for (n, (test, at)) in [
        ("scene_worker_exit_never_skips_bus_cycles", "a recording needs a real-time graph"),
        ("a_refused_scene_sound_counts_only_while_its_worker_plays_it", "the player's own graph thread needs"),
        ("a_graph_thread_refused_real_time_asks_rtkit_again", "asked rtkit again, and the system's refused it"),
    ]
    .into_iter()
    .enumerate()
    {
        let (ok, said, all) = run(test, &tmp.join(format!("skips-{n}")), "1");
        assert!(
            ok && said.lines().count() == 1 && said.contains(&format!(" {test}\t{at}")) && said.contains("no real-time place free"),
            "{test} on a full rtkit: passed {ok}, recorded {said:?}: {all}"
        );
    }
    rtkit.have_place();
    let (ok, said, all) = run("a_refused_scene_sound_counts_only_while_its_worker_plays_it", &tmp.join("skips-other"), "1");
    assert!(
        !ok && said.is_empty() && all.contains("rtkit didn't refuse"),
        "refused real-time for anything but rtkit's limits, a test fails: {said:?}: {all}"
    );
    rtkit.refuse(true);
    let (ok, said, all) = run("scene_worker_exit_never_skips_bus_cycles", &tmp.join("skips-retry"), "2");
    assert!(!ok && said.is_empty() && all.contains("no real-time place free"), "a retry fails and says why: {all}");
}

/// The bus meter's 1 ms samples `[t_ms, dB]` over `[from, to)` (t_mono_ms).
fn meter_samples(c: &mut Client, from: f64, to: f64) -> Vec<(f64, f64)> {
    // An unavailable meter (the bus reconnecting) reads as nothing captured.
    let r = c.call(
        "probe",
        json!({"name": "meter.window", "args": {"from_ms": from, "to_ms": to}}),
    );
    r["result"]["samples"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|p| (p[0].as_f64().unwrap(), p[1].as_f64().unwrap()))
        .collect()
}

/// Power mean (dB) of 1 ms dB samples.
fn power_mean_db(s: &[(f64, f64)]) -> f64 {
    let p = s.iter().map(|(_, db)| 10f64.powf(db / 10.0)).sum::<f64>() / s.len().max(1) as f64;
    10.0 * p.max(1e-14).log10()
}

fn bus_now(c: &mut Client) -> f64 {
    c.ok("probe", json!({"name": "bus"}))["now_ms"]
        .as_f64()
        .unwrap()
}

/// The bus level over the last `ms`: power mean of the meter's 1 ms samples.
fn bus_db(c: &mut Client, ms: f64) -> f64 {
    let now = bus_now(c);
    power_mean_db(&meter_samples(c, now - ms, now))
}

fn has_event(c: &mut Client, kind: &str, pred: impl Fn(&Value) -> bool) -> bool {
    c.ok(
        "logs",
        json!({"kind_prefix": kind, "min_level": "debug", "limit": 10000}),
    )["events"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["kind"] == json!(kind) && pred(e))
}

fn private_pw() -> Option<(MutexGuard<'static, ()>, PathBuf, PrivatePw)> {
    private_pw_of(|pw| pw)
}

/// [`private_pw`] whose daemons leave the user's real-time places alone (`PrivatePw::without_rt`).
fn private_pw_without_rt() -> Option<(MutexGuard<'static, ()>, PathBuf, PrivatePw)> {
    private_pw_of(PrivatePw::without_rt)
}

fn private_pw_of(kind: fn(PrivatePw) -> PrivatePw) -> Option<(MutexGuard<'static, ()>, PathBuf, PrivatePw)> {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return None;
    }
    if !PrivatePw::available() {
        println!("SKIP: no pipewire/wireplumber binaries for a private instance");
        return None;
    }
    let root = new_root();
    let mut pw = kind(PrivatePw::new(root.join("pw")));
    pw.start();
    Some((serial, root, pw))
}

/// A tone scene shown on every output, its tone on the bus.
fn playing_tone_scene(c: &mut Client, name: &str, hz: f64) -> String {
    let id = create_scene(c, name, &tone_scene(hz), json!({}));
    show_all(c, &id);
    wait_for(Duration::from_secs(5), "the tone on the bus", || {
        (bus_db(c, 200.0) > -26.0).then_some(())
    });
    id
}

/// A scene's sound is a PipeWire stream on the player bus — opened with the
/// identity the plan names, linked to `liascape-player-bus`, at the scene's level (a −20 dBFS tone
/// reads −23 on the meter).
#[test]
fn scene_audio_on_bus_with_identity() {
    let Some((serial, root, pw)) = private_pw() else {
        return;
    };
    let srv = scene_audio_serve(&pw, root, serial);
    let mut c = srv.client();
    let id = playing_tone_scene(&mut c, "api-audio-id", 1000.0);
    std::thread::sleep(Duration::from_millis(300));
    let db = bus_db(&mut c, 300.0);
    println!("scene tone on the bus: {db:.2} dB (meter power mean)");
    assert!((db + 23.0).abs() < 3.0, "{db}");
    assert!(
        has_event(&mut c, "source.audio_flowing", |e| e["id"] == json!(id)),
        "the scene reported flowing audio"
    );
    let dump = pw.dump();
    let objs = dump.as_array().unwrap();
    let name = format!("liascape-player-scene.{id}");
    let node = objs
        .iter()
        .find(|o| o["info"]["props"]["node.name"] == json!(name))
        .unwrap_or_else(|| panic!("no {name} node"));
    let props = &node["info"]["props"];
    println!("scene stream props: {props}");
    assert_eq!(props["application.name"], json!("liascape-player"));
    assert_eq!(props["media.role"], json!("Wallpaper"));
    assert_eq!(props["target.object"], json!("liascape-player-bus"));
    // We request 256/48000; PipeWire rewrites the prop to the quantum the graph runs at
    // (every stream here reads the same, the bus's own included).
    assert!(
        props["node.latency"]
            .as_str()
            .is_some_and(|l| l.ends_with("/48000")),
        "{props}"
    );
    assert_eq!(props["state.restore-props"], json!(false));
    assert_eq!(props["state.restore-target"], json!(false));
    let bus = objs
        .iter()
        .find(|o| o["info"]["props"]["node.name"] == json!("liascape-player-bus"))
        .expect("bus sink");
    let linked = objs.iter().any(|o| {
        o["type"] == json!("PipeWire:Interface:Link")
            && o["info"]["output-node-id"] == node["id"]
            && o["info"]["input-node-id"] == bus["id"]
    });
    assert!(linked, "the scene stream is linked to liascape-player-bus");
    let w = worker_of(&mut c, &id);
    println!("worker audio: {}", w["audio"]);
    assert!(w["audio"]["envelope_blocks"].as_u64().unwrap() > 100);
    assert!((w["audio"]["envelope_dbfs"].as_f64().unwrap() + 23.0).abs() < 3.0);
}

/// The bus meter's capture callback runs on PipeWire's real-time data
/// thread (`RT_PROCESS`), never the non-RT `lia-bus` main loop. On `lia-bus` it missed whole
/// graph cycles under load — a timestamp jump, then silent blocks — at exactly the instants
/// a switch loads the machine (a worker spawning, a source torn down): the on-machine matrix
/// saw it in 245 of 301 switches, every one an unmeasured stretch for the dropout detector.
#[test]
fn meter_capture_runs_on_the_rt_data_thread() {
    let Some((serial, root, pw)) = private_pw() else {
        return;
    };
    let srv = scene_audio_serve(&pw, root, serial);
    let mut c = srv.client();
    let meter = wait_for(Duration::from_secs(5), "the meter's first callback", || {
        let m = c.ok("probe", json!({"name": "bus"}))["meter"].clone();
        m["callback_thread"].is_string().then_some(m)
    });
    println!("meter: {meter}");
    assert_ne!(meter["callback_thread"], json!("lia-bus"), "{meter}");
}

/// A gain ramp (`animate gain.user` 0 → −20 dB over 300 ms) reaches the bus smoothly:
/// monotonic, no step, ending at −43. (Flaked ~2/10 until the worker's stream got
/// `RT_PROCESS`: its non-RT callback missed 64-frame cycles under load — a quantum of silence
/// on the bus; docs/player/modules/scene-audio.md § The stream.)
#[test]
fn scene_gain_ramp_reaches_the_bus() {
    let Some((serial, root, pw)) = private_pw() else {
        return;
    };
    let srv = scene_audio_serve(&pw, root, serial);
    let mut c = srv.client();
    let id = playing_tone_scene(&mut c, "api-audio-ramp", 1000.0);
    std::thread::sleep(Duration::from_millis(200));
    let t0 = bus_now(&mut c);
    c.ok(
        "animate",
        json!({"path": format!("{id}.gain.user"), "to": -20.0, "duration_ms": 300}),
    );
    std::thread::sleep(Duration::from_millis(700));
    let s = meter_samples(&mut c, t0 - 50.0, t0 + 600.0);
    // 1 kHz: every 1 ms block is one period — each sample is the level itself. A bin is only
    // a measurement of 10 ms of the bus when the meter captured them contiguously: its own
    // capture runs on the (non-real-time) bus thread and can miss a graph cycle under load —
    // a timestamp gap, and the block across it joins two non-adjacent pieces of the sine
    // (~1 dB off). Such bins are left out (a few at most); a dropout ON the bus is contiguous
    // silence (−96 blocks, no gap) and still fails the monotonic check.
    let contiguous = |c: &[(f64, f64)]| c.windows(2).all(|w| w[1].0 - w[0].0 < 1.5);
    let bins: Vec<f64> = s
        .chunks(10)
        .filter(|c| contiguous(c))
        .map(power_mean_db)
        .collect();
    let gapped = s.chunks(10).count() - bins.len();
    assert!(gapped <= 2, "the meter missed {gapped} of the bins' cycles: {s:?}");
    let rises = bins.windows(2).filter(|w| w[1] > w[0] + 0.5).count();
    let end = power_mean_db(&s[s.len() - 100..]);
    println!(
        "ramp on the bus (10 ms bins): {:?}",
        bins.iter()
            .map(|b| (b * 10.0).round() / 10.0)
            .collect::<Vec<_>>()
    );
    assert_eq!(rises, 0, "monotonic: {bins:?}");
    assert!((end + 43.0).abs() < 3.0, "end {end}");
    let max_step = bins
        .windows(2)
        .map(|w| (w[0] - w[1]).abs())
        .fold(0.0, f64::max);
    assert!(
        max_step < 3.0,
        "a step: largest 10 ms change {max_step:.2} dB"
    );
}

/// `no_audio` is live on a scene: on → silent within 100 ms (the worker's 30 ms gate), off →
/// `source.audio_flowing`, then the tone again; the same worker throughout.
#[test]
fn scene_no_audio_toggle_is_live() {
    let Some((serial, root, pw)) = private_pw() else {
        return;
    };
    let srv = scene_audio_serve(&pw, root, serial);
    let mut c = srv.client();
    let id = playing_tone_scene(&mut c, "api-audio-mute", 1000.0);
    let pid = worker_of(&mut c, &id)["pid"].clone();
    let t_on = bus_now(&mut c);
    c.ok(
        "set",
        json!({"path": format!("{id}.no_audio"), "value": true}),
    );
    std::thread::sleep(Duration::from_millis(400));
    let after = meter_samples(&mut c, t_on + 100.0, t_on + 350.0);
    let loudest = after.iter().map(|s| s.1).fold(-200.0, f64::max);
    println!("no_audio on: loudest 1 ms block 100–350 ms after: {loudest:.1} dB");
    assert!(loudest <= -90.0, "silent within 100 ms: {loudest}");
    let t_off = now_ms(&mut c);
    c.ok(
        "set",
        json!({"path": format!("{id}.no_audio"), "value": false}),
    );
    wait_for(Duration::from_secs(2), "flowing again", || {
        has_event(&mut c, "source.audio_flowing", |e| {
            e["id"] == json!(id) && e["t_mono_ms"].as_f64().unwrap() > t_off
        })
        .then_some(())
    });
    std::thread::sleep(Duration::from_millis(300));
    let db = bus_db(&mut c, 200.0);
    println!("no_audio off: {db:.2} dB");
    assert!((db + 23.0).abs() < 3.0, "{db}");
    assert_eq!(worker_of(&mut c, &id)["pid"], pid, "same worker");
}

/// The radio of Workshop 2922240701 ("Bocchi The Rock! - Ending 1 Scrapbook"): its 14 sound
/// objects as its `scene.json` has them (every one `startsilent`, `single`), its `radio` /
/// `radio_shuffle` / `style_preset` user properties as its `project.json` declares them, and the
/// radio half of its SceneScript as written (`applyUserProperties` → `radioChangeState("play")`
/// → `Track_N.sound.play()`; `update` → `checkRadio` → `isPlaying()` → the next track). The
/// script's host is a group (the real one is a compose layer, which needs WE's assets); each mp3
/// is a 1.5 s 1 kHz tone at −20 dBFS, so the radio moves to the next track within the test.
/// `None` without an ffmpeg that encodes MP3.
fn radio_scene(root: &Path) -> Option<PathBuf> {
    const TRACKS: [(i64, &str, u32); 14] = [
        (4569, "01. Seisyun Complex.mp3", 204),
        (4574, "02. Hitoribocchi Tokyo.mp3", 232),
        (4575, "03. Distortion!!.mp3", 204),
        (4576, "04. Secret Base.mp3", 232),
        (4577, "05. Guitar, Loneliness and Blue Planet.mp3", 229),
        (4578, "06. I Can't Sing A Love Song.mp3", 189),
        (4579, "07. That Band.mp3", 214),
        (4580, "08. Karakara.mp3", 274),
        (4581, "09. The Little Sea.mp3", 224),
        (4582, "10. What Is Wrong With.mp3", 227),
        (4583, "11. Never Forget.mp3", 223),
        (4584, "12. If I Could Be A Constellation.mp3", 258),
        (4585, "13. Flashbacker.mp3", 275),
        (4586, "14. Rockn' Roll, Morning Light Falls on You.mp3", 272),
    ];
    let d = root.join("radio-scene");
    std::fs::create_dir_all(d.join("sounds")).unwrap();
    let tone = d.join("tone.mp3");
    let encoded = Command::new("ffmpeg")
        .args(["-loglevel", "error", "-y", "-f", "lavfi"])
        // both channels at −20 dBFS peak (a mono source would be upmixed 3 dB lower)
        .args(["-i", "aevalsrc=0.1*sin(2*PI*1000*t)|0.1*sin(2*PI*1000*t):s=48000:d=1.5"])
        .args(["-c:a", "libmp3lame", "-b:a", "192k"])
        .arg(&tone)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !encoded {
        return None;
    }
    let mut objects = Vec::new();
    let mut tracks = String::new();
    for (n, (id, file, secs)) in TRACKS.iter().enumerate() {
        std::fs::copy(&tone, d.join("sounds").join(file)).unwrap();
        objects.push(json!({"id": id, "maxtime": 5.0, "mintime": 1.0, "muteineditor": true,
            "name": format!("Track_{}", n + 1), "playbackmode": "single",
            "sound": [format!("sounds/{file}")], "startsilent": true, "volume": 1.0}));
        tracks += &format!("\ttracks.push(new Track({}, {secs}, \"Track_{}\"));\n", n + 1, n + 1);
    }
    std::fs::remove_file(&tone).unwrap();
    let script = RADIO_SCRIPT.replace("\t//<<TRACKS>>\n", &tracks);
    objects.push(json!({"id": 13, "name": "Code", "origin": "960 540 0",
        "visible": {"value": true, "script": script}}));
    let project = json!({"title": "radio", "type": "scene", "file": "scene.json", "general": {"properties": {
        "radio": {"index": 6, "order": 106, "text": "Radio", "type": "bool", "value": false},
        "radio_shuffle": {"condition": "radio.value == true", "index": 7, "order": 107, "text": "Shuffle",
            "type": "bool", "value": false},
        "style_preset": {"index": 1, "order": 101, "text": "Style Preset", "type": "combo", "value": "preset1",
            "options": [{"label": "Band", "value": "preset1"}, {"label": "Radio Dark", "value": "preset100"},
                        {"label": "Radio Light", "value": "preset101"}]}}}});
    let scene = json!({"camera": {"center": "0 0 -1", "eye": "0 0 0", "up": "0 1 0"},
        "general": {"clearcolor": "0 0 0", "orthogonalprojection": {"width": 1920, "height": 1080}},
        "objects": objects});
    std::fs::write(d.join("project.json"), project.to_string()).unwrap();
    std::fs::write(d.join("scene.json"), scene.to_string()).unwrap();
    Some(d)
}

/// The radio half of 2922240701's SceneScript, as written there (the poster, time bar and GIF
/// calls left out: they drive image layers).
const RADIO_SCRIPT: &str = r#"'use strict';
let tracks = null;
let currentTrack = null;
let currentTrackIndex = 0;
let radioPlaylist = null;

class Track
{
	constructor(number, duration, layerName)
	{
		this.number = number;
		this.duration = duration;
		this.sound = thisScene.getLayer(layerName);
		this.timePlayed = 0;
	}
}

export function init(value)
{
	shared.radioChangeState = radioChangeState;
	shared.volume = 50;
	tracks = [];
	//<<TRACKS>>
	return value;
}

export function applyUserProperties(userProperties)
{
	if (userProperties.volume != null) shared.volume = userProperties.volume;
	if (userProperties.style_preset != null) shared.current_preset = userProperties.style_preset;
	if (userProperties.radio_shuffle != null) { shared.radio_shuffle = userProperties.radio_shuffle; radioShuffle(); }
	if (userProperties.radio != null)
	{
		if (shared.radio) radioShuffle();
		shared.radio = userProperties.radio;
		radioChangeState(shared.radio ? "play" : "stop");
		if (shared.radio == false)
		{
			currentTrackIndex = 0;
			currentTrack = null;
		}
	}
}

export function update(value)
{
	var ms = engine.frametime * 1000;
	if (shared.radio) checkRadio(ms);
	return value;
}

function radioChangeState(state, number)
{
	if (radioPlaylist == null) radioShuffle();

	var index = number != null ? getTrackIndexByNumber(number) : currentTrackIndex;

	switch (state)
	{
		case "play":
		{
			if (currentTrack == null || number == null || currentTrack.number != radioPlaylist[index].number)
			{
				radioChangeState("stop");
				currentTrackIndex = index != null ? index : 0;
				currentTrack = radioPlaylist[currentTrackIndex];
				currentTrack.sound.play();
			}
			break;
		}
		case "stop":
		{
			if (currentTrack != null)
			{
				currentTrack.sound.stop();
				currentTrack.timePlayed = 0;
				currentTrack = null;
			}
			break;
		}
		case "next":
		{
			index = currentTrackIndex;
			if (index + 1 < radioPlaylist.length) index++;
			else
			{
				index = 0;
				if (shared.radio_shuffle) radioShuffle();
			}
			radioChangeState("play", radioPlaylist[index].number);
			break;
		}
	}
}

function radioShuffle()
{
	radioPlaylist = [];
	for (const track of tracks)
		radioPlaylist.push(track);

	if (shared.radio_shuffle) shuffleArray(radioPlaylist);

	currentTrackIndex = currentTrack != null ? getTrackIndexByNumber(currentTrack.number) : 0;
}

function getTrackIndexByNumber(number)
{
	for (var i = 0; i < radioPlaylist.length; i++)
	{
		var track = radioPlaylist[i];
		if (currentTrack == null || track.number == number) return i;
	}
}

function checkRadio(ms)
{
	if (currentTrack != null && currentTrack.sound.isPlaying() == false && shared.volume > 0) radioChangeState("next");
	else if (currentTrack != null && currentTrack.sound.isPlaying())
	{
		currentTrack.timePlayed += ms;
	}
}

function shuffleArray(a)
{
	var j, x, i;
	for (i = a.length - 1; i > 0; i--)
	{
		j = Math.floor(Math.random() * (i + 1));
		x = a[i];
		a[i] = a[j];
		a[j] = x;
	}
}
"#;

/// The power mean (dB) of the bus over `[from, to)` ms of the bus clock in `bin` ms bins, each
/// with its count of 1 ms samples. Binned by the samples' times, never by their count: the
/// meter's window takes both ends and its stamps follow the graph's buffers, so 4 s can hold
/// 4001 samples, and counted bins then end in a stray ninth.
fn bus_bins(c: &mut Client, from: f64, to: f64, bin: f64) -> Vec<(f64, usize)> {
    let s = meter_samples(c, from, to);
    let n = ((to - from) / bin).round() as usize;
    (0..n)
        .map(|k| {
            let lo = from + k as f64 * bin;
            let b: Vec<(f64, f64)> = s
                .iter()
                .filter(|p| p.0 >= lo && p.0 < lo + bin)
                .copied()
                .collect();
            (power_mean_db(&b), b.len())
        })
        .collect()
}

/// A scene whose sounds all start silent still gets an audio path: the sound its script starts
/// (2922240701's radio, [`radio_scene`]) is heard on the bus, whether the property that starts it
/// arrives after the load (the user turns the radio on: the load counted no sound) or with it.
/// The worker opens the stream when the scene's first sound object takes its audio slot
/// (`FromWorker::HasAudio`), not only at `Ready`; a gain set while nothing played (Liascape's
/// volume, auto-mute) applies from its first sample; the script's `isPlaying()` moves the radio to
/// the next track; `stop()` silences it.
#[test]
fn a_scene_whose_sounds_all_start_silent_plays_what_its_script_starts() {
    let Some((serial, root, pw)) = private_pw() else {
        return;
    };
    let Some(dir) = radio_scene(&root) else {
        println!("SKIP: no ffmpeg that encodes MP3");
        return;
    };
    let assets = fake_assets(&root);
    let srv = scene_audio_serve_env(
        &pw,
        root,
        serial,
        &[],
        &[("LIASCAPE_WE_ASSETS_DIR", assets.as_path())],
    );
    let mut c = srv.client();
    let has_audio = |c: &mut Client, id: &str| {
        get(c, &format!("{id}.has_audio"))["result"]["value"].clone()
    };
    let ready = |c: &mut Client, id: &str| {
        wait_for(Duration::from_secs(20), "the scene ready", || {
            (get(c, &format!("{id}.ready"))["result"]["value"] == json!(true)).then_some(())
        })
    };
    // Each scene is judged only once its sound's graph thread runs real-time: a fresh one for
    // each refusal, within `common::pw::rt_wait` (`scene_sound_refused_rt`).
    let since = Instant::now();
    let id = loop {
        // Loaded with the radio off (its default): no sound object has played, no stream.
        let id = create_src(&mut c, json!({"kind": "scene", "path": s(&dir)}));
        show_all(&mut c, &id);
        ready(&mut c, &id);
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(has_audio(&mut c, &id), json!(false), "nothing has played yet");
        let now = bus_now(&mut c);
        let window = meter_samples(&mut c, now - 300.0, now);
        assert!(!window.is_empty(), "the meter captured the bus");
        let quiet = power_mean_db(&window);
        assert!(quiet < -90.0, "silent while the radio is off: {quiet}");
        // Liascape's volume lowered while nothing plays, then the user's settings: radio on.
        c.ok(
            "set",
            json!({"path": format!("{id}.gain.user"), "value": -20.0}),
        );
        let t0 = bus_now(&mut c);
        c.ok(
            "set",
            json!({"path": format!("{id}.scene_props"),
                   "value": {"radio": true, "radio_shuffle": true, "style_preset": "preset100"}}),
        );
        wait_for(Duration::from_secs(5), "the radio on the bus", || {
            (bus_db(&mut c, 100.0) > -60.0).then_some(())
        });
        std::thread::sleep(Duration::from_millis(400));
        let now = bus_now(&mut c);
        let heard = meter_samples(&mut c, t0, now);
        let onset = heard.iter().map(|s| s.1).fold(-200.0, f64::max);
        let delay = heard.iter().find(|s| s.1 > -60.0).map(|s| s.0 - t0).unwrap();
        let low = bus_db(&mut c, 300.0);
        println!(
            "radio on after the load at gain.user −20: first sound {delay:.0} ms after the set, {low:.1} dB \
             (loudest 1 ms block since {onset:.1}); worker audio {}",
            worker_of(&mut c, &id)["audio"]
        );
        if scene_sound_refused_rt(&mut c, &id, since) {
            c.ok("destroy", json!({"id": id}));
            std::thread::sleep(Duration::from_millis(300));
            continue;
        }
        assert_eq!(has_audio(&mut c, &id), json!(true), "has_audio once it plays");
        assert!((low + 43.0).abs() < 3.0, "the gain set before it played: {low}");
        assert!(onset < -36.0, "never louder than its gain, from the first sample: {onset}");
        // WE starts it on the frame that runs applyUserProperties; here the stream opens then too
        // (a PipeWire stream and the gain's round trip: tens of ms).
        assert!(delay < 400.0, "the radio starts as the property is set: {delay:.0} ms");
        break id;
    };
    c.ok(
        "set",
        json!({"path": format!("{id}.gain.user"), "value": 0.0}),
    );
    // 1.5 s tracks: past the first one, `isPlaying()` false → the script plays the next.
    std::thread::sleep(Duration::from_millis(100));
    let t1 = bus_now(&mut c);
    std::thread::sleep(Duration::from_millis(4200));
    let bins = bus_bins(&mut c, t1, t1 + 4000.0, 500.0);
    println!(
        "4 s of the radio at gain.user 0 (500 ms bins, 1 ms samples): {:?}",
        bins.iter().map(|b| ((b.0 * 10.0).round() / 10.0, b.1)).collect::<Vec<_>>()
    );
    let covered: usize = bins.iter().map(|b| b.1).sum();
    assert!(covered > 3500, "the meter covered 4 s: {covered} samples, {bins:?}");
    let bins: Vec<f64> = bins.iter().map(|b| b.0).collect();
    assert!(
        bins.iter().all(|b| (b + 23.0).abs() < 3.0),
        "the radio plays track after track at the tone's level: {bins:?}"
    );
    // Off: `stop()` → silent.
    c.ok(
        "set",
        json!({"path": format!("{id}.scene_props"), "value": {"radio": false}}),
    );
    let t2 = bus_now(&mut c);
    std::thread::sleep(Duration::from_millis(600));
    let window = meter_samples(&mut c, t2 + 300.0, t2 + 550.0);
    assert!(!window.is_empty(), "the meter captured the bus after the stop");
    let loudest = window.iter().map(|s| s.1).fold(-200.0, f64::max);
    println!("radio off: loudest 1 ms block 300–550 ms after: {loudest:.1} dB");
    assert!(loudest <= -90.0, "stop() silenced it: {loudest}");
    c.ok("destroy", json!({"id": id}));
    std::thread::sleep(Duration::from_millis(300));
    // The radio on from the load: the script's first tick plays it.
    let since = Instant::now();
    loop {
        let id = create_src(
            &mut c,
            json!({"kind": "scene", "path": s(&dir), "scene_props":
                   {"radio": true, "radio_shuffle": true, "style_preset": "preset100"}}),
        );
        show_all(&mut c, &id);
        ready(&mut c, &id);
        wait_for(Duration::from_secs(5), "the radio on the bus", || {
            (bus_db(&mut c, 100.0) > -30.0).then_some(())
        });
        std::thread::sleep(Duration::from_millis(400));
        let full = bus_db(&mut c, 300.0);
        println!("radio on at the load: {full:.1} dB");
        if scene_sound_refused_rt(&mut c, &id, since) {
            c.ok("destroy", json!({"id": id}));
            std::thread::sleep(Duration::from_millis(300));
            continue;
        }
        assert_eq!(has_audio(&mut c, &id), json!(true));
        assert!((full + 23.0).abs() < 3.0, "{full}");
        break;
    }
}

/// The radio turned on at once after the scene is applied, and 100 ms, 500 ms, 2 s and 10 s after
/// (before its load ends, as its first frame shows, later on): heard within 400 ms of the set, or
/// of the load's end for a set made during the load — never silent until something reloads the
/// scene. A set before the worker's `Start` rides in it (the script plays it in the load); every
/// later one reaches a scene that loaded without sound.
#[test]
fn a_radio_turned_on_right_after_the_scene_is_applied_is_heard_at_once() {
    let Some((serial, root, pw)) = private_pw() else {
        return;
    };
    let Some(dir) = radio_scene(&root) else {
        println!("SKIP: no ffmpeg that encodes MP3");
        return;
    };
    let assets = fake_assets(&root);
    let srv = scene_audio_serve_env(
        &pw,
        root,
        serial,
        &[],
        &[("LIASCAPE_WE_ASSETS_DIR", assets.as_path())],
    );
    let mut c = srv.client();
    let mut late = Vec::new();
    for after_ms in [0u64, 100, 500, 2000, 10_000] {
        // the previous round's radio gone from the bus first: nothing of it counts as heard
        wait_for(Duration::from_secs(5), "a silent bus", || {
            (bus_db(&mut c, 200.0) < -90.0).then_some(())
        });
        let id = create_src(&mut c, json!({"kind": "scene", "path": s(&dir)}));
        show_all(&mut c, &id);
        std::thread::sleep(Duration::from_millis(after_ms));
        let t_set = bus_now(&mut c);
        c.ok(
            "set",
            json!({"path": format!("{id}.scene_props"),
                   "value": {"radio": true, "radio_shuffle": true, "style_preset": "preset100"}}),
        );
        let heard = (|| {
            let end = Instant::now() + Duration::from_secs(20);
            while Instant::now() < end {
                let now = bus_now(&mut c);
                if let Some(s) = meter_samples(&mut c, t_set, now).iter().find(|s| s.1 > -60.0) {
                    return Some(s.0);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            None
        })();
        let ready = logs_of(&mut c, "source.ready")
            .iter()
            .find(|e| e["id"] == json!(id))
            .and_then(|e| e["t_mono_ms"].as_f64())
            .unwrap_or_else(|| panic!("{id} never ready"));
        let from = t_set.max(ready);
        let delay = heard.map(|h| h - from);
        println!(
            "radio on {after_ms} ms after the apply ({:+.0} ms from the load's end): {}",
            t_set - ready,
            delay.map_or("never heard in 20 s".into(), |d| format!("heard {d:.0} ms later"))
        );
        if delay.is_none_or(|d| d >= 400.0) {
            late.push((after_ms, delay));
        }
        c.ok("destroy", json!({"id": id}));
        std::thread::sleep(Duration::from_millis(300));
    }
    assert!(late.is_empty(), "late or never: {late:?}");
}

fn settled(c: &mut Client) {
    wait_for(Duration::from_secs(5), "settled", || {
        c.ok("state", json!({}))["transitions"]
            .as_array()
            .unwrap()
            .is_empty()
            .then_some(())
    })
}

/// Invariant #8 for scenes (`--ao null`: the worker's real-time pull timer is the stream): a
/// frozen V→S holds B's ramp-in until B's own `source.audio_flowing`, a full-live one too, a
/// scene without sound never waits (no `onset_timeout` either way), and every other onset
/// path — unpark, a reveal's snap-back, the resume — waits for a scene's flow.
#[test]
fn scene_audio_flowing_gates_every_onset() {
    let Some(srv) = scene_serve(&["--clock", "real", "--log-level", "debug"]) else {
        return;
    };
    let mut c = srv.client();
    let red = s(&ensure_clip("tr_red_10s", RED_10S)).to_string();
    let v = create_src(&mut c, json!({"path": red, "loop": true}));
    show_all(&mut c, &v);
    wait_playing(&mut c, &v, 0.3);
    // Frozen V→S onto a scene with sound: B's ramp waits for its flow.
    let dir = common::synthetic_scene("api-onset-s", &tone_scene(660.0));
    let t0 = now_ms(&mut c);
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"kind": "scene", "path": s(&dir)},
               "effect_id": "fade", "duration_ms": 200, "method": "frozen"}),
    );
    let b = r["to"].as_str().unwrap().to_string();
    let st = onset_after_flow(&mut c, &b, "anticlick", t0);
    println!("frozen V→S onset: {st}");
    settled(&mut c);
    // Full-live S→S onto a scene WITHOUT sound: never waits.
    let quiet = common::synthetic_scene("api-onset-quiet", &synth(Pattern::Solid));
    c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"kind": "scene", "path": s(&quiet)},
               "effect_id": "fade", "duration_ms": 200, "method": "full-live"}),
    );
    settled(&mut c);
    // Back onto a scene with sound, full-live (B's ramp = the xfade slot).
    let t2 = now_ms(&mut c);
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"kind": "scene", "path": s(&dir)},
               "effect_id": "fade", "duration_ms": 200, "method": "full-live"}),
    );
    let a = r["to"].as_str().unwrap().to_string();
    onset_after_flow(&mut c, &a, "xfade", t2);
    settled(&mut c);
    // Unpark.
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-1"}));
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-2"}));
    wait_for(Duration::from_secs(2), "parked", || {
        (worker_of(&mut c, &a)["paused"] == json!(true)).then_some(())
    });
    let t3 = now_ms(&mut c);
    c.ok(
        "headless.add_output",
        json!({"name": "VIRTUAL-1", "width": 640, "height": 360, "hz": 60}),
    );
    onset_after_flow(&mut c, &a, "anticlick", t3);
    // A reveal's snap-back (A held paused, then restored).
    let other = common::synthetic_scene("api-onset-b", &tone_scene(880.0));
    let corr = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"kind": "scene", "path": s(&other)},
               "effect_id": "fade", "duration_ms": 3000, "method": "reveal"}),
    )["corr"]
        .as_str()
        .unwrap()
        .to_string();
    wait_for(Duration::from_secs(3), "A held", || {
        (worker_of(&mut c, &a)["paused"] == json!(true)).then_some(())
    });
    let t4 = now_ms(&mut c);
    c.ok("cancel", json!({ "corr": corr }));
    onset_after_flow(&mut c, &a, "anticlick", t4);
    settled(&mut c);
    // The pause gate's resume.
    c.ok("set", json!({"path": "player.paused", "value": true}));
    wait_for(Duration::from_secs(2), "gated", || {
        (worker_of(&mut c, &a)["paused"] == json!(true)).then_some(())
    });
    let t5 = now_ms(&mut c);
    c.ok("set", json!({"path": "player.paused", "value": false}));
    onset_after_flow(&mut c, &a, "pause", t5);
    assert!(
        !has_event(&mut c, "runtime.onset_timeout", |_| true)
            && !has_event(&mut c, "transition.onset_timeout", |_| true),
        "every onset onto a scene flowed in time"
    );
}

/// Invariants #2/#5 on the bus, every switch combo with a scene (V→S, S→S, S→V): a full-live
/// crossfade of two equal-level, unrelated tones keeps the bus power steady (equal-power
/// cos/sin — a linear fade would dip 3 dB at the midpoint), and the dropout detector — a
/// scene's reference taken from its worker's envelope — finds no drop or micro-gap.
#[test]
fn scene_crossfades_are_equal_power_on_the_bus() {
    let Some((serial, root, pw)) = private_pw() else {
        return;
    };
    let srv = scene_audio_serve(&pw, root, serial);
    let mut c = srv.client();
    let red = s(&ensure_clip("tr_red_10s", RED_10S)).to_string(); // 440 Hz
    let v = create_src(&mut c, json!({"path": red, "loop": true}));
    show_all(&mut c, &v);
    wait_for(
        Duration::from_secs(5),
        "the video's tone on the bus",
        || (bus_db(&mut c, 200.0) > -26.0).then_some(()),
    );
    let s1 = common::synthetic_scene("api-xf-s1", &tone_scene(1000.0));
    let s2 = common::synthetic_scene("api-xf-s2", &tone_scene(625.0));
    let blue = s(&ensure_clip("tr_blue_10s", BLUE_10S)).to_string(); // 660 Hz
    let steps = [
        ("V→S", json!({"kind": "scene", "path": s(&s1)})),
        ("S→S", json!({"kind": "scene", "path": s(&s2)})),
        ("S→V", json!({"path": blue, "loop": true})),
    ];
    let mut worst_all: f64 = 0.0;
    for (name, to) in steps {
        std::thread::sleep(Duration::from_millis(400));
        let corr = c.ok(
            "transition",
            json!({"outputs": "out:*", "to": to, "effect_id": "fade",
                   "duration_ms": 1000, "method": "full-live"}),
        )["corr"]
            .as_str()
            .unwrap()
            .to_string();
        let evs = wait_for(Duration::from_secs(6), "transition.done", || {
            let evs = c.ok(
                "logs",
                json!({"corr": corr, "kind_prefix": "transition.", "limit": 100}),
            )["events"]
                .as_array()
                .unwrap()
                .clone();
            evs.iter()
                .any(|e| e["kind"] == "transition.done")
                .then_some(evs)
        });
        let at = |k: &str| {
            evs.iter().find(|e| e["kind"] == json!(k)).unwrap()["t_mono_ms"]
                .as_f64()
                .unwrap()
        };
        let (t_start, t_hand) = (at("transition.started"), at("transition.handoff"));
        std::thread::sleep(Duration::from_millis(700));
        let samples = meter_samples(&mut c, t_start - 300.0, t_hand + 300.0);
        // 25 ms power means across the effect (B's onset may start a few ms after t0).
        let inner: Vec<(f64, f64)> = samples
            .iter()
            .copied()
            .filter(|(t, _)| *t >= t_start + 25.0 && *t < t_hand - 25.0)
            .collect();
        let bins: Vec<f64> = inner.chunks(25).map(power_mean_db).collect();
        let before: Vec<(f64, f64)> = samples
            .iter()
            .copied()
            .filter(|(t, _)| *t < t_start)
            .collect();
        let before = power_mean_db(&before);
        let worst = bins.iter().map(|b| (b - before).abs()).fold(0.0, f64::max);
        worst_all = worst_all.max(worst);
        println!(
            "{name}: before {before:.2} dB; 25 ms bins through the fade within ±{worst:.2} dB \
             of it: {:?}",
            bins.iter()
                .map(|b| (b * 10.0).round() / 10.0)
                .collect::<Vec<_>>()
        );
        assert!((before + 23.0).abs() < 3.0, "{name}: {before}");
        assert!(worst < 1.5, "{name}: not equal-power: off by {worst:.2} dB");
        // The dropout detector; a scene's reference = its worker's envelope.
        c.ok("probe", json!({"name": "dropout", "args": {"corr": corr}}));
        let report = wait_for(Duration::from_secs(10), "probe.dropout", || {
            logs_of(&mut c, "probe.dropout")
                .into_iter()
                .find(|e| e["corr"] == json!(corr))
        });
        println!("{name}: dropout {}", report["report"]);
        let r = &report["report"];
        assert_eq!(r["fit"], json!("ok"), "{name}: {report}");
        assert_eq!(r["drops"], json!([]), "{name}: {report}");
        assert_eq!(r["micro_gaps"], json!([]), "{name}: {report}");
    }
    println!("crossfade curve error, all combos: ±{worst_all:.2} dB");
}

/// A scene worker that exits must leave the graph cleanly first (`audio::Control::quit`) and
/// its stream must be ASYNC (`node.async`): a worker exiting with its stream still connected,
/// or a sync stream's deactivation race (see `audio::Control::quit`'s doc), makes the bus skip
/// whole graph cycles — 64–384 samples of exact silence at the sink, in B's sound, as A's
/// worker goes. Full-live S→S switches between two tone scenes (A's worker
/// exits at each handoff while B plays at full level — frozen hides the instant: B is still
/// silent when A's stream goes), the private sink recorded throughout: no run of exact
/// silence inside sound. The async race shows in ~1 of 10 switches; 20 switches catch it in
/// ~9 of 10 runs, each lost cycle one 64-frame quantum of zeros.
#[test]
fn scene_worker_exit_never_skips_bus_cycles() {
    let Some((serial, root, pw)) = private_pw() else {
        return;
    };
    let srv = scene_audio_serve(&pw, root.clone(), serial);
    let mut c = srv.client();
    if !rt_graph_or_skip(&pw, &mut c) {
        return;
    }
    let wav = root.join("sink.wav");
    let (rec, _) = record_sink_rt(&pw, &wav);
    std::thread::sleep(Duration::from_millis(500));
    let s1 = common::synthetic_scene("api-exit-s1", &tone_scene(660.0));
    let s2 = common::synthetic_scene("api-exit-s2", &tone_scene(550.0));
    let a = create_src(&mut c, json!({"kind": "scene", "path": s(&s1)}));
    show_all(&mut c, &a);
    wait_for(Duration::from_secs(10), "the first tone on the bus", || {
        (bus_db(&mut c, 200.0) > -30.0).then_some(())
    });
    const SWITCHES: usize = 20;
    for i in 0..SWITCHES {
        let to = if i % 2 == 0 { &s2 } else { &s1 };
        switch_and_wait(&mut c, json!({"kind": "scene", "path": s(to)}));
    }
    let lost = lost_cycles(&pw);
    let (left, runs) = stop_sink_recording(rec, &wav);
    let audible = left.iter().filter(|v| v.abs() > 0.01).count();
    println!(
        "F7: {SWITCHES} full-live S→S, {:.1} s recorded ({:.1} s audible): exact-silence runs {runs:?}",
        left.len() as f64 / 48_000.0,
        audible as f64 / 48_000.0
    );
    assert!(audible > 48_000, "the recording holds the tones");
    // A worker's stream leaves 1.5–6 ms after its `Quit` (the race, profiled).
    let leaving = Leaving { kind: "worker.stopped", window: (-2.0, 40.0) };
    assert_no_lost_cycles(&mut c, &left, &runs, leaving, SWITCHES, &lost);
}

/// One full-live fade to `to` (300 ms), waited for `transition.done`, then 600 ms for A's
/// teardown (its stream leaves the graph then).
fn switch_and_wait(c: &mut Client, to: Value) {
    let corr = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": to, "effect_id": "fade", "duration_ms": 300,
               "method": "full-live"}),
    )["corr"]
        .as_str()
        .unwrap()
        .to_string();
    wait_for(Duration::from_secs(10), "transition.done", || {
        c.ok(
            "logs",
            json!({"corr": corr, "kind_prefix": "transition.done", "limit": 10}),
        )["events"]
            .as_array()
            .is_some_and(|e| !e.is_empty())
            .then_some(())
    });
    std::thread::sleep(Duration::from_millis(600));
}

/// The same for mpv sources: an mpv source's PipeWire stream
/// leaves the graph at its teardown (`pw_stream_destroy` inside mpv's AO) and is deactivated
/// on every pause (`pw_stream_set_active(false)` in its `reset`) — each a graph change with
/// the same race as the worker's: libpipewire marks the stream INACTIVE in this process
/// before the server has dropped it from the bus's dependency count, a cycle starting in
/// that window waits for it in vain, the graph xruns, the sink gets one quantum of zeros.
/// Full-live V→V switches between two looping tone clips (A torn down at each handoff while
/// B plays at full level), the sink recorded: no run of exact silence inside sound. Guarded by
/// the compositor's streams being ASYNC (`audio::bus::ASYNC_STREAMS`).
#[test]
fn mpv_source_teardown_never_skips_bus_cycles() {
    let Some((serial, root, pw)) = private_pw() else {
        return;
    };
    let srv = scene_audio_serve(&pw, root.clone(), serial);
    let mut c = srv.client();
    if !rt_graph_or_skip(&pw, &mut c) {
        return;
    }
    let red = s(&ensure_clip("tr_red_10s", RED_10S)).to_string();
    let blue = s(&ensure_clip("tr_blue_10s", BLUE_10S)).to_string();
    let wav = root.join("sink.wav");
    let (rec, _) = record_sink_rt(&pw, &wav);
    let prof = profile_pw(&pw);
    std::thread::sleep(Duration::from_millis(500));
    let a = create_src(&mut c, json!({"path": red, "loop": true}));
    show_all(&mut c, &a);
    wait_for(Duration::from_secs(5), "the first tone on the bus", || {
        (bus_db(&mut c, 200.0) > -26.0).then_some(())
    });
    const SWITCHES: usize = 20;
    for i in 0..SWITCHES {
        let to = if i % 2 == 0 { &blue } else { &red };
        switch_and_wait(&mut c, json!({"path": to, "loop": true}));
    }
    let lost = lost_cycles(&pw);
    let (left, runs) = stop_sink_recording(rec, &wav);
    end_profile(&pw, prof, &mut c, &wav);
    let audible = left.iter().filter(|v| v.abs() > 0.01).count();
    println!(
        "F7/mpv: {SWITCHES} full-live V→V, {:.1} s recorded ({:.1} s audible): exact-silence runs {runs:?}",
        left.len() as f64 / 48_000.0,
        audible as f64 / 48_000.0
    );
    assert!(audible > 48_000, "the recording holds the tones");
    // Where the race lands: with the streams made synchronous again (`PIPEWIRE_PROPS='{
    // node.async = false }'`) under 40 busy loops, all 32 lost cycles of 12 runs sat 0–40 ms
    // before A's `source.teardown` (A's AO deactivating as A is held, then stopped), none
    // after it. A run outside that is plain lateness: counted, not the race.
    let leaving = Leaving { kind: "source.teardown", window: (-55.0, 5.0) };
    assert_no_lost_cycles(&mut c, &left, &runs, leaving, SWITCHES, &lost);
}

/// A mute saved while the player is away (`user_mute.state`; no backend here, as in its reconnect
/// gap or with the app closed): the restarted player plays on without one sound at the sink. An
/// unmute saved the same way is heard again, which shows that the recording hears.
#[test]
fn a_mute_while_the_player_is_away_is_never_heard() {
    let Some((serial, root, pw)) = private_pw() else {
        return;
    };
    let mut srv = scene_audio_serve(&pw, root.clone(), serial);
    let mut c = srv.client();
    let red = s(&ensure_clip("tr_red_10s", RED_10S)).to_string();
    let a = create_src(&mut c, json!({"path": red, "loop": true, "gain.mute": 0.0}));
    show_all(&mut c, &a);
    wait_for(Duration::from_secs(5), "the tone on the bus", || {
        (bus_db(&mut c, 200.0) > -26.0).then_some(())
    });
    let file = root.join("config/liascape/user_mute.state");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let run = pw.run_dir();
    let args = ["--ao", "pipewire", "--clock", "real", "--log-level", "debug", "--restore"];
    for (saved, want_db) in [("true", -96.0), ("false", 0.0)] {
        c.ok("quit", json!({}));
        assert!(srv.wait_exit(Duration::from_secs(10)).is_some(), "quit");
        std::fs::write(&file, saved).unwrap();
        let wav = root.join(format!("away-{saved}.wav"));
        let rec = record_sink(&pw, &wav);
        srv.respawn(&args, &[("PIPEWIRE_RUNTIME_DIR", run.as_path())]);
        c = srv.client();
        let id = wait_for(Duration::from_secs(5), "restored source", || {
            let v = content(&mut c, "VIRTUAL-1");
            (!v.is_empty()).then_some(v)
        });
        onset_after_flow(&mut c, &id, "anticlick", 0.0); // its sound is on, whatever its mute
        std::thread::sleep(Duration::from_millis(1000));
        let mute = c.ok("get", json!({"path": format!("{id}.gain.mute")}))["value"].clone();
        let (left, _) = stop_sink_recording(rec, &wav);
        // The new bus measures its latency with lone samples at −60 dBFS (`audio::bus` `IMPULSE`), and this recording
        // runs through its start: a sound is two samples in a row.
        let peak = left.windows(2).fold(0.0f32, |m, w| m.max(w[0].abs().min(w[1].abs())));
        println!("saved {saved}: gain.mute {mute}, peak {peak}");
        if want_db < 0.0 {
            assert!(peak < 1e-4, "muted while the player was away, yet heard: peak {peak}, gain.mute {mute}");
        } else {
            assert!(peak > 0.01, "unmuted while the player was away, yet silent: gain.mute {mute}");
        }
        assert_eq!(mute, json!(want_db), "saved {saved}");
    }
}

/// The silences a recording's tone has where it is cut (`(start s, ms)`): runs of exact zeros of 16 samples or more,
/// shorter than 3 s, with sound on both sides — and how far the sound jumps into each (the last sample's level: a cut
/// mid-wave is a click).
fn tone_gaps(left: &[f32]) -> Vec<(f64, f64, f32)> {
    let sound = |r: std::ops::Range<usize>| left[r].iter().any(|v| *v != 0.0);
    let mut gaps = Vec::new();
    let mut i = 200;
    while i + 200 < left.len() {
        if left[i] != 0.0 {
            i += 1;
            continue;
        }
        let mut e = i;
        while e < left.len() && left[e] == 0.0 {
            e += 1;
        }
        if (16..144_000).contains(&(e - i)) && e + 200 < left.len() && sound(i - 200..i) && sound(e..e + 200) {
            gaps.push((i as f64 / 48_000.0, (e - i) as f64 / 48.0, left[i - 1].abs()));
        }
        i = e;
    }
    gaps
}

/// A live `path` change to a video measured first (its pass list) sounds no worse than a plain load of the same
/// files: the new one is measured first (`sources::mpv` `load`, the old file playing on until the answer or
/// `SILENCE_AFTER`), and that may not cost a longer silence than mpv's own `loadfile` replacing one file with the
/// other, nor a harder cut. (`tests/sources.rs` `a_path_change_mutes_the_old_file_and_never_idles` holds a measurement
/// to show what a slow one does.) The same looping tone clips, changed by path on one shown source, recorded at the
/// sink: first by their paths (measured), then as `file://` URLs (anything but an absolute path plays plain).
#[test]
fn a_measured_path_change_sounds_no_worse_than_a_plain_one() {
    let Some((serial, root, pw)) = private_pw() else {
        return;
    };
    let srv = scene_audio_serve(&pw, root.clone(), serial);
    let mut c = srv.client();
    if !rt_graph_or_skip(&pw, &mut c) {
        return;
    }
    let red = s(&ensure_clip("tr_red_10s", RED_10S)).to_string();
    let blue = s(&ensure_clip("tr_blue_10s", BLUE_10S)).to_string();
    let id = create_src(&mut c, json!({"path": red, "loop": true}));
    show_all(&mut c, &id);
    wait_for(Duration::from_secs(5), "the first tone on the bus", || {
        (bus_db(&mut c, 200.0) > -26.0).then_some(())
    });
    let readies = |c: &mut Client| {
        c.ok("logs", json!({"kind_prefix": "source.ready", "min_level": "debug", "limit": 10000}))["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["kind"] == json!("source.ready") && e["id"] == json!(id))
            .count()
    };
    const CHANGES: usize = 8;
    let mut heard = Vec::new();
    for (mode, form) in [("measured", ""), ("plain", "file://")] {
        let wav = root.join(format!("sink-{mode}.wav"));
        let rec = record_sink(&pw, &wav);
        std::thread::sleep(Duration::from_millis(500));
        for i in 0..CHANGES {
            let to = format!("{form}{}", if i % 2 == 0 { &blue } else { &red });
            let before = readies(&mut c);
            c.ok("set", json!({"path": format!("{id}.path"), "value": to}));
            wait_for(Duration::from_secs(10), "the new file ready", || (readies(&mut c) > before).then_some(()));
            std::thread::sleep(Duration::from_millis(700));
        }
        let (left, _) = stop_sink_recording(rec, &wav);
        let gaps = tone_gaps(&left);
        let mut ms: Vec<f64> = gaps.iter().map(|g| g.1).collect();
        ms.sort_by(f64::total_cmp);
        let jump = gaps.iter().map(|g| g.2).fold(0.0, f32::max);
        println!("{mode}: {} gaps in {CHANGES} path changes, ms {ms:.1?}, largest jump into one {jump:.3}", gaps.len());
        heard.push((mode, gaps.len(), ms, jump));
    }
    let median = |ms: &[f64]| ms.get(ms.len() / 2).copied().unwrap_or(0.0);
    let (_, m_n, m_ms, m_jump) = &heard[0];
    let (_, p_n, p_ms, p_jump) = &heard[1];
    assert!(*p_n >= CHANGES / 2, "the plain loads left {p_n} gaps in {CHANGES} changes: proved nothing");
    assert!(m_n <= &CHANGES, "{m_n} gaps in {CHANGES} measured path changes: more than one each");
    // A graph quantum (1024 frames, 21 ms) of slack each way: when a stream starts within its cycle.
    assert!(
        median(m_ms) <= median(p_ms) + 21.4,
        "a measured path change is silent longer than a plain one: median {:.1} ms vs {:.1} ms ({m_ms:.1?} vs \
         {p_ms:.1?})",
        median(m_ms),
        median(p_ms)
    );
    assert!(*m_jump <= p_jump.max(0.11), "a measured path change cuts harder: {m_jump:.3} vs {p_jump:.3}");
}

/// The invariant behind the two recordings above, read off the graph: every stream that
/// plays into the bus (a scene worker's, an mpv source's) is an ASYNC node, so its link into
/// the bus is `link.async` — the bus never waits for it inside a cycle, and its leaving can't
/// stall the bus.
#[test]
fn bus_producers_link_asynchronously() {
    let Some((serial, root, pw)) = private_pw() else {
        return;
    };
    let srv = scene_audio_serve(&pw, root, serial);
    let mut c = srv.client();
    let red = s(&ensure_clip("tr_red_10s", RED_10S)).to_string();
    // The mpv source plays (its stream on the bus) whether shown or not; a scene's worker
    // only runs while the scene is on an output — so show mpv first, then the scene.
    let v = create_src(&mut c, json!({"path": red, "loop": true}));
    show_all(&mut c, &v);
    wait_for(Duration::from_secs(5), "the clip's tone on the bus", || {
        (bus_db(&mut c, 200.0) > -26.0).then_some(())
    });
    let sc = create_src(
        &mut c,
        json!({"kind": "scene", "path": s(&common::synthetic_scene("api-async-s", &tone_scene(660.0)))}),
    );
    show_all(&mut c, &sc);
    wait_for(Duration::from_secs(10), "the scene's sound flowing", || {
        has_event(&mut c, "source.audio_flowing", |e| e["id"] == json!(sc)).then_some(())
    });
    // The links appear once WirePlumber has wired the new nodes.
    let into_bus = wait_for(Duration::from_secs(10), "both streams linked into the bus", || {
        let d = pw.dump();
        let objs = d.as_array()?;
        let node_name = |id: &Value| {
            objs.iter()
                .find(|o| o["id"] == *id && o["type"] == json!("PipeWire:Interface:Node"))
                .map(|o| o["info"]["props"]["node.name"].as_str().unwrap_or("").to_string())
                .unwrap_or_default()
        };
        let links: Vec<(String, Value)> = objs
            .iter()
            .filter(|o| o["type"] == json!("PipeWire:Interface:Link"))
            .filter(|o| node_name(&o["info"]["input-node-id"]) == "liascape-player-bus")
            .map(|o| (node_name(&o["info"]["output-node-id"]), o["info"]["props"]["link.async"].clone()))
            .collect();
        let has = |p: &str| links.iter().any(|(n, _)| n.starts_with(p));
        (has("liascape-player-scene.") && has("liascape-player")).then_some(links)
    });
    println!("links into the bus (producer, link.async): {into_bus:?}");
    let sync: Vec<_> = into_bus
        .iter()
        .filter(|(_, a)| *a != json!(true) && *a != json!("true"))
        .collect();
    assert!(
        sync.is_empty(),
        "streams linked synchronously into the bus (their leaving can stall it): {sync:?}"
    );
}

/// The on-machine crash step's tone detector (`scenes_steps.sh` `meter_drops`): the bus meter's
/// 1 ms samples over `[from, to)` in 10 ms bins (power mean), the first and last bin left out, the
/// median bin the level; a drop is a bin 15 dB or more under it. → (level dB, drop bin starts ms, bins)
fn meter_drops(c: &mut Client, from: f64, to: f64) -> (f64, Vec<f64>, usize) {
    let mut bins: std::collections::BTreeMap<i64, Vec<f64>> = std::collections::BTreeMap::new();
    for (t, db) in meter_samples(c, from, to) {
        bins.entry((t / 10.0).floor() as i64)
            .or_default()
            .push(10f64.powf(db / 10.0));
    }
    let vals: Vec<(f64, f64)> = bins
        .iter()
        .map(|(k, v)| {
            let p = v.iter().sum::<f64>() / v.len() as f64;
            (*k as f64 * 10.0, if p > 0.0 { 10.0 * p.log10() } else { -96.0 })
        })
        .collect();
    let vals = if vals.len() > 2 { vals[1..vals.len() - 1].to_vec() } else { Vec::new() };
    let mut sorted: Vec<f64> = vals.iter().map(|v| v.1).collect();
    sorted.sort_by(f64::total_cmp);
    let level = sorted.get(sorted.len() / 2).copied().unwrap_or(f64::NAN);
    let drops = vals.iter().filter(|v| v.1 < level - 15.0).map(|v| v.0).collect();
    (level, drops, vals.len())
}

/// A scene worker killed (SIGKILL) or hung (SIGSTOP; the host's heartbeat kills it) on one output
/// never touches the sound another output plays. VIRTUAL-1 plays a looping tone clip, VIRTUAL-2 a
/// synthetic scene: soundless (as the on-machine crash step's), then with a quiet tone of its own
/// (its stream on the bus dies abruptly with a kill, or freezes in the graph with a hang). Per event,
/// the on-machine detector over the bus meter (no 10 ms bin 15 dB under the level, `meter_drops`)
/// from the signal to 2.4 s after it; and the private sink, recorded throughout, has no run of exact
/// silence (a lost bus cycle) from any signal to 200 ms after its scene resumed. The same windows
/// with no event first: a drop there is the machine's, not a worker's. `LIASCAPE_TEST_CRASH_LOAD=<n>`
/// adds n busy threads, to tell load from a coupling.
#[test]
fn a_scene_workers_crash_never_drops_another_outputs_tone() {
    let Some((serial, root, pw)) = private_pw() else {
        return;
    };
    let srv = scene_audio_serve(&pw, root.clone(), serial);
    let mut c = srv.client();
    if !rt_graph_or_skip(&pw, &mut c) {
        return;
    }
    let load: usize = std::env::var("LIASCAPE_TEST_CRASH_LOAD")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    let burners = common::load::Burners::start(load);
    // Recording from before the video's first sound: `recording_anchor` maps it onto the player's clock.
    let wav = root.join("sink.wav");
    let (rec, _) = record_sink_rt(&pw, &wav);
    // Longer than the test's worst case (every wait at its limit: ~200 s), so no loop wrap falls
    // inside an event window: a wrap is gapless only when the file was measured in time
    // (`sources/passes.rs`), and under these burners a measurement can run out and play plain.
    const RED_240S: ClipSpec = ClipSpec::Solid {
        rgb: [255, 0, 0],
        secs: 240.0,
        tone_hz: 440.0,
        tone_dbfs: -20.0,
    };
    let clip = s(&ensure_clip("crash_iso_red_240s", RED_240S)).to_string();
    let v = create_src(&mut c, json!({"path": clip, "loop": true}));
    c.ok("set", json!({"path": "lay:VIRTUAL-1:main.content", "value": v}));
    wait_for(Duration::from_secs(5), "the video's tone on the bus", || {
        (bus_db(&mut c, 200.0) > -26.0).then_some(())
    });
    const WINDOW: (f64, f64) = (-100.0, 2400.0);
    let mut quiet = Vec::new();
    for _ in 0..4 {
        let t = bus_now(&mut c);
        std::thread::sleep(Duration::from_millis(2600));
        let (_, d, n) = meter_drops(&mut c, t + WINDOW.0, t + WINDOW.1);
        quiet.push((d.len(), n));
    }
    println!("quiet windows (no event): VIRTUAL-1 tone (drops, bins) {quiet:?}");
    let quiet_scene = SyntheticSpec { tone_dbfs: -40.0, ..tone_scene(660.0) };
    let mut events: Vec<(String, f64, f64, usize, usize)> = Vec::new();
    for (round, spec) in [("soundless", SyntheticSpec::default()), ("with sound", quiet_scene)] {
        let dir = common::synthetic_scene(&format!("api-crash-iso-{}", spec.has_audio), &spec);
        let sc = create_src(&mut c, json!({"kind": "scene", "path": s(&dir)}));
        c.ok("set", json!({"path": "lay:VIRTUAL-2:main.content", "value": sc}));
        wait_for(Duration::from_secs(20), "the scene playing", || {
            let flowing = !spec.has_audio
                || has_event(&mut c, "source.audio_flowing", |e| e["id"] == json!(sc));
            let ready = get(&mut c, &format!("{sc}.ready"))["result"]["value"] == json!(true);
            (flowing && ready).then_some(())
        });
        std::thread::sleep(Duration::from_millis(500));
        // Three events per source: its restart budget (3 in 60 s) is never spent.
        for ev in ["kill", "hang", "kill"] {
            let pid = wait_for(Duration::from_secs(10), "a live worker", || {
                let w = c.ok("probe", json!({"name": "workers"}));
                w["workers"].as_array()?.iter().find(|w| w["id"] == json!(sc))?["pid"].as_u64()
            });
            c.ok("probe", json!({"name": "frames", "args": {"reset": true}}));
            c.ok("probe", json!({"name": "loop", "args": {"reset": true}}));
            let t0 = bus_now(&mut c);
            let sig = if ev == "kill" { libc::SIGKILL } else { libc::SIGSTOP };
            unsafe { libc::kill(pid as i32, sig) };
            std::thread::sleep(Duration::from_millis(2500));
            let f = c.ok("probe", json!({"name": "frames"}));
            let paced = f["outputs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|o| o["name"] == "VIRTUAL-1")
                .unwrap()["paced"]
                .clone();
            let busy = c.ok("probe", json!({"name": "loop"}))["max_busy_ms"]
                .as_f64()
                .unwrap_or(f64::NAN);
            let resumed = wait_for(Duration::from_secs(10), "scene.resumed", || {
                logs_of(&mut c, "scene.resumed")
                    .iter()
                    .filter(|e| e["id"] == json!(sc))
                    .filter_map(|e| e["t_mono_ms"].as_f64())
                    .find(|t| *t > t0)
            });
            let (lvl, d, n) = meter_drops(&mut c, t0 + WINDOW.0, t0 + WINDOW.1);
            println!(
                "{round} {ev} (pid {pid}): resumed {:.0} ms after the signal; tone level {lvl:.2} dB, \
                 drops {} at {:?} ms (bins {n}); VIRTUAL-1 paced {paced}; loop max_busy {busy:.2} ms",
                resumed - t0,
                d.len(),
                d.iter().map(|x| x - t0).collect::<Vec<_>>()
            );
            events.push((format!("{round} {ev}"), t0, resumed, d.len(), n));
            std::thread::sleep(Duration::from_millis(1000));
        }
    }
    std::thread::sleep(Duration::from_millis(300));
    let lost = lost_cycles(&pw);
    let (left, runs) = stop_sink_recording(rec, &wav);
    drop(burners);
    let log = c.ok("logs", json!({"min_level": "debug", "limit": 100_000}))["events"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let anchor = recording_anchor(&mut c, &log, &left)
        .expect("the recording anchored on the player's clock");
    let at_events: Vec<_> = runs
        .iter()
        .map(|r| (r, anchor + r.0 * 1000.0))
        .filter(|(_, t)| events.iter().any(|e| *t >= e.1 - 20.0 && *t <= e.2 + 200.0))
        .collect();
    println!(
        "sink: {:.1} s recorded, exact-silence runs {runs:?}; inside an event: {at_events:?}; graph cycles lost {lost:?}",
        left.len() as f64 / 48_000.0
    );
    assert!(
        quiet.iter().all(|(_, n)| *n > 200),
        "a quiet window the meter didn't cover ((drops, bins) {quiet:?})"
    );
    assert!(
        quiet.iter().all(|(d, _)| *d == 0),
        "the tone dropped with no event at all ((drops, bins) {quiet:?}): the machine, not a worker"
    );
    for (name, _, _, drops, bins) in &events {
        assert!(*bins > 200, "{name}: the meter covered {bins} 10 ms bins of 250");
        assert_eq!(
            *drops, 0,
            "{name}: VIRTUAL-1's tone dropped {drops} 10 ms bins as VIRTUAL-2's worker went"
        );
    }
    assert!(
        at_events.is_empty(),
        "bus cycles lost while a worker died or hung: {at_events:?} {}",
        recorder_note(&lost)
    );
}

/// A full-live `align: end` effect
/// must hand off to B exactly when A's last frame has had its time — never cutting that frame
/// short (B drawn over a frame the clip still owns), never holding it past its due. The
/// reference is mpv's `Ended` (fired as A's last frame is presented, polled within a tick)
/// plus one clip frame: the handoff must land within one 144 Hz output frame after it. The
/// trap: aiming half a clip frame early on the assumption that the end estimate sits anywhere
/// inside the last frame — the minimum over a second of per-frame samples sits within a few
/// ms of the true end, so that cuts the last frame short.
#[test]
fn align_end_hands_off_as_a_last_frame_ends() {
    let Some((serial, root, pw)) = private_pw() else {
        return;
    };
    let srv = scene_audio_serve_at(&pw, root, serial, &["--outputs", "1920x1080@144"]);
    let mut c = srv.client();
    let red = s(&ensure_clip("tr_red_3s", RED_3S)).to_string();
    let blue = s(&ensure_clip("tr_blue_3s", BLUE_3S)).to_string();
    let a = create_src(&mut c, json!({"path": red}));
    show_all(&mut c, &a);
    wait_for(Duration::from_secs(5), "A ready", || {
        has_event(&mut c, "source.ready", |e| e["id"] == json!(a)).then_some(())
    });
    const FRAME_MS: f64 = 1000.0 / 30.0;
    const OUTPUT_FRAME_MS: f64 = 1000.0 / 144.0;
    let mut deltas = Vec::new();
    let mut cur = a.clone();
    for i in 0..6 {
        let to = if i % 2 == 0 { &blue } else { &red };
        let corr = c.ok(
            "transition",
            json!({"outputs": "out:*", "to": {"path": to}, "effect_id": "fade",
                   "duration_ms": 1000, "method": "full-live", "align": "end"}),
        )["corr"]
            .as_str()
            .unwrap()
            .to_string();
        wait_for(Duration::from_secs(15), "transition.done", || {
            c.ok(
                "logs",
                json!({"corr": corr, "kind_prefix": "transition.done", "limit": 10}),
            )["events"]
                .as_array()
                .is_some_and(|e| !e.is_empty())
                .then_some(())
        });
        let evs = c.ok("logs", json!({"corr": corr, "limit": 200}))["events"].clone();
        let handoff = evs
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["kind"] == json!("transition.handoff"))
            .and_then(|e| e["t_mono_ms"].as_f64())
            .expect("a handoff");
        let b = evs
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["kind"] == json!("transition.started"))
            .and_then(|e| e["b"]["id"].as_str())
            .expect("B's id")
            .to_string();
        let ended = c.ok(
            "logs",
            json!({"kind_prefix": "source.ended", "limit": 100}),
        )["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["id"] == json!(cur))
            .filter_map(|e| e["t_mono_ms"].as_f64())
            .filter(|t| (*t - handoff).abs() < 2000.0)
            .next_back()
            .expect("A's source.ended near the handoff");
        let delta = handoff - (ended + FRAME_MS);
        println!(
            "switch {i}: handoff {:+.1} ms after A's Ended → {delta:+.1} ms vs the end of A's last frame",
            handoff - ended
        );
        deltas.push(delta);
        cur = b;
    }
    println!("handoff vs the end of A's last frame, ms: {deltas:?}");
    // Never cut (the last frame keeps its time; −3 ms is the `Ended` poll's slack), held at
    // most two output frames: the handoff tick's own quantisation plus one for a late tick
    // (debug builds under the full suite). Measured after the fix: +0.7…+7.3 ms (one output
    // frame); before: −9.8…−13.7.
    for d in &deltas {
        assert!(
            *d >= -3.0 && *d <= 2.0 * OUTPUT_FRAME_MS,
            "handoff {d:+.1} ms vs the end of A's last frame (bound −3 … +{:.1}): {deltas:?}",
            2.0 * OUTPUT_FRAME_MS
        );
    }
}

/// An independent recording of the private sink (`pw-record` of `hermetic-sink`'s monitor,
/// F32 stereo 48 kHz) into `wav` — what really left the bus, cycle by cycle. Returns once it
/// captures (50 ms of samples in the file), never on a timer: a recorder still starting on a
/// loaded machine misses what the test does next, and one stopped before it made its file
/// leaves none to read. Its stderr goes beside `wav` (`*.pw-record.log`), quoted when it never captures.
fn record_sink(pw: &PrivatePw, wav: &Path) -> std::process::Child {
    let err = wav.with_extension("pw-record.log");
    let mut rec = pw.command("pw-record");
    rec.args([
        "--target",
        "hermetic-sink",
        "-P",
        "{ stream.capture.sink = true }",
        "--rate",
        "48000",
        "--channels",
        "2",
        "--format",
        "f32",
        wav.to_str().unwrap(),
    ])
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::null())
    .stderr(std::fs::File::create(&err).unwrap());
    let mut rec = rec.spawn().expect("pw-record");
    let t = Instant::now();
    let mut made = None;
    loop {
        let len = std::fs::metadata(wav).map(|m| m.len()).ok();
        if len.is_some() && made.is_none() {
            made = Some(t.elapsed());
        }
        if len.is_some_and(|n| n > 44 + 48_000 * 8 / 20) {
            println!("pw-record: its file after {made:?}, capturing after {:?}", t.elapsed());
            return rec;
        }
        if let Ok(Some(st)) = rec.try_wait() {
            panic!("pw-record ended ({st}) before it captured: {}", std::fs::read_to_string(&err).unwrap_or_default());
        }
        // a recorder that never captures (no link to the sink), not a slow start
        assert!(
            t.elapsed() < Duration::from_secs(30),
            "pw-record captured nothing in 30 s: {}",
            std::fs::read_to_string(&err).unwrap_or_default()
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Diagnostics: with `LIASCAPE_TEST_PW_PROFILE=<dir>`, the private server's profiler
/// (`pw-profiler -J`: every graph cycle, each node's status and times) runs alongside a
/// recording; [`end_profile`] stops it and adds `pw-dump` + the player's events to `<dir>`.
fn profile_pw(pw: &PrivatePw) -> Option<(std::process::Child, PathBuf)> {
    let dir = PathBuf::from(std::env::var_os("LIASCAPE_TEST_PW_PROFILE")?);
    std::fs::create_dir_all(&dir).unwrap();
    let mut p = pw.command("pw-profiler");
    p.args(["-J", "-o", dir.join("profiler.json").to_str().unwrap()])
        .stdin(std::process::Stdio::null())
        .stdout(std::fs::File::create(dir.join("profiler.out")).unwrap())
        .stderr(std::fs::File::create(dir.join("profiler.err")).unwrap());
    Some((p.spawn().expect("pw-profiler"), dir))
}

fn end_profile(pw: &PrivatePw, prof: Option<(std::process::Child, PathBuf)>, c: &mut Client, wav: &Path) {
    let Some((mut p, dir)) = prof else {
        return;
    };
    std::fs::write(dir.join("pw-dump.json"), pw.dump().to_string()).unwrap();
    unsafe { libc::kill(p.id() as i32, libc::SIGINT) };
    let _ = p.wait();
    let ev = c.ok("logs", json!({"min_level": "debug", "limit": 100_000}));
    std::fs::write(dir.join("events.json"), ev.to_string()).unwrap();
    std::fs::copy(wav, dir.join("sink.wav")).unwrap();
}

/// Stops [`record_sink`] and returns the left channel and its runs of exact silence
/// (`(start s, samples)`, ≥ 16 samples and < 100 ms) with sound on both sides — whole graph
/// cycles the bus skipped (content never has 16 exact zeros in a row inside a tone).
fn stop_sink_recording(mut rec: std::process::Child, wav: &Path) -> (Vec<f32>, Vec<(f64, usize)>) {
    unsafe { libc::kill(rec.id() as i32, libc::SIGINT) };
    let _ = rec.wait();
    let raw = std::fs::read(wav).unwrap_or_else(|e| {
        let log = std::fs::read_to_string(wav.with_extension("pw-record.log")).unwrap_or_default();
        panic!("the recording {}: {e}; pw-record: {log}", wav.display())
    });
    let k = raw
        .windows(4)
        .position(|w| w == b"data")
        .expect("a wav data chunk");
    let left: Vec<f32> = raw[k + 8..]
        .chunks_exact(8)
        .map(|f| f32::from_le_bytes([f[0], f[1], f[2], f[3]]))
        .collect();
    let sound = |r: std::ops::Range<usize>| left[r].iter().any(|v| *v != 0.0);
    let mut runs = Vec::new();
    let mut i = 200;
    while i + 200 < left.len() {
        if left[i] != 0.0 {
            i += 1;
            continue;
        }
        let mut e = i;
        while e < left.len() && left[e] == 0.0 {
            e += 1;
        }
        if (16..4800).contains(&(e - i)) && e + 200 < left.len() && sound(i - 200..i) && sound(e..e + 200)
        {
            runs.push((i as f64 / 48_000.0, e - i));
        }
        i = e;
    }
    (left, runs)
}

/// The recording's clock anchored on the player's: the first tone's onset, seen by both the
/// recording and the bus meter (whose 1 ms blocks are stamped on the player's clock from the
/// graph's own cycle times) — the first sample, and the first block, past −40 dB. The first
/// `source.audio_flowing` (polled, tens of ms late) only finds the onset in the meter's ring,
/// or stands in when the meter has none. `None` without either.
fn recording_anchor(c: &mut Client, ev: &[Value], left: &[f32]) -> Option<f64> {
    const LOUD: f32 = 0.01; // −40 dBFS
    let first = left.iter().position(|v| *v != 0.0)?;
    let flow = ev
        .iter()
        .find(|e| e["kind"] == json!("source.audio_flowing"))
        .and_then(|e| e["t_mono_ms"].as_f64())?;
    let loud = left.iter().position(|v| v.abs() > LOUD);
    let meter = meter_samples(c, flow - 1000.0, flow + 1000.0)
        .into_iter()
        .find(|(_, db)| *db > 20.0 * f64::from(LOUD).log10());
    match (loud, meter) {
        (Some(i), Some((t, _))) => Some(t - i as f64 / 48.0),
        _ => Some(flow - first as f64 / 48.0),
    }
}

/// Where a test's deactivation race lands: `window` = (from, to) ms of a lost cycle after each
/// `kind` event, measured on the race itself (the stream made synchronous again).
struct Leaving {
    kind: &'static str,
    window: (f64, f64),
}

/// Each run of exact silence against the player's events: `(run, events within ±40 ms,
/// at a leaving stream)` — the last is the deactivation race's signature, `leaving`. Printed
/// in full, with the nearest `leaving.kind`; a debug build on a loaded machine can also lose a
/// cycle to plain lateness, which lands anywhere — a window wider than the race's own spread
/// counts those as the race.
fn classify_runs(
    c: &mut Client,
    left: &[f32],
    runs: &[(f64, usize)],
    leaving: &Leaving,
) -> Vec<((f64, usize), Vec<String>, bool)> {
    if runs.is_empty() {
        return Vec::new();
    }
    let ev = c.ok(
        "logs",
        json!({"min_level": "debug", "limit": 100_000}),
    )["events"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let t0 = recording_anchor(c, &ev, left);
    runs.iter()
        .map(|run| {
            let Some(t0) = t0 else {
                return (*run, vec!["no anchor".into()], false);
            };
            let tm = t0 + run.0 * 1000.0;
            let near: Vec<String> = ev
                .iter()
                .filter(|e| {
                    let k = e["kind"].as_str().unwrap_or("");
                    !k.starts_with("api.") && !k.starts_with("source.position")
                })
                .filter_map(|e| {
                    let dt = e["t_mono_ms"].as_f64()? - tm;
                    (dt.abs() < 40.0).then(|| {
                        format!("{dt:+.1} ms {} {}", e["kind"].as_str().unwrap_or(""), e["id"].as_str().unwrap_or(""))
                    })
                })
                .collect();
            let left_at: Vec<f64> = ev
                .iter()
                .filter(|e| e["kind"] == json!(leaving.kind))
                .filter_map(|e| e["t_mono_ms"].as_f64())
                .collect();
            let (from, to) = leaving.window;
            let at = left_at.iter().any(|t| tm - t >= from && tm - t <= to);
            let since = left_at
                .iter()
                .map(|t| tm - t)
                .min_by(|a, b| a.abs().total_cmp(&b.abs()))
                .unwrap_or(f64::NAN);
            println!(
                "  run at {:.3} s ({} samples, t_mono {tm:.1} ms, {since:+.1} ms after the nearest {}){}: {near:?}",
                run.0,
                run.1,
                leaving.kind,
                if at { " AT A LEAVING STREAM" } else { "" }
            );
            (*run, near, at)
        })
        .collect()
}

/// The recording tests' verdict on their runs: none at a leaving stream (the race), and no
/// more than one in ten switches anywhere (plain lateness in a loaded debug run is tolerated
/// to that extent and printed; a release build on a quiet machine has none). `lost` ([`lost_cycles`],
/// read while the recorder still ran) is printed and named in a failure: its counts carry no times, so they
/// can't excuse any one run.
fn assert_no_lost_cycles(
    c: &mut Client,
    left: &[f32],
    runs: &[(f64, usize)],
    leaving: Leaving,
    switches: usize,
    lost: &LostCycles,
) {
    println!("graph cycles lost {lost:?}");
    let classified = classify_runs(c, left, runs, &leaving);
    let at_leaving: Vec<_> = classified.iter().filter(|(_, _, l)| *l).map(|(r, n, _)| (*r, n.clone())).collect();
    assert!(
        at_leaving.is_empty(),
        "graph cycles lost as a stream left the bus (the deactivation race): {at_leaving:?} {}",
        recorder_note(lost)
    );
    assert!(
        runs.len() <= switches / 10,
        "{} runs of exact silence in {switches} switches, none at a leaving stream — a loaded \
         run, or a new cause: {runs:?} {}",
        runs.len(),
        recorder_note(lost)
    );
}

/// With `--debug` (`docs/player/reports/phase3.md` § 1) the dropout detector's own
/// analyses punched whole graph cycles of exact silence into the bus (161 in 460 s, each
/// right after an analysis; 0 without it). A looping tone on the bus, the detector re-run on
/// one switch again and again, the private sink recorded throughout: no run of exact silence.
#[test]
fn dropout_analysis_never_skips_bus_cycles() {
    let Some((serial, root, pw)) = private_pw() else {
        return;
    };
    let srv = scene_audio_serve(&pw, root.clone(), serial);
    let mut c = srv.client();
    if !rt_graph_or_skip(&pw, &mut c) {
        return;
    }
    let red = s(&ensure_clip("tr_red_10s", RED_10S)).to_string();
    let blue = s(&ensure_clip("tr_blue_10s", BLUE_10S)).to_string();
    let a = create_src(&mut c, json!({"path": red, "loop": true}));
    show_all(&mut c, &a);
    wait_for(Duration::from_secs(5), "the tone on the bus", || {
        (bus_db(&mut c, 200.0) > -26.0).then_some(())
    });
    let corr = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"path": blue, "loop": true}, "effect_id": "fade",
               "duration_ms": 300, "method": "full-live"}),
    )["corr"]
        .as_str()
        .unwrap()
        .to_string();
    wait_for(Duration::from_secs(10), "transition.done", || {
        (!logs_of(&mut c, "transition.done").is_empty()).then_some(())
    });
    std::thread::sleep(Duration::from_millis(800));
    let wav = root.join("sink.wav");
    // The tone already plays: the runs before the recorder is real-time (rtkit asked again within `rt_wait`) are its
    // own lateness, not the analyses' (none runs before it returns).
    let (rec, promoted) = record_sink_rt(&pw, &wav);
    std::thread::sleep(Duration::from_millis(500));
    let t0 = now_ms(&mut c);
    const ANALYSES: usize = 12;
    let mut done_at = Vec::new();
    for n in 1..=ANALYSES {
        c.ok("probe", json!({"name": "dropout", "args": {"corr": corr}}));
        let ev = wait_for(Duration::from_secs(10), "probe.dropout", || {
            let evs = logs_of(&mut c, "probe.dropout");
            (evs.len() >= n).then(|| evs[n - 1].clone())
        });
        done_at.push(((ev["t_mono_ms"].as_f64().unwrap() - t0) / 1000.0 * 100.0).round() / 100.0);
        std::thread::sleep(Duration::from_millis(150));
    }
    std::thread::sleep(Duration::from_millis(300));
    let lost = lost_cycles(&pw);
    let (left, all_runs) = stop_sink_recording(rec, &wav);
    let runs = promoted_runs(&all_runs, promoted);
    let audible = left.iter().filter(|v| v.abs() > 0.01).count();
    println!(
        "recorder real-time from frame {promoted:?}: {} runs before it left out of {all_runs:?}",
        all_runs.len() - runs.len()
    );
    println!(
        "F4: {ANALYSES} analyses (done at {done_at:?} s after t0), {:.1} s recorded ({:.1} s \
         audible): exact-silence runs {runs:?}; graph cycles lost {lost:?}",
        left.len() as f64 / 48_000.0,
        audible as f64 / 48_000.0
    );
    assert!(audible > 48_000, "the recording holds the tone");
    // A forked player loses 4–5 cycles per analysis (50–65 runs in these 12); a debug build
    // beside CPU-bound work can still lose one to plain lateness while an analysis decodes (none
    // without analyses under the same load), so a loaded run is allowed one in four analyses,
    // as the switch recordings allow some (`assert_no_lost_cycles`).
    assert!(
        runs.len() <= ANALYSES / 4,
        "the analyses skipped graph cycles at the sink: {runs:?} ({} runs in {ANALYSES} \
         analyses — a fork per decode loses several per analysis) {}{}",
        runs.len(),
        recorder_note(&lost),
        if promoted.is_none() { " (the recorder was never made real-time: the whole recording is scored)" } else { "" }
    );
}

/// The loudest 1 ms block 150–450 ms after now (the bus meter).
fn loudest_after(c: &mut Client, what: &str) -> f64 {
    let t = bus_now(c);
    std::thread::sleep(Duration::from_millis(500));
    let s = meter_samples(c, t + 150.0, t + 450.0);
    let loudest = s.iter().map(|s| s.1).fold(-200.0, f64::max);
    println!("{what}: loudest 1 ms block {loudest:.1} dB");
    loudest
}

/// Scenes and the bus: the player-pause gate and parking (every output gone) both leave
/// the bus silent and come back on flowing audio with the same worker; a destroy ramps the
/// stream out before it goes (never a cut).
#[test]
fn scene_pause_park_and_destroy_on_the_bus() {
    let Some((serial, root, pw)) = private_pw() else {
        return;
    };
    let srv = scene_audio_serve(&pw, root, serial);
    let mut c = srv.client();
    let id = playing_tone_scene(&mut c, "api-audio-pause", 1000.0);
    let pid = worker_of(&mut c, &id)["pid"].clone();
    // The player pause.
    c.ok("set", json!({"path": "player.paused", "value": true}));
    assert!(loudest_after(&mut c, "player paused") <= -90.0);
    let blocks = worker_of(&mut c, &id)["audio"]["envelope_blocks"]
        .as_u64()
        .unwrap();
    let t = now_ms(&mut c);
    c.ok("set", json!({"path": "player.paused", "value": false}));
    onset_after_flow(&mut c, &id, "pause", t);
    std::thread::sleep(Duration::from_millis(300));
    let db = bus_db(&mut c, 200.0);
    assert!((db + 23.0).abs() < 3.0, "resumed: {db}");
    assert!(
        worker_of(&mut c, &id)["audio"]["envelope_blocks"]
            .as_u64()
            .unwrap()
            > blocks,
        "the stream kept running"
    );
    // Parking.
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-1"}));
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-2"}));
    assert!(loudest_after(&mut c, "parked") <= -90.0);
    let t = now_ms(&mut c);
    c.ok(
        "headless.add_output",
        json!({"name": "VIRTUAL-1", "width": 640, "height": 360, "hz": 60}),
    );
    onset_after_flow(&mut c, &id, "anticlick", t);
    std::thread::sleep(Duration::from_millis(300));
    let db = bus_db(&mut c, 200.0);
    assert!((db + 23.0).abs() < 3.0, "unparked: {db}");
    assert_eq!(worker_of(&mut c, &id)["pid"], pid, "same worker");
    // Destroy: the retire ramp, then the stream goes — never cut while audible.
    let t = bus_now(&mut c);
    c.ok("destroy", json!({ "id": id }));
    std::thread::sleep(Duration::from_millis(500));
    let s = meter_samples(&mut c, t - 20.0, t + 400.0);
    // 1 kHz: each 1 ms sample is the level. From leaving the tone's level to silence must
    // take a ramp's time (30 ms linear in amplitude), not a block or two.
    let fall = s.iter().find(|p| p.1 < -24.0).expect("the tone fades").0;
    let silent = s
        .iter()
        .find(|p| p.0 > fall && p.1 <= -90.0)
        .expect("silent after")
        .0;
    println!("destroy: −1 dB → silent in {:.0} ms", silent - fall);
    assert!(
        silent - fall >= 20.0,
        "a cut, not a ramp: silent {:.0} ms after it started falling",
        silent - fall
    );
    let name = format!("liascape-player-scene.{id}");
    wait_for(Duration::from_secs(2), "the stream gone", || {
        (!pw_nodes(&pw).contains(&name)).then_some(())
    });
}

/// The `i7_bus_reconnects_after_pipewire_restart` pattern for a scene: PipeWire dies and
/// comes back → the scene's stream is rebuilt on the bus, its tone is back, and the ramp-in
/// (`gain.pause`) waited for the scene's own flowing audio — the same worker throughout.
#[test]
fn scene_reroutes_after_pipewire_restart() {
    let Some((serial, root, mut pw)) = private_pw() else {
        return;
    };
    let srv = scene_audio_serve(&pw, root, serial);
    let mut c = srv.client();
    let id = playing_tone_scene(&mut c, "api-audio-pwrestart", 1000.0);
    let pid = worker_of(&mut c, &id)["pid"].clone();
    let bus_state = |c: &mut Client| c.ok("probe", json!({"name": "bus"}))["state"].clone();
    pw.kill();
    wait_for(Duration::from_secs(3), "bus down", || {
        (bus_state(&mut c) == json!("down")).then_some(())
    });
    wait_for(Duration::from_secs(2), "re-routed to the default", || {
        (worker_of(&mut c, &id)["audio"]["route"] == json!("default")).then_some(())
    });
    let t_down = now_ms(&mut c);
    pw.start();
    wait_for(Duration::from_secs(10), "bus back up", || {
        (bus_state(&mut c) == json!("up")).then_some(())
    });
    wait_for(
        Duration::from_secs(5),
        "the scene's tone on the bus again",
        || (bus_db(&mut c, 200.0) > -26.0).then_some(()),
    );
    let name = format!("liascape-player-scene.{id}");
    assert!(pw_nodes(&pw).contains(&name), "the stream is back");
    onset_after_flow(&mut c, &id, "pause", t_down);
    assert_eq!(worker_of(&mut c, &id)["pid"], pid, "same worker");
}

/// Cold boot, the scene half: a scene opened while the bus is down plays its
/// worker stream on the default route (no PipeWire yet), and when the bus comes up on its
/// own the worker is re-routed onto it (`ToWorker::Route`), same worker, its tone on the bus,
/// the ramp-in held on flowing audio.
#[test]
fn scene_moves_onto_a_bus_that_comes_up_late() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    if !PrivatePw::available() {
        println!("SKIP: no pipewire/wireplumber binaries for a private instance");
        return;
    }
    let root = new_root();
    let mut pw = PrivatePw::new(root.join("pw"));
    let run = pw.run_dir();
    let srv = Serve::spawn_env(
        root,
        &[
            "--ao",
            "pipewire",
            "--clock",
            "real",
            "--log-level",
            "debug",
        ],
        &[
            ("PIPEWIRE_RUNTIME_DIR", run.as_path()),
            ("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", Path::new("1")),
        ],
        Some(serial),
    );
    let mut c = srv.client();
    let id = create_scene(&mut c, "api-audio-late-bus", &tone_scene(1000.0), json!({}));
    show_all(&mut c, &id);
    wait_for(Duration::from_secs(5), "the scene playing", || {
        (f64_of(&mut c, &format!("{id}.time_pos")).unwrap_or(0.0) > 0.3).then_some(())
    });
    let w = worker_of(&mut c, &id);
    assert_eq!(w["audio"]["route"], json!("default"), "{w}");
    let pid = w["pid"].clone();
    let t_start = now_ms(&mut c);
    pw.start();
    wait_for(Duration::from_secs(20), "the bus up on its own", || {
        (c.ok("probe", json!({"name": "bus"}))["state"] == json!("up")).then_some(())
    });
    wait_for(Duration::from_secs(3), "the worker re-routed to the bus", || {
        (worker_of(&mut c, &id)["audio"]["route"]
            == json!({"device": "pipewire/liascape-player-bus"}))
        .then_some(())
    });
    wait_for(Duration::from_secs(5), "the scene's tone on the bus", || {
        (bus_db(&mut c, 200.0) > -26.0).then_some(())
    });
    assert!(
        pw_nodes(&pw).contains(&format!("liascape-player-scene.{id}")),
        "the scene's stream is on the private PipeWire"
    );
    onset_after_flow(&mut c, &id, "pause", t_start);
    assert_eq!(worker_of(&mut c, &id)["pid"], pid, "same worker");
}

/// CPU of `pid` over `secs` (% of one core): `(the whole process, its thread named comm)`.
fn cpu_of_thread(pid: u32, comm: &str, secs: f64) -> (f64, f64) {
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64;
    let a = thread_ticks(pid);
    std::thread::sleep(Duration::from_secs_f64(secs));
    let b = thread_ticks(pid);
    let (mut total, mut named) = (0u64, 0u64);
    for (tid, (c, t1)) in &b {
        let d = t1.saturating_sub(a.get(tid).map_or(0, |(_, t)| *t));
        total += d;
        if c == comm {
            named += d;
        }
    }
    let pct = |t: u64| t as f64 / hz / secs * 100.0;
    (pct(total), pct(named))
}

/// On-machine (opt-in, `LIASCAPE_PLAYER_TEST_SCENES=<…/431960>`, else SKIP; FAIL under
/// `LIASCAPE_REQUIRE_SCENES=1`): a real Workshop scene with a sound stream (2371103399) plays its
/// sound through LWE's host driver into the worker's stream on a PRIVATE PipeWire's bus —
/// never the owner's speakers — at 1×, 1.5× and 0.5× (time-stretched, pitch kept); the bus
/// level matches the worker's own envelope (gain 0 dB) and the worker's CPU is reported.
#[test]
fn real_scene_sound_on_the_bus() {
    let require = std::env::var("LIASCAPE_REQUIRE_SCENES").is_ok_and(|v| v == "1");
    let Some(root) = std::env::var_os("LIASCAPE_PLAYER_TEST_SCENES").map(PathBuf::from) else {
        assert!(
            !require,
            "LIASCAPE_REQUIRE_SCENES=1 but LIASCAPE_PLAYER_TEST_SCENES is not set"
        );
        println!("SKIP: LIASCAPE_PLAYER_TEST_SCENES is not set");
        return;
    };
    let Some((serial, sroot, pw)) = private_pw() else {
        assert!(!require, "LIASCAPE_REQUIRE_SCENES=1 but no private PipeWire");
        return;
    };
    let srv = scene_audio_serve(&pw, sroot, serial);
    let mut c = srv.client();
    let dir = root.join("2371103399");
    let id = create_src(&mut c, json!({"kind": "scene", "path": s(&dir)}));
    show_all(&mut c, &id);
    wait_for(Duration::from_secs(10), "the scene playing", || {
        (f64_of(&mut c, &format!("{id}.time_pos")).unwrap_or(0.0) > 0.5).then_some(())
    });
    let w = worker_of(&mut c, &id);
    assert_eq!(w["audio"]["has_audio"], json!(true), "{w}");
    let db = wait_for(
        Duration::from_secs(10),
        "the scene's sound on the bus",
        || {
            let db = bus_db(&mut c, 500.0);
            (db > -70.0).then_some(db)
        },
    );
    println!("2371103399 on the bus: {db:.1} dB");
    let pid = w["pid"].as_u64().unwrap() as u32;
    for speed in [1.0, 1.5, 0.5, 1.0] {
        c.ok(
            "set",
            json!({"path": format!("{id}.speed"), "value": speed}),
        );
        std::thread::sleep(Duration::from_millis(500));
        let t0 = bus_now(&mut c);
        let secs = 5.0;
        let (cpu, audio_cpu) = cpu_of_thread(pid, "lia-scene-audio", secs);
        let s = meter_samples(&mut c, t0, t0 + secs * 1000.0);
        let bus = power_mean_db(&s);
        let env = worker_of(&mut c, &id)["audio"].clone();
        // Exactly-silent 1 ms blocks (this scene's sound has none at 1×: a dropout). A
        // release worker reads 0 at every speed; a debug one misses 64-frame graph cycles on
        // its WSOLA steps (1–2 ms holes at ≠ 1×), which the < 20 ms bound tolerates.
        let (mut run, mut longest) = (0, 0);
        for p in &s {
            run = if p.1 <= -95.9 { run + 1 } else { 0 };
            longest = longest.max(run);
        }
        let silent = s.iter().filter(|p| p.1 <= -95.9).count();
        println!(
            "speed {speed}: bus {bus:.1} dB, {silent} silent 1 ms blocks (longest run \
             {longest} ms), worker CPU {cpu:.1} % (audio thread {audio_cpu:.1} %), envelope {}",
            env["envelope_dbfs"]
        );
        assert!(bus > -70.0, "sound at {speed}x: {bus}");
        assert!(longest < 20, "a gap at {speed}x: {longest} ms of silence");
    }
}

// ---------------------------------------------------------------- scene fps

/// A real-clock, content-paced scene server (presents only on picture changes, like Wayland).
fn paced_scene_serve() -> Option<Serve> {
    let mut srv = scene_serve(&[])?;
    let serial = srv._serial.take();
    drop(srv);
    Some(scene_serve_in(
        &["--clock", "real", "--redraw-policy", "content"],
        serial,
    ))
}

/// One window's rates, per second: each output's presents (`frames` probe totals) and the
/// frames scene `id` latched (`workers` probe), over the wall time between the two reads.
struct GateRates {
    v1: f64,
    v2: f64,
    latched: f64,
}

impl GateRates {
    /// Output `out` presented what its gate lets through: `gate` presents/s, or every frame the
    /// scene delivered when that is fewer — the baseline measured in the same window (on a loaded
    /// machine the worker misses ticks; the gate can't present frames that never
    /// came). A gate that isn't applied (or applied late) still reads as the other rate.
    fn check(&self, out: &str, presents: f64, gate: f64, tol: f64) {
        let want = gate.min(self.latched);
        assert!(
            (presents - want).abs() <= tol,
            "{out}: {presents:.2} presents/s, want {want:.2} ± {tol} (gate {gate}/s, the scene \
             latched {:.2}/s)",
            self.latched
        );
    }
}

/// [`GateRates`] over `d`.
fn gate_rates(c: &mut Client, id: &str, d: Duration) -> GateRates {
    let presents = |f: &Value, o: &str| {
        f["outputs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["name"] == o)
            .unwrap_or_else(|| panic!("no {o}: {f}"))["totals"]["presents"]
            .as_u64()
            .unwrap() as f64
    };
    let latched = |c: &mut Client| worker_of(c, id)["latched"].as_f64().unwrap();
    let f0 = c.ok("probe", json!({"name": "frames"}));
    let t0 = Instant::now();
    let l0 = latched(c);
    std::thread::sleep(d);
    let f1 = c.ok("probe", json!({"name": "frames"}));
    let l1 = latched(c);
    let s = t0.elapsed().as_secs_f64();
    GateRates {
        v1: (presents(&f1, "VIRTUAL-1") - presents(&f0, "VIRTUAL-1")) / s,
        v2: (presents(&f1, "VIRTUAL-2") - presents(&f0, "VIRTUAL-2")) / s,
        latched: (l1 - l0) / s,
    }
}

/// One scene worker serves both outputs and ticks at the faster one's rate; each
/// output presents its frames at most at its own `eff(scene_fps, refresh)` — VIRTUAL-1
/// (scene_fps 60) every frame, VIRTUAL-2 (15) a quarter of them.
#[test]
fn per_output_scene_fps_gates_presents() {
    let Some(srv) = paced_scene_serve() else {
        return;
    };
    let mut c = srv.client();
    c.ok("set", json!({"path": "out:VIRTUAL-1.scene_fps", "value": 60}));
    c.ok("set", json!({"path": "out:VIRTUAL-2.scene_fps", "value": 15}));
    let id = create_scene(&mut c, "api-t8-gate", &synth(Pattern::FrameIndex), json!({}));
    show_all(&mut c, &id);
    wait_playing(&mut c, &id, 0.5);
    let w = worker_of(&mut c, &id);
    assert_eq!(w["fps_target"], json!(60.0), "the fastest output's rate: {w}");
    let r = gate_rates(&mut c, &id, Duration::from_secs(2));
    println!(
        "scene latched {:.1}/s: VIRTUAL-1 {:.1} presents/s, VIRTUAL-2 {:.1}",
        r.latched, r.v1, r.v2
    );
    assert!(r.latched >= 30.0, "the scene latched only {:.2}/s", r.latched);
    r.check("VIRTUAL-1", r.v1, 60.0, 3.0);
    r.check("VIRTUAL-2", r.v2, 15.0, 2.0);
}

/// `out:<c>.scene_fps` is live — the worker's tick rate and each output's presents
/// follow every change within 0.5 s, on the same worker (no respawn, no Ready).
#[test]
fn scene_fps_change_is_live_same_pid() {
    let Some(srv) = paced_scene_serve() else {
        return;
    };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["source.ready", "worker."]}));
    let id = create_scene(&mut c, "api-t8-live", &synth(Pattern::FrameIndex), json!({}));
    show_all(&mut c, &id);
    wait_playing(&mut c, &id, 0.5);
    let pid = worker_of(&mut c, &id)["pid"].clone();
    let target = |c: &mut Client, want: f64| {
        wait_for(Duration::from_millis(500), "the new tick rate", || {
            (worker_of(c, &id)["fps_target"].as_f64() == Some(want)).then_some(())
        });
    };
    // Each window: the scene ticks at `rate` (its fastest output's), and each output presents
    // what its gate lets through of the frames the scene latched in that window (under the
    // parallel suite the worker loses frames — VIRTUAL-2 at 60 once fell outside
    // 60 ± 3 on the absolute bound; a gate not applied live still reads as the other rate).
    let window = |c: &mut Client, label: &str, rate: f64, g1: f64, g2: f64| {
        let r = gate_rates(c, &id, Duration::from_secs(2));
        println!(
            "{label}: {:.1} / {:.1} presents/s, the scene latched {:.1}/s",
            r.v1, r.v2, r.latched
        );
        assert!(
            r.latched >= 0.5 * rate,
            "{label}: the scene latched only {:.2}/s of {rate}",
            r.latched
        );
        let tol = |g: f64| if g >= 60.0 { 3.0 } else { 2.0 };
        r.check(&format!("{label} VIRTUAL-1"), r.v1, g1, tol(g1));
        r.check(&format!("{label} VIRTUAL-2"), r.v2, g2, tol(g2));
    };
    target(&mut c, 15.0);
    window(&mut c, "default 15/15 (WE's)", 15.0, 15.0, 15.0);
    c.ok("set", json!({"path": "out:*.scene_fps", "value": 30}));
    target(&mut c, 30.0);
    std::thread::sleep(Duration::from_millis(300));
    window(&mut c, "30/30", 30.0, 30.0, 30.0);
    c.ok("set", json!({"path": "out:VIRTUAL-1.scene_fps", "value": 60}));
    target(&mut c, 60.0);
    std::thread::sleep(Duration::from_millis(300));
    window(&mut c, "60/30", 60.0, 60.0, 30.0);
    // 0 = the output's refresh (60 here) on VIRTUAL-2; then both down to 15.
    c.ok("set", json!({"path": "out:VIRTUAL-2.scene_fps", "value": 0}));
    std::thread::sleep(Duration::from_millis(300));
    window(&mut c, "60/0(=60)", 60.0, 60.0, 60.0);
    c.ok("set", json!({"path": "out:*.scene_fps", "value": 15}));
    target(&mut c, 15.0);
    std::thread::sleep(Duration::from_millis(300));
    window(&mut c, "15/15", 15.0, 15.0, 15.0);
    assert_eq!(worker_of(&mut c, &id)["pid"], pid, "the same worker throughout");
    let evs = c.drain_events();
    let readies = evs
        .iter()
        .filter(|e| e["event"] == "source.ready" && e["id"] == json!(id))
        .count();
    assert!(readies <= 1, "no second load: {evs:?}");
    let count = |k: &str| evs.iter().filter(|e| e["event"] == k).count();
    assert_eq!(count("worker.spawned"), 1, "one worker: {evs:?}");
    assert_eq!(count("worker.restart"), 0, "{evs:?}");
}

// ---------------------------------------------------------------- VRAM

/// A real-clock synthetic-scene server whose VRAM sampler reads `vram.json` in its root
/// (`LIASCAPE_PLAYER_VRAM_PROBE=fake:…`), sampled every 50 ms with short holds
/// (`LIASCAPE_PLAYER_VRAM_TIMING` = interval 50, enter 300, resume 600, settle 200, scene 1000 ms).
/// The file starts at 8 GiB with 6000 MiB free.
fn vram_serve() -> Option<(Serve, PathBuf)> {
    vram_serve_with(&[])
}

/// The rule's test timing (`LIASCAPE_PLAYER_VRAM_TIMING`: interval, enter, resume, settle, scene
/// hold in ms).
const VRAM_TIMING: &str = "50,300,600,200,1000";

/// [`vram_serve`] with `extra` in the server's environment.
fn vram_serve_with(extra: &[(&str, &Path)]) -> Option<(Serve, PathBuf)> {
    vram_serve_timed(VRAM_TIMING, extra)
}

/// [`vram_serve_with`] under the rule's `timing`.
fn vram_serve_timed(timing: &str, extra: &[(&str, &Path)]) -> Option<(Serve, PathBuf)> {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return None;
    }
    let root = new_root();
    let file = root.join("vram.json");
    write_vram(&file, 6000.0, &[]);
    let probe = PathBuf::from(format!("fake:{}", file.display()));
    let mut env: Vec<(&str, &Path)> = vec![
        ("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", Path::new("1")),
        ("LIASCAPE_PLAYER_VRAM_PROBE", &probe),
        ("LIASCAPE_PLAYER_VRAM_TIMING", Path::new(timing)),
    ];
    env.extend_from_slice(extra);
    let srv = Serve::spawn_env(root, &["--clock", "real"], &env, Some(serial));
    Some((srv, file))
}

/// The fake sampler's next reading: an 8 GiB card with `free` MiB free, `procs` = (pid, MiB).
/// Written via a rename (a sample never reads half a file).
fn write_vram(file: &Path, free: f64, procs: &[(u64, f64)]) {
    let m: serde_json::Map<String, Value> = procs
        .iter()
        .map(|(p, v)| (p.to_string(), json!(v)))
        .collect();
    let tmp = file.with_extension("tmp");
    std::fs::write(
        &tmp,
        json!({"total_mib": 8192, "free_mib": free, "procs": m}).to_string(),
    )
    .unwrap();
    std::fs::rename(&tmp, file).unwrap();
}

/// Wait until `id`'s `time_pos` moved away from `from` (it plays; a looping clip may wrap).
fn wait_moving(c: &mut Client, id: &str, from: f64) {
    wait_for(Duration::from_secs(5), "playback to move on", || {
        f64_of(c, &format!("{id}.time_pos"))
            .filter(|t| (t - from).abs() > 0.05)
            .map(|_| ())
    });
}

fn vram_probe(c: &mut Client) -> Value {
    c.ok("probe", json!({"name": "vram"}))
}

fn events_named(evs: &[Value], name: &str) -> Vec<Value> {
    evs.iter().filter(|e| e["event"] == name).cloned().collect()
}

/// Wait (≤ `limit`) for an event named `name`, keeping everything received.
fn wait_event(c: &mut Client, seen: &mut Vec<Value>, name: &str, limit: Duration) -> Value {
    let t = Instant::now();
    loop {
        seen.extend(c.drain_events());
        if let Some(e) = seen.iter().find(|e| e["event"] == name) {
            return e.clone();
        }
        assert!(t.elapsed() < limit, "no {name} within {limit:?}: {seen:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The per-scene VRAM guard: off by default (a worker at 5000 MiB plays on); with
/// `player.scene_vram_limit_mib` 1536 a spike shorter than the 1 s hold is ignored, a worker
/// over it for the hold is stopped — `scene.vram_exceeded {used_mib, limit_mib}` and a
/// `source.error` "stopped: used 1800 MiB > limit 1536 MiB" (so the backend can advance), but
/// no crash record, no restart, not `broken`; its last frame stays shown.
#[test]
fn scene_over_vram_limit_is_stopped_not_crashed() {
    let Some((srv, file)) = vram_serve() else {
        return;
    };
    let mut c = srv.client();
    c.ok(
        "subscribe",
        json!({"topics": ["scene.vram_exceeded", "source.error", "worker."]}),
    );
    let mut spec = synth(Pattern::Solid);
    spec.rgb = [10, 200, 30];
    let id = create_scene(&mut c, "api-t8-vram", &spec, json!({}));
    show_all(&mut c, &id);
    wait_playing(&mut c, &id, 0.3);
    let pid = worker_of(&mut c, &id)["pid"].as_u64().unwrap();
    // Default: no limit.
    write_vram(&file, 6000.0, &[(pid, 5000.0)]);
    wait_for(Duration::from_secs(3), "the sampler measuring the worker", || {
        (vram_probe(&mut c)["scenes"][0]["used_mib"] == json!(5000.0)).then_some(())
    });
    std::thread::sleep(Duration::from_millis(1300));
    assert!(pid_alive(pid), "no limit by default");
    assert_eq!(worker_of(&mut c, &id)["vram_stopped"], Value::Null);
    // A spike shorter than the hold: ignored.
    c.ok("set", json!({"path": "player.scene_vram_limit_mib", "value": 1536}));
    wait_for(Duration::from_secs(3), "the over-limit timer", || {
        vram_probe(&mut c)["scenes"][0]["over_ms"]
            .as_f64()
            .map(|_| ())
    });
    write_vram(&file, 6000.0, &[(pid, 900.0)]);
    wait_for(Duration::from_secs(3), "the spike to pass", || {
        let v = vram_probe(&mut c);
        (v["scenes"][0]["used_mib"] == json!(900.0) && v["scenes"][0]["over_ms"].is_null())
            .then_some(())
    });
    assert!(pid_alive(pid), "a spike shorter than the hold is no reason");
    let mut seen = c.drain_events();
    assert!(events_named(&seen, "scene.vram_exceeded").is_empty(), "{seen:?}");
    // Over it for the hold: stopped.
    let t = Instant::now();
    write_vram(&file, 6000.0, &[(pid, 1800.0)]);
    let ev = wait_event(&mut c, &mut seen, "scene.vram_exceeded", Duration::from_secs(5));
    let took = t.elapsed();
    println!("stopped {took:?} after going over (hold 1 s): {ev}");
    assert!(took >= Duration::from_millis(900), "not before the hold: {took:?}");
    assert_eq!(ev["id"], json!(id));
    assert_eq!(ev["used_mib"], json!(1800.0));
    assert_eq!(ev["limit_mib"], json!(1536.0));
    // Kept in the outbox for a backend that's away
    let seq = ev["outbox_seq"].as_u64().unwrap_or_else(|| panic!("{ev}"));
    let r = c.ok("outbox.read", json!({"after": seq - 1, "limit": 1}));
    assert_eq!(r["events"][0]["kind"], json!("scene.vram_exceeded"), "{r}");
    assert_eq!(r["events"][0]["fields"]["used_mib"], json!(1800.0), "{r}");
    let err = wait_event(&mut c, &mut seen, "source.error", Duration::from_secs(2));
    let reason = err["reason"].as_str().unwrap();
    assert!(
        reason.contains("stopped: used 1800 MiB > limit 1536 MiB"),
        "the UI's text: {reason}"
    );
    wait_for(Duration::from_secs(2), "the worker to exit", || {
        (!pid_alive(pid)).then_some(())
    });
    let w = worker_of(&mut c, &id);
    assert_eq!(w["vram_stopped"]["used_mib"], json!(1800.0), "{w}");
    assert_eq!(w["restarts_60s"], json!(0), "{w}");
    assert_ne!(w["state"], json!("broken"), "not a crash: {w}");
    seen.extend(c.drain_events());
    for k in ["worker.restart", "worker.broken", "worker.hung"] {
        assert!(events_named(&seen, k).is_empty(), "{k}: {seen:?}");
    }
    assert_eq!(crash_files(&srv), 0, "no crash record");
    // The last frame stays.
    let p = srv.path("t8-vram.png");
    c.ok("capture", json!({"target": "out:VIRTUAL-1", "path": s(&p)}));
    near(png_pixel(&p, 320, 180), [10, 200, 30], 0, "the last frame");
}

/// `player.scene_vram_stop_shows` `nothing`: a scene the per-scene limit stops leaves its
/// outputs black (what an empty output draws), not its last frame; the choice is live both
/// ways on a scene already stopped, and the deliberate blank is never counted as a seam.
#[test]
fn scene_over_vram_limit_can_show_nothing() {
    let Some((srv, file)) = vram_serve() else {
        return;
    };
    let mut c = srv.client();
    c.ok(
        "subscribe",
        json!({"topics": ["scene.vram_exceeded"]}),
    );
    c.ok(
        "set",
        json!({"path": "player.scene_vram_stop_shows", "value": "nothing"}),
    );
    let mut spec = synth(Pattern::Solid);
    spec.rgb = [10, 200, 30];
    let id = create_scene(&mut c, "api-t8-vram-blank", &spec, json!({}));
    show_all(&mut c, &id);
    wait_playing(&mut c, &id, 0.3);
    let pid = worker_of(&mut c, &id)["pid"].as_u64().unwrap();
    let p = srv.path("t8-vram-blank.png");
    let shot = |c: &mut Client| {
        c.ok("capture", json!({"target": "out:VIRTUAL-1", "path": s(&p)}));
        png_pixel(&p, 320, 180)
    };
    near(shot(&mut c), [10, 200, 30], 0, "the scene before the stop");
    let seams0: u64 = seam_totals(&mut c).iter().map(|t| t.1).sum();
    c.ok("set", json!({"path": "player.scene_vram_limit_mib", "value": 1536}));
    write_vram(&file, 6000.0, &[(pid, 1800.0)]);
    let mut seen = Vec::new();
    wait_event(&mut c, &mut seen, "scene.vram_exceeded", Duration::from_secs(5));
    wait_for(Duration::from_secs(2), "the outputs to go black", || {
        (shot(&mut c)[..3] == [0, 0, 0]).then_some(())
    });
    assert_eq!(worker_of(&mut c, &id)["vram_stopped"]["used_mib"], json!(1800.0));
    // Live: the last frame comes back, then goes again.
    c.ok(
        "set",
        json!({"path": "player.scene_vram_stop_shows", "value": "last_frame"}),
    );
    wait_for(Duration::from_secs(2), "the last frame back", || {
        (shot(&mut c)[..3] == [10, 200, 30]).then_some(())
    });
    c.ok(
        "set",
        json!({"path": "player.scene_vram_stop_shows", "value": "nothing"}),
    );
    wait_for(Duration::from_secs(2), "black again", || {
        (shot(&mut c)[..3] == [0, 0, 0]).then_some(())
    });
    std::thread::sleep(Duration::from_millis(300));
    let seams: u64 = seam_totals(&mut c).iter().map(|t| t.1).sum();
    assert_eq!(seams, seams0, "a blank on purpose is not a seam");
}

/// An output plugged in while a VRAM-stopped scene shows nothing on purpose shows that scene
/// at once (blank is what it draws, not a wait): past the restored-layer timeout it still names
/// it, and `last_frame` brings the frame back there too.
#[test]
fn output_added_while_a_vram_stop_shows_nothing_keeps_the_scene() {
    let timeout = Path::new("1500");
    let Some((srv, file)) = vram_serve_with(&[("LIASCAPE_PLAYER_TEST_PENDING_TIMEOUT_MS", timeout)])
    else {
        return;
    };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["scene.vram_exceeded"]}));
    c.ok(
        "set",
        json!({"path": "player.scene_vram_stop_shows", "value": "nothing"}),
    );
    let mut spec = synth(Pattern::Solid);
    spec.rgb = [10, 200, 30];
    let id = create_scene(&mut c, "api-t8-vram-blank-hotplug", &spec, json!({}));
    show_all(&mut c, &id);
    wait_playing(&mut c, &id, 0.3);
    let pid = worker_of(&mut c, &id)["pid"].as_u64().unwrap();
    c.ok("set", json!({"path": "player.scene_vram_limit_mib", "value": 1536}));
    write_vram(&file, 6000.0, &[(pid, 1800.0)]);
    let mut seen = Vec::new();
    wait_event(&mut c, &mut seen, "scene.vram_exceeded", Duration::from_secs(5));
    let p = srv.path("t8-vram-blank-hotplug.png");
    let shot = |c: &mut Client, o: &str, x: u32, y: u32| {
        c.ok("capture", json!({"target": format!("out:{o}"), "path": s(&p)}));
        png_pixel(&p, x, y)
    };
    wait_for(Duration::from_secs(2), "VIRTUAL-1 to go black", || {
        (shot(&mut c, "VIRTUAL-1", 320, 180)[..3] == [0, 0, 0]).then_some(())
    });
    c.ok(
        "headless.add_output",
        json!({"name": "VIRTUAL-3", "width": 320, "height": 180, "hz": 60}),
    );
    std::thread::sleep(Duration::from_millis(2500));
    let st = c.ok("state", json!({}));
    assert_eq!(st["graph"]["lay:VIRTUAL-3:main"]["content"], json!(id), "{st}");
    assert_eq!(state_output(&st, "VIRTUAL-3")["pending"], Value::Null, "{st}");
    c.ok(
        "set",
        json!({"path": "player.scene_vram_stop_shows", "value": "last_frame"}),
    );
    for (o, x, y) in [("VIRTUAL-1", 320, 180), ("VIRTUAL-3", 160, 90)] {
        wait_for(Duration::from_secs(2), "the last frame back", || {
            (shot(&mut c, o, x, y)[..3] == [10, 200, 30]).then_some(())
        });
    }
}

/// A playing video on VIRTUAL-1 and a scene on VIRTUAL-2, for the low-VRAM rule.
fn video_and_scene(c: &mut Client, name: &str) -> (String, String) {
    let clip = ensure_clip("frame_index_120", ClipSpec::FrameIndex { frames: 120 });
    let v = create_src(c, json!({"path": s(&clip), "loop": true}));
    let mut spec = synth(Pattern::Solid);
    spec.rgb = [200, 40, 90];
    let sc = create_scene(c, name, &spec, json!({}));
    c.ok("set", json!({"path": "lay:VIRTUAL-1:main.content", "value": v}));
    c.ok("set", json!({"path": "lay:VIRTUAL-2:main.content", "value": sc}));
    wait_playing(c, &v, 0.5);
    wait_playing(c, &sc, 0.5);
    (v, sc)
}

/// The low-VRAM rule's default `stop`: free VRAM under the threshold for the enter hold
/// → every source pauses silently, then the video's decoder and the scene's worker are freed
/// (`vram.stopped`), each output keeping a still of its last frame and `player.paused` left as
/// the user set it; free again (minus what resuming takes back) for the resume hold → both
/// reopen where they were (`vram.resumed`), a new scene worker, playing on.
#[test]
fn low_vram_stop_frees_and_resumes_every_source() {
    let Some((srv, file)) = vram_serve() else {
        return;
    };
    let mut c = srv.client();
    let (v, sc) = video_and_scene(&mut c, "api-t8-low-stop");
    c.ok("subscribe", json!({"topics": ["vram.", "source."]}));
    let scene_pid = worker_of(&mut c, &sc)["pid"].as_u64().unwrap();
    let mut seen = Vec::new();
    let t = Instant::now();
    write_vram(&file, 300.0, &[]);
    let low = wait_event(&mut c, &mut seen, "vram.low", Duration::from_secs(5));
    let took = t.elapsed();
    assert!(took >= Duration::from_millis(280), "not before the enter hold: {took:?}");
    assert_eq!(low["mode"], json!("stop"));
    assert_eq!(low["low_mib"], json!(512.0));
    let stopped = wait_event(&mut c, &mut seen, "vram.stopped", Duration::from_secs(3));
    let ids: Vec<&str> = stopped["sources"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(ids.contains(&v.as_str()) && ids.contains(&sc.as_str()), "{stopped}");
    let st = c.ok("state", json!({}));
    assert_eq!(st["graph"]["player"]["vram_low_active"], json!(true));
    assert_eq!(st["graph"]["player"]["paused"], json!(false), "the user's pause untouched");
    wait_for(Duration::from_secs(2), "the scene worker to go", || {
        (!pid_alive(scene_pid)).then_some(())
    });
    let p = c.ok("probe", json!({"name": "sources"}));
    let hosted: Vec<&Value> = p["sources"].as_array().unwrap().iter().map(|s| &s["id"]).collect();
    assert!(!hosted.contains(&&json!(v)) && !hosted.contains(&&json!(sc)), "freed: {p}");
    // Stills of the last frames stay on screen; time stands still.
    let shot = srv.path("t8-low.png");
    c.ok("capture", json!({"target": "out:VIRTUAL-2", "path": s(&shot)}));
    near(png_pixel(&shot, 160, 90), [200, 40, 90], 0, "the scene's still");
    c.ok("capture", json!({"target": "out:VIRTUAL-1", "path": s(&shot)}));
    assert_ne!(png_pixel(&shot, 320, 300), [0, 0, 0, 0], "the video's still");
    let tv = f64_of(&mut c, &format!("{v}.time_pos")).unwrap();
    let ts = f64_of(&mut c, &format!("{sc}.time_pos")).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(f64_of(&mut c, &format!("{v}.time_pos")).unwrap(), tv, "frozen");
    assert!(events_named(&seen, "vram.recovered").is_empty(), "300 MiB free is still low");
    // A wallpaper created while stopped waits unopened (no decoder) until the resume.
    let clip = ensure_clip("frame_index_90", ClipSpec::FrameIndex { frames: 90 });
    let late = create_src(&mut c, json!({"path": s(&clip), "paused": true}));
    std::thread::sleep(Duration::from_millis(200));
    let vp = vram_probe(&mut c);
    assert_eq!(vp["hold"]["phase"], json!("held"), "{vp}");
    assert!(
        vp["suspended"].as_array().unwrap().contains(&json!(late)),
        "a new video waits: {vp}"
    );
    // Free again.
    write_vram(&file, 4000.0, &[]);
    let rec = wait_event(&mut c, &mut seen, "vram.recovered", Duration::from_secs(5));
    assert_eq!(rec["reason"], json!("free"));
    let resumed = wait_event(&mut c, &mut seen, "vram.resumed", Duration::from_secs(8));
    println!("{rec}\n{resumed}");
    assert_eq!(resumed["pending"], json!(0), "every source showed a frame first");
    let st = c.ok("state", json!({}));
    assert_eq!(st["graph"]["player"]["vram_low_active"], json!(false));
    let tv2 = f64_of(&mut c, &format!("{v}.time_pos")).unwrap();
    assert!(
        (tv2 - tv).rem_euclid(4.0) < 1.5,
        "the video resumed where it was ({tv} → {tv2})"
    );
    wait_moving(&mut c, &v, tv2);
    wait_playing(&mut c, &sc, ts + 0.3);
    wait_for(Duration::from_secs(5), "the late video to open", || {
        let p = c.ok("probe", json!({"name": "sources"}));
        p["sources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["id"] == json!(late))
            .then_some(())
    });
    let new_pid = worker_of(&mut c, &sc)["pid"].as_u64().unwrap();
    assert_ne!(new_pid, scene_pid, "a new worker");
    seen.extend(c.drain_events());
    assert_eq!(events_named(&seen, "vram.low").len(), 1, "one engage: {seen:?}");
}

/// The low-VRAM rule's `pause` mode: the low VRAM pauses everything (same scene worker, nothing freed) and
/// resumes after; a user pause made meanwhile survives the release.
#[test]
fn low_vram_pause_mode_pauses_without_freeing() {
    let Some((srv, file)) = vram_serve() else {
        return;
    };
    let mut c = srv.client();
    c.ok("set", json!({"path": "player.vram_low_mode", "value": "pause"}));
    let (v, sc) = video_and_scene(&mut c, "api-t8-low-pause");
    c.ok("subscribe", json!({"topics": ["vram."]}));
    let pid = worker_of(&mut c, &sc)["pid"].as_u64().unwrap();
    let mut seen = Vec::new();
    write_vram(&file, 200.0, &[]);
    let low = wait_event(&mut c, &mut seen, "vram.low", Duration::from_secs(5));
    assert_eq!(low["mode"], json!("pause"));
    std::thread::sleep(Duration::from_millis(300));
    let tv = f64_of(&mut c, &format!("{v}.time_pos")).unwrap();
    let ts = f64_of(&mut c, &format!("{sc}.time_pos")).unwrap();
    std::thread::sleep(Duration::from_millis(700));
    assert_eq!(f64_of(&mut c, &format!("{v}.time_pos")).unwrap(), tv, "paused");
    assert_eq!(f64_of(&mut c, &format!("{sc}.time_pos")).unwrap(), ts, "paused");
    seen.extend(c.drain_events());
    assert!(events_named(&seen, "vram.stopped").is_empty(), "pause frees nothing");
    assert_eq!(worker_of(&mut c, &sc)["pid"].as_u64(), Some(pid), "same worker");
    // Free again: playing on.
    write_vram(&file, 5000.0, &[]);
    wait_event(&mut c, &mut seen, "vram.resumed", Duration::from_secs(5));
    wait_moving(&mut c, &v, tv);
    wait_playing(&mut c, &sc, ts + 0.3);
    assert_eq!(worker_of(&mut c, &sc)["pid"].as_u64(), Some(pid), "same worker");
    // Low again, the user pauses meanwhile: still paused after the release.
    seen.clear();
    write_vram(&file, 200.0, &[]);
    wait_event(&mut c, &mut seen, "vram.low", Duration::from_secs(5));
    c.ok("set", json!({"path": "player.paused", "value": true}));
    write_vram(&file, 5000.0, &[]);
    wait_event(&mut c, &mut seen, "vram.resumed", Duration::from_secs(5));
    std::thread::sleep(Duration::from_millis(300));
    let t1 = f64_of(&mut c, &format!("{v}.time_pos")).unwrap();
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        f64_of(&mut c, &format!("{v}.time_pos")).unwrap(),
        t1,
        "the user's pause survives"
    );
    c.ok("set", json!({"path": "player.paused", "value": false}));
    wait_moving(&mut c, &v, t1);
}

/// [`vram_serve`] whose rule measures each stopped source's share 2 s after the stop
/// ([`held_with_big_reserve`] writes the post-stop sample within it, however slow the client).
fn vram_serve_slow_settle() -> Option<(Serve, PathBuf)> {
    vram_serve_timed("50,300,600,2000,1000", &[])
}

/// A video and a scene held by the low-VRAM `stop` hold with a big reserve (a
/// [`vram_serve_slow_settle`] server): the scene's worker used 3600 MiB and the compositor 100
/// when it engaged; after the stop the compositor uses 60, so the reserve settles at 3640 (the
/// scene's 3600 + the 40 the compositor freed; another process's VRAM in the sample is never
/// ours) and 3940 free − 3640 stays low. The hold is announced once (`vram.held`), its moving
/// numbers to subscribers only (`vram.waiting`, never the event log), and in `hello.vram_hold` /
/// `state.vram_hold`. Returns (video, scene).
fn held_with_big_reserve(
    c: &mut Client,
    file: &Path,
    name: &str,
    seen: &mut Vec<Value>,
) -> (String, String) {
    let me = c.ok("hello", json!({}))["pid"].as_u64().unwrap();
    let (v, sc) = video_and_scene(c, name);
    c.ok("subscribe", json!({"topics": ["vram.", "transition."]}));
    let scene_pid = worker_of(c, &sc)["pid"].as_u64().unwrap();
    let other = u64::from(std::process::id()); // this test binary: not the player's
    write_vram(file, 300.0, &[(me, 100.0), (scene_pid, 3600.0), (other, 3000.0)]);
    wait_event(c, seen, "vram.stopped", Duration::from_secs(5));
    let vp = vram_probe(c);
    assert_eq!(vp["rule"]["reserve_mib"], json!(3700.0), "ours only, at the engage: {vp}");
    write_vram(file, 3940.0, &[(me, 60.0), (other, 3000.0)]);
    wait_for(Duration::from_secs(5), "the reserve to settle at the held sources' share", || {
        let vp = vram_probe(c);
        let r = vp["rule"]["reserve_mib"].as_f64();
        r.is_some_and(|r| (r - 3640.0).abs() < 0.01).then_some(())
    });
    std::thread::sleep(Duration::from_millis(900)); // > the 600 ms resume hold
    seen.extend(c.drain_events());
    assert!(
        events_named(seen, "vram.recovered").is_empty(),
        "3940 − 3640 is still low: {seen:?}"
    );
    let held = events_named(seen, "vram.held");
    assert_eq!(held.len(), 1, "vram.held once per hold, though free and needed moved: {held:?}");
    assert_eq!(held[0]["reason"], json!("low_vram"), "{held:?}");
    let last = seen
        .iter()
        .rev()
        .find(|e| e["event"] == "vram.held" || e["event"] == "vram.waiting")
        .unwrap();
    assert_eq!(last["reason"], json!("low_vram"), "{last}");
    assert_eq!(last["free_mib"], json!(3940.0), "{last}");
    assert_eq!(last["needed_mib"], json!(768.0 + 3640.0), "{last}");
    let srcs = last["sources"].as_array().unwrap();
    assert!(srcs.contains(&json!(v)) && srcs.contains(&json!(sc)), "{last}");
    let logged = c.ok("logs", json!({"kind_prefix": "vram."}))["events"].clone();
    let logged: Vec<&str> = logged.as_array().unwrap().iter().filter_map(|e| e["kind"].as_str()).collect();
    assert_eq!(logged.iter().filter(|k| **k == "vram.held").count(), 1, "logged once: {logged:?}");
    assert!(!logged.contains(&"vram.waiting"), "the moving numbers stay out of the log: {logged:?}");
    for verb in ["hello", "state"] {
        let r = c.ok(verb, json!({}));
        let h = &r["vram_hold"];
        assert_eq!(h["needed_mib"], json!(768.0 + 3640.0), "{verb}.vram_hold: {r}");
        assert_eq!(h["free_mib"], json!(3940.0), "{verb}.vram_hold");
        assert_eq!(h["reason"], json!("low_vram"), "{verb}.vram_hold");
    }
    (v, sc)
}

/// A switch while the low-VRAM hold has a big reserve: it replaces both held sources, so their
/// reserve goes at once (`vram.held` again, needing only the resume bar), the rule recovers on
/// the free VRAM there is and B plays; the replaced sources never reopen.
#[test]
fn low_vram_apply_while_held_plays_once_memory_allows() {
    let Some((srv, file)) = vram_serve_slow_settle() else {
        return;
    };
    let mut c = srv.client();
    let mut seen = Vec::new();
    let (v, sc) = held_with_big_reserve(&mut c, &file, "api-t8-low-apply", &mut seen);
    seen.clear();
    let clip = ensure_clip("frame_index_90", ClipSpec::FrameIndex { frames: 90 });
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"path": s(&clip), "loop": true},
               "effect_id": "fade", "duration_ms": 200}),
    );
    let b = r["to"].as_str().unwrap().to_string();
    let corr = r["corr"].as_str().unwrap().to_string();
    let held = wait_for(Duration::from_secs(2), "the hold to drop the replaced sources", || {
        seen.extend(c.drain_events());
        events_named(&seen, "vram.held")
            .into_iter()
            .find(|e| e["needed_mib"] == json!(768.0))
    });
    assert_eq!(held["sources"], json!([b]), "only B is held now: {held}");
    assert_eq!(vram_probe(&mut c)["rule"]["reserve_mib"], json!(0.0));
    wait_event(&mut c, &mut seen, "vram.recovered", Duration::from_secs(5));
    let released = wait_event(&mut c, &mut seen, "vram.released", Duration::from_secs(8));
    assert_eq!(released["reason"], json!("free"), "{released}");
    wait_for(Duration::from_secs(8), "the switch to land", || {
        seen.extend(c.drain_events());
        seen.iter()
            .any(|e| e["event"] == "transition.done" && e["corr"] == json!(corr))
            .then_some(())
    });
    for e in events_named(&seen, "vram.resuming") {
        let ids = e["sources"].as_array().unwrap();
        assert!(
            !ids.contains(&json!(v)) && !ids.contains(&json!(sc)),
            "a replaced source reopened: {e}"
        );
    }
    let t = f64_of(&mut c, &format!("{b}.time_pos")).unwrap();
    wait_moving(&mut c, &b, t);
    assert!(!exists(&mut c, &v) && !exists(&mut c, &sc), "the replaced sources went");
    let vp = vram_probe(&mut c);
    assert_eq!(vp["hold"], Value::Null, "{vp}");
    assert_eq!(vp["suspended"], json!([]), "{vp}");
    assert_eq!(c.ok("hello", json!({}))["vram_hold"], Value::Null);
}

/// Stop while the low-VRAM hold has a big reserve: the hold clears at once (`vram.released`
/// `stopped`, nothing suspended, the rule back to normal), and the next wallpaper plays.
#[test]
fn low_vram_stop_clears_the_hold() {
    let Some((srv, file)) = vram_serve_slow_settle() else {
        return;
    };
    let mut c = srv.client();
    let mut seen = Vec::new();
    held_with_big_reserve(&mut c, &file, "api-t8-low-stopped", &mut seen);
    c.ok("stop", json!({}));
    let released = wait_event(&mut c, &mut seen, "vram.released", Duration::from_secs(2));
    assert_eq!(released["reason"], json!("stopped"), "{released}");
    let vp = vram_probe(&mut c);
    assert_eq!(vp["hold"], Value::Null, "{vp}");
    assert_eq!(vp["suspended"], json!([]), "{vp}");
    assert_eq!(vp["rule"]["state"], json!("normal"), "{vp}");
    let st = c.ok("state", json!({}));
    assert_eq!(st["graph"]["player"]["vram_low_active"], json!(false));
    assert_eq!(st["vram_hold"], Value::Null);
    let clip = ensure_clip("frame_index_90", ClipSpec::FrameIndex { frames: 90 });
    let n = create_src(&mut c, json!({"path": s(&clip), "loop": true}));
    show_all(&mut c, &n);
    wait_playing(&mut c, &n, 0.3);
}

/// A held source replaced on its layer and destroyed takes its reserve with it at once: only the
/// video's 40 MiB stays reserved, the rule recovers, and only the video reopens.
#[test]
fn low_vram_replaced_source_drops_its_reserve() {
    let Some((srv, file)) = vram_serve_slow_settle() else {
        return;
    };
    let mut c = srv.client();
    let mut seen = Vec::new();
    let (v, sc) = held_with_big_reserve(&mut c, &file, "api-t8-low-replaced", &mut seen);
    let col = color(&mut c, [0, 0, 255]);
    c.ok("set", json!({"path": "lay:VIRTUAL-2:main.content", "value": col}));
    c.ok("destroy", json!({"id": sc}));
    wait_for(Duration::from_secs(2), "the scene's reserve to go", || {
        let vp = vram_probe(&mut c);
        let r = vp["rule"]["reserve_mib"].as_f64();
        r.is_some_and(|r| (r - 40.0).abs() < 0.01).then_some(())
    });
    let resuming = wait_event(&mut c, &mut seen, "vram.resuming", Duration::from_secs(5));
    assert_eq!(resuming["sources"], json!([v]), "{resuming}");
    wait_event(&mut c, &mut seen, "vram.released", Duration::from_secs(8));
    let t = f64_of(&mut c, &format!("{v}.time_pos")).unwrap();
    wait_moving(&mut c, &v, t);
}

/// A switch whose effect is on screen when the low-VRAM hold engages finishes its effect on the
/// still frames instead of stopping half-way, in every mode: `transition.done` comes, B is left
/// shown and, under `stop` (and `switch`, which holds as `stop` for its first 10 s), freed only
/// after the effect ended. Then free again: B plays on.
#[test]
fn low_vram_lets_a_running_transition_finish() {
    let Some((srv, file)) = vram_serve() else {
        return;
    };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["vram.", "transition."]}));
    let clip = ensure_clip("frame_index_120", ClipSpec::FrameIndex { frames: 120 });
    let a = create_src(&mut c, json!({"path": s(&clip), "loop": true}));
    show_all(&mut c, &a);
    wait_playing(&mut c, &a, 0.3);
    for (i, mode) in ["stop", "pause", "switch"].into_iter().enumerate() {
        c.ok("set", json!({"path": "player.vram_low_mode", "value": mode}));
        let to = still_item(false, [[0, 0, 255], [0, 255, 0], [255, 0, 0]][i]);
        let r = c.ok(
            "transition",
            json!({"outputs": "out:*", "to": to, "effect_id": "fade", "duration_ms": 2500}),
        );
        let corr = r["corr"].as_str().unwrap().to_string();
        let b = r["to"].as_str().unwrap().to_string();
        let progress = |c: &mut Client| {
            let shown = content(c, "VIRTUAL-1");
            f64_of(c, &format!("{shown}.progress"))
        };
        wait_for(Duration::from_secs(5), "the effect on screen", || {
            progress(&mut c).filter(|p| *p >= 0.2).map(|_| ())
        });
        let mut seen = Vec::new();
        write_vram(&file, 300.0, &[]);
        wait_event(&mut c, &mut seen, "vram.low", Duration::from_secs(5));
        let at = progress(&mut c);
        let done = wait_event(&mut c, &mut seen, "transition.done", Duration::from_secs(5));
        assert_eq!(done["corr"], json!(corr), "{mode}: the effect finished from {at:?}");
        assert_eq!(content(&mut c, "VIRTUAL-1"), b, "{mode}: B is left shown");
        if mode != "pause" {
            wait_event(&mut c, &mut seen, "vram.stopped", Duration::from_secs(3));
            let order: Vec<&str> = seen
                .iter()
                .filter_map(|e| e["event"].as_str())
                .filter(|n| *n == "vram.stopped" || *n == "transition.done")
                .collect();
            assert_eq!(order, ["transition.done", "vram.stopped"], "{mode}: freed after the effect");
        }
        write_vram(&file, 6000.0, &[]);
        wait_event(&mut c, &mut seen, "vram.released", Duration::from_secs(8));
        wait_playing(&mut c, &b, 0.3);
        c.drain_events();
    }
}

/// `switch` mode with no rotation (a single wallpaper per output): the hold acts as `stop`, and
/// once it held for `switch_after` (1 s here) it finds nothing to switch to, so the still stays
/// (`vram.switched {to: null, stand_in: still, why: no_rotation}`, `hello.vram_hold.stand_in`)
/// with its memory freed, until memory allows; then both play on. A mode change to `stop` while
/// held keeps the sources stopped and drops the stand-in.
#[test]
fn low_vram_switch_shows_a_still_without_a_rotation() {
    let Some((srv, file)) = vram_serve_timed("50,300,600,200,1000,1000", &[]) else {
        return;
    };
    let mut c = srv.client();
    c.ok("set", json!({"path": "player.vram_low_mode", "value": "switch"}));
    let (v, sc) = video_and_scene(&mut c, "api-t8-low-switch");
    c.ok("subscribe", json!({"topics": ["vram."]}));
    let mut seen = Vec::new();
    write_vram(&file, 300.0, &[]);
    let stopped = wait_event(&mut c, &mut seen, "vram.stopped", Duration::from_secs(5));
    assert!(events_named(&seen, "vram.switched").is_empty(), "not before switch_after: {seen:?}");
    let ids = stopped["sources"].as_array().unwrap();
    assert!(ids.contains(&json!(v)) && ids.contains(&json!(sc)), "acts as stop: {stopped}");
    let sw = wait_event(&mut c, &mut seen, "vram.switched", Duration::from_secs(4));
    assert_eq!(sw["to"], Value::Null, "{sw}");
    assert_eq!((&sw["stand_in"], &sw["why"]), (&json!("still"), &json!("no_rotation")), "{sw}");
    let h = c.ok("hello", json!({}));
    assert_eq!(h["vram_hold"]["stand_in"], json!("still"), "{h}");
    assert_eq!(h["vram_switch"], Value::Null, "{h}");
    let st = c.ok("state", json!({}));
    assert_eq!(st["graph"]["player"]["vram_low_active"], json!(true), "still held");
    c.ok("set", json!({"path": "player.vram_low_mode", "value": "stop"}));
    wait_for(Duration::from_secs(2), "the stand-in to go with the mode", || {
        c.ok("hello", json!({}))["vram_hold"]["stand_in"].is_null().then_some(())
    });
    assert_eq!(vram_probe(&mut c)["hold"]["phase"], json!("held"), "still stopped");
    seen.extend(c.drain_events());
    assert_eq!(events_named(&seen, "vram.stopped").len(), 1, "stop ↔ switch frees nothing again");
    write_vram(&file, 6000.0, &[]);
    let rel = wait_event(&mut c, &mut seen, "vram.released", Duration::from_secs(8));
    assert_eq!(rel["reason"], json!("free"), "{rel}");
    let t = f64_of(&mut c, &format!("{v}.time_pos")).unwrap();
    wait_moving(&mut c, &v, t);
    wait_playing(&mut c, &sc, 0.3);
}

// ---------------------------------------------------------------- transitions × scenes

const T9_METHODS: [&str; 3] = ["full-live", "reveal", "frozen"];

/// Invariant #6 as seen through `state`: ≤ 2 unpaused sources (both outputs show the same
/// switch, so that is ≤ 2 per output) and, with `held`, nothing paused outside what an
/// in-flight transition holds on purpose. Every scene worker pid seen goes into `pids`.
fn t9_check(c: &mut Client, when: &str, held: bool, pids: &mut std::collections::BTreeSet<u64>) {
    let st = c.ok("state", json!({}));
    let allowed: std::collections::BTreeSet<String> = st["transitions"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|t| t["held"].as_array().cloned().unwrap_or_default())
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect();
    let mut live = Vec::new();
    for (id, n) in st["graph"].as_object().unwrap() {
        if n.get("gain_effective_db").is_none() || n["kind"] == "snapshot" {
            continue;
        }
        if n["paused"] == json!(false) {
            live.push(id.clone());
        } else if held {
            assert!(
                allowed.contains(id),
                "{when}: {id} is paused outside any held method: {}",
                st["transitions"]
            );
        }
    }
    assert!(
        live.len() <= 2,
        "{when}: {} unpaused sources: {live:?}",
        live.len()
    );
    for w in st["workers"].as_array().unwrap() {
        if let Some(p) = w["pid"].as_u64() {
            pids.insert(p);
        }
    }
}

/// Review Focus #5: Next spammed across scenes (keybind auto-repeat over S→S→S): 10 starts
/// 100 ms apart, every method → ≤ 2 unpaused sources per output whenever we look; once the
/// chain has settled, within 1 s: one live worker (the 10th's), every earlier pid reaped,
/// nothing left reaping, the 10th current and alone.
#[test]
fn scene_switch_storm_reaps_workers() {
    let Some(srv) = scene_serve(&["--clock", "real"]) else {
        return;
    };
    let mut c = srv.client();
    let a = create_scene(&mut c, "t9-storm-a", &synth(Pattern::FrameIndex), json!({}));
    show_all(&mut c, &a);
    wait_playing(&mut c, &a, 0.1);
    let dirs: Vec<PathBuf> = (0..3)
        .map(|i| common::synthetic_scene(&format!("t9-storm-{i}"), &synth(Pattern::FrameIndex)))
        .collect();
    let mut pids = std::collections::BTreeSet::new();
    t9_check(&mut c, "before", false, &mut pids);
    let mut last = String::new();
    for i in 0..10 {
        let r = c.ok(
            "transition",
            json!({"outputs": "out:*", "to": {"kind": "scene", "path": s(&dirs[i % 3])},
                   "effect_id": "fade", "duration_ms": 1000, "method": T9_METHODS[i % 3]}),
        );
        last = r["to"].as_str().unwrap().to_string();
        let until = Instant::now() + Duration::from_millis(100);
        while Instant::now() < until {
            t9_check(&mut c, &format!("after start #{i}"), false, &mut pids);
        }
    }
    wait_for(Duration::from_secs(10), "the storm settles", || {
        t9_check(&mut c, "settling", false, &mut pids);
        c.ok("state", json!({}))["transitions"]
            .as_array()
            .unwrap()
            .is_empty()
            .then_some(())
    });
    println!("storm: {} scene workers seen", pids.len());
    assert!(pids.len() >= 3, "workers were spawned: {pids:?}");
    let live_pid = wait_for(
        Duration::from_secs(1),
        "one live worker, the rest reaped",
        || {
            let p = c.ok("probe", json!({"name": "workers"}));
            let ws = p["workers"].as_array().unwrap();
            if ws.len() != 1 || ws[0]["id"] != json!(last) || p["reaping"] != json!(0) {
                return None;
            }
            let live = ws[0]["pid"].as_u64()?;
            pids.iter()
                .all(|&q| q == live || !pid_alive(q))
                .then_some(live)
        },
    );
    assert!(pid_alive(live_pid), "the 10th's worker lives");
    assert_eq!(content(&mut c, "VIRTUAL-1"), last);
    assert_eq!(content(&mut c, "VIRTUAL-2"), last);
    let st = c.ok("state", json!({}));
    let sources: Vec<&String> = st["graph"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, n)| n.get("gain_effective_db").is_some())
        .map(|(id, _)| id)
        .collect();
    assert_eq!(sources, vec![&last], "the 10th alone: {st}");
}

/// Invariant #6 with mixed kinds through the whole runtime: V, S, V, S … 10 starts, every
/// method, each one request, 100 ms or one running effect after the previous (by condition:
/// a scene's first frame takes > 100 ms, so plain 100 ms gaps would only ever supersede) →
/// ≤ 2 unpaused sources and nothing paused outside a transition's `held` whenever we look;
/// ≥ 1 commit and ≥ 1 supersede; the 10th target (a scene) current and alone, every other
/// scene worker reaped.
#[test]
fn rapid_interrupt_chain_mixed_kinds() {
    let Some(srv) = scene_serve(&["--clock", "real"]) else {
        return;
    };
    let mut c = srv.client();
    let red = s(&ensure_clip("tr_red_10s", RED_10S)).to_string();
    let blue = s(&ensure_clip("tr_blue_10s", BLUE_10S)).to_string();
    let a = create_src(&mut c, json!({"path": red, "loop": true}));
    show_all(&mut c, &a);
    wait_playing(&mut c, &a, 0.3);
    let scenes = [
        common::synthetic_scene("t9-mixed-1", &synth(Pattern::FrameIndex)),
        common::synthetic_scene("t9-mixed-2", &synth(Pattern::Solid)),
    ];
    let mut pids = std::collections::BTreeSet::new();
    let mut last = String::new();
    for i in 0..10 {
        let to = if i % 2 == 0 {
            json!({"path": if i % 4 == 0 { &blue } else { &red }, "loop": true})
        } else {
            json!({"kind": "scene", "path": s(&scenes[(i / 2) % 2])})
        };
        let r = c.ok(
            "transition",
            json!({"outputs": "out:*", "to": to, "effect_id": "fade", "duration_ms": 1000,
                   "method": T9_METHODS[(i + 1) % 3]}),
        );
        last = r["to"].as_str().unwrap().to_string();
        let corr = r["corr"].as_str().unwrap().to_string();
        t9_check(&mut c, &format!("after start #{i}"), true, &mut pids);
        match i % 3 {
            0 => {}
            1 => {
                let until = Instant::now() + Duration::from_millis(100);
                while Instant::now() < until {
                    t9_check(&mut c, &format!("after start #{i}"), true, &mut pids);
                }
            }
            _ => wait_for(Duration::from_secs(5), "the effect runs", || {
                t9_check(&mut c, &format!("running #{i}"), true, &mut pids);
                logs_of(&mut c, "transition.started")
                    .iter()
                    .any(|e| e["corr"] == json!(corr))
                    .then_some(())
            }),
        }
    }
    wait_for(Duration::from_secs(10), "the chain settles", || {
        t9_check(&mut c, "settling", true, &mut pids);
        c.ok("state", json!({}))["transitions"]
            .as_array()
            .unwrap()
            .is_empty()
            .then_some(())
    });
    let commits = logs_of(&mut c, "transition.handoff")
        .iter()
        .filter(|e| e["committed"] == json!(true))
        .count();
    let supersedes = logs_of(&mut c, "transition.cancelled")
        .iter()
        .filter(|e| e["reason"] == json!("superseded"))
        .count();
    println!(
        "mixed chain: {commits} commits, {supersedes} supersedes, {} scene workers",
        pids.len()
    );
    assert!(
        commits >= 1 && supersedes >= 1,
        "{commits} commits, {supersedes} supersedes"
    );
    assert!(
        logs_of(&mut c, "transition.failed").is_empty(),
        "no switch failed"
    );
    assert_eq!(
        content(&mut c, "VIRTUAL-1"),
        last,
        "the 10th target is current"
    );
    let st = c.ok("state", json!({}));
    let sources: Vec<&String> = st["graph"]
        .as_object()
        .unwrap()
        .iter()
        .filter(|(_, n)| n.get("gain_effective_db").is_some())
        .map(|(id, _)| id)
        .collect();
    assert_eq!(sources, vec![&last], "the 10th alone: {st}");
    wait_for(
        Duration::from_secs(1),
        "every other scene worker reaped",
        || {
            let p = c.ok("probe", json!({"name": "workers"}));
            let ws = p["workers"].as_array().unwrap();
            let live = ws.first().and_then(|w| w["pid"].as_u64())?;
            (ws.len() == 1
                && ws[0]["id"] == json!(last)
                && pids.iter().all(|&q| q == live || !pid_alive(q)))
            .then_some(())
        },
    );
}

/// The align rule for scenes where no output is left: with a parked scene there is no end to
/// wait for — an `align: end` switch is handed off at once, like `align: now`; from a parked
/// video it still waits for an output (its end can't come while it is parked).
#[test]
fn parked_scene_align_end_hands_off_at_once() {
    let Some(srv) = scene_serve(&["--clock", "real"]) else {
        return;
    };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["transition."]}));
    let a = create_scene(
        &mut c,
        "t9-parked-a",
        &synth(Pattern::FrameIndex),
        json!({}),
    );
    show_all(&mut c, &a);
    wait_playing(&mut c, &a, 0.1);
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-1"}));
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-2"}));
    wait_for(Duration::from_secs(2), "parked", || {
        (c.ok("state", json!({}))["parked"] == json!(a)).then_some(())
    });
    let red = s(&ensure_clip("tr_red_10s", RED_10S)).to_string();
    let mut corrs = Vec::new();
    for _ in 0..2 {
        let r = c.ok(
            "transition",
            json!({"outputs": "out:*", "to": {"path": red, "loop": true},
                   "effect_id": "fade", "duration_ms": 300, "align": "end"}),
        );
        assert_eq!(r["parked"], json!(true), "{r}");
        corrs.push(r["corr"].as_str().unwrap().to_string());
        std::thread::sleep(Duration::from_millis(50));
    }
    let evs = c.drain_events();
    let handed = |corr: &str| {
        evs.iter()
            .any(|e| e["corr"] == json!(corr) && e["event"] == "transition.handoff")
    };
    assert!(handed(&corrs[0]), "from a parked scene: at once: {evs:?}");
    assert!(!handed(&corrs[1]), "from a parked video: waits: {evs:?}");
}

// ------------------------------------------- scene loudness learned on first play

/// A real-clock `--ao null` server (the worker's real-time pull timer is the stream) whose scene
/// loudness window is `window_s` seconds of audible play (`LIASCAPE_PLAYER_LOUDNESS_WINDOW_S`).
fn loudness_serve(window_s: &str) -> Option<Serve> {
    loudness_serve_capped(window_s, "1800")
}

/// … and whose cap (total audible seconds measured over every play) is `cap_s`
/// (`LIASCAPE_PLAYER_LOUDNESS_CAP_S`).
fn loudness_serve_capped(window_s: &str, cap_s: &str) -> Option<Serve> {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return None;
    }
    Some(Serve::spawn_env(
        new_root(),
        &["--clock", "real", "--log-level", "debug"],
        &[
            ("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", Path::new("1")),
            ("LIASCAPE_PLAYER_LOUDNESS_WINDOW_S", Path::new(window_s)),
            ("LIASCAPE_PLAYER_LOUDNESS_CAP_S", Path::new(cap_s)),
        ],
        Some(serial),
    ))
}

/// Every `scene.loudness` event so far (of source `id`, or all with `None`).
fn loudness_events(c: &mut Client, id: Option<&str>) -> Vec<Value> {
    c.ok(
        "logs",
        json!({"kind_prefix": "scene.loudness", "min_level": "debug", "limit": 10000}),
    )["events"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| {
            e["kind"] == json!("scene.loudness") && id.is_none_or(|i| e["id"] == json!(i))
        })
        .cloned()
        .collect()
}

/// `id`'s learning progress (`workers` probe → `loudness`).
fn loudness_progress(c: &mut Client, id: &str) -> Value {
    worker_of(c, id)["loudness"].clone()
}

fn audible_s(c: &mut Client, id: &str) -> f64 {
    loudness_progress(c, id)["seconds"]
        .as_f64()
        .unwrap_or(-1.0)
}

/// A scene's integrated loudness is learned over its first
/// `window` seconds of audible play and reported ONCE as `scene.loudness {complete: true}` —
/// a stereo 1 kHz tone at −20 dBFS peak reads −20 LUFS (BS.1770; ±1 LU asserted). Measured
/// before the gain (a −30 dB `gain.user` doesn't move it) and at any speed (the stretch keeps
/// the level).
#[test]
fn scene_loudness_is_learned_once_after_its_window() {
    let Some(srv) = loudness_serve("2") else {
        return;
    };
    let mut c = srv.client();
    for (name, speed, gain) in [("api-loud-1x", 1.0, 0.0), ("api-loud-2x", 2.0, -30.0)] {
        let id = create_scene(
            &mut c,
            name,
            &tone_scene(1000.0),
            json!({"speed": speed, "gain.user": gain, "gain.normalize": 4.5}),
        );
        show_all(&mut c, &id);
        let t0 = now_ms(&mut c);
        let ev = wait_for(Duration::from_secs(15), "scene.loudness", || {
            loudness_events(&mut c, Some(&id)).into_iter().next()
        });
        println!("{name}: {ev}");
        let lufs = ev["lufs"].as_f64().unwrap();
        assert!((lufs + 20.0).abs() < 1.0, "{name}: lufs {lufs}");
        assert_eq!(ev["complete"], json!(true), "{ev}");
        let dir = common::synthetic_scene(name, &tone_scene(1000.0));
        assert_eq!(ev["path"], json!(s(&dir)), "{ev}");
        let secs = ev["seconds"].as_f64().unwrap();
        assert!((2.0..2.5).contains(&secs), "{name}: seconds {secs}");
        assert!((ev["peak_dbfs"].as_f64().unwrap() + 20.0).abs() < 0.5, "{ev}");
        // Learned after the window of real play, never before it.
        assert!(ev["t_mono_ms"].as_f64().unwrap() - t0 >= 2000.0, "{ev}");
        assert!(ev["state"]["counts"].is_array(), "the state to store: {ev}");
        // Measuring goes on, but the next report waits for another window.
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(loudness_events(&mut c, Some(&id)).len(), 1, "not before the next window");
        let p = loudness_progress(&mut c, &id);
        assert_eq!(p["done"], json!(false), "{p}");
        assert!(p["seconds"].as_f64().unwrap() > secs + 1.0, "still measuring: {p}");
        // Set once per play (`docs/decisions.md` § Set scene normalization once per play): the
        // player reports, the backend decides — a report
        // never moves the source's normalization itself (no ramp, no step; the worker's stream gain
        // is still the create values' sum), measured pre-gain whatever it is.
        let norm = c.ok("get", json!({"path": format!("{id}.gain.normalize")}))["value"].clone();
        assert_eq!(norm, json!(4.5), "{name}: gain.normalize after a report");
        let ramps = c.ok("logs", json!({"kind_prefix": "anim.start", "limit": 10000}))["events"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["path"].as_str().is_some_and(|p| p.starts_with(&format!("{id}.gain"))))
            .count();
        assert_eq!(ramps, 0, "{name}: nothing ramped its gains");
        let wg = worker_of(&mut c, &id)["audio"]["gain_db"].as_f64().unwrap();
        assert!((wg - (gain + 4.5)).abs() < 1e-6, "{name}: the stream's gain {wg}");
        c.ok("destroy", json!({"id": id}));
        // What was measured since: one report at the end.
        let evs = wait_for(Duration::from_secs(3), "the end's report", || {
            let e = loudness_events(&mut c, Some(&id));
            (e.len() == 2).then_some(e)
        });
        let end = &evs[1];
        assert!(end["seconds"].as_f64().unwrap() > secs + 1.0, "{end}");
        assert!((end["lufs"].as_f64().unwrap() + 20.0).abs() < 1.0, "{end}");
        assert_eq!(end["session_s"], end["seconds"], "no seed: {end}");
    }
}

/// Measuring continues across plays, so the estimate keeps improving. Play 1 reports its measurement's `state`; play 2 — a new source of the same
/// scene seeded with it (`loudness_seed`, what the backend sends from the index) — continues
/// it: its reports cover both plays (`seconds` = seed + its own, `seed_s`, `session_s`), and
/// the integration is over both: a −20 dBFS play then a −23 dBFS play read their energy mean
/// (−21.2 LUFS), not either alone. Seeded with the window already, play 2 reports after a
/// window of its own play.
#[test]
fn scene_loudness_accumulates_over_two_plays() {
    let Some(srv) = loudness_serve("2") else {
        return;
    };
    let mut c = srv.client();
    let name = "api-loud-refine";
    let a = create_scene(&mut c, name, &tone_scene(1000.0), json!({}));
    show_all(&mut c, &a);
    let first = wait_for(Duration::from_secs(15), "play 1's report", || {
        loudness_events(&mut c, Some(&a)).into_iter().next()
    });
    c.ok("destroy", json!({"id": a}));
    // Its last word: the end's report (or the window's, if nothing much followed).
    std::thread::sleep(Duration::from_millis(500));
    let last = loudness_events(&mut c, Some(&a)).pop().unwrap();
    println!("play 1: {first}\n  last: {last}");
    let s1 = last["seconds"].as_f64().unwrap();
    assert!((last["lufs"].as_f64().unwrap() + 20.0).abs() < 0.5, "{last}");
    // Play 2: the same folder, its tone 3 dB quieter now, seeded with play 1's state.
    let mut quieter = tone_scene(1000.0);
    quieter.tone_dbfs = -23.0;
    let b = create_scene(
        &mut c,
        name,
        &quieter,
        json!({"loudness_seed": last["state"].clone()}),
    );
    let p = loudness_progress(&mut c, &b);
    assert!((p["seed_s"].as_f64().unwrap() - s1).abs() < 1e-6, "seeded: {p}");
    assert!((p["seconds"].as_f64().unwrap() - s1).abs() < 1e-6, "{p}");
    show_all(&mut c, &b);
    let ev = wait_for(Duration::from_secs(15), "play 2's report", || {
        loudness_events(&mut c, Some(&b)).into_iter().next()
    });
    println!("play 2: {ev}");
    let (secs, own) = (
        ev["seconds"].as_f64().unwrap(),
        ev["session_s"].as_f64().unwrap(),
    );
    assert!((own - 2.0).abs() < 0.15, "a window of its own play: {ev}");
    assert!((secs - (s1 + own)).abs() < 1e-6, "seed + own: {ev}");
    assert_eq!(ev["seed_s"].as_f64(), Some(s1), "{ev}");
    // The energy mean of both plays, weighted by their audible seconds.
    let (e1, e2) = (10f64.powf(-2.0), 10f64.powf(-2.3));
    let want = 10.0 * ((e1 * s1 + e2 * own) / (s1 + own)).log10();
    let lufs = ev["lufs"].as_f64().unwrap();
    assert!((lufs - want).abs() < 0.3, "{lufs} vs both plays {want:.2}");
    assert!(lufs > -22.9 && lufs < -20.1, "neither play alone: {lufs}");
    assert_eq!(ev["complete"], json!(true));
    c.ok("destroy", json!({"id": b}));
}

/// A reopen right after a stop can seed with the previous report: the backend reads a
/// new source's `loudness_seed` from its index, which may not hold the retired source's
/// end-of-play report yet (stored off its event thread). The player continues ITS OWN
/// measurement of that path whenever it holds more than the seed: a stop → reopen seeded with
/// the play's window report (the race) continues the end of that play; seeded with the
/// up-to-date state it's the same — never counted twice; and a second source of a playing scene
/// (a transition A → A') continues the first one's live measurement, which stops measuring.
/// Failure it catches: the reopen continuing the window report (the stretch after it lost).
#[test]
fn scene_reopen_continues_the_end_of_play_measurement() {
    let Some(srv) = loudness_serve("2") else {
        return;
    };
    let mut c = srv.client();
    let name = "api-loud-reopen";
    let tone = tone_scene(1000.0);
    let secs = |v: &Value, k: &str| v[k].as_f64().unwrap_or(-1.0);
    // Play 1: its window's report, ≥ 1 s more, then the end's report.
    let a = create_scene(&mut c, name, &tone, json!({}));
    show_all(&mut c, &a);
    let first = wait_for(Duration::from_secs(15), "play 1's window report", || {
        loudness_events(&mut c, Some(&a)).into_iter().next()
    });
    let s_first = secs(&first, "seconds");
    wait_for(Duration::from_secs(10), "1 s more", || {
        (audible_s(&mut c, &a) >= s_first + 1.0).then_some(())
    });
    c.ok("destroy", json!({"id": a}));
    let end = wait_for(Duration::from_secs(3), "the end's report", || {
        let e = loudness_events(&mut c, Some(&a));
        (e.len() == 2).then(|| e[1].clone())
    });
    let s_end = secs(&end, "seconds");
    println!("play 1: window {s_first} s, end {s_end} s");
    assert!(s_end >= s_first + 1.0, "{end}");
    // The race: the backend read its index before it stored `end`.
    let b = create_scene(&mut c, name, &tone, json!({"loudness_seed": first["state"].clone()}));
    let p = loudness_progress(&mut c, &b);
    assert!(
        (secs(&p, "seconds") - s_end).abs() < 1e-6 && (secs(&p, "seed_s") - s_end).abs() < 1e-6,
        "continues the end of play 1 ({s_end} s), not its window report ({s_first} s): {p}"
    );
    c.ok("destroy", json!({"id": b}));
    // Up to date: the same measurement, never twice.
    let b2 = create_scene(&mut c, name, &tone, json!({"loudness_seed": end["state"].clone()}));
    let p = loudness_progress(&mut c, &b2);
    assert!((secs(&p, "seconds") - s_end).abs() < 1e-6, "never counted twice: {p}");
    // A transition to the same scene: B2 plays, C opens beside it and continues B2's live
    // measurement (more than any seed the backend has); B2 stops measuring.
    show_all(&mut c, &b2);
    wait_for(Duration::from_secs(10), "B2 measures 1 s", || {
        (audible_s(&mut c, &b2) >= s_end + 1.0).then_some(())
    });
    let cc = create_scene(&mut c, name, &tone, json!({"loudness_seed": end["state"].clone()}));
    // C isn't shown (no worker, no sound): it is pending, B2 measures on.
    let p_c = loudness_progress(&mut c, &cc);
    assert_eq!(p_c["measuring"], json!(false), "pending until it sounds: {p_c}");
    assert_eq!(loudness_progress(&mut c, &b2)["measuring"], json!(true));
    show_all(&mut c, &cc);
    let p_c = wait_for(Duration::from_secs(10), "C's first sound", || {
        let p = loudness_progress(&mut c, &cc);
        (p["measuring"] == json!(true)).then_some(p)
    });
    let p_b2 = loudness_progress(&mut c, &b2);
    println!("C at its first sound: {p_c}\nB2 then: {p_b2}");
    let s_join = secs(&p_c, "seed_s");
    assert!(s_join >= s_end + 1.0, "C continues B2's live measurement: {p_c}");
    assert_eq!(p_b2["measuring"], json!(false), "{p_b2}");
    let ev = wait_for(Duration::from_secs(15), "C's report", || {
        loudness_events(&mut c, Some(&cc)).into_iter().next()
    });
    println!("C: {ev}");
    assert!((secs(&ev, "seed_s") - s_join).abs() < 1e-6, "{ev}");
    assert!(
        (secs(&ev, "seconds") - secs(&ev, "seed_s") - secs(&ev, "session_s")).abs() < 1e-6,
        "{ev}"
    );
    // Only C's own play counted (B2's sound, still playing, is not added to it).
    assert!(secs(&ev, "session_s") <= secs(&ev, "played_s") + 1e-6, "{ev}");
    let n_b2 = loudness_events(&mut c, Some(&b2)).len();
    c.ok("destroy", json!({"id": b2}));
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(
        loudness_events(&mut c, Some(&b2)).len(),
        n_b2,
        "B2 handed its measurement over: nothing at its end"
    );
    c.ok("destroy", json!({"id": cc}));
}

/// A second source of a playing scene that makes no sound yet (paused here; also: loading its
/// worker, restored broken, past its restart budget) never silences the playing one: the
/// first measures on until the second's first segment, then the second takes over (its
/// session starting at everything measured so far). Failure it catches: the second measuring
/// from its open while the first's sound — the only one playing — goes unmeasured.
#[test]
fn scene_silent_second_source_leaves_the_playing_one_measuring() {
    let Some(srv) = loudness_serve("2") else {
        return;
    };
    let mut c = srv.client();
    let name = "api-loud-pending";
    let tone = tone_scene(1000.0);
    let secs = |v: &Value, k: &str| v[k].as_f64().unwrap_or(-1.0);
    let a = create_scene(&mut c, name, &tone, json!({}));
    show_all(&mut c, &a);
    wait_for(Duration::from_secs(10), "a measures 1 s", || {
        (audible_s(&mut c, &a) >= 1.0).then_some(())
    });
    let a2 = create_scene(&mut c, name, &tone, json!({"paused": true}));
    c.ok("set", json!({"path": "lay:VIRTUAL-2:main.content", "value": a2}));
    wait_for(Duration::from_secs(10), "a2 ready (paused)", || {
        (worker_of(&mut c, &a2)["ready"] == json!(true)).then_some(())
    });
    let p2 = loudness_progress(&mut c, &a2);
    assert_eq!(p2["measuring"], json!(false), "a2 is pending: {p2}");
    assert_eq!(loudness_progress(&mut c, &a)["measuring"], json!(true));
    let s1 = audible_s(&mut c, &a);
    wait_for(Duration::from_secs(10), "a measures on while a2 is silent", || {
        (audible_s(&mut c, &a) >= s1 + 1.0).then_some(())
    });
    assert_eq!(loudness_progress(&mut c, &a2)["received"], json!(0), "a2 paused: no sound");
    assert_eq!(loudness_progress(&mut c, &a)["measuring"], json!(true));
    // a2 plays: it takes over at its first segment, continuing everything a measured.
    let s2 = audible_s(&mut c, &a);
    c.ok("set", json!({"path": format!("{a2}.paused"), "value": false}));
    let p2 = wait_for(Duration::from_secs(10), "a2's first sound", || {
        let p = loudness_progress(&mut c, &a2);
        (p["measuring"] == json!(true)).then_some(p)
    });
    println!("a2 at its first sound: {p2}");
    assert!(secs(&p2, "seed_s") >= s2 - 1e-6, "{p2}");
    assert_eq!(loudness_progress(&mut c, &a)["measuring"], json!(false));
    // a2 goes: a (still playing) measures on.
    c.ok("destroy", json!({"id": a2}));
    wait_for(Duration::from_secs(3), "a measures again", || {
        (loudness_progress(&mut c, &a)["measuring"] == json!(true)).then_some(())
    });
    c.ok("destroy", json!({"id": a}));
}

/// A live `loudness_seed` on one of two sources of a path follows the join's rule — adopted
/// only when it covers more — and never moves the measurement to that source. Failure it
/// catches: the path's measurement dropping back to the (older, shorter) seed and the reseeded
/// source measuring.
#[test]
fn scene_live_seed_on_a_two_source_path_never_shrinks_it() {
    let Some(srv) = loudness_serve("2") else {
        return;
    };
    let mut c = srv.client();
    let name = "api-loud-reseed";
    let tone = tone_scene(1000.0);
    let a = create_scene(&mut c, name, &tone, json!({}));
    show_all(&mut c, &a);
    let first = wait_for(Duration::from_secs(15), "a's window report", || {
        loudness_events(&mut c, Some(&a)).into_iter().next()
    });
    let s_first = first["seconds"].as_f64().unwrap();
    wait_for(Duration::from_secs(10), "1 s more", || {
        (audible_s(&mut c, &a) >= s_first + 1.0).then_some(())
    });
    let a2 = create_scene(&mut c, name, &tone, json!({}));
    let before = audible_s(&mut c, &a);
    c.ok("set", json!({"path": format!("{a2}.loudness_seed"), "value": first["state"].clone()}));
    let p2 = loudness_progress(&mut c, &a2);
    println!("after the reseed: {p2}");
    assert!(p2["seconds"].as_f64().unwrap() >= before - 1e-6, "never shrunk to {s_first}: {p2}");
    assert_eq!(p2["measuring"], json!(false), "{p2}");
    assert_eq!(loudness_progress(&mut c, &a)["measuring"], json!(true));
    c.ok("destroy", json!({"id": a2}));
    c.ok("destroy", json!({"id": a}));
}

/// `path` changes onto and away from a measured path, and the book's keys: a source moved onto
/// a playing scene's folder joins its measurement (pending until it sounds), moving away hands
/// it back to the one still playing; a source moved (with no seed) onto a folder no source plays
/// starts that folder afresh (deleted and re-added, updated — its idle entry dropped); another
/// spelling of a folder (a symlink, a trailing slash) is the same measurement. Failures it
/// catches: the moved source measuring at once, the idle folder continuing, the symlink reading 0 s.
#[test]
fn scene_path_changes_and_folder_spellings_share_one_measurement() {
    let Some(srv) = loudness_serve("2") else {
        return;
    };
    let mut c = srv.client();
    let tone = tone_scene(1000.0);
    let x = common::synthetic_scene("api-loud-px", &tone);
    let y = common::synthetic_scene("api-loud-py", &tone);
    let a = create_scene(&mut c, "api-loud-px", &tone, json!({}));
    let b = create_scene(&mut c, "api-loud-py", &tone, json!({}));
    c.ok("set", json!({"path": "lay:VIRTUAL-1:main.content", "value": a}));
    c.ok("set", json!({"path": "lay:VIRTUAL-2:main.content", "value": b}));
    wait_for(Duration::from_secs(10), "both measure 1.5 s", || {
        (audible_s(&mut c, &a) >= 1.5 && audible_s(&mut c, &b) >= 1.5).then_some(())
    });
    // Another spelling of X: a symlink to it, with a trailing slash.
    let link = std::env::temp_dir().join(format!("liascape-loud-link-{}", std::process::id()));
    let _ = std::fs::remove_file(&link);
    std::os::unix::fs::symlink(&x, &link).unwrap();
    let sa = audible_s(&mut c, &a);
    let l = create_src(&mut c, json!({"kind": "scene", "path": format!("{}/", s(&link))}));
    let pl = loudness_progress(&mut c, &l);
    assert!(pl["seconds"].as_f64().unwrap() >= sa - 1e-6, "the symlink is X's measurement: {pl}");
    assert_eq!(pl["measuring"], json!(false), "{pl}");
    c.ok("destroy", json!({"id": l}));
    // b onto X: pending, then measuring X from its first sound.
    c.ok("set", json!({"path": format!("{b}.path"), "value": s(&x)}));
    let pb = loudness_progress(&mut c, &b);
    assert_eq!(pb["measuring"], json!(false), "pending on X: {pb}");
    assert!(pb["seconds"].as_f64().unwrap() >= sa - 1e-6, "X's measurement: {pb}");
    wait_for(Duration::from_secs(10), "b sounds on X", || {
        (loudness_progress(&mut c, &b)["measuring"] == json!(true)).then_some(())
    });
    assert_eq!(loudness_progress(&mut c, &a)["measuring"], json!(false));
    // … and back onto Y: X goes back to a; Y (no live source, no seed) starts afresh.
    c.ok("set", json!({"path": format!("{b}.path"), "value": s(&y)}));
    assert_eq!(loudness_progress(&mut c, &a)["measuring"], json!(true), "X back to a");
    let pb = loudness_progress(&mut c, &b);
    assert!(pb["seconds"].as_f64().unwrap() < 1.0, "Y afresh, not its 1.5 s before: {pb}");
    c.ok("destroy", json!({"id": b}));
    c.ok("destroy", json!({"id": a}));
    let _ = std::fs::remove_file(&link);
}

/// A live `loudness_key` change (the backend re-planned the scene's sound for new `scene_props`
/// — see docs/player/modules/scene-loudness.md): the source
/// leaves the old configuration's measurement (its rest reported with the OLD key), joins the
/// new one's and drops the segments of the next 0.5 s (the stream still carries the old mix) —
/// two configurations never share a histogram; toggled back, the old key continues its own
/// measurement; every report carries its key. Failure it catches: one measurement per path
/// (the new key continuing the old one's seconds, no `key` in the report, nothing dropped).
#[test]
fn scene_loudness_key_change_never_shares_a_histogram() {
    let Some(srv) = loudness_serve("2") else {
        return;
    };
    let mut c = srv.client();
    // The backend sends the prop only to a player that says it has it.
    let caps = c.ok("hello", json!({}))["capabilities"].clone();
    assert!(caps.as_array().unwrap().contains(&json!("scene_loudness_key")), "{caps}");
    let tone = tone_scene(1000.0);
    let secs = |v: &Value, k: &str| v[k].as_f64().unwrap_or(-1.0);
    let a = create_scene(&mut c, "api-loud-key", &tone, json!({"loudness_key": "k1"}));
    show_all(&mut c, &a);
    let p = loudness_progress(&mut c, &a);
    assert_eq!(p["key"], json!("k1"), "{p}");
    let w1 = wait_for(Duration::from_secs(15), "k1's window report", || {
        loudness_events(&mut c, Some(&a)).into_iter().next()
    });
    assert_eq!(w1["key"], json!("k1"), "{w1}");
    wait_for(Duration::from_secs(10), "k1: 1 s more", || {
        (audible_s(&mut c, &a) >= secs(&w1, "seconds") + 1.0).then_some(())
    });
    let n_before = loudness_events(&mut c, Some(&a)).len();
    // k1 → k2: k1's rest is reported with k1; k2 starts from nothing.
    let t_change = Instant::now();
    c.ok("set", json!({"path": format!("{a}.loudness_key"), "value": "k2"}));
    let ev = loudness_events(&mut c, Some(&a));
    assert_eq!(ev.len(), n_before + 1, "the old key's end report: {ev:?}");
    let k1_end = ev.last().unwrap().clone();
    assert_eq!(k1_end["key"], json!("k1"), "{k1_end}");
    let s_k1 = secs(&k1_end, "seconds");
    assert!(s_k1 >= secs(&w1, "seconds") + 1.0, "{k1_end}");
    let p = loudness_progress(&mut c, &a);
    println!("right after k1 → k2: {p}");
    assert_eq!(p["key"], json!("k2"), "{p}");
    assert!(secs(&p, "seconds") < 1e-6, "k2 shares nothing with k1: {p}");
    assert_eq!(p["measuring"], json!(true), "{p}");
    // The first 0.5 s after the change: segments arrive and are dropped, nothing measured.
    std::thread::sleep(Duration::from_millis(350));
    let p = loudness_progress(&mut c, &a);
    let dropped = p["dropped"].as_u64().unwrap_or(0);
    println!("350 ms after the change: {p}");
    assert!(dropped >= 1, "segments dropped while settling: {p}");
    assert!(secs(&p, "seconds") < 1e-6, "nothing measured while settling: {p}");
    // Then k2 measures — never more than the play since the change minus the 0.5 s.
    let w2 = wait_for(Duration::from_secs(15), "k2's window report", || {
        loudness_events(&mut c, Some(&a))
            .into_iter()
            .find(|e| e["key"] == json!("k2"))
    });
    let since = t_change.elapsed().as_secs_f64();
    println!("k2's window report {:.1} s after the change: {w2}", since);
    assert!(
        secs(&w2, "seconds") <= since - 0.4 && secs(&w2, "seed_s") < 1e-6,
        "k2's own play only, the settle dropped: {w2}"
    );
    let dropped = loudness_progress(&mut c, &a)["dropped"].as_u64().unwrap_or(0);
    assert!(
        (2..=10).contains(&dropped),
        "about 0.5 s of 100 ms segments dropped, then no more: {dropped}"
    );
    // k2 → k1: k1 continues its own measurement (the book kept it), k2's rest goes with k2.
    c.ok("set", json!({"path": format!("{a}.loudness_key"), "value": "k1"}));
    let last = loudness_events(&mut c, Some(&a)).last().cloned().unwrap();
    assert_eq!(last["key"], json!("k2"), "the k2 rest: {last}");
    let p = loudness_progress(&mut c, &a);
    println!("back on k1: {p}");
    assert_eq!(p["key"], json!("k1"), "{p}");
    assert!(
        (secs(&p, "seconds") - s_k1).abs() < 1e-6,
        "k1 continues its own {s_k1} s, nothing of k2: {p}"
    );
    // The same key again changes nothing (no report, no settle).
    let n = loudness_events(&mut c, Some(&a)).len();
    let d = loudness_progress(&mut c, &a)["dropped"].as_u64().unwrap_or(0);
    c.ok("set", json!({"path": format!("{a}.loudness_key"), "value": "k1"}));
    assert_eq!(loudness_events(&mut c, Some(&a)).len(), n);
    std::thread::sleep(Duration::from_millis(1200));
    let p = loudness_progress(&mut c, &a);
    assert!(p["dropped"].as_u64().unwrap_or(0) <= d + 8, "{p}");
    assert!(secs(&p, "seconds") > s_k1, "k1 measures on: {p}");
    c.ok("destroy", json!({"id": a}));
}

/// The cap (so a wallpaper that is never changed doesn't meter forever): once
/// the audible play over every session reaches it (`LIASCAPE_PLAYER_LOUDNESS_CAP_S`, 3 s here), one
/// last report (`capped`) and the worker stops metering — no segment arrives any more, nothing
/// at the end. A source seeded at the cap measures nothing from its start.
#[test]
fn scene_loudness_stops_at_the_cap() {
    let Some(srv) = loudness_serve_capped("1", "3") else {
        return;
    };
    let mut c = srv.client();
    let a = create_scene(&mut c, "api-loud-cap", &tone_scene(1000.0), json!({}));
    show_all(&mut c, &a);
    let capped = wait_for(Duration::from_secs(20), "the capped report", || {
        loudness_events(&mut c, Some(&a))
            .into_iter()
            .find(|e| e["capped"] == json!(true))
    });
    println!("{capped}");
    assert!((capped["seconds"].as_f64().unwrap() - 3.0).abs() < 1e-6, "{capped}");
    let n = loudness_events(&mut c, Some(&a)).len();
    assert_eq!(n, 3, "the window (1 s), 2 s, the cap (3 s)");
    std::thread::sleep(Duration::from_millis(300)); // segments already sent land
    let p0 = loudness_progress(&mut c, &a);
    std::thread::sleep(Duration::from_millis(1500));
    let p1 = loudness_progress(&mut c, &a);
    println!("{p0} → {p1}");
    assert_eq!(p1["capped"], json!(true), "{p1}");
    assert_eq!(p1["seconds"].as_f64(), Some(3.0), "{p1}");
    assert_eq!(p0["received"], p1["received"], "the worker stopped metering");
    c.ok("destroy", json!({"id": a}));
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(loudness_events(&mut c, Some(&a)).len(), n, "nothing at the end");
    // Seeded at the cap: nothing from the start.
    let b = create_scene(
        &mut c,
        "api-loud-cap",
        &tone_scene(1000.0),
        json!({"loudness_seed": capped["state"].clone()}),
    );
    show_all(&mut c, &b);
    wait_for(Duration::from_secs(5), "playing", || {
        (get(&mut c, &format!("{b}.ready"))["result"]["value"] == json!(true)).then_some(())
    });
    std::thread::sleep(Duration::from_millis(1500));
    let p = loudness_progress(&mut c, &b);
    assert_eq!(p["capped"], json!(true), "{p}");
    assert_eq!(p["received"].as_u64(), Some(0), "never metered: {p}");
    c.ok("destroy", json!({"id": b}));
    std::thread::sleep(Duration::from_millis(500));
    assert!(loudness_events(&mut c, Some(&b)).is_empty());
}

/// A scene without sound — no stream at all, or a stream of digital silence — never reports
/// a loudness (nothing to normalize), not at the window, not when it ends.
#[test]
fn silent_scene_learns_no_loudness() {
    let Some(srv) = loudness_serve("1") else {
        return;
    };
    let mut c = srv.client();
    let mut quiet = tone_scene(1000.0);
    quiet.tone_dbfs = -120.0; // the tone's amplitude is exactly 0
    for (name, spec) in [
        ("api-loud-none", synth(Pattern::Solid)),
        ("api-loud-zero", quiet),
    ] {
        let id = create_scene(&mut c, name, &spec, json!({}));
        show_all(&mut c, &id);
        wait_for(Duration::from_secs(5), "ready", || {
            (get(&mut c, &format!("{id}.ready"))["result"]["value"] == json!(true)).then_some(())
        });
        std::thread::sleep(Duration::from_millis(2500));
        let p = loudness_progress(&mut c, &id);
        println!("{name}: {p}");
        assert_eq!(p["seconds"].as_f64(), Some(0.0), "{p}");
        c.ok("destroy", json!({"id": id}));
        std::thread::sleep(Duration::from_millis(300));
        assert!(loudness_events(&mut c, Some(&id)).is_empty(), "{name}: no event");
    }
}

/// Paused and `no_audio` stretches add nothing (the worker pulls no sound then): the audible
/// time stands still through both, and the result is the tone's level.
#[test]
fn paused_and_muted_play_never_counts_toward_loudness() {
    let Some(srv) = loudness_serve("3") else {
        return;
    };
    let mut c = srv.client();
    let id = create_scene(&mut c, "api-loud-pause", &tone_scene(1000.0), json!({}));
    show_all(&mut c, &id);
    wait_for(Duration::from_secs(10), "0.5 s audible", || {
        (audible_s(&mut c, &id) >= 0.5).then_some(())
    });
    for (prop, on, off) in [
        ("player.paused".to_string(), json!(true), json!(false)),
        (format!("{id}.no_audio"), json!(true), json!(false)),
    ] {
        c.ok("set", json!({"path": prop, "value": on}));
        std::thread::sleep(Duration::from_millis(300)); // a segment in flight lands
        let a = audible_s(&mut c, &id);
        std::thread::sleep(Duration::from_millis(1500));
        let b = audible_s(&mut c, &id);
        println!("{prop}: audible {a:.1} → {b:.1} s");
        assert!(b - a < 0.15, "{prop} counted: {a} → {b}");
        c.ok("set", json!({"path": prop, "value": off}));
        assert!(loudness_events(&mut c, Some(&id)).is_empty());
    }
    let ev = wait_for(Duration::from_secs(15), "scene.loudness", || {
        loudness_events(&mut c, Some(&id)).into_iter().next()
    });
    println!("{ev}");
    assert!((ev["lufs"].as_f64().unwrap() + 20.0).abs() < 1.0, "{ev}");
    // Everything played was audible: played ≈ audible + the first block's 3 segments.
    let played = ev["played_s"].as_f64().unwrap();
    let secs = ev["seconds"].as_f64().unwrap();
    assert!(played - secs < 0.5, "paused/muted time counted as played: {ev}");
}

/// A scene that ends early (switched away, destroyed) reports what it measured once it had a
/// third of the window (`complete: false`); below that, nothing.
#[test]
fn scene_ended_early_reports_a_partial_loudness() {
    let Some(srv) = loudness_serve("6") else {
        return;
    };
    let mut c = srv.client();
    let mut quieter = tone_scene(1000.0);
    quieter.tone_dbfs = -26.0;
    let a = create_scene(&mut c, "api-loud-short", &tone_scene(1000.0), json!({}));
    show_all(&mut c, &a);
    wait_for(Duration::from_secs(10), "0.5 s audible", || {
        (audible_s(&mut c, &a) >= 0.5).then_some(())
    });
    c.ok("destroy", json!({"id": a}));
    let b = create_scene(&mut c, "api-loud-partial", &quieter, json!({}));
    show_all(&mut c, &b);
    wait_for(Duration::from_secs(15), "2.5 s audible", || {
        (audible_s(&mut c, &b) >= 2.5).then_some(())
    });
    c.ok("destroy", json!({"id": b}));
    let ev = wait_for(Duration::from_secs(3), "a partial", || {
        loudness_events(&mut c, Some(&b)).into_iter().next()
    });
    println!("{ev}");
    assert_eq!(ev["complete"], json!(false), "{ev}");
    assert!((ev["lufs"].as_f64().unwrap() + 26.0).abs() < 1.0, "{ev}");
    let secs = ev["seconds"].as_f64().unwrap();
    assert!((2.5..6.0).contains(&secs), "{ev}");
    assert!(
        loudness_events(&mut c, Some(&a)).is_empty(),
        "< a third of the window: nothing"
    );
}

/// A worker crash mid-measurement loses at most the segment in flight: the source keeps what
/// it measured and the restarted worker's sound completes the window.
#[test]
fn scene_loudness_survives_a_worker_restart() {
    let Some(srv) = loudness_serve("3") else {
        return;
    };
    let mut c = srv.client();
    let id = create_scene(&mut c, "api-loud-crash", &tone_scene(1000.0), json!({}));
    show_all(&mut c, &id);
    wait_for(Duration::from_secs(10), "1.5 s audible", || {
        (audible_s(&mut c, &id) >= 1.5).then_some(())
    });
    let pid = worker_of(&mut c, &id)["pid"].as_u64().unwrap();
    let before = audible_s(&mut c, &id);
    let t_kill = now_ms(&mut c);
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
    let ev = wait_for(Duration::from_secs(15), "scene.loudness", || {
        loudness_events(&mut c, Some(&id)).into_iter().next()
    });
    println!("audible {before:.1} s at the kill; {ev}");
    let now_pid = worker_of(&mut c, &id)["pid"].as_u64().unwrap();
    assert_ne!(now_pid, pid, "a restarted worker");
    assert!((ev["lufs"].as_f64().unwrap() + 20.0).abs() < 1.0, "{ev}");
    assert_eq!(ev["complete"], json!(true));
    // What was measured before the kill counts: the rest of the window (+ the restart) is
    // less than a whole new window (3 s) would take.
    let after_kill = ev["t_mono_ms"].as_f64().unwrap() - t_kill;
    assert!(after_kill < 2800.0, "learned {after_kill:.0} ms after the kill: {ev}");
}

// ---------------------------------------------------------------- the fps cap on stills

/// An fps cap (`fps_cap`, the backend's `VideoFpsCap`, sent to `srcs:*` and in every create) never
/// stalls a still: a transition to an image B with the cap on readies and hands off, the image
/// is on screen; a colour and a scene B with the cap behave as without it; a capped video still
/// plays. Both clocks. Failure it catches: the image B staying `ready: false` and the switch
/// sitting in `waiting_ready`.
#[test]
fn fps_cap_never_stalls_a_still_any_kind() {
    let Some(mut srv) = scene_serve(&[]) else {
        return;
    };
    let mut serial = srv._serial.take();
    drop(srv);
    let img = ensure_clip("fpscap_image", ClipSpec::Image { rgb: [0, 255, 0] });
    let clip = ensure_clip("tr_red_3s", RED_3S);
    let scene_dir = common::synthetic_scene(
        "api-fpscap",
        &SyntheticSpec {
            pattern: Pattern::Solid,
            rgb: [255, 0, 255],
            ..SyntheticSpec::default()
        },
    );
    for clock in ["stepped", "real"] {
        let mut srv = scene_serve_in(&["--clock", clock], serial.take());
        let mut c = srv.client();
        let stepped = clock == "stepped";
        let a = color(&mut c, [0, 0, 255]);
        show_all(&mut c, &a);
        // The global setting as the backend sends it (reaches what's shown).
        c.ok("set", json!({"path": "srcs:*.fps_cap", "value": 30.0}));
        let cases: [(&str, Value, [u8; 3]); 4] = [
            (
                "image",
                json!({"path": s(&img), "fps_cap": 30.0}),
                [0, 255, 0],
            ),
            (
                "colour",
                json!({"kind": "color", "color": [255, 255, 0], "fps_cap": 30.0}),
                [255, 255, 0],
            ),
            (
                "scene",
                json!({"kind": "scene", "path": s(&scene_dir), "fps_cap": 30.0}),
                [255, 0, 255],
            ),
            (
                "video",
                json!({"path": s(&clip), "loop": true, "fps_cap": 30.0}),
                [255, 0, 0],
            ),
        ];
        for (what, to, rgb) in cases {
            let r = c.ok(
                "transition",
                json!({"outputs": "out:*", "to": to, "effect_id": "fade", "duration_ms": 100}),
            );
            let corr = r["corr"].as_str().unwrap().to_string();
            let b = r["to"].as_str().unwrap().to_string();
            let t = Instant::now();
            let mut steps = 0;
            loop {
                let done = c.ok(
                    "logs",
                    json!({"corr": corr, "kind_prefix": "transition.done"}),
                )["events"]
                    .as_array()
                    .is_some_and(|e| !e.is_empty());
                if done {
                    break;
                }
                assert!(
                    steps < 150 && t.elapsed() < Duration::from_secs(10),
                    "{clock} {what}: no transition.done; {}",
                    c.ok("state", json!({}))
                );
                if stepped {
                    c.step(16);
                } else {
                    std::thread::sleep(Duration::from_millis(20));
                }
                steps += 1;
            }
            assert_eq!(
                get(&mut c, &format!("{b}.ready"))["result"]["value"],
                json!(true),
                "{clock} {what}"
            );
            assert_eq!(
                get(&mut c, &format!("{b}.fps_cap"))["result"]["value"],
                json!(30.0),
                "{clock} {what}: the node keeps the cap"
            );
            if stepped {
                c.step(16);
            } else {
                std::thread::sleep(Duration::from_millis(100));
            }
            let p = srv.path(&format!("fpscap-{clock}-{what}.png"));
            c.ok("capture", json!({"target": "out:VIRTUAL-1", "path": s(&p)}));
            near(png_pixel(&p, 320, 180), rgb, 4, &format!("{clock} {what}"));
        }
        // The capped video plays (real clock: its time moves).
        if !stepped {
            let v = content(&mut c, "VIRTUAL-1");
            wait_playing(&mut c, &v, 0.5);
        }
        serial = srv._serial.take();
    }
}

// ---------------------------------------------------------------- the covered Signal

/// Cover outputs through the headless fake source (`headless.cover`): `"*"` = every output.
fn cover(c: &mut Client, output: &str, state: &str) {
    c.ok("headless.cover", json!({"output": output, "state": state}));
}

fn time_pos(c: &mut Client, id: &str) -> f64 {
    get(c, &format!("{id}.time_pos"))["result"]["value"]
        .as_f64()
        .unwrap_or(0.0)
}

fn bool_of(c: &mut Client, path: &str) -> bool {
    get(c, path)["result"]["value"] == json!(true)
}

/// A looping red clip on every output, playing, `cover.` events subscribed; `mode` set.
fn cover_setup(c: &mut Client, mode: &str) -> String {
    c.ok("subscribe", json!({"topics": ["cover."]}));
    c.ok("set", json!({"path": "player.pause_when_covered", "value": mode}));
    let id = create_src(
        c,
        json!({"path": s(&ensure_clip("tr_red_10s", RED_10S)), "loop": true}),
    );
    show_all(c, &id);
    for _ in 0..10 {
        c.step(20);
    }
    id
}

/// Step 20 ms at a time (≤ `max_ms`) until `name` arrives; → the stepped ms it took.
fn step_to_event(c: &mut Client, name: &str, max_ms: u64) -> Option<u64> {
    let mut t = 0;
    while t < max_ms {
        c.step(20);
        t += 20;
        if c.drain_events().iter().any(|e| e["event"] == name) {
            return Some(t);
        }
    }
    None
}

/// The plan's first cover test: both outputs fullscreen-covered → the hold engages ≥ 300 ms
/// later (`COVER_ENGAGE_MS`, base clock), every source is held paused (picture frozen), the
/// user's `player.paused` untouched; uncovering releases it at the next step.
#[test]
fn cover_hold_pauses_when_every_output_is_covered() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let id = cover_setup(&mut c, "fullscreen");
    assert!(time_pos(&mut c, &id) > 0.0, "playing before the cover");
    cover(&mut c, "*", "fullscreen");
    let t = step_to_event(&mut c, "cover.engaged", 1000).expect("cover.engaged");
    assert!((300..=340).contains(&t), "engaged {t} ms after the cover");
    assert!(bool_of(&mut c, "player.cover_hold_active"));
    assert!(!bool_of(&mut c, "player.paused"), "the user's pause is never written");
    let probe = c.ok("probe", json!({"name": "sources"}));
    assert_eq!(probe_source(&probe, &id)["effective_paused"], json!(true), "{probe}");
    c.step(20);
    let held = time_pos(&mut c, &id);
    for _ in 0..25 {
        c.step(20);
    }
    assert_eq!(time_pos(&mut c, &id), held, "the picture moved while covered");
    cover(&mut c, "*", "none");
    let t = step_to_event(&mut c, "cover.released", 200).expect("cover.released");
    assert_eq!(t, 20, "released at the next step");
    assert!(!bool_of(&mut c, "player.cover_hold_active"));
    let probe = c.ok("probe", json!({"name": "sources"}));
    assert_eq!(probe_source(&probe, &id)["effective_paused"], json!(false));
    for _ in 0..10 {
        c.step(20);
    }
    assert!(time_pos(&mut c, &id) > held, "plays again after the release");
}

/// `player.user_paused` is the user's pause alone: a set / resume of `player.paused` sends it (also while a hold
/// keeps the player paused, where the effective `player.paused` event never moves), a cover hold sends none. The
/// tray's menu follows it with the app closed.
#[test]
fn user_paused_event_follows_the_user_never_a_cover_hold() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    cover_setup(&mut c, "fullscreen");
    c.ok("subscribe", json!({"topics": ["player.user_paused", "player.paused", "cover."]}));
    let user = |evs: &[Value]| -> Vec<bool> {
        evs.iter()
            .filter(|e| e["event"] == "player.user_paused")
            .map(|e| e["paused"].as_bool().unwrap())
            .collect()
    };
    cover(&mut c, "*", "fullscreen");
    let mut evs = Vec::new();
    for _ in 0..30 {
        c.step(20);
        evs.extend(c.drain_events());
    }
    assert!(evs.iter().any(|e| e["event"] == "player.paused" && e["cover_hold"] == json!(true)), "{evs:?}");
    cover(&mut c, "*", "none");
    c.step(20);
    evs.extend(c.drain_events());
    assert!(user(&evs).is_empty(), "a cover hold sent player.user_paused: {evs:?}");
    c.ok("set", json!({"path": "player.paused", "value": true}));
    c.step(20);
    let evs = c.drain_events();
    assert_eq!(user(&evs), [true], "{evs:?}");
    c.ok("set", json!({"path": "player.paused", "value": false}));
    c.step(20);
    let evs = c.drain_events();
    assert_eq!(user(&evs), [false], "{evs:?}");
    // a user pause made under a cover hold: the effective pause doesn't move, the user's does
    cover(&mut c, "*", "fullscreen");
    for _ in 0..30 {
        c.step(20);
    }
    c.drain_events();
    c.ok("set", json!({"path": "player.paused", "value": true}));
    c.step(20);
    let evs = c.drain_events();
    assert_eq!(user(&evs), [true], "{evs:?}");
    assert!(!evs.iter().any(|e| e["event"] == "player.paused"), "the effective pause moved: {evs:?}");
}

/// The hold is a pause like the user's (pause gates): `gain.pause` ramps out before mpv pauses
/// and back in after the release. Real clock (the gates are wall-clock, as in
/// `player_pause_ramps_a_plain_source`).
#[test]
fn cover_hold_ramps_like_a_pause() {
    let Some(mut srv) = Serve::start() else {
        return;
    };
    let serial = srv._serial.take();
    drop(srv);
    let srv = Serve::spawn_in(new_root(), &["--clock", "real"], serial);
    let mut c = srv.client();
    c.ok("set", json!({"path": "player.pause_when_covered", "value": "maximized"}));
    let id = create_src(
        &mut c,
        json!({"path": s(&ensure_clip("tr_red_10s", RED_10S)), "loop": true}),
    );
    show_all(&mut c, &id);
    let t = Instant::now();
    while time_pos(&mut c, &id) < 0.3 {
        assert!(t.elapsed() < Duration::from_secs(5), "never started playing");
        std::thread::sleep(Duration::from_millis(10));
    }
    let mpv_paused = |c: &mut Client| {
        let p = c.ok("probe", json!({"name": "sources"}));
        probe_source(&p, &id)["mpv_pause"].as_str() == Some("yes")
    };
    cover(&mut c, "*", "maximized");
    let t = Instant::now();
    while !mpv_paused(&mut c) {
        assert!(t.elapsed() < Duration::from_secs(2), "never paused");
        std::thread::sleep(Duration::from_millis(5));
    }
    let engaged_after = t.elapsed();
    assert!(
        engaged_after >= Duration::from_millis(300),
        "paused {engaged_after:?} after the cover (< COVER_ENGAGE_MS)"
    );
    let g = get(&mut c, &format!("{id}.gain.pause"))["result"]["value"]
        .as_f64()
        .unwrap();
    assert!(g <= -95.9, "paused before the ramp reached silence: {g} dB");
    cover(&mut c, "*", "none");
    let t = Instant::now();
    while mpv_paused(&mut c) {
        assert!(t.elapsed() < Duration::from_millis(500), "never un-paused");
        std::thread::sleep(Duration::from_millis(5));
    }
    let t = Instant::now();
    loop {
        let g = get(&mut c, &format!("{id}.gain.pause"))["result"]["value"]
            .as_f64()
            .unwrap_or(0.0);
        if g >= -0.01 {
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(3), "never ramped back in: {g} dB");
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// One of two outputs covered: the wallpaper is still seen on the other — it keeps playing.
/// An output showing nothing doesn't count: with VIRTUAL-2 empty, VIRTUAL-1's cover alone
/// engages.
#[test]
fn cover_on_one_output_of_two_keeps_playing() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let id = cover_setup(&mut c, "maximized");
    cover(&mut c, "VIRTUAL-1", "fullscreen");
    let before = time_pos(&mut c, &id);
    assert_eq!(step_to_event(&mut c, "cover.engaged", 1000), None);
    assert!(!bool_of(&mut c, "player.cover_hold_active"));
    assert!(time_pos(&mut c, &id) > before + 0.5, "kept playing");
    c.ok("set", json!({"path": "lay:VIRTUAL-2:main.content", "value": ""}));
    assert!(step_to_event(&mut c, "cover.engaged", 1000).is_some());
    let probe = c.ok("probe", json!({"name": "cover"}));
    let outs = probe["outputs"].as_array().unwrap();
    let v2 = outs.iter().find(|o| o["name"] == "VIRTUAL-2").unwrap();
    assert_eq!(v2["showing"], json!(false), "{probe}");
    // Something shown there again → uncovered output → released.
    show_all(&mut c, &id);
    assert!(step_to_event(&mut c, "cover.released", 200).is_some());
}

/// `fullscreen` mode ignores a maximized window; `maximized` (the backend's default) counts
/// both. A live mode change applies at the next step.
#[test]
fn cover_maximized_mode_counts_maximized() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    cover_setup(&mut c, "fullscreen");
    cover(&mut c, "VIRTUAL-1", "maximized");
    cover(&mut c, "VIRTUAL-2", "fullscreen");
    assert_eq!(step_to_event(&mut c, "cover.engaged", 800), None);
    c.ok("set", json!({"path": "player.pause_when_covered", "value": "maximized"}));
    let t = step_to_event(&mut c, "cover.engaged", 1000).expect("engaged in maximized mode");
    assert!(t >= 300, "{t}");
    c.ok("set", json!({"path": "player.pause_when_covered", "value": "off"}));
    let evs = {
        c.step(20);
        c.drain_events()
    };
    let rel = events_named(&evs, "cover.released");
    assert_eq!(rel.len(), 1, "{evs:?}");
    assert_eq!(rel[0]["reason"], json!("mode_off"));
}

/// A transition caught by the hold freezes exactly and resumes where it stopped (the
/// player clock is pause-excised: the hold is a pause).
#[test]
fn cover_hold_mid_transition_freezes_and_resumes_exactly() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["transition.", "cover."]}));
    c.ok("set", json!({"path": "player.pause_when_covered", "value": "fullscreen"}));
    let a = color(&mut c, [255, 0, 0]);
    show_all(&mut c, &a);
    c.step(16);
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"kind": "color", "color": [0, 0, 255]},
               "effect_id": "fade", "duration_ms": 3000}),
    );
    let corr = r["corr"].as_str().unwrap().to_string();
    c.step_until_event(16, 60, "transition.started", &corr);
    let fx = content(&mut c, "VIRTUAL-1");
    let progress = |c: &mut Client| {
        get(c, &format!("{fx}.progress"))["result"]["value"]
            .as_f64()
            .unwrap()
    };
    cover(&mut c, "*", "fullscreen");
    assert!(step_to_event(&mut c, "cover.engaged", 1000).is_some());
    let p0 = progress(&mut c);
    assert!(p0 > 0.0 && p0 < 0.5, "{p0}");
    for _ in 0..100 {
        c.step(20);
    }
    assert_eq!(progress(&mut c), p0, "the effect moved during a 2 s hold");
    cover(&mut c, "*", "none");
    // The release lands at the end of the next step (that step is still held), then the
    // effect runs on from exactly where it stopped.
    c.step(20);
    assert_eq!(progress(&mut c), p0);
    c.step(20);
    let p1 = progress(&mut c);
    assert!(p1 > p0 && p1 - p0 < 0.01, "resumed from {p0}: {p1}");
    let evs = c.step_until_event(20, 200, "transition.done", &corr);
    assert!(names(&evs, &corr).contains(&"transition.done".to_string()));
}

/// A user pause during the hold survives the release; the user's resume plays.
#[test]
fn cover_hold_composes_with_user_pause() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let id = cover_setup(&mut c, "maximized");
    cover(&mut c, "*", "maximized");
    assert!(step_to_event(&mut c, "cover.engaged", 1000).is_some());
    c.ok("set", json!({"path": "player.paused", "value": true}));
    c.step(20);
    cover(&mut c, "*", "none");
    assert!(step_to_event(&mut c, "cover.released", 200).is_some());
    let held = time_pos(&mut c, &id);
    for _ in 0..20 {
        c.step(20);
    }
    let probe = c.ok("probe", json!({"name": "sources"}));
    assert_eq!(probe_source(&probe, &id)["effective_paused"], json!(true));
    assert_eq!(time_pos(&mut c, &id), held, "the user's pause outlived the hold");
    c.ok("set", json!({"path": "player.paused", "value": false}));
    for _ in 0..20 {
        c.step(20);
    }
    assert!(time_pos(&mut c, &id) > held, "plays after the user's resume");
}

/// `off` (the prop's default: a raw player never pauses by itself) ignores the Signal — which
/// is still observed.
#[test]
fn cover_off_mode_ignores_signal() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    assert_eq!(
        get(&mut c, "player.pause_when_covered")["result"]["value"],
        json!("off")
    );
    c.ok("subscribe", json!({"topics": ["cover."]}));
    let a = color(&mut c, [255, 0, 0]);
    show_all(&mut c, &a);
    cover(&mut c, "*", "fullscreen");
    assert_eq!(step_to_event(&mut c, "cover.engaged", 1000), None);
    assert_eq!(
        get(&mut c, "out:VIRTUAL-1.covered")["result"]["value"],
        json!("fullscreen")
    );
    assert!(!bool_of(&mut c, "player.cover_hold_active"));
}

/// A cover flapping faster than `COVER_ENGAGE_MS` never engages.
#[test]
fn cover_flap_is_debounced() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    cover_setup(&mut c, "fullscreen");
    let mut evs = Vec::new();
    for _ in 0..5 {
        cover(&mut c, "*", "fullscreen");
        for _ in 0..5 {
            c.step(20);
        }
        cover(&mut c, "*", "none");
        for _ in 0..5 {
            c.step(20);
        }
        evs.extend(c.drain_events());
    }
    assert!(events_named(&evs, "cover.engaged").is_empty(), "{evs:?}");
    assert_eq!(events_named(&evs, "cover.changed").len(), 20, "2 outputs × 10 changes");
}

/// The Signal for rules: `out:<c>.covered` / `covered_by`, `cover.changed`, the `cover` probe
/// (source, per output, the decisions with timestamps), `state.cover`, `hello.health.cover`.
#[test]
fn cover_signal_is_observable() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let h = c.ok("hello", json!({}));
    assert!(h["capabilities"].as_array().unwrap().contains(&json!("cover")), "{h}");
    assert_eq!(h["health"]["cover"]["ok"], json!(true), "{h}");
    assert_eq!(h["health"]["cover"]["source"], json!("headless"));
    assert_eq!(get(&mut c, "out:VIRTUAL-1.covered")["result"]["value"], json!("none"));
    c.ok("subscribe", json!({"topics": ["cover."]}));
    c.ok("set", json!({"path": "player.pause_when_covered", "value": "maximized"}));
    let a = color(&mut c, [255, 0, 0]);
    show_all(&mut c, &a);
    c.ok(
        "headless.cover",
        json!({"output": "VIRTUAL-1", "state": "maximized", "app_id": "kitty", "pid": 1234}),
    );
    c.step(20);
    assert_eq!(get(&mut c, "out:VIRTUAL-1.covered")["result"]["value"], json!("maximized"));
    assert_eq!(
        get(&mut c, "out:VIRTUAL-1.covered_by")["result"]["value"],
        json!({"app_id": "kitty", "pid": 1234})
    );
    assert_eq!(get(&mut c, "out:VIRTUAL-2.covered_by")["result"]["value"], json!({}));
    let evs = c.drain_events();
    let ch = events_named(&evs, "cover.changed");
    assert_eq!(ch.len(), 1, "{evs:?}");
    assert_eq!(ch[0]["output"], json!("VIRTUAL-1"));
    assert_eq!(ch[0]["app_id"], json!("kitty"));
    assert_eq!(ch[0]["source"], json!("headless"));
    c.ok(
        "headless.cover",
        json!({"output": "VIRTUAL-2", "state": "fullscreen", "app_id": "mpv"}),
    );
    assert!(step_to_event(&mut c, "cover.engaged", 1000).is_some());
    let p = c.ok("probe", json!({"name": "cover"}));
    assert_eq!(p["source"], json!("headless"), "{p}");
    assert_eq!(p["mode"], json!("maximized"));
    assert_eq!(p["rule"], json!(true));
    assert_eq!(p["hold"]["active"], json!(true));
    let v1 = p["outputs"].as_array().unwrap().iter().find(|o| o["name"] == "VIRTUAL-1").unwrap();
    assert_eq!(v1["covered"], json!("maximized"));
    assert_eq!(v1["pid"], json!(1234));
    assert!(v1["since_ms"].as_f64().is_some());
    let d = &p["decisions"][0];
    assert_eq!(d["decision"], json!("engaged"), "{p}");
    assert!(d["t_ms"].as_f64().is_some() && d["unix_ms"].as_u64().is_some(), "{d}");
    assert_eq!(d["outputs"], json!(["VIRTUAL-1", "VIRTUAL-2"]));
    let st = c.ok("state", json!({}));
    assert_eq!(st["cover"]["source"], json!("headless"), "{st}");
    assert_eq!(st["cover"]["hold_active"], json!(true));
    assert_eq!(st["cover"]["outputs"]["VIRTUAL-2"], json!("fullscreen"));
    // A bad state / unknown output is refused.
    c.err("headless.cover", json!({"output": "VIRTUAL-1", "state": "half"}));
    c.err("headless.cover", json!({"output": "VIRTUAL-9", "state": "none"}));
}

/// How often `pid`'s thread `name` has gone to sleep so far (its voluntary context switches).
fn thread_sleeps(pid: u32, name: &str) -> u64 {
    let read = |p: PathBuf| std::fs::read_to_string(p).unwrap_or_default();
    std::fs::read_dir(format!("/proc/{pid}/task"))
        .unwrap()
        .flatten()
        .find(|t| read(t.path().join("comm")).trim_end() == name)
        .and_then(|t| {
            read(t.path().join("status"))
                .lines()
                .find_map(|l| l.strip_prefix("voluntary_ctxt_switches:")?.trim().parse().ok())
        })
        .unwrap_or_else(|| panic!("no thread {name}"))
}

/// `lia-cursor` sleeps while no scene needs the pointer: three seconds without a wake-up come, which
/// a half-second timeout never leaves (two are the kernel's, `signal/wait.rs` `assert_idle_for`).
fn assert_cursor_thread_sleeps(srv: &Serve) {
    let pid = srv.child.as_ref().unwrap().id();
    let t = Instant::now();
    loop {
        let before = thread_sleeps(pid, "lia-cursor");
        std::thread::sleep(Duration::from_secs(3));
        let woke = thread_sleeps(pid, "lia-cursor") - before;
        if woke <= 2 {
            return;
        }
        assert!(t.elapsed() < Duration::from_secs(9), "{woke} wake-ups in 3 s with no scene");
    }
}

/// The Hyprland source end to end against a fake instance (`$XDG_RUNTIME_DIR/hypr/<sig>/`):
/// a socket2 event → one batched `j/monitors;j/clients` → `out:<c>.covered`. Only read-only
/// requests are ever sent.
#[test]
fn cover_from_a_fake_hyprland() {
    use std::os::unix::net::UnixListener;
    use std::sync::Arc;
    let Some(mut srv) = Serve::start() else {
        return;
    };
    let serial = srv._serial.take();
    drop(srv);
    let root = new_root();
    let dir = root.join("run/hypr/fake");
    std::fs::create_dir_all(&dir).unwrap();
    let mons = r#"[{"name":"VIRTUAL-1","activeWorkspace":{"id":1},"specialWorkspace":{"id":0}},
                   {"name":"VIRTUAL-2","activeWorkspace":{"id":2},"specialWorkspace":{"id":0}}]"#;
    let reply = Arc::new(Mutex::new(format!("{mons}\n\n\n[]")));
    let requests = Arc::new(Mutex::new(Vec::<String>::new()));
    let l1 = UnixListener::bind(dir.join(".socket.sock")).unwrap();
    let (r, q) = (reply.clone(), requests.clone());
    std::thread::spawn(move || {
        for s in l1.incoming() {
            let Ok(mut s) = s else { return };
            let mut buf = [0u8; 4096];
            let n = s.read(&mut buf).unwrap_or(0);
            q.lock().unwrap().push(String::from_utf8_lossy(&buf[..n]).into());
            let _ = s.write_all(r.lock().unwrap().as_bytes());
        }
    });
    let l2 = UnixListener::bind(dir.join(".socket2.sock")).unwrap();
    let subs = Arc::new(Mutex::new(Vec::<UnixStream>::new()));
    let sb = subs.clone();
    std::thread::spawn(move || {
        for s in l2.incoming() {
            let Ok(s) = s else { return };
            sb.lock().unwrap().push(s);
        }
    });
    let srv = Serve::spawn_env(
        root,
        &[],
        &[
            ("LIASCAPE_PLAYER_COVER_SOURCE", Path::new("hyprland")),
            ("HYPRLAND_INSTANCE_SIGNATURE", Path::new("fake")),
        ],
        serial,
    );
    let mut c = srv.client();
    let covered = |c: &mut Client| get(c, "out:VIRTUAL-1.covered")["result"]["value"].clone();
    let t = Instant::now();
    while covered(&mut c) != json!("none") || subs.lock().unwrap().is_empty() {
        assert!(t.elapsed() < Duration::from_secs(5), "never read the fake Hyprland");
        c.step(20);
    }
    *reply.lock().unwrap() = format!(
        "{mons}\n\n\n{}",
        r#"[{"class":"steam_app_1","pid":4242,"workspace":{"id":1},"fullscreen":2,"mapped":true,"hidden":false},
            {"class":"mpv","pid":7,"workspace":{"id":5},"fullscreen":2,"mapped":true,"hidden":false}]"#
    );
    for s in subs.lock().unwrap().iter_mut() {
        s.write_all(b"fullscreen>>1\n").unwrap();
    }
    let t = Instant::now();
    while covered(&mut c) != json!("fullscreen") {
        assert!(t.elapsed() < Duration::from_secs(5), "the cover never arrived");
        c.step(20);
    }
    assert_eq!(
        get(&mut c, "out:VIRTUAL-1.covered_by")["result"]["value"],
        json!({"app_id": "steam_app_1", "pid": 4242})
    );
    assert_eq!(
        get(&mut c, "out:VIRTUAL-2.covered")["result"]["value"],
        json!("none"),
        "a fullscreen window on a hidden workspace never covers"
    );
    let p = c.ok("probe", json!({"name": "cover"}));
    assert_eq!(p["source"], json!("hyprland"), "{p}");
    assert_eq!(p["ok"], json!(true));
    // Once the last query is confirmed the thread sleeps: a second without a wake-up comes, which a
    // timeout never leaves (two are the kernel's, `signal/wait.rs` `assert_idle`).
    let pid = srv.child.as_ref().unwrap().id();
    let t = Instant::now();
    loop {
        let before = thread_sleeps(pid, "lia-cover");
        std::thread::sleep(Duration::from_secs(1));
        let woke = thread_sleeps(pid, "lia-cover") - before;
        if woke <= 2 {
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(8), "{woke} wake-ups a second with no event");
    }
    assert!(
        requests
            .lock()
            .unwrap()
            .iter()
            .all(|r| r == "[[BATCH]]j/monitors;j/clients"),
        "read-only requests only"
    );
}

/// Audit C6: the desktop pointer from a fake Hyprland (`cursorpos` on `.socket.sock`), like WE's
/// per-frame `GetCursorPos`: a scene gets the cursor wherever it is on the desktop — over the other
/// output too (off the scene, not clamped, as WE's lies outside 0..1) — placed once and never a jump
/// after; the surface's samples only give the buttons. The thread polls at the scene's rate, only
/// `cursorpos`; with the scene paused it sleeps, and starts again at the cursor's new place. A failing
/// source falls back to the surface pointer, whose next sample is a jump.
#[test]
fn desktop_pointer_from_a_fake_hyprland() {
    use std::os::unix::net::UnixListener;
    use std::sync::Arc;
    let Some(mut srv) = Serve::start() else {
        return;
    };
    let serial = srv._serial.take();
    drop(srv);
    let root = new_root();
    let dir = root.join("run/hypr/fake");
    std::fs::create_dir_all(&dir).unwrap();
    let reply = Arc::new(Mutex::new(String::from("100, 50")));
    let requests = Arc::new(Mutex::new(Vec::<String>::new()));
    let l1 = UnixListener::bind(dir.join(".socket.sock")).unwrap();
    let (r, q) = (reply.clone(), requests.clone());
    std::thread::spawn(move || {
        for s in l1.incoming() {
            let Ok(mut s) = s else { return };
            let mut buf = [0u8; 256];
            let n = s.read(&mut buf).unwrap_or(0);
            q.lock().unwrap().push(String::from_utf8_lossy(&buf[..n]).into());
            let _ = s.write_all(r.lock().unwrap().as_bytes());
        }
    });
    let srv = Serve::spawn_env(
        root,
        &[],
        &[
            ("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", Path::new("1")),
            ("LIASCAPE_PLAYER_POINTER_SOURCE", Path::new("hyprland")),
            ("HYPRLAND_INSTANCE_SIGNATURE", Path::new("fake")),
        ],
        serial,
    );
    let mut c = srv.client();
    // VIRTUAL-1 640×360 at (0, 0), VIRTUAL-2 320×180 right of it at (640, 0); the scene (native
    // 1920×1080, 3× VIRTUAL-1) only on VIRTUAL-1.
    let id = create_scene(&mut c, "api-desktop-ptr", &synth(Pattern::PointerDot), json!({}));
    c.ok("set", json!({"path": "lay:VIRTUAL-1:main.content", "value": id}));
    // VIRTUAL-2 has the same scene as a wallpaper of its own
    let other = create_scene(&mut c, "api-desktop-ptr-2", &synth(Pattern::PointerDot), json!({}));
    c.ok("set", json!({"path": "lay:VIRTUAL-2:main.content", "value": other}));
    let until = |c: &mut Client, what: &str, f: &dyn Fn(&Value, &Value) -> bool| {
        let t = Instant::now();
        loop {
            c.step(20);
            let w = worker_of(c, &id);
            let p = c.ok("probe", json!({"name": "pointer"}));
            if f(&w, &p) {
                return (w, p);
            }
            assert!(t.elapsed() < Duration::from_secs(10), "{what}: {w} {p}");
        }
    };
    let (w, p) = until(&mut c, "placed from the desktop", &|w, _| {
        w["ready"] == json!(true) && w["pointer"] == json!([300.0, 150.0, 0])
    });
    assert_eq!(p["source"], json!("hyprland"), "{p}");
    assert_eq!(p["in_use"], json!("desktop"), "{p}");
    // Placed once: before its first tick (a move from the corner), else as a jump.
    let j0 = w["pointer_jumps"].as_u64().unwrap();
    assert!(j0 <= 1, "placed once: {w}");
    let rate = p["rate_hz"].as_f64().unwrap();
    assert!(
        rate > 0.0 && Some(rate) == w["fps_demand"].as_f64(),
        "polls at the scene's rate: {p} {w}"
    );
    *reply.lock().unwrap() = "200, 100".into();
    until(&mut c, "a move", &|w, _| w["pointer"] == json!([600.0, 300.0, 0]));
    // Over VIRTUAL-2: off VIRTUAL-1's scene, on the same line (x 800 px → 2400 native).
    *reply.lock().unwrap() = "800, 90".into();
    let (w, _) = until(&mut c, "over the other output", &|w, _| {
        w["pointer"] == json!([2400.0, 270.0, 0])
    });
    assert_eq!(w["pointer_jumps"], json!(j0), "moving onto another output is no jump: {w}");
    // Paused: the thread sleeps, and asks at once when the scene plays again.
    c.ok("set", json!({"path": "player.paused", "value": true}));
    until(&mut c, "parked", &|_, p| p["rate_hz"] == json!(0.0));
    assert_cursor_thread_sleeps(&srv);
    let asked = requests.lock().unwrap().len();
    *reply.lock().unwrap() = "300, 20".into();
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(requests.lock().unwrap().len(), asked, "no request with no scene");
    c.ok("set", json!({"path": "player.paused", "value": false}));
    until(&mut c, "the cursor's place after the pause", &|w, _| {
        w["pointer"] == json!([900.0, 60.0, 0])
    });
    *reply.lock().unwrap() = "800, 90".into();
    // A press over VIRTUAL-1's surface (an enter): the buttons, at the desktop's position.
    c.ok(
        "headless.pointer",
        json!({"output": "VIRTUAL-1", "x": 5, "y": 5, "buttons": 1, "entered": true}),
    );
    let (w, _) = until(&mut c, "the surface's buttons", &|w, _| {
        w["pointer"] == json!([2400.0, 270.0, 1])
    });
    assert_eq!(w["pointer_jumps"], json!(j0), "the surface's enter is no jump now: {w}");
    let o = worker_of(&mut c, &other);
    assert_eq!(o["pointer"][2], json!(0), "a press on VIRTUAL-1 isn't VIRTUAL-2's too: {o}");
    assert!(
        requests.lock().unwrap().iter().all(|r| r == "cursorpos"),
        "read-only cursorpos requests only"
    );
    // The source fails: back to the surface pointer, whose next sample is a jump.
    *reply.lock().unwrap() = "unknown request".into();
    until(&mut c, "the fallback", &|_, p| p["in_use"] == json!("surface"));
    c.ok(
        "headless.pointer",
        json!({"output": "VIRTUAL-1", "x": 10, "y": 20}),
    );
    let (w, p) = until(&mut c, "the surface sample", &|w, _| {
        w["pointer"] == json!([30.0, 60.0, 0])
    });
    assert_eq!(w["pointer_jumps"], json!(j0 + 1), "the first surface sample is a jump: {w}");
    assert_eq!(p["ok"], json!(false), "{p}");
}

/// A process of the private compositor's: dies with the test, no core dump, killed on drop.
struct Kid(Child);

impl Drop for Kid {
    fn drop(&mut self) {
        unsafe { libc::kill(self.0.id() as i32, libc::SIGTERM) };
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(3) {
            if let Ok(Some(_)) = self.0.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn kid(mut cmd: Command) -> Kid {
    use std::os::unix::process::CommandExt;
    unsafe {
        cmd.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            let one = libc::rlimit {
                rlim_cur: 1,
                rlim_max: libc::RLIM_INFINITY,
            };
            libc::setrlimit(libc::RLIMIT_CORE, &one);
            Ok(())
        });
    }
    Kid(cmd.spawn().unwrap_or_else(|e| panic!("spawn {cmd:?}: {e}")))
}

/// A Wayland fixture of `scripts/test-fixtures/` (python, on the wire) in the compositor at
/// `display`: its stdin (closing it ends the fixture) and its stdout lines.
struct Fixture {
    _kid: Kid,
    stdin: std::process::ChildStdin,
    lines: std::sync::mpsc::Receiver<String>,
}

impl Fixture {
    fn start(script: &str, args: &[&str], display: &Path, log: &Path) -> Fixture {
        let mut cmd = Command::new("python3");
        cmd.arg("-I")
            .arg(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../scripts/test-fixtures")
                    .join(script),
            )
            .args(args)
            .env("WAYLAND_DISPLAY", display)
            .env("XDG_RUNTIME_DIR", display.parent().unwrap())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(std::fs::File::create(log).unwrap()));
        let mut k = kid(cmd);
        let stdin = k.0.stdin.take().unwrap();
        let out = k.0.stdout.take().unwrap();
        let (tx, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                if tx.send(l).is_err() {
                    return;
                }
            }
        });
        Fixture {
            _kid: k,
            stdin,
            lines,
        }
    }

    /// Waits (≤ 10 s) for the line `want`.
    fn expect(&self, want: &str, log: &Path) {
        let end = Instant::now() + Duration::from_secs(10);
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            match self.lines.recv_timeout(left) {
                Ok(l) if l == want => return,
                Ok(_) => {}
                Err(_) => break,
            }
        }
        panic!(
            "no `{want}` from the fixture: {}",
            std::fs::read_to_string(log).unwrap_or_default()
        );
    }
}

/// The desktop pointer on Sway (and any compositor with ext-image-copy-capture's cursor sessions):
/// a private headless Sway lays out two outputs like the player's VIRTUAL-1 (640×360 at 0,0) and
/// VIRTUAL-2 (320×180 right of it); a fullscreen window covers HEADLESS-1, and a virtual pointer
/// moves over it — so no wallpaper surface could ever see these moves. The player (headless, its
/// pointer source forced to `cursor-session` on that Sway) still places its scene at each one, the
/// other output's too (off the scene, unclamped), moving onto it no jump. With the scene paused its
/// thread sleeps, and a move made meanwhile is where the scene starts again. Sway going away falls
/// back to the surface pointer.
#[test]
fn desktop_pointer_from_a_headless_sway() {
    let Some(mut srv) = Serve::start() else {
        return;
    };
    let serial = srv._serial.take();
    drop(srv);
    let root = new_root();
    let run = root.join("sway");
    std::fs::create_dir_all(&run).unwrap();
    std::fs::set_permissions(&run, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    let cfg = root.join("sway.cfg");
    std::fs::write(
        &cfg,
        "output HEADLESS-1 mode --custom 640x360@60Hz position 0 0\n\
         output HEADLESS-2 mode --custom 320x180@60Hz position 640 0\n\
         xwayland disable\ndefault_border none\n",
    )
    .unwrap();
    let mut cmd = Command::new("sway");
    cmd.arg("--unsupported-gpu")
        .arg("-c")
        .arg(&cfg)
        .env("XDG_RUNTIME_DIR", &run)
        .env("WLR_BACKENDS", "headless")
        .env("WLR_LIBINPUT_NO_DEVICES", "1")
        .env("WLR_HEADLESS_OUTPUTS", "2")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("SWAYSOCK")
        .env_remove("DISPLAY")
        .env_remove("HYPRLAND_INSTANCE_SIGNATURE")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(
            std::fs::File::create(root.join("sway.log")).unwrap(),
        ));
    let mut sway = Some(kid(cmd));
    let socket = || {
        std::fs::read_dir(&run)
            .ok()?
            .flatten()
            .map(|e| e.path())
            .find(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .and_then(|n| n.strip_prefix("wayland-"))
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            })
    };
    let t = Instant::now();
    let display = loop {
        if let Some(d) = socket() {
            break d;
        }
        assert!(
            t.elapsed() < Duration::from_secs(10),
            "sway didn't start: {}",
            std::fs::read_to_string(root.join("sway.log")).unwrap_or_default()
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    // A pointer that stays (the headless Sway has none), moved in layout pixels (its extents =
    // the layout's 960×360).
    let plog = root.join("wl-pointer.log");
    let mut ptr = Fixture::start("wl-pointer.py", &["960", "360"], &display, &plog);
    ptr.expect("ready", &plog);
    let clog = root.join("wl-cover.log");
    let cover = Fixture::start("wl-cover.py", &[], &display, &clog);
    cover.expect("ready", &clog);
    let mut move_to = |x: i32, y: i32| {
        writeln!(ptr.stdin, "move {x} {y}").unwrap();
        ptr.expect("ok", &plog);
    };
    let srv = Serve::spawn_env(
        root,
        &[],
        &[
            ("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", Path::new("1")),
            (
                "LIASCAPE_PLAYER_POINTER_SOURCE",
                Path::new("cursor-session"),
            ),
            ("WAYLAND_DISPLAY", &display),
        ],
        serial,
    );
    let mut c = srv.client();
    let id = create_scene(
        &mut c,
        "api-desktop-ptr-sway",
        &synth(Pattern::PointerDot),
        json!({}),
    );
    c.ok(
        "set",
        json!({"path": "lay:VIRTUAL-1:main.content", "value": id}),
    );
    let until = |c: &mut Client, what: &str, f: &dyn Fn(&Value, &Value) -> bool| {
        let t = Instant::now();
        loop {
            c.step(20);
            let w = worker_of(c, &id);
            let p = c.ok("probe", json!({"name": "pointer"}));
            if f(&w, &p) {
                return (w, p);
            }
            assert!(t.elapsed() < Duration::from_secs(10), "{what}: {w} {p}");
        }
    };
    until(&mut c, "the scene ready", &|w, _| w["ready"] == json!(true));
    // Over the covering window: the compositor tells the window the pointer is on it.
    move_to(90, 40);
    cover.expect("enter", &clog);
    move_to(100, 50);
    let (w, p) = until(&mut c, "placed from the desktop", &|w, _| {
        w["pointer"] == json!([300.0, 150.0, 0])
    });
    assert_eq!(p["source"], json!("cursor-session"), "{p}");
    assert_eq!(p["in_use"], json!("desktop"), "{p}");
    let j0 = w["pointer_jumps"].as_u64().unwrap();
    assert!(j0 <= 1, "placed once: {w}");
    move_to(200, 100);
    until(&mut c, "a move", &|w, _| {
        w["pointer"] == json!([600.0, 300.0, 0])
    });
    // Over HEADLESS-2: off VIRTUAL-1's scene, on the same line (x 800 px → 2400 native).
    move_to(800, 90);
    let (w, _) = until(&mut c, "over the other output", &|w, _| {
        w["pointer"] == json!([2400.0, 270.0, 0])
    });
    assert_eq!(
        w["pointer_jumps"],
        json!(j0),
        "moving onto another output is no jump: {w}"
    );
    // Paused: the thread sleeps; the move made meanwhile is there when the scene plays again, with no
    // other move after it.
    c.ok("set", json!({"path": "player.paused", "value": true}));
    until(&mut c, "parked", &|_, p| p["rate_hz"] == json!(0.0));
    assert_cursor_thread_sleeps(&srv);
    move_to(300, 20);
    c.ok("set", json!({"path": "player.paused", "value": false}));
    until(&mut c, "the cursor's place after the pause", &|w, _| {
        w["pointer"] == json!([900.0, 60.0, 0])
    });
    // Sway goes away: back to the surface pointer, whose next sample is a jump.
    drop(cover);
    drop(ptr);
    drop(sway.take());
    until(&mut c, "the fallback", &|_, p| {
        p["in_use"] == json!("surface")
    });
    c.ok(
        "headless.pointer",
        json!({"output": "VIRTUAL-1", "x": 10, "y": 20}),
    );
    let (w, p) = until(&mut c, "the surface sample", &|w, _| {
        w["pointer"] == json!([30.0, 60.0, 0])
    });
    assert_eq!(
        w["pointer_jumps"],
        json!(j0 + 1),
        "the first surface sample is a jump: {w}"
    );
    assert_eq!(p["ok"], json!(false), "{p}");
}

// ---------------------------------------------- the player outbox

/// A real-clock synthetic-scene server in `root` whose scene loudness window is 1 s of audible
/// play (`--ao null`: the worker's real-time pull timer is the stream).
fn outbox_serve(root: PathBuf, serial: Option<MutexGuard<'static, ()>>) -> Serve {
    Serve::spawn_env(
        root,
        &["--clock", "real", "--log-level", "debug"],
        &[
            ("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", Path::new("1")),
            ("LIASCAPE_PLAYER_LOUDNESS_WINDOW_S", Path::new("1")),
        ],
        serial,
    )
}

/// `quit` `srv` (its final writes land) and keep its root for the next process.
fn quit_keep_root(mut srv: Serve) -> (PathBuf, Option<MutexGuard<'static, ()>>) {
    srv.client().ok("quit", json!({}));
    assert!(srv.wait_exit(Duration::from_secs(10)).is_some(), "quit");
    let root = srv.root.clone();
    let serial = srv._serial.take();
    srv.child = None;
    std::mem::forget(srv); // keep the state dir; the last server's drop removes it
    (root, serial)
}

/// Waits until the outbox has finished `n` compactions (`outbox.compacted`; an `outbox.write_failed`
/// fails the test). A compaction runs on `lia-snapshot` behind three fsyncs, each seconds long on a
/// busy disk (the adapter IT's 4 s "what an fsync took under load"): wait for the job's own end, not
/// for a guess at its length. The bound only catches a writer that never gets to it.
fn outbox_compactions_reach(c: &mut Client, n: usize) {
    let done = wait_for(
        Duration::from_secs(120),
        "the outbox compaction on lia-snapshot (a stuck writer)",
        || {
            let evs = logs_of(c, "outbox.");
            if let Some(f) = evs.iter().find(|e| e["kind"] == "outbox.write_failed") {
                return Some(Err(f.clone()));
            }
            let k = evs.iter().filter(|e| e["kind"] == "outbox.compacted").count();
            (k >= n).then_some(Ok(()))
        },
    );
    if let Err(f) = done {
        panic!("the outbox compaction failed: {f}");
    }
}

/// `<root>/state/…/outbox.jsonl`.
fn outbox_file(root: &Path) -> PathBuf {
    root.join("state/liascape/liascape-player/outbox.jsonl")
}

fn outbox_events(r: &Value) -> Vec<Value> {
    r["events"].as_array().cloned().unwrap_or_default()
}

fn outbox_seqs(r: &Value) -> Vec<u64> {
    outbox_events(r)
        .iter()
        .map(|e| e["seq"].as_u64().expect("seq"))
        .collect()
}

/// A scene that crashes past its restart budget (`source.broken`) on every output.
fn break_a_scene(c: &mut Client, name: &str) -> (String, PathBuf) {
    let spec = SyntheticSpec {
        crash_after_ms: Some(100),
        ..synth(Pattern::Solid)
    };
    let dir = common::synthetic_scene(name, &spec);
    let id = create_src(c, json!({"kind": "scene", "path": s(&dir)}));
    show_all(c, &id);
    wait_for(Duration::from_secs(20), "source.broken", || {
        logs_of(c, "source.broken")
            .into_iter()
            .find(|e| e["id"] == json!(id))
    });
    (id, dir)
}

/// A tone scene on every output until its first `scene.loudness` → that event.
fn learn_a_loudness(c: &mut Client, name: &str) -> (String, Value) {
    let id = create_scene(c, name, &tone_scene(1000.0), json!({}));
    show_all(c, &id);
    let ev = wait_for(Duration::from_secs(15), "scene.loudness", || {
        loudness_events(c, Some(&id)).into_iter().next()
    });
    (id, ev)
}

/// What the backend must store while it is away —
/// `source.broken` and `scene.loudness` — goes to `<state>/outbox.jsonl` too. A restarted player
/// still has it (`outbox.read`, the same seqs); `outbox.ack` empties it, the ack survives a
/// restart, and the seq continues across one even with the file empty.
#[test]
fn outbox_persists_across_restart_and_acks() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    let srv = outbox_serve(new_root(), Some(serial));
    let mut c = srv.client();
    let (_, broken_dir) = break_a_scene(&mut c, "api-outbox-broken-900000011");
    let (_, loud) = learn_a_loudness(&mut c, "api-outbox-tone-1");
    c.ok("stop", json!({}));
    let before = c.ok("outbox.read", json!({}));
    println!("before: {before}");
    let evs = outbox_events(&before);
    let seqs = outbox_seqs(&before);
    assert!(evs.len() >= 2, "{before}");
    assert_eq!(seqs, (1..=seqs.len() as u64).collect::<Vec<_>>(), "seq from 1, contiguous");
    let b = evs
        .iter()
        .find(|e| e["kind"] == "source.broken")
        .unwrap_or_else(|| panic!("no source.broken: {before}"));
    assert_eq!(b["fields"]["path"], json!(s(&broken_dir)), "{b}");
    assert_eq!(b["fields"]["restarts"], json!(3), "{b}");
    assert!(b["t_wall"].as_str().is_some_and(|t| t.ends_with('Z')), "{b}");
    let l = evs
        .iter()
        .find(|e| e["kind"] == "scene.loudness")
        .unwrap_or_else(|| panic!("no scene.loudness: {before}"));
    assert_eq!(l["fields"]["path"], loud["path"], "{l}");
    assert_eq!(l["fields"]["lufs"], loud["lufs"], "{l}");
    assert!(l["fields"]["state"]["counts"].is_array(), "the state to store: {l}");
    assert!(l["fields"].get("outbox_seq").is_none(), "{l}");
    let last = *seqs.last().unwrap();
    assert_eq!(before["last_seq"], json!(last));
    assert_eq!(before["dropped_before"], Value::Null);
    drop(c);

    // A restart (the backend away all along): the same entries.
    let (root, serial) = quit_keep_root(srv);
    let srv = outbox_serve(root, serial);
    let mut c = srv.client();
    let caps = c.ok("hello", json!({}))["capabilities"].clone();
    assert!(caps.as_array().unwrap().contains(&json!("outbox")), "{caps}");
    let after = c.ok("outbox.read", json!({}));
    assert_eq!(after["events"], before["events"], "the same entries after a restart");
    assert_eq!(after["last_seq"], json!(last));
    // Paging: `after` + `limit`.
    let page = c.ok("outbox.read", json!({"after": 1, "limit": 1}));
    assert_eq!(outbox_seqs(&page), vec![2], "{page}");
    assert_eq!(page["dropped_before"], Value::Null, "{page}");
    assert_eq!(c.err("outbox.read", json!({"limit": 0}))["code"], json!("bad_request"));
    assert_eq!(c.err("outbox.ack", json!({}))["code"], json!("bad_request"));
    // The ack: nothing left to read, the file compacted (on lia-snapshot).
    let compactions = logs_of(&mut c, "outbox.compacted").len();
    assert_eq!(c.ok("outbox.ack", json!({"seq": last})), json!({}));
    let empty = c.ok("outbox.read", json!({}));
    assert!(outbox_events(&empty).is_empty(), "{empty}");
    assert_eq!(empty["last_seq"], json!(last));
    let file = outbox_file(&srv.root);
    outbox_compactions_reach(&mut c, compactions + 1);
    let left = std::fs::read_to_string(&file).unwrap();
    assert!(left.trim().is_empty(), "the ack's compaction left {left:?}");
    drop(c);

    // The ack survives a restart, and the seq continues with the file empty.
    let (root, serial) = quit_keep_root(srv);
    let srv = outbox_serve(root, serial);
    let mut c = srv.client();
    let r = c.ok("outbox.read", json!({}));
    assert!(outbox_events(&r).is_empty(), "acked before the restart: {r}");
    assert_eq!(r["last_seq"], json!(last), "{r}");
    let (_, loud2) = learn_a_loudness(&mut c, "api-outbox-tone-1");
    assert_eq!(loud2["outbox_seq"], json!(last + 1), "{loud2}");
    let r = c.ok("outbox.read", json!({}));
    assert_eq!(outbox_seqs(&r).first(), Some(&(last + 1)), "{r}");
}

/// The outbox keeps at most `OUTBOX_MAX` = 2000 entries — the oldest unacked
/// ones are dropped (`outbox.dropped {n}`) and a read says so (`dropped_before`: everything
/// before that seq past `after` is gone). A read returns ≤ `limit` (500 by default) per page.
#[test]
fn outbox_is_bounded() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    let root = new_root();
    // 2499 entries a previous process left (the file format is the contract) …
    let file = outbox_file(&root);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    let mut seed = String::new();
    for i in 1..=2499u64 {
        seed.push_str(
            &json!({"seq": i, "t_wall": "2026-10-31T00:00:00Z", "kind": "test.seed",
                    "fields": {"i": i}})
            .to_string(),
        );
        seed.push('\n');
    }
    std::fs::write(&file, seed).unwrap();
    let srv = outbox_serve(root, Some(serial));
    let mut c = srv.client();
    // … and the 2500th, appended live.
    let (id, dir) = break_a_scene(&mut c, "api-outbox-bound-900000012");
    let r = c.ok("outbox.read", json!({}));
    let seqs = outbox_seqs(&r);
    assert_eq!(seqs.len(), 500, "a page is 500 by default");
    assert_eq!(seqs[0], 501, "the oldest 500 dropped: {:?}", &seqs[..3]);
    assert_eq!(r["dropped_before"], json!(501));
    assert_eq!(r["last_seq"], json!(2500));
    let all = c.ok("outbox.read", json!({"limit": 5000}));
    let seqs = outbox_seqs(&all);
    assert_eq!(seqs.len(), 2000, "OUTBOX_MAX entries kept");
    assert_eq!(seqs, (501..=2500).collect::<Vec<_>>());
    let last = outbox_events(&all).pop().unwrap();
    assert_eq!(last["kind"], json!("source.broken"), "{last}");
    assert_eq!(last["fields"]["id"], json!(id), "{last}");
    assert_eq!(last["fields"]["path"], json!(s(&dir)), "{last}");
    // Nothing lost past `after` = 1000.
    let r = c.ok("outbox.read", json!({"after": 1000, "limit": 1}));
    assert_eq!(outbox_seqs(&r), vec![1001]);
    assert_eq!(r["dropped_before"], Value::Null, "{r}");
    // The file itself is bounded: compacted at start (on lia-snapshot) to the newest 2000. The
    // live append lands after that compaction (2001 lines, 500..=2500: a compaction waits for 200
    // more, no rewrite per append past the bound) or before it read the file (the newest 2000,
    // 501..=2500) — which one is the writer's timing, never the test's to choose.
    outbox_compactions_reach(&mut c, 1);
    let dropped = logs_of(&mut c, "outbox.dropped").into_iter().next();
    assert!(
        dropped.as_ref().is_some_and(|d| d["n"].as_u64().is_some_and(|n| n >= 499)),
        "the compaction logged no outbox.dropped {{n ≥ 499}}: {dropped:?}"
    );
    let kept: Vec<u64> = std::fs::read_to_string(&file)
        .unwrap()
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap()["seq"].as_u64().unwrap())
        .collect();
    let first = kept.first().copied().unwrap_or(0);
    assert!(
        (first == 500 || first == 501) && kept == (first..=2500).collect::<Vec<_>>(),
        "the file holds {} entries {first}..={:?} (want the newest 2000, plus the live append if it came after)",
        kept.len(),
        kept.last()
    );
    c.ok("outbox.ack", json!({"seq": 2500}));
    let r = c.ok("outbox.read", json!({}));
    assert!(outbox_events(&r).is_empty(), "{r}");
    assert_eq!(r["dropped_before"], Value::Null, "an ack past the loss clears it: {r}");
}

/// A live `source.broken` / `scene.loudness` carries `outbox_seq` — the seq of
/// the outbox entry holding the same fields (the backend acks what it handled live).
#[test]
fn live_events_carry_outbox_seq() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    let srv = outbox_serve(new_root(), Some(serial));
    let mut c = srv.client();
    c.ok(
        "subscribe",
        json!({"topics": ["source.broken", "scene.loudness"]}),
    );
    let mut seen = Vec::new();
    let (loud_id, _) = learn_a_loudness(&mut c, "api-outbox-tone-2");
    let ev = wait_event(&mut c, &mut seen, "scene.loudness", Duration::from_secs(5));
    assert_eq!(ev["id"], json!(loud_id));
    let seq = ev["outbox_seq"].as_u64().unwrap_or_else(|| panic!("{ev}"));
    let r = c.ok("outbox.read", json!({"after": seq - 1, "limit": 1}));
    let entry = &outbox_events(&r)[0];
    assert_eq!(entry["seq"], json!(seq), "{r}");
    assert_eq!(entry["kind"], json!("scene.loudness"));
    for k in ["path", "key", "lufs", "seconds", "complete", "state"] {
        assert_eq!(entry["fields"][k], ev[k], "{k}: {entry} vs {ev}");
    }
    // The log record carries it too (`ctl logs`).
    let logged = loudness_events(&mut c, Some(&loud_id));
    assert_eq!(logged[0]["outbox_seq"], json!(seq), "{}", logged[0]);
    c.ok("destroy", json!({"id": loud_id}));
    let (broken_id, _) = break_a_scene(&mut c, "api-outbox-broken-900000013");
    let ev = wait_event(&mut c, &mut seen, "source.broken", Duration::from_secs(5));
    assert_eq!(ev["id"], json!(broken_id));
    let bseq = ev["outbox_seq"].as_u64().unwrap_or_else(|| panic!("{ev}"));
    assert!(bseq > seq, "{bseq} after {seq}");
    let r = c.ok("outbox.read", json!({"after": bseq - 1, "limit": 1}));
    let entry = &outbox_events(&r)[0];
    assert_eq!(entry["seq"], json!(bseq));
    assert_eq!(entry["kind"], json!("source.broken"));
    assert_eq!(entry["fields"]["record"], ev["record"], "{entry}");
}

// ---------------------------------------------------------------- the seam probe (design §11)

/// Every output's `frames` totals (`seam_frames`, `seam_runs`, `last_seam`).
fn seam_totals(c: &mut Client) -> Vec<(String, u64, Value)> {
    let f = c.ok("probe", json!({"name": "frames"}));
    f["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| {
            (
                o["name"].as_str().unwrap().to_string(),
                o["totals"]["seam_frames"].as_u64().unwrap_or_else(|| panic!("{o}")),
                o["last_seam"].clone(),
            )
        })
        .collect()
}

/// A `transition` to `to` (fade), waited to `transition.done`; any other end fails the test.
fn seam_switch(c: &mut Client, to: &Value, method: &str, ms: u32, wait: bool) -> String {
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": to, "effect_id": "fade", "duration_ms": ms,
               "method": method, "align": "now"}),
    );
    let corr = r["corr"].as_str().unwrap().to_string();
    if !wait {
        return corr;
    }
    let t = Instant::now();
    loop {
        let logs = c.ok("logs", json!({"corr": corr}));
        let evs = logs["events"].as_array().unwrap();
        if evs.iter().any(|e| e["kind"] == "transition.done") {
            return corr;
        }
        assert!(
            !evs.iter().any(|e| e["kind"] == "transition.failed"),
            "{method} → {to}: {logs}"
        );
        assert!(
            t.elapsed() < Duration::from_secs(30),
            "{method} → {to}: no transition.done: {logs}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// **The seam probe** (design §11 "zero visible seams by the seam probe"; `probe::frames`):
/// every switch the recipe makes — the first show from an empty output, each source kind
/// (video, image, colour, scene) into each other under every method, and a storm of
/// switches superseding each other mid-effect — composes no frame with a hole (a source
/// the visible layer points at drawn transparent). The control at the end proves the probe
/// sees one: a source shown raw through `set` before it's `Ready` counts seam frames and
/// logs `output.seam` naming it.
#[test]
fn switches_never_compose_a_hole() {
    let Some(srv) = scene_serve(&["--clock", "real"]) else {
        return;
    };
    let mut c = srv.client();
    let red = ensure_clip("api_red_3s", RED_3S);
    let fi = ensure_clip("frame_index_120", ClipSpec::FrameIndex { frames: 120 });
    let img = common::solid_png("api-seam-green", [0, 255, 0]);
    let sc = common::synthetic_scene("api-seam-scene", &synth(Pattern::FrameIndex));
    let kinds = [
        json!({"path": s(&red), "loop": true}),
        json!({"kind": "scene", "path": s(&sc)}),
        json!({"path": s(&img)}),
        json!({"path": s(&fi), "loop": true}),
        json!({"kind": "color", "color": [0, 0, 255]}),
    ];
    // The first show: an empty output → A (what the backend's first apply is).
    seam_switch(&mut c, &kinds[0], "full-live", 200, true);
    for method in ["full-live", "reveal", "frozen"] {
        for to in kinds.iter().skip(1).chain(std::iter::once(&kinds[0])) {
            seam_switch(&mut c, to, method, 250, true);
        }
    }
    // A storm: each switch supersedes the previous one mid-effect.
    for i in 0..12 {
        let to = &kinds[i % kinds.len()];
        seam_switch(&mut c, to, ["full-live", "reveal", "frozen"][i % 3], 300, false);
        std::thread::sleep(Duration::from_millis(70 + 20 * (i as u64 % 3)));
    }
    let last = seam_switch(&mut c, &kinds[3], "full-live", 200, true);
    std::thread::sleep(Duration::from_millis(300));
    let totals = seam_totals(&mut c);
    assert_eq!(totals.len(), 2, "{totals:?}");
    let seams = c.ok("logs", json!({"kind_prefix": "output.seam"}));
    for (name, n, what) in &totals {
        assert_eq!(*n, 0, "{name}: {n} seam frames, last {what}; {seams} (last switch {last})");
    }

    // Control: a source shown raw (`set`, not a transition) before its first frame.
    let slow = create_src(&mut c, json!({"path": s(&red), "loop": true}));
    show_all(&mut c, &slow);
    let t = Instant::now();
    while seam_totals(&mut c).iter().any(|x| x.1 == 0) {
        assert!(t.elapsed() < Duration::from_secs(5), "no seam counted: {:?}", seam_totals(&mut c));
        std::thread::sleep(Duration::from_millis(1));
    }
    for (name, _, what) in seam_totals(&mut c) {
        assert_eq!(what, json!([slow]), "{name}");
    }
    let t = Instant::now();
    loop {
        let logs = c.ok("logs", json!({"kind_prefix": "output.seam"}));
        let evs = logs["events"].as_array().unwrap();
        let started = evs.iter().filter(|e| e["kind"] == "output.seam").count();
        let ended = evs.iter().filter(|e| e["kind"] == "output.seam_end").count();
        if started == 2 && ended == 2 {
            assert!(
                evs.iter()
                    .filter(|e| e["kind"] == "output.seam")
                    .all(|e| e["missing"] == json!([slow])),
                "{logs}"
            );
            break;
        }
        assert!(t.elapsed() < Duration::from_secs(5), "{logs}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

// ---------------------------------------------------------------- a restored layer waits for `Ready`

/// A restored scene's load in these tests: long enough to look at the player before its first
/// frame on a busy box, well short of the worker's load timeout.
const RESTORE_LOAD_MS: u64 = 2500;

/// The source node playing `dir` in `state` (a restore mints fresh ids), if any.
fn scene_of(st: &Value, dir: &Path) -> Option<(String, Value)> {
    st["graph"]
        .as_object()?
        .iter()
        .find(|(_, n)| n.get("gain_effective_db").is_some() && n["path"] == s(dir))
        .map(|(id, n)| (id.clone(), n.clone()))
}

/// `state`'s `outputs` entry for `name`.
fn state_output(st: &Value, name: &str) -> Value {
    st["outputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["name"] == name)
        .cloned()
        .unwrap_or_else(|| panic!("no output {name}: {st}"))
}

/// A synthetic scene `name` (source `props` merged) on every output; `before_quit` runs once it
/// shows; `quit` saves it; then `serve --restore` (`env` added) with the scene folder's spec
/// swapped for `restored` (same folder, so the snapshot's path still names it). Returns the
/// server, the folder and the restored source's id, read at once (before its `Ready` when
/// `restored` loads slowly).
fn restore_scene(
    name: &str,
    restored: SyntheticSpec,
    props: Value,
    env: &[(&str, &Path)],
    before_quit: impl FnOnce(&mut Client),
) -> Option<(Serve, PathBuf, String)> {
    let mut srv = scene_serve(&["--clock", "real"])?;
    let dir = common::synthetic_scene(name, &synth(Pattern::FrameIndex));
    let mut c = srv.client();
    let mut create = json!({"kind": "scene", "path": s(&dir)});
    for (k, v) in props.as_object().cloned().unwrap_or_default() {
        create[k] = v;
    }
    let id = create_src(&mut c, create);
    show_all(&mut c, &id);
    wait_for(Duration::from_secs(20), "the scene's first frame", || {
        (c.ok("get", json!({"path": format!("{id}.ready")}))["value"] == json!(true)).then_some(())
    });
    before_quit(&mut c);
    c.ok("quit", json!({}));
    drop(c);
    assert!(srv.wait_exit(Duration::from_secs(30)).is_some(), "quit");
    let snap: Value = serde_json::from_slice(
        &std::fs::read(srv.path("state/liascape/liascape-player/snapshot.json")).unwrap(),
    )
    .unwrap();
    let saved = snap["outputs"]["VIRTUAL-1"]["content"].as_str().unwrap_or("");
    assert_eq!(snap["sources"][saved]["path"], json!(s(&dir)), "{snap}");
    common::synthetic_scene(name, &restored);
    let mut envs = vec![("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", Path::new("1"))];
    envs.extend_from_slice(env);
    srv.respawn(&["--clock", "real", "--restore"], &envs);
    let mut c = srv.client();
    let (rid, _) = scene_of(&c.ok("state", json!({})), &dir).expect("the restored scene");
    Some((srv, dir, rid))
}

fn slow_scene() -> SyntheticSpec {
    SyntheticSpec {
        load_ms: RESTORE_LOAD_MS,
        ..synth(Pattern::FrameIndex)
    }
}

/// Precondition of the before-`Ready` checks: the restored source hasn't shown its first frame.
fn not_ready_yet(st: &Value, id: &str) {
    assert_eq!(
        st["graph"][id]["ready"],
        json!(false),
        "precondition: the restored scene loads for {RESTORE_LOAD_MS} ms: {}",
        st["graph"][id]
    );
}

/// The seam probe at start-up: a restored wallpaper's layer waits for its source's first frame,
/// as a switch's B does — every output's layer is empty until `source.ready`, shows the source
/// from then on, and no output composes a hole (`seam_frames` 0) through the second after.
#[test]
fn restore_waits_for_ready_no_seam() {
    let Some((srv, _dir, id)) = restore_scene("api-restore-seam", slow_scene(), json!({}), &[], |_| {}) else {
        return;
    };
    let mut c = srv.client();
    let st = c.ok("state", json!({}));
    not_ready_yet(&st, &id);
    for o in ["VIRTUAL-1", "VIRTUAL-2"] {
        assert_eq!(
            st["graph"][format!("lay:{o}:main")]["content"],
            json!(""),
            "{o} shows the restored scene before its first frame"
        );
    }
    wait_for(Duration::from_secs(20), "source.ready", || {
        logs_of(&mut c, "source.ready")
            .into_iter()
            .find(|e| e["id"] == json!(id))
    });
    for o in ["VIRTUAL-1", "VIRTUAL-2"] {
        wait_for(Duration::from_secs(2), "the layer shows it", || {
            (content(&mut c, o) == id).then_some(())
        });
    }
    std::thread::sleep(Duration::from_secs(1));
    let seams = c.ok("logs", json!({"kind_prefix": "output.seam"}));
    for (name, n, what) in seam_totals(&mut c) {
        assert_eq!(n, 0, "{name}: {n} seam frames, last {what}; {seams}");
    }
}

/// While a restored layer waits, the player counts it as shown: `cur:` names the source, `state`
/// reports each output's `pending`, and an output plugged in meanwhile waits for it too (no hole
/// there either), then every output shows it.
#[test]
fn restore_pending_layer_counts_as_shown() {
    let Some((srv, dir, id)) = restore_scene("api-restore-shown", slow_scene(), json!({}), &[], |_| {}) else {
        return;
    };
    let mut c = srv.client();
    let st = c.ok("state", json!({}));
    not_ready_yet(&st, &id);
    for o in ["VIRTUAL-1", "VIRTUAL-2"] {
        assert_eq!(state_output(&st, o)["pending"], json!(id), "{st}");
        assert_eq!(
            c.ok("get", json!({"path": format!("cur:{o}.path")}))["value"],
            json!(s(&dir)),
            "cur:{o}"
        );
    }
    c.ok(
        "headless.add_output",
        json!({"name": "VIRTUAL-3", "width": 320, "height": 180}),
    );
    let st = c.ok("state", json!({}));
    not_ready_yet(&st, &id);
    assert_eq!(state_output(&st, "VIRTUAL-3")["pending"], json!(id), "{st}");
    assert_eq!(st["graph"]["lay:VIRTUAL-3:main"]["content"], json!(""), "{st}");
    for o in ["VIRTUAL-1", "VIRTUAL-2", "VIRTUAL-3"] {
        wait_for(Duration::from_secs(20), "the layer shows it", || {
            (content(&mut c, o) == id).then_some(())
        });
    }
    let st = c.ok("state", json!({}));
    for o in ["VIRTUAL-1", "VIRTUAL-2", "VIRTUAL-3"] {
        assert_eq!(state_output(&st, o)["pending"], Value::Null, "{st}");
    }
    std::thread::sleep(Duration::from_millis(500));
    for (name, n, what) in seam_totals(&mut c) {
        assert_eq!(n, 0, "{name}: {n} seam frames, last {what}");
    }
}

/// A snapshot written while a restored layer waits still names the source on that output (a
/// crash then restores it again, never an empty desktop).
#[test]
fn restore_pending_survives_a_snapshot() {
    let Some((srv, dir, id)) = restore_scene("api-restore-snap", slow_scene(), json!({}), &[], |_| {}) else {
        return;
    };
    let mut c = srv.client();
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    // A change: the debounced snapshot follows it.
    c.ok("set", json!({"path": "player.debug", "value": true}));
    let file = srv.path("state/liascape/liascape-player/snapshot.json");
    let snap = wait_for(Duration::from_secs(2), "a snapshot after the restore", || {
        let v: Value = serde_json::from_slice(&std::fs::read(&file).ok()?).ok()?;
        (v["saved_unix_ms"].as_u64()? >= since && v["player"]["debug"] == json!(true))
            .then_some(v)
    });
    not_ready_yet(&c.ok("state", json!({})), &id);
    for o in ["VIRTUAL-1", "VIRTUAL-2"] {
        let saved = snap["outputs"][o]["content"].as_str().unwrap_or("");
        assert_eq!(snap["sources"][saved]["path"], json!(s(&dir)), "{o}: {snap}");
    }
}

/// A switch before the restored source's `Ready` wins: the new wallpaper shows, and the restored
/// scene never pops in after it (it is retired, not left loading for nothing).
#[test]
fn restore_pending_is_cancelled_by_a_switch() {
    let Some((srv, dir, id)) = restore_scene("api-restore-switch", slow_scene(), json!({}), &[], |_| {}) else {
        return;
    };
    // The clip first: a clip made after the check could let the scene's load end before the switch.
    let red = ensure_clip("api_red_3s", RED_3S);
    let mut c = srv.client();
    let st = c.ok("state", json!({}));
    not_ready_yet(&st, &id);
    for o in ["VIRTUAL-1", "VIRTUAL-2"] {
        assert_eq!(state_output(&st, o)["pending"], json!(id), "precondition: {o} waits: {st}");
    }
    let corr = seam_switch(&mut c, &json!({"path": s(&red), "loop": true}), "full-live", 200, true);
    let to = c.ok("logs", json!({"corr": corr}))["events"]
        .as_array()
        .unwrap()
        .iter()
        .find_map(|e| e["to"].as_str().map(str::to_string))
        .unwrap();
    for o in ["VIRTUAL-1", "VIRTUAL-2"] {
        assert_eq!(content(&mut c, o), to, "{o} shows the switch's video");
    }
    // Past the scene's load: it never shows.
    std::thread::sleep(Duration::from_millis(RESTORE_LOAD_MS + 1500));
    for o in ["VIRTUAL-1", "VIRTUAL-2"] {
        assert_eq!(content(&mut c, o), to, "{o} still shows the video");
    }
    let st = c.ok("state", json!({}));
    assert!(scene_of(&st, &dir).is_none(), "the restored scene is retired: {st}");
}

/// A restored scene whose every worker dies before a first frame (past its restart budget,
/// `source.broken`) shows its preview, as a broken scene does: the layer gets it once the
/// preview is on screen (never a hole), and the next snapshot saves it `broken` on that output,
/// so a restart brings it back as its preview without a worker.
#[test]
fn restore_broken_scene_shows_its_preview() {
    let png = common::solid_png("api-restore-broken-preview", [0, 255, 0]);
    let crashing = SyntheticSpec {
        crash_after_ms: Some(0),
        ..synth(Pattern::Solid)
    };
    let props = json!({"preview": s(&png)});
    let Some((srv, dir, id)) = restore_scene("api-restore-broken", crashing, props, &[], |_| {})
    else {
        return;
    };
    let mut c = srv.client();
    wait_for(Duration::from_secs(30), "source.broken", || {
        logs_of(&mut c, "source.broken")
            .into_iter()
            .find(|e| e["id"] == json!(id))
    });
    for o in ["VIRTUAL-1", "VIRTUAL-2"] {
        wait_for(Duration::from_secs(5), "the layer shows it", || {
            (content(&mut c, o) == id).then_some(())
        });
    }
    let shot = srv.path("restore-broken.png");
    c.ok("capture", json!({"target": "out:VIRTUAL-1", "path": s(&shot)}));
    near(png_pixel(&shot, 320, 180), [0, 255, 0], 3, "the preview");
    let file = srv.path("state/liascape/liascape-player/snapshot.json");
    wait_for(Duration::from_secs(5), "a snapshot saving it broken", || {
        let v: Value = serde_json::from_slice(&std::fs::read(&file).ok()?).ok()?;
        let saved = v["outputs"]["VIRTUAL-1"]["content"].as_str()?.to_string();
        (v["sources"][&saved]["path"] == json!(s(&dir)) && v["sources"][&saved]["broken"] == true)
            .then_some(())
    });
    for (name, n, what) in seam_totals(&mut c) {
        assert_eq!(n, 0, "{name}: {n} seam frames, last {what}");
    }
}

/// A restored source that fails with no picture (a video whose file is gone) leaves its layers
/// empty: no content is set, the wait ends (`snapshot.pending_failed`) and the source goes.
#[test]
fn restore_pending_dropped_on_error() {
    let Some(mut srv) = scene_serve(&["--clock", "real"]) else {
        return;
    };
    let clip = srv.path("restore-dead.mp4");
    std::fs::copy(ensure_clip("api_red_3s", RED_3S), &clip).unwrap();
    let mut c = srv.client();
    let id = create_src(&mut c, json!({"path": s(&clip), "loop": true}));
    show_all(&mut c, &id);
    wait_playing(&mut c, &id, 0.3);
    c.ok("quit", json!({}));
    drop(c);
    assert!(srv.wait_exit(Duration::from_secs(30)).is_some(), "quit");
    std::fs::remove_file(&clip).unwrap();
    srv.respawn(&["--clock", "real", "--restore"], &[]);
    let mut c = srv.client();
    let failed = wait_for(Duration::from_secs(10), "snapshot.pending_failed", || {
        for o in ["VIRTUAL-1", "VIRTUAL-2"] {
            assert_eq!(content(&mut c, o), "", "{o} never shows the dead file");
        }
        logs_of(&mut c, "snapshot.pending_failed").into_iter().next()
    });
    std::thread::sleep(Duration::from_millis(300));
    let st = c.ok("state", json!({}));
    for o in ["VIRTUAL-1", "VIRTUAL-2"] {
        assert_eq!(st["graph"][format!("lay:{o}:main")]["content"], json!(""), "{st}");
        assert_eq!(state_output(&st, o)["pending"], Value::Null, "{st}");
    }
    assert!(scene_of(&st, &clip).is_none(), "the dead source is retired ({failed}): {st}");
}

/// A restored source that never gets a picture within the wait's timeout (here shortened by
/// `LIASCAPE_PLAYER_TEST_PENDING_TIMEOUT_MS`) is given up like a failed one: its layers stay
/// empty, `snapshot.pending_timeout` is logged and the source goes.
#[test]
fn restore_pending_times_out() {
    let never = SyntheticSpec {
        load_ms: 20_000,
        ..synth(Pattern::FrameIndex)
    };
    let env = [("LIASCAPE_PLAYER_TEST_PENDING_TIMEOUT_MS", Path::new("1500"))];
    let Some((srv, dir, id)) = restore_scene("api-restore-timeout", never, json!({}), &env, |_| {})
    else {
        return;
    };
    let mut c = srv.client();
    let ev = wait_for(Duration::from_secs(10), "snapshot.pending_timeout", || {
        logs_of(&mut c, "snapshot.pending_timeout")
            .into_iter()
            .find(|e| e["id"] == json!(id))
    });
    // The wait's own clock: it began at the restore, before this test could start one.
    let waited = ev["waited_ms"].as_f64().unwrap_or(0.0);
    assert!(waited >= 1500.0, "not before the timeout: {ev}");
    std::thread::sleep(Duration::from_millis(300));
    let st = c.ok("state", json!({}));
    for o in ["VIRTUAL-1", "VIRTUAL-2"] {
        assert_eq!(st["graph"][format!("lay:{o}:main")]["content"], json!(""), "{st}");
        assert_eq!(state_output(&st, o)["pending"], Value::Null, "{st}");
    }
    assert!(scene_of(&st, &dir).is_none(), "the source is retired: {st}");
}

/// A switch refused while a restored layer waits changes nothing: every layer still waits, and
/// the wait still times out, counted from when it began (`Runtime::start_switch` puts back its
/// start time with the wait).
#[test]
fn restore_pending_outlives_a_refused_switch() {
    let never = SyntheticSpec {
        load_ms: 20_000,
        ..synth(Pattern::FrameIndex)
    };
    let env = [("LIASCAPE_PLAYER_TEST_PENDING_TIMEOUT_MS", Path::new("1500"))];
    let Some((srv, dir, id)) = restore_scene("api-restore-refused", never, json!({}), &env, |_| {})
    else {
        return;
    };
    let mut c = srv.client();
    not_ready_yet(&c.ok("state", json!({})), &id);
    // Refused inside the switch (`Transitions::start`), after the wait was lifted for it.
    let e = c.err(
        "transition",
        json!({"outputs": "out:*", "to": {"kind": "snapshot", "path": "/nowhere"}, "effect_id": null}),
    );
    assert_eq!(e["code"], "unsupported", "{e}");
    let st = c.ok("state", json!({}));
    for o in ["VIRTUAL-1", "VIRTUAL-2"] {
        assert_eq!(state_output(&st, o)["pending"], json!(id), "{o} still waits: {st}");
    }
    let ev = wait_for(Duration::from_secs(10), "snapshot.pending_timeout", || {
        logs_of(&mut c, "snapshot.pending_timeout")
            .into_iter()
            .find(|e| e["id"] == json!(id))
    });
    let waited = ev["waited_ms"].as_f64().unwrap_or(0.0);
    assert!((1500.0..4000.0).contains(&waited), "timed from the restore: {ev}");
    std::thread::sleep(Duration::from_millis(300));
    let st = c.ok("state", json!({}));
    for o in ["VIRTUAL-1", "VIRTUAL-2"] {
        assert_eq!(st["graph"][format!("lay:{o}:main")]["content"], json!(""), "{st}");
        assert_eq!(state_output(&st, o)["pending"], Value::Null, "{st}");
    }
    assert!(scene_of(&st, &dir).is_none(), "the source is retired: {st}");
}

/// A restored scene whose worker dies during its load shows its preview while the next worker
/// loads (as a scene shown before its first frame does): the layer gets it at the preview,
/// before `Ready`, and keeps it once the restarted worker's first frame comes.
#[test]
fn restore_preview_shows_while_the_worker_restarts() {
    let png = common::solid_png("api-restore-restart-preview", [0, 0, 255]);
    let props = json!({"preview": s(&png)});
    let Some((srv, _dir, id)) =
        restore_scene("api-restore-restart", slow_scene(), props, &[], |_| {})
    else {
        return;
    };
    let mut c = srv.client();
    not_ready_yet(&c.ok("state", json!({})), &id);
    let pid = wait_for(Duration::from_secs(10), "the restored scene's worker", || {
        worker_of(&mut c, &id)["pid"].as_u64()
    });
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
    for o in ["VIRTUAL-1", "VIRTUAL-2"] {
        wait_for(Duration::from_secs(5), "the layer shows its preview", || {
            (content(&mut c, o) == id).then_some(())
        });
    }
    let st = c.ok("state", json!({}));
    not_ready_yet(&st, &id);
    let shot = srv.path("restore-restart.png");
    c.ok("capture", json!({"target": "out:VIRTUAL-1", "path": s(&shot)}));
    near(png_pixel(&shot, 320, 180), [0, 0, 255], 3, "the preview");
    wait_for(Duration::from_secs(20), "the restarted worker's first frame", || {
        (c.ok("get", json!({"path": format!("{id}.ready")}))["value"] == json!(true)).then_some(())
    });
    assert_eq!(content(&mut c, "VIRTUAL-1"), id);
    for (name, n, what) in seam_totals(&mut c) {
        assert_eq!(n, 0, "{name}: {n} seam frames, last {what}");
    }
}

/// A snapshot saved in a user pause: the restored layer still gets its content at the source's
/// `Ready` (the first frame comes while paused), and the player stays paused.
#[test]
fn restore_paused_still_shows_first_frame() {
    let paused = |c: &mut Client| {
        c.ok("set", json!({"path": "player.paused", "value": true}));
    };
    let Some((srv, _dir, id)) = restore_scene("api-restore-paused", slow_scene(), json!({}), &[], paused) else {
        return;
    };
    let mut c = srv.client();
    let st = c.ok("state", json!({}));
    not_ready_yet(&st, &id);
    assert_eq!(st["graph"]["player"]["paused"], json!(true), "{}", st["graph"]["player"]);
    assert_eq!(st["graph"]["lay:VIRTUAL-1:main"]["content"], json!(""), "{st}");
    for o in ["VIRTUAL-1", "VIRTUAL-2"] {
        wait_for(Duration::from_secs(20), "the layer shows it", || {
            (content(&mut c, o) == id).then_some(())
        });
    }
    assert_eq!(
        c.ok("get", json!({"path": "player.paused"}))["value"],
        json!(true),
        "still paused"
    );
}

/// `serve` creates NVIDIA's shader cache dir (0700) before its EGL context and mpv's, and logs
/// it at debug level; an uncreatable path is logged and never stops it.
#[test]
fn serve_creates_the_shader_cache_dir() {
    use std::os::unix::fs::MetadataExt;
    const PATH: &str = "__GL_SHADER_DISK_CACHE_PATH";
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    let root = new_root();
    let dir = root.join("cache/nv");
    let srv = Serve::spawn_env(
        root.clone(),
        &["--log-level", "debug"],
        &[(PATH, &dir)],
        Some(serial),
    );
    assert!(dir.is_dir(), "serve didn't create {dir:?}");
    assert_eq!(std::fs::metadata(&dir).unwrap().mode() & 0o7777, 0o700);
    let logs = srv
        .client()
        .ok("logs", json!({"kind_prefix": "gfx.shader_cache_dir"}));
    let evs = logs["events"].as_array().unwrap();
    assert_eq!(evs.len(), 1, "{logs}");
    assert_eq!(evs[0]["created"], json!(true), "{logs}");
    assert_eq!(evs[0]["level"], json!("debug"), "{logs}");
    drop(srv);

    // Through a regular file: can't be created; serve still comes up (`spawn_env` waits for it).
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let root = new_root();
    let file = root.join("file");
    std::fs::write(&file, b"").unwrap();
    let srv = Serve::spawn_env(
        root.clone(),
        &["--log-level", "debug"],
        &[(PATH, &file.join("nv"))],
        Some(serial),
    );
    let logs = srv
        .client()
        .ok("logs", json!({"kind_prefix": "gfx.shader_cache_dir"}));
    let evs = logs["events"].as_array().unwrap();
    assert_eq!(evs.len(), 1, "{logs}");
    assert_eq!(evs[0]["created"], json!(false), "{logs}");
    assert!(evs[0]["error"].as_str().is_some_and(|e| !e.is_empty()), "{logs}");
}

/// The folder this process's own temp root (`lpt-<pid>`, `src/test_tmp.rs`) was made in.
fn run_tmp() -> PathBuf {
    let root = std::env::temp_dir();
    match root.file_name() {
        Some(n) if n.to_string_lossy().starts_with("lpt-") => {
            root.parent().map_or(root.clone(), PathBuf::from)
        }
        _ => root,
    }
}

/// Set in the child [`spawned_serve_never_inherits_the_shader_cache_path`] re-runs this
/// binary as: only then does [`shader_cache_guard_child`] do anything.
const SHADER_CACHE_GUARD_ENV: &str = "LIASCAPE_TEST_SHADER_CACHE_GUARD";

/// A test's players never use the caller's NVIDIA shader cache: on a desktop that sets
/// `__GL_SHADER_DISK_CACHE_PATH` (its real cache), `serve` would create that folder and fill
/// it. Re-runs this binary with the variable naming a missing sentinel and starts `serve`
/// through the common helper there; `serve` creates whatever folder it's given at start-up,
/// so an inherited sentinel would appear.
#[test]
fn spawned_serve_never_inherits_the_shader_cache_path() {
    const PATH: &str = "__GL_SHADER_DISK_CACHE_PATH";
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    let root = new_root();
    let sentinel = root.join("callers-nv");
    let out = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "shader_cache_guard_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(SHADER_CACHE_GUARD_ENV, "1")
        .env(PATH, &sentinel)
        // The child makes its own `lpt-<pid>` root beside this process's, not inside it: its serve's
        // socket path (<root>/liascape-api-<pid>-<n>/run/liascape/liascape-player.sock) passes the 107
        // bytes a unix socket takes once pids have 7 digits and the run's scratch is under /dev/shm.
        .env("TMPDIR", run_tmp())
        .output()
        .expect("re-run this test binary");
    drop(serial);
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(
        !sentinel.exists(),
        "a spawned serve inherited the caller's {PATH} and created {sentinel:?}\n{text}"
    );
    assert!(out.status.success(), "{text}");
    assert!(
        text.contains("SHADER_CACHE_GUARD_SERVED"),
        "the child never started serve: proved nothing\n{text}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// [`spawned_serve_never_inherits_the_shader_cache_path`]'s child: start `serve` the way every
/// test does; it must have made its cache folder in its own root.
#[test]
fn shader_cache_guard_child() {
    if std::env::var_os(SHADER_CACHE_GUARD_ENV).is_none() {
        return;
    }
    // This process's own GL and the workers it spawns directly use the process's folder.
    assert_eq!(
        std::env::var_os("__GL_SHADER_DISK_CACHE_PATH"),
        Some(common::process_shader_cache_dir().into_os_string())
    );
    let Some(srv) = Serve::start() else { return };
    let own = common::shader_cache_dir(&srv.root);
    assert!(own.is_dir(), "serve didn't create its own {own:?}");
    println!("SHADER_CACHE_GUARD_SERVED");
}

// ---- the spare scene worker (`worker::spare`, `docs/player/modules/scene-worker.md`
// § The spare worker)

/// The spare suites' timing: a refill right after a take, retries 50–200 ms apart.
const SPARE_TIMING: &str = "0,3600000,50,200";

/// A stepped scene server whose spare refills at once (`LIASCAPE_PLAYER_SPARE_TIMING`).
fn spare_serve() -> Option<Serve> {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return None;
    }
    Some(Serve::spawn_env(
        new_root(),
        &[],
        &[
            ("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", Path::new("1")),
            ("LIASCAPE_PLAYER_SPARE_TIMING", Path::new(SPARE_TIMING)),
        ],
        Some(serial),
    ))
}

/// The `workers` probe's `spare`.
fn spare_of(c: &mut Client) -> Value {
    c.ok("probe", json!({"name": "workers"}))["spare"].clone()
}

/// Step until a spare other than `not` is up (said `Hello`); its pid.
fn step_until_spare(c: &mut Client, not: Option<u64>) -> u64 {
    for _ in 0..400 {
        c.step(16);
        let sp = spare_of(c);
        if sp["hello"] == json!(true)
            && let Some(p) = sp["pid"].as_u64()
            && Some(p) != not
        {
            assert_eq!(sp["state"], json!("spare"), "{sp}");
            return p;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("no spare worker came up: {}", spare_of(c));
}

/// Step until `id` is ready.
fn step_until_ready(c: &mut Client, id: &str) {
    for _ in 0..400 {
        c.step(16);
        if get(c, &format!("{id}.ready"))["result"]["value"] == json!(true) {
            return;
        }
    }
    panic!("{id} never readied: {}", worker_of(c, id));
}

/// Live (not zombie) `liascape-scene-worker` children of `parent`.
fn scene_worker_children(parent: u64) -> Vec<u64> {
    std::fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u64>().ok())
        .filter(|pid| {
            let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
                return false;
            };
            let Some((comm, rest)) = stat.split_once(") ") else {
                return false;
            };
            let f: Vec<&str> = rest.split_whitespace().collect();
            comm.ends_with("liascape-scene-")
                && f.first().is_some_and(|s| *s != "Z" && *s != "X")
                && f.get(1).and_then(|p| p.parse::<u64>().ok()) == Some(parent)
        })
        .collect()
}

/// `player.scene_spare`: no spare while off, nor before a scene played; after the first scene
/// one spare comes up (probe `workers` → `spare`, state `spare`); an S→S transition's B takes it
/// (the same process plays B: `spares_taken` 1, `worker.adopted`) and a new spare follows — never
/// two; off reaps it at once, on brings it back; `stop` reaps it and no spare comes until a
/// scene plays again.
#[test]
fn spare_worker_is_taken_by_the_next_scene_and_replaced() {
    let Some(srv) = spare_serve() else { return };
    let mut c = srv.client();
    let server = c.ok("hello", json!({}))["pid"].as_u64().unwrap();
    c.step(16);
    let sp = spare_of(&mut c);
    assert_eq!((sp["state"].clone(), sp["why"].clone()), (json!("none"), json!("off")), "{sp}");
    c.ok("set", json!({"path": "player.scene_spare", "value": true}));
    for _ in 0..5 {
        c.step(16);
        std::thread::sleep(Duration::from_millis(25));
    }
    let sp = spare_of(&mut c);
    assert_eq!(sp["why"], json!("scenes not in use"), "no scene yet: {sp}");
    assert_eq!(sp["spawned"], json!(0), "{sp}");

    let a = create_scene(&mut c, "spare-a", &synth(Pattern::FrameIndex), json!({}));
    show_all(&mut c, &a);
    step_until_ready(&mut c, &a);
    let a_pid = worker_of(&mut c, &a)["pid"].as_u64().unwrap();
    assert_eq!(worker_of(&mut c, &a)["spares_taken"], json!(0), "the first scene starts cold");
    let p = step_until_spare(&mut c, None);
    assert_ne!(p, a_pid);

    // S→S: B takes the spare.
    c.ok("subscribe", json!({"topics": ["transition."]}));
    let spec_b = SyntheticSpec {
        pattern: Pattern::Solid,
        rgb: [30, 160, 220],
        ..SyntheticSpec::default()
    };
    let dir_b = common::synthetic_scene("spare-b", &spec_b);
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"kind": "scene", "path": s(&dir_b)},
               "effect_id": "fade", "duration_ms": 200}),
    );
    let b = r["to"].as_str().unwrap().to_string();
    let corr = r["corr"].as_str().unwrap().to_string();
    c.step_until_event(16, 600, "transition.done", &corr);
    let wb = worker_of(&mut c, &b);
    assert_eq!(wb["pid"].as_u64(), Some(p), "B plays in the spare: {wb}");
    assert_eq!(wb["spares_taken"], json!(1), "{wb}");
    assert_eq!(wb["state"], json!("running"), "{wb}");
    // One worker for both outputs: each shows B.
    for (conn, x, y) in [("VIRTUAL-1", 320, 180), ("VIRTUAL-2", 160, 90)] {
        let shot = srv.path(&format!("spare-b-{conn}.png"));
        c.ok("capture", json!({"target": format!("out:{conn}"), "path": s(&shot)}));
        near(png_pixel(&shot, x, y), [30, 160, 220], 2, &format!("B on {conn}"));
    }
    let adopted = logs_of(&mut c, "worker.adopted");
    assert!(
        adopted.iter().any(|e| e["pid"] == json!(p) && e["id"] == json!(b)),
        "{adopted:?}"
    );
    let p2 = step_until_spare(&mut c, Some(p));
    let sp = spare_of(&mut c);
    assert_eq!((sp["spawned"].clone(), sp["adopted"].clone()), (json!(2), json!(1)), "{sp}");
    // Never two: B's worker and one spare (A's worker went with A).
    wait_for(Duration::from_secs(3), "A's worker to go", || {
        (!pid_alive(a_pid)).then_some(())
    });
    let settle = |c: &mut Client| {
        for _ in 0..10 {
            c.step(16);
            std::thread::sleep(Duration::from_millis(25));
        }
    };
    settle(&mut c);
    let workers_are = |want: &[u64]| {
        let mut kids = scene_worker_children(server);
        kids.sort();
        let mut want = want.to_vec();
        want.sort();
        assert_eq!(kids, want, "the scene's worker + one spare, nothing else");
    };
    workers_are(&[p, p2]);

    // S→V: the spare waits on through a stretch with no scene (scenes are still in use).
    let clip = ensure_clip("tr_blue_10s", BLUE_10S);
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"path": s(&clip), "loop": true},
               "effect_id": "fade", "duration_ms": 200}),
    );
    let corr = r["corr"].as_str().unwrap().to_string();
    c.step_until_event(16, 600, "transition.done", &corr);
    wait_for(Duration::from_secs(3), "B's worker to go", || {
        (!pid_alive(p)).then_some(())
    });
    settle(&mut c);
    let sp = spare_of(&mut c);
    assert_eq!((sp["state"].clone(), sp["pid"].clone()), (json!("spare"), json!(p2)), "{sp}");
    workers_are(&[p2]);

    // V→S: C takes the same spare; a new one follows.
    let spec_c = SyntheticSpec {
        pattern: Pattern::Solid,
        rgb: [220, 90, 30],
        ..SyntheticSpec::default()
    };
    let dir_c = common::synthetic_scene("spare-c", &spec_c);
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"kind": "scene", "path": s(&dir_c)},
               "effect_id": "fade", "duration_ms": 200}),
    );
    let sc = r["to"].as_str().unwrap().to_string();
    let corr = r["corr"].as_str().unwrap().to_string();
    c.step_until_event(16, 600, "transition.done", &corr);
    let wc = worker_of(&mut c, &sc);
    assert_eq!(wc["pid"].as_u64(), Some(p2), "C plays in the spare: {wc}");
    assert_eq!(wc["spares_taken"], json!(1), "{wc}");
    let shot = srv.path("spare-c.png");
    c.ok("capture", json!({"target": "out:VIRTUAL-1", "path": s(&shot)}));
    near(png_pixel(&shot, 320, 180), [220, 90, 30], 2, "C on screen");
    let p2b = step_until_spare(&mut c, Some(p2));
    settle(&mut c);
    // The GPU budget reads the adopted worker's GPU times like any worker's.
    let wc = worker_of(&mut c, &sc);
    assert!(wc["gpu_ms_p50"].is_number(), "no GPU times from the adopted worker: {wc}");
    workers_are(&[p2, p2b]);
    assert!(logs_of(&mut c, "worker.restart").is_empty());
    let p2 = p2b;

    // Off: reaped at once. On: back.
    c.ok("set", json!({"path": "player.scene_spare", "value": false}));
    c.step(16);
    let sp = spare_of(&mut c);
    assert_eq!((sp["state"].clone(), sp["why"].clone()), (json!("none"), json!("off")), "{sp}");
    wait_for(Duration::from_secs(2), "the spare to go", || {
        (!pid_alive(p2)).then_some(())
    });
    c.ok("set", json!({"path": "player.scene_spare", "value": true}));
    let p3 = step_until_spare(&mut c, Some(p2));

    // `stop`: reaped; nothing plays, so no spare until a scene does.
    c.ok("stop", json!({}));
    for _ in 0..10 {
        c.step(16);
        std::thread::sleep(Duration::from_millis(25));
    }
    let sp = spare_of(&mut c);
    assert_eq!(sp["state"], json!("none"), "{sp}");
    assert_eq!(sp["in_use"], json!(false), "{sp}");
    wait_for(Duration::from_secs(2), "the spare to go at the stop", || {
        (!pid_alive(p3)).then_some(())
    });
    assert_eq!(crash_files(&srv), 0);
}

/// A rotation tells the spare what comes (`Programs::rotation_scenes`): a video-only one starts
/// none; an edit that adds a scene starts one with no scene ever played, and the rotation's first
/// scene takes it; an edit that removes the last scene keeps it while that scene still shows and
/// reaps it the moment the rotation moves on to a video; the setting off still reaps it.
#[test]
fn spare_worker_follows_the_scenes_in_the_rotation() {
    let Some(srv) = spare_serve() else { return };
    let mut c = srv.client();
    c.ok("set", json!({"path": "player.scene_spare", "value": true}));
    c.ok("subscribe", json!({"topics": ["program."]}));
    let clip = ensure_clip("frame_index_120", ClipSpec::FrameIndex { frames: 120 });
    let video = json!({"path": s(&clip)});
    let mut spec = synth(Pattern::Solid);
    spec.rgb = [40, 200, 90];
    let dir = common::synthetic_scene("spare-rot", &spec);
    let scene = json!({"path": s(&dir), "props": {"kind": "scene"}});
    let steps = |c: &mut Client, n: usize| {
        for _ in 0..n {
            c.step(16);
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let scene_src = |c: &mut Client| {
        let st = c.ok("state", json!({}));
        st["graph"].as_object().and_then(|g| {
            g.iter()
                .find(|(_, n)| n["kind"] == json!("scene") && n["path"] == json!(s(&dir)))
                .map(|(id, _)| id.clone())
        })
    };

    // A video-only rotation, its video playing: no spare.
    c.ok(
        "create",
        json!({"kind": "program", "id": "prog:main",
               "props": {"items": [video.clone()], "seed": 1, "interval_ms": 3_600_000}}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    steps(&mut c, 30);
    let sp = spare_of(&mut c);
    assert_eq!(sp["state"], json!("none"), "{sp}");
    assert_eq!(sp["why"], json!("no scene in the rotation"), "{sp}");
    assert_eq!(sp["spawned"], json!(0), "{sp}");

    // An edit adds a scene: a spare, before any scene played.
    c.ok("set", json!({"path": "prog:main.items", "value": [video.clone(), scene.clone()]}));
    let p = step_until_spare(&mut c, None);
    assert_eq!(scene_src(&mut c), None, "no scene played yet");
    assert_eq!(spare_of(&mut c)["rotation_scenes"], json!(true));

    // The rotation's first scene takes it; a new one follows.
    c.ok("program.next", json!({"id": "prog:main"}));
    let sc = wait_for(Duration::from_secs(10), "the rotation's scene", || {
        c.step(16);
        scene_src(&mut c)
    });
    step_until_ready(&mut c, &sc);
    let w = worker_of(&mut c, &sc);
    assert_eq!(w["pid"].as_u64(), Some(p), "the first scene plays in the spare: {w}");
    assert_eq!(w["spares_taken"], json!(1), "{w}");
    let p2 = step_until_spare(&mut c, Some(p));

    // The last scene leaves the rotation while it still shows: kept…
    c.ok("set", json!({"path": "prog:main.items", "value": [video.clone()]}));
    steps(&mut c, 10);
    let sp = spare_of(&mut c);
    assert_eq!((sp["state"].clone(), sp["pid"].clone()), (json!("spare"), json!(p2)), "{sp}");
    // …and reaped at once when the rotation moves on to its video (no 30 min idle wait: the
    // suite's idle_after is an hour).
    c.ok("program.next", json!({"id": "prog:main"}));
    wait_for(Duration::from_secs(10), "the scene to go", || {
        c.step(16);
        scene_src(&mut c).is_none().then_some(())
    });
    steps(&mut c, 5);
    let sp = spare_of(&mut c);
    assert_eq!((sp["state"].clone(), sp["why"].clone()), (json!("none"), json!("no scene in the rotation")), "{sp}");
    wait_for(Duration::from_secs(2), "the spare to go", || {
        (!pid_alive(p2)).then_some(())
    });

    // Added back: one again. Off reaps it; on brings it back.
    c.ok("set", json!({"path": "prog:main.items", "value": [video.clone(), scene.clone()]}));
    let p3 = step_until_spare(&mut c, Some(p2));
    c.ok("set", json!({"path": "player.scene_spare", "value": false}));
    c.step(16);
    assert_eq!(spare_of(&mut c)["why"], json!("off"));
    wait_for(Duration::from_secs(2), "the spare to go when off", || {
        (!pid_alive(p3)).then_some(())
    });
    c.ok("set", json!({"path": "player.scene_spare", "value": true}));
    let p4 = step_until_spare(&mut c, Some(p3));

    // `stop` ends the rotation and reaps it.
    c.ok("stop", json!({}));
    steps(&mut c, 10);
    let sp = spare_of(&mut c);
    assert_eq!(sp["state"], json!("none"), "{sp}");
    assert_eq!(sp["rotation_scenes"], json!(null), "{sp}");
    wait_for(Duration::from_secs(2), "the spare to go at the stop", || {
        (!pid_alive(p4)).then_some(())
    });
    assert_eq!(crash_files(&srv), 0);
}

/// A real-clock scene server whose prewarm settles in 100 ms and whose prewarm builds take 1.5 s
/// (`prewarm_sleep_ms`), long enough for an apply to start beside one. Its VRAM reading is a fake
/// card with 6000 MiB free (a prewarm needs a reading: no reading, no prewarm). `nv`: its NVIDIA
/// shader cache folder (part of a warm mark's key: two players that share it share their warm
/// scenes).
fn prewarm_serve(nv: &Path) -> Option<Serve> {
    prewarm_serve_timed(nv, "100,20000")
}

/// [`prewarm_serve`] with the prewarm's `timing` (`LIASCAPE_PLAYER_PREWARM_TIMING`: settle and
/// limit, ms).
fn prewarm_serve_timed(nv: &Path, timing: &str) -> Option<Serve> {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return None;
    }
    std::fs::create_dir_all(nv).unwrap();
    let root = new_root();
    let file = root.join("vram.json");
    write_vram(&file, 6000.0, &[]);
    let probe = PathBuf::from(format!("fake:{}", file.display()));
    Some(Serve::spawn_env(
        root,
        &["--clock", "real"],
        &[
            (liascape_player::gfx::shader_cache::PATH_ENV, nv),
            ("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", Path::new("1")),
            ("LIASCAPE_PLAYER_VRAM_PROBE", &probe),
            ("LIASCAPE_PLAYER_VRAM_TIMING", Path::new(VRAM_TIMING)),
            ("LIASCAPE_PLAYER_PREWARM_TIMING", Path::new(timing)),
            ("LIASCAPE_SCENE_WORKER_TEST", Path::new("prewarm_sleep_ms:1500")),
        ],
        Some(serial),
    ))
}

/// Wait (real clock) until `name` events for `path` number `n`; every event received is kept in
/// `seen`.
fn until_prewarm(c: &mut Client, seen: &mut Vec<Value>, name: &str, path: &str, n: usize) {
    let t = Instant::now();
    loop {
        seen.extend(c.drain_events());
        if seen.iter().filter(|e| e["event"] == name && e["path"] == json!(path)).count() >= n {
            return;
        }
        assert!(t.elapsed() < Duration::from_secs(20), "no {name} ×{n} for {path}: {seen:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The prewarm (`worker::prewarm`): a rotation's scene items are built ahead of their first
/// apply, hidden, one at a time and once each (`worker.prewarm_done`, `warm: false`), before any
/// of them plays; `scene.prewarm` asks for another and refuses one asked for already. A prewarm
/// running when a scene apply starts is stopped at once (`worker.prewarm_stopped`) and runs again
/// once the apply is done; while the player is paused none starts. A new player asked for a scene
/// built before finds its warm mark and ends at once (`warm: true`).
#[test]
fn prewarm_builds_scenes_ahead_and_yields_to_an_apply() {
    // one NVIDIA cache folder for both players below
    let nv = std::env::temp_dir().join(format!("liascape-api-pw-nv-{}", std::process::id()));
    let Some(srv) = prewarm_serve(&nv) else { return };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["worker."]}));
    let mut spec = synth(Pattern::Solid);
    spec.rgb = [40, 200, 90];
    let a = common::synthetic_scene("pw-a", &spec);
    let b = common::synthetic_scene("pw-b", &spec);
    let (a, b) = (s(&a), s(&b));
    c.ok(
        "create",
        json!({"kind": "program", "id": "prog:main",
               "props": {"items": [
                   {"path": a, "props": {"kind": "scene"}},
                   {"path": b, "props": {"kind": "scene", "scene_props": {"x": 1}}}],
                   "interval_ms": 3_600_000}}),
    );
    let mut seen = Vec::new();
    until_prewarm(&mut c, &mut seen, "worker.prewarm_done", &a, 1);
    until_prewarm(&mut c, &mut seen, "worker.prewarm_done", &b, 1);
    let order: Vec<(String, String)> = seen
        .iter()
        .filter(|e| {
            e["event"] == json!("worker.prewarm_started") || e["event"] == json!("worker.prewarm_done")
        })
        .map(|e| {
            let k = |f: &str| e[f].as_str().unwrap().to_string();
            (k("event"), k("path"))
        })
        .collect();
    let ev = |k: &str, p: &str| ("worker.prewarm_".to_string() + k, p.to_string());
    assert_eq!(
        order,
        vec![ev("started", &a), ev("done", &a), ev("started", &b), ev("done", &b)],
        "one at a time, once each"
    );
    for e in seen.iter().filter(|e| e["event"] == json!("worker.prewarm_done")) {
        assert_eq!(e["warm"], json!(false), "built, not found warm: {e}");
    }
    let state = c.ok("state", json!({}));
    let graph = state["graph"].as_object().unwrap();
    let sources = graph.values().filter(|n| n["kind"] == json!("scene")).count();
    assert_eq!(sources, 0, "built hidden: no scene source, nothing shown");
    assert_eq!(c.ok("scene.prewarm", json!({"path": a}))["queued"], json!(false), "asked once");

    // One asked for by the verb, still building when an apply starts: stopped at once…
    let d = common::synthetic_scene("pw-d", &spec);
    let d = s(&d);
    assert_eq!(c.ok("scene.prewarm", json!({"path": d}))["queued"], json!(true));
    until_prewarm(&mut c, &mut seen, "worker.prewarm_started", &d, 1);
    let pid = seen
        .iter()
        .find(|e| e["event"] == json!("worker.prewarm_started") && e["path"] == json!(d))
        .and_then(|e| e["pid"].as_u64())
        .unwrap();
    let e = create_scene(&mut c, "pw-e", &synth(Pattern::FrameIndex), json!({}));
    show_all(&mut c, &e);
    until_prewarm(&mut c, &mut seen, "worker.prewarm_stopped", &d, 1);
    // stopped before the apply's own worker starts, never beside it
    let at = |seen: &[Value], f: &dyn Fn(&Value) -> bool| seen.iter().position(|v| f(v));
    wait_for(Duration::from_secs(5), "the apply's worker", || {
        seen.extend(c.drain_events());
        at(&seen, &|v| v["event"] == json!("worker.spawned") && v["id"] == json!(e)).map(|_| ())
    });
    let stopped = at(&seen, &|v| v["event"] == json!("worker.prewarm_stopped")).unwrap();
    let spawned =
        at(&seen, &|v| v["event"] == json!("worker.spawned") && v["id"] == json!(e)).unwrap();
    assert!(stopped < spawned, "the apply's worker started beside the prewarm: {seen:?}");
    wait_for(Duration::from_secs(3), "the stopped prewarm to go", || {
        (!pid_alive(pid)).then_some(())
    });
    wait_for(Duration::from_secs(10), "the apply's first frame", || {
        (get(&mut c, &format!("{e}.ready"))["result"]["value"] == json!(true)).then_some(())
    });
    // …and built once nothing competes
    until_prewarm(&mut c, &mut seen, "worker.prewarm_done", &d, 1);
    let started_after_stop = seen
        .iter()
        .skip_while(|e| e["event"] != json!("worker.prewarm_stopped"))
        .filter(|e| e["event"] == json!("worker.prewarm_started") && e["path"] == json!(d))
        .count();
    assert_eq!(started_after_stop, 1, "asked again after the apply: {seen:?}");

    // The player paused (the user, or a game covering it): nothing builds until it plays again.
    c.ok("set", json!({"path": "player.paused", "value": true}));
    let f = common::synthetic_scene("pw-f", &spec);
    let f = s(&f);
    assert_eq!(c.ok("scene.prewarm", json!({"path": f}))["queued"], json!(true));
    std::thread::sleep(Duration::from_millis(1000));
    seen.extend(c.drain_events());
    assert!(
        !seen
            .iter()
            .any(|e| e["event"] == json!("worker.prewarm_started") && e["path"] == json!(f)),
        "built while paused: {seen:?}"
    );
    let pw = c.ok("probe", json!({"name": "workers"}))["prewarm"].clone();
    assert_eq!(pw["why"], json!("the player is paused"), "{pw}");
    c.ok("set", json!({"path": "player.paused", "value": false}));
    until_prewarm(&mut c, &mut seen, "worker.prewarm_done", &f, 1);

    // A shown scene's path changes (a new worker for it, no routing change): the prewarm goes
    // first.
    let g = s(&common::synthetic_scene("pw-g", &spec)).to_string();
    assert_eq!(c.ok("scene.prewarm", json!({"path": g}))["queued"], json!(true));
    until_prewarm(&mut c, &mut seen, "worker.prewarm_started", &g, 1);
    let spawns = |seen: &[Value]| {
        seen.iter()
            .enumerate()
            .filter(|(_, v)| v["event"] == json!("worker.spawned") && v["id"] == json!(e))
            .map(|(i, _)| i)
            .collect::<Vec<_>>()
    };
    let before = spawns(&seen).len();
    let other = common::synthetic_scene("pw-e2", &synth(Pattern::FrameIndex));
    c.ok("set", json!({"path": format!("{e}.path"), "value": s(&other)}));
    until_prewarm(&mut c, &mut seen, "worker.prewarm_stopped", &g, 1);
    wait_for(Duration::from_secs(5), "the new path's worker", || {
        seen.extend(c.drain_events());
        (spawns(&seen).len() > before).then_some(())
    });
    let stopped = seen
        .iter()
        .position(|v| v["event"] == json!("worker.prewarm_stopped") && v["path"] == json!(g))
        .unwrap();
    assert!(stopped < spawns(&seen)[before], "the new worker started beside the prewarm: {seen:?}");
    until_prewarm(&mut c, &mut seen, "worker.prewarm_done", &g, 1);

    let pw = c.ok("probe", json!({"name": "workers"}))["prewarm"].clone();
    let counts = (pw["built"].clone(), pw["stopped"].clone(), pw["failed"].clone());
    assert_eq!(counts, (json!(5), json!(2), json!(0)), "{pw}");
    assert_eq!(crash_files(&srv), 0);
    drop(c);
    drop(srv);

    // A new player: the scenes built before are warm (their marks), ended before any work.
    let srv = prewarm_serve(&nv).unwrap();
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["worker.prewarm"]}));
    let mut seen = Vec::new();
    assert_eq!(c.ok("scene.prewarm", json!({"path": d}))["queued"], json!(true));
    until_prewarm(&mut c, &mut seen, "worker.prewarm_done", &d, 1);
    let done = seen.iter().find(|e| e["event"] == json!("worker.prewarm_done")).unwrap();
    // the worker's own word that it found the mark (no build: no `build_ms`)
    assert_eq!((&done["warm"], &done["build_ms"]), (&json!(true), &Value::Null), "{done}");
}

/// A playing scene whose worker crashes and restarts while a prewarm builds: the restart's load
/// is foreground work, so the prewarm is stopped (and asked for again), never left beside it.
#[test]
fn a_crash_restart_stops_a_running_prewarm() {
    let nv = std::env::temp_dir().join(format!("liascape-api-pwc-nv-{}", std::process::id()));
    let Some(srv) = prewarm_serve(&nv) else { return };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["worker."]}));
    let crashing = SyntheticSpec {
        crash_after_ms: Some(1000),
        ..synth(Pattern::Solid)
    };
    let e = create_scene(&mut c, "pwc-e", &crashing, json!({}));
    show_all(&mut c, &e);
    wait_for(Duration::from_secs(10), "the scene's first frame", || {
        (get(&mut c, &format!("{e}.ready"))["result"]["value"] == json!(true)).then_some(())
    });
    let d = s(&common::synthetic_scene("pwc-d", &synth(Pattern::Solid))).to_string();
    assert_eq!(c.ok("scene.prewarm", json!({"path": d}))["queued"], json!(true));
    let mut seen = Vec::new();
    // the build takes 1.5 s (`prewarm_sleep_ms`): the crash comes while it runs
    wait_prewarm(&mut c, &mut seen, "worker.prewarm_started", &d, Duration::from_secs(5));
    wait_for(Duration::from_secs(5), "the scene's restart", || {
        seen.extend(c.drain_events());
        seen.iter()
            .any(|v| v["event"] == json!("worker.restart") && v["id"] == json!(e))
            .then_some(())
    });
    let three = Duration::from_secs(3);
    let stopped = wait_prewarm(&mut c, &mut seen, "worker.prewarm_stopped", &d, three);
    let restart = seen.iter().position(|v| v["event"] == json!("worker.restart")).unwrap();
    let at = seen.iter().position(|v| *v == stopped).unwrap();
    let done = seen
        .iter()
        .position(|v| v["event"] == json!("worker.prewarm_done") && v["path"] == json!(d));
    assert!(done.is_none_or(|i| i > at), "built on through the restart: {seen:?}");
    assert!(at > restart, "{seen:?}");
}

/// A prewarm past its time limit is killed and failed, the reason in the event's `error` (as
/// every failure says it; `why` is a stop's).
#[test]
fn a_prewarm_over_its_time_limit_fails_with_the_reason() {
    let nv = std::env::temp_dir().join(format!("liascape-api-pwl-nv-{}", std::process::id()));
    // builds take 1.5 s (`prewarm_sleep_ms`), the limit is 500 ms
    let Some(srv) = prewarm_serve_timed(&nv, "100,500") else { return };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["worker.prewarm"]}));
    let mut spec = synth(Pattern::Solid);
    spec.rgb = [40, 200, 90];
    let a = s(&common::synthetic_scene("pwl-a", &spec)).to_string();
    assert_eq!(c.ok("scene.prewarm", json!({"path": a}))["queued"], json!(true));
    let mut seen = Vec::new();
    let ten = Duration::from_secs(10);
    let failed = wait_prewarm(&mut c, &mut seen, "worker.prewarm_failed", &a, ten);
    assert_eq!(failed["error"], json!("over the time limit"), "{failed}");
}

/// The prewarm fails closed: with no VRAM reading none starts (`why: no VRAM reading`) — no reader
/// on the machine (`LIASCAPE_PLAYER_VRAM_PROBE=none`), or a reader with nothing to read (the fake
/// card's file missing); once a reading comes, it starts.
#[test]
fn prewarm_needs_a_vram_reading() {
    let mut spec = synth(Pattern::Solid);
    spec.rgb = [40, 200, 90];
    let why = |c: &mut Client| c.ok("probe", json!({"name": "workers"}))["prewarm"]["why"].clone();
    {
        let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        if !can_run() {
            return;
        }
        let srv = Serve::spawn_env(
            new_root(),
            &["--clock", "real"],
            &[
                ("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", Path::new("1")),
                ("LIASCAPE_PLAYER_VRAM_PROBE", Path::new("none")),
                ("LIASCAPE_PLAYER_PREWARM_TIMING", Path::new("100,20000")),
            ],
            Some(serial),
        );
        let mut c = srv.client();
        c.ok("subscribe", json!({"topics": ["worker.prewarm"]}));
        let mut seen = Vec::new();
        let a = s(&common::synthetic_scene("pwr-a", &spec)).to_string();
        assert_eq!(c.ok("scene.prewarm", json!({"path": a}))["queued"], json!(true));
        no_prewarm(&mut c, &mut seen, "worker.prewarm_started", &a, Duration::from_millis(1500));
        assert_eq!(why(&mut c), json!("no VRAM reading"), "no reader");
    }
    let Some((srv, file)) =
        vram_serve_with(&[("LIASCAPE_PLAYER_PREWARM_TIMING", Path::new("100,20000"))])
    else {
        return;
    };
    std::fs::remove_file(&file).unwrap();
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["worker.prewarm"]}));
    let mut seen = Vec::new();
    let b = s(&common::synthetic_scene("pwr-b", &spec)).to_string();
    assert_eq!(c.ok("scene.prewarm", json!({"path": b}))["queued"], json!(true));
    no_prewarm(&mut c, &mut seen, "worker.prewarm_started", &b, Duration::from_millis(1500));
    assert_eq!(why(&mut c), json!("no VRAM reading"), "a reader with nothing to read");
    write_vram(&file, 6000.0, &[]);
    wait_prewarm(&mut c, &mut seen, "worker.prewarm_done", &b, Duration::from_secs(10));
}

/// Wait (real clock, ≤ `limit`) for a `name` event about `path`; everything received is kept.
fn wait_prewarm(
    c: &mut Client,
    seen: &mut Vec<Value>,
    name: &str,
    path: &str,
    limit: Duration,
) -> Value {
    let t = Instant::now();
    loop {
        seen.extend(c.drain_events());
        if let Some(e) = seen.iter().find(|e| e["event"] == name && e["path"] == json!(path)) {
            return e.clone();
        }
        assert!(t.elapsed() < limit, "no {name} for {path} within {limit:?}: {seen:?}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// No `name` event about `path` arrives for `d` (real clock).
fn no_prewarm(c: &mut Client, seen: &mut Vec<Value>, name: &str, path: &str, d: Duration) {
    std::thread::sleep(d);
    seen.extend(c.drain_events());
    assert!(
        !seen.iter().any(|e| e["event"] == name && e["path"] == json!(path)),
        "{name} for {path}: {seen:?}"
    );
}

/// The prewarm's memory bound (`Runtime::prewarm_vram`): one starts only when the low-VRAM
/// guard's reading leaves free VRAM, less its reserve, of at least the scene's need + 512 MiB —
/// the guess for a scene never measured (1024 MiB: 1500 free is too little, 1600 enough), the
/// most a played scene's worker was measured at (3000 MiB: 3400 too little, 3600 enough). A
/// finished prewarm keeps nothing: its process is gone and the pool holds no pid.
#[test]
fn prewarm_waits_for_video_memory() {
    let Some((srv, file)) = vram_serve_with(&[
        ("LIASCAPE_PLAYER_PREWARM_TIMING", Path::new("100,20000")),
    ]) else {
        return;
    };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["worker.prewarm", "vram."]}));
    let mut seen = Vec::new();
    let mut spec = synth(Pattern::Solid);
    spec.rgb = [40, 200, 90];
    let prewarm_of = |c: &mut Client| c.ok("probe", json!({"name": "workers"}))["prewarm"].clone();

    // never measured: the guess
    write_vram(&file, 1500.0, &[]);
    let a = s(&common::synthetic_scene("pwv-a", &spec)).to_string();
    assert_eq!(c.ok("scene.prewarm", json!({"path": a}))["queued"], json!(true));
    no_prewarm(&mut c, &mut seen, "worker.prewarm_started", &a, Duration::from_millis(1500));
    let pw = prewarm_of(&mut c);
    assert_eq!(pw["why"], json!("not enough video memory"), "{pw}");
    let vram = (&pw["vram"]["room_mib"], &pw["vram"]["need_mib"]);
    assert_eq!(vram, (&json!(1500.0), &json!(1024.0)), "{pw}");
    write_vram(&file, 1600.0, &[]);
    let five = Duration::from_secs(5);
    let started = wait_prewarm(&mut c, &mut seen, "worker.prewarm_started", &a, five);
    wait_prewarm(&mut c, &mut seen, "worker.prewarm_done", &a, Duration::from_secs(10));
    // nothing kept: the process is gone and the pool holds no pid
    let pid = started["pid"].as_u64().unwrap();
    wait_for(Duration::from_secs(2), "the prewarm's process to go", || {
        (!pid_alive(pid)).then_some(())
    });
    assert!(!Path::new(&format!("/proc/{pid}")).exists(), "reaped, not a zombie");
    let pw = prewarm_of(&mut c);
    assert_eq!((&pw["state"], &pw["pid"]), (&json!("idle"), &Value::Null), "{pw}");

    // measured: a scene that played, its worker seen at 3000 MiB
    write_vram(&file, 6000.0, &[]);
    let b_dir = common::synthetic_scene("pwv-b", &spec);
    let b = s(&b_dir);
    let sb = c.ok("create", json!({"kind": "source", "props": {"kind": "scene", "path": b}}))["id"]
        .as_str()
        .unwrap()
        .to_string();
    show_all(&mut c, &sb);
    wait_playing(&mut c, &sb, 0.5);
    let wpid = worker_of(&mut c, &sb)["pid"].as_u64().unwrap();
    write_vram(&file, 6000.0, &[(wpid, 3000.0)]);
    wait_for(Duration::from_secs(3), "the scene's VRAM to be measured", || {
        let v = vram_probe(&mut c);
        let scenes = v["scenes"].as_array().cloned().unwrap_or_default();
        scenes
            .iter()
            .any(|w| w["id"] == json!(sb) && w["used_mib"] == json!(3000.0))
            .then_some(())
    });
    c.ok("destroy", json!({"id": sb}));
    write_vram(&file, 3400.0, &[]);
    // asked once the guard read it: a prewarm is judged by the guard's newest reading
    wait_for(Duration::from_secs(3), "the guard to read 3400 MiB free", || {
        (vram_probe(&mut c)["sample"]["free_mib"] == json!(3400.0)).then_some(())
    });
    assert_eq!(c.ok("scene.prewarm", json!({"path": b}))["queued"], json!(true));
    no_prewarm(&mut c, &mut seen, "worker.prewarm_started", &b, Duration::from_millis(1500));
    let pw = prewarm_of(&mut c);
    assert_eq!(pw["vram"]["need_mib"], json!(3000.0), "its measured need: {pw}");
    write_vram(&file, 3600.0, &[]);
    wait_prewarm(&mut c, &mut seen, "worker.prewarm_done", &b, Duration::from_secs(10));
}

/// A scene never played is judged by its package's estimate (`scene::vram_estimate`), not the
/// 1024 MiB guess for a scene: a heavy one (its layers and canvas well over 1 GiB) waits at 1600 MiB
/// free, which the guess would let through, until its estimate + 512 MiB is free; a light one
/// starts at 1000 MiB free, which the guess would hold back. A package with no estimate (the other
/// synthetic scenes' placeholder) keeps the guess (`prewarm_waits_for_video_memory`).
#[test]
fn prewarm_judges_an_unplayed_scene_by_its_estimate() {
    let Some((srv, file)) = vram_serve_with(&[
        ("LIASCAPE_PLAYER_PREWARM_TIMING", Path::new("100,20000")),
    ]) else {
        return;
    };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["worker.prewarm", "vram."]}));
    let mut seen = Vec::new();
    let mut spec = synth(Pattern::Solid);
    spec.rgb = [200, 40, 90];

    let heavy_dir = common::synthetic_scene("pwe-heavy", &spec);
    let heavy_need = common::give_estimated_package(&heavy_dir, (4096, 4096), &[(4096, 4096); 6]);
    assert!(heavy_need > 1600.0 - 512.0 + 50.0, "the fixture is heavier than the guess: {heavy_need}");
    let heavy = s(&heavy_dir).to_string();
    write_vram(&file, 1600.0, &[]);
    wait_for(Duration::from_secs(3), "the guard to read 1600 MiB free", || {
        (vram_probe(&mut c)["sample"]["free_mib"] == json!(1600.0)).then_some(())
    });
    assert_eq!(c.ok("scene.prewarm", json!({"path": heavy}))["queued"], json!(true));
    no_prewarm(&mut c, &mut seen, "worker.prewarm_started", &heavy, Duration::from_millis(1500));
    // judged once the estimate is read (later on a loaded machine), never started before it
    let pw = estimate_verdict(&mut c, &mut seen, &heavy);
    let shown = pw["vram"]["need_mib"].as_f64().unwrap_or(0.0);
    assert!((shown - heavy_need).abs() < 0.5, "the estimate ({heavy_need}), not the guess: {pw}");
    assert_eq!(pw["vram"]["need_by"], json!("estimate"), "{pw}");
    write_vram(&file, heavy_need + 512.0 + 100.0, &[]);
    wait_prewarm(&mut c, &mut seen, "worker.prewarm_done", &heavy, Duration::from_secs(10));

    let light_dir = common::synthetic_scene("pwe-light", &spec);
    let light_need = common::give_estimated_package(&light_dir, (640, 360), &[(640, 360)]);
    assert!(light_need + 512.0 < 1000.0, "the fixture is lighter than the guess: {light_need}");
    let light = s(&light_dir).to_string();
    write_vram(&file, 1000.0, &[]);
    wait_for(Duration::from_secs(3), "the guard to read 1000 MiB free", || {
        (vram_probe(&mut c)["sample"]["free_mib"] == json!(1000.0)).then_some(())
    });
    assert_eq!(c.ok("scene.prewarm", json!({"path": light}))["queued"], json!(true));
    wait_prewarm(&mut c, &mut seen, "worker.prewarm_done", &light, Duration::from_secs(10));
}

/// The prewarm's `not enough video memory` verdict on `path`, waited for (≤ 10 s); failing if
/// the prewarm starts first.
fn estimate_verdict(c: &mut Client, seen: &mut Vec<Value>, path: &str) -> Value {
    wait_for(Duration::from_secs(10), "the prewarm's VRAM verdict", || {
        seen.extend(c.drain_events());
        let started = |e: &Value| e["event"] == "worker.prewarm_started" && e["path"] == json!(path);
        assert!(!seen.iter().any(started), "started before its verdict: {seen:?}");
        let pw = c.ok("probe", json!({"name": "workers"}))["prewarm"].clone();
        (pw["why"] == json!("not enough video memory")).then_some(pw)
    })
}

/// A path's measured need is its folder's: a preset measured at 200 MiB over a light base scene,
/// then asked to prewarm over a heavy base (another `scene_dir`), is judged by the heavy base's
/// estimate, never the light one's measure.
#[test]
fn prewarm_never_judges_a_folder_by_another_folders_measure() {
    let Some((srv, file)) = vram_serve_with(&[
        ("LIASCAPE_PLAYER_PREWARM_TIMING", Path::new("100,20000")),
    ]) else {
        return;
    };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["worker.prewarm", "vram."]}));
    let mut seen = Vec::new();
    let mut spec = synth(Pattern::Solid);
    spec.rgb = [90, 40, 200];
    let preset = preset_dir(&srv, "pwm-preset");
    let light = common::synthetic_scene("pwm-light", &spec);
    let heavy = common::synthetic_scene("pwm-heavy", &spec);
    let heavy_need = common::give_estimated_package(&heavy, (4096, 4096), &[(4096, 4096); 6]);
    // with the prewarm's 512 MiB margin: 1400 MiB holds the measure, not the estimate
    assert!(heavy_need + 512.0 > 1400.0, "the fixture is heavier than the room: {heavy_need}");

    write_vram(&file, 6000.0, &[]);
    let id = create_src(&mut c, json!({"kind": "scene", "path": s(&preset), "scene_dir": s(&light)}));
    show_all(&mut c, &id);
    wait_playing(&mut c, &id, 0.5);
    let wpid = worker_of(&mut c, &id)["pid"].as_u64().unwrap();
    write_vram(&file, 6000.0, &[(wpid, 200.0)]);
    wait_for(Duration::from_secs(3), "the preset's VRAM to be measured", || {
        let scenes = vram_probe(&mut c)["scenes"].as_array().cloned().unwrap_or_default();
        scenes.iter().any(|w| w["id"] == json!(id) && w["used_mib"] == json!(200.0)).then_some(())
    });
    c.ok("destroy", json!({"id": id}));
    // room for the light base's measure + the margin, not for the heavy base's estimate
    write_vram(&file, 1400.0, &[]);
    wait_for(Duration::from_secs(3), "the guard to read 1400 MiB free", || {
        (vram_probe(&mut c)["sample"]["free_mib"] == json!(1400.0)).then_some(())
    });
    let asked = c.ok("scene.prewarm", json!({"path": s(&preset), "scene_dir": s(&heavy)}));
    assert_eq!(asked["queued"], json!(true));
    let pw = estimate_verdict(&mut c, &mut seen, s(&preset));
    assert_eq!(pw["vram"]["need_by"], json!("estimate"), "{pw}");
    let shown = pw["vram"]["need_mib"].as_f64().unwrap_or(0.0);
    assert!((shown - heavy_need).abs() < 0.5, "the heavy base's estimate ({heavy_need}): {pw}");
}

/// Under the low-VRAM hold (`pause` mode here) a prewarm building when it engages is stopped and
/// none starts while it holds (`why: low VRAM hold`); once it lets go the prewarm runs again.
#[test]
fn prewarm_waits_out_a_low_vram_hold() {
    // builds take 1.5 s (`prewarm_sleep_ms`): long enough for the hold to meet one
    let Some((srv, file)) = vram_serve_with(&[
        ("LIASCAPE_PLAYER_PREWARM_TIMING", Path::new("100,20000")),
        ("LIASCAPE_SCENE_WORKER_TEST", Path::new("prewarm_sleep_ms:1500")),
    ]) else {
        return;
    };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["worker.prewarm", "vram."]}));
    let mut seen = Vec::new();
    let mut spec = synth(Pattern::Solid);
    spec.rgb = [40, 200, 90];
    let prewarm_of = |c: &mut Client| c.ok("probe", json!({"name": "workers"}))["prewarm"].clone();
    c.ok("set", json!({"path": "player.vram_low_mode", "value": "pause"}));
    let (_v, _sc) = video_and_scene(&mut c, "pwv-hold");
    let d = s(&common::synthetic_scene("pwv-d", &spec)).to_string();
    assert_eq!(c.ok("scene.prewarm", json!({"path": d}))["queued"], json!(true));
    wait_prewarm(&mut c, &mut seen, "worker.prewarm_started", &d, Duration::from_secs(5));
    write_vram(&file, 300.0, &[]);
    wait_event(&mut c, &mut seen, "vram.held", Duration::from_secs(5));
    wait_prewarm(&mut c, &mut seen, "worker.prewarm_stopped", &d, Duration::from_secs(3));
    std::thread::sleep(Duration::from_millis(1500));
    seen.extend(c.drain_events());
    let starts = |seen: &[Value]| {
        seen.iter()
            .filter(|e| e["event"] == json!("worker.prewarm_started") && e["path"] == json!(d))
            .count()
    };
    assert_eq!(starts(&seen), 1, "none starts under the hold: {seen:?}");
    let pw = prewarm_of(&mut c);
    assert_eq!(pw["why"], json!("low VRAM hold"), "{pw}");
    write_vram(&file, 6000.0, &[]);
    wait_event(&mut c, &mut seen, "vram.released", Duration::from_secs(8));
    wait_prewarm(&mut c, &mut seen, "worker.prewarm_done", &d, Duration::from_secs(10));
    assert_eq!(starts(&seen), 2, "asked again once the hold let go");
}

/// A spare's death is nobody's crash: killed again and again it is replaced each time (after a
/// short backoff), while the playing scene keeps its worker, no restart counted, no crash
/// record, no `source.broken`. A scene applied while the player is paused takes the spare too.
#[test]
fn spare_death_never_marks_a_scene_broken() {
    let Some(srv) = spare_serve() else { return };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["source."]}));
    c.ok("set", json!({"path": "player.scene_spare", "value": true}));
    let a = create_scene(&mut c, "spare-kill-a", &synth(Pattern::FrameIndex), json!({}));
    show_all(&mut c, &a);
    step_until_ready(&mut c, &a);
    let a_pid = worker_of(&mut c, &a)["pid"].as_u64().unwrap();
    let mut p = step_until_spare(&mut c, None);
    for _ in 0..4 {
        unsafe { libc::kill(p as i32, libc::SIGKILL) };
        p = step_until_spare(&mut c, Some(p));
    }
    let wa = worker_of(&mut c, &a);
    assert_eq!(wa["pid"].as_u64(), Some(a_pid), "{wa}");
    assert_eq!((wa["restarts_60s"].clone(), wa["total_restarts"].clone()), (json!(0), json!(0)), "{wa}");
    assert_eq!(wa["state"], json!("running"), "{wa}");
    assert_eq!(wa["broken"], json!(false), "{wa}");
    assert_eq!(crash_files(&srv), 0, "no crash record");
    assert!(logs_of(&mut c, "worker.restart").is_empty());
    assert!(logs_of(&mut c, "source.broken").is_empty());
    let sp = spare_of(&mut c);
    assert!(sp["failed"].as_u64().unwrap() >= 4, "{sp}");

    // Paused: a new scene still takes the spare and shows its first frame.
    c.ok("set", json!({"path": "player.paused", "value": true}));
    let b = create_scene(&mut c, "spare-kill-b", &synth(Pattern::FrameIndex), json!({}));
    show_all(&mut c, &b);
    step_until_ready(&mut c, &b);
    let wb = worker_of(&mut c, &b);
    assert_eq!(wb["pid"].as_u64(), Some(p), "{wb}");
    assert_eq!(wb["paused"], json!(true), "{wb}");
    c.ok("set", json!({"path": "player.paused", "value": false}));
    let evs = c.drain_events();
    assert!(
        !evs.iter().any(|e| e["event"] == "source.broken" || e["event"] == "source.error"),
        "{evs:?}"
    );

    // Adopted, it is the scene's own worker: its crash is that scene's, a restart counted in its
    // budget like any worker's.
    unsafe { libc::kill(p as i32, libc::SIGKILL) };
    let mut wb = Value::Null;
    for _ in 0..400 {
        c.step(16);
        wb = worker_of(&mut c, &b);
        if wb["restarts_60s"] == json!(1)
            && wb["state"] == json!("running")
            && wb["pid"].as_u64().is_some_and(|q| q != p)
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(wb["restarts_60s"], json!(1), "the adopted worker's crash restarts B: {wb}");
    assert_eq!(wb["state"], json!("running"), "{wb}");
    let restarts = logs_of(&mut c, "worker.restart");
    assert!(
        restarts.iter().any(|e| e["id"] == json!(b) && e["prev_pid"] == json!(p)),
        "{restarts:?}"
    );
    assert_eq!(worker_of(&mut c, &a)["total_restarts"], json!(0));
}

/// An adopted spare whose load stalls (`load_stall_once`: asleep, its pings answered as the
/// worker's `LoadGate` does) is dropped for a fresh worker after one stall window: the scene
/// readies in the new process and shows, `worker.spare_dropped` says why, `spares_dropped`
/// counts it, and nothing of a crash happens — no restart, no `source.broken` / `source.error`,
/// no crash record.
#[test]
fn spare_load_stall_is_replaced_by_a_fresh_worker() {
    let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    if !can_run() {
        return;
    }
    // The real clock: the watchdog judges wall time between polls, and a stepped loop polls only
    // when stepped (a step waiting on a loading source doesn't).
    let srv = Serve::spawn_env(
        new_root(),
        &["--clock", "real"],
        &[
            ("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", Path::new("1")),
            ("LIASCAPE_PLAYER_SPARE_TIMING", Path::new(SPARE_TIMING)),
            ("LIASCAPE_SCENE_WORKER_HANG_MS", Path::new("600")),
        ],
        Some(serial),
    );
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["source."]}));
    c.ok("set", json!({"path": "player.scene_spare", "value": true}));
    let a = create_scene(&mut c, "stall-a", &synth(Pattern::FrameIndex), json!({}));
    show_all(&mut c, &a);
    wait_for(Duration::from_secs(20), "A ready", || {
        (get(&mut c, &format!("{a}.ready"))["result"]["value"] == json!(true)).then_some(())
    });
    let p = wait_for(Duration::from_secs(20), "a spare", || {
        let sp = spare_of(&mut c);
        (sp["hello"] == json!(true)).then(|| sp["pid"].as_u64()).flatten()
    });

    let flag = srv.path("stall-b.flag");
    let spec_b = SyntheticSpec {
        pattern: Pattern::Solid,
        rgb: [30, 160, 220],
        load_stall_once: Some(s(&flag).to_string()),
        ..SyntheticSpec::default()
    };
    let b = create_scene(&mut c, "stall-b", &spec_b, json!({}));
    show_all(&mut c, &b);
    wait_for(Duration::from_secs(20), "B ready", || {
        (get(&mut c, &format!("{b}.ready"))["result"]["value"] == json!(true)).then_some(())
    });
    assert!(flag.exists(), "the spare's load never stalled: proved nothing");
    let wb = worker_of(&mut c, &b);
    assert_ne!(wb["pid"].as_u64(), Some(p), "B plays in a fresh worker: {wb}");
    assert_eq!(
        (wb["spares_taken"].clone(), wb["spares_dropped"].clone()),
        (json!(1), json!(1)),
        "{wb}"
    );
    assert_eq!(
        (wb["restarts_60s"].clone(), wb["total_restarts"].clone()),
        (json!(0), json!(0)),
        "{wb}"
    );
    assert_eq!(wb["broken"], json!(false), "{wb}");
    let dropped = logs_of(&mut c, "worker.spare_dropped");
    assert!(
        dropped.iter().any(|e| e["id"] == json!(b)
            && e["pid"] == json!(p)
            && e["why"].as_str().is_some_and(|w| w.contains("load stalled"))),
        "{dropped:?}"
    );
    wait_for(Duration::from_secs(3), "the stalled spare to go", || {
        (!pid_alive(p)).then_some(())
    });
    std::thread::sleep(Duration::from_millis(200));
    let shot = srv.path("stall-b.png");
    c.ok("capture", json!({"target": "out:VIRTUAL-1", "path": s(&shot)}));
    near(png_pixel(&shot, 320, 180), [30, 160, 220], 2, "B on screen");
    assert!(logs_of(&mut c, "worker.restart").is_empty());
    let evs = c.drain_events();
    assert!(
        !evs.iter().any(|e| e["event"] == "source.broken" || e["event"] == "source.error"),
        "{evs:?}"
    );
    assert_eq!(crash_files(&srv), 0, "no crash record");
}

/// The low-VRAM rule's `stop` frees the spare with every source (its context is GPU memory
/// too) and none starts during the hold; after the resume a spare comes back.
#[test]
fn spare_worker_goes_while_vram_is_low() {
    let Some((srv, file)) = vram_serve_with(&[("LIASCAPE_PLAYER_SPARE_TIMING", Path::new(SPARE_TIMING))])
    else {
        return;
    };
    let mut c = srv.client();
    c.ok("set", json!({"path": "player.scene_spare", "value": true}));
    let (_v, _sc) = video_and_scene(&mut c, "api-spare-low");
    c.ok("subscribe", json!({"topics": ["vram."]}));
    let p = wait_for(Duration::from_secs(10), "a spare", || {
        let sp = spare_of(&mut c);
        (sp["hello"] == json!(true)).then(|| sp["pid"].as_u64().unwrap())
    });
    let mut seen = Vec::new();
    write_vram(&file, 300.0, &[]);
    wait_event(&mut c, &mut seen, "vram.stopped", Duration::from_secs(5));
    wait_for(Duration::from_secs(2), "the spare to go", || {
        (!pid_alive(p)).then_some(())
    });
    std::thread::sleep(Duration::from_millis(300));
    let sp = spare_of(&mut c);
    assert_eq!((sp["state"].clone(), sp["why"].clone()), (json!("none"), json!("low VRAM")), "{sp}");
    write_vram(&file, 4000.0, &[]);
    wait_event(&mut c, &mut seen, "vram.resumed", Duration::from_secs(8));
    let q = wait_for(Duration::from_secs(10), "a spare after the resume", || {
        let sp = spare_of(&mut c);
        (sp["hello"] == json!(true)).then(|| sp["pid"].as_u64().unwrap())
    });
    assert_ne!(q, p);
}

/// Seconds of [`head_clip`].
const HEAD_SECS: f64 = 4.0;

/// A 64×64 MP4 (H.264, AAC: what nearly every wallpaper is) of [`HEAD_SECS`] whose sound is `sound` s of a linear
/// chirp (any 20 ms of it says where in the clip it is) and whose picture is white for 0.1 s from 0.2 s and every half
/// second after, and the chirp's samples. AAC's encoder delay is an edit list mpv honours twice
/// (`sources::passes::Pass::simple_edits`).
fn head_clip(fps: u32, sound: f64) -> (PathBuf, Vec<f32>) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/test-media");
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join(format!("head_chirp_{fps}_{sound}.mp4"));
    if !out.exists() {
        let tmp = dir.join(format!("head_chirp_{fps}_{sound}.tmp-{}.mp4", std::process::id()));
        let st = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i"])
            .arg(format!(
                "color=c=black:s=64x64:r={fps}:d={HEAD_SECS},format=yuv420p,\
                 geq=lum='if(between(mod(T,0.5),0.1999,0.2999),235,16)':cb=128:cr=128"
            ))
            .args(["-f", "lavfi", "-i"])
            .arg(format!(
                "aevalsrc='0.25*sin(2*PI*(300*t+200*t*t))|0.25*sin(2*PI*(300*t+200*t*t))':s=48000:d={sound}"
            ))
            .args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "10", "-c:a", "aac", "-b:a", "256k"])
            .arg(&tmp)
            .status()
            .expect("ffmpeg");
        assert!(st.success());
        std::fs::rename(&tmp, &out).unwrap();
    }
    let n = (sound * 48_000.0) as usize;
    let chirp = (0..n)
        .map(|i| {
            let t = i as f64 / 48_000.0;
            (0.25 * (std::f64::consts::TAU * (300.0 * t + 200.0 * t * t)).sin()) as f32
        })
        .collect();
    (out, chirp)
}

/// Samples of [`head_clip`]'s chirp one match reads: 20 ms.
const CHIRP_W: usize = 960;

/// The best match of the 20 ms of `rec` from `at` among chirp offsets `lo..hi` (every `step`-th, then refined):
/// `(correlation, offset)`; `None` when the window is silent or out of range.
fn chirp_best(rec: &[f32], chirp: &[f32], at: usize, lo: usize, hi: usize, step: usize) -> Option<(f32, usize)> {
    let seg = rec.get(at..at + CHIRP_W)?;
    let e: f32 = seg.iter().map(|v| v * v).sum();
    if e < 1e-2 {
        return None;
    }
    let last = chirp.len() - CHIRP_W;
    let (lo, hi) = (lo.min(last), hi.min(last + 1));
    let corr = |k: usize| {
        let c = &chirp[k..k + CHIRP_W];
        let (xy, yy) = seg.iter().zip(c).fold((0.0f32, 0.0f32), |(a, b), (x, y)| (a + x * y, b + y * y));
        xy / (e * yy).sqrt().max(1e-9)
    };
    let best = |r: &mut dyn Iterator<Item = usize>| r.map(|k| (corr(k), k)).max_by(|a, b| a.0.total_cmp(&b.0));
    let coarse: Vec<(f32, usize)> = (lo..hi).step_by(step).map(|k| (corr(k), k)).collect();
    let top = coarse.iter().map(|c| c.0).fold(f32::MIN, f32::max);
    // The chirp a period on reads nearly as well as the right place on the coarse grid at its slow head (0.99675
    // against 0.99673, measured): every near-best candidate is refined, not only the best.
    coarse
        .iter()
        .filter(|(r, _)| *r >= top - 0.01)
        .filter_map(|&(_, k)| best(&mut (k.saturating_sub(step).max(lo)..(k + step + 1).min(hi))))
        .max_by(|a, b| a.0.total_cmp(&b.0))
}

/// Where in the chirp the 20 ms of `rec` from `at` are, in samples (`None`: no clean match — a wrap or silence in it).
fn chirp_pos(rec: &[f32], chirp: &[f32], at: usize) -> Option<usize> {
    chirp_best(rec, chirp, at, 0, usize::MAX, 4).filter(|(r, _)| *r > 0.98).map(|(_, k)| k)
}

/// The chirp position of each 10 ms window of `rec[from..to]`, `(at, pos)` in samples: searched near where the last
/// one predicts, the whole chirp when that finds nothing (after a wrap); windows with no clean match are left out.
fn chirp_track(rec: &[f32], chirp: &[f32], from: usize, to: usize) -> Vec<(usize, usize)> {
    const STEP: usize = 480;
    let (mut out, mut guess, mut at) = (Vec::new(), None::<usize>, from);
    while at + CHIRP_W <= to.min(rec.len()) {
        // A window that takes in exact silence (the file's own, before a pass's sound) matches the chirp a period off
        // (3.3 ms at its 300 Hz head) and still reads clean: it says nothing, and its guess would lead the windows
        // after it astray.
        if rec[at..at + CHIRP_W].windows(2).any(|w| w[0] == 0.0 && w[1] == 0.0) {
            guess = None;
            at += STEP;
            continue;
        }
        let near = guess.and_then(|g| {
            chirp_best(rec, chirp, at, g.saturating_sub(8), g + 9, 1).filter(|(r, _)| *r > 0.98).map(|(_, k)| k)
        });
        let p = near.or_else(|| chirp_pos(rec, chirp, at));
        if let Some(p) = p {
            out.push((at, p));
        }
        guess = p.map(|p| p + STEP);
        at += STEP;
    }
    out
}

/// A folder in memory (`/dev/shm`), removed when dropped; `fallback` where there is none.
struct MemDir(PathBuf, bool);

impl MemDir {
    fn new(fallback: &Path, name: &str) -> MemDir {
        let shm = Path::new("/dev/shm");
        if !shm.is_dir() {
            return MemDir(fallback.to_path_buf(), false);
        }
        let d = shm.join(name);
        std::fs::create_dir_all(&d).unwrap();
        MemDir(d, true)
    }
}

impl Drop for MemDir {
    fn drop(&mut self) {
        if self.1 {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

/// [`record_sink`] with the recorder's thread real-time. `pw-record` handles every graph cycle on its main thread,
/// which `module-rt` leaves as it is: at quantum 64 (a cycle every 1.33 ms) a busy machine wakes it late and it records
/// a cycle less (10–60 in a run, measured), each read as sound cut or the picture moved. rtkit is asked for it as for
/// the graph's own threads; refused (its burst limit), the recording goes on and [`lost_cycles`] says what it lost.
/// Also returns how many frames the file held when rtkit granted it (`None`: never): a test whose sound already plays
/// scores only the runs after it ([`promoted_runs`]).
fn record_sink_rt(pw: &PrivatePw, wav: &Path) -> (std::process::Child, Option<usize>) {
    let rec = record_sink(pw, wav);
    let pid = u64::from(rec.id());
    const KIT: &str = "org.freedesktop.RealtimeKit1";
    let ask = || {
        zbus::blocking::Connection::system().and_then(|conn| {
            const PATH: &str = "/org/freedesktop/RealtimeKit1";
            let props = Some("org.freedesktop.DBus.Properties");
            let max = conn.call_method(Some(KIT), PATH, props, "Get", &(KIT, "MaxRealtimePriority"))?;
            let prio = i32::try_from(max.body().deserialize::<zbus::zvariant::OwnedValue>()?).unwrap_or(1).max(1) as u32;
            conn.call_method(Some(KIT), PATH, Some(KIT), "MakeThreadRealtimeWithPID", &(pid, pid, prio))?;
            Ok(prio)
        })
    };
    // A test that has just started its daemon and player (every graph client asks rtkit once) can find rtkit's burst
    // budget spent; the window frees up by itself, so ask again for as long as the graph threads are given.
    let t = Instant::now();
    let mut asked = ask();
    while asked.is_err() && common::pw::rtkit_running() && t.elapsed() < common::pw::rt_wait() {
        println!("pw-record's thread real-time (rtkit) refused ({asked:?}) {:.1} s in: asking again", t.elapsed().as_secs_f64());
        std::thread::sleep(Duration::from_secs(2));
        asked = ask();
    }
    let promoted = asked.is_ok().then(|| wav_frames(wav)).flatten();
    println!("pw-record's thread real-time (rtkit): {asked:?}, from frame {promoted:?} of the recording");
    (rec, promoted)
}

/// The frames a WAV being written holds so far (its data chunk's bytes on disk, F32 stereo): what is still in the
/// recorder's buffers is left out, so the count is never past the moment it was read.
fn wav_frames(wav: &Path) -> Option<usize> {
    let len = usize::try_from(std::fs::metadata(wav).ok()?.len()).ok()?;
    let mut head = vec![0u8; 4096.min(len)];
    std::io::Read::read_exact(&mut std::fs::File::open(wav).ok()?, &mut head).ok()?;
    let k = head.windows(4).position(|w| w == b"data")?;
    Some(len.saturating_sub(k + 8) / 8)
}

/// The runs of exact silence ([`stop_sink_recording`]'s) that a test whose sound plays before its recorder is
/// real-time scores: those ending after `promoted` ([`record_sink_rt`]'s frame), every run when the recorder never got
/// promoted. Before that frame the recorder's own lateness makes the runs, which no verdict may count or excuse.
fn promoted_runs(runs: &[(f64, usize)], promoted: Option<usize>) -> Vec<(f64, usize)> {
    let from = promoted.unwrap_or(0);
    runs.iter().copied().filter(|&(at, n)| (at * 48_000.0).round() as usize + n > from).collect()
}

/// A run inside the promotion retry is left out of the verdict; one after it, or straddling the frame, still counts;
/// a recorder never promoted has every run counted.
#[test]
fn bus_recording_scores_only_after_the_recorder_is_promoted() {
    let runs = [(0.5, 64), (1.999, 128), (3.0, 64)];
    let at_2s = Some(96_000);
    assert_eq!(promoted_runs(&runs, at_2s), vec![(1.999, 128), (3.0, 64)]);
    assert_eq!(promoted_runs(&runs, Some(0)), runs.to_vec());
    assert_eq!(promoted_runs(&runs, None), runs.to_vec());
    assert_eq!(promoted_runs(&runs, Some(200_000)), Vec::<(f64, usize)>::new());
}

/// What [`loop_and_seek`] heard.
struct LoopHeard {
    /// Where in the clip (ms) the sound is at each (re)start of it in the sink's recording, after a run of exact
    /// silence: `(s in the recording, ms)`; the first is the clip's start.
    heads: Vec<(f64, f64)>,
    /// Runs of exact silence (≥ 2 samples: the chirp never has two zero samples in a row) between the first sound and
    /// the seek: `(s in the recording, samples)`, but those lost graph cycles explain ([`explained_holes`]).
    holes: Vec<(f64, usize)>,
    /// The runs of exact silence lost graph cycles explain, and the nodes that lost them.
    excused: Vec<((f64, usize), Vec<String>)>,
    /// At each loop wrap before the seek, how much of the clip's sound the recording skipped over it:
    /// `(s in the recording, ms)` — 0 when the new pass follows the old one's last sample; a cut tail or head reads
    /// above 0, inserted sound (or silence) below.
    wraps: Vec<(f64, f64)>,
    /// At each dark → white change of the picture, how far the sound is ahead of it: `(s in the recording, ms)`,
    /// `None` where the sound there matched no part of the chirp. Each edge is held to the one the picture should be
    /// at then (the passes run on from the first sample, and from the seek's target once its sound restarts), so
    /// sound a whole edge (500 ms) off can't pass for in step.
    sync: Vec<Edge>,
    /// When the sound first started (s in the recording).
    first: f64,
    /// When the seek was asked for (s in the recording).
    sought: f64,
    /// When the sound restarted after it (s in the recording), where one was found.
    restart: Option<f64>,
    /// Where in the clip (ms) the sound restarts after the seek: between these two (one sample where the recording has
    /// silence before it; up to 30 ms apart where it runs straight on); `None` = no restart found.
    seek_head: Option<(f64, f64)>,
}

/// A white edge of the picture, heard: where the recording is at then (s), how far the sound is ahead of the picture
/// (ms; `None`: it matched no part of the chirp), how far the reading can be off (ms: the captures on either side), and
/// whether mpv dropped a frame between those captures (the picture moved on by a frame or two: no reading of the sync).
#[derive(Debug, Clone, Copy)]
struct Edge {
    at: f64,
    off: Option<f64>,
    slack: f64,
    dropped: bool,
}

/// The frames mpv has dropped of source `id` (`frame-drop-count`, the `sources` probe's `frame_skip.vo_drops`): late
/// ones, on a busy machine. A seek starts it again.
fn vo_drops(c: &mut Client, id: &str) -> u64 {
    let p = c.ok("probe", json!({"name": "sources"}));
    p["sources"]
        .as_array()
        .and_then(|a| a.iter().find(|s| s["id"] == id))
        .and_then(|s| s["frame_skip"]["vo_drops"].as_u64())
        .unwrap_or(0)
}

/// Graph cycles each node of the private graph has lost since it started (its `xrun_count`): its thread woke too late,
/// so mpv's stream played a quantum of exact silence and `pw-record` recorded a quantum less. The scheduler's doing on
/// a busy machine, which a recording can't tell from sound the player dropped. Only nodes that lost any; asked for
/// once the measurement is over (`pw-profiler` reports every cycle). `None` = the profiler named no node (or there is
/// none): not known.
fn lost_cycles(pw: &PrivatePw) -> LostCycles {
    let mut p = pw.command("pw-profiler");
    p.args(["-J", "-n", "3", "-o", "/dev/null"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let mut p = p.spawn().ok()?;
    let mut out = p.stdout.take().expect("piped");
    let read = std::thread::spawn(move || {
        let mut b = String::new();
        let _ = std::io::Read::read_to_string(&mut out, &mut b);
        b
    });
    let t = Instant::now();
    while p.try_wait().ok().flatten().is_none() && t.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = p.kill();
    let _ = p.wait();
    let mut lost = std::collections::BTreeMap::<String, u64>::new();
    for line in read.join().unwrap_or_default().lines() {
        let entry = line.trim().trim_start_matches('[').trim_end_matches([',', ']']);
        let Ok(o) = serde_json::from_str::<Value>(entry) else {
            continue;
        };
        if let (Some(name), Some(n)) = (o["name"].as_str(), o["xrun_count"].as_u64()) {
            let e = lost.entry(name.to_string()).or_default();
            *e = (*e).max(n);
        }
    }
    (!lost.is_empty()).then(|| lost.into_iter().filter(|(_, n)| *n > 0).collect())
}

/// For a failure's message: the cycles the recording's own node (`pw-record`) lost in `lost`. Its counts carry no times,
/// so they can't tell which run is its own: where it lost any, the measurement is contaminated and the run is redone.
fn recorder_note(lost: &LostCycles) -> String {
    let n: u64 = lost.iter().flatten().filter(|(name, _)| name.contains("record")).map(|(_, n)| n).sum();
    match lost {
        Some(_) if n > 0 => format!("(the recorder lost {n} cycles of its own: the recording is contaminated, run it again)"),
        Some(_) => "(the recorder lost none)".to_string(),
        None => "(the graph's lost cycles are not known)".to_string(),
    }
}

/// What [`lost_cycles`] found.
type LostCycles = Option<Vec<(String, u64)>>;

/// A graph cycle a node of the private graph lost: which node, when the cycle started (`CLOCK_MONOTONIC` ns) and how
/// long it was (frames).
#[derive(Debug, Clone, PartialEq)]
struct LostCycle {
    node: String,
    at_ns: u64,
    frames: u64,
}

/// Cycles a node of the sink's graph lost at no known cycle: after the cycle at `after_ns` (its last record before;
/// `None`: it had none), up to the cycle at `by_ns`, `frames` long.
#[derive(Debug, Clone, PartialEq)]
struct Untimed {
    node: String,
    after_ns: Option<u64>,
    by_ns: u64,
    frames: u64,
    n: u64,
}

/// A node's last record in the sink's graph: its count, the driver's record number and the cycle's start.
struct Seen {
    count: u64,
    seq: Option<u64>,
    at_ns: u64,
}

/// `pw-profiler -J`'s per-cycle records read into the cycles each node lost in the sink's graph. A cycle's records come
/// as `info` (the driver's record number, `count`), then `clock` (its start, `nsec`, and length, `duration`), then its
/// driver's and each follower's; only cycles the sink drives count (another driver's graph never plays into the
/// recording). A node's `xrun_count` counts every cycle it has lost since it joined, so it names a lost cycle only
/// where it rises by one between two records of that node in consecutive records of the driver: the later cycle.
/// Anything else is `untimed`, with the span it fell in: a node's first record (what it lost before is no
/// measurement's), a rise across records it is missing from (the server drops records when its queue is full, or the
/// node left the graph a while), and the whole of a jump's rise beyond one (which cycles it lost isn't known, so not
/// even the cycle it was read in counts). Records are per node id, so two nodes of one name each count. Guard:
/// `only_a_hole_at_a_cycle_the_profiler_names_is_excused`.
#[derive(Default)]
struct CycleScan {
    cycles: u64,
    seq: Option<u64>,
    of_sink: bool,
    at_ns: u64,
    frames: u64,
    seen: std::collections::HashMap<u64, Seen>,
    lost: Vec<LostCycle>,
    untimed: Vec<Untimed>,
}

/// The private graph's driver, the sink the recording captures (`pw-profiler` shows `Dummy-Driver` as its follower).
const SINK: &str = "hermetic-sink";

impl CycleScan {
    fn line(&mut self, line: &str) {
        let num = |key: &str| {
            let k = format!("\"{key}\": ");
            let rest = &line[line.find(&k)? + k.len()..];
            rest[..rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len())].parse::<u64>().ok()
        };
        let text = |key: &str| {
            let k = format!("\"{key}\": \"");
            let rest = &line[line.find(&k)? + k.len()..];
            Some(&rest[..rest.find('"')?])
        };
        let kind = text("type");
        match kind {
            Some("info") => {
                self.seq = num("count");
                self.cycles += 1;
            }
            Some("clock") => {
                self.at_ns = num("nsec").unwrap_or(self.at_ns);
                self.frames = num("duration").unwrap_or(self.frames);
            }
            _ => {}
        }
        if !matches!(kind, Some("driver" | "follower")) {
            return;
        }
        let (Some(id), Some(name), Some(n)) = (num("id"), text("name"), num("xrun_count")) else {
            return;
        };
        if kind == Some("driver") {
            self.of_sink = name == SINK;
        }
        if !self.of_sink {
            return;
        }
        let last = self.seen.insert(id, Seen { count: n, seq: self.seq, at_ns: self.at_ns });
        // A lower count is another node under a reused id: its first record.
        let last = last.filter(|l| l.count <= n);
        let (after_ns, rise) = match &last {
            Some(l) => (Some(l.at_ns), n - l.count),
            None => (None, n),
        };
        let consecutive = last.is_some_and(|l| matches!((l.seq, self.seq), (Some(a), Some(b)) if b == a + 1));
        let timed = u64::from(consecutive && rise == 1);
        if timed == 1 {
            self.lost.push(LostCycle { node: name.to_string(), at_ns: self.at_ns, frames: self.frames });
        }
        if rise > timed {
            let (by_ns, frames) = (self.at_ns, self.frames);
            self.untimed.push(Untimed { node: name.to_string(), after_ns, by_ns, frames, n: rise - timed });
        }
    }
}

/// `pw-profiler -J` read for a whole measurement ([`CycleScan`]): it reports every graph cycle, each node's lost ones
/// with the cycle's time, where [`lost_cycles`] has only each node's count.
struct CycleLog(Option<(std::process::Child, std::thread::JoinHandle<CycleScan>)>);

fn log_cycles(pw: &PrivatePw) -> CycleLog {
    let mut p = pw.command("pw-profiler");
    p.args(["-J", "-o", "/dev/null"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    let Ok(mut p) = p.spawn() else {
        return CycleLog(None);
    };
    let out = p.stdout.take().expect("piped");
    let read = std::thread::spawn(move || {
        let mut scan = CycleScan::default();
        for line in BufReader::new(out).lines() {
            let Ok(line) = line else { break };
            scan.line(&line);
        }
        scan
    });
    CycleLog(Some((p, read)))
}

impl CycleLog {
    /// Stops the profiler: what it read ([`CycleScan`]), `None` where it read no cycle (not known).
    fn stop(mut self) -> Option<CycleScan> {
        let (mut p, read) = self.0.take()?;
        unsafe { libc::kill(p.id() as i32, libc::SIGINT) };
        let t = Instant::now();
        while p.try_wait().ok().flatten().is_none() && t.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = p.kill();
        let _ = p.wait();
        let scan = read.join().ok()?;
        (scan.cycles > 0).then_some(scan)
    }
}

impl Drop for CycleLog {
    fn drop(&mut self) {
        if let Some((mut p, _)) = self.0.take() {
            let _ = p.kill();
            let _ = p.wait();
        }
    }
}

/// `CLOCK_MONOTONIC` now (ns): the clock of the graph's cycle times.
fn mono_ns() -> f64 {
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    ts.tv_sec as f64 * 1e9 + ts.tv_nsec as f64
}

/// `CLOCK_MONOTONIC` (ns) at the player's `t_mono_ms` zero: the `bus` probe's `now_ms` read between two readings of
/// the clock, the closest pair of five.
fn mono_zero_ns(c: &mut Client) -> f64 {
    (0..5)
        .map(|_| {
            let a = mono_ns();
            let t = bus_now(c);
            let b = mono_ns();
            (b - a, (a + b) / 2.0 - t * 1e6)
        })
        .min_by(|x, y| x.0.total_cmp(&y.0))
        .expect("five readings")
        .1
}

/// The node `pw-record` plays as in the graph.
const RECORDER: &str = "pw-record";

/// Whether a node's lost cycle leaves the sink a quantum of exact silence: the player's bus, its playback stream, mpv's
/// streams into it and the driver do; the capture streams (the recorder, the bus meter) take the sound off the graph
/// and play nothing into it.
fn plays_silence(node: &str) -> bool {
    node != RECORDER && node != liascape_player::audio::bus::METER_NAME
}

/// The graph cycles `lost` names for the nodes `of` keeps, each once however many nodes lost it: `(start ns, length
/// ns, frames, nodes)`, in time order.
fn lost_positions<'a>(lost: &'a [LostCycle], of: &dyn Fn(&str) -> bool) -> Vec<(f64, f64, u64, Vec<&'a str>)> {
    let mut cycles = std::collections::BTreeMap::<u64, (u64, Vec<&str>)>::new();
    for c in lost.iter().filter(|c| of(&c.node)) {
        let (_, nodes) = cycles.entry(c.at_ns).or_insert((c.frames, Vec::new()));
        if !nodes.contains(&c.node.as_str()) {
            nodes.push(&c.node);
        }
    }
    cycles.into_iter().map(|(at, (frames, nodes))| (at as f64, frames as f64 * 1e9 / 48_000.0, frames, nodes)).collect()
}

/// The runs of exact silence in a recording that lost cycles explain: `(run, the nodes whose cycles explain it)`, and
/// the runs none does. The recorder that loses a cycle records a cycle less, which explains no run but puts every
/// later sample a cycle early on the recording's clock (`at_ns`: s in the recording to `CLOCK_MONOTONIC` ns, anchored
/// at `anchored_s`), so a run is moved on by each of the recorder's losses between the anchor and it. A recorder loss
/// at no known cycle ([`Untimed`]) that may fall after the anchor leaves the clock unknown from where it may have
/// happened on, and nothing re-anchors it: no run from there is explained.
///
/// A run is explained by an unbroken stretch of cycles lost by nodes whose loss plays silence ([`plays_silence`]) that
/// lasts as long as it does, two samples over at most (a zero at either edge of the tone), and that the run follows by
/// one delay for both of its edges: from `SLACK_NS` before (the anchor's own error) to three cycles after (the sink
/// and the recorder behind the cycle). Measured with the player stopped for 40 ms, a run starts 0.0–0.7 ms before its
/// first lost cycle on this clock, at quantum 1024 and 64. A lost cycle explains one run, the earliest it can. Anything
/// longer, losses with good cycles between them, a run ahead of the losses or no loss at all stays a gap.
type Explained = (Vec<((f64, usize), Vec<String>)>, Vec<(f64, usize)>);
fn explained_holes(
    holes: &[(f64, usize)],
    lost: &[LostCycle],
    untimed: &[Untimed],
    at_ns: &dyn Fn(f64) -> f64,
    anchored_s: f64,
) -> Explained {
    const SLACK_NS: f64 = 3e6;
    let anchor_ns = at_ns(anchored_s);
    let cycles = lost_positions(lost, &plays_silence);
    let recorder: Vec<(f64, f64)> = lost_positions(lost, &|n| n == RECORDER)
        .into_iter()
        .filter(|c| c.0 >= anchor_ns)
        .map(|c| (c.0, c.1))
        .collect();
    // From here on the recording's clock is not known: the earliest an untimed recorder loss may have happened, of
    // those that may fall after the anchor.
    let unknown_from = untimed
        .iter()
        .filter(|u| u.node == RECORDER && u.by_ns as f64 >= anchor_ns)
        .map(|u| u.after_ns.map_or(f64::NEG_INFINITY, |a| a as f64))
        .min_by(f64::total_cmp);
    let mut used = vec![false; cycles.len()];
    let (mut excused, mut gaps) = (Vec::new(), Vec::new());
    for &hole in holes {
        let mut t = at_ns(hole.0);
        for &(at, q) in &recorder {
            if at < t {
                t += q;
            }
        }
        let end = t + hole.1 as f64 * 1e9 / 48_000.0;
        if unknown_from.is_some_and(|u| end >= u) {
            gaps.push(hole);
            continue;
        }
        // The earliest unbroken stretch that covers it, and no more of it than that: the cycles after may be the next
        // run's. Each cycle lies where the run is, moved back by up to three cycles or on by `SLACK_NS`.
        let (mut frames, mut took) = (0, Vec::<usize>::new());
        for i in 0..cycles.len() {
            let (at, q, n, _) = cycles[i];
            if used[i] || at < t - 3.0 * q - SLACK_NS || at + q > end + SLACK_NS {
                continue;
            }
            if took.last().is_some_and(|&p| at > cycles[p].0 + cycles[p].1 * 1.5) {
                (frames, took) = (0, Vec::new());
            }
            frames += n;
            took.push(i);
            if frames + 2 >= hole.1 as u64 {
                break;
            }
        }
        if took.is_empty() || frames + 2 < hole.1 as u64 {
            gaps.push(hole);
            continue;
        }
        let mut nodes = std::collections::BTreeSet::new();
        for &i in &took {
            used[i] = true;
            nodes.extend(cycles[i].3.iter().map(|n| n.to_string()));
        }
        excused.push((hole, nodes.into_iter().collect()));
    }
    (excused, gaps)
}

/// A sink recording that is stopped and reaped however the test ends (a panic before [`stop_sink_recording`]).
struct Recorder(Option<std::process::Child>);

impl Drop for Recorder {
    fn drop(&mut self) {
        if let Some(mut c) = self.0.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// [`head_clip`] looping for ~14 s (3 wraps) on a private graph at `quantum`, then sought to 1 s: the graph cycles lost
/// meanwhile ([`lost_cycles`]), and what it heard or why its recording can't be read.
fn loop_and_seek(quantum: u32, fps: u32, sound: f64) -> Option<(LostCycles, Result<LoopHeard, Failed>)> {
    let (serial, root, pw) = private_pw()?;
    let st = pw
        .command("pw-metadata")
        .args(["-n", "settings", "0", "clock.force-quantum", &quantum.to_string()])
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(st.success());
    let srv = scene_audio_serve(&pw, root.clone(), serial);
    let mut c = srv.client();
    if !rt_graph_or_skip(&pw, &mut c) {
        return None;
    }
    let (clip, chirp) = head_clip(fps, sound);
    // The recording and the captures in memory, the captures 3 ms apart: on a disk a write stall, and captures at
    // full speed, made pw-record miss whole cycles at quantum 64 (half a second of a 9 s run), read as cut sound.
    let scratch = MemDir::new(&root, &format!("liascape-loop-{}-{quantum}", std::process::id()));
    let wav = scratch.0.join("sink.wav");
    let cycles = log_cycles(&pw);
    let mut rec = Recorder(Some(record_sink_rt(&pw, &wav).0));
    let v = create_src(&mut c, json!({"path": s(&clip), "loop": true}));
    show_all(&mut c, &v);
    let png = scratch.0.join("head.png");
    let mut edges = Vec::new();
    let (mut white, mut sought_at) = (false, None);
    let (mut last_dark, mut dark_drops) = (f64::NAN, 0);
    let started = Instant::now();
    while started.elapsed() < Duration::from_millis(18_000) {
        if sought_at.is_none() && started.elapsed() > Duration::from_millis(14_200) {
            sought_at = Some(bus_now(&mut c));
            c.ok("set", json!({"path": format!("{v}.position"), "value": 1.0}));
        }
        std::thread::sleep(Duration::from_millis(3));
        let t0 = bus_now(&mut c);
        if c.call("capture", json!({"target": v, "path": s(&png)}))["ok"] != json!(true) {
            std::thread::sleep(Duration::from_millis(5));
            continue;
        }
        let drops = vo_drops(&mut c, &v);
        let now_white = png_pixel(&png, 32, 32)[0] > 128;
        if now_white && !white && last_dark.is_finite() {
            edges.push(((last_dark + t0) / 2.0, (bus_now(&mut c) - last_dark) / 2.0, drops > dark_drops));
        }
        white = now_white;
        if !now_white {
            (last_dark, dark_drops) = (t0, drops);
        }
    }
    let log = c.ok("logs", json!({"min_level": "debug", "limit": 100_000}))["events"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let lost = lost_cycles(&pw);
    let named = cycles.stop();
    let zero_ns = mono_zero_ns(&mut c);
    let (left, _) = stop_sink_recording(rec.0.take().expect("recording"), &wav);
    drop(scratch);
    let Some(anchor) = recording_anchor(&mut c, &log, &left) else {
        let why = "the recording could not be anchored on the player's clock".to_string();
        return Some((lost, Err(Failed { why, judged: true })));
    };
    let sought = (sought_at.expect("sought") - anchor) / 1000.0;
    let seek_at = (sought * 48_000.0) as usize;
    let first = left.iter().position(|v| v.abs() > 1e-5).expect("sound");
    let (mut heads, mut holes) = (vec![(first, 0)], Vec::new());
    let mut i = first;
    while i < left.len() {
        if left[i] != 0.0 {
            i += 1;
            continue;
        }
        let b = i;
        while i < left.len() && left[i] == 0.0 {
            i += 1;
        }
        if i - b >= 2 && i < seek_at.min(left.len()) {
            holes.push((b as f64 / 48_000.0, i - b));
        }
        if i - b >= 16 && i + 4800 < left.len() {
            heads.push((i, i - b));
        }
    }
    const IN: usize = 2400; // 50 ms in: past a short ramp
    let heads: Vec<(f64, f64)> = heads
        .iter()
        .filter_map(|&(b, _)| {
            let p = chirp_pos(&left, &chirp, b + IN)?;
            Some((b as f64 / 48_000.0, (p as f64 - IN as f64) / 48.0))
        })
        .collect();
    let at_ns = |s: f64| zero_ns + (anchor + s * 1000.0) * 1e6;
    let (excused, holes) = match named.as_ref().map(|scan| (&scan.lost, &scan.untimed)) {
        Some((named, untimed)) => {
            let mut nodes: Vec<&str> = named.iter().map(|l| l.node.as_str()).collect();
            let mut at: Vec<f64> = named.iter().map(|l| (l.at_ns as f64 - at_ns(0.0)) / 1e9).collect();
            nodes.sort_unstable();
            nodes.dedup();
            at.dedup();
            let more: Vec<(&str, u64, f64)> =
                untimed.iter().map(|u| (u.node.as_str(), u.n, (u.by_ns as f64 - at_ns(0.0)) / 1e9)).collect();
            println!(
                "graph cycles the profiler named lost by {nodes:?}, at (s in the recording) {at:.3?}; lost at no known \
                 cycle (node, cycles, by s in the recording) {more:.3?}"
            );
            explained_holes(&holes, named, untimed, &at_ns, first as f64 / 48_000.0)
        }
        None => {
            println!("the profiler read no graph cycle: no run of exact silence is excused");
            (Vec::new(), holes)
        }
    };
    let first_s = first as f64 / 48_000.0;
    let seek_head = heads.iter().find(|(t, _)| *t > sought && *t < sought + 0.5).map(|&(_, p)| (p, p));
    // Where the clip is at its 1 s mark (the seek's target) in the recording: the sound restarts after a run of
    // silence, or straight on from the old (mpv's restart within one graph cycle) where its chirp jumps, known to
    // 10 ms.
    let restart = heads
        .iter()
        .map(|h| h.0)
        .find(|t| *t > sought && *t < sought + 0.5)
        .map(|t| (t, seek_head))
        .or_else(|| {
            let track = chirp_track(&left, &chirp, seek_at.saturating_sub(4800), (seek_at + 24_000).min(left.len()));
            let w = track.windows(2).find(|w| {
                let ((a0, p0), (a1, p1)) = (w[0], w[1]);
                a1 > seek_at && ((p1 as i64 - p0 as i64) - (a1 as i64 - a0 as i64)).abs() > 240
            })?;
            let ((a0, _), (a1, p1)) = (w[0], w[1]);
            let (p1_ms, span) = (p1 as f64 / 48.0, (a1 - a0).saturating_sub(CHIRP_W) as f64 / 48.0);
            Some(((a1 as f64 / 48.0 - (p1_ms - 1000.0)) / 1000.0, Some((p1_ms - span, p1_ms))))
        });
    let (restart, seek_head) = (restart.map(|r| r.0), restart.and_then(|r| r.1));
    let pass_ms = HEAD_SECS * 1000.0;
    // Where in the clip the picture is at recording time `t` (ms).
    let phase = |t: f64| {
        match restart {
            Some(r) if t >= r => 1000.0 + (t - r) * 1000.0,
            _ => (t - first_s) * 1000.0,
        }
        .rem_euclid(pass_ms)
    };
    let sync = edges
        .iter()
        .map(|&(t, slack, dropped)| {
            let at = (t - anchor) / 1000.0;
            let edge = ((phase(at) - 200.0) / 500.0).round() * 500.0 + 200.0;
            let off = chirp_pos(&left, &chirp, ((t - anchor) * 48.0) as usize).map(|p| {
                let d = p as f64 / 48.0 - edge;
                d - (d / pass_ms).round() * pass_ms
            });
            Edge { at, off, slack, dropped }
        })
        .collect();
    let n = chirp.len() as i64;
    let wraps = chirp_track(&left, &chirp, first, seek_at)
        .windows(2)
        .filter(|w| w[1].1 < w[0].1)
        .map(|w| {
            let ((a1, p1), (a2, p2)) = (w[0], w[1]);
            // Where the old pass's last sample lands in the recording, had nothing of it been cut.
            let end = a1 as i64 + (n - p1 as i64);
            (a2 as f64 / 48_000.0, (p2 as i64 - (a2 as i64 - end)) as f64 / 48.0)
        })
        .collect();
    Some((lost, Ok(LoopHeard { heads, holes, excused, wraps, sync, first: first_s, sought, restart, seek_head })))
}

/// The white edge the picture shows at `at` s.
fn edge_at(edges: &[Edge], at: f64) -> Option<&Edge> {
    edges.iter().find(|e| (e.at - at).abs() < 0.1)
}

/// How far (ms) a reading of the sync may be off the steady one, besides what its captures leave open
/// ([`Edge::slack`]).
const EDGE_TOL: f64 = 6.0;
/// A reading whose captures leave more than this open (ms) is too coarse for a pass's median (the usual one: 6–8).
const COARSE: f64 = 12.0;

/// The readings taken in `[from, to)` s that are fine enough for a mean.
fn steady_of(edges: &[Edge], from: f64, to: f64) -> Vec<f64> {
    edges.iter().filter(|e| (from..to).contains(&e.at) && e.slack <= COARSE).filter_map(|e| e.off).collect()
}

fn median(v: &[f64]) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    match s.len() {
        0 => f64::NAN,
        n if n % 2 == 1 => s[n / 2],
        n => (s[n / 2 - 1] + s[n / 2]) / 2.0,
    }
}

/// A looping video wraps with no gap in its sound, nothing cut from it, in sync with its picture — at PipeWire's
/// default quantum and at a small one. It plays as one long list of its own passes (`sources::passes`): mpv's own loop
/// seeks only once the picture is over, when the sound device has run dry for its latency (2048 samples of exact
/// silence at 1024, 64 at 64, and the first picture held as long). The sound keeps its head at the start and after a
/// seek: the bus reports its latency to PipeWire (`audio::bus` `report_latency`) instead of a negative `audio-delay`,
/// which cut that much off every pass, and an AAC's encoder delay is skipped once, not twice. And the picture is in
/// sync from its first moments: at an `audio-delay` of 0 mpv counted the start as delayed and ran a frame behind for a
/// second (`sources::mpv::AUDIO_DELAY_BIAS`).
///
/// A clip whose sound ends a second before its picture plays that second as silence every pass: the file's own,
/// told from a hole by its length (the picture's pass less the sound, within 1 ms) and by the wrap check — the
/// recording runs on by exactly that much from the sound's last sample to the next pass's first.
///
/// A graph cycle lost to the scheduler (a node woke too late: mpv's stream plays a quantum of exact silence, or the
/// recorder records a quantum less and every reading after it moves by as much) looks like what is tested here, and a
/// busy machine loses some in a debug run; so does a run whose captures were held up until too few edges, or not the
/// first one or the first after the seek, could be read, and at 64 a start that lost more than one can tell from a cut.
/// A run of exact silence at a cycle the profiler names lost, as long as that cycle, is no gap ([`explained_holes`]);
/// the rest of that run is judged. A run that failed otherwise with cycles lost (or whose lost cycles aren't known) is
/// run again, up to [`RUNS`] times; any other is judged as it is. Guard of the excuse:
/// `only_a_hole_at_a_cycle_the_profiler_names_is_excused`.
#[test]
fn a_looping_videos_sound_has_no_gap_and_stays_in_sync() {
    /// Runs of a variant in which the graph lost cycles before it counts as failed.
    const RUNS: usize = 3;
    for (quantum, sound) in [(1024, HEAD_SECS), (64, HEAD_SECS), (1024, HEAD_SECS - 1.0)] {
        for run in 1..=RUNS {
            let Some((lost, heard)) = loop_and_seek(quantum, 30, sound) else { return };
            let q = format!("q{quantum}, {sound} s of sound");
            println!("{q}: graph cycles lost {lost:?}");
            let judged = heard.and_then(|heard| {
                println!("{q}: sound (re)starts at (s in the recording, clip position ms) {:.1?}", heard.heads);
                println!("{q}: unexcused silence before the seek (s, samples) {:.3?}", heard.holes);
                println!(
                    "{q}: excused silence before the seek (s, samples; nodes whose lost cycles explain it) {:.3?}",
                    heard.excused
                );
                println!("{q}: sound skipped at each wrap (s, ms) {:.2?}", heard.wraps);
                println!("{q}: sought at {:.2} s, its sound back at {:.2?} s", heard.sought, heard.restart);
                println!("{q}: sound minus picture at each white edge (s, ms, ± ms) {:.1?}", heard.sync);
                loop_checks(quantum, sound, &heard)
            });
            let Err(Failed { why, judged }) = judged else { break };
            assert!(
                (lost.as_ref().is_none_or(|l| !l.is_empty()) || !judged) && run < RUNS,
                "{q}: {why} (graph cycles lost: {lost:?}, run {run} of {RUNS})"
            );
            println!(
                "{q}: run {run} lost graph cycles ({lost:?}) or too many of its readings, which the checks can't tell \
                 from sound cut or moved: {why}"
            );
        }
    }
}

/// Where the chirp of [`head_clip`] starts over in a recording of it at 2×, from its pitch (mpv keeps it at any speed),
/// each `(s in the recording, the pitch just before, the pitch it starts from)`: a few cycles' mean, Hz. The start's is
/// read 30–60 ms in, past the stretching's own crossfade over the wrap, and taken back by the chirp's rise.
fn chirp_restarts(rec: &[f32]) -> Vec<(f64, f64, f64)> {
    let ups: Vec<f64> = rec
        .windows(2)
        .enumerate()
        .filter(|(_, w)| w[0] < 0.0 && w[1] >= 0.0)
        .map(|(i, w)| i as f64 + f64::from(w[0] / (w[0] - w[1])))
        .collect();
    let hz = |a: usize, b: usize| (b - a) as f64 * 48_000.0 / (ups[b] - ups[a]);
    let mut found = Vec::new();
    let mut i = 8;
    while i + 5 < ups.len() {
        // the old pitch up to here, the new one from a cycle on (the cycle across is neither)
        let (before, after) = (hz(i - 8, i), hz(i + 1, i + 4));
        if before > 1500.0 && after < 600.0 {
            let at = |ms: f64| ups.partition_point(|u| *u < ups[i] + ms * 48.0);
            let (a, b) = (at(30.0), at(60.0));
            if b >= ups.len() {
                break;
            }
            let rise = 800.0 * ((ups[a] + ups[b]) / 2.0 - ups[i]) / 48_000.0;
            found.push((ups[i] / 48_000.0, before, hz(a, b) - rise));
            i += 20;
        }
        i += 1;
    }
    found
}

/// A looping video's sound at 2× crosses its wraps whole with the next pass's frames decoded ahead
/// (`sources::ahead`): no run of exact silence, each pass up to its last moments and from its first, one every half of
/// its length. Told from the chirp's pitch, since a speed's stretching moves its phase about. A run in which the graph lost cycles (a
/// quantum of silence each, the machine's doing) is run again, up to three times.
#[test]
fn a_fast_loops_sound_crosses_its_wraps_whole_with_frames_decoded_ahead() {
    const RUNS: usize = 3;
    for run in 1..=RUNS {
        let Some((serial, root, pw)) = private_pw() else { return };
        let srv = scene_audio_serve(&pw, root.clone(), serial);
        let mut c = srv.client();
        if !rt_graph_or_skip(&pw, &mut c) {
            return;
        }
        let (clip, _) = head_clip(30, HEAD_SECS);
        let scratch = MemDir::new(&root, &format!("liascape-fast-loop-{}-{run}", std::process::id()));
        let wav = scratch.0.join("sink.wav");
        let mut rec = Recorder(Some(record_sink_rt(&pw, &wav).0));
        let v = create_src(&mut c, json!({"path": s(&clip), "loop": true, "speed": 2.0, "hwdec": "no"}));
        show_all(&mut c, &v);
        wait_playing(&mut c, &v, 0.5);
        let pid = srv.child.as_ref().unwrap().id();
        assert_eq!(decoder_threads(pid), 1, "nothing decoded ahead: this proved nothing");
        std::thread::sleep(Duration::from_secs(13));
        assert_eq!(decoder_threads(pid), 1, "the queue went meanwhile");
        let lost = lost_cycles(&pw);
        let (left, _) = stop_sink_recording(rec.0.take().expect("recording"), &wav);
        let first = left.iter().position(|v| v.abs() > 1e-5).expect("sound");
        let end = left.iter().rposition(|v| v.abs() > 1e-5).expect("sound");
        let (mut holes, mut b) = (Vec::new(), first);
        for (i, v) in left.iter().enumerate().take(end + 1).skip(first) {
            if *v != 0.0 {
                if i - b >= 3 {
                    holes.push((b as f64 / 48_000.0, i - b));
                }
                b = i + 1;
            }
        }
        let wraps = chirp_restarts(&left[first..=end]);
        println!("run {run}: graph cycles lost {lost:?}, exact silence {holes:.3?}, wraps (s, Hz before, after) {wraps:.3?}");
        let apart: Vec<f64> = wraps.windows(2).map(|w| w[1].0 - w[0].0).collect();
        let whole = HEAD_SECS / 2.0;
        // 300 Hz at a pass's first sample, +400 Hz a second of the file: both ends within 75 ms of it, what a few
        // cycles' mean tells apart.
        let (top, tol) = (300.0 + 400.0 * HEAD_SECS, 400.0 * 0.075);
        let why = if !holes.is_empty() {
            format!("exact silence (s, samples) {holes:.3?}")
        } else if wraps.len() < 5 {
            format!("only {} wraps heard in 13 s of a pass every {whole} s", wraps.len())
        } else if let Some(w) = wraps.iter().find(|w| (w.1 - top).abs() > tol || (w.2 - 300.0).abs() > tol) {
            format!("a pass cut at the wrap at {:.3} s: {:.0} Hz before it (not {top}), from {:.0} after (not 300)", w.0, w.1, w.2)
        } else if apart.iter().any(|d| (d - whole).abs() > 0.03) {
            format!("passes {apart:.3?} s apart, not {whole}")
        } else {
            return;
        };
        assert!(lost.as_ref().is_none_or(|l| !l.is_empty()) && run < RUNS, "{why} (graph cycles lost: {lost:?})");
        println!("run {run} lost graph cycles, which sound like a cut: {why}");
    }
}

/// Why a recording failed [`loop_checks`]; `judged: false` = too few of its readings were fine enough to judge it.
struct Failed {
    why: String,
    judged: bool,
}

/// A recording [`loop_checks`] passes, made up: in step, its seek asked for just before an edge of the old playback.
fn made_up_recording() -> LoopHeard {
    let edge = |at: f64| Edge { at, off: Some(-11.0), slack: 4.0, dropped: false };
    let (sought, restart) = (14.19, 14.27);
    let mut sync: Vec<Edge> = (0..29).map(|i| edge(0.2 + 0.5 * f64::from(i))).collect();
    assert!(sync[28].at > sought && sync[28].at < restart, "an old edge after the request");
    sync.extend((0..7).map(|i| edge(restart + 0.2 + 0.5 * f64::from(i))));
    LoopHeard {
        heads: vec![(0.0, 0.0)],
        holes: Vec::new(),
        excused: Vec::new(),
        wraps: vec![(4.0, 0.0), (8.0, 0.0), (12.0, 0.0)],
        sync,
        first: 0.0,
        sought,
        restart: Some(restart),
        seek_head: Some((1000.0, 1000.0)),
    }
}
/// The first edge of the new playback in [`made_up_recording`]'s readings.
const FIRST_NEW: usize = 29;

/// A run of exact silence is excused only where the profiler names an unbroken stretch of cycles lost over it in the
/// sink's graph, by nodes whose loss plays silence, only as long as those cycles (one cycle once, however many nodes
/// lost it) and only where the run follows them: a gap anywhere else, longer, ahead of the losses, over losses with
/// good cycles between them, at a loss of the meter or the recorder or of another driver's graph is still a gap. A
/// loss the profiler names no cycle of (a node's first record, a rise across records it is missing from, any jump by
/// more than one) excuses nothing, and one of the recorder's after the anchor excuses no later run.
#[test]
fn only_a_hole_at_a_cycle_the_profiler_names_is_excused() {
    const S: u64 = 1_000_000_000;
    const BUS: &str = "liascape-player-bus";
    const METER: &str = liascape_player::audio::bus::METER_NAME;
    let at = |n: u64, q: u64| 100 * S + n * q * S / 48_000;
    // The profiler's records of cycle `n` at quantum `q`, numbered `seq`, driven by `driver`; each follower's
    // `(id, name, xrun_count)`.
    let records = |n: u64, q: u64, seq: u64, driver: (u64, &str), followers: Vec<(u64, &str, u64)>| {
        let mut r = vec![
            format!("[{{ \"type\": \"info\", \"count\": {seq}, \"cpu_load0\": 0.1, \"cpu_load1\": 0.1, \"cpu_load2\": 0.1 }},"),
            format!(
                "{{ \"type\": \"clock\", \"flags\": 0, \"id\": {}, \"name\": \"{}\", \"nsec\": {}, \
                 \"rate\": \"1/48000\", \"position\": {}, \"duration\": {q}, \"delay\": 0, \"diff\": 1.0, \
                 \"next_nsec\": {}, \"transport\": \"stopped\", \"cycle\": {n}, \"xrun\": 0 }},",
                driver.0,
                driver.1,
                at(n, q),
                n * q,
                at(n + 1, q)
            ),
            format!(
                "{{ \"type\": \"driver\", \"id\": {}, \"name\": \"{}\", \"prev\": 1, \"signal\": 2, \"awake\": 3, \
                 \"finish\": 4, \"status\": \"finished\", \"latency\": \"{q}/48000\", \"xrun_count\": 0, \
                 \"pending\": 0, \"required\": 0 }},",
                driver.0,
                driver.1
            ),
        ];
        for (id, name, xruns) in followers {
            r.push(format!(
                "{{ \"type\": \"follower\", \"id\": {id}, \"name\": \"{name}\", \"prev\": 1, \"signal\": 2, \
                 \"awake\": 3, \"finish\": 4, \"status\": \"finished\", \"latency\": \"{q}/48000\", \
                 \"xrun_count\": {xruns}, \"async\": false, \"pending\": 0, \"required\": 1 }}]"
            ));
        }
        r
    };
    // The sink's cycles 1..`cycles` at quantum `q`, none for those in `dropped`.
    let scan = |q: u64,
                cycles: u64,
                dropped: std::ops::Range<u64>,
                followers: &dyn Fn(u64) -> Vec<(u64, &'static str, u64)>| {
        let mut scan = CycleScan::default();
        for n in (1..cycles).filter(|n| !dropped.contains(n)) {
            for l in records(n, q, n, (30, SINK), followers(n)) {
                scan.line(&l);
            }
        }
        scan
    };
    // At 1024 the bus and its meter have lost 3 before the measurement and lose one in cycle 10 (the same one), the
    // recorder one in cycle 200.
    let lost = scan(1024, 300, 0..0, &|n| {
        let bus = if n < 10 { 3 } else { 4 };
        vec![(41, BUS, bus), (42, METER, bus), (52, RECORDER, u64::from(n >= 200))]
    });
    let cycle = |node: &str, n: u64| LostCycle { node: node.into(), at_ns: at(n, 1024), frames: 1024 };
    assert_eq!(
        lost.lost,
        vec![cycle(BUS, 10), cycle(METER, 10), cycle(RECORDER, 200)],
        "the cycles each node lost"
    );
    let before = |node: &str| Untimed { node: node.into(), after_ns: None, by_ns: at(1, 1024), frames: 1024, n: 3 };
    assert_eq!(lost.untimed, vec![before(BUS), before(METER)], "the losses before a node's first record, untimed");
    // The recording starts at cycle 0 and is anchored there: s in it ↦ CLOCK_MONOTONIC ns.
    let map = |s: f64| at(0, 0) as f64 + s * 1e9;
    let explained =
        |holes: &[(f64, usize)], scan: &CycleScan| explained_holes(holes, &scan.lost, &scan.untimed, &map, 0.0);
    let s_of = |n: u64, q: u64| (at(n, q) - at(0, 0)) as f64 / 1e9;
    let at_loss = (s_of(10, 1024) + 0.012, 1024);
    let (excused, gaps) = explained(&[at_loss], &lost);
    assert_eq!(excused, vec![(at_loss, vec![BUS.to_string()])], "the hole at the bus's lost cycle");
    assert!(gaps.is_empty());
    for (what, hole) in [
        ("a gap 2 s from any lost cycle", (s_of(10, 1024) + 2.0, 1024)),
        ("a gap two cycles long at one cycle two nodes lost", (s_of(10, 1024) + 0.012, 2048)),
        ("a gap 200 ms after the lost cycle", (s_of(10, 1024) + 0.2, 1024)),
        ("a gap ending 3.7 ms before the lost cycle", (s_of(10, 1024) - 0.025, 1024)),
        ("a gap ending 38.7 ms before the lost cycle", (s_of(10, 1024) - 0.06, 1024)),
        ("a gap at the recorder's lost cycle (it records a cycle less, no silence)", (s_of(200, 1024) + 0.012, 1024)),
    ] {
        let (excused, gaps) = explained(&[hole], &lost);
        assert!(excused.is_empty() && gaps == vec![hole], "{what}: excused {excused:?}");
    }
    let second = (s_of(10, 1024) + 0.03, 1024);
    let (excused, gaps) = explained(&[at_loss, second], &lost);
    assert_eq!((excused.len(), gaps), (1, vec![second]), "a second hole at the same lost cycle");
    // The meter alone loses cycle 10: it takes the sound off the bus and leaves the sink playing.
    let lost = scan(1024, 300, 0..0, &|n| vec![(41, BUS, 0), (42, METER, u64::from(n >= 10))]);
    assert_eq!(explained(&[at_loss], &lost).1, vec![at_loss], "a gap at a cycle only the meter lost");
    // The recorder loses cycles 20, 21 and 22, the bus cycle 100: the recording runs 3 cycles early from cycle 22 on.
    let lost = scan(1024, 300, 0..0, &|n| vec![(41, BUS, u64::from(n >= 100)), (52, RECORDER, n.clamp(19, 22) - 19)]);
    let early = (s_of(100 - 3, 1024) + 0.012, 1024);
    assert_eq!(explained(&[early], &lost).0.len(), 1, "a hole the recorder's losses moved early");
    let unmoved = (s_of(100, 1024) + 0.012, 1024);
    assert_eq!(explained(&[unmoved], &lost).1, vec![unmoved], "a hole 3 cycles after the bus's loss, really");
    // The same 3 as one jump in cycle 22: which cycles it lost isn't known, so the recording's clock isn't either.
    let lost = scan(1024, 300, 0..0, &|n| {
        vec![(41, BUS, u64::from(n >= 100)), (52, RECORDER, 3 * u64::from(n >= 22))]
    });
    assert_eq!(explained(&[early], &lost).1, vec![early], "a hole after the recorder's jump");
    // A recorder loss just after a run starts moves it no further: the bus lost cycle 97, the run starts 10 ms before
    // cycle 100, in which the recorder loses one.
    let lost = scan(1024, 300, 0..0, &|n| {
        vec![(41, BUS, u64::from(n >= 97)), (52, RECORDER, u64::from(n >= 100))]
    });
    let before = (s_of(100, 1024) - 0.01, 1024);
    assert_eq!(explained(&[before], &lost).0.len(), 1, "a run the recorder lost a cycle in after it started");
    // The recorder's count rises over records the server dropped (50–59): the recording's clock is unknown from cycle
    // 49 on, known before it; and known again where the anchor comes after cycle 59.
    let lost = scan(1024, 300, 50..60, &|n| {
        vec![(41, BUS, u64::from(n >= 20) + u64::from(n >= 100)), (52, RECORDER, u64::from(n >= 55))]
    });
    let (sooner, later) = ((s_of(20, 1024) + 0.012, 1024), (s_of(100, 1024) + 0.012, 1024));
    let (excused, gaps) = explained(&[sooner, later], &lost);
    assert_eq!((excused.len(), gaps), (1, vec![later]), "a hole after the recorder's untimed loss");
    let anchored_later = explained_holes(&[later], &lost.lost, &lost.untimed, &map, s_of(70, 1024));
    assert_eq!(anchored_later.0.len(), 1, "the recorder's untimed loss before the anchor");
    // At 64 a stall of the player loses 36 cycles in a row (cycles 500–535): one hole as long, and no longer.
    let lost = scan(64, 1000, 0..0, &|n| vec![(41, BUS, n.clamp(499, 535) - 499)]);
    assert_eq!(lost.lost.len(), 36);
    let stall = (s_of(500, 64) + 0.002, 36 * 64);
    assert_eq!(explained(&[stall], &lost).0.len(), 1, "a hole as long as the cycles lost over it");
    let longer = (stall.0, 36 * 64 + 200);
    assert_eq!(explained(&[longer], &lost).1, vec![longer], "a hole longer than the cycles lost over it");
    // The same stall heard as two runs, 34 cycles and then 2 just after: the first leaves the last two to the second.
    let (first, then) = ((stall.0, 34 * 64), (s_of(534, 64) + 0.002, 2 * 64));
    let (excused, gaps) = explained(&[first, then], &lost);
    assert_eq!((excused.len(), gaps), (2, vec![]), "a stall heard as two runs");
    // Two cycles lost with four good ones between them (500, 505) explain no hole two cycles long.
    let lost = scan(64, 1000, 0..0, &|n| vec![(41, BUS, u64::from(n >= 500) + u64::from(n >= 505))]);
    let two = (s_of(500, 64) + 0.002, 2 * 64);
    assert_eq!(explained(&[two], &lost).1, vec![two], "a hole over two losses with good cycles between");
    // The bus loses cycle 500, mpv's stream 500 and 501 in two records: two cycles, not three.
    let lost = scan(64, 1000, 0..0, &|n| {
        vec![(41, BUS, u64::from(n >= 500)), (43, "liascape-player", n.clamp(499, 501) - 499)]
    });
    let three = (s_of(500, 64) + 0.002, 3 * 64);
    assert_eq!(explained(&[three], &lost).1, vec![three], "a hole three cycles long over two cycles lost");
    assert_eq!(explained(&[two], &lost).0.len(), 1, "a hole two cycles long over the same two");
    // mpv's stream alone jumps by 2 in 501: which cycles it lost isn't known, so it names none, not even 501.
    let lost = scan(64, 1000, 0..0, &|n| vec![(43, "liascape-player", 2 * u64::from(n >= 501))]);
    assert_eq!(lost.lost.len(), 0, "a jump by 2 names no cycle");
    assert_eq!(lost.untimed.iter().map(|u| u.n).collect::<Vec<_>>(), vec![2], "a jump by 2: both losses untimed");
    let one = (s_of(501, 64) + 0.002, 64);
    assert_eq!(explained(&[one], &lost).1, vec![one], "a hole one cycle long at a jump by 2");
    assert_eq!(explained(&[two], &lost).1, vec![two], "a hole two cycles long over a jump by 2");
    // The same 2 as single rises in 501 and 502: each names its cycle.
    let lost = scan(64, 1000, 0..0, &|n| vec![(43, "liascape-player", n.clamp(500, 502) - 500)]);
    assert_eq!((lost.lost.len(), lost.untimed.len()), (2, 0), "consecutive single rises: two cycles, none untimed");
    assert_eq!(explained(&[(s_of(501, 64) + 0.002, 2 * 64)], &lost).0.len(), 1, "a hole over two single rises");
    // Two streams of one name each lose cycle 501: one cycle.
    let lost = scan(64, 1000, 0..0, &|n| {
        vec![(43, "liascape-player", u64::from(n >= 501)), (44, "liascape-player", u64::from(n >= 501))]
    });
    assert_eq!(explained(&[two], &lost).1, vec![two], "a hole two cycles long at one cycle two nodes of a name lost");
    // The bus's count rises over records the server dropped (cycles 500–509): no time, so no excuse.
    let scanned = scan(64, 1000, 500..510, &|n| vec![(41, BUS, u64::from(n >= 505))]);
    let gap = Untimed { node: BUS.into(), after_ns: Some(at(499, 64)), by_ns: at(510, 64), frames: 64, n: 1 };
    assert_eq!((scanned.lost.len(), scanned.untimed), (0, vec![gap.clone()]), "a loss read after a gap in the records");
    // The bus is missing from the sink's records 500–509 and comes back with one more: no time either.
    let scanned = scan(64, 1000, 0..0, &|n| {
        if (500..510).contains(&n) { vec![] } else { vec![(41, BUS, u64::from(n >= 505))] }
    });
    assert_eq!((scanned.lost.len(), scanned.untimed), (0, vec![gap]), "a rise across records the node is missing from");
    // Another driver's graph, numbered on its own, interleaved with the sink's and its records first: its losses never
    // count, its numbering is no gap in the sink's, and what the bus lost before its first record is no loss in it.
    let mut scan2 = CycleScan::default();
    for n in 1..300 {
        for l in records(n, 1024, 1000 + n, (31, "Dummy-Driver"), vec![(60, "elsewhere", u64::from(n >= 50))]) {
            scan2.line(&l);
        }
        for l in records(n, 1024, n, (30, SINK), vec![(41, BUS, 2 + u64::from(n >= 100))]) {
            scan2.line(&l);
        }
    }
    let first = Untimed { node: BUS.into(), after_ns: None, by_ns: at(1, 1024), frames: 1024, n: 2 };
    assert_eq!(
        (scan2.lost, scan2.untimed),
        (vec![LostCycle { node: BUS.into(), at_ns: at(100, 1024), frames: 1024 }], vec![first]),
        "another driver's graph"
    );
}

/// What [`loop_checks`] says of `heard` at `quantum`: why it fails it, and whether that is a verdict.
fn judge(quantum: u32, heard: &LoopHeard) -> Result<(), (String, bool)> {
    loop_checks(quantum, HEAD_SECS, heard).map_err(|f| (f.why, f.judged))
}

/// The edge [`loop_checks`] holds to the steady sync after the seek is the new playback's first: one of the old's shown
/// between the seek's request and its restart is no reading of it.
#[test]
fn the_first_edge_after_a_seek_is_the_new_playbacks() {
    let mut heard = made_up_recording();
    assert_eq!(judge(1024, &heard), Ok(()));
    heard.sync[FIRST_NEW].off = Some(40.0);
    let (why, judged) = judge(1024, &heard).expect_err("the new playback's first edge 51 ms off");
    assert!(why.contains("first white edge after the seek") && judged, "{why}");
}

/// [`loop_checks`] gives no verdict where a run's captures missed what it judges (the first edge, the first after the
/// seek), and one where what it needs was seen.
#[test]
fn a_loop_run_missing_a_reading_gets_no_verdict() {
    let unjudged = |what: &str, quantum: u32, spoil: &dyn Fn(&mut LoopHeard)| {
        let mut heard = made_up_recording();
        spoil(&mut heard);
        match judge(quantum, &heard) {
            Err((_, false)) => {}
            other => panic!("{what}: {other:?}"),
        }
    };
    unjudged("the first edge not captured", 1024, &|h| h.sync[0].at = f64::NAN);
    unjudged("the first edge's frame dropped", 1024, &|h| h.sync[0].dropped = true);
    unjudged("the first edge after the seek not captured", 1024, &|h| h.sync[FIRST_NEW].at = f64::NAN);
    unjudged("the first after the seek: its frame dropped", 1024, &|h| h.sync[FIRST_NEW].dropped = true);
    for (what, quantum, i) in [("at the start", 1024, 0), ("after the seek", 1024, FIRST_NEW)] {
        let mut heard = made_up_recording();
        heard.sync[i].off = None;
        assert!(matches!(judge(quantum, &heard), Err((_, true))), "an edge seen and not heard {what}");
    }
    for (quantum, cut) in [(1024, 43.0), (64, 5.3)] {
        let mut heard = made_up_recording();
        heard.heads[0].1 = cut;
        assert!(matches!(judge(quantum, &heard), Err((_, true))), "a head cut {cut} ms at quantum {quantum}");
    }
}

/// What [`a_looping_videos_sound_has_no_gap_and_stays_in_sync`] holds a recording to.
fn loop_checks(_quantum: u32, sound: f64, heard: &LoopHeard) -> Result<(), Failed> {
    macro_rules! check {
        ($ok:expr, $($why:tt)+) => {
            let ok: bool = $ok;
            if !ok {
                return Err(Failed { why: format!($($why)+), judged: true });
            }
        };
    }
    // Too few readings to judge by: the captures were held up (a busy machine).
    macro_rules! enough {
        ($ok:expr, $($why:tt)+) => {
            let ok: bool = $ok;
            if !ok {
                return Err(Failed { why: format!($($why)+), judged: false });
            }
        };
    }
    let LoopHeard { heads, holes, excused: _, wraps, sync, first, sought, restart, seek_head } = heard;
    let own = (HEAD_SECS - sound) * 48_000.0;
    let (owns, holes): (Vec<_>, Vec<_>) = holes
        .iter()
        .copied()
        .partition::<Vec<(f64, usize)>, _>(|(_, n)| own > 0.0 && (*n as f64 - own).abs() <= 48.0);
    check!(holes.is_empty(), "exact silence in a looping clip's sound (s, samples): {holes:.3?}");
    check!(own == 0.0 || owns.len() >= 3, "the file's own silence missing from its passes: {owns:.3?}");
    let Some((&(_, start), rest)) = heads.split_first() else {
        return Err(Failed { why: "no sound".into(), judged: true });
    };
    // A source created playing is heard from its first sample: its start waits for its stream's link (`StreamSilence`
    // in `sources::mpv`). A head was cut here before: at 1024 by a negative `audio-delay` (43 ms), at 64 by an AAC's
    // encoder delay skipped twice (21 ms).
    check!(start.abs() < 3.0, "the first pass starts {start:.1} ms into the clip: its head was cut");
    // The seek's own restart, at its target: the AO's stream stays active over it (`audio-stream-silence`).
    let target = |p: f64| (p - 1000.0).abs() < 3.0;
    check!(
        seek_head.is_some_and(|(lo, hi)| target(lo) || target(hi) || (lo..hi).contains(&1000.0)),
        "the sound after the seek starts at {seek_head:.1?} ms, not where the seek put it (1000): {heads:.1?}"
    );
    // After the file's own silence each pass starts at its head.
    let wrap_heads: Vec<f64> = rest.iter().map(|(_, p)| *p).filter(|p| *p < 500.0).collect();
    check!(wrap_heads.iter().all(|p| p.abs() < 3.0), "a wrap cut the head of its pass: {wrap_heads:.1?} ms");
    // Over a wrap the recording runs on from the old pass's last sample into the new one's first, past the
    // file's own silence: nothing cut (above), nothing inserted (below).
    check!(wraps.len() >= 3, "fewer than 3 wraps in 14 s of a 4 s loop: {wraps:.2?}");
    let skip = -own / 48.0;
    check!(
        wraps.iter().all(|(_, lost)| (lost - skip).abs() < if own > 0.0 { 1.0 } else { 0.5 }),
        "a wrap cuts or inserts sound (s, ms; the file's silence reads {skip:.1}): {wraps:.2?}"
    );
    // In sync on every pass, from the first white edge (0.2 s in) and the first after the seek on. Measured from
    // the source's texture against a recording anchored on the bus meter, hops before the sink: the steady value is
    // bounded loosely (where sound and picture meet is held by
    // `a_videos_sound_leaves_the_sink_when_its_picture_is_presented`) and the edges are held to it. A single edge reads only as well as the captures around it are timed (8-15 ms
    // apart: up to 8 ms off the steady value, measured), so a drift is looked for in each pass's median (a wrap that
    // moved the picture would move every later pass by as much). A frame mpv dropped moves its edge on by a frame or
    // two and is no reading. A busy machine also shows a frame late now and then with nothing dropped (one edge 14 ms
    // off, the next in step: measured): sound and picture apart move every edge after it, so an edge counts as off
    // with the next one off the same way, but for the first edge and the first after the seek, where a start that
    // settles over its first second shows.
    let opening = edge_at(sync, first + 0.2);
    enough!(opening.is_some_and(|e| !e.dropped), "the first white edge unseen, or its frame dropped: {sync:.1?}");
    check!(opening.is_some_and(|e| e.off.is_some()), "the first white edge unheard: {sync:.1?}");
    let readable = |e: &&Edge| e.off.is_some() && !e.dropped;
    let before: Vec<Edge> = sync.iter().filter(readable).copied().filter(|e| e.at < *sought).collect();
    enough!(before.len() >= 18, "only {} white edges heard before the seek", before.len());
    let first_s = before[0].at;
    let steady = steady_of(&before, first_s + 1.5, *sought);
    enough!(steady.len() >= 12, "only {} edges read closely enough for the steady sync: {sync:.1?}", steady.len());
    let steady_ms = median(&steady);
    check!((-45.0..15.0).contains(&steady_ms), "sound minus picture {steady_ms:.1} ms: {sync:.1?}");
    let off = |e: &Edge| e.off.map_or(0.0, |d| d - steady_ms);
    let is_off = |e: &Edge| off(e).abs() > EDGE_TOL + e.slack;
    let both: Vec<(Edge, Edge)> = before
        .windows(2)
        .filter(|w| is_off(&w[0]) && is_off(&w[1]) && off(&w[0]).signum() == off(&w[1]).signum())
        .map(|w| (w[0], w[1]))
        .collect();
    check!(both.is_empty(), "edges off the steady {steady_ms:.1} ms, each with the next: {both:.1?}");
    check!(!is_off(&before[0]), "the first white edge is off the steady {steady_ms:.1} ms: {:.1?}", before[0]);
    let drift: Vec<(usize, f64)> = (0..)
        .map(|k| *first + HEAD_SECS * k as f64)
        .take_while(|from| from < sought)
        .enumerate()
        .filter_map(|(k, from)| {
            let pass = steady_of(&before, from.max(first_s + 1.5), from + HEAD_SECS);
            (pass.len() >= 3).then(|| (k, median(&pass) - steady_ms))
        })
        .collect();
    enough!(drift.len() >= 3, "fewer than 3 passes to compare: {drift:.1?}");
    check!(
        drift.iter().all(|(_, d)| d.abs() <= 4.0),
        "a pass's sync moved off the steady {steady_ms:.1} ms (pass, ms): {drift:.1?}"
    );
    // After the seek: its first edge, and the rest by their median. The old playback's picture goes on until the seek
    // is done; the new one's first white edge is the clip's at 1.2 s, 0.2 s after the sound restarts at its 1 s mark.
    let resumed = restart.map_or(f64::NAN, |r| r + 0.1);
    let first_new = edge_at(sync, resumed + 0.1);
    enough!(
        first_new.is_some_and(|e| !e.dropped),
        "the first white edge after the seek unseen, or its frame dropped: {sync:.1?}"
    );
    check!(first_new.is_some_and(|e| e.off.is_some()), "the first white edge after the seek unheard: {sync:.1?}");
    let after: Vec<Edge> = sync.iter().filter(readable).copied().filter(|e| e.at > resumed).collect();
    check!(
        !is_off(&after[0]),
        "the first white edge after the seek is off the {steady_ms:.1} ms before it: {:.1?}",
        after[0]
    );
    let rest = steady_of(&after, after[0].at + 0.01, f64::MAX);
    enough!(rest.len() >= 3, "only {} edges after the seek read closely enough: {after:.1?}", rest.len());
    let rest_ms = median(&rest);
    check!(
        (rest_ms - steady_ms).abs() <= 4.0,
        "{rest_ms:.1} ms after the seek, {steady_ms:.1} before it ({} edges): {after:.1?}",
        rest.len()
    );
    Ok(())
}

/// Where a white edge of [`head_clip`] was seen (CLOCK_MONOTONIC ns): between the reads of the last capture that
/// showed the picture dark and the first that showed it white.
#[derive(Debug, Clone, Copy)]
struct EdgeSeen {
    from: i64,
    to: i64,
}

/// Sound minus picture (ms) at each white edge `seen` (only those read to within [`COARSE`]): where in [`head_clip`] the
/// sink's sound was at the moment the edge was seen, less the edge's own position. With each, the edge's time (s from
/// `t0`, ns).
fn sound_minus_picture(seen: &[EdgeSeen], rec: &common::pw::Timed, lag: i64, chirp: &[f32], t0: i64) -> Vec<(f64, f64)> {
    seen.iter()
        .filter(|s| (s.to - s.from) as f64 / 2e6 <= COARSE)
        .filter_map(|s| {
            let at = (s.from + s.to) / 2;
            let i = rec.sample_at(at + lag)?;
            let p = chirp_pos(&rec.left, chirp, i)? as f64 / 48.0;
            let edge = ((p - 200.0) / 500.0).round() * 500.0 + 200.0;
            Some(((at - t0) as f64 / 1e9, p - edge))
        })
        .collect()
}

/// [`head_clip`] at 30 fps looping on a private graph at `quantum`, recorded at the sink on the graph's clock
/// ([`common::pw::TimedSinkRecording`]) while its picture is watched on the source's texture and on an output (the
/// last frame it composed: what it presents): sound minus picture at each white edge from 1 s in, on the texture and
/// at the output.
fn av_at_sink_and_output(quantum: u32) -> Option<(Vec<(f64, f64)>, Vec<(f64, f64)>)> {
    use liascape_player::audio::meter::mono_ns;
    let (serial, root, pw) = private_pw()?;
    let st = pw
        .command("pw-metadata")
        .args(["-n", "settings", "0", "clock.force-quantum", &quantum.to_string()])
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(st.success());
    let srv = scene_audio_serve(&pw, root.clone(), serial);
    let mut c = srv.client();
    if !rt_graph_or_skip(&pw, &mut c) {
        return None;
    }
    let (clip, chirp) = head_clip(30, HEAD_SECS);
    let rec = common::pw::TimedSinkRecording::start(&pw.run_dir());
    let scratch = MemDir::new(&root, &format!("liascape-av-{}-{quantum}", std::process::id()));
    let v = create_src(&mut c, json!({"path": s(&clip), "loop": true}));
    show_all(&mut c, &v);
    let shown = mono_ns();
    let png = scratch.0.join("av.png");
    // A capture says when it read the picture (`read_ms`, the player's clock: as it took the request), so an edge
    // lies between the last dark capture's read and the first white one's. Not when the test asked: the player reads
    // a client's next request only once its capture before is written (per-client FIFO), tens of ms on. A few are
    // kept in flight so the next is there to take at once. The two targets take turns: both over the same passes.
    // The player's clock on this one's: the closest of a few bus probes' `now_ms` to the middle of their round trip.
    let player_ns = (0..20)
        .map(|_| {
            let a = mono_ns();
            let p = bus_now(&mut c);
            let b = mono_ns();
            (b - a, (p * 1e6) as i64 - (a + b) / 2)
        })
        .min()
        .expect("probed")
        .1;
    const IN_FLIGHT: u64 = 4;
    let targets = [(v.as_str(), 32, 32), ("out:VIRTUAL-2", 160, 90)];
    // Per target: its edges, whether it showed white last, and its last dark capture's request.
    let mut seen: [(Vec<EdgeSeen>, bool, Option<i64>); 2] = Default::default();
    let mut asked = std::collections::VecDeque::new();
    let started = Instant::now();
    let mut n = 0u64;
    loop {
        while asked.len() < IN_FLIGHT as usize && started.elapsed() < Duration::from_secs(12) {
            n += 1;
            let k = (n % 2) as usize;
            let path = png.with_extension(format!("{}.png", n % (IN_FLIGHT + 1)));
            let req = json!({"id": 900_000 + n, "cmd": "capture", "args": {"target": targets[k].0, "path": s(&path)}});
            asked.push_back((900_000 + n, k, path));
            c.w.write_all(format!("{req}\n").as_bytes()).unwrap();
            std::thread::sleep(Duration::from_millis(1));
        }
        let Some((id, k, path)) = asked.pop_front() else { break };
        let reply = loop {
            let m = c.read_msg().expect("capture reply");
            if m.get("event").is_none() {
                break m;
            }
        };
        assert_eq!(reply["id"], json!(id), "replies in request order");
        if reply["ok"] != json!(true) {
            continue;
        }
        let at = (reply["result"]["read_ms"].as_f64().expect("read_ms") * 1e6) as i64 - player_ns;
        let white = png_pixel(&path, targets[k].1, targets[k].2)[0] > 128;
        let (edges, was_white, last_dark) = &mut seen[k];
        if white && !*was_white {
            if let Some(from) = *last_dark {
                edges.push(EdgeSeen { from, to: at });
            }
        }
        *was_white = white;
        if !white {
            *last_dark = Some(at);
        }
    }
    let [(tex, ..), (out, ..)] = seen;
    for (target, edges) in [(&v, &tex), (&"out".to_string(), &out)] {
        let mut w: Vec<f64> = edges.iter().map(|e| (e.to - e.from) as f64 / 2e6).collect();
        w.sort_by(f64::total_cmp);
        println!("q{quantum}: {target}: {} edges, read to ± (ms) {w:.1?}", edges.len());
    }
    let (timed, lag) = rec.stop();
    println!("q{quantum}: the recording's times run {:.2} ms behind the sink's", lag as f64 / 1e6);
    // From 1 s in: how a start settles is `a_looping_videos_sound_has_no_gap_and_stays_in_sync`'s.
    let steady = |s: Vec<EdgeSeen>| -> Vec<(f64, f64)> {
        sound_minus_picture(&s, &timed, lag, &chirp, shown).into_iter().filter(|(t, _)| *t >= 1.0).collect()
    };
    Some((steady(tex), steady(out)))
}

/// One refresh of the test's outputs (60 Hz), ms.
const REFRESH_MS: f64 = 1000.0 / 60.0;
/// How far (ms) a reading may be off: half a refresh (an edge reads to ±2–4 ms, a median of 20 to about 1).
const AV_TOL_MS: f64 = REFRESH_MS / 2.0;

/// A video's sound leaves the sink when its picture is presented, at PipeWire's default quantum and at a small one:
/// measured where they are heard and seen — the sound by the graph cycle the sink played it in, the picture by the
/// frame an output composed — not on the player's bus meter. A frame reaches the source's texture when its sound
/// leaves the sink, and an output presents it at its next refresh: sound minus picture is 0 on the texture and 0 to a
/// refresh at the output (where in that refresh is the run's luck: a 30 fps clip on a 60 Hz output), each read to
/// half a refresh. The texture is the closer check: at the output a quantum too much or too little at 1024 frames
/// (21 ms) could hide in the refresh.
#[test]
fn a_videos_sound_leaves_the_sink_when_its_picture_is_presented() {
    for quantum in [1024, 64] {
        let Some((tex, out)) = av_at_sink_and_output(quantum) else { return };
        let ms = |v: &[(f64, f64)]| v.iter().map(|e| e.1).collect::<Vec<_>>();
        let (t, o) = (median(&ms(&tex)), median(&ms(&out)));
        println!("q{quantum}: sound minus picture on the texture {t:.1} ms over {} edges (s, ms): {:.1?}", tex.len(), tex);
        println!("q{quantum}: sound minus picture at the output {o:.1} ms over {} edges (s, ms): {:.1?}", out.len(), out);
        assert!(tex.len() >= 10 && out.len() >= 10, "q{quantum}: only {}, {} white edges read", tex.len(), out.len());
        assert!(t.abs() <= AV_TOL_MS, "q{quantum}: sound minus picture on the texture {t:.1} ms (±{AV_TOL_MS:.1})");
        assert!(
            (-AV_TOL_MS..=REFRESH_MS + AV_TOL_MS).contains(&o),
            "q{quantum}: sound minus picture at the output {o:.1} ms (0 to {REFRESH_MS:.1}, ±{AV_TOL_MS:.1})"
        );
    }
}

/// Where [`heads_over_starts_and_seeks`] seeks each playback to (ms into [`head_clip`]).
const SEEK_TO_MS: f64 = 2500.0;

/// What [`heads_over_starts_and_seeks`] heard: where in the clip the sound (re)starts after each run of exact silence.
struct HeadsHeard {
    /// At each new playback (ms into the clip): 0 when its first sample is heard.
    starts: Vec<f64>,
    /// After each seek (ms into the clip): [`SEEK_TO_MS`] when the sound restarts at the seek's target.
    seeks: Vec<f64>,
    /// Restarts at neither (the sound back after a hole, or unreadable: NaN): `(s in the recording, ms)`.
    other: Vec<(f64, f64)>,
}

/// What each cycle of [`heads_over_starts_and_seeks`] does between its switch to the clip and its switch back to black.
#[derive(Clone, Copy, PartialEq, Debug)]
enum HeadCycle {
    /// A seek to [`SEEK_TO_MS`], a quick pause with the same seek in it and the un-pause; after the switch back, the
    /// clip created already playing and shown at once.
    Quick,
    /// A pause longer than `sources::mpv`'s `STREAM_SILENCE_HOLD` (5 s), a seek to [`SEEK_TO_MS`] in it, the un-pause.
    Long,
}

/// `cycles` times on a private graph at `quantum`: a switch (a 200 ms fade) from black to [`head_clip`], then what `mode`
/// says, a switch back to black; the graph cycles lost meanwhile ([`lost_cycles`]) and what the sink heard.
fn heads_over_starts_and_seeks(quantum: u32, cycles: usize, mode: HeadCycle) -> Option<(LostCycles, HeadsHeard)> {
    let (serial, root, pw) = private_pw()?;
    let st = pw
        .command("pw-metadata")
        .args(["-n", "settings", "0", "clock.force-quantum", &quantum.to_string()])
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(st.success());
    let srv = scene_audio_serve(&pw, root.clone(), serial);
    let mut c = srv.client();
    if !rt_graph_or_skip(&pw, &mut c) {
        return None;
    }
    let (clip, chirp) = head_clip(30, HEAD_SECS);
    let scratch = MemDir::new(&root, &format!("liascape-heads-{}-{quantum}", std::process::id()));
    let wav = scratch.0.join("sink.wav");
    let black = color(&mut c, [0, 0, 0]);
    show_all(&mut c, &black);
    let mut rec = Recorder(Some(record_sink_rt(&pw, &wav).0));
    let switch = |c: &mut Client, to: Value| {
        c.ok("transition", json!({"outputs": "out:*", "to": to, "effect_id": "fade", "duration_ms": 200}));
    };
    for _ in 0..cycles {
        switch(&mut c, json!({"path": s(&clip)}));
        std::thread::sleep(Duration::from_millis(700));
        // B is the layer's content once its fade is over.
        let v = content(&mut c, "VIRTUAL-1");
        let seek = |c: &mut Client| {
            c.ok("set", json!({"path": format!("{v}.position"), "value": SEEK_TO_MS / 1000.0}));
        };
        let pause = |c: &mut Client, p: bool| {
            c.ok("set", json!({"path": format!("{v}.paused"), "value": p}));
        };
        let ms = |n: u64| std::thread::sleep(Duration::from_millis(n));
        if mode == HeadCycle::Quick {
            seek(&mut c);
            ms(500);
        }
        pause(&mut c, true);
        ms(if mode == HeadCycle::Quick { 300 } else { 5600 });
        seek(&mut c);
        ms(200);
        pause(&mut c, false);
        ms(500);
        switch(&mut c, json!({"kind": "color", "color": [0, 0, 0]}));
        ms(400);
        if mode == HeadCycle::Quick {
            let id = create_src(&mut c, json!({"path": s(&clip)}));
            show_all(&mut c, &id);
            ms(900);
            show_all(&mut c, &black);
            c.ok("destroy", json!({"id": id}));
            ms(400);
        }
    }
    let lost = lost_cycles(&pw);
    let (left, _) = stop_sink_recording(rec.0.take().expect("recording"), &wav);
    drop(scratch);
    // Read 50 ms into each restart after a seek, 400 ms into a new playback (past its fade and the wait for its sound
    // before it: `onset::ONSET_TIMEOUT`); a quantum lost before it moves the reading by as much.
    const IN: usize = 2400;
    const FADE_IN: usize = 19_200;
    let mut heard = HeadsHeard { starts: Vec::new(), seeks: Vec::new(), other: Vec::new() };
    let mut played = Vec::new();
    let mut i = 0;
    while i < left.len() {
        if left[i] != 0.0 {
            i += 1;
            continue;
        }
        let b = i;
        while i < left.len() && left[i] == 0.0 {
            i += 1;
        }
        if i - b < 16 || i + FADE_IN + CHIRP_W >= left.len() {
            continue;
        }
        let at = i as f64 / 48_000.0;
        // A new playback fades in (`FADE_IN`): read it once the fade is over.
        let read = |n: usize| chirp_pos(&left, &chirp, i + n).map(|p| (p as f64 - n as f64) / 48.0);
        match read(IN) {
            Some(ms) if (ms - SEEK_TO_MS).abs() < 100.0 => heard.seeks.push(ms),
            _ => match read(FADE_IN) {
                Some(ms) if ms.abs() < 100.0 => {
                    heard.starts.push(ms);
                    // The seek lands 0.5–0.6 s after B's sound starts.
                    played.push(i + 14_400..(i + 62_400).min(left.len()));
                }
                ms => heard.other.push((at, ms.unwrap_or(f64::NAN))),
            },
        }
    }
    for span in played {
        heard.seeks.extend(gapless_restarts(&left, &chirp, SEEK_TO_MS, span));
    }
    Some((lost, heard))
}

/// Where in the clip (ms) the sound restarts wherever it jumps to near `to_ms` with no exact silence before it (a
/// seek mpv makes within a graph cycle): the first sample from which the recording follows the chirp from there on, the
/// old sound up to it.
fn gapless_restarts(left: &[f32], chirp: &[f32], to_ms: f64, within: std::ops::Range<usize>) -> Vec<f64> {
    let track = chirp_track(left, chirp, within.start, within.end);
    let mut out = Vec::new();
    for w in track.windows(2) {
        let ((a0, p0), (a1, p1)) = (w[0], w[1]);
        let (d0, d1) = (p0 as i64 - a0 as i64, p1 as i64 - a1 as i64);
        let span = a0..(a1 + CHIRP_W).min(left.len());
        if (d1 - d0).abs() < 480
            || (p1 as f64 / 48.0 - to_ms).abs() > 200.0
            || left[span.clone()].windows(2).any(|z| z[0] == 0.0 && z[1] == 0.0)
        {
            continue;
        }
        // The new sound's level, fitted on the clean window after the jump.
        let at = |i: usize| chirp[(i as i64 + d1) as usize];
        let (num, den) = (a1..a1 + CHIRP_W).fold((0.0f64, 0.0f64), |(n, d), i| {
            (n + f64::from(left[i]) * f64::from(at(i)), d + f64::from(at(i)).powi(2))
        });
        let g = (num / den) as f32;
        let fits = |i: usize| (left[i] - g * at(i)).abs() < 0.01;
        if let Some(r) = span.clone().find(|&r| r + 32 <= a1 + CHIRP_W && (r..r + 32).all(fits)) {
            out.push((r as i64 + d1) as f64 / 48.0);
        }
    }
    out
}

/// A sound is heard from its first sample: at every switch to a video, after every seek, at the un-pause of a quick
/// pause and at a video created already playing, at PipeWire's default quantum and at a small one. PipeWire runs mpv's
/// AO stream before its link to the bus carries its sound whenever it turns active: mpv's `audio-stream-silence` keeps
/// it active through pauses and seeks, and an un-pause or a start waits for the link (`sources::mpv`'s `StreamSilence`).
/// Without the silent stream, at 64, 13 switches of 24 lost 1–2 quanta and 11 seeks of 24 started a quantum early.
#[test]
fn a_sound_is_heard_from_its_first_sample_at_every_start_and_seek() {
    judge_heads(HeadCycle::Quick, 10);
}

/// A sound is heard from its first sample after a pause long enough to stop the AO's silent stream (`sources::mpv`'s
/// `STREAM_SILENCE_HOLD`): the un-pause reopens it and waits for its link to the bus.
#[test]
fn a_sound_is_heard_from_its_first_sample_after_a_long_pause() {
    judge_heads(HeadCycle::Long, 3);
}

/// [`heads_over_starts_and_seeks`] at quantum 64 and 1024: every start and every seek heard from its first sample.
/// A graph cycle lost to the scheduler (a node woke too late) cuts sound the same way; a run whose graph lost any (or
/// whose losses aren't known) that failed is run again, up to `RUNS` times.
fn judge_heads(mode: HeadCycle, cycles: usize) {
    const RUNS: usize = 3;
    let (n_starts, n_seeks) = match mode {
        HeadCycle::Quick => (2 * cycles, 2 * cycles),
        HeadCycle::Long => (cycles, cycles),
    };
    for quantum in [64, 1024] {
        for run in 1..=RUNS {
            let Some((lost, heard)) = heads_over_starts_and_seeks(quantum, cycles, mode) else { return };
            let q_ms = f64::from(quantum) / 48.0;
            // Quanta lost at each restart (a negative count: sound from before the target).
            let quanta = |v: &[f64], at: f64| {
                let mut n = std::collections::BTreeMap::<i64, usize>::new();
                for ms in v {
                    *n.entry(((ms - at) / q_ms).round() as i64).or_default() += 1;
                }
                n
            };
            let (starts, seeks) = (quanta(&heard.starts, 0.0), quanta(&heard.seeks, SEEK_TO_MS));
            let q = format!("{mode:?} q{quantum} run {run}");
            println!("{q}: graph cycles lost {lost:?}");
            println!("{q}: starts, quanta lost: how many {starts:?} ({} read of {n_starts})", heard.starts.len());
            println!("{q}: seeks, quanta lost: how many {seeks:?} ({} read of {n_seeks})", heard.seeks.len());
            println!("{q}: starts (ms into the clip) {:.2?}", heard.starts);
            println!("{q}: seeks (ms into the clip) {:.2?}", heard.seeks);
            println!("{q}: other restarts (s in the recording, ms into the clip) {:.3?}", heard.other);
            let whole = |n: &std::collections::BTreeMap<i64, usize>| n.keys().all(|k| *k == 0);
            let why = if heard.starts.len() != n_starts {
                format!("{} starts read of {n_starts}", heard.starts.len())
            } else if heard.seeks.len() < n_seeks {
                format!("only {} seeks read of {n_seeks}", heard.seeks.len())
            } else if !whole(&seeks) || !whole(&starts) {
                format!("restarts lost sound (quanta lost: how many): starts {starts:?}, seeks {seeks:?}")
            } else if !heard.other.is_empty() {
                format!("sound restarted after a hole, or unreadably: {:.3?}", heard.other)
            } else {
                break;
            };
            assert!(
                lost.as_ref().is_none_or(|l| !l.is_empty()) && run < RUNS,
                "{mode:?} q{quantum}: {why} (graph cycles lost: {lost:?}, run {run} of {RUNS})"
            );
            println!("{q}: lost graph cycles ({lost:?}), which cut sound the same way: again ({why})");
        }
    }
}

/// CPU ticks (user + system) and context switches (voluntary + involuntary, every thread) of `pid` so far.
fn proc_cost(pid: u32) -> (u64, u64) {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let f: Vec<&str> = stat.rsplit_once(')').unwrap().1.split_whitespace().collect();
    let ticks = f[11].parse::<u64>().unwrap() + f[12].parse::<u64>().unwrap();
    let mut switches = 0;
    for t in std::fs::read_dir(format!("/proc/{pid}/task")).unwrap().flatten() {
        let Ok(st) = std::fs::read_to_string(t.path().join("status")) else { continue };
        for l in st.lines() {
            let v = l.strip_prefix("voluntary_ctxt_switches:").or_else(|| l.strip_prefix("nonvoluntary_ctxt_switches:"));
            if let Some(v) = v {
                switches += v.trim().parse::<u64>().unwrap();
            }
        }
    }
    (ticks, switches)
}

/// A pause held past `sources::mpv`'s `STREAM_SILENCE_HOLD` (5 s) stops each AO's silent stream, which runs through a
/// short pause so its un-pause is heard whole (`a_sound_is_heard_from_its_first_sample_at_every_start_and_seek`): with
/// two paused videos the running streams cost the player ~2.5 times its context switches a second. The sound comes
/// back at the un-pause.
#[test]
fn a_long_pause_stops_the_silent_stream() {
    let Some((serial, root, pw)) = private_pw() else { return };
    let srv = scene_audio_serve(&pw, root.clone(), serial);
    let mut c = srv.client();
    let (clip, _) = head_clip(30, 20.0);
    for o in ["out:VIRTUAL-1", "out:VIRTUAL-2"] {
        c.ok(
            "transition",
            json!({"outputs": o, "to": {"path": s(&clip), "loop": true}, "effect_id": "fade", "duration_ms": 200}),
        );
    }
    let loud = |c: &mut Client| {
        let r = c.call("probe", json!({"name": "meter.window", "args": {"last_ms": 200, "samples": false}}));
        r["result"]["median_db"].as_f64().is_some_and(|db| db > -40.0).then_some(())
    };
    wait_for(Duration::from_secs(5), "both videos heard", || loud(&mut c));
    c.ok("set", json!({"path": "player.paused", "value": true}));
    let paused = Instant::now();
    let pid = srv.child.as_ref().unwrap().id();
    let tck = unsafe { libc::sysconf(libc::_SC_CLK_TCK) } as f64;
    // The player's CPU % and context switches a second from `from` to `to` after the pause.
    let cost = |from: f64, to: f64| {
        std::thread::sleep(Duration::from_secs_f64(from).saturating_sub(paused.elapsed()));
        let (b, t) = (proc_cost(pid), Instant::now());
        std::thread::sleep(Duration::from_secs_f64(to).saturating_sub(paused.elapsed()));
        let (a, secs) = (proc_cost(pid), t.elapsed().as_secs_f64());
        ((a.0 - b.0) as f64 / tck / secs * 100.0, (a.1 - b.1) as f64 / secs)
    };
    let held = cost(1.0, 4.0);
    let stopped = cost(7.0, 12.0);
    println!("paused, the player's CPU % and context switches a second: streams held {held:.1?}, stopped {stopped:.1?}");
    assert!(
        stopped.1 < held.1 * 0.6,
        "a long pause kept the silent streams running: {:.0} context switches a second 1–4 s into the pause, {:.0} \
         7–12 s in",
        held.1,
        stopped.1
    );
    c.ok("set", json!({"path": "player.paused", "value": false}));
    wait_for(Duration::from_secs(3), "the sound back after a long pause", || loud(&mut c));
}

/// Left half red over yellow, right half green over blue.
fn span_quarters() -> PathBuf {
    common::drawn_png("api-span-quarters", (640, 180), |x, y| match (x < 320, y < 90) {
        (true, true) => [255, 0, 0],
        (false, true) => [0, 255, 0],
        (true, false) => [255, 255, 0],
        (false, false) => [0, 0, 255],
    })
}

/// Two outputs side by side as one 2×1 canvas; VIRTUAL-1 has twice VIRTUAL-2's pixels.
fn two_wide() -> Value {
    json!({"VIRTUAL-1": [0, 0, 640, 360, 1280, 360], "VIRTUAL-2": [640, 0, 640, 360, 1280, 360]})
}

/// `out`'s composed frame as a PNG.
fn shot(srv: &Serve, c: &mut Client, out: &str) -> PathBuf {
    let path = srv.path(&format!("{out}.png"));
    c.ok("capture", json!({"target": format!("out:{out}"), "path": s(&path)}));
    path
}

/// The colours near `out`'s four corners: top left, top right, bottom left, bottom right.
fn corners(srv: &Serve, c: &mut Client, out: &str) -> [[u8; 3]; 4] {
    let path = shot(srv, c, out);
    let (w, h) = if out == "VIRTUAL-1" { (640, 360) } else { (320, 180) };
    [(1, 1), (9, 1), (1, 9), (9, 9)].map(|(x, y)| {
        let p = png_pixel(&path, w * x / 10, h * y / 10);
        // ordered dither: ±1
        [p[0], p[1], p[2]].map(|v| if v > 250 { 255 } else if v < 5 { 0 } else { v })
    })
}

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const YELLOW: [u8; 3] = [255, 255, 0];

/// `outputs.span` on what is playing: each output shows its part at the next frame, a changed and
/// a cleared one too, all from the one source, which never reloads.
#[test]
fn spans_apply_live_to_one_source() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["source."]}));
    let img = create_src(&mut c, json!({"kind": "image", "path": s(&span_quarters())}));
    show_all(&mut c, &img);
    c.ok("set", json!({"path": "lay:*:main.fit", "value": "stretch"}));
    c.step(16);
    c.step(16);
    let whole = [RED, GREEN, YELLOW, BLUE];
    assert_eq!(corners(&srv, &mut c, "VIRTUAL-1"), whole, "no span: the whole picture");
    c.drain_events();

    let r = c.ok("outputs.span", json!({"spans": two_wide()}));
    assert_eq!(r, json!({"targets": ["out:VIRTUAL-1", "out:VIRTUAL-2"], "waiting": []}));
    c.step(16);
    assert_eq!(corners(&srv, &mut c, "VIRTUAL-1"), [RED, RED, YELLOW, YELLOW], "left");
    assert_eq!(corners(&srv, &mut c, "VIRTUAL-2"), [GREEN, GREEN, BLUE, BLUE], "right");

    // Moved: stacked, VIRTUAL-2 on top.
    c.ok(
        "outputs.span",
        json!({"spans": {"VIRTUAL-1": [0, 9, 16, 9, 16, 18], "VIRTUAL-2": [0, 0, 16, 9, 16, 18]}}),
    );
    c.step(16);
    assert_eq!(corners(&srv, &mut c, "VIRTUAL-1"), [YELLOW, BLUE, YELLOW, BLUE], "below");
    assert_eq!(corners(&srv, &mut c, "VIRTUAL-2"), [RED, GREEN, RED, GREEN], "above");

    // One cleared, by a plain `set`.
    c.ok("set", json!({"path": "out:VIRTUAL-1.span", "value": null}));
    c.step(16);
    assert_eq!(corners(&srv, &mut c, "VIRTUAL-1"), whole, "cleared");
    assert_eq!(corners(&srv, &mut c, "VIRTUAL-2"), [RED, GREEN, RED, GREEN], "kept");
    let st = c.ok("state", json!({}));
    let span_of = |name: &str| {
        let o = st["outputs"].as_array().unwrap().iter().find(|o| o["name"] == name).unwrap();
        o["span"].clone()
    };
    assert_eq!(span_of("VIRTUAL-1"), Value::Null);
    assert_eq!(span_of("VIRTUAL-2"), json!([0.0, 0.0, 16.0, 9.0, 16.0, 18.0]));

    let probe = c.ok("probe", json!({"name": "sources"}));
    assert_eq!(probe["sources"].as_array().unwrap().len(), 1, "one source: {probe}");
    let evs = c.drain_events();
    assert!(evs.is_empty(), "it never reloaded: {evs:?}");
}

/// A video across two outputs, played, paused, sped up and sought: both draw the same frame of the
/// one decoder.
#[test]
fn a_spanned_video_plays_as_one() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    // Its marker (the frame's number as a grey level) fills the top left 64×64 px.
    let clip = ensure_clip("frame_index_120", ClipSpec::FrameIndex { frames: 120 });
    let v = create_src(&mut c, json!({"path": s(&clip)}));
    show_all(&mut c, &v);
    // The marker's left half on VIRTUAL-1, its right half on VIRTUAL-2, in the clip's own pixels.
    c.ok(
        "outputs.span",
        json!({"spans": {"VIRTUAL-1": [0, 0, 32, 32, 1920, 1080],
                         "VIRTUAL-2": [32, 0, 32, 32, 1920, 1080]}}),
    );
    let frame = |c: &mut Client| {
        let a = png_pixel(&shot(&srv, c, "VIRTUAL-1"), 320, 180);
        let b = png_pixel(&shot(&srv, c, "VIRTUAL-2"), 100, 90);
        near(b, [a[0], a[1], a[2]], 1, "both on the same frame");
        a[0]
    };
    for _ in 0..20 {
        c.step(16);
    }
    let at_304ms = frame(&mut c);
    assert!(at_304ms.abs_diff(9) <= 1, "frame {at_304ms} at 0.304 s");
    c.ok("set", json!({"path": format!("{v}.speed"), "value": 2.0}));
    for _ in 0..20 {
        c.step(16);
    }
    let faster = frame(&mut c);
    assert!(faster.abs_diff(28) <= 2, "frame {faster} after 0.32 s more at twice the speed");
    c.ok("set", json!({"path": "player.paused", "value": true}));
    c.step(16);
    let paused = frame(&mut c);
    for _ in 0..5 {
        c.step(16);
    }
    assert_eq!(frame(&mut c), paused, "paused");
    c.ok("set", json!({"path": "player.paused", "value": false}));
    c.ok("set", json!({"path": format!("{v}.position"), "value": 2.0}));
    for _ in 0..3 {
        c.step(16);
    }
    let sought = frame(&mut c);
    assert!(sought.abs_diff(61) <= 2, "frame {sought} after a seek to 2 s");
    let probe = c.ok("probe", json!({"name": "sources"}));
    assert_eq!(probe["sources"].as_array().unwrap().len(), 1, "one decoder: {probe}");
}

/// `outputs.span` sets every rectangle or, with one wrong, none; nonsense is an error with a hint
/// on both ways in, never a panic.
#[test]
fn spans_are_set_all_or_none() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let good = json!([0, 0, 1, 1, 2, 1]);
    for (bad, code) in [
        (json!([0, 0, 1, 1]), "bad_type"),
        (json!("left"), "bad_type"),
        (json!(true), "bad_type"),
        (json!([0, 0, 1, 1, 2, null]), "bad_type"),
        (json!([0, 0, 0, 1, 2, 1]), "out_of_range"),
        (json!([0, 0, 1, 1, 2, 0]), "out_of_range"),
        (json!([-1, 0, 1, 1, 2, 1]), "out_of_range"),
        (json!([1.5, 0, 1, 1, 2, 1]), "out_of_range"),
        (json!([1e308, 0, 1e308, 1, 1e308, 1]), "out_of_range"),
    ] {
        let e = c.err("outputs.span", json!({"spans": {"VIRTUAL-1": good, "VIRTUAL-2": bad}}));
        assert_eq!(e["code"], code, "{bad}: {e}");
        assert!(e["message"].as_str().unwrap().contains("VIRTUAL-2"), "names the output: {e}");
        assert!(!e["hint"].as_str().unwrap().is_empty(), "{e}");
        let e = c.err("set", json!({"path": "out:VIRTUAL-2.span", "value": bad}));
        assert_eq!(e["code"], code, "{bad}: {e}");
        for out in ["VIRTUAL-1", "VIRTUAL-2"] {
            let v = get(&mut c, &format!("out:{out}.span"))["result"]["value"].clone();
            assert_eq!(v, Value::Null, "{out} after {bad}");
        }
    }
    for args in [json!({}), json!({"spans": [1]}), json!({"spans": {"out:DP-1": good}})] {
        assert_eq!(c.err("outputs.span", args.clone())["code"], "bad_request", "{args}");
    }
    c.step(16);
}

/// A rectangle sent before its output is there, one of an output unplugged and put back, and one
/// taken back meanwhile.
#[test]
fn a_span_waits_for_its_output() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let img = create_src(&mut c, json!({"kind": "image", "path": s(&span_quarters())}));
    show_all(&mut c, &img);
    c.step(16);
    let right = json!([1, 0, 1, 1, 2, 1]);
    let r = c.ok("outputs.span", json!({"spans": {"VIRTUAL-3": right}}));
    assert_eq!(r, json!({"targets": [], "waiting": ["VIRTUAL-3"]}));
    let add = |c: &mut Client| {
        c.ok(
            "headless.add_output",
            json!({"name": "VIRTUAL-3", "width": 320, "height": 180, "hz": 60}),
        );
    };
    let remove = |c: &mut Client| {
        c.ok("headless.remove_output", json!({"name": "VIRTUAL-3"}));
    };
    let its_part = [GREEN, GREEN, BLUE, BLUE];
    add(&mut c);
    c.step(16);
    assert_eq!(corners(&srv, &mut c, "VIRTUAL-3"), its_part, "from its first frame");
    remove(&mut c);
    c.step(16);
    add(&mut c);
    c.step(16);
    assert_eq!(corners(&srv, &mut c, "VIRTUAL-3"), its_part, "plugged in again");
    // Out of use and back.
    for on in [false, true] {
        c.ok("set", json!({"path": "out:VIRTUAL-3.enabled", "value": on}));
        c.step(16);
    }
    assert_eq!(corners(&srv, &mut c, "VIRTUAL-3"), its_part, "in use again");
    remove(&mut c);
    c.ok("outputs.span", json!({"spans": {"VIRTUAL-3": null}}));
    add(&mut c);
    c.step(16);
    assert_eq!(
        corners(&srv, &mut c, "VIRTUAL-3"),
        [RED, GREEN, YELLOW, BLUE],
        "taken back while it was away"
    );
}

/// A transition over spanned outputs runs once over the canvas: a wipe leaves the left output and
/// goes on over the right one, and what the right one shows is at the same place as it would be on
/// one screen. An output with its own wallpaper beside them stays as it is.
#[test]
fn a_wipe_crosses_from_one_output_to_the_next() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok(
        "headless.add_output",
        json!({"name": "VIRTUAL-3", "width": 320, "height": 180, "hz": 60}),
    );
    let red = color(&mut c, RED);
    show_all(&mut c, &red);
    let own = create_src(&mut c, json!({"kind": "image", "path": s(&span_quarters())}));
    c.ok("set", json!({"path": "out:VIRTUAL-3.group", "value": "own"}));
    c.ok("set", json!({"path": "lay:VIRTUAL-3:main.content", "value": own}));
    c.ok("outputs.span", json!({"spans": two_wide()}));
    c.step(16);
    c.step(16);
    c.ok(
        "transition",
        json!({"outputs": "outs:all", "to": {"kind": "color", "color": BLUE},
               "effect_id": "wipeRight", "duration_ms": 1000}),
    );
    let mut crossed = [false; 2];
    for _ in 0..80 {
        c.step(16);
        let st = c.ok("state", json!({}));
        let Some(progress) = st["graph"]
            .as_object()
            .unwrap()
            .values()
            .find(|n| n["effect_id"] == "wipeRight")
            .and_then(|n| n["progress"].as_f64())
        else {
            continue;
        };
        for (i, out, w) in [(0, "VIRTUAL-1", 640.0), (1, "VIRTUAL-2", 320.0)] {
            let path = shot(&srv, &mut c, out);
            // blue from the left up to the wipe's edge
            let edge = png_row(&path, 90).iter().take_while(|p| p[2] > 128).count() as f64;
            let want = ((progress * 2.0 - i as f64) * w).clamp(0.0, w);
            assert!((edge - want).abs() <= 1.5, "{out} at {progress}: edge {edge}, want {want}");
            crossed[i] |= edge > 0.0 && edge < w;
        }
        assert_eq!(
            corners(&srv, &mut c, "VIRTUAL-3"),
            [RED, GREEN, YELLOW, BLUE],
            "its own wallpaper, whole"
        );
    }
    assert_eq!(crossed, [true; 2], "the edge was seen on both outputs");
    for out in ["VIRTUAL-1", "VIRTUAL-2"] {
        assert_eq!(corners(&srv, &mut c, out), [BLUE; 4], "{out} ends on it");
    }
}

/// A scene over two outputs: one worker, its picture made for the whole canvas (live, no new
/// worker), and the pointer over either output is the point of the canvas under it.
#[test]
fn a_spanned_scene_is_one_picture_with_one_pointer() {
    let Some(srv) = scene_serve(&[]) else { return };
    let mut c = srv.client();
    let dot = SyntheticSpec {
        pattern: Pattern::PointerDot,
        rgb: RED,
        rgb2: BLUE,
        ..SyntheticSpec::default()
    };
    let id = create_scene(&mut c, "api-span-ptr", &dot, json!({}));
    show_all(&mut c, &id);
    c.step(16);
    c.step(16);
    let before = worker_of(&mut c, &id);
    assert_eq!(before["size"], json!([640, 360]), "for the larger output: {before}");
    c.ok("outputs.span", json!({"spans": two_wide()}));
    for _ in 0..4 {
        c.step(16);
    }
    let w = worker_of(&mut c, &id);
    assert_eq!(w["pid"], before["pid"], "the same worker");
    // 1920×1080 filling the 1280×360 canvas at VIRTUAL-1's density.
    assert_eq!(w["size"], json!([1280, 720]), "for the canvas: {w}");
    // The scene's middle 540 rows fill the canvas, 1.5 of its pixels to a unit.
    for (out, (x, y), native, elsewhere) in [
        ("VIRTUAL-1", (160, 90), [240.0, 405.0], "VIRTUAL-2"),
        ("VIRTUAL-2", (160, 90), [1440.0, 540.0], "VIRTUAL-1"),
    ] {
        c.ok("headless.pointer", json!({"output": out, "x": x, "y": y}));
        for _ in 0..3 {
            c.step(16);
        }
        let p = worker_of(&mut c, &id)["pointer"].clone();
        assert_eq!(p, json!([native[0], native[1], 0]), "over {out}");
        near(png_pixel(&shot(&srv, &mut c, out), x, y), RED, 2, "the dot under the pointer");
        let other = shot(&srv, &mut c, elsewhere);
        near(png_pixel(&other, 160, 90), BLUE, 2, "one dot, not one per output");
    }
    c.ok("outputs.span", json!({"spans": {"VIRTUAL-1": null, "VIRTUAL-2": null}}));
    for _ in 0..4 {
        c.step(16);
    }
    let w = worker_of(&mut c, &id);
    assert_eq!((&w["pid"], &w["size"]), (&before["pid"], &json!([640, 360])), "cleared");
}

/// A picture wider than one screen's texture limit, across screens that show all of it, is drawn at
/// its own resolution; without a span it stays at the limit. On both renderers: the loop's (a
/// stepped clock) and the render worker's.
#[test]
fn a_wide_picture_is_rendered_for_the_canvas() {
    let Some(mut srv) = Serve::start() else { return };
    let comb = common::drawn_png("api-span-comb", (8192, 64), |x, _| [(x % 2) as u8 * 255; 3]);
    for real in [false, true] {
        if real {
            let serial = srv._serial.take();
            srv = Serve::spawn_in(new_root(), &["--clock", "real"], serial);
        }
        let mut c = srv.client();
        let img = create_src(&mut c, json!({"kind": "image", "path": s(&comb)}));
        show_all(&mut c, &img);
        let until_wide = |c: &mut Client, want: u32| {
            wait_for(Duration::from_secs(10), &format!("{want} px (real clock: {real})"), || {
                if !real {
                    c.step(16);
                }
                let p = srv.path("wide.png");
                let r = c.call("capture", json!({"target": img, "path": s(&p)}));
                (r["ok"] == json!(true)).then_some(())?;
                let file = std::io::BufReader::new(std::fs::File::open(&p).unwrap());
                let info = png::Decoder::new(file).read_info().unwrap();
                (info.info().width == want).then_some(())
            });
        };
        until_wide(&mut c, 4096);
        let spans = json!({"VIRTUAL-1": [0, 0, 640, 64, 8192, 64],
                           "VIRTUAL-2": [7872, 0, 320, 64, 8192, 64]});
        c.ok("outputs.span", json!({"spans": spans}));
        until_wide(&mut c, 8192);
        // One column in two lit: seen apart at the picture's own size, an even grey at half of it.
        wait_for(Duration::from_secs(5), "its columns apart on the screen", || {
            if !real {
                c.step(16);
            }
            let path = shot(&srv, &mut c, "VIRTUAL-1");
            let row = png_row(&path, 30);
            row[100..200].windows(2).all(|w| w[0][0].abs_diff(w[1][0]) > 200).then_some(())
        });
        c.ok("outputs.span", json!({"spans": {"VIRTUAL-1": null, "VIRTUAL-2": null}}));
        until_wide(&mut c, 4096);
    }
}

/// An output's rectangle in its canvas; `None` = the whole picture.
type Rect = Option<[f64; 6]>;

const LEFT: Rect = Some([0.0, 0.0, 640.0, 360.0, 1280.0, 360.0]);
const RIGHT: Rect = Some([640.0, 0.0, 640.0, 360.0, 1280.0, 360.0]);
const ABOVE: Rect = Some([0.0, 0.0, 16.0, 9.0, 16.0, 18.0]);
const BELOW: Rect = Some([0.0, 9.0, 16.0, 9.0, 16.0, 18.0]);
const ALONE: Rect = Some([0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);

/// The quarters (top left, top right, bottom left, bottom right) of the picture a switch leaves
/// and of the one it brings: eight colours, so any pixel says which picture and which part.
const OLD_Q: [[u8; 3]; 4] = [RED, GREEN, YELLOW, BLUE];
const NEW_Q: [[u8; 3]; 4] = [[0, 255, 255], [255, 0, 255], [255, 255, 255], [128, 128, 128]];

fn quarters_png(name: &str, q: [[u8; 3]; 4]) -> PathBuf {
    common::drawn_png(name, (640, 180), |x, y| q[(x / 320 + 2 * (y / 90)) as usize])
}

/// Where the point `(x, y)` (0–1) of an output lies in a picture stretched over its canvas.
fn in_picture(r: Rect, (x, y): (f64, f64)) -> (f64, f64) {
    r.map_or((x, y), |[rx, ry, w, h, cw, ch]| ((rx + x * w) / cw, (ry + y * h) / ch))
}

/// `out`'s frame against `wipeRight` at `progress` from `OLD_Q` under `old` to `NEW_Q` under
/// `new`, both stretched; `lone` = the wipe runs over the output, else over the new canvas.
#[allow(clippy::too_many_arguments)]
fn check_wipe(
    srv: &Serve,
    c: &mut Client,
    out: &str,
    old: Rect,
    new: Rect,
    lone: bool,
    progress: f64,
    what: &str,
) {
    let path = shot(srv, c, out);
    let (w, h) = if out == "VIRTUAL-1" { (640.0, 360.0) } else { (320.0, 180.0) };
    for fy in [0.12, 0.38, 0.62, 0.88] {
        let row = png_row(&path, (h * fy) as u32);
        for i in 0..20 {
            let fx = 0.025 + i as f64 * 0.05;
            let edge = if lone { fx } else { in_picture(new, (fx, fy)).0 };
            let (q, r) = if edge <= progress { (NEW_Q, new) } else { (OLD_Q, old) };
            let (u, v) = in_picture(r, (fx, fy));
            let near_edge = progress > 0.0 && progress < 1.0 && (edge - progress).abs() < 0.02;
            if near_edge || (u - 0.5).abs() < 0.02 || (v - 0.5).abs() < 0.02 {
                continue;
            }
            let want = q[usize::from(u > 0.5) + 2 * usize::from(v > 0.5)];
            near(row[(w * fx) as usize], want, 4, &format!("{what}: {out} ({fx:.3}, {fy}) at {progress}"));
        }
    }
}

/// How far the switch to `b` is on `out`: 0 before its effect (a cut: its swap), 1 after.
fn wipe_progress(c: &mut Client, out: &str, b: &str) -> f64 {
    let shown = content(c, out);
    if shown == b {
        return 1.0;
    }
    c.ok("get", json!({"path": format!("{shown}.effect_id")}));
    c.ok("get", json!({"path": format!("{shown}.progress")}))["value"].as_f64().unwrap()
}

fn spans_json(a: Rect, b: Rect) -> Value {
    json!({"VIRTUAL-1": a, "VIRTUAL-2": b})
}

/// The old picture on both outputs under `spans`, stretched, and composed.
fn show_old(c: &mut Client, spans: [Rect; 2]) -> String {
    let img = quarters_png("api-relayout-old", OLD_Q);
    let a = create_src(c, json!({"kind": "image", "path": s(&img)}));
    c.ok("set", json!({"path": "lay:*:main.fit", "value": "stretch"}));
    c.ok("outputs.span", json!({"spans": spans_json(spans[0], spans[1])}));
    show_all(c, &a);
    c.step(16);
    c.step(16);
    a
}

fn to_new() -> Value {
    json!({"kind": "image", "path": s(&quarters_png("api-relayout-new", NEW_Q))})
}

/// A transition with `spans` keeps the picture it leaves under the old layout and shows the one it
/// brings under the new, on every frame, by every method and by a cut: a screen leaving the shared
/// picture, one joining it, all of them going into it, and from one arrangement to another. A
/// remaining output whose canvas changes gets it in the frame the switch starts to show.
#[test]
fn a_transition_brings_its_layout() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let cases: [(&str, &str, [Rect; 2], [Rect; 2], bool); 4] = [
        ("leaving", "out:VIRTUAL-2", [LEFT, RIGHT], [ALONE, None], true),
        ("joining", "out:VIRTUAL-2", [ALONE, None], [LEFT, RIGHT], true),
        ("all joining", "out:*", [None, None], [LEFT, RIGHT], false),
        ("rearranged", "out:*", [BELOW, ABOVE], [LEFT, RIGHT], false),
    ];
    for (case, outputs, old, new, lone) in cases {
        for method in ["full-live", "reveal", "frozen", "cut"] {
            let what = format!("{case}, {method}");
            let a = show_old(&mut c, old);
            let mut req = json!({"outputs": outputs, "to": to_new(),
                                 "spans": spans_json(new[0], new[1])});
            if method != "cut" {
                req["effect_id"] = json!("wipeRight");
                req["duration_ms"] = json!(160);
                req["method"] = json!(method);
            }
            let b = c.ok("transition", req)["to"].as_str().unwrap().to_string();
            let (mut before, mut during, mut after) = (0, 0, 0);
            while after < 3 {
                let p = wipe_progress_or(&mut c, "VIRTUAL-2", &a, &b);
                match p {
                    0.0 => before += 1,
                    1.0 => after += 1,
                    _ => during += 1,
                }
                assert!(before + during < 100, "{what}: never done");
                check_wipe(&srv, &mut c, "VIRTUAL-2", old[1], new[1], lone, p, &what);
                if outputs == "out:*" {
                    check_wipe(&srv, &mut c, "VIRTUAL-1", old[0], new[0], lone, p, &what);
                } else {
                    // Not part of the switch: the old picture, in the new place once it starts.
                    let now = if p > 0.0 { new[0] } else { old[0] };
                    check_wipe(&srv, &mut c, "VIRTUAL-1", now, now, true, 0.0, &what);
                }
                c.step(16);
            }
            assert!(during >= 5 || method == "cut", "{what}: {during} frames of the effect seen");
            for _ in 0..5 {
                c.step(16); // done, the old source gone
            }
        }
    }
}

/// [`wipe_progress`], 0 while `a` is still on the layer. The frame an effect starts in has it at
/// some progress already, however small: never 0.
fn wipe_progress_or(c: &mut Client, out: &str, a: &str, b: &str) -> f64 {
    if content(c, out) == a { 0.0 } else { wipe_progress(c, out, b).max(1e-6) }
}

/// The switch brings the fit for its picture too: the old one keeps its own until the effect ends.
#[test]
fn a_transition_brings_its_fit() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let a = show_old(&mut c, [None, None]); // 32:9 stretched over 16:9
    let b = c.ok(
        "transition",
        json!({"outputs": "out:VIRTUAL-1", "to": to_new(), "effect_id": "wipeRight",
               "duration_ms": 160, "fit": "fit"}),
    )["to"]
        .as_str()
        .unwrap()
        .to_string();
    let mut during = 0;
    loop {
        c.step(16);
        let p = wipe_progress_or(&mut c, "VIRTUAL-1", &a, &b);
        let path = shot(&srv, &mut c, "VIRTUAL-1");
        // Row 30 of 360: in the bar `fit` leaves over the new picture, its top quarters stretched.
        let row = png_row(&path, 30);
        for x in (4..640).step_by(20) {
            let at = x as f64 / 640.0;
            if (at - p).abs() < 0.02 || (at - 0.5).abs() < 0.02 {
                continue;
            }
            let want = if at < p { [0; 3] } else { OLD_Q[usize::from(at > 0.5)] };
            near(row[x], want, 4, &format!("x {x} at {p}"));
        }
        during += i32::from(p > 0.0 && p < 1.0);
        if p == 1.0 {
            break;
        }
    }
    assert!(during >= 5, "{during} frames of the effect seen");
    assert_eq!(get(&mut c, "lay:VIRTUAL-1:main.fit")["result"]["value"], "fit");
    assert_eq!(get(&mut c, "lay:VIRTUAL-2:main.fit")["result"]["value"], "stretch", "not in it");
    let e = c.err(
        "transition",
        json!({"outputs": "out:VIRTUAL-1", "to": to_new(), "fit": "zoom"}),
    );
    assert_eq!(e["code"], "bad_request", "{e}");
}

/// A switch that doesn't happen leaves the layout alone: a rectangle that's wrong refuses the whole
/// request; a file that won't open, a cancel before the effect and one during it (the old picture is
/// back, in its old place).
#[test]
fn a_failed_transition_keeps_the_layout() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["transition."]}));
    let a = show_old(&mut c, [LEFT, RIGHT]);
    let unchanged = |c: &mut Client, what: &str| {
        for (out, r) in [("VIRTUAL-1", LEFT), ("VIRTUAL-2", RIGHT)] {
            check_wipe(&srv, c, out, r, r, true, 0.0, what);
            assert_eq!(get(c, &format!("out:{out}.span"))["result"]["value"], json!(r), "{what}");
            assert_eq!(get(c, &format!("lay:{out}:main.fit"))["result"]["value"], "stretch");
        }
    };
    let sources = |c: &mut Client| c.ok("state", json!({}))["sources"].as_array().unwrap().len();
    let req = |to: Value, spans: Value| {
        json!({"outputs": "out:VIRTUAL-2", "to": to, "effect_id": "wipeRight", "duration_ms": 320,
               "spans": spans, "fit": "fill"})
    };
    for (bad, code) in [
        (json!({"VIRTUAL-1": null, "VIRTUAL-2": [0, 0, 1]}), "bad_type"),
        (json!({"VIRTUAL-1": null, "VIRTUAL-2": [0, 0, 1, 1, 0, 1]}), "out_of_range"),
        (json!({"out:VIRTUAL-2": null}), "bad_request"),
        (json!([1]), "bad_request"),
    ] {
        let e = c.err("transition", req(to_new(), bad.clone()));
        assert_eq!(e["code"], code, "{bad}: {e}");
        assert_eq!(sources(&mut c), 1, "{bad}: nothing was made for it");
        c.step(16);
        unchanged(&mut c, &format!("refused for {bad}"));
    }
    let away = json!({"VIRTUAL-1": ALONE, "VIRTUAL-2": null});
    let missing = json!({"kind": "image", "path": "/nonexistent/picture.png"});
    let corr = c.ok("transition", req(missing, away.clone()))["corr"].as_str().unwrap().to_string();
    let evs = c.step_until_event(16, 200, "transition.failed", &corr);
    assert!(names(&evs, &corr).iter().all(|n| n != "transition.started"), "{evs:?}");
    c.step(16);
    unchanged(&mut c, "its file won't open");
    let corr = c.ok("transition", req(to_new(), away.clone()))["corr"].as_str().unwrap().to_string();
    c.ok("cancel", json!({"corr": corr}));
    c.step(16);
    unchanged(&mut c, "cancelled before its effect");
    let r = c.ok("transition", req(to_new(), away));
    let corr = r["corr"].as_str().unwrap().to_string();
    let b = r["to"].as_str().unwrap().to_string();
    for _ in 0..200 {
        c.step(16);
        if wipe_progress_or(&mut c, "VIRTUAL-2", &a, &b) > 0.3 {
            break;
        }
    }
    c.ok("cancel", json!({"corr": corr}));
    c.step(16);
    unchanged(&mut c, "cancelled mid-effect");
}

/// A switch interrupted mid-effect: its picture, whole and in the place it brought, is what the
/// next one leaves.
#[test]
fn an_interrupted_transitions_layout_is_the_next_ones_old_one() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let a = show_old(&mut c, [LEFT, RIGHT]);
    let req = |to: Value, two: Rect| {
        json!({"outputs": "out:VIRTUAL-2", "to": to, "effect_id": "wipeRight", "duration_ms": 320,
               "spans": {"VIRTUAL-2": two}})
    };
    let b = c.ok("transition", req(to_new(), None))["to"].as_str().unwrap().to_string();
    for _ in 0..200 {
        c.step(16);
        if wipe_progress_or(&mut c, "VIRTUAL-2", &a, &b) > 0.3 {
            break;
        }
    }
    // Back into the shared picture, to a plain colour: what is left of the picture tells its place.
    let r = c.ok("transition", req(json!({"kind": "color", "color": [0, 0, 0]}), ABOVE));
    let d = r["to"].as_str().unwrap().to_string();
    let mut during = 0;
    loop {
        c.step(16);
        let p = wipe_progress_or(&mut c, "VIRTUAL-2", &b, &d);
        let path = shot(&srv, &mut c, "VIRTUAL-2");
        for (y, half) in [(20, 0), (160, 2)] {
            let row = png_row(&path, y);
            for (x, px) in row.iter().enumerate().skip(4).step_by(20) {
                let at = x as f64 / 320.0;
                if (at - p).abs() < 0.02 || (at - 0.5).abs() < 0.02 {
                    continue;
                }
                let want = if at < p { [0; 3] } else { NEW_Q[half + usize::from(at > 0.5)] };
                near(*px, want, 4, &format!("({x}, {y}) at {p}"));
            }
        }
        during += i32::from(p > 0.0 && p < 1.0);
        if p == 1.0 {
            break;
        }
    }
    assert!(during >= 5, "{during} frames of the effect seen");
    assert_eq!(get(&mut c, "out:VIRTUAL-2.span")["result"]["value"], json!(ABOVE));
}

/// An `align: end` switch changes no layout while it waits for the old picture's end.
#[test]
fn an_aligned_transitions_layout_waits_for_its_start() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    show_old(&mut c, [LEFT, RIGHT]);
    let v = create_src(&mut c, json!({"path": s(&ensure_clip("tr_red_3s", RED_3S)), "loop": false}));
    c.ok("set", json!({"path": "lay:VIRTUAL-2:main.content", "value": v}));
    for _ in 0..5 {
        c.step(16);
    }
    c.ok(
        "transition",
        json!({"outputs": "out:VIRTUAL-2", "to": to_new(), "effect_id": "wipeRight",
               "duration_ms": 200, "align": "end", "spans": spans_json(ALONE, None)}),
    );
    let mut waited = 0;
    loop {
        c.step(100);
        let started = content(&mut c, "VIRTUAL-2") != v;
        let (one, two) = if started { (ALONE, None) } else { (LEFT, RIGHT) };
        check_wipe(&srv, &mut c, "VIRTUAL-1", one, one, true, 0.0, "beside it");
        assert_eq!(get(&mut c, "out:VIRTUAL-2.span")["result"]["value"], json!(two), "{started}");
        if started {
            break;
        }
        waited += 1;
        assert!(waited < 100, "never started");
    }
    assert!(waited > 15, "it waited: {waited}");
}

/// The output of a switch unplugged before its effect and during it: back again it has the place
/// the switch brought, as has one the switch only named that wasn't there.
#[test]
fn a_transitions_layout_reaches_outputs_that_come_and_go() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let plug = |c: &mut Client, name: &str| {
        c.ok("headless.add_output", json!({"name": name, "width": 320, "height": 180, "hz": 60}));
    };
    let unplug = |c: &mut Client, name: &str| {
        c.ok("headless.remove_output", json!({"name": name}));
    };
    for mid_effect in [false, true] {
        let what = format!("mid effect: {mid_effect}");
        let a = show_old(&mut c, [None, None]);
        let b = c.ok(
            "transition",
            json!({"outputs": "out:*", "to": to_new(), "effect_id": "wipeRight", "duration_ms": 160,
                   "spans": {"VIRTUAL-1": LEFT, "VIRTUAL-2": RIGHT, "VIRTUAL-3": BELOW}}),
        )["to"]
            .as_str()
            .unwrap()
            .to_string();
        if mid_effect {
            for _ in 0..200 {
                c.step(16);
                if wipe_progress_or(&mut c, "VIRTUAL-1", &a, &b) > 0.2 {
                    break;
                }
            }
        }
        unplug(&mut c, "VIRTUAL-2");
        for _ in 0..60 {
            c.step(16);
        }
        plug(&mut c, "VIRTUAL-2");
        plug(&mut c, "VIRTUAL-3");
        c.step(16);
        for (out, r) in [("VIRTUAL-1", LEFT), ("VIRTUAL-2", RIGHT), ("VIRTUAL-3", BELOW)] {
            let v = get(&mut c, &format!("out:{out}.span"))["result"]["value"].clone();
            assert_eq!(v, json!(r), "{what}: {out}");
            c.ok("set", json!({"path": format!("lay:{out}:main.fit"), "value": "stretch"}));
        }
        c.step(16);
        for (out, r) in [("VIRTUAL-1", LEFT), ("VIRTUAL-2", RIGHT), ("VIRTUAL-3", BELOW)] {
            check_wipe(&srv, &mut c, out, r, r, true, 1.0, &what);
        }
        unplug(&mut c, "VIRTUAL-3");
        c.ok("outputs.span", json!({"spans": {"VIRTUAL-3": null}}));
    }
}

/// One picture across two outputs has one fit: an output unplugged and put back has it with its part,
/// from its first frame, not the default a new layer starts with.
#[test]
fn an_output_back_on_a_canvas_has_its_fit() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    show_old(&mut c, [LEFT, RIGHT]); // stretched
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-2"}));
    c.step(16);
    c.ok(
        "headless.add_output",
        json!({"name": "VIRTUAL-2", "width": 320, "height": 180, "hz": 60}),
    );
    assert_eq!(get(&mut c, "lay:VIRTUAL-2:main.fit")["result"]["value"], "stretch");
    c.step(16);
    check_wipe(&srv, &mut c, "VIRTUAL-2", RIGHT, RIGHT, true, 0.0, "back");
}

/// An output unplugged before a relayout's effect and put back while it runs: every frame has the old
/// picture where it was there and the new one where it goes, as the output beside it has.
#[test]
fn an_output_back_during_a_relayout_shows_each_picture_in_its_place() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let a = show_old(&mut c, [BELOW, ABOVE]);
    let b = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": to_new(), "effect_id": "wipeRight", "duration_ms": 480,
               "spans": spans_json(LEFT, RIGHT), "fit": "stretch"}),
    )["to"]
        .as_str()
        .unwrap()
        .to_string();
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-2"}));
    let mut waited = 0;
    while wipe_progress_or(&mut c, "VIRTUAL-1", &a, &b) < 0.2 {
        waited += 1;
        assert!(waited < 200, "never started");
        c.step(16);
    }
    c.ok(
        "headless.add_output",
        json!({"name": "VIRTUAL-2", "width": 320, "height": 180, "hz": 60}),
    );
    let mut during = 0;
    loop {
        c.step(16);
        let p = wipe_progress(&mut c, "VIRTUAL-2", &b);
        // VIRTUAL-1 was alone on the new canvas as the effect started: each has the wipe to itself.
        check_wipe(&srv, &mut c, "VIRTUAL-1", BELOW, LEFT, true, p, "beside it");
        check_wipe(&srv, &mut c, "VIRTUAL-2", ABOVE, RIGHT, true, p, "back");
        if p == 1.0 {
            break;
        }
        during += 1;
        assert!(during < 100, "never done");
    }
    assert!(during >= 5, "{during} frames of the effect seen with it back");
}

/// The screens rearranged while a switch that moves the picture waits for its own: the reply names
/// that switch, the old picture stays where it is, and the new one comes in the new arrangement from
/// its first frame.
#[test]
fn a_rearrangement_while_a_switch_waits_comes_with_its_picture() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let a = show_old(&mut c, [None, None]);
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": to_new(), "effect_id": "wipeRight", "duration_ms": 160,
               "spans": spans_json(BELOW, ABOVE)}),
    );
    let b = r["to"].as_str().unwrap().to_string();
    let said = c.ok("outputs.span", json!({"spans": spans_json(LEFT, RIGHT)}));
    assert_eq!(said["with"], r["corr"], "{said}");
    assert_eq!(said["targets"], json!(["out:VIRTUAL-1", "out:VIRTUAL-2"]), "{said}");
    let (mut before, mut during) = (0, 0);
    loop {
        let p = wipe_progress_or(&mut c, "VIRTUAL-1", &a, &b);
        check_wipe(&srv, &mut c, "VIRTUAL-1", None, LEFT, false, p, "rearranged");
        check_wipe(&srv, &mut c, "VIRTUAL-2", None, RIGHT, false, p, "rearranged");
        match p {
            0.0 => before += 1,
            1.0 => break,
            _ => during += 1,
        }
        assert!(before + during < 200, "never done");
        c.step(16);
    }
    assert!(before >= 1 && during >= 5, "{before} frames before it, {during} of it");
}

/// A GIF and a scene come onto a canvas by an effect that crosses it, the way a still does: on every
/// frame the old picture is whole on each screen, the new one covers what the wipe passed. A scene is
/// made for the canvas before it shows. After, one source serves both screens, and the GIF moves on both screens
/// at once.
#[test]
fn a_gif_and_a_scene_wipe_across_the_canvas() {
    let Some(srv) = scene_serve(&[]) else { return };
    let mut c = srv.client();
    let gif = ensure_clip("gif_red_blue_20", ClipSpec::Gif { frames: 20 });
    let solid = SyntheticSpec { pattern: Pattern::Solid, rgb: RED, ..SyntheticSpec::default() };
    let scene = common::synthetic_scene("api-span-solid", &solid);
    for (what, to) in [
        ("gif", json!({"path": s(&gif), "loop": true})),
        ("scene", json!({"kind": "scene", "path": s(&scene)})),
    ] {
        // four colours neither of them has
        let img = quarters_png("api-relayout-new", NEW_Q);
        let a = create_src(&mut c, json!({"kind": "image", "path": s(&img)}));
        c.ok("outputs.span", json!({"spans": spans_json(None, None)}));
        c.ok("set", json!({"path": "lay:*:main.fit", "value": "stretch"}));
        show_all(&mut c, &a);
        c.step(16);
        c.step(16);
        let b = c.ok(
            "transition",
            json!({"outputs": "out:*", "to": to, "effect_id": "wipeRight", "duration_ms": 480,
                   "spans": spans_json(LEFT, RIGHT), "fit": "fill"}),
        )["to"]
            .as_str()
            .unwrap()
            .to_string();
        let (mut before, mut during, mut after) = (0, 0, 0);
        let mut seen = Vec::new();
        while after < 60 {
            c.step(16);
            let p = wipe_progress_or(&mut c, "VIRTUAL-1", &a, &b);
            if what == "scene" && p < 1.0 {
                // 1920×1080 filling the 1280×360 canvas at VIRTUAL-1's density
                let w = worker_of(&mut c, &b);
                assert!(w["size"].is_null() || w["size"] == json!([1280, 720]), "{w}");
            }
            let mut shown = Vec::new(); // the new picture's pixels, over both screens
            for (out, new, (w, h)) in
                [("VIRTUAL-1", LEFT, (640.0, 360.0)), ("VIRTUAL-2", RIGHT, (320.0, 180.0))]
            {
                let path = shot(&srv, &mut c, out);
                for fy in [0.2, 0.8] {
                    let row = png_row(&path, (h * fy) as u32);
                    for i in 0..20 {
                        let fx = 0.025 + i as f64 * 0.05;
                        let edge = in_picture(new, (fx, fy)).0;
                        let px = row[(w * fx) as usize];
                        if p < 1.0 && p > 0.0 && (edge - p).abs() < 0.02 {
                            continue;
                        } else if p > 0.0 && edge <= p {
                            shown.push([px[0], px[1], px[2]]);
                        } else {
                            let q = NEW_Q[usize::from(fx > 0.5) + 2 * usize::from(fy > 0.5)];
                            near(px, q, 4, &format!("{what}: {out} ({fx:.3}, {fy}) at {p}"));
                        }
                    }
                }
            }
            for px in &shown {
                let of = |rgb: [u8; 3]| (0..3).all(|i| px[i].abs_diff(rgb[i]) <= 8);
                assert!(of(RED) || (what == "gif" && of(BLUE)), "{what} at {p}: {px:?}");
                let first = shown[0];
                assert!(
                    (0..3).all(|i| px[i].abs_diff(first[i]) <= 8),
                    "{what} at {p}: {px:?} and {first:?} in one frame of it"
                );
            }
            match p {
                0.0 => before += 1,
                1.0 => {
                    after += 1;
                    seen.push(shown[0][0] > 128);
                }
                _ => during += 1,
            }
            assert!(before < 400 && during < 100, "{what}: {before} before it, {during} during");
        }
        assert!(during >= 10, "{what}: {during} frames of the effect seen");
        let moves = seen.windows(2).filter(|w| w[0] != w[1]).count();
        assert!(what != "gif" || moves >= 5, "{moves} changes of frame in 1 s of a 10 fps GIF");
        assert!(!exists(&mut c, &a), "{what}: the old picture is gone");
        for out in ["VIRTUAL-1", "VIRTUAL-2"] {
            assert_eq!(content(&mut c, out), b, "{what}: one source for both");
        }
    }
}

/// A rotation's own timed switch with one picture across the outputs: its effect crosses from one to
/// the next, each item is drawn in the parts that hold, and it changes no part and no fit.
#[test]
fn a_timed_switch_crosses_the_canvas() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let files = [quarters_png("api-relayout-old", OLD_Q), quarters_png("api-relayout-new", NEW_Q)];
    let items: Vec<Value> = files.iter().map(|f| json!({"path": s(f)})).collect();
    c.ok("set", json!({"path": "lay:*:main.fit", "value": "stretch"}));
    c.ok("outputs.span", json!({"spans": spans_json(LEFT, RIGHT)}));
    c.ok(
        "create",
        json!({"kind": "program", "id": "prog:main", "props": {
            "items": items, "seed": 1, "mode": "timer", "interval_ms": 1000,
            "transition": {"enabled": true, "effects": ["wipeRight"], "duration_ms": 320,
                           "method": "full-live"}}}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    let first = (0..200)
        .find_map(|_| {
            c.step(16);
            let id = content(&mut c, "VIRTUAL-1");
            let kind = get(&mut c, &format!("{id}.kind"))["result"]["value"].clone();
            (kind == "image").then_some(id)
        })
        .expect("the first item");
    let (mut waited, mut during) = (0, 0);
    loop {
        c.step(16);
        let shown = content(&mut c, "VIRTUAL-1");
        assert_eq!(content(&mut c, "VIRTUAL-2").is_empty(), shown.is_empty());
        let p = if shown == first {
            0.0
        } else if get(&mut c, &format!("{shown}.kind"))["ok"] == json!(true) {
            1.0
        } else {
            wipe_progress(&mut c, "VIRTUAL-1", "").max(1e-6)
        };
        check_wipe(&srv, &mut c, "VIRTUAL-1", LEFT, LEFT, false, p, "timed");
        check_wipe(&srv, &mut c, "VIRTUAL-2", RIGHT, RIGHT, false, p, "timed");
        match p {
            0.0 => waited += 1,
            1.0 => break,
            _ => during += 1,
        }
        assert!(waited < 200 && during < 100, "never switched");
    }
    assert!(during >= 10, "{during} frames of the effect seen");
    for (out, r) in [("VIRTUAL-1", LEFT), ("VIRTUAL-2", RIGHT)] {
        assert_eq!(get(&mut c, &format!("out:{out}.span"))["result"]["value"], json!(r));
        assert_eq!(get(&mut c, &format!("lay:{out}:main.fit"))["result"]["value"], "stretch");
    }
}

/// A scene leaving the shared picture for one of its own on a screen: each is rendered for the place
/// it has, the new one before it shows, and the pointer reaches each through its own.
#[test]
fn each_side_of_a_relayout_has_its_own_size_and_pointer() {
    let Some(srv) = scene_serve(&[]) else { return };
    let mut c = srv.client();
    let a = create_scene(&mut c, "api-relay-a", &synth(Pattern::PointerDot), json!({}));
    c.ok("set", json!({"path": "lay:VIRTUAL-2:main.content", "value": a}));
    c.ok("outputs.span", json!({"spans": {"VIRTUAL-2": RIGHT}}));
    for _ in 0..4 {
        c.step(16);
    }
    // 1920×1080 filling 1280×360 at half its density
    let shared = json!([640, 360]);
    let own = json!([320, 180]);
    assert_eq!(worker_of(&mut c, &a)["size"], shared);
    let dir = common::synthetic_scene("api-relay-b", &synth(Pattern::PointerDot));
    let b = c.ok(
        "transition",
        json!({"outputs": "out:VIRTUAL-2", "to": {"kind": "scene", "path": s(&dir)},
               "effect_id": "wipeRight", "duration_ms": 2000, "spans": {"VIRTUAL-2": null}}),
    )["to"]
        .as_str()
        .unwrap()
        .to_string();
    for _ in 0..200 {
        c.step(16);
        let w = worker_of(&mut c, &b);
        assert!(w["size"].is_null() || w["size"] == own, "made for its own place at once: {w}");
        if wipe_progress_or(&mut c, "VIRTUAL-2", &a, &b) > 0.0 {
            break;
        }
    }
    c.ok("headless.pointer", json!({"output": "VIRTUAL-2", "x": 160, "y": 90}));
    for _ in 0..3 {
        c.step(16);
    }
    let p = wipe_progress_or(&mut c, "VIRTUAL-2", &a, &b);
    assert!(p > 0.0 && p < 1.0, "still running: {p}");
    let (wa, wb) = (worker_of(&mut c, &a), worker_of(&mut c, &b));
    assert_eq!((&wa["size"], &wb["size"]), (&shared, &own));
    assert_eq!(wa["pointer"], json!([1440.0, 540.0, 0]), "the old one's place on the canvas");
    assert_eq!(wb["pointer"], json!([960.0, 540.0, 0]), "the new one's on the screen");
}
