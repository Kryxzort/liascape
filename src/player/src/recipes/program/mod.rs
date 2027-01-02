//! Programs (spec §4.2 "Program", §4.3 "Video-end-aligned advance"): a rotation is a graph
//! node `prog:<name>` whose settings are live properties; this recipe reads it and, on the
//! player clock, requests `transition`s on its outputs — which item, which effect, when. It
//! never renders and never touches a source.
//!
//! - [`rule`] — the per-item play rules (minimum / maximum / scene timing) and the
//!   countdown's retime (pure).
//! - [`order`] — the play order: cycles, shuffle, history, random, reorder (pure, seeded).
//! - [`pick`] — the effect / duration / method of one switch (pure, seeded).
//! - [`store`] — `program.json` (configuration + order) and the snapshot's dynamic half.
//! - [`resume`] — per-playlist resume points and the playlist start rules.

pub mod order;
pub mod pick;
pub mod resume;
pub mod rule;
pub mod store;

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::anim::PropPath;
use crate::graph::{ApiError, Graph, ProgramItem, PropValue};
use crate::log::{self, CorrId, Level};
use crate::recipes::transition::{Align, TransitionEvent, TransitionEventKind, TransitionReq};
use crate::sources::SourceEvent;

pub use order::{Order, Step, StepWhy};
pub use pick::{Pick, TransitionCfg};
pub use resume::KeyMove;
pub use rule::{ItemRule, NEVER_MS, PlayKind};

/// A small seedable RNG (SplitMix64): a program's shuffles, random picks and effect picks
/// are reproducible from its `seed` (tests pin it). Not for anything secret.
#[derive(Debug, Clone)]
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed)
    }

    /// Where the sequence is: `Rng::new(state)` goes on from here (kept in the snapshot, so
    /// a restarted player's shuffles and picks carry on instead of replaying from `seed`).
    pub fn state(&self) -> u64 {
        self.0
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// Uniform in `0..n` (`n > 0`; `0` for `n == 0`), without modulo bias.
    pub fn below(&mut self, n: usize) -> usize {
        if n <= 1 {
            return 0;
        }
        let n = n as u64;
        let zone = u64::MAX - (u64::MAX % n);
        loop {
            let x = self.next_u64();
            if x < zone {
                return (x % n) as usize;
            }
        }
    }

    /// Fisher–Yates.
    pub fn shuffle<T>(&mut self, xs: &mut [T]) {
        for i in (1..xs.len()).rev() {
            let j = self.below(i + 1);
            xs.swap(i, j);
        }
    }
}

// ---------------------------------------------------------------- the program nodes

/// The failure ladder (designer call 8): the backoff after the n-th switch failure in a row,
/// then 30 s for as long as failures continue. A handoff resets it.
pub const BACKOFF_MS: [u64; 6] = [1000, 2000, 4000, 8000, 16000, 30000];

/// While parked under `while_parked: rotate`, a program switches no sooner than this after
/// its last commit: a parked switch commits at once (nothing to wait for), so a rule that
/// is reached at once (an image with minimum 0) would otherwise switch every tick. The
/// backend's tick polled ≤ 1 s apart.
pub const PARKED_MIN_PLAY_MS: f64 = 1000.0;

/// What a program is doing (`prog:<id>.phase`, `state.programs[].phase`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProgPhase {
    /// Nothing played yet (or what plays isn't one of its items): waits for a verb.
    Idle,
    Playing,
    /// A video held below its minimum play time (the request goes in during the loop that
    /// reaches it).
    Holding,
    /// An end-of-video switch is requested (`align: end`) and waits for A's end.
    Armed,
    /// A switch is requested and not started yet.
    Switching,
    /// Failed switches in a row: waiting out the backoff.
    Backoff,
    /// No output exists: the program's item is parked.
    Parked,
    /// Nothing playable.
    Empty,
}

impl ProgPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            ProgPhase::Idle => "idle",
            ProgPhase::Playing => "playing",
            ProgPhase::Holding => "holding",
            ProgPhase::Armed => "armed",
            ProgPhase::Switching => "switching",
            ProgPhase::Backoff => "backoff",
            ProgPhase::Parked => "parked",
            ProgPhase::Empty => "empty",
        }
    }
}

/// One program as `state.programs[]` reports it (the `programs` probe adds each item's
/// flags).
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
pub struct ProgramStatus {
    pub id: String,
    pub phase: ProgPhase,
    /// What plays (its item path), `null` before the first play.
    pub path: Option<String>,
    /// Its place in `items` (−1 = none).
    pub index: i64,
    /// The switch requested (armed or in flight): its path.
    pub next: Option<String>,
    /// That switch's transition corr.
    pub corr: Option<String>,
    pub armed_align: Option<Align>,
    /// How many items.
    pub items: usize,
    /// The play order (a shuffle cycle's order when shuffled).
    pub order: Vec<String>,
    pub history: Vec<String>,
    pub history_index: usize,
    /// What successive nexts play from here, in order, to the cycle's end ([`Order::upcoming`]): the quick switcher's
    /// right-hand side.
    pub upcoming: Vec<String>,
    /// Whether `program.prev` would switch (the history reaches back — counting a switch still on its way,
    /// where the verb goes on from): `false` = previous is a no-op and must not lift a user pause.
    pub can_prev: bool,
    pub played_ms: f64,
    pub remaining_ms: f64,
    pub backoff_ms: u64,
    pub failures: u32,
    pub last_effect: Option<String>,
    /// Items marked broken (a broken scene): passed over from then on.
    pub broken: Vec<String>,
    /// `keep`: the rotation holds the current item (it loops).
    pub keep: bool,
}

/// `program.created` / `program.destroyed` / `program.empty`.
#[derive(Serialize, schemars::JsonSchema)]
pub struct ProgramIdEvent {
    pub id: String,
}

/// `program.current`: what a program plays now.
#[derive(Serialize, schemars::JsonSchema)]
pub struct ProgramCurrentEvent {
    pub id: String,
    pub index: i64,
    pub path: String,
    pub from: Option<String>,
    pub reason: &'static str,
    pub corr: Option<String>,
    pub resumed: bool,
    /// The rotation clock when it happened.
    pub at_ms: f64,
    /// The source node that shows it.
    pub source: Option<String>,
    /// That source's kind (`video` / `scene` / …), when the switch put it there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_kind: Option<String>,
}

/// `program.failed`: an item failed; the program backs off and skips it.
#[derive(Serialize, schemars::JsonSchema)]
pub struct ProgramFailedEvent {
    pub id: String,
    pub path: String,
    pub reason: String,
    pub backoff_ms: u64,
    pub failures: u32,
}

/// What `program.play` / `next` / `prev` / `random` reply.
#[derive(Debug, Clone, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgramVerbResult {
    /// The switch's transition corr; null = nothing to do (or it kept playing).
    pub corr: Option<String>,
    /// The item it switches to (or keeps playing), else null.
    pub path: Option<String>,
    /// Its place in `items` (−1 = none).
    pub index: i64,
    /// It plays on from the playlist's saved resume point (or never stopped).
    pub resumed: bool,
}

impl ProgramVerbResult {
    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

/// What `program.rekey` replies.
#[derive(Debug, Clone, PartialEq, Serialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProgramRekeyResult {
    /// The last move applied, now or before.
    pub applied_seq: u64,
    /// How many of the moves were news (the rest were applied before); with `id` and `key`, 1
    /// when the program had another key.
    pub applied: u32,
}

/// A program's configuration, read from its node's settable props.
#[derive(Debug, Clone, PartialEq)]
pub struct ProgCfg {
    pub outputs: String,
    pub items: Vec<ProgramItem>,
    pub defaults: Map<String, Value>,
    pub shuffle: bool,
    /// `mode: on_end` ("Switch when video ends"); `false` = the plain timer.
    pub on_end: bool,
    pub interval_ms: u64,
    pub max_ms: u64,
    pub separate_scenes: bool,
    pub scenes_after_ms: u64,
    pub transition: TransitionCfg,
    pub seed: u64,
    /// `while_parked: hold` — both clocks stop while no output shows the item.
    pub hold_parked: bool,
    /// The playlist's identity (its resume point's key; "" = none).
    pub key: String,
    /// `start_mode: resume` ("When the playlist starts again": resume where it left off).
    pub start_resume: bool,
    /// `keep` ("keep playing this one"): no rotation rule fires; the current item loops.
    pub keep: bool,
}

impl ProgCfg {
    /// The node's props (already schema-checked by the graph).
    pub fn read(g: &Graph, id: &str) -> Option<ProgCfg> {
        let props: BTreeMap<String, PropValue> = g.props_of(id)?.into_iter().collect();
        let s = |k: &str| match props.get(k) {
            Some(PropValue::Str(s)) => s.clone(),
            _ => String::new(),
        };
        let ms = |k: &str| match props.get(k) {
            Some(PropValue::F64(f)) => f.max(0.0).round() as u64,
            Some(PropValue::I64(i)) => (*i).max(0) as u64,
            _ => 0,
        };
        let map = |k: &str| match props.get(k) {
            Some(PropValue::Map(m)) => m.clone(),
            _ => Map::new(),
        };
        Some(ProgCfg {
            outputs: s("outputs"),
            items: match props.get("items") {
                Some(PropValue::Items(v)) => v.clone(),
                _ => Vec::new(),
            },
            defaults: map("defaults"),
            shuffle: s("order") == "shuffle",
            on_end: s("mode") != "timer",
            interval_ms: ms("interval_ms"),
            max_ms: ms("max_ms"),
            separate_scenes: !matches!(props.get("separate_scenes"), Some(PropValue::Bool(false))),
            scenes_after_ms: ms("scenes_after_ms"),
            transition: TransitionCfg::from_map(&map("transition")).unwrap_or_default(),
            seed: match props.get("seed") {
                Some(PropValue::I64(i)) => *i as u64,
                _ => 0,
            },
            hold_parked: s("while_parked") == "hold",
            key: s("key"),
            start_resume: s("start_mode") == "resume",
            keep: matches!(props.get("keep"), Some(PropValue::Bool(true))),
        })
    }

    pub fn paths(&self) -> Vec<String> {
        self.items.iter().map(|i| i.path.clone()).collect()
    }
}

/// A rotation's play clock: the rotation clock's advance since the last tick
/// (`Runtime::rotation_now` — monotonic, `CLOCK_MONOTONIC`-based, so it excludes suspend,
/// and every paused interval excised, a still-frame effect's included). Play time and the
/// countdown add exactly this; a wall-clock jump never reaches them.
#[derive(Debug, Clone, Default)]
pub struct PlayClock {
    last: Option<Duration>,
}

impl PlayClock {
    /// The player-clock time since the previous call (zero on the first).
    pub fn advance(&mut self, now: Duration) -> Duration {
        let d = self.last.map(|l| now.saturating_sub(l)).unwrap_or_default();
        self.last = Some(now);
        d
    }
}

/// Why a program switched (`program.current.reason`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reason {
    Play,
    Timer,
    End,
    Max,
    ScenesAfter,
    Next,
    Prev,
    Random,
    Broken,
    Vram,
    /// `player.vram_low_mode` `switch`: the next item that fits the free video memory
    /// ([`Programs::vram_next`]).
    LowVram,
    FailedSkip,
    Items,
    /// An output joined the program's group while none showed it: its current item goes back
    /// on ([`Programs::rejoin`]).
    Rejoin,
}

impl Reason {
    pub fn as_str(self) -> &'static str {
        match self {
            Reason::Play => "play",
            Reason::Timer => "timer",
            Reason::End => "end",
            Reason::Max => "max",
            Reason::ScenesAfter => "scenes_after",
            Reason::Next => "next",
            Reason::Prev => "prev",
            Reason::Random => "random",
            Reason::Broken => "broken",
            Reason::Vram => "vram",
            Reason::LowVram => "low_vram",
            Reason::FailedSkip => "failed_skip",
            Reason::Items => "items",
            Reason::Rejoin => "rejoin",
        }
    }
}

/// Where a program's item can be seen ([`Programs::tick`]): the runtime's answer for its
/// `outputs` alias.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetState {
    /// An output of its set shows it.
    Shown,
    /// Outputs exist, none in its set (its group emptied): both clocks and every rule stand,
    /// whatever `while_parked` says, until an output joins ([`Programs::rejoin`]).
    Empty,
    /// No output at all. `owner`: its item is the parked wallpaper — `while_parked` applies;
    /// any other program holds like [`SetState::Empty`].
    Parked { owner: bool },
}

/// What [`Programs::vram_next`] found for a program.
#[derive(Debug)]
pub enum VramNext {
    /// It can't tell yet: a switch is on its way or its effect runs.
    NotYet,
    /// It doesn't rotate (one item, kept, not playing) or shows none of the held sources.
    NoRotation,
    /// It rotates, but no other item fits; the path it shows.
    NothingFits(String),
    /// It goes on to `to`, leaving `from`.
    Switch {
        from: String,
        to: String,
        acts: Vec<ProgramAction>,
    },
}

/// An action the runtime runs for a program (never a second code path: `Start` goes through
/// `Transitions::start`, or `Runtime::transition_parked` with no output).
#[derive(Debug)]
pub enum ProgramAction {
    /// Request this switch; the runtime reports its corr back ([`Programs::on_requested`]).
    Start {
        id: String,
        req: TransitionReq,
        step: Step,
        reason: Reason,
    },
    /// Cancel a pre-Running switch (the abort restores A's loop).
    Cancel { corr: CorrId },
}

/// A switch requested and not started yet.
#[derive(Debug, Clone)]
struct Pending {
    /// `None` until the runtime reports it ([`Programs::on_requested`]).
    corr: Option<CorrId>,
    /// B's source, reported with `corr`.
    b: Option<String>,
    step: Step,
    reason: Reason,
    align: Align,
    /// A resumed start: the play time and countdown B starts with (`None` = 0 and a full
    /// interval).
    resume: Option<(f64, Option<f64>)>,
    /// The key of the playlist it plays an item of ([`Prog::playing_key`] once it starts): the
    /// program's own when it was planned, which another playlist loaded meanwhile may have left.
    key: String,
}

impl Pending {
    /// The play time and countdown its item starts with, under a timer of `interval_ms`.
    fn clocks(&self, interval_ms: u64) -> (f64, f64) {
        let (played, remaining) = self.resume.unwrap_or((0.0, None));
        (played, remaining.unwrap_or(interval_ms as f64))
    }
}

/// One program's live state.
#[derive(Debug)]
struct Prog {
    cfg: ProgCfg,
    /// Paths with `skip: true`.
    skips: BTreeSet<String>,
    order: Order,
    rng: Rng,
    /// A play happened and the program follows what it shows.
    started: bool,
    /// The source showing the current item (B of the last committed switch).
    cur_src: Option<String>,
    /// The committed switch while its effect runs (until its handoff).
    running: Option<CorrId>,
    pending: Option<Pending>,
    /// An armed switch cancelled by a live edit (a new minimum or transition): the next
    /// arm goes to this same B.
    rearm: Option<Step>,
    /// A video held below its minimum (`program.held` logged).
    held: bool,
    clock: PlayClock,
    played_ms: f64,
    remaining_ms: f64,
    last_effect: Option<String>,
    failures: u32,
    backoff_ms: u64,
    /// The backoff's end and the reason the switch after it gets.
    backoff_until: Option<Duration>,
    /// What failed was an armed switch (`align: end`), and the item it waited on plays on: after the
    /// backoff the rules take the next one at that item's end, never the ladder mid-video.
    armed_failed: bool,
    /// The wallpaper that came back where this program's item never showed (`Runtime::skipped`):
    /// what its outputs show then is no other client's switch, for as long as it does.
    stand_in: Option<String>,
    /// Items whose switch failed (passed over until the items change, or every item failed).
    failed: BTreeSet<String>,
    /// Items whose source broke (a broken scene; passed over from then on).
    broken: BTreeSet<String>,
    /// Some item it can still play is a scene ([`Prog::refresh_scenes`]): the spare scene
    /// worker's "a scene is coming" (`Programs::rotation_scenes`).
    has_scene: bool,
    empty_logged: bool,
    parked: bool,
    /// A broken current item seen while the program was frozen or a switch was on its way, with that
    /// item's source: it moves on once neither is so, if that source is still current.
    broke_held: Option<(Reason, Option<String>)>,
    /// A broken current item seen with nothing else to play, with that item's source (its error comes
    /// once, and it has no end to wait for): the rules move on as soon as something can play.
    stuck: Option<(Reason, Option<String>)>,
    /// The play order changed by itself (a cycle's reshuffle): `program.json` is due.
    def_changed: bool,
    /// The key whose playlist plays now (set by a play and by each item's start). It isn't
    /// `cfg.key` between another playlist's load and the start of an item of it: the old one's
    /// point was put at the load, and what plays is no place of the new one
    /// ([`Programs::put_point`]).
    playing_key: Option<String>,
    /// The `seq` of the last rename (`program.rekey`) its key was checked against: an older move
    /// is about a playlist that had this name before, never this one.
    key_seq: u64,
    /// Where the next requested B starts (a resumed start), seconds.
    start_position: Option<f64>,
}

