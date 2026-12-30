---
paths:
  - "src/player/src/audio/**"
  - "src/player/src/probe/audio.rs"
  - "src/player/tests/common/pw.rs"
  - "src/player/tests/onmachine/bus.sh"
---

# liascape-player: the audio bus, real-time threads and the meter

Crate-wide rules (units, never fork) are in `.claude/rules/player/core.md`; mpv sources in
`.claude/rules/player/sources.md`. Walkthrough and measurements: `docs/player/modules/audio-bus.md`; audio symptom →
probe recipes: `docs/player/debugging.md`.

## Audio bus (`src/player/src/audio/bus.rs`)
- Keep the identity constants in `audio::bus` verbatim (`SINK_NAME`, `PLAYBACK_NAME`, `APP_NAME`, `MEDIA_ROLE`,
  `SINK_DESCRIPTION`): auto-mute excludes the bus by them. mpv streams share `application.name`, so exclude by
  ownership/target, never by that name alone.
- Start the bus (`Audio::start` in `runtime::serve`) only after the socket bind and the compositor connection: a
  second instance or a start still waiting for its compositor must never load a sink into the session.
- `Bus::start` never blocks; serve waits for the first session at most `BUS_STARTUP_WAIT`, then runs regardless.
  Never give up on the bus (except `--ao` ≠ pipewire or `LIASCAPE_PLAYER_BUS=off`): failures retry with backoff.
- Drive retargeting by "last requested vs default", never by the momentary link set. Never fight a session policy
  (EasyEffects) or a manual move: report `audio.bus.moved` / `overridden` and wait for the next default change.
- Set `state.restore-props = false` and `state.restore-target = false` on every bus stream, and never set
  `application.id` on the context — WirePlumber would save our retargets as user choices.
- On a core error don't destroy the loopback module (it unloads itself; destroying it double-frees): `Module`'s drop
  checks, on every way out of a session. Sources go to mpv's default device via `Bus::route()` and come back with
  their ramp-in held on `gain.pause`.
- Keep `mpv::pw_loop_stop` exported from the player binary (`build.rs` `--export-dynamic-symbol`, `keep()` from
  `Handle::create`): without it a PipeWire restart can freeze an mpv core for good in libpipewire's thread-loop stop.
  Why an override: `docs/decisions.md` § Override pw_thread_loop_stop to wake a racing loop. A test polling across a
  PipeWire restart asks `probe sources {mpv: false}`.
- `Runtime::shutdown` destroys every source before `Audio::close`, so nothing moves to the default sink on exit.
- Guards: `src/player/tests/api.rs` `bus_down_falls_back_to_default_device`, `ao_null_runs_without_bus`,
  `bus_comes_up_when_pipewire_starts_after_the_player`, `serve_answers_at_once_while_wireplumber_isnt_up_yet`,
  `quit_while_the_bus_waits_for_wireplumber_is_prompt`, `i7_bus_reconnects_after_pipewire_restart`,
  `pipewire_dying_while_the_bus_waits_for_wireplumber_never_crashes`,
  `mpv::pw_loop_stop::tests::a_thread_loop_stopped_as_it_starts_never_hangs`.

## Async streams and latency
- `audio::bus::set_async_streams_env` sets `PIPEWIRE_PROPS` `node.async = true` while serve is single-threaded:
  with synchronous links a stream deactivating (pause, teardown, worker quit) skips a whole graph cycle. Guards
  `bus_producers_link_asynchronously`, `scene_worker_exit_never_skips_bus_cycles`,
  `mpv_source_teardown_never_skips_bus_cycles`.
- Compensate the bus's latency by reporting it to PipeWire (`report_latency`: a `ProcessLatency` of the measured
  loopback delay on the bus sink, sent 1 ns over first so module-loopback sees a change and forwards the async hops;
  never a quantum more), never with mpv's `audio-delay`: mpv cuts a negative one off the head of the sound at every
  start, seek and loop wrap. A source's `audio_delay` is the user's offset only, sent with
  `sources::mpv::AUDIO_DELAY_BIAS` (−1 µs: at exactly 0 mpv ran the picture a frame late for its first second).
  Guards: `src/player/tests/api.rs` `a_videos_sound_leaves_the_sink_when_its_picture_is_presented` (sync measured at
  the sink and the output), `a_looping_videos_sound_has_no_gap_and_stays_in_sync`.
