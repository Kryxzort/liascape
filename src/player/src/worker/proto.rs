//! The scene worker's wire protocol (`docs/player/modules/scene-worker.md`): one JSON object per `SOCK_SEQPACKET` datagram (≤ [`MAX_MSG`] = 64 KiB), file
//! descriptors (dmabuf planes, sync_file fences) riding `SCM_RIGHTS` on the same datagram.
//! Both ends use these types — the compositor (`worker::WorkerHost`) and `liascape-scene-worker`.
//!
//! JSON, not a fixed C struct like the spike's `common.h`: the messages are small and rare
//! enough (one `Frame` per rendered frame, ~100 bytes) that serde costs nothing measurable,
//! and an unknown or malformed message is a clean `Err` the receiver skips, never UB.

use std::cell::RefCell;
use std::io;
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// Bumped on any incompatible change; `Hello.protocol` must equal it.
pub const PROTOCOL: u32 = 7;
/// Largest datagram either side sends or accepts.
pub const MAX_MSG: usize = 64 * 1024;
/// Most fds one datagram may carry (a 4-plane buffer + a fence, with room to spare).
pub const MAX_FDS: usize = 8;

/// Compositor → worker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "msg", rename_all = "snake_case")]
pub enum ToWorker {
    /// Load the scene at `path` (the item folder). `position` = scene time to start at;
    /// `max_size` = the largest output showing it (the ring is sized by `scene::cover_size`);
    /// `synthetic` = render `liascape-synthetic.json` instead of LWE (tests only — the worker also
    /// requires `LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES=1` in its environment). `assets_dir` = WE's
    /// `assets/` (resolved by the compositor, `scene::assets`); `steam_dir` = the
    /// Steam library the item lives in (`scene::assets::steam_root_of_item`), if any.
    /// `properties` = the scene's user properties (`project.json` `general.properties` name →
    /// value) applied right after the load, before the first frame — every live
    /// `SetProperty` is folded in here too, so a restarted worker comes back with them.
    ///
    /// Audio: `paused` = play no audio (the scene's own pause, or a stepped clock);
    /// `gain_db` / `no_audio` / `speed` = the stream's starting state — every live `Gain`,
    /// `NoAudio` and `Speed` is folded in here too, so a restarted worker resumes at the same
    /// level (faded in by its own 30 ms gate) and speed. `id` = the source id (the stream's
    /// `node.name` is `liascape-player-scene.<id>`).
    Start {
        path: String,
        assets_dir: Option<String>,
        steam_dir: Option<String>,
        position: f64,
        paused: bool,
        audio: AudioRoute,
        max_size: [u32; 2],
        synthetic: bool,
        #[serde(default)]
        properties: serde_json::Map<String, serde_json::Value>,
        #[serde(default)]
        id: String,
        #[serde(default = "silent_db")]
        gain_db: f64,
        #[serde(default)]
        no_audio: bool,
        #[serde(default = "unit_speed")]
        speed: f64,
        /// Scene loudness: meter what plays (`FromWorker::Loudness`). False once the scene's
        /// measurement reached its cap (`audio::loudness`) — nothing more is metered; every
        /// live `LoudnessMeter` is folded in here too.
        #[serde(default = "yes")]
        loudness: bool,
    },
    /// Render one frame at scene time `t` (seconds). `input` = the system audio captured since
    /// the previous tick's (stereo, in order; [`AudioInput`]), for the scene's visualiser.
    /// Answered by a `Frame` carrying `seq` (the heartbeat: an unanswered one is a hang).
    Tick {
        seq: u64,
        t: f64,
        input: Option<AudioInput>,
    },
    /// The compositor stopped sampling `slot`; optional release fence fd attached.
    Release {
        slot: u8,
    },
    /// The stream's effective gain (dB, the sum of the source's `gain.*` slots; ≤ −96 =
    /// exact silence). The worker ramps to it linearly in amplitude across one buffer.
    Gain {
        db: f64,
    },
    /// Play no audio (the scene's effective pause, or a stepped clock): nothing is pulled from
    /// the scene — its sound doesn't advance — and silence is written (the compositor ramps
    /// first; an audible stream still gets the worker's own 30 ms fade).
    Paused {
        paused: bool,
    },
    NoAudio {
        on: bool,
    },
    Route {
        audio: AudioRoute,
    },
    /// The scene clock's rate: the audio is time-stretched to it, pitch kept
    /// (bit-exact passthrough at exactly 1×).
    Speed {
        speed: f64,
    },
    /// Meter the scene's loudness or not (off once its measurement reached the cap, on again
    /// for a new measurement — `audio::loudness`).
    LoudnessMeter {
        on: bool,
    },
    /// The pointer over the scene, in the scene's **native pixels** (x right, y down from
    /// the image's top — what LWE's mouse callbacks hand `CScene`); `buttons` bit 0 left,
    /// 1 right, 2 middle (= LWE's `WP_MOUSE_INPUT_BUTTON_*`).
    /// `jump`: the pointer arrived here (entered the output) rather than moved here — no stroke
    /// along the way for the scene's `g_PointerPositionLast` (Wallpaper Engine sees the cursor on
    /// the whole desktop, so it never jumps there; fork patch 0106).
    Pointer {
        x: f64,
        y: f64,
        buttons: u32,
        #[serde(default)]
        jump: bool,
    },
    /// The rate the scene is meant to tick at: what its outputs ask for (`demand_of`), before the
    /// GPU budget's cap. A simulation effect (cursorripple) steps at it whatever rate the ticks
    /// arrive at (fork patch 0105) — in Wallpaper Engine its strength depends on the fps setting,
    /// so a throttled scene would otherwise push several frames' force per tick.
    Rate {
        hz: f64,
    },
    /// Set one scene user property live (`wp_project_property_set_*_by_name`): a JSON bool →
    /// boolean, a number → slider, `[r, g, b(, a)]` (0–1) → colour, a string → LWE's own
    /// parse by the property's type (text, combo key, colour `"r g b"`, …). Answered by
    /// `PropertySet`.
    SetProperty {
        name: String,
        value: serde_json::Value,
    },
    Resize {
        max_size: [u32; 2],
    },
    /// Heartbeat while no ticks are due; answered by `Pong` with the same `seq`.
    Ping {
        seq: u64,
    },
    Quit,
}

