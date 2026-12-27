//! Which screens are heard once they show different things ("Sound from"): the first entry of the
//! user's list (`player.sound_from`) that applies.
//!
//! The player decides, not the backend: with the app closed a rotation runs here alone, and its next
//! item may have no sound. The backend sends the list and each source's `loudness_lufs`.
//!
//! - **The choice** ([`choose`], pure): each output group shows one wallpaper. An output's name = its
//!   group's wallpaper, passed over while that output is gone, out of use or its wallpaper has no
//!   sound; `all` = every one; `loudest` = the one with the highest level (what is set and measured,
//!   never a meter: it can't change during a song), ties to the first screen. No entry applying, or
//!   fewer than two groups showing anything: every one is heard.
//! - **On the sources** ([`Runtime::update_heard`]): `gain.heard` 0 or −96, a 30 ms ramp. A switch's B
//!   gets, before its effect starts, what it will have once it shows, so the recipe sees it as audible
//!   (`onset::audible`) and it doesn't fade in late.
//! - **Reported**: `player.sound_by` (the entry, "" = no rule), `out:<c>.heard`, `sound.heard`.
//!
//! See `docs/player/modules/graph-properties.md` § Which screens are heard.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::{Map, Value};

use crate::anim::{AnimUnit, Animation, Curve, PropPath};
use crate::graph::{NodeKind, PropValue};
use crate::log::{self, Level};
use crate::onset;
use crate::recipes::transition::ANTICLICK;
use crate::runtime::Runtime;
use crate::units::{SILENT_DB, db_to_lin};

/// Levels closer than this are the same level: the first screen's wins.
const TIE_DB: f64 = 0.1;

/// `player.sound_from`: `{order: [<output>|"all"|"loudest"…], screens: [<output>…]}`, `screens` in the
/// user's arrangement (it settles ties). Anything else in it is ignored; no order = no rule.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SoundFrom {
    pub order: Vec<String>,
    pub screens: Vec<String>,
}

impl SoundFrom {
    pub fn from_map(m: &Map<String, Value>) -> SoundFrom {
        let list = |k: &str| {
            m.get(k)
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        SoundFrom {
            order: list("order"),
            screens: list("screens"),
        }
    }
}

/// An output in use.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    pub out: String,
    pub group: String,
    /// What it shows; an effect's incoming side.
    pub src: Option<String>,
}

/// Who is heard: `group` None = every one; `by` = the entry that says so ("" = no rule).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Choice {
    pub by: String,
    pub group: Option<String>,
}

impl Choice {
    pub fn hears(&self, group: &str) -> bool {
        self.group.as_deref().is_none_or(|g| g == group)
    }
}

/// `level`: a source's level in dB, None = it has no sound.
pub fn choose(rule: &SoundFrom, shown: &[Shown], level: &dyn Fn(&str) -> Option<f64>) -> Choice {
    // group → its wallpaper, in the arrangement's order
    let place = |o: &str| {
        rule.screens
            .iter()
            .position(|s| s == o)
            .unwrap_or(usize::MAX)
    };
    let mut outs: Vec<&Shown> = shown.iter().collect();
    outs.sort_by_key(|s| place(&s.out));
    let mut groups: Vec<(&str, &str)> = Vec::new();
    for s in &outs {
        if let Some(src) = &s.src
            && !groups.iter().any(|(g, _)| *g == s.group)
        {
            groups.push((&s.group, src));
        }
    }
    if groups.len() < 2 {
        return Choice::default();
    }
    let sounding: Vec<(&str, f64)> = groups
        .iter()
        .filter_map(|(g, src)| level(src).map(|l| (*g, l)))
        .collect();
    if sounding.is_empty() {
        return Choice::default();
    }
    for entry in &rule.order {
        let group = match entry.as_str() {
            "all" => None,
            "loudest" => {
                let mut best = sounding[0];
                for s in &sounding[1..] {
                    if s.1 > best.1 + TIE_DB {
                        best = *s;
                    }
                }
                Some(best.0.to_string())
            }
            out => {
                let Some(s) = outs.iter().find(|s| s.out == out) else {
                    continue;
                };
                if !sounding.iter().any(|(g, _)| *g == s.group) {
                    continue;
                }
                Some(s.group.clone())
            }
        };
        return Choice {
            by: entry.clone(),
            group,
        };
    }
    Choice::default()
}

