//! The command API's shapes as Rust types, and the JSON Schema derived from them.
//!
//! `docs/player/api.schema.json` is [`document_string`]'s output, committed: the one description
//! of the wire that the backend's adapter (`src/backend/Player/`) is checked against
//! (`scripts/test-player-api-schema.sh`), so a field renamed here fails that check instead of
//! surfacing only when the adapter integration test happens to exercise it. `tests/api_schema.rs`
//! fails while the file is stale; `LIASCAPE_WRITE_API_SCHEMA=1` rewrites it.
//!
//! Where each part comes from:
//! - `verbs.<verb>.result`: the struct its handler serializes the reply from (`handlers.rs`), and
//!   the recipes' own status types ([`TransitionStatus`], [`ProgramStatus`]).
//! - `verbs.<verb>.args`: `transition` parses [`TransitionReq`] itself; the other verbs read
//!   their keys one by one, and `handler_args_match_the_schema` holds the structs below to the
//!   keys each handler reads.
//! - `props.<kind>`: built from `graph::props::schema_for_kind`, the table `set`/`get` check
//!   values against; `state.graph`'s nodes ([`GraphNode`]) from the same table.
//! - `events."transition.*"`: [`TransitionEvent`], the type the recipe logs.
//! - The other events, `outbox_entry`, `probes.snapshot`, `cli.scene-check` and the parts of
//!   `hello`/`state` still
//!   built as JSON by their producers (`vram_hold`, `vram_switch`, `health.vram`,
//!   `scene_renderer_missing`, `logs`' records): declared here, only the fields the backend reads,
//!   with more allowed.
//!
//! Replies and events are described as the player writes them (schemars' serialize contract: a
//! nullable field is always present), requests as it reads them (an `Option` key may be left out).

use std::borrow::Cow;
use std::collections::BTreeMap;

use schemars::generate::SchemaSettings;
use schemars::{JsonSchema, Schema, SchemaGenerator};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::graph::props::{self, PropDef, PropType};
use crate::graph::{NodeKind, ProgramItem};
use crate::recipes::TransitionReq;
use crate::recipes::program::{ProgramStatus, ProgramVerbResult};
use crate::recipes::transition::{TransitionEvent, TransitionStatus};
use crate::scene::fonts::StandIn;
use crate::units::GainSlot;

/// The wire protocol's version (`hello.protocol`).
pub const PROTOCOL: u32 = 1;

/// Where the committed schema lives, from the repository root.
pub const SCHEMA_PATH: &str = "docs/player/api.schema.json";

// ---------------------------------------------------------------- the envelope

/// A request line.
#[derive(JsonSchema)]
pub struct RequestLine {
    /// Any JSON value; echoed back verbatim in the reply.
    pub id: Value,
    pub cmd: String,
    /// Absent or null = `{}`.
    pub args: Option<Map<String, Value>>,
}

/// A success reply line.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OkReplyLine {
    pub id: Value,
    /// Always `true`.
    #[schemars(extend("const" = true))]
    pub ok: bool,
    /// The verb's result (`verbs.<verb>.result`).
    pub result: Value,
}

/// An error reply line.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ErrReplyLine {
    /// null when the line couldn't be parsed far enough to read one.
    pub id: Value,
    /// Always `false`.
    #[schemars(extend("const" = false))]
    pub ok: bool,
    pub error: ApiErrorShape,
}

/// What failed, with which inputs, and what to do next.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApiErrorShape {
    /// `bad_request`, `no_such_verb`, `no_such_node`, `no_such_prop`, `read_only`, `bad_type`,
    /// `out_of_range`, `ambiguous`, `unsupported`, `busy`, `timeout`, …
    pub code: String,
    pub message: String,
    pub hint: String,
}

/// An event line on a `subscribe`d connection: an event-log record with `kind` renamed to
/// `event`, its fields (`events.<kind>`) beside these.
#[derive(JsonSchema)]
pub struct EventLine {
    pub event: String,
    pub corr: Option<String>,
    /// The process monotonic clock.
    pub t_mono_ms: f64,
    pub t_wall: String,
    pub comp: String,
    pub level: String,
    /// Set on a fact also kept in the outbox (`outbox.read`): ack it once stored.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outbox_seq: Option<u64>,
}

/// One `outbox.read` entry: a fact kept for the backend.
#[derive(JsonSchema)]
pub struct OutboxEntry {
    pub seq: u64,
    pub t_wall: String,
    /// The event kind (`events.<kind>`).
    pub kind: String,
    /// The event's fields, as the live event carried them.
    pub fields: Map<String, Value>,
}

/// One `logs` record: the event-log line, its fields beside these.
#[derive(JsonSchema)]
pub struct LogRecord {
    pub t_mono_ms: f64,
    pub t_wall: String,
    pub comp: String,
    pub level: String,
    pub kind: String,
    pub corr: Option<String>,
}