fn no_program(id: &str) -> ApiError {
    ApiError {
        code: "no_such_node",
        message: format!("no program {id:?}"),
        hint: "`liascape-player ctl state` lists the programs (`state.programs`)".to_string(),
    }
}

fn empty_program(id: &str) -> ApiError {
    ApiError {
        code: "unsupported",
        message: format!("empty program {id:?}: it has no items"),
        hint: "set its items (`set prog:<name>.items`); `liascape-player ctl probe \
               '{\"name\":\"programs\"}'` shows each program"
            .to_string(),
    }
}

fn src_str(g: &Graph, id: &str, prop: &str) -> String {
    match g.get(&PropPath(format!("{id}.{prop}"))) {
        Ok(PropValue::Str(s)) => s,
        _ => String::new(),
    }
}

fn src_f64(g: &Graph, id: &str, prop: &str) -> Option<f64> {
    match g.get(&PropPath(format!("{id}.{prop}"))) {
        Ok(PropValue::F64(f)) => Some(f),
        Ok(PropValue::I64(i)) => Some(i as f64),
        _ => None,
    }
}

/// What the source plays, for its rule: the graph's `kind`
/// (the live source corrects an image's), else the path's extension.
fn play_kind(g: &Graph, src: &str) -> PlayKind {
    match src_str(g, src, "kind").as_str() {
        "scene" => PlayKind::Scene,
        "image" | "color" | "snapshot" => PlayKind::Image,
        "video" if crate::sources::mpv::infer_kind(&src_str(g, src, "path")) == "image" => {
            PlayKind::Image
        }
        _ => PlayKind::Video,
    }
}

/// What is left of the source's current loop, wall clock at its speed (ms); `None` = no
/// end known yet (`LiascapePlayerMedia.TimeRemaining`).
fn loop_remaining_ms(g: &Graph, src: &str) -> Option<u64> {
    let dur = src_f64(g, src, "duration").filter(|d| *d > 0.0)?;
    let tp = src_f64(g, src, "time_pos").unwrap_or(0.0);
    let speed = src_f64(g, src, "speed").filter(|s| *s > 0.0).unwrap_or(1.0);
    Some((((dur - tp).max(0.0) / speed) * 1000.0) as u64)
}

impl Prog {
    fn new(cfg: ProgCfg) -> Prog {
        let skips = cfg
            .items
            .iter()
            .filter(|i| i.skip)
            .map(|i| i.path.clone())
            .collect();
        let order = Order::new(cfg.paths(), 0, cfg.shuffle);
        let rng = Rng::new(cfg.seed);
        let mut p = Prog {
            cfg,
            skips,
            order,
            rng,
            started: false,
            cur_src: None,
            running: None,
            pending: None,
            rearm: None,
            held: false,
            clock: PlayClock::default(),
            played_ms: 0.0,
            remaining_ms: 0.0,
            last_effect: None,
            failures: 0,
            backoff_ms: 0,
            backoff_until: None,
            armed_failed: false,
            stand_in: None,
            failed: BTreeSet::new(),
            broken: BTreeSet::new(),
            has_scene: false,
            empty_logged: false,
            broke_held: None,
            stuck: None,
            parked: false,
            def_changed: false,
            playing_key: None,
            key_seq: 0,
            start_position: None,
        };
        p.refresh_scenes();
        p
    }

    /// Recompute [`Prog::has_scene`] after the items, the defaults, a skip or a broken mark
    /// changed: an item is a scene by its own `kind` prop, else the defaults' (the backend
    /// sends `kind: scene` with each scene item); skipped and broken ones never play. A failed
    /// mark doesn't count: it is cleared again when every item failed.
    fn refresh_scenes(&mut self) {
        self.has_scene = self.cfg.items.iter().any(|it| {
            self.is_scene(it) && !self.skips.contains(&it.path) && !self.broken.contains(&it.path)
        });
    }

    /// An item is a scene by its own `kind` prop, else the defaults'.
    fn is_scene(&self, it: &ProgramItem) -> bool {
        it.props
            .get("kind")
            .or_else(|| self.cfg.defaults.get("kind"))
            .and_then(Value::as_str)
            == Some("scene")
    }

    /// Something other than what plays can be switched to: with none, no rule moves it (a switch would
    /// only start it over). A current item that left the list goes on to the one left. Guards: the units
    /// `with_nothing_else_playable_the_current_item_stays`,
    /// `a_removed_item_goes_on_to_the_only_one_left`.
    fn can_rotate(&self, g: &Graph) -> bool {
        let shown = self.shown_path(g);
        self.cfg.items.iter().any(|i| i.path != shown && !self.skipped(&i.path))
    }

    /// The wallpaper on its outputs ("" with none): not the order's current item after an item asked for
    /// failed ([`Programs::play`] puts the order there first).
    fn shown_path(&self, g: &Graph) -> String {
        self.cur_src.as_deref().map(|s| src_str(g, s, "path")).unwrap_or_default()
    }

    fn index_of(&self, path: &str) -> i64 {
        self.cfg
            .items
            .iter()
            .position(|i| i.path == path)
            .map(|i| i as i64)
            .unwrap_or(-1)
    }

    fn phase(&self) -> ProgPhase {
        if !self.started {
            return ProgPhase::Idle;
        }
        if self.backoff_until.is_some() {
            return ProgPhase::Backoff;
        }
        if let Some(p) = &self.pending {
            return match p.align {
                Align::End => ProgPhase::Armed,
                Align::Now => ProgPhase::Switching,
            };
        }
        if self.empty_logged {
            return ProgPhase::Empty;
        }
        if self.parked {
            return ProgPhase::Parked;
        }
        if self.held {
            return ProgPhase::Holding;
        }
        ProgPhase::Playing
    }

    /// The order's next playable item (`None` = nothing playable: `program.empty` once). A
    /// stretch where every playable item failed logs `empty` and starts the ladder over them
    /// again (the backoff keeps it from spinning).
    fn plan_next(&mut self, id: &str, now: Duration) -> Option<Step> {
        self.plan_next_from(id, now, None)
    }

    /// [`Prog::plan_next`] for a switch nobody asked for: never to what shows already (it would start
    /// over), but to the next item after it. Guard: the unit `what_shows_is_passed_over_after_a_failed_play`.
    fn plan_other(&mut self, g: &Graph, id: &str, now: Duration) -> Option<Step> {
        let shown = self.shown_path(g);
        let step = self.plan_next(id, now)?;
        if step.path != shown {
            return Some(step);
        }
        if !self.can_rotate(g) {
            return None;
        }
        let (skips, broken, failed) = (&self.skips, &self.broken, &self.failed);
        let skip = |p: &str| p == shown || skips.contains(p) || broken.contains(p) || failed.contains(p);
        self.order.plan_next(&skip, &mut self.rng)
    }

    /// Whether `path` is passed over (`skip`, broken, failed).
    fn skipped(&self, path: &str) -> bool {
        self.skips.contains(path) || self.broken.contains(path) || self.failed.contains(path)
    }

    /// [`Prog::plan_next`], from the order as it will be once `after` commits (a switch
    /// still on its way: [`Order::plan_after`]).
    fn plan_next_from(&mut self, id: &str, now: Duration, after: Option<&Step>) -> Option<Step> {
        let (skips, broken, failed) = (&self.skips, &self.broken, &self.failed);
        let skip = |p: &str| skips.contains(p) || broken.contains(p) || failed.contains(p);
        let rng = &mut self.rng;
        let planned = match after {
            Some(prev) => self.order.plan_after(prev, |o| o.plan_next(&skip, rng)),
            None => self.order.plan_next(&skip, rng),
        };
        if let Some(s) = planned {
            return Some(s);
        }
        if !self.empty_logged {
            self.empty_logged = true;
            log::event(
                "program",
                Level::Warn,
                "program.empty",
                None,
                log::fields_of(&ProgramIdEvent { id: id.to_string() }),
            );
        }
        if !self.failed.is_empty() {
            // every playable item failed: retry them, at the ladder's pace
            self.failed.clear();
            if self.backoff_until.is_none() {
                self.armed_failed = false;
                self.backoff_until = Some(now + Duration::from_millis(self.backoff_ms.max(1000)));
            }
        }
        None
    }

    /// The rotation's next switch: the B of an armed switch a live edit cancelled (it is
    /// re-armed to the same B while it is still a playable item), else [`Prog::plan_next`].
    fn take_next(&mut self, g: &Graph, id: &str, now: Duration) -> Option<Step> {
        self.take_rearm().or_else(|| self.plan_other(g, id, now))
    }

    fn take_rearm(&mut self) -> Option<Step> {
        self.rearm.take().filter(|s| self.index_of(&s.path) >= 0 && !self.skipped(&s.path))
    }

    /// Cancel an armed (`align: end`, not started) switch; its step is returned so a
    /// live edit can re-arm it to the same B.
    fn cancel_armed(&mut self, id: &str, why: &str, acts: &mut Vec<ProgramAction>) -> Option<Step> {
        if !self.pending.as_ref().is_some_and(|p| p.align == Align::End) {
            return None;
        }
        let p = self.pending.take()?;
        log::event(
            "program",
            Level::Debug,
            "program.disarmed",
            p.corr.clone(),
            json!({ "id": id, "next": p.step.path, "why": why }),
        );
        if let Some(c) = p.corr {
            acts.push(ProgramAction::Cancel { corr: c });
        }
        self.held = false;
        Some(p.step)
    }

    /// B's create props (`defaults` ∪ the item's props, item wins; its path; `loop` while an
    /// on-end minimum may hold it) and the transition picked for it.
    fn request(
        &mut self,
        id: &str,
        step: &Step,
        align: Align,
        cut: bool,
        defaults_of: &dyn Fn(&str) -> Option<Map<String, Value>>,
    ) -> TransitionReq {
        let mut to = self.cfg.defaults.clone();
        if let Some(item) = self.cfg.items.iter().find(|i| i.path == step.path) {
            for (k, v) in &item.props {
                to.insert(k.clone(), v.clone());
            }
        }
        to.insert("path".into(), Value::String(step.path.clone()));
        if let Some(pos) = self.start_position.take().filter(|p| *p > 0.0) {
            to.insert("position".into(), json!(pos));
        }
        if self.cfg.on_end && self.cfg.interval_ms > 0 && self.cfg.items.len() > 1 {
            // a clip shorter than the minimum loops on until the loop that reaches it
            to.insert("loop".into(), Value::Bool(true));
        }
        let p = pick::pick(
            &self.cfg.transition,
            self.last_effect.as_deref(),
            defaults_of,
            &mut self.rng,
        );
        if let Some(e) = &p.picked {
            self.last_effect = Some(e.clone());
        }
        let (effect_id, params, duration_ms) = if cut {
            (None, Map::new(), 0)
        } else {
            (p.effect_id, p.params, p.duration_ms)
        };
        TransitionReq {
            outputs: self.cfg.outputs.clone(),
            to,
            effect_id,
            params,
            duration_ms,
            method: p.method,
            align,
            origin: format!("program:{id}"),
            spans: None,
            fit: None,
        }
    }

    fn start(
        &mut self,
        id: &str,
        step: Step,
        reason: Reason,
        align: Align,
        cut: bool,
        defaults_of: &dyn Fn(&str) -> Option<Map<String, Value>>,
    ) -> ProgramAction {
        let req = self.request(id, &step, align, cut, defaults_of);
        self.pending = Some(Pending {
            corr: None,
            b: None,
            step: step.clone(),
            reason,
            align,
            resume: None,
            key: self.cfg.key.clone(),
        });
        self.held = false;
        ProgramAction::Start {
            id: id.to_string(),
            req,
            step,
            reason,
        }
    }

    /// B became current: the step is committed, the play time starts at 0.
    fn commit(&mut self, id: &str, b: Option<String>, corr: &CorrId, g: &Graph, now: Duration) {
        let Some(p) = self.pending.take() else { return };
        let from = self.order.current().map(str::to_string);
        let path = p.step.path.clone();
        self.def_changed |= p.step.reshuffles() || self.playing_key.as_deref() != Some(p.key.as_str());
        (self.played_ms, self.remaining_ms) = p.clocks(self.cfg.interval_ms);
        self.playing_key = Some(p.key);
        self.order.commit(p.step);
        self.rearm = None;
        self.backoff_until = None; // an item plays: no failed one is left to move on from
        self.cur_src = b;
        self.held = false;
        self.empty_logged = false;
        self.started = true;
        log::event(
            "program",
            Level::Info,
            "program.current",
            Some(corr.clone()),
            log::fields_of(&ProgramCurrentEvent {
                id: id.to_string(),
                index: self.index_of(&path),
                from,
                reason: p.reason.as_str(),
                corr: Some(corr.0.clone()),
                resumed: p.resume.is_some(),
                at_ms: now.as_secs_f64() * 1000.0,
                source_kind: self.cur_src.as_deref().map(|s| src_str(g, s, "kind")),
                source: self.cur_src.clone(),
                path,
            }),
        );
    }

    /// What plays of the playlist keyed `from` (and an item of it on its way) is `to`'s from now
    /// on → whether it played it.
    fn plays_as(&mut self, from: &str, to: &str) -> bool {
        if let Some(x) = self.pending.as_mut().filter(|x| x.key == from) {
            x.key = to.to_string();
        }
        let plays = self.playing_key.as_deref() == Some(from);
        if plays {
            self.playing_key = Some(to.to_string());
        }
        plays
    }

