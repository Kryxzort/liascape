//! Playlist start (`docs/player/modules/programs.md` § Playlist start and resume points): "When the playlist starts again" = start over
//! (default) | resume where it left off. A keyed program (`key` = `name:<saved name>`, `bar` or
//! `bar:<screen id>`) keeps a resume point of its own per key (two screens on one playlist are two
//! programs) in `<state>/resume.json` — put when the program is stopped, replaced (its key
//! changes), destroyed or the player quits, whatever its `start_mode`, so switching to Resume
//! later still finds one. At most [`RESUME_MAX_KEYS`] keys, the least recently put dropped. A
//! renamed playlist's points follow its new key ([`ResumeStore::rekey`]). [`plan_start`] is the
//! whole start table, pure.

use std::path::Path;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::Rng;
use super::order::Order;

/// The file in the state dir.
pub const FILE: &str = "resume.json";
/// The most playlists a resume point is kept for.
pub const RESUME_MAX_KEYS: usize = 50;

/// Where a playlist left off.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ResumePoint {
    /// The program that played it (`prog:<name>`), set by [`ResumeStore::put`].
    #[serde(default)]
    pub program: String,
    /// The play order (a shuffle cycle's) and the cursor in it.
    pub order: Vec<String>,
    pub idx: usize,
    pub history: Vec<String>,
    pub hist_idx: usize,
    /// The item that played, its position (s), its play time and the timer's remaining.
    pub path: String,
    pub time_pos: f64,
    pub played_ms: u64,
    pub remaining_ms: u64,
    /// The interval `remaining_ms` counted down from (the timer's `interval_ms` when saved);
    /// `None` = no countdown ran (`on_end`, or a point saved before this field). A resume
    /// re-times it to the interval it plays under ([`resumed_remaining`]).
    #[serde(default)]
    pub countdown_ms: Option<u64>,
    pub last_effect: Option<String>,
    pub saved_unix_ms: u64,
}

/// The countdown a resumed item starts with under a timer of `interval_ms`: the saved
/// `remaining_ms` re-timed from the interval it counted down from (`countdown_ms`) the way a
/// live interval edit is (`rule::retime_remaining`: the elapsed time kept, an interval
/// already used up → a full one); no countdown ran (`None`) → a full interval. The
/// raw saved value made a playlist saved under "switch when video ends" (remaining 0) or a
/// short timer switch at once when played again under a 600 s one.
pub fn resumed_remaining(countdown_ms: Option<u64>, remaining_ms: u64, interval_ms: u64) -> u64 {
    match countdown_ms {
        Some(old) => super::rule::retime_remaining(old, remaining_ms, interval_ms),
        None => interval_ms,
    }
}

/// One entry of `program.rekey`: the playlist keyed `from` is keyed `to` from now on.
#[derive(Debug, Clone, PartialEq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyMove {
    /// Its place in the backend's log of moves, above every earlier one's: a move at or below
    /// the last one applied is a repeat and changes nothing.
    pub seq: u64,
    pub from: String,
    pub to: String,
}

/// `resume.json`: (key, point) pairs, oldest first; one per key and [`ResumePoint::program`].
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ResumeStore {
    #[serde(default)]
    points: Vec<(String, ResumePoint)>,
    /// The `seq` of the last [`KeyMove`] applied (0 = none). In the same file as the points, so
    /// a crash before the write forgets both and the backend's repeat applies the move again.
    #[serde(default)]
    moved_seq: u64,
}

impl ResumeStore {
    /// Where `program` resumes `key`: its own point, else the most recent one of any other (the
    /// playlist picked for a screen that never played it goes on from where it last played).
    pub fn get(&self, key: &str, program: &str) -> Option<&ResumePoint> {
        let mut newest = None;
        for (k, p) in self.points.iter().rev() {
            if k != key {
                continue;
            }
            if p.program == program {
                return Some(p);
            }
            newest = newest.or(Some(p));
        }
        newest
    }

