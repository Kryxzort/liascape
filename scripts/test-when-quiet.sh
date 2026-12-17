#!/usr/bin/env bash
# The player's timing tests on a busy machine (scripts/when-quiet.sh, scripts/test-player.sh) with a fake /proc/stat and
# /proc/diskstats (a ticker adds the busy jiffies of a chosen number of cores and the busy milliseconds of a chosen share of
# the system disk; no real disk load) and a stub instead of nextest: quiet runs the test, busy (cores or disk) waits,
# busy past the bound is a skip that the run's summary names and that is no pass; a test that fails while others use the
# machine during its run is that skip too, one that fails on a quiet machine fails; a failed first try is never skipped
# away at the gate; a bare nextest run never skips. And the flakes a nightly
# run logs (scripts/flake-log.sh nextest), and nextest.toml's timing tests all existing.
#   bash scripts/test-when-quiet.sh        LIASCAPE_KEEP_TMP=1 keeps the temp folder (the last line says where)
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd -P)
# no test lock: a few seconds of shell, nothing heavy; the suite under test takes it, on a private file
. "$ROOT/scripts/test-tmp.sh"
T=$(lp_tmp_make liascape-quiet)
fail=0; ok() { echo "PASS $1"; }; bad() { echo "FAIL $1"; fail=1; }
# a fake machine of 24 cores, whatever this one has: the bound (6) and the loads below are counts of its cores
n=24
export LIASCAPE_QUIET_CORES=$n LIASCAPE_PROC_STAT=$T/stat LIASCAPE_PROC_DISKSTATS=$T/diskstats LIASCAPE_QUIET_DISK=fake0 LIASCAPE_QUIET_BUSY=6 LIASCAPE_QUIET_WINDOW=0.4 LIASCAPE_QUIET_WAIT=1 LIASCAPE_TEST_LOCK=$T/lock LIASCAPE_TEST_THERMAL=0
export NEXTEST_BINARY_ID=player::api NEXTEST_TEST_NAME=a_timing_test FLAKE_LOG=$T/flakes.tsv
unset LIASCAPE_LOAD_SKIPS NEXTEST_ATTEMPT LIASCAPE_TEST_LOCK_HELD LIASCAPE_QUIET_DISK_BUSY
# the fake machine: every 0.1 s all cores' jiffies advance by 10 each (100 Hz), the busy ones' share counted as user time,
# and the system disk fake0's io_ticks (field 13, ms) by its busy percentage of those 100 ms; a disk wait shows only as
# iowait (field 6 of the cpu line), which a gate counting it as idle never sees. fake1, another drive, is always busy
echo 0 > "$T/cores"; echo 0 > "$T/disk"
( b=0; t=0; io=0; w=0; while :; do
    read -r c < "$T/cores"; read -r d < "$T/disk"; b=$((b + c * 10)); t=$((t + n * 10)); io=$((io + d)); w=$((w + d / 10))
    echo " 259 0 fake0 1 0 1 1 1 0 1 1 0 $io $io 0 0 0 0 0 0" > "$T/diskstats.new"
    echo " 259 1 fake1 1 0 1 1 1 0 1 1 0 $t $t 0 0 0 0 0 0" >> "$T/diskstats.new"; mv "$T/diskstats.new" "$T/diskstats"
    echo "cpu  $b 0 0 $((t - b - w)) $w 0 0 0 0 0" > "$T/stat.new"; mv "$T/stat.new" "$T/stat"; sleep 0.1
  done ) & ticker=$!
trap 'rc=$?; trap - EXIT; kill $ticker 2>/dev/null; lp_tmp_done "$T" liascape-quiet- "$rc"' EXIT
load() { echo "$1" > "$T/cores"; }; disk() { echo "$1" > "$T/disk"; }
wq() { out=$(bash "$ROOT/scripts/when-quiet.sh" bash -c 'echo ran; exit 7' 2>&1); code=$?; }