/// Worker → compositor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "msg", rename_all = "snake_case")]
pub enum FromWorker {
    /// First message. `features`: `stub`, `synthetic`, `lwe`. `sync`: `fence` (acquire fence
    /// fd on every `Frame`) | `fdpoll` (the worker waited on its own fence; no fd) | `none`
    /// (stub).
    Hello {
        protocol: u32,
        pid: u32,
        features: Vec<String>,
        sync: String,
    },
    /// One ring slot, exported once; one fd per plane attached. `slot` is an id unique for
    /// the worker's lifetime (a re-exported ring gets new ids), not an index.
    Buffer {
        slot: u8,
        w: u32,
        h: u32,
        fourcc: u32,
        modifier: u64,
        planes: Vec<Plane>,
    },
    /// `slot` holds the frame of tick `seq` at scene time `t`; acquire fence fd attached
    /// (none in `fdpoll` mode — the frame is already complete).
    Frame {
        slot: u8,
        seq: u64,
        t: f64,
        gpu_ms: Option<f32>,
    },
    /// The scene loaded and built; its ring is exported. `wants_audio_input` = it reacts to
    /// audio (`project.json` `general.supportsaudioprocessing`): the compositor then feeds
    /// `Tick.input`. `fonts` = the system fonts its text asks for that this machine shows with
    /// another family (`scene::fonts::stand_ins`; the item sidebar says so).
    Ready {
        native: [u32; 2],
        has_audio: bool,
        wants_audio_input: bool,
        #[serde(default)]
        fonts: Vec<crate::scene::fonts::StandIn>,
    },
    /// The outcome of a `SetProperty` (or of a `Start.properties` entry): `ok` = LWE took it;
    /// else `reason` (unknown property, a value of the wrong shape).
    PropertySet {
        name: String,
        ok: bool,
        reason: Option<String>,
    },
    /// The scene has sound after all: a sound object took its first slot in LWE's mixer after
    /// the load (`startsilent`, started by a script). Answered with the current `Gain`.
    HasAudio {
        on: bool,
    },
    /// The scene's sound reaches its stream again after an arming change (a start
    /// that plays, an un-pause, `no_audio` off, a route change) — sent from the first stream
    /// callback after it that pulled the scene's samples.
    AudioFlowing,
    /// The scene's sound before the gain (after the worker's own fade gate), as 1 ms
    /// max-channel RMS dBFS blocks (floor −96), `t0_ms` = the first block's time on
    /// `CLOCK_MONOTONIC` (ms) — the dropout detector's reference for a scene. Batched (~50
    /// blocks per message).
    Envelope {
        t0_ms: f64,
        dbfs_1ms: Vec<f32>,
    },
    /// Scene loudness learning (`audio::loudness`): the K-weighted 100 ms segments of
    /// the sound the scene really played (pre-gain; paused, `no_audio` and fade-outs add
    /// none), oldest first — sent as they complete.
    Loudness {
        segments: Vec<crate::audio::loudness::Segment>,
    },
    /// The worker's sound thread's real-time state (`audio::rt::RtWatch` over the worker's own
    /// PipeWire graph threads), sent whenever it changes: rtkit refused the thread (a login, a
    /// playlist's switches) until the watcher's retry is granted. The player folds it into
    /// `hello.health.realtime` and the `workers` probe.
    Realtime {
        info: crate::audio::rt::RtInfo,
    },
    Pong {
        seq: u64,
    },
    /// `fatal` = the scene can't play (load/build failed, no GPU): the worker stays up,
    /// idle, until `Quit` — the caller stops it, so a deterministic failure is never a crash
    /// loop and never a crash record.
    Error {
        reason: String,
        fatal: bool,
    },
    ContextLost,
    Log {
        level: String,
        line: String,
    },
}

