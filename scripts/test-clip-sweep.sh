#!/usr/bin/env bash
# Hermetic test of the preview clips following "Video preview quality" (Web/ClipStore.cs § the library follows "Video
# preview quality", Web/LibraryOps.cs): a temp HOME + XDG dirs, no network (`unshare -rnm` + `scripts/test-netns.sh`), a private backend with short
# waits (LIASCAPE_CLIP_SETTLE_MS, LIASCAPE_CLIP_GRACE_MS) and five 1080p library videos.
#  1. debounce: Low → Mid → High within a second, back where it started: nothing is re-made, no file changes.
#  2. down + priority: Mid then Low (the last one wins: the sweep follows Low, never Mid); the item a "card" keeps asking
#     about is re-made first; every clip ends up Low, one file per item, fewer bytes on disk once the old ones' grace is
#     over; the wallpapers' own files untouched; GET /library/ops counted it ("clips", phase low, total 4) and is empty after.
#  3. up, held: the UI holds the sweep (POST /clip/sweep-hold, the Settings tab showing), Mid: nothing starts while held;
#     released, the sweep starts at once and every clip ends up Mid.
#  3b. a hold nobody renews runs out (the lease): Low, held and never released: the sweep starts on its own.
#  4. cancel: High, then Low while a High encode runs: it is stopped, the sweep re-targets, every clip ends up Low.
#  6. the video-loudness pass (normalization turned on) is listed on GET /library/ops while it measures, then dropped.
#  5. restart: High, the backend stopped mid-sweep (a detached worker carries it on: Web/PreviewWorker.cs); the next
#     start stops that worker and resumes the sweep (only what is left) to the end; a card waiting for a new item's first
#     clip goes before the sweep's rest.
#  7. a card's own first clips (the background queue, no sweep): one clip alone lists no operation; three cards asking at
#     once list "clips" (phase make) on GET /library/ops, total 3, done counting up, gone once the queue drains.
#  8. a quality change while the cards' batch runs: the same operation goes on (never ended in between) with the new
#     quality as its phase until the sweep and the cards' clips are done; every clip ends up at the new quality.
#  9. a choice changed back within the grace (Low → Mid → Low, a longer grace): the Low clip re-made under the name the
#     Mid sweep doomed outlives that sweep's grace, the item's only clip, still Low.
# 10. every card follows a change, the ones no card ever asked about too: the clips made ahead of their cards
#     (Web/PreviewBackfill.cs) and the items still waiting for their first; the card on screen (POST /previews/seen) goes
#     first though its clip is the least recently played; while the page scrolls past cards with no clip yet (each asks,
#     then leaves) the total stays the whole library's; every encode of the queue runs at nice 19, idle I/O, and on few
#     threads (2 to decode, 1 to scale, 2 for x264): one on every core costs the Library's scroll most of its frames.
# 11. the cards' width, known for the whole library from the page's card box (POST /previews/seen): an inactive app's
#     shrink with the playlist bar's small box keeps every library clip at the cards' width, so scrolling past them after
#     re-makes nothing; a bigger card box queues every narrower clip at once (the card on screen first), each made once,
#     the total fixed at their count while the page scrolls past cards asking at the new box; a new item's first full clip
#     asked for at the playlist bar's box is made at the cards' width.
# 12. a card box that grows while a clip shrinks drops the shrink; a clip re-made at a width the item had within the
#     grace (its file still there) becomes the item's clip again.
# 13. an inactive app whose off-screen cards were last asked for before a quality change (their box and quality are the old
#     ones) shrinks their clips at the quality they have now, never back to the old one.
# 14. a start while the drive of linked items isn't mounted (a Steam item's folder link, an import's file link) keeps their
#     clips, played again as they were once it is back; the clip of an item whose own file is gone goes.
# 15. a size ffprobe couldn't read in its time (a sleeping disk) is asked again, for the card and for the previews made ahead;
#     a file that is broken is probed once; a clip that failed is tried again once its file is replaced, not before.
# 16. a start while the last run's worker still makes a clip leaves the file it writes; one nobody writes to any more goes.
# 17. an import's link whose file is replaced at its path (by one with an older date) gets a new clip, kept and played while
#     the drive is away, not made again once it is back; a link whose file is the same keeps the clip it had.
# Never touches ~/.config/liascape, ~/.cache or the real library; everything it started is stopped on exit.
#
# Usage: scripts/test-clip-sweep.sh [--no-build]   LIASCAPE_BACKEND_DLL=<dll>: another backend build (a RED run).
#   LIASCAPE_KEEP_TMP=1 keeps the temp folder; a failed run keeps only its logs / screenshots and prints where (last line).
# Needs: dotnet (or DOTNET=…), unshare + ip (iproute2), ffmpeg, curl, jq, sha256sum. Last line `RESULT pass=N fail=M`.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"   # lp_tmp_done: the temp folder goes on exit; LIASCAPE_KEEP_TMP=1 keeps it
if [ -z "${LIASCAPE_SWEEP_T:-}" ]; then
  . "$ROOT/scripts/test-lock.sh" # one heavy test run at a time on this machine
  BUILD=1; [ "${1:-}" = "--no-build" ] && BUILD=0
  DOTNET=${DOTNET:-$(command -v dotnet || true)}
  [ -n "$DOTNET" ] || { echo "dotnet not found — set DOTNET=/path/to/dotnet"; exit 2; }
  for t in unshare ip ffmpeg curl jq sha256sum timeout; do command -v $t >/dev/null || { echo "missing: $t"; exit 2; }; done
  DLL=${LIASCAPE_BACKEND_DLL:-$ROOT/src/backend/bin/Debug/net10.0/liascape-backend.dll}
  if [ $BUILD = 1 ] && [ -z "${LIASCAPE_BACKEND_DLL:-}" ]; then
    "$DOTNET" build "$ROOT/src/backend" -nologo -v q 2>&1 | grep -E " error |Build succeeded" | sort -u
    [ ${PIPESTATUS[0]} = 0 ] || { echo "dotnet build failed"; exit 2; }
  fi
  [ -f "$DLL" ] || { echo "not built: $DLL (drop --no-build)"; exit 2; }
  T=$(lp_tmp_make liascape-sweep)
  mkdir -p "$T/backend"; cp -a "$(dirname "$DLL")/." "$T/backend/" || { echo "ABORT: can't copy the backend build"; exit 2; }
  cleanup() { rc=$?; trap - EXIT INT TERM HUP; lp_tmp_done "$T" liascape-sweep- "$rc"; }
  trap cleanup EXIT
  trap 'exit 130' INT TERM HUP
  export DOTNET LIASCAPE_SWEEP_T=$T
  timeout -k 10 1200 unshare -rnm bash "$ROOT/scripts/test-netns.sh" "$T" bash "${BASH_SOURCE[0]}"
  exit $?
fi

