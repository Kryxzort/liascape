#!/usr/bin/env bash
# Hermetic test of the UI matrix's failure recorder (app/shell/failure-recorder.js): a cell that fails on purpose
# (probe-matrix.js `mx:recFail`, present only with LIASCAPE_MATRIX_TEST_FAIL=1) must leave, in <out>/failures/<cell>/,
# the last 20 actions (not the 25 waits and the first evaluation before them), the console's error, the page request that
# answered 404, a screenshot and the DOM, with the API token in none of them; its passing neighbour `mx:recPass` leaves
# nothing and the run's cells.jsonl names the failure's folder.
# Usage: bash scripts/test-failure-recorder.sh [--no-build]   Needs what test-ui-matrix.sh needs (the devShell).
# LIASCAPE_KEEP_TMP=1 keeps the temp folder. Last line `RESULT pass=N fail=M`.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"
. "$ROOT/scripts/test-lock.sh" # one heavy test run at a time on this machine
BUILD=1; [ "${1:-}" = --no-build ] && BUILD=0
T=$(lp_tmp_make liascape-mxrec)
cleanup() { rc=$?; trap - EXIT INT TERM HUP; lp_tmp_done "$T" /tmp/liascape-mxrec- "$rc"; }
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
pass=0; fail=0
# a leaked line as a message: the value after `token=` never shown
mask_leak() { head -n "${1:-3}" | sed -E 's/token=[A-Za-z0-9_-]+/token=…/g' | cut -c1-200; }
check() { if [ "$2" = 0 ]; then pass=$((pass + 1)); echo "PASS $1"; else fail=$((fail + 1)); echo "FAIL $1${3:+ — $3}"; fi; }

# the message of a failed token check shows no token (a made-up one here)
shown=$(echo 'a.json:x GET /p?token=AbC123_-xyz987654&q=1' | mask_leak 3)
check "a leaked line is shown with its token masked" "$(case $shown in *AbC123*) echo 1 ;; *token=…*) echo 0 ;; *) echo 1 ;; esac)" "$shown"

if [ $BUILD = 1 ]; then
  echo "== build"
  (cd "$ROOT" && env -u LD_LIBRARY_PATH cargo build -q --manifest-path src/player/Cargo.toml) || { echo "cargo build failed"; exit 2; }
  dotnet build "$ROOT/src/backend" -nologo -v q >/dev/null || { echo "dotnet build failed"; exit 2; }
fi
(cd "$ROOT/app/ui" && node node_modules/vite/bin/vite.js build --outDir "$T/ui" --emptyOutDir --logLevel error) || { echo "vite build failed"; exit 2; }

# listing a probe's cells (app/shell/list-cells.js, the landing's counter) runs no recorder and writes nothing
for pr in probe-sidebar probe-settings probe-expert probe-libops probe-cardpreview; do
  LIASCAPE_OUT="$T/list-out" node "$ROOT/app/shell/list-cells.js" "$ROOT/app/shell/$pr.js" 2>/dev/null | jq -e 'length > 0' >/dev/null 2>&1; check "$pr.js lists its cells with the recorder hooked in" $?
done
check "listing wrote no failures folder" "$([ ! -e "$T/list-out" ] && echo 0 || echo 1)"

OUT=$T/out
env -u LIASCAPE_TEST_LOCK_HELD LIASCAPE_TEST_LOCK="$T/lock" LIASCAPE_MATRIX_TEST_FAIL=1 LIASCAPE_MATRIX_OUT="$OUT" \
  bash "$ROOT/scripts/test-ui-matrix.sh" --no-build --ui-dir "$T/ui" --jobs 1 --only 'idle × mx:rec' >"$T/run.log" 2>&1
rc=$?
tail -12 "$T/run.log"
F=$OUT/failures/idle_mx_recFail
P=$OUT/failures/idle_mx_recPass

check "the run failed on the deliberate failure" "$([ $rc = 1 ] && echo 0 || echo 1)" "exit $rc"
jq -e 'select(.control == "mx:recPass") | .result == "PASS"' "$OUT/cells.jsonl" >/dev/null 2>&1; check "the passing neighbour passed" $?
[ -d "$OUT/failures" ] && ls "$F" >/dev/null 2>&1; check "the failed cell has a folder" $?
for f in actions.json console.log network.json screen.png dom.html summary.json; do
  [ -s "$F/$f" ]; check "failures/idle_mx_recFail/$f exists" $?
