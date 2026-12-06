//! The link to Liascape's backend, the way its other clients talk to it (.claude/rules/backend/api.md § Security):
//! `serve.port` and `serve.token` from the config dir, the token in `X-Liascape-Token` (on the WebSocket's GET as
//! `?token=`), `Host: 127.0.0.1:<port>`, no Origin. Never printed or logged.
//! - `events`: the `/events` WebSocket; an event that changes what the menu shows makes it read `GET /tray` again
//!   (a burst read once, 150 ms after it settles). Nothing polls: with no backend it sleeps in an inotify read of the
//!   config dir until serve.port is written again (a backend restart, the app opened).
//! - `worker`: what a click asks for, through the API while a backend answers, else through the CLI (`liascape <action>`,
//!   which runs it on the player itself); never both for one click (as Web/ActionForward.cs: once a request was sent, the
//!   backend may have acted). With no backend the menu's state is the CLI's too (`liascape tray-state`), read when the
//!   backend goes, when the menu opens and after a click: the wallpaper and its rotation run on with the app closed.

use std::ffi::CString;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crate::menu::{Cmd, State, Tray};

/// The running backend's address and token
#[derive(Clone)]
pub struct Api {
    pub port: u16,
    pub token: String,
}

pub type Slot = Arc<Mutex<Option<Api>>>;

/// `$XDG_CONFIG_HOME/liascape`, else `~/.config/liascape` (the backend's AppDirs.Config)
pub fn config_dir() -> PathBuf {
    let base = match std::env::var_os("XDG_CONFIG_HOME") {
        Some(x) if !x.is_empty() => PathBuf::from(x),
        _ => PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"),
    };
    base.join("liascape")
}

fn read_api() -> Option<Api> {
    let dir = config_dir();
    let port = std::fs::read_to_string(dir.join("serve.port")).ok()?.trim().parse::<u16>().ok()?;
    let token = std::fs::read_to_string(dir.join("serve.token")).ok()?.trim().to_string();
    (port > 0 && !token.is_empty()).then_some(Api { port, token })
}

// ---- HTTP -----------------------------------------------------------------------------------------------------------

pub enum HttpErr {
    /// nothing reached the backend: the CLI may run it instead
    NotSent(io::Error),
    /// it was sent; what happened is unknown
    Sent(io::Error),
}

fn open(api: &Api) -> io::Result<TcpStream> {
    TcpStream::connect_timeout(&SocketAddr::from(([127, 0, 0, 1], api.port)), Duration::from_secs(1))
}

pub fn request(api: &Api, method: &str, path: &str, body: Option<&str>, timeout: Duration) -> Result<(u16, String), HttpErr> {
    let mut s = open(api).map_err(HttpErr::NotSent)?;
    let body = body.unwrap_or("");
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Liascape-Token: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        api.port,
        api.token,
        body.len()
    );
    s.write_all(format!("{head}{body}").as_bytes()).map_err(HttpErr::NotSent)?;
    s.set_read_timeout(Some(timeout)).map_err(HttpErr::Sent)?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).map_err(HttpErr::Sent)?;
    parse_response(&raw).ok_or_else(|| HttpErr::Sent(io::Error::new(io::ErrorKind::InvalidData, "not an HTTP answer")))
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn parse_response(raw: &[u8]) -> Option<(u16, String)> {
    let end = find(raw, b"\r\n\r\n")?;
    let head = std::str::from_utf8(&raw[..end]).ok()?;
    let mut lines = head.split("\r\n");
    let status = lines.next()?.split_whitespace().nth(1)?.parse().ok()?;
    let chunked = lines.any(|l| {
        l.split_once(':').is_some_and(|(k, v)| k.trim().eq_ignore_ascii_case("transfer-encoding") && v.to_ascii_lowercase().contains("chunked"))
    });
    let body = &raw[end + 4..];
    let body = if chunked { dechunk(body)? } else { body.to_vec() };
    Some((status, String::from_utf8_lossy(&body).into_owned()))
}