    /// Keep `p` for `key` as `program`'s (the most recent one; another program's point of the
    /// same key stays). Beyond [`RESUME_MAX_KEYS`] keys, the one least recently put goes with
    /// every point of it.
    pub fn put(&mut self, key: &str, program: &str, p: ResumePoint) {
        self.points.retain(|(k, q)| k != key || q.program != program);
        self.points.push((key.to_string(), ResumePoint { program: program.to_string(), ..p }));
        let mut newest: Vec<&str> = Vec::new(); // the keys, most recently put first
        for (k, _) in self.points.iter().rev() {
            if !newest.contains(&k.as_str()) {
                newest.push(k);
            }
        }
        if let Some(gone) = newest.get(RESUME_MAX_KEYS).map(|k| k.to_string()) {
            self.points.retain(|(k, _)| *k != gone);
        }
    }

    /// The last move applied.
    pub fn moved_seq(&self) -> u64 {
        self.moved_seq
    }

    /// Apply `m`: every program's point of `from` is its point of `to`, its age kept. Whatever
    /// was under `to` goes, `from` having points or not: a rename only ever takes a free name, so
    /// it is a leftover of a playlist that is gone and the renamed one must not start from it on
    /// any screen. `None` = a repeat, nothing changed (applied again it would drop the points it
    /// moved); else whether a point moved. Guards: `rekey_*` below, `tests/program.rs` `rekey_*`.
    pub fn rekey(&mut self, m: &KeyMove) -> Option<bool> {
        if m.seq <= self.moved_seq {
            return None;
        }
        self.moved_seq = m.seq;
        if m.from == m.to {
            return Some(false);
        }
        self.points.retain(|(k, _)| *k != m.to);
        let mut moved = false;
        for (key, _) in self.points.iter_mut().filter(|(k, _)| *k == m.from) {
            key.clone_from(&m.to);
            moved = true;
        }
        Some(moved)
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    pub fn keys(&self) -> Vec<String> {
        self.points.iter().map(|(k, _)| k.clone()).collect()
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut b = serde_json::to_vec_pretty(self).unwrap_or_default();
        b.push(b'\n');
        b
    }

    /// `<dir>/resume.json`, or an empty store (none, or unreadable — a resume point is a
    /// convenience, never a reason not to start).
    pub fn load(dir: &Path) -> ResumeStore {
        std::fs::read(dir.join(FILE))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }
}

/// `program.play {from}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartFrom {
    /// Start over: sequential → the first playable item; shuffle → a fresh shuffle.
    Start,
    /// The playlist's resume point (none → as `Start`).
    Resume,
    /// That item at 0 (an explicit play-from beats the setting).
    Index(usize),
}

/// What a start plays: the order with its cursor on the item, where in it, and the clocks.
#[derive(Debug, Clone)]
pub struct StartPlan {
    pub order: Order,
    /// Seconds into the item (0 unless resumed).
    pub position: f64,
    pub played_ms: u64,
    /// The timer's remaining (`None` = a full interval).
    pub remaining_ms: Option<u64>,
    /// It resumed where it left off (exact item, time and play time).
    pub resumed: bool,
}

/// A fresh start's order: sequential → the items as given, the
/// cursor on the first playable one; shuffle → a new permutation whose first is playable
/// and ≠ `avoid_first` (the last one played: a restart never repeats what was just on).
/// `None` when nothing is playable.
pub fn new_start(
    items: &[String],
    skip: &dyn Fn(&str) -> bool,
    shuffle: bool,
    avoid_first: Option<&str>,
    rng: &mut Rng,
) -> Option<Order> {
    let playable = items.iter().filter(|p| !skip(p)).count();
    if playable == 0 {
        return None;
    }
    if !shuffle {
        let idx = items.iter().position(|p| !skip(p))?;
        return Some(Order::new(items.to_vec(), idx, false));
    }
    let mut perm = items.to_vec();
    for _ in 0..64 {
        rng.shuffle(&mut perm);
        let first = perm.iter().position(|p| !skip(p))?;
        if playable <= 1 || avoid_first.is_none_or(|a| perm[first] != a) {
            perm[..=first].rotate_right(1); // the first playable leads
            return Some(Order::from_parts(perm, 0, true, items.to_vec(), Vec::new(), usize::MAX));
        }
    }
    let first = perm.iter().position(|p| !skip(p))?;
    perm[..=first].rotate_right(1);
    Some(Order::from_parts(perm, 0, true, items.to_vec(), Vec::new(), usize::MAX))
}

