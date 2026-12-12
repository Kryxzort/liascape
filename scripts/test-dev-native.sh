#!/usr/bin/env bash
# The dev stack's native builds kept current (scripts/dev/native-builds.sh): a login session (`liascape-dev`) and every
# landing that touches src/player or src/tray build the release player and tray when one is missing or older than its
# crate's sources, and never stop, restart or signal a running player. All in a throwaway checkout (the real scripts
# copied in, two small fake crates), HOME / XDG_* / the test lock inside the temp folder, and a stub cargo that only
# writes the binaries it was asked for: no real build, no systemd unit, nothing of the owner's touched. Cases:
#   missing: both crates built, each once; then up to date: nothing built
#   stale: a tray source newer than its binary rebuilds the tray alone; a newer file under target/ doesn't count;
#     a missing scene worker rebuilds the player; a change cargo builds nothing for counts as current after one build,
#     the binary's time untouched
#   dry run: says what it would build, builds nothing
#   background: returns at once, the build lands in the log; a second start while it runs starts no second cargo
#   a playing player: a process running the old target/release/liascape-player outlives the rebuild, unsignalled
#   liascape-dev: a stale tray starts a background build before the command runs; up to date starts none
#   bash scripts/test-dev-native.sh        LIASCAPE_KEEP_TMP=1 keeps the temp folder (the last line says where)
set -u
exec </dev/null
ROOT=$(cd "$(dirname "$0")/.." && pwd -P)
# no test lock of the machine: a stub cargo in a temp checkout, nothing heavy (the script under test takes the lock
# file below, a private one)
. "$ROOT/scripts/test-tmp.sh"
T=$(mktemp -d /tmp/liascape-devnative-XXXXXX)
cleanup() {
  rc=$?; trap - EXIT INT TERM HUP
  [ -n "${PLAYER_PID:-}" ] && kill "$PLAYER_PID" 2>/dev/null
  lp_tmp_done "$T" /tmp/liascape-devnative- "$rc"
}
trap cleanup EXIT INT TERM HUP
fail=0; ok() { echo "PASS $1"; }; bad() { echo "FAIL $1"; fail=1; }

export HOME=$T/home XDG_RUNTIME_DIR=$T/run XDG_CACHE_HOME=$T/home/.cache XDG_CONFIG_HOME=$T/home/.config
export LIASCAPE_TEST_LOCK=$T/run/test.lock LIASCAPE_TEST_THERMAL=0
unset LIASCAPE_TEST_LOCK_HELD
mkdir -p "$HOME" "$XDG_RUNTIME_DIR"; chmod 700 "$XDG_RUNTIME_DIR"

# ---- the throwaway checkout ----
R=$T/repo
mkdir -p "$R/scripts/dev" "$R/src/player/src/bin/liascape-scene-worker" "$R/src/tray/src" "$R/bin"
cp "$ROOT/scripts/dev/native-builds.sh" "$ROOT/scripts/dev/liascape-dev" "$R/scripts/dev/" 2>/dev/null
cp "$ROOT/scripts/test-lock.sh" "$R/scripts/"
echo 'fn main() {}' > "$R/src/player/src/main.rs"; echo 'fn main() {}' > "$R/src/player/src/bin/liascape-scene-worker/main.rs"
printf '[package]\nname = "liascape-player"\n' > "$R/src/player/Cargo.toml"
echo 'fn main() {}' > "$R/src/tray/src/main.rs"; printf '[package]\nname = "liascape-tray"\n' > "$R/src/tray/Cargo.toml"
# what `liascape-dev` execs: a stub that says it ran
printf '#!/usr/bin/env bash\necho "liascape $*" >> "%s/liascape.log"\necho "switcher=${LIASCAPE_SWITCHER_BIN:-} tray=${LIASCAPE_TRAY_BIN:-}" >> "%s/liascape.env"\n' "$T" "$T" > "$R/scripts/liascape"; chmod +x "$R/scripts/liascape"
# its .NET from the devShell, cached: a fake one so no `nix develop` runs
mkdir -p "$T/dotnet" "$XDG_CACHE_HOME/liascape"; printf '#!/bin/sh\n' > "$T/dotnet/dotnet"; chmod +x "$T/dotnet/dotnet"
echo "$T/dotnet" > "$XDG_CACHE_HOME/liascape/dev-dotnet-root"

