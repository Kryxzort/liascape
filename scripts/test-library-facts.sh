#!/usr/bin/env bash
# Hermetic test of what the library learns in the background (Web/LibraryFactsOps.cs): Steam's Workshop tags for the items
# auto-imported from Wallpaper Engine's folder, asked once, and every other item's frame size, bucketed into the Workshop's
# resolution tags (WorkshopTags.ResolutionTagOf) — the Library filter column's data.
# Runs in its own network namespace (`unshare -rnm` + `scripts/test-netns.sh`: loopback only, nothing can reach Steam), a temp HOME + XDG dirs and a
# private backend whose Steam servers are a fixture file (LIASCAPE_STEAM_CM_FIXTURE, Helpers/SteamWorkshopDetails.cs:
# every GetDetails request is logged with its ids).
#  1. tags: the first start asks Steam ONCE for every Workshop item without tags (one GetDetails of exactly those ids;
#     never the downloaded item that has Steam's tags already); each found item's index entry gets `tags`, an id Steam has
#     no public item for gets `tagsCheckedAt`; /library shows Steam's tags, age rating and resolution; the rest of the old
#     index.json (no new fields — it loads) is kept: titles, a volume override.
#  2. frame sizes: imported videos of 10 shapes, an image and a rotated phone video → their Workshop resolution tag in
#     /library's tags + "W x H"; a Workshop scene Steam has no item for → its project size (scene.json inside scene.pkg);
#     a Workshop video whose Steam tags carry no resolution → its file's; an item whose Steam tags carry one isn't read.
#  3. a restart asks Steam nothing and reads no file again.
#  4. a new arrival (/library/sync) → one GetDetails of only its id.
#  5. Steam unreachable (no fixture file) + a new arrival → nothing stored for it; once Steam answers, it is asked again.
#  6. a replaced file is read again.
#  7. sizes on disk: a `local/<id>` link measured at Steam's folder (not the link); an imported item with a hard link (counted
#     once) and links inside it (to a big file and a big folder outside it, to a file of its own: none followed); measured
#     once (the restart measures nothing), again after a change (6's replaced file, a new file in a subfolder: only that item);
#     GET /library only reads the cache.
#  8. an index entry this build can't read (a field of the wrong type): every other entry still reads, a field-level write
#     and the background pass keep its bytes in index.json exactly as they were, the log and /health/features name its key
#     and field (LibraryStore.ReadIndex); a delete or a trash of its item drops it, the trash's Undo puts it back byte for byte.
#     A volume, a speed, the whitelist or a choice per screen for its own item is refused (409): it isn't saved.
#     An item trashed before it has any index entry (it arrived after the background pass) comes back on Undo too.
#  9. an index.json that isn't JSON (a syntax error, a top-level array): set aside whole as index.json.bad-<time> before a
#     fresh index starts, never written over; the log and /health/features name the set-aside file. A scene-slot pick that a
#     kept entry (8) or a set-aside file (9) names stays when a scene that names it too is reset.
# 10. an index.json that can't be read for another reason than its content (an IO error): no write replaces it (a field-level
#     write, the background pass, a trash of one of its items: refused, the item stays), the log and /health/features name it.
#     One that can't be written (a full disk): a volume, a speed and "Set per screen" say so too.
# 11. a slow GET /library logs one line naming the step it spent its time in (LibraryTiming): an index file, one item's
#     folder, the unsubscribe queue and the wait for its lock, each made slow by a FIFO in place of the file; a normal answer
#     logs none.
# 12. Steam moves Wallpaper Engine to another of its libraries (fake libraries, listed in a fake libraryfolders.vdf): every
#     local/<id> link follows its item to the folder of its id there, at the next start, at a sync and live, with or without
#     filesystem events, its index entry (name, volume, speed, tags, scene picks, crash mark), the playlist bar and a preset's
#     base as they were; pointing the Wallpaper Engine folder at the new library resets no entry; an item half moved, on a
#     drive that is away, queued for unsubscribing, gone from every library, or whole where it is keeps its link; one whose old folder has lost only its
#     video follows; a link the user made to a folder of their own stays; Liascape's
#     links into a folder of any name follow when the user moves it and changes the setting; an Undo of
#     one trashed before the move brings it back whole; an item added again takes its dead link's place; an imported link to the user's own folder never follows; a followed
#     item opens and is revealed where it is now; four processes at once leave one good link each and nothing in the trash;
#     nothing in a Steam library is written; a video that is itself a link out of every library doesn't open, and a relative
#     path in libraryfolders.vdf, or as the Wallpaper Engine folder, takes no link; a video whose file is missing beside a
#     leftover scene.pkg isn't whole; an item Steam downloads into the new library while the setting names the old one stays
#     one item; an Undo tells the pages about the links it repaired, and one that can't look for them still puts the playlist
#     back.
# 13. the library's own copies stay, whatever is in Steam's folder: one kept by "Unsubscribe without deleting" while Steam is
#     closed, then a Subscribe nobody clicked, a sync, the click and a restart; a direct download beside a broken folder of
#     its id, with "Replace direct downloads with Workshop copies" saved as on (its row is hidden, its value untouched).
# Never touches ~/.config/liascape or the real library; everything it started is stopped on exit.
#
# Usage: scripts/test-library-facts.sh [--no-build]   LIASCAPE_BACKEND_DLL=<dll>: another backend build (a RED run).
#   LIASCAPE_KEEP_TMP=1 keeps the temp folder; a failed run keeps only its logs / screenshots and prints where (last line).
# Needs: dotnet (or DOTNET=…), unshare + ip (iproute2), ffmpeg, ffprobe, curl, jq, python3.
# Last line `RESULT pass=N fail=M`, exit 0 = pass.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"   # lp_tmp_done: the temp folder goes on exit; LIASCAPE_KEEP_TMP=1 keeps it
if [ -z "${LIASCAPE_FACTS_T:-}" ]; then
  . "$ROOT/scripts/test-lock.sh" # one heavy test run at a time on this machine
  BUILD=1; [ "${1:-}" = "--no-build" ] && BUILD=0
  DOTNET=${DOTNET:-$(command -v dotnet || true)}
  [ -n "$DOTNET" ] || { echo "dotnet not found — set DOTNET=/path/to/dotnet"; exit 2; }
  for t in unshare ip ffmpeg ffprobe curl jq python3 timeout; do command -v $t >/dev/null || { echo "missing: $t"; exit 2; }; done
  DLL=${LIASCAPE_BACKEND_DLL:-$ROOT/src/backend/bin/Debug/net10.0/liascape-backend.dll}
  if [ $BUILD = 1 ] && [ -z "${LIASCAPE_BACKEND_DLL:-}" ]; then
    "$DOTNET" build "$ROOT/src/backend" -nologo -v q 2>&1 | grep -E " error |Build succeeded" | sort -u
    [ ${PIPESTATUS[0]} = 0 ] || { echo "dotnet build failed"; exit 2; }
  fi
  [ -f "$DLL" ] || { echo "not built: $DLL (drop --no-build)"; exit 2; }
  T=$(lp_tmp_make liascape-facts)
  mkdir -p "$T/backend"; cp -a "$(dirname "$DLL")/." "$T/backend/" || { echo "ABORT: can't copy the backend build"; exit 2; }
  cleanup() { rc=$?; trap - EXIT INT TERM HUP; lp_tmp_done "$T" liascape-facts- "$rc"; }
  trap cleanup EXIT
  trap 'exit 130' INT TERM HUP
  # the test itself runs with no network at all (loopback only): nothing in it can reach Steam
  export DOTNET LIASCAPE_FACTS_T=$T
  timeout -k 10 600 unshare -rnm bash "$ROOT/scripts/test-netns.sh" "$T" bash "${BASH_SOURCE[0]}"
  exit $?
fi