    /// Where its playlist is now ([`resume::ResumePoint`]): `None` unless it plays an item.
    fn resume_point(&self, g: &Graph) -> Option<resume::ResumePoint> {
        if !self.started {
            return None;
        }
        let path = self.order.current()?.to_string();
        let (history, hist_idx) = self.order.history();
        let time_pos = self
            .cur_src
            .as_deref()
            // one restored but not playing yet (`--switch-follows` never opens it) is where it was
            // saved: its `time_pos` still reads 0. Guard: `tests/supervise.rs`
            // `a_skipped_playlist_keeps_its_resume_point`
            .and_then(|s| {
                let ready = matches!(g.get(&PropPath(format!("{s}.ready"))), Ok(PropValue::Bool(true)));
                src_f64(g, s, if ready { "time_pos" } else { "position" })
            })
            .unwrap_or(0.0);
        Some(resume::ResumePoint {
            program: String::new(), // the store's (`ResumeStore::put`)
            order: self.order.items().to_vec(),
            idx: self.order.index(),
            history: history.to_vec(),
            hist_idx,
            path,
            time_pos,
            played_ms: self.played_ms.max(0.0) as u64,
            remaining_ms: self.remaining_ms.max(0.0) as u64,
            countdown_ms: (!self.cfg.on_end).then_some(self.cfg.interval_ms),
            last_effect: self.last_effect.clone(),
            saved_unix_ms: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as u64),
        })
    }

    /// Its state for `snapshot.json`, which holds `shown` as what its outputs show. A switch on
    /// its way is saved there as its B: the program is then saved as that item's start
    /// ([`Prog::commit`]) will leave it, or a restore would find another item than its current
    /// one and leave the rotation idle. Guards: `tests/supervise.rs`
    /// `a_crash_while_a_timer_switch_loads_keeps_the_rotation`,
    /// `a_crash_while_a_next_loads_keeps_a_screens_shuffle`.
    fn snap(&self, id: &str, rev: u64, shown: Option<String>) -> store::ProgramSnap {
        let coming = self.pending.as_ref().filter(|x| x.b.is_some() && x.b == shown);
        let mut order = std::borrow::Cow::Borrowed(&self.order);
        let (mut played, mut remaining) = (self.played_ms, self.remaining_ms);
        if let Some(x) = coming {
            order.to_mut().commit(x.step.clone());
            (played, remaining) = x.clocks(self.cfg.interval_ms);
        }
        let (history, hi) = order.history();
        store::ProgramSnap {
            id: id.to_string(),
            rev,
            index: order.index(),
            history: history.to_vec(),
            history_index: hi,
            current_path: order.current().filter(|_| self.started).map(str::to_string),
            played_ms: played.round(),
            remaining_ms: remaining.round(),
            last_effect: self.last_effect.clone(),
            failures: self.failures,
            stand_in: self.started
                && coming.is_none()
                && shown.is_some()
                && shown == self.stand_in
                && shown != self.cur_src,
            broken: self.broken.iter().cloned().collect(),
            rng: Some(self.rng.state()),
            order: (order.items() != self.order.items()).then(|| order.items().to_vec()),
            playing_key: coming.map(|x| x.key.clone()),
        }
    }

    fn fail(&mut self, id: &str, path: &str, reason: &str, now: Duration) {
        self.armed_failed = self.pending.take().is_some_and(|p| p.align == Align::End);
        self.failures += 1;
        self.backoff_ms = BACKOFF_MS[(self.failures as usize - 1).min(BACKOFF_MS.len() - 1)];
        self.backoff_until = Some(now + Duration::from_millis(self.backoff_ms));
        self.failed.insert(path.to_string());
        log::event(
            "program",
            Level::Warn,
            "program.failed",
            None,
            log::fields_of(&ProgramFailedEvent {
                id: id.to_string(),
                path: path.to_string(),
                reason: reason.to_string(),
                backoff_ms: self.backoff_ms,
                failures: self.failures,
            }),
        );
    }

    fn mark_broken(&mut self, id: &str, path: &str, why: &str) {
        if self.broken.insert(path.to_string()) {
            self.refresh_scenes();
            log::event(
                "program",
                Level::Info,
                "program.skipped",
                None,
                json!({ "id": id, "path": path, "why": why }),
            );
        }
    }

    /// The source the program's first output shows now (`cur:<c>`).
    fn shown(&self, g: &Graph) -> Option<String> {
        let out = g.resolve(&self.cfg.outputs).into_iter().next()?;
        let c = out.strip_prefix("out:")?;
        g.resolve(&format!("cur:{c}")).into_iter().next()
    }

    fn set_observed(&self, id: &str, g: &mut Graph) {
        let path = self.order.current().filter(|_| self.started).unwrap_or("");
        let next = self
            .pending
            .as_ref()
            .map(|p| p.step.path.as_str())
            .unwrap_or("");
        let vals = [
            ("phase", PropValue::Str(self.phase().as_str().to_string())),
            (
                "index",
                PropValue::I64(if path.is_empty() {
                    -1
                } else {
                    self.index_of(path)
                }),
            ),
            ("path", PropValue::Str(path.to_string())),
            ("next_path", PropValue::Str(next.to_string())),
            ("played_ms", PropValue::F64(self.played_ms.round())),
            ("remaining_ms", PropValue::F64(self.remaining_ms.round())),
        ];
        for (k, v) in vals {
            let _ = g.set_observed_on(id, k, v);
        }
    }

    fn status(&self, id: &str) -> ProgramStatus {
        let (history, hi) = self.order.history();
        let path = self
            .order
            .current()
            .filter(|_| self.started)
            .map(str::to_string);
        ProgramStatus {
            id: id.to_string(),
            phase: self.phase(),
            index: path.as_deref().map(|p| self.index_of(p)).unwrap_or(-1),
            path,
            next: self.pending.as_ref().map(|p| p.step.path.clone()),
            corr: self
                .pending
                .as_ref()
                .and_then(|p| p.corr.as_ref())
                .map(|c| c.0.clone()),
            armed_align: self.pending.as_ref().map(|p| p.align),
            items: self.cfg.items.len(),
            order: self.order.items().to_vec(),
            history: history.to_vec(),
            history_index: hi,
            upcoming: self.order.upcoming(&|p| self.skipped(p)),
            can_prev: match self.pending.as_ref().filter(|x| x.align == Align::Now) {
                Some(prev) => {
                    self.order.plan_after(&prev.step, |o| o.plan_back(&|x| self.skipped(x))).is_some()
                }
                None => self.order.plan_back(&|x| self.skipped(x)).is_some(),
            },
            played_ms: self.played_ms.round(),
            remaining_ms: self.remaining_ms.round(),
            backoff_ms: self.backoff_ms,
            failures: self.failures,
            last_effect: self.last_effect.clone(),
            broken: self.broken.iter().cloned().collect(),
            keep: self.cfg.keep,
        }
    }

    /// One tick of this program (see [`Programs::tick`]).
    #[allow(clippy::too_many_arguments)]
    fn tick(
        &mut self,
        id: &str,
        g: &mut Graph,
        tr_events: &[TransitionEvent],
        src_events: &[(String, SourceEvent)],
        now: Duration,
        state: SetState,
        foreign_busy: bool,
        replaced: bool,
        awaited: bool,
        held: bool,
        rejoining: bool,
        defaults_of: &dyn Fn(&str) -> Option<Map<String, Value>>,
    ) -> Vec<ProgramAction> {
        let mut acts = Vec::new();
        let mut dt = self.clock.advance(now).as_secs_f64() * 1000.0;
        let parked = state != SetState::Shown;
        self.parked = parked;
        // `while_parked: hold` (or a set that emptied, or another program's parked wallpaper):
        // both clocks and the rules stop until an output shows it again
        let frozen = match state {
            SetState::Shown => false,
            SetState::Parked { owner: true } => self.cfg.hold_parked,
            SetState::Empty | SetState::Parked { owner: false } => true,
        };
        if frozen {
            dt = 0.0;
        }
        let cur_before = self.cur_src.clone();

        // 1. the transitions' outcomes
        for ev in tr_events {
            let ours = self
                .pending
                .as_ref()
                .is_some_and(|p| p.corr.as_ref() == Some(&ev.corr));
            match &ev.kind {
                TransitionEventKind::Started { b, .. } if ours => {
                    self.commit(id, Some(b.id.clone()), &ev.corr, g, now);
                    self.running = Some(ev.corr.clone());
                }
                TransitionEventKind::Handoff { to, .. } => {
                    if ours {
                        // a missed `started` (cut short by a newer request)
                        self.commit(id, Some(to.clone()), &ev.corr, g, now);
                    }
                    if ours || self.running.as_ref() == Some(&ev.corr) {
                        self.running = None;
                        self.failures = 0;
                        self.backoff_ms = 0;
                    }
                }
                TransitionEventKind::Cancelled { reason } if ours => {
                    // another client's request or `cancel` (the program's own supersedes
                    // replace `pending` before their events arrive): A stays
                    self.pending = None;
                    self.held = false;
                    if !self.cfg.on_end {
                        self.remaining_ms = self.cfg.interval_ms as f64;
                    }
                    log::event(
                        "program",
                        Level::Debug,
                        "program.request_cancelled",
                        Some(ev.corr.clone()),
                        json!({ "id": id, "reason": reason }),
                    );
                }
                TransitionEventKind::Cancelled { .. } | TransitionEventKind::Failed { .. }
                    if self.running.as_ref() == Some(&ev.corr) =>
                {
                    self.running = None;
                }
                TransitionEventKind::Failed { path, reason } if ours => {
                    let path = if path.is_empty() {
                        self.pending
                            .as_ref()
                            .map(|p| p.step.path.clone())
                            .unwrap_or_default()
                    } else {
                        path.clone()
                    };
                    self.fail(id, &path, reason, now);
                    // …at its end already (a B that never came kept it there): the next one is due
                    let left = self.cur_src.as_deref().and_then(|s| loop_remaining_ms(g, s));
                    self.armed_failed &= left.is_some_and(|ms| ms > rule::MIN_SLACK_MS);
                }
                _ => {}
            }
        }
        if !self.started {
            self.set_observed(id, g);
            return acts;
        }

        // 2. the current item's source broke (a broken scene, a VRAM stop, a dead file)
        let mut broke: Option<Reason> = None;
        if let Some(cur) = self.cur_src.clone() {
            for (sid, ev) in src_events {
                if sid != &cur {
                    continue;
                }
                if let SourceEvent::Error { reason } = ev {
                    if reason.contains("(vram_exceeded)") {
                        broke = Some(Reason::Vram);
                    } else {
                        // the source's own: the order stands on a played item before it shows (`Programs::play`)
                        let path = src_str(g, &cur, "path");
                        self.mark_broken(id, &path, "broken");
                        broke = Some(Reason::Broken);
                    }
                }
            }
        }

        // 3. what the outputs show: another client's switch took over — never an output that
        // joined the set still showing the group it left, while its rejoin waits
        // (`Runtime::rejoin_group`), nor a restored picture still to come (`awaited`: the B of a
        // switch the last player went with takes over once it shows)
        if broke.is_none()
            && !parked
            && !rejoining
            && self.pending.is_none()
            && self.running.is_none()
            && let (Some(cur), Some(shown)) = (self.cur_src.clone(), self.shown(g))
            && shown != cur
            && !awaited
            && self.stand_in.as_ref() != Some(&shown)
        {
            let path = src_str(g, &shown, "path");
            self.held = false;
            if self.index_of(&path) >= 0 {
                // an item: it becomes current (the cursor re-seats there). Guard: the unit
                // `another_clients_switch_to_an_item_takes_its_place_in_the_shuffle`
                if let Some(step) = self.order.plan_play(&path) {
                    self.pending = Some(Pending {
                        corr: None,
                        b: None,
                        step,
                        reason: Reason::Items,
                        align: Align::Now,
                        resume: None,
                        key: self.cfg.key.clone(),
                    });
                    let corr = CorrId(String::new());
                    self.commit(id, Some(shown), &corr, g, now);
                }
            } else {
                self.started = false;
                self.cur_src = None;
                log::event(
                    "program",
                    Level::Info,
                    "program.idle",
                    None,
                    json!({ "id": id, "shown": path }),
                );
                self.set_observed(id, g);
                return acts;
            }
        }

        // 4. the clocks: play time (wall clock, never speed-scaled) and the countdown (scaled
        // by what plays). B counts from its effect's start — a commit this tick starts at 0.
        if self.cur_src != cur_before {
            dt = 0.0;
        }
        if self.cur_src.is_some() {
            self.played_ms += dt;
            if !self.cfg.on_end && !self.cfg.keep {
                let speed = self
                    .cur_src
                    .as_deref()
                    .and_then(|s| src_f64(g, s, "speed"))
                    .filter(|s| *s > 0.0)
                    .unwrap_or(1.0);
                self.remaining_ms -= dt * speed;
            }
        }

        // 5. a broken current item moves on at once — once its set shows it again while frozen
        // (an empty set, a parked hold): a switch then would go onto no output and fail
        // a held break is its source's: another item committed meanwhile (a switch while parked)
        // drops it.
        // Another client's switch on its way here (`replaced`) is what comes next: neither this nor
        // the ladder cuts it off, and both go on if it ends without a picture. Guard:
        // `tests/supervise.rs::a_dead_playlist_item_leaves_a_slow_switch_alone`
        let waits = frozen || replaced;
        // …and so is the program's own (what the user asked for, or a rule): the break waits for it, and
        // moves on only if it fails or is cancelled. An armed one waits for an end that won't come.
        // Guards: the unit `a_break_leaves_the_switch_on_its_way_alone`,
        // `tests/program.rs::a_held_break_leaves_the_users_own_switch_alone`
        let own = self.pending.as_ref().is_some_and(|p| p.align == Align::Now);
        let held_break = self.broke_held.take().filter(|(_, src)| *src == self.cur_src);
        if let Some(reason) = broke.or(held_break.map(|(r, _)| r)) {
            if waits || own {
                self.broke_held = Some((reason, self.cur_src.clone()));
                self.set_observed(id, g);
                return acts;
            }
            if let Some(p) = self.pending.take()
                && let Some(c) = p.corr
            {
                acts.push(ProgramAction::Cancel { corr: c });
            }
            // …unless what broke is all there is (a VRAM stop isn't marked): its last frame stays, or it
            // would load and be stopped over and over
            match self.plan_other(g, id, now) {
                Some(step) => acts.push(self.start(id, step, reason, Align::Now, false, defaults_of)),
                None => self.stuck = Some((reason, self.cur_src.clone())),
            }
            self.set_observed(id, g);
            return acts;
        }

        // 6. the failure ladder (frozen, it waits like every other rule). Guard:
        // `tests/program.rs::an_empty_set_holds_the_failure_ladder`
        if let Some(until) = self.backoff_until {
            if now < until || waits {
                self.set_observed(id, g);
                return acts;
            }
            self.backoff_until = None;
            let armed = std::mem::take(&mut self.armed_failed);
            if !armed
                && self.pending.is_none()
                && let Some(step) = self.plan_other(g, id, now)
            {
                acts.push(self.start(id, step, Reason::FailedSkip, Align::Now, false, defaults_of));
            }
            if !armed {
                self.set_observed(id, g);
                return acts;
            }
            // nothing to arm, and what plays can't come again itself: what failed is tried again after
            // one more backoff, for that same end (`plan_next` sets both). Guard: the unit
            // `a_failed_armed_switch_is_tried_again_when_nothing_else_can_play`
            if self.pending.is_none() && !self.can_rotate(g) && self.plan_next(id, now).is_none() {
                self.armed_failed = self.backoff_until.is_some();
                self.set_observed(id, g);
                return acts;
            }
        }

        // 7. the rotation rules (`docs/player/adapter.md` § Rotation wiring); while parked they go on
        // under `rotate` (no sooner than PARKED_MIN_PLAY_MS apart) and stop under `hold`. One that comes true
        // while the effect still runs (a time shorter than the effect) waits for its handoff: a switch then would
        // jump to B's full picture. Guard: `tests/program.rs::a_time_shorter_than_the_effect_waits_for_its_end`
        let in_flight_now = self.pending.as_ref().is_some_and(|p| p.align == Align::Now);
        let parked_wait = parked && (frozen || self.played_ms < PARKED_MIN_PLAY_MS);
        if self.cfg.keep {
            // "keep playing this one": no rule moves it; a video loops (a short clip would otherwise end and stand)
            if let Some(cur) = self.cur_src.clone()
                && play_kind(g, &cur) == PlayKind::Video
                && !matches!(g.get(&PropPath(format!("{cur}.loop"))), Ok(PropValue::Bool(true)))
                && self.pending.is_none()
            {
                let _ = g.set(&PropPath(format!("{cur}.loop")), PropValue::Bool(true));
            }
        } else if !in_flight_now
            && !foreign_busy
            && !parked_wait
            && self.running.is_none()
            && self.cur_src.is_some()
        {
            let can_rotate = self.can_rotate(g);
            let played = self.played_ms.max(0.0) as u64;
            // Guard: the unit `a_break_moves_on_as_soon_as_something_else_can_play`
            if can_rotate
                && !held
                && let Some((reason, _)) = self.stuck.take().filter(|(_, src)| *src == self.cur_src)
            {
                if let Some(step) = self.plan_other(g, id, now) {
                    acts.push(self.start(id, step, reason, Align::Now, false, defaults_of));
                }
            } else if !self.cfg.on_end {
                // the plain timer ("Switch every"): align now, even mid-video
                if self.cfg.interval_ms > 0 && self.remaining_ms <= 0.0 && !held {
                    if !can_rotate {
                        self.remaining_ms = self.cfg.interval_ms as f64;
                    } else if self.pending.is_none()
                        && let Some(step) = self.take_next(g, id, now)
                    {
                        acts.push(self.start(
                            id,
                            step,
                            Reason::Timer,
                            Align::Now,
                            false,
                            defaults_of,
                        ));
                    }
                }
            } else {
                let cur = self.cur_src.clone().unwrap_or_default();
                let kind = play_kind(g, &cur);
                let rule = rule::item_rule(
                    kind,
                    self.cfg.interval_ms,
                    self.cfg.max_ms,
                    self.cfg.separate_scenes,
                    self.cfg.scenes_after_ms,
                );
                if held && rule::max_reached(true, can_rotate, played, rule.max_ms) {
                    // the clocks stand (a user pause, the low-VRAM or cover hold): a rule an edit made true meanwhile
                    // switches when they run again — a rotation never switches under a hold
                } else if rule::max_reached(true, can_rotate, played, rule.max_ms) {
                    // the cap: now, with its transition; an armed end switch's B is taken
                    let armed = self.pending.take();
                    let step = match armed {
                        Some(p) => Some(p.step),
                        None => self.take_next(g, id, now),
                    };
                    if let Some(step) = step {
                        acts.push(self.start(
                            id,
                            step,
                            Reason::Max,
                            Align::Now,
                            false,
                            defaults_of,
                        ));
                    }
                } else if kind != PlayKind::Video {
                    if self.pending.is_none()
                        && !held
                        && rule::still_min_reached(true, can_rotate, kind, played, rule.min_ms)
                        && let Some(step) = self.take_next(g, id, now)
                    {
                        let reason = if self.cfg.separate_scenes {
                            Reason::ScenesAfter
                        } else {
                            Reason::End
                        };
                        acts.push(self.start(id, step, reason, Align::Now, false, defaults_of));
                    }
                } else if can_rotate && self.pending.is_none() && self.running.is_none() && !parked
                {
                    // a video: its end, once this loop reaches the minimum
                    if rule::min_reached(played, loop_remaining_ms(g, &cur), rule.min_ms) {
                        if let Some(step) = self.take_next(g, id, now) {
                            let path = step.path.clone();
                            acts.push(self.start(
                                id,
                                step,
                                Reason::End,
                                Align::End,
                                false,
                                defaults_of,
                            ));
                            log::event(
                                "program",
                                Level::Info,
                                "program.armed",
                                None,
                                json!({ "id": id, "next": path, "align": "end" }),
                            );
                        }
                    } else if !self.held {
                        self.held = true;
                        if !matches!(
                            g.get(&PropPath(format!("{cur}.loop"))),
                            Ok(PropValue::Bool(true))
                        ) {
                            let _ = g.set(&PropPath(format!("{cur}.loop")), PropValue::Bool(true));
                        }
                        log::event(
                            "program",
                            Level::Debug,
                            "program.held",
                            None,
                            json!({ "id": id, "path": self.order.current(),
                                    "until_played_ms": rule.min_ms }),
                        );
                    }
                }
            }
        }
        self.set_observed(id, g);
        acts
    }
}