T=$LIASCAPE_SWEEP_T
DLL=$T/backend/liascape-backend.dll
BP=""
stopbe() { [ -n "$BP" ] && { kill "$BP" 2>/dev/null; for _ in $(seq 1 50); do kill -0 "$BP" 2>/dev/null || break; sleep 0.1; done; kill -9 "$BP" 2>/dev/null; }; BP=""; }
# the detached previews worker a quit mid-sweep starts (case 5) is no child of this script: found by this run's own backend copy
trap 'stopbe; pkill -TERM -f "$T/backend/liascape-backend.dll previews-worker" 2>/dev/null; pkill -P $$ 2>/dev/null' EXIT
trap 'exit 130' INT TERM HUP
unset LD_LIBRARY_PATH WAYLAND_DISPLAY DISPLAY HYPRLAND_INSTANCE_SIGNATURE SWAYSOCK LIASCAPE_UI_DIR LIASCAPE_PORT LIASCAPE_PLAYER_SOCKET
H=$T/home
mkdir -p "$H/.config/liascape" "$H/.cache" "$H/.local/share" "$H/rt" "$H/st"
export HOME=$H XDG_CONFIG_HOME=$H/.config XDG_CACHE_HOME=$H/.cache XDG_DATA_HOME=$H/.local/share XDG_RUNTIME_DIR=$H/rt XDG_STATE_HOME=$H/st
export DBUS_SESSION_BUS_ADDRESS=unix:path=$T/no-bus LIASCAPE_SECRETS=file DOTNET_CLI_TELEMETRY_OPTOUT=1 DOTNET_NOLOGO=1
# the player: an `exit 1` stub, so no real liascape-player ever starts here
mkdir -p "$T/bin"; printf '#!/bin/sh\nexit 1\n' > "$T/bin/liascape-player"; chmod +x "$T/bin/liascape-player"
export LIASCAPE_PLAYER_BIN=$T/bin/liascape-player
export LIASCAPE_CLIP_SETTLE_MS=1000 LIASCAPE_CLIP_GRACE_MS=2000 LIASCAPE_CLIP_RELEASE_MS=500 LIASCAPE_CLIP_HOLD_MS=5000
# the previews made ahead of their cards (case 10) never wait for this machine's own load: a hold file that never exists
export LIASCAPE_PREVIEW_HOLD_FILE=$T/no-hold
PASS=0; FAIL=0
ok() { echo "PASS  $1"; PASS=$((PASS + 1)); }
bad() { echo "FAIL  $1"; FAIL=$((FAIL + 1)); }
check() { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1 — got $2, want $3"; fi; }

LIB=$XDG_DATA_HOME/liascape/library
CD=$H/.cache/liascape/video_clips
mkdir -p "$LIB/imported" "$T/we"
IDX='{}'
for n in a b c d e; do
  mkdir -p "$LIB/imported/$n"
  ffmpeg -nostdin -loglevel error -y -f lavfi -i "testsrc2=size=1920x1080:rate=30" -t 90 -c:v libx264 -preset ultrafast -pix_fmt yuv420p "$LIB/imported/$n/$n.mp4" \
    || { echo "ABORT: ffmpeg can't make the fixtures"; exit 2; }
  IDX=$(jq -c --arg n "$n" '.[$n] = {title: $n}' <<< "$IDX")
done
# f: a small video with a 2-minute tone, for the video-loudness pass (case 6); it never gets a clip, so no sweep counts it
mkdir -p "$LIB/imported/f"
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=size=320x240:rate=10" -f lavfi -i "sine=frequency=440:duration=120" -shortest \
  -c:v libx264 -preset ultrafast -pix_fmt yuv420p -c:a aac "$LIB/imported/f/f.mp4" || { echo "ABORT: ffmpeg can't make f"; exit 2; }
IDX=$(jq -c '.f = {title: "f"}' <<< "$IDX")
printf '%s' "$IDX" > "$LIB/imported/index.json"
cat > "$XDG_CONFIG_HOME/liascape/settings.json" <<EOF
{"WorkshopFolder":"$T/we","AutoAddWeWallpapersToLibrary":false,"NoAudio":true,"VideoPreviewQuality":"high"}
EOF
SRC_SUM=$(sha256sum "$LIB"/imported/*/*.mp4 | sha256sum)

# a full-length encode of the queue running now (-t 300: ClipStore.CAP_SECONDS; argv[0] ffmpeg past the nice wrappers)
encoding() { ps -eo args= | awk -v cd="$CD" '$1 == "ffmpeg" && / -t 300 / && index($0, cd)' | grep -q .; }
# what can shrink has (one at a time while idle): no encode running and no shrink finished for 4 s, and at least $1
# shrinks done (at most 180 s)
waitshrunk() { local last=-1 calm=0 c; for _ in $(seq 1 360); do
  c=$(grep -c 'clips: shrank' "$LOG")
  if encoding || [ "$c" != "$last" ]; then calm=0; last=$c; else calm=$((calm + 1)); [ $calm -ge 8 ] && [ "$c" -ge "$1" ] && return 0; fi
  sleep 0.5; done; return 1; }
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
# wait for the $2-th log line matching $1 (≤ $3 s)
waitlog() { local n=${2:-1} t=${3:-60}; for _ in $(seq 1 $((t * 10))); do [ "$(grep -c -- "$1" "$LOG")" -ge "$n" ] && return 0; sleep 0.1; done; return 1; }
P() { echo "$LIB/imported/$1/$1.mp4"; }
ask() { api "$U/clip?path=$(jq -rn --arg p "$(P "$1")" '$p|@uri')&info=1&w=300&h=300&q=$2"; }
quality() { api -X POST "$U/settings" -d "{\"videoPreviewQuality\":\"$1\"}" >/dev/null || bad "POST /settings $1"; }
id() { printf '%s' "$(P "$1")" | sha256sum | cut -c1-24; }
# the quality (0 low, 1 mid, 2 high) of each item's newest full clip (an older one may wait out its grace), "-" for none
fulls() { local out=""; for n in "${@:-a b c d}"; do
  local q; q=$(ls -t "$CD/$(id "$n")"_*_full.mp4 2>/dev/null | head -1 | sed -E 's/.*_([0-2])_full\.mp4$/\1/'); out+="$n:${q:--} "; done; echo "${out% }"; }
waitq() { local want=$1 t=${2:-120}; for _ in $(seq 1 $((t * 2))); do [ "$(fulls a b c d)" = "$want" ] && return 0; sleep 0.5; done; return 1; }
clipbytes() { du -cb "$CD"/*.mp4 2>/dev/null | tail -1 | cut -f1; }
remade() { grep -c "clips: re-made" "$LOG"; }

start run1
echo "== 0. every item gets its full High clip"
for n in a b c d; do ask $n high >/dev/null; done
for _ in $(seq 1 240); do
  [ "$(fulls a b c d)" = "a:2 b:2 c:2 d:2" ] && break
  for n in a b c d; do ask $n high >/dev/null; done; sleep 0.5   # a card asks again while it waits
done
check "four full High clips" "$(fulls a b c d)" "a:2 b:2 c:2 d:2"
sleep 3 # the stand-ins' grace
HIGH_BYTES=$(clipbytes)

echo "== 1. flipping through the options settles on nothing"
before=$(ls "$CD" | sort | sha256sum)
quality low; sleep 0.3; quality mid; sleep 0.3; quality high
sleep 4
check "no clip re-made" "$(remade)" 0
check "no sweep started" "$(grep -c 'the library follows' "$LOG")" 0
check "the clip files unchanged" "$(ls "$CD" | sort | sha256sum)" "$before"

echo "== 2. down: the last choice, the asked-about item first, the space freed"
quality mid; sleep 0.3; quality low
maxtotal=0; phase=""
for _ in $(seq 1 240); do
  r=$(ask c low); [ -n "$r" ] || true    # the card on screen keeps asking while pending
  o=$(api "$U/library/ops" | jq -c '.ops[] | select(.id == "clips")' 2>/dev/null)
  if [ -n "$o" ]; then phase=$(jq -r .phase <<< "$o"); t=$(jq -r .total <<< "$o"); [ "$t" -gt "$maxtotal" ] && maxtotal=$t; fi
  [ "$(fulls a b c d)" = "a:0 b:0 c:0 d:0" ] && break
  sleep 0.5
done
check "every clip Low" "$(fulls a b c d)" "a:0 b:0 c:0 d:0"
check "the sweep followed Low only (never the Mid in between)" "$(grep -o 'the library follows [A-Za-z]*: [0-9]*' "$LOG" | tr '\n' ' ')" "the library follows low: 4 "
check "the item a card asked about went first" "$(grep 'clips: re-made' "$LOG" | head -1 | grep -o 'for [a-z]*\.mp4')" "for c.mp4"
check "GET /library/ops counted it (clips, low, 4)" "$phase $maxtotal" "low 4"
sleep 4 # the old clips' grace
check "one clip file per item" "$(for n in a b c d; do ls "$CD/$(id $n)"_*.mp4 2>/dev/null | wc -l; done | tr '\n' ' ')" "1 1 1 1 "
LOW_BYTES=$(clipbytes)
if [ "$LOW_BYTES" -lt "$HIGH_BYTES" ]; then ok "space freed: $HIGH_BYTES → $LOW_BYTES bytes"; else bad "no space freed: $HIGH_BYTES → $LOW_BYTES bytes"; fi
check "/library/ops empty once done" "$(api "$U/library/ops" | jq -c '[.ops[] | select(.id == "clips")]')" "[]"
check "the wallpapers' own files untouched" "$(sha256sum "$LIB"/imported/*/*.mp4 | sha256sum)" "$SRC_SUM"

echo "== 3. up, held while Settings shows"
hold() { api -X POST "$U/clip/sweep-hold" -d "{\"hold\":$1}" >/dev/null || bad "POST /clip/sweep-hold $1"; }
hold true
quality mid
sleep 3   # three settles, inside the lease
check "held: no sweep started" "$(grep -c 'the library follows mid' "$LOG")" 0
check "held: the clips still Low" "$(fulls a b c d)" "a:0 b:0 c:0 d:0"
hold false
waitlog 'the library follows mid' 1 3 && ok "released: the sweep started within 3 s" || bad "released: no sweep within 3 s"
waitq "a:1 b:1 c:1 d:1" 180 || true
check "every clip Mid" "$(fulls a b c d)" "a:1 b:1 c:1 d:1"

echo "== 3b. a hold nobody renews runs out"
hold true
quality low
sleep 3
check "held (lease running): no sweep started" "$(grep -c 'the library follows low' "$LOG")" 1   # 1: case 2's
waitlog 'the library follows low' 2 8 && ok "the lease ran out: the sweep started on its own" || bad "the lease ran out: no sweep"
waitq "a:0 b:0 c:0 d:0" 180 || true
check "every clip Low again" "$(fulls a b c d)" "a:0 b:0 c:0 d:0"

echo "== 4. a new choice stops the running sweep and re-targets it"
quality high
waitlog "the library follows high" 1 30 || bad "no High sweep"
waitlog "clips: re-made .* high" 1 120 || bad "no High clip made"
nlow=$(grep -c "the library follows low" "$LOG")   # the earlier cases' Low sweeps
quality low   # one done, the next running (≈ 2 s an encode, longer than the settling)
waitlog "the library follows low" $((nlow + 1)) 30 || bad "no re-target to Low"
check "the running High encode was stopped" "$(grep -c 'clips: stopping a high encode' "$LOG")" 1
waitq "a:0 b:0 c:0 d:0" 180 || true
check "every clip Low after all" "$(fulls a b c d)" "a:0 b:0 c:0 d:0"
n=$(grep -c "clips: re-made .* high" "$LOG")
if [ "$n" -lt 4 ]; then ok "the High sweep didn't run to its end ($n of 4)"; else bad "the High sweep ran to its end ($n of 4)"; fi
check "no unfinished encode left" "$(ls "$CD" | grep -c '\.tmp$')" 0

echo "== 5. a restart resumes the sweep; a waiting card goes first"
quality high
waitlog "the library follows high: 4" 2 30 || bad "no second High sweep"
waitlog "clips: re-made .* high" $((n + 1)) 120 || bad "no High clip made"
stopbe
left=$(fulls a b c d | grep -o ':[01]' | wc -l)
if [ "$left" -gt 0 ] && [ "$left" -lt 4 ]; then ok "stopped mid-sweep ($left of 4 left)"; else bad "stopped mid-sweep? $left of 4 left ($(fulls a b c d))"; fi
start run2
# the quit handed the rest to a detached worker (Web/PreviewWorker.cs), which the start stops: what it made meanwhile
# is no longer left (one finishing as the list is taken may still be in it: skipped then, never made twice)
for _ in $(seq 1 300); do grep -q "the library follows high: " "$LOG" && break; [ "$(fulls a b c d)" = "a:2 b:2 c:2 d:2" ] && break; sleep 0.1; done
resumed=$(grep -o 'the library follows high: [0-9]*' "$LOG" | head -1 | grep -o '[0-9]*$')
wmade=$(grep -c "clips: re-made .* high" "$H/.cache/liascape/previews-worker.log" 2>/dev/null)
if [ -n "$resumed" ] && [ "$resumed" -ge $((left - wmade)) ] && [ "$resumed" -le "$left" ] && [ "$resumed" -gt 0 ]; then
  ok "the start-up resumed the sweep with what was left ($resumed of $left; the quit's worker made ${wmade:-0})"
elif [ -z "$resumed" ] && [ "$wmade" -ge "$left" ] && [ "$(fulls a b c d)" = "a:2 b:2 c:2 d:2" ]; then
  ok "the quit's worker finished the sweep ($wmade of $left): nothing left to resume"
else bad "the start-up resumed ${resumed:-nothing} of $left (the quit's worker made ${wmade:-0}; $(fulls a b c d))"; fi
left=${resumed:-0}
ask e high >/dev/null   # a new card: its first full clip waits in the queue
for _ in $(seq 1 240); do [ "$(fulls a b c d)" = "a:2 b:2 c:2 d:2" ] && [ "$(fulls e)" = "e:2" ] && break; ask e high >/dev/null; sleep 0.5; done
check "every clip High after the restart" "$(fulls a b c d)" "a:2 b:2 c:2 d:2"
emade=$(grep -n "clips: made .* for e\.mp4" "$LOG" | head -1 | cut -d: -f1)
lastre=$(grep -n "clips: re-made" "$LOG" | tail -1 | cut -d: -f1)
if [ "$left" -lt 2 ]; then ok "(one item left: nothing to queue behind)"
elif [ -n "$emade" ] && [ -n "$lastre" ] && [ "$emade" -lt "$lastre" ]; then ok "the waiting card's clip went before the sweep's rest"
else bad "the waiting card's clip (line ${emade:-none}) didn't go before the sweep's last (line ${lastre:-none})"; fi
check "the wallpapers' own files still untouched" "$(sha256sum "$LIB"/imported/*/*.mp4 | sha256sum)" "$SRC_SUM"

echo "== 6. the video-loudness pass shows on the progress feed"
( for _ in $(seq 1 600); do api "$U/library/ops" | jq -r '.ops[].id' 2>/dev/null; sleep 0.05; done ) > "$T/ops-seen" &
OPSP=$!
api -X POST "$U/settings" -d '{"normalizeAudio":true}' >/dev/null || bad "POST /settings normalizeAudio"
loudf() { jq -r '.f.loudnessI // empty' "$LIB/imported/index.json"; }
for _ in $(seq 1 600); do [ -n "$(loudf)" ] && break; sleep 0.1; done
sleep 1; kill $OPSP 2>/dev/null; wait $OPSP 2>/dev/null
[ -n "$(loudf)" ] && ok "f measured ($(loudf) LUFS)" || bad "f never measured"
grep -qx "video-loudness" "$T/ops-seen" && ok "/library/ops listed video-loudness while it ran" || bad "/library/ops never listed video-loudness"
check "/library/ops dropped it once done" "$(api "$U/library/ops" | jq -c '[.ops[] | select(.id == "video-loudness")]')" "[]"
stopbe

echo "== 7. a card's own first clips: a batch shows as \"clips\" (make), one clip alone doesn't"
# copies of a: new items (their own paths) with no clip yet
for n in g h i j; do mkdir -p "$LIB/imported/$n"; cp "$(P a)" "$(P $n)"; done
start run3
ask j high >/dev/null
for _ in $(seq 1 240); do [ "$(fulls j)" = "j:2" ] && break; ask j high >/dev/null; sleep 0.5; done
check "one card: its first full clip made" "$(fulls j)" "j:2"
check "one card: no operation listed" "$(grep -c 'library-ops: clips started' "$LOG")" 0
( for _ in $(seq 1 1200); do api "$U/library/ops" | jq -c '.ops[] | select(.id == "clips") | [.done, .total, .phase]' 2>/dev/null; sleep 0.05; done ) > "$T/previews-seen" &
OPSP=$!
asks=(); for n in g h i; do ask $n high >/dev/null & asks+=($!); done; wait "${asks[@]}"
for _ in $(seq 1 240); do [ "$(fulls g h i)" = "g:2 h:2 i:2" ] && break; for n in g h i; do ask $n high >/dev/null; done; sleep 0.5; done
check "three cards: their first full clips made" "$(fulls g h i)" "g:2 h:2 i:2"
waitlog 'library-ops: clips ended' 1 5 || true
sleep 0.5; kill $OPSP 2>/dev/null; wait $OPSP 2>/dev/null
check "three cards: the operation started once" "$(grep -c 'library-ops: clips started' "$LOG")" 1
check "three cards: its phase (make)" "$(jq -rs 'map(.[2]) | unique | join(" ")' "$T/previews-seen")" make
check "three cards: its total" "$(jq -s 'map(.[1]) | max' "$T/previews-seen")" 3
check "three cards: done counted up" "$(jq -s '[.[] | .[0]] | (. == sort) and (unique | length >= 2)' "$T/previews-seen")" true
check "three cards: ended once the queue drained" "$(grep -c 'library-ops: clips ended' "$LOG")" 1
check "/library/ops dropped it" "$(api "$U/library/ops" | jq -c '[.ops[] | select(.id == "clips")]')" "[]"

echo "== 8. a quality change during the cards' batch: one operation from the batch's first clip to the sweep's last"
for n in k l m; do mkdir -p "$LIB/imported/$n"; cp "$(P a)" "$(P $n)"; done
( for _ in $(seq 1 3600); do api "$U/library/ops" | jq -r '.ops[] | select(.id == "clips") | .phase' 2>/dev/null; sleep 0.05; done ) > "$T/phases-seen" &
OPSP=$!
asks=(); for n in k l m; do ask $n high >/dev/null & asks+=($!); done; wait "${asks[@]}"
waitlog 'library-ops: clips started' 2 10 || bad "no batch to change the quality under"
quality low
ALL="a b c d e g h i j k l m"
for _ in $(seq 1 480); do
  [ "$(fulls $ALL)" = "a:0 b:0 c:0 d:0 e:0 g:0 h:0 i:0 j:0 k:0 l:0 m:0" ] && break
  for n in k l m; do ask $n low >/dev/null; done; sleep 0.5   # the cards on screen keep asking at the new quality
done
check "every clip Low, the batch's too" "$(fulls $ALL)" "a:0 b:0 c:0 d:0 e:0 g:0 h:0 i:0 j:0 k:0 l:0 m:0"
waitlog 'library-ops: clips ended' 2 10 || true
sleep 0.5; kill $OPSP 2>/dev/null; wait $OPSP 2>/dev/null
check "one operation throughout (started and ended once more)" "$(grep -c 'library-ops: clips started' "$LOG") $(grep -c 'library-ops: clips ended' "$LOG")" "2 2"
check "its phase: the batch's, then the change's" "$(uniq "$T/phases-seen" | tr '\n' ' ')" "make low "
stopbe

echo "== 9. a choice changed back within the grace: the clip re-made under the old name stays"
# Low → Mid → Low, both sweeps done inside one grace: the Low sweep re-makes n's clip under the very name the Mid sweep
# doomed (the card's box sizes both), and the Mid sweep's timer must not delete it once the grace is over
export LIASCAPE_CLIP_GRACE_MS=15000
mkdir -p "$LIB/imported/n"; cp "$(P a)" "$(P n)"
start run4
for _ in $(seq 1 240); do [ "$(fulls n)" = "n:0" ] && break; ask n low >/dev/null; sleep 0.5; done
check "n's first clip Low" "$(fulls n)" "n:0"
low0=$(basename "$(ls -t "$CD/$(id n)"_*_full.mp4 | head -1)")
quality mid
for _ in $(seq 1 240); do [ "$(fulls n)" = "n:1" ] && break; ask n mid >/dev/null; sleep 0.5; done
check "n re-made Mid (first: a card asks)" "$(fulls n)" "n:1"
quality low
for _ in $(seq 1 240); do [ "$(fulls n)" = "n:0" ] && break; ask n low >/dev/null; sleep 0.5; done
low1=$(basename "$(ls -t "$CD/$(id n)"_*_full.mp4 2>/dev/null | head -1)")
check "n re-made Low under its first Low clip's name" "$low1" "$low0"
waitq "a:0 b:0 c:0 d:0" 180 || true   # the rest of the library back to Low too
sleep 18   # every grace over: the Mid sweep's and the Low sweep's
check "after the grace: n's clip still Low" "$(fulls n)" "n:0"
check "after the grace: one clip file for n, the re-made one" "$(ls "$CD/$(id n)"_*.mp4 2>/dev/null | xargs -rn1 basename | tr '\n' ' ')" "$low0 "
stopbe

echo "== 10. every card follows a change: the page's card first, the total fixed while it scrolls"
# p..u: new items no card asks about before the change; their first clips come from the previews made ahead of their
# cards ("Not hovered" plays the video, the page reports its box), after the change, at its quality
export LIASCAPE_CLIP_GRACE_MS=2000
for n in p q r s t u; do mkdir -p "$LIB/imported/$n"; cp "$(P a)" "$(P $n)"; done
start run5
EVERY="$ALL n f p q r s t u"
ORDER=$(for n in $EVERY; do P $n; done | jq -R . | jq -sc .)
seen() { api -X POST "$U/previews/seen" -d "{\"visible\":[\"$(P "$1")\"],\"side\":null,\"order\":$ORDER,\"box\":{\"w\":400,\"h\":240}}" >/dev/null || bad "POST /previews/seen"; }
api -X POST "$U/settings" -d '{"previewNotHovered":["video","gif","image"]}' >/dev/null || bad "POST /settings previewNotHovered"
LOWS="$(for n in $ALL n; do printf '%s:0 ' $n; done)"
for _ in $(seq 1 360); do [ "$(fulls $ALL n) " = "$LOWS" ] && break; sleep 0.5; done   # case 9's sweep, resumed at the start
check "before: every clip Low, f and p..u none" "$(fulls $EVERY)" "${LOWS}f:- p:- q:- r:- s:- t:- u:-"
# g's clip the least recently played: the sweep's own order (the most recently played first) takes it last
touch -a -d '2020-01-01' "$CD/$(id g)"_*_full.mp4
( for _ in $(seq 1 6000); do api "$U/library/ops" | jq -c '.ops[] | select(.id == "clips") | [.done, .total, .phase]' 2>/dev/null; sleep 0.05; done ) > "$T/totals-seen" &
OPSP=$!
# every full-length encode of the queue (-t 300: ClipStore.CAP_SECONDS): its nice and its I/O class
# (argv[0] ffmpeg: past the nice / ionice wrappers' exec, both already set); caps-seen: its thread options (before its -i
# the decoder's, after it x264's; "any" = ffmpeg's own choice, every core) and how many threads it runs
( for _ in $(seq 1 6000); do ps -eo pid=,ni=,nlwp=,args= | awk -v cd="$CD" '$4 == "ffmpeg" && / -t 300 / && index($0, cd) {
      d = f = x = "any"; in_ = 0
      for (i = 5; i < NF; i++) { if ($i == "-i") in_ = 1; else if ($i == "-filter_threads") f = $(i + 1); else if ($i == "-threads") { if (in_) x = $(i + 1); else d = $(i + 1) } }
      print $1, $2, $3, d, f, x }' \
    | while read -r pid ni n d f x; do echo "$d $f $x" >> "$T/caps-seen"; echo "$n" >> "$T/nlwp-seen"
        io=$(ionice -p "$pid" 2>/dev/null) && echo "$ni ${io%%:*}"; done; sleep 0.2; done ) > "$T/nice-seen" &
