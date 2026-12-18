#!/usr/bin/env bash
# One heavy test run at a time on this machine: the UI matrix runs 6 Electron shards, the player suite saturates the
# cores, and the live benchmark measures frame times; two at once make every timing- and count-based check meaningless
# (a load average of 3-4x the cores was seen with two agents' matrices overlapping). A second run doesn't fail: it waits
# its turn and says who holds the lock.
#
#   . scripts/test-lock.sh                    # at the top of a test script: hold the lock until the script exits
#   bash scripts/test-lock.sh <command …>     # run anything else under it (cargo test, scripts/bench-live-ui.mjs, …)
#
# LIASCAPE_TEST_LOCK_HELD=1 in the environment = an outer run holds it already (a suite that calls another one).
# LIASCAPE_TEST_LOCK=<path> overrides the lock file (default: $XDG_RUNTIME_DIR/liascape-tests.lock).
# LIASCAPE_TEST_LOCK_MAX=<seconds>: the wrapped command's ceiling (default 5400; 0 = none), grown by the time the drive
# really held the run (below: LIASCAPE_TEST_LOCK_WAITED), never by how long it is hot.
# The system SSD (LIASCAPE_TEST_THERMAL=0 = off): a drive that throttles turns IO-heavy runs into minutes-long stalls of the
# whole desktop, and this machine's froze it at 92 °C on its controller sensor while the composite one read ~25 °C lower,
# so the hottest of every NVMe sensor counts (LIASCAPE_TEST_NVME_HWMON_GLOB, default /sys/class/nvme/nvme*/hwmon*/temp*_input).
# LIASCAPE_TEST_THERMAL_PAUSE / _RESUME=<milli-°C> (default 85000 / 78000): that sensor idles at 69-75 (the mid-70s on a
# hot day) and climbed 7 °C in 30 s of IO, so PAUSE leaves the cells already running when it trips room below 92, and
# RESUME sits above the idle: much lower and a run would wait forever. Waiting here means no run has to remember to check.
# - Once the lock is taken a run waits while the drive is over PAUSE, until it is under RESUME, however long that takes,
#   saying the temperature every LIASCAPE_TEST_THERMAL_SAY s (default 180; polled every LIASCAPE_TEST_THERMAL_POLL s, 5).
# - While it is over RESUME a new holder first waits LIASCAPE_TEST_THERMAL_GAP s (default 120) after the previous one
#   ended: queued runs back to back never give the drive a moment to cool.
# - A run that starts stacks and cells of its own (scripts/test-ui-matrix.sh) asks again before each: lt_thermal_jobs caps
#   its stacks at 2 while the drive is over RESUME, lt_thermal_slot holds a stack's start, and lt_thermal_gate (called
#   every few seconds) keeps a file saying how many stacks may start a cell now (app/shell/thermal-gate.js waits on it):
#   none over PAUSE until the drive is under RESUME, 2 over RESUME, all below; a cell already running finishes. Its
#   ceiling grows stack by stack by the time each one really waited (lt_past_ceiling), never by how long the gate holds.
# - The wrapper (bash scripts/test-lock.sh <command>) gives its run a file, LIASCAPE_TEST_LOCK_WAITED, saying how long the
#   drive held it, and its ceiling grows by that: lt_thermal_wait writes each wait there (the player suite's batches), and
#   the matrix its most-held stack's own waits (lt_thermal_publish; its own ceiling ends a hung stack). A run that never
#   waits, a hung one, gains nothing however hot the drive is, nor one whose writer hangs or stops: an open wait counts
#   only up to its last heartbeat plus a grace (lt_thermal_waited).
# Guard: scripts/test-lock-thermal.sh
#
# The lock is held by a small helper beside the run, never by the run's own shell: an open lock fd is inherited by every
# child, and a child that outlives the run (dotnet's VBCSCompiler build server, a backend) would hold the lock for
# minutes with nothing behind it. The helper watches the run's pid and lets go within half a second of it exiting.

