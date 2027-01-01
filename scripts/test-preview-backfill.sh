#!/usr/bin/env bash
# Hermetic test of the previews made ahead of their cards (Web/PreviewBackfill.cs on ClipStore's worker): a temp HOME + XDG
# dirs, no network (`unshare -rnm` + `scripts/test-netns.sh`), a private backend and nine library items (a video, a 1280×720 still and a gif each; x's
# still is broken). The hold's signals are stood in for by a file (LIASCAPE_PREVIEW_HOLD_FILE: its words while it exists).
#  1. held: started with the hold on, nothing is made, GET /previews/status names why, no operation is listed.
#  2. released: every card's still is made (only the still: "Never animate"), the card on screen first, then the Library's
#     order; x's broken still fails once and is remembered; the progress line ("clips", phase make) counts it and goes.
#  3. restart: nothing made again, x not tried again (its file unchanged).
#  4. x's file replaced: its still is made on the next plan (a sync).
#  5. "On hover" reaches the gif: every gif is trimmed, live (no restart).
#  6. "Not hovered" reaches the video: every item's clip at the card's box (after a restart the page reports it again),
#     every ffmpeg niced (19); a hold mid-way stops the running encode and starts nothing more; released, the rest is made.
#  7. "Play GIF previews as videos": off, no gif's clip was made; on (live), every gif's clip instead of its trimmed gif, a
#     card asking for one gets it at once while the queue is held, the queue's niced; the black lead cut; after a restart
#     nothing made again and the card gets the same clip; off again (live), the trimmed gifs come back, the clips stay.
#  8. quit mid-queue (Web/PreviewWorker.cs): serve still exits within 3 s, a detached worker makes the rest at nice 19 and
#     idle I/O, nothing twice, and exits once its queue is empty. 8b: the app starts again while the worker encodes: the
#     worker stops at once (its encode killed, nothing half-made left), the app makes the rest, nothing made twice. 8c: a
#     still and a gif hung past the stop's wait, each kill starting the job's next ffmpeg: nothing the worker started
#     outlives it. 8d: the lock held by a worker that ignores SIGTERM: the app makes nothing until it is killed (after
#     10 s, with its process group).
#  9. the disk fills up mid-queue: the queue waits and remembers no file as broken; with room again every still is made.
# 10. the files of items imported by a link are replaced at their paths (by ones with an older date): the card picture made
#     at the import, its still and the trimmed gif are made again from the new ones, each page told; with their drive away
#     all stay, over a restart too, nothing remembered as broken; back again, nothing is made twice. A link whose file is
#     the same keeps the still it had. Replaced again while its card picture is being made, the newest file's shows in the
#     end; one that breaks off half-way never takes the old one's place.
# 11. an item restored by Undo, a Workshop item whose files Steam rewrote, and the library after its previews were cleared in
#     Settings have theirs made ahead again without a restart; after a clear only once the Settings tab is left.
# 12. the loudness kept for a video follows its file: one replaced at its path (an import's link, the library's own file, a
#     silent one) is measured again in the background, once; one measured before its file was noted keeps its value, unless
#     its link says the file was replaced; the drive away, a measurement that fails or is cut short and a file still being
#     written keep the old value, with no try after try. Nothing else of the entry changes. A batch of replaced files is
#     measured three at a time, and a linked file being written asks for a plan of the previews every 3 s at most.
# Never touches ~/.config/liascape, ~/.cache or the real library; everything it started is stopped on exit.
#
# Usage: scripts/test-preview-backfill.sh [--no-build]   LIASCAPE_BACKEND_DLL=<dll>: another backend build (a RED run).
#   LIASCAPE_KEEP_TMP=1 keeps the temp folder; a failed run keeps only its logs and prints where (last line).
# Needs: dotnet (or DOTNET=…), unshare + ip (iproute2), ffmpeg, curl, jq. Last line `RESULT pass=N fail=M`.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"   # lp_tmp_done: the temp folder goes on exit; LIASCAPE_KEEP_TMP=1 keeps it
if [ -z "${LIASCAPE_BACKFILL_T:-}" ]; then
  . "$ROOT/scripts/test-lock.sh" # one heavy test run at a time on this machine
  BUILD=1; [ "${1:-}" = "--no-build" ] && BUILD=0
  DOTNET=${DOTNET:-$(command -v dotnet || true)}
  [ -n "$DOTNET" ] || { echo "dotnet not found — set DOTNET=/path/to/dotnet"; exit 2; }
  for t in unshare ip ffmpeg curl jq timeout; do command -v $t >/dev/null || { echo "missing: $t"; exit 2; }; done
  DLL=${LIASCAPE_BACKEND_DLL:-$ROOT/src/backend/bin/Debug/net10.0/liascape-backend.dll}
  if [ $BUILD = 1 ] && [ -z "${LIASCAPE_BACKEND_DLL:-}" ]; then
    "$DOTNET" build "$ROOT/src/backend" -nologo -v q 2>&1 | grep -E " error |Build succeeded" | sort -u
    [ ${PIPESTATUS[0]} = 0 ] || { echo "dotnet build failed"; exit 2; }
  fi
  [ -f "$DLL" ] || { echo "not built: $DLL (drop --no-build)"; exit 2; }
  T=$(lp_tmp_make liascape-backfill)
  mkdir -p "$T/backend"; cp -a "$(dirname "$DLL")/." "$T/backend/" || { echo "ABORT: can't copy the backend build"; exit 2; }
  cleanup() { rc=$?; trap - EXIT INT TERM HUP; lp_tmp_done "$T" liascape-backfill- "$rc"; }
  trap cleanup EXIT
  trap 'exit 130' INT TERM HUP
  export DOTNET LIASCAPE_BACKFILL_T=$T
  timeout -k 10 900 unshare -rnm bash "$ROOT/scripts/test-netns.sh" "$T" bash "${BASH_SOURCE[0]}"
  exit $?
fi

