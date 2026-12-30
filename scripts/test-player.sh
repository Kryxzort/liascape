#!/usr/bin/env bash
# The player's tests (`cargo nextest run`, in the dev shell, under the machine's test lock) with what nextest can't say: a
# timing test that found the machine busy (scripts/when-quiet.sh), or one that needs real-time when rtkit has no place free
# (tests/common/pw.rs rtkit_full), is SKIPPED FOR LOAD, named at the end, and the run is
# INCOMPLETE, never a pass.
#   bash scripts/test-player.sh [--nightly] [nextest arguments…]      e.g. --test api, -E 'test(=name)'
#     --nightly: the tests that failed and passed on their retry go into the flake log (scripts/flake-log.sh)
# Summary line: PLAYER ok | PLAYER INCOMPLETE … | PLAYER FAILED …. Exit: 0 all ran and passed, 75 passed but some were skipped
# for load, else nextest's. LIASCAPE_PLAYER_TEST_CMD: the command instead of nextest (tests). Guard: scripts/test-when-quiet.sh
# The system SSD's gate (scripts/test-lock.sh lt_thermal_wait) sits between tests too, not only at the lock: nextest's
# slow-timeout counts everything inside a test's process, a run-wrapper's wait included (300 s, then the test is killed as
# hung), and it can't pause scheduling without stopping the tests already running. So the suite runs as a build
# (`--no-run`), then LIASCAPE_PLAYER_BATCHES (default 6) nextest runs of `--partition count:k/N` (each test binary's tests
# split N ways: together every selected test, once), the gate before each. Each batch is a whole nextest run with the
# profile's retries, FLAKY lines, serial group and timing tests (last and alone in their batch); a failing batch doesn't
# stop the later ones (fail-fast is off), a build or setup error does; every batch empty is nextest's exit 4. One nextest
# run instead: a --partition / --no-run of the caller's, LIASCAPE_PLAYER_BATCHES=1, or LIASCAPE_TEST_THERMAL=0.
# Guard: scripts/test-lock-thermal.sh
set -u
. "$(dirname "${BASH_SOURCE[0]}")/test-lock.sh" # one heavy test run at a time on this machine
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"
T=$(lp_tmp_make liascape-pr)   # short: the tests' unix sockets live under it (< 108 bytes)
trap 'rc=$?; trap - EXIT; lp_tmp_done "$T" liascape-pr- "$([ "$rc" = 75 ] && echo 0 || echo "$rc")"' EXIT
# the tests' own temp roots (src/player/src/test_tmp.rs: <TMPDIR>/lpt-<pid>, their HOMEs, sockets, snapshots) go in it
# too: in RAM with the run's scratch, and gone with it when a killed test leaves its root behind. Set again inside the dev
# shell, whose own TMPDIR (a nix-shell.* folder) would add 17 bytes to every socket path.
export TMPDIR=$T
nightly=0; [ "${1:-}" = --nightly ] && { nightly=1; shift; }
cmd=(env -u LD_LIBRARY_PATH nix develop "$ROOT" -c env TMPDIR="$T" cargo nextest run --manifest-path "$ROOT/src/player/Cargo.toml")
[ -z "${LIASCAPE_PLAYER_TEST_CMD:-}" ] || cmd=("$LIASCAPE_PLAYER_TEST_CMD")
# The tests' private PipeWire daemon (tests/common/pw.rs): the flake's test-pipewire, with upstream's fix for an async
# link's stale quantum (flake.nix, docs/decisions.md); the dev shell's own pipewire stays the plain one. Rooted beside
# the build so a garbage collection doesn't rebuild it for every run.
if [ -z "${LIASCAPE_PLAYER_TEST_CMD:-}" ] && [ -z "${LIASCAPE_TEST_PIPEWIRE:-}" ]; then
  mkdir -p "$ROOT/src/player/target"
  pw=$(env -u LD_LIBRARY_PATH nix build "$ROOT#test-pipewire.out" --out-link "$ROOT/src/player/target/test-pipewire" \
    --print-out-paths) || { echo "PLAYER FAILED: the tests' PipeWire (flake test-pipewire) didn't build"; exit 1; }
  export LIASCAPE_TEST_PIPEWIRE=$pw/bin/pipewire
  echo "the tests' PipeWire: $LIASCAPE_TEST_PIPEWIRE ($("$LIASCAPE_TEST_PIPEWIRE" --version | tail -1))"
