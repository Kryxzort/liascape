//! `liascape switcher`: the quick switcher, for a compositor keybind. A full-screen overlay on the focused output
//! (layer-shell, keyboard exclusive) shows a carousel of wallpapers over the dimmed, blurred desktop: left / right /
//! the mouse pick, typing searches the whole library, Enter plays the picked one, Esc closes. It works with the app
//! closed: what it lists and plays goes through Liascape's own CLI (`data.rs`). Pressing the key again while it is
//! open closes it. Why it is its own small native client rather than the app's window or the player:
//! `docs/decisions.md` § "Open the quick switcher as its own small layer-shell client".

mod anim;
mod app;
mod data;
mod desktop_motion;
mod ime;
mod kwin_capture;
mod layout;
mod model;
mod render;
mod stills;
#[cfg(test)]
#[path = "../../test_tmp.rs"]
mod test_tmp;
mod text;
mod tiles;
mod turn;
mod wallpaper;
mod wl;

use std::io::Write;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::{Duration, Instant};

use calloop::EventLoop;
use calloop::generic::Generic;
use calloop::{Interest, Mode, PostAction};
use liascape_player::gfx::Gfx;
use sctk::compositor::CompositorState;
use sctk::output::OutputState;
use sctk::reexports::calloop_wayland_source::WaylandSource;
use sctk::reexports::client::Connection;
use sctk::reexports::client::globals::registry_queue_init;
use sctk::registry::RegistryState;
use sctk::seat::SeatState;
use sctk::seat::pointer::cursor_shape::CursorShapeManager;
use sctk::shell::WaylandSurface;
use sctk::shell::wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell};
use sctk::shm::Shm;
use smithay_client_toolkit as sctk;

use app::{App, Msg};

/// The layer-shell namespace, which a compositor's layer rules match (Hyprland's `no_anim`: README.md
/// "Quick switcher").
const NAMESPACE: &str = "liascape-switcher";

const HELP: &str = "liascape switcher: pick a wallpaper on screen (bind it to a key)

  Left / Right, the wheel or a click pick; typing searches your library;
  Enter (or clicking the centre card) plays it; Esc or a click outside closes.
  Run it again while it is open to close it.

It opens on what plays: the current playlist in its play order (what played to the left,
what plays next to the right), else your library (recently played to the left). With
\"Keybinds act on: Focused screen\", on what that screen plays.
Keybinds: see README.md \"Quick switcher\".";

fn main() {
    let t0 = Instant::now();
    if std::env::args().skip(1).any(|a| a == "-h" || a == "--help") {
        println!("{HELP}");
        return;
    }
    if let Some(a) = std::env::args().nth(1) {
        eprintln!("liascape switcher: unknown argument {a:?} (see --help)");
        std::process::exit(2);
    }
    let _lock = match single_instance() {
        Ok(Some(lock)) => lock,
        Ok(None) => return, // the open one closes
        Err(e) => {
            eprintln!("liascape switcher: {e}");
            std::process::exit(1);
        }
    };
    let code = match run(t0) {
        Ok(code) => code,
        Err(e) => {
            eprintln!("liascape switcher: {e}");
            1
        }
    };
    let _ = std::io::stderr().flush();
    // Skip the destructors and atexit handlers: the previews' mpv threads may still run, and tearing EGL down under
    // them is what crashes; the kernel frees it all.
    unsafe { libc::_exit(code) }
}

/// Run alone: `$XDG_RUNTIME_DIR/liascape-switcher.lock` holds the open one's pid. If it's held, ask that one to
/// close (the key pressed again) and return `None`.
fn single_instance() -> Result<Option<OwnedFd>, String> {
    single_instance_in(&lock_dir()?)
}