fn dechunk(mut b: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    loop {
        let eol = find(b, b"\r\n")?;
        let size_text = std::str::from_utf8(&b[..eol]).ok()?;
        let size = usize::from_str_radix(size_text.split(';').next()?.trim(), 16).ok()?;
        b = &b[eol + 2..];
        if size == 0 {
            return Some(out);
        }
        out.extend_from_slice(b.get(..size)?);
        b = b.get(size + 2..)?;
    }
}

// ---- the /events WebSocket ------------------------------------------------------------------------------------------

struct Ws {
    s: TcpStream,
    buf: Vec<u8>,
}

enum Frame {
    Text(String),
    Ping(Vec<u8>),
    Close,
    Other,
}

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    // SAFETY: getrandom writes at most N bytes into the buffer it is given
    let _ = unsafe { libc::getrandom(b.as_mut_ptr().cast(), N, 0) };
    b
}

fn base64(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::new();
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            s.push(if i <= c.len() { T[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    s
}

impl Ws {
    fn connect(api: &Api) -> io::Result<Ws> {
        let mut s = open(api)?;
        let req = format!(
            "GET /events?token={} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: {}\r\nSec-WebSocket-Version: 13\r\n\r\n",
            api.token,
            api.port,
            base64(&random::<16>())
        );
        s.write_all(req.as_bytes())?;
        s.set_read_timeout(Some(Duration::from_secs(3)))?;
        let mut buf = Vec::new();
        let end = loop {
            if let Some(e) = find(&buf, b"\r\n\r\n") {
                break e;
            }
            let mut chunk = [0u8; 1024];
            let n = s.read(&mut chunk)?;
            if n == 0 || buf.len() > 16 * 1024 {
                return Err(io::Error::new(io::ErrorKind::ConnectionAborted, "no WebSocket answer"));
            }
            buf.extend_from_slice(&chunk[..n]);
        };
        let status = String::from_utf8_lossy(&buf[..end]).split_whitespace().nth(1).unwrap_or("").to_string();
        if status != "101" {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, format!("/events answered {status}")));
        }
        s.set_read_timeout(None)?;
        Ok(Ws { s, buf: buf[end + 4..].to_vec() })
    }

    // At least `n` bytes buffered. A read timeout leaves what arrived in the buffer: the next call goes on from there.
    fn fill(&mut self, n: usize) -> io::Result<()> {
        while self.buf.len() < n {
            let mut chunk = [0u8; 4096];
            let got = self.s.read(&mut chunk)?;
            if got == 0 {
                return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the backend closed the socket"));
            }
            self.buf.extend_from_slice(&chunk[..got]);
        }
        Ok(())
    }

    fn read_frame(&mut self) -> io::Result<Frame> {
        let mut text = Vec::new();
        loop {
            self.fill(2)?;
            let (b0, b1) = (self.buf[0], self.buf[1]);
            let (mut at, mut len) = (2usize, (b1 & 0x7f) as usize);
            if len == 126 {
                self.fill(4)?;
                len = u16::from_be_bytes([self.buf[2], self.buf[3]]) as usize;
                at = 4;
            } else if len == 127 {
                self.fill(10)?;
                len = u64::from_be_bytes(self.buf[2..10].try_into().unwrap()) as usize;
                at = 10;
            }
            let mask = if b1 & 0x80 != 0 { at += 4; Some(at - 4) } else { None };
            if len > 16 << 20 {
                return Err(io::Error::new(io::ErrorKind::InvalidData, "a frame over 16 MiB"));
            }
            self.fill(at + len)?;
            let mut payload: Vec<u8> = self.buf[at..at + len].to_vec();
            if let Some(m) = mask {
                let key = [self.buf[m], self.buf[m + 1], self.buf[m + 2], self.buf[m + 3]];
                payload.iter_mut().enumerate().for_each(|(i, b)| *b ^= key[i % 4]);
            }
            self.buf.drain(..at + len);
            let (fin, op) = (b0 & 0x80 != 0, b0 & 0x0f);
            match op {
                0x8 => return Ok(Frame::Close),
                0x9 => return Ok(Frame::Ping(payload)),
                0xA => return Ok(Frame::Other),
                0x1 | 0x0 => {
                    text.extend_from_slice(&payload);
                    if fin {
                        return Ok(Frame::Text(String::from_utf8_lossy(&text).into_owned()));
                    }
                }
                _ => {
                    if fin {
                        return Ok(Frame::Other);
                    }
                }
            }
        }
    }

    // a client's frame is always masked
    fn send(&mut self, op: u8, payload: &[u8]) -> io::Result<()> {
        let mut f = vec![0x80 | op];
        assert!(payload.len() < 126);
        f.push(0x80 | payload.len() as u8);
        let key = random::<4>();
        f.extend_from_slice(&key);
        f.extend(payload.iter().enumerate().map(|(i, b)| b ^ key[i % 4]));
        self.s.write_all(&f)
    }
}

/// Does this event change what the menu shows? Only these make the tray read /tray again: a download's progress, a
/// library operation or a Steam step never does.
fn wants(event: &str) -> bool {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(event) else { return false };
    match v.get("type").and_then(|t| t.as_str()).unwrap_or("") {
        "wallpaper-changed" | "pause-changed" | "mute-changed" | "settings-changed" | "playlist-changed" | "library-synced"
        | "toggle-loop-current" | "tray-changed" => true,
        // a volume key moved the playing item's own volume
        "library-item-changed" => v.get("payload").is_some_and(|p| p.get("volumeOverride").is_some()),
        _ => false,
    }
}

/// Puts a state (`GET /tray`'s or the CLI's) into the menu; the setting turned off ends the tray (the backend also stops
/// it: this is the case where a start raced the change)
/// `unless` is asked as the state goes in, under the tray's own lock: a CLI's answer never replaces a backend's, and its
/// "off" never ends a tray a backend connected to meanwhile (that backend's own state decides).
fn show(handle: &ksni::blocking::Handle<Tray>, json: &str, from: &str, unless: impl Fn() -> bool) -> bool {
    match serde_json::from_str::<State>(json) {
        Ok(st) if !st.show_tray_icon => {
            if matches!(put(false, unless()), Put::Skip) {
                return false;
            }
            eprintln!("liascape-tray: \"Show a tray icon\" is off: exiting");
            handle.shutdown().wait();
            std::process::exit(0);
        }
        Ok(st) => {
            handle.update(|t| {
                if !unless() {
                    t.state = st
                }
            });
            return true;
        }
        Err(e) => eprintln!("liascape-tray: {from}: {e}"),
    }
    false
}

enum Put {
    Show,
    Exit,
    Skip,
}

/// What a state read does: `superseded` = a newer source (a connected backend) holds the menu.
/// Guard: a_superseded_answer_never_ends_the_tray
fn put(show_tray_icon: bool, superseded: bool) -> Put {
    if superseded {
        Put::Skip
    } else if show_tray_icon {
        Put::Show
    } else {
        Put::Exit
    }
}

fn refresh(handle: &ksni::blocking::Handle<Tray>, api: &Api) -> bool {
    match request(api, "GET", "/tray", None, Duration::from_secs(10)) {
        Ok((200, body)) => return show(handle, &body, "/tray", || false),
        Ok((code, _)) => eprintln!("liascape-tray: /tray answered {code}"),
        Err(HttpErr::NotSent(e) | HttpErr::Sent(e)) => eprintln!("liascape-tray: /tray: {e}"),
    }
    false
}

/// How often a failed read or connect is tried again (1, 2, 4 s apart) before the tray sleeps until the next event or
/// serve.port's next write
const RETRIES: u32 = 3;
fn backoff(failures: u32) -> Duration {
    Duration::from_secs(1 << failures.saturating_sub(1).min(RETRIES))
}

const SETTLE: Duration = Duration::from_millis(150);
const SETTLE_MAX: Duration = Duration::from_secs(1);

/// How a session ended
enum End {
    /// the backend said it is stopping (its close frame): until serve.port is written again, a connect would reach the
    /// same backend still accepting during its stop, and be closed again at once
    Stopping,
    /// the socket broke without a word
    Lost,
}

fn session(handle: &ksni::blocking::Handle<Tray>, api: &Api, mut ws: Ws) -> End {
    // a read the menu waits for: since when, and how often it failed already
    let mut dirty: Option<(Instant, u32)> = (!refresh(handle, api)).then(|| (Instant::now(), 1));
    let again = |failures: u32| (failures < RETRIES).then(|| (Instant::now(), failures + 1));
    // an event's read waits until the burst settles, a second at most; a failed one its backoff
    let limit = |failures: u32| if failures == 0 { SETTLE_MAX } else { backoff(failures) };
    loop {
        // no timeout while nothing waits: the thread sleeps in read() until the backend sends something
        let wait = dirty.map(|(since, f)| {
            let left = limit(f).saturating_sub(since.elapsed()).max(Duration::from_millis(1));
            if f == 0 { SETTLE.min(left) } else { left }
        });
        if ws.s.set_read_timeout(wait).is_err() {
            return End::Lost;
        }
        match ws.read_frame() {
            Ok(Frame::Text(t)) => {
                if wants(&t) {
                    dirty.get_or_insert_with(|| (Instant::now(), 0));
                }
            }
            Ok(Frame::Ping(p)) => {
                if ws.send(0xA, &p).is_err() {
                    return End::Lost;
                }
            }
            Ok(Frame::Close) => {
                // the backend is stopping: answer at once (it waits for this, within its 3 s stop)
                let _ = ws.send(0x8, &[]);
                return End::Stopping;
            }
            Ok(Frame::Other) => {}
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                let failures = dirty.map_or(0, |d| d.1);
                dirty = if refresh(handle, api) { None } else { again(failures) };
            }
            Err(_) => return End::Lost,
        }
        if let Some((since, f)) = dirty
            && since.elapsed() >= limit(f)
        {
            dirty = if refresh(handle, api) { None } else { again(f) };
        }
    }
}