while [ ! -e "$T/stat" ] || [ ! -e "$T/diskstats" ]; do sleep 0.05; done
# the machine's cores that stay busy through a run are `load`; a test run that fails while the others use them is the machine's
load 5; wq
[ $code = 7 ] && grep -qx ran <<<"$out" && ok "quiet: the test runs, its exit code its own" || bad "quiet: exit $code: $out"
load $n; (sleep 2.5; load 1) & t0=$SECONDS; LIASCAPE_QUIET_WAIT=60 wq; waited=$((SECONDS - t0)); wait $!
[ $code = 7 ] && ! grep -q "running anyway" <<<"$out" && [ "$waited" -ge 2 ] && ok "busy: it waits and runs once the machine is quiet (${waited} s)" \
  || bad "busy then quiet: exit $code after ${waited} s (a run before 2 s proved nothing): $out"
load 6; LIASCAPE_LOAD_SKIPS=$T/s wq
[ $code = 0 ] && ! grep -qx ran <<<"$out" && grep -q $'^player::api a_timing_test\t6.0 cores busy, disk 0 % after ' "$T/s" && ok "busy past the bound: not run, recorded" \
  || bad "busy: exit $code: $out / $(cat "$T/s" 2>&1)"
rm -f "$T/s"; NEXTEST_ATTEMPT=2 LIASCAPE_LOAD_SKIPS=$T/s wq
[ $code = 1 ] && [ ! -e "$T/s" ] && ok "a failed first try is never skipped on its retry" || bad "retry: exit $code: $out"
# the default bound, set from the measurement in when-quiet.sh's header: a quarter of the cores, 6 of these 24
rm -f "$T/s"; load 5; out=$(env -u LIASCAPE_QUIET_BUSY LIASCAPE_LOAD_SKIPS=$T/s bash "$ROOT/scripts/when-quiet.sh" bash -c 'echo ran; exit 7' 2>&1); code=$?
[ $code = 7 ] && grep -qx ran <<<"$out" && [ ! -e "$T/s" ] && ok "the default bound: 5 of 24 cores busy is quiet" || bad "default bound, 5 busy: exit $code: $out"
rm -f "$T/s"; load 6; out=$(env -u LIASCAPE_QUIET_BUSY LIASCAPE_LOAD_SKIPS=$T/s bash "$ROOT/scripts/when-quiet.sh" bash -c 'echo ran; exit 7' 2>&1); code=$?
[ $code = 0 ] && ! grep -qx ran <<<"$out" && grep -q $'\t6.0 cores busy, disk 0 % after ' "$T/s" && ok "the default bound: 6 of 24 cores busy is busy" \
  || bad "default bound, 6 busy: exit $code: $out / $(cat "$T/s" 2>&1)"
wq
[ $code = 7 ] && grep -q "running anyway" <<<"$out" && ok "without the runner (a skip would read as a pass) it runs anyway" || bad "bare: exit $code: $out"
# a run during which others take the machine: the gate saw it quiet
rm -f "$T/s"; load 1
during() { out=$(bash "$ROOT/scripts/when-quiet.sh" bash -c "echo $1 > $T/cores; sleep 1.2; echo $2 > $T/cores; exit $3" 2>&1); code=$?; }
LIASCAPE_LOAD_SKIPS=$T/s during $n 1 7
[ $code = 0 ] && grep -q $'^player::api a_timing_test\tfailed while others used ' "$T/s" && ok "failed while others used the machine: skipped for load, named" \
  || bad "failed busy: exit $code: $out / $(cat "$T/s" 2>&1)"
