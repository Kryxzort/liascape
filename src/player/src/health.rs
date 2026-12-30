//! Feature health (`docs/decisions.md` § Report a missing dependency with a warning, never
//! hide the control): which of the player's
//! optional pieces work HERE, and why not — so the backend can put a warning on the setting a missing
//! piece breaks instead of the feature degrading silently. Each entry is `{ok, reason, …}` (`reason`
//! null when ok); `ok: null` = not known yet (the VRAM check runs once, off the loop).
//!
//! - `effects` — the transitions catalogue (`Catalogue::resolve_dir`): none → every switch is a cut.
//! - `vram` — a VRAM measurement (`vram::probe_from_env`, one sample): none → "Limit VRAM per scene" and
//!   "When VRAM runs low" can't act (e.g. an Intel GPU: no NVML, no AMD sysfs, no nvidia-smi). Carries the card's
//!   `total_mib` (null when unmeasured): the backend's bound for "Video memory cap (MiB)".
//! - `hwdec_interop` — the render worker's GL interop for hardware-decoded frames (running player only):
//!   none → hardware decoding copies every frame through the CPU.
//! - `scenes` — the `scene` capability's rule (`Runtime::scenes_available` / `scene-check`).
//! - `automute` — the `automute` capability (the in-player auto-mute Signal): its env gate
//!   (`LIASCAPE_PLAYER_AUTOMUTE=0` turns it off) and the audio bus up. Without it the backend's
//!   `AudioMonitor` mutes only while the app is open. `liascape-player health` knows only the gate
//!   (`ok: null` when on: the bus is known once a player runs).
//! - `bus` — the player audio bus itself (`docs/player/modules/audio-bus.md`): up (or re-targeting) = ok; down = sources play on mpv's
//!   default device instead (nothing stops working, the bus meter and the in-player auto-mute do), with the
//!   reason (`--ao` other than pipewire, `LIASCAPE_PLAYER_BUS=off`, no PipeWire / session manager). `ok: null`
//!   while the first session is still being set up, and in `liascape-player health` (no player: the bus is
//!   known once one runs; `LIASCAPE_PLAYER_BUS=off` is known).
//! - `realtime` — the player's PipeWire graph threads run real-time (`audio::rt`), and so does every scene's
//!   sound (the worker's own watcher reports it, `FromWorker::Realtime`; `scenes` lists the ones off; a paused
//!   or muted scene isn't counted): off =
//!   rtkit refused them (a request burst at login, a session already holding every place), so audio can drop out under CPU
//!   load; the player keeps asking, and the line goes once it is granted. `ok: null` before any graph thread
//!   exists, without PipeWire playback, and in `liascape-player health`.
//!
//! `hello.health` carries them for a running player; `liascape-player health` prints the same (minus the
//! interop, which needs the render worker's GL context) when none runs.

use std::path::Path;
use std::sync::OnceLock;

use serde::Serialize;
use serde_json::{Value, json};

use crate::audio::bus::{BusInfo, BusState, CONNECTING_REASON};
use crate::audio::rt::{RtInfo, RtState};

/// `effects` from a resolved catalogue dir (None = none resolved) and its effect count.
pub fn effects_json(dir: Option<&Path>, count: usize) -> Value {
    match dir {
        Some(d) if count > 0 => json!({ "ok": true, "reason": null, "dir": d, "count": count }),
        Some(d) => json!({ "ok": false, "dir": d, "count": 0,
            "reason": format!("the transitions catalogue at {} has no effects — every switch is a cut", d.display()) }),
        None => json!({ "ok": false, "dir": null, "count": 0,
            "reason": "no transitions catalogue found (LIASCAPE_TRANSITIONS_DIR, ~/.local/lib/liascape/transitions, \
                       the repo) — every switch is a cut" }),
    }
}

/// `effects` for this environment (loads the manifest — cheap: no shader is compiled).
pub fn effects_here() -> Value {
    match crate::gfx::effects::Catalogue::resolve_dir() {
        Some(d) => match crate::gfx::effects::Catalogue::load(&d) {
            Ok(c) => effects_json(Some(&d), c.ids().len()),
            Err(e) => json!({ "ok": false, "dir": d, "count": 0,
                "reason": format!("the transitions catalogue at {} doesn't load ({e}) — every switch is a cut", d.display()) }),
        },
        None => effects_json(None, 0),
    }
}

