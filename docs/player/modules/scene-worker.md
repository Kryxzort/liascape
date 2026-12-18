# Scene worker: protocol and process lifecycle

Covers `src/player/src/worker/` (`proto.rs`, `mod.rs`, `reap`) and the process side of
`src/player/src/bin/liascape-scene-worker/` (`main.rs`). Rules: `.claude/rules/player/scenes.md` § Protocol,
§ Worker host lifecycle; `.claude/rules/player/scene-lwe.md`. Siblings: [scene-frame-transport.md](scene-frame-transport.md),
[scene-source.md](scene-source.md), [scene-crash-policy.md](scene-crash-policy.md),
[scene-lwe-core.md](scene-lwe-core.md), [scene-audio.md](scene-audio.md), [scene-loudness.md](scene-loudness.md),
[scene-gpu-budget.md](scene-gpu-budget.md). Measurements: `docs/player/spikes/dmabuf.md`.

A Wallpaper Engine scene renders in its own `liascape-scene-worker` process — one per scene source, shared by every
output showing it. The compositor drives it over a socket and samples its dmabuf frames, so LWE's crashes, hangs and
GPU resets stay out of the compositor.

## Protocol (`worker/proto.rs`)

One JSON object per `SOCK_SEQPACKET` datagram (≤ `MAX_MSG`, 64 KiB), fds on the same datagram via `SCM_RIGHTS`
(≤ `MAX_FDS`, 8), internally tagged by `msg`. `Hello {protocol, pid, features, sync}` comes first; the host answers
with `Start`. Scene time `t` in `Tick`/`Frame` is the compositor's scene clock. `Tick.input` carries the visualiser's
system audio since the last tick (stereo s16, base64). `AudioRoute` is `"null" | "default" | {"device": …}`; a dmabuf
`modifier` is an exact u64. `send` refuses oversize; a gone peer is `EPIPE`, never SIGPIPE. Received fds are `CLOEXEC`.

## `WorkerHost` (`worker/mod.rs`)

States: `Starting` (no `Hello`) → `Running` → on a crash `Restarting {attempt}` → `Running`, or `Broken`, or
`Stopped`. `poll(now)` never blocks: it reads only what epoll says is readable, runs the heartbeat, reaps and
restarts; `waitpid` runs every poll only once the worker is ending, else every `REAP_CHECK` (100 ms).

