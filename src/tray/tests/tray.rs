//! liascape-tray against a private D-Bus (its own dbus-daemon, no service activation: nothing of the desktop's session is
//! reached) with a stub StatusNotifierWatcher, a stub desktop portal and a stub backend (the loopback API's token, `GET
//! /tray`, `POST /action` …, the `/events` WebSocket). One tray process walks through:
//! it registers an SNI item (no icon name, the Night pixmaps); the menu holds the entries; each entry calls its backend
//! route with the token; a backend event updates the menu and a noisy one doesn't; it idles (no context switch over 4 s);
//! the portal's light preference swaps in Lavender; with the backend gone the entries run the CLI and the tray reconnects
//! when serve.port is written again; with no backend the player's own events (a stub player on the socket the player
//! would bind) move the menu with no menu opening and no click, a player that appears later or restarts is found again,
//! and the tray still sleeps; a second tray exits; the setting turned off ends it; Quit ends it;
//! it registers again with a restarted bar; a dead session bus ends it.
//! Run by scripts/test-tray.sh (and plain `cargo test`).

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use zbus::blocking::{Connection, Proxy, connection};
use zbus::proxy::CacheProperties;
use zbus::zvariant::{OwnedValue, Value};

const TOKEN: &str = "test-token-0123456789abcdefghijklmnopqrstuv";

// ---- a private bus ----------------------------------------------------------------------------------------------------

struct Bus {
    child: Child,
    addr: String,
}

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn private_bus(dir: &Path) -> Bus {
    let conf = dir.join("bus.conf");
    std::fs::write(
        &conf,
        format!(
            r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir={}</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
"#,
            dir.display()
        ),
    )
    .unwrap();
    let mut child = Command::new("dbus-daemon")
        .arg(format!("--config-file={}", conf.display()))
        .args(["--nofork", "--print-address=1"])
        .stdout(Stdio::piped())
        .spawn()
        .expect("dbus-daemon");
    let mut line = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let addr = line.trim().to_string();
    assert!(addr.starts_with("unix:"), "dbus-daemon printed {addr:?}");
    Bus { child, addr }
}

fn connect(addr: &str) -> Connection {
    connection::Builder::address(addr).unwrap().build().unwrap()
}

// ---- the stub watcher and portal ------------------------------------------------------------------------------------

#[derive(Clone, Default)]
struct Watcher {
    items: Arc<Mutex<Vec<String>>>,
}

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    fn register_status_notifier_item(&self, service: String) {
        self.items.lock().unwrap().push(service);
    }
    fn register_status_notifier_host(&self, _service: String) {}
    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        self.items.lock().unwrap().clone()
    }
    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }
}

struct Portal {
    scheme: Arc<AtomicU32>,
}

#[zbus::interface(name = "org.freedesktop.portal.Settings")]
impl Portal {
    fn read_one(&self, namespace: String, key: String) -> zbus::fdo::Result<OwnedValue> {
        if namespace == "org.freedesktop.appearance" && key == "color-scheme" {
            Ok(Value::U32(self.scheme.load(Ordering::SeqCst)).try_to_owned().unwrap())
        } else {
            Err(zbus::fdo::Error::Failed(format!("no {namespace} {key}")))
        }
    }
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        2
    }
}

// ---- the stub backend -----------------------------------------------------------------------------------------------

type Seen = Arc<Mutex<Vec<(String, String, String)>>>; // method, path (no query), body; a refused one is ("401", path, "")

struct Backend {
    port: u16,
    state: Arc<Mutex<String>>,
    seen: Seen,
    socks: Arc<Mutex<Vec<TcpStream>>>,
    stop: Arc<AtomicBool>,
    accept: Option<thread::JoinHandle<()>>,
}

impl Backend {
    fn start(state: &str) -> Backend {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let state = Arc::new(Mutex::new(state.to_string()));
        let seen: Seen = Default::default();
        let socks: Arc<Mutex<Vec<TcpStream>>> = Default::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (st, sn, sk, sp) = (state.clone(), seen.clone(), socks.clone(), stop.clone());
        let accept = thread::spawn(move || {
            for conn in listener.incoming() {
                if sp.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(conn) = conn else { continue };
                let (st, sn, sk) = (st.clone(), sn.clone(), sk.clone());
                thread::spawn(move || serve(conn, port, st, sn, sk));
            }
        });
        Backend { port, state, seen, socks, stop, accept: Some(accept) }
    }

    fn set_state(&self, json: &str) {
        *self.state.lock().unwrap() = json.to_string();
    }

    // an event to every open /events socket, as EventBus.Broadcast sends it (a server's frame is never masked)
    fn push(&self, json: &str) {
        let mut frame = vec![0x81u8];
        let n = json.len();
        if n < 126 {
            frame.push(n as u8);
        } else {
            frame.push(126);
            frame.extend_from_slice(&(n as u16).to_be_bytes());
        }
        frame.extend_from_slice(json.as_bytes());
        for s in self.socks.lock().unwrap().iter_mut() {
            let _ = s.write_all(&frame);
        }
    }

    fn requests(&self) -> Vec<(String, String, String)> {
        self.seen.lock().unwrap().clone()
    }

    fn sockets(&self) -> usize {
        self.socks.lock().unwrap().len()
    }

    fn shutdown(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        for s in self.socks.lock().unwrap().drain(..) {
            let _ = s.shutdown(Shutdown::Both);
        }
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(t) = self.accept.take() {
            let _ = t.join();
        }
    }
}

