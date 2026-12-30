#!/usr/bin/env bash
# Hermetic test of the tray icon (src/tray/, liascape-tray; the backend's side in src/backend/Helpers/TrayHelper.cs):
#  core:    `cargo test` of src/tray on a private session bus with a stub watcher, portal and backend
#           (src/tray/tests/tray.rs): it registers an SNI item (pixmaps only, no icon name; not ItemIsMenu), the menu holds
#           the entries, each entry calls its backend route, an event re-reads the menu (a download's progress doesn't), it
#           sleeps while nothing changes (no context switch in 4 s), Lavender on a light preference, the CLI with no
#           backend, the player's own events (a stub on its socket: a wallpaper change, a pause or resume by the user; a cover-hold reads nothing) moving that menu with no AboutToShow and no click (asleep
#           connected to it and with it gone, found again when it restarts), a reconnect when serve.port is
#           written again, one tray per user, the setting off and Quit end it.
#  backend: a real `serve` on its own private bus: it starts the tray (the setting on by default), POST /settings off
#           stops it within 3 s and on starts it again, the tray outlives the backend's stop and reconnects to the next
#           one (never a second tray), a serve started with the setting off stops a tray left running; GET /tray needs the
#           token.
#  mute:    POST /mute reaches the tray's Mute (the mute-changed event); the user's mute holds over a backend restart.
#  volume:  /settings' volume and a saved playlist reach the menu (the tray-changed event).
#  recent:  /apply notes the wallpaper in recent.json, newest first, no repeats; GET /tray lists them.
# Runs in its own network namespace (`unshare -rnm` + `scripts/test-netns.sh`), a temp HOME + XDG dirs, its own
# dbus-daemon (no service activation) and a backend whose player is an `exit 1` stub. Never the desktop's bus or bar.
#
# Usage: scripts/test-tray.sh [--no-build]   LIASCAPE_BACKEND_DLL=<dll>: another backend build (a RED run).
#   LIASCAPE_KEEP_TMP=1 keeps the temp folder; a failed run keeps only its logs and prints where (last line).
# Needs (the dev shell has them): cargo, dotnet (or DOTNET=…), dbus-daemon, busctl, unshare + ip, curl, jq.
# Last line `RESULT pass=N fail=M`, exit 0 = pass.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"
if [ -z "${LIASCAPE_TRAY_T:-}" ]; then
  . "$ROOT/scripts/test-lock.sh"
  BUILD=1; [ "${1:-}" = "--no-build" ] && BUILD=0
  DOTNET=${DOTNET:-$(command -v dotnet || true)}
  [ -n "$DOTNET" ] || { echo "dotnet not found — set DOTNET=/path/to/dotnet"; exit 2; }
  for t in cargo dbus-daemon busctl unshare ip curl jq timeout; do command -v $t >/dev/null || { echo "missing: $t"; exit 2; }; done
  DLL=${LIASCAPE_BACKEND_DLL:-$ROOT/src/backend/bin/Debug/net10.0/liascape-backend.dll}
  TB=$ROOT/src/tray/target/debug/liascape-tray
  if [ $BUILD = 1 ]; then
    cargo build --quiet --manifest-path "$ROOT/src/tray/Cargo.toml" --all-targets || { echo "cargo build failed"; exit 2; }
    if [ -z "${LIASCAPE_BACKEND_DLL:-}" ]; then
      "$DOTNET" build "$ROOT/src/backend" -nologo -v q 2>&1 | grep -E " error |Build succeeded" | sort -u
      [ ${PIPESTATUS[0]} = 0 ] || { echo "dotnet build failed"; exit 2; }
    fi
  fi
  [ -f "$DLL" ] || { echo "not built: $DLL (drop --no-build)"; exit 2; }
  [ -x "$TB" ] || { echo "not built: $TB (drop --no-build)"; exit 2; }
  T=$(lp_tmp_make liascape-tray)
  mkdir -p "$T/backend" "$T/bin"; cp -a "$(dirname "$DLL")/." "$T/backend/" || { echo "ABORT: can't copy the backend build"; exit 2; }
  # a copy: a rebuild mid-run must not change the tray under test
  cp "$TB" "$T/bin/liascape-tray" || { echo "ABORT: can't copy the tray"; exit 2; }
  cleanup() { rc=$?; trap - EXIT INT TERM HUP; lp_tmp_done "$T" liascape-tray- "$rc"; }
  trap cleanup EXIT
  trap 'exit 130' INT TERM HUP
  export DOTNET LIASCAPE_TRAY_T=$T
  timeout -k 10 400 unshare -rnm bash "$ROOT/scripts/test-netns.sh" "$T" bash "${BASH_SOURCE[0]}"
  exit $?