- **Spawn** is `posix_spawn` (`CLONE_VM|CLONE_VFORK`: no page-table copy, but the caller waits for the child's
  `execve`, 0.2–0.7 ms): a scene's first start runs on the loop, a crash restart's on `lia-worker-spawn` (a thread that never
  exits, for `PR_SET_PDEATHSIG`), so the reaping tick carries no spawn. `poll` emits `Restarted` once the start is done (an eventfd in the host's epoll wakes it) and returns before
  reading the new worker, so the resume position is set before its `Hello`. A start past the hello timeout is tried
  once more, on a fresh thread if this one is stuck in an `execve`, then `Broken`; never a spawn on the loop. The child gets the socket at fd 3,
  stdout+stderr on one pipe (the log tail), stdin `/dev/null`; the parent's copies are renumbered ≥ 10 first so no `dup2`
  overwrites another's source.
- **`wake_fd()`** is an epoll fd over the current socket and pipe: a dup of the old socket would read EOF forever
  after a restart.
- **Crash** = socket EOF or the process gone; a process that closed its socket but lives on is SIGKILLed after 1 s.
  On reap the output is drained to EOF (so the crash's last stderr lines make the record), then the budget (3 per
  sliding 60 s) admits a respawn with the last `Start` at the resume position, or the source breaks
  ([scene-crash-policy.md](scene-crash-policy.md)).
- **Folding.** The live-change messages are recorded even while connected and folded into the restart's `Start`
  (the list: the rule). Other messages while not connected are `NotConnected`; the caller re-sends gains and the
  pointer after the new worker's `Ready`. `WouldBlock` = the worker isn't reading. A fatal `error` (no GPU, load or
  build failed, another `protocol`) leaves the worker idle until `quit`.
- **`stop()`/`Drop`** send `quit` and hand the pid to the `lia-worker-reap` thread (started on demand), which
  SIGKILLs at `STOP_GRACE` (500 ms). `stop` drains the pipe first so a fatal error's own stderr line stays in the
  tail, then closes it. The reaper keeps each ending (`reap::ended`); a death by a signal it didn't send is a crash
  in the worker's teardown (`worker.exit_crash`; else only the kernel log has it). `kill_for_restart(why)`
  SIGKILLs a live worker as a crash with `why` leading the record's reason.
- **Log tail:** the last `LOG_TAIL` (50) lines of output and `log` messages across restarts, with a marker line
  between processes (the `workers` probe's `log_tail`).
- **Crash record** `<state>/crashes/<scene-id>-<unix_ms>.json` (temp + rename): source id, path, reason,
  signal/code, restarts, uptime, log tail; the oldest beyond `MAX_CRASH_RECORDS` (20) are removed.

## The spare worker (`worker/spare.rs`)

`player.scene_spare` keeps one worker started ahead of time (`WorkerHost::spawn_spare`: no scene, so no `--preload`;
state `Spare`), its context up after `Hello`, so a scene's spawn takes it (`Spare::take` → `WorkerHost::adopt`: the
scene's spec, the `Start` sent at once, the `Hello` replayed to the source, the start's grace timed from the adoption)
instead of paying exec + link + EGL. The pool lives in `SourceHost` and runs each `sync` (at most every 20 ms):

- **When.** Only while scenes are in use: while a rotation can still play a scene item (`Programs::rotation_scenes`:
  an item's `kind` prop, else the program's `defaults`, is `scene`, not skipped or broken); or from the first scene
  worker of the run until `stop`, or until no scene source was hosted for 30 min. A rotation that holds no scene ends
  it as soon as no scene shows (it knows none comes); with no rotation the 30 min stand. A player that only plays
  videos never starts one. Off, no worker binary or WE assets, or the low-VRAM `stop` hold → reaped at once.
- **Refill.** A spare starts (after a take: is replaced) once nothing competes with its start: 2 s after a take, no
  scene loading, no async open, no video before its first frame, no transition in flight (the spare's EGL setup is
  CPU and driver time the picture being waited for would share). At player start that is once the restore shows.
- **Launch.** A spare serves only a scene launched the same way (binary, args, environment: `sources::scene::launch_for`, the
  same helpers `SceneSource::open` uses). A change of it reaps the spare at once, so no scene ever starts in a stale
  one. The scene fonts are no launch input (they come with the binary and the compositor's environment).
- **Failure.** A spare that dies, hangs (its heartbeat runs as for any worker) or reports a fatal error is no crash:
  `Exited` only, no restart, no budget, no record, no scene touched; the next starts after 5 s, doubling to 5 min
  while failures continue. Once adopted it is the scene's own worker: its crash restarts through that scene's budget.
  Crash restarts spawn their own process. Until its `Ready` an adopted spare's load is watched: a process with no CPU
  time, page fault or IO wait for one hang timeout (a load works the whole time) is SIGKILLed for a fresh worker that
  loads from scratch, no crash (no budget, record, `Exited` or preview), once per adoption (`worker.spare_dropped`
  with why and the main thread's wchan). A supervisor restart keeps `player.scene_spare` (snapshot) and starts a new
  spare once the restore shows.
- **Seen in** the `workers` probe's `spare` (state `spare` | `none` with `why`), the source's `spares_taken`, and the
  `worker.spare_*` / `worker.adopted` events. Test timing: `LIASCAPE_PLAYER_SPARE_TIMING=<refill>,<idle>,<retry>,<retry_max>` (ms).

Measured (`scene_load.py --spare`, release, medians): an apply 65–135 ms sooner warm, 70–215 cold; the waiting spare holds ~61 MiB PSS and 3 MiB VRAM.

## The prewarm (`worker/prewarm.rs`)

A scene's first-ever load does all its shader work: the core's text passes and glslang + SPIRV-Cross (kept in the
core's text cache) and NVIDIA's compile and link (its disk cache). Measured (`scene_load.py --keep-pages
--cold-caches both,nv,lwe`, medians over three scenes): warm 375–459 ms, first-ever 661–818; NVIDIA's part
98–210, the core's 81–136. A driver update
empties NVIDIA's part again.

So `SourceHost` keeps a `Prewarm` beside the spare: each scene item of the running rotations
(`Programs::scene_jobs`, as the scene it loads, with its `scene_props`) and each `scene.prewarm` is asked for once
per run (the backend's: its newest scenes at each new player, each that lands), and one at a
time a `liascape-scene-worker --prewarm` builds it offscreen (nice 19, the worker's
low-priority context, the first frame into 1×1) and exits; the scene's first apply is then warm. It starts only
under the spare's "nothing competes" (2 s), with scenes playable, neither the low-VRAM hold nor its switch on,
the player not paused (a fullscreen game too) and no system battery draining; one running when that stops
holding is SIGKILLed and asked again first, one past 120 s is killed and failed. No failure is a crash. A build holds
its scene's textures until it exits (right after its line): one starts only when the low-VRAM guard's newest
reading has free VRAM, less the guard's reserve, of at least the scene's need (the most its worker was measured at,
else the guard's 1024 MiB guess for a scene) + 512 MiB; the guard samples while a prewarm waits, and a job that
doesn't fit goes to the back. No reading (no probe, a stale one, the stepped clock): none starts.

The worker leaves a warm mark (`scene/warm.rs`, `<lwe-shaders>/warm/`) after every load and prewarm, keyed by the
core library, the NVIDIA module's version, the driver's cache variables, the scene's files, WE's shaders folder and
the user properties; a prewarm that finds its mark ends before any GL work, so a restart re-asking costs a process
start. Events `worker.prewarm_started|done|failed|stopped`, the `workers` probe's `prewarm`, `LIASCAPE_PLAYER_PREWARM_TIMING=<settle>,<limit>`
(ms, tests).

## The heartbeat

Every `Tick` (answered by any `Frame` with `seq` ≥ it) and `Ping` is recorded; the oldest unanswered one older than
the hang timeout (`HANG_TIMEOUT` 2 s, `LIASCAPE_SCENE_WORKER_HANG_MS`) → SIGKILL + `Hung`. With no ticks flowing a
`Ping` goes every `hang_timeout / 2` (so a hang shows within 1.5 × the timeout), counted from the last tick or ping
sent — other traffic never postpones it. No `Hello` within `HELLO_TIMEOUT` (5 s) is a hang too. Until its first
`Frame` a worker is still starting, and a late `Hello` or answer is no hang while it moves (`/proc/<pid>/stat`) within
the last third of the bound it is late for: before `Hello` its CPU time or major page faults advanced or it sat in IO
wait (`D`); after it only paging in counts (major faults, `D`), since CPU work then is a load the worker's protocol
thread covers itself (`LoadGate`, its own cap) and a renderer spinning without answering is hung. All of it up to
`HELLO_TIMEOUT_MAX_FACTOR` (10) × `HELLO_TIMEOUT` from its spawn (50 s, as long as the transition recipe waits for a
loading B).

"Hung" means the worker is the reason no frame comes, so two waits don't count:

- **Starved of slots.** The host tracks the worker's ring and the slots it holds (named by a `Frame`, not yet
  released). Holding every slot, the worker can't render — its outstanding ticks are re-stamped each poll and its
  liveness is the ping (the idle renderer answers it, and checks the GPU reset status on it). Bounded at
  `STARVE_LIMIT_FACTOR` (5) × the timeout: slots that never come back (a fence that never signals) are recovered by a
  restart's fresh ring.
- **The host's own stall.** A gap between two polls longer than `hang_timeout / 2` means the compositor didn't run
  (blocked in the driver, e.g. NVIDIA's VRAM save around a suspend took ~6.4 s): every outstanding tick, ping and
  pending `Hello` gets a fresh timeout from that poll (`worker.host_stalled`). Suspend time itself never counts
  (`CLOCK_MONOTONIC` stops in S3).

## The worker binary

`liascape-scene-worker --fd N --parent-pid P [--stub]`. The PDEATHSIG / `getppid` / `RLIMIT_CORE` start and the
`CLOEXEC` socket are the rule's (`.claude/rules/player/scenes.md` § Worker host lifecycle): the parent may die before
the prctl, an LWE crash must never reach systemd-coredump or a crash dialog, and EOF is the crash signal.

- **Threads.** The renderer (main thread: GL, ring, LWE), `lia-scene-proto` (reads the socket, hands messages over a
  channel), `lia-scene-audio` (only for a scene with sound, [scene-audio.md](scene-audio.md)), `lia-scene-media`
  (MPRIS for scenes that use media events). While the renderer is inside a load + build (`LoadGate`; a cold build
  took up to 2.8 s, a heavy scene's ~5 s of CPU) the protocol thread answers pings itself, bounded by
  `LIASCAPE_SCENE_LOAD_TIMEOUT_MS` (30 s). Past the bound a load that still makes progress — the renderer thread's
  CPU time (`/proc/self/task/<tid>/schedstat`) advanced within the last third of the bound — stays covered, up to
  `LOAD_TIMEOUT_MAX_FACTOR` (4) × the bound (a saturated machine queues LWE's one-thread build: 6.3 s quiet, 21–28 s
  at 3–5 runnable threads per CPU; a deadlocked load sleeps, so its CPU time stops). A `Quit`
  or EOF during a load `_exit(0)`s at once; `Resize`/`Pointer`/`SetProperty` queue and apply after it.
- **Preload.** For a real scene the host adds `--preload <scene> --preload-assets <dir> [--preload-steam <dir>]`
  (`worker::preload_args`, from the `Start` it will send) and the worker loads the project (folder check, LWE
  context + `project.json` + the scene's parse, no GL) on `lia-scene-preload` while the renderer sets EGL up. The
  `Start` stays the authority: `start_lwe` takes the preload only when its path, assets and Steam dir match, else
  drops it and loads again; a preload's error is the load's error. While the renderer waits for it the `LoadGate`
  watches the preload thread's CPU time. Nothing thread-bound exists before the build: LWE's thread-locals live
  inside one parser call, and the QuickJS runtime and every GL object come with `first_render` on the renderer.
- **Ending.** With a scene possibly live every exit is `_exit` (`Quit`, EOF, lost context, any panic): `exit` runs
  NVIDIA's EGL and libcuda exit handlers under LWE's still-decoding video threads, which segfault. `eprintln!` panics
  once `stop` closed the pipe, hence `elog!`.
- **`--stub`** (tests, no GPU) answers pings and ticks with fd-less frames and is scripted by
  `LIASCAPE_SCENE_WORKER_TEST` (`crash_after_ms`, `hang_after_ms`, `ring:N` for slot starvation, `freeze_after_ms`
  + `freeze_ms`, `exit_code`, `ignore_quit`, `spam_stderr`). Without `--stub`, a folder holding
  `liascape-synthetic.json` plays the synthetic renderer when `LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES=1`
  (`scene::synthetic::SyntheticSpec`: patterns, `gpu_work`, tones, `load_ms`, `fail`, `gpu_stall`,
  `context_lost_after_ms`); `tests/common::synthetic_scene` writes such a folder.
- **Build.** Without feature `lwe` (`--no-default-features`, `install.sh --no-scenes`) it runs the stub and the
  synthetic renderer only. `paths::scene_worker_bin()` = `$LIASCAPE_SCENE_WORKER_BIN` (if it names a file) → next to
  `/proc/self/exe` → `PATH`.
