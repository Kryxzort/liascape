#!/usr/bin/env bash
# Hermetic test of a keybind command handed to a running app (`liascape volume up` → the backend's POST /action:
# src/backend/Web/ActionForward.cs, and scripts/liascape's own `forward` that sends it before any .NET starts).
# A keybind should feel instant, so a press is ONE request and nothing else on the way; and it still never runs twice:
#  - the launcher's press starts no backend process; a fake backend counts what each press sends: exactly one POST, with the token, for the launcher and for the backend's
#    own forward (apply <path> too); next also names the press's compositor (the focused screen);
#  - the backend's answers: a refusal (409, 500, 401) is reported and not run here again, a cut connection the same;
#  - no backend: nothing listening, or a port reused by something that isn't a backend (no X-Liascape-Backend on its
#    answer) → the command runs here, once;
#  - a real `serve`: its answers carry the header, a press moves its volume once, and a held key (16 presses 30 ms
#    apart) loses none.
# Whether a forwarded press ran here is read from settings.json: `volume up` run here saves Volume + 5 itself.
# Temp HOME + every XDG dir; the player is an `exit 1` stub; never another backend or the real settings.
#
# Usage: scripts/test-keybind-forward.sh [--no-build]
#   LIASCAPE_KEEP_TMP=1 keeps the temp folder; a failed run keeps only its logs / screenshots and prints where (last line).
# Needs: dotnet (or DOTNET=…), jq, python3, curl. Last line `RESULT pass=N fail=M`, exit 0 = pass.
set -u
. "$(dirname "${BASH_SOURCE[0]}")/test-lock.sh" # one heavy test run at a time on this machine
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)  # physical path: a symlinked alias makes MSBuild delete its own outputs
. "$ROOT/scripts/test-tmp.sh"   # lp_tmp_done: the temp folder goes on exit; LIASCAPE_KEEP_TMP=1 keeps it
. "$ROOT/scripts/test-no-network.sh"   # lp_no_lookup: a name that resolves inside fails the run
BUILD=1; [ "${1:-}" = "--no-build" ] && BUILD=0
[ -n "${LIASCAPE_NETNS:-}" ] && BUILD=0   # built outside, before the namespace
DOTNET=${DOTNET:-$(command -v dotnet || true)}
[ -n "$DOTNET" ] || { echo "dotnet not found — set DOTNET=/path/to/dotnet"; exit 2; }
for t in jq python3 curl; do command -v $t >/dev/null || { echo "missing: $t"; exit 2; }; done
DLL=$ROOT/src/backend/bin/Debug/net10.0/liascape-backend.dll
if [ $BUILD = 1 ]; then
  "$DOTNET" build "$ROOT/src/backend" -nologo -v q 2>&1 | grep -E " error |Build succeeded" | sort -u
  [ ${PIPESTATUS[0]} = 0 ] || { echo "dotnet build failed"; exit 2; }
fi
[ -f "$DLL" ] || { echo "not built: $DLL (drop --no-build)"; exit 2; }

# Everything from here on runs in its own network namespace (scripts/test-netns.sh, as this user): what the suite starts
# reaches no real network and looks no name up. exec'd in place: this pid keeps the test lock.
if [ -z "${LIASCAPE_NETNS:-}" ]; then
  NSD=$(lp_tmp_make liascape-ns)
  LIASCAPE_NETNS=$NSD exec unshare -rnm bash "$ROOT/scripts/test-netns.sh" --own-uid "$NSD" bash "${BASH_SOURCE[0]}" "$@"
fi
lp_netns_entered
lp_no_lookup "RESULT pass=0 fail=1" || exit 1
T=$(lp_tmp_make liascape-kf)
mkdir -p "$T/backend"; cp -a "$(dirname "$DLL")/." "$T/backend/" || { echo "ABORT: can't copy the backend build"; exit 2; }
DLL=$T/backend/liascape-backend.dll
mkdir -p "$T/home/.config/liascape" "$T/home/.cache" "$T/home/.local/share" "$T/rt" "$T/st" "$T/bin" \
  || { echo "ABORT: can't make the private home and runtime folders"; exit 2; }
