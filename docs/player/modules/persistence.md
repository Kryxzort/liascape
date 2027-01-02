# Persistence and restart: snapshot, outbox, supervisor

Covers `src/player/src/snapshot.rs`, `outbox.rs`, `supervise.rs` and their wiring in `runtime.rs`/`main.rs`.
Rules: `.claude/rules/player/persistence.md`. The backend's side of a restart:
`.claude/rules/backend/player-adapter.md`.

## Snapshot (`<state>/snapshot.json`)

What the player shows, so a restarted player comes back with the same wallpaper at the same place.

- **Content.** `player` (settable player props: `debug`, `paused`, the cover/automute/VRAM settings); per present
  connector its content (a source key), non-default output props and main-layer settings; `output_props` of
  absent connectors, with the wallpaper each had (`shown`); per referenced source its kind, path, position, paused, speed, loop, set gain slots
  (transient `xfade`/`anticlick`/`pause` excluded), every other settable prop, `transition_target`, and
  `broken` for a scene past its restart budget; `parked`; each program's dynamic state (its definition is
  `program.json`, [programs.md](programs.md)). Source keys are references inside the file only: a restore mints
  fresh ids (`snapshot.restored.ids` maps old → new).
- **In-flight transitions** are saved as their target B (`transition_target: true`, unpaused, at B's requested
  start until it plays) — except an `align: end` one before Running, saved as A where it plays, with the loop the
  switch turned off (`TransitionStatus::unlooped`): restoring B at once would cut A's remaining play short, and the
  backend re-arms the switch on the restarted player. An effect
  shown without a transition is saved as its `to` side.
