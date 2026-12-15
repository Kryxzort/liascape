//! The desktop's own reduce-motion, which the app's window follows (`prefers-reduced-motion`): the XDG settings
//! portal's `org.gnome.desktop.interface` `enable-animations` (GNOME, and any portal backend that serves it), else KDE's
//! `kdeglobals` `AnimationDurationFactor` of 0. Read once at the switcher's start, off the loop and bounded: a silent
//! or slow bus answers "no preference" (the switcher moves once it is known), and it never delays the open.

use std::time::Duration;

/// How long the portal may take; the whole read is bounded by it, a name that never answers included.
pub const WAIT: Duration = Duration::from_millis(250);

/// Read the preference on its own thread and hand it to `done`: returns at once, so nothing on the opening path ever
/// waits on the bus, its connection setup or the KDE file. True means the desktop asks for less motion.
pub fn start(done: impl FnOnce(bool) + Send + 'static) {
    let bus = std::env::var("DBUS_SESSION_BUS_ADDRESS").ok().filter(|a| !a.is_empty());
    std::thread::spawn(move || done(reduced(bus.as_deref())));
}

fn reduced(bus: Option<&str>) -> bool {
    reduced_within(bus.map(str::to_string), kde_factor_zero, WAIT)
}

/// The portal, then `fallback` (the KDE file) when it gave no answer, the two together bounded by `wait`: a stalled
/// home filesystem under the file read answers "no preference" (false) on time, it never leaves the caller waiting.
fn reduced_within(bus: Option<String>, fallback: fn() -> bool, wait: Duration) -> bool {
    let started = std::time::Instant::now();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let from_portal = bus.and_then(|a| portal_animations(&a, wait));
        let _ = tx.send(match from_portal {
            Some(on) => !on,
            None => fallback(),
        });
    });
    rx.recv_timeout(wait.saturating_sub(started.elapsed())).unwrap_or(false)
}

/// The portal's `enable-animations` on the bus at `address`: None when nothing answers within `wait`.
pub fn portal_animations(address: &str, wait: Duration) -> Option<bool> {
    let address = address.to_string();
    let (tx, rx) = std::sync::mpsc::channel();
    // a thread, so even a connect that stalls is cut by `wait`; it is left to finish alone
    std::thread::spawn(move || {
        let _ = tx.send(read_portal(&address, wait));
    });
    rx.recv_timeout(wait).ok().flatten()
}

fn read_portal(address: &str, wait: Duration) -> Option<bool> {
    let conn = zbus::blocking::connection::Builder::address(address)
        .ok()?
        .method_timeout(wait)
        .build()
        .ok()?;
    let reply = conn
        .call_method(
            Some("org.freedesktop.portal.Desktop"),
            "/org/freedesktop/portal/desktop",
            Some("org.freedesktop.portal.Settings"),
            "Read",
            &("org.gnome.desktop.interface", "enable-animations"),
        )
        .ok()?;
    // Read answers a variant holding a variant (v1); some backends answer the bool in one
    let v: zbus::zvariant::OwnedValue = reply.body().deserialize().ok()?;
    let mut inner: &zbus::zvariant::Value = &v;
    while let zbus::zvariant::Value::Value(i) = inner {
        inner = i;
    }
    match inner {
        zbus::zvariant::Value::Bool(b) => Some(*b),
        _ => None,
    }
}

fn kde_factor_zero() -> bool {
    kde_factor_zero_in(&config_dirs())
}

/// KConfig's search order for `kdeglobals`, highest priority first: the user's config home, then each
/// `XDG_CONFIG_DIRS` entry in order (`/etc/xdg` when unset).
fn config_dirs() -> Vec<std::path::PathBuf> {
    let env = |k: &str| std::env::var(k).ok().filter(|d| !d.is_empty());
    let home = env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| format!("{h}/.config")));
    let system = env("XDG_CONFIG_DIRS").unwrap_or_else(|| "/etc/xdg".to_string());
    home.into_iter()
        .chain(system.split(':').filter(|d| !d.is_empty()).map(str::to_string))
        .map(std::path::PathBuf::from)
        .collect()
}

