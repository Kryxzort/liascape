//! The persisted state snapshot (spec §4.1 "Supervision"): what the player
//! shows, written to `<state>/snapshot.json` so a restarted player (`serve --restore`, the
//! supervisor's respawn after a crash) comes back with the same wallpaper at the same place.
//!
//! **Content.** `version` ([`VERSION`]), `saved_unix_ms`; `player` — the Player node's
//! settable props (`debug`); `outputs` — per present connector: its main layer's `content`
//! (a source id from `sources`, or `null`), its settable output props (`layer`, `paused`)
//! and its main layer's settings (`fit`, `viewport`, `opacity`); `output_props` — the
//! remembered props of connectors that are not present (an unplugged monitor keeps its
//! `layer` and, as data, its wallpaper: `screen_memory`); `sources` — per referenced source: `kind`, `path`, `position`, `paused`,
//! `speed`, `loop`, `gains` (every set slot except the transient `xfade`/`anticlick`) and
//! every other settable per-source prop (`color`, `hwdec`, `no_audio`, …); `parked` — the
//! parked wallpaper (`{id, resume_paused, connector}`), if any.
//!
//! **Excluded:** transient nodes — effects, `snapshot`-kind sources, graves, held A's,
//! every in-flight transition's scaffolding. **A transition in flight is saved as its
//! target B** on the outputs it covers: B's own props, playing (`paused: false` — the
//! recipe holds B paused only until it starts), `xfade`/`anticlick` left out (0 dB), and
//! its position (= its requested start until it has started playing) — **except an
//! `align: end` one still waiting for A's end**, saved as A where it plays (B would cut A's
//! remaining play short; the backend re-arms the switch on the restarted player). A numeric prop that
//! is animating is saved at the animation's **target** — never mid-ramp; once the
//! animation is over, the prop's own value (a `set` after it must win —
//! `Animator::live_target_of`).
//!
//! **Positions** are what the source reports (`time_pos`, once ready; before that the
//! requested `position`). `--restore` seeks to the saved position exactly — no
//! elapsed-since-save compensation: the snapshot is refreshed every [`REFRESH`] while a
//! video plays, so a restart resumes ≤ 2 s (plus the restart) behind, never ahead.
//!
//! **Writing** (`Writer`): atomic — `snapshot.json.tmp` written + `fsync`ed, renamed over
//! `snapshot.json`, the directory `fsync`ed — on a writer thread (`lia-snapshot`), so an
//! `fsync` never stalls the render loop. When to write is the runtime's call (`docs/player/modules/persistence.md`
//! `docs/player/modules/persistence.md`): [`DEBOUNCE`] after the first unsaved graph change,
//! every [`REFRESH`] while a video plays, and once more on a clean exit.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::anim::{Animator, PropPath};
use crate::graph::props::schema_for_kind;
use crate::graph::{Graph, NodeKind, PropType, PropValue};
use crate::log::{self, Level};
use crate::recipes::program::store::ProgramSnap;
use crate::recipes::{Align, TransitionStatus};
use crate::screen_memory;

/// The snapshot format this player writes and reads; any other `version` is invalid.
pub const VERSION: u32 = 1;
/// The snapshot file in the state dir.
pub const FILE: &str = "snapshot.json";
/// Where an invalid snapshot is moved for inspection (the next write replaces `FILE`).
pub const INVALID_FILE: &str = "snapshot.invalid.json";
const TMP_FILE: &str = "snapshot.json.tmp";
/// A change is saved this long after the first unsaved change (a burst = one write).
pub const DEBOUNCE: Duration = Duration::from_millis(250);
/// While a video plays, the snapshot is refreshed this often (positions move without a
/// graph change).
pub const REFRESH: Duration = Duration::from_secs(2);

/// Gain slots that are recipe/anti-click scaffolding, restored at 0 dB.
const TRANSIENT_GAINS: [&str; 3] = ["xfade", "anticlick", "pause"];
/// Source props stored as `SourceSnap` fields (not in its `props`).
const SOURCE_FIELDS: [&str; 6] = ["kind", "path", "paused", "speed", "loop", "position"];

/// The whole snapshot (module doc).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub version: u32,
    #[serde(default)]
    pub saved_unix_ms: u64,
    #[serde(default)]
    pub player: Map<String, Value>,
    /// Present connector → what it shows.
    #[serde(default)]
    pub outputs: BTreeMap<String, OutputSnap>,
    /// Connectors not present → what they keep (`screen_memory`).
    #[serde(default)]
    pub output_props: BTreeMap<String, Map<String, Value>>,
    /// Saved source id → the source (ids are only references inside this file; a restore
    /// mints fresh ids).
    #[serde(default)]
    pub sources: BTreeMap<String, SourceSnap>,
    #[serde(default)]
    pub parked: Option<ParkedSnap>,
    /// Each program's dynamic state (cursor, history, play time, countdown —
    /// `recipes::program::store`; its configuration and order are `program.json`).
    /// Additive: a file without it parses ([`VERSION`] stays 1).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub programs: Vec<ProgramSnap>,
}

/// One present output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OutputSnap {
    /// A key of [`Snapshot::sources`], or `None` (the output showed nothing).
    pub content: Option<String>,
    /// What shows there if `content`, a switch's B that hasn't shown yet, never does (a key of
    /// [`Snapshot::sources`]): the wallpaper `--switch-follows` left unopened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub standby: Option<String>,
    /// How `standby` lies there (`span`, `fit`), where `content` comes with its own; a `span` with
    /// the monitor it belongs to, like `props`.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub standby_layout: Map<String, Value>,
    /// Settable output props (`layer`, `paused`) that differ from their defaults; beside any, any
    /// such setting of `layer` or a `content`, the monitor they belong to (`make`, `model`).
    #[serde(default)]
    pub props: Map<String, Value>,
    /// The main layer's settings (`fit`, `viewport`, `opacity`).
    #[serde(default)]
    pub layer: Map<String, Value>,
}

/// One source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SourceSnap {
    pub kind: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub position: f64,
    #[serde(default)]
    pub paused: bool,
    #[serde(default = "one")]
    pub speed: f64,
    #[serde(rename = "loop", default)]
    pub looped: bool,
    /// Set gain slots in dB, `xfade`/`anticlick` excluded.
    #[serde(default)]
    pub gains: BTreeMap<String, f64>,
    /// Every other settable per-source prop.
    #[serde(default)]
    pub props: Map<String, Value>,
    /// It was a playing video when saved (diagnostic).
    #[serde(default)]
    pub playing: bool,
    /// It was the target B of an in-flight transition (saved as if the transition had
    /// completed).
    #[serde(default)]
    pub transition_target: bool,
    /// A scene past its restart budget — restored as its preview, no worker.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub broken: bool,
}

fn one() -> f64 {
    1.0
}