fi

T=$LIASCAPE_TRAY_T
DLL=$T/backend/liascape-backend.dll
TRAY=$T/bin/liascape-tray
DOTNET=$(readlink -f "$DOTNET")
PASS=0; FAIL=0
ok() { echo "PASS  $1"; PASS=$((PASS + 1)); }
bad() { echo "FAIL  $1"; FAIL=$((FAIL + 1)); }
check() { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1 — got $2, want $3"; fi; }

echo "== core (src/tray/tests/tray.rs, its own private bus)"
if (cd "$ROOT/src/tray" && cargo test --offline --quiet -- --nocapture 2>&1) > "$T/core.log"; then
  ok "core: the tray on a private bus ($(grep -m1 '^idle' "$T/core.log"))"
else
  bad "core: cargo test failed"; grep -E "panicked|left|right|FAIL|error" "$T/core.log" | head -20
fi

H=$T/home; C=$H/.config
mkdir -p "$C/liascape" "$H/.cache" "$H/.local/share" "$H/rt" "$H/st" "$T/bus" "$T/lib"
printf '#!/bin/sh\nexit 1\n' > "$T/player"; chmod +x "$T/player"
cat > "$T/bus.conf" <<EOF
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
EOF
dbus-daemon --config-file="$T/bus.conf" --nofork --print-address=1 > "$T/bus.addr" 2> "$T/bus.log" & DP=$!
for _ in $(seq 1 50); do [ -s "$T/bus.addr" ] && break; sleep 0.1; done
ADDR=$(head -1 "$T/bus.addr")
case "$ADDR" in unix:*) ;; *) echo "ABORT: no private bus ($(cat "$T/bus.log"))"; kill $DP; exit 1 ;; esac

BP=""; XP=""
stopbe() { [ -n "$BP" ] && { kill "$BP" 2>/dev/null; for _ in $(seq 1 50); do kill -0 "$BP" 2>/dev/null || break; sleep 0.1; done; kill -9 "$BP" 2>/dev/null; }; BP=""; }
traypid() { local p; p=$(tr -dc 0-9 < "$C/liascape/tray.lock" 2>/dev/null); [ -n "$p" ] && [ -e "/proc/$p/exe" ] && case "$(readlink "/proc/$p/exe")" in *liascape-tray) echo "$p" ;; esac; }
endall() {
  stopbe
  local p; p=$(traypid); [ -n "$p" ] && kill "$p" 2>/dev/null
  [ -n "$XP" ] && kill "$XP" 2>/dev/null
  kill "$DP" 2>/dev/null
}
trap endall EXIT
trap 'exit 130' INT TERM HUP

ENV=(HOME="$H" XDG_CONFIG_HOME="$C" XDG_CACHE_HOME="$H/.cache" XDG_DATA_HOME="$H/.local/share" XDG_RUNTIME_DIR="$H/rt"
  XDG_STATE_HOME="$H/st" PATH="$PATH" LIASCAPE_SECRETS=file LIASCAPE_PLAYER_BIN="$T/player" LIASCAPE_TRAY_BIN="$TRAY"
  DOTNET_CLI_TELEMETRY_OPTOUT=1 DOTNET_NOLOGO=1 DBUS_SESSION_BUS_ADDRESS="$ADDR")