export HOME=$T/home XDG_CONFIG_HOME=$T/home/.config XDG_CACHE_HOME=$T/home/.cache XDG_DATA_HOME=$T/home/.local/share
export LIASCAPE_SECRETS=file # Helpers/SecretStore.cs: the Steam secrets never reach the session's keyring from a test
# never the desktop's session bus: a test backend puts no tray icon in the user's bar (Helpers/TrayHelper.cs)
export DBUS_SESSION_BUS_ADDRESS=unix:path=$T/no-bus
# the player: an `exit 1` stub, so no real liascape-player ever starts here
printf '#!/bin/sh\nexit 1\n' > "$T/bin/liascape-player"; chmod +x "$T/bin/liascape-player"
export LIASCAPE_PLAYER_BIN=$T/bin/liascape-player
# the launcher's backend: this build, as the packages' libexec/liascape/liascape-backend would be; every start is noted in $T/started
printf '#!/bin/sh\necho "$*" >> "%s"\nexec "%s" "%s" "$@"\n' "$T/started" "$DOTNET" "$DLL" > "$T/bin/liascape-backend"; chmod +x "$T/bin/liascape-backend"
export LIASCAPE_BACKEND=$T/bin/liascape-backend LIASCAPE_TEST_NO_NETWORK=1
export XDG_RUNTIME_DIR=$T/rt XDG_STATE_HOME=$T/st DOTNET_CLI_TELEMETRY_OPTOUT=1 DOTNET_NOLOGO=1
unset LIASCAPE_PLAYER_SOCKET LD_LIBRARY_PATH WAYLAND_DISPLAY DISPLAY HYPRLAND_INSTANCE_SIGNATURE SWAYSOCK LIASCAPE_UI_DIR LIASCAPE_PORT
CFG=$XDG_CONFIG_HOME/liascape
SJ=$CFG/settings.json
FP=""; BP=""
cleanup() {
  rc=$?
  trap - EXIT INT TERM HUP
  for p in $FP $BP; do kill "$p" 2>/dev/null; done
  for p in $FP $BP; do for _ in $(seq 1 30); do kill -0 "$p" 2>/dev/null || break; sleep 0.1; done; kill -9 "$p" 2>/dev/null; done
  lp_tmp_done "$T" liascape-kf- "$rc"
}
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
pass=0; fail=0
ok()  { echo "  ok   $*"; pass=$((pass+1)); }
bad() { echo "  FAIL $*"; fail=$((fail+1)); }
vol() { jq -r '.Volume' "$SJ" 2>/dev/null; }
reset_settings() { echo '{"Volume":50,"VolumeKeyTarget":"global","AutoMute":false}' > "$SJ"; }