/// The parked wallpaper (kept while no output exists).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParkedSnap {
    /// A key of [`Snapshot::sources`].
    pub id: String,
    /// Whether it stays paused when shown again.
    pub resume_paused: bool,
    /// The connector it was parked for (shown when that connector appears), if any.
    #[serde(default)]
    pub connector: Option<String>,
    /// The group of the outputs it was last shown on, if known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

impl SourceSnap {
    /// The `create` props that recreate this source (`position` = the saved position).
    pub fn create_props(&self) -> Map<String, Value> {
        let mut m = self.props.clone();
        m.insert("kind".into(), json!(self.kind));
        if !self.path.is_empty() {
            m.insert("path".into(), json!(self.path));
        }
        m.insert("position".into(), json!(self.position));
        m.insert("paused".into(), json!(self.paused));
        m.insert("speed".into(), json!(self.speed));
        m.insert("loop".into(), json!(self.looped));
        for (slot, db) in &self.gains {
            m.insert(format!("gain.{slot}"), json!(db));
        }
        if self.broken {
            // Read-only, seeded at create: the scene comes back as its preview, no worker.
            m.insert("broken".into(), json!(true));
        }
        m
    }
}

/// What [`capture`] reads.
pub struct Capture<'a> {
    pub graph: &'a Graph,
    pub anim: &'a Animator,
    /// The runtime's user-setting gain ramps (unpaused clock) — a gain saved mid-ramp is
    /// saved at its target, whichever animator moves it.
    pub setting_anim: &'a Animator,
    pub transitions: &'a [TransitionStatus],
    /// The parked wallpaper (its live id) — `resume_paused` is what it's saved with.
    pub parked: Option<ParkedSnap>,
    /// Remembered props of connectors that are not present.
    pub remembered: &'a BTreeMap<String, Map<String, Value>>,
    /// Restored sources → the connectors whose layer shows them at their `Ready`: saved as
    /// those outputs' content (`Runtime::pending_show`).
    pub pending: &'a BTreeMap<String, BTreeSet<String>>,
    /// Connector → what shows there if the switch on its way fails (`Runtime::standby_on`).
    pub standby: &'a BTreeMap<String, Standby>,
}

/// The wallpaper standing by on an output ([`OutputSnap::standby`]).
#[derive(Debug, Clone)]
pub struct Standby {
    pub id: String,
    /// The output's `span` and its main layer's `fit` with it on screen.
    pub layout: [PropValue; 2],
    /// Those of the restored source the layer waits for: the graph's are the other one's while that
    /// shows meanwhile.
    pub waited: Option<[PropValue; 2]>,
}

fn get_str(g: &Graph, id: &str, prop: &str) -> String {
    match g.get(&PropPath(format!("{id}.{prop}"))) {
        Ok(PropValue::Str(s)) => s,
        _ => String::new(),
    }
}

fn get_bool(g: &Graph, id: &str, prop: &str) -> bool {
    matches!(
        g.get(&PropPath(format!("{id}.{prop}"))),
        Ok(PropValue::Bool(true))
    )
}

fn get_f64(g: &Graph, id: &str, prop: &str) -> Option<f64> {
    match g.get(&PropPath(format!("{id}.{prop}"))) {
        Ok(PropValue::F64(f)) => Some(f),
        Ok(PropValue::I64(i)) => Some(i as f64),
        _ => None,
    }
}

/// `id`'s settable props of `kind` (minus `skip`), numbers at their animation target.
/// `non_default`: only those that differ from the schema default.
fn persistent(
    g: &Graph,
    anim: &Animator,
    id: &str,
    kind: NodeKind,
    skip: &[&str],
    non_default: bool,
) -> Map<String, Value> {
    let mut out = Map::new();
    for (name, pd) in schema_for_kind(kind) {
        if pd.readonly || skip.contains(&name) {
            continue;
        }
        let path = PropPath(format!("{id}.{name}"));
        let Ok(mut v) = g.get(&path) else {
            continue;
        };
        if matches!(pd.ty, PropType::F64)
            && let Some(t) = anim.live_target_of(&path)
        {
            v = PropValue::F64(t);
        }
        if non_default && v == pd.default {
            continue;
        }
        out.insert(name.to_string(), v.to_json());
    }
    out
}

/// `t` is saved as A: an `align: end` switch still waiting for A's end.
fn saved_as_a(t: &TransitionStatus) -> bool {
    t.align == Align::End && t.phase.pre_running()
}

/// What output `out_id` (`out:<c>`) shows, as a source to save: an in-flight transition's
/// B (then `true`), else its main layer's source, or the `to` side of an effect there.
fn content_of(g: &Graph, out_id: &str, trs: &[TransitionStatus]) -> Option<(String, bool)> {
    // An `align: end` switch still waiting for A's end saves what shows now (A, below):
    // restoring its B would cut A's remaining play short — the requester re-arms it. The newest
    // one: beside a handoff still settling, the next switch is the one whose layout is saved
    // (`capture`). Guard: `the_newest_switch_is_saved_with_its_own_layout`.
    if let Some(t) = trs
        .iter()
        .rev()
        .find(|t| !saved_as_a(t) && t.outputs.iter().any(|o| o == out_id))
        && g.kind_of(&t.to) == Some(NodeKind::Source)
    {
        return Some((t.to.clone(), true));
    }
    let c = out_id.strip_prefix("out:").unwrap_or(out_id);
    let mut content = get_str(g, &format!("lay:{c}:main"), "content");
    if g.kind_of(&content) == Some(NodeKind::Effect) {
        content = get_str(g, &content, "to");
    }
    (g.kind_of(&content) == Some(NodeKind::Source) && get_str(g, &content, "kind") != "snapshot")
        .then_some((content, false))
}

