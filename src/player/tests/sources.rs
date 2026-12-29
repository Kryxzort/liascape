//! Libmpv video/image sources + the colour source, on the real GPU.
//!
//! Every `MpvSource` here is opened with `ao: "null"` so a test run is silent on the
//! owner's speakers — `audio-params` still populate with the null AO, so the audio-path
//! tests still see a real audio chain.
//!
//! **Pixel coordinates: GL bottom-left origin** (`tests/common::read_rgba`). A raw source
//! texture holds the image's TOP row at texture row 0 (the player's orientation
//! convention), so the image's top-left corner is at small `(x, y)` here.
//!
//! **Colour tolerances.** Clips are H.264 `yuv420p` (BT.709 limited range, tagged): solid
//! colours come back within ±3 per channel after RGB→YUV→RGB plus mpv's output dither;
//! `FrameIndex`'s neutral-grey `(n,n,n)` marker within ±1 (luma quantisation only).
//!
//! Skips (prints `SKIP: …`, returns) only when there's no EGL device at all — fails instead
//! under `LIASCAPE_REQUIRE_GPU=1` (`common::skip_gpu`).

mod common;

use std::os::fd::RawFd;
use std::time::{Duration, Instant};

use common::{ClipSpec, ensure_clip, headless_gl, read_rgba};
use glow::HasContext;
use liascape_player::gfx::Gfx;
use liascape_player::graph::PropValue;
use liascape_player::sources::mpv::{AUDIO_DELAY_BIAS, mpv_hwdec};
use liascape_player::sources::{ColorSource, MpvSource, RenderWorker, Source, SourceEvent};
use serde_json::{Map, Value, json};

/// What mpv reads back for `v` in an option it keeps as a C `float` (`audio-delay`).
fn mpv_float(v: f64) -> f64 {
    f64::from(v as f32)
}

/// `opts` for `MpvSource::open`, always with `ao: "null"`.
fn opts(v: Value) -> Map<String, Value> {
    let mut m = v.as_object().expect("opts must be an object").clone();
    m.insert("ao".into(), json!("null"));
    m
}

/// `MpvSource::open`, or — with the render worker on (`LIASCAPE_PLAYER_RENDER_WORKER`, the same
/// switch `serve` reads; `docs/player/modules/sources.md` § Render worker) — the same open with the render context
/// on a worker sharing `gfx`'s context, exactly as the real-clock runtime's async open does
/// it (`prepare_core` → `attach_render` → `open_with_core`). Each source gets its own worker;
/// it is joined when the source (its last handle) drops. So the whole file runs in both modes.
fn open_src(
    gfx: &Gfx,
    path: &str,
    o: &Map<String, Value>,
) -> Result<MpvSource, liascape_player::graph::ApiError> {
    if !worker_mode() {
        return MpvSource::open(gfx, path, o);
    }
    let worker = RenderWorker::start(gfx).expect("render worker");
    // The hwdec GL interop exactly when the runtime's async open asks for it (`sources::host`:
    // a hardware `hwdec` this interop can show; an image never).
    let hw = o.get("hwdec").and_then(Value::as_str).unwrap_or("");
    let interop = worker.hwdec_interop().is_some_and(|i| {
        mpv_hwdec(hw, Some(i)) != mpv_hwdec(hw, None)
            && o.get("kind").and_then(Value::as_str) != Some("image")
    });
    let core = MpvSource::prepare_core(o)?.attach_render(&worker, interop)?;
    MpvSource::open_with_core(gfx, path, o, core)
}

fn worker_mode() -> bool {
    liascape_player::runtime::render_worker_enabled(None)
}

static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Every test's GPU context — and, with the render worker on, a process-wide lock held for
/// the whole test: one player renders through ONE worker, but 24 of these tests at once are
/// 24 more threads in the NVIDIA driver, whose process-wide lock (libnvidia-glsi; even
/// `glBindTexture` on a shared context takes it) a new context's first `eglMakeCurrent` holds
/// through a GPU ioctl — renders then waited ~1 s (p90 832 ms vs 262 ms on the loop),
/// past mpv's 200 ms VO flip timeout, which drops a still/paused source's only frame
/// (measured; same reason the transition harness and `tests/api.rs` run one at a time).
/// Bind it as `(_serial, gfx)`: locals drop in reverse order, so the context goes before the
/// lock is released.
fn gpu() -> Option<(Option<std::sync::MutexGuard<'static, ()>>, Gfx)> {
    let serial = worker_mode().then(|| SERIAL.lock().unwrap_or_else(|e| e.into_inner()));
    headless_gl().map(|g| (serial, g))
}

fn path_str(p: &std::path::Path) -> &str {
    p.to_str().expect("utf-8 test path")
}

const RED_2S: ClipSpec = ClipSpec::Solid {
    rgb: [255, 0, 0],
    secs: 2.0,
    tone_hz: 440.0,
    tone_dbfs: -20.0,
};

/// Wait (≤ `ms`) for the source's wake fd to become readable — the runtime's
/// contract, exercised here instead of a blind sleep.
fn wait_wake(fd: Option<RawFd>, ms: i32) {
    match fd {
        Some(fd) => {
            let mut p = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            unsafe { libc::poll(&mut p, 1, ms) };
        }
        None => std::thread::sleep(Duration::from_millis(ms as u64)),
    }
}

/// Drive `src` (update + poll_events) until `done` says so or `timeout` passes. Returns
/// every event seen and whether `done` was satisfied.
fn pump<S: Source>(
    gfx: &Gfx,
    src: &mut S,
    wake: Option<RawFd>,
    timeout: Duration,
    mut done: impl FnMut(&[SourceEvent], &S) -> bool,
) -> (Vec<SourceEvent>, bool) {
    let t0 = Instant::now();
    let mut seen = Vec::new();
    loop {
        src.update(gfx);
        seen.extend(src.poll_events());
        if done(&seen, src) {
            return (seen, true);
        }
        if t0.elapsed() >= timeout {
            return (seen, false);
        }
        wait_wake(wake, 10);
    }
}

fn has(evs: &[SourceEvent], want: &SourceEvent) -> bool {
    evs.iter().any(|e| e == want)
}

fn ended(evs: &[SourceEvent]) -> bool {
    has(evs, &SourceEvent::Ended)
}

fn ready(evs: &[SourceEvent]) -> bool {
    has(evs, &SourceEvent::Ready)
}

fn assert_rgb(px: [u8; 4], want: [u8; 3], tol: i32, what: &str) {
    for c in 0..3 {
        let d = (px[c] as i32 - want[c] as i32).abs();
        assert!(
            d <= tol,
            "{what}: pixel {px:?} vs expected {want:?} (±{tol}) — channel {c} off by {d}"
        );
    }
}

/// Pump until every async mpv request this source issued has been answered (≤ 2 s) —
/// after this, raw `mpv_get_*` reads reflect every `apply` so far.
fn settle(gfx: &Gfx, src: &mut MpvSource) -> Vec<SourceEvent> {
    let wake = Some(src.wake_fd());
    let (evs, ok) = pump(gfx, src, wake, Duration::from_secs(2), |_, s| {
        s.requests_in_flight() == 0
    });
    assert!(ok, "async mpv requests never settled; events: {evs:?}");
    evs
}

fn centre(gfx: &Gfx, src: &impl Source) -> [u8; 4] {
    let tex = src.texture().expect("texture");
    read_rgba(gfx, tex, tex.w / 2, tex.h / 2)
}

const BLUE_1S: ClipSpec = ClipSpec::Solid {
    rgb: [0, 0, 255],
    secs: 1.0,
    tone_hz: 440.0,
    tone_dbfs: -20.0,
};

fn rejections(evs: &[SourceEvent]) -> Vec<String> {
    evs.iter()
        .filter_map(|e| match e {
            SourceEvent::Rejected { prop, reason } => Some(format!("{prop}: {reason}")),
            _ => None,
        })
        .collect()
}

fn errors(evs: &[SourceEvent]) -> Vec<String> {
    evs.iter()
        .filter_map(|e| match e {
            SourceEvent::Error { reason } => Some(reason.clone()),
            _ => None,
        })
        .collect()
}

fn open_ready(gfx: &Gfx, path: &str, o: Value) -> MpvSource {
    let mut src = open_src(gfx, path, &opts(o)).expect("MpvSource::open");
    let wake = Some(src.wake_fd());
    let (evs, ok) = pump(gfx, &mut src, wake, Duration::from_secs(3), |e, _| ready(e));
    assert!(ok, "no Ready within 3 s for {path}; events: {evs:?}");
    src
}

#[test]
fn first_frame_and_ready() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip("solid_red_2s", RED_2S);
    let src = open_ready(&gfx, path_str(&clip), json!({}));
    assert_eq!(src.kind(), "video");
    assert_eq!(src.read("ready"), Some(PropValue::Bool(true)));
    let tex = src.texture().expect("texture after Ready");
    assert_eq!((tex.w, tex.h), (1920, 1080), "native video size");
    assert_eq!(src.size(), (1920, 1080));
    assert_eq!(src.read("width"), Some(PropValue::I64(1920)));
    assert_eq!(src.read("height"), Some(PropValue::I64(1080)));
    let px = read_rgba(&gfx, tex, tex.w / 2, tex.h / 2);
    assert_rgb(px, [255, 0, 0], 3, "centre of solid red");
    // libmpv's render (with the glFenceSync stub) leaves no GL error behind.
    assert_eq!(
        unsafe { gfx.gl.get_error() },
        glow::NO_ERROR,
        "GL error after mpv render"
    );
}

/// mpv renders with `MPV_RENDER_PARAM_FLIP_Y = 0` into the source FBO, which must
/// land the image's TOP row at texture row 0 (t = 0, GL's bottom row) — the same layout
/// as uploading image rows top-down, which is what `gfx::compose` expects of a raw source.
#[test]
fn source_texture_holds_image_top_at_t0() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip(
        "split_red_over_blue",
        ClipSpec::SplitV {
            top: [255, 0, 0],
            bottom: [0, 0, 255],
            secs: 2.0,
        },
    );
    let src = open_ready(&gfx, path_str(&clip), json!({"paused": true}));
    let tex = src.texture().expect("texture after Ready");
    let low = read_rgba(&gfx, tex, tex.w / 2, tex.h / 8);
    let high = read_rgba(&gfx, tex, tex.w / 2, tex.h * 7 / 8);
    assert_rgb(
        low,
        [255, 0, 0],
        3,
        "low y (t≈0) must be the image TOP (red)",
    );
    assert_rgb(
        high,
        [0, 0, 255],
        3,
        "high y must be the image BOTTOM (blue)",
    );
}

#[test]
fn frame_exact_seek() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip("frame_index_120", ClipSpec::FrameIndex { frames: 120 });
    let mut src = open_ready(&gfx, path_str(&clip), json!({"paused": true}));
    let wake = Some(src.wake_fd());

    src.apply("position", &PropValue::F64(2.0))
        .expect("seek applies");
    let (evs, ok) = pump(
        &gfx,
        &mut src,
        wake,
        Duration::from_secs(3),
        |_, s| matches!(s.read("time_pos"), Some(PropValue::F64(t)) if (t - 2.0).abs() < 1e-3),
    );
    assert!(
        ok,
        "time_pos never reached 2.0 (got {:?}); events: {evs:?}",
        src.read("time_pos")
    );
    // Paused: let any frame still in flight land, then the held frame must be frame 60.
    pump(&gfx, &mut src, wake, Duration::from_millis(300), |_, _| {
        false
    });
    let tex = src.texture().expect("texture");
    let px = read_rgba(&gfx, tex, 32, 32);
    assert_rgb(
        px,
        [60, 60, 60],
        1,
        "top-left marker after seek to 2.0 s (frame 60)",
    );
    // The rest of the frame is mid-grey — proves we read the marker, not a flat frame.
    let rest = read_rgba(&gfx, tex, tex.w / 2, tex.h / 2);
    assert_rgb(rest, [128, 128, 128], 2, "mid-grey background");
}

/// [`ClipSpec::Passes`]: `frames` frames at `rate` in `ext`'s container, with its chirp or silent.
fn passes_clip(rate: &'static str, frames: u32, ext: &'static str, chirp: bool) -> std::path::PathBuf {
    let name = format!("passes_{}_{frames}_{ext}{}", rate.replace('/', "_"), if chirp { "_chirp" } else { "" });
    ensure_clip(&name, ClipSpec::Passes { rate, frames, ext, chirp })
}

/// Plays `url` in a bare mpv core as fast as it decodes, from pass `from` (each `len` s long) for `n` passes, with
/// `opts` on top; how many frames of each of those passes came out (counted off its filter chain's log in `dir`).
fn decode_passes(
    dir: &std::path::Path,
    url: &str,
    len: f64,
    (from, n): (u64, usize),
    opts: &[(&str, &str)],
) -> Vec<u32> {
    use liascape_player::mpv::{Event, Handle};
    // ffmpeg has one log per process, and libmpv gives it to one core at a time: a second core's frames would be counted
    // in the first one's log (`cargo test`, as the flake's check runs, keeps every test in one process; nextest doesn't).
    static FFMPEG_LOG: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one_core = FFMPEG_LOG.lock().unwrap_or_else(|e| e.into_inner());
    let log = dir.join(format!("mpv-{from}.log"));
    let start = from as f64 * len;
    let (start_opt, end_opt) = (format!("{start:.9}"), format!("{:.9}", start + n as f64 * len - 1e-5));
    let mpv = Handle::create().expect("mpv core");
    let fixed = [
        ("config", "no"),
        ("vo", "null"),
        ("untimed", "yes"),
        ("framedrop", "no"),
        ("vf", "lavfi=[showinfo]"),
        ("log-file", path_str(&log)),
        ("start", start_opt.as_str()),
        ("end", end_opt.as_str()),
    ];
    for (k, v) in fixed.iter().chain(opts) {
        mpv.set_option(k, v).unwrap_or_else(|e| panic!("{k}={v}: {e:?}"));
    }
    mpv.initialize().expect("mpv initialize");
    mpv.command(&["loadfile", url]).expect("loadfile");
    let t0 = Instant::now();
    loop {
        match mpv.wait_event(1.0) {
            Event::EndFile { .. } => break,
            _ => assert!(t0.elapsed() < Duration::from_secs(60), "{url}: mpv never ended"),
        }
    }
    // mpv flushes its log (and `ao=pcm` its file) when the core goes.
    drop(mpv);
    let text = std::fs::read_to_string(&log).expect("mpv's log");
    std::fs::remove_file(&log).expect("the log's own");
    let mut per_pass = vec![0u32; n];
    for t in text.split("pts_time:").skip(1) {
        let t: f64 = t.split_whitespace().next().unwrap_or("").parse().expect("a pts_time");
        // A frame's stamp reads a hair before its pass's start where the sums round down.
        let k = ((t + 1e-3) / len).floor() - from as f64;
        if (0.0..n as f64).contains(&k) {
            per_pass[k as usize] += 1;
        }
    }
    per_pass
}