/// The effective `AnimationDurationFactor` over the `kdeglobals` of `dirs` (highest priority first): the first file
/// that sets it decides, so the user's file overrides a system one and a system 0 holds until the user sets a value.
fn kde_factor_zero_in(dirs: &[std::path::PathBuf]) -> bool {
    dirs.iter()
        .filter_map(|d| std::fs::read_to_string(d.join("kdeglobals")).ok())
        .find_map(|s| kde_factor(&s))
        .is_some_and(|f| f <= 0.0)
}

/// `[KDE]` `AnimationDurationFactor` (Plasma's "Animation speed" slider; 0 is instant): None when the file sets none.
fn kde_factor(ini: &str) -> Option<f64> {
    let mut in_kde = false;
    for line in ini.lines().map(str::trim) {
        if line.starts_with('[') {
            in_kde = line == "[KDE]";
        } else if in_kde
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "AnimationDurationFactor"
        {
            return value.trim().parse::<f64>().ok();
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    use std::time::Instant;

    fn kde_factor_is_zero(ini: &str) -> bool {
        kde_factor(ini).is_some_and(|f| f <= 0.0)
    }

    struct Portal {
        animations: bool,
        delay: Duration,
    }

    #[zbus::interface(name = "org.freedesktop.portal.Settings")]
    impl Portal {
        fn read(&self, _ns: &str, _key: &str) -> zbus::zvariant::OwnedValue {
            std::thread::sleep(self.delay);
            let inner = zbus::zvariant::Value::Bool(self.animations);
            zbus::zvariant::Value::Value(Box::new(inner)).try_to_owned().unwrap()
        }
    }

    struct Bus(Child, String);
    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn bus() -> Bus {
        let mut c = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--print-address=1"])
            // no service files: the host's own portal must never be started by this private bus
            .env("XDG_DATA_DIRS", "/nonexistent")
            .env("XDG_DATA_HOME", "/nonexistent")
            .stdout(Stdio::piped())
            .spawn()
            .expect("dbus-daemon (the dev shell has it)");
        let mut addr = String::new();
        BufReader::new(c.stdout.take().unwrap()).read_line(&mut addr).unwrap();
        Bus(c, addr.trim().to_string())
    }

    fn serve(addr: &str, p: Portal) -> zbus::blocking::Connection {
        zbus::blocking::connection::Builder::address(addr)
            .unwrap()
            .name("org.freedesktop.portal.Desktop")
            .unwrap()
            .serve_at("/org/freedesktop/portal/desktop", p)
            .unwrap()
            .build()
            .unwrap()
    }

    #[test]
    fn the_portal_saying_animations_off_reads_as_reduced() {
        let b = bus();
        let _s = serve(&b.1, Portal { animations: false, delay: Duration::ZERO });
        assert_eq!(portal_animations(&b.1, WAIT), Some(false));
    }

    #[test]
    fn the_portal_saying_animations_on_reads_as_motion() {
        let b = bus();
        let _s = serve(&b.1, Portal { animations: true, delay: Duration::ZERO });
        assert_eq!(portal_animations(&b.1, WAIT), Some(true));
    }

    #[test]
    fn no_portal_answers_no_preference() {
        let b = bus();
        assert_eq!(portal_animations(&b.1, WAIT), None);
        assert_eq!(portal_animations("unix:path=/nonexistent/bus", WAIT), None);
    }

    #[test]
    fn a_slow_portal_is_given_up_on_within_the_bound() {
        let b = bus();
        let _s = serve(&b.1, Portal { animations: false, delay: Duration::from_secs(3) });
        let t = Instant::now();
        assert_eq!(portal_animations(&b.1, WAIT), None);
        assert!(t.elapsed() < WAIT + Duration::from_millis(60), "waited {:?}", t.elapsed());
    }

    #[test]
    fn starting_the_read_never_waits_on_a_slow_portal() {
        let b = bus();
        let _s = serve(&b.1, Portal { animations: false, delay: Duration::from_secs(3) });
        // nextest runs each test in its own process, so no other thread reads the environment
        unsafe { std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &b.1) };
        let (tx, rx) = std::sync::mpsc::channel();
        let t = Instant::now();
        start(move |r| {
            let _ = tx.send(r);
        });
        assert!(t.elapsed() < Duration::from_millis(20), "start blocked {:?}", t.elapsed());
        rx.recv_timeout(WAIT + Duration::from_millis(500)).expect("answers within the bound");
    }

    #[test]
    fn a_stalled_fallback_still_answers_within_the_bound() {
        fn stalls() -> bool {
            std::thread::sleep(Duration::from_secs(3));
            true
        }
        let t = Instant::now();
        assert!(!reduced_within(None, stalls, WAIT));
        assert!(t.elapsed() < WAIT + Duration::from_millis(60), "waited {:?}", t.elapsed());
        // a fallback that answers in time is kept
        assert!(reduced_within(None, || true, WAIT));
    }

    #[test]
    fn kde_reads_its_animation_factor() {
        assert!(kde_factor_is_zero("[General]\nx=1\n[KDE]\nAnimationDurationFactor=0\n"));
        assert!(kde_factor_is_zero("[KDE]\nAnimationDurationFactor=0.0"));
        assert!(!kde_factor_is_zero("[KDE]\nAnimationDurationFactor=0.5"));
        assert!(!kde_factor_is_zero("[Other]\nAnimationDurationFactor=0"));
        assert!(!kde_factor_is_zero(""));
    }

    #[test]
    fn kde_reads_the_factor_with_spaces_around_the_equals() {
        assert!(kde_factor_is_zero("[KDE]\nAnimationDurationFactor = 0\n"));
        assert!(kde_factor_is_zero("[KDE]\n  AnimationDurationFactor\t=\t0.0  \n"));
        assert!(!kde_factor_is_zero("[KDE]\nAnimationDurationFactor = 0.5\n"));
        // only the [KDE] group's key counts
        assert!(!kde_factor_is_zero("[Other]\nAnimationDurationFactor = 0\n[KDE]\nOtherKey = 0\n"));
        assert!(!kde_factor_is_zero("[KDE]\nXAnimationDurationFactor = 0\n"));
    }

    /// Folders holding a `kdeglobals` each (None: no file), highest priority first.
    fn globals(tag: &str, files: &[Option<&str>]) -> Vec<std::path::PathBuf> {
        let root = std::env::temp_dir().join(format!("liascape-kde-{tag}-{}", std::process::id()));
        files
            .iter()
            .enumerate()
            .map(|(i, f)| {
                let d = root.join(i.to_string());
                std::fs::create_dir_all(&d).unwrap();
                if let Some(f) = f {
                    std::fs::write(d.join("kdeglobals"), f).unwrap();
                }
                d
            })
            .collect()
    }

    const ZERO: &str = "[KDE]\nAnimationDurationFactor=0\n";
    const HALF: &str = "[KDE]\nAnimationDurationFactor=0.5\n";

    #[test]
    fn a_system_kdeglobals_with_the_factor_zero_reduces_motion() {
        assert!(kde_factor_zero_in(&globals("system", &[None, Some(ZERO)])));
        assert!(kde_factor_zero_in(&globals("system-no-user-file", &[Some("[General]\nx=1\n"), Some(ZERO)])));
    }

    #[test]
    fn the_users_kdeglobals_overrides_the_system_ones() {
        assert!(!kde_factor_zero_in(&globals("user-on", &[Some(HALF), Some(ZERO)])));
        assert!(kde_factor_zero_in(&globals("user-off", &[Some(ZERO), Some(HALF)])));
        // the earlier XDG_CONFIG_DIRS entry wins over a later one
        assert!(!kde_factor_zero_in(&globals("dirs", &[None, Some(HALF), Some(ZERO)])));
    }
}
