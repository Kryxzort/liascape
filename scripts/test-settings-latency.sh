#!/usr/bin/env bash
# Hermetic latency check of the Settings page's hot paths on liascape-player, with a library the
# size of a real one (300 items, every one loudness-measured, NormalizeAudio on): a no-op POST /settings
# (what every debounced slider save costs), /preview {global:true} (the slider's live drag preview), and Play of that
# whole library as a playlist (the press → the player's switch), and that Play while the player isn't running (the
# press → B on screen across the player's start).
# A no-op /settings must stay cheap: a loudness backfill that scans the whole library on the request thread,
# parsing index.json per item, costs ~150–550 ms a save.
#
# Hermetic like scripts/test-liascape-player-adapter.sh: temp HOME + every XDG dir (own settings.json, library,
# player socket), a private `liascape-player serve --headless --clock real --ao null`, its own backend port;
# never touches another backend, the real library or the real player. Everything is stopped on exit.
#
# Usage: scripts/test-settings-latency.sh [--no-build]   (env N = library size, default 300; LIASCAPE_LAT_DLL = another backend build,
#   LIASCAPE_LAT_PLAYER = another player build, LIASCAPE_LAT_OUTPUTS = the headless outputs, default 640x360@60,
#   LIASCAPE_LAT_COLD_STOPPED=1 = the cold Play finds nothing to restore: the wallpaper stopped before the quit)
#   LIASCAPE_KEEP_TMP=1 keeps the temp folder; a failed run keeps only its logs / screenshots and prints where (last line).
# Needs: dotnet (or DOTNET=…), ffmpeg, jq, curl, python3. Last line `RESULT pass=N fail=M`, exit 0 = pass.
set -u
. "$(dirname "${BASH_SOURCE[0]}")/test-lock.sh" # one heavy test run at a time on this machine
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
. "$ROOT/scripts/test-tmp.sh"   # lp_tmp_done: the temp folder goes on exit; LIASCAPE_KEEP_TMP=1 keeps it
. "$ROOT/scripts/test-no-network.sh"   # lp_real_network: a call to a real server fails the run
BUILD=1; [ "${1:-}" = "--no-build" ] && BUILD=0
[ -n "${LIASCAPE_NETNS:-}" ] && BUILD=0   # built outside, before the namespace
DOTNET=${DOTNET:-$(command -v dotnet || true)}
[ -n "$DOTNET" ] || { echo "dotnet not found — set DOTNET=/path/to/dotnet"; exit 2; }
for t in ffmpeg jq curl python3; do command -v $t >/dev/null || { echo "missing: $t"; exit 2; }; done
B=${LIASCAPE_LAT_PLAYER:-$ROOT/src/player/target/debug/liascape-player}   # LIASCAPE_LAT_PLAYER: another player build (the release one)
DLL=${LIASCAPE_LAT_DLL:-$ROOT/src/backend/bin/Debug/net10.0/liascape-backend.dll}   # LIASCAPE_LAT_DLL: another build (an older one, for a RED run)
if [ $BUILD = 1 ]; then
  (cd "$ROOT" && env -u LD_LIBRARY_PATH cargo build -q --manifest-path src/player/Cargo.toml) || { echo "cargo build failed"; exit 2; }
  "$DOTNET" build "$ROOT/src/backend" -nologo -v q 2>&1 | grep -E " error |Build succeeded" | sort -u
  [ ${PIPESTATUS[0]} = 0 ] || { echo "dotnet build failed"; exit 2; }
fi
[ -x "$B" ] && [ -f "$DLL" ] || { echo "not built: $B / $DLL (drop --no-build)"; exit 2; }
# Everything from here on runs in its own network namespace (scripts/test-netns.sh, as this user): what the suite starts
# (the backend, the player, mpv, ffmpeg) reaches no real network and looks no name up, under the backend's own
# LIASCAPE_TEST_NO_NETWORK guard. exec'd in place: this pid keeps the test lock.
if [ -z "${LIASCAPE_NETNS:-}" ]; then
  NSD=$(lp_tmp_make liascape-ns)
  LIASCAPE_NETNS=$NSD exec unshare -rnm bash "$ROOT/scripts/test-netns.sh" --own-uid "$NSD" bash "${BASH_SOURCE[0]}" "$@"