/// `vram` from a probe's name and one sample's outcome: the card's total VRAM (MiB) when measured. `total_mib`
/// (whole MiB, left out without a measurement) bounds the backend's "Video memory cap (MiB)" setting.
pub fn vram_health(probe: &str, sample: Result<f64, String>) -> VramHealth {
    match sample {
        Ok(total) => VramHealth {
            ok: Some(true),
            reason: None,
            probe: Some(probe.to_string()),
            total_mib: (total.is_finite() && total > 0.0).then(|| total.round() as u64),
            ..VramHealth::default()
        },
        Err(e) => VramHealth {
            ok: Some(false),
            reason: Some(format!(
                "no VRAM measurement here ({e}) — the per-scene VRAM limit and the low-VRAM rule can't act"
            )),
            probe: Some(probe.to_string()),
            ..VramHealth::default()
        },
    }
}

/// `hello.health.vram` / `liascape-player health`'s `vram`: whether VRAM can be measured here.
#[derive(Debug, Clone, Default, Serialize, schemars::JsonSchema)]
pub struct VramHealth {
    /// null while the check still runs.
    pub ok: Option<bool>,
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub probe: Option<String>,
    /// The card's total VRAM in whole MiB; left out without a measurement.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_mib: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub free_mib: Option<u64>,
    /// Only while the check still runs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending: Option<bool>,
}

/// `vram` from one sample of `p` (blocking: nvidia-smi may be spawned).
pub fn vram_of(p: &mut dyn crate::vram::Probe) -> VramHealth {
    let name = p.name();
    let sample = p.sample(&[]);
    let free = sample
        .as_ref()
        .ok()
        .filter(|s| s.free_mib.is_finite() && s.free_mib >= 0.0)
        .map(|s| s.free_mib.floor() as u64);
    // Free at this sample (whole MiB): `scripts/agent-window.sh` refuses `up` on a nearly full card
    // through `liascape-player health`; a serve's `hello.health` keeps its start's, stale by then.
    VramHealth {
        free_mib: free,
        ..vram_health(name, sample.map(|s| s.total_mib))
    }
}

/// One sample from the probe `LIASCAPE_PLAYER_VRAM_PROBE` picks.
pub fn vram_here() -> VramHealth {
    vram_of(crate::vram::probe_from_env().as_mut())
}

static VRAM: OnceLock<VramHealth> = OnceLock::new();

/// Start the VRAM check on its own thread (serve start): `hello` must never wait for it.
pub fn warm() {
    let _ = std::thread::Builder::new()
        .name("lia-health".into())
        .spawn(|| {
            VRAM.get_or_init(vram_here);
        });
}

/// The VRAM check's answer, or `ok: null` while it still runs.
pub fn vram_cached() -> VramHealth {
    VRAM.get().cloned().unwrap_or(VramHealth {
        pending: Some(true),
        ..VramHealth::default()
    })
}

/// `hwdec_interop` from the render worker's interop (`has_worker` false = no render worker yet).
pub fn hwdec_json(has_worker: bool, interop: Option<&str>) -> Value {
    match (has_worker, interop) {
        (_, Some(i)) => json!({ "ok": true, "reason": null, "interop": i }),
        (true, None) => json!({ "ok": false, "interop": null,
            "reason": "no GL interop for hardware-decoded video on this GPU/driver — hardware decoding copies every frame through the CPU (slower, more CPU)" }),
        (false, None) => json!({ "ok": null, "reason": null, "interop": null }),
    }
}