/// The playlist-start table. `items` = the program's items (bar order), `point` = the
/// key's resume point, `avoid_first` = the last item played (a fresh shuffle won't start
/// there). `None` when nothing is playable.
pub fn plan_start(
    items: &[String],
    skip: &dyn Fn(&str) -> bool,
    shuffle: bool,
    from: StartFrom,
    point: Option<&ResumePoint>,
    rng: &mut Rng,
) -> Option<StartPlan> {
    let fresh = |order: Order| StartPlan {
        order,
        position: 0.0,
        played_ms: 0,
        remaining_ms: None,
        resumed: false,
    };
    match from {
        StartFrom::Index(i) => {
            let i = i.min(items.len().checked_sub(1)?);
            if !shuffle {
                return Some(fresh(Order::new(items.to_vec(), i, false)));
            }
            // shuffle (`AppOps.PlayFrom`): the clicked item first, the rest of its cycle shuffled
            let mut play: Vec<String> = Vec::with_capacity(items.len());
            play.push(items[i].clone());
            let mut rest: Vec<String> =
                items.iter().enumerate().filter(|(k, _)| *k != i).map(|(_, p)| p.clone()).collect();
            rng.shuffle(&mut rest);
            play.extend(rest);
            let first = play[0].clone();
            Some(fresh(Order::from_parts(play, 0, true, items.to_vec(), vec![first], 0)))
        }
        StartFrom::Start => {
            let avoid = point.map(|p| p.path.as_str());
            new_start(items, skip, shuffle, avoid, rng).map(fresh)
        }
        StartFrom::Resume => {
            let Some(pt) = point.filter(|p| !p.order.is_empty()) else {
                return plan_start(items, skip, shuffle, StartFrom::Start, None, rng);
            };
            let same = super::store::same_items(&pt.order, items);
            if same && !skip(&pt.path) && pt.order.get(pt.idx).is_some() {
                // exactly where it left off
                let o = Order::from_parts(
                    pt.order.clone(),
                    pt.idx,
                    shuffle,
                    items.to_vec(),
                    pt.history.clone(),
                    pt.hist_idx,
                );
                if o.current() == Some(pt.path.as_str()) {
                    return Some(StartPlan {
                        order: o,
                        position: pt.time_pos.max(0.0),
                        played_ms: pt.played_ms,
                        remaining_ms: Some(pt.remaining_ms),
                        resumed: true,
                    });
                }
            }
            // the list was edited meanwhile: re-anchor (the reorder rule) — the same item
            // where it was if it is still there, else the item after its old place, at 0
            let at = pt.order.iter().position(|p| *p == pt.path).unwrap_or(0);
            let mut o = Order::from_parts(
                pt.order.clone(),
                at,
                shuffle,
                pt.order.clone(),
                vec![pt.path.clone()],
                0,
            );
            o.reorder(items, shuffle, rng);
            if items.contains(&pt.path) && !skip(&pt.path) {
                return Some(StartPlan {
                    order: o,
                    position: pt.time_pos.max(0.0),
                    played_ms: pt.played_ms,
                    remaining_ms: Some(pt.remaining_ms),
                    resumed: true,
                });
            }
            let step = o.plan_next(skip, rng)?;
            o.commit(step);
            Some(fresh(o))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: &str = "prog:main";

    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| s.to_string()).collect()
    }

    fn none(_: &str) -> bool {
        false
    }

    fn point(order: &[&str], path: &str) -> ResumePoint {
        let idx = order.iter().position(|p| *p == path).unwrap_or(0);
        ResumePoint {
            program: String::new(),
            order: v(order),
            idx,
            history: v(&[path]),
            hist_idx: 0,
            path: path.into(),
            time_pos: 12.5,
            played_ms: 4000,
            remaining_ms: 6000,
            countdown_ms: Some(10_000),
            last_effect: None,
            saved_unix_ms: 1,
        }
    }

    #[test]
    fn plan_start_sequential_is_item_one() {
        let items = v(&["a", "b", "c"]);
        let pt = point(&["a", "b", "c"], "c");
        let p = plan_start(&items, &none, false, StartFrom::Start, Some(&pt), &mut Rng::new(1))
            .unwrap();
        assert_eq!(p.order.current(), Some("a"));
        assert_eq!((p.position, p.played_ms, p.resumed), (0.0, 0, false));
        assert_eq!(p.remaining_ms, None);
    }

    #[test]
    fn plan_start_shuffle_is_a_new_permutation() {
        let items = v(&["a", "b", "c", "d", "e", "f"]);
        let stored = v(&["c", "a", "f", "b", "e", "d"]);
        let mut rng = Rng::new(9);
        for _ in 0..200 {
            let pt = point(&["c", "a", "f", "b", "e", "d"], "e");
            let p = plan_start(&items, &none, true, StartFrom::Start, Some(&pt), &mut rng).unwrap();
            let mut sorted = p.order.items().to_vec();
            sorted.sort();
            assert_eq!(sorted, items, "a permutation");
            assert_ne!(p.order.current(), Some("e"), "its first ≠ the last played");
            assert_eq!(p.order.current(), Some(p.order.items()[0].as_str()));
        }
        let pt = point(&["c", "a", "f", "b", "e", "d"], "e");
        let p = plan_start(&items, &none, true, StartFrom::Start, Some(&pt), &mut Rng::new(3))
            .unwrap();
        assert_ne!(p.order.items(), stored.as_slice(), "a new shuffle");
    }

    #[test]
    fn plan_start_index_shuffles_the_rest_of_its_cycle() {
        let items = v(&["a", "b", "c", "d", "e", "f"]);
        let p = plan_start(&items, &none, false, StartFrom::Index(2), None, &mut Rng::new(1)).unwrap();
        assert_eq!(p.order.items(), items.as_slice(), "sequential: the bar order from the item");
        assert_eq!(p.order.current(), Some("c"));
        let mut rng = Rng::new(7);
        let mut moved = false;
        for _ in 0..50 {
            let p = plan_start(&items, &none, true, StartFrom::Index(2), None, &mut rng).unwrap();
            assert_eq!(p.order.current(), Some("c"));
            assert_eq!(p.order.items()[0], "c");
            let mut sorted = p.order.items().to_vec();
            sorted.sort();
            assert_eq!(sorted, items, "a permutation");
            moved |= p.order.items()[1..] != ["d", "e", "f", "a", "b"];
        }
        assert!(moved, "the rest is shuffled");
    }

    #[test]
    fn plan_start_skips_a_skipped_first() {
        let items = v(&["a", "b", "c"]);
        let skip = |p: &str| p == "a";
        let p = plan_start(&items, &skip, false, StartFrom::Start, None, &mut Rng::new(1)).unwrap();
        assert_eq!(p.order.current(), Some("b"));
        let mut rng = Rng::new(5);
        for _ in 0..50 {
            let p = plan_start(&items, &skip, true, StartFrom::Start, None, &mut rng).unwrap();
            assert_ne!(p.order.current(), Some("a"));
        }
        let all = |_: &str| true;
        assert!(plan_start(&items, &all, false, StartFrom::Start, None, &mut rng).is_none());
    }

    #[test]
    fn plan_start_resume_is_exact_and_falls_back() {
        let items = v(&["a", "b", "c", "d"]);
        let mut rng = Rng::new(1);
        let mut pt = point(&["a", "b", "c", "d"], "c");
        pt.history = v(&["a", "b", "c"]);
        pt.hist_idx = 2;
        let p = plan_start(&items, &none, false, StartFrom::Resume, Some(&pt), &mut rng).unwrap();
        assert!(p.resumed);
        assert_eq!(p.order.current(), Some("c"));
        assert_eq!(p.order.history().0, v(&["a", "b", "c"]).as_slice());
        assert_eq!((p.position, p.played_ms, p.remaining_ms), (12.5, 4000, Some(6000)));
        // nothing to resume → as Start
        let p = plan_start(&items, &none, false, StartFrom::Resume, None, &mut rng).unwrap();
        assert!(!p.resumed);
        assert_eq!(p.order.current(), Some("a"));
        // an explicit item beats it
        let p = plan_start(&items, &none, false, StartFrom::Index(3), Some(&pt), &mut rng).unwrap();
        assert_eq!((p.order.current(), p.position), (Some("d"), 0.0));
    }

    #[test]
    fn plan_start_resume_after_edit_reanchors() {
        let mut rng = Rng::new(1);
        let pt = point(&["a", "b", "c", "d"], "c");
        // c removed: the item after its old place, at 0
        let items = v(&["a", "b", "d"]);
        let p = plan_start(&items, &none, false, StartFrom::Resume, Some(&pt), &mut rng).unwrap();
        assert_eq!(p.order.current(), Some("d"));
        assert!(!p.resumed);
        assert_eq!(p.position, 0.0);
        // c kept, an item added: c at its time, the order re-anchored on it
        let items = v(&["a", "b", "c", "d", "e"]);
        let p = plan_start(&items, &none, false, StartFrom::Resume, Some(&pt), &mut rng).unwrap();
        assert_eq!(p.order.current(), Some("c"));
        assert!(p.resumed);
        assert_eq!(p.order.items().len(), 5);
    }

    #[test]
    fn resumed_remaining_retimes_to_the_current_interval() {
        // same interval: as saved
        assert_eq!(resumed_remaining(Some(10_000), 6000, 10_000), 6000);
        // an 8 s timer 6 s in, resumed under 600 s: the 6 s elapsed kept
        assert_eq!(resumed_remaining(Some(8000), 2000, 600_000), 594_000);
        // used up (0 left): never a switch at once — the 8 s elapsed kept under a longer
        // interval, a full one when the elapsed time reaches it
        assert_eq!(resumed_remaining(Some(8000), 0, 600_000), 592_000);
        assert_eq!(resumed_remaining(Some(600_000), 0, 600_000), 600_000);
        // no countdown ran (on_end / an old point): a full interval
        assert_eq!(resumed_remaining(None, 0, 600_000), 600_000);
        // an old point without the field reads as None
        let mut pt = serde_json::to_value(point(&["a"], "a")).unwrap();
        pt.as_object_mut().unwrap().remove("countdown_ms");
        let pt: ResumePoint = serde_json::from_value(pt).unwrap();
        assert_eq!(pt.countdown_ms, None);
    }

    #[test]
    fn resume_store_is_bounded() {
        let mut st = ResumeStore::default();
        for k in 0..60 {
            st.put(&format!("k{k}"), MAIN, point(&["a"], "a"));
        }
        assert_eq!(st.len(), RESUME_MAX_KEYS);
        assert!(st.get("k9", MAIN).is_none(), "the least recently put gone");
        assert!(st.get("k10", MAIN).is_some());
        st.put("k10", MAIN, point(&["a"], "a"));
        st.put("k60", MAIN, point(&["a"], "a"));
        assert!(st.get("k10", MAIN).is_some(), "put again = used again");
        assert!(st.get("k11", MAIN).is_none());
        let back: ResumeStore = serde_json::from_slice(&st.to_bytes()).unwrap();
        assert_eq!(back, st);
    }

    /// Two screens on one playlist, a third on another: each its own point, also through a rename,
    /// a delete (`trash:`) and its undo; a program without one takes the playlist's newest.
    #[test]
    fn each_program_keeps_its_own_point_of_a_key() {
        let at = |st: &ResumeStore, key: &str, program: &str| st.get(key, program).map(|p| p.path.clone());
        let is = |p: &str| Some(p.to_string());
        let mut st = ResumeStore::default();
        st.put("mix", "prog:s1", point(&["x", "y", "z"], "x"));
        st.put("mix", "prog:s2", point(&["x", "y", "z"], "y"));
        st.put("solo", "prog:s3", point(&["x", "y", "z"], "z"));
        assert_eq!(st.keys(), ["mix", "mix", "solo"]);
        assert_eq!((at(&st, "mix", "prog:s1"), at(&st, "mix", "prog:s2")), (is("x"), is("y")));
        assert_eq!(at(&st, "mix", MAIN), is("y"), "none of its own: the newest");
        st.put("mix", "prog:s1", point(&["x", "y", "z"], "z"));
        assert_eq!((at(&st, "mix", "prog:s1"), at(&st, "mix", "prog:s2")), (is("z"), is("y")));
        assert_eq!(at(&st, "mix", MAIN), is("z"), "the newest one now");
        st.put("duo", "prog:s4", point(&["x"], "x")); // a leftover of a screen on none of them
        for (seq, from, to) in [(1, "mix", "duo"), (2, "duo", "trash:1"), (3, "trash:1", "duo (2)")] {
            assert_eq!(st.rekey(&mv(seq, from, to)), Some(true));
            assert_eq!((at(&st, to, "prog:s1"), at(&st, to, "prog:s2")), (is("z"), is("y")), "{to}");
            assert_eq!(at(&st, from, "prog:s1"), None, "none left under {from}");
        }
        assert_eq!(at(&st, "solo", "prog:s3"), is("z"), "another playlist's stays");
        assert_eq!(st.len(), 3, "the leftover went: {:?}", st.keys());
    }

    /// The bound counts playlists: a second screen's points push none out, and the oldest playlist
    /// goes with every point of it.
    #[test]
    fn resume_store_bounds_the_keys_not_the_points() {
        let mut st = ResumeStore::default();
        for k in 0..RESUME_MAX_KEYS {
            for program in [MAIN, "prog:s2"] {
                st.put(&format!("k{k}"), program, point(&["a"], "a"));
            }
        }
        assert_eq!(st.len(), 2 * RESUME_MAX_KEYS);
        st.put("k0", MAIN, point(&["a"], "a"));
        st.put("new", MAIN, point(&["a"], "a"));
        assert!(st.get("k1", MAIN).is_none(), "the least recently put gone");
        assert!(st.get("k0", "prog:s2").is_some(), "k0 was put again on one screen");
        assert_eq!(st.len(), 2 * RESUME_MAX_KEYS - 2 + 1);
    }

    fn mv(seq: u64, from: &str, to: &str) -> KeyMove {
        KeyMove { seq, from: from.into(), to: to.into() }
    }

    #[test]
    fn rekey_moves_the_point_over_a_leftover_and_keeps_its_age() {
        let mut st = ResumeStore::default();
        st.put("a", MAIN, point(&["x", "y"], "y"));
        st.put("other", MAIN, point(&["x"], "x"));
        st.put("b", MAIN, point(&["z"], "z"));
        assert_eq!(st.rekey(&mv(1, "a", "b")), Some(true));
        assert_eq!(st.keys(), ["b", "other"], "still the least recently put");
        assert_eq!(st.get("b", MAIN).unwrap().path, "y", "the renamed one's point, not the leftover");
    }

    #[test]
    fn rekey_without_a_point_only_drops_the_leftover() {
        let mut st = ResumeStore::default();
        st.put("b", MAIN, point(&["z"], "z"));
        st.put("other", MAIN, point(&["x"], "x"));
        assert_eq!(st.rekey(&mv(1, "a", "b")), Some(false));
        assert_eq!(st.keys(), ["other"]);
        assert_eq!(st.rekey(&mv(2, "other", "other")), Some(false));
        assert_eq!(st.keys(), ["other"], "the same key: its point stays");
    }

    #[test]
    fn rekey_repeated_changes_nothing_also_after_a_reload() {
        let mut st = ResumeStore::default();
        st.put("a", MAIN, point(&["x", "y"], "y"));
        assert_eq!(st.rekey(&mv(5, "a", "b")), Some(true));
        let mut st: ResumeStore = serde_json::from_slice(&st.to_bytes()).unwrap();
        assert_eq!(st.moved_seq(), 5);
        assert_eq!(st.rekey(&mv(5, "a", "b")), None, "applied again it would drop b's point");
        assert_eq!(st.rekey(&mv(4, "b", "c")), None);
        assert_eq!(st.keys(), ["b"]);
        // renamed back
        assert_eq!(st.rekey(&mv(6, "b", "a")), Some(true));
        assert_eq!(st.keys(), ["a"]);
        // a file from before moves were kept
        let old: ResumeStore = serde_json::from_str(r#"{"points": []}"#).unwrap();
        assert_eq!(old.moved_seq(), 0);
    }
}
