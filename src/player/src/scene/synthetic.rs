//! The synthetic test scene: `liascape-synthetic.json` in a scene folder makes
//! `liascape-scene-worker` render a known pattern instead of LWE — exact, repeatable checks of the
//! transport, timing, crashes and every switch combo without WE's proprietary assets. Only
//! honoured when the worker's environment has `LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES=1` (production
//! never sets it). The pattern maths live here so tests predict every checked pixel exactly.

use serde::{Deserialize, Serialize};

/// Side of the top-left frame marker block (image coordinates, top = texture row 0).
pub const MARKER: u32 = 64;
/// Side of the far-corner (bottom-right) gradient probe.
pub const PROBE: u32 = 16;
/// The rest of a `frame_index` frame.
pub const BACKGROUND: [u8; 3] = [32, 32, 32];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Pattern {
    /// Top-left [`MARKER`]² = [`marker_rgb`]`(seq)`, bottom-right [`PROBE`]² =
    /// [`grad_rgb`], the rest [`BACKGROUND`] (the spike's stale/torn detector).
    #[default]
    FrameIndex,
    /// `rgb` everywhere.
    Solid,
    /// Top half `rgb`, bottom half `rgb2` (the orientation pin).
    SplitTb,
    /// `rgb2` background with an `rgb` dot (radius 16 px) at the last `Pointer` position
    /// (sent in native pixels, drawn scaled to the ring), inverted while the left button is down.
    PointerDot,
    /// Grey level = [`input_level`] of the tick's visualiser `input` (its RMS, so
    /// silence is black and a full-scale sine ~180); declares `wants_audio_input`.
    InputLevel,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fail {
    /// `Start` fails as if `wp_project_load` returned NULL.
    Load,
    /// `Start` fails as if the scene's first render produced nothing (size ≤ 1).
    Build,
}

/// `liascape-synthetic.json`. Every field has a default.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyntheticSpec {
    pub pattern: Pattern,
    pub rgb: [u8; 3],
    pub rgb2: [u8; 3],
    /// The scene's native size (what `wp_project_get_width/height` would say).
    pub native: [u32; 2],
    /// Alpha the pattern is drawn with — the worker must force 1 (LWE's core leaves 0).
    pub alpha: f32,
    /// A per-pixel loop of this many iterations that never changes a pixel: GPU load
    /// (4000 ≈ 6 ms per 1080p frame on an RTX 3070 Ti, the spike's saturation point).
    pub gpu_work: u32,
    pub tone_hz: f64,
    pub tone_dbfs: f64,
    pub has_audio: bool,
    pub crash_after_ms: Option<u64>,
    pub hang_after_ms: Option<u64>,
    pub fail: Option<Fail>,
    /// The "load + build" takes this long (the worker's renderer thread sleeps, like a
    /// cold LWE build of up to 2.8 s) — the protocol must stay answered meanwhile.
    pub load_ms: u64,
    /// Corpus under load (test-only): `load_ms` is spent working — 5 ms on the CPU every 20 ms —
    /// instead of asleep, like a real load on a saturated CPU: slow, but its renderer thread
    /// keeps getting CPU time (the worker's `LoadGate` keeps covering such a load past its
    /// base timeout; a load asleep that long is a hang).
    pub load_busy: bool,
    /// Test-only: the first worker to create this file stalls in its load — asleep, its
    /// protocol answered (the `LoadGate`'s cover) — until it is killed; later ones load as usual.
    /// A stalled adopted spare and the fresh worker that replaces it.
    pub load_stall_once: Option<String>,
    /// Test-only: every `Frame` reports this GPU time instead of the measured one —
    /// drives the GPU budget deterministically without loading the GPU.
    pub report_gpu_ms: Option<f32>,
    /// Test-only: this long after its start the worker reports `ContextLost` as if
    /// its GL context had been lost (a GPU reset / `EGL_NV_robustness_video_memory_purge`),
    /// then renders nothing more — the compositor must treat it as a crash restart.
    pub context_lost_after_ms: Option<u64>,
    /// Test-only: `[after_ms, for_ms]` — from `after_ms` after its start, for `for_ms`, every
    /// frame goes out with a stand-in acquire fence (a pipe) that signals only when the window
    /// ends, as if the GPU finished nothing meanwhile (NVIDIA saving VRAM before a suspend,
    /// the GPU waking after one). The compositor latches nothing, soon holds every slot, and
    /// the worker starves — the false hang a suspend can cause, hermetically.
    pub gpu_stall: Option<[u64; 2]>,
    /// Test-only: the font stand-ins its `Ready` reports, as a real scene's text would after
    /// fontconfig matched other families (`scene::fonts::stand_ins`).
    pub fonts: Vec<super::fonts::StandIn>,
}

impl Default for SyntheticSpec {
    fn default() -> Self {
        SyntheticSpec {
            pattern: Pattern::FrameIndex,
            rgb: [255, 0, 0],
            rgb2: [0, 0, 255],
            native: [1920, 1080],
            alpha: 1.0,
            gpu_work: 0,
            tone_hz: 440.0,
            tone_dbfs: -20.0,
            has_audio: false,
            crash_after_ms: None,
            hang_after_ms: None,
            fail: None,
            load_ms: 0,
            load_busy: false,
            load_stall_once: None,
            report_gpu_ms: None,
            context_lost_after_ms: None,
            gpu_stall: None,
            fonts: Vec::new(),
        }
    }
}

/// The level an `input_level` scene draws for visualiser samples `v` (f32, either channel —
/// interleaved stereo is fine): their RMS, 1.0 = full scale (0 for none).
pub fn input_level(v: &[f32]) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let ms = v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32;
    ms.sqrt().min(1.0)
}

/// The RMS of visualiser samples `v` in dBFS (−96 floor): what the `workers` probe reports as
/// `input_dbfs`.
pub fn input_dbfs(v: &[f32]) -> f64 {
    let l = input_level(v) as f64;
    if l <= 1e-5 {
        -96.0
    } else {
        (20.0 * l.log10()).max(-96.0)
    }
}

/// The marker colour of frame `seq`: `(seq & 255, (seq >> 8) & 255, 0)`.
pub fn marker_rgb(seq: u64) -> [u8; 3] {
    [(seq & 255) as u8, ((seq >> 8) & 255) as u8, 0]
}

/// The probe pixel at probe-local `(x, y)` (0..[`PROBE`], y from the image top) of frame
/// `seq` — integer maths the shader reproduces bit-exactly.
pub fn grad_rgb(x: u32, y: u32, seq: u64) -> [u8; 3] {
    let n = (seq & 0xffff) as u32;
    [
        ((x * 16 + n) & 255) as u8,
        ((y * 16 + 2 * n) & 255) as u8,
        ((x + y + 3 * n) & 255) as u8,
    ]
}