/// A looping video plays as a list of its own passes (`sources::passes`), and mpv decodes every frame of every pass,
/// its first and last included. Each pass starts `LEAD` before its first frame: with none mpv drops that frame
/// wherever the sum of the lengths before it rounds to just after its stamp, in a 60 fps Matroska clip (1 ms stamps)
/// from the second pass on and in a 23.976 fps MP4 from about the 23rd. The player's own lists, decoded as fast as
/// mpv can and counted off its filter chain's log: a busy machine only takes longer. The same with frames decoded ahead
/// (`sources::ahead`): the queue passes a wrap on whole.
#[test]
fn every_pass_decodes_every_frame() {
    use liascape_player::sources::passes::{PassList, measure};
    const PASSES: usize = 40;
    let dir = std::env::temp_dir().join("every-pass");
    std::fs::create_dir_all(&dir).expect("temp dir");
    for (rate, frames, ext) in [("60", 120, "mkv"), ("24000/1001", 48, "mp4"), ("30", 60, "mp4")] {
        let clip = passes_clip(rate, frames, ext, false);
        let pass = measure(path_str(&clip)).expect("a measured pass").pass;
        let list = PassList::new(path_str(&clip), &pass).expect("a pass list");
        for ahead in ["no", "yes"] {
            let opts = [("aid", "no"), ("vd-queue-enable", ahead), ("vd-queue-max-samples", "12")];
            let per_pass = decode_passes(&dir, list.url(), pass.len, (0, PASSES), &opts);
            let wrong: Vec<(usize, u32)> = per_pass.iter().copied().enumerate().filter(|(_, n)| *n != frames).collect();
            assert!(
                wrong.is_empty(),
                "{rate} fps {ext}, decoded ahead {ahead}: {} of {PASSES} passes decoded other than {frames} frames: \
                 {wrong:?}",
                wrong.len()
            );
        }
    }
}

/// Where the player's list steps from one of its levels to the next (the 128th and the 16,384th wrap: ten minutes
/// and a day into a 5 s clip), mpv loses no frame and no sample: four passes over each step and over the start, with
/// a chirp as PCM, so every sample has one place in its pass, and four passes' sound, no more and no less. The counts
/// aren't exact: a 60 fps clip (passes exactly as long as their sound) reads one sample short, the window ending 10 µs
/// before the next pass being the likely reason, and a 23.976 fps one (passes 1 ms past it) up to 47 over, of the next
/// pass's head.
#[test]
fn the_lists_level_steps_lose_no_frame_and_no_sample() {
    use liascape_player::sources::passes::{PassList, measure};
    const RATE: usize = 48_000;
    let dir = std::env::temp_dir().join("level-steps");
    std::fs::create_dir_all(&dir).expect("temp dir");
    let chirp: Vec<i16> = (0..RATE).map(common::chirp).collect();
    for (rate, frames) in [("60", 60u32), ("24000/1001", 24)] {
        let clip = passes_clip(rate, frames, "mkv", true);
        let pass = measure(path_str(&clip)).expect("a measured pass").pass;
        let list = PassList::new(path_str(&clip), &pass).expect("a pass list");
        for from in [0, 126, 16_382] {
            let out = dir.join("out.raw");
            let per_pass = decode_passes(
                &dir,
                list.url(),
                pass.len,
                (from, 4),
                &[("ao", "pcm"), ("ao-pcm-file", path_str(&out)), ("ao-pcm-waveheader", "no")],
            );
            assert_eq!(per_pass, [frames; 4], "{rate} fps: frames of the passes from {from} on");
            let bytes = std::fs::read(&out).expect("mpv's sound");
            let sound: Vec<i16> = bytes.as_chunks::<2>().0.iter().map(|b| i16::from_le_bytes(*b)).collect();
            let off = sound
                .iter()
                .enumerate()
                .position(|(i, s)| (i32::from(*s) - i32::from(chirp[i % RATE])).abs() > 1);
            assert_eq!(off, None, "{rate} fps: the first sample of the passes from {from} on that isn't the clip's");
            assert!(
                (4 * RATE - 2..=4 * RATE + 96).contains(&sound.len()),
                "{rate} fps: {} samples of four passes from {from} on",
                sound.len()
            );
        }
    }
}

/// How a video can be decoded, and the `hwdec` that asks for it. The first two get mpv's decoder queue for a fast loop
/// (`sources::ahead`), zero-copy never.
const DECODINGS: [(&str, &str); 3] = [("software", "no"), ("copy", "auto-copy"), ("zero-copy", "auto")];

/// Whether mpv decodes `s` that way; a machine (or, for zero-copy, a run without the render worker) that can't says so.
fn decodes_as(s: &MpvSource, how: &str) -> bool {
    let now = s.mpv_get_string("hwdec-current").unwrap_or_default();
    let is = match now.as_str() {
        "" | "no" => "software",
        n if n.ends_with("-copy") => "copy",
        _ => "zero-copy",
    };
    println!("{how} decoding: {}", if is == how { now } else { format!("SKIP, mpv decodes it in {is} ({now:?})") });
    is == how
}

/// 1080p at 120 fps, every frame its own grey ([`common::flash_index`]), 0.45 s a pass, no sound.
const FLASH_120: ClipSpec = ClipSpec::Flash { w: 1920, h: 1080, fps: 120, frames: FLASH_FRAMES };
const FLASH_FRAMES: u32 = 54;

/// The threads mpv decodes video on behind a queue, one per queue (`dec/video`, filters/f_decoder_wrapper.c): what it
/// really runs, whatever its options read. Without a queue it decodes in its playback core.
fn decoder_threads() -> usize {
    let tasks = std::fs::read_dir("/proc/self/task").expect("our threads");
    tasks
        .flatten()
        .filter(|t| std::fs::read_to_string(t.path().join("comm")).is_ok_and(|c| c.trim() == "dec/video"))
        .count()
}

