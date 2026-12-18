#!/usr/bin/env bash
# The test lock's SSD guard (scripts/test-lock.sh) against a fake NVMe hwmon tree (LIASCAPE_TEST_NVME_HWMON_GLOB), with
# short polls: a run that starts cells of its own (the UI matrix, app/shell/thermal-gate.js) holds new cells mid-run while
# the drive is over PAUSE and lets them go once it is under RESUME, a cell already running finishing; while it is over
# RESUME only 2 stacks start cells and a run starts at most 2; a run's ceiling grows by each stack's own waits, so a hung
# stack is still ended while the drive holds the others; a lock holder waits for a hot drive however long it takes (on
# a controlled clock too), saying the temperature as it goes; a new holder waits a cool-down gap after the previous one
# ended while the drive is warm; LIASCAPE_TEST_THERMAL=0 turns all of it off. And the matrix's wiring of each of these,
# a lone --shard refused, every probe's cell runner waiting at the gate, and the player suite's batches with the gate
# between them (a stub nextest).
#   bash scripts/test-lock-thermal.sh        LIASCAPE_KEEP_TMP=1 keeps the temp folder (the last line says where)
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd -P)
# the machine's test lock, with its check of the real drive, before anything below points at the fake drive: its timing
# checks need a quiet machine too. The lock under test is a private file (LIASCAPE_TEST_LOCK below, HELD unset).
. "$ROOT/scripts/test-lock.sh"
. "$ROOT/scripts/test-tmp.sh"
T=$(mktemp -d /tmp/liascape-thermal-XXXXXX)
trap 'rc=$?; trap - EXIT; kill $(jobs -p) 2>/dev/null; lp_tmp_done "$T" /tmp/liascape-thermal- "$rc"' EXIT
fail=0; ok() { echo "PASS $1"; }; bad() { echo "FAIL $1"; fail=1; }
command -v node >/dev/null || { echo "FAIL node isn't on PATH (the matrix's cell gate is JavaScript)"; exit 1; }

# a drive with a cool composite sensor and a hot controller sensor: the hottest one counts (a real drive's temp1 read 60
# while temp2 read 85)
mkdir -p "$T/hw/nvme0/hwmon0" "$T/hw/nvme1/hwmon1"
echo 45000 > "$T/hw/nvme0/hwmon0/temp1_input"; echo 40000 > "$T/hw/nvme1/hwmon1/temp1_input"
heat() { echo "$1" > "$T/hw/nvme0/hwmon0/temp2_input.new"; mv -f "$T/hw/nvme0/hwmon0/temp2_input.new" "$T/hw/nvme0/hwmon0/temp2_input"; }
heat 50000
export LIASCAPE_TEST_NVME_HWMON_GLOB="$T/hw/nvme*/hwmon*/temp*_input" LIASCAPE_TEST_LOCK=$T/lock \
  LIASCAPE_TEST_THERMAL_POLL=0.1 LIASCAPE_TEST_THERMAL_SAY=1 LIASCAPE_TEST_THERMAL_GAP=3
unset LIASCAPE_TEST_LOCK_HELD LIASCAPE_TEST_LOCK_WAITED LIASCAPE_TEST_LOCK_MAX LIASCAPE_TEST_THERMAL LIASCAPE_TEST_THERMAL_PAUSE LIASCAPE_TEST_THERMAL_RESUME
ms() { date +%s%3N; }
num() { case "$1" in ''|*[!0-9]*) return 1 ;; esac; }
# Every wait has the suite's own deadline: a gate that never lets go fails its check, and the suite goes on.
# the shared functions, without taking the lock (an outer run "holds" it); 30 s at most
lib() { LIASCAPE_TEST_LOCK_HELD=1 timeout -k 2 30 bash -c '. "$1/scripts/test-lock.sh"; shift; "$@"' _ "$ROOT" "$@"; }
# a holder under the lock (tests' own, private lock file); 30 s at most
locked() { timeout -k 2 30 bash "$ROOT/scripts/test-lock.sh" "$@"; }
# wait for a background pid at most $2 s; past that it is killed and this fails
reap() { local i; for i in $(seq 1 $(($2 * 20))); do kill -0 "$1" 2>/dev/null || { wait "$1" 2>/dev/null; return 0; }; sleep 0.05; done
  kill -TERM "$1" 2>/dev/null; sleep 0.5; kill -KILL "$1" 2>/dev/null; wait "$1" 2>/dev/null; return 1; }

[ "$(lib lt_nvme_temp)" = 50000 ] && ok "the hottest of every sensor of every drive counts" || bad "lt_nvme_temp: $(lib lt_nvme_temp 2>&1)"

# ---- mid-run: two stacks (0 and 3 of 6) start 0.3 s cells while a run's watcher keeps the gate file (every 0.1 s);
# the drive goes over PAUSE at A, back between RESUME and PAUSE (still held: until under RESUME), cool at C, warm again
# (never over PAUSE) at D (the jobs cap), cool at E. Event-driven, to hold on a loaded machine: each phase moves on once
# the gate file shows the change and the stacks did what the phase is for, never on a fixed sleep. A hold is judged from
# when this shell saw it begin (A, D: after it began) to when the fake drive cooled (C, E: no release can come earlier).
H=$T/hold
( while :; do lib lt_thermal_gate "$H" 6 >>"$T/gate.out" 2>&1; sleep 0.1; done ) & gw=$!
cat > "$T/cells.js" <<'JS'
const fs = require("fs");
const { thermalGate } = require(process.argv[2]);
const [hold, stop] = [process.argv[3], process.argv[4]];
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
async function stack(i) {
  for (let c = 0; !fs.existsSync(stop); c++) {
    await thermalGate(hold, i, 20);
    console.log(`start ${i} ${c} ${Date.now()}`); await sleep(300); console.log(`end ${i} ${c} ${Date.now()}`);
  }
}
Promise.all([stack(0), stack(3)]);
JS
node "$T/cells.js" "$ROOT/app/shell/thermal-gate.js" "$H" "$T/stop" > "$T/cells.log" 2>&1 & cells=$!
starts() { awk -v s="$1" -v a="$2" -v b="${3:-99999999999999}" '$1 == "start" && (s == "*" || $2 == s) && $4 >= a && $4 < b' "$T/cells.log" | wc -l; }
allowed() { local a f=${1:-$H}; [ -e "$f" ] && read -r a _ < "$f" 2>/dev/null && echo "$a" || echo none; }
# until "$@" holds, at most 20 s; a phase that never comes fails here and the later ones don't wait again
stuck=""
until_() { local i; [ -n "$stuck" ] && return 1; for i in $(seq 1 400); do "$@" && return 0; sleep 0.05; done
  stuck=1; bad "mid-run: timed out waiting for: $*"; return 1; }
ge() { [ "$("${@:2}")" -ge "$1" ]; }
is() { [ "$("${@:2}")" = "$1" ]; }
dump() { cat "$T/cells.log" "$T/gate.out"; echo "A=$A C=$C D=$D E=$E"; }
t0=$(date +%s%3N)
until_ ge 2 starts 0 "$t0"; until_ ge 2 starts 3 "$t0"
[ "$(starts 0 "$t0")" -ge 2 ] && [ "$(starts 3 "$t0")" -ge 2 ] && ok "cool: both stacks start cells" || bad "cool: $(dump)"
heat 90000; until_ is 0 allowed; A=$(ms)
sleep 1.2; heat 80000; sleep 1.2   # 80 °C after PAUSE: still held (until under RESUME)
C=$(ms); heat 70000; until_ is none allowed
until_ ge 2 starts 3 "$C"
heat 80000; until_ is 2 allowed; D=$(ms)
until_ ge 3 starts 0 "$D"; sleep 0.5
E=$(ms); heat 70000; until_ is none allowed
until_ ge 2 starts 3 "$E"
: > "$T/stop"; reap $cells 10 || bad "the stacks never ended after the stop: a cell gate that never lets go"
# a cell that read the gate file just before a hold began can still start one node poll later; 300 ms covers that on a
# loaded machine
g=300
inflight=$(awk -v a="$A" '$1 == "start" && $4 < a { s[$2" "$3] = 1 } $1 == "end" { delete s[$2" "$3] } END { n = 0; for (k in s) n++; print n }' "$T/cells.log")
ended=$(awk -v a="$A" -v b="$C" '$1 == "end" && $4 >= a - 100 && $4 < b' "$T/cells.log" | wc -l)
[ "$inflight" = 0 ] && [ "$ended" -ge 1 ] && [ "$(starts '*' $((A + g)) "$C")" = 0 ] \
  && ok "over PAUSE mid-run: the cells running finish, no new cell starts on any stack until the drive is under RESUME" \
  || bad "over PAUSE: $(starts '*' $((A + g)) "$C") started, $ended ended, $inflight never ended: $(dump)"
