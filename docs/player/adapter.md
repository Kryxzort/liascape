# liascape-player adapter (C# side)

Covers `src/backend/Player/`, the dispatch in `src/backend/Helpers/PlayerHelper.cs` and
`scripts/test-liascape-player-adapter.sh`. Rules (threading, lifecycle,
targeting, pause, rotation, scenes, auto-mute): `.claude/rules/backend/player-adapter.md`.

## The client (`LiascapePlayerClient`)

- One persistent request connection (serialized; reconnects after any error; a stale reply is skipped by `id`) and
  one subscribed event connection, reconnecting with backoff 250 ms → 5 s, subscribed only to `Topics`. A switch or
  program load (`LiascapePlayerMedia.Ready`) wakes it out of that backoff and waits ≤ 1 s for its subscription, so a
  player just started by a Play is listened to before it switches.
- **Two pids from `hello`:** `PlayerPid` = the compositor (what every source and stream-ownership question is about),
  `SupervisorPid` = `hello.supervisor_pid` (null unsupervised). `Generation` bumps when `PlayerPid` changes (corr ids
  restart at `tr-1`); a new pid under the same supervisor is logged with `hello.restart`'s fields before `Restarted`
  fires. `Recovered` fires on the first successful reply after the stall breaker was open.
- **`ProcIdentity`:** `/proc/<pid>/exe`'s target plus the start time (field 22 of `stat`), captured at `hello` and
  re-checked before every signal, so a recycled pid is never signalled as ours. A cmdline substring is third-party
  text and never used.
- **Start grace.** The player binds its socket first and answers ~1 s later. Until a player on that socket answered
  this client once (`_answeredBorn` = the socket's mtime), a request waits up to `StartGraceMs` (5 s after the bind)
  for its first answer and for the connection lock (a parallel caller waits instead of failing "busy"); only a
  timeout past that trips the breaker.

## The media queue (`LiascapePlayerMedia`)

One ordered worker (a `LinkedList` of pending commands on the thread pool, so a pending one can be replaced). The
kinds and the cap (`MaxQueueDepth` 256) are rules. A coalesced command is admitted even at the cap and the replaced
one's task completes with its replacement, so `Drain` stays correct. At the cap the drop logs what filled the queue
(≤ every 5 s; a barrier's kind is `essential:`/`barrier:` + its caller).

## Binary, start, upgrade

- **Binary** (`PlayerStatus.ResolveBinary`): `LIASCAPE_PLAYER_BIN` → next to the running liascape executable → the
  dev tree `src/player/target/{release,debug}/liascape-player` (release first: debug is `opt-level 0` and the player
  mixes audio itself) → `PATH`. Cached while the file found is there. Missing → every apply fails with the reason
  (`/player-engine` too, logged once per reason); one that appears later plays, one removed since is missing again.
- **Start** (`EnsureRunning`, only from a switch): `setsid [systemd-run --scope] sh -c 'exec … serve'` with the
  session's environment, waiting ≤ 3 s for the socket. Once this client has talked to a player it restarts with that
  player's own arguments + `--restore` (`UserServeArgs`), so a player that went away comes back with its outputs,
  socket and AO; before a switch, `--switch-follows <its outputs>` keeps the one it
  replaces unopened ([persistence.md](modules/persistence.md) § Snapshot; not for a Resume-mode Play). `Restore` starts a first player with `serve --restore --session-start` and waits ≤ 30 s. A failed
  start isn't retried for 10 s. Exit 5 here means the supervisor's compositor backoff outlasted our wait.
- **Stale** (`StaleReason`): files compared, never path strings (one checkout can be reachable by two paths): size +
  mtime through open handles (`/proc/<pid>/exe` opens the running binary even after a rebuild replaced it), Nix by
  store root (every store file has mtime 1). Both sides resolve to the file the binary really runs (`RunsFile`:
  symlinks, then a `wrapProgram` wrapper's `.<name>-wrapped` sibling). A binary written < 2 s ago isn't started yet.
- **Upgrade** (`UpgradeInPlace`): `QuitOrKill` (the player writes its final snapshot) → the same arguments +
  `--restore` → the same wallpaper at the same place, ~0.2 s. Every wait is on the real condition: the old
  supervisor's exit within 10 s + 3 × the player's last snapshot write time (≤ 120 s: a final `fsync` took up to
  11.8 s under I/O load), then the new player's `hello` (≤ 30 s). Never twice onto the same build; before a switch
  and from the 10 s check only while nothing is `Switching`, and after a program's own commit (`UpgradeAfterCommit`).
- **`QuitOrKill`:** `quit` → SIGCONT+SIGTERM the supervisor → SIGKILL the supervisor (its child dies by
  PDEATHSIG; a compositor still alive after that is SIGKILLed too).

## Dispatch (`PlayerHelper`)

| primitive | request |
|---|---|
| `SwitchToFile` | `QueueSwitch` → `transition {outputs: "out:*", to: {path, props}, effect from `TransitionService.Pick` or null, align: now}`; a picked duration 0 = a cut (`effect_id: null`), never a 0 ms effect |
| `SendCommand` | `Mpv(args)` → `MpvPropertyMap` → a resolver pass (volume/speed literal, mute) or a `Set` |
| `Stop` | a queued `stop` (the process stays up) |
| `AppOps.Trash` | `ShownOrIncomingPaths()`: every layer's content (an effect's `to`) + each requested switch's B unless aligned and still waiting + the parked wallpaper |

## Rotation wiring (`LiascapePlayerProgram`)

The semantics are the rule's; the player's `recipes/program/` runs them (`docs/player/modules/programs.md`).

- **Load** (`BuildSpec` + `Load`): items in the playlist bar's order (the player shuffles), `defaults` =
  `LiascapePlayerMedia.DesiredGlobal`, each item's props = `DesiredItem` minus what equals the defaults, `skip` =
  `IsSkippedPath`, rotation from `EffectiveRotation`, `transition` from `TransitionService.Effective`, `key` =
  `name:<saved name>` | `bar` (a screen's own: `bar:<id>`), `while_parked` from `RotateWhileParked`. `PlayerProgram` holds one
  program's mirror and model (`All`, `For(id)`); its `outputs` go only into `create` (fixed there).
- **Live edits** are coalescible sets diffed prev → now (`ApplyChange`: a settings save on every running one, a bar's
  save on its own); what no diff shows (saved while the player was away) is found by comparing (`Reconcile`, `Reapply`,
  `FirstMet`). A missed edit of the list goes only to a program holding the bar's items from before it (for the next app
  too: `Helpers/MissedEdits.cs`). Every resolver pass feeds the next B (`PushDefaults`, `PushItems`; only what changed).
- **Mirror:** `program.` events → `IsActive`, `CurrentPath`; seeded by `Sync` at serve start and after a restart,
  or on the queue's worker before a one-shot CLI process's first push (`Unseeded`).

## Targeting (`ResolveNow`)

Per live source: `gain.user` = VolumeDb(transient item ?? override ?? transient global ?? `Volume`; screens put two levels
more between: `docs/player/adapter-screens.md` § A wallpaper set per screen), `speed` =
clamp(the same chain, 0.1, 4), `af` = its own item's fixed gain (`LoudnormAf`; "" off / `NoAudio` / unmeasured, which kicks a
measure), a scene's `gain.normalize`, `scene_props`, `loudness_key`, the globals (`no_audio`, `hwdec`, `fps_cap`,
`cache`, `demuxer_*`), `gain.mute` = −96 when `PlayerHelper.IsMuted`; plus `lay:*:main.fit` from `VideoScale`.
Numbers diff within 1e-4; a cached pass diffs against the last read plus every successful `set` since.