/// Every live program, by node id.
#[derive(Debug, Default)]
pub struct Programs {
    progs: BTreeMap<String, Prog>,
    /// Every switch a program requested that may still be in flight (to tell another
    /// client's transitions from the programs' own; pruned to the live ones each tick).
    issued: std::collections::HashSet<CorrId>,
    /// A definition (config or play order) changed since `program.json` was last written.
    def_dirty: bool,
    /// `program.json`'s revision (bumped per write; the snapshot's state carries it).
    def_rev: u64,
    /// Per-playlist resume points (`resume.json`) and whether they changed since written.
    resume: resume::ResumeStore,
    resume_dirty: bool,
}

impl Programs {
    /// No program yet — and `program.json` due, so a fresh start never leaves an older
    /// session's file behind for a later `--restore`.
    pub fn new() -> Programs {
        Programs {
            def_dirty: true,
            ..Programs::default()
        }
    }

    /// `program.json` is due (a definition changed since the last write).
    pub fn def_dirty(&self) -> bool {
        self.def_dirty
    }

    /// Write `program.json` with the next snapshot whatever changed (a clean exit).
    pub fn mark_def_dirty(&mut self) {
        self.def_dirty = true;
    }

    /// Some program follows what it plays (its play time moves: the snapshot refreshes).
    pub fn any_started(&self) -> bool {
        self.progs.values().any(|p| p.started)
    }

    /// `program.json` now (a new revision; the dirty mark cleared).
    pub fn program_file(&mut self, g: &Graph) -> store::ProgramFile {
        self.def_rev += 1;
        self.def_dirty = false;
        let programs = self
            .progs
            .iter()
            .map(|(id, p)| {
                let props = store::SETTABLE
                    .iter()
                    .filter_map(|k| {
                        let v = g.get(&PropPath(format!("{id}.{k}"))).ok()?;
                        Some((k.to_string(), v.to_json()))
                    })
                    .collect();
                store::ProgramDef {
                    id: id.clone(),
                    props,
                    key_seq: p.key_seq,
                    playing_key: p.playing_key.clone(),
                    order: store::OrderSnap {
                        items: p.order.items().to_vec(),
                        idx: p.order.index(),
                        shuffle: p.order.shuffle(),
                    },
                }
            })
            .collect();
        store::ProgramFile {
            version: store::VERSION,
            rev: self.def_rev,
            programs,
        }
    }

    /// Each program's dynamic state for `snapshot.json`. `saved` = the source the same snapshot
    /// holds as what a program's `outputs` show ([`Prog::snap`]).
    pub fn snaps(&self, saved: &dyn Fn(&str) -> Option<String>) -> Vec<store::ProgramSnap> {
        self.progs
            .iter()
            .map(|(id, p)| p.snap(id, self.def_rev, saved(&p.cfg.outputs)))
            .collect()
    }

    /// `--restore`: `id`'s random sequence goes on where the saved player left it (`None`:
    /// a snapshot from before it was kept — the sequence starts from `seed`). Before
    /// [`restore`](Self::restore) / [`session_start`](Self::session_start), so a start
    /// over's fresh shuffle differs from the last boot's.
    pub fn restore_rng(&mut self, id: &str, state: Option<u64>) {
        if let (Some(p), Some(st)) = (self.progs.get_mut(id), state) {
            p.rng = Rng::new(st);
        }
    }

    /// `--restore`: a program [`configure`](Self::configure)d from `program.json` gets its
    /// saved order back and — when the outputs show its saved current item (`shown`, the
    /// restored source; the parked one with no output) — its cursor, history, play time and
    /// countdown, and whose playlist plays: its point is kept and a resumed Play goes on, as
    /// before the restart. Its first tick then arms per the rule (an end-of-video switch re-arms
    /// `align: end`). A snapshot of another revision re-anchors the cursor on the current
    /// item (history `[current]`), and so does one none of whose outputs is there: it holds until one
    /// is. Anything else: `idle` (`program.restore_mismatch`). The saved
    /// item may have left the items (removed while it loaded or played): it plays on like before
    /// the restart, and the cursor stands where the reorder left it, before the item that comes
    /// next. Guards: the unit `a_removed_item_that_shows_is_restored_and_goes_on`,
    /// `tests/program.rs::a_restored_rotation_keeps_its_place`,
    /// `tests/supervise.rs::a_crash_after_the_loading_item_is_removed_keeps_the_rotation`.
    /// Shown a wallpaper that stood in for the item ([`store::ProgramSnap::stand_in`]), it is on that
    /// item too, with the failure ladder to go on ([`Programs::arm_ladder`]).
    pub fn restore(
        &mut self,
        id: &str,
        def: &store::ProgramDef,
        snap: Option<&store::ProgramSnap>,
        file_rev: u64,
        mut shown: Option<String>,
        g: &mut Graph,
    ) {
        self.def_rev = self.def_rev.max(file_rev);
        let Some(p) = self.progs.get_mut(id) else {
            return;
        };
        p.key_seq = def.key_seq;
        let paths = p.cfg.paths();
        // of another revision, `program.json` is the newer one: its order and its key (a rename since)
        let same_rev = snap.filter(|s| s.rev == file_rev);
        let order = same_rev.and_then(|s| s.order.as_ref()).unwrap_or(&def.order.items);
        let saved_ok = store::same_items(order, &paths);
        let items = if saved_ok {
            order.clone()
        } else {
            paths.clone()
        };
        let shuffle = p.cfg.shuffle;
        p.order = Order::from_parts(items.clone(), def.order.idx, shuffle, paths.clone(), Vec::new(), usize::MAX);
        let Some(sn) = snap else {
            p.set_observed(id, g);
            return;
        };
        let shown_path = shown.as_deref().map(|s| src_str(g, s, "path"));
        let away = shown.is_none() && g.resolve(&p.cfg.outputs).is_empty();
        let cur = match &sn.current_path {
            Some(c) if away => c.clone(), // `rejoin` puts it back on its first output
            Some(c) if shown_path.as_deref() == Some(c.as_str()) => c.clone(),
            Some(c) if sn.stand_in && shown.is_some() => {
                p.stand_in = shown.replace(String::new()); // the item's own source is no more
                c.clone()
            }
            other => {
                if other.is_some() {
                    log::event(
                        "program",
                        Level::Warn,
                        "program.restore_mismatch",
                        None,
                        json!({ "id": id, "saved": other, "shown": shown_path }),
                    );
                }
                p.set_observed(id, g);
                return;
            }
        };
        let exact = saved_ok && sn.rev == file_rev;
        let at = items.iter().position(|x| *x == cur).unwrap_or(def.order.idx);
        p.order = if exact {
            Order::from_parts(items.clone(), sn.index, shuffle, paths.clone(), sn.history.clone(), sn.history_index)
        } else {
            Order::from_parts(items.clone(), at, shuffle, paths.clone(), vec![cur.clone()], 0)
        };
        if p.order.current() != Some(cur.as_str()) {
            p.order = Order::from_parts(items, at, shuffle, paths, vec![cur.clone()], 0);
        }
        p.started = true;
        let playing_key = same_rev.and_then(|s| s.playing_key.as_ref()).or(def.playing_key.as_ref());
        p.playing_key = Some(playing_key.unwrap_or(&p.cfg.key).clone());
        p.cur_src = shown;
        p.played_ms = sn.played_ms.max(0.0);
        p.remaining_ms = sn.remaining_ms;
        p.last_effect = sn.last_effect.clone();
        p.failures = sn.failures;
        p.broken = sn.broken.iter().cloned().collect();
        p.refresh_scenes();
        log::event(
            "program",
            Level::Info,
            "program.restored",
            None,
            json!({ "id": id, "path": cur, "played_ms": p.played_ms,
                    "remaining_ms": p.remaining_ms, "reanchored": !exact }),
        );
        p.set_observed(id, g);
    }

    /// A program restored with a wallpaper standing in for its item tries the next one after the wait
    /// it was in, counted again from `now`. Guard: `tests/supervise.rs`
    /// `a_restart_while_the_old_wallpaper_stands_in_keeps_the_playlist`.
    pub fn arm_ladder(&mut self, id: &str, now: Duration) {
        let Some(p) = self.progs.get_mut(id).filter(|p| p.started && p.stand_in.is_some()) else {
            return;
        };
        let step = (p.failures.max(1) as usize - 1).min(BACKOFF_MS.len() - 1);
        p.backoff_ms = BACKOFF_MS[step];
        p.backoff_until = Some(now + Duration::from_millis(p.backoff_ms));
        p.failed.extend(p.order.current().map(str::to_string));
    }

    /// `stop` / `quit`: every program goes (what plays is the caller's to tear down).
    /// Returns their ids (graph nodes the caller destroys).
    pub fn destroy_all(&mut self, g: &Graph) -> Vec<String> {
        let ids = self.ids();
        for id in &ids {
            let _ = self.destroy(id, g);
        }
        ids
    }

    // ------------------------------------------------------------ playlist start

    /// `<state>/resume.json` (at startup, whatever `--restore`: a later Play resumes).
    pub fn load_resume(&mut self, dir: &std::path::Path) {
        self.resume = resume::ResumeStore::load(dir);
    }

    /// `resume.json` is due.
    pub fn resume_dirty(&self) -> bool {
        self.resume_dirty
    }

    /// `resume.json` now (the dirty mark cleared).
    pub fn resume_bytes(&mut self) -> Vec<u8> {
        self.resume_dirty = false;
        self.resume.to_bytes()
    }

    /// Keep where `id`'s playlist is (its own resume point of its key) — on stop, destroy, a key
    /// change (another playlist replaces it, or what plays goes on under another name) and quit,
    /// whatever its `start_mode`. Nothing while another playlist is loaded and none of its items
    /// has started: the old one's point was put as its key left, and its place in the new one's
    /// order would overwrite that one or the new one's own. Guard:
    /// `tests/program.rs::a_playlist_loaded_over_the_playing_one_keeps_both_points`.
    pub fn put_point(&mut self, id: &str, g: &Graph) {
        let Some(p) = self.progs.get(id) else { return };
        let key = p.cfg.key.clone();
        if key.is_empty() || p.playing_key.as_deref() != Some(key.as_str()) {
            return;
        }
        let Some(pt) = p.resume_point(g) else { return };
        log::event(
            "program",
            Level::Debug,
            "program.resume_saved",
            None,
            json!({ "id": id, "key": key, "path": pt.path, "time_pos": pt.time_pos,
                    "played_ms": pt.played_ms }),
        );
        self.resume.put(&key, id, pt);
        self.resume_dirty = true;
    }

    /// `program.rekey {moves}`: renamed playlists, in order. A move not applied before takes every
    /// program's stored point along ([`resume::ResumeStore::rekey`]) and the identity of each that
    /// plays the playlist: its `key` prop and the key its next point is put under. Only the name
    /// changes, so this is no key change as [`configure`](Self::configure) means it (another
    /// playlist: the old one's point put, a later `resume` a new start); order, position and
    /// clocks aren't touched. The points and each program's key pass over the moves they had
    /// before, each by its own count: `resume.json` and `program.json` are two writes, so a
    /// restored player can have a rename in one and not in the other. Guards:
    /// `tests/program.rs::rekey_while_playing_disturbs_nothing`,
    /// `tests/supervise.rs::rekey_recovers_from_any_mix_of_the_state_files`.
    pub fn rekey(&mut self, moves: &[resume::KeyMove], g: &mut Graph) -> ProgramRekeyResult {
        let mut applied = 0;
        for m in moves {
            let point = self.resume.rekey(m);
            self.resume_dirty |= point.is_some();
            let mut playing = Vec::new();
            for (id, p) in &mut self.progs {
                if m.seq <= p.key_seq {
                    continue;
                }
                p.key_seq = m.seq;
                if p.cfg.key == m.from {
                    let _ = g.set(&PropPath(format!("{id}.key")), PropValue::Str(m.to.clone()));
                    p.cfg.key.clone_from(&m.to);
                    self.def_dirty = true;
                    playing.push(id.clone());
                }
                self.def_dirty |= p.plays_as(&m.from, &m.to);
            }
            if point.is_none() && playing.is_empty() {
                continue; // a repeat
            }
            applied += 1;
            log::event(
                "program",
                Level::Info,
                "program.rekeyed",
                None,
                json!({ "seq": m.seq, "from": m.from, "to": m.to, "point": point == Some(true),
                        "programs": playing }),
            );
        }
        ProgramRekeyResult { applied_seq: self.resume.moved_seq(), applied }
    }

    /// `program.rekey {id, key}`: what `id` plays goes on as the playlist keyed `key` (the bar
    /// saved under a name, its playlist deleted, that delete's Undo): the same list, so unlike a
    /// `set` of the key it is no other playlist. The old key keeps the place it had; from here on
    /// the point is `key`'s and a resumed Play of it plays on. Guard:
    /// `tests/program.rs::a_playlist_saved_while_it_plays_takes_the_place_along`.
    pub fn rekey_playing(
        &mut self,
        id: &str,
        key: &str,
        g: &mut Graph,
    ) -> Result<ProgramRekeyResult, ApiError> {
        let from = self.progs.get(id).ok_or_else(|| no_program(id))?.cfg.key.clone();
        let applied = u32::from(from != key);
        if applied > 0 {
            self.put_point(id, g);
            let last_move = self.last_move();
            if let Some(p) = self.progs.get_mut(id) {
                p.plays_as(&from, key);
                p.cfg.key = key.to_string();
                p.key_seq = last_move;
            }
            let _ = g.set(&PropPath(format!("{id}.key")), PropValue::Str(key.to_string()));
            self.def_dirty = true;
            log::event(
                "program",
                Level::Info,
                "program.rekeyed",
                None,
                json!({ "from": from, "to": key, "programs": [id] }),
            );
        }
        Ok(ProgramRekeyResult { applied_seq: self.resume.moved_seq(), applied })
    }

    /// The last rename this player knows of: a key set now is the name after it.
    fn last_move(&self) -> u64 {
        self.progs.values().map(|p| p.key_seq).fold(self.resume.moved_seq(), u64::max)
    }

    /// `quit`: every keyed program's point (before the final write).
    pub fn put_all_points(&mut self, g: &Graph) {
        for id in self.ids() {
            self.put_point(&id, g);
        }
    }

    /// `program.play {id, from: "start" | "resume" | "index", index?}` — the
    /// playlist-start table (`resume::plan_start`). A missing `from` = `index` with an
    /// index, else `start`. `resume` while the same key's playlist plays → nothing switched
    /// (`Some(reply)` = the verb's reply as is). The first item comes with its transition.
    pub fn play(
        &mut self,
        id: &str,
        from: Option<&str>,
        index: Option<usize>,
        g: &Graph,
        defaults_of: &dyn Fn(&str) -> Option<Map<String, Value>>,
    ) -> Result<(Vec<ProgramAction>, Option<Value>), ApiError> {
        let from = match (from, index) {
            (Some("start"), _) | (None, None) => resume::StartFrom::Start,
            (Some("resume"), _) => resume::StartFrom::Resume,
            (Some("index"), i) | (None, i @ Some(_)) => resume::StartFrom::Index(i.unwrap_or(0)),
            (Some(other), _) => {
                return Err(ApiError {
                    code: "bad_request",
                    message: format!("from {other:?}: expected start|resume|index"),
                    hint: "`program.play {\"id\": \"prog:main\", \"from\": \"resume\"}`".to_string(),
                });
            }
        };
        let stored = {
            let p = self.get_nonempty(id)?;
            if let resume::StartFrom::Index(i) = from
                && i >= p.cfg.items.len()
            {
                return Err(ApiError {
                    code: "out_of_range",
                    message: format!("index {i}: the program has {} items", p.cfg.items.len()),
                    hint: "`liascape-player ctl get prog:<name>.items`".to_string(),
                });
            }
            let key = p.cfg.key.clone();
            let same_playing = p.started
                && !key.is_empty()
                && p.playing_key.as_deref() == Some(key.as_str());
            if same_playing && from == resume::StartFrom::Resume {
                // it never stopped: keep playing where it is (a pause is the backend's)
                let path = p.order.current().map(str::to_string);
                let index = path.as_deref().map(|x| p.index_of(x)).unwrap_or(-1);
                return Ok((
                    Vec::new(),
                    Some(
                        ProgramVerbResult {
                            corr: None,
                            path,
                            index,
                            resumed: true,
                        }
                        .to_json(),
                    ),
                ));
            }
            if same_playing {
                p.resume_point(g) // what plays now: a fresh shuffle won't start there
            } else if key.is_empty() {
                None
            } else {
                self.resume.get(&key, id).cloned()
            }
        };
        let p = self.progs.get_mut(id).ok_or_else(|| no_program(id))?;
        let paths = p.cfg.paths();
        let (skips, broken) = (&p.skips, &p.broken);
        let skip = |x: &str| skips.contains(x) || broken.contains(x);
        let Some(plan) =
            resume::plan_start(&paths, &skip, p.cfg.shuffle, from, stored.as_ref(), &mut p.rng)
        else {
            return Ok((Vec::new(), None));
        };
        p.order = plan.order;
        let Some(step) = p.order.plan_stay() else {
            return Ok((Vec::new(), None));
        };
        p.def_changed = true;
        p.started = true;
        p.backoff_until = None;
        p.rearm = None;
        p.failed.clear();
        p.playing_key = Some(p.cfg.key.clone());
        p.start_position = Some(plan.position);
        let act = p.start(id, step, Reason::Play, Align::Now, false, defaults_of);
        if plan.resumed
            && let Some(pd) = p.pending.as_mut()
        {
            // the saved countdown re-timed to the interval it plays under now
            let basis = stored.as_ref().and_then(|s| s.countdown_ms);
            let remaining = plan
                .remaining_ms
                .filter(|_| !p.cfg.on_end)
                .map(|r| resume::resumed_remaining(basis, r, p.cfg.interval_ms) as f64);
            pd.resume = Some((plan.played_ms as f64, remaining));
        }
        Ok((vec![act], None))
    }