/// The last test source's core goes on the reaper's thread: its decoder must not count as the next one's.
fn no_decoder_left() {
    let t0 = Instant::now();
    while decoder_threads() > 0 {
        assert!(t0.elapsed() < Duration::from_secs(10), "an earlier source's decoder never went");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A loop at 2× shows the frames around its wraps in step like any others: the last of a pass, then the next one's
/// first, none held. mpv restarts its decoder at each wrap, and the picture waited for it there. Judged by the longest
/// time one picture stood in the texture from a pass's last frames to the next one's first, against as many frames from
/// the middle of the same passes, the median of all passes, so what a busy machine holds it holds in both; and by the
/// frames the texture never showed. In each decoding mode apart ([`DECODINGS`]), and both loaded at 2× and sped up to it
/// while it plays, unheard (the clip has no sound). Zero-copy it holds nothing without a queue, and never has one: a
/// queued frame would be a surface of the decoder's own, the card's memory.
#[test]
fn a_fast_loop_never_holds_its_picture_at_a_wrap() {
    const PASSES: usize = 30;
    // Judged of each pass: its last TAIL frames with the next one's first HEAD, and TAIL + HEAD from its middle.
    const TAIL: u32 = 4;
    const HEAD: u32 = 12;
    const MID: u32 = FLASH_FRAMES / 2 - (TAIL + HEAD) / 2;
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip("flash_1080p120_54", FLASH_120);
    for (hwdec, opt, live) in DECODINGS.iter().flat_map(|(how, opt)| [(*how, *opt, false), (*how, *opt, true)]) {
        no_decoder_left();
        let speed = if live { 1.0 } else { 2.0 };
        let mut src = open_ready(&gfx, path_str(&clip), json!({"loop": true, "speed": speed, "hwdec": opt}));
        if !decodes_as(&src, hwdec) {
            continue;
        }
        let wake = Some(src.wake_fd());
        let queues = usize::from(hwdec != "zero-copy");
        if live {
            pump(&gfx, &mut src, wake, Duration::from_secs(1), |_, _| false);
            assert_eq!(decoder_threads(), 0, "hwdec {hwdec}: a decoder queue at 1×");
            src.apply("speed", &PropValue::F64(2.0)).expect("speed");
            let (_, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(5), |_, _| decoder_threads() == queues);
            assert!(ok, "hwdec {hwdec}: mpv never started a decoder queue after the speed-up");
        }
        let way = hwdec;
        let hwdec = if live { format!("{hwdec}, sped up live") } else { hwdec.to_string() };
        // Each frame as it came into the texture: (pass, frame, when).
        let mut seen: Vec<(usize, u32, Instant)> = Vec::new();
        let (_, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(40), |_, s| {
            if let Some(n) = common::flash_index(centre(&gfx, s)) {
                match seen.last() {
                    Some(&(_, l, _)) if n == l => {}
                    last => {
                        let pass = last.map_or(0, |&(p, l, _)| p + usize::from(n < l));
                        seen.push((pass, n, Instant::now()));
                    }
                }
            }
            seen.last().is_some_and(|s| s.0 > PASSES + 1)
        });
        assert!(ok, "hwdec {hwdec}: only {} passes in 40 s", seen.last().map_or(0, |s| s.0));
        assert_eq!(decoder_threads(), queues, "{way} decoding: the decoder queues");
        // The longest a picture stood (ms) and the frames never shown, from frame `from` of pass `p`, TAIL + HEAD on.
        let judge = |p: usize, from: u32| {
            let at = |s: &(usize, u32, Instant)| s.0 * FLASH_FRAMES as usize + s.1 as usize;
            let (a, n) = (p * FLASH_FRAMES as usize + from as usize, (TAIL + HEAD) as usize);
            let of: Vec<_> = seen.iter().filter(|s| (a..a + n).contains(&at(s))).collect();
            let held = of.windows(2).map(|w| (w[1].2 - w[0].2).as_secs_f64() * 1e3).fold(0.0, f64::max);
            (held, n - of.len())
        };
        // The first pass holds the start, the last one is still running.
        let at_wraps: Vec<(f64, usize)> = (1..=PASSES).map(|p| judge(p, FLASH_FRAMES - TAIL)).collect();
        let between: Vec<(f64, usize)> = (1..=PASSES).map(|p| judge(p, MID)).collect();
        println!("hwdec {hwdec}: longest hold (ms) and frames lost at the wraps {at_wraps:.1?}, between {between:.1?}");
        let median = |v: &[(f64, usize)]| {
            let (mut held, mut lost): (Vec<f64>, Vec<usize>) = v.iter().copied().unzip();
            held.sort_by(f64::total_cmp);
            lost.sort_unstable();
            (held[held.len() / 2], lost[lost.len() / 2])
        };
        let ((held, lost), (usual, usually_lost)) = (median(&at_wraps), median(&between));
        println!("hwdec {hwdec}: median {held:.1} ms and {lost} frames at a wrap, {usual:.1} ms and {usually_lost} between");
        if usually_lost > 2 {
            // Drawn on this thread, without the render worker: its wraps prove nothing.
            assert!(!worker_mode(), "hwdec {hwdec}: this machine can't show the clip at 2× in the middle of a pass");
            println!("SKIP hwdec {hwdec}: this machine can't show the clip at 2× without the render worker");
            continue;
        }
        // Without a queue 0.8–2.4 ms longer in software and copy decoding (a clip this plain decodes fast, a real one
        // holds longer: `tests/api.rs` `bench_wrap_hold`), with one 0.2 at most.
        assert!(
            held <= usual + 0.5 && lost <= usually_lost + 1,
            "hwdec {hwdec}: a picture stands {held:.1} ms at a wrap and {lost} frames are lost, {usual:.1} ms and \
             {usually_lost} in the middle of a pass"
        );
    }
}

/// A loop sped up since its load gets frames decoded ahead from its next wrap on, if nothing is heard: giving the
/// decoder a queue seeks in place, which cuts the sound. One that is heard keeps its sound and gets them once it is
/// muted (or as a new source). Back at 1× the queue empties, and the clip loops on throughout.
#[test]
fn a_loop_sped_up_live_decodes_ahead_from_its_next_silent_wrap() {
    let Some((_serial, gfx)) = gpu() else { return };
    let silent = ensure_clip("frame_index_30", ClipSpec::FrameIndex { frames: 30 });
    for (clip, heard) in [(silent, false), (frame_index_with_sound(), true)] {
        no_decoder_left();
        let mut src = open_ready(&gfx, path_str(&clip), json!({"loop": true, "hwdec": "no"}));
        let wake = Some(src.wake_fd());
        let mut wraps = Wraps::new();
        let mut on = |src: &mut MpvSource, n: usize| {
            let to = wraps.seen + n;
            let (_, ok) = pump(&gfx, src, wake, Duration::from_secs(10), |_, s| wraps.look(&gfx, s).1 >= to);
            assert!(ok, "heard {heard}: not {n} more wraps in 10 s");
            settle(&gfx, src);
            (src.decoded_ahead(), decoder_threads())
        };
        assert_eq!(on(&mut src, 1), (0, 0), "heard {heard}: decoded ahead at 1×");
        src.apply("speed", &PropValue::F64(2.0)).expect("speed");
        if heard {
            assert_eq!(on(&mut src, 2), (0, 0), "a loop that is heard had its decoder restarted");
            src.apply("gain.mute", &PropValue::F64(-96.0)).expect("mute");
        }
        let (frames, queues) = on(&mut src, 2);
        assert!(frames >= 3 && queues == 1, "heard {heard}: {frames} frames asked of {queues} decoder queues");
        assert_eq!(src.mpv_get_string("vd-queue-max-samples"), Some(frames.to_string()));
        src.apply("speed", &PropValue::F64(1.0)).expect("speed");
        assert_eq!(on(&mut src, 1), (1, 1), "heard {heard}: back at 1×");
    }
}

/// A decoder that hands out its own surfaces never fills a queue: one made while the same source was decoded in software
/// goes when `hwdec` changes to a zero-copy one or a new file loads, which may be decoded that way; the clip loops on.
/// Only where the source has a zero-copy interop (`RENDER_WORKER` on).
#[test]
fn a_queue_goes_before_a_decoder_hands_out_its_own_surfaces() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip("flash_1080p120_54", FLASH_120);
    for new_file in [false, true] {
        no_decoder_left();
        let mut src = open_ready(&gfx, path_str(&clip), json!({"loop": true, "speed": 2.0, "hwdec": "auto"}));
        if src.hwdec_interop().is_none() {
            println!("SKIP: no zero-copy decoding on this machine or without the render worker");
            return;
        }
        assert!(decodes_as(&src, "zero-copy"), "mpv fell back from the GPU: a queue took its surfaces");
        let wake = Some(src.wake_fd());
        let until = |src: &mut MpvSource, queues: usize, decoder: &str| {
            let (_, ok) = pump(&gfx, src, wake, Duration::from_secs(5), |_, s| {
                let now = s.mpv_get_string("hwdec-current").unwrap_or_default();
                decoder_threads() == queues && now == decoder
            });
            assert!(ok, "new file {new_file}: {} queues, not {queues}, decoded {decoder:?}", decoder_threads());
        };
        let zero_copy = src.mpv_get_string("hwdec-current").expect("a decoder");
        until(&mut src, 0, &zero_copy);
        src.apply("hwdec", &PropValue::Str("no".into())).expect("software");
        until(&mut src, 1, "no");
        if new_file {
            // Still decoded in software: the queue is back at its first wrap, not before.
            let big = ensure_clip("flash_4k30_30", ClipSpec::Flash { w: 3840, h: 2160, fps: 30, frames: 30 });
            src.apply("path", &PropValue::Str(path_str(&big).into())).expect("path");
            let (evs, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(8), |evs, _| ready(evs));
            assert!(ok, "the new file never readied: {evs:?}");
            assert_eq!(decoder_threads(), 0, "a queue before the new file's decoder is known");
            until(&mut src, 1, "no");
        }
        if !new_file {
            // A decoder that turns zero-copy with its queue on, as after a wrap judged before mpv told of the change.
            let zero = mpv_hwdec("auto", src.hwdec_interop());
            src.mpv_set_string("hwdec", &zero).expect("raw hwdec");
            until(&mut src, 0, &zero_copy);
            src.apply("hwdec", &PropValue::Str("no".into())).expect("software");
            until(&mut src, 1, "no");
        }
        src.apply("hwdec", &PropValue::Str("auto".into())).expect("zero-copy");
        until(&mut src, 0, &zero_copy);
        let mut wraps = 0;
        let mut last = 0;
        let (_, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(5), |_, s| {
            if let Some(n) = common::flash_index(centre(&gfx, s)) {
                wraps += usize::from(n < last);
                last = n;
            }
            wraps > 2
        });
        assert!(ok, "new file {new_file}: not three more wraps");
        until(&mut src, 0, &zero_copy);
    }
}

/// Frames decoded ahead are only shown in their turn: a pause just before a wrap holds the frame it came on, a seek made
/// in that pause shows its own frame, and a loop turned off ends on its last frame after the passes it said
/// (`extra_passes`), with the next pass's head already decoded each time. In
/// software and copy decoding.
#[test]
fn frames_decoded_ahead_never_pass_a_pause_a_seek_or_an_end() {
    let Some((_serial, gfx)) = gpu() else { return };
    for (how, opt) in &DECODINGS[..2] {
        let mut src =
            open_ready(&gfx, path_str(&frame_index_with_sound()), json!({"loop": true, "speed": 2.0, "hwdec": opt}));
        if !decodes_as(&src, how) {
            continue;
        }
        let wake = Some(src.wake_fd());
        assert!(src.decoded_ahead() >= 3, "nothing decoded ahead: this proved nothing");
        let mut wraps = Wraps::new();
        let (_, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(5), |_, s| {
            let (m, n) = wraps.look(&gfx, s);
            n >= 1 && (25..=27).contains(&m)
        });
        assert!(ok, "never near a wrap");
        src.apply("paused", &PropValue::Bool(true)).expect("pause");
        // What mpv already gave its video output still shows (a few frames, `SnapshotSource`'s reason).
        pump(&gfx, &mut src, wake, Duration::from_millis(200), |_, _| false);
        let held = wraps.look(&gfx, &src).0;
        pump(&gfx, &mut src, wake, Duration::from_millis(300), |_, _| false);
        assert!((wraps.look(&gfx, &src).0 - held).abs() <= 1, "the picture moved in a pause, from frame {held}");
        src.apply("position", &PropValue::F64(0.5)).expect("seek");
        let (_, ok) =
            pump(&gfx, &mut src, wake, Duration::from_secs(3), |_, s| (wraps.look(&gfx, s).0 - 15).abs() <= 1);
        assert!(ok, "the seek to 0.5 s shows frame {}, not 15", wraps.look(&gfx, &src).0);
        src.apply("paused", &PropValue::Bool(false)).expect("resume");
        src.apply("loop", &PropValue::Bool(false)).expect("loop off");
        let Some(PropValue::I64(said)) = src.read("extra_passes") else { panic!("no extra_passes") };
        let mut wraps = Wraps::new();
        let (_, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(6), |evs, s| {
            wraps.look(&gfx, s);
            ended(evs)
        });
        assert!(ok, "never ended");
        let (m, begun) = wraps.look(&gfx, &src);
        assert_eq!(begun as i64, said, "the passes begun before the end");
        // mpv says the end with its last frames still on their way to the texture, with a queue or without.
        let (_, ok) = pump(&gfx, &mut src, wake, Duration::from_millis(500), |_, s| wraps.look(&gfx, s).0 == 29);
        assert!(ok, "ended on frame {}, not its last (29); {m} as it ended", wraps.look(&gfx, &src).0);
    }
}

/// `sources::mpv` `QUEUED_AHEAD` at speed 1: a loop turned off closer than this to its pass's end ends a pass later.
const QUEUED_AHEAD: f64 = 0.5;
/// How clearly a loop-off test's write must fall on its side of [`QUEUED_AHEAD`]: the pass is a little longer than
/// the clip's second (`sources::passes`), and the source decides from mpv's last reported position.
const SIDE_MARGIN: f64 = 0.05;
/// Fresh starts a loop-off test makes when the test thread comes back past the window its write needs (a busy
/// machine holds it off for a few frames, and the playback runs on): the write would test something else.
const WINDOW_TRIES: usize = 5;

/// Counts the passes a frame-index clip begins while it is pumped, by its picture: the marker going back more than its
/// read's ±1 (to the first frame, or near it past frames this thread didn't see). Not by `time_pos`: that follows the
/// source's own idea of its end (the next pass from a last frame on).
struct Wraps {
    last: Option<i32>,
    seen: usize,
}

impl Wraps {
    fn new() -> Self {
        Wraps { last: None, seen: 0 }
    }

    /// The marker shown now and the passes begun so far.
    fn look(&mut self, gfx: &Gfx, s: &MpvSource) -> (i32, usize) {
        let m = s.texture().map_or(-1, |t| i32::from(read_rgba(gfx, t, 32, 32)[0]));
        if self.last.is_some_and(|l| m < l - 2) {
            self.seen += 1;
        }
        self.last = Some(m);
        (m, self.seen)
    }
}

/// [`ClipSpec::FrameIndex`]'s 30 frames with a tone as long: a loop-off's extra pass is for a sound already queued.
fn frame_index_with_sound() -> std::path::PathBuf {
    ensure_clip("frame_index_audio_30", ClipSpec::FrameIndexWithAudio { frames: 30, tone_hz: 440.0 })
}

/// The position the source last reported, which `push_loop` decides from.
fn time_pos(s: &MpvSource) -> f64 {
    match s.read("time_pos") {
        Some(PropValue::F64(t)) => t,
        _ => 0.0,
    }
}

/// A loop turned off less than `sources::mpv` `QUEUED_AHEAD` (0.5 s) before its pass's end ends one pass later (that
/// pass's first sound is already queued and would play after the picture stopped) and says so (`extra_passes` 1)
/// until that pass shows: `align: end` counts it
/// (`recipes::transition` `align_end_counts_the_one_more_pass_of_a_late_loop_off`).
/// Turned off earlier, or with no sound to queue (a silent clip), it ends with its own pass. Each case checks that its
/// write fell on its own side of `QUEUED_AHEAD` and starts again when it didn't ([`WINDOW_TRIES`]). The end is counted
/// in the passes the picture begins ([`Wraps`]), not wall time: on a busy machine mpv's playback runs behind the clock.
/// And where the picture is when `extra_passes` goes to 0 is read off the texture, which this thread draws: drawn too
/// late, it shows a frame mpv is past (once: frame 26 with nothing dropped, though the source clears the count only
/// within 1.5 frames of its pass's end), and mpv may drop the ones it is late for (once: frame 25 shown as the pass
/// ended), so a case whose texture lagged that way starts again too.
#[test]
fn a_late_loop_off_plays_one_more_pass_and_says_so() {
    let Some((_serial, gfx)) = gpu() else { return };
    let sound = frame_index_with_sound();
    let silent = ensure_clip("frame_index_30", ClipSpec::FrameIndex { frames: 30 });
    // (clip, turned off at, a pass more)
    for (clip, off_at, extra) in [(&sound, 0.3, false), (&sound, 0.8, true), (&silent, 0.8, false)] {
        let late = off_at > 1.0 - QUEUED_AHEAD;
        for attempt in 1..=WINDOW_TRIES {
            let mut src = open_ready(&gfx, path_str(clip), json!({"loop": true}));
            let wake = Some(src.wake_fd());
            let (_, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(3), |_, s| time_pos(s) >= off_at);
            assert!(ok, "never played to {off_at} s");
            let left = 1.0 - time_pos(&src);
            let on_its_side =
                if late { left < QUEUED_AHEAD - SIDE_MARGIN } else { left > QUEUED_AHEAD + SIDE_MARGIN };
            if !on_its_side {
                let at = 1.0 - left;
                assert!(attempt < WINDOW_TRIES, "loop off at {off_at} s came at {at:.2} s {WINDOW_TRIES} times");
                eprintln!("loop off at {off_at} s came at {at:.2} s: starting again");
                continue;
            }
            let what = format!("{} loop off at {off_at} s", if extra || !late { "a" } else { "a silent" });
            let drops = |s: &MpvSource| s.frame_skip_state()["vo_drops"].as_u64().unwrap_or(0);
            let drops_before = drops(&src);
            src.apply("loop", &PropValue::Bool(false)).expect("loop off");
            assert_eq!(src.read("extra_passes"), Some(PropValue::I64(i64::from(extra))), "{what}");
            let mut wraps = Wraps::new();
            wraps.look(&gfx, &src);
            // The marker shown, the passes begun, the frames mpv dropped and how many frames the texture was behind
            // mpv's own position at the look before, when `extra_passes` first read 0.
            let (mut cleared, mut behind) = (None, 0);
            let (_, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(6), |evs, s| {
                let (marker, begun) = wraps.look(&gfx, s);
                if cleared.is_none() && s.read("extra_passes") == Some(PropValue::I64(0)) {
                    cleared = Some((marker, begun, drops(s) - drops_before, behind));
                } else if time_pos(s) > 0.0 {
                    behind = (time_pos(s) * 30.0).round() as i32 - marker;
                }
                ended(evs)
            });
            assert!(ok, "{what}: never ended");
            assert_eq!(wraps.seen, usize::from(extra), "{what}: the passes the picture began before the end");
            if extra {
                // Around the wrap: the last frame of A's pass or the first ones of the one more.
                let (marker, begun, dropped, behind) = cleared.expect("extra_passes never went to 0");
                let at_the_wrap = (begun == 0 && marker >= 27) || (begun == 1 && marker <= 3);
                if !at_the_wrap && (dropped > 0 || behind > 2) && attempt < WINDOW_TRIES {
                    eprintln!(
                        "{what}: frame {marker} shown ({behind} behind mpv, {dropped} dropped) as extra_passes went \
                         to 0: starting again"
                    );
                    continue;
                }
                assert!(
                    at_the_wrap,
                    "extra_passes went to 0 on frame {marker} with {begun} passes begun ({dropped} frames dropped, \
                     {behind} behind mpv), not as the one more began"
                );
            }
            break;
        }
    }
}

/// A clip shorter than `sources::mpv` `QUEUED_AHEAD` has sound queued past more than one of its pass ends: a loop
/// turned off ends with the last pass that sound reaches, and says how many passes it plays after the one shown
/// (`extra_passes`) — the passes its picture then begins. `align: end` counts them
/// (`recipes::transition` `align_end_counts_every_pass_of_a_late_loop_off`). A 0.3 s pass turned off 0.15–0.25 s in:
/// 0.5 s later is two passes on.
#[test]
fn a_loop_off_counts_every_pass_its_queued_sound_reaches() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip("frame_index_audio_9", ClipSpec::FrameIndexWithAudio { frames: 9, tone_hz: 440.0 });
    let mut src = open_ready(&gfx, path_str(&clip), json!({"loop": true}));
    let wake = Some(src.wake_fd());
    let (_, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(3), |_, s| (0.15..0.25).contains(&time_pos(s)));
    assert!(ok, "never played to 0.15 s of a pass");
    src.apply("loop", &PropValue::Bool(false)).expect("loop off");
    let said = match src.read("extra_passes") {
        Some(PropValue::I64(n)) => n,
        other => panic!("extra_passes {other:?}"),
    };
    assert_eq!(said, 2, "passes after the one shown");
    let mut wraps = Wraps::new();
    wraps.look(&gfx, &src);
    let (_, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(6), |evs, s| {
        wraps.look(&gfx, s);
        ended(evs)
    });
    assert!(ok, "never ended");
    assert_eq!(wraps.seen as i64, said, "the passes the picture began before the end");
}

/// A loop turned off and then set off again later in the same pass keeps the end it got: the repeat is no new turn-off,
/// and taken as a late one it would add a pass each time (a writer re-sending its props near a pass's end would never
/// let the source end). The first write must be an early one and the second must come before the end; a run that
/// misses either starts again ([`WINDOW_TRIES`]). On a clip with sound: on a silent one a late write adds no pass.
#[test]
fn a_repeated_loop_off_keeps_its_end() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = frame_index_with_sound();
    for attempt in 1..=WINDOW_TRIES {
        let again = |why: String| {
            assert!(attempt < WINDOW_TRIES, "{why} {WINDOW_TRIES} times");
            eprintln!("{why}: starting again");
        };
        let mut src = open_ready(&gfx, path_str(&clip), json!({"loop": true}));
        let wake = Some(src.wake_fd());
        let (_, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(3), |_, s| time_pos(s) >= 0.3);
        assert!(ok, "never played to 0.3 s");
        let left = 1.0 - time_pos(&src);
        if left <= QUEUED_AHEAD + SIDE_MARGIN {
            again(format!("the first loop off came at {:.2} s", 1.0 - left));
            continue;
        }
        src.apply("loop", &PropValue::Bool(false)).expect("loop off");
        let mut wraps = Wraps::new();
        wraps.look(&gfx, &src);
        let (evs, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(3), |evs, s| {
            wraps.look(&gfx, s);
            ended(evs) || time_pos(s) >= 0.8
        });
        assert!(ok, "never played to 0.8 s");
        if ended(&evs) {
            again("the repeated loop off came after the end".into());
            continue;
        }
        src.apply("loop", &PropValue::Bool(false)).expect("loop off again");
        assert_eq!(src.read("extra_passes"), Some(PropValue::I64(0)), "the repeated loop off added a pass");
        let (_, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(6), |evs, s| {
            wraps.look(&gfx, s);
            ended(evs)
        });
        assert!(ok, "never ended");
        assert_eq!(wraps.seen, 0, "the passes the picture began after the first loop off");
        return;
    }
}