/// `bus` from why there is no bus at all (`Audio::down_reason`) or the bus's `BusInfo`; neither = no answer yet.
/// `state` is the bus probe's (`up` | `retargeting` | `down` | `off`).
pub fn bus_json(off_reason: Option<&str>, info: Option<&BusInfo>) -> Value {
    const NOTE: &str = "sources play on mpv's default device instead (nothing stops, but there is no bus meter and no in-player auto-mute)";
    match (off_reason, info) {
        (Some(r), _) => json!({ "ok": false, "state": "off",
            "reason": format!("the player's audio bus is off ({r}) — {NOTE}") }),
        (None, Some(i)) if i.state != BusState::Down => {
            json!({ "ok": true, "reason": null, "state": i.state })
        }
        // the first session is still being set up: not a failure (yet)
        (None, Some(i)) if i.generation == 0 && i.reason.as_deref() == Some(CONNECTING_REASON) => {
            json!({ "ok": null, "reason": null, "state": i.state })
        }
        (None, Some(i)) => json!({ "ok": false, "state": i.state,
            "reason": format!("the player's audio bus is down ({}) — {NOTE}; it keeps retrying",
                i.reason.as_deref().unwrap_or("no PipeWire / session manager reachable")) }),
        (None, None) => json!({ "ok": null, "reason": null, "state": null }),
    }
}

/// `realtime` from the running player's graph-thread watcher (`None` = no PipeWire playback)
/// and every scene worker's report of its sound thread (`scenes`, by scene id: a scene's sound
/// is a PipeWire context of the worker's process, which the player's watcher can't see). Off
/// when any of them runs without real-time: rtkit refused it (a request burst at login, a
/// playlist's switches) and the watcher is asking again.
pub fn realtime_json(own: Option<&RtInfo>, scenes: &[(String, RtInfo)]) -> Value {
    let all: Vec<&RtInfo> = own.into_iter().chain(scenes.iter().map(|(_, i)| i)).collect();
    let off: Vec<&RtInfo> = all.iter().copied().filter(|i| i.state == RtState::Off).collect();
    if off.is_empty() {
        let state = if all.iter().any(|i| i.state == RtState::On) {
            "on"
        } else if all.is_empty() {
            return json!({ "ok": null, "reason": null, "state": null, "scenes": [] });
        } else {
            "unknown"
        };
        let ok = (state == "on").then_some(true);
        return json!({ "ok": ok, "reason": null, "state": state, "scenes": [] });
    }
    let next = off
        .iter()
        .filter_map(|i| i.next_attempt_ms)
        .min()
        .map(|ms| format!("asking again in {} s", ms.div_ceil(1000)))
        .unwrap_or_else(|| "asking again".into());
    let count = |v: &[&RtInfo], f: fn(&RtInfo) -> usize| v.iter().map(|i| f(i)).sum::<usize>();
    let own_off = own.filter(|i| i.state == RtState::Off);
    let scene_off: Vec<&(String, RtInfo)> =
        scenes.iter().filter(|(_, i)| i.state == RtState::Off).collect();
    let mut who = Vec::new();
    if let Some(i) = own_off {
        who.push(format!("{} of the player's {} own audio graph threads", i.off, i.threads));
    }
    if !scene_off.is_empty() {
        let names: Vec<&str> = scene_off.iter().map(|(id, _)| id.as_str()).collect();
        who.push(format!(
            "the sound of {} scene{} ({})",
            scene_off.len(),
            if scene_off.len() == 1 { "" } else { "s" },
            names.join(", ")
        ));
    }
    let last = off.iter().find_map(|i| i.reason.as_deref());
    json!({ "ok": false, "state": "off",
        "off": count(&off, |i| i.off), "threads": count(&all, |i| i.threads),
        "attempts": off.iter().map(|i| i.attempts).max(),
        "next_attempt_ms": off.iter().filter_map(|i| i.next_attempt_ms).min(),
        "off_for_ms": off.iter().filter_map(|i| i.off_for_ms).max(),
        "scenes": scene_off.iter().map(|(id, i)| json!({
            "id": id, "off": i.off, "threads": i.threads, "attempts": i.attempts,
            "off_for_ms": i.off_for_ms, "next_attempt_ms": i.next_attempt_ms })).collect::<Vec<_>>(),
        "reason": format!(
            "running without real-time scheduling: {} (rtkit refused it: too many requests at once, \
             e.g. at login, or too many of your programs already real-time) — audio can drop out while the CPU is busy; \
             {next}{}",
            who.join(" and "),
            last.map(|r| format!(" (last: {r})")).unwrap_or_default()) })
}