T=$LIASCAPE_BACKFILL_T
DLL=$T/backend/liascape-backend.dll
BP=""
stopbe() { [ -n "$BP" ] && { kill "$BP" 2>/dev/null; for _ in $(seq 1 50); do kill -0 "$BP" 2>/dev/null || break; sleep 0.1; done; kill -9 "$BP" 2>/dev/null; }; BP=""; }
# the detached previews worker (case 8) is no child of this script: found by this run's own backend copy
stopworker() { pkill -TERM -f "$T/backend/liascape-backend.dll previews-worker" 2>/dev/null; }
FP=""   # case 8d's stuck lock holder (it ignores SIGTERM)
trap 'stopbe; stopworker; [ -n "$FP" ] && pkill -9 -g "$FP" 2>/dev/null; pkill -P $$ 2>/dev/null' EXIT
trap 'exit 130' INT TERM HUP
unset LD_LIBRARY_PATH WAYLAND_DISPLAY DISPLAY HYPRLAND_INSTANCE_SIGNATURE SWAYSOCK LIASCAPE_UI_DIR LIASCAPE_PORT LIASCAPE_PLAYER_SOCKET
H=$T/home
mkdir -p "$H/.config/liascape" "$H/.cache" "$H/.local/share" "$H/rt" "$H/st"
export HOME=$H XDG_CONFIG_HOME=$H/.config XDG_CACHE_HOME=$H/.cache XDG_DATA_HOME=$H/.local/share XDG_RUNTIME_DIR=$H/rt XDG_STATE_HOME=$H/st
export DBUS_SESSION_BUS_ADDRESS=unix:path=$T/no-bus LIASCAPE_SECRETS=file DOTNET_CLI_TELEMETRY_OPTOUT=1 DOTNET_NOLOGO=1
# the player: an `exit 1` stub, so no real liascape-player ever starts here
mkdir -p "$T/bin"; printf '#!/bin/sh\nexit 1\n' > "$T/bin/liascape-player"; chmod +x "$T/bin/liascape-player"
export LIASCAPE_PLAYER_BIN=$T/bin/liascape-player
export LIASCAPE_CLIP_SETTLE_MS=500 LIASCAPE_CLIP_GRACE_MS=2000 LIASCAPE_PREVIEW_HOLD_FILE=$T/hold LIASCAPE_PREVIEW_HOLD_POLL_MS=300
PASS=0; FAIL=0
ok() { echo "PASS  $1"; PASS=$((PASS + 1)); }
bad() { echo "FAIL  $1"; FAIL=$((FAIL + 1)); }
check() { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1 — got $2, want $3"; fi; }

LIB=$XDG_DATA_HOME/liascape/library
PC=$H/.cache/liascape/workshop_previews
CD=$H/.cache/liascape/video_clips
ITEMS="a b c d e f g h x"
mkdir -p "$LIB/imported" "$T/we" "$T/fx"
ffmpeg -nostdin -loglevel error -y -f lavfi -i "testsrc2=size=1920x1080:rate=30" -t 90 -c:v libx264 -preset ultrafast -pix_fmt yuv420p "$T/fx/v.mp4" \
  && ffmpeg -nostdin -loglevel error -y -f lavfi -i "testsrc2=size=1280x720" -frames:v 1 "$T/fx/s.jpg" \
  && ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=black:size=160x90:rate=10:d=0.3" -f lavfi -i "testsrc2=size=160x90:rate=10:d=1.5" \
       -filter_complex "[0][1]concat=n=2:v=1" "$T/fx/p.gif" \
  || { echo "ABORT: ffmpeg can't make the fixtures"; exit 2; }
IDX='{}'
for n in $ITEMS; do
  mkdir -p "$LIB/imported/$n"
  cp "$T/fx/v.mp4" "$LIB/imported/$n/$n.mp4"
  if [ $n = x ]; then head -c 4096 /dev/urandom > "$LIB/imported/$n/$n.jpg"; else cp "$T/fx/s.jpg" "$LIB/imported/$n/$n.jpg"; cp "$T/fx/p.gif" "$LIB/imported/$n/$n.gif"; fi
  IDX=$(jq -c --arg n "$n" '.[$n] = {title: $n}' <<< "$IDX")
done
printf '%s' "$IDX" > "$LIB/imported/index.json"
NEVER='["image","gif","video"]'
cat > "$XDG_CONFIG_HOME/liascape/settings.json" <<EOF
{"WorkshopFolder":"$T/we","AutoAddWeWallpapersToLibrary":false,"NoAudio":true,"VideoPreviewQuality":"low",
 "PreviewOnHover":$NEVER,"PreviewNotHovered":$NEVER}
EOF

LOG=""
start() {   # $1 = log name
  LOG=$T/$1.log
  rm -f "$XDG_CONFIG_HOME/liascape/serve.port"
  (cd /tmp && exec "$DOTNET" "$DLL" serve > "$LOG" 2>&1) & BP=$!
  for _ in $(seq 1 300); do [ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] && break; kill -0 $BP 2>/dev/null || break; sleep 0.1; done
  [ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] || { bad "backend didn't start"; tail -15 "$LOG"; exit 1; }
  U=http://127.0.0.1:$(cat "$XDG_CONFIG_HOME/liascape/serve.port")
  TOKEN=$(cat "$XDG_CONFIG_HOME/liascape/serve.token")
  for _ in $(seq 1 50); do curl -sf -m 2 -H "X-Liascape-Token: $TOKEN" "$U/health" >/dev/null && break; sleep 0.1; done
}
api() { curl -sf -m 30 -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' "$@"; }
waitlog() { local n=${2:-1} t=${3:-60}; for _ in $(seq 1 $((t * 10))); do [ "$(grep -c -- "$1" "$LOG")" -ge "$n" ] && return 0; sleep 0.1; done; return 1; }
P() { echo "$LIB/imported/$1/$1.mp4"; }
uri() { jq -rn --arg p "$1" '$p|@uri'; }
status() { api "$U/previews/status?path=$(uri "$(P "$1")")"; }
missing() { local out=""; for n in "$@"; do out+="$n:$(status "$n" | jq -r '.item.missing | join("+")') "; done; echo "${out% }"; }
ORDER=$(for n in $ITEMS; do P $n; done | jq -R . | jq -sc .)
seen() { api -X POST "$U/previews/seen" -d "{\"visible\":[\"$(P "$1")\"],\"side\":null,\"order\":$ORDER,\"box\":{\"w\":400,\"h\":240}}" >/dev/null || bad "POST /previews/seen"; }
settings() { api -X POST "$U/settings" -d "$1" >/dev/null || bad "POST /settings $1"; }
NONE="a: b: c: d: e: f: g: h: x:"
opswatch() { ( for _ in $(seq 1 1200); do api "$U/library/ops" | jq -c '.ops[] | select(.id == "clips") | [.done, .total, .phase]' 2>/dev/null; sleep 0.05; done ) > "$T/$1" & OPSP=$!; }
opsstop() { kill $OPSP 2>/dev/null; wait $OPSP 2>/dev/null; }

echo "== 1. held: nothing is made"
echo "test hold" > "$T/hold"
start run1
seen e
opswatch ops1
sleep 5
check "nothing made while held" "$(grep -c 'previews: made' "$LOG")" 0
check "the status names the hold" "$(api "$U/previews/status" | jq -r .held)" "test hold"
check "what is missing: every still" "$(missing $ITEMS)" "a:still b:still c:still d:still e:still f:still g:still h:still x:still"
check "no operation listed while held" "$(wc -l < "$T/ops1")" 0

echo "== 2. released: every still, the card on screen first, x's failure remembered"
rm -f "$T/hold"
waitlog 'previews: going on' 1 15 && ok "resumed by itself" || bad "never resumed"
for _ in $(seq 1 300); do [ "$(missing $ITEMS)" = "$NONE" ] && break; sleep 0.2; done
opsstop
check "nothing missing" "$(missing $ITEMS)" "$NONE"
check "the card on screen first, then the Library's order" "$(grep -o 'previews: made still for [a-z]\.mp4' "$LOG" | head -3 | grep -o '[a-z]\.mp4' | tr '\n' ' ')" "e.mp4 a.mp4 b.mp4 "
check "x's still failed once" "$(grep -c "can't make the still of .*/x\.jpg" "$LOG")" 1
check "x's still failed, remembered" "$(status x | jq -c .item.failed)" '["still"]'
check "only stills (Never animate): no gif, no clip" "$(ls "$PC" | grep -c '_trim\.gif$') $(ls "$CD" 2>/dev/null | grep -c '\.mp4$')" "0 0"
check "8 stills at the card's width" "$(ls "$PC" | grep -c '_still640\.jpg$')" 8
if [ "$(jq -s 'map(.[1]) | max // 0' "$T/ops1")" -ge 2 ] && [ "$(jq -rs 'map(.[2]) | unique | join(" ")' "$T/ops1")" = make ]; then ok "the line counted it (clips, make, total $(jq -s 'map(.[1]) | max' "$T/ops1"))"
else bad "the line: $(head -c 300 "$T/ops1")"; fi
waitlog 'library-ops: clips ended' 1 5 && ok "the line went once done" || bad "the line never ended"

echo "== 3. a restart: nothing made again, x not tried again"
stopbe
# from here to case 7 the backend's ffmpeg writes its own niceness down and goes on as the real one: a short gif clip is over
# before a poll of ps sees it. $T/niced = one number per call on a file of this test
mkdir -p "$T/say"; printf '#!/usr/bin/env bash\ncase "$*" in *"%s"*) nice >> "%s/niced" ;; esac\nexec -a ffmpeg "%s" "$@"\n' "$T" "$T" "$(command -v ffmpeg)" > "$T/say/ffmpeg"; chmod +x "$T/say/ffmpeg"
NOSAY=$PATH; export PATH=$T/say:$PATH
start run2; seen a
sleep 6
check "nothing made" "$(grep -c 'previews: made' "$LOG")" 0
check "nothing planned" "$(grep -c 'previews: .* item(s) to make' "$LOG")" 0
check "x not tried again" "$(grep -c "can't make" "$LOG")" 0
check "no operation" "$(grep -c 'library-ops: clips started' "$LOG")" 0

echo "== 4. x's file replaced: made on the next plan"
cp "$T/fx/s.jpg" "$LIB/imported/x/x.jpg"
api -X POST "$U/library/sync" >/dev/null || bad "POST /library/sync"
waitlog 'previews: made still for x' 1 20 && ok "x's new still made" || bad "x's new still not made"
check "x: nothing missing or failed" "$(status x | jq -c '[.item.missing, .item.failed]')" "[[],[]]"

echo "== 5. \"On hover\" reaches the gif: every gif trimmed, live"
settings '{"previewOnHover":["gif","video","image"]}'
for _ in $(seq 1 300); do [ "$(ls "$PC" | grep -c '_trim\.gif$')" -ge 8 ] && break; sleep 0.2; done
check "8 trimmed gifs" "$(ls "$PC" | grep -c '_trim\.gif$')" 8
check "nothing missing" "$(missing $ITEMS)" "$NONE"

echo "== 6. \"Not hovered\" reaches the video: every clip, niced; a hold stops it mid-way"
: > "$T/niced"
opswatch ops6
settings '{"previewNotHovered":["video","gif","image"]}'
waitlog 'ahead of its card' 2 60 || bad "no clips made"
# the hold comes while a clip encodes (a game starting mid-way)
for _ in $(seq 1 200); do ps -eo args= | grep -q "[f]fmpeg .*$T.*_full\.mp4\.tmp" && break; sleep 0.05; done
echo "game" > "$T/hold"
waitlog 'previews: waiting (game)' 1 10 && ok "held mid-way" || bad "not held"
sleep 1; n=$(grep -c 'ahead of its card' "$LOG")
sleep 4
check "nothing more made while held" "$(grep -c 'ahead of its card' "$LOG")" "$n"
if [ "$n" -lt 9 ]; then ok "held before the end ($n of 9)"; else bad "the queue ran to its end before the hold — proved nothing"; fi
check "the status names it" "$(api "$U/previews/status" | jq -r .held)" game
rm -f "$T/hold"
for _ in $(seq 1 600); do [ "$(missing $ITEMS)" = "$NONE" ] && break; sleep 0.3; done
opsstop
check "every clip made" "$(missing $ITEMS)" "$NONE"
check "9 clips, one each" "$(ls "$CD" | grep -c '_full\.mp4$')" 9
check "every ffmpeg niced 19" "$(sort -u "$T/niced" | tr '\n' ' ')" "19 "
check "the running encode was stopped by the hold (and made after)" "$(grep -c 'previews: stopped the clip of .*(game)' "$LOG")" 1
check "no unfinished encode left" "$(ls "$CD" | grep -c '\.tmp$')" 0
stopbe

echo "== 7. \"Play GIF previews as videos\": each gif's clip instead of its trimmed gif, a card's first, niced, kept, live both ways"
G() { echo "$LIB/imported/$1/$1.gif"; }
gifclips() { local c=0 f; for f in "$CD"/*.src; do grep -q '\.gif$' "$f" && c=$((c + 1)); done; echo $c; }
start run3; seen a; export PATH=$NOSAY
check "off (steps 5-6): no gif's clip made" "$(gifclips)" 0
rm -f "$PC"/*_trim.gif
echo "test hold" > "$T/hold"
settings '{"gifPreviewsAsVideo":true}'
waitlog 'previews: .* item(s) to make (settings)' 1 10 || bad "no plan after the switch"
check "on: every gif's clip missing, never its trimmed gif" "$(missing $ITEMS)" "a:gifclip b:gifclip c:gifclip d:gifclip e:gifclip f:gifclip g:gifclip h:gifclip x:"
# a card asking makes its own at once, the queue held (a ≤ 10 s gif's full clip is as quick as a stand-in)
r=$(api "$U/clip?path=$(uri "$(G a)")&w=400&h=240&q=low&info=1")
check "a card's gif clip, made on its request while the queue is held" "$(jq -c '[.full, (.v != null)]' <<< "$r")" "[true,true]"
check "a: nothing missing" "$(missing a)" "a:"
check "the queue made nothing while held" "$(grep -c 'previews: made' "$LOG")" 0
: > "$T/niced"   # a's own, for its card, came before
rm -f "$T/hold"
for _ in $(seq 1 300); do [ "$(missing $ITEMS)" = "$NONE" ] && break; sleep 0.2; done
check "every gif's clip made" "$(missing $ITEMS)" "$NONE"
check "8 gif clips" "$(gifclips)" 8
check "7 by the queue (a's was the card's)" "$(grep -c 'previews: made gif clip for' "$LOG")" 7
check "the queue's ffmpeg niced 19" "$(sort -u "$T/niced" | tr '\n' ' ')" "19 "
check "no trimmed gif made while on" "$(ls "$PC" | grep -c '_trim\.gif$')" 0
# the gif's 0.3 s fade-from-black is cut, as /anim's trim cuts it: the clip starts on a picture and runs ~1.5 s
ac=$(ls -t "$CD"/*_full.mp4 | while read -r f; do b=$(basename "$f"); src=$(cat "$CD/${b%%_*}.src" 2>/dev/null); [ "$src" = "$(G a)" ] && { echo "$f"; break; }; done)
y=$(ffmpeg -nostdin -hide_banner -i "$ac" -vf signalstats,metadata=print:key=lavfi.signalstats.YAVG -frames:v 1 -f null - 2>&1 | grep -o 'YAVG=[0-9.]*' | head -1 | cut -d= -f2)
d=$(ffprobe -v error -show_entries format=duration -of csv=p=0 "$ac")
if awk -v y="${y:-0}" -v d="${d:-0}" 'BEGIN { exit !(y > 30 && d > 1.3 && d < 1.65) }'; then ok "a's clip starts past the black (first frame Y $y, $d s)"
else bad "a's clip: first frame Y ${y:-?}, ${d:-?} s (want > 30, 1.3-1.65 s: the black lead cut)"; fi
stopbe; start run4; seen a
sleep 5
check "after a restart: nothing made again" "$(grep -c 'previews: made\|item(s) to make' "$LOG")" 0
check "the card gets the same clip" "$(api "$U/clip?path=$(uri "$(G a)")&w=400&h=240&q=low&info=1" | jq -r .v)" "$(jq -r .v <<< "$r")"
settings '{"gifPreviewsAsVideo":false}'
for _ in $(seq 1 300); do [ "$(ls "$PC" | grep -c '_trim\.gif$')" -ge 8 ] && break; sleep 0.2; done
check "off again, live: the 8 trimmed gifs made" "$(ls "$PC" | grep -c '_trim\.gif$')" 8
check "off: nothing missing" "$(missing $ITEMS)" "$NONE"
check "the gif clips stay (on again shows them at once)" "$(gifclips)" 8
stopbe
echo "== 8. quit mid-queue: a detached worker makes the rest at idle priority and exits; the next start takes over, nothing made twice"
WLOG=$H/.cache/liascape/previews-worker.log
WPID=$H/.cache/liascape/previews-worker.pid
wpid() { cut -d' ' -f1 "$WPID" 2>/dev/null; }
wrunning() { pgrep -f "$T/backend/liascape-backend.dll previews-worker" >/dev/null; }
clips() { ls "$CD" 2>/dev/null | grep -c '_full\.mp4$'; }
ms() { date +%s%3N; }
# SIGTERM → serve's exit, in ms
quit_ms() { local t0; t0=$(ms); kill -TERM "$BP"; for _ in $(seq 1 100); do kill -0 "$BP" 2>/dev/null || break; sleep 0.05; done; echo $(( $(ms) - t0 )); BP=""; }
made_for() { cat "$@" 2>/dev/null | grep -o 'clips: made .* for [a-z]*\.mp4 ahead of its card' | grep -o 'for [a-z]*\.mp4' | sort; }
rm -f "$CD"/*   # every clip to make again ("Not hovered" still reaches the video: case 6)
start run5; seen a
waitlog 'ahead of its card' 2 60 || bad "no clips made before the quit"
( for _ in $(seq 1 2400); do ps -eo pid=,ni=,args= | awk -v cd="$CD" '$3 == "ffmpeg" && / -t 300 / && index($0, cd) { print $1, $2 }' \
    | while read -r pid ni; do io=$(ionice -p "$pid" 2>/dev/null) && echo "$ni ${io%%:*}"; done; sleep 0.1; done ) > "$T/nice8" & NP=$!
took=$(quit_ms)
if [ "$took" -le 3000 ]; then ok "serve exits within 3 s, handing the rest over ($took ms)"; else bad "serve took $took ms to exit (budget 3000)"; fi
grep -q 'previews: the rest goes on after the quit' "$LOG" && ok "serve handed the queue over" || bad "serve handed nothing over"
for _ in $(seq 1 100); do wrunning && break; sleep 0.1; done
wrunning && ok "a detached worker runs after the quit" || bad "no worker after the quit"
check "its pid file names it" "$(wpid)" "$(pgrep -f "$T/backend/liascape-backend.dll previews-worker" | head -1)"
for _ in $(seq 1 600); do [ "$(clips)" = 9 ] && break; sleep 0.2; done
check "the worker made the rest: 9 clips" "$(clips)" 9
for _ in $(seq 1 100); do wrunning || break; sleep 0.1; done
wrunning && bad "the worker still runs with its queue empty" || ok "the worker exits once its queue is empty"
grep -q 'previews-worker: the queue is empty' "$WLOG" && ok "its log says why" || bad "its log: $(tail -3 "$WLOG")"
check "nothing made twice (serve's and the worker's together)" "$(made_for "$LOG" "$WLOG" | uniq -d | wc -l) $(made_for "$LOG" "$WLOG" | wc -l)" "0 9"
kill $NP 2>/dev/null; wait $NP 2>/dev/null
check "the worker's encodes at nice 19, idle I/O" "$(sort -u "$T/nice8" | tr '\n' ' ')" "19 idle "
check "no pid file left" "$(ls "$WPID" 2>/dev/null | wc -l)" 0

echo "== 8b. the app starts again while the worker encodes: it stops at once, the app makes the rest, nothing twice"
rm -f "$CD"/*; : > "$WLOG"
start run6; seen a
waitlog 'ahead of its card' 1 60 || bad "no clip made before the quit"
took=$(quit_ms)
if [ "$took" -le 3000 ]; then ok "serve exits within 3 s ($took ms)"; else bad "serve took $took ms to exit (budget 3000)"; fi
# the worker has made one and is encoding the next
for _ in $(seq 1 600); do grep -q 'ahead of its card' "$WLOG" && break; sleep 0.1; done
for _ in $(seq 1 200); do ps -eo args= | grep -q "[f]fmpeg .*$CD.*_full\.mp4\.tmp" && break; sleep 0.05; done
wmade=$(grep -c 'ahead of its card' "$WLOG")
if [ "$wmade" -ge 1 ] && [ "$wmade" -lt 8 ]; then ok "the worker is mid-queue ($wmade made)"; else bad "the worker isn't mid-queue ($wmade made): proved nothing"; fi
start run7
for _ in $(seq 1 100); do wrunning || break; sleep 0.1; done
wrunning && bad "the worker still runs after the app started" || ok "the worker stopped for the app"
grep -q 'previews-worker: stopped (the app took the queue over)' "$WLOG" && ok "the worker's log says why" || bad "the worker's log: $(tail -3 "$WLOG")"
waitlog 'previews: took the queue over' 1 10 && ok "the app took the queue over" || bad "the app never took the queue over"
seen a
for _ in $(seq 1 600); do [ "$(clips)" = 9 ] && break; sleep 0.2; done
check "every clip made" "$(clips)" 9
check "nothing made twice (the first run, the worker, the app)" "$(made_for "$T/run6.log" "$WLOG" "$LOG" | uniq -d | wc -l) $(made_for "$T/run6.log" "$WLOG" "$LOG" | wc -l)" "0 9"
check "no unfinished encode left" "$(ls "$CD" | grep -c '\.tmp$')" 0
stopbe

echo "== 8c. the app starts while the worker's still extraction hangs: nothing the worker started outlives it"
# an ffmpeg whose still and gif calls hang (every still attempt's -frames:v, the trim's blackdetect and palette): the token
# never reaches them, and each one killed lets the job start its next (the still's fallbacks, then the gif's trim)
REAL_FFMPEG=$(command -v ffmpeg)
mkdir -p "$T/slow"; printf '#!/bin/sh\ncase "$*" in *-frames:v*|*blackdetect*|*palettegen*) sleep 61 ;; esac\nexec "%s" "$@"\n' "$REAL_FFMPEG" > "$T/slow/ffmpeg"; chmod +x "$T/slow/ffmpeg"
rm -f "$PC"/*_still*.jpg "$PC"/*_trim.gif; : > "$WLOG"
echo "test hold" > "$T/hold"
OLDPATH=$PATH; export PATH=$T/slow:$PATH
start run8; seen a
for _ in $(seq 1 100); do [ "$(missing a)" != "a:" ] && break; sleep 0.2; done
check "a's still and gif to make" "$(missing a | cut -d: -f2 | tr '+' '\n' | sort | tr '\n' ' ')" "gif still "
quit_ms >/dev/null
export PATH=$OLDPATH
for _ in $(seq 1 100); do wrunning && break; sleep 0.1; done
WP=$(wpid)
rm -f "$T/hold"
for _ in $(seq 1 200); do [ -n "$WP" ] && pgrep -g "$WP" -x sleep >/dev/null && break; sleep 0.1; done
[ -n "$WP" ] && pgrep -g "$WP" -x sleep >/dev/null && ok "the worker's still extraction hangs" || bad "the worker's still extraction never started: proved nothing"
start run9
for _ in $(seq 1 200); do wrunning || break; sleep 0.1; done
wrunning && bad "the worker still runs after the app started" || ok "the worker stopped for the app"
check "nothing the worker started outlives it" "$([ -n "$WP" ] && pgrep -g "$WP" | wc -l || echo 'no worker')" 0
waitlog 'previews: took the queue over' 1 20 && ok "the app took the queue over" || bad "the app never took the queue over"
seen a
for _ in $(seq 1 300); do [ "$(missing $ITEMS)" = "$NONE" ] && break; sleep 0.2; done
check "every still made by the app" "$(missing $ITEMS)" "$NONE"
stopbe
[ -n "$WP" ] && pkill -9 -g "$WP" 2>/dev/null

echo "== 8d. the queue's lock held by a worker that ignores SIGTERM: the app makes nothing until it is killed"
LOCKF=$H/.cache/liascape/previews.lock
( trap '' TERM; exec setsid flock -x "$LOCKF" sleep 600 ) & FP=$!
for _ in $(seq 1 50); do pgrep -g "$FP" -x sleep >/dev/null && break; sleep 0.1; done
pgrep -g "$FP" -x sleep >/dev/null && ok "a stuck worker holds the queue (pid $FP)" || bad "no stuck worker holds the queue: proved nothing"
echo "$FP $(sed 's/.*) //' "/proc/$FP/stat" | cut -d' ' -f20)" > "$WPID"
rm -f "$PC"/*_still*.jpg
start run10; seen a
waitlog 'previews: took the queue over' 1 30 && ok "the app took the queue over" || bad "the app never took the queue over"
for _ in $(seq 1 30); do kill -0 "$FP" 2>/dev/null || break; sleep 0.1; done
kill -0 "$FP" 2>/dev/null && bad "the stuck worker still holds the queue" || ok "the stuck worker was killed"
check "with every process it started" "$(pgrep -g "$FP" | wc -l)" 0
for _ in $(seq 1 300); do [ "$(missing $ITEMS)" = "$NONE" ] && break; sleep 0.2; done
check "every still made" "$(missing $ITEMS)" "$NONE"
took=$(grep -n 'previews: took the queue over' "$LOG" | head -1 | cut -d: -f1)
first=$(grep -n 'previews: made' "$LOG" | head -1 | cut -d: -f1)
if [ -n "$took" ] && [ -n "$first" ] && [ "$first" -gt "$took" ]; then ok "nothing made before the lock was the app's"
else bad "made before the lock was the app's (first made at line ${first:-none}, took over at ${took:-none})"; fi
stopbe
pkill -9 -g "$FP" 2>/dev/null

echo "== 9. a full disk: the queue waits, no file is remembered as broken, the rest is made once there is room"
# the cache on a small disk of its own (this mount namespace only)
stopworker; for _ in $(seq 1 100); do wrunning || break; sleep 0.1; done
BIG=$H/.cache/liascape/fill
mount -t tmpfs -o size=160m tmpfs "$H/.cache/liascape" || bad "can't mount the small disk: proved nothing"
jq -c --argjson n "$NEVER" '.PreviewOnHover = $n | .PreviewNotHovered = $n' "$XDG_CONFIG_HOME/liascape/settings.json" > "$T/s.json" \
  && cp "$T/s.json" "$XDG_CONFIG_HOME/liascape/settings.json" || bad "can't write the settings"
echo "test hold" > "$T/hold"
start run11; seen a
for _ in $(seq 1 100); do [ "$(missing a)" = "a:still" ] && break; sleep 0.2; done
check "every still to make" "$(missing $ITEMS)" "a:still b:still c:still d:still e:still f:still g:still h:still x:still"
head -c 200M /dev/zero > "$BIG" 2>/dev/null
check "the disk is full" "$(df --output=avail "$BIG" | tail -1 | tr -d ' ')" 0
rm -f "$T/hold"
waitlog 'previews: waiting (the disk is full)' 1 20 && ok "the queue waits" || bad "the queue doesn't wait for room"
sleep 5
check "nothing remembered as broken" "$(grep -c "can't make" "$LOG")" 0
check "still missing, not failed" "$(status a | jq -c '[.item.missing, .item.failed]')" '[["still"],[]]'
rm -f "$BIG"
for _ in $(seq 1 200); do [ "$(missing $ITEMS)" = "$NONE" ] && break; sleep 0.2; done
check "every still made once there is room" "$(missing $ITEMS) $(ls "$PC" | grep -c '_still640\.jpg$')" "$NONE 9"
stopbe
umount "$H/.cache/liascape"

echo "== 10. linked files replaced at their paths, their drive away and back"
D=$T/drive10; mkdir -p "$D"
tint() { ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=$1:size=320x180:rate=10" -t "$3" "$2" || bad "ffmpeg can't make $2"; }
# the picture's own colour, the way it was made: orange or teal
look() { ffmpeg -nostdin -loglevel error -i "$1" -frames:v 1 -vf scale=1:1 -f rawvideo -pix_fmt rgb24 - 2>/dev/null | od -An -tu1 | awk '{ print ($1 > $3 ? "orange" : "teal"); f = 1 } END { if (!f) print "nothing" }'; }
served() { curl -sf -m 30 "$U/$1?u=$(uri "$2")&w=640&token=$TOKEN" -o "$T/served.$1" && look "$T/served.$1" || echo "no answer"; }
fver() { api "$U/library" | jq -r --arg p "$1" '[.. | objects | select(.videoPath? == $p)][0].filesVersion'; }
for n in lv lk; do tint orange "$D/$n.mp4" 3; done; tint orange "$D/lg.gif" 1
jq -c '.PreviewOnHover = ["gif","video","image"]' "$XDG_CONFIG_HOME/liascape/settings.json" > "$T/s.json" && cp "$T/s.json" "$XDG_CONFIG_HOME/liascape/settings.json"
start run12; seen a
api -X POST "$U/library/import-found" -d "$(jq -nc --arg d "$D" '{paths: [$d + "/lv.mp4", $d + "/lk.mp4", $d + "/lg.gif"], copy: false}')" >/dev/null || bad "POST /library/import-found"
G=$LIB/imported/lg/lg.gif
card() { echo "$LIB/imported/$1/$1.jpg"; }
settled() { local i; for i in $(seq 1 200); do [ "$(missing lv lk) $(api "$U/previews/status?path=$(uri "$G")" | jq -r '.item.missing | join("+")')" = "lv: lk: " ] && return 0; sleep 0.2; done; return 1; }
for _ in $(seq 1 200); do [ -s "$(card lv)" ] && [ -s "$(card lk)" ] && [ -s "$(card lg)" ] && break; sleep 0.1; done
settled && ok "each has its previews" || bad "not every linked item has its previews: $(missing lv lk)"
check "they are links" "$([ -L "$(P lv)" ] && [ -L "$G" ] && echo yes)" yes
check "their pictures" "$(served still "$(card lv)") $(served anim "$G")" "orange orange"
# the gif's trim under the name it had when a link's own time was the whole key
hash24() { printf '%s' "$1" | sha256sum | cut -c1-24 | tr a-f A-F; }
lkey() { local t; t=$(stat -c %.9Y "$1"); hash24 "$1|$(( (${t%.*} + 62135596800) * 10000000 + 10#${t#*.} / 100 ))"; }
check "a link's trimmed gif keeps the name it had" "$([ -s "$PC/$(lkey "$G")_trim.gif" ] && echo there)" there
lk0=$(stat -c %.9Y "$(card lk)") fv0=$(fver "$(P lv)")
tint teal "$T/n.mp4" 4; tint teal "$T/n.gif" 1; touch -d 2001-01-01 "$T/n.mp4" "$T/n.gif"
mv "$T/n.mp4" "$D/lv.mp4"; mv "$T/n.gif" "$D/lg.gif"
# a card asks before anything was planned: the item's page reads the library, its card the new picture
fv1=$(fver "$(P lv)")
[ -n "$fv1" ] && [ "$fv1" != "$fv0" ] && ok "its card's pictures have a new address" || bad "filesVersion stayed $fv0: the card keeps its old picture"
check "the card's picture and the gif: the new files'" "$(served still "$(card lv)") $(served still "$(card lg)") $(served anim "$G")" "teal teal teal"
api -X POST "$U/library/sync" >/dev/null; settled || bad "previews still missing after the replacement: $(missing lv lk)"
check "the library's own card picture is the new file's" "$(look "$(card lv)")" teal
check "the unchanged link's card picture wasn't made again" "$(stat -c %.9Y "$(card lk)")" "$lk0"
stopbe; mv "$D" "$T/gone10"
before=$(ls "$PC" | sort)
# the backend's ffmpeg, making a card picture of the library's: with $T/swap ("<new file> <path>") the file is replaced
# while it reads, with $T/cut it writes half of one and fails
mkdir -p "$T/ff10"
printf 'T=%q\n"%s" "$@"; rc=$?\n' "$T" "$(command -v ffmpeg)" > "$T/ff10/ffmpeg"
cat >> "$T/ff10/ffmpeg" <<'EOF'
out=${!#}
if [[ "$*" == *scale=320:-1* ]] && [ -s "$out" ]; then
  if [ -e "$T/swap" ]; then read -r new at < "$T/swap"; rm -f "$T/swap"; mv "$new" "$at"; sleep 0.1; touch "$out"; fi
  if [ -e "$T/cut" ]; then truncate -s $(( $(stat -c %s "$out") / 2 )) "$out"; exit 1; fi
fi
exit $rc
EOF
sed -i '1i #!/usr/bin/env bash' "$T/ff10/ffmpeg"; chmod +x "$T/ff10/ffmpeg"
P10=$PATH; export PATH=$T/ff10:$PATH
start run13; seen a
waitlog 'previews: took the queue over\|library-ops' 1 5
api -X POST "$U/library/sync" >/dev/null
check "the drive away, after a start: the pictures stay" "$(served still "$(card lv)") $(served still "$(card lk)") $(served anim "$G")" "teal orange teal"
sleep 2
check "nothing remembered as broken" "$(grep -c "can't make" "$LOG")" 0
mv "$T/gone10" "$D"
api -X POST "$U/library/sync" >/dev/null; settled || bad "previews missing once the drive is back: $(missing lv lk)"
check "the drive back: the pictures stay" "$(served still "$(card lv)") $(served anim "$G")" "teal teal"
check "nothing made again" "$(ls "$PC" | sort | diff <(echo "$before") - | grep -c '^>') $(grep -c 'previews: made' "$LOG")" "0 0"
sync() { api -X POST "$U/library/sync" >/dev/null || bad "POST /library/sync"; }
waitlook() { for _ in $(seq 1 100); do [ "$(look "$(card "$1")")" = "$2" ] && break; sleep 0.2; done; look "$(card "$1")"; }
again='import: lk: its file was replaced'
tint teal "$T/n.mp4" 4; tint orange "$T/n2.mp4" 5; echo "$T/n2.mp4 $D/lk.mp4" > "$T/swap"
mv "$T/n.mp4" "$D/lk.mp4"; sync
waitlog "$again" 1 20 && [ ! -e "$T/swap" ] || bad "not replaced while its card picture was made (proved nothing)"
check "replaced while its card picture was made: the newest file's" "$(waitlook lk orange)" orange
tint teal "$D/lz.mp4" 4; tint orange "$T/n2.mp4" 5; echo "$T/n2.mp4 $D/lz.mp4" > "$T/swap"
api -X POST "$U/library/import-found" -d "$(jq -nc --arg d "$D" '{paths: [$d + "/lz.mp4"], copy: false}')" >/dev/null || bad "POST /library/import-found"
for _ in $(seq 1 100); do [ -s "$(card lz)" ] && break; sleep 0.1; done; [ ! -e "$T/swap" ] || bad "not replaced during the import (proved nothing)"
sync
check "replaced while it was imported: the newest file's" "$(waitlook lz orange)" orange
touch "$T/cut"; n=$(grep -c 'import: lk: ' "$LOG"); tint teal "$T/n.mp4" 4; mv "$T/n.mp4" "$D/lk.mp4"; sync
waitlog 'import: lk: ' $((n + 1)) 20 || bad "its card picture wasn't tried (proved nothing)"
check "a card picture that broke off half-way: the old one stays, whole" "$(tail -c 2 "$(card lk)" | od -An -tx1 | tr -d ' ') $(look "$(card lk)")" "ffd9 orange"
rm -f "$T/cut"; tint teal "$T/n.mp4" 3; mv "$T/n.mp4" "$D/lk.mp4"; sync
check "the next file: its own" "$(waitlook lk teal)" teal
export PATH=$P10
stopbe

echo "== 11. restored, rewritten by Steam, cleared in Settings: planned again at once"
mkdir -p "$LIB/workshop/777000111"
cp "$T/drive10/lk.mp4" "$LIB/workshop/777000111/w.mp4"; cp "$T/fx/s.jpg" "$LIB/workshop/777000111/preview.jpg"
echo '{"type":"video","file":"w.mp4","title":"w","preview":"preview.jpg"}' > "$LIB/workshop/777000111/project.json"
echo '{"777000111":{"title":"w","workshopId":"777000111"}}' > "$LIB/workshop/index.json"
jq -c '.PreviewNotHovered = ["video","gif","image"]' "$XDG_CONFIG_HOME/liascape/settings.json" > "$T/s.json" && cp "$T/s.json" "$XDG_CONFIG_HOME/liascape/settings.json"
export LIASCAPE_WATCH_DEBOUNCE_MS=300 LIASCAPE_WATCH_STABLE_MS=600
start run14; seen a
W=$LIB/workshop/777000111/w.mp4
wmissing() { api "$U/previews/status?path=$(uri "$W")" | jq -r '.item.missing | join("+")'; }
whole() { for _ in $(seq 1 300); do [ "$(missing $ITEMS) $(wmissing)" = "$NONE " ] && return 0; sleep 0.2; done; return 1; }
whole && ok "every preview made" || bad "before: $(missing $ITEMS) w:$(wmissing)"
items=$(api "$U/library" | jq -c --arg p "$(P b)" '[.. | objects | select(.videoPath? == $p)][0]')
api -X POST "$U/library/trash" -d "{\"items\":[$items]}" >/dev/null || bad "POST /library/trash"
sleep 0.5; n=$(grep -c 'previews: made .*clip.* for b.mp4' "$LOG"); api -X POST "$U/library/undo" -d '{}' >/dev/null || bad "POST /library/undo"
check "b is back, its clip to make" "$([ -e "$(P b)" ] && echo back)" back
waitlog 'previews: made .*clip.* for b.mp4' $((n + 1)) 20 && ok "restored: its clip made ahead again" || bad "restored: still missing $(missing b)"
n=$(grep -c 'previews: made still.* for w.mp4' "$LOG")
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=teal:size=640x360" -frames:v 1 "$LIB/workshop/777000111/preview.jpg"
waitlog 'previews: made still.* for w.mp4' $((n + 1)) 20 && ok "rewritten by Steam: its still made ahead again" || bad "rewritten by Steam: w's still missing: $(wmissing)"
whole
api -X POST "$U/clip/sweep-hold" -d '{"hold":true}' >/dev/null || bad "POST /clip/sweep-hold"
n=$(grep -c 'previews: made' "$LOG")
api -X POST "$U/cache/clear" -d '{"ids":["thumbs","clips"]}' >/dev/null || bad "POST /cache/clear"
sleep 3
check "cleared, the Settings tab still open: nothing made" "$(( $(grep -c 'previews: made' "$LOG") - n )) $(ls "$CD" "$PC" | grep -c '_full\.mp4$\|_still')" "0 0"
api -X POST "$U/clip/sweep-hold" -d '{"hold":false}' >/dev/null
waitlog 'item(s) to make (the previews were cleared)' 1 10 && ok "left: the previews are planned again" || bad "left: nothing planned"
whole && ok "every preview made again" || bad "after the clear: $(missing $ITEMS) w:$(wmissing)"
stopbe

echo "== 12. a video's loudness follows the file at its path"
D=$T/drive12; mkdir -p "$D"; I=$LIB/imported/index.json
echo "test hold" > "$T/hold"   # no previews here
tone() { ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=gray:size=64x36:rate=5" -f lavfi -i "sine=frequency=1000" -af "volume=$1dB" -t "${3:-3}" -c:v libx264 -preset ultrafast -c:a aac "$2" || bad "ffmpeg can't make $2"; }
tone 0 "$T/loud.mp4"; tone -25 "$T/quiet.mp4"; touch -d 2001-01-01 "$T/quiet.mp4"
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=gray:size=64x36:rate=5" -t 3 "$T/mute.mp4"
# 20 s that play from any half of it: quiet, then loud
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=gray:size=64x36:rate=5" -f lavfi -i "sine=frequency=1000" -af "volume='if(lt(t,10),0.05,1)':eval=frame" -t 20 \
  -c:v libx264 -preset ultrafast -c:a aac -f matroska "$T/grows.mkv" || bad "ffmpeg can't make grows.mkv"
# the backend's ffmpeg, which writes each loudness pass down; with $T/fail12 saying "cut" it prints what it has and fails,
# "io" it meets a read error; with $T/lswap ("<new file> <path>") the file is replaced before it is done
mkdir -p "$T/ff12"; printf '#!/usr/bin/env bash\nT=%q REAL=%q\n' "$T" "$(command -v ffmpeg)" > "$T/ff12/ffmpeg"
cat >> "$T/ff12/ffmpeg" <<'EOF'
[[ "$*" == *loudnorm* ]] || exec "$REAL" "$@"
while [ "$1" != -i ]; do pre+=("$1"); shift; done
basename "$2" >> "$T/measured"
fail=$(cat "$T/fail12" 2>/dev/null)
if [ -s "$T/slow12" ]; then ln -s /x "$T/now12/$$"; ls "$T/now12" | wc -l >> "$T/atonce"; sleep 1.5; rm -f "${T:?}/now12/$$"; fi
"$REAL" "${pre[@]}" "$@"; rc=$?
if [ -s "$T/lswap" ]; then read -r new at < "$T/lswap"; : > "$T/lswap"; mv "$new" "$at"; fi
[ "$fail" = cut ] && exit 255
[ "$fail" = io ] && echo "Error during demuxing: Input/output error" >&2
exit $rc
EOF
chmod +x "$T/ff12/ffmpeg"; mkdir "$T/now12"; : > "$T/slow12"; : > "$T/atonce"; : > "$T/measured"; : > "$T/lswap"; : > "$T/fail12"
P12=$PATH; export PATH=$T/ff12:$PATH
runs() { local o=""; for n in "$@"; do o+="$(grep -cx "$n.mp4" "$T/measured") "; done; echo "${o% }"; }
waitruns() { for _ in $(seq 1 150); do [ "$(runs "$2")" -ge "$1" ] && return; sleep 0.2; done; }
level() { local o=""; for n in "$@"; do o+="$(jq -r --arg n "$n" '.[$n] | if .loudnessSkip then "none" elif .loudnessI == null then "-" elif .loudnessI > -30 then "loud" elif .loudnessI < -40 then "quiet" else "mid" end' "$I") "; done; echo "${o% }"; }
waitlevel() { local want=$1; shift; for _ in $(seq 1 150); do [ "$(level "$@")" = "$want" ] && break; sleep 0.2; done; level "$@"; }
waitops() { for _ in $(seq 1 100); do [ "$(api "$U/library/ops" | jq -c '[.ops[] | select(.id == "video-loudness")]')" = "[]" ] && break; sleep 0.1; done; }
# an item with its entry, only while no backend writes the index
NOTHING='{}'
add() { mkdir -p "$LIB/imported/$1"; cp "$2" "$(P "$1")"; jq -c --arg n "$1" --argjson m "${3:-$NOTHING}" '.[$n] = {title: $n} + $m' "$I" > "$T/i.json" && cp "$T/i.json" "$I"; }
toggle() { settings '{"normalizeAudio":false}'; settings '{"normalizeAudio":true}'; }
# a whole background pass over: the one video it has never seen is measured, and its operation has gone
K=0
pass() {   # $1 = restart | live
  K=$((K + 1))
  if [ "$1" = restart ]; then stopbe; add "zz$K" "$T/loud.mp4"; start "run12-$K"
  else mkdir -p "$LIB/imported/zz$K"; cp "$T/loud.mp4" "$(P "zz$K")"; toggle; fi
  waitruns 1 "zz$K"; [ "$(runs "zz$K")" -ge 1 ] || bad "pass $K ($1) never ran (proved nothing)"
  waitops
}
mv "$LIB" "$T/lib11"; mkdir -p "$LIB/imported"; echo '{}' > "$I"
jq -c '.NormalizeAudio = true' "$XDG_CONFIG_HOME/liascape/settings.json" > "$T/s.json" && cp "$T/s.json" "$XDG_CONFIG_HOME/liascape/settings.json"
MID='{"loudnessI":-35.5,"loudnessTP":-20,"loudnessLRA":1,"loudnessThresh":-45}'
for n in la lb lc ld; do cp "$T/loud.mp4" "$D/$n.mp4"; done
add ra "$T/loud.mp4" '{"volume":37}'; add rm "$T/mute.mp4"; add ru "$T/loud.mp4" "$MID"
start run12-0
api -X POST "$U/library/import-found" -d "$(jq -nc --arg d "$D" '{paths: (["la","lb","lc","ld"] | map($d + "/" + . + ".mp4")), copy: false}')" >/dev/null || bad "POST /library/import-found"
for _ in $(seq 1 100); do [ "$(jq -c '[.la,.lb,.lc,.ld] | map(select(. != null)) | length' "$I")" = 4 ] && break; sleep 0.1; done
pass live
check "each measured once; one measured before its file was noted keeps its value" "$(waitlevel "loud loud loud loud loud none mid" la lb lc ld ra rm ru) $(runs la lb ra ru)" "loud loud loud loud loud none mid 1 1 1 0"
# as they were before files were noted: lc's link says its file was replaced since the import, ld's that it wasn't
sleep 1; stopbe; cp "$T/quiet.mp4" "$T/n.mp4"; mv "$T/n.mp4" "$D/lc.mp4"
jq -c --argjson m "$MID" '.lc += $m | .ld += $m | del(.lc.loudnessFile, .ld.loudnessFile)' "$I" > "$T/i.json" && cp "$T/i.json" "$I"; : > "$T/measured"
pass restart
check "nothing noted: measured again only where the link says its file was replaced" "$(waitlevel "quiet mid" lc ld) $(runs lc ld la ra)" "quiet mid 1 0 0 0"
: > "$T/measured"; cp -p "$T/quiet.mp4" "$T/n.mp4"; mv "$T/n.mp4" "$D/la.mp4"; api -X POST "$U/library/sync" >/dev/null
check "an import's file replaced: measured again without a restart or a play" "$(waitlevel quiet la)" quiet
for n in ra rm ru; do cp "$T/quiet.mp4" "$(P $n)"; done
pass live
check "the library's own files, a silent one and one never noted: measured again" "$(waitlevel "quiet quiet quiet" ra rm ru) $(runs la ra rm ru lb)" "quiet quiet quiet 1 1 1 1 0"
check "the user's own volume stays" "$(jq -c .ra.volume "$I")" 37
stopbe; mv "$D" "$T/gone12"; : > "$T/measured"; pass restart
check "the drive away: the values stay, nothing is tried" "$(level la lb) $(runs la lb)" "quiet loud 0 0"
mv "$T/gone12" "$D"; pass live
check "the drive back with the same files: nothing is measured" "$(level la lb) $(runs la lb)" "quiet loud 0 0"
for how in cut io; do
  : > "$T/measured"; echo $how > "$T/fail12"; cp "$T/loud.mp4" "$(P ra)"; toggle; waitruns 1 ra; waitops
  : > "$T/fail12"; pass live; pass live
  check "a measurement that fails ($how): the old value stays, not tried again at once" "$(level ra) $(runs ra)" "quiet 1"
done
: > "$T/measured"; head -c 20000 /dev/urandom > "$(P rm)"; pass restart
check "the next start tries the one that failed again" "$(waitlevel loud ra) $(runs ra)" "loud 1"
sleep 3.5; pass live   # (past the time a file just written is left alone)
check "a file that can't be read: the old value stays" "$(level rm)" quiet
: > "$T/measured"; cp "$T/loud.mp4" "$T/n2.mp4"; echo "$T/n2.mp4 $D/la.mp4" > "$T/lswap"
touch "$D/la.mp4"; api -X POST "$U/library/sync" >/dev/null; waitruns 2 la
check "replaced while it was measured: the newest file's" "$(waitlevel loud la) $(runs la)" "loud 2"
cp "$T/quiet.mp4" "$D/la.mp4"; toggle; [ "$(waitlevel quiet la)" = quiet ] || bad "la never quiet again"
: > "$T/measured"; size=$(stat -c %s "$T/grows.mkv"); : > "$D/la.mp4"
for i in $(seq 0 15); do
  tail -c +$((i * size / 16 + 1)) "$T/grows.mkv" | head -c $(((i + 1) * size / 16 - i * size / 16)) >> "$D/la.mp4"
  [ $((i % 4)) = 2 ] && toggle; sleep 0.5
done
writing="$(level la) $(runs la)"
cmp -s "$T/grows.mkv" "$D/la.mp4" || bad "the written file isn't whole (proved nothing)"
check "a file being written: not measured yet, its old value stays" "$writing" "quiet 0"
check "…once it is whole: measured, once" "$(waitlevel loud la) $(runs la)" "loud 1"
# never measured and unreadable: no word on its sound, so once it can be read it is measured
mkdir -p "$LIB/imported/rx"; cp "$T/loud.mp4" "$(P rx)"; printf '#!/bin/sh\ncase "$*" in *rx.mp4*) exit 1 ;; esac\nexec %s "$@"\n' "$(command -v ffprobe)" > "$T/ff12/ffprobe"; chmod +x "$T/ff12/ffprobe"
pass live
check "one never measured that can't be read: not taken for a silent one" "$(level rx)" "-"
rm -f "$T/ff12/ffprobe"; pass restart
check "…measured once it can be read" "$(waitlevel loud rx)" loud
for n in 1 2 3 4 5 6 7 8; do cp "$T/quiet.mp4" "$D/m$n.mp4"; done
api -X POST "$U/library/import-found" -d "$(jq -nc --arg d "$D" '{paths: ([range(1;9)] | map($d + "/m\(.).mp4")), copy: false}')" >/dev/null || bad "POST /library/import-found"
for _ in $(seq 1 100); do [ "$(jq -c '[to_entries[] | select(.key | test("^m[1-8]$"))] | length' "$I")" = 8 ] && break; sleep 0.1; done
toggle; [ "$(waitlevel "quiet quiet quiet quiet quiet quiet quiet quiet" m1 m2 m3 m4 m5 m6 m7 m8)" = "quiet quiet quiet quiet quiet quiet quiet quiet" ] || bad "the batch was never measured (proved nothing)"
echo slow > "$T/slow12"; : > "$T/atonce"
for n in 1 2 3 4 5 6 7 8; do cp "$T/loud.mp4" "$T/n.mp4"; mv "$T/n.mp4" "$D/m$n.mp4"; done; toggle
check "eight replaced at once: all measured, three at a time" "$(waitlevel "loud loud loud loud loud loud loud loud" m1 m2 m3 m4 m5 m6 m7 m8) $(sort -n "$T/atonce" | tail -1)" "loud loud loud loud loud loud loud loud 3"
: > "$T/slow12"
plans() { grep -c 'to make (a linked file was replaced)' "$LOG"; }
n=$(plans); end=$((SECONDS + 7)); api "$U/library" >/dev/null
while [ $SECONDS -lt $end ]; do printf x >> "$D/la.mp4"; sleep 0.02; [ $((RANDOM % 40)) = 0 ] && api "$U/library" >/dev/null; done
n=$(($(plans) - n)); { [ $n -ge 1 ] && [ $n -le 3 ]; } && ok "a linked file being written: $n plan(s) of the previews in 7 s" || bad "a linked file being written: $n plans of the previews in 7 s"
export PATH=$P12
stopbe

echo "RESULT pass=$PASS fail=$FAIL"
[ $FAIL = 0 ]
