---
paths:
  - "src/player/src/sources/**"
  - "src/player/src/mpv/**"
  - "src/player/src/onset.rs"
  - "src/player/tests/sources.rs"
---

# liascape-player: sources (mpv, colour, snapshot), `SourceHost`, render worker

Crate-wide rules (units, graph, never fork) are in `.claude/rules/player/core.md`; the audio bus in
`.claude/rules/player/audio-bus.md`; scene sources in `.claude/rules/player/scenes.md`. Walkthrough and measurements:
`docs/player/modules/sources.md`.

## The Source contract (`src/player/src/sources/mod.rs`)
- `update` never blocks and returns whether the texture changed. `texture()` keeps the last good frame forever — a
  stalled, reloading or ended source shows its last frame, never black.
- `apply` validates with `graph::props::validate_value` (same codes and order as `Graph::set`). A string with an
  interior NUL is `out_of_range`, never stripped; a live `kind` change is `unsupported`. Every writable prop,
  `path` included, applies live.
- `read` serves cached/observed values only — never a synchronous mpv call. An applied value reads back at once and
  reverts if mpv later rejects it.
- `SourceEvent::Error` = the source is broken; `Rejected{prop, reason}` = one write refused and reverted, the source
  plays on.
- Render only through the context the source was opened on (`GlKeepAlive::is_for`); a foreign `Gfx` gets no render
  and one `Error` (libmpv through a foreign context is UB). `update`/`open` take a `make_current` guard. Guard
  `src/player/tests/sources.rs` `update_with_foreign_context_is_refused`.
- A source texture holds the image's top row at texture row 0; render mpv with `MPV_RENDER_PARAM_FLIP_Y = 0` and
  never flip in a source (composition flips once). Guard `source_texture_holds_image_top_at_t0`.

## mpv core options (`src/player/src/sources/mpv.rs`)
- Keep `keep-open=yes` with `keep-open-pause=no` (else `pause` flips at EOF and a seek back stays frozen), `idle=yes`,
  `volume=100`, `volume-gain-min=-96`, `keepaspect=no`, `opengl-pbo=no`, `config=no`.
- Keep `audio-stream-silence=yes` with `ao=pipewire` (`StreamSilence` in `sources::mpv`): the AO's stream runs from
  its open on and through pauses and seeks, so its link to the bus is ready before the sound starts. A stream
  (re)started at an un-pause or a seek runs before its link is (`docs/player/modules/audio-bus.md` § Async streams and
  latency) and loses those cycles' sound. Stop it (reopen the AO without it) only once a pause has lasted
  `STREAM_SILENCE_HOLD`: a pause saves power. Hold an un-pause or a source created playing paused in mpv until
  `bus::stream_linked` says its stream's link is active (`LINK_WAIT` at most); keep the token at the end of mpv's
  `title`, which the bus reads from the stream's `media.name`. Guards: `src/player/tests/api.rs`
  `a_sound_is_heard_from_its_first_sample_at_every_start_and_seek`,
  `a_sound_is_heard_from_its_first_sample_after_a_long_pause`, `a_long_pause_stops_the_silent_stream`.
- Keep `dither=ordered`: the default blue-noise dither builds its matrix on the CPU in every new render context.
- Keep `video-timing-offset=0`: vo_libmpv hands a frame over when the VO queues it (by default 50 ms before its
  target time) and the render worker draws it at once, a whole frame ahead of its sound. Guard
  `src/player/tests/api.rs` `a_videos_sound_leaves_the_sink_when_its_picture_is_presented`.
- Keep `gpu-hwdec-interop=no` on the core; only a render-worker attach sets an interop (below).
- Keep `SCRIPT_TRIMS` (no built-in Lua scripts or bindings) and `CLIPBOARD_OFF` (`clipboard-backends=` empty), both
  best-effort via `set_optional` so an older libmpv still opens. With a clipboard, mpv opens its own X/Wayland
  connection per core, and a dropped X server `exit(1)`s the player from Xlib's default handler. Guards
  `builtin_scripts_are_not_loaded`, `no_clipboard_backend_per_core`, `src/player/tests/api.rs`
  `losing_the_x_server_never_kills_the_player`, unit `unknown_trim_option_never_breaks_a_core`.