NICEP=$!
quality high
seen g   # the page: g on screen, the Library's order, a card's box (the first: the previews ahead of the cards plan clips)
waitlog "clips: re-made" 1 60 || bad "no clip re-made"
check "the card on screen re-made first" "$(grep 'clips: re-made' "$LOG" | head -1 | grep -o 'for [a-z]*\.mp4')" "for g.mp4"
# the page scrolls: each card with no clip yet comes on screen, asks (its stand-in, its first full clip), and leaves
for n in p q r s t u; do seen $n; ask $n high >/dev/null; sleep 0.5; ask $n high >/dev/null; done
for _ in $(seq 1 600); do [ "$(fulls $EVERY | grep -o ':[^2 ]' | wc -l)" = 0 ] && break; sleep 0.5; done
check "every clip High, those no card asked about too" "$(fulls $EVERY | grep -o ':[^2 ]' | wc -l)" 0
waitlog 'library-ops: clips ended' 1 30 || true
sleep 0.5; kill $OPSP $NICEP 2>/dev/null; wait $OPSP $NICEP 2>/dev/null
NEVERY=$(echo $EVERY | wc -w)
check "the total: the whole library once ($NEVERY)" "$(jq -s 'map(.[1]) | max' "$T/totals-seen")" "$NEVERY"
check "the total never moved once it was the whole library's" \
  "$(jq -rs --argjson n "$NEVERY" '(map(.[1]) | index($n)) as $i | if $i == null then "never" else .[$i:] | map(.[1] | tostring) | unique | join(" ") end' "$T/totals-seen")" "$NEVERY"