fn source_snap(
    g: &Graph,
    anim: &Animator,
    setting_anim: &Animator,
    id: &str,
    target_b: bool,
) -> SourceSnap {
    let kind = get_str(g, id, "kind");
    let ready = get_bool(g, id, "ready");
    let paused = get_bool(g, id, "paused");
    // A playing video's or scene's own clock; else the requested start.
    let media = crate::onset::kind_has_audio(&kind);
    let position = if ready && media {
        get_f64(g, id, "time_pos").unwrap_or(0.0)
    } else {
        get_f64(g, id, "position").unwrap_or(0.0)
    };
    let speed_path = PropPath(format!("{id}.speed"));
    let speed = anim
        .live_target_of(&speed_path)
        .or_else(|| get_f64(g, id, "speed"))
        .unwrap_or(1.0);
    let mut gains = BTreeMap::new();
    for (name, v) in g.props_of(id).unwrap_or_default() {
        let Some(slot) = name.strip_prefix("gain.") else {
            continue;
        };
        if TRANSIENT_GAINS.contains(&slot) {
            continue;
        }
        let gp = PropPath(format!("{id}.{name}"));
        let db = anim
            .live_target_of(&gp)
            .or_else(|| setting_anim.live_target_of(&gp))
            .or(match v {
                PropValue::F64(f) => Some(f),
                _ => None,
            });
        if let Some(db) = db {
            gains.insert(slot.to_string(), db);
        }
    }
    SourceSnap {
        playing: media && ready && !paused,
        path: get_str(g, id, "path"),
        position: if position.is_finite() {
            position.max(0.0)
        } else {
            0.0
        },
        paused: !target_b && paused,
        speed,
        looped: get_bool(g, id, "loop"),
        gains,
        props: persistent(g, anim, id, NodeKind::Source, &SOURCE_FIELDS, false),
        transition_target: target_b,
        broken: kind == "scene" && get_bool(g, id, "broken"),
        kind,
    }
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The snapshot of the graph now (module doc for what's in and out).
pub fn capture(c: &Capture) -> Snapshot {
    let g = c.graph;
    let mut snap = Snapshot {
        version: VERSION,
        saved_unix_ms: unix_ms(),
        player: persistent(g, c.anim, "player", NodeKind::Player, &[], false),
        outputs: BTreeMap::new(),
        output_props: c.remembered.clone(),
        sources: BTreeMap::new(),
        parked: None,
        programs: Vec::new(),
    };
    // id → saved as a transition target
    let mut wanted: BTreeMap<String, bool> = BTreeMap::new();
    // The layout a B saved here comes with, where it isn't set yet: never B under A's. Guard:
    // `a_saved_b_has_the_layout_it_brings`.
    let brought: Vec<&TransitionStatus> =
        c.transitions.iter().filter(|t| !saved_as_a(t)).collect();
    for (out, v) in brought.iter().flat_map(|t| &t.to_come.spans) {
        if g.kind_of(out) != Some(NodeKind::Output) {
            let conn = out.strip_prefix("out:").unwrap_or(out);
            screen_memory::remember_span(&mut snap.output_props, conn, v);
        }
    }
    for out in g.ids_of(NodeKind::Output) {
        let conn = out.strip_prefix("out:").unwrap_or(&out).to_string();
        let content = content_of(g, &out, c.transitions).or_else(|| {
            c.pending
                .iter()
                .find(|(id, cs)| cs.contains(&conn) && g.kind_of(id) == Some(NodeKind::Source))
                .map(|(id, _)| (id.clone(), false))
        });
        let mut standby = c
            .standby
            .get(&conn)
            .filter(|s| g.kind_of(&s.id) == Some(NodeKind::Source));
        // it shows while the layer waits for a restored source: that one is still to come. Guard:
        // `tests/supervise.rs::a_crash_shows_the_old_wallpaper_beside_a_slow_one`
        let content = content.map(|on| {
            let waits = c.pending.iter().find(|(id, cs)| cs.contains(&conn) && **id != on.0);
            match (standby, waits) {
                (Some(s), Some((b, _))) if s.id == on.0 => (b.clone(), false),
                _ => on,
            }
        });
        // the switch is over with nothing shown: it is what comes back
        let content = content.or_else(|| standby.take().map(|s| (s.id.clone(), false)));
        // …and one that waits or shows there with no switch is the content already
        standby = standby.filter(|s| content.as_ref().is_none_or(|(id, _)| *id != s.id));
        if let Some((id, b)) = &content {
            let e = wanted.entry(id.clone()).or_insert(false);
            *e |= *b;
        }
        if let Some(s) = standby {
            wanted.entry(s.id.clone()).or_insert(false);
        }
        snap.output_props.remove(&conn);
        let mut props = persistent(g, c.anim, &out, NodeKind::Output, &[], true);
        let waited = standby.and_then(|s| s.waited.as_ref());
        let spans = brought.iter().filter_map(|t| t.to_come.spans.get(&out));
        for v in waited.map(|[span, _]| span).into_iter().chain(spans) {
            props.remove("span");
            if *v != PropValue::Null {
                props.insert("span".into(), v.to_json());
            }
        }
        let mut layer = persistent(
            g,
            c.anim,
            &format!("lay:{conn}:main"),
            NodeKind::Layer,
            &["output", "content"],
            false,
        );
        if let Some([_, fit]) = waited {
            layer.insert("fit".into(), fit.to_json());
        }
        for t in brought.iter().filter(|t| t.outputs.contains(&out)) {
            if let Some(f) = t.to_come.fit {
                layer.insert("fit".into(), Value::String(f.as_str().into()));
            }
        }
        if content.is_some() || !props.is_empty() || !screen_memory::changed(&layer).is_empty() {
            // the monitor they belong to, the layer's too (`Runtime::apply_remembered`)
            for k in screen_memory::IDENTITY {
                props.insert(k.into(), Value::String(get_str(g, &out, k)));
            }
        }
        let mut standby_layout = Map::new();
        if let Some([span, fit]) = standby.map(|s| &s.layout) {
            let (span, fit) = (span.to_json(), fit.to_json());
            if span != *props.get("span").unwrap_or(&Value::Null) {
                standby_layout.insert("span".into(), span);
                for k in ["make", "model"] {
                    standby_layout.insert(k.into(), Value::String(get_str(g, &out, k)));
                }
            }
            if Some(&fit) != layer.get("fit") {
                standby_layout.insert("fit".into(), fit);
            }
        }
        snap.outputs.insert(
            conn.clone(),
            OutputSnap {
                content: content.map(|(id, _)| id),
                standby: standby.map(|s| s.id.clone()),
                standby_layout,
                props,
                layer,
            },
        );
    }
    let parked = c
        .parked
        .clone()
        .filter(|pk| g.kind_of(&pk.id) == Some(NodeKind::Source));
    if let Some(pk) = &parked {
        wanted.entry(pk.id.clone()).or_insert(false);
    }
    for (id, b) in wanted {
        let mut s = source_snap(g, c.anim, c.setting_anim, &id, b);
        // The loop a switch that waits for its end turned off is that switch's, which isn't saved: saved off,
        // nothing would turn it on again once the rotation ends, and the picture would stand at its end. Guard:
        // `tests/supervise.rs::a_rotation_ended_after_a_restart_leaves_its_video_looping`
        s.looped |= c.transitions.iter().any(|t| t.unlooped.contains(&id));
        if let Some(pk) = parked.as_ref().filter(|pk| pk.id == id) {
            s.paused = pk.resume_paused;
            s.playing = false;
        }
        snap.sources.insert(id, s);
    }
    snap.parked = parked;
    snap
}

impl Snapshot {
    /// Whether a video was playing when it was taken (the periodic refresh runs then).
    pub fn any_playing(&self) -> bool {
        self.sources.values().any(|s| s.playing)
    }

    /// Every source id an output or the parked slot refers to.
    pub fn referenced(&self) -> BTreeSet<String> {
        self.outputs
            .values()
            .flat_map(|o| o.content.iter().chain(&o.standby).cloned())
            .chain(self.parked.as_ref().map(|p| p.id.clone()))
            .collect()
    }

    /// The pretty JSON written to disk.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = serde_json::to_vec_pretty(self).unwrap_or_default();
        b.push(b'\n');
        b
    }

    /// Parse a snapshot file's bytes: valid JSON, `version` == [`VERSION`], every
    /// reference resolvable — else why not.
    pub fn parse(bytes: &[u8]) -> Result<Snapshot, String> {
        let v: Value = serde_json::from_slice(bytes).map_err(|e| format!("not JSON: {e}"))?;
        match v.get("version").and_then(Value::as_u64) {
            Some(n) if n == VERSION as u64 => {}
            Some(n) => {
                return Err(format!(
                    "unknown version {n} (this player reads version {VERSION})"
                ));
            }
            None => return Err("no numeric `version` field".into()),
        }
        let s: Snapshot =
            serde_json::from_value(v).map_err(|e| format!("bad snapshot shape: {e}"))?;
        if let Some(r) = s.referenced().iter().find(|r| !s.sources.contains_key(*r)) {
            return Err(format!("refers to source {r:?}, which isn't in `sources`"));
        }
        Ok(s)
    }
}

/// The user's own mute where the backend's file (`paths::user_mute_file`) knows better than a
/// snapshot saved at `saved_unix_ms`: `Some(muted)`, or `None` = the snapshot's `gain.mute` stands.
/// A mute always holds (nothing but the user lifts it). An unmute counts only when it is newer
/// than the snapshot: an older one says nothing about a slot silenced since by someone else (the
/// backend's own auto-mute, where the player has none).
/// Guard: `tests/program.rs` `a_mute_saved_while_away_reaches_every_rotation`.
pub fn user_mute(file: &Path, saved_unix_ms: u64) -> Option<bool> {
    match fs::read_to_string(file).ok()?.trim() {
        "true" => Some(true),
        "false" => {
            let at = fs::metadata(file).ok()?.modified().ok()?;
            let at = at.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as u64;
            (at >= saved_unix_ms).then_some(false)
        }
        _ => None,
    }
}

/// Read `<dir>/snapshot.json`: `Ok(None)` when there is none, `Err(reason)` when it can't
/// be used (unreadable, corrupt, unknown version).
pub fn load(dir: &Path) -> Result<Option<Snapshot>, String> {
    let path = dir.join(FILE);
    match fs::read(&path) {
        Ok(b) => Snapshot::parse(&b).map(Some),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("can't read {}: {e}", path.display())),
    }
}

