//! The desktop behind the switcher on KDE Plasma, whose KWin has no wlr-screencopy: one picture of the switcher's
//! screen through KWin's own `org.kde.KWin.ScreenShot2` (`CaptureScreen`, its pixels raw down a pipe), blurred like a
//! screencopy's (`App::blur_desktop`). KWin leaves the caller's own windows out of it (`hide-caller-windows`), so the
//! switcher's surface is never in the picture.
//!
//! Asked off the loop and bounded by [`WAIT`]; the open itself never waits longer than the screencopy's
//! `CAPTURE_WAIT_MS`. A KWin that refuses (before Plasma 6.8 it serves only a program a desktop entry names with
//! `X-KDE-DBUS-Restricted-Interfaces=org.kde.KWin.ScreenShot2`: scripts/install.sh and flake.nix write
//! `liascape-switcher.desktop`), a bus with no KWin, or an answer too late leaves the dim alone.
//! Guard: this file's tests (a stand-in KWin on a private bus) and scripts/test-switcher.sh § kwin (a headless KWin).

use std::collections::HashMap;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::{Duration, Instant};

use sctk::reexports::client::protocol::wl_shm;
use serde_json::json;
use smithay_client_toolkit as sctk;
use zbus::zvariant::{Fd, OwnedValue, Value};

use crate::app::{App, Capture};
use crate::turn::Uv;

/// How long KWin's answer and its pixels may take. The open gives up sooner on its own; this only ends the thread.
/// zbus has no limit for the connection itself: a bus that never finishes its handshake leaves the thread waiting until
/// the switcher exits. Guard: scripts/test-switcher.sh § kwin "with a bus that never answers"
pub const WAIT: Duration = Duration::from_millis(1500);

const SERVICE: &str = "org.kde.KWin";
const PATH: &str = "/org/kde/KWin/ScreenShot2";
const IFACE: &str = "org.kde.KWin.ScreenShot2";

/// One screen's picture as KWin sent it.
pub struct Shot {
    pub format: wl_shm::Format,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub px: Vec<u8>,
}

/// Whether there is a session bus to ask KWin on.
pub fn possible() -> bool {
    std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some_and(|a| !a.is_empty())
        || std::env::var_os("XDG_RUNTIME_DIR").is_some_and(|d| std::path::Path::new(&d).join("bus").exists())
}

/// Ask for the picture of `screen` (the output's name; else KWin's active screen, where the switcher opens): the answer
/// comes back on the loop.
pub fn ask(app: &mut App, screen: Option<String>) {
    let (tx, rx) = calloop::channel::channel();
    let asked = app.now();
    let added = app.handle.insert_source(rx, move |ev, _, app: &mut App| {
        if let calloop::channel::Event::Msg(res) = ev {
            answered(app, res, asked);
        }
    });
    if added.is_err() {
        app.capture = Capture::Failed;
        return;
    }
    app.capture = Capture::Asking;
    std::thread::spawn(move || {
        let _ = tx.send(shoot(None, screen.as_deref(), WAIT));
    });
}

fn answered(app: &mut App, res: Result<Shot, String>, asked: f64) {
    if !matches!(app.capture, Capture::Asking) {
        // given up on: the switcher opened on the dim, and a picture now could hold it
        return;
    }
    let ms = ((app.now() - asked) * 10.0).round() / 10.0;
    match res {
        Ok(s) => {
            app.trace(
                "desktop",
                json!({ "via": "kwin", "size": [s.width, s.height], "took_ms": ms }),
            );
            app.blur_desktop(&s.px, (s.format, s.width, s.height, s.stride), Uv::UPRIGHT);
        }
        Err(e) => {
            app.trace("desktop", json!({ "via": "kwin", "error": e, "took_ms": ms }));
            eprintln!("liascape-switcher: {e}: the backdrop is dimmed, not blurred");
            app.capture = Capture::Failed;
            app.dirty = true;
        }
    }
}