if [ -s "$T/nice-seen" ]; then check "every queued encode at nice 19, idle I/O" "$(sort -u "$T/nice-seen" | tr '\n' ' ')" "19 idle "
else bad "no queued encode seen (proved nothing)"; fi
check "every queued encode's threads: decode, scale, x264" "$(sort -u "$T/caps-seen" 2>/dev/null | tr '\n' ' ')" "2 1 2 "
# the process itself: the caps and ffmpeg's own few threads (a demuxer, a scheduler, a muxer, …)
NL=$(sort -n "$T/nlwp-seen" 2>/dev/null | tail -1)
if [ "${NL:-0}" -lt 2 ]; then bad "no encode's threads seen (proved nothing)"
elif [ "$NL" -le 16 ]; then ok "no queued encode runs more than 16 threads (most: $NL)"; else bad "a queued encode ran $NL threads (at most 16)"; fi
stopbe

echo "== 11. the cards' width, known for the whole library: the idle shrink keeps it, a bigger card re-makes it at once"
# the width (px) of each item's newest full clip, "-" for none
fullw() { local out=""; for n in "$@"; do
  local w; w=$(ls -t "$CD/$(id "$n")"_*_full.mp4 2>/dev/null | head -1 | sed -E 's/.*_([0-9]+)_[0-2]_full\.mp4$/\1/'); out+="$n:${w:--} "; done; echo "${out% }"; }