/// `sound.heard`: who is heard changed.
#[derive(Serialize, schemars::JsonSchema)]
pub struct SoundHeardEvent {
    /// The entry of `player.sound_from` that applies ("" = no rule: every screen is heard).
    pub by: String,
    /// The outputs in use whose wallpaper is heard.
    pub heard: Vec<String>,
}

/// What the runtime keeps between two looks.
#[derive(Debug, Default)]
pub(crate) struct HeardRt {
    by: String,
    outs: Vec<(String, bool)>,
    /// A source may sit at `gain.heard` −96.
    ruled: bool,
}

impl Runtime {
    /// Bring every source's `gain.heard` to the list's word. Runs with each `sync_sources`, before the
    /// changes go to the sources, so a new one opens with it.
    pub(crate) fn update_heard(&mut self) {
        let rule = match self.graph.get(&PropPath("player.sound_from".into())) {
            Ok(PropValue::Map(m)) => SoundFrom::from_map(&m),
            _ => SoundFrom::default(),
        };
        if rule.order.is_empty() && !self.heard.ruled && self.heard.outs.is_empty() {
            return;
        }
        // what each output in use shows, and both sides of its effect
        let mut shown = Vec::new();
        let mut on: BTreeMap<String, BTreeSet<String>> = BTreeMap::new(); // source → the groups showing it
        for out in self.graph.ids_of(NodeKind::Output) {
            if !self.bool_prop(&out, "enabled") {
                continue;
            }
            let conn = out.strip_prefix("out:").unwrap_or(&out).to_string();
            let group = self.str_prop(&out, "group");
            let layer = format!("lay:{conn}:main");
            let content = self.str_prop(&layer, "content");
            for s in self.shown_by(&layer) {
                on.entry(s).or_default().insert(group.clone());
            }
            let src = match self.graph.kind_of(&content) {
                Some(NodeKind::Effect) => Some(self.str_prop(&content, "to")),
                Some(NodeKind::Source) => Some(content),
                _ => None,
            };
            shown.push(Shown {
                out: conn,
                group,
                src,
            });
        }
        let now = choose(&rule, &shown, &|s| self.sound_level(s));
        let mut want: BTreeMap<String, bool> = on
            .into_iter()
            .map(|(s, groups)| (s, groups.iter().any(|g| now.hears(g))))
            .collect();
        // what is still to show: heard as it will be once it does
        let mut coming: Vec<(String, Vec<String>)> = self
            .pending_show
            .iter()
            .map(|(id, cs)| (id.clone(), cs.iter().cloned().collect()))
            .collect();
        if self.tr.bounds().0 > 0 {
            for t in self.tr.status() {
                if t.phase.pre_running() {
                    let outs = t.outputs.iter();
                    coming.push((
                        t.to,
                        outs.map(|o| o.strip_prefix("out:").unwrap_or(o).to_string())
                            .collect(),
                    ));
                }
            }
        }
        for (id, outs) in coming {
            let groups: BTreeSet<String> = shown
                .iter()
                .filter(|s| outs.contains(&s.out))
                .map(|s| s.group.clone())
                .collect();
            let then: Vec<Shown> = shown
                .iter()
                .map(|s| Shown {
                    src: if groups.contains(&s.group) {
                        Some(id.clone())
                    } else {
                        s.src.clone()
                    },
                    ..s.clone()
                })
                .collect();
            let c = choose(&rule, &then, &|s| self.sound_level(s));
            // shown already on another screen: what it is now holds
            want.entry(id)
                .or_insert_with(|| groups.iter().any(|g| c.hears(g)));
        }
        let unruled = now.group.is_none();
        let mut silenced = false;
        for id in self.graph.ids_of(NodeKind::Source) {
            // one no output shows or waits for keeps what it has, until no rule silences anything
            let heard = match want.get(&id) {
                Some(h) => *h,
                None if unruled => true,
                None => continue,
            };
            silenced |= !heard;
            self.bring_heard(&id, if heard { 0.0 } else { SILENT_DB });
        }
        self.heard.ruled = silenced;
        self.arm_gain_timer_if_needed();

        let outs: Vec<(String, bool)> = shown
            .iter()
            .map(|s| (s.out.clone(), now.hears(&s.group)))
            .collect();
        if outs == self.heard.outs && now.by == self.heard.by {
            return;
        }
        for (o, h) in &outs {
            let _ = self
                .graph
                .set_observed_on(&format!("out:{o}"), "heard", PropValue::Bool(*h));
        }
        let _ = self
            .graph
            .set_observed_on("player", "sound_by", PropValue::Str(now.by.clone()));
        log::event(
            "sound",
            Level::Info,
            "sound.heard",
            None,
            log::fields_of(&SoundHeardEvent {
                by: now.by.clone(),
                heard: outs
                    .iter()
                    .filter(|(_, h)| *h)
                    .map(|(o, _)| o.clone())
                    .collect(),
            }),
        );
        self.heard.by = now.by;
        self.heard.outs = outs;
    }

