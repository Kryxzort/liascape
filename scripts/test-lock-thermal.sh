#!/usr/bin/env bash
# The test lock's SSD guard (scripts/test-lock.sh) against a fake NVMe hwmon tree (LIASCAPE_TEST_NVME_HWMON_GLOB), with
# short polls: a run that starts cells of its own (the UI matrix, app/shell/thermal-gate.js) holds new cells mid-run while
# the drive is over PAUSE and lets them go once it is under RESUME, a cell already running finishing; while it is over
# RESUME only 2 stacks start cells and a run starts at most 2; a lock holder waits for a hot drive however long it
# takes, saying the temperature as it goes; a new holder waits a cool-down gap after the previous one ended while the
# drive is warm; LIASCAPE_TEST_THERMAL=0 turns all of it off. And the matrix's wiring of each of these.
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
unset LIASCAPE_TEST_LOCK_HELD LIASCAPE_TEST_THERMAL LIASCAPE_TEST_THERMAL_PAUSE LIASCAPE_TEST_THERMAL_RESUME
ms() { date +%s%3N; }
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
allowed() { local a; [ -e "$H" ] && read -r a _ < "$H" 2>/dev/null && echo "$a" || echo none; }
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
# the gate counts whole seconds at its own ticks: within 2 s of what this shell saw
held=$(lib lt_thermal_held "$H") want=$(( (C - A + E - D) / 1000 ))
[ "$held" -ge $((want - 2)) ] && [ "$held" -le $((want + 2)) ] && ok "the held seconds are counted for the run's ceiling ($held s, ~$want s seen)" || bad "held: $held, ~$want s seen"
kill $gw 2>/dev/null; wait $gw 2>/dev/null

# ---- the held seconds read from another process (a single stack's ceiling watcher) while the gate holds and releases
# cells again and again: a read never comes out lower than an earlier one (a release half-written) nor higher than a
# later one (the closed hold counted twice)
H4=$T/h4; heat 50000
( e=$(( $(ms) + 9000 )); while [ "$(ms)" -lt $e ]; do heat 90000; sleep 1.1; heat 70000; sleep 0.15; done; heat 50000 ) & tg=$!
( while kill -0 $tg 2>/dev/null; do lib lt_thermal_gate "$H4" 1 >>"$T/h4.out" 2>&1; done ) & gw=$!
LIASCAPE_TEST_LOCK_HELD=1 bash -c '. "$1/scripts/test-lock.sh"; e=$(( $(date +%s%3N) + 9000 )); n=0; p=0; bad=0; seen=""
  while [ "$(date +%s%3N)" -lt $e ]; do v=$(lt_thermal_held "$2"); n=$((n + 1)); seen="$seen $v"; [ "$v" -lt "$p" ] && bad=$((bad + 1)); p=$v; done
  echo "$n $bad $p"; echo "$seen" | tr " " "\n" | uniq -c | tr "\n" " " >&2' _ "$ROOT" "$H4" > "$T/h4.reads" 2>"$T/h4.seq"
wait $tg; kill $gw 2>/dev/null; wait $gw 2>/dev/null
read -r reads drops last < "$T/h4.reads"; holds=$(grep -c "cooled to" "$T/h4.out")
[ "${reads:-0}" -ge 200 ] && [ "$holds" -ge 5 ] && [ "${drops:-1}" = 0 ] && ok "the held seconds, read beside $holds holds and releases ($reads reads): never back down" \
  || bad "held seconds read beside the gate: $reads reads, $drops went back down, $holds holds: $(cat "$T/h4.seq")"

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
grep -qE '^ *lt_thermal_slot "\$HOLD" "\$JOBS" "\$i" mem_ok \|\| \{ .*ABORT: only .*exit 3; \}' "$ROOT/scripts/test-ui-matrix.sh" \
  && ok "test-ui-matrix.sh gives each shard start's wait its memory floor and aborts the run on it" \
  || bad "test-ui-matrix.sh's shard start wait doesn't run the memory floor (lt_thermal_slot … mem_ok || { … ABORT … exit 3; })"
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
grep -q 'lt_thermal_jobs' "$M" && grep -q 'lt_thermal_slot' "$M" && [ "$(grep -c 'lt_thermal_gate' "$M")" -ge 2 ] && grep -q 'lt_thermal_held' "$M" \
  && grep -q 'LIASCAPE_MATRIX_THERMAL_HOLD=' "$M" && ok "test-ui-matrix.sh caps its stacks, gates each shard's start and keeps the cell gate (both modes)" \
  || bad "test-ui-matrix.sh lost a thermal hook (lt_thermal_jobs / _slot / _gate ×2 / _held, LIASCAPE_MATRIX_THERMAL_HOLD)"
# awaited, on its own statement, in the loop that starts each cell / fuzz run, before the cell's heartbeat: an un-awaited
# call would let the cell start at once
aw='^ *await thermalGate\(E\.LIASCAPE_MATRIX_THERMAL_HOLD, SHARD \? SHARD\[0\] : 0\);'
[ "$(grep -B3 'heartbeat(name, "start")' "$P" | grep -cE "$aw")" = 1 ] && [ "$(grep -B3 'await fuzzRun(p)' "$P" | grep -cE "$aw")" = 1 ] \
  && [ "$(grep -cE 'thermalGate\(' "$P")" = "$(grep -cE "$aw" "$P")" ] \
  && ok "probe-matrix.js waits at the gate before each cell and each fuzz run" || bad "probe-matrix.js doesn't wait at the thermal gate before a cell / fuzz run"

[ $fail = 0 ] && echo "RESULT ok" || echo "RESULT failed"
exit $fail