// ---------------------------------------------------------------- results

/// `{}`.
#[derive(Debug, Default, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Empty {}

/// `hello`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HelloResult {
    pub version: &'static str,
    /// This compositor (the supervisor's child when supervised).
    pub pid: u32,
    pub protocol: u32,
    pub capabilities: Vec<&'static str>,
    /// `real` | `stepped`.
    pub clock: &'static str,
    /// `wayland` | `headless`.
    pub backend: &'static str,
    pub verbs: Vec<&'static str>,
    pub supervisor_pid: Option<u32>,
    /// The crash this child replaced (`supervisor.restart`'s fields), else null.
    #[schemars(with = "Option<Map<String, Value>>")]
    pub restart: Option<Value>,
    /// While a worker couldn't load the scene renderer (no `scene` capability then), else null.
    #[schemars(with = "Option<RendererMissing>")]
    pub scene_renderer_missing: Value,
    /// While the low-VRAM hold keeps wallpapers from playing, else null.
    #[schemars(with = "Option<VramHold>")]
    pub vram_hold: Value,
    /// While `switch` mode's lighter item plays in a held one's place, else null.
    #[schemars(with = "Option<VramSwitch>")]
    pub vram_switch: Value,
    /// Which optional pieces work here, and why not.
    pub health: HelloHealth,
}

/// `hello.health`: each piece's `{ok, reason, …}` (`ok` null = no answer yet).
#[derive(Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HelloHealth {
    pub effects: Value,
    #[schemars(with = "VramHealth")]
    pub vram: Value,
    pub hwdec_interop: Value,
    pub scenes: Value,
    pub cover: Value,
    pub automute: Value,
    pub bus: Value,
    pub realtime: Value,
}

/// `hello.health.vram` (`crate::health::vram_json`).
#[derive(JsonSchema)]
pub struct VramHealth {
    /// null while the check still runs.
    pub ok: Option<bool>,
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub probe: Option<String>,
    /// The card's total VRAM in whole MiB; null without a measurement.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_mib: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub free_mib: Option<u64>,
    /// Only while the check still runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending: Option<bool>,
}

/// `hello.scene_renderer_missing` (`worker::renderer::missing_json`).
#[derive(JsonSchema)]
pub struct RendererMissing {
    pub reason: String,
    pub detail: String,
}

/// `hello.vram_hold` / `state.vram_hold` (`Runtime::vram_hold_json`).
#[derive(JsonSchema)]
pub struct VramHold {
    pub reason: String,
    pub stand_in: Option<String>,
    pub mode: String,
    pub phase: String,
    pub sources: Vec<String>,
    pub free_mib: Option<f64>,
    pub needed_mib: Option<f64>,
    pub since_ms: f64,
}

/// `hello.vram_switch` / `state.vram_switch` (`Runtime::vram_switch_json`).
#[derive(JsonSchema)]
pub struct VramSwitch {
    pub program: String,
    pub from: Option<String>,
    pub to: Option<String>,
    pub reason: String,
}

/// `state`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StateResult {
    /// Every node by id ([`GraphNode`]).
    #[schemars(with = "BTreeMap<String, GraphNode>")]
    pub graph: Value,
    pub transitions: Vec<TransitionStatus>,
    pub programs: Vec<ProgramStatus>,
    pub clock: StateClock,
    pub outputs: Vec<OutputState>,
    pub backend: &'static str,
    /// Every live source id.
    pub sources: Vec<String>,
    /// The wallpaper parked while no output is left, else null.
    pub parked: Option<String>,
    /// Every scene source's worker (the `workers` probe's entries).
    pub workers: Vec<Value>,
    /// The covered Signal's source, each output's cover, the hold.
    pub cover: Value,
    #[schemars(with = "Option<VramHold>")]
    pub vram_hold: Value,
    #[schemars(with = "Option<VramSwitch>")]
    pub vram_switch: Value,
}

/// `state.clock`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StateClock {
    pub mode: &'static str,
    /// The player clock (pause-excised).
    pub now_ms: f64,
}

/// One `state.outputs[]`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OutputState {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub hz: u32,
    pub refresh_mhz: u32,
    /// The restored source its layer shows at its `Ready`, else null.
    pub pending: Option<String>,
}

/// `create`, `headless.add_output`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IdResult {
    pub id: String,
}

/// `destroy`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DestroyResult {
    /// How long until the source is gone (an audible one ramps out first); 0 = gone now.
    pub ramp_ms: f64,
}

/// `set`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetResult {
    /// Every node the path resolved to (`[]`: a broadcast alias matching nothing now).
    pub targets: Vec<String>,
}