/// Nor does muting it meanwhile move it: a late loop-off's one more pass (its sound was queued) stays when the writer
/// turns the sound off and sends its `loop: false` again.
#[test]
fn a_repeated_loop_off_keeps_its_end_once_muted() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = frame_index_with_sound();
    let mut src = open_ready(&gfx, path_str(&clip), json!({"loop": true}));
    let wake = Some(src.wake_fd());
    for attempt in 1..=WINDOW_TRIES {
        // Also not from the last frame on, where the next pass's 0 reads already.
        let (_, ok) =
            pump(&gfx, &mut src, wake, Duration::from_secs(3), |_, s| (0.6..0.8).contains(&time_pos(s)));
        if ok {
            break;
        }
        assert!(attempt < WINDOW_TRIES, "never seen between 0.6 and 0.8 s of a pass");
    }
    src.apply("loop", &PropValue::Bool(false)).expect("loop off");
    assert_eq!(src.read("extra_passes"), Some(PropValue::I64(1)), "a late loop off's one more pass");
    src.apply("no_audio", &PropValue::Bool(true)).expect("muted");
    src.apply("loop", &PropValue::Bool(false)).expect("loop off again");
    assert_eq!(src.read("extra_passes"), Some(PropValue::I64(1)), "the repeated loop off took its pass back");
}

/// `time_pos` and `extra_passes` always name the same pass, also right after a loop-off: on a pass's last frame a loop
/// that plays on already reads the next pass's 0, and turned off there (a silent clip: with its own pass) it reads the
/// last frame's own time. Left at 0 with no pass to come, `align: end` saw a whole pass left while the last frame
/// showed. Whether the write fell on the last frame shows in how soon the clip ends (a pass later: it starts again).
#[test]
fn a_loop_off_on_the_last_frame_reads_that_frames_time() {
    let Some((_serial, gfx)) = gpu() else { return };
    let silent = ensure_clip("frame_index_30", ClipSpec::FrameIndex { frames: 30 });
    for attempt in 1..=WINDOW_TRIES {
        let mut src = open_ready(&gfx, path_str(&silent), json!({"loop": true}));
        let wake = Some(src.wake_fd());
        let mut past_half = false;
        let (_, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(5), |_, s| {
            past_half |= time_pos(s) > 0.5;
            past_half && time_pos(s) == 0.0
        });
        assert!(ok, "never read 0 again");
        src.apply("loop", &PropValue::Bool(false)).expect("loop off");
        let (t, extra) = (time_pos(&src), src.read("extra_passes"));
        let off = Instant::now();
        let (_, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(6), |evs, _| ended(evs));
        assert!(ok, "never ended");
        if off.elapsed() > Duration::from_millis(500) {
            assert!(attempt < WINDOW_TRIES, "the loop off came on the next pass {WINDOW_TRIES} times");
            eprintln!("the loop off came on the next pass: starting again");
            continue;
        }
        assert_eq!(extra, Some(PropValue::I64(0)));
        assert!(t > 0.9, "time_pos {t:.3} with the last frame shown and no pass after it");
        return;
    }
}

/// A load mpv couldn't open (its file emptied between the measurement and mpv's open: the list names the file measured,
/// so a removed one would still play) leaves no earlier pass list behind: mpv runs loads in order, so the current one's
/// end leaves it no use for an earlier one's memory files. A source that kept failing that way kept every list it had
/// made, three memory files each.
#[test]
fn a_failed_load_keeps_no_earlier_pass_list() {
    let Some((_serial, gfx)) = gpu() else { return };
    let lists = pass_lists;
    let dir = std::env::temp_dir().join("failed-loads");
    std::fs::create_dir_all(&dir).expect("temp dir");
    let clip = frame_index_with_sound();
    let mut src = open_ready(&gfx, path_str(&clip), json!({"loop": true}));
    let wake = Some(src.wake_fd());
    let held = lists();
    assert!(held > 0, "the clip plays as a pass list");
    for i in 0..4 {
        let emptied = dir.join(format!("emptied-{i}.mkv"));
        std::fs::copy(&clip, &emptied).expect("a copy of the clip");
        src.apply("path", &PropValue::Str(path_str(&emptied).into())).expect("path");
        // Measured while the source isn't pumped: its load reaches mpv only then, once the file is empty.
        std::thread::sleep(Duration::from_millis(1500));
        std::fs::File::create(&emptied).expect("the copy emptied in place");
        let (evs, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(5), |e, _| {
            e.iter().any(|e| matches!(e, SourceEvent::Error { .. }))
        });
        assert!(ok, "load {i} of a file emptied didn't fail: {evs:?}");
    }
    assert!(lists() <= held, "{} memory files of pass lists after 4 failed loads, {held} before", lists());
}

/// The memory files of the pass lists this process holds (`sources::passes::PassList`): none = every load plays plain.
fn pass_lists() -> usize {
    let fds = std::fs::read_dir("/proc/self/fd").expect("the process's descriptors");
    fds.filter_map(|e| std::fs::read_link(e.ok()?.path()).ok())
        .filter(|l| l.to_string_lossy().contains("liascape-passes"))
        .count()
}

/// A `path` change whose measurement is slow mutes the old file (`sources::mpv` `SILENCE_AFTER`): playing on aloud,
/// its sound would go on under its held picture. And mpv never goes idle on the way: idle closes its audio output, and
/// the new file would then wait for a new PipeWire stream (`tests/api.rs`
/// `a_measured_path_change_sounds_no_worse_than_a_plain_one`). The new file's measurement is held
/// (`passes::hold_measuring`, a stalled mount's stand-in) for longer than the old file would take to stop, then let go:
/// the new file plays, and plays aloud.
#[test]
fn a_path_change_mutes_the_old_file_and_never_idles() {
    let Some((_serial, gfx)) = gpu() else { return };
    let red = ensure_clip("solid_red_2s", RED_2S);
    let blue = ensure_clip("solid_blue_1s", BLUE_1S);
    let mut src = open_ready(&gfx, path_str(&red), json!({"loop": true}));
    let wake = Some(src.wake_fd());
    settle(&gfx, &mut src);
    assert_eq!(src.mpv_get_string("idle-active").as_deref(), Some("no"), "the old file plays");
    assert_eq!(src.mpv_get_string("mute").as_deref(), Some("no"), "the old file plays aloud");
    let held = liascape_player::sources::passes::hold_measuring(path_str(&blue));
    src.apply("path", &PropValue::Str(path_str(&blue).into())).expect("path");
    let mut idle = false;
    // Raw reads only once every request sent so far has been answered (`settle`'s condition): a read with the path
    // change's `loadfile` or the mute still in flight sees mpv before them.
    let mut seen = |s: &MpvSource| {
        if s.requests_in_flight() > 0 {
            return false;
        }
        idle |= s.mpv_get_string("idle-active").as_deref() != Some("no");
        s.mpv_get_string("mute").as_deref() == Some("yes")
    };
    let (evs, muted) = pump(&gfx, &mut src, wake, Duration::from_millis(1000), |_, s| {
        seen(s)
    });
    // Well inside the wait's bound (`sources::mpv` `MEASURE_WAIT`), and well past the 10–35 ms an old file takes to
    // stop: a stop sent with the path change would have gone idle by now.
    let (more, _) = pump(&gfx, &mut src, wake, Duration::from_millis(300), |_, s| {
        seen(s);
        false
    });
    drop(held);
    let (after, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(8), |e, s| {
        seen(s);
        ready(e)
    });
    assert!(!ready(&evs) && !ready(&more), "the new file loaded before its measurement was in: proved nothing");
    assert!(ok, "the new file never played: {after:?}");
    assert!(!idle, "mpv went idle between the files (its audio output closed)");
    assert!(muted, "the old file was still heard while the new one was measured: {evs:?}");
    settle(&gfx, &mut src);
    assert_eq!(src.mpv_get_string("mute").as_deref(), Some("no"), "the new file plays muted");
    assert_rgb(centre(&gfx, &src), [0, 0, 255], 3, "the new file shown");
}

/// A measurement that doesn't answer (a file on a stalled mount: its `stat` hangs, held here by
/// `passes::hold_measuring`) holds the new file's load no longer than its bound: past it the file plays plain.
#[test]
fn a_stalled_measurement_plays_the_new_file_plain() {
    let Some((_serial, gfx)) = gpu() else { return };
    let red = ensure_clip("solid_red_2s", RED_2S);
    let blue = ensure_clip("solid_blue_1s", BLUE_1S);
    let mut src = open_ready(&gfx, path_str(&red), json!({"loop": true}));
    let wake = Some(src.wake_fd());
    assert!(pass_lists() > 0, "the old file plays as a pass list");
    let held = liascape_player::sources::passes::hold_measuring(path_str(&blue));
    src.apply("path", &PropValue::Str(path_str(&blue).into())).expect("path");
    let (evs, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(8), |e, _| ready(e));
    let lists = pass_lists();
    let shown = ok.then(|| centre(&gfx, &src));
    drop(held);
    assert!(ok, "the new file never played while its measurement stalled: {evs:?}");
    assert_rgb(shown.expect("a frame"), [0, 0, 255], 3, "the new file shown");
    assert_eq!(lists, 0, "the new file plays plain past the bound");
}

/// A file replaced after its measurement and before mpv opens it never plays with the measured file's pass lengths:
/// what the source shows and the length it reports belong to one file. Here a 2 s clip is measured, a 1 s one moved
/// over it while the source isn't pumped, and only then is its load sent.
#[test]
fn a_file_swapped_after_its_measurement_keeps_its_own_pass_lengths() {
    let Some((_serial, gfx)) = gpu() else { return };
    let dir = std::env::temp_dir().join("swapped-after-measure");
    std::fs::create_dir_all(&dir).expect("temp dir");
    let (red, blue) = (ensure_clip("solid_red_2s", RED_2S), ensure_clip("solid_blue_1s", BLUE_1S));
    let ext = |p: &std::path::Path| p.extension().expect("an extension").to_owned();
    let at = dir.join("clip").with_extension(ext(&red));
    let next = dir.join("next").with_extension(ext(&blue));
    std::fs::copy(&red, &at).expect("the 2 s clip");
    std::fs::copy(&blue, &next).expect("the 1 s clip");
    let mut src = open_ready(&gfx, path_str(&frame_index_with_sound()), json!({"loop": true}));
    let wake = Some(src.wake_fd());
    src.apply("path", &PropValue::Str(path_str(&at).into())).expect("path");
    // Measured while the source isn't pumped; the other file moved over it before its load reaches mpv.
    std::thread::sleep(Duration::from_millis(1500));
    std::fs::rename(&next, &at).expect("the 1 s clip moved over the 2 s one");
    let (evs, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(5), |e, s| {
        ready(e) && s.read("duration").is_some()
    });
    assert!(ok, "the load never readied with a duration: {evs:?}");
    assert!(pass_lists() > 0, "the load plays plain: its measurement missed the swap, proved nothing");
    let duration = match src.read("duration") {
        Some(PropValue::F64(d)) => d,
        other => panic!("duration {other:?}"),
    };
    let px = centre(&gfx, &src);
    let (file, len) = if px[2] > px[0] { ("the 1 s clip", 1.0) } else { ("the 2 s clip", 2.0) };
    assert!((duration - len).abs() < 0.1, "{file} shown ({px:?}) with passes of {duration:.3} s");
}

/// A live `path` change to a WebM (VP9 and Opus) plays it as its pass list, whose innermost level names the file by
/// its descriptor (`/proc/self/fd/N`, no extension: the demuxer goes by content): its picture shows and moves, and its
/// sound flows.
#[test]
fn a_path_change_to_a_webm_plays_it_through_its_descriptor() {
    let Some((_serial, gfx)) = gpu() else { return };
    let red = ensure_clip("solid_red_2s", RED_2S);
    let webm = ensure_clip("webm_green_2s", ClipSpec::Webm { rgb: [0, 255, 0], secs: 2.0, tone_hz: 440.0 });
    let mut src = open_ready(&gfx, path_str(&red), json!({"loop": true}));
    let wake = Some(src.wake_fd());
    src.apply("path", &PropValue::Str(path_str(&webm).into())).expect("path");
    let (evs, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(5), |e, _| {
        ready(e) && has(e, &SourceEvent::AudioFlowing)
    });
    assert!(ok, "the WebM never readied with its sound flowing: {evs:?}");
    assert!(pass_lists() > 0, "the WebM plays plain, not through its descriptor: proved nothing");
    assert_rgb(centre(&gfx, &src), [0, 255, 0], 8, "the WebM's picture");
    assert_eq!(src.mpv_get_string("audio-codec-name").as_deref(), Some("opus"), "its sound track");
    let (pos, pts) = (time_pos(&src), src.mpv_get_f64("audio-pts").unwrap_or(0.0));
    pump(&gfx, &mut src, wake, Duration::from_millis(600), |_, _| false);
    let (pos2, pts2) = (time_pos(&src), src.mpv_get_f64("audio-pts").unwrap_or(0.0));
    assert!((pos2 - pos).rem_euclid(2.0) > 0.2, "the picture stood still: time_pos {pos:.3} → {pos2:.3}");
    assert!(pts2 - pts > 0.2 || pts2 < pts, "the sound stood still: audio-pts {pts:.3} → {pts2:.3}");
}

