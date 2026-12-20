#!/usr/bin/env bash
# Hermetic test of the UI matrix runner's limits (scripts/test-ui-matrix.sh): a cell that never answers (probe-matrix.js
# `mx:hang`, present only with LIASCAPE_MATRIX_TEST_HANG=1; its Electron ignores SIGTERM, as a wedged one can) must
# never hold a run, or the lock, for good. Cases, each on its own matrix stacks:
#   hang:    --jobs 2 over mx:hang, mx:passA, mx:passB (shard 0 runs mx:hang then mx:passB) with a 45 s cell limit → the
#            run reports `ERROR idle × mx:hang` with its log lines, mx:passB still runs and passes on the restarted
#            Electron, the run ends in time with a failure
#   ceiling: one stack, mx:hang, the cell limit out of reach and LIASCAPE_MATRIX_RUN_LIMIT short → the run ends at its
#            ceiling with an error naming it
#   term:    one stack, SIGTERM to the run while mx:hang runs → it ends within seconds (its Electron KILLed after 5 s)
#   kill:    one stack, SIGKILL to the run while mx:hang runs → the lock goes at once, the stack is reaped
#   budget:  a --plan of two entries (mx:passA; mx:hang, the cell limit out of reach) on 2 stacks with --budget 200 → the
#            first is judged as ever, the second cut (`=== CUT`, no failure: what the hung cell records on its way out
#            doesn't count), the run passes soon after the budget (scripts/land-agent.sh's day landing)
#   unstarted: the same plan the other way round (mx:hang; mx:passA) on one stack → the budget runs out before the second
#            starts: both cut, no error of the runner's own (an unset exit code, a missing cells.jsonl), the run passes
#   diagnostic: a stand-alone diagnostic (probe-polish.js: it takes a URL, reads no LIASCAPE_URL, prints no cells) as
#            --probe, and probe-dbg.js in a plan → each refused at once (exit 2) naming it, no stack started (it would
#            sit in an Electron that never opens a page until the run's ceiling)
#   startup: one stack whose Electron never opens a page and ignores SIGTERM (probe-matrix.js with
#            LIASCAPE_MATRIX_TEST_NOSTART=1), LIASCAPE_MATRIX_STARTUP_LIMIT=30, the ceiling out of reach → the stack ends
#            with an error naming it and its last log lines, its Electron KILLed, long before the ceiling; no Electron of
#            its network namespace runs app/shell's npm electron installer
#   lateup:  one stack, mx:lateUp (probe-matrix.js with LIASCAPE_MATRIX_TEST_LATEUP=1) loads app/shell/matrix-up.js again
#            after its window's page has loaded → it still writes its marker (a window that opens before the marker's
#            listener must not fail a healthy stack's start-up deadline)
# After each: the run's lock is free and no process of its stacks is left. The runs take a lock file of their own (this
# script holds the machine's), so "free" is checked on theirs.
# Usage: bash scripts/test-matrix-watchdog.sh [--no-build] [<case>…] (default every case)   Needs what test-ui-matrix.sh needs (the devShell).
# LIASCAPE_KEEP_TMP=1 keeps the temp folder. Last line `RESULT pass=N fail=M`.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"
. "$ROOT/scripts/test-lock.sh" # one heavy test run at a time on this machine
BUILD=1; [ "${1:-}" = --no-build ] && { BUILD=0; shift; }
CASES=" ${*:-hang ceiling term kill budget unstarted diagnostic startup lateup} "
want() { [[ "$CASES" = *" $1 "* ]]; }
T=$(lp_tmp_make liascape-mxwd)
RUNPID=""
# a case's run still going (it failed a check by not ending): TERM, KILL after 12 s, then everything any case's stacks
# started (they carry LIASCAPE_MATRIX_OUT under $T) — the runner under test may be what doesn't stop
stop_run() {
  local p
  if [ -n "$RUNPID" ] && kill -0 "$RUNPID" 2>/dev/null; then
    kill -TERM "$RUNPID"; for _ in $(seq 1 60); do kill -0 "$RUNPID" 2>/dev/null || break; sleep 0.2; done
    kill -KILL "$RUNPID" 2>/dev/null; wait "$RUNPID" 2>/dev/null
  fi
  RUNPID=""
  p=$(grep -lz "^LIASCAPE_MATRIX_OUT=$T/" /proc/[0-9]*/environ 2>/dev/null | cut -d/ -f3)
  if [ -n "$p" ]; then kill -TERM $p 2>/dev/null; kill -CONT $p 2>/dev/null; sleep 3; kill -KILL $p 2>/dev/null; fi
  return 0
}
cleanup() {
  rc=$?; trap - EXIT INT TERM HUP
  stop_run
  lp_tmp_done "$T" liascape-mxwd- "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
pass=0; fail=0
check() { if [ "$2" = 0 ]; then pass=$((pass + 1)); echo "PASS $1"; else fail=$((fail + 1)); echo "FAIL $1${3:+ — $3}"; fi; }

if [ $BUILD = 1 ]; then
  echo "== build"
  (cd "$ROOT" && env -u LD_LIBRARY_PATH cargo build -q --manifest-path src/player/Cargo.toml) || { echo "cargo build failed"; exit 2; }
  dotnet build "$ROOT/src/backend" -nologo -v q >/dev/null || { echo "dotnet build failed"; exit 2; }
fi
(cd "$ROOT/app/ui" && node node_modules/vite/bin/vite.js build --outDir "$T/ui" --emptyOutDir --logLevel error) || { echo "vite build failed"; exit 2; }

# a run of the matrix runner in the background: start_run <case> [VAR=value …] -- <its arguments>. Its own lock file, the
# test cells on, results under $T/<case>
start_run() {
  local name=$1 envs=(); shift
  stop_run
  while [ "$1" != -- ]; do envs+=("$1"); shift; done; shift
  mkdir -p "$T/$name"
  env -u LIASCAPE_TEST_LOCK_HELD LIASCAPE_TEST_LOCK="$T/$name/lock" LIASCAPE_MATRIX_TEST_HANG=1 LIASCAPE_MATRIX_OUT="$T/$name/out" "${envs[@]}" \
    bash "$ROOT/scripts/test-ui-matrix.sh" --no-build --ui-dir "$T/ui" "$@" >"$T/$name/run.log" 2>&1 &
  RUNPID=$!; T0=$(date +%s)
}
# waits up to $1 s for the run to end → its exit code in RC, its time in SECS (RC empty: still running after $1 s)
end_run() {
  RC=""
  for _ in $(seq 1 $(( $1 * 5 ))); do kill -0 "$RUNPID" 2>/dev/null || break; sleep 0.2; done
  if kill -0 "$RUNPID" 2>/dev/null; then SECS=$(( $(date +%s) - T0 )); return; fi
  wait "$RUNPID"; RC=$?; SECS=$(( $(date +%s) - T0 )); RUNPID=""
}
# the lock's helper lets go within half a second of its run ending: free within 2 s
lock_free() { for _ in $(seq 1 10); do flock -n "$T/$1/lock" true && return 0; sleep 0.2; done; return 1; }
# processes started for the case: every one of its stacks carries LIASCAPE_MATRIX_OUT (a shard's: <out>/shard-i)
leftovers() {
  local p
  for p in $(grep -lz "^LIASCAPE_MATRIX_OUT=$T/$1/out" /proc/[0-9]*/environ 2>/dev/null | cut -d/ -f3); do
    echo "$p $(tr '\0' ' ' 2>/dev/null < "/proc/$p/cmdline" | cut -c1-80)"
  done
}
# waits up to $2 s for case $1 to leave no process
no_leftovers() { for _ in $(seq 1 $(( $2 * 5 ))); do [ -z "$(leftovers "$1")" ] && return 0; sleep 0.2; done; return 1; }
# the network namespace case $1's run entered (scripts/test-netns.sh), waiting up to $2 s for it: every process the run
# starts stays in it, one its stack lost track of too
case_netns() {
  local me p n; me=$(readlink /proc/self/ns/net)
  for _ in $(seq 1 $(( $2 * 5 ))); do
    for p in $(grep -lz "^LIASCAPE_MATRIX_OUT=$T/$1/out" /proc/[0-9]*/environ 2>/dev/null | cut -d/ -f3); do
      n=$(readlink "/proc/$p/ns/net" 2>/dev/null) && [ "$n" != "$me" ] && { echo "$n"; return 0; }
    done
    sleep 0.2
  done
  return 1
}
# the pids in network namespace $1 (empty = none) whose command line contains $2
in_netns() {
  local p
  [ -n "$1" ] || return 0
  for p in /proc/[0-9]*; do
    [ "$(readlink "$p/ns/net" 2>/dev/null)" = "$1" ] && tr '\0' ' ' < "$p/cmdline" 2>/dev/null | grep -qF -- "$2" && echo "${p#/proc/}"
  done
  return 0
}
# waits up to $2 s for case $1's mx:hang to be running (its Electron ignoring SIGTERM from then on)
cell_started() { for _ in $(seq 1 $(( $2 * 5 ))); do [ -e "$T/$1/out/mx-hang.started" ] && return 0; sleep 0.2; done; return 1; }

if want hang; then
echo "== hang: --jobs 2, a 45 s cell limit (above the 20 s a cell's own page load may wait)"
start_run hang LIASCAPE_MATRIX_CELL_LIMIT=45 -- --jobs 2 --only 'idle × mx:'
end_run 400
L=$T/hang/run.log
check "hang: the run ended (in ${SECS} s, at most 400)" "$([ -n "$RC" ]; echo $?)"
check "hang: the run failed (exit $RC)" "$([ -n "$RC" ] && [ "$RC" != 0 ]; echo $?)"
check "hang: the shard names the cell as an ERROR" "$(grep -q '^\[0\] ERROR idle × mx:hang$' "$L"; echo $?)"
check "hang: with its last log lines" "$(grep -A3 '^\[0\] ERROR idle × mx:hang$' "$L" | grep -q 'last log lines:'; echo $?)"
check "hang: its Electron ignored TERM and was KILLed" "$(grep -q '^\[0\]         its Electron ignored TERM: KILLed after 5 s$' "$L"; echo $?)"
check "hang: the failures list names it" "$(grep -A1 '^== failures' "$L" | grep -q '^ERROR idle × mx:hang'; echo $?)"
check "hang: the cell after it on the same shard ran and passed" "$(grep -q '^\[0\] PASS  idle × mx:passB$' "$L"; echo $?)"
check "hang: the other shard's cell passed" "$(grep -q '^\[1\] PASS  idle × mx:passA$' "$L"; echo $?)"
check "hang: the summary counts one error, two passes" "$(grep -q '^MATRIX pass=2 fail=0 error=1 ' "$L"; echo $?)"
hung_ms=$(jq -r 'select(.control == "mx:hang") | .ms' "$T/hang/out/cells.jsonl" 2>/dev/null)
check "hang: cells.jsonl records it at the 45 s limit ($hung_ms ms)" "$([ "$hung_ms" = 45000 ]; echo $?)"
check "hang: the lock is free within 2 s" "$(lock_free hang; echo $?)"
check "hang: nothing of its stacks is left" "$(no_leftovers hang 10; echo $?)" "$(leftovers hang | head -3 | tr '\n' ';')"
fi

if want ceiling; then
echo "== ceiling: one stack, LIASCAPE_MATRIX_RUN_LIMIT=150, the cell limit out of reach"
start_run ceiling LIASCAPE_MATRIX_CELL_LIMIT=900 LIASCAPE_MATRIX_RUN_LIMIT=150 -- --jobs 1 --only 'idle × mx:hang'
end_run 240
check "ceiling: the run ended (in ${SECS} s; ceiling 150 s counted from its stack's start)" "$([ -n "$RC" ] && [ "$SECS" -lt 200 ]; echo $?)"
check "ceiling: exit 4 (exit $RC)" "$([ "$RC" = 4 ]; echo $?)"
check "ceiling: it says so" "$(grep -q '^ERROR: the run passed its ceiling of 150 s' "$T/ceiling/run.log"; echo $?)"
check "ceiling: the lock is free within 2 s" "$(lock_free ceiling; echo $?)"
check "ceiling: nothing of its stack is left" "$(no_leftovers ceiling 10; echo $?)" "$(leftovers ceiling | head -3 | tr '\n' ';')"
fi

for sig in TERM KILL; do
  c=$(echo "$sig" | tr A-Z a-z); want "$c" || continue
  echo "== $c: SIG$sig to a one-stack run inside mx:hang"
  start_run "$c" LIASCAPE_MATRIX_CELL_LIMIT=900 -- --jobs 1 --only 'idle × mx:hang'
  if ! cell_started "$c" 180; then check "$c: the stack reached its cell" 1 "$(tail -n 3 "$T/$c/run.log" | tr '\n' ';')"; continue; fi
  n=$(leftovers "$c" | wc -l)
  check "$c: its stack's processes are seen before the signal ($n; none would prove nothing)" "$([ "$n" -ge 4 ]; echo $?)"
  kill -"$sig" "$RUNPID"; T0=$(date +%s)
  end_run 30
  check "$c: the run ended (in ${SECS} s after SIG$sig, at most 15)" "$([ -n "$RC" ] && [ "$SECS" -le 15 ]; echo $?)"
  check "$c: the lock is free within 2 s" "$(lock_free "$c"; echo $?)"
  check "$c: nothing of its stack is left within 10 s" "$(no_leftovers "$c" 10; echo $?)" "$(leftovers "$c" | head -3 | tr '\n' ';')"
done

if want budget; then
echo "== budget: a plan of mx:passA and mx:hang on 2 stacks, --budget 200, the cell limit out of reach"
mkdir -p "$T/budget"; printf '%s\n' 'probe-matrix.js - ^idle × mx:passA$' 'probe-matrix.js - ^idle × mx:hang$' > "$T/budget/plan.txt"
start_run budget LIASCAPE_MATRIX_CELL_LIMIT=900 -- --jobs 2 --plan "$T/budget/plan.txt" --budget 200
end_run 400
L=$T/budget/run.log
check "budget: the run ended soon after its budget (in ${SECS} s; 200 s counted from its stacks' start)" "$([ -n "$RC" ] && [ "$SECS" -lt 300 ]; echo $?)"
check "budget: it passed (exit $RC): a cut entry is no failure" "$([ "$RC" = 0 ]; echo $?)"
check "budget: it says the budget is spent" "$(grep -q "^== the cells' budget of 200 s is spent: stopping 1 stack(s), 0 not started$" "$L"; echo $?)"
check "budget: the finished entry is judged as ever" "$(awk '/^=== RESULT probe-matrix.js$/ { f = 1 } f && /^MATRIX pass=1 fail=0 error=0 / { ok = 1 } /^=== END / { f = 0 } END { exit !ok }' "$L"; echo $?)"
check "budget: the hung entry is cut, with no failure of it" "$(awk '/^=== CUT probe-matrix.js$/ { f = 1; next } f && /^=== END probe-matrix.js rc=cut$/ { ok = 1; f = 0; next } f { bad = 1 } END { exit !(ok && !bad) }' "$L"; echo $?)"
check "budget: the run's line counts it" "$(grep -q '^PLAN entries=2 failed=0 cut=1$' "$L"; echo $?)"
check "budget: the lock is free within 2 s" "$(lock_free budget; echo $?)"
check "budget: nothing of its stacks is left" "$(no_leftovers budget 10; echo $?)" "$(leftovers budget | head -3 | tr '\n' ';')"
fi

if want unstarted; then
echo "== unstarted: a plan of mx:hang and mx:passA on one stack, --budget 200: the second never starts"
mkdir -p "$T/unstarted"; printf '%s\n' 'probe-matrix.js - ^idle × mx:hang$' 'probe-matrix.js - ^idle × mx:passA$' > "$T/unstarted/plan.txt"
start_run unstarted LIASCAPE_MATRIX_CELL_LIMIT=900 -- --jobs 1 --plan "$T/unstarted/plan.txt" --budget 200
end_run 1200   # the lock may first hold the run for a hot drive (not counted in its budget)
L=$T/unstarted/run.log
check "unstarted: it passed (exit $RC): entries the budget cut or never started are no failure" "$([ "$RC" = 0 ]; echo $?)"
check "unstarted: it says one entry was never started" "$(grep -q "^== the cells' budget of 200 s is spent: stopping 1 stack(s), 1 not started$" "$L"; echo $?)"
check "unstarted: the runner itself raised no error (unset exit code, missing file)" "$(! grep -qE 'unbound variable|No such file or directory' "$L"; echo $?)" "$(grep -E 'unbound variable|No such file or directory' "$L" | head -2 | tr '\n' ';')"
check "unstarted: the run's line counts both cut" "$(grep -q '^PLAN entries=2 failed=0 cut=2$' "$L"; echo $?)"
check "unstarted: the lock is free within 2 s" "$(lock_free unstarted; echo $?)"
fi

if want diagnostic; then
echo "== diagnostic: a stand-alone diagnostic as --probe, and in a plan → refused at once, before any stack"
start_run diagnostic -- --probe probe-polish.js
end_run 60
L=$T/diagnostic/run.log
check "diagnostic: --probe probe-polish.js refused (exit $RC, in ${SECS} s, at most 60)" "$([ "$RC" = 2 ]; echo $?)" "$(tail -n 2 "$L" | tr '\n' ';')"
check "diagnostic: it says why" "$(grep -q '^probe-polish.js is a stand-alone diagnostic, not a probe of the matrix' "$L"; echo $?)"
check "diagnostic: no stack started" "$(! grep -q '== Xvfb on' "$L"; echo $?)"
mkdir -p "$T/diagplan"; printf '%s\n' 'probe-matrix.js - ^idle × mx:passA$' 'probe-dbg.js - -' > "$T/diagplan/plan.txt"
start_run diagplan -- --plan "$T/diagplan/plan.txt"
end_run 60
check "diagnostic: a plan naming probe-dbg.js refused (exit $RC, in ${SECS} s)" "$([ "$RC" = 2 ]; echo $?)" "$(tail -n 2 "$T/diagplan/run.log" | tr '\n' ';')"
check "diagnostic: the plan's refusal names it" "$(grep -q '^probe-dbg.js is a stand-alone diagnostic, not a probe of the matrix' "$T/diagplan/run.log"; echo $?)"
fi

if want startup; then
echo "== startup: one stack whose Electron never opens a page, a 30 s start-up deadline, the ceiling out of reach"
start_run startup LIASCAPE_MATRIX_TEST_NOSTART=1 LIASCAPE_MATRIX_STARTUP_LIMIT=30 LIASCAPE_MATRIX_RUN_LIMIT=900 -- --jobs 1 --only 'idle × mx:passA'
NS=$(case_netns startup 60)
end_run 400
L=$T/startup/run.log
check "startup: the run ended (in ${SECS} s, at most 400; its ceiling is 900)" "$([ -n "$RC" ]; echo $?)"
check "startup: it failed, not at its ceiling (exit $RC)" "$([ -n "$RC" ] && [ "$RC" != 0 ] && [ "$RC" != 4 ]; echo $?)"
check "startup: the stack names the Electron that never came up" "$(grep -qE "^(\[0\] )?ERROR: the probe's Electron \(probe-matrix.js\) opened no page within 30 s" "$L"; echo $?)" "$(grep -E 'ERROR' "$L" | head -2 | tr '\n' ';')"
check "startup: with its last log lines" "$(grep -A1 "opened no page within 30 s" "$L" | grep -q 'last log lines:'; echo $?)"
check "startup: its Electron ignored TERM and was KILLed" "$(grep -qE '^(\[0\] )?        its Electron ignored TERM: KILLed after 5 s$' "$L"; echo $?)"
check "startup: the lock is free within 2 s" "$(lock_free startup; echo $?)"
check "startup: nothing of its stack is left" "$(no_leftovers startup 10; echo $?)" "$(leftovers startup | head -3 | tr '\n' ';')"
# the start-up marker (app/shell/matrix-up.js) loads `electron` too early → app/shell's npm shim spawns Electron again to
# download a binary, each child doing the same. Chromium's process title hides their environ from leftovers(), and they
# outlive the stack: they are found by the run's own network namespace, which every process it started stays in
check "startup: its network namespace was seen (none would prove nothing)" "$([ -n "$NS" ]; echo $?)"
chain=$(in_netns "$NS" "app/shell/node_modules/electron/install.js")
check "startup: no Electron was spawned to download a binary" "$([ -z "$chain" ]; echo $?)" "$(wc -w <<<"$chain") running"
[ -z "$chain" ] || kill -TERM $chain 2>/dev/null
fi

if want lateup; then
echo "== lateup: the start-up marker loaded after the window's page finished loading still marks it"
start_run lateup LIASCAPE_MATRIX_TEST_LATEUP=1 LIASCAPE_MATRIX_RUN_LIMIT=900 -- --jobs 1 --only 'idle × mx:lateUp'
end_run 400
L=$T/lateup/run.log
check "lateup: the run passed (exit $RC, in ${SECS} s)" "$([ "$RC" = 0 ]; echo $?)" "$(grep -A2 'mx:lateUp' "$L" | head -3 | tr '\n' ';')"
check "lateup: its cell passed" "$(grep -q '^PASS  idle × mx:lateUp$' "$L"; echo $?)"
check "lateup: the lock is free within 2 s" "$(lock_free lateup; echo $?)"
fi

echo "RESULT pass=$pass fail=$fail"
[ "$fail" = 0 ]
