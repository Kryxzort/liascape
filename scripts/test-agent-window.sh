#!/usr/bin/env bash
# test-agent-window.sh — scripts/agent-window.sh's guards that need no rig: `up` refuses on a nearly full GPU (free video
# memory under LIASCAPE_AGENT_MIN_FREE_VRAM_MIB, read through the player's own probe, here a fake one) before it starts
# anything, and `idle-watch` takes an idle rig down (no CDP client for LIASCAPE_AGENT_IDLE_S) but leaves a used one up.
# Hermetic: its own state dir and ports, no Hyprland session (HYPRLAND_INSTANCE_SIGNATURE / WAYLAND_DISPLAY unset, so a
# passed check stops at "not in the Hyprland session" and nothing starts), the debug player.
#
#   bash scripts/test-agent-window.sh        (LIASCAPE_KEEP_TMP=1 keeps the temp dir)
set -uo pipefail
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"
. "$ROOT/scripts/test-lock.sh"
T=$(mktemp -d /tmp/liascape-aw-XXXXXX)
fails=0
trap 'rc=$?; [ -n "${SRV:-}" ] && kill "$SRV" 2>/dev/null; [ -n "${CLI:-}" ] && kill "$CLI" 2>/dev/null; trap - EXIT; lp_tmp_done "$T" /tmp/liascape-aw- "$rc"' EXIT INT TERM HUP
ok() { echo "  ok   $*"; }
bad() { echo "  FAIL $*"; fails=$((fails + 1)); }

PLAYER=${LIASCAPE_PLAYER_BIN:-$ROOT/src/player/target/debug/liascape-player}
if [ ! -x "$PLAYER" ]; then
  (cd "$ROOT/src/player" && env -u LD_LIBRARY_PATH cargo build --quiet --bin liascape-player) || { echo "player build failed"; exit 1; }
fi
free_port() { python3 -c 'import socket; s = socket.socket(); s.bind(("127.0.0.1", 0)); print(s.getsockname()[1]); s.close()'; }
aw() { # $1 = state dir, rest = the command; the user's ports never used, no session
  local s=$1; shift
  env -u HYPRLAND_INSTANCE_SIGNATURE -u WAYLAND_DISPLAY LIASCAPE_AGENT_DIR="$s" LIASCAPE_AGENT_PLAYER_BIN="$PLAYER" \
    LIASCAPE_AGENT_CDP_PORT="$CP" LIASCAPE_AGENT_VITE_PORT="$(free_port)" LIASCAPE_AGENT_PORT="$(free_port)" \
    LIASCAPE_PLAYER_VRAM_PROBE="$PROBE" bash "$ROOT/scripts/agent-window.sh" "$@"
}
vram() { printf '{"total_mib":8192,"free_mib":%s,"procs":{}}' "$1" >"$T/vram.json"; }
CP=$(free_port)

echo "== up and free video memory"
PROBE=fake:$T/vram.json
vram 1000
out=$(aw "$T/s1" up 2>&1); rc=$?
if [ "$rc" -ne 0 ] && grep -q "only 1000 MiB of video memory free, 2560 needed" <<<"$out"; then ok "1000 MiB free → up refuses, saying why"
else bad "1000 MiB free: rc $rc, said: $out"; fi
[ ! -e "$T/s1/run" ] && ok "…before it started anything (no run dir)" || bad "the refused up left $(ls "$T/s1/run")"
vram 3000
out=$(aw "$T/s1" up 2>&1); rc=$?
if grep -q "video memory" <<<"$out"; then bad "3000 MiB free: the check refused or complained: $out"
elif grep -qE "not in the Hyprland session|missing: " <<<"$out"; then ok "3000 MiB free → past the check (stops at the session check here)"
else bad "3000 MiB free: rc $rc, said: $out"; fi
out=$(LIASCAPE_AGENT_MIN_FREE_VRAM_MIB=4096 aw "$T/s1" up 2>&1)
grep -q "only 3000 MiB of video memory free, 4096 needed" <<<"$out" && ok "LIASCAPE_AGENT_MIN_FREE_VRAM_MIB raises the bar" || bad "bar 4096: $out"
PROBE=none
out=$(aw "$T/s1" up 2>&1)
grep -q "free video memory not measurable here: not checked" <<<"$out" && ! grep -q "only .* MiB" <<<"$out" \
  && ok "no measurement → not checked, said so" || bad "no probe: $out"

echo "== idle-watch"
PROBE=none
# a stand-in CDP port: a listener; "in use" = a client connected to it
python3 -c 'import socket, time
s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1); s.bind(("127.0.0.1", '"$CP"')); s.listen(4)
conns = []
while True:
    c, _ = s.accept(); conns.append(c)' &
