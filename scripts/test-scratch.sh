#!/usr/bin/env bash
# Hermetic test of the suites' scratch folders (scripts/test-tmp.sh): in RAM by default, on disk with
# LIASCAPE_TEST_SCRATCH=disk or when /dev/shm has less free than the run's cap (faked), a run stopped once its RAM folders
# pass that cap, and every folder removed on every exit: a normal one, SIGTERM, SIGINT, SIGKILL (by the run's guard), and
# a SIGKILL of the run and its guard (by the next run); a live run's folder, another pid namespace's and a kept one stay.
# A stand-in suite runs against private bases in this run's own folder (LIASCAPE_TEST_SHM_DIR / LIASCAPE_TEST_DISK_DIR):
# the real /dev/shm and /tmp are never scanned or touched. Its own folder ignores LIASCAPE_TEST_SCRATCH_CAP_MB: the
# stand-ins' bases live in it, and one writes 80 MB.
# Usage: bash scripts/test-scratch.sh   LIASCAPE_KEEP_TMP=1 keeps the temp folder. Last line `RESULT ok|fail`.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-lock.sh"   # one test run at a time on this machine
unset LIASCAPE_TEST_SCRATCH_CAP_MB
. "$ROOT/scripts/test-tmp.sh"
T=$(lp_tmp_make liascape-scrt)
cleanup() {
  rc=$?; trap - EXIT INT TERM HUP
  for p in $(cat "$T"/pids 2>/dev/null); do kill -KILL -- "-$p" 2>/dev/null; done
  lp_tmp_done "$T" liascape-scrt- "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
fail=0; ok() { echo "PASS $1"; }; bad() { echo "FAIL $1"; fail=1; }
SHM=$T/shm; DISK=$T/disk; mkdir -p "$SHM" "$DISK"
uid=$(id -u)

# The stand-in suite: makes a folder, says where, then exits / waits / fills it ($MODE).
cat >"$T/suite.sh" <<'EOF'
set -u
. "$ROOT/scripts/test-tmp.sh"
D=$(lp_tmp_make ${DISKFLAG:-} liascape-subj) || exit 3
trap 'rc=$?; trap - EXIT; lp_tmp_done "$D" liascape-subj- "$rc"' EXIT
trap 'exit 143' TERM; trap 'exit 130' INT
echo "$D $LIASCAPE_SCRATCH_CAP" >"$OUTF.tmp"; mv "$OUTF.tmp" "$OUTF"
case "$MODE" in
  exit) : ;;
  wait) sleep 60 & wait ;;
  fill) head -c $((80 * 1024 * 1024)) /dev/zero >"$D/big"; sleep 60 & wait ;;
  nest) echo "$LIASCAPE_SCRATCH_RUN|$LIASCAPE_SCRATCH_BASE|$LIASCAPE_SCRATCH_CAP" >"$OUTF.outer"
        LIASCAPE_TEST_SCRATCH_CAP_MB=99 bash -c '. "$ROOT/scripts/test-tmp.sh"
          echo "$LIASCAPE_SCRATCH_RUN|$LIASCAPE_SCRATCH_BASE|$LIASCAPE_SCRATCH_CAP" >"$OUTF.inner"' ;;
esac
EOF
n=0
# suite NAME [VAR=value…]: start it in its own session (SIGINT not ignored, as from a terminal); sets PID, D, CAP
suite() {
  local name=$1 un=() set=(); shift; n=$((n + 1))
  while [ $# -gt 0 ]; do if [ "$1" = -u ]; then un+=("$2"); shift 2; else set+=("$1"); shift; fi; done
  OUTF=$T/out.$n; ERRF=$T/err.$n
  env --default-signal=INT -u LIASCAPE_SCRATCH_RUN -u LIASCAPE_SCRATCH_BASE -u LIASCAPE_SCRATCH_CAP -u LIASCAPE_SCRATCH_UID -u LIASCAPE_KEEP_TMP \
    -u LIASCAPE_TEST_SCRATCH ROOT="$ROOT" OUTF="$OUTF" MODE=exit LIASCAPE_TEST_SHM_DIR="$SHM" LIASCAPE_TEST_DISK_DIR="$DISK" \
    LIASCAPE_TEST_SHM_FREE_MB=100000 LIASCAPE_TEST_SCRATCH_CAP_MB=100 LIASCAPE_TEST_SCRATCH_POLL=0.2 \
    "${set[@]}" bash -c 'for u in "$@"; do unset "$u"; done; exec setsid bash "$0"' "$T/suite.sh" "${un[@]}" >"$T/stdout.$n" 2>"$ERRF" &
  PID=$!; echo "$PID" >>"$T/pids"
  for _ in $(seq 1 100); do [ -s "$OUTF" ] && break; kill -0 "$PID" 2>/dev/null || break; sleep 0.05; done
  read -r D CAP <"$OUTF" 2>/dev/null || { D=""; CAP=""; }
  [ -n "$D" ] || bad "$name: the suite made no folder (exit, stderr: $(cat "$ERRF"))"
}
ends() { for _ in $(seq 1 100); do kill -0 "$PID" 2>/dev/null || return 0; sleep 0.05; done; return 1; }
gone() { for _ in $(seq 1 60); do [ ! -e "$1" ] && return 0; sleep 0.05; done; return 1; }
reg() { echo "${1%/*}/liascape-scratch-$uid/${1##*/}"; }

# 1. RAM by default, removed on a normal exit (folder and registry entry)
suite "ram"
wait "$PID"; rc=$?
case "$D" in "$SHM"/liascape-subj-??????) ok "a run's scratch is in RAM by default ($D)" ;; *) bad "default: scratch at '$D', not under $SHM" ;; esac
[ $rc = 0 ] && gone "$D" && [ ! -e "$(reg "$D")" ] && ok "a normal exit removes it and its registry entry" \
  || bad "normal exit: rc $rc, folder there: $([ -e "$D" ] && echo yes || echo no), entry there: $([ -e "$(reg "$D")" ] && echo yes || echo no)"