- Apply every writable prop not in `opts` at its schema default at open, so `read` and mpv agree from the start.
  Guard `defaults_applied_at_open_match_mpv`.
- Error codes at open: wrong type `bad_type`; bad value or one mpv rejects `out_of_range`; unknown mpv option
  `unsupported`; `io` only for real setup failures. A missing file is `Ok` from `open`, then `Error` naming the path.

## Async core calls
- After `open`, every `apply` uses `mpv_set_property_async` / `mpv_command_async`: a synchronous call from the
  render thread waits on vo_libmpv (tens of ms). `mpv_get_string`/`mpv_get_f64` are for tests and probes only.
  Guard `apply_never_blocks_the_render_thread`.
- A failed reply becomes `Rejected` and reverts `props` only if no newer apply of that prop is in flight.
- Coalesce gains: at most one `volume-gain` request in flight, the latest sum sent on its reply — a per-frame ramp
  must not flood mpv's reply queue, and the final value must land.
- In tests, `settle()` (until `requests_in_flight() == 0`) before a raw mpv read.

## Property mapping pitfalls
- `cache: true` → mpv `auto`, never `yes` (that RAM-caches every local file).
- `demuxer_*_mib` fractional values go as exact bytes (mpv rejects `1.5MiB`); 0 = mpv's default.
- `fps_cap` never reaches a still: `want_vf` sends `fps=<n>` only when the current load isn't a still, re-pushed
  when mpv's `current-tracks/video/image` corrects the guess — libavfilter's `fps` never emits an image's single
  frame. Guards `fps_cap_never_stalls_an_image`, `src/player/tests/api.rs` `fps_cap_never_stalls_a_still_any_kind`.
- `mpv_af` always appends `@liascape-tempo:scaletempo2` (unless the chain has `scaletempo*`/`rubberband`) so mpv
  never rebuilds the audio chain when `speed` crosses 1× (a rebuild is an audible hole). `read("af")` keeps the
  graph value. Guard unit `af_always_carries_a_tempo_filter`.
- `no_audio` → `aid no`/`auto` (`auto` re-inits the AO after a no-audio start). Guard
  `start_muted_then_unmute_live`.

## Hardware decoding
- A source rendered on the loop decodes in copy modes only: `mpv_hwdec(v, None)` maps every interop name to its
  `-copy` twin and `auto` to `nvdec-copy,vaapi-copy,auto-copy`. Never let an interop init run on the loop (a CUDA
  context per switch) and never let `auto` reach `vulkan-copy` (a process-wide driver lock without X). Guards unit
  `hwdec_maps_to_copy_modes_only`, `src/player/tests/api.rs` `t20d_hwdec_switch_never_stalls_the_loop`.
- On the render worker, use the interop `render_worker::hwdec_interop_for` picks from `GL_VENDOR` (NVIDIA `cuda`,
  AMD/Intel `vaapi`, else none) — never mpv's `auto` interop, which loads every interop eagerly. Each zero-copy
  decoder is followed by its copy twin. `LIASCAPE_PLAYER_HWDEC_INTEROP=off` restores copy modes.
  Guards `hwdec_maps_to_the_loaded_interop_on_the_worker`, `hwdec_interop_follows_the_gpu_and_the_env`,
  `hardware_decoding_matches_software_in_both_render_modes`.
- Set the interop (`gpu-hwdec-interop`) only for an async attach (`host::wants_hwdec_interop`: not stills, not
  copy/`no`); an attach that falls back to the loop sets `no` again. `vulkan`, `vdpau`, `amf` stay copy.
- Lane 0 dlopens `libcuda.so.1` (soname, then `/run/opengl-driver/lib`) before any interop: libmpv's RUNPATH lacks
  that dir.
- At `speed` > 1 skip only non-reference frames (`vd-lavc-skipframe=nonref`), and only once `FrameSkip`
  (`src/player/src/sources/frame_skip.rs`) sees mpv's VO falling behind; never at ≤ 1×, never `bidir` or
  `framedrop=decoder`; a new load judges afresh (`docs/decisions.md` § Skip only non-reference frames at a fast
  speed, only once mpv falls behind). Guards unit tests in `frame_skip.rs`, `src/player/tests/api.rs`
  `a_fast_speed_the_decoder_cant_sustain_skips_frames_evenly`.