# the hottest NVMe temperature in milli-°C (every sensor of every drive), empty without one; `read`, not cat: a matrix
# run asks every few seconds
lt_nvme_temp() {
  local f v m=
  for f in ${LIASCAPE_TEST_NVME_HWMON_GLOB:-/sys/class/nvme/nvme*/hwmon*/temp*_input}; do
    [ -r "$f" ] && read -r v < "$f" 2>/dev/null || continue
    case $v in ''|*[!0-9]*) continue ;; esac
    if [ -z "$m" ] || [ "$v" -gt "$m" ]; then m=$v; fi
  done
  echo "$m"
}
__lt_off() { [ "${LIASCAPE_TEST_THERMAL:-1}" = 0 ]; }
__lt_pause() { echo "${LIASCAPE_TEST_THERMAL_PAUSE:-85000}"; }
__lt_resume() { echo "${LIASCAPE_TEST_THERMAL_RESUME:-78000}"; }
# true while the drive is over RESUME
lt_thermal_warm() { local t; __lt_off && return 1; t=$(lt_nvme_temp); [ -n "$t" ] && [ "$t" -ge "$(__lt_resume)" ]; }
# lt_thermal_wait [who]: over PAUSE, wait until under RESUME; never gives up
lt_thermal_wait() {
  __lt_off && return 0
  local pause resume t t0=$SECONDS said=$SECONDS
  pause=$(__lt_pause); resume=$(__lt_resume)
  t=$(lt_nvme_temp); [ -n "$t" ] && [ "$t" -gt "$pause" ] || return 0
  echo "test-lock: an NVMe drive is at $((t / 1000)) °C — ${1:-the run} waits for it to cool below $((resume / 1000)) °C" >&2
  # the wrapper's ceiling grows by this wait: an open one, with a heartbeat at each poll, counted while this shell lives
  # and only up to its last beat plus the grace (lt_thermal_waited), so a stalled shell stops growing it
  local run=${LIASCAPE_TEST_LOCK_WAITED:-} base w0
  [ -z "$run" ] || { base=$(lt_thermal_waited "$run"); w0=$(date +%s%3N); }
  while t=$(lt_nvme_temp); [ -z "$run" ] || __lt_put "$run" "$base $w0 $BASHPID $(date +%s%3N)"
        [ -n "$t" ] && [ "$t" -ge "$resume" ]; do
    if [ $((SECONDS - said)) -ge "${LIASCAPE_TEST_THERMAL_SAY:-180}" ]; then
      echo "test-lock: still $((t / 1000)) °C after $((SECONDS - t0)) s — waiting" >&2; said=$SECONDS
    fi
    sleep "${LIASCAPE_TEST_THERMAL_POLL:-5}"
  done
  [ -z "$run" ] || __lt_put "$run" "$(lt_thermal_waited "$run")"
  echo "test-lock: cooled to $((${t:-0} / 1000)) °C after $((SECONDS - t0)) s" >&2
}
# lt_thermal_jobs <n>: how many stacks a run may start now (at most 2 while the drive is over RESUME)
lt_thermal_jobs() { if [ "$1" -gt 2 ] && lt_thermal_warm; then echo 2; else echo "$1"; fi; }
# __lt_put <file> <line>: the whole line or nothing to a reader in another process (a probe, a ceiling watcher); the temp
# name is the writer's own
__lt_put() { printf '%s\n' "$2" > "$1.$BASHPID.new" && mv -f "$1.$BASHPID.new" "$1"; }
# lt_thermal_gate <file> <stacks>: while the drive holds some of a run's stacks back the file says "<how many may start a
# cell> <held since> <said at>" (epoch s; a probe reads it); gone when it holds none.
# One writer per file: the run's own loop (test-ui-matrix.sh calls this and lt_thermal_slot from one shell, in turn).
lt_thermal_gate() {
  local f=$1 n=$2 t="" now allow prev="" since="" said="" resume
  [ -e "$f" ] && read -r prev since said < "$f" 2>/dev/null
  resume=$(__lt_resume)
  if __lt_off || ! t=$(lt_nvme_temp) || [ -z "$t" ]; then allow=$n
  elif [ "$t" -gt "$(__lt_pause)" ] || { [ "$prev" = 0 ] && [ "$t" -ge "$resume" ]; }; then allow=0
  elif [ "$t" -ge "$resume" ]; then allow=2
  else allow=$n; fi
  [ "$allow" -gt "$n" ] && allow=$n
  now=$(date +%s)
  if [ "$allow" -ge "$n" ]; then
    [ -e "$f" ] || return 0
    rm -f "$f"
    echo "test-lock: the system SSD cooled to $((${t:-0} / 1000)) °C: every stack starts cells again (held $((now - ${since:-$now})) s)"
    return 0
  fi
  if [ "$allow" != "$prev" ]; then
    echo "test-lock: the system SSD is at $((t / 1000)) °C — new cells wait (stacks that may start one: $allow of $n; all under $((resume / 1000)) °C)"
    [ -n "$since" ] || since=$now
    said=$now
  elif [ $((now - said)) -ge "${LIASCAPE_TEST_THERMAL_SAY:-180}" ]; then
    echo "test-lock: still $((t / 1000)) °C — new cells have waited $((now - since)) s"; said=$now
  else return 0; fi
  __lt_put "$f" "$allow $since $said"
}
# lt_thermal_waited <file>: the ms one stack has waited for the drive (app/shell/thermal-gate.js keeps <file>, the run
# writes its start's wait there first). An open wait counts while its process lives: a dead one's would grow forever. The
# clock is read before the file, so a wait that closes after the read closed later than that clock: a read never comes
# out above a later one. An open wait with a fourth field, its writer's last heartbeat (lt_thermal_wait's, epoch ms), counts
# only up to that beat plus LIASCAPE_TEST_THERMAL_GRACE s (default 15: three polls): a writer stopped mid-wait (a SIGSTOP'd
# shell) lives on, and its wait would grow the wrapper's ceiling forever. Guard: scripts/test-lock-thermal.sh
lt_thermal_waited() {
  local now total=0 since="" pid="" beat="" end
  now=$(date +%s%3N)
  [ -e "$1" ] && read -r total since pid beat < "$1" 2>/dev/null
  case $total in ''|*[!0-9]*) total=0 ;; esac
  case $since in ''|*[!0-9]*) ;; *)
    end=$now
    case $beat in ''|*[!0-9]*) ;; *) [ $((beat + ${LIASCAPE_TEST_THERMAL_GRACE:-15} * 1000)) -lt "$end" ] && end=$((beat + ${LIASCAPE_TEST_THERMAL_GRACE:-15} * 1000)) ;; esac
    [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null && [ "$end" -gt "$since" ] && total=$((total + end - since)) ;;
  esac
  echo "$total"
}
# lt_past_ceiling <t0> <limit> <waited file>: true once a stack has run <limit> s (0 = none) since <t0> (epoch ms) plus the
# time it waited for the drive. Only its own waits count: a stack running a cell (a hung one too) gains nothing while the
# drive holds the others, however long. Guard: scripts/test-lock-thermal.sh
lt_past_ceiling() {
  [ "$2" -gt 0 ] || return 1
  [ $(( $(date +%s%3N) - $1 )) -ge $(( $2 * 1000 + $(lt_thermal_waited "$3") )) ]
}
# lt_thermal_publish <waited file …>: a run that keeps its stacks' waits itself (the UI matrix) tells the wrapper around it
# how long the drive held it: what its file said when the run first called this (the waits of commands before it) plus
# its most-held stack's own waits. The largest, not the least: each stack's own ceiling (lt_past_ceiling) ends a hung
# one, so the run lives no longer than its most-held stack may. A closed total, written whole and refreshed at each call:
# the stacks' open waits carry pids of the run's own namespaces. One writer per run (its parent, or a single stack's
# watcher), in one shell. Guard: scripts/test-lock-thermal.sh
lt_thermal_publish() {
  local f=${LIASCAPE_TEST_LOCK_WAITED:-} m=0 w x
  [ -n "$f" ] || return 0
  [ -n "${__lt_pub_base:-}" ] || __lt_pub_base=$(lt_thermal_waited "$f")
  for w in "$@"; do x=$(lt_thermal_waited "$w"); [ "$x" -gt "$m" ] && m=$x; done
  __lt_put "$f" "$((__lt_pub_base + m))"
}
# lt_thermal_slot <file> <stacks> <i> [<check …>]: stack i starts once the gate lets more than i stacks start cells; the
# run's own safety check (the matrix's memory floor) runs at every poll meanwhile, and its failure is the slot's, at once
lt_thermal_slot() {
  local f=$1 n=$2 i=$3 a
  shift 3
  while lt_thermal_gate "$f" "$n"; [ -e "$f" ] && read -r a _ < "$f" 2>/dev/null && [ "$i" -ge "$a" ]; do
    [ $# = 0 ] || "$@" || return
    sleep "${LIASCAPE_TEST_THERMAL_POLL:-5}"
  done
}
# while the drive is over RESUME: GAP after the previous holder ended (<lock>.end in epoch ms, written by its helper)
__lt_cooldown() {
  local end left
  lt_thermal_warm || return 0
  end=$(cat "$1.end" 2>/dev/null) || return 0
  case $end in ''|*[!0-9]*) return 0 ;; esac
  left=$(( end + ${LIASCAPE_TEST_THERMAL_GAP:-120} * 1000 - $(date +%s%3N) ))
  [ "$left" -gt 0 ] || return 0
  echo "test-lock: the system SSD is at $(( $(lt_nvme_temp) / 1000 )) °C — a $(( (left + 999) / 1000 )) s cool-down after the last run" >&2
  sleep "$((left / 1000)).$(printf '%03d' $((left % 1000)))"
}

