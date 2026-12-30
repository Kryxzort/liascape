//! `liascape-scene-worker --fd N --parent-pid P [--stub]` — renders one WE scene for liascape-player in its
//! own process (`docs/player/modules/scene-worker.md`). Spawned by
//! `worker::WorkerHost`, never by hand: fd `N` is its end of a `SOCK_SEQPACKET` socketpair
//! (`worker::proto`), `P` the compositor's pid.
//!
//! First thing: `PR_SET_PDEATHSIG(SIGKILL)`, then `getppid() == P` (the parent may have died
//! before the prctl) — a compositor killed outright never leaves a worker behind. Then a soft
//! `RLIMIT_CORE` of 1 (`skip_core_handler`: a crashing scene never reaches systemd-coredump /
//! a desktop crash popup; `LIASCAPE_SCENE_WORKER_COREDUMP=1` opts out).
//!
//! `--stub` (tests): no GPU, no scene — answers `Hello`/`Ping`/`Tick`, logs each `Start`'s
//! position, scripted by `LIASCAPE_SCENE_WORKER_TEST` (comma-separated): `crash_after_ms:N` (prints
//! `stub: crashing` to stderr, then `abort()`), `hang_after_ms:N` (stops answering),
//! `exit_code:N` (exit with N — at `crash_after_ms` if given, else right after `Hello`),
//! `ignore_quit` (ignores `Quit` and EOF; only SIGKILL ends it), `spam_stderr:N` (N stderr
//! lines after `Hello`), `ring:N` (announce N slots on `Start`, frame each tick into a free one,
//! hold the newest tick while the host has them all — the renderer's slot starvation),
//! `freeze_after_ms:N` + `freeze_ms:M` (N ms after `Hello` stop reading for M ms, then carry on),
//! `start_busy_ms:N` / `start_sleep_ms:N` (before `Hello`, spend N ms on the CPU / asleep: a slow
//! start that makes progress, and one that is stuck), `first_fault_ms:N` / `first_busy_ms:N` (right
//! after `Hello`, N ms paging a file in from disk / on the CPU before reading anything: a first
//! render held up by a busy disk, and one that spins), `load_stall:<path>` (the first stub to create
//! `<path>` stalls at its `Start`: pings answered, nothing else, no CPU), `load_busy_ms:N` (each
//! `Start` is a load N ms on the CPU, pings answered, then `stub: loaded`).
//!
//! Without `--stub`: the renderer — the NVIDIA shader cache directory created if
//! `__GL_SHADER_DISK_CACHE_PATH` names a missing one (`gfx::shader_cache`; `--lwe-smoke` and
//! `--shader-sweep` do it too), then a surfaceless EGL context at LOW priority, a
//! 3-slot ring exported as dmabufs (`ring.rs`), one frame per `Tick` into a free slot, an
//! acquire fence (`sync: fence`) or a CPU wait on its own `sync_file` (`sync: fdpoll`, env
//! `LIASCAPE_SCENE_SYNC=fdpoll` or no `EGL_ANDROID_native_fence_sync`). It renders a real WE scene
//! through LWE's core (`render.rs`, feature `lwe`) or, in tests, the synthetic pattern
//! (`synthetic.rs`, gated by `LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES=1`).
//!
//! Two threads: the renderer (this one — GL, the ring, LWE) and `lia-scene-proto`, which
//! reads the socket and hands messages over; while the renderer is inside a load + build (up to
//! seconds for a cold LWE build) the protocol thread answers `Ping`s itself, so a slow load is
//! never read as a hang (bounded: `LIASCAPE_SCENE_LOAD_TIMEOUT_MS`, default 30 s).
//!
//! A third, `lia-scene-audio` (`audio.rs`; started only once the scene turns out to have a
//! sound — at its load, or when a `startsilent` sound first plays; a soundless scene has none):
//! the scene's sound as a PipeWire stream
//! on the player bus — pulled from LWE (or the synthetic tone), time-stretched to the scene's
//! speed (`stretch.rs`), gated and gained in dB. The protocol thread applies `Gain`, `Paused`,
//! `NoAudio`, `Route` and `Speed` to it directly; a quit waits until the stream is silent.
//!
//! `--lwe-smoke <scene dir> --assets <dir> --out <dir> [--seconds S] [--audio-dump S]`
//! (feature `lwe`): a diagnostic outside the protocol — renders a real scene through LWE's core
//! offscreen, writes two PNGs, prints one JSON line (`lwe.rs`); `--audio-dump` also writes its
//! sound and the time stretch's 0.5×/1.5× output as raw F32. Frames are paced to the wall clock
//! (video textures decode beside the render) unless `--unpaced`.
//!
//! **Ending.** Every way out once a scene may be live is `_exit`, never `exit`: `exit` runs the
//! NVIDIA EGL driver's exit handler, which tears the driver down under LWE's video threads (its
//! FFmpeg decoders, still decoding), and they segfault in it. Nothing here needs an exit
//! handler. Log lines go through [`elog!`] (a failed `eprintln!` panics, and the compositor closes
//! our stderr when it stops us), and a panic ends the process at once ([`exit_on_panic`]).

/// `eprintln!` that never panics. The compositor closes the worker's stderr pipe the moment it
/// stops it, so a line written after that (an LWE GL error at the end of the frame in flight) fails
/// with EPIPE, and `eprintln!` turns that into a panic on the render thread.
macro_rules! elog {
    ($($t:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($t)*);
    }};
}

mod audio;
mod gputimer;
#[cfg(feature = "lwe")]
mod lwe;
#[cfg(feature = "lwe")]
mod media;
#[cfg(feature = "lwe")]
mod render;
mod prewarm;
mod ring;
mod stretch;
mod synthetic;

use std::io::Write;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use liascape_player::gfx::{Gfx, OffscreenOpts, Priority, shader_cache};
use liascape_player::scene::cover_size;
use liascape_player::scene::synthetic::{Fail, Pattern, SyntheticSpec, input_level};
use liascape_player::worker::proto::{self, FromWorker, ToWorker};

/// `LIASCAPE_SCENE_WORKER_TEST`'s knobs (also honoured by the synthetic renderer's spec).
#[derive(Debug, Default, Clone)]
struct Knobs {
    crash_after_ms: Option<u64>,
    hang_after_ms: Option<u64>,
    exit_code: Option<i32>,
    ignore_quit: bool,
    spam_stderr: u32,
    /// `ring:N` (stub): announce a ring of N slots on `Start` and frame each tick into a free
    /// one, holding the newest tick while every slot is with the host — the renderer's
    /// slot starvation, without a GPU.
    ring: u8,
    /// `freeze_after_ms:N` + `freeze_ms:M` (stub): N ms after `Hello` stop reading for M ms
    /// (as if blocked in the driver by a GPU-wide stall), then carry on.
    freeze_after_ms: Option<u64>,
    freeze_ms: u64,
    /// `start_busy_ms:N` / `start_sleep_ms:N` (stub): before `Hello`, N ms on the CPU / asleep.
    start_busy_ms: u64,
    start_sleep_ms: u64,
    /// `first_fault_ms:N` / `first_busy_ms:N` (stub): right after `Hello`, N ms of major page
    /// faults / on the CPU before reading anything.
    first_fault_ms: u64,
    first_busy_ms: u64,
    /// `load_stall:<path>` (stub): the first stub to create `<path>` stalls at its `Start` as a
    /// load blocked on a lock would — pings answered (the `LoadGate`'s cover), nothing else, no
    /// CPU — until it is killed; every later one plays (a stalled adopted spare, and the fresh
    /// worker that replaces it).
    load_stall: Option<String>,
    /// `load_busy_ms:N` (stub): each `Start` is a load N ms on the CPU (another thread), pings
    /// answered meanwhile, then `stub: loaded` is logged — a slow load that makes progress.
    load_busy_ms: u64,
    /// `prewarm_sleep_ms:N`: a `--prewarm` sleeps N ms before its build (a prewarm still running
    /// when something needs the machine).
    prewarm_sleep_ms: u64,
}

impl Knobs {
    fn parse(s: &str) -> Knobs {
        let mut k = Knobs::default();
        for item in s.split(',').map(str::trim).filter(|i| !i.is_empty()) {
            let (key, val) = item.split_once(':').unwrap_or((item, ""));
            match key {
                "crash_after_ms" => k.crash_after_ms = val.parse().ok(),
                "hang_after_ms" => k.hang_after_ms = val.parse().ok(),
                "exit_code" => k.exit_code = val.parse().ok(),
                "ignore_quit" => k.ignore_quit = true,
                "spam_stderr" => k.spam_stderr = val.parse().unwrap_or(0),
                "ring" => k.ring = val.parse().unwrap_or(0),
                "freeze_after_ms" => k.freeze_after_ms = val.parse().ok(),
                "freeze_ms" => k.freeze_ms = val.parse().unwrap_or(0),
                "start_busy_ms" => k.start_busy_ms = val.parse().unwrap_or(0),
                "start_sleep_ms" => k.start_sleep_ms = val.parse().unwrap_or(0),
                "first_fault_ms" => k.first_fault_ms = val.parse().unwrap_or(0),
                "first_busy_ms" => k.first_busy_ms = val.parse().unwrap_or(0),
                "load_stall" => k.load_stall = Some(val.to_string()),
                "load_busy_ms" => k.load_busy_ms = val.parse().unwrap_or(0),
                "prewarm_sleep_ms" => k.prewarm_sleep_ms = val.parse().unwrap_or(0),
                other => warn(&format!("unknown LIASCAPE_SCENE_WORKER_TEST knob {other:?}")),
            }
        }
        k
    }
}