## Load fencing and events
- Only the current load counts: ignore a superseded load's FILE_LOADED, PLAYBACK_RESTART, END_FILE (errors
  included), `eof-reached` and `time-pos`; count `time-pos`/`eof-reached` only after the current load's restart.
  Guards `path_change_before_first_pump_shows_only_new_file`, `stale_load_error_is_not_reported_for_new_path`.
- Keep the current load's `time-pos` from between its FILE_LOADED and first restart and adopt it at that restart:
  mpv never re-sends an unchanged value, so a still at an exact frame would read 0. Guards
  `opened_still_at_an_exact_frame_reports_its_position`, `tests/supervise.rs`
  `loop_off_clip_restored_on_its_last_frame_stays_there`.
- `Ready` = the current load's PLAYBACK_RESTART and a frame rendered after its FILE_LOADED, in either order —
  requiring the frame after the restart can wait forever on a paused clip or image.
- Render a load's first frame before its size is known (`PROVISIONAL_SIZE`, never shown) and again at its size;
  ready only a frame at its own size. mpv sends `dwidth`/`dheight` only after that frame was shown, so waiting
  for the size waits out the VO's 200 ms flip timeout on every load. Guard
  `tests/sources.rs` `first_frame_is_rendered_before_mpvs_flip_timeout`.
- `Ended` comes from `eof-reached` (keep-open sends no END_FILE), once per play-through, never with `loop`, never
  for an image, and only after `Ready` (`ended_held`). Guard `ended_holds_last_frame`.
- A paused source, image or ended clip whose only frame vo_libmpv dropped is re-fetched with a seek after
  `REFETCH_AFTER` (backing off); never a playing source, never stepped mode. Guards
  `dropped_first_frame_of_a_paused_source_or_image_still_readies`, `clip_ended_before_any_render_readies_then_ends`.
- Until `Ready`, render into the staging `back` target; promote it to `front` in the update that pushes `Ready`.
  Swap a resized target only after a successful render. Reset GL state after every mpv render (libmpv leaves its
  own).

## Looping (`src/player/src/sources/passes.rs`, walkthrough `docs/player/modules/looping.md`)
- Play a measured video as its pass list (`PassList`), never with mpv's `loop-file` alone: `loop-file` seeks only
  after the picture is over, a gap of one or two quanta per wrap. Plain stays for stepped mode, stills, images, URLs and
  what ffprobe can't measure. Guards: `src/player/tests/api.rs` `a_looping_videos_sound_has_no_gap_and_stays_in_sync`,
  `src/player/tests/sources.rs` `every_pass_decodes_every_frame`, `the_lists_level_steps_lose_no_frame_and_no_sample`.
- Keep a pass on the picture's grid and `LEAD` before its frames, its length from the tail's packets, never the
  header's duration (a late-starting stream, codec padding: the picture drifts by the difference every wrap).
- Fill sound only when more than a frame of a pass has none (`fills`); never put `FILL_AF` on a pass whose sound
  only misses the grid's rounding. Guard: unit `a_pass_fills_only_a_frame_or_more_of_missing_sound`.
- Map `loop` to `end` at a pass's end (`push_loop`); a loop that goes off live on a file with sound (never a silent
  one: nothing is queued) ends with the pass `QUEUED_AHEAD` later reaches, and the passes after the one shown are
  `extra_passes` (counted down as each shows); a repeated `false` keeps the end it has, muted meanwhile too. Report
  `time_pos`/`duration` per pass, `time_pos` off the same position and end as `extra_passes` (`pos_shown`), and seek
  within the current pass (`passes::at`). Guards: `src/player/tests/sources.rs`
  `a_late_loop_off_plays_one_more_pass_and_says_so`, `a_loop_off_counts_every_pass_its_queued_sound_reaches`,
  `a_repeated_loop_off_keeps_its_end`, `a_repeated_loop_off_keeps_its_end_once_muted`,
  `a_loop_off_on_the_last_frame_reads_that_frames_time`.