__lt_lock() {
  [ -n "${LIASCAPE_TEST_LOCK_HELD:-}" ] && return 0
  local f=${LIASCAPE_TEST_LOCK:-${XDG_RUNTIME_DIR:-/tmp}/liascape-tests.lock} run=$$ ready
  ready=$(mktemp -u "${TMPDIR:-/tmp}/liascape-lock.XXXXXX")
  ( exec 9>>"$f"; flock 9 || exit 1; : >"$ready"
    while kill -0 "$run" 2>/dev/null; do sleep 0.5; done; date +%s%3N >"$f.end" ) </dev/null >/dev/null 2>&1 &
  local helper=$!
  disown 2>/dev/null || true
  local t0=$SECONDS said=""
  while [ ! -e "$ready" ]; do
    if [ -z "$said" ] && [ $((SECONDS - t0)) -ge 1 ]; then
      echo "test-lock: waiting for another test run — $(cat "$f.who" 2>/dev/null || echo unknown)" >&2; said=1
    fi
    kill -0 "$helper" 2>/dev/null || [ -e "$ready" ] || { echo "test-lock: couldn't take $f" >&2; return 1; }
    sleep 0.2
  done
  rm -f "$ready"
  [ -n "$said" ] && echo "test-lock: got it after $((SECONDS - t0)) s" >&2
  echo "pid $run since $(date +%T): ${__lt_what:-$0}" >"$f.who"
  __lt_cooldown "$f"
  lt_thermal_wait
  export LIASCAPE_TEST_LOCK_HELD=1 LIASCAPE_TEST_LOCK="$f"
}

