---
paths:
  - "scripts/test-*.sh"
  - "scripts/test-fixtures/**"
  - "scripts/matrix-cells-for.sh"
  - "app/shell/probe-*.js"
  - "src/player/tests/**"
  - "src/player/.config/nextest.toml"
  - "scripts/when-quiet.sh"
  - "scripts/flake-log.sh"
  - "scripts/edited-cells.py"
  - "src/backend/Player/LiascapePlayerSelfTest.cs"
  - "src/backend/Web/SteamSelfTest.cs"
  - "src/backend/Scrapers/ScraperSelfTest.cs"
---

# Writing, changing and fixing tests

Which suite covers what: `CLAUDE.md` § Verify your work. Probe and UI-matrix mechanics: `.claude/rules/ui/shell-and-probes.md`.
Hermetic setup (own HOME, backend, player, audio): `CLAUDE.md` § Hard rules.

## A check must be able to fail
- Show a new check RED before trusting it GREEN: run it on the code before the fix (`--ui-dir <older build>`, the
  previous commit in a `git worktree`, or the fix reverted locally). A check that never failed proves nothing.
- Guard against vacuous passes: when a cell can pass without exercising the behaviour (nothing switched, every random
  pick the same, the element off screen), detect it and fail with "… proved nothing". Make that guard right for every
  variant the cell runs (a resume-mode Play legitimately repeats the same item).
- Every new behaviour gets a guard; name it in the code comment above that behaviour (`Guard: <suite> <cell>`).

## Measure what the user sees
- Check the outcome, not a proxy: the arrow against the ring the eye compares, not the layout box; the frame count
  Chromium produced, not a timer's guess. A proxy drifts away from the look while the check stays green.
- When a visual's implementation changes (filter → box-shadow, an element becomes a pseudo-element), update its probe in
  the same commit; a probe still reading the old property fails for the wrong reason, or worse, passes.
- Set tolerances above the measurement's resolution: pixel reads are ±0.5 css px at any fractional position, timers jitter
  by a frame. Below that, the check fails or passes by where the layout happened to land.
- Express a smoothness budget in frames of the measured refresh rate, never a fixed 16 ms: the matrix's Xvfb runs at
  60 Hz, real monitors at 144–240 Hz (4.2 ms a frame). Sample the refresh first (a short rAF count), then judge.
- Measuring must not cause what it measures: a `requestAnimationFrame` meter forces a frame every refresh. Sample on
  demand, count callbacks, or read Chromium's own metrics (`Performance.getMetrics`, a trace).

## Performance: counts in the matrix, time on real hardware
- Gate performance in the UI matrix with refresh- and GPU-independent COUNTS (layers, forced layouts per frame, renders per
  interaction, rAF callbacks when idle): software GL on a 60 Hz Xvfb makes its milliseconds meaningless.
- Judge real smoothness with `scripts/bench-live-ui.mjs` on the running app: before and after a change, same scenario,
  same refresh rate, same build (Vite dev vs packaged), same tab. Report `overBudget` / `over2Frames`, not averages.