/// A live `path` change to an animated GIF plays its frames (a GIF never plays as a pass list: `passes::pass_of`).
#[test]
fn a_path_change_to_a_gif_plays_its_frames() {
    let Some((_serial, gfx)) = gpu() else { return };
    let red = ensure_clip("solid_red_2s", RED_2S);
    let gif = ensure_clip("gif_red_blue_20", ClipSpec::Gif { frames: 20 });
    let mut src = open_ready(&gfx, path_str(&red), json!({"loop": true}));
    let wake = Some(src.wake_fd());
    src.apply("path", &PropValue::Str(path_str(&gif).into())).expect("path");
    let (evs, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(5), |e, _| ready(e));
    assert!(ok, "the GIF never readied: {evs:?}");
    assert_eq!(src.kind(), "video", "an animated GIF is a video");
    // Red, then blue, then red…: each change of colour is a frame of the GIF shown.
    let mut last = None;
    let mut changes = 0;
    pump(&gfx, &mut src, wake, Duration::from_millis(1500), |_, s| {
        let px = centre(&gfx, s);
        let c = if px[0] > 200 && px[2] < 55 { Some('r') } else if px[2] > 200 && px[0] < 55 { Some('b') } else { None };
        if c.is_some() && c != last {
            changes += usize::from(last.is_some());
            last = c;
        }
        false
    });
    assert!(changes >= 4, "{changes} changes of frame in 1.5 s of a 10 fps GIF");
}

/// A source opened where it never moves — paused, at a frame's exact time — reports that time.
/// mpv's only `time-pos` change (the start's seek target) arrives before the load's
/// PLAYBACK_RESTART, and the frame it lands on has the same time, so no later change follows:
/// the source must still end up knowing it (`time_pos` unknown reads as the graph's 0.0, and a
/// snapshot would save 0). The restore end to end: `tests/supervise.rs`
/// `loop_off_clip_restored_on_its_last_frame_stays_there`.
#[test]
fn opened_still_at_an_exact_frame_reports_its_position() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip("frame_index_120", ClipSpec::FrameIndex { frames: 120 });
    let mut src = open_ready(&gfx, path_str(&clip), json!({"paused": true, "position": 2.0}));
    let wake = Some(src.wake_fd());
    pump(&gfx, &mut src, wake, Duration::from_millis(300), |_, _| {
        false
    });
    assert!(
        matches!(src.read("time_pos"), Some(PropValue::F64(t)) if (t - 2.0).abs() < 1e-3),
        "time_pos {:?}, want 2.0",
        src.read("time_pos")
    );
    assert_rgb(
        read_rgba(&gfx, src.texture().expect("texture"), 32, 32),
        [60, 60, 60],
        1,
        "frame 60 shown",
    );
}

/// `docs/player/modules/sources.md` § Hardware decoding: a hardware `hwdec` on the render worker decodes zero-copy
/// through the worker's GL interop (nvdec frames written into mpv's textures by CUDA, then
/// rendered into ours on the lane and fenced) — and the picture is exactly the software
/// one: orientation, colours within ±3, a frame-exact seek's marker within ±1, frames
/// advancing while playing. On the loop (worker off) the same `hwdec` stays a copy mode with
/// no interop in the render context. Torn/stale frames under fence faults with the
/// interop: `tests/api.rs::render_worker_never_composes_a_torn_frame` (its `hwdec: auto` cases).
#[test]
fn hardware_decoding_matches_software_in_both_render_modes() {
    let Some((_serial, gfx)) = gpu() else { return };
    let split = ensure_clip(
        "split_red_over_blue",
        ClipSpec::SplitV {
            top: [255, 0, 0],
            bottom: [0, 0, 255],
            secs: 2.0,
        },
    );
    let src = open_ready(
        &gfx,
        path_str(&split),
        json!({"paused": true, "hwdec": "auto"}),
    );
    let interop = src.hwdec_interop();
    let cur = src.mpv_get_string("hwdec-current").unwrap_or_default();
    let loaded = src.mpv_get_string("gpu-hwdec-interop").unwrap_or_default();
    println!(
        "render {}: interop {interop:?} (mpv {loaded:?}), hwdec {:?} → {cur:?}",
        src.render_mode(),
        src.mpv_get_string("hwdec")
    );
    if worker_mode() {
        assert_eq!(src.render_mode(), "worker");
        assert_eq!(loaded, interop.unwrap_or("no"));
        if interop == Some("cuda") {
            assert_eq!(cur, "nvdec", "the CUDA interop is loaded: zero-copy nvdec");
        }
    } else {
        assert_eq!(interop, None);
        assert_eq!(loaded, "no", "no interop init in a loop render context");
        assert!(cur == "no" || cur.ends_with("-copy"), "{cur:?}");
    }
    let tex = src.texture().expect("texture after Ready");
    assert_rgb(
        read_rgba(&gfx, tex, tex.w / 2, tex.h / 8),
        [255, 0, 0],
        3,
        "low y (t≈0) must be the image TOP (red)",
    );
    assert_rgb(
        read_rgba(&gfx, tex, tex.w / 2, tex.h * 7 / 8),
        [0, 0, 255],
        3,
        "high y must be the image BOTTOM (blue)",
    );
    drop(src);

    let clip = ensure_clip("frame_index_120", ClipSpec::FrameIndex { frames: 120 });
    let mut src = open_ready(
        &gfx,
        path_str(&clip),
        json!({"paused": true, "hwdec": "auto"}),
    );
    let wake = Some(src.wake_fd());
    src.apply("position", &PropValue::F64(2.0))
        .expect("seek applies");
    let (evs, ok) = pump(
        &gfx,
        &mut src,
        wake,
        Duration::from_secs(3),
        |_, s| matches!(s.read("time_pos"), Some(PropValue::F64(t)) if (t - 2.0).abs() < 1e-3),
    );
    assert!(ok, "time_pos never reached 2.0; events: {evs:?}");
    pump(&gfx, &mut src, wake, Duration::from_millis(300), |_, _| {
        false
    });
    let tex = src.texture().expect("texture");
    assert_rgb(
        read_rgba(&gfx, tex, 32, 32),
        [60, 60, 60],
        1,
        "marker after a seek to 2.0 s (frame 60)",
    );
    assert_rgb(
        read_rgba(&gfx, tex, tex.w / 2, tex.h / 2),
        [128, 128, 128],
        2,
        "mid-grey background",
    );
    // Playing: the texture keeps following the decoder (every adopted frame a whole one —
    // a marker on the ladder, never a blend of two).
    src.apply("paused", &PropValue::Bool(false)).unwrap();
    let mut markers = Vec::new();
    let t = Instant::now();
    while t.elapsed() < Duration::from_millis(900) {
        pump(&gfx, &mut src, wake, Duration::from_millis(40), |_, _| {
            false
        });
        if let Some(tex) = src.texture() {
            let px = read_rgba(&gfx, tex, 32, 32);
            assert!(
                (px[0] as i32 - px[1] as i32).abs() <= 1
                    && (px[1] as i32 - px[2] as i32).abs() <= 1,
                "marker not grey (torn/garbled frame?): {px:?}"
            );
            markers.push(px[0]);
        }
    }
    markers.dedup();
    assert!(
        markers.len() >= 10 && markers.windows(2).all(|w| w[1] > w[0]),
        "frames must advance while playing: {markers:?}"
    );
}

/// `loop = true`: never `Ended`; `Position` keeps flowing at ≤ ~10 Hz.
#[test]
fn loop_never_ends_and_position_is_rate_limited() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip(
        "solid_blue_1s",
        ClipSpec::Solid {
            rgb: [0, 0, 255],
            secs: 1.0,
            tone_hz: 440.0,
            tone_dbfs: -20.0,
        },
    );
    let mut src = open_src(&gfx, path_str(&clip), &opts(json!({"loop": true}))).expect("open");
    let wake = Some(src.wake_fd());
    let (evs, _) = pump(&gfx, &mut src, wake, Duration::from_millis(2500), |_, _| {
        false
    });
    assert!(ready(&evs), "no Ready: {evs:?}");
    assert!(!ended(&evs), "loop=true must never end: {evs:?}");
    let pos: Vec<f64> = evs
        .iter()
        .filter_map(|e| match e {
            SourceEvent::Position(t) => Some(*t),
            _ => None,
        })
        .collect();
    assert!(
        (5..=27).contains(&pos.len()),
        "{} Position events in 2.5 s (want ~10 Hz, max ~25)",
        pos.len()
    );
    assert!(
        pos.windows(2).any(|w| w[1] < w[0]),
        "position must wrap on loop: {pos:?}"
    );
}

/// The `glFenceSync` stub (mpvpaper PR #132 technique) is on libmpv's actual path.
#[test]
fn fence_sync_stub_is_used() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip("solid_red_2s", RED_2S);
    let mut src = open_ready(&gfx, path_str(&clip), json!({}));
    let wake = Some(src.wake_fd());
    pump(&gfx, &mut src, wake, Duration::from_millis(300), |_, _| {
        false
    });
    assert!(
        liascape_player::sources::mpv::fence_stub_calls() > 0,
        "libmpv never called glFenceSync through our get_proc_address"
    );
}

#[test]
fn ended_holds_last_frame() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip(
        "solid_blue_1s",
        ClipSpec::Solid {
            rgb: [0, 0, 255],
            secs: 1.0,
            tone_hz: 440.0,
            tone_dbfs: -20.0,
        },
    );
    let mut src = open_src(&gfx, path_str(&clip), &opts(json!({"loop": false}))).expect("open");
    let wake = Some(src.wake_fd());
    let (evs, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(5), |e, _| {
        ended(e)
    });
    assert!(ok, "no Ended within 5 s; events: {evs:?}");
    let ready_at = evs.iter().position(|e| *e == SourceEvent::Ready);
    let ended_at = evs.iter().position(|e| *e == SourceEvent::Ended);
    assert!(
        ready_at.is_some() && ready_at < ended_at,
        "Ready must precede Ended: {evs:?}"
    );

    // keep-open: the last frame stays, and Ended fires once per play-through.
    let (more, _) = pump(&gfx, &mut src, wake, Duration::from_millis(500), |_, _| {
        false
    });
    assert!(!ended(&more), "Ended fired twice: {more:?}");
    let tex = src.texture().expect("texture held after end");
    let px = read_rgba(&gfx, tex, tex.w / 2, tex.h / 2);
    assert_rgb(px, [0, 0, 255], 3, "held last frame after Ended");
    // keep-open-pause=no: mpv must not flip `pause` at EOF (the graph never asked).
    assert_eq!(
        src.read("paused"),
        Some(PropValue::Bool(false)),
        "EOF must not pause the source"
    );

    // A seek back after the end plays again: new frames, time advancing, a second Ended.
    src.apply("position", &PropValue::F64(0.0)).unwrap();
    let t0 = Instant::now();
    let (mut frames, mut evs2) = (0, Vec::new());
    while t0.elapsed() < Duration::from_secs(4) && !ended(&evs2) {
        if src.update(&gfx) {
            frames += 1;
        }
        evs2.extend(src.poll_events());
        wait_wake(wake, 10);
    }
    assert!(
        frames >= 5,
        "only {frames} new frames after seeking back from the end"
    );
    assert!(
        evs2.iter()
            .any(|e| matches!(e, SourceEvent::Position(t) if *t > 0.3)),
        "time_pos never advanced after the seek: {evs2:?}"
    );
    assert!(
        ended(&evs2),
        "no second Ended for the second play-through: {evs2:?}"
    );
    assert_rgb(
        centre(&gfx, &src),
        [0, 0, 255],
        3,
        "held after the second end",
    );
}

#[test]
fn gain_maps_to_volume_gain() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip("solid_red_2s", RED_2S);
    let mut src = open_src(&gfx, path_str(&clip), &opts(json!({}))).expect("open");
    src.apply("gain.user", &PropValue::F64(-6.0)).unwrap();
    src.apply("gain.xfade", &PropValue::F64(-3.0103)).unwrap();
    settle(&gfx, &mut src);
    let vg = src
        .mpv_get_f64("volume-gain")
        .expect("volume-gain readable");
    assert!(
        (vg - -9.0103).abs() < 1e-3,
        "volume-gain = {vg}, want -9.0103 (sum of slots in dB)"
    );
    assert_eq!(src.mpv_get_f64("volume"), Some(100.0), "volume stays 100");
    assert_eq!(src.read("gain.user"), Some(PropValue::F64(-6.0)));
    // Mute dominates down to the -96 dB floor (volume-gain-min=-96 lets mpv accept it).
    src.apply("gain.mute", &PropValue::F64(-96.0)).unwrap();
    settle(&gfx, &mut src);
    assert_eq!(src.mpv_get_f64("volume-gain"), Some(-96.0));
}

#[test]
fn image_source() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip("image_green", ClipSpec::Image { rgb: [0, 255, 0] });
    let mut src = open_ready(&gfx, path_str(&clip), json!({}));
    assert_eq!(src.kind(), "image");
    let tex = src.texture().expect("texture");
    let px = read_rgba(&gfx, tex, tex.w / 2, tex.h / 2);
    assert_rgb(px, [0, 255, 0], 3, "centre of green image");
    assert_eq!(src.read("duration"), None, "an image has no duration");
    let wake = Some(src.wake_fd());
    let (evs, _) = pump(&gfx, &mut src, wake, Duration::from_secs(2), |e, _| {
        ended(e)
    });
    assert!(!ended(&evs), "an image must never end: {evs:?}");
}

/// mpv's VO waits only 200 ms for us to render a frame (vo_libmpv `flip_page`), then drops it. A
/// playing source sends the next one, but a paused source (a transition's pending B) or an image has
/// none: when its only frame went unrendered — the loop busy past that (a burst of switches and
/// teardowns, a debug build, a loaded machine), or not yet knowing the size to render at — it never
/// became Ready and the switch failed after 10 s ("no first frame"; the UI matrix's
/// race:settingsDuringApply, 4/4 on the debug player). Here nothing pumps or renders the source while
/// mpv shows its first frame and gives up on it — then it must still become Ready, with that frame.
#[test]
fn dropped_first_frame_of_a_paused_source_or_image_still_readies() {
    let Some((_serial, gfx)) = gpu() else { return };
    let red = ensure_clip("solid_red_2s", RED_2S);
    let green = ensure_clip("image_green", ClipSpec::Image { rgb: [0, 255, 0] });
    for (path, o, rgb) in [
        (&red, json!({"paused": true}), [255, 0, 0]),
        (&green, json!({}), [0, 255, 0]),
    ] {
        let mut src = open_src(&gfx, path_str(path), &opts(o)).expect("MpvSource::open");
        std::thread::sleep(Duration::from_millis(800)); // the loop stalls: > 3 × mpv's flip timeout
        let wake = Some(src.wake_fd());
        let (evs, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(3), |e, _| {
            ready(e)
        });
        assert!(
            ok,
            "{}: never Ready after its first frame was dropped; events: {evs:?}",
            path.display()
        );
        let tex = src.texture().expect("texture after Ready");
        assert_rgb(
            read_rgba(&gfx, tex, tex.w / 2, tex.h / 2),
            rgb,
            3,
            "the first frame",
        );
    }
}

