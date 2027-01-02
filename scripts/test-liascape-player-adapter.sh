#!/usr/bin/env bash
# Hermetic integration test of the backend's liascape-player adapter.
# See docs/player/adapter.md § Integration test.
#
# It runs the REAL `liascape serve` backend against a PRIVATE `liascape-player serve --headless --clock
# real --ao null` (SUPERVISED — `$SP` is the supervisor, `$CP`/`comp_pid` is its compositor child, see
# docs/player/modules/persistence.md § Supervisor) and drives everything over HTTP, checking the result with `liascape-player ctl`:
#   apply + transitions · every live setting · mute · pause (incl. an in-flight transition's pending B) ·
#   volume± · /preview · per-item overrides (incl. a pending B's own override) · timed rotation with
#   align:end · /next mid-wait · /stop · a SIGSTOPped COMPOSITOR (/settings must still answer < 500 ms) ·
#   a kill -9 of the COMPOSITOR → a supervised restart (new hello.pid, same supervisor) · scenes (synthetic scene items: apply, every live
#   setting, scene fps, V→S/S→S/S→V, a crashing scene → marked + skipped + advanced, a missing folder, a worker
#   that can't load the scene renderer → told why, never marked, no worker) ·
#   auto-mute never hearing our own switches (the one section with real audio: a private PipeWire + pipewire-pulse) ·
#   the app closed (the program rotates alone, no timer/restart daemon), a legacy rotation's files left in the config
#   dir (ignored), keybinds as one-shot CLI processes with no backend (a 10× `next` storm, every action), `liascape
#   restore` × the playlist start mode (it starts the player `serve --restore --session-start` through a headless shim).
#
# Hermetic: its own temp HOME / XDG_CONFIG_HOME / XDG_DATA_HOME / XDG_CACHE_HOME / XDG_RUNTIME_DIR /
# XDG_STATE_HOME (so its own settings.json, library, liascape-player socket + event log) and its own random
# backend port. It never talks to another backend (e.g. the dev one on :5174), never reads the real
# settings.json, never connects to the real liascape-player socket. Display/compositor env is
# unset; audio is `--ao null` (but the auto-mute section's, on its own private PipeWire). Everything it started is stopped and its temp dir removed on every exit
# path (EXIT/INT/TERM/HUP trap; a SIGSTOPped compositor is SIGCONTed first; cleanup kills the SUPERVISOR
# `$SP` — never just a compositor pid, which would only make it restart again).
#
# Temp folder: LIASCAPE_KEEP_TMP=1 keeps it; a failed run keeps only its logs / screenshots and prints where (last line).
# Usage (from anywhere; uses the binaries of the tree this script lives in):
#   scripts/test-liascape-player-adapter.sh             # builds liascape-player (cargo, via the flake devShell when
#                                                 # `nix` exists) + the backend (dotnet build), then tests
#   scripts/test-liascape-player-adapter.sh --no-build  # use what's built (e.g. a tree `dotnet watch` owns)
#   LIASCAPE_IT_ONLY=presets …                          # only the presets section
#   LIASCAPE_IT_ONLY=automute …                         # only the auto-mute section
#   LIASCAPE_IT_ONLY=prewarm …                          # only the scenes-built-ahead section
#   LIASCAPE_IT_ONLY=sceneopts …                        # only the scene option behind a slow loudness estimate
#   LIASCAPE_IT_ONLY=screens …                          # only the screens sections (multi-monitor)
#   LIASCAPE_IT_ONLY=single …                           # only the one-monitor section (commands and fields from before
#                                                 # the screens only: the same script runs against an older tree)
#   LIASCAPE_IT_ONLY=rename …                           # only the renamed playlist's resume point section
#   LIASCAPE_IT_ONLY=clear …                            # only the "Clear library" section
#   LIASCAPE_IT_AUTOMUTE_ENGINE=audiomonitor …          # the auto-mute section with the backend's AudioMonitor as the
#                                                 # engine (the player's Signal off: LIASCAPE_PLAYER_AUTOMUTE=0) —
#                                                 # without it, the shipped engine: the player's Signal
# Needs: dotnet (or DOTNET=/path/to/dotnet), ffmpeg, jq, curl, python3. Exit 0 = all pass.
# Last line: `RESULT pass=N fail=M`.
set -u
. "$(dirname "${BASH_SOURCE[0]}")/test-lock.sh" # one heavy test run at a time on this machine
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)  # physical path: a symlinked alias (/home → /mnt/…) makes MSBuild delete its own outputs
. "$ROOT/scripts/test-tmp.sh"   # lp_tmp_done: the temp folder goes on exit; LIASCAPE_KEEP_TMP=1 keeps it
. "$ROOT/scripts/test-no-network.sh"   # lp_real_network: a call to a real server fails the run
BUILD=1; [ "${1:-}" = "--no-build" ] && BUILD=0
[ -n "${LIASCAPE_NETNS:-}" ] && BUILD=0   # built outside, before the namespace
DOTNET=${DOTNET:-$(command -v dotnet || true)}
[ -n "$DOTNET" ] || { echo "dotnet not found — set DOTNET=/path/to/dotnet"; exit 2; }
for t in ffmpeg jq curl python3; do command -v $t >/dev/null || { echo "missing: $t"; exit 2; }; done
B=$ROOT/src/player/target/debug/liascape-player
# LIASCAPE_IT_DLL: another backend build to test (e.g. an older commit's, for a RED run of new checks)
DLL=${LIASCAPE_IT_DLL:-$ROOT/src/backend/bin/Debug/net10.0/liascape-backend.dll}

if [ $BUILD = 1 ]; then
  echo "== build"
  if command -v nix >/dev/null; then
    (cd "$ROOT" && env -u LD_LIBRARY_PATH nix develop -c cargo build -q --manifest-path src/player/Cargo.toml) || { echo "cargo build failed"; exit 2; }
  else
    (cd "$ROOT" && env -u LD_LIBRARY_PATH cargo build -q --manifest-path src/player/Cargo.toml) || { echo "cargo build failed"; exit 2; }
  fi
  "$DOTNET" build "$ROOT/src/backend" -nologo -v q 2>&1 | grep -E " error |Build succeeded" | sort -u
  [ ${PIPESTATUS[0]} = 0 ] || { echo "dotnet build failed"; exit 2; }
fi
[ -x "$B" ] && [ -f "$DLL" ] || { echo "not built: $B / $DLL (drop --no-build)"; exit 2; }
[ -x "${B%/*}/liascape-scene-worker" ] || { echo "not built: ${B%/*}/liascape-scene-worker (drop --no-build)"; exit 2; }

# Run the backend from a private copy of its build: the owner's `dotnet watch` rebuilds the same
# bin/Debug whenever a build here touches obj/, and mid-rebuild liascape-backend.runtimeconfig.json is briefly
# missing — stacks started then died ("backend didn't start": libhostpolicy.so … runtimeconfig.json not
# found; 2 of 6 matrix shards once). Copied whole, retried until the DLL didn't change during the copy.
snapshot_backend() {   # $1 = destination dir → prints the copied DLL's path
  local src; src=$(dirname "$DLL")
  for _ in $(seq 1 60); do
    if [ -f "$src/liascape-backend.runtimeconfig.json" ] && [ -f "$DLL" ]; then
      local m0; m0=$(stat -c %Y.%s "$DLL")
      mkdir -p "$1" && cp -a "$src/." "$1/" 2>/dev/null
      [ -f "$1/liascape-backend.runtimeconfig.json" ] && [ -f "$1/liascape-backend.dll" ] && [ "$(stat -c %Y.%s "$DLL")" = "$m0" ] \
        && { echo "$1/liascape-backend.dll"; return 0; }
    fi
    sleep 1
  done
  return 1
}
# Everything from here on runs in its own network namespace (scripts/test-netns.sh, as this user): what the suite starts
# (the backend, the player, mpv, ffmpeg, PipeWire) reaches no real network and looks no name up, under the backend's own
# LIASCAPE_TEST_NO_NETWORK guard. exec'd in place: this pid keeps the test lock.
if [ -z "${LIASCAPE_NETNS:-}" ]; then
  NSD=$(lp_tmp_make liascape-ns)
  LIASCAPE_NETNS=$NSD exec unshare -rnm bash "$ROOT/scripts/test-netns.sh" --own-uid "$NSD" bash "${BASH_SOURCE[0]}" "$@"
fi
lp_netns_entered
lp_no_lookup "RESULT pass=0 fail=1" || exit 1
T=$(lp_tmp_make liascape-it)   # short: a unix socket path must be < 108 bytes
DLL=$(snapshot_backend "$T/backend") || { echo "ABORT: no complete backend build to snapshot"; exit 2; }
mkdir -p "$T/home/.config/liascape" "$T/home/.cache" "$T/home/.local/share" "$T/rt" "$T/st" "$T/bin" \
  || { echo "ABORT: can't make the private home and runtime folders"; exit 2; }
# the backend's player binary: a link to this build, replaced by a copy to stand in for a rebuild (upgrade test)
ln -s "$B" "$T/bin/liascape-player"
export HOME=$T/home XDG_CONFIG_HOME=$T/home/.config XDG_CACHE_HOME=$T/home/.cache XDG_DATA_HOME=$T/home/.local/share
export LIASCAPE_SECRETS=file # Helpers/SecretStore.cs: the Steam secrets never reach the session's keyring from a test
# every curl here goes to the private backend: it carries the backend's API token (serve.token beside serve.port, read
# per call — a restarted backend may have written it since; .claude/rules/backend/api.md § Security). /health needs none.
curl() { command curl -H "X-Liascape-Token: $(cat "$XDG_CONFIG_HOME/liascape/serve.token" 2>/dev/null)" "$@"; }
export XDG_RUNTIME_DIR=$T/rt XDG_STATE_HOME=$T/st LIASCAPE_PLAYER_BIN=$T/bin/liascape-player LIASCAPE_TRANSITIONS_DIR=$ROOT/transitions
export DOTNET_CLI_TELEMETRY_OPTOUT=1 DOTNET_NOLOGO=1
# No real server: every backend and CLI run here refuses any outbound connection but loopback (Helpers/TestNetwork.cs,
# "test-network: REFUSED" in its log), and a refused call or a real Steam session fails the run ("FAIL real network",
# the end). Steam's answers for the library's Workshop items (the startup library facts: tags, trailers) come from an
# empty fixture (Helpers/SteamWorkshopDetails.cs: an id not in it = no public item), so they ask neither Steam's CM
# servers nor, as the fallback, its item pages.
export LIASCAPE_TEST_NO_NETWORK=1 LIASCAPE_STEAM_CM_FIXTURE=$T/steam-cm.json
echo '{}' > "$LIASCAPE_STEAM_CM_FIXTURE"
# scenes: the private player (and every one the backend starts) plays synthetic scene folders, and
# finds its worker even when its binary is a copy elsewhere (the upgrade test replaces $T/bin/liascape-player)
export LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES=1 LIASCAPE_SCENE_WORKER_BIN=$ROOT/src/player/target/debug/liascape-scene-worker
unset LIASCAPE_PLAYER_SOCKET LD_LIBRARY_PATH WAYLAND_DISPLAY DISPLAY HYPRLAND_INSTANCE_SIGNATURE SWAYSOCK LIASCAPE_UI_DIR LIASCAPE_PORT
unset PULSE_SINK PULSE_SOURCE PULSE_COOKIE PULSE_CLIENTCONFIG PULSE_RUNTIME_PATH PIPEWIRE_RUNTIME_DIR PIPEWIRE_REMOTE
# The session bus is a private one (started below, after the cleanup trap) or none: the MPRIS checks (AudioMonitor's
# playerctl, the player's lia-mpris) never read the machine's players.
export DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent
# The auto-mute engine under test: the player's Signal (the default, its env gate unset), or the backend's AudioMonitor
# (the Signal's escape hatch LIASCAPE_PLAYER_AUTOMUTE=0 — the player has no `automute` capability).
unset LIASCAPE_PLAYER_AUTOMUTE
AM_SIGNAL=1
case "${LIASCAPE_IT_AUTOMUTE_ENGINE:-signal}" in
  signal) ;;
  audiomonitor) AM_SIGNAL=0; export LIASCAPE_PLAYER_AUTOMUTE=0 ;;
  *) echo "LIASCAPE_IT_AUTOMUTE_ENGINE: signal | audiomonitor"; exit 2 ;;
esac
# Audio: every libpulse client (the backend's auto-mute pactl/parec, this script's own) and PipeWire client can only
# ever reach THIS test's private servers — the auto-mute section's PipeWire + pipewire-pulse in $XDG_RUNTIME_DIR. An
# explicit PULSE_SERVER also means libpulse never falls back to another server or autospawns one while none runs.
export PULSE_SERVER=unix:$XDG_RUNTIME_DIR/pulse/native
SP=""; CP=""; BP=""; PWP=""
cleanup() {
  rc=$?
  trap - EXIT INT TERM HUP
  # SIGCONT both the compositor (it may be SIGSTOPped by the stall test) and the supervisor (no-op if
  # it was never stopped) before anything else, so a `quit`/TERM below can actually be handled.
  [ -n "$CP" ] && kill -CONT "$CP" 2>/dev/null
  [ -n "$SP" ] && kill -CONT "$SP" 2>/dev/null
  [ -n "${WSP:-}" ] && kill "$WSP" 2>/dev/null
  [ -n "${SMP:-}" ] && kill "$SMP" 2>/dev/null
  for bp in "$BP" ${BP_OLD:-}; do [ -n "$bp" ] && { kill "$bp" 2>/dev/null; for _ in $(seq 1 30); do kill -0 "$bp" 2>/dev/null || break; sleep 0.1; done; kill -9 "$bp" 2>/dev/null; }; done
  "$B" ctl --timeout-ms 1000 quit >/dev/null 2>&1   # clean child exit → the supervisor exits too, no restart
  # Fallback: kill the SUPERVISOR (never a bare compositor pid — that would just make it restart again).
  [ -n "$SP" ] && { for _ in $(seq 1 30); do kill -0 "$SP" 2>/dev/null || break; sleep 0.1; done; kill -9 "$SP" 2>/dev/null; }
  for p in $PWP; do kill -9 "$p" 2>/dev/null; done   # the auto-mute section's private audio daemons
  [ -n "${FMP:-}" ] && kill "$FMP" 2>/dev/null
  [ -n "${DBP:-}" ] && kill "$DBP" 2>/dev/null
  [ -n "${TAP:-}" ] && kill "$TAP" 2>/dev/null
  for p in ${FH1:-} ${FH2:-}; do kill "$p" 2>/dev/null; done   # the stand-in compositors
  lp_tmp_done "$T" liascape-it- "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
# A private SESSION bus for the backend and every player: empty but for the auto-mute section's fake MPRIS player
# (app/shell/fake-mpris.js). No service activation, no policy but "allow". Without dbus-daemon: no bus (MBUS empty), and
# the auto-mute section's Playing-player check skips.
MBUS=""; DBP=""; FMP=""
if command -v dbus-daemon >/dev/null; then
  mkdir -p "$T/bus"
  cat > "$T/bus.conf" <<BUSEOF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:dir=$T/bus</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
BUSEOF
  (exec dbus-daemon --config-file="$T/bus.conf" --nofork --print-address=1 > "$T/bus.addr" 2> "$T/bus.log") & DBP=$!
  for _ in $(seq 1 50); do [ -s "$T/bus.addr" ] && break; sleep 0.1; done
  case "$(head -1 "$T/bus.addr" 2>/dev/null)" in unix:path=*) MBUS=$(head -1 "$T/bus.addr"); export DBUS_SESSION_BUS_ADDRESS=$MBUS ;; esac
fi

ctl() { "$B" ctl --timeout-ms 3000 "$@"; }
comp_pid() { ctl hello 2>/dev/null | jq -r '.pid // empty'; }
sup_pid()  { ctl hello 2>/dev/null | jq -r '.supervisor_pid // empty'; }
pass=0; fail=0
ok()  { echo "  ok   $*"; pass=$((pass+1)); }
bad() { echo "  FAIL $*"; fail=$((fail+1)); }
dB() { python3 -c "import math; print(60*math.log10($1/100))"; }
near() { python3 -c "import sys; sys.exit(0 if abs(float('$1')-float('$2'))<${3:-0.01} else 1)" 2>/dev/null; }
handoffs() { ctl logs '{"kind_prefix":"transition.handoff","limit":10000}' | jq '.events|length'; }

clip() { ffmpeg -nostdin -loglevel error -y -f lavfi -i "$2=size=320x180:rate=30" -f lavfi -i "sine=frequency=$3:sample_rate=48000" \
           -t "$4" -c:v libx264 -pix_fmt yuv420p -c:a aac -shortest "$1"; }
A=$T/a.mp4; Bc=$T/b.mp4; C=$T/c.mp4; D=$T/d.mp4
clip "$A" testsrc2 440 2; clip "$Bc" smptebars 550 2; clip "$C" rgbtestsrc 660 2; clip "$D" testsrc 220 10
E1=$T/e1.mp4; E2=$T/e2.mp4; P1=$T/p1.mp4; P2=$T/p2.mp4
clip "$E1" testsrc2 330 12; clip "$E2" smptebars 770 12; clip "$P1" rgbtestsrc 880 4; clip "$P2" testsrc 990 4
L1=$T/l1.mp4; clip "$L1" testsrc2 360 20
LU=$T/lu.mp4; clip "$LU" testsrc2 360 30   # outlasts the 10 s stale check while an end-of-video switch is armed

cat > "$XDG_CONFIG_HOME/liascape/settings.json" <<EOF
{"NoAudio":false,"Volume":100,"GlobalTransitionEnabled":true,
 "GlobalTransitionEffectIds":["fade"],"GlobalTransitionDurationMs":300,"TransitionMethod":"full-live",
 "GlobalSwitchWhenVideoEnds":true,"GlobalIntervalSeconds":0,"GlobalMaxPlaySeconds":0,"GlobalSeparateSceneTiming":false}
EOF
cp "$XDG_CONFIG_HOME/liascape/settings.json" "$T/settings0.json"   # the one-monitor section starts from it again

ms_now() { date +%s%3N; }
waitfor() { local end=$(( $(ms_now) + $1 )); shift; until "$@"; do [ "$(ms_now)" -ge "$end" ] && return 1; sleep 0.1; done; }   # § Condition waits below
# Every player this script starts runs the backend's own binary path ($LIASCAPE_PLAYER_BIN: a link to this build
# until the upgrade test replaces it with a copy). One started from "$B" after that read as out of date to the
# backend, whose in-place upgrade (its 10 s check, or the next switch) quit it and started its own in its place —
# the auto-mute section's player lost its LIASCAPE_PLAYER_AUTOMUTE, and `$SP` named a supervisor long gone, so the
# next quit "waited" on nothing and its `serve` met the upgraded player still quitting ("already running"; the
# `ctl` that followed reached the dying one, then nobody: `bus: {state:null}`).
PBIN=$LIASCAPE_PLAYER_BIN
# a supervisor of THIS run's player (its cmdline: our binary's `serve`) — never another process that reused a pid
our_player_pid() { [ -n "$1" ] && kill -0 "$1" 2>/dev/null && tr '\0' ' ' < "/proc/$1/cmdline" 2>/dev/null | grep -qF -e "$PBIN serve" -e "$B serve"; }
player_gone() { local p; for p in "$@"; do our_player_pid "$p" && return 1; done; ! "$B" ctl --timeout-ms 500 hello >/dev/null 2>&1; }
# Quit whatever player answers the socket — the supervisor IT names (the backend may have started it), and `$SP` —
# and wait until both are gone and the socket answers nobody (its final snapshot is fsync'ed: seconds under load).
quit_player() {
  local sp; sp=$(sup_pid)
  "$B" ctl --timeout-ms 3000 quit >/dev/null 2>&1
  waitfor 60000 player_gone "$sp" "$SP" && return 0
  echo "  note: the player (supervisor ${sp:-?}, \$SP $SP) outlived its quit by 60 s — SIGKILL"
  for p in "$sp" "$SP"; do our_player_pid "$p" && kill -9 "$p"; done
  waitfor 10000 player_gone "$sp" "$SP"
}
# `serve_player <log> [VAR=value …] -- <serve args …>`: start a supervised player and wait (≤ 30 s) until IT answers
# `hello` (its own supervisor pid, not a player still quitting); it exiting first ("already running", …) ends the wait.
serve_player() {
  local log=$1 envs=(); shift; while [ "$#" -gt 0 ] && [ "$1" != -- ]; do envs+=("$1"); shift; done; shift
  (cd /tmp && exec env "${envs[@]}" "$PBIN" serve "$@" > "$T/$log" 2>&1) & SP=$!
  ours_up() { [ "$(sup_pid)" = "$SP" ] && [ -n "$(comp_pid)" ]; }
  waitfor 30000 eval 'ours_up || ! kill -0 "$SP" 2>/dev/null'
  ours_up || { bad "the player started into $log never answered (supervisor $SP $(kill -0 "$SP" 2>/dev/null && echo alive || echo exited); hello from $(sup_pid)): $(tail -2 "$T/$log" | tr '\n' ' ')"; CP=$(comp_pid); return 1; }
  CP=$(comp_pid)
}
MONITORS=640x360@60,320x180@60; [ "${LIASCAPE_IT_ONLY:-}" = single ] && MONITORS=640x360@60   # the monitors of every player started here
start_player() { serve_player "serve$1.log" -- --headless --outputs "$MONITORS" --clock real --ao null; }
# A fresh player in place of the running one, with extra env for it: `restart_player <n> VAR=value …`.
# The backend finds the new pid at its next request.
restart_player() { local n=$1; shift; quit_player; serve_player "serve$n.log" "$@" -- --headless --outputs "$MONITORS" --clock real --ao null; }
start_player 1
[ -n "$CP" ] && [ "$CP" != "$SP" ] && ok "hello.pid ($CP) is the compositor, != the spawned supervisor $SP" || bad "hello.pid = $CP, spawned supervisor = $SP"
[ "$(sup_pid)" = "$SP" ] && ok "hello.supervisor_pid == spawned supervisor $SP" || bad "hello.supervisor_pid $(sup_pid) != spawned $SP"
"$DOTNET" "$DLL" serve > "$T/backend.log" 2>&1 & BP=$!
for _ in $(seq 1 150); do [ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] && break; sleep 0.1; done
[ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] || { echo "ABORT: backend didn't start (see $T/backend.log)"; tail -5 "$T/backend.log"; exit 1; }
U=http://127.0.0.1:$(cat "$XDG_CONFIG_HOME/liascape/serve.port")
for _ in $(seq 1 50); do curl -sf -m 2 "$U/health" >/dev/null && break; sleep 0.1; done
# A body that isn't JSON is a quoting slip in THIS script, never a backend fault: the backend answers 400 before the
# route runs, `-f` + `>/dev/null` would swallow it, and the check after it would wait for a switch nobody asked for (e.g.
# `post /apply "{"path":"$Bc"}"` sends {path:/tmp/…/b.mp4} — it reads as "/apply b after a library item never switched").
# Loud, and nothing is sent: a FAIL on stderr (a `$(post …)` caller captures stdout, and its subshell's `fail` count
# is lost — so each one is also logged and counted at the end).
post() {
  jq empty >/dev/null 2>&1 <<<"$2" || { echo "  FAIL post $1: the body isn't JSON (a quoting slip in the IT): $2" | tee -a "$T/post-not-json.log" >&2; return 2; }
  curl -sf -m 10 -X POST -H 'Content-Type: application/json' -d "$2" "$U$1"
}
# an import copies the clip + ffmpeg-extracts its thumbnail: seconds under load, past `post`'s 10 s
lib_import() { curl -sf -m 60 -X POST -H 'Content-Type: application/json' -d "{\"path\":\"$1\",\"title\":\"$2\"}" "$U/library/import" | jq -r .videoPath; }
cur()  { ctl get "{\"path\":\"cur:*.$1\"}" 2>/dev/null | jq -r '.value'; }
# pause is PLAYER-level (`player.paused`), not a per-source prop — `cur:*.paused` (the
# node's own raw value) never changes, by design (a recipe-held source must stay exactly as the
# recipe left it; see docs/player/modules/graph-properties.md § Player-level pause).
playerPaused() { ctl get '{"path":"player.paused"}' | jq -r .value; }
srcPaused() { ctl probe '{"name":"sources"}' | jq -r --arg id "$1" '.sources[] | select(.id==$id) | .effective_paused'; }
srcIdForPath() { ctl state | jq -r --arg p "$1" '.graph | to_entries[] | select((.key | startswith("src")) and .value.path==$p) | .key' | head -1; }   # a source: a program node has a `path` too
setting() { curl -sf -m 5 "$U/settings" | jq "$1" > "$T/s.json" && post /settings "$(cat "$T/s.json")" >/dev/null; }
post_ms() { curl -s -m 10 -o /dev/null -w '%{time_total}' -X POST -H 'Content-Type: application/json' -d "$2" "$U$1" | python3 -c "import sys; print(int(float(sys.stdin.read())*1000))"; }

# Condition waits. A check of a state that CONVERGES (a setting landing, a switch showing, a reapply
# running) polls its condition until a deadline — `waitfor <ms> <cmd…>`, a real clock deadline, not an
# iteration count (under load every poll's own ctl/jq/python spawn costs more) — and returns the moment
# it holds, so the bound only matters on failure. Fixed sleeps stay only where the window IS the check:
# an absence (no switch in N s), a count over a window, or a latency bound (< 500 ms while SIGSTOPped).
# Each check reads its values ONCE and reports those (a failure message that re-reads the player shows
# a later state than the one that failed).
WAIT=10000   # the deadline for a converging state
cur_is()   { [ "$(cur "$1")" = "$2" ]; }                     # cur_is path "$A"
cur_near() { near "$(cur "$1")" "$2" "${3:-0.01}"; }         # cur_near gain.user -18.06
paused_is() { [ "$(playerPaused)" = "$1" ]; }
# no switch still running / armed (a /apply's own fade done) — what the old fixed sleeps after an apply waited out
settled()  { ctl state | jq -e '[.transitions[] | select(.phase != "done")] | length == 0' >/dev/null; }
shows()    { cur_is path "$1" && settled; }                  # $1 on screen, its switch finished
nothing_shown() { [ -z "$(cur path | grep -v null)" ]; }
stop_now() { post /stop '{}' >/dev/null; waitfor $WAIT nothing_shown || bad "/stop left $(cur path)"; }
nows() { ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq '[.events[] | select(.align=="now")] | length'; }
handed_more() { [ "$(handoffs)" -gt "$1" ]; }
corr_has() { ctl logs "{\"corr\":\"$1\",\"kind_prefix\":\"transition.$2\"}" | jq '.events|length'; }
reapplies() { grep -c "re-applied effective settings" "$XDG_CACHE_HOME/liascape/liascape-player-adapter.log" 2>/dev/null || true; }
reapplied_since() { [ "$(reapplies)" -gt "$1" ]; }
# A reapply after a restart: its own log line (count > $1) — or, since the adapter log drops a line
# identical to one written < 10 s earlier, that identical line. It happens when the restarted player
# came back with what an EARLIER reapply named: a snapshot still behind the last switch (writes are
# fsync'ed; under I/O load one lagged 2.4 s) restores the previous wallpaper, so the restart's reapply
# line ("… for dee.mp4 (player.paused = false, kept)") repeats the stall-recovery one 2.7 s before.
reapply_seen() {
  reapplied_since "$1" && return 0
  grep -q "liascape-player restarted (new pid)" "$XDG_CACHE_HOME/liascape/liascape-player-adapter.log" 2>/dev/null || return 1
  python3 - "$XDG_CACHE_HOME/liascape/liascape-player-adapter.log" \
    "liascape-player: re-applied effective settings for $(basename "$(cur path)") (player.paused = $(playerPaused), kept)" <<'PY'
import re, sys
log, want = sys.argv[1], sys.argv[2]
def t(line):
    m = re.match(r"\[liascape-player (\d+):(\d+):([\d.]+)\] ", line)
    return int(m[1]) * 3600 + int(m[2]) * 60 + float(m[3]) if m else None
lines = open(log).read().splitlines()
restart = [t(l) for l in lines if "liascape-player restarted (new pid)" in l][-1]
same = [t(l) for l in lines if l.endswith("] " + want) and t(l) is not None and t(l) <= restart]
sys.exit(0 if same and restart - same[-1] < 10 else 1)
PY
}
# Judging a MOMENT after it: under load the reads that follow a window took seconds (3.4 s for four once),
# so "what had happened by t" is read from the event log afterwards and judged by the events' own wall
# time (`t_wall`, the same system clock as `ms_now`), never by when the read returned.
EV_MS='(.t_wall | ((.[0:19] + "Z") | fromdateiso8601) * 1000 + (.[20:23] | tonumber))'
# n_before <kind> <corr|""> <t epoch ms> [first index among that kind's events] → how many were stamped before t
n_before() { ctl logs "{\"kind_prefix\":\"$1\",\"limit\":10000}" | jq --arg k "$1" --arg c "$2" --argjson t "$3" --argjson n "${4:-0}" \
  "[.events[\$n:][] | select(.kind == \$k and (\$c == \"\" or .corr == \$c) and $EV_MS < \$t)] | length"; }
# the path the last handoff (from index $1 of the handoffs) stamped before $2 handed to (its source's `scheduled.path`)
handed_to_before() {
  local to; to=$(ctl logs '{"kind_prefix":"transition.handoff","limit":10000}' | jq -r --argjson n "$1" --argjson t "$2" "[.events[\$n:][] | select($EV_MS < \$t)][-1].to // empty")
  [ -n "$to" ] && ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq -r --arg to "$to" '[.events[] | select(.to == $to)][-1].path // empty'
}
SNAP=$XDG_STATE_HOME/liascape/liascape-player/snapshot.json
snap_paused() { jq -e --argjson v "$1" '.player.paused == $v' "$SNAP" >/dev/null 2>&1; }

PE=$(curl -sf -m 5 "$U/player-engine"); echo "player-engine: $PE"
[ "$(echo "$PE" | jq -r .available)" = true ] || { echo "ABORT: the backend's liascape-player isn't available"; exit 1; }

# Helpers more than one section uses (here, so `LIASCAPE_IT_ONLY` can skip the sections that once defined them)
sf_raw() { jq "$1" "$XDG_CONFIG_HOME/liascape/settings.json" > "$T/sf0.json" && mv "$T/sf0.json" "$XDG_CONFIG_HOME/liascape/settings.json"; }
LIB=$XDG_DATA_HOME/liascape/library
# Synthetic scene items the way liascape-player's tests write them (tests/common::synthetic_scene): a workshop item
# folder with project.json type scene + scene.pkg + preview.png + liascape-synthetic.json (the worker's synthetic
# renderer; only with the env gate — WE's assets are proprietary, no real scene renders hermetically).
mk_scene() {   # $1 = item folder, $2 = liascape-synthetic.json
  mkdir -p "$1"
  printf '{"type":"scene","title":"%s","file":"scene.json","preview":"preview.png"}' "$(basename "$1")" > "$1/project.json"
  head -c 16 /dev/zero > "$1/scene.pkg"
  printf '%s' "$2" > "$1/liascape-synthetic.json"
  echo iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgaGgAAAMEAYFL09IQAAAAAElFTkSuQmCC | base64 -d > "$1/preview.png"
}
nsch() { ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq '.events|length'; }
wpid() { ctl state | jq -r --arg id "$1" '.workers[]? | select(.id==$id) | .pid // empty'; }
scene_ready() { [ "$(cur path)" = "$1" ] && [ "$(cur kind)" = scene ] && [ "$(cur ready)" = true ]; }
live_sp() { ctl get "{\"path\":\"$1.scene_props\"}" | jq -c '.value'; }
# one pixel of a source's own picture (rgb), from a capture
px() { ctl capture "{\"target\":\"$1\",\"path\":\"$T/px.png\"}" >/dev/null 2>&1 && ffmpeg -nostdin -loglevel error -i "$T/px.png" -vf "crop=1:1:100:100" -f rawvideo -pix_fmt rgb24 - | od -An -tu1 | tr -s ' ' | sed 's/^ //;s/ $//'; }
px_is() { [ "$(px "$1")" = "$2" ]; }
# the newest switch to $1 (after scheduled event $2, of align $3) and its outcome
corr_to() { ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq -r --arg p "$1" --argjson n "$2" --arg a "$3" '[.events[$n:][] | select(.path==$p and .align==$a)][-1].corr // empty'; }
switched_to() { sc=$(corr_to "$1" "$2" "${3:-now}"); [ -n "$sc" ] && [ "$(corr_has "$sc" handoff)" -ge 1 ]; }
method_of() { ctl logs "{\"corr\":\"$1\",\"kind_prefix\":\"transition.started\"}" | jq -r '.events[-1] | "\(.effect_id) \(.method)"'; }
port_moved() { [ "$(cat "$XDG_CONFIG_HOME/liascape/serve.port" 2>/dev/null)" != "$1" ]; }
healthy() { curl -sf -m 2 "$U/health" >/dev/null; }
backend_down() {   # TERM the backend and wait it out; the port file is voided so no CLI ever forwards to a port reused since
  local old=$BP; kill -TERM "$BP"; BP_OLD="${BP_OLD:-} $BP"
  waitfor 30000 eval '! kill -0 "$old" 2>/dev/null' || bad "the backend $old outlived its TERM by 30 s"
  echo 0 > "$XDG_CONFIG_HOME/liascape/serve.port"
}
backend_up() {   # $1 = its log
  "$DOTNET" "$DLL" serve > "$T/$1" 2>&1 & BP=$!
  waitfor 60000 port_moved 0 || bad "the new backend never wrote its port"
  U=http://127.0.0.1:$(cat "$XDG_CONFIG_HOME/liascape/serve.port"); waitfor 30000 healthy || bad "the new backend never answered /health"
}
cli() { "$DOTNET" "$DLL" "$@" >> "$T/cli.log" 2>&1; }
# a rebuilt player binary at the backend's path: a new file (cp + mv = a new inode, like cargo/nix)
# (prep = the copy: seconds for a 128 MB debug binary under load; commit = the mv: the moment the player goes stale)
rebuild_prep() { cp "$B" "$T/bin/liascape-player.new"; }
rebuild_commit() { mv -f "$T/bin/liascape-player.new" "$T/bin/liascape-player"; }
rebuild() { rebuild_prep && rebuild_commit; }
# `liascape restore` starts a player the way autostart does — but this test has no Wayland: the binary the CLI is given
# runs it headless and logs what the backend asked for. Its `.<name>-wrapped` sibling tells the backend which binary it
# really runs (makeWrapper's naming), so the player it starts never reads as out of date.
HB=$T/hb; mkdir -p "$HB"; echo "$MONITORS" > "$T/outs"
cat > "$HB/liascape-player" <<EOF
#!/bin/sh
echo "\$*" >> "$HB/spawned.log"
if [ "\$1" = serve ]; then shift; exec "$T/bin/liascape-player" serve --headless --outputs "\$(cat "$T/outs")" --clock real --ao null "\$@"; fi
exec "$T/bin/liascape-player" "\$@"
EOF
chmod +x "$HB/liascape-player"; ln -s "$T/bin/liascape-player" "$HB/.liascape-player-wrapped"; : > "$HB/spawned.log"
restore_cli() { LIASCAPE_PLAYER_BIN=$HB/liascape-player "$DOTNET" "$DLL" restore >> "$T/cli.log" 2>&1; SP=$(sup_pid); CP=$(comp_pid); }
player_quit() {   # the player quits (its final snapshot + resume points) — no backend runs to start it again
  local sp; sp=$(sup_pid); ctl quit >/dev/null 2>&1
  waitfor 60000 eval '! kill -0 "$sp" 2>/dev/null' || { echo "  note: supervisor $sp outlived its quit by 60 s — SIGKILL"; kill -9 "$sp"; }
}
# a WebSocket client of the backend's /events (one text message per line) → $1; its pid in $WSP. It upgrades the way the
# UI does, or the API guard answers 403/401 (api.md § Security): Host = 127.0.0.1:<port> (any other Host is refused:
# DNS rebinding) and the token as ?token= (a browser's WebSocket can't set a header), read from serve.token when it
# connects (a restarted backend may have written a new one).
ws_listen() {
python3 - "${U##*:}" > "$1" 2>&1 <<'PY' & WSP=$!
import socket, sys, base64, os
port = int(sys.argv[1])
token = open(os.path.join(os.environ["XDG_CONFIG_HOME"], "liascape", "serve.token")).read().strip()
s = socket.create_connection(("127.0.0.1", port))
s.send(("GET /events?token=%s HTTP/1.1\r\nHost: 127.0.0.1:%d\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
        "Sec-WebSocket-Key: %s\r\nSec-WebSocket-Version: 13\r\n\r\n" % (token, port, base64.b64encode(os.urandom(16)).decode())).encode())
buf = b""
def need(n):
    global buf
    while len(buf) < n:
        d = s.recv(65536)
        if not d: sys.exit(0)
        buf += d
need(4)
while b"\r\n\r\n" not in buf: need(len(buf) + 1)
head, buf = buf.split(b"\r\n\r\n", 1)
print(head.split(b"\r\n")[0].decode(), flush=True)
while True:   # server frames are unmasked: one text message per line
    need(2); n = buf[1] & 0x7f; o = 2
    if n == 126: need(4); n = int.from_bytes(buf[2:4], "big"); o = 4
    elif n == 127: need(10); n = int.from_bytes(buf[2:10], "big"); o = 10
    need(o + n); msg = buf[o:o + n]; op = buf[0] & 0x0f; buf = buf[o + n:]
    if op == 1: print(msg.decode(errors="replace"), flush=True)
PY
}

IT_ONLY=${LIASCAPE_IT_ONLY:-}
case "$IT_ONLY" in ''|automute|presets|prewarm|sceneopts|screens|single|rename|clear) ;; *) echo "LIASCAPE_IT_ONLY: automute | presets | prewarm | sceneopts | screens | single | rename | clear (or unset: every section)"; exit 2 ;; esac
if [ -z "$IT_ONLY" ]; then

echo "== apply / transition"
post /apply "{\"path\":\"$A\"}" >/dev/null
waitfor $WAIT shows "$A" && ok "/apply a → cur a" || bad "/apply a → cur $(cur path), transitions $(ctl state | jq -c '[.transitions[].phase]')"
post /apply "{\"path\":\"$Bc\"}" >/dev/null
waitfor $WAIT shows "$Bc" && ok "/apply b → cur b" || bad "/apply b → cur $(cur path), transitions $(ctl state | jq -c '[.transitions[].phase]')"
ctl logs '{"kind_prefix":"transition.started"}' | jq -r '.events[-1] | "\(.effect_id) \(.method)"' | grep -q "fade full-live" && ok "a→b ran fade full-live" || bad "a→b effect: $(ctl logs '{"kind_prefix":"transition.started"}' | jq -c '.events[-1]')"
curl -sf -m 5 "$U/current" | jq -e ".playing == true and .path == \"$Bc\" and (.position|type) == \"number\"" >/dev/null && ok "/current playing b + position" || bad "/current $(curl -sf -m 5 "$U/current")"
# Two quick clicks: the second /apply right behind the first is never lost behind the first's switch (each /apply runs
# under PlayerHelper's lock; a switch is a barrier in the adapter's queue, never coalesced). Judged by what was
# SCHEDULED last, not only by `cur` (it may still name the target of an earlier switch).
last_sched() { ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq -r '.events[-1].path // empty'; }
quick_ok() { shows "$1" && [ "$(last_sched)" = "$1" ]; }
n0=$(nsch); post /apply "{\"path\":\"$A\"}" >/dev/null; post /apply "{\"path\":\"$C\"}" >/dev/null
waitfor $WAIT quick_ok "$C" && ok "two quick clicks (a, c) → c ($(( $(nsch) - n0 )) switches scheduled)" \
  || bad "two quick clicks (a, c) → cur $(basename "$(cur path)"), last scheduled $(basename "$(last_sched)"), transitions $(ctl state | jq -c '[.transitions[].phase]')"
# …and clicked while the player is stalled: the adapter's worker finds no answer (hello 1 s + the
# supervisor wait 2 s, the breaker open); dropped silently, the switch would be lost for good — the settings reapply on
# the breaker closing doesn't carry it, and the screen would stay on the old wallpaper (a 13–34 s stall seen in the
# field = every click in it lost). So a switch (or stop) lost to a stall is the backend's intent and is put on
# screen once the player answers again — found by the adapter's own probe, with NO further request from here (the
# `ctl` reads below go to the player, never the backend).
CP=$(comp_pid); kill -STOP "$CP"; t0=$(ms_now)
post /apply "{\"path\":\"$A\"}" >/dev/null; post /apply "{\"path\":\"$Bc\"}" >/dev/null; tq=$(( $(ms_now) - t0 ))
sleep_left=$(( 4500 - tq )); [ "$sleep_left" -gt 0 ] && sleep "$(python3 -c "print($sleep_left/1000)")"
kill -CONT "$CP"
waitfor 20000 quick_ok "$Bc" && ok "two clicks (a, b) on a player stalled 4.5 s → b once it answers again (both /apply answered in ${tq} ms)" \
  || bad "clicks on a stalled player (a, b) → cur $(basename "$(cur path)"), last scheduled $(basename "$(last_sched)"), transitions $(ctl state | jq -c '[.transitions[].phase]'); log: $(grep -E "stall|not responding|switch" "$XDG_CACHE_HOME/liascape/liascape-player-adapter.log" | tail -4 | tr '\n' ' ' | cut -c1-600)"

echo "== live settings"
fit1() { [ "$(ctl get '{"path":"lay:VIRTUAL-1:main.fit"}' | jq -r .value)" = fit ]; }
setting '.Volume = 50'; waitfor $WAIT cur_near gain.user -18.0618 && ok "Volume 50 → gain.user $(cur gain.user)" || bad "Volume 50 → $(cur gain.user)"
setting '.Speed = 1.5'; waitfor $WAIT cur_near speed 1.5 && ok "Speed 1.5" || bad "Speed → $(cur speed)"
setting '.VideoScale = "fit"'; waitfor $WAIT fit1 && ok "VideoScale fit → layer fit" || bad "VideoScale"
setting '.VideoFpsCap = 30'; waitfor $WAIT cur_near fps_cap 30 && ok "VideoFpsCap 30 → fps_cap" || bad "VideoFpsCap → $(cur fps_cap)"
setting '.HwDec = "no"'; waitfor $WAIT cur_is hwdec no && ok "HwDec no" || bad "HwDec → $(cur hwdec)"
setting '.DisableCache = true'; waitfor $WAIT cur_is cache false && ok "DisableCache → cache false" || bad "cache → $(cur cache)"
setting '.DemuxerMaxMib = 64'; waitfor $WAIT cur_near demuxer_max_mib 64 && ok "DemuxerMaxMib 64" || bad "demuxer → $(cur demuxer_max_mib)"
setting '.NoAudio = true'; waitfor $WAIT cur_is no_audio true && ok "NoAudio → no_audio true" || bad "NoAudio → $(cur no_audio)"
setting '.NoAudio = false'; waitfor $WAIT cur_is no_audio false && ok "NoAudio off" || bad "NoAudio off → $(cur no_audio)"
cur_is loop true && ok "a single video loops" || bad "single video loop → $(cur loop)"
setting '.Speed = 1 | .VideoFpsCap = 0'; waitfor $WAIT cur_near speed 1 || bad "Speed/VideoFpsCap reset → speed $(cur speed)"
post /mute '{"value":true,"user":true}' >/dev/null; waitfor $WAIT cur_near gain.mute -96 && ok "user mute → gain.mute -96" || bad "mute → $(cur gain.mute)"
post /mute '{"value":false,"user":true}' >/dev/null; waitfor $WAIT cur_near gain.mute 0 && ok "unmute → 0" || bad "unmute → $(cur gain.mute)"
post /pause '{}' >/dev/null; waitfor $WAIT paused_is true && ok "/pause → player.paused" || bad "pause → $(playerPaused)"
post /pause '{}' >/dev/null; waitfor $WAIT paused_is false && ok "/pause again → playing" || bad "unpause → $(playerPaused)"
g55=$(dB 55); g20=$(dB 20)
post /volume '{"delta":5}' >/dev/null; waitfor $WAIT cur_near gain.user "$g55" && ok "/volume +5 → 55%" || bad "volume+5 → $(cur gain.user)"
post /preview '{"volume":20}' >/dev/null; waitfor $WAIT cur_near gain.user "$g20" && ok "/preview volume 20 → that item's source" || bad "preview → $(cur gain.user)"

echo "== normalization: a target of 0 plays at its fixed gain; one below −70 is clamped; an af mpv can't build plays without it, never silent"
# A video plays at ONE fixed gain, `lavfi=[volume=<g>dB]`, g = min(target − I, −1 − TP), the target clamped to −70…0
# (LibraryService.LoudnormAf; never ffmpeg's loudnorm at playback: it falls back to a dynamic rider — docs/decisions.md).
# A target of 0 (the Settings control's top end) is valid for that gain; loudnorm refused it and
# mpv then played the video with no audio at all. The player survives any af mpv can't build (falls back to its chain
# without it, re-selects the audio track, reports `source.rejected`).
src_probe() { ctl probe '{"name":"sources"}' | jq -c --arg id "$1" '.sources[] | select(.id==$id) | {ao: .mpv_current_ao, refused: .af_refused}'; }
refused_seen() { ctl logs '{"kind_prefix":"source.rejected","limit":1000}' | jq -e --arg id "$1" '[.events[] | select(.id==$id and .prop=="af")] | length >= 1' >/dev/null; }
ao_up() { src_probe "$1" | jq -e '.ao == "null"' >/dev/null; }
# the fixed gain (dB) an item's af carries, empty when it isn't one
af_gain() { sed -nE 's/^lavfi=\[volume=(-?[0-9.]+)dB\]$/\1/p' <<<"$1"; }
# the gain LoudnormAf gives library item $1 at target $2, from its measured loudness in the index (empty: unmeasured)
want_gain() { jq -r --arg k "$(basename "$(dirname "$1")")" --argjson t "$2" \
  '.[$k] | select(.loudnessI != null) | [($t - .loudnessI), (if .loudnessTP != null then -1 - .loudnessTP else infinite end)] | min' \
  "$(dirname "$(dirname "$1")")/index.json" 2>/dev/null; }
gain_at() { local g w; g=$(af_gain "$(cur af)"); w=$(want_gain "$NC" "$1"); [ -n "$g" ] && [ -n "$w" ] && near "$g" "$w" 0.011; }
sf_raw '.NormalizeAudio = true | .NormalizeTargetLufs = 0'
NC=$(lib_import "$C" "norm cee")   # a library item: its loudness is measured and stored on first play
post /apply "{\"path\":\"$NC\"}" >/dev/null
waitfor $WAIT shows "$NC" || bad "/apply norm cee → cur $(cur path)"
# its loudness is measured on first need; once it lands the backend re-applies: its af becomes the fixed gain
waitfor 30000 gain_at 0 && ok "target 0 in settings.json → its fixed gain at 0 LUFS ($(cur af), want $(want_gain "$NC" 0) dB)" \
  || bad "target 0: its af = $(cur af), want the gain at 0 LUFS: $(want_gain "$NC" 0) dB"
SIDC=$(srcIdForPath "$NC")
waitfor $WAIT ao_up "$SIDC" && src_probe "$SIDC" | jq -e '.refused == null' >/dev/null && ok "…mpv builds it: audio output up ($(src_probe "$SIDC"))" \
  || bad "target 0 gain: $(src_probe "$SIDC")"
# below −70 (the settings file takes down to −100): the gain at −70, never at the stored target. The target − I term is
# the smaller one this low, so the two can't come out the same through the peak cap.
setting '.NormalizeTargetLufs = -90'
waitfor $WAIT gain_at -70 && ! gain_at -90 && ok "target −90 → its fixed gain clamped to −70 LUFS ($(cur af))" \
  || bad "target −90: its af = $(cur af), want the gain at −70 LUFS: $(want_gain "$NC" -70) dB"
# any af mpv can't build, set on the live source: refused (source.rejected, the backend's log), audio output still up.
# (The backend's next settings pass may put its own af back meanwhile — that clears `af_refused`; the event stays.)
ctl set "{\"path\":\"$SIDC.af\",\"value\":\"loudnorm=I=0:TP=-1.5:LRA=11\"}" >/dev/null
waitfor $WAIT refused_seen "$SIDC" && waitfor $WAIT ao_up "$SIDC" \
  && ok "an unbuildable af on the live source → source.rejected, audio output still up ($(src_probe "$SIDC" | cut -c1-160))" \
  || bad "unbuildable af live: $(src_probe "$SIDC"), rejected: $(ctl logs '{"kind_prefix":"source.rejected","limit":100}' | jq -c '.events')"
waitfor $WAIT grep -q "player refused af on $SIDC" "$XDG_CACHE_HOME/liascape/liascape-player-adapter.log" \
  && ok "…and the backend's log says so" || bad "backend log has no 'player refused af on $SIDC'"
# a NEW source opened with it (the failing case: mpv deselects the track at its audio init → no audio at all)
ctl create "$(jq -nc --arg p "$C" '{kind:"source", props:{path:$p, loop:true, af:"loudnorm=I=0:TP=-1.5:LRA=11"}}')" > "$T/afc.json"
SIDX=$(jq -r .id "$T/afc.json")
waitfor $WAIT refused_seen "$SIDX" && waitfor $WAIT ao_up "$SIDX" \
  && ok "a new source opened with it: source.rejected, audio output up ($(src_probe "$SIDX" | cut -c1-120))" \
  || bad "new source with an unbuildable af: $(src_probe "$SIDX")"
ctl destroy "{\"id\":\"$SIDX\"}" >/dev/null 2>&1
# its file replaced at its path by a quieter one: playing it again measures that, and the gain lands while it plays. The
# backend's own pass can't be it: nothing asks for one here.
setting '.NormalizeTargetLufs = -14'; waitfor $WAIT gain_at -14 || bad "target -14: its af = $(cur af)"
nc_i() { jq -r --arg k "$(basename "$(dirname "$NC")")" '.[$k].loudnessI' "$(dirname "$(dirname "$NC")")/index.json"; }
NCI=$(nc_i); NCG=$(cur gain.user)
ffmpeg -nostdin -loglevel error -y -i "$C" -c:v copy -af volume=-20dB "$T/ncq.mp4" && mv "$T/ncq.mp4" "$NC" || bad "can't make a quieter norm cee"
post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT shows "$A" || bad "/apply a → cur $(cur path)"
post /apply "{\"path\":\"$NC\"}" >/dev/null; waitfor $WAIT shows "$NC" || bad "/apply norm cee again → cur $(cur path)"
quieter() { python3 -c "import sys; sys.exit(0 if $(nc_i) < $NCI - 15 else 1)" && gain_at -14; }
waitfor 30000 quieter && [ "$(cur gain.user)" = "$NCG" ] && ok "its file replaced, played again → measured again ($NCI → $(nc_i) LUFS), the new gain on the playing source ($(cur af)), its volume as it was" \
  || bad "replaced file: $NCI → $(nc_i) LUFS, af $(cur af) (want $(want_gain "$NC" -14)), gain.user $(cur gain.user) (was $NCG)"
# replaced while it plays: the player loops the file it has open, so the source keeps that one's gain (the new, quiet file's
# would boost the loud sound by 20 dB), under a target change and another backend too; its next load has the new one's
cp "$C" "$T/ncl.mp4" && mv "$T/ncl.mp4" "$NC"
post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT shows "$A" || bad "/apply a → cur $(cur path)"
post /apply "{\"path\":\"$NC\"}" >/dev/null; waitfor $WAIT shows "$NC" || bad "/apply norm cee → cur $(cur path)"
louder() { near "$(nc_i)" "$NCI" 0.5 && gain_at -14; }
waitfor 30000 louder || bad "norm cee never at its loud file's gain: $(nc_i) LUFS, af $(cur af)"
G0=$(af_gain "$(cur af)"); SIDN=$(srcIdForPath "$NC")
ffmpeg -nostdin -loglevel error -y -i "$C" -c:v copy -af volume=-20dB "$T/ncq.mp4" && mv "$T/ncq.mp4" "$NC"
setting '.NormalizeAudio = false'; waitfor $WAIT cur_is af "" || bad "normalization off → af $(cur af)"
setting '.NormalizeAudio = true'
quiet_now() { python3 -c "import sys; sys.exit(0 if $(nc_i) < $NCI - 15 else 1)"; }
waitfor 30000 quiet_now || bad "the file replaced while it plays was never measured: $(nc_i) LUFS"
# a settings pass after the measurement, seen by a value it sends after the gain (Desired's order): the gain it sent is there
DMX=$(curl -sf "$U/settings" | jq .DemuxerMaxMib)
a_pass() { setting "$1 | .DemuxerMaxMib = $2"; waitfor $WAIT eval "near \"\$(cur demuxer_max_mib)\" $2" || bad "no settings pass (proved nothing)"; }
held() { near "$(af_gain "$(cur af)")" "$(python3 -c "print($G0 + $1)")" 0.011; }
a_pass . 41
waitfor $WAIT held 0 && ok "replaced while it plays: measured ($(nc_i) LUFS), the playing source keeps its own file's gain ($G0 dB)" || bad "replaced while it plays: gain $(cur af), its own file's is $G0 dB"
a_pass '.NormalizeTargetLufs = -20' 42
waitfor $WAIT held -6 && ok "…and follows a target change from there" || bad "target -20: gain $(cur af), want $G0 - 6 dB"
backend_down
"$DOTNET" "$DLL" serve >> "$T/backend.log" 2>&1 & BP=$!   # appending: the sections below read the log there
waitfor 60000 port_moved 0 || bad "the new backend never wrote its port"
U=http://127.0.0.1:$(cat "$XDG_CONFIG_HOME/liascape/serve.port"); waitfor 30000 healthy || bad "the new backend never answered /health"
a_pass . 43
waitfor $WAIT held -6 && [ "$(srcIdForPath "$NC")" = "$SIDN" ] && ok "…another backend leaves it" || bad "another backend: gain $(cur af) on $(srcIdForPath "$NC"), want $G0 - 6 dB on $SIDN"
post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT shows "$A" || bad "/apply a → cur $(cur path)"
post /apply "{\"path\":\"$NC\"}" >/dev/null; waitfor $WAIT shows "$NC" || bad "/apply norm cee → cur $(cur path)"
waitfor $WAIT gain_at -20 && ok "…its next load has the new file's ($(cur af))" || bad "next load: gain $(cur af), want $(want_gain "$NC" -20) dB"
setting ".DemuxerMaxMib = $DMX"
sf_raw '.NormalizeAudio = false | .NormalizeTargetLufs = -14'
setting '.NormalizeAudio = false'; waitfor $WAIT cur_is af "" || bad "normalization off → af $(cur af)"
# leave the library without this item (an all-scene library check further down counts on it), nothing shown
stop_now
curl -sf -m 5 "$U/library" | jq -c --arg p "$NC" '[.[] | select(.videoPath==$p)][0]' > "$T/nc.json"
post /library/delete "$(cat "$T/nc.json")" >/dev/null
curl -sf -m 5 "$U/library" | jq -e --arg p "$NC" '[.[] | select(.videoPath==$p)] | length == 0' >/dev/null || bad "norm cee still in the library"

echo "== timed playlist: advance-on-end, no minimum play time (2 s clips → advance on end)"
# A rotation's rate is counted on the PLAYER's clock: the handoffs (after index $1) whose t_mono_ms lies
# within $2 ms of the first one (the play's own switch). The sleep only lets that window pass. Counting
# "handoffs during a sleep after the request" broke under load: the /playlist/play request itself took
# its full 10 s curl timeout once, so the "9 s" window held 17 s of rotation (10 handoffs).
rotation_window() {   # $1 = handoff count before the play, $2 = window (ms) → prints the handoffs in it
  waitfor 30000 handed_more "$1" || { echo 0; return; }
  sleep "$(python3 -c "print($2 / 1000 + 0.5)")"
  ctl logs '{"kind_prefix":"transition.handoff","limit":10000}' | jq --argjson n "$1" --argjson w "$2" \
    '.events[$n:] | map(.t_mono_ms) | . as $t | [ .[] | select(. - $t[0] < $w) ] | length'
}
n0=$(handoffs)
post /playlist/play "{\"paths\":[\"$A\",\"$Bc\",\"$C\"],\"settings\":{\"Order\":0}}" >/dev/null
nh=$(rotation_window "$n0" 9000)
[ $nh -ge 4 ] && [ $nh -le 7 ] && ok "advance-on-end rotated: $nh handoffs in 9 s" || bad "$nh handoffs in 9 s"
na=$(ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq '[.events[] | select(.align=="end")] | length')
[ $na -ge 3 ] && ok "rotation uses align:end ($na aligned)" || bad "aligned switches: $na"

echo "== /next mid-wait → cancel the aligned one, switch now"
# /next is an align:now switch (the rotation's own are align:end), so "it switched" = a new align:now
# request whose B shows — the rotation advancing by itself meanwhile can't pass for it.
last_now_corr() { ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq -r '[.events[] | select(.align=="now")][-1].corr // empty'; }
next_shown() { [ "$(nows)" -gt "$nw0" ] && nc=$(last_now_corr) && [ "$(corr_has "$nc" handoff)" -ge 1 ]; }
before=$(cur path); nw0=$(nows); nc=""; post /next '{}' >/dev/null
waitfor $WAIT next_shown; after=$(cur path)
[ -n "$nc" ] && [ "$(corr_has "$nc" handoff)" -ge 1 ] && [ "$after" != "$before" ] && ok "/next switched ($(basename "$before") → $(basename "$after"), $nc)" || bad "/next: align:now ${nc:-none}, cur $(basename "$before") → $(basename "$after")"
nh2=$(handoffs)   # counted after /next's own handoff: the next one is the rotation's
waitfor $WAIT handed_more "$nh2" && ok "rotation continues after /next" || bad "rotation stalled after /next ($(( $(handoffs) - nh2 )) handoffs in ${WAIT} ms)"

echo "== /next during the aligned switch's EFFECT → the item after its B (B already shows)"
# Once an aligned switch's effect runs, B is what shows (`cur:*` = B; a new request commits it, a cancel
# snaps back to A). The backend counted it only from its handoff: a /next in that window cancelled it and
# switched "now" to the same B — the user's next did nothing (the flaky "cur a.mp4 → a.mp4" above, ~1 in 6
# /next with 2 s clips and a 300 ms fade). A 1.5 s fade on a 4 s clip makes the window deterministic.
setting '.GlobalTransitionDurationMs = 1500'
post /playlist/play "{\"paths\":[\"$P1\",\"$P2\",\"$E1\"],\"settings\":{\"Order\":0}}" >/dev/null
al_corr() { ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq -r --arg p "$1" '[.events[] | select(.align=="end" and .path==$p)][-1].corr // empty'; }
al_running() { ac=$(al_corr "$P2") && [ -n "$ac" ] && [ "$(corr_has "$ac" started)" -ge 1 ]; }
waitfor 15000 al_running || bad "no aligned p1 → p2 effect started (corr ${ac:-none})"
nw0=$(nows); post /next '{}' >/dev/null
now_path() { [ "$(nows)" -gt "$nw0" ] && np=$(ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq -r '[.events[] | select(.align=="now")][-1].path // empty') && [ -n "$np" ]; }
waitfor $WAIT now_path
[ "${np:-}" = "$E1" ] && ok "/next mid-effect (p1 → p2, $ac) → e1.mp4, the item after p2" || bad "/next mid-effect (p1 → p2, $ac) → $(basename "${np:-none}"), expected e1.mp4"
al_out() { ctl logs "{\"corr\":\"$ac\",\"kind_prefix\":\"transition.\"}" | jq -r '[.events[] | select(.kind=="transition.handoff" or .kind=="transition.cancelled")][-1].kind // empty'; }
al_done() { ao=$(al_out); [ -n "$ao" ]; }
waitfor $WAIT al_done
[ "$ao" = transition.handoff ] && ok "the running p1 → p2 effect was committed (handoff), not cancelled" || bad "the running p1 → p2 effect ended in ${ao:-nothing}, expected transition.handoff"
waitfor $WAIT cur_is path "$E1" && ok "e1.mp4 on screen after the /next" || bad "after /next mid-effect: cur $(basename "$(cur path)")"
setting '.GlobalTransitionDurationMs = 300'

echo "== advance-on-end play-time limits: a minimum (a short clip loops, advances at the end of the loop that reaches it) / a maximum (a long one advances, align:now)"
# Wall-clock seconds, 0 = off. Under "Switch when video ends" the rotation's one interval field IS the minimum
# (GlobalIntervalSeconds — the UI's "Minimum play time"); GlobalMaxPlaySeconds is the maximum. The playlists below
# follow the globals (advance-on-end, minimum 0, set at the top). Times are judged by the player's own event
# clocks: t0 = the handoff of the play's own switch (its first item fully shown — 300 ms into that item, a fade).
tev_n() { ctl logs '{"kind_prefix":"transition.","limit":10000}' | jq '.events|length'; }
# after transition event $1: the first switch scheduled to $2 that handed off (or, with $3 = any, the first one scheduled)
# → "<scheduled − t0 ms> <its handoff − t0 ms, -1 = none yet> <align> <t0 as wall ms> <switches scheduled to $2> <cancelled>"
sw_to() { ctl logs '{"kind_prefix":"transition.","limit":10000}' | python3 -c '
import json, sys, datetime
n, p, anyone = int(sys.argv[1]), sys.argv[2], sys.argv[3] == "any"
ev = json.load(sys.stdin)["events"][n:]
def wall(e):
    s = e["t_wall"]; d = datetime.datetime.strptime(s[:19], "%Y-%m-%dT%H:%M:%S").replace(tzinfo=datetime.timezone.utc)
    return int(d.timestamp() * 1000) + int(s[20:23])
h = [e for e in ev if e["kind"] == "transition.handoff"]
if not h: print("none"); sys.exit()
t0 = h[0]["t_mono_ms"]
s = [e for e in ev if e["kind"] == "transition.scheduled" and e.get("path") == p and e["t_mono_ms"] >= t0]
done = {e.get("corr"): e["t_mono_ms"] for e in ev if e["kind"] == "transition.handoff"}
corrs = {x.get("corr") for x in s}
canc = sum(1 for e in ev if e["kind"] == "transition.cancelled" and e.get("corr") in corrs)
pick = [x for x in s if anyone or x.get("corr") in done]
if not pick: print("none"); sys.exit()
x = pick[0]; th = round(done[x.get("corr")] - t0) if x.get("corr") in done else -1
print(round(x["t_mono_ms"] - t0), th, x.get("align"), wall(h[0]), len(s), canc)' "$1" "$2" "${3:-done}"; }
sw_seen() { swr=$(sw_to "$@"); [ "$swr" != none ]; }
sw_field() { echo "$swr" | cut -d' ' -f"$1"; }
t0w() { local v; v=$(sw_field 4); case "$v" in ''|*[!0-9]*) echo 0 ;; *) echo "$v" ;; esac; }   # t0 (wall ms), 0 = none
between() { python3 -c "import sys; sys.exit(0 if $2 <= float('$1') <= $3 else 1)" 2>/dev/null; }
n_sched_to() { ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq --argjson n "$1" --arg p "$2" '[.events[$n:][] | select(.kind=="transition.scheduled" and .path==$p)] | length'; }
nows_after() { ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq --argjson n "$1" '[.events[$n:][] | select(.align=="now")] | length'; }
armed_to() { ctl state | jq -e --arg p "$1" '. as $s | [.transitions[] | select(.phase == "waiting_start" and $s.graph[.to].path == $p)] | length > 0' >/dev/null; }
nsched_all() { ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq '.events|length'; }
stop_now

# min before the play (the program's load picks it up): a.mp4 is 2 s → its loops end at +1.7, +3.7, +5.7 s; the first ≥ 5 s is the 3rd
setting '.GlobalIntervalSeconds = 5 | .GlobalMaxPlaySeconds = 0'
m0=$(tev_n); nw0=$(nows)
post /playlist/play "{\"paths\":[\"$A\",\"$Bc\"],\"settings\":{\"Order\":0}}" >/dev/null
swr=none; waitfor 20000 sw_seen "$m0" "$Bc"
between "$(sw_field 2)" 5200 6400 && [ "$(sw_field 3)" = end ] \
  && ok "min 5 s: the 2 s clip looped and advanced at its 3rd loop's end (handoff +$(sw_field 2) ms, align $(sw_field 3))" \
  || bad "min 5 s on a 2 s clip: $swr (want a handoff at +5.2…6.4 s, align end)"
between "$(sw_field 1)" 3300 5600 && ok "…its aligned switch requested inside the loop that reaches the minimum (+$(sw_field 1) ms)" || bad "min 5 s: the switch was requested at +$(sw_field 1) ms (want +3.3…5.6 s: the 3rd loop)"
[ $(( $(nows) - nw0 )) -le 1 ] && ok "…never cut mid-loop (no align:now switch but the play's own)" || bad "min: $(( $(nows) - nw0 - 1 )) align:now switches besides the play's own"

# min set LIVE while an aligned switch is already armed for the first loop's end (p1.mp4, 4 s: loops end +3.7, +7.7 s)
setting '.GlobalIntervalSeconds = 0'; stop_now
m0=$(tev_n)
post /playlist/play "{\"paths\":[\"$P1\",\"$P2\"],\"settings\":{\"Order\":0}}" >/dev/null
waitfor $WAIT armed_to "$P2" || bad "min live: no aligned switch to p2 armed"
setting '.GlobalIntervalSeconds = 6'; t_set=$(ms_now)
swr=none; waitfor 20000 sw_seen "$m0" "$P2"
echo "     min set $(( t_set - $(t0w) )) ms after p1 showed"
[ $(( t_set - $(t0w) )) -lt 3500 ] || bad "min live: precondition — the setting landed after p1's first loop ended"
between "$(sw_field 2)" 7200 8400 && ok "min 6 s set live: the armed switch was re-armed, p1 advanced at its 2nd loop's end (+$(sw_field 2) ms; $(sw_field 6) cancelled)" \
  || bad "min 6 s set live on a 4 s clip: $swr (want a handoff at +7.2…8.4 s)"
setting '.GlobalIntervalSeconds = 0'; stop_now

# a playlist's own minimum (override): a.mp4 (2 s) with 3 s → advances at its 2nd loop's end (+3.7 s), never at its 1st
m0=$(tev_n)
post /playlist/play "{\"paths\":[\"$A\",\"$Bc\"],\"settings\":{\"Order\":0,\"OverrideGlobalSettings\":true,\"IntervalSeconds\":3,\"SwitchWhenVideoEnds\":true}}" >/dev/null
swr=none; waitfor 15000 sw_seen "$m0" "$Bc"
between "$(sw_field 2)" 3200 4400 && [ "$(sw_field 3)" = end ] && ok "the playlist's own min 3 s: a 2 s clip advanced at its 2nd loop's end (handoff +$(sw_field 2) ms, align $(sw_field 3))" \
  || bad "playlist override min 3 s on a 2 s clip: $swr (want a handoff at +3.2…4.4 s, align end)"
stop_now

# max: e1.mp4 is 12 s → advances 3 s in (align:now, like a timed switch). Minimum 0 (switch at every end otherwise)
setting '.GlobalMaxPlaySeconds = 3 | .GlobalIntervalSeconds = 0'
m0=$(tev_n)
post /playlist/play "{\"paths\":[\"$E1\",\"$E2\"],\"settings\":{\"Order\":0}}" >/dev/null
swr=none; waitfor 15000 sw_seen "$m0" "$E2"
between "$(sw_field 1)" 2300 3900 && [ "$(sw_field 3)" = now ] && ok "max 3 s: the 12 s clip advanced 3 s in (requested +$(sw_field 1) ms, align $(sw_field 3), handed off +$(sw_field 2))" \
  || bad "max 3 s on a 12 s clip: $swr (want align now at +2.3…3.9 s)"
waitfor $WAIT cur_is path "$E2" && ok "…e2 on screen" || bad "max: cur $(basename "$(cur path)")"
setting '.GlobalMaxPlaySeconds = 0'; stop_now

# max set live 1 s in, then an unrelated edit: neither restarts the item's play time (it advances ~5 s after e1 showed, not 5 s after an edit)
m0=$(tev_n)
post /playlist/play "{\"paths\":[\"$E1\",\"$E2\"],\"settings\":{\"Order\":0}}" >/dev/null
waitfor $WAIT cur_is path "$E1"; sleep 1
setting '.GlobalMaxPlaySeconds = 5'; t_set=$(ms_now); sleep 1; setting '.Volume = 90'
swr=none; waitfor 15000 sw_seen "$m0" "$E2"
rel=$(( t_set - $(t0w) )); echo "     max set ${rel} ms after e1 showed"
between "$(sw_field 1)" 4300 5900 && [ "$(sw_field 3)" = now ] && ok "max 5 s set live (+${rel} ms) + a volume edit: advanced at +$(sw_field 1) ms of e1 — the play time kept counting" \
  || bad "max set live: $swr (want align now at +4.3…5.9 s of e1, max set at +${rel} ms)"
setting '.GlobalMaxPlaySeconds = 0 | .Volume = 100'; stop_now

# pause: the play time stands still while paused (no switch during a 4 s pause), then the rest of the 3 s runs
setting '.GlobalMaxPlaySeconds = 3'
m0=$(tev_n)
post /playlist/play "{\"paths\":[\"$E1\",\"$E2\"],\"settings\":{\"Order\":0}}" >/dev/null
waitfor $WAIT cur_is path "$E1"; sleep 0.8
post /pause '{}' >/dev/null; waitfor $WAIT paused_is true; t_p=$(ms_now); sleep 4
n_p=$(n_sched_to "$m0" "$E2"); post /pause '{}' >/dev/null; waitfor $WAIT paused_is false; t_r=$(ms_now)
swr=none; waitfor 15000 sw_seen "$m0" "$E2"
if [ "$swr" = none ]; then played=-1; else played=$(( ${swr%% *} - (t_r - t_p) )); fi
[ "$n_p" = 0 ] && ok "max 3 s: no switch during a 4 s pause" || bad "max: $n_p switches to e2 while paused"
between "$played" 2200 4000 && ok "…advanced after 3 s of PLAY (+$(sw_field 1) ms, $(( t_r - t_p )) ms of it paused)" || bad "max × pause: $swr, paused $(( t_r - t_p )) ms → played ${played} ms (want ~3 s)"
stop_now

# speed 2×: the limits are wall-clock (a video-time 3 s would be 1.5 s of wall clock)
setting '.Speed = 2'
m0=$(tev_n)
post /playlist/play "{\"paths\":[\"$E1\",\"$E2\"],\"settings\":{\"Order\":0}}" >/dev/null
swr=none; waitfor 15000 sw_seen "$m0" "$E2"
between "$(sw_field 1)" 2300 3900 && [ "$(sw_field 3)" = now ] && ok "max 3 s at 2× speed: advanced after 3 s of wall clock (+$(sw_field 1) ms)" || bad "max × speed 2: $swr (want align now at +2.3…3.9 s)"
setting '.Speed = 1'; stop_now

# a one-item playlist never switches to itself (max 2 s, 4 s watched)
setting '.GlobalMaxPlaySeconds = 2'
m0=$(nsched_all)
post /playlist/play "{\"paths\":[\"$E1\"],\"settings\":{\"Order\":0}}" >/dev/null
waitfor $WAIT cur_is path "$E1"; sleep 4
[ "$(n_sched_to "$m0" "$E1")" = 1 ] && ok "max 2 s on a one-item playlist: no switch to itself in 4 s" || bad "one-item playlist: $(n_sched_to "$m0" "$E1") switches to e1 (want only the play's own)"
stop_now

# pure timed (advance-on-end off): a plain timer — the 3 s interval switches MID-video (align:now; e1 is 12 s), the
# maximum (2 s) doesn't apply. The removed "wait for video to end" toggle's key, still in an old settings.json, changes
# nothing (it must not hold the switch for e1's end).
setting '.GlobalSwitchWhenVideoEnds = false | .GlobalIntervalSeconds = 3 | .GlobalWaitForVideoEnd = true'
m0=$(tev_n)
post /playlist/play "{\"paths\":[\"$E1\",\"$E2\"],\"settings\":{\"Order\":0}}" >/dev/null
swr=none; waitfor 15000 sw_seen "$m0" "$E2" any
between "$(sw_field 1)" 2200 3900 && [ "$(sw_field 3)" = now ] && ok "advance-on-end off: the 3 s timer switched mid-video (+$(sw_field 1) ms, align $(sw_field 3)); max 2 s and the old wait key ignored" \
  || bad "pure timed 3 s (max 2 s, an old wait key): $swr (want align now at +2.2…3.9 s — counted from the handoff of the play's own switch, the timer from its request; the 2 s max would land ≤ +2.0 s)"
setting '.GlobalSwitchWhenVideoEnds = true | .GlobalIntervalSeconds = 0 | .GlobalMaxPlaySeconds = 0 | .GlobalWaitForVideoEnd = false'; stop_now

# a per-playlist override (its own rotation): the playlist's max wins over the globals' (2 s here, global 0; no
# minimum — a maximum is never under it)
m0=$(tev_n)
post /playlist/play "{\"paths\":[\"$E1\",\"$E2\"],\"settings\":{\"Order\":0,\"OverrideGlobalSettings\":true,\"IntervalSeconds\":0,\"SwitchWhenVideoEnds\":true,\"MaxPlaySeconds\":2}}" >/dev/null
swr=none; waitfor 15000 sw_seen "$m0" "$E2"
between "$(sw_field 1)" 1300 2900 && [ "$(sw_field 3)" = now ] && ok "the playlist's own max 2 s (override, no minimum): advanced at +$(sw_field 1) ms" || bad "playlist override max 2 s: $swr"
# …and a /playlist/state edit of its max applies live (2 → 0: e2 then plays on — 4 s watched, no align:now switch)
post /playlist/state '{"settings":{"maxPlaySeconds":0}}' >/dev/null; m1=$(nsched_all); sleep 4
[ "$(nows_after "$m1")" = 0 ] && ok "/playlist/state max 0 (live): no more max switches" || bad "/playlist/state max 0: $(nows_after "$m1") align:now switches after it"
stop_now

# a still image under advance-on-end never ends (it switched at once); with a minimum it shows for it
I1=$T/i1.png; ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=red:s=320x180" -frames:v 1 "$I1"
setting '.GlobalIntervalSeconds = 3'
m0=$(tev_n)
post /playlist/play "{\"paths\":[\"$I1\",\"$E1\"],\"settings\":{\"Order\":0}}" >/dev/null
swr=none; waitfor 15000 sw_seen "$m0" "$E1"
between "$(sw_field 2)" 2400 4300 && ok "min 3 s: an image showed for it (handoff to e1 at +$(sw_field 2) ms)" || bad "min 3 s × image: $swr"
setting '.GlobalIntervalSeconds = 0'
stop_now

# an fps cap never stalls a still: VideoFpsCap 30 → an image item plays (never stuck in waiting_ready,
# ready:false — docs/TODO.md "An fps cap stalls a still image"); the cap still reaches the node
setting '.VideoFpsCap = 30'
post /apply "{\"path\":\"$I1\"}" >/dev/null
waitfor $WAIT shows "$I1" && cur_is ready true && cur_near fps_cap 30 && ok "VideoFpsCap 30 × an image: it plays (ready, fps_cap 30 kept)" \
  || bad "VideoFpsCap 30 × image: cur $(basename "$(cur path)") ready $(cur ready) fps_cap $(cur fps_cap), transitions $(ctl state | jq -c '[.transitions[].phase]')"
post /apply "{\"path\":\"$E1\"}" >/dev/null
waitfor $WAIT shows "$E1" && cur_is ready true && ok "…and a video after it plays capped" || bad "VideoFpsCap 30 × video after the image: cur $(basename "$(cur path)") ready $(cur ready)"
setting '.VideoFpsCap = 0'
stop_now

echo "== 0 = off for both limits (minimum 0, maximum 0): a short clip switches at its end, a long one plays to its end"
# p1 (4 s) → e1 (12 s) → e2: each switch at its clip's end (align:end), never cut by a limit
m0=$(tev_n); nw0=$(nows)
post /playlist/play "{\"paths\":[\"$P1\",\"$E1\",\"$E2\"],\"settings\":{\"Order\":0}}" >/dev/null
swr=none; waitfor 25000 sw_seen "$m0" "$E2"; sw_e2=$swr
swr=$(sw_to "$m0" "$E1")
between "$(sw_field 2)" 3200 4400 && [ "$(sw_field 3)" = end ] && ok "0/0: p1 (4 s) switched at its end (handoff +$(sw_field 2) ms, align end)" || bad "0/0 × a 4 s clip: $swr (want a handoff at +3.2…4.4 s, align end)"
swr=$sw_e2
between "$(sw_field 2)" 14800 16400 && [ "$(sw_field 3)" = end ] && ok "0/0: e1 (12 s) played to its end (handoff +$(sw_field 2) ms, align end)" || bad "0/0 × a 12 s clip: $swr (want a handoff at +14.8…16.4 s, align end)"
[ $(( $(nows) - nw0 )) -le 1 ] && ok "…never cut (no align:now switch but the play's own)" || bad "0/0: $(( $(nows) - nw0 - 1 )) align:now switches besides the play's own"
stop_now

echo "== separate timing for scenes ON: a still image (it never ends) switches after \"Switch scenes after\", not at the minimum"
setting '.GlobalIntervalSeconds = 0 | .GlobalMaxPlaySeconds = 0 | .GlobalSeparateSceneTiming = true | .GlobalSwitchScenesAfterSeconds = 3'
m0=$(tev_n)
post /playlist/play "{\"paths\":[\"$I1\",\"$E1\"],\"settings\":{\"Order\":0}}" >/dev/null
swr=none; waitfor 15000 sw_seen "$m0" "$E1"
between "$(sw_field 2)" 2400 4300 && ok "scenes after 3 s (minimum 0): the image showed 3 s (handoff to e1 at +$(sw_field 2) ms)" || bad "scenes after 3 s × image: $swr (want a handoff at +2.4…4.3 s; minimum 0 would flash it by)"
stop_now
setting '.GlobalSwitchScenesAfterSeconds = 1800 | .GlobalMaxPlaySeconds = 2'
m0=$(nsched_all)
post /playlist/play "{\"paths\":[\"$I1\",\"$E1\"],\"settings\":{\"Order\":0}}" >/dev/null
waitfor $WAIT cur_is path "$I1"; sleep 4
[ "$(n_sched_to "$m0" "$E1")" = 0 ] && cur_is path "$I1" && ok "scenes after 30 min (a 2 s maximum): the image still shows after 4 s (the maximum doesn't apply to it)" \
  || bad "scenes after 30 min × max 2 × image: $(n_sched_to "$m0" "$E1") switches to e1, cur $(basename "$(cur path)")"
setting '.GlobalSeparateSceneTiming = false | .GlobalSwitchScenesAfterSeconds = 1800 | .GlobalMaxPlaySeconds = 0'

echo "== /stop"
post /stop '{}' >/dev/null
waitfor $WAIT nothing_shown && ok "/stop → nothing on screen" || bad "/stop left $(cur path)"
not_playing() { curl -sf -m 5 "$U/current" | jq -e '.playing == false' >/dev/null; }
waitfor $WAIT not_playing && ok "/current playing=false" || bad "/current after stop $(curl -sf -m 5 "$U/current")"
nh4=$(handoffs); sleep 3
[ $(handoffs) -eq $nh4 ] && ok "no switches after /stop" || bad "switched after /stop"

echo "== per-item overrides (R61): the item's own source, incl. an in-flight transition's pending B"
setting '.Volume = 100 | .Speed = 1'
LD=$(lib_import "$D" dee)
LB=$(lib_import "$Bc" bee)
[ -f "$LD" ] && [ -f "$LB" ] && ok "imported 2 clips into the temp library" || bad "import: $LD $LB"
g30=$(dB 30); g40=$(dB 40); g70=$(dB 70)
post /apply "{\"path\":\"$LD\"}" >/dev/null
waitfor $WAIT shows "$LD" || bad "/apply dee → cur $(cur path)"
post /library/volume "{\"path\":\"$LD\",\"intValue\":30}" >/dev/null
waitfor $WAIT cur_near gain.user "$g30" && ok "/library/volume 30 on the playing item" || bad "override vol → $(cur gain.user)"
post /library/speed "{\"path\":\"$LD\",\"doubleValue\":1.25}" >/dev/null
waitfor $WAIT cur_near speed 1.25 && ok "/library/speed 1.25 on the playing item" || bad "override speed → $(cur speed)"
post /library/volume "{\"path\":\"$LB\",\"intValue\":40}" >/dev/null
TBR=$(ctl transition "{\"outputs\":\"out:*\",\"to\":{\"path\":\"$LB\",\"loop\":true,\"gain.user\":0},\"align\":\"end\"}")
TB=$(echo "$TBR" | jq -r .to); TBC=$(echo "$TBR" | jq -r .corr)
sleep 0.3   # another client's switch: the backend learns of B from its transition.scheduled event
setting '.Volume = 70'
gB_is() { gB=$(ctl get "{\"path\":\"$TB.gain.user\"}" | jq -r .value); near "$gB" "$1"; }
waitfor $WAIT gB_is "$g40"; gD=$(cur gain.user)
near "$gD" "$g30" && ok "global Volume 70 keeps the playing item's override 30 (gain $gD)" || bad "playing item → $gD"
near "$gB" "$g40" && ok "pending B ($TB) got ITS override 40 (gain $gB)" || bad "pending B → $gB"

echo "== pause during an in-flight transition (R75 final: ONE set player.paused freezes A and the pending B ($TB))"
# $TB is still SCHEDULED (align:end, waiting for a 10 s clip to reach its end) — the recipe holds a
# scheduled/pending B at frame 0 (its own `paused`, nothing to do with player.paused) regardless of our
# toggle; it only comes off hold at its own handoff. So A is the one that proves the
# toggle (it's genuinely playing, not recipe-held) — B's effective_paused must stay true continuously,
# proving the hold survives an unrelated player.paused flip rather than fighting it (docs/player/modules/graph-properties.md
# § Player-level pause: a recipe-held source's own `paused` is never touched by the
# override, so a resume doesn't un-pause what the RECIPE is deliberately holding).
TA=$(srcIdForPath "$LD")
pause_reads() { pp=$(playerPaused); pa=$(srcPaused "$TA"); pb=$(srcPaused "$TB"); [ "$pp" = "$1" ] && [ "$pa" = "$1" ]; }
post /pause '{}' >/dev/null; waitfor $WAIT pause_reads true
[ "$pp" = true ] && [ "$pa" = true ] && [ "$pb" = true ] && ok "/pause → player.paused, A ($TA) and pending B ($TB) both effective_paused" || bad "pause: player=$pp A=$pa B=$pb"
post /pause '{}' >/dev/null; waitfor $WAIT pause_reads false
[ "$pp" = false ] && [ "$pa" = false ] && [ "$pb" = true ] && ok "/pause again → player+A unpaused, B stays held (unaffected, still scheduled)" || bad "unpause: player=$pp A=$pa B=$pb"
# B's part ends here: cancel it, so dee (10 s at 1.25×) keeps the screen through the sections below
# instead of handing off to bee (its own override 40) at its end — under load the checks below
# reached that end ("after SIGCONT → −23.88 dB" = bee's 40 %, not the global 50 %).
ctl cancel "{\"corr\":\"$TBC\"}" >/dev/null
waitfor $WAIT settled || bad "cancel $TBC: transitions $(ctl state | jq -c '[.transitions[].phase]')"
post /library/volume "{\"path\":\"$LD\",\"intValue\":null}" >/dev/null
waitfor $WAIT cur_near gain.user "$g70" && ok "clearing the override → global 70" || bad "cleared → $(cur gain.user)"

echo "== a SIGSTOPped player never stalls the backend (no player I/O under PlayerHelper's _lock; stall breaker)"
body60=$(curl -sf -m 5 "$U/settings" | jq -c '.Volume = 60'); body61=$(echo "$body60" | jq -c '.Volume = 61')
# The COMPOSITOR ($CP) holds the socket — the supervisor never answers requests — so IT must be the one
# stopped; stopping $SP (the supervisor) instead would feel nothing and prove nothing.
kill -STOP "$CP"
m1=$(post_ms /settings "$body60"); m2=$(post_ms /settings "$body61")
m3=$(post_ms /pause '{}'); m4=$(post_ms /volume '{"delta":-5}')
kill -CONT "$CP"
[ "$m1" -lt 500 ] && [ "$m2" -lt 500 ] && ok "/settings Volume with the player stopped: ${m1} ms, then ${m2} ms (< 500)" || bad "/settings took ${m1} / ${m2} ms"
[ "$m3" -lt 500 ] && [ "$m4" -lt 500 ] && ok "/pause ${m3} ms, /volume ${m4} ms with the player stopped (< 500)" || bad "/pause ${m3} ms, /volume ${m4} ms"
sleep 3.5   # the breaker re-opens 3 s after the last timeout
setting '.Volume = 50'
waitfor $WAIT cur_near gain.user -18.0618 && ok "after SIGCONT: /settings Volume 50 applies again" || bad "after SIGCONT → $(cur gain.user) on $(basename "$(cur path)")"
[ "$(playerPaused)" = false ] || post /pause '{}' >/dev/null   # the /pause sent while stopped was dropped (breaker) — normalize
post /stop '{}' >/dev/null; waitfor $WAIT nothing_shown || bad "/stop left $(cur path)"

echo "== supervised restart (kill -9 the COMPOSITOR, never the supervisor): the backend reconnects"
echo "== R81: the backend's current settings survive it (OnRestarted re-applies them)"
g37=$(dB 37)
post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT shows "$A" || bad "/apply a → cur $(cur path)"
setting '.Volume = 37'
waitfor $WAIT cur_near gain.user "$g37" && ok "Volume 37 before the kill" || bad "pre-kill volume → $(cur gain.user)"
re0=$(reapplies)
# Killing $SP outright would tear down the WHOLE supervisor+child tree (PR_SET_PDEATHSIG) — no restart
# at all. The real crash-recovery path is SIGKILLing the COMPOSITOR while its supervisor ($SP) lives:
# the supervisor restarts it (--restore) with a NEW hello.pid, same hello.supervisor_pid, in ~150-260 ms.
oldCP=$CP; kill -9 "$CP"
for _ in $(seq 1 30); do CP=$(comp_pid); [ -n "$CP" ] && [ "$CP" != "$oldCP" ] && break; sleep 0.05; done
[ -n "$CP" ] && [ "$CP" != "$oldCP" ] && ok "compositor restarted: $oldCP -> $CP within 1.5 s" || bad "no new hello.pid within 1.5 s after killing $oldCP"
[ "$(sup_pid)" = "$SP" ] && ok "same supervisor $SP after the restart" || bad "supervisor_pid $(sup_pid) != $SP after restart"
kill -0 "$SP" 2>/dev/null && ok "supervisor $SP never died" || bad "supervisor $SP is gone — it should have survived its child's crash"
# the adapter's queued OnRestarted reapply (it logs once it has pushed every value)
waitfor $WAIT reapply_seen "$re0" && ok "R81: adapter log shows a reapply after the restart" || bad "R81: no reapply log line after the restart"
waitfor $WAIT cur_near gain.user "$g37" && ok "R81: gain.user still 37% ($(cur gain.user)) after the supervised restart" || bad "R81: gain.user $(cur gain.user) after restart, want $g37"
n0=$(handoffs)   # the temp state dir's event log spans both the old and the restarted compositor
post /playlist/play "{\"paths\":[\"$A\",\"$Bc\"],\"settings\":{\"Order\":0}}" >/dev/null
nh=$(rotation_window "$n0" 6000)
gaps=$(ctl logs '{"kind_prefix":"transition.handoff","limit":10000}' | jq -c --argjson n "$n0" '[.events[$n:] | map(.t_mono_ms) | . as $t | range(1; length) | ($t[.] - $t[.-1] | floor)]')
echo "     handoff gaps (ms): $gaps"
[ $nh -ge 2 ] && [ $nh -le 5 ] && ok "rotation runs on the new player ($nh handoffs in 6 s)" || bad "after restart: $nh handoffs in 6 s"
echo "$gaps" | jq -e '.[1:] | all(. >= 1200)' >/dev/null && ok "no switch storm after the restart (aligned gaps ≥ 1.2 s)" || bad "storm: gaps $gaps"
stop_now

echo "== I3: a keybind's toggle-pause (a separate one-shot CLI process) survives a compositor restart"
post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT shows "$A" || bad "/apply a → cur $(cur path)"
pp=$(playerPaused); [ "$pp" = false ] && ok "a new session (/apply) plays" || bad "/apply left player.paused $pp"
"$DOTNET" "$DLL" toggle-pause > "$T/cli1.log" 2>&1
waitfor $WAIT paused_is true && ok "CLI toggle-pause → player.paused" || bad "CLI toggle → $(playerPaused)"
# Precondition: the player's snapshot carries the pause (written 250 ms after a change — a fixed 0.6 s
# wait didn't always cover it under load, and a crash before it restores the player unpaused).
waitfor $WAIT snap_paused true || bad "the snapshot never recorded player.paused=true: $(jq -c .player "$SNAP" 2>&1)"
re0=$(reapplies)
oldCP=$CP; kill -9 "$CP"
for _ in $(seq 1 30); do CP=$(comp_pid); [ -n "$CP" ] && [ "$CP" != "$oldCP" ] && break; sleep 0.05; done
# the backend's OnRestarted reapply must have RUN before this proves it didn't flip the pause
waitfor $WAIT reapply_seen "$re0" || bad "no reapply after the restart (compositor $oldCP → $CP)"
pp=$(playerPaused); [ "$pp" = true ] && ok "pause survived the restart + the backend's reapply (not flipped)" || bad "after restart: player.paused $pp"
"$DOTNET" "$DLL" toggle-pause > "$T/cli2.log" 2>&1
waitfor $WAIT paused_is false && ok "a second CLI toggle resumes" || bad "second CLI toggle → $(playerPaused)"

echo "== I1: pause → /stop → /apply: the new session plays (legacy semantics)"
post /pause '{}' >/dev/null; waitfor $WAIT paused_is true || bad "/pause → player.paused $(playerPaused)"
stop_now
waitfor $WAIT paused_is false && ok "/stop cleared player.paused" || bad "after /stop: player.paused $(playerPaused)"
post /apply "{\"path\":\"$Bc\"}" >/dev/null; waitfor $WAIT shows "$Bc"
tb=$(srcIdForPath "$Bc"); cp=$(cur path); ep=$(srcPaused "$tb")
[ "$cp" = "$Bc" ] && [ "$ep" = false ] && ok "/apply after pause+stop plays b ($tb)" || bad "/apply after stop: cur $cp effective_paused $ep"
post /pause '{}' >/dev/null; waitfor $WAIT paused_is true || bad "/pause → player.paused $(playerPaused)"
post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT shows "$A"
pp=$(playerPaused); cp=$(cur path)
[ "$pp" = false ] && [ "$cp" = "$A" ] && ok "pause → /apply (no stop): the new session plays" || bad "pause → /apply: player.paused $pp, cur $cp"
stop_now

echo "== I4: every output gone (monitors off): an advance-on-end rotation never spins, the last target shows on replug"
post /playlist/play "{\"paths\":[\"$A\",\"$Bc\",\"$C\"],\"settings\":{\"Order\":0}}" >/dev/null; sleep 3
ctl headless.remove_output '{"name":"VIRTUAL-1"}' >/dev/null; ctl headless.remove_output '{"name":"VIRTUAL-2"}' >/dev/null
sleep 1
ns0=$(ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq '.events|length')
sleep 8
ns1=$(ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq '.events|length')
[ $((ns1 - ns0)) -le 2 ] && ok "no switch storm with no output: $((ns1 - ns0)) switch request(s) in 8 s" || bad "with no output: $((ns1 - ns0)) switch requests in 8 s (a spin)"
pk=$(ctl state | jq -r .parked); last=$(ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq -r '.events[-1].to')
[ "$pk" = "$last" ] && ok "the last requested target ($last) is the parked wallpaper" || bad "parked $pk, last target $last"
nh0=$(handoffs)
ctl headless.add_output '{"name":"VIRTUAL-3","width":640,"height":360,"hz":60}' >/dev/null
v3_shows() { v3=$(ctl get '{"path":"lay:VIRTUAL-3:main.content"}' | jq -r .value); [ "$v3" = "$1" ]; }
waitfor $WAIT v3_shows "$last" && ok "replug shows the last target" || bad "replug shows $v3"
waitfor $WAIT handed_more "$nh0" && ok "rotation resumes after the replug" || bad "rotation stalled after the replug"
stop_now
ctl headless.add_output '{"name":"VIRTUAL-2","width":320,"height":180,"hz":60}' >/dev/null

echo "== I4: trash of the parked wallpaper (no output shows it): it stops, an output that comes back shows nothing"
parked() { ctl state | jq -r '.parked // empty'; }
QP=$(lib_import "$A" parked-one)
post /apply "{\"path\":\"$QP\"}" >/dev/null; waitfor $WAIT shows "$QP" || bad "precondition: /apply → cur $(basename "$(cur path)")"
ctl headless.remove_output '{"name":"VIRTUAL-3"}' >/dev/null; ctl headless.remove_output '{"name":"VIRTUAL-2"}' >/dev/null
waitfor $WAIT eval '[ -n "$(parked)" ]' || bad "precondition: no output, yet nothing parked — this proved nothing"
item=$(curl -sf -m 5 "$U/library" | jq -c --arg p "$QP" '[.[] | select(.videoPath==$p)][0]')
post /library/trash "{\"items\":[$item]}" >/dev/null
waitfor $WAIT eval '[ -z "$(parked)" ]' && ok "trash of the parked wallpaper → nothing parked" || bad "trash of the parked wallpaper: still parked ($(parked))"
ctl headless.add_output '{"name":"VIRTUAL-3","width":640,"height":360,"hz":60}' >/dev/null
ctl headless.add_output '{"name":"VIRTUAL-2","width":320,"height":180,"hz":60}' >/dev/null
sleep 1
nothing_shown && ok "…and the outputs that come back show nothing" || bad "the trashed wallpaper came back with the outputs: cur $(basename "$(cur path)")"
stop_now

echo "== Task 20c: /next /prev /random skip scenes under liascape-player (never a 500, never land on one)"
# Minimal fake scene items the way LibraryService/PlayerHelper actually recognize them (.claude/rules/backend/library.md):
# a library-item FOLDER with project.json {"type":"scene"} and NO media file — exactly
# what IsSceneFolder checks, and exactly what makes PlayerHelper.IsScenePath (no media extension) true
# for that folder's path. No linux-wallpaperengine / scene.pkg needed to be *recognized* as a scene —
# only to actually render one, which these never attempt (they must be SKIPPED, not launched).
postcode() { curl -s -o /dev/null -w '%{http_code}' -m 10 -X POST -H 'Content-Type: application/json' -d "${2:-{}}" "$U$1"; }
postbody() { curl -s -m 10 -X POST -H 'Content-Type: application/json' -d "${2:-{}}" "$U$1"; }

mkdir -p "$LIB/imported/sv1" "$LIB/imported/sv2" "$LIB/imported/sv3" "$LIB/imported/ss1" "$LIB/imported/ss2"
cp "$A" "$LIB/imported/sv1/sv1.mp4"; cp "$A" "$LIB/imported/sv2/sv2.mp4"; cp "$A" "$LIB/imported/sv3/sv3.mp4"
echo '{"type":"scene"}' > "$LIB/imported/ss1/project.json"
echo '{"type":"scene"}' > "$LIB/imported/ss2/project.json"
SV1=$LIB/imported/sv1/sv1.mp4; SV2=$LIB/imported/sv2/sv2.mp4; SV3=$LIB/imported/sv3/sv3.mp4
SS1=$LIB/imported/ss1; SS2=$LIB/imported/ss2
curl -sf -m 5 "$U/library" | jq -e --arg p "$SS1" '[.[] | select(.videoPath==$p)][0].isScene == true' >/dev/null \
  && ok "fake scene item recognized by /library (isScene=true, no media file)" || bad "fake scene not recognized as a scene"

post /apply "{\"path\":\"$SV1\"}" >/dev/null
waitfor $WAIT shows "$SV1" && ok "/apply sv1 (library/single-wallpaper mode) → cur sv1" || bad "/apply sv1 → cur $(cur path)"

step_many() {   # $1 = /next|/prev|/random, $2 = iteration count
  local route=$1 n=$2 allok=1 sceneHit=0 i p code codes=""
  for i in $(seq 1 "$n"); do
    code=$(postcode "$route")
    [ "$code" = 200 ] || { allok=0; codes="$codes #$i:$code"; }
    sleep 0.5
    p=$(cur path)
    { [ "$p" = "$SS1" ] || [ "$p" = "$SS2" ]; } && sceneHit=1
  done
  [ "$allok" = 1 ] && ok "$n x $route all returned 200 (mixed video/scene library)" || bad "$n x $route had a non-200 response:$codes (000 = no answer within 10 s)"
  [ "$sceneHit" = 0 ] && ok "$n x $route never landed on a scene" || bad "$route landed on a scene — StepLibrary/ApplyRandom didn't skip it"
}
step_many /next 20
step_many /prev 20
step_many /random 20

echo "== a user switch from a pause: \"Stay paused when switching\" on keeps it, off resumes (a single wallpaper stepping the library)"
waitfor $WAIT settled
post /pause '{}' >/dev/null; waitfor $WAIT paused_is true || bad "precondition: /pause → player.paused $(playerPaused)"
setting '.StayPausedWhenSwitching = true'
p0=$(cur path); post /next '{}' >/dev/null
waitfor $WAIT eval '! cur_is path "$p0" && settled' && paused_is true && ok "Stay paused on: /next switched ($(basename "$p0") → $(basename "$(cur path)")) and the pause stayed" || bad "Stay paused on: /next → cur $(basename "$(cur path)"), player.paused $(playerPaused)"
setting '.StayPausedWhenSwitching = false'
p0=$(cur path); post /next '{}' >/dev/null
waitfor $WAIT eval '! cur_is path "$p0" && settled' && waitfor $WAIT paused_is false && ok "Stay paused off: /next switched and resumed" || bad "Stay paused off: /next → cur $(basename "$(cur path)"), player.paused $(playerPaused)"

echo "== Task 20c: an all-scene library → 409, no hang, no crash, current wallpaper untouched"
mv "$LIB/imported/sv1" "$T/removed-sv1"; mv "$LIB/imported/sv2" "$T/removed-sv2"; mv "$LIB/imported/sv3" "$T/removed-sv3"
mv "$(dirname "$LD")" "$T/removed-ld"; mv "$(dirname "$LB")" "$T/removed-lb"
before=$(cur path)
# from a pause: a next / random / previous with nothing to switch to must not resume it either
post /pause '{}' >/dev/null; waitfor $WAIT paused_is true || bad "precondition: /pause → player.paused $(playerPaused)"
code=$(postcode /next); body=$(postbody /next)
[ "$code" = 409 ] && ok "/next on an all-scene library → 409 (not a 500, not a hang)" || bad "/next on all-scene library → $code"
echo "$body" | jq -e '.error | contains("No playable wallpaper")' >/dev/null \
  && ok "409 body carries a clear message: $(echo "$body" | jq -r .error)" || bad "409 body: $body"
after=$(cur path)
[ "$after" = "$before" ] && ok "the failed /next left the current wallpaper untouched ($before)" || bad "cur path changed: $before -> $after"
code=$(postcode /random)
[ "$code" = 409 ] && ok "/random on an all-scene library → 409 too" || bad "/random on all-scene library → $code"
code=$(postcode /prev)
[ "$code" = 409 ] && ok "/prev on an all-scene library → 409 too" || bad "/prev on all-scene library → $code"
sleep 0.5
paused_is true && ok "…and none of them lifted the pause" || bad "a 409 next/random/prev resumed the paused wallpaper (player.paused $(playerPaused))"

echo "== a playlist with nothing playable (every item a scene, scenes can't play): refused with why, what plays stays"
ls0=$(jq -c .LastSession "$XDG_CONFIG_HOME/liascape/settings.json")
msg=$(post /playlist/play "{\"paths\":[\"$SS1\",\"$SS2\"],\"settings\":{\"order\":0}}" | jq -r '.message // ""')
sleep 1
case "$msg" in *"Nothing in this playlist can play"*) ok "/playlist/play → \"$msg\"" ;; *) bad "/playlist/play of only scenes → message \"$msg\"" ;; esac
progs=$(ctl state | jq -c '[.programs[]?]')
[ "$(cur path)" = "$before" ] && [ "$progs" = "[]" ] && ok "…the current wallpaper untouched, no program" || bad "after the refused play: cur $(basename "$(cur path)"), programs $progs"
[ "$(jq -c .LastSession "$XDG_CONFIG_HOME/liascape/settings.json")" = "$ls0" ] && ok "…and the session it would have started isn't saved" || bad "a refused play saved LastSession: $(jq -c .LastSession "$XDG_CONFIG_HOME/liascape/settings.json")"
post /pause '{}' >/dev/null; waitfor $WAIT paused_is false || bad "unpause → player.paused $(playerPaused)"

mv "$T/removed-sv1" "$LIB/imported/sv1"; mv "$T/removed-sv2" "$LIB/imported/sv2"; mv "$T/removed-sv3" "$LIB/imported/sv3"
mv "$T/removed-ld" "$(dirname "$LD")"; mv "$T/removed-lb" "$(dirname "$LB")"
# The pure "scenes reachable when AllowScenes=true" decision-point check lives in the self-test
# (LiascapePlayerSelfTest.SceneSkipAssertions).
stop_now

echo "== Phase 2: scenes under liascape-player (synthetic scenes — the player runs with LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES=1)"
# Synthetic scene items (mk_scene, above). The scene-skip section's fake scenes have no liascape-synthetic.json (they'd need WE's assets): out of the library meanwhile
mv "$LIB/imported/ss1" "$T/removed-ss1"; mv "$LIB/imported/ss2" "$T/removed-ss2"
S1=$LIB/workshop/900000001; S2=$LIB/workshop/900000002; S3=$LIB/workshop/900000003; S4=$LIB/workshop/900000004
mk_scene "$S1" '{"pattern":"solid","rgb":[255,0,0],"native":[640,360],"has_audio":true,"tone_hz":440}'
mk_scene "$S2" '{"pattern":"solid","rgb":[0,0,255],"native":[640,360],"has_audio":true,"tone_hz":660}'
mk_scene "$S3" '{"pattern":"solid","rgb":[0,255,0],"native":[640,360],"crash_after_ms":400}'
mk_scene "$S4" '{"pattern":"solid","native":[640,360]}'
IDX=$LIB/workshop/index.json
setting '.AllowScenes = true | .Volume = 100 | .Speed = 1 | .NoAudio = false'
pe_scenes() { curl -sf -m 5 "$U/player-engine" | jq -c .scenes; }
curl -sf -m 5 "$U/player-engine" | jq -e '.scenes.available == true' >/dev/null && ok "/player-engine.scenes: $(pe_scenes)" || bad "/player-engine.scenes: $(pe_scenes)"
waudio() { ctl probe '{"name":"workers"}' | jq -r --arg id "$1" ".workers[] | select(.id==\$id) | .audio.$2"; }
pid_gone() { ! kill -0 "$1" 2>/dev/null; }

t_ap=$(ms_now); post /apply "{\"path\":\"$S1\"}" >/dev/null
waitfor 3000 scene_ready "$S1" && ok "/apply a scene → cur kind scene, ready in $(( $(ms_now) - t_ap )) ms" || bad "/apply a scene → path $(basename "$(cur path)") kind $(cur kind) ready $(cur ready)"
[ "$(cur preview)" = "$S1/preview.png" ] && ok "the scene source carries the item's preview" || bad "preview → $(cur preview)"
SID=$(srcIdForPath "$S1"); WP=$(wpid "$SID")
[ -n "$WP" ] && kill -0 "$WP" 2>/dev/null && ok "its worker runs (pid $WP)" || bad "no worker for $SID: $(ctl state | jq -c .workers)"
setting '.Volume = 50'; waitfor $WAIT cur_near gain.user -18.0618 && ok "Volume 50 → the scene's gain.user $(cur gain.user)" || bad "Volume 50 → scene gain.user $(cur gain.user)"
waitfor $WAIT eval '[ "$(waudio "$SID" gain_db)" != null ] && near "$(waudio "$SID" gain_db)" -18.0618 0.05' && ok "…reaches the worker's stream ($(waudio "$SID" gain_db) dB)" || bad "worker audio gain_db $(waudio "$SID" gain_db)"
setting '.Volume = 100'
setting '.NoAudio = true'
waitfor $WAIT eval 'cur_is no_audio true && [ "$(waudio "$SID" no_audio)" = true ]' && [ "$(wpid "$SID")" = "$WP" ] && ok "NoAudio → the scene's no_audio live (worker too), same worker $WP" || bad "NoAudio → no_audio $(cur no_audio), worker $(waudio "$SID" no_audio), pid $WP → $(wpid "$SID")"
setting '.NoAudio = false'
waitfor $WAIT eval 'cur_is no_audio false && [ "$(waudio "$SID" no_audio)" = false ]' && [ "$(wpid "$SID")" = "$WP" ] && ok "NoAudio off → live, same worker" || bad "NoAudio off → $(cur no_audio) / $(waudio "$SID" no_audio), pid $(wpid "$SID")"
out_fps() { ctl get "{\"path\":\"out:$1.scene_fps\"}" | jq -r .value; }
# the outputs there are now (the I4 section above replugs them as VIRTUAL-3 + VIRTUAL-2)
OUTS=$(ctl state | jq -c '[.outputs[].name]'); O1=$(echo "$OUTS" | jq -r '.[0]')
all_fps() { echo "$OUTS" | jq -r '.[]' | while read -r o; do near "$(out_fps "$o")" "$1" || return 1; done; }
fps_now() { all_fps "$1" && near "$(ctl probe '{"name":"workers"}' | jq -r --arg id "$SID" '.workers[] | select(.id==$id) | .fps_target')" "$1"; }
setting '.SceneFps = 45'
waitfor $WAIT fps_now 45 && [ "$(wpid "$SID")" = "$WP" ] && ok "SceneFps 45 → on $OUTS each out:<c>.scene_fps 45 live, the worker ticks at 45, same pid" || bad "SceneFps 45 → out:$O1 $(out_fps "$O1"), worker $(ctl probe '{"name":"workers"}' | jq -c --arg id "$SID" '.workers[] | select(.id==$id) | {fps_target, pid}')"
setting '.SceneFps = 15'
waitfor $WAIT fps_now 15 && ok "SceneFps back to 15, live" || bad "SceneFps 15 → out:$O1 $(out_fps "$O1")"

# /library/volume on the playing scene moves that source only — mid-fade (6 s) to another scene, both live
setting '.GlobalTransitionDurationMs = 6000'
post /apply "{\"path\":\"$S2\"}" >/dev/null
fade_running() { ctl state | jq -e '[.transitions[] | select(.phase=="running")] | length > 0' >/dev/null; }
waitfor $WAIT fade_running || bad "no S1 → S2 fade running"
ID1=$SID; ID2=$(srcIdForPath "$S2")
gain_of() { ctl get "{\"path\":\"$1.gain.user\"}" | jq -r .value; }
g2a=$(gain_of "$ID2"); g30=$(dB 30)
post /library/volume "{\"path\":\"$S1\",\"intValue\":30}" >/dev/null
waitfor $WAIT eval 'near "$(gain_of "$ID1")" "$g30"' && near "$(gain_of "$ID2")" "$g2a" && ok "/library/volume 30 on scene 1 mid-fade → its source only (gain $(gain_of "$ID1"); scene 2 stays $(gain_of "$ID2"))" || bad "/library/volume mid-fade: $ID1 $(gain_of "$ID1") (want $g30), $ID2 $(gain_of "$ID2") (was $g2a)"
post /library/volume "{\"path\":\"$S1\",\"intValue\":100}" >/dev/null   # == global → the override is dropped
setting '.GlobalTransitionDurationMs = 300'
waitfor 15000 shows "$S2" || bad "the 6 s fade never handed off: cur $(basename "$(cur path)")"
WP2=$(wpid "$ID2"); t_stop=$(ms_now); post /stop '{}' >/dev/null
[ -n "$WP2" ] && waitfor 1000 pid_gone "$WP2" && ok "/stop → the scene's worker ($WP2) gone in $(( $(ms_now) - t_stop )) ms" || bad "/stop: worker $WP2 still alive after 1 s"
waitfor $WAIT nothing_shown || bad "/stop left $(cur path)"

# switches with scenes: V→S, S→S, S→V through /next (full-live fades), and an aligned V→S at A's end
ns=$(nsch)
post /playlist/play "{\"paths\":[\"$D\",\"$S1\",\"$S2\"],\"settings\":{\"Order\":0}}" >/dev/null
# (a video's aligned switch to the next item is armed at once, so "settled" never holds while D plays)
waitfor $WAIT cur_is path "$D" || bad "play [d, s1, s2] → cur $(basename "$(cur path)")"
for step in "V→S:$S1" "S→S:$S2" "S→V:$D"; do
  what=${step%%:*}; to=${step#*:}; ns=$(nsch); post /next '{}' >/dev/null
  if waitfor $WAIT switched_to "$to" "$ns"; then
    m=$(method_of "$sc"); [ "$m" = "fade full-live" ] && waitfor $WAIT cur_is path "$to" && ok "/next $what ($(basename "$to")): $m, handed off ($sc)" || bad "/next $what: $m, cur $(basename "$(cur path)")"
  else bad "/next $what: no handoff to $(basename "$to") (corr ${sc:-none}), cur $(basename "$(cur path)")"; fi
done
stop_now
ns=$(nsch)
post /playlist/play "{\"paths\":[\"$A\",\"$S1\"],\"settings\":{\"Order\":0}}" >/dev/null
waitfor 15000 switched_to "$S1" "$ns" end && waitfor $WAIT scene_ready "$S1" && ok "an aligned V→S at the video's end ($sc): $(method_of "$sc"), the scene shows" || bad "aligned V→S: corr ${sc:-none}, cur $(basename "$(cur path)") kind $(cur kind)"
stop_now
# a scene never ends: under advance-on-end it plays until the minimum play time (it has no end to wait for — the
# minimum reached IS its end), else until the maximum, else until a user switch (align:now, a transition like a timed switch)
m0=$(nsched_all)
post /playlist/play "{\"paths\":[\"$S1\",\"$A\"],\"settings\":{\"Order\":0}}" >/dev/null
waitfor $WAIT scene_ready "$S1"; sleep 4
[ "$(n_sched_to "$m0" "$A")" = 0 ] && ok "advance-on-end, no minimum, no maximum: the scene still plays after 4 s" || bad "a scene under advance-on-end (no limits) switched within 4 s ($(n_sched_to "$m0" "$A") switches to a)"
stop_now
setting '.GlobalIntervalSeconds = 3'
m0=$(tev_n)
post /playlist/play "{\"paths\":[\"$S1\",\"$A\"],\"settings\":{\"Order\":0}}" >/dev/null
swr=none; waitfor 15000 sw_seen "$m0" "$A"
between "$(sw_field 1)" 2300 3900 && [ "$(sw_field 3)" = now ] && ok "min 3 s on a scene: advanced once it was reached (+$(sw_field 1) ms, align $(sw_field 3))" || bad "min 3 s × scene: $swr (want align now at +2.3…3.9 s)"
setting '.GlobalIntervalSeconds = 0'; stop_now
setting '.GlobalMaxPlaySeconds = 3'
m0=$(tev_n)
post /playlist/play "{\"paths\":[\"$S1\",\"$A\"],\"settings\":{\"Order\":0}}" >/dev/null
swr=none; waitfor 15000 sw_seen "$m0" "$A"
between "$(sw_field 1)" 2300 3900 && [ "$(sw_field 3)" = now ] && ok "max 3 s on a scene: advanced 3 s in (+$(sw_field 1) ms, align $(sw_field 3))" || bad "max 3 s × scene: $swr (want align now at +2.3…3.9 s)"
setting '.GlobalMaxPlaySeconds = 0'; stop_now
# both set → the minimum (docs/decisions.md § "A scene's minimum play time beats its maximum"; the maximum is never
# under it): min 3 s + max 6 s → the scene moves at its 3 s, not the 6 s maximum
setting '.GlobalIntervalSeconds = 3 | .GlobalMaxPlaySeconds = 6'
m0=$(tev_n)
post /playlist/play "{\"paths\":[\"$S1\",\"$A\"],\"settings\":{\"Order\":0}}" >/dev/null
swr=none; waitfor 15000 sw_seen "$m0" "$A"
between "$(sw_field 1)" 2300 3900 && [ "$(sw_field 3)" = now ] && ok "min 3 s + max 6 s on a scene: it moved at the minimum (+$(sw_field 1) ms, align $(sw_field 3))" || bad "min 3 + max 6 × scene: $swr (want align now at +2.3…3.9 s — the minimum, not the maximum)"
setting '.GlobalIntervalSeconds = 0 | .GlobalMaxPlaySeconds = 0'; stop_now
# …a playlist's own limits (its override): a body's max 2 s under its min 5 s plays as max 5 s (never a 2 s cut)
m0=$(tev_n)
post /playlist/play "{\"paths\":[\"$S1\",\"$A\"],\"settings\":{\"Order\":0,\"OverrideGlobalSettings\":true,\"SwitchWhenVideoEnds\":true,\"IntervalSeconds\":5,\"MaxPlaySeconds\":2,\"SeparateSceneTiming\":false}}" >/dev/null
swr=none; waitfor 15000 sw_seen "$m0" "$A"
between "$(sw_field 1)" 4300 5900 && [ "$(sw_field 3)" = now ] && ok "a playlist's min 5 s + max 2 s on a scene: the minimum (+$(sw_field 1) ms)" || bad "playlist min 5 + max 2 × scene: $swr (want align now at +4.3…5.9 s)"
[ "$(curl -sf -m 5 "$U/playlist/state" | jq .settings.maxPlaySeconds)" = 5 ] && ok "…its maximum stored as 5 (never under the minimum)" || bad "the playlist's max 2 under min 5 stored as $(curl -sf -m 5 "$U/playlist/state" | jq .settings.maxPlaySeconds), want 5"
stop_now

echo "-- separate timing for scenes: ON → a scene switches after its own time (never 0), the minimum / maximum don't apply to it; videos keep theirs"
setting '.GlobalIntervalSeconds = 6 | .GlobalMaxPlaySeconds = 0 | .GlobalSeparateSceneTiming = true | .GlobalSwitchScenesAfterSeconds = 3'
m0=$(tev_n)
post /playlist/play "{\"paths\":[\"$S1\",\"$A\"],\"settings\":{\"Order\":0}}" >/dev/null
swr=none; waitfor 15000 sw_seen "$m0" "$A"
between "$(sw_field 1)" 2300 3900 && [ "$(sw_field 3)" = now ] && ok "scenes after 3 s (minimum 6 s): the scene advanced at its own 3 s (+$(sw_field 1) ms, align $(sw_field 3))" || bad "scenes after 3 s × min 6 × scene: $swr (want align now at +2.3…3.9 s)"
stop_now
# e1 → s1 → e2 with a 3 s maximum and scenes after 5 s: e1 is cut at 3 s (the maximum is a video's), s1 plays its own 5 s
setting '.GlobalIntervalSeconds = 0 | .GlobalMaxPlaySeconds = 3 | .GlobalSwitchScenesAfterSeconds = 5'
m0=$(tev_n)
post /playlist/play "{\"paths\":[\"$E1\",\"$S1\",\"$E2\"],\"settings\":{\"Order\":0}}" >/dev/null
swr=none; waitfor 20000 sw_seen "$m0" "$E2"; sw_e2=$swr
swr=$(sw_to "$m0" "$S1")
between "$(sw_field 1)" 2300 3900 && [ "$(sw_field 3)" = now ] && ok "max 3 s still cuts a video with the scene timing on (e1 → s1 at +$(sw_field 1) ms)" || bad "max 3 s × video × scene timing on: $swr"
s1_at=$(sw_field 1); swr=$sw_e2
d=$(( ${swr%% *} - ${s1_at:-0} ))
between "$d" 4300 6000 && [ "$(sw_field 3)" = now ] && ok "…and s1 played its own 5 s, not the 3 s maximum (s1 → e2 $d ms after its switch)" || bad "scenes after 5 s × max 3 s × scene: $swr ($d ms after s1's switch; want 4.3…6.0 s)"
stop_now
# scenes after 30 min: the scene stays, the maximum (2 s) doesn't move it
setting '.GlobalMaxPlaySeconds = 2 | .GlobalSwitchScenesAfterSeconds = 1800'
m0=$(nsched_all)
post /playlist/play "{\"paths\":[\"$S1\",\"$A\"],\"settings\":{\"Order\":0}}" >/dev/null
waitfor $WAIT scene_ready "$S1"; sleep 4
[ "$(n_sched_to "$m0" "$A")" = 0 ] && ok "scenes after 30 min (a 2 s maximum): the scene still plays after 4 s" || bad "scenes after 30 min × max 2 × scene: $(n_sched_to "$m0" "$A") switches to a"
stop_now
# a one-item playlist never switches to itself
setting '.GlobalMaxPlaySeconds = 0 | .GlobalSwitchScenesAfterSeconds = 2'
m0=$(nsched_all)
post /playlist/play "{\"paths\":[\"$S1\"],\"settings\":{\"Order\":0}}" >/dev/null
waitfor $WAIT scene_ready "$S1"; sleep 4
[ "$(n_sched_to "$m0" "$S1")" = 1 ] && ok "scenes after 2 s on a one-item playlist: no switch to itself in 4 s" || bad "one-item scene playlist: $(n_sched_to "$m0" "$S1") switches to s1 (want only the play's own)"
stop_now
# OFF → the video rules (the minimum reached is a scene's end): "Switch scenes after" is ignored
setting '.GlobalSeparateSceneTiming = false | .GlobalIntervalSeconds = 3 | .GlobalSwitchScenesAfterSeconds = 9'
m0=$(tev_n)
post /playlist/play "{\"paths\":[\"$S1\",\"$A\"],\"settings\":{\"Order\":0}}" >/dev/null
swr=none; waitfor 15000 sw_seen "$m0" "$A"
between "$(sw_field 1)" 2300 3900 && [ "$(sw_field 3)" = now ] && ok "separate timing OFF: the scene moved at the minimum 3 s (+$(sw_field 1) ms), its own 9 s ignored" || bad "separate timing off × min 3 × scene: $swr"
stop_now
# live: OFF (min 0, max 0 → the scene stays) → ON with 4 s ~1.5 s in, then an unrelated edit: it advances 4 s after s1
# showed — the play time kept counting, neither edit restarted it
setting '.GlobalIntervalSeconds = 0 | .GlobalSwitchScenesAfterSeconds = 1800'
m0=$(tev_n)
post /playlist/play "{\"paths\":[\"$S1\",\"$A\"],\"settings\":{\"Order\":0}}" >/dev/null
waitfor $WAIT scene_ready "$S1"; sleep 1.5
setting '.GlobalSeparateSceneTiming = true | .GlobalSwitchScenesAfterSeconds = 4'; t_set=$(ms_now); sleep 1; setting '.Volume = 90'
swr=none; waitfor 15000 sw_seen "$m0" "$A"
rel=$(( t_set - $(t0w) )); echo "     separate timing turned on ${rel} ms after s1 showed"
between "$(sw_field 1)" 3300 5000 && [ "$(sw_field 3)" = now ] && ok "separate timing on + 4 s set live (+${rel} ms) + a volume edit: s1 advanced at +$(sw_field 1) ms of its play" \
  || bad "scene timing live: $swr (want align now at +3.3…5.0 s of s1, set at +${rel} ms)"
setting '.Volume = 100'; stop_now
# a playlist's own (override): its 30 min beats the globals' 2 s; a /playlist/state edit to 4 s ~1 s in (and an
# unrelated transition edit after it) → it advances 4 s after s1 showed
setting '.GlobalSwitchScenesAfterSeconds = 2'
m0=$(tev_n)
post /playlist/play "{\"paths\":[\"$S1\",\"$A\"],\"settings\":{\"Order\":0,\"OverrideGlobalSettings\":true,\"SwitchWhenVideoEnds\":true,\"IntervalSeconds\":0,\"MaxPlaySeconds\":0,\"SeparateSceneTiming\":true,\"SwitchScenesAfterSeconds\":1800,\"TransitionEnabled\":true,\"TransitionEffectIds\":[\"fade\"],\"TransitionDurationMs\":300}}" >/dev/null
waitfor $WAIT scene_ready "$S1"; sleep 1
post /playlist/state '{"settings":{"switchScenesAfterSeconds":4}}' >/dev/null; t_set=$(ms_now); sleep 1
post /playlist/state '{"settings":{"transitionDurationMs":350}}' >/dev/null
swr=none; waitfor 15000 sw_seen "$m0" "$A"
rel=$(( t_set - $(t0w) )); echo "     the playlist's own 4 s set ${rel} ms after s1 showed"
between "$(sw_field 1)" 3300 5000 && [ "$(sw_field 3)" = now ] && ok "the playlist's own scene timing (30 min → 4 s live via /playlist/state, the globals' 2 s ignored): advanced at +$(sw_field 1) ms" \
  || bad "playlist override scene timing: $swr (want align now at +3.3…5.0 s; the globals' 2 s would land ≤ +2.9 s)"
setting '.GlobalSeparateSceneTiming = false | .GlobalSwitchScenesAfterSeconds = 1800 | .GlobalIntervalSeconds = 0 | .GlobalMaxPlaySeconds = 0'; stop_now

echo "-- scene properties (project.json general.properties → the item's index → scene_props, live)"
# scene 1 gets WE-style user properties: `color` (the synthetic renderer's WE-encoded colour — red by default),
# a bool other properties depend on (`condition`), a slider, a combo, a text input, a label and a usershortcut
cat > "$S1/project.json" <<'EOF'
{"type":"scene","title":"900000001","file":"scene.json","preview":"preview.png","general":{"properties":{
 "color":{"order":0,"text":"ui_browse_properties_scheme_color","type":"color","value":"1 0 0"},
 "hdr":{"order":1,"text":"<hr><h4>Clock</h4>"},
 "clock":{"order":2,"text":"Show clock","type":"bool","value":true},
 "style":{"order":3,"text":"Style","type":"combo","value":"1","options":[{"label":"Digital","value":"1"},{"label":"Analog","value":"2"}],"condition":"clock.value"},
 "bars":{"order":4,"text":"Bars","type":"slider","value":32,"min":16,"max":64,"fraction":false,"condition":"clock.value && style.value == 2"},
 "name":{"order":5,"text":"Name","type":"textinput","value":"YOU"},
 "dock":{"order":6,"text":"#1","type":"usershortcut","value":""}}}}
EOF
sp_get() { curl -sf -m 5 "$U/library/scene-props?path=$S1"; }
sp_set() { curl -s -m 10 -o "$T/sp.json" -w '%{http_code}' -X POST -H 'Content-Type: application/json' -d "$1" "$U/library/scene-props"; }
sp_prev() { curl -s -m 10 -o /dev/null -w '%{http_code}' -X POST -H 'Content-Type: application/json' -d "$1" "$U/library/scene-props/preview"; }
idx_sp()  { jq -c '."900000001".sceneProps // null' "$IDX"; }
SPJ=$(sp_get)
echo "$SPJ" | jq -e '[.props[].name] == ["color","hdr","clock","style","bars","name","dock"]
  and (.props[0] | .type == "color" and .label == "Scheme color" and .value == "1 0 0" and .overridden == false and .editable)
  and (.props[1] | .type == "text" and .label == "Clock" and (.editable | not))
  and (.props[3] | .visible and (.options | length) == 2) and (.props[4] | .visible | not)
  and (.props[6] | (.editable | not) and .unsupported != null) and ([has("engine"), has("note"), has("live")] == [false, false, false])' >/dev/null \
  && ok "GET /library/scene-props: 7 properties in order, types/labels/defaults, condition visibility, usershortcut not editable, no engine / note / live" || bad "GET /library/scene-props → $(echo "$SPJ" | jq -c '{engine, note, live, props: [.props[] | {name, type, label, value, visible, editable}]}')"
post /apply "{\"path\":\"$S1\"}" >/dev/null
waitfor $WAIT scene_ready "$S1" || bad "/apply scene 1 → $(basename "$(cur path)")"
SID=$(srcIdForPath "$S1"); WP=$(wpid "$SID")
waitfor $WAIT px_is "$SID" "255 0 0" && [ "$(live_sp "$SID")" = "{}" ] && ok "at defaults: red, scene_props {}" || bad "defaults: pixel $(px "$SID"), scene_props $(live_sp "$SID")"
code=$(sp_set "{\"path\":\"$S1\",\"name\":\"color\",\"value\":\"0 1 0\"}")
[ "$code" = 200 ] && jq -e '.props[0] | .value == "0 1 0" and .overridden' "$T/sp.json" >/dev/null || bad "set color → HTTP $code $(head -c 300 "$T/sp.json")"
waitfor $WAIT px_is "$SID" "0 255 0" && [ "$(wpid "$SID")" = "$WP" ] \
  && ok "set color \"0 1 0\" → live: green on the same worker ($WP), scene_props $(live_sp "$SID")" || bad "set color: pixel $(px "$SID"), scene_props $(live_sp "$SID"), pid $WP → $(wpid "$SID")"
wprop_ok() { ctl probe '{"name":"workers"}' | jq -e --arg id "$1" --arg n "$2" '.workers[] | select(.id==$id) | .properties[$n].ok == true' >/dev/null; }
waitfor $WAIT wprop_ok "$SID" color && ok "…the worker took it (workers.properties.color.ok)" || bad "workers.properties: $(ctl probe '{"name":"workers"}' | jq -c --arg id "$SID" '.workers[] | select(.id==$id) | .properties')"
[ "$(idx_sp)" = '{"color":"0 1 0"}' ] && ok "persisted in the item's index: $(idx_sp)" || bad "index sceneProps $(idx_sp)"
code=$(sp_set "{\"path\":\"$S1\",\"name\":\"clock\",\"value\":false}")
[ "$code" = 200 ] && jq -e '(.props[] | select(.name=="style") | .visible | not) and (.props[] | select(.name=="clock") | .value == false)' "$T/sp.json" >/dev/null \
  && ok "clock false → its dependants hidden (condition)" || bad "clock false → HTTP $code $(jq -c '[.props[] | {name, value, visible}]' "$T/sp.json" 2>/dev/null)"
sp_is() { [ "$(live_sp "$1" | jq -c '{clock, color: (.color | map(round))}' 2>/dev/null)" = "$2" ]; }
waitfor $WAIT sp_is "$SID" '{"clock":false,"color":[0,1,0]}' \
  && ok "the source's scene_props carries both: $(live_sp "$SID")" || bad "scene_props $(live_sp "$SID")"
code=$(sp_set "{\"path\":\"$S1\",\"name\":\"bars\",\"value\":999}")
[ "$code" = 200 ] && jq -e '.props[] | select(.name=="bars") | .value == 64' "$T/sp.json" >/dev/null && ok "slider 999 → clamped to its max 64" || bad "bars 999 → HTTP $code"
c1=$(sp_set "{\"path\":\"$S1\",\"name\":\"style\",\"value\":\"9\"}"); c2=$(sp_set "{\"path\":\"$S1\",\"name\":\"dock\",\"value\":\"x\"}"); c3=$(sp_set "{\"path\":\"$S1\",\"name\":\"nope\",\"value\":1}")
[ "$c1$c2$c3" = 400400400 ] && ok "refused with 400: a combo value not among its options, a usershortcut, an unknown name" || bad "refusals: $c1 $c2 $c3"
before=$(idx_sp)
c=$(sp_prev "{\"path\":\"$S1\",\"name\":\"color\",\"value\":\"0 0 1\"}")
[ "$c" = 200 ] && waitfor $WAIT px_is "$SID" "0 0 255" && [ "$(idx_sp)" = "$before" ] && ok "preview color blue → live, nothing persisted" || bad "preview: HTTP $c, pixel $(px "$SID"), index $(idx_sp)"
sp_set "{\"path\":\"$S1\",\"name\":\"color\",\"value\":\"0 1 0\"}" >/dev/null   # the drag's persist (same value as saved)
waitfor $WAIT px_is "$SID" "0 255 0" && ok "the persist after a drag puts the saved value back (green)" || bad "after preview + persist: pixel $(px "$SID")"
# re-applied at every open: switch away and back (a new source), then a player restart
post /apply "{\"path\":\"$S2\"}" >/dev/null; waitfor $WAIT scene_ready "$S2" || bad "→ scene 2: $(basename "$(cur path)")"
post /apply "{\"path\":\"$S1\"}" >/dev/null; waitfor $WAIT scene_ready "$S1" || bad "→ scene 1 again: $(basename "$(cur path)")"
SID2=$(srcIdForPath "$S1")
[ "$SID2" != "$SID" ] && waitfor $WAIT px_is "$SID2" "0 255 0" && [ "$(live_sp "$SID2" | jq -c '{clock, color: (.color | map(round))}')" = '{"clock":false,"color":[0,1,0]}' ] \
  && ok "switched away and back → a new source ($SID → $SID2) opens with them: green, $(live_sp "$SID2")" || bad "after switch back: $SID → $SID2, pixel $(px "$SID2"), scene_props $(live_sp "$SID2")"
oldcp=$CP; kill -9 "$CP"
waitfor 8000 eval 'CP=$(comp_pid); [ -n "$CP" ] && [ "$CP" != "$oldcp" ]' || bad "no restarted compositor after kill -9 $oldcp"
waitfor $WAIT scene_ready "$S1" || bad "after the restart: cur $(basename "$(cur path)")"
SID3=$(srcIdForPath "$S1")
waitfor $WAIT px_is "$SID3" "0 255 0" && [ "$(live_sp "$SID3" | jq -c '.color | map(round)')" = '[0,1,0]' ] \
  && ok "player restart (compositor $oldcp → $CP) → the restored scene has them: green, $(live_sp "$SID3")" || bad "after restart: $SID3 pixel $(px "$SID3"), scene_props $(live_sp "$SID3")"
WP3=$(wpid "$SID3")
code=$(sp_set "{\"path\":\"$S1\",\"name\":\"color\",\"reset\":true}")
[ "$code" = 200 ] && jq -e '.props[0] | .value == "1 0 0" and (.overridden | not)' "$T/sp.json" >/dev/null && [ "$(idx_sp | jq -c 'has("color")')" = false ] \
  && waitfor $WAIT px_is "$SID3" "255 0 0" && [ "$(wpid "$SID3")" = "$WP3" ] \
  && ok "reset color → its default live (red, the default sent: $(live_sp "$SID3" | jq -c .color)), dropped from the index, same worker" || bad "reset color: HTTP $code, pixel $(px "$SID3"), index $(idx_sp), scene_props $(live_sp "$SID3")"
code=$(sp_set "{\"path\":\"$S1\",\"reset\":true}")
[ "$code" = 200 ] && [ "$(idx_sp)" = null ] && waitfor $WAIT eval '[ "$(live_sp "$SID3" | jq -c .clock)" = true ]' \
  && ok "reset all → no sceneProps in the index, clock back to true live" || bad "reset all: HTTP $code, index $(idx_sp), scene_props $(live_sp "$SID3")"
stop_now

# a scene that keeps crashing (3 restarts in 60 s → broken) while it plays in a timed playlist
ws_listen "$T/ws-scene.log"
waitfor $WAIT eval 'grep -q " 101 " "$T/ws-scene.log"' || bad "WebSocket: $(head -c 300 "$T/ws-scene.log")"
ns=$(nsch)
post /playlist/play "{\"paths\":[\"$S3\",\"$S1\"],\"settings\":{\"Order\":0}}" >/dev/null
broken_ev() { ctl logs '{"kind_prefix":"source.broken","limit":1000}' | jq -c --arg p "$S3" '[.events[] | select(.path==$p)][-1] // empty'; }
waitfor 30000 eval 'bev=$(broken_ev); [ -n "$bev" ]' && ok "the crashing scene broke: $(echo "$bev" | jq -c '{scene_id, restarts, signal}')" || bad "no source.broken for the crashing scene"
t_b=0; [ -n "${bev:-}" ] && t_b=$(printf '%s' "$bev" | jq -r "$EV_MS")
waitfor $WAIT eval 'grep -q "scene-crashed" "$T/ws-scene.log" && grep "scene-crashed" "$T/ws-scene.log" | grep -qF "900000003"' && ok "WS scene-crashed for it" || bad "no WS scene-crashed: $(grep -c . "$T/ws-scene.log") lines"
waitfor $WAIT eval 'jq -e ".\"900000003\".crashed == true" "$IDX" >/dev/null' && ok "its index entry: crashed true" || bad "index: $(jq -c '."900000003"' "$IDX" 2>/dev/null)"
adv_ms() { ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq -r --arg p "$S1" --argjson n "$ns" --argjson t "$t_b" "[.events[\$n:][] | select(.path==\$p) | $EV_MS - \$t | select(. >= -50)][0] // empty"; }
waitfor $WAIT eval 'am=$(adv_ms); [ -n "$am" ]'
[ -n "${am:-}" ] && python3 -c "import sys; sys.exit(0 if float('$am') <= 2000 else 1)" && ok "the rotation advanced to the next item $(printf %.0f "$am") ms after the break" || bad "advance after the break: ${am:-none} ms (cur $(basename "$(cur path)"))"
waitfor $WAIT scene_ready "$S1" || bad "after the break: cur $(basename "$(cur path)")"
ns=$(nsch); hit=0
for _ in 1 2 3; do post /next '{}' >/dev/null; waitfor $WAIT settled; [ "$(cur path)" = "$S3" ] && hit=1; done
[ -n "${bev:-}" ] && [ "$(corr_to "$S3" "$ns" now)" = "" ] && [ $hit = 0 ] && ok "/next ×3 skips the crashed scene" || bad "/next landed on the crashed scene"
post /library/whitelist "{\"path\":\"$S3\",\"value\":true}" >/dev/null
ns=$(nsch); post /next '{}' >/dev/null
waitfor $WAIT eval '[ -n "$(corr_to "$S3" "$ns" now)" ]' && ok "whitelisted → /next plays it again" || bad "whitelisted crashed scene still skipped (cur $(basename "$(cur path)"))"
post /library/whitelist "{\"path\":\"$S3\",\"value\":false}" >/dev/null
stop_now
kill "$WSP" 2>/dev/null; WSP=""

# a scene folder that's gone (deleted, Steam still downloading): refused before the player hears of it, no crash mark
mv "$S4" "$T/removed-s4"
ns=$(nsch); c4=$(curl -s -m 10 -o "$T/gone.json" -w '%{http_code}' -X POST -H 'Content-Type: application/json' -d "{\"path\":\"$S4\"}" "$U/apply"); sleep 1
[ "$c4" = 500 ] && jq -e '.error | contains("isn\u0027t there")' "$T/gone.json" >/dev/null && [ "$(nsch)" = "$ns" ] \
  && ok "a missing scene folder → /apply refused, no switch sent: $(jq -r .error "$T/gone.json")" || bad "missing folder: $c4 $(head -c 200 "$T/gone.json"), switches $ns → $(nsch)"
jq -e '."900000004".crashed // false | not' "$IDX" >/dev/null && [ -z "$(ctl logs '{"kind_prefix":"source.broken","limit":1000}' | jq -r --arg p "$S4" '.events[] | select(.path==$p) | .id')" ] \
  && ok "…not marked crashed (no source.broken)" || bad "a missing folder was marked crashed: $(jq -c '."900000004"' "$IDX")"
stop_now

# a scene worker that can't load the scene renderer (its RUNPATH names a core dir that's gone, as after a Nix garbage
# collection took the dev build's core): the switch fails, the UI is told why, and the scene is NOT marked crashed
BW=$T/broken-install/liascape-scene-worker; mkdir -p "${BW%/*}"
python3 - "$LIASCAPE_SCENE_WORKER_BIN" "$BW" <<'PY'
import os, re, subprocess, sys
src, dst = sys.argv[1:3]
b = open(src, "rb").read()
# the RUNPATH entry holding the core, its second byte changed (same length: /nix/store/… → /_ix/store/…, a dir that
# isn't); an $ORIGIN one needs nothing (the copy has no core beside it)
m = re.search(r"\((?:RUN|R)PATH\).*\[(.*)\]", subprocess.run(["readelf", "-d", src], capture_output=True, text=True).stdout)
for e in (m.group(1).split(":") if m else []):
    if e.startswith("/") and os.path.exists(os.path.join(e, "liblinux-wallpaperengine-core.so.0")):
        b = b.replace(e.encode(), (e[0] + ("_" if e[1] != "_" else "-") + e[2:]).encode())
open(dst, "wb").write(b); os.chmod(dst, 0o755)
PY
"$BW" --features >/dev/null 2>&1; bwc=$?
[ $bwc = 127 ] && ok "a worker copy the loader can't start (exit 127)" || bad "the broken worker copy exited $bwc, not 127 — the section below proves nothing"
# the player looks for the renderer again every 500 ms while it is missing (worker::renderer's probe)
RM_ENV=("LIASCAPE_SCENE_WORKER_BIN=$BW" LIASCAPE_SCENE_RENDERER_RECHECK_MS=500)
restart_player 7m "${RM_ENV[@]}"
ws_listen "$T/ws-unplayable.log"
waitfor $WAIT eval 'grep -q " 101 " "$T/ws-unplayable.log"' || bad "WebSocket: $(head -c 300 "$T/ws-unplayable.log")"
ns=$(nsch); post /apply "{\"path\":\"$S2\"}" >/dev/null
s2_failed() { sc=$(corr_to "$S2" "$ns" now); [ -n "$sc" ] && [ "$(corr_has "$sc" failed)" -ge 1 ]; }
waitfor $WAIT s2_failed && ok "a scene whose worker can't load the renderer → transition.failed ($sc)" || bad "renderer missing: corr ${sc:-none}, cur $(basename "$(cur path)")"
blocked_ws() { grep "scenes-blocked" "$T/ws-unplayable.log" | tail -1 | grep -q "scene renderer is missing"; }
waitfor $WAIT blocked_ws && ok "WS scenes-blocked says why: $(grep "scenes-blocked" "$T/ws-unplayable.log" | tail -1 | grep -o '"reason":"[^"]*"')" \
  || bad "no WS scenes-blocked naming the missing renderer: $(grep -c . "$T/ws-unplayable.log") lines"
# the latch every card greys with (/current, read at a page's load) and the gates (no scene playable)
cur_blocked() { curl -sf -m 5 "$U/current" | jq -r '.scenesBlocked // empty'; }
[ "$(cur_blocked)" = "The scene renderer is missing — rebuild or reinstall Liascape" ] && ok "/current.scenesBlocked: the reason" || bad "/current.scenesBlocked: $(cur_blocked)"
curl -sf -m 5 "$U/player-engine" | jq -e '.scenes.available == false' >/dev/null && ok "/player-engine.scenes: unavailable while it's missing" || bad "/player-engine.scenes: $(pe_scenes)"
# the backend's own scene-check runs in ITS environment (here a worker that loads) and never overrides the running
# player's word: past its 30 s cache, /player-engine runs it afresh; the latch stays, no WS scenes-blocked null
sleep 31
curl -sf -m 10 "$U/player-engine" >/dev/null; sleep 1
[ "$(cur_blocked)" = "The scene renderer is missing — rebuild or reinstall Liascape" ] && ! grep "scenes-blocked" "$T/ws-unplayable.log" | grep -q '"reason":null' \
  && ok "…a fresh scene-check of the backend's own (its worker loads) leaves the player's word latched" \
  || bad "the backend's scene-check flipped the latch: /current.scenesBlocked $(cur_blocked), WS $(grep "scenes-blocked" "$T/ws-unplayable.log" | tail -2 | tr '\n' ' ')"
sleep 1   # a crash mark would come from source.broken off the event thread: give one the time to land
jq -e '."900000002".crashed // false | not' "$IDX" >/dev/null && [ -z "$(ctl logs '{"kind_prefix":"source.broken","limit":1000}' | jq -r --arg p "$S2" '.events[] | select(.path==$p) | .id')" ] \
  && ! grep -q "scene-crashed" "$T/ws-unplayable.log" \
  && ok "…not marked crashed (no source.broken, no WS scene-crashed)" || bad "a missing renderer marked the scene crashed: $(jq -c '."900000002"' "$IDX")"
kill "$WSP" 2>/dev/null; WSP=""
stop_now
# the backend away when it happens (the player's own restore at login, a rotation with the app closed): a fresh player,
# no backend, a scene → the outbox fact; the next backend latches it from the player's word at once
backend_down
restart_player 7o "${RM_ENV[@]}"
ctl transition "{\"outputs\":\"out:*\",\"to\":{\"kind\":\"scene\",\"path\":\"$S2\"}}" >/dev/null
rm_fact() { ctl outbox.read '{"limit":2000}' 2>/dev/null | jq -e '[.events[]? | select(.kind == "scene.renderer_missing")] | length > 0' >/dev/null; }
waitfor $WAIT rm_fact && ok "backend away: scene.renderer_missing kept in the player's outbox" || bad "backend away: no scene.renderer_missing in the outbox: $(ctl outbox.read '{"limit":50}' | head -c 300)"
# appending to backend.log: the sections below read the backend's log there
"$DOTNET" "$DLL" serve >> "$T/backend.log" 2>&1 & BP=$!
waitfor 60000 port_moved 0 || bad "the new backend never wrote its port"
U=http://127.0.0.1:$(cat "$XDG_CONFIG_HOME/liascape/serve.port"); waitfor 30000 healthy || bad "the new backend never answered /health"
ws_listen "$T/ws-renderer2.log"
waitfor $WAIT eval 'grep -q " 101 " "$T/ws-renderer2.log"' || bad "WebSocket: $(head -c 300 "$T/ws-renderer2.log")"
waitfor $WAIT eval '[ -n "$(cur_blocked)" ]' && ok "a backend that missed the live event latches it: /current.scenesBlocked $(cur_blocked)" || bad "the new backend's /current.scenesBlocked: $(curl -sf -m 5 "$U/current")"
rm_acked() { ! rm_fact; }
waitfor $WAIT rm_acked && ok "…and acked the drained fact" || bad "scene.renderer_missing still in the outbox after the drain"
# the core comes back (the devShell realised it again — no rebuild, no restart): the probe's worker starts, the latch clears
cp "$LIASCAPE_SCENE_WORKER_BIN" "$BW.new" && mv -f "$BW.new" "$BW"
cleared_ws() { grep "scenes-blocked" "$T/ws-renderer2.log" | tail -1 | grep -q '"reason":null'; }
waitfor 15000 eval '[ -z "$(cur_blocked)" ]' && waitfor $WAIT cleared_ws \
  && ok "a worker loads it again (the player's probe): /current.scenesBlocked null, WS scenes-blocked {reason: null}" \
  || bad "after the repair: /current $(curl -sf -m 5 "$U/current" | jq -c '{scenesBlocked}'), WS $(grep "scenes-blocked" "$T/ws-renderer2.log" | tail -1)"
ns=$(nsch); post /apply "{\"path\":\"$S2\"}" >/dev/null
waitfor $WAIT scene_ready "$S2" && ok "…and the scene plays again" || bad "after the repair: cur $(basename "$(cur path)") ready $(cur ready)"
kill "$WSP" 2>/dev/null; WSP=""
stop_now
restart_player 7n

lib_steps_no_scene() {   # $1 = label: /apply a video, then 8 × /next through a library of videos + scenes
  local hit=0 i
  post /apply "{\"path\":\"$SV1\"}" >/dev/null; waitfor $WAIT shows "$SV1" || bad "$1: /apply sv1 → $(basename "$(cur path)")"
  for i in $(seq 1 8); do post /next '{}' >/dev/null; waitfor $WAIT settled; [ "$(cur kind)" = scene ] && hit=1; done
  [ $hit = 0 ] && ok "$1: 8 × /next never landed on a scene" || bad "$1: /next landed on a scene ($(basename "$(cur path)"))"
  stop_now
}
setting '.AllowScenes = false'
lib_steps_no_scene "AllowScenes=false"
setting '.AllowScenes = true'

echo "== Phase 2 Task 8: scene GPU budget + VRAM settings (live, re-applied onto a fresh player; a fake VRAM probe)"
# The player measures VRAM through LIASCAPE_PLAYER_VRAM_PROBE=fake:<file> (read at every sample: {total_mib, free_mib,
# procs: {"<pid>": MiB}}) with short holds (interval 200, enter 600, resume 2000, settle 300, scene hold 600, switch 3000 ms) —
# deterministic, never this machine's GPU. 6000 of 8192 MiB free: the low-VRAM rule never engages here.
VR=$T/vram.json
vram_fake() { printf '{"total_mib":8192,"free_mib":6000,"procs":{%s}}' "$1" > "$VR.tmp" && mv "$VR.tmp" "$VR"; }
vram_fake ""
VRAM_ENV=(LIASCAPE_PLAYER_VRAM_PROBE=fake:$VR LIASCAPE_PLAYER_VRAM_TIMING=200,600,2000,300,600,3000)
restart_player 8 "${VRAM_ENV[@]}"
pget() { ctl get "{\"path\":\"player.$1\"}" | jq -r '.value | if type == "number" then (. * 1000 | round / 1000) else . end'; }   # 0.0 → 0
p_is() { [ "$(pget "$1")" = "$2" ]; }
p_near() { near "$(pget "$1")" "$2" 0.001; }
gpu_props() { echo "throttle $(pget scene_throttle), limit $(pget scene_vram_limit_mib), shows $(pget scene_vram_stop_shows), low $(pget vram_low_mode), spare $(pget scene_spare)"; }
# (the player's own scene_spare default is false: the backend's re-assert turns it on)
waitfor 15000 eval '[ "$(gpu_props)" = "throttle true, limit 0, shows last_frame, low stop, spare true" ]' && ok "a fresh player: the defaults ($(gpu_props))" || bad "a fresh player: $(gpu_props)"
post /apply "{\"path\":\"$S1\"}" >/dev/null
waitfor 5000 scene_ready "$S1" || bad "/apply s1 on the fake-VRAM player → $(basename "$(cur path)") ready $(cur ready)"
SID=$(srcIdForPath "$S1"); WP=$(wpid "$SID")
setting '.AutoThrottleScenes = false'
waitfor $WAIT p_is scene_throttle false && [ "$(wpid "$SID")" = "$WP" ] && ok "AutoThrottleScenes off → player.scene_throttle false live, same worker $WP" || bad "AutoThrottleScenes off → $(gpu_props), pid $WP → $(wpid "$SID")"
setting '.AutoThrottleScenes = true'
waitfor $WAIT p_is scene_throttle true && ok "AutoThrottleScenes on → true" || bad "AutoThrottleScenes on → $(gpu_props)"
# the spare scene worker (SceneSpareWorker, on by default while AllowScenes): one waits beside the playing scene; off
# reaps it live and the playing scene keeps its worker; on brings one back (docs/player/modules/scene-worker.md § The spare worker)
spare_of() { ctl probe '{"name":"workers"}' | jq -c '.spare | {state, why, pid, hello}'; }
spare_is() { [ "$(ctl probe '{"name":"workers"}' | jq -r '.spare | "\(.state) \(.why)"')" = "$1" ]; }
waitfor $WAIT p_is scene_spare true && waitfor 10000 spare_is "spare " && ok "SceneSpareWorker (default) → player.scene_spare true, a spare waits: $(spare_of)" || bad "SceneSpareWorker default → scene_spare $(pget scene_spare), spare $(spare_of)"
SPP=$(ctl probe '{"name":"workers"}' | jq -r '.spare.pid // empty')
setting '.SceneSpareWorker = false'
waitfor $WAIT p_is scene_spare false && waitfor 3000 spare_is "none off" && waitfor 3000 eval '! [ -d /proc/${SPP:-0} ] || grep -q ") Z" /proc/${SPP:-0}/stat' && [ "$(wpid "$SID")" = "$WP" ] \
  && ok "SceneSpareWorker off → player.scene_spare false live, the spare ($SPP) reaped, the scene on its worker $WP" || bad "SceneSpareWorker off → scene_spare $(pget scene_spare), spare $(spare_of), scene worker $WP → $(wpid "$SID")"
setting '.SceneSpareWorker = true'
waitfor $WAIT p_is scene_spare true && waitfor 10000 spare_is "spare " && ok "SceneSpareWorker on → a spare again" || bad "SceneSpareWorker on → scene_spare $(pget scene_spare), spare $(spare_of)"
setting '.LimitVramPerScene = true | .SceneVramLimitMib = 1536'
waitfor $WAIT p_near scene_vram_limit_mib 1536 && [ "$(wpid "$SID")" = "$WP" ] && ok "the VRAM limit on at 1536 MiB → player.scene_vram_limit_mib 1536 live, same worker" || bad "VRAM limit on → $(gpu_props)"
setting '.SceneVramLimitMib = 2048'
waitfor $WAIT p_near scene_vram_limit_mib 2048 && ok "…2048 MiB → 2048" || bad "VRAM limit 2048 → $(gpu_props)"
setting '.LimitVramPerScene = false'
waitfor $WAIT p_near scene_vram_limit_mib 0 && [ "$(curl -sf -m 5 "$U/settings" | jq -r '.sceneVramLimitMib')" = 2048 ] && ok "the limit off → 0 (off), the MiB value kept for the toggle" || bad "VRAM limit off → $(gpu_props), saved MiB $(curl -sf -m 5 "$U/settings" | jq -r '.sceneVramLimitMib')"
for m in nothing last_frame; do
  setting ".SceneVramStopShows = \"$m\""
  waitfor $WAIT p_is scene_vram_stop_shows "$m" && [ "$(wpid "$SID")" = "$WP" ] && ok "SceneVramStopShows $m → player.scene_vram_stop_shows $m live, same worker" || bad "SceneVramStopShows $m → $(gpu_props)"
done
for m in pause off switch stop; do
  setting ".VramLowMode = \"$m\""
  waitfor $WAIT p_is vram_low_mode "$m" && ok "VramLowMode $m → player.vram_low_mode $m live" || bad "VramLowMode $m → $(gpu_props)"
done
[ "$(pget paused)" = false ] && ok "none of it touched player.paused" || bad "player.paused $(pget paused) after the GPU settings"
# a fresh player process (not restored: the defaults) gets the backend's values back (the settings re-apply)
setting '.AutoThrottleScenes = false | .LimitVramPerScene = true | .SceneVramLimitMib = 1536 | .SceneVramStopShows = "nothing" | .VramLowMode = "pause" | .SceneSpareWorker = false'
waitfor $WAIT eval '[ "$(gpu_props)" = "throttle false, limit 1536, shows nothing, low pause, spare false" ]' || bad "set before the restart: $(gpu_props)"
stop_now
restart_player 8b "${VRAM_ENV[@]}"
waitfor 15000 eval '[ "$(gpu_props)" = "throttle false, limit 1536, shows nothing, low pause, spare false" ]' && ok "a fresh player gets them re-applied: $(gpu_props)" || bad "after a player restart: $(gpu_props) (want throttle false, limit 1536, shows nothing, low pause, spare false)"
setting '.AutoThrottleScenes = true | .SceneVramStopShows = "last_frame" | .VramLowMode = "stop" | .SceneSpareWorker = true'

# a scene over the limit in a timed playlist: stopped by the player (never a crash) → the rotation advances at once,
# the UI is told why (WS scene-vram-stopped), the item is NOT marked crashed and stays playable
ws_listen "$T/ws-vram.log"
waitfor $WAIT eval 'grep -q " 101 " "$T/ws-vram.log"' || bad "WebSocket: $(head -c 300 "$T/ws-vram.log")"
ns=$(nsch)
post /playlist/play "{\"paths\":[\"$S1\",\"$S2\"],\"settings\":{\"Order\":0}}" >/dev/null
waitfor $WAIT scene_ready "$S1" || bad "play [s1, s2] → cur $(basename "$(cur path)")"
WP=$(wpid "$(srcIdForPath "$S1")")
vram_fake "\"$WP\":2000"
vram_ev() { ctl logs '{"kind_prefix":"scene.vram_exceeded","limit":1000}' | jq -c --arg p "$S1" --argjson n "${1:-0}" '[.events[$n:][] | select(.path==$p)][-1] // empty'; }
waitfor 10000 eval 'vev=$(vram_ev); [ -n "$vev" ]' && ok "scene 1 over the limit (2000 > 1536 MiB) → scene.vram_exceeded $(echo "$vev" | jq -c '{used_mib, limit_mib}')" || bad "no scene.vram_exceeded for scene 1 (worker $WP)"
t_v=0; [ -n "${vev:-}" ] && t_v=$(printf '%s' "$vev" | jq -r "$EV_MS")
adv2_ms() { ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq -r --arg p "$S2" --argjson n "$ns" --argjson t "$t_v" "[.events[\$n:][] | select(.path==\$p) | $EV_MS - \$t | select(. >= -50)][0] // empty"; }
waitfor $WAIT eval 'am=$(adv2_ms); [ -n "$am" ]'
[ -n "${am:-}" ] && python3 -c "import sys; sys.exit(0 if float('$am') <= 2000 else 1)" && ok "the rotation advanced to scene 2 $(printf %.0f "$am") ms after the stop" || bad "advance after the VRAM stop: ${am:-none} ms (cur $(basename "$(cur path)"))"
waitfor $WAIT scene_ready "$S2" || bad "after the VRAM stop: cur $(basename "$(cur path)")"
waitfor $WAIT eval 'grep "scene-vram-stopped" "$T/ws-vram.log" | jq -r "select(.payload.path | endswith(\"900000001\")) | .payload.message" | grep -q "used 2000 MiB of video memory, over the 1536 MiB cap"' && ok "WS scene-vram-stopped: $(grep -m1 scene-vram-stopped "$T/ws-vram.log" | jq -r .payload.message)" || bad "no WS scene-vram-stopped: $(grep -c . "$T/ws-vram.log") lines"
jq -e '."900000001".crashed // false | not' "$IDX" >/dev/null && [ -z "$(ctl logs '{"kind_prefix":"source.broken","limit":1000}' | jq -r --arg p "$S1" '.events[] | select(.path==$p) | .id')" ] \
  && ok "…never marked crashed (no source.broken, index crashed false)" || bad "a VRAM stop marked the scene crashed: $(jq -c '."900000001"' "$IDX")"
vram_fake ""
ns=$(nsch); post /next '{}' >/dev/null
waitfor $WAIT eval '[ -n "$(corr_to "$S1" "$ns" now)" ]' && waitfor $WAIT scene_ready "$S1" && ok "/next plays the stopped scene again (not skipped)" || bad "/next after a VRAM stop: cur $(basename "$(cur path)")"
stop_now
# a single wallpaper over the limit keeps what the player shows (its last frame) — no switch, no crash mark
n0=$(ctl logs '{"kind_prefix":"scene.vram_exceeded","limit":1000}' | jq '.events|length')
post /apply "{\"path\":\"$S1\"}" >/dev/null
waitfor $WAIT scene_ready "$S1" || bad "/apply s1 → $(basename "$(cur path)")"
WP=$(wpid "$(srcIdForPath "$S1")"); ns=$(nsch)
vram_fake "\"$WP\":2000"
waitfor 10000 eval '[ -n "$(vram_ev "$n0")" ]' || bad "no scene.vram_exceeded for the single scene"
sleep 2   # the window is the check: nothing may switch after the stop
[ "$(nsch)" = "$ns" ] && [ "$(cur path)" = "$S1" ] && jq -e '."900000001".crashed // false | not' "$IDX" >/dev/null \
  && ok "a single scene over the limit: stays on screen (its last frame), no switch, not marked crashed" || bad "single scene VRAM stop: switches $ns → $(nsch), cur $(basename "$(cur path)"), index $(jq -c '."900000001"' "$IDX")"
# "Stopped scene shows": Nothing turns the stopped scene's screen black, Last frame brings the frame back — live, still no switch
px_not_black() { local v; v=$(px "$1"); [ -n "$v" ] && [ "$v" != "0 0 0" ]; }
was=$(px out:VIRTUAL-1)
setting '.SceneVramStopShows = "nothing"'
waitfor $WAIT px_is out:VIRTUAL-1 "0 0 0" && ok "SceneVramStopShows nothing → the stopped scene's screen goes black (was $was)" || bad "SceneVramStopShows nothing → out:VIRTUAL-1 $(px out:VIRTUAL-1), want 0 0 0 (was $was)"
setting '.SceneVramStopShows = "last_frame"'
waitfor $WAIT px_not_black out:VIRTUAL-1 && [ "$(nsch)" = "$ns" ] && [ "$(cur path)" = "$S1" ] && ok "…last_frame → its last frame back ($(px out:VIRTUAL-1)), no switch" || bad "SceneVramStopShows last_frame → out:VIRTUAL-1 $(px out:VIRTUAL-1), switches $ns → $(nsch)"
vram_fake ""
stop_now
# § the low-VRAM hold is visible: video memory low (300 of 8192 MiB free) with the scene's worker at 3600 MiB → the player
# holds the wallpaper and the UI learns what it waits for (WS `vram-hold {message}`, `/current.vramHold`: the resume bar
# 768 + the scene's 3600 reserved, once the stop freed it); free again → the hold lets go and both say so (null)
setting '.LimitVramPerScene = false'
post /apply "{\"path\":\"$S1\"}" >/dev/null
waitfor $WAIT scene_ready "$S1" || bad "/apply s1 (the low-VRAM hold) → $(basename "$(cur path)")"
WP=$(wpid "$(srcIdForPath "$S1")")
vram_at() { printf '{"total_mib":8192,"free_mib":%s,"procs":{%s}}' "$1" "$2" > "$VR.tmp" && mv "$VR.tmp" "$VR"; }
vhold() { curl -sf -m 5 "$U/current" | jq -r '.vramHold // empty'; }
# released: an answer that says so (`vramHold: null`), never a failed or empty one
vhold_null() { curl -sf -m 5 "$U/current" | jq -e 'type == "object" and has("vramHold") and .vramHold == null' >/dev/null; }
HOLD="Paused: low video memory — 3940 MB free, needs 4368 MB"
vram_at 300 "\"$WP\":3600"
waitfor 8000 eval '[ -n "$(vhold)" ]' || bad "no /current.vramHold under low VRAM (worker $WP): $(ctl logs '{"kind_prefix":"vram.","limit":20}' | jq -c '[.events[].event]')"
vram_at 3940 ""
waitfor 8000 eval '[ "$(vhold)" = "$HOLD" ]' && ok "the low-VRAM hold → /current.vramHold \"$HOLD\"" || bad "/current.vramHold \"$(vhold)\", want \"$HOLD\""
waitfor $WAIT eval 'grep "\"vram-hold\"" "$T/ws-vram.log" | jq -r ".payload.message // empty" | grep -qF "$HOLD"' \
  && ok "…WS vram-hold says the same" || bad "no WS vram-hold \"$HOLD\": $(grep "vram-hold" "$T/ws-vram.log" | tail -3)"
vram_fake ""
waitfor 10000 vhold_null && waitfor $WAIT eval 'grep "\"vram-hold\"" "$T/ws-vram.log" | tail -1 | jq -e ".payload.message == null" >/dev/null' \
  && waitfor $WAIT scene_ready "$S1" && ok "…free again → the hold lets go (/current.vramHold and WS vram-hold null), the scene plays on" \
  || bad "after the low VRAM: /current.vramHold \"$(vhold)\", last WS $(grep "vram-hold" "$T/ws-vram.log" | tail -1), s1 ready $(cur ready)"
# `switch` mode with a single wallpaper: held as `stop`, then (the 3 s switch_after) nothing to switch to → the line says
# the still stays (`vram.switched {stand_in: still}`), with what it waits for; free again → null
setting '.VramLowMode = "switch"'
waitfor $WAIT p_is vram_low_mode switch || bad "VramLowMode switch → $(pget vram_low_mode)"
WP=$(wpid "$(srcIdForPath "$S1")")
STILL="Showing a still: low video memory — 3940 MB free, needs 4368 MB"
vram_at 300 "\"$WP\":3600"
waitfor 8000 eval '[ -n "$(vhold)" ]' || bad "switch mode: no /current.vramHold under low VRAM (worker $WP)"
vram_at 3940 ""
waitfor 10000 eval '[ "$(vhold)" = "$STILL" ]' && ok "switch mode, a single wallpaper → /current.vramHold \"$STILL\"" || bad "switch mode: /current.vramHold \"$(vhold)\", want \"$STILL\""
vram_fake ""
waitfor 10000 vhold_null && ok "…free again → null" || bad "switch mode after the low VRAM: /current.vramHold \"$(vhold)\""
setting '.VramLowMode = "stop"'
stop_now
kill "$WSP" 2>/dev/null; WSP=""

echo "== Phase 2: scene loudness learned on first play (scene.loudness → the index → gain.normalize, live)"
# A player whose learning window is 3 s of audible play (LIASCAPE_PLAYER_LOUDNESS_WINDOW_S; 60 in production, a partial
# from a third of it). S5: a stereo 1 kHz tone at −20 dBFS peak = −20 LUFS; S6: no sound; S7: −26 dBFS.
restart_player 8c LIASCAPE_PLAYER_LOUDNESS_WINDOW_S=3
S5=$LIB/workshop/900000005; S6=$LIB/workshop/900000006; S7=$LIB/workshop/900000007
mk_scene "$S5" '{"pattern":"solid","rgb":[255,255,0],"native":[640,360],"has_audio":true,"tone_hz":1000,"tone_dbfs":-20}'
mk_scene "$S6" '{"pattern":"solid","rgb":[0,255,255],"native":[640,360]}'
mk_scene "$S7" '{"pattern":"solid","rgb":[255,0,255],"native":[640,360],"has_audio":true,"tone_hz":1000,"tone_dbfs":-26}'
# a scene's live measurement is kept per audio configuration (sceneLoudness[<fingerprint>].live; these synthetic
# scenes have no estimable sound objects, so no fingerprint: the configuration "")
LIVE='(.sceneLoudness[.sceneLoudnessFp // ""].live // {})'
idx_loud() { jq -c --arg k "$1" ".[\$k] | {i: .loudnessI, tp: .loudnessTP, s: $LIVE.seconds, partial: $LIVE.partial}" "$IDX" 2>/dev/null; }
loud_i() { jq -r --arg k "$1" '.[$k].loudnessI // empty' "$IDX" 2>/dev/null; }
wloud() { ctl probe '{"name":"workers"}' | jq -r --arg id "$1" ".workers[] | select(.id==\$id) | .loudness.$2"; }
setting '.NormalizeAudio = true | .NormalizeTargetLufs = -14 | .Volume = 100 | .NoAudio = false'
t5_0=$(ms_now)   # play 1 starts (its audible seconds can't exceed the time since)
post /apply "{\"path\":\"$S5\"}" >/dev/null
waitfor 5000 scene_ready "$S5" || bad "/apply s5 → $(basename "$(cur path)") ready $(cur ready)"
SID5=$(srcIdForPath "$S5"); WP5=$(wpid "$SID5")
near "$(cur gain.normalize)" 0 0.001 && ok "an unlearned scene plays at gain.normalize 0" || bad "unlearned scene: gain.normalize $(cur gain.normalize)"
t_l=$(ms_now)
waitfor 15000 eval '[ -n "$(loud_i 900000005)" ]' && ok "learned after $(( $(ms_now) - t_l )) ms of play: index $(idx_loud 900000005)" || bad "no loudness in the index: $(idx_loud 900000005)"
near "$(loud_i 900000005)" -20 1 && jq -e "(.\"900000005\" | $LIVE) | .seconds >= 3 and (.partial // false | not)" "$IDX" >/dev/null \
  && ok "…−20 LUFS ± 1 over ≥ 3 audible s, complete" || bad "stored $(idx_loud 900000005), want ≈ −20 LUFS, complete"
waitfor $WAIT cur_near gain.normalize 6 0.1 && [ "$(wpid "$SID5")" = "$WP5" ] && [ "$(srcIdForPath "$S5")" = "$SID5" ] \
  && ok "gain.normalize moved live to $(cur gain.normalize) dB (−14 − (−20)) — same source $SID5, same worker $WP5" || bad "normalize live: $(cur gain.normalize), src $SID5 → $(srcIdForPath "$S5"), worker $WP5 → $(wpid "$SID5")"
ramp=$(ctl logs '{"kind_prefix":"anim.start","limit":10000}' | jq -c --arg p "$SID5.gain.normalize" '[.events[] | select(.path==$p)][-1] | {to, duration_ms}')
echo "$ramp" | jq -e '.duration_ms >= 300' >/dev/null && ok "…as a ramp ($ramp), never a step" || bad "normalize not ramped: $ramp"
grep -q "scene 900000005 loudness .* its window is measured: this play's normalization is set now, once" "$XDG_CACHE_HOME/liascape/liascape-player-adapter.log" \
  && ok "…the window landing (adapter log: set now, once)" || bad "adapter log has no window-landing line for s5"
waitfor $WAIT eval 'near "$(waudio "$SID5" gain_db)" 6 0.1' && ok "…reaches the worker's stream (effective $(waudio "$SID5" gain_db) dB)" || bad "worker gain_db $(waudio "$SID5" gain_db)"
setting '.NormalizeTargetLufs = -23'
waitfor $WAIT cur_near gain.normalize -3 0.1 && ok "target −23 → gain.normalize $(cur gain.normalize) live" || bad "target −23 → $(cur gain.normalize)"
setting '.NormalizeAudio = false'
waitfor $WAIT cur_near gain.normalize 0 0.1 && ok "normalization off → gain.normalize $(cur gain.normalize) live" || bad "normalization off → $(cur gain.normalize)"
setting '.NormalizeAudio = true | .NormalizeTargetLufs = -14'
waitfor $WAIT cur_near gain.normalize 6 0.1 || bad "normalization back on → $(cur gain.normalize)"
post /library/volume "{\"path\":\"$S5\",\"intValue\":50}" >/dev/null
waitfor $WAIT cur_near gain.user -18.0618 && cur_near gain.normalize 6 0.1 && ok "a per-item volume (50) stacks on it: gain.user $(cur gain.user), gain.normalize $(cur gain.normalize)" || bad "override: gain.user $(cur gain.user), normalize $(cur gain.normalize)"
post /library/volume "{\"path\":\"$S5\",\"intValue\":100}" >/dev/null
[ "$(wpid "$SID5")" = "$WP5" ] || bad "the worker changed while normalizing: $WP5 → $(wpid "$SID5")"
# reopened: the new source opens at its normalization (create props), and a later play's measurement never replaces it
I5=$(loud_i 900000005)
t5_stop=$(ms_now)
stop_now
post /apply "{\"path\":\"$S5\"}" >/dev/null
t5_re=$(ms_now)
waitfor 5000 scene_ready "$S5" || bad "re-apply s5 → $(basename "$(cur path)")"
SID5b=$(srcIdForPath "$S5")
W5=$(python3 -c "print(round(-14 - float('$I5'), 3))")
G5b=$(ctl get "{\"path\":\"$SID5b.gain.normalize\"}" | jq -r .value)
A5b=$(ctl logs '{"kind_prefix":"anim.start","limit":10000}' | jq --arg p "$SID5b.gain.normalize" '[.events[] | select(.path==$p)] | length')
[ "$SID5b" != "$SID5" ] && near "$G5b" "$W5" 0.01 && [ "$A5b" = 0 ] \
  && ok "reopened ($SID5b): gain.normalize $G5b from its first frame (its create props — no ramp)" || bad "reopened $SID5b: gain.normalize $G5b (want $W5), ramps $A5b"
ns_l() { ctl logs '{"kind_prefix":"scene.loudness","limit":10000}' | jq --arg id "$1" '[.events[] | select(.id==$id)] | length'; }
# refined across plays: the reopened source continues the first play's measurement, each report covers
# both plays, the index keeps the longer one — and the applied value only moves by ≥ 0.5 LU. The player continues its
# OWN measurement of the path (audio::loudness::Book): the backend's `loudness_seed`, read from the index at create,
# can lag the end-of-play report the stop just made (stored off its event thread — TODO "A reopen right after a stop
# can seed with the previous report": this check read the window's 3.0 s for the end's 5.8 s in 2 of 3 runs).
idx_s() { jq -r --arg k "$1" ".[\$k] | $LIVE.seconds // 0" "$IDX" 2>/dev/null; }
E5s=$(ctl logs '{"kind_prefix":"scene.loudness","limit":10000}' | jq -r --arg id "$SID5" '[.events[] | select(.id==$id)][-1].seconds')
P5=$(ctl probe '{"name":"workers"}' | jq -c --arg id "$SID5b" '.workers[] | select(.id==$id) | .loudness | {seconds, seed_s, session_s, measuring}')
# its seed = everything play 1 measured: never less than play 1's last report (its end's, + a rest too short to
# report — or, when the reopen came during the stop's fade-out, play 1's live measurement handed over: no end
# report then), about play 1's play time (a stale seed is ≥ 0.25 s short — up to a window; a double count ~2×)
echo "$P5" | jq -e --argjson e "${E5s:-0}" --argjson lo "$(( t5_stop - t5_0 ))" --argjson hi "$(( t5_re - t5_0 ))" \
  '.measuring and .seed_s >= $e - 0.001 and .seed_s >= $lo / 1000 - 2.5 and .seed_s <= $hi / 1000 + 0.2' >/dev/null \
  && ok "reopened: continues the whole first play ($P5; play 1's last report ${E5s} s, played $(( t5_stop - t5_0 ))–$(( t5_re - t5_0 )) ms)" \
  || bad "reopened source's loudness: $P5 (play 1's last report ${E5s} s, played $(( t5_stop - t5_0 ))–$(( t5_re - t5_0 )) ms)"
S5s=$(echo "$P5" | jq -r .seed_s)
waitfor $WAIT eval 'python3 -c "import sys; sys.exit(0 if float(\"$(idx_s 900000005)\") >= ${E5s:-0} - 0.001 else 1)"' \
  && ok "…the index holds play 1's last report ($(idx_s 900000005) s)" || bad "the index never stored play 1's last report: $(idx_s 900000005) s (want ≥ ${E5s} s)"
waitfor 15000 eval '[ "$(ns_l "$SID5b")" -ge 1 ]'
ev5b=$(ctl logs '{"kind_prefix":"scene.loudness","limit":10000}' | jq -c --arg id "$SID5b" '[.events[] | select(.id==$id)][0] | {seconds, seed_s, session_s, lufs}')
# (due a window after play 1's last report: its unreported rest, if any, counts toward it)
echo "$ev5b" | jq -e --argjson s "$S5s" --argjson e "${E5s:-0}" '(.seed_s - $s | fabs) < 0.05 and (.seconds - .seed_s - .session_s | fabs) < 0.05 and .seconds >= $e + 3 - 0.001' >/dev/null \
  && ok "the second play's report covers both plays: $ev5b" || bad "second play's report: $ev5b (stored before: ${S5s} s)"
waitfor $WAIT eval 'python3 -c "import sys; sys.exit(0 if float(\"$(idx_s 900000005)\") > $S5s + 2.5 else 1)"' && [ "$(loud_i 900000005)" = "$I5" ] \
  && ok "the index refined: $(idx_loud 900000005) — loudnessI kept at $I5 (moved < 0.5 LU)" || bad "second play: index $(idx_loud 900000005) (was $I5 over ${S5s} s)"
A5b=$(ctl logs '{"kind_prefix":"anim.start","limit":10000}' | jq --arg p "$SID5b.gain.normalize" '[.events[] | select(.path==$p)] | length')
[ "$A5b" = 0 ] && near "$(cur gain.normalize)" "$W5" 0.01 && ok "…gain.normalize untouched ($(cur gain.normalize), no ramp)" || bad "a sub-0.5 refinement moved gain.normalize: $(cur gain.normalize), ramps $A5b"
grep -q "loudness .* stored (< 0.5 LU: not applied)" "$XDG_CACHE_HOME/liascape/liascape-player-adapter.log" || bad "adapter log has no 'stored (< 0.5 LU: not applied)' line"
# a third play much louder (the same folder, its tone at −10 dBFS now): the combined measurement moves ≥ 0.5 LU → the
# STORED value moves (the next play's), but this play keeps the normalization it started with — set once per play
# (docs/decisions.md § "Set scene normalization once per play"); the next play opens at the new value
stop_now
mk_scene "$S5" '{"pattern":"solid","rgb":[255,255,0],"native":[640,360],"has_audio":true,"tone_hz":1000,"tone_dbfs":-10}'
post /apply "{\"path\":\"$S5\"}" >/dev/null
waitfor 5000 scene_ready "$S5" || bad "third play s5 → $(basename "$(cur path)")"
SID5c=$(srcIdForPath "$S5"); WP5c=$(wpid "$SID5c")
G5c=$(ctl get "{\"path\":\"$SID5c.gain.normalize\"}" | jq -r .value)
waitfor 15000 eval 'python3 -c "import sys; sys.exit(0 if float(\"$(loud_i 900000005)\") >= $I5 + 0.5 else 1)"' \
  && ok "a louder third play moved the stored loudnessI $I5 → $(loud_i 900000005) ($(idx_loud 900000005))" || bad "third play: index $(idx_loud 900000005) (was $I5)"
n5c=$(ns_l "$SID5c"); waitfor 10000 eval '[ "$(ns_l "$SID5c")" -gt "$n5c" ]' || bad "third play: no further report after the stored value moved"
pass5c=$(post /settings "$(curl -sf -m 5 "$U/settings" | jq '.Volume = 99')" >/dev/null; waitfor $WAIT cur_near gain.user "$(dB 99)" 0.05 && echo y)   # a full resolver pass meanwhile
A5c=$(ctl logs '{"kind_prefix":"anim.start","limit":10000}' | jq --arg p "$SID5c.gain.normalize" '[.events[] | select(.path==$p)] | length')
[ "$A5c" = 0 ] && near "$(cur gain.normalize)" "$G5c" 0.001 && [ "$(srcIdForPath "$S5")" = "$SID5c" ] && [ "$pass5c" = y ] \
  && ok "…this play keeps its normalization: gain.normalize $(cur gain.normalize) = its create value, 0 ramps over $(ns_l "$SID5c") reports + a full resolver pass" \
  || bad "third play: gain.normalize $(cur gain.normalize) (created $G5c), $A5c ramps, src $SID5c → $(srcIdForPath "$S5"), resolve pass $pass5c"
grep -q "scene 900000005 loudness .* stored, applied from its next play (this play keeps its normalization)" "$XDG_CACHE_HOME/liascape/liascape-player-adapter.log" \
  && ok "…adapter log: applied from its next play" || bad "adapter log has no 'applied from its next play' line"
setting '.Volume = 100'
stop_now
post /apply "{\"path\":\"$S5\"}" >/dev/null
waitfor 5000 scene_ready "$S5" || bad "fourth play s5 → $(basename "$(cur path)")"
SID5d=$(srcIdForPath "$S5"); G5d=$(ctl get "{\"path\":\"$SID5d.gain.normalize\"}" | jq -r .value)
A5d=$(ctl logs '{"kind_prefix":"anim.start","limit":10000}' | jq --arg p "$SID5d.gain.normalize" '[.events[] | select(.path==$p)] | length')
python3 -c "import sys; sys.exit(0 if float('$G5d') <= float('$G5c') - 0.4 else 1)" && [ "$A5d" = 0 ] \
  && ok "the next play opens at the refined value: gain.normalize $G5c → $G5d from its first frame (no ramp)" || bad "fourth play: gain.normalize $G5d (third play's $G5c), ramps $A5d"
# a scene without sound: nothing learned, never normalized
post /apply "{\"path\":\"$S6\"}" >/dev/null
waitfor 5000 scene_ready "$S6" || bad "/apply s6 → $(basename "$(cur path)")"
SID6=$(srcIdForPath "$S6"); sleep 4.5
[ -z "$(loud_i 900000006)" ] && near "$(cur gain.normalize)" 0 0.001 && [ "$(ns_l "$SID6")" = 0 ] \
  && ok "a scene without sound: no scene.loudness, nothing stored, gain.normalize 0" || bad "silent scene: index $(idx_loud 900000006), events $(ns_l "$SID6"), normalize $(cur gain.normalize)"
# switched away early: a partial (≥ a third of the window); a later play's complete one replaces it
post /apply "{\"path\":\"$S7\"}" >/dev/null
waitfor 5000 scene_ready "$S7" || bad "/apply s7 → $(basename "$(cur path)")"
SID7=$(srcIdForPath "$S7")
audible_ge() { local v; v=$(wloud "$1" seconds); python3 -c "import sys; sys.exit(0 if float('${v:-0}') >= $2 else 1)" 2>/dev/null; }
waitfor 10000 audible_ge "$SID7" 1.2 || bad "s7 never reached 1.2 s audible: $(wloud "$SID7" seconds)"
post /apply "{\"path\":\"$S6\"}" >/dev/null
waitfor $WAIT eval '[ -n "$(loud_i 900000007)" ]' && jq -e "(.\"900000007\" | $LIVE).partial == true" "$IDX" >/dev/null && near "$(loud_i 900000007)" -26 1 \
  && ok "switched away after ~1.2 s: a partial stored $(idx_loud 900000007)" || bad "partial: $(idx_loud 900000007)"
post /apply "{\"path\":\"$S7\"}" >/dev/null
waitfor 5000 scene_ready "$S7" || bad "re-apply s7 → $(basename "$(cur path)")"
SID7b=$(srcIdForPath "$S7")
waitfor $WAIT cur_near gain.normalize 12 0.2 && ok "reopened with a partial: gain.normalize $(cur gain.normalize) (−14 − (−26)) from it" || bad "s7 with a partial: gain.normalize $(cur gain.normalize), want 12 (applied from the partial)"
waitfor 15000 eval 'jq -e "(.\"900000007\" | $LIVE) | (.partial // false | not) and .seconds >= 3" "$IDX" >/dev/null' && [ "$(wpid "$SID7b")" != "" ] \
  && ok "the next play completed it: $(idx_loud 900000007), gain.normalize $(cur gain.normalize)" || bad "s7 never completed: $(idx_loud 900000007)"
stop_now

echo "== Scene loudness estimated offline, per audio configuration (estimate endpoints, a property toggle re-keys live)"
# S8: a synthetic scene (it plays the tone of liascape-synthetic.json) that ALSO carries real WE sound objects for the
# estimator (`liascape-player scene-loudness`): sound 1 always, sound 2 bound to the bool property "extra" (off).
S8=$LIB/workshop/900000008
mkdir -p "$S8/sounds"
printf '{"type":"scene","title":"900000008","file":"scene.json","preview":"preview.png","general":{"properties":{"extra":{"type":"bool","value":false,"text":"Extra"}}}}' > "$S8/project.json"
printf '{"objects":[{"id":1,"name":"a","sound":["sounds/a.wav"],"playbackmode":"loop","volume":1.0},{"id":2,"name":"b","sound":["sounds/b.wav"],"playbackmode":"loop","volume":{"user":"extra","value":0.0}}]}' > "$S8/scene.json"
ffmpeg -v error -y -f lavfi -i "sine=frequency=1000:duration=6" -af volume=0.8 -ac 2 "$S8/sounds/a.wav"
ffmpeg -v error -y -f lavfi -i "sine=frequency=330:duration=4" -ac 2 "$S8/sounds/b.wav"
printf '%s' '{"pattern":"solid","rgb":[0,128,255],"native":[640,360],"has_audio":true,"tone_hz":1000,"tone_dbfs":-20}' > "$S8/liascape-synthetic.json"
echo iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgaGgAAAMEAYFL09IQAAAAAElFTkSuQmCC | base64 -d > "$S8/preview.png"
sl_status() { curl -sf -m 5 "$U/library/scene-loudness/status"; }
sl_idle() { sl_status | jq -e '.running == false' >/dev/null; }
fp8() { jq -r '."900000008".sceneLoudnessFp // empty' "$IDX"; }
est8() { jq -c '."900000008" | .sceneLoudness[.sceneLoudnessFp].estimate | {lufs, peakDbfs, confidence, seed: (.seed != null)}' "$IDX"; }
waitfor $WAIT sl_idle || bad "the startup estimate queue never went idle: $(sl_status)"
Q=$(post /library/scene-loudness/estimate "{\"paths\":[\"$S8\"]}" | jq -r .queued)
waitfor 30000 eval '[ -n "$(fp8)" ] && sl_idle' && [ "$Q" = 1 ] && est8 | jq -e '.lufs < -10 and .lufs > -40 and .seed' >/dev/null \
  && ok "estimate {paths}: queued $Q, stored under $(fp8): $(est8); status $(sl_status | jq -c '{running, done, total, failed: (.failed | length)}')" \
  || bad "estimate: queued $Q, fp $(fp8), $(est8), status $(sl_status)"
FP1=$(fp8); EST1=$(jq -r '."900000008".loudnessI' "$IDX")
curl -sf "$U/library" | jq -e --arg p "$S8" '.[] | select(.videoPath==$p) | .loudnessEstimated == true and (.loudnessLufs != null)' >/dev/null \
  && ok "/library: the item's loudness is the estimate (loudnessEstimated, $EST1 LUFS)" || bad "/library item: $(curl -sf "$U/library" | jq -c --arg p "$S8" '.[] | select(.videoPath==$p) | {loudnessLufs, loudnessEstimated}')"
[ "$(post /library/scene-loudness/estimate "{\"paths\":[\"$S8\"]}" | jq -r .queued)" = 0 ] && ok "Estimate skips a scene already estimated for its configuration" || bad "a second Estimate re-queued S8"
# the top bar's progress feed lists the queue while it runs (Web/LibraryOps.cs "scene-loudness": its start and end are logged,
# a run shorter than any poll included)
SLN=$(grep -c "library-ops: scene-loudness started" "$T/backend.log"); SLE=$(grep -c "library-ops: scene-loudness ended" "$T/backend.log")
[ "$(post /library/scene-loudness/estimate "{\"paths\":[\"$S8\"],\"force\":true}" | jq -r .queued)" = 1 ] && waitfor 30000 sl_idle && [ "$(fp8)" = "$FP1" ] \
  && ok "Recalculate (force) re-estimates it: same fingerprint" || bad "force: fp $(fp8) (was $FP1)"
[ "$(grep -c "library-ops: scene-loudness started" "$T/backend.log")" -gt "$SLN" ] && [ "$(grep -c "library-ops: scene-loudness ended" "$T/backend.log")" -gt "$SLE" ] \
  && ok "the progress feed listed scene-loudness while it ran, then ended it" || bad "the progress feed never listed scene-loudness ($(grep -c 'library-ops: scene' "$T/backend.log") log lines)"
[ "$(curl -sf "$U/library/ops" | jq -c '[.ops[] | select(.id == "scene-loudness")]')" = "[]" ] && ok "/library/ops dropped scene-loudness once idle" || bad "scene-loudness still listed when idle"
post /library/scene-loudness/cancel '{}' | jq -e '.cancelled == false' >/dev/null && ok "cancel with nothing running: {cancelled: false}" || bad "idle cancel"
setting '.NormalizeAudio = true | .NormalizeTargetLufs = -14'
post /apply "{\"path\":\"$S8\"}" >/dev/null
waitfor 5000 scene_ready "$S8" || bad "/apply s8 → $(basename "$(cur path)")"
SID8=$(srcIdForPath "$S8"); WP8=$(wpid "$SID8")
W8=$(python3 -c "print(round(min(-14 - float('$EST1'), -1.5 - float('$(jq -r '."900000008".loudnessTP' "$IDX")')), 3))")
K8=$(wloud "$SID8" key); SEED8=$(wloud "$SID8" seed_s)
[ "$K8" = "$FP1" ] && near "$(cur gain.normalize)" "$W8" 0.01 && near "$SEED8" 10 0.2 \
  && ok "never played: opens on loudness_key $K8, gain.normalize $(cur gain.normalize) from the estimate at once, seeded with 10 s of it" \
  || bad "s8 open: key $K8 (want $FP1), gain.normalize $(cur gain.normalize) (want $W8), seed_s $SEED8"
waitfor 10000 eval 'python3 -c "import sys; sys.exit(0 if float(\"$(wloud "$SID8" session_s)\") >= 1.5 else 1)"' || bad "s8 never played 1.5 s: $(wloud "$SID8" session_s)"
S8a=$(wloud "$SID8" seconds)
# the property that turns sound 2 on: re-planned → a new configuration → ONE pass: scene_props, loudness_key + its
# seed (its estimate), gain.normalize ramped — same source, same worker
t8=$(ms_now)
post /library/scene-props "{\"path\":\"$S8\",\"name\":\"extra\",\"value\":true}" >/dev/null || bad "scene-props extra=true refused"
waitfor 5000 eval '[ "$(wloud "$SID8" key)" != "$FP1" ] && [ -n "$(wloud "$SID8" key)" ]' || bad "the source never re-keyed: $(wloud "$SID8" key)"
FP2=$(fp8); K8b=$(wloud "$SID8" key)
[ "$FP2" != "$FP1" ] && [ "$K8b" = "$FP2" ] && [ "$(srcIdForPath "$S8")" = "$SID8" ] && [ "$(wpid "$SID8")" = "$WP8" ] \
  && ok "extra=true → configuration $FP2 in $(( $(ms_now) - t8 )) ms, live on the same source $SID8 / worker $WP8" || bad "re-key: index $FP2, source $K8b, src $(srcIdForPath "$S8"), worker $(wpid "$SID8")"
EST2=$(jq -r '."900000008".loudnessI' "$IDX")
python3 -c "import sys; sys.exit(0 if float('$EST2') > float('$EST1') + 0.5 else 1)" && ok "…its estimate applies: $EST1 → $EST2 LUFS (sound 2 adds to it)" || bad "applied $EST1 → $EST2"
W8b=$(python3 -c "print(round(min(-14 - float('$EST2'), -1.5 - float('$(jq -r '."900000008".loudnessTP' "$IDX")')), 3))")
waitfor $WAIT cur_near gain.normalize "$W8b" 0.05 && ramp8=$(ctl logs '{"kind_prefix":"anim.start","limit":10000}' | jq -c --arg p "$SID8.gain.normalize" '[.events[] | select(.path==$p)][-1] | {to, duration_ms}') \
  && echo "$ramp8" | jq -e '.duration_ms >= 300' >/dev/null && ok "…gain.normalize ramped to $(cur gain.normalize) ($ramp8)" || bad "normalize after the toggle: $(cur gain.normalize) (want $W8b), ramp $ramp8"
P8=$(ctl probe '{"name":"workers"}' | jq -c --arg id "$SID8" '.workers[] | select(.id==$id) | .loudness | {key, seconds, seed_s, dropped}')
echo "$P8" | jq -e '.seed_s > 9.8 and .seed_s < 10.2 and .seconds < 13' >/dev/null && ok "…the new configuration starts from its own estimate's 10 s, nothing of the old one's play: $P8" || bad "new configuration's measurement: $P8 (old one had $S8a s)"
waitfor 3000 eval '[ "$(wloud "$SID8" dropped)" -ge 1 ]' && ok "…segments dropped right after the key change ($(wloud "$SID8" dropped))" || bad "nothing dropped after the key change: $(wloud "$SID8" dropped)"
OLD8=$(ctl logs '{"kind_prefix":"scene.loudness","limit":10000}' | jq -c --arg id "$SID8" --arg k "$FP1" '[.events[] | select(.id==$id and .key==$k)][-1] | {key, seconds}')
echo "$OLD8" | jq -e '.seconds >= 1' >/dev/null && waitfor $WAIT eval "jq -e '.\"900000008\".sceneLoudness[\"$FP1\"].live.seconds >= 1' \"\$IDX\" >/dev/null" \
  && ok "…the old configuration's rest reported with its key and stored under it: $OLD8" || bad "old key's end report: $OLD8, index $(jq -c --arg k "$FP1" '."900000008".sceneLoudness[$k]' "$IDX")"
# toggled back: the first configuration again — its own measurement (the player's book) and its applied value
post /library/scene-props "{\"path\":\"$S8\",\"reset\":true}" >/dev/null
waitfor 5000 eval '[ "$(wloud "$SID8" key)" = "$FP1" ]' && [ "$(fp8)" = "$FP1" ] \
  && python3 -c "import sys; sys.exit(0 if float('$(wloud "$SID8" seconds)') >= float('$S8a') - 0.001 else 1)" \
  && ok "reset → back on $FP1, continuing its own measurement ($(wloud "$SID8" seconds) s ≥ the $S8a s it had)" || bad "back: key $(wloud "$SID8" key), index $(fp8), seconds $(wloud "$SID8" seconds) (had $S8a)"
grep -q "re-planned in .* ms" "$XDG_CACHE_HOME/liascape/liascape-player-adapter.log" && ok "adapter log: $(grep -o 're-planned in [0-9]* ms' "$XDG_CACHE_HOME/liascape/liascape-player-adapter.log" | tail -1)" || bad "no re-plan line in the adapter log"
stop_now
setting '.NormalizeAudio = false'
mv "$S5" "$S6" "$S7" "$S8" "$T/"   # out of the library: the sections below step through it

restart_player 9 LIASCAPE_SCENE_WORKER_BIN=/nonexistent
ctl hello | jq -e '.capabilities | index("scene") == null' >/dev/null && ok "a player whose liascape-scene-worker doesn't resolve has no scene capability" || bad "capabilities: $(ctl hello | jq -c .capabilities)"
pe_off() { curl -sf -m 5 "$U/player-engine" | jq -e '.scenes.available == false and (.scenes.reason | type == "string" and length > 0)' >/dev/null; }
waitfor $WAIT pe_off && ok "/player-engine.scenes: unavailable, with a reason: $(curl -sf -m 5 "$U/player-engine" | jq -r .scenes.reason)" || bad "/player-engine.scenes: $(pe_scenes)"
# "missing libraries fail loudly" (FeatureHealth): the running player's hello.health and /health/features say so
ctl hello | jq -e '.health.scenes.ok == false and (.health.scenes.reason | test("liascape-scene-worker not found")) and .health.effects.ok == true' >/dev/null \
  && ok "hello.health: scenes not ok (liascape-scene-worker not found), effects ok" || bad "hello.health: $(ctl hello | jq -c .health)"
hf_scenes() { curl -sf -m 10 "$U/health/features" | jq -e '.features[] | select(.id == "scenes") | .ok == false and (.reason | test("liascape-scene-worker")) and (.affects | index("allowScenes") != null)' >/dev/null; }
waitfor $WAIT hf_scenes && ok "/health/features: scenes not ok with the reason, affects allowScenes" \
  || bad "/health/features: $(curl -sf -m 10 "$U/health/features" | jq -c '.features[] | select(.id == "scenes")')"
# the player audio bus (--ao null here: no bus): hello.health.bus and /health/features' audio-bus say so, naming mpv's default device
ctl hello | jq -e '.health.bus.ok == false and .health.bus.state == "off" and (.health.bus.reason | test("--ao null") and test("default device"))' >/dev/null \
  && ok "hello.health.bus: off (--ao null) with the reason" || bad "hello.health.bus: $(ctl hello | jq -c .health.bus)"
hf_bus() { curl -sf -m 10 "$U/health/features" | jq -e '.features[] | select(.id == "audio-bus") | .ok == false and (.reason | test("default device")) and (.affects | length == 0)' >/dev/null; }
waitfor $WAIT hf_bus && ok "/health/features: audio-bus not ok with the reason (mpv's default device)" \
  || bad "/health/features: $(curl -sf -m 10 "$U/health/features" | jq -c '.features[] | select(.id == "audio-bus")')"
lib_steps_no_scene "no liascape-scene-worker"
restart_player 10
setting '.AllowScenes = false'
mv "$T/removed-ss1" "$LIB/imported/ss1"; mv "$T/removed-ss2" "$LIB/imported/ss2"

echo "== Phase 3 Task 7: a rotation session is the player's program (prog:main) — the backend loads it, edits it live, mirrors it"
# The rotation runs inside the player (recipes/program/): every switch of a session is `origin: program:prog:main`,
# the backend sends only the load, the live edits (`set prog:main.<prop>`) and the verbs, and follows `program.current`.
prog() { ctl get "{\"path\":\"prog:main.$1\"}" 2>/dev/null | jq -c '.value'; }
prog_is() { [ "$(prog "$1")" = "$2" ]; }
prog_num() { near "$(prog "$1")" "$2" 0.5; }
pst() { ctl state | jq -c '.programs[]? | select(.id=="prog:main")'; }
pplayed() { pst | jq -r '.played_ms // 0'; }
ncur() { ctl logs '{"kind_prefix":"program.current","limit":10000}' | jq '.events|length'; }
curs_after() { ctl logs '{"kind_prefix":"program.current","limit":10000}' | jq -c --argjson n "$1" '[.events[$n:][] | {p: (.path | split("/") | .[-1]), r: .reason, resumed}]'; }
last_cur() { ctl logs '{"kind_prefix":"program.current","limit":10000}' | jq -c '.events[-1] | {p: (.path | split("/") | .[-1]), r: .reason, resumed}'; }
api_after() { ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq --argjson n "$1" '[.events[$n:][] | select(.origin != "program:prog:main")] | length'; }
ge() { python3 -c "import sys; sys.exit(0 if float('$1') >= float('$2') - 1 else 1)" 2>/dev/null; }
setting '.GlobalSwitchWhenVideoEnds = false | .GlobalIntervalSeconds = 3 | .GlobalMaxPlaySeconds = 0 | .GlobalSeparateSceneTiming = false | .GlobalTransitionDurationMs = 300 | .GlobalPlaylistStart = "start_over" | .Volume = 100 | .NormalizeAudio = false'
post /playlist/state '{"videoPaths":[],"settings":{"order":0,"overrideGlobalSettings":false},"name":null}' >/dev/null
ws_listen "$T/ws-prog.log"
waitfor $WAIT eval 'grep -q " 101 " "$T/ws-prog.log"' || bad "WebSocket: $(head -c 300 "$T/ws-prog.log")"
m0=$(nsched_all); c0=$(ncur)
post /playlist/play "{\"paths\":[\"$A\",\"$Bc\",\"$C\"],\"settings\":{\"order\":0}}" >/dev/null
waitfor $WAIT eval 'ctl state | jq -e ".graph[\"prog:main\"].kind == \"program\"" >/dev/null' && ok "/playlist/play → ctl state has prog:main (kind program)" || bad "no prog:main: $(ctl state | jq -c '.programs')"
waitfor 16000 eval '[ $(( $(ncur) - c0 )) -ge 4 ]'
[ "$(curs_after "$c0" | jq -c '.[0:4] | map(.p)')" = '["a.mp4","b.mp4","c.mp4","a.mp4"]' ] && [ "$(curs_after "$c0" | jq -c '.[0:4] | map(.r)')" = '["play","timer","timer","timer"]' ] \
  && ok "timer 3 s: program.current a (play) → b → c → a (timer)" || bad "program.current: $(curs_after "$c0")"
[ "$(api_after "$m0")" = 0 ] && ok "every switch since the load is origin program:prog:main ($(( $(nsched_all) - m0 )) scheduled, none api)" || bad "$(api_after "$m0") switches not from the program"
prog_is mode '"timer"' && prog_num interval_ms 3000 && ok "prog:main mode timer, interval_ms 3000" || bad "prog:main mode $(prog mode), interval $(prog interval_ms)"
cur_matches() { [ "$(curl -sf -m 5 "$U/current" | jq -r .path)" = "$(ctl logs '{"kind_prefix":"program.current","limit":10000}' | jq -r '.events[-1].path')" ]; }
waitfor $WAIT cur_matches && curl -sf -m 5 "$U/current" | jq -e '.timed == true' >/dev/null && ok "/current = the program's path, timed true" || bad "/current $(curl -sf -m 5 "$U/current" | jq -c '{path, timed}')"
nwc=$(grep -c '"wallpaper-changed"' "$T/ws-prog.log")
[ "$nwc" -ge 4 ] && grep '"wallpaper-changed"' "$T/ws-prog.log" | grep -qF "c.mp4" && ok "WS wallpaper-changed per program switch ($nwc)" || bad "WS wallpaper-changed: $nwc ($(tail -c 300 "$T/ws-prog.log"))"

# live edits: each reaches prog:main at once; an edit never resets the play time
setting '.GlobalIntervalSeconds = 30'; waitfor $WAIT prog_num interval_ms 30000; sleep 1   # no timer switch during the edits below
cl0=$(ncur); p0=$(pplayed); setting '.GlobalIntervalSeconds = 40'
waitfor $WAIT prog_num interval_ms 40000 && ge "$(pplayed)" "$p0" && [ "$(ncur)" = "$cl0" ] && ok "/settings interval 40 s → interval_ms 40000 live, no switch, played_ms kept ($p0 → $(pplayed))" || bad "interval live: $(prog interval_ms), played $p0 → $(pplayed), switches $(( $(ncur) - cl0 ))"
setting '.GlobalMaxPlaySeconds = 9 | .GlobalSeparateSceneTiming = true | .GlobalSwitchScenesAfterSeconds = 7'
waitfor $WAIT eval 'prog_num max_ms 9000 && prog_is separate_scenes true && prog_num scenes_after_ms 7000' && ok "max / separate timing / scenes after → prog:main live" || bad "limits: max $(prog max_ms), separate $(prog separate_scenes), after $(prog scenes_after_ms)"
# "Switch scenes after" has no off: -3 (or 0) is the 1 s floor, saved and in the program
setting '.GlobalSwitchScenesAfterSeconds = -3'
waitfor $WAIT eval 'prog_num scenes_after_ms 1000 && [ "$(curl -sf -m 5 "$U/settings" | jq .globalSwitchScenesAfterSeconds)" = 1 ]' && ok "scenes after -3 → 1 s saved, scenes_after_ms 1000 live" || bad "scenes after -3: saved $(curl -sf -m 5 "$U/settings" | jq .globalSwitchScenesAfterSeconds), prog $(prog scenes_after_ms) (want 1 / 1000)"
setting '.GlobalSwitchScenesAfterSeconds = 7'
setting '.GlobalTransitionEffectIds = ["fade","wipeLeft"] | .GlobalTransitionShuffle = false | .TransitionMethod = "reveal"'
waitfor $WAIT eval '[ "$(prog transition | jq -c "{effects, shuffle, method}")" = "{\"effects\":[\"fade\",\"wipeLeft\"],\"shuffle\":false,\"method\":\"reveal\"}" ]' && ok "transitions + method → prog:main.transition live" || bad "transition: $(prog transition)"
setting '.GlobalSwitchWhenVideoEnds = true | .GlobalIntervalSeconds = 0'
waitfor $WAIT eval 'prog_is mode "\"on_end\"" && prog_num interval_ms 0' && ok "advance-on-end on → mode on_end, minimum 0, live" || bad "mode $(prog mode), interval $(prog interval_ms)"
setting '.GlobalSwitchWhenVideoEnds = false | .GlobalIntervalSeconds = 3 | .GlobalMaxPlaySeconds = 0 | .GlobalSeparateSceneTiming = false | .GlobalTransitionEffectIds = ["fade"] | .TransitionMethod = "full-live"'
post /playlist/state "{\"videoPaths\":[\"$A\",\"$Bc\",\"$C\"],\"settings\":{\"order\":0},\"name\":null}" >/dev/null
c1=$(ncur); pp=$(prog path)
post /playlist/state "{\"videoPaths\":[\"$C\",\"$A\",\"$Bc\"],\"settings\":{\"order\":1},\"name\":null}" >/dev/null
waitfor $WAIT eval '[ "$(prog items | jq -c "map(.path | split(\"/\") | .[-1])")" = "[\"c.mp4\",\"a.mp4\",\"b.mp4\"]" ] && prog_is order "\"shuffle\""' \
  && ok "/playlist/state reorder + shuffle → prog:main.items / order live" || bad "items $(prog items | jq -c 'map(.path)'), order $(prog order)"
setting '.Volume = 40'
waitfor $WAIT eval 'near "$(prog defaults | jq -r ".\"gain.user\"")" "$(dB 40)" 0.01' && ok "Volume 40 → prog:main.defaults gain.user $(prog defaults | jq -r '."gain.user"')" || bad "defaults after Volume 40: $(prog defaults)"
post /mute '{"value":true,"user":true}' >/dev/null
waitfor $WAIT eval 'near "$(prog defaults | jq -r ".\"gain.mute\"")" -96 0.01' && ok "user mute → prog:main.defaults gain.mute -96 (a new B starts muted)" || bad "defaults after mute: $(prog defaults | jq -c '{"gain.mute"}')"
post /mute '{"value":false,"user":true}' >/dev/null
waitfor $WAIT eval 'near "$(prog defaults | jq -r ".\"gain.mute\"")" 0 0.01' || bad "unmute → defaults $(prog defaults | jq -c '{"gain.mute"}')"
stop_now
waitfor $WAIT eval '[ -z "$(pst)" ]' && curl -sf -m 5 "$U/current" | jq -e '.timed == false' >/dev/null && ok "/stop → no program, /current timed false" || bad "after /stop: $(pst), $(curl -sf -m 5 "$U/current" | jq -c .timed)"

# per-item values (override ?? global) → the item props; a library item's own volume, its loudness (normalization)
setting '.Volume = 100'
QA=$(lib_import "$A" qa); QB=$(lib_import "$Bc" qb)
post /library/volume "{\"path\":\"$QB\",\"intValue\":30}" >/dev/null
post /playlist/play "{\"paths\":[\"$QA\",\"$QB\",\"$C\"],\"settings\":{\"order\":0}}" >/dev/null
item_props() { prog items | jq -c --arg p "$1" '.[] | select(.path==$p) | .props'; }
waitfor $WAIT eval 'near "$(item_props "$QB" | jq -r ".\"gain.user\" // 99")" "$(dB 30)" 0.01 && [ "$(item_props "$QA")" = "{}" ]' \
  && ok "an item's own volume → only its props (gain.user $(item_props "$QB" | jq -r '."gain.user"')), a plain one carries none" || bad "item props: qa $(item_props "$QA"), qb $(item_props "$QB")"
post /library/volume "{\"path\":\"$QA\",\"intValue\":60}" >/dev/null
waitfor $WAIT eval 'near "$(item_props "$QA" | jq -r ".\"gain.user\" // 99")" "$(dB 60)" 0.01' && ok "/library/volume on an item mid-rotation → its props live" || bad "qa props after /library/volume: $(item_props "$QA")"
nb0=$(nsched_all)
waitfor 12000 eval '[ -n "$(ctl logs "{\"kind_prefix\":\"transition.scheduled\",\"limit\":10000}" | jq -r --argjson n "$nb0" --arg p "$QA" "[.events[\$n:][] | select(.path==\$p)][0].to // empty")" ]'
qa_src=$(ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq -r --argjson n "$nb0" --arg p "$QA" '[.events[$n:][] | select(.path==$p)][0].to // empty')
waitfor $WAIT eval 'near "$(ctl get "{\"path\":\"$qa_src.gain.user\"}" | jq -r .value)" "$(dB 60)" 0.01' && ok "…and its next B is created with it ($qa_src gain.user $(ctl get "{\"path\":\"$qa_src.gain.user\"}" | jq -r .value))" || bad "next B of qa ($qa_src): gain.user $(ctl get "{\"path\":\"$qa_src.gain.user\"}" 2>&1 | head -c 200)"
setting '.NormalizeAudio = true'
# its own fixed gain at the target (want_gain: the normalization section's)
qa_gain_ok() { local g w; g=$(af_gain "$(item_props "$QA" | jq -r '.af // ""')"); w=$(want_gain "$QA" "$(jq -r '.NormalizeTargetLufs // -14' "$XDG_CONFIG_HOME/liascape/settings.json")"); [ -n "$g" ] && [ -n "$w" ] && near "$g" "$w" 0.011; }
waitfor 30000 qa_gain_ok && ok "normalization on → a measured item's own af (its fixed gain $(item_props "$QA" | jq -r .af)) in its props" || bad "qa's props lack its own gain af (want $(want_gain "$QA" "$(jq -r '.NormalizeTargetLufs // -14' "$XDG_CONFIG_HOME/liascape/settings.json")") dB): $(item_props "$QA")"
setting '.NormalizeAudio = false'
waitfor $WAIT eval '[ "$(item_props "$QA" | jq -r ".af // \"none\"")" = none ]' && ok "normalization off → its af gone (= the defaults')" || bad "qa af after off: $(item_props "$QA" | jq -c .af)"
post /library/volume "{\"path\":\"$QA\",\"intValue\":null}" >/dev/null; post /library/volume "{\"path\":\"$QB\",\"intValue\":null}" >/dev/null

# trash of the playing item: the items lose it, the rotation goes on to the next survivor (the player's verb)
setting '.GlobalIntervalSeconds = 30'
post /playlist/state "{\"videoPaths\":[\"$QA\",\"$QB\",\"$C\"],\"settings\":{\"order\":0},\"name\":null}" >/dev/null
post /playlist/play-from "{\"paths\":[\"$QA\",\"$QB\",\"$C\"],\"startIndex\":0,\"settings\":{\"order\":0}}" >/dev/null
waitfor $WAIT shows "$QA"
playing=$(cur path); item=$(curl -sf -m 5 "$U/library" | jq -c --arg p "$playing" '[.[] | select(.videoPath==$p)][0]')
m1=$(nsched_all); c2=$(ncur)
post /library/trash "{\"items\":[$item]}" >/dev/null
waitfor $WAIT eval '[ "$(prog items | jq -r --arg p "$playing" "[.[] | select(.path==\$p)] | length")" = 0 ] && [ "$(ncur)" -gt "$c2" ] && ! cur_is path "$playing"' \
  && ok "trash of the playing $(basename "$playing") → gone from the items, the program moved on ($(last_cur))" || bad "trash: items $(prog items | jq -c 'map(.path | split("/") | .[-1])'), cur $(basename "$(cur path)")"
[ "$(api_after "$m1")" = 0 ] && ok "…by the program (no backend switch)" || bad "trash: $(api_after "$m1") switches not from the program"
post /library/undo '{}' >/dev/null
waitfor $WAIT eval '[ "$(prog items | jq -r --arg p "$playing" "[.[] | select(.path==\$p)] | length")" = 1 ]' && ok "undo → back in the items" || bad "undo: items $(prog items | jq -c 'map(.path | split("/") | .[-1])')"
stop_now

echo "== trash of the playing wallpaper with nothing playable left in the playlist: it stops, never plays on"
# what is left is a scene: with scenes off, then with scenes on and the scene marked by a crash of its own
left_only() {   # $1 = why the scene can't play, $2 = the scene; the playlist [qa, the scene] is on qa
  waitfor $WAIT shows "$QA" && waitfor $WAIT eval '[ "$(prog items | jq -c "map(.skip // false)")" = "[false,true]" ]' \
    || bad "precondition ($1): on $(basename "$(cur path)"), items $(prog items | jq -c 'map([.path, .skip])')"
  local item; item=$(curl -sf -m 5 "$U/library" | jq -c --arg p "$QA" '[.[] | select(.videoPath==$p)][0]')
  post /library/trash "{\"items\":[$item]}" >/dev/null
  waitfor $WAIT eval 'nothing_shown && [ -z "$(pst)" ]' && ok "$1: the trashed qa leaves the screen, no program" || bad "$1: still on $(basename "$(cur path)"), program $(pst | jq -c '{path, phase}')"
  curl -sf -m 5 "$U/playlist/state" | jq -e --arg s "$2" '.videoPaths == [$s]' >/dev/null && ok "…the bar keeps the scene" || bad "$1: bar $(curl -sf -m 5 "$U/playlist/state" | jq -c .videoPaths)"
  post /library/undo '{}' >/dev/null; stop_now
}
LEFT=$LIB/workshop/900000205; mk_scene "$LEFT" '{"pattern":"solid","rgb":[0,255,0],"native":[640,360],"crash_after_ms":400}'
two_left="{\"videoPaths\":[\"$QA\",\"$LEFT\"],\"settings\":{\"order\":0},\"name\":null}"
from_left() { post /playlist/state "$two_left" >/dev/null; post /playlist/play-from "{\"paths\":[\"$QA\",\"$LEFT\"],\"startIndex\":$1,\"settings\":{\"order\":0}}" >/dev/null; }
from_left 0; left_only "a scene left, scenes off" "$LEFT"
setting '.AllowScenes = true'
from_left 1; waitfor 30000 eval 'jq -e ".\"900000205\".crashed == true" "$LIB/workshop/index.json" >/dev/null' || bad "precondition: the scene isn't marked crashed"
left_only "a crashed scene left" "$LEFT"
setting '.AllowScenes = false'; rm -rf "$LEFT"
post /playlist/state '{"videoPaths":[],"settings":{"order":0},"name":null}' >/dev/null

# § Playlist start through the HTTP routes (start over / resume; play again, stop → play, A → B → A)
setting '.GlobalIntervalSeconds = 3 | .GlobalPlaylistStart = "start_over"'
pl() { post /playlist/state "{\"videoPaths\":$2,\"settings\":{\"order\":0},\"name\":$1}" >/dev/null; post /playlist/play "{\"paths\":$2,\"settings\":{\"order\":0}}" >/dev/null; }
PA="[\"$A\",\"$Bc\",\"$C\"]"; PB="[\"$P1\",\"$P2\"]"
at_item() { waitfor 10000 eval "[ \"\$(last_cur | jq -r .p)\" = \"$1\" ]"; }
pl '"Alpha"' "$PA"; at_item b.mp4 || bad "precondition: Alpha never reached b ($(last_cur))"
prog_is key '"name:Alpha"' && ok "a saved playlist's key: name:Alpha" || bad "key $(prog key)"
c3=$(ncur); pl '"Alpha"' "$PA"
waitfor $WAIT eval '[ "$(curs_after "$c3" | jq "map(select(.r == \"play\")) | length")" -gt 0 ]'
[ "$(curs_after "$c3" | jq -c 'map(select(.r == "play"))[0]')" = '{"p":"a.mp4","r":"play","resumed":false}' ] && ok "start over: Play on the playing playlist → item 1 (a.mp4)" || bad "start over × play again: $(curs_after "$c3")"
setting '.GlobalPlaylistStart = "resume"'
waitfor $WAIT prog_is start_mode '"resume"' && ok "the start setting → prog:main.start_mode live" || bad "start_mode $(prog start_mode)"
at_item b.mp4; c4=$(ncur); m4=$(nsched_all); pb=$(pplayed); pl '"Alpha"' "$PA"; sleep 1
[ "$(curs_after "$c4" | jq -c 'map(select(.r == "play"))')" = "[]" ] && ge "$(pplayed)" "$pb" && [ "$(last_cur | jq -r .p)" = b.mp4 ] \
  && ok "resume: Play on the playing playlist keeps playing where it is (b.mp4, played_ms $pb → $(pplayed))" || bad "resume × play again: $(curs_after "$c4"), played $pb → $(pplayed)"
at_item c.mp4; stop_now; was=$(last_cur | jq -r .p); c5=$(ncur); pl '"Alpha"' "$PA"
waitfor $WAIT eval '[ "$(curs_after "$c5" | jq "map(select(.r == \"play\")) | length")" -gt 0 ]'
[ "$(curs_after "$c5" | jq -c 'map(select(.r == "play"))[0] | {p, resumed}')" = "{\"p\":\"$was\",\"resumed\":true}" ] && ok "resume: stop → Play → its resume point ($was, resumed)" || bad "resume × stop → play: $(curs_after "$c5") (stopped on $was)"
at_item a.mp4; was=$(last_cur | jq -r .p)
post /playlist/state "{\"videoPaths\":$PB,\"settings\":{\"order\":0},\"name\":\"Beta\"}" >/dev/null   # Beta loaded into the bar
waitfor $WAIT prog_is key '"name:Beta"' && ok "another playlist loaded into the bar → key name:Beta (Alpha's point kept)" || bad "key after loading Beta: $(prog key)"
pl '"Beta"' "$PB"; waitfor $WAIT eval '[ "$(last_cur | jq -r .p)" = p1.mp4 ]' && ok "resume × Beta never played → its item 1 (p1.mp4)" || bad "Beta: $(last_cur)"
c7=$(ncur); pl '"Alpha"' "$PA"
waitfor $WAIT eval '[ "$(curs_after "$c7" | jq "map(select(.r == \"play\")) | length")" -gt 0 ]'
[ "$(curs_after "$c7" | jq -c 'map(select(.r == "play"))[0] | {p, resumed}')" = "{\"p\":\"$was\",\"resumed\":true}" ] && ok "resume: Alpha → Beta → Alpha → Alpha's own point ($was, resumed)" || bad "A → B → A × resume: $(curs_after "$c7") (Alpha was at $was)"
setting '.GlobalPlaylistStart = "start_over"'
pl '"Beta"' "$PB"; at_item p1.mp4; c8=$(ncur); pl '"Alpha"' "$PA"
waitfor $WAIT eval '[ "$(curs_after "$c8" | jq "map(select(.r == \"play\")) | length")" -gt 0 ]'
[ "$(curs_after "$c8" | jq -c 'map(select(.r == "play"))[0] | {p, resumed}')" = '{"p":"a.mp4","resumed":false}' ] && ok "start over: Alpha → Beta → Alpha → item 1" || bad "A → B → A × start over: $(curs_after "$c8")"
c9=$(ncur); post /playlist/play-from "{\"paths\":$PA,\"startIndex\":2,\"settings\":{\"order\":0}}" >/dev/null
waitfor $WAIT eval '[ "$(curs_after "$c9" | jq "map(select(.r == \"play\")) | length")" -gt 0 ]'
[ "$(curs_after "$c9" | jq -c 'map(select(.r == "play"))[0] | {p, r}')" = '{"p":"c.mp4","r":"play"}' ] && ok "play-from c (index 2) → c.mp4, whatever the start setting" || bad "play-from: $(curs_after "$c9")"
stop_now
post /playlist/state '{"videoPaths":[],"settings":{"order":0},"name":null}' >/dev/null

# a backend restart with a legacy rotation's files left in the config dir (an older build's timed_state.json and a
# queued pending_action.txt): ignored, never read — `play` replays LastSession (d.mp4), not the planted rotation
post /apply "{\"path\":\"$D\"}" >/dev/null; waitfor $WAIT shows "$D" || bad "precondition: /apply d.mp4 → $(cur path)"
[ "$(jq -c '.LastSession.Paths' "$XDG_CONFIG_HOME/liascape/settings.json")" = "[\"$D\"]" ] || bad "precondition: LastSession $(jq -c .LastSession "$XDG_CONFIG_HOME/liascape/settings.json")"
stop_now
printf '{"Paths":["%s","%s","%s"],"Index":1,"Options":"","Shuffle":false,"IntervalSeconds":3,"History":["%s","%s"],"HistoryIndex":1,"TimerPaused":false,"TimerStopped":false,"RemainingMs":2000,"SwitchWhenVideoEnds":false,"WaitingForVideoEnd":false,"ItemPlayedMs":0,"PlayedSavedAtMs":0}' \
  "$A" "$Bc" "$C" "$A" "$Bc" > "$XDG_CONFIG_HOME/liascape/timed_state.json"
printf next > "$XDG_CONFIG_HOME/liascape/pending_action.txt"
backend_down; backend_up backend-legacy-files.log
post /action '{"name":"play"}' >/dev/null
waitfor 15000 eval '[ "$(curl -sf -m 5 "$U/current" | jq -r .path)" = "$D" ]'
lf_cur=$(curl -sf -m 5 "$U/current" | jq -r '.path // "none"'); lf_prog=$(pst)
[ "$lf_cur" = "$D" ] && [ -z "$lf_prog" ] && ok "a timed_state.json + pending_action.txt left at serve start are ignored: play → LastSession (d.mp4), no program" \
  || bad "legacy files at serve start: /current $(basename "$lf_cur") (want d.mp4, never the planted a/b/c), program $lf_prog"
[ "$(cat "$XDG_CONFIG_HOME/liascape/pending_action.txt" 2>/dev/null)" = next ] && [ -s "$XDG_CONFIG_HOME/liascape/timed_state.json" ] \
  && ok "…neither file read or consumed (both still as planted)" || bad "a planted legacy file was consumed: $(ls "$XDG_CONFIG_HOME/liascape" | grep -E '^(pending_action\.txt|timed_state\.json)$' | tr '\n' ' ')"
rm -f "$XDG_CONFIG_HOME/liascape/timed_state.json" "$XDG_CONFIG_HOME/liascape/pending_action.txt"
stop_now
kill "$WSP" 2>/dev/null; WSP=""
setting '.GlobalSwitchWhenVideoEnds = true | .GlobalIntervalSeconds = 0 | .GlobalPlaylistStart = "start_over" | .Volume = 100'

echo "== play-from keeps the playlist's transition settings (it used to rebuild them from rotation fields only)"
pf=$(jq -nc --arg a "$SV1" --arg b "$SV2" '{paths:[$a,$b], startIndex:1, settings:{order:1, overrideGlobalSettings:true,
  intervalSeconds:20, switchWhenVideoEnds:true, transitionEnabled:true,
  transitionEffectIds:["fade","wipeLeft"], transitionDurationMs:1234, transitionDurationMaxMs:0, transitionShuffle:false}}')
post /playlist/play-from "$pf" >/dev/null
pf_playing() { st=$(curl -sf -m 5 "$U/playlist/state") && { cur_is path "$SV1" || cur_is path "$SV2"; }; }   # the play-from is on screen
waitfor $WAIT pf_playing || bad "play-from: cur $(basename "$(cur path)") (want sv1/sv2)"
echo "$st" | jq -e '.settings.transitionEnabled == true and .settings.transitionDurationMs == 1234 and (.settings.transitionEffectIds == ["fade","wipeLeft"]) and .settings.transitionShuffle == false' >/dev/null \
  && ok "play-from kept transitionEnabled/effects/duration/shuffle in the current playlist state" \
  || bad "play-from dropped transition settings: $(echo "$st" | jq -c '.settings | {transitionEnabled, transitionEffectIds, transitionDurationMs, transitionShuffle}')"
echo "$st" | jq -e '.settings.order == 1' >/dev/null && ok "play-from kept the playlist's own order (shuffle) in the saved state" \
  || bad "play-from overwrote the saved order: $(echo "$st" | jq -c '.settings.order')"
stop_now

echo "== play-from a path listed twice: the program's items are a set, the chosen path still plays first"
# the program's first switch, not what shows now: its short clips move on by themselves
c0=$(ncur)
post /playlist/play-from "$(jq -nc --arg a "$SV1" --arg b "$SV2" '{paths:[$a,$a,$b], startIndex:2, settings:{order:0}}')" >/dev/null
waitfor $WAIT eval '[ "$(ncur)" -gt "$c0" ]'
[ "$(curs_after "$c0" | jq -c '.[0] | {p, r}')" = '{"p":"sv2.mp4","r":"play"}' ] && ok "play-from [sv1, sv1, sv2] at 2 → sv2 plays first" || bad "play-from at index 2 of [sv1, sv1, sv2]: program.current $(curs_after "$c0") (want sv2 first)"
stop_now

# A rotation's aligned (wait-for-video-end) switch waits for A's real end: A's remaining time moves with its CURRENT
# speed and stands still while the player is paused (the player re-derives its align deadline for both) — a bound
# fixed when it was armed gave up early: cancel + switch now, cutting A long before its end (and switching while paused).
aligned_corr() { ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq -r --arg p "$1" '[.events[] | select(.align=="end" and .path==$p)][-1].corr // empty'; }
armed_for() { ac=$(aligned_corr "$1"); [ -n "$ac" ]; }
nsched() { ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq '.events|length'; }
# `ac` handed off; to what — from its handoff event (B is a short clip whose own aligned switch starts
# ~0.3 s before ITS end, so reading `cur:*` after a slow poll could already show the next one)
handed_off() {
  local to
  to=$(ctl logs "{\"corr\":\"$ac\",\"kind_prefix\":\"transition.handoff\"}" | jq -r '.events[-1].to // empty')
  [ -n "$to" ] && cp=$(ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq -r --arg to "$to" '[.events[] | select(.to == $to)][-1].path // empty')
}
pyint() { python3 -c "print(int($1))"; }

echo "== aligned wait survives a speed drop (the wait follows A's current speed)"
# The window is MEASURED, not assumed: 9 s after the drop, but never later than 1 s before E1's own end
# at 0.5× — and never earlier than 5 s past E1's end at 4× (a bound read when armed: E1's remaining/4 + 2 s,
# + 3 s). A fixed 9 s overran E1's
# real end whenever the drop landed late under load (E1 at 8 s of 12 → at 0.5× it ends 8 s later).
tpos() { local v; v=$(cur time_pos); case "$v" in ''|null) echo "$1" ;; *) echo "$v" ;; esac; }
setting '.Speed = 4'
post /playlist/play "{\"paths\":[\"$E1\",\"$E2\"],\"settings\":{\"Order\":0}}" >/dev/null
ac=""; waitfor $WAIT armed_for "$E2"
p_arm=$(tpos 0); t_arm=$(ms_now)
ns0=$(nsched)
setting '.Speed = 0.5'
waitfor $WAIT cur_near speed 0.5 || bad "speed drop: E1 at $(cur speed)x"
p_drop=$(tpos 12); t_drop=$(ms_now)
t_min=$(pyint "$t_arm + (12 - $p_arm) / 4 * 1000 + 2000 + 3000")
t_max=$(pyint "$t_drop + (12 - $p_drop) / 0.5 * 1000 - 1000")
t_check=$(( t_drop + 9000 )); [ "$t_check" -gt "$t_max" ] && t_check=$t_max
echo "     armed at E1 ${p_arm} s, 0.5× from ${p_drop} s (+$(( t_drop - t_arm )) ms); looking at +$(( t_check - t_arm )) ms (old bound + 3 s: +$(( t_min - t_arm )), E1's end − 1 s: +$(( t_max - t_arm )))"
[ "$t_check" -ge "$t_min" ] || bad "speed drop: precondition — the drop landed too late (E1 at ${p_drop} s) to look past the old bound before E1's own end"
w=$(( t_check - $(ms_now) )); [ "$w" -gt 0 ] && sleep "$(python3 -c "print($w / 1000)")"
nc_=$(n_before transition.cancelled "$ac" "$t_check"); nh_=$(n_before transition.handoff "$ac" "$t_check")
nst_=$(n_before transition.started "$ac" "$t_check"); nn_=$(n_before transition.scheduled "" "$t_check" "$ns0")
[ -n "$ac" ] && [ "$nc_" = 0 ] && [ "$nh_" = 0 ] && [ "$nn_" = 0 ] \
  && ok "aligned switch $ac still waiting $(( t_check - t_drop )) ms after a 4x → 0.5x drop (no cancel, no new switch)" \
  || bad "speed drop: corr=$ac cancelled=$nc_ handoff=$nh_ new switches=$nn_ by +$(( t_check - t_arm )) ms"
# E1 on screen then = no effect had started from it (mid-effect `cur:*` is the incoming side) and nothing replaced it
[ "$nst_" = 0 ] && [ "$nn_" = 0 ] && ok "E1 still on screen (not cut before its end)" || bad "speed drop: $ac started=$nst_, new switches=$nn_ by +$(( t_check - t_arm )) ms — E1 was cut early"
setting '.Speed = 4'
cp=""; waitfor 20000 handed_off   # E1's rest at 4×: ≤ 3 s
[ "$(corr_has "$ac" handoff)" = 1 ] && [ "$cp" = "$E2" ] && ok "back at 4x: the same aligned switch handed off to E2 at E1's end" || bad "after 4x: handoff=$(corr_has "$ac" handoff) to $(basename "$cp")"
stop_now; setting '.Speed = 1'

echo "== aligned wait survives a long pause (no switch while paused, resumes at A's end)"
post /playlist/play "{\"paths\":[\"$P1\",\"$P2\"],\"settings\":{\"Order\":0}}" >/dev/null
ac=""; waitfor $WAIT armed_for "$P2"
post /pause '{}' >/dev/null
waitfor $WAIT paused_is true; p_pause=$(tpos "?")
ns0=$(nsched)
echo "     paused at P1 ${p_pause} s"
sleep 8   # > P1's remaining (< 4 s) + 2 s, from arming — nothing moves while paused
pp=$(playerPaused); nc_=$(corr_has "$ac" cancelled); nn_=$(( $(nsched) - ns0 )); cp=$(cur path)
[ "$pp" = true ] && [ -n "$ac" ] && [ "$nc_" = 0 ] && [ "$nn_" = 0 ] && [ "$cp" = "$P1" ] \
  && ok "8 s paused: aligned switch $ac still waiting, P1 on screen, no new switch" \
  || bad "long pause: paused=$pp corr=$ac cancelled=$nc_ new switches=$nn_ cur $(basename "$cp") (paused at P1 ${p_pause} s)"
post /pause '{}' >/dev/null
cp=""; waitfor 20000 handed_off   # P1's rest: < 4 s
[ "$(corr_has "$ac" handoff)" = 1 ] && [ "$cp" = "$P2" ] && ok "resumed: the same aligned switch handed off to P2 at P1's end" || bad "after resume: handoff=$(corr_has "$ac" handoff) to $(basename "$cp")"
stop_now

echo "== /preview mid-transition reaches the edited item's source only (never the other side)"
# The per-wallpaper modal drag-previews through /preview. Mid-effect `cur:*` is the INCOMING side, so a
# drag on the outgoing A without its path would land on B (and stay there: the persist that follows targets A by path).
# The fades below are 60 s (an 8 s one ran out under load before the last check: A gone → `null dB`);
# nothing here depends on the duration, and the `/stop` after each section ends it.
post /apply "{\"path\":\"$E1\"}" >/dev/null; waitfor $WAIT shows "$E1" || bad "/apply e1 → cur $(cur path)"
TBp=$(ctl transition "{\"outputs\":\"out:*\",\"to\":{\"path\":\"$E2\",\"loop\":true,\"gain.user\":0,\"speed\":1},\"effect_id\":\"fade\",\"duration_ms\":60000,\"align\":\"now\"}" | jq -r .to)
TAp=$(srcIdForPath "$E1")
sv() { ctl get "{\"path\":\"$1.$2\"}" | jq -r .value; }
running() { [ "$(ctl state | jq -r '.transitions[0].phase // empty')" = running ]; }
src_at() { near "$(sv "$1" gain.user)" "$2" && near "$(sv "$1" speed)" "$3"; }   # src_at <id> <dB> <speed>
waitfor $WAIT running && ok "fade $TAp → $TBp running" || bad "transition not running: $(ctl state | jq -c .transitions)"
post /preview "{\"volume\":20,\"speed\":1.5,\"paths\":[\"$E1\"]}" >/dev/null
waitfor $WAIT src_at "$TAp" "$g20" 1.5 && ok "A's drag moved A ($TAp: $(sv "$TAp" gain.user) dB, $(sv "$TAp" speed)x)" || bad "A's drag: A at $(sv "$TAp" gain.user) dB $(sv "$TAp" speed)x"
src_at "$TBp" 0 1 && ok "…and left B alone ($TBp: $(sv "$TBp" gain.user) dB, $(sv "$TBp" speed)x)" || bad "A's drag leaked into B: $(sv "$TBp" gain.user) dB $(sv "$TBp" speed)x"
g40=$(dB 40); b_at() { near "$(sv "$TBp" gain.user)" "$g40"; }
post /preview "{\"volume\":40,\"paths\":[\"$E2\"]}" >/dev/null
waitfor $WAIT b_at && near "$(sv "$TAp" gain.user)" "$g20" && ok "B's drag moved B only" || bad "B's drag: A $(sv "$TAp" gain.user) B $(sv "$TBp" gain.user)"
stop_now

echo "== global slider drag (/preview global): every source that follows the global moves, an overridden one never does"
# The Settings page's Volume/Speed sliders drag-preview through /preview {global:true} (no persist; the
# debounced /settings persists). Effective = override ?? global: mid-effect, A follows the global and
# B has its own override → only A moves (RED before: the request ignored `global` and moved `cur:*` = B).
setting '.Volume = 100 | .Speed = 1'
LG1=$(lib_import "$E1" "gee one")
LG2=$(lib_import "$E2" "gee two")
[ -f "$LG1" ] && [ -f "$LG2" ] || bad "import: '$LG1' '$LG2'"
post /library/volume "{\"path\":\"$LG2\",\"intValue\":30}" >/dev/null; post /library/speed "{\"path\":\"$LG2\",\"doubleValue\":0.8}" >/dev/null
post /apply "{\"path\":\"$LG1\"}" >/dev/null; waitfor $WAIT shows "$LG1" || bad "/apply gee one → cur $(cur path)"
TG2=$(ctl transition "{\"outputs\":\"out:*\",\"to\":{\"path\":\"$LG2\",\"loop\":true,\"gain.user\":$g30,\"speed\":0.8},\"effect_id\":\"fade\",\"duration_ms\":60000,\"align\":\"now\"}" | jq -r .to)
TG1=$(srcIdForPath "$LG1")
waitfor $WAIT running && ok "fade $TG1 → $TG2 (own override 30 / 0.8×) running" || bad "transition not running: $(ctl state | jq -c .transitions)"
g55=$(dB 55); g60=$(dB 60)
post /preview '{"volume":55,"speed":1.6,"global":true}' >/dev/null
waitfor $WAIT src_at "$TG1" "$g55" 1.6 && ok "the global drag moved A ($TG1: $(sv "$TG1" gain.user) dB, $(sv "$TG1" speed)x)" || bad "global drag: A at $(sv "$TG1" gain.user) dB $(sv "$TG1" speed)x"
src_at "$TG2" "$g30" 0.8 && ok "…and never the overridden B ($TG2: $(sv "$TG2" gain.user) dB, $(sv "$TG2" speed)x)" || bad "global drag moved the overridden B: $(sv "$TG2" gain.user) dB $(sv "$TG2" speed)x"
[ "$(curl -sf -m 5 "$U/settings" | jq .volume)" = 100 ] && ok "a preview doesn't persist (volume still 100)" || bad "preview persisted volume $(curl -sf -m 5 "$U/settings" | jq .volume)"
m_prev=$(post_ms /preview '{"volume":60,"global":true}')
[ "$m_prev" -lt 100 ] && ok "/preview global answers in ${m_prev} ms" || bad "/preview global took ${m_prev} ms"
a_at60() { near "$(sv "$TG1" gain.user)" "$g60"; }
waitfor $WAIT a_at60 && ok "a volume-only global drag keeps A's speed (1.6×: $(sv "$TG1" speed))" || bad "volume-only drag: A $(sv "$TG1" gain.user) dB"
near "$(sv "$TG1" speed)" 1.6 || bad "volume-only global drag moved A's speed: $(sv "$TG1" speed)"
stop_now

armed_only() { for _ in $(seq 1 80); do ctl state | jq -e '[.transitions[] | select(.phase != "done")] | length == 1 and .[0].phase == "waiting_start"' >/dev/null && return; sleep 0.1; done; echo "  note: no lone armed switch within 8 s: $(ctl state | jq -c '[.transitions[] | .phase]')"; }
echo "== a backend restart hands the playlist over without two timers (the app launched again, then its first window closed)"
# Two backends overlap when the app is launched while it runs (Electron takes no single-instance lock; the new
# backend binds another port) and the first window is closed after: the old backend runs its stop with a page open
# while the new one serves. Both see the player's program; were either to own the rotation again (arm its own aligned
# switch, re-load the program, stop on exit), the two would supersede each other's switches — a switch every few
# seconds, "cancelled:superseded → switching in N s". Started in that order, the overlap needs no timing: the old
# one stops in milliseconds (test-backend-stop.sh). A dev restart (dotnet watch, a pinned port) has no overlap: the
# new process can't bind before the old one exits — the restarts below.
post /playlist/play "{\"paths\":[\"$E1\",\"$E2\"],\"settings\":{\"Order\":0}}" >/dev/null
armed_only
# a page on the old backend (its window): prints the upgrade's status line, then how the socket ended
python3 - "${U##*:}" > "$T/ws.log" 2>&1 <<'PY' & WSP=$!
import socket, sys, base64, os, struct
port = int(sys.argv[1])   # the upgrade as ws_listen's (Host with the port, the token): else the guard refuses it
token = open(os.path.join(os.environ["XDG_CONFIG_HOME"], "liascape", "serve.token")).read().strip()
s = socket.create_connection(("127.0.0.1", port))
s.send(("GET /events?token=%s HTTP/1.1\r\nHost: 127.0.0.1:%d\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
        "Sec-WebSocket-Key: %s\r\nSec-WebSocket-Version: 13\r\n\r\n" % (token, port, base64.b64encode(os.urandom(16)).decode())).encode())
buf = b""
while b"\r\n\r\n" not in buf:
    d = s.recv(4096)
    if not d: break
    buf += d
head, _, buf = buf.partition(b"\r\n\r\n")
print(head.split(b"\r\n")[0].decode(), flush=True)
def need(n):
    global buf
    while len(buf) < n:
        d = s.recv(65536)
        if not d: raise EOFError
        buf += d
    out, buf = buf[:n], buf[n:]
    return out
s.settimeout(120)
try:
    while True:   # the backend's event frames until its close frame
        b0, b1 = need(2)
        n = b1 & 0x7f
        if n == 126: n = struct.unpack(">H", need(2))[0]
        elif n == 127: n = struct.unpack(">Q", need(8))[0]
        if b1 & 0x80: need(4)
        payload = need(n)
        if b0 & 0x0f == 8:
            print("close %d" % (struct.unpack(">H", payload[:2])[0] if len(payload) >= 2 else 0), flush=True)
            break
except (EOFError, OSError):
    print("ended without a close frame", flush=True)
PY
ws_up() { grep -q " 101 " "$T/ws.log"; }
waitfor $WAIT ws_up && ok "a page's WebSocket is open on the old backend (like its window)" || bad "WebSocket upgrade: $(cat "$T/ws.log")"
storms() { grep -c "→ switching in" "$XDG_CACHE_HOME/liascape/liascape-player-adapter.log" 2>/dev/null || true; }
new_backend_up() {   # $1 = the old port; sets U
  waitfor 60000 port_moved "$1" || bad "the new backend never wrote its port"
  U=http://127.0.0.1:$(cat "$XDG_CONFIG_HOME/liascape/serve.port")
  waitfor 30000 healthy || bad "the new backend never answered /health"
}
# The window that must hold exactly ONE advance (E1's end) is anchored on E1's own position, read with
# the baseline: it closes 6 s after E1's end (and ≥ 3 s after the new backend answered) — never later
# than 10 s after it, as E2 (12 s) starts its own effect at 11.7 s. A fixed 16 s after the new backend
# answered ran into E2's end whenever that start took seconds under load (2 handoffs, cur e1). The
# advance is then counted by event time up to the window's end (`tw`) — the reads after it are slow too.
e1_window() {   # $1 = when E1's position was read (ms), $2 = that position → sets tw
  local e1end up w
  e1end=$(pyint "$1 + (12 - $2) * 1000"); tw=$(( e1end + 6000 )); up=$(( $(ms_now) + 3000 ))
  [ "$tw" -lt "$up" ] && tw=$up
  [ "$tw" -le $(( e1end + 10000 )) ] || bad "precondition: the new backend answered $(( up - 3000 - e1end )) ms after E1's end — too late to see one advance before E2's"
  w=$(( tw - $(ms_now) )); [ "$w" -gt 0 ] && sleep "$(python3 -c "print($w / 1000)")"
}
one_advance() {   # exactly one handoff (after index h0) before tw, and it handed to E2
  dh=$(n_before transition.handoff "" "$tw" "$h0"); dto=$(handed_to_before "$h0" "$tw")
  [ "$dh" = 1 ] && [ "$dto" = "$E2" ]
}
# the play's own switch has handed off and only the next aligned one is armed (a baseline to count from)
st0=$(storms); nw0=$(nows); h0=$(handoffs); port0=$(cat "$XDG_CONFIG_HOME/liascape/serve.port"); pe=$(tpos 0); te=$(ms_now)
OLD1=$BP
"$DOTNET" "$DLL" serve > "$T/backend2.log" 2>&1 & BP=$!; BP_OLD="${BP_OLD:-} $OLD1"
new_backend_up "$port0"
# the overlap itself: when the new backend answers, the old one still serves on its own port with its page open
{ kill -0 "$OLD1" 2>/dev/null && command curl -sf -m 2 "http://127.0.0.1:$port0/health" >/dev/null && ! grep -q "^close\|^ended" "$T/ws.log"; } \
  && ok "two backends serve at once: the old one (:$port0, its page open) and the new one (:${U##*:})" \
  || bad "no overlap: the old backend (pid $OLD1, :$port0) no longer served when the new one answered — ws: $(tail -1 "$T/ws.log")"
term_alive=no; kill -0 "$OLD1" 2>/dev/null && term_alive=yes
kill -TERM "$OLD1" 2>/dev/null
old_gone() { ! kill -0 "$OLD1" 2>/dev/null; }
{ [ $term_alive = yes ] && waitfor 3000 old_gone && grep -q "^close 1001" "$T/ws.log" && healthy; } \
  && ok "the old backend stopped (its page closed with 1001) while the new one serves" \
  || bad "the old backend's stop beside the new one: alive at its TERM $term_alive, 3 s after $(kill -0 "$OLD1" 2>/dev/null && echo yes || echo no), ws: $(tail -1 "$T/ws.log"), new healthy: $(healthy && echo yes || echo no)"
e1_window "$te" "$pe"   # E1 (12 s) ends inside this window → exactly one aligned advance
[ "$(storms)" = "$st0" ] && ok "no switch storm across the restart" || bad "switch storm: $(( $(storms) - st0 )) failed/superseded aligned switches — $(grep "→ switching in" "$XDG_CACHE_HOME/liascape/liascape-player-adapter.log" | tail -3 | tr '\n' ' ')"
[ "$(nows)" = "$nw0" ] && ok "no immediate (align:now) switch during the handover" || bad "$(( $(nows) - nw0 )) align:now switches during the handover"
one_advance && ok "one advance at E1's end, E2 on screen" || bad "$dh handoffs, the last to $(basename "$dto")"
kill "$WSP" 2>/dev/null; WSP=""
stop_now

echo "== a backend restart keeps the item's play time (a maximum play time counts across it, the player played on)"
# max 7 s on e1 (12 s); the backend is stopped ~1.5 s in and a new one starts 2 s later: the switch still comes 7 s
# after e1 showed — not 7 s after the new backend (the play time restarted) nor 7 s of counted time (the gap lost)
setting '.GlobalMaxPlaySeconds = 7'
m0=$(tev_n)
post /playlist/play "{\"paths\":[\"$E1\",\"$E2\"],\"settings\":{\"Order\":0}}" >/dev/null
waitfor $WAIT cur_is path "$E1"; sleep 1.5
port0=$(cat "$XDG_CONFIG_HOME/liascape/serve.port"); old=$BP
kill -TERM "$BP"; BP_OLD="${BP_OLD:-} $BP"; for _ in $(seq 1 100); do kill -0 "$old" 2>/dev/null || break; sleep 0.1; done
sleep 2
BLOG=$T/backend-limits.log   # the running backend's log (the next section greps it)
"$DOTNET" "$DLL" serve > "$BLOG" 2>&1 & BP=$!
new_backend_up "$port0"; t_up=$(ms_now)
swr=none; waitfor 15000 sw_seen "$m0" "$E2"
echo "     the new backend answered $(( t_up - $(t0w) )) ms after e1 showed"
between "$(sw_field 1)" 6300 8200 && [ "$(sw_field 3)" = now ] && ok "max 7 s across a backend restart: advanced at +$(sw_field 1) ms of e1" || bad "max × backend restart: $swr (want align now at +6.3…8.2 s)"
setting '.GlobalMaxPlaySeconds = 0'; stop_now

echo "== …and a minimum play time (6 s on p1, a 4 s clip): it loops on across the restart and advances at its 2nd loop's end"
setting '.GlobalIntervalSeconds = 6'
m0=$(tev_n)
post /playlist/play "{\"paths\":[\"$P1\",\"$P2\"],\"settings\":{\"Order\":0}}" >/dev/null
waitfor $WAIT cur_is path "$P1"; sleep 1.5
port0=$(cat "$XDG_CONFIG_HOME/liascape/serve.port"); old=$BP
kill -TERM "$BP"; BP_OLD="${BP_OLD:-} $BP"; for _ in $(seq 1 100); do kill -0 "$old" 2>/dev/null || break; sleep 0.1; done
sleep 1
BLOG=$T/backend-limits2.log
"$DOTNET" "$DLL" serve > "$BLOG" 2>&1 & BP=$!
new_backend_up "$port0"; t_up=$(ms_now)
swr=none; waitfor 20000 sw_seen "$m0" "$P2"
echo "     the new backend answered $(( t_up - $(t0w) )) ms after p1 showed"
[ $(( t_up - $(t0w) )) -lt 3500 ] || bad "precondition: the new backend answered after p1's first loop ended"
between "$(sw_field 2)" 7200 8400 && [ "$(sw_field 3)" = end ] && ok "min 6 s across a backend restart: p1 advanced at its 2nd loop's end (handoff +$(sw_field 2) ms)" \
  || bad "min × backend restart: $swr (want a handoff at +7.2…8.4 s, align end)"
setting '.GlobalIntervalSeconds = 0'; stop_now

echo "== …and a scene's own time (separate timing for scenes, 6 s): counted across a backend restart"
setting '.AllowScenes = true | .GlobalSeparateSceneTiming = true | .GlobalSwitchScenesAfterSeconds = 6'
m0=$(tev_n)
post /playlist/play "{\"paths\":[\"$S1\",\"$E1\"],\"settings\":{\"Order\":0}}" >/dev/null
waitfor $WAIT scene_ready "$S1"; sleep 1.5
port0=$(cat "$XDG_CONFIG_HOME/liascape/serve.port"); old=$BP
kill -TERM "$BP"; BP_OLD="${BP_OLD:-} $BP"; for _ in $(seq 1 100); do kill -0 "$old" 2>/dev/null || break; sleep 0.1; done
sleep 1
BLOG=$T/backend-limits3.log
"$DOTNET" "$DLL" serve > "$BLOG" 2>&1 & BP=$!
new_backend_up "$port0"; t_up=$(ms_now)
swr=none; waitfor 20000 sw_seen "$m0" "$E1"
echo "     the new backend answered $(( t_up - $(t0w) )) ms after s1 showed"
between "$(sw_field 1)" 5300 7300 && [ "$(sw_field 3)" = now ] && ok "scenes after 6 s across a backend restart: s1 advanced at +$(sw_field 1) ms" \
  || bad "scene timing × backend restart: $swr (want align now at +5.3…7.3 s)"
setting '.GlobalSeparateSceneTiming = false | .GlobalSwitchScenesAfterSeconds = 1800 | .AllowScenes = false'; stop_now

echo "== a second backend started while the first runs: the player's program keeps the playlist (no backend timer)"
post /playlist/play "{\"paths\":[\"$E1\",\"$E2\"],\"settings\":{\"Order\":0}}" >/dev/null
armed_only
apis0=$(ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq '[.events[] | select(.origin=="api")] | length')
st0=$(storms); nw0=$(nows); h0=$(handoffs); port0=$(cat "$XDG_CONFIG_HOME/liascape/serve.port"); first=$BP; pe=$(tpos 0); te=$(ms_now)
"$DOTNET" "$DLL" serve > "$T/backend3.log" 2>&1 & BP=$!; BP_OLD="$BP_OLD $first"
new_backend_up "$port0"
e1_window "$te" "$pe"
[ "$(storms)" = "$st0" ] && [ "$(nows)" = "$nw0" ] && ok "two live backends: no storm, no immediate switch" || bad "two live backends: $(( $(storms) - st0 )) failed aligned switches, $(( $(nows) - nw0 )) align:now"
one_advance && ok "one advance at E1's end" || bad "$dh handoffs, the last to $(basename "$dto")"
# no backend ticks a rotation under liascape-player — neither one requested a switch (the program did)
apis1=$(ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq '[.events[] | select(.origin=="api")] | length')
[ "$apis1" = "$apis0" ] && ok "neither backend requested a switch (every one origin program)" || bad "$(( apis1 - apis0 )) backend (origin api) switches with two backends"
kill "$first" 2>/dev/null; for _ in $(seq 1 50); do kill -0 "$first" 2>/dev/null || break; sleep 0.1; done
stop_now

echo "== Phase 3 Task 9: the player outbox — what the backend stores, kept while it is away (a scene breaks, another learns its loudness)"
# The backend TERMed; the player alone (a fresh one, its loudness window 3 s) plays a scene that breaks and one that
# learns its loudness. A new backend drains the outbox when it subscribes: the index has both ≤ 2 s after, then acks.
S9=$LIB/workshop/900000009; S10=$LIB/workshop/900000010
mk_scene "$S9" '{"pattern":"solid","rgb":[0,255,0],"native":[640,360],"crash_after_ms":400}'
mk_scene "$S10" '{"pattern":"solid","rgb":[255,128,0],"native":[640,360],"has_audio":true,"tone_hz":1000,"tone_dbfs":-20}'
OB=$XDG_STATE_HOME/liascape/liascape-player/outbox.jsonl
obread() { ctl outbox.read '{"limit":2000}' 2>/dev/null; }
ob_n() { obread | jq --arg a "$S9" --arg b "$S10" '[.events[]? | select(.fields.path == $a or .fields.path == $b)] | length'; }
ob_empty() { obread | jq -e '.events | length == 0' >/dev/null; }
port0=$(cat "$XDG_CONFIG_HOME/liascape/serve.port"); old=$BP
kill -TERM "$BP"; BP_OLD="${BP_OLD:-} $BP"; for _ in $(seq 1 100); do kill -0 "$old" 2>/dev/null || break; sleep 0.1; done
kill -0 "$old" 2>/dev/null && bad "precondition: the backend outlived its TERM by 10 s"
restart_player 11 LIASCAPE_PLAYER_LOUDNESS_WINDOW_S=3
ctl transition "{\"outputs\":\"out:*\",\"to\":{\"kind\":\"scene\",\"path\":\"$S9\"}}" >/dev/null
s9_broke() { [ -n "$(ctl logs '{"kind_prefix":"source.broken","limit":1000}' | jq -r --arg p "$S9" '.events[] | select(.path==$p) | .id')" ]; }
waitfor 30000 s9_broke && ok "backend away: s9 broke (source.broken)" || bad "backend away: no source.broken for s9"
ctl transition "{\"outputs\":\"out:*\",\"to\":{\"kind\":\"scene\",\"path\":\"$S10\"}}" >/dev/null
s10_learned() { [ "$(ctl logs '{"kind_prefix":"scene.loudness","limit":1000}' | jq --arg p "$S10" '[.events[] | select(.path==$p)] | length')" -ge 1 ]; }
waitfor 15000 s10_learned && ok "backend away: s10 learned its loudness (scene.loudness)" || bad "backend away: no scene.loudness for s10"
ctl stop >/dev/null
nob=$(ob_n)
[ "${nob:-0}" -ge 2 ] && [ -s "$OB" ] && ok "…both kept in the player's outbox ($nob entries, $(grep -c . "$OB") lines in outbox.jsonl)" || bad "outbox: $nob entries for s9/s10: $(obread | head -c 400)"
jq -e '(."900000009".crashed // false | not) and (."900000010".loudnessI == null)' "$IDX" >/dev/null \
  && ok "…and nothing in the index yet (no backend)" || bad "index before the backend: $(jq -c '{s9: ."900000009", s10: ."900000010"}' "$IDX")"
drains0=$(grep -c "outbox: drained" "$XDG_CACHE_HOME/liascape/liascape-player-adapter.log" 2>/dev/null || true)
"$DOTNET" "$DLL" serve > "$T/backend-outbox.log" 2>&1 & BP=$!
new_backend_up "$port0"
drained() { [ "$(grep -c "outbox: drained" "$XDG_CACHE_HOME/liascape/liascape-player-adapter.log" 2>/dev/null || true)" -gt "${drains0:-0}" ]; }
waitfor 30000 drained || bad "the new backend never drained the outbox: $(tail -3 "$XDG_CACHE_HOME/liascape/liascape-player-adapter.log")"
dline=$(grep "outbox: drained" "$XDG_CACHE_HOME/liascape/liascape-player-adapter.log" | tail -1)
dms=$(printf '%s' "$dline" | sed -n 's/.* in \([0-9]*\) ms after subscribing.*/\1/p')
jq -e '."900000009".crashed == true' "$IDX" >/dev/null && [ -n "$(jq -r '."900000010".loudnessI // empty' "$IDX")" ] && [ -n "$dms" ] && [ "$dms" -le 2000 ] \
  && ok "drained on subscribing (${dms} ms): s9 crashed true, s10 loudnessI $(jq -r '."900000010".loudnessI' "$IDX") — ${dline#*] }" \
  || bad "after the drain (${dms:-?} ms): index $(jq -c '{s9: ."900000009".crashed, s10: ."900000010".loudnessI}' "$IDX"), log: $dline"
waitfor $WAIT ob_empty && ok "…acked: the outbox is empty" || bad "outbox after the drain: $(obread | head -c 400)"
waitfor $WAIT eval '[ ! -s "$OB" ]' && ok "…and outbox.jsonl compacted" || bad "outbox.jsonl after the ack: $(grep -c . "$OB") lines"
# with the backend listening, a live report is acked as it is handled (never kept for the next drain)
setting '.AllowScenes = true'
nl0=$(ctl logs '{"kind_prefix":"scene.loudness","limit":10000}' | jq '.events|length')
post /apply "{\"path\":\"$S10\"}" >/dev/null
waitfor 15000 eval '[ "$(ctl logs "{\"kind_prefix\":\"scene.loudness\",\"limit\":10000}" | jq ".events|length")" -gt "$nl0" ]' || bad "no live scene.loudness for s10"
lseq=$(ctl logs '{"kind_prefix":"scene.loudness","limit":10000}' | jq -r '.events[-1].outbox_seq // empty')
[ -n "$lseq" ] && waitfor $WAIT ob_empty && ok "a live scene.loudness (outbox_seq $lseq) is acked once handled: the outbox stays empty" || bad "live report: outbox_seq ${lseq:-none}, outbox $(obread | head -c 400)"
stop_now
setting '.AllowScenes = false'

echo "== a crash while an end-of-video switch is armed: A comes back where it was, the switch re-armed for A's end"
# The snapshot saved an armed align:end switch as its B — the restart showed B at once, cutting A's rest — and
# the backend's wait ended "failed:player restarted" → its fallback switched NOW (align:now) after a 1 s back-off.
newcomp() { c=$(comp_pid); [ -n "$c" ] && [ "$c" != "$1" ]; }
snap_after() { [ "$(jq -r '.saved_unix_ms // 0' "$SNAP" 2>/dev/null)" -gt "$1" ]; }
post /playlist/play "{\"paths\":[\"$E1\",\"$E2\"],\"settings\":{\"Order\":0}}" >/dev/null
waitfor $WAIT cur_is path "$E1" || bad "/playlist/play e1 → cur $(cur path)"
armed_only; ta=$(ms_now)
waitfor $WAIT snap_after "$ta" || bad "precondition: no snapshot saved after the end-of-video switch was armed"
p0=$(tpos 0); oldCP=$CP; kill -9 "$CP"
waitfor $WAIT newcomp "$oldCP" || bad "no new compositor after killing $oldCP"; CP=$(comp_pid)
waitfor $WAIT cur_is ready true   # a restored source reads its position once it plays again
cp1=$(cur path); p1=$(tpos -1)   # the restarted player's own log starts empty: every event below is after the crash
[ "$cp1" = "$E1" ] && near "$p1" "$p0" 2.6 && ok "e1 back after the crash at ${p1} s (was ${p0} s), not e2" || bad "after the crash: cur $(basename "$cp1") at $p1 s (e1 was at $p0 s)"
waitfor $WAIT armed_for "$E2" && ok "the switch to e2 is re-armed for e1's end ($ac)" || bad "no aligned switch to e2 on the restarted player"
[ "$(nows)" = 0 ] && ok "no immediate (align:now) switch after the crash" || bad "$(nows) align:now switch(es) after the crash (the armed one fired early)"
waitfor 20000 handed_more 0; waitfor $WAIT shows "$E2"
nh=$(handoffs); [ "$nh" = 1 ] && [ "$(cur path)" = "$E2" ] && [ "$(nows)" = 0 ] && ok "one handoff to e2 at e1's end" || bad "after e1's end: $nh handoffs, cur $(basename "$(cur path)"), $(nows) align:now"
stop_now

echo "== a crash whose snapshot lags the last switch (an fsync under I/O load): the backend puts back what it switched to"
# Every snapshot write takes 4 s here (LIASCAPE_PLAYER_TEST_SNAPSHOT_WRITE_MS — what an fsync took under load): a crash
# right after a switch restores the wallpaper before it. The settings re-apply alone never carries the wallpaper — the
# screen would keep a, while the backend (and every UI) says c.
restart_player 4 LIASCAPE_PLAYER_TEST_SNAPSHOT_WRITE_MS=4000
snap_shows() { jq -e --arg p "$1" '[.outputs[].content as $k | .sources[$k].path] | length > 0 and all(. == $p)' "$SNAP" >/dev/null 2>&1; }
post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT shows "$A" || bad "/apply a → cur $(cur path)"
waitfor 20000 snap_shows "$A" || bad "precondition: the snapshot never showed a"
post /apply "{\"path\":\"$C\"}" >/dev/null; waitfor $WAIT shows "$C" || bad "/apply c → cur $(cur path)"
snap_shows "$A" && ok "precondition: the snapshot still shows a (its write lags the switch to c)" || bad "precondition: the snapshot caught up with c already"
oldCP=$CP; kill -9 "$CP"
waitfor $WAIT newcomp "$oldCP" || bad "no new compositor after killing $oldCP"; CP=$(comp_pid)
waitfor $WAIT shows "$C" && ok "c on screen after the restart (the snapshot brought back a)" || bad "after the restart: cur $(basename "$(cur path)") — the backend last switched to c"
[ "$(curl -sf -m 5 "$U/current" | jq -r .path)" = "$C" ] && ok "/current says c" || bad "/current $(curl -sf -m 5 "$U/current" | jq -c .)"
stop_now

echo "== a rebuilt player binary: the backend restarts the player onto it, keeping what it shows"
# The player outlives the backend on purpose, so a rebuild/reinstall never reached a running one: fixes
# "persisted" for hours. Here: a new file at the backend's binary path (cp + mv = a new inode, like cargo/nix).
# Every snapshot write of the old player takes 4 s (an fsync under I/O load): its clean quit — the pause's write
# still in flight, then the final snapshot — takes seconds. The upgrade waited 1.5 s, SIGTERMed, SIGKILLed at 3 s
# (killing the final snapshot: the new player restored an older one) and then gave up on the new one after 3 s.
restart_player 5 LIASCAPE_PLAYER_TEST_SNAPSHOT_WRITE_MS=4000
kills() { grep -cE "did not quit|ignored SIGTERM" "$XDG_CACHE_HOME/liascape/liascape-player-adapter.log" 2>/dev/null || true; }
post /apply "{\"path\":\"$D\"}" >/dev/null; waitfor $WAIT shows "$D" || bad "/apply d → cur $(cur path)"
post /pause '{}' >/dev/null; waitfor $WAIT paused_is true || bad "/pause → player.paused $(playerPaused)"
CP0=$(comp_pid); SP0=$(sup_pid); k0=$(kills)
curl -sf -m 5 "$U/player-engine" | jq -e '.running.stale == null' >/dev/null && ok "/player-engine: running player current" || bad "stale before the rebuild: $(curl -sf -m 5 "$U/player-engine" | jq -c .running)"
rebuild
waitfor 60000 newcomp "$CP0"   # ≤ the 10 s check + 2 s settle + the old player's slow quit (≤ 2 writes of 4 s)
CP=$(comp_pid); SP=$(sup_pid)
[ -n "$CP" ] && [ "$CP" != "$CP0" ] && [ -n "$SP" ] && [ "$SP" != "$SP0" ] && ok "idle player upgraded: compositor $CP0 → $CP, supervisor $SP0 → $SP" || bad "no upgrade: compositor $CP0 → $CP, supervisor $SP0 → $SP"
[ "$(readlink "/proc/$CP/exe")" = "$T/bin/liascape-player" ] && ok "it runs the new build" || bad "it runs $(readlink "/proc/$CP/exe")"
[ "$(cur path)" = "$D" ] && [ "$(playerPaused)" = true ] && ok "same wallpaper, still paused" || bad "after the upgrade: cur $(basename "$(cur path)") paused=$(playerPaused)"
[ "$(ctl logs '{"kind_prefix":"snapshot.restored"}' | jq '.events|length')" -ge 1 ] && ok "restored from its snapshot" || bad "no snapshot.restored on the new player"
[ "$(kills)" = "$k0" ] && ok "the old player's slow clean quit was waited for (never signalled)" || bad "the upgrade signalled the quitting player: $(grep -E "did not quit|ignored SIGTERM" "$XDG_CACHE_HOME/liascape/liascape-player-adapter.log" | tail -2 | tr '\n' ' ')"
sa=$([ -n "$SP" ] && tr '\0' ' ' < "/proc/$SP/cmdline" 2>/dev/null)
case "$sa" in *"serve --headless --outputs 640x360@60,320x180@60 --clock real --ao null --restore"*) ok "the new player got the old one's arguments + --restore" ;; *) bad "the new supervisor runs: $sa" ;; esac
curl -sf -m 5 "$U/player-engine" | jq -e '.running.stale == null' >/dev/null && ok "/player-engine: current again" || bad "still stale: $(curl -sf -m 5 "$U/player-engine" | jq -c .running)"
post /pause '{}' >/dev/null
stop_now

echo "== …not mid-transition: a switch made while one runs leaves the stale player to the quiet check"
post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT shows "$A" || bad "precondition: /apply a → cur $(basename "$(cur path)")"
setting '.GlobalTransitionEnabled = true | .GlobalTransitionEffectIds = ["fade"] | .GlobalTransitionDurationMs = 8000 | .GlobalTransitionDurationMaxMs = 0'
running_tr() { ctl state | jq -e '[.transitions[]? | select(.phase == "running")] | length > 0' >/dev/null; }
rebuild_prep
post /apply "{\"path\":\"$C\"}" >/dev/null; waitfor $WAIT running_tr || bad "precondition: no transition running after /apply c: $(ctl state | jq -c '[.transitions[]? | .phase]')"
rebuild_commit; CP0=$(comp_pid)
sleep 2.5   # past the 2 s a new copy settles before it's compared: the player reads as stale from here
running_tr || bad "precondition: the transition to c ended before the stale check — this proved nothing"
n0=$(nsch); post /apply "{\"path\":\"$D\"}" >/dev/null
waitfor $WAIT eval '[ -n "$(corr_to "$D" "$n0" now)" ]' || bad "precondition: the switch to d was never requested"
c=$(comp_pid)
[ -n "$c" ] && [ "$c" = "$CP0" ] && ok "a switch while a transition runs: no upgrade then (compositor $CP0)" || bad "upgraded mid-transition: compositor $CP0 → $c"
waitfor 60000 newcomp "$CP0" && ok "…the quiet check upgraded it afterwards (compositor $CP0 → $(comp_pid))" || bad "never upgraded after the transitions ended: compositor $(comp_pid)"
waitfor $WAIT shows "$D" && ok "…d on screen after the upgrade" || bad "after the deferred upgrade: cur $(basename "$(cur path)")"
SP=$(sup_pid); CP=$(comp_pid)
setting '.GlobalTransitionDurationMs = 300'
stop_now

echo "== …never across an armed end-of-video switch: an advance-on-end playlist upgrades at its next switch"
# armed for THIS play: an aligned switch to E2 scheduled after it (earlier sections armed E2 too — a
# stale corr returned at once and the window below was timed from before LU even started)
armed_new() { ac=$(ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq -r --arg p "$1" --argjson n "$2" '[.events[$n:][] | select(.align=="end" and .path==$p)][-1].corr // empty'); [ -n "$ac" ]; }
# The check needs the binary stale ≥ 15 s (the 10 s check ran past the 2 s settle) while LU is still armed, so
# LU's position at the rebuild bounds it. Under load it was 13 s once ("stale only 5 s"): the copy (128 MB),
# a slow /playlist/play and the reads between them all ran before the position read. Now the copy is made
# first, the stale moment is the mv right after ONE position read, and LU is 30 s (≤ 13 s in is enough).
rebuild_prep; ns_l1=$(nsched)
post /playlist/play "{\"paths\":[\"$LU\",\"$E2\"],\"settings\":{\"Order\":0}}" >/dev/null
ac=""; waitfor $WAIT armed_new "$E2" "$ns_l1" || bad "armed upgrade: precondition — no aligned switch to E2 armed after /playlist/play"
CP0=$(comp_pid); st0=$(storms); nw0=$(nows)
p_r=$(tpos 0); t_r=$(ms_now); rebuild_commit
# Look when LU is at 28 s of its 30 (~1.7 s before its aligned effect starts), timed from ONE position read:
# polling time_pos with a python spawn per poll missed that window under load (the poll outlasted it;
# mid-effect `cur:*` is already E2).
t_check=$(pyint "$t_r + (28 - $p_r) * 1000"); w=$(( t_check - $(ms_now) )); [ "$w" -gt 0 ] && sleep "$(python3 -c "print($w / 1000)")"
c=$(comp_pid); cp=$(cur path); n=$(nows); tp=$(tpos "?"); stale=$(( ($(ms_now) - t_r) / 1000 ))
[ "$stale" -ge 15 ] || bad "armed upgrade: precondition — stale only $stale s at the check (LU at $p_r s at the rebuild)"
[ "$c" = "$CP0" ] && [ "$cp" = "$LU" ] && [ "$n" = "$nw0" ] && ok "armed for LU's end: not upgraded (LU at $tp s, stale $stale s)" || bad "upgraded or switched while armed: compositor $CP0 → $c, cur $(basename "$cp"), $(( n - nw0 )) align:now (LU at $tp s)"
new_comp() { c=$(comp_pid); [ -n "$c" ] && [ "$c" != "$CP0" ]; }
waitfor 30000 new_comp   # LU's end (≤ 2 s) + the upgrade (quit + start, seconds under load)
CP=$(comp_pid); SP=$(sup_pid)
[ -n "$CP" ] && [ "$CP" != "$CP0" ] && [ "$(cur path)" = "$E2" ] && ok "upgraded at the switch: E2 on screen, compositor $CP0 → $CP" || bad "after LU's end: compositor $CP0 → $CP, cur $(basename "$(cur path)")"
waitfor $WAIT armed_for "$LU"
[ -n "$(aligned_corr "$LU")" ] && [ "$(storms)" = "$st0" ] && [ "$(nows)" = 0 ] && ok "the next end-of-video switch is armed on the new player, no storm" || bad "after the upgrade: armed=$(aligned_corr "$LU") storms=$(( $(storms) - st0 )) now-switches=$(nows)"
stop_now

echo "== the player gone (its supervisor killed): the next switch starts it again with the supervisor's own arguments"
# A failed upgrade (or any player that went away) fell back to a plain `serve` at the next switch — without the
# running one's --headless / --outputs / --socket (here: no Wayland, so it never came up) and without --restore.
gone() { ! kill -0 "$1" 2>/dev/null; }
post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT shows "$A" || bad "/apply a → cur $(cur path)"
oldSP=$SP; oldCP=$CP; kill -9 "$SP"
waitfor 30000 gone "$oldCP" || bad "the compositor $oldCP outlived its killed supervisor by 30 s"
post /apply "{\"path\":\"$C\"}" >/dev/null
waitfor 20000 shows "$C" && ok "the next switch started the player again: c on screen" || bad "after the player was gone: cur $(basename "$(cur path)"), /player-engine $(curl -sf -m 5 "$U/player-engine" | jq -c '{reason}')"
SP=$(sup_pid); CP=$(comp_pid)
sa=$([ -n "$SP" ] && tr '\0' ' ' < "/proc/$SP/cmdline" 2>/dev/null)
case "$sa" in *"serve --headless --outputs 640x360@60,320x180@60 --clock real --ao null --restore --switch-follows out:*"*) ok "started with the gone supervisor's arguments + --restore, for this switch" ;; *) bad "the new supervisor ($SP) runs: $sa" ;; esac
stop_now

echo "== Phase 3 Task 10: pause when covered / when the playlist starts again / while no monitor shows it — live on the player, re-applied onto a fresh one"
# Three settings the player holds: `player.pause_when_covered` (the cover rule), `prog:main.start_mode` (read at the next
# start only) and `prog:main.while_parked`. Each /settings change is one coalescible set; the current play is untouched.
# A fresh player process (not restored: its own defaults — off / start_over / rotate) gets the backend's values back.
pcov() { ctl get '{"path":"player.pause_when_covered"}' | jq -r .value; }
pcov_is() { [ "$(pcov)" = "$1" ]; }
setting '.globalSwitchWhenVideoEnds = false | .globalIntervalSeconds = 600 | .globalMaxPlaySeconds = 0 | .globalSeparateSceneTiming = false | .pauseWhenCovered = "fullscreen" | .globalPlaylistStart = "resume" | .rotateWhileParked = false'
post /playlist/state '{"videoPaths":[],"settings":{"order":0,"overrideGlobalSettings":false},"name":null}' >/dev/null
stop_now
restart_player 10
post /playlist/play "{\"paths\":[\"$A\",\"$Bc\",\"$C\"],\"settings\":{\"order\":0}}" >/dev/null
waitfor $WAIT pcov_is fullscreen && ok "a fresh player (not restored) gets player.pause_when_covered = fullscreen re-applied" || bad "fresh player: pause_when_covered $(pcov), want fullscreen"
waitfor $WAIT prog_is start_mode '"resume"' && waitfor $WAIT prog_is while_parked '"hold"' && ok "…and its new program starts with start_mode resume, while_parked hold" || bad "fresh program: start_mode $(prog start_mode), while_parked $(prog while_parked)"
waitfor $WAIT eval '[ "$(cur path)" = "$A" ]' || bad "play [a, b, c] → cur $(basename "$(cur path)")"
n10=$(nsched_all); pl10=$(pplayed); c10=$(ncur)
setting '.pauseWhenCovered = "maximized"'
waitfor $WAIT pcov_is maximized && ok "PauseWhenCovered maximized → player.pause_when_covered maximized live" || bad "pause_when_covered $(pcov), want maximized"
setting '.pauseWhenCovered = "off"'
waitfor $WAIT pcov_is off && ok "…off → off" || bad "pause_when_covered $(pcov), want off"
setting '.pauseWhenCovered = "maximized" | .globalPlaylistStart = "start_over"'
waitfor $WAIT prog_is start_mode '"start_over"' && ok "GlobalPlaylistStart start_over → prog:main.start_mode start_over live" || bad "start_mode $(prog start_mode)"
setting '.rotateWhileParked = true'
waitfor $WAIT prog_is while_parked '"rotate"' && ok "RotateWhileParked true → prog:main.while_parked rotate live" || bad "while_parked $(prog while_parked)"
setting '.globalPlaylistStart = "resume" | .rotateWhileParked = false'
waitfor $WAIT prog_is start_mode '"resume"' && waitfor $WAIT prog_is while_parked '"hold"' && ok "…and back (resume, hold)" || bad "start_mode $(prog start_mode), while_parked $(prog while_parked)"
[ "$(nsched_all)" = "$n10" ] && [ "$(ncur)" = "$c10" ] && [ "$(cur path)" = "$A" ] && ge "$(pplayed)" "$pl10" && [ "$(playerPaused)" = false ] \
  && ok "none of it touched the play (no switch scheduled, still a.mp4, played_ms $pl10 → $(pplayed), not paused)" \
  || bad "the settings disturbed the play: scheduled $n10 → $(nsched_all), program.current $c10 → $(ncur), cur $(basename "$(cur path)"), played_ms $pl10 → $(pplayed), paused $(playerPaused)"
# a playlist that overrides carries its own start; a fresh program is created from the effective one
post /playlist/state "{\"videoPaths\":[\"$A\",\"$Bc\",\"$C\"],\"settings\":{\"order\":0,\"overrideGlobalSettings\":true,\"playlistStart\":\"start_over\",\"intervalSeconds\":600,\"switchWhenVideoEnds\":false,\"separateSceneTiming\":false},\"name\":null}" >/dev/null
waitfor $WAIT prog_is start_mode '"start_over"' && ok "a playlist that overrides: its own start_over beats the global resume" || bad "override: start_mode $(prog start_mode)"
stop_now
post /playlist/play "{\"paths\":[\"$A\",\"$Bc\"],\"settings\":{\"order\":0,\"overrideGlobalSettings\":true,\"playlistStart\":\"start_over\",\"intervalSeconds\":600,\"switchWhenVideoEnds\":false,\"separateSceneTiming\":false}}" >/dev/null
waitfor $WAIT prog_is start_mode '"start_over"' && ok "…and a program created for it starts with start_over (the global is resume)" || bad "created for an overriding playlist: start_mode $(prog start_mode)"
stop_now
post /playlist/state '{"videoPaths":[],"settings":{"order":0,"overrideGlobalSettings":false},"name":null}' >/dev/null
setting '.pauseWhenCovered = "maximized" | .globalPlaylistStart = "start_over" | .rotateWhileParked = true | .globalSwitchWhenVideoEnds = true | .globalIntervalSeconds = 0'

echo "== Phase 3 Task 8: the app closed — the player rotates alone, no timer/restart daemon; the CLI drives the player itself"
# Under liascape-player the backend starts no timer-daemon / restart-daemon and owns no timer: the player's program
# rotates with no backend at all, a keybind with no app sends the program verb straight to the player, and
# `liascape restore` starts the player with its snapshot as a session start (`serve --restore --session-start`).
# every process running this run's private backend DLL (the backend, a daemon it spawned, a CLI) — by /proc cmdline,
# never `pgrep -f` (the owner's own backend runs on this machine); grep's own argv (the pattern) is not one
our_cmds() {
  local f a0
  for f in $(grep -laF -- "$DLL" /proc/[0-9]*/cmdline 2>/dev/null); do
    a0=$(tr '\0' '\n' < "$f" 2>/dev/null | head -1)
    case "$a0" in *dotnet*|*liascape-backend*) tr '\0' ' ' < "$f" 2>/dev/null; echo ;; esac
  done
}
legacy_daemons() { our_cmds | grep -E 'timer-daemon|restart-daemon'; }
set_file() { jq "$1" "$XDG_CONFIG_HOME/liascape/settings.json" > "$T/sf.json" && mv "$T/sf.json" "$XDG_CONFIG_HOME/liascape/settings.json"; }   # the app is closed: its settings file
base() { basename "$1"; }
at_cur() { [ "$(last_cur | jq -r .p)" = "$1" ] && settled; }   # the program's last switch is to $1 (a basename) and done
: > "$HB/spawned.log"   # what the CLI asks the shim (above) from here on
first_cur() { ctl logs '{"kind_prefix":"program.current","limit":10000}' | jq -c '.events[0] // {} | {p: ((.path // "") | split("/") | .[-1]), r: .reason, resumed}'; }

# 11 still images (they never end): a timer moves them, else only a user switch
NI=(); for i in $(seq 0 10); do f=$T/n$i.png
  ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=0x$(printf '%02x%02x40' $((i * 20)) $((255 - i * 20))):size=64x36" -frames:v 1 "$f"; NI+=("$f"); done
NIJ=$(printf '%s\n' "${NI[@]}" | jq -R . | jq -sc .)
setting '.GlobalSwitchWhenVideoEnds = false | .GlobalIntervalSeconds = 3 | .GlobalMaxPlaySeconds = 0 | .GlobalSeparateSceneTiming = false | .GlobalPlaylistStart = "start_over" | .Volume = 50 | .NormalizeAudio = false | .GlobalTransitionEnabled = true | .GlobalTransitionEffectIds = ["fade"] | .GlobalTransitionDurationMs = 300 | .TransitionMethod = "full-live" | .AutoMute = false'
post /playlist/state "{\"videoPaths\":$NIJ,\"settings\":{\"order\":0},\"name\":null}" >/dev/null
post /playlist/play "{\"paths\":$NIJ,\"settings\":{\"order\":0}}" >/dev/null
waitfor $WAIT eval '[ -n "$(pst)" ]' || bad "precondition: no prog:main after /playlist/play"
backend_down
c0=$(ncur); sleep 10; n=$(( $(ncur) - c0 )); procs=$(our_cmds)
[ "$n" -ge 2 ] && [ -z "$procs" ] && ok "app closed: the program rotates on its own ($n program.current in 10 s, no backend process)" || bad "app closed: $n program.current in 10 s, this run's processes: $procs"
[ -z "$(legacy_daemons)" ] && ok "app closed: no timer-daemon / restart-daemon" || bad "legacy daemons: $(legacy_daemons)"

# Review Focus 1: 10 × `liascape next` at once (each its own process, no backend) → ten items on, ≤ 2 playing sources
# (a source is shared by every output it shows on) at every 100 ms sample, every superseded B gone
ctl set '{"path":"prog:main.interval_ms","value":600000}' >/dev/null   # only the storm moves it now
waitfor $WAIT settled
p0=$(pst | jq -r .path); i0=-1; for i in "${!NI[@]}"; do [ "${NI[$i]}" = "$p0" ] && i0=$i; done
want=${NI[$(( (i0 + 10) % 11 ))]}
echo 0 > "$T/storm-max"
( mx=0; while [ ! -e "$T/storm-done" ]; do
    n=$(ctl probe '{"name":"sources"}' 2>/dev/null | jq '[.sources[] | select(.effective_paused == false and ((.gains.anticlick // 0) > -90))] | length')
    [ -n "$n" ] && [ "$n" -gt "$mx" ] && { mx=$n; echo "$mx" > "$T/storm-max"; }; sleep 0.1; done ) & SMP=$!
c1=$(ncur); pids=""
for _ in $(seq 1 10); do cli next & pids="$pids $!"; done
for p in $pids; do wait "$p"; done
waitfor $WAIT eval '[ "$(pst | jq -r .path)" = "$want" ] && settled'
sleep 0.5; touch "$T/storm-done"; wait "$SMP" 2>/dev/null; SMP=""
lp=$(pst | jq -r .path); mx=$(cat "$T/storm-max"); srcp=$(ctl probe '{"name":"sources"}' | jq -c '[.sources[].path] | unique')
[ "$i0" -ge 0 ] && [ "$lp" = "$want" ] && ok "CLI storm, no backend: 10 × next → ten items on ($(base "$p0") → $(base "$lp"))" || bad "CLI storm: $(base "$p0") (index $i0) → $(base "$lp"), want $(base "$want"); $(( $(ncur) - c1 )) program.current; $(tail -3 "$T/cli.log" | tr '\n' ' ')"
[ "$mx" -le 2 ] && ok "CLI storm: at most $mx playing sources at any sample" || bad "CLI storm: $mx playing sources at once"
[ "$srcp" = "$(jq -nc --arg p "$want" '[$p]')" ] && ok "CLI storm: every superseded B destroyed (only $(base "$want") left)" || bad "CLI storm: sources left $srcp"

# A backend started again (the app reopened): what it reports is the program's at once, and it switches nothing itself
m0=$(nsched_all)
backend_up backend-t8a.log
cur_is_prog() { [ "$(curl -sf -m 2 "$U/current" | jq -r .path)" = "$(prog path | jq -r .)" ]; }
waitfor 1000 cur_is_prog && ok "app reopened: /current = prog:main.path within 1 s" || bad "app reopened: /current $(curl -sf -m 2 "$U/current" | jq -c '{path, timed}'), prog:main.path $(prog path)"
sleep 5
[ "$(api_after "$m0")" = 0 ] && ok "app reopened: no backend switch (origin api) within 5 s" || bad "app reopened: $(api_after "$m0") switches not from the program"

# Every keybind with the app closed reaches the player: an item with its own volume plays (QB, 30 %), the timer is off
setting '.GlobalIntervalSeconds = 60 | .Volume = 50 | .VolumeKeyTarget = "auto"'
post /library/volume "{\"path\":\"$QB\",\"intValue\":30}" >/dev/null
PQ="[\"$QA\",\"$QB\",\"$L1\"]"
post /playlist/state "{\"videoPaths\":$PQ,\"settings\":{\"order\":0},\"name\":null}" >/dev/null
post /playlist/play-from "{\"paths\":$PQ,\"startIndex\":1,\"settings\":{\"order\":0}}" >/dev/null
waitfor $WAIT at_cur "$(base "$QB")" || bad "precondition: play-from QB → $(last_cur)"
backend_down
cli volume up
waitfor $WAIT eval 'near "$(item_props "$QB" | jq -r ".\"gain.user\" // 99")" "$(dB 35)" 0.01' && ok "CLI volume up on an item with its own volume → its props gain.user $(item_props "$QB" | jq -r '."gain.user"') (35 %)" || bad "CLI volume up × override: qb props $(item_props "$QB"), $(tail -2 "$T/cli.log" | tr '\n' ' ')"
cli next; waitfor $WAIT at_cur "$(base "$L1")" && ok "CLI next → $(base "$L1") (reason $(last_cur | jq -r .r))" || bad "CLI next → $(last_cur)"
cli volume up
waitfor $WAIT eval 'near "$(prog defaults | jq -r ".\"gain.user\"")" "$(dB 55)" 0.01' && ok "CLI volume up on the global → prog:main.defaults gain.user $(prog defaults | jq -r '."gain.user"') (55 %)" || bad "CLI volume up × global: defaults $(prog defaults | jq -c '{"gain.user"}')"
cli previous; waitfor $WAIT eval '[ "$(last_cur | jq -c "{p, r}")" = "{\"p\":\"$(base "$QB")\",\"r\":\"prev\"}" ] && settled' && ok "CLI previous → back to $(base "$QB")" || bad "CLI previous → $(last_cur)"
c2=$(ncur); cli random; waitfor $WAIT eval '[ "$(ncur)" -gt "$c2" ] && settled'
[ "$(last_cur | jq -r .r)" = random ] && [ "$(last_cur | jq -r .p)" != "$(base "$QB")" ] && ok "CLI random → $(last_cur | jq -r .p)" || bad "CLI random → $(last_cur)"
cli toggle-pause; waitfor $WAIT paused_is true && ok "CLI toggle-pause → player.paused" || bad "CLI toggle-pause → $(playerPaused)"
cli toggle-pause; waitfor $WAIT paused_is false && ok "CLI toggle-pause again → playing" || bad "CLI toggle-pause again → $(playerPaused)"
c3=$(ncur); cli play; sleep 1
[ "$(ncur)" = "$c3" ] && [ -n "$(pst)" ] && ok "CLI play while the program plays → nothing" || bad "CLI play while playing: $(curs_after "$c3")"
cli stop; waitfor $WAIT eval 'nothing_shown && [ -z "$(pst)" ]' && ok "CLI stop → nothing shown, no program" || bad "CLI stop: cur $(cur path), program $(pst)"
c4=$(ncur); cli play; waitfor $WAIT eval '[ "$(ncur)" -gt "$c4" ]'
[ "$(curs_after "$c4" | jq -c '.[0]')" = "{\"p\":\"$(base "$QA")\",\"r\":\"play\",\"resumed\":false}" ] && ok "start over: CLI stop → play → LastSession from item 1 ($(base "$QA"))" || bad "start over × stop → play: $(curs_after "$c4")"
cli toggle-play; waitfor $WAIT eval 'nothing_shown && [ -z "$(pst)" ]' && ok "CLI toggle-play while playing → stopped" || bad "CLI toggle-play → cur $(cur path), program $(pst)"
c5=$(ncur); cli toggle-play; waitfor $WAIT eval '[ "$(ncur)" -gt "$c5" ]' && [ "$(curs_after "$c5" | jq -r '.[0].r')" = play ] && ok "CLI toggle-play while stopped → the program plays ($(curs_after "$c5" | jq -r '.[0].p'))" || bad "CLI toggle-play while stopped: $(curs_after "$c5")"
set_file '.GlobalPlaylistStart = "resume"'
waitfor $WAIT settled; cli next; waitfor $WAIT at_cur "$(base "$QB")" || bad "precondition: next → $(last_cur)"
cli stop; waitfor $WAIT nothing_shown
c6=$(ncur); cli play; waitfor $WAIT eval '[ "$(ncur)" -gt "$c6" ]'
[ "$(curs_after "$c6" | jq -c '.[0] | {p, resumed}')" = "{\"p\":\"$(base "$QB")\",\"resumed\":true}" ] && ok "resume: CLI stop → play → its resume point ($(base "$QB"))" || bad "resume × stop → play: $(curs_after "$c6")"

# `liascape restore` (boot): the player is started with `--restore --session-start`; the player applies the start mode
set_file '.GlobalPlaylistStart = "start_over"'
cli stop; waitfor $WAIT nothing_shown; cli play; waitfor $WAIT at_cur "$(base "$QA")" || bad "precondition: play → $(last_cur)"
cli next; waitfor $WAIT at_cur "$(base "$QB")" || bad "precondition: next → $(last_cur)"
player_quit; restore_cli
tail -1 "$HB/spawned.log" | grep -q -- '^serve --restore --session-start$' && ok "restore: the player started as \`serve --restore --session-start\`" || bad "restore started: $(tail -1 "$HB/spawned.log")"
waitfor $WAIT eval '[ "$(ncur)" -gt 0 ] && settled'
nqb=$(ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq --arg p "$QB" '[.events[] | select(.path == $p)] | length')
[ "$(first_cur)" = "{\"p\":\"$(base "$QA")\",\"r\":\"play\",\"resumed\":false}" ] && [ "$nqb" = 0 ] && [ -n "$(pst)" ] \
  && ok "restore × start over (sequential): item 1 ($(base "$QA")), the item it was on ($(base "$QB")) never shown" || bad "restore × start over: first $(first_cur), $nqb switches to qb, program $(pst)"
ctl set '{"path":"prog:main.order","value":"shuffle"}' >/dev/null
cli next; waitfor $WAIT eval '[ "$(ncur)" -gt 1 ] && settled'; was=$(last_cur | jq -r .p)
player_quit; restore_cli; waitfor $WAIT eval '[ "$(ncur)" -gt 0 ] && settled'
[ "$(first_cur | jq -r .r)/$(first_cur | jq -r .resumed)" = play/false ] && [ "$(first_cur | jq -r .p)" != "$was" ] && prog_is order '"shuffle"' \
  && ok "restore × start over (shuffle): a fresh shuffle ($was → $(first_cur | jq -r .p))" || bad "restore × start over × shuffle: first $(first_cur) (was $was), order $(prog order)"
ctl set '{"path":"prog:main.order","value":"sequential"}' >/dev/null; ctl set '{"path":"prog:main.start_mode","value":"resume"}' >/dev/null
ctl program.play '{"id":"prog:main","from":"index","index":2}' >/dev/null
waitfor $WAIT at_cur "$(base "$L1")" || bad "precondition: program.play index 2 → $(last_cur)"
waitfor 15000 eval 'ge "$(cur time_pos)" 9'; tq=$(cur time_pos)   # far enough in that a restart from 0 can't pass for it
# a restored source reads 0 until it is ready (its position once it plays again) — reading sooner failed 1 run in 2
player_quit; tr0=$(ms_now); restore_cli; waitfor $WAIT eval '[ "$(ncur)" -gt 0 ]'; waitfor $WAIT cur_is ready true; tr=$(cur time_pos); el=$(( $(ms_now) - tr0 ))
# at its position ± 2 s: it played on from there once started (at most the time since the restore began)
at_pos() { python3 -c "import sys; sys.exit(0 if $tq - 2 <= float('$tr') <= $tq + 2 + $el / 1000 else 1)" 2>/dev/null; }
[ "$(first_cur | jq -c '{p, resumed}')" = "{\"p\":\"$(base "$L1")\",\"resumed\":true}" ] && at_pos && [ -n "$(pst)" ] \
  && ok "restore × resume: the same item at its position ($(base "$L1") $tq s → $tr s), still a program" || bad "restore × resume: first $(first_cur), time $tq → $tr, program $(pst)"
waitfor $WAIT settled
player_quit; mv "$SNAP" "$T/snapshot-aside.json"; restore_cli; waitfor $WAIT eval '[ "$(ncur)" -gt 0 ]'
[ "$(first_cur)" = "{\"p\":\"$(base "$QA")\",\"r\":\"play\",\"resumed\":false}" ] && [ -n "$(pst)" ] \
  && ok "restore × no snapshot × start over: LastSession from item 1 ($(base "$QA"))" || bad "restore × no snapshot × start over: first $(first_cur), program $(pst)"
set_file '.GlobalPlaylistStart = "resume"'
waitfor $WAIT settled; cli next; waitfor $WAIT at_cur "$(base "$QB")" || bad "precondition: next → $(last_cur)"
player_quit; mv "$SNAP" "$T/snapshot-aside2.json"; restore_cli; waitfor $WAIT eval '[ "$(ncur)" -gt 0 ]'
[ "$(first_cur | jq -c '{p, resumed}')" = "{\"p\":\"$(base "$QB")\",\"resumed\":true}" ] \
  && ok "restore × no snapshot × resume: LastSession at its resume point ($(base "$QB"))" || bad "restore × no snapshot × resume: first $(first_cur)"
[ -z "$(legacy_daemons)" ] && [ "$(grep -c . "$HB/spawned.log")" = 5 ] && ok "5 restores: one player start each, no timer-daemon / restart-daemon" || bad "restores: $(grep -c . "$HB/spawned.log") player starts, daemons: $(legacy_daemons)"
# a restore whose last session can't play (every item a scene, scenes off): it says why and exits 1, never a silent 0
cli stop; waitfor $WAIT nothing_shown; player_quit
SF=$XDG_CONFIG_HOME/liascape/settings.json; sf0=$(jq -c '{AllowScenes, LastSession}' "$SF")
jq --arg a "$SS1" --arg b "$SS2" '.AllowScenes = false | .LastSession = {Playlist: true, Paths: [$a, $b]}' "$SF" > "$T/sf.json" && mv "$T/sf.json" "$SF"
LIASCAPE_PLAYER_BIN=$HB/liascape-player "$DOTNET" "$DLL" restore > "$T/restore-np.log" 2>&1; rc=$?; SP=$(sup_pid); CP=$(comp_pid)
[ "$rc" != 0 ] && grep -q "Nothing in this playlist can play" "$T/restore-np.log" && ok "restore × a last session that can't play → exit $rc with why" || bad "restore × a last session that can't play: exit $rc, said: $(tail -c 300 "$T/restore-np.log")"
jq --argjson o "$sf0" '. + $o' "$SF" > "$T/sf.json" && mv "$T/sf.json" "$SF"
# A session start after a session that ended with `stop` (boot / autostart): the last session comes back, a playlist as
# its program, a single wallpaper on screen — whether the player quit (`ctl quit`) or was SIGTERMed (a shutdown). A
# stop mid-session holds only until then (`play` after `stop` replays it: § "start over: CLI stop → play" above).
stop_then_session_start() {   # $1 = quit | term: how the stopped player ends before the next session starts
  cli stop; waitfor $WAIT eval 'nothing_shown && [ -z "$(pst)" ]' || bad "precondition: stop → cur $(cur path), program $(pst)"
  if [ "$1" = term ]; then local sp; sp=$(sup_pid); kill -TERM "$sp"; waitfor 60000 eval '! kill -0 "$sp" 2>/dev/null' || bad "SIGTERM: supervisor $sp lived on"
  else player_quit; fi
  restore_cli
}
set_file '.GlobalPlaylistStart = "start_over"'
restore_cli; waitfor $WAIT eval '[ -n "$(pst)" ] && [ "$(ncur)" -gt 0 ] && settled' || bad "precondition: restore → program $(pst)"
for how in quit term; do
  stop_then_session_start "$how"
  waitfor $WAIT eval '[ -n "$(pst)" ] && [ "$(ncur)" -gt 0 ] && settled'
  [ "$(first_cur | jq -c '{p, r}')" = "{\"p\":\"$(base "$QA")\",\"r\":\"play\"}" ] && [ -n "$(pst)" ] \
    && ok "stop → player $how → restore (a session start) × a playlist: the program plays from item 1 ($(base "$QA"))" \
    || bad "stop → player $how → restore × a playlist: first $(first_cur), program $(pst), cur $(cur path), $(grep 'restore:' "$T/cli.log" | tail -1)"
done
sl0=$(jq -c .LastSession "$SF"); set_file ".LastSession = {\"Playlist\":false,\"Paths\":[\"$QB\"]}"
cli stop; waitfor $WAIT nothing_shown; restore_cli; waitfor $WAIT cur_is path "$QB" || bad "precondition: restore → cur $(cur path)"
for how in quit term; do
  stop_then_session_start "$how"
  waitfor $WAIT cur_is path "$QB" && [ -z "$(pst)" ] \
    && ok "stop → player $how → restore (a session start) × a single wallpaper: $(base "$QB") on screen" \
    || bad "stop → player $how → restore × a single wallpaper: cur $(cur path), program $(pst), $(grep 'restore:' "$T/cli.log" | tail -1)"
done
set_file ".LastSession = $sl0"; cli stop; waitfor $WAIT nothing_shown
# A replayed playlist rotates as it is set now (here the globals: the bar doesn't override them), never as it was when it
# started: a change since then (applied live to the program, never to LastSession) holds across a restore
[ "$(jq -r '.LastSession.Paths | length' "$SF")" = 3 ] || bad "precondition: LastSession $(jq -c .LastSession "$SF")"
set_file '.GlobalIntervalSeconds = 75'
restore_cli; waitfor $WAIT eval '[ -n "$(pst)" ]'
prog_num interval_ms 75000 && ok "restore × a rotation changed since the playlist started → interval_ms 75000 (the setting now)" \
  || bad "restore × a changed rotation: interval_ms $(prog interval_ms), program $(pst)"
cli stop; waitfor $WAIT nothing_shown; set_file '.GlobalIntervalSeconds = 60'
# A wallpaper picked in place of the playlist while no player can be started, by a process gone since (the CLI's; a closed
# app's is the same): the next player brings the playlist back, and whoever meets it first, `liascape restore` or the app,
# ends it and puts the pick on. The playlist played last (nothing picked) plays on for both: the restores above, and here.
# `no-start` is there and exits at once: with no binary at all an apply is refused, and picks nothing.
sq0=$(jq -c .LastSession "$SF"); printf '#!/bin/sh\nexit 1\n' > "$HB/no-start"; chmod +x "$HB/no-start"
for by in restore app; do
  # the player is up, only stopped: its log has the playlists and switches before this one, so both counts are from here on
  c0=$(ncur); restore_cli; waitfor $WAIT eval '[ -n "$(pst)" ] && [ "$(ncur)" -gt "$c0" ] && settled' || bad "precondition: restore → program $(pst)"
  if [ "$by" = app ]; then
    ns=$(nsch); backend_up backend-kept.log
    waitfor $WAIT grep -q 'program: prog:main compared with what is saved' "$T/backend-kept.log" || bad "proved nothing: the app never compared the playlist"
    [ -n "$(pst)" ] && [ "$(nsch)" = "$ns" ] && ok "the app opened on a playlist that never stopped: it plays on" || bad "the app opened on a playing playlist: program $(pst), switches $ns → $(nsch)"
    backend_down
  fi
  player_quit
  LIASCAPE_PLAYER_BIN=$HB/no-start cli apply "$L1"
  [ "$(jq -c .LastSession.Paths "$SF")" = "[\"$L1\"]" ] || bad "precondition: picked with no player → LastSession $(jq -c .LastSession "$SF"), $(tail -1 "$T/cli.log")"
  if [ "$by" = restore ]; then restore_cli
  else
    serve_player serve-pick.log -- --headless --outputs "$MONITORS" --clock real --ao null --restore
    waitfor $WAIT eval '[ -n "$(pst)" ]' || bad "proved nothing: the player came back without the playlist"
    backend_up backend-pick.log
  fi
  waitfor $WAIT cur_is path "$L1"; waitfor $WAIT settled
  [ "$(cur path)" = "$L1" ] && [ -z "$(pst)" ] && cur_is loop true \
    && ok "a wallpaper picked in place of a playlist with no player, met by the $by: it plays, the playlist is gone" \
    || bad "picked in place of a playlist, met by the $by: cur $(cur path), loop $(cur loop), program $(pst)"
  [ "$by" = app ] && backend_down
  cli stop; waitfor $WAIT nothing_shown; set_file ".LastSession = $sq0"
done
# A restored layer waits for its source's first frame (`state.outputs[].pending`): a `restore` during that wait (boot,
# autostart) counts it as shown and never replays LastSession over it; once it is ready the layer shows it.
SL=$T/slow-restore-scene; SLJ='{"pattern":"solid","rgb":[0,200,100],"native":[640,360]'
mk_scene "$SL" "$SLJ}"
cli stop; waitfor $WAIT nothing_shown
ctl transition "{\"outputs\":\"out:*\",\"to\":{\"kind\":\"scene\",\"path\":\"$SL\"},\"effect_id\":null}" >/dev/null
waitfor $WAIT scene_ready "$SL" || bad "precondition: the scene never showed: cur $(cur path)"
set_file ".LastSession = {\"Paths\":[\"$QA\"]}"
mk_scene "$SL" "$SLJ,\"load_ms\":8000}"   # its restored load is slow
pend() { ctl state | jq -r '[.outputs[].pending // empty] | unique | join(",")'; }
player_quit; n0=$(grep -c . "$HB/spawned.log"); restore_cli
sid=$(srcIdForPath "$SL"); p1=$(pend); r1=$(cur ready)
restore_cli; p2=$(pend); r2=$(cur ready)
[ -n "$sid" ] && [ "$p1/$r1" = "$sid/false" ] && [ "$p2/$r2" = "$sid/false" ] || bad "proved nothing: the restores didn't run during the wait (source $sid, pending $p1 → $p2, ready $r1 → $r2)"
[ "$(cur path)" = "$SL" ] && ok "restore during the wait: cur is the restored scene before its first frame" || bad "restore during the wait: cur $(cur path)"
waitfor 20000 scene_ready "$SL" || bad "the restored scene never became ready: cur $(cur path), ready $(cur ready), pending $(pend)"
[ "$(nsch)" = 0 ] && [ "$(( $(grep -c . "$HB/spawned.log") - n0 ))" = 1 ] && [ "$(cur path)" = "$SL" ] && [ -z "$(pend)" ] \
  && ok "…2 restores during the wait: no switch (LastSession not replayed), one player start, the scene shown at its Ready" \
  || bad "restore during the wait: $(nsch) switches ($(ctl logs '{"kind_prefix":"transition.scheduled","limit":100}' | jq -c '[.events[].path]')), $(( $(grep -c . "$HB/spawned.log") - n0 )) player starts, cur $(cur path), pending $(pend)"
set_file '.GlobalPlaylistStart = "start_over"'
# `serve` start stops a daemon a legacy session left (its cmdline says it is one) — and never what a stale pid file
# names by now (a pid file outlives a reboot): an unrelated process lives on, both pid files go
python3 -c 'import time; time.sleep(300)' liascape-backend.dll timer-daemon & FAKED=$!
sleep 300 & INNOCENT=$!
waitfor $WAIT eval 'grep -qa timer-daemon "/proc/$FAKED/cmdline"' || bad "precondition: the fake timer-daemon never started"
echo "$FAKED" > "$XDG_CONFIG_HOME/liascape/timer.pid"; echo "$INNOCENT" > "$XDG_CONFIG_HOME/liascape/restart.pid"
backend_up backend-t8b.log
SP=$(sup_pid); CP=$(comp_pid)
waitfor $WAIT eval '! kill -0 "$FAKED" 2>/dev/null' && ok "serve start stops a leftover timer-daemon" || bad "the leftover timer-daemon $FAKED outlived serve start"
kill -0 "$INNOCENT" 2>/dev/null && ok "…and never an unrelated process a stale restart.pid names" || bad "serve start killed the unrelated process a stale restart.pid named"
[ ! -e "$XDG_CONFIG_HOME/liascape/timer.pid" ] && [ ! -e "$XDG_CONFIG_HOME/liascape/restart.pid" ] && ok "…both pid files gone" || bad "pid files left: $(ls "$XDG_CONFIG_HOME/liascape" | grep -E '^(timer|restart)\.pid$' | tr '\n' ' ')"
kill "$FAKED" "$INNOCENT" 2>/dev/null
post /library/volume "{\"path\":\"$QB\",\"intValue\":null}" >/dev/null
setting '.GlobalSwitchWhenVideoEnds = true | .GlobalIntervalSeconds = 0 | .Volume = 100'
stop_now

elif [ "$IT_ONLY" = automute ]; then
  # LIASCAPE_IT_ONLY=automute: only the auto-mute section, from the state the sections before leave it in — the
  # backend's binary a COPY of this build (the upgrade test's), a fresh backend (the app-closed section's last), a player current
  # for it, two synthetic scenes with audio
  echo "== (LIASCAPE_IT_ONLY=automute: the sections before skipped)"
  S1=$LIB/workshop/900000001; S2=$LIB/workshop/900000002
  mk_scene "$S1" '{"pattern":"solid","rgb":[255,0,0],"native":[640,360],"has_audio":true,"tone_hz":440}'
  mk_scene "$S2" '{"pattern":"solid","rgb":[0,0,255],"native":[640,360],"has_audio":true,"tone_hz":660}'
  setting '.AllowScenes = true'
  rebuild; restart_player only
  backend_down; backend_up backend-only.log
  current() { curl -sf -m 5 "$U/player-engine" | jq -e '.running != null and .running.stale == null' >/dev/null; }
  waitfor 60000 current || bad "only: the player never current for the backend: $(curl -sf -m 5 "$U/player-engine" | jq -c .running)"
  SP=$(sup_pid); CP=$(comp_pid)
fi

echo "== auto-mute never hears our own switches (a private PipeWire + pipewire-pulse; the player on its real audio bus)"
# Owner report: with AutoMute on (both delays 0) every switch muted the wallpaper for a hitch — for the whole
# "unmute after" delay when that's > 0. The incoming source's own stream (mpv's `liascape-player` node / a scene worker's
# `liascape-player-scene.<id>`) was MONITORED from its first event and only classified as ours ~120 ms later, and each
# `change` event (its uncork) re-opened that window. Here: AutoMute on, 0/0 delays, −70 dB, every switch combo with
# each method → no `gain.mute` −96 anywhere; then a foreign stream still mutes, as fast as before.
# The daemons get their own config/state dirs (no D-Bus, WirePlumber's `policy` profile — no ALSA/Bluetooth device
# monitor, one null sink): sockets in this test's $XDG_RUNTIME_DIR, where the backend's pactl/parec (PULSE_SERVER,
# exported above) and the player's PipeWire client look. The owner's audio server is never involved.
if [ "$IT_ONLY" = presets ] || [ "$IT_ONLY" = prewarm ] || [ "$IT_ONLY" = sceneopts ] || [ "$IT_ONLY" = screens ] || [ "$IT_ONLY" = single ] || [ "$IT_ONLY" = rename ] || [ "$IT_ONLY" = clear ]; then
  echo "  SKIP (LIASCAPE_IT_ONLY=$IT_ONLY)"
elif command -v pipewire >/dev/null && command -v pipewire-pulse >/dev/null && command -v wireplumber >/dev/null \
   && command -v pactl >/dev/null && command -v paplay >/dev/null && command -v parec >/dev/null; then
  PW=$T/pw; mkdir -p "$PW/cfg/wireplumber/wireplumber.conf.d" "$PW/state"
  cat > "$PW/pw.conf" <<'EOF'
context.properties = { core.daemon = true core.name = pipewire-0
  default.clock.rate = 48000 support.dbus = false log.level = 1 }
context.spa-libs = { audio.convert.* = audioconvert/libspa-audioconvert support.* = support/libspa-support }
context.modules = [
  { name = libpipewire-module-protocol-native } { name = libpipewire-module-profiler }
  { name = libpipewire-module-access } { name = libpipewire-module-metadata }
  { name = libpipewire-module-spa-device-factory } { name = libpipewire-module-spa-node-factory }
  { name = libpipewire-module-client-node } { name = libpipewire-module-client-device }
  { name = libpipewire-module-adapter } { name = libpipewire-module-link-factory } ]
context.objects = [
  { factory = spa-node-factory args = { factory.name = support.node.driver node.name = Dummy-Driver
      node.group = pipewire.dummy priority.driver = 20000 } }
  { factory = adapter args = { factory.name = support.null-audio-sink node.name = it-sink
      node.description = "it sink" media.class = Audio/Sink audio.position = [ FL FR ]
      monitor.channel-volumes = true node.group = pipewire.dummy priority.driver = 21000 } } ]
EOF
  echo 'wireplumber.profiles = { policy = { support.reserve-device = disabled monitor.alsa.reserve-device = disabled support.portal-permissionstore = disabled script.client.access-portal = disabled support.logind = disabled monitor.bluez.seat-monitoring = disabled hooks.device.profile.state = disabled hooks.device.routes.state = disabled } }' \
    > "$PW/cfg/wireplumber/wireplumber.conf.d/99-hermetic.conf"
  # `exec`: $! must be the daemon itself, or the kills below would only hit a wrapping subshell
  pwd_start() { local log=$1; shift
    (exec env XDG_CONFIG_HOME="$PW/cfg" XDG_STATE_HOME="$PW/state" DBUS_SESSION_BUS_ADDRESS=unix:path=/nonexistent "$@" > "$log" 2>&1) &
    PWP="$PWP $!"; }
  # Each daemon's readiness is waited on as what the next one needs, ≤ 30 s each (under load a fixed 5 s for a socket
  # FILE ran out once: "the private pipewire-pulse never made its socket") — and a daemon that exited says so.
  pwd_alive() { kill -0 "${PWP##* }" 2>/dev/null; }   # the last one started
  pwd_wait() {   # $1 = what, $2 = its log, $3 = the readiness check (a function)
    local what=$1 log=$2 chk=$3 t0; t0=$(ms_now)
    waitfor 30000 eval "$chk || ! pwd_alive" && "$chk" && { echo "     ($what ready in $(( $(ms_now) - t0 )) ms)"; return 0; }
    bad "the private $what never got ready ($(pwd_alive && echo running || echo exited) after $(( $(ms_now) - t0 )) ms): $(tail -3 "$log" | tr '\n' ' ')"
  }
  pw_up() { timeout 5 pw-cli info 0 >/dev/null 2>&1; }                 # the core answers (not just its socket file)
  pulse_up() { timeout 5 pactl info >/dev/null 2>&1; }                 # pipewire-pulse answers on pulse/native
  wp_up() { timeout 5 pw-cli ls Client 2>/dev/null | grep -q 'application.name = "WirePlumber'; }
  pwd_start "$PW/pipewire.log" pipewire -c "$PW/pw.conf"
  pwd_wait pipewire "$PW/pipewire.log" pw_up
  pwd_start "$PW/wireplumber.log" wireplumber -p policy
  pwd_wait wireplumber "$PW/wireplumber.log" wp_up
  pwd_start "$PW/pipewire-pulse.log" pipewire-pulse
  pwd_wait pipewire-pulse "$PW/pipewire-pulse.log" pulse_up
  # a player WITH audio (no --ao null): its bus + mpv/scene streams on the private PipeWire
  # (the backend's own binary path — so the backend never upgrades it into one without that env, § PBIN above)
  player_with_audio() {   # $1 = its LIASCAPE_PLAYER_AUTOMUTE ("" = unset: the shipped default)
    quit_player
    if [ -n "$1" ]; then serve_player "serve-am$1.log" "LIASCAPE_PLAYER_AUTOMUTE=$1" -- --headless --outputs 640x360@60 --clock real
    else serve_player serve-am.log -u LIASCAPE_PLAYER_AUTOMUTE -- --headless --outputs 640x360@60 --clock real; fi
  }
  bus_up() { [ "$(ctl probe '{"name":"bus"}' | jq -r .state)" = up ]; }
  am_caps() { ctl hello | jq -c .capabilities; }
  am_cap() { ctl hello | jq -e '.capabilities | index("automute") != null' >/dev/null; }
  am_log() { grep -c "auto-mute engine: $1" "$XDG_CACHE_HOME/liascape/liascape-player-adapter.log" 2>/dev/null; }
  am_clients() { pactl list clients 2>/dev/null | grep -c 'application.process.binary = "pactl"'; }   # this one + the backend's subscribe
  am_ready() { [ "$(am_clients)" -ge 2 ]; }
  # `monitor-daemon` processes of THIS test (its XDG_CONFIG_HOME) — by cmdline, never a pattern kill
  md_procs() { local n=0 p c; for p in /proc/[0-9]*; do c=$(tr '\0' ' ' < "$p/cmdline" 2>/dev/null) || continue
      [[ "$c" == *" monitor-daemon"* ]] || continue
      tr '\0' '\n' < "$p/environ" 2>/dev/null | grep -qxF "XDG_CONFIG_HOME=$XDG_CONFIG_HOME" && n=$((n + 1)); done; echo "$n"; }
  no_md() { [ ! -e "$XDG_CONFIG_HOME/liascape/monitor.pid" ] && [ "$(md_procs)" = 0 ]; }
  # every source, by both mute slots (`gain.mute` = the user's + AudioMonitor's, `gain.automute` = the Signal's)
  am_gains() { ctl state | jq -c '[.graph | to_entries[] | select(.value.gain.mute != null) | {id: .key, m: .value.gain.mute, a: (.value.gain.automute // 0)}]'; }
  eff_muted() { ctl state | jq -e '[.graph[] | select(.gain.mute != null) | .gain] | length > 0 and all(.mute < -90 or (.automute // 0) < -90)' >/dev/null; }
  eff_open() { ctl state | jq -e '[.graph[] | select(.gain.mute != null) | .gain] | length > 0 and all(.mute > -1 and (.automute // 0) > -1)' >/dev/null; }
  user_slot_muted() { ctl state | jq -e '[.graph[] | select(.gain.mute != null) | .gain.mute] | length > 0 and all(. < -90)' >/dev/null; }
  am_set() { setting ".AutoMute = true | .AutoMuteDelayMs = $1 | .AutoUnmuteDelayMs = $2 | .AutoMuteMinLevelDb = ${3:--70} | .AutoMuteOnlyIfMprisActive = false"; }
  ffmpeg -nostdin -loglevel error -y -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=20" -af volume=-12dB "$PW/long.wav"
  ffmpeg -nostdin -loglevel error -y -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=1" -af volume=-12dB "$PW/short.wav"
  TP=""
  foreign() { paplay --property=application.name="${2:-it-foreign}" "$1" & TP=$!; }
  foreign_stop() { [ -n "$TP" ] && { kill "$TP" 2>/dev/null; wait "$TP" 2>/dev/null; TP=""; }; }
  if [ "$AM_SIGNAL" = 1 ]; then
    # Criterion 10 (no silent degrade). So far this run's player had no bus: no capability → AudioMonitor's job.
    setting '.AutoMute = true | .AutoMuteDelayMs = 0 | .AutoUnmuteDelayMs = 0'
    ! am_cap && [ "$(am_log AudioMonitor)" -ge 1 ] && [ "$(ctl get '{"path":"player.automute"}' | jq -r .value)" = false ] \
      && ok "no bus → no automute capability, the engine is AudioMonitor, player.automute stays off" || bad "no bus: capabilities $(am_caps), AudioMonitor lines $(am_log AudioMonitor), player.automute $(ctl get '{"path":"player.automute"}' | jq -r .value)"
    setting '.AutoMute = false'
    # The bus up but the player's env gate off: still no capability, and AudioMonitor does mute.
    player_with_audio 0
    waitfor 30000 bus_up || bad "env gate off: the bus never came up"
    # the bus up: hello.health.bus + /health/features' audio-bus are ok (the gate-off part is `automute`'s alone)
    ctl hello | jq -e '.health.bus.ok == true and .health.bus.state == "up" and .health.automute.ok == false' >/dev/null \
      && ok "bus up: hello.health.bus ok (state up), automute not ok (the env gate)" || bad "bus up: hello.health $(ctl hello | jq -c '.health | {bus, automute}')"
    hf_bus_up() { curl -sf -m 10 "$U/health/features" | jq -e '.features[] | select(.id == "audio-bus") | .ok == true and .reason == null' >/dev/null; }
    waitfor $WAIT hf_bus_up && ok "/health/features: audio-bus ok with the bus up" || bad "/health/features: $(curl -sf -m 10 "$U/health/features" | jq -c '.features[] | select(.id == "audio-bus")')"
    setting '.AutoMute = true | .NoAudio = false | .Volume = 100'
    waitfor $WAIT am_ready && ok "env gate off: no capability ($(am_caps)) → the backend keeps AudioMonitor (its pactl subscribe is up)" || bad "env gate off: no pactl subscribe, capabilities $(am_caps)"
    post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT shows "$A" || bad "/apply a (env gate off) → $(cur path)"
    sleep 0.5; foreign "$PW/long.wav"
    waitfor 3000 eval 'user_slot_muted' && ok "…and a foreign stream mutes through it (gain.mute −96)" || bad "env gate off: nothing muted: $(am_gains)"
    foreign_stop; waitfor 3000 eff_open || bad "env gate off: still muted after the stream: $(am_gains)"
    setting '.AutoMute = false'; stop_now
    # the shipped default (no LIASCAPE_PLAYER_AUTOMUTE at all): the watch hands over (≤ 10 s), its stream watch gone
    player_with_audio ""
  else
    # the Signal's escape hatch: the player has no capability → AudioMonitor runs, nothing reaches the player's props
    player_with_audio 0
  fi
  waitfor 30000 bus_up && ok "the player's audio bus is up on the private PipeWire ($(ctl probe '{"name":"bus"}' | jq -r .target))" \
    || bad "bus: $(ctl probe '{"name":"bus"}' | jq -c '{state, reason}')"
  setting '.AutoMute = true | .AutoMuteDelayMs = 0 | .AutoUnmuteDelayMs = 0 | .AutoMuteMinLevelDb = -70 | .AutoMuteOnlyIfMprisActive = false
           | .AllowScenes = true | .NoAudio = false | .Volume = 100 | .Speed = 1 | .NormalizeAudio = false
           | .GlobalTransitionEnabled = true | .GlobalTransitionEffectIds = ["fade"] | .GlobalTransitionDurationMs = 600'
  if [ "$AM_SIGNAL" = 1 ]; then
    # the player's Signal runs it: the capability, the five props, and the backend's stream watch gone
    am_signal_on() { am_cap && [ "$(ctl get '{"path":"player.automute"}' | jq -r .value)" = true ] && [ "$(am_clients)" -le 1 ] && [ "$(am_log "the player's Signal")" -ge 1 ]; }
    waitfor 25000 am_signal_on && ok "bus + env gate → the Signal is the engine; no pactl subscribe, no monitor" || bad "no Signal: capabilities $(am_caps), player.automute $(ctl get '{"path":"player.automute"}' | jq -r .value), pactl clients $(am_clients), log lines $(am_log "the player's Signal")"
    p5=$(ctl state | jq -c '.graph.player | [.automute, .automute_delay_ms, .autounmute_delay_ms, .automute_min_level_db, .automute_only_if_mpris]')
    [ "$p5" = '[true,0,0,-70,false]' ] || [ "$p5" = '[true,0.0,0.0,-70.0,false]' ] && ok "the settings reached the player's props: $p5" || bad "player props $p5"
    amutes() { ctl logs '{"kind_prefix":"automute.muted","limit":100000}' | jq '.events | length'; }
    am_last_wall() { ctl logs '{"kind_prefix":"automute.muted","limit":100000}' | jq -r '.events[-1].t_wall'; }
  else
    # the backend's stream watch (`pactl subscribe`) is a client of the private server
    waitfor $WAIT am_ready && ok "auto-mute watches the private server" || bad "auto-mute's pactl subscribe never connected: $(pactl list short clients 2>&1 | head -3)"
    ! am_cap && [ "$(ctl get '{"path":"player.automute"}' | jq -r .value)" = false ] && [ "$(am_log AudioMonitor)" -ge 1 ] \
      && ok "LIASCAPE_PLAYER_AUTOMUTE=0: no capability, AudioMonitor is the engine, player.automute stays off" \
      || bad "=0: capabilities $(am_caps), player.automute $(ctl get '{"path":"player.automute"}' | jq -r .value), AudioMonitor lines $(am_log AudioMonitor)"
    amutes() { ctl logs '{"kind_prefix":"anim.start","limit":100000}' | jq '[.events[] | select((.path | test("gain\\.mute$")) and .to < -50)] | length'; }
    am_last_wall() { ctl logs '{"kind_prefix":"anim.start","limit":100000}' | jq -r '[.events[] | select((.path | test("gain\\.mute$")) and .to < -50)][-1].t_wall'; }
  fi
  sinks_log() { pactl list sink-inputs 2>/dev/null | grep -E 'Sink Input #|node.name|application.name|application.process.id|target.object' | tr -s ' \t' ' ' | paste -sd' ' | sed 's/Sink Input/\n     Sink Input/g'; }
  post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT shows "$A" || bad "/apply a → $(cur path)"
  sleep 1
  for meth in full-live reveal frozen; do
    setting ".TransitionMethod = \"$meth\""
    for step in "V→V:$Bc" "V→S:$S1" "S→S:$S2" "S→V:$A"; do
      lbl=${step%%:*}; to=${step#*:}; m0=$(amutes); n0=$(nsch)
      post /apply "{\"path\":\"$to\"}" >/dev/null
      waitfor $WAIT eval 'shows "$to" && switched_to "$to" "$n0"' || bad "$meth $lbl: never handed off to $(basename "$to") (cur $(basename "$(cur path)"))"
      sleep 0.5   # the incoming stream's events (new, uncork) and the outgoing one's removal are all past
      m1=$(amutes)
      [ "$m1" = "$m0" ] && ok "$meth $lbl ($(method_of "$(corr_to "$to" "$n0" now)")): our own audio never auto-muted" \
        || bad "$meth $lbl: auto-mute fired on our own switch ($((m1 - m0)) gain.mute −96 ramps); streams:$(sinks_log)"
    done
  done
  # a FOREIGN stream still mutes every source — as fast as before — and unmutes when it ends
  ffmpeg -nostdin -loglevel error -y -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=3" -af volume=-12dB "$PW/tone.wav"
  m0=$(amutes); t0=$(ms_now)
  paplay --property=application.name=it-foreign "$PW/tone.wav" & TP=$!
  muted_now() { [ "$(amutes)" -gt "$m0" ]; }
  if waitfor 3000 muted_now; then
    tm=$(am_last_wall)
    lat=$(python3 -c "import datetime,sys; t=datetime.datetime.fromisoformat(sys.argv[1][:26]+'+00:00'); print(int(t.timestamp()*1000)-$t0)" "$tm")
    [ "$lat" -le 1000 ] && ok "a foreign stream (paplay) auto-mutes in ${lat} ms (paplay start → the player's mute ramp)" || bad "a foreign stream muted only after ${lat} ms"
  else bad "a foreign stream played but nothing was auto-muted; streams:$(sinks_log)"; fi
  wait "$TP" 2>/dev/null
  waitfor 3000 eff_open && ok "…and unmutes when it ends" || bad "still muted after the foreign stream ended: $(am_gains)"

  # ---- Parity criteria 1, 5, 6, 7: the same checks on either engine ----
  # the matrix's `autoMute*` cells at the backend level, with a real stream
  echo "  -- every setting, live"
  am_set 0 300 -6
  sleep 0.5
  m0=$(amutes); foreign "$PW/long.wav"; sleep 1.5
  [ "$(amutes)" = "$m0" ] && eff_open && ok "Min level −6 dB vs a −12 dBFS stream: not muted" || bad "a stream under the threshold muted: $(am_gains)"
  t0=$(ms_now); setting '.AutoMuteMinLevelDb = -70'
  waitfor 3000 eff_muted && ok "…the threshold back to −70 while it plays: muted in $(( $(ms_now) - t0 )) ms" || bad "threshold back to −70: not muted: $(am_gains)"
  foreign_stop; waitfor 3000 eff_open || bad "still muted after the threshold stream: $(am_gains)"
  am_set 1500 300; sleep 0.3
  t0=$(ms_now); foreign "$PW/long.wav"; sleep 0.8
  ! eff_muted && ok "Mute after 1500 ms: not muted 0.8 s in" || bad "muted 0.8 s into a stream with a 1500 ms mute delay"
  waitfor 3000 eff_muted && { el=$(( $(ms_now) - t0 )); [ "$el" -ge 1400 ] && ok "…muted at $el ms (paplay start → seen muted)" || bad "muted early, at $el ms"; } || bad "not muted 3.8 s in (delay 1500 ms): $(am_gains)"
  foreign_stop; waitfor 3000 eff_open || bad "still muted after the delay stream: $(am_gains)"
  am_set 0 3000; sleep 0.3
  foreign "$PW/long.wav"; waitfor 3000 eff_muted || bad "unmute delay: never muted: $(am_gains)"
  foreign_stop; t0=$(ms_now); sleep 1.5
  eff_muted && ok "Unmute after 3000 ms: still muted 1.5 s after the stream ended" || bad "unmuted < 1.5 s after the stream with a 3000 ms unmute delay"
  waitfor 4000 eff_open && { el=$(( $(ms_now) - t0 )); [ "$el" -ge 2900 ] && ok "…unmuted at $el ms" || bad "unmuted early, at $el ms"; } || bad "still muted 5.5 s after the stream (delay 3000 ms): $(am_gains)"
  am_set 0 300; sleep 0.3
  foreign "$PW/long.wav"; waitfor 3000 eff_muted || bad "off-while-muted: never muted: $(am_gains)"
  t0=$(ms_now); setting '.AutoMute = false'
  waitfor 1500 eff_open && ok "AutoMute off while muted, the stream playing: unmuted in $(( $(ms_now) - t0 )) ms" || bad "AutoMute off while muted: still muted: $(am_gains)"
  t0=$(ms_now); setting '.AutoMute = true'
  waitfor 3000 eff_muted && ok "AutoMute on while a stream plays: muted in $(( $(ms_now) - t0 )) ms" || bad "AutoMute on while a stream plays: not muted: $(am_gains)"
  foreign_stop; waitfor 3000 eff_open || bad "still muted after the on/off stream: $(am_gains)"
  setting '.AutoMuteOnlyIfMprisActive = true'; sleep 0.3
  m0=$(amutes); foreign "$PW/long.wav" itmedia; sleep 1.5
  [ "$(amutes)" = "$m0" ] && eff_open && ok "Only if MPRIS player active, no player ($([ -n "$MBUS" ] && echo "none on the private session bus" || echo "no session bus")): a stream doesn't mute" || bad "MPRIS-only with no player muted: $(am_gains)"
  foreign_stop
  # …and a Playing one on the private bus (the matrix's fake, Identity itmedia): its stream mutes through the backend's
  # settings. The Signal pairs the stream with the player (application.name = its Identity); AudioMonitor asks
  # `playerctl -a status`.
  if [ -z "$MBUS" ]; then echo "  SKIP a Playing MPRIS player: no private session bus (dbus-daemon)"
  elif ! command -v node >/dev/null; then echo "  SKIP a Playing MPRIS player: no node for the fake player"
  elif [ "$AM_SIGNAL" = 0 ] && ! command -v playerctl >/dev/null; then echo "  SKIP a Playing MPRIS player: AudioMonitor's playerctl not found"
  else
    exec {FMFD}> >(exec node "$ROOT/app/shell/fake-mpris.js" "$MBUS" itmedia itmedia Playing > "$T/fake-mpris.out" 2>&1); FMP=$!
    if waitfor 5000 grep -q '^ready' "$T/fake-mpris.out"; then
      t0=$(ms_now); m0=$(amutes); foreign "$PW/long.wav" itmedia
      waitfor 4000 eval '[ "$(amutes)" -gt "$m0" ]' && ok "…a Playing MPRIS player's stream: muted in $(( $(ms_now) - t0 )) ms ($([ "$AM_SIGNAL" = 1 ] && echo the Signal || echo AudioMonitor))" \
        || bad "a Playing MPRIS player's stream never auto-muted ($([ "$AM_SIGNAL" = 1 ] && echo "the Signal: $(ctl probe '{"name":"automute"}' | jq -c '{mpris, streams: [.streams[] | {app, verdict, counts, mpris}]}')" || echo "AudioMonitor: playerctl says $(playerctl -a status 2>&1)")): $(am_gains)"
      foreign_stop; waitfor 3000 eff_open && ok "…its stream ends: unmuted" || bad "still muted after the MPRIS player's stream ended: $(am_gains)"
    else bad "the fake MPRIS player never owned its name on the private bus: $(tail -2 "$T/fake-mpris.out")"; fi
    exec {FMFD}>&-; wait "$FMP" 2>/dev/null; FMP=""
  fi
  setting '.AutoMuteOnlyIfMprisActive = false'; sleep 0.3
  # a stream calling itself mpv is a user's: both engines tell ours apart by ownership (§ "auto-mute never hears our
  # own switches"), never by name
  m0=$(amutes); foreign "$PW/short.wav" mpv; waitfor 3000 eval '[ "$(amutes)" -gt "$m0" ]'; heard=$?; foreign_stop
  [ "$heard" = 0 ] && ok "a user's stream named mpv is heard" || bad "a stream named mpv never auto-muted ($([ "$AM_SIGNAL" = 1 ] && echo the Signal || echo AudioMonitor))"
  waitfor 3000 eff_open || bad "still muted after the mpv stream: $(am_gains)"

  echo "  -- a B created while auto-muted comes up muted (criterion 7)"
  # a 3 s unmute delay: under CPU load the foreign stream's audio once stopped arriving for > 300 ms mid-switch
  # (`automute.unmuted` reason silence 1.2 s into a 20 s paplay) — an unmute the 300 ms delay rightly makes, and not
  # what this check is about (B's own gain when it is created)
  am_set 0 3000; sleep 0.3
  foreign "$PW/long.wav"; waitfor 3000 eff_muted || bad "B muted: never auto-muted: $(am_gains)"
  n0=$(nsch); post /apply "{\"path\":\"$Bc\"}" >/dev/null
  waitfor $WAIT eval 'shows "$Bc" && switched_to "$Bc" "$n0"' || bad "B muted: never switched to b ($(basename "$(cur path)"))"
  eff_muted && ok "a switch while auto-muted: the new source is muted too" || bad "a switch while auto-muted: $(am_gains)"
  foreign_stop; waitfor 8000 eff_open && ok "…the stream ends: it unmutes" || bad "the new source stayed muted: $(am_gains)"
  am_set 0 300; sleep 0.3

  echo "  -- user mute vs auto-mute (criterion 6)"
  UMF=$XDG_CONFIG_HOME/liascape/user_mute.state; user_muted() { [ "$(cat "$UMF" 2>/dev/null)" = true ]; }
  foreign "$PW/long.wav"; waitfor 3000 eff_muted && ok "auto-muted by the stream" || bad "toggle: never auto-muted: $(am_gains)"
  cli toggle-mute; waitfor 2000 eff_open && ok "toggle-mute while auto-muted: unmuted now, the stream still playing" || bad "toggle-mute while auto-muted: still muted: $(am_gains)"
  sleep 1; eff_open && kill -0 "$TP" 2>/dev/null && ok "…and stays unmuted while the stream plays on" || bad "toggle-mute while auto-muted: muted again with the stream playing: $(am_gains)"
  ! user_muted && ok "…not a user mute" || bad "toggle-mute while auto-muted became the user's mute"
  cli toggle-mute; waitfor 2000 eff_muted && user_muted && ok "toggle-mute again: muted (the user's)" || bad "toggle-mute again: $(am_gains), user_mute.state [$(cat "$UMF" 2>&1)]"
  foreign_stop; sleep 1.5
  user_slot_muted && user_muted && ok "the stream ended + the unmute delay: still muted (a user mute survives an auto-unmute)" || bad "a user mute didn't survive the auto-unmute: $(am_gains)"
  cli toggle-mute; waitfor 2000 eff_open && ! user_muted && ok "toggle-mute: unmuted" || bad "toggle-mute back: $(am_gains), user_mute.state [$(cat "$UMF" 2>&1)]"
  # a user mute first, an auto-mute over it: toggle lifts the user's, the stream's mute stays until it ends
  cli toggle-mute; waitfor 2000 user_slot_muted || bad "user mute first: $(am_gains)"
  foreign "$PW/short.wav"; wait "$TP" 2>/dev/null; TP=""; sleep 1
  user_slot_muted && ok "a user mute holds through a whole auto-mute" || bad "a user mute dropped through an auto-mute: $(am_gains)"
  cli toggle-mute; waitfor 2000 eff_open && ok "…toggle-mute lifts it" || bad "user mute lift: $(am_gains)"

  echo "  -- the app closed (criterion 5, 6's keybind)"
  backend_down
  if [ "$AM_SIGNAL" = 1 ]; then
    [ ! -e "$XDG_CONFIG_HOME/liascape/monitor.pid" ] && [ "$(am_clients)" -le 1 ] && ok "app closed under the Signal: no monitor-daemon" || bad "a monitor-daemon runs next to the Signal: $(cat "$XDG_CONFIG_HOME/liascape/monitor.pid" 2>/dev/null), pactl clients $(am_clients)"
    foreign "$PW/long.wav"; waitfor 3000 eff_muted && ok "app closed: a foreign stream mutes" || bad "app closed: nothing muted: $(am_gains)"
    cli toggle-mute; waitfor 2000 eff_open && ok "app closed: the toggle-mute keybind unmutes" || bad "app closed: toggle-mute: $(am_gains)"
    sleep 1; eff_open && ok "…and it holds with the stream playing" || bad "app closed: muted again after toggle-mute: $(am_gains)"
    foreign_stop; sleep 1
    foreign "$PW/short.wav"; waitfor 3000 eff_muted && ok "app closed: the next stream mutes again" || bad "app closed: the next stream: $(am_gains)"
    wait "$TP" 2>/dev/null; TP=""; waitfor 3000 eff_open && ok "…and it unmutes when that ends" || bad "app closed: still muted: $(am_gains)"
  else
    # monitor-daemon is retired under liascape-player: with the Signal off (=0) nothing mutes with the app closed
    sleep 2; no_md && [ "$(am_clients)" -le 1 ] && ok "app closed, the Signal off: no monitor-daemon (retired under liascape-player)" \
      || bad "app closed: a monitor-daemon runs: monitor.pid $(cat "$XDG_CONFIG_HOME/liascape/monitor.pid" 2>/dev/null), procs $(md_procs), pactl clients $(am_clients)"
    foreign "$PW/short.wav"; sleep 1.5; ! eff_muted && ok "…so a foreign stream doesn't mute with the app closed (the escape hatch's limit)" || bad "app closed, the Signal off: something muted: $(am_gains)"
    wait "$TP" 2>/dev/null; TP=""
  fi
  # `liascape restore` (autostart) with AutoMute on: no monitor-daemon either way (the plan's step 6); the player keeps the job
  cli restore; sleep 2
  no_md && ok "restore with AutoMute on: no monitor-daemon" || bad "restore spawned a monitor-daemon: monitor.pid $(cat "$XDG_CONFIG_HOME/liascape/monitor.pid" 2>/dev/null), procs $(md_procs)"
  if [ "$AM_SIGNAL" = 1 ]; then
    foreign "$PW/short.wav"; waitfor 3000 eff_muted && ok "…after restore a foreign stream still mutes (the Signal)" || bad "after restore: nothing muted: $(am_gains)"
    wait "$TP" 2>/dev/null; TP=""; waitfor 3000 eff_open || bad "after restore: still muted: $(am_gains)"
  fi
  # a leftover monitor-daemon (an older build, a legacy session) is stopped when the app opens — verified by its cmdline
  (setsid bash -c 'while :; do sleep 1; done' liascape-backend monitor-daemon >/dev/null 2>&1 & echo $! > "$XDG_CONFIG_HOME/liascape/monitor.pid")
  LMD=$(cat "$XDG_CONFIG_HOME/liascape/monitor.pid"); waitfor 2000 eval '[ "$(md_procs)" -ge 1 ]' || bad "the fake leftover monitor-daemon never ran"
  backend_up backend-am.log
  # serve stops it AFTER writing its port (LegacyTakeover.StopDaemons: SIGTERM, then the pid file) — under load that
  # landed past a 5 s bound once (killed, monitor.pid still there): wait on all three, ≤ 30 s
  lmd_stopped() { ! kill -0 "$LMD" 2>/dev/null && no_md && grep -q "stopped a leftover monitor-daemon (pid $LMD)" "$XDG_CACHE_HOME/liascape/liascape-player-adapter.log"; }
  waitfor 30000 lmd_stopped \
    && ok "the app opens: a leftover monitor-daemon is stopped (pid $LMD), monitor.pid gone" \
    || { bad "the app opened: leftover $LMD alive=$(kill -0 "$LMD" 2>/dev/null && echo y || echo n), monitor.pid $(cat "$XDG_CONFIG_HOME/liascape/monitor.pid" 2>/dev/null), procs $(md_procs)"; kill "$LMD" 2>/dev/null; }
  if [ "$AM_SIGNAL" = 1 ]; then
    # a crash: the snapshot holds the settings, the reapply asserts them, the Signal hears on
    kill -9 "$(comp_pid)"; p0=$CP
    waitfor 20000 eval 'CP=$(comp_pid); [ -n "$CP" ] && [ "$CP" != "$p0" ] && am_cap'
    [ "$(ctl get '{"path":"player.automute"}' | jq -r .value)" = true ] && ok "a compositor crash: player.automute still on" || bad "after a crash: player.automute $(ctl get '{"path":"player.automute"}' | jq -r .value)"
    waitfor $WAIT shows "$Bc" || bad "after a crash: shows $(cur path)"
    foreign "$PW/short.wav"; waitfor 3000 eff_muted && ok "…and a foreign stream still mutes" || bad "after a crash: nothing muted: $(am_gains)"
    wait "$TP" 2>/dev/null; TP=""; waitfor 3000 eff_open || bad "after a crash: still muted: $(am_gains)"
    # the bus goes away live (PipeWire dies): the capability drops, AudioMonitor takes over within the watch's period
    al0=$(am_log AudioMonitor)
    for p in $PWP; do kill "$p" 2>/dev/null; done
    waitfor 25000 eval '! am_cap && [ "$(am_log AudioMonitor)" -gt "$al0" ]' && ok "PipeWire gone: the capability drops, the engine is AudioMonitor again" || bad "PipeWire gone: capabilities $(am_caps), AudioMonitor lines $(am_log AudioMonitor) (were $al0)"
  fi
  setting '.AutoMute = false'
  stop_now
  # back to the --ao null player the rest of the test expects; the audio daemons go
  quit_player
  for p in $PWP; do kill "$p" 2>/dev/null; done
  pw_gone() { for p in $PWP; do kill -0 "$p" 2>/dev/null && return 1; done; return 0; }
  waitfor 5000 pw_gone && ok "the private audio daemons are gone" || { bad "a private audio daemon outlived its TERM: $(for p in $PWP; do ps -o pid=,comm= -p "$p"; done)"; for p in $PWP; do kill -9 "$p" 2>/dev/null; done; }
  PWP=""
  start_player am2
else
  echo "  SKIP (pipewire / pipewire-pulse / wireplumber / pactl / paplay / parec not all found)"
fi

if [ -z "$IT_ONLY" ] || [ "$IT_ONLY" = presets ]; then
echo "== presets: their own items over a synthetic base scene (identity = the preset's folder, scene_dir = its base's)"
# A Wallpaper Engine preset (.claude/rules/backend/library.md § Presets: project.json with no `type`, a `preset` object and
# its base's Workshop id) plays as its own scene source: `path` = its folder (crash marks, rotation, /current), `scene_dir`
# = its base's folder, `scene_props` = the base's defaults → the preset's values → the card's tweaks.
setting '.AllowScenes = true | .Volume = 100 | .NoAudio = false | .GlobalSwitchWhenVideoEnds = true | .GlobalIntervalSeconds = 0 | .GlobalMaxPlaySeconds = 0 | .GlobalSeparateSceneTiming = false | .GlobalTransitionEnabled = true | .GlobalTransitionEffectIds = ["fade"] | .GlobalTransitionDurationMs = 300 | .TransitionMethod = "full-live" | .GlobalPlaylistStart = "start_over"'
PS1=$LIB/workshop/900000001; PIDX=$LIB/workshop/index.json
mk_scene "$PS1" '{"pattern":"solid","rgb":[255,0,0],"native":[640,360]}'
cat > "$PS1/project.json" <<'EOF'
{"type":"scene","title":"900000001","file":"scene.json","preview":"preview.png","general":{"properties":{
 "color":{"order":0,"text":"Colour","type":"color","value":"1 0 0"},
 "tex":{"order":1,"text":"Image","type":"scenetexture","value":""}}}}
EOF
mk_preset() {   # $1 = item folder, $2 = its base's Workshop id, $3 = its values (JSON): WE's shape, its own preview
  mkdir -p "$1"
  jq -nc --arg dep "$2" --argjson v "$3" --arg t "$(basename "$1")" \
    '{dependency: $dep, preset: ({_d0: null, rate: 100} + $v), preview: "preview.jpg", tags: ["Unspecified"], title: $t, visibility: "public"}' > "$1/project.json"
  ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=white:s=32x18" -frames:v 1 "$1/preview.jpg"
}
PR1=$LIB/workshop/910000101; mk_preset "$PR1" 900000001 '{"color":"0 0 1"}'
# PR2's image names a file it doesn't have: that slot keeps the base's texture, the adapter log says why, the rest plays
PR2=$LIB/workshop/910000102; mk_preset "$PR2" 900000001 '{"color":"0 1 0","tex":"files/none.png"}'
psp_set() { curl -s -m 10 -o "$T/psp.json" -w '%{http_code}' -X POST -H 'Content-Type: application/json' -d "$1" "$U/library/scene-props"; }
sdir() { ctl get "{\"path\":\"$1.scene_dir\"}" | jq -r .value; }
reason_of() { curl -sf -m 5 "$U/library" | jq -c --arg p "$1" '[.[] | select(.videoPath == $p)][0] | [.isPreset, .presetReason]'; }
pr_sched_to() { ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq --argjson n "$1" --arg p "$2" '[.events[$n:][] | select(.path==$p)] | length'; }
# the transition.started events since index $1 whose B is $2: "<A's path> <A's id> <B's id>" each
started_to() { ctl logs '{"kind_prefix":"transition.started","limit":10000}' | jq -r --argjson n "$1" --arg p "$2" '.events[$n:][] | select(.b.path==$p) | "\(.a[0].path // "-") \(.a[0].id // "-") \(.b.id)"'; }
nstarted() { ctl logs '{"kind_prefix":"transition.started","limit":10000}' | jq '.events|length'; }
ADAPTER_LOG=$XDG_CACHE_HOME/liascape/liascape-player-adapter.log

[ "$(reason_of "$PR1")" = '[true,null]' ] && ok "GET /library: the preset is its own item over its base, playable" || bad "the preset's library item: $(reason_of "$PR1")"
post /apply "{\"path\":\"$PR1\"}" >/dev/null
waitfor $WAIT scene_ready "$PR1" || bad "/apply the preset → $(basename "$(cur path)") kind $(cur kind) ready $(cur ready)"
PID1=$(srcIdForPath "$PR1"); WP1=$(wpid "$PID1")
[ "$(sdir "$PID1")" = "$PS1" ] && waitfor $WAIT px_is "$PID1" "0 0 255" && [ "$(curl -sf -m 5 "$U/current" | jq -r .path)" = "$PR1" ] \
  && ok "/apply a preset → its own source (path = the preset, scene_dir = its base), the preset's blue, /current names the preset" \
  || bad "/apply a preset: scene_dir $(sdir "$PID1"), pixel $(px "$PID1"), /current $(curl -sf -m 5 "$U/current" | jq -r .path), scene_props $(live_sp "$PID1")"
[ "$(cur preview)" = "$PR1/preview.jpg" ] && ok "…its own preview (never its base's)" || bad "the preset's source preview → $(cur preview)"
code=$(psp_set "{\"path\":\"$PR1\",\"name\":\"color\",\"value\":\"1 1 0\"}")
[ "$code" = 200 ] && waitfor $WAIT px_is "$PID1" "255 255 0" && [ "$(wpid "$PID1")" = "$WP1" ] \
  && [ "$(jq -c '."910000101".sceneProps // null' "$PIDX")" = '{"color":"1 1 0"}' ] && [ "$(jq -c '."900000001".sceneProps // null' "$PIDX")" = null ] \
  && ok "a tweak on the preset's card → live on the same worker (yellow), stored on the preset only" \
  || bad "preset tweak: HTTP $code, pixel $(px "$PID1"), worker $WP1 → $(wpid "$PID1"), index preset $(jq -c '."910000101".sceneProps // null' "$PIDX") base $(jq -c '."900000001".sceneProps // null' "$PIDX")"
sp1=$(live_sp "$PID1")
code=$(psp_set "{\"path\":\"$PS1\",\"name\":\"color\",\"value\":\"0 0 1\"}"); sleep 1.5   # an absence: nothing reaches the preset
[ "$code" = 200 ] && [ "$(live_sp "$PID1")" = "$sp1" ] && px_is "$PID1" "255 255 0" \
  && ok "a tweak on the base's card never reaches the playing preset (scene_props $sp1)" || bad "base tweak: HTTP $code, the preset's scene_props $sp1 → $(live_sp "$PID1"), pixel $(px "$PID1")"
psp_set "{\"path\":\"$PS1\",\"reset\":true}" >/dev/null; psp_set "{\"path\":\"$PR1\",\"reset\":true}" >/dev/null
waitfor $WAIT px_is "$PID1" "0 0 255" || bad "reset the preset's tweaks → pixel $(px "$PID1") (want its own blue)"

# A base found in another folder later (here a `local/<id>` link, found before `workshop/<id>`) never reaches the source on
# screen: its scene_dir would restart its worker. A resolver pass (a volume change) leaves it; the next play loads the new one.
mkdir -p "$LIB/local"; cp -r "$PS1" "$T/base-alt"; ln -s "$T/base-alt" "$LIB/local/900000001"
setting '.Volume = 90'
waitfor $WAIT eval 'near "$(ctl get "{\"path\":\"$PID1.gain.user\"}" | jq -r .value)" "$(dB 90)"' || bad "precondition: Volume 90 never reached the preset's source"
[ "$(sdir "$PID1")" = "$PS1" ] && [ "$(wpid "$PID1")" = "$WP1" ] && [ "$(srcIdForPath "$PR1")" = "$PID1" ] \
  && ok "its base found elsewhere meanwhile: a resolver pass on the playing preset leaves its scene_dir and worker" \
  || bad "a resolver pass after the base moved: scene_dir $(sdir "$PID1"), worker $WP1 → $(wpid "$PID1"), source $PID1 → $(srcIdForPath "$PR1")"
post /apply "{\"path\":\"$PR2\"}" >/dev/null; waitfor $WAIT scene_ready "$PR2" || bad "→ PR2: $(basename "$(cur path)")"
post /apply "{\"path\":\"$PR1\"}" >/dev/null; waitfor $WAIT scene_ready "$PR1" || bad "→ PR1 again: $(basename "$(cur path)")"
[ "$(sdir "$(srcIdForPath "$PR1")")" = "$LIB/local/900000001" ] && ok "…its next play loads the base where it is now" || bad "next play's scene_dir: $(sdir "$(srcIdForPath "$PR1")")"
rm "$LIB/local/900000001"; setting '.Volume = 100'
grep -F "910000102" "$ADAPTER_LOG" | grep -F "'tex'" | grep -qF "missing" && ok "a preset image that doesn't load is in the adapter log with why ($(grep -F "910000102" "$ADAPTER_LOG" | grep -F "'tex'" | tail -1 | cut -c1-160))" \
  || bad "no adapter log line for PR2's missing image: $(grep -F 910000102 "$ADAPTER_LOG" | tail -2)"
post /apply "{\"path\":\"$PR2\"}" >/dev/null; waitfor $WAIT scene_ready "$PR2"
waitfor $WAIT px_is "$(srcIdForPath "$PR2")" "0 255 0" && ok "…and the rest of that preset plays (its green)" || bad "PR2 → pixel $(px "$(srcIdForPath "$PR2")")"
stop_now

echo "-- presets × rotation: timed (V→S, S→S between two presets of one scene, S→V), advance-on-end, shuffle, restore"
setting '.GlobalSwitchWhenVideoEnds = false | .GlobalIntervalSeconds = 2'
n0=$(nstarted); ns=$(nsch)
post /playlist/play "{\"paths\":[\"$A\",\"$PR1\",\"$PR2\"],\"settings\":{\"Order\":0}}" >/dev/null
seen_cycle() { [ -n "$(started_to "$n0" "$PR2")" ] && [ "$(started_to "$n0" "$A" | grep -cF "$PR2")" -ge 1 ]; }
waitfor 20000 seen_cycle
s2=$(started_to "$n0" "$PR2" | head -1); s1=$(started_to "$n0" "$PR1" | head -1)
read -r s2a s2ida s2idb <<<"$s2"
[ -n "$s1" ] && [ "${s1%% *}" = "$A" ] && [ "$s2a" = "$PR1" ] && [ "$s2ida" != "$s2idb" ] && [ "$(started_to "$n0" "$A" | grep -cF "$PR2")" -ge 1 ] \
  && ok "timed 2 s [clip, P1, P2]: V→S (a → P1), S→S (P1 → P2: two sources, $s2ida → $s2idb), S→V (P2 → a)" \
  || bad "timed presets: to P1 [$s1], to P2 [$s2], to a after P2 $(started_to "$n0" "$A" | grep -cF "$PR2")"
waitfor 10000 eval '[ "$(cur path)" = "$PR2" ]' && [ "$(sdir "$(srcIdForPath "$PR2")")" = "$PS1" ] && ok "…a rotation's preset source carries its scene_dir" || bad "rotation's P2 source: scene_dir $(sdir "$(srcIdForPath "$PR2")")"
stop_now
setting '.GlobalSwitchWhenVideoEnds = true | .GlobalIntervalSeconds = 2'
n0=$(nstarted)
post /playlist/play "{\"paths\":[\"$PR1\",\"$PR2\"],\"settings\":{\"Order\":0}}" >/dev/null
waitfor 20000 eval '[ -n "$(started_to "$n0" "$PR2" | grep -F "$PR1")" ] && [ -n "$(started_to "$n0" "$PR1" | grep -F "$PR2")" ]' \
  && ok "advance-on-end with a 2 s minimum: P1 → P2 → P1 (a scene's minimum reached is its end)" || bad "advance-on-end × presets: to P2 [$(started_to "$n0" "$PR2")], to P1 [$(started_to "$n0" "$PR1")]"
stop_now
setting '.GlobalSwitchWhenVideoEnds = false | .GlobalIntervalSeconds = 2'
n0=$(nstarted)
post /playlist/play "{\"paths\":[\"$A\",\"$Bc\",\"$PR1\",\"$PR2\"],\"settings\":{\"Order\":1}}" >/dev/null
waitfor 30000 eval '[ -n "$(started_to "$n0" "$PR1")" ] && [ -n "$(started_to "$n0" "$PR2")" ]' && ok "shuffle: both presets of one scene come up as their own items" || bad "shuffle × presets: P1 [$(started_to "$n0" "$PR1")], P2 [$(started_to "$n0" "$PR2")]"
stop_now
setting '.GlobalSwitchWhenVideoEnds = true | .GlobalIntervalSeconds = 0'
post /playlist/play "{\"paths\":[\"$PR2\",\"$PR1\"],\"settings\":{\"Order\":0}}" >/dev/null
waitfor $WAIT scene_ready "$PR2" || bad "precondition: play [P2, P1] → $(basename "$(cur path)")"
stop_now
"$DOTNET" "$DLL" restore >> "$T/cli.log" 2>&1
waitfor $WAIT scene_ready "$PR2" && [ "$(sdir "$(srcIdForPath "$PR2")")" = "$PS1" ] && waitfor $WAIT px_is "$(srcIdForPath "$PR2")" "0 255 0" \
  && ok "/stop + liascape restore → the preset plays again from its base (scene_dir), its own green" || bad "restore × preset: cur $(basename "$(cur path)"), scene_dir $(sdir "$(srcIdForPath "$PR2")"), $(tail -2 "$T/cli.log" | tr '\n' ' ')"
stop_now

echo "-- a preset over a crashing base: the crash mark is the preset's"
BC=$LIB/workshop/900000103; mk_scene "$BC" '{"pattern":"solid","rgb":[0,255,0],"native":[640,360],"crash_after_ms":400}'
PR3=$LIB/workshop/910000103; mk_preset "$PR3" 900000103 '{}'
post /playlist/play "{\"paths\":[\"$PR3\",\"$PR1\"],\"settings\":{\"Order\":0}}" >/dev/null
pbroken() { ctl logs '{"kind_prefix":"source.broken","limit":1000}' | jq -c --arg p "$PR3" '[.events[] | select(.path==$p)][-1] // empty'; }
waitfor 30000 eval '[ -n "$(pbroken)" ]' || bad "no source.broken for the preset over a crashing base"
waitfor $WAIT eval 'jq -e ".\"910000103\".crashed == true" "$PIDX" >/dev/null' && jq -e '."900000103".crashed // false | not' "$PIDX" >/dev/null \
  && ok "source.broken ($(pbroken | jq -c '{scene_id, restarts}')) marks the preset crashed, never its base" || bad "crash marks: preset $(jq -c '."910000103"' "$PIDX"), base $(jq -c '."900000103"' "$PIDX")"
waitfor $WAIT scene_ready "$PR1" && ok "…and the rotation went on to the next item" || bad "after the preset broke: cur $(basename "$(cur path)")"
stop_now

echo "-- the base trashed: its presets can't play (skipped, refused, advanced off) but stay in the playlist; Undo brings them back"
PLP="[\"$A\",\"$Bc\",\"$PR1\",\"$PR2\"]"
post /playlist/play-from "{\"paths\":$PLP,\"startIndex\":2,\"settings\":{\"order\":0}}" >/dev/null
waitfor $WAIT scene_ready "$PR1" || bad "precondition: play-from P1 → $(basename "$(cur path)")"
base_item=$(curl -sf -m 5 "$U/library" | jq -c --arg p "$PS1" '[.[] | select(.videoPath == $p)][0]')
[ "$(echo "$base_item" | jq -r .videoPath)" = "$PS1" ] || bad "precondition: the base's library item: $base_item"
post /library/trash "{\"items\":[$base_item]}" >/dev/null
waitfor $WAIT eval 'c=$(cur path); [ "$c" = "$A" ] || [ "$c" = "$Bc" ]' && ok "trash the base while its preset plays → the rotation moves on to $(basename "$(cur path)") (its presets skipped)" || bad "trash the base mid-rotation: cur $(basename "$(cur path)")"
[ "$(reason_of "$PR1")$(reason_of "$PR2")" = '[true,"Needs its base scene"][true,"Needs its base scene"]' ] \
  && ok "GET /library: both presets \"Needs its base scene\"" || bad "after the base's trash: P1 $(reason_of "$PR1"), P2 $(reason_of "$PR2")"
[ "$(curl -sf -m 5 "$U/playlist/state" | jq -c --arg a "$PR1" --arg b "$PR2" '[.videoPaths | index($a) != null, index($b) != null]')" = '[true,true]' ] \
  && ok "…they stay in the playlist" || bad "the playlist after the base's trash: $(curl -sf -m 5 "$U/playlist/state" | jq -c .videoPaths)"
ns=$(nsch)
for _ in 1 2 3 4; do post /random '{}' >/dev/null; waitfor $WAIT settled; done
[ "$(pr_sched_to "$ns" "$PR1")$(pr_sched_to "$ns" "$PR2")" = 00 ] && [ "$(( $(nsch) - ns ))" -ge 2 ] \
  && ok "/random ×4 never lands on them ($(( $(nsch) - ns )) switches)" || bad "/random after the base's trash: $(pr_sched_to "$ns" "$PR1") to P1, $(pr_sched_to "$ns" "$PR2") to P2 of $(( $(nsch) - ns ))"
err=$(curl -s -m 10 -X POST -H 'Content-Type: application/json' -d "{\"path\":\"$PR1\"}" "$U/apply" | jq -r '.error // empty')
[ "$err" = "Needs its base scene" ] && [ "$(cur path)" != "$PR1" ] && ok "/apply the preset → refused: \"$err\"" || bad "/apply a preset without its base → error \"$err\", cur $(basename "$(cur path)")"
# a playlist of unplayable presets plays nothing and says why; play-from on one is refused with its reason (never quietly
# the item after it); the rotation that plays goes on (it may switch between a and b meanwhile), the saved playlist is untouched
ns=$(nsch); pl0=$(curl -sf -m 5 "$U/playlist/state" | jq -c .videoPaths)
m1=$(post /playlist/play "{\"paths\":[\"$PR1\",\"$PR2\"],\"settings\":{\"order\":0}}" | jq -r '.message // "?"')
m2=$(post /playlist/play-from "{\"paths\":[\"$A\",\"$PR1\"],\"startIndex\":1,\"settings\":{\"order\":0}}" | jq -r '.message // "?"')
sleep 1
c=$(cur path)
[ "$m1" = "Needs its base scene" ] && [ "$m2" = "Needs its base scene" ] && [ "$(pr_sched_to "$ns" "$PR1")$(pr_sched_to "$ns" "$PR2")" = 00 ] \
  && { [ "$c" = "$A" ] || [ "$c" = "$Bc" ]; } && [ "$(curl -sf -m 5 "$U/playlist/state" | jq -c .videoPaths)" = "$pl0" ] \
  && ok "Play [P1, P2] and play-from P1 → refused: \"$m1\", the rotation plays on ($(basename "$c"))" \
  || bad "unplayable presets: Play → \"$m1\", play-from → \"$m2\", switches to P1 $(pr_sched_to "$ns" "$PR1") / P2 $(pr_sched_to "$ns" "$PR2"), cur $(basename "$c"), playlist $(curl -sf -m 5 "$U/playlist/state" | jq -c .videoPaths)"
undo=$(post /library/undo '{}' | jq -c .ok)
[ "$undo" = true ] && [ "$(reason_of "$PR1")$(reason_of "$PR2")" = '[true,null][true,null]' ] && ok "Undo → the base is back, both presets playable" || bad "undo: $undo, P1 $(reason_of "$PR1"), P2 $(reason_of "$PR2")"
ns=$(nsch); hit=0
for _ in 1 2 3 4; do post /next '{}' >/dev/null; waitfor $WAIT settled; c=$(cur path); { [ "$c" = "$PR1" ] || [ "$c" = "$PR2" ]; } && { hit=1; break; }; done
[ $hit = 1 ] && waitfor $WAIT scene_ready "$(cur path)" && ok "…the rotation plays them again ($(basename "$(cur path)"))" || bad "after undo: /next never reached a preset (cur $(basename "$(cur path)"))"
stop_now
post /apply "{\"path\":\"$PR1\"}" >/dev/null; waitfor $WAIT scene_ready "$PR1" || bad "precondition: /apply P1 → $(basename "$(cur path)")"
base_item=$(curl -sf -m 5 "$U/library" | jq -c --arg p "$PS1" '[.[] | select(.videoPath == $p)][0]')
post /library/trash "{\"items\":[$base_item]}" >/dev/null
waitfor $WAIT nothing_shown && ok "trash the base under a single preset wallpaper → it stops" || bad "trash the base × single preset: cur $(basename "$(cur path)")"
post /library/undo '{}' >/dev/null
[ "$(reason_of "$PR1")" = '[true,null]' ] || bad "second undo: P1 $(reason_of "$PR1")"

echo "-- the base back by another way than Undo (the WE auto-import): the rotation plays its presets again, from its new folder"
# Steam delivers the base again (a re-subscription, the required-items prompt) and the WE auto-import links it as
# local/900000001: no Undo, no playlist or settings edit (each pushes the items by itself) between the trash and the /next.
# A one-hour timer: nothing moves but the /next below (advance-on-end would carry a.mp4 on to a preset by itself)
WEF=$T/we-folder; mkdir -p "$WEF"
setting ".WorkshopFolder = \"$WEF\" | .GlobalSwitchWhenVideoEnds = false | .GlobalIntervalSeconds = 3600"
post /playlist/play-from "{\"paths\":$PLP,\"startIndex\":0,\"settings\":{\"order\":0}}" >/dev/null
waitfor $WAIT shows "$A" || bad "precondition: play-from a → $(basename "$(cur path)")"
base_item=$(curl -sf -m 5 "$U/library" | jq -c --arg p "$PS1" '[.[] | select(.videoPath == $p)][0]')
cp "$PS1/project.json" "$T/base-project.json"
post /library/trash "{\"items\":[$base_item]}" >/dev/null
[ "$(reason_of "$PR1")" = '[true,"Needs its base scene"]' ] || bad "precondition: after the trash P1 $(reason_of "$PR1")"
# the rotation's item for a path: "<skip> <scene_dir>" ("-" = none)
item_skip() { ctl get '{"path":"prog:main.items"}' | jq -r --arg p "$1" '.value[]? | select(.path == $p) | "\(.skip) \(.props.scene_dir // "-")"'; }
waitfor $WAIT eval '[ "$(item_skip "$PR1")" = "true -" ]' || bad "precondition: after the trash the rotation's P1 item is \"$(item_skip "$PR1")\", want skipped"
mk_scene "$WEF/900000001" '{"pattern":"solid","rgb":[255,0,0],"native":[640,360]}'
cp "$T/base-project.json" "$WEF/900000001/project.json"
added=$(post /library/sync '{}' | jq -c '.added')
[ "$added" = "[\"$LIB/local/900000001\"]" ] && [ "$(reason_of "$PR1")" = '[true,null]' ] \
  && ok "/library/sync links Steam's base as local/900000001; its presets play again in the Library" || bad "sync of the base: added $added, P1 $(reason_of "$PR1")"
waitfor $WAIT eval '[ "$(item_skip "$PR1")" = "false $LIB/local/900000001" ]' \
  && ok "…the rotation's items follow: P1 no longer skipped, its scene_dir the base's new folder" || bad "the rotation's P1 item after the base came back: \"$(item_skip "$PR1")\""
hit=0
for _ in 1 2 3 4; do post /next '{}' >/dev/null; waitfor $WAIT settled; c=$(cur path); { [ "$c" = "$PR1" ] || [ "$c" = "$PR2" ]; } && { hit=1; break; }; done
[ $hit = 1 ] && waitfor $WAIT scene_ready "$(cur path)" && [ "$(sdir "$(srcIdForPath "$(cur path)")")" = "$LIB/local/900000001" ] \
  && ok "…the rotation reaches its presets again ($(basename "$(cur path)")), loading the base's new folder" \
  || bad "after the base came back by the auto-import: /next ×4 never reached a preset (cur $(basename "$(cur path)"), scene_dir $(sdir "$(srcIdForPath "$(cur path)")"))"
stop_now
setting '.WorkshopFolder = "" | .GlobalSwitchWhenVideoEnds = true | .GlobalIntervalSeconds = 0'
fi

if [ -z "$IT_ONLY" ] || [ "$IT_ONLY" = prewarm ]; then
echo "== scenes built ahead: the backend asks the player to prewarm the library's scenes at a new player, and a scene that lands"
# A scene's first load pays for its shader work; the player's prewarm builds it hidden (docs/player/modules/scene-worker.md
# § The prewarm), but asks only for its rotations' scenes itself. The backend (Web/ScenePrewarmOps.cs) asks `scene.prewarm`
# for the library's newest scenes at every player process it meets, and for each scene as it lands. A prewarm starts only on
# a VRAM reading (a fake one here); a synthetic scene compiles nothing, so its prewarm only leaves the warm mark.
setting '.AllowScenes = true'
PWV=$T/vram-pw.json; printf '{"total_mib":8192,"free_mib":6000,"procs":{}}' > "$PWV"
PW1=$LIB/workshop/900000301
mk_scene "$PW1" '{"pattern":"solid","rgb":[0,255,0],"native":[640,360]}'
pw_ended() { ctl logs '{"kind_prefix":"worker.prewarm_done","limit":10000}' | jq -e --arg p "$1" '[.events[] | select(.path == $p)] | length > 0' >/dev/null; }
pw_why() { echo "prewarm $(ctl probe '{"name":"workers"}' | jq -c '.prewarm | {state, why, queued, started, built, warm, failed}'); backend: $(grep 'scene prewarm' "$XDG_CACHE_HOME/liascape/liascape-player-adapter.log" 2>/dev/null | tail -2 | tr '\n' ' ')"; }
restart_player pw LIASCAPE_PLAYER_POWER_SUPPLY_DIR=$T/no-power LIASCAPE_PLAYER_VRAM_PROBE=fake:$PWV LIASCAPE_PLAYER_VRAM_TIMING=200,600,2000,300,600,3000 LIASCAPE_PLAYER_PREWARM_TIMING=200,20000
curl -sf -m 10 "$U/current" >/dev/null   # the backend meets the new player at its next request
waitfor 30000 pw_ended "$PW1" && ok "a new player process: the backend asks it to build the library's scene ahead, and it does" \
  || bad "a new player: no prewarm of $(basename "$PW1") within 30 s — $(pw_why)"
PWF=$T/we-pw; mkdir -p "$PWF"
mk_scene "$PWF/900000302" '{"pattern":"solid","rgb":[0,0,255],"native":[640,360]}'
setting ".WorkshopFolder = \"$PWF\""
added=$(post /library/sync '{}' | jq -c '.added')
[ "$added" = "[\"$LIB/local/900000302\"]" ] || bad "precondition: /library/sync added $added"
waitfor 30000 pw_ended "$LIB/local/900000302" && ok "a scene that lands (the WE sync): the backend asks for it, the player builds it ahead" \
  || bad "a synced scene: no prewarm of local/900000302 within 30 s — $(pw_why)"
setting '.WorkshopFolder = ""'
fi

if [ -z "$IT_ONLY" ] || [ "$IT_ONLY" = sceneopts ]; then
echo "== a scene's option shows at once while its loudness estimate runs; its sound waits for it"
# The real estimator on a sound never measured, its ffmpeg held until `go` exists: a colour is on the screen meanwhile, a
# sound turned on is not (Player/LiascapePlayerMedia.cs HoldSceneSound). Every order of changes: player-selftest SceneOptionAssertions.
SO=$LIB/workshop/900000401; mkdir -p "$SO/sounds" "$T/held"
mk_scene "$SO" '{"pattern":"solid","rgb":[255,0,0],"native":[640,360],"has_audio":true,"tone_hz":1000,"tone_dbfs":-20}'
rm "$SO/scene.pkg"
printf '{"type":"scene","title":"900000401","file":"scene.json","preview":"preview.png","general":{"properties":{"color":{"type":"color","value":"1 0 0","text":"Color"},"extra":{"type":"bool","value":false,"text":"Extra"}}}}' > "$SO/project.json"
printf '{"objects":[{"id":1,"name":"a","sound":["sounds/a.wav"],"playbackmode":"loop","volume":1.0},{"id":2,"name":"b","sound":["sounds/b.wav"],"playbackmode":"loop","volume":{"user":"extra","value":0.0}}]}' > "$SO/scene.json"
ffmpeg -v error -y -f lavfi -i "sine=frequency=1000:duration=6" -ac 2 "$SO/sounds/a.wav"
ffmpeg -v error -y -f lavfi -i "sine=frequency=330:duration=4" -ac 2 "$SO/sounds/b.wav"
printf '#!/bin/sh\ni=0; while [ ! -e "%s" ] && [ $i -lt 600 ]; do sleep 0.1; i=$((i+1)); done\nexec "%s" "$@"\n' "$T/held/go" "$(command -v ffmpeg)" > "$T/held/ffmpeg"; chmod +x "$T/held/ffmpeg"
so_fp() { jq -r '."900000401".sceneLoudnessFp // empty' "$LIB/workshop/index.json" 2>/dev/null; }
so_key() { ctl get "{\"path\":\"$SOID.loudness_key\"}" | jq -r '.value // empty'; }
so_extra() { live_sp "$SOID" | jq -r '.extra // false'; }
so_set() { post /library/scene-props "{\"path\":\"$SO\",\"name\":\"$1\",\"value\":$2}" >/dev/null || bad "scene-props $1=$2 refused"; }
setting '.AllowScenes = true | .NormalizeAudio = true'
so_path=$PATH; backend_down; PATH=$T/held:$PATH; backend_up backend-sceneopts.log; PATH=$so_path
post /apply "{\"path\":\"$SO\"}" >/dev/null; waitfor $WAIT scene_ready "$SO" || bad "/apply → $(basename "$(cur path)")"
SOID=$(srcIdForPath "$SO")
waitfor $WAIT px_is "$SOID" "255 0 0" || bad "precondition: the scene is red → $(px "$SOID")"
t0=$(ms_now); so_set color '"0 0 1"'
waitfor 4000 px_is "$SOID" "0 0 255" && [ -z "$(so_fp)" ] && ok "a colour is on the screen in $(( $(ms_now) - t0 )) ms, its sound not measured yet" \
  || bad "a colour while the sound is measured: $(px "$SOID"), configuration \"$(so_fp)\""
so_set extra true; so_set color '"0 1 0"'
waitfor 4000 px_is "$SOID" "0 255 0" && sleep 0.5 && [ "$(so_extra)" = false ] && [ -z "$(so_key)" ] && ok "a sound turned on waits for its loudness, the colour clicked after it doesn't" \
  || bad "a sound turned on, then a colour: $(px "$SOID"), extra $(so_extra), key \"$(so_key)\""
: > "$T/held/go"
waitfor 30000 eval '[ "$(so_extra)" = true ] && [ -n "$(so_key)" ] && [ "$(so_key)" = "$(so_fp)" ]' && px_is "$SOID" "0 255 0" && ok "measured: the sound goes on under its own configuration $(so_key), the colour stays" \
  || bad "measured: extra $(so_extra), key $(so_key), index $(so_fp), $(px "$SOID")"
stop_now; setting '.NormalizeAudio = false'
backend_down; backend_up backend-sceneopts2.log
mv "$SO" "$T/"
fi

if [ -z "$IT_ONLY" ] || [ "$IT_ONLY" = screens ]; then
echo "== screens: discovery, identity across replug, new screens follow at once, don't use"
# Every output the player has is a screen setup in screens.json (Player/LiascapePlayerScreens.cs): found again by its
# serial (else make + model + connector) after a replug onto another port, a new one used at once following All, one
# marked "Don't use this screen" out of use on the player, never the last one in use.
SJ=$XDG_CONFIG_HOME/liascape/screens.json
scr() { curl -sf -m 5 "$U/screens"; }
scr_on() { scr | jq -c --arg c "$1" '[.screens[] | select(.connector==$c and .connected)][0] // empty'; }
sid_on() { scr_on "$1" | jq -r '.id // empty'; }
oget() { ctl get "{\"path\":\"$1\"}" 2>/dev/null | jq -r '.value'; }
code_of() { curl -s -o "$T/code.json" -w '%{http_code}' -m 10 -X POST -H 'Content-Type: application/json' -d "$2" "$U$1"; }
setting '.GlobalTransitionEnabled = false'
post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT shows "$A" || bad "precondition: /apply a → $(basename "$(cur path)")"
two_follow() { scr | jq -e '[.screens[] | select(.connected)] as $s | ($s | length) == 2 and ($s | all(.follows and .use)) and ([$s[].connector] | sort) == ["VIRTUAL-1","VIRTUAL-2"]' >/dev/null; }
waitfor $WAIT two_follow && [ -s "$SJ" ] && ok "/screens: VIRTUAL-1 and VIRTUAL-2, both following All and in use; screens.json written" \
  || bad "/screens at start: $(scr | jq -c '[.screens[] | {connector, connected, follows, use}]'), screens.json $( [ -s "$SJ" ] && echo there || echo missing)"
n_setups=$(scr | jq '.screens | length')   # a full run's earlier sections leave setups of their own
ctl headless.add_output '{"name":"VIRTUAL-3","width":320,"height":180,"make":"Acme","model":"X1","description":"Acme X1 SN42 (VIRTUAL-3)"}' >/dev/null
new_seen() { scr_on VIRTUAL-3 | jq -e '.follows and .serial == "SN42" and .name == "X1"' >/dev/null; }
waitfor 2000 new_seen && [ "$(scr | jq '.screens | length')" = $((n_setups + 1)) ] && ok "a new monitor (VIRTUAL-3) is a screen within 2 s: following All, serial SN42 from its description, named X1, one setup more" \
  || bad "VIRTUAL-3 on /screens: $(scr_on VIRTUAL-3)"
shares() { [ "$(oget out:VIRTUAL-3.group)" = all ] && [ -n "$(oget lay:VIRTUAL-1:main.content)" ] && [ "$(oget lay:VIRTUAL-3:main.content)" = "$(oget lay:VIRTUAL-1:main.content)" ]; }
waitfor $WAIT shares && ok "…its group is all and it shows VIRTUAL-1's source" \
  || bad "VIRTUAL-3: group $(oget out:VIRTUAL-3.group), content $(oget lay:VIRTUAL-3:main.content) vs VIRTUAL-1's $(oget lay:VIRTUAL-1:main.content)"
TV=$(sid_on VIRTUAL-3)
post "/screens/$TV" '{"name":"TV"}' >/dev/null
[ "$(jq -r --arg id "$TV" '.Screens[] | select(.Id==$id) | .Name' "$SJ")" = TV ] && ok "POST /screens/$TV {name: TV} → saved in screens.json" \
  || bad "rename: screens.json has $(jq -c --arg id "$TV" '.Screens[] | select(.Id==$id) | .Name' "$SJ")"
ctl headless.remove_output '{"name":"VIRTUAL-3"}' >/dev/null
gone_tv() { scr | jq -e --arg id "$TV" '.screens[] | select(.id==$id) | .connected == false' >/dev/null; }
waitfor 3000 gone_tv && ok "…unplugged: its setup is kept, not connected" || bad "after removing VIRTUAL-3: $(scr | jq -c '[.screens[] | {id, connector, connected}]')"
ctl headless.add_output '{"name":"VIRTUAL-4","width":320,"height":180,"make":"Acme","model":"X1","description":"Acme X1 SN42 (VIRTUAL-4)"}' >/dev/null
back_tv() { scr | jq -e --arg id "$TV" --argjson n $((n_setups + 1)) '(.screens | length) == $n and ([.screens[] | select(.id==$id and .connector=="VIRTUAL-4" and .connected and .name=="TV")] | length) == 1' >/dev/null; }
waitfor 3000 back_tv && ok "the same monitor on another port (VIRTUAL-4) is TV again: same id, connected, no setup more" \
  || bad "replug onto VIRTUAL-4: $(scr | jq -c '[.screens[] | {id, name, connector, connected}]')"
S1=$(sid_on VIRTUAL-1); S2=$(sid_on VIRTUAL-2)
c=$(code_of "/screens/$TV" '{"use":false}')
waitfor 3000 eval '[ "$(oget out:VIRTUAL-4.enabled)" = false ]' && [ "$c" = 200 ] && ok "\"Don't use this screen\" on TV → out:VIRTUAL-4.enabled false" \
  || bad "use:false on TV: $c $(cat "$T/code.json"), out:VIRTUAL-4.enabled $(oget out:VIRTUAL-4.enabled)"
c2=$(code_of "/screens/$S2" '{"use":false}'); c1=$(code_of "/screens/$S1" '{"use":false}')
[ "$c2" = 200 ] && [ "$c1" = 400 ] && grep -q "is the last screen in use" "$T/code.json" && [ "$(oget out:VIRTUAL-1.enabled)" = true ] \
  && ok "…and on the other two: the second (the last in use) answers 400 \"$(jq -r .error "$T/code.json")\", out:VIRTUAL-1 stays in use" \
  || bad "use:false on V2 → $c2, on V1 → $c1 $(cat "$T/code.json"), out:VIRTUAL-1.enabled $(oget out:VIRTUAL-1.enabled)"
# hotplug × "Don't use this screen": the one screen in use unplugged — another comes into use until it is back
ctl headless.remove_output '{"name":"VIRTUAL-1"}' >/dev/null
stand_in() { local c; for c in VIRTUAL-2 VIRTUAL-4; do [ "$(oget "out:$c.enabled")" = true ] && printf '%s ' "$c"; done; }
uses_saved() { jq -c --arg a "$S2" --arg b "$TV" '[.Screens[] | select(.Id==$a or .Id==$b) | .Use]' "$SJ"; }
one_used() { local c; c=$(stand_in); [ "$(wc -w <<<"$c")" = 1 ] && [ "$(oget "cur:${c% }.path")" = "$A" ] && [ "$(uses_saved)" = '[false,false]' ]; }
waitfor 3000 one_used && ok "the last screen in use unplugged → another one ($(stand_in)) shows the wallpaper meanwhile, still saved as not used" \
  || bad "V1 unplugged with V2 and TV not used: in use $(stand_in), V2 shows $(oget cur:VIRTUAL-2.path), V4 $(oget cur:VIRTUAL-4.path), saved $(uses_saved)"
ctl headless.add_output '{"name":"VIRTUAL-1","width":640,"height":360}' >/dev/null
v1_back() { [ "$(oget out:VIRTUAL-1.enabled)" = true ] && [ "$(oget out:VIRTUAL-2.enabled)" = false ] && [ "$(oget out:VIRTUAL-4.enabled)" = false ] && [ -n "$(oget lay:VIRTUAL-1:main.content)" ]; }
waitfor 3000 v1_back && [ "$(sid_on VIRTUAL-1)" = "$S1" ] && ok "…plugged back: VIRTUAL-1 is its screen again and the only one in use, showing the wallpaper" \
  || bad "V1 back: id $(sid_on VIRTUAL-1) (was $S1), enabled V1 $(oget out:VIRTUAL-1.enabled) V2 $(oget out:VIRTUAL-2.enabled) V4 $(oget out:VIRTUAL-4.enabled), content $(oget lay:VIRTUAL-1:main.content)"
for s in "$S2" "$TV"; do post "/screens/$s" '{"use":true}' >/dev/null; done
all_used() { [ "$(oget out:VIRTUAL-2.enabled)$(oget out:VIRTUAL-4.enabled)" = truetrue ]; }
waitfor 3000 all_used && ok "use:true again → both back in use" || bad "use:true: V2 $(oget out:VIRTUAL-2.enabled), V4 $(oget out:VIRTUAL-4.enabled)"
ctl headless.remove_output '{"name":"VIRTUAL-4"}' >/dev/null
c=$(code_of /screens/nope '{"name":"x"}'); [ "$c" = 404 ] && ok "POST /screens/nope → 404" || bad "POST /screens/nope → $c"
c=$(code_of /screens/picked '{"id":"nope"}'); c0=$(code_of /screens/picked "{\"id\":\"$S2\"}")
[ "$c" = 400 ] && [ "$c0" = 200 ] && [ "$(scr | jq -r .picked)" = "$S2" ] && ok "POST /screens/picked: an unknown id → 400, a screen's → picked" \
  || bad "picked: nope → $c, $S2 → $c0, picked $(scr | jq -r .picked)"
post /screens/picked '{"id":"all"}' >/dev/null
c=$(code_of "/screens/$S2" '{"name":"   "}'); [ "$c" = 400 ] && ok "a blank name → 400" || bad "a blank name → $c"
echo "== screens: apply on a screen (most recent wins)"
# A plain Apply on a screen gives it its own wallpaper and leaves the others as they are; Apply on All brings every
# screen back to All (Web/ScreenOps.cs ApplyOn; docs/decisions.md § "The most recent action wins").
S2=$(sid_on VIRTUAL-2)
started_n() { ctl logs '{"kind_prefix":"transition.started","limit":10000}' | jq '.events|length'; }
# the pictures the first switch to $2 after the $1 first ones started from
started_from() { ctl logs '{"kind_prefix":"transition.started","limit":10000}' | jq -r --argjson n "$1" --arg p "$2" '[.events[$n:][] | select(.b.path==$p)][0].a // [] | map(.path) | sort | join(" ")'; }
curj() { curl -sf -m 5 "$U/current"; }
on_out() { oget "cur:$1.path"; }
src_on() { oget "lay:$1:main.content"; }
both_show() { [ "$(on_out VIRTUAL-1)" = "$1" ] && [ "$(on_out VIRTUAL-2)" = "$1" ] && settled; }
post /apply "{\"path\":\"$A\"}" >/dev/null
waitfor $WAIT both_show "$A" && ok "/apply a → both outputs show a" || bad "/apply a: V1 $(basename "$(on_out VIRTUAL-1)"), V2 $(basename "$(on_out VIRTUAL-2)")"
v1src=$(src_on VIRTUAL-1)
ws_listen "$T/ws-screens.log"
waitfor $WAIT eval 'grep -q " 101 " "$T/ws-screens.log"' || bad "WebSocket: $(head -c 300 "$T/ws-screens.log")"
post /apply "{\"path\":\"$Bc\",\"screen\":\"$S2\"}" >/dev/null
own_b() { [ "$(on_out VIRTUAL-2)" = "$Bc" ] && settled; }
if waitfor 3000 own_b && [ "$(on_out VIRTUAL-1)" = "$A" ] && [ "$(src_on VIRTUAL-1)" = "$v1src" ] && [ "$(oget out:VIRTUAL-2.group)" = "$S2" ]; then
  ok "/apply b on $S2 (VIRTUAL-2) → VIRTUAL-2 shows b; VIRTUAL-1 keeps a, the same source; out:VIRTUAL-2.group $S2"
else bad "/apply b on $S2: V2 $(basename "$(on_out VIRTUAL-2)"), V1 $(basename "$(on_out VIRTUAL-1)") src $(src_on VIRTUAL-1) (was $v1src), group $(oget out:VIRTUAL-2.group)"; fi
cj=$(curj)
echo "$cj" | jq -e --arg id "$S2" --arg a "$A" --arg b "$Bc" '.screens[$id] == $b and .path == $a and .all == $a' >/dev/null \
  && scr_on VIRTUAL-2 | jq -e '.follows == false and .playing != null' >/dev/null && scr | jq -e --arg a "$A" '.allPlaying == $a' >/dev/null \
  && ok "/current: screens[$S2] b, path and all a; /screens: $S2 doesn't follow, plays b" \
  || bad "/current $(echo "$cj" | jq -c '{path, all, screens}'), /screens $(scr | jq -c '{allPlaying, s: [.screens[] | {id, follows, playing}]}')"
ws_b() { grep -F '"wallpaper-changed"' "$T/ws-screens.log" | grep -F "\"path\":\"$Bc\"" | grep -qF "\"screen\":\"$S2\""; }
waitfor 3000 ws_b && ok "WS wallpaper-changed {path: b, screen: $S2}" || bad "WS: no wallpaper-changed for b on $S2: $(grep -F wallpaper-changed "$T/ws-screens.log" | tail -3 | tr '\n' ' ')"
grep -F '"wallpaper-changed"' "$T/ws-screens.log" | grep -F "\"path\":\"$Bc\"" | grep -qF '"screen":"all"' \
  && bad "WS: b announced on all too" || ok "…and never on all"
kill "$WSP" 2>/dev/null; WSP=""
c=$(code_of /apply "{\"path\":\"$Bc\",\"screen\":\"nope\"}"); [ "$c" = 409 ] && ok "/apply on an unknown screen → 409" || bad "/apply on screen nope → $c"
n0=$(started_n)
post /apply "{\"path\":\"$C\"}" >/dev/null
all_back() { both_show "$C" && [ "$(oget out:VIRTUAL-2.group)" = all ] && scr | jq -e '[.screens[] | select(.connected)] | all(.follows)' >/dev/null; }
waitfor $WAIT all_back && ok "/apply c on All → both outputs show c, every screen follows All again, out:VIRTUAL-2.group all" \
  || bad "/apply c on All: V1 $(basename "$(on_out VIRTUAL-1)"), V2 $(basename "$(on_out VIRTUAL-2)"), group $(oget out:VIRTUAL-2.group), follows $(scr | jq -c '[.screens[] | .follows]')"
# …each from its own picture: All's old one never comes up on the screen that had its own
[ "$(started_from "$n0" "$C")" = "$(printf '%s\n' "$A" "$Bc" | LC_ALL=C sort | paste -sd' ')" ] && ok "…VIRTUAL-2's switch starts from its own b, not from All's a" \
  || bad "/apply c on All started from [$(started_from "$n0" "$C")], want a and b"
# a screen whose group has no peer and no program: unplugged and plugged back, it shows its own wallpaper again
post /apply "{\"path\":\"$Bc\",\"screen\":\"$S2\"}" >/dev/null; waitfor 3000 own_b || bad "precondition: b on $S2 → $(basename "$(on_out VIRTUAL-2)")"
ctl headless.remove_output '{"name":"VIRTUAL-2"}' >/dev/null; sleep 0.5
ctl headless.add_output '{"name":"VIRTUAL-2","width":320,"height":180}' >/dev/null
waitfor $WAIT own_b && [ "$(on_out VIRTUAL-1)" = "$C" ] && ok "VIRTUAL-2 replugged: its own b again, VIRTUAL-1 keeps c" \
  || bad "VIRTUAL-2 replugged: V2 $(basename "$(on_out VIRTUAL-2)"), V1 $(basename "$(on_out VIRTUAL-1)"), group $(oget out:VIRTUAL-2.group)"
# the one screen left, on its own, goes back on All: nothing else shows All's wallpaper to join, so it is put there
ctl headless.remove_output '{"name":"VIRTUAL-1"}' >/dev/null
waitfor 3000 eval '[ "$(scr | jq "[.screens[] | select(.connected)] | length")" = 1 ]' || bad "precondition: VIRTUAL-1 unplugged"
post /screens/"$S2" '{"follow":true}' >/dev/null
waitfor $WAIT eval '[ "$(on_out VIRTUAL-2)" = "$C" ] && settled' && ok "VIRTUAL-2 alone and back on All → All's c" \
  || bad "VIRTUAL-2 alone, back on All: shows $(basename "$(on_out VIRTUAL-2)") (want $(basename "$C")), group $(oget out:VIRTUAL-2.group)"
ctl headless.add_output '{"name":"VIRTUAL-1","width":640,"height":360}' >/dev/null
waitfor $WAIT eval '[ "$(on_out VIRTUAL-1)" = "$C" ]' || bad "after: VIRTUAL-1 plugged back → $(basename "$(on_out VIRTUAL-1)")"
post /apply "{\"path\":\"$Bc\",\"screen\":\"$S2\"}" >/dev/null; waitfor $WAIT own_b || bad "after: b on $S2 again"
# restore: All's last session and the own screen's both come back
post /stop '{}' >/dev/null; waitfor $WAIT nothing_shown || bad "/stop left $(cur path)"
backend_down; player_quit; restore_cli
restored() { [ "$(on_out VIRTUAL-1)" = "$C" ] && [ "$(on_out VIRTUAL-2)" = "$Bc" ]; }
waitfor 20000 restored && ok "/stop, the player quits, liascape restore → VIRTUAL-1 c (All's last session), VIRTUAL-2 b (its own)" \
  || bad "restore: V1 $(basename "$(on_out VIRTUAL-1)"), V2 $(basename "$(on_out VIRTUAL-2)") ($(tail -3 "$T/cli.log" | tr '\n' ' '))"
# restore × a screen whose own wallpaper can't play now (a scene, scenes off): it says which and exits 1, never a silent 0
cli stop; waitfor $WAIT nothing_shown || bad "precondition: stop → $(cur path)"; player_quit
SFJ=$XDG_CONFIG_HOME/liascape/settings.json; cp "$SJ" "$T/sj.json"; cp "$SFJ" "$T/sfj.json"
NOPLAY=$LIB/workshop/900000202; mk_scene "$NOPLAY" '{"pattern":"solid","rgb":[0,0,255],"native":[640,360]}'
jq --arg id "$S2" --arg p "$NOPLAY" '(.Screens[] | select(.Id==$id) | .Session) = {Playlist: false, Paths: [$p]}' "$SJ" > "$T/j" && mv "$T/j" "$SJ"
jq '.AllowScenes = false' "$SFJ" > "$T/j" && mv "$T/j" "$SFJ"
s2name=$(jq -r --arg id "$S2" '.Screens[] | select(.Id==$id) | .Name' "$SJ")
LIASCAPE_PLAYER_BIN=$HB/liascape-player "$DOTNET" "$DLL" restore > "$T/restore-scr.log" 2>&1; rc=$?; SP=$(sup_pid); CP=$(comp_pid)
[ "$rc" != 0 ] && grep -q "$s2name" "$T/restore-scr.log" && waitfor $WAIT eval '[ "$(on_out VIRTUAL-1)" = "$C" ]' \
  && ok "restore × $s2name's own wallpaper that can't play → exit $rc naming it, All's last session back all the same" \
  || bad "restore × a screen's wallpaper that can't play: exit $rc, V1 $(basename "$(on_out VIRTUAL-1)"), said: $(tail -c 300 "$T/restore-scr.log")"
# …and with scenes on, on a screen that doesn't allow them: its saved scene is refused there too, never started
jq --arg id "$S2" '(.Screens[] | select(.Id==$id) | .AllowScenes) = false' "$SJ" > "$T/j" && mv "$T/j" "$SJ"
jq '.AllowScenes = true' "$SFJ" > "$T/j" && mv "$T/j" "$SFJ"
LIASCAPE_PLAYER_BIN=$HB/liascape-player "$DOTNET" "$DLL" restore > "$T/restore-scr2.log" 2>&1; rc=$?; SP=$(sup_pid); CP=$(comp_pid)
sleep 1
[ "$rc" != 0 ] && grep -q "doesn't allow scenes" "$T/restore-scr2.log" && ! on_out VIRTUAL-2 | grep -qF "$NOPLAY" \
  && ok "restore × $s2name's saved scene, scenes on but not on $s2name → exit $rc saying so, VIRTUAL-2 never shows it" \
  || bad "restore × a screen that doesn't allow scenes: exit $rc, V2 $(basename "$(on_out VIRTUAL-2)"), said: $(tail -c 300 "$T/restore-scr2.log")"
cp "$T/sj.json" "$SJ"; cp "$T/sfj.json" "$SFJ"; rm -rf "$NOPLAY"
backend_up backend-screens.log
post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT both_show "$A" || bad "after: /apply a on All → V2 $(basename "$(on_out VIRTUAL-2)")"
echo "== screens: a stop with every screen on its own wallpaper"
O1=$(sid_on VIRTUAL-1); O2=$(sid_on VIRTUAL-2)
own_both() { [ "$(on_out VIRTUAL-1)" = "$A" ] && [ "$(on_out VIRTUAL-2)" = "$Bc" ] && settled; }
own_apply() {
  post /apply "{\"path\":\"$A\",\"screen\":\"$O1\"}" >/dev/null; post /apply "{\"path\":\"$Bc\",\"screen\":\"$O2\"}" >/dev/null
  waitfor $WAIT own_both || bad "precondition: a on $O1, b on $O2 → V1 $(basename "$(on_out VIRTUAL-1)"), V2 $(basename "$(on_out VIRTUAL-2)")"
}
# (a stop the stall swallowed is checked on every output, though All has none here: self-test StopScopeAssertions — here
# a stall makes the backend fall back to a fresh player, which shows nothing either way)
# stopped, then a screen of its own unplugged and plugged back: nothing comes back on it, its saved wallpaper neither
own_apply; stop_now
ctl headless.remove_output '{"name":"VIRTUAL-2"}' >/dev/null; sleep 0.5
ctl headless.add_output '{"name":"VIRTUAL-2","width":320,"height":180}' >/dev/null
sleep 3
blank_on() { local v; v=$(on_out "$1"); [ -z "$v" ] || [ "$v" = null ]; }
blank_on VIRTUAL-2 && blank_on VIRTUAL-1 && ok "stopped, then $O2 replugged → it stays blank (its saved wallpaper isn't put back)" \
  || bad "stopped, then a replug: V2 $(basename "$(on_out VIRTUAL-2)"), V1 $(basename "$(on_out VIRTUAL-1)")"
post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT both_show "$A" || bad "after: /apply a on All → V1 $(basename "$(on_out VIRTUAL-1)"), V2 $(basename "$(on_out VIRTUAL-2)")"
echo "== screens: a playlist per screen"
# A screen of its own plays its own playlist: one program per output set (`prog:<id>` on `outs:<id>`, Player/PlayerProgram.cs)
# beside All's `prog:main` on `outs:all`; a Play on All ends it, a crash brings both back (Review Focus 4).
ALOG=$XDG_CACHE_HOME/liascape/liascape-player-adapter.log
commits_of() { ctl logs '{"kind_prefix":"program.current","limit":10000}' | jq --arg id "$1" '[.events[] | select(.id==$id)] | length'; }
prog_has() { ctl state | jq -e --arg id "$1" '[.programs[] | select(.id==$id)] | length == 1' >/dev/null; }
prog_gone() { ! prog_has "$1"; }
pl_play() {   # $1 = paths JSON, $2 = screen id ("" = All); $PL_FX = more of its settings (its own transition: off without)
  local scr=""; [ -n "$2" ] && scr=",\"screen\":\"$2\""
  post /playlist/play "{\"paths\":$1,\"settings\":{\"overrideGlobalSettings\":true,\"switchWhenVideoEnds\":false,\"intervalSeconds\":2${PL_FX:-}}$scr}" >/dev/null
}
post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT both_show "$A" || bad "precondition: /apply a on All → V2 $(basename "$(on_out VIRTUAL-2)")"
S2=$(sid_on VIRTUAL-2); v1src=$(src_on VIRTUAL-1); bar0=$(curl -sf -m 5 "$U/playlist/state" | jq -c .videoPaths)
P2=prog:$S2
pl_play "[\"$Bc\",\"$C\"]" "$S2"
waitfor $WAIT prog_has "$P2" || bad "/playlist/play on $S2: no $P2 ($(ctl state | jq -c '[.programs[].id]'))"
[ "$(oget "$P2.outputs")" = "outs:$S2" ] && ok "/playlist/play on $S2 → $P2 on outs:$S2" || bad "$P2.outputs $(oget "$P2.outputs")"
c0=$(commits_of "$P2"); sleep 5; c1=$(commits_of "$P2")
[ $((c1 - c0)) -ge 2 ] && [ "$(src_on VIRTUAL-1)" = "$v1src" ] && [ "$(on_out VIRTUAL-1)" = "$A" ] \
  && ok "$P2 switched $((c1 - c0)) times in 5 s; VIRTUAL-1 kept a, the same source" \
  || bad "$P2: $((c1 - c0)) commits in 5 s; V1 $(basename "$(on_out VIRTUAL-1)") src $(src_on VIRTUAL-1) (was $v1src)"
curl -sf -m 5 "$U/playlist/state?screen=$S2" | jq -e --arg b "$Bc" --arg c "$C" '.videoPaths == [$b, $c]' >/dev/null \
  && [ "$(curl -sf -m 5 "$U/playlist/state" | jq -c .videoPaths)" = "$bar0" ] \
  && ok "/playlist/state?screen=$S2 holds [b, c]; All's bar unchanged" \
  || bad "playlist state: $S2's $(curl -sf -m 5 "$U/playlist/state?screen=$S2" | jq -c .videoPaths), All's $(curl -sf -m 5 "$U/playlist/state" | jq -c .videoPaths) (was $bar0)"
# next on one screen moves only its program; next on All moves All (a single wallpaper: the library's next) and every own
post /playlist/state?screen=$S2 "{\"settings\":{\"intervalSeconds\":600}}" >/dev/null; sleep 0.5   # still, so a commit is the verb's
c0=$(commits_of "$P2"); post /next "{\"screen\":\"$S2\"}" >/dev/null
moved() { [ "$(commits_of "$P2")" -gt "$c0" ]; }
waitfor 3000 moved && [ "$(src_on VIRTUAL-1)" = "$v1src" ] && ok "/next on $S2 → only $P2 moved" \
  || bad "/next on $S2: $P2 commits $(commits_of "$P2") (was $c0), V1 src $(src_on VIRTUAL-1) (was $v1src)"
# the library's next needs a library: a run of the screens sections alone has none from the sections before
[ -n "$(lib_import "$D" "screens next")" ] || bad "precondition: /library/import of d"
c0=$(commits_of "$P2"); post /next '{}' >/dev/null
v1_moved() { [ "$(on_out VIRTUAL-1)" != "$A" ] && settled; }
waitfor $WAIT v1_moved && waitfor 3000 moved && ok "/next on All → VIRTUAL-1 stepped the library ($(basename "$(on_out VIRTUAL-1)")) and $P2 moved" \
  || bad "/next on All: V1 $(basename "$(on_out VIRTUAL-1)"), $P2 commits $(commits_of "$P2") (was $c0)"
# a removal from the library leaves a screen's own playlist too, shown or not, and its Undo puts it back where it was
LBc=$(lib_import "$Bc" "screens bee"); LC=$(lib_import "$C" "screens cee")
post /playlist/play "{\"paths\":[\"$LBc\",\"$LC\"],\"settings\":{\"overrideGlobalSettings\":true,\"switchWhenVideoEnds\":false,\"intervalSeconds\":600},\"screen\":\"$S2\"}" >/dev/null
waitfor $WAIT eval '[ "$(on_out VIRTUAL-2)" = "$LBc" ] && settled' || bad "precondition: $S2 plays bee from [bee, cee] → $(basename "$(on_out VIRTUAL-2)")"
bar2() { curl -sf -m 5 "$U/playlist/state?screen=$S2" | jq -c '[.videoPaths[] | split("/") | .[-1]]'; }
items2() { ctl get "{\"path\":\"$P2.items\"}" | jq -c '[.value[]?.path | split("/") | .[-1]]'; }
want_bc="[\"$(basename "$LBc")\"]"; want_bcc="[\"$(basename "$LBc")\",\"$(basename "$LC")\"]"
item=$(curl -sf -m 5 "$U/library" | jq -c --arg p "$LC" '[.[] | select(.videoPath==$p)][0]')
post /library/trash "{\"items\":[$item]}" >/dev/null
waitfor 3000 eval '[ "$(bar2)" = "$want_bc" ] && [ "$(items2)" = "$want_bc" ]' && [ "$(on_out VIRTUAL-2)" = "$LBc" ] \
  && ok "trash of cee while $S2 shows bee → gone from $S2's bar and $P2's items, bee plays on" \
  || bad "trash of a screen playlist's item not shown: bar $(bar2), items $(items2), V2 $(basename "$(on_out VIRTUAL-2)")"
post /library/undo '{}' >/dev/null
waitfor 3000 eval '[ "$(bar2)" = "$want_bcc" ] && [ "$(items2)" = "$want_bcc" ]' && ok "…Undo → cee back in $S2's bar and items, where it was" \
  || bad "undo: $S2's bar $(bar2), items $(items2) (want $want_bcc)"
# the shown item trashed and only a scene left where the screen has scenes off: it follows All, never steps onto nothing
SCN2=$LIB/workshop/900000203; mk_scene "$SCN2" '{"pattern":"solid","rgb":[0,255,0],"native":[640,360]}'
post /screens/"$S2" '{"allowScenes":false}' >/dev/null
post /playlist/play "{\"paths\":[\"$LBc\",\"$SCN2\"],\"settings\":{\"overrideGlobalSettings\":true,\"switchWhenVideoEnds\":false,\"intervalSeconds\":600},\"screen\":\"$S2\"}" >/dev/null
waitfor $WAIT eval '[ "$(on_out VIRTUAL-2)" = "$LBc" ] && settled' || bad "precondition: $S2 plays bee from [bee, a scene] → $(basename "$(on_out VIRTUAL-2)")"
item=$(curl -sf -m 5 "$U/library" | jq -c --arg p "$LBc" '[.[] | select(.videoPath==$p)][0]')
post /library/trash "{\"items\":[$item]}" >/dev/null
follows2() { scr_on VIRTUAL-2 | jq -e '.follows == true' >/dev/null && [ "$(oget out:VIRTUAL-2.group)" = all ]; }
waitfor 5000 follows2 && ok "trash of the shown bee, only a scene left on $S2 (scenes off there) → $S2 follows All" \
  || bad "trash with no survivor playable on $S2: follows $(scr_on VIRTUAL-2 | jq -c .follows), group $(oget out:VIRTUAL-2.group), V2 $(basename "$(on_out VIRTUAL-2)")"
post /library/undo '{}' >/dev/null; post /screens/"$S2" '{"allowScenes":true}' >/dev/null; rm -rf "$SCN2"
# a Play on All: every screen follows All again, the screen's program ends
pl_play "[\"$Bc\",\"$C\"]" "$S2"; waitfor $WAIT prog_has "$P2" || bad "precondition: $P2 before the Play on All"
pl_play "[\"$A\",\"$D\"]" ""
all_prog() { prog_gone "$P2" && prog_has prog:main && [ "$(oget out:VIRTUAL-2.group)" = all ] && [ "$(src_on VIRTUAL-2)" = "$(src_on VIRTUAL-1)" ]; }
waitfor $WAIT all_prog && ok "/playlist/play on All → $P2 gone, out:VIRTUAL-2.group all, both outputs show prog:main's item" \
  || bad "play on All: progs $(ctl state | jq -c '[.programs[].id]'), group $(oget out:VIRTUAL-2.group), V1 $(src_on VIRTUAL-1) V2 $(src_on VIRTUAL-2)"
# two programs through a compositor crash: both back on their own outputs, no group set again (nothing differed)
pl_play "[\"$Bc\",\"$C\"]" "$S2"; waitfor $WAIT prog_has "$P2" || bad "precondition: $P2 again"
[ "$(oget prog:main.outputs)" = outs:all ] || bad "prog:main.outputs $(oget prog:main.outputs)"
snap_both() { jq -e --arg id "$P2" '[.programs[] | select(.current_path != null) | .id] | contains(["prog:main", $id])' "$SNAP" >/dev/null 2>&1; }
waitfor 20000 snap_both || bad "precondition: both programs' items in the snapshot ($(jq -c '[.programs[] | {id, current_path}]' "$SNAP"))"
sleep 1; mark=$(wc -l < "$ALOG"); cp0=$(comp_pid); kill -9 "$cp0"
back() { [ -n "$(comp_pid)" ] && [ "$(comp_pid)" != "$cp0" ] && prog_has prog:main && prog_has "$P2" && [ "$(oget out:VIRTUAL-2.group)" = "$S2" ]; }
if waitfor 10000 back; then
  sleep 2
  tail -n +"$((mark + 1))" "$ALOG" | grep -q 'screens: set out:.*\.group' \
    && bad "after the crash the adapter set a group again: $(tail -n +"$((mark + 1))" "$ALOG" | grep 'screens: set' | head -2 | tr '\n' ' ')" \
    || ok "compositor crash with two programs → prog:main (outs:$(oget prog:main.outputs | cut -d: -f2)) and $P2 back, out:VIRTUAL-2.group $S2, no group set again"
else bad "crash: pid $(comp_pid) (was $cp0), progs $(ctl state | jq -c '[.programs[].id]'), group $(oget out:VIRTUAL-2.group)"; fi
# Follow All while it plays its own: its program ends, it shows All's
post /screens/"$S2" '{"follow":true}' >/dev/null
followed() { prog_gone "$P2" && [ "$(oget out:VIRTUAL-2.group)" = all ] && [ "$(src_on VIRTUAL-2)" = "$(src_on VIRTUAL-1)" ]; }
waitfor $WAIT followed && ok "{follow: true} on $S2 → $P2 gone, VIRTUAL-2 shows VIRTUAL-1's picture" \
  || bad "follow: progs $(ctl state | jq -c '[.programs[].id]'), V1 $(src_on VIRTUAL-1) V2 $(src_on VIRTUAL-2)"
c=$(code_of "/screens/$S2" '{"follow":false}'); [ "$c" = 400 ] && ok "{follow: false} → 400" || bad "{follow: false} → $c"
# restore: the screen's own playlist comes back
pl_play "[\"$Bc\",\"$C\"]" "$S2"; waitfor $WAIT prog_has "$P2" || bad "precondition: $P2 once more"
post /stop '{}' >/dev/null; waitfor $WAIT nothing_shown || bad "/stop left $(cur path)"
backend_down; player_quit; restore_cli
waitfor 20000 prog_has "$P2" && [ "$(oget "$P2.outputs")" = "outs:$S2" ] && ok "/stop, the player quits, liascape restore → $P2 back on outs:$S2" \
  || bad "restore: progs $(ctl state | jq -c '[.programs[].id]') ($(tail -3 "$T/cli.log" | tr '\n' ' '))"
backend_up backend-screens2.log
post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT both_show "$A" || bad "after: /apply a on All → V2 $(basename "$(on_out VIRTUAL-2)")"
echo "== screens: a saved playlist renamed and deleted"
# Every bar saved as the playlist follows its rename, delete and Undo (Web/AppOps.cs NameBars), its running program's key
# with it, and nothing on screen switches: V2 and a third screen (TV, by its serial) play Pair, All plays Solo; then All's bar
# is saved as Pair too. The bars' files without a player: scripts/test-saved-playlists.sh § screens.
ctl headless.add_output '{"name":"VIRTUAL-4","width":320,"height":180,"make":"Acme","model":"X1","description":"Acme X1 SN42 (VIRTUAL-4)"}' >/dev/null
waitfor $WAIT eval '[ -n "$(sid_on VIRTUAL-4)" ]' || bad "precondition: a third screen"
S3=$(sid_on VIRTUAL-4); P3=prog:$S3; S2=$(sid_on VIRTUAL-2); P2=prog:$S2
STILL='{"overrideGlobalSettings":true,"switchWhenVideoEnds":false,"intervalSeconds":600}'   # no switch of its own meanwhile
pl_named() {  # $1 = paths JSON, $2 = the saved name, $3 = "all" or a screen's id: into its bar, then played
  post /playlist/save "{\"name\":\"$2\",\"playlist\":{\"videoPaths\":$1,\"settings\":$STILL,\"name\":\"$2\"}}" >/dev/null
  post "/playlist/state?screen=$3" "{\"videoPaths\":$1,\"settings\":$STILL,\"name\":\"$2\"}" >/dev/null
  post /playlist/play "{\"paths\":$1,\"settings\":$STILL,\"screen\":\"$3\"}" >/dev/null
}
pl_named "[\"$A\",\"$D\"]" Solo all; waitfor $WAIT eval 'prog_has prog:main && settled' || bad "precondition: Solo on All"
pl_named "[\"$Bc\",\"$C\"]" Pair "$S2"; pl_named "[\"$Bc\",\"$C\"]" Pair "$S3"
keys() { echo "$(oget "$P2.key") $(oget "$P3.key") $(oget prog:main.key)"; }
keys_are() { [ "$(keys)" = "$1" ]; }
bars() { local t; for t in "$S2" "$S3" all; do curl -sf -m 5 "$U/playlist/state?screen=$t" | jq -r '.name // "" | if . == "" then "-" else . end'; done | paste -sd' '; }
waitfor $WAIT eval 'keys_are "name:Pair name:Pair name:Solo" && [ "$(on_out VIRTUAL-2)" = "$Bc" ] && [ "$(on_out VIRTUAL-4)" = "$Bc" ] && settled' \
  || bad "precondition: Pair on two screens, Solo on All: keys $(keys), V2 $(basename "$(on_out VIRTUAL-2)"), V4 $(basename "$(on_out VIRTUAL-4)")"
switches() { echo "$(commits_of "$P2") $(commits_of "$P3") $(commits_of prog:main)"; }
sw0=$(switches)
follow() {  # $1 = what was done, $2 = the keys wanted, $3 = the bars' names wanted
  waitfor 3000 keys_are "$2"; sleep 0.3
  [ "$(keys)" = "$2" ] && [ "$(bars)" = "$3" ] && [ "$(switches)" = "$sw0" ] && ok "$1 → keys $2, bars $3, no switch" \
    || bad "$1: keys $(keys) (want $2), bars $(bars) (want $3), switches $(switches) (were $sw0)"
}
post /playlist/rename '{"name":"Pair","newName":"Duo"}' >/dev/null
follow "Pair renamed Duo: both its screens follow, All's Solo doesn't" "name:Duo name:Duo name:Solo" "Duo Duo Solo"
post /playlist/delete '{"name":"Duo"}' >/dev/null
follow "Duo deleted: both are unsaved playlists, each with its own key" "bar:$S2 bar:$S3 name:Solo" "- - Solo"
post /library/undo '{}' >/dev/null
follow "…its Undo names both again" "name:Duo name:Duo name:Solo" "Duo Duo Solo"
# All's shared bar and a screen's own, saved as the same playlist (the third screen's as another one)
post "/playlist/state?screen=$S3" '{"name":"Solo"}' >/dev/null; post /playlist/state '{"name":"Duo"}' >/dev/null
waitfor 3000 keys_are "name:Duo name:Solo name:Duo" || bad "precondition: Duo on All and $S2: keys $(keys)"
post /playlist/rename '{"name":"Duo","newName":"Pair"}' >/dev/null
follow "Duo of All and one screen renamed Pair" "name:Pair name:Solo name:Pair" "Pair Solo Pair"
post /playlist/delete '{"name":"Pair"}' >/dev/null
follow "…deleted" "bar:$S2 name:Solo bar" "- Solo -"
post /library/undo '{}' >/dev/null
follow "…its Undo" "name:Pair name:Solo name:Pair" "Pair Solo Pair"
# a screen following All plays the list it was shown (All's): its copy has All's name, not the one its own bar last had; a list
# and a name saved to its own bar first are its own (pl_named above)
post /playlist/state '{"name":"Solo"}' >/dev/null; post /screens/"$S2" '{"follow":true}' >/dev/null
waitfor $WAIT prog_gone "$P2" || bad "precondition: $S2 follows All"
post /playlist/play "{\"paths\":[\"$A\",\"$D\"],\"settings\":$STILL,\"screen\":\"$S2\",\"listOf\":\"all\"}" >/dev/null
waitfor $WAIT eval '[ "$(oget "$P2.key")" = name:Solo ]'
[ "$(oget "$P2.key") $(bars)" = "name:Solo Solo Solo Solo" ] && ok "All's list played on a screen following it → its own bar (last named Pair) has All's name" \
  || bad "All's list played on $S2: key $(oget "$P2.key"), bars $(bars) (want name:Solo, Solo Solo Solo)"
for t in "$S2" "$S3" all; do post "/playlist/state?screen=$t" '{"name":null}' >/dev/null; done
ctl headless.remove_output '{"name":"VIRTUAL-4"}' >/dev/null
post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT both_show "$A" || bad "after: /apply a on All → V2 $(basename "$(on_out VIRTUAL-2)")"
echo "== screens: per-screen settings live"
# A screen of its own plays with its own volume, speed, frame-rate cap and fit (`override ?? screen ?? global`, the
# resolver's one computation: Player/LiascapePlayerMedia.cs Desired), a muted screen's is silent (`gain.screen`), a screen's "Allow scenes" off refuses scenes where it shows them (Player/ScreenRules.cs).
S1=$(sid_on VIRTUAL-1); S2=$(sid_on VIRTUAL-2)
gvol=$(curl -sf -m 5 "$U/settings" | jq -r .volume)
gget() { oget "$(src_on "$1").gain.$2"; }
gain_is() { local v; v=$(gget "$1" "$2"); [ -n "$v" ] && [ "$v" != null ] && near "$v" "$3" 0.05; }
post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT both_show "$A" || bad "precondition: /apply a on All"
post /apply "{\"path\":\"$Bc\",\"screen\":\"$S2\"}" >/dev/null
v2own() { [ "$(on_out VIRTUAL-2)" = "$Bc" ] && [ "$(on_out VIRTUAL-1)" = "$A" ] && settled; }
waitfor $WAIT v2own || bad "precondition: /apply b on $S2 → V2 $(basename "$(on_out VIRTUAL-2)")"
post /screens/"$S2" '{"volume":40}' >/dev/null
waitfor 3000 gain_is VIRTUAL-2 user "$(dB 40)" && gain_is VIRTUAL-1 user "$(dB "$gvol")" \
  && ok "{volume: 40} on $S2 → its source at VolumeDb(40), VIRTUAL-1's at the global $gvol" \
  || bad "{volume: 40}: V2 gain.user $(gget VIRTUAL-2 user) (want $(dB 40)), V1 $(gget VIRTUAL-1 user) (want $(dB "$gvol"))"
post /screens/"$S2" '{"volume":null}' >/dev/null
waitfor 3000 gain_is VIRTUAL-2 user "$(dB "$gvol")" && ok "{volume: null} → back to the global" || bad "{volume: null}: V2 gain.user $(gget VIRTUAL-2 user)"
# a screen's own drag: only its sources move, nothing saved
post /preview "{\"volume\":20,\"screen\":\"$S2\"}" >/dev/null
waitfor 3000 gain_is VIRTUAL-2 user "$(dB 20)" && gain_is VIRTUAL-1 user "$(dB "$gvol")" \
  && [ "$(curl -sf -m 5 "$U/screens" | jq -r --arg id "$S2" '.screens[] | select(.id==$id) | .volume')" = null ] \
  && ok "/preview {volume: 20, screen} → only VIRTUAL-2's source moved, nothing saved" \
  || bad "/preview screen: V2 $(gget VIRTUAL-2 user) (want $(dB 20)), V1 $(gget VIRTUAL-1 user), saved $(curl -sf -m 5 "$U/screens" | jq -c --arg id "$S2" '.screens[] | select(.id==$id) | .volume')"
# two screens' drags one after the other: the second leaves the first's value alone
post /apply "{\"path\":\"$A\",\"screen\":\"$S1\"}" >/dev/null; waitfor $WAIT eval '[ "$(on_out VIRTUAL-1)" = "$A" ] && settled' || bad "precondition: a on $S1 as its own"
post /preview "{\"volume\":20,\"screen\":\"$S1\"}" >/dev/null; waitfor 3000 gain_is VIRTUAL-1 user "$(dB 20)" || bad "precondition: /preview 20 on $S1 → V1 $(gget VIRTUAL-1 user)"
post /preview "{\"volume\":30,\"screen\":\"$S2\"}" >/dev/null
waitfor 3000 gain_is VIRTUAL-2 user "$(dB 30)" && gain_is VIRTUAL-1 user "$(dB 20)" \
  && ok "/preview 20 on $S1, then 30 on $S2 → V1 keeps 20, V2 at 30" \
  || bad "two screens' drags: V1 $(gget VIRTUAL-1 user) (want $(dB 20)), V2 $(gget VIRTUAL-2 user) (want $(dB 30))"
post /screens/"$S1" '{"follow":true}' >/dev/null; waitfor $WAIT eval '[ "$(on_out VIRTUAL-1)" = "$A" ] && settled' || bad "after: $S1 follows All again → V1 $(on_out VIRTUAL-1)"
post /screens/"$S2" '{"volume":null}' >/dev/null; waitfor 3000 gain_is VIRTUAL-2 user "$(dB "$gvol")" || true
# a muted screen
post /screens/"$S2" '{"muted":true}' >/dev/null
waitfor 3000 gain_is VIRTUAL-2 screen -96 && gain_is VIRTUAL-1 screen 0 \
  && ok "{muted: true} on $S2 → its gain.screen −96, VIRTUAL-1's 0" || bad "muted: V2 gain.screen $(gget VIRTUAL-2 screen), V1 $(gget VIRTUAL-1 screen)"
post /screens/"$S2" '{"muted":false}' >/dev/null
waitfor 3000 gain_is VIRTUAL-2 screen 0 && ok "{muted: false} → 0" || bad "unmuted: V2 gain.screen $(gget VIRTUAL-2 screen)"
echo "== screens: who is heard"
# "Sound from" (`/screens/all {soundFrom}`): the first entry that applies is heard, the others at the player's `gain.heard`
# −96 (src/player/src/heard.rs), worked out again by the player on every change, with no backend too.
sound() { post /screens/all "{\"soundFrom\":$1}" >/dev/null; }
sees() { curl -sf -m 5 "$U/screens" | jq -r --arg a "$S1" --arg b "$S2" '(.screens | map({(.id): .heard}) | add) as $h | "\(.soundBy) \($h[$a]),\($h[$b])"'; }   # the entry, S1 heard, S2 heard
heard() { gain_is VIRTUAL-1 heard "$1" && gain_is VIRTUAL-2 heard "$2"; }   # V1's gain, V2's
h_ok() {   # $1 / $2 = V1's / V2's gain, $3 = what
  waitfor 5000 heard "$1" "$2" && ok "$3" || bad "$3: V1 $(gget VIRTUAL-1 heard) V2 $(gget VIRTUAL-2 heard) (want $1 / $2), by $(oget player.sound_by) — $(ctl get '{"path":"player.sound_from"}' | jq -c .value)"; }
STILL=$T/still.png; ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=red:s=320x180" -frames:v 1 "$STILL"
list0=$(curl -sf -m 5 "$U/screens" | jq -c .soundFrom)
[ "$(jq -r '"\(.[0]) \(.[-2]) \(.[-1])"' <<<"$list0")" = "$S1 all loudest" ] && ok "the list by default: the first screen on top, All screens and Loudest last ($list0)" || bad "default list $list0"
h_ok 0 -96 "by default only the first screen is heard"
waitfor 3000 eval '[ "$(sees)" = "$S1 true,false" ]' && ok "/screens says who is heard: $(sees)" || bad "/screens: $(sees) (want $S1 true,false)"
sound "[\"$S2\",\"$S1\",\"all\",\"loudest\"]"; h_ok -96 0 "Only $S2 on top → VIRTUAL-2 alone"
post /apply "{\"path\":\"$STILL\",\"screen\":\"$S2\"}" >/dev/null; waitfor $WAIT eval '[ "$(on_out VIRTUAL-2)" = "$STILL" ] && settled' || bad "precondition: a still on $S2"
waitfor 3000 gain_is VIRTUAL-1 heard 0 && ok "a still on $S2 has no sound → the next entry, VIRTUAL-1" || bad "a still on $S2: V1 $(gget VIRTUAL-1 heard)"
post /apply "{\"path\":\"$Bc\",\"screen\":\"$S2\"}" >/dev/null; waitfor $WAIT v2own || bad "precondition: b back on $S2"
h_ok -96 0 "…and a video there again → VIRTUAL-2 again"
sound "[\"all\",\"$S2\",\"$S1\",\"loudest\"]"; h_ok 0 0 "All screens on top → both"
sound "[\"loudest\",\"$S2\",\"$S1\",\"all\"]"
post /screens/"$S2" '{"volume":5}' >/dev/null; h_ok 0 -96 "Loudest, $S2 at volume 5 → VIRTUAL-1"
post /settings '{"volume":40}' >/dev/null; post /screens/"$S2" '{"volume":90}' >/dev/null; h_ok -96 0 "…at volume 90 over the global 40 → VIRTUAL-2"
post /screens/"$S2" '{"muted":true}' >/dev/null; h_ok 0 -96 "…muted → VIRTUAL-1"
post /screens/"$S2" '{"muted":false}' >/dev/null
post /apply "{\"path\":\"$LBc\",\"screen\":\"$S2\"}" >/dev/null; waitfor $WAIT eval '[ "$(on_out VIRTUAL-2)" = "$LBc" ] && settled' || bad "precondition: the library's b on $S2"
h_ok -96 0 "…the library's b there → VIRTUAL-2"
post /library/volume "{\"path\":\"$LBc\",\"intValue\":3}" >/dev/null; h_ok 0 -96 "…that wallpaper's own volume 3 → VIRTUAL-1"
post /library/volume "{\"path\":\"$LBc\",\"intValue\":null}" >/dev/null; h_ok -96 0 "…its own volume gone → VIRTUAL-2"
post /apply "{\"path\":\"$Bc\",\"screen\":\"$S2\"}" >/dev/null; waitfor $WAIT v2own || bad "after: b on $S2 again"
post /settings "{\"volume\":$gvol}" >/dev/null
post /screens/"$S2" '{"volume":null}' >/dev/null
sound "[\"$S1\",\"$S2\",\"all\",\"loudest\"]"; h_ok 0 -96 "Only $S1 on top again"
ctl headless.remove_output '{"name":"VIRTUAL-1"}' >/dev/null
waitfor 5000 gain_is VIRTUAL-2 heard 0 && ok "VIRTUAL-1 unplugged → VIRTUAL-2" || bad "V1 unplugged: V2 $(gget VIRTUAL-2 heard)"
[ "$(curl -sf -m 5 "$U/screens" | jq -r '.soundFrom[0]')" = "$S1" ] && ok "…its entry stays on top for its return" || bad "unplugged: list $(curl -sf -m 5 "$U/screens" | jq -c .soundFrom)"
ctl headless.add_output '{"name":"VIRTUAL-1","width":640,"height":360,"hz":60}' >/dev/null
waitfor $WAIT v2own || bad "VIRTUAL-1 plugged in again shows $(basename "$(on_out VIRTUAL-1)")"
h_ok 0 -96 "…plugged in again → VIRTUAL-1"
c=$(code_of /screens/all '{"soundFrom":"first"}'); [ "$c" = 400 ] && ok "{soundFrom: \"first\"} → 400" || bad "{soundFrom: \"first\"} → $c"
# a rotation with the app closed: the player alone passes over an item without sound and comes back
pl_play "[\"$A\",\"$STILL\"]" ""; post /playlist/state '{"settings":{"intervalSeconds":600}}' >/dev/null
waitfor $WAIT eval '[ "$(on_out VIRTUAL-1)" = "$A" ] && settled' || bad "precondition: [a, still] on All"
post /apply "{\"path\":\"$Bc\",\"screen\":\"$S2\"}" >/dev/null; waitfor $WAIT v2own || bad "precondition: b on $S2 beside the rotation"
h_ok 0 -96 "a rotation on All, b on $S2 → All's"
sndev() { ctl logs '{"kind_prefix":"sound.heard","limit":10000}' | jq '.events|length'; }
backend_down
ctl program.next '{"id":"prog:main"}' >/dev/null; waitfor $WAIT eval '[ "$(on_out VIRTUAL-1)" = "$STILL" ] && settled' || bad "no backend: the rotation's still never came"
waitfor 3000 gain_is VIRTUAL-2 heard 0 && ok "no backend: the rotation's still has no sound → VIRTUAL-2" || bad "no backend, a still: V2 $(gget VIRTUAL-2 heard)"
ctl program.next '{"id":"prog:main"}' >/dev/null; waitfor $WAIT v2own || bad "no backend: the rotation's a never came"
h_ok 0 -96 "no backend: its video again → VIRTUAL-1"
n0=$(sndev); backend_up backend-sound.log
waitfor 5000 eval '[ "$(sees)" = "$S1 true,false" ]' && heard 0 -96 && [ "$(sndev)" = "$n0" ] && ok "the backend back: the same screen heard, nothing switched" \
  || bad "the backend back: $(sees), $(( $(sndev) - n0 )) switches of who is heard"
post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT both_show "$A" || bad "after: a on All"
waitfor 3000 gain_is VIRTUAL-1 heard 0 && [ "$(sees)" = "null true,true" ] && ok "both follow All → both heard, no entry" || bad "both follow All: $(sees), V1 $(gget VIRTUAL-1 heard)"
sound "[\"all\",\"$S1\",\"$S2\",\"loudest\"]"
post /apply "{\"path\":\"$Bc\",\"screen\":\"$S2\"}" >/dev/null; waitfor $WAIT v2own || bad "after: b on $S2 again"
# fit per screen
fit0=$(oget lay:VIRTUAL-1:main.fit); fit2=$([ "$fit0" = fit ] && echo fill || echo fit)   # not the one it has
post /screens/"$S2" "{\"fit\":\"$fit2\"}" >/dev/null
fit_is() { [ "$(oget lay:VIRTUAL-2:main.fit)" = "$fit2" ] && [ "$(oget lay:VIRTUAL-1:main.fit)" = "$fit0" ]; }
waitfor 3000 fit_is && ok "{fit: $fit2} on $S2 → lay:VIRTUAL-2:main.fit $fit2, VIRTUAL-1 keeps $fit0" \
  || bad "fit: V2 $(oget lay:VIRTUAL-2:main.fit), V1 $(oget lay:VIRTUAL-1:main.fit) (was $fit0)"
post /screens/"$S2" '{"fit":null}' >/dev/null
# a follower's sound is All's
c=$(code_of "/screens/$S1" '{"volume":10}')
[ "$c" = 400 ] && jq -e '.error | test("follows All")' "$T/code.json" >/dev/null && ok "{volume} on a follower → 400 ($(jq -r .error "$T/code.json"))" \
  || bad "{volume} on a follower → $c $(cat "$T/code.json")"
# scene frame rate on every output
post /settings '{"sceneFps":30}' >/dev/null
fps30() { near "$(oget out:VIRTUAL-1.scene_fps)" 30 && near "$(oget out:VIRTUAL-2.scene_fps)" 30; }   # the player answers 30.0
waitfor 3000 fps30 && ok "/settings {sceneFps: 30} → out:VIRTUAL-1/2.scene_fps 30" \
  || bad "sceneFps: V1 $(oget out:VIRTUAL-1.scene_fps), V2 $(oget out:VIRTUAL-2.scene_fps)"
post /settings '{"sceneFps":15}' >/dev/null
# "Allow scenes" off on a follower: All plays no scenes
SCN=$LIB/workshop/900000201; mk_scene "$SCN" '{"pattern":"solid","rgb":[255,0,0],"native":[640,360]}'
setting '.AllowScenes = true'
post /screens/"$S1" '{"allowScenes":false}' >/dev/null
c=$(code_of /apply "{\"path\":\"$SCN\"}")
[ "$c" = 409 ] && jq -e '.error | test("doesn.t allow scenes")' "$T/code.json" >/dev/null && ok "a scene on All while a follower has scenes off → 409 ($(jq -r .error "$T/code.json"))" \
  || bad "scene apply on All → $c $(cat "$T/code.json")"
[ "$(curl -sf -m 5 "$U/screens" | jq -r .scenesBlockedOnAll)" != null ] && ok "/screens names why All plays no scenes" || bad "/screens .scenesBlockedOnAll null"
pl_play "[\"$A\",\"$SCN\"]" ""
scn_skip() { [ "$(ctl get '{"path":"prog:main.items"}' | jq -r --arg p "$SCN" '.value[]? | select(.path == $p) | .skip')" = "$1" ]; }
waitfor $WAIT scn_skip true && ok "prog:main's scene item skipped while blocked" || bad "blocked: the scene's skip $(ctl get '{"path":"prog:main.items"}' | jq -c '[.value[]? | {path, skip}]')"
post /screens/"$S1" '{"allowScenes":true}' >/dev/null
waitfor 3000 scn_skip false && ok "{allowScenes: true} → its skip false again" || bad "unblocked: skip $(ctl get '{"path":"prog:main.items"}' | jq -c '[.value[]? | {path, skip}]')"
# "Allow scenes" off on a screen of its own: its library next passes over scenes (never plays one, never saves one)
LJ=$(curl -sf -m 5 "$U/library" | jq -c '[.[] | {p: .videoPath, s: (.isScene // false)}]')
X=$(echo "$LJ" | jq -r --arg s "$SCN" '. as $l | ($l | map(.p) | index($s)) as $i | ($l | length) as $n | [range(1; $n + 1) | $l[(($i - .) % $n + $n) % $n]] | map(select(.s | not)) | .[0].p // empty')
EXP=$(echo "$LJ" | jq -r --arg x "$X" '. as $l | ($l | map(.p) | index($x)) as $i | ($l | length) as $n | [range(1; $n + 1) | $l[($i + .) % $n]] | map(select(.s | not)) | .[0].p // empty')
[ -n "$X" ] && [ -n "$EXP" ] || bad "precondition: no video before the scene in the library ($LJ)"
post /apply "{\"path\":\"$X\",\"screen\":\"$S2\"}" >/dev/null; waitfor $WAIT eval '[ "$(on_out VIRTUAL-2)" = "$X" ] && settled' || bad "precondition: $X on $S2 → $(on_out VIRTUAL-2)"
post /screens/"$S2" '{"allowScenes":false}' >/dev/null
post /next "{\"screen\":\"$S2\"}" >/dev/null
sess2() { jq -r --arg id "$S2" '.Screens[] | select(.Id==$id) | .Session.Paths[0] // empty' "$SJ"; }
waitfor $WAIT eval '[ "$(on_out VIRTUAL-2)" = "$EXP" ] && settled' && [ "$(sess2)" = "$EXP" ] \
  && ok "{allowScenes: false} on $S2, /next → $(basename "$EXP"), past the scene after $(basename "$X") (shown and saved)" \
  || bad "next on a screen with scenes off: V2 $(on_out VIRTUAL-2), its session $(sess2) (want $EXP, never $SCN)"
post /screens/"$S2" '{"allowScenes":true}' >/dev/null
echo "== screens: --screen and the keybind reach"
# `liascape next|previous|random|toggle-loop-current --screen <name|connector|all>` acts on that screen; without it the
# keybind reach decides (`/screens/all {keybinds}`: every screen, or the picked one). Web/ScreenOps.cs ScreenTarget, Program.cs.
P2=prog:$S2
pl_play "[\"$A\",\"$D\"]" ""; waitfor $WAIT prog_has prog:main || bad "precondition: prog:main"
pl_play "[\"$Bc\",\"$C\"]" "$S2"; waitfor $WAIT prog_has "$P2" || bad "precondition: $P2"
# still, so a commit is the command's
post /playlist/state '{"settings":{"intervalSeconds":600}}' >/dev/null
post "/playlist/state?screen=$S2" '{"settings":{"intervalSeconds":600}}' >/dev/null; sleep 1
step_moves() {   # $1 = label, $2 / $3 = prog:main / $P2 should move (1 / 0), the rest = the command
  local label=$1 wm=$2 w2=$3; shift 3
  m0=$(commits_of prog:main); p0=$(commits_of "$P2")
  "$@"
  moved_as() { [ "$(( $(commits_of prog:main) > m0 ))" = "$wm" ] && [ "$(( $(commits_of "$P2") > p0 ))" = "$w2" ]; }
  if waitfor 5000 moved_as && sleep 1 && moved_as; then ok "$label"
  else bad "$label: prog:main $(commits_of prog:main) commits (was $m0), $P2 $(commits_of "$P2") (was $p0) — $(tail -2 "$T/cli.log" | tr '\n' ' ')"; fi
}
scli() { LIASCAPE_PLAYER_BIN=$HB/liascape-player cli "$@"; }
step_moves "liascape next --screen $S2 → only $P2 moved" 0 1 scli next --screen "$S2"
step_moves "liascape next --screen VIRTUAL-1 → only All's prog:main moved" 1 0 scli next --screen VIRTUAL-1
scli next --screen nope; rc=$?
[ "$rc" = 1 ] && tail -1 "$T/cli.log" | grep -q 'no screen "nope" (screens: ' && ok "--screen nope → exit 1, $(tail -1 "$T/cli.log")" \
  || bad "--screen nope → exit $rc, $(tail -1 "$T/cli.log")"
scli toggle-pause --screen "$S2"; rc=$?
[ "$rc" = 2 ] && tail -1 "$T/cli.log" | grep -q 'toggle-pause acts on every screen' && ok "toggle-pause --screen → exit 2, $(tail -1 "$T/cli.log")" \
  || bad "toggle-pause --screen → exit $rc, $(tail -1 "$T/cli.log")"
scli kill --screen "$S2"; rc=$?
shows_some() { local v; v=$(on_out "$1"); [ -n "$v" ] && [ "$v" != null ]; }
[ "$rc" = 2 ] && tail -1 "$T/cli.log" | grep -q 'kill acts on every screen' && shows_some VIRTUAL-1 && shows_some VIRTUAL-2 \
  && ok "kill --screen → exit 2, $(tail -1 "$T/cli.log"); both screens still show" \
  || bad "kill --screen → exit $rc, $(tail -1 "$T/cli.log"); V1 $(on_out VIRTUAL-1), V2 $(on_out VIRTUAL-2)"
post /screens/all '{"keybinds":"picked"}' >/dev/null; post /screens/picked "{\"id\":\"$S2\"}" >/dev/null
step_moves "keybinds act on the picked screen ($S2): bare liascape next → only $P2 moved" 0 1 scli next
post /screens/all '{"keybinds":"all"}' >/dev/null
step_moves "keybinds act on every screen: bare liascape next → prog:main and $P2 moved" 1 1 scli next
# with the app closed the command runs here, and agrees
backend_down
step_moves "no backend: liascape next --screen $S2 → only $P2 moved" 0 1 scli next --screen "$S2"
# the loop it holds is the player's: one set with the app closed is in the next backend's view, on its own place alone, and
# one a command ends there is gone from it
scli toggle-loop-current --screen "$S2"
[ "$(oget "$P2.keep")" = true ] || bad "no backend: toggle-loop-current --screen $S2 → $P2.keep $(oget "$P2.keep") — proved nothing"
backend_up backend-screens3.log
loops() { scr | jq -c --arg id "$S2" '[.allLooping, (.screens[] | select(.id == $id) | .looping)]'; }
waitfor 5000 eval '[ "$(loops)" = "[false,true]" ]' && ok "a loop set on $S2 with the app closed → the new backend's /screens says so, All's not" \
  || bad "a loop set with the app closed: [allLooping, $S2's looping] $(loops) (want [false,true])"
scli toggle-loop-current --screen "$S2"
waitfor 5000 eval '[ "$(loops)" = "[false,false]" ]' && ok "…let go by a command → gone from it" || bad "let go: $(loops) (want [false,false])"
echo "== screens: the focused screen"
# "Keybinds act on: The focused screen" and `--screen focused`: the compositor says which one it is (Helpers/FocusedOutput.cs).
# Stand-ins for Hyprland's socket in this test's own runtime dir ($T/rt), $T/focus.<signature> naming the output each one
# gives (`hang`: it never answers); no compositor runs here
knows() { curl -sf -m 5 "$U/screens" | jq -r .knowsFocus; }
[ "$(knows)" = false ] && ok "no compositor to ask → /screens knowsFocus false" || bad "no compositor: knowsFocus $(knows)"
scli next --screen focused; rc=$?
[ "$rc" = 1 ] && tail -1 "$T/cli.log" | grep -q "can't tell which screen has the focus: only Hyprland and Sway say so" \
  && ok "--screen focused with none → exit 1, $(tail -1 "$T/cli.log")" || bad "--screen focused with none → exit $rc, $(tail -1 "$T/cli.log")"
post /screens/all '{"keybinds":"focused"}' >/dev/null
step_moves "keybinds act on the focused screen, no compositor to ask: bare next → every screen" 1 1 scli next
cat > "$T/fake-hypr.py" <<'EOF'
import json, os, socket, sys, time
path, focus = sys.argv[1:]
os.makedirs(os.path.dirname(path), exist_ok=True)
s = socket.socket(socket.AF_UNIX); s.bind(path); s.listen(8)
while True:
    c, _ = s.accept()
    try:
        c.recv(64); on = open(focus).read().strip()
        if on == "hang": time.sleep(3)
        else: c.sendall(json.dumps([{"name": n, "make": "", "model": "", "serial": "", "focused": n == on} for n in ("VIRTUAL-1", "VIRTUAL-2", "DP-9")]).encode())
    except OSError: pass
    c.close()
EOF
fake_hypr() {   # $1 = its signature, $2 = the output with the focus; its pid in $FHP
  echo "$2" > "$T/focus.$1"
  python3 "$T/fake-hypr.py" "$T/rt/hypr/$1/.socket.sock" "$T/focus.$1" & FHP=$!
  waitfor 5000 eval '[ -S "$T/rt/hypr/'"$1"'/.socket.sock" ]' && sleep 0.2 || bad "precondition: no stand-in compositor $1"
}
fake_hypr runs VIRTUAL-2; FH1=$FHP
[ "$(knows)" = true ] && ok "a compositor that answers → knowsFocus true, in a backend started without its environment" || bad "a compositor runs: knowsFocus $(knows)"
step_moves "the focus on VIRTUAL-2: bare liascape next → only $P2 moved" 0 1 scli next
step_moves "…the launcher's own request the same" 0 1 "$ROOT/scripts/liascape" next
echo VIRTUAL-1 > "$T/focus.runs"
step_moves "the focus moved to VIRTUAL-1: bare next → only All's prog:main moved" 1 0 scli next
step_moves "--screen VIRTUAL-2 over the rule → only $P2 moved" 0 1 scli next --screen VIRTUAL-2
fake_hypr press VIRTUAL-2; FH2=$FHP
touch "$T/rt/hypr/runs"   # the newest: what a backend that wasn't told would ask
step_moves "a key pressed in another session than the newest → that one's focused screen, $P2" 0 1 env HYPRLAND_INSTANCE_SIGNATURE=press "$ROOT/scripts/liascape" next
kill "$FH2" 2>/dev/null; wait "$FH2" 2>/dev/null
echo DP-9 > "$T/focus.runs"
step_moves "the focus on an output Liascape doesn't use: bare next → every screen" 1 1 scli next
scli next --screen focused; rc=$?
[ "$rc" = 1 ] && tail -1 "$T/cli.log" | grep -q "the screen with the focus, DP-9, isn't one Liascape uses" \
  && ok "…--screen focused → exit 1, $(tail -1 "$T/cli.log")" || bad "…--screen focused → exit $rc, $(tail -1 "$T/cli.log")"
echo hang > "$T/focus.runs"
step_moves "a compositor that hangs: bare next → every screen" 1 1 scli next
echo VIRTUAL-2 > "$T/focus.runs"; sleep 3   # the stand-in is through its hang
post /screens/all '{"keybinds":"all"}' >/dev/null
step_moves "--screen focused over the rule \"every screen\" → only $P2 moved" 0 1 scli next --screen focused
backend_down
step_moves "no backend: --screen focused → only $P2 moved" 0 1 scli next --screen focused
backend_up backend-screens3b.log
kill "$FH1" 2>/dev/null; wait "$FH1" 2>/dev/null; rm -rf "${T:?}/rt/hypr"
[ "$(knows)" = false ] && ok "the compositor gone → knowsFocus false" || bad "the compositor gone: knowsFocus $(knows)"
echo "== screens: a wallpaper set per screen"
# A library wallpaper's own volume, speed and scene properties on one place ("all" = the screens following All, else a
# screen): there first, then its own everywhere, then the screen's, then the global (LibMeta.At, LiascapePlayerMedia Desired).
# The same wallpaper on All and on a screen of its own is a source each, so neither gets the other's.
S1=$(sid_on VIRTUAL-1); S2=$(sid_on VIRTUAL-2); P2=prog:$S2; gvol=$(curl -sf -m 5 "$U/settings" | jq -r .volume)
lib_of() { curl -sf -m 5 "$U/library" | jq -c --arg p "$1" '.[] | select(.videoPath==$p) | {v: .volumeOverride, s: .speedOverride, screens}'; }
pv() { post /library/volume "{\"path\":\"$1\",\"intValue\":$3,\"place\":\"$2\"}" >/dev/null; }   # its volume on a place
vols_are() { gain_is VIRTUAL-1 user "$(dB "$1")" && gain_is VIRTUAL-2 user "$(dB "$2")"; }
vols() { echo "V1 $(gget VIRTUAL-1 user), V2 $(gget VIRTUAL-2 user)"; }
vols_ok() { waitfor 3000 vols_are "$1" "$2" && ok "$3" || bad "$3: $(vols) (want $1 % / $2 %: $(dB "$1") / $(dB "$2"))"; }
bee_both() { [ "$(on_out VIRTUAL-1)" = "$LBc" ] && [ "$(on_out VIRTUAL-2)" = "$LBc" ] && settled && [ "$(src_on VIRTUAL-1)" != "$(src_on VIRTUAL-2)" ]; }
post /apply "{\"path\":\"$LBc\"}" >/dev/null; waitfor $WAIT both_show "$LBc" || bad "precondition: bee on All"
post /apply "{\"path\":\"$LBc\",\"screen\":\"$S2\"}" >/dev/null
waitfor $WAIT bee_both && ok "bee on All and on $S2 as its own: a source each ($(src_on VIRTUAL-1), $(src_on VIRTUAL-2))" || bad "bee on both: $(on_out VIRTUAL-2), sources $(src_on VIRTUAL-1) $(src_on VIRTUAL-2)"
c=$(code_of /library/volume "{\"path\":\"$LBc\",\"intValue\":10,\"place\":\"$S2\"}"); [ "$c" = 409 ] && ok "a place on a wallpaper that is the same everywhere → 409 ($(jq -r .error "$T/code.json"))" || bad "place, not per screen → $c"
srcs0="$(src_on VIRTUAL-1) $(src_on VIRTUAL-2)"
c=$(code_of /library/per-screen "{\"path\":\"$LBc\",\"on\":true}"); sleep 0.5
[ "$c" = 200 ] && vols_are "$gvol" "$gvol" && [ "$(lib_of "$LBc" | jq -c .screens)" = "{}" ] && ok "Set per screen → nothing changes: $(vols)" || bad "per-screen on → $c, $(vols), $(lib_of "$LBc")"
c=$(code_of /library/volume "{\"path\":\"$LBc\",\"intValue\":10,\"place\":\"nope\"}"); [ "$c" = 404 ] && ok "a screen nobody knows → 404" || bad "place nope → $c"
pv "$LBc" "$S2" 30; vols_ok "$gvol" 30 "30 % on $S2 → its source alone"
post /preview "{\"volume\":55,\"paths\":[\"$LBc\"],\"place\":\"all\"}" >/dev/null; vols_ok 55 30 "a drag for All (55 %) → VIRTUAL-1's source alone"
[ "$(lib_of "$LBc" | jq -c '.screens.all')" = null ] && ok "…nothing saved" || bad "a drag saved: $(lib_of "$LBc")"
pv "$LBc" all 60; vols_ok 60 30 "…let go at 60 % → both keep their own"
post /library/speed "{\"path\":\"$LBc\",\"doubleValue\":1.5,\"place\":\"$S2\"}" >/dev/null
spd_are() { near "$(oget "$(src_on VIRTUAL-1).speed")" "$1" && near "$(oget "$(src_on VIRTUAL-2).speed")" "$2"; }
waitfor 3000 spd_are 1 1.5 && ok "1.5× on $S2 → its source alone" || bad "speed: V1 $(oget "$(src_on VIRTUAL-1).speed"), V2 $(oget "$(src_on VIRTUAL-2).speed")"
[ "$(src_on VIRTUAL-1) $(src_on VIRTUAL-2)" = "$srcs0" ] && ok "…all on the same two sources" || bad "sources $srcs0 → $(src_on VIRTUAL-1) $(src_on VIRTUAL-2)"
post /screens/"$S2" '{"volume":70}' >/dev/null; sleep 0.5; vols_ok 60 30 "$S2's own 70 % is under the wallpaper's there"
pv "$LBc" "$S2" null; vols_ok 60 70 "its volume there reset → $S2's 70 %"
post /screens/"$S2" '{"volume":null}' >/dev/null; pv "$LBc" "$S2" 5; vols_ok 60 5 "5 % on $S2"
sound "[\"loudest\",\"$S2\",\"$S1\",\"all\"]"; h_ok 0 -96 "Loudest: 60 % on All, 5 % on $S2 → VIRTUAL-1"
pv "$LBc" "$S2" 90; h_ok -96 0 "…90 % on $S2 → VIRTUAL-2"
sound "[\"all\",\"$S1\",\"$S2\",\"loudest\"]"
# the volume keys are for what All plays
setting '.VolumeKeyTarget = "auto"'; scli volume up; vols_ok 65 90 "liascape volume up → All's 60 % to 65 %, $S2 keeps its own"
# back on All it is All's; its own again, its value is there again
post /screens/"$S2" '{"follow":true}' >/dev/null; waitfor $WAIT both_show "$LBc" || bad "precondition: $S2 follows All"
vols_ok 65 65 "$S2 follows All → All's 65 % on it"
post /apply "{\"path\":\"$LBc\",\"screen\":\"$S2\"}" >/dev/null; waitfor $WAIT bee_both || bad "precondition: bee on $S2 again"
vols_ok 65 90 "…its own wallpaper again → its 90 %"
ctl headless.remove_output '{"name":"VIRTUAL-2"}' >/dev/null; sleep 0.7
ctl headless.add_output '{"name":"VIRTUAL-2","width":320,"height":180}' >/dev/null
waitfor $WAIT bee_both || bad "precondition: VIRTUAL-2 back with bee"; vols_ok 65 90 "unplugged and back → 90 %"
kill -9 "$(comp_pid)"; waitfor $WAIT eval '[ -n "$(comp_pid)" ] && bee_both' || bad "precondition: the player back after a crash"; CP=$(comp_pid)
vols_ok 65 90 "the player crashed and restarted → the same"
backend_down; backend_up backend-perscreen1.log; sleep 1; vols_ok 65 90 "the app restarted → the same"
# a rotation on the screen, the app closed: each next item takes its value there
post /library/per-screen "{\"path\":\"$LC\",\"on\":true}" >/dev/null; pv "$LC" "$S2" 25
pl_play "[\"$LBc\",\"$LC\"]" "$S2"; post "/playlist/state?screen=$S2" '{"settings":{"intervalSeconds":600}}' >/dev/null
waitfor $WAIT eval '[ "$(on_out VIRTUAL-2)" = "$LBc" ] && settled' && waitfor $WAIT prog_has "$P2" || bad "precondition: [bee, cee] on $S2"
vols_ok 65 90 "a playlist on $S2: bee at its 90 %"
pv "$LC" "$S2" 35; sleep 0.5; backend_down
ctl program.next "{\"id\":\"$P2\"}" >/dev/null; waitfor $WAIT eval '[ "$(on_out VIRTUAL-2)" = "$LC" ] && settled' || bad "no backend: cee never came"
vols_ok 65 35 "no backend: the next, cee, at its own 35 % there (saved while bee played)"
ctl program.next "{\"id\":\"$P2\"}" >/dev/null; waitfor $WAIT eval '[ "$(on_out VIRTUAL-2)" = "$LBc" ] && settled' || bad "no backend: bee never came back"
vols_ok 65 90 "…and bee again at 90 %"
backend_up backend-perscreen2.log
# the same on every screen again: All's stay, the rest go, Undo has them
j=$(post /library/per-screen "{\"path\":\"$LBc\",\"on\":false}"); vols_ok 65 65 "Same everywhere → All's 65 % everywhere"
jq -e '.lost and .screens == null and .volumeOverride == 65 and .undo.depth > 0' <<<"$j" >/dev/null && near "$(oget "$(src_on VIRTUAL-2).speed")" 1 && ok "…$S2's values are gone, Undo has them" || bad "per-screen off → $j, V2's speed $(oget "$(src_on VIRTUAL-2).speed")"
j=$(post /library/undo '{}'); vols_ok 65 90 "Undo → $S2's 90 % back"
[ "$(jq -r .kind <<<"$j")" = screens ] && waitfor 3000 spd_are 1 1.5 && ok "…its 1.5× too" || bad "undo → $j"
# a switch with an effect there: the next one comes in at its value for the screen; the old one keeps its own to the end,
# also while All's is being changed
# (its bar has its own settings from the playlists above, transitions off: it follows the global ones here, whose rotation
# must not switch to cee by itself first, at bee's end: the wipe would then be from cee to cee)
setting '.GlobalTransitionEnabled = true | .GlobalTransitionEffectIds = ["wipeLeft"] | .GlobalTransitionDurationMs = 6000 | .GlobalSwitchWhenVideoEnds = false | .GlobalIntervalSeconds = 600'
post "/playlist/state?screen=$S2" '{"settings":{"overrideGlobalSettings":false}}' >/dev/null
old=$(src_on VIRTUAL-2); post /apply "{\"path\":\"$LC\",\"screen\":\"$S2\"}" >/dev/null
mid() { ctl state | jq -c --arg o "$old" --arg c "$LC" '. as $s | [.transitions[] | select(.phase == "running" and $s.graph[.to].path == $c)][0] | select(.) | [$s.graph[$o].gain.user, $s.graph[$o].speed, $s.graph[.to].gain.user]'; }
mid_is() { python3 -c "import json,sys; m=json.loads(sys.argv[1]); sys.exit(any(abs(a-b)>0.05 for a,b in zip(m, map(float, sys.argv[2:]))))" "$(mid)" "$@" 2>/dev/null; }
waitfor $WAIT mid_is "$(dB 90)" 1.5 "$(dB 35)" && ok "a wipe to cee on $S2 → cee in at its 35 %, bee still at 90 % and 1.5×" || bad "mid-switch [bee's gain, speed, cee's gain]: $(mid) (want $(dB 90), 1.5, $(dB 35))"
pv "$LBc" all 50; waitfor 3000 gain_is VIRTUAL-1 user "$(dB 50)"; m=$(mid)
[ -n "$m" ] && mid_is "$(dB 90)" 1.5 "$(dB 35)" && gain_is VIRTUAL-1 user "$(dB 50)" && ok "…All's bee to 50 % meanwhile → VIRTUAL-1's source alone" || bad "All's change mid-switch: $m → $(mid), $(vols)"
setting '.GlobalTransitionEnabled = false | .GlobalTransitionEffectIds = ["fade"] | .GlobalTransitionDurationMs = 300 | .GlobalSwitchWhenVideoEnds = true | .GlobalIntervalSeconds = 0'; pv "$LBc" all 65
waitfor 12000 eval '[ "$(on_out VIRTUAL-2)" = "$LC" ] && settled' || bad "the wipe never ended"; vols_ok 65 35 "…and cee at 35 % after it"
post /apply "{\"path\":\"$LBc\",\"screen\":\"$S2\"}" >/dev/null; waitfor $WAIT bee_both || bad "after: bee on $S2 again"
# without a place: everywhere
post /library/volume "{\"path\":\"$LBc\",\"intValue\":45}" >/dev/null; vols_ok 45 45 "a volume with no place → every screen"
[ "$(lib_of "$LBc" | jq -c '[.v, (.screens | map_values(.volume)), .screens[].speed]')" = "[45,{\"$S2\":null},1.5]" ] && ok "…still set per screen, its speed there untouched" || bad "no place: $(lib_of "$LBc")"
for l in "$LBc" "$LC"; do post /library/per-screen "{\"path\":\"$l\",\"on\":false}" >/dev/null; post /library/volume "{\"path\":\"$l\",\"intValue\":null}" >/dev/null; post /library/speed "{\"path\":\"$l\",\"doubleValue\":null}" >/dev/null; done
# a scene's properties, and with them its loudness
SPX=$LIB/workshop/900000212; mk_scene "$SPX" '{"pattern":"solid","rgb":[0,128,255],"native":[640,360],"has_audio":true,"tone_hz":1000,"tone_dbfs":-20}'; rm "$SPX/scene.pkg"; mkdir -p "$SPX/sounds"   # its loose scene.json is what the estimate reads
printf '{"type":"scene","title":"900000212","file":"scene.json","preview":"preview.png","general":{"properties":{"extra":{"type":"bool","value":false,"text":"Extra"}}}}' > "$SPX/project.json"
printf '{"objects":[{"id":1,"name":"a","sound":["sounds/a.wav"],"playbackmode":"loop","volume":1.0},{"id":2,"name":"b","sound":["sounds/b.wav"],"playbackmode":"loop","volume":{"user":"extra","value":0.0}}]}' > "$SPX/scene.json"
ffmpeg -v error -y -f lavfi -i "sine=frequency=1000:duration=6" -af volume=0.8 -ac 2 "$SPX/sounds/a.wav"
ffmpeg -v error -y -f lavfi -i "sine=frequency=330:duration=4" -ac 2 "$SPX/sounds/b.wav"
setting '.NormalizeAudio = true | .NormalizeTargetLufs = -14'
post /library/scene-loudness/estimate "{\"paths\":[\"$SPX\"]}" >/dev/null
spx_fp() { jq -r '."900000212".sceneLoudnessFp // empty' "$LIB/workshop/index.json"; }
waitfor 30000 eval '[ -n "$(spx_fp)" ]' || bad "precondition: the scene never estimated"
post /apply "{\"path\":\"$SPX\"}" >/dev/null; waitfor $WAIT both_show "$SPX" || bad "precondition: the scene on All"
post /apply "{\"path\":\"$SPX\",\"screen\":\"$S2\"}" >/dev/null
sc_both() { [ "$(on_out VIRTUAL-2)" = "$SPX" ] && settled && [ "$(src_on VIRTUAL-1)" != "$(src_on VIRTUAL-2)" ] && [ "$(oget cur:VIRTUAL-2.ready)" = true ]; }
waitfor $WAIT sc_both || bad "precondition: the scene on $S2 as its own"
post /library/per-screen "{\"path\":\"$SPX\",\"on\":true}" >/dev/null
a=$(src_on VIRTUAL-1); b=$(src_on VIRTUAL-2); k0=$(oget "$a.loudness_key"); n0=$(oget "$a.gain.normalize"); w=$(wpid "$b")
extra() { live_sp "$1" | jq -c .extra; }
xa=$(extra "$a")
post /library/scene-props/preview "{\"path\":\"$SPX\",\"name\":\"extra\",\"value\":true,\"place\":\"$S2\"}" >/dev/null
waitfor 3000 eval '[ "$(extra "$b")" = true ]' && [ "$(extra "$a")" = "$xa" ] && ok "a property tried on $S2 → its source alone" || bad "preview: V1 $(live_sp "$a"), V2 $(live_sp "$b")"
post /library/scene-props "{\"path\":\"$SPX\",\"name\":\"extra\",\"value\":true,\"place\":\"$S2\"}" >/dev/null
rekeyed() { local k; k=$(oget "$b.loudness_key"); [ -n "$k" ] && [ "$k" != "$k0" ] && python3 -c "import sys; sys.exit(0 if float('$(oget "$b.gain.normalize")') < float('$n0') - 0.2 else 1)"; }
waitfor 10000 rekeyed && [ "$(extra "$a")" = "$xa" ] && [ "$(oget "$a.loudness_key")" = "$k0" ] && near "$(oget "$a.gain.normalize")" "$n0" \
  && ok "…saved: $S2's sound is measured and levelled as that configuration ($n0 → $(oget "$b.gain.normalize") dB), All's as before" \
  || bad "saved: V1 $(live_sp "$a") $(oget "$a.loudness_key") $(oget "$a.gain.normalize") (was $k0 $n0), V2 $(live_sp "$b") $(oget "$b.loudness_key") $(oget "$b.gain.normalize")"
[ "$(src_on VIRTUAL-1) $(src_on VIRTUAL-2) $(wpid "$b")" = "$a $b $w" ] && [ "$(spx_fp)" = "$k0" ] && ok "…on the same two sources and worker" || bad "sources $a $b → $(src_on VIRTUAL-1) $(src_on VIRTUAL-2), worker $w → $(wpid "$b"), fp $(spx_fp)"
props_at() { curl -sf -m 5 --get --data-urlencode "path=$SPX" ${1:+--data-urlencode "place=$1"} "$U/library/scene-props" | jq -c '.props[] | [.value, .overridden]'; }
[ "$(props_at "$S2") $(props_at all)" = "[true,true] [false,false]" ] && ok "/library/scene-props says each place's" || bad "scene-props: $S2 $(props_at "$S2"), all $(props_at all)"
post /apply "{\"path\":\"$SPX\",\"screen\":\"$S2\"}" >/dev/null
waitfor $WAIT eval '[ "$(src_on VIRTUAL-2)" != "$b" ] && sc_both'; b=$(src_on VIRTUAL-2)
[ "$(extra "$b")" = true ] && [ "$(oget "$b.loudness_key")" != "$k0" ] && ok "applied there again → a new source opens with them" || bad "applied again: $(live_sp "$b"), key $(oget "$b.loudness_key") (All's $k0)"
post /library/scene-props "{\"path\":\"$SPX\",\"name\":\"extra\",\"reset\":true,\"place\":\"$S2\"}" >/dev/null
waitfor 5000 eval '[ "$(extra "$b")" != true ] && [ "$(oget "$b.loudness_key")" = "$k0" ]' && ok "reset there → the wallpaper's own again" || bad "reset: $(live_sp "$b"), key $(oget "$b.loudness_key") (want $k0)"
setting '.NormalizeAudio = false'
post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT both_show "$A" || bad "after: a on All"
echo "== screens: what plays across replugs, restarts and screens out of use"
S1=$(sid_on VIRTUAL-1); S2=$(sid_on VIRTUAL-2); P2=prog:$S2
unplug() { ctl headless.remove_output "{\"name\":\"$1\"}" >/dev/null; sleep 0.7; }   # past the sync it queues
plug() { ctl headless.add_output "{\"name\":\"$1\",\"width\":${2:-320},\"height\":${3:-180}}" >/dev/null; }
v_are() { [ "$(on_out VIRTUAL-1)" = "$1" ] && [ "$(on_out VIRTUAL-2)" = "$2" ] && settled; }
vs() { echo "V1 $(basename "$(on_out VIRTUAL-1)"), V2 $(basename "$(on_out VIRTUAL-2)")"; }
a_and_b() {   # All plays a (VIRTUAL-1 follows it), VIRTUAL-2 its own b
  post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT v_are "$A" "$A" || bad "precondition: /apply a on All → $(vs)"
  post /apply "{\"path\":\"$Bc\",\"screen\":\"$S2\"}" >/dev/null; waitfor $WAIT v_are "$A" "$Bc" || bad "precondition: b on $S2 → $(vs)"
}
# both unplugged, the own one last (its picture is the parked one): each comes back to its own
a_and_b; unplug VIRTUAL-1; unplug VIRTUAL-2; plug VIRTUAL-1 640 360
waitfor $WAIT eval '[ "$(on_out VIRTUAL-1)" = "$A" ] && settled' && ok "both unplugged, VIRTUAL-1 (All's) back first → All's a, not $S2's b" \
  || bad "both unplugged, VIRTUAL-1 back first: $(vs) (want a)"
plug VIRTUAL-2; waitfor $WAIT v_are "$A" "$Bc" && ok "…then VIRTUAL-2 → its own b" || bad "…then VIRTUAL-2 back: $(vs) (want a, b)"
# unplugged and back before the backend looks (it stands still meanwhile, so it only ever sees both): the player alone puts
# its own back, and the backend then sets what the screen missed (a fit here) without loading or switching anything
src1=$(src_on VIRTUAL-1); ns=$(started_n); fit0=$(oget lay:VIRTUAL-2:main.fit); other=stretch; [ "$fit0" = stretch ] && other=fill
kill -STOP "$BP"; ctl headless.remove_output '{"name":"VIRTUAL-2"}' >/dev/null; plug VIRTUAL-2
waitfor $WAIT eval '[ -n "$(src_on VIRTUAL-2)" ]' || bad "precondition: VIRTUAL-2 has a picture with the backend standing still → $(vs)"
alone=$(vs); src2=$(src_on VIRTUAL-2)
ctl set "{\"path\":\"lay:VIRTUAL-2:main.fit\",\"value\":\"$other\"}" >/dev/null; [ "$(oget lay:VIRTUAL-2:main.fit)" = "$other" ] || bad "precondition: VIRTUAL-2's fit → $(oget lay:VIRTUAL-2:main.fit)"
kill -CONT "$BP"
waitfor $WAIT eval '[ "$(oget lay:VIRTUAL-2:main.fit)" = "$fit0" ]' && v_are "$A" "$Bc" && [ "$(src_on VIRTUAL-1) $(src_on VIRTUAL-2)" = "$src1 $src2" ] \
  && [ "$(oget out:VIRTUAL-2.group)" = "$S2" ] && [ "$(started_n)" = "$ns" ] \
  && ok "VIRTUAL-2 unplugged and back in one look of the backend's → its own b and its fit, nothing loaded or switched for it" \
  || bad "a fast replug: $(vs) (want a, b; the player alone: $alone), fit $(oget lay:VIRTUAL-2:main.fit) (want $fit0), sources $src1 $src2 → $(src_on VIRTUAL-1) $(src_on VIRTUAL-2), $(($(started_n) - ns)) switch(es)"
# the same with an app started since: what All plays is the saved session's
backend_down; backend_up backend-screens4.log; waitfor $WAIT v_are "$A" "$Bc" || bad "precondition: the app restarted → $(vs)"
unplug VIRTUAL-1; plug VIRTUAL-1 640 360
waitfor $WAIT v_are "$A" "$Bc" && ok "the app restarted, then VIRTUAL-1 (the only one on All) replugged → All's a" \
  || bad "app restart × VIRTUAL-1 replugged: $(vs) (want a, b)"
backend_down; backend_up backend-screens5.log; waitfor $WAIT v_are "$A" "$Bc" || bad "precondition: the app restarted again → $(vs)"
unplug VIRTUAL-1; post /screens/"$S2" '{"follow":true}' >/dev/null
waitfor $WAIT eval '[ "$(on_out VIRTUAL-2)" = "$A" ] && settled' && ok "the app restarted, then the lone $S2 back on All → All's a" \
  || bad "app restart × the lone $S2 back on All: V2 $(basename "$(on_out VIRTUAL-2)") (want a)"
plug VIRTUAL-1 640 360; waitfor $WAIT v_are "$A" "$A" || bad "after: VIRTUAL-1 back → $(vs)"
# a stop holds across an app restart and a replug: neither a saved session nor All's comes back by itself
a_and_b; stop_now; backend_down; backend_up backend-screens6.log; sleep 3
blank_on VIRTUAL-1 && blank_on VIRTUAL-2 && ok "stopped, then the app restarted → both stay blank" || bad "stopped × an app restart: $(vs)"
unplug VIRTUAL-1; plug VIRTUAL-1 640 360; sleep 3
blank_on VIRTUAL-1 && blank_on VIRTUAL-2 && ok "…and a replug → still blank" || bad "stopped × an app restart × a replug: $(vs)"
# the first screen out of use: what All shows is read off a screen that shows it
a_and_b; plug VIRTUAL-3; waitfor $WAIT eval '[ "$(on_out VIRTUAL-3)" = "$A" ]' || bad "precondition: VIRTUAL-3 follows All → $(on_out VIRTUAL-3)"
S3=$(sid_on VIRTUAL-3); post /screens/"$S1" '{"use":false}' >/dev/null
waitfor $WAIT eval '[ "$(oget out:VIRTUAL-1.enabled)" = false ]' && [ "$(curj | jq -r .all)" = "$A" ] && [ "$(scr | jq -r .allPlaying)" = "$A" ] \
  && ok "VIRTUAL-1 out of use, VIRTUAL-3 on All → /current and /screens say All plays a" \
  || bad "VIRTUAL-1 out of use: /current $(curj | jq -c '{path, all}'), /screens allPlaying $(scr | jq -c .allPlaying) (want a)"
post /action '{"name":"toggle-play"}' >/dev/null
waitfor 5000 eval 'blank_on VIRTUAL-2 && blank_on VIRTUAL-3' && ok "…toggle-play stops (something plays, though not on the first screen)" \
  || bad "toggle-play with the first screen out of use: V2 $(on_out VIRTUAL-2), V3 $(on_out VIRTUAL-3) (want blank)"
post /screens/"$S1" '{"use":true}' >/dev/null; unplug VIRTUAL-3
# the volume keys with the app closed: a new process knows neither the screens nor their programs until it asks
setting '.Volume = 50'; a_and_b
pl_play "[\"$Bc\",\"$C\"]" "$S2"; waitfor $WAIT prog_has "$P2" || bad "precondition: $P2"
post "/playlist/state?screen=$S2" '{"settings":{"intervalSeconds":600}}' >/dev/null; sleep 0.5
next_gain() { ctl get "{\"path\":\"$P2.defaults\"}" | jq -r '.value["gain.user"]'; }
next_is() { near "$(next_gain)" "$1" 0.05; }
waitfor $WAIT next_is "$(dB 50)" || bad "precondition: $P2's next at 50 % → $(next_gain)"
backend_down; scli volume-up
waitfor $WAIT gain_is VIRTUAL-1 user "$(dB 55)" && waitfor 3000 gain_is VIRTUAL-2 user "$(dB 55)" && waitfor 3000 next_is "$(dB 55)" \
  && ok "no backend: liascape volume-up → both screens at 55 %, $P2's next item too" \
  || bad "volume-up, no backend: V1 $(gget VIRTUAL-1 user), V2 $(gget VIRTUAL-2 user), $P2's next $(next_gain) (want $(dB 55))"
backend_up backend-screens7.log
post /screens/"$S2" '{"volume":40}' >/dev/null
waitfor $WAIT gain_is VIRTUAL-2 user "$(dB 40)" && waitfor 3000 next_is "$(dB 40)" || bad "precondition: $S2 at 40 % → $(gget VIRTUAL-2 user), next $(next_gain)"
backend_down; scli volume-up
waitfor $WAIT gain_is VIRTUAL-1 user "$(dB 60)" && sleep 1 && gain_is VIRTUAL-2 user "$(dB 40)" && next_is "$(dB 40)" \
  && ok "…$S2 at its own 40 % keeps it, VIRTUAL-1 at 60 %" \
  || bad "volume-up, no backend, $S2 at its own 40 %: V1 $(gget VIRTUAL-1 user) (want $(dB 60)), V2 $(gget VIRTUAL-2 user), next $(next_gain) (want $(dB 40))"
backend_up backend-screens8.log
post /screens/"$S2" '{"volume":null}' >/dev/null; setting '.Volume = 100'
# "Allow scenes" off on a screen of its own holds once a Play on All takes the screen back: no scene, not even first
post /screens/"$S2" '{"allowScenes":false}' >/dev/null
a_and_b; n0=$(nsch); pl_play "[\"$SCN\",\"$A\"]" ""
waitfor $WAIT prog_has prog:main && waitfor $WAIT v_are "$A" "$A"; sleep 1
scn_sched() { ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq --argjson n "$n0" --arg p "$SCN" '[.events[$n:][] | select(.path==$p)] | length'; }
[ "$(scn_sched)" = 0 ] && v_are "$A" "$A" && ok "a Play of [scene, a] on All takes back a screen with scenes off → the scene never starts" \
  || bad "Play on All × $S2 with scenes off: the scene started $(scn_sched) time(s), $(vs)"
post /screens/"$S2" '{"allowScenes":true}' >/dev/null
echo "== screens: a scene frame rate per screen"
# A screen's own over the global "Scene frame rate" (Player/ScreenRules.cs SceneFps), on a screen following All too: the player
# holds each output to its own rate (src/player/tests/api.rs per_output_scene_fps_gates_presents), the one worker ticks at the
# highest. Global 15 and VIRTUAL-2's 60 unless said otherwise.
fps_are() { near "$(oget out:VIRTUAL-1.scene_fps)" "$1" && near "$(oget out:VIRTUAL-2.scene_fps)" "$2"; }
fps_say() { echo "V1 $(oget out:VIRTUAL-1.scene_fps), V2 $(oget out:VIRTUAL-2.scene_fps)"; }
fps_ok() { waitfor "${4:-3000}" fps_are "$1" "$2" && ok "$3" || bad "$3: $(fps_say) (want $1, $2)"; }
sfps() { post /screens/"$S2" "{\"sceneFps\":$1}" >/dev/null; }
tick() { ctl probe '{"name":"workers"}' | jq -r --arg id "$(src_on "$1")" '.workers[] | select(.id==$id) | .fps_target'; }
post /settings '{"sceneFps":15}' >/dev/null
post /apply "{\"path\":\"$SCN\"}" >/dev/null; waitfor $WAIT v_are "$SCN" "$SCN" || bad "precondition: the scene on All → $(vs)"
fps_ok 15 15 "no rate of its own → the global on both"
w0=$(wpid "$(src_on VIRTUAL-1)"); sfps 60
fps_ok 15 60 "{sceneFps: 60} on $S2, following All → out:VIRTUAL-2 alone"
waitfor 3000 eval 'near "$(tick VIRTUAL-1)" 60' && [ "$(src_on VIRTUAL-1)" = "$(src_on VIRTUAL-2)" ] && [ "$(wpid "$(src_on VIRTUAL-2)")" = "$w0" ] \
  && ok "…still one source and one worker, ticking at 60" || bad "the shared scene: ticks at $(tick VIRTUAL-1), sources $(src_on VIRTUAL-1) $(src_on VIRTUAL-2), worker $(wpid "$(src_on VIRTUAL-2)") (was $w0)"
[ "$(scr_on VIRTUAL-2 | jq -c .sceneFps) $(scr_on VIRTUAL-1 | jq -c .sceneFps)" = "60 null" ] && [ "$(jq -c --arg id "$S2" '.Screens[] | select(.Id==$id) | .SceneFps' "$SJ")" = 60 ] \
  && ok "…saved, and said by /screens" || bad "/screens: $(scr | jq -c '[.screens[] | {id, sceneFps}]')"
post /settings '{"sceneFps":24}' >/dev/null; fps_ok 24 60 "the global changed to 24 → VIRTUAL-1 alone"
sfps 0; fps_ok 24 0 "0 (its refresh rate) is a rate of its own"
sfps null; fps_ok 24 24 "null → the global again"
c=$(for v in 481 -1 1.5 '"60"'; do code_of /screens/"$S2" "{\"sceneFps\":$v}"; done); [ "$c" = 400400400400 ] && fps_are 24 24 && ok "481, -1, 1.5 and a text → 400, nothing changed" || bad "bad rates → $c, $(fps_say)"
post /settings '{"sceneFps":15}' >/dev/null; sfps 60; fps_ok 15 60 "15 and 60 again"
# its own wallpaper, the same scene on both, a playlist from a video to a scene and back
post /apply "{\"path\":\"$SCN\",\"screen\":\"$S2\"}" >/dev/null; waitfor $WAIT eval '[ "$(oget out:VIRTUAL-2.group)" = "$S2" ] && v_are "$SCN" "$SCN"' || bad "precondition: the scene on $S2 as its own → $(vs)"
fps_ok 15 60 "the same scene as $S2's own wallpaper → the same rates"
pl_play "[\"$A\",\"$SCN\"]" "$S2"; post "/playlist/state?screen=$S2" '{"settings":{"intervalSeconds":600}}' >/dev/null
waitfor $WAIT v_are "$SCN" "$A" || bad "precondition: [a, the scene] on $S2 → $(vs)"
f=""; for want in "$SCN" "$A"; do post /next "{\"screen\":\"$S2\"}" >/dev/null; waitfor $WAIT v_are "$SCN" "$want" && fps_are 15 60 || f="$f $(vs) $(fps_say);"; done
[ -z "$f" ] && ok "its playlist from a video to a scene and back → the same rates" || bad "its playlist:$f"
post /apply "{\"path\":\"$SCN\"}" >/dev/null; waitfor $WAIT v_are "$SCN" "$SCN" || bad "precondition: the scene on All again → $(vs)"
fps_ok 15 60 "an apply on All: a follower again, with its own rate"
# the player's own limits stay over it: paused, then set
post /pause '{}' >/dev/null; sfps 30; fps_ok 15 30 "set while paused"; post /pause '{}' >/dev/null; sfps 60
limits_are() { [ "$(for p in scene_throttle vram_low_mode; do ctl get "{\"path\":\"player.$p\"}" | jq -r .value; done | xargs)" = "$1" ]; }
limits() { c=$(code_of /settings "{\"autoThrottleScenes\":$1,\"vramLowMode\":\"$2\"}"); waitfor $WAIT limits_are "$1 $2" || bad "precondition: throttle $1, low VRAM $2 → $c"; }
limits false pause; sfps 45; fps_ok 15 45 "low VRAM set to pause, the throttle off: the rate is set as ever"
limits true stop; sfps 60
# out of use and back, unplugged and back, the global changed meanwhile
post /screens/"$S2" '{"use":false}' >/dev/null; post /settings '{"sceneFps":20}' >/dev/null; post /screens/"$S2" '{"use":true}' >/dev/null
waitfor $WAIT v_are "$SCN" "$SCN" || bad "in use again: $(vs)"; fps_ok 20 60 "out of use and back, the global now 20 → its own"
unplug VIRTUAL-2; post /settings '{"sceneFps":15}' >/dev/null; plug VIRTUAL-2; waitfor $WAIT v_are "$SCN" "$SCN" || bad "VIRTUAL-2 back: $(vs)"
fps_ok 15 60 "unplugged and back, the global now 15 → its own"
tv() { ctl headless.add_output "{\"name\":\"$1\",\"width\":320,\"height\":180,\"make\":\"Acme\",\"model\":\"X1\",\"description\":\"Acme X1 $2 ($1)\"}" >/dev/null; waitfor 5000 eval '[ -n "$(sid_on '"$1"')" ]' || bad "precondition: $1"; }
tv VIRTUAL-3 SN42; post /screens/"$(sid_on VIRTUAL-3)" '{"sceneFps":48}' >/dev/null; unplug VIRTUAL-3
tv VIRTUAL-4 SN42; tv VIRTUAL-3 SN77
waitfor 3000 eval 'near "$(oget out:VIRTUAL-4.scene_fps)" 48 && near "$(oget out:VIRTUAL-3.scene_fps)" 15' && fps_are 15 60 && ok "a monitor on another connector brings its rate; another monitor on the one it had gets the global" \
  || bad "moved to VIRTUAL-4: V4 $(oget out:VIRTUAL-4.scene_fps) (want 48), V3 $(oget out:VIRTUAL-3.scene_fps) (want 15), $(fps_say)"
post /screens/"$(sid_on VIRTUAL-4)" '{"sceneFps":null}' >/dev/null; unplug VIRTUAL-3; unplug VIRTUAL-4
# a crash; a player without a snapshot; the app restarted after both values changed with it closed
kill -9 "$(comp_pid)"; waitfor $WAIT eval '[ -n "$(comp_pid)" ] && v_are "$SCN" "$SCN"' || bad "precondition: back after a crash → $(vs)"; CP=$(comp_pid)
fps_ok 15 60 "a player crash → the same rates"
backend_down; jq '.SceneFps = 25' "$SFJ" > "$T/j" && mv "$T/j" "$SFJ"; jq --arg id "$S2" '(.Screens[] | select(.Id==$id) | .SceneFps) = 50' "$SJ" > "$T/j" && mv "$T/j" "$SJ"
backend_up backend-scenefps.log; fps_ok 25 50 "the app restarted, both changed meanwhile → both on the player" 8000
backend_down; player_quit; rm -f "$SNAP"; restore_cli; waitfor $WAIT v_are "$SCN" "$SCN" || bad "precondition: liascape restore → $(vs)"
fps_ok 25 50 "a new player with nothing saved, the app closed (liascape restore) → both"
backend_up backend-scenefps2.log; post /settings '{"sceneFps":15}' >/dev/null; sfps 60; fps_ok 15 60 "15 and 60 again"
# one picture across the screens: every part at the global (parts unlike the next section's: it counts their log lines, and
# the log drops one it wrote less than 10 s ago)
post /screens/"$S1" '{"x":0,"y":0}' >/dev/null; post /screens/"$S2" '{"x":640,"y":180}' >/dev/null
post /screens/all '{"span":true}' >/dev/null; fps_ok 15 15 "one picture across both → the global on both"
c=$(code_of /screens/"$S2" '{"sceneFps":30}'); [ "$c" = 400 ] && grep -q "part of one picture: its scene frame rate" "$T/code.json" && [ "$(scr_on VIRTUAL-2 | jq -c .sceneFps)" = 60 ] \
  && ok "…one for a part of it → 400 ($(jq -r .error "$T/code.json")), its 60 kept" || bad "{sceneFps} on a part → $c $(cat "$T/code.json"), /screens $(scr_on VIRTUAL-2 | jq -c .sceneFps)"
post /apply "{\"path\":\"$A\",\"screen\":\"$S2\"}" >/dev/null; waitfor $WAIT v_are "$SCN" "$A" || bad "precondition: a on $S2 → $(vs)"
fps_ok 15 60 "$S2 leaves the picture → its own"
post /screens/"$S2" '{"follow":true}' >/dev/null; waitfor $WAIT v_are "$SCN" "$SCN" || bad "precondition: $S2 follows All → $(vs)"
fps_ok 15 15 "…and joins it again → the global"
post /screens/all '{"span":false}' >/dev/null; fps_ok 15 60 "one picture off → its own"
sfps null; stop_now
echo "== screens: whose transition settings a wallpaper comes in with"
# A single wallpaper on a screen takes the transition settings of that screen's own bar when it has its own, else the global
# ones, never those of All's bar (Helpers/TransitionService.cs CurrentConfig).
own_fx() { echo "{\"settings\":{\"overrideGlobalSettings\":true,\"transitionEnabled\":$1,\"transitionEffectIds\":[\"$2\"],\"transitionDurationMs\":300}}"; }
fx_ok() {   # $1 = wallpaper, $2 = screen ("" = All), $3 = the effect wanted ("" = a cut), $4 = what
  local n scr="" fx; n=$(nsch); [ -n "$2" ] && scr=",\"screen\":\"$2\""
  post /apply "{\"path\":\"$1\"$scr}" >/dev/null; waitfor $WAIT switched_to "$1" "$n" || { bad "$4: never switched"; return; }
  fx=$(method_of "$(corr_to "$1" "$n" now)"); fx=${fx% *}; [ "$fx" = null ] && fx=""
  [ "$fx" = "$3" ] && ok "$4 → ${fx:-a cut}" || bad "$4 → ${fx:-a cut} (want ${3:-a cut})"
}
setting '.GlobalTransitionEnabled = true | .GlobalTransitionEffectIds = ["wipeLeft"] | .GlobalTransitionDurationMs = 300'
post /playlist/state "$(own_fx true circle)" >/dev/null; post "/playlist/state?screen=$S2" '{"settings":{"overrideGlobalSettings":false}}' >/dev/null
post /apply "{\"path\":\"$C\"}" >/dev/null; waitfor $WAIT v_are "$C" "$C" || bad "precondition: c on All → $(vs)"   # from nothing it would cut
fx_ok "$A" "" circle "All, whose bar has its own"
fx_ok "$Bc" "$S2" wipeLeft "$S2 taking a wallpaper of its own, its bar on the global ones"
fx_ok "$C" "$S2" wipeLeft "…and the next one there"
post "/playlist/state?screen=$S2" "$(own_fx true Box)" >/dev/null; fx_ok "$Bc" "$S2" Box "$S2, whose bar has its own"
post "/playlist/state?screen=$S2" "$(own_fx false Box)" >/dev/null; fx_ok "$C" "$S2" "" "$S2, whose bar has them off"
post /playlist/state "$(own_fx false circle)" >/dev/null; post "/playlist/state?screen=$S2" '{"settings":{"overrideGlobalSettings":false}}' >/dev/null
fx_ok "$Bc" "$S2" wipeLeft "$S2 on the global ones, All's bar with them off"
fx_ok "$A" "" "" "All, whose bar has them off"
post /playlist/state '{"settings":{"overrideGlobalSettings":false}}' >/dev/null; fx_ok "$C" "" wipeLeft "All on the global ones"
setting '.GlobalTransitionEnabled = false | .GlobalTransitionEffectIds = ["fade"]'
echo "== screens: the global playlist settings reach every rotation that follows them"
# Settings' playlist settings go to every running program whose own bar follows them, All's and a screen's alike, live and
# without a replay (Web/AppOps.cs ApplySettingsToRotations); a bar with its own keeps them, and takes only the transition's
# method and while_parked, which have no value per playlist.
rot() {   # $1 = the program → what it takes from the settings, on one line
  ctl state | jq -r --arg id "$1" '.graph[$id] | if . == null then "no program" else
    "\(.mode) \(.interval_ms | floor) \(.max_ms | floor) \(.separate_scenes) \(.scenes_after_ms | floor) \(.start_mode) \(.while_parked) "
    + (.transition | "\(.enabled) \(.effects | join("+")) \(.duration_ms | floor) \(.method)") end'
}
rots_are() { [ "$(rot prog:main)" = "$1" ] && [ "$(rot "$P2")" = "$2" ]; }
glob() {   # $1 = the change in Settings, $2 = what All's program then runs, $3 = what $P2 does, $4 = what
  setting "$1"; waitfor 3000 rots_are "$2" "$3" && ok "$4" || bad "$4: All's [$(rot prog:main)] (want [$2]), $S2's [$(rot "$P2")] (want [$3])"
}
played_of() { ctl state | jq -r --arg id "$1" '[.programs[] | select(.id==$id) | .played_ms | floor][0] // -1'; }
still() { echo "$(nsch) $(commits_of prog:main) $(commits_of "$P2") $(src_on VIRTUAL-1) $(src_on VIRTUAL-2)"; }   # no switch, the same sources
rot_keys='{globalSwitchWhenVideoEnds, globalIntervalSeconds, globalMaxPlaySeconds, globalSeparateSceneTiming, globalSwitchScenesAfterSeconds, globalPlaylistStart, rotateWhileParked, globalTransitionEnabled, globalTransitionEffectIds, globalTransitionDurationMs, transitionMethod}'
kept=$(curl -sf -m 5 "$U/settings" | jq -c "$rot_keys")
setting '.GlobalSwitchWhenVideoEnds = false | .GlobalIntervalSeconds = 600 | .GlobalMaxPlaySeconds = 0 | .GlobalSeparateSceneTiming = false | .GlobalSwitchScenesAfterSeconds = 60 | .GlobalPlaylistStart = "start_over" | .RotateWhileParked = true | .GlobalTransitionEnabled = false | .GlobalTransitionEffectIds = ["fade"] | .GlobalTransitionDurationMs = 300 | .TransitionMethod = "reveal"'
post /playlist/play "{\"paths\":[\"$A\",\"$C\"],\"settings\":{\"overrideGlobalSettings\":false}}" >/dev/null; waitfor $WAIT v_are "$A" "$A" || bad "precondition: [a, c] on All → $(vs)"
post /playlist/play "{\"paths\":[\"$Bc\",\"$C\"],\"settings\":{\"overrideGlobalSettings\":false},\"screen\":\"$S2\"}" >/dev/null
waitfor $WAIT v_are "$A" "$Bc" || bad "precondition: [b, c] on $S2 → $(vs)"
w="timer 600000 0 false 60000 start_over rotate false fade 300 reveal"
waitfor 3000 rots_are "$w" "$w" || bad "precondition: both on the globals: All's [$(rot prog:main)], $S2's [$(rot "$P2")] (want [$w])"
st0=$(still); pm0=$(played_of prog:main); p20=$(played_of "$P2")
w="timer 500000 0 false 60000 start_over rotate false fade 300 reveal";       glob '.GlobalIntervalSeconds = 500' "$w" "$w" "\"Switch every\" → All's and $S2's rotation"
w="on_end 500000 0 false 60000 start_over rotate false fade 300 reveal";      glob '.GlobalSwitchWhenVideoEnds = true' "$w" "$w" "\"Switch when the video ends\" → both"
w="on_end 500000 900000 false 60000 start_over rotate false fade 300 reveal"; glob '.GlobalMaxPlaySeconds = 900' "$w" "$w" "the maximum play time → both"
w="on_end 500000 900000 true 70000 start_over rotate false fade 300 reveal";  glob '.GlobalSeparateSceneTiming = true | .GlobalSwitchScenesAfterSeconds = 70' "$w" "$w" "the scene timing → both"
w="on_end 500000 900000 true 70000 resume rotate false fade 300 reveal";      glob '.GlobalPlaylistStart = "resume"' "$w" "$w" "\"When the playlist starts again\" → both"
w="on_end 500000 900000 true 70000 resume hold false fade 300 reveal";        glob '.RotateWhileParked = false' "$w" "$w" "\"When no monitor shows the wallpaper\" → both"
w="on_end 500000 900000 true 70000 resume hold true wipeLeft 400 reveal"
glob '.GlobalTransitionEnabled = true | .GlobalTransitionEffectIds = ["wipeLeft"] | .GlobalTransitionDurationMs = 400' "$w" "$w" "the transition → both"
w="on_end 500000 900000 true 70000 resume hold true wipeLeft 400 full-live";  glob '.TransitionMethod = "full-live"' "$w" "$w" "its method → both"
st1=$(still); pm1=$(played_of prog:main); p21=$(played_of "$P2")
[ "$st1" = "$st0" ] && [ "$pm1" -gt "$pm0" ] && [ "$p21" -gt "$p20" ] && ok "…without a replay: no switch, the same sources, the play time counts on ($pm0 → $pm1, $p20 → $p21 ms)" \
  || bad "the changes disturbed the play: switches, commits, sources [$st0] → [$st1], played $pm0 → $pm1, $p20 → $p21 ms"
# $S2's bar gets its own settings
post "/playlist/state?screen=$S2" '{"settings":{"overrideGlobalSettings":true,"switchWhenVideoEnds":false,"intervalSeconds":700,"maxPlaySeconds":0,"separateSceneTiming":false,"switchScenesAfterSeconds":80,"playlistStart":"start_over","transitionEnabled":true,"transitionEffectIds":["circle"],"transitionDurationMs":350}}' >/dev/null
o="timer 700000 0 false 80000 start_over"
waitfor 3000 rots_are "$w" "$o hold true circle 350 full-live" && ok "$S2's playlist with its own settings → its rotation alone" || bad "$S2's own: All's [$(rot prog:main)], $S2's [$(rot "$P2")]"
w="timer 450000 1000000 false 90000 start_over rotate false fade 500 frozen"
glob '.GlobalSwitchWhenVideoEnds = false | .GlobalIntervalSeconds = 450 | .GlobalMaxPlaySeconds = 1000 | .GlobalSeparateSceneTiming = false | .GlobalSwitchScenesAfterSeconds = 90 | .GlobalPlaylistStart = "start_over" | .RotateWhileParked = true | .GlobalTransitionEnabled = false | .GlobalTransitionEffectIds = ["fade"] | .GlobalTransitionDurationMs = 500 | .TransitionMethod = "frozen"' \
  "$w" "$o rotate true circle 350 frozen" "all of them changed × $S2 on its own → All's takes them, $S2's only the method and while parked"
# the other way round: All's bar on its own, $S2's on the globals
post "/playlist/state?screen=$S2" '{"settings":{"overrideGlobalSettings":false}}' >/dev/null; waitfor 3000 rots_are "$w" "$w" || bad "$S2 back on the globals: [$(rot "$P2")] (want [$w])"
post /playlist/state '{"settings":{"overrideGlobalSettings":true,"switchWhenVideoEnds":false,"intervalSeconds":700,"maxPlaySeconds":0,"separateSceneTiming":false,"switchScenesAfterSeconds":80,"playlistStart":"start_over","transitionEnabled":true,"transitionEffectIds":["circle"],"transitionDurationMs":350}}' >/dev/null
o="$o rotate true circle 350 frozen"; waitfor 3000 rots_are "$o" "$w" || bad "All's bar on its own: [$(rot prog:main)] (want [$o])"
w="timer 440000 1000000 false 90000 resume rotate false fade 500 frozen"
glob '.GlobalIntervalSeconds = 440 | .GlobalPlaylistStart = "resume"' "$o" "$w" "All's bar on its own × $S2's on the globals → $S2's alone"
# an app started since: the programs are the player's, their bars the saved ones
backend_down; backend_up backend-screens10.log; waitfor $WAIT eval '[ -n "$(scr_on VIRTUAL-2)" ]' || bad "precondition: the app restarted, no VIRTUAL-2"
w="timer 430000 1000000 false 90000 resume rotate false fade 500 frozen"
glob '.GlobalIntervalSeconds = 430' "$o" "$w" "the app restarted, then \"Switch every\" → $S2's, All's on its own"
[ "$(still)" = "$st0" ] && ok "…still no switch, the same sources" || bad "switches, commits, sources [$st0] → [$(still)]"
echo "== screens: playlist settings saved while the player restarts"
# The player is away (as in an upgrade, for as long as the saves take), they are saved, it comes back with the rotations its
# snapshot has, on the old values: each gets what is saved now (Player/PlayerProgram.cs Reapply, Reconcile), as a live
# edit: no switch, the countdown goes on. The programs are first ones this backend didn't load, then its own.
compared() { tail -n +"$((mark + 1))" "$ALOG" | grep -o 'program: prog:.* compared with what is saved .*'; }   # the line names the process: the log drops a repeat within 10 s
is_compared() { [ "$(compared | grep -c .)" -ge 2 ]; }
clock_of() { ctl state | jq -r --arg id "$1" '[.programs[]? | select(.id==$id) | "\(.played_ms | floor) \(.remaining_ms | floor)"][0] // "-1 -1"'; }
away() { sleep 1; quit_player; [ -z "$(comp_pid)" ] || bad "precondition: a player still answers"; }
back() {   # $1 = its log, $2, $3 = what All's and $S2's programs then run, $4 = what
  [ -z "$(comp_pid)" ] || bad "$4: a player answered while they were saved: proved nothing"
  serve_player "$1" -- --headless --outputs "$MONITORS" --clock real --ao null --restore
  waitfor 20000 rots_are "$2" "$3" && ok "$4" || bad "$4: All's [$(rot prog:main)] (want [$2]), $S2's [$(rot "$P2")] (want [$3])"
  waitfor $WAIT v_are "$A" "$Bc" && [ "$(nsch)" = 0 ] && ok "…no switch, a and b still" || bad "$4: $(vs), $(nsch) switches"
}
# $1 = program, $2 = its clock before, $3, $4 = its interval before and now (ms): the play time went on, the countdown's share too
counts_on() {
  local p0 r0 p1 r1; read -r p0 r0 <<< "$2"; read -r p1 r1 <<< "$(clock_of "$1")"
  [ "$p0" -gt 0 ] && [ "$p1" -ge "$p0" ] && [ "$r1" -gt 0 ] && [ $(( r1 * ($3 / 1000) )) -le $(( r0 * ($4 / 1000) + $4 )) ] \
    && ok "…$1's countdown goes on (played $p0 → $p1 ms, left $r0 of $3 → $r1 of $4)" || bad "$1's clock: played $p0 → $p1 ms, left $r0 of $3 → $r1 of $4"
}
mark=$(wc -l < "$ALOG"); away; ca=$(clock_of prog:main)
[ "$ca" = "-1 -1" ] || bad "precondition: the player is away, its clock [$ca]"
back serve-gap1.log "$o" "$w" "nothing saved meanwhile → both as they were"
waitfor $WAIT is_compared && ! compared | grep -qv 'nothing differs$' && ok "…compared with what is saved, nothing sent" || bad "nothing saved, yet: $(compared | tr '\n' ';')"
ca=$(clock_of prog:main); cb=$(clock_of "$P2"); away
v0=$(curl -sf -m 5 "$U/settings" | jq .volume); setting '.GlobalIntervalSeconds = 300'; setting '.GlobalIntervalSeconds = 420 | .Volume = 37'
post /playlist/state "$(curl -sf -m 5 "$U/playlist/state" | jq -c --arg d "$D" '{videoPaths: (.videoPaths + [$d]), settings: {intervalSeconds: 690}}')" >/dev/null
post /mute '{"value":true,"user":true}' >/dev/null
o="timer 690000 0 false 80000 start_over rotate true circle 350 frozen"; w="timer 420000 1000000 false 90000 resume rotate false fade 500 frozen"
back serve-gap2.log "$o" "$w" "the app restarted since the Play; \"Switch every\" saved twice, All's own once → the last ones"
g37=$(dB 37)
gains() { near "$(ctl get '{"path":"prog:main.defaults"}' | jq '.value["gain.user"]')" "$g37" 0.01 && [ "$(ctl get '{"path":"prog:main.items"}' | jq -r '.value[-1].path')" = "$D" ]; }
mutes_are() { near "$(ctl get '{"path":"prog:main.defaults"}' | jq '.value["gain.mute"]')" "$1" && near "$(ctl get "{\"path\":\"$P2.defaults\"}" | jq '.value["gain.mute"]')" "$1"; }
waitfor 5000 mutes_are -96 && ok "…muted meanwhile → both rotations' next wallpapers start muted" || bad "muted meanwhile: a next wallpaper would be heard"
waitfor 5000 gains && ok "…All's list and the volume its next wallpapers start with too" \
  || bad "All's items $(ctl get '{"path":"prog:main.items"}' | jq -c '[.value[]?.path]'), defaults $(ctl get '{"path":"prog:main.defaults"}' | jq -c .value) (want d last, gain.user $g37)"
counts_on prog:main "$ca" 700000 690000; counts_on "$P2" "$cb" 430000 420000
setting ".Volume = $v0"
away; post /mute '{"value":false,"user":true}' >/dev/null
back serve-gap2b.log "$o" "$w" "the same, unmuted meanwhile"
waitfor 5000 mutes_are 0 && ok "…both rotations' next wallpapers are heard again" || bad "unmuted meanwhile: a next wallpaper would be silent"
# an app opened while the last one's playlists play: the first player it meets gets what was saved before (LiascapePlayerProgram
# FirstMet), what plays as well as the next. Its requests go through a tap that writes each down.
cat > "$T/tap.py" <<'PY'
import os, socket, sys, threading
real, tap, log = sys.argv[1:]
out = open(log, "ab", buffering=0)
if os.path.exists(tap): os.remove(tap)
srv = socket.socket(socket.AF_UNIX); srv.bind(tap); srv.listen(32)
def pump(src, dst, keep):
    line = b""
    try:
        while data := src.recv(65536):
            if keep:
                *done, line = (line + data).split(b"\n")
                for d in done: out.write(d + b"\n")
            dst.sendall(data)
    except OSError: pass
    for s in (src, dst):
        try: s.shutdown(socket.SHUT_RDWR)
        except OSError: pass
while True:
    c, _ = srv.accept(); r = socket.socket(socket.AF_UNIX)
    try: r.connect(real)
    except OSError: c.close(); continue
    threading.Thread(target=pump, args=(c, r, True), daemon=True).start(); threading.Thread(target=pump, args=(r, c, False), daemon=True).start()
PY
# the paths of the volumes, playlist values and player-wide settings the app set since it opened; not the scenes' VRAM cap,
# which every app sets once more as it learns the card's total (PlayerStatus.NoteVramTotal)
app_sent() { jq -rR 'fromjson? | select(.cmd == "set" or .cmd == "animate") | .args.path' "$T/tap.log" | grep -E '\.gain\.|^prog:|^player\.(pause_when_covered|scene_|vram_)' | grep -v '^player\.scene_vram_limit_mib$' | sort -u | tr '\n' ' '; }
open_tapped() {   # $1 = its log, $2 = what is saved before it opens
  backend_down; sf_raw "$2"; : > "$T/tap.log"; mark=$(wc -l < "$ALOG")
  LIASCAPE_PLAYER_SOCKET=$T/tap.sock backend_up "$1"
  waitfor $WAIT is_compared || bad "$1: the app opened, its playlists never compared: $(compared | tr '\n' ';')"
  sleep 1   # the window: nothing more may follow
  [ "$(jq -rR 'fromjson? | .cmd' "$T/tap.log" | grep -c '^hello$')" -gt 0 ] || bad "$1: nothing went through the tap: proved nothing"
}
vol_on() { near "$(oget "$(src_on VIRTUAL-1).gain.user")" "$1" && near "$(ctl get '{"path":"prog:main.defaults"}' | jq '.value["gain.user"]')" "$1"; }
python3 "$T/tap.py" "$XDG_RUNTIME_DIR/liascape/liascape-player.sock" "$T/tap.sock" "$T/tap.log" & TAP=$!
waitfor 5000 test -S "$T/tap.sock" || bad "precondition: no tap"
st0=$(still); open_tapped backend-screens11.log .
[ -z "$(app_sent)" ] && [ "$(still)" = "$st0" ] && ok "the app opened again, nothing differs → no volume, playlist value or player setting sent" || bad "nothing differs, yet: sent $(app_sent), [$st0] → [$(still)]"
vol_on "$(dB 41)" && bad "precondition: the volume is 41 already: proves nothing"
cov0=$(oget player.pause_when_covered); cov=fullscreen; [ "$cov0" = fullscreen ] && cov=maximized
open_tapped backend-screens12.log ".Volume = 41 | .GlobalIntervalSeconds = 425 | .PauseWhenCovered = \"$cov\""; w="timer 425000 1000000 false 90000 resume rotate false fade 500 frozen"
waitfor 5000 vol_on "$(dB 41)" && ok "a volume saved before the app met the player → what plays and the next wallpapers" \
  || bad "the volume saved before: plays $(oget "$(src_on VIRTUAL-1).gain.user"), next $(ctl get '{"path":"prog:main.defaults"}' | jq '.value["gain.user"]') (want $(dB 41))"
waitfor 5000 rots_are "$o" "$w" && ok "…and \"Switch every\" → $S2's, All's on its own" || bad "\"Switch every\" saved before: All's [$(rot prog:main)] (want [$o]), $S2's [$(rot "$P2")] (want [$w])"
waitfor 5000 eval '[ "$(oget player.pause_when_covered)" = "$cov" ]' && ok "…and \"Pause behind windows\"" || bad "\"Pause behind windows\" saved before: $(oget player.pause_when_covered) (want $cov)"
[ "$(still)" = "$st0" ] && ok "…no switch, the same sources" || bad "switches, commits, sources [$st0] → [$(still)]"
backend_down; kill "$TAP"; wait "$TAP" 2>/dev/null; TAP=""
# the app closed, the mute key while the player is away: nobody corrects the player afterwards, it reads the user's mute as
# it restores (src/player/src/snapshot.rs user_mute): both screens' wallpapers and both rotations' next ones
muted_all() { near "$(oget "$(src_on VIRTUAL-1).gain.mute")" "$1" && near "$(oget "$(src_on VIRTUAL-2).gain.mute")" "$1" && mutes_are "$1"; }
mute_facts() { echo "plays $(oget "$(src_on VIRTUAL-1).gain.mute"), $(oget "$(src_on VIRTUAL-2).gain.mute"), next $(ctl get '{"path":"prog:main.defaults"}' | jq '.value["gain.mute"]'), $(ctl get "{\"path\":\"$P2.defaults\"}" | jq '.value["gain.mute"]')"; }
muted_all 0 || bad "precondition: unmuted, the app closed: $(mute_facts)"
away; cli toggle-mute; back serve-gap2c.log "$o" "$w" "the app closed, the mute key while the player was away"
waitfor 5000 muted_all -96 && ok "…muted: what plays and the next wallpapers, on both screens" || bad "muted while away, yet: $(mute_facts)"
# the app opened on that player: it knows the mute too, so it lifts nothing and the tray shows it. Then the same for the unmute
app_opens() { mark=$(wc -l < "$ALOG"); backend_up "$1"; waitfor $WAIT is_compared || bad "$1: the app opened, its playlists never compared"; sleep 1; }
app_mute() { curl -sf -m 5 "$U/tray" | jq -c .muted; }
app_opens backend-screens12b.log
muted_all -96 && [ "$(app_mute)" = true ] && ok "…the app opened then: still muted, and it says so" || bad "the app opened on a muted player: $(mute_facts), it says muted: $(app_mute)"
backend_down
away; cli toggle-mute; back serve-gap2d.log "$o" "$w" "the same key again while it was away"
waitfor 5000 muted_all 0 && ok "…heard again, on both screens" || bad "unmuted while away, yet: $(mute_facts)"
app_opens backend-screens13.log
muted_all 0 && [ "$(app_mute)" = false ] && ok "…the app opened then: still heard, and it says so" || bad "the app opened on an unmuted player: $(mute_facts), it says muted: $(app_mute)"
waitfor $WAIT eval '[ -n "$(scr_on VIRTUAL-2)" ]' || bad "precondition: the app opened without the tap, no VIRTUAL-2"
setting ".Volume = $v0 | .PauseWhenCovered = \"$cov0\""
# both lists edited while the player is away, the app closed before it is back: the next app, or `liascape restore`, gives
# each rotation its own (Helpers/MissedEdits.cs)
items_of() { ctl get "{\"path\":\"$1.items\"}" 2>/dev/null | jq -c '[.value[]?.path]'; }
turned() { [ "$(items_of prog:main)" = "$la" ] && [ "$(items_of "$P2")" = "$lb" ]; }
turn_lists() {   # $1 = the new player's log, $2 = what
  local a0 b0; a0=$(items_of prog:main); b0=$(items_of "$P2"); la=$(jq -c reverse <<< "$a0"); lb=$(jq -c reverse <<< "$b0")
  [ "$a0" != "$la" ] && [ "$b0" != "$lb" ] || bad "precondition: two lists that turn round differ: $a0, $b0"
  away; post /playlist/state "{\"videoPaths\":$la}" >/dev/null; post "/playlist/state?screen=$S2" "{\"videoPaths\":$lb}" >/dev/null; backend_down
  back "$1" "$o" "$w" "$2"
  [ "$(items_of prog:main) $(items_of "$P2")" = "$a0 $b0" ] || bad "$2: the player has other lists than before the edits: proves nothing"
}
turn_lists serve-gap2e.log "both lists edited while the player was away, the app closed"
backend_up backend-screens14.log; waitfor $WAIT turned && ok "…the next app gives each rotation its own" || bad "the next app: $(items_of prog:main), $(items_of "$P2") (want $la, $lb)"
[ "$(nsch)" = 0 ] && v_are "$A" "$Bc" && ok "…no switch" || bad "the next app: $(vs), $(nsch) switches"
turn_lists serve-gap2f.log "the same, then \`liascape restore\`"
cli restore; waitfor 5000 turned && [ "$(nsch)" = 0 ] && ok "…a restore gives them too, no switch" || bad "a restore: $(items_of prog:main), $(items_of "$P2") (want $la, $lb), $(nsch) switches"
backend_up backend-screens15.log; waitfor $WAIT eval '[ -n "$(scr_on VIRTUAL-2)" ]' || bad "precondition: the app opened again, no VIRTUAL-2"
# this backend's own programs, paused; $S2's list and order too
post /playlist/play "{\"paths\":[\"$A\",\"$C\"],\"settings\":{\"overrideGlobalSettings\":false}}" >/dev/null; waitfor $WAIT v_are "$A" "$A" || bad "precondition: [a, c] on All → $(vs)"
post /playlist/play "{\"paths\":[\"$Bc\",\"$C\"],\"settings\":{\"overrideGlobalSettings\":false},\"screen\":\"$S2\"}" >/dev/null; waitfor $WAIT v_are "$A" "$Bc" || bad "precondition: [b, c] on $S2 → $(vs)"
post /pause '{}' >/dev/null; is_paused() { [ "$(oget player.paused)" = true ]; }; waitfor $WAIT is_paused || bad "precondition: paused"
away; setting '.GlobalIntervalSeconds = 410 | .GlobalPlaylistStart = "start_over"'
post "/playlist/state?screen=$S2" "{\"videoPaths\":[\"$Bc\",\"$C\",\"$A\"],\"settings\":{\"order\":1}}" >/dev/null
w="timer 410000 1000000 false 90000 start_over rotate false fade 500 frozen"
back serve-gap3.log "$w" "$w" "a Play of this app, paused → both take them"
is_paused && ok "…and stay paused" || bad "after the restart: paused $(oget player.paused)"
list_of() { echo "$(oget "$P2.order") $(ctl get "{\"path\":\"$P2.items\"}" 2>/dev/null | jq '.value | length')"; }
waitfor 3000 eval '[ "$(list_of)" = "shuffle 3" ]' && ok "…$S2's list and order as they were edited meanwhile" \
  || bad "$S2's order and number of items: $(list_of) (want shuffle 3)"
post /pause '{}' >/dev/null; post "/playlist/state?screen=$S2" '{"settings":{"order":0}}' >/dev/null
post /playlist/state '{"settings":{"overrideGlobalSettings":false}}' >/dev/null
# one wallpaper picked while no player runs, one of the playlist's that it replaces: the player it starts brings that playlist
# back from its snapshot, and must be told to end it before the switch (PlayerProgram.End), or it goes on from the pick
progs_are() { [ "$(ctl state | jq -r '[.programs[]?.id] | sort | join(" ")')" = "$1" ]; }
picked() {   # $1 = the /apply body, $2 = the programs left, $3, $4 = what the screens show, $5 = what
  away; post /apply "$1" >/dev/null; waitfor 30000 v_are "$3" "$4"; SP=$(sup_pid); CP=$(comp_pid)
  v_are "$3" "$4" && progs_are "$2" && ok "$5" || bad "$5: $(vs), playlists [$(ctl state | jq -c '[.programs[]? | [.id, .index]]')] (want [$2])"
}
progs_are "prog:main $P2" || bad "precondition: a playlist on All and one on $S2"
picked "{\"path\":\"$C\",\"screen\":\"$S2\"}" prog:main "$A" "$C" "c picked on $S2 while no player runs → its playlist ends, All's plays on"
picked "{\"path\":\"$C\"}" "" "$C" "$C" "…and on All → no playlist is left"
stop_now; post /settings "$kept" >/dev/null
echo "== screens: a scene that breaks in a screen's own playlist"
# No playlist on All, one on a screen: a scene of it that keeps crashing is marked, and that program's item takes the mark
# (Helpers/PlayerHelper.cs AdvanceIfPlaying), so the rotation passes it by from then on.
BRK=$LIB/workshop/900000204; mk_scene "$BRK" '{"pattern":"solid","rgb":[0,255,0],"native":[640,360],"crash_after_ms":400}'
brk_skip() { ctl get "{\"path\":\"$P2.items\"}" 2>/dev/null | jq -r --arg p "$BRK" '.value[]? | select(.path == $p) | .skip'; }
brk_ev() { ctl logs '{"kind_prefix":"source.broken","limit":1000}' | jq -c --arg p "$BRK" '[.events[] | select(.path==$p)][-1] // empty'; }
setting '.AllowScenes = true'
post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT v_are "$A" "$A" || bad "precondition: /apply a on All → $(vs)"
post /playlist/play "{\"paths\":[\"$BRK\",\"$Bc\"],\"settings\":{\"overrideGlobalSettings\":true,\"switchWhenVideoEnds\":false,\"intervalSeconds\":600},\"screen\":\"$S2\"}" >/dev/null
waitfor $WAIT eval '[ "$(brk_skip)" = false ]' && prog_gone prog:main || bad "precondition: only $P2 plays, the scene in it: progs $(ctl state | jq -c '[.programs[].id]'), skip $(brk_skip)"
waitfor 30000 eval '[ -n "$(brk_ev)" ]' || bad "no source.broken for the scene on $S2"
waitfor $WAIT eval 'jq -e ".\"900000204\".crashed == true" "$LIB/workshop/index.json" >/dev/null' || bad "the scene on $S2 isn't marked crashed"
waitfor $WAIT eval '[ "$(brk_skip)" = true ]' && ok "a scene broke in $S2's playlist, All on a single wallpaper → its item in $P2 is skipped from then on" \
  || bad "the broken scene's item in $P2: skip $(brk_skip) (want true)"
waitfor $WAIT v_are "$A" "$Bc" && ok "…which went on to its next item, All's as it was" || bad "after the break: $(vs) (want a, b)"
post "/playlist/state?screen=$S2" '{"settings":{"overrideGlobalSettings":false}}' >/dev/null
stop_now; rm -rf "$BRK"
echo "== screens: one picture across the screens"
# "Show as one picture across the screens" (`/screens/all {span}`): every screen following All draws its part of All's
# picture (`out:<c>.span`, Player/ScreenSpan.cs). Set in one request (`outputs.span`, logged) when nothing switches; a switch
# that changes who is in the picture brings the parts itself, so none is logged then: set beside it, the old picture jumps.
spans() { ctl state | jq -c '[.outputs[] | {(.name): (.span | if . then map(floor) else null end)}] | add | [."VIRTUAL-1", ."VIRTUAL-2", (."VIRTUAL-3" // empty)]'; }
spans_are() { [ "$(spans)" = "$1" ] && settled; }
fits_are() { [ "$(oget lay:VIRTUAL-1:main.fit) $(oget lay:VIRTUAL-2:main.fit)" = "$1" ]; }
note() { mark=$(wc -l < "$ALOG"); }
puts() { tail -n +"$((mark + 1))" "$ALOG" | grep -c 'screens: outputs.span'; }
says() { echo "spans $(spans), fits $(oget lay:VIRTUAL-1:main.fit) $(oget lay:VIRTUAL-2:main.fit), $(puts) outputs.span, $(vs)"; }
WHOLE='[null,null]'; HALVES='[[0,0,640,360,960,360],[640,0,320,180,960,360]]'
post /screens/"$S1" '{"x":0,"y":0}' >/dev/null; post /screens/"$S2" '{"x":640,"y":0}' >/dev/null
last_fx() { ctl logs '{"kind_prefix":"transition.started","limit":10000}' | jq -r '.events[-1].effect_id'; }
other_fit() { [ "$1" = fit ] && echo fill || echo fit; }
# The switches that change who is in the picture. $1 = the global fit ("Video scale"), $2 = VIRTUAL-2's own ("" = none), $3 =
# the playlists' transition ("" = none: cuts, which start 30 ms before their picture shows). Ends with one picture on.
FITS=""   # both screens' fits while each shows a whole picture
span_switches() {
echo "-- video scale $1, VIRTUAL-2's own fit ${2:-none}, playlists ${3:-cut}"
FITS="$1 ${2:-$1}"; PL_FX=${3:+",\"transitionEnabled\":true,\"transitionEffectIds\":[\"$3\"],\"transitionDurationMs\":300"}
setting ".VideoScale = \"$1\" | .GlobalTransitionEnabled = false"; post /playlist/state '{"settings":{"overrideGlobalSettings":false}}' >/dev/null
post /screens/"$S2" "{\"fit\":$([ -n "$2" ] && echo "\"$2\"" || echo null)}" >/dev/null
post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT v_are "$A" "$A" || bad "precondition: /apply a on All → $(vs)"
waitfor 3000 fits_are "$FITS" && spans_are "$WHOLE" || bad "precondition: whole pictures, $FITS → $(says)"
src0=$(src_on VIRTUAL-1); note
c=$(code_of /screens/all '{"span":true}')
waitfor 3000 spans_are "$HALVES" && waitfor 3000 fits_are "$1 $1" && [ "$c" = 200 ] && [ "$(puts)" = 1 ] && [ "$(src_on VIRTUAL-1) $(src_on VIRTUAL-2)" = "$src0 $src0" ] \
  && [ "$(jq -r .Span "$SJ")" = true ] && scr | jq -e '.span == true and .spanFit == null' >/dev/null \
  && ok "{span: true} → each output its part by the global fit, in one request, the same source; saved" || bad "{span: true} → $c $(cat "$T/code.json"), $(says), saved $(jq -c '{Span, SpanFit}' "$SJ")"
post /screens/"$S2" '{"x":-320,"y":180}' >/dev/null
waitfor 3000 spans_are '[[320,0,640,360,960,360],[0,180,320,180,960,360]]' && [ "$(src_on VIRTUAL-1)" = "$src0" ] && ok "VIRTUAL-2 moved to the other side → the new parts, live" || bad "rearranged: $(says)"
post /screens/"$S2" '{"x":640,"y":0}' >/dev/null; waitfor 3000 spans_are "$HALVES" || bad "arranged back: $(says)"
post /screens/all '{"spanFit":"stretch"}' >/dev/null
waitfor 3000 fits_are "stretch stretch" && ok "{spanFit: stretch} → both layers" || bad "{spanFit: stretch}: $(says)"
c=$(code_of "/screens/$S2" '{"fit":"fit"}'); [ "$c" = 400 ] && grep -q "part of one picture" "$T/code.json" && ok "a fit for one screen of it → 400 ($(jq -r .error "$T/code.json"))" || bad "{fit} on a screen of the picture → $c $(cat "$T/code.json")"
c=$(code_of /screens/all '{"spanFit":"crop"}'); c2=$(code_of /screens/all '{"span":1}'); [ "$c$c2" = 400400 ] && ok "an unknown fit, a span that is no switch → 400" || bad "spanFit crop → $c, span 1 → $c2"
note; post /apply "{\"path\":\"$Bc\",\"screen\":\"$S2\"}" >/dev/null
left() { v_are "$A" "$Bc" && spans_are "$WHOLE" && fits_are "$FITS"; }
waitfor $WAIT left && [ "$(puts)" = 0 ] && ok "VIRTUAL-2 given its own → both whole again by their own fit, the parts brought by the switch" || bad "one of two given its own: $(says)"
note; post /screens/"$S2" '{"follow":true}' >/dev/null
joined() { v_are "$A" "$A" && spans_are "$HALVES" && fits_are "stretch stretch"; }
waitfor $WAIT joined && ok "Follow All → its part again" || bad "Follow All: $(says)"
post /apply "{\"path\":\"$Bc\",\"screen\":\"$S2\"}" >/dev/null; waitfor $WAIT left || bad "precondition: $S2 its own again → $(says)"
note; post /apply "{\"path\":\"$C\"}" >/dev/null
waitfor $WAIT eval 'v_are "$C" "$C" && spans_are "$HALVES" && fits_are "stretch stretch"' && [ "$(puts) $(last_fx)" = "0 null" ] && ok "an apply on All takes it back → the parts brought by that switch" || bad "an apply on All: $(says), effect $(last_fx) (want a cut)"
# the same with a program's first item; its own next leaves them
note; pl_play "[\"$Bc\",\"$D\"]" "$S2"; waitfor $WAIT eval 'prog_has "$P2" && settled && spans_are "$WHOLE" && fits_are "$FITS"' && [ "$(puts)" = 0 ] && ok "a playlist on VIRTUAL-2 → both whole, brought by its first item" || bad "a playlist on $S2: $(says)"
note; pl_play "[\"$A\",\"$D\"]" ""
waitfor $WAIT eval 'prog_has prog:main && [ "$(src_on VIRTUAL-1)" = "$(src_on VIRTUAL-2)" ] && spans_are "$HALVES" && fits_are "stretch stretch"' && [ "$(puts) $(last_fx)" = "0 ${3:-null}" ] && ok "a playlist on All → the parts, brought by its first item" || bad "a playlist on All: $(says), effect $(last_fx) (want ${3:-a cut})"
note; was=$(on_out VIRTUAL-1); post /next '{}' >/dev/null
waitfor $WAIT eval '[ "$(on_out VIRTUAL-1)" != "$was" ] && settled' && spans_are "$HALVES" && [ "$(puts)" = 0 ] && ok "…and its next leaves them" || bad "next: $(says) (was $(basename "$was"))"
PL_FX=""
}
# at both global fits: the other one first, then the one this run has, where the rest goes on
note; F0=$(curl -sf -m 5 "$U/settings" | jq -r .videoScale); fits_are "$F0 $F0" || bad "precondition: the video scale $F0 on both → $(says)"
span_switches "$(other_fit "$F0")" "$F0" fade
post /screens/all '{"span":false,"spanFit":null}' >/dev/null
waitfor 3000 eval 'spans_are "$WHOLE" && fits_are "$FITS"' && ok "{span: false} → both whole, each by its own fit" || bad "{span: false}, $FITS: $(says)"
span_switches "$F0" "" ""
# out of use, unplugged, a third screen
post /screens/"$S2" '{"use":false}' >/dev/null; waitfor 3000 eval '[ "$(spans | jq -c ".[0]")" = null ]' && ok "VIRTUAL-2 out of use → VIRTUAL-1 whole" || bad "out of use: $(says)"
post /screens/"$S2" '{"use":true}' >/dev/null; waitfor $WAIT spans_are "$HALVES" || bad "in use again: $(says)"
unplug VIRTUAL-2; waitfor 3000 eval '[ "$(spans | jq -c ".[0]")" = null ]' && ok "VIRTUAL-2 unplugged → VIRTUAL-1 whole" || bad "unplugged: $(says)"
plug VIRTUAL-2; waitfor $WAIT spans_are "$HALVES" && ok "…plugged back → the parts" || bad "plugged back: $(says)"
post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT v_are "$A" "$A" || bad "precondition: a on All → $(vs)"
plug VIRTUAL-3; waitfor $WAIT eval '[ -n "$(sid_on VIRTUAL-3)" ]' || bad "precondition: VIRTUAL-3"
S3=$(sid_on VIRTUAL-3); post /screens/"$S3" '{"x":960,"y":0}' >/dev/null
waitfor $WAIT spans_are '[[0,0,640,360,1280,360],[640,0,320,180,1280,360],[960,0,320,180,1280,360]]' && ok "a third screen → a wider picture" || bad "a third screen: $(says)"
note; post /apply "{\"path\":\"$Bc\",\"screen\":\"$S3\"}" >/dev/null
waitfor $WAIT eval '[ "$(on_out VIRTUAL-3)" = "$Bc" ] && [ "$(spans)" = "[[0,0,640,360,960,360],[640,0,320,180,960,360]]" ]' && [ "$(puts)" = 0 ] && ok "…given its own → the other two share it, brought by that switch" || bad "the third given its own: $(says)"
unplug VIRTUAL-3
# a switch that fails brings nothing: the parts are set once it has
printf 'not a video' > "$T/broken.mp4"; note; post /apply "{\"path\":\"$T/broken.mp4\",\"screen\":\"$S2\"}" >/dev/null
waitfor $WAIT spans_are "$WHOLE" && [ "$(puts)" -ge 1 ] && ok "a wallpaper on VIRTUAL-2 that can't play → the parts of who is left, set after it failed" || bad "a failed switch: $(says)"
post /apply "{\"path\":\"$A\"}" >/dev/null; waitfor $WAIT joined || bad "after it: $(says)"
# paused, a crash, an app restart, the app closed
post /pause '{}' >/dev/null; post /screens/all '{"span":false}' >/dev/null
waitfor 3000 eval 'spans_are "$WHOLE" && fits_are "$FITS"' && ok "off while paused → both whole, by their own fit" || bad "{span: false} while paused: $(says)"
post /screens/all '{"span":true}' >/dev/null; waitfor 3000 joined || bad "on again while paused: $(says)"
post /pause '{}' >/dev/null
snap_spans() { jq -e '[.. | objects | select(has("span")) | .span | select(. != null)] | length >= 2' "$SNAP" >/dev/null 2>&1; }
waitfor 20000 snap_spans; sleep 1; note; cp0=$(comp_pid); kill -9 "$cp0"
waitfor 15000 eval '[ -n "$(comp_pid)" ] && [ "$(comp_pid)" != "$cp0" ] && joined' && sleep 2 && joined && [ "$(puts)" = 0 ] && ok "a compositor crash → the parts are back, nothing set again" || bad "a crash: $(says)"
note; backend_down; scli next --screen all
waitfor $WAIT eval '[ "$(on_out VIRTUAL-1)" != "$A" ] && [ "$(on_out VIRTUAL-1)" = "$(on_out VIRTUAL-2)" ] && spans_are "$HALVES"' && ok "no backend: liascape next → the next one across both" || bad "next, no backend: $(says)"
PF=$(other_fit "$F0"); jq --arg f "$PF" '.SpanFit = $f' "$SJ" > "$SJ.new" && mv "$SJ.new" "$SJ"; post0=$(spans)
player_quit; restore_cli; backend_up backend-screens9.log
waitfor 20000 eval 'spans_are "$HALVES" && fits_are "$PF $PF"' && ok "player and app started again → the parts, and the fit saved meanwhile" || bad "both started again: $(says) (before $post0)"
# a wallpaper set per screen: one picture is one source, at All's values
post /library/per-screen "{\"path\":\"$LBc\",\"on\":true}" >/dev/null; pv "$LBc" all 55; pv "$LBc" "$S2" 20
post /apply "{\"path\":\"$LBc\"}" >/dev/null; waitfor $WAIT eval 'both_show "$LBc" && spans_are "$HALVES"' || bad "precondition: bee across both → $(says)"
vols_ok 55 55 "a wallpaper set per screen across both → All's 55 %, not $S2's 20 %"
[ "$(src_on VIRTUAL-1)" = "$(src_on VIRTUAL-2)" ] && ok "…one source" || bad "sources $(src_on VIRTUAL-1) $(src_on VIRTUAL-2)"
post /library/per-screen "{\"path\":\"$LBc\",\"on\":false}" >/dev/null; post /library/volume "{\"path\":\"$LBc\",\"intValue\":null}" >/dev/null
post /screens/all '{"span":false,"spanFit":null}' >/dev/null
waitfor 3000 eval 'spans_are "$WHOLE" && fits_are "$FITS"' && ok "{span: false} → both whole" || bad "{span: false}: $(says)"
stop_now
setting '.GlobalTransitionEnabled = true'
fi

# before the one-monitor section, which leaves a player with one screen
if [ -z "$IT_ONLY" ] || [ "$IT_ONLY" = rename ]; then
echo "== a renamed playlist's resume point follows its name (whether it plays, the player runs, crashes or is restored; several screens)"
# The player keeps where a playlist left off by its key (resume.json); the backend sends it every rename, delete and Undo
# (LiascapePlayerProgram.MovePoint → `program.rekey`). A 600 s timer: nothing switches by itself below.
setting '.GlobalSwitchWhenVideoEnds = false | .GlobalIntervalSeconds = 600 | .GlobalMaxPlaySeconds = 0 | .GlobalPlaylistStart = "resume" | .GlobalTransitionDurationMs = 300'
RKP="[\"$E1\",\"$E2\",\"$D\"]"; RKF=$XDG_STATE_HOME/liascape/liascape-player/resume.json; RKD=$XDG_DATA_HOME/liascape/playlists
rk_point() { jq -r --arg k "$1" '([.points[] | select(.[0] == $k) | .[1].path | split("/") | .[-1]] + ["none"])[0]' "$RKF" 2>/dev/null; }   # the item key $1's point is at
rk_at() { [ "$(rk_point "$1")" = "$2" ]; }
rk_keys() { jq -c '[.points[][0]]' "$RKF" 2>/dev/null; }
rk_key() { ctl get '{"path":"prog:main.key"}' 2>/dev/null | jq -r .value; }
rk_key_is() { [ "$(rk_key)" = "$1" ]; }
rk_cur() { ctl logs '{"kind_prefix":"program.current","limit":10000}' | jq -c '.events[-1] | [(.path | split("/") | .[-1]), .resumed]'; }
rk_ncur() { ctl logs '{"kind_prefix":"program.current","limit":10000}' | jq '.events|length'; }
rk_cur_more() { [ "$(rk_ncur)" -gt "$1" ]; }
rk_save() { post /playlist/save "{\"name\":\"$1\",\"playlist\":{\"videoPaths\":$RKP,\"name\":\"$1\"}}" >/dev/null; }
rk_rename() { post /playlist/rename "{\"name\":\"$1\",\"newName\":\"$2\"}" >/dev/null || bad "/playlist/rename $1 → $2 failed"; }
rk_bar() { post /playlist/state "{\"videoPaths\":$RKP,\"settings\":{\"order\":0},\"name\":\"$1\"}" >/dev/null; }
rk_from() {   # play $1 from item $2 (basename $3) and stop there: its point (its key $4: default name:$1)
  rk_bar "$1"; post /playlist/play-from "{\"paths\":$RKP,\"startIndex\":$2,\"settings\":{\"order\":0}}" >/dev/null
  waitfor $WAIT eval '[ "$(basename "$(cur path)")" = "'"$3"'" ] && settled' || bad "precondition: $1 from $3 → $(cur path)"
  stop_now; waitfor $WAIT rk_at "${4:-name:$1}" "$3" || bad "precondition: no point of $1 at $3: $(rk_keys)"
}
rk_play() {   # Play $1 → what it started with, as rk_cur; "no new start …" when none came (never an earlier one's: the callers compare)
  local n; n=$(rk_ncur); rk_bar "$1"; post /playlist/play "{\"paths\":$RKP,\"settings\":{\"order\":0}}" >/dev/null
  waitfor $WAIT rk_cur_more "$n" && waitfor $WAIT settled || { echo "no new start, or never settled"; return 1; }
  rk_cur
}
stop_now

for n in RkOne RkGone RkGone2 RkNever; do rk_save "$n"; done
rk_from RkOne 1 e2.mp4
rk_from RkGone 2 d.mp4; rk_from RkGone2 2 d.mp4; rm -f "$RKD/RkGone.json" "$RKD/RkGone2.json"   # points left by playlists that are gone
rk_rename RkOne RkTwo
waitfor $WAIT rk_at name:RkTwo e2.mp4 && [ "$(rk_point name:RkOne)" = none ] && ok "renamed while stopped: its point is under the new name only" || bad "RkOne → RkTwo: $(rk_keys)"
got=$(rk_play RkTwo); [ "$got" = '["e2.mp4",true]' ] && ok "…and Play resumes there" || bad "Play RkTwo: $got (want e2.mp4, resumed)"

# e2.mp4 (12 s) may loop meanwhile: it moved on by no more than the time that passed, counted across its end
rk_moved_on() { python3 -c "import sys; d = (float('$2') - float('$1')) % 12; sys.exit(0 if 0 < d <= $3 / 1000 + 1 else 1)"; }   # $1 → $2 (s) in $3 ms
n0=$(nsch); src=$(ctl state | jq -r '.graph["lay:VIRTUAL-1:main"].content'); w0=$(ms_now); t0=$(cur time_pos)
rk_rename RkTwo RkThree
waitfor $WAIT rk_key_is name:RkThree && ok "renamed while it plays: the rotation's key follows" || bad "key $(rk_key), want name:RkThree"
sleep 1; t1=$(cur time_pos); w1=$(ms_now)
[ "$(nsch)" = "$n0" ] && [ "$(ctl state | jq -r '.graph["lay:VIRTUAL-1:main"].content')" = "$src" ] && rk_moved_on "$t0" "$t1" $((w1 - w0)) \
  && ok "…it plays on, no switch ($t0 → $t1 s)" || bad "a rename disturbed the rotation: $(( $(nsch) - n0 )) switches, $t0 → $t1 s"
stop_now
waitfor $WAIT rk_at name:RkThree e2.mp4 && [ "$(rk_point name:RkTwo)" = none ] && ok "…and its point is put under the new name only" || bad "after the stop: $(rk_keys)"

rk_rename RkThree RkGone
waitfor $WAIT rk_at name:RkGone e2.mp4 && ok "a name a gone playlist left a point under: the renamed one's own wins" || bad "RkThree → RkGone: at $(rk_point name:RkGone), want e2.mp4 (d.mp4 = the leftover)"
rk_rename RkNever RkGone2
waitfor $WAIT rk_at name:RkGone2 none && ok "…and one never played inherits none" || bad "RkNever → RkGone2: at $(rk_point name:RkGone2)"
rk_rename RkGone RkTwo; rk_rename RkTwo RkThree; rk_rename RkThree RkTwo
waitfor $WAIT rk_at name:RkTwo e2.mp4 && [ "$(rk_point name:RkThree)" = none ] && ok "renamed three times, the last one back" || bad "RkGone → RkTwo → RkThree → RkTwo: $(rk_keys)"

post /playlist/delete '{"name":"RkTwo"}' >/dev/null; rk_save RkTwo
got=$(rk_play RkTwo); [ "$got" = '["e1.mp4",false]' ] && ok "a new playlist saved under a deleted one's name starts from the top" || bad "the new RkTwo: $got"
stop_now; waitfor $WAIT rk_at name:RkTwo e1.mp4
post /library/undo '{}' >/dev/null
waitfor $WAIT rk_at "name:RkTwo (2)" e2.mp4 && rk_at name:RkTwo e1.mp4 && ok "Undo of the delete, back as RkTwo (2): with its own point, the new one's untouched" || bad "after the Undo: $(rk_keys)"
got=$(rk_play "RkTwo (2)"); [ "$got" = '["e2.mp4",true]' ] || bad "Play RkTwo (2): $got"
n0=$(nsch); post /playlist/delete '{"name":"RkTwo (2)"}' >/dev/null
waitfor $WAIT rk_key_is bar || bad "deleted while it plays: key $(rk_key), want bar"
post /library/undo '{}' >/dev/null
waitfor $WAIT rk_key_is "name:RkTwo (2)" && [ "$(nsch)" = "$n0" ] && ok "deleted and undone while it plays: its key again, no switch" || bad "key $(rk_key), $(( $(nsch) - n0 )) switches"
stop_now; waitfor $WAIT rk_at "name:RkTwo (2)" e2.mp4 && ok "…and its point under its name" || bad "after the stop: $(rk_keys)"

# the bar becomes another playlist while it plays, with no new Play: the point is the playlist's it is when it stops
rk_from RkOther 2 d.mp4; rk_bar ""
post /playlist/play-from "{\"paths\":$RKP,\"startIndex\":1,\"settings\":{\"order\":0}}" >/dev/null
waitfor $WAIT cur_is path "$E2" && waitfor $WAIT settled && rk_key_is bar || bad "precondition: the unsaved bar from e2.mp4 → key $(rk_key), $(cur path)"
n0=$(nsch); rk_save RkMix; rk_bar RkMix
waitfor $WAIT rk_key_is name:RkMix && [ "$(nsch)" = "$n0" ] && ok "the bar saved under a name while it plays: its key follows, no switch" || bad "key $(rk_key), $(( $(nsch) - n0 )) switches"
stop_now; waitfor $WAIT rk_at name:RkMix e2.mp4 && ok "…and the point is the name's" || bad "after the stop: $(rk_keys)"
got=$(rk_play RkMix); [ "$got" = '["e2.mp4",true]' ] || bad "Play RkMix: $got"
post /playlist/state "{\"videoPaths\":[\"$E1\",\"$D\"],\"settings\":{\"order\":0},\"name\":\"RkOther\"}" >/dev/null
rk_items() { ctl get '{"path":"prog:main.items"}' | jq '.value|length'; }
waitfor $WAIT rk_key_is name:RkOther && waitfor $WAIT eval '[ "$(rk_items)" = 2 ]' || bad "precondition: RkOther loaded over RkMix: key $(rk_key), $(rk_items) items"
stop_now; sleep 0.5
rk_order() { jq --arg k "$1" '[.points[] | select(.[0] == $k) | .[1].order | length][0]' "$RKF"; }
waitfor $WAIT rk_at name:RkMix e2.mp4 && rk_at name:RkOther d.mp4 && [ "$(rk_order name:RkMix) $(rk_order name:RkOther)" = "3 3" ] \
  && ok "another playlist loaded over the playing one, then a stop: each keeps its own place and order" \
  || bad "RkMix at $(rk_point name:RkMix) of $(rk_order name:RkMix), RkOther at $(rk_point name:RkOther) of $(rk_order name:RkOther) (want e2.mp4 of 3, d.mp4 of 3)"
rk_from "" 0 e1.mp4 bar   # an older place of the unsaved bar
got=$(rk_play RkMix); [ "$got" = '["e2.mp4",true]' ] || bad "Play RkMix: $got"
post /playlist/delete '{"name":"RkMix"}' >/dev/null; waitfor $WAIT rk_key_is bar || bad "RkMix deleted while it plays: key $(rk_key)"
stop_now; waitfor $WAIT rk_at bar e2.mp4 && rk_at name:RkMix none && ok "deleted while it plays, then stopped: the point is the unsaved bar's, none under the name" || bad "after the delete and a stop: $(rk_keys)"
post /library/undo '{}' >/dev/null
waitfor $WAIT rk_at name:RkMix e2.mp4 && ok "…and its Undo finds the place it was deleted at" || bad "after the Undo: $(rk_keys)"
rk_bar "RkTwo (2)"

quit_player
rk_rename "RkTwo (2)" RkFour; rk_rename RkFour RkFive
rk_at "name:RkTwo (2)" e2.mp4 || bad "precondition: the point moved with no player running: $(rk_keys)"
backend_down; backend_up backend-rename.log   # the app closed and opened before the player runs again
start_player rk1
curl -sf -m 10 "$U/current" >/dev/null   # the backend meets the player at its next request
waitfor $WAIT rk_at name:RkFive e2.mp4 && [ "$(rk_point "name:RkTwo (2)")" = none ] && ok "renamed twice with no player: the next one catches up" || bad "after the player's start: $(rk_keys)"

got=$(rk_play RkFive); [ "$got" = '["e2.mp4",true]' ] || bad "Play RkFive: $got"
sleep 3   # a snapshot with the rotation in it
rk_rename RkFive RkSix; waitfor $WAIT rk_key_is name:RkSix || bad "precondition: key $(rk_key)"
oldCP=$CP; kill -9 "$CP"
waitfor 30000 eval 'CP=$(comp_pid); [ -n "$CP" ] && [ "$CP" != "$oldCP" ]' || bad "no player after the crash"
waitfor $WAIT rk_key_is name:RkSix && waitfor $WAIT cur_is path "$E2" && ok "renamed, then the player crashed: it plays on under the new name" || bad "after the crash: key $(rk_key), $(cur path)"
quit_player
rk_at name:RkSix e2.mp4 && [ "$(rk_point name:RkFive)" = none ] || bad "the point after a crash and a quit: $(rk_keys)"
serve_player serve-rk2.log -- --headless --outputs 640x360@60,320x180@60 --clock real --ao null --restore --session-start
waitfor $WAIT rk_key_is name:RkSix && waitfor $WAIT cur_is path "$E2" && ok "a restore resumes it under the new name" || bad "after the restore: key $(rk_key), $(cur path)"
stop_now

# Several screens: each keeps its own point of a playlist (resume.json: a point per key and program), and one rename, delete
# or Undo takes every one of them along: the screens that play it, one stopped, one unplugged, one back on All, and All.
rs_sid() { curl -sf -m 5 "$U/screens" | jq -r --arg c "$1" '[.screens[] | select(.connector==$c and .connected)][0].id // empty'; }
rs_get() { ctl get "{\"path\":\"$1\"}" 2>/dev/null | jq -r .value; }
rs_point() { jq -r --arg k "$1" --arg p "$2" '([.points[] | select(.[0] == $k and .[1].program == $p) | .[1].path | split("/") | .[-1]] + ["none"])[0]' "$RKF" 2>/dev/null; }
rs_points() { echo "$(rs_point "$1" "$R2") $(rs_point "$1" "$R4") $(rs_point "$1" prog:main)"; }   # key $1's: VIRTUAL-2's, VIRTUAL-4's, All's
rs_at() { [ "$(rs_points "$1")" = "$2" ]; }
rs_all() { jq -c '[.points[] | [.[0], .[1].program, (.[1].path | split("/") | .[-1])]]' "$RKF" 2>/dev/null; }
rs_keys() { echo "$(rs_get "$R2.key") $(rs_get "$R4.key") $(rs_get prog:main.key)"; }
rs_keys_are() { [ "$(rs_keys)" = "$1" ]; }
rs_shows() { [ "$(basename "$(rs_get "cur:$1.path")")" = "$2" ] && settled; }
rs_shown() { echo "$(basename "$(rs_get cur:VIRTUAL-2.path)") $(basename "$(rs_get cur:VIRTUAL-4.path)") $(basename "$(rs_get cur:VIRTUAL-1.path)")"; }
rs_curs() { ctl logs '{"kind_prefix":"program.current","limit":10000}' | jq -c --arg id "$1" '[.events[] | select(.id == $id) | [(.path | split("/") | .[-1]), .resumed]]'; }
rs_more() { [ "$(rs_curs "$1" | jq length)" -gt "$2" ]; }
rs_bar() { post "/playlist/state?screen=$2" "{\"videoPaths\":$RKP,\"settings\":{\"order\":0},\"name\":\"$1\"}" >/dev/null; }
rs_from() {   # play $1 on $2 (a screen's id or "all"), the output $3, from item $4 (basename $5)
  rs_bar "$1" "$2"; post /playlist/play-from "{\"paths\":$RKP,\"startIndex\":$4,\"settings\":{\"order\":0},\"screen\":\"$2\"}" >/dev/null
  waitfor $WAIT rs_shows "$3" "$5" || bad "precondition: $1 on $3 from $5 → $(rs_get "cur:$3.path")"
}
rs_play() {   # Play $1 on $2 → the item it started with, and whether it resumed; no new start: as rk_play
  local n id=prog:$2; [ "$2" = all ] && id=prog:main
  n=$(rs_curs "$id" | jq length); rs_bar "$1" "$2"
  post /playlist/play "{\"paths\":$RKP,\"settings\":{\"order\":0},\"screen\":\"$2\"}" >/dev/null
  waitfor $WAIT rs_more "$id" "$n" && waitfor $WAIT settled || { echo "no new start, or never settled"; return 1; }
  rs_curs "$id" | jq -c '.[-1]'
}
ctl headless.add_output '{"name":"VIRTUAL-4","width":320,"height":180}' >/dev/null
waitfor $WAIT eval '[ -n "$(rs_sid VIRTUAL-2)" ] && [ -n "$(rs_sid VIRTUAL-4)" ]' || bad "precondition: three screens"
N2=$(rs_sid VIRTUAL-2); N4=$(rs_sid VIRTUAL-4); R2=prog:$N2; R4=prog:$N4
for n in RsMix RsSolo; do rk_save "$n"; done
rs_from RsSolo all VIRTUAL-1 2 d.mp4; rs_from RsMix "$N2" VIRTUAL-2 1 e2.mp4; rs_from RsMix "$N4" VIRTUAL-4 2 d.mp4
stop_now
waitfor $WAIT rs_at name:RsMix "e2.mp4 d.mp4 none" && rs_at name:RsSolo "none none d.mp4" \
  && ok "two screens on one playlist, All on another: a point each" || bad "points after the stop: $(rs_all)"
rk_rename RsMix RsDuo
waitfor $WAIT rs_at name:RsDuo "e2.mp4 d.mp4 none" && rs_at name:RsMix "none none none" && rs_at name:RsSolo "none none d.mp4" \
  && ok "renamed while stopped: both screens' points follow, All's other playlist keeps its own" || bad "RsMix → RsDuo: $(rs_all)"
g0=$(rs_play RsSolo all); g2=$(rs_play RsDuo "$N2"); g4=$(rs_play RsDuo "$N4")
[ "$g2 $g4 $g0" = '["e2.mp4",true] ["d.mp4",true] ["d.mp4",true]' ] && ok "…and each resumes where it was" || bad "Play RsDuo on both, RsSolo on All: $g2 $g4 $g0"

# while they play: the point moves before the key changes, so no rotation takes it for another playlist and starts again
rs_steady() {   # $1 = what was done, $2 = the keys wanted
  waitfor $WAIT rs_keys_are "$2"; sleep 0.5
  [ "$(rs_keys)" = "$2" ] && [ "$(rk_ncur) $(nsch)" = "$rs0" ] && [ "$(rs_shown)" = "e2.mp4 d.mp4 d.mp4" ] && ok "$1: keys $2, every screen plays on" \
    || bad "$1: keys $(rs_keys) (want $2), starts and switches $(rk_ncur) $(nsch) (were $rs0), on screen $(rs_shown)"
}
rs0="$(rk_ncur) $(nsch)"
rk_rename RsDuo RsTrio; rs_steady "renamed while both play it" "name:RsTrio name:RsTrio name:RsSolo"
post /playlist/delete '{"name":"RsTrio"}' >/dev/null
rs_steady "deleted while both play it" "bar:$N2 bar:$N4 name:RsSolo"
tk=$(jq -r '.[-1].to' "$XDG_DATA_HOME/liascape/playlist-moves.json" 2>/dev/null)
waitfor $WAIT rs_at "$tk" "e2.mp4 d.mp4 none" && ok "…their points set aside, one for each screen" || bad "after the delete (key $tk): $(rs_all)"
post /library/undo '{}' >/dev/null
rs_steady "…and its Undo" "name:RsTrio name:RsTrio name:RsSolo"
stop_now
waitfor $WAIT rs_at name:RsTrio "e2.mp4 d.mp4 none" && rs_at name:RsSolo "none none d.mp4" && rs_at "$tk" "none none none" \
  && ok "…each screen has its own point back" || bad "after the Undo and a stop: $(rs_all)"

# deleted, the name taken by a new playlist that one of them plays, then the Undo: back as "RsTrio (2)"
post /playlist/delete '{"name":"RsTrio"}' >/dev/null; rk_save RsTrio
got=$(rs_play RsTrio "$N2"); [ "$got" = '["e1.mp4",false]' ] && ok "a new playlist under the deleted one's name starts from the top on a screen that played the old one" || bad "the new RsTrio: $got"
stop_now; waitfor $WAIT rs_at name:RsTrio "e1.mp4 none none" || bad "precondition: the new RsTrio's point: $(rs_all)"
post /library/undo '{}' >/dev/null
waitfor $WAIT rs_at "name:RsTrio (2)" "e2.mp4 d.mp4 none" && rs_at name:RsTrio "e1.mp4 none none" \
  && ok "the Undo, back as RsTrio (2): each screen's own point, the new one's untouched" || bad "after the Undo as (2): $(rs_all)"

# one unplugged, the other back on All (a Play on All), All on another playlist
ctl headless.remove_output '{"name":"VIRTUAL-4"}' >/dev/null
rk_play RsSolo >/dev/null || bad "precondition: RsSolo never started on All"
waitfor $WAIT rs_shows VIRTUAL-2 d.mp4 || bad "precondition: VIRTUAL-2 back on All → $(rs_get cur:VIRTUAL-2.path)"
rk_rename "RsTrio (2)" RsFour
waitfor $WAIT rs_at name:RsFour "e2.mp4 d.mp4 none" && ok "renamed with one screen unplugged and the other back on All: both points follow" || bad "RsTrio (2) → RsFour: $(rs_all)"
ctl headless.add_output '{"name":"VIRTUAL-4","width":320,"height":180}' >/dev/null
waitfor $WAIT eval '[ "$(rs_sid VIRTUAL-4)" = "$N4" ]' || bad "precondition: VIRTUAL-4 plugged back is $(rs_sid VIRTUAL-4), was $N4"
g2=$(rs_play RsFour "$N2"); g4=$(rs_play RsFour "$N4")
[ "$g2 $g4" = '["e2.mp4",true] ["d.mp4",true]' ] && ok "…plugged back and on their own again, each resumes where it was" || bad "Play RsFour on both: $g2 $g4"
stop_now; waitfor $WAIT rs_at name:RsFour "e2.mp4 d.mp4 none" || bad "precondition: RsFour's points: $(rs_all)"

# All and a screen on the same playlist
rs_from RsFour all VIRTUAL-1 0 e1.mp4; rs_from RsFour "$N2" VIRTUAL-2 1 e2.mp4
post /playlist/delete '{"name":"RsFour"}' >/dev/null
waitfor $WAIT eval '[ "$(rs_get "$R2.key") $(rs_get prog:main.key)" = "bar:$N2 bar" ]' || bad "All and VIRTUAL-2 after the delete: keys $(rs_keys)"
post /library/undo '{}' >/dev/null; waitfor $WAIT eval '[ "$(rs_get "$R2.key") $(rs_get prog:main.key)" = "name:RsFour name:RsFour" ]' || bad "…after its Undo: keys $(rs_keys)"
stop_now
waitfor $WAIT rs_at name:RsFour "e2.mp4 d.mp4 e1.mp4" && ok "deleted and undone on All and a screen: All's point and the screen's apart" || bad "All and VIRTUAL-2 on RsFour: $(rs_all)"

# a screen's own bar saved under a name while it plays
rs_from "" "$N2" VIRTUAL-2 1 e2.mp4; [ "$(rs_get "$R2.key")" = "bar:$N2" ] || bad "precondition: VIRTUAL-2's key $(rs_get "$R2.key")"
rk_save RsNew; rs_bar RsNew "$N2"
waitfor $WAIT eval '[ "$(rs_get "$R2.key")" = name:RsNew ]' || bad "VIRTUAL-2's bar saved as RsNew: key $(rs_get "$R2.key")"
stop_now; waitfor $WAIT rs_at name:RsNew "e2.mp4 none none" && ok "a screen's own bar saved under a name while it plays: the point is the name's" || bad "after the stop: $(rs_all)"

# no player: renamed twice, deleted and undone; the next one gets every move
quit_player
rk_rename RsFour RsFive; rk_rename RsFive RsSix
post /playlist/delete '{"name":"RsSix"}' >/dev/null; post /library/undo '{}' >/dev/null
rs_at name:RsFour "e2.mp4 d.mp4 e1.mp4" || bad "precondition: the points moved with no player running: $(rs_all)"
start_player rk3; curl -sf -m 10 "$U/current" >/dev/null
waitfor $WAIT rs_at name:RsSix "e2.mp4 d.mp4 e1.mp4" && rs_at name:RsFour "none none none" \
  && ok "renamed, deleted and undone with no player: the next one gives every screen its point" || bad "after the player's start: $(rs_all)"
waitfor $WAIT eval '[ "$(rs_sid VIRTUAL-2)" = "$N2" ]' || bad "precondition: VIRTUAL-2 on the new player"
got=$(rs_play RsSix "$N2"); [ "$got" = '["e2.mp4",true]' ] && ok "…and it resumes there" || bad "Play RsSix on VIRTUAL-2: $got"
stop_now
for t in "$N2" "$N4"; do post "/playlist/state?screen=$t" '{"videoPaths":[],"settings":{"order":0},"name":null}' >/dev/null; done
post /playlist/state '{"videoPaths":[],"settings":{"order":0},"name":null}' >/dev/null
setting '.GlobalSwitchWhenVideoEnds = true | .GlobalIntervalSeconds = 0 | .GlobalPlaylistStart = "start_over"'
fi

# before the one-monitor section, which starts a full run on a fresh library: this one wipes it
if [ -z "$IT_ONLY" ] || [ "$IT_ONLY" = clear ]; then
echo "== Clear library: a running rotation never plays a cleared wallpaper, on All and on a screen of its own"
# What shows stays on, now a single wallpaper (Web/AppOps.cs ClearLibrary); a rotation with items from outside the library
# goes on with those. A 2 s timer: a rotation left running would try the next cleared item within the wait.
setting '.GlobalTransitionEnabled = false'
CL1=$(lib_import "$A" "clear one"); CL2=$(lib_import "$Bc" "clear two"); CL3=$(lib_import "$D" "clear three")
cl_on() { ctl state | jq -r --arg l "lay:$1:main" '.graph as $g | $g[$g[$l].content].path // empty' 2>/dev/null; }
cl_progs() { ctl state | jq -c '[.programs[].id] | sort'; }
cl_items() { ctl get "{\"path\":\"$1.items\"}" 2>/dev/null | jq -c '[.value[]?.path | split("/") | .[-1]]'; }
cl_n() { ctl logs '{"kind_prefix":"program.current","limit":10000}' | jq '.events|length'; }
cl_asked() { ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq -c --argjson n "$1" --arg l "$LIB/" '[.events[$n:][] | .path // empty | select(startswith($l)) | split("/") | .[-1]]'; }
cl_play() {   # $1 = paths, $2 = a screen's id ("" = All)
  local s=""; [ -n "$2" ] && s=",\"screen\":\"$2\""
  post /playlist/play "{\"paths\":$1,\"settings\":{\"overrideGlobalSettings\":true,\"switchWhenVideoEnds\":false,\"intervalSeconds\":2}$s}" >/dev/null
}
CLS=$(curl -sf -m 5 "$U/screens" | jq -r '[.screens[] | select(.connector == "VIRTUAL-2" and .connected)][0].id // empty')
[ -n "$CL1" ] && [ -n "$CL2" ] && [ -n "$CL3" ] && [ -n "$CLS" ] || bad "precondition: three items in the library, VIRTUAL-2 a screen → \"$CL1\" \"$CL2\" \"$CL3\" \"$CLS\""
cl_play "[\"$CL1\",\"$CL2\",\"$CL3\"]" ""; waitfor $WAIT eval '[ -n "$(cl_on VIRTUAL-1)" ]'
cl_play "[\"$CL3\",\"$CL1\",\"$CL2\"]" "$CLS"
WANT_CL=$(jq -nc --arg s "prog:$CLS" '["prog:main", $s] | sort')
n0=$(cl_n); waitfor $WAIT eval '[ "$(cl_progs)" = "$WANT_CL" ]' && waitfor 15000 eval '[ "$(cl_n)" -ge $((n0 + 4)) ]' \
  || bad "precondition: both rotations run → programs $(cl_progs), $(( $(cl_n) - n0 )) switches"
post /library/clear '{}' >/dev/null
waitfor $WAIT eval '[ "$(cl_progs)" = "[]" ]' && ok "both rotations ended" || bad "after the clear: programs $(cl_progs), items $(cl_items prog:main) / $(cl_items "prog:$CLS")"
waitfor $WAIT settled; n1=$(nsch); v1=$(cl_on VIRTUAL-1); v2=$(cl_on VIRTUAL-2); sleep 6
[ "$(cl_asked "$n1")" = "[]" ] && ok "…no cleared wallpaper is asked for in 6 s" || bad "…asked for since: $(cl_asked "$n1")"
[ -n "$v1" ] && [ -n "$v2" ] && [ "$(cl_on VIRTUAL-1)" = "$v1" ] && [ "$(cl_on VIRTUAL-2)" = "$v2" ] \
  && ok "…each screen keeps what it showed ($(basename "$v1"), $(basename "$v2"))" || bad "…the screens: $v1 → $(cl_on VIRTUAL-1), $v2 → $(cl_on VIRTUAL-2)"
[ "$(curl -sf -m 5 "$U/screens" | jq -c --arg s "$CLS" '.screens[] | select(.id == $s) | .follows')" = false ] && ok "…$CLS still on a wallpaper of its own" || bad "…$CLS follows All"
stop_now
CL1=$(lib_import "$A" "clear one")
[ -n "$CL1" ] || bad "precondition: an item in the library again"
cl_play "[\"$CL1\",\"$Bc\",\"$C\"]" ""
waitfor $WAIT eval '[ "$(cl_items prog:main | jq length)" = 3 ] && [ "$(cl_on VIRTUAL-1)" = "$CL1" ] && settled' \
  || bad "precondition: three items, the library's on screen → $(cl_items prog:main), $(cl_on VIRTUAL-1)"
post /library/clear '{}' >/dev/null
waitfor $WAIT eval '[ "$(cl_items prog:main)" = "[\"$(basename "$Bc")\",\"$(basename "$C")\"]" ]' && ok "a rotation with two from outside the library goes on with them" \
  || bad "after the clear: items $(cl_items prog:main), programs $(cl_progs)"
n1=$(nsch); n0=$(cl_n)
waitfor 12000 eval '[ "$(cl_n)" -ge $((n0 + 2)) ]' && [ "$(cl_asked "$n1")" = "[]" ] && ok "…and switches between those alone" \
  || bad "…$(( $(cl_n) - n0 )) switches, cleared ones asked for: $(cl_asked "$n1")"
stop_now
post /playlist/state '{"videoPaths":[],"settings":{"order":0},"name":null}' >/dev/null
setting '.GlobalTransitionEnabled = true'
fi

if [ -z "$IT_ONLY" ] || [ "$IT_ONLY" = single ]; then
echo "== one monitor"
# What most people have: one monitor, no screens.json yet. Only commands and fields from before the screens, so this same
# section passes against a tree without them (copy this script into it): one monitor plays as it always did.
if [ -z "$IT_ONLY" ]; then   # after the other sections: a fresh config and library, and a player with one monitor
  stop_now; backend_down; player_quit
  rm -rf "${XDG_CONFIG_HOME:?}/liascape" "${XDG_DATA_HOME:?}/liascape" "${XDG_STATE_HOME:?}/liascape"; mkdir -p "$XDG_CONFIG_HOME/liascape"
  cp "$T/settings0.json" "$XDG_CONFIG_HOME/liascape/settings.json"; echo 0 > "$XDG_CONFIG_HOME/liascape/serve.port"
  MONITORS=640x360@60; echo "$MONITORS" > "$T/outs"
  start_player single; backend_up backend-single.log
fi
one_cli() { LIASCAPE_PLAYER_BIN=$HB/liascape-player cli "$@"; }
b_() { basename "$1"; }
srcs_now() { ctl state | jq '[.graph | keys[] | select(startswith("src"))] | length'; }
progs_now() { ctl state | jq -c '[.programs[].id]'; }
errors_now() { ctl logs '{"limit":10000}' | jq -c '[.events[] | select(.level == "error" or (.kind | test("failed|dropped|mismatch|rejected"))) | {kind, reason, error, why}]'; }
# after every step: one source per monitor that shows something, prog:main and no other program, nothing gone wrong
steady_ok() { settled && [ "$(srcs_now)" = "$WANT_SRC" ] && [ "$(progs_now)" = "$WANT_PROG" ]; }
steady() {   # $1 = the step, $2 = its programs, $3 = its sources (default 1)
  WANT_PROG=$2; WANT_SRC=${3:-1}
  waitfor $WAIT steady_ok && [ "$(errors_now)" = '[]' ] && ok "  $1: $WANT_SRC source(s), programs $WANT_PROG, no error" \
    || bad "  $1: $(srcs_now) source(s) (want $WANT_SRC), programs $(progs_now) (want $WANT_PROG), errors $(errors_now | head -c 600)"
}
MAIN='["prog:main"]'; NONE='[]'
prog_main() { ctl state | jq -c '.programs[0] | {path: (.path // "" | split("/") | .[-1]), index}'; }
at_item() { cur_is path "$1" && settled && [ "$(ctl state | jq -r '.programs[0].path')" = "$1" ]; }
one_play() {   # $1 = paths JSON, $2 = the interval (s), $3 = the item to play from (none: its own start)
  local st="\"settings\":{\"overrideGlobalSettings\":true,\"switchWhenVideoEnds\":false,\"intervalSeconds\":$2,\"playlistStart\":\"resume\"}"
  if [ -n "${3:-}" ]; then post /playlist/play-from "{\"paths\":$1,\"startIndex\":$3,$st}" >/dev/null
  else post /playlist/play "{\"paths\":$1,$st}" >/dev/null; fi
}
OA=$(lib_import "$A" "one a"); OB=$(lib_import "$Bc" "one b"); OC=$(lib_import "$C" "one c"); OD=$(lib_import "$D" "one d")
[ -n "$OA" ] && [ -n "$OB" ] && [ -n "$OC" ] && [ -n "$OD" ] || bad "precondition: the library's imports"
OS=$LIB/workshop/900000401; mk_scene "$OS" '{"pattern":"solid","rgb":[255,0,0],"native":[640,360]}'
setting '.AllowScenes = true'

post /apply "{\"path\":\"$OA\"}" >/dev/null; waitfor $WAIT shows "$OA" && ok "apply a" || bad "apply a → $(b_ "$(cur path)")"
n0=$(nsch); post /apply "{\"path\":\"$OB\"}" >/dev/null
waitfor $WAIT switched_to "$OB" "$n0" && waitfor $WAIT shows "$OB" && [ "$(method_of "$sc")" = "fade full-live" ] && ok "apply b (video to video): $(method_of "$sc")" \
  || bad "apply b → $(b_ "$(cur path)"), $(method_of "$sc")"
steady "video to video" "$NONE"
n0=$(nsch); post /apply "{\"path\":\"$OS\"}" >/dev/null
waitfor 20000 scene_ready "$OS" && waitfor $WAIT switched_to "$OS" "$n0" && ok "apply a scene: $(method_of "$sc")" || bad "apply a scene → $(b_ "$(cur path)")"
steady "video to scene" "$NONE"
post /apply "{\"path\":\"$OA\"}" >/dev/null; waitfor $WAIT shows "$OA" && ok "apply a (scene to video)" || bad "apply a over the scene → $(b_ "$(cur path)")"
steady "scene to video" "$NONE"
post /next '{}' >/dev/null; waitfor $WAIT eval '! cur_is path "$OA" && settled' && n1=$(b_ "$(cur path)") && post /prev '{}' >/dev/null && waitfor $WAIT shows "$OA" \
  && ok "the library's next and previous: a, another, a" || bad "the library's next / previous: ${n1:-} → $(b_ "$(cur path)")"
stop_now; steady "stopped" "$NONE" 0
post /action '{"name":"play"}' >/dev/null; waitfor $WAIT shows "$OA" && ok "stop, then play → a again" || bad "play after a stop → $(b_ "$(cur path)")"
steady "played again" "$NONE"

one_play "[\"$OA\",\"$OB\",\"$OC\"]" 2
waitfor $WAIT at_item "$OA" && ok "Play [a, b, c] → a" || bad "Play → $(prog_main)"
c0=$(ctl logs '{"kind_prefix":"program.current","limit":10000}' | jq '.events | length'); sleep 5
c1=$(ctl logs '{"kind_prefix":"program.current","limit":10000}' | jq '.events | length')
[ $((c1 - c0)) -ge 2 ] && [ $((c1 - c0)) -le 3 ] && ok "it advances by itself (2 or 3 switches in 5 s, every 2 s)" || bad "$((c1 - c0)) switches in 5 s at 2 s"
one_play "[\"$OA\",\"$OB\",\"$OC\"]" 600 1
waitfor $WAIT at_item "$OB" && ok "Play from b" || bad "Play from b → $(prog_main)"
steady "a playlist" "$MAIN"
post /next '{}' >/dev/null; waitfor $WAIT at_item "$OC" && ok "next → c" || bad "next → $(prog_main)"
post /next '{}' >/dev/null; waitfor $WAIT at_item "$OA" && ok "next, round → a" || bad "next, round → $(prog_main)"
post /prev '{}' >/dev/null; waitfor $WAIT at_item "$OC" && ok "previous → c" || bad "previous → $(prog_main)"
post /random '{}' >/dev/null; waitfor $WAIT eval '{ at_item "$OA" || at_item "$OB"; }' && ok "random → another item" || bad "random → $(prog_main)"
steady "next, previous, random" "$MAIN"
one_play "[\"$OA\",\"$OB\",\"$OC\"]" 600 1; waitfor $WAIT at_item "$OB" || bad "precondition: from b → $(prog_main)"
post /playlist/state "{\"videoPaths\":[\"$OA\",\"$OC\"]}" >/dev/null; sleep 1
at_item "$OB" && ok "b removed while it plays → it plays on" || bad "b removed while it plays → $(prog_main)"
post /next '{}' >/dev/null; waitfor $WAIT at_item "$OC" && ok "…then next → c (from its place)" || bad "…then next → $(prog_main)"
post /playlist/state "{\"name\":\"Two\",\"videoPaths\":[\"$OD\",\"$OA\"]}" >/dev/null
waitfor $WAIT eval '[ "$(ctl get "{\"path\":\"prog:main.key\"}" | jq -r .value)" = "name:Two" ]' && at_item "$OC" && ok "another playlist loaded → c plays on" || bad "another playlist loaded → $(prog_main), key $(ctl get '{"path":"prog:main.key"}' | jq -r .value)"
post /next '{}' >/dev/null; waitfor $WAIT eval '{ at_item "$OD" || at_item "$OA"; }' && ok "…then next → $(b_ "$(cur path)" | cut -d- -f1), an item of the new one" || bad "…then next → $(prog_main)"
steady "another playlist" "$MAIN"

one_play "[\"$OA\",\"$OB\",\"$OC\"]" 600 0; waitfor $WAIT at_item "$OA" || bad "precondition: from a → $(prog_main)"
setting '.Volume = 50 | .Speed = 1.5 | .VideoScale = "fit"'
live_all() { cur_near gain.user "$(dB 50)" 0.05 && cur_near speed 1.5 && [ "$(ctl get '{"path":"lay:VIRTUAL-1:main.fit"}' | jq -r .value)" = fit ]; }
waitfor $WAIT live_all && ok "volume 50, speed 1.5, fit: live" || bad "live settings: gain.user $(cur gain.user), speed $(cur speed), fit $(ctl get '{"path":"lay:VIRTUAL-1:main.fit"}' | jq -r .value)"
post /library/volume "{\"path\":\"$OA\",\"intValue\":30}" >/dev/null; post /library/speed "{\"path\":\"$OA\",\"doubleValue\":0.8}" >/dev/null
waitfor $WAIT eval 'cur_near gain.user "$(dB 30)" 0.05 && cur_near speed 0.8' && ok "a's own volume 30 and speed 0.8: live" || bad "a's own: gain.user $(cur gain.user), speed $(cur speed)"
post /next '{}' >/dev/null; waitfor $WAIT at_item "$OB" && live_all && ok "next → b at the global volume, speed and fit" || bad "next → $(prog_main), gain.user $(cur gain.user), speed $(cur speed)"
post /mute '{"value":true,"user":true}' >/dev/null; waitfor $WAIT cur_near gain.mute -96 && ok "mute" || bad "mute → $(cur gain.mute)"
post /next '{}' >/dev/null; waitfor $WAIT at_item "$OC" && cur_near gain.mute -96 && ok "…kept by the next item" || bad "mute × next → $(prog_main), gain.mute $(cur gain.mute)"
post /mute '{"value":false,"user":true}' >/dev/null; waitfor $WAIT cur_near gain.mute 0 && ok "unmute" || bad "unmute → $(cur gain.mute)"
steady "live settings" "$MAIN"
backend_down
one_cli volume-up; waitfor $WAIT cur_near gain.user "$(dB 55)" 0.05 && ok "the app closed: liascape volume-up → 55 %" || bad "volume-up, no backend → $(cur gain.user)"
one_cli next; waitfor $WAIT at_item "$OA" && waitfor 2000 eval 'cur_near gain.user "$(dB 30)" 0.05 && cur_near speed 0.8' && ok "…next → a at its own volume and speed" || bad "next, no backend → $(prog_main), gain.user $(cur gain.user), speed $(cur speed)"
one_cli volume-up; waitfor $WAIT cur_near gain.user "$(dB 35)" 0.05 && ok "…volume-up there → a's own, 35 %" || bad "volume-up on a's own, no backend → $(cur gain.user)"
one_cli next; waitfor $WAIT at_item "$OB" && waitfor 2000 cur_near gain.user "$(dB 55)" 0.05 && ok "…next → b at 55 %" || bad "next, no backend → $(prog_main), gain.user $(cur gain.user)"
one_cli toggle-mute; waitfor $WAIT cur_near gain.mute -96 && one_cli toggle-mute && waitfor $WAIT cur_near gain.mute 0 && ok "…toggle-mute twice" || bad "toggle-mute, no backend → $(cur gain.mute)"
steady "the app closed" "$MAIN"

# the player quits and `liascape restore` brings back what it showed: the same item, its place, the pause
one_cli toggle-pause; waitfor $WAIT paused_is true || bad "precondition: paused"
was=$(prog_main); up=$(ctl state | jq -c '.programs[0].upcoming'); player_quit; restore_cli
waitfor 20000 at_item "$OB" && [ "$(prog_main)" = "$was" ] && [ "$(ctl state | jq -c '.programs[0].upcoming')" = "$up" ] && paused_is true \
  && ok "the player quits, restore → b, at the same place, still paused" || bad "restore → $(prog_main) (was $was), upcoming $(ctl state | jq -c '.programs[0].upcoming') (was $up), paused $(playerPaused)"
steady "restored" "$MAIN"
one_cli toggle-pause; waitfor $WAIT paused_is false || bad "after: unpaused"
backend_up backend-single2.log
cp0=$(comp_pid); waitfor 20000 eval 'jq -e --arg p "$OB" "[.programs[]?.current_path] == [\$p]" "$SNAP" >/dev/null 2>&1' || bad "precondition: b in the snapshot"
kill -9 "$cp0"; waitfor 20000 eval '[ -n "$(comp_pid)" ] && [ "$(comp_pid)" != "$cp0" ] && at_item "$OB"' && [ "$(prog_main)" = "$was" ] && ok "the player crashes → b again, at the same place" \
  || bad "crash → $(prog_main) (was $was)"
steady "after a crash" "$MAIN"

# the monitor goes and comes back, then comes back as another connector: a playlist, then a single wallpaper
one_back() {   # $1 = what plays, $2 = its programs, $3 = its path
  ctl headless.remove_output '{"name":"VIRTUAL-1"}' >/dev/null; sleep 1
  steady "$1, the monitor unplugged" "$2"
  ctl headless.add_output '{"name":"VIRTUAL-1","width":640,"height":360}' >/dev/null
  waitfor $WAIT shows "$3" && ok "$1: the monitor plugged back → $(b_ "$3" | cut -d- -f1)" || bad "$1: plugged back → $(b_ "$(cur path)")"
  steady "$1, plugged back" "$2"
  ctl headless.remove_output '{"name":"VIRTUAL-1"}' >/dev/null; sleep 1
  ctl headless.add_output '{"name":"VIRTUAL-5","width":640,"height":360}' >/dev/null
  waitfor $WAIT shows "$3" && ok "$1: back on another connector → $(b_ "$3" | cut -d- -f1)" || bad "$1: back on another connector → $(b_ "$(cur path)")"
  steady "$1, on another connector" "$2"
}
one_home() { ctl headless.remove_output '{"name":"VIRTUAL-5"}' >/dev/null; sleep 1; ctl headless.add_output '{"name":"VIRTUAL-1","width":640,"height":360}' >/dev/null; }
one_back "a playlist" "$MAIN" "$OB"
post /next '{}' >/dev/null; waitfor $WAIT at_item "$OC" && ok "…its next plays there → c" || bad "next on the other connector → $(prog_main)"
one_home; waitfor $WAIT shows "$OC" || bad "after: VIRTUAL-1 again → $(b_ "$(cur path)")"
post /apply "{\"path\":\"$OD\"}" >/dev/null; waitfor $WAIT shows "$OD" || bad "precondition: apply d → $(b_ "$(cur path)")"
steady "a single wallpaper over a playlist" "$NONE"
one_back "a single wallpaper" "$NONE" "$OD"
one_home; waitfor $WAIT shows "$OD" || bad "after: VIRTUAL-1 again → $(b_ "$(cur path)")"
backend_down; player_quit; restore_cli
waitfor 20000 shows "$OD" && ok "a single wallpaper: the player quits, restore → d" || bad "restore → $(b_ "$(cur path)")"
steady "a single wallpaper restored" "$NONE"
backend_up backend-single3.log

# scenes switched off and on under a playlist that has one
one_play "[\"$OA\",\"$OS\",\"$OB\"]" 600 0; waitfor $WAIT at_item "$OA" || bad "precondition: [a, scene, b] from a → $(prog_main)"
one_skip() { [ "$(ctl get '{"path":"prog:main.items"}' | jq -c '[.value[] | .skip // false]')" = "$1" ]; }
setting '.AllowScenes = false'; waitfor $WAIT one_skip '[false,true,false]' || bad "scenes off: skips $(ctl get '{"path":"prog:main.items"}' | jq -c '[.value[].skip]')"
post /next '{}' >/dev/null; waitfor $WAIT at_item "$OB" && ok "scenes off: next goes past the scene → b" || bad "scenes off: next → $(prog_main)"
steady "scenes off" "$MAIN"
setting '.AllowScenes = true'; waitfor $WAIT one_skip '[false,false,false]' || bad "scenes on: skips $(ctl get '{"path":"prog:main.items"}' | jq -c '[.value[].skip]')"
post /next '{}' >/dev/null; waitfor $WAIT at_item "$OA" || bad "precondition: round to a → $(prog_main)"
post /next '{}' >/dev/null; waitfor 20000 scene_ready "$OS" && ok "scenes on again: next → the scene" || bad "scenes on: next → $(prog_main)"
steady "scenes on" "$MAIN"
stop_now; steady "stopped at the end" "$NONE" 0
fi

echo "== no settings dump in the logs"
grep -q SteamRefreshToken "$T/backend.log" "$XDG_CACHE_HOME/liascape/liascape-player-adapter.log" 2>/dev/null && bad "settings dumped to a log" || ok "no settings dump in the logs"

echo "== no real network"
# every log under $T: the backends', the one-shot CLIs', the adapter's
rn=$(lp_real_network "$T")
[ -z "$rn" ] && ok "no call to a real server (none refused, no Steam session)" \
  || { bad "real network: $(awk '{n += $1} END {print n}' <<<"$rn") call(s) to real servers:"; echo "$rn"; }

echo "== adapter log (tail)"
tail -n 8 "$XDG_CACHE_HOME/liascape/liascape-player-adapter.log" 2>/dev/null | sed 's/^/     /'
nj=$(cat "$T/post-not-json.log" 2>/dev/null | wc -l); fail=$((fail + nj))   # post()'s body-not-JSON FAILs (above)
echo "RESULT pass=$pass fail=$fail"
[ $fail = 0 ]