// ---- waiting for a backend: inotify on the config dir ---------------------------------------------------------------

/// An inotify watch of one directory for files appearing in it (created or renamed in, or written and closed)
pub struct Watch {
    fd: i32,
}

impl Watch {
    /// `mask`: which `IN_*` events count
    pub fn new(dir: &Path, mask: u32) -> Option<Watch> {
        let path = CString::new(dir.as_os_str().as_encoded_bytes()).ok()?;
        // SAFETY: plain syscalls on a descriptor this struct owns
        let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
        if fd < 0 {
            return None;
        }
        let wd = unsafe { libc::inotify_add_watch(fd, path.as_ptr(), mask) };
        if wd < 0 {
            unsafe { libc::close(fd) };
            return None;
        }
        Some(Watch { fd })
    }

    /// Whether `file` was written: `block` sleeps until it is, else only what already happened is read
    pub fn written(&self, file: &[u8], block: bool) -> bool {
        let mut seen = false;
        loop {
            let mut pfd = libc::pollfd { fd: self.fd, events: libc::POLLIN, revents: 0 };
            let timeout = if block && !seen { -1 } else { 0 };
            // SAFETY: one pollfd, owned here
            let r = unsafe { libc::poll(&mut pfd, 1, timeout) };
            if r < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            if r <= 0 {
                return seen;
            }
            let mut buf = [0u8; 4096];
            // SAFETY: reads into the buffer above, at most its length
            let n = unsafe { libc::read(self.fd, buf.as_mut_ptr().cast(), buf.len()) };
            if n <= 0 {
                return seen;
            }
            let mut at = 0usize;
            let header = std::mem::size_of::<libc::inotify_event>();
            while at + header <= n as usize {
                // SAFETY: the kernel wrote whole events; the header is read unaligned
                let ev: libc::inotify_event = unsafe { std::ptr::read_unaligned(buf.as_ptr().add(at).cast()) };
                let name = &buf[at + header..at + header + ev.len as usize];
                let name = name.split(|b| *b == 0).next().unwrap_or(&[]);
                if name == file {
                    seen = true;
                }
                at += header + ev.len as usize;
            }
        }
    }
}

