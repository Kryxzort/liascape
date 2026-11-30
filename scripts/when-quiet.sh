#!/usr/bin/env bash
# Run one of the player's timing tests once the machine is quiet: nextest's run-wrapper for the tests that judge wall-clock
# pacing (src/player/.config/nextest.toml lists them). On a busy machine they fail for the machine, so each waits for the
# 1-minute load average to fall below LIASCAPE_QUIET_LOAD, at most LIASCAPE_QUIET_WAIT seconds. Still busy then:
#  - under scripts/test-player.sh (LIASCAPE_LOAD_SKIPS=<file>) the test is skipped for load and recorded there; that run says
#    so in its summary and isn't a pass. A test whose first try failed is never skipped on its retry: it fails.
#  - under a bare `cargo nextest run`, which would report a skip as a pass, it runs anyway.
#   bash scripts/when-quiet.sh <test binary> <args…>      LIASCAPE_LOADAVG=<file>: instead of /proc/loadavg (tests)
# The wait is well under nextest's slow-timeout (300 s), which counts it.      Guard: scripts/test-when-quiet.sh
# Quiet = a load under a quarter of the cores (6 on 24), at least 2: an idle desktop's own load is near 1. Measured on 24 cores: all four pass at load 2.7-23.9 when the load
# is busy threads alone, but failed together at load 7-12 when it was other suites' players, decoders and builds; nothing
# has failed below 7. The load average is a proxy for that contention, not its measure.
n=$(nproc 2>/dev/null || echo 8)
max=${LIASCAPE_QUIET_LOAD:-$(( n / 4 > 2 ? n / 4 : 2 ))} wait=${LIASCAPE_QUIET_WAIT:-120}
test="${NEXTEST_BINARY_ID:-?} ${NEXTEST_TEST_NAME:-?}"
busy() { read -r load _ < "${LIASCAPE_LOADAVG:-/proc/loadavg}" || return 1; awk -v l="$load" -v m="$max" 'BEGIN { exit !(l >= m) }'; }
while busy; do
  if [ "$SECONDS" -lt "$wait" ]; then sleep 2; continue; fi
  if [ "${NEXTEST_ATTEMPT:-1}" -gt 1 ]; then
    echo "when-quiet: it failed, and the machine (load $load, quiet is below $max) is too busy to run it again" >&2; exit 1
  elif [ -n "${LIASCAPE_LOAD_SKIPS:-}" ]; then
    printf '%s\tload %s after %s s\n' "$test" "$load" "$SECONDS" >> "$LIASCAPE_LOAD_SKIPS" && exit 0
    echo "when-quiet: the machine is busy and the skip couldn't be recorded in $LIASCAPE_LOAD_SKIPS" >&2; exit 1
  fi
  echo "when-quiet: the machine is busy (load $load, quiet is below $max) after $SECONDS s: running anyway, its timing proves nothing" >&2; break
done
exec "$@"