# the items narrower than $1 px (f's source is 320 px wide: never wider)
narrower() { for n in $EVERY; do [ "$n" = f ] && continue; w=$(fullw $n | cut -d: -f2); [ "$w" = - ] || [ "$w" -lt "$1" ] && printf '%s ' $n; done; }
start run6
# the page: a card box of 400 x 240 device px, at High a clip of 640 px (600 x 360 for a 16:9 source)
box() { api -X POST "$U/previews/seen" -d "{\"visible\":[\"$(P "$1")\"],\"side\":null,\"order\":$ORDER,\"box\":{\"w\":$2,\"h\":$3}}" >/dev/null || bad "POST /previews/seen"; }
box a 400 240
sleep 2
check "before: every clip at least the cards' 640 px" "$(narrower 640)" ""
# the app goes inactive with a-d last asked at the playlist bar's box (120 x 68 at High: a 240 px clip), off screen
SHRINK=$(for n in a b c d; do P $n; done | jq -R '{path: ., w: 120, h: 68, q: "high"}' | jq -sc '{idle: true, items: .}')
api -X POST "$U/clip/shrink" -d "$SHRINK" >/dev/null || bad "POST /clip/shrink"
waitshrunk 0 || bad "the shrinks never settled"
api -X POST "$U/clip/shrink" -d '{"idle":false,"items":[]}' >/dev/null || bad "POST /clip/shrink (back)"
check "the idle shrink kept the cards' width (a-d at least 640 px)" "$(narrower 640 | grep -oE '\b[abcd]\b' | tr '\n' ' ')" ""
# back active, the page scrolls past a-d: each card asks for its clip at its box (600 x 360 at High) and leaves
made0=$(grep -c 'clips: made' "$LOG")
( for _ in $(seq 1 200); do api "$U/library/ops" | jq -c '.ops[] | select(.id == "clips") | .total' 2>/dev/null; sleep 0.05; done ) > "$T/shrink-totals" &
OPSP=$!
for n in a b c d; do box $n 400 240; api "$U/clip?path=$(jq -rn --arg p "$(P $n)" '$p|@uri')&info=1&w=600&h=360&q=high" >/dev/null; sleep 0.5; done
sleep 6; kill $OPSP 2>/dev/null; wait $OPSP 2>/dev/null
check "scrolling past a-d re-made nothing" "$(( $(grep -c 'clips: made' "$LOG") - made0 ))" 0
check "scrolling past a-d listed no clips operation" "$(sort -u "$T/shrink-totals" | tr '\n' ' ')" ""

