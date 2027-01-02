//! What an output keeps while its monitor is unplugged (`Runtime::out_props`, the snapshot's
//! `output_props`): its own settable props, under [`MAIN`] its main layer's settings (the
//! user's fit) and under [`SHOWN`] its wallpaper, with the monitor they belong to ([`IDENTITY`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::anim::PropPath;
use crate::graph::props::schema_for_kind;
use crate::graph::{Graph, NodeKind, PropValue};
use crate::log::{self, Level};
use crate::snapshot::{OutputSnap, Snapshot, SourceSnap};

/// The output props that say which monitor remembered ones belong to.
pub(crate) const IDENTITY: [&str; 2] = ["make", "model"];
/// The remembered settings of the output's main layer, `{fit, viewport, opacity}`.
const MAIN: &str = "main";
/// What it showed ([`Shown`]).
const SHOWN: &str = "shown";

/// A gone output's wallpaper, as data: it holds no decoder and no scene worker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Shown {
    pub source: SourceSnap,
    /// When it was saved (`Snapshot::saved_unix_ms`).
    pub at_ms: u64,
}

/// A monitor as it names itself, its make and model; `None` = it doesn't.
pub(crate) type Monitor = Option<[String; 2]>;

pub(crate) fn monitor(make: &str, model: &str) -> Monitor {
    (!make.is_empty() || !model.is_empty()).then(|| [make.to_string(), model.to_string()])
}

/// The monitor `props` were kept for.
pub(crate) fn monitor_of(props: &Map<String, Value>) -> Monitor {
    let [make, model] = IDENTITY.map(|k| props.get(k).and_then(Value::as_str).unwrap_or(""));
    monitor(make, model)
}

/// What a connector's kept props go under while another monitor is on it (no connector has a space in its name).
fn moved_key(conn: &str, [make, model]: &[String; 2]) -> String {
    format!("{conn} {make} {model}")
}

/// The key under which monitor `here`, now on `conn`, has kept something since another one took its connector:
/// taken from this one first.
pub(crate) fn moved<'a>(
    kept: impl Iterator<Item = (&'a String, &'a Map<String, Value>)>,
    conn: &str,
    here: &Monitor,
) -> Option<String> {
    here.as_ref()?;
    let mut its: Vec<&String> =
        kept.filter(|(k, m)| k.contains(' ') && monitor_of(m) == *here).map(|(k, _)| k).collect();
    its.sort_by_key(|k| !k.starts_with(&format!("{conn} ")));
    its.first().map(|k| k.to_string())
}

/// Where what `conn` kept (`props`) goes when `here` is plugged into it: another monitor is a screen of its own,
/// and the one that was there finds its own again on any connector ([`moved`]). `None` = it stays: the same
/// monitor, or one of the two doesn't name itself.
pub(crate) fn makes_way(conn: &str, props: &Map<String, Value>, here: &Monitor) -> Option<String> {
    let (was, here) = (monitor_of(props)?, here.as_ref()?);
    (was != *here).then(|| moved_key(conn, &was))
}

/// Each monitor's entries in `snap` under the connector it is on now (`present`): see [`makes_way`] and [`moved`].
/// → the connectors with a monitor `snap` knows nothing of where it had another one.
pub(crate) fn seat(snap: &mut Snapshot, present: &BTreeMap<String, Monitor>) -> Vec<String> {
    fn rename(snap: &mut Snapshot, from: &str, to: &str) {
        snap.outputs.remove(to);
        snap.output_props.remove(to);
        if let Some(o) = snap.outputs.remove(from) {
            snap.outputs.insert(to.to_string(), o);
        }
        if let Some(m) = snap.output_props.remove(from) {
            snap.output_props.insert(to.to_string(), m);
        }
        if let Some(c) = snap.parked.as_mut().and_then(|pk| pk.connector.as_mut()).filter(|c| c.as_str() == from) {
            *c = to.to_string();
        }
    }
    let mut strangers = Vec::new();
    for (conn, here) in present {
        let props = snap.outputs.get(conn).map(|o| &o.props).or(snap.output_props.get(conn));
        if let Some(to) = props.and_then(|m| makes_way(conn, m, here)) {
            rename(snap, conn, &to);
            strangers.push(conn.clone());
        }
    }
    for (conn, here) in present {
        if snap.outputs.contains_key(conn) || snap.output_props.contains_key(conn) {
            continue;
        }
        let all = snap.outputs.iter().map(|(k, o)| (k, &o.props)).chain(&snap.output_props);
        if let Some(from) = moved(all, conn, here) {
            rename(snap, &from, conn);
            strangers.retain(|c| c != conn);
        }
    }
    strangers
}

