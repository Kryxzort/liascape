---
paths:
  - "src/player/src/snapshot.rs"
  - "src/player/src/outbox.rs"
  - "src/player/src/supervise.rs"
  - "src/player/src/mem.rs"
  - "src/player/src/main.rs"
  - "src/player/src/runtime.rs"
  - "src/player/src/sources/reaper.rs"
  - "src/player/src/probe/snapshot.rs"
  - "src/player/src/probe/memory.rs"
  - "src/player/tests/supervise.rs"
---

# liascape-player: snapshot, outbox, supervisor, memory

How they work: `docs/player/modules/persistence.md` (memory: `docs/player/modules/runtime.md`). The backend's side of a
restart: `.claude/rules/backend/player-adapter.md`.

## Snapshot (`src/player/src/snapshot.rs`)
- The player is the one authority for `player.paused`; it is restored from the snapshot and the backend never
  re-asserts it.
- Never save effects, `snapshot`-kind sources, graves, held A's or any transition scaffolding. Save an in-flight
  transition as its target B — except an `align: end` one before Running, saved as A. Guard unit
  `aligned_pending_transition_is_saved_as_a`.
- Save an animating value at `Animator::live_target_of` while live, else the value itself.
- Queue the final snapshot on `quit`/SIGTERM/`loop.failed` before `stop_all` empties the graph, then freeze.
- Write via temp + `fsync` + rename + dir `fsync` on `lia-snapshot` only; never on the loop. A switch's reply never
  waits for it — the adapter reconciles after a restart.
- `--restore` never crash-loops on a bad file: corrupt/unknown version/dangling ref → `snapshot.invalid`, file moved
  aside, start empty. Restore the exact saved position (no elapsed-time compensation).
- A restored playing video starts at `gain.anticlick` −96 with a not-yet-started ramp (corr `restore-fade`)
  re-added at `source.ready` — invariant #8. Restored ids are fresh; never assume saved ids survive.
- A restore takes the user's mute from the backend's `user_mute.state` (`snapshot::user_mute`), for the sources and every
  program's `defaults`: never wait for the backend to correct it. Every test that starts a player sets `XDG_CONFIG_HOME`.
  Guards: `src/player/tests/api.rs` `a_mute_while_the_player_is_away_is_never_heard`, `src/player/tests/program.rs`
  `a_mute_saved_while_away_reaches_every_rotation`.