/// `$XDG_RUNTIME_DIR` (the session's own), else a folder of this user's own in /tmp.
fn lock_dir() -> Result<String, String> {
    if let Some(d) = std::env::var("XDG_RUNTIME_DIR").ok().filter(|d| !d.is_empty()) {
        return Ok(d);
    }
    let dir = format!("/tmp/liascape-{}", unsafe { libc::getuid() });
    private_dir(std::path::Path::new(&dir))?;
    Ok(dir)
}

/// `dir` made (0700) when missing, then refused unless it is a real folder (not a link) of this user's that no one else
/// can write to: a folder in /tmp could be anyone's, and the lock in it is truncated.
/// Guard: tests::the_fallback_folder_must_be_this_users_own
fn private_dir(dir: &std::path::Path) -> Result<(), String> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    match std::fs::DirBuilder::new().mode(0o700).create(dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(format!("can't make {}: {e}", dir.display())),
    }
    let m = std::fs::symlink_metadata(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    if !m.file_type().is_dir() || m.uid() != unsafe { libc::getuid() } || m.mode() & 0o022 != 0 {
        return Err(format!(
            "{} isn't a folder of this user's own: set XDG_RUNTIME_DIR",
            dir.display()
        ));
    }
    Ok(())
}

fn single_instance_in(dir: &str) -> Result<Option<OwnedFd>, String> {
    let path = std::ffi::CString::new(format!("{dir}/liascape-switcher.lock")).unwrap();
    // never through a link: whoever put one there would have the truncate below empty the file it names
    // (Guard: tests::the_lock_never_follows_a_link)
    let flags = libc::O_RDWR | libc::O_CREAT | libc::O_CLOEXEC | libc::O_NOFOLLOW;
    let fd = unsafe { libc::open(path.as_ptr(), flags, 0o600) };
    if fd < 0 {
        return Err(format!(
            "can't open its lock in {dir}: {}",
            std::io::Error::last_os_error()
        ));
    }
    let fd = unsafe { OwnedFd::from_raw_fd(fd) };
    if unsafe { libc::flock(fd.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        let e = std::io::Error::last_os_error();
        if e.raw_os_error() != Some(libc::EWOULDBLOCK) {
            return Err(format!("can't lock {dir}/liascape-switcher.lock: {e}"));
        }
        // Another one is open: ask it to close. Its pid is in the file once it has written it (just after taking the
        // lock: a short wait), and only the lock's holder as the kernel lists it is signalled, never a pid the file
        // names from before (a crashed one's, reused since). Guards:
        // tests::a_pid_in_the_lock_that_isnt_a_switcher_is_never_signalled,
        // tests::a_pid_of_this_program_that_doesnt_hold_the_lock_is_never_signalled
        let until = Instant::now() + Duration::from_millis(200);
        loop {
            let mut buf = [0u8; 32];
            let n = unsafe { libc::pread(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len(), 0) };
            let pid: i32 = std::str::from_utf8(&buf[..n.max(0) as usize])
                .unwrap_or("")
                .trim()
                .parse()
                .unwrap_or(0);
            if pid > 0 && pid as u32 != std::process::id() && holds_lock(pid, &fd) {
                unsafe { libc::kill(pid, libc::SIGUSR1) };
                break;
            }
            if Instant::now() >= until {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        return Ok(None);
    }
    let me = format!("{}\n", std::process::id());
    unsafe {
        libc::ftruncate(fd.as_raw_fd(), 0);
        libc::pwrite(fd.as_raw_fd(), me.as_ptr().cast(), me.len(), 0);
    }
    Ok(Some(fd))
}

/// Whether `pid` holds the flock on the file `fd` is open on, as the kernel lists it (`/proc/locks`, matched by the
/// file's inode: its device number can differ there from `stat`'s on btrfs).
fn holds_lock(pid: i32, fd: &OwnedFd) -> bool {
    let mut st: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd.as_raw_fd(), &mut st) } != 0 {
        return false;
    }
    let Ok(locks) = std::fs::read_to_string("/proc/locks") else {
        return false;
    };
    // `1: FLOCK  ADVISORY  WRITE 1234 00:1f:5678 0 EOF`; a waiter's line has `->` after the number
    locks.lines().any(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        f.len() >= 6
            && f[1] == "FLOCK"
            && f[4].parse() == Ok(pid)
            && f[5].rsplit(':').next().and_then(|i| i.parse::<u64>().ok()) == Some(st.st_ino)
    })
}