fn silent_db() -> f64 {
    crate::units::SILENT_DB
}

fn yes() -> bool {
    true
}

fn unit_speed() -> f64 {
    1.0
}

/// Where a scene's audio goes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioRoute {
    Null,
    Default,
    Device(String),
}

/// Most frames one [`AudioInput`] carries: the newest are kept (WE's analysis looks at the last
/// two hops, 2 × 1280 frames at 48 kHz, so older ones would be dropped by the core anyway). 4096
/// stereo s16 frames are 21.8 KiB of base64, well inside [`MAX_MSG`].
pub const AUDIO_INPUT_MAX_FRAMES: usize = 4096;

/// System audio for a scene's visualiser (B8 "feed stereo"): consecutive frames of 16-bit
/// interleaved stereo (left, right) at `rate` Hz, little-endian, base64 in `s16` (JSON carries a
/// 4 KiB tick's worth of floats badly). WE analyses each channel of its float loopback capture
/// apart (`g_AudioSpectrum*Left` / `*Right`); 16 bits keep 96 dB of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioInput {
    pub rate: u32,
    pub s16: String,
}

impl AudioInput {
    /// From interleaved stereo f32 (clamped to ±1); only the newest [`AUDIO_INPUT_MAX_FRAMES`].
    pub fn from_stereo(rate: u32, interleaved: &[f32]) -> AudioInput {
        let frames = interleaved.len() / 2;
        let skip = frames.saturating_sub(AUDIO_INPUT_MAX_FRAMES) * 2;
        let mut bytes = Vec::with_capacity((interleaved.len() - skip) * 2);
        for v in &interleaved[skip..frames * 2] {
            let q = (v.clamp(-1.0, 1.0) * 32767.0).round() as i16;
            bytes.extend_from_slice(&q.to_le_bytes());
        }
        AudioInput {
            rate,
            s16: b64_encode(&bytes),
        }
    }