    /// `serve --restore --session-start` (a boot / `liascape restore`, never a crash
    /// restart): a `start_over` program starts per `plan_start(Start)` — a cut to its first
    /// item (sequential) or a fresh shuffle whose first ≠ `last` (the item it was on); the
    /// runtime left that item uncreated. A `resume` one was restored exactly
    /// ([`Programs::restore`]) and says so (`program.current {resumed: true}`).
    pub fn session_start(
        &mut self,
        id: &str,
        last: Option<&str>,
        now: Duration,
        defaults_of: &dyn Fn(&str) -> Option<Map<String, Value>>,
    ) -> Vec<ProgramAction> {
        let Some(p) = self.progs.get_mut(id) else {
            return Vec::new();
        };
        if p.cfg.start_resume {
            if p.started {
                let path = p.order.current().unwrap_or("").to_string();
                log::event(
                    "program",
                    Level::Info,
                    "program.current",
                    None,
                    log::fields_of(&ProgramCurrentEvent {
                        id: id.to_string(),
                        index: p.index_of(&path),
                        from: None,
                        reason: "play",
                        corr: None,
                        resumed: true,
                        at_ms: now.as_secs_f64() * 1000.0,
                        source: p.cur_src.clone(),
                        source_kind: None,
                        path,
                    }),
                );
            }
            return Vec::new();
        }
        let avoid = last.map(|l| resume::ResumePoint {
            path: l.to_string(),
            ..resume::ResumePoint::default()
        });
        let paths = p.cfg.paths();
        let (skips, broken) = (&p.skips, &p.broken);
        let skip = |x: &str| skips.contains(x) || broken.contains(x);
        let Some(plan) = resume::plan_start(
            &paths,
            &skip,
            p.cfg.shuffle,
            resume::StartFrom::Start,
            avoid.as_ref(),
            &mut p.rng,
        ) else {
            return Vec::new();
        };
        p.order = plan.order;
        let Some(step) = p.order.plan_stay() else {
            return Vec::new();
        };
        p.def_changed = true;
        p.started = true;
        p.playing_key = Some(p.cfg.key.clone());
        vec![p.start(id, step, Reason::Play, Align::Now, true, defaults_of)]
    }

    pub fn is_empty(&self) -> bool {
        self.progs.is_empty()
    }

    pub fn contains(&self, id: &str) -> bool {
        self.progs.contains_key(id)
    }

    pub fn ids(&self) -> Vec<String> {
        self.progs.keys().cloned().collect()
    }

    /// The scene items the running programs can still play (not skipped or broken), in item
    /// order, as the scenes they load: for the prewarm (`worker::prewarm`), which builds each
    /// ahead of its first apply. An item's own props win over the program's `defaults`.
    pub fn scene_jobs(&self) -> Vec<crate::worker::prewarm::Job> {
        let mut out = Vec::new();
        for p in self.progs.values() {
            for it in &p.cfg.items {
                if !p.is_scene(it) || p.skips.contains(&it.path) || p.broken.contains(&it.path) {
                    continue;
                }
                let get = |k: &str| it.props.get(k).or_else(|| p.cfg.defaults.get(k));
                let dir = get("scene_dir")
                    .and_then(Value::as_str)
                    .filter(|d| !d.is_empty())
                    .unwrap_or(&it.path);
                out.push(crate::worker::prewarm::Job {
                    path: it.path.clone(),
                    dir: dir.to_string(),
                    props: get("scene_props")
                        .and_then(Value::as_object)
                        .cloned()
                        .unwrap_or_default(),
                });
            }
        }
        out
    }

    /// Whether a scene is coming, for the spare scene worker (`worker::spare::Want::rotation`):
    /// `Some(true)` = some program can still play a scene item, `Some(false)` = programs run and
    /// none can, `None` = no program (the player can't tell what comes next).
    pub fn rotation_scenes(&self) -> Option<bool> {
        if self.progs.is_empty() {
            return None;
        }
        Some(self.progs.values().any(|p| p.has_scene))
    }

    /// After a create or any `set` on `id`'s node: (re)read its configuration. Live: a new
    /// interval keeps the elapsed time (`retime_remaining`), new items or order reorder the
    /// play order (`Order::reorder`, the current item kept); the rest is read where it is
    /// used.
    pub fn configure(&mut self, id: &str, g: &mut Graph) -> Vec<ProgramAction> {
        let Some(cfg) = ProgCfg::read(g, id) else {
            return Vec::new();
        };
        let mut acts = Vec::new();
        self.def_dirty = true;
        // another playlist replaces this one (its key changes): keep where the old one was
        if self.progs.get(id).is_some_and(|p| p.cfg.key != cfg.key) {
            self.put_point(id, g);
        }
        let last_move = self.last_move();
        match self.progs.get_mut(id) {
            Some(p) => {
                let old = std::mem::replace(&mut p.cfg, cfg);
                if old.key != p.cfg.key {
                    p.key_seq = last_move;
                }
                if old.interval_ms != p.cfg.interval_ms && !p.cfg.on_end {
                    p.remaining_ms = rule::retime_remaining(
                        old.interval_ms,
                        p.remaining_ms.max(0.0) as u64,
                        p.cfg.interval_ms,
                    ) as f64;
                }
                if !old.keep && p.cfg.keep {
                    // kept: an armed end switch goes (A loops on — the tick keeps its loop on)
                    p.cancel_armed(id, "keep", &mut acts);
                    p.rearm = None;
                    p.held = false;
                } else if old.keep && !p.cfg.keep {
                    // lifted: the rotation starts over from now for this item — its play time and the timer in full
                    // (a long keep never trips the maximum the instant it ends)
                    p.played_ms = 0.0;
                    p.remaining_ms = p.cfg.interval_ms as f64;
                }
                if old.on_end && !p.cfg.on_end {
                    // on_end → timer: no end to wait for; the countdown starts in full
                    p.cancel_armed(id, "mode", &mut acts);
                    p.rearm = None;
                    p.held = false;
                    p.remaining_ms = p.cfg.interval_ms as f64;
                } else if old.on_end && p.cfg.on_end {
                    // a new minimum or transition re-arms an armed switch to the same B (a
                    // held one re-checks the new minimum on the next tick)
                    let min = old.interval_ms != p.cfg.interval_ms;
                    if (min || old.transition != p.cfg.transition)
                        && let Some(step) = p.cancel_armed(id, "rearm", &mut acts)
                    {
                        p.rearm = Some(step);
                    }
                    if min {
                        p.held = false;
                    }
                }
                if old.items != p.cfg.items || old.shuffle != p.cfg.shuffle {
                    let was_skipped = std::mem::take(&mut p.skips);
                    p.skips = p
                        .cfg
                        .items
                        .iter()
                        .filter(|i| i.skip)
                        .map(|i| i.path.clone())
                        .collect();
                    // an item the backend skipped and now lets play again (a crashed scene whitelisted):
                    // its own broken / failed mark goes too — the backend is the authority on that
                    for path in was_skipped.difference(&p.skips) {
                        p.broken.remove(path);
                        p.failed.remove(path);
                    }
                    let list_changed = old.paths() != p.cfg.paths();
                    if list_changed {
                        p.failed.clear();
                        p.empty_logged = false;
                    }
                    // only a new list or order re-orders: an item's props or skip flag alone (the
                    // backend's PushItem — a loudness measured, an override, a crash mark) reach
                    // the next B and the passing-over, never the order or the history
                    if list_changed || old.shuffle != p.cfg.shuffle {
                        let paths = p.cfg.paths();
                        if p.started {
                            p.order.reorder(&paths, p.cfg.shuffle, &mut p.rng);
                        } else {
                            p.order = Order::new(paths, 0, p.cfg.shuffle);
                        }
                    }
                    // an armed B that is no longer a playable item: cancelled, re-planned
                    // by the next tick (A's loop comes back with the abort)
                    let gone = |p: &Prog, path: &str| p.index_of(path) < 0 || p.skipped(path);
                    // …or one the new order no longer plays next (a reorder, an add or an undo
                    // put another item after the current one): cancelled too, the next tick arms the new next
                    let reordered = p.started && (list_changed || old.shuffle != p.cfg.shuffle);
                    let stale = |p: &Prog, path: &str| {
                        reordered && {
                            let (skips, broken, failed) = (&p.skips, &p.broken, &p.failed);
                            let skip = |x: &str| skips.contains(x) || broken.contains(x) || failed.contains(x);
                            p.order.plan_next(&skip, &mut p.rng.clone()).is_some_and(|s| s.path != path)
                        }
                    };
                    if let Some(armed) = p.pending.as_ref().filter(|x| x.align == Align::End)
                        && (gone(p, &armed.step.path.clone()) || stale(p, &armed.step.path.clone()))
                    {
                        p.cancel_armed(id, "items", &mut acts);
                    }
                    // an armed B the new list plays next too is an item of that list
                    if list_changed
                        && let Some(armed) = p.pending.as_mut().filter(|x| x.align == Align::End)
                    {
                        armed.key.clone_from(&p.cfg.key);
                    }
                    if p.rearm.as_ref().is_some_and(|s| gone(p, &s.path) || stale(p, &s.path)) {
                        p.rearm = None;
                    }
                }
                p.refresh_scenes();
                p.set_observed(id, g);
            }
            None => {
                let mut p = Prog::new(cfg);
                p.key_seq = last_move;
                p.set_observed(id, g);
                self.progs.insert(id.to_string(), p);
                log::event(
                    "program",
                    Level::Info,
                    "program.created",
                    None,
                    log::fields_of(&ProgramIdEvent { id: id.to_string() }),
                );
            }
        }
        acts
    }

    /// `destroy`: the rotation stops; what plays stays on screen (an armed switch that
    /// hasn't started is cancelled — A plays on).
    pub fn destroy(&mut self, id: &str, g: &Graph) -> Vec<ProgramAction> {
        let mut acts = Vec::new();
        self.put_point(id, g);
        if let Some(p) = self.progs.remove(id) {
            self.def_dirty = true;
            if let Some(c) = p.pending.and_then(|p| p.corr) {
                acts.push(ProgramAction::Cancel { corr: c });
            }
            log::event(
                "program",
                Level::Info,
                "program.destroyed",
                None,
                log::fields_of(&ProgramIdEvent { id: id.to_string() }),
            );
        }
        acts
    }

    fn get_nonempty(&mut self, id: &str) -> Result<&mut Prog, ApiError> {
        let p = self.progs.get_mut(id).ok_or_else(|| no_program(id))?;
        if p.cfg.items.is_empty() {
            return Err(empty_program(id));
        }
        Ok(p)
    }

    /// `program.next|prev|random {id}`: the user switches always go `align: now` with the
    /// program's pick and its transition — made while the player is paused too, when the
    /// effect plays on the still frames and the pause stays (`Transitions::plays_on_still_frames`).
    pub fn verb(
        &mut self,
        verb: &str,
        id: &str,
        now: Duration,
        defaults_of: &dyn Fn(&str) -> Option<Map<String, Value>>,
    ) -> Result<Vec<ProgramAction>, ApiError> {
        let p = self.get_nonempty(id)?;
        // A switch requested and not started: an armed one (`align: end`) is what `next`
        // takes (`AdvanceAndLaunch`'s pre-fetch); one on its way (`align: now`, e.g. the
        // previous `next` of a key-repeat burst) is where the user switch goes on from.
        let armed = p
            .pending
            .as_ref()
            .filter(|x| x.align == Align::End)
            .map(|x| x.step.clone());
        let on_way = p
            .pending
            .as_ref()
            .filter(|x| x.align == Align::Now)
            .map(|x| x.step.clone());
        let (step, reason) = match verb {
            "next" => {
                let step = match (armed, &on_way) {
                    (Some(s), _) => Some(s),
                    (None, Some(prev)) => p.plan_next_from(id, now, Some(prev)),
                    (None, None) => p.take_rearm().or_else(|| p.plan_next(id, now)),
                };
                (step, Reason::Next)
            }
            "prev" => {
                let step = match &on_way {
                    Some(prev) => p.order.plan_after(prev, |o| o.plan_back(&|x| p.skipped(x))),
                    None => p.order.plan_back(&|x| p.skipped(x)),
                };
                (step, Reason::Prev)
            }
            "random" => {
                let (skips, broken) = (&p.skips, &p.broken);
                let skip = |x: &str| skips.contains(x) || broken.contains(x);
                let rng = &mut p.rng;
                let step = match &on_way {
                    Some(prev) => p.order.plan_after(prev, |o| o.plan_random(&skip, rng)),
                    None => p.order.plan_random(&skip, rng),
                };
                (step, Reason::Random)
            }
            other => {
                return Err(ApiError {
                    code: "bad_request",
                    message: format!("program.{other}: no such verb"),
                    hint: "program.play|next|prev|random".to_string(),
                });
            }
        };
        let Some(step) = step else {
            return Ok(Vec::new());
        };
        p.started = true;
        p.backoff_until = None;
        p.rearm = None;
        // an armed switch is superseded by the new request (the recipe aborts it)
        Ok(vec![p.start(
            id,
            step,
            reason,
            Align::Now,
            false,
            defaults_of,
        )])
    }

    /// The low-VRAM hold's way out (`player.vram_low_mode` `switch`, `Runtime::vram_switch`): a
    /// program that rotates (more than one item, not kept, playing) and shows `held_src` goes on
    /// to its next playable item that `fits` (path, is a scene) — never the one it shows — as a
    /// `next` would (`align: now`, its transition), reason `low_vram`; an armed switch is
    /// superseded. Guard: `tests/program.rs::low_vram_switch_goes_to_the_next_item_that_fits`.
    pub fn vram_next(
        &mut self,
        id: &str,
        held_src: &BTreeSet<String>,
        fits: &dyn Fn(&str, bool) -> bool,
        defaults_of: &dyn Fn(&str) -> Option<Map<String, Value>>,
    ) -> VramNext {
        let Some(p) = self.progs.get_mut(id) else {
            return VramNext::NoRotation;
        };
        if p.running.is_some() || p.pending.as_ref().is_some_and(|x| x.align == Align::Now) {
            return VramNext::NotYet;
        }
        if !p.started || p.cfg.keep || p.cfg.items.len() <= 1 {
            return VramNext::NoRotation;
        }
        if !p.cur_src.as_ref().is_some_and(|s| held_src.contains(s)) {
            return VramNext::NoRotation;
        }
        let Some(cur) = p.order.current().map(str::to_string) else {
            return VramNext::NoRotation;
        };
        let scenes: BTreeSet<String> = p
            .cfg
            .items
            .iter()
            .filter(|it| p.is_scene(it))
            .map(|it| it.path.clone())
            .collect();
        let (skips, broken, failed) = (&p.skips, &p.broken, &p.failed);
        let skip = |x: &str| {
            x == cur
                || skips.contains(x)
                || broken.contains(x)
                || failed.contains(x)
                || !fits(x, scenes.contains(x))
        };
        let Some(step) = p.order.plan_next(&skip, &mut p.rng) else {
            return VramNext::NothingFits(cur);
        };
        p.backoff_until = None;
        p.rearm = None;
        let to = step.path.clone();
        let act = p.start(id, step, Reason::LowVram, Align::Now, false, defaults_of);
        VramNext::Switch {
            from: cur,
            to,
            acts: vec![act],
        }
    }

    /// The source showing `id`'s current item.
    pub fn current_src(&self, id: &str) -> Option<&str> {
        self.progs.get(id)?.cur_src.as_deref()
    }

    /// `id` shows `path` or a switch to it is on its way (what `switch` mode's note follows).
    pub fn shows_or_brings(&self, id: &str, path: &str) -> bool {
        self.progs.get(id).is_some_and(|p| {
            (p.started && p.order.current() == Some(path))
                || p.pending.as_ref().is_some_and(|x| x.step.path == path)
        })
    }

    /// A verb's reply: the switch it started (`corr`/`path` null = nothing to do).
    pub fn verb_reply(&self, id: &str, started: Option<(CorrId, String)>) -> Value {
        let index = started
            .as_ref()
            .and_then(|(_, path)| Some(self.progs.get(id)?.index_of(path)))
            .unwrap_or(-1);
        let resumed = started.is_some()
            && self
                .progs
                .get(id)
                .and_then(|p| p.pending.as_ref())
                .is_some_and(|x| x.resume.is_some());
        ProgramVerbResult {
            corr: started.as_ref().map(|(c, _)| c.0.clone()),
            path: started.map(|(_, p)| p),
            index,
            resumed,
        }
        .to_json()
    }