/// What All shows in `snap` and the fit it has there, for a screen it doesn't know: off one that is `present`
/// first. A part of a picture across the screens has a fit of its own, never this one's.
pub(crate) fn alls(snap: &Snapshot, present: &BTreeMap<String, Monitor>) -> (Option<String>, Option<Value>) {
    let mut on: Vec<(&String, &OutputSnap)> = snap
        .outputs
        .iter()
        .filter(|(_, o)| o.props.get("group").and_then(Value::as_str).unwrap_or("all") == "all")
        .filter(|(_, o)| o.content.is_some())
        .collect();
    on.sort_by_key(|(c, _)| !present.contains_key(*c));
    let fit = on.iter().find(|(_, o)| !o.props.contains_key("span")).and_then(|(_, o)| o.layer.get("fit"));
    (on.first().and_then(|(_, o)| o.content.clone()), fit.cloned())
}

/// What `snap` has on output `conn`.
fn shown_in(snap: &Snapshot, conn: &str) -> Option<Value> {
    let source = snap.sources.get(snap.outputs.get(conn)?.content.as_ref()?)?.clone();
    serde_json::to_value(Shown { source, at_ms: snap.saved_unix_ms }).ok()
}

/// The wallpaper kept in `props`.
pub(crate) fn shown(props: &Map<String, Value>) -> Option<Shown> {
    serde_json::from_value(props.get(SHOWN)?.clone()).ok()
}

/// A new wallpaper for `outputs` (an alias), or a stop (`None`): the one kept from before for an output of it
/// never comes back. One for `out:*` is All's from now on: an output gone meanwhile can't be told, so it
/// loses its group here, or it would come back to a group with nothing to show.
pub(crate) fn forget_shown(all: &mut BTreeMap<String, Map<String, Value>>, outputs: Option<&str>) {
    all.retain(|conn, m| {
        let group = m.get("group").and_then(Value::as_str).unwrap_or("all");
        let its = |o: &str| o == "out:*" || o == format!("outs:{group}") || o == format!("out:{conn}");
        if outputs.is_none_or(its) {
            m.remove(SHOWN);
        }
        if outputs == Some("out:*") {
            m.remove("group");
        }
        !m.keys().all(|k| IDENTITY.contains(&k.as_str()))
    });
}

/// The settable props of node `id` that differ from their defaults, without `skip`.
fn settings(g: &Graph, id: &str, kind: NodeKind, skip: &[&str]) -> Map<String, Value> {
    let mut m = Map::new();
    for (prop, pd) in schema_for_kind(kind) {
        if pd.readonly || skip.contains(&prop) {
            continue;
        }
        if let Ok(v) = g.get(&PropPath(format!("{id}.{prop}")))
            && v != pd.default
        {
            m.insert(prop.to_string(), v.to_json());
        }
    }
    m
}

/// What output `out:<conn>` keeps when it goes (`now`: the snapshot of that moment); empty = nothing but defaults.
/// The settings are the graph's: one back while its switch still runs has the old picture on it. Guard:
/// `tests/api.rs::an_output_back_during_a_relayout_shows_each_picture_in_its_place`.
pub(crate) fn of(g: &Graph, conn: &str, now: &Snapshot) -> Map<String, Value> {
    let out = format!("out:{conn}");
    let mut m = settings(g, &out, NodeKind::Output, &[]);
    let main = settings(g, &format!("lay:{conn}:main"), NodeKind::Layer, &["output", "content"]);
    if !main.is_empty() {
        m.insert(MAIN.into(), Value::Object(main));
    }
    m.extend(shown_in(now, conn).map(|s| (SHOWN.to_string(), s)));
    if !m.is_empty() {
        for k in IDENTITY {
            if let Ok(v) = g.get(&PropPath(format!("{out}.{k}"))) {
                m.insert(k.into(), v.to_json());
            }
        }
    }
    m
}

/// The settings of a saved main layer (`OutputSnap::layer`, every one of them) that differ from their defaults.
pub(crate) fn changed(layer: &Map<String, Value>) -> Map<String, Value> {
    let schema = schema_for_kind(NodeKind::Layer);
    let default = |k: &str| schema.iter().find(|(n, _)| *n == k).map(|(_, pd)| pd.default.to_json());
    layer.iter().filter(|(k, v)| default(k).as_ref() != Some(*v)).map(|(k, v)| (k.clone(), v.clone())).collect()
}

