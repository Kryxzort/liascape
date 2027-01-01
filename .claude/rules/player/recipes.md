---
paths:
  - "src/player/src/recipes/**"
  - "src/player/tests/transition.rs"
  - "src/player/tests/program.rs"
  - "transitions/**"
---

# liascape-player: the transition recipe and programs

The loop, outputs and command API are in [runtime-api.md](runtime-api.md); crate-wide rules in [core.md](core.md);
scene specifics in [scenes.md](scenes.md); the backend's rotation contract in
[player-adapter.md](../backend/player-adapter.md) § Rotation. Walkthroughs: `docs/player/modules/transitions.md`,
`docs/player/modules/programs.md`.

## Transition recipe (`recipes/transition.rs`)
- Keep the recipe kind-agnostic: it issues only graph `create`/`set`/`destroy` and `Animator` calls — no
  rendering, no source access, no per-kind branches beyond `is_still`/`never_ends`/`b_has_audio`.
- `start` creates B first (a bad request changes nothing), then resolves overlapping transitions:
  pre-Running → abort (A's loop restored without a rewind); Running → commit; Handoff → left to settle.
  Only then capture A.
- With no A on any requested output, run the request as a cut (`effect_id: null`); an A on any one output
  keeps the effect, and a restored one that shows before B is ready brings it back (`adopt_a`, unit
  `an_a_that_shows_while_b_loads_gets_the_effect`). Guards: `effect_from_nothing_is_a_cut`, `effect_stays_with_any_a_and_superseding_from_nothing_stays_a_cut`.
- A cut ramps out (and swaps at t0 + 30 ms) only an A that `onset::audible` says can be heard; an ended, paused,
  soundless or −96 dB A gets its anticlick set and B shows at t0 (`a_audible`). An A whose audio isn't
  known yet counts as audible. Guards: `cut_from_a_soundless_a_swaps_at_once` (unit and `tests/transition.rs`).
- Never run a gain animation shorter than 30 ms, whatever `duration_ms`. Guard: `tests/transition.rs::zero_duration_gains_still_ramp_30ms`.
- Hold B's onset ramp until its `AudioFlowing` (≤ `ONSET_TIMEOUT`), started at the confirmation instant,
  never backdated; route every call site through `schedule_onset`. `b_has_audio` skips the wait for
  color/image/snapshot or a muted B, and a user pause too (the pause gate holds B silent). A cut's B is never held.
- Write `settle_until` with `.max()` downstream of a scheduled onset, never plain assignment, so a later
  recompute can't shorten a still-ramping onset (`commit_unseen` drops a pending onset instead).
- `begin_running` force-starts another transition's pending onset on its A's, never `start` (a committed frozen B
  is the new A before its audio flows). Guard: `frozen_commit_holds_b_silent_until_audio_flows`.
- Pause a held A at `t0 + ANTICLICK + AUDIO_SETTLE_TAIL`, not `t0 + ANTICLICK`: mpv's gain lags the graph.
- Record gains for restore with `Animator::live_target_of` (`core.md` § Clocks and animation).
- Set the layout a request brings (`spans`, `fit`) only through `Transitions::lay_out`, in the frame B starts to show,
  and keep A's place in `Transitions::framings` until the effect ends: a direct `set` beside a switch changes both
  sides. Read a source's place on an output with `Graph::framing`, never the output's `span` or the layer's `fit`.
  A part belongs to the picture it was said for and the newest word on an output holds: hand `outputs.span` to
  `Transitions::respan` first, and drop what an older switch still had to set or put back (`Transitions::outdate`).
  Guards: units `a_newer_switchs_parts_outlast_an_older_one_that_starts_later`,
  `parts_said_while_a_switch_waits_are_its_pictures`, `parts_said_for_an_absent_output_outlast_a_cancel`,
  `an_output_back_mid_effect_keeps_the_old_pictures_place`; `tests/api.rs` `a_transition_brings_its_layout`, `a_failed_transition_keeps_the_layout`,
  `an_interrupted_transitions_layout_is_the_next_ones_old_one`, `an_aligned_transitions_layout_waits_for_its_start`,
  `a_transitions_layout_reaches_outputs_that_come_and_go`, `each_side_of_a_relayout_has_its_own_size_and_pointer`,
  `tests/supervise.rs::a_crash_mid_switch_restores_a_picture_with_its_own_layout`.
- Ignore B's `Rejected` events; only `Error` fails B. Ignore A's errors (its texture holds its last frame).
- `align: end`: aim at the raw end minimum over A's last `END_WINDOW` frames, never all of them (a fresh start's
  first samples read early; guard `align_end_follows_a_picture_clock_that_settles_after_start`), with no half-frame
  centring; rescale it on a speed change rather than
  restart from a stale `time_pos`; `follow_a_end` compresses the remaining effect when A's end moves earlier
  (≥ `COMPRESS_FLOOR` left, never stretched). A lead A that `never_ends` → start now. An A that never reaches
  its end falls back after its remaining time + `ALIGN_SLACK`. The estimate and the fallback count a late
  loop-off's further passes (`extra_passes`, `media_left`; `docs/player/modules/transitions.md` § Align). Guards:
  `align_end_counts_the_one_more_pass_of_a_late_loop_off`, `align_end_counts_every_pass_of_a_late_loop_off`,
  `align_end_takes_no_sample_from_a_counted_passes_early_zero`,
  `tests/api.rs::align_end_hands_off_as_a_last_frame_ends`, `align_end_speed_up_mid_effect_hands_off_at_a_end`,
  `align_end_tracks_a_speed_dragged_continuously`, `align_end_compression_keeps_the_hold_and_never_stretches`,
  `anim::compress_to_keeps_value_and_shape`.