    /// Interleaved stereo f32 (−1..1); empty for a malformed payload.
    pub fn to_stereo(&self) -> Vec<f32> {
        let bytes = b64_decode(&self.s16).unwrap_or_default();
        let frames = bytes.len() / 4;
        bytes[..frames * 4]
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32767.0)
            .collect()
    }

    pub fn frames(&self) -> usize {
        let pad = self.s16.bytes().rev().take_while(|&c| c == b'=').count();
        (self.s16.len() / 4 * 3).saturating_sub(pad) / 4
    }
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn b64_encode(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        for k in 0..4 {
            if k <= c.len() {
                out.push(B64[(n >> (18 - 6 * k) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let s = s.as_bytes();
    if s.len() % 4 != 0 {
        return None;
    }
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32)
    };
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    for c in s.chunks_exact(4) {
        let pad = c.iter().rev().take_while(|&&x| x == b'=').count();
        if pad > 2 {
            return None;
        }
        let mut n = 0u32;
        for &x in &c[..4 - pad] {
            n = n << 6 | val(x)?;
        }
        n <<= 6 * pad as u32;
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        out.extend_from_slice(&bytes[..3 - pad]);
    }
    Some(out)
}

/// One dmabuf plane's layout (its fd travels alongside) — the GPU side's own type.
pub use crate::gfx::dmabuf::Plane;

/// Send `m` as one datagram with `fds` attached (`SCM_RIGHTS`; the kernel dups them, the
/// caller keeps its own). `InvalidInput` if it serialises past [`MAX_MSG`] or carries more
/// than [`MAX_FDS`]; `WouldBlock` on a full non-blocking socket; never `SIGPIPE`.
pub fn send<M: Serialize>(fd: BorrowedFd, m: &M, fds: &[BorrowedFd]) -> io::Result<()> {
    let bytes =
        serde_json::to_vec(m).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    if bytes.len() > MAX_MSG {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("message of {} bytes exceeds {MAX_MSG}", bytes.len()),
        ));
    }
    if fds.len() > MAX_FDS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{} fds exceed {MAX_FDS}", fds.len()),
        ));
    }
    let mut iov = libc::iovec {
        iov_base: bytes.as_ptr() as *mut _,
        iov_len: bytes.len(),
    };
    let raw: Vec<i32> = fds.iter().map(|f| f.as_raw_fd()).collect();
    let space = unsafe { libc::CMSG_SPACE(std::mem::size_of_val(raw.as_slice()) as u32) } as usize;
    let mut cbuf = vec![0u8; if raw.is_empty() { 0 } else { space }];
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    if !raw.is_empty() {
        msg.msg_control = cbuf.as_mut_ptr().cast();
        msg.msg_controllen = space;
        unsafe {
            let c = libc::CMSG_FIRSTHDR(&msg);
            (*c).cmsg_level = libc::SOL_SOCKET;
            (*c).cmsg_type = libc::SCM_RIGHTS;
            (*c).cmsg_len = libc::CMSG_LEN(std::mem::size_of_val(raw.as_slice()) as u32) as usize;
            std::ptr::copy_nonoverlapping(
                raw.as_ptr(),
                libc::CMSG_DATA(c).cast::<i32>(),
                raw.len(),
            );
        }
    }
    loop {
        let n = unsafe { libc::sendmsg(fd.as_raw_fd(), &msg, libc::MSG_NOSIGNAL) };
        if n >= 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
}

thread_local! {
    static RECV_BUF: RefCell<Vec<u8>> = RefCell::new(vec![0u8; MAX_MSG + 1]);
}

