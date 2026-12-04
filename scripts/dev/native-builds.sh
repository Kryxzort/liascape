#!/usr/bin/env bash
# The dev stack's native builds, kept current: the release liascape-player (with its scene worker and the switcher) and
# liascape-tray in this checkout's src/player and src/tray target/release, which `liascape-dev` and the dotnet-watch
# backend run. A crate is built when one of its binaries is missing or a file of the crate (target/ aside) is newer than
# the oldest of them. Called by scripts/dev.sh (in the foreground), by `liascape-dev` on every start and by
# scripts/land-agent.sh after a landing that touches src/player or src/tray (both --background), so a login session
# never runs a days-old player or goes without a tray.
# It never starts, stops or signals anything: cargo replaces a binary by a new file, so a running player keeps the build
# it started with; the backend's in-place upgrade moves it onto the new one at a quiet moment, with its snapshot
# (docs/player/adapter.md, LiascapePlayerMedia's upgrade watch).
#
#   bash scripts/dev/native-builds.sh [--dry-run] [--background]
#     --dry-run      say what would be built, build nothing
#     --background   check now, then build detached and return at once (log: ~/.cache/liascape/native-build.log)
#   One build at a time ($XDG_RUNTIME_DIR/liascape-native-build.lock): a background start while one runs leaves it to
#   that one, which checks again when it is done; a foreground run waits for it, then checks again. The builds run under the machine's test lock (scripts/test-lock.sh).
#   LIASCAPE_CARGO=<cargo>: the cargo to run (default: `cargo` inside the dev shell, else through `nix develop`).
# Guard: scripts/test-dev-native.sh
set -uo pipefail
root="$(cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")/../.." && pwd -P)"
dry=0 bg=0
for a in "$@"; do
  case "$a" in
    --dry-run) dry=1 ;;
    --background) bg=1 ;;
    *) sed -n '/^#   bash scripts\/dev\/native-builds.sh/,/^#   LIASCAPE_CARGO/p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//' >&2; exit 2 ;;
  esac
done
say() { echo "native-builds: $*"; }
lock="${XDG_RUNTIME_DIR:-/tmp}/liascape-native-build.lock"
log="${XDG_CACHE_HOME:-$HOME/.cache}/liascape/native-build.log"

# Each crate's last successful build, timed at its start (a source saved during the build still counts as newer). Never
# a touch of the binaries: a new mtime on liascape-player makes the backend upgrade a playing player onto the same build.
STAMP=.native-builds-stamp
declare -A BINS=([player]="liascape-player liascape-scene-worker liascape-switcher" [tray]="liascape-tray")

# why <crate> needs a build (empty: up to date)
why() {
  local c=$1 dir="$root/src/$1" b oldest="" newer
  [ -f "$dir/Cargo.toml" ] || return 0
  for b in ${BINS[$c]}; do
    [ -x "$dir/target/release/$b" ] || { echo "$b missing"; return 0; }
    [ -z "$oldest" ] || [ "$dir/target/release/$b" -ot "$oldest" ] && oldest="$dir/target/release/$b"
  done
  # the last successful build's start, when there is one: a build that found nothing to do writes no binary, and a
  # source saved during a build is older than the binaries it wrote but newer than this. Else the oldest binary.
  [ -e "$dir/target/release/$STAMP" ] && oldest="$dir/target/release/$STAMP"
  newer=$(find "$dir" -path "$dir/target" -prune -o -type f -newer "$oldest" -print -quit 2>/dev/null)
  [ -z "$newer" ] || echo "$(basename "$oldest") older than ${newer#"$root/"}"
}
stale() { local c; for c in player tray; do [ -z "$(why "$c")" ] || echo "$c"; done; }

cargo_cmd() {
  if [ -n "${LIASCAPE_CARGO:-}" ]; then echo "$LIASCAPE_CARGO"
  elif [ -n "${IN_NIX_SHELL:-}" ] || ! command -v nix >/dev/null 2>&1; then echo cargo
  else echo "nix develop $root -c cargo"; fi
}

build() {  # every stale crate, again until none is (a source changed during a build counts)
  local c r round
  for round in 1 2 3; do
    local todo; todo=$(stale)
    if [ -z "$todo" ]; then [ "$round" = 1 ] && say "up to date (src/player, src/tray)"; return 0; fi
    for c in $todo; do
      r=$(why "$c")
      say "building src/$c ($r)"
      local rel="$root/src/$c/target/release"
      mkdir -p "$rel" && : > "$rel/$STAMP.new"
      # shellcheck disable=SC2046 # the cargo command is words on purpose (nix develop … -c cargo)
      if ! env -u LD_LIBRARY_PATH bash "$root/scripts/test-lock.sh" $(cargo_cmd) build --release --manifest-path "$root/src/$c/Cargo.toml"; then
        rm -f "$rel/$STAMP.new"; say "src/$c failed to build (above)"; return 1
      fi
      mv -f "$rel/$STAMP.new" "$rel/$STAMP"
      say "built src/$c"
    done
  done
}

todo=$(stale)
if [ -z "$todo" ]; then say "up to date (src/player, src/tray)"; exit 0; fi
if [ "$dry" = 1 ]; then
  for c in $todo; do say "would build src/$c ($(why "$c"))"; done
  exit 0
fi
mkdir -p "$(dirname "$lock")"
if [ "$bg" = 1 ]; then
  mkdir -p "$(dirname "$log")"
  for c in $todo; do say "building src/$c in the background ($(why "$c")); log: $log"; done
  # detached: its own session, no terminal, stdio to the log; the lock is taken there, not here
  LIASCAPE_NATIVE_DETACHED=1 setsid -f bash "${BASH_SOURCE[0]}" </dev/null >>"$log" 2>&1
  exit 0
fi
exec 9>>"$lock"
# Detached (--background's child): another build that holds the lock checks again when it is done, so this one leaves
# it to that one. In the foreground (dev.sh) the caller goes on to run these binaries: wait, then check again.
if ! flock -n 9; then
  if [ -n "${LIASCAPE_NATIVE_DETACHED:-}" ]; then say "another build runs (it checks again when done)"; exit 0; fi
  say "another build runs: waiting for it"
  flock 9
fi
echo "---- $(date -Is)"
build