T=$LIASCAPE_FACTS_T
DLL=$T/backend/liascape-backend.dll
BP=""
stopbe() { [ -n "$BP" ] && { kill "$BP" 2>/dev/null; for _ in $(seq 1 30); do kill -0 "$BP" 2>/dev/null || break; sleep 0.1; done; kill -9 "$BP" 2>/dev/null; }; BP=""; }
trap 'stopbe' EXIT
trap 'exit 130' INT TERM HUP
unset LD_LIBRARY_PATH WAYLAND_DISPLAY DISPLAY HYPRLAND_INSTANCE_SIGNATURE SWAYSOCK LIASCAPE_UI_DIR LIASCAPE_PORT LIASCAPE_PLAYER_SOCKET
H=$T/home
mkdir -p "$H/.config/liascape" "$H/.cache" "$H/.local/share" "$H/rt" "$H/st"
export HOME=$H XDG_CONFIG_HOME=$H/.config XDG_CACHE_HOME=$H/.cache XDG_DATA_HOME=$H/.local/share XDG_RUNTIME_DIR=$H/rt XDG_STATE_HOME=$H/st
export DBUS_SESSION_BUS_ADDRESS=unix:path=$T/no-bus LIASCAPE_SECRETS=file DOTNET_CLI_TELEMETRY_OPTOUT=1 DOTNET_NOLOGO=1
# the player: an `exit 1` stub, so no real liascape-player ever starts here
mkdir -p "$T/bin"; printf '#!/bin/sh\nexit 1\n' > "$T/bin/liascape-player"; chmod +x "$T/bin/liascape-player"
export LIASCAPE_PLAYER_BIN=$T/bin/liascape-player
export LIASCAPE_STEAM_CM_FIXTURE=$T/steam-cm.json
PASS=0; FAIL=0
ok() { echo "PASS  $1"; PASS=$((PASS + 1)); }
bad() { echo "FAIL  $1"; FAIL=$((FAIL + 1)); }
check() { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1 — got $2, want $3"; fi; }

LIB=$XDG_DATA_HOME/liascape/library
WE=$T/we/431960
mkdir -p "$WE" "$LIB/local" "$LIB/imported"
vid() { ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=blue:s=$2" -frames:v 1 -c:v libx264 -pix_fmt yuv420p "$1"; }
# a Wallpaper Engine item folder (+ its local/<id> link): $1 id, $2 type, $3 project.json tags (JSON), $4 frame size (videos), $5 "arrival" = no link
we_item() {
  mkdir -p "$WE/$1"
  if [ "$2" = video ]; then
    vid "$WE/$1/v.mp4" "$4"
    printf '{"type":"video","file":"v.mp4","title":"we-%s","contentrating":"Everyone","tags":%s}' "$1" "$3" > "$WE/$1/project.json"
  else
    printf '{"type":"scene","file":"scene.json","title":"we-%s","tags":%s}' "$1" "$3" > "$WE/$1/project.json"
    # scene.pkg (Wallpaper Engine's container: src/player/src/scene/pkg.rs) holding scene.json with a 2560 x 1440 projection
    python3 -I -c '
import struct, sys
def s(b): return struct.pack("<I", len(b)) + b
files = [(b"scene.json", b"{\"general\":{\"orthogonalprojection\":{\"width\":2560,\"height\":1440}},\"objects\":[]}"), (b"x.txt", b"hi")]
table, data = b"", b""
for n, d in files: table += s(n) + struct.pack("<II", len(data), len(d)); data += d
open(sys.argv[1], "wb").write(s(b"PKGV0019") + struct.pack("<I", len(files)) + table + data)' "$WE/$1/scene.pkg"
  fi
  [ "${5:-}" = arrival ] || ln -s "$WE/$1" "$LIB/local/$1" # an arrival: /library/sync links it
}
we_item 910000001 video '["Anime"]' 640x360          # Steam: 3840 x 2160, Everyone, Anime, Audio responsive
we_item 910000002 video '["Nature"]' 640x360         # Steam: Portrait 1080 x 1920, Mature, Nature
we_item 910000003 video '["Game"]' 640x360           # Steam: no resolution tag → its file's: Standard Definition
we_item 910000004 scene '["Abstract"]'               # Steam has no such item → its project size: 2560 x 1440
we_item 910000005 video '["Anime"]' 640x360          # a download: Steam's tags in the index already → never asked
we_item 910000008 video '["Cyberpunk"]' 640x360       # a local/<id> link with no index entry yet: its folder name is its id
# the index as an older build wrote it: none of the new fields
cat > "$LIB/local/index.json" <<'EOF'
{"910000001":{"title":"one","workshopId":"910000001","volume":40},"910000002":{"title":"two","workshopId":"910000002"},
 "910000003":{"title":"three","workshopId":"910000003"},"910000004":{"title":"four","workshopId":"910000004","isScene":true},
 "910000005":{"title":"five","workshopId":"910000005","tags":["Video","Everyone","1920 x 1080","Anime"],"trailerCheckedAt":4102444800}}
EOF
# no trailer look-up noise for the first four: they have one
for id in 910000001 910000002 910000003 910000004; do
  jq --arg id "$id" '.[$id].youtubeUrl = "https://www.youtube.com/watch?v=x"' "$LIB/local/index.json" > "$T/i.json" && mv "$T/i.json" "$LIB/local/index.json"
done
cat > "$T/steam-cm.json" <<'EOF'
{"910000001":{"tags":["Video","Everyone","3840 x 2160","Anime","Audio responsive"]},
 "910000002":{"tags":["Video","Mature","Portrait 1080 x 1920","Nature"]},
 "910000003":{"tags":["Video","Questionable","Game"]},
 "910000005":{"tags":["Video","Everyone","1920 x 1080","Anime","HDR"]},
 "910000006":{"tags":["Video","Everyone","2560 x 1440","Relaxing"]},
 "910000007":{"tags":["Video","Everyone","Ultrawide 3440 x 1440","Retro"]},
 "910000008":{"tags":["Video","Everyone","1920 x 1080","Cyberpunk"]}}
EOF
# imported (non-Workshop) items: name → frame size → the resolution tag it must get
SIZES="i4k:3840x2160:3840 x 2160|idci:4096x2160:3840 x 2160|ipad:1920x1088:1920 x 1080|iport:1080x1920:Portrait 1080 x 1920|iuw:2560x1080:Ultrawide 2560 x 1080|idual:3840x1080:Dual 3840 x 1080|itri:5760x1080:Triple 5760 x 1080|isd:320x180:Standard Definition|i1610:1920x1200:Other resolution|i720:1280x720:1280 x 720"
IDX='{}'
IFS='|' read -ra ROWS <<< "$SIZES"
for row in "${ROWS[@]}"; do
  IFS=: read -r name size _ <<< "$row"
  mkdir -p "$LIB/imported/$name"; vid "$LIB/imported/$name/$name.mp4" "$size"
  IDX=$(jq -c --arg n "$name" '.[$n] = {title: $n}' <<< "$IDX")
done
mkdir -p "$LIB/imported/irot" "$LIB/imported/ipng"
vid "$T/rot0.mp4" 1920x1080 && ffmpeg -nostdin -loglevel error -y -display_rotation 90 -i "$T/rot0.mp4" -c copy "$LIB/imported/irot/irot.mp4"
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=red:s=2560x1440" -frames:v 1 "$LIB/imported/ipng/ipng.png"
IDX=$(jq -c '.irot = {title: "irot"} | .ipng = {title: "ipng"}' <<< "$IDX")
# isz (§ 7): its video + data/a.bin (1000 bytes) + a hard link to it + links that must not be followed: to a 3 MB file and a
# folder holding one outside the item, and to its own a.bin
mkdir -p "$LIB/imported/isz/data" "$T/outside/dir"
vid "$LIB/imported/isz/isz.mp4" 320x180
head -c 1000 /dev/urandom > "$LIB/imported/isz/data/a.bin"
ln "$LIB/imported/isz/data/a.bin" "$LIB/imported/isz/data/a-hard.bin"
head -c 3000000 /dev/zero > "$T/outside/big.bin"; cp "$T/outside/big.bin" "$T/outside/dir/big2.bin"
ln -s "$T/outside/big.bin" "$LIB/imported/isz/big-link.bin"
ln -s "$T/outside/dir" "$LIB/imported/isz/dir-link"
ln -s data/a.bin "$LIB/imported/isz/a-link.bin"
IDX=$(jq -c '.isz = {title: "isz"}' <<< "$IDX")
printf '%s' "$IDX" > "$LIB/imported/index.json"
cat > "$XDG_CONFIG_HOME/liascape/settings.json" <<EOF
{"WorkshopFolder":"$WE","AutoAddWeWallpapersToLibrary":false,"AllowScenes":true,"NoAudio":true}
EOF

LOG=""
start() {   # $1 = log name
  LOG=$T/$1.log
  rm -f "$XDG_CONFIG_HOME/liascape/serve.port"
  (cd "${BECWD:-/tmp}" && exec "$DOTNET" "$DLL" serve > "$LOG" 2>&1) & BP=$!
  for _ in $(seq 1 300); do [ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] && break; kill -0 $BP 2>/dev/null || break; sleep 0.1; done
  [ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] || { bad "backend didn't start"; tail -15 "$LOG"; exit 1; }
  U=http://127.0.0.1:$(cat "$XDG_CONFIG_HOME/liascape/serve.port")
  TOKEN=$(cat "$XDG_CONFIG_HOME/liascape/serve.token")
  for _ in $(seq 1 50); do curl -sf -m 2 -H "X-Liascape-Token: $TOKEN" "$U/health" >/dev/null && break; sleep 0.1; done
}
api() { curl -sf -m 10 -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' "$@"; }
# wait for the $2-th log line matching $1 (≤ $3 s)
waitlog() { local n=${2:-1} t=${3:-60}; for _ in $(seq 1 $((t * 10))); do [ "$(grep -c -- "$1" "$LOG")" -ge "$n" ] && return 0; sleep 0.1; done; return 1; }
lib() { api "$U/library"; }
item() { lib | jq -c --arg k "$1" '[.[] | select(.videoPath | contains("/" + $k + "/") or endswith("/" + $k))][0]'; }
tags() { item "$1" | jq -c '.tags'; }
asks() { grep -c "steam-cm: GetDetails" "$LOG"; }
# the scene 910000004 names the picks $1 and $2 (its entry written as another process would, under the index's lock) and is
# reset, which deletes the copies nothing else names → which of the two are left
pick() { mkdir -p "$SF/$1"; echo pic > "$SF/$1/p.png"; }
reset4() {
  local f=$LIB/local/index.json
  flock "$f.lock" sh -c 'jq --arg a "$2/$3/p.png" --arg b "$2/$4/p.png" ".[\"910000004\"].sceneProps = {a: \$a, b: \$b}" "$1" > "$1.t" && mv "$1.t" "$1"' _ "$f" "$SF" "$1" "$2"
  [ "$(idx local 910000004 '.sceneProps | length')" = 2 ] || bad "910000004 names no picks: proved nothing"
  api -X POST "$U/library/scene-props" -d "$(jq -nc --arg p "$LIB/local/910000004" '{path: $p, reset: true}')" >/dev/null || bad "POST /library/scene-props reset"
  local d; for d in "$1" "$2"; do [ -d "$SF/$d" ] && echo kept || echo deleted; done | paste -sd' '
}
idx() { jq -c --arg k "$2" ".[\$k]$3" "$LIB/$1/index.json"; }

echo "== 1. Steam's tags, asked once"
start run1
# the pass is over once the frame sizes are read (the last step)
waitlog "library-facts: frame sizes of" 1 90 || bad "the first pass didn't finish in 90 s"
check "one GetDetails request" "$(asks)" 1
check "…of exactly the five untagged Workshop items" "$(grep -o 'fixture: [0-9,]*' "$LOG" | head -1 | tr ',' '\n' | sed 's/fixture: //' | sort | tr '\n' ' ')" "910000001 910000002 910000003 910000004 910000008 "
check "910000001's index entry: Steam's tags" "$(idx local 910000001 .tags)" '["Video","Everyone","3840 x 2160","Anime","Audio responsive"]'
check "…its volume override and title kept" "$(idx local 910000001 '| [.volume, .title]')" '[40,"one"]'
check "910000004 (no such item on Steam): tagsCheckedAt, no tags" "$(idx local 910000004 '| [(.tagsCheckedAt | type), .tags]')" '["number",null]'
check "910000005 (a download) keeps its own tags, never asked" "$(idx local 910000005 .tags)" '["Video","Everyone","1920 x 1080","Anime"]'
check "910000008 (a link with no index entry) gets one, with Steam's tags" "$(idx local 910000008 .tags)" '["Video","Everyone","1920 x 1080","Cyberpunk"]'
check "/library: 910000001's tags" "$(tags 910000001)" '["Video","Everyone","3840 x 2160","Anime","Audio responsive"]'
check "…its age rating and resolution from them" "$(item 910000001 | jq -c '[.ageRating, .resolution]')" '["Everyone","3840 x 2160"]'
check "/library: 910000002 (Portrait, Mature)" "$(item 910000002 | jq -c '[.ageRating, .resolution, (.tags | index("Portrait 1080 x 1920") != null)]')" '["Mature","Portrait 1080 x 1920",true]'

echo "== 2. frame sizes"
for row in "${ROWS[@]}"; do
  IFS=: read -r name size want <<< "$row"
  check "$name ($size) → $want" "$(item "$name" | jq -c --arg w "$want" '[(.tags // [] | index($w) != null), .resolution]')" "[true,\"${size/x/ x }\"]"
done
check "irot (1920x1080 shown rotated 90°) → Portrait 1080 x 1920" "$(item irot | jq -c '[(.tags // [] | index("Portrait 1080 x 1920") != null), .resolution]')" '[true,"1080 x 1920"]'
check "ipng (a 2560x1440 image) → 2560 x 1440" "$(item ipng | jq -c '[(.tags // [] | index("2560 x 1440") != null), .resolution]')" '[true,"2560 x 1440"]'
check "910000003 (Steam: no resolution) → its file's: Standard Definition" "$(item 910000003 | jq -c '[(.tags | index("Standard Definition") != null), .resolution, (.tags | index("Game") != null)]')" '[true,"640 x 360",true]'
check "910000004 (a scene, not on Steam) → its project size, project.json's genre kept" "$(item 910000004 | jq -c '[.tags, .resolution]')" '[["Abstract","2560 x 1440"],"2560 x 1440"]'
check "items with Steam's resolution aren't read" "$(jq -c '[.["910000001","910000002","910000005"].frameSize]' "$LIB/local/index.json")" '[null,null,null]'
check "the frame size cached with its file state" "$(idx imported i4k '| [.frameSize, (.frameSizeOf | test("^[0-9]+:[0-9]+$"))]')" '["3840 x 2160",true]'
stopbe

echo "== 3. a restart asks nothing, reads nothing"
start run2
sleep 6
check "no GetDetails request" "$(asks)" 0
check "no file read" "$(grep -c 'library-facts: frame sizes of' "$LOG")" 0
check "no size on disk measured" "$(grep -c 'library-facts: sizes on disk of' "$LOG")" 0
check "/library still has 910000001's tags" "$(tags 910000001)" '["Video","Everyone","3840 x 2160","Anime","Audio responsive"]'

echo "== 4. a new arrival"
we_item 910000006 video '["Relaxing"]' 640x360 arrival
api -X POST "$U/library/sync" -d '{}' >/dev/null || bad "POST /library/sync"
waitlog "steam-cm: GetDetails" 1 30 || bad "no request for the new arrival"
check "one request, of only its id" "$(grep -o 'GetDetails of [0-9]* id(s).*' "$LOG" | sed 's/, in [0-9]* ms//')" "GetDetails of 1 id(s) — 1 found (fixture: 910000006)"
for _ in $(seq 1 50); do [ "$(idx local 910000006 .tags)" != null ] && break; sleep 0.1; done
check "its tags saved" "$(idx local 910000006 .tags)" '["Video","Everyone","2560 x 1440","Relaxing"]'

echo "== 5. Steam unreachable"
mv "$T/steam-cm.json" "$T/steam-cm.off"
we_item 910000007 video '["Retro"]' 640x360 arrival
n=$(grep -c 'library-facts: frame sizes of' "$LOG")
api -X POST "$U/library/sync" -d '{}' >/dev/null || bad "POST /library/sync"
waitlog "GetDetails of 1 id(s) — no answer" 1 30 || bad "no (failed) request for 910000007"
# its trailer falls to page reading, which fails here (no network), then its file is read
waitlog "library-facts: frame sizes of" $((n + 1)) 60 || bad "the pass didn't finish"
check "nothing stored for it (no tags, no tagsCheckedAt)" "$(idx local 910000007 '| [.tags, .tagsCheckedAt]')" '[null,null]'
check "…its file's size meanwhile" "$(item 910000007 | jq -c '.resolution')" '"640 x 360"'
mv "$T/steam-cm.off" "$T/steam-cm.json"
api -X POST "$U/library/sync" -d '{}' >/dev/null || bad "POST /library/sync"
waitlog "fixture: 910000007" 1 30 || bad "910000007 not asked again once Steam answers"
for _ in $(seq 1 50); do [ "$(idx local 910000007 .tags)" != null ] && break; sleep 0.1; done
check "…then its tags saved" "$(idx local 910000007 .tags)" '["Video","Everyone","Ultrawide 3440 x 1440","Retro"]'
check "…and Steam's resolution shown, not the file's" "$(item 910000007 | jq -c '[.resolution, (.tags | index("Standard Definition"))]')" '["Ultrawide 3440 x 1440",null]'

echo "== 6. a replaced file is read again"
vid "$T/new.mp4" 1280x720 && mv "$T/new.mp4" "$LIB/imported/isd/isd.mp4"
n=$(grep -c 'library-facts: frame sizes of' "$LOG")
api -X POST "$U/library/sync" -d '{}' >/dev/null || bad "POST /library/sync"
waitlog "library-facts: frame sizes of" $((n + 1)) 30 || bad "the replaced file wasn't read again"
check "isd → 1280 x 720 now" "$(item isd | jq -c '[(.tags | index("1280 x 720") != null), (.tags | index("Standard Definition")), .resolution]')" '[true,null,"1280 x 720"]'

echo "== 7. sizes on disk"
bytes() { find "$@" -type f -printf '%s\n' | awk '{ s += $1 } END { print s + 0 }'; } # find never follows a link
check "910000001 (a local/<id> link): Steam's folder's bytes" "$(item 910000001 | jq .diskBytes)" "$(bytes "$WE/910000001")"
check "isz: its video + a.bin once (hard link, links to outside and to itself not followed)" "$(item isz | jq .diskBytes)" "$(( $(stat -c %s "$LIB/imported/isz/isz.mp4") + 1000 ))"
check "…cached with its folder's real path and state" "$(jq -c --arg p "$LIB/imported/isz|" '.isz.diskBytesOf | startswith($p)' "$LIB/imported/index.json")" true
check "910000001's cache names Steam's folder" "$(jq -c --arg p "$WE/910000001|" '.["910000001"].diskBytesOf | startswith($p)' "$LIB/local/index.json")" true
# a new file in a subfolder: GET /library still answers the cached number (nothing measured on a request) until a pass
old=$(item isz | jq .diskBytes); [[ $old =~ ^[0-9]+$ ]] || { bad "isz has no size to compare with"; old=0; }
head -c 5000 /dev/zero > "$LIB/imported/isz/data/new.bin"
check "a new file: /library still says the cached size" "$(item isz | jq .diskBytes)" "$old"
n=$(grep -c 'library-facts: sizes on disk of' "$LOG")
api -X POST "$U/library/sync" -d '{}' >/dev/null || bad "POST /library/sync"
waitlog "library-facts: sizes on disk of" $((n + 1)) 30 || bad "the changed folder wasn't measured again"
check "…the next pass measures it again (+5000)" "$(item isz | jq .diskBytes)" "$((old + 5000))"
check "…and only it" "$(grep 'library-facts: sizes on disk of' "$LOG" | tail -1 | grep -o 'of [0-9]* item')" "of 1 item"
check "isd: measured again after 6's replaced file" "$(item isd | jq .diskBytes)" "$(bytes "$LIB/imported/isd")"
check "every item has its size" "$(lib | jq '[.[] | select(.diskBytes == null)] | length')" 0
stopbe

echo "== 8. an index entry this build can't read"
# ibad: an imported item whose entry has a field of the wrong type (an ISO date where addedAt holds Unix seconds), in a
# shape no serializer writes (its spacing, a field this build doesn't know): its bytes must survive every write as they are
# its scene-slot pick (a folder in scene-files) stays while the entry does: a release of the copy reads kept entries too
SF=$XDG_DATA_HOME/liascape/scene-files
BADRAW='{"title":"ibad",  "addedAt":"2026-01-01T00:00:00Z","futureField":[1, 2],"sceneProps":{"tex":"'"$SF"'/aaaaaaaaaaa1/p.png"}}'
pick aaaaaaaaaaa1; pick aaaaaaaaaaa0
BADRAW2='{"addedAt": true, "sceneProps": {"tex": "'"$SF"'/ccccccccccc1/p.png"}}'
pick ccccccccccc1
mkdir -p "$LIB/imported/ibad" "$LIB/imported/ibad2"; vid "$LIB/imported/ibad/ibad.mp4" 320x180; vid "$LIB/imported/ibad2/ibad2.mp4" 320x180
jq '.i720.volume = 55' "$LIB/imported/index.json" > "$T/i.json" && mv "$T/i.json" "$LIB/imported/index.json"
python3 -I -c '
import sys
p, raw, raw2 = sys.argv[1], sys.argv[2], sys.argv[3]
s = open(p).read(); i = s.index("{")
open(p, "w").write(s[:i + 1] + "\n  \"ibad\": " + raw + ",\n  \"ibad2\": " + raw2 + "," + s[i + 1:])' "$LIB/imported/index.json" "$BADRAW" "$BADRAW2"
start run8
check "a scene reset: the pick a kept entry names too stays, the one only it named goes" "$(reset4 aaaaaaaaaaa1 aaaaaaaaaaa0)" "kept deleted"
check "the other entries still read: i720's volume override" "$(item i720 | jq -c .volumeOverride)" 55
check "…i4k's frame size" "$(item i4k | jq -c .resolution)" '"3840 x 2160"'
api -X POST "$U/library/volume" -d "$(jq -nc --arg p "$(item i4k | jq -r .videoPath)" '{path: $p, intValue: 30}')" >/dev/null || bad "POST /library/volume"
check "a field-level write after it lands: i4k's volume" "$(idx imported i4k .volume)" 30
check "…the other entries kept: i720's volume" "$(idx imported i720 .volume)" 55
check "…and the bad entry's bytes are as they were" "$(grep -cF "\"ibad\": $BADRAW" "$LIB/imported/index.json")" 1
code8() { curl -s -o /dev/null -w '%{http_code}' -m 10 -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' -X POST "$U/library/$1" -d "$(jq -nc --arg p "$(item ibad | jq -r .videoPath)" --argjson v "$2" '{path: $p} + $v')"; }
check "a volume, a speed, the whitelist and a choice per screen of the bad entry's own item: refused, as none is saved" \
  "$(code8 volume '{"intValue":30}') $(code8 speed '{"doubleValue":1.5}') $(code8 whitelist '{"value":true}') $(code8 per-screen '{"on":true}')" "409 409 409 409"
check "…and its bytes are still as they were" "$(grep -cF "\"ibad\": $BADRAW" "$LIB/imported/index.json")" 1
# the background pass at start writes this index too (ibad's own frame size and size on disk: it has none it can read)
waitlog "library-facts: sizes on disk of" 1 60 || bad "the pass didn't finish"
check "…after the background pass's writes too" "$(grep -cF "\"ibad\": $BADRAW" "$LIB/imported/index.json")" 1
check "the log names its key and field, once" "$(grep -c 'imported/index.json: entry "ibad" skipped.*"addedAt"' "$LOG")" 1
check "feature health names it" "$(api "$U/health/features" | jq -c '[.features[] | select(.id == "library-index") | [.ok, (.reason // "" | contains("ibad") and contains("addedAt"))]][0]')" '[false,true]'
# the user deletes or trashes the item: its kept entry goes with it, no ghost left for a later item with that key
api -X POST "$U/library/delete" -d "$(item ibad)" >/dev/null || bad "POST /library/delete"
check "a delete drops the kept entry" "$(jq -c 'has("ibad")' "$LIB/imported/index.json")" false
api -X POST "$U/library/trash" -d "$(jq -nc --argjson i "$(item ibad2)" '{items: [$i]}')" >/dev/null || bad "POST /library/trash"
check "a trash drops the kept entry" "$(jq -c 'has("ibad2")' "$LIB/imported/index.json")" false
# a release meanwhile keeps the pick its saved entry names, for the Undo
pick ccccccccccc0
check "…a scene reset while it's in the trash: its pick stays" "$(reset4 ccccccccccc1 ccccccccccc0)" "kept deleted"
# its Undo brings the item back with the kept entry byte for byte (the trash saved it as it was); trashed again after
api -X POST "$U/library/undo" >/dev/null || bad "POST /library/undo"
check "…Undo brings its folder back" "$([ -f "$LIB/imported/ibad2/ibad2.mp4" ] && echo back || echo gone)" back
check "…and its kept entry, byte for byte" "$(grep -cF "\"ibad2\": $BADRAW2" "$LIB/imported/index.json")" 1
api -X POST "$U/library/trash" -d "$(jq -nc --argjson i "$(item ibad2)" '{items: [$i]}')" >/dev/null || bad "POST /library/trash (again)"
check "…trashed again, the kept entry goes" "$(jq -c 'has("ibad2")' "$LIB/imported/index.json")" false
check "…the other entries kept: i4k's volume" "$(idx imported i4k .volume)" 30
check "…and feature health names neither any more" "$(api "$U/health/features" | jq -c '[.features[] | select(.id == "library-index") | .ok][0]')" true
# inew arrives after the background pass, so it has no index entry yet: its trash saves a record with no details, and Undo
# brings its folder back (else nothing names it in the trash, and the purge takes its files for good)
mkdir -p "$LIB/imported/inew"; vid "$LIB/imported/inew/inew.mp4" 320x180
[ "$(idx imported inew "")" = null ] && [ "$(item inew)" != null ] || bad "inew has an index entry already, or isn't listed: proved nothing"
api -X POST "$U/library/trash" -d "$(jq -nc --argjson i "$(item inew)" '{items: [$i]}')" >/dev/null || bad "POST /library/trash (inew)"
check "an item with no index entry trashed: its folder goes" "$([ -e "$LIB/imported/inew" ] && echo there || echo gone)" gone
api -X POST "$U/library/undo" >/dev/null || bad "POST /library/undo (inew)"
check "…Undo brings its folder back" "$([ -f "$LIB/imported/inew/inew.mp4" ] && echo back || echo gone)" back
stopbe

