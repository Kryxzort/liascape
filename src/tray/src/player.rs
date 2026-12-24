//! The player's own events, for a menu with no backend (the app closed): a rotation goes on in the player, and a bar that
//! never sends dbusmenu's `AboutToShow` (noctalia 5 doesn't reliably) would show the wallpaper of the last read. The
//! tray subscribes to the player's command socket for the events that name a new wallpaper or a pause or resume of the
//! user's, and asks the CLI for the state once a burst of them settled (`Cmd::Refresh`, the same read a click makes). A
//! connected backend keeps the menu right through its own events, so then nothing is asked.
//!
//! Nothing here wakes on a timer: the thread sleeps in a socket read, or, with no player (not started yet, exited),
//! in an inotify read of the socket's directory until the socket appears; a connect that races the player's bind is
//! tried again a few times at growing gaps, then waits for the next creation. The player's socket is
//! `$LIASCAPE_PLAYER_SOCKET`, else `$XDG_RUNTIME_DIR/liascape/liascape-player.sock` (src/player/src/paths.rs).

use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::thread;
use std::time::{Duration, Instant};

use crate::backend::{Slot, Watch};
use crate::menu::Cmd;

/// The event kinds (prefixes, as `subscribe` takes them) after which what the menu shows may have changed: a switch starts
/// (`cur:*` names its B from there), one ends without B (failed, cancelled), the player stops, the user pauses or resumes
/// (`player.user_paused`: the player's own `player.paused` is the effective pause and also fires for a cover-hold, a window
/// over the wallpaper, which the menu doesn't show and would cost a CLI read each time). Nothing that ticks or reports a
/// position.
pub const TOPICS: [&str; 5] =
    ["transition.started", "transition.failed", "transition.cancelled", "player.stopped", "player.user_paused"];

/// A burst of one switch's events is one read: it waits for this much quiet, one second at most
const SETTLE: Duration = Duration::from_millis(150);
const SETTLE_MAX: Duration = Duration::from_secs(1);
/// A connect that is refused (the player's bind and listen are two steps) is tried again after these gaps
const RETRY_GAPS_MS: [u64; 5] = [50, 100, 200, 400, 800];

pub fn socket() -> PathBuf {
    if let Some(p) = std::env::var_os("LIASCAPE_PLAYER_SOCKET").filter(|p| !p.is_empty()) {
        return PathBuf::from(p);
    }
    let run = std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|p| !p.is_empty())
        .map(PathBuf::from)
        // SAFETY: getuid cannot fail
        .unwrap_or_else(|| PathBuf::from(format!("/run/user/{}", unsafe { libc::getuid() })));
    run.join("liascape/liascape-player.sock")
}

/// Does this line from the player name an event the tray asked for?
fn wanted(line: &str) -> bool {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(line) else { return false };
    v.get("event").and_then(|e| e.as_str()).is_some_and(|k| TOPICS.iter().any(|t| k.starts_with(t)))
}

/// Is this line the player's answer to the tray's `subscribe` (id 1)?
fn acked(line: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(line).is_ok_and(|v| v.get("id").and_then(|i| i.as_u64()) == Some(1))
}

/// A state read, unless a connected backend's own events keep the menu right (its read is the better one)
fn refresh(slot: &Slot, tx: &Sender<Cmd>) {
    if slot.lock().unwrap().is_none() {
        let _ = tx.send(Cmd::Refresh);
    }
}

/// One connection's life: subscribed, asleep in a read, a settled burst asks for a state read. Ends with the player.
/// The subscription's answer counts as an event (a switch before it took was never heard), and so does the end: a
/// player gone inside a burst's settle, or with no event at all, has changed what plays.
fn session(stream: UnixStream, slot: &Slot, tx: &Sender<Cmd>) {
    session_events(&stream, slot, tx);
    refresh(slot, tx);
}