/// Receive one datagram without blocking: `Ok(None)` = nothing queued;
/// `Err(UnexpectedEof)` = the peer is gone; `Err(InvalidData)` = oversized, truncated
/// control data or not a valid message (that datagram is consumed and its fds closed — the
/// next one parses normally).
pub fn recv<M: DeserializeOwned>(fd: BorrowedFd) -> io::Result<Option<(M, Vec<OwnedFd>)>> {
    RECV_BUF.with(|b| {
        let mut buf = b.borrow_mut();
        let mut iov = libc::iovec {
            iov_base: buf.as_mut_ptr().cast(),
            iov_len: buf.len(),
        };
        let space =
            unsafe { libc::CMSG_SPACE((MAX_FDS * std::mem::size_of::<i32>()) as u32) } as usize;
        let mut cbuf = vec![0u8; space];
        let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
        msg.msg_iov = &mut iov;
        msg.msg_iovlen = 1;
        msg.msg_control = cbuf.as_mut_ptr().cast();
        msg.msg_controllen = space;
        let n = loop {
            let n = unsafe {
                libc::recvmsg(
                    fd.as_raw_fd(),
                    &mut msg,
                    libc::MSG_DONTWAIT | libc::MSG_CMSG_CLOEXEC,
                )
            };
            if n >= 0 {
                break n as usize;
            }
            let e = io::Error::last_os_error();
            match e.kind() {
                io::ErrorKind::Interrupted => continue,
                io::ErrorKind::WouldBlock => return Ok(None),
                _ => return Err(e),
            }
        };
        // Take ownership of every fd first, so an error below still closes them.
        let mut fds = Vec::new();
        unsafe {
            let mut c = libc::CMSG_FIRSTHDR(&msg);
            while !c.is_null() {
                if (*c).cmsg_level == libc::SOL_SOCKET && (*c).cmsg_type == libc::SCM_RIGHTS {
                    let data = libc::CMSG_DATA(c).cast::<i32>();
                    let len = (*c).cmsg_len - libc::CMSG_LEN(0) as usize;
                    for i in 0..len / std::mem::size_of::<i32>() {
                        fds.push(OwnedFd::from_raw_fd(data.add(i).read_unaligned()));
                    }
                }
                c = libc::CMSG_NXTHDR(&msg, c);
            }
        }
        if n == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "worker socket: peer closed",
            ));
        }
        if n > MAX_MSG || msg.msg_flags & libc::MSG_TRUNC != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("datagram over {MAX_MSG} bytes"),
            ));
        }
        if msg.msg_flags & libc::MSG_CTRUNC != 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("more than {MAX_FDS} fds on one datagram"),
            ));
        }
        let m = serde_json::from_slice::<M>(&buf[..n]).map_err(|e| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "bad message ({e}): {}",
                    String::from_utf8_lossy(&buf[..n.min(120)])
                ),
            )
        })?;
        Ok(Some((m, fds)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_input_keeps_both_channels() {
        // left a ramp, right its negation: the two channels survive the trip apart
        let x: Vec<f32> = (0..1001)
            .flat_map(|i| {
                let v = i as f32 / 1000.0 - 0.5;
                [v, -v]
            })
            .collect();
        let a = AudioInput::from_stereo(48_000, &x);
        assert_eq!(a.frames(), 1001);
        let y = a.to_stereo();
        assert_eq!(y.len(), x.len());
        for (u, v) in x.iter().zip(&y) {
            assert!((u - v).abs() < 1.0 / 30_000.0, "{u} vs {v}");
        }
        assert!(y[0] < 0.0 && y[1] > 0.0, "left and right differ");
        // clamped, and only the newest frames past the cap
        let long = vec![2.0f32; (AUDIO_INPUT_MAX_FRAMES + 10) * 2];
        let a = AudioInput::from_stereo(48_000, &long);
        assert_eq!(a.frames(), AUDIO_INPUT_MAX_FRAMES);
        assert!(a.to_stereo().iter().all(|v| *v == 1.0));
        // base64 edge lengths
        for n in 0..7 {
            let b: Vec<u8> = (0..n).map(|i| (i * 37 + 5) as u8).collect();
            assert_eq!(b64_decode(&b64_encode(&b)).unwrap(), b);
        }
        assert!(
            AudioInput {
                rate: 1,
                s16: "!!!".into()
            }
            .to_stereo()
            .is_empty()
        );
    }
}
