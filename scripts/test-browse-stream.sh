#!/usr/bin/env bash
# Hermetic test of Browse's merged page read, POST /browse/many (src/backend/Web/BrowseOps.cs), the one request that carries
# every ticked source's page as NDJSON lines (app/ui/src/store/browseMerge.ts):
#  stream: a fast source's line comes while a slow one (its fixture's delayMs) is still on its way, a failing one's line
#          carries its error, every asked source answers exactly one line, and one page of the merge asks each source
#          once (LIASCAPE_WEB_SOURCES_ASKS counts the asks)
#  refuse: a source named twice, an unknown source, no asks, an empty ask → 400 with nothing asked; no token → 401
#  steam:  Steam's cooldown (SteamGate, read back from steam-cooldown.json) holds through it: the Workshop's line is
#          {status: 429, cooldownMs} and nothing reaches the community server (a stand-in that logs every request),
#          while the other source's page still comes
#  left:   a request that leaves (its connection closed) stops its sources: the Workshop pages it still had queued at
#          SteamGate are never sent, a request that stays gets its page, nothing is logged as a failure, and a 429 that
#          answers a page already on its way still starts the cooldown
#  sort:   /browse and /browse/many hand a source the same ask (a sort a source doesn't read changes nothing)
# Runs in its own network namespace (`unshare -rnm` + `scripts/test-netns.sh`), a temp HOME + XDG dirs and a private backend whose player is an
# `exit 1` stub (nothing plays). The web sources answer from LIASCAPE_WEB_SOURCES_FIXTURE, never a site.
# Never touches ~/.cache/liascape, ~/.config/liascape or the real library; everything it started is stopped on exit.
#
# Usage: scripts/test-browse-stream.sh [--no-build]   LIASCAPE_BACKEND_DLL=<dll>: another backend build (a RED run).
#   LIASCAPE_KEEP_TMP=1 keeps the temp folder; a failed run keeps only its logs and prints where (last line).
# Needs: dotnet (or DOTNET=…), unshare + ip (iproute2), curl, jq, python3.
# Last line `RESULT pass=N fail=M`, exit 0 = pass.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"   # lp_tmp_done: the temp folder goes on exit; LIASCAPE_KEEP_TMP=1 keeps it
if [ -z "${LIASCAPE_BSTREAM_T:-}" ]; then
  . "$ROOT/scripts/test-lock.sh" # one heavy test run at a time on this machine
  BUILD=1; [ "${1:-}" = "--no-build" ] && BUILD=0
  DOTNET=${DOTNET:-$(command -v dotnet || true)}
  [ -n "$DOTNET" ] || { echo "dotnet not found — set DOTNET=/path/to/dotnet"; exit 2; }
  for t in unshare ip curl jq timeout python3; do command -v $t >/dev/null || { echo "missing: $t"; exit 2; }; done
  DLL=${LIASCAPE_BACKEND_DLL:-$ROOT/src/backend/bin/Debug/net10.0/liascape-backend.dll}
  if [ $BUILD = 1 ] && [ -z "${LIASCAPE_BACKEND_DLL:-}" ]; then
    "$DOTNET" build "$ROOT/src/backend" -nologo -v q 2>&1 | grep -E " error |Build succeeded" | sort -u
    [ ${PIPESTATUS[0]} = 0 ] || { echo "dotnet build failed"; exit 2; }
  fi
  [ -f "$DLL" ] || { echo "not built: $DLL (drop --no-build)"; exit 2; }
  T=$(lp_tmp_make liascape-bstream)
  mkdir -p "$T/backend"; cp -a "$(dirname "$DLL")/." "$T/backend/" || { echo "ABORT: can't copy the backend build"; exit 2; }
  cleanup() { rc=$?; trap - EXIT INT TERM HUP; lp_tmp_done "$T" liascape-bstream- "$rc"; }
  trap cleanup EXIT
  trap 'exit 130' INT TERM HUP
  export DOTNET LIASCAPE_BSTREAM_T=$T
  timeout -k 10 240 unshare -rnm bash "$ROOT/scripts/test-netns.sh" "$T" bash "${BASH_SOURCE[0]}"
  exit $?
fi