The live-source cache (`CachedLive`/`ReadLive`, path → source ids) exists because a `state` read per `/preview`
drag value saturated the worker at ~50/s; only source creation/destruction invalidates it (the rule lists the
triggers), and a map read while an invalidation happened is never stored (epoch).

| caller | queue key | sources | props |
|---|---|---|---|
| `/settings`, global volume key, normalization → `ApplyEffective` | `resolve` | all | all + fit (Fresh) |
| reconnection → `ReapplyAll` | `reapply` | all | all + fit (Fresh) |
| `/library/volume\|speed`, item volume key → `ApplyOverride` | batch `override` | those items' | `gain.user`, `speed` |
| `/preview {paths}` / `{global}` | `preview:<prop>:<paths>` / `preview-global:<prop>` | those items' / all | the dragged one, as a transient |
| `/library/scene-props` → `ApplySceneProps` | `sceneprops:<path>` | that item's | `scene_props`, `loudness_key` (+ seed), `gain.normalize` |
| scene estimate landing → `ApplySceneLoudness` | batch `sceneloudness` | those items' | `loudness_key` (+ seed), `gain.normalize` |
| mute change | `set:gain.mute` | all | `gain.mute` (forced: mid-ramp it can read as its old value) |

## Screens (`LiascapePlayerScreens`)

Which output shows what, and one picture across several: `docs/player/adapter-screens.md`.

## Scenes

- `ScenesPlayable` reads the `scene` capability of the current connection's `hello` (a dropped connection forgets
  it), else `liascape-player scene-check` cached 30 s. `/player-engine` → `scenes {available, reason, assets_dir}`.
- Create props: `kind: scene`, `preview` (`LibraryService.PreviewImageOf`), `scene_props`, `loudness_key`,
  `loudness_seed`; `af` is always "" (a scene normalizes through `gain.normalize`).
- **Presets** are their own scene sources: `path` = the preset's folder, `scene_dir` = its base's (create-only,
  `SourceProps`), `scene_props` the merged map.
- `scene_props` diff as JSON (numbers within 1e-6). A key the overrides dropped is sent as its project.json default
  (`WithResets`): LWE has no reset.