- `align: end` on a shared looping A: a speed change drops the chosen boundary (`target_end`) and the `time_pos` drop it
  was counted from; choose again from the rescaled estimate, then from the next drop. The fallback
  waits for the boundary chosen (+ `ALIGN_SLACK`), which can be a pass later than the wait began in. Once the effect
  runs, `target_end` is the boundary it ends on and a speed change rescales it for `follow_a_end`; never follow the
  estimate of the pass now playing. Guards:
  `align_end_on_a_shared_loop_follows_a_speed_change`, `align_end_on_a_shared_loop_follows_a_speed_change_mid_effect`,
  `tests/transition.rs` `shared_a_align_end_boundary_follows_a_speed_change`,
  `shared_a_align_end_effect_follows_a_speed_up`.
- reveal/frozen snapshot only an A whose picture can still change: a still (by kind) or an ended A is held
  as itself. A video is never a still, even with no known duration.
- Never pause, ramp, loop-change or destroy an A shown by a layer outside the request (shared A).
- Process the graveyard at the top of `tick` so a source's final −96 dB reaches it before its node goes; a
  transition can't enter Running while a grave on its outputs is pending (≤ 2 streams per output).
- A B with observed `loading` true waits up to `LOADING_READY_TIMEOUT` instead of `READY_TIMEOUT`; keep it
  under the backend's own 60 s switch wait. Guard: `loading_b_is_waited_for_past_the_ready_timeout`.
- Stamp transition events with the pause-excised player clock (`Runtime::now`), not `t_mono_ms`.

## Transition catalogue (`transitions/`, shared with the UI's previews)
- `glsl/<id>.glsl` bodies + `manifest.json`, generated by `scripts/generate_transitions.py`; credit new effects in `UPSTREAM.md`.

## Programs (`recipes/program/`)
- A program is a graph node `prog:<name>` that only issues `transition` requests through
  `Transitions::start` (or `transition_parked`); never add a second switch path, never render, never touch
  a source. Rotation semantics follow the contract in [player-adapter.md](../backend/player-adapter.md) § Rotation.
- Program create/destroy never moves `picture_rev`/`demand_rev`.
- Stash the transition outbox (`Runtime::stash_tr_events`) in the `transition`/`cancel` verbs and output
  removal instead of dropping it: programs read those events on the next tick.
- Commit a step at its `transition.started` (a `handoff` commits one whose `started` was missed); plan a
  step, never pre-fetch.