T=$LIASCAPE_BSTREAM_T
DLL=$T/backend/liascape-backend.dll
BP=""; FP=""
stopbe() { [ -n "$BP" ] && { kill "$BP" 2>/dev/null; for _ in $(seq 1 30); do kill -0 "$BP" 2>/dev/null || break; sleep 0.1; done; kill -9 "$BP" 2>/dev/null; }; BP=""; }
stopall() { stopbe; [ -n "$FP" ] && { kill "$FP" 2>/dev/null; wait "$FP" 2>/dev/null; }; FP=""; }
trap 'stopall' EXIT
trap 'exit 130' INT TERM HUP
unset LD_LIBRARY_PATH WAYLAND_DISPLAY DISPLAY HYPRLAND_INSTANCE_SIGNATURE SWAYSOCK LIASCAPE_UI_DIR LIASCAPE_PORT LIASCAPE_PLAYER_SOCKET
H=$T/home
mkdir -p "$H/.config/liascape" "$H/.cache" "$H/xdg-cache/liascape" "$H/.local/share" "$H/rt" "$H/st"
export HOME=$H XDG_CONFIG_HOME=$H/.config XDG_CACHE_HOME=$H/xdg-cache XDG_DATA_HOME=$H/.local/share XDG_RUNTIME_DIR=$H/rt XDG_STATE_HOME=$H/st
export DBUS_SESSION_BUS_ADDRESS=unix:path=$T/no-bus LIASCAPE_SECRETS=file DOTNET_CLI_TELEMETRY_OPTOUT=1 DOTNET_NOLOGO=1
export LIASCAPE_TEST_NO_NETWORK=1
mkdir -p "$T/bin"; printf '#!/bin/sh\nexit 1\n' > "$T/bin/liascape-player"; chmod +x "$T/bin/liascape-player"
export LIASCAPE_PLAYER_BIN=$T/bin/liascape-player
PASS=0; FAIL=0
ok() { echo "PASS  $1"; PASS=$((PASS + 1)); }
bad() { echo "FAIL  $1"; FAIL=$((FAIL + 1)); }
check() { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1 — got $2, want $3"; fi; }

# the sources by their index in BrowseSources.All
MB=0; MW=1; DH=2; WS=4; WH=5
card() { printf '{"title":"%s","thumbnailUrl":"","pageUrl":"https://%s/%s/"}' "$2" "$1" "$3"; }
export LIASCAPE_WEB_SOURCES_FIXTURE=$T/web-sources.json LIASCAPE_WEB_SOURCES_ASKS=$T/asks.txt
cat > "$LIASCAPE_WEB_SOURCES_FIXTURE" <<EOF
{"MotionBgs": [$(card www.motionbgs.com "Rain Fox" rain-fox), $(card www.motionbgs.com "Neon City" neon-city)],
 "Moewalls": {"delayMs": 1500, "items": [$(card moewalls.com "Slow Sun" a/slow-sun), $(card moewalls.com "Slow Moon" a/slow-moon)]},
 "Desktophut": {"error": "the site is down"},
 "Wallhaven": [$(card wallhaven.cc "Wallhaven abc123" w/abc123)]}
EOF
: > "$LIASCAPE_WEB_SOURCES_ASKS"
cat > "$XDG_CONFIG_HOME/liascape/settings.json" <<EOF
{"AutoAddWeWallpapersToLibrary":false,"NoAudio":true}
EOF
# Steam's community site: a stand-in that logs every request it gets (none may come during the cooldown)
FAKE_LOG=$T/community.log; : > "$FAKE_LOG"
python3 -I -c '
import http.server, os, sys, time
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        open(sys.argv[1], "a").write(self.path + "\n")
        while os.path.exists(sys.argv[3] + "/hold"): time.sleep(0.02)
        try: self.send_response(429 if os.path.exists(sys.argv[3] + "/busy") else 200); self.end_headers(); self.wfile.write(b"<html></html>")
        except OSError: pass
    def log_message(self, *a): pass
s = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H); open(sys.argv[2], "w").write(str(s.server_port)); s.serve_forever()
' "$FAKE_LOG" "$T/community.port" "$T" & FP=$!
for _ in $(seq 1 50); do [ -s "$T/community.port" ] && break; sleep 0.1; done
export LIASCAPE_STEAM_COMMUNITY=http://127.0.0.1:$(cat "$T/community.port") LIASCAPE_WORKSHOP_FALLBACK=1
# a cooldown Steam started before this backend ran (SteamGate reads it back at its first request)
printf '{"Until":"%s","Strikes":1}' "$(date -u -d '+10 min' +%Y-%m-%dT%H:%M:%S+00:00)" > "$XDG_CACHE_HOME/liascape/steam-cooldown.json"