fn serve(mut conn: TcpStream, port: u16, state: Arc<Mutex<String>>, seen: Seen, socks: Arc<Mutex<Vec<TcpStream>>>) {
    let mut reader = BufReader::new(conn.try_clone().unwrap());
    let mut first = String::new();
    if reader.read_line(&mut first).unwrap_or(0) == 0 {
        return;
    }
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("").to_string();
    let mut headers = HashMap::new();
    loop {
        let mut l = String::new();
        if reader.read_line(&mut l).unwrap_or(0) == 0 || l == "\r\n" {
            break;
        }
        if let Some((k, v)) = l.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let (path, query) = target.split_once('?').unwrap_or((&target, ""));
    let path = path.to_string();
    let len: usize = headers.get("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut body = vec![0u8; len];
    if len > 0 {
        reader.read_exact(&mut body).unwrap();
    }
    let body = String::from_utf8_lossy(&body).to_string();
    // the API's own checks (Web/ApiSecurity.cs): the Host, then the token (the header, or ?token= on a GET)
    let host_ok = headers.get("host").map(String::as_str) == Some(&format!("127.0.0.1:{port}"));
    let query_token = query.split('&').find_map(|kv| kv.strip_prefix("token="));
    let token_ok = headers.get("x-liascape-token").map(String::as_str) == Some(TOKEN)
        || (method == "GET" && query_token == Some(TOKEN));
    if !host_ok || !token_ok {
        seen.lock().unwrap().push(("401".into(), path, String::new()));
        let _ = conn.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        return;
    }
    // a backend too busy to answer (the state "DROP": /events, "FAIL": /tray)
    let mood = state.lock().unwrap().clone();
    if (path == "/events" && mood == "DROP") || (path == "/tray" && mood == "FAIL") {
        seen.lock().unwrap().push((mood, path, String::new()));
        return;
    }
    if path == "/events" {
        assert_eq!(headers.get("upgrade").map(|s| s.to_ascii_lowercase()), Some("websocket".into()));
        let _ = conn.write_all(
            b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: x\r\n\r\n",
        );
        seen.lock().unwrap().push((method, path, String::new()));
        socks.lock().unwrap().push(conn.try_clone().unwrap());
        // the client's frames (its close) are read and dropped until it goes
        let mut sink = [0u8; 256];
        while matches!(reader.read(&mut sink), Ok(n) if n > 0) {}
        return;
    }
    seen.lock().unwrap().push((method.clone(), path.clone(), body));
    if method == "GET" && path == "/tray" {
        // chunked, as Kestrel answers a JSON result
        let json = state.lock().unwrap().clone();
        let (a, b) = json.split_at(json.len() / 2);
        let _ = write!(
            conn,
            "HTTP/1.1 200 OK\r\nContent-Type: application/json; charset=utf-8\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{a}\r\n{:x}\r\n{b}\r\n0\r\n\r\n",
            a.len(),
            b.len()
        );
    } else {
        let _ = conn.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}");
    }
}

// ---- the stub player -------------------------------------------------------------------------------------------------

// What the player's command socket does for a subscriber (src/player/src/api/): one `subscribe {topics}` request, one
// reply, then the events whose kind starts with one of the topics, a JSON line each.
struct Player {
    path: PathBuf,
    topics: Arc<Mutex<Vec<Vec<String>>>>, // every subscribe request seen
    socks: Arc<Mutex<Vec<(UnixStream, Vec<String>)>>>,
    stop: Arc<AtomicBool>,
    accept: Option<thread::JoinHandle<()>>,
}

impl Player {
    fn start(path: &Path) -> Player {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let _ = std::fs::remove_file(path);
        let listener = UnixListener::bind(path).unwrap();
        let topics: Arc<Mutex<Vec<Vec<String>>>> = Default::default();
        let socks: Arc<Mutex<Vec<(UnixStream, Vec<String>)>>> = Default::default();
        let stop = Arc::new(AtomicBool::new(false));
        let (tp, sk, sp) = (topics.clone(), socks.clone(), stop.clone());
        let accept = thread::spawn(move || {
            for conn in listener.incoming() {
                if sp.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut conn) = conn else { continue };
                let (tp, sk) = (tp.clone(), sk.clone());
                thread::spawn(move || {
                    let mut rd = BufReader::new(conn.try_clone().unwrap());
                    let mut line = String::new();
                    if rd.read_line(&mut line).unwrap_or(0) == 0 {
                        return;
                    }
                    let req: serde_json::Value = serde_json::from_str(&line).unwrap();
                    assert_eq!(req["cmd"], "subscribe", "the tray asked the player for {req}");
                    let topics: Vec<String> =
                        req["args"]["topics"].as_array().unwrap().iter().map(|t| t.as_str().unwrap().to_string()).collect();
                    let _ = writeln!(conn, r#"{{"id":{},"ok":true,"result":{{"topics":{}}}}}"#, req["id"], serde_json::json!(topics));
                    // the socket first: `subscribers()` counts topics, and a test that saw one pushes to the sockets
                    sk.lock().unwrap().push((conn, topics.clone()));
                    tp.lock().unwrap().push(topics);
                    // a client that goes away is dropped on the next push (a write fails)
                    let mut sink = String::new();
                    while rd.read_line(&mut sink).unwrap_or(0) > 0 {
                        sink.clear();
                    }
                });
            }
        });
        Player { path: path.to_path_buf(), topics, socks, stop, accept: Some(accept) }
    }

    // an event as the player's tap sends it, to the subscribers whose topics it matches (`all`: to every one, as a
    // player that sent more than was asked for would)
    fn push(&self, kind: &str, all: bool) {
        let line = format!("{{\"event\":\"{kind}\",\"corr\":\"c1\",\"t_mono_ms\":1,\"comp\":\"runtime\",\"level\":\"info\"}}\n");
        for (s, topics) in self.socks.lock().unwrap().iter_mut() {
            if all || topics.iter().any(|t| kind.starts_with(t.as_str())) {
                let _ = s.write_all(line.as_bytes());
            }
        }
    }

    fn subscribers(&self) -> usize {
        self.topics.lock().unwrap().len()
    }

    // the player exiting: its clients see the end of the stream, its socket file goes
    fn shutdown(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        for (s, _) in self.socks.lock().unwrap().drain(..) {
            let _ = s.shutdown(Shutdown::Both);
        }
        let _ = UnixStream::connect(&self.path);
        if let Some(t) = self.accept.take() {
            let _ = t.join();
        }
        let _ = std::fs::remove_file(&self.path);
    }
}

// ---- the tray's D-Bus side, as a bar reads it -----------------------------------------------------------------------

#[derive(Debug, Clone)]
struct Entry {
    id: i32,
    label: String,
    enabled: bool,
    toggle: Option<i32>,
    children: Vec<Entry>,
}

fn entry_of(v: &Value) -> Entry {
    let v = match v {
        Value::Value(inner) => inner.as_ref(),
        v => v,
    };
    let Value::Structure(s) = v else { panic!("a layout item that isn't a struct: {v:?}") };
    let f = s.fields();
    let Value::I32(id) = f[0] else { panic!("id") };
    let props: HashMap<String, OwnedValue> = HashMap::try_from(f[1].try_clone().unwrap()).unwrap();
    let Value::Array(kids) = &f[2] else { panic!("children") };
    let label = match props.get("label").map(|v| &**v) {
        Some(Value::Str(s)) => s.as_str().to_string(),
        _ => String::new(),
    };
    let enabled = !matches!(props.get("enabled").map(|v| &**v), Some(Value::Bool(false)));
    let toggle = match props.get("toggle-state").map(|v| &**v) {
        Some(Value::I32(t)) => Some(*t),
        _ => None,
    };
    Entry { id, label, enabled, toggle, children: kids.iter().map(entry_of).collect() }
}

fn menu(conn: &Connection, svc: &str) -> Entry {
    let p = Proxy::new(conn, svc.to_string(), "/MenuBar", "com.canonical.dbusmenu").unwrap();
    let (_rev, root): (u32, (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>)) =
        p.call("GetLayout", &(0i32, -1i32, Vec::<String>::new())).unwrap();
    let kids = root.2.iter().map(|v| entry_of(v)).collect();
    Entry { id: root.0, label: String::new(), enabled: true, toggle: None, children: kids }
}

fn find<'a>(e: &'a Entry, label: &str) -> Option<&'a Entry> {
    if e.label == label {
        return Some(e);
    }
    e.children.iter().find_map(|c| find(c, label))
}