fn warn(line: &str) {
    let _ = writeln!(std::io::stderr(), "liascape-scene-worker: {line}");
}

fn usage() -> ! {
    warn("usage: liascape-scene-worker --fd N --parent-pid P [--stub] (spawned by liascape-player)");
    std::process::exit(2)
}

fn main() {
    exit_on_panic();
    // a diagnostic, not part of the protocol: render a real scene through LWE's core offscreen
    #[cfg(feature = "lwe")]
    if std::env::args().nth(1).as_deref() == Some("--lwe-smoke") {
        shader_cache::ensure_from_env(); // as in `run_renderer`: before the GL context
        lwe::smoke(&std::env::args().skip(1).collect::<Vec<_>>());
    }
    #[cfg(feature = "lwe")]
    if std::env::args().nth(1).as_deref() == Some("--shader-sweep") {
        shader_cache::ensure_from_env(); // as in `run_renderer`: before the GL context
        lwe::shader_sweep(&std::env::args().skip(1).collect::<Vec<_>>());
    }
    // the player's prewarm (`worker::prewarm`): one build into the shader caches, then exit
    if std::env::args().nth(1).as_deref() == Some("--prewarm") {
        let knobs = Knobs::parse(&std::env::var("LIASCAPE_SCENE_WORKER_TEST").unwrap_or_default());
        prewarm::run(&std::env::args().skip(1).collect::<Vec<_>>(), &knobs);
    }
    // `liascape-player scene-check` asks what this build can render.
    if std::env::args().nth(1).as_deref() == Some("--features") {
        let mut f = vec!["stub", "synthetic"];
        if cfg!(feature = "lwe") {
            f.push("lwe");
        }
        println!("{}", serde_json::json!(f));
        std::process::exit(0);
    }
    let mut fd: Option<i32> = None;
    let mut parent: Option<i32> = None;
    let mut stub = false;
    let mut preload = PreloadArgs::default();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--fd" => fd = args.next().and_then(|v| v.parse().ok()),
            "--parent-pid" => parent = args.next().and_then(|v| v.parse().ok()),
            "--stub" => stub = true,
            "--preload" => preload.path = args.next(),
            "--preload-assets" => preload.assets_dir = args.next(),
            "--preload-steam" => preload.steam_dir = args.next(),
            _ => usage(),
        }
    }
    let (Some(fd), Some(parent)) = (fd, parent) else {
        usage()
    };
    unsafe {
        libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
        if libc::getppid() != parent {
            warn(&format!("parent {parent} is already gone"));
            std::process::exit(3);
        }
        // Nothing this process starts (LWE's helpers) may hold the socket: EOF is the crash
        // signal the compositor relies on.
        libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC);
    }
    skip_core_handler();
    let sock = unsafe { OwnedFd::from_raw_fd(fd) };
    let knobs = Knobs::parse(&std::env::var("LIASCAPE_SCENE_WORKER_TEST").unwrap_or_default());
    if stub {
        run_stub(sock, knobs)
    }
    run_renderer(sock, knobs, preload)
}

/// `--preload <scene> --preload-assets <dir> [--preload-steam <dir>]`: the `Start` the host will
/// send after `Hello` (`worker::preload_args`), so its project load can begin before the EGL
/// context exists. The `Start` stays the authority: a preload it doesn't match is discarded.
#[derive(Debug, Default, Clone, PartialEq)]
struct PreloadArgs {
    path: Option<String>,
    assets_dir: Option<String>,
    steam_dir: Option<String>,
}

/// A running [`render::preload`] and what it loads.
#[cfg(feature = "lwe")]
struct Preload {
    args: PreloadArgs,
    tid: Arc<std::sync::atomic::AtomicI32>,
    handle: std::thread::JoinHandle<Result<render::Project, String>>,
}

#[cfg(feature = "lwe")]
impl Preload {
    fn start(args: PreloadArgs) -> Option<Preload> {
        let path = args.path.clone()?;
        let tid = Arc::new(std::sync::atomic::AtomicI32::new(0));
        let handle = render::preload(
            path.into(),
            args.assets_dir.clone().map(Into::into),
            args.steam_dir.clone().map(Into::into),
            tid.clone(),
        )
        .map_err(|e| warn(&format!("start the preload thread: {e}")))
        .ok()?;
        Some(Preload { args, tid, handle })
    }
}

fn send(sock: &OwnedFd, m: &FromWorker) {
    let _ = proto::send(sock.as_fd(), m, &[]);
}

fn hello(sock: &OwnedFd, features: &[&str], sync: &str) {
    send(
        sock,
        &FromWorker::Hello {
            protocol: proto::PROTOCOL,
            pid: std::process::id(),
            features: features.iter().map(|f| f.to_string()).collect(),
            sync: sync.into(),
        },
    );
}

/// A panic ends the worker at once, from the panicking thread, with Rust's exit code 101 (the
/// default hook prints it first). Unwinding the render thread would drop the live scene under
/// LWE's video threads and then `exit` (module doc § Ending): the drop can hang until the
/// compositor's SIGKILL, and the exit handlers crash those threads. A panic on another thread ends
/// the process too: the compositor reads the EOF as a crash and restarts the scene, where a dead
/// audio or protocol thread would have left it limping. Guard:
/// `tests/scene.rs::real_worker_with_video_textures_ends_cleanly`.
fn exit_on_panic() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        unsafe { libc::_exit(101) }
    }));
}

/// A scene that crashes LWE is an expected, handled event (the host restarts it, then marks it
/// broken with a crash record + log tail) — not a desktop crash alert. Soft `RLIMIT_CORE` 1
/// (never above the hard limit) makes the kernel skip a piped `core_pattern`: no
/// systemd-coredump, no DrKonqi notification per crash (a few broken scenes can crash
/// many times). `LIASCAPE_SCENE_WORKER_COREDUMP=1` keeps the inherited limit (debugging LWE).
fn skip_core_handler() {
    if std::env::var("LIASCAPE_SCENE_WORKER_COREDUMP").is_ok_and(|v| v == "1") {
        return;
    }
    unsafe {
        let mut cur = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        if libc::getrlimit(libc::RLIMIT_CORE, &mut cur) == 0 {
            let one = libc::rlimit {
                rlim_cur: 1.min(cur.rlim_max),
                rlim_max: cur.rlim_max,
            };
            libc::setrlimit(libc::RLIMIT_CORE, &one);
        }
    }
}

/// `abort()` (SIGABRT, no core: `RLIMIT_CORE` 1 skips a piped `core_pattern` — no
/// systemd-coredump, no desktop crash popup), or `exit(code)`.
fn crash(code: Option<i32>) -> ! {
    match code {
        Some(c) => {
            let _ = writeln!(std::io::stderr(), "stub: exiting with code {c}");
            std::process::exit(c)
        }
        None => {
            let _ = writeln!(std::io::stderr(), "stub: crashing");
            unsafe {
                let one = libc::rlimit {
                    rlim_cur: 1,
                    rlim_max: 1,
                };
                libc::setrlimit(libc::RLIMIT_CORE, &one);
            }
            std::process::abort()
        }
    }
}

fn hang() -> ! {
    let _ = writeln!(std::io::stderr(), "stub: hanging");
    loop {
        std::thread::sleep(Duration::from_secs(3600));
    }
}

/// Poll `fd` for input until `timeout` (`None` = forever). EINTR counts as a wake.
fn wait_readable(fd: i32, timeout: Option<Duration>) {
    let mut p = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    let ms = timeout.map_or(-1, |t| t.as_millis().min(i32::MAX as u128) as i32);
    unsafe { libc::poll(&mut p, 1, ms) };
}