/// `get`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GetResult {
    /// Typed as `props.<kind>.properties.<prop>`.
    pub value: Value,
}

/// `animate`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnimateResult {
    pub corr: String,
    pub targets: Vec<String>,
}

/// `transition`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TransitionResult {
    pub corr: String,
    /// B's source id.
    pub to: Option<String>,
    /// Present (true) when no output was left: B replaced the parked wallpaper.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parked: Option<bool>,
}

/// `outbox.read`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OutboxReadResult {
    /// Oldest first.
    #[schemars(with = "Vec<OutboxEntry>")]
    pub events: Vec<Value>,
    /// The newest seq ever appended (0 = none).
    pub last_seq: u64,
    /// Entries before this seq were dropped by the bound, else null.
    pub dropped_before: Option<u64>,
}

/// `subscribe`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SubscribeResult {
    /// Every topic this connection now gets.
    pub topics: Vec<String>,
}

/// `effects`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EffectsResult {
    pub ids: Vec<String>,
}

/// `logs`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LogsResult {
    #[schemars(with = "Vec<LogRecord>")]
    pub events: Vec<Value>,
}

/// `stop`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StopResult {
    /// The sources being retired.
    pub stopping: Vec<String>,
}

/// `automute.release`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AutomuteReleaseResult {
    /// false = nothing was auto-muted.
    pub released: bool,
}

/// `scene.prewarm`.
#[derive(Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PrewarmResult {
    /// false = asked for already this run.
    pub queued: bool,
}

/// `capture`.
#[derive(JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CaptureResult {
    pub path: String,
    pub width: u32,
    pub height: u32,
}

// ---------------------------------------------------------------- args

/// No arguments.
#[derive(JsonSchema)]
pub struct NoArgs {}

/// The node kinds `create` makes.
#[derive(JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CreateKind {
    Source,
    Layer,
    Effect,
    Program,
}

/// `create`.
#[derive(JsonSchema)]
pub struct CreateArgs {
    pub kind: CreateKind,
    /// Generated when absent; never contains `.` or `*`.
    pub id: Option<String>,
    /// Typed as `props.<kind>`.
    pub props: Option<Map<String, Value>>,
}

/// `destroy`.
#[derive(JsonSchema)]
pub struct IdArgs {
    pub id: String,
}

/// `set`.
#[derive(JsonSchema)]
pub struct SetArgs {
    /// `<node or alias>.<prop>` (`srcs:*.gain.user`, `player.paused`).
    pub path: String,
    /// Typed as `props.<kind>.properties.<prop>`.
    pub value: Value,
}

/// `get`.
#[derive(JsonSchema)]
pub struct PathArgs {
    pub path: String,
}

/// `animate`'s curves.
#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CurveName {
    Linear,
    Smoothstep,
    EqualPowerOut,
    EqualPowerIn,
    Step,
}

/// `animate`'s units.
#[derive(JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AnimUnitName {
    /// `from` / `to` in the property's own unit (dB for gains).
    Scalar,
    /// `from` / `to` linear amplitude, emitted as dB (gain slots only).
    GainLinear,
}

/// `animate`.
#[derive(JsonSchema)]
pub struct AnimateArgs {
    pub path: String,
    pub to: f64,
    /// 0–3 600 000.
    pub duration_ms: f64,
    pub curve: Option<CurveName>,
    pub from: Option<f64>,
    pub unit: Option<AnimUnitName>,
}

/// `cancel`.
#[derive(JsonSchema)]
pub struct CorrArgs {
    pub corr: String,
}

/// `program.play`'s start points.
#[derive(JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum StartFromName {
    Start,
    Resume,
    Index,
}

/// `program.play`.
#[derive(JsonSchema)]
pub struct ProgramPlayArgs {
    pub id: String,
    pub from: Option<StartFromName>,
    /// With `from: index`.
    pub index: Option<u64>,
}

/// `program.next` / `program.prev` / `program.random`.
#[derive(JsonSchema)]
pub struct ProgramStepArgs {
    pub id: String,
    pub index: Option<u64>,
}

/// `scene.prewarm`.
#[derive(JsonSchema)]
pub struct PrewarmArgs {
    pub path: String,
    /// The folder to build from (a preset's base scene); default `path`.
    pub scene_dir: Option<String>,
    pub scene_props: Option<Map<String, Value>>,
}

/// `subscribe`.
#[derive(JsonSchema)]
pub struct SubscribeArgs {
    /// Kind prefixes (`transition.`, `scene.renderer_`).
    pub topics: Vec<String>,
}

/// `capture`.
#[derive(JsonSchema)]
pub struct CaptureArgs {
    /// An output, its main layer, or a source.
    pub target: String,
    /// An absolute PNG path.
    pub path: String,
}

