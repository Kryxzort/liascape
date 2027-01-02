//! Programs (`prog:<name>`, kind `program`) — the rotation recipe end to end.
//! Every test spawns the real binary (`serve --no-supervise --headless --outputs
//! 640x360@60,320x180@60 --clock stepped --ao null`) with temp `XDG_*` dirs, talks JSON
//! lines over its socket and kills the child on drop (`tests/api.rs`' harness, trimmed).
//! Skips (prints `SKIP: …`) without an EGL device or a catalogue — fails instead under
//! `LIASCAPE_REQUIRE_GPU=1`.
//!
//! One server at a time (a process-wide lock), as in `tests/api.rs`.

mod common;

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

use common::come_up::ComeUp;
use common::{ClipSpec, ensure_clip, headless_gl};
use serde_json::{Value, json};

const BIN: &str = env!("CARGO_BIN_EXE_liascape-player");
static SERIAL: Mutex<()> = Mutex::new(());
static N: AtomicU32 = AtomicU32::new(0);

// ---------------------------------------------------------------- server + client

struct Serve {
    child: Option<Child>,
    root: PathBuf,
    sock: PathBuf,
    env: Vec<(String, String)>,
    clock: String,
    _serial: MutexGuard<'static, ()>,
}

impl Serve {
    fn start() -> Option<Serve> {
        Serve::start_env(&[])
    }

    fn start_env(env: &[(&str, &str)]) -> Option<Serve> {
        Serve::start_clock(env, "stepped")
    }

    fn start_clock(env: &[(&str, &str)], clock: &str) -> Option<Serve> {
        let serial = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        if headless_gl().is_none() || common::catalogue_dir().is_none() {
            common::skip_gpu("no EGL device or no transitions/ catalogue");
            return None;
        }
        let root = std::env::temp_dir().join(format!(
            "liascape-program-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("run")).unwrap();
        std::fs::create_dir_all(root.join("state")).unwrap();
        let sock = root.join("run/liascape/liascape-player.sock");
        let mut s = Serve {
            child: None,
            root,
            sock,
            env: env
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
            clock: clock.to_string(),
            _serial: serial,
        };
        s.spawn(&[]);
        Some(s)
    }

    /// Start the player in this root (`extra` serve args), wait for its socket.
    fn spawn(&mut self, extra: &[&str]) {
        let mut c = Command::new(BIN);
        {
            use std::os::unix::process::CommandExt;
            unsafe {
                c.pre_exec(|| {
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                    Ok(())
                });
            }
        }
        c.args([
            "serve",
            "--no-supervise",
            "--headless",
            "--outputs",
            "640x360@60,320x180@60",
            "--clock",
            &self.clock,
            "--ao",
            "null",
        ])
        .args(extra)
        .env("LIASCAPE_PLAYER_VRAM_PROBE", "none")
        .env("LIASCAPE_PLAYER_POWER_SUPPLY_DIR", "/nonexistent")
        .env("XDG_RUNTIME_DIR", self.root.join("run"))
        .env("XDG_STATE_HOME", self.root.join("state"))
        .env("XDG_CONFIG_HOME", self.root.join("config"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::from(
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.root.join("stderr.log"))
                .unwrap(),
        ));
        common::private_shader_cache(&mut c, &self.root);
        for (k, v) in &self.env {
            c.env(k, v);
        }
        self.child = Some(c.spawn().expect("spawn liascape-player serve"));
        let mut up = ComeUp::new(self.child.as_ref().unwrap().id());
        while up.waiting(Duration::from_secs(15)) {
            if UnixStream::connect(&self.sock).is_ok() {
                return;
            }
            if let Some(st) = self.child.as_mut().unwrap().try_wait().unwrap() {
                panic!("serve exited early ({st}): {}", self.stderr());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        panic!(
            "serve socket never came up ({}): {}",
            up.describe(),
            self.stderr()
        );
    }

    /// After a `quit`: wait for the player to exit, then start it again in the same root.
    fn respawn(&mut self, extra: &[&str]) {
        let mut child = self.child.take().expect("a player");
        let t = Instant::now();
        loop {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            assert!(t.elapsed() < Duration::from_secs(20), "the player never exited");
            std::thread::sleep(Duration::from_millis(20));
        }
        self.spawn(extra);
    }

    fn stderr(&self) -> String {
        std::fs::read_to_string(self.root.join("stderr.log")).unwrap_or_default()
    }

    fn client(&self) -> Client {
        Client::connect(&self.sock)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }
}

impl Drop for Serve {
    fn drop(&mut self) {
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
    /// Every event received so far, in order (never drained by the helpers below).
    events: Vec<Value>,
}

impl Client {
    fn connect(sock: &Path) -> Client {
        let w = UnixStream::connect(sock).expect("connect");
        w.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        let r = BufReader::new(w.try_clone().unwrap());
        Client {
            w,
            r,
            id: 0,
            events: Vec::new(),
        }
    }

    fn call(&mut self, cmd: &str, args: Value) -> Value {
        self.id += 1;
        let id = self.id;
        let line = json!({"id": id, "cmd": cmd, "args": args}).to_string();
        self.w.write_all(line.as_bytes()).unwrap();
        self.w.write_all(b"\n").unwrap();
        loop {
            let mut buf = String::new();
            let n = self.r.read_line(&mut buf).expect("read");
            assert!(n > 0, "server closed the connection during {cmd} {line}");
            let m: Value = serde_json::from_str(&buf).unwrap();
            if m.get("event").is_some() {
                self.events.push(m);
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

    fn err(&mut self, cmd: &str, args: Value) -> Value {
        let r = self.call(cmd, args.clone());
        assert_eq!(r["ok"], json!(false), "{cmd} {args} should fail: {r}");
        r["error"].clone()
    }

    fn step(&mut self, ms: u64) {
        let r = self.call("step", json!({ "ms": ms }));
        assert_eq!(r["ok"], json!(true), "step {ms} failed: {r}");
    }

    fn get(&mut self, path: &str) -> Value {
        self.ok("get", json!({ "path": path }))["value"].clone()
    }

    /// The events named `name` seen so far.
    fn named(&self, name: &str) -> Vec<Value> {
        self.events
            .iter()
            .filter(|e| e["event"] == name)
            .cloned()
            .collect()
    }
}

fn s(p: &Path) -> &str {
    p.to_str().unwrap()
}

const RED_3S: ClipSpec = ClipSpec::Solid {
    rgb: [255, 0, 0],
    secs: 3.0,
    tone_hz: 440.0,
    tone_dbfs: -20.0,
};

/// A program with every settable prop given.
fn every_prop(clip: &str) -> Value {
    json!({
        "outputs": "out:*",
        "items": [{"path": clip, "props": {"gain.user": -3.0, "speed": 1.5}, "skip": false},
                  {"path": "/nope/b.mkv"}],
        "defaults": {"gain.user": -6.0, "no_audio": false},
        "order": "shuffle",
        "mode": "timer",
        "interval_ms": 4000.0,
        "max_ms": 9000.0,
        "separate_scenes": false,
        "scenes_after_ms": 6000.0,
        "transition": {"enabled": true, "effects": ["fade"], "shuffle": false,
                       "duration_ms": 500, "duration_max_ms": 700, "method": "reveal"},
        "seed": 42,
    })
}

// ---------------------------------------------------------------- the node + verbs

#[test]
fn program_node_roundtrips() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let clip = ensure_clip("prog_red_3s", RED_3S);
    let props = every_prop(s(&clip));
    let r = c.ok(
        "create",
        json!({"kind": "program", "id": "prog:main", "props": props}),
    );
    assert_eq!(r["id"], "prog:main");
    for (k, v) in props.as_object().unwrap() {
        let got = c.get(&format!("prog:main.{k}"));
        match k.as_str() {
            // stored as given, defaults filled in
            "items" => {
                assert_eq!(got[0]["path"], v[0]["path"]);
                assert_eq!(got[0]["props"], v[0]["props"]);
                assert_eq!(got[1]["props"], json!({}));
                assert_eq!(got[1]["skip"], json!(false));
            }
            _ => assert_eq!(&got, v, "prog:main.{k}"),
        }
    }
    let st = c.ok("state", json!({}));
    assert_eq!(st["graph"]["prog:main"]["kind"], "program", "{st}");
    assert_eq!(st["programs"][0]["id"], "prog:main", "{st}");
    assert_eq!(st["programs"][0]["phase"], "idle", "{st}");
    assert_eq!(st["programs"][0]["items"], 2, "{st}");
    // observed defaults
    assert_eq!(c.get("prog:main.index"), json!(-1));
    assert_eq!(c.get("prog:main.phase"), json!("idle"));
    // an auto id; an id with a `.` is refused
    let r = c.ok("create", json!({"kind": "program", "props": {}}));
    assert_eq!(r["id"], "prog1");
    let e = c.err("create", json!({"kind": "program", "id": "prog:a.b"}));
    assert_eq!(e["code"], "bad_request", "{e}");
    // `outputs` is fixed after create; a default seed is minted
    let e = c.err(
        "set",
        json!({"path": "prog:main.outputs", "value": "out:VIRTUAL-1"}),
    );
    assert_eq!(e["code"], "read_only", "{e}");
    assert_ne!(c.get("prog1.seed"), json!(0));
    // live props go through the schema
    c.ok(
        "set",
        json!({"path": "prog:main.interval_ms", "value": 1000}),
    );
    assert_eq!(c.get("prog:main.interval_ms"), json!(1000.0));
    let e = c.err(
        "set",
        json!({"path": "prog:main.mode", "value": "sometimes"}),
    );
    assert_eq!(e["code"], "bad_type", "{e}");
    let e = c.err(
        "set",
        json!({"path": "prog:main.interval_ms", "value": 4e9}),
    );
    assert_eq!(e["code"], "out_of_range", "{e}");
    let e = c.err(
        "set",
        json!({"path": "prog:main.transition", "value": {"method": "slide"}}),
    );
    assert_eq!(e["code"], "out_of_range", "{e}");
    let e = c.err(
        "set",
        json!({"path": "prog:main.defaults", "value": {"nope": 1}}),
    );
    assert_eq!(e["code"], "no_such_prop", "{e}");
    // hello advertises it
    let h = c.ok("hello", json!({}));
    assert!(
        h["capabilities"]
            .as_array()
            .unwrap()
            .contains(&json!("program")),
        "{h}"
    );
    let l = c.ok("logs", json!({"kind_prefix": "program.created"}));
    assert!(
        l["events"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["id"] == "prog:main"),
        "{l}"
    );
}

#[test]
fn items_are_validated() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok(
        "create",
        json!({"kind": "program", "id": "prog:main",
               "props": {"items": [{"path": "/a.mkv"}, {"path": "/b.mkv"}]}}),
    );
    let before = c.get("prog:main.items");
    let set =
        |c: &mut Client, v: Value| c.err("set", json!({"path": "prog:main.items", "value": v}));
    // a bad props key → no_such_prop naming the index
    let e = set(
        &mut c,
        json!([{"path": "/a.mkv"}, {"path": "/b.mkv", "props": {"nope": 1}}]),
    );
    assert_eq!(e["code"], "no_such_prop", "{e}");
    assert!(e["message"].as_str().unwrap().contains("items[1]"), "{e}");
    // a badly typed / out-of-range prop
    let e = set(
        &mut c,
        json!([{"path": "/a.mkv", "props": {"speed": "fast"}}]),
    );
    assert_eq!(e["code"], "bad_type", "{e}");
    assert!(e["message"].as_str().unwrap().contains("items[0]"), "{e}");
    let e = set(&mut c, json!([{"path": "/a.mkv", "props": {"speed": 99}}]));
    assert_eq!(e["code"], "out_of_range", "{e}");
    // an empty path, a non-object item, an unknown item key
    let e = set(&mut c, json!([{"path": "/a.mkv"}, {"path": ""}]));
    assert_eq!(e["code"], "bad_type", "{e}");
    assert!(e["message"].as_str().unwrap().contains("items[1]"), "{e}");
    let e = set(&mut c, json!(["/a.mkv"]));
    assert_eq!(e["code"], "bad_type", "{e}");
    let e = set(&mut c, json!([{"path": "/a.mkv", "skipp": true}]));
    assert_eq!(e["code"], "bad_type", "{e}");
    // 10 001 items
    let many: Vec<Value> = (0..10_001)
        .map(|i| json!({"path": format!("/m{i}.mkv")}))
        .collect();
    let e = set(&mut c, Value::Array(many));
    assert_eq!(e["code"], "out_of_range", "{e}");
    // nothing changed after any failure
    assert_eq!(c.get("prog:main.items"), before);
    // the same checks at create (nothing created)
    let e = c.err(
        "create",
        json!({"kind": "program", "id": "prog:x", "props": {"items": [{"path": ""}]}}),
    );
    assert_eq!(e["code"], "bad_type", "{e}");
    let e = c.err("get", json!({"path": "prog:x.items"}));
    assert_eq!(e["code"], "no_such_node", "{e}");
    // 10 000 is fine
    let many: Vec<Value> = (0..10_000)
        .map(|i| json!({"path": format!("/m{i}.mkv")}))
        .collect();
    c.ok("set", json!({"path": "prog:main.items", "value": many}));
    let st = c.ok("state", json!({}));
    assert_eq!(st["programs"][0]["items"], 10_000);
}

#[test]
fn observed_props_are_read_only() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok("create", json!({"kind": "program", "id": "prog:main"}));
    for (k, v) in [
        ("index", json!(3)),
        ("phase", json!("playing")),
        ("path", json!("/a.mkv")),
        ("next_path", json!("/b.mkv")),
        ("played_ms", json!(1.0)),
        ("remaining_ms", json!(1.0)),
    ] {
        let e = c.err("set", json!({"path": format!("prog:main.{k}"), "value": v}));
        assert_eq!(e["code"], "read_only", "{k}: {e}");
    }
}

#[test]
fn verbs_on_missing_or_empty_program() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    for verb in [
        "program.play",
        "program.next",
        "program.prev",
        "program.random",
    ] {
        let e = c.err(verb, json!({"id": "prog:x"}));
        assert_eq!(e["code"], "no_such_node", "{verb}: {e}");
    }
    c.ok("create", json!({"kind": "program", "id": "prog:main"}));
    for verb in [
        "program.play",
        "program.next",
        "program.prev",
        "program.random",
    ] {
        let e = c.err(verb, json!({"id": "prog:main"}));
        assert_eq!(e["code"], "unsupported", "{verb}: {e}");
        assert!(
            e["hint"].as_str().unwrap().contains("probe"),
            "{verb}: the hint names the programs probe: {e}"
        );
    }
    // a non-program node
    let r = c.ok(
        "create",
        json!({"kind": "source", "props": {"kind": "color", "color": [1, 0, 0]}}),
    );
    let e = c.err("program.next", json!({"id": r["id"]}));
    assert_eq!(e["code"], "no_such_node", "{e}");
    // the probe answers
    let p = c.ok("probe", json!({"name": "programs"}));
    assert_eq!(p["programs"][0]["id"], "prog:main", "{p}");
}

#[test]
fn transition_events_carry_origin() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["transition."]}));
    let r = c.ok(
        "create",
        json!({"kind": "source", "props": {"kind": "color", "color": [1, 0, 0]}}),
    );
    c.ok(
        "set",
        json!({"path": "lay:*:main.content", "value": r["id"]}),
    );
    c.step(16);
    // a client can't claim another origin
    let r = c.ok(
        "transition",
        json!({"outputs": "out:*", "to": {"kind": "color", "color": [0, 0, 1]},
               "effect_id": null, "origin": "program:prog:main"}),
    );
    let corr = r["corr"].as_str().unwrap().to_string();
    c.step(16);
    let sched: Vec<Value> = c
        .named("transition.scheduled")
        .into_iter()
        .filter(|e| e["corr"] == corr)
        .collect();
    assert_eq!(sched.len(), 1, "{:?}", c.events);
    assert_eq!(sched[0]["origin"], "api", "{}", sched[0]);
}

#[test]
fn destroy_program_leaves_the_picture() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let r = c.ok(
        "create",
        json!({"kind": "source", "props": {"kind": "color", "color": [1, 0, 0]}}),
    );
    let src = r["id"].as_str().unwrap().to_string();
    c.ok("set", json!({"path": "lay:*:main.content", "value": src}));
    c.ok(
        "create",
        json!({"kind": "program", "id": "prog:main", "props": {"items": [{"path": "/a.mkv"}]}}),
    );
    c.step(16);
    c.ok("destroy", json!({"id": "prog:main"}));
    c.step(16);
    let st = c.ok("state", json!({}));
    assert!(st["graph"].get("prog:main").is_none(), "{st}");
    assert_eq!(st["programs"], json!([]), "{st}");
    assert_eq!(c.get("lay:VIRTUAL-1:main.content"), json!(src));
    assert_eq!(c.get("cur:VIRTUAL-1.kind"), json!("color"));
    let l = c.ok("logs", json!({"kind_prefix": "program.destroyed"}));
    assert_eq!(l["events"].as_array().unwrap().len(), 1, "{l}");
    let _ = srv.path("unused");
}

// ---------------------------------------------------------------- the rotation engine

use liascape_player::scene::synthetic::{Pattern, SyntheticSpec};

const ORIGIN: &str = "program:prog:main";

/// A FrameIndex clip of `secs` (30 fps, no audio) under its own name (distinct paths).
fn clip(name: &str, secs: f64) -> String {
    let frames = (secs * 30.0).round() as u32;
    s(&ensure_clip(
        &format!("prog_{name}_{frames}f"),
        ClipSpec::FrameIndex { frames },
    ))
    .to_string()
}

fn png(name: &str, rgb: [u8; 3]) -> String {
    s(&common::solid_png(&format!("prog_{name}"), rgb)).to_string()
}

/// `prog:main` with `seed` 1, `transition` off unless given, subscribed to its events.
fn program(c: &mut Client, items: &[&str], props: Value) -> Vec<String> {
    c.ok(
        "subscribe",
        json!({"topics": ["program.", "transition.", "source."]}),
    );
    let mut p = json!({
        "items": items.iter().map(|i| json!({"path": i})).collect::<Vec<_>>(),
        "seed": 1,
    });
    for (k, v) in props.as_object().unwrap() {
        p[k] = v.clone();
    }
    c.ok(
        "create",
        json!({"kind": "program", "id": "prog:main", "props": p}),
    );
    items.iter().map(|s| s.to_string()).collect()
}

/// Step `ms` at a time until `pred` holds over every event so far (≤ `max_ms` of player
/// time); panics with the events otherwise.
fn step_until(c: &mut Client, ms: u64, max_ms: u64, what: &str, pred: impl Fn(&[Value]) -> bool) {
    let mut t = 0;
    while !pred(&c.events) {
        assert!(
            t <= max_ms,
            "{what}: not within {max_ms} ms; events: {:#?}",
            c.events
                .iter()
                .filter(|e| e["event"]
                    .as_str()
                    .is_some_and(|k| k.starts_with("program.")
                        || k == "transition.scheduled"
                        || k == "transition.failed"
                        || k == "transition.cancelled"))
                .collect::<Vec<_>>()
        );
        c.step(ms);
        t += ms;
    }
}

/// Step `total` ms in `ms` steps.
fn step_for(c: &mut Client, ms: u64, total: u64) {
    let mut t = 0;
    while t < total {
        c.step(ms);
        t += ms;
    }
}

fn currents(c: &Client) -> Vec<Value> {
    c.named("program.current")
}

/// The program's own `transition.scheduled` events.
fn scheduled(c: &Client) -> Vec<Value> {
    c.named("transition.scheduled")
        .into_iter()
        .filter(|e| e["origin"] == ORIGIN)
        .collect()
}

fn ms_of(e: &Value) -> f64 {
    e["at_ms"]
        .as_f64()
        .unwrap_or_else(|| panic!("no at_ms: {e}"))
}

fn n_currents(n: usize) -> impl Fn(&[Value]) -> bool {
    move |evs: &[Value]| {
        evs.iter()
            .filter(|e| e["event"] == "program.current")
            .count()
            >= n
    }
}

fn close(got: f64, want: f64, tol: f64, what: &str) {
    assert!((got - want).abs() <= tol, "{what}: {got} vs {want} ± {tol}");
}

fn fade(ms: u32) -> Value {
    json!({"enabled": true, "effects": ["fade"], "duration_ms": ms, "method": "full-live"})
}