/// The event loop (never returns): connected → events; not → asleep until serve.port is written
pub fn events(handle: ksni::blocking::Handle<Tray>, slot: Slot, tx: Sender<Cmd>) -> ! {
    // serve.port is written by a rename (AtomicFile) or in place
    let _ = std::fs::create_dir_all(config_dir());
    let watch = Watch::new(&config_dir(), libc::IN_MOVED_TO | libc::IN_CLOSE_WRITE);
    if watch.is_none() {
        eprintln!("liascape-tray: can't watch {} for the backend: it won't reconnect by itself", config_dir().display());
    }
    let mut failures = 0;
    loop {
        if let Some(w) = &watch {
            w.written(b"serve.port", false);
        }
        if let Some(api) = read_api() {
            match Ws::connect(&api) {
                Ok(ws) => {
                    eprintln!("liascape-tray: connected to the backend (port {})", api.port);
                    *slot.lock().unwrap() = Some(api.clone());
                    failures = 0;
                    let end = session(&handle, &api, ws);
                    *slot.lock().unwrap() = None;
                    eprintln!("liascape-tray: the backend went away: the menu runs the CLI until it is back");
                    if let End::Lost = end {
                        // once more after a breath (a backend that still runs takes it); refused → asleep below
                        thread::sleep(Duration::from_secs(1));
                        continue;
                    }
                }
                // nothing listens there: asleep below; a backend that didn't answer (busy starting) is asked again
                Err(e) if e.kind() != io::ErrorKind::ConnectionRefused => {
                    eprintln!("liascape-tray: /events: {e}");
                    failures += 1;
                    if failures <= RETRIES {
                        thread::sleep(backoff(failures));
                        continue;
                    }
                }
                Err(_) => {}
            }
        }
        failures = 0;
        let _ = tx.send(Cmd::Refresh);
        match &watch {
            Some(w) => {
                w.written(b"serve.port", true);
            }
            None => thread::park(),
        }
    }
}