# 2. the switch to disk
suite "disk" LIASCAPE_TEST_SCRATCH=disk
wait "$PID"
case "$D" in "$DISK"/liascape-subj-??????) ok "LIASCAPE_TEST_SCRATCH=disk puts it on disk" ;; *) bad "disk switch: scratch at '$D'" ;; esac
gone "$D" && ok "a disk run's scratch is removed on exit too" || bad "disk run left $D"
[ ! -s "$ERRF" ] && ok "the switch is quiet" || bad "the switch said: $(cat "$ERRF")"

# 3. the fallback when /dev/shm is short
suite "short" LIASCAPE_TEST_SHM_FREE_MB=50
wait "$PID"
case "$D" in "$DISK"/*) ok "less free in /dev/shm than the cap puts the run on disk" ;; *) bad "short shm: scratch at '$D'" ;; esac
grep -q "scratch: on disk ($DISK): $SHM has 50 MB free, under this run's cap of 100 MB" "$ERRF" \
  && ok "and says why on stderr" || bad "short shm said: $(cat "$ERRF")"
suite "tiny cap" LIASCAPE_TEST_SCRATCH_CAP_MB=10
wait "$PID"
case "$D" in "$DISK"/*) ok "a cap under 64 MB puts the run on disk" ;; *) bad "tiny cap: scratch at '$D'" ;; esac

# 4. the cap: its default, the --disk folders outside it, and a run over it stopped
want=$(( $(awk '/^MemAvailable:/ { print int($2 / 1024) }' /proc/meminfo) / 4 )); [ "$want" -le 4096 ] || want=4096
suite "default cap" -u LIASCAPE_TEST_SCRATCH_CAP_MB
wait "$PID"
d=$((CAP - want)); [ "${d#-}" -le 64 ] && ok "the default cap is a quarter of MemAvailable, at most 4096 MB ($CAP MB)" \
  || bad "default cap $CAP MB, expected ~$want"
suite "disk folder" DISKFLAG=--disk
wait "$PID"
case "$D" in "$DISK"/*) ok "lp_tmp_make --disk puts a folder on disk in a RAM run" ;; *) bad "--disk: '$D'" ;; esac
suite "over cap" MODE=fill LIASCAPE_TEST_SCRATCH_CAP_MB=64
if ends; then
  wait "$PID"; rc=$?
  [ $rc = 143 ] && ok "a run past its RAM cap is stopped with SIGTERM" || bad "over cap: exit $rc"
  grep -q "this run put [0-9]* MB in RAM, over its cap of 64 MB, and was stopped" "$T/stdout.$n" \
    && ok "and its last words say why" || bad "over cap said: $(cat "$T/stdout.$n")"
  gone "$D" && ok "its scratch is removed" || bad "over cap left $D"
else bad "a run 16 MB over its cap still runs"; fi

# a suite another one runs (a matrix shard, a suite under test) is part of its run: one tag, base, cap and guard
suite "nested" MODE=nest
wait "$PID"
[ -s "$OUTF.outer" ] && [ "$(cat "$OUTF.inner" 2>/dev/null)" = "$(cat "$OUTF.outer")" ] \
  && ok "a suite the run starts inherits its scratch (one tag, base and cap)" \
  || bad "nested run: outer '$(cat "$OUTF.outer" 2>/dev/null)', inner '$(cat "$OUTF.inner" 2>/dev/null)'"

# a /dev/shm mounted noexec can't hold the binaries suites copy in and run: disk (a real noexec tmpfs, in a mount namespace)
NX=$T/noexec; mkdir -p "$NX"
n=$((n + 1)); OUTF=$T/out.$n; ERRF=$T/err.$n
env -u LIASCAPE_SCRATCH_RUN -u LIASCAPE_SCRATCH_BASE -u LIASCAPE_SCRATCH_CAP -u LIASCAPE_SCRATCH_UID LIASCAPE_TEST_SCRATCH_CAP_MB=100 \
  ROOT="$ROOT" OUTF="$OUTF" MODE=exit LIASCAPE_TEST_SHM_DIR="$NX" LIASCAPE_TEST_DISK_DIR="$DISK" \
  unshare -rm bash -c 'mount -t tmpfs -o noexec,size=128m none "$LIASCAPE_TEST_SHM_DIR" && exec bash "$0"' "$T/suite.sh" 2>"$ERRF"
read -r D CAP <"$OUTF" 2>/dev/null || D=""
case "$D" in "$DISK"/*) ok "a noexec /dev/shm puts the run on disk" ;; *) bad "noexec shm: scratch at '$D' ($(cat "$ERRF"))" ;; esac
grep -q "scratch: on disk ($DISK): $NX is mounted noexec" "$ERRF" && ok "and says why" || bad "noexec said: $(cat "$ERRF")"

# 5. SIGTERM and SIGINT
for sig in TERM INT; do
  suite "$sig" MODE=wait
  kill -"$sig" "$PID"
  ends && gone "$D" && [ ! -e "$(reg "$D")" ] && ok "SIGTERM/SIGINT ($sig): the run's trap removes its scratch" \
    || bad "SIG$sig left $D (running: $(kill -0 "$PID" 2>/dev/null && echo yes || echo no))"
done

# 6. SIGKILL: the run's guard removes it
suite "kill" MODE=wait
kill -KILL "$PID"; wait "$PID" 2>/dev/null
gone "$D" && [ ! -e "$(reg "$D")" ] && ok "SIGKILL: the guard removes a killed run's scratch" || bad "SIGKILL: $D still there"

# 7. SIGKILL of the run and its guard: the next run reaps it, never a live run's, another pid namespace's or a kept one
suite "kept" MODE=exit LIASCAPE_KEEP_TMP=1; wait "$PID"; KEPT=$D
grep -q "kept $KEPT" "$T/stdout.$n" && [ -d "$KEPT" ] && ok "LIASCAPE_KEEP_TMP=1 keeps the folder" || bad "kept: $(cat "$T/stdout.$n")"
suite "live" MODE=wait; LIVE=$D; LIVEPID=$PID
suite "killall" MODE=wait; DEAD=$D
kill -KILL -- "-$PID"; wait "$PID" 2>/dev/null; sleep 0.6
[ -d "$DEAD" ] && ok "(the run and its guard killed: the folder is left)" || bad "the folder went with no guard alive: the next run's reap proves nothing"
ns=$(readlink /proc/self/ns/pid); ns=${ns#*[}; ns=${ns%]}
mkdir "$SHM/liascape-subj-otherns" "$SHM/liascape-subj-reused"
printf '1 1 %s' "$((ns + 1))" >"$(reg "$SHM/liascape-subj-otherns")"   # a run in another pid namespace
printf '%s 1 %s' "$$" "$ns" >"$(reg "$SHM/liascape-subj-reused")"      # a live pid now, but another process: reused
suite "next" MODE=exit; wait "$PID"
grep -q "scratch: removed 2 folder(s) a killed test run left" "$ERRF" && ok "the next run says it reaped" || bad "next run said: $(cat "$ERRF")"
[ ! -e "$DEAD" ] && [ ! -e "$(reg "$DEAD")" ] && ok "the next run reaps a run killed with its guard" || bad "the next run left $DEAD"
[ ! -e "$SHM/liascape-subj-reused" ] && ok "a reused pid doesn't keep a dead run's folder" || bad "reused pid: folder kept"
[ -d "$LIVE" ] && [ -e "$(reg "$LIVE")" ] && ok "a live run's folder is left alone" || bad "a live run's folder was reaped"
[ -d "$SHM/liascape-subj-otherns" ] && ok "another pid namespace's folder is left alone" || bad "another namespace's folder was reaped"
[ -d "$KEPT" ] && ok "a kept folder is never reaped" || bad "a kept folder was reaped"
kill -TERM "$LIVEPID"; PID=$LIVEPID; ends && gone "$LIVE" || bad "the live run left $LIVE"

[ $fail = 0 ] && echo "RESULT ok" || { echo "RESULT fail"; exit 1; }