echo "== 9. an index.json that isn't JSON"
# a hand edit's missing comma (imported), a top-level array (local), a bare null (wallhaven; only a missing file is no index
# yet): never written over; set aside whole before a fresh index starts, and named
printf '{"i4k": {"title": "i4k" "volume": 30, "sceneProps": {"tex": "%s/bbbbbbbbbbb1/p.png"}}}\n' "$SF" > "$LIB/imported/index.json"; cp "$LIB/imported/index.json" "$T/broken-imported.json"
printf '[{"title": "one"}]\n' > "$LIB/local/index.json"; cp "$LIB/local/index.json" "$T/broken-local.json"
mkdir -p "$LIB/wallhaven/wnull"; vid "$LIB/wallhaven/wnull/wnull.mp4" 320x180
printf 'null\n' > "$LIB/wallhaven/index.json"; cp "$LIB/wallhaven/index.json" "$T/broken-wallhaven.json"
start run9
api -X POST "$U/library/volume" -d "$(jq -nc --arg p "$(item i720 | jq -r .videoPath)" '{path: $p, intValue: 45}')" >/dev/null || bad "POST /library/volume"
api -X POST "$U/library/volume" -d "$(jq -nc --arg p "$(item wnull | jq -r .videoPath)" '{path: $p, intValue: 45}')" >/dev/null || bad "POST /library/volume (wnull)"
waitlog "library-facts: sizes on disk of" 1 60 || bad "the pass didn't finish"
for src in imported local wallhaven; do
  aside=$(ls "$LIB/$src"/index.json.bad-* 2>/dev/null)
  check "$src: the file set aside once" "$(printf '%s' "$aside" | grep -c .)" 1
  check "…its bytes as they were" "$(cmp -s "$aside" "$T/broken-$src.json" 2>/dev/null && echo same || echo changed)" same
  check "…a fresh index in its place" "$(jq -c 'type' "$LIB/$src/index.json" 2>/dev/null)" '"object"'
  check "…the log names it" "$(grep -c "library: $src/index.json isn't JSON.*index.json.bad-" "$LOG")" 1
