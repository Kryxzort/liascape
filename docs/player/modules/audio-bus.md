# Audio bus and meter

Covers `src/player/src/audio/` (`bus.rs`, `meter.rs`, `mod.rs`). Rules: `.claude/rules/player/audio-bus.md`;
never fork the serve process: `.claude/rules/player/core.md` § Build and test. Auto-mute and `sysmon`:
[signals.md](signals.md).

Every wallpaper's audio goes to one in-process PipeWire loopback sink owned by the player, forwarded at 0 dB to
the user's current default sink (EasyEffects chains keep working). The meter captures the bus monitor: exactly
what the wallpapers output and nothing else — the dropout detector's input and auto-mute's self-exclusion.

```text
 mpv src (audio-device=pipewire/liascape-player-bus) ─┐
 scene worker stream ─────────────────────────────────┼─▶ liascape-player-bus ─(loopback, same cycle)─▶ liascape-player-bus.playback ─▶ default sink
                                                         Audio/Sink                                   Stream/Output/Audio (re-targeted)
                                                          └─ monitor ─▶ liascape-player-bus.meter (capture)
```

Identity (auto-mute and the backend exclude the bus by it): playback `node.name = liascape-player-bus.playback`,
`application.name = liascape-player`, `media.role = Wallpaper`; sink `node.name = liascape-player-bus`,
`node.description = "liascape-player bus"`, `audio.position = [FL FR]`. mpv streams also carry
`application.name = liascape-player`, so exclusion goes by ownership or target, never that name alone.

## Sessions

The `lia-bus` thread runs its own PipeWire main loop and runs the bus as sessions (`bus::session`): two roundtrips
(globals, then the `default` metadata) → `libpipewire-module-loopback` (declared by hand; not in pipewire-sys's
wrapper) → wait until the playback links to a sink (≤ `CREATE_TIMEOUT`, 5 s) → measure latency → `audio.bus.up`.
`Bus::route()` = `(up, generation)` in one atomic word, polled every tick by `Runtime::track_bus_route`, which
re-routes every source (`SourceHost::set_audio_route`).

- A session that fails or a core error ends it (`audio.bus.down`), sources move to mpv's default device, and the
  thread retries with backoff (0.5 s doubling to 10 s) until a new session is up; then every source goes back onto
  the bus with its ramp-in held on `gain.pause` until its rebuilt audio chain flows. On a core error the loopback
  module unloads itself; destroying it too was a double free, so `Module`'s drop leaves it after a core error on every
  way out of a session (one during setup crashed the player).
- The first session is no different: a boot where WirePlumber isn't up yet must not leave the process without a
  bus, and must not block `serve` (the bounded wait is in [runtime.md](runtime.md)). Meanwhile sources play on
  mpv's default device — under a daemon with no session manager mpv's own stream isn't linked either, so a video
  shows its first frame and waits for its audio clock. The `bus` probe says `down`, `connecting: true` and why.
- While PipeWire is down every mpv audio reload starts a PipeWire thread loop and stops it at once (the connect is
  refused). libpipewire 1.6.9's stop can hang for good when the loop's thread is just starting (`loop_queue_invoke`
  reads the loop's thread without its lock and runs `do_stop` inline while the thread sleeps in its poll), which froze
  the core: about one PipeWire kill in six. The binary exports its own `pw_thread_loop_stop` (`mpv::pw_loop_stop`):
  it calls libpipewire's while a helper wakes the loop every 10 ms until it returns. `probe sources` counts the stops
  and the ones that needed a wake (`pw_thread_loop_stops`); `{mpv: false}` leaves out the synchronous core reads,
  which hold the loop thread while a core reloads its audio, and `audio_device` is the route last asked.
- `--ao` other than pipewire or `LIASCAPE_PLAYER_BUS=off` → no bus at all, never retried.
- Shutdown destroys every source before `Audio::close`, so no stream is moved to the default sink on the way out.

Setup takes 83–93 ms on the private test PipeWire; a normal session start is well inside `BUS_STARTUP_WAIT`.

## Re-targeting

The bus follows `default.audio.sink` the way pavucontrol moves a stream: default-metadata `target.node` (id) and
`target.object` (serial) on the playback node, which beats the node's own `node.target`. A default naming the bus
itself is ignored. Retargeting is driven by "last requested vs default", never by the momentary link set: links
churn while WirePlumber relinks, and other clients' captures of the playback are links too (a `parec`
monitor re-triggered retargets in a loop until only `Audio/Sink` targets were counted).