fn labels(e: &Entry) -> Vec<String> {
    e.children.iter().map(|c| c.label.clone()).collect()
}

fn click(conn: &Connection, svc: &str, id: i32) {
    let p = Proxy::new(conn, svc.to_string(), "/MenuBar", "com.canonical.dbusmenu").unwrap();
    let _: () = p.call("Event", &(id, "clicked", Value::I32(0), 0u32)).unwrap();
}

fn about_to_show(conn: &Connection, svc: &str) {
    let p = Proxy::new(conn, svc.to_string(), "/MenuBar", "com.canonical.dbusmenu").unwrap();
    let _: bool = p.call("AboutToShow", &(0i32,)).unwrap();
}

fn item(conn: &Connection, svc: &str) -> Proxy<'static> {
    zbus::blocking::proxy::Builder::new(conn)
        .destination(svc.to_string())
        .unwrap()
        .path("/StatusNotifierItem")
        .unwrap()
        .interface("org.kde.StatusNotifierItem")
        .unwrap()
        .cache_properties(CacheProperties::No)
        .build()
        .unwrap()
}

// the committed icon as ARGB32 (network order), the way the SNI pixmap carries it
fn argb(name: &str) -> (i32, Vec<u8>) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("icons").join(name);
    let dec = png::Decoder::new(BufReader::new(std::fs::File::open(path).unwrap()));
    let mut r = dec.read_info().unwrap();
    let mut buf = vec![0; r.output_buffer_size().unwrap()];
    let info = r.next_frame(&mut buf).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgba);
    let mut px = buf[..info.buffer_size()].to_vec();
    for p in px.chunks_exact_mut(4) {
        p.rotate_right(1);
    }
    (info.width as i32, px)
}

fn pixmap_64(p: &Proxy) -> Vec<u8> {
    let icons: Vec<(i32, i32, Vec<u8>)> = p.get_property("IconPixmap").unwrap();
    icons.into_iter().find(|i| i.0 == 64).map(|i| i.2).unwrap_or_default()
}

// ---- the process ----------------------------------------------------------------------------------------------------