/// The write end of the signal pipe (the handler only writes a byte to it).
static SIGNAL_FD: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);

extern "C" fn on_signal(_: libc::c_int) {
    let fd = SIGNAL_FD.load(std::sync::atomic::Ordering::Relaxed);
    if fd >= 0 {
        let b = 1u8;
        unsafe { libc::write(fd, (&b as *const u8).cast(), 1) };
    }
}

/// SIGTERM, SIGINT and SIGUSR1 close it (animated): a pipe the loop reads.
fn signals() -> Result<OwnedFd, String> {
    let mut fds = [0; 2];
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        return Err(format!("pipe: {}", std::io::Error::last_os_error()));
    }
    SIGNAL_FD.store(fds[1], std::sync::atomic::Ordering::Relaxed);
    for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGUSR1] {
        unsafe {
            let mut sa: libc::sigaction = std::mem::zeroed();
            sa.sa_sigaction = on_signal as *const () as usize;
            sa.sa_flags = libc::SA_RESTART;
            libc::sigaction(sig, &sa, std::ptr::null_mut());
        }
    }
    Ok(unsafe { OwnedFd::from_raw_fd(fds[0]) })
}

/// `settings.json` changing while open (another window's change): the look again, from the CLI.
fn watch_settings(tx: calloop::channel::Sender<Msg>) {
    let dir = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|d| !d.is_empty())
        .or_else(|| std::env::var("HOME").ok().map(|h| format!("{h}/.config")));
    let Some(dir) = dir.map(|d| format!("{d}/liascape")) else {
        return;
    };
    std::thread::spawn(move || {
        let fd = unsafe { libc::inotify_init1(libc::IN_CLOEXEC) };
        if fd < 0 {
            return;
        }
        let Ok(c) = std::ffi::CString::new(dir) else { return };
        if unsafe { libc::inotify_add_watch(fd, c.as_ptr(), libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO) } < 0 {
            return;
        }
        let mut buf = [0u8; 4096];
        loop {
            let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
            if n <= 0 {
                return;
            }
            if !buf[..n as usize].windows(13).any(|w| w == b"settings.json") {
                continue;
            }
            if let Ok(l) = data::fetch(None)
                && tx.send(Msg::Look(l.look)).is_err()
            {
                return;
            }
        }
    });
}

