//! `workers`: one entry per scene source — its `liascape-scene-worker` and the
//! frame transport (`SceneSource::worker_info`): `{id, path, pid, state (not_spawned |
//! starting | running | restarting N | broken | stopped), restarts_60s, total_restarts,
//! sync (fence|fdpoll), fourcc, modifier, size (export), native, max_size (the demand),
//! fps_target, fps_actual (frames latched in the last second), paused, stepped, ready,
//! scene_time, latched_t, latched, stale_reuses, queued, ticks_sent, frames_received,
//! resizes, buffer_sets, spawns, rings, imports_pending, imports_dropped, import_loop_ms (the
//! longest the loop spent on one slot's dmabuf import), audio {…, realtime (the sound thread's real-time
//! state as the worker's watcher reports it: {state on|off|unknown, threads, off, attempts, off_for_ms,
//! next_attempt_ms, reason}; null until the sound streams to PipeWire)}, last_error}` + `reaping` (stopped workers
//! not reaped yet) + `images_freeing` (EGLImages of dropped imports not destroyed yet) +
//! `images_importing` (dmabuf imports on `lia-egl-import` not made yet).
//! `fps_target` is the effective rate (min(demand, the GPU budget's cap)),
//! plus `fps_demand`, `gpu_ms_p50`/`gpu_ms_p95` (the worker's GL_TIME_ELAPSED over 2 s),
//! `throttle {cap, demand, since_ms}` (null = unthrottled) and `vram_stopped {used_mib,
//! limit_mib}` (the per-scene VRAM guard stopped it). `args: {"log_tail": true}` adds
//! each entry's `log_tail` — the worker's last 50 output lines (stderr + `log` messages, across
//! restarts, kept after a fatal stop), what a crash record carries, for a scene that didn't crash.
//! `spare`: the spare worker (`worker::spare`), apart from `workers` (which lists scene sources
//! only): `{state: spare | none, pid, hello (its context is up), age_ms, why (none: off, scenes
//! not in use, no scene in the rotation, low VRAM, …), enabled, in_use, rotation_scenes (a rotation
//! holds a scene: true | false, null = no rotation), failures, retry_in_ms, spawned, adopted,
//! replaced, failed, reaped}` (+ `log_tail` with the arg).
//! `prewarm`: the hidden builds ahead of a scene's first apply (`worker::prewarm`): `{state:
//! running | idle, path, pid, age_ms, why (idle: nothing to warm, settling, waiting for loads
//! and transitions, low VRAM, the player is paused, scenes can't play), queued (paths), started,
//! built, warm, failed, stopped}`.

use serde_json::{Value, json};

use crate::graph::ApiError;
use crate::runtime::Runtime;

pub fn workers(rt: &mut Runtime, args: &Value) -> Result<Value, ApiError> {
    let mut workers = rt.host.workers_info();
    if args.get("log_tail").and_then(Value::as_bool) == Some(true) {
        for w in &mut workers {
            let tail = w["id"]
                .as_str()
                .and_then(|id| rt.host.scene(id))
                .map(crate::sources::scene::SceneSource::log_tail)
                .unwrap_or_default();
            w["log_tail"] = json!(tail);
        }
    }
    let log_tail = args.get("log_tail").and_then(Value::as_bool) == Some(true);
    Ok(json!({
        "workers": workers,
        "spare": rt.host.spare_info(log_tail),
        "prewarm": rt.host.prewarm_info(),
        "reaping": crate::worker::reap::pending(),
        // Imported frames' EGLImages queued for the `lia-egl-free` thread.
        "images_freeing": crate::gfx::dmabuf::images_pending_free(),
        // Frame imports on the `lia-egl-import` thread whose EGLImage isn't made yet.
        "images_importing": crate::gfx::dmabuf::imports_in_flight(),
    }))
}