SRV=$!
for _ in $(seq 50); do (exec 3<>"/dev/tcp/127.0.0.1/$CP") 2>/dev/null && break; sleep 0.1; done
python3 -c 'import socket, time; c = socket.create_connection(("127.0.0.1", '"$CP"')); time.sleep(600)' &
CLI=$!
mkdir -p "$T/s2/run" "$T/s2/log" && echo "$CP" >"$T/s2/run/cdp.port"
LIASCAPE_AGENT_IDLE_S=2 LIASCAPE_AGENT_IDLE_POLL_S=1 aw "$T/s2" idle-watch >"$T/idle.log" 2>&1 &
W=$!
sleep 4
if kill -0 "$W" 2>/dev/null && [ ! -s "$T/s2/log/idle-down.log" ]; then ok "a CDP client connected → the rig stays up past the idle limit"
else bad "used rig: watcher alive $(kill -0 "$W" 2>/dev/null && echo yes || echo no), said: $(cat "$T/idle.log")"; fi
kill "$CLI" 2>/dev/null; wait "$CLI" 2>/dev/null; CLI=""
for _ in $(seq 80); do kill -0 "$W" 2>/dev/null || break; sleep 0.1; done
if ! kill -0 "$W" 2>/dev/null && grep -q "idle for 2 s (no CDP client on :$CP): taking it down" "$T/idle.log"; then ok "no client for the limit → it takes the rig down, saying why"
else bad "idle rig: watcher alive $(kill -0 "$W" 2>/dev/null && echo yes || echo no), said: $(cat "$T/idle.log")"; fi
for _ in $(seq 50); do [ -s "$T/s2/log/idle-down.log" ] && break; sleep 0.1; done
grep -q "idle-watch runs down" "$T/s2/log/idle-down.log" 2>/dev/null && ok "…through \`down\`" || bad "no down ran: $(cat "$T/s2/log/idle-down.log" 2>/dev/null)"
# short CDP calls between two checks (app/shell/cdp.js marks run/used at each): the rig is in use, never idle
mkdir -p "$T/s4/run" "$T/s4/log" && echo "$CP" >"$T/s4/run/cdp.port"
LIASCAPE_AGENT_IDLE_S=2 LIASCAPE_AGENT_IDLE_POLL_S=1 aw "$T/s4" idle-watch >"$T/idle4.log" 2>&1 &
W4=$!
for _ in $(seq 10); do LIASCAPE_AGENT_DIR="$T/s4" node -e 'require(process.argv[1]).cdpPort([])' "$ROOT/app/shell/cdp.js"; sleep 0.5; done
if kill -0 "$W4" 2>/dev/null && [ ! -s "$T/s4/log/idle-down.log" ]; then ok "short CDP calls between the checks → the rig stays up"
else bad "short calls: watcher alive $(kill -0 "$W4" 2>/dev/null && echo yes || echo no), said: $(cat "$T/idle4.log")"; fi
kill "$W4" 2>/dev/null; wait "$W4" 2>/dev/null
mkdir -p "$T/s3/run" "$T/s3/log" && : >"$T/s3/run/cdp.port"
LIASCAPE_AGENT_IDLE_S=1 LIASCAPE_AGENT_IDLE_POLL_S=1 timeout 5 bash -c "$(declare -f aw free_port); CP=$CP PROBE=$PROBE PLAYER=$PLAYER ROOT=$ROOT; aw '$T/s3' idle-watch" >"$T/idle3.log" 2>&1
[ $? -eq 0 ] && [ ! -s "$T/s3/log/idle-down.log" ] && ok "a rig already down → the watcher ends, nothing to take down" || bad "watcher on a down rig: $(cat "$T/idle3.log")"

echo "== the idle limit off"
# LIASCAPE_AGENT_IDLE_S=0: a watcher started anyway ends at once (`up`'s own guard needs a real session to reach, so it is not run here) without taking the rig down
mkdir -p "$T/s5/run" "$T/s5/log" && echo "$CP" >"$T/s5/run/cdp.port"
kill "$CLI" 2>/dev/null; CLI=""
LIASCAPE_AGENT_IDLE_S=0 LIASCAPE_AGENT_IDLE_POLL_S=1 timeout 6 bash -c "$(declare -f aw free_port); CP=$CP PROBE=$PROBE PLAYER=$PLAYER ROOT=$ROOT; aw '$T/s5' idle-watch" >"$T/idle5.log" 2>&1
rc=$?
if [ "$rc" -eq 0 ] && [ ! -s "$T/s5/log/idle-down.log" ] && [ -s "$T/s5/run/cdp.port" ]; then ok "IDLE_S=0 → the watcher ends at once, the rig is not taken down"
else bad "IDLE_S=0 watcher: rc $rc, down log: $(cat "$T/s5/log/idle-down.log" 2>/dev/null), said: $(cat "$T/idle5.log")"; fi

echo
if [ "$fails" -eq 0 ]; then echo "AGENT-WINDOW ok"; else echo "AGENT-WINDOW FAILED ($fails)"; exit 1; fi