# the stub cargo: `build --release --manifest-path <crate>/Cargo.toml` writes that crate's binaries (scripts that sleep,
# so one can run as a "player"); every call is logged; STUB_CARGO_SLOW=<s> makes it take that long
cat > "$R/bin/cargo" <<'X'
#!/usr/bin/env bash
m=""; while [ $# -gt 0 ]; do [ "$1" = --manifest-path ] && m=$2; shift; done
d=$(dirname "$m"); echo "$(basename "$d")" >> "$STUB_CARGO_LOG"
[ -n "${STUB_CARGO_SLOW:-}" ] && sleep "$STUB_CARGO_SLOW"
# a save during the build, once (the marker file goes with it)
[ -n "${STUB_CARGO_TOUCH:-}" ] && [ -f "$STUB_CARGO_TOUCH.once" ] && { rm -f "$STUB_CARGO_TOUCH.once"; sleep 0.05; touch "$STUB_CARGO_TOUCH"; sleep 0.05; }
[ -n "${STUB_CARGO_NOOP:-}" ] && exit 0   # cargo finding nothing to rebuild: no binary written
mkdir -p "$d/target/release"
case "$(basename "$d")" in
  player) bins="liascape-player liascape-scene-worker liascape-switcher" ;;
  tray) bins="liascape-tray" ;;
esac
for b in $bins; do rm -f "$d/target/release/$b"; printf '#!/bin/sh\nexec sleep "$@"\n' > "$d/target/release/$b"; chmod +x "$d/target/release/$b"; done
X
chmod +x "$R/bin/cargo"
export LIASCAPE_CARGO=$R/bin/cargo STUB_CARGO_LOG=$T/cargo.log
NB=$R/scripts/dev/native-builds.sh
calls() { sort "$STUB_CARGO_LOG" 2>/dev/null | tr '\n' ' '; }
run() { : > "$STUB_CARGO_LOG"; out=$(bash "$NB" "$@" 2>&1); code=$?; }
age() { touch -d '-1 hour' "$@"; }   # sources older than the binaries a build writes now
wait_quiet() { # the background build's end: nothing stale and its lock free (at most 20 s)
  local i; for i in $(seq 1 200); do
    bash "$NB" --dry-run 2>/dev/null | grep -q "up to date" && flock -n "$XDG_RUNTIME_DIR/liascape-native-build.lock" true 2>/dev/null && return 0
    sleep 0.1
  done; return 1
}

if [ ! -f "$NB" ]; then
  bad "scripts/dev/native-builds.sh is missing"