rm -f "$T/s"; LIASCAPE_LOAD_SKIPS=$T/s during 1 1 7
[ $code = 7 ] && [ ! -e "$T/s" ] && ok "failed on a quiet machine: a failure" || bad "failed quiet: exit $code: $out"
LIASCAPE_LOAD_SKIPS=$T/s during $n 1 0
[ $code = 0 ] && [ ! -e "$T/s" ] && ok "passed while others used the machine: a pass, nothing recorded" || bad "passed busy: exit $code: $out"
load 1; during $n 1 7
[ $code = 7 ] && ok "failed busy under a bare nextest run (no skip list): still a failure" || bad "bare failed busy: exit $code: $out"
rm -f "$T/s"; NEXTEST_ATTEMPT=2 LIASCAPE_LOAD_SKIPS=$T/s during $n 1 7
[ $code = 7 ] && [ ! -e "$T/s" ] && ok "a retry that failed while others used the machine: a failure, not skipped" || bad "retry failed busy: exit $code: $out / $(cat "$T/s" 2>&1)"
# the cores the run used itself (8 real busy loops while the fake machine shows 6 busy, the bound: on a machine with
# fewer cores the loops still use at least as many as it shows) aren't others': a failure
rm -f "$T/s"; load 1
out=$(LIASCAPE_LOAD_SKIPS=$T/s bash "$ROOT/scripts/when-quiet.sh" bash -c "echo 6 > $T/cores; for i in 1 2 3 4 5 6 7 8; do timeout 1.5 sh -c 'while :; do :; done' & done; wait; echo 1 > $T/cores; exit 7" 2>&1); code=$?
[ $code = 7 ] && [ ! -e "$T/s" ] && ok "failed while its own processes used the cores: a failure" || bad "own cores: exit $code: $out / $(cat "$T/s" 2>&1)"
# the disk: a drive busy most of the time (another program's writes) breaks timing as surely as busy cores, and its waits
# count as idle CPU. Its share is held against LIASCAPE_QUIET_DISK_BUSY (default 50 %), cores near idle all along
rm -f "$T/s"; load 1; disk 90; LIASCAPE_LOAD_SKIPS=$T/s wq
[ $code = 0 ] && ! grep -qx ran <<<"$out" && grep -q $'^player::api a_timing_test\t1.0 cores busy, disk [0-9]* % after ' "$T/s" \
  && ok "the system disk 90 % busy, 1 core: not run, recorded" || bad "busy disk: exit $code: $out / $(cat "$T/s" 2>&1)"
rm -f "$T/s"; disk 90; (sleep 2.5; disk 5) & t0=$SECONDS; LIASCAPE_QUIET_WAIT=60 wq; waited=$((SECONDS - t0)); wait $!
[ $code = 7 ] && ! grep -q "running anyway" <<<"$out" && [ "$waited" -ge 2 ] && ok "busy disk: it waits and runs once the disk is quiet (${waited} s)" \
  || bad "busy disk then quiet: exit $code after ${waited} s: $out"
rm -f "$T/s"; disk 5; LIASCAPE_LOAD_SKIPS=$T/s wq
[ $code = 7 ] && grep -qx ran <<<"$out" && [ ! -e "$T/s" ] && ok "an idle disk (5 %) doesn't hold: the test runs" || bad "idle disk: exit $code: $out / $(cat "$T/s" 2>&1)"
rm -f "$T/s"; disk 30; LIASCAPE_LOAD_SKIPS=$T/s wq
[ $code = 7 ] && grep -qx ran <<<"$out" && [ ! -e "$T/s" ] && ok "a desktop's background IO (30 %) doesn't hold, another drive's doesn't count" || bad "30 % disk: exit $code: $out / $(cat "$T/s" 2>&1)"
rm -f "$T/s"; disk 90; LIASCAPE_QUIET_DISK=nosuch LIASCAPE_LOAD_SKIPS=$T/s wq
[ $code = 7 ] && grep -qx ran <<<"$out" && [ ! -e "$T/s" ] && ok "a disk the gate can't find holds nothing" || bad "no disk: exit $code: $out / $(cat "$T/s" 2>&1)"
rm -f "$T/s"; disk 5
diskduring() { out=$(bash "$ROOT/scripts/when-quiet.sh" bash -c "echo 90 > $T/disk; sleep 1.2; echo 5 > $T/disk; exit 7" 2>&1); code=$?; }
LIASCAPE_LOAD_SKIPS=$T/s diskduring
[ $code = 0 ] && grep -q $'^player::api a_timing_test\tfailed while others used ' "$T/s" && grep -q 'disk' "$T/s" \
  && ok "failed while the disk was busy: skipped for load, named" || bad "failed busy disk: exit $code: $out / $(cat "$T/s" 2>&1)"
