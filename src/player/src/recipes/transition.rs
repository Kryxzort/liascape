//! The transition recipe (spec §4.3 "Transition A→B"; §10 Transitions — the three
//! `TransitionMethod`s and "audio follows the picture"). A state machine per request:
//!
//! ```text
//! start() ─▶ Scheduled ─▶ WaitingReady ─▶ WaitingStart ─▶ Running ─▶ Handoff ─▶ Done
//!            (B created     (B's Ready)     (align instant;  (effect     (layers→B, fx +
//!             paused, −96)                   snapshot ready)  animating)  A released)
//!   pre-Running: superseded / cancelled / B failed → B destroyed, A restored exactly
//!   Running:     a new start commits it (→ Handoff); cancel / B failed → snap back to A
//! ```
//!
//! It only ever issues graph `create`/`set`/`destroy` and `Animator::add` — nothing here
//! renders or talks to a live source (`SourceHost` and the compositor do that). See
//! `docs/player/modules/transitions.md` for the rules (methods' audio,
//! align, interrupt/cancel/failure, shared A) and `docs/player/invariants.md` #5/#6.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::anim::{AnimUnit, Animation, Animator, Curve, PropPath};
use crate::graph::{ApiError, Fit, Framing, Graph, NodeKind, PropValue};
use crate::log::{self, CorrId, Level};
use crate::onset::{Onsets, PendingOnset};
use crate::sources::SourceEvent;
use crate::units::{GainSlot, SILENT_DB, db_to_lin};

/// Every audio start/stop at a hold boundary (and every commit/snap-back ramp) takes this
/// long (invariant #4: ≤ 30 ms).
pub const ANTICLICK: Duration = Duration::from_millis(30);
/// B that hasn't produced its first frame by then fails the transition (never park)…
pub const READY_TIMEOUT: Duration = Duration::from_secs(10);
/// …unless B reports a load in progress (its observed `loading`: a scene whose worker is alive
/// inside LWE's load + build — `SceneSource::loading`): such a B is waited for up to this long.
/// A keeps playing meanwhile (its frames and gain untouched), so waiting costs nothing on screen;
/// failing would drop the switch. Measured (a corpus under load): a
/// heavy scene's build is one CPU-bound thread (3.5–4.9 s of CPU), 7 s to its first frame quiet,
/// 13 s with 24 busy threads + 3 scenes playing and 17–20 s with 48 — past a 10 s ready
/// timeout, so every such switch would fail. A load that really hangs is the worker's business: its `LoadGate` stops
/// covering it (no progress past `LIASCAPE_SCENE_LOAD_TIMEOUT_MS`, 30 s) and the heartbeat kills
/// it (a restart; past the budget `broken` → `Error`, which fails the transition at once). 50 s:
/// under the backend's own 60 s wait for a non-aligned switch (`WaitSwitch`), so the player's
/// verdict (`failed: … (still loading)`) is what the backend sees, never its timeout + cancel.
pub const LOADING_READY_TIMEOUT: Duration = Duration::from_secs(50);
/// The onset bound — one constant for every onset path (`crate::onset`).
pub use crate::onset::ONSET_TIMEOUT;
/// An `align: end` wait never outlasts A's remaining play time (at its
/// speed) by more than this — an A that errors mid-file, stalls, or has no known end falls
/// back to starting now (`transition.align_fallback`), so rotation never silently stops.
pub const ALIGN_SLACK: Duration = Duration::from_secs(10);
/// Requirement #2: the extra tail *after* a ramp-to-silence's own 30 ms before
/// the source is actually paused — gain pushes are async and mpv's own audio buffering
/// lags the graph value (dropout evidence: a ramp paused exactly at its nominal end
/// truncated its last ~6 ms in the audio actually output). 15 ms is comfortably ≥ 2× the
/// measured truncation while staying small against `ANTICLICK` itself; tuned against
/// `tests/onmachine/dropout.sh`'s onset/micro_gap checks, not derived from a single mpv
/// property (no generic "gain reply has landed in the audio domain" signal exists — the
/// recipe only ever sees `SourceEvent`s, never mpv's own request-latency bookkeeping).
pub const AUDIO_SETTLE_TAIL: Duration = Duration::from_millis(15);
/// Frame interval assumed until one is observed (the clips' 30 fps).
const DEFAULT_FRAME_S: f64 = 1.0 / 30.0;
/// How many of the lead A's frame changes its `align: end` estimate keeps (≈ 0.8 s at 30 fps):
/// enough that the minimum sits within a tick of the true end and a late tick drops out,
/// short enough that A's first ones age out. `now − time_pos` of a video playing straight
/// from its load moves while mpv's A/V clock settles (up to ~30 ms over the first second at
/// an `audio-delay` of exactly 0: `sources::mpv::AUDIO_DELAY_BIAS`), so a minimum over all
/// of A's samples would aim the handoff that much early.
/// Guards: `align_end_follows_a_picture_clock_that_settles_after_start`,
/// `tests/api.rs::align_end_hands_off_as_a_last_frame_ends`.
const END_WINDOW: usize = 24;
/// full-live `align: end` compression (`Transitions::follow_a_end`): a running effect is
/// finished early only when A's end moved more than this before the effect's end — the
/// end estimate's own refinements (≤ ½ frame) never retime anything.
const COMPRESS_MIN_GAIN: Duration = Duration::from_millis(10);
/// …and never to less than this much remaining effect (or what remains, if less): an A
/// whose end is already here holds its last frame ≤ this long rather than the picture
/// cutting — an imperceptible hold, against up to D before.
const COMPRESS_FLOOR: Duration = Duration::from_millis(100);

/// Which sides hold their frame during the effect (spec §10).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum Method {
    /// Both play; equal-power crossfade.
    #[default]
    FullLive,
    /// A holds (silent), B plays with its gain rising sin(x·π/2) over the effect.
    Reveal,
    /// A holds, B holds its first frame; silent through the effect; B starts at the end.
    Frozen,
}

/// When the effect runs relative to A.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    /// As soon as B is ready.
    #[default]
    Now,
    /// At A's end: full-live *ends* there, reveal/frozen/cut *start* there.
    End,
}

/// `TransitionReq::origin` of a client's `transition` verb.
pub const ORIGIN_API: &str = "api";

fn origin_api() -> String {
    ORIGIN_API.to_string()
}

/// One transition request (the command API's `transition` verb).
#[derive(Debug, Clone, Serialize, Deserialize, schemars::JsonSchema)]
pub struct TransitionReq {
    /// Output alias (`out:*`, `out:DP-1`, …).
    pub outputs: String,
    /// B's `Source` create props, incl. `path` (or `kind: "color"` + `color`).
    pub to: Map<String, Value>,
    /// A catalogue effect id; `None` = a cut (30 ms ramp down A, swap, 30 ms ramp up B).
    #[serde(default)]
    pub effect_id: Option<String>,
    #[serde(default)]
    pub params: Map<String, Value>,
    #[serde(default)]
    pub duration_ms: u32,
    #[serde(default)]
    pub method: Method,
    #[serde(default)]
    pub align: Align,
    /// The layout B comes with: connector → its rectangle, as `outputs.span`'s, set in the frame B
    /// starts to show (the effect's first, a cut's swap); A keeps the one it had until the effect
    /// ends. Outputs outside `outputs` may be named: theirs is set in the same frame.
    #[serde(default)]
    #[schemars(with = "Option<BTreeMap<String, Option<[f64; 6]>>>")]
    pub spans: Option<Map<String, Value>>,
    /// The `fit` B comes with, for the main layers of `outputs`, in the same way.
    #[serde(default)]
    pub fit: Option<Fit>,
    /// Who asked: `"api"` — a client's `transition` (the verb always sets it) — or
    /// `"program:<id>"`, a program's switch. Reported in `transition.scheduled`.
    #[serde(default = "origin_api")]
    #[schemars(skip)]
    pub origin: String,
}

/// Where a transition is in its life (module doc diagram).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Scheduled,
    WaitingReady,
    WaitingStart,
    Running,
    Handoff,
    Done,
}

impl Phase {
    /// Before the effect runs (A still shows; a cancel restores A exactly).
    pub fn pre_running(self) -> bool {
        matches!(
            self,
            Phase::Scheduled | Phase::WaitingReady | Phase::WaitingStart
        )
    }
}

/// A source's identity + playback position at some instant: what the dropout
/// detector (`probe::dropout`) needs to decode the matching stretch of the file
/// and weight it by the recorded gain schedule. `position` is the observed `time_pos`
/// (seconds); `path` is the graph `path` — both read straight off the graph, never a
/// synchronous mpv call. Also carries `speed`, `loop_` (wire name
/// `"loop"`) and `duration`, so the dropout detector can map window time to FILE time at
/// this source's own speed and wrap a looping decode at this `duration` instead of
/// treating every window-crossing-EOF as silence.
#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema)]
pub struct AudioSourceSnapshot {
    pub id: String,
    pub path: String,
    pub position: f64,
    pub speed: f64,
    #[serde(rename = "loop")]
    pub loop_: bool,
    pub duration: Option<f64>,
}

/// One outbox entry: written to the event log too, forwarded to API subscribers by
/// the runtime. Serializes flat: `{"corr", "at_ms", "event": "transition.…", …fields}`.
#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema)]
pub struct TransitionEvent {
    pub corr: CorrId,
    /// The player clock when it happened.
    pub at_ms: f64,
    #[serde(flatten)]
    pub kind: TransitionEventKind,
}

#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema)]
#[serde(tag = "event")]
pub enum TransitionEventKind {
    #[serde(rename = "transition.scheduled")]
    Scheduled {
        outputs: Vec<String>,
        /// B's source node id.
        to: String,
        path: String,
        method: Method,
        align: Align,
        effect_id: Option<String>,
        duration_ms: u32,
        /// [`TransitionReq::origin`].
        origin: String,
        /// Requested in a user pause: the effect plays on the still frames
        /// ([`Transitions::plays_on_still_frames`]).
        still: bool,
    },
    #[serde(rename = "transition.started")]
    Started {
        method: Method,
        effect_id: Option<String>,
        /// The effect's own start instant (= `at_ms`, except `align: end` full-live may
        /// start up to one tick in the past so `progress` reaches 1 exactly at A's end).
        start_ms: f64,
        /// For the dropout detector: every distinct outgoing A (one per
        /// `Side`, in request order — not shared/held distinction, the recipe's own A id
        /// regardless of whether a snapshot is fronting it), each with its graph `path`
        /// and observed `time_pos` (seconds) at this instant.
        a: Vec<AudioSourceSnapshot>,
        /// B, the same shape.
        b: AudioSourceSnapshot,
    },
    /// B is the layers' content now; A's removal is scheduled. `committed`: cut short by
    /// a newer request (invariant #6) rather than reaching its end.
    #[serde(rename = "transition.handoff")]
    Handoff {
        to: String,
        from: Vec<String>,
        committed: bool,
    },
    #[serde(rename = "transition.done")]
    Done { to: String },
    #[serde(rename = "transition.cancelled")]
    Cancelled { reason: String },
    #[serde(rename = "transition.failed")]
    Failed { path: String, reason: String },
}

impl TransitionEventKind {
    pub fn name(&self) -> &'static str {
        match self {
            TransitionEventKind::Scheduled { .. } => "transition.scheduled",
            TransitionEventKind::Started { .. } => "transition.started",
            TransitionEventKind::Handoff { .. } => "transition.handoff",
            TransitionEventKind::Done { .. } => "transition.done",
            TransitionEventKind::Cancelled { .. } => "transition.cancelled",
            TransitionEventKind::Failed { .. } => "transition.failed",
        }
    }
}

/// A live transition, for `state`/probes/tests.
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
pub struct TransitionStatus {
    pub corr: CorrId,
    pub phase: Phase,
    pub method: Method,
    /// `end`: waits for A's end — before Running, A is what shows (the snapshot saves A).
    pub align: Align,
    pub outputs: Vec<String>,
    /// B.
    pub to: String,
    /// The outgoing sources (one per distinct A).
    pub from: Vec<String>,
    /// Sources this transition keeps paused on purpose: a pending B, held A's, a frozen
    /// B, snapshots, and its graves (released A's / ramped-out B's not destroyed yet).
    pub held: Vec<String>,
    /// Requested in a user pause: plays on the still frames.
    pub still: bool,
    /// What of the layout B comes with isn't set yet (the snapshot saves it with a B).
    #[serde(skip)]
    pub to_come: LayoutToCome,
    /// The A's whose `loop` it turned off to wait for their end (the snapshot saves them looping).
    #[serde(skip)]
    pub unlooped: Vec<String>,
}

/// [`TransitionStatus::to_come`].
#[derive(Debug, Clone, Default)]
pub struct LayoutToCome {
    /// `out:<c>` → its `span`.
    pub spans: BTreeMap<String, PropValue>,
    /// The `fit` of the transition's own outputs.
    pub fit: Option<Fit>,
}

/// What the recipe changed on a source, for exact restoration (cancel/failure, or the
/// source turning out to be shown elsewhere). Only the first change of each is
/// recorded, and a gain is recorded as the *target* of whatever animation was moving it
/// then, never a mid-ramp value.
#[derive(Debug, Default)]
struct Orig {
    looped: Option<bool>,
    paused: Option<bool>,
    gains: Vec<(&'static str, f64)>,
}

/// One distinct outgoing source and the requested layers that show it.
#[derive(Debug)]
struct Side {
    /// `None`: those layers showed nothing.
    a: Option<String>,
    layers: Vec<String>,
    /// Still shown by a layer outside the request: never paused, ramped, loop-changed or
    /// destroyed by this transition (its audio follows its picture elsewhere).
    shared: bool,
    /// reveal/frozen: the `snapshot` source holding A's picture (A itself, when not
    /// shared, is ramped silent and paused behind it).
    held: Option<String>,
    fx: Option<String>,
    orig: Orig,
}

/// The layout a transition brings (`TransitionReq::spans`, `fit`). Guards: `tests/api.rs`
/// `a_transition_brings_its_layout`, `a_transition_brings_its_fit`,
/// `a_failed_transition_keeps_the_layout`,
/// `an_interrupted_transitions_layout_is_the_next_ones_old_one`,
/// `an_aligned_transitions_layout_waits_for_its_start`,
/// `a_transitions_layout_reaches_outputs_that_come_and_go`.
///
/// A part belongs to the picture it was said for, and the newest word on an output holds:
/// [`Transitions::respan`], [`Transitions::outdate`].
#[derive(Debug, Default)]
struct Layout {
    /// `out:<c>` → its `span`, those not set yet.
    spans: BTreeMap<String, PropValue>,
    /// Those of them `outputs.span` said while B waited: they hold if B never shows, or goes again.
    said: BTreeMap<String, PropValue>,
    /// Parts of outputs that left the switch before B showed: B's there again if they come back.
    left: BTreeMap<String, PropValue>,
    fit: Option<Fit>,
    /// B has started to show: the layout is set, but for the outputs that weren't there.
    begun: bool,
    /// The transition's outputs it changed → how A lies on them ([`Transitions::framings`]).
    old: BTreeMap<String, Framing>,
    /// What it set: the path, the value before, the one set.
    undo: Vec<(PropPath, PropValue, PropValue)>,
}

impl Layout {
    fn put(&mut self, g: &mut Graph, corr: &CorrId, id: &str, prop: &str, v: PropValue) {
        let at = path(id, prop);
        let Ok(before) = g.get(&at) else {
            return;
        };
        if before != v {
            gset(g, corr, id, prop, v.clone());
            self.undo.push((at, before, v));
        }
    }

    /// B has still to show, and in another part of some output than the picture there now.
    fn moves(&self, g: &Graph) -> bool {
        !self.begun
            && self
                .spans
                .iter()
                .any(|(o, v)| g.get(&path(o, "span")).is_ok_and(|now| now != *v))
    }