// ---- what a click asks for ------------------------------------------------------------------------------------------

pub struct Opts {
    pub launcher: Option<String>,
    pub cli: Option<String>,
    pub cli_args: Vec<String>,
}

fn route(cmd: &Cmd) -> Option<(&'static str, String)> {
    Some(match cmd {
        Cmd::Action(n) => ("/action", serde_json::json!({ "name": n }).to_string()),
        Cmd::VolumeBy(d) => ("/volume", serde_json::json!({ "delta": d }).to_string()),
        Cmd::Apply(p) => ("/apply", serde_json::json!({ "path": p }).to_string()),
        Cmd::PlayNamed(n) => ("/playlist/play-named", serde_json::json!({ "name": n }).to_string()),
        Cmd::Open(_) | Cmd::Refresh | Cmd::Quit => return None,
    })
}

fn cli_words(cmd: &Cmd) -> Vec<String> {
    match cmd {
        Cmd::Action(n) => vec![n.to_string()],
        Cmd::VolumeBy(d) => vec![if *d > 0 { "volume-up" } else { "volume-down" }.into()],
        Cmd::Apply(p) => vec!["apply".into(), p.clone()],
        Cmd::PlayNamed(n) => vec!["play-playlist".into(), n.clone()],
        Cmd::Refresh => vec!["tray-state".into()],
        Cmd::Open(_) | Cmd::Quit => vec![],
    }
}

