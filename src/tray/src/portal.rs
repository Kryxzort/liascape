//! The desktop's light / dark preference: the XDG desktop portal's `org.freedesktop.appearance` `color-scheme`
//! (0 no preference, 1 dark, 2 light), read once and then followed through `SettingChanged`. Lavender only on an explicit
//! light preference; no portal (or no answer) keeps Night, the installed icon.
//! This thread also ends the tray with its session bus (a logout): the signal stream ends only when the connection does,
//! and a tray left on a dead bus would keep tray.lock and leave the next session without an icon.

use std::thread;

use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{OwnedValue, Value};

use crate::menu::Tray;

const NS: &str = "org.freedesktop.appearance";
const KEY: &str = "color-scheme";

fn is_light(v: &Value) -> Option<bool> {
    match v {
        Value::U32(n) => Some(*n == 2),
        Value::Value(inner) => is_light(inner),
        _ => None,
    }
}

pub fn follow(handle: ksni::blocking::Handle<Tray>) {
    thread::Builder::new()
        .name("portal".into())
        .spawn(move || {
            let why = run(&handle).err().map(|e| format!(" ({e})")).unwrap_or_default();
            eprintln!("liascape-tray: the session bus is gone{why}: exiting");
            std::process::exit(0);
        })
        .expect("a thread");
}

// Returns only when the bus connection is gone (a portal that isn't there or doesn't answer is no reason to)
fn run(handle: &ksni::blocking::Handle<Tray>) -> zbus::Result<()> {
    let conn = Connection::session()?;
    let p = Proxy::new(&conn, "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.Settings")?;
    // subscribed before the read: a change between the two isn't lost
    let changes = p.receive_signal("SettingChanged")?;
    let set = |light: bool| {
        handle.update(|t| t.light = light);
    };
    match p.call::<_, _, OwnedValue>("ReadOne", &(NS, KEY)) {
        Ok(v) => {
            if let Some(l) = is_light(&v) {
                set(l)
            }
        }
        Err(e) => eprintln!("liascape-tray: the portal's color-scheme: {e}"),
    }
    for msg in changes {
        let Ok((ns, key, v)) = msg.body().deserialize::<(String, String, OwnedValue)>() else { continue };
        if ns == NS && key == KEY {
            if let Some(l) = is_light(&v) {
                set(l)
            }
        }
    }
    Ok(())
}