# The fake backend: logs every request it gets (one line: method, path, whether the token came, the body) and answers as
# $T/mode says, read per request — ok (200 + the backend header), 409, 500 (both with it), foreign404 / foreign200 (a server
# that isn't a backend: no header), close (reads the request, closes without an answer).
cat > "$T/fake.py" <<'EOF'
import json, socket, socketserver, sys, threading
d, token = sys.argv[1], sys.argv[2]
class H(socketserver.StreamRequestHandler):
    def handle(self):
        line = self.rfile.readline().decode().strip()
        if not line: return
        hdrs = {}
        while True:
            h = self.rfile.readline().decode().strip()
            if not h: break
            k, _, v = h.partition(":"); hdrs[k.strip().lower()] = v.strip()
        if hdrs.get("transfer-encoding", "").lower() == "chunked":
            body = b""
            while (n := int(self.rfile.readline().strip().split(b";")[0], 16)):
                body += self.rfile.read(n); self.rfile.readline()
            self.rfile.readline()
            body = body.decode()
        else:
            body = self.rfile.read(int(hdrs.get("content-length", "0"))).decode()
        method, path = line.split()[:2]
        with open(f"{d}/requests.log", "a") as f:
            f.write(f"{method} {path} token={'yes' if hdrs.get('x-liascape-token') == token else 'no'} {body}\n")
        mode = open(f"{d}/mode").read().strip()
        if method == "GET" and path == "/health" and mode in ("ok", "409", "500", "400", "close"):
            mode = "ok"   # a backend's /health answers whatever its /action will
        if mode == "close": return
        # an answer that ends inside its headers, and a service that doesn't speak HTTP
        if mode == "cuthead": self.wfile.write(b"HTTP/1.1 200 OK\r\nContent-Type: text/pl"); return
        if mode == "nothttp": self.wfile.write(b"SSH-2.0-OpenSSH_9.9\r\n"); return
        # a backend's headers, then a body whose framing breaks (a chunk size that isn't one): it may have acted
        if mode == "badbody":
            self.wfile.write(b"HTTP/1.1 200 OK\r\nX-Liascape-Backend: 1\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\nzz\r\n"); return
        said = "kept — this one loops" if "toggle-loop-current" in body else ""
        status, said, mine = {"ok": (200, said, True), "409": (409, "nothing to switch to", True), "500": (500, "it threw", True),
                              "400": (400, "unknown action", True), "foreign404": (404, "no such page", False),
                              "foreign200": (200, "fine", False)}[mode]
        # a backend answers as the real one does: the bare text to a client that asks for it (the launcher), else JSON
        plain = mine and "text/plain" in hdrs.get("accept", "")
        text = said if plain else json.dumps({"ok": True, "message": said or None} if status == 200 else {"error": said})
        b = text.encode()
        ctype = "text/plain; charset=utf-8" if plain else "application/json"
        head = f"HTTP/1.1 {status} X\r\nContent-Type: {ctype}\r\nContent-Length: {len(b)}\r\nConnection: close\r\n"
        if mine: head += "X-Liascape-Backend: 1\r\n"
        self.wfile.write(head.encode() + b"\r\n" + b)
class S(socketserver.ThreadingTCPServer):
    allow_reuse_address = True; daemon_threads = True
s = S(("127.0.0.1", 0), H)
open(f"{d}/fake.port", "w").write(str(s.server_address[1]))
s.serve_forever()
EOF
TOKEN=abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQ
printf '%s\n' "$TOKEN" > "$CFG/serve.token"; chmod 600 "$CFG/serve.token"
echo ok > "$T/mode"
python3 "$T/fake.py" "$T" "$TOKEN" > "$T/fake.log" 2>&1 & FP=$!
for _ in $(seq 1 50); do [ -s "$T/fake.port" ] && break; sleep 0.1; done
[ -s "$T/fake.port" ] || { echo "ABORT: the fake backend didn't start"; cat "$T/fake.log"; exit 1; }
FAKE=$(cat "$T/fake.port")

# press WHO MODE WORDS… — one press through WHO (launcher: scripts/liascape, backend: the backend's own forward) against the
# fake answering MODE; sets OUT, ERR, RC, REQS (the requests it got, one per line) and LOCAL (yes when it ran here once,
# no when it didn't, else the volume it left: neither assertion passes on it)
press() {
  local who=$1 mode=$2; shift 2
  reset_settings; : > "$T/requests.log"; : > "$T/started"; echo "$mode" > "$T/mode"; printf '%s\n' "$FAKE" > "$CFG/serve.port"
  if [ "$who" = launcher ]; then "$ROOT/scripts/liascape" "$@" > "$T/out" 2> "$T/err"; RC=$?
  else "$DOTNET" "$DLL" "$@" > "$T/out" 2> "$T/err"; RC=$?; fi
  OUT=$(cat "$T/out"); ERR=$(cat "$T/err"); REQS=$(cat "$T/requests.log")
  case "$(vol)" in 50) LOCAL=no ;; 55) LOCAL=yes ;; *) LOCAL="volume $(vol)" ;; esac
}
n_reqs() { [ -z "$REQS" ] && echo 0 || wc -l <<<"$REQS"; }