/// Take the picture: on the bus at `address` (else the session's), of `screen` (else the active one), within `wait`.
pub fn shoot(address: Option<&str>, screen: Option<&str>, wait: Duration) -> Result<Shot, String> {
    let until = Instant::now() + wait;
    let builder = match address {
        Some(a) => zbus::blocking::connection::Builder::address(a),
        None => zbus::blocking::connection::Builder::session(),
    }
    .map_err(|e| format!("no session bus: {e}"))?;
    let conn = builder
        .method_timeout(wait)
        .build()
        .map_err(|e| format!("no session bus: {e}"))?;
    let (rd, wr) = pipe()?;
    let options: HashMap<&str, Value> = HashMap::from([
        // in the output's own pixels, as the switcher's buffer is
        ("native-resolution", Value::Bool(true)),
        ("include-cursor", Value::Bool(false)),
        // KWin's default, said: the switcher's own surface never in the picture
        ("hide-caller-windows", Value::Bool(true)),
    ]);
    let reply = match screen {
        Some(s) => conn.call_method(
            Some(SERVICE),
            PATH,
            Some(IFACE),
            "CaptureScreen",
            &(s, &options, Fd::from(&wr)),
        ),
        None => conn.call_method(
            Some(SERVICE),
            PATH,
            Some(IFACE),
            "CaptureActiveScreen",
            &(&options, Fd::from(&wr)),
        ),
    }
    .map_err(|e| format!("KWin took no screenshot: {e}"))?;
    // KWin holds its own copy: the pipe ends once it has written
    drop(wr);
    let fields: HashMap<String, OwnedValue> = reply
        .body()
        .deserialize()
        .map_err(|e| format!("KWin's screenshot answer: {e}"))?;
    let num = |k: &str| {
        fields
            .get(k)
            .and_then(|v| u32::try_from(v).ok())
            .ok_or_else(|| format!("KWin's screenshot answer has no {k}"))
    };
    let kind = fields
        .get("type")
        .and_then(|v| <&str>::try_from(v).ok())
        .unwrap_or("raw");
    if kind != "raw" {
        return Err(format!("KWin's screenshot comes as {kind}, not raw pixels"));
    }
    let (q, width, height, stride) = (num("format")?, num("width")?, num("height")?, num("stride")?);
    let format = shm_format(q).ok_or_else(|| format!("KWin's screenshot is in a format the blur can't read ({q})"))?;
    let bpp = crate::app::upload_format(format).map_or(4, |(b, ..)| b as u32);
    if width == 0 || height == 0 || stride < width * bpp {
        return Err(format!("KWin's screenshot is {width}×{height}, {stride} bytes a row"));
    }
    let px = read_all(&rd, stride as usize * height as usize, until)?;
    Ok(Shot {
        format,
        width,
        height,
        stride,
        px,
    })
}

fn pipe() -> Result<(OwnedFd, OwnedFd), String> {
    let mut fds = [0; 2];
    // SAFETY: pipe2 fills both on success; each is then owned once
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        return Err(format!(
            "no pipe for KWin's screenshot: {}",
            std::io::Error::last_os_error()
        ));
    }
    // SAFETY: fresh descriptors, owned by nothing else
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

/// Read exactly `len` bytes from the (non-blocking) pipe before `until`: fewer by then, or an end before them, is an
/// error.
fn read_all(fd: &OwnedFd, len: usize, until: Instant) -> Result<Vec<u8>, String> {
    let mut px = vec![0u8; len];
    let mut got = 0;
    while got < len {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(format!("KWin's screenshot came too slowly ({got} of {len} bytes)"));
        }
        let mut p = libc::pollfd {
            fd: fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        // SAFETY: one valid pollfd
        let r = unsafe { libc::poll(&mut p, 1, left.as_millis().clamp(1, i32::MAX as u128) as i32) };
        if r < 0 {
            let e = std::io::Error::last_os_error();
            if e.kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err(format!("KWin's screenshot: {e}"));
        }
        if r == 0 {
            continue;
        }
        // SAFETY: reading into the unfilled tail of `px`
        let n = unsafe { libc::read(fd.as_raw_fd(), px[got..].as_mut_ptr().cast(), len - got) };
        match n {
            0 => return Err(format!("KWin's screenshot ended early ({got} of {len} bytes)")),
            n if n > 0 => got += n as usize,
            _ => {
                let e = std::io::Error::last_os_error();
                if !matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::Interrupted
                ) {
                    return Err(format!("KWin's screenshot: {e}"));
                }
            }
        }
    }
    Ok(px)
}