LOG=$T/backend.log
TLOG=$H/.cache/liascape/liascape-tray.log
startbe() { runbe; beup; }
runbe() { rm -f "$C/liascape/serve.port"; env -i "${ENV[@]}" "$DOTNET" "$DLL" serve >> "$LOG" 2>&1 9>&- & BP=$!; }
beup() {
  for _ in $(seq 1 300); do [ -s "$C/liascape/serve.port" ] && break; kill -0 $BP 2>/dev/null || break; sleep 0.1; done
  [ -s "$C/liascape/serve.port" ] || { bad "backend didn't start"; tail -15 "$LOG"; exit 1; }
  U=http://127.0.0.1:$(cat "$C/liascape/serve.port"); TOKEN=$(cat "$C/liascape/serve.token")
  for _ in $(seq 1 50); do curl -sf -m 2 "$U/health" >/dev/null && break; sleep 0.1; done
}
api() { curl -s -m 10 -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' "$@"; }
setting() { api -o /dev/null -w '%{http_code}' -X POST "$U/settings" -d "{\"showTrayIcon\":$1}"; }
# the SNI items on the private bus
items() { busctl --address="$ADDR" --json=short call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ListNames 2>/dev/null \
  | jq -r '.data[0][] | select(startswith("org.kde.StatusNotifierItem-"))'; }
nitems() { items | grep -c . ; }
# wait_until <secs> <command…>: true once the command is
wait_until() { local n=$(( $1 * 10 )); shift; for _ in $(seq 1 $n); do "$@" && return 0; sleep 0.1; done; return 1; }
has_tray() { [ -n "$(traypid)" ] && [ "$(nitems)" = 1 ]; }
no_tray() { [ -z "$(traypid)" ] && [ "$(nitems)" = 0 ]; }
connected() { [ "$(grep -c 'connected to the backend' "$TLOG" 2>/dev/null)" -ge "$1" ]; }
# the toggle-state of the menu entry labelled $1 (1 ticked, 0 not)
toggle() { busctl --address="$ADDR" --json=short -- call "$(items | head -1)" /MenuBar com.canonical.dbusmenu GetLayout iias 0 -1 0 2>/dev/null \
  | jq -r --arg l "$1" '[.. | objects | select(.label?.data == $l) | .["toggle-state"].data][0] // "none"'; }

echo "== backend: serve starts the tray, the setting stops and starts it"
startbe
if wait_until 10 has_tray; then ok "start: serve started the tray (setting on by default), one SNI item on the bus"; else bad "start: no tray ($(grep 'tray:' "$LOG" | tail -2))"; fi
P1=$(traypid)
if wait_until 5 connected 1; then ok "start: the tray connected to the backend's /events"; else bad "start: the tray never connected ($(tail -3 "$TLOG" 2>/dev/null))"; fi
check "GET /tray without the token → 401" "$(curl -s -o /dev/null -w '%{http_code}' -m 5 "$U/tray")" "401"
check "GET /tray: showTrayIcon on, nothing playing" "$(api "$U/tray" | jq -c '[.showTrayIcon, .playing, .playlist.active]')" "[true,null,false]"
check "setting off → 200" "$(setting false)" "200"
if [ -z "$P1" ]; then bad "off: no tray to stop — proved nothing"; elif wait_until 3 no_tray; then ok "off: the tray is gone within 3 s, its item off the bus"; else bad "off: the tray still runs (pid $(traypid), items $(nitems))"; fi
check "off: settings.json keeps it" "$(jq -r '.ShowTrayIcon' "$C/liascape/settings.json")" "false"
check "setting on → 200" "$(setting true)" "200"
if wait_until 10 has_tray; then ok "on: the tray is back"; else bad "on: no tray after turning it on"; fi
P1=$(traypid)

echo "== backend: the tray outlives the backend and reconnects"
KEYS=$(api "$U/tray" | jq -c keys)
stopbe
sleep 0.5
CS=$(env -i "${ENV[@]}" timeout 30 "$DOTNET" "$DLL" tray-state 2>"$T/tray-state.log" | tail -1)
check "stop: liascape tray-state answers GET /tray's shape" "$(printf '%s' "$CS" | jq -c 'keys' 2>/dev/null)" "${KEYS:-an answer}"
check "stop: the tray outlived the backend (same pid)" "$(traypid)" "${P1:-a tray}"
check "stop: its item stays on the bus" "$(nitems)" "1"
startbe
if wait_until 5 connected 3; then ok "restart: the tray reconnected to the new backend"; else bad "restart: no reconnect ($(tail -3 "$TLOG" 2>/dev/null))"; fi
check "restart: the same tray, never a second one" "$(traypid) $(nitems)" "$P1 1"
grep -q "tray: running (pid $P1)" "$LOG" && ok "restart: serve found the running tray" || bad "restart: serve didn't see the running tray ($(grep 'tray:' "$LOG" | tail -1))"

echo "== mute: POST /mute reaches the tray's Mute"
check "mute: the menu's Mute unticked at first" "$(toggle Mute)" "0"
api -o /dev/null -X POST "$U/mute" -d '{"value":true,"user":true}'
menu_muted() { [ "$(toggle Mute)" = 1 ]; }
if wait_until 3 menu_muted; then
  ok "mute: ticked after POST /mute (the mute-changed event)"
else bad "mute: the tray's Mute didn't follow ($(toggle Mute))"; fi
# the app closed and opened again (a reboot): its own copy of the mute is what every wallpaper it plays next gets
stopbe
CM=$(env -i "${ENV[@]}" timeout 30 "$DOTNET" "$DLL" tray-state 2>>"$T/tray-state.log" | tail -1 | jq -c .muted)
startbe
check "mute: the user's mute holds with the app closed, and once it runs again" "$CM $(api "$U/tray" | jq -c .muted)" "true true"
wait_until 5 menu_muted && sleep 0.5 && menu_muted && ok "mute: …the tray's Mute still ticked" || bad "mute: …the tray's Mute is $(toggle Mute)"
api -o /dev/null -X POST "$U/action" -d '{"name":"toggle-mute"}'
check "mute: …and one toggle-mute lifts it" "$(api "$U/tray" | jq -c .muted)" "false"
# a toggle while the backend still starts runs in a process of its own (no port yet): the start is held where it reads what an
# import left behind, on a FIFO that ends only once the toggle is done
stopbe
IM=$H/.local/share/liascape/imports; mkdir -p "$IM"; mkfifo "$IM/hold"; exec 9<>"$IM/hold"
runbe
at_hold() { readlink "/proc/$BP/fd/"* 2>/dev/null | grep -qxF "$IM/hold"; }
wait_until 20 at_hold || bad "mute: the starting backend never read the held import: this proved nothing"
[ -s "$C/liascape/serve.port" ] && bad "mute: the held backend has its port already: this proved nothing"
env -i "${ENV[@]}" timeout 30 "$DOTNET" "$DLL" toggle-mute >>"$T/tray-state.log" 2>&1 9>&-
exec 9>&-; beup
check "mute: a toggle while the backend starts is the one it goes on with" "$([ -e "$C/liascape/user_mute.state" ] && echo saved) $(api "$U/tray" | jq -c .muted)" "saved true"
api -o /dev/null -X POST "$U/mute" -d '{"value":false,"user":true}'

echo "== volume: the tray's Volume and Playlists follow /settings and a saved playlist (tray-changed)"
# whether the menu holds an entry labelled $1
labelled() { busctl --address="$ADDR" --json=short -- call "$(items | head -1)" /MenuBar com.canonical.dbusmenu GetLayout iias 0 -1 0 2>/dev/null \
  | jq -e --arg l "$1" '[.. | objects | select(.label?.data == $l)] | length > 0' >/dev/null; }
api -o /dev/null -X POST "$U/settings" -d '{"volume":42}'
if wait_until 3 labelled "42 %"; then ok "volume: the menu shows 42 % after /settings"; else bad "volume: the menu's Volume didn't follow /settings"; fi
api -o /dev/null -X POST "$U/playlist/save" -d '{"name":"Evening","playlist":{"videoPaths":[]}}'
if wait_until 3 labelled "Evening"; then ok "volume: a saved playlist shows under Playlists"; else bad "volume: Playlists didn't list the saved playlist"; fi

echo "== play-named: a playlist that can't play changes nothing"
BAR=$(api "$U/playlist/state")
check "play-named: an empty playlist → 409" "$(api -o /dev/null -w '%{http_code}' -X POST "$U/playlist/play-named" -d '{"name":"Evening"}')" "409"
check "play-named: …and the playlist bar is as it was" "$(api "$U/playlist/state")" "$BAR"
# refused only once it would be in the bar (a timed playlist with no interval): the bar and a running rotation keep theirs
api -o /dev/null -X POST "$U/playlist/save" -d "{\"name\":\"Timed\",\"playlist\":{\"videoPaths\":[\"$T/lib/a.mp4\",\"$T/lib/b.mp4\"],\"settings\":{\"overrideGlobalSettings\":true,\"switchWhenVideoEnds\":false,\"intervalSeconds\":0}}}"
check "play-named: a timed playlist with no interval → 409" "$(api -o /dev/null -w '%{http_code}' -X POST "$U/playlist/play-named" -d '{"name":"Timed"}')" "409"
check "play-named: …and the playlist bar is as it was" "$(api "$U/playlist/state")" "$BAR"

echo "== recent: /apply notes what played"
: > "$T/lib/forest.mp4"; : > "$T/lib/ocean.mp4"
for p in forest ocean forest; do api -o /dev/null -X POST "$U/apply" -d "{\"path\":\"$T/lib/$p.mp4\"}"; done
R=$H/.local/share/liascape/recent.json
check "recent: newest first, no repeats" "$(jq -c '.paths' "$R" 2>/dev/null)" "[\"$T/lib/forest.mp4\",\"$T/lib/ocean.mp4\"]"
check "recent: GET /tray lists them (titles from the file names)" "$(api "$U/tray" | jq -c '[.recent[].title]')" '["forest","ocean"]'

echo "== backend: a serve started with the setting off stops a tray left running"
setting false >/dev/null
wait_until 3 no_tray || bad "off again: the tray still runs"
stopbe
env -i "${ENV[@]}" "$TRAY" > "$T/manual-tray.log" 2>&1 & XP=$!
wait_until 5 has_tray || bad "a tray started by hand didn't come up"
startbe
if wait_until 5 no_tray; then ok "start with the setting off: the running tray is stopped"; else bad "start with the setting off: the tray still runs"; fi
XP=""
stopbe

echo "== backend: an AppImage's tray opens and runs the image, not its mount"
printf '#!/bin/sh\n' > "$T/Lia scape.AppImage"; chmod +x "$T/Lia scape.AppImage"
ENV+=(APPIMAGE="$T/Lia scape.AppImage" LIASCAPE_LAUNCHER=/tmp/.mount_x/usr/bin/liascape)
startbe
setting true >/dev/null
wait_until 10 has_tray || bad "appimage: no tray"
check "appimage: the tray's launcher and CLI are the image" "$(tr '\0' '|' < "/proc/$(traypid)/cmdline" | cut -d'|' -f2-)" "--launcher|$T/Lia scape.AppImage|--cli|$T/Lia scape.AppImage|"
stopbe

echo "RESULT pass=$PASS fail=$FAIL"
[ "$FAIL" = 0 ]