# a bigger card (640 x 360 device px: a 960 px clip at High): every narrower clip is queued at once, the card on screen
# first, the total fixed at their count while the page scrolls past cards asking at the new box
WIDE=$(narrower 960)
NWIDE=$(echo $WIDE | wc -w)
if [ "$NWIDE" -lt 3 ]; then bad "only $NWIDE clip(s) narrower than 960 px (proved nothing)"; fi
first=$(echo $WIDE | awk '{print $NF}')
( for _ in $(seq 1 12000); do api "$U/library/ops" | jq -c '.ops[] | select(.id == "clips") | [.done, .total, .phase]' 2>/dev/null; sleep 0.05; done ) > "$T/wide-totals" &
OPSP=$!
made0=$(grep -c 'clips: made' "$LOG") ended0=$(grep -c 'library-ops: clips ended' "$LOG")
box "$first" 640 360
waitlog "clips: made 960 px" 1 120 || bad "nothing re-made for the bigger card"
check "the card on screen re-made first" "$(grep 'clips: made' "$LOG" | tail -n +$((made0 + 1)) | head -1 | grep -o 'for [a-z]*\.mp4')" "for $first.mp4"
for n in $(echo $WIDE | awk '{for (i = 1; i < NF && i <= 6; i++) print $i}'); do
  box $n 640 360; api "$U/clip?path=$(jq -rn --arg p "$(P $n)" '$p|@uri')&info=1&w=960&h=540&q=high" >/dev/null; sleep 0.5
done
for _ in $(seq 1 600); do [ -z "$(narrower 960)" ] && break; sleep 0.5; done
check "every clip at least the bigger card's 960 px" "$(narrower 960)" ""
waitlog 'library-ops: clips ended' $((ended0 + 1)) 20 || true
sleep 0.5; kill $OPSP 2>/dev/null; wait $OPSP 2>/dev/null
check "the total: the narrower clips once ($NWIDE)" "$(jq -s 'map(.[1]) | max' "$T/wide-totals")" "$NWIDE"
check "the total never moved once it was theirs" \
  "$(jq -rs --argjson n "$NWIDE" '(map(.[1]) | index($n)) as $i | if $i == null then "never" else .[$i:] | map(.[1] | tostring) | unique | join(" ") end' "$T/wide-totals")" "$NWIDE"
check "re-made once each" "$(( $(grep -c 'clips: made' "$LOG") - made0 ))" "$NWIDE"
# a new item first asked for at the playlist bar's small box: its full clip is made at the cards' width (960), not re-made
# as soon as its card shows. The previews made ahead of their cards wait (the hold file): only the bar's ask makes it.
echo "held by the test" > "$T/no-hold"
mkdir -p "$LIB/imported/v"; cp "$(P a)" "$(P v)"
for _ in $(seq 1 240); do
  [ "$(fulls v)" = "v:2" ] && break
  api "$U/clip?path=$(jq -rn --arg p "$(P v)" '$p|@uri')&info=1&w=120&h=68&q=high" >/dev/null; sleep 0.5
done
check "the bar's first ask: v's full clip at the cards' width" "$(fullw v)" "v:960"
rm -f "$T/no-hold"
stopbe