/// `bus` for `liascape-player health` (no player running): only `LIASCAPE_PLAYER_BUS=off` is known.
pub fn bus_here() -> Value {
    if std::env::var("LIASCAPE_PLAYER_BUS").is_ok_and(|v| v == "off") {
        bus_json(Some("disabled by LIASCAPE_PLAYER_BUS=off"), None)
    } else {
        bus_json(None, None)
    }
}

/// `automute` from the env gate and whether the audio bus is up.
pub fn automute_json(env: bool, bus_up: bool) -> Value {
    match (env, bus_up) {
        (false, _) => json!({ "ok": false,
            "reason": "LIASCAPE_PLAYER_AUTOMUTE=0 — the in-player auto-mute is off" }),
        (true, true) => json!({ "ok": true, "reason": null }),
        (true, false) => json!({ "ok": false,
            "reason": "the player's audio bus is down (no PipeWire / session manager reachable, or --ao null) — no in-player auto-mute" }),
    }
}

/// `automute` for `liascape-player health` (no player running): the env gate only.
pub fn automute_here() -> Value {
    if crate::signal::automute::env_enabled() {
        json!({ "ok": null, "reason": null })
    } else {
        automute_json(false, false)
    }
}

/// `scenes` from the scene rule's outcome.
pub fn scenes_json(r: Result<(), String>) -> Value {
    match r {
        Ok(()) => json!({ "ok": true, "reason": null }),
        Err(e) => json!({ "ok": false, "reason": e }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effects_cases() {
        assert_eq!(effects_json(Some(Path::new("/t")), 3)["ok"], true);
        let none = effects_json(None, 0);
        assert_eq!(none["ok"], false);
        assert!(none["reason"].as_str().unwrap().contains("cut"));
        assert_eq!(effects_json(Some(Path::new("/t")), 0)["ok"], false);
    }

    #[test]
    fn vram_cases() {
        let v = |h: VramHealth| serde_json::to_value(h).unwrap();
        assert_eq!(v(vram_health("nvml", Ok(8192.0)))["ok"], true);
        let no = v(vram_health(
            "none",
            Err("disabled by LIASCAPE_PLAYER_VRAM_PROBE=none".into()),
        ));
        assert_eq!(no["ok"], false);
        assert_eq!(no["probe"], "none");
        assert!(no["reason"].as_str().unwrap().contains("LIASCAPE_PLAYER_VRAM_PROBE=none"));
        assert!(no["total_mib"].is_null(), "no measurement, no total: {no}");
    }

    // the card's total reaches `health.vram.total_mib` (the backend bounds Settings' video memory cap by it)
    #[test]
    fn vram_total_from_a_probe() {
        let dir = std::env::temp_dir().join(format!("lia-health-vram-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("vram.json");
        std::fs::write(&f, r#"{"total_mib":8191.6,"free_mib":6000,"procs":{}}"#).unwrap();
        let v = serde_json::to_value(vram_of(&mut crate::vram::FakeProbe(f.clone()))).unwrap();
        assert_eq!(v["ok"], true, "{v}");
        assert_eq!(v["total_mib"], 8192, "rounded to whole MiB: {v}");
        assert_eq!(v["free_mib"], 6000, "free at the sample (agent-window.sh's check): {v}");
        std::fs::write(&f, "not json").unwrap();
        let bad = serde_json::to_value(vram_of(&mut crate::vram::FakeProbe(f))).unwrap();
        assert_eq!(bad["ok"], false);
        assert!(bad["total_mib"].is_null() && bad["free_mib"].is_null(), "{bad}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn realtime_counts_the_player_and_every_scene() {
        let rt = |state, off, next| RtInfo {
            state,
            threads: 1,
            off,
            attempts: off as u32,
            off_for_ms: (off > 0).then_some(3000),
            next_attempt_ms: next,
            reason: None,
        };
        let on = || rt(RtState::On, 0, None);
        let scene = |id: &str, i| (id.to_string(), i);
        assert!(realtime_json(None, &[])["ok"].is_null());
        assert!(realtime_json(Some(&rt(RtState::Unknown, 0, None)), &[])["ok"].is_null());
        assert_eq!(realtime_json(Some(&on()), &[scene("src1", on())])["ok"], true);

        let two = [
            scene("src1", rt(RtState::Off, 1, Some(9000))),
            scene("src2", on()),
            scene("src3", rt(RtState::Off, 1, Some(4000))),
        ];
        let v = realtime_json(Some(&on()), &two);
        assert_eq!((&v["ok"], &v["off"], &v["threads"]), (&json!(false), &json!(2), &json!(4)));
        assert_eq!(v["next_attempt_ms"], 4000, "the soonest: {v}");
        let ids: Vec<&Value> = v["scenes"].as_array().unwrap().iter().map(|s| &s["id"]).collect();
        assert_eq!(ids, ["src1", "src3"]);
        let why = v["reason"].as_str().unwrap();
        assert!(why.contains("the sound of 2 scenes (src1, src3)"), "{why}");
        assert!(!why.contains("the player's"), "its own threads are real-time: {why}");

        let v = realtime_json(Some(&rt(RtState::Off, 1, None)), &two[..1]);
        let why = v["reason"].as_str().unwrap();
        assert!(why.contains("1 of the player's 1") && why.contains("1 scene (src1)"), "{why}");
    }

    #[test]
    fn hwdec_cases() {
        assert_eq!(hwdec_json(true, Some("cuda"))["ok"], true);
        assert_eq!(hwdec_json(true, None)["ok"], false);
        assert!(hwdec_json(false, None)["ok"].is_null());
    }

    #[test]
    fn automute_cases() {
        assert_eq!(automute_json(true, true)["ok"], true);
        let off = automute_json(false, true);
        assert_eq!(off["ok"], false);
        assert!(off["reason"].as_str().unwrap().contains("LIASCAPE_PLAYER_AUTOMUTE=0"), "{off}");
        let down = automute_json(true, false);
        assert_eq!(down["ok"], false);
        assert!(down["reason"].as_str().unwrap().contains("audio bus"), "{down}");
    }

    fn info(state: BusState, generation: u64, reason: Option<&str>) -> BusInfo {
        BusInfo {
            state,
            device: "pipewire/liascape-player-bus".into(),
            latency_ms: 0.0,
            latency_samples: 0,
            quantum_ms: 0.0,
            target: None,
            default_sink: None,
            playback_node: None,
            sink_node: None,
            retargets: 0,
            connecting: state == BusState::Down,
            generation,
            requested: None,
            overridden: false,
            reason: reason.map(Into::into),
        }
    }

    #[test]
    fn bus_cases() {
        assert_eq!(bus_json(None, Some(&info(BusState::Up, 1, None)))["ok"], true);
        assert_eq!(bus_json(None, Some(&info(BusState::Retargeting, 1, None)))["ok"], true);
        // first connect still running: unknown, not down
        assert!(bus_json(None, Some(&info(BusState::Down, 0, Some(CONNECTING_REASON))))["ok"].is_null());
        // a failed attempt / a lost session: down, with the reason
        let failed = bus_json(None, Some(&info(BusState::Down, 0, Some("no session manager"))));
        assert_eq!(failed["ok"], false);
        assert_eq!(failed["state"], "down");
        assert!(failed["reason"].as_str().unwrap().contains("no session manager"), "{failed}");
        assert!(failed["reason"].as_str().unwrap().contains("default device"), "{failed}");
        assert_eq!(bus_json(None, Some(&info(BusState::Down, 2, Some(CONNECTING_REASON))))["ok"], false);
        // no bus at all
        let off = bus_json(Some("--ao null"), None);
        assert_eq!(off["ok"], false);
        assert_eq!(off["state"], "off");
        assert!(off["reason"].as_str().unwrap().contains("--ao null"), "{off}");
        assert!(bus_json(None, None)["ok"].is_null());
    }

    #[test]
    fn scenes_cases() {
        assert_eq!(scenes_json(Ok(()))["ok"], true);
        assert_eq!(scenes_json(Err("x".into()))["reason"], "x");
    }
}