#[test]
fn timer_mode_switches_every_interval() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("ta", 4.0), clip("tb", 4.0), clip("tc", 4.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(
        &mut c,
        &items,
        json!({"mode": "timer", "interval_ms": 3000, "transition": fade(500)}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    step_until(&mut c, 16, 12_000, "4 currents", n_currents(4));
    let cur = currents(&c);
    let paths: Vec<&str> = cur.iter().map(|e| e["path"].as_str().unwrap()).collect();
    assert_eq!(paths, [items[0], items[1], items[2], items[0]]);
    assert_eq!(cur[0]["reason"], "play");
    for e in &cur[1..] {
        assert_eq!(e["reason"], "timer", "{e}");
    }
    let sch = scheduled(&c);
    assert_eq!(sch.len(), 4, "{sch:?}");
    for w in 1..4 {
        assert_eq!(sch[w]["align"], "now", "{}", sch[w]);
        assert_eq!(sch[w]["effect_id"], "fade", "{}", sch[w]);
        // the countdown restarts at each commit (B's effect start)
        close(
            ms_of(&sch[w]) - ms_of(&cur[w - 1]),
            3000.0,
            17.0,
            "request − previous commit",
        );
    }
    // a non-program transition says so
    assert!(
        c.named("transition.scheduled")
            .iter()
            .all(|e| e["origin"] == ORIGIN)
    );
    assert_eq!(c.get("prog:main.path"), json!(items[0]));
}

/// "Switch every" or a maximum shorter than the transition: each effect runs to its end before the next switch,
/// never cut short with a jump to the full picture.
#[test]
fn a_time_shorter_than_the_effect_waits_for_its_end() {
    for rule in [json!({"mode": "timer", "interval_ms": 500}), json!({"mode": "on_end", "max_ms": 500})] {
        let Some(srv) = Serve::start() else { return };
        let mut c = srv.client();
        let items = [clip("ta", 4.0), clip("tb", 4.0), clip("tc", 4.0)];
        let items: Vec<&str> = items.iter().map(String::as_str).collect();
        let mut props = rule.clone();
        props["transition"] = fade(1500);
        program(&mut c, &items, props);
        c.ok("program.play", json!({"id": "prog:main"}));
        step_until(&mut c, 16, 12_000, "4 currents", n_currents(4));
        for cur in &currents(&c)[1..3] {
            let done = c.named("transition.handoff").into_iter().find(|e| e["corr"] == cur["corr"]);
            let done = done.unwrap_or_else(|| panic!("{rule}: no handoff of {cur}"));
            assert_eq!(done["committed"], json!(false), "{rule}: the effect was cut short: {done}");
            close(ms_of(&done) - ms_of(cur), 1500.0, 34.0, "the effect's length");
        }
    }
}

#[test]
fn timer_countdown_scales_with_speed() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [png("sp_a", [255, 0, 0]), png("sp_b", [0, 255, 0])];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(
        &mut c,
        &items,
        json!({"mode": "timer", "interval_ms": 3000, "defaults": {"speed": 2.0}}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    step_until(&mut c, 16, 4000, "2 currents", n_currents(2));
    let cur = currents(&c);
    let sch = scheduled(&c);
    close(
        ms_of(&sch[1]) - ms_of(&cur[0]),
        1500.0,
        17.0,
        "2× speed halves the interval",
    );
}

#[test]
fn timer_one_item_never_switches() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let a = png("one_a", [255, 0, 0]);
    program(&mut c, &[&a], json!({"mode": "timer", "interval_ms": 1000}));
    c.ok("program.play", json!({"id": "prog:main"}));
    step_for(&mut c, 100, 10_000);
    assert_eq!(scheduled(&c).len(), 1, "only the play: {:?}", scheduled(&c));
    assert_eq!(currents(&c).len(), 1);
    assert!(c.get("prog:main.remaining_ms").as_f64().unwrap() <= 1000.0);
}

#[test]
fn on_end_switches_at_each_end_aligned() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("ea", 2.0), clip("eb", 2.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(
        &mut c,
        &items,
        json!({"mode": "on_end", "transition": fade(500)}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    step_until(&mut c, 16, 12_000, "5 currents", n_currents(5));
    let cur = currents(&c);
    let sch = scheduled(&c);
    for w in 1..5 {
        assert_eq!(cur[w]["reason"], "end", "{}", cur[w]);
        assert_eq!(cur[w]["path"], items[w % 2], "{}", cur[w]);
        assert_eq!(sch[w]["align"], "end", "{}", sch[w]);
        // armed after the previous effect handed off, long before A's end
        assert!(
            ms_of(&sch[w]) < ms_of(&cur[w - 1]) + 1000.0,
            "{} vs {}",
            sch[w],
            cur[w - 1]
        );
        // full-live ends at A's end: B's effect starts 500 ms before it (2 s clips)
        close(
            ms_of(&cur[w]) - ms_of(&cur[w - 1]),
            1500.0,
            50.0,
            "commit spacing",
        );
    }
    assert!(c.named("transition.failed").is_empty());
}

#[test]
fn min_hold_loops_short_clip_to_the_reaching_loop_end() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("ha", 2.0), clip("hb", 2.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(
        &mut c,
        &items,
        json!({"mode": "on_end", "interval_ms": 5000}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    let t0 = ms_of(&currents(&c)[0]);
    step_for(&mut c, 16, 300);
    let st = c.ok("state", json!({}));
    assert_eq!(st["programs"][0]["phase"], "holding", "{st}");
    assert_eq!(
        c.get("cur:VIRTUAL-1.loop"),
        json!(true),
        "A loops while held"
    );
    step_until(&mut c, 16, 8000, "the switch", n_currents(2));
    let sch = scheduled(&c);
    assert_eq!(sch.len(), 2, "{sch:?}");
    assert_eq!(sch[1]["align"], "end");
    assert!(
        ms_of(&sch[1]) - t0 >= 4000.0 - 150.0 - 17.0,
        "requested in the 3rd loop: {}",
        sch[1]
    );
    let cur = currents(&c);
    close(
        ms_of(&cur[1]) - t0,
        6000.0,
        60.0,
        "handoff at the 3rd loop's end",
    );
}

#[test]
fn max_cuts_mid_video_now() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("ma", 10.0), clip("mb", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(
        &mut c,
        &items,
        json!({"mode": "on_end", "max_ms": 3000, "transition": fade(500)}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    step_until(&mut c, 16, 6000, "the max switch", n_currents(2));
    let cur = currents(&c);
    let sch = scheduled(&c);
    assert_eq!(cur[1]["reason"], "max", "{}", cur[1]);
    assert_eq!(cur[1]["path"], items[1]);
    let armed = &sch[1];
    assert_eq!(armed["align"], "end", "{armed}");
    let now = &sch[2];
    assert_eq!(now["align"], "now", "{now}");
    assert_eq!(now["effect_id"], "fade", "{now}");
    assert_eq!(now["path"], armed["path"], "the armed B's path is taken");
    close(ms_of(now) - ms_of(&cur[0]), 3000.0, 17.0, "at played 3000");
    let cancelled: Vec<Value> = c
        .named("transition.cancelled")
        .into_iter()
        .filter(|e| e["corr"] == armed["corr"])
        .collect();
    assert_eq!(cancelled.len(), 1, "{cancelled:?}");
    assert_eq!(cancelled[0]["reason"], "superseded");
}

#[test]
fn max_beats_min() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("mma", 10.0), clip("mmb", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(
        &mut c,
        &items,
        json!({"mode": "on_end", "interval_ms": 8000, "max_ms": 3000}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    step_until(&mut c, 16, 6000, "the max switch", n_currents(2));
    let cur = currents(&c);
    assert_eq!(cur[1]["reason"], "max");
    let sch = scheduled(&c);
    // the 10 s clip reaches the 8 s minimum in its first loop: its end is armed at once…
    assert_eq!(sch[1]["align"], "end", "{sch:?}");
    // …and the cap still cuts it at 3 s, taking the armed B
    assert_eq!(sch[2]["align"], "now", "{sch:?}");
    assert_eq!(sch[2]["path"], sch[1]["path"]);
    close(
        ms_of(&sch[2]) - ms_of(&cur[0]),
        3000.0,
        17.0,
        "at played 3000",
    );
}

#[test]
fn zero_means_off_for_both() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("za", 4.0), clip("zb", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(
        &mut c,
        &items,
        json!({"mode": "on_end", "interval_ms": 0, "max_ms": 0}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    step_until(&mut c, 33, 16_000, "a → b → a", n_currents(3));
    let cur = currents(&c);
    close(
        ms_of(&cur[1]) - ms_of(&cur[0]),
        4000.0,
        60.0,
        "a to its end",
    );
    close(
        ms_of(&cur[2]) - ms_of(&cur[1]),
        10_000.0,
        60.0,
        "b to its end",
    );
    assert!(
        scheduled(&c)[1..].iter().all(|e| e["align"] == "end"),
        "{:?}",
        scheduled(&c)
    );
}

fn synth_scene(name: &str, rgb: [u8; 3]) -> String {
    let spec = SyntheticSpec {
        pattern: Pattern::Solid,
        rgb,
        ..SyntheticSpec::default()
    };
    s(&common::synthetic_scene(name, &spec)).to_string()
}

fn scene_program(c: &mut Client, items: &[(&str, bool)], props: Value) {
    c.ok(
        "subscribe",
        json!({"topics": ["program.", "transition.", "source."]}),
    );
    let mut p = json!({
        "items": items.iter().map(|(i, scene)| if *scene {
            json!({"path": i, "props": {"kind": "scene"}})
        } else {
            json!({"path": i})
        }).collect::<Vec<_>>(),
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

fn scene_serve() -> Option<Serve> {
    Serve::start_env(&[("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", "1")])
}

/// Two presets of one scene in one program (paths P1/P2, the same `scene_dir`, red / green
/// `scene_props`) are two items: `program.current` alternates P1 / P2 and every switch is a
/// transition between two distinct sources, each showing its own colour — never one source
/// re-propped. Failure it catches: items keyed by the loaded folder (one item, no switch) or a
/// switch done as a live property change.
#[test]
fn two_presets_of_one_scene_rotate_as_two_items() {
    let Some(srv) = scene_serve() else { return };
    let mut c = srv.client();
    let base = synth_scene("prog-preset-base", [255, 255, 255]);
    let p1 = srv.path("presets/900000201");
    let p2 = srv.path("presets/900000202");
    std::fs::create_dir_all(&p1).unwrap();
    std::fs::create_dir_all(&p2).unwrap();
    let item = |p: &Path, rgb: [u8; 3]| {
        json!({"path": s(p), "props": {"kind": "scene", "scene_dir": base,
                                       "scene_props": {"rgb": rgb}}})
    };
    c.ok(
        "subscribe",
        json!({"topics": ["program.", "transition.", "source."]}),
    );
    c.ok(
        "create",
        json!({"kind": "program", "id": "prog:main", "props": {
            "items": [item(&p1, [255, 0, 0]), item(&p2, [0, 255, 0])],
            "seed": 1, "mode": "timer", "interval_ms": 1000, "transition": fade(200)}}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    let shot = srv.path("preset-rot.png");
    let mut seen = Vec::new();
    for n in 1..=3 {
        step_until(&mut c, 16, 8000, "the next current", n_currents(n));
        // past the effect: the output shows the current item alone
        step_for(&mut c, 16, 400);
        let cur = currents(&c)[n - 1].clone();
        let want = if cur["path"] == json!(s(&p1)) { [255, 0, 0] } else { [0, 255, 0] };
        c.ok("capture", json!({"target": "out:VIRTUAL-1", "path": s(&shot)}));
        let px = png_rgb(&shot, 100, 100);
        assert!(
            px.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 2),
            "current {n} ({}) shows {px:?}, want {want:?}",
            cur["path"]
        );
        seen.push(cur["path"].as_str().unwrap().to_string());
    }
    assert_eq!(seen, [s(&p1), s(&p2), s(&p1)], "alternates P1 / P2");
    let started: Vec<Value> = c
        .named("transition.started")
        .into_iter()
        .filter(|e| e["b"]["path"] == json!(s(&p1)) || e["b"]["path"] == json!(s(&p2)))
        .collect();
    assert!(started.len() >= 3, "a transition per switch: {started:?}");
    for e in &started[1..] {
        let a = e["a"].as_array().unwrap();
        assert!(!a.is_empty(), "an S→S transition with an A: {e}");
        for side in a {
            assert_ne!(side["id"], e["b"]["id"], "two distinct sources: {e}");
            assert_ne!(side["path"], e["b"]["path"], "the other preset: {e}");
        }
    }
}

fn png_rgb(path: &Path, x: u32, y: u32) -> [u8; 3] {
    let dec = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()));
    let mut rd = dec.read_info().unwrap();
    let mut buf = vec![0; rd.output_buffer_size().unwrap()];
    let info = rd.next_frame(&mut buf).unwrap();
    let i = ((y * info.width + x) * 4) as usize;
    [buf[i], buf[i + 1], buf[i + 2]]
}

#[test]
fn scene_switches_after_scenes_after() {
    let Some(srv) = scene_serve() else { return };
    let mut c = srv.client();
    let sc = synth_scene("prog-sa-900000101", [255, 0, 0]);
    let v = clip("sa_v", 4.0);
    scene_program(
        &mut c,
        &[(&sc, true), (&v, false)],
        json!({"mode": "on_end", "interval_ms": 3000, "separate_scenes": true,
               "scenes_after_ms": 3000}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    step_until(&mut c, 16, 6000, "scene → video", n_currents(2));
    let cur = currents(&c);
    assert_eq!(cur[1]["reason"], "scenes_after", "{}", cur[1]);
    let sch = scheduled(&c);
    assert_eq!(sch[1]["align"], "now");
    close(
        ms_of(&sch[1]) - ms_of(&cur[0]),
        3000.0,
        17.0,
        "the scene at 3000",
    );
    // the video ignores "scenes after" and its 3 s minimum is under its 4 s: its end
    step_until(&mut c, 16, 8000, "video → scene", n_currents(3));
    let cur = currents(&c);
    assert_eq!(cur[2]["reason"], "end", "{}", cur[2]);
    close(
        ms_of(&cur[2]) - ms_of(&cur[1]),
        4000.0,
        60.0,
        "the video to its end",
    );
}

#[test]
fn separate_off_scene_follows_min_then_max() {
    let Some(srv) = scene_serve() else { return };
    let mut c = srv.client();
    let a = synth_scene("prog-so-900000102", [255, 0, 0]);
    let b = synth_scene("prog-so-900000103", [0, 0, 255]);
    scene_program(
        &mut c,
        &[(&a, true), (&b, true)],
        json!({"mode": "on_end", "interval_ms": 3000, "separate_scenes": false}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    step_until(&mut c, 16, 6000, "min", n_currents(2));
    let cur = currents(&c);
    assert_eq!(cur[1]["reason"], "end", "{}", cur[1]);
    close(
        ms_of(&cur[1]) - ms_of(&cur[0]),
        3000.0,
        60.0,
        "a scene's minimum is its end",
    );
    // min 0 + max 2000 → at 2000
    c.ok("set", json!({"path": "prog:main.interval_ms", "value": 0}));
    c.ok("set", json!({"path": "prog:main.max_ms", "value": 2000}));
    step_until(&mut c, 16, 4000, "max", n_currents(3));
    let cur = currents(&c);
    assert_eq!(cur[2]["reason"], "max", "{}", cur[2]);
    close(ms_of(&cur[2]) - ms_of(&cur[1]), 2000.0, 60.0, "the maximum");
    // both 0 → no switch in 8 s
    c.ok("set", json!({"path": "prog:main.max_ms", "value": 0}));
    step_for(&mut c, 50, 8000);
    assert_eq!(currents(&c).len(), 3);
}

#[test]
fn image_follows_scene_rule_with_toggle_on() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [png("is_a", [255, 0, 0]), png("is_b", [0, 255, 0])];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(
        &mut c,
        &items,
        json!({"mode": "on_end", "interval_ms": 0, "separate_scenes": true,
               "scenes_after_ms": 3000}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    step_until(&mut c, 16, 5000, "after 3000", n_currents(2));
    let cur = currents(&c);
    assert_eq!(cur[1]["reason"], "scenes_after");
    close(
        ms_of(&cur[1]) - ms_of(&cur[0]),
        3000.0,
        60.0,
        "the image's 3 s",
    );
}

#[test]
fn image_min_with_toggle_off() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [png("im_a", [255, 0, 0]), png("im_b", [0, 255, 0])];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(
        &mut c,
        &items,
        json!({"mode": "on_end", "interval_ms": 0, "separate_scenes": false}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    let t0 = ms_of(&currents(&c)[0]);
    step_until(&mut c, 16, 2000, "the next request", |evs| {
        evs.iter()
            .filter(|e| e["event"] == "transition.scheduled" && e["origin"] == ORIGIN)
            .count()
            >= 2
    });
    // minimum 0: the image moves on within one tick of its commit
    assert!(ms_of(&scheduled(&c)[1]) - t0 <= 17.0, "{:?}", scheduled(&c));
}

/// `program.play`'s `spans` and `fit` are its first item's: set as that item starts to show, on every
/// output named, not as it is asked for; the program's next switch leaves them. A refused layout
/// plays nothing.
#[test]
fn a_play_brings_its_layout() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [png("pl_a", [255, 0, 0]), png("pl_b", [0, 255, 0])];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(
        &mut c,
        &items,
        json!({"mode": "timer", "interval_ms": 1000, "transition": fade(100)}),
    );
    let halves = json!({"VIRTUAL-1": [0, 0, 1, 1, 2, 1], "VIRTUAL-2": [1, 0, 1, 1, 2, 1]});
    let e = c.err(
        "program.play",
        json!({"id": "prog:main", "spans": {"VIRTUAL-1": [0, 0]}}),
    );
    assert_eq!(e["code"], "bad_type", "{e}");
    assert!(scheduled(&c).is_empty(), "nothing plays: {:?}", scheduled(&c));
    c.ok("program.play", json!({"id": "prog:main", "spans": halves, "fit": "stretch"}));
    assert_eq!(c.get("out:VIRTUAL-1.span"), Value::Null, "not before it shows");
    step_until(&mut c, 16, 4000, "the first item", n_currents(1));
    let laid = |c: &mut Client| {
        (
            c.get("out:VIRTUAL-1.span"),
            c.get("out:VIRTUAL-2.span"),
            c.get("lay:VIRTUAL-1:main.fit"),
            c.get("lay:VIRTUAL-2:main.fit"),
        )
    };
    let want = (
        json!([0.0, 0.0, 1.0, 1.0, 2.0, 1.0]),
        json!([1.0, 0.0, 1.0, 1.0, 2.0, 1.0]),
        json!("stretch"),
        json!("stretch"),
    );
    assert_eq!(laid(&mut c), want);
    step_until(&mut c, 16, 4000, "the next item", n_currents(2));
    assert_eq!(laid(&mut c), want, "its own switch leaves the layout");
}

#[test]
fn b_commits_at_effect_start() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [png("bc_a", [255, 0, 0]), png("bc_b", [0, 255, 0])];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(
        &mut c,
        &items,
        json!({"mode": "timer", "interval_ms": 1000, "transition": fade(1000)}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    step_until(&mut c, 16, 4000, "the switch", n_currents(2));
    let cur = currents(&c)[1].clone();
    let started: Vec<Value> = c
        .named("transition.started")
        .into_iter()
        .filter(|e| e["corr"] == cur["corr"])
        .collect();
    assert_eq!(started.len(), 1, "{:?}", c.named("transition.started"));
    assert_eq!(ms_of(&started[0]), ms_of(&cur), "the same instant");
    assert!(
        c.named("transition.handoff")
            .iter()
            .all(|e| e["corr"] != cur["corr"]),
        "before the handoff"
    );
    assert_eq!(
        c.get("prog:main.path"),
        json!(items[1]),
        "B during the effect"
    );
    assert_eq!(c.get("prog:main.played_ms"), json!(0.0));
}

#[test]
fn transition_off_on_end_is_a_gapless_cut_at_a_end() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("ga", 2.0), clip("gb", 2.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(
        &mut c,
        &items,
        json!({"mode": "on_end", "transition": {"enabled": false}}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    step_until(&mut c, 16, 4000, "the switch", n_currents(2));
    let sch = scheduled(&c);
    assert_eq!(sch[1]["effect_id"], Value::Null, "{}", sch[1]);
    assert_eq!(sch[1]["align"], "end", "{}", sch[1]);
    let cur = currents(&c);
    close(ms_of(&cur[1]) - ms_of(&cur[0]), 2000.0, 40.0, "at A's end");
}

#[test]
fn effect_pick_reaches_the_request() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [png("ep_a", [255, 0, 0]), png("ep_b", [0, 255, 0])];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(
        &mut c,
        &items,
        json!({"mode": "timer", "interval_ms": 1000,
               "transition": {"enabled": true, "effects": ["fade", "wipeLeft"],
                              "duration_ms": 400, "duration_max_ms": 600}}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    step_until(&mut c, 16, 6000, "4 currents", n_currents(4));
    let sch = scheduled(&c);
    // the first switch is from nothing: a cut, whatever was picked for it
    assert_eq!(sch[0]["effect_id"], Value::Null, "{}", sch[0]);
    let effects: Vec<&str> = sch[1..3]
        .iter()
        .map(|e| e["effect_id"].as_str().unwrap())
        .collect();
    assert_eq!(effects, ["wipeLeft", "fade"]);
    for e in &sch {
        let d = e["duration_ms"].as_u64().unwrap();
        assert!((400..=600).contains(&d), "{e}");
    }
    // the catalogue's default params reach the transition (its effect node)
    let defaults = c.ok("effects", json!({}));
    assert!(
        defaults["ids"]
            .as_array()
            .unwrap()
            .contains(&json!("wipeLeft"))
    );
}

#[test]
fn failed_item_backs_off_and_skips() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let bad1 = srv.path("garbage1.mp4");
    let bad2 = srv.path("garbage2.mp4");
    std::fs::write(&bad1, b"not a video at all").unwrap();
    std::fs::write(&bad2, b"not a video either").unwrap();
    let a = png("fl_a", [255, 0, 0]);
    let d = png("fl_d", [0, 0, 255]);
    let items = [a.as_str(), s(&bad1), s(&bad2), d.as_str()];
    program(
        &mut c,
        &items,
        json!({"mode": "timer", "interval_ms": 1000}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    step_until(&mut c, 50, 20_000, "d", n_currents(2));
    let failed = c.named("program.failed");
    assert_eq!(failed.len(), 2, "{failed:?}");
    assert_eq!(failed[0]["path"], items[1]);
    assert_eq!(failed[0]["backoff_ms"], 1000);
    assert_eq!(failed[1]["path"], items[2]);
    assert_eq!(failed[1]["backoff_ms"], 2000, "a second failure in a row");
    let cur = currents(&c);
    assert_eq!(cur[1]["path"], items[3]);
    assert_eq!(cur[1]["reason"], "failed_skip");
    // a handoff resets the ladder; the failed items are passed over
    step_until(&mut c, 50, 5000, "a again", n_currents(3));
    let cur = currents(&c);
    assert_eq!(cur[2]["path"], items[0], "{cur:?}");
    let st = c.ok("state", json!({}));
    assert_eq!(st["programs"][0]["failures"], 0, "{st}");
    let p = c.ok("probe", json!({"name": "programs"}));
    assert_eq!(p["programs"][0]["item_flags"][1]["failed"], true, "{p}");
}

#[test]
fn all_items_unplayable_stops_without_spinning() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let col = c.ok(
        "create",
        json!({"kind": "source", "props": {"kind": "color", "color": [0, 1, 0]}}),
    );
    c.ok(
        "set",
        json!({"path": "lay:*:main.content", "value": col["id"]}),
    );
    c.step(16);
    let bad: Vec<String> = (0..3)
        .map(|i| {
            let p = srv.path(&format!("junk{i}.mp4"));
            std::fs::write(&p, format!("junk {i}")).unwrap();
            s(&p).to_string()
        })
        .collect();
    let items: Vec<&str> = bad.iter().map(String::as_str).collect();
    program(
        &mut c,
        &items,
        json!({"mode": "timer", "interval_ms": 1000}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    step_for(&mut c, 100, 60_000);
    let sch = scheduled(&c);
    assert!(sch.len() <= 6, "{} requests in 60 s: {sch:?}", sch.len());
    assert_eq!(
        c.named("program.empty").len(),
        1,
        "{:?}",
        c.named("program.empty")
    );
    assert_eq!(
        c.get("cur:VIRTUAL-1.kind"),
        json!("color"),
        "what was shown stays"
    );
}

#[test]
fn skip_flag_is_respected() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [
        png("sk_a", [255, 0, 0]),
        png("sk_b", [0, 255, 0]),
        png("sk_c", [0, 0, 255]),
    ];
    c.ok("subscribe", json!({"topics": ["program.", "transition."]}));
    c.ok(
        "create",
        json!({"kind": "program", "id": "prog:main", "props": {
            "items": [{"path": items[0]}, {"path": items[1], "skip": true}, {"path": items[2]}],
            "mode": "timer", "interval_ms": 500, "seed": 1}}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    step_until(&mut c, 16, 5000, "5 currents", n_currents(5));
    assert!(
        currents(&c).iter().all(|e| e["path"] != items[1]),
        "{:?}",
        currents(&c)
    );
}

#[test]
fn broken_scene_advances_now() {
    let Some(srv) = scene_serve() else { return };
    let mut c = srv.client();
    let spec = SyntheticSpec {
        pattern: Pattern::Solid,
        crash_after_ms: Some(50),
        ..SyntheticSpec::default()
    };
    let bad = s(&common::synthetic_scene("prog-broken-900000104", &spec)).to_string();
    let a = png("br_a", [0, 255, 0]);
    let b = png("br_b", [0, 0, 255]);
    scene_program(
        &mut c,
        &[(&bad, true), (&a, false), (&b, false)],
        json!({"mode": "timer", "interval_ms": 3000}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    let t = Instant::now();
    while !currents(&c).iter().any(|e| e["reason"] == "broken") {
        assert!(
            t.elapsed() < Duration::from_secs(30),
            "no broken advance: {:?}",
            c.events
        );
        // a crashing scene's frame may never come: a step timeout is no failure here
        let _ = c.call("step", json!({"ms": 16}));
        std::thread::sleep(Duration::from_millis(10));
    }
    let cur = currents(&c);
    let br = cur.iter().find(|e| e["reason"] == "broken").unwrap();
    assert_eq!(br["path"], json!(a));
    let st = c.ok("state", json!({}));
    assert_eq!(st["programs"][0]["broken"], json!([bad]), "{st}");
    // passed over on the next cycle
    step_until(&mut c, 50, 10_000, "a cycle", n_currents(cur.len() + 2));
    assert!(currents(&c).iter().skip(1).all(|e| e["path"] != json!(bad)));
}

#[test]
fn countdown_survives_player_pause() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [png("pp_a", [255, 0, 0]), png("pp_b", [0, 255, 0])];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(
        &mut c,
        &items,
        json!({"mode": "timer", "interval_ms": 2000}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    step_until(&mut c, 16, 1000, "the play", n_currents(1));
    step_for(&mut c, 16, 500);
    c.ok("set", json!({"path": "player.paused", "value": true}));
    c.step(16);
    let r0 = c.get("prog:main.remaining_ms").as_f64().unwrap();
    step_for(&mut c, 100, 5000);
    assert_eq!(currents(&c).len(), 1, "no switch while paused");
    close(
        c.get("prog:main.remaining_ms").as_f64().unwrap(),
        r0,
        1.0,
        "the countdown stops",
    );
    c.ok("set", json!({"path": "player.paused", "value": false}));
    step_until(&mut c, 16, 3000, "the switch", n_currents(2));
}

#[test]
fn every_switch_combo() {
    let Some(srv) = scene_serve() else { return };
    let mut c = srv.client();
    let v1 = clip("cv1", 10.0);
    let v2 = clip("cv2", 10.0);
    let s1 = synth_scene("prog-combo-900000105", [255, 0, 0]);
    let s2 = synth_scene("prog-combo-900000106", [0, 0, 255]);
    // V→V, V→S, S→S, S→V in one cycle
    for method in ["full-live", "reveal", "frozen"] {
        if c.ok("state", json!({}))["programs"]
            .as_array()
            .is_some_and(|p| !p.is_empty())
        {
            c.ok("destroy", json!({"id": "prog:main"}));
        }
        c.events.clear();
        scene_program(
            &mut c,
            &[(&v1, false), (&v2, false), (&s1, true), (&s2, true)],
            json!({"mode": "timer", "interval_ms": 2000,
                   "transition": {"enabled": true, "effects": ["fade"], "duration_ms": 300,
                                  "method": method}}),
        );
        c.ok("program.play", json!({"id": "prog:main"}));
        let mut t = 0;
        while currents(&c).len() < 5 {
            assert!(t < 15_000, "{method}: {:?}", currents(&c));
            c.step(33);
            t += 33;
            let p = c.ok("probe", json!({"name": "sources"}));
            let live = p["sources"]
                .as_array()
                .unwrap()
                .iter()
                // what plays: a live video or scene, not a still snapshot, not a grave
                // ramped to silence and waiting to be destroyed
                .filter(|s| {
                    s["effective_paused"] == json!(false)
                        && matches!(s["kind"].as_str(), Some("video" | "scene"))
                        && s["gains"]["anticlick"].as_f64().unwrap_or(0.0) > -90.0
                })
                .count();
            assert!(live <= 2, "{method}: {live} unpaused sources: {p}");
        }
        let n = c.named("transition.handoff").len();
        assert!(n >= 4, "{method}: every switch handed off ({n})");
        assert!(c.named("transition.failed").is_empty(), "{method}");
    }
}

/// The fake VRAM sampler's next reading (`tests/api.rs`' `write_vram`): an 8 GiB card with
/// `free` MiB free, `procs` = (pid, MiB); written via a rename.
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

/// Real clock: poll (`state` pumps the events) until `pred`, ≤ `limit`.
fn wait_real(
    c: &mut Client,
    limit: Duration,
    what: &str,
    mut pred: impl FnMut(&mut Client) -> bool,
) {
    let t = Instant::now();
    while !pred(c) {
        if t.elapsed() >= limit {
            // Everything a stalled rotation needs to be read from (a stall seen once under a
            // loaded suite printed only `program.current`, not enough to diagnose it).
            let vram = c.ok("logs", json!({"kind_prefix": "vram.", "limit": 50}));
            let prog = c.ok("probe", json!({"name": "programs"}));
            panic!(
                "{what}: not within {limit:?}: {:?}\nvram events: {vram}\nprograms: {prog}",
                c.named("program.current")
            );
        }
        std::thread::sleep(Duration::from_millis(50));
        c.ok("state", json!({}));
    }
}

/// Real clock: `prog:main` on both screens plays a scene that breaks (item 0; 1 and 2 are pictures)
/// while another client's switch of `outputs` loads for long. → the player, its client, the items
/// and that switch's corr, once the scene is broken.
fn broken_behind_another_switch(tag: &str, outputs: &str) -> Option<(Serve, Client, [String; 3], Value)> {
    let srv = Serve::start_clock(&[("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", "1")], "real")?;
    let mut c = srv.client();
    let scene = |name: &str, spec: SyntheticSpec| {
        s(&common::synthetic_scene(&format!("prog-{tag}-{name}"), &spec)).to_string()
    };
    let bad = scene("bad", SyntheticSpec { crash_after_ms: Some(300), ..Default::default() });
    let slow = scene("slow", SyntheticSpec { load_ms: 60_000, load_busy: true, ..Default::default() });
    let items = [bad, png(&format!("{tag}_a"), [0, 255, 0]), png(&format!("{tag}_b"), [0, 0, 255])];
    scene_program(
        &mut c,
        &[(&items[0], true), (&items[1], false), (&items[2], false)],
        json!({"mode": "timer", "interval_ms": 3_600_000}),
    );
    verb(&mut c, "play", json!({"index": 0}));
    wait_real(&mut c, Duration::from_secs(10), "the scene", |c| !currents(c).is_empty());
    let to = json!({"kind": "scene", "path": slow});
    let r = c.ok("transition", json!({"outputs": outputs, "to": to, "effect_id": null, "align": "now"}));
    assert_eq!(prog(&mut c)["broken"], json!([]), "broken before the other switch: proved nothing");
    wait_real(&mut c, Duration::from_secs(30), "the scene breaks", |c| {
        prog(c)["broken"] == json!([items[0]])
    });
    Some((srv, c, items, r["corr"].clone()))
}

/// The playing scene broke while another client's switch was loading, so the program waits; what the
/// user then asks it for is what comes, not the item after the broken one.
#[test]
fn a_held_break_leaves_the_users_own_switch_alone() {
    let Some((_srv, mut c, items, _)) = broken_behind_another_switch("held", "out:*") else { return };
    let spec = SyntheticSpec { load_ms: 1500, load_busy: true, ..Default::default() };
    let asked = s(&common::synthetic_scene("prog-held-asked", &spec)).to_string();
    let mut all: Vec<Value> = items.iter().map(|i| json!({"path": i})).collect();
    all[0]["props"] = json!({"kind": "scene"});
    all.push(json!({"path": asked, "props": {"kind": "scene"}}));
    c.ok("set", json!({"path": "prog:main.items", "value": all}));
    assert_eq!(currents(&c).len(), 1, "it moved on already: {:?}", currents(&c));
    verb(&mut c, "play", json!({"index": 3}));
    wait_real(&mut c, Duration::from_secs(10), "a switch", |c| currents(c).len() > 1);
    assert_eq!(currents(&c)[1]["path"], json!(asked), "{:?}", currents(&c));
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(500) {
        c.ok("state", json!({}));
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(currents(&c).len(), 2, "the break came after it: {:?}", currents(&c));
}

/// The same on a program of two screens with the other client's switch on the second only: the
/// program's next item would go onto both, so it waits for that switch too, and moves on after it.
#[test]
fn a_break_waits_for_a_switch_of_another_output() {
    let Some((_srv, mut c, items, corr)) = broken_behind_another_switch("second", "out:VIRTUAL-2") else {
        return;
    };
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(1) {
        c.ok("state", json!({}));
        std::thread::sleep(Duration::from_millis(50));
    }
    let cancelled = c.named("transition.cancelled");
    assert!(cancelled.iter().all(|e| e["corr"] != corr), "cut off: {cancelled:?}");
    assert_eq!(currents(&c).len(), 1, "{:?}", currents(&c));
    c.ok("cancel", json!({"corr": corr}));
    wait_real(&mut c, Duration::from_secs(5), "the program moves on", |c| currents(c).len() > 1);
    let next = &currents(&c)[1];
    assert_eq!((&next["path"], &next["reason"]), (&json!(items[1]), &json!("broken")));
}

#[test]
fn vram_stopped_scene_advances_without_broken_flag() {
    let file =
        std::env::temp_dir().join(format!("liascape-program-vram-{}.json", std::process::id()));
    write_vram(&file, 6000.0, &[]);
    let probe = format!("fake:{}", file.display());
    let Some(srv) = Serve::start_clock(
        &[
            ("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", "1"),
            ("LIASCAPE_PLAYER_VRAM_PROBE", &probe),
            ("LIASCAPE_PLAYER_VRAM_TIMING", "50,300,600,200,1000"),
        ],
        "real",
    ) else {
        return;
    };
    let mut c = srv.client();
    c.ok(
        "set",
        json!({"path": "player.scene_vram_limit_mib", "value": 1536}),
    );
    let sc = synth_scene("prog-vram-900000107", [10, 200, 30]);
    let a = png("vr_a", [255, 0, 0]);
    let b = png("vr_b", [0, 0, 255]);
    scene_program(
        &mut c,
        &[(&sc, true), (&a, false), (&b, false)],
        json!({"mode": "timer", "interval_ms": 60000}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    let mut pid = 0;
    wait_real(&mut c, Duration::from_secs(10), "the scene's worker", |c| {
        let w = c.ok("probe", json!({"name": "workers"}));
        pid = w["workers"][0]["pid"].as_u64().unwrap_or(0);
        pid != 0
    });
    write_vram(&file, 6000.0, &[(pid, 1800.0)]);
    wait_real(&mut c, Duration::from_secs(8), "the vram advance", |c| {
        c.named("program.current")
            .iter()
            .any(|e| e["reason"] == "vram")
    });
    let cur = c.named("program.current");
    let v = cur.iter().find(|e| e["reason"] == "vram").unwrap();
    assert_eq!(v["path"], json!(a), "{v}");
    let st = c.ok("state", json!({}));
    assert_eq!(
        st["programs"][0]["broken"],
        json!([]),
        "a VRAM stop is not broken: {st}"
    );
    let p = c.ok("probe", json!({"name": "programs"}));
    assert_eq!(p["programs"][0]["item_flags"][0]["broken"], false, "{p}");
    let _ = std::fs::remove_file(&file);
}

// ---------------------------------------------------------------- user switches, live edits

/// `state.programs[0]`.
fn prog(c: &mut Client) -> Value {
    c.ok("state", json!({}))["programs"][0].clone()
}

/// `program.<verb>` on `prog:main` (+ `extra` args) → its reply.
fn verb(c: &mut Client, verb: &str, extra: Value) -> Value {
    let mut a = json!({"id": "prog:main"});
    for (k, v) in extra.as_object().unwrap() {
        a[k] = v.clone();
    }
    c.ok(&format!("program.{verb}"), a)
}

/// `n` distinct solid PNGs named `<tag><i>`.
fn pngs(tag: &str, n: usize) -> Vec<String> {
    (0..n)
        .map(|i| png(&format!("{tag}{i}"), [(i * 20) as u8, 255 - (i * 20) as u8, 60]))
        .collect()
}

/// Step until a `program.armed` count reaches `n`, return the program's state then.
fn wait_armed(c: &mut Client, n: usize) -> Value {
    step_until(c, 16, 4000, "armed", |evs| {
        evs.iter().filter(|e| e["event"] == "program.armed").count() >= n
    });
    c.step(16);
    let p = prog(c);
    assert_eq!(p["phase"], "armed", "{p}");
    p
}

#[test]
fn next_prev_random_follow_the_history_contract() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("hc", 5);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    // the timer at 0 never switches by itself: only the verbs move it
    program(&mut c, &items, json!({"mode": "timer", "interval_ms": 0}));
    let mut n = 0;
    let mut go = |c: &mut Client, v: &str| -> Value {
        let r = verb(c, v, json!({}));
        if !r["corr"].is_null() {
            n += 1;
            step_until(c, 16, 2000, v, n_currents(n));
        }
        r
    };
    go(&mut c, "play");
    go(&mut c, "next");
    go(&mut c, "next");
    go(&mut c, "prev");
    go(&mut c, "prev");
    let none = go(&mut c, "prev");
    assert_eq!(none["corr"], Value::Null, "previous at the session's first item");
    assert_eq!(none["path"], Value::Null);
    go(&mut c, "next");
    go(&mut c, "next");
    go(&mut c, "next");
    let cur = currents(&c);
    let paths: Vec<&str> = cur.iter().map(|e| e["path"].as_str().unwrap()).collect();
    let i = |k: usize| items[k];
    assert_eq!(paths, [i(0), i(1), i(2), i(1), i(0), i(1), i(2), i(3)]);
    let reasons: Vec<&str> = cur.iter().map(|e| e["reason"].as_str().unwrap()).collect();
    assert_eq!(
        reasons,
        ["play", "next", "next", "prev", "prev", "next", "next", "next"]
    );
    // a, b, c, back → b; random → x ≠ b; history [a, b, x]; next follows x's order place
    go(&mut c, "prev");
    go(&mut c, "prev");
    let p = prog(&mut c);
    assert_eq!(p["path"], json!(i(1)), "{p}");
    let r = go(&mut c, "random");
    let x = r["path"].as_str().unwrap().to_string();
    assert_ne!(x, i(1));
    assert_eq!(currents(&c).last().unwrap()["reason"], "random");
    let p = prog(&mut c);
    assert_eq!(p["history"], json!([i(0), i(1), &x]), "{p}");
    let at = items.iter().position(|p| *p == x).unwrap();
    let r = go(&mut c, "next");
    assert_eq!(r["path"], json!(items[(at + 1) % items.len()]));
}

#[test]
fn prev_at_session_start_does_nothing() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("ps_a", 4.0), clip("ps_b", 4.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(&mut c, &items, json!({"mode": "on_end"}));
    verb(&mut c, "play", json!({}));
    let before = wait_armed(&mut c, 1);
    let r = verb(&mut c, "prev", json!({}));
    assert_eq!(r["corr"], Value::Null, "{r}");
    c.step(16);
    let after = prog(&mut c);
    assert_eq!(after["corr"], before["corr"], "the armed switch is left alone");
    assert_eq!(after["phase"], "armed");
    assert!(c.named("transition.cancelled").is_empty());
}

#[test]
fn next_during_armed_wait_takes_the_armed_b() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("na_a", 6.0), clip("na_b", 6.0), clip("na_c", 6.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(&mut c, &items, json!({"mode": "on_end", "order": "shuffle"}));
    verb(&mut c, "play", json!({}));
    let armed = wait_armed(&mut c, 1);
    let r = verb(&mut c, "next", json!({}));
    assert_eq!(r["path"], armed["next"], "{r} vs {armed}");
    step_until(&mut c, 16, 2000, "the next", n_currents(2));
    let cur = currents(&c);
    assert_eq!(cur[1]["reason"], "next");
    assert_eq!(cur[1]["path"], armed["next"]);
    let cancelled: Vec<Value> = c
        .named("transition.cancelled")
        .into_iter()
        .filter(|e| e["corr"] == armed["corr"])
        .collect();
    assert_eq!(cancelled.len(), 1, "{cancelled:?}");
    assert_eq!(cancelled[0]["reason"], "superseded");
}

#[test]
fn next_during_running_effect_goes_past_b() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("nr", 4);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(
        &mut c,
        &items,
        json!({"mode": "timer", "interval_ms": 0, "transition": fade(2000)}),
    );
    verb(&mut c, "play", json!({}));
    step_until(&mut c, 16, 4000, "the play's handoff", |evs| {
        evs.iter().any(|e| e["event"] == "transition.handoff")
    });
    let b = verb(&mut c, "next", json!({}));
    assert_eq!(b["path"], json!(items[1]));
    step_until(&mut c, 16, 2000, "B started", n_currents(2));
    step_for(&mut c, 16, 400);
    assert!(
        c.named("transition.handoff")
            .iter()
            .all(|e| e["corr"] != b["corr"]),
        "B's effect still runs"
    );
    let r = verb(&mut c, "next", json!({}));
    assert_eq!(r["path"], json!(items[2]), "the item after B: {r}");
    step_until(&mut c, 16, 2000, "the next", n_currents(3));
    let h: Vec<Value> = c
        .named("transition.handoff")
        .into_iter()
        .filter(|e| e["corr"] == b["corr"])
        .collect();
    assert_eq!(h.len(), 1, "B committed early");
    assert_eq!(h[0]["committed"], json!(true), "{}", h[0]);
    let cur = currents(&c);
    assert_eq!(cur[2]["from"], json!(items[1]));
}

/// Sources playing now (not paused, not ramped to silence) and how many sources exist.
fn live_sources(c: &mut Client) -> (usize, Vec<String>) {
    let p = c.ok("probe", json!({"name": "sources"}));
    let srcs = p["sources"].as_array().unwrap();
    let live = srcs
        .iter()
        .filter(|s| {
            s["effective_paused"] == json!(false)
                && s["gains"]["anticlick"].as_f64().unwrap_or(0.0) > -90.0
        })
        .count();
    let paths = srcs
        .iter()
        .map(|s| s["path"].as_str().unwrap_or("").to_string())
        .collect();
    (live, paths)
}

#[test]
fn next_storm_lands_on_the_last() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("ns", 12);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(
        &mut c,
        &items,
        json!({"mode": "timer", "interval_ms": 0, "transition": fade(300)}),
    );
    verb(&mut c, "play", json!({"index": 3}));
    step_until(&mut c, 16, 2000, "the play's handoff", |evs| {
        evs.iter().any(|e| e["event"] == "transition.handoff")
    });
    // 10 nexts within 3 steps (each a separate request, as from 10 CLI processes)
    let mut last = Value::Null;
    for burst in [4, 3, 3] {
        for _ in 0..burst {
            last = verb(&mut c, "next", json!({}));
        }
        c.step(16);
        let (live, _) = live_sources(&mut c);
        assert!(live <= 2, "{live} playing sources mid-storm");
    }
    let want = items[(3 + 10) % 12];
    assert_eq!(last["path"], json!(want), "{last}");
    step_until(&mut c, 16, 3000, "the last one's handoff", |evs| {
        evs.iter()
            .any(|e| e["event"] == "transition.handoff" && e["corr"] == last["corr"])
    });
    c.step(16);
    c.step(16);
    let (live, paths) = live_sources(&mut c);
    assert!(live <= 1, "{live}");
    assert!(
        paths.iter().all(|p| p == want),
        "every superseded B gone: {paths:?}"
    );
    assert_eq!(prog(&mut c)["path"], json!(want));
}

/// A user `next` while paused (the backend's "Stay paused when switching" leaves the pause on)
/// switches with the program's own transition, played on the still frames: B is current and
/// shown, paused, and the rotation clock stays frozen through the effect and after it.
#[test]
fn paused_next_plays_its_effect_on_still_frames() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("kp_a", 6.0), clip("kp_b", 6.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(
        &mut c,
        &items,
        json!({"mode": "timer", "interval_ms": 5000, "transition": fade(500)}),
    );
    verb(&mut c, "play", json!({}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    step_for(&mut c, 16, 600);
    c.ok("set", json!({"path": "player.paused", "value": true}));
    c.step(16);
    let r = verb(&mut c, "next", json!({}));
    step_until(&mut c, 16, 3000, "the next", n_currents(2));
    let sch = scheduled(&c);
    let req = sch.iter().find(|e| e["corr"] == r["corr"]).unwrap();
    assert_eq!(req["effect_id"], "fade", "with its transition: {req}");
    assert_eq!(req["still"], json!(true), "on the still frames: {req}");
    let r0 = c.get("prog:main.remaining_ms").as_f64().unwrap();
    let corr = r["corr"].as_str().unwrap().to_string();
    step_until(&mut c, 16, 3000, "the effect while paused", |evs| {
        evs.iter()
            .any(|e| e["event"] == "transition.done" && e["corr"] == corr)
    });
    close(
        c.get("prog:main.remaining_ms").as_f64().unwrap(),
        r0,
        1.0,
        "the rotation clock stays frozen through the effect",
    );
    assert_eq!(c.get("player.paused"), json!(true));
    let b = currents(&c)[1]["source"].as_str().unwrap().to_string();
    assert_eq!(c.get("lay:VIRTUAL-1:main.content"), json!(b));
    let p = c.ok("probe", json!({"name": "sources"}));
    let bs = p["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["id"] == b)
        .cloned()
        .unwrap();
    assert_eq!(bs["effective_paused"], json!(true), "{bs}");
    step_for(&mut c, 100, 2000);
    close(
        c.get("prog:main.remaining_ms").as_f64().unwrap(),
        r0,
        1.0,
        "the rotation clock stays frozen",
    );
}

#[test]
fn one_item_next_and_random_switch_to_itself() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let a = png("oi_a", [200, 10, 10]);
    program(
        &mut c,
        &[&a],
        json!({"mode": "on_end", "transition": fade(300)}),
    );
    verb(&mut c, "play", json!({}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    step_for(&mut c, 16, 500);
    for (k, v) in ["next", "random"].iter().enumerate() {
        let r = verb(&mut c, v, json!({}));
        assert_eq!(r["path"], json!(a), "{v}: {r}");
        step_until(&mut c, 16, 2000, v, n_currents(k + 2));
        step_for(&mut c, 16, 500);
        let cur = currents(&c);
        assert_eq!(cur[k + 1]["reason"], *v);
        assert_ne!(cur[k + 1]["source"], cur[k]["source"], "a new source");
        let req = scheduled(&c)
            .into_iter()
            .find(|e| e["corr"] == r["corr"])
            .unwrap();
        assert_eq!(req["effect_id"], "fade", "with its transition: {req}");
    }
}

#[test]
fn live_interval_change_keeps_proportional_remaining() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("li", 2);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(&mut c, &items, json!({"mode": "timer", "interval_ms": 10000}));
    verb(&mut c, "play", json!({}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    step_for(&mut c, 100, 6000);
    let r = c.get("prog:main.remaining_ms").as_f64().unwrap();
    close(r, 4000.0, 120.0, "6 s in");
    c.ok("set", json!({"path": "prog:main.interval_ms", "value": 20000}));
    let r2 = c.get("prog:main.remaining_ms").as_f64().unwrap();
    close(r2, r + 10000.0, 1.0, "elapsed < new → new − elapsed");
    c.ok("set", json!({"path": "prog:main.interval_ms", "value": 5000}));
    let r3 = c.get("prog:main.remaining_ms").as_f64().unwrap();
    close(r3, 5000.0, 1.0, "elapsed ≥ new → a full new interval");
    assert_eq!(currents(&c).len(), 1);
}

#[test]
fn live_min_change_rearms_same_b() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("lm_a", 10.0), clip("lm_b", 10.0), clip("lm_c", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(&mut c, &items, json!({"mode": "on_end", "order": "shuffle"}));
    verb(&mut c, "play", json!({}));
    let armed = wait_armed(&mut c, 1);
    step_for(&mut c, 16, 500);
    let played = c.get("prog:main.played_ms").as_f64().unwrap();
    c.ok("set", json!({"path": "prog:main.interval_ms", "value": 3000}));
    let re = wait_armed(&mut c, 2);
    assert_ne!(re["corr"], armed["corr"], "a new request");
    assert_eq!(re["next"], armed["next"], "the same B");
    assert!(re["played_ms"].as_f64().unwrap() >= played, "{re}");
    let cancelled = c.named("transition.cancelled");
    assert!(
        cancelled.iter().any(|e| e["corr"] == armed["corr"]),
        "{cancelled:?}"
    );
    assert_eq!(currents(&c).len(), 1, "no switch");
}

#[test]
fn live_max_change_applies_next_tick() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("lx_a", 10.0), clip("lx_b", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(&mut c, &items, json!({"mode": "on_end"}));
    verb(&mut c, "play", json!({}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    step_for(&mut c, 50, 5000);
    let n = scheduled(&c).len();
    c.ok("set", json!({"path": "prog:main.max_ms", "value": 4000}));
    c.step(16);
    let sch = scheduled(&c);
    assert_eq!(sch.len(), n + 1, "{sch:?}");
    assert_eq!(sch[n]["align"], "now");
    step_until(&mut c, 16, 2000, "the max switch", n_currents(2));
    assert_eq!(currents(&c)[1]["reason"], "max");
}

/// A rule edit that is already met (a maximum below the time played) while the clocks stand
/// (a user pause) switches nothing: the switch waits for the resume. UI matrix `programHeld ×
/// prog:maxPlay` — before, the program started its `max` switch under the pause (the picture
/// frozen on A while `/current` and the UI already said B).
#[test]
fn live_max_edit_while_paused_waits_for_the_resume() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("lp_a", 10.0), clip("lp_b", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(&mut c, &items, json!({"mode": "on_end"}));
    verb(&mut c, "play", json!({}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    step_for(&mut c, 50, 5000);
    c.ok("set", json!({"path": "player.paused", "value": true}));
    c.step(20);
    let n = scheduled(&c).len();
    let p0 = c.get("prog:main.played_ms").as_f64().unwrap();
    c.ok("set", json!({"path": "prog:main.max_ms", "value": 4000}));
    for _ in 0..50 {
        c.step(20);
    }
    assert_eq!(scheduled(&c).len(), n, "a switch under the pause: {:?}", scheduled(&c));
    assert_eq!(currents(&c).len(), 1, "the program moved under the pause");
    close(c.get("prog:main.played_ms").as_f64().unwrap(), p0, 1.0, "played");
    c.ok("set", json!({"path": "player.paused", "value": false}));
    step_until(&mut c, 16, 2000, "the max switch after the resume", n_currents(2));
    assert_eq!(currents(&c)[1]["reason"], "max");
}

/// `can_prev` in the program's status tells whether `program.prev` would switch — counting a switch that is
/// still on its way (the backend's `previous` must not lift a user pause for a no-op, and must not drop a real
/// one: a `next` then a `previous` 250 ms apart).
#[test]
fn can_prev_counts_a_switch_on_its_way() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("cp_a", 10.0), clip("cp_b", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(&mut c, &items, json!({"mode": "timer", "interval_ms": 60000}));
    verb(&mut c, "play", json!({}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    assert_eq!(prog(&mut c)["can_prev"], json!(false), "at the first item");
    verb(&mut c, "next", json!({}));
    assert_eq!(prog(&mut c)["can_prev"], json!(true), "next requested, not started");
    step_until(&mut c, 16, 3000, "the next", n_currents(2));
    assert_eq!(prog(&mut c)["can_prev"], json!(true), "on the second item");
    verb(&mut c, "prev", json!({}));
    step_until(&mut c, 16, 3000, "the prev", n_currents(3));
    assert_eq!(prog(&mut c)["can_prev"], json!(false), "back at the first item");
}

#[test]
fn live_mode_toggle_keeps_played_time() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("lt_a", 10.0), clip("lt_b", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(&mut c, &items, json!({"mode": "timer", "interval_ms": 60000}));
    verb(&mut c, "play", json!({}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    step_for(&mut c, 100, 2000);
    let p0 = c.get("prog:main.played_ms").as_f64().unwrap();
    // timer → on_end: the 60 s minimum holds the 10 s clip
    c.ok("set", json!({"path": "prog:main.mode", "value": "on_end"}));
    step_for(&mut c, 16, 200);
    let p = prog(&mut c);
    assert_eq!(p["phase"], "holding", "{p}");
    assert!(p["played_ms"].as_f64().unwrap() >= p0, "{p}");
    // a minimum it reaches → armed
    c.ok("set", json!({"path": "prog:main.interval_ms", "value": 3000}));
    let armed = wait_armed(&mut c, 1);
    // on_end → timer: the armed switch is cancelled, the countdown starts at the interval
    c.ok("set", json!({"path": "prog:main.interval_ms", "value": 60000}));
    let armed2 = wait_armed_or_held(&mut c);
    let corr = armed2["corr"].clone();
    c.ok("set", json!({"path": "prog:main.mode", "value": "timer"}));
    c.step(16);
    let p = prog(&mut c);
    assert_eq!(p["phase"], "playing", "{p}");
    assert_eq!(p["corr"], Value::Null, "{p}");
    close(p["remaining_ms"].as_f64().unwrap(), 60000.0, 20.0, "full interval");
    assert!(p["played_ms"].as_f64().unwrap() >= p0 + 200.0, "{p}");
    let cancelled = c.named("transition.cancelled");
    for k in [&armed["corr"], &corr] {
        if !k.is_null() {
            assert!(cancelled.iter().any(|e| e["corr"] == *k), "{k}: {cancelled:?}");
        }
    }
    assert_eq!(currents(&c).len(), 1, "no switch");
}

/// The program's state once it is armed or holding (a minimum change re-plans).
fn wait_armed_or_held(c: &mut Client) -> Value {
    for _ in 0..50 {
        c.step(16);
        let p = prog(c);
        if p["phase"] == "armed" || p["phase"] == "holding" {
            return p;
        }
    }
    panic!("never armed or held: {}", prog(c));
}

#[test]
fn live_transition_change_rearms_armed_switch() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("lr_a", 10.0), clip("lr_b", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(
        &mut c,
        &items,
        json!({"mode": "on_end", "transition": fade(500)}),
    );
    verb(&mut c, "play", json!({}));
    let armed = wait_armed(&mut c, 1);
    let req = scheduled(&c)
        .into_iter()
        .find(|e| e["corr"] == armed["corr"])
        .unwrap();
    assert_eq!(req["effect_id"], "fade");
    c.ok(
        "set",
        json!({"path": "prog:main.transition",
               "value": {"enabled": true, "effects": ["wipeLeft"], "duration_ms": 500}}),
    );
    let re = wait_armed(&mut c, 2);
    assert_ne!(re["corr"], armed["corr"]);
    assert_eq!(re["next"], armed["next"]);
    let req = scheduled(&c)
        .into_iter()
        .find(|e| e["corr"] == re["corr"])
        .unwrap();
    assert_eq!(req["effect_id"], "wipeLeft", "{req}");
    assert_eq!(req["align"], "end");
    assert!(
        c.named("transition.cancelled")
            .iter()
            .any(|e| e["corr"] == armed["corr"])
    );
}

#[test]
fn live_order_change_plays_rest_once_first() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("lo", 5);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(&mut c, &items, json!({"mode": "timer", "interval_ms": 0}));
    verb(&mut c, "play", json!({}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    c.ok("set", json!({"path": "prog:main.order", "value": "shuffle"}));
    let p = prog(&mut c);
    assert_eq!(p["order"][0], json!(items[0]), "{p}");
    for k in 0..4 {
        verb(&mut c, "next", json!({}));
        step_until(&mut c, 16, 2000, "next", n_currents(k + 2));
    }
    let mut rest: Vec<String> = currents(&c)[1..]
        .iter()
        .map(|e| e["path"].as_str().unwrap().to_string())
        .collect();
    rest.sort();
    let mut want: Vec<String> = items[1..].iter().map(|s| s.to_string()).collect();
    want.sort();
    assert_eq!(rest, want, "the rest, once each");
}

#[test]
fn items_edit_keeps_current_and_played_time() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("ie", 4);
    program(
        &mut c,
        &[&items[0], &items[1], &items[2]],
        json!({"mode": "timer", "interval_ms": 60000}),
    );
    verb(&mut c, "play", json!({"index": 1}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    step_for(&mut c, 100, 2000);
    let p0 = c.get("prog:main.played_ms").as_f64().unwrap();
    let r0 = c.get("prog:main.remaining_ms").as_f64().unwrap();
    let new = json!([{"path": items[2]}, {"path": items[1]}, {"path": items[0]}, {"path": items[3]}]);
    c.ok("set", json!({"path": "prog:main.items", "value": new}));
    c.step(16);
    let p = prog(&mut c);
    assert_eq!(p["path"], json!(items[1]), "{p}");
    assert!(p["played_ms"].as_f64().unwrap() >= p0, "{p}");
    assert!(p["remaining_ms"].as_f64().unwrap() <= r0, "{p}");
    assert_eq!(p["history"], json!([items[1]]));
    assert_eq!(currents(&c).len(), 1, "no switch");
}

#[test]
fn removing_current_lets_it_finish_without_replay() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("rc", 3);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(&mut c, &items, json!({"mode": "timer", "interval_ms": 3000}));
    verb(&mut c, "play", json!({"index": 1}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    step_for(&mut c, 100, 1000);
    c.ok(
        "set",
        json!({"path": "prog:main.items", "value": [{"path": items[0]}, {"path": items[2]}]}),
    );
    c.step(16);
    assert_eq!(currents(&c).len(), 1, "it keeps playing");
    step_until(&mut c, 50, 20_000, "a cycle", n_currents(5));
    let cur = currents(&c);
    assert_eq!(cur[1]["path"], json!(items[2]), "the item after its old place");
    assert!(
        cur[1..].iter().all(|e| e["path"] != json!(items[1])),
        "never replayed: {cur:?}"
    );
}

#[test]
fn removing_the_armed_b_rearms_to_the_new_next() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("rb_a", 10.0), clip("rb_b", 10.0), clip("rb_c", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(&mut c, &items, json!({"mode": "on_end", "interval_ms": 3000}));
    verb(&mut c, "play", json!({}));
    let armed = wait_armed(&mut c, 1);
    assert_eq!(armed["next"], json!(items[1]));
    assert_eq!(c.get("cur:VIRTUAL-1.loop"), json!(false), "align:end ends A's loop");
    let played = c.get("prog:main.played_ms").as_f64().unwrap();
    c.ok(
        "set",
        json!({"path": "prog:main.items", "value": [{"path": items[0]}, {"path": items[2]}]}),
    );
    assert_eq!(
        c.get("cur:VIRTUAL-1.loop"),
        json!(true),
        "the abort restored A's loop"
    );
    assert!(
        c.named("transition.cancelled")
            .iter()
            .any(|e| e["corr"] == armed["corr"])
            || {
                c.step(16);
                c.named("transition.cancelled")
                    .iter()
                    .any(|e| e["corr"] == armed["corr"])
            }
    );
    let re = wait_armed(&mut c, 2);
    assert_eq!(re["next"], json!(items[2]), "{re}");
    assert!(re["played_ms"].as_f64().unwrap() >= played);
    assert_eq!(currents(&c).len(), 1);
}

#[test]
fn reordering_under_the_armed_b_rearms_to_the_new_next() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [
        clip("ro_a", 10.0),
        clip("ro_b", 10.0),
        clip("ro_c", 10.0),
        clip("ro_d", 10.0),
    ];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(&mut c, &items[..3], json!({"mode": "on_end"}));
    verb(&mut c, "play", json!({}));
    let armed = wait_armed(&mut c, 1);
    assert_eq!(armed["next"], json!(items[1]));
    // c moved right after a: b is no longer next (the reorder re-arms the bar's next)
    c.ok(
        "set",
        json!({"path": "prog:main.items",
               "value": [{"path": items[0]}, {"path": items[2]}, {"path": items[1]}]}),
    );
    let re = wait_armed(&mut c, 2);
    assert_eq!(re["next"], json!(items[2]), "{re}");
    assert_ne!(re["corr"], armed["corr"]);
    // an edit that leaves the next item next leaves the armed switch alone
    c.ok(
        "set",
        json!({"path": "prog:main.items",
               "value": [{"path": items[0]}, {"path": items[2]}, {"path": items[1]}, {"path": items[3]}]}),
    );
    c.step(100);
    let p = prog(&mut c);
    assert_eq!(p["corr"], re["corr"], "same switch: {p}");
    assert_eq!(p["next"], json!(items[2]));
    assert_eq!(currents(&c).len(), 1);
}

#[test]
fn undo_regrows_a_one_item_session() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("ug_a", 10.0), clip("ug_b", 10.0), clip("ug_c", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(&mut c, &items[..1], json!({"mode": "on_end"}));
    verb(&mut c, "play", json!({}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    step_for(&mut c, 16, 500);
    assert_eq!(prog(&mut c)["phase"], "playing");
    assert_eq!(scheduled(&c).len(), 1);
    let all: Vec<Value> = items.iter().map(|p| json!({"path": p})).collect();
    c.ok("set", json!({"path": "prog:main.items", "value": all}));
    let armed = wait_armed(&mut c, 1);
    assert_eq!(armed["next"], json!(items[1]));
}

#[test]
fn defaults_and_item_props_reach_the_next_b() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("dp", 3);
    c.ok(
        "subscribe",
        json!({"topics": ["program.", "transition.", "source."]}),
    );
    c.ok(
        "create",
        json!({"kind": "program", "id": "prog:main", "props": {
            "items": [{"path": items[0]}, {"path": items[1], "props": {"gain.user": -3.0}},
                      {"path": items[2]}],
            "defaults": {"gain.user": -10.0},
            "mode": "timer", "interval_ms": 0, "seed": 1}}),
    );
    let gain = |c: &mut Client, k: usize| -> f64 {
        let src = currents(c)[k]["source"].as_str().unwrap().to_string();
        c.get(&format!("{src}.gain.user")).as_f64().unwrap()
    };
    verb(&mut c, "play", json!({}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    assert_eq!(gain(&mut c, 0), -10.0);
    verb(&mut c, "next", json!({}));
    step_until(&mut c, 16, 2000, "next", n_currents(2));
    assert_eq!(gain(&mut c, 1), -3.0, "the item's own wins");
    c.ok(
        "set",
        json!({"path": "prog:main.defaults", "value": {"gain.user": -20.0}}),
    );
    assert_eq!(gain(&mut c, 1), -3.0, "a live source is the resolver's job");
    verb(&mut c, "next", json!({}));
    step_until(&mut c, 16, 2000, "next", n_currents(3));
    assert_eq!(gain(&mut c, 2), -20.0, "the new defaults reach the next B");
}

// ---------------------------------------------------------------- pause, VRAM, parking, persistence

fn remove_outputs(c: &mut Client) {
    for o in ["VIRTUAL-1", "VIRTUAL-2"] {
        c.ok("headless.remove_output", json!({"name": o}));
    }
}

fn add_output(c: &mut Client, name: &str) {
    c.ok(
        "headless.add_output",
        json!({"name": name, "width": 320, "height": 180, "hz": 60}),
    );
}

/// The program's `transition.scheduled` with `parked: true`.
fn scheduled_parked(c: &Client) -> Vec<Value> {
    scheduled(c)
        .into_iter()
        .filter(|e| e["parked"] == json!(true))
        .collect()
}

#[test]
fn pause_freezes_the_rotation() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("pf", 2);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(&mut c, &items, json!({"mode": "timer", "interval_ms": 3000}));
    verb(&mut c, "play", json!({}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    let mut t = 0;
    while t < 1000 {
        c.step(20);
        t += 20;
    }
    c.ok("set", json!({"path": "player.paused", "value": true}));
    c.step(20);
    let r0 = c.get("prog:main.remaining_ms").as_f64().unwrap();
    let p0 = c.get("prog:main.played_ms").as_f64().unwrap();
    for _ in 0..250 {
        c.step(20);
    }
    t += 20 + 5000;
    close(c.get("prog:main.remaining_ms").as_f64().unwrap(), r0, 1.0, "remaining");
    close(c.get("prog:main.played_ms").as_f64().unwrap(), p0, 1.0, "played");
    c.ok("set", json!({"path": "player.paused", "value": false}));
    while currents(&c).len() < 2 {
        assert!(t < 12_000, "never switched");
        c.step(20);
        t += 20;
    }
    close(t as f64, 8000.0, 60.0, "the switch at 1000 + 5000 paused + 2000");
}

#[test]
fn vram_hold_freezes_the_rotation() {
    let file = std::env::temp_dir().join(format!(
        "liascape-program-vramhold-{}.json",
        std::process::id()
    ));
    write_vram(&file, 6000.0, &[]);
    let probe = format!("fake:{}", file.display());
    let Some(srv) = Serve::start_clock(
        &[
            ("LIASCAPE_PLAYER_VRAM_PROBE", &probe),
            ("LIASCAPE_PLAYER_VRAM_TIMING", "50,300,600,200,1000"),
        ],
        "real",
    ) else {
        return;
    };
    let mut c = srv.client();
    c.ok("set", json!({"path": "player.vram_low_mode", "value": "pause"}));
    let items = pngs("vh", 2);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(&mut c, &items, json!({"mode": "timer", "interval_ms": 2500}));
    verb(&mut c, "play", json!({}));
    wait_real(&mut c, Duration::from_secs(5), "the play", |c| {
        !c.named("program.current").is_empty()
    });
    write_vram(&file, 300.0, &[]);
    wait_real(&mut c, Duration::from_secs(5), "the hold", |c| {
        c.ok("state", json!({}))["graph"]["player"]["vram_low_active"] == json!(true)
    });
    let r0 = c.get("prog:main.remaining_ms").as_f64().unwrap();
    std::thread::sleep(Duration::from_secs(4));
    c.ok("state", json!({}));
    assert_eq!(c.named("program.current").len(), 1, "no switch while held");
    close(
        c.get("prog:main.remaining_ms").as_f64().unwrap(),
        r0,
        20.0,
        "the countdown stops",
    );
    write_vram(&file, 6000.0, &[]);
    wait_real(&mut c, Duration::from_secs(10), "the switch after the release", |c| {
        c.named("program.current").len() >= 2
    });
    let _ = std::fs::remove_file(&file);
}

/// `player.vram_low_mode` `switch`: the hold acts as `stop` until it held for `switch_after`
/// (1.5 s here), then a rotating program goes on to its next item that fits the free memory
/// (less the resume bar): the playing scene's 3600 MiB never comes back, an unmeasured scene is
/// guessed too big for 732 MiB, a picture fits. The hold lets go (`vram.released {reason:
/// switched}`) and the picture plays, said by `vram.switched` / `hello.vram_switch` until the
/// rotation moves on (`vram.switch_ended`). Low again with nothing that fits: the hold's still
/// stays (`stand_in: still`) until memory allows, then the picture plays on.
#[test]
fn low_vram_switch_goes_to_the_next_item_that_fits() {
    let file = std::env::temp_dir().join(format!(
        "liascape-program-vramswitch-{}.json",
        std::process::id()
    ));
    write_vram(&file, 6000.0, &[]);
    let probe = format!("fake:{}", file.display());
    let Some(srv) = Serve::start_clock(
        &[
            ("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", "1"),
            ("LIASCAPE_PLAYER_VRAM_PROBE", &probe),
            ("LIASCAPE_PLAYER_VRAM_TIMING", "50,300,600,200,1000,1500"),
        ],
        "real",
    ) else {
        return;
    };
    let mut c = srv.client();
    c.ok("set", json!({"path": "player.vram_low_mode", "value": "switch"}));
    let s1 = synth_scene("prog-vramswitch-1", [10, 200, 30]);
    let s2 = synth_scene("prog-vramswitch-2", [200, 10, 30]);
    let a = png("vs_a", [255, 0, 0]);
    let b = png("vs_b", [0, 0, 255]);
    scene_program(
        &mut c,
        &[(&s1, true), (&s2, true), (&a, false), (&b, false)],
        json!({"mode": "timer", "interval_ms": 60000}),
    );
    c.ok("subscribe", json!({"topics": ["vram."]}));
    c.ok("program.play", json!({"id": "prog:main"}));
    let mut pid = 0;
    wait_real(&mut c, Duration::from_secs(10), "the scene's worker", |c| {
        let w = c.ok("probe", json!({"name": "workers"}));
        pid = w["workers"][0]["pid"].as_u64().unwrap_or(0);
        pid != 0
    });
    let t = Instant::now();
    write_vram(&file, 300.0, &[(pid, 3600.0)]);
    wait_real(&mut c, Duration::from_secs(5), "the stop", |c| !c.named("vram.stopped").is_empty());
    write_vram(&file, 1500.0, &[]);
    wait_real(&mut c, Duration::from_secs(8), "the switch", |c| !c.named("vram.switched").is_empty());
    assert!(t.elapsed() >= Duration::from_millis(1700), "not before the hold held for switch_after");
    let sw = c.named("vram.switched")[0].clone();
    assert_eq!((&sw["from"], &sw["to"]), (&json!(s1), &json!(a)), "the scene too big, the picture next: {sw}");
    wait_real(&mut c, Duration::from_secs(5), "the picture current", |c| {
        c.named("program.current").iter().any(|e| e["reason"] == "low_vram" && e["path"] == json!(a))
    });
    wait_real(&mut c, Duration::from_secs(8), "the hold let go", |c| {
        c.named("vram.released").iter().any(|e| e["reason"] == "switched")
    });
    let h = c.ok("hello", json!({}));
    assert_eq!(h["vram_hold"], Value::Null, "{h}");
    assert_eq!((&h["vram_switch"]["from"], &h["vram_switch"]["to"]), (&json!(s1), &json!(a)), "{h}");
    // The rotation moves on: the note goes, with the low-VRAM rule (and so its sampler) off too.
    c.ok("set", json!({"path": "player.vram_low_mode", "value": "off"}));
    c.ok("program.next", json!({"id": "prog:main"}));
    wait_real(&mut c, Duration::from_secs(5), "the note to end", |c| {
        c.named("vram.switch_ended").iter().any(|e| e["reason"] == "moved_on")
    });
    assert_eq!(c.ok("hello", json!({}))["vram_switch"], Value::Null);
    c.ok("set", json!({"path": "player.vram_low_mode", "value": "switch"}));
    wait_real(&mut c, Duration::from_secs(5), "B current", |c| {
        c.named("program.current").iter().any(|e| e["path"] == json!(b))
    });
    // Low again, the compositor holding 400 MiB for B (so 800 free doesn't resume it), with nothing
    // that fits (800 free: 32 MiB above the resume bar): the still stays.
    let me = c.ok("hello", json!({}))["pid"].as_u64().unwrap();
    write_vram(&file, 300.0, &[(me, 400.0)]);
    wait_real(&mut c, Duration::from_secs(5), "the second stop", |c| c.named("vram.stopped").len() >= 2);
    write_vram(&file, 800.0, &[]);
    wait_real(&mut c, Duration::from_secs(8), "the still", |c| c.named("vram.switched").len() >= 2);
    let still = c.named("vram.switched")[1].clone();
    assert_eq!(still["to"], Value::Null, "{still}");
    assert_eq!((&still["stand_in"], &still["why"]), (&json!("still"), &json!("nothing_fits")), "{still}");
    assert_eq!(c.ok("hello", json!({}))["vram_hold"]["stand_in"], json!("still"));
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(prog(&mut c)["path"], json!(b), "the still is B's, no switch");
    write_vram(&file, 6000.0, &[]);
    wait_real(&mut c, Duration::from_secs(10), "the release", |c| {
        c.named("vram.released").iter().any(|e| e["reason"] == "free")
    });
    assert_eq!(prog(&mut c)["path"], json!(b), "B plays on");
    let _ = std::fs::remove_file(&file);
}

/// `switch` mode judges a scene never played by its package's estimate (`scene::vram_estimate`),
/// not the 1024 MiB guess: the same rotation as `low_vram_switch_goes_to_the_next_item_that_fits`,
/// its second scene now a light package, so that scene — not the picture after it — is what fits
/// in the 732 MiB there is.
#[test]
fn low_vram_switch_judges_an_unplayed_scene_by_its_estimate() {
    switch_by_estimate("vramswitch-est", None, "switch");
}

/// An estimate still being read when the switch is due (every read 2 s here, the first one the
/// played scene's, from the start; `switch_after` 1 s) is waited for, never judged by the guess
/// in its place: the switch is made once per hold.
#[test]
fn low_vram_switch_waits_for_an_estimate_being_read() {
    switch_by_estimate("vramswitch-slow", Some("2000"), "switch");
}

/// A hold that sat in `stop` mode past `switch_after` and the estimate's allowance, then turned
/// to `switch`, asks for its rotation's estimates only then: each still gets its allowance from
/// that ask (every read 4 s here), never the guess at once.
#[test]
fn low_vram_switch_turned_on_late_waits_for_its_estimates() {
    switch_by_estimate("vramswitch-late", Some("4000"), "stop");
}

fn switch_by_estimate(tag: &str, delay_ms: Option<&str>, first_mode: &str) {
    let file = std::env::temp_dir().join(format!(
        "liascape-program-{tag}-{}.json",
        std::process::id()
    ));
    write_vram(&file, 6000.0, &[]);
    let probe = format!("fake:{}", file.display());
    let mut env = vec![
        ("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", "1"),
        ("LIASCAPE_PLAYER_VRAM_PROBE", probe.as_str()),
        ("LIASCAPE_PLAYER_VRAM_TIMING", "50,300,600,200,1000,1500"),
    ];
    if let Some(ms) = delay_ms {
        env.push(("LIASCAPE_PLAYER_TEST_VRAM_ESTIMATE_MS", ms));
    }
    let Some(srv) = Serve::start_clock(&env, "real") else {
        return;
    };
    let mut c = srv.client();
    c.ok("set", json!({"path": "player.vram_low_mode", "value": first_mode}));
    let s1 = synth_scene(&format!("prog-{tag}-1"), [10, 200, 30]);
    let s2 = synth_scene(&format!("prog-{tag}-2"), [200, 10, 30]);
    let need = common::give_estimated_package(std::path::Path::new(&s2), (640, 360), &[(640, 360)]);
    assert!(need < 700.0, "the fixture is lighter than the guess: {need}");
    let a = png(&format!("{tag}_a"), [255, 0, 0]);
    let b = png(&format!("{tag}_b"), [0, 0, 255]);
    scene_program(
        &mut c,
        &[(&s1, true), (&s2, true), (&a, false), (&b, false)],
        json!({"mode": "timer", "interval_ms": 60000}),
    );
    c.ok("subscribe", json!({"topics": ["vram."]}));
    c.ok("program.play", json!({"id": "prog:main"}));
    let mut pid = 0;
    wait_real(&mut c, Duration::from_secs(10), "the scene's worker", |c| {
        let w = c.ok("probe", json!({"name": "workers"}));
        pid = w["workers"][0]["pid"].as_u64().unwrap_or(0);
        pid != 0
    });
    write_vram(&file, 300.0, &[(pid, 3600.0)]);
    wait_real(&mut c, Duration::from_secs(5), "the stop", |c| !c.named("vram.stopped").is_empty());
    write_vram(&file, 1500.0, &[]);
    if first_mode != "switch" {
        // past `switch_after` (1 s) and the estimate's allowance (5 s) since the hold began
        std::thread::sleep(Duration::from_millis(6500));
        assert!(c.named("vram.switched").is_empty(), "{first_mode} mode never switches");
        c.ok("set", json!({"path": "player.vram_low_mode", "value": "switch"}));
    }
    wait_real(&mut c, Duration::from_secs(12), "the switch", |c| !c.named("vram.switched").is_empty());
    let sw = c.named("vram.switched")[0].clone();
    assert_eq!((&sw["from"], &sw["to"]), (&json!(s1), &json!(s2)), "the light scene fits: {sw}");
    assert!(sw["room_mib"].as_f64().unwrap() >= need, "{sw}");
    wait_real(&mut c, Duration::from_secs(5), "the light scene current", |c| {
        c.named("program.current").iter().any(|e| e["reason"] == "low_vram" && e["path"] == json!(s2))
    });
    let _ = std::fs::remove_file(&file);
}

/// A real-clock server whose VRAM sampler reads a fake file (`switch_after` 1 s), `switch` mode on,
/// a program `prog:main` of [heavy scene, unmeasured scene, picture, picture] with `props`, played
/// from the heavy scene, which is then held by low VRAM (its worker at 3600 MiB) and freed (1500
/// free): returns the server, client, the fake file and the items once `switch` mode moved on.
fn switched_rig(tag: &str, props: Value) -> Option<(Serve, Client, PathBuf, Vec<String>)> {
    let file = std::env::temp_dir().join(format!("liascape-program-{tag}-{}.json", std::process::id()));
    write_vram(&file, 6000.0, &[]);
    let probe = format!("fake:{}", file.display());
    let srv = Serve::start_clock(
        &[
            ("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES", "1"),
            ("LIASCAPE_PLAYER_VRAM_PROBE", &probe),
            ("LIASCAPE_PLAYER_VRAM_TIMING", "50,300,600,200,1000,1000"),
            // the prewarm settles in 100 ms (`prewarm_waits_out_a_low_vram_switch`)
            ("LIASCAPE_PLAYER_PREWARM_TIMING", "100,20000"),
        ],
        "real",
    )?;
    let mut c = srv.client();
    c.ok("set", json!({"path": "player.vram_low_mode", "value": "switch"}));
    let items = vec![
        synth_scene(&format!("prog-{tag}-1"), [10, 200, 30]),
        synth_scene(&format!("prog-{tag}-2"), [200, 10, 30]),
        png(&format!("{tag}_a"), [255, 0, 0]),
        png(&format!("{tag}_b"), [0, 0, 255]),
    ];
    scene_program(
        &mut c,
        &[(&items[0], true), (&items[1], true), (&items[2], false), (&items[3], false)],
        props,
    );
    c.ok("subscribe", json!({"topics": ["vram."]}));
    c.ok("program.play", json!({"id": "prog:main", "from": "index", "index": 0}));
    let mut pid = 0;
    wait_real(&mut c, Duration::from_secs(10), "the scene's worker", |c| {
        let w = c.ok("probe", json!({"name": "workers"}));
        pid = w["workers"][0]["pid"].as_u64().unwrap_or(0);
        pid != 0
    });
    assert_eq!(prog(&mut c)["path"], json!(items[0]), "starts on the heavy scene");
    write_vram(&file, 300.0, &[(pid, 3600.0)]);
    wait_real(&mut c, Duration::from_secs(5), "the stop", |c| !c.named("vram.stopped").is_empty());
    write_vram(&file, 1500.0, &[]);
    wait_real(&mut c, Duration::from_secs(8), "the switch", |c| !c.named("vram.switched").is_empty());
    wait_real(&mut c, Duration::from_secs(8), "the hold let go", |c| {
        c.named("vram.released").iter().any(|e| e["reason"] == "switched")
    });
    Some((srv, c, file, items))
}

/// The prewarm (`worker::prewarm`) never builds while `switch` mode's lighter item plays in a
/// held scene's place (`hello.vram_switch`), even with memory free again (`why: low VRAM
/// switch`); once the rotation moves on and the note ends, it builds.
#[test]
fn prewarm_waits_out_a_low_vram_switch() {
    let Some((_srv, mut c, file, _items)) =
        switched_rig("pwswitch", json!({"mode": "timer", "interval_ms": 60000}))
    else {
        return;
    };
    c.ok("subscribe", json!({"topics": ["worker.prewarm"]}));
    assert!(!c.ok("hello", json!({}))["vram_switch"].is_null(), "the switch's note is on");
    write_vram(&file, 6000.0, &[]);
    let d = synth_scene("prog-pwswitch-d", [90, 90, 200]);
    assert_eq!(c.ok("scene.prewarm", json!({"path": d}))["queued"], json!(true));
    // subscribed only now: every start seen is one during the switch (the rotation's own scenes
    // are queued too, the 100 ms settle long past)
    for _ in 0..30 {
        std::thread::sleep(Duration::from_millis(50));
        c.ok("state", json!({}));
    }
    let started = c.named("worker.prewarm_started");
    assert!(started.is_empty(), "built during the switch: {started:?}");
    let pw = c.ok("probe", json!({"name": "workers"}))["prewarm"].clone();
    assert_eq!(pw["why"], json!("low VRAM switch"), "{pw}");
    c.ok("program.next", json!({"id": "prog:main"}));
    wait_real(&mut c, Duration::from_secs(5), "the note to end", |c| {
        !c.named("vram.switch_ended").is_empty()
    });
    wait_real(&mut c, Duration::from_secs(10), "the prewarm once the switch ended", |c| {
        c.named("worker.prewarm_done").iter().any(|e| e["path"] == json!(d))
    });
    let _ = std::fs::remove_file(&file);
}

/// `switch` mode's note ends once something that isn't the rotation's plays (the program goes
/// idle, its cursor still on the lighter item).
#[test]
fn low_vram_switch_note_ends_when_something_else_plays() {
    let Some((_srv, mut c, file, _items)) = switched_rig("vramswitch3", json!({"mode": "timer", "interval_ms": 60000})) else {
        return;
    };
    let to = c.named("vram.switched")[0]["to"].clone();
    wait_real(&mut c, Duration::from_secs(5), "the picture current", |c| {
        c.named("program.current").iter().any(|e| e["reason"] == "low_vram" && e["path"] == to)
    });
    let other = png("vramswitch3_other", [0, 255, 0]);
    c.ok("transition", json!({"outputs": "out:*", "to": {"path": other}, "effect_id": null}));
    wait_real(&mut c, Duration::from_secs(5), "the note to end", |c| {
        c.named("vram.switch_ended").iter().any(|e| e["reason"] == "moved_on")
    });
    assert_eq!(c.ok("hello", json!({}))["vram_switch"], Value::Null);
    let _ = std::fs::remove_file(&file);
}

/// `switch` mode × a shuffled rotation that advances on end, and a user's previous: the
/// switch takes the shuffled order's next item that fits (a picture, never the unmeasured
/// scene) and supersedes the armed end switch; the user's `previous` back to the heavy scene
/// is theirs to make (it plays: memory is free again) and ends the note.
#[test]
fn low_vram_switch_composes_with_shuffle_and_previous() {
    let Some((_srv, mut c, file, items)) =
        switched_rig("vramswitch2", json!({"mode": "on_end", "interval_ms": 60000, "order": "shuffle"}))
    else {
        return;
    };
    let (s1, a, b) = (&items[0], &items[2], &items[3]);
    let sw = c.named("vram.switched")[0].clone();
    assert!(sw["to"] == json!(a) || sw["to"] == json!(b), "a picture, never the unmeasured scene: {sw}");
    let to = sw["to"].clone();
    wait_real(&mut c, Duration::from_secs(5), "the picture current", |c| {
        c.named("program.current").iter().any(|e| e["reason"] == "low_vram" && e["path"] == to)
    });
    write_vram(&file, 6000.0, &[]);
    c.ok("program.prev", json!({"id": "prog:main"}));
    wait_real(&mut c, Duration::from_secs(5), "the note to end", |c| {
        c.named("vram.switch_ended").iter().any(|e| e["reason"] == "moved_on")
    });
    wait_real(&mut c, Duration::from_secs(10), "the scene back", |c| {
        c.named("program.current").iter().any(|e| e["reason"] == "prev" && e["path"] == json!(s1))
    });
    let _ = std::fs::remove_file(&file);
}

/// The cover hold freezes a rotation like a pause — no switch while held, the
/// countdown and play time stand still, and the switch comes at the remaining time after the
/// release (stepped; the fake source is `headless.cover`).
#[test]
fn cover_hold_freezes_a_program() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok("set", json!({"path": "player.pause_when_covered", "value": "maximized"}));
    let items = pngs("cv", 2);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(&mut c, &items, json!({"mode": "timer", "interval_ms": 3000}));
    verb(&mut c, "play", json!({}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    let mut t = 0;
    while t < 1000 {
        c.step(20);
        t += 20;
    }
    c.ok("headless.cover", json!({"output": "*", "state": "fullscreen"}));
    // The hold engages after COVER_ENGAGE_MS; the rotation runs on meanwhile.
    while c.get("player.cover_hold_active") != json!(true) {
        assert!(t < 2000, "the hold never engaged");
        c.step(20);
        t += 20;
    }
    let r0 = c.get("prog:main.remaining_ms").as_f64().unwrap();
    let p0 = c.get("prog:main.played_ms").as_f64().unwrap();
    close(r0, 3000.0 - t as f64, 60.0, "remaining at the engage");
    for _ in 0..250 {
        c.step(20);
    }
    assert_eq!(currents(&c).len(), 1, "no switch while held");
    close(c.get("prog:main.remaining_ms").as_f64().unwrap(), r0, 1.0, "remaining");
    close(c.get("prog:main.played_ms").as_f64().unwrap(), p0, 1.0, "played");
    c.ok("headless.cover", json!({"output": "*", "state": "none"}));
    let held_until = t + 5000;
    t = held_until;
    while currents(&c).len() < 2 {
        assert!(t < 12_000, "never switched");
        c.step(20);
        t += 20;
    }
    close(t as f64, held_until as f64 + r0, 60.0, "the switch at the remaining time after the release");
}

#[test]
fn parked_keeps_rotating_invisibly_by_default() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("pk", 3);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(&mut c, &items, json!({"mode": "timer", "interval_ms": 3000}));
    verb(&mut c, "play", json!({}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    step_for(&mut c, 20, 500);
    remove_outputs(&mut c);
    c.step(20);
    assert_eq!(prog(&mut c)["phase"], "parked");
    // 10 s parked: a switch every 3000 of play time, one each, each replacing the parked one
    let mut t = 20;
    while t < 10_000 {
        c.step(20);
        t += 20;
    }
    let sp = scheduled_parked(&c);
    assert_eq!(sp.len(), 3, "one per interval: {sp:?}");
    for w in sp.windows(2) {
        close(ms_of(&w[1]) - ms_of(&w[0]), 3000.0, 21.0, "the interval");
    }
    let last = currents(&c).last().unwrap()["path"].clone();
    add_output(&mut c, "VIRTUAL-1");
    c.step(20);
    let src = c.ok("state", json!({}))["graph"]["lay:VIRTUAL-1:main"]["content"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(c.get(&format!("{src}.path")), last, "the LAST target shown");
    let n = currents(&c).len();
    step_until(&mut c, 20, 4000, "the rotation goes on", n_currents(n + 1));
}

#[test]
fn parked_on_end_video_waits_for_an_output() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("pe_a", 2.0), clip("pe_b", 2.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(&mut c, &items, json!({"mode": "on_end", "interval_ms": 0}));
    verb(&mut c, "play", json!({}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    // the end switch armed before the outputs go is handed off by the runtime's removal (its
    // B becomes the parked wallpaper) and the program commits it
    remove_outputs(&mut c);
    c.step(16);
    c.step(16);
    let (n, k) = (scheduled(&c).len(), currents(&c).len());
    assert_eq!(prog(&mut c)["phase"], "parked");
    step_for(&mut c, 50, 8000);
    assert_eq!(scheduled(&c).len(), n, "a parked A never ends: nothing requested");
    assert_eq!(currents(&c).len(), k);
    add_output(&mut c, "VIRTUAL-1");
    step_until(&mut c, 16, 6000, "the end switch once shown", n_currents(k + 1));
    assert_eq!(currents(&c)[k]["reason"], "end");
    assert_eq!(scheduled(&c)[n]["align"], "end");
}

#[test]
fn parked_hold_mode_holds_and_resumes() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("ph", 3);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(
        &mut c,
        &items,
        json!({"mode": "timer", "interval_ms": 3000, "while_parked": "hold"}),
    );
    verb(&mut c, "play", json!({}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    step_for(&mut c, 20, 1000);
    remove_outputs(&mut c);
    c.step(20);
    let p0 = prog(&mut c);
    assert_eq!(p0["phase"], "parked");
    step_for(&mut c, 50, 10_000);
    let p1 = prog(&mut c);
    assert_eq!(scheduled(&c).len(), 1, "nothing while held parked");
    assert_eq!(p1["played_ms"], p0["played_ms"]);
    assert_eq!(p1["remaining_ms"], p0["remaining_ms"]);
    add_output(&mut c, "VIRTUAL-1");
    c.step(20);
    let p2 = prog(&mut c);
    assert_eq!(p2["path"], json!(items[0]), "the same item");
    let mut t = 20u64;
    while currents(&c).len() < 2 {
        assert!(t < 4000, "never switched");
        c.step(20);
        t += 20;
    }
    let rem = p0["remaining_ms"].as_f64().unwrap();
    close(t as f64, rem, 45.0, "the switch at the remaining time");
}

#[test]
fn parked_mode_is_live() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("pl", 2);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(&mut c, &items, json!({"mode": "timer", "interval_ms": 30_000}));
    verb(&mut c, "play", json!({}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    remove_outputs(&mut c);
    c.step(20);
    let r = |c: &mut Client| c.get("prog:main.remaining_ms").as_f64().unwrap();
    let r0 = r(&mut c);
    step_for(&mut c, 20, 1000);
    let r1 = r(&mut c);
    assert!(r1 < r0 - 900.0, "rotate counts while parked: {r0} → {r1}");
    c.ok("set", json!({"path": "prog:main.while_parked", "value": "hold"}));
    step_for(&mut c, 20, 1000);
    let r2 = r(&mut c);
    assert!((r2 - r1).abs() <= 21.0, "hold stops it at once: {r1} → {r2}");
    c.ok("set", json!({"path": "prog:main.while_parked", "value": "rotate"}));
    step_for(&mut c, 20, 1000);
    assert!(r(&mut c) < r2 - 900.0, "rotate again");
}

#[test]
fn hotplug_mid_program_switch_adopts() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("hp", 3);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(
        &mut c,
        &items,
        json!({"mode": "timer", "interval_ms": 2000, "transition": fade(1000)}),
    );
    verb(&mut c, "play", json!({}));
    step_until(&mut c, 16, 6000, "the timer switch", n_currents(2));
    c.step(100);
    add_output(&mut c, "VIRTUAL-3");
    step_until(&mut c, 16, 3000, "the handoff", |evs| {
        evs.iter().filter(|e| e["event"] == "transition.handoff").count() >= 2
    });
    assert!(
        !c.named("transition.output_adopted").is_empty(),
        "the new output adopted"
    );
    step_until(&mut c, 16, 4000, "the rotation goes on", n_currents(3));
    assert_eq!(currents(&c)[2]["path"], json!(items[2]));
    assert!(c.named("transition.failed").is_empty());
}

/// `<state>` of a `Serve`.
fn state_of(srv: &Serve) -> PathBuf {
    srv.path("state/liascape/liascape-player")
}

fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(p).ok()?).ok()
}

/// Poll `file` (real time) until `pred` holds over it.
fn wait_file(file: &Path, what: &str, pred: impl Fn(&Value) -> bool) -> Value {
    let t = Instant::now();
    loop {
        if let Some(v) = read_json(file)
            && pred(&v)
        {
            return v;
        }
        assert!(
            t.elapsed() < Duration::from_secs(20),
            "{what}: {:?}",
            read_json(file)
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn stop_destroys_the_program() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("sd", 2);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(&mut c, &items, json!({"mode": "timer", "interval_ms": 3000}));
    verb(&mut c, "play", json!({}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    let st = state_of(&srv);
    wait_file(&st.join("program.json"), "program.json has it", |v| {
        v["programs"].as_array().is_some_and(|p| p.len() == 1)
    });
    wait_file(&st.join("snapshot.json"), "the snapshot has it", |v| {
        v["programs"].as_array().is_some_and(|p| p.len() == 1)
    });
    c.ok("stop", json!({}));
    assert_eq!(c.ok("state", json!({}))["programs"], json!([]));
    assert!(c.ok("state", json!({}))["graph"].get("prog:main").is_none());
    c.step(16);
    wait_file(&st.join("program.json"), "program.json empty", |v| {
        v["programs"] == json!([])
    });
    wait_file(&st.join("snapshot.json"), "no program in the snapshot", |v| {
        v.get("programs").is_none_or(|p| p == &json!([]))
    });
    step_for(&mut c, 50, 5000);
    assert!(scheduled(&c).len() == 1, "no rotation after stop");
}

#[test]
fn program_json_written_only_on_config_change() {
    let Some(srv) = Serve::start_clock(&[], "real") else {
        return;
    };
    let mut c = srv.client();
    let items = [clip("pj_a", 10.0), clip("pj_b", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(&mut c, &items, json!({"mode": "timer", "interval_ms": 0}));
    verb(&mut c, "play", json!({}));
    let file = state_of(&srv).join("program.json");
    wait_file(&file, "program.json", |v| {
        v["programs"].as_array().is_some_and(|p| p.len() == 1)
    });
    std::thread::sleep(Duration::from_millis(600));
    let m0 = std::fs::metadata(&file).unwrap().modified().unwrap();
    let w0 = c.ok("probe", json!({"name": "snapshot"}))["writes"]
        .as_u64()
        .unwrap();
    std::thread::sleep(Duration::from_secs(10));
    let w1 = c.ok("probe", json!({"name": "snapshot"}))["writes"]
        .as_u64()
        .unwrap();
    // ≥ 2 refreshes in 10 s (every 2 s → 5 when quiet; each write is fsync'ed, so a disk busy
    // with other writers stretches the cadence — 2 → 4 under a loaded suite).
    assert!(w1 >= w0 + 2, "the snapshot refreshes while a video plays: {w0} → {w1}");
    assert_eq!(
        std::fs::metadata(&file).unwrap().modified().unwrap(),
        m0,
        "program.json untouched by playback"
    );
    c.ok("set", json!({"path": "prog:main.order", "value": "shuffle"}));
    let v = wait_file(&file, "the new order", |v| {
        v["programs"][0]["props"]["order"] == "shuffle"
    });
    std::thread::sleep(Duration::from_millis(1500));
    let m1 = std::fs::metadata(&file).unwrap().modified().unwrap();
    assert_ne!(m1, m0);
    assert_eq!(read_json(&file).unwrap()["rev"], v["rev"], "written once");
}

// ---------------------------------------------------------------- playlist start

/// `prog:main` with `key` and `start_mode`, items as given (no play yet).
fn keyed(c: &mut Client, key: &str, mode: &str, items: &[&str], props: Value) {
    let mut p = json!({"key": key, "start_mode": mode});
    for (k, v) in props.as_object().unwrap() {
        p[k] = v.clone();
    }
    program(c, items, p);
}

/// Set the program's key + items (the backend switching to another playlist).
fn switch_to(c: &mut Client, key: &str, items: &[&str]) {
    let it: Vec<Value> = items.iter().map(|p| json!({"path": p})).collect();
    c.ok("set", json!({"path": "prog:main.key", "value": key}));
    c.ok("set", json!({"path": "prog:main.items", "value": it}));
}

/// The shown source's `time_pos` on VIRTUAL-1.
fn shown_time(c: &mut Client) -> f64 {
    c.get("cur:VIRTUAL-1.time_pos").as_f64().unwrap_or(0.0)
}

#[test]
fn session_start_resume_is_exact() {
    let Some(mut srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("ssr_a", 10.0), clip("ssr_b", 10.0), clip("ssr_c", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    keyed(&mut c, "name:A", "resume", &items, json!({"mode": "timer", "interval_ms": 60_000}));
    verb(&mut c, "play", json!({"index": 1}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    step_for(&mut c, 50, 3000);
    let played = c.get("prog:main.played_ms").as_f64().unwrap();
    let tp = shown_time(&mut c);
    c.ok("quit", json!({}));
    drop(c);
    srv.respawn(&["--restore", "--session-start"]);
    let mut c = srv.client();
    c.step(16);
    let p = prog(&mut c);
    assert_eq!(p["path"], json!(items[1]), "{p}");
    assert!((p["played_ms"].as_f64().unwrap() - played).abs() <= 100.0, "{p}");
    let t2 = shown_time(&mut c);
    assert!((t2 - tp).abs() <= 2.0, "time_pos {tp} → {t2}");
    let cur = c.ok("logs", json!({"kind_prefix": "program.current"}))["events"].clone();
    assert!(
        cur.as_array().unwrap().iter().any(|e| e["resumed"] == json!(true)),
        "{cur}"
    );
}

#[test]
fn session_start_start_over_never_shows_the_old_item() {
    let Some(mut srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("sso_a", 10.0), clip("sso_b", 10.0), clip("sso_c", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    keyed(&mut c, "name:A", "start_over", &items, json!({"mode": "timer", "interval_ms": 60_000}));
    verb(&mut c, "play", json!({"index": 2}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    step_for(&mut c, 50, 2000);
    c.ok("quit", json!({}));
    drop(c);
    srv.respawn(&["--restore", "--session-start"]);
    let mut c = srv.client();
    let mut shown = false;
    for _ in 0..200 {
        let st = c.ok("state", json!({}));
        let content = st["graph"]["lay:VIRTUAL-1:main"]["content"].as_str().unwrap_or("");
        if !content.is_empty() {
            assert_eq!(st["graph"][content]["path"], json!(items[0]), "{st}");
            shown = true;
            break;
        }
        c.step(16);
    }
    assert!(shown, "item 1 shown");
    let opened = c.ok("logs", json!({"kind_prefix": "source."}))["events"].clone();
    assert!(
        opened
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e["path"] != json!(items[2])),
        "the saved item is never created: {opened}"
    );
    let p = prog(&mut c);
    assert_eq!(p["path"], json!(items[0]));
    assert!(p["played_ms"].as_f64().unwrap() < 500.0, "{p}");
}

/// A screen asleep as the last session ended and as this one starts: once it wakes, the item it had doesn't
/// come back either, its group's playlist or one on every output.
#[test]
fn session_start_start_over_never_shows_a_gone_screens_old_item() {
    for outputs in ["outs:s3", "out:*"] {
        let Some(mut srv) = Serve::start() else { return };
        let mut c = srv.client();
        let items = [clip("sso_a", 10.0), clip("sso_b", 10.0), clip("sso_c", 10.0)];
        let items: Vec<&str> = items.iter().map(String::as_str).collect();
        add_output(&mut c, "VIRTUAL-3");
        group(&mut c, "VIRTUAL-3", "s3");
        let props = json!({"mode": "timer", "interval_ms": 60_000, "outputs": outputs});
        keyed(&mut c, "name:A", "start_over", &items, props);
        verb(&mut c, "play", json!({"index": 2}));
        step_until(&mut c, 16, 2000, "the play", n_currents(1));
        step_for(&mut c, 50, 500);
        c.ok("headless.remove_output", json!({"name": "VIRTUAL-3"}));
        step_for(&mut c, 50, 200);
        c.ok("quit", json!({}));
        drop(c);
        srv.respawn(&["--restore", "--session-start"]);
        let mut c = srv.client();
        step_for(&mut c, 50, 500);
        add_output(&mut c, "VIRTUAL-3");
        let mut last = Value::Null;
        for _ in 0..100 {
            let st = c.ok("state", json!({}));
            let content = st["graph"]["lay:VIRTUAL-3:main"]["content"].as_str().unwrap_or("");
            last = st["graph"][content]["path"].clone();
            assert_ne!(last, json!(items[2]), "{outputs}: {st}");
            c.step(16);
        }
        // not blank either: one of the others, the first one where other screens play them already
        let others = if outputs == "out:*" { &items[..1] } else { &items[..2] };
        assert!(others.iter().any(|i| last == json!(i)), "{outputs}: {last}");
    }
}

/// A session start whose screen isn't there yet, others are: its playlist waits for it, however long, and then starts
/// with its first item for a full interval. Waiting is no failed item; a first item that can't play still is one.
#[test]
fn session_start_start_over_waits_for_its_missing_screen() {
    for (mode, first_plays) in [("timer", true), ("on_end", true), ("timer", false)] {
        let Some(mut srv) = Serve::start() else { return };
        let mut c = srv.client();
        let items = [clip("ssw_a", 10.0), clip("ssw_b", 10.0), clip("ssw_c", 10.0)];
        let first = if first_plays { items[0].as_str() } else { "/nonexistent/liascape-a.mp4" };
        let list = [first, &items[1], &items[2]];
        add_output(&mut c, "VIRTUAL-3");
        group(&mut c, "VIRTUAL-3", "s3");
        keyed(&mut c, "name:A", "start_over", &list, json!({"mode": mode, "interval_ms": 60_000, "outputs": "outs:s3"}));
        verb(&mut c, "play", json!({"index": 2}));
        step_until(&mut c, 16, 2000, "the play", n_currents(1));
        step_for(&mut c, 50, 500);
        c.ok("quit", json!({}));
        drop(c);
        srv.respawn(&["--restore", "--session-start"]);
        let mut c = srv.client();
        let failed = |c: &mut Client| {
            let evs = c.ok("logs", json!({"kind_prefix": "program.failed"}))["events"].clone();
            evs.as_array().unwrap().len()
        };
        step_for(&mut c, 50, 5000);
        let waited = (failed(&mut c), prog(&mut c)["phase"].clone());
        c.ok("subscribe", json!({"topics": ["program.", "transition."]}));
        add_output(&mut c, "VIRTUAL-3");
        let want = if first_plays { first } else { &items[1] };
        for _ in 0..200 {
            c.step(16);
            if prog(&mut c)["phase"] != "parked" && prog(&mut c)["path"] == want && !currents(&c).is_empty() {
                break;
            }
        }
        step_for(&mut c, 50, 2000);
        let came: Vec<Value> = currents(&c).iter().map(|e| e["path"].clone()).collect();
        assert_eq!(came, [json!(want)], "{mode}, the first one plays: {first_plays}");
        assert_eq!(waited, (0, json!("parked")), "{mode}: while it waited");
        assert_eq!(failed(&mut c), usize::from(!first_plays), "{mode}");
        let p = prog(&mut c);
        if mode == "timer" {
            let left = p["remaining_ms"].as_f64().unwrap();
            assert!((50_000.0..60_000.0).contains(&left), "a full interval from there: {p}");
        }
    }
}

/// A Play on a screen that isn't there: its item, once the screen is.
#[test]
fn a_play_on_a_missing_screen_waits_for_it() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("ssw_a", 10.0), clip("ssw_b", 10.0), clip("ssw_c", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    add_output(&mut c, "VIRTUAL-3");
    group(&mut c, "VIRTUAL-3", "s3");
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-3"}));
    program(&mut c, &items, json!({"mode": "timer", "interval_ms": 60_000, "outputs": "outs:s3"}));
    verb(&mut c, "play", json!({"index": 1}));
    step_for(&mut c, 50, 3000);
    add_output(&mut c, "VIRTUAL-3");
    step_until(&mut c, 16, 3000, "the item", n_currents(1));
    step_for(&mut c, 50, 2000);
    let came: Vec<Value> = currents(&c).iter().map(|e| e["path"].clone()).collect();
    assert_eq!(came, [json!(items[1])]);
    assert_eq!(c.named("program.failed"), Vec::<Value>::new());
}

/// A start over's fresh shuffle is new each boot — the program's random sequence goes on
/// from the snapshot instead of replaying from its `seed` in every new process.
#[test]
fn session_start_start_over_shuffles_anew_each_boot() {
    let Some(mut srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("ssn", 8);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    keyed(&mut c, "name:A", "start_over", &items,
          json!({"mode": "timer", "interval_ms": 60_000, "order": "shuffle", "seed": 42}));
    verb(&mut c, "play", json!({}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    let mut orders = vec![prog(&mut c)["order"].clone()];
    for _ in 0..2 {
        // the rotation moves on before the shutdown (the boot's "avoid the last item" then
        // doesn't change the shuffle)
        verb(&mut c, "next", json!({}));
        step_for(&mut c, 50, 500);
        c.ok("quit", json!({}));
        drop(c);
        srv.respawn(&["--restore", "--session-start"]);
        c = srv.client();
        step_for(&mut c, 16, 300);
        orders.push(prog(&mut c)["order"].clone());
    }
    assert_ne!(orders[1], orders[2], "two boots shuffled alike: {orders:?}");
}

#[test]
fn play_same_key_resume_keeps_playing() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("sk", 3);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    keyed(&mut c, "name:A", "resume", &items, json!({"mode": "timer", "interval_ms": 60_000}));
    verb(&mut c, "play", json!({"index": 1}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    step_for(&mut c, 50, 1000);
    c.ok("set", json!({"path": "player.paused", "value": true}));
    let n = scheduled(&c).len();
    let r = verb(&mut c, "play", json!({"from": "resume"}));
    assert_eq!(r["corr"], Value::Null, "{r}");
    assert_eq!(r["resumed"], json!(true), "{r}");
    step_for(&mut c, 50, 500);
    assert_eq!(scheduled(&c).len(), n, "nothing switched");
    assert_eq!(c.get("player.paused"), json!(true), "the backend lifts a pause (I1)");
    assert_eq!(prog(&mut c)["path"], json!(items[1]));
}

#[test]
fn play_same_key_start_over_restarts() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("so", 3);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    keyed(&mut c, "name:A", "start_over", &items, json!({"mode": "timer", "interval_ms": 60_000}));
    verb(&mut c, "play", json!({"index": 1}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    step_for(&mut c, 50, 1000);
    let r = verb(&mut c, "play", json!({"from": "start"}));
    assert_eq!(r["path"], json!(items[0]), "{r}");
    step_until(&mut c, 16, 2000, "the restart", n_currents(2));
    assert_eq!(currents(&c)[1]["resumed"], json!(false));
}

#[test]
fn play_after_stop_resumes_its_point() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("as_a", 10.0), clip("as_b", 10.0), clip("as_c", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    keyed(&mut c, "name:A", "resume", &items, json!({"mode": "timer", "interval_ms": 60_000}));
    verb(&mut c, "play", json!({"index": 2}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    step_for(&mut c, 50, 3000);
    let tp = shown_time(&mut c);
    let played = c.get("prog:main.played_ms").as_f64().unwrap();
    c.ok("stop", json!({}));
    c.step(16);
    c.events.clear();
    keyed(&mut c, "name:A", "resume", &items, json!({"mode": "timer", "interval_ms": 60_000}));
    let r = verb(&mut c, "play", json!({"from": "resume"}));
    assert_eq!(r["path"], json!(items[2]), "{r}");
    step_until(&mut c, 16, 3000, "the resume", n_currents(1));
    let cur = &currents(&c)[0];
    assert_eq!(cur["resumed"], json!(true), "{cur}");
    step_for(&mut c, 16, 300);
    let t2 = shown_time(&mut c);
    assert!((t2 - tp).abs() <= 1.0, "at its time: {tp} → {t2}");
    assert!(c.get("prog:main.played_ms").as_f64().unwrap() >= played);
}

/// A resume point carries the countdown of the settings it was saved under. Played
/// again under other ones (the UI matrix's next cell loads the bar playlist with a 600 s timer
/// after one that ran it under "switch when video ends" with minimum 0, or an 8 s timer), its
/// remaining must be re-timed to the current interval — never the stale 0 (a switch at the
/// first tick, ~357 ms under load) or a few seconds left of an old short interval.
#[test]
fn resume_retimes_a_countdown_saved_under_other_settings() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("rt", 3);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    let timer600 = json!({"mode": "timer", "interval_ms": 600_000});
    let run = |c: &mut Client, saved_under: Value, play_ms: u64, want: f64, what: &str| {
        keyed(c, "bar", "resume", &items, saved_under);
        verb(c, "play", json!({"index": 1}));
        step_until(c, 16, 2000, "the play", n_currents(1));
        step_for(c, 50, play_ms);
        c.ok("stop", json!({}));
        c.step(16);
        c.events.clear();
        keyed(c, "bar", "resume", &items, timer600.clone());
        let r = verb(c, "play", json!({"from": "resume"}));
        assert_eq!(r["path"], json!(items[1]), "{what}: {r}");
        step_until(c, 16, 3000, "the resume", n_currents(1));
        assert_eq!(currents(c)[0]["resumed"], json!(true), "{what}");
        step_for(c, 50, 2000);
        let p = prog(c);
        assert_eq!(currents(c).len(), 1, "{what}: switched after the resume: {:?}", currents(c));
        let rem = p["remaining_ms"].as_f64().unwrap();
        assert!((rem - want).abs() <= 400.0, "{what}: remaining {rem}, want ≈ {want}: {p}");
        c.ok("stop", json!({}));
        c.step(16);
        c.events.clear();
    };
    // saved under "switch when video ends", minimum 0: no countdown ran → a full interval
    run(&mut c, json!({"mode": "on_end", "interval_ms": 0}), 1000, 598_000.0, "on_end");
    // saved under an 8 s timer 6 s in: the 6 s elapsed are kept (`retime_remaining`)
    run(&mut c, json!({"mode": "timer", "interval_ms": 8000}), 6000, 592_000.0, "timer 8 s");
}

#[test]
fn switching_playlists_and_back_resumes_each() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let a = [clip("sw_a1", 10.0), clip("sw_a2", 10.0), clip("sw_a3", 10.0)];
    let a: Vec<&str> = a.iter().map(String::as_str).collect();
    let b = [clip("sw_b1", 10.0), clip("sw_b2", 10.0)];
    let b: Vec<&str> = b.iter().map(String::as_str).collect();
    keyed(&mut c, "name:A", "resume", &a, json!({"mode": "timer", "interval_ms": 60_000}));
    verb(&mut c, "play", json!({"index": 2}));
    step_until(&mut c, 16, 2000, "A's 3rd", n_currents(1));
    step_for(&mut c, 50, 2000);
    let ta = shown_time(&mut c);
    switch_to(&mut c, "name:B", &b);
    verb(&mut c, "play", json!({"from": "index", "index": 1}));
    step_until(&mut c, 16, 2000, "B", n_currents(2));
    step_for(&mut c, 50, 1500);
    let tb = shown_time(&mut c);
    switch_to(&mut c, "name:A", &a);
    let r = verb(&mut c, "play", json!({"from": "resume"}));
    assert_eq!(r["path"], json!(a[2]), "A's point: {r}");
    step_until(&mut c, 16, 2000, "A again", n_currents(3));
    step_for(&mut c, 16, 200);
    assert!((shown_time(&mut c) - ta).abs() <= 1.0, "A at its time");
    switch_to(&mut c, "name:B", &b);
    let r = verb(&mut c, "play", json!({"from": "resume"}));
    assert_eq!(r["path"], json!(b[1]), "B's point: {r}");
    step_until(&mut c, 16, 2000, "B again", n_currents(4));
    step_for(&mut c, 16, 200);
    assert!((shown_time(&mut c) - tb).abs() <= 1.0, "B at its time");
}

#[test]
fn resume_after_edit_reanchors() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("re", 4);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    keyed(&mut c, "name:A", "resume", &items, json!({"mode": "timer", "interval_ms": 60_000}));
    verb(&mut c, "play", json!({"index": 2}));
    step_until(&mut c, 16, 2000, "c", n_currents(1));
    switch_to(&mut c, "name:B", &items[..1]);
    verb(&mut c, "play", json!({}));
    step_until(&mut c, 16, 2000, "B", n_currents(2));
    // A's items now without c
    switch_to(&mut c, "name:A", &[items[0], items[1], items[3]]);
    let r = verb(&mut c, "play", json!({"from": "resume"}));
    assert_eq!(r["path"], json!(items[3]), "the item after c's old place: {r}");
    step_until(&mut c, 16, 2000, "A", n_currents(3));
    assert_eq!(currents(&c)[2]["resumed"], json!(false));
    assert!(c.get("prog:main.played_ms").as_f64().unwrap() < 100.0);
}

#[test]
fn resume_without_point_starts_over() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("wp", 3);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    keyed(&mut c, "name:new", "resume", &items, json!({"mode": "timer", "interval_ms": 60_000}));
    let r = verb(&mut c, "play", json!({"from": "resume"}));
    assert_eq!(r["path"], json!(items[0]), "{r}");
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    assert_eq!(currents(&c)[0]["resumed"], json!(false));
}

/// `program.rekey` with `moves` (`(seq, from, to)`) → its reply.
fn rekey(c: &mut Client, moves: &[(u64, &str, &str)]) -> Value {
    let moves: Vec<Value> = moves
        .iter()
        .map(|(seq, from, to)| json!({"seq": seq, "from": from, "to": to}))
        .collect();
    c.ok("program.rekey", json!({"moves": moves}))
}

/// Play `items` as `key` from `index` for `ms`, then stop: its point is kept. → its position.
fn played_and_stopped(c: &mut Client, key: &str, items: &[&str], index: usize, ms: u64) -> f64 {
    c.events.clear();
    keyed(c, key, "resume", items, json!({"mode": "timer", "interval_ms": 60_000}));
    verb(c, "play", json!({"index": index}));
    step_until(c, 16, 2000, "the play", n_currents(1));
    step_for(c, 50, ms);
    let tp = shown_time(c);
    c.ok("stop", json!({}));
    c.step(16);
    tp
}

/// Play `items` as `key` with `from: resume` → its `program.current` and its position, then stop
/// (which keeps a point under `key` again).
fn resumed_as(c: &mut Client, key: &str, items: &[&str]) -> (Value, f64) {
    c.events.clear();
    keyed(c, key, "resume", items, json!({"mode": "timer", "interval_ms": 60_000}));
    verb(c, "play", json!({"from": "resume"}));
    step_until(c, 16, 3000, "the resume", n_currents(1));
    step_for(c, 16, 200);
    let at = shown_time(c);
    let cur = currents(c)[0].clone();
    c.ok("stop", json!({}));
    c.step(16);
    (cur, at)
}

/// A renamed playlist that isn't playing: its point is found under the new name (over a leftover
/// a deleted playlist of that name left behind), nothing is left under the old one.
#[test]
fn rekey_moves_a_stored_point_over_a_leftover() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("rk_a", 10.0), clip("rk_b", 10.0), clip("rk_c", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    played_and_stopped(&mut c, "name:B", &items, 1, 500);
    let tp = played_and_stopped(&mut c, "name:A", &items, 2, 3000);
    assert!(tp > 2.0, "A played {tp} s: proved nothing");
    let r = rekey(&mut c, &[(1, "name:A", "name:B")]);
    assert_eq!(r, json!({"applied_seq": 1, "applied": 1}));
    let (cur, at) = resumed_as(&mut c, "name:B", &items);
    assert_eq!((&cur["path"], &cur["resumed"]), (&json!(items[2]), &json!(true)), "{cur}");
    assert!((at - tp).abs() <= 1.0, "at its time: {tp} → {at}");
    let (cur, _) = resumed_as(&mut c, "name:A", &items);
    assert_eq!((&cur["path"], &cur["resumed"]), (&json!(items[0]), &json!(false)), "{cur}");
}

/// A renamed playlist that was never played: not an error, and it doesn't start where a deleted
/// playlist of its new name left off.
#[test]
fn rekey_without_a_point_never_inherits_a_leftover() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("rkn", 3);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    played_and_stopped(&mut c, "name:B", &items, 2, 500);
    let r = rekey(&mut c, &[(1, "name:never", "name:B")]);
    assert_eq!(r["applied"], json!(1), "{r}");
    let (cur, _) = resumed_as(&mut c, "name:B", &items);
    assert_eq!((&cur["path"], &cur["resumed"]), (&json!(items[0]), &json!(false)), "{cur}");
}

/// The renamed playlist is the one playing: nothing about its play changes, a resumed Play goes
/// on keeping it playing, and its point is put under the new name only.
#[test]
fn rekey_while_playing_disturbs_nothing() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("rkp_a", 10.0), clip("rkp_b", 10.0), clip("rkp_c", 10.0), clip("rkp_d", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    keyed(&mut c, "name:A", "resume", &items,
          json!({"mode": "timer", "interval_ms": 60_000, "order": "shuffle"}));
    verb(&mut c, "play", json!({"index": 1}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    step_for(&mut c, 50, 2000);
    let n = scheduled(&c).len();
    let (before, src, tp) = (prog(&mut c), c.get("cur:VIRTUAL-1.path"), shown_time(&mut c));
    rekey(&mut c, &[(1, "name:A", "name:B")]);
    assert_eq!(c.get("prog:main.key"), json!("name:B"));
    // the backend's own live edit of the bar's name follows: the same key, no other playlist
    c.ok("set", json!({"path": "prog:main.key", "value": "name:B"}));
    let after = prog(&mut c);
    for k in ["path", "index", "order", "history", "history_index", "played_ms", "remaining_ms", "phase"] {
        assert_eq!(after[k], before[k], "{k}: {before} → {after}");
    }
    assert_eq!(c.get("cur:VIRTUAL-1.path"), src);
    step_for(&mut c, 50, 1000);
    assert!(shown_time(&mut c) >= tp + 0.5, "it plays on: {tp} → {}", shown_time(&mut c));
    let r = verb(&mut c, "play", json!({"from": "resume"}));
    assert_eq!((&r["corr"], &r["resumed"]), (&Value::Null, &json!(true)), "still the same playlist: {r}");
    assert_eq!(scheduled(&c).len(), n, "nothing switched");
    let tp = shown_time(&mut c);
    c.ok("stop", json!({}));
    c.step(16);
    let (cur, at) = resumed_as(&mut c, "name:B", &items);
    assert_eq!((&cur["path"], &cur["resumed"]), (&json!(items[1]), &json!(true)), "{cur}");
    assert!((at - tp).abs() <= 1.0, "at its time: {tp} → {at}");
    let (cur, _) = resumed_as(&mut c, "name:A", &items);
    assert_eq!(cur["resumed"], json!(false), "nothing under the old name: {cur}");
}

/// Renamed twice, its log sent whole each time (the backend repeats it to every new player), then
/// renamed back.
#[test]
fn rekey_twice_repeated_and_back() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("rkt", 3);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    played_and_stopped(&mut c, "name:A", &items, 2, 500);
    let log = [(5, "name:A", "name:B"), (8, "name:B", "name:C"), (9, "name:C", "name:B")];
    assert_eq!(rekey(&mut c, &log[..2]), json!({"applied_seq": 8, "applied": 2}));
    assert_eq!(rekey(&mut c, &log[..2]), json!({"applied_seq": 8, "applied": 0}), "a repeat");
    let (cur, _) = resumed_as(&mut c, "name:C", &items);
    assert_eq!((&cur["path"], &cur["resumed"]), (&json!(items[2]), &json!(true)), "{cur}");
    assert_eq!(rekey(&mut c, &log), json!({"applied_seq": 9, "applied": 1}));
    let (cur, _) = resumed_as(&mut c, "name:B", &items);
    assert_eq!((&cur["path"], &cur["resumed"]), (&json!(items[2]), &json!(true)), "{cur}");
}

/// The playing playlist is deleted (its key moves aside, the bar plays on as an unsaved one) and
/// brought back as "A (2)": its point is where it was, never under the name another took since.
#[test]
fn rekey_aside_while_playing_and_back_under_another_name() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("rkd", 3);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    keyed(&mut c, "name:A", "resume", &items, json!({"mode": "timer", "interval_ms": 60_000}));
    verb(&mut c, "play", json!({"index": 2}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    let n = scheduled(&c).len();
    rekey(&mut c, &[(1, "name:A", "trash:pl-1")]);
    c.ok("set", json!({"path": "prog:main.key", "value": "bar"}));
    step_for(&mut c, 50, 500);
    assert_eq!(scheduled(&c).len(), n, "it plays on");
    c.ok("stop", json!({}));
    c.step(16);
    let (cur, _) = resumed_as(&mut c, "name:A", &items);
    assert_eq!(cur["resumed"], json!(false), "a new A starts from the top: {cur}");
    rekey(&mut c, &[(2, "trash:pl-1", "name:A (2)")]);
    let (cur, _) = resumed_as(&mut c, "name:A (2)", &items);
    assert_eq!((&cur["path"], &cur["resumed"]), (&json!(items[2]), &json!(true)), "{cur}");
}

/// Bad moves are refused as a whole.
#[test]
fn rekey_checks_every_move_first() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let good = json!({"seq": 1, "from": "name:A", "to": "name:B"});
    for bad in [
        json!({}),
        json!({"moves": "name:A"}),
        json!({"moves": [good, {"seq": 2, "from": "", "to": "name:B"}]}),
        json!({"moves": [good, {"seq": 0, "from": "name:A", "to": "name:B"}]}),
        json!({"moves": [good, {"seq": 2, "from": "name:A"}]}),
    ] {
        let e = c.err("program.rekey", bad.clone());
        assert_eq!(e["code"], json!("bad_request"), "{bad}: {e}");
    }
    assert_eq!(rekey(&mut c, &[]), json!({"applied_seq": 0, "applied": 0}), "none applied");
}

#[test]
fn play_index_beats_start_mode() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("pi", 5);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    for (k, mode) in ["start_over", "resume"].iter().enumerate() {
        if k > 0 {
            c.ok("destroy", json!({"id": "prog:main"}));
        }
        keyed(&mut c, "name:A", mode, &items, json!({"mode": "timer", "interval_ms": 60_000}));
        verb(&mut c, "play", json!({"index": 1}));
        step_until(&mut c, 16, 2000, "the play", n_currents(2 * k + 1));
        let r = verb(&mut c, "play", json!({"from": "index", "index": 4}));
        assert_eq!(r["path"], json!(items[4]), "{mode}: {r}");
        step_until(&mut c, 16, 2000, "item 4", n_currents(2 * k + 2));
        assert!(c.get("prog:main.played_ms").as_f64().unwrap() < 100.0);
    }
}

#[test]
fn start_setting_change_never_jumps_the_current_play() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("sc", 3);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    keyed(&mut c, "name:A", "start_over", &items, json!({"mode": "timer", "interval_ms": 60_000}));
    verb(&mut c, "play", json!({"index": 1}));
    step_until(&mut c, 16, 2000, "the play", n_currents(1));
    let n = scheduled(&c).len();
    let mut last = 0.0;
    for mode in ["resume", "start_over", "resume"] {
        c.ok("set", json!({"path": "prog:main.start_mode", "value": mode}));
        for _ in 0..30 {
            c.step(55);
            let p = c.get("prog:main.played_ms").as_f64().unwrap();
            assert!(p >= last, "monotone: {last} → {p}");
            last = p;
        }
    }
    assert_eq!(scheduled(&c).len(), n, "no switch");
    // the next start follows it: resume on the playing key keeps playing
    let r = verb(&mut c, "play", json!({"from": "start"}));
    assert_eq!(r["path"], json!(items[0]), "an explicit start still starts over: {r}");
}

// ---------------------------------------------------------------- keep: loop the current
// wallpaper until lifted (`liascape toggle-loop-current`)

#[test]
fn keep_holds_the_current_item_and_loops_it() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    // on_end, no limits: a 2 s clip would switch at its end (armed at once)
    let items = [clip("ka", 2.0), clip("kb", 2.0), clip("kc", 2.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(&mut c, &items, json!({"mode": "on_end", "interval_ms": 0}));
    assert_eq!(c.get("prog:main.keep"), json!(false), "off by default");
    c.ok("program.play", json!({"id": "prog:main"}));
    wait_armed(&mut c, 1);
    // keep on while armed: the armed end switch is cancelled, A loops, nothing switches over 3 of its loops
    c.ok("set", json!({"path": "prog:main.keep", "value": true}));
    step_for(&mut c, 50, 6500);
    assert_eq!(currents(&c).len(), 1, "kept: no switch {:?}", currents(&c));
    assert_eq!(c.get("cur:VIRTUAL-1.loop"), json!(true), "the kept item loops");
    assert_eq!(prog(&mut c)["keep"], json!(true));
    assert_eq!(c.get("prog:main.path"), json!(items[0]));
    // a user switch still moves; the keep holds the new item
    verb(&mut c, "next", json!({}));
    step_until(&mut c, 16, 2000, "next", n_currents(2));
    step_for(&mut c, 50, 5000);
    assert_eq!(currents(&c).len(), 2, "kept after a user switch too");
    // off: the rotation resumes from the item's next end
    c.ok("set", json!({"path": "prog:main.keep", "value": false}));
    step_until(&mut c, 16, 4500, "the rotation back", n_currents(3));
    assert_eq!(currents(&c)[2]["reason"], "end");
}

#[test]
fn keep_stops_the_timer_and_resets_it_when_lifted() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("kta", 4.0), clip("ktb", 4.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(&mut c, &items, json!({"mode": "timer", "interval_ms": 1500, "keep": true}));
    c.ok("program.play", json!({"id": "prog:main"}));
    step_until(&mut c, 16, 1000, "play", n_currents(1));
    step_for(&mut c, 50, 5000);
    assert_eq!(currents(&c).len(), 1, "kept from create: the timer never fires");
    assert_eq!(c.get("cur:VIRTUAL-1.loop"), json!(true), "the kept clip loops");
    c.ok("set", json!({"path": "prog:main.keep", "value": false}));
    // a full interval from the lift, not at once (the countdown stood at 0 under the keep)
    step_for(&mut c, 50, 1200);
    assert_eq!(currents(&c).len(), 1, "the timer restarts in full when the keep is lifted");
    step_until(&mut c, 16, 1500, "the timer back", n_currents(2));
    let cur = currents(&c);
    assert_eq!(cur[1]["reason"], "timer");
}

/// Two programs on two outputs held by low VRAM share one budget for their light stand-ins: with
/// room for one picture (the 256 MiB guess) but not two, exactly one program switches to its next
/// item and the other keeps its still until memory allows. Failure it catches: each pick judged
/// against the whole free memory, both switching and together overshooting it.
#[test]
fn low_vram_switch_picks_share_one_budget() {
    two_held_programs_one_picture_of_room("50,300,600,200,1000,1500");
}

/// The pick waits for the sources' measured shares of the reserve (`settle` after the stop) even
/// when `switch_after` passes first: judged on no shares, both programs see the whole room and
/// both switch.
#[test]
fn low_vram_switch_waits_for_the_measured_shares() {
    two_held_programs_one_picture_of_room("50,300,600,1500,1000,300");
}

/// The first sample after the settle is also the one the shares are measured from: with a slow
/// sampler (1 s) that sample lands more than `switch_after` after the settle, and the pick must
/// still wait for the shares it yields (the unmeasurable-shares fallback is for shares that
/// never come).
#[test]
fn low_vram_switch_uses_the_shares_of_the_first_sample_after_the_settle() {
    two_held_programs_one_picture_of_room("1000,300,600,200,1000,300");
}

fn two_held_programs_one_picture_of_room(timing: &str) {
    let file = std::env::temp_dir().join(format!(
        "liascape-program-vramshare-{}.json",
        std::process::id()
    ));
    write_vram(&file, 6000.0, &[]);
    let probe = format!("fake:{}", file.display());
    let Some(srv) = Serve::start_clock(
        &[
            ("LIASCAPE_PLAYER_VRAM_PROBE", &probe),
            ("LIASCAPE_PLAYER_VRAM_TIMING", timing),
        ],
        "real",
    ) else {
        return;
    };
    let mut c = srv.client();
    c.ok("set", json!({"path": "player.vram_low_mode", "value": "switch"}));
    c.ok("subscribe", json!({"topics": ["program.", "vram."]}));
    for (id, out, tag) in [("prog:a", "out:VIRTUAL-1", "sa"), ("prog:b", "out:VIRTUAL-2", "sb")] {
        let items = [png(&format!("{tag}0"), [255, 0, 0]), png(&format!("{tag}1"), [0, 0, 255])];
        c.ok(
            "create",
            json!({"kind": "program", "id": id, "props": {
                "items": items.iter().map(|i| json!({"path": i})).collect::<Vec<_>>(),
                "seed": 1, "outputs": out, "mode": "timer", "interval_ms": 60000}}),
        );
        c.ok("program.play", json!({"id": id}));
    }
    wait_real(&mut c, Duration::from_secs(5), "both playing", |c| {
        c.named("program.current").len() >= 2
    });
    // The compositor's 700 MiB is split over the two held sources (350 each); 1418 free is 650
    // over the resume bar and under the 1468 the hold needs to resume. Each program has 300
    // left after the other's share: one picture (256) fits, a second (256 more) doesn't.
    let me = c.ok("hello", json!({}))["pid"].as_u64().unwrap();
    write_vram(&file, 300.0, &[(me, 700.0)]);
    wait_real(&mut c, Duration::from_secs(5), "the stop", |c| !c.named("vram.stopped").is_empty());
    write_vram(&file, 1418.0, &[]);
    wait_real(&mut c, Duration::from_secs(8), "a switch", |c| !c.named("vram.switched").is_empty());
    wait_real(&mut c, Duration::from_secs(8), "a program on its lighter item", |c| {
        c.named("program.current").iter().any(|e| e["reason"] == "low_vram")
    });
    std::thread::sleep(Duration::from_secs(1));
    c.ok("state", json!({}));
    let moved = c.named("program.current").iter().filter(|e| e["reason"] == "low_vram").count();
    let picked = c.named("vram.switched").iter().filter(|e| !e["to"].is_null()).count();
    assert_eq!((moved, picked), (1, 1), "one picture's room: one program switches, not both");
    let _ = std::fs::remove_file(&file);
}

/// A switch whose 2-minute effect is still on screen when the hold stops the sources (after
/// `stop`'s wait for it) doesn't keep `switch` mode at "not yet" for the whole hold: the program
/// is no longer in flight, so the pick goes on to the next item that fits.
#[test]
fn low_vram_switch_goes_on_past_an_effect_that_cannot_end() {
    let file = std::env::temp_dir().join(format!(
        "liascape-program-vramstuck-{}.json",
        std::process::id()
    ));
    write_vram(&file, 6000.0, &[]);
    let probe = format!("fake:{}", file.display());
    let Some(srv) = Serve::start_clock(
        &[
            ("LIASCAPE_PLAYER_VRAM_PROBE", &probe),
            ("LIASCAPE_PLAYER_VRAM_TIMING", "50,300,600,200,1000,300"),
        ],
        "real",
    ) else {
        return;
    };
    let mut c = srv.client();
    c.ok("set", json!({"path": "player.vram_low_mode", "value": "switch"}));
    c.ok("subscribe", json!({"topics": ["vram.", "transition."]}));
    let items = pngs("vstuck", 3);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(&mut c, &items, json!({"mode": "timer", "interval_ms": 1000, "transition": fade(120_000)}));
    verb(&mut c, "play", json!({}));
    // the play is a cut; the timer's switch after it runs the 2-minute effect
    wait_real(&mut c, Duration::from_secs(8), "the effect on screen", |c| {
        c.named("transition.started").len() >= 2
    });
    write_vram(&file, 300.0, &[]);
    wait_real(&mut c, Duration::from_secs(20), "the stop, after its wait for the effect", |c| {
        !c.named("vram.stopped").is_empty()
    });
    write_vram(&file, 1500.0, &[]);
    wait_real(&mut c, Duration::from_secs(20), "the switch past the stuck effect", |c| {
        c.named("program.current").iter().any(|e| e["reason"] == "low_vram")
    });
    let _ = std::fs::remove_file(&file);
}

// ---------------------------------------------------------------- output groups (`outs:<group>`)

/// A second program `id` on `outputs` (after `program`, which subscribes).
fn program_on(c: &mut Client, id: &str, outputs: &str, items: &[&str], props: Value) {
    let mut p = json!({
        "items": items.iter().map(|i| json!({"path": i})).collect::<Vec<_>>(),
        "seed": 1,
        "outputs": outputs,
    });
    for (k, v) in props.as_object().unwrap() {
        p[k] = v.clone();
    }
    c.ok("create", json!({"kind": "program", "id": id, "props": p}));
}

fn status_of(c: &mut Client, id: &str) -> Value {
    let st = c.ok("state", json!({}));
    st["programs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == id)
        .cloned()
        .unwrap_or_else(|| panic!("no {id} in {st}"))
}

fn currents_of(c: &Client, id: &str) -> Vec<Value> {
    currents(c).into_iter().filter(|e| e["id"] == id).collect()
}

fn scheduled_by(c: &Client, id: &str) -> Vec<Value> {
    let origin = format!("program:{id}");
    c.named("transition.scheduled")
        .into_iter()
        .filter(|e| e["origin"] == origin.as_str())
        .collect()
}

fn layer(c: &mut Client, output: &str) -> Value {
    c.get(&format!("lay:{output}:main.content"))
}

fn group(c: &mut Client, output: &str, g: &str) {
    c.ok(
        "set",
        json!({"path": format!("out:{output}.group"), "value": g}),
    );
}

/// `prog:main` on `outs:all` (VIRTUAL-1) and `prog:s1` on `outs:s1` (VIRTUAL-2), both played.
fn two_programs(c: &mut Client, tag: &str, main: Value, s1: Value) -> (Vec<String>, Vec<String>) {
    group(c, "VIRTUAL-2", "s1");
    let (a, b) = (pngs(&format!("{tag}m"), 2), pngs(&format!("{tag}s"), 2));
    let ar: Vec<&str> = a.iter().map(String::as_str).collect();
    let br: Vec<&str> = b.iter().map(String::as_str).collect();
    let mut m = main;
    m["outputs"] = json!("outs:all");
    program(c, &ar, m);
    program_on(c, "prog:s1", "outs:s1", &br, s1);
    c.ok("program.play", json!({"id": "prog:main"}));
    c.ok("program.play", json!({"id": "prog:s1"}));
    (a, b)
}

/// Each program switches only the outputs of its own group, on its own timer.
#[test]
fn two_programs_rotate_their_own_output_sets() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    two_programs(
        &mut c,
        "tp",
        json!({"mode": "timer", "interval_ms": 1000}),
        json!({"mode": "timer", "interval_ms": 1500}),
    );
    step_for(&mut c, 20, 3100);
    for (id, out) in [("prog:main", "out:VIRTUAL-1"), ("prog:s1", "out:VIRTUAL-2")] {
        let sch = scheduled_by(&c, id);
        assert!(!sch.is_empty(), "{id} switched nothing");
        for e in sch {
            assert_eq!(e["outputs"], json!([out]), "{id}: {e}");
        }
    }
    assert_eq!(
        currents_of(&c, "prog:main").len(),
        4,
        "{:?}",
        currents_of(&c, "prog:main")
    );
    assert_eq!(
        currents_of(&c, "prog:s1").len(),
        3,
        "{:?}",
        currents_of(&c, "prog:s1")
    );
}

/// Play `items` as `key` on both programs (`from[0]` = `prog:main`'s item, `from[1]` =
/// `prog:s1`'s; `None` = resume), check what each starts and whether it resumed, and leave them
/// playing.
fn both_play(c: &mut Client, key: &str, items: &[&str], from: [Option<usize>; 2], want: [usize; 2]) {
    c.events.clear();
    for (id, outputs, from) in [("prog:main", "outs:all", from[0]), ("prog:s1", "outs:s1", from[1])] {
        let props = json!({"key": key, "start_mode": "resume", "mode": "timer",
                           "interval_ms": 60_000});
        program_on(c, id, outputs, items, props);
        c.ok("program.play", match from {
            Some(i) => json!({"id": id, "index": i}),
            None => json!({"id": id, "from": "resume"}),
        });
    }
    step_until(c, 16, 3000, "both plays", n_currents(2));
    step_for(c, 16, 200);
    for (id, from, want) in [("prog:main", from[0], want[0]), ("prog:s1", from[1], want[1])] {
        let cur = currents_of(c, id);
        assert_eq!(cur.len(), 1, "{key} on {id}: {cur:?}");
        assert_eq!(
            (&cur[0]["path"], &cur[0]["resumed"]),
            (&json!(items[want]), &json!(from.is_none())),
            "{key} on {id}: {}",
            cur[0]
        );
    }
}

/// Two screens on one playlist keep a point each, and a rename, a delete while both play it and
/// its Undo take both along: neither gets the other's, no rotation switches.
#[test]
fn rekey_keeps_every_programs_own_point() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["program.", "transition.", "source."]}));
    group(&mut c, "VIRTUAL-2", "s1");
    let items = pngs("rko", 4);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    let stop = |c: &mut Client| {
        c.ok("stop", json!({}));
        c.step(16);
    };
    both_play(&mut c, "name:A", &items, [Some(1), Some(2)], [1, 2]);
    stop(&mut c);
    rekey(&mut c, &[(1, "name:A", "name:B")]);
    both_play(&mut c, "name:B", &items, [None, None], [1, 2]);
    // deleted: the key moves aside, then each bar becomes an unsaved playlist of its own
    let n = c.named("transition.scheduled").len();
    rekey(&mut c, &[(2, "name:B", "trash:pl-1")]);
    for (id, bar) in [("prog:main", "bar"), ("prog:s1", "bar:s1")] {
        assert_eq!(c.get(&format!("{id}.key")), json!("trash:pl-1"));
        c.ok("set", json!({"path": format!("{id}.key"), "value": bar}));
    }
    step_for(&mut c, 50, 500);
    assert_eq!(c.named("transition.scheduled").len(), n, "both play on");
    stop(&mut c);
    // a new playlist of that name starts from the top on both
    c.events.clear();
    for (id, outputs) in [("prog:main", "outs:all"), ("prog:s1", "outs:s1")] {
        program_on(&mut c, id, outputs, &items, json!({"key": "name:B", "start_mode": "resume",
                   "mode": "timer", "interval_ms": 60_000}));
        let r = c.ok("program.play", json!({"id": id, "from": "resume"}));
        assert_eq!(r["path"], json!(items[0]), "the new B on {id}: {r}");
    }
    step_until(&mut c, 16, 3000, "the new B", n_currents(2));
    stop(&mut c);
    rekey(&mut c, &[(3, "trash:pl-1", "name:B (2)")]);
    both_play(&mut c, "name:B (2)", &items, [None, None], [1, 2]);
}

/// The player restarted: what it restored is the same playlist still playing, on All and on a
/// screen of its own. A resumed Play goes on as it is, and another playlist loaded over it keeps
/// where it is by then, not where it was before the restart.
#[test]
fn a_restored_rotation_keeps_its_place() {
    let Some(mut srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("rp_a", 10.0), clip("rp_b", 10.0), clip("rp_c", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    let other = pngs("rpo", 2);
    let other: Vec<Value> = other.iter().map(|p| json!({"path": p})).collect();
    c.ok("subscribe", json!({"topics": ["program.", "transition."]}));
    group(&mut c, "VIRTUAL-2", "s1");
    both_play(&mut c, "name:A", &items, [Some(2), Some(1)], [2, 1]);
    step_for(&mut c, 50, 1000);
    c.ok("quit", json!({})); // which keeps a point of its own: the older place
    drop(c);
    srv.respawn(&["--restore"]);
    let mut c = srv.client();
    c.ok("subscribe", json!({"topics": ["program.", "transition."]}));
    let programs = [("prog:main", "VIRTUAL-1", 2), ("prog:s1", "VIRTUAL-2", 1)];
    step_for(&mut c, 50, 4000);
    let mut at = Vec::new();
    for (id, out, i) in programs {
        let p = status_of(&mut c, id);
        assert_eq!((&p["path"], &p["phase"]), (&json!(items[i]), &json!("playing")), "{id}: {p}");
        let r = c.ok("program.play", json!({"id": id, "from": "resume"}));
        assert_eq!((&r["corr"], &r["resumed"]), (&Value::Null, &json!(true)), "{id} plays on: {r}");
        let tp = c.get(&format!("cur:{out}.time_pos")).as_f64().unwrap();
        assert!(tp >= 3.0, "{id} at {tp} s: proved nothing");
        at.push(tp);
        c.ok("set", json!({"path": format!("{id}.key"), "value": "name:B"}));
        c.ok("set", json!({"path": format!("{id}.items"), "value": other}));
    }
    assert!(c.named("transition.scheduled").is_empty(), "no switch");
    c.ok("stop", json!({}));
    c.step(16);
    both_play(&mut c, "name:A", &items, [None, None], [2, 1]);
    for ((id, out, _), tp) in programs.into_iter().zip(at) {
        let t = c.get(&format!("cur:{out}.time_pos")).as_f64().unwrap();
        assert!((t - tp).abs() <= 1.0, "{id} at its time: {tp} → {t}");
    }
}

/// The user's mute saved while the player is away (`user_mute.state`, no backend to correct it
/// after): what a restart restores has it at once, on All and on a screen of its own, and so does
/// each rotation's next wallpaper. An unmute older than the snapshot lifts nothing.
#[test]
fn a_mute_saved_while_away_reaches_every_rotation() {
    let Some(mut srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("um_a", 10.0), clip("um_b", 10.0), clip("um_c", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    let topics = json!({"topics": ["program.", "transition."]});
    c.ok("subscribe", topics.clone());
    group(&mut c, "VIRTUAL-2", "s1");
    both_play(&mut c, "name:A", &items, [Some(0), Some(1)], [0, 1]);
    let hold = |c: &mut Client, db: f64| {
        c.ok("set", json!({"path": "srcs:*.gain.mute", "value": db}));
        for id in ["prog:main", "prog:s1"] {
            let v = json!({"gain.mute": db, "gain.user": -3.0});
            c.ok("set", json!({"path": format!("{id}.defaults"), "value": v}));
        }
    };
    let mutes = |c: &mut Client| {
        ["VIRTUAL-1", "VIRTUAL-2"].map(|o| c.get(&format!("cur:{o}.gain.mute")).as_f64().unwrap())
    };
    let file = srv.path("config/liascape/user_mute.state");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    hold(&mut c, 0.0);
    // (what the player holds as it goes, the file written while it is away, what it comes back with)
    for (held, saved, want) in [(None, Some("true"), -96.0), (None, Some("false"), 0.0), (Some(-96.0), None, -96.0)] {
        if let Some(db) = held {
            hold(&mut c, db);
            // the snapshot is from after the unmute, by more than a file time's tick
            std::thread::sleep(Duration::from_millis(50));
        }
        let case = format!("held {held:?}, saved {saved:?}");
        c.ok("quit", json!({}));
        srv.child.as_mut().unwrap().wait().unwrap();
        if let Some(s) = saved {
            std::fs::write(&file, s).unwrap();
        }
        srv.respawn(&["--restore"]);
        c = srv.client();
        c.ok("subscribe", topics.clone());
        assert_eq!(mutes(&mut c), [want; 2], "{case}: what plays");
        step_for(&mut c, 50, 1000);
        c.events.clear();
        for id in ["prog:main", "prog:s1"] {
            let d = c.get(&format!("{id}.defaults"));
            assert_eq!(d["gain.user"], json!(-3.0), "{case}: {id}'s other defaults stay: {d}");
            c.ok("program.next", json!({"id": id}));
        }
        step_until(&mut c, 16, 3000, "both next", n_currents(2));
        assert_eq!(mutes(&mut c), [want; 2], "{case}: the next wallpapers");
        step_for(&mut c, 50, 1500);
    }
}

/// The bar saved under a name while it plays (`program.rekey {id, key}`): nothing about the play
/// changes, a resumed Play goes on with it, and the next stop's point, its shuffled cycle too, is
/// the name's, on All and on a screen of its own.
#[test]
fn a_playlist_saved_while_it_plays_takes_the_place_along() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = [clip("sv_a", 10.0), clip("sv_b", 10.0), clip("sv_c", 10.0), clip("sv_d", 10.0)];
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    c.ok("subscribe", json!({"topics": ["program.", "transition."]}));
    group(&mut c, "VIRTUAL-2", "s1");
    let programs = [("prog:main", "VIRTUAL-1", "outs:all", "bar", 1), ("prog:s1", "VIRTUAL-2", "outs:s1", "bar:s1", 2)];
    let props = |key: &str| json!({"key": key, "start_mode": "resume", "mode": "timer",
                                   "interval_ms": 60_000, "order": "shuffle"});
    for (id, _, outputs, bar, i) in programs {
        program_on(&mut c, id, outputs, &items, props(bar));
        c.ok("program.play", json!({"id": id, "index": i}));
    }
    step_until(&mut c, 16, 3000, "both plays", n_currents(2));
    step_for(&mut c, 50, 1000);
    let n = c.named("transition.scheduled").len();
    for (id, ..) in programs {
        let before = status_of(&mut c, id);
        let r = c.ok("program.rekey", json!({"id": id, "key": "name:Mix"}));
        assert_eq!(r["applied"], json!(1), "{r}");
        let r = c.ok("program.rekey", json!({"id": id, "key": "name:Mix"}));
        assert_eq!(r["applied"], json!(0), "it has that key: {r}");
        assert_eq!(c.get(&format!("{id}.key")), json!("name:Mix"));
        assert_eq!(status_of(&mut c, id), before, "{id}: nothing else changes");
        let r = c.ok("program.play", json!({"id": id, "from": "resume"}));
        assert_eq!((&r["corr"], &r["resumed"]), (&Value::Null, &json!(true)), "{id} plays on: {r}");
    }
    step_for(&mut c, 50, 2500);
    assert_eq!(c.named("transition.scheduled").len(), n, "no switch");
    let was: Vec<(Value, f64)> = programs
        .iter()
        .map(|(id, out, ..)| {
            (status_of(&mut c, id), c.get(&format!("cur:{out}.time_pos")).as_f64().unwrap())
        })
        .collect();
    c.ok("stop", json!({}));
    c.step(16);
    c.events.clear();
    for (id, _, outputs, ..) in programs {
        program_on(&mut c, id, outputs, &items, props("name:Mix"));
        c.ok("program.play", json!({"id": id, "from": "resume"}));
    }
    step_until(&mut c, 16, 3000, "both resumes", n_currents(2));
    step_for(&mut c, 16, 200);
    for ((id, out, ..), (was, tp)) in programs.into_iter().zip(was) {
        let p = status_of(&mut c, id);
        assert_eq!((&p["path"], &p["order"]), (&was["path"], &was["order"]), "{id}");
        let t = c.get(&format!("cur:{out}.time_pos")).as_f64().unwrap();
        assert!((t - tp).abs() <= 1.0, "{id} at its time: {tp} → {t}");
    }
    let e = c.err("program.rekey", json!({"id": "prog:none", "key": "name:X"}));
    assert_eq!(e["code"], json!("no_such_node"), "{e}");
    for bad in [
        json!({"id": "prog:main"}),
        json!({"id": "prog:main", "key": ""}),
        json!({"id": "prog:main", "key": "name:X", "moves": []}),
    ] {
        assert_eq!(c.err("program.rekey", bad.clone())["code"], json!("bad_request"), "{bad}");
    }
}

/// Another playlist loaded into the bar while the old one's item still plays, with no Play: the
/// old one keeps its place at the load, the loaded one its own point, until an item of it starts;
/// from then on the point is the loaded one's.
#[test]
fn a_playlist_loaded_over_the_playing_one_keeps_both_points() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let a = [clip("lo_a1", 10.0), clip("lo_a2", 10.0), clip("lo_a3", 10.0)];
    let a: Vec<&str> = a.iter().map(String::as_str).collect();
    // B holds A's playing item too: its place there is A's all the same
    let b = [clip("lo_b1", 10.0), clip("lo_b2", 10.0), clip("lo_b3", 10.0)];
    let b: Vec<&str> = b.iter().map(String::as_str).chain([a[1]]).collect();
    for what in ["still A's item", "A's switch on its way", "loaded and back", "an item of B's started"] {
        let tb = played_and_stopped(&mut c, "name:B", &b, 1, 3000);
        assert!(tb > 2.0, "{what}: B played {tb} s: proved nothing");
        c.events.clear();
        keyed(&mut c, "name:A", "resume", &a, json!({"mode": "timer", "interval_ms": 60_000}));
        verb(&mut c, "play", json!({"index": 1}));
        step_until(&mut c, 16, 2000, "A", n_currents(1));
        step_for(&mut c, 50, 2000);
        let ta = shown_time(&mut c);
        if what == "A's switch on its way" {
            verb(&mut c, "next", json!({}));
        }
        switch_to(&mut c, "name:B", &b);
        let mut b_at = (b[1], tb);
        match what {
            "A's switch on its way" => {
                step_until(&mut c, 16, 2000, "A's next", n_currents(2));
                assert_eq!(prog(&mut c)["path"], json!(a[2]), "A's own item came");
            }
            "loaded and back" => {
                switch_to(&mut c, "name:A", &a);
                let r = verb(&mut c, "play", json!({"from": "resume"}));
                assert_eq!((&r["corr"], &r["resumed"]), (&Value::Null, &json!(true)), "A plays on: {r}");
            }
            "an item of B's started" => {
                verb(&mut c, "next", json!({}));
                step_until(&mut c, 16, 2000, "B's item", n_currents(2));
                let p = prog(&mut c)["path"].clone();
                let i = b.iter().position(|x| p == json!(x)).expect("an item of B's");
                assert!(i != 1 && i != 3, "B's stored place or A's item: proved nothing");
                b_at = (b[i], 2.5);
            }
            _ => {}
        }
        step_for(&mut c, 50, 2500); // well past the 1 s the places below are judged by
        c.ok("stop", json!({}));
        c.step(16);
        let (cur, at) = resumed_as(&mut c, "name:B", &b);
        assert_eq!((&cur["path"], &cur["resumed"]), (&json!(b_at.0), &json!(true)), "{what}: B: {cur}");
        assert!((at - b_at.1).abs() <= 1.0, "{what}: B at its time: {} → {at}", b_at.1);
        let (cur, at) = resumed_as(&mut c, "name:A", &a);
        assert_eq!((&cur["path"], &cur["resumed"]), (&json!(a[1]), &json!(true)), "{what}: A: {cur}");
        let ta = if what == "loaded and back" { ta + 2.5 } else { ta };
        assert!((at - ta).abs() <= 1.0, "{what}: A at its time: {ta} → {at}");
    }
}

/// A program whose group empties holds (its clocks and rules stand); when an output joins the
/// group again it puts its current item back there (`reason: rejoin`).
#[test]
fn a_program_whose_set_empties_holds_and_rejoins() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let (_, b) = two_programs(
        &mut c,
        "pe",
        json!({"mode": "timer", "interval_ms": 1000}),
        json!({"mode": "timer", "interval_ms": 1500}),
    );
    step_for(&mut c, 20, 200);
    group(&mut c, "VIRTUAL-2", "all");
    c.step(20);
    assert_eq!(
        layer(&mut c, "VIRTUAL-2"),
        layer(&mut c, "VIRTUAL-1"),
        "it shows All's"
    );
    let p0 = status_of(&mut c, "prog:s1");
    assert_eq!(p0["phase"], "parked", "{p0}");
    step_for(&mut c, 20, 2000);
    let p1 = status_of(&mut c, "prog:s1");
    assert_eq!(
        p1["remaining_ms"], p0["remaining_ms"],
        "its countdown stands"
    );
    let n = currents_of(&c, "prog:s1").len();
    group(&mut c, "VIRTUAL-2", "s1");
    step_until(&mut c, 20, 1000, "the rejoin", |evs| {
        evs.iter()
            .filter(|e| e["event"] == "program.current" && e["id"] == "prog:s1")
            .count()
            > n
    });
    let cur = currents_of(&c, "prog:s1");
    assert_eq!(cur[n]["reason"], "rejoin", "{}", cur[n]);
    assert_eq!(cur[n]["path"], json!(b[0]), "its current item");
    let sch = scheduled_by(&c, "prog:s1");
    assert_eq!(sch.last().unwrap()["outputs"], json!(["out:VIRTUAL-2"]));
}

/// An item removed from the playlist while it plays comes back on a rejoin like any other: it
/// plays on until the rotation's next switch, and the session's history stands.
#[test]
fn a_rejoin_brings_back_an_item_removed_while_it_plays() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let (_, b) = two_programs(
        &mut c,
        "rr",
        json!({"mode": "timer", "interval_ms": 60_000}),
        json!({"mode": "timer", "interval_ms": 60_000}),
    );
    step_until(&mut c, 20, 4000, "both play", n_currents(2));
    c.ok("program.next", json!({"id": "prog:s1"}));
    step_until(&mut c, 20, 4000, "s1's second item", n_currents(3));
    c.ok(
        "set",
        json!({"path": "prog:s1.items", "value": [{"path": b[0]}]}),
    );
    step_for(&mut c, 20, 200);
    let cur = currents_of(&c, "prog:s1");
    assert_eq!(
        cur.last().unwrap()["path"],
        json!(b[1]),
        "precondition: the removed item plays on"
    );
    group(&mut c, "VIRTUAL-2", "all");
    step_for(&mut c, 20, 200);
    assert_eq!(
        status_of(&mut c, "prog:s1")["phase"],
        "parked",
        "precondition: its group is empty"
    );
    group(&mut c, "VIRTUAL-2", "s1");
    step_until(&mut c, 20, 2000, "the rejoin", rejoined("prog:s1"));
    c.step(20);
    let last = currents_of(&c, "prog:s1").last().unwrap().clone();
    assert_eq!(last["path"], json!(b[1]), "{last}");
    assert_eq!(layer(&mut c, "VIRTUAL-2"), last["source"]);
    // a rejoin after a next: "previous" still goes to the item before it (the edit itself had reset the history)
    let n = currents(&c).len();
    c.ok("program.next", json!({"id": "prog:s1"}));
    step_until(&mut c, 20, 4000, "the next item", n_currents(n + 1));
    c.step(20);
    assert_eq!(
        currents_of(&c, "prog:s1").last().unwrap()["path"],
        json!(b[0])
    );
    group(&mut c, "VIRTUAL-2", "all");
    step_for(&mut c, 20, 200);
    group(&mut c, "VIRTUAL-2", "s1");
    step_until(&mut c, 20, 2000, "the second rejoin", n_currents(n + 2));
    c.step(20);
    assert_eq!(status_of(&mut c, "prog:s1")["can_prev"], json!(true));
}

/// An output leaving a group mid-effect leaves the effect: no frame on either output composes
/// a hole until the handoff.
#[test]
fn leaving_a_group_mid_effect_drops_the_output() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("lg", 2);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(
        &mut c,
        &items,
        json!({"mode": "timer", "interval_ms": 60_000, "transition": fade(800), "outputs": "outs:all"}),
    );
    verb(&mut c, "play", json!({}));
    step_until(&mut c, 16, 4000, "the play", n_currents(1));
    let r = verb(&mut c, "next", json!({}));
    let corr = r["corr"].as_str().unwrap().to_string();
    step_until(&mut c, 16, 4000, "the effect", |evs| {
        evs.iter()
            .any(|e| e["event"] == "transition.started" && e["corr"] == corr.as_str())
    });
    step_for(&mut c, 16, 200);
    group(&mut c, "VIRTUAL-2", "s1");
    let st = c.ok("state", json!({}));
    let tr = st["transitions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["corr"] == corr.as_str())
        .cloned()
        .unwrap_or_else(|| panic!("the transition ended early: {st}"));
    assert_eq!(tr["outputs"], json!(["out:VIRTUAL-1"]), "{tr}");
    let seams = |c: &mut Client| -> Vec<u64> {
        c.ok("probe", json!({"name": "frames"}))["outputs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["totals"]["seam_frames"].as_u64().unwrap())
            .collect()
    };
    let s0 = seams(&mut c);
    let mut t = 0;
    while !c
        .named("transition.done")
        .iter()
        .any(|e| e["corr"] == corr.as_str())
    {
        assert!(t < 3000, "no handoff");
        c.step(16);
        t += 16;
        assert_eq!(seams(&mut c), s0, "a hole composed {t} ms after leaving");
    }
}

/// An output joining a group mid-effect joins that effect and shows its B at the handoff.
#[test]
fn joining_a_group_mid_effect_joins_the_effect() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("jg", 2);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    group(&mut c, "VIRTUAL-2", "s1");
    program(
        &mut c,
        &items,
        json!({"mode": "timer", "interval_ms": 60_000, "transition": fade(800), "outputs": "outs:all"}),
    );
    verb(&mut c, "play", json!({}));
    let own = png("jg_own", [9, 9, 200]);
    c.ok(
        "transition",
        json!({"outputs": "outs:s1", "to": {"path": own}}),
    );
    step_until(&mut c, 16, 4000, "the play", n_currents(1));
    step_for(&mut c, 16, 100);
    let r = verb(&mut c, "next", json!({}));
    let corr = r["corr"].as_str().unwrap().to_string();
    step_until(&mut c, 16, 4000, "the effect", |evs| {
        evs.iter()
            .any(|e| e["event"] == "transition.started" && e["corr"] == corr.as_str())
    });
    step_for(&mut c, 16, 200);
    group(&mut c, "VIRTUAL-2", "all");
    step_until(&mut c, 16, 4000, "the handoff", |evs| {
        evs.iter()
            .any(|e| e["event"] == "transition.done" && e["corr"] == corr.as_str())
    });
    assert!(
        c.named("transition.output_adopted")
            .iter()
            .any(|e| e["output"] == "out:VIRTUAL-2" && e["corr"] == corr.as_str()),
        "VIRTUAL-2 joined the effect"
    );
    c.step(16);
    let b = currents_of(&c, "prog:main").last().unwrap()["source"].clone();
    assert_eq!(layer(&mut c, "VIRTUAL-1"), b);
    assert_eq!(layer(&mut c, "VIRTUAL-2"), b);
}

/// With no output left, only the program that owned the parked wallpaper goes on rotating it.
#[test]
fn parked_with_two_programs_only_the_parked_owner_rotates() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    two_programs(
        &mut c,
        "po",
        json!({"mode": "timer", "interval_ms": 1500, "while_parked": "rotate"}),
        json!({"mode": "timer", "interval_ms": 1500, "while_parked": "rotate"}),
    );
    step_for(&mut c, 20, 300);
    // VIRTUAL-1 goes last: what it showed (prog:main's) is the parked wallpaper
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-2"}));
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-1"}));
    c.step(20);
    let (m, s) = (
        currents_of(&c, "prog:main").len(),
        currents_of(&c, "prog:s1").len(),
    );
    let r0 = status_of(&mut c, "prog:s1")["remaining_ms"].clone();
    step_for(&mut c, 20, 4000);
    assert!(
        currents_of(&c, "prog:main").len() > m,
        "the owner rotates parked"
    );
    assert_eq!(currents_of(&c, "prog:s1").len(), s, "the other holds");
    assert_eq!(
        status_of(&mut c, "prog:s1")["remaining_ms"],
        r0,
        "its countdown stands"
    );
}

/// Two screens with a playlist each go to sleep, and the one that went first wakes first: it plays
/// its own playlist, not what the other showed last, which waits for that screen and goes on there.
#[test]
fn the_first_output_back_gets_its_own_playlist() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    two_programs(
        &mut c,
        "fb",
        json!({"mode": "timer", "interval_ms": 60_000}),
        json!({"mode": "timer", "interval_ms": 60_000}),
    );
    step_until(&mut c, 20, 4000, "both play", n_currents(2));
    step_for(&mut c, 20, 300);
    let theirs = layer(&mut c, "VIRTUAL-2");
    remove_outputs(&mut c);
    step_for(&mut c, 20, 200);
    assert_eq!(c.ok("state", json!({}))["parked"], theirs, "precondition: VIRTUAL-2 went last");
    add_output(&mut c, "VIRTUAL-1");
    step_until(&mut c, 20, 2000, "the rejoin", rejoined("prog:main"));
    c.step(20);
    let own = currents_of(&c, "prog:main").last().unwrap()["source"].clone();
    assert_eq!(layer(&mut c, "VIRTUAL-1"), own);
    assert_eq!(c.ok("state", json!({}))["parked"], theirs, "it waits for VIRTUAL-2");
    add_output(&mut c, "VIRTUAL-2");
    step_for(&mut c, 20, 200);
    assert_eq!(layer(&mut c, "VIRTUAL-2"), theirs, "the same one goes on");
    assert_eq!(layer(&mut c, "VIRTUAL-1"), own);
    assert_eq!(c.ok("state", json!({}))["parked"], Value::Null);
    for id in ["prog:main", "prog:s1"] {
        assert_eq!(status_of(&mut c, id)["phase"], "playing", "{id}");
    }
}

/// An output plugged into a group no other output is in puts that group's program back on it.
#[test]
fn hotplug_into_a_group_without_a_peer_rejoins_its_program() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("hr", 2);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(
        &mut c,
        &items,
        json!({"mode": "timer", "interval_ms": 60_000, "outputs": "outs:all"}),
    );
    verb(&mut c, "play", json!({}));
    step_until(&mut c, 16, 4000, "the play", n_currents(1));
    group(&mut c, "VIRTUAL-1", "s1");
    group(&mut c, "VIRTUAL-2", "s2");
    c.step(16);
    assert_eq!(prog(&mut c)["phase"], "parked", "its group is empty");
    add_output(&mut c, "VIRTUAL-3");
    step_until(&mut c, 16, 3000, "the rejoin", |evs| {
        evs.iter()
            .any(|e| e["event"] == "program.current" && e["reason"] == "rejoin")
    });
    let sch = scheduled(&c);
    assert_eq!(sch.last().unwrap()["outputs"], json!(["out:VIRTUAL-3"]));
    c.step(16);
    let b = currents_of(&c, "prog:main").last().unwrap()["source"].clone();
    assert_eq!(layer(&mut c, "VIRTUAL-3"), b);
}

fn enabled(c: &mut Client, output: &str, on: bool) {
    c.ok(
        "set",
        json!({"path": format!("out:{output}.enabled"), "value": on}),
    );
}

fn rejoined(id: &'static str) -> impl Fn(&[Value]) -> bool {
    move |evs: &[Value]| {
        evs.iter()
            .any(|e| e["event"] == "program.current" && e["id"] == id && e["reason"] == "rejoin")
    }
}

/// A program on one output holds while that output is out of use (it never switches onto
/// it), and puts its item back when the output is in use again.
#[test]
fn a_program_on_an_output_out_of_use_holds_and_rejoins() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    let items = pngs("ou", 2);
    let items: Vec<&str> = items.iter().map(String::as_str).collect();
    program(
        &mut c,
        &items,
        json!({"mode": "timer", "interval_ms": 1000, "outputs": "out:VIRTUAL-2"}),
    );
    verb(&mut c, "play", json!({}));
    step_until(&mut c, 20, 4000, "the play", n_currents(1));
    step_for(&mut c, 20, 200);
    enabled(&mut c, "VIRTUAL-2", false);
    c.step(20);
    let p0 = prog(&mut c);
    assert_eq!(p0["phase"], "parked", "{p0}");
    let n = currents(&c).len();
    step_for(&mut c, 20, 2000);
    assert_eq!(
        prog(&mut c)["remaining_ms"],
        p0["remaining_ms"],
        "its countdown stands"
    );
    assert_eq!(currents(&c).len(), n, "no switch onto an output out of use");
    assert!(
        c.named("program.failed").is_empty(),
        "{:?}",
        c.named("program.failed")
    );
    enabled(&mut c, "VIRTUAL-2", true);
    step_until(&mut c, 20, 2000, "the rejoin", rejoined("prog:main"));
    c.step(20);
    let b = currents(&c).last().unwrap()["source"].clone();
    assert_eq!(layer(&mut c, "VIRTUAL-2"), b);
}

/// An output back in use with no peer in its group gets its group's program's item back.
#[test]
fn reenabling_a_peerless_output_rejoins_its_program() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    two_programs(
        &mut c,
        "rp",
        json!({"mode": "timer", "interval_ms": 60_000}),
        json!({"mode": "timer", "interval_ms": 60_000}),
    );
    step_until(&mut c, 20, 4000, "both play", n_currents(2));
    enabled(&mut c, "VIRTUAL-2", false);
    step_for(&mut c, 20, 200);
    assert_eq!(layer(&mut c, "VIRTUAL-2"), json!(""), "out of use first");
    enabled(&mut c, "VIRTUAL-2", true);
    step_until(&mut c, 20, 2000, "the rejoin", rejoined("prog:s1"));
    c.step(20);
    let b = currents_of(&c, "prog:s1").last().unwrap()["source"].clone();
    assert_eq!(layer(&mut c, "VIRTUAL-2"), b);
}

/// An output that comes back while its group's program still has a switch on its way gets
/// the program's item once that switch settles, never stays blank.
#[test]
fn an_output_back_before_a_pending_switch_settles_rejoins() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    two_programs(
        &mut c,
        "pb",
        json!({"mode": "timer", "interval_ms": 60_000}),
        json!({"mode": "timer", "interval_ms": 60_000, "transition": fade(800)}),
    );
    step_until(&mut c, 20, 4000, "both play", n_currents(2));
    step_for(&mut c, 20, 100);
    c.ok("program.next", json!({"id": "prog:s1"}));
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-2"}));
    add_output(&mut c, "VIRTUAL-2");
    assert_eq!(
        c.get("out:VIRTUAL-2.group"),
        json!("s1"),
        "precondition: its group remembered"
    );
    step_for(&mut c, 20, 3000);
    let b = currents_of(&c, "prog:s1").last().unwrap()["source"].clone();
    assert_eq!(
        layer(&mut c, "VIRTUAL-2"),
        b,
        "{:?}",
        currents_of(&c, "prog:s1")
    );
}

/// An output moved into a group whose program still has a switch on its way gets that
/// program's item once the switch settles, never keeps the picture of the group it left.
#[test]
fn an_output_joining_a_busy_group_gets_its_program_item() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    two_programs(
        &mut c,
        "jb",
        json!({"mode": "timer", "interval_ms": 60_000}),
        json!({"mode": "timer", "interval_ms": 60_000, "transition": fade(800)}),
    );
    step_until(&mut c, 20, 4000, "both play", n_currents(2));
    step_for(&mut c, 20, 100);
    c.ok("program.next", json!({"id": "prog:s1"}));
    c.ok("headless.remove_output", json!({"name": "VIRTUAL-2"}));
    let was = layer(&mut c, "VIRTUAL-1");
    group(&mut c, "VIRTUAL-1", "s1");
    step_for(&mut c, 20, 3000);
    let b = currents_of(&c, "prog:s1").last().unwrap()["source"].clone();
    assert_eq!(
        layer(&mut c, "VIRTUAL-1"),
        b,
        "VIRTUAL-1 kept All's {was}: {:?}",
        currents_of(&c, "prog:s1")
    );
}

/// While its set is empty a program's failure ladder holds too: no retry switches onto no
/// output (each would fail and mark another item).
#[test]
fn an_empty_set_holds_the_failure_ladder() {
    let Some(srv) = Serve::start() else { return };
    let mut c = srv.client();
    group(&mut c, "VIRTUAL-2", "s1");
    let a = pngs("fl", 2);
    let ar: Vec<&str> = a.iter().map(String::as_str).collect();
    program(
        &mut c,
        &ar,
        json!({"mode": "timer", "interval_ms": 60_000, "outputs": "outs:all"}),
    );
    program_on(
        &mut c,
        "prog:s1",
        "outs:s1",
        &["/nonexistent/liascape-a.png", "/nonexistent/liascape-b.png"],
        json!({"mode": "timer", "interval_ms": 60_000}),
    );
    c.ok("program.play", json!({"id": "prog:main"}));
    c.ok("program.play", json!({"id": "prog:s1"}));
    step_until(&mut c, 20, 4000, "a failure", |evs| {
        evs.iter()
            .any(|e| e["event"] == "program.failed" && e["id"] == "prog:s1")
    });
    group(&mut c, "VIRTUAL-2", "all");
    c.step(20);
    // a retry shows as a request, or a failure when refused (no output in its set)
    let asked = |c: &Client| {
        c.events
            .iter()
            .filter(|e| {
                (e["event"] == "program.requested" || e["event"] == "program.failed")
                    && e["id"] == "prog:s1"
            })
            .count()
    };
    let n = asked(&c);
    step_for(&mut c, 20, 8000);
    assert_eq!(asked(&c), n, "a retry while its set was empty");
}