for who in launcher backend; do
  echo "== $who: a running backend gets one request a press"
  press $who ok volume up
  # no `screen` and a null one say the same: the backend applies the keybind reach
  if [ "$(n_reqs)" = 1 ] && [ "${REQS/,\"screen\":null/}" = 'POST /action token=yes {"name":"volume-up"}' ]; then ok "$who: volume up → one POST /action with the token"
  else bad "$who: volume up sent $(n_reqs) request(s): $(tr '\n' '|' <<<"$REQS")"; fi
  [ $RC = 0 ] && [ "$LOCAL" = no ] && ok "$who: …exit 0, not run here too" || bad "$who: exit $RC, run here: $LOCAL ($ERR)"
  press $who ok toggle-loop-current
  [ "$(n_reqs)" = 1 ] && grep -q '"name":"toggle-loop-current"' <<<"$REQS" && [ "$OUT" = "liascape toggle-loop-current: kept — this one loops" ] \
    && ok "$who: toggle-loop-current → one request, its answer printed" \
    || bad "$who: toggle-loop-current sent: $(tr '\n' '|' <<<"$REQS"), printed: $OUT"
  # the press's session goes along with a command that acts on one screen (the backend asks its compositor for the focused
  # one), and with no other. Made-up values: nothing here opens a socket
  export HYPRLAND_INSTANCE_SIGNATURE=0a1b_17_9 SWAYSOCK=/run/user/7/sway-ipc.7.8.sock
  press $who ok next
  [ "$(n_reqs)" = 1 ] && [ "$(sed 's/^[^{]*//' <<<"$REQS" | jq -r '.session | "\(.hyprland // .Hyprland) \(.sway // .Sway)"')" = "0a1b_17_9 /run/user/7/sway-ipc.7.8.sock" ] \
    && ok "$who: next carries the press's compositor" || bad "$who: next in a session sent: $(tr '\n' '|' <<<"$REQS")"
  press $who ok volume up
  [ "${REQS/,\"screen\":null/}" = 'POST /action token=yes {"name":"volume-up"}' ] && ok "$who: volume up carries none" || bad "$who: volume up in a session sent: $REQS"
  export HYPRLAND_INSTANCE_SIGNATURE='a"b' SWAYSOCK=
  press $who ok next
  [ "$(n_reqs)" = 1 ] && [ "$(sed 's/^[^{]*//' <<<"$REQS" | jq -r .name)" = next ] && [ $RC = 0 ] \
    && ok "$who: a value with a quote in it still sends valid JSON" || bad "$who: a quoted signature sent: $REQS (exit $RC)"
  unset HYPRLAND_INSTANCE_SIGNATURE SWAYSOCK
  if [ $who = launcher ]; then
    # what a press costs: a .NET start per press takes ~100 ms and lets a held key's presses overtake each other
    for w in toggle-mute toggle-pause stop play toggle-play next previous random "volume up" "volume down" play-playlist stop-playlist; do
      press launcher ok $w
      [ ! -s "$T/started" ] && [ "$(n_reqs)" = 1 ] && [ $RC = 0 ] || bad "launcher: $w started a backend process ($(cat "$T/started")), $(n_reqs) request(s), exit $RC"
    done
    [ ! -s "$T/started" ] && ok "launcher: no press starts a backend process"
  fi

  echo "== $who: the backend's refusals are reported, never run here again"
  press $who 409 volume up
  [ $RC = 1 ] && [ "$LOCAL" = no ] && grep -q "liascape volume up: nothing to switch to" <<<"$ERR" && [ "$(n_reqs)" = 1 ] \
    && ok "$who: 409 → exit 1 with its reason, one request, not run here" || bad "$who: 409 → exit $RC, run here $LOCAL, $(n_reqs) req, err: $ERR"
  press $who 500 volume up
  [ $RC = 1 ] && [ "$LOCAL" = no ] && grep -q "it threw" <<<"$ERR" \
    && ok "$who: 500 → exit 1, not run here (it may have acted)" || bad "$who: 500 → exit $RC, run here $LOCAL, err: $ERR"
  press $who close volume up
  [ $RC = 1 ] && [ "$LOCAL" = no ] && [ "$(n_reqs)" = 1 ] \
    && ok "$who: a connection cut after the request → exit 1, not run here" || bad "$who: cut → exit $RC, run here $LOCAL, $(n_reqs) req, err: $ERR"
  press $who cuthead volume up
  [ $RC = 1 ] && [ "$LOCAL" = no ] && ok "$who: an answer cut inside its headers → exit 1, not run here (who answered is unknown)" \
    || bad "$who: cut headers → exit $RC, run here $LOCAL, err: $ERR"
  press $who badbody volume up
  [ "$LOCAL" = no ] && [ "$(n_reqs)" = 1 ] && ok "$who: a backend's answer whose body breaks → not run here (it may have acted)" \
    || bad "$who: broken body → exit $RC, run here $LOCAL, $(n_reqs) req, err: $ERR"

  echo "== $who: no backend answers → run here, once"
  press $who foreign404 volume up
  [ $RC = 0 ] && [ "$LOCAL" = yes ] && ok "$who: a port reused by another server (404, no backend header) → run here" \
    || bad "$who: foreign 404 → exit $RC, run here $LOCAL ($(vol)), err: $ERR"
  press $who foreign200 volume up
  [ $RC = 0 ] && [ "$LOCAL" = yes ] && ok "$who: …its success is no backend's either → run here" || bad "$who: foreign 200 → exit $RC, run here $LOCAL"
  press $who nothttp volume up
  [ $RC = 0 ] && [ "$LOCAL" = yes ] && ok "$who: a port reused by a service that isn't HTTP → run here" || bad "$who: not HTTP → exit $RC, run here $LOCAL, err: $ERR"
  # nothing listens: a port no one holds (the fake's, its server stopped for a moment, is the simplest one known free)
  reset_settings; : > "$T/requests.log"
  dead=$(python3 -c 'import socket; s=socket.socket(); s.bind(("127.0.0.1",0)); print(s.getsockname()[1])')
  printf '%s\n' "$dead" > "$CFG/serve.port"
  if [ $who = launcher ]; then "$ROOT/scripts/liascape" volume up > "$T/out" 2> "$T/err"; RC=$?; else "$DOTNET" "$DLL" volume up > "$T/out" 2> "$T/err"; RC=$?; fi
  [ $RC = 0 ] && [ "$(vol)" = 55 ] && ok "$who: nothing listening on serve.port → run here" || bad "$who: dead port → exit $RC, volume $(vol), err: $(cat "$T/err")"
  rm -f "$CFG/serve.port"; reset_settings
  if [ $who = launcher ]; then "$ROOT/scripts/liascape" volume up > "$T/out" 2> "$T/err"; RC=$?; else "$DOTNET" "$DLL" volume up > "$T/out" 2> "$T/err"; RC=$?; fi
  [ $RC = 0 ] && [ "$(vol)" = 55 ] && ok "$who: no serve.port → run here" || bad "$who: no port file → exit $RC, volume $(vol), err: $(cat "$T/err")"
done

echo "== launcher: only the keybind actions are sent"
# `kill` stops the wallpaper without asking a running app, and `restore` / `help` are the CLI's own: no request at all
for c in kill restore help; do
  press launcher ok $c
  [ "$(n_reqs)" = 0 ] && ok "$c → no request" || bad "$c sent: $(tr '\n' '|' <<<"$REQS")"
done

echo "== a command with an argument: one request too"
press backend ok apply /some/where/a.mp4
[ "$(n_reqs)" = 1 ] && [ "$REQS" = 'POST /apply token=yes {"path":"/some/where/a.mp4"}' ] && [ $RC = 0 ] \
  && ok "apply <path> → one POST /apply" || bad "apply <path> sent: $(tr '\n' '|' <<<"$REQS"), exit $RC"
press launcher ok apply /some/where/a.mp4
[ "$(n_reqs)" = 1 ] && [ "$REQS" = 'POST /apply token=yes {"path":"/some/where/a.mp4"}' ] && [ $RC = 0 ] \
  && ok "launcher: apply <path> → one POST /apply" || bad "launcher: apply <path> sent: $(tr '\n' '|' <<<"$REQS"), exit $RC"
kill "$FP" 2>/dev/null; wait "$FP" 2>/dev/null; FP=""

echo "== a real backend"
rm -f "$CFG/serve.port" "$CFG/serve.token"; reset_settings
"$DOTNET" "$DLL" serve > "$T/backend.log" 2>&1 & BP=$!
for _ in $(seq 1 150); do [ -s "$CFG/serve.port" ] && break; sleep 0.1; done
[ -s "$CFG/serve.port" ] || { echo "ABORT: backend didn't start"; tail -5 "$T/backend.log"; exit 1; }
U=http://127.0.0.1:$(cat "$CFG/serve.port")
for _ in $(seq 1 50); do curl -sf -m 2 "$U/health" >/dev/null && break; sleep 0.1; done
h=$(curl -s -m 5 -D - -o /dev/null -X POST -H 'Content-Type: application/json' -d '{"name":"volume-up"}' "$U/action" | tr -d '\r')
grep -qi '^X-Liascape-Backend: 1' <<<"$h" && grep -q ' 401' <<<"$h" && ok "a refusal (no token, 401) carries X-Liascape-Backend" \
  || bad "the backend's 401 lacks X-Liascape-Backend: $(head -1 <<<"$h")"
[ "$(vol)" = 50 ] || bad "a refused request changed the volume ($(vol))"
# the launcher's list of actions is the backend's own (its 400 names them all)
theirs=$(curl -s -m 5 -X POST -H "X-Liascape-Token: $(cat "$CFG/serve.token")" -H 'Content-Type: application/json' -d '{"name":"no-such"}' "$U/action" \
  | jq -r .error | sed -n 's/^unknown action (one of: \(.*\))$/\1/p' | tr -d ' ' | tr ',' '\n' | sort)
mine=$(sed -n 's/^KEYBINDS="\(.*\)"$/\1/p' "$ROOT/scripts/liascape" | tr ' ' '\n' | sort)
[ -n "$theirs" ] && [ "$theirs" = "$mine" ] && ok "the launcher's actions are the backend's ($(wc -l <<<"$theirs"))" \
  || bad "the launcher's actions differ from the backend's: $(diff <(echo "$mine") <(echo "$theirs") | tr '\n' ' ')"
"$ROOT/scripts/liascape" volume up > "$T/out" 2> "$T/err"; RC=$?
[ $RC = 0 ] && [ "$(vol)" = 55 ] && ok "launcher: volume up → the backend moved it once (55)" || bad "launcher → backend: exit $RC, volume $(vol), err: $(cat "$T/err")"
"$DOTNET" "$DLL" volume down > "$T/out" 2> "$T/err"; RC=$?
[ $RC = 0 ] && [ "$(vol)" = 50 ] && ok "backend's forward: volume down → moved once (50)" || bad "backend forward: exit $RC, volume $(vol), err: $(cat "$T/err")"
# a held key: the compositor's key repeat starts a press every ~30 ms while the earlier ones still run
echo '{"Volume":0,"VolumeKeyTarget":"global","AutoMute":false}' > "$SJ"
pids=(); for _ in $(seq 1 16); do "$ROOT/scripts/liascape" volume up >> "$T/held.log" 2>&1 & pids+=($!); sleep 0.03; done
codes=0; for p in "${pids[@]}"; do wait "$p" || codes=$((codes+1)); done
[ "$codes" = 0 ] && [ "$(vol)" = 80 ] && ok "a held key: 16 presses 30 ms apart → 80, none lost" \
  || bad "a held key: $codes failed, volume $(vol) (want 80): $(tail -3 "$T/held.log" | tr '\n' ' ')"
rn=$(lp_real_network "$T")
[ -z "$rn" ] && ok "no call to a real server" || { bad "real network:"; echo "$rn"; }
echo "RESULT pass=$pass fail=$fail"
[ $fail = 0 ]
