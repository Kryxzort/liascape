#!/usr/bin/env bash
# Hermetic test of folder import and watched folders (src/backend/Helpers/FolderScanner.cs, Web/FolderImportOps.cs,
# Web/FolderWatch.cs, ImportService.ImportFolderAsync):
#  scan:   POST /library/scan of a fixture tree lists a Wallpaper Engine scene folder and video folder as one item each (their
#          files never on their own), loose mp4 / webm / gif / png / jpg one each, a nested backed-up Workshop folder's every
#          item, a web wallpaper as unsupported, a Workshop id seen twice once, a folder link loop and a second way into a folder
#          adding nothing, a folder it can't read reported (not an error), dot-folders skipped, and what the library already
#          has (the same source imported before, the same Workshop id under local/) as inLibrary. A scan writes nothing.
#  import: POST /library/import-found imports exactly the paths sent: linked (a link to the file / the folder) or copied
#          (the same bytes; a folder copied whole), with titles, scene-ness, Workshop ids and thumbnails; a re-scan says
#          inLibrary; a delete of a linked item or of a copy holding a folder link leaves every source file where it was.
#  watch:  a folder imported with watch on is listed in settings (POST /settings can't change the list), its unticked
#          items never come in; a new file comes in live (inotify) and, with events off, by the periodic pass; a file still
#          being written waits until it settles; a changed file is imported again (a copy follows it); a removed linked item
#          leaves the library and the playlist, a removed copy stays; a folder that is gone or reads as empty removes
#          nothing; an item the user deletes never comes back; a scene waits for "Play scenes"; "Add new wallpapers to the
#          playlist" adds what a watch brings; unwatching keeps the items and stops the pickup.
#          A copy whose file comes back, its date new or not, is the folder's again; a different file at its path is an item of
#          its own beside it, every kind compared by content; one that can't be read is left for a later pass.
#          One deleted from a folder watched inside another never comes back through either, until that one is added again.
#          A file with no bytes stays out, untold, until it has some; one emptied to be written again keeps its item.
#          One the user removes in any way (deleted, unsubscribed, the library cleared) stays out; one whose removal fails is
#          still the folder's, its source not left out.
#          The same when the outer folder reaches the inner one through a link.
#          A Workshop item at a let-go copy's path that the library has already isn't imported once more.
#  drive:  a drive mounted on a sub-folder of a watched folder (a real mount, in this run's own mount namespace), one whose
#          mount point goes with it, one reached through a link, one a copying folder has: while it is away its items keep
#          their entries, settings and places on the playlist (one deleted then stays out), and a file deleted beside them still leaves;
#          with the drive back (after a restart too, or its files there under an empty or another drive's mount meanwhile)
#          the same items, once each; a file deleted from the drive, or the link to it, leaves as any other.
#          Back under another mount name (its old one taken by another drive, the app closed or running, and back again): the
#          same items at the new place, linked or copied, with what changed on the drive meanwhile; a drive with no UUID, a
#          clone beside it, or the same UUID with none of its files isn't taken for it.
#  meanwhile: the library read while an import is putting its file in place: the half copy is never listed, the read never
#          deletes the item's folder, the import comes in whole; an import that doesn't come in (its file gone, an index that
#          can't be written) answers and logs why and leaves nothing behind.
#  linked: an item that is a link to the user's own folder, its index entry naming a file (an Undo gave it back): that file
#          imported again, and changed in a watched folder, gives the item a folder of its own and leaves every file of the
#          user's folder as it was (name, size, write time, content); an import that fails leaves the link. A copied folder
#          whose path is a file by now becomes that file.
#  subscribed: a backed-up Workshop folder imported, then its subscription's folder synced (the WE auto-import): one item,
#          no local/ link beside it; deleting either leaves the other's files, and the subscription comes in once the
#          imported item is gone.
#  steam:  Steam's own Workshop folder (a library named in a fake libraryfolders.vdf): scanning it, a parent of it or a link
#          into it lists its items as subscriptions (the user's own file beside them as usual); /library/import-found of every
#          path lands only the user's file, and watching the parent never imports a subscription, old or new: nothing in
#          the library links into Steam's folder and Steam's files are unchanged.
#  failed: imports that don't end in the library (GET /library/import-failures): good and bad files together land the good
#          ones and tell each other by name and plain reason, nothing half-imported, no source changed; told until a page has
#          shown them (/library/import-failures/seen), a restart between or not; one that comes in later, or goes from its
#          watched folder, is told no more; a watched folder's unreadable file is tried and told once per change of it,
#          whatever passes and restarts follow.
#  long names: names up to the longest a file can have, linked, copied and from a watched folder: cut at a whole character
#          only when an item's own files couldn't be named after them, two that start the same stay two items, no pass brings
#          one in again, delete and Undo work, no source changed.
#  cut off: an import the backend's end stops goes on at the next start with what it had left (<data>/imports, gone once it is
#          done): SIGTERM (exit within 3 s) while a picture is being placed, SIGKILL while a landed video's card is made, a
#          power cut's torn last line; every file is in once, linked or copied as asked, one that landed without its index
#          entry too; one the user deleted meanwhile stays out, also while its card picture was made (whole in the trash), a source gone meanwhile is told, nothing half-made stays in
#          the library or its trash; the playlist, the presets' bases and the watch of the folder follow for the whole import;
#          a second import asked for meanwhile runs too; a file the backend dies on is told after three times, not tried again;
#          the same when a watched folder's own pass dies, importing a file or only looking into a folder (the rest of the
#          folder comes in and joins the playlist, a changed file is tried again, a base scene doesn't come back through its
#          preset), one that died before a card picture was made finishes it, and a pass with nothing new writes nothing.
#  entry left: a removal for good (POST /library/delete of a copy and of a Workshop download, a watched folder's link whose
#          file is gone) killed between the item's folder and its index entry: the entry stays, and the same import, download
#          or file back in its folder brings the item in, once, whole, with its settings; an item whose link leads to a drive
#          that is away counts as the library's all along; an import running then goes on without what was deleted.
#  presets: Wallpaper Engine's own preset files (scripts/test-fixtures/presets) in a tree scan as one scene item each,
#          `preset` with their base's id; a preset imported (copied or linked) is its own preset item over its base from the
#          same tree, the same way; a base the user unticked never comes (watched or not: "Needs its base scene"), nor one
#          while "Play scenes" is off; a base the library has is reused, a web base is never imported (the preset says why,
#          only when the folder's own project.json names the id) and a scene base of that id landing later makes the preset
#          play; a base not there leaves "Needs its base scene"; in a watched folder a preset waits
#          for "Play scenes", joins the playlist, plays once its base turns up there (the presets' base pass runs), and
#          leaves when its folder goes; a legacy settings file changes none of it; nothing in the tree or the fixtures changes.
#  open:   POST /open/media opens a watched folder's linked file (a stub xdg-open), never a library link to a file outside
#          every root nor a watched folder's file by its own path, and no longer once the folder is unwatched.
#  lively: Lively Wallpaper's packages (a folder or a .zip with LivelyInfo.json): a video, gif or picture one item each,
#          titled from LivelyInfo.json, with its card picture and preview; a folder linked, a zip unpacked into a copy; the
#          web, stream and application types and a malformed LivelyInfo.json skipped with their reason; a zip with a path
#          out of it (`..`, absolute, a drive, backslashes, a link), a file twice, too many files or over the size cap refused,
#          one that lies about its size too, nothing written outside the library; a wallpaper file that isn't media
#          skipped; a zip that is no package ignored; a watched folder takes a dropped zip and a changed one; a linked
#          Wallpaper Engine folder that becomes a package (and back) is never written into; a gif titled "preview" and the
#          package's own preview stay apart; names that differ from the files' in case alone are found in a folder and a
#          zip, never out of the package; every package unchanged.
# Runs in its own network namespace (`unshare -rnm` + `scripts/test-netns.sh`), a temp HOME + XDG dirs and a private backend whose player is an
# `exit 1` stub (nothing ever plays).
# Never touches ~/.config/liascape or the real library; everything it started is stopped on exit.
#
# Usage: scripts/test-folder-import.sh [--no-build]   LIASCAPE_BACKEND_DLL=<dll>: another backend build (a RED run).
#   LIASCAPE_KEEP_TMP=1 keeps the temp folder; a failed run keeps only its logs and prints where (last line).
# Needs: dotnet (or DOTNET=…), unshare + ip (iproute2), ffmpeg, curl, jq, python3 (the zip fixtures).
# Last line `RESULT pass=N fail=M`, exit 0 = pass.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"   # lp_tmp_done: the temp folder goes on exit; LIASCAPE_KEEP_TMP=1 keeps it
if [ -z "${LIASCAPE_FOLDERS_T:-}" ]; then
  . "$ROOT/scripts/test-lock.sh" # one heavy test run at a time on this machine
  BUILD=1; [ "${1:-}" = "--no-build" ] && BUILD=0
  DOTNET=${DOTNET:-$(command -v dotnet || true)}
  [ -n "$DOTNET" ] || { echo "dotnet not found — set DOTNET=/path/to/dotnet"; exit 2; }
  for t in unshare ip ffmpeg curl jq timeout python3; do command -v $t >/dev/null || { echo "missing: $t"; exit 2; }; done
  DLL=${LIASCAPE_BACKEND_DLL:-$ROOT/src/backend/bin/Debug/net10.0/liascape-backend.dll}
  if [ $BUILD = 1 ] && [ -z "${LIASCAPE_BACKEND_DLL:-}" ]; then
    "$DOTNET" build "$ROOT/src/backend" -nologo -v q 2>&1 | grep -E " error |Build succeeded" | sort -u
    [ ${PIPESTATUS[0]} = 0 ] || { echo "dotnet build failed"; exit 2; }
  fi
  [ -f "$DLL" ] || { echo "not built: $DLL (drop --no-build)"; exit 2; }
  T=$(lp_tmp_make liascape-folders)
  mkdir -p "$T/backend"; cp -a "$(dirname "$DLL")/." "$T/backend/" || { echo "ABORT: can't copy the backend build"; exit 2; }
  cleanup() { rc=$?; trap - EXIT INT TERM HUP; chmod -R u+rwx "$T" 2>/dev/null; lp_tmp_done "$T" liascape-folders- "$rc"; }
  trap cleanup EXIT
  trap 'exit 130' INT TERM HUP
  export DOTNET LIASCAPE_FOLDERS_T=$T
  timeout -k 10 480 unshare -rnm bash "$ROOT/scripts/test-netns.sh" "$T" bash "${BASH_SOURCE[0]}"
  exit $?
fi