echo "== 12. a card box that grows while clips shrink, and back to a width the item had within the grace"
# a long grace: w1's 1280 px clip is still on disk when its card needs 1280 px again
export LIASCAPE_CLIP_GRACE_MS=60000
for n in w1 w2; do mkdir -p "$LIB/imported/$n"; cp "$(P a)" "$(P $n)"; done
echo "held by the test" > "$T/no-hold"   # the previews made ahead of their cards wait while this sets up
start run7
big() { api "$U/clip?path=$(jq -rn --arg p "$(P "$1")" '$p|@uri')&info=1&w=1280&h=720&q=high"; }
for _ in $(seq 1 240); do [ "$(fullw w1 w2)" = "w1:1280 w2:1280" ] && break; big w1 >/dev/null; big w2 >/dev/null; sleep 0.5; done
check "w1 and w2 at 1280 px (a big card asked)" "$(fullw w1 w2)" "w1:1280 w2:1280"
box a 400 240   # the cards: 640 px
shrinkidle() { api -X POST "$U/clip/shrink" -d "$(P "$1" | jq -R '{path: ., w: 120, h: 68, q: "high"}' | jq -sc '{idle: true, items: .}')" >/dev/null || bad "POST /clip/shrink"; }
shrinkidle w1
waitshrunk 1 || bad "w1 never shrank"
api -X POST "$U/clip/shrink" -d '{"idle":false,"items":[]}' >/dev/null
check "w1 shrank to the cards' 640 px" "$(fullw w1)" "w1:640"
# w2 shrinks while idle, and the card box grows meanwhile to need 1280 px (852 x 480 at High): the shrink is dropped
shrinkidle w2
box a 852 480
waitshrunk 0 || bad "the shrinks never settled"
api -X POST "$U/clip/shrink" -d '{"idle":false,"items":[]}' >/dev/null
check "w2 kept its 1280 px: the card box grew while it shrank" "$(fullw w2)" "w2:1280"
# the hold ends: w1, on screen, is re-made at 1280 px first, its earlier 1280 px clip still in its grace
box w1 852 480
rm -f "$T/no-hold"
for _ in $(seq 1 180); do [ "$(fullw w1)" = "w1:1280" ] && break; sleep 0.5; done
check "w1 back at 1280 px (the clip it had within the grace)" "$(fullw w1)" "w1:1280"
stopbe

echo "== 13. a shrink asked with the box and quality of before a quality change keeps the new quality"
echo "held by the test" > "$T/no-hold"
start run8
box a 400 240   # the cards: 640 px at High, 320 px at Low
check "w1 before: 1280 px at High" "$(fullw w1) $(fulls w1)" "w1:1280 w1:2"
# w1's card went off screen at Low (its box x 0.75); the clips have been re-made at High since
stale() { api -X POST "$U/clip/shrink" -d "$(P w1 | jq -R '{path: ., w: 300, h: 180, q: "low"}' | jq -sc '{idle: true, items: .}')" >/dev/null || bad "POST /clip/shrink"; }
stale
waitshrunk 1 || bad "w1 never shrank (proved nothing)"
check "w1 shrank to its card's 640 px, still High" "$(fullw w1) $(fulls w1)" "w1:640 w1:2"
# exactly twice Low's width now: nothing to shrink at its own quality
stale
waitshrunk 0 || bad "the shrinks never settled"
check "asked again: w1 stays at 640 px, High" "$(fullw w1) $(fulls w1)" "w1:640 w1:2"
check "one shrink in all" "$(grep -c 'clips: shrank' "$LOG")" 1
api -X POST "$U/clip/shrink" -d '{"idle":false,"items":[]}' >/dev/null
stopbe

echo "== 14. a start while a drive is away keeps the clips of what is on it"
mkdir -p "$T/drive/9001" "$LIB/local" "$LIB/imported/lnk" "$LIB/imported/gone"
ffmpeg -nostdin -loglevel error -y -f lavfi -i "testsrc2=size=640x360:rate=30" -t 5 -c:v libx264 -preset ultrafast -pix_fmt yuv420p "$T/drive/9001/v.mp4" \
  || bad "ffmpeg can't make the fixture"
echo '{"type":"video","file":"v.mp4","title":"on the drive"}' > "$T/drive/9001/project.json"
cp "$T/drive/9001/v.mp4" "$T/drive/lnk.mp4"; cp "$T/drive/9001/v.mp4" "$(P gone)"
ln -s "$T/drive/9001" "$LIB/local/9001"; ln -s "$T/drive/lnk.mp4" "$(P lnk)"
STEAM=$LIB/local/9001/v.mp4
vof() { api "$U/clip?path=$(jq -rn --arg p "$1" '$p|@uri')&info=1&w=300&h=180&q=high" | jq -r '[.v, .full] | join(" ")'; }
clipsof() { ls "$CD" | grep "^$(printf '%s' "$1" | sha256sum | cut -c1-24)" | tr '\n' ' '; }
start run9
steam0=$(vof "$STEAM") lnk0=$(vof "$(P lnk)") gone0=$(vof "$(P gone)")
check "each has its clip" "$(printf '%s\n' "$steam0" "$lnk0" "$gone0" | grep -c '_full true$')" 3
files0="$(clipsof "$STEAM")$(clipsof "$(P lnk)")"
stopbe
mv "$T/drive" "$T/unplugged"; rm -f "$(P gone)"
start run10
for _ in $(seq 1 100); do [ -z "$(clipsof "$(P gone)")" ] && break; sleep 0.1; done
check "the clip of the deleted file is gone (the sweep ran)" "$(clipsof "$(P gone)")" ""
sleep 1
check "the clips of what is on the drive stay" "$(clipsof "$STEAM")$(clipsof "$(P lnk)")" "$files0"
mv "$T/unplugged" "$T/drive"
check "the drive back: the same clips play" "$(vof "$STEAM") / $(vof "$(P lnk)")" "$steam0 / $lnk0"
rm -f "$T/no-hold"
stopbe