/// `logs`' levels.
#[derive(JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LevelName {
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

/// `logs`.
#[derive(JsonSchema)]
pub struct LogsArgs {
    pub comp: Option<String>,
    pub corr: Option<String>,
    pub min_level: Option<LevelName>,
    pub kind_prefix: Option<String>,
    /// 1–10 000 (default 200).
    pub limit: Option<f64>,
}

/// `probe`.
#[derive(JsonSchema)]
pub struct ProbeArgs {
    /// `list` names every probe.
    pub name: String,
    pub args: Option<Map<String, Value>>,
}

/// `step`.
#[derive(JsonSchema)]
pub struct StepArgs {
    pub ms: f64,
}

/// `outbox.read`.
#[derive(JsonSchema)]
pub struct OutboxReadArgs {
    pub after: Option<u64>,
    /// 1–2000 (default 500).
    pub limit: Option<u64>,
}

/// `outbox.ack`.
#[derive(JsonSchema)]
pub struct OutboxAckArgs {
    /// Everything ≤ it is stored by the backend.
    pub seq: u64,
}

/// `headless.add_output`.
#[derive(JsonSchema)]
pub struct AddOutputArgs {
    pub name: String,
    pub width: f64,
    pub height: f64,
    /// Default 60.
    pub hz: Option<f64>,
    /// Its desktop position; default right of the others.
    pub x: Option<f64>,
    pub y: Option<f64>,
}

/// `headless.remove_output`.
#[derive(JsonSchema)]
pub struct NameArgs {
    pub name: String,
}

/// `headless.pointer`.
#[derive(JsonSchema)]
pub struct PointerArgs {
    pub output: String,
    pub x: f64,
    pub y: f64,
    pub buttons: Option<f64>,
    /// The pointer came onto the output here.
    pub entered: Option<bool>,
}

/// `headless.cover`'s states.
#[derive(JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum CoverStateName {
    #[serde(rename = "none")]
    Uncovered,
    Maximized,
    Fullscreen,
}

/// `headless.cover`.
#[derive(JsonSchema)]
pub struct CoverArgs {
    /// An output, or `*`.
    pub output: String,
    pub state: CoverStateName,
    pub app_id: Option<String>,
    pub pid: Option<f64>,
}

// ---------------------------------------------------------------- events (declared)

/// `source.broken`: a scene's worker crashed past its restart budget (an outbox fact).
#[derive(JsonSchema)]
pub struct SourceBrokenEvent {
    pub id: String,
    pub path: String,
    pub scene_id: Value,
    pub reason: Option<String>,
    pub restarts: Value,
    /// The crash record's file.
    pub record: String,
    /// `last_frame` | `preview` | `nothing`.
    pub shows: String,
}

/// `scene.loudness`: a scene's loudness for one audio configuration (an outbox fact).
#[derive(JsonSchema)]
pub struct SceneLoudnessEvent {
    pub id: String,
    pub path: String,
    pub key: String,
    pub lufs: f64,
    pub peak_dbfs: Option<f64>,
    pub seconds: f64,
    pub complete: bool,
    /// Seeds the next play's measurement.
    pub state: Option<Map<String, Value>>,
}

/// `scene.vram_exceeded`: the VRAM guard stopped a scene's worker (an outbox fact).
#[derive(JsonSchema)]
pub struct SceneVramExceededEvent {
    pub id: String,
    pub path: String,
    pub used_mib: f64,
    pub limit_mib: f64,
}