done
check "the write after it lands: i720's volume" "$(idx imported i720 .volume)" 45
check "feature health names the set-aside files" "$(api "$U/health/features" | jq -c '[.features[] | select(.id == "library-index") | [.ok, (.reason // "" | contains("imported/index.json.bad-") and contains("local/index.json.bad-"))]][0]')" '[false,true]'
stopbe
# a pick the set-aside file names stays when a scene that names it too is reset: put back fixed, its entry needs it
pick bbbbbbbbbbb1; pick bbbbbbbbbbb0
start run9b
check "the pick a set-aside index names stays" "$(reset4 bbbbbbbbbbb1 bbbbbbbbbbb0)" "kept deleted"
stopbe

echo "== 10. an index.json that can't be read"
# a read error from the disk, or a file the backend isn't allowed to read: this suite runs as its namespace's root, where
# no permission stops a read, so index.json is a link to /proc/self/mem, whose read fails with EIO for anyone (its first
# page is never mapped). A write must never take it for an empty index: one that did put its own entry over the file.
mkdir -p "$LIB/motionbgs/mio" "$LIB/motionbgs/mio2"; vid "$LIB/motionbgs/mio/mio.mp4" 320x180; vid "$LIB/motionbgs/mio2/mio2.mp4" 320x180
ln -s /proc/self/mem "$LIB/motionbgs/index.json"
unread() { [ -L "$LIB/motionbgs/index.json" ] && readlink "$LIB/motionbgs/index.json" || echo "replaced by a $(stat -c %F "$LIB/motionbgs/index.json" 2>/dev/null)"; }
# and a source on a disk of its own, to fill up below
FD=$LIB/desktophut; mkdir -p "$FD"; mount -t tmpfs -o size=4m tmpfs "$FD" || { bad "no disk of its own for desktophut"; exit 1; } # the fill below would take the real one
mkdir "$FD/full"; vid "$FD/full/full.mp4" 320x180
start run10
[ "$(item mio)" != null ] || bad "mio isn't listed: proved nothing"
code=$(curl -s -o /dev/null -w '%{http_code}' -m 10 -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' -X POST "$U/library/volume" -d "$(jq -nc --arg p "$(item mio | jq -r .videoPath)" '{path: $p, intValue: 45}')")
check "a field-level write is refused: the request says so" "$code" 409
check "…and index.json is left as it was" "$(unread)" /proc/self/mem
waitlog "library-facts: sizes on disk of" 1 60 || bad "the pass didn't finish"
check "…after the background pass's writes too" "$(unread)" /proc/self/mem
check "the log says why, and that nothing is written" "$(grep -c "library: motionbgs/index.json can.t be read (.*).*nothing is written to it" "$LOG" | awk '{print ($1 > 0)}')" 1
check "…once per reason, not once per write" "$(grep -c "library: motionbgs/index.json can't be read" "$LOG")" 1
check "feature health names it" "$(api "$U/health/features" | jq -c '[.features[] | select(.id == "library-index") | [.ok, (.reason // "" | contains("motionbgs/index.json can'"'"'t be read"))]][0]')" '[false,true]'
r=$(api -X POST "$U/library/trash" -d "$(jq -nc --argjson i "$(item mio2)" '{items: [$i]}')") || bad "POST /library/trash (mio2)"
check "a trash of one of its items is refused: failed names it" "$(jq -c '[.failed[].videoPath | endswith("/mio2/mio2.mp4")]' <<< "$r")" '[true]'
check "…the item stays in the library" "$([ -f "$LIB/motionbgs/mio2/mio2.mp4" ] && echo there || echo gone)" there
check "…and index.json is left as it was" "$(unread)" /proc/self/mem
FV=$(item full | jq -r .videoPath)
full() { curl -s -o /dev/null -w '%{http_code}' -m 10 -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' -X POST "$U/library/$1" -d "$(jq -nc --arg p "$FV" --argjson v "$2" '{path: $p} + $v')"; }
own() { jq -c '.full | [.volume, .speed, has("screens")]' "$FD/index.json"; }
check "a disk with room: a volume is saved" "$(full volume '{"intValue":45}') $(own)" "200 [45,null,false]"
dd if=/dev/zero of="$FD/.fill" bs=4k 2>/dev/null
( echo x > "$FD/.room" ) 2>/dev/null && [ -s "$FD/.room" ] && bad "the disk still has room: proved nothing"
check "a full disk: a volume, a speed and a choice per screen that couldn't be saved say so" \
  "$(full volume '{"intValue":30}') $(full speed '{"doubleValue":1.5}') $(full per-screen '{"on":true}') $(own)" "409 409 409 [45,null,false]"
rm -f "$FD/.fill" "$FD/.room"
check "…room again: saved" "$(full volume '{"intValue":30}') $(own)" "200 [30,null,false]"
stopbe
umount "$FD" || bad "desktophut's disk stays mounted"

echo "== 11. a slow GET /library names its step in the log"
rm -rf "$LIB/motionbgs"   # § 10's unreadable index is retried on every read
start run11
sleep 6   # the background pass at start reads the same files
slows() { grep -c '^/library: ' "$LOG"; }
# "<step>" of the $1-th slow line that took the longest (its [slowest …] note left out)
top() { grep '^/library: ' "$LOG" | sed -n "$1p" | sed 's/^[^(]*(//; s/ \[[^]]*\]//; s/)$//' | tr ',' '\n' | sed -E 's/^ *(.*) ([0-9]+)$/\2 \1/' | sort -n | tail -1 | cut -d' ' -f2-; }
# $1 becomes a FIFO that gives its readers $2's bytes, the first after 1.5 s; unslow puts $2 back
FP=""
slow() {
  rm -f "$1"; mkfifo "$1"
  python3 -I -c '
import sys, time
data = open(sys.argv[1], "rb").read()
time.sleep(1.5)
while True:
    with open(sys.argv[2], "wb") as f: f.write(data)
    time.sleep(0.2)' "$2" "$1" & FP=$!
}
unslow() { kill "$FP" 2>/dev/null; wait "$FP" 2>/dev/null; FP=""; rm -f "$1"; cp "$2" "$1"; }
trap '[ -n "$FP" ] && kill "$FP" 2>/dev/null; stopbe' EXIT
warm() { for _ in 1 2 3; do [ "$(lib | jq length)" -gt 10 ] || bad "$1: the library isn't listed: proved nothing"; done; }

warm before; check "three normal answers log nothing" "$(slows)" 0

cp "$LIB/imported/index.json" "$T/imported-index.json"
slow "$LIB/imported/index.json" "$T/imported-index.json"
check "an index file slow to read: the answer is whole" "$(lib | jq -c '[.[] | select(.videoPath | endswith("/i4k/i4k.mp4")) | .title]')" '["i4k"]'
unslow "$LIB/imported/index.json" "$T/imported-index.json"
check "…one line" "$(slows)" 1
check "…naming the index files" "$(top 1)" "index files"

cp "$WE/910000001/project.json" "$T/project.json"
slow "$WE/910000001/project.json" "$T/project.json"
lib >/dev/null || bad "/library with a slow item folder"
unslow "$WE/910000001/project.json" "$T/project.json"
check "one item's folder slow to read: one more line" "$(slows)" 2
check "…naming the item folders" "$(top 2)" "item folders"
check "…and which item" "$(grep '^/library: ' "$LOG" | sed -n 2p | grep -o 'slowest [^ ]*')" "slowest local/910000001"

UNSUB=$XDG_CONFIG_HOME/liascape/workshop_unsub.json
echo '{"Pending":[],"Blocked":[]}' > "$T/unsub.json"
slow "$UNSUB" "$T/unsub.json"
lib >/dev/null & r1=$!
sleep 0.4; lib >/dev/null & r2=$!   # the first holds the queue's lock while it reads
wait "$r1" || bad "/library with a slow unsubscribe queue"; wait "$r2" || bad "/library behind the queue's lock"
unslow "$UNSUB" "$T/unsub.json"
check "the unsubscribe queue slow to read, a second request behind its lock: two more lines" "$(slows)" 4
check "…naming the queue, and the wait for it" "$( { top 3; top 4; } | sort | paste -sd'|')" "unsubscribe queue|waiting for the unsubscribe queue"

warm after; check "normal answers again: nothing more" "$(slows)" 4
grep '^/library: ' "$LOG" | sed 's/^/     /'
stopbe

echo "== 12. Steam moves Wallpaper Engine to another library"
mv "$LIB" "$T/library-11"; mkdir -p "$LIB/local" "$LIB/imported"
printf '#!/bin/sh\nfor a; do printf "%%s|" "$a"; done >> %s\n' "'$T/opened'" > "$T/bin/xdg-open"
printf '#!/bin/sh\nexit 1\n' > "$T/bin/dbus-send"; chmod +x "$T/bin/xdg-open" "$T/bin/dbus-send"; export PATH=$T/bin:$PATH
IN=steamapps/workshop/content/431960
A=$T/steam-a/$IN; B=$T/steam-b/$IN; C=$T/steam-c/$IN   # C: a drive that comes and goes
mkdir -p "$A" "$B" "$C" "$H/.local/share/Steam/steamapps"
printf '"libraryfolders"\n{\n\t"0"\n\t{\n\t\t"path"\t\t"%s"\n\t}\n\t"1"\n\t{\n\t\t"path"\t\t"%s"\n\t}\n\t"2"\n\t{\n\t\t"path"\t\t"%s"\n\t}\n}\n' \
  "$T/steam-a" "$T/steam-b" "$T/steam-c" > "$H/.local/share/Steam/steamapps/libraryfolders.vdf"
# …and a relative path, which Steam never writes: it names no library, though the backend's working directory has that folder
BECWD=$T/cwd; D=$BECWD/steam-rel/$IN; mkdir -p "$D"
printf '"libraryfolders"\n{\n\t"3"\n\t{\n\t\t"path"\t\t"steam-rel"\n\t}\n}\n' >> "$H/.local/share/Steam/steamapps/libraryfolders.vdf"
WE=$A
V=920000001 S=920000002 GONE=920000003 BOTH=920000004 HALF=920000005 BLOCKED=920000007 P=920000008
for i in $V $GONE $BOTH $HALF $BLOCKED; do we_item $i video '["Anime"]' 320x180; done
we_item $S scene '["Abstract"]'
mkdir -p "$A/$P"; printf '{"dependency":"%s","preset":{"rate":1},"title":"we-%s"}' $S $P > "$A/$P/project.json"; ln -s "$A/$P" "$LIB/local/$P"
# REL's folder is only in the relative one, INREL's link points there; LINKED's video is itself a link out of every library
REL=920000011 INREL=920000012 LINKED=920000013
WE=$D; for i in $REL $INREL; do we_item $i video '["Anime"]' 320x180; done; ln -sfn "$A/$REL" "$LIB/local/$REL"
WE=$A; we_item $LINKED video '["Anime"]' 320x180; mkdir -p "$T/elsewhere"
mv "$A/$LINKED/v.mp4" "$T/elsewhere/o.mp4"; ln -s "$T/elsewhere/o.mp4" "$A/$LINKED/v.mp4"
WE=$C; AWAY=920000006; we_item $AWAY video '["Anime"]' 320x180
cp -a "$A/$BOTH" "$B/$BOTH"
# the user's own folder, linked by a folder import, and a Workshop item of the same id in a Steam library
OWN=920000010; mkdir -p "$T/mine/$OWN"; WE=$B; we_item $OWN video '["Anime"]' 320x180 arrival; cp -a "$B/$OWN/." "$T/mine/$OWN/"
ln -s "$T/mine/$OWN" "$LIB/imported/mine"
printf '{"mine":{"title":"mine","workshopId":"%s","sourceUrl":"import:%s","volume":12}}' $OWN "$T/mine/$OWN" > "$LIB/imported/index.json"
# links the user made in local/, named like Workshop items Steam has too: one to a drive that is away, one to a folder with only a
# video in it. LEFT: the move leaves its project.json behind in the old library, without the video
MINE=920000016 MINE2=920000017 LEFT=920000018
for i in $MINE $MINE2; do we_item $i video '["Anime"]' 320x180; done
mkdir -p "$T/mine/$MINE2"; vid "$T/mine/$MINE2/$MINE2.mp4" 320x180
for i in $MINE $MINE2; do ln -sfn "$T/mine/$i" "$LIB/local/$i"; done
WE=$A; we_item $LEFT video '["Anime"]' 320x180
PICK=$SF/ddddddddddd1; pick ddddddddddd1
jq -n --arg pick "$PICK/p.png" --arg s $S --arg v $V '
  def e(t): {title: t, tags: ["Video", "Everyone", "1920 x 1080", "Anime"], trailerCheckedAt: 4102444800};
  reduce ("920000003", "920000004", "920000005", "920000006", "920000007", "920000008", "920000011", "920000012", "920000013", "920000016", "920000017", "920000018") as $k ({}; .[$k] = e("named-" + $k) + {workshopId: $k, volume: 33})
  | .[$v] = e("My name") + {workshopId: $v, volume: 40, speed: 1.25, whitelist: true, addedAt: 1700000000}
  | .[$s] = e("My scene") + {workshopId: $s, isScene: true, crashed: true, sceneProps: {tex: $pick}}
  | .["920000008"].isScene = true' > "$LIB/local/index.json"
echo "{\"Pending\":[],\"Blocked\":[\"$BLOCKED\"]}" > "$UNSUB"
jq -n --arg l "$LIB/local" '{VideoPaths: [$l + "/920000001/v.mp4", $l + "/920000002", $l + "/920000003/v.mp4"]}' > "$XDG_CONFIG_HOME/liascape/playlist_state.json"
wefolder() { printf '{"WorkshopFolder":"%s","AutoAddWeWallpapersToLibrary":true,"AutoAddLibraryToPlaylist":true,"AllowScenes":true,"NoAudio":true}' "$1" > "$XDG_CONFIG_HOME/liascape/settings.json"; }
wefolder "$A"
kept() { jq -cS 'map_values({title, volume, speed, whitelist, tags, addedAt, crashed, sceneProps, isScene, workshopId} | with_entries(select(.value)))' "$LIB/local/index.json"; }
bar() { jq -c '(.VideoPaths // .videoPaths)' "$XDG_CONFIG_HOME/liascape/playlist_state.json"; }
to() { readlink "$LIB/local/$1" | sed "s|^$T/steam-\(.\)/$IN/|\1:|"; }             # "b:<id>": the library an item's link points into
listed_in() { lib | jq -c --arg k "/$1/$2" '[.[] | select(.videoPath | contains($k)) | .title]'; }
listed() { lib | jq -c --arg k "/local/$1" '[.[] | select(.videoPath | contains($k)) | .title]'; }
steams() { find "$T"/steam-? -printf '%P %y %s %T@ %l\n' | sort | sha1sum; }
# Steam's move of some items (an empty folder left there by an earlier one goes)
moved() { local id; for id in "${@:3}"; do [ -d "$2/$id" ] && rmdir "$2/$id"; mv "$1/$id" "$2/$id"; done; }
within() { local n=$(( $1 * 10 )); shift; for _ in $(seq 1 $n); do "$@" && return 0; sleep 0.1; done; return 1; }
follows() { [ "$(to "$1")" = "$2" ]; }
export LIASCAPE_WATCH_DEBOUNCE_MS=300 LIASCAPE_WATCH_STABLE_MS=500 LIASCAPE_WATCH_RESCAN_MS=600000
KEPT=$(kept); BAR=$(bar)
start run12a
check "before the move: every item listed, its base found" "$(listed $V)$(listed $S)$(listed $AWAY) $(item $P | jq -c .basePath)" "[\"My name\"][\"My scene\"][\"named-$AWAY\"] \"$LIB/local/$S\""
stopbe

# the move, with the app closed: three items whole in the new library, one half there, one gone from Steam, C's drive away
moved "$A" "$B" $V $S $P $BLOCKED $LINKED $LEFT
mkdir "$A/$LEFT"; cp "$B/$LEFT/project.json" "$A/$LEFT/"
mkdir -p "$B/$HALF"; mv "$A/$HALF/project.json" "$B/$HALF/"; : > "$B/$HALF/v.mp4"; mv "$A/$HALF/v.mp4" "$T/half.mp4"
mv "$A/$GONE" "$T/gone"; mv "$T/steam-c" "$T/steam-c.away"
SUM=$(steams)
start run12b
within 20 follows $V b:$V
check "moved while the app was closed: the next start lists it again" "$(listed $V) $(item $V | jq -c '[.volumeOverride, .speedOverride, .isWhitelisted]')" '["My name"] [40,1.25,true]'
check "…its link, a scene's and a preset's follow to the new library" "$(to $V) $(to $S) $(to $P)" "b:$V b:$S b:$P"
check "…the preset's base is found again" "$(item $P | jq -c '[.presetReason, .basePath]')" "[null,\"$LIB/local/$S\"]"
check "…every entry as it was, those still away too" "$(kept)" "$KEPT"
check "…the scene's picked file too" "$([ -f "$PICK/p.png" ] && echo kept || echo deleted)" kept
check "…and the playlist" "$(bar)" "$BAR"
check "half moved, gone from Steam, on a drive that is away, queued for unsubscribing: each link as it was" "$(to $HALF) $(to $GONE) $(to $AWAY) $(to $BLOCKED)" "a:$HALF a:$GONE c:$AWAY a:$BLOCKED"
check "in both libraries: the link stays where the item is whole" "$(to $BOTH)" "a:$BOTH"
check "the old folder left behind without its video: the link follows to the whole one" "$(to $LEFT) $(listed $LEFT)" "b:$LEFT [\"named-$LEFT\"]"
check "a link the user made to a folder of their own, away or there: left alone" "$(to $MINE) $(to $MINE2)" "$T/mine/$MINE $T/mine/$MINE2"
check "an imported link to the user's own folder is left alone" "$(readlink "$LIB/imported/mine")" "$T/mine/$OWN"
check "nothing in a Steam library was written" "$(steams)" "$SUM"
# opened and shown in the file manager where it is now, the Wallpaper Engine folder still naming the old library
: > "$T/opened"; api -X POST "$U/open/media" -d "$(jq -nc --arg p "$LIB/local/$V/v.mp4" '{path: $p}')" >/dev/null
within 3 test -s "$T/opened"; check "a followed video opens in the user's app" "$(cat "$T/opened")" "$B/$V/v.mp4|"
openst() { : > "$T/opened"; curl -s -m 10 -o /dev/null -w '%{http_code}' -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' -X POST "$U/open/media" -d "$(jq -nc --arg p "$LIB/local/$1/v.mp4" '{path: $p}')"; }
check "a followed item whose video is a link out of every library: refused" "$(to $LINKED) $(openst $LINKED)" "b:$LINKED 403"
sleep 0.5; check "…nothing was opened" "$(cat "$T/opened")" ""
check "a relative path in libraryfolders.vdf is no library: nothing follows into it" "$(to $REL)" "a:$REL"
check "…nor opens from it" "$(openst $INREL)" 403
sleep 0.5; check "…nothing was opened" "$(cat "$T/opened")" ""
: > "$T/opened"; api -X POST "$U/open" -d "$(jq -nc --arg p "$LIB/local/$S" --arg w $S '{path: $p, reveal: true, isScene: true, workshopId: $w}')" >/dev/null
within 3 test -s "$T/opened"; check "a followed scene is revealed in its folder" "$(cat "$T/opened")" "$B/$S|"
stopbe

# the user points the Wallpaper Engine folder at the new library
wefolder "$B"
start run12c
api -X POST "$U/library/sync" -d '{}' >/dev/null || bad "POST /library/sync"
check "the Wallpaper Engine folder pointed at the new library: no entry is reset" "$(kept)" "$KEPT"
check "…nor joins the playlist again" "$(bar)" "$BAR"

# the half-moved one's file lands, the drive is back: a sync
mv "$T/half.mp4" "$B/$HALF/v.mp4"; mv "$T/steam-c.away" "$T/steam-c"
api -X POST "$U/library/sync" -d '{}' >/dev/null || bad "POST /library/sync"
check "the rest of a half-moved item lands: a sync follows it" "$(to $HALF) $(listed $HALF)" "b:$HALF [\"named-$HALF\"]"
check "the drive back: its item is there as it was" "$(to $AWAY) $(listed $AWAY)" "c:$AWAY [\"named-$AWAY\"]"

# live, by filesystem events; then trashed, moved, undone
sleep 1
moved "$B" "$A" $V $S
within 10 follows $V a:$V; within 10 follows $S a:$S
check "moved while the app runs: followed live" "$(to $V) $(to $S) $(listed $V)" "a:$V a:$S [\"My name\"]"
api -X POST "$U/workshop/delete-from-source" -d "$(jq -nc --argjson i "$(item $V)" '{items: [$i]}')" >/dev/null || bad "POST /workshop/delete-from-source"
moved "$A" "$B" $V
api -X POST "$U/library/sync" -d '{}' >/dev/null || bad "POST /library/sync"
check "deleted with its subscription, then moved into the Wallpaper Engine folder: a sync doesn't bring it back" "$(listed $V) $([ -L "$LIB/local/$V" ] && echo linked)" "[] "
api -X POST "$U/library/undo" >/dev/null || bad "POST /library/undo"
check "trashed, moved, undone: back whole" "$(to $V) $(listed $V)" "b:$V [\"My name\"]"
check "…every entry as it was" "$(kept)" "$KEPT"
stopbe

# a whole library folder renamed, no event for any of its items: the periodic pass
export LIASCAPE_WATCH_NO_EVENTS=1 LIASCAPE_WATCH_RESCAN_MS=1000
start run12d
sleep 3
moved "$B" "$A" $V $HALF $P
within 10 follows $P a:$P; within 10 follows $V a:$V
check "moved with no filesystem events: the periodic pass follows" "$(to $V) $(to $HALF) $(to $P)" "a:$V a:$HALF a:$P"
stopbe
unset LIASCAPE_WATCH_NO_EVENTS

# four processes at once
moved "$A" "$B" $V $S $HALF $P
SUM=$(steams)
for n in 1 2 3 4; do (cd /tmp && exec timeout -k 5 60 "$DOTNET" "$DLL" restore > "$T/restore$n.log" 2>&1) & R[$n]=$!; done
for n in 1 2 3 4; do wait "${R[$n]}"; done
check "four restores at once: every link followed once" "$(to $V) $(to $S) $(to $HALF) $(to $P)" "b:$V b:$S b:$HALF b:$P"
check "…every entry as it was" "$(kept)" "$KEPT"
check "…nothing left in the library or its trash" "$(ls "$LIB/local" | grep -vc '^9200000\|^index\.json') $(find "$LIB/.trash" -maxdepth 1 -type l | wc -l)" "0 0"
check "…nothing in a Steam library was written" "$(steams)" "$SUM"
check "still gone from every library: its link and entry stay" "$(to $GONE) $(jq -c --arg k $GONE '.[$k].volume' "$LIB/local/index.json")" "a:$GONE 33"

# a link removed by hand: the next sync brings the item back with its entry; one Steam had deleted, subscribed again and added
# from Browse before any pass has seen it: the download gives the old link its folder
export LIASCAPE_WATCH_NO_EVENTS=1 LIASCAPE_WATCH_RESCAN_MS=600000
rm "$LIB/local/$V"
start run12e
within 20 follows $V b:$V
check "a link removed by hand comes back with its entry" "$(to $V) $(kept)" "b:$V $KEPT"
sleep 2; mv "$T/gone" "$B/$GONE"
SRC=$(api "$U/sources" | jq '[.[] | select(.name == "Wallpaper Engine (Local)") | .index][0]')
api -X POST "$U/download" -d "$(jq -nc --argjson s "${SRC:-null}" --arg id $GONE --arg p "$B/$GONE/v.mp4" '{source: $s, apply: false, result: {title: "again", thumbnailUrl: "", pageUrl: $p, workshopId: $id, isScene: false}}')" >/dev/null || bad "POST /download"
check "an item added again gets its old link's place" "$(to $GONE) $(lib | jq -c --arg id $GONE '[.[] | select(.workshopId == $id) | .videoPath]') $(jq -c --arg k $GONE '.[$k].volume' "$LIB/local/index.json")" "b:$GONE [\"$LIB/local/$GONE/v.mp4\"] 33"
stopbe

# the Wallpaper Engine folder still names the old library
wefolder "$A"
TWO=920000014 BAD=920000015
WE=$A; for i in $TWO $BAD; do we_item $i video '["Anime"]' 320x180; done
jq --argjson e '{"title":"named","tags":["Video"],"trailerCheckedAt":4102444800}' '.["920000014"] = $e | .["920000015"] = $e' "$LIB/local/index.json" > "$T/i.json" && mv "$T/i.json" "$LIB/local/index.json"
for n in ub uf; do mkdir -p "$LIB/imported/$n"; vid "$LIB/imported/$n/$n.mp4" 320x180; done
jq '.ub = {title: "ub"} | .uf = {title: "uf"}' "$LIB/imported/index.json" > "$T/i.json" && mv "$T/i.json" "$LIB/imported/index.json"
sizeof() { jq -r --arg k "$1" '.[$k].diskBytesOf // "" | split("|")[0]' "$LIB/local/index.json" | sed "s|^$T/steam-\(.\)/$IN/|\1:|"; }
measured() { [ "$(sizeof "$1")" = "$2" ]; }
trash() { api -X POST "$U/library/trash" -d "$(jq -nc --argjson i "$(item "$1")" '{items: [$i]}')" >/dev/null || bad "POST /library/trash"; }
start run12f
within 20 measured $TWO a:$TWO || bad "$TWO's size was never measured"
mkdir "$B/$BAD"; cp "$A/$BAD/project.json" "$B/$BAD/"; cp "$B/$S/scene.pkg" "$B/$BAD/"; mv "$A/$BAD" "$T/bad"
api -X POST "$U/library/sync" -d '{}' >/dev/null || bad "POST /library/sync"
check "a video's folder with a leftover scene.pkg and no video isn't whole: the link waits" "$(to $BAD)" "a:$BAD"
mv "$A/$TWO" "$B/$TWO"
api -X POST "$U/download" -d "$(jq -nc --argjson s "${SRC:-null}" --arg id $TWO --arg p "$B/$TWO/v.mp4" '{source: $s, apply: false, result: {title: "again", thumbnailUrl: "", pageUrl: $p, workshopId: $id, isScene: false}}')" >/dev/null || bad "POST /download"
check "downloaded into a library the setting doesn't name: still one item, its link follows" \
  "$(to $TWO) $(lib | jq -c --arg id $TWO '[.[] | select(.workshopId == $id) | .videoPath]') $([ -e "$LIB/workshop/$TWO" ] && echo copied)" "b:$TWO [\"$LIB/local/$TWO/v.mp4\"] "
sleep 2; within 20 measured $V b:$V || bad "$V's size was never measured"
trash ub; moved "$B" "$A" $V
api -X POST "$U/library/undo" >/dev/null || bad "POST /library/undo"
within 15 measured $V a:$V
check "an Undo of another item repairs a link: its facts are read again" "$(to $V) $(sizeof $V)" "a:$V a:$V"
jq --arg p "$LIB/imported/uf/uf.mp4" 'if .VideoPaths then .VideoPaths += [$p] else .videoPaths += [$p] end' "$XDG_CONFIG_HOME/liascape/playlist_state.json" > "$T/i.json" && mv "$T/i.json" "$XDG_CONFIG_HOME/liascape/playlist_state.json"
trash uf
check "(the trashed item left the playlist)" "$(bar | grep -c /uf.mp4)" 0
cp "$UNSUB" "$T/unsub"; echo '{"Pending":[],"Blocked":null}' > "$UNSUB"   # looking for moved links throws on it
api -X POST "$U/library/undo" >/dev/null
cp "$T/unsub" "$UNSUB"
check "an Undo that can't look for moved links still puts the item back in the playlist" "$(bar | grep -c /uf.mp4) $(listed_in imported uf)" '1 ["uf"]'
stopbe

# the Wallpaper Engine folder is a relative path: a link there would count from local/, not from the backend's working directory
wefolder "steam-rel/$IN"
start run12g
sync12() { api -X POST "$U/library/sync" -d '{}' >/dev/null || bad "POST /library/sync"; }
sync12; sync12
check "a relative Wallpaper Engine folder that holds the item: its link isn't pointed there" \
  "$([ -f "$BECWD/steam-rel/$IN/$REL/v.mp4" ] && echo held) $(to $REL) $(grep -c "$REL: Steam moved it" "$LOG")" "held a:$REL 0"
cp -a "$D/$REL" "$B/$REL"; sync12
within 10 follows $REL b:$REL
check "…it follows to the real library once it's there" "$(to $REL) $(listed $REL)" "b:$REL [\"named-$REL\"]"
stopbe

# a Wallpaper Engine folder of any name, moved by the user, who then changes the setting. AUTO: its link made by a sync, DOWN: by a
# download; SWAPPED: a sync's link the user replaced with one to their own folder; BACKUP: theirs, into a folder named 431960
AUTO=920000021 DOWN=920000022 SWAPPED=920000023 BACKUP=920000024
W1=$T/disk-a/wallpapers W2=$T/disk-b/wallpapers W3=$T/disk-c/wallpapers; mkdir -p "$W1" "$T/disk-b" "$T/disk-c"
WE=$W1; for i in $AUTO $SWAPPED $BACKUP; do we_item $i video '["Anime"]' 320x180 arrival; done
ln -s "$T/backup/431960/$BACKUP" "$LIB/local/$BACKUP"
wefolder "$W1"
start run12h
sync12; within 10 test -L "$LIB/local/$AUTO"
we_item $DOWN video '["Anime"]' 320x180 arrival
api -X POST "$U/download" -d "$(jq -nc --argjson s "${SRC:-null}" --arg id $DOWN --arg p "$W1/$DOWN/v.mp4" '{source: $s, apply: false, result: {title: "down", thumbnailUrl: "", pageUrl: $p, workshopId: $id, isScene: false}}')" >/dev/null || bad "POST /download"
check "(a folder of any name: a sync and a download link into it)" "$(readlink "$LIB/local/$AUTO" "$LIB/local/$DOWN" "$LIB/local/$SWAPPED" | tr '\n' ' ')" "$W1/$AUTO $W1/$DOWN $W1/$SWAPPED "
stopbe
ln -sfn "$T/mine/$SWAPPED" "$LIB/local/$SWAPPED"
jq --arg a $AUTO '.[$a].volume = 44' "$LIB/local/index.json" > "$T/i.json" && mv "$T/i.json" "$LIB/local/index.json"
mv "$W1" "$W2"; wefolder "$W2"
start run12i
sync12
check "that folder moved and the setting changed: the links follow" "$(readlink "$LIB/local/$AUTO" "$LIB/local/$DOWN" | tr '\n' ' ')$(listed $AUTO | jq length) $(jq -c --arg a $AUTO '.[$a].volume' "$LIB/local/index.json")" "$W2/$AUTO $W2/$DOWN 1 44"
check "…a link the user put in the place of Liascape's stays" "$(readlink "$LIB/local/$SWAPPED")" "$T/mine/$SWAPPED"
check "…as does one into their own folder named 431960" "$(readlink "$LIB/local/$BACKUP")" "$T/backup/431960/$BACKUP"
stopbe
mv "$W2" "$W3"; wefolder "$W3"
start run12j
sync12
check "…moved a second time: they follow again" "$(readlink "$LIB/local/$AUTO" "$LIB/local/$DOWN" | tr '\n' ' ')" "$W3/$AUTO $W3/$DOWN "
stopbe

echo "== 13. The library's own copies stay"
mv "$LIB" "$T/library-12"; mkdir -p "$LIB/local" "$LIB/workshop" "$LIB/imported"
echo '{"Pending":[],"Blocked":[]}' > "$UNSUB"; echo '{"VideoPaths":[]}' > "$XDG_CONFIG_HOME/liascape/playlist_state.json"
mv "$B" "$T/ws-12"; mkdir -p "$B"; WE=$B
KEEP=930000001 DIRECT=930000002
we_item $KEEP video '["Anime"]' 320x180; we_item $DIRECT video '["Anime"]' 320x180 arrival; cp -a "$B/$DIRECT" "$LIB/workshop/"
mv "$B/$DIRECT/v.mp4" "$B/$DIRECT/scene.pkg"
entry() { jq -n --arg i "$1" '{($i): {title: ("own-" + $i), workshopId: $i, volume: 21, tags: ["Video"], trailerCheckedAt: 4102444800}}'; }
entry $KEEP > "$LIB/local/index.json"; entry $DIRECT > "$LIB/workshop/index.json"; echo '{}' > "$LIB/imported/index.json"
sums() { (cd "$1" 2>/dev/null && find . -type f -exec sha1sum {} + | sort | sha1sum); }
KSUM=$(sums "$B/$KEEP"); DSUM=$(sums "$LIB/workshop/$DIRECT")
isown() { [ -d "$LIB/$1" ] && [ ! -L "$LIB/$1" ] && [ "$(sums "$LIB/$1")" = "$2" ] && echo own || echo LOST; }
wefolder "$B"
jq '.ReplaceDirectWithWorkshop = true | .WorkshopDownloadMode = "subscribe"' "$XDG_CONFIG_HOME/liascape/settings.json" > "$T/i.json" && mv "$T/i.json" "$XDG_CONFIG_HOME/liascape/settings.json"
start run13a
api -X POST "$U/library/sync" -d '{}' >/dev/null || bad "POST /library/sync"; sleep 1
check "a direct download beside a folder without its video: it stays, one item" "$(isown workshop/$DIRECT "$DSUM") $(listed_in workshop $DIRECT) $(to $DIRECT)" "own [\"own-$DIRECT\"] "
api -X POST "$U/workshop/unsubscribe-keep" -d "$(jq -nc --arg id $KEEP '{workshopId: $id, title: "keep"}')" > "$T/keep.json" || bad "POST /workshop/unsubscribe-keep"
check "(kept as the library's own copy, Steam's folder still there)" "$(isown local/$KEEP "$KSUM") $(jq .kept "$T/keep.json") $([ -d "$B/$KEEP" ] && echo there)" "own 1 there"
api -X POST "$U/workshop/subscribe" -d "$(jq -nc --arg id $KEEP '{workshopId: $id, title: "keep"}')" > "$T/sub.json" || bad "POST /workshop/subscribe"
api -X POST "$U/library/sync" -d '{}' >/dev/null || bad "POST /library/sync"; sleep 1
check "a Subscribe nobody clicked, then a sync: the copy stays" "$(jq -c '[.subscribed, .inSteamTodo]' "$T/sub.json") $(isown local/$KEEP "$KSUM")" "[false,true] own"
within 5 api -X POST "$U/steam-todo/next" >/dev/null || bad "POST /steam-todo/next"
sleep 1; api -X POST "$U/library/sync" -d '{}' >/dev/null || bad "POST /library/sync"; sleep 1
check "…clicked: it stays, one item, subscribed" "$(isown local/$KEEP "$KSUM") $(lib | jq -c --arg i $KEEP '[.[] | select(.workshopId == $i) | [.title, .volumeOverride, .subscribed]]')" "own [[\"own-$KEEP\",21,true]]"
stopbe
start run13b
api -X POST "$U/library/sync" -d '{}' >/dev/null || bad "POST /library/sync"; sleep 1
mv "$B/$KEEP" "$T/steam-took-it"
check "…a restart, and Steam removes its folder: both copies are there" "$(isown local/$KEEP "$KSUM") $(isown workshop/$DIRECT "$DSUM")" "own own"
check "the hidden setting keeps its saved value" "$(jq '.ReplaceDirectWithWorkshop // .replaceDirectWithWorkshop' "$XDG_CONFIG_HOME/liascape/settings.json")" true
stopbe

echo "RESULT pass=$PASS fail=$FAIL"
[ $FAIL = 0 ]