- Measure off the loop: alongside `prepare_core` (`passes::prefetch`, waited for ≤ `MEASURE_MAX` and only by a core
  that was made: a stalled file never holds an `OpenPool` worker), and on a `lia-measure` thread at every load, a
  cached file's too (its `open` can hang); at most `MEASURING_MAX` at once (`spawn_measuring`; past it a load plays
  plain); cache what ffprobe answered by the file's version (`passes::version`: inode and change time too), never
  an unanswered or failed probe (the next load asks again) or one whose file was replaced meanwhile (that load plays
  plain). Guards: units `a_replaced_file_is_a_new_version`, `an_unanswered_probe_is_asked_again`,
  `a_file_replaced_while_measured_is_asked_again`, `measurements_in_flight_are_bounded`,
  `sources::host` `a_failed_open_waits_for_no_measurement`.
- A load waits for its measurement ≤ `MEASURE_WAIT` (`passes::measure_within`), then plays plain; a live `path` change
  that waits lets the old file play on until the answer's `loadfile` replaces it, muting it (async
  `file-local-options/mute`) only past `SILENCE_AFTER`; never `stop` it: every millisecond it is quiet before the
  `loadfile` adds to the silence, and a stop that ends before the answer leaves mpv idle, which closes its audio
  output (the new file then waits for a new PipeWire stream). Name
  the file in a list through the measurement's open descriptor (`PassList::bound`), never by path: a file moved over
  it before mpv opens it would play under the old lengths. Guards: `src/player/tests/sources.rs`
  `a_path_change_mutes_the_old_file_and_never_idles`, `src/player/tests/api.rs`
  `a_measured_path_change_sounds_no_worse_than_a_plain_one`,
  `a_stalled_measurement_plays_the_new_file_plain`, `a_file_swapped_after_its_measurement_keeps_its_own_pass_lengths`.
- Above 1× keep a pass list's next head decoded ahead (`vd-queue-*`, `src/player/src/sources/ahead.rs`) in software and
  copy decoding, never zero-copy (its queued frames are decoder surfaces, video memory, and it holds nothing at a wrap).
  Restart a playing decoder for it only at a wrap while nothing is heard (mpv seeks in place). Judge a queue in a test by
  mpv's own `dec/video` threads, never by the options we set. Guards: `src/player/tests/sources.rs`
  `a_fast_loop_never_holds_its_picture_at_a_wrap`, `a_loop_sped_up_live_decodes_ahead_from_its_next_silent_wrap`,
  `a_queue_goes_before_a_decoder_hands_out_its_own_surfaces`,
  `frames_decoded_ahead_never_pass_a_pause_a_seek_or_an_end`, `src/player/tests/api.rs`
  `a_fast_loops_sound_crosses_its_wraps_whole_with_frames_decoded_ahead`, units in `ahead.rs`.
- Read an MP4 without `advanced_editlist` only with one edit and the same tail (`reads_simply`). Guard: unit
  `simple_edits_only_for_a_primed_mp4_with_one_edit_and_the_same_tail`.

## Audio onset (invariant #8, `src/player/src/onset.rs`)
- Un-pausing arms `AudioFlowing`; confirm on the next `audio-pts` change (observe it only while armed) or by
  `confirm_flowing_by_time` (real time, or picture advancing `NO_AUDIO_MEDIA_ADVANCE` with no audio). Fire at once
  for stepped mode, images, `no_audio`, `has_audio == false`. A `path` load or audio re-route re-arms it.
- The source never times out the wait; callers bound it with `onset::ONSET_TIMEOUT`. Guard
  `src/player/tests/api.rs` `audio_less_b_never_times_out_its_onset_any_method_or_align`.
- Use the one predicate `onset::has_audio` everywhere; never copy it. `has_audio` is observed via `aid` (not
  `current-tracks/audio/id`, which never re-notifies for an audio-less file) and ignored while `no_audio` is on.
  Guard `has_audio_reflects_real_track_presence`.

## Wakeup, fence stub, teardown
- Both mpv callbacks only `write(2)` to one nonblocking eventfd; on readability call `poll_events()` and `update()`,
  each draining the fd first.