- Excuse a recording's run of exact silence only where `pw-profiler`'s per-cycle records name an unbroken stretch of
  cycles lost over it in the sink's graph, only as long as those cycles and only where the run follows them
  (`src/player/tests/api.rs` `log_cycles`, `explained_holes`): each node's count alone has no times. A cycle is named
  only by a node's count rising by one between its records in consecutive records of the driver; the capture
  streams' losses (the recorder's, the meter's) and a loss at no named cycle (a node's first record, a rise across
  records it is missing from, every cycle of a jump by more than one) excuse none, and the recorder's after the
  anchor excuses no later run. Judge the rest of that run as any other.
  Guard: `src/player/tests/api.rs` `only_a_hole_at_a_cycle_the_profiler_names_is_excused`.
- Recording tests need the private PipeWire with `module-rt` (`src/player/tests/common/pw.rs`): a non-RT data thread
  skips cycles on its own. rtkit refuses bursts the suite itself makes, so a refused daemon, player or scene worker is
  started again (`common::pw::rt_wait`; a scene: `tests/api.rs` `scene_sound_refused_rt`) and a recording test returns
  unless `rt_graph_or_skip` says the graph is real-time. rtkit also gives a user only 15 processes and 25 threads at a
  time, which a desktop session can hold for good: a test that can't get one is skipped by name (`PLAYER INCOMPLETE`)
  only through `common::pw::skip_for_full_rtkit`, after every check that needs no grant. That takes rtkit's own busy
  answer to a proper request of the process under test, kept by a stand-in handing on: one that never asked, asked
  wrongly or was refused for anything else fails (`only_a_proper_request_answered_busy_is_excused`). A test that judges no recording uses `private_pw_without_rt`, whose daemons take no place. Guard: `a_full_rtkit_skips_by_name`.
  `pw-record` handles its cycles on its main thread, which `module-rt` leaves
  SCHED_OTHER: at quantum 64 it loses cycles under load (`src/player/tests/api.rs` `record_sink_rt` asks rtkit for it, again within `rt_wait` when the burst budget is spent;
  `lost_cycles` reads each node's count, taken before the recorder stops). A recording test's verdict stays on its
  runs of exact silence; one whose sound plays before the recorder is real-time scores only the runs after that point,
  all of them when it never got there (`promoted_runs`, guard
  `bus_recording_scores_only_after_the_recorder_is_promoted`); a failure names the cycles the recorder itself lost
  (`recorder_note`), which carry no times and so excuse no run: such a measurement is contaminated and is run again.
  Tests never touch the owner's PipeWire.

## Real-time graph threads (`src/player/src/audio/rt.rs`)
- `module-rt` is `nofail` and rtkit refuses a user's requests past 25 in 20 s, or past 15 processes raised at a time, so `RtWatch` (thread `lia-rt`, started by
  `Audio::start` whenever sources play through PipeWire, and by a scene worker's audio thread once its sound streams to
  PipeWire) re-asks rtkit for every `data-loop.*` thread of its process still SCHED_OTHER after `SETTLE`, on the
  `BACKOFF` ladder (first past the 20 s window, then every 5 min), one request per thread per step — never faster, or
  the retries make a burst themselves. Set `RLIMIT_RTTIME` ≤ rtkit's `RTTimeUSecMax` first.
- Report it in `hello.health.realtime` (`ok: false`, `state: "off"` while any thread is refused, a heard scene's sound thread included) and the `bus` probe's
  `realtime`; the meter's `callback_policy` is read live. Guard `src/player/tests/api.rs`
  `a_graph_thread_refused_real_time_asks_rtkit_again`, `a_scene_workers_sound_thread_refused_real_time_asks_rtkit_again`
  (both refused by a stand-in rtkit on a private system bus, `common::pw::FakeRtkit`). Never test a refusal by flooding
  the system's rtkit: it refuses the whole desktop's real-time requests (its audio) for 20 s.

## Meter (`src/player/src/audio/meter.rs`)
- The capture callback runs on PipeWire's RT data thread (`RT_PROCESS`), never blocks or allocates (`try_lock`,
  staging buffer). Guard `meter_capture_runs_on_the_rt_data_thread`.
- Meter per channel and take the loudest (never a mono sum: anti-phase cancels); floor at `SILENT_DB`; timestamps
  on the `t_mono_ms` clock.
- An unavailable meter answers `meter.window` with an `unsupported` error saying why — never an empty "all quiet".

## On-machine check
- `bash src/player/tests/onmachine/bus.sh` (real audio, run manually) must restore the default sink and clear every
  metadata target it set, even when interrupted.