/// mpv tells a new load's frame size (`dwidth`/`dheight`) only after its first frame was shown, and
/// vo_libmpv waits at most 200 ms for that frame to be rendered: a source that renders only once it
/// knows the size waited out the whole timeout on every open (the frame then counts as a VO drop), and
/// every switch's B was Ready ~200 ms late. Rendered before the size is known (into a target that is
/// never shown), the VO never gives up: no drop, and Ready comes long before the timeout would end.
/// Paused (a transition's B) and playing, in both renderers.
#[test]
fn first_frame_is_rendered_before_mpvs_flip_timeout() {
    let Some((_serial, gfx)) = gpu() else { return };
    let red = ensure_clip("solid_red_2s", RED_2S);
    for o in [json!({"paused": true}), json!({})] {
        let mut src = open_src(&gfx, path_str(&red), &opts(o.clone())).expect("MpvSource::open");
        let wake = Some(src.wake_fd());
        let (evs, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(3), |e, _| ready(e));
        assert!(ok, "{o}: no Ready within 3 s; events: {evs:?}");
        assert_eq!(src.size(), (1920, 1080), "{o}: Ready shows the frame at its own size");
        assert_rgb(centre(&gfx, &src), [255, 0, 0], 3, "the first frame");
        assert_eq!(
            src.mpv_get_string("frame-drop-count").as_deref(),
            Some("0"),
            "{o}: mpv's VO gave up waiting for the first frame to be rendered (flip timeout)"
        );
    }
}

/// A short clip that plays to its end before anything rendered it (the loop or the render worker
/// stalled): it still becomes Ready with its last frame, and `Ended` comes after `Ready` in either
/// renderer (reporting Ended first breaks `ended_holds_last_frame` under load), and an ended clip, like a paused one, has no next frame to render.
#[test]
fn clip_ended_before_any_render_readies_then_ends() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip(
        "solid_blue_1s",
        ClipSpec::Solid {
            rgb: [0, 0, 255],
            secs: 1.0,
            tone_hz: 440.0,
            tone_dbfs: -20.0,
        },
    );
    let mut src = open_src(&gfx, path_str(&clip), &opts(json!({"loop": false}))).expect("open");
    std::thread::sleep(Duration::from_millis(1800)); // the whole clip plays out unrendered
    let wake = Some(src.wake_fd());
    let (evs, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(3), |e, _| {
        ended(e)
    });
    assert!(ok, "no Ended within 3 s; events: {evs:?}");
    let ready_at = evs.iter().position(|e| *e == SourceEvent::Ready);
    let ended_at = evs.iter().position(|e| *e == SourceEvent::Ended);
    assert!(
        ready_at.is_some() && ready_at < ended_at,
        "Ready must precede Ended: {evs:?}"
    );
    let tex = src.texture().expect("texture after Ready");
    assert_rgb(
        read_rgba(&gfx, tex, tex.w / 2, tex.h / 2),
        [0, 0, 255],
        3,
        "its last frame",
    );
}

#[test]
fn no_audio_live() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip("solid_red_2s", RED_2S);
    let mut src = open_ready(&gfx, path_str(&clip), json!({"loop": true}));
    let wake = Some(src.wake_fd());
    let audio_up = |s: &MpvSource| s.mpv_get_string("audio-params/samplerate").is_some();

    let (_, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(3), |_, s| {
        audio_up(s)
    });
    assert!(ok, "audio-params never populated at start");

    // `options/aid` is the raw option we set; the `aid` *property* reads back the
    // selected track id ("1") once `auto` has picked one, so it can't show "auto".
    src.apply("no_audio", &PropValue::Bool(true)).unwrap();
    settle(&gfx, &mut src);
    assert_eq!(src.mpv_get_string("options/aid").as_deref(), Some("no"));
    assert_eq!(src.mpv_get_string("aid").as_deref(), Some("no"));
    let (_, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(3), |_, s| {
        !audio_up(s)
    });
    assert!(ok, "audio-params still set after no_audio=true");

    src.apply("no_audio", &PropValue::Bool(false)).unwrap();
    settle(&gfx, &mut src);
    assert_eq!(src.mpv_get_string("options/aid").as_deref(), Some("auto"));
    let (_, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(3), |_, s| {
        audio_up(s)
    });
    assert!(
        ok,
        "audio-params not set again after no_audio=false (AO re-init)"
    );
    assert_eq!(
        src.mpv_get_string("aid").as_deref(),
        Some("1"),
        "auto picked the track"
    );
}

/// `has_audio` must reflect what mpv actually resolved —
/// `true` for a clip with a real audio stream, `false` for one with none at all
/// (`ClipSpec::FrameIndex`, which `ensure_clip`'s own doc says carries no audio). This is
/// distinct from `no_audio` ([`no_audio_live`] above, our own request to disable it): a
/// file that simply never had an audio track must resolve to `false` here on its own,
/// with nothing else asked of it.
#[test]
fn has_audio_reflects_real_track_presence() {
    let Some((_serial, gfx)) = gpu() else { return };

    let with_audio = ensure_clip("solid_red_2s", RED_2S);
    let mut src = open_ready(&gfx, path_str(&with_audio), json!({}));
    let wake = Some(src.wake_fd());
    let (evs, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(3), |_, s| {
        s.read("has_audio") == Some(PropValue::Bool(true))
    });
    assert!(
        ok,
        "has_audio never became true for a clip with audio: {evs:?}"
    );

    let no_audio_clip = ensure_clip("frame_index_90_r92", ClipSpec::FrameIndex { frames: 90 });
    let mut src2 = open_ready(&gfx, path_str(&no_audio_clip), json!({}));
    let wake2 = Some(src2.wake_fd());
    let (evs2, ok2) = pump(&gfx, &mut src2, wake2, Duration::from_secs(3), |_, s| {
        s.read("has_audio") == Some(PropValue::Bool(false))
    });
    assert!(
        ok2,
        "has_audio never became false for a clip with no audio stream: {evs2:?}"
    );
}

/// The property map, checked against what mpv itself reports.
#[test]
fn property_map_reaches_mpv() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip("solid_red_2s", RED_2S);
    let mut src = open_src(&gfx, path_str(&clip), &opts(json!({}))).expect("open");
    let s = |src: &MpvSource, n: &str| src.mpv_get_string(n).unwrap_or_default();
    // Every apply is async on the render thread; settle before reading mpv back.
    let ap = |src: &mut MpvSource, p: &str, v: PropValue| {
        src.apply(p, &v).unwrap();
        settle(&gfx, src);
    };

    ap(&mut src, "loop", PropValue::Bool(true));
    assert_eq!(s(&src, "loop-file"), "inf");
    ap(&mut src, "loop", PropValue::Bool(false));
    assert_eq!(s(&src, "loop-file"), "no");
    ap(&mut src, "paused", PropValue::Bool(true));
    assert_eq!(s(&src, "pause"), "yes");
    ap(&mut src, "speed", PropValue::F64(1.5));
    assert_eq!(src.mpv_get_f64("speed"), Some(1.5));
    ap(&mut src, "hwdec", PropValue::Str("no".into()));
    assert_eq!(s(&src, "hwdec"), "no");
    // Copy modes only (no GL interop init on the loop); the graph keeps the
    // user's value.
    assert_eq!(s(&src, "gpu-hwdec-interop"), "no");
    ap(&mut src, "hwdec", PropValue::Str("auto".into()));
    assert_eq!(s(&src, "hwdec"), "nvdec-copy,vaapi-copy,auto-copy");
    assert_eq!(src.read("hwdec"), Some(PropValue::Str("auto".into())));
    ap(&mut src, "hwdec", PropValue::Str("nvdec".into()));
    assert_eq!(s(&src, "hwdec"), "nvdec-copy");
    ap(&mut src, "hwdec", PropValue::Str("no".into()));
    ap(&mut src, "fps_cap", PropValue::F64(24.0));
    assert!(s(&src, "vf").contains("fps"), "vf = {:?}", s(&src, "vf"));
    ap(&mut src, "fps_cap", PropValue::F64(0.0));
    assert_eq!(s(&src, "vf"), "");
    ap(&mut src, "cache", PropValue::Bool(false));
    assert_eq!(s(&src, "cache"), "no");
    // `cache: true` = mpv's normal policy (`auto`, the `DisableCache=false` setting),
    // not a forced `yes` (which would RAM-cache every local wallpaper).
    ap(&mut src, "cache", PropValue::Bool(true));
    assert_eq!(s(&src, "cache"), "auto");
    ap(&mut src, "cache", PropValue::Bool(false));
    ap(&mut src, "demuxer_max_mib", PropValue::F64(32.0));
    assert_eq!(src.mpv_get_f64("demuxer-max-bytes"), Some(32.0 * 1048576.0));
    ap(&mut src, "demuxer_max_mib", PropValue::F64(1.5));
    assert_eq!(src.mpv_get_f64("demuxer-max-bytes"), Some(1.5 * 1048576.0));
    ap(&mut src, "demuxer_max_mib", PropValue::F64(0.0));
    assert_eq!(
        src.mpv_get_f64("demuxer-max-bytes"),
        Some(150.0 * 1048576.0),
        "0 = unset → mpv's default"
    );
    ap(&mut src, "demuxer_back_mib", PropValue::F64(8.0));
    assert_eq!(
        src.mpv_get_f64("demuxer-max-back-bytes"),
        Some(8.0 * 1048576.0)
    );
    ap(&mut src, "af", PropValue::Str("lavfi=[anull]".into()));
    assert!(s(&src, "af").contains("anull"), "af = {:?}", s(&src, "af"));
    ap(&mut src, "audio_delay", PropValue::F64(0.25));
    let want = mpv_float(0.25 + AUDIO_DELAY_BIAS);
    assert_eq!(src.mpv_get_f64("audio-delay"), Some(want), "the offset plus the start bias");
    // Every applied value reads back through the Source.
    assert_eq!(src.read("speed"), Some(PropValue::F64(1.5)));
    assert_eq!(src.read("cache"), Some(PropValue::Bool(false)));
}

/// `path` is live too: a new file loads into the same source, `Ready` fires again, the
/// old frame is held until the new one lands, and `kind` follows mpv's image flag.
#[test]
fn path_change_is_live() {
    let Some((_serial, gfx)) = gpu() else { return };
    let red = ensure_clip("solid_red_2s", RED_2S);
    let green = ensure_clip("image_green", ClipSpec::Image { rgb: [0, 255, 0] });
    let mut src = open_ready(&gfx, path_str(&red), json!({"loop": true}));
    assert_eq!(src.kind(), "video");
    src.apply("path", &PropValue::Str(path_str(&green).into()))
        .unwrap();
    assert!(
        src.texture().is_some(),
        "last good frame held across the reload"
    );
    let wake = Some(src.wake_fd());
    let mut held_checks = 0;
    let (evs, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(3), |e, s| {
        if !ready(e) {
            // Until the new file's Ready, update() keeps running but the texture must
            // still be the OLD file's frame (never a blank/old redraw/half-loaded one).
            held_checks += 1;
            assert_rgb(
                centre(&gfx, s),
                [255, 0, 0],
                3,
                "old frame held before Ready",
            );
        }
        ready(e)
    });
    assert!(ok, "no second Ready after the path change: {evs:?}");
    assert!(held_checks >= 1, "never observed the held frame");
    assert_eq!(src.kind(), "image");
    assert_eq!(src.read("duration"), None);
    let tex = src.texture().expect("texture");
    assert_rgb(
        read_rgba(&gfx, tex, tex.w / 2, tex.h / 2),
        [0, 255, 0],
        3,
        "new file shown",
    );
}

/// Fix round 1 (#1): after `open`, `apply` never makes a synchronous core call on the
/// render thread. Provoke the window where a sync call would stall — frames queued that
/// we don't render (vo_libmpv waits on the render thread) plus a seek (the core waits on
/// the VO for the first frame after the restart) — and time a burst of per-frame-style
/// gain changes.
#[test]
fn apply_never_blocks_the_render_thread() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip("solid_red_2s", RED_2S);
    let mut src = open_ready(&gfx, path_str(&clip), json!({"loop": true}));
    std::thread::sleep(Duration::from_millis(80)); // render thread "busy": no update()
    let t = Instant::now();
    src.apply("position", &PropValue::F64(0.5)).unwrap();
    let mut worst = t.elapsed();
    let mut last = 0.0;
    for i in 0..240 {
        last = -(i as f64) * 0.1;
        let t = Instant::now();
        src.apply("gain.xfade", &PropValue::F64(last)).unwrap();
        worst = worst.max(t.elapsed());
    }
    assert!(
        worst <= Duration::from_millis(2),
        "an apply blocked the render thread for {worst:?}"
    );
    let evs = settle(&gfx, &mut src);
    assert!(
        errors(&evs).is_empty() && rejections(&evs).is_empty(),
        "burst produced errors: {evs:?}"
    );
    let vg = src.mpv_get_f64("volume-gain").unwrap();
    // mpv stores volume-gain as a float option (single precision).
    assert!(
        (vg - last).abs() < 1e-4,
        "final volume-gain {vg}, want {last}"
    );
}

/// Fix round 1 (#1): a value mpv rejects (after the synchronous schema gate passed)
/// surfaces as `SourceEvent::Error` naming the property — and `read` reverts.
/// A refused write is `Rejected` (the source is fine), never a load `Error`.
#[test]
fn rejected_property_is_a_rejected_event() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip("solid_red_2s", RED_2S);
    let mut src = open_ready(&gfx, path_str(&clip), json!({}));
    let before = src.read("af");
    src.apply("af", &PropValue::Str("no_such_filter_lp".into()))
        .expect("shape is valid: apply returns Ok, mpv's verdict arrives async");
    let wake = Some(src.wake_fd());
    let (evs, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(2), |e, _| {
        !rejections(e).is_empty()
    });
    assert!(ok, "no Rejected event for a rejected af: {evs:?}");
    assert!(
        errors(&evs).is_empty(),
        "a refused write is not an Error: {evs:?}"
    );
    let reason = rejections(&evs).remove(0);
    assert!(
        reason.starts_with("af: ") && reason.contains("no_such_filter_lp"),
        "Rejected must name the property and value: {reason}"
    );
    assert_eq!(
        src.read("af"),
        before,
        "rejected value must not stick in read()"
    );
}