/// `scene.renderer_missing`: a worker couldn't load the scene renderer (an outbox fact when it
/// marks the renderer missing). `id` / `path` name the scene it was for, if any.
#[derive(JsonSchema)]
pub struct SceneRendererMissingEvent {
    pub reason: String,
    pub detail: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// `scene.renderer_found`: a worker (or the probe's) loads the renderer again.
#[derive(JsonSchema)]
pub struct SceneRendererFoundEvent {
    pub via: String,
}

/// `scene.fonts`: which of a loaded scene's fonts this machine shows with stand-ins.
#[derive(JsonSchema)]
pub struct SceneFontsEvent {
    pub id: String,
    pub path: String,
    pub stand_ins: Vec<StandIn>,
}

/// `source.rejected`: a value a source refused (it keeps playing).
#[derive(JsonSchema)]
pub struct SourceRejectedEvent {
    pub id: String,
    pub prop: String,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// `vram.held` (and `vram.waiting`, its moving numbers): the low-VRAM hold took the wallpapers.
#[derive(JsonSchema)]
pub struct VramHeldEvent {
    pub sources: Vec<String>,
    pub reason: String,
    pub mode: String,
    pub stand_in: Option<String>,
    pub free_mib: f64,
    pub needed_mib: f64,
    pub total_mib: f64,
}

/// `player.user_paused`: the user's pause (`player.paused`) changed. Unlike `player.paused` (the effective pause, which a
/// cover hold or the low-VRAM hold also moves) it never fires for a hold.
#[derive(JsonSchema)]
pub struct UserPausedEvent {
    pub paused: bool,
}

/// `vram.released`: the hold let go.
#[derive(JsonSchema)]
pub struct VramReleasedEvent {
    /// `switched` when `switch` mode's lighter item took over.
    pub reason: String,
    pub sources: Vec<String>,
}

/// `vram.switched`: `switch` mode plays a lighter item in a held one's place (or, with none,
/// keeps the hold's still: `stand_in`).
#[derive(JsonSchema)]
pub struct VramSwitchedEvent {
    pub from: Option<String>,
    pub to: Option<String>,
    pub reason: String,
    pub free_mib: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stand_in: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub needed_mib: Option<f64>,
}

/// `vram.switch_ended`.
#[derive(JsonSchema)]
pub struct VramSwitchEndedEvent {
    pub reason: String,
    pub program: String,
    pub from: Option<String>,
    pub to: Option<String>,
}

/// `program.created` / `program.destroyed` / `program.empty`.
#[derive(JsonSchema)]
pub struct ProgramIdEvent {
    pub id: String,
}

/// `program.current`: what a program plays now.
#[derive(JsonSchema)]
pub struct ProgramCurrentEvent {
    pub id: String,
    pub index: i64,
    pub path: String,
    pub from: Option<String>,
    pub reason: String,
    pub corr: Option<String>,
    pub resumed: bool,
}

/// `program.failed`: an item failed; the program backs off and skips it.
#[derive(JsonSchema)]
pub struct ProgramFailedEvent {
    pub id: String,
    pub path: String,
    pub reason: String,
}

/// `probe {name: "snapshot"}` (`probe::snapshot`).
#[derive(JsonSchema)]
pub struct SnapshotProbe {
    pub path: String,
    /// How long the last write took.
    pub last_write_ms: f64,
    pub since_last_write_ms: Option<f64>,
}

/// `liascape-player scene-check`'s stdout line.
#[derive(JsonSchema)]
pub struct SceneCheckOutput {
    pub ok: bool,
    pub reason: Option<String>,
    pub assets_dir: Option<String>,
    /// As `hello.scene_renderer_missing`.
    pub renderer_missing: Option<RendererMissing>,
}

// ---------------------------------------------------------------- graph nodes and props

/// Every node kind, as `state.graph`'s `kind` names it.
const NODE_KINDS: [(NodeKind, &str); 6] = [
    (NodeKind::Player, "player"),
    (NodeKind::Output, "output"),
    (NodeKind::Layer, "layer"),
    (NodeKind::Source, "source"),
    (NodeKind::Effect, "effect"),
    (NodeKind::Program, "program"),
];

fn schema(v: Value) -> Schema {
    match v {
        Value::Object(m) => Schema::from(m),
        Value::Bool(b) => Schema::from(b),
        other => panic!("not a schema: {other}"),
    }
}

/// One property's value as `set` checks it ([`props::validate_value`]).
fn prop_schema(generator: &mut SchemaGenerator, def: &PropDef) -> Value {
    let mut s = match def.ty {
        PropType::Bool => json!({"type": "boolean"}),
        PropType::F64 => json!({"type": "number"}),
        PropType::I64 => json!({"type": "integer"}),
        PropType::Str => json!({"type": "string"}),
        PropType::Enum(variants) => json!({"type": "string", "enum": variants}),
        PropType::List3 => {
            json!({"type": "array", "items": {"type": "number"}, "minItems": 3, "maxItems": 3})
        }
        PropType::List4 => {
            json!({"type": "array", "items": {"type": "number"}, "minItems": 4, "maxItems": 4})
        }
        PropType::Map | PropType::SourceProps | PropType::Transition => json!({"type": "object"}),
        PropType::Items => {
            let item = generator.subschema_for::<ProgramItem>();
            json!({"type": "array", "items": item, "maxItems": props::PROGRAM_ITEMS_MAX})
        }
    };
    if let Some((lo, hi)) = def.range {
        s["minimum"] = json!(lo);
        s["maximum"] = json!(hi);
    }
    if def.readonly {
        s["readOnly"] = json!(true);
    }
    s
}

/// `props.<kind>`: every property `set`/`get` know on a node of `kind`. A source's gain slots
/// are `gain.<slot>` (dB).
fn kind_props(generator: &mut SchemaGenerator, kind: NodeKind) -> Map<String, Value> {
    let mut out = Map::new();
    for (name, def) in props::schema_for_kind(kind) {
        out.insert(name.to_string(), prop_schema(generator, &def));
    }
    if kind == NodeKind::Source {
        for slot in GainSlot::ALL {
            out.insert(format!("gain.{}", slot.as_str()), json!({"type": "number"}));
        }
    }
    out
}

/// One node of `state.graph`: `kind` and every property its kind defines (defaults included);
/// a source's `kind` is its source kind, and it carries `gain` (the slots set, dB) and
/// `gain_effective_db`.
pub struct GraphNode;

impl JsonSchema for GraphNode {
    fn schema_name() -> Cow<'static, str> {
        "GraphNode".into()
    }