    /// The runtime started the switch to `b` a [`ProgramAction::Start`] asked for. `parked`: it
    /// went to `transition_parked` (no output) and replaced the parked wallpaper at once.
    pub fn on_requested(
        &mut self,
        id: &str,
        corr: CorrId,
        b: Option<String>,
        step: Step,
        reason: Reason,
        parked: bool,
        g: &Graph,
        now: Duration,
    ) {
        self.issued.insert(corr.clone());
        let Some(p) = self.progs.get_mut(id) else {
            return;
        };
        let align = p.pending.as_ref().map(|x| x.align).unwrap_or(Align::Now);
        let resume = p.pending.as_ref().and_then(|x| x.resume);
        let key = p.pending.as_ref().map_or_else(|| p.cfg.key.clone(), |x| x.key.clone());
        p.pending = Some(Pending {
            corr: Some(corr.clone()),
            b: b.clone(),
            step,
            reason,
            align,
            resume,
            key,
        });
        if parked && align == Align::Now {
            p.commit(id, b, &corr, g, now);
        }
        log::event(
            "program",
            Level::Debug,
            "program.requested",
            Some(corr),
            json!({ "id": id, "reason": reason.as_str(), "align": align }),
        );
    }

    /// The runtime could not start it (B's create props refused): a failure.
    pub fn on_request_failed(&mut self, id: &str, step: Step, err: &ApiError, now: Duration) {
        if let Some(p) = self.progs.get_mut(id) {
            p.fail(id, &step.path, &err.to_string(), now);
        }
    }

    /// The switch asked for found none of its outputs there in use: nothing failed, it waits for one
    /// ([`SetState::Empty`]). A start's order stands on its item already: [`Programs::rejoin`] brings that one,
    /// at `position` and with the clocks the start would have given it. Guards: `tests/program.rs`
    /// `session_start_start_over_waits_for_its_missing_screen`, `a_play_on_a_missing_screen_waits_for_it`.
    pub fn on_no_output(&mut self, id: &str, reason: Reason, position: Option<f64>) {
        let Some(p) = self.progs.get_mut(id) else { return };
        let Some(x) = p.pending.take() else { return };
        if reason == Reason::Play {
            (p.played_ms, p.remaining_ms) = x.clocks(p.cfg.interval_ms);
            p.start_position = position;
            p.cur_src = None;
        }
        log::event(
            "program",
            Level::Info,
            "program.waits_for_output",
            None,
            json!({ "id": id, "reason": reason.as_str(), "path": x.step.path }),
        );
    }

    /// The restored source `src` got no picture in the time a switch's B has and is gone: a program
    /// playing it moves on like after a failed switch, on the ladder (`now` stands in a pause or a
    /// hold, so it does too). One that reported an error is step 2's. Guard:
    /// `tests/supervise.rs::a_playlist_goes_on_after_its_first_item_is_lost_in_a_crash`.
    pub fn on_source_given_up(&mut self, src: &str, now: Duration) {
        for (id, p) in &mut self.progs {
            if p.started && p.pending.is_none() && p.cur_src.as_deref() == Some(src) {
                let path = p.order.current().unwrap_or("").to_string();
                p.fail(id, &path, "no first frame after a restore", now);
            }
        }
    }

    /// One tick, after `Transitions::tick`: the transitions' and sources' events, the
    /// clocks (`now` = `Runtime::rotation_now`), the rules. `set_state` = where each program's
    /// item can be seen, from its config and current source ([`SetState`]);
    /// `active` = every in-flight transition's corr and outputs; `held` = the clocks stand (a user
    /// pause or a rule's hold) — no rule starts a switch then ("a rotation never switches under a hold");
    /// `unopened` = the sources a switch asked for elsewhere is about to replace
    /// (`Runtime::skipped`): their programs start none either; `skipped` = all of those, opened or
    /// not: one that shows where a program's item doesn't stands in for it (`Prog::stand_in`).
    #[allow(clippy::too_many_arguments)]
    pub fn tick(
        &mut self,
        g: &mut Graph,
        tr_events: &[TransitionEvent],
        src_events: &[(String, SourceEvent)],
        now: Duration,
        set_state: &dyn Fn(&ProgCfg, Option<&str>) -> SetState,
        active: &[(CorrId, Vec<String>)],
        held: bool,
        rejoining: &BTreeSet<String>,
        unopened: &BTreeSet<String>,
        skipped: &BTreeSet<String>,
        defaults_of: &dyn Fn(&str) -> Option<Map<String, Value>>,
    ) -> Vec<ProgramAction> {
        self.issued.retain(|c| active.iter().any(|(a, _)| a == c));
        let foreign: Vec<&Vec<String>> = active
            .iter()
            .filter(|(c, _)| !self.issued.contains(c))
            .map(|(_, outs)| outs)
            .collect();
        let mut acts = Vec::new();
        for (id, p) in self.progs.iter_mut() {
            let state = set_state(&p.cfg, p.cur_src.as_deref());
            let shown = p.shown(g);
            if let Some(s) = shown.as_ref().filter(|s| skipped.contains(*s)) {
                p.stand_in = Some(s.clone());
            }
            // on the output `Prog::shown` reads: once it shows there, the program goes idle
            let on = g.resolve(&p.cfg.outputs);
            let first = on.first().cloned().unwrap_or_default();
            // …where a restored one that isn't the program's may be on its way too. Guard:
            // `tests/supervise.rs::a_crash_while_another_clients_switch_loads_keeps_the_playlist`
            let waited = first.strip_prefix("out:").and_then(|c| g.waited_for(c));
            let other = waited.filter(|w| {
                p.cur_src.as_deref() != Some(*w) && p.stand_in.as_deref() != Some(*w)
            });
            let awaited = other.is_some() && other == shown.as_deref();
            let to_come = other.is_some() || shown.is_some_and(|s| unopened.contains(&s));
            // a switch of the program's goes onto all its outputs: another client's on its way to any
            // of them counts. Guard: `tests/program.rs::a_break_waits_for_a_switch_of_another_output`
            let replaced = to_come || foreign.iter().any(|outs| outs.iter().any(|o| on.contains(o)));
            acts.extend(p.tick(
                id,
                g,
                tr_events,
                src_events,
                now,
                state,
                !foreign.is_empty()
                    || to_come
                    || p.cur_src.as_ref().is_some_and(|s| unopened.contains(s)),
                replaced,
                awaited,
                held,
                rejoining.contains(&p.cfg.outputs),
                defaults_of,
            ));
        }
        self.collect_def_changes();
        acts
    }

    /// An output joined group `outputs` (a program's `outputs` alias) that no other output
    /// showed: the program on it puts its current item back there — a cut, its play time and
    /// countdown going on where they stood (`reason: rejoin`). Nothing when no started program
    /// runs there or a switch of its is on its way. Guards:
    /// `tests/program.rs::a_program_whose_set_empties_holds_and_rejoins`,
    /// `hotplug_into_a_group_without_a_peer_rejoins_its_program`,
    /// `a_rejoin_brings_back_an_item_removed_while_it_plays`.
    pub fn rejoin(
        &mut self,
        outputs: &str,
        defaults_of: &dyn Fn(&str) -> Option<Map<String, Value>>,
    ) -> Vec<ProgramAction> {
        for (id, p) in self.progs.iter_mut() {
            if p.cfg.outputs != outputs || !p.started || p.pending.is_some() || p.running.is_some()
            {
                continue;
            }
            // what the cursor names, though it may have left the items since (a removed item plays on)
            let Some(step) = p.order.plan_stay() else {
                continue;
            };
            let resume = (p.played_ms, Some(p.remaining_ms));
            let act = p.start(id, step, Reason::Rejoin, Align::Now, true, defaults_of);
            if let Some(pd) = p.pending.as_mut() {
                pd.resume = Some(resume);
                // the item that plays, whichever playlist the bar holds by now
                if let Some(k) = &p.playing_key {
                    pd.key.clone_from(k);
                }
            }
            return vec![act];
        }
        Vec::new()
    }

    /// Every program's `outputs` alias.
    pub fn aliases(&self) -> Vec<String> {
        self.progs.values().map(|p| p.cfg.outputs.clone()).collect()
    }

    /// A started program on `outputs` has a switch on its way (a rejoin waits for it).
    pub fn busy_on(&self, outputs: &str) -> bool {
        self.progs.values().any(|p| {
            p.cfg.outputs == outputs && p.started && (p.pending.is_some() || p.running.is_some())
        })
    }

    /// A started program says what `output` shows.
    pub fn runs_on(&self, g: &Graph, output: &String) -> bool {
        self.progs.values().any(|p| p.started && g.resolve(&p.cfg.outputs).contains(output))
    }

    /// The program whose current source is `src`, if any (the parked wallpaper's owner).
    pub fn showing(&self, src: &str) -> Option<&str> {
        self.progs
            .iter()
            .find(|(_, p)| p.cur_src.as_deref() == Some(src))
            .map(|(id, _)| id.as_str())
    }

    /// A program's order changed by itself (a reshuffle, a play): `program.json` is due.
    pub fn collect_def_changes(&mut self) {
        for p in self.progs.values_mut() {
            if std::mem::take(&mut p.def_changed) {
                self.def_dirty = true;
            }
        }
    }

    pub fn status(&self) -> Vec<ProgramStatus> {
        self.progs.iter().map(|(id, p)| p.status(id)).collect()
    }

    /// The `programs` probe: [`Programs::status`] plus each item's flags.
    pub fn probe(&self) -> Value {
        let mut out = Vec::new();
        for (id, p) in &self.progs {
            let mut v = serde_json::to_value(p.status(id)).unwrap_or(Value::Null);
            let items: Vec<Value> = p
                .cfg
                .items
                .iter()
                .map(|it| {
                    json!({"path": it.path, "skip": it.skip,
                           "broken": p.broken.contains(&it.path),
                           "failed": p.failed.contains(&it.path)})
                })
                .collect();
            v["item_flags"] = Value::Array(items);
            out.push(v);
        }
        json!({ "programs": out })
    }
}

#[cfg(test)]
mod engine_tests {
    use super::*;

    /// A clock whose wall time jumps 8 h while its monotonic time moves 10 ms (a suspend):
    /// only the monotonic delta reaches the rotation.
    struct FakeClock {
        wall: std::time::SystemTime,
        mono: Duration,
    }

    #[test]
    fn countdown_uses_the_monotonic_player_clock() {
        let mut fake = FakeClock {
            wall: std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000),
            mono: Duration::from_secs(5),
        };
        let mut clock = PlayClock::default();
        assert_eq!(
            clock.advance(fake.mono),
            Duration::ZERO,
            "the first call starts it"
        );
        let mut remaining = 3000.0_f64;
        fake.wall += Duration::from_secs(8 * 3600);
        fake.mono += Duration::from_millis(10);
        remaining -= clock.advance(fake.mono).as_secs_f64() * 1000.0;
        assert!((remaining - 2990.0).abs() < 1e-6, "{remaining}");
        let _ = fake.wall;
        // a clock that doesn't move (paused) adds nothing
        assert_eq!(clock.advance(fake.mono), Duration::ZERO);
    }
}