# __lt_bounded <max s> <command …>: the wrapped command, ended once it has run <max> s plus the time the drive held it
# (LIASCAPE_TEST_LOCK_WAITED, its own file unless an outer wrapper's is set; only what was added since this one began).
# `timeout` with no limit of its own still does the ending: the command's process group, SIGKILL 10 s after the TERM;
# a TERM, INT or HUP to this shell ends it with a TERM. Its stdin is the caller's (bash gives a background job /dev/null).
# Guard: scripts/test-lock-thermal.sh § the wrapper's ceiling
__lt_bounded() {
  local max=$1 t0 base own="" hit="" rc s
  shift
  t0=$(date +%s%3N)
  if [ -z "${LIASCAPE_TEST_LOCK_WAITED:-}" ]; then
    LIASCAPE_TEST_LOCK_WAITED=$(mktemp "${TMPDIR:-/tmp}/liascape-lock-waited.XXXXXX") || return 1; own=1
    export LIASCAPE_TEST_LOCK_WAITED
  fi
  base=$(lt_thermal_waited "$LIASCAPE_TEST_LOCK_WAITED")
  timeout -k 10 0 "$@" <&0 &
  __lt_cmd=$! __lt_sig=""
  # a TERM for each: `timeout`, started in the background by this non-interactive shell, inherits SIGINT ignored (and
  # coreutils keeps an inherited ignore), so a forwarded INT would end nothing. The caller sees 128 + the signal it sent.
  for s in TERM INT HUP; do trap "__lt_sig=$s; kill -TERM \$__lt_cmd 2>/dev/null" "$s"; done
  while [ -z "$__lt_sig" ] && kill -0 "$__lt_cmd" 2>/dev/null; do
    if [ $(( $(date +%s%3N) - t0 )) -ge $(( max * 1000 + $(lt_thermal_waited "$LIASCAPE_TEST_LOCK_WAITED") - base )) ]; then
      echo "test-lock: '$*' passed its ceiling of $max s plus the $(( ($(lt_thermal_waited "$LIASCAPE_TEST_LOCK_WAITED") - base) / 1000 )) s the system SSD held it (LIASCAPE_TEST_LOCK_MAX) — stopping it" >&2
      hit=1; kill -TERM "$__lt_cmd" 2>/dev/null; break
    fi
    sleep 0.5
  done
  # a trapped signal ends a wait early, the command still running: wait again until it is gone
  while :; do wait "$__lt_cmd"; rc=$?; kill -0 "$__lt_cmd" 2>/dev/null || break; done
  [ -z "$own" ] || rm -f "$LIASCAPE_TEST_LOCK_WAITED" "$LIASCAPE_TEST_LOCK_WAITED".*.new
  [ -z "$__lt_sig" ] || exit $((128 + $(kill -l "$__lt_sig")))
  [ -z "$hit" ] || exit 124
  exit "$rc"
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  __lt_what="$0 $*"; __lt_lock
else
  [ $# -gt 0 ] || { echo "usage: bash scripts/test-lock.sh <command …>  (or source it from a test script)" >&2; exit 2; }
  __lt_what="$*"; __lt_lock
  # a hung one-off (a CDP script whose page was replaced under it) must not hold the machine forever: a ceiling, then
  # SIGTERM (and SIGKILL 10 s later). LIASCAPE_TEST_LOCK_MAX=<seconds>, 0 = none.
  max=${LIASCAPE_TEST_LOCK_MAX:-5400}
  [ "$max" -gt 0 ] || exec "$@"
  __lt_bounded "$max" "$@"
fi