fi
lp_netns_entered
lp_no_lookup "RESULT pass=0 fail=1" || exit 1
N=${N:-300}
T=$(lp_tmp_make liascape-lat)   # short: a unix socket path must be < 108 bytes
LIB=$T/home/.local/share/liascape/library/imported
mkdir -p "$T/home/.config/liascape" "$T/home/.cache" "$LIB" "$T/rt" "$T/st"
export HOME=$T/home XDG_CONFIG_HOME=$T/home/.config XDG_CACHE_HOME=$T/home/.cache XDG_DATA_HOME=$T/home/.local/share
export LIASCAPE_SECRETS=file # Helpers/SecretStore.cs: the Steam secrets never reach the session's keyring from a test
# never the desktop's session bus: a test backend puts no tray icon in the user's bar (Helpers/TrayHelper.cs)
export DBUS_SESSION_BUS_ADDRESS=unix:path=$T/no-bus
# every curl here goes to the private backend: it carries the backend's API token (serve.token beside serve.port, read
# per call — a restarted backend may have written it since; .claude/rules/backend/api.md § Security). /health needs none.
curl() { command curl -H "X-Liascape-Token: $(cat "$XDG_CONFIG_HOME/liascape/serve.token" 2>/dev/null)" "$@"; }
export XDG_RUNTIME_DIR=$T/rt XDG_STATE_HOME=$T/st LIASCAPE_PLAYER_BIN=$B LIASCAPE_TRANSITIONS_DIR=$ROOT/transitions
export DOTNET_CLI_TELEMETRY_OPTOUT=1 DOTNET_NOLOGO=1 LIASCAPE_PROFILE_SETTINGS=1
# no real server: anything but loopback is refused and fails the run (scripts/test-no-network.sh)
export LIASCAPE_TEST_NO_NETWORK=1
unset LIASCAPE_PLAYER_SOCKET LD_LIBRARY_PATH WAYLAND_DISPLAY DISPLAY HYPRLAND_INSTANCE_SIGNATURE SWAYSOCK LIASCAPE_UI_DIR LIASCAPE_PORT
SP=""; BP=""
cleanup() {
  rc=$?
  trap - EXIT INT TERM HUP
  [ -n "$BP" ] && { kill "$BP" 2>/dev/null; for _ in $(seq 1 30); do kill -0 "$BP" 2>/dev/null || break; sleep 0.1; done; kill -9 "$BP" 2>/dev/null; }
  "$B" ctl --timeout-ms 1000 quit >/dev/null 2>&1   # clean child exit → the supervisor exits too
  [ -n "$SP" ] && { for _ in $(seq 1 30); do kill -0 "$SP" 2>/dev/null || break; sleep 0.1; done; kill -9 "$SP" 2>/dev/null; }
  lp_tmp_done "$T" liascape-lat- "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
pass=0; fail=0
ok()  { echo "  ok   $*"; pass=$((pass+1)); }
bad() { echo "  FAIL $*"; fail=$((fail+1)); }
ctl() { "$B" ctl --timeout-ms 3000 "$@"; }
dB() { python3 -c "import math; print(60*math.log10($1/100))"; }
near() { python3 -c "import sys; sys.exit(0 if abs(float('$1')-float('$2'))<${3:-0.01} else 1)" 2>/dev/null; }
median() { tr ' ' '\n' | grep -v '^$' | sort -n | awk '{a[NR]=$1} END {print a[int((NR+1)/2)]}'; }

# one short clip, N library items linking to it, an index.json like a real one (~450 B per item, measured)
ffmpeg -nostdin -loglevel error -y -f lavfi -i "testsrc2=size=320x180:rate=30:duration=6" \
  -f lavfi -i "sine=frequency=440:sample_rate=48000:duration=6" -c:v libx264 -pix_fmt yuv420p -c:a aac -shortest "$T/clip.mp4"
python3 - "$LIB" "$T/clip.mp4" "$N" <<'EOF'
import json, os, sys
lib, clip, n = sys.argv[1], sys.argv[2], int(sys.argv[3])
idx = {}
for i in range(n):
    k = f"item{i:03d}"
    os.makedirs(f"{lib}/{k}", exist_ok=True)
    os.symlink(clip, f"{lib}/{k}/{k}.mp4")
    idx[k] = {"title": f"Item {i} with a reasonably long descriptive title", "sourceUrl": f"file:///some/where/{k}.mp4",
              "loudnessI": -20.5, "loudnessTP": -3.1, "loudnessLRA": 5.2, "loudnessThresh": -31.0,
              "tags": ["Anime", "Landscape", "Relaxing"], "description": "x" * 120}
json.dump(idx, open(f"{lib}/index.json", "w"), indent=2)
EOF
echo "library: $N items, index.json $(stat -c %s "$LIB/index.json") bytes"
cat > "$XDG_CONFIG_HOME/liascape/settings.json" <<EOF
{"NoAudio":false,"Volume":100,"Speed":1,"NormalizeAudio":true,"AutoMute":false,
 "GlobalTransitionEnabled":false}
EOF
(cd /tmp && exec "$B" serve --headless --outputs "${LIASCAPE_LAT_OUTPUTS:-640x360@60}" --clock real --ao null > "$T/serve.log" 2>&1) & SP=$!
for _ in $(seq 1 50); do ctl hello >/dev/null 2>&1 && break; sleep 0.1; done
"$DOTNET" "$DLL" serve > "$T/backend.log" 2>&1 & BP=$!
for _ in $(seq 1 150); do [ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] && break; sleep 0.1; done
[ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] || { echo "ABORT: backend didn't start"; tail -5 "$T/backend.log"; exit 1; }
U=http://127.0.0.1:$(cat "$XDG_CONFIG_HOME/liascape/serve.port")
for _ in $(seq 1 50); do curl -sf -m 2 "$U/health" >/dev/null && break; sleep 0.1; done
[ "$(curl -sf -m 5 "$U/player-engine" | jq -r .available)" = true ] || { echo "ABORT: the backend's liascape-player isn't available"; exit 1; }
post_ms() { curl -s -m 10 -o /dev/null -w '%{time_total}' -X POST -H 'Content-Type: application/json' -d "$2" "$U$1" | python3 -c "import sys; print(int(float(sys.stdin.read())*1000))"; }
I0=$LIB/item000/item000.mp4
curl -sf -m 10 -X POST -H 'Content-Type: application/json' -d "{\"path\":\"$I0\"}" "$U/apply" >/dev/null; sleep 2
[ "$(ctl get '{"path":"cur:*.path"}' | jq -r .value)" = "$I0" ] && ok "item000 playing" || bad "nothing playing"
sleep 2   # the startup loudness backfill (every item is measured → a scan only) is long done

echo "== a no-op POST /settings (every debounced slider save)"
BODY=$(curl -sf -m 5 "$U/settings")   # never printed (it would hold a Steam token in a real config)
post_ms /settings "$BODY" >/dev/null    # warm (JIT)
ms=""; for _ in $(seq 1 15); do ms="$ms $(post_ms /settings "$BODY")"; done
med=$(echo "$ms" | median); echo "     ms:$ms"
grep '/settings:' "$T/backend.log" | tail -3 | sed 's/^/     /'
[ "$med" -lt 40 ] && ok "no-op /settings median ${med} ms (< 40)" || bad "no-op /settings median ${med} ms (want < 40)"

echo "== /preview {global:true} (the Settings sliders' live drag)"
ms=""; for i in $(seq 1 15); do ms="$ms $(post_ms /preview "{\"volume\":$((40+i)),\"global\":true}")"; done
med=$(echo "$ms" | median); echo "     ms:$ms"; sleep 0.3
[ "$med" -lt 20 ] && ok "/preview global median ${med} ms (< 20)" || bad "/preview global median ${med} ms (want < 20)"
near "$(ctl get '{"path":"cur:*.gain.user"}' | jq -r .value)" "$(dB 55)" && ok "the last drag value landed ($(dB 55) dB)" || bad "cur gain.user $(ctl get '{"path":"cur:*.gain.user"}' | jq -r .value), want $(dB 55)"
[ "$(curl -sf -m 5 "$U/settings" | jq .volume)" = 100 ] && ok "no persist (volume still 100)" || bad "a preview persisted volume $(curl -sf -m 5 "$U/settings" | jq .volume)"

echo "== Play of the whole library as a playlist (the bar's Play: shuffle, $N items)"
# The press → the player's `transition.scheduled` (B created). Building the program's items must read each index once: a
# read for every field of every item (~4 an item) takes seconds on a real library before the switch is even sent.
PLAY=$(python3 - "$LIB" "$N" <<'EOF'
import json, sys
lib, n = sys.argv[1], int(sys.argv[2])
print(json.dumps({"paths": [f"{lib}/item{i:03d}/item{i:03d}.mp4" for i in range(n)], "settings": {"order": 1}}))
EOF
)
EV_MS='(.t_wall | ((.[0:19] + "Z") | fromdateiso8601) * 1000 + (.[20:23] | tonumber))'
# only the Play's own switch: the 6 s clip's rotation arms align:end ones meanwhile
SCHED='[.events[] | select(.align == "now")]'
nsched() { ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq "$SCHED | length"; }
ms=""; reply=""
for i in $(seq 0 7); do
  n0=$(nsched); t0=$(date +%s%3N)
  r=$(post_ms /playlist/play "$PLAY")
  for _ in $(seq 1 100); do [ "$(nsched)" -gt "$n0" ] && break; sleep 0.05; done
  t1=$(ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq --argjson n "$n0" "[$SCHED | .[\$n:][] | $EV_MS][0] // empty")
  [ -n "$t1" ] || { bad "Play $i sent no switch"; continue; }
  [ "$i" = 0 ] && continue   # warm (JIT)
  ms="$ms $((t1 - t0))"; reply="$reply $r"
  sleep 1.5   # its effect over: the next Play switches from a settled wallpaper
done
med=$(echo "$ms" | median); echo "     press → transition.scheduled ms:$ms (the reply's:$reply)"
[ -n "$med" ] && [ "$med" -lt 150 ] && ok "a $N-item Play reaches the player in ${med} ms (median, < 150)" \
  || bad "a $N-item Play reaches the player in ${med:-?} ms (median, want < 150)"
echo "== a Play while the player isn't running (cold: the backend starts it again, $N items)"
# A single wallpaper showing, the player quit, then the bar's Play: the backend starts the player with its own arguments +
# --restore --switch-follows (the wallpaper it replaces stays unopened), loads the program and switches to the playlist. Timed per mark from the
# press: the new player's `player.started`, the switch's `transition.scheduled` (B created), B's first frame
# (`source.ready`), its effect's `transition.started` (B on screen). Each player's event log starts with it.
ev_at() { ctl logs "{\"kind_prefix\":\"$1\",\"limit\":10000}" 2>/dev/null | jq "[.events[]? | select($2) | $EV_MS][0] // empty" 2>/dev/null; }
csp=""; csch=""; crdy=""; cstr=""
for i in $(seq 0 3); do
  curl -sf -m 10 -X POST -H 'Content-Type: application/json' -d "{\"path\":\"$I0\"}" "$U/apply" >/dev/null; sleep 1.5
  [ -n "${LIASCAPE_LAT_COLD_STOPPED:-}" ] && ctl stop >/dev/null 2>&1 && sleep 0.5
  ctl quit >/dev/null 2>&1
  for _ in $(seq 1 50); do ctl hello >/dev/null 2>&1 || break; sleep 0.1; done
  sleep 0.5
  t0=$(date +%s%3N)
  post_ms /playlist/play "$PLAY" >/dev/null
  tst=""; for _ in $(seq 1 100); do tst=$(ev_at transition.started 'true'); [ -n "$tst" ] && break; sleep 0.05; done
  [ -n "$tst" ] || { bad "cold Play $i: no switch reached the screen within 5 s"; continue; }
  tsp=$(ev_at player.started 'true')
  sched=$(ctl logs '{"kind_prefix":"transition.scheduled","limit":10000}' | jq -c '[.events[] | select(.align == "now")][0] // empty')
  tsch=$(jq "$EV_MS" <<<"$sched"); to=$(jq -r .to <<<"$sched")
  trdy=$(ev_at source.ready ".id == \"$to\"")
  [ "$i" = 0 ] && continue   # warm (JIT, the first spawn)
  csp="$csp $((tsp - t0))"; csch="$csch $((tsch - t0))"; crdy="$crdy $((trdy - t0))"; cstr="$cstr $((tst - t0))"
done
echo "     press → player.started ms:$csp"
echo "     press → transition.scheduled ms:$csch"
echo "     press → B's first frame ms:$crdy"
echo "     press → transition.started ms:$cstr"
med=$(echo "$cstr" | median)
[ -n "$med" ] && [ "$med" -lt 1500 ] && ok "a cold $N-item Play puts B on screen in ${med} ms (median, < 1500)" \
  || bad "a cold $N-item Play puts B on screen in ${med:-?} ms (median, want < 1500)"
echo "== no real network"
rn=$(lp_real_network "$T")
[ -z "$rn" ] && ok "no call to a real server (none refused, no Steam session)" \
  || { bad "real network: $(awk '{n += $1} END {print n}' <<<"$rn") call(s) to real servers:"; echo "$rn"; }
echo "RESULT pass=$pass fail=$fail"
[ $fail = 0 ]