    /// How loud `id` plays by what is set and measured: its own loudness and the volume, override and
    /// screen gains, each where its ramp ends. None = no sound: no audio, a broken scene, a silent
    /// track (`loudness_lufs` at the floor).
    fn sound_level(&self, id: &str) -> Option<f64> {
        if !onset::has_audio(&self.graph, id) || self.bool_prop(id, "broken") {
            return None;
        }
        let num = |prop: &str| match self.graph.get(&PropPath(format!("{id}.{prop}"))) {
            Ok(PropValue::F64(v)) => v,
            _ => 0.0,
        };
        let own = num("loudness_lufs");
        if own <= SILENT_DB {
            return None;
        }
        let gain = |slot: &str| {
            let path = PropPath(format!("{id}.gain.{slot}"));
            self.setting_anim
                .live_target_of(&path)
                .unwrap_or_else(|| num(&format!("gain.{slot}")))
        };
        Some(own + gain("user") + gain("override") + gain("screen"))
    }

    fn bring_heard(&mut self, id: &str, db: f64) {
        let path = PropPath(format!("{id}.gain.heard"));
        let cur = match self.graph.get(&path) {
            Ok(PropValue::F64(v)) => v,
            _ => return,
        };
        let going = self.setting_anim.live_target_of(&path);
        if (going.unwrap_or(cur) - db).abs() < 0.01 {
            return;
        }
        self.anim.cancel_target(&path);
        self.setting_anim.cancel_target(&path);
        // nothing of it plays yet: it opens with it
        if !self.bool_prop(id, "ready") {
            let _ = self.graph.set(&path, PropValue::F64(db));
            return;
        }
        self.setting_anim.add(Animation {
            target: path,
            from: db_to_lin(cur),
            to: if db < 0.0 { 0.0 } else { 1.0 },
            start: self.base_now(),
            duration: ANTICLICK,
            curve: Curve::Linear,
            unit: AnimUnit::GainLinear,
            corr: None,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(order: &[&str]) -> SoundFrom {
        SoundFrom {
            order: order.iter().map(|s| s.to_string()).collect(),
            screens: ["A", "B", "C"].map(String::from).to_vec(),
        }
    }

    fn on(out: &str, group: &str, src: &str) -> Shown {
        Shown {
            out: out.into(),
            group: group.into(),
            src: (!src.is_empty()).then(|| src.to_string()),
        }
    }

    /// (`by`, the heard group or "*"); a source's level by its name: "quiet" −30, "loud" −10,
    /// "mute" none, anything else −14.
    fn who(order: &[&str], shown: &[Shown]) -> (String, String) {
        let c = choose(&rule(order), shown, &|s| match s {
            "mute" => None,
            "quiet" => Some(-30.0),
            "loud" => Some(-10.0),
            _ => Some(-14.0),
        });
        (c.by, c.group.unwrap_or_else(|| "*".into()))
    }

    fn is(got: (String, String), by: &str, group: &str) {
        assert_eq!(got, (by.to_string(), group.to_string()));
    }

    const LIST: [&str; 4] = ["A", "B", "all", "loudest"];

    #[test]
    fn the_top_entry_that_applies_wins() {
        let two = [on("A", "all", "x"), on("B", "s2", "y")];
        is(who(&LIST, &two), "A", "all");
        is(who(&["B", "A", "all", "loudest"], &two), "B", "s2");
        is(who(&["all", "A", "B", "loudest"], &two), "all", "*");
    }

    #[test]
    fn a_screen_that_is_gone_or_silent_is_passed_over() {
        let two = [on("A", "all", "mute"), on("B", "s2", "y")];
        is(who(&LIST, &two), "B", "s2");
        // gone or out of use: not among the outputs
        let two = [on("B", "s2", "y"), on("C", "s3", "z")];
        is(who(&LIST, &two), "B", "s2");
        // it shows nothing
        let three = [on("A", "s1", ""), on("B", "s2", "y"), on("C", "s3", "z")];
        is(who(&LIST, &three), "B", "s2");
        // no "Only" entry applies: the ones below them
        let two = [on("A", "all", "mute"), on("C", "s3", "z")];
        is(who(&LIST, &two), "all", "*");
    }

    #[test]
    fn a_followers_entry_means_alls_wallpaper() {
        let three = [on("A", "all", "x"), on("B", "all", "x"), on("C", "s3", "z")];
        is(who(&["B", "C", "all", "loudest"], &three), "B", "all");
        is(who(&["C", "B", "all", "loudest"], &three), "C", "s3");
    }

    #[test]
    fn loudest_is_the_highest_level_ties_to_the_first_screen() {
        let l = ["loudest", "A", "B", "all"];
        is(
            who(&l, &[on("A", "s1", "quiet"), on("B", "s2", "loud")]),
            "loudest",
            "s2",
        );
        is(
            who(&l, &[on("A", "s1", "x"), on("B", "s2", "y")]),
            "loudest",
            "s1",
        );
        // the arrangement's order, not the outputs'
        is(
            who(&l, &[on("B", "s2", "y"), on("A", "s1", "x")]),
            "loudest",
            "s1",
        );
        // one with no sound is never the loudest
        is(
            who(&l, &[on("A", "s1", "mute"), on("B", "s2", "quiet")]),
            "loudest",
            "s2",
        );
    }

    #[test]
    fn one_wallpaper_or_no_sound_at_all_needs_no_rule() {
        is(
            who(&LIST, &[on("A", "all", "x"), on("B", "all", "x")]),
            "",
            "*",
        );
        is(
            who(&LIST, &[on("A", "s1", "mute"), on("B", "s2", "mute")]),
            "",
            "*",
        );
        is(
            who(&LIST, &[on("A", "s1", "x"), on("B", "s2", "")]),
            "",
            "*",
        );
        is(who(&[], &[on("A", "s1", "x"), on("B", "s2", "y")]), "", "*");
    }

    #[test]
    fn a_malformed_value_is_no_rule() {
        let m = serde_json::json!({"order": "A", "screens": [1, "B"], "x": 1});
        let r = SoundFrom::from_map(m.as_object().unwrap());
        assert!(r.order.is_empty());
        assert_eq!(r.screens, ["B"]);
    }
}