- The `get_proc_address` given to mpv stubs `glFenceSync` to 0 (mpv otherwise leaks syncs). Never enable
  `opengl-pbo` or pass `ADVANCED_CONTROL` while the stub exists. Guard `fence_sync_stub_is_used`.
- Free the render context with its GL context current and before `mpv_terminate_destroy`; sources hold a
  `GlKeepAlive` for that. If the context can't be made current, stop the core and leak it — never free against the
  wrong context. Guard `source_outlives_gfx_safely`.
- Teardown is two-phase: `begin_teardown` sends an async `stop` (after the last gain push reached mpv, so −96 lands
  first) and moves the source to `dying`; drop it once `teardown_ready` (idle decided from event order) or
  `TEARDOWN_MAX`. Guards `src/player/tests/api.rs` `rapid_create_destroy_never_stalls`,
  `destroy_never_stalls_the_loop`.
- `mpv_terminate_destroy` runs on the `lia-mpv-reaper` thread. A straggler at `reaper::shutdown` is an undestroyed
  core, never a trim. Guards in `src/player/src/sources/reaper.rs`.

## SourceHost (`src/player/src/sources/host.rs`)
- `SourceHost` is the only place a node becomes a live source. Each iteration `sync` must run before `update`, or
  the mirror overwrites a command not yet forwarded.
- Mirror only changed observed values (via `Graph::set_observed_on`); clear a source's mirror memory whenever a
  change is forwarded to it, so a refused `set` is still mirrored back.
- Update only woken sources on a wake (`update_only`); the tick updates all. Run `sync_sources` only when
  `Runtime::sync_due`.
- Async opens: `prepare_core` on the `OpenPool` (≤ `MAX_OPEN_WORKERS` `lia-open` threads), then `open_with_core` on
  the loop from the node's current props. A queued job holds its node weakly (destroyed = skipped); a panicking job
  doesn't kill its worker. Stepped mode and harnesses open synchronously. Guards
  `src/player/tests/api.rs` `i5_open_burst_is_capped_and_none_lost`, unit
  `open_pool_caps_concurrency_in_order_and_loses_none`.
- `ColorSource` accepts and stores every writable prop (an alias `set` must never fail on a colour) and creates its
  texture lazily on the first `update`.
- Use `SnapshotSource` to hold a still picture: pausing mpv doesn't freeze its texture (queued frames still
  present). Guard `snapshot_copies_frame_and_orientation`.
- `set_audio_route` re-routes every mpv source with `audio-device`, then `aid no` + `aid auto` — an
  `audio-device` change alone leaves no AO after the server died.

## Render worker (`src/player/src/sources/render_worker.rs`)
- Real clock only: stepped mode, harnesses and synchronous opens render on the loop
  (`src/player/tests/api.rs` `stepped_is_deterministic`).
- Lanes own render contexts for their whole life; a source never moves lanes. With an interop run `RENDER_LANES`
  lanes so B's attach never runs in front of A's renders; attach to the lane with the fewest live sources.
- The `Exchange` mutex is never held across an mpv call. The worker renders only into textures it owns, fences and
  waits before publishing; the loop adopts a frame only when its fence has signalled, and returns sampled textures
  with a release fence. Guard `render_worker_never_composes_a_torn_frame`.
- Count FILE_LOADED with a weak client (every other event masked) and tag frames with it; Ready uses that tag.
- A pass that skips a slot (its frame still on the GPU) passes again once the frame is out, never waiting for the
  idle backstop: the wake for what it had due was spent. Guard `src/player/tests/api.rs`
  `a_switchs_b_readies_as_soon_as_mpv_has_its_first_frame`.
- `Drop` hands the core and textures to the worker (`Free`); no GL on the loop. Quit order: `finish_teardown`, then
  `render_worker::shutdown`, then `reaper::shutdown`.

## Stepped mode
- The core stays paused; `paused`/`position` are stored only. `step_status` is `Done` after the seek reply and a new
  frame (or any frame after the restart); a redraw before the restart never counts.

## Tests
- `src/player/tests/sources.rs` always opens with `ao: "null"` so runs are silent. Media come from
  `tests/common::ensure_clip` (BT.709 limited-range tagged; colours ±3, frame marker ±1).