    fn json_schema(generator: &mut SchemaGenerator) -> Schema {
        let mut any_of = Vec::new();
        for (kind, name) in NODE_KINDS {
            let mut properties = Map::new();
            for (prop, def) in props::schema_for_kind(kind) {
                properties.insert(prop.to_string(), prop_schema(generator, &def));
            }
            if kind == NodeKind::Source {
                properties.insert(
                    "gain".into(),
                    json!({"type": "object", "additionalProperties": {"type": "number"}}),
                );
                properties.insert("gain_effective_db".into(), json!({"type": "number"}));
            } else {
                properties.insert("kind".into(), json!({"const": name}));
            }
            any_of.push(json!({
                "title": name,
                "type": "object",
                "properties": properties,
                "required": ["kind"],
            }));
        }
        schema(json!({ "anyOf": any_of }))
    }
}

// ---------------------------------------------------------------- the document

/// Every verb: `(name, args, result)` schemas. `result` true = not described (debugging and
/// headless-only replies the backend never reads).
fn verbs(
    args: &mut SchemaGenerator,
    out: &mut SchemaGenerator,
) -> Vec<(&'static str, Schema, Schema)> {
    let any = || Schema::from(true);
    vec![
        ("hello", args.subschema_for::<NoArgs>(), out.subschema_for::<HelloResult>()),
        ("create", args.subschema_for::<CreateArgs>(), out.subschema_for::<IdResult>()),
        ("destroy", args.subschema_for::<IdArgs>(), out.subschema_for::<DestroyResult>()),
        ("set", args.subschema_for::<SetArgs>(), out.subschema_for::<SetResult>()),
        ("get", args.subschema_for::<PathArgs>(), out.subschema_for::<GetResult>()),
        ("animate", args.subschema_for::<AnimateArgs>(), out.subschema_for::<AnimateResult>()),
        (
            "transition",
            args.subschema_for::<TransitionReq>(),
            out.subschema_for::<TransitionResult>(),
        ),
        ("cancel", args.subschema_for::<CorrArgs>(), out.subschema_for::<Empty>()),
        (
            "program.play",
            args.subschema_for::<ProgramPlayArgs>(),
            out.subschema_for::<ProgramVerbResult>(),
        ),
        (
            "program.next",
            args.subschema_for::<ProgramStepArgs>(),
            out.subschema_for::<ProgramVerbResult>(),
        ),
        (
            "program.prev",
            args.subschema_for::<ProgramStepArgs>(),
            out.subschema_for::<ProgramVerbResult>(),
        ),
        (
            "program.random",
            args.subschema_for::<ProgramStepArgs>(),
            out.subschema_for::<ProgramVerbResult>(),
        ),
        (
            "scene.prewarm",
            args.subschema_for::<PrewarmArgs>(),
            out.subschema_for::<PrewarmResult>(),
        ),
        (
            "automute.release",
            args.subschema_for::<NoArgs>(),
            out.subschema_for::<AutomuteReleaseResult>(),
        ),
        ("state", args.subschema_for::<NoArgs>(), out.subschema_for::<StateResult>()),
        (
            "subscribe",
            args.subschema_for::<SubscribeArgs>(),
            out.subschema_for::<SubscribeResult>(),
        ),
        ("capture", args.subschema_for::<CaptureArgs>(), out.subschema_for::<CaptureResult>()),
        ("logs", args.subschema_for::<LogsArgs>(), out.subschema_for::<LogsResult>()),
        ("probe", args.subschema_for::<ProbeArgs>(), any()),
        ("effects", args.subschema_for::<NoArgs>(), out.subschema_for::<EffectsResult>()),
        ("stop", args.subschema_for::<NoArgs>(), out.subschema_for::<StopResult>()),
        ("quit", args.subschema_for::<NoArgs>(), out.subschema_for::<Empty>()),
        ("step", args.subschema_for::<StepArgs>(), any()),
        (
            "outbox.read",
            args.subschema_for::<OutboxReadArgs>(),
            out.subschema_for::<OutboxReadResult>(),
        ),
        ("outbox.ack", args.subschema_for::<OutboxAckArgs>(), out.subschema_for::<Empty>()),
        (
            "headless.add_output",
            args.subschema_for::<AddOutputArgs>(),
            out.subschema_for::<IdResult>(),
        ),
        (
            "headless.remove_output",
            args.subschema_for::<NameArgs>(),
            out.subschema_for::<Empty>(),
        ),
        ("headless.pointer", args.subschema_for::<PointerArgs>(), any()),
        ("headless.cover", args.subschema_for::<CoverArgs>(), out.subschema_for::<Empty>()),
    ]
}

/// Every event kind the schema describes (the backend's `LiascapePlayerClient.Topics`).
fn events(out: &mut SchemaGenerator) -> Vec<(&'static str, Schema)> {
    vec![
        ("transition.*", out.subschema_for::<TransitionEvent>()),
        ("source.broken", out.subschema_for::<SourceBrokenEvent>()),
        ("source.rejected", out.subschema_for::<SourceRejectedEvent>()),
        ("scene.loudness", out.subschema_for::<SceneLoudnessEvent>()),
        ("scene.vram_exceeded", out.subschema_for::<SceneVramExceededEvent>()),
        ("scene.renderer_missing", out.subschema_for::<SceneRendererMissingEvent>()),
        ("scene.renderer_found", out.subschema_for::<SceneRendererFoundEvent>()),
        ("scene.fonts", out.subschema_for::<SceneFontsEvent>()),
        ("player.user_paused", out.subschema_for::<UserPausedEvent>()),
        ("vram.held", out.subschema_for::<VramHeldEvent>()),
        ("vram.waiting", out.subschema_for::<VramHeldEvent>()),
        ("vram.released", out.subschema_for::<VramReleasedEvent>()),
        ("vram.switched", out.subschema_for::<VramSwitchedEvent>()),
        ("vram.switch_ended", out.subschema_for::<VramSwitchEndedEvent>()),
        ("program.created", out.subschema_for::<ProgramIdEvent>()),
        ("program.destroyed", out.subschema_for::<ProgramIdEvent>()),
        ("program.empty", out.subschema_for::<ProgramIdEvent>()),
        ("program.current", out.subschema_for::<ProgramCurrentEvent>()),
        ("program.failed", out.subschema_for::<ProgramFailedEvent>()),
    ]
}

/// The whole schema. Requests come from a generator with the deserialize contract, replies and
/// events from one with the serialize contract; both put their definitions under `$defs`, and a
/// type both use must come out the same from each (true of the plain enums they share).
pub fn document() -> Value {
    let mut args = SchemaSettings::draft2020_12().for_deserialize().into_generator();
    let mut out = SchemaSettings::draft2020_12().for_serialize().into_generator();

    let mut verb_map = Map::new();
    for (name, a, r) in verbs(&mut args, &mut out) {
        verb_map.insert(name.into(), json!({ "args": a, "result": r }));
    }
    let mut event_map = Map::new();
    for (kind, s) in events(&mut out) {
        event_map.insert(kind.into(), json!(s));
    }
    let mut prop_map = Map::new();
    for (kind, name) in NODE_KINDS {
        let properties = kind_props(&mut out, kind);
        prop_map.insert(name.into(), json!({"type": "object", "properties": properties}));
    }
    let envelope = json!({
        "request": args.subschema_for::<RequestLine>(),
        "reply_ok": out.subschema_for::<OkReplyLine>(),
        "reply_error": out.subschema_for::<ErrReplyLine>(),
        "event": out.subschema_for::<EventLine>(),
    });
    let outbox_entry = out.subschema_for::<OutboxEntry>();
    let scene_check = out.subschema_for::<SceneCheckOutput>();
    let snapshot_probe = out.subschema_for::<SnapshotProbe>();

    let mut defs = out.take_definitions(true);
    for (name, def) in args.take_definitions(true) {
        match defs.get(&name) {
            Some(existing) if *existing != def => panic!(
                "`{name}` reads differently from how it is written; give the request side its own \
                 type"
            ),
            Some(_) => {}
            None => {
                defs.insert(name, def);
            }
        }
    }
    let defs: BTreeMap<String, Value> = defs.into_iter().collect();

    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "liascape-player command API",
        "description": format!(
            "JSON Lines over the player's unix socket (docs/player/modules/command-api.md). \
             Generated from src/player/src/api/schema.rs by src/player/tests/api_schema.rs \
             (LIASCAPE_WRITE_API_SCHEMA=1); never edit by hand. Protocol {PROTOCOL}."
        ),
        "protocol": PROTOCOL,
        "envelope": envelope,
        "verbs": verb_map,
        "events": event_map,
        "outbox_entry": outbox_entry,
        "props": prop_map,
        "probes": { "snapshot": snapshot_probe },
        "cli": { "scene-check": scene_check },
        "$defs": defs,
    })
}