/// mpv's audio output is up and audio is really decoding into it (the null AO).
fn audio_out_up(s: &MpvSource) -> bool {
    s.mpv_get_string("current-ao").as_deref() == Some("null")
        && s.mpv_get_string("audio-out-params/samplerate").is_some()
        && s.mpv_get_f64("audio-pts").is_some()
}

/// A loudnorm ffmpeg refuses (`I` outside −70…−5) — mpv knows the filter, so the `af` set
/// itself succeeds; only building the chain fails.
const BAD_LOUDNORM: &str = "loudnorm=I=0:TP=-1.5:LRA=11";

/// A source opened with an `af` mpv can't build would play NO audio at all (mpv deselects
/// the track: `current-ao` unset). It falls back to the chain without it: audio flows, one `Rejected` `af`
/// names ffmpeg's own reason (no `Error`: the source is fine), `read("af")` keeps the value
/// asked for, the `sources` probe's `af_refused` says why, the same value again is a no-op,
/// and a good value clears it.
#[test]
fn unbuildable_af_at_open_falls_back_with_audio() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip("solid_red_2s", RED_2S);
    let mut src = open_src(
        &gfx,
        path_str(&clip),
        &opts(json!({"loop": true, "af": BAD_LOUDNORM})),
    )
    .expect("open: the af's shape is valid");
    let wake = Some(src.wake_fd());
    let (evs, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(5), |e, s| {
        !rejections(e).is_empty() && audio_out_up(s) && s.requests_in_flight() == 0
    });
    assert!(
        ok,
        "no fallback with audio (ao {:?}, aid {:?}): {evs:?}",
        src.mpv_get_string("current-ao"),
        src.mpv_get_string("aid")
    );
    assert!(
        errors(&evs).is_empty(),
        "a refused af is not an Error: {evs:?}"
    );
    let rej = rejections(&evs);
    assert_eq!(rej.len(), 1, "one Rejected: {rej:?}");
    assert!(
        rej[0].starts_with("af: ") && rej[0].contains("loudnorm") && rej[0].contains("'I'"),
        "names the af and ffmpeg's reason: {}",
        rej[0]
    );
    assert_eq!(src.read("af"), Some(PropValue::Str(BAD_LOUDNORM.into())));
    let refused = src.af_refused().expect("af_refused");
    assert_eq!(refused.af, BAD_LOUDNORM);
    assert!(refused.reason.contains("out of range"), "{refused:?}");
    let mpv_af = src.mpv_get_string("af").unwrap_or_default();
    assert!(
        !mpv_af.contains("loudnorm") && mpv_af.contains("scaletempo2"),
        "mpv runs the fallback chain: {mpv_af}"
    );

    // The same value again (the backend's next settings pass): nothing sent, nothing new.
    src.apply("af", &PropValue::Str(BAD_LOUDNORM.into()))
        .expect("same value");
    assert_eq!(
        src.requests_in_flight(),
        0,
        "nothing sent for the refused value"
    );
    let (evs, _) = pump(&gfx, &mut src, wake, Duration::from_millis(600), |_, _| {
        false
    });
    assert!(rejections(&evs).is_empty(), "no second refusal: {evs:?}");
    assert!(audio_out_up(&src), "audio still up");

    // A value mpv can build replaces it and clears the refusal.
    src.apply("af", &PropValue::Str("lavfi=[anull]".into()))
        .expect("good af");
    let (evs, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(3), |_, s| {
        s.requests_in_flight() == 0 && audio_out_up(s)
    });
    assert!(ok, "good af never settled: {evs:?}");
    assert!(rejections(&evs).is_empty(), "{evs:?}");
    assert!(src.af_refused().is_none());
    assert!(
        src.mpv_get_string("af")
            .unwrap_or_default()
            .contains("anull")
    );
}

/// The same refusal on a LIVE change: mpv keeps its old chain then, but the unbuildable
/// value stays its `af` (the next audio rebuild — a re-route after a bus bounce — would go
/// silent). The source drops it the same way and the audio keeps flowing, also through a
/// re-route.
#[test]
fn unbuildable_af_live_falls_back_with_audio() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip("solid_red_2s", RED_2S);
    let mut src = open_ready(&gfx, path_str(&clip), json!({"loop": true}));
    let wake = Some(src.wake_fd());
    let (_, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(3), |_, s| {
        audio_out_up(s)
    });
    assert!(ok, "audio up before the change");
    src.apply("af", &PropValue::Str(BAD_LOUDNORM.into()))
        .expect("shape is valid");
    let (evs, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(5), |e, s| {
        !rejections(e).is_empty() && s.requests_in_flight() == 0 && audio_out_up(s)
    });
    assert!(ok, "no fallback with audio: {evs:?}");
    assert!(errors(&evs).is_empty(), "{evs:?}");
    assert!(src.af_refused().is_some());
    assert!(
        !src.mpv_get_string("af")
            .unwrap_or_default()
            .contains("loudnorm"),
        "the unbuildable value is gone from mpv's af"
    );
    // A re-route rebuilds the whole audio chain: it must come back up.
    src.set_audio_route(None).expect("re-route");
    let (evs, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(5), |_, s| {
        s.requests_in_flight() == 0 && audio_out_up(s)
    });
    assert!(ok, "audio gone after a re-route: {evs:?}");
}

/// Fix round 1 (#3a): a path change before the first pump — only the NEW file may ever
/// produce `Ready`, exactly once, and the texture at that moment is the new file's.
#[test]
fn path_change_before_first_pump_shows_only_new_file() {
    let Some((_serial, gfx)) = gpu() else { return };
    let red = ensure_clip("solid_red_2s", RED_2S);
    let blue = ensure_clip("solid_blue_1s", BLUE_1S);
    let mut src = open_src(&gfx, path_str(&red), &opts(json!({"loop": true}))).expect("open");
    // Let A load fully — its FILE_LOADED / PLAYBACK_RESTART / first frame all queued —
    // without pumping anything, then move on: every one of those is now stale.
    std::thread::sleep(Duration::from_millis(300));
    src.apply("path", &PropValue::Str(path_str(&blue).into()))
        .unwrap();
    let wake = Some(src.wake_fd());
    let (mut readies, mut at_ready) = (0, Vec::new());
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_millis(2500) {
        src.update(&gfx);
        for e in src.poll_events() {
            if e == SourceEvent::Ready {
                readies += 1;
                at_ready.push(centre(&gfx, &src));
            }
        }
        wait_wake(wake, 10);
    }
    assert_eq!(
        readies, 1,
        "exactly one Ready (texture colours at Ready: {at_ready:?})"
    );
    assert_rgb(
        at_ready[0],
        [0, 0, 255],
        3,
        "texture at Ready must be the new file",
    );
}

/// Fix round 1 (#3, stale END_FILE): a load that fails *after* the path already moved on
/// must not be reported — least of all under the NEW path — and the new file plays.
#[test]
fn stale_load_error_is_not_reported_for_new_path() {
    let Some((_serial, gfx)) = gpu() else { return };
    let red = ensure_clip("solid_red_2s", RED_2S);
    let missing = "/nonexistent/liascape-player-stale-error.mkv";
    let mut src = open_src(&gfx, missing, &opts(json!({"loop": true}))).expect("open");
    std::thread::sleep(Duration::from_millis(300)); // A's END_FILE(ERROR) queued, unpumped
    src.apply("path", &PropValue::Str(path_str(&red).into()))
        .unwrap();
    let wake = Some(src.wake_fd());
    let (evs, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(3), |e, _| {
        ready(e)
    });
    assert!(ok, "no Ready for the new path: {evs:?}");
    let (more, _) = pump(&gfx, &mut src, wake, Duration::from_millis(300), |_, _| {
        false
    });
    let errs: Vec<String> = errors(&evs).into_iter().chain(errors(&more)).collect();
    assert!(errs.is_empty(), "stale load error leaked: {errs:?}");
    assert_rgb(centre(&gfx, &src), [255, 0, 0], 3, "new file shown");
}

/// Fix round 1 (#3b): a path change to a missing file reports an Error naming THAT
/// path (the old frame stays), and changing back to a valid file recovers with Ready.
#[test]
fn path_change_to_missing_then_back() {
    let Some((_serial, gfx)) = gpu() else { return };
    let red = ensure_clip("solid_red_2s", RED_2S);
    let green = ensure_clip("image_green", ClipSpec::Image { rgb: [0, 255, 0] });
    let mut src = open_ready(&gfx, path_str(&red), json!({"loop": true}));
    let missing = "/nonexistent/liascape-player-path-change-missing.mkv";
    src.apply("path", &PropValue::Str(missing.into())).unwrap();
    let wake = Some(src.wake_fd());
    let (evs, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(3), |e, _| {
        !errors(e).is_empty()
    });
    assert!(ok, "no Error for the missing path: {evs:?}");
    let errs = errors(&evs);
    assert!(
        errs.len() == 1 && errs[0].contains(missing),
        "one Error naming the missing path: {errs:?}"
    );
    assert!(!ready(&evs), "no Ready for a file that failed: {evs:?}");
    assert_rgb(
        centre(&gfx, &src),
        [255, 0, 0],
        3,
        "old frame held after a failed load",
    );

    src.apply("path", &PropValue::Str(path_str(&green).into()))
        .unwrap();
    let (evs, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(3), |e, _| {
        ready(e)
    });
    assert!(ok, "no Ready after changing back to a valid file: {evs:?}");
    assert!(
        errors(&evs).is_empty(),
        "stale errors after recovery: {evs:?}"
    );
    assert_rgb(centre(&gfx, &src), [0, 255, 0], 3, "recovered file shown");
}

/// Fix round 1 (#6): a string with an interior NUL is rejected — never silently
/// truncated/stripped into a different path or filter.
#[test]
fn nul_bytes_are_rejected() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip("solid_red_2s", RED_2S);
    let code = |r: Result<(), liascape_player::graph::ApiError>| r.unwrap_err().code;
    let nul_path = format!("{}\0.png", path_str(&clip));
    assert_eq!(
        open_src(&gfx, &nul_path, &opts(json!({})))
            .err()
            .map(|e| e.code),
        Some("out_of_range")
    );
    let mut src = open_src(&gfx, path_str(&clip), &opts(json!({}))).expect("open");
    assert_eq!(
        code(src.apply("path", &PropValue::Str(nul_path.clone()))),
        "out_of_range"
    );
    assert_eq!(
        code(src.apply("af", &PropValue::Str("anull\0x".into()))),
        "out_of_range"
    );
    assert_eq!(
        src.read("path"),
        Some(PropValue::Str(path_str(&clip).into()))
    );
}

/// Fix round 1 (#7): every schema default is pushed at open, so `read` and mpv agree
/// before anything is applied.
#[test]
fn defaults_applied_at_open_match_mpv() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip("solid_red_2s", RED_2S);
    let mut src = open_src(&gfx, path_str(&clip), &opts(json!({}))).expect("open");
    settle(&gfx, &mut src);
    let s = |n: &str| src.mpv_get_string(n).unwrap_or_default();
    assert_eq!(src.read("cache"), Some(PropValue::Bool(true)));
    assert_eq!(
        s("cache"),
        "auto",
        "cache:true = mpv's normal (auto) policy"
    );
    assert_eq!(src.read("paused"), Some(PropValue::Bool(false)));
    assert_eq!(s("pause"), "no");
    assert_eq!(src.read("loop"), Some(PropValue::Bool(false)));
    assert_eq!(s("loop-file"), "no");
    assert_eq!(src.read("hwdec"), Some(PropValue::Str(String::new())));
    assert_eq!(s("hwdec"), "no");
    assert_eq!(s("vf"), "");
    assert_eq!(src.read("af"), Some(PropValue::Str(String::new())));
    assert!(
        s("af").contains("scaletempo2"),
        "mpv's chain always holds a tempo filter (speed storm): af = {:?}",
        s("af")
    );
    assert_eq!(s("options/aid"), "auto");
    assert_eq!(src.mpv_get_f64("speed"), Some(1.0));
    assert_eq!(src.mpv_get_f64("audio-delay"), Some(mpv_float(AUDIO_DELAY_BIAS)));
    assert_eq!(
        src.mpv_get_f64("demuxer-max-bytes"),
        Some(150.0 * 1048576.0)
    );
    assert_eq!(
        src.mpv_get_f64("demuxer-max-back-bytes"),
        Some(50.0 * 1048576.0)
    );
    assert_eq!(src.mpv_get_f64("volume-gain"), Some(0.0));
    assert_eq!(src.mpv_get_f64("volume"), Some(100.0));
}

/// mpv's built-in Lua scripts per core: by default every core starts six Lua script
/// threads (`lua/commands`, `lua/console`, `lua/context_menu`, `lua/positioning`,
/// `lua/select`, `lua/stats` — 6 of a 1080p core's 28 threads, measured) for an OSD, a
/// console and menus nobody can open on a wallpaper. Each option reads back `no`, and no
/// `lua/*`/`js/*` thread exists in this process while a source plays (sources from the
/// other tests of this binary included: they all go through the same fixed options). RED
/// before: every option `yes` (`load-auto-profiles` `auto`), 6 script threads per core.
#[test]
fn builtin_scripts_are_not_loaded() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip("solid_red_2s", RED_2S);
    let mut src = open_src(&gfx, path_str(&clip), &opts(json!({}))).expect("open");
    settle(&gfx, &mut src);
    let s = |n: &str| {
        src.mpv_get_string(&format!("options/{n}"))
            .unwrap_or_default()
    };
    for name in [
        "load-scripts",
        "osc",
        "ytdl",
        "load-stats-overlay",
        "load-console",
        "load-auto-profiles",
        "load-select",
        "load-commands",
        "load-positioning",
        "load-context-menu",
        "input-builtin-bindings",
        "input-default-bindings",
    ] {
        assert_eq!(s(name), "no", "options/{name}");
    }
    let mut scripts = Vec::new();
    for t in std::fs::read_dir("/proc/self/task").expect("/proc/self/task") {
        let comm = std::fs::read_to_string(t.unwrap().path().join("comm")).unwrap_or_default();
        let comm = comm.trim();
        if comm.starts_with("lua/") || comm.starts_with("js/") {
            scripts.push(comm.to_string());
        }
    }
    assert!(
        scripts.is_empty(),
        "mpv script threads running: {scripts:?}"
    );
}

