//! liascape-tray: Liascape's tray icon, a StatusNotifierItem with a dbusmenu (ksni), driven by the backend's loopback
//! web API and its `/events` WebSocket. The backend starts it while "Show a tray icon" is on (Helpers/TrayHelper.cs) and
//! stops it when the setting goes off; it outlives the window and the backend, and with no backend its menu runs the CLI.
//! Idle it sleeps: the D-Bus thread in a read, the events thread in a socket read (or an inotify read with no backend),
//! the player thread in a socket read (or an inotify read with no player), the worker in a channel receive. Nothing wakes
//! it on a timer.
//!
//! liascape-tray [--launcher <the app's launcher>] [--cli <exe> [--cli-arg <arg>]...]

mod backend;
mod icon;
mod menu;
mod player;
mod portal;

use std::ffi::CString;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use ksni::blocking::TrayMethods;

fn usage() -> ! {
    eprintln!("usage: liascape-tray [--launcher <path>] [--cli <exe> [--cli-arg <arg>]...]");
    std::process::exit(2);
}

fn parse() -> backend::Opts {
    let mut o = backend::Opts { launcher: None, cli: None, cli_args: Vec::new() };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        let mut val = || args.next().unwrap_or_else(|| usage());
        match a.as_str() {
            "--launcher" => o.launcher = Some(val()),
            "--cli" => o.cli = Some(val()),
            "--cli-arg" => o.cli_args.push(val()),
            _ => usage(),
        }
    }
    o
}

/// One tray per user: an flock on `<config>/tray.lock`, held for the process's life (the kernel drops it when the process
/// ends, however it ends), with the pid in it for the backend (TrayHelper.RunningPid). A start racing one that is
/// exiting retries for half a second.
/// Without the lock (its file can't be opened) there is no tray: the backend couldn't find it, and would start another.
fn single_instance() -> Option<i32> {
    let dir = backend::config_dir();
    let _ = std::fs::create_dir_all(&dir);
    let path = CString::new(dir.join("tray.lock").as_os_str().as_encoded_bytes()).ok()?;
    // SAFETY: plain syscalls on a descriptor owned here, kept open (and locked) until the process ends
    unsafe {
        let fd = libc::open(path.as_ptr(), libc::O_RDWR | libc::O_CREAT | libc::O_CLOEXEC, 0o600);
        if fd < 0 {
            eprintln!("liascape-tray: can't open {}: {}", dir.join("tray.lock").display(), std::io::Error::last_os_error());
            std::process::exit(1);
        }
        for i in 0..5 {
            if libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) == 0 {
                let pid = format!("{}\n", std::process::id());
                libc::ftruncate(fd, 0);
                libc::pwrite(fd, pid.as_ptr().cast(), pid.len(), 0);
                return Some(fd);
            }
            if i < 4 {
                thread::sleep(Duration::from_millis(100));
            }
        }
        libc::close(fd);
    }
    None
}

fn main() {
    let opts = parse();
    // zbus would fall back to $XDG_RUNTIME_DIR/bus, the desktop's own, which a private environment (a test, a cron job) keeps
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none_or(|a| a.is_empty()) {
        eprintln!("liascape-tray: no DBUS_SESSION_BUS_ADDRESS: exiting");
        std::process::exit(1);
    }
    if single_instance().is_none() {
        eprintln!("liascape-tray: a tray already runs: exiting");
        return;
    }
    let (tx, rx) = mpsc::channel();
    let tray = menu::Tray {
        state: menu::State::default(),
        light: false,
        can_open: opts.launcher.is_some(),
        icons: icon::Icons::load(),
        tx: tx.clone(),
        scroll: menu::Scroll::default(),
    };
    // a bar that starts later finds it through the watcher; no watcher at all still leaves the item on the bus
    let handle = match tray.assume_sni_available(true).spawn() {
        Ok(h) => h,
        Err(e) => {
            eprintln!("liascape-tray: no session D-Bus to put the tray on: {e}");
            std::process::exit(1);
        }
    };
    portal::follow(handle.clone());
    let slot: backend::Slot = Arc::new(Mutex::new(None));
    {
        let (handle, slot, tx) = (handle.clone(), slot.clone(), tx.clone());
        thread::Builder::new().name("events".into()).spawn(move || backend::events(handle, slot, tx)).expect("a thread");
    }
    // the player's own events move the menu while no backend does (only the CLI's read can use them)
    if opts.cli.is_some() {
        let slot = slot.clone();
        thread::Builder::new().name("player".into()).spawn(move || player::listen(slot, tx)).expect("a thread");
    }
    backend::worker(rx, handle, slot, opts);
}