/// QImage's formats (the `format` KWin answers, `QImage::Format`) as the shm format of the same bytes in memory, which
/// `app.rs` `upload_format` reads. QImage's 32-bit formats are native-endian words like DRM's: ARGB32 is B, G, R, A in
/// memory (XRGB8888), RGBA8888 is bytes in that order (XBGR8888), RGB30 is 2-10-10-10 with red on top (XRGB2101010).
pub fn shm_format(q: u32) -> Option<wl_shm::Format> {
    use wl_shm::Format as F;
    Some(match q {
        4 => F::Xrgb8888,       // RGB32
        5 | 6 => F::Argb8888,   // ARGB32 (premultiplied too)
        13 => F::Bgr888,        // RGB888: R, G, B bytes
        16 => F::Xbgr8888,      // RGBX8888
        17 | 18 => F::Abgr8888, // RGBA8888 (premultiplied too)
        19 => F::Xbgr2101010,   // BGR30
        20 => F::Abgr2101010,   // A2BGR30 premultiplied
        21 => F::Xrgb2101010,   // RGB30
        22 => F::Argb2101010,   // A2RGB30 premultiplied
        29 => F::Rgb888,        // BGR888: B, G, R bytes
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::process::{Child, Command, Stdio};
    use std::sync::{Arc, Mutex};

    /// A private session bus (its own dbus-daemon): None when there is no dbus-daemon to run.
    struct Bus {
        child: Child,
        addr: String,
    }

    impl Bus {
        fn start(tag: &str) -> Option<Bus> {
            let dir = std::env::temp_dir().join(format!("kwin-bus-{tag}"));
            std::fs::create_dir_all(&dir).ok()?;
            let addr = format!("unix:path={}", dir.join("bus").display());
            let child = match Command::new("dbus-daemon")
                .args(["--session", "--nofork", &format!("--address={addr}")])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
            {
                Ok(c) => c,
                Err(_) => {
                    println!("SKIP: no dbus-daemon");
                    return None;
                }
            };
            let until = Instant::now() + Duration::from_secs(5);
            while !dir.join("bus").exists() {
                assert!(Instant::now() < until, "the private bus never came up");
                std::thread::sleep(Duration::from_millis(10));
            }
            Some(Bus { child, addr })
        }
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    /// What the stand-in KWin does with a request.
    #[derive(Clone)]
    enum Act {
        /// Answer with these fields, then write these bytes and close the pipe.
        Send(HashMap<String, u32>, &'static str, Vec<u8>),
        /// Answer with an error.
        Refuse,
        /// Never answer (in time).
        Stall,
        /// Answer, then keep the pipe open and write nothing.
        Hold(HashMap<String, u32>),
    }

    /// Each request's screen name and its boolean options.
    type Asked = Arc<Mutex<Vec<(String, HashMap<String, bool>)>>>;

    /// A stand-in for KWin's ScreenShot2: records what it was asked.
    struct FakeKwin {
        act: Act,
        asked: Asked,
        held: Arc<Mutex<Vec<zbus::zvariant::OwnedFd>>>,
    }

    impl FakeKwin {
        fn reply(
            &self,
            screen: String,
            options: HashMap<String, OwnedValue>,
            pipe: zbus::zvariant::OwnedFd,
        ) -> zbus::fdo::Result<HashMap<String, OwnedValue>> {
            let opts = options
                .iter()
                .filter_map(|(k, v)| bool::try_from(v).ok().map(|b| (k.clone(), b)))
                .collect();
            self.asked.lock().unwrap().push((screen, opts));
            let fields = |f: &HashMap<String, u32>, ty: &str| {
                let mut m: HashMap<String, OwnedValue> =
                    f.iter().map(|(k, v)| (k.clone(), OwnedValue::from(*v))).collect();
                m.insert("type".into(), Value::from(ty).try_into().unwrap());
                m
            };
            match &self.act {
                Act::Send(f, ty, bytes) => {
                    let bytes = bytes.clone();
                    // after the answer, as KWin writes from its thread pool
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(20));
                        let fd: std::os::fd::OwnedFd = pipe.into();
                        let _ = std::fs::File::from(fd).write_all(&bytes);
                    });
                    Ok(fields(f, ty))
                }
                Act::Refuse => Err(zbus::fdo::Error::Failed("Invalid screen requested".into())),
                Act::Stall => {
                    std::thread::sleep(Duration::from_secs(4));
                    Err(zbus::fdo::Error::Failed("too late".into()))
                }
                Act::Hold(f) => {
                    self.held.lock().unwrap().push(pipe);
                    Ok(fields(f, "raw"))
                }
            }
        }
    }

    #[zbus::interface(name = "org.kde.KWin.ScreenShot2")]
    impl FakeKwin {
        fn capture_screen(
            &self,
            name: String,
            options: HashMap<String, OwnedValue>,
            pipe: zbus::zvariant::OwnedFd,
        ) -> zbus::fdo::Result<HashMap<String, OwnedValue>> {
            self.reply(name, options, pipe)
        }

        fn capture_active_screen(
            &self,
            options: HashMap<String, OwnedValue>,
            pipe: zbus::zvariant::OwnedFd,
        ) -> zbus::fdo::Result<HashMap<String, OwnedValue>> {
            self.reply("(active)".into(), options, pipe)
        }
    }

    fn kwin(bus: &Bus, act: Act) -> (zbus::blocking::Connection, Asked) {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let fake = FakeKwin {
            act,
            asked: asked.clone(),
            held: Arc::new(Mutex::new(Vec::new())),
        };
        let conn = zbus::blocking::connection::Builder::address(bus.addr.as_str())
            .unwrap()
            .name(SERVICE)
            .unwrap()
            .serve_at(PATH, fake)
            .unwrap()
            .build()
            .unwrap();
        (conn, asked)
    }

    fn meta(format: u32, w: u32, h: u32, stride: u32) -> HashMap<String, u32> {
        [("format", format), ("width", w), ("height", h), ("stride", stride)]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect()
    }

    const WAIT_T: Duration = Duration::from_millis(600);

    #[test]
    fn a_screen_comes_back_as_its_pixels() {
        let Some(bus) = Bus::start("ok") else { return };
        // 3 × 2 premultiplied ARGB32 (QImage 6), rows padded to 16 bytes
        let px: Vec<u8> = (0..32).collect();
        let (_kw, asked) = kwin(&bus, Act::Send(meta(6, 3, 2, 16), "raw", px.clone()));
        let shot = shoot(Some(&bus.addr), Some("DP-1"), WAIT_T).expect("the picture");
        assert_eq!((shot.width, shot.height, shot.stride), (3, 2, 16));
        assert_eq!(shot.format, wl_shm::Format::Argb8888);
        assert_eq!(shot.px, px, "the pipe's bytes, all of them");
        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 1, "one request");
        assert_eq!(asked[0].0, "DP-1", "the switcher's own screen, by its name");
        let o = &asked[0].1;
        assert_eq!(
            o.get("native-resolution"),
            Some(&true),
            "in the output's pixels, as the buffer is"
        );
        assert_eq!(o.get("include-cursor"), Some(&false));
        assert_eq!(
            o.get("hide-caller-windows"),
            Some(&true),
            "never the switcher's own surface"
        );
    }

    #[test]
    fn with_no_screen_name_it_asks_for_the_active_screen() {
        let Some(bus) = Bus::start("active") else { return };
        let (_kw, asked) = kwin(&bus, Act::Send(meta(17, 1, 1, 4), "raw", vec![1, 2, 3, 4]));
        let shot = shoot(Some(&bus.addr), None, WAIT_T).expect("the picture");
        assert_eq!(shot.format, wl_shm::Format::Abgr8888);
        assert_eq!(asked.lock().unwrap()[0].0, "(active)");
    }

    /// Every failure is an Err well within the wait, never a hang: the open goes on with the dim.
    fn fails_in_time(tag: &str, act: Option<Act>, why: &str) {
        let Some(bus) = Bus::start(tag) else { return };
        let _kw = act.map(|a| kwin(&bus, a));
        let t = Instant::now();
        let res = shoot(Some(&bus.addr), Some("DP-1"), WAIT_T);
        let took = t.elapsed();
        assert!(res.is_err(), "{why}: no picture expected");
        assert!(
            took < WAIT_T + Duration::from_millis(400),
            "{why}: took {took:?}, bound {WAIT_T:?}"
        );
    }

    #[test]
    fn a_refusal_is_an_error() {
        fails_in_time("refuse", Some(Act::Refuse), "KWin refused");
    }

    #[test]
    fn a_bus_without_kwin_is_an_error() {
        fails_in_time("none", None, "no KWin on the bus");
    }

    #[test]
    fn a_kwin_that_never_answers_is_cut_off() {
        fails_in_time("stall", Some(Act::Stall), "no answer");
    }

    #[test]
    fn pixels_that_never_come_are_cut_off() {
        fails_in_time("hold", Some(Act::Hold(meta(6, 64, 64, 256))), "no pixels");
    }

    #[test]
    fn a_short_picture_is_an_error() {
        fails_in_time(
            "short",
            Some(Act::Send(meta(6, 3, 2, 16), "raw", vec![0; 20])),
            "20 of 32 bytes",
        );
    }

    #[test]
    fn a_picture_in_a_format_the_blur_cant_read_is_an_error() {
        // QImage::Format_Indexed8
        fails_in_time(
            "indexed",
            Some(Act::Send(meta(3, 2, 2, 4), "raw", vec![0; 8])),
            "Indexed8",
        );
        fails_in_time("png", Some(Act::Send(meta(6, 1, 1, 4), "png", vec![0; 4])), "not raw");
    }

    #[test]
    fn qimage_formats_map_to_the_shm_format_of_the_same_bytes() {
        use wl_shm::Format as F;
        let want = [
            (4, Some(F::Xrgb8888)),
            (5, Some(F::Argb8888)),
            (6, Some(F::Argb8888)),
            (13, Some(F::Bgr888)),
            (16, Some(F::Xbgr8888)),
            (17, Some(F::Abgr8888)),
            (18, Some(F::Abgr8888)),
            (19, Some(F::Xbgr2101010)),
            (20, Some(F::Abgr2101010)),
            (21, Some(F::Xrgb2101010)),
            (22, Some(F::Argb2101010)),
            (29, Some(F::Rgb888)),
            (3, None),
            (26, None),
        ];
        for (q, f) in want {
            assert_eq!(shm_format(q), f, "QImage format {q}");
            if let Some(f) = f {
                assert!(crate::app::upload_format(f).is_some(), "{f:?} uploads");
            }
        }
    }
}