/// A clipboard per core can crash the compositor (SIGSEGV on rapid switches): mpv ≥ 0.40
/// gives every core a native clipboard at `mpv_initialize` — on X11 (no `WAYLAND_DISPLAY`,
/// a reachable `DISPLAY`) its own X connection on its own thread, on Wayland its own
/// `ext-data-control` connection to the compositor. A wallpaper never reads the clipboard,
/// and when that X connection drops, mpv's clipboard thread `XCloseDisplay`s it → Xlib's
/// default I/O error handler → `exit(1)` from mpv's thread → the NVIDIA EGL atexit
/// teardown under the loop's GL → SIGSEGV. No backend at all, in any environment: the
/// option reads back empty and the core reports no clipboard backend (not `current-clipboard-backend` = `wayland`
/// (a session's `WAYLAND_DISPLAY`), `x11`, or `vo`).
#[test]
fn no_clipboard_backend_per_core() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip("solid_red_2s", RED_2S);
    let mut src = open_src(&gfx, path_str(&clip), &opts(json!({}))).expect("open");
    settle(&gfx, &mut src);
    assert_eq!(
        src.mpv_get_string("current-clipboard-backend"),
        None,
        "an mpv core runs a clipboard backend"
    );
    assert_eq!(
        src.mpv_get_string("options/clipboard-backends").as_deref(),
        Some(""),
        "options/clipboard-backends"
    );
}

/// Fix round 1 (#8): a wrong-typed `open` option is `bad_type`; an mpv rejection of a
/// well-typed value at open is `out_of_range` (not `io`, which is for real I/O).
#[test]
fn open_error_codes() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip("solid_red_2s", RED_2S);
    let code = |o: Value| {
        open_src(&gfx, path_str(&clip), &opts(o))
            .err()
            .map(|e| e.code)
    };
    assert_eq!(code(json!({"kind": 5})), Some("bad_type"));
    assert_eq!(code(json!({"kind": "color"})), Some("out_of_range"));
    let mut o = opts(json!({}));
    o.insert("ao".into(), json!(5));
    assert_eq!(
        open_src(&gfx, path_str(&clip), &o).err().map(|e| e.code),
        Some("bad_type")
    );
    assert_eq!(
        code(json!({"af": "no_such_filter_lp"})),
        Some("out_of_range")
    );
    assert_eq!(code(json!({"position": "x"})), Some("bad_type"));
}

/// Fix round 1 (#9, features-must-compose): start muted, unmute live → the AO really
/// comes up (not just decoder-side audio-params), and mute again tears it down.
#[test]
fn start_muted_then_unmute_live() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip("solid_red_2s", RED_2S);
    let mut src = open_ready(
        &gfx,
        path_str(&clip),
        json!({"loop": true, "no_audio": true}),
    );
    settle(&gfx, &mut src);
    let ao_up = |s: &MpvSource| {
        s.mpv_get_string("current-ao").as_deref() == Some("null")
            && s.mpv_get_string("audio-out-params/samplerate").is_some()
    };
    assert!(!ao_up(&src), "no AO while started muted");
    let wake = Some(src.wake_fd());

    src.apply("no_audio", &PropValue::Bool(false)).unwrap();
    let (_, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(3), |_, s| {
        ao_up(s)
    });
    assert!(ok, "AO never came up after unmuting a muted start");

    src.apply("no_audio", &PropValue::Bool(true)).unwrap();
    let (_, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(3), |_, s| {
        !ao_up(s)
    });
    assert!(ok, "AO still up after muting again");
}

/// Fix round 1 (#5): `open` makes its own context current for the render-context
/// create, and `update` refuses a `Gfx` from a different context (UB per render.h)
/// instead of rendering with it — then works again with the right one.
#[test]
fn update_with_foreign_context_is_refused() {
    let Some((_serial, gfx1)) = gpu() else { return };
    let clip = ensure_clip("solid_red_2s", RED_2S);
    let gfx2 = headless_gl().expect("second context"); // now gfx2's context is current
    let mut src = open_src(&gfx1, path_str(&clip), &opts(json!({}))).expect("open");
    let t0 = Instant::now();
    let mut evs = Vec::new();
    while t0.elapsed() < Duration::from_millis(500) {
        assert!(!src.update(&gfx2), "rendered through a foreign context");
        evs.extend(src.poll_events());
        std::thread::sleep(Duration::from_millis(10));
    }
    let errs = errors(&evs);
    assert!(
        errs.len() == 1 && errs[0].contains("context"),
        "one Error about the foreign context: {evs:?}"
    );
    let wake = Some(src.wake_fd());
    let (evs, ok) = pump(&gfx1, &mut src, wake, Duration::from_secs(3), |e, _| {
        ready(e)
    });
    assert!(ok, "no Ready with the right context: {evs:?}");
    drop(src); // with gfx2 current: Drop switches to gfx1's context and back
}

/// `apply` gates values through the graph's own schema (same codes, same order).
#[test]
fn apply_validates_like_graph() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip("solid_red_2s", RED_2S);
    let mut src = open_src(&gfx, path_str(&clip), &opts(json!({}))).expect("open");
    let code = |r: Result<(), liascape_player::graph::ApiError>| r.unwrap_err().code;
    assert_eq!(
        code(src.apply("speed", &PropValue::F64(9.0))),
        "out_of_range"
    );
    assert_eq!(
        code(src.apply("duration", &PropValue::F64(1.0))),
        "read_only"
    );
    assert_eq!(code(src.apply("paused", &PropValue::F64(1.0))), "bad_type");
    assert_eq!(
        code(src.apply("bogus", &PropValue::F64(1.0))),
        "no_such_prop"
    );
    assert_eq!(
        code(src.apply("gain.bogus", &PropValue::F64(1.0))),
        "no_such_prop"
    );
    assert_eq!(
        code(src.apply("kind", &PropValue::Str("image".into()))),
        "unsupported"
    );
}

#[test]
fn missing_file_reports_error_with_path() {
    let Some((_serial, gfx)) = gpu() else { return };
    let path = "/nonexistent/liascape-player-test-missing.mkv";
    let mut src = open_src(&gfx, path, &opts(json!({}))).expect("open is async");
    let wake = Some(src.wake_fd());
    let (evs, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(3), |e, _| {
        e.iter().any(|e| matches!(e, SourceEvent::Error { .. }))
    });
    assert!(ok, "no Error within 3 s: {evs:?}");
    let reason = evs
        .iter()
        .find_map(|e| match e {
            SourceEvent::Error { reason } => Some(reason.clone()),
            _ => None,
        })
        .unwrap();
    assert!(
        reason.contains(path),
        "Error reason must name the path: {reason}"
    );
    assert!(src.texture().is_none() && !ready(&evs));
}

/// The render context is freed with its GL context current even when the `Gfx` that
/// created it was dropped first (the source keeps the EGL context alive).
#[test]
fn source_outlives_gfx_safely() {
    let Some((_serial, gfx)) = gpu() else { return };
    let clip = ensure_clip("solid_red_2s", RED_2S);
    let src = open_ready(&gfx, path_str(&clip), json!({}));
    drop(gfx);
    drop(src); // must not crash or hang
}

#[test]
fn color_source() {
    let Some((_serial, gfx)) = gpu() else { return };
    let mut c = ColorSource::new([0, 255, 0]);
    assert_eq!(c.kind(), "color");
    assert_eq!(
        c.poll_events(),
        vec![SourceEvent::Ready],
        "Ready immediately"
    );
    assert!(c.poll_events().is_empty(), "Ready only once");
    assert!(c.update(&gfx), "first update paints");
    assert!(!c.update(&gfx), "nothing new to paint");
    let tex = c.texture().expect("texture");
    assert_eq!(c.size(), (tex.w, tex.h));
    assert_eq!(read_rgba(&gfx, tex, 0, 0), [0, 255, 0, 255]);

    c.apply("color", &PropValue::List(vec![255.0, 0.0, 0.0]))
        .unwrap();
    assert!(c.update(&gfx), "a colour change repaints");
    let tex = c.texture().expect("texture");
    assert_eq!(read_rgba(&gfx, tex, 0, 0), [255, 0, 0, 255]);
    assert_eq!(
        c.read("color"),
        Some(PropValue::List(vec![255.0, 0.0, 0.0]))
    );
    assert_eq!(c.read("ready"), Some(PropValue::Bool(true)));
}

/// Fix round (T11 #9): a `SnapshotSource` is the source's frame at the moment it's made —
/// pixel-identical, same size, same orientation (image top at low y) — and it stays
/// that frame while the source moves on.
#[test]
fn snapshot_copies_frame_and_orientation() {
    use liascape_player::sources::SnapshotSource;
    let Some((_serial, gfx)) = gpu() else { return };

    // Orientation + exact copy: top red / bottom blue.
    let clip = ensure_clip(
        "split_red_over_blue",
        ClipSpec::SplitV {
            top: [255, 0, 0],
            bottom: [0, 0, 255],
            secs: 2.0,
        },
    );
    let src = open_ready(&gfx, path_str(&clip), json!({"paused": true}));
    let mut snap = SnapshotSource::new(&gfx, "src1", src.texture());
    let (t, st) = (
        src.texture().unwrap(),
        snap.texture().expect("snapshot texture"),
    );
    assert_eq!((st.w, st.h), (t.w, t.h));
    assert_rgb(
        read_rgba(&gfx, st, st.w / 2, st.h / 8),
        [255, 0, 0],
        3,
        "snapshot low y = image top",
    );
    assert_rgb(
        read_rgba(&gfx, st, st.w / 2, st.h * 7 / 8),
        [0, 0, 255],
        3,
        "snapshot high y = bottom",
    );
    for (x, y) in [
        (5, 5),
        (t.w / 2, t.h / 2 - 2),
        (t.w - 3, t.h - 3),
        (t.w / 3, t.h * 3 / 4),
    ] {
        assert_eq!(
            read_rgba(&gfx, t, x, y),
            read_rgba(&gfx, st, x, y),
            "pixel ({x},{y})"
        );
    }
    assert_eq!(snap.poll_events(), vec![SourceEvent::Ready]);
    assert_eq!(snap.read("of"), Some(PropValue::Str("src1".into())));
    assert_eq!(snap.read("kind"), Some(PropValue::Str("snapshot".into())));

    // Frozen while the source advances.
    let idx = ensure_clip("frame_index_120", ClipSpec::FrameIndex { frames: 120 });
    let mut src = open_ready(&gfx, path_str(&idx), json!({"paused": true}));
    let at_copy = read_rgba(&gfx, src.texture().unwrap(), 32, 32)[0];
    let snap = SnapshotSource::new(&gfx, "src2", src.texture());
    src.apply("paused", &PropValue::Bool(false)).unwrap();
    let wake = Some(src.wake_fd());
    pump(&gfx, &mut src, wake, Duration::from_millis(500), |_, _| {
        false
    });
    let now = read_rgba(&gfx, src.texture().unwrap(), 32, 32)[0];
    assert!(
        now >= at_copy + 8,
        "the source advanced ({at_copy} → {now})"
    );
    assert_eq!(
        read_rgba(&gfx, snap.texture().unwrap(), 32, 32)[0],
        at_copy,
        "the snapshot keeps the frame it copied"
    );
}

/// An fps cap (`fps_cap`, the backend's `VideoFpsCap`) never stalls a still image: mpv's `fps` filter emits a frame only once it knows how long it
/// lasts, and a still shown with `image-display-duration=inf` never tells it — the image stayed
/// `ready: false` with no texture. A still runs no `vf` whatever the cap; a video keeps it.
/// Cases: opened capped; the cap changed live on a shown image; a capped source switched
/// image → video → image by `path`; a still whose extension says video (`.dat` — mpv's image
/// flag corrects the guess after the load). Failure it catches: never Ready (events
/// `[AudioFlowing]`).
#[test]
fn fps_cap_never_stalls_an_image() {
    let Some((_serial, gfx)) = gpu() else { return };
    let green = ensure_clip("image_green", ClipSpec::Image { rgb: [0, 255, 0] });
    let red = ensure_clip("solid_red_2s", RED_2S);
    let vf = |src: &MpvSource| src.mpv_get_string("vf").unwrap_or_default();
    let centre_is = |gfx: &Gfx, src: &MpvSource, rgb: [u8; 3], what: &str| {
        let tex = src.texture().expect("texture after Ready");
        assert_rgb(read_rgba(gfx, tex, tex.w / 2, tex.h / 2), rgb, 3, what);
    };
    // Opened with the cap.
    let mut src = open_ready(&gfx, path_str(&green), json!({"fps_cap": 30.0}));
    centre_is(&gfx, &src, [0, 255, 0], "the capped image");
    assert_eq!(
        src.read("fps_cap"),
        Some(PropValue::F64(30.0)),
        "the prop keeps the cap"
    );
    assert_eq!(vf(&src), "", "no fps filter on a still");
    // Live on a shown image.
    src.apply("fps_cap", &PropValue::F64(24.0))
        .expect("live cap");
    settle(&gfx, &mut src);
    assert_eq!(vf(&src), "", "still none after a live cap change");
    assert_eq!(src.read("fps_cap"), Some(PropValue::F64(24.0)));
    // → a video: the cap applies.
    src.apply("path", &PropValue::Str(path_str(&red).into()))
        .expect("path → video");
    let wake = Some(src.wake_fd());
    let (evs, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(3), |e, _| {
        ready(e)
    });
    assert!(ok, "capped video never Ready; events: {evs:?}");
    settle(&gfx, &mut src);
    assert!(
        vf(&src).contains("fps"),
        "the video is capped: vf = {:?}",
        vf(&src)
    );
    centre_is(&gfx, &src, [255, 0, 0], "the capped video");
    // → an image again: no filter, Ready.
    src.apply("path", &PropValue::Str(path_str(&green).into()))
        .expect("path → image");
    let (evs, ok) = pump(&gfx, &mut src, wake, Duration::from_secs(3), |e, _| {
        ready(e)
    });
    assert!(
        ok,
        "image loaded into a capped source never Ready; events: {evs:?}"
    );
    centre_is(&gfx, &src, [0, 255, 0], "the image after the path change");
    assert_eq!(vf(&src), "");
    drop(src);
    // A still the extension calls a video: capped at the load, corrected by mpv's image flag.
    let dat = green.with_file_name("image_green_misnamed.dat");
    std::fs::copy(&green, &dat).expect("copy the png");
    let src = open_ready(&gfx, path_str(&dat), json!({"fps_cap": 30.0}));
    assert_eq!(src.kind(), "image", "mpv's flag corrected the guess");
    centre_is(&gfx, &src, [0, 255, 0], "the misnamed still");
}