// Context switches per thread (tid → (name, voluntary + involuntary)): a thread that sleeps in a read or a wait adds
// none; one woken by a timer or a poll loop adds one per wake.
fn wakeups(pid: u32) -> std::collections::BTreeMap<String, (String, u64)> {
    let mut m = std::collections::BTreeMap::new();
    for t in std::fs::read_dir(format!("/proc/{pid}/task")).unwrap().flatten() {
        let s = std::fs::read_to_string(t.path().join("status")).unwrap_or_default();
        let mut n = 0;
        let mut name = String::new();
        for l in s.lines() {
            if let Some(v) = l.strip_prefix("Name:") {
                name = v.trim().to_string();
            }
            if let Some(v) = l.strip_prefix("voluntary_ctxt_switches:").or_else(|| l.strip_prefix("nonvoluntary_ctxt_switches:")) {
                n += v.trim().parse::<u64>().unwrap_or(0);
            }
        }
        m.insert(t.file_name().to_string_lossy().into_owned(), (name, n));
    }
    m
}

// The threads that woke between two samples, with how often (a thread started meanwhile counts whole)
fn woke(
    a: &std::collections::BTreeMap<String, (String, u64)>,
    b: &std::collections::BTreeMap<String, (String, u64)>,
) -> (u64, Vec<String>) {
    let mut total = 0;
    let mut who = Vec::new();
    for (tid, (name, n)) in b {
        let d = n - a.get(tid).map(|x| x.1).unwrap_or(0).min(*n);
        if d > 0 {
            total += d;
            who.push(format!("{name}[{tid}] {d}"));
        }
    }
    (total, who)
}

fn status_field(pid: u32, key: &str) -> String {
    std::fs::read_to_string(format!("/proc/{pid}/status"))
        .unwrap_or_default()
        .lines()
        .find_map(|l| l.strip_prefix(key).map(|v| v.trim().to_string()))
        .unwrap_or_default()
}

fn cpu_ticks(pid: u32) -> u64 {
    let s = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let f: Vec<&str> = s[s.rfind(')').unwrap() + 2..].split(' ').collect();
    f[11].parse::<u64>().unwrap() + f[12].parse::<u64>().unwrap()
}

fn wait_for(what: &str, secs: u64, mut ok: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if ok() {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out ({secs} s) waiting for: {what}");
}

fn wait_exit(child: &mut Child, secs: u64) -> Option<std::process::ExitStatus> {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        if let Some(st) = child.try_wait().unwrap() {
            return Some(st);
        }
        thread::sleep(Duration::from_millis(50));
    }
    None
}

// a tray that ends with the test, also on a failed assertion
struct Proc(Child);

