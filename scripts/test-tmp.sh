# Sourced by the test scripts (scripts/test-*.sh, the on-machine batteries): ONE rule for a test's temp folder.
#   - lp_tmp_make NAME makes it, in RAM (/dev/shm) unless this run's scratch is on disk (below);
#   - it is removed when the run ends, pass, fail or interrupt (call lp_tmp_done from the EXIT trap), and after a SIGKILL
#     by the run's guard (or, if that died too, by the next run that sources this file);
#   - LIASCAPE_KEEP_TMP=1 keeps it whole (on disk) and the last line says where;
#   - a FAILED run keeps only what a human reads (*.log, *.png, *.jsonl, *.txt up to 20 MB) under a new /tmp/liascape-fail-*
#     folder (or the folder given as the 4th argument) and the last line says where.
# It deletes the folder outright, not with `trash`: trash on /tmp moves it into /tmp/.Trash-<uid> on the same disk, which
# frees nothing (103 GB of dead test folders piled up there). Only folders this helper made are touched.
#
#   . "$ROOT/scripts/test-tmp.sh"
#   T=$(lp_tmp_make liascape-xx)            # --disk first: a build tree, a download, an npm install (they stay on disk)
#   cleanup() { rc=$?; trap - EXIT INT TERM HUP; …stop processes…; lp_tmp_done "$T" liascape-xx- "$rc"; }
#
# Scratch in RAM: test IO on the system SSD heated it to 92 °C and froze the desktop, and a suite's private HOME, its
# settings writes, logs and screenshots need no disk. A run (the first script that sources this; what it starts inherits
# the run through LIASCAPE_SCRATCH_RUN) decides once where its scratch goes:
#   - LIASCAPE_TEST_SCRATCH=disk (or LIASCAPE_KEEP_TMP=1, a kept folder must not pin RAM): /tmp, as before;
#   - else /dev/shm, if it has at least the run's cap free: LIASCAPE_TEST_SCRATCH_CAP_MB, default a quarter of
#     MemAvailable, at most 4096 MB; a cap under 64 MB, too little free in /dev/shm or a noexec one (suites run the
#     binaries they copy in) puts the run on disk, said on stderr.
#   The guard (a small process beside the run) sums the run's RAM folders every LIASCAPE_TEST_SCRATCH_POLL s (2): over the
#   cap it stops the run (SIGTERM, so its traps clean up) and lp_tmp_done says why: past the cap the desktop runs out of
#   memory instead of the drive overheating. Once the run's pid is gone it removes whatever folders the run left.
# Every folder is registered in <base>/liascape-scratch-<uid>/ with its run's pid, start time and pid namespace, so a dead
# run's folders are told apart from a live one's even after the pid is reused; a run in another pid namespace is left
# alone. Tests: LIASCAPE_TEST_SHM_DIR / LIASCAPE_TEST_DISK_DIR replace /dev/shm and /tmp, LIASCAPE_TEST_SHM_FREE_MB fakes
# the free space. Guard: scripts/test-scratch.sh