done
check "a passing cell writes nothing" "$([ ! -e "$P" ] && echo 0 || echo 1)"
jq -e 'length == 20' "$F/actions.json" >/dev/null 2>&1; check "actions.json keeps the last 20 actions" $?
jq -e 'map(.what) | any(test("__recFirst")) | not' "$F/actions.json" >/dev/null 2>&1; check "the first action fell off the ring" $?
jq -e 'map(.what) | any(test("no-such-recorder-path"))' "$F/actions.json" >/dev/null 2>&1; check "the 404 request is among the actions" $?
jq -e 'all(.[]; has("t") and has("ms") and (.kind | length > 0))' "$F/actions.json" >/dev/null 2>&1; check "each action has its time, duration and kind" $?
grep -q "recorder marker: the page complained" "$F/console.log" 2>/dev/null; check "console.log has the page's console.error" $?
jq -e 'any(.[]; .status == 404 and (.url | test("no-such-recorder-path")))' "$F/network.json" >/dev/null 2>&1; check "network.json has the 404 request" $?
head -c 8 "$F/screen.png" 2>/dev/null | od -An -c | grep -q "P   N   G"; check "screen.png is a PNG" $?
grep -q "<html" "$F/dom.html" 2>/dev/null && grep -q 'class="app"' "$F/dom.html"; check "dom.html is the page's document" $?
leaked=$(grep -raoE '.{0,30}token=[A-Za-z0-9_-]{8,}' "$F" 2>/dev/null | grep -v 'token=REDACTED$'); check "the API token is in no saved file" "$([ -z "$leaked" ] && echo 0 || echo 1)" "$(echo "$leaked" | mask_leak 3)"
grep -rqa "token=REDACTED" "$F/network.json"; check "network.json shows the address with the token blanked" $?
jq -e 'select(.control == "mx:recFail") | .result == "FAIL"' "$OUT/cells.jsonl" >/dev/null 2>&1; check "the guard cell reached its deliberate check (FAIL, not ERROR)" $?
leaked=$(grep -raoE '.{0,30}token=[A-Za-z0-9_-]{8,}' "$OUT/cells.jsonl" "$T/run.log" 2>/dev/null | grep -v 'token=REDACTED$'); check "the API token is in neither cells.jsonl nor the run's log" "$([ -z "$leaked" ] && echo 0 || echo 1)" "$(echo "$leaked" | mask_leak 3)"
jq -e 'select(.control == "mx:recFail") | .violations | any(test("TOKEN VISIBLE")) | not' "$OUT/cells.jsonl" >/dev/null 2>&1; check "the page shows no API token, so screen.png cannot" $?
jq -e 'select(.control == "mx:recFail") | .failure == "failures/idle_mx_recFail"' "$OUT/cells.jsonl" >/dev/null 2>&1; check "cells.jsonl names the failure's folder" $?

# a probe's own diagnostic lines (probe-sidebar prints the address of the tile a pick shows, which carries the token) leave it out of
# the run's log too: one sidebar cell that prints one, its whole log scanned
OUT2=$T/out2
env -u LIASCAPE_TEST_LOCK_HELD LIASCAPE_TEST_LOCK="$T/lock" LIASCAPE_MATRIX_OUT="$OUT2" \
  bash "$ROOT/scripts/test-ui-matrix.sh" --no-build --ui-dir "$T/ui" --jobs 1 --probe probe-sidebar.js --only '^lib:sceneFile:pick$' >"$T/run2.log" 2>&1
grep -q '^PASS  lib:sceneFile:pick$' "$T/run2.log"; check "the sidebar probe's pick cell ran and passed" $?
grep -q 'picked: .*img' "$T/run2.log"; check "its log carries the diagnostic line with the tile's address" $?
leaked=$(grep -aoE '.{0,30}token=[A-Za-z0-9_-]{8,}' "$T/run2.log" 2>/dev/null | grep -v 'token=REDACTED$'); check "the API token is in no line of the probe's run log" "$([ -z "$leaked" ] && echo 0 || echo 1)" "$(echo "$leaked" | mask_leak 2)"

echo "RESULT pass=$pass fail=$fail"
[ "$fail" = 0 ]