/// The file `first_fault_ms` pages, written and synced on a real disk. The test runs' scratch lives in RAM
/// (`/dev/shm`, `scripts/test-tmp.sh`), and a tmpfs page is never read from disk: no major fault, so
/// the host would see a stub that makes no progress and call it hung. Tries the temp folder, then
/// `/var/tmp`, then the folder of this binary (a build tree on disk), in turn: a folder on tmpfs, one
/// that can't be written (read-only, full) or an existing name falls through to the next. The name is
/// unique per run and made with `O_EXCL`, so a file or symlink planted in a shared folder is never followed.
fn fault_file() -> Option<(std::fs::File, std::path::PathBuf)> {
    use std::os::unix::ffi::OsStrExt;
    const TMPFS_MAGIC: u64 = 0x0102_1994;
    const RAMFS_MAGIC: u64 = 0x8584_58f6;
    let ram = |d: &std::path::Path| {
        let Ok(c) = std::ffi::CString::new(d.as_os_str().as_bytes()) else {
            return true;
        };
        let mut st: libc::statfs = unsafe { std::mem::zeroed() };
        let ok = unsafe { libc::statfs(c.as_ptr(), &mut st) } == 0;
        !ok || matches!(st.f_type as u64, TMPFS_MAGIC | RAMFS_MAGIC)
    };
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let name = format!("liascape-stub-fault-{}-{nanos}", std::process::id());
    let mut dirs = vec![std::env::temp_dir(), std::path::PathBuf::from("/var/tmp")];
    dirs.extend(std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())));
    for dir in dirs {
        if ram(&dir) {
            continue;
        }
        let path = dir.join(&name);
        let Ok(mut f) = std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&path)
        else {
            continue;
        };
        if f.write_all(&vec![1u8; FAULT_LEN]).and_then(|()| f.sync_all()).is_ok() {
            return Some((f, path));
        }
        let _ = std::fs::remove_file(&path);
    }
    None
}

const FAULT_LEN: usize = 4 << 20;

/// `first_fault_ms` (stub): page a private 4 MiB file in from disk again and again for `ms` —
/// the whole file dropped from this mapping and the page cache, then one page read: a major fault
/// each time, like a cold start's on a busy disk (the host's start grace counts them).
///
/// The drop covers the whole file because the page cache may hold it in large folios (btrfs does,
/// up to 256 KiB): `POSIX_FADV_DONTNEED` evicts only folios its range covers entirely, so a
/// page-sized drop evicts nothing there and every read is a minor fault the host rightly doesn't
/// count. `MADV_RANDOM` stops readahead from turning each fault into a read of the whole file, and
/// the pause keeps the disk load light: the host only needs one fault per third of a hang timeout.
fn fault_in(ms: u64) {
    if ms == 0 {
        return;
    }
    const LEN: usize = FAULT_LEN;
    let Some((f, path)) = fault_file() else {
        return warn("first_fault_ms: can't write the fault file on a disk");
    };
    let _ = std::fs::remove_file(&path);
    use std::os::fd::AsRawFd;
    let fd = f.as_raw_fd();
    let page = 4096;
    let t = Instant::now();
    unsafe {
        let m = libc::mmap(std::ptr::null_mut(), LEN, libc::PROT_READ, libc::MAP_SHARED, fd, 0);
        if m == libc::MAP_FAILED {
            return warn("first_fault_ms: mmap failed");
        }
        libc::madvise(m, LEN, libc::MADV_RANDOM);
        let mut off = 0;
        while t.elapsed() < Duration::from_millis(ms) {
            libc::madvise(m, LEN, libc::MADV_DONTNEED);
            libc::posix_fadvise(fd, 0, 0, libc::POSIX_FADV_DONTNEED);
            std::ptr::read_volatile((m as *const u8).add(off));
            off = (off + page) % LEN;
            std::thread::sleep(Duration::from_millis(1));
        }
        libc::munmap(m, LEN);
    }
}

fn run_stub(sock: OwnedFd, k: Knobs) -> ! {
    let spin = |ms: u64| {
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(ms) {
            std::hint::spin_loop();
        }
    };
    spin(k.start_busy_ms);
    std::thread::sleep(Duration::from_millis(k.start_sleep_ms));
    hello(&sock, &["stub"], "none");
    fault_in(k.first_fault_ms);
    spin(k.first_busy_ms);
    {
        let mut err = std::io::stderr().lock();
        for i in 0..k.spam_stderr {
            let _ = writeln!(err, "stub: spam line {i}");
        }
    }
    if k.crash_after_ms.is_none()
        && let Some(c) = k.exit_code
    {
        crash(Some(c));
    }
    let t0 = Instant::now();
    let mut sock = Some(sock);
    // `ring`: (slot id, held by the host); the newest tick waiting for a free slot.
    let mut ring: Vec<(u8, bool)> = Vec::new();
    let mut pending: Option<(u64, f64)> = None;
    let mut freeze_at = k.freeze_after_ms;
    loop {
        let el = t0.elapsed();
        if k.crash_after_ms
            .is_some_and(|c| el >= Duration::from_millis(c))
        {
            crash(k.exit_code);
        }
        if k.hang_after_ms
            .is_some_and(|h| el >= Duration::from_millis(h))
        {
            hang();
        }
        if freeze_at.is_some_and(|f| el >= Duration::from_millis(f)) {
            freeze_at = None;
            let _ = writeln!(std::io::stderr(), "stub: frozen for {} ms", k.freeze_ms);
            std::thread::sleep(Duration::from_millis(k.freeze_ms));
        }
        let next = [k.crash_after_ms, k.hang_after_ms, freeze_at]
            .into_iter()
            .flatten()
            .map(|ms| Duration::from_millis(ms).saturating_sub(el))
            .min();
        let Some(s) = sock.as_ref() else {
            // EOF with ignore_quit: nothing to read any more, only the knobs' deadlines.
            std::thread::sleep(next.unwrap_or(Duration::from_secs(3600)));
            continue;
        };
        wait_readable(s.as_raw_fd(), next);
        loop {
            match proto::recv::<ToWorker>(s.as_fd()) {
                Ok(Some((m, _fds))) => match m {
                    ToWorker::Ping { seq } => send(s, &FromWorker::Pong { seq }),
                    ToWorker::Tick { seq, t, .. } if k.ring > 0 => pending = Some((seq, t)),
                    ToWorker::Tick { seq, t, .. } => send(
                        s,
                        &FromWorker::Frame {
                            slot: 0,
                            seq,
                            t,
                            gpu_ms: None,
                        },
                    ),
                    ToWorker::Release { slot } => {
                        if let Some(r) = ring.iter_mut().find(|r| r.0 == slot) {
                            r.1 = false;
                        }
                    }
                    ToWorker::Start { position, .. } => {
                        send(
                            s,
                            &FromWorker::Log {
                                level: "info".into(),
                                line: format!("stub: start position {position}"),
                            },
                        );
                        if let Some(flag) = &k.load_stall
                            && std::fs::OpenOptions::new()
                                .write(true)
                                .create_new(true)
                                .open(flag)
                                .is_ok()
                        {
                            stall_load(s)
                        }
                        if k.load_busy_ms > 0 {
                            busy_load(s, k.load_busy_ms);
                        }
                        if ring.is_empty() {
                            for slot in 0..k.ring {
                                ring.push((slot, false));
                                send(
                                    s,
                                    &FromWorker::Buffer {
                                        slot,
                                        w: 64,
                                        h: 64,
                                        fourcc: 0x3432_4241,
                                        modifier: 0,
                                        planes: Vec::new(),
                                    },
                                );
                            }
                        }
                    }
                    ToWorker::Quit if !k.ignore_quit => std::process::exit(0),
                    _ => {}
                },
                Ok(None) => break,
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    if !k.ignore_quit {
                        std::process::exit(0);
                    }
                    sock = None;
                    break;
                }
                Err(e) => warn(&format!("bad message: {e}")),
            }
        }
        if let (Some((seq, t)), Some(s)) = (pending, sock.as_ref())
            && let Some(r) = ring.iter_mut().find(|r| !r.1)
        {
            r.1 = true;
            pending = None;
            send(
                s,
                &FromWorker::Frame {
                    slot: r.0,
                    seq,
                    t,
                    gpu_ms: None,
                },
            );
        }
    }
}

/// The stub's `load_busy_ms`: `ms` on the CPU on another thread while pings are answered here.
fn busy_load(sock: &OwnedFd, ms: u64) {
    let worker = std::thread::spawn(move || {
        let t = Instant::now();
        while t.elapsed() < Duration::from_millis(ms) {
            std::hint::spin_loop();
        }
    });
    while !worker.is_finished() {
        wait_readable(sock.as_raw_fd(), Some(Duration::from_millis(5)));
        loop {
            match proto::recv::<ToWorker>(sock.as_fd()) {
                Ok(Some((ToWorker::Ping { seq }, _))) => send(sock, &FromWorker::Pong { seq }),
                Ok(Some((ToWorker::Quit, _))) => std::process::exit(0),
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => std::process::exit(0),
                Err(_) => {}
            }
        }
    }
    send(
        sock,
        &FromWorker::Log {
            level: "info".into(),
            line: "stub: loaded".into(),
        },
    );
}

/// The stub's `load_stall`: answer pings, ignore the rest, never return (killed by the host).
fn stall_load(sock: &OwnedFd) -> ! {
    let _ = writeln!(std::io::stderr(), "stub: load stalled");
    loop {
        wait_readable(sock.as_raw_fd(), None);
        loop {
            match proto::recv::<ToWorker>(sock.as_fd()) {
                Ok(Some((ToWorker::Ping { seq }, _))) => send(sock, &FromWorker::Pong { seq }),
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => std::process::exit(0),
                Err(_) => {}
            }
        }
    }
}