__lp_ram_base() { echo "${LIASCAPE_TEST_SHM_DIR:-/dev/shm}"; }
__lp_disk_base() { echo "${LIASCAPE_TEST_DISK_DIR:-/tmp}"; }
# the registry of base $1, named by the uid the run started as (inside `unshare -r` the same user reads as 0)
__lp_reg() { echo "$1/liascape-scratch-${LIASCAPE_SCRATCH_UID:-$(id -u)}"; }
# a process's start time (clock ticks since boot; with the pid it names one process), empty when it's gone
__lp_proc_start() { local s; s=$(cat "/proc/$1/stat" 2>/dev/null) || return 1; s=${s##*) }; set -- $s; echo "${20}"; }
__lp_ns() { local n; n=$(readlink /proc/self/ns/pid 2>/dev/null) || return 1; n=${n#*[}; echo "${n%]}"; }
# a run tag ("pid start pidns"): 0 = its process lives, 1 = it is gone, 2 = can't tell (another pid namespace, a bad tag)
__lp_owner_state() {
  local pid start ns rest; read -r pid start ns rest <<<"$1"
  case "$pid$start$ns" in ''|*[!0-9]*) return 2 ;; esac
  [ "$ns" = "$(__lp_ns)" ] || return 2
  [ "$(__lp_proc_start "$pid")" = "$start" ] && return 0
  return 1
}
# the folders a run made (by its tag), one per line; $2 = ram|any
__lp_run_dirs() {
  local b e
  for b in "$(__lp_ram_base)" $([ "${2:-any}" = ram ] || __lp_disk_base); do
    for e in "$(__lp_reg "$b")"/liascape-*; do
      [ -f "$e" ] && [ "${e%.overcap}" = "$e" ] && [ "$(head -c 200 "$e")" = "$1" ] && echo "$b/${e##*/}"
    done
  done
  return 0
}
__lp_rm() {   # a registered folder and its entry
  local d=$1 e; e="$(__lp_reg "${d%/*}")/${d##*/}"
  if [ -d "$d" ] && [ ! -L "$d" ]; then chmod -R u+rwx -- "$d" 2>/dev/null; rm -rf -- "$d"; fi
  rm -f -- "$e" "$e.overcap"
}

# lp_tmp_reap: remove the folders of runs that are gone (killed with their guard). Called when a run starts.
lp_tmp_reap() {
  local b e r st n=0
  for b in "$(__lp_ram_base)" "$(__lp_disk_base)"; do
    r=$(__lp_reg "$b"); [ -d "$r" ] && [ ! -L "$r" ] && [ -O "$r" ] || continue
    for e in "$r"/liascape-*; do
      [ -f "$e" ] && [ "${e%.overcap}" = "$e" ] || continue
      st=0; __lp_owner_state "$(head -c 200 "$e")" || st=$?; [ $st = 1 ] || continue
      __lp_rm "$b/${e##*/}"; n=$((n + 1))
    done
  done
  [ $n = 0 ] || echo "scratch: removed $n folder(s) a killed test run left" >&2
}

__lp_guard() {   # $1 = run tag, $2 = cap in MB (empty: on disk, no cap)
  local run=$1 cap=$2 poll=${LIASCAPE_TEST_SCRATCH_POLL:-2} over="" mb d fd st
  set +e; set +o pipefail   # a caller's errexit must not end the guard on a test that is merely false
  cd / || return
  for fd in /proc/$BASHPID/fd/*; do fd=${fd##*/}; case $fd in 0|1|2|255|*[!0-9]*) ;; *) eval "exec $fd>&-" ;; esac; done
  while __lp_owner_state "$run"; do
    if [ -n "$cap" ] && [ -z "$over" ]; then
      mb=$(__lp_run_dirs "$run" ram | tr '\n' '\0' | xargs -0 -r du -smc 2>/dev/null | tail -n 1 | cut -f1)
      if [ "${mb:-0}" -gt "$cap" ]; then
        over=1
        for d in $(__lp_run_dirs "$run" ram); do
          echo "scratch: this run put ${mb} MB in RAM, over its cap of ${cap} MB, and was stopped — rerun with LIASCAPE_TEST_SCRATCH=disk or a higher LIASCAPE_TEST_SCRATCH_CAP_MB" \
            >"$(__lp_reg "${d%/*}")/${d##*/}.overcap"
        done
        kill -TERM "${run%% *}" 2>/dev/null
      fi
    fi
    sleep "$poll"
  done
  st=0; __lp_owner_state "$run" || st=$?; [ $st = 1 ] || return 0
  [ -z "${LIASCAPE_KEEP_TMP:-}" ] || return 0
  for d in $(__lp_run_dirs "$run"); do __lp_rm "$d"; done
}

__lp_scratch_init() {
  local ram base cap="" why="" free avail run x st=1
  if [ -n "${LIASCAPE_SCRATCH_RUN:-}" ]; then st=0; __lp_owner_state "$LIASCAPE_SCRATCH_RUN" || st=$?; fi
  [ $st = 1 ] || return 0   # an outer run's (or one in another pid namespace): its base, cap and guard hold
  ram=$(__lp_ram_base)
  LIASCAPE_SCRATCH_UID=$(id -u); export LIASCAPE_SCRATCH_UID
  lp_tmp_reap
  case "${LIASCAPE_TEST_SCRATCH:-ram}" in
    disk) why=- ;;
    ram) ;;
    *) why="LIASCAPE_TEST_SCRATCH=${LIASCAPE_TEST_SCRATCH} is neither ram nor disk" ;;
  esac
  [ -z "${LIASCAPE_KEEP_TMP:-}" ] || why=-
  if [ -z "$why" ]; then
    cap=${LIASCAPE_TEST_SCRATCH_CAP_MB:-}
    if [ -z "$cap" ]; then
      avail=$(awk '/^MemAvailable:/ { print int($2 / 1024) }' /proc/meminfo 2>/dev/null)
      cap=$(( ${avail:-0} / 4 )); [ "$cap" -le 4096 ] || cap=4096
    fi
    free=${LIASCAPE_TEST_SHM_FREE_MB:-$(df -Pm "$ram" 2>/dev/null | awk 'NR == 2 { print $4 }')}
    case "$cap$free" in ''|*[!0-9]*) why="can't read the cap ($cap MB) or $ram's free space (${free} MB)" ;; esac
    if [ -n "$why" ]; then :
    elif [ ! -d "$ram" ] || [ ! -w "$ram" ]; then why="$ram isn't a folder this user can write"
    elif [ "$cap" -lt 64 ]; then why="its RAM cap is only $cap MB"
    elif [ "$free" -lt "$cap" ]; then why="$ram has $free MB free, under this run's cap of $cap MB"
    # suites copy the player, its worker and stubs into their folder and run them from there
    elif ! x=$(mktemp "$ram/.liascape-exec-XXXXXX" 2>/dev/null); then why="can't write in $ram"
    else
      printf '#!/bin/sh\nexit 0\n' >"$x"; chmod +x "$x"
      "$x" 2>/dev/null || why="$ram is mounted noexec"
      rm -f -- "$x"
    fi
  fi
  if [ -n "$why" ]; then
    base=$(__lp_disk_base); cap=""
    [ "$why" = - ] || echo "scratch: on disk ($base): $why" >&2
  else
    base=$ram
  fi
  run="$$ $(__lp_proc_start $$) $(__lp_ns)"
  export LIASCAPE_SCRATCH_RUN=$run LIASCAPE_SCRATCH_BASE=$base LIASCAPE_SCRATCH_CAP=$cap
  # beside the run, never its child in the job table (a bare `wait` would wait for it), holding none of its fds
  ( __lp_guard "$run" "$cap" ) </dev/null >/dev/null 2>&1 &
  disown 2>/dev/null || true
}