/// [`document`] as the committed file holds it: pretty, keys sorted, one trailing newline.
pub fn document_string() -> String {
    let mut s = serde_json::to_string_pretty(&document()).expect("a JSON value serializes");
    s.push('\n');
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `args` keys a verb's handler reads (`arg_str(args, "k")`, `args.get("k")`, …), from
    /// `handlers.rs` itself, so a key renamed in a handler and not here (or the reverse) fails.
    fn keys_read(src: &str, fns: &[&str]) -> std::collections::BTreeSet<String> {
        let mut keys = std::collections::BTreeSet::new();
        for f in fns {
            let start = src
                .find(&format!("\nfn {f}("))
                .unwrap_or_else(|| panic!("handlers.rs has no `fn {f}`"));
            let rest = &src[start + 1..];
            let end = rest[1..].find("\nfn ").map_or(rest.len(), |e| e + 1);
            let body: String = rest[..end].chars().filter(|c| !c.is_whitespace()).collect();
            for pat in ["(args,\"", "args.get(\""] {
                for (i, _) in body.match_indices(pat) {
                    let k = &body[i + pat.len()..];
                    keys.insert(k[..k.find('"').expect("a closing quote")].to_string());
                }
            }
        }
        keys
    }

    fn resolve<'a>(doc: &'a Value, s: &'a Value) -> &'a Value {
        match s.get("$ref").and_then(Value::as_str) {
            Some(r) => {
                let name = r.strip_prefix("#/$defs/").expect("a local ref");
                &doc["$defs"][name]
            }
            None => s,
        }
    }

    #[test]
    fn handler_args_match_the_schema() {
        let src = include_str!("handlers.rs");
        let doc = document();
        // verb → the handler functions that read its args; keys a shared body reads that this
        // verb never gets
        let table: &[(&str, &[&str], &[&str])] = &[
            ("hello", &["hello"], &[]),
            ("create", &["create"], &[]),
            ("destroy", &["destroy"], &[]),
            ("set", &["set"], &[]),
            ("get", &["get"], &[]),
            ("animate", &["animate"], &[]),
            ("cancel", &["cancel"], &[]),
            ("program.play", &["program_verb"], &[]),
            ("program.next", &["program_verb"], &["from"]),
            ("program.prev", &["program_verb"], &["from"]),
            ("program.random", &["program_verb"], &["from"]),
            ("scene.prewarm", &["scene_prewarm"], &[]),
            ("automute.release", &["automute_release"], &[]),
            ("state", &["state"], &[]),
            ("subscribe", &["subscribe"], &[]),
            ("capture", &["capture", "capture_start"], &[]),
            ("logs", &["logs"], &[]),
            ("probe", &["probe"], &[]),
            ("effects", &["effects"], &[]),
            ("stop", &["stop"], &[]),
            ("quit", &["quit"], &[]),
            ("step", &["step_args"], &[]),
            ("outbox.read", &["outbox_read"], &[]),
            ("outbox.ack", &["outbox_ack"], &[]),
            ("headless.add_output", &["add_output"], &[]),
            ("headless.remove_output", &["remove_output"], &[]),
            ("headless.pointer", &["headless_pointer"], &[]),
            ("headless.cover", &["headless_cover"], &[]),
        ];
        let verbs: Vec<&str> = super::super::handlers::VERBS.iter().map(|(n, _, _)| *n).collect();
        for v in &verbs {
            assert!(
                *v == "transition" || table.iter().any(|(n, _, _)| n == v),
                "verb {v} has no row here: add its handler functions"
            );
            assert!(doc["verbs"].get(*v).is_some(), "verb {v} is missing from the schema");
        }
        for (verb, fns, not_here) in table {
            let mut read = keys_read(src, fns);
            for k in *not_here {
                read.remove(*k);
            }
            let args = resolve(&doc, &doc["verbs"][*verb]["args"]);
            let declared: std::collections::BTreeSet<String> = args["properties"]
                .as_object()
                .map(|m| m.keys().cloned().collect())
                .unwrap_or_default();
            assert_eq!(
                read, declared,
                "{verb}: the keys its handler reads vs. its args struct in api/schema.rs"
            );
        }
    }

    #[test]
    fn every_node_kind_has_its_props() {
        let doc = document();
        for (kind, name) in NODE_KINDS {
            let props = doc["props"][name]["properties"].as_object().expect("an object");
            assert_eq!(
                props.len(),
                props::schema_for_kind(kind).len()
                    + if kind == NodeKind::Source { GainSlot::ALL.len() } else { 0 },
                "props.{name}"
            );
        }
        assert_eq!(doc["props"]["player"]["properties"]["paused"]["type"], "boolean");
    }
}