/// Slots in the ring (`docs/player/spikes/dmabuf.md` §2: 3 never stalled below GPU saturation).
const RING_SLOTS: u8 = 3;

/// How long a load + build is covered unconditionally while the reader thread answers pings
/// for the renderer (`LIASCAPE_SCENE_LOAD_TIMEOUT_MS`). A cold LWE build took up to 2.8 s, a
/// heavy scene 6 s quiet. Past it the load stays covered only while it makes progress (below);
/// once it doesn't, the pings go to the (stuck) renderer, so the compositor's heartbeat sees a
/// hang.
const LOAD_TIMEOUT: Duration = Duration::from_secs(30);

/// Past [`LOAD_TIMEOUT`] a load is covered while the renderer thread got CPU time within the
/// last `timeout / LOAD_PROGRESS_DIV` (10 s by default), up to `LOAD_TIMEOUT_MAX_FACTOR ×
/// timeout` (120 s) in all. Measured on a corpus under load: a heavy scene's build is this one
/// thread on the CPU (3.5–4.9 s of it, whatever the load); with the CPU saturated it waits in
/// the run queue — LWE's core alone took 21 s at 3 runnable threads per CPU and 28 s at 5
/// (13.9 s queued) — a load starved, not hung, which a fixed 30 s kills as hung, restarts (from
/// scratch, as starved) and breaks after 3 restarts. A deadlocked load sleeps (its thread's CPU
/// time stops); a starved one keeps getting slices (its longest gap measured: 1.3 s at 5 per
/// CPU, against the 10 s window); a load spinning forever is still bounded by the cap.
const LOAD_PROGRESS_DIV: u32 = 3;
const LOAD_TIMEOUT_MAX_FACTOR: u32 = 4;

/// The longest a quit waits for an audible stream to fade out (its gate takes 30 ms; a stalled
/// graph never holds the exit for longer).
const QUIT_FADE_MAX: Duration = Duration::from_millis(200);
/// How long a sound that started after the load waits for the compositor's gain
/// (`Renderer::watch_sound`); its answer takes a loop iteration, well under a frame.
const GAIN_WAIT: Duration = Duration::from_millis(250);

/// What the protocol (reader) thread knows about the renderer: whether it is inside a load,
/// and whether that load is still making progress.
struct LoadGate {
    t0: Instant,
    /// ms since `t0` + 1 when the current load started; 0 = not loading.
    since: AtomicU64,
    timeout: Duration,
    /// The loading thread's `/proc/self/task/<tid>/schedstat` (its CPU time, ns, first field):
    /// the renderer's, or the preload's while the renderer waits for it ([`watch`](Self::watch)).
    schedstat: std::sync::Mutex<Option<std::fs::File>>,
    /// The renderer (the thread that made the gate).
    #[cfg_attr(not(feature = "lwe"), allow(dead_code))]
    renderer_tid: i32,
    /// Its CPU time when last read, and when (ms since `t0`) it last advanced.
    last_run_ns: AtomicU64,
    progress_at: AtomicU64,
}

impl LoadGate {
    /// Made on the renderer (main) thread: it watches the calling thread's CPU time.
    fn new() -> LoadGate {
        let timeout = std::env::var("LIASCAPE_SCENE_LOAD_TIMEOUT_MS")
            .ok()
            .and_then(|v| v.parse().ok())
            .map_or(LOAD_TIMEOUT, Duration::from_millis);
        let tid = unsafe { libc::gettid() };
        LoadGate {
            t0: Instant::now(),
            since: AtomicU64::new(0),
            timeout,
            schedstat: std::sync::Mutex::new(Self::open_schedstat(tid)),
            renderer_tid: tid,
            last_run_ns: AtomicU64::new(0),
            progress_at: AtomicU64::new(0),
        }
    }

    fn open_schedstat(tid: i32) -> Option<std::fs::File> {
        std::fs::File::open(format!("/proc/self/task/{tid}/schedstat")).ok()
    }

    /// Judge the load's progress by thread `tid`'s CPU time (`None`: the renderer's again) —
    /// while the renderer sleeps waiting for the preload, the preload is the load.
    #[cfg(feature = "lwe")]
    fn watch(&self, tid: Option<i32>) {
        let f = Self::open_schedstat(tid.unwrap_or(self.renderer_tid));
        *self.schedstat.lock().unwrap_or_else(|e| e.into_inner()) = f;
        self.last_run_ns
            .store(self.run_ns().unwrap_or(0), Ordering::SeqCst);
        self.progress_at.store(self.now_ms(), Ordering::SeqCst);
    }

    fn now_ms(&self) -> u64 {
        self.t0.elapsed().as_millis() as u64 + 1
    }

    fn set(&self, loading: bool) {
        let v = if loading {
            let now = self.now_ms();
            self.last_run_ns
                .store(self.run_ns().unwrap_or(0), Ordering::SeqCst);
            self.progress_at.store(now, Ordering::SeqCst);
            now
        } else {
            0
        };
        self.since.store(v, Ordering::SeqCst);
    }

    fn loading(&self) -> bool {
        self.since.load(Ordering::SeqCst) != 0
    }

    /// The renderer thread's CPU time (ns), `None` if it can't be read.
    fn run_ns(&self) -> Option<u64> {
        use std::os::unix::fs::FileExt;
        let guard = self.schedstat.lock().unwrap_or_else(|e| e.into_inner());
        let f = guard.as_ref()?;
        let mut buf = [0u8; 96];
        let n = f.read_at(&mut buf, 0).ok()?;
        drop(guard);
        std::str::from_utf8(&buf[..n])
            .ok()?
            .split_whitespace()
            .next()?
            .parse()
            .ok()
    }

    /// Loading, and either within the base timeout or still making progress (the renderer got
    /// CPU time recently) within the cap. Called by the reader on every `Ping` (≥ one per
    /// `hang_timeout / 2`), which also samples the progress.
    fn covers_ping(&self) -> bool {
        let s = self.since.load(Ordering::SeqCst);
        if s == 0 {
            return false;
        }
        let now = self.now_ms();
        if let Some(run) = self.run_ns()
            && run != self.last_run_ns.swap(run, Ordering::SeqCst)
        {
            self.progress_at.store(now, Ordering::SeqCst);
        }
        let elapsed = now - s;
        let base = self.timeout.as_millis() as u64;
        if elapsed < base {
            return true;
        }
        let window = base / LOAD_PROGRESS_DIV as u64;
        elapsed < base * LOAD_TIMEOUT_MAX_FACTOR as u64
            && now - self.progress_at.load(Ordering::SeqCst) < window
    }
}

type Inbox = mpsc::Receiver<(ToWorker, Vec<OwnedFd>)>;

/// The protocol thread: reads the socket, hands messages to the renderer, and while
/// the renderer is inside a load (an LWE build blocks it for up to seconds) answers `Ping`s
/// itself — so the compositor's heartbeat never reads a slow load as a hang, and nothing
/// latches before the first real frame. A `Quit` or EOF during a load ends the process at
/// once (`_exit`: no destructor may run under the half-built scene).
fn reader(
    sock: OwnedFd,
    tx: mpsc::Sender<(ToWorker, Vec<OwnedFd>)>,
    gate: Arc<LoadGate>,
    audio: Arc<audio::Control>,
) {
    // The stream's controls apply here, the moment they arrive — never behind a
    // frame being rendered or a load. A quit fades an audible stream out first.
    let quit_now = |audio: &audio::Control| -> ! {
        audio.quit(QUIT_FADE_MAX);
        unsafe { libc::_exit(0) }
    };
    loop {
        wait_readable(sock.as_raw_fd(), None);
        loop {
            match proto::recv::<ToWorker>(sock.as_fd()) {
                Ok(Some((ToWorker::Ping { seq }, _))) if gate.covers_ping() => {
                    send(&sock, &FromWorker::Pong { seq })
                }
                Ok(Some((ToWorker::Quit, _))) if gate.loading() => quit_now(&audio),
                Ok(Some((m, fds))) if audio.apply(&m) => {
                    // a sound waiting for this gain (`Renderer::watch_sound`) starts as it lands
                    if matches!(m, ToWorker::Gain { .. })
                        && audio.take_gain_wanted()
                        && tx.send((m, fds)).is_err()
                    {
                        quit_now(&audio)
                    }
                }
                Ok(Some(m)) => {
                    audio.start(&m.0);
                    if tx.send(m).is_err() {
                        quit_now(&audio)
                    }
                }
                Ok(None) => break,
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    if gate.loading() || tx.send((ToWorker::Quit, Vec::new())).is_err() {
                        quit_now(&audio)
                    }
                    return;
                }
                Err(e) => warn(&format!("bad message: {e}")),
            }
        }
    }
}