/// Move an unusable snapshot aside (`snapshot.invalid.json`) for inspection.
pub fn set_aside(dir: &Path) -> Option<PathBuf> {
    let to = dir.join(INVALID_FILE);
    fs::rename(dir.join(FILE), &to).ok().map(|()| to)
}

/// Atomic write: tmp file + `fsync`, rename over [`FILE`], `fsync` the directory.
pub fn write_atomic(dir: &Path, bytes: &[u8]) -> io::Result<()> {
    write_atomic_named(dir, FILE, bytes)
}

/// [`write_atomic`] for another file of the state dir (`program.json`, `resume.json`).
pub fn write_atomic_named(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    fs::create_dir_all(dir)?;
    let tmp = if name == FILE {
        dir.join(TMP_FILE)
    } else {
        dir.join(format!("{name}.tmp"))
    };
    {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, dir.join(name))?;
    if let Ok(d) = File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

/// Counters the writer thread keeps (the `snapshot` probe).
#[derive(Debug, Default)]
pub struct WriterStats {
    pub writes: AtomicU64,
    pub failures: AtomicU64,
    /// Duration of the last successful write, µs.
    pub last_write_us: AtomicU64,
}

/// Test-only: every snapshot write waits this many ms first (read once per writer) —
/// what an `fsync` under heavy I/O load costs (measured 0.1–11.8 s), deterministically.
/// The adapter IT reproduces a snapshot that lags a switch and a slow clean quit with it.
/// Never set it outside tests.
pub const TEST_WRITE_DELAY_ENV: &str = "LIASCAPE_PLAYER_TEST_SNAPSHOT_WRITE_MS";

/// One queued job of the writer thread.
enum Job {
    /// `snapshot.json`.
    Snap(Vec<u8>),
    /// Another state file by name.
    File(&'static str, Vec<u8>),
    /// Other state-dir I/O that must stay off the loop (the outbox's compaction,
    /// `crate::outbox`), run in order.
    Run(Box<dyn FnOnce() + Send>),
    /// `finish`: write what is queued, then stop (a [`Runner`] keeps the channel open).
    Stop,
}

/// A handle that queues work on the writer thread from anywhere ([`Writer::runner`]):
/// `run` is false once the writer has stopped (the job is dropped).
#[derive(Clone)]
pub struct Runner(mpsc::Sender<Job>);

impl Runner {
    pub fn run(&self, f: Box<dyn FnOnce() + Send>) -> bool {
        self.0.send(Job::Run(f)).is_ok()
    }
}

/// The snapshot writer thread: the latest snapshot sent wins (older pending ones are
/// skipped), each written atomically. Other state files (`program.json`, `resume.json`)
/// go through the same thread — the latest of each wins too — and are written before the
/// snapshot queued with them; [`Runner`] jobs (the outbox's compaction) run first.
pub struct Writer {
    tx: Option<mpsc::Sender<Job>>,
    thread: Option<std::thread::JoinHandle<()>>,
    pub dir: PathBuf,
    pub stats: Arc<WriterStats>,
}

impl Writer {
    pub fn start(dir: &Path) -> Writer {
        let (tx, rx) = mpsc::channel::<Job>();
        let stats = Arc::new(WriterStats::default());
        let (d, st) = (dir.to_path_buf(), stats.clone());
        let thread = std::thread::Builder::new()
            .name("lia-snapshot".into())
            .spawn(move || writer_loop(rx, &d, &st))
            .map_err(|e| {
                log::event(
                    "snapshot",
                    Level::Error,
                    "snapshot.write_failed",
                    None,
                    json!({ "error": format!("no writer thread: {e}") }),
                )
            })
            .ok();
        Writer {
            tx: thread.is_some().then_some(tx),
            thread,
            dir: dir.to_path_buf(),
            stats,
        }
    }

    /// Queue `bytes` for writing (replacing anything not written yet).
    pub fn send(&self, bytes: Vec<u8>) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Job::Snap(bytes));
        }
    }

    /// Queue another state file (`name` in the state dir), written before the next snapshot.
    pub fn send_file(&self, name: &'static str, bytes: Vec<u8>) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(Job::File(name, bytes));
        }
    }

    /// A handle that queues jobs on this thread (`None` without a writer thread).
    pub fn runner(&self) -> Option<Runner> {
        self.tx.clone().map(Runner)
    }

    /// Write whatever is queued and stop the thread (clean exit).
    pub fn finish(&mut self) {
        if let Some(tx) = self.tx.take() {
            let _ = tx.send(Job::Stop);
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.finish();
    }
}