Session policies win and are never fought: EasyEffects ("process all output streams") rewrites `target.object` on
every output stream the moment anyone moves it, and re-issuing oscillated. The bus tracks every `target.object`
write on its playback in order; after its own echo, a different value is another client's → `audio.bus.moved`
(warn), probe `overridden: true`, no retry until the default changes again. A manual move is the same case.
Measured: relinked 25–107 ms after `pactl set-default-sink`; the meter's largest gap across it 28–30 ms.

WirePlumber's `state-stream` keys saved targets by `application.name` — the same key as every mpv source — so
our retargets would be saved as a user choice and pinned onto later streams. Every bus stream therefore sets
`state.restore-props = false` and `state.restore-target = false`, and the context never sets `application.id`
(it changes the key).

## Async streams and latency

`set_async_streams_env` makes every PipeWire stream of the process (mpv AOs, loopback halves, meter, probes; scene
workers inherit it and set it too) an async node: no consumer waits for it inside a graph cycle. With synchronous
links, a stream deactivating (a worker's quit, mpv's AO reset on every pause, a teardown) hit a libpipewire race:
the client marks itself inactive at once, the server drops it from the bus's dependency count only after a
roundtrip, and a cycle starting in that window waits for it anyway → the graph xruns and the sink gets one
quantum of zeros. Profiled: 7 of 7 lost cycles in 60 switches had that signature; with async producers 0 of 60.
module-loopback's own `PW_STREAM_FLAG_ASYNC` marked only the client side; the property is what the server reads.

A stream that turns active runs before its link to the bus can carry its sound: PipeWire makes an output-only node
runnable as soon as it is linked (its driver's leaf rule), sends it `Start`, and activates the link only once the
link's buffers are negotiated through both clients' main loops (the bus's own and mpv's AO thread), 2–15 ms later
(measured; longer while those loops are busy). The producer's port hands every cycle's buffer on whether or not the
bus reads it, so each cycle in between is sound lost: mpv's AO activates its stream at every start and every seek
(`pw_stream_set_active`), and at quantum 64 a start lost 1–9 quanta, one per 1.3 ms of that gap. mpv's own "linked"
wait (the port's Latency param) returns before any link exists. `audio-stream-silence` (`sources::mpv`) keeps the
AO's stream active from its open: the link comes up while it plays silence, a pause or seek never deactivates it,
and a quick un-pause or a seek is heard from its first sample. The silent stream isn't free: with two paused videos
at the default quantum the player made ~2500 context switches a second instead of ~970 and used ~4 % more of a core,
so a pause held past `STREAM_SILENCE_HOLD` (5 s) reopens the AO without it (`ao-reload`) and the un-pause reopens it
with it and seeks exactly to where it stands (mpv reopens an AO without flushing what its decoder ran ahead: the
sound would start ~230 ms past the picture). A stream that has just opened (a source created playing, a switch's B whose AO opened as it got ready, the
un-pause after a long pause) still waits for its link: mpv stays paused until the bus sees the stream's link
`Active` (the bus binds every mpv stream node and the links out of it; `sources::mpv` ends the stream's `media.name`,
mpv's `title`, with a token per AO open, `bus::stream_linked`), at most `LINK_WAIT` (50 ms). PipeWire marks a link
`Active` as it hands both ends their io, before the next cycle; the un-pause reaches mpv's AO later than that.
Volume mixers show the token (" liascape#<n>" after the title): `media.name` is the only stream property mpv lets
a caller set per core, and only a node's own client can change its properties, so the bus can't strip it.

An async link hands the consumer, in cycle N + 1, the buffer its producer wrote in cycle N. A PipeWire daemon
before 1.6.12 leaves that buffer in the link when the producer deactivates (mpv's AO reset at a `loadfile`; a pause
or a seek keeps the silent stream above active) and the consumer hasn't read it yet, and hands it over again at the next activation (upstream commit
8b8a9b2c, "impl-link: drop stale data when activating a link"). The sink then plays one quantum of the old sound
after the change's silence, then one quantum of silence (the new stream's first async hop), then the new sound:
at a 64-frame quantum 64 old samples and 64–65 zeros, in about 3 % of path changes on the tests' 1.6.9 daemon
(4 in 128, the same fragment in the bus monitor's own recording, the old tone's next samples sample for sample);
0 in 128 with the same daemon patched. A fixed daemon is the only fix: the player has no hold on the link's io. The
tests' private daemon is that fixed one (the flake's `test-pipewire`, which `scripts/test-player.sh` hands
`tests/common/pw.rs` through `LIASCAPE_TEST_PIPEWIRE`); a user's PipeWire before 1.6.12 keeps the blip.