T=$LIASCAPE_FOLDERS_T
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
# the backend's xdg-open (POST /open/media): records each call's argv, opens nothing
mkdir -p "$T/bin"; OPENED=$T/xdg-open.log; : > "$OPENED"
printf '#!/bin/sh\n{ printf "argc=%%s\\n" "$#"; for a; do printf "arg=%%s\\n" "$a"; done; } >> %s\n' "'$OPENED'" > "$T/bin/xdg-open"
chmod +x "$T/bin/xdg-open"; export PATH=$T/bin:$PATH
# ffmpeg: one that reads a file named hold-* waits while $HOLD is there (an import stopped in the middle of that file, § cut off)
HOLD=$T/hold; REAL_FFMPEG=$(command -v ffmpeg)
cat > "$T/bin/ffmpeg" <<EOS
#!/bin/sh
case "\$*" in *hold-*) while [ -e "$HOLD" ]; do sleep 0.05; done ;; esac
exec "$REAL_FFMPEG" "\$@"
EOS
chmod +x "$T/bin/ffmpeg"
# the player: a stub that never plays (nothing here applies a wallpaper)
printf '#!/bin/sh\nexit 1\n' > "$T/bin/liascape-player"; chmod +x "$T/bin/liascape-player"; export LIASCAPE_PLAYER_BIN=$T/bin/liascape-player
PASS=0; FAIL=0
ok() { echo "PASS  $1"; PASS=$((PASS + 1)); }
bad() { echo "FAIL  $1"; FAIL=$((FAIL + 1)); }
check() { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1 — got $2, want $3"; fi; }
# wait_for <seconds> <command…>: true once the command succeeds
wait_for() { local n=$(( $1 * 10 )); shift; for _ in $(seq 1 $n); do "$@" && return 0; sleep 0.1; done; return 1; }

LIB=$XDG_DATA_HOME/liascape/library
IMP=$LIB/imported
WE=$T/we/431960
S=$T/src
mkdir -p "$LIB/local" "$WE" "$S"
vid() { ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=${2:-blue}:s=64x36" -frames:v 2 -c:v libx264 -pix_fmt yuv420p "$1"; }
pic() { ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=green:s=32x18" -frames:v 1 "$1"; }
scene() { mkdir -p "$1"; printf '{"type":"scene","file":"scene.json","title":"%s"}' "$2" > "$1/project.json"; head -c 16 /dev/zero > "$1/scene.pkg"; pic "$1/preview.jpg"; }
wevid() { mkdir -p "$1"; printf '{"type":"video","file":"v.mp4","title":"%s"%s}' "$2" "${3:+,\"workshopid\":\"$3\"}" > "$1/project.json"; vid "$1/v.mp4"; pic "$1/preview.jpg"; }

# ---- the fixture tree ----
scene "$S/1111111111" "Scene One"
wevid "$S/we-video" "WE Video" 2222222222
mkdir -p "$S/we-web"; printf '{"type":"web","file":"index.html","title":"Web"}' > "$S/we-web/project.json"; echo '<html>' > "$S/we-web/index.html"
vid "$S/loose.mp4"; ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=blue:s=64x36" -frames:v 2 -c:v libvpx-vp9 "$S/clip.webm"
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=red:s=32x32:rate=4:duration=1" "$S/anim.gif"
pic "$S/still.png"; pic "$S/pic.jpg"; echo notes > "$S/notes.txt"
vid "$S/already.mp4"
mkdir -p "$S/backup"; wevid "$S/backup/3333333333" "Backed Video"; scene "$S/backup/4444444444" "Backed Scene"
scene "$S/backup/dup/1111111111" "Scene One Again"         # the same Workshop id twice: listed once
wevid "$S/backup/5555555555" "Subscribed"                  # the library has it under local/
ln -s .. "$S/backup/loop"                                   # a folder link loop
ln -s "$S/backup/3333333333" "$S/again"                     # a second way into a folder
mkdir -p "$S/.hidden"; vid "$S/.hidden/h.mp4"
# a folder the backend can't read: a 000 folder (when the namespace's root can still read it, a folder owned by the real root)
mkdir -p "$S/locked"; vid "$S/locked/l.mp4"; chmod 000 "$S/locked"
if ls "$S/locked" >/dev/null 2>&1; then
  chmod 755 "$S/locked"; rm -rf "$S/locked"
  for d in /root /proc/1/fd; do ls "$d" >/dev/null 2>&1 || { ln -s "$d" "$S/locked"; break; }; done
fi
LOCKED_OK=$([ -e "$S/locked" ] || [ -L "$S/locked" ] && echo 1 || echo 0)
mkdir -p "$WE/5555555555"; cp -a "$S/backup/5555555555/." "$WE/5555555555/"; ln -s "$WE/5555555555" "$LIB/local/5555555555"
printf '{"5555555555":{"title":"Subscribed","workshopId":"5555555555"}}' > "$LIB/local/index.json"
SRC_SUM=$(cd "$S" && find . -path ./locked -prune -o -type f -print0 2>/dev/null | sort -z | xargs -0 sha1sum | sha1sum)

cat > "$XDG_CONFIG_HOME/liascape/settings.json" <<EOF
{"WorkshopFolder":"$WE","AutoAddWeWallpapersToLibrary":false,"AllowScenes":true,"NoAudio":true}
EOF

LOG=$T/backend.log
startbe() {
  rm -f "$XDG_CONFIG_HOME/liascape/serve.port"
  (cd /tmp && exec env "$@" "$DOTNET" "$DLL" serve >> "$LOG" 2>&1) & BP=$!
  for _ in $(seq 1 300); do [ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] && break; kill -0 $BP 2>/dev/null || break; sleep 0.1; done
  [ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] || { bad "backend didn't start"; tail -15 "$LOG"; exit 1; }
  PORT=$(cat "$XDG_CONFIG_HOME/liascape/serve.port"); U=http://127.0.0.1:$PORT
  TOKEN=$(cat "$XDG_CONFIG_HOME/liascape/serve.token")
  for _ in $(seq 1 50); do curl -sf -m 2 -H "X-Liascape-Token: $TOKEN" "$U/health" >/dev/null && break; sleep 0.1; done
}
api() { curl -s -m 30 -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' "$@"; }
post() { api -X POST "$U$1" -d "$2"; }
lib() { api "$U/library"; }
item() { lib | jq -c --arg t "$1" '[.[] | select(.title == $t)][0]'; }
has() { [ "$(item "$1")" != null ]; }
hasnt() { [ "$(item "$1")" = null ]; }
idle() { [ "$(api "$U/library/ops" | jq '[.ops[] | select(.id == "import")] | length')" = 0 ]; }
meta() { jq -c --arg k "$1" '.[$k] // null' "$IMP/index.json" 2>/dev/null; }

startbe LIASCAPE_WATCH_DEBOUNCE_MS=300 LIASCAPE_WATCH_STABLE_MS=800 LIASCAPE_WATCH_RESCAN_MS=60000 LIASCAPE_TEST_LINK_GONE=swapin=2500

echo "== first import: a folder into a library that has no imported/ yet"
# a library no file import has filled: the folder import makes imported/ itself, linked or copied
FIRST=$T/first; wevid "$FIRST/copied" "First Copied"; wevid "$FIRST/linked" "First Linked"
for mode in copied linked; do
  [ "$mode" = copied ] && copy=true || copy=false
  t="First ${mode^}"
  if [ -e "$IMP" ]; then bad "imported/ is there before the $mode folder import (proved nothing)"; fi
  post /library/import-found "$(jq -nc --arg p "$FIRST/$mode" --argjson c $copy '{paths: [$p], copy: $c}')" > /dev/null
  wait_for 30 idle; wait_for 10 has "$t"
  check "a first folder import, $mode, lands" "$(item "$t" | jq -r .videoPath)" "$IMP/$t/v.mp4"
  post /library/delete "$(item "$t")" > /dev/null
  hasnt "$t" || bad "the first $mode import didn't delete"
  rm -rf "$IMP"
done
# imported/index.json is the index: an item may not take its name before it is there
vid "$FIRST/index.json.mp4"; post /library/import "$(jq -nc --arg p "$FIRST/index.json.mp4" '{path: $p, title: "index.json"}')" > /dev/null
check "a first import titled index.json leaves the index its name" "$([ -f "$IMP/index.json" ] && echo file) $(item "index.json (1)" | jq -r .videoPath)" \
  "file $IMP/index.json (1)/index.json (1).mp4"
post /library/delete "$(item "index.json (1)")" > /dev/null
rm -rf "$FIRST" "$IMP"

echo "== scan"
post /library/import "$(jq -nc --arg p "$S/already.mp4" '{path: $p, title: "already"}')" >/dev/null
BEFORE=$(cd "$LIB" && find . | sort | sha1sum)
SCAN=$(post /library/scan "$(jq -nc --arg p "$S" '{paths: [$p]}')")
echo "$SCAN" > "$T/scan.txt"
rel() { echo "$SCAN" | jq -c --arg s "$S/" '[.items[] | {p: (.path | ltrimstr($s)), k: .kind, l: .inLibrary}] | sort_by(.p)'; }
check "every item once, by kind, with what the library has" "$(rel)" \
  "$(jq -nc '[{p:"1111111111",k:"scene",l:false},{p:"already.mp4",k:"video",l:true},{p:"anim.gif",k:"gif",l:false},
    {p:"backup/3333333333",k:"video",l:false},{p:"backup/4444444444",k:"scene",l:false},{p:"backup/5555555555",k:"video",l:true},
    {p:"clip.webm",k:"video",l:false},{p:"loose.mp4",k:"video",l:false},{p:"pic.jpg",k:"image",l:false},{p:"still.png",k:"image",l:false},
    {p:"we-video",k:"video",l:false}] | sort_by(.p)')"
check "a web wallpaper unsupported, a Workshop id seen twice once" "$(echo "$SCAN" | jq -c '[.unsupported, .duplicates, .truncated]')" '[1,1,false]'
if [ "$LOCKED_OK" = 1 ]; then
  check "a folder it can't read is reported" "$(echo "$SCAN" | jq -c --arg l "$S/locked" '[.unreadable[] | select(. == $l)] | length')" 1
else bad "no unreadable folder could be made here (proved nothing)"; fi
check "titles and Workshop ids from project.json" "$(echo "$SCAN" | jq -c '[.items[] | select(.folder) | [.title, .workshopId]] | sort')" \
  '[["Backed Scene","4444444444"],["Backed Video","3333333333"],["Scene One","1111111111"],["Subscribed","5555555555"],["WE Video","2222222222"]]'
check "a scan writes nothing" "$(cd "$LIB" && find . | sort | sha1sum)" "$BEFORE"
check "a single file scans as itself" "$(post /library/scan "$(jq -nc --arg p "$S/anim.gif" '{paths: [$p]}')" | jq -c '[.items[] | [.kind, .title]]')" '[["gif","anim"]]'
check "a relative path is no path" "$(post /library/scan '{"paths":["src"]}' | jq -c '.items | length')" 0

echo "== import: link and copy"
P() { jq -nc --args '$ARGS.positional' "$@"; }
treesum() { (cd "$1" && find . -type f -print0 | sort -z | xargs -0 sha1sum | sha1sum); }
post /library/import-found "$(jq -nc --argjson p "$(P "$S/loose.mp4" "$S/we-video" "$S/1111111111" "$S/still.png")" '{paths: $p, copy: false}')" > /dev/null
wait_for 30 idle; wait_for 10 has "Scene One"
check "only the paths sent land" "$(lib | jq -c '[.[].title] | sort')" '["Scene One","Subscribed","WE Video","already","loose","still"]'
check "a linked file is a link to its source" "$(readlink "$IMP/loose/loose.mp4")" "$S/loose.mp4"
check "…with a thumbnail" "$(item loose | jq -r .thumbnailPath)" "$IMP/loose/loose.jpg"
check "a linked Wallpaper Engine folder is a link to it" "$(readlink "$IMP/WE Video") $(readlink "$IMP/Scene One")" "$S/we-video $S/1111111111"
check "the WE video plays its file, with its Workshop id" "$(item "WE Video" | jq -c '[.videoPath, .isScene, .workshopId, .thumbnailPath]')" \
  "[\"$IMP/WE Video/v.mp4\",false,\"2222222222\",\"$IMP/WE Video/preview.jpg\"]"
check "the scene is its folder" "$(item "Scene One" | jq -c '[.videoPath, .isScene, .workshopId]')" "[\"$IMP/Scene One\",true,\"1111111111\"]"
post /library/import-found "$(jq -nc --argjson p "$(P "$S/clip.webm" "$S/backup/3333333333" "$S/pic.jpg")" '{paths: $p, copy: true}')" > /dev/null
wait_for 30 idle; wait_for 10 has "Backed Video"
check "a copied file: the same bytes, no link" "$([ -L "$IMP/clip/clip.webm" ] && echo link || cmp -s "$S/clip.webm" "$IMP/clip/clip.webm" && echo same)" same
check "a copied folder: every file, no link" "$([ -L "$IMP/Backed Video" ] && echo link || diff -r "$S/backup/3333333333" "$IMP/Backed Video" >/dev/null && echo same)" same
# a picture keeps its own bytes under a still's name (LibraryService.StillName), linked or copied like a video
check "a linked picture is a link to its source" "$(item still | jq -r .videoPath) $(readlink "$IMP/still/still.still.png")" "$IMP/still/still.still.png $S/still.png"
check "a copied jpg: the item's own jpg, the same bytes" "$(item pic | jq -r .videoPath) $([ -L "$IMP/pic/pic.still.jpg" ] && echo link || cmp -s "$S/pic.jpg" "$IMP/pic/pic.still.jpg" && echo same)" \
  "$IMP/pic/pic.still.jpg same"
SCAN2=$(post /library/scan "$(jq -nc --arg p "$S" '{paths: [$p]}')")
check "a re-scan: what landed is in the library" "$(echo "$SCAN2" | jq -c --arg s "$S/" '[.items[] | select(.inLibrary) | .path | ltrimstr($s)] | sort')" \
  '["1111111111","already.mp4","backup/3333333333","backup/5555555555","clip.webm","loose.mp4","pic.jpg","still.png","we-video"]'

echo "== delete never touches a source"
mkdir -p "$T/outside/keep"; echo keep > "$T/outside/keep/k.txt"
wevid "$S/withlink" "With Link"; ln -s "$T/outside/keep" "$S/withlink/extra"
post /library/import-found "$(jq -nc --argjson p "$(P "$S/withlink")" '{paths: $p, copy: true}')" > /dev/null
wait_for 30 idle; wait_for 10 has "With Link"
check "a copy keeps a folder link as a link" "$(readlink "$IMP/With Link/extra")" "$T/outside/keep"
for t in loose "WE Video" "Scene One" "With Link"; do post /library/delete "$(item "$t")" > /dev/null; done
check "deleted: gone from the library" "$(lib | jq -c '[.[].title | select(. == "loose" or . == "WE Video" or . == "Scene One" or . == "With Link")]')" '[]'
check "deleted: the links and the copy are gone" "$(ls "$IMP" | grep -cE '^(loose|WE Video|Scene One|With Link)$')" 0
rm -rf "$S/withlink"
check "every source file is where it was, unchanged" "$(cd "$S" && find . -path ./locked -prune -o -type f -print0 2>/dev/null | sort -z | xargs -0 sha1sum | sha1sum)" "$SRC_SUM"
check "the folder a copy linked to is untouched" "$(cat "$T/outside/keep/k.txt")" keep

echo "== meanwhile: the library read while a file is put in place"
# an import held halfway through its copy (its source a FIFO fed half a video), the library read meanwhile
IM=$T/meanwhile; mkdir -p "$IM"; vid "$IM/whole.mp4"; mkfifo "$IM/held.mp4"; touch "$HOLD"
{ head -c 500 "$IM/whole.mp4"; while [ -e "$HOLD" ]; do sleep 0.05; done; tail -c +501 "$IM/whole.mp4"; } > "$IM/held.mp4" &
FEED=$!
post /library/import "$(jq -nc --arg p "$IM/held.mp4" '{path: $p, title: "held"}')" > "$T/held.json" & HELD=$!
half() { [ -n "$(find "$IMP/held" -type f -size 500c 2>/dev/null)" ]; }
wait_for 20 half || bad "the import isn't held halfway (proved nothing)"
check "a file half copied isn't listed" "$(lib | jq -c --arg d "$IMP/held/" '[.[].videoPath | select(startswith($d))]')" '[]'
rm -f "$HOLD"; wait $FEED $HELD
check "…and comes in whole" "$(jq -r .videoPath "$T/held.json") $(cmp "$IM/whole.mp4" "$IMP/held/held.mp4" && echo same)" "$IMP/held/held.mp4 same"
post /library/delete "$(item held)" > /dev/null
# What a listing sees of an item with no entry yet when its file is renamed between two looks: a name with nothing behind it.
# Here it stands still: a project.json naming a file that isn't there, a whole video beside it (another build's name for it, a
# name in another case), in an import's, a Workshop download's and a Browse download's folder, and in a folder of the user's
# that the library links to.
HALF=$T/half; mkdir -p "$HALF" "$LIB/workshop/777" "$LIB/motionbgs/half" "$IMP/half" "$LIB/local"
for d in "$IMP/half" "$LIB/workshop/777" "$LIB/motionbgs/half" "$HALF"; do echo '{"type":"video","file":"Whole.mp4"}' > "$d/project.json"; cp "$IM/whole.mp4" "$d/"; done
ln -s "$HALF" "$LIB/local/778"
check "an item whose file isn't there isn't listed" "$(lib | jq -c '[.[].videoPath | select(contains("/half/") or contains("/777") or contains("/778"))]')" '[]'
left() { local d; for d in "$IMP/half" "$LIB/workshop/777" "$LIB/motionbgs/half" "$HALF" "$LIB/local/778"; do echo "$(ls "$d/" 2>/dev/null | wc -l)"; done | paste -sd' ' -; }
check "…and reading the library deletes nothing: an import, a Workshop and a Browse download, a linked folder, its link" "$(left)" "2 2 2 2 2"
rm -f "$LIB/local/778" "$IMP/half"/* "$LIB/workshop/777"/* "$LIB/motionbgs/half"/*; rmdir "$IMP/half" "$LIB/workshop/777" "$LIB/workshop" "$LIB/motionbgs/half" "$LIB/motionbgs" 2>/dev/null
# every import that doesn't come in says why, in its answer and in the log
code() { curl -s -o "$T/answer" -w '%{http_code}' -m 30 -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' -X POST "$U$1" -d "$2"; }
check "an import of a file that isn't there says so" "$(code /library/import "$(jq -nc --arg p "$IM/gone.mp4" '{path: $p, title: "gone"}')") $(jq -r .error "$T/answer") $(grep -c "import: $IM/gone.mp4: " "$LOG")" \
  "400 The file isn't there any more 1"
# an index that can't be read or written (/proc/self/mem: a read of it fails for the namespace's root too)
mv "$IMP/index.json" "$T/index.aside"; ln -s /proc/self/mem "$IMP/index.json"
check "an import whose index entry can't be written fails, with why" \
  "$(code /library/import "$(jq -nc --arg p "$IM/whole.mp4" '{path: $p, title: "noentry"}')") $(jq -r '.error | contains("index")' "$T/answer") $(grep -c "error: POST /library/import: .*noentry" "$LOG")" "500 true 1"
check "…and leaves nothing behind" "$(ls "$IMP" | grep -c noentry) $(readlink "$IMP/index.json") $(find "$LIB/.trash" -name 'import-*' 2>/dev/null | wc -l)" "0 /proc/self/mem 0"
rm -f "$IMP/index.json"; mv "$T/index.aside" "$IMP/index.json"

echo "== linked: an item that links to the user's own folder is never written through"
# An index entry can name a file while the item of that name is a link to a Wallpaper Engine folder (an Undo onto a taken name
# left it so; the section writes it itself, since no request does any more): importing the entry's file again (an import; a
# watched folder's changed file) finds that link as its item. The user's folder
# holds files under the names an import writes; every one is compared by name, size, write time and content.
LK=$T/linked; mkdir -p "$LK/watched"
snap() { python3 -I -c 'import hashlib, pathlib, sys; r = pathlib.Path(sys.argv[1]); [print(p.relative_to(r), f"link {p.readlink()}" if p.is_symlink() else f"{p.stat().st_size} B {p.stat().st_mtime_ns} {hashlib.sha1(p.read_bytes()).hexdigest()}" if p.is_file() else "folder", sep=": ") for p in sorted(r.rglob("*"))]' "$1"; }
same() { local d; if d=$(diff "$1" <(snap "$2")); then echo unchanged; else echo "changed: $(grep '^[<>]' <<< "$d" | cut -c1-110 | tr '\n' ' ')"; fi; }   # $1 snapshot, $2 folder
ownfolder() { local n; wevid "$1" "$2"; for n in "$2.mp4" "$2.jpg" "$2.still.png" preview.gif; do echo "the user's own $n" > "$1/$n"; done; }
unlinked() { [ -d "$IMP/$1" ] && [ ! -L "$IMP/$1" ] && [ -s "$IMP/$1/$1.jpg" ]; }   # a folder of the library's own, its card picture made
# onlink <title> <WE folder>: the item deleted, the folder of the same title linked in its place, the item's old entry on it
onlink() {
  local e; e=$(meta "$1")
  post /library/delete "$(item "$1")" > /dev/null
  post /library/import-found "$(jq -nc --arg p "$2" '{paths: [$p], copy: false}')" > /dev/null; wait_for 30 idle; wait_for 10 has "$1"
  jq --arg k "$1" --argjson e "$e" '.[$k] = $e' "$IMP/index.json" > "$T/index.new" && cp "$T/index.new" "$IMP/.index.new" && mv "$IMP/.index.new" "$IMP/index.json"
}
pic "$LK/Linked Pic.png"; post /library/import "$(jq -nc --arg p "$LK/Linked Pic.png" '{path: $p, title: "Linked Pic"}')" > /dev/null
ownfolder "$LK/we-pic" "Linked Pic"; snap "$LK/we-pic" > "$T/we-pic.snap"
onlink "Linked Pic" "$LK/we-pic"
state() { echo "$(readlink "$IMP/$1") $(meta "$1" | jq -r .sourceUrl)"; }
check "a file's entry on a link to the user's folder (else this section proves nothing)" "$(state "Linked Pic")" "$LK/we-pic import:$LK/Linked Pic.png"
cp "$LK/Linked Pic.png" "$T/good.png"; echo "no picture" > "$LK/Linked Pic.png"
post /library/import "$(jq -nc --arg p "$LK/Linked Pic.png" '{path: $p, title: "Linked Pic"}')" > /dev/null
check "an import that fails: the link and its entry as they were, nothing left behind" \
  "$(state "Linked Pic") $(find "$LIB/.trash" -name 'import-*' 2>/dev/null | wc -l) $(same "$T/we-pic.snap" "$LK/we-pic")" "$LK/we-pic import:$LK/Linked Pic.png 0 unchanged"
cp "$T/good.png" "$LK/Linked Pic.png"
post /library/import "$(jq -nc --arg p "$LK/Linked Pic.png" '{path: $p, title: "Linked Pic"}')" > /dev/null
check "imported again: the item gets a folder of its own, still linking its file" \
  "$(unlinked "Linked Pic" && echo own) $(item "Linked Pic" | jq -r .videoPath) $(readlink "$IMP/Linked Pic/Linked Pic.still.png")" \
  "own $IMP/Linked Pic/Linked Pic.still.png $LK/Linked Pic.png"
check "…the import changed no file of the user's folder" "$(same "$T/we-pic.snap" "$LK/we-pic")" unchanged
vid "$LK/watched/Linked Vid.mp4"
post /library/import-found "$(jq -nc --arg w "$LK/watched" --arg p "$LK/watched/Linked Vid.mp4" '{paths: [$p], copy: false, watch: $w}')" > /dev/null
wait_for 30 idle; wait_for 10 has "Linked Vid"
ownfolder "$LK/we-vid" "Linked Vid"; snap "$LK/we-vid" > "$T/we-vid.snap"
onlink "Linked Vid" "$LK/we-vid"
check "the same with a watched folder's item" "$(state "Linked Vid")" "$LK/we-vid import:$LK/watched/Linked Vid.mp4"
vid "$LK/watched/Linked Vid.mp4" red
wait_for 10 unlinked "Linked Vid"
check "its changed file: the item gets a folder of its own" "$(unlinked "Linked Vid" && echo own) $(readlink "$IMP/Linked Vid/Linked Vid.mp4")" "own $LK/watched/Linked Vid.mp4"
check "…the watched folder changed no file of the user's folder" "$(same "$T/we-vid.snap" "$LK/we-vid")" unchanged
post /library/watched "$(jq -nc --arg w "$LK/watched" '{path: $w, remove: true}')" > /dev/null
# a copied Wallpaper Engine folder whose path is a file by now: nothing of the folder may speak for it
wevid "$LK/Morph.mp4" "Linked Morph" 6666666666
post /library/import-found "$(jq -nc --arg p "$LK/Morph.mp4" '{paths: [$p], copy: true}')" > /dev/null; wait_for 30 idle; wait_for 10 has "Linked Morph"
rm -rf "$LK/Morph.mp4"; vid "$LK/Morph.mp4" red; post /library/import "$(jq -nc --arg p "$LK/Morph.mp4" '{path: $p, title: "Morph"}')" > /dev/null
check "a copied folder that became a file: the item is the file" \
  "$(ls "$IMP/Linked Morph" | sort | tr '\n' ' ')$(cmp -s "$LK/Morph.mp4" "$IMP/Linked Morph/Linked Morph.mp4" && echo same) $(meta "Linked Morph" | jq -c .workshopId)" "Linked Morph.jpg Linked Morph.mp4 same null"
for k in "Linked Pic" "Linked Vid" "Linked Morph"; do post /library/delete "$(lib | jq -c --arg d "$IMP/$k/" '[.[] | select(.videoPath | startswith($d))][0]')" > /dev/null; done
rm -rf "$LK"

echo "== subscribed: an imported Workshop item and Steam's copy of it"
# A backed-up Workshop folder imported, then subscribed to (Steam's folder appears, the WE auto-import runs): one item, the
# imported one; deleting either touches only its own files, and once the imported one is gone the subscription comes in.
BK=$S/backup/4444444444
BK_SUM=$(cd "$BK" && find . -type f -print0 | sort -z | xargs -0 sha1sum | sha1sum)
post /library/import-found "$(jq -nc --argjson p "$(P "$BK")" '{paths: $p, copy: false}')" > /dev/null
wait_for 30 idle; wait_for 10 has "Backed Scene"
mkdir -p "$WE/4444444444"; cp -a "$BK/." "$WE/4444444444/"
WE_SUM=$(cd "$WE/4444444444" && find . -type f -print0 | sort -z | xargs -0 sha1sum | sha1sum)
post /library/sync '{}' > /dev/null
bywid() { lib | jq -c --arg w "$1" '[.[] | select(.workshopId == $w) | .videoPath]'; }
check "subscribed after an import: one item, the imported one" "$(bywid 4444444444)" "[\"$IMP/Backed Scene\"]"
check "…no local/ link beside it" "$([ -e "$LIB/local/4444444444" ] || [ -L "$LIB/local/4444444444" ] && echo there || echo none)" none
post /library/delete "$(item "Backed Scene")" > /dev/null
check "the imported one deleted: its source and Steam's folder untouched" \
  "$(cd "$BK" && find . -type f -print0 | sort -z | xargs -0 sha1sum | sha1sum) $(cd "$WE/4444444444" && find . -type f -print0 | sort -z | xargs -0 sha1sum | sha1sum)" "$BK_SUM $WE_SUM"
post /library/sync '{}' > /dev/null
check "…then the subscription comes in as itself" "$(bywid 4444444444) $(readlink "$LIB/local/4444444444")" "[\"$LIB/local/4444444444\"] $WE/4444444444"
post /library/delete "$(item "Backed Scene")" > /dev/null
check "Steam's one deleted: both folders untouched" \
  "$([ -L "$LIB/local/4444444444" ] && echo link) $(cd "$BK" && find . -type f -print0 | sort -z | xargs -0 sha1sum | sha1sum) $(cd "$WE/4444444444" && find . -type f -print0 | sort -z | xargs -0 sha1sum | sha1sum)" " $BK_SUM $WE_SUM"
rm -rf "$WE/4444444444"

echo "== steam: Steam's own Workshop folder is its subscriptions, never imported"
# a second Steam library, known only through Steam's libraryfolders.vdf (WorkshopDownloader.SteamLibraryRoots)
SL=$T/steamlib2; SWC=$SL/steamapps/workshop/content/431960
mkdir -p "$H/.local/share/Steam/steamapps"
printf '"libraryfolders"\n{\n\t"0"\n\t{\n\t\t"path"\t\t"%s"\n\t}\n\t"1"\n\t{\n\t\t"path"\t\t"%s"\n\t}\n}\n' \
  "$H/.local/share/Steam" "$SL" > "$H/.local/share/Steam/steamapps/libraryfolders.vdf"
wevid "$SWC/6666666661" "Steam Video"; scene "$SWC/6666666662" "Steam Scene"; vid "$SL/mine.mp4"
ln -s "$SWC/6666666661" "$T/to-steam"
steamsum() { (cd "$SWC" && find . -type f -print0 | sort -z | xargs -0 sha1sum | sha1sum); }
SWC_SUM=$(steamsum)
subs() { post /library/scan "$(jq -nc --arg p "$1" '{paths: [$p]}')" | jq -c --arg s "$SL/" '[.items[] | [(.path | ltrimstr($s)), .subscription]] | sort'; }
check "Steam's Workshop folder: every item a subscription" "$(subs "$SWC")" \
  '[["steamapps/workshop/content/431960/6666666661",true],["steamapps/workshop/content/431960/6666666662",true]]'
check "a parent of it: the subscriptions, the user's own file beside them not one" "$(subs "$SL")" \
  '[["mine.mp4",false],["steamapps/workshop/content/431960/6666666661",true],["steamapps/workshop/content/431960/6666666662",true]]'
check "a link into it: still a subscription" "$(post /library/scan "$(jq -nc --arg p "$T/to-steam" '{paths: [$p]}')" | jq -c '[.items[].subscription]')" '[true]'
check "the scan says the auto-import is off" "$(post /library/scan "$(jq -nc --arg p "$SL" '{paths: [$p]}')" | jq -c .autoImport)" false
post /library/import-found "$(jq -nc --argjson p "$(P "$SWC/6666666661" "$SWC/6666666662" "$T/to-steam" "$SL/mine.mp4")" '{paths: $p, copy: false}')" > /dev/null
wait_for 30 idle; wait_for 10 has mine
intosteam() { find "$LIB" -type l -print0 | xargs -0 -r realpath -m -- | grep -c "^$SL/steamapps/"; }
check "every path sent: only the user's own file lands" "$(lib | jq -c '[.[].title | select(. == "mine" or . == "Steam Video" or . == "Steam Scene")] | sort')" '["mine"]'
check "…nothing in the library links into Steam's folder" "$(intosteam)" 0
post /library/import-found "$(jq -nc --arg w "$SL" '{paths: [], copy: false, watch: $w}')" > /dev/null
wevid "$SWC/6666666663" "Steam New"; vid "$SL/mine2.mp4"
if wait_for 8 has mine2; then ok "a watched folder holding Steam's: the user's new file comes in"; else bad "a watched folder holding Steam's: the user's new file comes in (proved nothing)"; fi
post /library/watched "$(jq -nc --arg w "$SL" '{path: $w}')" > /dev/null; sleep 1.5
check "…no subscription, old or new" "$(lib | jq -c '[.[].title | select(startswith("Steam "))]')" '[]'
check "…nothing links into Steam's folder" "$(intosteam)" 0
post /library/watched "$(jq -nc --arg w "$SL" '{path: $w, remove: true}')" > /dev/null
rm -rf "$SWC/6666666663"
check "Steam's files are unchanged" "$(steamsum)" "$SWC_SUM"
for t in mine mine2; do post /library/delete "$(item "$t")" > /dev/null; done

echo "== watch"
W=$T/watched; mkdir -p "$W/sub"
vid "$W/a.mp4"; vid "$W/b.mp4"; vid "$W/sub/c.mp4"; wevid "$W/7777777777" "Watched WE"
SW=$(post /library/scan "$(jq -nc --arg p "$W" '{paths: [$p]}')")
post /library/import-found "$(jq -nc --arg w "$W" --argjson p "$(P "$W/a.mp4" "$W/sub/c.mp4" "$W/7777777777")" --argjson s "$(P "$W/b.mp4")" \
  '{paths: $p, copy: false, watch: $w, skip: $s}')" > /dev/null
wait_for 30 idle; wait_for 10 has "Watched WE"
check "the folder is watched (link), its unticked item skipped" "$(api "$U/settings" | jq -c --arg w "$W" '[.watchedFolders[] | select(.path == $w) | [.copy, .skip]]')" \
  "[[false,[\"$W/b.mp4\"]]]"
check "its items carry the folder" "$(meta a | jq -r .watchedFrom) $(meta "Watched WE" | jq -r .watchedFrom)" "$W $W"
post /settings '{"watchedFolders":[]}' > /dev/null
check "POST /settings can't change the list" "$(api "$U/settings" | jq '.watchedFolders | length')" 1
sleep 1.5
check "the unticked item never comes in" "$(item b)" null
vid "$W/d.mp4"
if wait_for 8 has d; then ok "a new file comes in live"; else bad "a new file comes in live"; fi
check "…linked" "$(readlink "$IMP/d/d.mp4")" "$W/d.mp4"
# a file still being written: its write time keeps moving; it comes in only once it settles, whole
vid "$T/e.mp4"; head -c 1000 "$T/e.mp4" > "$W/e.mp4"
for _ in $(seq 1 12); do touch "$W/e.mp4"; sleep 0.2; done
check "a file still being written waits" "$(item e)" null
cat "$T/e.mp4" > "$W/e.mp4"
if wait_for 8 has e; then ok "…and comes in once it settles"; else bad "…and comes in once it settles"; fi
# changed: a linked item stays a link and its stamp follows; a copied folder's copy follows
SIG0=$(meta a | jq -r .sourceSig); vid "$W/a.mp4" red
if wait_for 8 bash -c "[ \"\$(jq -r '.a.sourceSig' '$IMP/index.json')\" != '$SIG0' ]"; then ok "a changed file is imported again"; else bad "a changed file is imported again"; fi
check "…still a link" "$(readlink "$IMP/a/a.mp4")" "$W/a.mp4"
# removed: a link leaves the library and the playlist
post /playlist/state "$(jq -nc --arg a "$IMP/a/a.mp4" --arg d "$IMP/d/d.mp4" '{videoPaths: [$a, $d]}')" > /dev/null
# (the library already hides an item whose link dangles: what proves the removal is its index entry going)
rm "$W/d.mp4"
if wait_for 8 bash -c "[ \"\$(jq -c '.d // null' '$IMP/index.json')\" = null ]"; then ok "a removed file's link leaves the library"; else bad "a removed file's link leaves the library"; fi
check "…its folder and its playlist place too" "$([ -e "$IMP/d" ] && echo left || echo gone) $(api "$U/playlist/state" | jq -c '.videoPaths')" \
  "gone [\"$IMP/a/a.mp4\"]"
check "…and no Undo for it" "$(api "$U/library/undo-depth" | jq .depth)" 0
# a removed Wallpaper Engine folder (a link to the folder)
rm -rf "$W/7777777777"
if wait_for 8 bash -c "[ \"\$(jq -c '.[\"Watched WE\"] // null' '$IMP/index.json')\" = null ]"; then ok "a removed WE folder's link leaves the library"; else bad "a removed WE folder's link leaves the library"; fi
check "…its link gone" "$([ -L "$IMP/Watched WE" ] && echo left || echo gone)" gone
# a folder moved out of the watched one while a file comes in: both are heard, and so is what comes after
wevid "$W/6666666666" "Moved WE"
if wait_for 8 has "Moved WE"; then ok "a new WE folder comes in"; else bad "a new WE folder comes in"; fi
vid "$T/m1.mp4"; vid "$T/m2.mp4"; sleep 2
python3 -I - "$W/6666666666" "$T/moved-out" "$T/m1.mp4" "$W/m1.mp4" <<'EOF'
import os, sys
src, out, new, to = sys.argv[1:]; data = open(new, "rb").read()
os.rename(src, out); open(to, "wb").write(data)
EOF
if wait_for 8 has m1; then ok "a folder moved out: the file written right after comes in"; else bad "a folder moved out: the file written right after comes in"; fi
if wait_for 8 bash -c "[ \"\$(jq -c '.[\"Moved WE\"] // null' '$IMP/index.json')\" = null ]"; then ok "…the moved folder's link leaves the library"; else bad "…the moved folder's link leaves the library"; fi
check "…its files are where the user put them" "$([ -f "$T/moved-out/project.json" ] && echo there)" there
cp "$T/m2.mp4" "$W/m2.mp4"
if wait_for 8 has m2; then ok "…and a later file comes in too"; else bad "…and a later file comes in too"; fi
rm "$W/m1.mp4" "$W/m2.mp4"
# a link whose place a folder with the wallpaper's own files takes (an Undo, a restore) after the pass judged it and before it
# goes (held there): the folder stays, with its entry and its place on the playlist
vid "$W/swapin.mp4"; wait_for 8 has swapin || bad "the file to be taken away didn't come in (proved nothing)"
cp "$W/swapin.mp4" "$T/swapin.mp4"
post /playlist/state "$(jq -nc --arg a "$IMP/a/a.mp4" --arg s "$IMP/swapin/swapin.mp4" '{videoPaths: [$a, $s]}')" > /dev/null
rm "$W/swapin.mp4"
if wait_for 10 grep -q "test: LIASCAPE_TEST_LINK_GONE swapin" "$LOG"; then rm -r "$IMP/swapin"; mkdir "$IMP/swapin"; cp "$T/swapin.mp4" "$IMP/swapin/swapin.mp4"
else bad "the pass isn't held before the link's removal (proved nothing)"; fi
wait_for 8 grep -q "imported/swapin stays" "$LOG" || sleep 1
check "a link whose place a folder with files took before its removal: the folder stays, listed, on the playlist" \
  "$(cmp -s "$T/swapin.mp4" "$IMP/swapin/swapin.mp4" && echo whole) $(item swapin | jq -r .videoPath) $(api "$U/playlist/state" | jq -c '.videoPaths')" \
  "whole $IMP/swapin/swapin.mp4 [\"$IMP/a/a.mp4\",\"$IMP/swapin/swapin.mp4\"]"
post /playlist/state "$(jq -nc --arg a "$IMP/a/a.mp4" '{videoPaths: [$a]}')" > /dev/null
# offline: the folder gone, or reads as empty (an unmounted drive's mount point), removes nothing
# (the moved folder's watcher still hears it: a file written there runs a pass of the missing folder; an edit of the
# listed folder runs one of the empty folder in its place)
mv "$W" "$W.off"; vid "$W.off/x.mp4"
if wait_for 8 grep -q "watch: $W: not there" "$LOG"; then ok "a pass found the folder gone"; else bad "a pass found the folder gone (proved nothing)"; fi
check "a folder that is gone removes nothing" "$(meta a | jq -r .watchedFrom) $(meta c | jq -r .watchedFrom)" "$W $W"
mkdir "$W"; post /library/watched "$(jq -nc --arg w "$W" '{path: $w}')" > /dev/null
if wait_for 8 grep -q "watch: $W: reads as empty" "$LOG"; then ok "a pass found the folder empty"; else bad "a pass found the folder empty (proved nothing)"; fi
check "a folder that reads as empty removes nothing" "$(meta a | jq -r .watchedFrom) $(meta c | jq -r .watchedFrom)" "$W $W"
rmdir "$W"; mv "$W.off" "$W"; rm "$W/x.mp4"
# deleted by the user: never comes back
post /library/delete "$(item c)" > /dev/null
touch "$W/sub/c.mp4"; vid "$W/f.mp4"
wait_for 8 has f
check "an item the user deleted never comes back" "$(item c)" null
check "…its source is still there" "$([ -f "$W/sub/c.mp4" ] && echo there)" there
# a scene waits for "Play scenes"
post /settings '{"allowScenes":false}' > /dev/null
scene "$W/8888888888" "Watched Scene"; sleep 2
check "a scene waits while Play scenes is off" "$(item "Watched Scene")" null
post /settings '{"allowScenes":true}' > /dev/null
if wait_for 8 has "Watched Scene"; then ok "…and comes in once it's on"; else bad "…and comes in once it's on"; fi
# "Add new wallpapers to the playlist"
post /settings '{"autoAddLibraryToPlaylist":true}' > /dev/null
vid "$W/g.mp4"
inbar() { [ "$(api "$U/playlist/state" | jq -c --arg g "$1" '[.videoPaths[] | select(. == $g)] | length')" = 1 ]; }
if wait_for 8 inbar "$IMP/g/g.mp4"; then ok "a watched folder's new item joins the playlist"; else bad "a watched folder's new item joins the playlist"; fi
post /settings '{"autoAddLibraryToPlaylist":false}' > /dev/null
# a copy-mode folder: a changed file's copy follows; a removed one's copy stays as the user's own
W2=$T/copied; mkdir -p "$W2"; vid "$W2/h.mp4"; vid "$W2/i.mp4"
post /library/import-found "$(jq -nc --arg w "$W2" --argjson p "$(P "$W2/h.mp4" "$W2/i.mp4")" '{paths: $p, copy: true, watch: $w}')" > /dev/null
wait_for 30 idle; wait_for 10 has i
vid "$W2/h.mp4" red
if wait_for 8 bash -c "cmp -s '$W2/h.mp4' '$IMP/h/h.mp4'"; then ok "a copy follows its changed file"; else bad "a copy follows its changed file"; fi
rm "$W2/i.mp4"
if wait_for 8 bash -c "[ \"\$(jq -r '.i.watchedFrom' '$IMP/index.json')\" = null ]"; then ok "a removed file's copy is no longer the folder's"; else bad "a removed file's copy is no longer the folder's"; fi
check "…and stays in the library" "$(item i | jq -r .videoPath)" "$IMP/i/i.mp4"
echo "== open: a watched folder's linked file in the user's own app"
# POST /open/media: the watched folders count as roots for where a library link resolves (xdg-open: the stub on PATH)
openst() { : > "$OPENED"; api -o /dev/null -w '%{http_code}' -X POST "$U/open/media" -d "$(jq -nc --arg p "$1" '{path: $p}')"; }
opened() { for _ in $(seq 1 30); do [ -s "$OPENED" ] && break; sleep 0.1; done; tr '\n' '|' < "$OPENED"; }
check "a watched folder's linked file opens" "$(openst "$IMP/a/a.mp4")" 200
check "…xdg-open got its file in the watched folder" "$(opened)" "argc=1|arg=$W/a.mp4|"
mkdir -p "$T/outside/media" "$IMP/manual"; vid "$T/outside/media/o.mp4"; ln -s "$T/outside/media/o.mp4" "$IMP/manual/o.mp4"
check "a library link to a file outside every root is still refused" "$(openst "$IMP/manual/o.mp4")" 403
check "a watched folder's file asked for by its own path is refused (only library paths)" "$(openst "$W/a.mp4")" 403
sleep 0.5; check "…nothing was opened" "$(tr '\n' '|' < "$OPENED")" ""
# unwatching keeps the items and stops the pickup
post /library/watched "$(jq -nc --arg w "$W" '{path: $w, remove: true}')" > /dev/null
check "a folder no longer watched is no longer a root" "$(openst "$IMP/a/a.mp4")" 403
rm -rf "$IMP/manual"
vid "$W/j.mp4"; sleep 2
check "unwatched: nothing new comes in" "$(item j)" null
check "…its items stay" "$(item a | jq -r .videoPath)" "$IMP/a/a.mp4"
check "nothing was ever deleted from a watched folder" "$(ls "$W" | sort | tr '\n' ' ')" "8888888888 a.mp4 b.mp4 e.mp4 f.mp4 g.mp4 j.mp4 sub "
stopbe

echo "== watch without events (a mount that sends none): the periodic pass"
startbe LIASCAPE_WATCH_NO_EVENTS=1 LIASCAPE_WATCH_DEBOUNCE_MS=300 LIASCAPE_WATCH_STABLE_MS=500 LIASCAPE_WATCH_RESCAN_MS=1500
vid "$W2/k.mp4"
if wait_for 10 has k; then ok "a new file comes in by the periodic pass"; else bad "a new file comes in by the periodic pass"; fi
stopbe

echo "== watch: the same file, or a different one, back at a copy's path"
startbe LIASCAPE_WATCH_DEBOUNCE_MS=300 LIASCAPE_WATCH_STABLE_MS=500 LIASCAPE_WATCH_RESCAN_MS=1500
WB=$T/back; mkdir -p "$WB"; vid "$WB/stays.mp4"; vid "$WB/back.mp4"; touch -d '1 hour ago' "$WB/back.mp4"
post /library/watched "$(jq -nc --arg w "$WB" '{path: $w, copy: true}')" > /dev/null
wait_for 10 has back; OLD=$(sha1sum < "$IMP/back/back.mp4")
letgo() { [ "$(meta back | jq -r .watchedFrom)" = null ]; }
mv "$WB/back.mp4" "$T/back.aside"
if wait_for 8 letgo; then ok "the copy is let go with its file"; else bad "the copy is let go with its file (proved nothing)"; fi
mv "$T/back.aside" "$WB/back.mp4"
theirs() { [ "$(meta back | jq -r .watchedFrom)" = "$WB" ]; }
if wait_for 8 theirs; then ok "the same file back: its copy is the folder's again"; else bad "the same file back: its copy is the folder's again"; fi
check "…no second item" "$(lib | jq '[.[] | select(.title | startswith("back"))] | length')" 1
rm "$WB/back.mp4"; wait_for 8 letgo
vid "$WB/back.mp4" red
newback() { cmp -s "$WB/back.mp4" "$IMP/back (1)/back (1).mp4" && [ "$(meta "back (1)" | jq -r .watchedFrom)" = "$WB" ]; }
if wait_for 8 newback; then ok "a different file there comes in as an item of its own"; else bad "a different file there comes in as an item of its own"; fi
check "…the user's copy as it was, no longer the folder's" "$(sha1sum < "$IMP/back/back.mp4") $(meta back | jq -r .watchedFrom)" "$OLD null"
vid "$WB/back.mp4" green
if wait_for 8 newback; then ok "…and follows its file from then on"; else bad "…and follows its file from then on"; fi
check "…the user's copy still as it was, two items in all" "$(sha1sum < "$IMP/back/back.mp4") $(lib | jq '[.[] | select(.title | startswith("back"))] | length')" "$OLD 2"
post /library/watched "$(jq -nc --arg w "$WB" '{path: $w, remove: true}')" > /dev/null
stopbe

echo "== watch: back with a new date (a sync that deletes and writes again, a restored backup): read against the copy"
startbe LIASCAPE_WATCH_DEBOUNCE_MS=300 LIASCAPE_WATCH_STABLE_MS=500 LIASCAPE_WATCH_RESCAN_MS=1500
ND=$T/newdate; NS=$T/newdate-src; mkdir -p "$ND" "$NS/nl" "$NS/nw/sub"
vid "$NS/nv.mp4"; cp "$NS/nv.mp4" "$NS/nm.m4v"; pic "$NS/np.png"; pic "$NS/nj.jpg"
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=red:s=32x32:rate=4:duration=1" "$NS/ng.gif"
jq -n '{Title: "nl", Type: 1, FileName: "v.mp4"}' > "$NS/nl/LivelyInfo.json"; vid "$NS/nl/v.mp4" red
jq -n '{Title: "nz", Type: 1, FileName: "v.mp4"}' > "$T/nz.json"
python3 -I -c 'import sys, zipfile; z = zipfile.ZipFile(sys.argv[1], "w"); z.write(sys.argv[2], "LivelyInfo.json"); z.write(sys.argv[3], "v.mp4"); z.close()' "$NS/nz.zip" "$T/nz.json" "$NS/nv.mp4"
wevid "$NS/nw" nw; pic "$NS/nw/nw.jpg"; echo one > "$NS/nw/sub/note"   # nw.jpg: the name the copy's card picture takes
cp -r "$NS/." "$ND/"; vid "$ND/anchor.mp4"; find "$ND" -exec touch -d '1 hour ago' {} +
post /library/watched "$(jq -nc --arg w "$ND" '{path: $w, copy: true}')" > /dev/null
ALL='["ng","nj","nl","nm","np","nv","nw","nz"]'
# the folder's items by name, and every item of these names
folders() { jq -c --arg w "$ND" '[to_entries[] | select(.value.watchedFrom == $w and .key != "anchor") | .key] | sort' "$IMP/index.json"; }
every() { jq -c '[keys[] | select(test("^n[gjlmpvwz]( |$)"))]' "$IMP/index.json"; }
is() { [ "$($1)" = "$2" ]; }
if wait_for 20 is folders "$ALL"; then ok "a file of every kind is copied in"; else bad "a file of every kind is copied in — $(folders)"; fi
wait_for 10 idle
S0=$(meta anchor | jq -r .sourceSig); touch "$ND/anchor.mp4"
touched() { [ "$(meta anchor | jq -r .sourceSig)" != "$S0" ]; }
wait_for 8 touched; sleep 1
check "a file that never left, only touched, stays one item" "$(jq -c '[keys[] | select(startswith("anchor"))]' "$IMP/index.json")" '["anchor"]'
goes() { find "$ND" -mindepth 1 -maxdepth 1 ! -name anchor.mp4 -exec rm -r {} +; wait_for 8 is folders '[]'; }
goes; check "they go: every copy stays, let go" "$(folders) $(every)" "[] $ALL"
cp -r "$NS/." "$ND/"
if wait_for 12 is folders "$ALL"; then ok "back with new dates, each copy is the folder's again"; else bad "back with new dates, each copy is the folder's again — $(folders)"; fi
sleep 1.5; check "…no second item of any kind" "$(every)" "$ALL"
check "…its state is the file's new one" "$(meta nv | jq -r .sourceSig | cut -d: -f1) $([ "$(meta nv | jq -r .sourceSig)" = "$(jq -r .nm.sourceSig "$IMP/index.json")" ] && echo same || echo own)" "$(stat -c %s "$NS/nv.mp4") own"
# a copy that can't be read for now (another program holds its lock) is neither the same nor another
goes; exec 9< "$IMP/nv/nv.mp4"; flock -x 9; cp "$NS/nv.mp4" "$NS/nm.m4v" "$ND/"
if wait_for 8 grep -q "can't be compared with imported/nv yet" "$LOG"; then ok "a copy that can't be read isn't compared"; else bad "a copy that can't be read isn't compared (proved nothing)"; fi
sleep 2; check "…and stays as it is, no second item" "$(folders) $(every)" "[\"nm\"] $ALL"
flock -u 9; exec 9<&-
if wait_for 8 is folders '["nm","nv"]'; then ok "…until it can be read: the folder's again"; else bad "…until it can be read: the folder's again — $(folders)"; fi
# deleted by the user while its file is back but not compared yet
goes; exec 9< "$IMP/nm/nm.mp4"; flock -x 9; cp "$NS/nm.m4v" "$ND/"
wait_for 8 grep -q "can't be compared with imported/nm yet" "$LOG"; post /library/delete "$(item nm)" > /dev/null
flock -u 9; exec 9<&-; sleep 3
check "one deleted before its file could be compared never comes back" "$(every)" '["ng","nj","nl","np","nv","nw","nz"]'
# the same size, other content: a file's last byte, a file deep in a Wallpaper Engine folder, a package's wallpaper
cp -r "$NS/nw" "$NS/nl" "$NS/nz.zip" "$NS/nv.mp4" "$ND/"
flip() { python3 -I -c 'import sys; f = open(sys.argv[1], "r+b"); f.seek(-1, 2); b = f.read(1); f.seek(-1, 2); f.write(bytes([b[0] ^ 1]))' "$1"; }
flip "$ND/nv.mp4"; echo two > "$ND/nw/sub/note"; flip "$ND/nl/v.mp4"
vid "$T/nz.mp4"; flip "$T/nz.mp4"
python3 -I -c 'import sys, zipfile; z = zipfile.ZipFile(sys.argv[1], "w"); z.write(sys.argv[2], "LivelyInfo.json"); z.write(sys.argv[3], "v.mp4"); z.close()' "$ND/nz.zip" "$T/nz.json" "$T/nz.mp4"
OTHERS='["nl (1)","nv (1)","nw (1)","nz (1)"]'
if wait_for 12 is folders "$OTHERS"; then ok "the same size but other content: an item of its own"; else bad "the same size but other content: an item of its own — $(folders)"; fi
check "…beside the user's copies as they were" "$(every) $(cmp -s "$NS/nl/v.mp4" "$IMP/nl/nl.mp4" && cmp -s "$NS/nv.mp4" "$IMP/nv/nv.mp4" && cmp -s "$NS/nv.mp4" "$IMP/nz/nz.mp4" && cat "$IMP/nw/sub/note")" \
  '["ng","nj","nl","nl (1)","np","nv","nv (1)","nw","nw (1)","nz","nz (1)"] one'
post /library/watched "$(jq -nc --arg w "$ND" '{path: $w, remove: true}')" > /dev/null
stopbe

echo "== watch: a folder watched inside another watched folder"
startbe LIASCAPE_WATCH_DEBOUNCE_MS=300 LIASCAPE_WATCH_STABLE_MS=500 LIASCAPE_WATCH_RESCAN_MS=1500
NO=$T/nest; NI=$NO/in; mkdir -p "$NI"; vid "$NI/n1.mp4"; vid "$NI/n2.mp4"
watch() { post /library/watched "$(jq -nc --arg w "$1" --argjson r "${2:-false}" '{path: $w, remove: $r}')" > /dev/null; }
watch "$NI"; wait_for 10 has n1; wait_for 10 has n2; watch "$NO"
vid "$NO/n3.mp4"; wait_for 10 has n3
check "one item each, the inner folder's its own" "$(meta n1 | jq -r .watchedFrom) $(meta n3 | jq -r .watchedFrom) $(lib | jq '[.[] | select(.title | test("^n[0-9]"))] | length')" "$NI $NO 3"
post /library/delete "$(item n1)" > /dev/null
vid "$NO/n4.mp4"; wait_for 10 has n4; sleep 2   # the outer folder's next passes
check "an item deleted from the inner folder never comes back through the outer one" "$(item n1)" null
check "…its source is still there" "$([ -f "$NI/n1.mp4" ] && echo there)" there
watch "$NI" true; sleep 2
check "…nor once the inner folder is watched no more" "$(item n1)" null
watch "$NI"
if wait_for 10 has n1; then ok "the inner folder removed and added again brings it back"; else bad "the inner folder removed and added again brings it back"; fi
post /library/trash "$(jq -nc --argjson i "$(item n2)" '{items: [$i]}')" > /dev/null; sleep 2
check "a trashed one stays out too" "$(item n2)" null
post /library/undo '{}' > /dev/null
if wait_for 5 has n2; then ok "…and its Undo brings it back"; else bad "…and its Undo brings it back"; fi
sleep 2; check "…for good, once" "$(lib | jq '[.[] | select(.title | startswith("n2"))] | length')" 1
watch "$NI" true; watch "$NO" true
stopbe

echo "== watch: a file with no bytes yet"
startbe LIASCAPE_WATCH_DEBOUNCE_MS=300 LIASCAPE_WATCH_STABLE_MS=500 LIASCAPE_WATCH_RESCAN_MS=1500
WE0=$T/empty; mkdir -p "$WE0"; vid "$WE0/z1.mp4"
: > "$WE0/z2.mp4"; : > "$WE0/z3.png"; : > "$WE0/z4.gif"
post /library/watched "$(jq -nc --arg w "$WE0" '{path: $w}')" > /dev/null
wait_for 10 has z1; sleep 3   # settled long since, passes after that
check "files with no bytes stay out" "$(jq -c '[keys[] | select(startswith("z"))]' "$IMP/index.json")" '["z1"]'
check "…and nothing is told" "$(api "$U/library/import-failures" | jq -c --arg d "$WE0/" '[.failures[] | select(.path | startswith($d)) | .name]')" "[]"
vid "$T/z2.mp4"; cat "$T/z2.mp4" > "$WE0/z2.mp4"
if wait_for 8 has z2; then ok "one that gets its bytes comes in on its own"; else bad "one that gets its bytes comes in on its own"; fi
pic "$T/z3.png"; mv "$T/z3.png" "$WE0/z3.png"
if wait_for 8 has z3; then ok "…as does one a finished file is moved over"; else bad "…as does one a finished file is moved over"; fi
SIGZ=$(meta z1 | jq -r .sourceSig); : > "$WE0/z1.mp4"; sleep 2.5
check "one emptied to be written again waits, still in the library" "$(meta z1 | jq -r .sourceSig)" "$SIGZ"
vid "$WE0/z1.mp4" red
rewritten() { [ "$(meta z1 | jq -r .sourceSig)" = "$(stat -c %s "$WE0/z1.mp4"):$(meta z1 | jq -r .sourceSig | cut -d: -f2)" ]; }
if wait_for 8 rewritten; then ok "…and is imported again once it is written"; else bad "…and is imported again once it is written"; fi
check "the one that stays empty is still out, untouched" "$(meta z4) $(stat -c %s "$WE0/z4.gif")" "null 0"
post /library/watched "$(jq -nc --arg w "$WE0" '{path: $w, remove: true}')" > /dev/null
stopbe

echo "== watch: every way out of the library: unsubscribed, deleted with its subscription, a removal that fails"
startbe LIASCAPE_WATCH_DEBOUNCE_MS=300 LIASCAPE_WATCH_STABLE_MS=500 LIASCAPE_WATCH_RESCAN_MS=1500
WX=$T/ways; mkdir -p "$WX"; wevid "$WX/u" "Way U" 7000000001; wevid "$WX/d" "Way D" 7000000002; wevid "$WX/k" "Way K" 7000000003
post /library/watched "$(jq -nc --arg w "$WX" '{path: $w}')" > /dev/null
wait_for 10 has "Way U"; wait_for 10 has "Way D"; wait_for 10 has "Way K"; wait_for 10 idle
leftout() { api "$U/settings" | jq -c --arg w "$WX" '[.watchedFolders[] | select(.path == $w) | .skip[] | ltrimstr($w + "/")] | sort'; }
post /workshop/unsubscribe '{"workshopId":"7000000001","title":"Way U"}' > /dev/null; sleep 2.5
check "Browse's Unsubscribe: the wallpaper stays out" "$(item "Way U") $(leftout)" 'null ["u"]'
post /library/undo '{}' > /dev/null
if wait_for 5 has "Way U"; then ok "…its Undo brings it back"; else bad "…its Undo brings it back"; fi
post /workshop/delete-from-source "$(jq -nc --argjson i "$(item "Way D")" '{items: [$i]}')" > /dev/null; sleep 2.5
check "Delete and unsubscribe: the same" "$(item "Way D")" null
post /library/undo '{}' > /dev/null
if wait_for 5 has "Way D"; then ok "…its Undo brings it back"; else bad "…its Undo brings it back"; fi
sleep 2; check "…for good, once each" "$(lib | jq '[.[] | select(.title | startswith("Way "))] | length')" 3
# the trash can't be made: nothing leaves
mv "$LIB/.trash" "$T/trash.aside" 2>/dev/null; echo file > "$LIB/.trash"
FAILED=$(post /workshop/delete-from-source "$(jq -nc --argjson i "$(item "Way K")" '{items: [$i]}')" | jq '.failed | length'); FAILED="$FAILED $(post /library/trash "$(jq -nc --argjson i "$(item "Way K")" '{items: [$i]}')" | jq '.failed | length')"
rm "$LIB/.trash"; mv "$T/trash.aside" "$LIB/.trash" 2>/dev/null
check "a removal that fails: the item stays, its folder not left out" "$FAILED $(has "Way K" && echo here) $(leftout | jq -c 'index("k")')" "1 1 here null"
# last, so nothing here is asked of Steam after its Undo window
post /library/watched "$(jq -nc --arg w "$WX" '{path: $w, remove: true}')" > /dev/null
stopbe

echo "== watch: a folder watched on its own and linked into another watched folder"
startbe LIASCAPE_WATCH_DEBOUNCE_MS=300 LIASCAPE_WATCH_STABLE_MS=500 LIASCAPE_WATCH_RESCAN_MS=1500
KI=$T/kin; KO=$T/kout; mkdir -p "$KI" "$KO"; vid "$KI/k1.mp4"; vid "$KI/k2.mp4"; wevid "$KI/kw" kwe; ln -s "$KI" "$KO/link"
watch "$KI"; wait_for 10 has k1; wait_for 10 has k2; wait_for 10 has kwe; watch "$KO"
vid "$KO/k3.mp4"; wait_for 10 has k3
KS() { lib | jq -c '[.[].title | select(test("^k([0-9]|we)( |$)"))] | sort'; }
check "one item each" "$(KS)" '["k1","k2","k3","kwe"]'
post /library/delete "$(item k1)" > /dev/null; post /library/delete "$(item kwe)" > /dev/null
vid "$KO/k4.mp4"; wait_for 10 has k4; sleep 2
check "deleted ones never come back through the link" "$(KS)" '["k2","k3","k4"]'
check "…Settings counts them for their own folder only" "$(api "$U/settings" | jq -c --arg a "$KI" --arg b "$KO" '[.watchedFolders[] | select(.path == $a or .path == $b) | [.path == $a, (.skip | length)]] | sort')" '[[false,0],[true,2]]'
watch "$KI" true; sleep 2; check "…nor once their folder is watched no more" "$(KS)" '["k2","k3","k4"]'
watch "$KI"; k1we() { has k1 && has kwe; }
if wait_for 10 k1we; then ok "their folder removed and added again brings them back"; else bad "their folder removed and added again brings them back"; fi
watch "$KI" true; watch "$KO" true
stopbe

echo "== watch: another Workshop item at a let-go copy's path, which the library has already"
startbe LIASCAPE_WATCH_DEBOUNCE_MS=300 LIASCAPE_WATCH_STABLE_MS=500 LIASCAPE_WATCH_RESCAN_MS=1500
WK=$T/other-id; mkdir -p "$WK"; vid "$WK/wk.mp4"; wevid "$WK/it" "Id One" 7100000001; wevid "$WE/7100000002" "Id Two" 7100000002
ln -s "$WE/7100000002" "$LIB/local/7100000002"
jq '."7100000002" = {title: "Id Two", workshopId: "7100000002"}' "$LIB/local/index.json" > "$T/li" && cat "$T/li" > "$LIB/local/index.json"
post /library/watched "$(jq -nc --arg w "$WK" '{path: $w, copy: true}')" > /dev/null; wait_for 10 has "Id One"; wait_for 10 idle
rm -r "$WK/it"; idfree() { [ "$(meta "Id One" | jq -r .watchedFrom)" = null ]; }; wait_for 8 idfree
cp -r "$WE/7100000002" "$WK/.it"; echo more > "$WK/.it/note"; mv "$WK/.it" "$WK/it"; vid "$WK/wk2.mp4"; wait_for 10 has wk2; sleep 2
check "it is in the library once, the copy as it was" "$(lib | jq -c '[.[] | select(.workshopId == "7100000002" or .workshopId == "7100000001") | .title] | sort') $(idfree && echo "let go")" '["Id One","Id Two"] let go'
post /library/watched "$(jq -nc --arg w "$WK" '{path: $w, remove: true}')" > /dev/null
rm "$LIB/local/7100000002"; stopbe

echo "== drive: one mounted on a sub-folder of a watched folder goes away and comes back"
# a drive = a tmpfs of its own, mounted under the watched folder as the same file system each time (a bind mount of it)
drive() { mkdir -p "$T/drives/$1"; mount -t tmpfs "$1" "$T/drives/$1" || bad "can't mount a tmpfs (proved nothing)"; }
plug() { mkdir -p "$2"; mount --bind "$T/drives/$1" "$2"; }
pull() { umount "$1" || umount -l "$1"; }
WD=$T/wd; WDC=$T/wdc; mkdir -p "$WD/plain" "$WDC"; vid "$WD/v1.mp4"; vid "$WD/plain/v2.mp4"; vid "$WDC/v8.mp4"
drive dk; drive dr; drive dl; drive dc; drive other
vid "$T/drives/dk/v3.mp4"; vid "$T/drives/dk/v4.mp4"; wevid "$T/drives/dk/we" "Drive WE"; vid "$T/drives/dr/v5.mp4"; vid "$T/drives/dl/v6.mp4"; vid "$T/drives/dc/v7.mp4"
mkdir "$T/drives/dl/pics"; vid "$T/drives/dl/pics/va.mp4"
vid "$T/drives/other/v9.mp4"
plug dk "$WD/disk"; plug dr "$WD/USB KEY"; plug dl "$T/elsewhere"; ln -s "$T/elsewhere" "$WD/link"; plug dc "$WDC/disk"
DRV_SUM() { (cd "$T/drives" && find . -type f -print0 | sort -z | xargs -0 sha1sum | sha1sum); }
driveup() { startbe LIASCAPE_WATCH_DEBOUNCE_MS=300 LIASCAPE_WATCH_STABLE_MS=500 LIASCAPE_WATCH_RESCAN_MS=1000; }
driveup
post /library/watched "$(jq -nc --arg w "$WD" '{path: $w, copy: false}')" > /dev/null
post /library/watched "$(jq -nc --arg w "$WDC" '{path: $w, copy: true}')" > /dev/null
for v in v1 v2 v3 v4 v5 v6 v7 v8 va "Drive WE"; do wait_for 15 has "$v" || bad "$v didn't come in (proved nothing)"; done; wait_for 10 idle
V3=$IMP/v3/v3.mp4; WEV="$IMP/Drive WE/v.mp4"
post /library/volume "$(jq -nc --arg p "$V3" '{path: $p, intValue: 37}')" > /dev/null
post /library/speed "$(jq -nc --arg p "$IMP/v5/v5.mp4" '{path: $p, doubleValue: 1.5}')" > /dev/null
post /library/volume "$(jq -nc --arg p "$WEV" '{path: $p, intValue: 21}')" > /dev/null
BAR=$(jq -nc --arg i "$IMP" --arg we "$WEV" '[$i + "/v1/v1.mp4", $i + "/v3/v3.mp4", $i + "/v5/v5.mp4", $we, $i + "/v6/v6.mp4", $i + "/v2/v2.mp4"]')
post /playlist/state "$(jq -nc --argjson b "$BAR" '{videoPaths: $b}')" > /dev/null
bar() { api "$U/playlist/state" | jq -c .videoPaths; }
DK() { jq -c '[.v3.volume, .v5.speed, ."Drive WE".volume, (.v6 != null), .v7.watchedFrom != null, .v4 != null]' "$IMP/index.json"; }
listed() { lib | jq -c '[.[].title | select(test("^(v[1-9]|Drive WE)( |$)"))] | sort'; }
ALL='["Drive WE","v1","v2","v3","v4","v5","v6","v7","v8"]'
alllisted() { [ "$(listed)" = "$ALL" ]; }
check "the drives' wallpapers are in, with settings of their own" "$(DK) $(bar)" "[37,1.5,21,true,true,true] $BAR"
check "…each remembers its drive, the others none" "$(jq -c '[.v3, .v5, .v6, .v1, .v2 | .driveAt]' "$IMP/index.json")" "[\"$WD/disk\",\"$WD/USB KEY\",\"$T/elsewhere\",$(jq -c '.v1.driveAt' "$IMP/index.json"),$(jq -c '.v1.driveAt' "$IMP/index.json")]"
SUM=$(DRV_SUM)
pull "$WD/disk"; pull "$WD/USB KEY"; rmdir "$WD/USB KEY"; pull "$T/elsewhere"; pull "$WDC/disk"
if [ -z "$(ls -A "$WD/disk")" ] && [ ! -e "$WD/USB KEY" ]; then ok "the drives are away: one's mount point empty, one's gone"; else bad "the drives are away (proved nothing)"; fi
rm "$WD/plain/v2.mp4"                                     # deleted meanwhile, for real: the pass that proves it ran
v2gone() { [ "$(meta v2)" = null ]; }
if wait_for 10 v2gone; then ok "a file deleted while the drives are away leaves the library"; else bad "a file deleted while the drives are away leaves the library"; fi
sleep 2.5
BAR=$(jq -c 'del(.[-1])' <<<"$BAR")
check "the drives' wallpapers keep their entries and settings, the copy its folder" "$(DK)" "[37,1.5,21,true,true,true]"
check "…and their places on the playlist" "$(bar)" "$BAR"
check "…a loose file's card stays in the Library, a Wallpaper Engine folder's is back with its drive" "$(listed)" '["v1","v3","v4","v5","v6","v7","v8"]'
check "…applying one says it isn't there" "$(post /apply "$(jq -nc --arg p "$V3" '{path: $p}')" | grep -o "the drive it is on isn't connected")" "the drive it is on isn't connected"
# another drive on that folder, and an empty one
plug other "$WD/disk"; if wait_for 10 has v9; then ok "another drive in that place: its own file comes in"; else bad "another drive in that place: its own file comes in"; fi
sleep 1.5; check "…the first one's wallpapers stay" "$(DK)" "[37,1.5,21,true,true,true]"
pull "$WD/disk"; mount -t tmpfs nothing "$WD/disk"; sleep 2.5
check "an empty drive in that place: they stay, as the other one's" "$(DK) $(meta v9 | jq -c '.watchedFrom != null')" "[37,1.5,21,true,true,true] true"
pull "$WD/disk"
post /library/delete "$(item v9)" > /dev/null; plug other "$WD/disk"; sleep 2.5
check "one deleted while its drive is away stays out when that is back, its file kept" "$(meta v9) $([ -f "$WD/disk/v9.mp4" ] && echo there)" "null there"
pull "$WD/disk"
stopbe; driveup; sleep 2.5
check "after a restart with the drives away: the same" "$(DK) $(bar)" "[37,1.5,21,true,true,true] $BAR"
plug dk "$WD/disk"; plug dr "$WD/USB KEY"; plug dl "$T/elsewhere"; plug dc "$WDC/disk"
ALL='["Drive WE","v1","v3","v4","v5","v6","v7","v8"]'
if wait_for 10 alllisted; then ok "the drives back: every wallpaper is listed again, once"; else bad "the drives back: every wallpaper is listed again, once — $(listed)"; fi
sleep 2; check "…with the same settings and places on the playlist, none imported again" "$(DK) $(bar) $(listed)" "[37,1.5,21,true,true,true] $BAR $ALL"
check "nothing on the drives was touched" "$(DRV_SUM)" "$SUM"
# another one mounted over a folder of the drive a link leads to: outside the watched folder, hiding the file all the same
mount -t tmpfs over "$T/elsewhere/pics" && : > "$T/elsewhere/pics/note"; sleep 2.5
check "a drive mounted over a folder of a linked drive: the file it hides stays" "$([ -e "$T/elsewhere/pics/va.mp4" ] || echo hidden) $(meta va | jq -c '.watchedFrom != null')" "hidden true"
pull "$T/elsewhere/pics"
# deleted for real, with the drive there
rm "$WD/disk/v4.mp4"; v4gone() { [ "$(meta v4)" = null ]; }
if wait_for 10 v4gone; then ok "a file deleted from the drive leaves the library"; else bad "a file deleted from the drive leaves the library"; fi
rm "$WD/link"; v6gone() { [ "$(meta v6)" = null ]; }
if wait_for 10 v6gone; then ok "a link to a drive's folder deleted: its wallpapers leave"; else bad "a link to a drive's folder deleted: its wallpapers leave"; fi
check "…the drive's file stays" "$([ -f "$T/elsewhere/v6.mp4" ] && echo there)" there
rm "$WDC/disk/v7.mp4"; v7free() { [ "$(meta v7 | jq -c '[. != null, .watchedFrom]')" = '[true,null]' ] && [ -f "$IMP/v7/v7.mp4" ]; }
touch "$WDC/disk/more"; if wait_for 10 v7free; then ok "a copy's file deleted from the drive: the copy is the user's"; else bad "a copy's file deleted from the drive: the copy is the user's"; fi
# deleted while the drive is away: known once it is back
pull "$WD/USB KEY"; rmdir "$WD/USB KEY"; rm "$T/drives/dr/v5.mp4"; touch "$T/drives/dr/rest"; sleep 2; v5gone() { [ "$(meta v5)" = null ]; }
if v5gone; then bad "a file deleted on a drive that is away leaves only once it is back"; else ok "a file deleted on a drive that is away stays until it is back"; fi
plug dr "$WD/USB KEY"; if wait_for 10 v5gone; then ok "…and leaves then"; else bad "…and leaves then"; fi
# a drive mounted over a folder whose files were there before hides them; its files moved off it are the folder's own
plug other "$WD/plain"; vid "$WD/vx.mp4"; wait_for 10 has vx
pull "$WD/plain"; vid "$WD/plain/v2.mp4"; wait_for 10 has v2; post /library/volume "$(jq -nc --arg p "$IMP/v2/v2.mp4" '{path: $p, intValue: 44}')" > /dev/null
plug other "$WD/plain"; sleep 2.5; pull "$WD/plain"; if wait_for 10 has v2; then :; fi
check "a drive mounted over a folder: the files it hides keep their settings" "$(meta v2 | jq -c .volume)" 44
mkdir "$T/onto"; cp -a "$WD/disk/v3.mp4" "$T/onto/"; pull "$WD/disk"; cp -a "$T/onto/v3.mp4" "$WD/disk/"
off() { [ "$(meta v3 | jq -c .driveAt)" = "$(meta v1 | jq -c .driveAt)" ]; }
if wait_for 10 off; then ok "a file copied off the drive into its place: no longer the drive's"; else bad "a file copied off the drive into its place: no longer the drive's"; fi
check "…the same item" "$(meta v3 | jq -c .volume)" 37
rm "$WD/disk/v3.mp4"; v3gone() { [ "$(meta v3)" = null ]; }
if wait_for 10 v3gone; then ok "…and it leaves once deleted"; else bad "…and it leaves once deleted"; fi
# an entry from before drives were remembered: the next pass writes it down
plug dk "$WD/disk"; wait_for 10 has v3
stopbe; jq 'del(.v3.driveAt, .v3.driveId)' "$IMP/index.json" > "$T/ix" && cat "$T/ix" > "$IMP/index.json"; driveup
knows() { [ "$(meta v3 | jq -r .driveAt)" = "$WD/disk" ]; }
if wait_for 10 knows; then ok "an entry with no drive named gets it"; else bad "an entry with no drive named gets it"; fi
for w in "$WD" "$WDC"; do post /library/watched "$(jq -nc --arg w "$w" '{path: $w, remove: true}')" > /dev/null; done
stopbe
for m in "$WD/disk" "$WD/USB KEY" "$T/elsewhere" "$WDC/disk" "$T"/drives/*; do umount "$m" 2>/dev/null; done

echo "== drive: back under another mount name"
# stand-in drives with a UUID: a tmpfs whose source is a file the run's own /dev/disk/by-uuid names
mkdir -p "$T/dev"; mount -t tmpfs uuids /dev/disk/by-uuid || bad "can't stand in for /dev/disk/by-uuid (proved nothing)"
known() { mkdir -p "$T/drives/$1"; : > "$T/dev/$2"; ln -sf "$T/dev/$2" "/dev/disk/by-uuid/UUID-$2"; mount -t tmpfs "$T/dev/$2" "$T/drives/$1" || bad "can't mount a tmpfs (proved nothing)"; }
longer() { vid "$1" red; head -c "$2" /dev/zero >> "$1"; }   # another file by its size
MM=$T/mounts; ME=$T/media; MC=$T/mediac; MU=$T/usb; mkdir -p "$MM" "$MC"; ln -s "$MM" "$ME"   # the watched folder reached through a link
vid "$MM/w0.mp4"; vid "$MC/w9.mp4"
known ka ka; known kb kb; known kc kc; known ku ku; drive kn
KA=$T/drives/ka
for v in w1 w2 w3 w4 w5; do vid "$KA/$v.mp4"; done; wevid "$KA/sub/we" "Moved WE"
longer "$T/drives/kb/w1.mp4" 5000; longer "$T/drives/kb/w8.mp4" 300; vid "$T/drives/kc/w7.mp4"; vid "$T/drives/kn/wn.mp4"; vid "$T/drives/ku/wu.mp4"
plug ka "$MM/USB"; plug kn "$MM/NOID"; plug kc "$MC/USB"; plug ku "$MU"
driveup
post /library/watched "$(jq -nc --arg w "$ME" '{path: $w, copy: false}')" > /dev/null
post /library/watched "$(jq -nc --arg w "$MC" '{path: $w, copy: true}')" > /dev/null
post /library/watched "$(jq -nc --arg w "$MU" '{path: $w, copy: false}')" > /dev/null
for v in w0 w1 w2 w3 w4 w5 w7 w9 wn wu "Moved WE"; do wait_for 15 has "$v" || bad "$v didn't come in (proved nothing)"; done; wait_for 10 idle
vol() { post /library/volume "$(jq -nc --arg p "$1" --argjson v "$2" '{path: $p, intValue: $v}')" > /dev/null; }
vol "$IMP/w1/w1.mp4" 31; vol "$IMP/w2/w2.mp4" 32; vol "$IMP/Moved WE/v.mp4" 33; vol "$IMP/w7/w7.mp4" 34; vol "$IMP/wn/wn.mp4" 35
post /library/delete "$(item w4)" > /dev/null
MBAR=$(jq -nc --arg i "$IMP" '[$i + "/w0/w0.mp4", $i + "/w1/w1.mp4", $i + "/Moved WE/v.mp4", $i + "/w2/w2.mp4"]')
post /playlist/state "$(jq -nc --argjson b "$MBAR" '{videoPaths: $b}')" > /dev/null
# where a wallpaper's volume, source and link stand now
at() { echo "$(meta "$1" | jq -r '"\(.volume) \(.sourceUrl)"') $(readlink "$IMP/$1" || readlink "$IMP/$1/$1.mp4")"; }
cards() { lib | jq -c --arg r "$1" '[.[].title | select(test($r))] | sort'; }
check "the drive's wallpapers are in" "$(at w1)" "31 import:$ME/USB/w1.mp4 $ME/USB/w1.mp4"
LT=$(stat -c %Y "$IMP/w1/w1.mp4")   # its link's own time: what was made and measured from the file goes by it (FileStamp)
# the app closed: the name is taken by another drive, which has a file at the same place
stopbe; for m in "$MM/USB" "$MM/NOID" "$MC/USB" "$MU"; do pull "$m"; done; rmdir "$MM/NOID" "$MC/USB"
longer "$KA/w2.mp4" 700; rm "$KA/w3.mp4"; mv "$KA/w5.mp4" "$KA/w6.mp4"
plug kb "$MM/USB"; plug ka "$MM/USB1"; plug kn "$MM/NOID1"; plug kc "$MC/USB1"; plug ku "${MU}1"; SUM=$(DRV_SUM)
driveup; wait_for 15 has w8 || bad "the other drive's file didn't come in (proved nothing)"; wait_for 15 has w6; wait_for 15 has "wn (1)"; wait_for 10 idle; sleep 2.5
check "the drive under another name: a wallpaper follows with its settings" "$(at w1)" "31 import:$ME/USB1/w1.mp4 $ME/USB1/w1.mp4"
check "…as the same file: its link keeps its time, so nothing of it is made or measured again" "$(stat -c %Y "$IMP/w1/w1.mp4")" "$LT"
check "…a Wallpaper Engine folder too" "$(at "Moved WE")" "33 import:$ME/USB1/sub/we $ME/USB1/sub/we"
check "…one changed meanwhile too, as it is now" "$(at w2) $(meta w2 | jq -r '.sourceSig | split(":")[0]')" "32 import:$ME/USB1/w2.mp4 $ME/USB1/w2.mp4 $(stat -c %s "$KA/w2.mp4")"
check "…the playlist as it was, every one of it there" "$(bar) $(jq -r '.[]' <<<"$MBAR" | while read -r p; do [ -f "$p" ] || echo "missing $p"; done)" "$MBAR "
check "…the copy of a copying folder follows" "$(meta w7 | jq -r '"\(.volume) \(.sourceUrl)"') $([ -L "$IMP/w7/w7.mp4" ] || echo copy)" "34 import:$MC/USB1/w7.mp4 copy"
check "…one deleted from the library stays out" "$(meta w4)" null
check "…one deleted on the drive leaves, one moved on it is a new one" "$(meta w3) $(meta w5) $(meta w6 | jq -r .sourceUrl)" "null null import:$ME/USB1/w6.mp4"
check "…the other drive's file at the old place is a wallpaper of its own" "$(meta "w1 (1)" | jq -r '"\(.volume) \(.sourceUrl)"')" "null import:$ME/USB/w1.mp4"
check "…no card twice" "$(cards '^(w[0-9]|Moved)')" '["Moved WE","w0","w1","w1 (1)","w2","w6","w7","w8","w9"]'
check "a drive with no UUID: the old one waits, the file comes in as new" "$(meta wn | jq -r '"\(.volume) \(.sourceUrl)"') $(meta "wn (1)" | jq -r .sourceUrl)" "35 import:$ME/NOID/wn.mp4 import:$ME/NOID1/wn.mp4"
check "a watched folder that is the mount point itself: its wallpaper waits, none beside it" "$(meta wu | jq -r .sourceUrl) $(cards '^wu')" "import:$MU/wu.mp4 [\"wu\"]"
# the two change names, the app running
pull "$MM/USB"; pull "$MM/USB1"; sleep 1.5; plug ka "$MM/USB"; plug kb "$MM/USB1"
back() { [ "$(at w1)" = "31 import:$ME/USB/w1.mp4 $ME/USB/w1.mp4" ]; }
if wait_for 10 back; then ok "under its old name again: it follows back"; else bad "under its old name again: it follows back — $(at w1)"; fi
sleep 2; check "…the other drive's with its own" "$(meta "w1 (1)" | jq -r .sourceUrl)" "import:$ME/USB1/w1.mp4"
check "…still no card twice, the deleted one still out" "$(cards '^(w[0-9]|Moved)')" '["Moved WE","w0","w1","w1 (1)","w2","w6","w7","w8","w9"]'
check "nothing on the drives was touched" "$(DRV_SUM)" "$SUM"
# a clone: the same UUID and files, beside the drive
mkdir -p "$T/drives/clone"; mount -t tmpfs "$T/dev/ka" "$T/drives/clone"; cp -a "$KA/w1.mp4" "$T/drives/clone/"
plug clone "$MM/USB2"; if wait_for 10 has "w1 (2)"; then ok "a clone beside the drive: its file is a new one"; else bad "a clone beside the drive: its file is a new one"; fi
check "…the drive's own stays where it is" "$(at w1)" "31 import:$ME/USB/w1.mp4 $ME/USB/w1.mp4"
pull "$MM/USB2"; pull "$MM/USB"
# the same UUID, but no file there is the one the library knows: not taken for the drive
mkdir -p "$T/drives/twin"; mount -t tmpfs "$T/dev/ka" "$T/drives/twin"; longer "$T/drives/twin/w1.mp4" 9000
plug twin "$MM/USB3"; if wait_for 10 has "w1 (3)"; then ok "the same UUID with none of its files: a new one"; else bad "the same UUID with none of its files: a new one"; fi
check "…the drive's own waits" "$(at w1)" "31 import:$ME/USB/w1.mp4 $ME/USB/w1.mp4"
for w in "$ME" "$MC" "$MU"; do post /library/watched "$(jq -nc --arg w "$w" '{path: $w, remove: true}')" > /dev/null; done
stopbe
for m in "$MM"/* "$MC"/* "$MU" "${MU}1" "$T"/drives/* /dev/disk/by-uuid; do umount "$m" 2>/dev/null; done

echo "== failed: an import that doesn't end in the library is told, by name and reason, until a page has shown it"
startbe LIASCAPE_WATCH_DEBOUNCE_MS=300 LIASCAPE_WATCH_STABLE_MS=500 LIASCAPE_WATCH_RESCAN_MS=1500
FL=$T/failed; FW=$T/failed-watch; mkdir -p "$FL" "$FW"
UNREAD="It can't be read as a picture: it's damaged, or not a picture"
# the untold failures under $1, [name, reason] in order
failures() { api "$U/library/import-failures" | jq -c --arg d "$1/" '[.failures[] | select(.path | startswith($d)) | [.name, .reason]] | sort'; }
failed_is() { [ "$(failures "$1")" = "$2" ]; }
tried() { grep -c "import: $1: ffmpeg couldn't read" "$LOG"; }   # how often an import tried this picture
vid "$FL/fgood.mp4"; pic "$FL/fpic.png"; echo "no picture" > "$FL/fbad.png"; head -c 40 "$FL/fpic.png" > "$FL/fcut.png"
FL_SUM=$(treesum "$FL")
check "nothing failed yet here" "$(failures "$FL")" '[]'
post /library/import-found "$(jq -nc --argjson p "$(P "$FL/fbad.png" "$FL/fgood.mp4" "$FL/fcut.png" "$FL/fgone.mp4" "$FL/fpic.png")" '{paths: $p, copy: false}')" > /dev/null
wait_for 30 idle; wait_for 10 has fpic
check "good and bad together: the good ones land" "$(lib | jq -c --arg d "$IMP/f" '[.[] | select(.videoPath | startswith($d)) | .title | select(startswith("fgood") or startswith("fpic") or startswith("fbad") or startswith("fcut") or startswith("fgone"))] | sort')" '["fgood","fpic"]'
FAILED="[[\"fbad.png\",\"$UNREAD\"],[\"fcut.png\",\"$UNREAD\"],[\"fgone.mp4\",\"It isn't there any more\"]]"
check "…each of the others is told by its file's name and why, in plain words" "$(failures "$FL")" "$FAILED"
check "…nothing of them is left in the library, their files unchanged" \
  "$(find "$IMP" -maxdepth 1 \( -name 'fbad*' -o -name 'fcut*' -o -name 'fgone*' \) | wc -l) $(jq -c '[keys[] | select(startswith("fbad") or startswith("fcut") or startswith("fgone"))]' "$IMP/index.json") $(find "$LIB/.trash" -name 'import-*' 2>/dev/null | wc -l) $([ "$(treesum "$FL")" = "$FL_SUM" ] && echo unchanged)" \
  "0 [] 0 unchanged"
stopbe; startbe LIASCAPE_WATCH_DEBOUNCE_MS=300 LIASCAPE_WATCH_STABLE_MS=500 LIASCAPE_WATCH_RESCAN_MS=1500
check "no page has shown them: still told after a restart" "$(failures "$FL")" "$FAILED"
post /library/import-failures/seen "$(jq -nc --argjson p "$(P "$FL/fbad.png" "$FL/fgone.mp4")" '{paths: $p}')" > /dev/null
check "a page showed two of them: only the other is still told" "$(failures "$FL")" "[[\"fcut.png\",\"$UNREAD\"]]"
pic "$FL/fcut.png"; post /library/import-found "$(jq -nc --argjson p "$(P "$FL/fcut.png")" '{paths: $p, copy: false}')" > /dev/null; wait_for 30 idle; wait_for 10 has fcut
check "…one that came in since is told no more" "$(failures "$FL")" '[]'
post /library/import-found "$(jq -nc --argjson p "$(P "$FL/fbad.png")" '{paths: $p, copy: false}')" > /dev/null; wait_for 30 idle
check "a file asked for again that fails again is told again" "$(failures "$FL")" "[[\"fbad.png\",\"$UNREAD\"]]"
post /library/import-failures/seen "$(jq -nc --argjson p "$(P "$FL/fbad.png")" '{paths: $p}')" > /dev/null
# a watched folder: a file that can't be read is tried and told once, not at every pass (every 1.5 s here) or start
post /library/import-found "$(jq -nc --arg w "$FW" '{paths: [], copy: false, watch: $w}')" > /dev/null
echo "no picture" > "$FW/wbad.png"
BAD1="[[\"wbad.png\",\"$UNREAD\"]]"
if wait_for 12 failed_is "$FW" "$BAD1"; then ok "a watched folder's file that can't be read is told"; else bad "a watched folder's file that can't be read is told — got $(failures "$FW")"; fi
post /library/import-failures/seen "$(jq -nc --argjson p "$(P "$FW/wbad.png")" '{paths: $p}')" > /dev/null
vid "$FW/wone.mp4"; wait_for 12 has wone; sleep 4
check "…once: later passes leave it alone" "$(has wone && echo passed) $(tried "$FW/wbad.png") $(failures "$FW")" "passed 1 []"
stopbe; startbe LIASCAPE_WATCH_DEBOUNCE_MS=300 LIASCAPE_WATCH_STABLE_MS=500 LIASCAPE_WATCH_RESCAN_MS=1500
vid "$FW/wtwo.mp4"; wait_for 12 has wtwo; sleep 2
check "…and so does a restart" "$(has wtwo && echo passed) $(tried "$FW/wbad.png") $(failures "$FW")" "passed 1 []"
echo "still no picture" > "$FW/wbad.png"
if wait_for 12 failed_is "$FW" "$BAD1"; then ok "changed and still unreadable: told again"; else bad "changed and still unreadable: told again — got $(failures "$FW")"; fi
pic "$FW/wbad.png"
if wait_for 12 has wbad; then ok "changed to a picture: it comes in"; else bad "changed to a picture: it comes in"; fi
# the item is listed before its card picture is made; its import ends, the failure told no more, only after that
if wait_for 12 failed_is "$FW" '[]'; then ok "…and is told no more, though no page showed it"; else bad "…and is told no more, though no page showed it — got $(failures "$FW")"; fi
# the picture the library has breaks: what's there stays, the failure is told once
echo "broken now" > "$FW/wbad.png"
if wait_for 12 failed_is "$FW" "$BAD1"; then ok "a watched item's changed file that can't be read is told"; else bad "a watched item's changed file that can't be read is told — got $(failures "$FW")"; fi
AT=$(grep -c "watch: $FW/wbad.png: ffmpeg couldn't read" "$LOG"); sleep 4
check "…tried once, its item still there" "$AT $(grep -c "watch: $FW/wbad.png: ffmpeg couldn't read" "$LOG") $(readlink "$IMP/wbad/wbad.still.png")" "1 1 $FW/wbad.png"
rm "$FW/wbad.png"
if wait_for 12 failed_is "$FW" '[]'; then ok "a file gone from the folder is told no more"; else bad "a file gone from the folder is told no more — got $(failures "$FW")"; fi
# imported by the dialog and its folder watched from then on: told once, not again by the watch's first pass
FD=$T/failed-both; mkdir -p "$FD"; echo "no picture" > "$FD/dbad.png"; vid "$FD/dgood.mp4"
post /library/import-found "$(jq -nc --arg w "$FD" --argjson p "$(P "$FD/dbad.png" "$FD/dgood.mp4")" '{paths: $p, copy: false, watch: $w}')" > /dev/null; wait_for 30 idle
check "a dialog's import that also watches the folder tells it" "$(failures "$FD")" "[[\"dbad.png\",\"$UNREAD\"]]"
post /library/import-failures/seen "$(jq -nc --argjson p "$(P "$FD/dbad.png")" '{paths: $p}')" > /dev/null; sleep 4
check "…the watch neither tries nor tells it again" "$(tried "$FD/dbad.png") $(failures "$FD")" "1 []"
for d in "$FW" "$FD"; do post /library/watched "$(jq -nc --arg w "$d" '{path: $w, remove: true}')" > /dev/null; done
for t in fgood fpic fcut wone wtwo dgood; do post /library/delete "$(item "$t")" > /dev/null; done

echo "== long names: an item named after the longest file name there can be"
LN=$T/long; mkdir -p "$LN"
rep() { printf "$1%.0s" $(seq "$2"); }
J=$(rep 日 82); FAMILY=$(printf '\U1F468\u200D\U1F469\u200D\U1F467'); X=$(rep x 230); K=$(rep k 244)
vid "$LN/${J}あ.mp4"; vid "$LN/${J}い.mp4" red; pic "$LN/$X$FAMILY.jpeg"; vid "$LN/$K.mp4"
LN_SUM=$(treesum "$LN")
# what the library has from $1: "<key's characters>:<its start>:<link|copy>:<card picture>", in the keys' order
longs() {
  jq -r --arg d "import:$1/" 'to_entries[] | select((.value.sourceUrl // "") | startswith($d)) | .key' "$IMP/index.json" | sort | while IFS= read -r k; do
    f=$(find "$IMP/$k" -mindepth 1 -maxdepth 1 ! -name "$k.jpg"); l=copy; [ -L "$f" ] && l=link
    echo "$(jq -rn --arg k "$k" '$k | length') ${k: -4} $l$([ -s "$IMP/$k/$k.jpg" ] && echo " card")"
  done | paste -sd, -
}
JK=$(rep 日 81); J1="$(rep 日 80) (1)"
WANT="230 xxxx FORM card,244 kkkk FORM card,81 日日日日 FORM card,84  (1) FORM card"
norm() { tr ',' '\n' | sort | paste -sd, -; }
post /library/import-found "$(jq -nc --argjson p "$(P "$LN/${J}あ.mp4" "$LN/${J}い.mp4" "$LN/$X$FAMILY.jpeg" "$LN/$K.mp4")" '{paths: $p, copy: true}')" > /dev/null; wait_for 40 idle
check "copied: each is in under its name, cut at a whole character where it must be, with its card picture" "$(longs "$LN" | norm)" "$(echo "${WANT//FORM/copy}" | norm)"
check "…none is told as failed" "$(failures "$LN")" '[]'
check "…two that start the same hold their own files" "$(cmp "$LN/${J}あ.mp4" "$IMP/$JK/$JK.mp4" && cmp "$LN/${J}い.mp4" "$IMP/$J1/$J1.mp4" && echo own)" own
post /library/import-found "$(jq -nc --argjson p "$(P "$LN/${J}い.mp4")" '{paths: $p, copy: true}')" > /dev/null; wait_for 40 idle
check "…one imported again is the same item" "$(longs "$LN" | norm)" "$(echo "${WANT//FORM/copy}" | norm)"
LK=$(lib | jq -c --arg d "$IMP/$X/" '[.[] | select(.videoPath | startswith($d))][0]')
post /library/trash "$(jq -nc --argjson i "$LK" '{items: [$i]}')" > /dev/null; GONE=$([ -e "$IMP/$X" ] || echo gone); post /library/undo '{}' > /dev/null
check "…deleted and brought back by Undo" "$GONE $([ -s "$IMP/$X/$X.still.jpeg" ] && echo back)" "gone back"
LNW=$T/long-watch; cp -r "$LN" "$LNW"
for k in "$X" "$K" "$JK" "$J1"; do post /library/delete "$(lib | jq -c --arg d "$IMP/$k/" '[.[] | select(.videoPath | startswith($d))][0]')" > /dev/null; done
post /library/import-found "$(jq -nc --arg w "$LNW" '{paths: [], copy: false, watch: $w}')" > /dev/null
longn() { [ "$(longs "$LNW" | norm)" = "$(echo "${WANT//FORM/link}" | norm)" ]; }
wait_for 25 longn; sleep 4; vid "$LNW/lafter.mp4"; wait_for 12 has lafter; sleep 2
check "a watched folder's come in once, linked, whatever passes follow" "$(has lafter && echo passed) $(longs "$LNW" | tr ',' '\n' | grep -v fter | norm) $(ls -d "$IMP/$(rep 日 10)"* | wc -l)" "passed $(echo "${WANT//FORM/link}" | norm) 2"
check "…no source is changed" "$(treesum "$LN") $(rm "$LNW/lafter.mp4"; treesum "$LNW")" "$LN_SUM $LN_SUM"
post /library/watched "$(jq -nc --arg w "$LNW" '{path: $w, remove: true}')" > /dev/null
for d in "$IMP/$(rep 日 10)"* "$IMP/$X" "$IMP/$K"; do post /library/delete "$(lib | jq -c --arg d "$d/" '[.[] | select(.videoPath | startswith($d))][0]')" > /dev/null; done
stopbe

echo "== presets: a preset folder is its own preset item and brings its base scene from the same tree"
# Wallpaper Engine's own preset files (scripts/test-fixtures/presets: real Workshop ids), each with a synthetic preview.
# Their bases are synthetic: 2932157836 a scene in another folder of the tree, 3419466417 a web wallpaper there (its
# project.json names its id), 3354740764 a scene there too (the user unticks it) and, later, in a watched folder. The
# player is a stub binary that never plays; a legacy settings file (ignored) at the end.
FX=$ROOT/scripts/test-fixtures/presets
PT=$T/presets-tree
fxcopy() {   # $1 = fixture id, $2 = destination folder: the fixture with a preview of its own type
  mkdir -p "$(dirname "$2")"; cp -r "$FX/$1" "$2"
  case "$(jq -r .preview "$2/project.json")" in
    preview.gif) ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=red:s=32x18:rate=4:duration=0.5" "$2/preview.gif" ;;
    *) pic "$2/preview.jpg" ;;
  esac
}
pjset() { jq "$2" "$1/project.json" > "$T/pj" && mv "$T/pj" "$1/project.json"; }   # $1 = folder, $2 = jq edit
fxcopy 3009121253 "$PT/presets/3009121253"; fxcopy 3420428971 "$PT/presets/3420428971"; fxcopy 3520333138 "$PT/presets/3520333138"
# fixtures again under folders that are no Workshop id (a user's own copies), retitled: the first one's; the second's over
# a base 900000077 whose folder only its name ties to that id; the third's, imported while "Play scenes" is off
fxcopy 3009121253 "$PT/more/my-copy"; pjset "$PT/more/my-copy" '.title = "Preset fixture 1, my copy"'
fxcopy 3420428971 "$PT/more/named-web"; pjset "$PT/more/named-web" '.title = "Preset fixture 2, named base" | .dependency = "900000077"'
fxcopy 3520333138 "$PT/more/scenes-off"; pjset "$PT/more/scenes-off" '.title = "Preset fixture 3, scenes off"'
scene "$PT/scenes/2932157836" "Base One"; scene "$PT/scenes/3354740764" "Base Three (tree)"
webdir() { mkdir -p "$1"; printf '{"type":"web","file":"index.html","title":"%s"%s}' "$2" "${3:+,\"workshopid\":\"$3\"}" > "$1/project.json"; echo '<html>' > "$1/index.html"; }
webdir "$PT/web/3419466417" "Web Base" 3419466417; webdir "$PT/web2/900000077" "Web By Name"
PT_SUM=$(treesum "$PT"); FX_SUM=$(treesum "$FX")
startbe LIASCAPE_WATCH_DEBOUNCE_MS=300 LIASCAPE_WATCH_STABLE_MS=800 LIASCAPE_WATCH_RESCAN_MS=60000
check "the player binary resolves (the stub)" "$(api "$U/player-engine" | jq -r .available)" true
pr() { item "$1" | jq -c '[.isPreset, .isScene, .presetReason, .basePath]'; }
found() { jq -nc --argjson p "$(P "${@:3}")" --argjson s "$2" --argjson r "$(P "$PT")" --argjson c "$1" '{paths: $p, copy: $c, skip: $s, roots: $r}'; }   # $1 copy, $2 skip (JSON), paths…
SP=$(post /library/scan "$(jq -nc --arg p "$PT" '{paths: [$p]}')")
check "scan: each preset folder is one scene item, a preset naming its base; the base scenes beside; the web ones unsupported" \
  "$(echo "$SP" | jq -c --arg s "$PT/" '[.items[] | [(.path | ltrimstr($s)), .kind, .preset, .baseWorkshopId, .workshopId, .title]] | sort') $(echo "$SP" | jq .unsupported)" \
  '[["more/my-copy","scene",true,"2932157836",null,"Preset fixture 1, my copy"],["more/named-web","scene",true,"900000077",null,"Preset fixture 2, named base"],["more/scenes-off","scene",true,"3354740764",null,"Preset fixture 3, scenes off"],["presets/3009121253","scene",true,"2932157836","3009121253","Preset fixture 1"],["presets/3420428971","scene",true,"3419466417","3420428971","Preset fixture 2"],["presets/3520333138","scene",true,"3354740764","3520333138","Preset fixture 3"],["scenes/2932157836","scene",false,null,"2932157836","Base One"],["scenes/3354740764","scene",false,null,"3354740764","Base Three (tree)"]] 2'
# copied: the preset and its base both ticked (the dialog's default)
post /library/import-found "$(found true '[]' "$PT/presets/3009121253" "$PT/scenes/2932157836")" > /dev/null
wait_for 30 idle; wait_for 10 has "Preset fixture 1"
check "a copied preset: its own preset item, playing over its ticked base" "$(pr "Preset fixture 1")" "[true,true,null,\"$IMP/Base One\"]"
check "…its own path and Workshop id, its own preview" "$(item "Preset fixture 1" | jq -c '[.videoPath, .workshopId, .baseWorkshopId, .thumbnailPath]')" \
  "[\"$IMP/Preset fixture 1\",\"3009121253\",\"2932157836\",\"$IMP/Preset fixture 1/preview.jpg\"]"
check "…the preset and its base are copies (the same files, no link)" \
  "$([ -L "$IMP/Preset fixture 1" ] || [ -L "$IMP/Base One" ] && echo link || { diff -r "$PT/presets/3009121253" "$IMP/Preset fixture 1" >/dev/null && diff -r "$PT/scenes/2932157836" "$IMP/Base One" >/dev/null && echo same; })" same
check "…the base a plain scene item with its Workshop id" "$(item "Base One" | jq -c '[.isScene, (.isPreset // false), .workshopId]')" '[true,false,"2932157836"]'
# linked, no watch: a base that is a web wallpaper, a base the user unticked, a base the library has, a non-scene folder
# that only its name ties to the base's id
post /library/import-found "$(found false "$(P "$PT/scenes/3354740764")" "$PT/presets/3420428971" "$PT/presets/3520333138" "$PT/more/my-copy" "$PT/more/named-web")" > /dev/null
wait_for 30 idle; wait_for 10 has "Preset fixture 2, named base"
check "a linked preset is a link to its folder" "$(readlink "$IMP/Preset fixture 2") $(readlink "$IMP/Preset fixture 3")" "$PT/presets/3420428971 $PT/presets/3520333138"
check "a base that is a web wallpaper: not imported, the preset greyed with why" \
  "$(pr "Preset fixture 2") $(lib | jq -c '[.[] | select(.workshopId == "3419466417")] | length')" '[true,true,"Its base is a web wallpaper, not a scene",null] 0'
check "a base the user unticked (no watch): not imported, the preset needs its base scene" \
  "$(pr "Preset fixture 3") $(item "Base Three (tree)")" '[true,true,"Needs its base scene",null] null'
check "a base the library has is reused (one item of it, from the copy)" \
  "$(pr "Preset fixture 1, my copy") $(lib | jq -c '[.[] | select(.workshopId == "2932157836") | .videoPath]')" "[true,true,null,\"$IMP/Base One\"] [\"$IMP/Base One\"]"
check "a non-scene folder named by the base's id only: no kind saved, the preset needs its base scene" \
  "$(pr "Preset fixture 2, named base") $(meta "Preset fixture 2, named base" | jq -c '.baseKind // null')" '[true,true,"Needs its base scene",null] null'
# "Play scenes" off: a preset sent anyway (the dialog can't tick one then) never brings a base scene the user can't play
post /settings '{"allowScenes":false}' > /dev/null
post /library/import-found "$(found false '[]' "$PT/more/scenes-off")" > /dev/null
wait_for 30 idle
if [ "$(meta "Preset fixture 3, scenes off")" = null ]; then bad "Play scenes off: its base scene stays out (the preset never landed: proved nothing)"
else check "Play scenes off: a preset's base scene stays out of the library" "$(item "Base Three (tree)") $(meta "Base Three (tree)")" "null null"; fi
post /settings '{"allowScenes":true}' > /dev/null
# a watched folder: an unticked base stays out the same way
W4=$T/watched-untick; fxcopy 3420428971 "$W4/p/preset"; pjset "$W4/p/preset" '.title = "Preset fixture 2, watched"'
scene "$W4/b/3419466417" "Base Two (unticked)"
post /library/import-found "$(jq -nc --arg w "$W4" --argjson p "$(P "$W4/p/preset")" --argjson s "$(P "$W4/b/3419466417")" --argjson r "$(P "$W4")" \
  '{paths: $p, copy: false, watch: $w, skip: $s, roots: $r}')" > /dev/null
wait_for 30 idle; wait_for 10 has "Preset fixture 2, watched"; sleep 1.5
check "a base the user unticked (watched): not imported, by the import or the watch; the preset needs its base scene" \
  "$(pr "Preset fixture 2, watched") $(item "Base Two (unticked)")" '[true,true,"Needs its base scene",null] null'
post /library/watched "$(jq -nc --arg w "$W4" '{path: $w, remove: true}')" > /dev/null
# a kind saved for a base (the web folder above) never outlives a scene base of that id landing in the library
scene "$T/late/3419466417" "Base Two"
post /library/import-found "$(jq -nc --argjson p "$(P "$T/late/3419466417")" '{paths: $p, copy: false}')" > /dev/null
wait_for 30 idle; wait_for 10 has "Base Two"
check "a preset saved with a web base: a scene base of its id lands → it plays (so does the other preset of it)" \
  "$(meta "Preset fixture 2" | jq -r .baseKind) $(pr "Preset fixture 2") $(pr "Preset fixture 2, watched")" \
  "web [true,true,null,\"$IMP/Base Two\"] [true,true,null,\"$IMP/Base Two\"]"
# a watched folder: a preset waits for "Play scenes", joins the playlist, needs its base until the base turns up there
W3=$T/watched-presets; mkdir -p "$W3"
post /settings '{"allowScenes":false,"autoAddLibraryToPlaylist":true}' > /dev/null
post /library/import-found "$(jq -nc --arg w "$W3" '{paths: [], copy: false, watch: $w}')" > /dev/null
fxcopy 3583880694 "$W3/3583880694"; sleep 2
check "a watched folder's preset waits while Play scenes is off" "$(item "Preset fixture 4")" null
post /settings '{"allowScenes":true}' > /dev/null
if wait_for 8 has "Preset fixture 4"; then ok "…and comes in once it's on"; else bad "…and comes in once it's on"; fi
check "…a link, needing its base scene" "$(readlink "$IMP/Preset fixture 4") $(pr "Preset fixture 4")" "$W3/3583880694 [true,true,\"Needs its base scene\",null]"
if wait_for 5 inbar "$IMP/Preset fixture 4"; then ok "…and it joins the playlist"; else bad "…and it joins the playlist"; fi
MOVED=$(grep -c "a preset's base scene came, went or moved" "$LOG")
scene "$W3/bases/3354740764" "Base Three"
if wait_for 8 has "Base Three"; then ok "its base turns up in the watched folder: it comes in"; else bad "its base turns up in the watched folder: it comes in"; fi
for _ in $(seq 1 30); do [ "$(item "Preset fixture 4" | jq -c .presetReason)" = null ] && break; sleep 0.1; done
check "…and the preset plays over it, so does the imported preset of the same base" \
  "$(pr "Preset fixture 4") $(pr "Preset fixture 3")" "[true,true,null,\"$IMP/Base Three\"] [true,true,null,\"$IMP/Base Three\"]"
if wait_for 5 bash -c "[ \$(grep -c \"a preset's base scene came, went or moved\" '$LOG') -gt $MOVED ]"; then
  ok "…a running rotation's items follow (the presets' base pass)"; else bad "…a running rotation's items follow (the presets' base pass)"; fi
post /settings '{"autoAddLibraryToPlaylist":false}' > /dev/null
HAD4=$(meta "Preset fixture 4" | jq -r '.watchedFrom // empty')
rm -rf "$W3/3583880694"
if [ "$HAD4" != "$W3" ]; then bad "a removed preset folder's link leaves the library (it never came in: proved nothing)"
elif wait_for 8 bash -c "[ \"\$(jq -c '.[\"Preset fixture 4\"] // null' '$IMP/index.json')\" = null ]"; then ok "a removed preset folder's link leaves the library"; else bad "a removed preset folder's link leaves the library"; fi
check "…and the playlist; its base stays" "$(api "$U/playlist/state" | jq -c --arg p "$IMP/Preset fixture 4" '[.videoPaths[] | select(. == $p)]') $(item "Base Three" | jq -r .videoPath)" "[] $IMP/Base Three"
post /library/watched "$(jq -nc --arg w "$W3" '{path: $w, remove: true}')" > /dev/null
stopbe
jq '.PlayerEngine = "legacy"' "$XDG_CONFIG_HOME/liascape/settings.json" > "$T/s" && mv "$T/s" "$XDG_CONFIG_HOME/liascape/settings.json"
startbe
check "a legacy settings file (PlayerEngine legacy, ignored): an imported preset with its base still plays" \
  "$(pr "Preset fixture 1")" "[true,true,null,\"$IMP/Base One\"]"
check "…a missing base still says so first" "$(item "Preset fixture 2, named base" | jq -c .presetReason)" '"Needs its base scene"'
for t in "Preset fixture 1" "Preset fixture 2" "Preset fixture 1, my copy" "Preset fixture 2, named base" "Base One"; do post /library/delete "$(item "$t")" > /dev/null; done
check "deleted (copies and links): every source file and fixture unchanged" "$(treesum "$PT") $(treesum "$FX")" "$PT_SUM $FX_SUM"
stopbe

echo "== cut off: an import the backend's end stops goes on at the next start"
startbe LIASCAPE_WATCH_DEBOUNCE_MS=300 LIASCAPE_WATCH_STABLE_MS=300 LIASCAPE_WATCH_RESCAN_MS=60000
QU=$XDG_DATA_HOME/liascape/imports
queued() { ls -A "$QU" 2>/dev/null | wc -l; }
stages() { find "$LIB/.trash" -maxdepth 1 -name 'import-*' 2>/dev/null | wc -l; }
# the library's items from the folder $1: "<source, relative> <how often> <link|copy>", in order
from() {
  jq -r --arg d "import:$1/" 'to_entries[] | select((.value.sourceUrl // "") | startswith($d)) | [(.value.sourceUrl | ltrimstr($d)), .key] | @tsv' "$IMP/index.json" |
    while IFS=$'\t' read -r src key; do
      l=copy; { [ -L "$IMP/$key" ] || [ -n "$(find "$IMP/$key" -maxdepth 1 -type l 2>/dev/null)" ]; } && l=link
      echo "$src $l"
    done | sort | uniq -c | awk '{print $2, $1, $3}' | paste -sd, -
}
strays() { for d in "$IMP"/*/; do k=$(basename "$d"); jq -e --arg k "$k" 'has($k)' "$IMP/index.json" > /dev/null || echo "$k"; done | paste -sd, -; }
killbe() { kill -9 "$BP" 2>/dev/null; wait "$BP" 2>/dev/null; BP=""; }
CO=$T/cut; mkdir -p "$CO/a" "$CO/b" "$CO/c" "$CO/d"
post /settings '{"autoAddLibraryToPlaylist":true}' > /dev/null
STR0=$(strays)
# copied and the folder watched, with a preset before the cut and its base only in the tree: SIGTERM while hold-pic is placed
for n in 1 2 3 4 5 6; do vid "$CO/a/cua$n.mp4"; done; pic "$CO/a/hold-pic.png"; vid "$CO/a/cuagone.mp4"; vid "$CO/a/cuaskip.mp4"
mkdir -p "$CO/a/p"; printf '{"title":"Cut Preset","dependency":"900000555","preset":{"x":1}}' > "$CO/a/p/project.json"; scene "$CO/a/900000555" "Cut Base"
CO_A=$(P "$CO/a/cua1.mp4" "$CO/a/cua2.mp4" "$CO/a/p" "$CO/a/cua3.mp4" "$CO/a/hold-pic.png" "$CO/a/cua4.mp4" "$CO/a/cuagone.mp4" "$CO/a/cua5.mp4" "$CO/a/cua6.mp4")
touch "$HOLD"
post /library/import-found "$(jq -nc --argjson p "$CO_A" --arg w "$CO/a" --argjson s "$(P "$CO/a/cuaskip.mp4")" '{paths: $p, copy: true, watch: $w, skip: $s, roots: [$w]}')" > /dev/null
wait_for 30 test -d "$IMP/hold-pic"
check "stopped in the middle of the fifth file (else this proved nothing)" "$(from "$CO/a") $([ -d "$IMP/hold-pic" ] && echo placing)" "cua1.mp4 1 copy,cua2.mp4 1 copy,cua3.mp4 1 copy,p 1 copy placing"
post /library/delete "$(item cua2)" > /dev/null
T0=$(date +%s%3N); kill -TERM "$BP"
while kill -0 "$BP" 2>/dev/null && [ $(( $(date +%s%3N) - T0 )) -lt 20000 ]; do sleep 0.02; done; TOOK=$(( $(date +%s%3N) - T0 ))
if [ $TOOK -le 3000 ]; then ok "SIGTERM with an import running: exit within 3 s ($TOOK ms)"; else bad "SIGTERM with an import running: exit took $TOOK ms"; fi
kill -9 "$BP" 2>/dev/null; BP=""
mv "$CO/a/cuagone.mp4" "$CO/moved.mp4"; rm -f "$HOLD"
CO_SUM=$(treesum "$CO/a")
startbe LIASCAPE_WATCH_DEBOUNCE_MS=300 LIASCAPE_WATCH_STABLE_MS=300 LIASCAPE_WATCH_RESCAN_MS=60000
wait_for 30 has cua6; wait_for 10 idle; wait_for 10 has "Cut Base"
check "SIGTERM, then a new start: the rest is in, each once, copied; one deleted meanwhile stays out" "$(from "$CO/a")" \
  "900000555 1 copy,cua1.mp4 1 copy,cua3.mp4 1 copy,cua4.mp4 1 copy,cua5.mp4 1 copy,cua6.mp4 1 copy,hold-pic.png 1 copy,p 1 copy"
check "…the source gone meanwhile is told" "$(failures "$CO/a")" '[["cuagone.mp4","It isn'"'"'t there any more"]]'
check "…the list is empty, nothing half-made is left" "$(queued) $(stages) $(strays)" "0 0 $STR0"
check "…the preset that landed before plays over its base from the same folder" "$(item "Cut Preset" | jq -c '[.isPreset, .presetReason]')" '[true,null]'
check "…the whole import joins the playlist, what landed before too" \
  "$(jq -c --arg d "$IMP/" '[(.videoPaths // .VideoPaths)[] | select(startswith($d)) | ltrimstr($d) | split("/")[0] | select(startswith("cua") or . == "hold-pic")] | sort' "$XDG_CONFIG_HOME/liascape/playlist_state.json")" '["cua1","cua3","cua4","cua5","cua6","hold-pic"]'
check "…and the folder is watched as asked" "$(api "$U/settings" | jq -c --arg w "$CO/a" '[.watchedFolders[] | select(.path == $w) | [.copy, (.skip | index($w + "/cuaskip.mp4") != null)]]')" '[[true,true]]'
check "…its log names one import line" "$(grep -c 'import: going on with 5 of 9' "$LOG")" 1
post /library/watched "$(jq -nc --arg w "$CO/a" '{path: $w, remove: true}')" > /dev/null
check "…no source changed" "$(treesum "$CO/a")" "$CO_SUM"
# linked, SIGKILL while a landed video's card is being made, the list's last line torn, a second import queued behind it
for n in 1 2 3 4; do vid "$CO/b/cub$n.mp4"; done; vid "$CO/b/hold-vid.mp4"; vid "$CO/c/cuc1.mp4"
touch "$HOLD"
post /library/import-found "$(jq -nc --argjson p "$(P "$CO/b/cub1.mp4" "$CO/b/cub2.mp4" "$CO/b/hold-vid.mp4" "$CO/b/cub3.mp4" "$CO/b/cub4.mp4")" '{paths: $p, copy: false}')" > /dev/null
post /library/import-found "$(jq -nc --argjson p "$(P "$CO/c/cuc1.mp4")" '{paths: $p, copy: true}')" > /dev/null
carding() { [ -n "$(meta hold-vid | grep -v null)" ] && [ "$(stages)" -gt 0 ]; }
wait_for 30 carding
check "killed while a landed video's card is made (else this proved nothing)" "$(from "$CO/b") $(stages) $(ls "$IMP/hold-vid")" "cub1.mp4 1 link,cub2.mp4 1 link,hold-vid.mp4 1 link 1 hold-vid.mp4"
killbe; rm -f "$HOLD"
[ "$(queued)" = 2 ] && printf 'don' >> "$QU/$(ls "$QU" | head -1)"
startbe; wait_for 30 has cuc1; wait_for 10 idle
check "SIGKILL, then a new start: each once, linked; the import queued behind it too, copied" "$(from "$CO/b") $(from "$CO/c")" \
  "cub1.mp4 1 link,cub2.mp4 1 link,cub3.mp4 1 link,cub4.mp4 1 link,hold-vid.mp4 1 link cuc1.mp4 1 copy"
check "…the video cut off has its card, the list is empty, nothing half-made is left" "$([ -s "$IMP/hold-vid/hold-vid.jpg" ] && echo card) $(queued) $(stages) $(strays) $(failures "$CO/b")" "card 0 0 $STR0 []"
# one the user deletes while its card picture is made, the backend killed then: it stays deleted, whole in the trash
trashit() { post /library/trash "$(lib | jq -c --arg t "$1" '{items: [.[] | select(.title == $t)]}')" > /dev/null; }
intrash() { find "$LIB/.trash" -path "*/imported/$1" 2>/dev/null | wc -l; }
fifocopy() { [ -n "$(find "$LIB/.trash" -path '*/import-*/sub' 2>/dev/null)" ]; }
landed() { [ -n "$(meta "$1" | grep -v null)" ] && [ "$(stages)" -gt 0 ]; }
mkdir -p "$CO/l" "$CO/m" "$CO/n"; vid "$CO/l/hold-gone.mp4"; vid "$CO/l/cul1.mp4"; touch "$HOLD"
post /library/import-found "$(jq -nc --argjson p "$(P "$CO/l/hold-gone.mp4" "$CO/l/cul1.mp4")" '{paths: $p, copy: true}')" > /dev/null
wait_for 30 landed hold-gone || bad "its card isn't being made (proved nothing)"; trashit hold-gone
check "deleted while its card picture is made (else this proved nothing)" "$(from "$CO/l") $(intrash hold-gone) $(stages) $(queued)" " 1 1 1"
killbe; rm -f "$HOLD"; startbe; wait_for 30 has cul1; wait_for 10 idle
check "SIGKILL right then: the next start leaves it deleted, the rest is in, nothing told" "$(from "$CO/l") $(intrash hold-gone) $(failures "$CO/l") $(queued) $(stages) $(strays)" "cul1.mp4 1 copy 1 [] 0 0 $STR0"
post /library/trash/restore "$(api "$U/library/trash" | jq -c '{items: [.items[] | select(.key == "hold-gone") | {batch, source, key}]}')" > /dev/null
check "…it comes back from the trash whole" "$(cmp "$CO/l/hold-gone.mp4" "$IMP/hold-gone/hold-gone.mp4" && echo same) $(from "$CO/l")" "same cul1.mp4 1 copy,hold-gone.mp4 1 copy"
trashit hold-gone; post /library/import-found "$(jq -nc --argjson p "$(P "$CO/l/hold-gone.mp4")" '{paths: $p, copy: true}')" > /dev/null; wait_for 20 has hold-gone; wait_for 10 idle
stopbe; startbe
check "…and imported again after a delete it stays in the library, the deleted copy in the trash" "$(from "$CO/l") $(intrash hold-gone)" "cul1.mp4 1 copy,hold-gone.mp4 1 copy 1"
# the backend killed only later in that import (a FIFO holds the next folder's copy)
vid "$CO/m/hold-later.mp4"; scene "$CO/m/stuck" cum1; mkdir "$CO/m/stuck/sub"; mkfifo "$CO/m/stuck/sub/hold.bin"; touch "$HOLD"
post /library/import-found "$(jq -nc --argjson p "$(P "$CO/m/hold-later.mp4" "$CO/m/stuck")" '{paths: $p, copy: true}')" > /dev/null
wait_for 30 landed hold-later || bad "its card isn't being made (proved nothing)"; trashit hold-later; rm -f "$HOLD"
wait_for 20 fifocopy || bad "the import didn't go on (proved nothing)"
killbe; rm "$CO/m/stuck/sub/hold.bin"; startbe; wait_for 30 has cum1; wait_for 10 idle
check "SIGKILL later in the import: it stays deleted, and isn't told as failed" "$(from "$CO/m") $(intrash hold-later) $(failures "$CO/m") $(queued)" "stuck 1 copy 1 [] 0"
# a preset's base the import brought, deleted while the next one is copied; the folder is watched afterwards
for n in 1 2; do mkdir "$CO/n/p$n"; printf '{"title":"cunp%s","dependency":"90000070%s","preset":{"x":1}}' $n $n > "$CO/n/p$n/project.json"; scene "$CO/n/90000070$n" "cunb$n"; done
mkdir "$CO/n/900000702/sub"; mkfifo "$CO/n/900000702/sub/hold.bin"
post /library/import-found "$(jq -nc --argjson p "$(P "$CO/n/p1" "$CO/n/p2")" --arg w "$CO/n" '{paths: $p, copy: true, watch: $w, roots: [$w]}')" > /dev/null
wait_for 20 has cunb1; wait_for 20 fifocopy || bad "the second base isn't being copied (proved nothing)"; trashit cunb1
killbe; rm "$CO/n/900000702/sub/hold.bin"; startbe LIASCAPE_WATCH_DEBOUNCE_MS=300 LIASCAPE_WATCH_STABLE_MS=300 LIASCAPE_WATCH_RESCAN_MS=400
wait_for 30 has cunb2; wait_for 10 idle; sleep 2
check "a preset's base deleted in the import, the backend killed: it stays deleted, in the folder's watch too" \
  "$(from "$CO/n") $(intrash cunb1) $(item cunp1 | jq -r .presetReason) $(queued)" "900000702 1 copy,p1 1 copy,p2 1 copy 1 Needs its base scene 0"
post /library/watched "$(jq -nc --arg w "$CO/n" '{path: $w, remove: true}')" > /dev/null; stopbe; startbe
# the instant between a file's landing and its index entry, and a half-copied file: made by hand, the backend killed before them
vid "$CO/d/cud1.mp4"; pic "$CO/d/hold-land.png"; pic "$CO/d/hold-part.png"
for f in hold-land hold-part; do
  touch "$HOLD"; post /library/import-found "$(jq -nc --argjson p "$(P "$CO/d/$f.png" "$CO/d/cud1.mp4")" '{paths: $p, copy: true}')" > /dev/null
  wait_for 30 test -d "$IMP/$f"; killbe; rm -f "$HOLD"; mkdir -p "$IMP/$f"
  if [ $f = hold-land ]; then cp "$CO/d/$f.png" "$IMP/$f/$f.still.png"; else for e in part part.png; do head -c 20 "$CO/d/$f.png" > "$IMP/$f/$f.still.png.$(printf 'a%.0s' $(seq 32)).$e"; done; fi
  startbe; wait_for 20 has cud1; wait_for 10 idle
done
check "landed without its index entry, or half copied: in once, nothing beside it" "$(from "$CO/d") $(ls "$IMP/hold-land" "$IMP/hold-part" | grep -c "\.part") $(find "$IMP" -maxdepth 1 -name 'hold-*(*' | wc -l) $(strays)" \
  "cud1.mp4 1 copy,hold-land.png 1 copy,hold-part.png 1 copy 0 0 $STR0"
# a file the backend dies on: three times, then told; the rest comes in
mkdir -p "$CO/e"; pic "$CO/e/hold-die.png"; vid "$CO/e/cue1.mp4"; touch "$HOLD"
post /library/import-found "$(jq -nc --argjson p "$(P "$CO/e/hold-die.png" "$CO/e/cue1.mp4")" '{paths: $p, copy: true}')" > /dev/null
wait_for 30 test -d "$IMP/hold-die"; stopbe
DIED=""
for n in 1 2 3; do startbe; wait_for 20 test -d "$IMP/hold-die" && DIED+=$n; killbe; done
check "a quit is no crash: tried again after it, three times" "$DIED" 123
startbe; wait_for 20 has cue1; wait_for 10 idle; rm -f "$HOLD"
check "a file the backend died on three times is left out, the rest comes in" "$(from "$CO/e") $(queued) $(strays)" "cue1.mp4 1 copy 0 $STR0"
check "…and told" "$(failures "$CO/e")" '[["hold-die.png","Liascape stopped each time it tried to add it"]]'
# …in a folder the import also watches: the watch's passes leave it alone too, until the file changes
WATCHFAST="LIASCAPE_WATCH_DEBOUNCE_MS=300 LIASCAPE_WATCH_STABLE_MS=300 LIASCAPE_WATCH_RESCAN_MS=60000"
mkdir -p "$CO/f"; pic "$CO/f/hold-dog.png"; vid "$CO/f/cue2.mp4"; touch "$HOLD"
post /library/import-found "$(jq -nc --arg w "$CO/f" --argjson p "$(P "$CO/f/hold-dog.png" "$CO/f/cue2.mp4")" '{paths: $p, copy: true, watch: $w}')" > /dev/null
DIED=""
for n in 1 2 3; do wait_for 20 test -d "$IMP/hold-dog" && DIED+=$n; killbe; startbe $WATCHFAST; done
wait_for 20 has cue2; vid "$CO/f/cue3.mp4"; wait_for 12 has cue3
check "in a watched folder: died three times, given up, and the watch's pass leaves it alone" \
  "$DIED $(from "$CO/f") $(strays) $(failures "$CO/f")" "123 cue2.mp4 1 copy,cue3.mp4 1 copy $STR0 [[\"hold-dog.png\",\"Liascape stopped each time it tried to add it\"]]"
post /library/import-failures/seen "$(jq -nc --argjson p "$(P "$CO/f/hold-dog.png")" '{paths: $p}')" > /dev/null
stopbe; startbe $WATCHFAST; vid "$CO/f/cue4.mp4"; wait_for 12 has cue4
check "…so does the next start's, and it isn't told again" "$(from "$CO/f") $(strays) $(failures "$CO/f")" "cue2.mp4 1 copy,cue3.mp4 1 copy,cue4.mp4 1 copy $STR0 []"
rm -f "$HOLD"; sleep 1; pic "$CO/f/hold-dog.png"
if wait_for 12 has hold-dog; then ok "…a changed file is tried again"; else bad "…a changed file is tried again"; fi
post /library/watched "$(jq -nc --arg w "$CO/f" '{path: $w, remove: true}')" > /dev/null
# a watched folder's own pass dies on a file (nobody asked for this import), an import from the dialog waiting behind it
GU='Liascape stopped each time it tried to add it'
mkdir -p "$CO/g" "$CO/h"; vid "$CO/g/cug1.mp4"; pic "$CO/g/hold-pass.png"; vid "$CO/g/hugood.mp4"; vid "$CO/h/cuh1.mp4"; sleep 0.5
CO_G=$(treesum "$CO/g"); touch "$HOLD"
post /library/watched "$(jq -nc --arg w "$CO/g" '{path: $w, copy: true}')" > /dev/null
wait_for 20 test -d "$IMP/hold-pass"
post /library/import-found "$(jq -nc --argjson p "$(P "$CO/h/cuh1.mp4")" '{paths: $p, copy: true}')" > /dev/null
stopbe; DIED=""
for n in 1 2 3; do startbe $WATCHFAST; wait_for 20 test -d "$IMP/hold-pass" && DIED+=$n; killbe; done
startbe $WATCHFAST; wait_for 20 has hugood; wait_for 10 idle; wait_for 5 failed_is "$CO/g" "[[\"hold-pass.png\",\"$GU\"]]"
check "a watched folder's own pass died on a file three times (a quit before them is none): left out and told, the rest comes in" \
  "$DIED $(from "$CO/g") $(failures "$CO/g")" "123 cug1.mp4 1 copy,hugood.mp4 1 copy [[\"hold-pass.png\",\"$GU\"]]"
check "…nothing half-made is left, no source changed" "$(queued) $(strays) $([ "$(treesum "$CO/g")" = "$CO_G" ] && echo unchanged)" "0 $STR0 unchanged"
check "…the import asked for beside it is in once, no death counted against it" "$(from "$CO/h") $(failures "$CO/h")" "cuh1.mp4 1 copy []"
barred() { jq -c --arg d "$IMP/" '[(.videoPaths // .VideoPaths)[] | select(startswith($d)) | ltrimstr($d) | split("/")[0] | select(. == "cug1" or . == "hugood")] | sort' "$XDG_CONFIG_HOME/liascape/playlist_state.json"; }
check "…what landed before a death joins the playlist too" "$(barred)" '["cug1","hugood"]'
post /library/import-failures/seen "$(jq -nc --argjson p "$(P "$CO/g/hold-pass.png")" '{paths: $p}')" > /dev/null
stopbe; startbe $WATCHFAST; vid "$CO/g/cug2.mp4"; wait_for 12 has cug2; wait_for 10 idle
check "…the next start neither tries nor tells it" "$([ -e "$IMP/hold-pass" ] && echo tried) $(from "$CO/g") $(failures "$CO/g")" " cug1.mp4 1 copy,cug2.mp4 1 copy,hugood.mp4 1 copy []"
rm -f "$HOLD"; sleep 1; pic "$CO/g/hold-pass.png"
if wait_for 12 has hold-pass; then ok "…a changed file is tried again"; else bad "…a changed file is tried again"; fi
# looking into a folder is what it dies of: a project.json whose read never returns (a FIFO)
mkdir -p "$CO/i/aaweb" "$CO/i/fifo"; mkfifo "$CO/i/fifo/project.json"; printf '{"type":"web","file":"x.html"}' > "$CO/i/aaweb/project.json"; vid "$CO/i/cui1.mp4"; sleep 0.5
looking() { grep -qs '"look:[^"]*"\]$' <(tail -qn1 "$QU"/*) && grep -qs "i/fifo" "$QU"/*; }
post /library/watched "$(jq -nc --arg w "$CO/i" '{path: $w, copy: true}')" > /dev/null
DIED=""
for n in 1 2 3; do wait_for 8 looking && DIED+=$n; killbe; startbe $WATCHFAST; done
wait_for 12 has cui1; wait_for 10 idle; wait_for 5 failed_is "$CO/i" "[[\"fifo\",\"$GU\"]]"
check "a pass that died three times looking into a folder: left out and told, the rest comes in" "$DIED $(from "$CO/i") $(failures "$CO/i") $(queued)" "123 cui1.mp4 1 copy [[\"fifo\",\"$GU\"]] 0"
post /library/import-failures/seen "$(jq -nc --argjson p "$(P "$CO/i/fifo")" '{paths: $p}')" > /dev/null
stopbe; startbe LIASCAPE_WATCH_NO_EVENTS=1 LIASCAPE_WATCH_STABLE_MS=300 LIASCAPE_WATCH_RESCAN_MS=400; vid "$CO/i/cui2.mp4"; wait_for 12 has cui2; wait_for 10 idle; sleep 1
check "…the next start neither looks into it nor tells it" "$(from "$CO/i") $(failures "$CO/i")" "cui1.mp4 1 copy,cui2.mp4 1 copy []"
AT=$(stat -c %y "$QU"); sleep 2
check "passes that find nothing new write no record (one every 0.4 s)" "$([ "$(stat -c %y "$QU")" = "$AT" ] && echo none)" none
rm "$CO/i/fifo/project.json"; wevid "$CO/i/fifo" "Cut Fifo"
if wait_for 12 has "Cut Fifo"; then ok "…changed, it is looked into again and comes in"; else bad "…changed, it is looked into again and comes in"; fi
check "…and a pass that did find something wrote one (else the check before proved nothing)" "$([ "$(stat -c %y "$QU")" != "$AT" ] && echo wrote)" wrote
rm -r "$CO/i/aaweb"; sleep 1; wait_for 10 idle; stopbe; AT=$(stat -c %y "$QU"); startbe LIASCAPE_WATCH_NO_EVENTS=1 LIASCAPE_WATCH_STABLE_MS=300 LIASCAPE_WATCH_RESCAN_MS=400; sleep 3
check "a start's first pass over folders the library has as they are writes none either" "$(has "Cut Fifo" && echo known) $([ "$(stat -c %y "$QU")" = "$AT" ] && echo none)" "known none"
for d in g i; do post /library/watched "$(jq -nc --arg w "$CO/$d" '{path: $w, remove: true}')" > /dev/null; done
# a base scene the pass dies on (a FIFO holds its copy): given up on, its preset doesn't bring it in after all
mkdir -p "$CO/j/zp"; scene "$CO/j/900000666" cujb; mkdir "$CO/j/900000666/sub"; mkfifo "$CO/j/900000666/sub/hold.bin"
printf '{"title":"cujp","dependency":"900000666","preset":{"x":1}}' > "$CO/j/zp/project.json"; sleep 0.5
stopbe; startbe $WATCHFAST; post /library/watched "$(jq -nc --arg w "$CO/j" '{path: $w, copy: true}')" > /dev/null
staged() { [ -n "$(find "$LIB/.trash" -path '*/import-*/sub' 2>/dev/null)" ]; }
DIED=""
for n in 1 2 3; do wait_for 12 staged && DIED+=$n; killbe; startbe $WATCHFAST; done
wait_for 12 has cujp; wait_for 8 idle; wait_for 5 failed_is "$CO/j" "[[\"900000666\",\"$GU\"]]"
check "a base scene the pass died on three times is left out and told; its preset comes in and doesn't bring it" \
  "$DIED $(from "$CO/j") $(failures "$CO/j") $(item cujp | jq -r .presetReason) $(queued) $(stages)" "123 zp 1 copy [[\"900000666\",\"$GU\"]] Needs its base scene 0 0"
mkdir "$CO/j/zq"; printf '{"title":"cujq","dependency":"900000666","preset":{"x":2}}' > "$CO/j/zq/project.json"; wait_for 12 has cujq; wait_for 5 idle; sleep 1
check "…nor does a preset that names it later" "$(from "$CO/j") $(item cujq | jq -r .presetReason) $(queued) $(stages)" "zp 1 copy,zq 1 copy Needs its base scene 0 0"
rm "$CO/j/900000666/sub/hold.bin"; sleep 1; touch "$CO/j/900000666/project.json"
if wait_for 12 has cujb; then ok "…changed, it comes in"; else bad "…changed, it comes in"; fi
wait_for 5 idle; check "…and both presets play over it" "$(item cujp | jq -c .presetReason) $(item cujq | jq -c .presetReason)" "null null"
# killed once a watched video is in the index, its card picture still being made: a new video, then the same one changed
stopbe; startbe $WATCHFAST   # a pass still stuck above (a RED run) holds up every import after it
mkdir -p "$CO/k"; vid "$CO/k/hold-card.mp4"; vid "$CO/changed.mp4" red; sleep 0.5; touch "$HOLD"
sigof() { jq -r '.["hold-card"].sourceSig // ""' "$IMP/index.json"; }
carded() { [ -s "$IMP/hold-card/hold-card.jpg" ] && [ "$(sha1sum < "$IMP/hold-card/hold-card.jpg")" != "$1" ]; }
post /library/watched "$(jq -nc --arg w "$CO/k" '{path: $w, copy: true}')" > /dev/null
wait_for 12 has hold-card || bad "the video never landed (proved nothing)"; carded "" && bad "its card was made already (proved nothing)"
killbe; rm -f "$HOLD"; startbe $WATCHFAST; wait_for 10 carded ""
check "killed before a watched new video had its card picture: the next start makes it, in once, on the playlist" \
  "$(carded "" && echo card) $(from "$CO/k") $(jq -c --arg d "$IMP/hold-card/" '[(.videoPaths // .VideoPaths)[] | select(startswith($d))] | length' "$XDG_CONFIG_HOME/liascape/playlist_state.json")" "card hold-card.mp4 1 copy 1"
wait_for 5 idle; stopbe; jq -c '.["hold-card"] += {loudnessI: -30, loudnessTP: -9, loudnessLRA: 1, loudnessThresh: -40, loudnessFile: "was"}' "$IMP/index.json" > "$T/lidx" && mv "$T/lidx" "$IMP/index.json"
WASCARD=$(sha1sum < "$IMP/hold-card/hold-card.jpg"); WASSIG=$(sigof); touch "$HOLD"; startbe $WATCHFAST; cp "$CO/changed.mp4" "$CO/k/hold-card.mp4"
resigned() { [ "$(sigof)" != "$WASSIG" ]; }
wait_for 12 resigned || bad "the changed video was never imported (proved nothing)"; carded "$WASCARD" && bad "its new card was made already (proved nothing)"
killbe; rm -f "$HOLD"; startbe $WATCHFAST; wait_for 10 carded "$WASCARD"
check "…the same for a changed one: its card is the new file's, the loudness it keeps is known to be the old file's" \
  "$(carded "$WASCARD" && echo new) $(jq -c '.["hold-card"] | [.loudnessI, .loudnessFile]' "$IMP/index.json") $(from "$CO/k") $(failures "$CO/k")" "new [-30,\"\"] hold-card.mp4 1 copy []"
for d in j k; do post /library/watched "$(jq -nc --arg w "$CO/$d" '{path: $w, remove: true}')" > /dev/null; done
# the folder of pending imports can't be read (the namespace's root reads a 000 folder of its own: then the real root's)
stopbe; mv "$QU" "$T/imports.kept"; mkdir "$QU"; chmod 000 "$QU"
if ls "$QU" > /dev/null 2>&1; then
  rmdir "$QU"; for d in /root /proc/1/fd; do ls "$d" > /dev/null 2>&1 || { ln -s "$d" "$QU"; break; }; done
fi
if ls "$QU" > /dev/null 2>&1 || { [ ! -d "$QU" ] && [ ! -L "$QU" ]; }; then bad "an imports folder that can't be read (couldn't make one: proved nothing)"; fi
( startbe; [ "$(api -o /dev/null -w '%{http_code}' "$U/library")" = 200 ] && echo up > "$T/unread.up"; stopbe ) > "$T/unread.log" 2>&1
check "an imports folder that can't be read: the backend starts and says so" "$(cat "$T/unread.up" 2>/dev/null) $(grep -c "import: $QU can't be read" "$LOG")" "up 1"
if [ -L "$QU" ]; then rm "$QU"; else chmod 755 "$QU"; rmdir "$QU"; fi; mv "$T/imports.kept" "$QU"
startbe
post /settings '{"autoAddLibraryToPlaylist":false}' > /dev/null
while IFS= read -r k; do post /library/delete "$(item "$k")" > /dev/null; done < <(lib | jq -r '.[].title | select(test("^(cu[a-n]|hold-|hugood|Cut )"))')
stopbe

echo "== lively: Lively Wallpaper's shared packages, a folder or a .zip with LivelyInfo.json at its root"
# Fixtures made here in LivelyInfo.json's documented form. Its docs give a `Type` only for an application (0); every other
# package here says 1, so the wallpaper file's name alone decides its kind. Packages are untrusted: a zip with a path out of
# it, a link, a file twice, too many files, or over the size cap (lowered to 2 MB for this run) is refused whole, nothing
# written outside the library.
LV=$T/lively; mkdir -p "$LV"
lvinfo() {   # $1 folder, $2 Type, $3 FileName, $4 Title, $5 Thumbnail, $6 Preview
  mkdir -p "$1"; jq -n --argjson t "$2" --arg f "$3" --arg n "$4" --arg th "${5:-}" --arg p "${6:-}" \
    '{AppVersion: "2.0.6.0", Title: $n, Thumbnail: (if $th == "" then null else $th end), Preview: (if $p == "" then null else $p end),
      Desc: "Made for a test", Author: "Test Author", License: "MIT", Contact: "https://example.invalid/w", Type: $t, FileName: $f,
      Arguments: null, IsAbsolutePath: false}' > "$1/LivelyInfo.json"
}
# mkzip <out> <entry>…: name=path a file under that exact name; L:name=target a link entry
mkzip() { python3 -I - "$@" <<'PY'
import sys, zipfile
out, *entries = sys.argv[1:]
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
    for e in entries:
        link = e.startswith("L:")
        name, val = (e[2:] if link else e).split("=", 1)
        zi = zipfile.ZipInfo(name)
        zi.compress_type = zipfile.ZIP_DEFLATED
        if link:
            zi.create_system = 3; zi.external_attr = 0o120777 << 16
            z.writestr(zi, val)
        else:
            zi.external_attr = 0o100644 << 16
            z.writestr(zi, open(val, "rb").read())
PY
}
gifmk() { ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=${2:-red}:s=32x32:rate=4:duration=1" "$1"; }
# a folder package: a video, its thumbnail and preview gif
lvinfo "$LV/vidpkg" 1 clip.mp4 "Lively Video" thumb.jpg prev.gif; vid "$LV/vidpkg/clip.mp4"; pic "$LV/vidpkg/thumb.jpg"; gifmk "$LV/vidpkg/prev.gif"
# zip packages: a gif; a video in a subfolder; a picture
Z=$T/lively-parts; mkdir -p "$Z"
lvinfo "$Z/gif" 1 anim.gif "Lively Gif" t.png; gifmk "$Z/gif/anim.gif" yellow; pic "$Z/gif/t.png"
mkzip "$LV/gifpkg.zip" "LivelyInfo.json=$Z/gif/LivelyInfo.json" "anim.gif=$Z/gif/anim.gif" "t.png=$Z/gif/t.png"
lvinfo "$Z/zv" 1 media/v.mp4 "Lively Zip Video"; vid "$Z/zv/v.mp4" green
# as a Windows editor saves it: a byte-order mark first
printf '\xef\xbb\xbf' | cat - "$Z/zv/LivelyInfo.json" > "$Z/zv/bom" && mv "$Z/zv/bom" "$Z/zv/LivelyInfo.json"
mkzip "$LV/vidzip.zip" "LivelyInfo.json=$Z/zv/LivelyInfo.json" "media/v.mp4=$Z/zv/v.mp4"
lvinfo "$Z/pic" 1 still.png "Lively Picture"; pic "$Z/pic/still.png"
mkzip "$LV/picpkg.zip" "LivelyInfo.json=$Z/pic/LivelyInfo.json" "still.png=$Z/pic/still.png"
# skipped: web (folder and zip), a stream, an application, a malformed LivelyInfo.json (folder and zip)
lvinfo "$LV/webpkg" 1 index.html "Lively Web"; echo '<html>' > "$LV/webpkg/index.html"
lvinfo "$Z/web" 1 index.html "Lively Web Zip"; echo '<html>' > "$Z/web/index.html"
mkzip "$LV/webpkg.zip" "LivelyInfo.json=$Z/web/LivelyInfo.json" "index.html=$Z/web/index.html"
lvinfo "$LV/streampkg" 1 "https://example.invalid/live" "Lively Stream"
lvinfo "$LV/apppkg" 0 App1.exe "Lively App"; echo 'MZ' > "$LV/apppkg/App1.exe"
mkdir -p "$LV/badjson"; printf '{"Title": "Broken", "Type": 7,' > "$LV/badjson/LivelyInfo.json"; vid "$LV/badjson/v.mp4"
printf '[1, 2' > "$Z/bad.json"; mkzip "$LV/badjson.zip" "LivelyInfo.json=$Z/bad.json" "v.mp4=$Z/zv/v.mp4"
# untrusted: a zip-slip entry, an absolute entry, a link entry, an oversized zip; a folder package naming a file outside it
echo escaped > "$Z/escaped.txt"
mkzip "$LV/slip.zip" "LivelyInfo.json=$Z/zv/LivelyInfo.json" "media/v.mp4=$Z/zv/v.mp4" "../../lively-escaped.txt=$Z/escaped.txt"
mkzip "$LV/abs.zip" "LivelyInfo.json=$Z/zv/LivelyInfo.json" "media/v.mp4=$Z/zv/v.mp4" "$T/lively-abs-escaped.txt=$Z/escaped.txt"
mkzip "$LV/link.zip" "LivelyInfo.json=$Z/zv/LivelyInfo.json" "media/v.mp4=$Z/zv/v.mp4" "L:out=$T"
mkzip "$LV/backslash.zip" "LivelyInfo.json=$Z/zv/LivelyInfo.json" "media/v.mp4=$Z/zv/v.mp4" "..\\..\\lively-back-escaped.txt=$Z/escaped.txt"
mkzip "$LV/drive.zip" "LivelyInfo.json=$Z/zv/LivelyInfo.json" "media/v.mp4=$Z/zv/v.mp4" "C:\\lively-drive-escaped.txt=$Z/escaped.txt"
mkzip "$LV/twice.zip" "LivelyInfo.json=$Z/zv/LivelyInfo.json" "media/v.mp4=$Z/zv/v.mp4" "Media\\V.mp4=$Z/escaped.txt"
lvinfo "$LV/fakevid" 1 v.mp4 "Lively Fake Video"; printf '#EXTM3U\nhttp://example.invalid/x.ts\n' > "$LV/fakevid/v.mp4"
python3 -I - "$LV/many.zip" "$Z/zv/LivelyInfo.json" "$Z/zv/v.mp4" <<'PY'
import sys, zipfile
out, info, v = sys.argv[1:]
with zipfile.ZipFile(out, "w") as z:
    z.write(info, "LivelyInfo.json"); z.write(v, "media/v.mp4")
    for i in range(10000): z.writestr(f"x/{i}", b"")
PY
head -c 3000000 /dev/urandom > "$Z/big.bin"
mkzip "$LV/big.zip" "LivelyInfo.json=$Z/zv/LivelyInfo.json" "media/v.mp4=$Z/zv/v.mp4" "big.bin=$Z/big.bin"
vid "$T/lively-outside.mp4"
lvinfo "$LV/escape" 1 ../../lively-outside.mp4 "Lively Escape"
lvinfo "$LV/escapelink" 1 v.mp4 "Lively Escape Link"; ln -s "$T/lively-outside.mp4" "$LV/escapelink/v.mp4"
# a zip that is no Lively package: not a wallpaper, never listed
mkzip "$LV/notes.zip" "readme.txt=$Z/escaped.txt"
# zips whose wallpaper isn't the size they state, in a folder of their own: `small` holds 3 MB (over the cap) and states 5000
# bytes, `large` states more than it holds. Only unpacking shows it: refused then, nothing kept.
LL=$T/lively-lies; mkdir -p "$LL"
cat "$Z/zv/v.mp4" <(head -c 3000000 /dev/zero) > "$Z/padded.mp4"
python3 -I - "$LL" "$Z/zv" "$Z/padded.mp4" <<'PY'
import json, struct, sys, zipfile
out, zv, padded = sys.argv[1:]
for name, src, states in (("small", padded, 5000), ("large", f"{zv}/v.mp4", 1000000)):
    p = f"{out}/{name}.zip"
    with zipfile.ZipFile(p, "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr("LivelyInfo.json", json.dumps({"Title": f"Lively Lie {name}", "Type": 1, "FileName": "v.mp4"}))
        z.write(src, "v.mp4")
        at = z.getinfo("v.mp4").header_offset
    b = bytearray(open(p, "rb").read())
    struct.pack_into("<I", b, at + 22, states)                        # its local header's size
    struct.pack_into("<I", b, b.rindex(b"PK\x01\x02") + 24, states)   # the central directory's, the last entry's
    open(p, "wb").write(b)
PY
# a Lively zip whose wallpaper's data is damaged (its LivelyInfo.json reads)
mkzip "$LV/damaged.zip" "LivelyInfo.json=$Z/zv/LivelyInfo.json" "media/v.mp4=$Z/zv/v.mp4"
python3 -I - "$LV/damaged.zip" <<'PY'
import struct, sys, zipfile
p = sys.argv[1]
with zipfile.ZipFile(p) as z: e = z.getinfo("media/v.mp4")
b = bytearray(open(p, "rb").read())
at = e.header_offset + 30 + sum(struct.unpack_from("<HH", b, e.header_offset + 26))
b[at:at + e.compress_size] = b"\xff" * e.compress_size
open(p, "wb").write(b)
PY
# an honest zip whose wallpaper alone is over the cap
lvinfo "$Z/bw" 1 media/v.mp4 "Lively Big Wallpaper"
mkzip "$LV/bigwall.zip" "LivelyInfo.json=$Z/bw/LivelyInfo.json" "media/v.mp4=$Z/padded.mp4"
# few files, but 18 MB of names: the list itself is more than the reader takes in
python3 -I - "$Z/list.zip" "$Z/zv/LivelyInfo.json" "$Z/zv/v.mp4" <<'PY'
import sys, zipfile
out, info, v = sys.argv[1:]
with zipfile.ZipFile(out, "w") as z:
    z.write(info, "LivelyInfo.json"); z.write(v, "media/v.mp4")
    for i in range(300): z.writestr(f"{i:03}" + "n" * 60000, b"")
PY
LV_SUM=$(treesum "$LV")
startbe LIASCAPE_LIVELY_MAX_BYTES=2000000 LIASCAPE_WATCH_DEBOUNCE_MS=300 LIASCAPE_WATCH_STABLE_MS=800 LIASCAPE_WATCH_RESCAN_MS=60000
LB=$(cd "$LIB" && find . | sort | sha1sum)
SL=$(post /library/scan "$(jq -nc --arg p "$LV" '{paths: [$p]}')")
echo "$SL" > "$T/scan-lively.txt"
check "scan: the playable packages one item each, titled from LivelyInfo.json" \
  "$(echo "$SL" | jq -c --arg s "$LV/" '[.items[] | [(.path | ltrimstr($s)), .kind, .title, .inLibrary]] | sort')" \
  '[["gifpkg.zip","gif","Lively Gif",false],["picpkg.zip","image","Lively Picture",false],["vidpkg","video","Lively Video",false],["vidzip.zip","video","Lively Zip Video",false]]'
check "scan: every other package skipped, each with its reason" \
  "$(echo "$SL" | jq -c --arg s "$LV/" '[.skipped[] | [(.path | ltrimstr($s)), .title, .reason]] | sort')" \
  "$(jq -c 'sort' <<'EOF'
[["abs.zip","Lively Zip Video","Its zip holds a path outside the package"],
 ["backslash.zip","Lively Zip Video","Its zip holds a path outside the package"],
 ["damaged.zip","Lively Zip Video","The zip can't be read"],
 ["drive.zip","Lively Zip Video","Its zip holds a path outside the package"],
 ["fakevid","Lively Fake Video","Its wallpaper file is a kind Liascape can't play"],
 ["many.zip","Lively Zip Video","Too many files to import (over 10,000)"],
 ["apppkg","Lively App","An application wallpaper (a program to run): not supported"],
 ["badjson","badjson","Its LivelyInfo.json can't be read"],
 ["badjson.zip","badjson","Its LivelyInfo.json can't be read"],
 ["bigwall.zip","Lively Big Wallpaper","Too big to import (over 2 MB unpacked)"],
 ["big.zip","Lively Zip Video","Too big to import (over 2 MB unpacked)"],
 ["escape","Lively Escape","Its wallpaper file is outside the package"],
 ["escapelink","Lively Escape Link","Its wallpaper file is outside the package"],
 ["link.zip","Lively Zip Video","Its zip holds a link"],
 ["slip.zip","Lively Zip Video","Its zip holds a path outside the package"],
 ["streampkg","Lively Stream","A web address or stream: Liascape can't play those yet"],
 ["twice.zip","Lively Zip Video","Its zip holds the same file twice"],
 ["webpkg","Lively Web","A web wallpaper: Liascape can't play web wallpapers yet"],
 ["webpkg.zip","Lively Web Zip","A web wallpaper: Liascape can't play web wallpapers yet"]]
EOF
)"
check "scan: a zip that is no Lively package is neither listed nor skipped" \
  "$(echo "$SL" | jq -c '[(.items[], .skipped[]) | .path | select(endswith("notes.zip"))]')" '[]'
check "scan: a Lively package is a scan of its own (one dropped zip)" \
  "$(post /library/scan "$(jq -nc --arg p "$LV/gifpkg.zip" '{paths: [$p]}')" | jq -c '[.items[] | [.kind, .title]]')" '[["gif","Lively Gif"]]'
check "scan: a zip dropped alone that is no Lively package, or no zip at all, says so" \
  "$(cp "$Z/escaped.txt" "$Z/broken.zip"; post /library/scan "$(jq -nc --argjson p "$(P "$LV/notes.zip" "$Z/broken.zip")" '{paths: $p}')" | jq -c '[.skipped[].reason]')" \
  '["Not a Lively Wallpaper package: no LivelyInfo.json at its root","The zip can'"'"'t be read"]'
check "scan: a zip whose list of files is too long to read is refused" \
  "$(post /library/scan "$(jq -nc --arg p "$Z/list.zip" '{paths: [$p]}')" | jq -c '[(.items | length), (.skipped[] | .reason)]')" '[0,"The zip can'"'"'t be read"]'
check "scan: a skipped package dropped alone says why" \
  "$(post /library/scan "$(jq -nc --arg p "$LV/webpkg" '{paths: [$p]}')" | jq -c '[(.items | length), (.skipped[] | .reason)]')" \
  '[0,"A web wallpaper: Liascape can'"'"'t play web wallpapers yet"]'
check "scan: writes nothing" "$(cd "$LIB" && find . | sort | sha1sum)" "$LB"
# every package sent, the skipped ones too: only the playable ones land, each identified again
ALLP=$(echo "$SL" | jq -c '[(.items[], .skipped[]) | .path]')
post /library/import-found "$(jq -nc --argjson p "$ALLP" '{paths: $p, copy: false}')" > /dev/null
wait_for 30 idle; wait_for 10 has "Lively Picture"
check "import: only the playable packages land" \
  "$(lib | jq -c '[.[].title | select(startswith("Lively"))] | sort')" '["Lively Gif","Lively Picture","Lively Video","Lively Zip Video"]'
check "a linked folder package: its video a link to the package's file" \
  "$(item "Lively Video" | jq -r .videoPath) $(readlink "$IMP/Lively Video/Lively Video.mp4")" "$IMP/Lively Video/Lively Video.mp4 $LV/vidpkg/clip.mp4"
check "…its preview gif and a card picture, author and description from LivelyInfo.json" \
  "$(item "Lively Video" | jq -c '[.thumbnailPath, .animatedThumbnailPath, .authorName, .description]') $(cmp -s "$LV/vidpkg/prev.gif" "$IMP/Lively Video/preview.gif" && echo same)" \
  "[\"$IMP/Lively Video/Lively Video.jpg\",\"$IMP/Lively Video/preview.gif\",\"Test Author\",\"Made for a test\"] same"
check "a zip package: its gif unpacked into the library's own copy, the same bytes" \
  "$(item "Lively Gif" | jq -r .videoPath) $([ -L "$IMP/Lively Gif/Lively Gif.gif" ] && echo link || cmp -s "$Z/gif/anim.gif" "$IMP/Lively Gif/Lively Gif.gif" && echo same)" \
  "$IMP/Lively Gif/Lively Gif.gif same"
check "…a video from a subfolder of the zip, a picture as a still" \
  "$(item "Lively Zip Video" | jq -r .videoPath) $(cmp -s "$Z/zv/v.mp4" "$IMP/Lively Zip Video/Lively Zip Video.mp4" && echo same) $(item "Lively Picture" | jq -r .videoPath)" \
  "$IMP/Lively Zip Video/Lively Zip Video.mp4 same $IMP/Lively Picture/Lively Picture.still.png"
check "…each with a card picture" "$(for t in "Lively Gif" "Lively Zip Video" "Lively Picture"; do [ -s "$IMP/$t/$t.jpg" ] && echo -n y; done)" yyy
# all the trash holds but the deleted wallpapers' batches (8 hex digits)
unpacked() { find "$LIB/.trash" -mindepth 1 -maxdepth 1 2>/dev/null | grep -cvE '/[0-9a-f]{8}$'; }
check "nothing written outside the library, no unpacked leftovers" \
  "$(find "$T" -name 'lively-*escaped*' | wc -l) $(unpacked)" "0 0"
# the liars: the scan has only their word for it, the import finds out
post /library/import-found "$(jq -nc --argjson p "$(P "$LL/small.zip" "$LL/large.zip")" '{paths: $p, copy: false}')" > /dev/null; wait_for 30 idle
check "a zip that lies about its size: nothing lands, nothing is left behind" \
  "$(lib | jq -c '[.[].title | select(startswith("Lively Lie"))]') $(find "$IMP" -maxdepth 1 -name 'Lively Lie*' | wc -l) $(unpacked) $(grep -c "import: $LL/.*The zip can't be read" "$LOG")" "[] 0 0 2"
check "…both are told, by the zip's name" "$(api "$U/library/import-failures" | jq -c --arg d "$LL/" '[.failures[] | select(.path | startswith($d)) | [.name, .reason]] | sort')" \
  '[["large.zip","The zip can'"'"'t be read"],["small.zip","The zip can'"'"'t be read"]]'
check "…and the next scan says so" "$(post /library/scan "$(jq -nc --arg p "$LL" '{paths: [$p]}')" | jq -c '[(.items | length), (.skipped[] | [.title, .reason])]')" \
  '[0,["Lively Lie large","The zip can'"'"'t be read"],["Lively Lie small","The zip can'"'"'t be read"]]'
check "a re-scan: what landed is in the library" \
  "$(post /library/scan "$(jq -nc --arg p "$LV" '{paths: [$p]}')" | jq -c --arg s "$LV/" '[.items[] | select(.inLibrary) | .path | ltrimstr($s)] | sort')" \
  '["gifpkg.zip","picpkg.zip","vidpkg","vidzip.zip"]'
# a watched folder: a zip package dropped there comes in, a web one never does
LW=$T/lively-watched; mkdir -p "$LW"
post /library/import-found "$(jq -nc --arg w "$LW" '{paths: [], copy: false, watch: $w}')" > /dev/null
lvinfo "$Z/w" 1 w.mp4 "Lively Watched"; vid "$Z/w/w.mp4" white
mkzip "$LW/.w.part" "LivelyInfo.json=$Z/w/LivelyInfo.json" "w.mp4=$Z/w/w.mp4"; mv "$LW/.w.part" "$LW/watched.zip"
cp "$LV/webpkg.zip" "$LW/web.zip"
if wait_for 8 has "Lively Watched"; then ok "a watched folder: a Lively zip dropped there comes in"; else bad "a watched folder: a Lively zip dropped there comes in"; fi
check "…a copy (a zip can't be linked), the web one never" \
  "$([ -L "$IMP/Lively Watched/Lively Watched.mp4" ] && echo link || echo copy) $(item "Lively Web Zip")" "copy null"
# the same zip exported again with a gif instead: the item follows, its old video gone
lvinfo "$Z/w2" 1 w.gif "Lively Watched"; gifmk "$Z/w2/w.gif"
mkzip "$LW/.w.part" "LivelyInfo.json=$Z/w2/LivelyInfo.json" "w.gif=$Z/w2/w.gif"; mv "$LW/.w.part" "$LW/watched.zip"
nowgif() { [ "$(item "Lively Watched" | jq -r .videoPath)" = "$IMP/Lively Watched/Lively Watched.gif" ]; }
if wait_for 12 nowgif; then ok "…a changed zip: imported again, what it was before gone"; else bad "…a changed zip: imported again, what it was before gone — $(ls "$IMP/Lively Watched")"; fi
# a linked Wallpaper Engine folder there becomes a Lively package, whose files the item must not write into it (§ linked's
# comparison); first one whose picture can't be read, then one that plays, then a Wallpaper Engine folder again
MO=$LW/morph; ownfolder "$MO" "Lively Morph"; vid "$MO/other.mp4" red; gifmk "$MO/moving.gif"; printf '\x89PNG\r\n\x1a\nno picture' > "$MO/bad.png"
wait_for 10 has "Lively Morph"
check "a watched Wallpaper Engine folder: a link to it" "$(state "Lively Morph")" "$MO import:$MO"
lvinfo "$MO" 1 bad.png "Lively Morph"; rm "$MO/project.json"; snap "$MO" > "$T/morph.snap"
if wait_for 12 grep -q "watch: $MO: ffmpeg couldn't read" "$LOG"; then ok "it becomes a Lively package that can't be placed"; else bad "it becomes a Lively package that can't be placed (proved nothing)"; fi
check "…the link and its entry as they were, nothing left behind, the folder unchanged" \
  "$(state "Lively Morph") $(find "$LIB/.trash" -name 'import-*' 2>/dev/null | wc -l) $(same "$T/morph.snap" "$MO")" "$MO import:$MO 0 unchanged"
lvinfo "$MO" 1 other.mp4 "Lively Morph" "" moving.gif; snap "$MO" > "$T/morph.snap"
wait_for 12 unlinked "Lively Morph"
check "…then one that plays: the item gets a folder of its own, linking the package's file" \
  "$(unlinked "Lively Morph" && echo own) $(readlink "$IMP/Lively Morph/Lively Morph.mp4") $(cmp -s "$MO/moving.gif" "$IMP/Lively Morph/preview.gif" && echo same) $(item "Lively Morph" | jq -c '[.videoPath, .authorName]')" \
  "own $MO/other.mp4 same [\"$IMP/Lively Morph/Lively Morph.mp4\",\"Test Author\"]"
check "…the package's import changed no file of the user's folder" "$(same "$T/morph.snap" "$MO")" unchanged
printf '{"type":"video","file":"v.mp4","title":"Lively Morph"}' > "$MO/project.json"; snap "$MO" > "$T/morph.snap"
relinked() { [ "$(readlink "$IMP/Lively Morph")" = "$MO" ]; }
wait_for 12 relinked
check "…a Wallpaper Engine folder again: a link to it, without the package's author, unchanged" \
  "$(state "Lively Morph") $(item "Lively Morph" | jq -c '[.videoPath, .authorName]') $(same "$T/morph.snap" "$MO")" "$MO import:$MO [\"$IMP/Lively Morph/v.mp4\",null] unchanged"
post /library/watched "$(jq -nc --arg w "$LW" '{path: $w, remove: true}')" > /dev/null
for t in "Lively Video" "Lively Gif" "Lively Zip Video" "Lively Picture" "Lively Watched" "Lively Morph"; do post /library/delete "$(item "$t")" > /dev/null; done
check "deleted: the user's folder unchanged" "$(same "$T/morph.snap" "$MO")" unchanged
# a package's own preview is stored as preview.gif / preview.webp, the very name a gif titled "preview" has
gifmk "$Z/p.gif" red; base64 -d <<< UklGRiIAAABXRUJQVlA4IBYAAAAwAQCdASoBAAEADsD+JaQAA3AAAAAA > "$Z/p.webp"; gifmk "$Z/w.gif" yellow; vid "$Z/w.mp4" white
titled() {   # $1 wallpaper's extension, $2 preview's: which of the two the item "preview" holds under its own name
  local d=$Z/titled-$1-$2; lvinfo "$d" 1 "w.$1" preview "" "p.$2"; cp "$Z/w.$1" "$Z/p.$2" "$d/"
  post /library/import-found "$(jq -nc --arg p "$d" '{paths: [$p], copy: true}')" > /dev/null; wait_for 30 idle; wait_for 10 has preview
  echo "$(item preview | jq -r .videoPath) $(cmp -s "$Z/w.$1" "$IMP/preview/preview.$1" && echo wallpaper) $(cmp -s "$Z/p.$2" "$IMP/preview/preview.$2" && echo preview)"
  post /library/delete "$(item preview)" > /dev/null
}
check "a gif titled preview: its own gif preview never takes its place" "$(titled gif gif)" "$IMP/preview/preview.gif wallpaper "
check "…nor does a webp one" "$(titled gif webp | grep -o '^.* wallpaper')" "$IMP/preview/preview.gif wallpaper"
check "a video titled preview keeps both apart" "$(titled mp4 gif) $(titled mp4 webp)" "$IMP/preview/preview.mp4 wallpaper preview $IMP/preview/preview.mp4 wallpaper preview"
# made on Windows: LivelyInfo.json's names differ from the files' in case alone, a subfolder's too. The thumbnails are square
# (a frame of the video isn't), so the card's shape says which one it was made from.
LC=$T/lively-case; mkdir -p "$LC/folder/media"
square() { ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=green:s=40x40" -frames:v 1 "$1"; }
lvinfo "$LC/folder" 1 'Media\Clip.MP4' "Lively Case Folder" Thumb.JPG PREV.gif
vid "$LC/folder/media/clip.mp4"; square "$LC/folder/thumb.jpg"; cp "$Z/p.gif" "$LC/folder/prev.gif"
lvinfo "$Z/case" 1 'Media\Clip.MP4' "Lively Case Zip" Thumb.JPG PREV.gif
mkzip "$LC/zip.zip" "LivelyInfo.json=$Z/case/LivelyInfo.json" "media/clip.mp4=$LC/folder/media/clip.mp4" "thumb.jpg=$LC/folder/thumb.jpg" "prev.gif=$Z/p.gif"
for n in Exact Twins; do mkdir -p "$LC/$n"; vid "$LC/$n/Clip.mp4" red; vid "$LC/$n/clip.mp4" blue; done
lvinfo "$LC/Exact" 1 clip.mp4 "Lively Case Exact"; lvinfo "$LC/Twins" 1 CLIP.mp4 "Lively Case Twins"
lvinfo "$LC/link" 1 V.MP4 "Lively Case Link"; ln -s "$T/lively-outside.mp4" "$LC/link/v.mp4"
mkdir -p "$T/lively-out"; vid "$T/lively-out/v.mp4"
lvinfo "$LC/linkdir" 1 Media/V.MP4 "Lively Case Link Folder"; ln -s "$T/lively-out" "$LC/linkdir/media"
lvinfo "$LC/missing" 1 Gone.mp4 "Lively Case Missing"; vid "$LC/missing/gone2.mp4"
LC_SUM=$(treesum "$LC")
SC=$(post /library/scan "$(jq -nc --arg p "$LC" '{paths: [$p]}')")
check "names in another case: a folder's and a zip's files are found" "$(echo "$SC" | jq -c '[.items[].title] | sort')" \
  '["Lively Case Exact","Lively Case Folder","Lively Case Twins","Lively Case Zip"]'
check "…a link out of the package is still refused, a file that isn't there still missing" "$(echo "$SC" | jq -c '[.skipped[] | [.title, .reason]] | sort')" \
  '[["Lively Case Link","Its wallpaper file is outside the package"],["Lively Case Link Folder","Its wallpaper file is outside the package"],["Lively Case Missing","Its wallpaper file isn'"'"'t in the package"]]'
post /library/import-found "$(echo "$SC" | jq -c '{paths: [(.items[], .skipped[]) | .path], copy: false}')" > /dev/null; wait_for 30 idle; wait_for 10 has "Lively Case Zip"
check "…only the found ones land" "$(lib | jq -c '[.[].title | select(startswith("Lively Case"))] | sort')" "$(echo "$SC" | jq -c '[.items[].title] | sort')"
cased() { echo "$(cmp -s "$LC/folder/media/clip.mp4" "$IMP/$1/$1.mp4" && echo video) $(ffmpeg -nostdin -i "$IMP/$1/$1.jpg" 2>&1 | grep -o '320x[0-9]*' | head -1) $(cmp -s "$Z/p.gif" "$IMP/$1/preview.gif" && echo preview)"; }
check "…each with its own video, thumbnail and preview" "$(cased "Lively Case Folder"), $(cased "Lively Case Zip")" "video 320x320 preview, video 320x320 preview"
check "…a folder's linked under the name it has; the exact name first, else the first in order" \
  "$(for t in Folder Exact Twins; do readlink "$IMP/Lively Case $t/Lively Case $t.mp4"; done | tr '\n' ' ')" "$LC/folder/media/clip.mp4 $LC/Exact/clip.mp4 $LC/Twins/Clip.mp4 "
for t in Folder Zip Exact Twins; do post /library/delete "$(item "Lively Case $t")" > /dev/null; done
check "…every package unchanged" "$(treesum "$LC")" "$LC_SUM"
post /library/import-found "$(jq -nc --arg p "$LV/vidpkg" '{paths: [$p], copy: true}')" > /dev/null; wait_for 30 idle; wait_for 10 has "Lively Video"
check "a folder package copied: the library's own file" \
  "$([ -L "$IMP/Lively Video/Lively Video.mp4" ] && echo link) $(cmp -s "$LV/vidpkg/clip.mp4" "$IMP/Lively Video/Lively Video.mp4" && echo same)" " same"
post /library/delete "$(item "Lively Video")" > /dev/null
check "deleted: every package unchanged, the linked one's file still there" "$(treesum "$LV") $([ -f "$LV/vidpkg/clip.mp4" ] && echo there)" "$LV_SUM there"
# cleared: nothing a watched folder holds comes in again until that folder is added again
CL=$T/cleared; mkdir -p "$CL"; vid "$CL/cl1.mp4"
post /library/watched "$(jq -nc --arg w "$CL" '{path: $w}')" > /dev/null; wait_for 10 has cl1; wait_for 10 idle
post /library/clear '{}' > /dev/null; vid "$CL/cl2.mp4"
if wait_for 10 has cl2; then ok "the library cleared: a watched folder's new file still comes in"; else bad "the library cleared: a watched folder's new file still comes in"; fi
sleep 1; check "…what was cleared doesn't" "$(item cl1)" null
stopbe

echo "== entry left: a removal for good cut short keeps nothing out"
# held between the item's folder leaving the library and its index entry, and killed there
EL=$T/entry; mkdir -p "$EL/a" "$EL/w" "$EL/b" "$EL/c"; vid "$EL/a/elcopy.mp4"; vid "$EL/w/ellink.mp4"; vid "$EL/w/elstays.mp4"; vid "$EL/b/elb1.mp4"; vid "$EL/b/hold-elb2.mp4"
wevid "$WE/7777777771" "El Download" 7777777771; wevid "$EL/c/7777777771" "El Download" 7777777771; wevid "$EL/c/7777777772" "El Away" 7777777772
EL_SUM=$(treesum "$EL") ELWE_SUM=$(treesum "$WE")
elbe() { startbe LIASCAPE_WATCH_DEBOUNCE_MS=300 LIASCAPE_WATCH_STABLE_MS=300 LIASCAPE_WATCH_RESCAN_MS=60000 "$@"; }
# the entry of $1 (its source folder $2) is left alone: "<entry?> <folder?> <listed?> <volume>"
left() {
  echo "$(jq -r --arg k "$1" 'if has($k) then "entry" else "none" end' "$LIB/${2:-imported}/index.json") $({ [ -e "$LIB/${2:-imported}/$1" ] || [ -L "$LIB/${2:-imported}/$1" ]; } && echo folder) $(lib | jq -r --arg d "$LIB/${2:-imported}/$1/" 'any(.[]; .videoPath | startswith($d))') $(jq -r --arg k "$1" '.[$k].volume // "-"' "$LIB/${2:-imported}/index.json")"
}
cutthere() { wait_for 15 grep -q "test: LIASCAPE_TEST_ENTRY_LEFT $1" "$LOG" || bad "$1's removal isn't held (proved nothing)"; killbe; }
cutdelete() { local it; it=$(item "$1"); post /library/delete "$it" > /dev/null 2>&1 & cutthere "$2"; }
gonestages() { find "$LIB/.trash" -maxdepth 1 -name 'gone-*' 2>/dev/null | wc -l; }
nostages() { [ "$(gonestages)" = 0 ]; }
known() { post /library/scan "$(jq -nc --arg p "$1" '{paths: [$p]}')" | jq -c '[.items[].inLibrary]'; }
WESRC=$(elbe; api "$U/sources" | jq 'map(.name) | index("Wallpaper Engine (Local)")'; stopbe)
getdl() { post /download "$(jq -nc --argjson s "$WESRC" --arg p "$WE/7777777771/v.mp4" '{source: $s, apply: false, oneOff: true, result: {title: "El Download", thumbnailUrl: "", pageUrl: $p, workshopId: "7777777771"}}')"; }
# an imported copy, deleted for good
elbe LIASCAPE_TEST_ENTRY_LEFT='*=30000'
post /library/import-found "$(jq -nc --argjson p "$(P "$EL/a/elcopy.mp4")" '{paths: $p, copy: true}')" > /dev/null; wait_for 20 has elcopy; wait_for 10 idle
getdl > /dev/null
post /library/volume "$(item elcopy | jq -c '{path: .videoPath, intValue: 37}')" > /dev/null
cutdelete elcopy elcopy
check "its folder leaves the library in one step, whole: a kill while its files go leaves no half of it there" "$([ -e "$IMP/elcopy" ] && echo there) $(gonestages) $(cmp "$EL/a/elcopy.mp4" "$LIB"/.trash/gone-*/elcopy.mp4 && echo whole)" " 1 whole"
elbe LIASCAPE_TEST_ENTRY_LEFT='*=30000'
check "a copy's delete killed before its entry went: the entry alone is left, not listed (else this proved nothing)" "$(left elcopy)" "entry  false 37"
if wait_for 10 nostages; then ok "…nothing of its files stays in the trash's staging"; else bad "…nothing of its files stays in the trash's staging"; fi
check "…a scan says the library doesn't have it" "$(known "$EL/a")" "[false]"
post /library/import-found "$(jq -nc --argjson p "$(P "$EL/a/elcopy.mp4")" '{paths: $p, copy: true}')" > /dev/null; wait_for 10 has elcopy; wait_for 10 idle
check "…the import brings it in, once, with the settings its entry kept" "$(from "$EL/a") $(left elcopy) $(cmp "$EL/a/elcopy.mp4" "$IMP/elcopy/elcopy.mp4" && echo same)" "elcopy.mp4 1 copy entry folder true 37 same"
# a Workshop download's own copy
check "a Workshop item downloaded, a backup of it counts as in the library" "$(left 7777777771 workshop) $(known "$EL/c/7777777771")" "entry folder true - [true]"
cutdelete "El Download" 7777777771
# beside it a link whose target is away: that item is the library's all along
ln -s "$T/away/7777777772" "$LIB/local/7777777772"
jq -c '. + {"7777777772": {"title": "El Away", "workshopId": "7777777772", "volume": 41}}' "$LIB/local/index.json" > "$T/lidx" && mv "$T/lidx" "$LIB/local/index.json"
elbe
check "a download's delete killed there: the entry alone is left (else this proved nothing)" "$(left 7777777771 workshop)" "entry  false -"
check "…a scan says the library doesn't have it; one whose link leads to a drive that is away it does" "$(known "$EL/c/7777777771") $(known "$EL/c/7777777772") $(left 7777777772 local)" "[false] [true] entry folder false 41"
getdl > /dev/null
check "…the download brings it in whole" "$(left 7777777771 workshop) $(cmp "$WE/7777777771/v.mp4" "$LIB/workshop/7777777771/v.mp4" && echo whole)" "entry folder true - whole"
# a watched folder's link whose file goes, then is back
post /library/watched "$(jq -nc --arg w "$EL/w" '{path: $w}')" > /dev/null; wait_for 10 has ellink; wait_for 10 has elstays; wait_for 10 idle
stopbe; elbe LIASCAPE_TEST_ENTRY_LEFT='ellink=30000'
mv "$EL/w/ellink.mp4" "$T/ellink.mp4"; cutthere ellink
PASSES=$(grep -c "watch: $EL/w: gone" "$LOG")
elbe; vid "$EL/w/elnext.mp4"; wait_for 10 has elnext; wait_for 10 idle
check "a watched link's removal killed there: a pass leaves the entry alone (else this proved nothing)" \
  "$(left ellink) $(meta ellink | jq -r .watchedFrom) $(( $(grep -c "watch: $EL/w: gone" "$LOG") - PASSES ))" "entry  false - $EL/w 0"
mv "$T/ellink.mp4" "$EL/w/ellink.mp4"
if wait_for 10 has ellink; then ok "…the same file back comes in"; else bad "…the same file back comes in"; fi
wait_for 10 idle; rm "$EL/w/elnext.mp4"; wait_for 10 hasnt elnext
check "…once, a link, the folder's again" "$(from "$EL/w") $(meta ellink | jq -r .watchedFrom)" "ellink.mp4 1 link,elstays.mp4 1 link $EL/w"
# an import still running: what was deleted stays out of it, what it was cut off in comes in though its files are away
stopbe; elbe LIASCAPE_TEST_ENTRY_LEFT='elb1=30000'; touch "$HOLD"
post /library/import-found "$(jq -nc --argjson p "$(P "$EL/b/elb1.mp4" "$EL/b/hold-elb2.mp4")" '{paths: $p, copy: true}')" > /dev/null
wait_for 30 landed hold-elb2 || bad "its card isn't being made (proved nothing)"
cutdelete elb1 elb1; rm -r "$IMP/hold-elb2"; rm -f "$HOLD"
elbe; wait_for 30 has hold-elb2; wait_for 10 idle
check "a running import: one whose delete was killed there stays out, the one it was cut off in comes in" "$(left elb1) $(left hold-elb2) $(queued)" "entry  false - entry folder true - 0"
check "…no source changed" "$(treesum "$EL") $(treesum "$WE")" "$EL_SUM $ELWE_SUM"
stopbe

echo "RESULT pass=$PASS fail=$FAIL"
[ $FAIL = 0 ]
