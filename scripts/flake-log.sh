#!/usr/bin/env bash
# The cells and player tests that failed in a run and passed alone (load flakes), so a second one is seen: what is done
# about it is a docs/TODO.md item per cell (fix it, or delete it when it guards nothing a cheaper test doesn't), by hand
# (.claude/rules/testing.md § A red result). Nothing here skips or excuses a test.
#
#   bash scripts/flake-log.sh add <source> <run> <suite> <name…>      source: landing | nightly; run: the head tested (a nightly run's adds when it ran)
#   bash scripts/flake-log.sh nextest <source> <run> <output>         every FLAKY of a `cargo nextest run`'s output
#   bash scripts/flake-log.sh list                                    each name, how many runs, the last one
#   FLAKE_LOG=<file>: the log (default <git common dir>/land-agent/flakes.tsv, shared by every worktree, never committed).
# scripts/land-agent.sh and scripts/test-player.sh --nightly call it; a nightly matrix run's cells that passed alone are
# added by whoever reran them. Guards: scripts/test-land-agent.sh § 5e, scripts/test-when-quiet.sh
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")"
usage() {  # [reason]: every refusal says why, names the valid sources and shows the usage
  [ $# = 0 ] || echo "flake-log: $1" >&2
  echo "flake-log: valid sources: landing, nightly" >&2
  sed -n 's/^#   \(bash scripts.*\)/\1/p' "$0" >&2; exit 2
}
need() { local w; for w in "$@"; do [ -n "$w" ] || usage "an empty run, suite or name"; done; }
source_ok() { case "$1" in landing|nightly) ;; *) usage "unknown source '$1'" ;; esac; }
if [ -z "${FLAKE_LOG:-}" ]; then c=$(git rev-parse --git-common-dir); FLAKE_LOG=$(cd "$c" && pwd -P)/land-agent/flakes.tsv; fi
runs() { awk -F'\t' -v s="$1" -v n="$2" '$4 == s && $5 == n && !seen[$3]++ {k++} END {print k + 0}' "$FLAKE_LOG"; }
add() {  # <source> <run> <suite> <name>
  mkdir -p "$(dirname "$FLAKE_LOG")"
  printf '%s\t%s\t%s\t%s\t%s\n' "$(date +%F)" "$1" "$2" "$3" "$4" >> "$FLAKE_LOG"
  local k; k=$(runs "$3" "$4")
  if [ "$k" -gt 1 ]; then echo "flake-log: $3 $4 has now failed in $k runs and passed alone: queue a docs/TODO.md item (fix it, or delete it)"; fi
}
case "${1:-}" in
  add) [ $# -ge 5 ] || usage "add takes <source> <run> <suite> <name…>"; source_ok "$2"; need "${@:3}"; src=$2 run=$3 suite=$4; shift 4; for n in "$@"; do add "$src" "$run" "$suite" "$n"; done ;;
  nextest) [ $# = 4 ] || usage "nextest takes <source> <run> <output>"; source_ok "$2"; need "$3"; [ -r "$4" ] || usage "nextest output '$4' is not a readable file"
    while read -r suite n; do add "$2" "$3" "$suite" "$n"; done \
      < <(sed 's/\x1b\[[0-9;]*m//g' "$4" | sed -nE 's/^ *FLAKY [0-9]+\/[0-9]+ \[[^]]*\] (\([^)]*\) )?([^ ]+) ([^ ]+)$/\2 \3/p' | sort -u) ;;
  list) [ -s "$FLAKE_LOG" ] || { echo "no flakes logged ($FLAKE_LOG)"; exit 0; }
    awk -F'\t' '{ k = $4 " " $5; if (!seen[k, $3]++) n[k]++; last[k] = $1 " " $2 } END { for (k in n) printf "%d run(s)  %s  (last: %s)%s\n", n[k], k, last[k], (n[k] > 1 ? "  — AGAIN" : "") }' "$FLAKE_LOG" | sort -rn ;;
  *) usage "unknown command '${1:-}'" ;;
esac