/// The scene being rendered: the synthetic test pattern or a real WE scene.
enum SceneImpl {
    Synthetic(synthetic::Synthetic),
    #[cfg(feature = "lwe")]
    Lwe(render::LweScene),
}

/// The renderer's state between messages.
struct Renderer {
    sock: OwnedFd,
    inbox: Inbox,
    gate: Arc<LoadGate>,
    /// The scene's audio stream (its thread starts when a sound is installed).
    audio: Arc<audio::Control>,
    audio_started: bool,
    /// A sound that started after the load, waiting to be installed until the compositor's
    /// `Gain` answers our `HasAudio` (the `Gain` count when we sent it) or until the instant
    /// (`watch_sound`).
    late_sound: Option<(Box<dyn stretch::Pull>, u64, Instant)>,
    gfx: Gfx,
    /// `sync: fdpoll` — wait on our own fence before `Frame`, send no fd.
    fdpoll: bool,
    ring: Option<ring::Ring>,
    scene: Option<SceneImpl>,
    /// The newest tick not rendered yet (older ones are answered by its `Frame`).
    pending: Option<(u64, f64)>,
    /// System audio not handed to the scene yet: interleaved stereo f32 at `input_rate`, every
    /// tick's in order (the newest `AUDIO_INPUT_MAX_FRAMES` kept).
    input: Vec<f32>,
    input_rate: u32,
    /// The synthetic `input_level` scene's current level.
    level: f32,
    /// The pointer in native scene pixels (y down) + buttons; `None` until the host sends one (an
    /// LWE scene then keeps its pointer at the centre, `lwe::Scene::first_render`).
    pointer: Option<(f64, f64, u32)>,
    /// `ToWorker::Rate`'s (0 until the compositor says)
    rate: f64,
    next_slot_id: u8,
    /// A fatal error was reported: idle until `Quit`.
    dead: bool,
    crash_at: Option<Instant>,
    hang_at: Option<Instant>,
    exit_code: Option<i32>,
    /// The scene's native size (a `resize` re-exports at its cover size).
    native: (u32, u32),
    /// `GL_TIME_ELAPSED` per frame, read back later without waiting (`Frame.gpu_ms`).
    timer: gputimer::GpuTimer,
    /// The context reports GPU resets (`OffscreenOpts::robust` granted) — polled
    /// after every frame.
    robust: bool,
    /// The synthetic `context_lost_after_ms` (tests): when to act as if the context was lost.
    lost_at: Option<Instant>,
    /// The context is lost (`ContextLost` sent at this instant): nothing renders again; the
    /// compositor kills us (a crash restart) — we exit ourselves after `LOST_EXIT_AFTER`.
    lost: Option<Instant>,
    /// The synthetic `gpu_stall` window (tests): frames in it carry a stand-in acquire fence.
    stall: Option<(Instant, Instant)>,
    /// The stand-ins' write ends: written (signalled) when the window ends.
    stall_fences: Vec<OwnedFd>,
    /// The project load begun before the context (`--preload`), until the `Start` takes it.
    #[cfg(feature = "lwe")]
    preload: Option<Preload>,
}

/// A worker whose context is lost waits this long for the compositor's kill, then
/// exits (code `LOST_EXIT_CODE`) — never a worker idling forever on a dead context.
const LOST_EXIT_AFTER: Duration = Duration::from_secs(5);
const LOST_EXIT_CODE: i32 = 4;