- Drive play time and countdown from `Runtime::rotation_now` (every pause excised, a still-frame effect's
  too; play time wall-rate, countdown scaled by the current source's `speed`); no rule starts a switch
  under a hold (user pause, VRAM, cover), but the low-VRAM hold's own `switch` mode (`Programs::vram_next`).
  Guards: `tests/program.rs::cover_hold_freezes_a_program`, `live_max_edit_while_paused_waits_for_the_resume`.
- Arm an `on_end` switch only after the current effect's handoff and never while parked: a request during a
  Running effect would commit it early.
- Failures never spin: back off on `BACKOFF_MS`, mark the path failed, move on; when every item failed,
  retry at the ladder's pace. A restored item given up without a picture is such a failure (`on_source_given_up`), and
  the old wallpaper that comes back in its place (`Prog::stand_in`) is no other client's switch. Guard:
  `tests/supervise.rs::a_playlist_goes_on_after_its_first_item_is_lost_in_a_crash`. A failed armed switch never cuts
  the video it waited on short: the next item is armed for that end. Guard: unit `a_failed_armed_switch_waits_for_the_videos_end`.
- Neither the ladder nor a broken item's move-on cuts off another client's switch on its way to any of the program's
  outputs, and a broken item's move-on waits for the program's own `align: now` switch (what the user asked for, or a
  rule) too: it goes on only once that fails or is cancelled. Guards: the unit
  `a_break_leaves_the_switch_on_its_way_alone`,
  `tests/supervise.rs::a_dead_playlist_item_leaves_a_slow_switch_alone`,
  `tests/program.rs::a_break_waits_for_a_switch_of_another_output`, `a_held_break_leaves_the_users_own_switch_alone`.
- A restored program is on its item with a stand-in shown (`ProgramSnap::stand_in`) or with the item standing by behind
  another client's restored B; only that B's picture idles it. Guards: `tests/supervise.rs`
  `a_restart_while_the_old_wallpaper_stands_in_keeps_the_playlist`,
  `a_crash_while_another_clients_switch_loads_keeps_the_playlist`.
- Parked under `while_parked: rotate`, switch no sooner than `PARKED_MIN_PLAY_MS` after the last commit; only the
  parked wallpaper's own program does, every other one holds, All's too beside another group's single wallpaper. Guards:
  `tests/program.rs::parked_with_two_programs_only_the_parked_owner_rotates`,
  `tests/supervise.rs::a_playlist_leaves_the_other_screens_wallpaper_alone`. Restored with none of its outputs there, it
  holds started and rejoins, never idle. Guard: `a_playlist_missing_at_a_restart_goes_on_when_its_screen_is_back`.
- A program whose output set is empty (`SetState::Empty`: no output in use in it) holds both clocks and every rule,
  the failure ladder and a broken item's move-on too; never let it start a switch onto no output. Guards:
  `tests/program.rs::a_program_whose_set_empties_holds_and_rejoins`, `an_empty_set_holds_the_failure_ladder`,
  `a_program_on_an_output_out_of_use_holds_and_rejoins`.
- An output joining a group no peer shows (hotplug, regroup, back in use) gets the group's program's current item back
  through `Programs::rejoin` (a cut, the countdown kept), never a new pick; a program with a switch on its way does it
  once that settles (`Runtime::retry_rejoins`). Guards: `tests/program.rs::hotplug_into_a_group_without_a_peer_rejoins_its_program`,
  `reenabling_a_peerless_output_rejoins_its_program`, `an_output_back_before_a_pending_switch_settles_rejoins`.
- `keep` stops every rotation rule and keeps a video looping; user verbs still switch; lifting it resets
  play time and countdown. Guards: `tests/program.rs::keep_holds_the_current_item_and_loops_it`,
  `keep_stops_the_timer_and_resets_it_when_lifted`.
- A live edit never resets play time; an edit to only items' `props`/`skip` never reorders.
- A resume point is one program's of one key (`ResumeStore`): never keep one per key alone, two screens on one playlist
  would overwrite each other's. Guards: `resume.rs::each_program_keeps_its_own_point_of_a_key`,
  `tests/program.rs::rekey_keeps_every_programs_own_point`.
- A point is put only while what plays is the program's key's (`playing_key`, kept in `program.json`): a `set` of `key` is
  another playlist, with no point of its own until an item of it starts; the same list under a new name is
  `program.rekey {id, key}`. Guards: `tests/program.rs::a_playlist_loaded_over_the_playing_one_keeps_both_points`,
  `a_playlist_saved_while_it_plays_takes_the_place_along`, `a_restored_rotation_keeps_its_place`.
- `program.rekey` renames: it changes a playing program's key without `configure`'s key change (no point put, no new
  start), and a repeated `seq` changes nothing. The points and each program's key count the moves apart (`moved_seq`,
  `key_seq`): a crash can leave a rename in only one of their files. Guards: `tests/program.rs` `rekey_*`,
  `tests/supervise.rs::rekey_survives_a_crash_after_its_write`, `::rekey_recovers_from_any_mix_of_the_state_files`.
- Save a program in the snapshot as current on the item the same snapshot shows on its outputs (`Prog::snap`): a switch
  on its way is saved there as its B, and a program saved on another item comes back idle. Never ask that item to be
  in the program's items still: one removed while it loads or plays plays on, after a restore too. Guards:
  `tests/supervise.rs` `a_crash_while_a_timer_switch_loads_keeps_the_rotation`,
  `a_crash_while_a_next_loads_keeps_a_screens_shuffle`,
  `a_crash_after_the_loading_item_is_removed_keeps_the_rotation`.
- Write `program.json` only when a definition changed (`def_dirty`), never on the 2 s snapshot refresh.
  A crash restart restores exactly; only `--session-start` applies `start_mode`.
  Guard: `tests/program.rs::resume_retimes_a_countdown_saved_under_other_settings`.