[ "$(starts 3 "$C" "$D")" -ge 2 ] && ok "under RESUME: every stack starts cells again" || bad "cool again: stack 3 $(starts 3 "$C" "$D"): $(dump)"
[ "$(starts 0 "$D" "$E")" -ge 3 ] && [ "$(starts 3 $((D + g)) "$E")" = 0 ] \
  && ok "over RESUME (never over PAUSE): stack 0 of 6 starts cells, stack 3 waits (2 stacks)" \
  || bad "the jobs cap mid-run: stack 0 $(starts 0 "$D" "$E"), stack 3 $(starts 3 $((D + g)) "$E"): $(dump)"
[ "$(starts 3 "$E")" -ge 2 ] && ok "cool again: stack 3 starts cells again" || bad "cool after the cap: $(dump)"
grep -q "at 90 °C — new cells wait (stacks that may start one: 0 of 6" "$T/gate.out" && grep -q "still [89]0 °C" "$T/gate.out" \
  && grep -q "at 80 °C — new cells wait (stacks that may start one: 2 of 6" "$T/gate.out" && [ "$(grep -c "cooled to 70 °C" "$T/gate.out")" = 2 ] \
  && ok "the run says when it holds cells and how many stacks go on, the temperature while it does, and when it lets them go" || bad "gate output: $(dump)"
kill $gw 2>/dev/null; wait $gw 2>/dev/null

# ---- the run's ceiling grows only by the time a stack really waited (thermal-gate.js keeps each stack's waits in
# LIASCAPE_MATRIX_THERMAL_WAITED's file, lt_past_ceiling reads it), never by how long the gate holds someone: the drive
# held warm (2 of 6 stacks start cells) for as long as it likes, stack 3 waiting all along, stack 0 admitted and hung in
# its cell. Stack 0 passes its ceiling (2 s + the 1.5 s its start waited, written by the run) on time; stack 3, waiting,
# never does. A waiter that dies mid-wait counts only its waits that ended (its open one would grow forever).
cat > "$T/stack.js" <<'JS'
const { thermalGate } = require(process.argv[2]);
const [hold, i, mode] = [process.argv[3], +process.argv[4], process.argv[5]];
(async () => {
  for (;;) {
    await thermalGate(hold, i, 20); console.log(`start ${Date.now()}`);
    if (mode === "hang") { setInterval(() => {}, 1e9); return; }
    await new Promise((r) => setTimeout(r, 300));
  }
})();
JS
stuck=""; H7=$T/h7; heat 80000; rm -f "$T/w0" "$T/w3"
( while :; do lib lt_thermal_gate "$H7" 6 >/dev/null 2>&1; sleep 0.1; done ) & gw=$!
until_ is 2 allowed "$H7"
echo 1500 > "$T/w0"; t0=$(date +%s)
LIASCAPE_MATRIX_THERMAL_WAITED=$T/w0 node "$T/stack.js" "$ROOT/app/shell/thermal-gate.js" "$H7" 0 hang > "$T/s0.log" 2>&1 & s0=$!
LIASCAPE_MATRIX_THERMAL_WAITED=$T/w3 node "$T/stack.js" "$ROOT/app/shell/thermal-gate.js" "$H7" 3 > "$T/s3.log" 2>&1 & s3=$!
past() { lib lt_past_ceiling "$((t0 * 1000))" 2 "$1"; }
until_ past "$T/w0"; p0=$(ms)
sleep 2; p3=no; past "$T/w3" && p3=yes
w3=$(lib lt_thermal_waited "$T/w3"); el=$(( $(ms) - t0 * 1000 )); num "$w3" || w3=-1
[ $((p0 - t0 * 1000)) -ge 3500 ] && [ $((p0 - t0 * 1000)) -lt 6000 ] && [ "$(grep -c start "$T/s0.log")" = 1 ] && [ $p3 = no ] \
  && [ "$(grep -c start "$T/s3.log")" = 0 ] && [ "$w3" -ge $((el - 2500)) ] && [ "$w3" -le "$el" ] \
  && ok "a hung stack passes the run's ceiling on time while the drive holds the others warm ($((p0 - t0 * 1000)) ms; 3500 due); the waiting one doesn't (${w3} ms waited)" \
  || bad "ceiling under a warm hold: hung stack past it after $((p0 - t0 * 1000)) ms (3500 due; $(grep -c start "$T/s0.log") cell), waiting stack past it: $p3 ($w3 ms waited of $el, $(grep -c start "$T/s3.log") cells)"
heat 70000; until_ ge 1 grep -c start "$T/s3.log"
c3="" o3="" c3b=""; read -r c3 o3 < "$T/w3" 2>/dev/null
heat 90000; until_ is 0 allowed "$H7"
has_open() { local a b; read -r a b _ < "$1" 2>/dev/null && [ -n "$b" ]; }
until_ has_open "$T/w3"; read -r c3b _ < "$T/w3" 2>/dev/null; kill -KILL $s3; wait $s3 2>/dev/null
d3=$(lib lt_thermal_waited "$T/w3")
num "$c3" && [ -z "$o3" ] && [ "$c3" -ge "$w3" ] && [ "$w3" -ge 0 ] && [ "$d3" = "$c3b" ] && [ "$c3b" = "$c3" ] \
  && ok "a wait that ended is kept whole ($c3 ms); a waiter killed mid-wait counts only that ($d3 ms)" \
  || bad "closed waits: after the release '$c3 ${o3:-}' (≥ $w3 wanted), killed mid-wait: $d3 (want $c3b)"
kill $s0 $gw 2>/dev/null; wait $s0 $gw 2>/dev/null; heat 70000

# ---- the waited time read from another process (the run's ceiling watcher) while its stack waits and goes again and
# again: a read never comes out lower than an earlier one (a release half-written, or the open wait's end counted past
# the moment it closed) nor higher than a later one (the closed wait counted twice)
H4=$T/h4; rm -f "$H4" "$T/w4"
cat > "$T/again.js" <<'JS'
const { thermalGate } = require(process.argv[2]);
(async () => { for (;;) { await thermalGate(process.argv[3], 0, 10); await new Promise((r) => setTimeout(r, 30)); } })();
JS
LIASCAPE_MATRIX_THERMAL_WAITED=$T/w4 node "$T/again.js" "$ROOT/app/shell/thermal-gate.js" "$H4" > /dev/null 2>&1 & s4=$!
( e=$(( $(ms) + 9000 )); while [ "$(ms)" -lt $e ]; do echo "0 1 1" > "$H4.new"; mv -f "$H4.new" "$H4"; sleep 1.1; rm -f "$H4"; sleep 0.15; done ) & tg=$!
LIASCAPE_TEST_LOCK_HELD=1 bash -c '. "$1/scripts/test-lock.sh"; e=$(( $(date +%s%3N) + 9000 )); n=0; p=0; bad=0; seen=""
  while [ "$(date +%s%3N)" -lt $e ]; do v=$(lt_thermal_waited "$2"); n=$((n + 1)); seen="$seen $v"; [ "$v" -lt "$p" ] && bad=$((bad + 1)); p=$v; done
  echo "$n $bad $p"; echo "$seen" | tr " " "\n" | uniq -c | tr "\n" " " >&2' _ "$ROOT" "$T/w4" > "$T/h4.reads" 2>"$T/h4.seq"