/// `poll` a `sync_file` until it signals (bounded; a kernel wait, never a spin).
fn wait_fence_cpu(fd: &OwnedFd, ms: i32) {
    let mut p = libc::pollfd {
        fd: fd.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    unsafe { libc::poll(&mut p, 1, ms) };
}

impl Renderer {
    fn send(&self, m: &FromWorker) {
        send(&self.sock, m);
    }

    fn log(&self, line: String) {
        self.send(&FromWorker::Log {
            level: "info".into(),
            line,
        });
    }

    /// Report a fatal error and idle until `Quit` (the caller stops us: never a crash loop,
    /// never a crash record).
    fn fatal(&mut self, reason: String) {
        warn(&reason);
        self.send(&FromWorker::Error {
            reason,
            fatal: true,
        });
        self.dead = true;
        self.ring = None;
        self.audio.remove(); // stop pulling before the scene goes
        self.late_sound = None;
        self.scene = None;
        self.pending = None;
    }

    fn property_result(&self, name: &str, r: Result<(), String>) {
        if let Err(e) = &r {
            warn(&format!("property {e}"));
        }
        self.send(&FromWorker::PropertySet {
            name: name.to_string(),
            ok: r.is_ok(),
            reason: r.err(),
        });
    }

    fn start(&mut self, s: StartArgs) {
        if s.synthetic {
            return self.start_synthetic(s);
        }
        #[cfg(feature = "lwe")]
        {
            self.start_lwe(s)
        }
        #[cfg(not(feature = "lwe"))]
        self.fatal(format!(
            "can't play {}: liascape-scene-worker was built without LWE (cargo feature `lwe`): only \
             synthetic test scenes can play",
            s.path
        ))
    }

    /// A real scene: load + build with the protocol answered by the reader thread, then the
    /// ring at the cover size, then `Ready`.
    #[cfg(feature = "lwe")]
    fn start_lwe(&mut self, s: StartArgs) {
        let dir = std::path::PathBuf::from(&s.path);
        let assets = s.assets_dir.as_ref().map(std::path::PathBuf::from);
        let steam = s.steam_dir.as_ref().map(std::path::PathBuf::from);
        // what this load builds, for the warm mark after it (a scene changed meanwhile isn't
        // marked)
        let built = prewarm::key(&dir, assets.as_deref(), &s.properties);
        let (video_hwdec, note) = video_hwdec(&self.gfx);
        if let Some(note) = note {
            self.log(note);
        }
        let opts = render::LoadOpts {
            dir: &dir,
            assets: assets.as_deref(),
            steam_dir: steam.as_deref(),
            properties: &s.properties,
            screen: (s.max_size[0], s.max_size[1]),
            video_hwdec,
        };
        let t = Instant::now();
        let mut results = Vec::new();
        self.gate.set(true);
        let asked = PreloadArgs {
            path: Some(s.path.clone()),
            assets_dir: s.assets_dir.clone(),
            steam_dir: s.steam_dir.clone(),
        };
        let mut waited_ms = None;
        let project = match self.preload.take() {
            Some(p) if p.args == asked => {
                let w = Instant::now();
                self.gate.watch(Some(p.tid.load(Ordering::SeqCst)).filter(|t| *t > 0));
                let r = p
                    .handle
                    .join()
                    .unwrap_or_else(|_| Err("load failed: the preload thread panicked".into()));
                self.gate.watch(None);
                waited_ms = Some(w.elapsed().as_secs_f64() * 1e3);
                Some(r)
            }
            // Not what the `Start` asks for: its scene is dropped here, with the context current.
            Some(p) => {
                warn("the preload doesn't match the Start: loading again");
                drop(p.handle.join());
                None
            }
            None => None,
        };
        let r = render::LweScene::load(&self.gfx, &opts, project, |n, r| {
            results.push((n.to_string(), r))
        });
        self.gate.set(false);
        for (n, r) in results {
            self.property_result(&n, r);
        }
        let scene = match r {
            Ok(sc) => sc,
            Err(e) => return self.fatal(e),
        };
        // its shader work is cached now: a prewarm of it ends before any GL work. Guard:
        // tests/scene.rs real_scene_prewarm_marks_the_scene_warm.
        prewarm::mark_loaded(&built, &dir, assets.as_deref(), &s.properties);
        self.log(format!(
            "lwe: loaded {} in {:.0} ms, built in {:.0} ms ({} ms in all{}): native {}x{}, audio \
             streams {}, audio input {}",
            s.path,
            scene.load_ms,
            scene.build_ms,
            t.elapsed().as_millis(),
            waited_ms.map_or(String::new(), |w| format!("; preloaded, waited {w:.0} ms")),
            scene.native.0,
            scene.native.1,
            scene.has_audio,
            scene.wants_audio_input
        ));
        self.native = scene.native;
        let (w, h) = cover_size(self.native, (s.max_size[0], s.max_size[1]));
        if let Err(e) = self.export(w, h) {
            return self.fatal(format!("export the frame ring: {e}"));
        }
        let ready = FromWorker::Ready {
            native: [scene.native.0, scene.native.1],
            has_audio: scene.has_audio,
            wants_audio_input: scene.wants_audio_input,
            fonts: scene.fonts.clone(),
        };
        if let Some((x, y, b)) = self.pointer {
            scene.set_pointer(x, y, b);
        }
        if self.rate > 0.0 {
            scene.set_frame_rate(self.rate);
        }
        if scene.has_audio {
            self.install_audio(Box::new(scene.audio_puller()));
        }
        self.scene = Some(SceneImpl::Lwe(scene));
        self.send(&ready);
    }

    fn start_synthetic(&mut self, s: StartArgs) {
        let path = &s.path;
        if std::env::var("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES").as_deref() != Ok("1") {
            return self.fatal(
                "synthetic scenes are test-only: LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES=1 is not set"
                    .into(),
            );
        }
        let file = std::path::Path::new(path).join("liascape-synthetic.json");
        let spec: SyntheticSpec = match std::fs::read(&file)
            .map_err(|e| e.to_string())
            .and_then(|b| serde_json::from_slice(&b).map_err(|e| e.to_string()))
        {
            Ok(s) => s,
            Err(e) => return self.fatal(format!("synthetic scene {}: {e}", file.display())),
        };
        if let Some(flag) = &spec.load_stall_once
            && std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(flag)
                .is_ok()
        {
            self.gate.set(true);
            warn("synthetic: load stalled (load_stall_once)");
            loop {
                std::thread::sleep(Duration::from_secs(3600));
            }
        }
        if spec.load_ms > 0 {
            // A slow "load + build": the reader thread answers pings meanwhile.
            self.gate.set(true);
            let total = Duration::from_millis(spec.load_ms);
            if spec.load_busy {
                // starved, not stuck: short bursts of CPU work (the gate sees progress)
                let t = Instant::now();
                while t.elapsed() < total {
                    let burst = Instant::now();
                    while burst.elapsed() < Duration::from_millis(5) {
                        std::hint::spin_loop();
                    }
                    std::thread::sleep(
                        Duration::from_millis(15).min(total.saturating_sub(t.elapsed())),
                    );
                }
            } else {
                std::thread::sleep(total);
            }
            self.gate.set(false);
        }
        if spec.fail == Some(Fail::Load) {
            return self.fatal(format!("synthetic scene {path}: load failed (fail: load)"));
        }
        let now = Instant::now();
        if let Some(ms) = spec.crash_after_ms {
            self.crash_at = Some(now + Duration::from_millis(ms));
        }
        if let Some(ms) = spec.hang_after_ms {
            self.hang_at = Some(now + Duration::from_millis(ms));
        }
        if let Some(ms) = spec.context_lost_after_ms {
            self.lost_at = Some(now + Duration::from_millis(ms));
        }
        if let Some([after, dur]) = spec.gpu_stall {
            let from = now + Duration::from_millis(after);
            self.stall = Some((from, from + Duration::from_millis(dur)));
        }
        let native = (spec.native[0].max(1), spec.native[1].max(1));
        self.native = native;
        let (w, h) = cover_size(native, (s.max_size[0], s.max_size[1]));
        let ready = FromWorker::Ready {
            native: [native.0, native.1],
            has_audio: spec.has_audio,
            wants_audio_input: spec.pattern == Pattern::InputLevel,
            fonts: spec.fonts.clone(),
        };
        let spec_audio = (spec.has_audio, spec.tone_hz, spec.tone_dbfs);
        let mut scene = match synthetic::Synthetic::new(&self.gfx, spec) {
            Ok(s) => s,
            Err(e) => return self.fatal(e),
        };
        for (n, v) in &s.properties {
            let r = scene.set_property(n, v);
            self.property_result(n, r);
        }
        if let Err(e) = self.export(w, h) {
            return self.fatal(format!("export the frame ring: {e}"));
        }
        if spec_audio.0 {
            // The synthetic scene's sound is a tone.
            self.install_audio(Box::new(audio::Tone::new(spec_audio.1, spec_audio.2)));
        }
        self.scene = Some(SceneImpl::Synthetic(scene));
        self.send(&ready);
    }

    /// The scene has a sound: hand it to the stream, starting the audio thread the first time.
    /// A scene without sound never starts it (no thread, no PipeWire, no idle wake-ups —
    /// `tests/scene.rs::audio_thread_only_for_a_scene_with_sound`).
    fn install_audio(&mut self, src: Box<dyn stretch::Pull>) {
        self.audio.install(src);
        if self.audio_started {
            return;
        }
        self.audio_started = true;
        match self.sock.try_clone() {
            Ok(s) => {
                if let Err(e) = audio::spawn(self.audio.clone(), s) {
                    warn(&format!("start the audio thread: {e}"));
                }
            }
            Err(e) => warn(&format!("dup the socket for audio: {e}")),
        }
    }

    /// A scene whose sound objects all start silent (`startsilent`) has no sound at its load
    /// (`Ready.has_audio` false: no stream, no audio thread); a script's `play()` — on a user
    /// property the user turns on, a click — gives one its slot in LWE's mixer later. Its first
    /// slot opens the scene's stream: `HasAudio` tells the compositor, whose answer is the gain it
    /// held back while the scene had no sound (`SceneSource::send_gain`: Liascape's volume,
    /// auto-mute); the sound is installed once that `Gain` arrived, so its first sample already
    /// plays at it (`GAIN_WAIT` bounds a compositor that never answers). Guard:
    /// `tests/api.rs::a_scene_whose_sounds_all_start_silent_plays_what_its_script_starts`.
    fn watch_sound(&mut self) {
        if let Some((src, gains, until)) = self.late_sound.take() {
            if self.audio.gains() != gains || Instant::now() >= until {
                self.install_audio(src);
            } else {
                self.late_sound = Some((src, gains, until));
            }
            return;
        }
        #[cfg(feature = "lwe")]
        if let Some(SceneImpl::Lwe(s)) = self.scene.as_mut()
            && !s.has_audio
            && s.audio_streams() > 0
        {
            s.has_audio = true;
            let pull: Box<dyn stretch::Pull> = Box::new(s.audio_puller());
            self.log("lwe: a sound object started after the load: the audio stream opens".into());
            let gains = self.audio.gains();
            self.audio.want_gain();
            self.send(&FromWorker::HasAudio { on: true });
            self.late_sound = Some((pull, gains, Instant::now() + GAIN_WAIT));
        }
    }

    /// Allocate and export a ring of `w`×`h` (fresh slot ids) and send its `buffer`s; it
    /// replaces the current one. The compositor's imports of the old slots keep their memory
    /// (a dmabuf lives while anyone holds it), so the frame it shows stays valid.
    fn export(&mut self, w: u32, h: u32) -> Result<(), String> {
        let (ring, buffers) = ring::Ring::new(&self.gfx, w, h, RING_SLOTS, self.next_slot_id)?;
        self.next_slot_id = self.next_slot_id.wrapping_add(RING_SLOTS);
        for (m, fds) in &buffers {
            let b: Vec<_> = fds.iter().map(|f| f.as_fd()).collect();
            let _ = proto::send(self.sock.as_fd(), m, &b);
        }
        self.ring = Some(ring);
        Ok(())
    }

    /// `resize {max_size}`: the largest output showing the scene changed — re-export
    /// the ring at the new cover size (nothing to do if that size is the current one).
    fn resize(&mut self, max_size: [u32; 2]) {
        let Some(r) = self.ring.as_ref() else {
            return; // not started: the restart's/Start's max_size already carries it
        };
        // the scripts' screen follows the output, even when the ring keeps its size
        #[cfg(feature = "lwe")]
        if let Some(SceneImpl::Lwe(s)) = self.scene.as_ref() {
            s.hint_screen(max_size[0], max_size[1]);
        }
        let (w, h) = cover_size(self.native, (max_size[0], max_size[1]));
        if (w, h) == (r.w, r.h) {
            return;
        }
        let from = (r.w, r.h);
        match self.export(w, h) {
            Ok(()) => self.log(format!(
                "resize: ring re-exported {}x{} -> {w}x{h}",
                from.0, from.1
            )),
            Err(e) => self.fatal(format!("re-export the frame ring at {w}x{h}: {e}")),
        }
    }

    fn set_property(&mut self, name: &str, value: &serde_json::Value) {
        let r = match self.scene.as_mut() {
            Some(SceneImpl::Synthetic(s)) => s.set_property(name, value),
            #[cfg(feature = "lwe")]
            Some(SceneImpl::Lwe(s)) => s.set_property(name, value),
            // Before the load: `Start.properties` (folded in by the host) applies it.
            None => return,
        };
        self.property_result(name, r);
    }

    fn on_message(&mut self, m: ToWorker, fds: Vec<OwnedFd>) {
        match m {
            ToWorker::Start {
                path,
                assets_dir,
                steam_dir,
                max_size,
                synthetic,
                properties,
                ..
            } => {
                if self.ring.is_none() && !self.dead {
                    self.start(StartArgs {
                        path,
                        assets_dir,
                        steam_dir,
                        max_size,
                        synthetic,
                        properties,
                    });
                }
            }
            ToWorker::Tick { seq, t, input } if !self.dead => {
                if let Some(a) = input {
                    if a.rate != self.input_rate {
                        self.input.clear();
                        self.input_rate = a.rate;
                    }
                    self.input.extend(a.to_stereo());
                    let cap = proto::AUDIO_INPUT_MAX_FRAMES * 2;
                    if self.input.len() > cap {
                        let drop = self.input.len() - cap;
                        self.input.drain(..drop);
                    }
                }
                self.pending = Some((seq, t));
            }
            ToWorker::Release { slot } => {
                if let Some(r) = self.ring.as_mut() {
                    r.release(slot, fds.into_iter().next());
                }
            }
            ToWorker::Pointer {
                x,
                y,
                buttons,
                jump,
            } => {
                self.pointer = Some((x, y, buttons));
                #[cfg(feature = "lwe")]
                if let Some(SceneImpl::Lwe(s)) = self.scene.as_ref() {
                    s.set_pointer(x, y, buttons);
                    if jump {
                        s.pointer_jump();
                    }
                }
            }
            ToWorker::Rate { hz } => {
                self.rate = hz;
                #[cfg(feature = "lwe")]
                if let Some(SceneImpl::Lwe(s)) = self.scene.as_ref() {
                    s.set_frame_rate(hz);
                }
            }
            ToWorker::SetProperty { name, value } if !self.dead => self.set_property(&name, &value),
            ToWorker::Ping { seq } => {
                // The reset status is polled after every frame — but a renderer starved of
                // slots (every one with the compositor, e.g. right after a resume) renders
                // none; the heartbeat pings it then, so a purge/reset is still seen here.
                if self.robust
                    && self.lost.is_none()
                    && let Some(st) = self.gfx.reset_status().filter(|st| *st != 0)
                {
                    self.context_lost(&format!("glGetGraphicsResetStatus {st:#x} (idle)"));
                }
                self.send(&FromWorker::Pong { seq })
            }
            ToWorker::Resize { max_size } if !self.dead => self.resize(max_size),
            ToWorker::Quit => self.quit(),
            _ => {}
        }
    }

    /// Fade an audible stream out (≤ 30 ms, bounded), then exit. `_exit`, not `exit`: the drivers'
    /// exit handlers (NVIDIA's EGL, libcuda's) tear the GPU state down while the scene's video
    /// threads still decode on it (module doc § Ending). Guard:
    /// `tests/scene.rs::real_worker_with_video_textures_ends_cleanly`.
    fn quit(&self) -> ! {
        self.audio.quit(QUIT_FADE_MAX);
        unsafe { libc::_exit(0) }
    }

    /// The GL context is gone (a GPU reset, an NVIDIA video-memory purge — or the
    /// synthetic knob): report `ContextLost` and render nothing more. The compositor kills
    /// and restarts us through its crash budget; the stream is faded first (bounded).
    fn context_lost(&mut self, why: &str) {
        if self.lost.is_some() {
            return;
        }
        warn(&format!(
            "GL context lost ({why}): asking the compositor for a restart"
        ));
        self.send(&FromWorker::ContextLost);
        self.lost = Some(Instant::now());
        self.pending = None;
        self.audio.quit(QUIT_FADE_MAX);
    }

    /// Render the pending tick into a free slot and hand it over.
    fn render(&mut self) {
        if self.lost.is_some() {
            return;
        }
        let (Some(ring), Some(scene)) = (self.ring.as_mut(), self.scene.as_mut()) else {
            return;
        };
        let Some((seq, t)) = self.pending else {
            return;
        };
        let Some(i) = ring.free() else {
            return; // all slots with the compositor: wait for a Release
        };
        self.pending = None;
        let (w, h) = (ring.w, ring.h);
        let slot = &mut ring.slots[i];
        if let Some(fence) = slot.release.take() {
            if self.fdpoll {
                wait_fence_cpu(&fence, 1000);
            } else if let Err(e) = self.gfx.gpu_wait_fence(fence) {
                warn(&format!("release fence: {e}"));
            }
        }
        let input = std::mem::take(&mut self.input);
        self.timer.begin(&self.gfx.gl);
        let mut report_gpu_ms = None;
        match scene {
            SceneImpl::Synthetic(s) => {
                if !input.is_empty() {
                    self.level = input_level(&input);
                }
                // The pointer comes in native pixels; the dot is drawn in ring pixels.
                let (nw, nh) = (self.native.0.max(1) as f64, self.native.1.max(1) as f64);
                let (px, py, buttons) = self.pointer.unwrap_or_default();
                let p = ((px * w as f64 / nw) as f32, (py * h as f64 / nh) as f32);
                s.render(&self.gfx, &slot.fbo, w, h, seq, self.level, p, buttons & 1 != 0);
                report_gpu_ms = s.report_gpu_ms();
            }
            #[cfg(feature = "lwe")]
            SceneImpl::Lwe(s) => {
                if !input.is_empty() {
                    s.push_input(&input, self.input_rate);
                }
                s.render(&self.gfx, t, &slot.fbo, w, h);
            }
        }
        self.timer.end(&self.gfx.gl);
        // A reset during this frame (robust contexts report it; nothing rendered
        // since can be trusted) — no `Frame`, a restart instead.
        if self.robust
            && let Some(st) = self.gfx.reset_status().filter(|st| *st != 0)
        {
            slot.busy = false;
            return self.context_lost(&format!("glGetGraphicsResetStatus {st:#x}"));
        }
        // The newest finished measurement (an earlier frame's — never waited for); the
        // synthetic `report_gpu_ms` knob (tests) stands in for it.
        let measured = self.timer.poll(&self.gfx.gl);
        slot.busy = true;
        let id = slot.id;
        let frame = FromWorker::Frame {
            slot: id,
            seq,
            t,
            gpu_ms: report_gpu_ms.or(measured),
        };
        match self.gfx.native_fence() {
            Ok(fence) if !self.fdpoll => {
                let stand_in = self.stall_fence(&fence);
                let fd = stand_in.as_ref().unwrap_or(&fence);
                let _ = proto::send(self.sock.as_fd(), &frame, &[fd.as_fd()]);
            }
            Ok(fence) => {
                wait_fence_cpu(&fence, 2000);
                self.send(&frame);
            }
            Err(e) => {
                // No sync_file: wait in GL instead (bounded) — never glFinish.
                unsafe {
                    use glow::HasContext;
                    if let Ok(s) = self.gfx.gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0) {
                        self.gfx.gl.client_wait_sync(
                            s,
                            glow::SYNC_FLUSH_COMMANDS_BIT,
                            1_000_000_000,
                        );
                        self.gfx.gl.delete_sync(s);
                    }
                }
                if !self.fdpoll {
                    warn(&format!("native fence: {e}"));
                }
                self.send(&frame);
            }
        }
    }

    /// The synthetic `gpu_stall` (tests): inside its window, a frame's acquire fence is a
    /// pipe that becomes readable only when the window ends (the real fence is waited for
    /// first, so the frame is complete whenever the compositor samples it).
    fn stall_fence(&mut self, real: &OwnedFd) -> Option<OwnedFd> {
        let (from, to) = self.stall?;
        let now = Instant::now();
        if now < from || now >= to {
            return None;
        }
        wait_fence_cpu(real, 2000);
        let mut p = [0i32; 2];
        if unsafe { libc::pipe2(p.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
            return None;
        }
        let (r, w) = unsafe { (OwnedFd::from_raw_fd(p[0]), OwnedFd::from_raw_fd(p[1])) };
        self.stall_fences.push(w);
        Some(r)
    }

    /// The `gpu_stall` window is over: signal every stand-in fence.
    fn end_stall(&mut self) {
        self.stall = None;
        for w in self.stall_fences.drain(..) {
            let _ = unsafe { libc::write(w.as_raw_fd(), b"s".as_ptr().cast(), 1) };
        }
    }

    fn run(mut self) -> ! {
        loop {
            let now = Instant::now();
            if self.stall.is_some_and(|(_, to)| now >= to) {
                self.end_stall();
            }
            if self.crash_at.is_some_and(|t| now >= t) {
                crash(self.exit_code);
            }
            if self.hang_at.is_some_and(|t| now >= t) {
                hang();
            }
            if self.lost_at.is_some_and(|t| now >= t) {
                self.lost_at = None;
                self.context_lost("synthetic context_lost_after_ms");
            }
            let lost_exit = self.lost.map(|t| t + LOST_EXIT_AFTER);
            if lost_exit.is_some_and(|t| now >= t) {
                warn("context lost and not restarted: exiting");
                // `_exit`: the scene's video threads still run (module doc § Ending)
                unsafe { libc::_exit(LOST_EXIT_CODE) }
            }
            let can_render = self.lost.is_none()
                && self.pending.is_some()
                && self.ring.as_ref().is_some_and(|r| r.free().is_some());
            let timeout = if can_render {
                Some(Duration::ZERO)
            } else {
                [
                    self.crash_at,
                    self.hang_at,
                    self.lost_at,
                    lost_exit,
                    self.stall.map(|s| s.1),
                    self.late_sound.as_ref().map(|l| l.2),
                ]
                .into_iter()
                    .flatten()
                    .map(|t| t.saturating_duration_since(now))
                    .min()
            };
            let first = match timeout {
                Some(t) => self.inbox.recv_timeout(t),
                None => self
                    .inbox
                    .recv()
                    .map_err(|_| mpsc::RecvTimeoutError::Disconnected),
            };
            match first {
                Ok((m, fds)) => self.on_message(m, fds),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => self.quit(),
            }
            while let Ok((m, fds)) = self.inbox.try_recv() {
                self.on_message(m, fds);
            }
            self.render();
            self.watch_sound();
        }
    }
}

/// `Start`'s fields the renderer uses.
struct StartArgs {
    path: String,
    #[cfg_attr(not(feature = "lwe"), allow(dead_code))]
    assets_dir: Option<String>,
    #[cfg_attr(not(feature = "lwe"), allow(dead_code))]
    steam_dir: Option<String>,
    max_size: [u32; 2],
    synthetic: bool,
    properties: serde_json::Map<String, serde_json::Value>,
}

/// The real renderer (synthetic, or LWE).
fn run_renderer(sock: OwnedFd, k: Knobs, preload: PreloadArgs) -> ! {
    // The project load needs no GL: it runs while the driver sets the context up below.
    #[cfg(feature = "lwe")]
    let preload = Preload::start(preload);
    #[cfg(not(feature = "lwe"))]
    let _ = preload;
    let mut features = vec!["synthetic"];
    if cfg!(feature = "lwe") {
        features.push("lwe");
    }
    // Before the context: NVIDIA uses its shader cache dir only if it exists, and without it
    // every scene load compiles every shader. Reported after `Hello`. Guard:
    // tests/worker.rs renderer_creates_the_shader_cache_dir.
    let shader_cache = shader_cache::ensure_from_env();
    let egl_t0 = Instant::now();
    let gfx = match Gfx::new_offscreen_with(OffscreenOpts {
        priority: Some(Priority::Low),
        // A GPU reset / video-memory purge is reported (→ `ContextLost`, a restart).
        robust: true,
    }) {
        Ok(g) => g,
        Err(e) => {
            hello(&sock, &features, "none");
            let reason = format!("scene worker: no GPU context ({e})");
            warn(&reason);
            send(
                &sock,
                &FromWorker::Error {
                    reason,
                    fatal: true,
                },
            );
            idle_until_quit(&sock)
        }
    };
    let egl_ms = egl_t0.elapsed().as_secs_f64() * 1e3;
    let fdpoll =
        std::env::var("LIASCAPE_SCENE_SYNC").as_deref() == Ok("fdpoll") || !gfx.has_native_fences();
    hello(&sock, &features, if fdpoll { "fdpoll" } else { "fence" });
    if let Some(line) = shader_cache.note() {
        send(
            &sock,
            &FromWorker::Log {
                level: "debug".into(),
                line,
            },
        );
    }
    let gate = Arc::new(LoadGate::new());
    let audio = Arc::new(audio::Control::default());
    let (tx, inbox) = mpsc::channel();
    let rsock = match sock.try_clone() {
        Ok(s) => s,
        Err(e) => {
            warn(&format!("dup the socket for the reader: {e}"));
            std::process::exit(1)
        }
    };
    {
        let (gate, audio) = (gate.clone(), audio.clone());
        if let Err(e) = std::thread::Builder::new()
            .name("lia-scene-proto".into())
            .spawn(move || reader(rsock, tx, gate, audio))
        {
            warn(&format!("start the protocol thread: {e}"));
            std::process::exit(1)
        }
    }
    let now = Instant::now();
    let r = Renderer {
        sock,
        inbox,
        gate,
        audio,
        audio_started: false,
        late_sound: None,
        gfx,
        fdpoll,
        ring: None,
        scene: None,
        pending: None,
        input: Vec::new(),
        input_rate: 48_000,
        level: 0.0,
        pointer: None,
        rate: 0.0,
        next_slot_id: 0,
        dead: false,
        crash_at: k.crash_after_ms.map(|ms| now + Duration::from_millis(ms)),
        hang_at: k.hang_after_ms.map(|ms| now + Duration::from_millis(ms)),
        exit_code: k.exit_code,
        native: (1, 1),
        timer: gputimer::GpuTimer::default(),
        robust: false,
        lost_at: None,
        lost: None,
        stall: None,
        stall_fences: Vec::new(),
        #[cfg(feature = "lwe")]
        preload,
    };
    // `src/player/tests/onmachine/scene_load.py` splits the spawn → `Hello` time with the ms.
    r.log(format!(
        "gfx: context priority requested low, granted {}, in {:.0} ms",
        r.gfx.context_priority().map_or("n/a", |p| p.name()),
        egl_ms
    ));
    let mut r = r;
    r.robust = r.gfx.loses_context_on_reset() && r.gfx.reset_status().is_some();
    // The strategy query is GL 4.5 / KHR_robustness: an older context flags it — clear that,
    // LWE's own error check must not see ours.
    unsafe {
        use glow::HasContext;
        while r.gfx.gl.get_error() != glow::NO_ERROR {}
    }
    r.log(format!(
        "gfx: robust context {} (a GPU reset or video-memory purge {})",
        if r.robust { "granted" } else { "not available" },
        if r.robust {
            "is reported: ContextLost, a restart"
        } else {
            "goes unnoticed until the worker crashes"
        }
    ));
    r.run()
}

/// How LWE's video textures decode (the core's FFmpeg decoder), decided once per process: the
/// interop the compositor's render worker would load (`hwdec_interop_for`: the GL vendor and
/// `LIASCAPE_PLAYER_HWDEC_INTEROP`) and the `hwdec` list it would ask for with it
/// (`mpv_hwdec("auto", …)`: the interop's zero-copy decoders, then the copy modes), or copy modes
/// only with no interop (`no`). Given to the core (`wp_context_set_video_hwdec`, in mpv's names),
/// each video opens only the devices that list leads to, and `off` means copy modes for scenes as
/// for the compositor (the costs: `docs/player/modules/scene-lwe-core.md`).
///
/// For the CUDA interop libcuda is loaded here first, so the driver initialises (`cuInit`) beside
/// the build and a machine without it is told copy modes up front (no libcuda = no interop). The
/// note goes to the log tail. Every video decodes on the one CUDA device the core opens on the
/// GPU's primary context.
/// Guards: `tests/scene.rs::real_scene_worker_loads_libcuda_for_video_textures`, host_api_test
/// `video_players_load_only_the_hosts_interop`, `video_players_share_one_cuda_context`.
#[cfg(feature = "lwe")]
fn video_hwdec(gfx: &Gfx) -> (&'static render::VideoHwdec, Option<String>) {
    use liascape_player::sources::mpv::mpv_hwdec;
    use liascape_player::sources::render_worker::{
        HWDEC_INTEROP_ENV, hwdec_interop_for, preload_libcuda, warm_cuda,
    };
    static HWDEC: std::sync::OnceLock<render::VideoHwdec> = std::sync::OnceLock::new();
    let mut note = None;
    let hw = HWDEC.get_or_init(|| {
        let vendor = unsafe {
            use glow::HasContext;
            gfx.gl.get_parameter_string(glow::VENDOR)
        };
        let env = std::env::var(HWDEC_INTEROP_ENV).ok();
        let mut interop = hwdec_interop_for(&vendor, env.as_deref());
        let mut lib_note = String::new();
        if matches!(interop, Some("cuda" | "all")) {
            let t = Instant::now();
            match preload_libcuda() {
                Some((name, lib)) => {
                    // The driver's own initialisation beside the build, not before it: a scene
                    // without video never waits for it, and a video's decoder finds it done.
                    let _ = std::thread::Builder::new()
                        .name("lia-scene-cuda".into())
                        .spawn(move || {
                            if let Some((rc, ms)) = warm_cuda(lib) {
                                elog!("hwdec: cuInit {rc} in {ms:.0} ms");
                            }
                        });
                    lib_note = format!(
                        "libcuda loaded from {name} in {:.1} ms; ",
                        t.elapsed().as_secs_f64() * 1e3
                    );
                }
                None => {
                    interop = None;
                    lib_note = "no libcuda; ".into();
                }
            }
        }
        let v = render::VideoHwdec {
            hwdec: mpv_hwdec("auto", interop),
            interop: interop.unwrap_or("no"),
        };
        note = Some(format!(
            "hwdec: {lib_note}video textures decode with hwdec {}, gpu-hwdec-interop {}",
            v.hwdec, v.interop
        ));
        v
    });
    (hw, note)
}

fn idle_until_quit(sock: &OwnedFd) -> ! {
    loop {
        wait_readable(sock.as_raw_fd(), None);
        loop {
            match proto::recv::<ToWorker>(sock.as_fd()) {
                Ok(Some((ToWorker::Quit, _))) => std::process::exit(0),
                Ok(Some((ToWorker::Ping { seq }, _))) => send(sock, &FromWorker::Pong { seq }),
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => std::process::exit(0),
                Err(_) => {}
            }
        }
    }
}