- Run both profiles: `--profile high` (this machine, its measured refresh) and `--profile typical` (CPU slowed 4×, judged at
  60 Hz — most users' screens on a weaker PC). A change that only helps one of them isn't done.

## Changing behaviour changes the test
- A deliberate behaviour change rewrites the old assertion to the new behaviour in the same commit; never delete it or
  loosen it into something that passes either way.
- Before changing a user-facing string, an error hint or a log line, grep the tests and probes for it: they assert on
  text (`tests/api.rs` hints, probe labels, `test-*.sh` output). Never trust "no test reads this" without the grep.
- A refactor must keep what an effect did on mount (an initial value, a first fetch); a test that only covers updates misses it.

## No network: a namespace and no name lookups
- A suite that isolates its network enters the namespace through `scripts/test-netns.sh` (`unshare -rnm bash
  "$ROOT/scripts/test-netns.sh" "$T" bash "${BASH_SOURCE[0]}"`), never a bare `unshare -rn`: glibc asks nscd's socket
  before its own resolver, and nscd answers from the host's network. Guards: `scripts/test-hermetic-dns.sh`; check-rules
  fails a script that skips it.
- Every suite that starts a backend or an Electron runs in it (check-rules fails one that doesn't): the backend's
  `LIASCAPE_TEST_NO_NETWORK` guard covers only its own connections, not Electron, ffmpeg, mpv or the player. A suite with
  Electron, or one whose processes must outlive a parent check, enters with `exec unshare -rnm bash …/test-netns.sh
  --own-uid …` after its build (the UI matrix's pattern): its own uid (Chromium won't run as root with its sandbox) and
  its own pid (the test lock's helper and the shards watch it); then `lp_netns_entered` and `lp_no_lookup`
  (`scripts/test-no-network.sh`) as its first check.

## Temp folders: in RAM, and a test leaves nothing behind
- A shell test makes its temp root with `T=$(lp_tmp_make liascape-<name>)` (`scripts/test-tmp.sh`, sourced first; never a
  bare `mktemp -d /tmp/…`) and calls `lp_tmp_done "$T" liascape-<name>- "$rc"` from the EXIT trap (`rc=$?` first). Rust
  suites get a per-process root from `src/player/src/test_tmp.rs` (`TMPDIR` moved into it before `main`, removed at exit; a
  new suite that makes temp files `mod`-includes it like `tests/common`); `scripts/test-player.sh` points `TMPDIR` into its
  own root. Never `trash` a temp folder: on `/tmp` it moves into `/tmp/.Trash-<uid>` on the same disk and frees nothing.
  Never a glob over `/tmp`; remove only the folder your own script made.
- That root is in `/dev/shm`, not on the system SSD (test IO heated it to 92 °C and froze the desktop):
  `LIASCAPE_TEST_SCRATCH=disk` moves a run to `/tmp`; a run puts at most `LIASCAPE_TEST_SCRATCH_CAP_MB` in RAM (default a
  quarter of MemAvailable, at most 4096 MB), goes to disk when `/dev/shm` has less free or is noexec, and is stopped
  (SIGTERM) past it. Build trees, downloads and installs stay on disk: `lp_tmp_make --disk …` (the AppImage's distro
  trees, an npm ci, a .NET probe build).
- Every exit removes it, a SIGKILL included: a guard beside the run removes a dead run's folders, and the next run reaps
  those of a run killed with its guard (a registry with each run's pid and start time). Guard: `scripts/test-scratch.sh`.
- `LIASCAPE_KEEP_TMP=1` keeps everything, on disk, and the last line says where (in every script's usage header).
- A failed shell run keeps only what a human reads (`*.log`, `*.png`, `*.jsonl`, `*.txt`) under `/tmp/liascape-fail-*` (the
  matrix: `/tmp/liascape-mx-last`) and prints the path on its last line. A run you own and no longer need: delete it.

## What runs when
- By day an agent runs only the cells its change touches, named (`--only '<cell>|<cell>'`, with `--probe <file>` for a
  probe's), or one suite or test: never a whole probe, the full matrix or the full player suite. Those are the nightly run's.
- The landing (`scripts/land-agent.sh`) runs the rest by day, in one run over 4 parallel stacks (`test-ui-matrix.sh --plan`):
  the `--changed` cells and the other probes' cells `scripts/matrix-cells-for.sh --probe-cells` names (the ones each changed
  file's arm names, all of a probe that alone guards a file whose arm names none, the ones an edited probe adds or edits);
  an edit to a probe never runs it whole. A sweep (set-up every cell names, edited in more than 4 probes or the same
  lines in two or more) runs each swept probe's first and last cells under `--skip-matrix`, its whole probes the
  nightly run's: the landing's last line names them, and a pushed one appends `<commit> <date> <probe,…>` to
  `<git common dir>/land-agent/sweeps`. Under `--skip-matrix` the run gets `LIASCAPE_LAND_CELL_BUDGET` seconds (600):
  what it hasn't finished then is left to the nightly the same way, with the cells that failed before the cut noted
  (only a failed cell the change edits stops it; `docs/decisions.md` § Spend minutes, not hours, verifying a day landing).
  A cell the branch adds or edits has to pass in that run, so make it pass after its neighbours, not only alone.
- The nightly run passes `--nightly` to every UI-matrix run (the full matrix, each probe): the motion-off judge
  (`app/shell/motion-off-judge.js`) watches every cell and probe-look's cells run; by day they never do (`--changed`
  refuses it, a probe run without it skips probe-look). A failure there becomes a fix item at the top of the morning's queue.
  Before bisecting a failed probe cell over the day's landings, read `<git common dir>/land-agent/sweeps`: a landing since
  the last green nightly that swept that probe or whose budget cut it (only some of its cells ran by day; one noting
  the failed cell before the cut first) is the first suspect, and the report names the probe and that landing's commit.
- A nightly run is green only when everything ran: a test skipped for load (`PLAYER INCOMPLETE`, exit 75) or a probe that
  ended early leaves it incomplete for those, and main doesn't move until they have passed.

## One heavy run at a time
- Every `scripts/test-*.sh` and `scripts/bench-live-ui.mjs` take the machine's test lock (`scripts/test-lock.sh`): a second
  run waits its turn and says who holds it. Run anything else heavy through it too: `bash scripts/test-lock.sh <command>`
  (`cargo test`, the on-machine batteries). Never work around it: overlapping runs make every count and timing meaningless.
- The lock also waits for the system SSD (the hottest NVMe sensor; thresholds and timings: `scripts/test-lock.sh`'s
  header): a run starts only once it is under 85 °C, waiting until it is under 78 °C however long that takes, and over
  78 °C a new holder first waits a cool-down gap after the last one. Mid-run only two runners ask again: the UI matrix
  (at most 2 stacks over 78 °C; every probe holds new cells the same way, `app/shell/thermal-gate.js`: a new probe's cell
  runner awaits `cellGate()` after its `--only` filter) and `scripts/test-player.sh` (nextest in batches with the gate
  between them, its header). Any other suite or command under the lock is checked once, at its start.
  Never check the temperature yourself or set `LIASCAPE_TEST_THERMAL=0` to skip it. Guard: `scripts/test-lock-thermal.sh`.
- Give every one-off script you run under the lock (a CDP driver, a bench) its own overall timeout that exits the process:
  a page replaced by hot reload leaves its promises pending forever, and it holds the lock (the wrapper's ceiling is 90 min).
- A perf or count failure seen while the machine was loaded (`uptime`'s load above the core count) proves nothing: rerun it
  under the lock before reporting it.
- A player test that judges wall-clock pacing goes in both lists of `src/player/.config/nextest.toml`: it runs last, alone,
  once fewer than a quarter of the cores (at least 2) are busy and `/`'s drive is busy under half the time (`scripts/when-quiet.sh`,
  measured from `/proc/stat` and `/proc/diskstats`, never the lagging load average or iowait; at most 2 min; its header has the measurement), else it is skipped for load by name; one that fails while
  others used the machine during its run is skipped the same way. Only a test seen failing for the machine belongs there.
  Guard: `scripts/test-when-quiet.sh`.
- The CPU gate can't see the GPU, and CPU load doesn't move a scene worker's rate: a player test whose rate another GPU
  client moves stays out of those lists, measures the GPU with a context of the worker's low priority (a default one
  isn't always kept waiting), and calls `tests/common::skip_for_load` only for frames the GPU explains; it reads frames
  back with a fence, never a waiting `glReadPixels` beside its tick loop. Example:
  `tests/scene.rs::transport_meets_the_spike_budget`.

- A test that needs real-time scheduling is skipped for load too when rtkit has no place free for the user, proven by
  `common::pw::skip_for_full_rtkit` (`.claude/rules/player/audio-bus.md`), never on a refusal alone.

## liascape-player tests (`src/player/tests/`)
- Set `RLIMIT_CORE` 1 on every process a test spawns (0 still runs systemd-coredump and pops crash dialogs), and put
  its sockets under `std::env::temp_dir()`, never `target/` (a Unix socket path must be < 108 bytes).
- One transition harness at a time (a process-wide lock): parallel 1080p decoders starve each other. Unit-test pure
  state-machine rules graph-only in `recipes/transition.rs`.
- Judge an audio hole only from a `scripts/test-player.sh` run: only it hands `tests/common/pw.rs` the patched daemon
  (`LIASCAPE_TEST_PIPEWIRE`, `docs/decisions.md` § Run the tests' private PipeWire with upstream's async-link fix until
  nixpkgs ships 1.6.12); a plain `cargo nextest` run uses PATH's PipeWire, whose stale quantum proves nothing.
- Bound a harness wait with `tick_until` / `Harness::within`, never an `h.now() < …` assert or a fixed 100 ms gap:
  neither counts the time a source is still coming up (`any_coming_up`), seconds per cold worker start on a busy box.
- Bound a spawned process's come-up (a `serve`, a supervisor's restarted child) with `src/player/tests/common/come_up.rs`
  `ComeUp::waiting`, never a fixed wall-clock wait: a cold debug start pages ~140 libraries in before `serve` runs.
  Guard: `src/player/tests/supervise.rs::come_up_waits_for_progress_not_for_a_stuck_start`.

## A red result
- Re-run only the failed cells, alone, on this tree AND on the previous build before deciding anything: fails on both =
  older than your change; fails only on yours = yours; passes alone = load flake (a run spreads its cells over parallel
  stacks), or order-dependent: rerun it after its stack's earlier cells (`--jobs 1 --only '<earlier>|<cell>'`). A cell sets
  up all it relies on (window, settings, panels) and passes alone too (probe-sidebar `lib:reflow`: the filter column it
  closes): a probe's cells land on stacks by name, so any of them may run after any subset of the ones before it.
- A load flake (failed in a run, passed again after the cells its stack ran before it) is logged: `land-agent.sh` and `test-player.sh --nightly` do it, a nightly
  matrix cell by hand (`bash scripts/flake-log.sh add nightly <head> <probe file> '<cell>'`; `list` shows all). One that
  fails under load in a second run gets its own `docs/TODO.md` item the same day: fix it, or delete it when it guards
  nothing a cheaper test doesn't. Never automatic, and nobody deletes one without that item.
- Find the cause before touching a threshold or a timeout. Never skip, delete or disable a failing check to get green.
- A failure that's real but not yours goes in `docs/TODO.md` with its cell name and cause; a cell whose expectation waits on
  an owner decision goes in `KNOWN` (`app/shell/probe-matrix.js`) with the reason, never silently.
- A mechanical change (comments, renames, moves) is proven by a mechanical check, not by tests alone: compare the
  comment-stripped code or the token stream before and after.