/// The same as [`of`] for an output (`o`) `snap` saved as plugged in that isn't now; the snapshot
/// names its monitor whenever there is something to keep.
pub(crate) fn of_saved(snap: &Snapshot, conn: &str, o: &OutputSnap) -> Map<String, Value> {
    let main = changed(&o.layer);
    let mut m = o.props.clone();
    if !main.is_empty() {
        m.insert(MAIN.into(), Value::Object(main));
    }
    m.extend(shown_in(snap, conn).map(|s| (SHOWN.to_string(), s)));
    m
}

/// Put the settings `conn` kept (`props`) back on it and its main layer.
pub(crate) fn recall(g: &mut Graph, conn: &str, props: &Map<String, Value>) {
    let own: Map<String, Value> = props
        .iter()
        .filter(|(k, _)| ![MAIN, SHOWN].contains(&k.as_str()) && !IDENTITY.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    apply(g, &format!("out:{conn}"), &own);
    if let Some(Value::Object(main)) = props.get(MAIN) {
        apply(g, &format!("lay:{conn}:main"), main);
    }
}

/// `set_json` every prop of `props` on node `id` (snapshot / remembered values; a value
/// the schema rejects is logged and skipped).
pub(crate) fn apply(g: &mut Graph, id: &str, props: &Map<String, Value>) {
    for (k, v) in props {
        if let Err(e) = g.set_json(&PropPath(format!("{id}.{k}")), v) {
            log::event(
                "runtime",
                Level::Warn,
                "snapshot.prop_rejected",
                None,
                json!({ "node": id, "prop": k, "value": v, "error": e.to_string() }),
            );
        }
    }
}

/// `span` for a connector that isn't plugged in, in its remembered props. A part of one picture
/// across the outputs and a whole picture each have a fit of their own: the kept one goes when
/// one becomes the other.
pub(crate) fn remember_span(
    props: &mut BTreeMap<String, Map<String, Value>>,
    conn: &str,
    v: &PropValue,
) {
    let kept = props.entry(conn.to_string()).or_default();
    let had = kept.contains_key("span");
    if *v == PropValue::Null {
        kept.remove("span");
    } else {
        kept.insert("span".into(), v.to_json());
    }
    if had != kept.contains_key("span")
        && let Some(Value::Object(main)) = kept.get_mut(MAIN)
    {
        main.remove("fit");
        if main.is_empty() {
            kept.remove(MAIN);
        }
    }
    if kept.keys().all(|k| IDENTITY.contains(&k.as_str())) {
        props.remove(conn);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(s: &str) -> PropPath {
        PropPath(s.to_string())
    }

    fn plug(g: &mut Graph) {
        let id = json!({"make": "Acme", "model": "X1"});
        g.create(NodeKind::Output, Some("out:DP-1".into()), id.as_object().unwrap().clone()).unwrap();
    }

    fn fit(g: &Graph) -> Value {
        g.get(&p("lay:DP-1:main.fit")).unwrap().to_json()
    }

    /// A monitor unplugged and put back has the fit it had, with nobody there to set it again.
    #[test]
    fn a_monitor_back_has_its_fit() {
        let mut g = Graph::new();
        let now = Snapshot::parse(br#"{"version": 1}"#).unwrap();
        plug(&mut g);
        assert!(of(&g, "DP-1", &now).is_empty(), "defaults aren't kept");
        g.set(&p("lay:DP-1:main.fit"), PropValue::Str("fit".into())).unwrap();
        g.set(&p("out:DP-1.group"), PropValue::Str("s1".into())).unwrap();
        let kept = of(&g, "DP-1", &now);
        g.destroy("out:DP-1").unwrap();
        plug(&mut g);
        assert_eq!(fit(&g), "fill", "precondition: a new layer has the default");
        recall(&mut g, "DP-1", &kept);
        assert_eq!(fit(&g), "fit");
        assert_eq!(g.get(&p("out:DP-1.group")).unwrap().to_json(), "s1");
        assert_eq!((&kept["make"], &kept["model"]), (&json!("Acme"), &json!("X1")));
    }

    /// One plugged in when the snapshot was saved and gone at the restore: the same.
    #[test]
    fn a_saved_monitor_that_is_gone_keeps_its_fit() {
        let layer = json!({"fit": "fit", "opacity": 1.0, "viewport": [0.0, 0.0, 1.0, 1.0]});
        let saved: OutputSnap =
            serde_json::from_value(json!({"content": null, "props": {}, "layer": layer})).unwrap();
        let snap = Snapshot::parse(br#"{"version": 1}"#).unwrap();
        assert_eq!(Value::Object(of_saved(&snap, "DP-1", &saved)), json!({"main": {"fit": "fit"}}));
    }

    /// Its part of one picture given or taken while it is away: the fit it had was for the other.
    #[test]
    fn a_kept_fit_goes_with_the_kind_of_picture_it_was_for() {
        let part = |x: f64| {
            Graph::typed_for_set(NodeKind::Output, "span", &json!([x, 0.0, 1.0, 1.0, 2.0, 1.0])).unwrap()
        };
        let kept = json!({"span": part(0.0).to_json(), "main": {"fit": "stretch"}, "make": "Acme"});
        let mut all = BTreeMap::from([("DP-1".to_string(), kept.as_object().unwrap().clone())]);
        remember_span(&mut all, "DP-1", &part(1.0));
        assert_eq!(all["DP-1"]["main"]["fit"], "stretch", "another part of a picture across them");
        remember_span(&mut all, "DP-1", &PropValue::Null);
        assert!(!all.contains_key("DP-1"), "{all:?}");
    }

    /// Two monitors swapped while nothing ran: each finds its own on its new connector, the parked one's too. A third
    /// one's stays under no connector, and a monitor that names none, then or now, changes nothing.
    #[test]
    fn a_saved_monitor_is_found_on_its_new_connector() {
        let on = |model: &str| json!({"content": null, "props": {"make": "Acme", "model": model, "group": model}});
        let saved = |parked: &str| {
            let snap = json!({"version": 1, "outputs": {"DP-1": on("A"), "DP-2": on("B"), "DP-3": on("C")},
                "sources": {"src1": {"kind": "color"}},
                "output_props": {"DP-4": {"make": "Acme", "model": "D", "group": "D"}},
                "parked": {"id": "src1", "resume_paused": false, "connector": parked}});
            Snapshot::parse(snap.to_string().as_bytes()).unwrap()
        };
        let now = |ms: &[(&str, &str)]| -> BTreeMap<String, Monitor> {
            ms.iter().map(|(c, m)| (c.to_string(), monitor(if m.is_empty() { "" } else { "Acme" }, m))).collect()
        };
        let model = |s: &Snapshot, c: &str| s.outputs.get(c).map(|o| o.props["model"].clone());
        let mut s = saved("DP-4");
        let strangers = seat(&mut s, &now(&[("DP-1", "B"), ("DP-2", "A"), ("DP-3", "E"), ("DP-4", "F"), ("DP-5", "D")]));
        assert_eq!(strangers, ["DP-3", "DP-4"]);
        assert_eq!([model(&s, "DP-1"), model(&s, "DP-2"), model(&s, "DP-3")], [Some(json!("B")), Some(json!("A")), None]);
        assert_eq!(s.output_props["DP-5"]["model"], "D");
        assert_eq!(s.parked.as_ref().unwrap().connector.as_deref(), Some("DP-5"));
        assert_eq!(moved(s.outputs.iter().map(|(k, o)| (k, &o.props)), "DP-9", &monitor("Acme", "C")).as_deref(), Some("DP-3 Acme C"));
        let mut s = saved("DP-1");
        let was = s.clone();
        assert!(seat(&mut s, &now(&[("DP-1", ""), ("DP-2", "B"), ("DP-3", "C")])).is_empty());
        assert_eq!(s, was);
    }

    /// The wallpaper kept for a gone output goes with a stop and with a newer one for it, its group or every
    /// output, never with another screen's; one for every output takes the group it was in too.
    #[test]
    fn a_kept_wallpaper_goes_with_a_newer_one() {
        let source = json!({"kind": "video", "path": ""});
        let kept = json!({"group": "s1", "make": "Acme", "model": "X1", SHOWN: {"source": source, "at_ms": 5}});
        for (outputs, stays, group) in [
            (None, false, true),
            (Some("out:*"), false, false),
            (Some("outs:s1"), false, true),
            (Some("out:DP-1"), false, true),
            (Some("outs:all"), true, true),
            (Some("out:DP-2"), true, true),
        ] {
            let mut all = BTreeMap::from([("DP-1".to_string(), kept.as_object().unwrap().clone())]);
            forget_shown(&mut all, outputs);
            let left = all.get("DP-1").cloned().unwrap_or_default();
            assert_eq!((shown(&left).is_some(), left.contains_key("group")), (stays, group), "{outputs:?}");
        }
        // one with no group saved follows All
        for (outputs, stays) in [("outs:all", false), ("outs:s1", true)] {
            let mut own = kept.as_object().unwrap().clone();
            own.remove("group");
            let mut all = BTreeMap::from([("DP-1".to_string(), own)]);
            forget_shown(&mut all, Some(outputs));
            assert_eq!(all.get("DP-1").is_some_and(|m| shown(m).is_some()), stays, "{outputs}");
        }
    }
}