fi
export LIASCAPE_LOAD_SKIPS=$T/skips
batches=${LIASCAPE_PLAYER_BATCHES:-6}
case $batches in ''|*[!0-9]*) batches=0 ;; *) batches=$((10#$batches)) ;; esac   # 03 is 3: compared as text below
[ "$batches" -gt 0 ] || { echo "LIASCAPE_PLAYER_BATCHES wants a positive number"; exit 2; }
[ "${LIASCAPE_TEST_THERMAL:-1}" = 0 ] && batches=1
for a in "$@"; do case $a in --) break ;; --partition|--partition=*|--no-run) batches=1 ;; esac; done
: > "$T/nextest.out"
if [ "$batches" = 1 ]; then
  "${cmd[@]}" "$@" 2>&1 | tee -a "$T/nextest.out"; rc=${PIPESTATUS[0]}
else
  # the build: nextest refuses --no-run beside some run-only arguments (--max-fail), and then batch 1 builds instead
  "${cmd[@]}" --no-run "$@" 2>&1 | tee -a "$T/nextest.out"; rc=${PIPESTATUS[0]}
  [ "$rc" = 2 ] && rc=0
  empty=0 k=0
  while [ "$rc" = 0 ] || [ "$rc" = 100 ]; do
    k=$((k + 1)); [ "$k" -le "$batches" ] || break
    lt_thermal_wait "the player suite's batch $k of $batches"
    echo "== player tests, batch $k of $batches"
    # an empty batch is no error of the run's: nextest's own "no tests to run" lines go, the run's last line says it
    "${cmd[@]}" --partition "count:$k/$batches" "$@" 2>&1 | sed -u '/^error: no tests to run$/d; /^(hint: use `--no-tests` to customize)$/d' \
      | tee -a "$T/nextest.out"; b=${PIPESTATUS[0]}
    case $b in
      0) ;;
      4) empty=$((empty + 1)); echo "== batch $k of $batches: none of the selected tests fell in it" ;;
      100) [ "$rc" = 0 ] && rc=100 ;;   # tests failed: the later batches still run, as in one run
      *) rc=$b ;;                       # a build or setup error: the next batch would fail the same way
    esac
  done
  [ "$rc" = 0 ] && [ "$empty" = "$batches" ] && { echo "error: no tests to run (none matched the filters given)"; rc=4; }
fi
# one id per run, the head in it: two nightly runs of one head (a day with nothing landed) are two runs to the log
if [ "$nightly" = 1 ]; then bash "$ROOT/scripts/flake-log.sh" nextest nightly "$(git -C "$ROOT" rev-parse --short=12 HEAD)@$(date +%FT%T)-$$" "$T/nextest.out"; fi
if [ -s "$T/skips" ]; then
  n=$(wc -l < "$T/skips")
  echo "SKIPPED FOR LOAD: $n timing test(s) the machine left unproven (nextest counts them as passed); run them once it is quiet or has what each names:"
  while IFS=$'\t' read -r t why; do echo "    $t — $why: bash scripts/test-player.sh -E 'test(=${t##* })'"; done < "$T/skips"
  if [ "$rc" = 0 ]; then echo "PLAYER INCOMPLETE skipped-for-load=$n"; exit 75; fi
  echo "PLAYER FAILED (exit $rc) skipped-for-load=$n"; exit "$rc"
fi
if [ "$rc" = 0 ]; then echo "PLAYER ok"; else echo "PLAYER FAILED (exit $rc)"; fi
exit "$rc"