else
  age "$R/src/player/src/main.rs" "$R/src/player/src/bin/liascape-scene-worker/main.rs" "$R/src/player/Cargo.toml" "$R/src/tray/src/main.rs" "$R/src/tray/Cargo.toml"

  # ---- missing → both built once; then nothing ----
  run
  [ $code = 0 ] && [ "$(calls)" = "player tray " ] && ok "missing binaries: player and tray built, each once" || bad "missing: exit $code, cargo calls '$(calls)': $out"
  grep -q "liascape-tray missing" <<<"$out" && ok "says which binary was missing" || bad "no reason named: $out"
  run
  [ $code = 0 ] && [ -z "$(calls)" ] && grep -q "up to date" <<<"$out" && ok "up to date: nothing built" || bad "up to date: exit $code, calls '$(calls)': $out"

  # ---- stale ----
  touch "$R/src/tray/src/main.rs"; sleep 0.05
  run
  [ "$(calls)" = "tray " ] && grep -q "older than src/tray" <<<"$out" && ok "a newer tray source rebuilds the tray alone" || bad "stale tray: calls '$(calls)': $out"
  mkdir -p "$R/src/player/target/debug"; touch "$R/src/player/target/debug/newer-thing"
  run
  [ -z "$(calls)" ] && ok "a newer file under target/ doesn't count" || bad "target/ counted: calls '$(calls)': $out"
  rm "$R/src/player/target/release/liascape-scene-worker"
  run
  [ "$(calls)" = "player " ] && grep -q "liascape-scene-worker missing" <<<"$out" && ok "a missing scene worker rebuilds the player" || bad "scene worker: calls '$(calls)': $out"

  # a change cargo finds nothing to rebuild for (a test file): the build writes no binary, yet the crate counts as
  # current afterwards, and the binary keeps its time (a new one would make the backend upgrade a playing player)
  mkdir -p "$R/src/tray/tests"; echo '#[test] fn t() {}' > "$R/src/tray/tests/t.rs"; sleep 0.05
  before=$(stat -c %Y.%y "$R/src/tray/target/release/liascape-tray")
  : > "$STUB_CARGO_LOG"; STUB_CARGO_NOOP=1 bash "$NB" >/dev/null 2>&1; first=$(calls)
  run
  [ "$first" = "tray " ] && [ -z "$(calls)" ] && [ "$(stat -c %Y.%y "$R/src/tray/target/release/liascape-tray")" = "$before" ] \
    && ok "a change cargo finds nothing to rebuild for: built once, then current, the binary untouched" || bad "no-op build: calls '$(calls)': $out"

  # a source saved during a build (after it started, before cargo wrote the binaries) is built again: by the same
  # run's second look, else by the next run
  : > "$STUB_CARGO_LOG"; touch "$R/src/tray/src/main.rs" "$R/src/tray/src/main.rs.once"; sleep 0.05
  STUB_CARGO_TOUCH="$R/src/tray/src/main.rs" bash "$NB" >/dev/null 2>&1; first=$(calls)
  run
  [ "$first$(calls)" = "tray tray " ] && ok "a source saved mid-build counts as newer: it is built again" \
    || bad "mid-build edit: first '$first', then '$(calls)': $out"
  rm -f "$R/src/tray/src/main.rs.once"

  # a foreground run (dev.sh) while another build holds the lock waits for it, then checks again and builds what is
  # still stale, instead of going on with old binaries
  touch "$R/src/tray/src/main.rs"; sleep 0.05
  # the holder keeps the lock until the waiter has said it waits: lock order, not a sleep's length, decides
  rm -f "$T/held" "$T/release"
  flock "$XDG_RUNTIME_DIR/liascape-native-build.lock" bash -c 'touch "$1/held"; for _ in $(seq 300); do [ -f "$1/release" ] && exit 0; sleep 0.05; done' _ "$T" & holder=$!
  for _ in $(seq 200); do [ -f "$T/held" ] && break; sleep 0.05; done
  ( for _ in $(seq 300); do grep -q "waiting for it" "$T/wait.out" 2>/dev/null && break; sleep 0.05; done; touch "$T/release" ) & releaser=$!
  : > "$STUB_CARGO_LOG"; bash "$NB" > "$T/wait.out" 2>&1; code=$?; out=$(<"$T/wait.out")
  wait "$holder" "$releaser"
  [ $code = 0 ] && grep -q "waiting for it" <<<"$out" && [ "$(calls)" = "tray " ] \
    && ok "a foreground run waits for a held build lock, then builds what is stale" || bad "foreground wait: exit $code, calls '$(calls)': $out"
  run
  [ -z "$(calls)" ] && ok "after the wait: up to date" || bad "after the wait: calls '$(calls)'"

  # ---- dry run ----
  touch "$R/src/player/Cargo.toml"; sleep 0.05
  run --dry-run
  [ $code = 0 ] && [ -z "$(calls)" ] && grep -q "would build src/player" <<<"$out" && ok "dry run: says it would build, builds nothing" || bad "dry run: calls '$(calls)': $out"

  # ---- a playing player outlives the rebuild; background ----
  "$R/src/player/target/release/liascape-player" 300 >/dev/null 2>&1 & PLAYER_PID=$!
  : > "$STUB_CARGO_LOG"
  t0=$(date +%s%N)
  STUB_CARGO_SLOW=2 bash "$NB" --background >/dev/null 2>&1; code=$?
  ms=$(( ($(date +%s%N) - t0) / 1000000 ))
  [ $code = 0 ] && [ "$ms" -lt 1500 ] && ok "background: returns at once (${ms} ms)" || bad "background: exit $code after ${ms} ms"
  sleep 0.3
  STUB_CARGO_SLOW=2 bash "$NB" --background >/dev/null 2>&1
  wait_quiet || bad "the background build never ended"
  [ "$(calls)" = "player " ] && ok "a second start while one builds starts no second cargo" || bad "background calls '$(calls)'"
  grep -q "building src/player" "$XDG_CACHE_HOME/liascape/native-build.log" 2>/dev/null && ok "the background build writes its log" || bad "no log: $(cat "$XDG_CACHE_HOME/liascape/native-build.log" 2>&1)"
  kill -0 "$PLAYER_PID" 2>/dev/null && [ "$(ps -o stat= -p "$PLAYER_PID" | cut -c1)" != T ] \
    && ok "a running player outlived the rebuild, never signalled" || bad "the running player was stopped"
  run
  [ -z "$(calls)" ] && ok "after the background build: up to date" || bad "still stale after the background build: '$(calls)'"

  # ---- liascape-dev ----
  touch "$R/src/tray/src/main.rs"; sleep 0.05; : > "$STUB_CARGO_LOG"; : > "$T/liascape.log"
  bash "$R/scripts/dev/liascape-dev" next >/dev/null 2>&1
  wait_quiet
  [ "$(calls)" = "tray " ] && grep -q "liascape next" "$T/liascape.log" && ok "liascape-dev: a stale tray is built, the command runs" || bad "liascape-dev: calls '$(calls)', ran '$(cat "$T/liascape.log")'"
  : > "$STUB_CARGO_LOG"
  bash "$R/scripts/dev/liascape-dev" next >/dev/null 2>&1
  wait_quiet
  # the helpers the dev builds make are the ones `liascape switcher` and the backend's tray start (the player's own way)
  [ "$(tail -1 "$T/liascape.env")" = "switcher=$R/src/player/target/release/liascape-switcher tray=$R/src/tray/target/release/liascape-tray" ] \
    && ok "liascape-dev: LIASCAPE_SWITCHER_BIN / LIASCAPE_TRAY_BIN name the release builds" || bad "liascape-dev env: '$(tail -1 "$T/liascape.env")'"
  [ -z "$(calls)" ] && ok "liascape-dev: up to date starts no build" || bad "liascape-dev up to date: calls '$(calls)'"
fi

[ $fail = 0 ] && echo "RESULT ok" || { echo "RESULT fail"; exit 1; }