startbe() { # a private backend writing to $1
LOG=$1
rm -f "$XDG_CONFIG_HOME/liascape/serve.port"
(cd /tmp && exec "$DOTNET" "$DLL" serve > "$LOG" 2>&1) & BP=$!
for _ in $(seq 1 300); do [ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] && break; kill -0 $BP 2>/dev/null || break; sleep 0.1; done
[ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] || { bad "backend didn't start"; tail -15 "$LOG"; exit 1; }
PORT=$(cat "$XDG_CONFIG_HOME/liascape/serve.port"); U=http://127.0.0.1:$PORT
TOKEN=$(cat "$XDG_CONFIG_HOME/liascape/serve.token")
for _ in $(seq 1 50); do curl -sf -m 2 -H "X-Liascape-Token: $TOKEN" "$U/health" >/dev/null && break; sleep 0.1; done
}
startbe "$T/backend.log"
api() { curl -s -m 20 -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' "$@"; }
# the stream's lines, each with the milliseconds since the request went out
stream() {
  local t0; t0=$(date +%s%3N)
  api -N -X POST "$U/browse/many" -d "$1" | while IFS= read -r l; do printf '%s %s\n' "$(( $(date +%s%3N) - t0 ))" "$l"; done
}
asks() { sort "$LIASCAPE_WEB_SOURCES_ASKS" | tr '\n' '|'; }

echo "== stream: each source's line as it lands"
stream "{\"asks\":[{\"source\":$MB,\"page\":1},{\"source\":$MW,\"page\":1},{\"source\":$DH,\"page\":1},{\"source\":$WH,\"page\":1}]}" > "$T/s1.txt"
cat "$T/s1.txt" >> "$T/stream.log"
line() { grep -E "^[0-9]+ \{\"source\":$1," "$T/s1.txt" | head -1; }
at() { line "$1" | cut -d' ' -f1; }
js() { line "$1" | cut -d' ' -f2-; }
check "four lines, one per asked source" "$(cut -d' ' -f2- "$T/s1.txt" | jq -sc '[.[].source] | sort')" "[$MB,$MW,$DH,$WH]"
check "MotionBgs: its page" "$(js $MB | jq -c '[.page, [.items[].title]]')" '[1,["Rain Fox","Neon City"]]'
check "Wallhaven: its page" "$(js $WH | jq -c '[.items[].title]')" '["Wallhaven abc123"]'
check "Moewalls (slow): its page, when it comes" "$(js $MW | jq -c '[.items[].title]')" '["Slow Sun","Slow Moon"]'
check "Desktophut (failing): its error, no items" "$(js $DH | jq -c '[.error, .items]')" '["the site is down",null]'
fast=$(at $MB); slow=$(at $MW)
if [ -n "$fast" ] && [ -n "$slow" ] && [ "$fast" -lt 1000 ] && [ "$slow" -ge 1400 ]; then ok "a fast source's line comes before the slow one's (${fast} ms, ${slow} ms)"
else bad "a fast source's line comes before the slow one's — MotionBgs ${fast:-none} ms, Moewalls ${slow:-none} ms"; fi
check "one page of the merge asks each source once" "$(asks)" "Desktophut 1 |Moewalls 1 |MotionBgs 1 |Wallhaven 1 |"

echo "== stream: the next page, with a search"
: > "$LIASCAPE_WEB_SOURCES_ASKS"
stream "{\"asks\":[{\"source\":$MB,\"page\":2},{\"source\":$WH,\"page\":2}],\"query\":\"rain\"}" > "$T/s2.txt"
check "page 2 of two sources: their lines, empty" "$(cut -d' ' -f2- "$T/s2.txt" | jq -sc 'sort_by(.source) | map([.source, .page, (.items | length)])')" "[[$MB,2,0],[$WH,2,0]]"
check "…each asked once, with the search" "$(asks)" "MotionBgs 2 rain|Wallhaven 2 rain|"

echo "== refuse"
: > "$LIASCAPE_WEB_SOURCES_ASKS"
code() { api -o "$T/body" -w '%{http_code}' -X POST "$U/browse/many" -d "$1"; }
check "a source named twice → 400" "$(code "{\"asks\":[{\"source\":$MB,\"page\":1},{\"source\":$MB,\"page\":2}]}")" 400
check "an unknown source → 400" "$(code '{"asks":[{"source":99,"page":1}]}')" 400
check "no asks → 400" "$(code '{"asks":[]}')" 400
check "an empty ask → 400" "$(code '{"asks":[null]}')" 400
check "…nothing asked for any of them" "$(asks)" ""
check "no token → 401" "$(curl -s -m 10 -o /dev/null -w '%{http_code}' -H 'Content-Type: application/json' -X POST "$U/browse/many" -d "{\"asks\":[{\"source\":$MB,\"page\":1}]}")" 401

echo "== steam: the cooldown holds through the merged read"
stream "{\"asks\":[{\"source\":$WS,\"page\":1},{\"source\":$MB,\"page\":1}],\"filter\":{\"sort\":\"trend\",\"trendDays\":7,\"include\":[],\"exclude\":[]}}" > "$T/s3.txt"
cat "$T/s3.txt" >> "$T/stream.log"
ws=$(grep -E "^[0-9]+ \{\"source\":$WS," "$T/s3.txt" | cut -d' ' -f2-)
check "the Workshop: 429 with how long is left, no items" \
  "$(echo "$ws" | jq -c '[.status, (.cooldownMs > 500000 and .cooldownMs <= 600000), (.error | test("try again in")), .items]')" '[429,true,true,null]'
check "…MotionBgs's page still comes" "$(grep -E "^[0-9]+ \{\"source\":$MB," "$T/s3.txt" | cut -d' ' -f2- | jq -c '.items | length')" 2
check "…nothing reached Steam's community server" "$(wc -l < "$FAKE_LOG" | tr -d ' ')" 0

echo "== sort: /browse and /browse/many ask a source alike"
one=$(api -X POST "$U/browse" -d "{\"source\":$MB,\"page\":1,\"sort\":{\"kind\":\"popular\",\"days\":30}}" | jq -c '[.[].title]')
many=$(stream "{\"asks\":[{\"source\":$MB,\"page\":1}],\"sort\":{\"kind\":\"popular\",\"days\":30}}" | cut -d' ' -f2- | jq -c '[.items[].title]')
check "the same page either way" "$many" "$one"
check "…and it is MotionBgs's" "$one" '["Rain Fox","Neon City"]'

echo "== left: a request that leaves stops what it asked for"
stopbe
rm -f "$XDG_CACHE_HOME/liascape/steam-cooldown.json"; : > "$FAKE_LOG"
startbe "$T/backend-left.log"
reads() { grep -c "$1" "$FAKE_LOG"; }
until_reads() { for _ in $(seq 1 250); do [ "$(reads "$1")" -ge "$2" ] && return 0; sleep 0.02; done; return 1; }
# a request in the background, its own curl's pid in $CP (killed = the page left)
ask() { curl -s -N -m 20 -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' -X POST "$U$1" -d "$2" > "$3" & CP=$!; }
leave() { kill "$1" 2>/dev/null; wait "$1" 2>/dev/null; }
FILTER='"filter":{"sort":"trend","trendDays":7,"include":[],"exclude":[]}'
# every request to Steam starts 500 ms after the last (SteamGate), two a page: with "stays" first, what the ones after it ask
# waits its turn
ask /browse/many "{\"asks\":[{\"source\":$WS,\"page\":1}],\"query\":\"stays\",$FILTER}" "$T/stays.txt"; STAYS=$CP
until_reads searchtext=stays 1 || bad "the staying request never reached the community server"
ask /browse/many "{\"asks\":[{\"source\":$WS,\"page\":1},{\"source\":$MW,\"page\":1}],\"query\":\"left\",$FILTER}" "$T/left1.txt"; L1=$CP
ask /browse "{\"source\":$WS,\"page\":1,\"query\":\"left\",$FILTER}" "$T/left2.txt"; L2=$CP
sleep 0.1; leave "$L1"; leave "$L2"
wait "$STAYS"
check "the request that stays gets its page" "$(jq -c '[.source, (.items | length)]' "$T/stays.txt")" "[$WS,0]"
sleep 2.5
check "…its two reads are all Steam was sent: the left ones' queued turns went back" "$(reads searchtext=stays) $(reads searchtext=left)" "2 0"

touch "$T/hold"
ask /browse/many "{\"asks\":[{\"source\":$WS,\"page\":1}],\"query\":\"midway\",$FILTER}" "$T/midway.txt"; L3=$CP
until_reads searchtext=midway 1 || bad "the midway request never reached the community server"
leave "$L3"; sleep 1
touch "$T/busy"; rm -f "$T/hold"
for _ in $(seq 1 100); do [ -s "$XDG_CACHE_HOME/liascape/steam-cooldown.json" ] && break; sleep 0.05; done
check "left: Steam's 429 to a page left midway still starts the cooldown, its second read never sent" \
  "$([ -s "$XDG_CACHE_HOME/liascape/steam-cooldown.json" ] && echo cooldown) $(reads searchtext=midway)" "cooldown 1"
check "nothing a left page asked is logged as a failure" "$(grep -cE 'failed|error:' "$LOG")" 0

stopall
if [ $FAIL -gt 0 ]; then tail -20 "$LOG"; fi
echo "RESULT pass=$PASS fail=$FAIL"
[ $FAIL = 0 ]