    /// Something newer said which part `out` has: nothing left to set or to put back there.
    fn forget(&mut self, out: &str) {
        self.spans.remove(out);
        self.said.remove(out);
        self.left.remove(out);
        self.undo.retain(|(at, ..)| at.0.strip_suffix(".span") != Some(out));
    }
}

struct Tr {
    corr: CorrId,
    /// Requested after every one with a lower number.
    seq: u64,
    /// Requested in a user pause with `align: now`: its effect plays on the still frames
    /// while every source stays paused ([`Transitions::plays_on_still_frames`]).
    still: bool,
    method: Method,
    align: Align,
    effect_id: Option<String>,
    /// The effect asked for, when there was no A to use it on (`effect_id` is a cut then): an A
    /// that shows before B is ready brings it back ([`Transitions::adopt_a`]).
    asked: Option<String>,
    params: Map<String, Value>,
    dur: Duration,
    outputs: Vec<String>,
    b: String,
    b_path: String,
    layout: Layout,
    sides: Vec<Side>,
    /// The side whose A drives `align: end` (first requested output's).
    lead: Option<usize>,
    phase: Phase,
    created: Duration,
    t0: Duration,
    /// reveal/frozen: when the held A's are paused (after their anti-click ramp).
    pause_at: Option<Duration>,
    /// cut: when the picture swaps.
    swap_at: Option<Duration>,
    /// Handoff → Done once this has passed (and A's grave is empty).
    settle_until: Duration,
    /// When the gain animations begun at t0 end (≥ t0 + 30 ms whatever the duration).
    gain_end: Duration,
    /// When the effect's picture ends (handoff): t0 + D, earlier once compressed.
    end_at: Duration,
    /// full-live `align: end`: how long A was meant to hold its last frame at the effect's
    /// end when it started (s) — 0 on schedule; > 0 when A was already shorter than D (or B
    /// late) at the first evaluation. Only a later *move* of A's end compresses the effect.
    end_hold: Option<f64>,
    /// The effect was compressed (a pending B onset then ramps within the new end).
    compressed: bool,
    // `align: end` tracking of the lead A.
    /// Earliest estimate of A's iteration end (player-clock seconds): the minimum of
    /// `end_window`. Every observation `now + (duration − time_pos)/speed` is ≥ the true end
    /// while A's frames keep their pace (time_pos lags), so the minimum is the tightest.
    end_est: Option<f64>,
    /// The estimate taken as each of A's last [`END_WINDOW`] frames appeared (see there).
    end_window: VecDeque<f64>,
    /// A's frame interval in media seconds (smallest positive `time_pos` step seen).
    frame_dt: Option<f64>,
    last_tp: Option<f64>,
    last_speed: Option<f64>,
    /// Looping A: when `time_pos` last dropped back (player-clock s). mpv already counts
    /// the next iteration while the LAST frame is still on screen, so the visible
    /// boundary is one frame after this (measured 33.9–34.3 ms at 30 fps).
    drop_at: Option<f64>,
    /// `time_pos` dropped in this very iteration (the last frame is on screen now).
    dropped_now: bool,
    /// Looping A, full-live: the boundary chosen for the effect to end on. While the effect runs,
    /// where that boundary is at A's speed now (`follow_a_end`; `None`: it wasn't aimed at one).
    target_end: Option<f64>,
    /// Looping A, reveal/frozen/cut: the boundary to start at (last frame copied).
    boundary: Option<f64>,
    skip_iteration: bool,
    /// A's speed changed since `start_instant` last chose a boundary from the estimate.
    respeed: bool,
    evaluated: bool,
    /// reveal/frozen: the snapshots have been created (they're waited on until ready).
    copies_made: bool,
    /// B's onset ramp, held until real audio confirms (or times out).
    /// `None` once started, or never needed (a cut never goes through this path).
    onset: Option<PendingOnset>,
    /// When an `align: end` wait gives up on A's end and starts anyway (player clock;
    /// `None` = not computed yet / recompute — after a speed change or a new lead).
    align_deadline: Option<Duration>,
    /// A's `extra_passes` at the last sample: a loop turned off less than `sources::mpv`
    /// `QUEUED_AHEAD` before a pass's end ends that many whole passes later (their sound is
    /// already queued), so A's end moves out when the count goes up.
    last_extra: Option<i64>,
    /// The `time_pos` a counted pass began at (its early 0, `sources::mpv` `Passes::shown`), while
    /// A still reads it: the pass before's last frame still shows, so no end sample is taken.
    held_tp: Option<f64>,
    /// B reported `loading` past `READY_TIMEOUT` and is being waited for
    /// (`transition.waiting_load` logged once).
    waited_load: bool,
}

impl Tr {
    fn lead_a(&self) -> Option<&str> {
        self.lead.and_then(|i| self.sides[i].a.as_deref())
    }
}

/// A source waiting to be destroyed once its ramp to silence is over. `orig` is what the
/// recipe changed on it: if a layer shows it again before then, it's restored.
struct Grave {
    id: String,
    at: Duration,
    corr: CorrId,
    outputs: Vec<String>,
    orig: Orig,
}

enum Outcome {
    /// A newer request took over; it proceeds from A as it is now (no rewind).
    Superseded,
    /// Cancelled; A stays current.
    Cancelled,
    Failed(String),
}

/// Every in-flight transition, the graveyard, and the event outbox.
#[derive(Default)]
pub struct Transitions {
    active: Vec<Tr>,
    graves: Vec<Grave>,
    /// Sources currently holding their end (`Ended` seen, not re-armed) → time_pos then,
    /// and the instant it came (the dropout probe's A snapshot, `begin_running`).
    ended: BTreeMap<String, (f64, Duration)>,
    /// The `ended` entries the low-VRAM hold gave ([`Transitions::note_ended`]), not a real end.
    held_ended: BTreeSet<String>,
    outbox: Vec<TransitionEvent>,
    /// The last [`Tr::seq`] given out.
    last_seq: u64,
    /// `span`s for the runtime to set ([`Transitions::take_due_spans`]).
    due_spans: Vec<(String, PropValue)>,
    prev_now: Duration,
    /// `restore_a`'s un-pause-then-ramp-in onsets (a snap-back, a
    /// cancelled/failed/superseded switch, a grave shown again) — held until the restored
    /// A's audio flows, like every other onset.
    restore_onsets: Onsets,
}

fn path(id: &str, prop: &str) -> PropPath {
    PropPath(format!("{id}.{prop}"))
}

fn get_str(g: &Graph, id: &str, prop: &str) -> String {
    match g.get(&path(id, prop)) {
        Ok(PropValue::Str(s)) => s,
        _ => String::new(),
    }
}

fn get_f64(g: &Graph, id: &str, prop: &str) -> Option<f64> {
    match g.get(&path(id, prop)) {
        Ok(PropValue::F64(f)) => Some(f),
        Ok(PropValue::I64(i)) => Some(i as f64),
        _ => None,
    }
}

fn get_bool(g: &Graph, id: &str, prop: &str) -> bool {
    matches!(g.get(&path(id, prop)), Ok(PropValue::Bool(true)))
}

fn is_source(g: &Graph, id: &str) -> bool {
    g.kind_of(id) == Some(NodeKind::Source)
}

/// `id`'s path + observed `time_pos` right now, for the dropout detector's gain
/// schedule — falls back to the (writable) `position` target, then `0.0`, so a source
/// that hasn't produced its first frame yet (B, just created) still gets a sane start
/// point instead of `None` collapsing to a silent gap in the recorded schedule. Also
/// reads `speed`/`loop`/`duration` off the graph at this same
/// instant. `pub(crate)` so `Runtime::retire` (its plain-retire dropout window) can
/// reuse the exact same snapshot shape without duplicating it.
pub(crate) fn snapshot_source(g: &Graph, id: &str) -> AudioSourceSnapshot {
    AudioSourceSnapshot {
        id: id.to_string(),
        path: get_str(g, id, "path"),
        position: get_f64(g, id, "time_pos")
            .or_else(|| get_f64(g, id, "position"))
            .unwrap_or(0.0),
        speed: get_f64(g, id, "speed").unwrap_or(1.0),
        loop_: get_bool(g, id, "loop"),
        duration: get_f64(g, id, "duration").filter(|d| *d > 0.0),
    }
}

fn gain_db(g: &Graph, id: &str, slot: &str) -> f64 {
    get_f64(g, id, &format!("gain.{slot}")).unwrap_or(0.0)
}

/// A picture that never changes: an image, a colour or a snapshot — by kind (mirrored
/// from the live source). A video is never a still, even before its duration is known.
fn is_still(g: &Graph, id: &str) -> bool {
    matches!(
        get_str(g, id, "kind").as_str(),
        "image" | "color" | "snapshot"
    )
}

/// A source that never reaches an end — a still, or a scene (a scene has
/// no duration and never emits `Ended`; its `loop` is stored, inert). `align: end` on such
/// a lead A is `Now`, and End leaves its loop alone. Unlike a still, a scene's picture
/// changes: reveal/frozen still hold it by a snapshot (`changing_sides` uses `is_still`).
pub(crate) fn never_ends(g: &Graph, id: &str) -> bool {
    is_still(g, id) || get_str(g, id, "kind") == "scene"
}

fn secs(d: Duration) -> f64 {
    d.as_secs_f64()
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// Set one property, logging (never panicking on) a failure — e.g. a layer whose output
/// was unplugged mid-transition.
fn gset(g: &mut Graph, corr: &CorrId, id: &str, prop: &str, v: PropValue) {
    if let Err(e) = g.set(&path(id, prop), v) {
        log::event(
            "transition",
            Level::Warn,
            "transition.graph_error",
            Some(corr.clone()),
            json!({ "path": format!("{id}.{prop}"), "error": e.to_string() }),
        );
    }
}

/// Animate `id.gain.<slot>` in linear amplitude (`AnimUnit::GainLinear` → emits dB).
#[allow(clippy::too_many_arguments)]
fn anim_gain(
    anim: &mut Animator,
    corr: &CorrId,
    id: &str,
    slot: &str,
    from: f64,
    to: f64,
    start: Duration,
    dur: Duration,
    curve: Curve,
) {
    anim.add(Animation {
        target: path(id, &format!("gain.{slot}")),
        from,
        to,
        start,
        duration: dur,
        curve,
        unit: AnimUnit::GainLinear,
        corr: Some(corr.clone()),
    });
}

/// Ramp a gain slot from its current value to `to_db` (linear amplitude). Always added,
/// so it supersedes whatever was animating that slot.
#[allow(clippy::too_many_arguments)]
fn ramp_slot(
    g: &Graph,
    anim: &mut Animator,
    corr: &CorrId,
    id: &str,
    slot: &str,
    to_db: f64,
    start: Duration,
    dur: Duration,
) {
    let from = db_to_lin(gain_db(g, id, slot));
    anim_gain(
        anim,
        corr,
        id,
        slot,
        from,
        db_to_lin(to_db),
        start,
        dur,
        Curve::Linear,
    );
}

/// Actually start a held onset ramp — called once [`SourceEvent::AudioFlowing`]
/// confirms real audio, or [`ONSET_TIMEOUT`] passes. Bumps `settle_until` so a Handoff's
/// `transition.done` can't fire before this ramp (started here, possibly well after the
/// nominal effect end) actually finishes.
fn start_onset(tr: &mut Tr, anim: &mut Animator, now: Duration, reason: &str) {
    let Some(mut onset) = tr.onset.take() else {
        return;
    };
    if tr.compressed && tr.phase == Phase::Running {
        // the effect was compressed to A's new end (`follow_a_end`): ramp in by then
        onset.dur = onset
            .dur
            .min(tr.gain_end.saturating_sub(now))
            .max(ANTICLICK);
    }
    let dur = onset.dur;
    onset.start(anim, now, reason);
    tr.settle_until = tr.settle_until.max(now + dur);
}

/// Does `id` have real audio worth holding an onset ramp for? Only a live `video`
/// source (not `no_audio`, and not confirmed to have no actual audio track —
/// `has_audio`, defaulting `true` until a real source observes otherwise) ever reports
/// [`SourceEvent::AudioFlowing`] — `MpvSource::apply` fires it immediately for everything
/// else (stepped mode, no audio track, no audio stream in the file at all), and a
/// `color`/`image`/`snapshot` source (no `MpvSource` behind it at all) never fires it in
/// the first place. Checking here too (never scheduling a [`PendingOnset`] for one) avoids
/// relying on a 150 ms [`ONSET_TIMEOUT`] for the completely ordinary case of a plain cut-
/// like fade onto a colour/image B, **or onto a video that simply has no audio stream**
/// (before this check, every such B waited the full timeout and logged a warning,
/// every time) — ramp it in at once instead.
fn b_has_audio(g: &Graph, id: &str) -> bool {
    crate::onset::has_audio(g, id)
}

/// Can A be heard right now ([`crate::onset::audible`])? Only then does a cut ramp it out
/// before the swap: the anticlick ramp exists so a sounding stream doesn't click. A source
/// with no sound at all (no audio track, `no_audio`, a scene without sound objects, an
/// image or colour), a paused one, or one already at the −96 dB floor (muted, volume 0,
/// auto-muted, held by the player pause's gate) goes at once, so a cut shows B at t0
/// rather than 30 ms later for nothing. An A whose track isn't known yet reads as audio
/// (`has_audio` defaults `true`), so it keeps its ramp. `effectively_paused` is `false`
/// here because the player-level pause reaches A as its `pause` gain slot, which the floor
/// check already sees. Guards: the unit `cut_from_a_soundless_a_swaps_at_once` and
/// `tests/transition.rs::cut_from_a_soundless_a_swaps_at_once`.
fn a_audible(g: &Graph, a: &str) -> bool {
    crate::onset::audible(g, a, false)
}

/// The user paused the player (`player.paused`; a rule's hold is the runtime's, not the graph's).
fn user_paused(g: &Graph) -> bool {
    get_bool(g, "player", "paused")
}

/// Un-pause `id` and either hold its onset ramp (real audio) or start it at once (no
/// audio to wait for) — the one seam every B-onset call site (full-live/reveal at
/// `begin_running`, frozen at `handoff`, a `frozen` commit interrupt) goes through.
#[allow(clippy::too_many_arguments)]
fn schedule_onset(
    tr: &mut Tr,
    g: &Graph,
    anim: &mut Animator,
    id: String,
    slot: &'static str,
    from: f64,
    to: f64,
    dur: Duration,
    curve: Curve,
    now: Duration,
) {
    // In a user pause B can't flow: the ramp lands at once and the pause gate holds B silent
    // until the resume, which waits for B's audio itself (`Runtime`'s `PauseGate`).
    if b_has_audio(g, &id) && !user_paused(g) {
        crate::onset::held(&id, slot, Some(tr.corr.clone()));
        tr.onset = Some(PendingOnset {
            id,
            slot,
            from,
            to,
            dur,
            curve,
            requested: now,
            corr: Some(tr.corr.clone()),
        });
    } else {
        anim_gain(anim, &tr.corr, &id, slot, from, to, now, dur, curve);
    }
}

/// Destroy a node and drop every animation the recipe may have on it.
fn destroy_node(g: &mut Graph, anim: &mut Animator, id: &str) {
    for slot in GainSlot::ALL {
        anim.cancel_target(&path(id, &format!("gain.{}", slot.as_str())));
    }
    anim.cancel_target(&path(id, "progress"));
    let _ = g.destroy(id);
}

/// Is `id` shown by any layer (directly, or as either side of the layer's effect),
/// skipping the layers in `except`?
fn shown_outside(g: &Graph, id: &str, except: &[String]) -> bool {
    g.ids_of(NodeKind::Layer).iter().any(|l| {
        if except.contains(l) {
            return false;
        }
        let c = get_str(g, l, "content");
        c == id
            || (g.kind_of(&c) == Some(NodeKind::Effect)
                && (get_str(g, &c, "from") == id || get_str(g, &c, "to") == id))
    })
}

fn api_err(code: &'static str, message: String) -> ApiError {
    ApiError {
        code,
        message,
        hint: "see docs/player/modules/transitions.md; `liascape-player ctl state` \
               shows the live graph"
            .to_string(),
    }
}

fn resolve_outputs(g: &Graph, alias: &str) -> Result<Vec<String>, ApiError> {
    let mut ids = g.resolve(alias);
    if ids.is_empty() {
        return Err(api_err(
            "no_such_node",
            format!("outputs {alias:?} resolves to no output"),
        ));
    }
    if let Some(bad) = ids
        .iter()
        .find(|id| g.kind_of(id) != Some(NodeKind::Output))
    {
        return Err(api_err(
            "unsupported",
            format!("outputs {alias:?} resolves to {bad:?}, which is not an output"),
        ));
    }
    // an output out of use (`enabled false`) shows nothing and joins no transition
    ids.retain(|id| {
        !matches!(
            g.get(&PropPath(format!("{id}.enabled"))),
            Ok(PropValue::Bool(false))
        )
    });
    if ids.is_empty() {
        return Err(ApiError {
            code: "unsupported",
            message: format!("outputs {alias:?} names only outputs out of use (enabled false)"),
            hint:
                "`liascape-player ctl state` lists each output's `enabled`; set it true to use one"
                    .to_string(),
        });
    }
    ids.sort();
    ids.dedup();
    Ok(ids)
}

fn main_layer(output: &str) -> String {
    format!("lay:{}:main", output.strip_prefix("out:").unwrap_or(output))
}

/// One side per distinct A on the requested outputs.
fn build_sides(g: &Graph, outputs: &[String]) -> Vec<Side> {
    let layers: Vec<String> = outputs
        .iter()
        .map(|o| main_layer(o))
        .filter(|l| g.kind_of(l).is_some())
        .collect();
    let mut sides: Vec<Side> = Vec::new();
    for l in &layers {
        let connector = l
            .strip_prefix("lay:")
            .and_then(|s| s.strip_suffix(":main"))
            .unwrap_or("");
        let a = g.resolve(&format!("cur:{connector}")).into_iter().next();
        match sides.iter_mut().find(|s| s.a == a) {
            Some(s) => s.layers.push(l.clone()),
            None => sides.push(Side {
                a,
                layers: vec![l.clone()],
                shared: false,
                held: None,
                fx: None,
                orig: Orig::default(),
            }),
        }
    }
    for s in &mut sides {
        s.shared = s.a.as_deref().is_some_and(|a| shown_outside(g, a, &layers));
    }
    sides
}

/// Record `a.gain.<slot>` in `orig` (first change only): the target of the animation
/// *still moving* it, if one is live, else its current value. `live_target_of`
/// (not `target_of`) is deliberate: a *finished* animation's held target must
/// never win over a later direct `set` on the same path — that `set` is the newer truth.
fn note_gain(orig: &mut Orig, g: &Graph, anim: &Animator, a: &str, slot: &'static str) {
    if !orig.gains.iter().any(|(s, _)| *s == slot) {
        let v = anim
            .live_target_of(&path(a, &format!("gain.{slot}")))
            .unwrap_or_else(|| gain_db(g, a, slot));
        orig.gains.push((slot, v));
    }
}

impl Transitions {
    pub fn new() -> Transitions {
        Transitions::default()
    }

    /// Accept a request: validate it, create B (paused at its start, `gain.xfade` = −96,
    /// shared by every requested output), resolve any in-flight transition on an
    /// overlapping output (pre-Running → superseded, A restored; Running →
    /// committed, B becomes the new A), and capture A per output. Nothing visible changes
    /// until B is ready.
    pub fn start(
        &mut self,
        req: TransitionReq,
        g: &mut Graph,
        anim: &mut Animator,
        now: Duration,
    ) -> Result<CorrId, ApiError> {
        let outputs = resolve_outputs(g, &req.outputs)?;
        if req.effect_id.as_deref() == Some("") {
            return Err(api_err(
                "out_of_range",
                "effect_id must be a catalogue id, or null for a cut".to_string(),
            ));
        }
        let mut layout = Layout {
            spans: crate::graph::typed_spans(req.spans.as_ref().unwrap_or(&Map::new()))?,
            fit: req.fit,
            ..Layout::default()
        };
        let kind = req.to.get("kind").and_then(Value::as_str).unwrap_or("");
        let b_path = req
            .to
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        if kind == "snapshot" {
            return Err(api_err(
                "unsupported",
                "a transition's target can't be a snapshot source".to_string(),
            ));
        }
        if kind != "color" && b_path.is_empty() {
            return Err(api_err(
                "out_of_range",
                "to.path must name a file (or set to.kind = \"color\")".to_string(),
            ));
        }
        let mut props = req.to.clone();
        props.insert("paused".into(), json!(true));
        props.insert("gain.xfade".into(), json!(SILENT_DB));
        let b = g.create(NodeKind::Source, None, props)?;
        let corr = log::new_corr("tr");

        // Never park, never stack (invariant #6).
        let mut i = 0;
        while i < self.active.len() {
            let overlaps = self.active[i].outputs.iter().any(|o| outputs.contains(o));
            let phase = self.active[i].phase;
            if overlaps && phase.pre_running() {
                let mut tr = self.active.remove(i);
                // The same outputs' next picture with no word on its layout (a program's `next`
                // while its Play still loads) comes in the one that was to be. Guard:
                // `a_switch_that_brings_no_layout_takes_over_the_superseded_ones`. Not a part that a
                // switch requested in between says too: as the newest word it would come back over
                // that one's, and stay. Guard: `a_takeover_leaves_out_overruled_parts`.
                if req.spans.is_none()
                    && req.fit.is_none()
                    && tr.outputs.iter().all(|o| outputs.contains(o))
                {
                    let mut l = std::mem::take(&mut tr.layout);
                    let overruled = |o: &String| {
                        self.active
                            .iter()
                            .any(|t| t.seq > tr.seq && t.layout.spans.contains_key(o))
                    };
                    // the fit was for those parts
                    if outputs.iter().any(|o| l.spans.contains_key(o) && overruled(o)) {
                        l.fit = None;
                    }
                    l.spans.retain(|o, _| !overruled(o));
                    l.said.retain(|o, _| l.spans.contains_key(o));
                    layout.spans.extend(l.spans);
                    layout.said.extend(l.said);
                    layout.fit = l.fit.or(layout.fit);
                }
                self.abort(&mut tr, g, anim, now, Outcome::Superseded);
            } else if overlaps && phase == Phase::Running {
                let mut tr = self.active.remove(i);
                self.commit(&mut tr, g, anim, now);
                self.active.insert(i, tr);
                i += 1;
            } else {
                i += 1;
            }
        }

        // what this one brings is newer
        self.due_spans.retain(|(o, _)| !layout.spans.contains_key(o));
        self.last_seq += 1;

        let sides = build_sides(g, &outputs);
        let lead = sides.iter().position(|s| s.a.is_some());
        // From nothing there is nothing to transition from: whatever effect was asked for, B just
        // appears (a cut). `sides` is what's left after the supersede above, so a request that
        // replaced a still-opening first one is from nothing too; an A on any output keeps the effect.
        let asked = req.effect_id;
        let effect_id = if lead.is_some() { asked.clone() } else { None };
        // An `align: end` request made in a pause waits for A's end, which the pause holds
        // back: it stays frozen with the player clock.
        let still = user_paused(g) && req.align == Align::Now;
        let mut tr = Tr {
            corr: corr.clone(),
            seq: self.last_seq,
            still,
            method: req.method,
            align: req.align,
            effect_id: effect_id.clone(),
            asked,
            params: req.params.clone(),
            dur: Duration::from_millis(req.duration_ms as u64),
            outputs: outputs.clone(),
            b: b.clone(),
            b_path: b_path.clone(),
            layout,
            sides,
            lead,
            phase: Phase::Scheduled,
            created: now,
            t0: now,
            pause_at: None,
            swap_at: None,
            settle_until: now,
            gain_end: now,
            end_at: now,
            end_hold: None,
            compressed: false,
            end_est: None,
            end_window: VecDeque::new(),
            frame_dt: None,
            last_tp: None,
            last_speed: None,
            drop_at: None,
            dropped_now: false,
            target_end: None,
            boundary: None,
            skip_iteration: false,
            respeed: false,
            evaluated: false,
            copies_made: false,
            onset: None,
            align_deadline: None,
            last_extra: None,
            held_tp: None,
            waited_load: false,
        };
        // align: end — A's current iteration is its last (unless shared, or it never
        // ends: a still or a scene).
        if req.align == Align::End
            && let Some(li) = lead
        {
            let side = &mut tr.sides[li];
            if let Some(a) = side.a.clone()
                && !side.shared
                && !never_ends(g, &a)
                && get_bool(g, &a, "loop")
            {
                side.orig.looped = Some(true);
                gset(g, &corr, &a, "loop", PropValue::Bool(false));
            }
        }
        self.emit(
            &corr,
            now,
            TransitionEventKind::Scheduled {
                outputs,
                to: b,
                path: b_path,
                method: req.method,
                align: req.align,
                effect_id,
                duration_ms: req.duration_ms,
                origin: req.origin,
                still,
            },
        );
        self.active.push(tr);
        Ok(corr)
    }

    /// Cancel an in-flight transition: before Running → B destroyed and A restored
    /// exactly; Running → snap back to A (A unpaused, its gains back over 30 ms, B ramped
    /// to silence then destroyed). After handoff there is nothing to cancel.
    pub fn cancel(
        &mut self,
        corr: &CorrId,
        g: &mut Graph,
        anim: &mut Animator,
        now: Duration,
    ) -> Result<(), ApiError> {
        let Some(i) = self.active.iter().position(|t| &t.corr == corr) else {
            return Err(api_err(
                "no_such_node",
                format!("no in-flight transition {:?}", corr.0),
            ));
        };
        match self.active[i].phase {
            p if p.pre_running() => {
                let mut tr = self.active.remove(i);
                self.abort(&mut tr, g, anim, now, Outcome::Cancelled);
                Ok(())
            }
            Phase::Running => {
                let mut tr = self.active.remove(i);
                self.snap_back(&mut tr, g, anim, now, Outcome::Cancelled);
                Ok(())
            }
            _ => Err(api_err(
                "unsupported",
                format!(
                    "transition {:?} already handed off to {}; nothing to cancel",
                    corr.0, self.active[i].b
                ),
            )),
        }
    }

    /// Advance every transition. Call once per loop iteration, after `SourceHost::update`,
    /// with that iteration's source events and the same `now` the animator ticked with.
    pub fn tick(
        &mut self,
        g: &mut Graph,
        anim: &mut Animator,
        events: &[(String, SourceEvent)],
        now: Duration,
    ) {
        for (id, ev) in events {
            match ev {
                SourceEvent::Ended => {
                    let tp = get_f64(g, id, "time_pos").unwrap_or(0.0);
                    self.ended.insert(id.clone(), (tp, now));
                    self.held_ended.remove(id);
                }
                SourceEvent::Ready => {
                    self.ended.remove(id);
                }
                SourceEvent::Position(t) => {
                    if self.ended.get(id).is_some_and(|e| *t + 1e-3 < e.0) {
                        self.ended.remove(id);
                    }
                }
                // An A that errored mid-file holds its last frame and makes no more
                // sound — for `align: end` it has ended (never waited on forever).
                SourceEvent::Error { .. } => {
                    if self.active.iter().any(|t| t.lead_a() == Some(id.as_str())) {
                        let tp = get_f64(g, id, "time_pos").unwrap_or(0.0);
                        self.ended.insert(id.clone(), (tp, now));
                    }
                }
                SourceEvent::Rejected { .. } => {}
                // The onset ramp this id was waiting on (if any) starts now, for real.
                SourceEvent::AudioFlowing => {
                    for tr in &mut self.active {
                        if tr.onset.as_ref().is_some_and(|o| &o.id == id) {
                            start_onset(tr, anim, now, "flowed");
                        }
                    }
                }
            }
        }
        self.ended.retain(|id, _| is_source(g, id));
        self.held_ended.retain(|id| self.ended.contains_key(id));
        self.restore_onsets.retain(|id| is_source(g, id));
        self.restore_onsets.tick(events, anim, now, "transition");
        self.bury(g, anim, now);

        let mut i = 0;
        while i < self.active.len() {
            let mut tr = self.active.remove(i);
            if self.step(&mut tr, g, anim, events, now) {
                self.active.insert(i, tr);
                i += 1;
            }
        }
        self.prev_now = now;
    }

    /// Drop `id`'s held restore onset (someone else — retire, park — owns its anticlick
    /// now).
    pub fn cancel_restore_onset(&mut self, id: &str) {
        self.restore_onsets.cancel(id);
    }

    /// `(live transitions, graves, ended-tracking entries, restore onsets)` — the `loop`
    /// probe's long-run `bounds`.
    pub fn bounds(&self) -> (usize, usize, usize, usize) {
        (
            self.active.len(),
            self.graves.len(),
            self.ended.len(), // `held_ended` is a subset of it
            self.restore_onsets.len(),
        )
    }

    /// A transition requested in a user pause is in flight: the runtime runs the player
    /// clock for it while the media stay paused, so the effect plays on A's paused frame
    /// and B's first one and B is left paused on that frame (`Runtime::update_player_paused`).
    pub fn plays_on_still_frames(&self) -> bool {
        self.active.iter().any(|t| t.still)
    }

    /// Some switch's effect is on screen (running or handing off): the low-VRAM hold lets it
    /// finish on the still frames rather than freeze it half-way (`Runtime::update_player_paused`).
    pub fn effect_on_screen(&self) -> bool {
        self.active
            .iter()
            .any(|t| matches!(t.phase, Phase::Running | Phase::Handoff))
    }

    /// Drain the event outbox.
    pub fn drain_events(&mut self) -> Vec<TransitionEvent> {
        std::mem::take(&mut self.outbox)
    }

    /// A newly added output joins the live transition covering `like` (an existing
    /// output): its main layer becomes one of that transition's layers (on `like`'s side,
    /// so `like`'s A is not "shown outside" the request), it shows what the transition
    /// shows now — A before Running, the effect while Running (A until the swap for a cut),
    /// B after handoff — and cancel/failure/commit/handoff treat it like the original
    /// outputs. `None` = no live transition covers `like` (the caller applies `cur:`).
    pub fn adopt_output(&mut self, output: &str, like: &str, g: &mut Graph) -> Option<CorrId> {
        let tr = self
            .active
            .iter_mut()
            .rev()
            .find(|t| t.phase != Phase::Done && t.outputs.iter().any(|o| o == like))?;
        let corr = tr.corr.clone();
        if tr.outputs.iter().any(|o| o == output) {
            return Some(corr);
        }
        let (layer, like_layer) = (main_layer(output), main_layer(like));
        // How A lies on `like`, before anything here is set.
        let like_a = tr.layout.old.get(like).copied().unwrap_or_else(|| Framing::now(g, like));
        let content = match tr.phase {
            Phase::Handoff | Phase::Done => tr.b.clone(),
            phase => match tr.sides.iter_mut().find(|s| s.layers.contains(&like_layer)) {
                Some(side) => {
                    side.layers.push(layer.clone());
                    match (phase, &side.fx) {
                        (Phase::Running, Some(fx)) => fx.clone(),
                        _ => side.a.clone().unwrap_or_default(),
                    }
                }
                None => get_str(g, &like_layer, "content"),
            },
        };
        tr.outputs.push(output.to_string());
        tr.outputs.sort();
        if let Some(v) = tr.layout.left.remove(output) {
            tr.layout.spans.entry(output.to_string()).or_insert(v);
        }
        gset(g, &corr, &layer, "content", PropValue::Str(content.clone()));
        if tr.layout.begun {
            // Only B comes in the new layout: A lies on this output as it did when that went (its
            // `span` came back with it), in the fit it has beside it (a new layer has the default
            // one). Guards: `an_output_back_mid_effect_keeps_the_old_pictures_place`,
            // `tests/api.rs::an_output_back_during_a_relayout_shows_each_picture_in_its_place`.
            let l = &tr.layout;
            let known = l.old.get(output).copied();
            let brings = l.fit.is_some() || l.spans.contains_key(output) || known.is_some();
            let a = (tr.phase == Phase::Running && brings).then(|| {
                known.unwrap_or(Framing {
                    fit: like_a.fit,
                    ..Framing::now(g, output)
                })
            });
            if let Some(a) = a {
                gset(g, &corr, &layer, "fit", PropValue::Str(a.fit.as_str().into()));
            }
            if let Some(v) = tr.layout.spans.remove(output) {
                tr.layout.put(g, &corr, output, "span", v);
            }
            if let Some(f) = tr.layout.fit {
                let v = PropValue::Str(f.as_str().into());
                tr.layout.put(g, &corr, &layer, "fit", v);
            }
            let new = Framing::now(g, output);
            if let Some(a) = a
                && known.is_none()
                && a != new
            {
                // The effect crosses the canvas here if it does beside this output.
                let crosses = tr.outputs.iter().filter(|o| *o != output).any(|o| {
                    let there = Framing::now(g, o).span;
                    there.zip(new.span).is_some_and(|(t, s)| t.same_canvas(&s))
                        && !tr.layout.old.get(o).is_some_and(|f| f.lone)
                });
                let lone = !crosses;
                tr.layout.old.insert(output.to_string(), Framing { lone, ..a });
            }
        }
        log::event(
            "transition",
            Level::Info,
            "transition.output_adopted",
            Some(corr.clone()),
            json!({ "output": output, "like": like, "content": content }),
        );
        Some(corr)
    }

    /// May `output`'s empty layer show restored source `a` now, a switch on its way there or not?
    /// Yes with none, with one that waits for `a` itself (`align: end`), or with one whose B isn't
    /// ready; one with its B ready puts that there next, and `a` would only flash up before it.
    pub fn may_show_a(&self, output: &str, a: &str, g: &Graph) -> bool {
        let live = |t: &&Tr| t.phase != Phase::Done && t.outputs.iter().any(|o| o == output);
        let Some(tr) = self.active.iter().rev().find(live) else {
            return true;
        };
        let layer = main_layer(output);
        tr.sides.iter().any(|s| s.a.as_deref() == Some(a) && s.layers.contains(&layer))
            || (matches!(tr.phase, Phase::Scheduled | Phase::WaitingReady)
                && !get_bool(g, &tr.b, "ready"))
    }

    /// What `at` (an output's `span`, a layer's `fit`) goes back to if the switch running there is
    /// taken back, where that switch changed it.
    pub fn replaced(&self, at: &PropPath) -> Option<&PropValue> {
        let running = self.active.iter().rev().filter(|t| t.phase == Phase::Running);
        running
            .flat_map(|t| &t.layout.undo)
            .find(|(changed, ..)| changed == at)
            .map(|(_, before, _)| before)
    }

    /// `output`'s layer, empty when a switch there was asked for, shows `a` now: `a` is that
    /// switch's A from here, as if it had shown all along (the effect asked for, `a` kept on a
    /// cancel or a failure, taken away at the handoff). Nothing for a switch past waiting for its
    /// B, or one that has an A there. Guard: `an_a_that_shows_while_b_loads_gets_the_effect`.
    pub fn adopt_a(&mut self, output: &str, a: &str, g: &Graph) {
        let layer = main_layer(output);
        let Some(tr) = self.active.iter_mut().rev().find(|t| {
            matches!(t.phase, Phase::Scheduled | Phase::WaitingReady)
                && t.outputs.iter().any(|o| o == output)
        }) else {
            return;
        };
        let Some(empty) = tr
            .sides
            .iter_mut()
            .find(|s| s.a.is_none() && s.layers.contains(&layer))
        else {
            return;
        };
        empty.layers.retain(|l| *l != layer);
        let lead = tr.lead_a().map(str::to_string);
        match tr.sides.iter_mut().find(|s| s.a.as_deref() == Some(a)) {
            Some(s) => s.layers.push(layer),
            None => tr.sides.push(Side {
                a: Some(a.to_string()),
                layers: vec![layer],
                shared: false,
                held: None,
                fx: None,
                orig: Orig::default(),
            }),
        }
        tr.sides.retain(|s| !s.layers.is_empty());
        let layers: Vec<String> = tr.sides.iter().flat_map(|s| s.layers.clone()).collect();
        for s in &mut tr.sides {
            s.shared = s.a.as_deref().is_some_and(|a| shown_outside(g, a, &layers));
        }
        if lead.is_none() {
            tr.effect_id = tr.asked.clone();
            tr.align = Align::Now; // from nothing it waited for no end; it doesn't begin to
        }
        let lead = lead.unwrap_or_else(|| a.to_string());
        tr.lead = tr.sides.iter().position(|s| s.a.as_deref() == Some(lead.as_str()));
        log::event(
            "transition",
            Level::Info,
            "transition.a_adopted",
            Some(tr.corr.clone()),
            json!({ "output": output, "a": a, "effect_id": tr.effect_id }),
        );
    }

    /// Output `output` leaves every transition it was the only output of while what it shows stays
    /// on screen (it moved to another group, or it goes and another output comes into use to show
    /// what it showed): each ends there as a newer request would end it — a running one commits (B current, unpaused into
    /// its onset), one still before its effect is cancelled (A stays, restored) — never committed
    /// unseen, which leaves B paused and silent on a screen that still shows it. → the committed
    /// `(corr, B)`. Guards: `tests/api.rs::a_lone_output_leaving_its_group_mid_freeze_plays_its_b`,
    /// `a_lone_output_leaving_its_group_before_the_effect_keeps_a`,
    /// `removing_the_last_output_in_use_mid_freeze_plays_its_b`.
    pub fn settle_output(
        &mut self,
        output: &str,
        g: &mut Graph,
        anim: &mut Animator,
        now: Duration,
    ) -> Vec<(CorrId, String)> {
        let mut committed = Vec::new();
        let mut i = 0;
        while i < self.active.len() {
            let t = &self.active[i];
            let lone = t.outputs.len() == 1 && t.outputs[0] == output;
            if lone && t.phase.pre_running() {
                let mut tr = self.active.remove(i);
                self.abort(&mut tr, g, anim, now, Outcome::Cancelled);
            } else if lone && t.phase == Phase::Running {
                let mut tr = self.active.remove(i);
                self.commit(&mut tr, g, anim, now);
                committed.push((tr.corr.clone(), tr.b.clone()));
                self.active.insert(i, tr);
                i += 1;
            } else {
                i += 1;
            }
        }
        committed
    }

    /// Output `output` is gone (its main layer already destroyed with it). Every live
    /// transition on it forgets it; a side left with no layer drops its effect/snapshot and
    /// releases its A (restored if shown elsewhere, else ramped out and destroyed); a
    /// transition left with no output at all is committed at once — the effects go, the
    /// A's are released, and B keeps its gains and pause state for the caller to park or
    /// retire (nothing shows it). Returns `(corr, B)` of every transition so committed.
    pub fn drop_output(
        &mut self,
        output: &str,
        g: &mut Graph,
        anim: &mut Animator,
        now: Duration,
    ) -> Vec<(CorrId, String)> {
        let layer = main_layer(output);
        let mut committed = Vec::new();
        let mut unseen = Vec::new();
        let mut active = std::mem::take(&mut self.active);
        for (at, tr) in active.iter_mut().enumerate() {
            if !tr.outputs.iter().any(|o| o == output) {
                continue;
            }
            tr.outputs.retain(|o| o != output);
            if matches!(tr.phase, Phase::Handoff | Phase::Done) {
                continue;
            }
            // Not unplugged but gone to another picture: the part was for B there. Guard:
            // `a_part_goes_with_an_output_that_leaves_the_switch`.
            if tr.phase.pre_running()
                && !tr.outputs.is_empty()
                && g.kind_of(output) == Some(NodeKind::Output)
                && let Some(v) = tr.layout.spans.remove(output)
            {
                tr.layout.said.remove(output);
                tr.layout.left.insert(output.to_string(), v);
            }
            for i in 0..tr.sides.len() {
                if !tr.sides[i].layers.contains(&layer) {
                    continue;
                }
                tr.sides[i].layers.retain(|l| l != &layer);
                if tr.sides[i].layers.is_empty() {
                    if let Some(fx) = tr.sides[i].fx.take() {
                        destroy_node(g, anim, &fx);
                    }
                    if let Some(h) = tr.sides[i].held.take() {
                        destroy_node(g, anim, &h);
                    }
                    let (corr, outs, gain_end) = (tr.corr.clone(), tr.outputs.clone(), tr.gain_end);
                    self.release(&corr, &outs, gain_end, &mut tr.sides[i], g, anim, now);
                    tr.sides[i].a = None;
                }
            }
            if tr.lead.is_some_and(|i| tr.sides[i].a.is_none()) {
                tr.lead = tr.sides.iter().position(|s| s.a.is_some());
                tr.end_est = None;
                tr.end_window.clear();
                tr.last_tp = None;
                tr.frame_dt = None;
                tr.drop_at = None;
                tr.target_end = None;
                tr.boundary = None;
                tr.align_deadline = None;
            }
            if tr.outputs.is_empty() {
                unseen.push(at);
            }
        }
        self.active = active;
        // With the others in sight: the layout one brings may be for an older one's picture (`outdate`).
        for at in unseen {
            let mut tr = self.active.remove(at);
            self.commit_unseen(&mut tr, g, anim, now);
            committed.push((tr.corr.clone(), tr.b.clone()));
            self.active.insert(at, tr);
        }
        committed
    }

    /// A transition nothing shows any more (every output gone): handoff now, committed —
    /// effects/snapshots destroyed, A's released, B left exactly as it is.
    fn commit_unseen(&mut self, tr: &mut Tr, g: &mut Graph, anim: &mut Animator, now: Duration) {
        self.layers_to_b(tr, g, anim);
        tr.pause_at = None;
        // A reveal/full-live onset from an earlier `begin_running` may still be
        // pending here — but nothing shows B any more ("B left exactly as it is"), so
        // there is no audible reason left to wait on it: drop it without ever starting the
        // ramp (B's gain stays exactly where `begin_running` set it, silent). Don't use the
        // onset's own `dur` (up to the whole effect duration) to extend this transition's
        // `done` for a ramp nobody will ever hear.
        tr.onset = None;
        tr.settle_until = now;
        let from = self.release_all(tr, g, anim, now);
        tr.phase = Phase::Handoff;
        let (corr, b) = (tr.corr.clone(), tr.b.clone());
        self.emit(
            &corr,
            now,
            TransitionEventKind::Handoff {
                to: b,
                from,
                committed: true,
            },
        );
    }

    /// Set the layout `tr` brings, in the frame B starts to show, and keep how A lies on each of its
    /// outputs. `all`: B is current now, so the outputs that aren't there get theirs too, for when
    /// they come; before that a failure could still take it back. Parts another switch says too:
    /// [`Transitions::outdate`].
    fn lay_out(&mut self, tr: &mut Tr, g: &mut Graph, all: bool) {
        let first = !std::mem::replace(&mut tr.layout.begun, true);
        let here = |g: &Graph, o: &str| g.kind_of(o) == Some(NodeKind::Output);
        let before: Vec<(String, Framing)> = tr
            .outputs
            .iter()
            .filter(|o| first && here(g, o))
            .map(|o| (o.clone(), Framing::now(g, o)))
            .collect();
        for (out, v) in std::mem::take(&mut tr.layout.spans) {
            if self.outdate(tr.seq, &out, &v, g) {
                continue;
            }
            if here(g, &out) {
                tr.layout.put(g, &tr.corr, &out, "span", v);
            } else if all {
                self.due_spans.push((out, v));
            } else {
                tr.layout.spans.insert(out, v);
            }
        }
        if let (true, Some(f)) = (first, tr.layout.fit) {
            for o in &tr.outputs {
                let v = PropValue::Str(f.as_str().into());
                tr.layout.put(g, &tr.corr, &main_layer(o), "fit", v);
            }
        }
        let now: Vec<Framing> = before.iter().map(|(o, _)| Framing::now(g, o)).collect();
        for ((out, old), new) in before.into_iter().zip(&now) {
            if old != *new {
                // The effect crosses the canvas when it has more than one output of it to cross.
                let on_it = |s: crate::gfx::Span| {
                    now.iter()
                        .filter(|f| f.span.is_some_and(|o| o.same_canvas(&s)))
                        .count()
                };
                let lone = new.span.is_none_or(|s| on_it(s) < 2);
                tr.layout.old.insert(out, Framing { lone, ..old });
            }
        }
    }

    /// Switch `seq`, starting to show, gives `out` the part `v`: newer than what the switches
    /// requested before it say of that output (they would leave its picture in a layout that no
    /// longer holds, on screen or in a snapshot). One of them still waiting to put a picture of its
    /// own on `out` has it for that one, and `true` = nothing to set now if that picture moves:
    /// `v` isn't the place of the one it replaces, and is set if the new one never comes. Guards:
    /// `a_newer_switchs_parts_outlast_an_older_one_that_starts_later`,
    /// `a_takeover_leaves_out_overruled_parts` (the fit).
    fn outdate(&mut self, seq: u64, out: &str, v: &PropValue, g: &Graph) -> bool {
        let mut waits = false;
        for t in self.active.iter_mut().filter(|t| t.seq < seq) {
            let l = &mut t.layout;
            if !l.begun && l.spans.contains_key(out) && t.outputs.iter().any(|o| o == out) {
                let moves = l.moves(g);
                waits |= moves;
                let was = l.spans.insert(out.to_string(), v.clone());
                // a whole picture's fit isn't that of one across the outputs
                if was.is_some_and(|w| (w == PropValue::Null) != (*v == PropValue::Null)) {
                    l.fit = None;
                }
                l.said.remove(out);
                if moves {
                    l.said.insert(out.to_string(), v.clone());
                }
            } else {
                l.forget(out);
            }
        }
        waits
    }

    /// `outputs.span` says these parts (`out:<c>` → its `span`): the newest word on them, for every
    /// switch that waits to set one of them. While the newest of those is to bring a picture in
    /// another part, they are that picture's (→ the switch: nothing is set now, the picture on
    /// screen keeps its place); else they are for the caller to set. Guards:
    /// `parts_said_while_a_switch_waits_are_its_pictures`,
    /// `parts_said_reach_every_switch_that_waits`,
    /// `parts_said_for_an_absent_output_outlast_a_cancel`,
    /// `tests/api.rs::a_rearrangement_while_a_switch_waits_comes_with_its_picture`.
    pub fn respan(&mut self, spans: &BTreeMap<String, PropValue>, g: &Graph) -> Option<CorrId> {
        for t in &mut self.active {
            t.layout.left.retain(|o, _| !spans.contains_key(o));
        }
        let waiting = self.active.iter_mut().rev().filter(|t| {
            !t.layout.begun && spans.keys().any(|o| t.layout.spans.contains_key(o))
        });
        let mut with = None;
        for (i, t) in waiting.enumerate() {
            let moves = t.layout.moves(g);
            for o in spans.keys() {
                t.layout.forget(o);
            }
            t.layout.spans.extend(spans.clone());
            if i == 0 && moves {
                t.layout.said.extend(spans.clone());
                with = Some(t.corr.clone());
            }
        }
        if with.is_some() {
            return with;
        }
        for t in self.active.iter_mut().filter(|t| t.layout.begun) {
            for o in spans.keys() {
                t.layout.forget(o);
            }
        }
        None
    }

    /// Take back the layout `tr` set (a snap-back to A) — but what was set again since, and what
    /// `outputs.span` said while B waited: that holds, set already or not (a cut before its swap,
    /// an output that isn't there). Guard: `parts_said_and_not_set_yet_outlast_a_cancel`.
    fn undo_layout(&mut self, tr: &mut Tr, g: &mut Graph) {
        for out in std::mem::take(&mut tr.layout.said).into_keys() {
            if let Some(v) = tr.layout.spans.get(&out) {
                self.due_spans.push((out.clone(), v.clone()));
            }
            tr.layout.forget(&out);
        }
        for (at, before, set) in std::mem::take(&mut tr.layout.undo).into_iter().rev() {
            match g.get(&at) {
                Ok(v) if v == set => {
                    let _ = g.set(&at, before);
                }
                Ok(_) => {}
                Err(_) => {
                    if let Some(out) = at.0.strip_suffix(".span") {
                        self.due_spans.push((out.to_string(), before));
                    }
                }
            }
        }
    }

    /// The `span`s that came due for outputs that aren't there (`out:<c>`: the runtime keeps them
    /// for when they are, as `outputs.span` does), and those said for a picture that never came.
    pub fn take_due_spans(&mut self) -> Vec<(String, PropValue)> {
        std::mem::take(&mut self.due_spans)
    }

    /// How the pictures of the live transitions lie where that isn't what the output says now
    /// (`Graph::set_framings`): a B before its start by the layout it brings — so it is rendered
    /// for its place before it shows — and an A, and its still copy, by the one it had.
    pub fn framings(&self, g: &Graph) -> BTreeMap<String, BTreeMap<String, Framing>> {
        let mut all: BTreeMap<String, BTreeMap<String, Framing>> = BTreeMap::new();
        for t in &self.active {
            let l = &t.layout;
            if !l.begun && (!l.spans.is_empty() || l.fit.is_some()) {
                for o in &t.outputs {
                    let now = Framing::now(g, o);
                    let b = Framing {
                        span: l.spans.get(o).map_or(now.span, crate::gfx::Span::from_value),
                        fit: l.fit.unwrap_or(now.fit),
                        lone: false,
                    };
                    if b != now {
                        all.entry(o.clone()).or_default().insert(t.b.clone(), b);
                    }
                }
            } else if t.phase == Phase::Running {
                for (o, old) in &l.old {
                    let layer = main_layer(o);
                    let Some(s) = t.sides.iter().find(|s| s.layers.contains(&layer)) else {
                        continue;
                    };
                    let a = s.a.clone().unwrap_or_default();
                    let on = all.entry(o.clone()).or_default();
                    on.extend(s.held.clone().map(|h| (h, *old)));
                    on.insert(a, *old);
                }
            }
        }
        all
    }

    /// What the `srcs:` alias needs: per requested output (`out:<c>`), the sources
    /// each live transition holds — its B and its outgoing A's — plus every grave (released
    /// sources about to be destroyed). The runtime hands this to
    /// `Graph::set_transition_sources` after every start/cancel/tick.
    pub fn held_sources(&self) -> (BTreeMap<String, BTreeSet<String>>, BTreeSet<String>) {
        let mut by_output: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        for t in &self.active {
            for o in &t.outputs {
                let e = by_output.entry(o.clone()).or_default();
                e.insert(t.b.clone());
                e.extend(t.sides.iter().filter_map(|s| s.a.clone()));
            }
        }
        let graves = self.graves.iter().map(|g| g.id.clone()).collect();
        (by_output, graves)
    }

    /// The outgoing A's the live transitions are replacing: shown by no layer but those of the
    /// transitions replacing it, and not still coming in as a B — what the low-VRAM hold never
    /// reopens nor reserves memory for (`Runtime::vram_gone`). A B already handed off counts as
    /// shown, not incoming: a handoff still settling (its onset pending, its clock frozen by the
    /// hold) never protects the B a newer switch replaces. Guard:
    /// `a_settling_handoffs_b_is_replaced_by_the_next_switch`.
    pub fn replaced_sources(&self, g: &Graph) -> BTreeSet<String> {
        let incoming: BTreeSet<&str> = self
            .active
            .iter()
            .filter(|t| !matches!(t.phase, Phase::Handoff | Phase::Done))
            .map(|t| t.b.as_str())
            .collect();
        let mut out = BTreeSet::new();
        for a in self
            .active
            .iter()
            .flat_map(|t| t.sides.iter().filter_map(|s| s.a.as_deref()))
        {
            if incoming.contains(a) || out.contains(a) {
                continue;
            }
            let replacing: Vec<String> = self
                .active
                .iter()
                .flat_map(|t| t.sides.iter())
                .filter(|s| s.a.as_deref() == Some(a))
                .flat_map(|s| s.layers.clone())
                .collect();
            if !shown_outside(g, a, &replacing) {
                out.insert(a.to_string());
            }
        }
        out
    }

    /// `id` holds its last frame from now on, as if it had played to its end (a replaced A the
    /// low-VRAM hold keeps as a still): an `align: end` switch off it starts at once. Undone by
    /// [`Transitions::forget_held_end`] when it reopens; a real `Ended` stays.
    pub fn note_ended(&mut self, g: &Graph, id: &str, now: Duration) {
        if self.ended.contains_key(id) {
            return;
        }
        let tp = get_f64(g, id, "time_pos").unwrap_or(0.0);
        self.ended.insert(id.to_string(), (tp, now));
        self.held_ended.insert(id.to_string());
    }

    /// `id` reopened after the low-VRAM hold: the end [`Transitions::note_ended`] gave it goes
    /// (its reopened twin's `Ready`, which would clear it, is held back as no news). Guard:
    /// `a_held_end_is_forgotten_on_reopen_a_real_one_kept`.
    pub fn forget_held_end(&mut self, id: &str) {
        if self.held_ended.remove(id) {
            self.ended.remove(id);
        }
    }

    /// Every live transition.
    pub fn status(&self) -> Vec<TransitionStatus> {
        self.active
            .iter()
            .map(|t| {
                let mut held: Vec<String> = t.sides.iter().filter_map(|s| s.held.clone()).collect();
                let b_held = t.phase.pre_running()
                    || (t.phase == Phase::Running
                        && (t.method == Method::Frozen || t.effect_id.is_none()));
                if b_held {
                    held.push(t.b.clone());
                }
                if t.phase == Phase::Running
                    && t.effect_id.is_some()
                    && t.method != Method::FullLive
                {
                    held.extend(
                        t.sides
                            .iter()
                            .filter(|s| !s.shared)
                            .filter_map(|s| s.a.clone()),
                    );
                }
                held.extend(
                    self.graves
                        .iter()
                        .filter(|gr| gr.corr == t.corr)
                        .map(|gr| gr.id.clone()),
                );
                let l = &t.layout;
                TransitionStatus {
                    to_come: LayoutToCome {
                        spans: l.spans.clone(),
                        fit: l.fit.filter(|_| !l.begun),
                    },
                    unlooped: t
                        .sides
                        .iter()
                        .filter(|s| s.orig.looped == Some(true))
                        .filter_map(|s| s.a.clone())
                        .collect(),
                    still: t.still,
                    corr: t.corr.clone(),
                    phase: t.phase,
                    method: t.method,
                    align: t.align,
                    outputs: t.outputs.clone(),
                    to: t.b.clone(),
                    from: t.sides.iter().filter_map(|s| s.a.clone()).collect(),
                    held,
                }
            })
            .collect()
    }

    fn emit(&mut self, corr: &CorrId, now: Duration, kind: TransitionEventKind) {
        let ev = TransitionEvent {
            corr: corr.clone(),
            at_ms: ms(now),
            kind,
        };
        let mut fields = serde_json::to_value(&ev)
            .ok()
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        fields.remove("event");
        fields.remove("corr");
        let level = match ev.kind {
            TransitionEventKind::Failed { .. } => Level::Warn,
            _ => Level::Info,
        };
        log::event(
            "transition",
            level,
            ev.kind.name(),
            Some(corr.clone()),
            Value::Object(fields),
        );
        self.outbox.push(ev);
    }

    fn emit_outcome(&mut self, tr: &Tr, now: Duration, outcome: Outcome) {
        let kind = match outcome {
            Outcome::Superseded => TransitionEventKind::Cancelled {
                reason: "superseded".into(),
            },
            Outcome::Cancelled => TransitionEventKind::Cancelled {
                reason: "cancelled".into(),
            },
            Outcome::Failed(reason) => TransitionEventKind::Failed {
                path: tr.b_path.clone(),
                reason,
            },
        };
        self.emit(&tr.corr, now, kind);
    }

    /// Destroy every grave whose ramp is over. One that a layer shows again is not
    /// destroyed but restored — playing, audible, its own loop.
    fn bury(&mut self, g: &mut Graph, anim: &mut Animator, now: Duration) {
        let graves = std::mem::take(&mut self.graves);
        for gr in graves {
            if gr.at > now {
                self.graves.push(gr);
            } else if !is_source(g, &gr.id) {
                // already gone
            } else if shown_outside(g, &gr.id, &[]) {
                self.restore_a(&gr.id, gr.orig, false, &gr.corr, g, anim, now);
            } else {
                destroy_node(g, anim, &gr.id);
            }
        }
    }

    fn graves_on(&self, outputs: &[String]) -> bool {
        self.graves
            .iter()
            .any(|gr| gr.outputs.iter().any(|o| outputs.contains(o)))
    }

    /// One transition's step; `false` = it's over (drop it).
    fn step(
        &mut self,
        tr: &mut Tr,
        g: &mut Graph,
        anim: &mut Animator,
        events: &[(String, SourceEvent)],
        now: Duration,
    ) -> bool {
        // An onset ramp still waiting past its bound starts anyway — never held
        // open indefinitely for a confirmation that may never arrive.
        if let Some(onset) = &tr.onset
            && onset.timed_out(now)
        {
            crate::onset::log_timeout("transition", onset, now);
            start_onset(tr, anim, now, "timeout");
        }
        if tr.phase == Phase::Scheduled {
            tr.phase = Phase::WaitingReady;
        }
        if tr.phase.pre_running() || tr.phase == Phase::Running {
            let failure = if !is_source(g, &tr.b) {
                Some(format!("{}: source destroyed", tr.b))
            } else {
                events.iter().find_map(|(id, e)| match e {
                    SourceEvent::Error { reason } if *id == tr.b => Some(reason.clone()),
                    _ => None,
                })
            };
            if let Some(reason) = failure {
                if tr.phase == Phase::Running {
                    self.snap_back(tr, g, anim, now, Outcome::Failed(reason));
                } else {
                    self.abort(tr, g, anim, now, Outcome::Failed(reason));
                }
                return false;
            }
        }
        if tr.phase.pre_running() {
            track_lead(tr, g, now);
        }

        if tr.phase == Phase::WaitingReady {
            let ready = get_bool(g, &tr.b, "ready")
                || events
                    .iter()
                    .any(|(id, e)| *id == tr.b && *e == SourceEvent::Ready);
            if !ready {
                let waited = now.saturating_sub(tr.created);
                if waited >= READY_TIMEOUT {
                    let loading = get_bool(g, &tr.b, "loading");
                    if loading && waited < LOADING_READY_TIMEOUT {
                        if !tr.waited_load {
                            tr.waited_load = true;
                            log::event(
                                "transition",
                                Level::Info,
                                "transition.waiting_load",
                                Some(tr.corr.clone()),
                                json!({
                                    "b": tr.b,
                                    "path": tr.b_path,
                                    "waited_ms": waited.as_millis() as u64,
                                    "limit_ms": LOADING_READY_TIMEOUT.as_millis() as u64,
                                }),
                            );
                        }
                        return true;
                    }
                    let reason = format!(
                        "{}: no first frame within {} s{}",
                        tr.b_path,
                        waited.as_secs(),
                        if loading { " (still loading)" } else { "" }
                    );
                    self.abort(tr, g, anim, now, Outcome::Failed(reason));
                    return false;
                }
                return true;
            }
            tr.phase = Phase::WaitingStart;
        }

        if tr.phase == Phase::WaitingStart {
            // A commit's ramp-outs on these outputs finish first: never three audible.
            if self.graves_on(&tr.outputs) {
                return true;
            }
            // A shared looping A on `End` (reveal/frozen/cut start at its boundary): the
            // drop marks its last frame on screen; the boundary is one frame later.
            if tr.dropped_now && tr.boundary.is_none() && self.lead_loops_shared(tr, g) {
                tr.boundary = tr.drop_at.map(|d| d + frame_s(tr, g));
            }
            let instant = self.start_instant(tr, g, now);
            // reveal/frozen hold each A whose picture can still change as a still copy of
            // the frame on screen ("held where it is"): pausing a source doesn't freeze its
            // texture (a paused mpv presents queued frames ~100 ms late, measured 2–3
            // frames), and a shared A keeps playing elsewhere anyway. Stills and
            // ended A's can't change and are held as themselves. The copy is taken at the
            // start instant — or, for a shared looping A on `End`, while its last frame
            // shows (the effect then starts at the boundary). The host makes the copy on
            // its next `sync`; the effect starts once every copy is ready.
            if !tr.copies_made {
                let to_copy = self.changing_sides(tr, g);
                if !to_copy.is_empty() {
                    // A shared looping A on `End`: copy at the drop (its last frame is on
                    // screen), start one frame later at the boundary.
                    let at_loop_end = tr.dropped_now && self.lead_loops_shared(tr, g);
                    if instant.is_none() && !at_loop_end {
                        return true;
                    }
                    for i in to_copy {
                        let side = &mut tr.sides[i];
                        if let Some(a) = side.a.clone() {
                            let mut p = Map::new();
                            p.insert("kind".into(), json!("snapshot"));
                            p.insert("of".into(), json!(a));
                            p.insert("paused".into(), json!(true));
                            match g.create(NodeKind::Source, None, p) {
                                Ok(id) => side.held = Some(id),
                                Err(e) => log::event(
                                    "transition",
                                    Level::Warn,
                                    "transition.graph_error",
                                    Some(tr.corr.clone()),
                                    json!({ "create": "snapshot", "error": e.to_string() }),
                                ),
                            }
                        }
                    }
                    tr.copies_made = true;
                    return true;
                }
            }
            let copies_ready = tr
                .sides
                .iter()
                .filter_map(|s| s.held.as_deref())
                .all(|h| get_bool(g, h, "ready"));
            if !copies_ready {
                return true;
            }
            let Some(t0) = instant else {
                return true;
            };
            self.begin_running(tr, g, anim, t0, now);
        }

        if tr.phase == Phase::Running {
            if tr.pause_at.is_some_and(|p| now >= p) {
                tr.pause_at = None;
                let corr = tr.corr.clone();
                for side in &mut tr.sides {
                    if let (false, Some(a)) = (side.shared, side.a.clone())
                        && is_source(g, &a)
                    {
                        if side.orig.paused.is_none() {
                            side.orig.paused = Some(get_bool(g, &a, "paused"));
                        }
                        gset(g, &corr, &a, "paused", PropValue::Bool(true));
                    }
                }
            }
            match tr.effect_id {
                None => {
                    if tr.swap_at.is_some_and(|s| now >= s) {
                        self.swap(tr, g, anim, now);
                    }
                }
                Some(_) => {
                    self.follow_a_end(tr, g, anim, now);
                    if now >= tr.end_at {
                        self.handoff(tr, g, anim, now);
                    }
                }
            }
        }

        if tr.phase == Phase::Handoff
            && tr.onset.is_none() // Never Done while B's onset ramp is still pending
            && now >= tr.settle_until
            && !self.graves.iter().any(|gr| gr.corr == tr.corr)
        {
            tr.phase = Phase::Done;
            let to = tr.b.clone();
            self.emit(&tr.corr, now, TransitionEventKind::Done { to });
            return false;
        }
        true
    }

    /// The start instant once it has come (`None` = keep waiting).
    fn start_instant(&self, tr: &mut Tr, g: &Graph, now: Duration) -> Option<Duration> {
        let first = !tr.evaluated;
        tr.evaluated = true;
        if tr.align == Align::Now {
            return Some(now);
        }
        let Some(li) = tr.lead else {
            return Some(now);
        };
        let Some(a) = tr.sides[li].a.clone() else {
            return Some(now);
        };
        if !is_source(g, &a) || never_ends(g, &a) {
            // `End` on an A that never ends (an image, a scene) or a vanished A is `Now` —
            // never a wait for ALIGN_SLACK's fallback.
            return Some(now);
        }
        // Never wait for an end that doesn't come (A errored without `Ended`, stalled,
        // no known duration): A's remaining play time at its speed + ALIGN_SLACK, then
        // start now. Recomputed after a speed change or a new lead (`align_deadline`).
        let deadline = *tr.align_deadline.get_or_insert_with(|| {
            let speed = get_f64(g, &a, "speed").unwrap_or(1.0).max(0.01);
            let remaining = match (get_f64(g, &a, "duration"), get_f64(g, &a, "time_pos")) {
                (Some(d), Some(t)) if d > 0.0 => (media_left(g, &a, d, t) / speed).min(86_400.0),
                _ => 0.0,
            };
            now + Duration::from_secs_f64(remaining) + ALIGN_SLACK
        });
        if now >= deadline && !self.ended.contains_key(&a) {
            log::event(
                "transition",
                Level::Warn,
                "transition.align_fallback",
                Some(tr.corr.clone()),
                json!({ "a": a, "at_ms": ms(now), "deadline_ms": ms(deadline),
                        "hint": "A never reached its end (error, stall or no duration); started now" }),
            );
            return Some(now);
        }
        let shared_loop = tr.sides[li].shared && get_bool(g, &a, "loop");
        let ended = self.ended.contains_key(&a);
        let full_live = tr.effect_id.is_some() && tr.method == Method::FullLive;
        if !full_live {
            // reveal / frozen / cut START at A's end.
            if ended {
                return Some(now);
            }
            // A shared looping A never ends: start at its iteration boundary — one frame
            // after the drop at which its last frame was copied.
            if shared_loop && tr.boundary.is_some_and(|b| secs(now) >= b) {
                return Some(now);
            }
            return None;
        }
        // full-live ENDS at A's end: start at end − duration.
        let d = secs(tr.dur);
        let now_s = secs(now);
        let end = if shared_loop {
            let speed = get_f64(g, &a, "speed").unwrap_or(1.0).max(0.01);
            let len = (get_f64(g, &a, "duration").unwrap_or(0.0) / speed).max(frame_s(tr, g));
            if let Some(b) = tr.target_end {
                b
            } else if let Some(dr) = tr.drop_at {
                // Boundaries are drop + frame + k·length: the first one still reachable.
                let mut b = dr + frame_s(tr, g);
                while b - d < now_s {
                    b += len;
                }
                tr.target_end = Some(b);
                // the fallback, counted to the end of the pass it was first asked in, waits for
                // this boundary: it can be a whole pass later
                let left = Duration::from_secs_f64((b - now_s).clamp(0.0, 86_400.0));
                tr.align_deadline = Some(deadline.max(now + left + ALIGN_SLACK));
                b
            } else {
                // No drop seen yet: the time_pos estimate, uncentred — on a looping file
                // time_pos runs ahead of the picture (measured: the minimum lands ~half a
                // frame before the visible boundary).
                let e = tr.end_est?;
                let late = if first {
                    e - d < now_s && len >= d
                } else {
                    // past by more than the one tick a start is backdated
                    tr.respeed && e - d < secs(self.prev_now)
                };
                if late {
                    tr.skip_iteration = true; // too late for this iteration: the next one
                }
                tr.respeed = false;
                if tr.skip_iteration {
                    return None;
                }
                e
            }
        } else {
            if ended {
                return Some(now); // already holding its last frame
            }
            estimated_end(tr)?
        };
        let t = end - d;
        if t > now_s {
            return None;
        }
        if first {
            return Some(now); // A shorter than the effect (or B late): start right away
        }
        // At most one tick late: start the effect on schedule so it ends exactly at A's end.
        // Planned to end with A (no hold): a speed-up that moved the start instant further
        // into the past is made up by compressing the effect (`follow_a_end`).
        tr.end_hold = Some(0.0);
        Some(Duration::from_secs_f64(t.max(0.0)).max(self.prev_now))
    }

    /// A full-live `align: end` effect whose lead A it keeps ending with — the lead A, ours or
    /// shown elsewhere too, if it is a kind that ends (not a still, not a scene).
    fn follows_a_end(&self, tr: &Tr, g: &Graph) -> Option<String> {
        if tr.effect_id.is_none() || tr.method != Method::FullLive || tr.align != Align::End {
            return None;
        }
        let a = tr.lead_a()?.to_string();
        (is_source(g, &a) && !never_ends(g, &a)).then_some(a)
    }

    /// full-live `align: end`, Running: the effect ends with A — a speed-up that moves A's
    /// end earlier (dragged by the user's per-item slider before the effect started, or a
    /// global speed reaching A through `srcs:*` mid-effect) compresses the effect's
    /// REMAINING progress to A's new end (plus the hold it started with, `end_hold`), and
    /// the gain ramps with it (audio follows the picture). `Animator::compress_to` rescales
    /// time only: the picture and the gains continue from where they are, along the same
    /// curves, never jump. Before, a fixed-length effect ended after A and A held its last
    /// frame for the difference (up to 0.5 s seen under random 0.25–4× drags). Never
    /// stretched: after a slow-down the effect ends before A, which is invisible (B is fully
    /// shown) and keeps the requested D as the longest it runs.
    ///
    /// An A that loops on (another output shows it too) has no end: the effect ends with the pass
    /// it was aimed at, whose boundary moves with the speed (`Tr::target_end`). Never A's end
    /// estimate there: that is the pass now playing, one of several in an effect longer than A.
    /// Guard: `align_end_on_a_shared_loop_follows_a_speed_change_mid_effect`.
    fn follow_a_end(&mut self, tr: &mut Tr, g: &Graph, anim: &mut Animator, now: Duration) {
        let Some(hold) = tr.end_hold else {
            return;
        };
        let Some(a) = self.follows_a_end(tr, g) else {
            return;
        };
        track_lead(tr, g, now);
        // Moved? The estimate (the minimum, like the start's — `start_instant`) must have
        // come forward by more than `COMPRESS_MIN_GAIN`.
        let a_end = if get_bool(g, &a, "loop") {
            tr.target_end
        } else {
            estimated_end(tr)
        };
        let Some(a_end) = a_end else {
            return; // paused / no duration / aimed at no boundary: nothing to follow
        };
        if a_end + hold > secs(tr.end_at) - secs(COMPRESS_MIN_GAIN) {
            return;
        }
        let want = a_end + hold;
        let floor = now + COMPRESS_FLOOR.min(tr.end_at.saturating_sub(now));
        let target = Duration::from_secs_f64(want.max(0.0)).max(floor);
        if target + COMPRESS_MIN_GAIN > tr.end_at {
            return;
        }
        let corr = tr.corr.clone();
        for side in &tr.sides {
            if let Some(fx) = &side.fx {
                anim.compress_to(&path(fx, "progress"), &corr, now, target);
            }
        }
        // The gains still never move faster than a 30 ms ramp from t0.
        let gain_target = target.max(tr.t0 + ANTICLICK).min(tr.gain_end);
        if gain_target < tr.gain_end {
            for side in &tr.sides {
                if let (false, Some(sa)) = (side.shared, side.a.as_deref()) {
                    anim.compress_to(&path(sa, "gain.xfade"), &corr, now, gain_target);
                }
            }
            // B's ramp-in, if it has started (a pending one is fitted when it starts)
            if tr.onset.is_none()
                && anim.compress_to(&path(&tr.b, "gain.xfade"), &corr, now, gain_target)
            {
                tr.settle_until = tr.settle_until.min(gain_target.max(now));
            }
            tr.gain_end = gain_target;
        }
        log::event(
            "transition",
            Level::Info,
            "transition.compressed",
            Some(corr),
            json!({ "a": a, "at_ms": ms(now), "end_ms": ms(tr.end_at), "to_end_ms": ms(target),
                    "a_end_ms": a_end * 1000.0, "hold_ms": hold * 1000.0,
                    "speed": get_f64(g, &a, "speed") }),
        );
        tr.end_at = target;
        tr.compressed = true;
    }

    /// The lead A is shared and looping (so it never ends; End aligns to its boundaries).
    fn lead_loops_shared(&self, tr: &Tr, g: &Graph) -> bool {
        tr.lead.is_some_and(|i| tr.sides[i].shared)
            && tr.lead_a().is_some_and(|a| get_bool(g, a, "loop"))
    }

    /// Sides whose A needs a still copy to be held (reveal/frozen only): a picture that
    /// can still change — not a still, not an A that has ended.
    fn changing_sides(&self, tr: &Tr, g: &Graph) -> Vec<usize> {
        if tr.effect_id.is_none() || tr.method == Method::FullLive {
            return Vec::new();
        }
        (0..tr.sides.len())
            .filter(|&i| {
                tr.sides[i].a.as_deref().is_some_and(|a| {
                    is_source(g, a) && !is_still(g, a) && !self.ended.contains_key(a)
                })
            })
            .collect()
    }

    fn begin_running(
        &mut self,
        tr: &mut Tr,
        g: &mut Graph,
        anim: &mut Animator,
        t0: Duration,
        now: Duration,
    ) {
        // Sharing can change while waiting: a side now shown outside the request is
        // left alone — and gets back whatever was already changed on it (End's loop) — and
        // one no longer shown elsewhere is ours to hold.
        let layers: Vec<String> = tr.sides.iter().flat_map(|s| s.layers.clone()).collect();
        // An A whose own onset (an earlier transition's B, a restored A) is still held for
        // its audio is about to have its gains noted and ramped here: start that onset now
        // so `note_gain`/`release` read a live ramp's target, not the held silence. Not at
        // `start`: a committed `frozen` B becomes this request's A the instant it un-pauses,
        // and forcing it there ramps it in before its audio flows (invariant #8).
        // Guard: `frozen_commit_holds_b_silent_until_audio_flows`.
        for a in tr.sides.iter().filter_map(|s| s.a.clone()) {
            for other in &mut self.active {
                if other.onset.as_ref().is_some_and(|o| o.id == a) {
                    start_onset(other, anim, now, "forced");
                }
            }
            self.restore_onsets.force(&a, anim, now);
        }
        for side in &mut tr.sides {
            let Some(a) = side.a.clone() else {
                continue;
            };
            let shared = is_source(g, &a) && shown_outside(g, &a, &layers);
            if shared && !side.shared {
                let orig = std::mem::take(&mut side.orig);
                self.restore_a(&a, orig, false, &tr.corr, g, anim, now);
            }
            side.shared = shared;
        }

        tr.phase = Phase::Running;
        tr.t0 = t0;
        tr.end_at = t0 + tr.dur;
        // planned to end with A: on this boundary, where A loops
        tr.target_end = tr.end_hold.map(|_| secs(tr.end_at));
        // An effect started at once (A already shorter than D, ended, B late, the M2
        // fallback) keeps the last-frame hold it starts with; only a later move of A's
        // end compresses it (`follow_a_end`).
        if tr.end_hold.is_none()
            && self.follows_a_end(tr, g).is_some_and(|a| !get_bool(g, &a, "loop"))
        {
            // against the raw estimate, like `follow_a_end`'s check: the ½-frame centring
            // appears once a frame step is seen and must not read as a move
            tr.end_hold = tr.end_est.map(|e| (secs(tr.end_at) - e).max(0.0));
        }
        // Gains never move faster than a 30 ms ramp, whatever the duration (the
        // picture may still cut instantly).
        let gd = tr.dur.max(ANTICLICK);
        tr.gain_end = t0 + gd;
        let corr = tr.corr.clone();
        let b = tr.b.clone();
        let a_snapshots: Vec<AudioSourceSnapshot> = tr
            .sides
            .iter()
            .filter_map(|s| s.a.clone())
            .map(|a| {
                let mut snap = snapshot_source(g, &a);
                // An A that ended a while ago (the start waited for a late B — reveal/frozen
                // start at A's end, full-live as soon as B is ready) still reports the
                // time_pos of its last frame, which the dropout probe would read as "A is
                // there now" and expect its last moments of sound inside the pre-roll: a
                // false drop (seen with a start 88 ms after `Ended`). Its sound ended one
                // clip frame after `Ended`; past that, advance the snapshot by the time it
                // has been over.
                if let Some(&(_, at)) = self.ended.get(&a) {
                    let over = secs(now.saturating_sub(at)) - frame_s(tr, g);
                    if over > 0.0 {
                        snap.position += over * snap.speed;
                    }
                }
                snap
            })
            .collect();
        let b_snapshot = snapshot_source(g, &b);
        self.emit(
            &corr,
            now,
            TransitionEventKind::Started {
                method: tr.method,
                effect_id: tr.effect_id.clone(),
                start_ms: ms(t0),
                a: a_snapshots,
                b: b_snapshot,
            },
        );
        let Some(eid) = tr.effect_id.clone() else {
            // Cut: 30 ms ramp down A, swap, 30 ms ramp up B — decided per A: one that has
            // ended (End) or can't be heard (`a_audible`: no sound, paused, at −96 — a cut
            // made while paused swaps at once instead of waiting for the resume on the
            // frozen clock) just gets the slot set, and with no A ramped B shows at t0.
            let mut ramped = false;
            for side in &mut tr.sides {
                if let (false, Some(a)) = (side.shared, side.a.clone())
                    && is_source(g, &a)
                {
                    note_gain(&mut side.orig, g, anim, &a, "anticlick");
                    if self.ended.contains_key(&a) || !a_audible(g, &a) {
                        gset(g, &corr, &a, "gain.anticlick", PropValue::F64(SILENT_DB));
                    } else {
                        ramp_slot(g, anim, &corr, &a, "anticlick", SILENT_DB, t0, ANTICLICK);
                        ramped = true;
                    }
                }
            }
            let swap = if ramped { t0 + ANTICLICK } else { t0 };
            tr.swap_at = Some(swap);
            tr.settle_until = swap + ANTICLICK;
            anim_gain(
                anim,
                &corr,
                &b,
                "xfade",
                0.0,
                1.0,
                swap,
                ANTICLICK,
                Curve::Linear,
            );
            return;
        };

        self.lay_out(tr, g, false);
        for side in &mut tr.sides {
            let from = side.held.clone().or(side.a.clone()).unwrap_or_default();
            let mut p = Map::new();
            p.insert("effect_id".into(), json!(eid));
            p.insert("from".into(), json!(from));
            p.insert("to".into(), json!(b));
            p.insert("params".into(), Value::Object(tr.params.clone()));
            match g.create(NodeKind::Effect, None, p) {
                Ok(fx) => {
                    for l in &side.layers {
                        gset(g, &corr, l, "content", PropValue::Str(fx.clone()));
                    }
                    anim.add(Animation {
                        target: path(&fx, "progress"),
                        from: 0.0,
                        to: 1.0,
                        start: t0,
                        duration: tr.dur,
                        curve: Curve::Linear,
                        unit: AnimUnit::Scalar,
                        corr: Some(corr.clone()),
                    });
                    side.fx = Some(fx);
                }
                Err(e) => log::event(
                    "transition",
                    Level::Warn,
                    "transition.graph_error",
                    Some(corr.clone()),
                    json!({ "create": "effect", "error": e.to_string() }),
                ),
            }
        }

        match tr.method {
            Method::FullLive => {
                // B is un-paused now, but its xfade-in ramp waits for real audio
                // (`SourceEvent::AudioFlowing`) — un-pausing at the instant the gain ramp
                // starts runs most of the ramp on no audio at all (the owner's "flicker
                // of silence"), since mpv/PipeWire's own output restart measurably lags.
                gset(g, &corr, &b, "paused", PropValue::Bool(false));
                schedule_onset(
                    tr,
                    g,
                    anim,
                    b.clone(),
                    "xfade",
                    0.0,
                    1.0,
                    gd,
                    Curve::EqualPowerIn,
                    now,
                );
                for side in &mut tr.sides {
                    if let (false, Some(a)) = (side.shared, side.a.clone())
                        && is_source(g, &a)
                    {
                        note_gain(&mut side.orig, g, anim, &a, "xfade");
                        // k·cos(x·π/2): equal-power out from wherever A's xfade is now.
                        let k = db_to_lin(gain_db(g, &a, "xfade"));
                        anim_gain(
                            anim,
                            &corr,
                            &a,
                            "xfade",
                            0.0,
                            k,
                            t0,
                            gd,
                            Curve::EqualPowerOut,
                        );
                    }
                }
            }
            Method::Reveal | Method::Frozen => {
                for side in &mut tr.sides {
                    if let (false, Some(a)) = (side.shared, side.a.clone())
                        && is_source(g, &a)
                    {
                        note_gain(&mut side.orig, g, anim, &a, "anticlick");
                        ramp_slot(g, anim, &corr, &a, "anticlick", SILENT_DB, t0, ANTICLICK);
                    }
                }
                // Requirement #2: A isn't actually paused until its ramp has
                // settled in the audio *output*, not just the graph's own ANTICLICK
                // schedule — gain pushes are async and mpv's audio buffering lags the
                // graph value by a few ms (dropout evidence: a ramp paused right at its
                // nominal end truncated its last ~6 ms in the real output).
                tr.pause_at = Some(t0 + ANTICLICK + AUDIO_SETTLE_TAIL);
                if tr.method == Method::Reveal {
                    // Same held-onset treatment as full-live, above.
                    gset(g, &corr, &b, "paused", PropValue::Bool(false));
                    schedule_onset(
                        tr,
                        g,
                        anim,
                        b.clone(),
                        "xfade",
                        0.0,
                        1.0,
                        gd,
                        Curve::EqualPowerIn,
                        now,
                    );
                }
            }
        }
    }

    /// Point every requested layer at B, in the layout it brings, and drop the effects/snapshots.
    fn layers_to_b(&mut self, tr: &mut Tr, g: &mut Graph, anim: &mut Animator) {
        self.lay_out(tr, g, true);
        let corr = tr.corr.clone();
        for side in &mut tr.sides {
            for l in &side.layers {
                if g.kind_of(l).is_some() {
                    gset(g, &corr, l, "content", PropValue::Str(tr.b.clone()));
                }
            }
            if let Some(fx) = side.fx.take() {
                destroy_node(g, anim, &fx);
            }
            if let Some(h) = side.held.take() {
                destroy_node(g, anim, &h);
            }
        }
    }

    /// Release every A after the picture moved to B; returns their ids.
    fn release_all(
        &mut self,
        tr: &mut Tr,
        g: &mut Graph,
        anim: &mut Animator,
        now: Duration,
    ) -> Vec<String> {
        let mut from = Vec::new();
        for i in 0..tr.sides.len() {
            if let Some(a) = tr.sides[i].a.clone() {
                from.push(a);
            }
            self.release(
                &tr.corr,
                &tr.outputs,
                tr.gain_end,
                &mut tr.sides[i],
                g,
                anim,
                now,
            );
        }
        from
    }

    /// A no longer shown by these layers. Shown by some other layer → restored to how it
    /// was (playing, audible, its own loop). Otherwise destroyed once silent: at once
    /// if paused; next iteration if already at −96 dB (its final value reaches the source
    /// first); when its xfade lands at −96 if that's within 30 ms; else after a 30 ms
    /// anti-click ramp.
    #[allow(clippy::too_many_arguments)]
    fn release(
        &mut self,
        corr: &CorrId,
        outputs: &[String],
        gain_end: Duration,
        side: &mut Side,
        g: &mut Graph,
        anim: &mut Animator,
        now: Duration,
    ) {
        let Some(a) = side.a.clone() else {
            return;
        };
        if !is_source(g, &a) || self.graves.iter().any(|gr| gr.id == a) {
            return;
        }
        let mut orig = std::mem::take(&mut side.orig);
        if shown_outside(g, &a, &[]) {
            self.restore_a(&a, orig, false, corr, g, anim, now);
            return;
        }
        if get_bool(g, &a, "paused") {
            destroy_node(g, anim, &a);
            return;
        }
        let at = if g
            .effective_gain_db(&a)
            .is_some_and(|db| db <= SILENT_DB + 1e-9)
        {
            now
        } else if anim
            .live_target_of(&path(&a, "gain.xfade"))
            .is_some_and(|t| t <= SILENT_DB)
            && gain_end > now
            && gain_end - now <= ANTICLICK
        {
            gain_end // its own fade-out lands within 30 ms: no second ramp on top
        } else {
            note_gain(&mut orig, g, anim, &a, "anticlick");
            ramp_slot(g, anim, corr, &a, "anticlick", SILENT_DB, now, ANTICLICK);
            now + ANTICLICK
        };
        self.graves.push(Grave {
            id: a,
            at,
            corr: corr.clone(),
            outputs: outputs.to_vec(),
            orig,
        });
    }

    /// Effect finished (progress = 1): layers → B, fx destroyed, A released. Frozen: B
    /// starts now, with a 30 ms anti-click ramp in.
    fn handoff(&mut self, tr: &mut Tr, g: &mut Graph, anim: &mut Animator, now: Duration) {
        self.layers_to_b(tr, g, anim);
        let (corr, b) = (tr.corr.clone(), tr.b.clone());
        // Never move `settle_until` backward (see `commit_unseen`'s note) — reveal's
        // onset (begin_running, possibly resolved via `ONSET_TIMEOUT` well before this
        // method's own natural handoff) may still be mid-ramp.
        tr.settle_until = tr.settle_until.max(now).max(tr.gain_end);
        if tr.method == Method::Frozen && is_source(g, &b) {
            // This is the audible failure to avoid — B has been paused through the
            // whole effect; at handoff it un-pauses with essentially zero lead time for
            // mpv/PipeWire's audio-out to actually restart before a ramp needs it. Hold
            // the anticlick ramp-in until `SourceEvent::AudioFlowing` confirms it (or
            // `ONSET_TIMEOUT`), never at the instant of un-pause.
            gset(g, &corr, &b, "gain.anticlick", PropValue::F64(SILENT_DB));
            gset(g, &corr, &b, "gain.xfade", PropValue::F64(0.0));
            gset(g, &corr, &b, "paused", PropValue::Bool(false));
            schedule_onset(
                tr,
                g,
                anim,
                b.clone(),
                "anticlick",
                0.0,
                1.0,
                ANTICLICK,
                Curve::Linear,
                now,
            );
        }
        let from = self.release_all(tr, g, anim, now);
        tr.phase = Phase::Handoff;
        self.emit(
            &corr,
            now,
            TransitionEventKind::Handoff {
                to: b,
                from,
                committed: false,
            },
        );
    }

    /// Cut: the picture swaps to B (A is silent by now), B unpauses into its ramp.
    fn swap(&mut self, tr: &mut Tr, g: &mut Graph, anim: &mut Animator, now: Duration) {
        self.layers_to_b(tr, g, anim);
        let (corr, b) = (tr.corr.clone(), tr.b.clone());
        gset(g, &corr, &b, "paused", PropValue::Bool(false));
        let from = self.release_all(tr, g, anim, now);
        tr.phase = Phase::Handoff;
        self.emit(
            &corr,
            now,
            TransitionEventKind::Handoff {
                to: b,
                from,
                committed: false,
            },
        );
    }

    /// Interrupt of a Running transition: B becomes current at once (held B
    /// unpaused, its gains → 0 dB over 30 ms), A ramped to silence over 30 ms and destroyed.
    fn commit(&mut self, tr: &mut Tr, g: &mut Graph, anim: &mut Animator, now: Duration) {
        self.layers_to_b(tr, g, anim);
        let (corr, b) = (tr.corr.clone(), tr.b.clone());
        if is_source(g, &b) {
            // A `frozen` transition interrupted mid-Running still has B genuinely
            // paused (it only ever un-pauses at its own handoff) — committing it here is
            // the same real un-pause/onset-wait as `handoff`'s Frozen branch, never an
            // immediate ramp. reveal/full-live already un-paused B back at `begin_running`
            // (its own onset, possibly still pending — left alone: it resolves exactly as
            // scheduled, committing changes nothing about *when* B's audio is real).
            let was_paused = get_bool(g, &b, "paused");
            gset(g, &corr, &b, "paused", PropValue::Bool(false));
            if was_paused && tr.onset.is_none() {
                // B's anticlick is still 0 dB here (only its xfade held it silent): opening
                // the xfade without first closing the anticlick steps B on at full level the
                // instant its output restarts. Guard: `frozen_commit_holds_b_silent_until_audio_flows`.
                gset(g, &corr, &b, "gain.anticlick", PropValue::F64(SILENT_DB));
                gset(g, &corr, &b, "gain.xfade", PropValue::F64(0.0));
                schedule_onset(
                    tr,
                    g,
                    anim,
                    b.clone(),
                    "anticlick",
                    0.0,
                    1.0,
                    ANTICLICK,
                    Curve::Linear,
                    now,
                );
            } else if tr.onset.is_none() {
                ramp_slot(g, anim, &corr, &b, "xfade", 0.0, now, ANTICLICK);
                if gain_db(g, &b, "anticlick") != 0.0 {
                    ramp_slot(g, anim, &corr, &b, "anticlick", 0.0, now, ANTICLICK);
                }
            }
        }
        tr.pause_at = None;
        // `.max` — never shorten a reveal/full-live onset's already-committed wait.
        tr.settle_until = tr.settle_until.max(now + ANTICLICK);
        let from = self.release_all(tr, g, anim, now);
        tr.phase = Phase::Handoff;
        self.emit(
            &corr,
            now,
            TransitionEventKind::Handoff {
                to: b,
                from,
                committed: true,
            },
        );
    }

    /// Put back exactly what the recipe changed on `a`: loop, pause, and each gain slot
    /// (ramped over 30 ms to its recorded target). `seek_if_ended`: an A whose loop
    /// we turned off and that has ended because of it is rewound so it loops on — only when
    /// it stays current (cancel/failure); a superseded A is proceeded from as it is.
    #[allow(clippy::too_many_arguments)]
    fn restore_a(
        &mut self,
        a: &str,
        orig: Orig,
        seek_if_ended: bool,
        corr: &CorrId,
        g: &mut Graph,
        anim: &mut Animator,
        now: Duration,
    ) {
        if !is_source(g, a) {
            return;
        }
        if let Some(l) = orig.looped {
            gset(g, corr, a, "loop", PropValue::Bool(l));
            if l && seek_if_ended && self.ended.contains_key(a) {
                gset(g, corr, a, "position", PropValue::F64(0.0));
            }
        }
        // I6 (invariant #8): an A the recipe held paused (reveal/frozen) and now un-pauses
        // must not ramp back in before its audio restarts — hold the anticlick ramp-in
        // (silent until then) like every other onset; the other slots ramp at once, gated
        // by it.
        let unpausing = orig.paused == Some(false) && get_bool(g, a, "paused");
        if let Some(p) = orig.paused {
            gset(g, corr, a, "paused", PropValue::Bool(p));
        }
        for (slot, db) in orig.gains {
            if unpausing && slot == "anticlick" && crate::onset::has_audio(g, a) {
                gset(g, corr, a, "gain.anticlick", PropValue::F64(SILENT_DB));
                self.restore_onsets.schedule(
                    g,
                    anim,
                    PendingOnset {
                        id: a.to_string(),
                        slot: "anticlick",
                        from: 0.0,
                        to: db_to_lin(db),
                        dur: ANTICLICK,
                        curve: Curve::Linear,
                        requested: now,
                        corr: Some(corr.clone()),
                    },
                    now,
                );
            } else {
                ramp_slot(g, anim, corr, a, slot, db, now, ANTICLICK);
            }
        }
    }

    fn restore(
        &mut self,
        side: &mut Side,
        seek_if_ended: bool,
        corr: &CorrId,
        g: &mut Graph,
        anim: &mut Animator,
        now: Duration,
    ) {
        let orig = std::mem::take(&mut side.orig);
        if let Some(a) = side.a.clone() {
            self.restore_a(&a, orig, seek_if_ended, corr, g, anim, now);
        }
    }

    /// Before Running (superseded / cancelled / B failed): B destroyed (it's paused and
    /// silent), A restored exactly; nothing visible changed.
    fn abort(
        &mut self,
        tr: &mut Tr,
        g: &mut Graph,
        anim: &mut Animator,
        now: Duration,
        outcome: Outcome,
    ) {
        for side in &mut tr.sides {
            if let Some(h) = side.held.take() {
                destroy_node(g, anim, &h);
            }
        }
        if is_source(g, &tr.b) {
            destroy_node(g, anim, &tr.b);
        }
        self.due_spans.extend(std::mem::take(&mut tr.layout.said));
        let seek = !matches!(outcome, Outcome::Superseded);
        for side in &mut tr.sides {
            self.restore(side, seek, &tr.corr, g, anim, now);
        }
        self.emit_outcome(tr, now, outcome);
    }

    /// Running (cancelled / B failed mid-effect): the layers show A again, A unpaused and
    /// its gains ramped back over 30 ms, B ramped to silence then destroyed.
    fn snap_back(
        &mut self,
        tr: &mut Tr,
        g: &mut Graph,
        anim: &mut Animator,
        now: Duration,
        outcome: Outcome,
    ) {
        let corr = tr.corr.clone();
        for side in &mut tr.sides {
            let a = side.a.clone().unwrap_or_default();
            for l in &side.layers {
                if g.kind_of(l).is_some() {
                    gset(g, &corr, l, "content", PropValue::Str(a.clone()));
                }
            }
            if let Some(fx) = side.fx.take() {
                destroy_node(g, anim, &fx);
            }
            if let Some(h) = side.held.take() {
                destroy_node(g, anim, &h);
            }
        }
        self.undo_layout(tr, g);
        tr.pause_at = None;
        for side in &mut tr.sides {
            self.restore(side, true, &corr, g, anim, now);
        }
        let b = tr.b.clone();
        if is_source(g, &b) {
            if get_bool(g, &b, "paused") {
                destroy_node(g, anim, &b);
            } else {
                let mut orig = Orig::default();
                note_gain(&mut orig, g, anim, &b, "anticlick");
                anim.cancel_target(&path(&b, "gain.xfade"));
                ramp_slot(g, anim, &corr, &b, "anticlick", SILENT_DB, now, ANTICLICK);
                self.graves.push(Grave {
                    id: b,
                    at: now + ANTICLICK,
                    corr: corr.clone(),
                    outputs: tr.outputs.clone(),
                    orig,
                });
            }
        }
        self.emit_outcome(tr, now, outcome);
    }
}

/// A's iteration end (player-clock s): the minimum of `now + remaining` over A's last
/// [`END_WINDOW`] frame changes (`Tr::end_est`). `time_pos` is the shown frame's pts, so one
/// sample over-estimates the end by its offset inside that frame — but the graph mirrors
/// `time_pos` every tick, so each frame's sample is taken right after it appears and the
/// minimum sits within a tick of the true end.
/// **Don't subtract half a frame "to centre the error"** on the assumption that the samples
/// fall anywhere inside a frame: measured against mpv's `Ended` (A's last frame presented) +
/// one clip frame, a 1 s full-live `align: end` then hands off 10–14 ms *before* A's last
/// frame has had its 33 ms — B drawn over a frame the clip still owns. Aimed at the raw
/// minimum the handoff lands 0…one output frame after it (`tests/api.rs::
/// align_end_hands_off_as_a_last_frame_ends`).
fn estimated_end(tr: &Tr) -> Option<f64> {
    tr.end_est
}

/// The lead A's frame interval in player-clock seconds (observed, else 30 fps).
fn frame_s(tr: &Tr, g: &Graph) -> f64 {
    let speed = tr
        .lead_a()
        .and_then(|a| get_f64(g, a, "speed"))
        .unwrap_or(1.0)
        .max(0.01);
    tr.frame_dt.unwrap_or(DEFAULT_FRAME_S) / speed
}

/// A's media seconds left before it ends, at `time_pos` `tp` of a pass of `dur`: the rest of this pass, and the
/// whole ones a late loop-off plays after it (`extra_passes`). Guards:
/// `align_end_counts_the_one_more_pass_of_a_late_loop_off`, `align_end_counts_every_pass_of_a_late_loop_off`.
fn media_left(g: &Graph, a: &str, dur: f64, tp: f64) -> f64 {
    (dur - tp).max(0.0) + extra_passes(g, a) as f64 * dur
}

/// A's `extra_passes` (0 when unknown).
fn extra_passes(g: &Graph, a: &str) -> i64 {
    match g.get(&path(a, "extra_passes")) {
        Ok(PropValue::I64(n)) => n.max(0),
        _ => 0,
    }
}

/// `align: end` bookkeeping for the lead A (see `Tr::end_est`).
fn track_lead(tr: &mut Tr, g: &Graph, now: Duration) {
    let Some(a) = tr.lead_a().map(str::to_string) else {
        return;
    };
    let (Some(tp), Some(dur)) = (get_f64(g, &a, "time_pos"), get_f64(g, &a, "duration")) else {
        return;
    };
    if dur <= 0.0 {
        return;
    }
    let speed = get_f64(g, &a, "speed").unwrap_or(1.0).max(0.01);
    let paused = get_bool(g, &a, "paused");
    let new_frame = tr.last_tp != Some(tp);
    if let Some(l) = tr.last_tp
        && tp > l + 1e-4
        && tp - l < 0.25
    {
        tr.frame_dt = Some(tr.frame_dt.map_or(tp - l, |f| f.min(tp - l)));
    }
    let extra = extra_passes(g, &a);
    // One of a late loop-off's counted passes begins: the same end as before, now counted from it.
    let into_last = tr.last_extra.is_some_and(|l| extra < l);
    tr.dropped_now = false;
    if tr.last_tp.is_some_and(|l| tp + 1e-3 < l) {
        // Looped (or seeked back): a new iteration.
        if !into_last {
            tr.end_window.clear();
        }
        tr.drop_at = Some(secs(now));
        tr.dropped_now = true;
    }
    if tr.last_extra.is_some_and(|l| extra > l) {
        // The loop went off late: A's end moved out by whole passes.
        tr.end_window.clear();
        tr.align_deadline = None;
    }
    tr.last_extra = Some(extra);
    if let Some(s0) = tr.last_speed
        && (s0 - speed).abs() > 1e-9
    {
        // A's remaining media now plays at `speed`: rescale the converged estimate's remaining
        // wall time by s0/speed (still ≥ the true end, so the minimum keeps refining it). Never
        // restart it from `time_pos`, which may be ~100 ms stale (`Position` is rate-limited) —
        // under a continuous drag a fresh sample often never arrived between two changes and the
        // effect started late (speed storm).
        let n = secs(now);
        let moved = |e: f64| n + (e - n).max(0.0) * s0 / speed;
        for e in tr.end_window.iter_mut() {
            *e = moved(*e);
        }
        tr.align_deadline = None; // Re-derive the fallback from the new speed
        // A shared looping A's boundaries, counted from a drop at the old speed, moved. A running
        // effect keeps the one it ends on, where it is now (`follow_a_end`); before it, `start_instant`
        // chooses again from the estimate, then from the next drop. A drop in this very tick stands (its
        // frame and the pass after it play at the new speed).
        tr.target_end = tr
            .target_end
            .filter(|_| tr.phase == Phase::Running)
            .map(moved);
        tr.skip_iteration = false;
        tr.respeed = true;
        if !tr.dropped_now {
            tr.drop_at = None;
        }
    }
    if paused {
        tr.end_window.clear();
    }
    tr.last_tp = Some(tp);
    tr.last_speed = Some(speed);
    // At that drop the old pass's last frame still shows (`time_pos` reads the next pass's 0
    // a frame early, `sources::mpv` `Passes::shown`), on every sample until the next frame
    // comes: those samples would aim a frame short. Guard:
    // `align_end_takes_no_sample_from_a_counted_passes_early_zero`.
    if into_last && tr.dropped_now {
        tr.held_tp = Some(tp);
    } else if tr.held_tp != Some(tp) {
        tr.held_tp = None;
    }
    if !paused && tr.held_tp.is_none() {
        let est = secs(now) + media_left(g, &a, dur, tp) / speed;
        // A sample between two frame changes only adds wall time to the one taken as its
        // frame appeared, so only those count (and anything tighter, after a seek forward).
        if new_frame || tr.end_est.is_none_or(|e| est < e) {
            if tr.end_window.len() == END_WINDOW {
                tr.end_window.pop_front();
            }
            tr.end_window.push_back(est);
        }
    }
    tr.end_est = tr.end_window.iter().copied().reduce(f64::min);
}

/// Graph-only state-machine tests: synthetic sources (observed props set by hand, events
/// fed directly) — deterministic, no GPU, no mpv. The GPU/libmpv behaviour is covered by
/// `tests/transition.rs`.
#[cfg(test)]
mod tests {
    use super::*;

    struct H {
        g: Graph,
        anim: Animator,
        tr: Transitions,
        now: Duration,
        changes: Vec<(PropPath, PropValue)>,
        events: Vec<TransitionEvent>,
    }

    impl H {
        fn new(outputs: &[&str]) -> H {
            let mut g = Graph::new();
            for o in outputs {
                let mut p = Map::new();
                p.insert("width".into(), json!(640));
                p.insert("height".into(), json!(360));
                g.create(NodeKind::Output, Some(format!("out:{o}")), p)
                    .unwrap();
            }
            H {
                g,
                anim: Animator::new(),
                tr: Transitions::new(),
                now: Duration::ZERO,
                changes: Vec::new(),
                events: Vec::new(),
            }
        }

        /// A playing, ready video source shown on `outputs`.
        fn video(&mut self, outputs: &[&str], dur: f64, tp: f64) -> String {
            let mut p = Map::new();
            p.insert("path".into(), json!("/a.mkv"));
            p.insert("loop".into(), json!(true));
            let id = self.g.create(NodeKind::Source, None, p).unwrap();
            self.observe(&id, "ready", PropValue::Bool(true));
            self.observe(&id, "duration", PropValue::F64(dur));
            self.observe(&id, "time_pos", PropValue::F64(tp));
            for o in outputs {
                self.g
                    .set(
                        &path(&format!("lay:{o}:main"), "content"),
                        PropValue::Str(id.clone()),
                    )
                    .unwrap();
            }
            id
        }

        fn observe(&mut self, id: &str, prop: &str, v: PropValue) {
            self.g.set_observed(&path(id, prop), v).unwrap();
        }

        fn start(&mut self, req: Value) -> CorrId {
            let req: TransitionReq = serde_json::from_value(req).unwrap();
            let c = self
                .tr
                .start(req, &mut self.g, &mut self.anim, self.now)
                .unwrap();
            self.changes.extend(self.g.drain_changes());
            self.events.extend(self.tr.drain_events());
            c
        }

        fn tick(&mut self, ms: u64, events: &[(String, SourceEvent)]) {
            self.now += Duration::from_millis(ms);
            for (p, v) in self.anim.tick(self.now) {
                self.g.set(&p, PropValue::F64(v)).unwrap();
            }
            self.changes.extend(self.g.drain_changes());
            self.tr.tick(&mut self.g, &mut self.anim, events, self.now);
            self.changes.extend(self.g.drain_changes());
            self.events.extend(self.tr.drain_events());
        }

        fn b_of(&self, corr: &CorrId) -> String {
            self.events
                .iter()
                .find_map(|e| match &e.kind {
                    TransitionEventKind::Scheduled { to, .. } if &e.corr == corr => {
                        Some(to.clone())
                    }
                    _ => None,
                })
                .unwrap()
        }

        fn has(&self, corr: &CorrId, name: &str) -> bool {
            self.events
                .iter()
                .any(|e| &e.corr == corr && e.kind.name() == name)
        }

        fn bool(&self, id: &str, prop: &str) -> bool {
            get_bool(&self.g, id, prop)
        }

        fn set_to(&self, id: &str, prop: &str) -> bool {
            let p = path(id, prop);
            self.changes.iter().any(|(q, _)| *q == p)
        }
    }

    fn req(to: &str, method: &str, align: &str, effect: Option<&str>) -> Value {
        json!({
            "outputs": "out:*", "to": {"path": to}, "effect_id": effect,
            "duration_ms": 500, "method": method, "align": align
        })
    }

    /// A switch off the B of a handoff still settling (its onset pending, as under the low-VRAM
    /// hold's frozen clock) replaces that B where it shows only on the switch's outputs; one
    /// still shown on another output is kept.
    #[test]
    fn a_settling_handoffs_b_is_replaced_by_the_next_switch() {
        let mut h = H::new(&["V1", "V2"]);
        h.video(&["V1", "V2"], 30.0, 1.0);
        // frozen: its handoff settles only once B's audio flows (never, here)
        let c1 = h.start(req("/b.mkv", "frozen", "now", Some("fade")));
        let b = h.b_of(&c1);
        h.observe(&b, "ready", PropValue::Bool(true));
        h.tick(16, &[(b.clone(), SourceEvent::Ready)]);
        for s in h.g.ids_of(NodeKind::Source) {
            if get_str(&h.g, &s, "kind") == "snapshot" {
                h.observe(&s, "ready", PropValue::Bool(true));
            }
        }
        h.tick(16, &[]);
        h.tick(600, &[]);
        h.tick(50, &[]);
        assert!(h.has(&c1, "transition.handoff") && !h.has(&c1, "transition.done"), "{:?}", h.events);
        let c2 = h.start(json!({"outputs": "out:V1", "to": {"path": "/c.mkv"},
                                "effect_id": "fade", "duration_ms": 100}));
        let c = h.b_of(&c2);
        let r = h.tr.replaced_sources(&h.g);
        assert!(!r.contains(&b) && !r.contains(&c), "B still shows on V2: {r:?}");
        let c3 = h.start(json!({"outputs": "out:V2", "to": {"path": "/c.mkv"},
                                "effect_id": "fade", "duration_ms": 100}));
        let c_2 = h.b_of(&c3);
        let r = h.tr.replaced_sources(&h.g);
        assert!(r.contains(&b), "B is replaced on every output it shows: {r:?}");
        assert!(!r.contains(&c) && !r.contains(&c_2), "the incoming B's: {r:?}");
    }

    /// A suspension's end ([`Transitions::note_ended`]) is forgotten when the source comes back
    /// ([`Transitions::forget_held_end`]); a real end is kept.
    #[test]
    fn a_held_end_is_forgotten_on_reopen_a_real_one_kept() {
        let mut h = H::new(&["V1"]);
        let a = h.video(&["V1"], 30.0, 1.0);
        let b = h.video(&[], 30.0, 29.9);
        h.tick(16, &[(b.clone(), SourceEvent::Ended)]);
        h.tr.note_ended(&h.g, &a, h.now);
        h.tr.note_ended(&h.g, &b, h.now);
        assert_eq!(h.tr.bounds().2, 2);
        h.tr.forget_held_end(&a);
        h.tr.forget_held_end(&b);
        assert!(!h.tr.ended.contains_key(&a), "a held end goes when it reopens");
        assert!(h.tr.ended.contains_key(&b), "a real end stays");
    }

    /// Superseding an End-wait whose A already ended restores A's loop without a
    /// rewind (the new request proceeds from A's held last frame); cancelling one (A stays
    /// current) rewinds it so it loops on.
    #[test]
    fn supersede_does_not_rewind_cancel_does() {
        let mut h = H::new(&["V1"]);
        let a = h.video(&["V1"], 3.0, 2.0);
        let t1 = h.start(req("/b1.mkv", "reveal", "end", Some("fade")));
        h.tick(16, &[]);
        assert!(!h.bool(&a, "loop"), "End turns A's loop off");
        // A ends while T1's B is still loading (no Ready ever comes).
        h.tick(16, &[(a.clone(), SourceEvent::Ended)]);
        h.changes.clear();
        h.start(req("/b2.mkv", "full-live", "now", Some("fade")));
        assert!(h.has(&t1, "transition.cancelled"));
        assert!(h.bool(&a, "loop"), "supersede restores the loop");
        assert!(
            !h.set_to(&a, "position"),
            "supersede must not rewind A: {:?}",
            h.changes
        );

        let t3 = h.start(req("/b3.mkv", "frozen", "end", Some("fade")));
        assert!(!h.bool(&a, "loop"));
        h.changes.clear();
        h.tr.cancel(&t3, &mut h.g, &mut h.anim, h.now).unwrap();
        h.changes.extend(h.g.drain_changes());
        assert!(h.bool(&a, "loop"), "cancel restores the loop");
        assert!(
            h.set_to(&a, "position"),
            "cancel rewinds an A that ended only because its loop was off"
        );
    }

    /// Item 10: a video whose duration isn't known yet is not a still — reveal/frozen hold
    /// it with a snapshot (a still would be held as itself).
    #[test]
    fn video_with_unknown_duration_is_snapshot_held() {
        let mut h = H::new(&["V1"]);
        let a = h.video(&["V1"], 0.0, 0.0);
        let t = h.start(req("/b.mkv", "reveal", "now", Some("fade")));
        let b = h.b_of(&t);
        h.observe(&b, "ready", PropValue::Bool(true));
        h.tick(16, &[(b.clone(), SourceEvent::Ready)]);
        let snaps: Vec<String> =
            h.g.ids_of(NodeKind::Source)
                .into_iter()
                .filter(|s| get_str(&h.g, s, "kind") == "snapshot")
                .collect();
        assert_eq!(snaps.len(), 1, "a video A is held by a snapshot");
        assert_eq!(get_str(&h.g, &snaps[0], "of"), a);
        assert!(
            !h.has(&t, "transition.started"),
            "starts once the copy is ready"
        );
    }

    /// Item 5: cut + End — the lead A has ended (no ramp), but another output's A is still
    /// playing and must be ramped, not hard-muted.
    #[test]
    fn cut_end_ramps_each_playing_a() {
        let mut h = H::new(&["V1", "V2"]);
        let a1 = h.video(&["V1"], 3.0, 2.9);
        let a2 = h.video(&["V2"], 10.0, 1.0);
        let t = h.start(req("/b.mkv", "full-live", "end", None));
        let b = h.b_of(&t);
        h.observe(&b, "ready", PropValue::Bool(true));
        h.tick(16, &[(b.clone(), SourceEvent::Ready)]);
        assert!(!h.has(&t, "transition.started"), "waits for A1's end");
        h.tick(16, &[(a1.clone(), SourceEvent::Ended)]);
        assert!(h.has(&t, "transition.started"));
        assert_eq!(
            gain_db(&h.g, &a1, "anticlick"),
            SILENT_DB,
            "ended A1: set at once"
        );
        assert!(
            gain_db(&h.g, &a2, "anticlick") > SILENT_DB,
            "playing A2 is ramped, not hard-muted"
        );
        assert_eq!(
            h.anim.target_of(&path(&a2, "gain.anticlick")),
            Some(SILENT_DB),
            "A2 ramps to −96"
        );
        h.tick(10, &[]);
        let mid = gain_db(&h.g, &a2, "anticlick");
        assert!(mid > SILENT_DB && mid < 0.0, "A2 mid-ramp at +10 ms: {mid}");
    }

    /// The event log, for a test that reads it back ([`fallbacks`]); once per process.
    fn log_events() {
        let _ = log::init(&std::env::temp_dir().join("transition-events"), Level::Info);
    }

    /// How many `transition.align_fallback` `t` logged.
    fn fallbacks(t: &CorrId) -> usize {
        let filter = log::LogFilter {
            corr: Some(t.0.clone()),
            kind_prefix: Some("transition.align_fallback".into()),
            ..Default::default()
        };
        log::recent(&filter, 10).len()
    }

    /// An `align: end` A that never reaches its end (stalled — its
    /// `time_pos` stops moving — or errored without `Ended`) doesn't hold the switch
    /// forever: after its remaining play time + ALIGN_SLACK it starts anyway
    /// (`transition.align_fallback`), not before.
    #[test]
    fn align_end_falls_back_when_a_never_ends() {
        log_events();
        let mut h = H::new(&["V1"]);
        let _a = h.video(&["V1"], 10.0, 2.0); // 8 s left, and it never moves
        let t = h.start(req("/b.mkv", "full-live", "end", None));
        let b = h.b_of(&t);
        h.observe(&b, "ready", PropValue::Bool(true));
        h.tick(16, &[(b.clone(), SourceEvent::Ready)]);
        let mut waited = 0u64;
        while waited < 17_500 {
            h.tick(100, &[]);
            waited += 100;
        }
        assert!(
            !h.has(&t, "transition.started"),
            "fell back before remaining (8 s) + slack (10 s)"
        );
        for _ in 0..10 {
            h.tick(100, &[]);
        }
        assert!(h.has(&t, "transition.started"), "never fell back");
        assert_eq!(fallbacks(&t), 1, "the fallback is logged");
    }

    /// A loop turned off less than `sources::mpv` `QUEUED_AHEAD` before a pass's end ends one
    /// pass later (that pass's sound is already queued), and the source says so
    /// (`extra_passes` 1): `align: end` counts that pass. A full-live effect ends at A's real end
    /// (not at the end of the pass it was asked in, which ran it over A's next pass), the
    /// fallback waits that pass out, and a cut waits for `Ended`.
    #[test]
    fn align_end_counts_the_one_more_pass_of_a_late_loop_off() {
        // Plays A for `ms` from the request's tick on (time_pos every 20 ms, wrapping at 12 s;
        // `extra_passes` back to 0 once the one more pass shows), returning when `t` started.
        fn play(h: &mut H, a: &str, t: &CorrId, ms: u64) -> Option<u64> {
            let mut tp = 11.8;
            for el in (20..=ms).step_by(20) {
                tp += 0.02;
                if tp >= 12.0 {
                    tp -= 12.0;
                    h.observe(a, "extra_passes", PropValue::I64(0));
                }
                h.observe(a, "time_pos", PropValue::F64(tp));
                h.tick(20, &[]);
                if h.has(t, "transition.started") {
                    return Some(el);
                }
            }
            None
        }
        for effect in [Some("fade"), None] {
            let mut h = H::new(&["V1"]);
            let a = h.video(&["V1"], 12.0, 11.8); // 0.2 s left of a 12 s pass
            let t = h.start(req("/b.mkv", "full-live", "end", effect));
            assert!(!h.bool(&a, "loop"), "End turns A's loop off");
            h.observe(&a, "extra_passes", PropValue::I64(1));
            let b = h.b_of(&t);
            h.observe(&b, "ready", PropValue::Bool(true));
            h.tick(20, &[(b.clone(), SourceEvent::Ready)]);
            // A ends 12.2 s after the request.
            let started = play(&mut h, &a, &t, 12_180);
            match effect {
                // The 500 ms effect ends with A: it starts 11.7 s on, within a tick.
                Some(_) => assert!(
                    started.is_some_and(|el| (11_660..=11_740).contains(&el)),
                    "full-live started {started:?} ms after the request, want ~11 700"
                ),
                None => {
                    assert_eq!(started, None, "a cut started before A's end (no fallback either)");
                    h.tick(20, &[(a.clone(), SourceEvent::Ended)]);
                    assert!(h.has(&t, "transition.started"), "A ended");
                }
            }
        }
    }

    /// A clip shorter than `sources::mpv` `QUEUED_AHEAD` has sound queued past more than one of its
    /// pass ends: a late loop-off ends after every pass that sound reaches, and A counts them down
    /// (`extra_passes`) as each shows. `align: end` counts them all: a full-live effect ends at A's
    /// real end, and a cut waits for `Ended`.
    #[test]
    fn align_end_counts_every_pass_of_a_late_loop_off() {
        // A 0.2 s pass, 0.18 s in at the request and ending three passes later: 0.62 s on.
        fn play(h: &mut H, a: &str, t: &CorrId, ms: u64) -> Option<u64> {
            let mut left = 3;
            for el in (20..=ms).step_by(20) {
                let tp = (180 + el) % 200;
                if tp == 0 {
                    left -= 1;
                    h.observe(a, "extra_passes", PropValue::I64(left));
                }
                h.observe(a, "time_pos", PropValue::F64(tp as f64 / 1000.0));
                h.tick(20, &[]);
                if h.has(t, "transition.started") {
                    return Some(el);
                }
            }
            None
        }
        for effect in [Some("fade"), None] {
            let mut h = H::new(&["V1"]);
            let a = h.video(&["V1"], 0.2, 0.18);
            let t = h.start(req("/b.mkv", "full-live", "end", effect));
            assert!(!h.bool(&a, "loop"), "End turns A's loop off");
            h.observe(&a, "extra_passes", PropValue::I64(3));
            let b = h.b_of(&t);
            h.observe(&b, "ready", PropValue::Bool(true));
            h.tick(20, &[(b.clone(), SourceEvent::Ready)]);
            let started = play(&mut h, &a, &t, 600);
            match effect {
                // The 500 ms effect ends with A: it starts 120 ms on, within a tick or two.
                Some(_) => assert!(
                    started.is_some_and(|el| (80..=160).contains(&el)),
                    "full-live started {started:?} ms after the request, want ~120"
                ),
                None => {
                    assert_eq!(started, None, "a cut started before A's end (no fallback either)");
                    h.tick(20, &[(a.clone(), SourceEvent::Ended)]);
                    assert!(h.has(&t, "transition.started"), "A ended");
                }
            }
        }
    }

    /// As one of a late loop-off's counted passes begins, `time_pos` reads its 0 while the pass
    /// before's last frame still shows (`sources::mpv` `Passes::shown`: a frame and a half early),
    /// on every sample until that frame goes: none of them may aim A's end a frame short. Ticks
    /// every 4 ms, `time_pos` per 30 fps frame, as mpv reports it.
    #[test]
    fn align_end_takes_no_sample_from_a_counted_passes_early_zero() {
        // A 1 s pass at 0.5 s when the request comes, ending a pass later: A's last frame goes
        // 1.5 s on, so the 500 ms effect starts 1.0 s on.
        let mut h = H::new(&["V1"]);
        let a = h.video(&["V1"], 1.0, 0.5);
        let t = h.start(req("/b.mkv", "full-live", "end", Some("fade")));
        h.observe(&a, "extra_passes", PropValue::I64(1));
        let b = h.b_of(&t);
        h.observe(&b, "ready", PropValue::Bool(true));
        h.tick(4, &[(b.clone(), SourceEvent::Ready)]);
        let mut started = None;
        while started.is_none() && h.now < Duration::from_millis(1_400) {
            let at = secs(h.now) + 0.004;
            let frame = ((0.5 + at) * 30.0 + 1e-9).floor() as i64;
            let (pass, f) = (frame / 30, frame % 30);
            let (tp, left) = match (pass, f) {
                (0, 29) => (0.0, 0),
                (0, f) => (f as f64 / 30.0, 1),
                (_, f) => (f as f64 / 30.0, 0),
            };
            h.observe(&a, "time_pos", PropValue::F64(tp));
            h.observe(&a, "extra_passes", PropValue::I64(left));
            h.tick(4, &[]);
            if h.has(&t, "transition.started") {
                started = Some(h.now.as_millis());
            }
        }
        assert!(
            started.is_some_and(|ms| (996..=1_012).contains(&ms)),
            "full-live started {started:?} ms after the request, want ~1000"
        );
    }

    /// A scene never ends (no duration, no `Ended`) — an `align: end` lead A
    /// that is a scene is `Now` at once, like a still, for every method, instead of waiting
    /// out ALIGN_SLACK (10 s) and logging `transition.align_fallback`. Its (stored, inert)
    /// `loop` isn't touched. Unlike a still, reveal/frozen still hold it by a snapshot (its
    /// picture changes).
    #[test]
    fn scene_lead_a_align_end_starts_now() {
        for (method, effect) in [
            ("full-live", Some("fade")),
            ("reveal", Some("fade")),
            ("frozen", Some("fade")),
            ("full-live", None),
        ] {
            let mut h = H::new(&["V1"]);
            let a = h.video(&["V1"], 0.0, 4.2);
            h.g.set(&path(&a, "path"), PropValue::Str("/scenes/123".into()))
                .unwrap();
            // (kind is creation-only on a live source; the graph-only harness can set it)
            h.g.set(&path(&a, "kind"), PropValue::Str("scene".into()))
                .unwrap();
            let t = h.start(req("/b.mkv", method, "end", effect));
            assert!(
                h.bool(&a, "loop"),
                "{method}: End must not turn a scene's loop off"
            );
            let b = h.b_of(&t);
            h.observe(&b, "ready", PropValue::Bool(true));
            h.tick(16, &[(b.clone(), SourceEvent::Ready)]);
            if method == "reveal" || method == "frozen" {
                let snap =
                    h.g.ids_of(NodeKind::Source)
                        .into_iter()
                        .find(|s| get_str(&h.g, s, "kind") == "snapshot")
                        .unwrap_or_else(|| panic!("{method}: a scene A is held by a snapshot"));
                assert_eq!(get_str(&h.g, &snap, "of"), a);
                h.observe(&snap, "ready", PropValue::Bool(true));
                h.tick(16, &[(snap.clone(), SourceEvent::Ready)]);
            }
            assert!(
                h.has(&t, "transition.started"),
                "{method}/{effect:?}: a scene lead A must start at once, not wait out ALIGN_SLACK"
            );
        }
    }

    /// Corpus under load: a B that reports `loading` (a scene whose worker is alive inside its
    /// LWE load + build) is waited for past `READY_TIMEOUT`, up to `LOADING_READY_TIMEOUT`; a B
    /// that doesn't still fails at 10 s, and one that stops loading without a frame fails then.
    #[test]
    fn loading_b_is_waited_for_past_the_ready_timeout() {
        let failed = |h: &H, t: &CorrId| {
            h.events.iter().find_map(|e| match &e.kind {
                TransitionEventKind::Failed { reason, .. } if &e.corr == t => Some(reason.clone()),
                _ => None,
            })
        };
        // (loading at first, stops loading at ms, ready at ms, fails at ms with a reason ending so)
        type Case = (bool, Option<u64>, Option<u64>, Option<(u64, &'static str)>);
        let cases: [Case; 4] = [
            (
                false,
                None,
                None,
                Some((10_000, "no first frame within 10 s")),
            ),
            (true, None, Some(25_000), None),
            (
                true,
                None,
                None,
                Some((50_000, "no first frame within 50 s (still loading)")),
            ),
            (
                true,
                Some(14_000),
                None,
                Some((14_000, "no first frame within 14 s")),
            ),
        ];
        for (loading, stop_at, ready_at, fail) in cases {
            let case = format!("loading {loading}, stop {stop_at:?}, ready {ready_at:?}");
            let mut h = H::new(&["V1"]);
            h.video(&["V1"], 0.0, 1.0);
            let t = h.start(req("/scenes/heavy", "full-live", "now", Some("fade")));
            let b = h.b_of(&t);
            h.observe(&b, "loading", PropValue::Bool(loading));
            let mut ms = 0u64;
            let mut failed_at = None;
            while ms < 70_000 && failed_at.is_none() && !h.has(&t, "transition.started") {
                ms += 100;
                let mut ev = Vec::new();
                if stop_at == Some(ms) {
                    h.observe(&b, "loading", PropValue::Bool(false));
                }
                if ready_at == Some(ms) {
                    h.observe(&b, "loading", PropValue::Bool(false));
                    h.observe(&b, "ready", PropValue::Bool(true));
                    ev.push((b.clone(), SourceEvent::Ready));
                }
                h.tick(100, &ev);
                if let Some(r) = failed(&h, &t) {
                    failed_at = Some((ms, r));
                }
            }
            match fail {
                Some((at, why)) => {
                    let (got_at, reason) =
                        failed_at.unwrap_or_else(|| panic!("{case}: never failed"));
                    assert_eq!(got_at, at, "{case}: failed at");
                    assert!(reason.ends_with(why), "{case}: reason {reason}");
                }
                None => {
                    assert_eq!(failed_at, None, "{case}: must wait for the load");
                    assert!(
                        h.has(&t, "transition.started"),
                        "{case}: started at its Ready"
                    );
                    assert_eq!(ms, ready_at.unwrap(), "{case}: started at its Ready");
                }
            }
        }
    }

    /// Speed storm: A's speed dragged every 90 ms while `align: end` waits (`time_pos` arriving
    /// every 100 ms, as the rate-limited `Position` event does). Once the effect runs A's speed
    /// holds (the UI's drag then moves B). The effect must END at A's real end — resetting the
    /// end estimate on every change and re-deriving it from a `time_pos` up to 100 ms stale kept
    /// it from converging: after a slow-down the effect started late, A frozen on its last frame
    /// and its audio cut mid-fade. The one lateness allowed is physical: a speed-up that moves the
    /// start instant into the past (before that change) — a fixed-length effect can't make it up.
    #[test]
    fn align_end_tracks_a_speed_dragged_continuously() {
        for seed in 1u64..=60 {
            let mut h = H::new(&["V1"]);
            let a = h.video(&["V1"], 40.0, 0.0);
            let mut r = req("/b.mkv", "full-live", "end", Some("fade"));
            r["duration_ms"] = json!(2000);
            let t = h.start(r);
            let b = h.b_of(&t);
            h.observe(&b, "ready", PropValue::Bool(true));
            h.tick(4, &[(b.clone(), SourceEvent::Ready)]);
            let (mut pos, mut speed, mut lcg) = (0.0f64, 1.0f64, seed);
            let (mut since_speed, mut since_obs, mut changed_at) = (0u64, 0u64, 0.0f64);
            let mut started = None;
            for _ in 0..40_000 {
                h.tick(4, &[]);
                pos += 0.004 * speed;
                since_speed += 4;
                since_obs += 4;
                if since_obs >= 100 {
                    since_obs = 0;
                    h.observe(&a, "time_pos", PropValue::F64(pos.min(40.0)));
                }
                started = h.events.iter().find_map(|e| match &e.kind {
                    TransitionEventKind::Started { start_ms, .. } if e.corr == t => Some(*start_ms),
                    _ => None,
                });
                if started.is_some() {
                    break;
                }
                if since_speed >= 90 {
                    since_speed = 0;
                    lcg = lcg
                        .wrapping_mul(6364136223846793005)
                        .wrapping_add(1442695040888963407);
                    speed = 0.25 + 3.75 * ((lcg >> 33) as f64 / (1u64 << 31) as f64);
                    h.g.set(&path(&a, "speed"), PropValue::F64(speed)).unwrap();
                    changed_at = secs(h.now) * 1000.0;
                }
            }
            let start_ms = started.expect("the effect never started");
            let a_end_ms = secs(h.now) * 1000.0 + (40.0 - pos).max(0.0) / speed * 1000.0;
            let err = start_ms + 2000.0 - a_end_ms;
            let unavoidable = (changed_at - (a_end_ms - 2000.0)).max(0.0);
            assert!(
                err > -20.0 && err < unavoidable + 10.0,
                "seed {seed}: the effect would end {err:+.0} ms vs A's end (A at {speed:.2}x; \
                 {unavoidable:.0} ms of it unavoidable)"
            );
            // …and a start pushed into the past is made up: the effect is compressed to A's
            // end (see docs/player/modules/transitions.md), at worst COMPRESS_FLOOR after the start
            let handoff_ms = run_to_handoff(&mut h, &t, &a, &mut pos, speed, &mut since_obs);
            let end_err = handoff_ms - a_end_ms;
            let floor_late = (start_ms + ms(COMPRESS_FLOOR) - a_end_ms).max(0.0);
            // a lateness below COMPRESS_MIN_GAIN (+ the raw estimate's ½ frame) is left alone;
            // measured over the 60 seeds: −4.6…+10.8 ms (RED, uncompressed: up to +391 ms)
            assert!(
                end_err > -20.0 && end_err < floor_late + ms(COMPRESS_MIN_GAIN) + 5.0,
                "seed {seed}: the effect ENDS {end_err:+.0} ms vs A's end (A at {speed:.2}x, \
                 started {err:+.0} ms late)"
            );
        }
    }

    /// Drive a full-live `align: end` transition (A playing at `speed`, `time_pos` observed
    /// every 100 ms) until its handoff; returns the handoff instant (ms, player clock).
    fn run_to_handoff(
        h: &mut H,
        t: &CorrId,
        a: &str,
        pos: &mut f64,
        speed: f64,
        since_obs: &mut u64,
    ) -> f64 {
        for _ in 0..10_000 {
            h.tick(4, &[]);
            *pos += 0.004 * speed;
            *since_obs += 4;
            if *since_obs >= 100 {
                *since_obs = 0;
                let dur = get_f64(&h.g, a, "duration").unwrap_or(0.0);
                h.observe(a, "time_pos", PropValue::F64(pos.min(dur)));
            }
            if let Some(at) = h.events.iter().find_map(|e| match &e.kind {
                TransitionEventKind::Handoff { .. } if &e.corr == t => Some(e.at_ms),
                _ => None,
            }) {
                return at;
            }
        }
        panic!("no handoff")
    }

    /// A synthetic playing A for the compression tests: its media position advances by the
    /// wall delta × speed, `time_pos` is observed every 100 ms (the rate-limited `Position`).
    struct PlayA {
        id: String,
        dur: f64,
        pos: f64,
        speed: f64,
        since_obs: u64,
    }

    impl PlayA {
        fn new(h: &mut H, dur: f64, pos: f64) -> PlayA {
            let id = h.video(&["V1"], dur, pos);
            PlayA {
                id,
                dur,
                pos,
                speed: 1.0,
                since_obs: 0,
            }
        }
        fn tick(&mut self, h: &mut H) {
            h.tick(4, &[]);
            self.pos = (self.pos + 0.004 * self.speed).min(self.dur);
            self.since_obs += 4;
            if self.since_obs >= 100 {
                self.since_obs = 0;
                h.observe(&self.id, "time_pos", PropValue::F64(self.pos));
            }
        }
        fn set_speed(&mut self, h: &mut H, s: f64) {
            self.speed = s;
            h.g.set(&path(&self.id, "speed"), PropValue::F64(s))
                .unwrap();
        }
        /// A's real end (ms, player clock) at its current speed.
        fn end_ms(&self, h: &H) -> f64 {
            secs(h.now) * 1000.0 + (self.dur - self.pos) / self.speed * 1000.0
        }
    }

    fn event_ms(h: &H, t: &CorrId, name: &str) -> Option<f64> {
        h.events
            .iter()
            .find(|e| &e.corr == t && e.kind.name() == name)
            .map(|e| e.at_ms)
    }

    /// Starts a 2 s full-live `align: end` fade onto a ready B over `a`.
    fn start_end_fade(h: &mut H) -> (CorrId, String) {
        let mut r = req("/b.mkv", "full-live", "end", Some("fade"));
        r["duration_ms"] = json!(2000);
        let t = h.start(r);
        let b = h.b_of(&t);
        h.observe(&b, "ready", PropValue::Bool(true));
        h.tick(4, &[(b.clone(), SourceEvent::Ready)]);
        (t, b)
    }

    /// A speed-up inside the last D of an `align:end` wait / a global speed change
    /// mid-effect: A sped up 4× half a second into a 2 s full-live effect (its end moves
    /// from +1.5 s to +0.375 s) — the effect's REMAINING progress and both gain ramps are
    /// compressed to A's new end, continuously (no jump in `progress` or A's gain). RED
    /// before: the handoff came at t0 + 2 s, 1.11 s after A ended (A frozen on its last
    /// frame, still audible).
    #[test]
    fn align_end_speed_up_mid_effect_compresses_to_a_end() {
        let mut h = H::new(&["V1"]);
        let mut a = PlayA::new(&mut h, 10.0, 6.0);
        let (t, b) = start_end_fade(&mut h);
        let mut prev: Option<(f64, f64)> = None; // (progress, A xfade dB)
        let (mut max_dp, mut max_dg, mut sped) = (0.0f64, 0.0f64, None);
        while event_ms(&h, &t, "transition.handoff").is_none() {
            a.tick(&mut h);
            let Some(start) = event_ms(&h, &t, "transition.started") else {
                prev = None;
                continue;
            };
            if sped.is_none() && secs(h.now) * 1000.0 >= start + 500.0 {
                a.set_speed(&mut h, 4.0);
                sped = Some(a.end_ms(&h));
            }
            let fx = get_str(&h.g, "lay:V1:main", "content");
            if let Some(p) = get_f64(&h.g, &fx, "progress") {
                // linear amplitude: dB changes without bound towards silence
                let lin = db_to_lin(gain_db(&h.g, &a.id, "xfade"));
                if let Some((pp, pl)) = prev {
                    max_dp = max_dp.max((p - pp).abs());
                    max_dg = max_dg.max((lin - pl).abs());
                }
                prev = Some((p, lin));
            }
            assert!(secs(h.now) < 30.0, "no handoff");
        }
        let a_end = sped.expect("never sped up");
        let handoff = event_ms(&h, &t, "transition.handoff").unwrap();
        let err = handoff - a_end;
        assert!(
            err > -20.0 && err < 12.0,
            "the effect ends {err:+.0} ms vs A's end (RED: +1113)"
        );
        // compressed: 0.75 of progress over 375 ms ≈ 0.008 per tick (a restart would jump)
        assert!(
            max_dp < 0.02,
            "progress jumped by {max_dp:.3} in one 4 ms tick"
        );
        assert!(
            max_dg < 0.03,
            "A's xfade jumped by {max_dg:.3} (linear) in one 4 ms tick"
        );
        assert_eq!(
            h.anim.target_of(&path(&b, "gain.xfade")).map(|v| v.round()),
            Some(0.0),
            "B ramps in to 0 dB"
        );
        assert!(
            h.anim
                .value_at(
                    &path(&b, "gain.xfade"),
                    Duration::from_secs_f64(a_end / 1000.0 + 0.012)
                )
                .is_some_and(|v| v > -0.01),
            "B's ramp-in is complete by A's end"
        );
    }

    /// A video playing straight from its load reads early at first: `now − time_pos` grows by
    /// ~30 ms over its first second with the audio bus's latency reported to PipeWire
    /// (`audio::bus` § Compensation). Every `now + remaining` sample from then reads A's end
    /// early, so a minimum over all of them cuts A's last frame short. The estimate must follow
    /// where the frames land now. The drift's shape here is a model of the measured one.
    #[test]
    fn align_end_follows_a_picture_clock_that_settles_after_start() {
        const FPS: f64 = 30.0;
        const DUR: f64 = 3.0;
        const SETTLE_MS: f64 = 30.0;
        let mut h = H::new(&["V1"]);
        let a = h.video(&["V1"], DUR, 0.0);
        let w0 = secs(h.now);
        // When frame `k` is presented (s after A started): its pts plus the settling lag.
        let shown_at = |k: f64| k / FPS + SETTLE_MS / 1000.0 * (1.0 - (-(k / FPS) / 0.35).exp());
        let mut r = req("/b.mkv", "full-live", "end", Some("fade"));
        r["duration_ms"] = json!(1000);
        let t = h.start(r);
        let b = h.b_of(&t);
        h.observe(&b, "ready", PropValue::Bool(true));
        h.tick(4, &[(b.clone(), SourceEvent::Ready)]);
        let last = (DUR * FPS).round() - 1.0;
        while event_ms(&h, &t, "transition.handoff").is_none() {
            let w = secs(h.now) - w0;
            let mut k = 0.0;
            while k < last && shown_at(k + 1.0) <= w {
                k += 1.0;
            }
            h.observe(&a, "time_pos", PropValue::F64(k / FPS));
            h.tick(4, &[]);
            assert!(secs(h.now) < 30.0, "no handoff");
        }
        // A's last frame keeps its time: presented at `shown_at(last)`, one frame long.
        let a_end = (w0 + shown_at(last) + 1.0 / FPS) * 1000.0;
        let err = event_ms(&h, &t, "transition.handoff").unwrap() - a_end;
        assert!(
            (-3.0..=8.0).contains(&err),
            "handoff {err:+.1} ms vs the end of A's last frame (an all-time minimum: ~−30)"
        );
    }

    /// The same speed-up 0.3 s before the planned start (A's end moves from +2.3 s to
    /// +0.575 s — the start instant, end − D, is now 1.4 s in the past): the effect starts at
    /// once and runs compressed, ending with A (never the full 2 s, ending
    /// 1.43 s after A).
    #[test]
    fn align_end_speed_up_inside_last_d_of_the_wait_ends_with_a() {
        let mut h = H::new(&["V1"]);
        let mut a = PlayA::new(&mut h, 10.0, 5.0);
        let (t, _b) = start_end_fade(&mut h);
        while a.pos < 7.7 {
            a.tick(&mut h);
        }
        assert!(
            event_ms(&h, &t, "transition.started").is_none(),
            "waits for end − D"
        );
        a.set_speed(&mut h, 4.0);
        let a_end = a.end_ms(&h);
        while event_ms(&h, &t, "transition.handoff").is_none() {
            a.tick(&mut h);
            assert!(secs(h.now) < 30.0, "no handoff");
        }
        let handoff = event_ms(&h, &t, "transition.handoff").unwrap();
        let err = handoff - a_end;
        assert!(
            err > -20.0 && err < 12.0,
            "the effect ends {err:+.0} ms vs A's end (RED: +1426)"
        );
    }

    /// A looping A shown on every output, as mpv reports it: `time_pos` per 30 fps frame, its 0
    /// already read while the last frame still shows. `wraps`: when each pass's last frame went
    /// (ms, player clock).
    struct LoopA {
        id: String,
        dur: f64,
        pos: f64,
        speed: f64,
        wraps: Vec<f64>,
    }

    impl LoopA {
        fn new(h: &mut H, outputs: &[&str], dur: f64, pos: f64) -> LoopA {
            let id = h.video(outputs, dur, pos);
            LoopA {
                id,
                dur,
                pos,
                speed: 1.0,
                wraps: Vec::new(),
            }
        }
        fn tick(&mut self, h: &mut H) {
            self.pos += 0.004 * self.speed;
            if self.pos >= self.dur {
                self.pos -= self.dur;
                self.wraps
                    .push((secs(h.now) + 0.004 - self.pos / self.speed) * 1000.0);
            }
            let frame = (self.pos * 30.0 + 1e-6).floor();
            let last = (self.dur * 30.0).round() - 1.0;
            let tp = if frame >= last { 0.0 } else { frame / 30.0 };
            if is_source(&h.g, &self.id) {
                h.observe(&self.id, "time_pos", PropValue::F64(tp));
            }
            h.tick(4, &[]);
        }
        fn set_speed(&mut self, h: &mut H, s: f64) {
            self.speed = s;
            h.g.set(&path(&self.id, "speed"), PropValue::F64(s))
                .unwrap();
        }
    }

    /// A looping A another output shows too never ends: a full-live `align: end` effect ends as
    /// one of its passes does, and still does after A's speed changed during the wait. A boundary
    /// chosen before the change is a time A no longer wraps at: the effect ended in the middle of
    /// A's video, seconds off. Each case ends at the first wrap a whole effect fits before. The
    /// request comes 1.5 s before a wrap (but where a case says otherwise), too late for the 2 s
    /// effect, so the boundary is the end of the next pass. The fallback for an A that never ends
    /// waits that pass out, however long: counted to the end of the pass before, it started the
    /// effect 10 s into a longer one.
    #[test]
    fn align_end_on_a_shared_loop_follows_a_speed_change() {
        log_events();
        struct Case {
            name: &'static str,
            dur: f64,
            pos: f64,
            /// After this many wraps, at this position: the new speed.
            change: Option<(usize, f64, f64)>,
            /// The change comes in a pause (the player clock stands).
            paused: bool,
            /// B loads until this many wraps, at this position (`None`: ready at once).
            ready: Option<(usize, f64)>,
            /// The wrap the effect ends at.
            wrap: usize,
        }
        let case = |name, change, wrap| Case {
            name,
            dur: 10.0,
            pos: 8.5,
            change,
            paused: false,
            ready: None,
            wrap,
        };
        let cases = [
            case("speed unchanged", None, 1),
            case("sped up", Some((1, 3.0, 2.0)), 1),
            case("slowed down", Some((1, 3.0, 0.5)), 1),
            Case {
                paused: true,
                ..case("sped up in a pause", Some((1, 3.0, 2.0)), 1)
            },
            Case {
                paused: true,
                ..case("slowed down in a pause", Some((1, 3.0, 0.5)), 1)
            },
            // the last frame shows, `time_pos` already reads the next pass's 0
            case("sped up on the last frame", Some((0, 9.98, 2.0)), 1),
            case("slowed down on the last frame", Some((0, 9.98, 0.5)), 1),
            // 2.5 s left become 1.25 s: too short for the effect, so the pass after
            case("sped up too late for this pass", Some((1, 7.5, 2.0)), 2),
            // passes longer than the fallback's slack
            Case {
                dur: 30.0,
                pos: 28.5,
                ..case("speed unchanged, a long pass", None, 1)
            },
            Case {
                dur: 14.0,
                pos: 13.5,
                ready: Some((1, 12.5)),
                ..case("speed unchanged, B ready late in a long pass", None, 2)
            },
            Case {
                dur: 30.0,
                pos: 20.0,
                ..case("sped up too late, a long pass", Some((0, 27.5, 2.0)), 1)
            },
        ];
        let mut wrong = Vec::new();
        for c in &cases {
            // one request (the other output only shows A), then one on each output at once
            for two_groups in [false, true] {
                let name = format!("{}, {} request(s)", c.name, 1 + usize::from(two_groups));
                let mut h = H::new(&["V1", "V2"]);
                let mut a = LoopA::new(&mut h, &["V1", "V2"], c.dur, c.pos);
                let outs: &[&str] = if two_groups { &["V1", "V2"] } else { &["V1"] };
                let ts: Vec<(CorrId, String)> = outs
                    .iter()
                    .map(|o| {
                        let mut r = req("/b.mkv", "full-live", "end", Some("fade"));
                        r["duration_ms"] = json!(2000);
                        r["outputs"] = json!(format!("out:{o}"));
                        let t = h.start(r);
                        let b = h.b_of(&t);
                        let ready = c.ready.is_none();
                        h.observe(&b, "ready", PropValue::Bool(ready));
                        h.observe(&b, "loading", PropValue::Bool(!ready));
                        (t, b)
                    })
                    .collect();
                assert!(h.bool(&a.id, "loop"), "{name}: a shared A keeps its loop");
                let (mut change, mut ready) = (c.change, c.ready);
                while a.wraps.len() <= c.wrap {
                    a.tick(&mut h);
                    if let Some((wraps, pos)) = ready
                        && a.wraps.len() == wraps
                        && a.pos >= pos
                    {
                        ready = None;
                        for (_, b) in &ts {
                            h.observe(b, "ready", PropValue::Bool(true));
                            h.observe(b, "loading", PropValue::Bool(false));
                        }
                    }
                    if let Some((wraps, pos, speed)) = change
                        && a.wraps.len() == wraps
                        && a.pos >= pos
                    {
                        assert!(
                            ts.iter().all(|(t, _)| !h.has(t, "transition.started")),
                            "{name}: the change comes during the wait"
                        );
                        change = None;
                        if c.paused {
                            h.tick(0, &[]);
                        }
                        a.set_speed(&mut h, speed);
                        if c.paused {
                            h.tick(0, &[]);
                            h.tick(0, &[]);
                        }
                    }
                }
                for _ in 0..5 {
                    a.tick(&mut h); // the handoff may come a tick or two after the wrap
                }
                for (t, _) in &ts {
                    let start = event_ms(&h, t, "transition.started");
                    let end = event_ms(&h, t, "transition.handoff");
                    let (want, fell) = (a.wraps[c.wrap], fallbacks(t));
                    // on the wrap, a whole effect, and no fallback: A wraps
                    let ok = end.is_some_and(|e| (e - want).abs() <= 10.0)
                        && start.is_some_and(|s| (want - 2000.0 - s).abs() <= 10.0)
                        && fell == 0;
                    if !ok {
                        wrong.push(format!(
                            "{name}: runs {start:?} to {end:?} ms, want its end at {want:.0} \
                             (A's wraps {:.0?}; {fell} fallback(s))",
                            a.wraps
                        ));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// The same shared A while the effect already runs: the pass it was to end with ends sooner at a
    /// higher speed, and what is left of the effect ends with it, on each output's own transition;
    /// it kept its old length and ended that much into A's next pass. Slower, it keeps its length
    /// (`align_end_compression_keeps_the_hold_and_never_stretches`). A itself is another output's
    /// too: no loop, pause or gain of it is touched.
    #[test]
    fn align_end_on_a_shared_loop_follows_a_speed_change_mid_effect() {
        struct Case {
            name: &'static str,
            dur: f64,
            pos: f64,
            /// (ms into the effect, the new speed).
            changes: Vec<(f64, f64)>,
            /// The changes come in a pause (the player clock stands).
            paused: bool,
            /// B is ready after this many wraps (0: at once).
            ready: usize,
        }
        let case = |name, changes: &[(f64, f64)]| Case {
            name,
            dur: 10.0,
            pos: 7.0,
            changes: changes.to_vec(),
            paused: false,
            ready: 0,
        };
        let dragged: Vec<(f64, f64)> =
            (0..40).map(|i| (300.0 + 10.0 * i as f64, 1.02 + 0.02 * i as f64)).collect();
        let cases = [
            case("speed unchanged", &[]),
            case("sped up", &[(500.0, 2.0)]),
            case("slowed down", &[(500.0, 0.5)]),
            case("sped up, then slowed down", &[(500.0, 2.0), (700.0, 0.5)]),
            case("slowed down, then sped up", &[(500.0, 0.5), (1000.0, 4.0)]),
            case("dragged up in small steps", &dragged),
            Case { paused: true, ..case("sped up in a pause", &[(500.0, 2.0)]) },
            // its end counted from a wrap seen in the wait, not from the first estimate
            Case { pos: 8.5, ..case("sped up in the pass after", &[(500.0, 2.0)]) },
            // the effect runs over two of A's wraps: it ends with the last, not the next one
            Case { dur: 1.0, pos: 0.5, ready: 2, ..case("a clip shorter than the effect", &[(300.0, 2.0)]) },
        ];
        let mut wrong = Vec::new();
        for c in &cases {
            // one request (the other output only shows A), then one on each output at once
            for two_groups in [false, true] {
                let name = format!("{}, {} request(s)", c.name, 1 + usize::from(two_groups));
                let mut h = H::new(&["V1", "V2"]);
                let mut a = LoopA::new(&mut h, &["V1", "V2"], c.dur, c.pos);
                let outs: &[&str] = if two_groups { &["V1", "V2"] } else { &["V1"] };
                let ts: Vec<(CorrId, String)> = outs
                    .iter()
                    .map(|o| {
                        let mut r = req("/b.mkv", "full-live", "end", Some("fade"));
                        r["duration_ms"] = json!(2000);
                        r["outputs"] = json!(format!("out:{o}"));
                        let t = h.start(r);
                        let b = h.b_of(&t);
                        // no sound to wait for: its ramp-in starts with the effect
                        h.observe(&b, "has_audio", PropValue::Bool(false));
                        h.observe(&b, "ready", PropValue::Bool(c.ready == 0));
                        (t, b)
                    })
                    .collect();
                let mut changes = c.changes.iter().copied().peekable();
                // the wrap the effect was to end on, and its end: that wrap, never past its length
                let (mut boundary, mut end) = (None::<f64>, f64::MAX);
                let mut max_dp = 0.0f64;
                let mut prev = None;
                while ts.iter().any(|(t, _)| !h.has(t, "transition.handoff")) {
                    a.tick(&mut h);
                    assert!(secs(h.now) < 60.0, "{name}: no handoff");
                    if c.ready > 0 && a.wraps.len() == c.ready {
                        for (_, b) in &ts {
                            h.observe(b, "ready", PropValue::Bool(true));
                        }
                    }
                    let Some(start) = event_ms(&h, &ts[0].0, "transition.started") else {
                        continue;
                    };
                    let now = secs(h.now) * 1000.0;
                    if boundary.is_none() {
                        // read back from the effect's real start: it is planned to end on a wrap
                        let at = h.events.iter().find_map(|e| match &e.kind {
                            TransitionEventKind::Started { start_ms, .. } => Some(*start_ms),
                            _ => None,
                        });
                        end = at.unwrap_or(start) + 2000.0;
                        boundary = Some(end);
                    }
                    if let Some(p) = get_f64(&h.g, &get_str(&h.g, "lay:V1:main", "content"), "progress") {
                        max_dp = max_dp.max(prev.map_or(0.0, |q: f64| p - q));
                        prev = Some(p);
                    }
                    if let Some(&(_, speed)) = changes.peek().filter(|(at, _)| now >= start + at) {
                        changes.next();
                        let to = now + (boundary.unwrap() - now) * a.speed / speed;
                        (boundary, end) = (Some(to), end.min(to));
                        if c.paused {
                            h.tick(0, &[]);
                        }
                        a.set_speed(&mut h, speed);
                        if c.paused {
                            h.tick(0, &[]);
                            h.tick(0, &[]);
                        }
                    }
                }
                assert!(changes.peek().is_none(), "{name}: ended before every change: proved nothing");
                let ends: Vec<f64> =
                    ts.iter().filter_map(|(t, _)| event_ms(&h, t, "transition.handoff")).collect();
                for _ in 0..15 {
                    a.tick(&mut h); // the last wrap, and B's ramp-in, may come a few ticks later
                }
                // on time: `COMPRESS_MIN_GAIN`, a tick, and up to 0.1 ms for each change's own tick
                if ends.iter().any(|e| (e - end).abs() > 20.0) {
                    wrong.push(format!("{name}: ends at {ends:.0?} ms, want {end:.0}"));
                }
                // the test's own sums: an end that is the boundary is one of A's wraps
                if boundary == Some(end) {
                    assert!(
                        a.wraps.iter().any(|w| (w - end).abs() <= 10.0),
                        "{name}: {end:.0} is no wrap of A's ({:.0?})",
                        a.wraps
                    );
                }
                assert!(max_dp < 0.03, "{name}: the picture jumped by {max_dp:.3} in one tick");
                for (_, b) in &ts {
                    let db = gain_db(&h.g, b, "xfade");
                    assert!(db > -0.01, "{name}: B is heard in full at the end, not at {db:.1} dB");
                }
                if !two_groups {
                    assert!(h.bool(&a.id, "loop") && !h.bool(&a.id, "paused"), "{name}: A plays on");
                    assert_eq!(gain_db(&h.g, &a.id, "xfade"), 0.0, "{name}: A keeps its level");
                }
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// What compression must NOT change: an A already shorter than D when the effect
    /// starts keeps its designed last-frame hold (only a later move of A's end shortens the
    /// effect, by that move), and a slow-down never stretches an effect past D.
    #[test]
    fn align_end_compression_keeps_the_hold_and_never_stretches() {
        // A has 0.5 s left: the 2 s effect starts at once and A holds its last 1.5 s
        let mut h = H::new(&["V1"]);
        let mut a = PlayA::new(&mut h, 10.0, 9.5);
        let (t, _b) = start_end_fade(&mut h);
        let start = event_ms(&h, &t, "transition.started").expect("starts at once");
        while event_ms(&h, &t, "transition.handoff").is_none() {
            a.tick(&mut h);
        }
        let d = event_ms(&h, &t, "transition.handoff").unwrap() - start;
        assert!((d - 2000.0).abs() < 6.0, "short A: full D ({d:.0} ms)");

        // …the same, sped up 4× 100 ms in: A's end moves 300 ms earlier → so does the effect's
        let mut h = H::new(&["V1"]);
        let mut a = PlayA::new(&mut h, 10.0, 9.5);
        let (t, _b) = start_end_fade(&mut h);
        let start = event_ms(&h, &t, "transition.started").unwrap();
        while secs(h.now) * 1000.0 < start + 100.0 {
            a.tick(&mut h);
        }
        let before = a.end_ms(&h);
        a.set_speed(&mut h, 4.0);
        let moved = before - a.end_ms(&h);
        while event_ms(&h, &t, "transition.handoff").is_none() {
            a.tick(&mut h);
        }
        let d = event_ms(&h, &t, "transition.handoff").unwrap() - start;
        let e = d - (2000.0 - moved);
        assert!(
            e > -20.0 && e < 12.0,
            "short A sped up: D − {moved:.0} ms, got {d:.0} ms"
        );

        // on schedule, slowed to 0.5× mid-effect: still D (B is fully shown at its end)
        let mut h = H::new(&["V1"]);
        let mut a = PlayA::new(&mut h, 10.0, 6.0);
        let (t, _b) = start_end_fade(&mut h);
        while event_ms(&h, &t, "transition.started").is_none() {
            a.tick(&mut h);
        }
        let start = event_ms(&h, &t, "transition.started").unwrap();
        while secs(h.now) * 1000.0 < start + 500.0 {
            a.tick(&mut h);
        }
        a.set_speed(&mut h, 0.5);
        while event_ms(&h, &t, "transition.handoff").is_none() {
            a.tick(&mut h);
        }
        let d = event_ms(&h, &t, "transition.handoff").unwrap() - start;
        assert!(
            (d - 2000.0).abs() < 6.0,
            "slow-down: never stretched ({d:.0} ms)"
        );
    }

    /// An A that errors mid-file counts as ended for alignment (it makes no more
    /// sound and holds its last frame) — the switch starts at once.
    #[test]
    fn align_end_a_error_counts_as_ended() {
        let mut h = H::new(&["V1"]);
        let a = h.video(&["V1"], 10.0, 2.0);
        let t = h.start(req("/b.mkv", "full-live", "end", None));
        let b = h.b_of(&t);
        h.observe(&b, "ready", PropValue::Bool(true));
        h.tick(16, &[(b.clone(), SourceEvent::Ready)]);
        assert!(!h.has(&t, "transition.started"));
        h.tick(
            16,
            &[(
                a.clone(),
                SourceEvent::Error {
                    reason: "decode".into(),
                },
            )],
        );
        h.tick(16, &[]);
        assert!(h.has(&t, "transition.started"));
    }

    /// The dropout probe's A snapshot (`transition.started.a[].position`): an A that ended
    /// well before the start (a late B) is snapshotted past its end by the time it has been
    /// over beyond one clip frame — not at its last frame's stale time_pos, which made the
    /// probe expect A's last sound inside the pre-roll (a false
    /// 20 ms drop). An on-time start (≤ one frame after `Ended`) keeps the plain time_pos.
    #[test]
    fn started_snapshot_of_a_long_ended_a_is_past_its_end() {
        fn a_pos(h: &H, t: &CorrId) -> f64 {
            h.events
                .iter()
                .find_map(|e| match &e.kind {
                    TransitionEventKind::Started { a, .. } if &e.corr == t => Some(a[0].position),
                    _ => None,
                })
                .expect("started")
        }
        for (b_late_ms, want) in [(0u64, 9.967), (200, 9.967 + 0.2 + 0.016 - 1.0 / 30.0)] {
            let mut h = H::new(&["V1"]);
            let a = h.video(&["V1"], 10.0, 9.9);
            let t = h.start(req("/b.mkv", "reveal", "end", Some("fade")));
            let b = h.b_of(&t);
            h.observe(&a, "time_pos", PropValue::F64(9.967));
            if b_late_ms == 0 {
                h.observe(&b, "ready", PropValue::Bool(true));
                h.tick(16, &[(b.clone(), SourceEvent::Ready)]);
            }
            h.tick(16, &[(a.clone(), SourceEvent::Ended)]);
            if b_late_ms > 0 {
                h.tick(b_late_ms, &[]);
                assert!(!h.has(&t, "transition.started"), "waits for B");
                h.observe(&b, "ready", PropValue::Bool(true));
                h.tick(16, &[(b.clone(), SourceEvent::Ready)]);
            }
            h.tick(16, &[]);
            let p = a_pos(&h, &t);
            assert!(
                (p - want).abs() < 0.02,
                "B late {b_late_ms} ms: A snapshotted at {p:.3}, want {want:.3}"
            );
        }
    }

    /// Item 7: after a natural reveal handoff the held (paused) A is destroyed in the same
    /// iteration — never a paused source outside any held method.
    #[test]
    fn held_a_destroyed_at_handoff() {
        let mut h = H::new(&["V1"]);
        let a = h.video(&["V1"], 10.0, 1.0);
        let t = h.start(req("/b.mkv", "reveal", "now", Some("fade")));
        let b = h.b_of(&t);
        h.observe(&b, "ready", PropValue::Bool(true));
        h.tick(16, &[(b.clone(), SourceEvent::Ready)]);
        let snap =
            h.g.ids_of(NodeKind::Source)
                .into_iter()
                .find(|s| get_str(&h.g, s, "kind") == "snapshot")
                .expect("snapshot");
        h.observe(&snap, "ready", PropValue::Bool(true));
        h.tick(16, &[]);
        assert!(h.has(&t, "transition.started"));
        h.tick(100, &[]);
        assert!(h.bool(&a, "paused"), "A held");
        h.tick(500, &[]);
        assert!(h.has(&t, "transition.handoff"));
        assert!(
            h.g.kind_of(&a).is_none(),
            "held A destroyed in the handoff iteration"
        );
        assert!(h.g.kind_of(&snap).is_none());
    }

    /// `note_gain`'s restore bookkeeping must use `Animator::live_target_of`, not
    /// `target_of` — a *finished* animation's stale target must never win over a later
    /// direct `set` on the same path. A's `gain.xfade` is animated to −20 dB and left to
    /// finish, then `set` directly to −6 dB (e.g. a settings change); starting a
    /// (non-shared) full-live transition records A's `gain.xfade` for restore, and
    /// cancelling it must restore −6 dB, never the stale −20 dB target.
    #[test]
    fn restore_uses_live_target_not_a_stale_finished_one() {
        let mut h = H::new(&["V1"]);
        let a = h.video(&["V1"], 10.0, 1.0);

        h.anim.add(Animation {
            target: path(&a, "gain.xfade"),
            from: 1.0,
            to: db_to_lin(-20.0),
            start: Duration::ZERO,
            duration: Duration::from_millis(100),
            curve: Curve::Linear,
            unit: AnimUnit::GainLinear,
            corr: None,
        });
        h.tick(200, &[]); // past the ramp's end: finished, holding −20 dB
        assert!((gain_db(&h.g, &a, "xfade") - (-20.0)).abs() < 1e-6);
        // A direct `set` after the ramp finished — e.g. a settings change — must win.
        h.g.set(&path(&a, "gain.xfade"), PropValue::F64(-6.0))
            .unwrap();
        assert!((gain_db(&h.g, &a, "xfade") - (-6.0)).abs() < 1e-9);

        let t = h.start(req("/b.mkv", "full-live", "now", Some("fade")));
        let b = h.b_of(&t);
        h.observe(&b, "ready", PropValue::Bool(true));
        h.tick(16, &[(b.clone(), SourceEvent::Ready)]);
        assert!(
            h.has(&t, "transition.started"),
            "full-live + now starts at once"
        );

        h.tr.cancel(&t, &mut h.g, &mut h.anim, h.now).unwrap();
        h.changes.extend(h.g.drain_changes());
        h.events.extend(h.tr.drain_events());
        h.tick(50, &[]); // past the 30 ms snap-back ramp

        let restored = gain_db(&h.g, &a, "xfade");
        assert!(
            (restored - (-6.0)).abs() < 0.5,
            "restore must land at the −6 dB direct set, not the stale −20 dB finished \
             target: {restored}"
        );
    }

    /// `frozen`'s B un-pauses at handoff with essentially zero lead time
    /// for real audio — its anticlick ramp-in must not start (no `Animator` target at
    /// all) until `SourceEvent::AudioFlowing` confirms it, even though the picture/graph
    /// clock has already moved well past the nominal handoff instant.
    #[test]
    fn frozen_onset_waits_for_audio_flowing() {
        let mut h = H::new(&["V1"]);
        let _a = h.video(&["V1"], 10.0, 1.0);
        let t = h.start(req("/b.mkv", "frozen", "now", Some("fade")));
        let b = h.b_of(&t);
        h.observe(&b, "ready", PropValue::Bool(true));
        h.tick(16, &[(b.clone(), SourceEvent::Ready)]);
        let snap =
            h.g.ids_of(NodeKind::Source)
                .into_iter()
                .find(|s| get_str(&h.g, s, "kind") == "snapshot")
                .expect("snapshot");
        h.observe(&snap, "ready", PropValue::Bool(true));
        h.tick(16, &[]);
        assert!(h.has(&t, "transition.started"));
        h.tick(600, &[]); // past duration_ms = 500: handoff fires
        assert!(h.has(&t, "transition.handoff"));
        assert!(!h.bool(&b, "paused"), "B un-paused at handoff");
        assert_eq!(
            gain_db(&h.g, &b, "anticlick"),
            SILENT_DB,
            "silent until real audio confirms"
        );
        assert_eq!(
            h.anim.target_of(&path(&b, "gain.anticlick")),
            None,
            "no ramp scheduled yet — un-pause alone must never start it"
        );
        assert!(
            !h.has(&t, "transition.done"),
            "done waits for the onset too"
        );

        // A few more ticks with no confirmation yet: still silent, still no ramp.
        h.tick(50, &[]);
        assert_eq!(gain_db(&h.g, &b, "anticlick"), SILENT_DB);
        assert_eq!(h.anim.target_of(&path(&b, "gain.anticlick")), None);

        // Real audio confirms: the ramp starts now (not backdated to the handoff instant).
        h.tick(5, &[(b.clone(), SourceEvent::AudioFlowing)]);
        assert_eq!(
            h.anim.target_of(&path(&b, "gain.anticlick")),
            Some(0.0),
            "the ramp is scheduled the instant audio is confirmed flowing"
        );
        h.tick(40, &[]); // past the 30 ms ramp
        assert!((gain_db(&h.g, &b, "anticlick") - 0.0).abs() < 1e-6);
        assert!(h.has(&t, "transition.done"), "done once the onset resolved");
    }

    /// A `frozen` B superseded mid-effect is committed while still paused: it must come in
    /// exactly like its own handoff — silent (B's summed gain at −96) until `AudioFlowing`,
    /// then the 30 ms anticlick ramp — never at full level the instant its output starts
    /// (a hard step-on: a click, and the dropout meter's micro-gap at a frozen S→V
    /// supersede, where the recorded gain says "audible" a few ms before mpv's output runs).
    #[test]
    fn frozen_commit_holds_b_silent_until_audio_flows() {
        let mut h = H::new(&["V1"]);
        let _a = h.video(&["V1"], 10.0, 1.0);
        let t = h.start(req("/b.mkv", "frozen", "now", Some("fade")));
        let b = h.b_of(&t);
        h.observe(&b, "ready", PropValue::Bool(true));
        h.tick(16, &[(b.clone(), SourceEvent::Ready)]);
        let snap =
            h.g.ids_of(NodeKind::Source)
                .into_iter()
                .find(|s| get_str(&h.g, s, "kind") == "snapshot")
                .expect("snapshot");
        h.observe(&snap, "ready", PropValue::Bool(true));
        h.tick(16, &[]);
        assert!(h.has(&t, "transition.started"));
        h.tick(200, &[]); // mid-effect (duration_ms = 500)
        assert!(
            h.bool(&b, "paused"),
            "a frozen B is held through the effect"
        );

        h.start(req("/c.mkv", "frozen", "now", Some("fade")));
        assert!(
            h.events.iter().any(|e| e.corr == t
                && matches!(
                    e.kind,
                    TransitionEventKind::Handoff {
                        committed: true,
                        ..
                    }
                )),
            "the running transition is committed"
        );
        assert!(!h.bool(&b, "paused"), "B un-paused at the commit");
        assert_eq!(
            h.g.effective_gain_db(&b),
            Some(SILENT_DB),
            "B stays silent until its audio really flows"
        );
        assert_eq!(h.anim.target_of(&path(&b, "gain.anticlick")), None);
        h.tick(16, &[]);
        assert_eq!(h.g.effective_gain_db(&b), Some(SILENT_DB));

        h.tick(5, &[(b.clone(), SourceEvent::AudioFlowing)]);
        assert_eq!(
            h.anim.target_of(&path(&b, "gain.anticlick")),
            Some(0.0),
            "the anticlick ramp starts once audio flows"
        );
        h.tick(15, &[]);
        let mid = h.g.effective_gain_db(&b).unwrap();
        assert!(
            mid > SILENT_DB && mid < -1.0,
            "mid-ramp, not stepped on: {mid}"
        );
        h.tick(20, &[]);
        assert!((h.g.effective_gain_db(&b).unwrap() - 0.0).abs() < 1e-6);
    }

    /// The superseding transition enters Running before the committed frozen B's audio
    /// flowed: it force-starts that held onset first, so it notes B's gain at its live
    /// target (0 dB) — a cancel puts B back audible, never at the held −96.
    #[test]
    fn running_over_a_held_onset_forces_it_and_restores_to_audible() {
        let mut h = H::new(&["V1"]);
        let _a = h.video(&["V1"], 10.0, 1.0);
        let t = h.start(req("/b.mkv", "frozen", "now", Some("fade")));
        let b = h.b_of(&t);
        h.observe(&b, "ready", PropValue::Bool(true));
        h.tick(16, &[(b.clone(), SourceEvent::Ready)]);
        let snap =
            h.g.ids_of(NodeKind::Source)
                .into_iter()
                .find(|s| get_str(&h.g, s, "kind") == "snapshot")
                .expect("snapshot");
        h.observe(&snap, "ready", PropValue::Bool(true));
        h.tick(16, &[]);
        h.tick(200, &[]);

        let t2 = h.start(req("/c.mkv", "frozen", "now", Some("fade")));
        let c = h.b_of(&t2);
        assert_eq!(
            h.anim.target_of(&path(&b, "gain.anticlick")),
            None,
            "still held"
        );
        h.observe(&c, "ready", PropValue::Bool(true));
        h.tick(2, &[(c.clone(), SourceEvent::Ready)]);
        let snap2 =
            h.g.ids_of(NodeKind::Source)
                .into_iter()
                .find(|s| get_str(&h.g, s, "kind") == "snapshot" && get_str(&h.g, s, "of") == b)
                .expect("a snapshot of B");
        h.observe(&snap2, "ready", PropValue::Bool(true));
        h.tick(2, &[]);
        assert!(h.has(&t2, "transition.started"));
        // Cancelled inside the held onset's ONSET_TIMEOUT and before B is paused under the
        // new effect: only the forced onset can have put a 0 dB target in B's record.
        h.tick(20, &[]);
        h.tr.cancel(&t2, &mut h.g, &mut h.anim, h.now).unwrap();
        h.tick(40, &[]);
        assert!(
            (h.g.effective_gain_db(&b).unwrap() - 0.0).abs() < 1e-6,
            "B restored audible: {:?}",
            h.g.effective_gain_db(&b)
        );
    }

    /// Unconfirmed past [`ONSET_TIMEOUT`], the onset ramps anyway rather than holding
    /// the transition's `done` open forever.
    #[test]
    fn onset_timeout_ramps_anyway() {
        let mut h = H::new(&["V1"]);
        let _a = h.video(&["V1"], 10.0, 1.0);
        let t = h.start(req("/b.mkv", "frozen", "now", Some("fade")));
        let b = h.b_of(&t);
        h.observe(&b, "ready", PropValue::Bool(true));
        h.tick(16, &[(b.clone(), SourceEvent::Ready)]);
        let snap =
            h.g.ids_of(NodeKind::Source)
                .into_iter()
                .find(|s| get_str(&h.g, s, "kind") == "snapshot")
                .expect("snapshot");
        h.observe(&snap, "ready", PropValue::Bool(true));
        h.tick(16, &[]);
        h.tick(600, &[]); // handoff
        assert!(h.has(&t, "transition.handoff"));
        assert_eq!(h.anim.target_of(&path(&b, "gain.anticlick")), None);

        // No AudioFlowing ever arrives: past ONSET_TIMEOUT it ramps anyway.
        h.tick(200, &[]);
        assert_eq!(
            h.anim.target_of(&path(&b, "gain.anticlick")),
            Some(0.0),
            "timed out — ramps unconfirmed rather than holding forever"
        );
    }

    /// A video `kind` that mpv itself resolved to have
    /// **no audio track at all** (`has_audio` observed `false` — distinct from
    /// `no_audio`, our own request) must skip the onset wait entirely, exactly like a
    /// colour/image B — `b_has_audio` must be false for it, so `schedule_onset` never
    /// creates a `PendingOnset` in the first place. Before this fix, `b_has_audio` only
    /// checked `kind == "video" && !no_audio`, which is true here too — the ramp would
    /// have stayed `None` (held) until `ONSET_TIMEOUT` (150 ms) elapsed and a
    /// `transition.onset_timeout` warning fired, every single time, for a file that was
    /// never going to send `AudioFlowing` at all. The fix's evidence is the *absence* of
    /// that wait: unlike `onset_timeout_ramps_anyway` above (which needs a 200 ms tick to
    /// reach the same final state), this reaches it on the very same tick as handoff.
    #[test]
    fn b_has_audio_false_skips_onset_wait_entirely() {
        let mut h = H::new(&["V1"]);
        let _a = h.video(&["V1"], 10.0, 1.0);
        let t = h.start(req("/b.mkv", "frozen", "now", Some("fade")));
        let b = h.b_of(&t);
        h.observe(&b, "ready", PropValue::Bool(true));
        h.observe(&b, "has_audio", PropValue::Bool(false));
        h.tick(16, &[(b.clone(), SourceEvent::Ready)]);
        let snap =
            h.g.ids_of(NodeKind::Source)
                .into_iter()
                .find(|s| get_str(&h.g, s, "kind") == "snapshot")
                .expect("snapshot");
        h.observe(&snap, "ready", PropValue::Bool(true));
        h.tick(16, &[]);
        h.tick(600, &[]); // handoff — no further ticks needed before the assertions below
        assert!(h.has(&t, "transition.handoff"));
        assert!(!h.bool(&b, "paused"), "B un-paused at handoff");
        assert_eq!(
            h.anim.target_of(&path(&b, "gain.anticlick")),
            Some(0.0),
            "no audio track: the ramp is scheduled immediately, same tick as handoff — \
             never held behind a PendingOnset waiting for AudioFlowing"
        );
        h.tick(ANTICLICK.as_millis() as u64 + 1, &[]);
        assert!(
            h.has(&t, "transition.done"),
            "done must not wait on an onset that was never scheduled"
        );
    }

    /// `full-live`/`reveal` un-pause B at `Running`'s very start (effect duration
    /// ahead as lead time) — the same held-onset treatment applies there too.
    #[test]
    fn full_live_onset_waits_for_audio_flowing() {
        let mut h = H::new(&["V1"]);
        let _a = h.video(&["V1"], 10.0, 1.0);
        let t = h.start(req("/b.mkv", "full-live", "now", Some("fade")));
        let b = h.b_of(&t);
        h.observe(&b, "ready", PropValue::Bool(true));
        h.tick(16, &[(b.clone(), SourceEvent::Ready)]);
        assert!(h.has(&t, "transition.started"));
        assert!(!h.bool(&b, "paused"), "un-paused immediately at Running");
        assert_eq!(gain_db(&h.g, &b, "xfade"), SILENT_DB);
        assert_eq!(h.anim.target_of(&path(&b, "gain.xfade")), None);

        h.tick(5, &[(b.clone(), SourceEvent::AudioFlowing)]);
        assert_eq!(h.anim.target_of(&path(&b, "gain.xfade")), Some(0.0));
    }

    /// Requirement #2: A's hold-then-pause (reveal/frozen) must not pause until
    /// its anticlick ramp has settled — `ANTICLICK` elapsing alone is not enough; the extra
    /// `AUDIO_SETTLE_TAIL` must pass too.
    #[test]
    fn a_pause_waits_for_audio_settle_tail() {
        let mut h = H::new(&["V1"]);
        let a = h.video(&["V1"], 10.0, 1.0);
        let t = h.start(req("/b.mkv", "reveal", "now", Some("fade")));
        let b = h.b_of(&t);
        h.observe(&b, "ready", PropValue::Bool(true));
        h.tick(16, &[(b.clone(), SourceEvent::Ready)]);
        let snap =
            h.g.ids_of(NodeKind::Source)
                .into_iter()
                .find(|s| get_str(&h.g, s, "kind") == "snapshot")
                .expect("snapshot");
        h.observe(&snap, "ready", PropValue::Bool(true));
        h.tick(16, &[]); // Running begins (t0 = now = 32 ms)
        assert!(h.has(&t, "transition.started"));

        h.tick(31, &[]); // now = 63: past the 30 ms ramp, before the settle tail (+15 ms)
        assert_eq!(gain_db(&h.g, &a, "anticlick"), SILENT_DB, "ramp is done");
        assert!(
            !h.bool(&a, "paused"),
            "must not pause until the settle tail elapses too"
        );

        h.tick(20, &[]); // now = 83: past ANTICLICK + AUDIO_SETTLE_TAIL (77)
        assert!(h.bool(&a, "paused"), "settle tail elapsed: paused now");
    }

    /// A cut onto B swaps at t0 when A can't be heard — no anticlick ramp to wait for — and
    /// keeps the 30 ms ramp (swap at t0 + 30 ms) for an A that is audible or whose audio
    /// isn't known yet. Every shape of "no sound" the graph knows: no audio track, our own
    /// `no_audio`, a scene without sound objects, an image, a colour, muted, volume 0,
    /// auto-muted.
    #[test]
    fn cut_from_a_soundless_a_swaps_at_once() {
        type Shape = fn(&mut H, &str);
        fn set(h: &mut H, a: &str, prop: &str, v: PropValue) {
            h.g.set(&path(a, prop), v).unwrap();
        }
        let silent: [(&str, Shape); 8] = [
            ("no audio track", |h, a| {
                h.observe(a, "has_audio", PropValue::Bool(false))
            }),
            ("no_audio", |h, a| {
                set(h, a, "no_audio", PropValue::Bool(true))
            }),
            ("scene without sound", |h, a| {
                set(h, a, "kind", PropValue::Str("scene".into()));
                h.observe(a, "has_audio", PropValue::Bool(false));
            }),
            ("image", |h, a| {
                set(h, a, "kind", PropValue::Str("image".into()))
            }),
            ("colour", |h, a| {
                set(h, a, "kind", PropValue::Str("color".into()))
            }),
            ("muted", |h, a| {
                set(h, a, "gain.mute", PropValue::F64(SILENT_DB))
            }),
            ("volume 0", |h, a| {
                set(h, a, "gain.user", PropValue::F64(SILENT_DB))
            }),
            ("auto-muted", |h, a| {
                set(h, a, "gain.automute", PropValue::F64(SILENT_DB))
            }),
        ];
        let audible: [(&str, Shape); 4] = [
            ("audio not known yet", |_, _| {}),
            ("an audio track", |h, a| {
                h.observe(a, "has_audio", PropValue::Bool(true))
            }),
            ("scene with sound", |h, a| {
                set(h, a, "kind", PropValue::Str("scene".into()));
                h.observe(a, "has_audio", PropValue::Bool(true));
            }),
            ("quiet but not silent", |h, a| {
                set(h, a, "gain.user", PropValue::F64(-60.0))
            }),
        ];
        let cut = |shape: Shape| {
            let mut h = H::new(&["V1"]);
            let a = h.video(&["V1"], 10.0, 1.0);
            shape(&mut h, &a);
            let t = h.start(req("/b.mkv", "full-live", "now", None));
            let b = h.b_of(&t);
            h.observe(&b, "ready", PropValue::Bool(true));
            h.tick(16, &[(b.clone(), SourceEvent::Ready)]);
            assert!(h.has(&t, "transition.started"));
            (h, a, b)
        };
        for (what, shape) in silent {
            let (h, a, b) = cut(shape);
            assert_eq!(
                get_str(&h.g, "lay:V1:main", "content"),
                b,
                "{what}: B on screen at t0"
            );
            assert_eq!(
                h.anim.target_of(&path(&a, "gain.anticlick")),
                None,
                "{what}: no ramp on A"
            );
        }
        for (what, shape) in audible {
            let (mut h, a, b) = cut(shape);
            assert_eq!(
                get_str(&h.g, "lay:V1:main", "content"),
                a,
                "{what}: A still on screen while it ramps out"
            );
            assert_eq!(
                h.anim.target_of(&path(&a, "gain.anticlick")),
                Some(SILENT_DB),
                "{what}: A ramps to −96"
            );
            h.tick(ANTICLICK.as_millis() as u64, &[]);
            assert_eq!(
                get_str(&h.g, "lay:V1:main", "content"),
                b,
                "{what}: B on screen at t0 + 30 ms"
            );
        }
    }

    /// With nothing on any requested output there is no A to go from: the requested
    /// effect is dropped (a cut — B appears on its first frame, 30 ms audio ramp) and every
    /// event says so. Any A at all keeps the effect (the next test).
    #[test]
    fn effect_from_nothing_is_a_cut() {
        let mut h = H::new(&["V1", "V2"]);
        let t = h.start(req("/b.mkv", "full-live", "now", Some("fade")));
        let scheduled = h.events.iter().find_map(|e| match &e.kind {
            TransitionEventKind::Scheduled { effect_id, .. } => Some(effect_id.clone()),
            _ => None,
        });
        assert_eq!(scheduled, Some(None), "scheduled as a cut");
        let b = h.b_of(&t);
        h.observe(&b, "ready", PropValue::Bool(true));
        h.tick(16, &[(b.clone(), SourceEvent::Ready)]);
        let started = h.events.iter().find_map(|e| match &e.kind {
            TransitionEventKind::Started { effect_id, .. } => Some(effect_id.clone()),
            _ => None,
        });
        assert_eq!(started, Some(None), "started as a cut");
        assert!(h.g.ids_of(NodeKind::Effect).is_empty(), "no effect node");
        assert_eq!(get_str(&h.g, "lay:V1:main", "content"), b, "on screen at once");
        assert_eq!(get_str(&h.g, "lay:V2:main", "content"), b, "on every output");
        h.tick(40, &[]);
        assert!(h.has(&t, "transition.done"), "done after the 30 ms ramp");
    }

    /// A restored wallpaper that shows while B still loads is that switch's A: the effect asked for
    /// runs from it and it goes at the handoff; a cancel before that leaves it as it was. One that
    /// would only come once B is ready isn't shown.
    #[test]
    fn an_a_that_shows_while_b_loads_gets_the_effect() {
        for cancelled in [false, true] {
            let mut h = H::new(&["V1", "V2"]);
            let t = h.start(req("/b.mkv", "full-live", "now", Some("fade")));
            let b = h.b_of(&t);
            h.tick(16, &[]);
            assert!(h.tr.may_show_a("out:V1", "a", &h.g), "B loads");
            let a = h.video(&["V1", "V2"], 10.0, 2.0);
            for o in ["out:V1", "out:V2"] {
                h.tr.adopt_a(o, &a, &h.g);
            }
            h.tick(16, &[]);
            assert_eq!(get_str(&h.g, "lay:V1:main", "content"), a, "A shows while B loads");
            if cancelled {
                h.tr.cancel(&t, &mut h.g, &mut h.anim, h.now).unwrap();
                assert_eq!(get_str(&h.g, "lay:V2:main", "content"), a, "A stays");
                assert!(h.g.kind_of(&b).is_none() && !h.bool(&a, "paused"));
                continue;
            }
            h.observe(&b, "ready", PropValue::Bool(true));
            assert!(h.tr.may_show_a("out:V1", &a, &h.g), "it is the switch's A");
            assert!(!h.tr.may_show_a("out:V1", "late", &h.g), "B is next");
            h.tick(16, &[(b.clone(), SourceEvent::Ready)]);
            let started = h.events.iter().find_map(|e| match &e.kind {
                TransitionEventKind::Started { effect_id, .. } => Some(effect_id.clone()),
                _ => None,
            });
            assert_eq!(started, Some(Some("fade".to_string())));
            assert_eq!(h.g.ids_of(NodeKind::Effect).len(), 1, "one A, one effect");
            h.tick(520, &[(b.clone(), SourceEvent::AudioFlowing)]);
            for _ in 0..10 {
                h.tick(16, &[]);
            }
            assert_eq!(get_str(&h.g, "lay:V1:main", "content"), b);
            assert!(h.g.kind_of(&a).is_none(), "A is gone");
        }
    }

    /// The other side of that rule: an A on any requested output keeps the effect; after a
    /// stop-like empty the next one is from nothing again; a superseded first request leaves
    /// nothing, so its successor is from nothing too.
    #[test]
    fn effect_stays_with_any_a_and_superseding_from_nothing_stays_a_cut() {
        let mut h = H::new(&["V1", "V2"]);
        let _a = h.video(&["V1"], 10.0, 1.0); // V2 shows nothing
        let t = h.start(req("/b.mkv", "full-live", "now", Some("fade")));
        let eff = |h: &H, c: &CorrId| {
            h.events.iter().find_map(|e| match &e.kind {
                TransitionEventKind::Scheduled { effect_id, .. } if &e.corr == c => {
                    Some(effect_id.clone())
                }
                _ => None,
            })
        };
        assert_eq!(eff(&h, &t), Some(Some("fade".into())), "A on V1: the effect stays");

        let mut h = H::new(&["V1"]);
        let t1 = h.start(req("/b.mkv", "full-live", "now", Some("fade")));
        let t2 = h.start(req("/c.mkv", "full-live", "now", Some("fade")));
        assert!(h.has(&t1, "transition.cancelled"), "the first one was superseded");
        assert_eq!(eff(&h, &t2), Some(None), "still from nothing: a cut");
    }

    // ---- the layout a switch brings ----

    const LEFT: [f64; 6] = [0.0, 0.0, 1.0, 1.0, 2.0, 1.0];
    const RIGHT: [f64; 6] = [1.0, 0.0, 1.0, 1.0, 2.0, 1.0];
    const ABOVE: [f64; 6] = [0.0, 0.0, 1.0, 1.0, 1.0, 2.0];
    const BELOW: [f64; 6] = [0.0, 1.0, 1.0, 1.0, 1.0, 2.0];

    fn part(v: [f64; 6]) -> PropValue {
        PropValue::List(v.to_vec())
    }

    impl H {
        /// Output `o`'s `span`.
        fn span(&self, o: &str) -> PropValue {
            self.g.get(&path(&format!("out:{o}"), "span")).unwrap()
        }

        fn fit(&self, o: &str) -> String {
            get_str(&self.g, &format!("lay:{o}:main"), "fit")
        }

        fn put(&mut self, o: &str, span: PropValue, fit: &str) {
            self.g.set(&path(&format!("out:{o}"), "span"), span).unwrap();
            let at = path(&format!("lay:{o}:main"), "fit");
            self.g.set(&at, PropValue::Str(fit.into())).unwrap();
        }

        /// `corr`'s B has its first frame: its effect starts.
        fn run(&mut self, corr: &CorrId) {
            let b = self.b_of(corr);
            self.observe(&b, "ready", PropValue::Bool(true));
            self.tick(16, &[(b, SourceEvent::Ready)]);
            assert!(self.has(corr, "transition.started"), "{:?}", self.events);
        }

        /// `outputs.span`, as the runtime does it.
        fn say(&mut self, spans: Value) -> Option<CorrId> {
            let spans = crate::graph::typed_spans(spans.as_object().unwrap()).unwrap();
            let with = self.tr.respan(&spans, &self.g);
            for (o, v) in spans {
                if with.is_none() && self.g.kind_of(&o).is_some() {
                    self.g.set(&path(&o, "span"), v).unwrap();
                }
            }
            with
        }

        fn unplug(&mut self, o: &str) {
            let id = format!("out:{o}");
            self.g.destroy(&id).unwrap();
            self.tr.drop_output(&id, &mut self.g, &mut self.anim, self.now);
        }

        /// It stays, out of the switches on it (as the runtime's `regroup` does).
        fn leave(&mut self, o: &str) {
            self.tr.drop_output(&format!("out:{o}"), &mut self.g, &mut self.anim, self.now);
        }

        /// Plugged in with its remembered `span`; it joins what `like` shows.
        fn plug(&mut self, o: &str, span: [f64; 6], like: &str) {
            let id = format!("out:{o}");
            self.g.create(NodeKind::Output, Some(id.clone()), Map::new()).unwrap();
            self.g.set(&path(&id, "span"), part(span)).unwrap();
            self.tr.adopt_output(&id, &format!("out:{like}"), &mut self.g).unwrap();
        }

        /// How source `id` lies on `o`: its part, its fit, and whether its effect runs over `o` alone.
        fn lies(&mut self, id: &str, o: &str) -> (Option<crate::gfx::Span>, Fit, bool) {
            let f = self.tr.framings(&self.g);
            self.g.set_framings(f);
            let f = self.g.framing(&format!("out:{o}"), id);
            (f.span, f.fit, f.lone)
        }

        fn cancel(&mut self, corr: &CorrId) {
            self.tr.cancel(corr, &mut self.g, &mut self.anim, self.now).unwrap();
        }
    }

    fn relayout(outputs: &str, to: &str, spans: Value, fit: Option<&str>) -> Value {
        json!({"outputs": outputs, "to": {"path": to}, "effect_id": "fade", "duration_ms": 500,
               "spans": spans, "fit": fit})
    }

    /// An output unplugged before a relayout's effect or during it and back while it runs: the old
    /// picture lies there as it did, in its fit, the new one in the part it comes in; a cancel puts
    /// both back.
    #[test]
    fn an_output_back_mid_effect_keeps_the_old_pictures_place() {
        for went_before in [true, false] {
            let mut h = H::new(&["V1", "V2"]);
            let a = h.video(&["V1", "V2"], 30.0, 1.0);
            h.put("V1", part(LEFT), "fit");
            h.put("V2", part(RIGHT), "fit");
            let spans = json!({"V1": BELOW, "V2": ABOVE});
            let t = h.start(relayout("out:*", "/b.mkv", spans, Some("stretch")));
            let b = h.b_of(&t);
            if went_before {
                h.unplug("V2");
                h.run(&t);
                h.plug("V2", RIGHT, "V1");
            } else {
                h.run(&t);
                h.unplug("V2");
                h.plug("V2", ABOVE, "V1");
            }
            // alone as the effect started, V1 has it to itself: so has V2, or they'd run apart
            let old = |s: [f64; 6]| (crate::gfx::Span::from_list(&s), Fit::Fit, went_before);
            let new = |s: [f64; 6]| (crate::gfx::Span::from_list(&s), Fit::Stretch, false);
            assert_eq!(h.lies(&a, "V1"), old(LEFT), "{went_before}: the old one beside it");
            assert_eq!(h.lies(&a, "V2"), old(RIGHT), "{went_before}: the old one on it");
            assert_eq!(h.lies(&b, "V2"), new(ABOVE), "{went_before}: the new one on it");
            h.cancel(&t);
            assert_eq!((h.span("V1"), h.fit("V1")), (part(LEFT), "fit".into()), "{went_before}");
            assert_eq!((h.span("V2"), h.fit("V2")), (part(RIGHT), "fit".into()), "{went_before}");
        }
    }

    /// The screens rearranged while a relayout runs and one of its outputs is unplugged: neither
    /// its cancel nor its end puts another part over the one said for that output.
    #[test]
    fn parts_said_for_an_absent_output_outlast_a_cancel() {
        for ends in [false, true] {
            for went_before in [false, true] {
                let what = format!("ends: {ends}, went before: {went_before}");
                let mut h = H::new(&["V1", "V2"]);
                h.video(&["V1", "V2"], 30.0, 1.0);
                h.put("V1", part(LEFT), "fill");
                h.put("V2", part(RIGHT), "fill");
                let spans = json!({"V1": RIGHT, "V2": LEFT});
                let t = h.start(relayout("out:*", "/b.mkv", spans, None));
                if went_before {
                    h.unplug("V2");
                    h.run(&t);
                } else {
                    h.run(&t);
                    h.unplug("V2");
                }
                assert_eq!(h.say(json!({"V1": ABOVE, "V2": BELOW})), None, "{what}: set now");
                if ends {
                    h.tick(600, &[]);
                    assert!(h.has(&t, "transition.handoff"), "{what}");
                } else {
                    h.cancel(&t);
                }
                let due = h.tr.take_due_spans();
                assert!(due.is_empty(), "{what}: {due:?} over V2's");
                assert_eq!(h.span("V1"), part(ABOVE), "{what}");
            }
        }
    }

    /// Two screens leave one picture across three by a switch of their own each; the second
    /// starts first. It says how every screen lies once both are gone, so the first brings none of
    /// the parts it was asked for with before; until that one starts, the old picture keeps its
    /// place on its screen. A snapshot in between has each picture in its own part.
    #[test]
    fn a_newer_switchs_parts_outlast_an_older_one_that_starts_later() {
        let third = |i: u32| [i as f64, 0.0, 1.0, 1.0, 3.0, 1.0];
        let mut h = H::new(&["V1", "V2", "V3"]);
        let a = h.video(&["V1", "V2", "V3"], 30.0, 1.0);
        for (i, o) in ["V1", "V2", "V3"].into_iter().enumerate() {
            h.put(o, part(third(i as u32)), "fill");
        }
        let first = json!({"V1": null, "V2": LEFT, "V3": RIGHT});
        let t1 = h.start(relayout("out:V1", "/b.mkv", first, None));
        let second = json!({"V1": null, "V2": null, "V3": null});
        let t2 = h.start(relayout("out:V2", "/c.mkv", second, None));
        h.run(&t2);
        assert_eq!(h.span("V2"), PropValue::Null);
        assert_eq!(h.span("V3"), PropValue::Null);
        assert_eq!(h.span("V1"), part(third(0)), "still the old picture, where it was");
        let (b, c) = (h.b_of(&t1), h.b_of(&t2));
        assert_eq!(h.lies(&b, "V1"), (None, Fit::Fill, false), "made for its own place");
        let s = crate::snapshot::capture(&crate::snapshot::Capture {
            graph: &h.g,
            anim: &h.anim,
            setting_anim: &Animator::new(),
            transitions: &h.tr.status(),
            parked: None,
            remembered: &BTreeMap::new(),
            pending: &BTreeMap::new(),
            standby: &BTreeMap::new(),
        });
        for (o, src) in [("V1", &b), ("V2", &c), ("V3", &a)] {
            assert_eq!(s.outputs[o].content.as_ref(), Some(src), "{o}");
            assert!(!s.outputs[o].props.contains_key("span"), "{o}: {:?}", s.outputs[o]);
        }
        h.run(&t1);
        for o in ["V1", "V2", "V3"] {
            assert_eq!(h.span(o), PropValue::Null, "{o}, the first started too");
        }

        // The second one's screen unplugged before it starts: its word on the others holds too.
        let mut h = H::new(&["V1", "V2", "V3"]);
        h.video(&["V1", "V2", "V3"], 30.0, 1.0);
        h.put("V1", part(third(0)), "fill");
        let first = json!({"V1": null, "V2": LEFT, "V3": RIGHT});
        let t1 = h.start(relayout("out:V1", "/b.mkv", first, None));
        let second = json!({"V1": null, "V2": null, "V3": null});
        h.start(relayout("out:V2", "/c.mkv", second, None));
        h.unplug("V2");
        assert_eq!(h.span("V1"), part(third(0)), "the old picture stays until the first starts");
        h.run(&t1);
        assert_eq!(h.span("V1"), PropValue::Null, "the first started");
        assert_eq!(h.span("V3"), PropValue::Null, "no hole beside it");
        h.tick(600, &[]);
        let due = h.tr.take_due_spans();
        assert!(due.iter().all(|(_, v)| *v == PropValue::Null), "{due:?}");
    }

    /// The screens rearranged while a relayout waits for its picture: that comes in the new parts
    /// and the old one stays where it is; a switch that never comes leaves them due. While the
    /// switch moves nothing they are set at once, and hold as it starts.
    #[test]
    fn parts_said_while_a_switch_waits_are_its_pictures() {
        for cancelled in [false, true] {
            let (above, below) = (part(ABOVE), part(BELOW));
            let mut h = H::new(&["V1", "V2"]);
            let a = h.video(&["V1", "V2"], 30.0, 1.0);
            let spans = json!({"V1": LEFT, "V2": RIGHT});
            let t = h.start(relayout("out:*", "/b.mkv", spans, None));
            assert_eq!(h.say(json!({"V1": ABOVE, "V2": BELOW})), Some(t.clone()));
            assert_eq!(h.span("V1"), PropValue::Null, "not before it shows");
            let b = h.b_of(&t);
            let new = crate::gfx::Span::from_list(&ABOVE);
            assert_eq!(h.lies(&b, "V1"), (new, Fit::Fill, false), "made for that part");
            if cancelled {
                h.cancel(&t);
                let due = h.tr.take_due_spans();
                assert_eq!(due, [("out:V1".to_string(), above), ("out:V2".to_string(), below)]);
                continue;
            }
            h.run(&t);
            assert_eq!((h.span("V1"), h.span("V2")), (above.clone(), below.clone()));
            assert_eq!(h.lies(&a, "V1"), (None, Fit::Fill, false), "the old one still whole");
            h.cancel(&t);
            assert_eq!((h.span("V1"), h.span("V2")), (above, below), "the screens still lie so");
        }
        let mut h = H::new(&["V1", "V2"]);
        h.video(&["V1", "V2"], 30.0, 1.0);
        h.put("V1", part(LEFT), "fill");
        h.put("V2", part(RIGHT), "fill");
        let t = h.start(relayout("out:*", "/b.mkv", json!({"V1": LEFT, "V2": RIGHT}), None));
        assert_eq!(h.say(json!({"V1": ABOVE, "V2": BELOW})), None, "it moves nothing: now");
        h.run(&t);
        assert_eq!((h.span("V1"), h.span("V2")), (part(ABOVE), part(BELOW)), "not its older ones");
    }

    /// A program's `next` while its Play, which brings a layout, still loads: a switch of the same
    /// outputs with no word on the layout comes in the one the superseded switch was to bring; one
    /// of only some of them leaves it.
    #[test]
    fn a_switch_that_brings_no_layout_takes_over_the_superseded_ones() {
        for (outputs, taken) in [("out:*", true), ("out:V1", false)] {
            let mut h = H::new(&["V1", "V2"]);
            h.video(&["V1", "V2"], 30.0, 1.0);
            let spans = json!({"V1": LEFT, "V2": RIGHT});
            h.start(relayout("out:*", "/b.mkv", spans, Some("fit")));
            let bare = json!({"outputs": outputs, "to": {"path": "/c.mkv"}, "effect_id": "fade",
                              "duration_ms": 500});
            let t = h.start(bare);
            assert_eq!(h.span("V1"), PropValue::Null, "{outputs}: not before it shows");
            h.run(&t);
            let want = if taken {
                (part(LEFT), part(RIGHT), "fit".to_string())
            } else {
                (PropValue::Null, PropValue::Null, "fill".into())
            };
            assert_eq!((h.span("V1"), h.span("V2"), h.fit("V1")), want, "{outputs}");
        }
    }

    /// One picture across two screens still loads when one of them gets a wallpaper of its own,
    /// which leaves both whole; then the other's next comes in place of the first. The halves are
    /// gone, whichever of the two shows first.
    #[test]
    fn a_takeover_leaves_out_overruled_parts() {
        for own_first in [false, true] {
            let mut h = H::new(&["V1", "V2"]);
            h.video(&["V1", "V2"], 30.0, 1.0);
            let halves = json!({"V1": LEFT, "V2": RIGHT});
            h.start(relayout("out:*", "/b.mkv", halves, Some("stretch")));
            h.leave("V2");
            let whole = json!({"V1": null, "V2": null});
            let own = h.start(relayout("out:V2", "/c.mkv", whole, None));
            if own_first {
                h.run(&own);
            }
            let next = h.start(json!({"outputs": "out:V1", "to": {"path": "/d.mkv"},
                                      "effect_id": "fade", "duration_ms": 500}));
            h.run(&next);
            let now = |h: &H| (h.span("V1"), h.span("V2"), h.fit("V1"));
            let want = (PropValue::Null, PropValue::Null, "fill".to_string());
            assert_eq!(now(&h), want, "own first: {own_first}, the next shows");
            if !own_first {
                h.run(&own);
                assert_eq!(now(&h), want, "own first: {own_first}, both show");
            }
        }
    }

    /// An output that left a switch before its picture came has that one's part no more, nor from
    /// the next that takes the layout over; back in the switch in time, it has. One only unplugged
    /// keeps it.
    #[test]
    fn a_part_goes_with_an_output_that_leaves_the_switch() {
        for how in ["left", "came back", "unplugged"] {
            for taken_over in [false, true] {
                let what = format!("{how}, taken over: {taken_over}");
                let mut h = H::new(&["V1", "V2"]);
                h.video(&["V1", "V2"], 30.0, 1.0);
                let halves = json!({"V1": LEFT, "V2": RIGHT});
                let mut t = h.start(relayout("out:*", "/b.mkv", halves, None));
                if how == "unplugged" {
                    h.unplug("V2");
                } else {
                    h.leave("V2");
                }
                if how == "came back" {
                    h.tr.adopt_output("out:V2", "out:V1", &mut h.g).unwrap();
                }
                if taken_over {
                    let on = if how == "came back" { "out:*" } else { "out:V1" };
                    t = h.start(json!({"outputs": on, "to": {"path": "/c.mkv"},
                                       "effect_id": "fade", "duration_ms": 500}));
                }
                h.run(&t);
                assert_eq!(h.span("V1"), part(LEFT), "{what}");
                if how == "unplugged" {
                    h.tick(600, &[]);
                    let due = h.tr.take_due_spans();
                    assert_eq!(due, [("out:V2".to_string(), part(RIGHT))], "{what}");
                } else {
                    let back = how == "came back";
                    let want = if back { part(RIGHT) } else { PropValue::Null };
                    assert_eq!(h.span("V2"), want, "{what}");
                }
            }
        }
    }

    /// The screens rearranged while a relayout waits, which is cancelled once it started but before
    /// the new parts are set: a cut in its first 30 ms, or an output that is unplugged. They hold
    /// all the same.
    #[test]
    fn parts_said_and_not_set_yet_outlast_a_cancel() {
        for cut in [true, false] {
            let mut h = H::new(&["V1", "V2"]);
            h.video(&["V1", "V2"], 30.0, 1.0);
            let mut to = relayout("out:*", "/b.mkv", json!({"V1": LEFT, "V2": RIGHT}), None);
            if cut {
                to["effect_id"] = Value::Null;
            }
            let t = h.start(to);
            assert_eq!(h.say(json!({"V1": ABOVE, "V2": BELOW})), Some(t.clone()));
            if !cut {
                h.unplug("V2");
            }
            h.run(&t);
            let v1 = if cut { PropValue::Null } else { part(ABOVE) };
            assert_eq!(h.span("V1"), v1, "cut: {cut}, before the cancel");
            h.cancel(&t);
            let mut due = vec![("out:V2".to_string(), part(BELOW))];
            if cut {
                due.insert(0, ("out:V1".to_string(), part(ABOVE)));
            }
            assert_eq!(h.tr.take_due_spans(), due, "cut: {cut}");
            assert_eq!(h.span("V1"), v1, "cut: {cut}, what is set holds");
        }
    }

    /// The screens rearranged while two switches wait, one per screen: the older one doesn't bring
    /// the parts it was asked for with, whether the newer one still waits or never comes.
    #[test]
    fn parts_said_reach_every_switch_that_waits() {
        for newer_goes in [false, true] {
            let mut h = H::new(&["V1", "V2"]);
            h.video(&["V1", "V2"], 30.0, 1.0);
            let halves = json!({"V1": LEFT, "V2": RIGHT});
            let older = h.start(relayout("out:V1", "/b.mkv", halves.clone(), None));
            let newer = h.start(relayout("out:V2", "/c.mkv", halves, None));
            let said = h.say(json!({"V1": ABOVE, "V2": BELOW}));
            assert_eq!(said, Some(newer.clone()));
            if newer_goes {
                h.cancel(&newer);
            }
            h.run(&older);
            let now = (h.span("V1"), h.span("V2"));
            assert_eq!(now, (part(ABOVE), part(BELOW)), "the newer goes: {newer_goes}");
        }
    }
}