- Put restored content on its layer only once the source has a picture (`Runtime::show_when_ready` /
  `show_pending`: a texture — its first frame or a restarting scene's preview), never at once; a scene restored
  `broken` shows its preview at once. Count a waiting layer as showing its source (`cur:`, `srcs:`,
  `state.outputs[].pending`, the snapshot). A layer that still shows a picture when it starts to wait (a regroup) keeps
  it until the wait ends (`pending_behind`), then retires it; a wait never ends for that picture alone. A `transition` (`Runtime::start_switch`; an `align: end` one keeps a
  waiting video as its A; a refused one changes nothing, its timeout still counted from the start), a `content` set,
  `stop` or the output going ends the wait and retires a source no layer waits for. A scene broken during the wait
  shows its broken display; another failure with no picture, or the timeout (paused by a hold), retires it. Guards:
  `src/player/tests/api.rs` `restore_waits_for_ready_no_seam`, `restore_pending_is_cancelled_by_a_switch`,
  `restore_broken_scene_shows_its_preview`, `restore_pending_dropped_on_error`, `restore_pending_times_out`,
  `restore_pending_outlives_a_refused_switch`, `restore_preview_shows_while_the_worker_restarts`,
  `src/player/tests/supervise.rs` `restore_wait_survives_a_low_vram_hold`.
- Park at most one wallpaper at a restore; every other missing output's stays data in `output_props` (`shown`), and one that
  kept its own never gets another group's parked one. Guards: `src/player/tests/supervise.rs`
  `two_screens_missing_at_a_restart_each_get_their_own_back`, `a_restart_while_both_screens_are_gone_keeps_both_wallpapers`,
  `two_screens_missing_at_a_restart_and_back_at_the_next_each_have_their_own`,
  `a_snapshot_without_a_kept_wallpaper_still_restores`.
- Never check on the runtime thread whether a kept wallpaper's file is there (a stalled disk would hold every screen):
  restore it, and when its wait fails, the only output in use takes the parked one (`Runtime::show_pending`), never in a
  started program's or a switch's place. Guards: `src/player/tests/supervise.rs`
  `a_lone_screen_whose_file_is_gone_shows_the_parked_wallpaper_or_its_playlists_next`,
  `a_wallpaper_kept_for_a_screen_needs_the_same_monitor`.
- `--switch-follows` skips only the opening of a restored source (`Runtime::skipped`): keep its node, wait and program, so
  everything else restores as ever. Never retire it before the switch's picture is on its layers, and never leave a layer
  empty with one standing by: whatever ends the switch opens it at once, and `switch_wait` after the restore it opens beside a
  switch still loading, as its A. That deadline is the only one, and no switch moves it. Save it as the output's `standby`
  beside the switch's B. A screen that joins the wait or the switch joins its `conns` (`show_when_ready`, `join_skipped`).
  Guards: `src/player/tests/supervise.rs` `a_start_for_a_switch_skips_only_the_wallpaper_it_replaces`,
  `a_failed_switch_brings_the_skipped_wallpaper_back`, `a_timed_out_switch_brings_the_skipped_wallpaper_back`,
  `a_cancelled_switch_brings_the_skipped_wallpaper_back`, `a_switch_cancelled_mid_effect_brings_the_skipped_wallpaper_back`,
  `a_replaced_switch_leaves_the_skipped_wallpapers_time_alone`, `a_slow_switch_shows_the_skipped_wallpaper_meanwhile`,
  `a_fast_switch_never_opens_the_skipped_wallpaper`, `a_dead_skipped_wallpaper_leaves_a_slow_switch_alone`,
  `a_switch_of_some_screens_brings_the_skipped_wallpaper_back_on_the_others`, `a_refused_switch_opens_the_skipped_wallpaper`,
  `a_skipped_wallpaper_opens_when_no_switch_comes`, `a_skipped_wallpaper_stands_in_for_a_playlists_broken_item`,
  `a_resumed_play_opens_the_skipped_wallpaper_where_it_was`, `a_skipped_playlist_keeps_its_resume_point`,
  `a_crash_while_the_switch_loads_keeps_the_skipped_wallpaper`,
  `a_screen_that_joins_during_the_wait_gets_the_skipped_wallpaper_too`,
  `a_screen_plugged_in_during_the_wait_gets_the_skipped_wallpaper_too`.
- After a crash B's layout is the one set, the standby's is in `Skipped::places`: swap them (`lay_standby`) wherever the one
  gives way to the other, and capture both (`standby_snap`). Guards: `tests/supervise.rs`
  `a_crash_brings_the_old_wallpaper_back_in_its_own_place`, `a_crash_shows_the_old_wallpaper_beside_a_slow_one`.
- One restored wallpaper can show on one screen and stand by on another: register it as skipped (already opened) for the
  screens that wait, and add to its `conns`, never replace them. Guards: `tests/supervise.rs`
  `a_crash_shows_the_old_wallpaper_on_the_one_screen_that_waits`,
  `a_start_for_a_switch_keeps_what_stands_by_on_another_screen`.
- A test that says a source was never opened needs `--log-level debug` (`source.open`) and another source's opening in the
  same log (`never_opened`): an empty log proves nothing.
- Slow every write deterministically in a test with `LIASCAPE_PLAYER_TEST_SNAPSHOT_WRITE_MS`.

## Outbox (`src/player/src/outbox.rs`)
- Append a fact the backend must store even when not listening with `outbox::with_seq(kind, &mut fields)` at the
  point it is logged; it adds `outbox_seq` to the live event (a no-op without `outbox::install`, in harnesses).
- Every backend handler of an outbox kind must be idempotent: a fact can arrive live and again from the drain.
- `seq` stays monotonic across restarts and is written first in each line so reads skip without parsing; a failed
  append uses no seq.
- Never `fsync` an append; compaction runs on `lia-snapshot` and never `fsync`s under the outbox lock (the loop may
  append meanwhile). The file is bounded (`OUTBOX_MAX` unacked); a read past dropped entries reports `dropped_before`.
- Guards: unit tests in `outbox.rs`; `src/player/tests/api.rs` `outbox_persists_across_restart_and_acks`,
  `outbox_is_bounded`, `live_events_carry_outbox_seq`.

## Supervisor (`src/player/src/supervise.rs`)
- `serve` without `--no-supervise` fork+execs `/proc/self/exe serve --supervised …` before any thread, GL context or
  PipeWire connection exists; the supervisor never binds the socket, takes the lock or touches EGL/PipeWire, and logs
  with `log::append_detached` (one `O_APPEND` write, never rotates). `--session-start` and `--switch-follows` go to the first
  child only (`split_first_only`).
- The child sets `PR_SET_PDEATHSIG(SIGTERM)` then re-checks `getppid()`. Guard
  `src/player/tests/supervise.rs` `supervisor_sigkill_reaps_child_fast`.
- Keep the two startup failures apart: `ServeError::Startup` (exit 1: lock held, bad socket/state dir) is never
  retried; `ServeError::NoCompositor` (`EXIT_NO_COMPOSITOR`) retries with doubling backoff up to
  `COMPOSITOR_WAIT_BUDGET`, never against the crash budget. Guard `gives_up_without_compositor_after_backoff`.
- Exit 0/1/2 end supervision; a signal, panic (101), `EXIT_RUNTIME` or any other code restarts at once with
  `--restore`. 5 restarts per 60 s, the 6th gives up (`EXIT_GAVE_UP`); from the 4th restart in the window start
  without `--restore`.
- The restarted child logs `supervisor.restart` first and repeats it in `hello.restart` — a reconnecting client
  can't see events from before it subscribed.
- SIGTERM/SIGINT are forwarded; after `STOP_WAIT` the child is SIGKILLed. During the no-compositor backoff a signal
  exits at once (`sleep_unless_stopped`). Guard `sigterm_during_compositor_backoff_exits_at_once`.
- `make_sent_faults_fatal` (first thing in `serve`) re-raises a sent SIGSEGV/SIGBUS; Rust's handler alone survives a
  `kill -SEGV`.
- `src/player/tests/api.rs` runs `--no-supervise`. Knobs: `LIASCAPE_PLAYER_TEST_CRASH=startup`,
  `LIASCAPE_PLAYER_TEST_COMPOSITOR_WAIT_MS`.

## Memory (`src/player/src/mem.rs`)
- `mem::apply_policy` is the first line of `runtime::serve`, before any mpv core exists: fixed
  `M_MMAP_THRESHOLD` (`mem::MMAP_THRESHOLD`) so freed mpv frame pools don't stay in glibc arenas. A caller's own
  `MALLOC_MMAP_THRESHOLD_` / `GLIBC_TUNABLES` value wins; `LIASCAPE_PLAYER_MALLOC=glibc` skips the policy (A/B).
- `malloc_trim(0)` runs on the `lia-mpv-reaper` thread after each batch (`mem::trim_after_reap`), never on the loop
  and never once `reaper::shutdown` started. Never add an arena cap (`docs/decisions.md` § "Fix glibc's mmap
  threshold at 128 KiB and trim after each reaper batch").
- Read RSS growth with the `memory` probe: live bytes flat + `free_bytes` growing = retention, live growing = a leak.
  Guard `src/player/tests/api.rs` `t20b_switch_loop_rss_stays_flat`.