#[cfg(test)]
mod store_tests {
    use super::*;
    use crate::graph::NodeKind;
    use crate::recipes::transition::{AudioSourceSnapshot, Method};

    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| s.to_string()).collect()
    }

    /// A graph with `prog:main` over `a, b, c, d` and a source showing `b`.
    fn setup() -> (Graph, Programs, String) {
        let mut g = Graph::new();
        let items: Vec<Value> = ["a", "b", "c", "d"].iter().map(|p| json!({"path": p})).collect();
        let props = json!({"items": items, "seed": 1, "mode": "timer", "interval_ms": 9000});
        g.create(
            NodeKind::Program,
            Some("prog:main".into()),
            props.as_object().unwrap().clone(),
        )
        .unwrap();
        let src = g
            .create(NodeKind::Source, None, json!({"path": "b"}).as_object().unwrap().clone())
            .unwrap();
        let mut ps = Programs::new();
        ps.configure("prog:main", &mut g);
        (g, ps, src)
    }

    fn def(order: &[&str], idx: usize) -> store::ProgramDef {
        store::ProgramDef {
            id: "prog:main".into(),
            props: Map::new(),
            key_seq: 0,
            playing_key: None,
            order: store::OrderSnap { items: v(order), idx, shuffle: false },
        }
    }

    fn snap(rev: u64) -> store::ProgramSnap {
        store::ProgramSnap {
            id: "prog:main".into(),
            rev,
            index: 3,
            history: v(&["c", "d", "a", "b"]),
            history_index: 3,
            current_path: Some("b".into()),
            played_ms: 1200.0,
            remaining_ms: 7800.0,
            ..store::ProgramSnap::default()
        }
    }

    #[test]
    fn program_json_restores_exactly_at_the_same_rev() {
        let (mut g, mut ps, src) = setup();
        ps.restore("prog:main", &def(&["c", "d", "a", "b"], 3), Some(&snap(5)), 5, Some(src), &mut g);
        let st = &ps.status()[0];
        assert_eq!(st.phase, ProgPhase::Playing);
        assert_eq!(st.order, v(&["c", "d", "a", "b"]));
        assert_eq!(st.history, v(&["c", "d", "a", "b"]));
        assert_eq!((st.history_index, st.played_ms, st.remaining_ms), (3, 1200.0, 7800.0));
    }

    #[test]
    fn program_json_rev_mismatch_reanchors() {
        let (mut g, mut ps, src) = setup();
        // program.json one write ahead of the snapshot: its order, the cursor on `b`
        ps.restore("prog:main", &def(&["d", "b", "a", "c"], 0), Some(&snap(4)), 5, Some(src), &mut g);
        let st = &ps.status()[0];
        assert_eq!(st.order, v(&["d", "b", "a", "c"]));
        assert_eq!(st.path.as_deref(), Some("b"));
        assert_eq!((st.history.clone(), st.history_index), (v(&["b"]), 0));
        assert_eq!(st.played_ms, 1200.0, "the clocks are kept");
    }

    /// A move (seq 7, A → B) repeated to a restored player: the program's key and the points each
    /// follow it by their own file's count, and a new playlist A, whose key is from after the
    /// move, stays A.
    #[test]
    fn rekey_counts_the_programs_key_and_the_points_apart() {
        let set_key = |g: &mut Graph, ps: &mut Programs, key: &str| {
            g.set(&PropPath("prog:main.key".into()), PropValue::Str(key.into())).unwrap();
            ps.configure("prog:main", g);
        };
        let mv = [KeyMove { seq: 7, from: "name:A".into(), to: "name:B".into() }];
        // program.json's key and its count, resume.json's count → the key after, whether it was news
        for (key, key_seq, moved_seq, want, news) in [
            ("name:A", 0, 0, "name:B", 1),
            ("name:A", 0, 7, "name:B", 1),
            ("name:B", 7, 0, "name:B", 1),
            ("name:A", 7, 0, "name:A", 1),
            ("name:A", 7, 7, "name:A", 0),
        ] {
            let what = format!("{key} at {key_seq}, the points at {moved_seq}");
            let (mut g, mut ps, src) = setup();
            ps.resume = serde_json::from_value(json!({"moved_seq": moved_seq})).unwrap();
            set_key(&mut g, &mut ps, key);
            let d = store::ProgramDef { key_seq, ..def(&["a", "b", "c", "d"], 1) };
            ps.restore("prog:main", &d, Some(&snap(5)), 5, Some(src), &mut g);
            let r = ps.rekey(&mv, &mut g);
            assert_eq!((r.applied_seq, r.applied), (7, news), "{what}");
            assert_eq!(ps.progs["prog:main"].cfg.key, want, "{what}");
            let f = ps.program_file(&g);
            assert_eq!(f.programs[0].props["key"], json!(want), "{what}");
            assert_eq!(f.programs[0].key_seq, 7, "{what}");
            assert_eq!(f.programs[0].playing_key.as_deref(), Some(want), "{what}");
            assert_eq!(ps.rekey(&mv, &mut g).applied, 0, "a repeat: {what}");
        }
        // a new A loaded into a restored program before the repeat arrives
        let (mut g, mut ps, src) = setup();
        ps.resume = serde_json::from_value(json!({"moved_seq": 7})).unwrap();
        ps.restore("prog:main", &def(&["a", "b", "c", "d"], 1), Some(&snap(5)), 5, Some(src), &mut g);
        set_key(&mut g, &mut ps, "name:A");
        ps.rekey(&mv, &mut g);
        assert_eq!(ps.progs["prog:main"].cfg.key, "name:A");
    }

    /// A restored program whose bar had become B while A's item still played puts no point: A's
    /// was put when B was loaded, and B's own stays. One whose own playlist plays puts it.
    #[test]
    fn a_restored_program_knows_whose_playlist_plays() {
        for (playing, points) in [(Some("name:A"), 0), (Some("name:B"), 1), (None, 1)] {
            let (mut g, mut ps, src) = setup();
            g.set(&PropPath("prog:main.key".into()), PropValue::Str("name:B".into())).unwrap();
            ps.configure("prog:main", &mut g);
            let playing_key = playing.map(str::to_string);
            let d = store::ProgramDef { playing_key, ..def(&["a", "b", "c", "d"], 1) };
            ps.restore("prog:main", &d, Some(&snap(5)), 5, Some(src), &mut g);
            ps.put_all_points(&g);
            assert_eq!(ps.resume.len(), points, "{playing:?}");
            let f = ps.program_file(&g);
            assert_eq!(f.programs[0].playing_key.as_deref(), playing.or(Some("name:B")));
        }
    }

    /// A switch on its way is saved as started exactly when the same snapshot holds its B as what
    /// the outputs show: its clocks, not the old item's, and the playlist it is played for.
    #[test]
    fn a_switch_on_its_way_is_saved_as_what_the_outputs_are() {
        let (mut g, mut ps, a) = setup();
        g.set(&PropPath("prog:main.key".into()), PropValue::Str("name:B".into())).unwrap();
        ps.configure("prog:main", &mut g);
        let d = store::ProgramDef { playing_key: Some("name:A".into()), ..def(&["a", "b", "c", "d"], 1) };
        let sn = store::ProgramSnap { index: 1, ..snap(5) };
        ps.restore("prog:main", &d, Some(&sn), 5, Some(a.clone()), &mut g);
        let mut acts = ps.verb("next", "prog:main", Duration::ZERO, &|_| None).unwrap();
        let Some(ProgramAction::Start { id, step, reason, .. }) = acts.pop() else {
            panic!("next starts a switch");
        };
        let b = g
            .create(NodeKind::Source, None, json!({"path": "c"}).as_object().unwrap().clone())
            .unwrap();
        ps.on_requested(&id, CorrId("tr-1".into()), Some(b.clone()), step, reason, false, &g, Duration::ZERO);
        let old = ps.snaps(&|_| Some(a.clone())).remove(0);
        assert_eq!((old.current_path.as_deref(), old.played_ms), (Some("b"), 1200.0));
        assert_eq!(old.playing_key, None);
        let new = ps.snaps(&|_| Some(b.clone())).remove(0);
        assert_eq!((new.current_path.as_deref(), new.index), (Some("c"), 2));
        assert_eq!((new.played_ms, new.remaining_ms), (0.0, 9000.0));
        assert_eq!(new.history, v(&["c", "d", "a", "b", "c"]));
        assert_eq!(ps.status()[0].path.as_deref(), Some("b"), "saving changes nothing live");
        // restored, what plays is the new playlist's
        let f = ps.program_file(&g);
        let new = store::ProgramSnap { rev: f.rev, ..new };
        ps.restore("prog:main", &f.programs[0], Some(&new), f.rev, Some(b), &mut g);
        assert_eq!(ps.status()[0].path.as_deref(), Some("c"));
        assert_eq!(ps.progs["prog:main"].playing_key.as_deref(), Some("name:B"));
        // saved before the playlist's rename and another order, both in program.json already
        let renamed = store::ProgramDef {
            playing_key: Some("name:C".into()),
            ..def(&["d", "c", "b", "a"], 1)
        };
        let stale = store::ProgramSnap { order: Some(v(&["c", "a", "d", "b"])), ..new };
        let shown = ps.progs["prog:main"].cur_src.clone();
        ps.restore("prog:main", &renamed, Some(&stale), f.rev + 1, shown, &mut g);
        assert_eq!(ps.status()[0].path.as_deref(), Some("c"));
        let key = ps.progs["prog:main"].playing_key.clone();
        assert_eq!((ps.status()[0].order.clone(), key), (v(&["d", "c", "b", "a"]), Some("name:C".into())));
    }

    /// The item that shows was removed (while its switch loaded, or while it played): a restored
    /// player keeps it as the current one and goes on with what the old player would have played
    /// next. `loading`: `c` is on its way when the items change, else `b` just plays.
    #[test]
    fn a_removed_item_that_shows_is_restored_and_goes_on() {
        fn next(ps: &mut Programs) -> Option<String> {
            let acts = ps.verb("next", "prog:main", Duration::ZERO, &|_| None).ok()?;
            acts.into_iter().find_map(|a| match a {
                ProgramAction::Start { step, .. } => Some(step.path),
                ProgramAction::Cancel { .. } => None,
            })
        }
        struct Case {
            name: &'static str,
            loading: bool,
            shuffle: bool,
            left: &'static [&'static str],
            /// The next item (`None`: the old player's, whatever its shuffle made of it).
            next: Option<&'static str>,
        }
        let case = |name, loading, left: &'static [&'static str], next| Case {
            name,
            loading,
            shuffle: false,
            left,
            next,
        };
        let cases = [
            case("removed while it loads", true, &["a", "b", "d"], Some("d")),
            case("removed while it plays", false, &["a", "c", "d"], Some("c")),
            case("the one before it removed too", true, &["a", "d"], Some("d")),
            case("one other item left", true, &["d"], Some("d")),
            Case { shuffle: true, ..case("shuffled, while it loads", true, &["a", "b", "d"], None) },
            Case { shuffle: true, ..case("shuffled, while it plays", false, &["a", "c", "d"], None) },
        ];
        let restored = |f: &store::ProgramFile, sn: &store::ProgramSnap, path: &str| {
            let mut g = Graph::new();
            let d = &f.programs[0];
            g.create(NodeKind::Program, Some(d.id.clone()), d.props.clone()).unwrap();
            let props = json!({ "path": path }).as_object().unwrap().clone();
            let shown = g.create(NodeKind::Source, None, props).unwrap();
            let mut ps = Programs::new();
            ps.configure(&d.id, &mut g);
            ps.restore_rng(&d.id, sn.rng);
            ps.restore(&d.id, d, Some(sn), f.rev, Some(shown), &mut g);
            ps
        };
        for c in &cases {
            let name = c.name;
            let (mut g, mut ps, b) = setup();
            if c.shuffle {
                g.set(&PropPath("prog:main.order".into()), PropValue::Str("shuffle".into())).unwrap();
                ps.configure("prog:main", &mut g);
            }
            let sn = store::ProgramSnap { index: 1, history: v(&["a", "b"]), history_index: 1, ..snap(5) };
            ps.restore("prog:main", &def(&["a", "b", "c", "d"], 1), Some(&sn), 5, Some(b.clone()), &mut g);
            let (mut shown, mut path) = (b, "b");
            if c.loading {
                let mut acts = ps.verb("next", "prog:main", Duration::ZERO, &|_| None).unwrap();
                let Some(ProgramAction::Start { id, step, reason, .. }) = acts.pop() else {
                    panic!("{name}: next starts a switch");
                };
                path = "c";
                assert_eq!(step.path, path, "{name}");
                let props = json!({ "path": path }).as_object().unwrap().clone();
                shown = g.create(NodeKind::Source, None, props).unwrap();
                ps.on_requested(&id, CorrId("tr-1".into()), Some(shown.clone()), step, reason, false, &g, Duration::ZERO);
            }
            // a snapshot from just before the edit: a crash between the two files' writes leaves it
            let before = ps.snaps(&|_| Some(shown.clone())).remove(0);
            let left: Vec<Value> = c.left.iter().map(|p| json!({ "path": p })).collect();
            g.set_json(&PropPath("prog:main.items".into()), &Value::Array(left)).unwrap();
            ps.configure("prog:main", &mut g);
            let f = ps.program_file(&g);
            let after = ps.snaps(&|_| Some(shown.clone())).remove(0);
            assert_eq!(after.current_path.as_deref(), Some(path), "{name}: saved as what shows");
            let want = next(&mut ps);
            assert!(want.is_some(), "{name}: the old player goes on");
            if c.next.is_some() {
                assert_eq!(want.as_deref(), c.next, "{name}: the old player");
            }
            for (sn, when) in [(&after, "after both writes"), (&before, "between the two writes")] {
                let mut ps = restored(&f, sn, path);
                let st = ps.status().remove(0);
                assert_eq!((st.phase, st.path.as_deref()), (ProgPhase::Playing, Some(path)), "{name}, {when}");
                let got = next(&mut ps);
                if c.shuffle && !c.loading && sn.rev != f.rev {
                    // it starts a new cycle, drawn from a random state the older snapshot hasn't
                    assert!(got.is_some_and(|p| c.left.contains(&p.as_str())), "{name}, {when}");
                } else {
                    assert_eq!(got, want, "{name}, {when}: what comes next");
                }
            }
        }
        // no item left at all: what shows plays on, nothing to go to, and new items go on from there
        let (mut g, mut ps, b) = setup();
        ps.restore("prog:main", &def(&["a", "b", "c", "d"], 1), Some(&snap(5)), 5, Some(b.clone()), &mut g);
        g.set_json(&PropPath("prog:main.items".into()), &json!([])).unwrap();
        ps.configure("prog:main", &mut g);
        let f = ps.program_file(&g);
        let sn = ps.snaps(&|_| Some(b.clone())).remove(0);
        let ps = restored(&f, &sn, "b");
        assert_eq!((ps.status()[0].phase, ps.status()[0].path.as_deref()), (ProgPhase::Playing, Some("b")));
    }

    #[test]
    fn item_props_edit_keeps_the_order_and_history() {
        let (mut g, mut ps, src) = setup();
        ps.restore("prog:main", &def(&["c", "d", "a", "b"], 3), Some(&snap(5)), 5, Some(src), &mut g);
        let before = ps.status()[0].clone();
        // the same list, one item's props and another's skip flag changed (PushItem)
        let items: Vec<Value> = ["a", "b", "c", "d"]
            .iter()
            .map(|p| match *p {
                "a" => json!({"path": p, "props": {"gain.user": -6.0}}),
                "c" => json!({"path": p, "skip": true}),
                _ => json!({"path": p}),
            })
            .collect();
        let v = crate::graph::PropValue::Items(serde_json::from_value(Value::Array(items)).unwrap());
        g.set(&PropPath("prog:main.items".into()), v).unwrap();
        ps.configure("prog:main", &mut g);
        let st = &ps.status()[0];
        assert_eq!(st.order, before.order, "no re-order");
        assert_eq!((st.history.clone(), st.history_index), (before.history, before.history_index));
        assert_eq!(st.path, before.path);
    }

    #[test]
    fn lifting_an_items_skip_clears_its_broken_mark() {
        let (mut g, mut ps, src) = setup();
        ps.restore("prog:main", &def(&["a", "b", "c", "d"], 1), Some(&snap(5)), 5, Some(src), &mut g);
        let set = |g: &mut Graph, skip_c: bool| {
            let items: Vec<Value> = ["a", "b", "c", "d"]
                .iter()
                .map(|p| json!({"path": p, "skip": *p == "c" && skip_c}))
                .collect();
            let v = crate::graph::PropValue::Items(serde_json::from_value(Value::Array(items)).unwrap());
            g.set(&PropPath("prog:main.items".into()), v).unwrap();
        };
        ps.progs.get_mut("prog:main").unwrap().broken.insert("c".into()); // its scene broke
        set(&mut g, true); // the backend marks it crashed
        ps.configure("prog:main", &mut g);
        assert!(ps.status()[0].broken.contains(&"c".to_string()));
        set(&mut g, false); // whitelisted
        ps.configure("prog:main", &mut g);
        assert!(ps.status()[0].broken.is_empty(), "plays again");
    }

    /// b broke while it played, so c does: previous is a, and with a broken too there is none.
    #[test]
    fn previous_passes_over_a_broken_item() {
        let (mut g, mut ps, _) = setup();
        let src = g
            .create(NodeKind::Source, None, json!({"path": "c"}).as_object().unwrap().clone())
            .unwrap();
        let sn = store::ProgramSnap { index: 2, history: v(&["a", "b", "c"]), history_index: 2, current_path: Some("c".into()), ..snap(5) };
        ps.restore("prog:main", &def(&["a", "b", "c", "d"], 2), Some(&sn), 5, Some(src), &mut g);
        ps.progs.get_mut("prog:main").unwrap().broken.insert("b".into());
        assert!(ps.status()[0].can_prev);
        let acts = ps.verb("prev", "prog:main", Duration::ZERO, &|_| None).unwrap();
        assert!(matches!(&acts[..], [ProgramAction::Start { step, .. }] if step.path == "a"), "{acts:?}");
        let p = ps.progs.get_mut("prog:main").unwrap();
        p.pending = None;
        p.broken.insert("a".into());
        assert!(!ps.status()[0].can_prev);
        assert!(ps.verb("prev", "prog:main", Duration::ZERO, &|_| None).unwrap().is_empty());
    }

    fn tick(
        ps: &mut Programs,
        g: &mut Graph,
        ms: u64,
        tr: &[TransitionEvent],
        src: &[(String, SourceEvent)],
    ) -> Vec<ProgramAction> {
        let none = BTreeSet::new();
        ps.tick(
            g,
            tr,
            src,
            Duration::from_millis(ms),
            &|_, _| SetState::Shown,
            &[],
            false,
            &none,
            &none,
            &none,
            &|_| None,
        )
    }

    /// `prog:main`'s items: each path, and whether it is passed over.
    fn set_items(ps: &mut Programs, g: &mut Graph, items: &[(&str, bool)]) {
        let items: Vec<Value> = items.iter().map(|(p, skip)| json!({"path": p, "skip": skip})).collect();
        g.set_json(&PropPath("prog:main.items".into()), &Value::Array(items)).unwrap();
        ps.configure("prog:main", g);
    }

    /// The one switch asked for: its B, when and why.
    fn started(acts: &[ProgramAction]) -> Option<(&str, Align, Reason)> {
        acts.iter().find_map(|a| match a {
            ProgramAction::Start { step, req, reason, .. } => Some((step.path.as_str(), req.align, *reason)),
            ProgramAction::Cancel { .. } => None,
        })
    }

    /// The switch in `acts` was requested, and its B failed.
    fn fail_b(ps: &mut Programs, g: &Graph, acts: Vec<ProgramAction>, ms: u64) -> TransitionEvent {
        let Some(ProgramAction::Start { id, step, reason, .. }) = acts.into_iter().next() else {
            panic!("no switch");
        };
        let corr = CorrId("tr-1".into());
        let path = step.path.clone();
        ps.on_requested(&id, corr.clone(), None, step, reason, false, g, Duration::from_millis(ms));
        let kind = TransitionEventKind::Failed { path, reason: "no such file".into() };
        TransitionEvent { corr, at_ms: ms as f64, kind }
    }

    /// b plays and everything else is passed over: the timer, a failed switch and a stop for video
    /// memory leave it alone, and the rotation goes on once something else can play.
    #[test]
    fn with_nothing_else_playable_the_current_item_stays() {
        let rig = || {
            let (mut g, mut ps, src) = setup();
            let sn = store::ProgramSnap { index: 1, ..snap(5) };
            ps.restore("prog:main", &def(&["a", "b", "c", "d"], 1), Some(&sn), 5, Some(src.clone()), &mut g);
            set_items(&mut ps, &mut g, &[("a", true), ("b", false), ("c", true), ("d", true)]);
            assert!(tick(&mut ps, &mut g, 0, &[], &[]).is_empty());
            (g, ps, src)
        };
        // the timer (7.8 s were left of its 9 s)
        let (mut g, mut ps, _) = rig();
        assert_eq!(started(&tick(&mut ps, &mut g, 8000, &[], &[])), None, "b would start over");
        assert_eq!(ps.status()[0].remaining_ms, 9000.0, "a full interval again");
        set_items(&mut ps, &mut g, &[("a", true), ("b", false), ("c", false), ("d", true)]);
        assert_eq!(started(&tick(&mut ps, &mut g, 17_100, &[], &[])), Some(("c", Align::Now, Reason::Timer)));
        // c, the only other one, fails to load
        let (mut g, mut ps, _) = rig();
        set_items(&mut ps, &mut g, &[("a", true), ("b", false), ("c", false), ("d", true)]);
        let acts = ps.verb("next", "prog:main", Duration::ZERO, &|_| None).unwrap();
        let failed = fail_b(&mut ps, &g, acts, 0);
        tick(&mut ps, &mut g, 10, &[failed], &[]);
        assert_eq!(ps.status()[0].phase, ProgPhase::Backoff);
        assert_eq!(started(&tick(&mut ps, &mut g, 1100, &[], &[])), None, "b would start over");
        assert_eq!(ps.status()[0].phase, ProgPhase::Playing);
        // b is stopped for its video memory: never loaded again only to be stopped again
        let (mut g, mut ps, src) = rig();
        let stop = [(src.clone(), SourceEvent::Error { reason: "b (vram_exceeded)".into() })];
        assert_eq!(started(&tick(&mut ps, &mut g, 100, &[], &stop)), None);
        assert_eq!(ps.status()[0].path.as_deref(), Some("b"));
        set_items(&mut ps, &mut g, &[("a", true), ("b", false), ("c", false), ("d", true)]);
        assert_eq!(started(&tick(&mut ps, &mut g, 200, &[], &stop)), Some(("c", Align::Now, Reason::Vram)));
        // a next asked for still plays the one there is
        let (_, mut ps, _) = rig();
        let acts = ps.verb("next", "prog:main", Duration::ZERO, &|_| None).unwrap();
        assert_eq!(started(&acts), Some(("b", Align::Now, Reason::Next)));
    }

    /// What plays was taken out of the list and one item is left: that one comes next.
    #[test]
    fn a_removed_item_goes_on_to_the_only_one_left() {
        let (mut g, mut ps, src) = setup();
        ps.restore("prog:main", &def(&["a", "b", "c", "d"], 1), Some(&snap(5)), 5, Some(src), &mut g);
        set_items(&mut ps, &mut g, &[("d", false)]);
        tick(&mut ps, &mut g, 0, &[], &[]);
        assert_eq!(started(&tick(&mut ps, &mut g, 8000, &[], &[])), Some(("d", Align::Now, Reason::Timer)));
    }

    /// The wallpaper armed for the playing video's end can't load: the one after it is armed for that
    /// end instead, and the video isn't cut off. One already at its end goes on at once.
    #[test]
    fn a_failed_armed_switch_waits_for_the_videos_end() {
        for (at, want) in [
            (10.0, ("d", Align::End, Reason::End)),
            (99.96, ("d", Align::Now, Reason::FailedSkip)),
        ] {
            let (mut g, mut ps, src) = setup();
            for (prop, v) in [("mode", json!("on_end")), ("interval_ms", json!(0))] {
                g.set_json(&PropPath(format!("prog:main.{prop}")), &v).unwrap();
            }
            ps.configure("prog:main", &mut g);
            let sn = store::ProgramSnap { index: 1, ..snap(5) };
            ps.restore("prog:main", &def(&["a", "b", "c", "d"], 1), Some(&sn), 5, Some(src.clone()), &mut g);
            g.set_observed_on(&src, "duration", PropValue::F64(100.0)).unwrap();
            g.set_observed_on(&src, "time_pos", PropValue::F64(at)).unwrap();
            let acts = tick(&mut ps, &mut g, 0, &[], &[]);
            assert_eq!(started(&acts), Some(("c", Align::End, Reason::End)));
            let failed = fail_b(&mut ps, &g, acts, 0);
            assert_eq!(started(&tick(&mut ps, &mut g, 10, &[failed], &[])), None, "backs off");
            assert_eq!(started(&tick(&mut ps, &mut g, 1100, &[], &[])), Some(want), "at {at} s of 100");
        }
    }

    /// The wallpaper armed for b's end can't load, and nothing else can play: b left the list, or is
    /// skipped now. It is armed again at the ladder's pace, for b's end still. While b is in the list
    /// and can play, b just plays on.
    #[test]
    fn a_failed_armed_switch_is_tried_again_when_nothing_else_can_play() {
        let rig = |order: &str| {
            let (mut g, mut ps, src) = setup();
            for (prop, v) in [("mode", json!("on_end")), ("interval_ms", json!(0)), ("order", json!(order))] {
                g.set_json(&PropPath(format!("prog:main.{prop}")), &v).unwrap();
            }
            ps.configure("prog:main", &mut g);
            let sn = store::ProgramSnap { index: 1, ..snap(5) };
            ps.restore("prog:main", &def(&["a", "b", "c", "d"], 1), Some(&sn), 5, Some(src.clone()), &mut g);
            g.set_observed_on(&src, "duration", PropValue::F64(100.0)).unwrap();
            g.set_observed_on(&src, "time_pos", PropValue::F64(10.0)).unwrap();
            set_items(&mut ps, &mut g, &[("b", false), ("c", false)]);
            let acts = tick(&mut ps, &mut g, 0, &[], &[]);
            assert_eq!(started(&acts), Some(("c", Align::End, Reason::End)));
            (g, ps, acts)
        };
        for (what, items) in [("removed", vec![("c", false)]), ("skipped", vec![("b", true), ("c", false)])] {
            let (mut g, mut ps, mut acts) = rig("sequential");
            set_items(&mut ps, &mut g, &items);
            let mut ms = 0;
            for backoff in [1000, 2000, 4000, 8000, 16_000, 30_000, 30_000] {
                let failed = fail_b(&mut ps, &g, acts, ms);
                acts = tick(&mut ps, &mut g, ms, &[failed], &[]);
                let from = ms;
                while acts.is_empty() && ms < from + 70_000 {
                    ms += 100;
                    acts = tick(&mut ps, &mut g, ms, &[], &[]);
                }
                // one backoff to find nothing else can play, one more before c is tried again
                assert_eq!(ms - from, 2 * backoff, "b {what}");
                assert_eq!(started(&acts), Some(("c", Align::End, Reason::End)), "b {what}");
            }
        }
        let (mut g, mut ps, acts) = rig("shuffle");
        let failed = fail_b(&mut ps, &g, acts, 0);
        tick(&mut ps, &mut g, 0, &[failed], &[]);
        assert!(tick(&mut ps, &mut g, 1000, &[], &[]).is_empty());
        let rng = ps.progs["prog:main"].rng.clone().next_u64();
        for ms in 11..700 {
            assert!(tick(&mut ps, &mut g, ms * 100, &[], &[]).is_empty(), "b plays on");
        }
        assert_eq!(ps.progs["prog:main"].rng.clone().next_u64(), rng, "planned again");
    }

    /// The switch in `acts` was requested as `corr`. → its item
    fn requested(ps: &mut Programs, g: &Graph, acts: Vec<ProgramAction>, corr: &str) -> String {
        let Some(ProgramAction::Start { id, step, reason, .. }) = acts.into_iter().next() else {
            panic!("no switch");
        };
        let path = step.path.clone();
        ps.on_requested(&id, CorrId(corr.into()), Some("src-b".into()), step, reason, false, g, Duration::ZERO);
        path
    }

    fn event(corr: &str, kind: TransitionEventKind) -> TransitionEvent {
        TransitionEvent { corr: CorrId(corr.into()), at_ms: 0.0, kind }
    }

    /// b breaks, or is stopped for its video memory, while what the user asked for (or the timer's next
    /// item) still loads: that comes, and the playlist moves on by itself only if it can't.
    #[test]
    fn a_break_leaves_the_switch_on_its_way_alone() {
        for (why, marked) in [("b (vram_exceeded)", vec![]), ("the worker crashed", v(&["b"]))] {
            for verb in ["random", "prev", "next", "play", "timer"] {
                let what = format!("{verb}, {why}");
                let rig = || {
                    let (mut g, mut ps, src) = setup();
                    let sn = store::ProgramSnap { index: 1, ..snap(5) };
                    ps.restore("prog:main", &def(&["a", "b", "c", "d"], 1), Some(&sn), 5, Some(src.clone()), &mut g);
                    tick(&mut ps, &mut g, 0, &[], &[]);
                    let acts = match verb {
                        "play" => ps.play("prog:main", None, Some(3), &g, &|_| None).unwrap().0,
                        "timer" => tick(&mut ps, &mut g, 7900, &[], &[]),
                        _ => ps.verb(verb, "prog:main", Duration::ZERO, &|_| None).unwrap(),
                    };
                    let asked = requested(&mut ps, &g, acts, "tr-1");
                    let stop = [(src, SourceEvent::Error { reason: why.into() })];
                    let acts = tick(&mut ps, &mut g, 8000, &[], &stop);
                    assert!(acts.is_empty(), "{what}: {asked} was cut off: {acts:?}");
                    assert!(tick(&mut ps, &mut g, 8100, &[], &[]).is_empty(), "{what}");
                    let st = ps.status().remove(0);
                    assert_eq!((st.next.as_deref(), &st.broken), (Some(asked.as_str()), &marked), "{what}");
                    (g, ps, asked)
                };
                // it comes: the break was b's, nothing is left to move on from
                let (mut g, mut ps, asked) = rig();
                let b = AudioSourceSnapshot {
                    id: "src-b".into(),
                    path: asked.clone(),
                    position: 0.0,
                    speed: 1.0,
                    loop_: false,
                    duration: None,
                };
                let started_b = event("tr-1", TransitionEventKind::Started {
                    method: Method::default(),
                    effect_id: None,
                    start_ms: 0.0,
                    a: Vec::new(),
                    b,
                });
                assert!(tick(&mut ps, &mut g, 8200, &[started_b], &[]).is_empty(), "{what}");
                assert!(tick(&mut ps, &mut g, 8300, &[], &[]).is_empty(), "{what}");
                assert_eq!(ps.status()[0].path, Some(asked), "{what}");
                // it fails, or is cancelled: b is still broken, so the playlist moves on at once
                for kind in [
                    TransitionEventKind::Failed { path: String::new(), reason: "no such file".into() },
                    TransitionEventKind::Cancelled { reason: "cancel".into() },
                ] {
                    let (mut g, mut ps, asked) = rig();
                    let failed = matches!(kind, TransitionEventKind::Failed { .. });
                    let acts = tick(&mut ps, &mut g, 8200, &[event("tr-1", kind)], &[]);
                    let (path, align, reason) = started(&acts).expect(&what);
                    assert_eq!(align, Align::Now, "{what}");
                    assert_eq!(reason, if marked.is_empty() { Reason::Vram } else { Reason::Broken }, "{what}");
                    assert!(path != "b" && (!failed || path != asked), "{what}: {path}");
                }
                // a next pressed meanwhile goes on from it, and is waited for like it
                let (mut g, mut ps, asked) = rig();
                let acts = ps.verb("next", "prog:main", Duration::ZERO, &|_| None).unwrap();
                let then = requested(&mut ps, &g, acts, "tr-2");
                assert_ne!(then, asked, "{what}");
                let superseded = event("tr-1", TransitionEventKind::Cancelled { reason: "superseded".into() });
                assert!(tick(&mut ps, &mut g, 8200, &[superseded], &[]).is_empty(), "{what}");
                assert_eq!(ps.status()[0].next, Some(then), "{what}");
            }
        }
    }

    /// b breaks once, or is stopped for its video memory, with nothing else to play: nothing is asked of
    /// it, and the first other item that can play comes at once, never at b's end (which won't come).
    #[test]
    fn a_break_moves_on_as_soon_as_something_else_can_play() {
        for (why, reason) in [("b (vram_exceeded)", Reason::Vram), ("the worker crashed", Reason::Broken)] {
            for mode in ["timer", "on_end"] {
                let (mut g, mut ps, src) = setup();
                for (prop, v) in [("mode", json!(mode)), ("interval_ms", json!(60_000))] {
                    g.set_json(&PropPath(format!("prog:main.{prop}")), &v).unwrap();
                }
                ps.configure("prog:main", &mut g);
                let sn = store::ProgramSnap { index: 1, remaining_ms: 60_000.0, ..snap(5) };
                ps.restore("prog:main", &def(&["a", "b", "c", "d"], 1), Some(&sn), 5, Some(src.clone()), &mut g);
                g.set_observed_on(&src, "duration", PropValue::F64(100.0)).unwrap();
                g.set_observed_on(&src, "time_pos", PropValue::F64(10.0)).unwrap();
                set_items(&mut ps, &mut g, &[("a", true), ("b", false), ("c", true), ("d", true)]);
                assert!(tick(&mut ps, &mut g, 0, &[], &[]).is_empty());
                let stop = [(src, SourceEvent::Error { reason: why.into() })];
                assert!(tick(&mut ps, &mut g, 100, &[], &stop).is_empty(), "{mode}, {why}");
                let rng = ps.progs["prog:main"].rng.clone().next_u64();
                for ms in 1..20 {
                    assert!(tick(&mut ps, &mut g, 100 + ms * 100, &[], &[]).is_empty(), "{mode}, {why}");
                }
                assert_eq!(ps.progs["prog:main"].rng.clone().next_u64(), rng, "{mode}, {why}: planned again");
                set_items(&mut ps, &mut g, &[("a", true), ("b", false), ("c", false), ("d", true)]);
                let acts = tick(&mut ps, &mut g, 2100, &[], &[]);
                assert_eq!(started(&acts), Some(("c", Align::Now, reason)), "{mode}, {why}");
            }
        }
    }

    /// An item asked for from the list's start fails while b, which follows it, is on screen: what comes
    /// is the one after b, whether b was stopped or plays on, and b is never started over.
    #[test]
    fn what_shows_is_passed_over_after_a_failed_play() {
        let rig = |items: &[(&str, bool)], stop: bool| {
            let (mut g, mut ps, src) = setup();
            let sn = store::ProgramSnap { index: 1, ..snap(5) };
            ps.restore("prog:main", &def(&["a", "b", "c", "d"], 1), Some(&sn), 5, Some(src.clone()), &mut g);
            set_items(&mut ps, &mut g, items);
            tick(&mut ps, &mut g, 0, &[], &[]);
            let acts = ps.play("prog:main", None, Some(0), &g, &|_| None).unwrap().0;
            assert_eq!(requested(&mut ps, &g, acts, "tr-1"), "a");
            if stop {
                let stop = [(src, SourceEvent::Error { reason: "b (vram_exceeded)".into() })];
                assert!(tick(&mut ps, &mut g, 100, &[], &stop).is_empty());
            }
            let failed = TransitionEventKind::Failed { path: "a".into(), reason: "no such file".into() };
            let acts = tick(&mut ps, &mut g, 200, &[event("tr-1", failed)], &[]);
            (g, ps, acts)
        };
        let all = [("a", false), ("b", false), ("c", false), ("d", false)];
        let (_, _, acts) = rig(&all, true);
        assert_eq!(started(&acts), Some(("c", Align::Now, Reason::Vram)), "b was stopped");
        let (mut g, mut ps, acts) = rig(&all, false);
        assert_eq!(started(&acts), None, "backs off");
        let acts = tick(&mut ps, &mut g, 1300, &[], &[]);
        assert_eq!(started(&acts), Some(("c", Align::Now, Reason::FailedSkip)), "b plays on");
        // b is all there is: neither the ladder nor the timer starts it over, and c comes once it can
        let (mut g, mut ps, _) = rig(&[("a", false), ("b", false), ("c", true), ("d", true)], false);
        for ms in [1300, 8000, 17_500] {
            assert_eq!(started(&tick(&mut ps, &mut g, ms, &[], &[])), None, "at {ms} ms");
        }
        set_items(&mut ps, &mut g, &[("a", false), ("b", false), ("c", false), ("d", true)]);
        assert_eq!(started(&tick(&mut ps, &mut g, 40_000, &[], &[])), Some(("c", Align::Now, Reason::Timer)));
    }

    /// Another client switches to an item of the shuffled list: that item is the current one, at its own
    /// place in the shuffled order, so what comes next is what follows it there.
    #[test]
    fn another_clients_switch_to_an_item_takes_its_place_in_the_shuffle() {
        for (to, next) in [("a", "b"), ("c", "d"), ("d", "a")] {
            let (mut g, mut ps, src) = setup();
            g.set(&PropPath("prog:main.order".into()), PropValue::Str("shuffle".into())).unwrap();
            ps.configure("prog:main", &mut g);
            g.create(NodeKind::Output, Some("out:DP-1".into()), Map::new()).unwrap();
            let content = PropPath("lay:DP-1:main.content".into());
            g.set(&content, PropValue::Str(src.clone())).unwrap();
            // played in the order c, d, a, b: b shows, the cycle's last
            ps.restore("prog:main", &def(&["c", "d", "a", "b"], 3), Some(&snap(5)), 5, Some(src), &mut g);
            assert!(tick(&mut ps, &mut g, 0, &[], &[]).is_empty());
            let props = json!({ "path": to }).as_object().unwrap().clone();
            let other = g.create(NodeKind::Source, None, props).unwrap();
            g.set(&content, PropValue::Str(other)).unwrap();
            assert!(tick(&mut ps, &mut g, 10, &[], &[]).is_empty());
            let st = ps.status().remove(0);
            assert_eq!((st.phase, st.path.as_deref()), (ProgPhase::Playing, Some(to)));
            assert_eq!(st.upcoming.first().map(String::as_str), Some(next), "after {to}");
            let acts = ps.verb("next", "prog:main", Duration::ZERO, &|_| None).unwrap();
            assert_eq!(started(&acts), Some((next, Align::Now, Reason::Next)), "after {to}");
        }
    }

    #[test]
    fn restore_mismatch_leaves_the_program_idle() {
        let (mut g, mut ps, _) = setup();
        let other = g
            .create(NodeKind::Source, None, json!({"path": "zzz"}).as_object().unwrap().clone())
            .unwrap();
        ps.restore("prog:main", &def(&["a", "b", "c", "d"], 1), Some(&snap(5)), 5, Some(other), &mut g);
        assert_eq!(ps.status()[0].phase, ProgPhase::Idle);
        // an order that no longer fits the items falls back to the bar order
        let (mut g, mut ps, src) = setup();
        ps.restore("prog:main", &def(&["x", "y"], 1), Some(&snap(5)), 5, Some(src), &mut g);
        let st = &ps.status()[0];
        assert_eq!(st.order, v(&["a", "b", "c", "d"]));
        assert_eq!(st.history, v(&["b"]), "re-anchored");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rng_is_seeded_and_uniform() {
        let (mut a, mut b) = (Rng::new(9), Rng::new(9));
        for _ in 0..10 {
            assert_eq!(a.next_u64(), b.next_u64());
        }
        let mut counts = [0u32; 6];
        for _ in 0..6000 {
            counts[a.below(6)] += 1;
        }
        assert!(counts.iter().all(|c| (850..1150).contains(c)), "{counts:?}");
        assert_eq!(a.below(0), 0);
        assert_eq!(a.below(1), 0);
    }
}