fn run(t0: Instant) -> Result<i32, String> {
    let mut lp: EventLoop<'static, App> = EventLoop::try_new().map_err(|e| e.to_string())?;
    let (tx, rx) = calloop::channel::channel::<Msg>();

    // What to show, and the fonts, beside the window's start (the CLI takes ~60 ms, fontconfig tens)
    let (opened_tx, opened) = std::sync::mpsc::channel();
    {
        let list_tx = tx.clone();
        std::thread::spawn(move || {
            let _ = list_tx.send(Msg::Listing(data::fetch(Some(opened))));
        });
        let motion_tx = tx.clone();
        desktop_motion::start(move |r| {
            let _ = motion_tx.send(Msg::ReduceMotion(r));
        });
        let fonts_tx = tx.clone();
        std::thread::spawn(move || {
            let _ = fonts_tx.send(Msg::Fonts(text::Fonts::load()));
        });
    }

    let conn = Connection::connect_to_env().map_err(|e| format!("can't reach the Wayland display: {e}"))?;
    let (globals, queue) = registry_queue_init::<App>(&conn).map_err(|e| format!("wl_registry: {e}"))?;
    let qh = queue.handle();
    let compositor = CompositorState::bind(&globals, &qh).map_err(|e| format!("wl_compositor: {e}"))?;
    let layer_shell = LayerShell::bind(&globals, &qh).map_err(|_| {
        "the compositor has no wlr-layer-shell (zwlr_layer_shell_v1): the switcher runs on Hyprland, Sway, KDE \
         Plasma, river, Wayfire and other wlroots compositors, not GNOME"
            .to_string()
    })?;
    let shm = Shm::bind(&globals, &qh).ok();
    let screencopy = globals.bind(&qh, 1..=3, wl::CopyManager).ok();
    // told by its own globals, never by HYPRLAND_INSTANCE_SIGNATURE: a compositor started inside a Hyprland inherits that
    let hyprland = globals
        .contents()
        .with_list(|l| l.iter().any(|g| g.interface.starts_with("hyprland_")));
    let cursor_shape = CursorShapeManager::bind(&globals, &qh).ok();
    let text_input = globals.bind(&qh, 1..=1, ime::ImeManager).ok();

    let surface = compositor.create_surface(&qh);
    let layer = layer_shell.create_layer_surface(&qh, surface, Layer::Overlay, Some(NAMESPACE), None);
    layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
    layer.set_exclusive_zone(-1);
    layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
    layer.set_size(0, 0);
    layer.commit();

    let gfx = Gfx::new_wayland(conn.backend().display_ptr().cast())?;
    let r = render::Renderer::new(&gfx.gl)?;
    let tiles = tiles::Tiles::new()?;
    let wake = tiles.wake_dup()?;

    let registry = RegistryState::new(&globals);
    let outputs = OutputState::new(&globals, &qh);
    let seats = SeatState::new(&globals, &qh);
    let mut app = App::new(
        conn.clone(),
        qh,
        lp.handle(),
        registry,
        outputs,
        seats,
        compositor,
        layer,
        shm,
        screencopy,
        hyprland,
        cursor_shape,
        text_input,
        gfx,
        r,
        tiles,
        tx.clone(),
        opened_tx,
        t0,
    );

    let h = lp.handle();
    WaylandSource::new(conn.clone(), queue)
        .insert(h.clone())
        .map_err(|e| e.to_string())?;
    h.insert_source(rx, |ev, _, app: &mut App| {
        if let calloop::channel::Event::Msg(m) = ev {
            app.msg(m);
        }
    })
    .map_err(|e| e.to_string())?;
    h.insert_source(
        Generic::new(wake, Interest::READ, Mode::Level),
        |_, _, app: &mut App| {
            app.tiles_woken = true;
            app.tiles.drain_wake();
            Ok(PostAction::Continue)
        },
    )
    .map_err(|e| e.to_string())?;
    let sig = signals()?;
    h.insert_source(
        Generic::new(sig, Interest::READ, Mode::Level),
        |_, fd, app: &mut App| {
            let mut b = [0u8; 16];
            unsafe { libc::read(fd.as_raw_fd(), b.as_mut_ptr().cast(), b.len()) };
            app.close();
            Ok(PostAction::Continue)
        },
    )
    .map_err(|e| e.to_string())?;
    watch_settings(tx);

    let code = loop {
        let wait = if app.waiting() {
            Some(Duration::from_millis(8))
        } else {
            None
        };
        if let Err(e) = lp.dispatch(wait, &mut app) {
            eprintln!("liascape switcher: {e}");
            break 1;
        }
        if let Some(code) = app.after_dispatch() {
            let _ = app.conn.flush();
            break code;
        }
        if let Some(code) = app.exit.filter(|_| app.win.is_none()) {
            break code;
        }
    };
    // Never drop the app: dropping a preview's mpv core while its render context lives aborts in libmpv
    // (`mp_clients_destroy`), and main `_exit`s anyway. Guard: scripts/test-switcher.sh § drive "Esc closes".
    std::mem::forget(app);
    std::mem::forget(lp);
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::time::Duration;

    fn fresh(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn the_lock_never_follows_a_link() {
        // someone else's link where the lock goes: opening through it would truncate the file it names
        let d = fresh("lock-link");
        let victim = d.join("victim");
        std::fs::write(&victim, "keep").unwrap();
        std::os::unix::fs::symlink(&victim, d.join("liascape-switcher.lock")).unwrap();
        let r = single_instance_in(d.to_str().unwrap());
        assert_eq!(
            std::fs::read_to_string(&victim).unwrap(),
            "keep",
            "the lock went through the link"
        );
        assert!(r.is_err(), "a link in the lock's place must be refused, not used");
    }

    #[test]
    fn the_fallback_folder_must_be_this_users_own() {
        let d = fresh("lock-dirs");
        let made = d.join("made");
        private_dir(&made).expect("a new folder is made private");
        let mode = std::fs::metadata(&made).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700, "made with mode {mode:o}");

        let open = d.join("open");
        std::fs::create_dir(&open).unwrap();
        std::fs::set_permissions(&open, std::fs::Permissions::from_mode(0o777)).unwrap();
        assert!(
            private_dir(&open).is_err(),
            "a folder others can write to must be refused"
        );

        let link = d.join("link");
        std::os::unix::fs::symlink(&made, &link).unwrap();
        assert!(
            private_dir(&link).is_err(),
            "a link in the folder's place must be refused"
        );
    }

    /// Not a test: the child `a_pid_of_this_program_that_doesnt_hold_the_lock_is_never_signalled` starts, so it runs
    /// this same binary (the same name to the kernel) without holding the lock.
    #[test]
    #[ignore = "a helper the lock tests start as a child"]
    fn sleeper() {
        if std::env::var_os("LIASCAPE_SWITCHER_TEST_SLEEPER").is_some() {
            std::thread::sleep(Duration::from_secs(30));
        }
    }

    #[test]
    fn a_pid_of_this_program_that_doesnt_hold_the_lock_is_never_signalled() {
        // the file names a process of the same name that isn't the lock's holder (a name can be shared, or set): only
        // the holder the kernel lists is ever signalled
        let d = fresh("lock-same-name");
        let path = d.join("liascape-switcher.lock");
        let mut other = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--ignored", "--exact", "tests::sleeper"])
            .env("LIASCAPE_SWITCHER_TEST_SLEEPER", "1")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        std::fs::write(&path, format!("{}\n", other.id())).unwrap();
        let held = std::fs::OpenOptions::new().read(true).write(true).open(&path).unwrap();
        assert_eq!(
            unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
            0
        );

        let r = single_instance_in(d.to_str().unwrap());
        assert!(matches!(r, Ok(None)), "a held lock means another one is open");
        std::thread::sleep(Duration::from_millis(300));
        let alive = other.try_wait().unwrap().is_none();
        let _ = other.kill();
        let _ = other.wait();
        assert!(
            alive,
            "a process the lock's file named was signalled though it doesn't hold the lock"
        );
    }

    #[test]
    fn a_pid_in_the_lock_that_isnt_a_switcher_is_never_signalled() {
        // a lock held while its file still names another process (a stale pid, reused since): that one must live
        let d = fresh("lock-stale");
        let path = d.join("liascape-switcher.lock");
        let mut other = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        std::fs::write(&path, format!("{}\n", other.id())).unwrap();
        let held = std::fs::OpenOptions::new().read(true).write(true).open(&path).unwrap();
        assert_eq!(
            unsafe { libc::flock(held.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) },
            0
        );

        let r = single_instance_in(d.to_str().unwrap());
        assert!(matches!(r, Ok(None)), "a held lock means another one is open");
        std::thread::sleep(Duration::from_millis(300));
        let alive = other.try_wait().unwrap().is_none();
        let _ = other.kill();
        let _ = other.wait();
        assert!(
            alive,
            "the process the lock's file named was signalled though it isn't a switcher"
        );
    }
}