fn writer_loop(rx: mpsc::Receiver<Job>, dir: &Path, st: &WriterStats) {
    let mut failing = false;
    let delay = std::env::var(TEST_WRITE_DELAY_ENV)
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .map(Duration::from_millis);
    let mut stop = false;
    while !stop && let Ok(first) = rx.recv() {
        let mut snap: Option<Vec<u8>> = None;
        let mut files: BTreeMap<&'static str, Vec<u8>> = BTreeMap::new();
        let mut runs: Vec<Box<dyn FnOnce() + Send>> = Vec::new();
        for job in std::iter::once(first).chain(std::iter::from_fn(|| rx.try_recv().ok())) {
            match job {
                Job::Snap(b) => snap = Some(b),
                Job::File(n, b) => {
                    files.insert(n, b);
                }
                Job::Run(f) => runs.push(f),
                Job::Stop => stop = true,
            }
        }
        for f in runs {
            f();
        }
        for (name, b) in files {
            match write_atomic_named(dir, name, &b) {
                Ok(()) => log::event(
                    "snapshot",
                    Level::Debug,
                    "snapshot.file_saved",
                    None,
                    json!({ "file": name, "bytes": b.len() }),
                ),
                Err(e) => log::event(
                    "snapshot",
                    Level::Warn,
                    "snapshot.write_failed",
                    None,
                    json!({ "dir": dir.display().to_string(), "file": name,
                            "error": e.to_string() }),
                ),
            }
        }
        let Some(bytes) = snap else { continue };
        let t = Instant::now();
        if let Some(d) = delay {
            std::thread::sleep(d); // counted in write_ms: it stands for a slow fsync
        }
        match write_atomic(dir, &bytes) {
            Ok(()) => {
                st.writes.fetch_add(1, Ordering::Relaxed);
                let us = t.elapsed().as_micros() as u64;
                st.last_write_us.store(us, Ordering::Relaxed);
                if failing {
                    failing = false;
                    log::event(
                        "snapshot",
                        Level::Info,
                        "snapshot.write_recovered",
                        None,
                        json!({ "failures": st.failures.load(Ordering::Relaxed) }),
                    );
                }
                log::event(
                    "snapshot",
                    Level::Debug,
                    "snapshot.saved",
                    None,
                    json!({ "bytes": bytes.len(), "write_ms": us as f64 / 1000.0 }),
                );
            }
            Err(e) => {
                st.failures.fetch_add(1, Ordering::Relaxed);
                if !failing {
                    failing = true;
                    log::event(
                        "snapshot",
                        Level::Warn,
                        "snapshot.write_failed",
                        None,
                        json!({ "dir": dir.display().to_string(), "error": e.to_string(),
                                "hint": "the state dir must be writable (XDG_STATE_HOME); \
                                         a restart can only restore the last good snapshot" }),
                    );
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::{AnimUnit, Animation, Curve};
    use crate::recipes::{Align, Method, Phase};

    fn p(s: &str) -> PropPath {
        PropPath(s.to_string())
    }

    fn src(g: &mut Graph, id: &str, props: Value) -> String {
        let Value::Object(m) = props else { panic!() };
        g.create(NodeKind::Source, Some(id.into()), m).unwrap()
    }

    /// DP-1 shows `a` (a playing video at 3.5 s), DP-2 shows `b` (a colour).
    fn graph() -> Graph {
        let mut g = Graph::new();
        for o in ["out:DP-1", "out:DP-2"] {
            g.create(NodeKind::Output, Some(o.into()), Map::new())
                .unwrap();
        }
        src(
            &mut g,
            "a",
            json!({"path": "/w/a.mp4", "loop": true, "speed": 1.5, "gain.user": -6.0,
                   "gain.xfade": -96.0, "hwdec": "vaapi"}),
        );
        src(&mut g, "b", json!({"kind": "color", "color": [0, 0, 255]}));
        g.set_observed(&p("a.ready"), PropValue::Bool(true))
            .unwrap();
        g.set_observed(&p("a.time_pos"), PropValue::F64(3.5))
            .unwrap();
        g.set(&p("lay:DP-1:main.content"), PropValue::Str("a".into()))
            .unwrap();
        g.set(&p("lay:DP-2:main.content"), PropValue::Str("b".into()))
            .unwrap();
        g
    }

    fn cap(g: &Graph, anim: &Animator, trs: &[TransitionStatus]) -> Snapshot {
        capture(&Capture {
            graph: g,
            anim,
            setting_anim: &Animator::new(),
            transitions: trs,
            parked: None,
            remembered: &BTreeMap::new(),
            pending: &BTreeMap::new(),
            standby: &BTreeMap::new(),
        })
    }

    #[test]
    fn captures_outputs_sources_and_props() {
        let mut g = graph();
        g.set(&p("out:DP-2.layer"), PropValue::Str("overlay".into()))
            .unwrap();
        g.set(&p("lay:DP-1:main.fit"), PropValue::Str("crop".into()))
            .unwrap();
        g.set(&p("player.debug"), PropValue::Bool(true)).unwrap();
        // The backend's cover setting survives a crash restart; the observed
        // Signal (`out:<c>.covered`, `player.cover_hold_active`) is never saved.
        g.set(&p("player.pause_when_covered"), PropValue::Str("maximized".into()))
            .unwrap();
        g.set_observed(&p("out:DP-1.covered"), PropValue::Str("fullscreen".into()))
            .unwrap();
        let s = cap(&g, &Animator::new(), &[]);
        assert_eq!(s.version, VERSION);
        assert_eq!(s.player["debug"], json!(true));
        assert_eq!(s.player["pause_when_covered"], json!("maximized"));
        assert!(s.player.get("cover_hold_active").is_none());
        assert_eq!(s.outputs["DP-1"].content.as_deref(), Some("a"));
        assert_eq!(s.outputs["DP-2"].content.as_deref(), Some("b"));
        assert_eq!(s.outputs["DP-2"].props["layer"], json!("overlay"));
        assert!(!s.outputs["DP-1"].props.contains_key("layer"), "defaults left out");
        assert_eq!(s.outputs["DP-1"].layer["fit"], json!("crop"));
        let a = &s.sources["a"];
        assert_eq!((a.kind.as_str(), a.path.as_str()), ("video", "/w/a.mp4"));
        assert_eq!(a.position, 3.5, "time_pos once ready");
        assert!(a.looped && !a.paused && a.playing);
        assert_eq!(a.speed, 1.5);
        assert_eq!(a.gains.get("user"), Some(&-6.0));
        assert!(!a.gains.contains_key("xfade"), "transient slot left out");
        assert_eq!(a.props["hwdec"], json!("vaapi"));
        assert!(!a.props.contains_key("time_pos") && !a.props.contains_key("ready"));
        assert_eq!(s.sources["b"].props["color"], json!([0.0, 0.0, 255.0]));
        assert!(s.any_playing());
        // Round trip through the file format.
        let back = Snapshot::parse(&s.to_bytes()).unwrap();
        assert_eq!(back, s);
        // The create props recreate the source.
        let cp = a.create_props();
        assert_eq!(cp["position"], json!(3.5));
        assert_eq!(cp["gain.user"], json!(-6.0));
        let mut g2 = Graph::new();
        g2.create(NodeKind::Source, None, cp).unwrap();
    }

    /// A fit alone says whose it is too, so another monitor on the connector never gets it
    /// (`Runtime::apply_remembered`); an output with nothing but defaults saves no monitor.
    #[test]
    fn a_saved_fit_names_its_monitor() {
        let mut g = Graph::new();
        for (o, model) in [("out:DP-1", "X1"), ("out:DP-2", "X2")] {
            let id = json!({"make": "Acme", "model": model});
            g.create(NodeKind::Output, Some(o.into()), id.as_object().unwrap().clone())
                .unwrap();
        }
        g.set(&p("lay:DP-1:main.fit"), PropValue::Str("fit".into())).unwrap();
        let s = cap(&g, &Animator::new(), &[]);
        assert_eq!(
            Value::Object(screen_memory::of_saved(&s, "DP-1", &s.outputs["DP-1"])),
            json!({"make": "Acme", "model": "X1", "main": {"fit": "fit"}})
        );
        assert!(s.outputs["DP-2"].props.is_empty(), "{:?}", s.outputs["DP-2"]);
        assert!(screen_memory::of_saved(&s, "DP-2", &s.outputs["DP-2"]).is_empty());
        // and so does a wallpaper alone
        let red = json!({"kind": "color", "color": [255, 0, 0]});
        let id = g.create(NodeKind::Source, None, red.as_object().unwrap().clone()).unwrap();
        g.set(&p("lay:DP-2:main.content"), PropValue::Str(id)).unwrap();
        let s = cap(&g, &Animator::new(), &[]);
        let kept = screen_memory::of_saved(&s, "DP-2", &s.outputs["DP-2"]);
        assert_eq!(kept["model"], json!("X2"));
        assert_eq!(screen_memory::shown(&kept).unwrap().source.kind, "color");
    }

    /// A scene past its restart budget (`broken`, observed) is saved
    /// `broken: true` and recreated with it (seeded at create — `broken` is read-only), so a
    /// restore shows its preview without a worker; a playing scene saves no `broken` key.
    #[test]
    fn broken_scene_is_saved_and_recreated_broken() {
        let mut g = graph();
        src(
            &mut g,
            "sc",
            json!({"kind": "scene", "path": "/w/431960/123", "preview": "/w/431960/123/p.jpg"}),
        );
        src(&mut g, "ok", json!({"kind": "scene", "path": "/w/431960/456"}));
        g.set_observed(&p("sc.broken"), PropValue::Bool(true))
            .unwrap();
        g.set(&p("lay:DP-1:main.content"), PropValue::Str("sc".into()))
            .unwrap();
        g.set(&p("lay:DP-2:main.content"), PropValue::Str("ok".into()))
            .unwrap();
        let s = cap(&g, &Animator::new(), &[]);
        let sc = &s.sources["sc"];
        assert!(sc.broken, "{sc:?}");
        assert_eq!(sc.props["preview"], json!("/w/431960/123/p.jpg"));
        assert!(!sc.props.contains_key("broken"), "a field, not a prop");
        assert!(!s.sources["ok"].broken);
        let bytes = String::from_utf8(s.to_bytes()).unwrap();
        assert_eq!(bytes.matches("\"broken\"").count(), 1, "{bytes}");
        assert_eq!(Snapshot::parse(bytes.as_bytes()).unwrap(), s);
        let cp = sc.create_props();
        assert_eq!(cp["broken"], json!(true));
        assert!(!s.sources["ok"].create_props().contains_key("broken"));
        let mut g2 = Graph::new();
        let id = g2.create(NodeKind::Source, None, cp).unwrap();
        assert_eq!(
            g2.get(&p(&format!("{id}.broken"))).unwrap(),
            PropValue::Bool(true),
            "seeded at create"
        );
        let e = g2
            .set(&p(&format!("{id}.broken")), PropValue::Bool(false))
            .unwrap_err();
        assert_eq!(e.code, "read_only");
    }

    #[test]
    fn effects_snapshots_and_unshown_sources_are_excluded() {
        let mut g = graph();
        src(&mut g, "hidden", json!({"path": "/w/h.mp4"}));
        src(&mut g, "snap", json!({"kind": "snapshot"}));
        let mut fx = Map::new();
        fx.insert("effect_id".into(), json!("fade"));
        fx.insert("from".into(), json!("snap"));
        fx.insert("to".into(), json!("b"));
        g.create(NodeKind::Effect, Some("fx1".into()), fx).unwrap();
        g.set(&p("lay:DP-1:main.content"), PropValue::Str("fx1".into()))
            .unwrap();
        let s = cap(&g, &Animator::new(), &[]);
        assert_eq!(
            s.outputs["DP-1"].content.as_deref(),
            Some("b"),
            "an effect is saved as its `to` side"
        );
        let ids: Vec<&str> = s.sources.keys().map(String::as_str).collect();
        assert_eq!(ids, ["b"], "no effect, snapshot or unshown source");
    }

    #[test]
    fn in_flight_transition_is_saved_as_b() {
        let mut g = graph();
        // Pre-running B: created paused, xfade −96, its start at 1.25 s.
        src(
            &mut g,
            "bnew",
            json!({"path": "/w/b.mp4", "paused": true, "position": 1.25,
                   "gain.xfade": -96.0, "gain.anticlick": -96.0}),
        );
        let tr = TransitionStatus {
            corr: log::CorrId("tr-1".into()),
            phase: Phase::WaitingReady,
            method: Method::FullLive,
            align: Align::Now,
            outputs: vec!["out:DP-1".into()],
            to: "bnew".into(),
            from: vec!["a".into()],
            held: vec!["bnew".into()],
            still: false,
            to_come: Default::default(),
            unlooped: Vec::new(),
        };
        let s = cap(&g, &Animator::new(), &[tr]);
        assert_eq!(s.outputs["DP-1"].content.as_deref(), Some("bnew"));
        assert_eq!(s.outputs["DP-2"].content.as_deref(), Some("b"));
        let b = &s.sources["bnew"];
        assert!(b.transition_target);
        assert!(!b.paused, "B plays once the transition is over");
        assert_eq!(b.position, 1.25, "not started: its requested start");
        assert!(b.gains.is_empty(), "xfade/anticlick restored at 0 dB");
        assert!(
            !s.sources.contains_key("a"),
            "A (only on DP-1) is gone with it"
        );
    }

    /// The layout a switch brings is saved with its B before it is set, and not with an A still
    /// waited for.
    #[test]
    fn a_saved_b_has_the_layout_it_brings() {
        let mut g = graph();
        let half = PropValue::List(vec![0.0, 0.0, 1.0, 1.0, 2.0, 1.0]);
        g.set(&PropPath("out:DP-2.span".into()), half.clone()).unwrap();
        src(&mut g, "bnew", json!({"path": "/w/b.mp4", "paused": true}));
        let tr = |align| TransitionStatus {
            corr: log::CorrId("tr-1".into()),
            phase: Phase::WaitingReady,
            method: Method::FullLive,
            align,
            outputs: vec!["out:DP-1".into()],
            to: "bnew".into(),
            from: vec!["a".into()],
            held: vec!["bnew".into()],
            still: false,
            to_come: crate::recipes::transition::LayoutToCome {
                spans: [
                    ("out:DP-1", half.clone()),
                    ("out:DP-2", PropValue::Null),
                    ("out:DP-9", half.clone()),
                ]
                .map(|(o, v)| (o.to_string(), v))
                .into(),
                fit: Some(crate::graph::Fit::Fit),
            },
            unlooped: Vec::new(),
        };
        let s = cap(&g, &Animator::new(), &[tr(Align::Now)]);
        assert_eq!(s.outputs["DP-1"].content.as_deref(), Some("bnew"));
        assert_eq!(s.outputs["DP-1"].props["span"], half.to_json());
        assert_eq!(s.outputs["DP-1"].layer["fit"], "fit");
        assert!(!s.outputs["DP-2"].props.contains_key("span"));
        assert_eq!(s.outputs["DP-2"].layer["fit"], "fill", "not in the switch");
        assert_eq!(s.output_props["DP-9"]["span"], half.to_json());
        let s = cap(&g, &Animator::new(), &[tr(Align::End)]);
        assert_eq!(s.outputs["DP-1"].content.as_deref(), Some("a"));
        assert!(!s.outputs["DP-1"].props.contains_key("span"));
        assert_eq!(s.outputs["DP-1"].layer["fit"], "fill");
        assert_eq!(s.outputs["DP-2"].props["span"], half.to_json());
        assert!(!s.output_props.contains_key("DP-9"));
    }

    /// Beside a handoff still settling the next switch waits: its picture is saved in the layout it
    /// brings, never the settling one's. One waiting for A's end leaves the settling one's picture
    /// in the layout it has.
    #[test]
    fn the_newest_switch_is_saved_with_its_own_layout() {
        let mut g = graph();
        let half = PropValue::List(vec![0.0, 0.0, 1.0, 1.0, 2.0, 1.0]);
        src(&mut g, "bnew", json!({"path": "/w/b.mp4", "paused": true}));
        let tr = |corr: &str, phase, align, to: &str, spans: BTreeMap<String, PropValue>| {
            TransitionStatus {
                corr: log::CorrId(corr.into()),
                phase,
                method: Method::FullLive,
                align,
                outputs: vec!["out:DP-1".into()],
                to: to.into(),
                from: vec![],
                held: vec![],
                still: false,
                to_come: crate::recipes::transition::LayoutToCome { spans, fit: None },
                unlooped: Vec::new(),
            }
        };
        for (align, content, span, fit) in [
            (Align::Now, "bnew", Some(half.to_json()), "crop"),
            (Align::End, "a", None, "fill"),
        ] {
            let settling = tr("tr-1", Phase::Handoff, Align::Now, "a", BTreeMap::new());
            let brings = [("out:DP-1".to_string(), half.clone())].into();
            let mut next = tr("tr-2", Phase::WaitingReady, align, "bnew", brings);
            next.to_come.fit = Some(crate::graph::Fit::Crop);
            let s = cap(&g, &Animator::new(), &[settling, next]);
            let o = &s.outputs["DP-1"];
            assert_eq!(o.content.as_deref(), Some(content), "{align:?}");
            assert_eq!(o.props.get("span").cloned(), span, "{align:?}");
            assert_eq!(o.layer["fit"], fit, "{align:?}");
            // the settling one's picture too is a switch's, not only what the layer shows
            assert!(s.sources[content].transition_target, "{align:?}");
        }
    }

    /// An `align: end` switch still waiting for A's end is saved as what shows NOW (A, at its
    /// position), not as its B: restoring B would cut A's remaining play short — the backend
    /// re-arms the aligned switch on the restarted player (`docs/player/adapter.md` § Reconnection and missed switches).
    #[test]
    fn aligned_pending_transition_is_saved_as_a() {
        let mut g = graph();
        src(
            &mut g,
            "bnew",
            json!({"path": "/w/b.mp4", "paused": true, "gain.xfade": -96.0}),
        );
        let tr = |phase| TransitionStatus {
            corr: log::CorrId("tr-1".into()),
            phase,
            method: Method::FullLive,
            align: Align::End,
            outputs: vec!["out:DP-1".into()],
            to: "bnew".into(),
            from: vec!["a".into()],
            held: vec!["bnew".into()],
            still: false,
            to_come: Default::default(),
            unlooped: Vec::new(),
        };
        for phase in [Phase::Scheduled, Phase::WaitingReady, Phase::WaitingStart] {
            let s = cap(&g, &Animator::new(), &[tr(phase)]);
            assert_eq!(s.outputs["DP-1"].content.as_deref(), Some("a"), "{phase:?}");
            assert!(!s.sources.contains_key("bnew"), "{phase:?}: no pending B");
            let a = &s.sources["a"];
            assert!(!a.transition_target, "{phase:?}");
            assert_eq!(a.position, 3.5, "{phase:?}: A where it plays");
        }
        // once its effect runs, B is what shows: saved as B, like an `align: now` one
        let s = cap(&g, &Animator::new(), &[tr(Phase::Running)]);
        assert_eq!(s.outputs["DP-1"].content.as_deref(), Some("bnew"));
        assert!(s.sources["bnew"].transition_target);
    }

    #[test]
    fn animated_values_are_saved_at_their_target() {
        let g = graph();
        let mut anim = Animator::new();
        anim.add(Animation {
            target: p("a.gain.user"),
            from: 1.0,
            to: crate::units::db_to_lin(-20.0),
            start: Duration::ZERO,
            duration: Duration::from_secs(10),
            curve: Curve::Linear,
            unit: AnimUnit::GainLinear,
            corr: None,
        });
        anim.add(Animation {
            target: p("lay:DP-1:main.opacity"),
            from: 1.0,
            to: 0.25,
            start: Duration::ZERO,
            duration: Duration::from_secs(10),
            curve: Curve::Linear,
            unit: AnimUnit::Scalar,
            corr: None,
        });
        let s = cap(&g, &anim, &[]);
        assert!((s.sources["a"].gains["user"] + 20.0).abs() < 1e-6);
        assert_eq!(s.outputs["DP-1"].layer["opacity"], json!(0.25));
        // Finished, then set directly: the set value wins (outputs.sh found 0.97 restored
        // after `animate` to 0.97 + `set` 1).
        let mut g = g;
        anim.tick(Duration::from_secs(11));
        g.set(&p("lay:DP-1:main.opacity"), PropValue::F64(1.0))
            .unwrap();
        let s = cap(&g, &anim, &[]);
        assert_eq!(s.outputs["DP-1"].layer["opacity"], json!(1.0));
    }

    #[test]
    fn parked_and_remembered_outputs() {
        let mut g = Graph::new();
        src(&mut g, "pk", json!({"path": "/w/p.mp4", "paused": true}));
        let mut remembered = BTreeMap::new();
        let mut props = Map::new();
        props.insert("layer".into(), json!("top"));
        remembered.insert("DP-1".to_string(), props);
        let s = capture(&Capture {
            graph: &g,
            anim: &Animator::new(),
            setting_anim: &Animator::new(),
            transitions: &[],
            parked: Some(ParkedSnap {
                id: "pk".into(),
                resume_paused: false,
                connector: Some("DP-1".into()),
                group: None,
            }),
            remembered: &remembered,
            pending: &BTreeMap::new(),
            standby: &BTreeMap::new(),
        });
        assert!(s.outputs.is_empty());
        assert_eq!(s.output_props["DP-1"]["layer"], json!("top"));
        let pk = s.parked.clone().unwrap();
        assert_eq!(pk.connector.as_deref(), Some("DP-1"));
        assert!(!s.sources["pk"].paused, "saved with its resume state");
        assert_eq!(Snapshot::parse(&s.to_bytes()).unwrap(), s);
    }

    /// Until a switch's B shows, the wallpaper it replaces (skipped at a restore, so on no layer) is
    /// saved beside it; with no switch left, as the output's content. A missing one is no snapshot.
    #[test]
    fn a_standby_is_saved_beside_the_b_replacing_it() {
        let mut g = graph();
        src(&mut g, "old", json!({"path": "/w/old.mp4", "position": 4.0}));
        let stretched = Standby {
            id: "old".into(),
            layout: [PropValue::Null, PropValue::Str("stretch".into())],
            waited: None,
        };
        let standby = BTreeMap::from([
            ("DP-1".to_string(), stretched.clone()),
            ("DP-2".to_string(), stretched),
        ]);
        g.set(&p("lay:DP-2:main.content"), PropValue::Str(String::new()))
            .unwrap();
        let s = capture(&Capture {
            graph: &g,
            anim: &Animator::new(),
            setting_anim: &Animator::new(),
            transitions: &[],
            parked: None,
            remembered: &BTreeMap::new(),
            pending: &BTreeMap::new(),
            standby: &standby,
        });
        assert_eq!(s.outputs["DP-1"].content.as_deref(), Some("a"));
        assert_eq!(s.outputs["DP-1"].standby.as_deref(), Some("old"));
        let own = json!({"fit": "stretch"});
        assert_eq!(Value::Object(s.outputs["DP-1"].standby_layout.clone()), own, "its own fit");
        assert_eq!(s.outputs["DP-2"].content.as_deref(), Some("old"));
        assert_eq!(s.outputs["DP-2"].standby, None);
        assert_eq!(s.sources["old"].position, 4.0);
        assert_eq!(Snapshot::parse(&s.to_bytes()).unwrap(), s);
        let mut gone = s.clone();
        gone.outputs.get_mut("DP-1").unwrap().standby = Some("nowhere".into());
        assert!(Snapshot::parse(&gone.to_bytes()).is_err(), "a standby in no source");
    }

    #[test]
    fn snapshot_without_programs_still_parses() {
        // a file from before programs existed: no `programs` key
        let old = br#"{"version": 1, "saved_unix_ms": 5, "outputs": {}, "sources": {}}"#;
        let s = Snapshot::parse(old).unwrap();
        assert!(s.programs.is_empty());
        // none → not written; some → written and read back
        assert!(!String::from_utf8(s.to_bytes()).unwrap().contains("programs"));
        let mut s2 = s.clone();
        s2.programs.push(ProgramSnap {
            id: "prog:main".into(),
            rev: 2,
            current_path: Some("/a.mkv".into()),
            played_ms: 1500.0,
            ..ProgramSnap::default()
        });
        assert_eq!(Snapshot::parse(&s2.to_bytes()).unwrap(), s2);
    }

    #[test]
    fn named_state_files_are_written_with_the_snapshot() {
        let dir = std::env::temp_dir().join(format!("lia-snap-named-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut w = Writer::start(&dir);
        w.send_file("program.json", b"{\"a\": 1}".to_vec());
        w.send_file("program.json", b"{\"a\": 2}".to_vec());
        w.send(b"{}".to_vec());
        w.finish();
        assert_eq!(fs::read(dir.join("program.json")).unwrap(), b"{\"a\": 2}");
        assert_eq!(fs::read(dir.join(FILE)).unwrap(), b"{}");
        assert!(!dir.join("program.json.tmp").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_files_are_rejected_with_a_reason() {
        let e = Snapshot::parse(b"{not json").unwrap_err();
        assert!(e.contains("not JSON"), "{e}");
        let e = Snapshot::parse(br#"{"version": 99}"#).unwrap_err();
        assert!(e.contains("unknown version 99"), "{e}");
        let e = Snapshot::parse(br#"{"sources": {}}"#).unwrap_err();
        assert!(e.contains("version"), "{e}");
        let e = Snapshot::parse(br#"{"version": 1, "outputs": {"DP-1": {"content": "ghost"}}}"#)
            .unwrap_err();
        assert!(e.contains("ghost"), "{e}");
        let e = Snapshot::parse(br#"{"version": 1, "sources": {"a": {"kind": 3}}}"#).unwrap_err();
        assert!(e.contains("bad snapshot shape"), "{e}");
        assert!(
            Snapshot::parse(br#"{"version": 1}"#).is_ok(),
            "empty is valid"
        );
    }

    #[test]
    fn atomic_write_load_and_set_aside() {
        let dir = std::env::temp_dir().join(format!("liascape-snap-unit-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert_eq!(load(&dir).unwrap(), None, "no file: nothing to restore");
        let s = cap(&graph(), &Animator::new(), &[]);
        let mut w = Writer::start(&dir);
        w.send(b"stale".to_vec());
        w.send(s.to_bytes());
        w.finish();
        assert_eq!(load(&dir).unwrap(), Some(s));
        assert!(!dir.join(TMP_FILE).exists(), "tmp renamed into place");
        fs::write(dir.join(FILE), b"garbage").unwrap();
        assert!(load(&dir).is_err());
        assert_eq!(set_aside(&dir), Some(dir.join(INVALID_FILE)));
        assert_eq!(load(&dir).unwrap(), None);
        let _ = fs::remove_dir_all(&dir);
    }
}