wait $tg; sleep 0.3; kill $s4 2>/dev/null; wait $s4 2>/dev/null
read -r reads drops last < "$T/h4.reads"; read -r total4 _ < "$T/w4" 2>/dev/null
[ "${reads:-0}" -ge 200 ] && [ "${total4:-0}" -ge 5000 ] && [ "${drops:-1}" = 0 ] && ok "the waited time, read beside ${total4} ms of waits ($reads reads): never back down" \
  || bad "waited time read beside the gate: $reads reads, $drops went back down, ${total4:-0} ms waited: $(cat "$T/h4.seq")"

# ---- the jobs cap at a run's start, and a matrix shard's start (slot i waits while i >= what the gate allows)
heat 80000; j=$(lib lt_thermal_jobs 6); j1=$(lib lt_thermal_jobs 1); heat 90000; jh=$(lib lt_thermal_jobs 6); heat 70000; jc=$(lib lt_thermal_jobs 6)
[ "$j" = 2 ] && [ "$jh" = 2 ] && [ "$j1" = 1 ] && [ "$jc" = 6 ] && ok "a run over RESUME starts at most 2 stacks, every one when cool" \
  || bad "lt_thermal_jobs: warm $j, hot $jh, one $j1, cool $jc"
rm -f "$T/h2" "$T/h2.held"; heat 80000
t1=$(ms); lib lt_thermal_slot "$T/h2" 6 1 >/dev/null 2>&1; r1=$?; d1=$(( $(ms) - t1 ))
( sleep 3; heat 70000 ) & t1=$(ms); lib lt_thermal_slot "$T/h2" 6 2 >/dev/null 2>&1; r2=$?; d2=$(( $(ms) - t1 ))
[ $r1 = 0 ] && [ $r2 = 0 ] && [ "$d1" -lt 2000 ] && [ "$d2" -ge 2900 ] && [ "$d2" -lt 10000 ] && ok "over RESUME a third shard starts only once the drive is cool, the second at once" \
  || bad "shard slots: slot 1 after $d1 ms (exit $r1), slot 2 after $d2 ms (exit $r2; 124 = never started)"
# a held shard start keeps the run's safety checks going: the check given to the slot (the matrix's memory floor) runs at
# every poll, and the slot gives up with its failure at once, the drive still hot, so the run aborts and cleans up
rm -f "$T/h5" "$T/h5.held"; heat 80000; echo "MemAvailable: 8388608 kB" > "$T/meminfo"
( sleep 1; echo "MemAvailable: 1048576 kB" > "$T/meminfo" ) &
t1=$(ms); lib lt_thermal_slot "$T/h5" 6 2 bash -c '[ "$(awk "/^MemAvailable:/ { print int(\$2 / 1024) }" "$1")" -ge 3072 ]' _ "$T/meminfo" >/dev/null 2>&1
r5=$?; d5=$(( $(ms) - t1 ))
[ $r5 = 1 ] && [ "$d5" -ge 900 ] && [ "$d5" -lt 5000 ] && [ -e "$T/h5" ] \
  && ok "a shard start held by a warm drive still runs the memory floor: below it, the slot fails at once ($d5 ms)" \
  || bad "memory floor while a shard start is held: exit $r5 after $d5 ms (124 = it never ran the check)"
so=$(awk '/^  start_ok\(\) \{$/ { on = 1 } on { print } on && /^  \}$/ { exit }' "$ROOT/scripts/test-ui-matrix.sh")
grep -qE '^ *lt_thermal_slot "\$HOLD" "\$POOL" "\$slot" start_ok( |$)' "$ROOT/scripts/test-ui-matrix.sh" \
  && grep -qE '^ *mem_ok \|\| \{ echo "ABORT: only .*exit 3; \}$' <<<"$so" && grep -qE '^ *ceiling; ' <<<"$so" \
  && ok "test-ui-matrix.sh gives each unit start's wait its memory floor and the running units' ceiling, and aborts the run on them" \
  || bad "test-ui-matrix.sh's unit start wait doesn't run the memory floor and the ceiling (lt_thermal_slot … start_ok; start_ok: mem_ok || { … ABORT … exit 3; }, ceiling)"
heat 70000

# ---- a lock holder never gives up on a hot drive: it waits, saying the temperature, and runs once it is cool
heat 90000
locked bash -c "ms() { date +%s%3N; }; ms > $T/ran" > "$T/hot.out" 2>&1 & hot=$!
sleep 4
said=$(grep -c "still 90 °C" "$T/hot.out")
if [ ! -e "$T/ran" ] && [ "$said" -ge 2 ] && kill -0 $hot 2>/dev/null; then ok "a holder over PAUSE waits and says the temperature every few seconds here ($said times)"
else bad "hot holder: ran=$([ -e "$T/ran" ] && echo yes || echo no), said $said: $(cat "$T/hot.out")"; fi
t1=$(ms); heat 70000; reap $hot 10 || bad "the holder never ran after the drive cooled"
[ -e "$T/ran" ] && [ $(( $(cat "$T/ran") - t1 )) -lt 3000 ] && ! grep -q "anyway" "$T/hot.out" && ok "it runs once the drive is under RESUME, never \"anyway\"" \
  || bad "after cooling: $(cat "$T/hot.out")"
# the same on a controlled clock, so it can't pass by cooling the drive before a give-up would come: the wait counts in
# bash's SECONDS, and the holder's shell (BASH_ENV) gets a sleep that moves it on 300 s a poll. Once the holder says it
# has waited over an hour, the drive still hot, it must not have run; cooled, it runs
printf '%s\n' 'sleep() { SECONDS=$((SECONDS + 300)); command sleep 0.05; }' > "$T/clock.sh"
heat 90000; rm -f "$T/ran"; stuck=""
BASH_ENV=$T/clock.sh timeout -k 2 30 bash "$ROOT/scripts/test-lock.sh" bash -c "date +%s%3N > $T/ran" > "$T/clock.out" 2>&1 & hot=$!
late() { grep -Eq 'still 90 °C after ([4-9][0-9]{3}|[0-9]{5,}) s' "$T/clock.out"; }
until_ late
if late && [ ! -e "$T/ran" ] && kill -0 $hot 2>/dev/null; then ok "a holder over PAUSE still waits once its clock is over an hour on ($(grep -Eo 'after [0-9]+ s' "$T/clock.out" | tail -n 1))"
else bad "hot holder on a fast clock: ran=$([ -e "$T/ran" ] && echo yes || echo no): $(tail -n 5 "$T/clock.out")"; fi
heat 70000; reap $hot 10 || bad "the holder on a fast clock never ran after the drive cooled"
[ -e "$T/ran" ] && ! grep -q "anyway" "$T/clock.out" && ok "cooled, it runs, never \"anyway\"" || bad "after cooling on a fast clock: $(tail -n 5 "$T/clock.out")"

# ---- the cool-down gap: while the drive is over RESUME a new holder waits GAP after the previous one ended
gap() {  # $1 = temperature; prints the ms between A's end and B's start
  rm -f "$T/a.in" "$T/a.end" "$T/b.start"; heat "$1"
  locked bash -c ": > $T/a.in; sleep 0.5; date +%s%3N > $T/a.end" >/dev/null 2>&1 & a=$!
  # B queues only once A holds the lock: a slow start of A's helper would let B take it first
  for _ in $(seq 1 100); do [ -e "$T/a.in" ] && break; sleep 0.05; done
  locked bash -c "date +%s%3N > $T/b.start" > "$T/gap.out" 2>&1
  reap $a 10
  # a holder that never ran reads as an endless gap: every bound below fails on it
  echo $(( $(cat "$T/b.start" 2>/dev/null || echo 99999999999999) - $(cat "$T/a.end" 2>/dev/null || echo 0) ))
}
warm=$(gap 80000); cool=$(gap 70000)
# GAP is 3 s (below): the lock's own hand-over (its helper's 0.5 s poll, a loaded machine's process starts) stays under it
[ "$warm" -ge 3000 ] && [ "$warm" -lt 5500 ] && [ "$cool" -lt 2500 ] && ok "over RESUME the next holder starts GAP after the last one ended ($warm ms), at once when cool ($cool ms)" \
  || bad "cool-down gap: warm $warm ms, cool $cool ms: $(cat "$T/gap.out")"