- **When.** `DEBOUNCE` (250 ms) after the first unsaved change (any drained graph change or `picture_rev` move;
  a burst is one write and a continuous animation can't postpone it), every `REFRESH` (2 s) while a video or
  program plays, at startup (a fresh start must not leave an older session's file for the next crash), and the
  final one on exit — queued before `stop_all` empties the graph, then `frozen`. `stop` itself is a change, so it
  saves an empty snapshot.
- **The crash window is the backend's to close.** A write lags a switch by the debounce plus its `fsync` (2.4 s
  seen under I/O load), so a crash inside it restores the previous wallpaper. A switch reply can't wait for an
  `fsync`; the adapter compares what a restarted player shows with what it last switched to and switches back.
- **Restore.** After the initial outputs exist: player props; each present saved connector gets its props,
  layer settings and content at exactly the saved position (the 2 s refresh bounds the drift); an absent saved
  connector keeps its props and layer settings, and its content is parked for that connector (`Parked::connector`, shown first when
  it appears; only one is parked, every missing connector's is kept as data in `output_props`, `shown`), or shown on an output in use of
  the same group that nothing else gives a picture (only monitors out of use are connected, or the one monitor is on
  another connector); a present connector the file didn't know shows the current wallpaper. First
  each monitor's entries are put under the connector it is on now (`screen_memory::seat`, by make and model): one whose
  connector has another monitor waits under `<connector> <make> <model>`, and that other one, if the file doesn't know it,
  shows what All shows, in the fit All's screens have. A value the schema rejects is skipped (`snapshot.prop_rejected`,
  `snapshot.source_failed`).
- **A restored layer waits for a picture.** Restored content goes on its layer once the source has a texture — its
  first frame, as a switch's B does, or the preview a scene shows while its worker restarts — never before (a layer
  pointing at a source with nothing to draw composes a hole); a scene restored `broken` shows its preview at once.
  Meanwhile `Runtime::pending_show` holds the wait: `cur:` names the source, `srcs:` includes it (global settings
  reach it, a scene loads at its outputs' size), `state`'s `outputs[].pending` names it, and a snapshot saves it as
  that output's content — so the backend counts it as shown and a `restore` meanwhile doesn't replay its last
  session. An output plugged in meanwhile, or one that unparks a source still loading, waits for it too.
- **How a wait ends.** A `transition` or a `set` of the layer's `content` on that output wins (the source no layer
  waits for any more is retired; the switch is a cut, there is no A picture) — except an `align: end` switch over a
  waiting video (a restored program re-arming), which keeps it as its A: it shows at its `Ready` and plays to its
  end first (`Runtime::start_switch`); a refused request changes nothing, and the wait keeps its start time. `stop`
  and the output going end it. A scene past its restart budget shows its
  broken display (its preview, or nothing without one) and stays referenced, so the next snapshot saves it
  `broken`; any other failure with no picture (a file that won't open, a VRAM stop) leaves the layers empty and
  retires the source, as does a wait past `READY_TIMEOUT` (`LOADING_READY_TIMEOUT` while the scene reports its
  load). The only output in use shows the parked wallpaper then, unless a started program or a switch covers it. A hold (low VRAM, covered) keeps sources from loading, so its time doesn't count. Logged as
  `snapshot.pending_shown` / `_dropped` / `_failed` / `_timeout`.
- **A start for a switch** (`serve --restore --switch-follows <outputs>`, the backend's cold Play). Opening the restored
  wallpaper beside the switch's own costs that one's first frame over 100 ms, for a picture nobody sees. So the
  sources only the named outputs wait for are restored whole (node, wait, program, volume, pause) but not opened
  (`Runtime::skipped`, `SourceHost::set_unopened`); one that another output waits for too opens as ever. A switch that
  takes the layer leaves the source standing by (`state`'s `outputs[].standby`) until the switch's picture is on every
  layer it was on; then it goes. A screen that joins the wait or the switch meanwhile (regrouped, plugged in) gets it too.
  Until then:
  - **1 s after the restore** (`switch_wait`, counted once: no request, no newer switch moves it) it opens for every layer
    still empty, whatever the reason: no switch came (the backend died), a scene loads, a disk is slow. Beside a switch
    it waits for its picture like any restored source, then shows as that switch's A (`Transitions::adopt_a`): the switch
    goes on from it with the effect asked for, though its `transition.scheduled` said a cut. If the switch's B is ready
    first the source never shows (`may_show_a`). One that can't open is given up; the switch doesn't notice.
  - **At once** (`tick_skipped`) where a switch ends with nothing on the layer (its file won't open, it is cancelled, a
    newer one covers only other outputs), and where a request leaves the layer waiting (`switch_answered`: a refused
    one, a Play that resumes the restored playlist, an `align: end` switch). A program's failed item leaves it on screen
    until the next one.

  While the switch is on its way the snapshot holds its B as `content` and the skipped source as `standby`, so a crash then
  restores both, each in its own `span` and `fit` (`standby_layout`, `Skipped::places`): B, and the old wallpaper where B
  never shows or, after the same second, until it does (`show_beside`; B waits on behind its picture). A playlist whose
  item B was doesn't take the old one for another client's switch: it goes on to its next item, after another restart too
  (`ProgramSnap::stand_in`). If B was another client's, the playlist is on its own item, the one standing by, until B
  shows. Its position is the saved one until it opens, in the snapshot
  and in its playlist's resume point. Logged as `snapshot.skipped` / `_opened {why}` / `_back`. Ruled out: starting
  without `--restore`, or leaving the wallpaper out of the restore. The other screens, volumes, playlist and pause would
  go with it, and a Play whose file won't open would leave an empty desktop. A Resume-mode Play starts without the flag:
  its item is as a rule the restored wallpaper itself, which then opens at once.
- **Audio on restore.** A restored playing video starts at `gain.anticlick` −96 with a not-yet-started ramp to
  0 dB (corr `restore-fade`), re-added from now once it is `Ready` and its audio flows. Until then `target_of`
  reports 0 dB, so a transition starting meanwhile records where it is heading; a recipe's own anticlick ramp
  supersedes it; parking cancels it.
- **The user's mute on restore.** The backend saves it in `~/.config/liascape/user_mute.state` (`true` / `false`; no
  file = never said) before it tells the player, and a restore reads it (`snapshot::user_mute`): what plays, what is
  parked and each program's `defaults` get that `gain.mute`. So a mute or unmute made while no player ran holds from
  the first sound, where the backend's own correction waits for its reconnect (tried at 250 ms, doubling to every 5 s)
  or never comes (the app closed). A mute always holds; an unmute only when it is newer than the snapshot, since
  `gain.mute` may be the backend's own auto-mute. Volume has no such file: an item's effective volume is the backend's
  to work out (`.claude/rules/backend/player-adapter.md` § Targeting), so one changed meanwhile lands at its reconnect.
- **`lia-snapshot` thread.** Latest queued job wins; it also runs the outbox compaction (`Writer::runner`) and
  writes `program.json`/`resume.json` before the snapshot queued with them. `finish` sends an explicit `Stop`
  because a `Runner` keeps the channel open.

## Outbox (`<state>/outbox.jsonl`)

Facts the backend must store even when it isn't listening (app closed while the player rotates by itself, a
reconnect gap): `source.broken` (the item is marked crashed), `scene.loudness` (the index),
`scene.vram_exceeded` (UI text) and `scene.renderer_missing` / `scene.renderer_found` (the backend re-reads the
player's word on the scene renderer). They are appended where they are logged (`outbox::with_seq`), and the live event
carries `outbox_seq` so the backend acks what it handled live. The backend drains it on every (re)subscription.

- Lines are `{"seq":N,"t_wall":…,"kind":…,"fields":{…}}` with `seq` written first by hand (serde_json sorts keys)
  so a read skips lines without parsing. At open `seq` continues after the newest of the last line,
  `outbox.state.json`'s `last_seq` and its `acked`, so an acked, compacted-empty file still continues.
- Appends: `O_APPEND`, one `write` per line from any thread under one mutex, never `fsync`ed (a crash keeps the
  page cache; a power loss can lose the newest lines). A torn last line found at open is terminated and skipped.
- Bound: `OUTBOX_MAX` (2000) unacked. Compaction runs once the file holds `COMPACT_SLACK` (200) lines past the
  bound, and at open when it is past the bound or holds acked lines. `dropped_before` in a read = the first seq kept
  when entries past `after` were lost (`dropped_through` is persisted for compactions).
- `outbox.ack {seq}` moves `acked` at once (reads skip ≤ seq) and queues a compaction on `lia-snapshot`: unacked
  entries to a temp file + `fsync`, state file atomically, then under the lock the lines appended since are copied
  over, the temp renamed and the append handle reopened; the directory is `fsync`ed after. A crash before the
  rename leaves the old file and the new state: acked lines are skipped and compacted at the next open.
- Delivery is at-least-once (live, then again from the drain, or again after a crash before the ack).

## Supervisor

`serve` without `--no-supervise` fork+execs `/proc/self/exe serve --supervised [--restore] [--restarted <spec>]
<the user's options>` before any thread, GL context or PipeWire connection exists, then only waits and forwards
signals. `/proc/self/exe` means a restart runs the same binary even after a rebuild replaced the file; the child
sets its comm back to `liascape-player`.

- **Two startup failures, opposite handling.** `ServeError::Startup` (exit 1: lock held, bad socket/state dir) —
  waiting never fixes it, so it ends supervision like 0 and 2. `ServeError::NoCompositor` (exit 5: Wayland connect
  or EGL init failed) — the compositor may be a moment away, so it is retried with a doubling delay from
  `COMPOSITOR_WAIT_INITIAL_DELAY` (0.5 s) until the next delay would pass `COMPOSITOR_WAIT_BUDGET` (30 s), then
  `supervisor.giving_up {reason: "no_compositor"}` and exit 4. These attempts never count against the crash budget;
  a real crash resets the backoff.
- **Crashes** — a signal, a panic (101), `EXIT_RUNTIME` (3) or any other code — restart at once with `--restore`.
  Budget: 5 restarts per sliding 60 s; the 6th gives up with exit 4. From the 4th restart in the window the child
  starts without `--restore`, so a snapshot that crashes the player at startup can't take supervision down.
  `--session-start` and `--switch-follows` go to the first child only (`split_first_only`): a restart is a recovery,
  never a playlist start, and no switch is about to replace what it restores.
- **The restarted child logs `supervisor.restart {signal|code, count, total, since_ms, prev_pid, restore}` first**
  and repeats it in `hello.restart`: a reconnecting client can't receive an event logged before it subscribed.
- **Stop.** SIGTERM/SIGINT are forwarded; after `STOP_WAIT` (10 s) the child is SIGKILLed; the supervisor exits
  with the child's status. During the compositor backoff there is no child and a signal exits at once.
- **Orphans.** The child sets `PR_SET_PDEATHSIG(SIGTERM)` and re-checks `getppid()`: a SIGKILLed supervisor
  gets its child to quit cleanly within milliseconds (the clean quit's final snapshot `fsync` can take seconds
  under I/O load).
- **A sent SIGSEGV/SIGBUS is a crash** (`make_sent_faults_fatal`): Rust's handler resets and returns for a fault
  it doesn't own, so a real fault re-faults and dies but a `kill -SEGV` (si_code ≤ 0) was survived.
- **Log.** The supervisor appends `supervisor.*` lines to the shared `events.jsonl` with
  `log::append_detached` (its own clock, never rotates), plus one stderr line per restart or give-up.
- **Restart latency:** SIGSEGV → `hello` from the new pid 145–200 ms headless, ~150–165 ms on Wayland (the
  desktop shows through for that long); most of it is the kernel tearing the old process down and the new
  child's startup. A systemd-coredump capture adds ~200 ms, which is why tests set `RLIMIT_CORE` 1 (0 still runs
  the piped core handler and pops a crash dialog).