# lp_tmp_make [--disk] NAME → prints a new folder NAME-XXXXXX (keep NAME short: a unix socket path must be < 108 bytes)
lp_tmp_make() {
  local base r d
  [ -n "${LIASCAPE_SCRATCH_RUN:-}" ] || { echo "lp_tmp_make: source scripts/test-tmp.sh first" >&2; return 1; }
  base=${LIASCAPE_SCRATCH_BASE:-$(__lp_disk_base)}
  [ "${1:-}" != --disk ] || { base=$(__lp_disk_base); shift; }
  case "${1:-}" in liascape-*) ;; *) echo "lp_tmp_make: a name starting liascape-, not '${1:-}'" >&2; return 1 ;; esac
  r=$(__lp_reg "$base")
  mkdir -p -m 700 "$r" 2>/dev/null; [ -d "$r" ] && [ ! -L "$r" ] && [ -O "$r" ] || { echo "lp_tmp_make: $r isn't ours" >&2; return 1; }
  d=$(mktemp -d "$base/$1-XXXXXX") || return 1
  printf '%s' "$LIASCAPE_SCRATCH_RUN" >"$r/${d##*/}"
  echo "$d"
}

# lp_tmp_done DIR PREFIX RC [FAILDIR [EXCLUDE]]   (EXCLUDE: a path under DIR, like ./out, whose files the caller keeps itself)
# PREFIX: the name lp_tmp_make got plus its dash (liascape-xx-); a /tmp/… path names the same.
lp_tmp_done() {
  local d=$1 pre=${2##*/} rc=${3:-0} dest=${4:-} ex=${5:-./.none} k e
  case "$pre" in liascape-?*) ;; *) return 0 ;; esac
  case "${d%/*}" in "$(__lp_ram_base)"|"$(__lp_disk_base)"|/tmp|/dev/shm) ;; *) return 0 ;; esac
  case "${d##*/}" in "$pre"?*) ;; *) return 0 ;; esac
  case "$d" in *..*) return 0 ;; esac
  e="$(__lp_reg "${d%/*}")/${d##*/}"
  [ ! -s "$e.overcap" ] || cat "$e.overcap"
  [ -d "$d" ] && [ ! -L "$d" ] || { rm -f -- "$e" "$e.overcap"; return 0; }
  # a kept folder is no longer the run's: nothing reaps it
  if [ -n "${LIASCAPE_KEEP_TMP:-}" ]; then rm -f -- "$e" "$e.overcap"; echo "kept $d (LIASCAPE_KEEP_TMP)"; return 0; fi
  # A user manager run inside the folder (test-backend-stop's unit case) leaves mode-000 entries under its runtime dir
  # (systemd/inaccessible/*) that neither the artefact copy nor rm can get past. chmod -R never follows a symlink, so
  # nothing outside the folder changes.
  chmod -R u+rwx -- "$d" 2>/dev/null
  if [ "$rc" != 0 ]; then
    k=${dest:-$(mktemp -d /tmp/liascape-fail-XXXXXX)}
    mkdir -p "$k" 2>/dev/null
    ( cd "$d" && find . -type f \( -name '*.log' -o -name '*.log.[0-9]*' -o -name '*.png' -o -name '*.jsonl' -o -name '*.txt' \) \
        -size -20480k -not -path './backend/*' -not -path './ui/*' -not -path "$ex/*" -print0 | xargs -0 -r cp --parents -t "$k" ) 2>/dev/null
    if [ -z "$dest" ] && [ -z "$(ls -A "$k" 2>/dev/null)" ]; then rmdir "$k" 2>/dev/null; k=""; fi
    __lp_rm "$d"
    [ -z "$k" ] || echo "failure artefacts kept in $k"
  else
    __lp_rm "$d"
  fi
  return 0
}

__lp_scratch_init