echo "== 15. what couldn't be read is asked again, what is broken isn't"
# the backend's ffprobe hangs on a file under a folder $T/hang names (one, or more with | between), its ffmpeg fails a full clip of one $T/failenc names;
# each call on a file of the library is written down
mkdir -p "$T/ff15"
for t in ffprobe ffmpeg; do printf '#!/usr/bin/env bash\necho "$*" >> "%s/%s.calls"\n' "$T" $t > "$T/ff15/$t"; chmod +x "$T/ff15/$t"; done
printf 'h=$(cat "%s/hang" 2>/dev/null); re="/($h)/"; [ -n "$h" ] && [[ "$*" =~ $re ]] && { echo $$ > "%s/hung"; exec sleep 60; }\nexec "%s" "$@"\n' "$T" "$T" "$(command -v ffprobe)" >> "$T/ff15/ffprobe"
printf 'h=$(cat "%s/failenc" 2>/dev/null); [ -n "$h" ] && [[ "$*" == *"-t 300 "*"/$h/"* ]] && exit 1\nexec "%s" "$@"\n' "$T" "$(command -v ffmpeg)" >> "$T/ff15/ffmpeg"
calls() { grep -c -- "$2" "$T/$1.calls" 2>/dev/null; }
vid() { ffmpeg -nostdin -loglevel error -y -f lavfi -i "testsrc2=size=640x360:rate=30" -t "$2" -c:v libx264 -preset ultrafast -pix_fmt yuv420p "$1" || bad "ffmpeg can't make $1"; }
for n in s1 s2 br en; do mkdir -p "$LIB/imported/$n"; done
vid "$(P s1)" 5; cp "$(P s1)" "$(P s2)"; vid "$(P en)" 12; head -c 20000 /dev/urandom > "$(P br)"
jq -c '. + {s1: {title: "s1"}, s2: {title: "s2"}, br: {title: "br"}, en: {title: "en"}}' "$LIB/imported/index.json" > "$T/idx" && cp "$T/idx" "$LIB/imported/index.json"
echo "held by the test" > "$T/no-hold"; echo s1 > "$T/hang"
P14=$PATH; export PATH=$T/ff15:$PATH LIASCAPE_CLIP_PROBE_RETRY_MS=2000
start run11
vp() { api "$U/clip?path=$(jq -rn --arg p "$(P "$1")" '$p|@uri')&info=1&w=300&h=180&q=high" | jq -r '[.v != null, .full, .pending] | join(" ")'; }
check "a size not read in time: no clip yet, ask again" "$(vp s1)" "false false true"
rm -f "$T/hang"
for _ in $(seq 1 100); do [ "$(vp s1)" = "true true false" ] && break; sleep 0.3; done
check "the disk awake again: the card has its clip" "$(vp s1)" "true true false"
for _ in $(seq 1 8); do br=$(vp br); sleep 0.5; done
check "a broken file: no clip, nothing to wait for" "$br" "false false false"
check "a broken file is probed once" "$(calls ffprobe "format=duration.*/br/")" 1
echo en > "$T/failenc"
for _ in $(seq 1 100); do vp en >/dev/null; [ "$(calls ffmpeg '-t 300 .*/en/')" -ge 1 ] && break; sleep 0.3; done
for _ in $(seq 1 8); do en=$(vp en); sleep 0.5; done
check "a clip that failed isn't tried again for the same file" "$(calls ffmpeg '-t 300 .*/en/') $en" "1 true false false"
# after a restart, neither size read in time: en has only its stand-in, s1 its full High clip
stopbe; echo 'en|s1' > "$T/hang"
start run11b
vq() { api "$U/clip?path=$(jq -rn --arg p "$(P "$1")" '$p|@uri')&info=1&w=300&h=180&q=$2" | jq -r '[.v != null, .full, .pending, .q] | map(tostring) | join(" ")'; }
vq en high > "$T/en.was" & a1=$!; vq s1 high > "$T/s1.was" & a2=$!; vq s1 "low&exact=1" > "$T/s1x.was" & a3=$!
wait $a1 $a2 $a3; rm -f "$T/hang"
check "its size not read: a card with only a stand-in asks again" "$(cat "$T/en.was")" "true false true high"
check "its size not read: a card with its full clip doesn't" "$(cat "$T/s1.was")" "true true false high"
check "its size not read: Settings' preview gets no clip of another quality" "$(cat "$T/s1x.was")" "false false true null"
for _ in $(seq 1 60); do s1x=$(vq s1 "low&exact=1" | cut -d' ' -f1,4); [ "$s1x" = "true low" ] && break; sleep 0.5; done
check "the disk awake again: Settings' preview has its own" "$s1x" "true low"
rm -f "$T/failenc"; vid "$(P en)" 13
for _ in $(seq 1 60); do en=$(vp en); [ "$en" = "true true false" ] && break; sleep 0.5; done
check "its file replaced: its clip is made" "$en" "true true false"
# the previews made ahead: s2 first (on screen), its size unreadable at first
rm -f "$T/hung"; echo s2 > "$T/hang"; rm -f "$T/no-hold"
box s2 400 240
for _ in $(seq 1 100); do [ -s "$T/hung" ] && break; sleep 0.3; done
[ -s "$T/hung" ] || bad "s2 was never looked at (proved nothing)"
for _ in $(seq 1 100); do kill -0 "$(cat "$T/hung")" 2>/dev/null || break; sleep 0.3; done   # until it is out of its time
rm -f "$T/hang"
waitlog 'previews: made .*clip.* for s2' 1 60 && ok "made ahead of its card once the disk is awake" || bad "s2 has no clip made ahead: $(grep "s2" "$LOG" | tail -2)"
check "not remembered as broken" "$(grep -c "can't make the clip of .*/s2/" "$LOG")" 0
export PATH=$P14
stopbe

echo "== 16. a start leaves the clip another process is writing"
live=$CD/$(printf live | sha256sum | cut -c1-24)_0123abcd_640_2_full.mp4.tmp; dead=${live/_640_/_320_}
echo half > "$live"; echo half > "$dead"; touch -d '1 hour ago' "$dead"
start run16
for _ in $(seq 1 100); do [ -e "$dead" ] || break; sleep 0.1; done
check "the one left behind goes, the one being written stays" "$(ls "$CD" | grep -c '_320_2_full.mp4.tmp') $(ls "$CD" | grep -c '_640_2_full.mp4.tmp')" "0 1"
rm -f "$live"
stopbe

echo "== 17. a linked file replaced at its path"
mkdir -p "$LIB/imported/keep"; cp "$T/drive/lnk.mp4" "$T/drive/keep.mp4"; ln -s "$T/drive/keep.mp4" "$(P keep)"
echo "held by the test" > "$T/no-hold"
start run12
secs() { ffprobe -v error -show_entries format=duration -of csv=p=0 "$CD/$1.mp4" 2>/dev/null | cut -d. -f1; }
was=$(vof "$(P lnk)") keep0=$(vof "$(P keep)")
check "before: the clip of the 5 s file" "$(secs "${was% *}") ${was#* }" "5 true"
# the name of a clip made when a link's own time was the whole key: sha256 of its ticks and its length
lstamp() { local t; t=$(stat -c %.9Y "$1"); printf '%s' "$(( (${t%.*} + 62135596800) * 10000000 + 10#${t#*.} / 100 ))|$(stat -c %s "$1")" | sha256sum | cut -c1-8; }
check "a link's clip keeps the name it had" "$(cut -d_ -f2 <<< "$keep0")" "$(lstamp "$(P keep)")"
vid "$T/new.mp4" 3; touch -d @978307200 "$T/new.mp4"; mv "$T/new.mp4" "$T/drive/lnk.mp4"
new=$(vof "$(P lnk)")
check "its file replaced: the clip of the new one" "$(secs "${new% *}") ${new#* }" "3 true"
check "its file's own date is untouched" "$(stat -c %Y "$T/drive/lnk.mp4")" 978307200
sleep 3   # the old clip's grace
stopbe; mv "$T/drive" "$T/unplugged"
start run13
waitlog 'clips: \|previews: ' 1 10; sleep 1
check "the drive away, after a start: both play on" "$(vof "$(P lnk)") / $(vof "$(P keep)")" "$new / $keep0"
mv "$T/unplugged" "$T/drive"
made=$(stat -c %Y.%i "$CD/${new% *}.mp4" "$CD/${keep0% *}.mp4")
check "the drive back: the same clips" "$(vof "$(P lnk)") / $(vof "$(P keep)")" "$new / $keep0"
check "none made again" "$(stat -c %Y.%i "$CD/${new% *}.mp4" "$CD/${keep0% *}.mp4")" "$made"
rm -f "$T/no-hold"
stopbe

echo "RESULT pass=$PASS fail=$FAIL"
[ $FAIL = 0 ]
