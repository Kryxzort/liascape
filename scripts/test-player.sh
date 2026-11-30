#!/usr/bin/env bash
# The player's tests (`cargo nextest run`, in the dev shell, under the machine's test lock) with what nextest can't say: a
# timing test that found the machine busy (scripts/when-quiet.sh) is SKIPPED FOR LOAD, named at the end, and the run is
# INCOMPLETE, never a pass.
#   bash scripts/test-player.sh [--nightly] [nextest arguments…]      e.g. --test api, -E 'test(=name)'
#     --nightly: the tests that failed and passed on their retry go into the flake log (scripts/flake-log.sh)
# Summary line: PLAYER ok | PLAYER INCOMPLETE … | PLAYER FAILED …. Exit: 0 all ran and passed, 75 passed but some were skipped
# for load, else nextest's. LIASCAPE_PLAYER_TEST_CMD: the command instead of nextest (tests). Guard: scripts/test-when-quiet.sh
set -u
. "$(dirname "${BASH_SOURCE[0]}")/test-lock.sh" # one heavy test run at a time on this machine
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"
T=$(mktemp -d /tmp/liascape-player-run-XXXXXX)
trap 'rc=$?; trap - EXIT; lp_tmp_done "$T" /tmp/liascape-player-run- "$([ "$rc" = 75 ] && echo 0 || echo "$rc")"' EXIT
nightly=0; [ "${1:-}" = --nightly ] && { nightly=1; shift; }
cmd=(env -u LD_LIBRARY_PATH nix develop "$ROOT" -c cargo nextest run --manifest-path "$ROOT/src/player/Cargo.toml")
[ -z "${LIASCAPE_PLAYER_TEST_CMD:-}" ] || cmd=("$LIASCAPE_PLAYER_TEST_CMD")
export LIASCAPE_LOAD_SKIPS=$T/skips
"${cmd[@]}" "$@" 2>&1 | tee "$T/nextest.out"; rc=${PIPESTATUS[0]}
# one id per run, the head in it: two nightly runs of one head (a day with nothing landed) are two runs to the log
if [ "$nightly" = 1 ]; then bash "$ROOT/scripts/flake-log.sh" nextest nightly "$(git -C "$ROOT" rev-parse --short=12 HEAD)@$(date +%FT%T)-$$" "$T/nextest.out"; fi
if [ -s "$T/skips" ]; then
  n=$(wc -l < "$T/skips")
  echo "SKIPPED FOR LOAD: $n timing test(s) never ran (nextest counts them as passed); run them on a quiet machine:"
  while IFS=$'\t' read -r t why; do echo "    $t — $why: bash scripts/test-player.sh -E 'test(=${t##* })'"; done < "$T/skips"
  if [ "$rc" = 0 ]; then echo "PLAYER INCOMPLETE skipped-for-load=$n"; exit 75; fi
  echo "PLAYER FAILED (exit $rc) skipped-for-load=$n"; exit "$rc"
fi
if [ "$rc" = 0 ]; then echo "PLAYER ok"; else echo "PLAYER FAILED (exit $rc)"; fi
exit "$rc"