# ---- LIASCAPE_TEST_THERMAL=0: nothing waits, nothing is capped, no gate file
export LIASCAPE_TEST_THERMAL=0
heat 95000; rm -f "$T/h3"
t1=$(ms); locked true; d=$(( $(ms) - t1 ))
lib lt_thermal_gate "$T/h3" 6 >/dev/null 2>&1
[ "$d" -lt 2500 ] && [ "$(lib lt_thermal_jobs 6)" = 6 ] && [ ! -e "$T/h3" ] && [ "$(gap 95000)" -lt 2500 ] \
  && ok "LIASCAPE_TEST_THERMAL=0: a hot drive holds no run, no cell, no gap and caps no jobs" || bad "THERMAL=0: holder after $d ms, jobs $(lib lt_thermal_jobs 6), gate file $([ -e "$T/h3" ] && echo yes || echo no)"
unset LIASCAPE_TEST_THERMAL

# ---- the matrix's wiring: the shared functions where a run starts its stacks and its cells
M=$ROOT/scripts/test-ui-matrix.sh P=$ROOT/app/shell/probe-matrix.js
grep -q 'lt_thermal_jobs' "$M" && grep -q 'lt_thermal_slot' "$M" && [ "$(grep -c 'lt_thermal_gate' "$M")" -ge 2 ] \
  && grep -q 'LIASCAPE_MATRIX_THERMAL_HOLD=' "$M" && ok "test-ui-matrix.sh caps its stacks, gates each shard's start and keeps the cell gate (both modes)" \
  || bad "test-ui-matrix.sh lost a thermal hook (lt_thermal_jobs / _slot / _gate ×2, LIASCAPE_MATRIX_THERMAL_HOLD)"
# both ceilings (a single stack's watcher, the parent's per shard) count each stack's own waits, the probe is told where
# to keep them, and a shard's start's wait is written there
[ "$(grep -c 'lt_past_ceiling' "$M")" -ge 2 ] && ! grep -q 'lt_thermal_held' "$M" && grep -q 'LIASCAPE_MATRIX_THERMAL_WAITED="\$WAITED"' "$M" \
  && grep -qE '> "\$OUTROOT/shard-\$n/thermal\.waited"' "$M" && grep -qE '^WAITED=\$OUT/thermal\.waited' "$M" \
  && ok "test-ui-matrix.sh's ceilings grow by each stack's own waits for the drive" \
  || bad "test-ui-matrix.sh's ceilings don't count each stack's own waits (lt_past_ceiling ×2, LIASCAPE_MATRIX_THERMAL_WAITED, shard-n/thermal.waited)"
# the parent's per-shard ceiling, run as test-ui-matrix.sh has it (its ceiling() and shard-start loop, with stub shards
# and a stub start slot): a shard's ceiling counts from its own start's wait, so a later shard isn't charged for the
# earlier shards' starts (shard 0's start held 4 s, a 3 s ceiling: shard 1 still has its 3 s); and a shard running gains
# nothing from another's held start (shard 0 hung, shard 1's start held: shard 0 passes its 2 s ceiling on time)
awk '/# the whole run.s ceiling, unit by unit/ { on = 1 } on && /^  # live: every unit/ { exit } on { print }' "$M" > "$T/mx-start.sh"
cat > "$T/mx-shard" <<'SH'
#!/usr/bin/env bash
i=""; while [ $# -gt 0 ]; do [ "$1" = --shard ] && i=${2%/*}; shift; done
echo "$$ $(date +%s%3N)" > "$MXD/start-$i"
[ "$i" = "$MX_LIVE" ] || exit 0
exec sleep 20
SH
chmod +x "$T/mx-shard"
cat > "$T/mx-run.sh" <<'SH'
. "$1/scripts/test-lock.sh"; num() { case "$1" in ""|*[!0-9]*) return 1 ;; esac; }
LIM=$2; run_limit() { echo "$LIM"; }; slice_max() { :; }; mem_ok() { :; }; memavail() { echo 9999; }
lt_thermal_slot() {  # MX_HELD's start waits 4 s, running the run's check at each poll
  local e=0; [ "$3" = "$MX_HELD" ] && e=$(( $(date +%s%3N) + 4000 ))
  while [ "$(date +%s%3N)" -lt $e ]; do "${@:4}" || return 1; sleep 0.1; done
}
MODE=MATRIX JOBS=2 POOL=2 OUTROOT=$MXD HOLD=$MXD/hold SELF=$3 UIDIR=x ONLY="" NIGHTLY="" FARGS=() PIDS=() URC=() PLAN="" BUDGET=0 MINFREE=0
UE=(0 0) US=(0/2 1/2) E_PROBE=(probe-matrix.js) E_SCREEN=("") E_ONLY=("")
T0=$(date +%s); date +%s%3N > "$MXD/t0"
. "$4"
flush() { :; }
for n in 0 1; do start_unit "$n"; done
while :; do ceiling; sleep 0.1; done
SH
mxrun() {  # $1 = the ceiling (s), $2 = the shard whose start is held 4 s, $3 = the shard that runs on; prints "<exit> <shard> <ms past T0>"
  local d=$T/mx-$1-$2 rc t p; mkdir -p "$d"
  MXD=$d MX_HELD=$2 MX_LIVE=$3 LIASCAPE_TEST_LOCK_HELD=1 LIASCAPE_TEST_LOCK_WAITED=$d/run.waited timeout -k 2 30 bash "$T/mx-run.sh" "$ROOT" "$1" "$T/mx-shard" "$T/mx-start.sh" > "$d/out" 2>&1
  rc=$? t=$(ms); for p in "$d"/start-*; do read -r p _ < "$p" && kill "$p" 2>/dev/null; done
  echo "$rc $(sed -n 's/.*ceiling of .* on stack \([0-9]*\),.*/\1/p' "$d/out") $((t - $(cat "$d/t0")))"
}
read -r ra sa ta <<<"$(mxrun 3 0 1)"; s1a=""; read -r _ s1a < "$T/mx-3-0/start-1" 2>/dev/null
read -r rb sb tb <<<"$(mxrun 2 1 0)"; da=""
num "$s1a" && da=$(( $(cat "$T/mx-3-0/t0") + ta - s1a ))
[ "$ra" = 4 ] && [ "$sa" = 1 ] && num "$da" && [ "$da" -ge 2700 ] && [ "$da" -lt 6000 ] \
  && [ "$rb" = 4 ] && [ "$sb" = 0 ] && [ "$tb" -ge 2000 ] && [ "$tb" -lt 4500 ] \
  && ok "a shard's ceiling counts from its own start (shard 1 ended ${da} ms after it began, past shard 0's held start); a hung shard gains nothing from another's held start (${tb} ms)" \
  || bad "the per-shard ceiling: shard 0's start held: exit $ra on shard '$sa', ${da:-?} ms after shard 1 began (3000 due); shard 1's start held: exit $rb on shard '$sb' at $tb ms (2000 due): $(tr '\n' ' ' < "$T/mx-3-0/out")"