fn session_events(stream: &UnixStream, slot: &Slot, tx: &Sender<Cmd>) {
    let sub = serde_json::json!({ "id": 1, "cmd": "subscribe", "args": { "topics": TOPICS } });
    let mut w = stream;
    if writeln!(w, "{sub}").is_err() {
        return;
    }
    let mut rd = BufReader::new(stream);
    let mut line = String::new();
    // since when events wait to be read, and when the latest came
    let mut dirty: Option<(Instant, Instant)> = None;
    loop {
        // no timeout while nothing waits: the thread sleeps in read() until the player sends something
        let wait = dirty.map(|(first, last)| {
            let quiet = SETTLE.saturating_sub(last.elapsed());
            quiet.min(SETTLE_MAX.saturating_sub(first.elapsed())).max(Duration::from_millis(1))
        });
        if stream.set_read_timeout(wait).is_err() {
            return;
        }
        match rd.read_line(&mut line) {
            Ok(0) => return,
            Ok(_) => {
                if wanted(&line) || acked(&line) {
                    let now = Instant::now();
                    dirty = Some((dirty.map_or(now, |d| d.0), now));
                }
                line.clear();
            }
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
            Err(_) => return,
        }
        if let Some((first, last)) = dirty
            && (last.elapsed() >= SETTLE || first.elapsed() >= SETTLE_MAX)
        {
            dirty = None;
            refresh(slot, tx);
        }
    }
}

/// Connects, trying again while the socket exists but refuses (a bind not yet listening, a leftover of a dead player)
fn connect() -> Option<UnixStream> {
    let path = socket();
    for gap in RETRY_GAPS_MS.iter().map(|g| Some(*g)).chain([None]) {
        match UnixStream::connect(&path) {
            Ok(s) => return Some(s),
            Err(e) if e.kind() == io::ErrorKind::ConnectionRefused => thread::sleep(Duration::from_millis(gap?)),
            // no socket: asleep until it is created
            Err(_) => return None,
        }
    }
    None
}

/// The listener (never returns): connected → events; no player → asleep until its socket is created
pub fn listen(slot: Slot, tx: Sender<Cmd>) -> ! {
    let path = socket();
    let (dir, file) = match (path.parent(), path.file_name()) {
        (Some(d), Some(f)) => (d.to_path_buf(), f.as_bytes().to_vec()),
        _ => loop {
            thread::park()
        },
    };
    // the player's own directory is 0700; a directory made here (a player not started yet) is the same
    let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir);
    let Some(watch) = Watch::new(&dir, libc::IN_CREATE | libc::IN_MOVED_TO) else {
        eprintln!("liascape-tray: can't watch {} for the player: its events are not followed", dir.display());
        loop {
            thread::park()
        }
    };
    loop {
        // what was created while connected is old news; a creation after this point wakes the wait below
        watch.written(&file, false);
        if let Some(stream) = connect() {
            session(stream, &slot, &tx);
            continue;
        }
        watch.written(&file, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_wallpaper_changes_are_wanted() {
        assert!(wanted(r#"{"event":"transition.started","corr":"c"}"#));
        assert!(wanted(r#"{"event":"transition.failed"}"#));
        assert!(wanted(r#"{"event":"player.stopped"}"#));
        assert!(wanted(r#"{"event":"player.user_paused","paused":true}"#));
        assert!(!wanted(r#"{"event":"player.paused","cover_hold":true}"#));
        assert!(!wanted(r#"{"event":"transition.scheduled"}"#));
        assert!(!wanted(r#"{"event":"source.position"}"#));
        assert!(!wanted(r#"{"id":1,"ok":true,"result":{"topics":[]}}"#));
        assert!(!wanted("not json"));
    }

    #[test]
    fn the_subscription_answer_is_acked() {
        assert!(acked(r#"{"id":1,"ok":true,"result":{"topics":[]}}"#));
        assert!(!acked(r#"{"event":"transition.started"}"#));
        assert!(!acked(r#"{"id":2,"ok":true}"#));
    }
}