impl Drop for Proc {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl std::ops::Deref for Proc {
    type Target = Child;
    fn deref(&self) -> &Child {
        &self.0
    }
}

impl std::ops::DerefMut for Proc {
    fn deref_mut(&mut self) -> &mut Child {
        &mut self.0
    }
}

struct Env {
    dir: PathBuf,
    cfg: PathBuf,
    bus: String,
    launched: PathBuf,
    cli: PathBuf,
}

impl Drop for Env {
    fn drop(&mut self) {
        if std::env::var_os("LIASCAPE_KEEP_TMP").is_none() {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

impl Env {
    fn write_port(&self, port: u16) {
        let dir = self.cfg.join("liascape");
        std::fs::write(dir.join(".serve.port.tmp"), port.to_string()).unwrap();
        std::fs::rename(dir.join(".serve.port.tmp"), dir.join("serve.port")).unwrap();
    }

    fn spawn(&self) -> Proc {
        let log = std::fs::OpenOptions::new().create(true).append(true).open(self.dir.join("tray.log")).unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_liascape-tray"))
            .args(["--launcher", self.dir.join("launcher.sh").to_str().unwrap()])
            .args(["--cli", self.dir.join("cli.sh").to_str().unwrap(), "--cli-arg", "first"])
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("HOME", self.dir.join("home"))
            .env("XDG_CONFIG_HOME", &self.cfg)
            .env("XDG_RUNTIME_DIR", self.dir.join("run"))
            .env("DBUS_SESSION_BUS_ADDRESS", &self.bus)
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .unwrap();
        Proc(child)
    }

    fn lines(path: &Path) -> Vec<String> {
        std::fs::read_to_string(path).unwrap_or_default().lines().map(str::to_string).collect()
    }
}

fn recorder(path: &Path, out: &Path) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, format!("#!/bin/sh\necho \"$*\" >> '{}'\n", out.display())).unwrap();
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
}

fn state(title: &str, paused: bool, muted: bool, active: bool, recent: (&str, &str), show: bool) -> String {
    serde_json::json!({
        "showTrayIcon": show,
        "playing": { "path": format!("/lib/{}.mp4", title.to_lowercase()), "title": title },
        "paused": paused, "muted": muted, "volume": 80,
        "playlist": { "active": active, "name": "Evening", "count": 3 },
        "playlists": ["Evening", "Morning"],
        "recent": [{ "path": recent.0, "title": recent.1 }],
    })
    .to_string()
}

#[test]
fn the_tray_on_a_private_bus() {
    let dir = std::env::temp_dir().join(format!("liascape-tray-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for d in ["cfg/liascape", "home", "run", "bus"] {
        std::fs::create_dir_all(dir.join(d)).unwrap();
    }
    let mut bus = private_bus(&dir.join("bus"));
    let env = Env {
        cfg: dir.join("cfg"),
        bus: bus.addr.clone(),
        launched: dir.join("launched.txt"),
        cli: dir.join("cli.txt"),
        dir: dir.clone(),
    };
    recorder(&dir.join("launcher.sh"), &env.launched);
    recorder(&dir.join("cli.sh"), &env.cli);
    // what `liascape tray-state` answers while no backend runs
    let cli_state = dir.join("cli-state.json");
    std::fs::write(&cli_state, "").unwrap();
    {
        let mut f = std::fs::OpenOptions::new().append(true).open(dir.join("cli.sh")).unwrap();
        writeln!(f, "[ \"$2\" = tray-state ] && cat '{}'\nexit 0", cli_state.display()).unwrap();
    }
    let asked = |what: &str| Env::lines(&env.cli).iter().filter(|l| l.as_str() == what).count();

    let watcher = Watcher::default();
    let bus_addr = bus.addr.clone();
    let start_bar = || {
        connection::Builder::address(bus_addr.as_str())
            .unwrap()
            .name("org.kde.StatusNotifierWatcher")
            .unwrap()
            .serve_at("/StatusNotifierWatcher", watcher.clone())
            .unwrap()
            .build()
            .unwrap()
    };
    let bar = start_bar();
    let scheme = Arc::new(AtomicU32::new(1)); // prefer dark
    let portal_conn = connection::Builder::address(bus.addr.as_str())
        .unwrap()
        .name("org.freedesktop.portal.Desktop")
        .unwrap()
        .serve_at("/org/freedesktop/portal/desktop", Portal { scheme: scheme.clone() })
        .unwrap()
        .build()
        .unwrap();
    let conn = connect(&bus.addr);

    let backend = Backend::start(&state("Ocean", false, false, false, ("/lib/forest.mp4", "Forest"), true));
    std::fs::write(dir.join("cfg/liascape/serve.token"), format!("{TOKEN}\n")).unwrap();
    env.write_port(backend.port);

    let mut tray = env.spawn();
    let pid = tray.id();

    // ---- it registers an item: no icon name (bars look one up and some never fall back), the Night pixmaps
    wait_for("the tray registers with the watcher", 10, || !watcher.items.lock().unwrap().is_empty());
    let svc = watcher.items.lock().unwrap()[0].clone();
    let it = item(&conn, &svc);
    assert_eq!(it.get_property::<String>("IconName").unwrap(), "");
    assert!(!it.get_property::<bool>("ItemIsMenu").unwrap(), "left-click must reach Activate");
    assert_eq!(it.get_property::<String>("Title").unwrap(), "Liascape");
    let icons: Vec<(i32, i32, Vec<u8>)> = it.get_property("IconPixmap").unwrap();
    let sizes: Vec<i32> = icons.iter().map(|i| i.0).collect();
    assert_eq!(sizes, vec![22, 32, 48, 64], "the pixmaps' sizes");
    assert!(pixmap_64(&it) == argb("night-64.png").1, "dark preference: the Night logo");

    // ---- the menu holds the entries
    wait_for("the menu reads the backend's state", 5, || find(&menu(&conn, &svc), "Ocean").is_some());
    let m = menu(&conn, &svc);
    assert_eq!(
        labels(&m),
        ["Ocean", "", "Pause", "Next", "Previous", "", "Mute", "Volume", "", "Play the playlist", "Playlists", "Recent", "", "Open Liascape", "Quit"],
        "the menu: {m:#?}"
    );
    assert!(!find(&m, "Ocean").unwrap().enabled, "the playing line is a label");
    assert_eq!(labels(find(&m, "Volume").unwrap()), ["80 %", "0 %", "25 %", "50 %", "75 %", "100 %"]);
    assert_eq!(labels(find(&m, "Playlists").unwrap()), ["Evening", "Morning"]);
    assert_eq!(labels(find(&m, "Recent").unwrap()), ["Forest"]);
    assert_eq!(find(&m, "Mute").unwrap().toggle, Some(0));
    assert_eq!(find(&m, "Play the playlist").unwrap().toggle, Some(0));

    // ---- each entry calls its route, with the token
    let checks: [(&str, &str, &str); 7] = [
        ("Pause", "/action", r#"{"name":"toggle-pause"}"#),
        ("Next", "/action", r#"{"name":"next"}"#),
        ("Previous", "/action", r#"{"name":"previous"}"#),
        ("Mute", "/action", r#"{"name":"toggle-mute"}"#),
        ("Play the playlist", "/action", r#"{"name":"play-playlist"}"#),
        ("Morning", "/playlist/play-named", r#"{"name":"Morning"}"#),
        ("Forest", "/apply", r#"{"path":"/lib/forest.mp4"}"#),
    ];
    for (label, route, body) in checks {
        let m = menu(&conn, &svc);
        let id = find(&m, label).unwrap_or_else(|| panic!("no {label} in {m:#?}")).id;
        let before = backend.requests().len();
        click(&conn, &svc, id);
        wait_for(&format!("{label} → POST {route} {body}"), 5, || {
            backend.requests()[before..].iter().any(|r| r.0 == "POST" && r.1 == route && r.2 == body)
        });
    }
    // a Volume level is one pick: the change from what the menu shows (80 here) to the level
    for (label, delta) in [("25 %", -55), ("100 %", 20)] {
        let m = menu(&conn, &svc);
        let id = find(find(&m, "Volume").unwrap(), label).unwrap().id;
        let before = backend.requests().len();
        click(&conn, &svc, id);
        let body = format!(r#"{{"delta":{delta}}}"#);
        wait_for(&format!("{label} → POST /volume {body}"), 5, || {
            backend.requests()[before..].iter().any(|r| r.0 == "POST" && r.1 == "/volume" && r.2 == body)
        });
    }
    let refused: Vec<_> = backend.requests().into_iter().filter(|r| r.0 == "401").collect();
    assert!(refused.is_empty(), "requests without the token or the right Host: {refused:?}");

    // scrolling over the icon is the volume: a notch is 120 (Qt) or a small step (GTK bars); a touchpad's parts add up to
    // one notch, a turn drops what was left, and sideways is nothing
    let scrolls = |d: &[i32], o: &str| -> Vec<String> {
        let before = backend.requests().len();
        for d in d {
            let _: () = it.call("Scroll", &(*d, o)).unwrap();
        }
        thread::sleep(Duration::from_millis(700));
        backend.requests()[before..].iter().filter(|r| r.1 == "/action").map(|r| r.2.clone()).collect()
    };
    let (up, down) = (r#"{"name":"volume-up"}"#, r#"{"name":"volume-down"}"#);
    assert_eq!(scrolls(&[120, 120], "vertical"), [up, up], "two notches up");
    assert_eq!(scrolls(&[-120], "vertical"), [down], "a notch down");
    assert_eq!(scrolls(&[1], "vertical"), [up], "a GTK bar's notch");
    assert_eq!(scrolls(&[40, 40, 40], "vertical"), [up], "a touchpad's parts of a notch");
    assert_eq!(scrolls(&[100, -100, -20], "vertical"), [down], "a turn drops the rest");
    assert_eq!(scrolls(&[120, -120], "horizontal"), [] as [&str; 0], "sideways");

    // left-click (Activate) and "Open Liascape" start the app
    let _: () = it.call("Activate", &(0i32, 0i32)).unwrap();
    wait_for("Activate starts the launcher", 5, || Env::lines(&env.launched).len() == 1);
    click(&conn, &svc, find(&menu(&conn, &svc), "Open Liascape").unwrap().id);
    wait_for("Open Liascape starts the launcher", 5, || Env::lines(&env.launched).len() == 2);
    assert_eq!(Env::lines(&env.launched), ["", ""], "the launcher gets no arguments");

    // ---- a backend event updates the menu; a noisy one asks nothing
    backend.set_state(&state("Forest", true, true, true, ("/lib/ocean.mp4", "Ocean"), true));
    backend.push(r#"{"type":"wallpaper-changed","payload":{"path":"/lib/forest.mp4"}}"#);
    wait_for("the event's change reaches the menu", 5, || {
        let m = menu(&conn, &svc);
        m.children.first().map(|e| e.label.as_str()) == Some("Forest")
            && find(&m, "Resume").is_some()
            && find(&m, "Mute").and_then(|e| e.toggle) == Some(1)
            && find(&m, "Play the playlist").and_then(|e| e.toggle) == Some(1)
    });
    let m = menu(&conn, &svc);
    let before = backend.requests().len();
    click(&conn, &svc, find(&m, "Play the playlist").unwrap().id);
    wait_for("Play the playlist, ticked → stop-playlist", 5, || {
        backend.requests()[before..].iter().any(|r| r.1 == "/action" && r.2 == r#"{"name":"stop-playlist"}"#)
    });
    thread::sleep(Duration::from_millis(500));
    let reads = |b: &Backend| b.requests().iter().filter(|r| r.0 == "GET" && r.1 == "/tray").count();
    let n = reads(&backend);
    backend.push(r#"{"type":"download-progress","payload":{"id":"1","value":0.5}}"#);
    thread::sleep(Duration::from_millis(800));
    assert_eq!(reads(&backend), n, "a download's progress made the tray read /tray");

    about_to_show(&conn, &svc);
    thread::sleep(Duration::from_millis(300));
    assert!(Env::lines(&env.cli).is_empty(), "connected, the menu opening ran the CLI: {:?}", Env::lines(&env.cli));

    // ---- idle: nothing changes, nothing runs
    thread::sleep(Duration::from_secs(1));
    let (w0, c0) = (wakeups(pid), cpu_ticks(pid));
    thread::sleep(Duration::from_secs(4));
    let (w1, c1) = (wakeups(pid), cpu_ticks(pid));
    eprintln!(
        "idle 4 s: {} context switches {:?}, {} CPU ticks; VmRSS {}, VmHWM {}, threads {}",
        woke(&w0, &w1).0,
        woke(&w0, &w1).1,
        c1 - c0,
        status_field(pid, "VmRSS:"),
        status_field(pid, "VmHWM:"),
        status_field(pid, "Threads:")
    );
    assert_eq!(woke(&w0, &w1).0, 0, "the tray woke up while nothing changed: {:?}", woke(&w0, &w1).1);

    // ---- the desktop prefers light: Lavender
    scheme.store(2, Ordering::SeqCst);
    portal_conn
        .emit_signal(
            None::<()>,
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings",
            "SettingChanged",
            &("org.freedesktop.appearance", "color-scheme", Value::U32(2)),
        )
        .unwrap();
    wait_for("a light preference shows Lavender", 5, || pixmap_64(&it) == argb("lavender-64.png").1);

    // ---- the backend gone: the menu reads the CLI's state (at once, when it opens, after a click), its entries run the CLI
    std::fs::write(&cli_state, state("Dusk", false, false, true, ("/lib/ocean.mp4", "Ocean"), true)).unwrap();
    backend.shutdown();
    let playing = |t: &str| menu(&conn, &svc).children.first().map(|e| e.label.clone()) == Some(t.to_string());
    wait_for("the backend gone → the CLI's state", 5, || playing("Dusk"));
    std::fs::write(&cli_state, state("Noon", true, true, true, ("/lib/ocean.mp4", "Ocean"), true)).unwrap();
    about_to_show(&conn, &svc);
    wait_for("the menu opening with no backend reads the CLI's state again", 5, || playing("Noon"));
    thread::sleep(Duration::from_secs(1));
    let (n, w0) = (asked("first tray-state"), wakeups(pid));
    thread::sleep(Duration::from_secs(3));
    let idle = woke(&w0, &wakeups(pid));
    assert_eq!(idle.0, 0, "with no backend the tray woke up by itself: {:?}", idle.1);
    assert_eq!(asked("first tray-state"), n, "with no backend the tray polled the CLI");

    // ---- with no backend the player's own events move the menu: no menu opening, no click (a bar that never says
    // AboutToShow). The player appears after the tray started; the tray asks only for wallpaper changes
    let socket = env.dir.join("run/liascape/liascape-player.sock");
    // what played before the subscription took (a switch the tray had no ears for yet) is read once it took
    std::fs::write(&cli_state, state("Early", false, false, true, ("/lib/ocean.mp4", "Ocean"), true)).unwrap();
    let player = Player::start(&socket);
    wait_for("the tray subscribes to the player that appeared", 5, || player.subscribers() == 1);
    wait_for("the state is read once the subscription took", 5, || playing("Early"));
    thread::sleep(Duration::from_millis(300));
    assert_eq!(
        player.topics.lock().unwrap()[0],
        ["transition.started", "transition.failed", "transition.cancelled", "player.stopped", "player.user_paused"],
        "the tray asked the player for more than the wallpaper changing"
    );
    std::fs::write(&cli_state, state("Dawn", false, false, true, ("/lib/ocean.mp4", "Ocean"), true)).unwrap();
    let n = asked("first tray-state");
    player.push("transition.started", false);
    wait_for("a player's wallpaper change reaches the menu with no AboutToShow", 5, || playing("Dawn"));
    // a burst of one switch's events is one read; what the tray never asked for (sent anyway) is none
    std::fs::write(&cli_state, state("Dawn2", false, false, true, ("/lib/ocean.mp4", "Ocean"), true)).unwrap();
    for _ in 0..3 {
        player.push("transition.cancelled", false);
        player.push("transition.started", false);
    }
    wait_for("a burst of the player's events", 5, || playing("Dawn2"));
    thread::sleep(Duration::from_millis(600));
    assert_eq!(asked("first tray-state"), n + 2, "a burst of events made more than one read of the CLI");
    std::fs::write(&cli_state, state("Noise", false, false, true, ("/lib/ocean.mp4", "Ocean"), true)).unwrap();
    for kind in ["source.position", "transition.scheduled", "player.paused"] {
        player.push(kind, true);
    }
    thread::sleep(Duration::from_millis(600));
    assert_eq!(asked("first tray-state"), n + 2, "an event that is no wallpaper change made the tray read the CLI");
    assert!(playing("Dawn2"));
    // a pause made in the player (`liascape ctl`, a keybind) and its resume move the menu with no click; a cover-hold
    // (a window over the wallpaper: `player.paused` with cover_hold, `cover.*`) is not the user's and reads nothing
    let label = |t: &str| find(&menu(&conn, &svc), t).is_some();
    assert!(label("Pause"), "the menu starts with the wallpaper playing");
    let n = asked("first tray-state");
    for kind in ["player.paused", "cover.engaged", "cover.released"] {
        player.push(kind, true);
    }
    thread::sleep(Duration::from_millis(600));
    assert_eq!(asked("first tray-state"), n, "a cover-hold made the tray read the CLI");
    std::fs::write(&cli_state, state("Dawn2", true, false, true, ("/lib/ocean.mp4", "Ocean"), true)).unwrap();
    player.push("player.user_paused", false);
    wait_for("a pause made in the player reaches the menu with no click", 5, || label("Resume"));
    std::fs::write(&cli_state, state("Dawn2", false, false, true, ("/lib/ocean.mp4", "Ocean"), true)).unwrap();
    player.push("player.user_paused", false);
    wait_for("a resume made in the player reaches the menu with no click", 5, || label("Pause"));
    assert_eq!(asked("first tray-state"), n + 2, "a pause and a resume made more than one read each");
    // asleep while the player says nothing
    let w0 = wakeups(pid);
    thread::sleep(Duration::from_secs(3));
    let idle = woke(&w0, &wakeups(pid));
    assert_eq!(idle.0, 0, "connected to the player the tray woke up by itself: {:?}", idle.1);
    // the player stops and its socket closes inside the settle: the pending read is made all the same
    std::fs::write(&cli_state, state("Gone", false, false, true, ("/lib/ocean.mp4", "Ocean"), true)).unwrap();
    player.push("player.stopped", false);
    // the player restarts: the tray finds the new one, and while none runs it sleeps (no retry loop)
    player.shutdown();
    wait_for("a player gone inside the settle still moves the menu", 5, || playing("Gone"));
    // it tries the dead socket again a few times (1.5 s in all) before it sleeps
    thread::sleep(Duration::from_secs(2));
    let w0 = wakeups(pid);
    thread::sleep(Duration::from_secs(3));
    let idle = woke(&w0, &wakeups(pid));
    assert_eq!(idle.0, 0, "with the player gone the tray woke up by itself: {:?}", idle.1);
    let player = Player::start(&socket);
    wait_for("the tray subscribes to the restarted player", 5, || player.subscribers() == 1);
    std::fs::write(&cli_state, state("Dawn3", false, false, true, ("/lib/ocean.mp4", "Ocean"), true)).unwrap();
    player.push("player.stopped", false);
    wait_for("the restarted player's event reaches the menu", 5, || playing("Dawn3"));
    std::fs::write(&cli_state, state("Night", false, false, true, ("/lib/ocean.mp4", "Ocean"), true)).unwrap();
    click(&conn, &svc, find(&menu(&conn, &svc), "Next").unwrap().id);
    wait_for("Next with no backend → the CLI", 5, || Env::lines(&env.cli).iter().any(|l| l == "first next"));
    wait_for("a click with no backend reads the CLI's state again", 5, || playing("Night"));
    let m = menu(&conn, &svc);
    assert_eq!(labels(find(&m, "Recent").unwrap()), ["Ocean"]);
    click(&conn, &svc, find(&m, "Ocean").unwrap().id);
    wait_for("Recent with no backend → liascape apply", 5, || {
        Env::lines(&env.cli).iter().any(|l| l == "first apply /lib/ocean.mp4")
    });

    // ---- a backend comes back: serve.port written again → it reconnects
    // (its first answer fails: tried again), and a title's underscore is one in the menu too (dbusmenu: `_` marks a mnemonic)
    let failed = |b: &Backend, how: &str| b.requests().iter().any(|r| r.0 == how);
    let back = Backend::start("DROP");
    env.write_port(back.port);
    wait_for("the tray asks the new backend", 5, || failed(&back, "DROP"));
    back.set_state(&state("Rain_2", false, false, false, ("/lib/a_b.mp4", "a_b"), true));
    wait_for("the tray reconnects to the new backend", 5, || back.sockets() == 1 && reads(&back) >= 1);
    wait_for("the menu follows the new backend", 5, || playing("Rain__2"));
    assert_eq!(labels(find(&menu(&conn, &svc), "Recent").unwrap()), ["a__b"]);
    // a read that fails is made again, without another event
    back.set_state("FAIL");
    back.push(r#"{"type":"wallpaper-changed","payload":{"path":null}}"#);
    wait_for("the event's read", 5, || failed(&back, "FAIL"));
    back.set_state(&state("Rain", false, false, false, ("/lib/ocean.mp4", "Ocean"), true));
    wait_for("a failed read is made again", 5, || playing("Rain"));
    // a connected backend keeps the menu right itself: the player's events don't run the CLI beside it
    let n = asked("first tray-state");
    std::fs::write(&cli_state, state("Ignored", false, false, true, ("/lib/ocean.mp4", "Ocean"), true)).unwrap();
    player.push("transition.started", false);
    thread::sleep(Duration::from_millis(700));
    assert_eq!(asked("first tray-state"), n, "with a backend connected a player event ran the CLI");
    assert!(playing("Rain"));

    // ---- one tray at a time
    let mut second = env.spawn();
    let st = wait_exit(&mut second, 5).expect("a second tray kept running");
    assert!(st.success(), "a second tray exits 0: {st}");
    // no session bus named: never the runtime dir's own (a test's or a cron job's environment); no lock: no tray either
    let socket = bus.addr.trim_start_matches("unix:path=").split(',').next().unwrap().to_string();
    std::os::unix::fs::symlink(socket, dir.join("run/bus")).unwrap();
    std::fs::create_dir_all(dir.join("cfg2/liascape/tray.lock")).unwrap();
    for (cfg, named) in [("cfg2", true), ("cfg3", false)] {
        let mut c = Command::new(env!("CARGO_BIN_EXE_liascape-tray"));
        c.env_clear().env("HOME", dir.join("home")).env("XDG_CONFIG_HOME", dir.join(cfg)).env("XDG_RUNTIME_DIR", dir.join("run"));
        if named {
            c.env("DBUS_SESSION_BUS_ADDRESS", &bus.addr);
        }
        let mut p = Proc(c.spawn().unwrap());
        let st = wait_exit(&mut p, 5).unwrap_or_else(|| panic!("{cfg}: a tray runs without its lock or a bus of its own"));
        assert!(!st.success(), "{cfg}: {st}");
    }
    assert_eq!(watcher.items.lock().unwrap().len(), 1, "a second tray registered an item");

    // ---- the setting off: it exits
    back.set_state(&state("Rain", false, false, false, ("/lib/ocean.mp4", "Ocean"), false));
    back.push(r#"{"type":"settings-changed","payload":{"showTrayIcon":false}}"#);
    let st = wait_exit(&mut tray, 5).expect("the tray kept running with the setting off");
    assert!(st.success(), "the setting off: exit 0, {st}");

    // ---- Quit
    back.set_state(&state("Rain", false, false, false, ("/lib/ocean.mp4", "Ocean"), true));
    let mut tray = env.spawn();
    wait_for("the tray registers again", 10, || watcher.items.lock().unwrap().len() == 2);
    let svc = watcher.items.lock().unwrap()[1].clone();
    wait_for("its menu", 5, || find(&menu(&conn, &svc), "Quit").is_some());
    click(&conn, &svc, find(&menu(&conn, &svc), "Quit").unwrap().id);
    let st = wait_exit(&mut tray, 5).expect("Quit didn't end the tray");
    assert!(st.success(), "Quit: exit 0, {st}");

    // ---- a bar restarted (its watcher gone and back): the item registers again by itself
    let mut tray = env.spawn();
    wait_for("the tray registers a third time", 10, || watcher.items.lock().unwrap().len() == 3);
    drop(bar);
    thread::sleep(Duration::from_millis(300));
    let _bar = start_bar();
    wait_for("the tray registers with the restarted bar", 5, || watcher.items.lock().unwrap().len() == 4);

    // ---- the session's bus gone (a logout): it ends, so the next session's backend starts a new one
    let _ = bus.child.kill();
    wait_exit(&mut tray, 5).expect("the tray outlived its session bus");
    back.shutdown();
}