disk 0

# the runner: a stub nextest that puts one timing test through the wrapper
cat > "$T/nextest" <<X
#!/usr/bin/env bash
bash "$ROOT/scripts/when-quiet.sh" true
echo "   FLAKY 2/2 [  12.676s] (1/1) liascape-player::api crash_never_touches_other_outputs"
echo "     Summary [  24.942s] 1 test run: 1 passed (1 flaky), 184 skipped"
exit \${STUB_RC:-0}
X
# one nextest run: the batches test-player.sh splits a run into have their own cases (scripts/test-lock-thermal.sh)
chmod +x "$T/nextest"; export LIASCAPE_PLAYER_TEST_CMD=$T/nextest LIASCAPE_PLAYER_BATCHES=1
run() { out=$(bash "$ROOT/scripts/test-player.sh" "$@" 2>&1); code=$?; }
load 1; run
[ $code = 0 ] && [ "$(tail -n 1 <<<"$out")" = "PLAYER ok" ] && [ ! -e "$FLAKE_LOG" ] && ok "a quiet run is a pass, nothing logged by day" || bad "quiet run: exit $code: $out"
load $n; run --nightly
[ $code = 75 ] && grep -q "SKIPPED FOR LOAD: 1 timing test" <<<"$out" && grep -q "player::api a_timing_test — [0-9.]* cores busy, disk [0-9]* % after .*-E 'test(=a_timing_test)'" <<<"$out" \
  && grep -qx "PLAYER INCOMPLETE skipped-for-load=1" <<<"$out" && ok "a run that skipped for load is incomplete and names the test" || bad "skipping run: exit $code: $out"
grep -q $'\tnightly\t.*\tliascape-player::api\tcrash_never_touches_other_outputs$' "$FLAKE_LOG" && ok "a nightly run logs its flakes" || bad "flake log: $(cat "$FLAKE_LOG" 2>&1)"
load 1; run --nightly; load $n
grep -q "has now failed in 2 runs" <<<"$out" && ok "a second nightly run of the same head counts as another run" || bad "same head twice: $out / $(cat "$FLAKE_LOG" 2>&1)"
STUB_RC=100 run
[ $code = 100 ] && grep -qxF "PLAYER FAILED (exit 100) skipped-for-load=1" <<<"$out" && ok "a failure stays a failure beside a skip" || bad "failing run: exit $code: $out"

# flake-log refuses what it can't log right: a non-zero exit naming the valid sources, nothing written
FL=$T/refuse.tsv; : > "$T/empty.out"; bad_args=0
refuse() { m=$(FLAKE_LOG=$FL bash "$ROOT/scripts/flake-log.sh" "$@" 2>&1); c=$?
  { [ $c != 0 ] && grep -q landing <<<"$m" && grep -q nightly <<<"$m" && [ ! -e "$FL" ]; } || { bad_args=1; bad "flake-log $*: exit $c, log $(cat "$FL" 2>/dev/null): $m"; }; }
refuse add day r s n; refuse add landing "" s n; refuse add landing r "" n; refuse add landing r s ""; refuse add landing r s
refuse nextest landing r "$T/none"; refuse nextest day r "$T/empty.out"; refuse frobnicate
[ $bad_args = 0 ] && ok "flake-log refuses a bad source, an empty argument, a missing output, an unknown command, writing nothing"

# a renamed test would silently lose its wait
names=$(grep -oE 'test\(=[a-z0-9_]+\)' "$ROOT/src/player/.config/nextest.toml" | sed 's/test(=//; s/)//' | sort -u); n=0
for t in $names; do grep -rqE "^fn $t\(" "$ROOT/src/player/tests" && n=$((n + 1)) || bad "nextest.toml names $t, no such test"; done
[ "$n" -ge 4 ] && ok "nextest.toml's $n timing tests all exist" || bad "nextest.toml names only $n timing tests"
[ $fail = 0 ] && echo "RESULT ok" || echo "RESULT failed"
exit $fail
