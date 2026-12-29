//! Frames decoded ahead of a loop's wrap at a fast `speed` (`docs/player/modules/looping.md` § The picture at a wrap
//! above 1×): how many.
//!
//! A pass list's wrap ([`super::passes`]) is ordinary playback for mpv's demuxer, not for its decoder: at each new
//! segment mpv drains it, flushes it and feeds it the next pass's head. No frame comes out meanwhile, and mpv's playback
//! core asks for a frame only when it needs one, so the picture holds for as long as that takes past the frame on
//! screen: nothing to see at 1×, one or more frames at 2–4×. mpv's own decoder queue (`vd-queue`) runs the decoder on a
//! thread of its own, [`Picture::frames`] ahead, and those frames play through the wrap.
//!
//! Only for software and copy decoding, whose queued frames are ordinary memory. Zero-copy, NVDEC is through a wrap in
//! time by itself (no refresh missed in any pass, `tests/api.rs` `bench_wrap_hold`), and there a queued frame is one of
//! the decoder's own surfaces: video memory, out of a pool that can run dry.

use serde_json::Value;

/// How much playback (wall time) the queued frames last: longer than a decoder takes to restart (the picture held
/// 13–45 ms at a wrap without them).
const RUNWAY_S: f64 = 0.06;
/// Fewer frames than this hide nothing.
const FRAMES_MIN: u32 = 3;
/// Frames queued at most.
const FRAMES_MAX: u32 = 48;
/// What one source's queued frames may take.
pub const BYTES_MAX: u64 = 128 << 20;

/// A video track as far as the frames decoded ahead need it.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Picture {
    /// Frames per second on average; 0 = unknown.
    pub fps: f64,
    /// One decoded frame, in bytes.
    pub frame_bytes: u64,
}

impl Picture {
    /// The picture of ffprobe's `stream`.
    pub fn of(stream: &Value) -> Picture {
        let n = |k: &str| stream[k].as_u64().unwrap_or(0);
        let text = |k: &str| stream[k].as_str().unwrap_or("");
        let fps = text("avg_frame_rate")
            .split_once('/')
            .and_then(|(a, b)| Some(a.parse::<f64>().ok()? / b.parse::<f64>().ok()?))
            .filter(|f| f.is_finite() && *f > 0.0)
            .unwrap_or(0.0);
        let pix = text("pix_fmt");
        let halves = if pix.contains("444") { 6 } else if pix.contains("422") { 4 } else { 3 };
        let deep = ["p10", "p12", "p010", "p012"].iter().any(|d| pix.contains(d));
        Picture { fps, frame_bytes: n("width") * n("height") * halves / 2 * if deep { 2 } else { 1 } }
    }

    /// The frames to keep decoded ahead at `speed`; 0 = none (1× and slower, whose frames last longer than a decoder's
    /// restart, or a picture too large for enough of them).
    pub fn frames(&self, speed: f64) -> u32 {
        if speed <= 1.0 {
            return 0;
        }
        let fps = if self.fps > 0.0 { self.fps } else { 60.0 };
        let want = ((fps * speed * RUNWAY_S).ceil() as u32).max(FRAMES_MIN);
        let room = u32::try_from(BYTES_MAX / self.frame_bytes.max(1)).unwrap_or(u32::MAX).min(FRAMES_MAX);
        if room < FRAMES_MIN { 0 } else { want.min(room) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn picture(w: u32, h: u32, pix: &str, rate: &str) -> Picture {
        Picture::of(&json!({"width": w, "height": h, "pix_fmt": pix, "avg_frame_rate": rate}))
    }

    #[test]
    fn nothing_is_decoded_ahead_at_1x_and_slower() {
        for speed in [0.25, 0.5, 1.0] {
            assert_eq!(picture(1920, 1080, "yuv420p", "120/1").frames(speed), 0, "{speed}×");
        }
    }

    #[test]
    fn the_queue_fits_its_memory() {
        for (w, h, pix) in [(1280, 720, "yuv420p"), (1920, 1080, "yuv444p"), (3840, 2160, "yuv420p10le")] {
            let p = picture(w, h, pix, "120/1");
            for speed in [1.1, 2.0, 4.0] {
                let n = p.frames(speed);
                assert!(n >= FRAMES_MIN && u64::from(n) * p.frame_bytes <= BYTES_MAX, "{w}x{h} {pix} {speed}×: {n}");
            }
        }
        assert_eq!(picture(15360, 8640, "yuv420p", "60/1").frames(2.0), 0, "not even three frames fit");
    }

    #[test]
    fn faster_and_smoother_clips_queue_more() {
        let p = |rate| picture(1920, 1080, "yuv420p", rate);
        assert_eq!(p("120/1").frames(2.0), 15);
        assert_eq!(p("120/1").frames(4.0), 29);
        assert_eq!(p("60/1").frames(2.0), 8);
        assert_eq!(p("30/1").frames(1.25), FRAMES_MIN);
        assert_eq!(p("0/0").frames(2.0), 8, "no known rate: as 60 fps");
    }
}