- `SceneFps`, or a screen's own → `out:<c>.scene_fps` per output (`docs/player/adapter-screens.md` § Scene frame rate). GPU settings (`GpuProps`) go to their `player.`
  props, `scene_vram_limit_mib` 0 while `LimitVramPerScene` is off and never above the card's VRAM
  (`health.vram.total_mib`, else 65536), `scene_spare` false while `AllowScenes` is off; cover and auto-mute settings
  go with them. `AssertPlayerProps` re-asserts the `player.` ones once per player process (a fresh player has its own defaults).
- **Loudness storage** (`MergeSceneLoudness`, per audio configuration): a report replaces the stored measurement
  only if it covers more audible seconds; the applied `loudnessI`/`loudnessTP` move only by ≥ `ApplyHysteresisLu`
  (0.5) from the applied value. `SceneNormalizeDb` = `NormalizeTargetLufs − loudnessI`, never boosting the sample
  peak past −1.5 dBFS (a plain gain has no limiter), clamped −60…+24 dB; 0 when off or unlearned. At create it is
  set directly; live it goes as a 500 ms `animate`.
- **Set once per play** (`NormalizePin`, by source id): a pin is made at a source's first sight from what it runs
  (not the index, which may have moved since), and re-made only when its configuration's first window completes
  (`WindowReached` → `LandSceneNormalize`), the normalization settings change, or a property commit sends a new
  `loudness_key`. A backend restart mid-play pins what each source runs.

## Reconnection and missed switches

`ReconcileShown` (queued essential on `Restarted`, before pending waits fail) compares the screen (every layer's
content, an effect's `to`, a requested non-waiting B, the parked wallpaper) with `_intent`: our switch's B from its
reply, nothing after `Stop()`. The intent is unknown before our first switch, after our switch failed or was
cancelled, and after a `transition.scheduled` for a path we didn't request (`_requesting` covers our own event beating
its reply); a program owns what shows while it runs (`ForgetIntent`).

A switch or stop lost to a stall (`LostToStall`) becomes the intent, logged, and `ProbeUntilAnswered` sends a quick
`hello` every 500 ms (≤ 30 min) so the stall's end is noticed with no UI open; the answer runs
`ReconcileAfterStall`. A newer click while stalled only moves the intent.

A rotation's `destroy` that no player took is remembered (`PlayerProgram._destroyLost`): the next player would restore
that rotation, which moves on from the picked wallpaper. `RetryLostDestroy` sends it
before the switch or load that starts the player (`Ready`), or first when one comes back. A new load cancels it.

## Events and the outbox

`WaitCorr` checks the recent-outcomes map first (the event can beat the reply: different connections) and asks
`logs {corr, kind_prefix: "transition."}` every 2 s; a new `Generation` ends it as `failed:player restarted`.
`SwitchAndWait` returns `handoff` | `cancelled:…` | `failed:…` | `unreachable` | `caller-cancelled`.

Outbox drain (`DrainOutbox`, on every subscribe ack, one at a time): `outbox.read` page by page, each entry to
`OutboxEvent` in seq order, then `outbox.ack`. A handler that throws (its fact isn't saved: an index that can't be read
or written) stops no other fact, only the ack, which covers what came before the first such entry; the next subscription
reads it and all after it again, so a repeat must show nothing: a scene already marked, gone, or whose mark the user
cleared since (`LibMeta.CrashClearedAt` against the entry's `t_wall`) is passed over, and so is a break older than the
item's own folder or link (`LibraryStore.MadeAfter`: the name is another copy's now). A mark that can't be saved holds in
memory for the run (`LibraryService.MarkCrashed`) and is told at once. "Gone" needs a library that is there: one on a
drive that isn't mounted saves nothing and its entries stay. Live events are acked only as an
unbroken run after the last ack (`AdvanceAcked`), so a store still running holds later acks back. No handler hooked →
no drain (an ack would lose them), which is why `Sync` calls `Hook()` first.

## Auto-mute

`AudioMonitor.ReconcileEngine` (serve start, an AutoMute setting, every 10 s) asks the player for the `automute`
capability on a client of its own (`AudioMonitor._probe`, `AutoSpawn = false`): on the shared client its `hello`
raced a restart's reapply from the timer thread, and its timeout on a player busy quitting opened the shared breaker.
Capable → the monitor stops and settings go to the player; otherwise `AudioMonitor` runs while `serve` does.
`toggle-mute` while auto-muted sends `automute.release`. `OwnStreamFilter` matches our streams from their first event
(classify, then count: counting a stream's level first muted our own switches).

## Debugging and tests

Logs and queries: the skill `player-debug` (the adapter log writes identical lines ≤ once per 10 s).
`scripts/test-liascape-player-adapter.sh` runs the real backend over HTTP against a private headless player
(`--clock real --ao null`), hermetic and offline; it aborts unless `/player-engine` says the player is `available`,
every player it starts runs the backend's own binary path (so the upgrade check never replaces it under the script),
and converging state is polled to a deadline. `LIASCAPE_IT_AUTOMUTE_ENGINE=audiomonitor` runs the auto-mute section
on the old engine. `player-selftest`: pure tables, the queue behind a slow command, then a round trip against a
private supervised player (the spawned process is the supervisor, so `hello.pid` differs from it).