# the run tells the wrapper around it (bash scripts/test-lock.sh, LIASCAPE_TEST_LOCK_WAITED) how long the drive held it:
# its most-held shard's own waits (shard 0's 4 s start), so the wrapper's ceiling never ends it first; and a single
# stack's watcher tells it its own waits the same way
rw=$(lib lt_thermal_waited "$T/mx-3-0/run.waited")
num "$rw" && [ "$rw" -ge 3900 ] && [ "$rw" -lt 5500 ] \
  && awk '/^if \[ -z "\$SHARD" \]; then$/ { on = 1 } on && /lt_thermal_publish "\$WAITED"/ { f = 1 } on && /^fi$/ { exit } END { exit !f }' "$M" \
  && ok "the matrix tells the wrapper's ceiling how long the drive held it (${rw} ms: shard 0's held start), a single stack too" \
  || bad "the matrix's waits for the wrapper: '${rw}' ms published (4000 due), or the single stack's watcher doesn't publish its own"
# every probe's run is told where to keep its waits (start_probe starts probe-matrix and each --probe alike), and a
# --probe run of another probe is a single stack whose watcher's ceiling reads that file: a long hold of its cells never
# uses up its ceiling. Proved able to fail: a copy whose start_probe passes no waited file must fail it
probe_waits_wired() {  # $1 = a test-ui-matrix.sh
  local sp; sp=$(awk '/^start_probe\(\) \{/ { on = 1 } on { print } on && /^}/ { exit }' "$1")
  grep -qF 'LIASCAPE_MATRIX_THERMAL_WAITED="$WAITED"' <<<"$sp" && grep -qF '"${PROBE:-probe-matrix.js}"' <<<"$sp" \
    && grep -qxF '  [ -n "$PROBE" ] && [ "$PROBE" != probe-matrix.js ] && JOBS=$(shards_for "$PROBE" "$ONLY")' "$1" \
    && awk '/^if \[ -z "\$SHARD" \]; then$/ { on = 1 } on && /lt_past_ceiling "\$RUN_T0" "\$lim" "\$WAITED"/ { f = 1 } on && /^fi$/ { exit }
      END { exit !f }' "$1"
}
sed '/^start_probe() {/,/^}/ s/ LIASCAPE_MATRIX_THERMAL_WAITED="\$WAITED"//' "$M" > "$T/mx-nowait.sh"
probe_waits_wired "$M" && ! probe_waits_wired "$T/mx-nowait.sh" \
  && ok "every probe's run keeps its own waits, and a --probe run's single-stack ceiling grows by them" \
  || bad "test-ui-matrix.sh: a --probe run isn't told where to keep its waits (start_probe's LIASCAPE_MATRIX_THERMAL_WAITED), isn't one stack, or its watcher's ceiling doesn't read them"
# a shard is its parent's (--jobs N starts it and keeps its gate and its ceiling): started alone it is refused, never run
# with no gate (every cell admitted on a hot drive) and no ceiling. With its parent's environment it goes on (here to the
# missing Electron)
shard() { env -u LIASCAPE_MATRIX_THERMAL_HOLD -u LIASCAPE_MATRIX_PARENT LIASCAPE_TEST_LOCK_HELD=1 ELECTRON=/nonexistent DOTNET=/nonexistent "$@" \
  timeout -k 2 30 bash "$M" --no-build --jobs 1 --shard 0/2 2>&1; }
o1=$(shard); r1=$?; o2=$(shard LIASCAPE_MATRIX_THERMAL_HOLD="$T/h8"); r2=$?; o3=$(shard LIASCAPE_MATRIX_PARENT=$$ LIASCAPE_MATRIX_THERMAL_HOLD="$T/h8"); r3=$?
[ $r1 = 2 ] && grep -q "^--shard is internal" <<<"$o1" && [ $r2 = 2 ] && grep -q "^--shard is internal" <<<"$o2" && [ $r3 = 2 ] && grep -q "^no electron" <<<"$o3" \
  && ok "a --shard run with no parent run is refused; with its parent's it starts" || bad "a lone --shard: exit $r1 ($o1), without a parent $r2 ($o2), with both $r3 ($o3)"
# awaited, on its own statement, in the loop that starts each cell / fuzz run, before the cell's heartbeat: an un-awaited
# call would let the cell start at once
aw='^ *await thermalGate\(E\.LIASCAPE_MATRIX_THERMAL_HOLD, E\.LIASCAPE_MATRIX_STACK \? \+E\.LIASCAPE_MATRIX_STACK : SHARD \? SHARD\[0\] : 0\);'
[ "$(grep -B3 'heartbeat(name, "start")' "$P" | grep -cE "$aw")" = 1 ] && [ "$(grep -B3 'await fuzzRun(p)' "$P" | grep -cE "$aw")" = 1 ] \
  && [ "$(grep -cE 'thermalGate\(' "$P")" = "$(grep -cE "$aw" "$P")" ] \
  && ok "probe-matrix.js waits at the gate before each cell and each fuzz run" || bad "probe-matrix.js doesn't wait at the thermal gate before a cell / fuzz run"

# ---- the other probes (`--probe probe-<area>.js`, one stack): each cell runner waits at the same gate (cellGate) after
# its --only filter, before the cell; the matrix keeps the gate file for every probe, not only probe-matrix
H6=$T/h6; echo "0 1 1" > "$H6"
# event-driven: the gate must still be pending 300 ms after it started (it read the held file), and only then does the
# hold go; it then lets go within a bound. No gate file: it goes at once
cat > "$T/cg.js" <<'JS'
let done = false; const t0 = Date.now();
require(process.argv[2]).cellGate(20).then(() => { done = true; console.log(`go ${Date.now()}`); });
setTimeout(() => console.log(done ? "early" : "pending"), 300);
JS
LIASCAPE_MATRIX_THERMAL_HOLD=$H6 timeout -k 2 20 node "$T/cg.js" "$ROOT/app/shell/thermal-gate.js" > "$T/cg.out" 2>&1 & cg=$!
for _ in $(seq 1 200); do grep -qE '^(pending|early)$' "$T/cg.out" && break; sleep 0.05; done
t1=$(ms); rm -f "$H6"; reap $cg 10; r6=$?
g6=$(awk '$1 == "go" { print $2 }' "$T/cg.out")
t2=$(ms); env -u LIASCAPE_MATRIX_THERMAL_HOLD timeout -k 2 20 node "$T/cg.js" "$ROOT/app/shell/thermal-gate.js" > "$T/cg0.out" 2>&1; r7=$?
g7=$(awk '$1 == "go" { print $2 }' "$T/cg0.out")
[ $r6 = 0 ] && grep -qx pending "$T/cg.out" && [ -n "$g6" ] && [ "$g6" -ge "$t1" ] && [ $((g6 - t1)) -lt 2000 ] \
  && [ $r7 = 0 ] && grep -qx early "$T/cg0.out" && [ -n "$g7" ] && [ $((g7 - t2)) -lt 5000 ] \
  && ok "a probe's cell waits while the gate holds its stack and goes once it lets go; outside a matrix run at once" \
  || bad "cellGate: held (exit $r6, released at $t1: $(tr '\n' ' ' < "$T/cg.out")), no gate file (exit $r7: $(tr '\n' ' ' < "$T/cg0.out"))"
