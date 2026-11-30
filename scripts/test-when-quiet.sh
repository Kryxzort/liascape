#!/usr/bin/env bash
# The player's timing tests on a busy machine (scripts/when-quiet.sh, scripts/test-player.sh) with a fake load average and a
# stub instead of nextest: quiet runs the test, busy waits, busy past the bound is a skip that the run's summary names
# and that is no pass; a failed first try is never skipped away; a bare nextest run never skips. And the flakes a nightly
# run logs (scripts/flake-log.sh nextest), and nextest.toml's timing tests all existing.
#   bash scripts/test-when-quiet.sh        LIASCAPE_KEEP_TMP=1 keeps the temp folder (the last line says where)
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd -P)
# no test lock: a few seconds of shell, nothing heavy; the suite under test takes it, on a private file
. "$ROOT/scripts/test-tmp.sh"
T=$(mktemp -d /tmp/liascape-quiet-XXXXXX)
trap 'rc=$?; trap - EXIT; lp_tmp_done "$T" /tmp/liascape-quiet- "$rc"' EXIT
fail=0; ok() { echo "PASS $1"; }; bad() { echo "FAIL $1"; fail=1; }
export LIASCAPE_LOADAVG=$T/loadavg LIASCAPE_QUIET_LOAD=10 LIASCAPE_QUIET_WAIT=1 LIASCAPE_TEST_LOCK=$T/lock LIASCAPE_TEST_THERMAL=0
export NEXTEST_BINARY_ID=player::api NEXTEST_TEST_NAME=a_timing_test FLAKE_LOG=$T/flakes.tsv
unset LIASCAPE_LOAD_SKIPS NEXTEST_ATTEMPT LIASCAPE_TEST_LOCK_HELD
load() { echo "$1 1.0 1.0 1/999 4242" > "$T/loadavg"; }
wq() { out=$(bash "$ROOT/scripts/when-quiet.sh" bash -c 'echo ran; exit 7' 2>&1); code=$?; }

load 9.99; wq
[ $code = 7 ] && grep -qx ran <<<"$out" && ok "quiet: the test runs, its exit code its own" || bad "quiet: exit $code: $out"
load 30.5; (sleep 2.5; load 2.0) & t0=$SECONDS; LIASCAPE_QUIET_WAIT=60 wq; waited=$((SECONDS - t0)); wait $!
[ $code = 7 ] && ! grep -q "running anyway" <<<"$out" && [ "$waited" -ge 2 ] && ok "busy: it waits and runs once the machine is quiet (${waited} s)" \
  || bad "busy then quiet: exit $code after ${waited} s (a run before 2 s proved nothing): $out"
load 10.0; LIASCAPE_LOAD_SKIPS=$T/s wq
[ $code = 0 ] && ! grep -qx ran <<<"$out" && grep -q $'^player::api a_timing_test\tload 10.0 after ' "$T/s" && ok "busy past the bound: not run, recorded" \
  || bad "busy: exit $code: $out / $(cat "$T/s" 2>&1)"
rm -f "$T/s"; NEXTEST_ATTEMPT=2 LIASCAPE_LOAD_SKIPS=$T/s wq
[ $code = 1 ] && [ ! -e "$T/s" ] && ok "a failed first try is never skipped on its retry" || bad "retry: exit $code: $out"
wq
[ $code = 7 ] && grep -q "running anyway" <<<"$out" && ok "without the runner (a skip would read as a pass) it runs anyway" || bad "bare: exit $code: $out"

# the runner: a stub nextest that puts one timing test through the wrapper
cat > "$T/nextest" <<X
#!/usr/bin/env bash
bash "$ROOT/scripts/when-quiet.sh" true
echo "   FLAKY 2/2 [  12.676s] (1/1) liascape-player::api crash_never_touches_other_outputs"
echo "     Summary [  24.942s] 1 test run: 1 passed (1 flaky), 184 skipped"
exit \${STUB_RC:-0}
X
chmod +x "$T/nextest"; export LIASCAPE_PLAYER_TEST_CMD=$T/nextest
run() { out=$(bash "$ROOT/scripts/test-player.sh" "$@" 2>&1); code=$?; }
load 1.0; run
[ $code = 0 ] && [ "$(tail -n 1 <<<"$out")" = "PLAYER ok" ] && [ ! -e "$FLAKE_LOG" ] && ok "a quiet run is a pass, nothing logged by day" || bad "quiet run: exit $code: $out"
load 30; run --nightly
[ $code = 75 ] && grep -q "SKIPPED FOR LOAD: 1 timing test" <<<"$out" && grep -q "player::api a_timing_test — load 30 .*-E 'test(=a_timing_test)'" <<<"$out" \
  && grep -qx "PLAYER INCOMPLETE skipped-for-load=1" <<<"$out" && ok "a run that skipped for load is incomplete and names the test" || bad "skipping run: exit $code: $out"
grep -q $'\tnightly\t.*\tliascape-player::api\tcrash_never_touches_other_outputs$' "$FLAKE_LOG" && ok "a nightly run logs its flakes" || bad "flake log: $(cat "$FLAKE_LOG" 2>&1)"
load 1.0; run --nightly; load 30
grep -q "has now failed in 2 runs" <<<"$out" && ok "a second nightly run of the same head counts as another run" || bad "same head twice: $out / $(cat "$FLAKE_LOG" 2>&1)"
STUB_RC=100 run
[ $code = 100 ] && grep -qxF "PLAYER FAILED (exit 100) skipped-for-load=1" <<<"$out" && ok "a failure stays a failure beside a skip" || bad "failing run: exit $code: $out"

# a renamed test would silently lose its wait
names=$(grep -oE 'test\(=[a-z0-9_]+\)' "$ROOT/src/player/.config/nextest.toml" | sed 's/test(=//; s/)//' | sort -u); n=0
for t in $names; do grep -rqE "^fn $t\(" "$ROOT/src/player/tests" && n=$((n + 1)) || bad "nextest.toml names $t, no such test"; done
[ "$n" -ge 4 ] && ok "nextest.toml's $n timing tests all exist" || bad "nextest.toml names only $n timing tests"
[ $fail = 0 ] && echo "RESULT ok" || echo "RESULT failed"
exit $fail