// a child that outlives the tray (the app), in its own session; reaped by a thread that sleeps in wait()
fn detached(mut c: Command) -> io::Result<()> {
    c.stdin(Stdio::null());
    // SAFETY: setsid is async-signal-safe
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = c.spawn()?;
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// With no backend: the menu shows what the CLI reads from the player. Skipped while one is connected (its events keep the
/// menu right), also when it came meanwhile.
fn cli_state(handle: &ksni::blocking::Handle<Tray>, slot: &Slot, opts: &Opts) {
    let connected = || slot.lock().unwrap().is_some();
    let Some(exe) = &opts.cli else { return };
    if connected() {
        return;
    }
    let out = Command::new(exe).args(&opts.cli_args).args(cli_words(&Cmd::Refresh)).stdin(Stdio::null()).stderr(Stdio::inherit()).output();
    match out {
        Ok(o) if !connected() => {
            // its last line: a library may print above it
            let text = String::from_utf8_lossy(&o.stdout).into_owned();
            if let Some(json) = text.lines().rev().find(|l| l.starts_with('{')) {
                show(handle, json, "tray-state", connected);
            }
        }
        Ok(_) => {}
        Err(e) => eprintln!("liascape-tray: couldn't run the CLI: {e}"),
    }
}

pub fn worker(rx: Receiver<Cmd>, handle: ksni::blocking::Handle<Tray>, slot: Slot, opts: Opts) {
    for cmd in rx {
        match &cmd {
            Cmd::Quit => {
                eprintln!("liascape-tray: Quit");
                // the bar's Event call is answered once the click's closure returns, on the D-Bus thread: leaving at
                // once would drop that answer (a NoReply error in the bar's log)
                thread::sleep(Duration::from_millis(100));
                handle.shutdown().wait();
                std::process::exit(0);
            }
            Cmd::Refresh => cli_state(&handle, &slot, &opts),
            Cmd::Open(token) => {
                let Some(l) = &opts.launcher else { continue };
                let mut c = Command::new(l);
                if let Some(t) = token {
                    c.env("XDG_ACTIVATION_TOKEN", t);
                }
                if let Err(e) = detached(c) {
                    eprintln!("liascape-tray: couldn't open Liascape: {e}");
                }
            }
            _ => {
                let (path, body) = route(&cmd).expect("a routed command");
                let api = slot.lock().unwrap().clone();
                let sent = match &api {
                    Some(a) => request(a, "POST", path, Some(&body), Duration::from_secs(30)),
                    None => Err(HttpErr::NotSent(io::Error::new(io::ErrorKind::NotConnected, "no backend"))),
                };
                match sent {
                    Ok((code, answer)) if code >= 400 => eprintln!("liascape-tray: {path} answered {code}: {answer}"),
                    Ok(_) => {}
                    Err(HttpErr::Sent(e)) => eprintln!("liascape-tray: {path}: {e} (not run again through the CLI)"),
                    Err(HttpErr::NotSent(_)) => match &opts.cli {
                        Some(exe) => {
                            let words = cli_words(&cmd);
                            // the CLI steps by 5: a volume change runs it once per step
                            let runs = match &cmd {
                                Cmd::VolumeBy(d) => (d.abs() + 4) / 5,
                                _ => 1,
                            };
                            for _ in 0..runs {
                                match Command::new(exe).args(&opts.cli_args).args(&words).stdin(Stdio::null()).status() {
                                    Ok(st) if !st.success() => eprintln!("liascape-tray: `liascape {}` failed ({st})", words.join(" ")),
                                    Ok(_) => {}
                                    Err(e) => eprintln!("liascape-tray: couldn't run the CLI: {e}"),
                                }
                            }
                            cli_state(&handle, &slot, &opts);
                        }
                        None => eprintln!("liascape-tray: no backend and no CLI: {path} not run"),
                    },
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_superseded_answer_never_ends_the_tray() {
        // the CLI's "off" read just before a backend connected: the backend's own state decides, not this one
        assert!(matches!(put(false, true), Put::Skip));
        assert!(matches!(put(true, true), Put::Skip));
        assert!(matches!(put(false, false), Put::Exit));
        assert!(matches!(put(true, false), Put::Show));
    }

    #[test]
    fn a_chunked_answer_reads_whole() {
        let raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\n{\"a\"\r\n3\r\n:1}\r\n0\r\n\r\n";
        assert_eq!(parse_response(raw), Some((200, "{\"a\":1}".to_string())));
        let plain = b"HTTP/1.1 409 Conflict\r\nContent-Length: 2\r\n\r\n{}";
        assert_eq!(parse_response(plain), Some((409, "{}".to_string())));
    }

    #[test]
    fn base64_pads() {
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
    }

    #[test]
    fn only_events_that_change_the_menu_count() {
        assert!(wants(r#"{"type":"wallpaper-changed","payload":{"path":"/x"}}"#));
        assert!(wants(r#"{"type":"tray-changed","payload":{}}"#));
        assert!(wants(r#"{"type":"library-item-changed","payload":{"path":"/x","volumeOverride":40}}"#));
        assert!(!wants(r#"{"type":"library-item-changed","payload":{"path":"/x","loudnessLufs":-20}}"#));
        assert!(!wants(r#"{"type":"download-progress","payload":{"id":"1","value":0.5}}"#));
        assert!(!wants("not json"));
    }
}