# a gate that can't read its file, or fails any other way, never rejects (each probe awaits it before its cell's catch:
# a rejection would end the probe with the cell unrecorded): it lets the cell go and says why, once a reason
cat > "$T/cgf.js" <<'JS'
if (process.argv[3] === "timer") {  // the hold's poll timer throws
  const st = global.setTimeout; global.setTimeout = (f, ms, ...a) => { if (ms === 20) throw new Error("no timer (injected)"); return st(f, ms, ...a); };
}
const g = require(process.argv[2]);
(async () => { for (let i = 0; i < 2; i++) { try { await g.cellGate(20); console.log("go"); } catch (e) { console.log(`rejected: ${e.message}`); } } })();
JS
mkdir -p "$T/h9dir"; echo "0 1 1" > "$T/h9"; rm -f "$T/w9"
cgf() { timeout -k 2 20 node "$T/cgf.js" "$ROOT/app/shell/thermal-gate.js" "$@" 2>&1; }
o9=$(LIASCAPE_MATRIX_THERMAL_HOLD=$T/h9dir cgf open); r9=$?
o10=$(LIASCAPE_MATRIX_THERMAL_HOLD=$T/h9 LIASCAPE_MATRIX_THERMAL_WAITED=$T/w9 cgf timer); r10=$?
said() { grep -c '^== the thermal gate: .*cells go on' <<<"$1"; }
[ $r9 = 0 ] && [ "$(grep -cx go <<<"$o9")" = 2 ] && [ "$(said "$o9")" = 1 ] && grep -q 'EISDIR' <<<"$o9" \
  && [ $r10 = 0 ] && [ "$(grep -cx go <<<"$o10")" = 2 ] && [ "$(said "$o10")" = 1 ] && grep -q 'no timer (injected)' <<<"$o10" && ! has_open "$T/w9" \
  && ok "a gate that can't read its file or fails mid-hold lets the cell go and says why, never rejects nor leaves its wait open" \
  || bad "a failing cell gate: unreadable file (exit $r9: $(tr '\n' ' ' <<<"$o9")), a timer that throws (exit $r10: $(tr '\n' ' ' <<<"$o10"); waited: $(cat "$T/w9" 2>/dev/null))"
# a wait's close that can't be written never leaves its open record behind: that record would keep counting toward the
# ceiling while the process lives, a hung cell's time too. The rename failing: the record is closed by a plain write;
# every write failing: the file goes (the ceiling counts less, ends a run sooner, never later)
cat > "$T/cgc.js" <<'JS'
const fs = require("fs"); const [gate, hold, mode] = process.argv.slice(2);
const inject = (name, after) => { let n = 0; const f = fs[name]; fs[name] = (...a) => { if (n++ >= after) throw new Error("EIO (injected)"); return f(...a); }; };
inject("renameSync", 1); if (mode !== "rename") inject("writeFileSync", 1); if (mode === "nodelete") inject("unlinkSync", 0);
require(gate).thermalGate(hold, 0, 20).then((ms) => { console.log(`go ${ms}`); setInterval(() => {}, 1e9); });  // lives on, as a cell would
JS
closefail() {  # $1 = mode; prints "<waited read> <waited read 600 ms later> <record>"
  local p a b; echo 0 > "$T/h11"; rm -f "$T/w11" "$T/cgc.out"
  LIASCAPE_MATRIX_THERMAL_WAITED=$T/w11 timeout -k 2 20 node "$T/cgc.js" "$ROOT/app/shell/thermal-gate.js" "$T/h11" "$1" > "$T/cgc.out" 2>&1 & p=$!
  stuck=""; until_ has_open "$T/w11"; sleep 0.3; rm -f "$T/h11"; until_ grep -q '^go ' "$T/cgc.out"
  a=$(lib lt_thermal_waited "$T/w11"); sleep 0.6; b=$(lib lt_thermal_waited "$T/w11")
  echo "$a $b $(cat "$T/w11" 2>/dev/null || echo gone)"; kill $p 2>/dev/null; wait $p 2>/dev/null
}
read -r a11 b11 c11 d11 <<<"$(closefail rename)"; read -r a12 b12 c12 d12 <<<"$(closefail nowrite)"
num "$a11" && [ "$a11" = "$b11" ] && [ "$a11" -ge 300 ] && [ "$c11" = "$a11" ] && [ -z "$d11" ] && [ "$a12" = 0 ] && [ "$b12" = 0 ] && [ "$c12" = gone ] \
  && ok "a wait's close that fails leaves no open record counting on: closed by a plain write ($a11 ms), else the file removed" \
  || bad "a failed close: rename failing: reads $a11 then $b11, record '$c11 $d11'; every write failing: reads $a12 then $b12, record '$c12 $d12'"
# nor written nor removed: the open record would count on while the process lives, so the probe ends there, its cell never
# started, with a reason on its output (the run records a probe that ended early); its pid gone, the record counts no more
echo 0 > "$T/h11"; rm -f "$T/w11" "$T/cgc.out"
LIASCAPE_MATRIX_THERMAL_WAITED=$T/w11 timeout -k 2 8 node "$T/cgc.js" "$ROOT/app/shell/thermal-gate.js" "$T/h11" nodelete > "$T/cgc.out" 2>&1 & p13=$!
stuck=""; until_ has_open "$T/w11"; sleep 0.3; rm -f "$T/h11"; wait $p13; r13=$?  # 124: it lived on (8 s at most)
a13=$(lib lt_thermal_waited "$T/w11"); sleep 0.4; b13=$(lib lt_thermal_waited "$T/w11")
[ $r13 != 0 ] && [ $r13 != 124 ] && ! grep -q '^go ' "$T/cgc.out" && grep -q "^ABORT the thermal gate: can't close" "$T/cgc.out" && [ "$a13" = "$b13" ] \
  && ok "a wait's close that can neither be written nor removed ends the probe before its cell (exit $r13), saying why" \
  || bad "a close neither written nor removed: exit $r13 (124: lived on), reads $a13 then $b13: $(tr '\n' ' ' < "$T/cgc.out")"
# every cell runner of every other probe (a probe that records cells: `results.push({ name, v })`): the gate awaited on
# the line before the runner's `let v;`, after its --only filter (and nightly skip), so a cell --only leaves out never
# waits for the drive
runners=0 gated=0 ungated=""
for f in "$ROOT"/app/shell/probe-*.js; do
  [ "$f" != "$P" ] && grep -qF 'results.push({ name, v })' "$f" || continue
  n=$(grep -cE '^ *let v;$' "$f")
  g=$(grep -B1 -E '^ *let v;$' "$f" | grep -cE '^ *await cellGate\(\);$')
  o=$(grep -B3 -E '^ *await cellGate\(\);$' "$f" | grep -cE '^ *if \(ONLY && !ONLY\.test\(name\)\) return;$')
  runners=$((runners + 1)); gated=$((gated + g))
  { [ "$n" -ge 1 ] && [ "$g" = "$n" ] && [ "$o" = "$n" ] && grep -qE 'ONLY = (E\.LIASCAPE_ONLY \? new RegExp\(E\.LIASCAPE_ONLY\) : null|require\("\./cell-filter"\)\(E\));' "$f" \
    && grep -qE '^const \{ cellGate \} = require\("\./thermal-gate"\);' "$f"; } || ungated="$ungated ${f##*/}"
done
[ "$runners" -ge 20 ] && [ -z "$ungated" ] && ok "each of the other $runners probes waits at the gate before each cell it runs, after its --only filter" \
  || bad "probes whose cell runner doesn't await cellGate() just before its cell, after its --only filter:$ungated ($runners probes)"
grep -qE '^HOLD=.*PROBE' "$M" && bad "test-ui-matrix.sh keeps no gate file for a probe other than probe-matrix" \
  || { grep -qE '^HOLD=\$\{LIASCAPE_MATRIX_THERMAL_HOLD:-\$T/thermal\.hold\}' "$M" && ok "test-ui-matrix.sh keeps the cell gate's file for every probe" \
       || bad "test-ui-matrix.sh's single-stack gate file is gone"; }