`Bus::latency()` = the loopback's measured latency (an inaudible −60 dBFS impulse watched at the bus monitor and
at the playback's output, median of 3; measured 0 samples — the loopback runs in the capture's cycle) plus
`ASYNC_HOPS` (2) quanta for the async hops: 2.67 ms at a 64-frame quantum. mpv's AO reads the path's latency in
its stream delay and holds the picture back by it. PipeWire counts the two async links itself once
module-loopback forwards its playback's latency to its sink, which it does only when its own `ProcessLatency`
changes (an equal one is ignored): mpv's port reads 1 quantum before that, 2 after. So the bus reports the
loopback's own ns as a `ProcessLatency` on its sink (`report_latency`), 1 ns over first so the report is a change
even at 0. Measured where it is seen and heard (`tests/api.rs::a_videos_sound_leaves_the_sink_when_its_picture_is_presented`:
the sink's samples on the graph's clock, the frame an output composed), 2 quanta is the path's real latency: a
third reported quantum put the sound a quantum ahead of its picture, none behind. Never an `audio-delay` for
it: a negative one made mpv cut that much off the head of the sound at every start, seek and wrap; a reported
latency cuts nothing.

## Meter

A capture of the bus monitor, 48 kHz F32 stereo, requesting 10 ms (the graph runs at the smallest request —
64 frames on the owner's machine, Quickshell asks for it). `dbfs_1ms` per 1 ms block is the loudest channel's RMS,
floored at −96; a full-scale sine reads −3.01. Never a mono sum: anti-phase content cancels and a one-sided
channel reads 6 dB low, a fake dip for a dropout detector. A 4 min ring of `(t_mono_ms, dB)`; block times come
from the cycle's `pw_buffer.time`. The callback runs on PipeWire's RT data thread: on the non-RT `lia-bus` loop it
missed whole cycles whenever a switch loaded the machine (245 of 301 on-machine switches).

## Real-time graph threads

Each PipeWire context in the process (the bus's, each mpv AO's) has its own `data-loop.*` thread, made real-time
by libpipewire's `module-rt` through rtkit once, as it starts. rtkit grants a user 25 requests per 20 s, and a
login or a burst of graph clients uses that up; it also keeps at most 15 of a user's processes (25 threads) raised at
a time, so in a session that holds them all a refusal lasts until one ends. `module-rt` is `nofail`, so a thread refused then would run
SCHED_OTHER for its whole life and lose cycles under load. `audio/rt.rs` polls the threads' policies once a
second and asks rtkit (`MakeThreadRealtimeWithPID`, priority capped by `MaxRealtimePriority`, after lowering
`RLIMIT_RTTIME` to `RTTimeUSecMax`) for each thread still SCHED_OTHER: 21 s after it was seen (past the window
that refused it), then 21 s, 30 s, 60 s, then every 5 min. While any is off, `hello.health.realtime` says so.
A scene worker's sound is a PipeWire context of the worker's own process: its audio thread runs the same watcher
over the worker's threads (only once the sound streams to PipeWire) and sends each change of its state to the player
(`FromWorker::Realtime`). `hello.health.realtime` counts those with the compositor's own threads (`scenes` names the
scenes whose sound is off; a paused, muted or `no_audio` scene has nothing to drop out and isn't counted, and a
worker's state goes with it when it dies or is replaced) and the `workers` probe shows each scene's as `audio.realtime`; the backend's
`/health/features` carries it as the `realtime` entry (the Settings summary's warning), which goes once the retry is
granted.

## Tests

Recording tests run a private, hermetic PipeWire + WirePlumber (`tests/common/pw.rs`: own runtime/config/state
dirs, no D-Bus, WirePlumber's `policy` profile so no device monitor opens hardware, one null sink, `module-rt`).
Without RT a 64-frame quantum skips cycles on its own, which looks exactly like the async race.
`LIASCAPE_TEST_PW_PROFILE=<dir>` makes `mpv_source_teardown_never_skips_bus_cycles` save the server's profile,
`pw-dump`, the player's events and the recording. `src/player/tests/onmachine/bus.sh` exercises the real session:
it first learns whether a session policy moves streams (a silent control stream), then expects either a plain
retarget or `audio.bus.moved` + `overridden`, exactly one `retargeting` per default change, meter gap ≤ 50 ms,
and restores every default and metadata target it touched.