# ---- the player suite (scripts/test-player.sh, a stub nextest): nextest's slow-timeout counts all of a test's process, a
# wait in a run-wrapper too, so the suite runs in batches (a build, then --partition count:k/N) and the drive's gate sits
# between them, outside every test; each batch keeps nextest's retries and FLAKY lines, the run's exit is the suite's
cat > "$T/nextest" <<'X'
#!/usr/bin/env bash
k=single prev=""; for a in "$@"; do case $prev/$a in --partition/count:*) k=${a#count:}; k=${k%%/*} ;; esac; [ "$a" = --no-run ] && k=build; prev=$a; done
echo "$(date +%s%3N) $k $*" >> "$STUB_DIR/calls"
rc=0; [ -r "$STUB_DIR/act.$k" ] && . "$STUB_DIR/act.$k"
echo "     Summary [   0.100s] stub $k"
exit $rc
X
chmod +x "$T/nextest"
player() {  # a test-player.sh run with the stub, under the outer lock; 30 s at most
  rm -f "$T/st/calls"; mkdir -p "$T/st"
  out=$(LIASCAPE_TEST_LOCK_HELD=1 LIASCAPE_PLAYER_TEST_CMD=$T/nextest STUB_DIR=$T/st timeout -k 2 30 bash "$ROOT/scripts/test-player.sh" "$@" 2>&1); code=$?
}
calls() { awk '{ $1 = ""; print substr($0, 2) }' "$T/st/calls" 2>/dev/null | paste -sd '|'; }
rm -rf "$T/st"; mkdir -p "$T/st"; heat 50000
LIASCAPE_PLAYER_BATCHES=3 player -E 'test(=x)' -- --exact
[ $code = 0 ] && [ "$(calls)" = "build --no-run -E test(=x) -- --exact|1 --partition count:1/3 -E test(=x) -- --exact|2 --partition count:2/3 -E test(=x) -- --exact|3 --partition count:3/3 -E test(=x) -- --exact" ] \
  && [ "$(tail -n 1 <<<"$out")" = "PLAYER ok" ] && ok "the player suite: a build, then 3 batches, the arguments given after the partition" \
  || bad "player batches: exit $code, calls $(calls): $out"
# hot after the build and after batch 2: batch 1 and batch 3 wait until the drive is under RESUME, the cool-down
# happening outside every test process; this shell cools the drive 1.5 s after it saw the heat
echo 'heat() { echo "$1" > "$HEAT_FILE.new"; mv -f "$HEAT_FILE.new" "$HEAT_FILE"; }; heat 90000; : > "$STUB_DIR/hot.build"' > "$T/st/act.build"
echo 'heat() { echo "$1" > "$HEAT_FILE.new"; mv -f "$HEAT_FILE.new" "$HEAT_FILE"; }; heat 90000; : > "$STUB_DIR/hot.2"' > "$T/st/act.2"
cool_after() { local i; for i in $(seq 1 400); do [ -e "$T/st/hot.$1" ] && break; sleep 0.05; done; sleep 1.5; ms > "$T/st/cooled.$1"; heat 70000; }
( cool_after build; cool_after 2 ) &
LIASCAPE_PLAYER_BATCHES=3 HEAT_FILE=$T/hw/nvme0/hwmon0/temp2_input player
at() { awk -v k="$1" '$2 == k { print $1; exit }' "$T/st/calls"; }
c1=$(cat "$T/st/cooled.build" 2>/dev/null || echo 0) c2=$(cat "$T/st/cooled.2" 2>/dev/null || echo 0)
if [ $code = 0 ] && [ -n "$(at 3)" ] && [ "$(at 1)" -ge "$c1" ] && [ "$(at 3)" -ge "$c2" ] && [ $(( $(at 1) - c1 )) -lt 3000 ] && [ $(( $(at 3) - c2 )) -lt 3000 ] \
   && [ $(( c1 - $(at build) )) -ge 1400 ] && grep -q "at 90 °C — the player suite's batch 1 of 3 waits" <<<"$out" && grep -q "batch 3 of 3 waits" <<<"$out"; then
  ok "a hot drive holds the player suite's next batch (after the build, between batches) until it is under RESUME"
else bad "player gate: exit $code, build $(at build) cooled $c1 batch1 $(at 1), batch2 $(at 2) cooled $c2 batch3 $(at 3): $out"; fi
rm -f "$T/st"/act.* "$T/st"/hot.*; heat 50000
# results: a failing batch fails the run and the later ones still run (fail-fast is off); a build that fails stops it;
# every batch empty is nextest's "no tests" (4), some empty is a pass; a timing test skipped for load in any batch
echo 'echo "        FAIL [   0.200s] liascape-player::api a_test"; rc=100' > "$T/st/act.2"; echo 'rc=4' > "$T/st/act.3"
LIASCAPE_PLAYER_BATCHES=3 player
[ $code = 100 ] && [ "$(at 3)" != "" ] && [ "$(tail -n 1 <<<"$out")" = "PLAYER FAILED (exit 100)" ] && ok "a failing batch fails the run with nextest's exit, the later batches still run" \
  || bad "a failing batch: exit $code, calls $(calls): $out"
rm -f "$T/st"/act.*; echo 'rc=101' > "$T/st/act.build"
LIASCAPE_PLAYER_BATCHES=3 player
[ $code = 101 ] && [ "$(calls)" = "build --no-run" ] && ok "a build that fails stops the run with its exit, no batch runs" || bad "failed build: exit $code, calls $(calls): $out"
rm -f "$T/st"/act.*; for k in 1 2 3; do printf '%s\n' 'echo "error: no tests to run"; echo "(hint: use \`--no-tests\` to customize)"; rc=4' > "$T/st/act.$k"; done
LIASCAPE_PLAYER_BATCHES=3 player; e4=$code o4=$out
rm -f "$T/st/act.2"; LIASCAPE_PLAYER_BATCHES=3 player; e0=$code
[ $e4 = 4 ] && grep -q "^error: no tests to run (none matched" <<<"$o4" && [ $e0 = 0 ] && ! grep -qE '^error: no tests to run$|--no-tests. to customize' <<<"$out" \
  && ok "every batch empty is nextest's no-tests exit (4), said once; some empty is a pass, nextest's no-tests error hidden" \
  || bad "empty batches: all $e4 ($o4), some $e0: $out"
rm -f "$T/st"/act.*; printf '%s\n' 'printf "x a_timing_test\tbusy\n" >> "$LIASCAPE_LOAD_SKIPS"' > "$T/st/act.2"
LIASCAPE_PLAYER_BATCHES=3 player
[ $code = 75 ] && grep -q "SKIPPED FOR LOAD: 1 timing test" <<<"$out" && ok "a timing test skipped for load in one batch leaves the run incomplete (75)" || bad "skip in a batch: exit $code: $out"
rm -f "$T/st"/act.*
# one nextest run, as before: a partition of the caller's own, one batch, or the SSD guard off
LIASCAPE_PLAYER_BATCHES=3 player --partition hash:1/2; p1=$(calls)
LIASCAPE_PLAYER_BATCHES=1 player -E 'test(=x)'; p2=$(calls)
LIASCAPE_TEST_THERMAL=0 LIASCAPE_PLAYER_BATCHES=3 player; p3=$(calls)
[ "$p1" = "single --partition hash:1/2" ] && [ "$p2" = "single -E test(=x)" ] && [ "$p3" = single ] \
  && ok "the caller's own --partition, LIASCAPE_PLAYER_BATCHES=1 and LIASCAPE_TEST_THERMAL=0 run one nextest, unbatched" \
  || bad "unbatched: own partition $p1, one batch $p2, thermal off $p3"
# a zero-padded count is the number it says (03 = 3 batches, all three empty = no tests); 00 is refused like 0
for k in 1 2 3; do echo 'rc=4' > "$T/st/act.$k"; done
LIASCAPE_PLAYER_BATCHES=03 player; z3=$code zc=$(calls)
rm -f "$T/st"/act.*; LIASCAPE_PLAYER_BATCHES=00 player; z0=$code z0c=$(calls)
[ "$z3" = 4 ] && [ "$zc" = "build --no-run|1 --partition count:1/3|2 --partition count:2/3|3 --partition count:3/3" ] && [ "$z0" = 2 ] && [ -z "$z0c" ] \
  && ok "LIASCAPE_PLAYER_BATCHES=03 runs 3 batches, 00 is refused" || bad "zero-padded batches: 03 exit $z3 ($zc), 00 exit $z0 ($z0c)"

# ---- the wrapper's ceiling (bash scripts/test-lock.sh <command>, LIASCAPE_TEST_LOCK_MAX, 2 s here) grows by the time
# the drive held its run (a player suite's batch waiting at lt_thermal_wait), never by how long the drive is hot: a run
# that waited 1.5 s and then hung is ended 2 s + its wait after it began; a hung run with the drive hot all along, that
# never waited, is ended at 2 s
cat > "$T/wrap.sh" <<'SH'
. "$1/scripts/test-lock.sh"
echo 90000 > "$HEAT_FILE.new"; mv -f "$HEAT_FILE.new" "$HEAT_FILE"; : > "$2/wrap.hot"
echo $$ > "$2/wrap.pid"
[ "$3" = hang ] || lt_thermal_wait "a batch"
exec sleep 30
SH
wrapped() {  # $1 = wait | hang; prints "<exit> <ms from start to end>"; cools the drive 1.5 s after the run heats it
  local s e rc p; rm -f "$T/wrap.hot"; heat 50000; s=$(ms)
  HEAT_FILE=$T/hw/nvme0/hwmon0/temp2_input LIASCAPE_TEST_LOCK_MAX=2 timeout -k 2 30 \
    bash "$ROOT/scripts/test-lock.sh" bash "$T/wrap.sh" "$ROOT" "$T" "$1" > "$T/wrap-$1.out" 2>&1 & p=$!
  until [ -e "$T/wrap.hot" ] || ! kill -0 "$p" 2>/dev/null; do sleep 0.05; done
  [ "$1" = wait ] && { sleep 1.5; heat 50000; }
  wait "$p"; rc=$? e=$(ms); heat 50000
  echo "$rc $((e - s))"
}
read -r wa da <<<"$(wrapped wait)"; read -r wb db <<<"$(wrapped hang)"
[ "$wa" = 124 ] && [ "$da" -ge 3500 ] && [ "$da" -lt 7000 ] && grep -q "ceiling of 2 s" "$T/wrap-wait.out" \
  && ok "the wrapper's ceiling grows by the time the drive held its run (ended after ${da} ms: 2 s + its 1.5 s wait)" \
  || bad "the wrapper's ceiling and a run held by the drive: exit $wa after $da ms (2000 + its 1.5 s wait due): $(tr '\n' ' ' < "$T/wrap-wait.out")"
[ "$wb" = 124 ] && [ "$db" -ge 2000 ] && [ "$db" -lt 3500 ] \
  && ok "a hung wrapped run gains nothing while the drive is hot (ended after ${db} ms)" \
  || bad "a hung wrapped run, the drive hot: exit $wb after $db ms (2000 due): $(tr '\n' ' ' < "$T/wrap-hang.out")"

# a wait whose writer stalls (its shell stopped once it opened the wait, the drive cooling meanwhile) is credited only up
# to its last heartbeat plus the grace (LIASCAPE_TEST_THERMAL_GRACE, 1 s here): the run still ends, ~2 s + ~1 s after it
# began, never while the stopped shell's pid lives
stalled() {  # prints "<exit> <ms from start to end>"
  local s e rc p w; rm -f "$T/wrap.hot" "$T/wrap.pid"; heat 50000; s=$(ms)
  HEAT_FILE=$T/hw/nvme0/hwmon0/temp2_input LIASCAPE_TEST_LOCK_MAX=2 LIASCAPE_TEST_THERMAL_GRACE=1 timeout -k 2 30 \
    bash "$ROOT/scripts/test-lock.sh" bash "$T/wrap.sh" "$ROOT" "$T" stall > "$T/wrap-stall.out" 2>&1 & p=$!
  until grep -q 'waits for it to cool' "$T/wrap-stall.out" 2>/dev/null || ! kill -0 "$p" 2>/dev/null; do sleep 0.05; done
  read -r w < "$T/wrap.pid"; kill -STOP "$w" 2>/dev/null; heat 50000
  wait "$p"; rc=$? e=$(ms); kill -KILL "$w" 2>/dev/null
  echo "$rc $((e - s))"
}
read -r wc dc <<<"$(stalled)"
[ "$wc" = 124 ] && [ "$dc" -ge 2000 ] && [ "$dc" -lt 6500 ] && grep -q "ceiling of 2 s" "$T/wrap-stall.out" \
  && ok "a wait whose shell stalls stops growing the wrapper's ceiling at its last heartbeat (ended after ${dc} ms)" \
  || bad "the wrapper's ceiling and a stalled wait: exit $wc after $dc ms (~3000 due; 124 near 30000 = it grew while the stopped shell lived): $(tr '\n' ' ' < "$T/wrap-stall.out")"
# Ctrl-C (INT) or a hang-up (HUP) to the wrapper ends its command at once (`timeout`, started in the background, inherits
# SIGINT ignored, so the wrapper forwards a TERM) and the caller sees 128 + the signal. env gives the wrapper the INT a
# terminal's foreground job has (a background start here would ignore it)
sigwrap() {  # $1 = INT | HUP; prints "<exit> <ms from the signal to the end> <the command left running: yes | no>"
  local s e rc p c i left=no; rm -f "$T/sig.pid"
  LIASCAPE_TEST_LOCK_MAX=20 env --default-signal=INT,HUP bash "$ROOT/scripts/test-lock.sh" \
    bash -c 'echo $$ > "$1"; exec sleep 30' _ "$T/sig.pid" > "$T/sig-$1.out" 2>&1 & p=$!
  until [ -s "$T/sig.pid" ] || ! kill -0 "$p" 2>/dev/null; do sleep 0.05; done
  read -r c < "$T/sig.pid"; sleep 0.3; s=$(ms); kill "-$1" "$p"
  for i in $(seq 1 500); do kill -0 "$p" 2>/dev/null || break; sleep 0.05; done
  kill -0 "$p" 2>/dev/null && kill -KILL "$p"
  wait "$p"; rc=$? e=$(ms)
  kill -0 "$c" 2>/dev/null && { left=yes; kill -KILL "$c"; }
  echo "$rc $((e - s)) $left"
}
read -r ri di li <<<"$(sigwrap INT)"; read -r rh dh lh <<<"$(sigwrap HUP)"
[ "$ri" = 130 ] && [ "$di" -lt 3000 ] && [ "$li" = no ] && [ "$rh" = 129 ] && [ "$dh" -lt 3000 ] && [ "$lh" = no ] \
  && ok "INT or HUP to the wrapper ends its command at once (exit $ri after ${di} ms, $rh after ${dh} ms)" \
  || bad "a signal to the wrapper: INT exit $ri after $di ms (command left: $li), HUP exit $rh after $dh ms (left: $lh); 130 / 129 within 3 s due"
# the matrix's held first shard through the real wrapper (LIASCAPE_TEST_LOCK_MAX=2, shard 0's start held 4 s): the
# wrapper's total grows while the start is still held (start_ok's ceiling publishes the open wait), so the shard starts
d=$T/mxw; mkdir -p "$d"; s=$(ms)
MXD=$d MX_HELD=0 MX_LIVE=1 LIASCAPE_TEST_LOCK_HELD=1 LIASCAPE_TEST_LOCK_MAX=2 timeout -k 2 30 \
  bash "$ROOT/scripts/test-lock.sh" bash "$T/mx-run.sh" "$ROOT" 30 "$T/mx-shard" "$T/mx-start.sh" > "$d/out" 2>&1
rm2=$? e=$(ms); s0=""; for f in "$d"/start-*; do read -r p t < "$f" && kill "$p" 2>/dev/null; done
read -r _ s0 < "$d/start-0" 2>/dev/null
num "$s0" && [ $((s0 - s)) -ge 3900 ] && [ "$rm2" = 124 ] && [ $((e - s)) -ge 5900 ] && [ $((e - s)) -lt 9000 ] \
  && ok "the wrapper's total grows while the matrix's first shard start is held (it started at $((s0 - s)) ms, the run ended at $((e - s)) ms)" \
  || bad "the wrapper and a held first shard: shard 0 started at '${s0:+$((s0 - s))}' ms (4000 due), exit $rm2 at $((e - s)) ms (~6000 due): $(tr '\n' ' ' < "$d/out")"

[ $fail = 0 ] && echo "RESULT ok" || echo "RESULT failed"
exit $fail
