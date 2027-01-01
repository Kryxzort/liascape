#!/usr/bin/env bash
# Hermetic test of two of the item sidebar's actions (src/backend/Web/AppOps.cs ClearCrash / OpenMedia):
#  crash: POST /library/clear-crash lifts a scene's crash mark field-level (its other index fields kept), /library and a
#         WebSocket `library-item-changed {path, hasCrashed:false}` say so; a second clear (or a path outside the library)
#         changes nothing and writes nothing. POST /library/clear-crash-all (Settings → Housekeeping) lifts every other
#         mark (a scene's, a video's) the same way, answers how many, and a second one clears nothing.
#  open:  POST /open/media hands a library video / GIF / PNG / JPEG to xdg-open (a stub on PATH that records its argv) as
#         ONE argument, the resolved file; it refuses with 403 (and opens nothing) a path outside the library, a symlink
#         escaping it, a `..` path, a .desktop renamed .mp4 or .png, a .desktop behind a forged MP4 box, a script renamed
#         .png, a GIF named .mp4, a video named .png, a link named .mp4 to a .bin, a non-media extension, a directory and a
#         FIFO (without hanging). ApiSecurity.OpenableMedia.
#  import: POST /library/import of a .gif, a .webm and a .MKV stores each under its own (lowercased) extension, its bytes
#         as they were, with a thumbnail; a container the library doesn't name (.ts) as .mp4; a .png and a .jpg as they are,
#         each under a still's name (<key>.still.<ext>, apart from its <key>.jpg thumbnail); another file under a taken title beside it as "<title> (1)", a slash left out of a name, a missing source
#         nothing (400). /library lists the gif as its
#         own animated preview and the videos without one, /media serves each as its own type, the gif and the mkv open in
#         the user's app, a re-import is the same item, delete takes it away; a URL download's <key>.gif beside its video
#         stays its preview, and never stands in for a broken video link. Helpers/ImportService.cs, LibraryService.ResolveItemMedia.
#  link:  POST /library/link and /library/import-link (Web/LinkImportOps.cs) against a stand-in file server on loopback: a
#         file's link resolves by its name and lands in imported/ with the link as its source, told by download-progress and
#         the library-ops "link" operation; again → "already"; a picture → its own bytes; a same-server redirect followed; an unknown
#         site's file named by its Content-Disposition, its page "isn't supported"; refused, landing nothing: a page served
#         as video/mp4, redirects to cloud metadata / the LAN / file: / round a loop, a LAN address, a file over the cap
#         (by its length, and one sending none), a 404; the link's query never logged. A Workshop link: Steam's details
#         (LIASCAPE_STEAM_CM_FIXTURE), the download mode's fallback order (no Steam client or sign-in here: the item's page in
#         the Steam app, the note on its progress, Stop → skipped); a web wallpaper and an unknown id refused. A MoeWalls page
#         goes to MoeWalls (unreachable here).
#  browse download: a Browse source's video (a stand-in site that sends half of it and waits) is no wallpaper until it is
#         whole: not in /library meanwhile, nor after a cancel, a dropped connection, a SIGTERM or a SIGKILL in the middle of
#         it or of its thumbnail and a new start, which clears what the download left (a pasted link's too) and nothing else
#         in the trash; downloaded again it is one whole item. Asked for again, in the library or still coming, it stays one.
#         Helpers/DownloadHelper.cs.
#  workshop copy: the backend killed in the middle of a Workshop item's copy ("Download without subscribing", "Unsubscribe
#         without deleting") and a new start: the half copy is gone from the trash, the library's item and Steam's files are as
#         they were, done again it is whole; the trash's folders that may hold an item's only copy (keep-, relink-, redl-,
#         redl-old-), a batch waiting for its Undo and near-miss names all stay. LibraryService.CopyToTrash.
#  incomplete: Workshop items an interrupted Steam download left empty (a scene whose project.json, scene.pkg and preview.gif
#         are 0 bytes, a video whose file is, the library's own copy of one) list as `downloadIncomplete` (whole ones don't);
#         /apply, play-from and a playlist of only such items refuse with why and nothing plays or is saved as the session.
#         POST /library/redownload: refused for a whole item and outside the library; with no Steam client and no sign-in → the
#         item's page in the Steam app (the order's last step); the library's own copy → the one-off's route, which has no
#         page (409, its files left alone); then through a FAKE steamclient.so (scripts/test-fixtures/fake_steamclient.c, built
#         here when a C compiler is there) its DownloadItem mends Steam's folder in place: whole in /library, every page told;
#         the request ended first (a card's Cancel): Steam's helper stops, no page opens, the item stays as it was.
#         LibraryService.DownloadIncomplete, PlayerHelper.UnplayableReason, Web/RedownloadOps.cs.
#  files changed: Steam rewrites a linked Workshop item's folder in place (its play path unchanged). An empty one made whole
#         lists as whole and every open page hears `library-item-changed {downloadIncomplete: false, filesVersion}` without a
#         read of the library, and a preset of it its reason gone; a whole one's preview.gif rewritten → a new `filesVersion`
#         alone, and so does one whose files/ can't be listed. /still answers a URL carrying `fv` as it answers one
#         without, the new picture. An item that comes, is read by a page and has its preview rewritten while a look is
#         under way (held after it listed the folders) is told as well.
#         Web/ItemFilesWatch.cs, LibraryService.FilesVersionOf.
#  trash fails: POST /library/trash of two items where one's saved entry in the trash can't be written (its name is 250
#         bytes, so `<key>.meta.json` is over the file-name limit): the other is trashed, the failed one stays in /library and
#         its index entry with its fields and files, nothing of it in the batch, the answer names it in `failed`; Undo
#         restores the first alone. So does one whose folder can't be moved (a mount point: root's renames pass a read-only
#         folder's mode): its index entry unwritten (a readable one, one kept as it is, none at all), its volume set meanwhile
#         untouched by the Undo, on the playlist still; a local/ link that can't move; a folder already gone is no failure. The trash's and the Undo's answers carry the Undo stack (`undo`: depth, version). LibraryService.Trash, AppOps.Trash.
#  bars told: a trash, a Delete from source and an Undo send `playlist-changed` {screen, client} for each playlist bar they
#         changed (All's, a screen's own), `client` the page that asked (null for none), and nothing when no bar changed; a
#         save from a page that still lists the deleted item keeps its edit, not the item. AppOps.SayBar, WithoutTrashed.
#  undo fails: an Undo that can't put an item back (its library folder read-only, its saved entry torn, the index file not
#         written) deletes nothing of it: files and saved entry stay in the batch, `failed` names it, it is in neither
#         `paths`, the playlist nor a screen's own bar, what could come back is back where it was, and the step stays for
#         another Undo, which works once the cause is gone (two items noted at one place on the bar included). A step that keeps failing lets the older ones be undone. The same
#         when another item (a copy, a linked folder, a dead link) took its name meanwhile: that one's files, link, entry and
#         source stay as they are, `nameTaken` says so, and once it is deleted the next Undo brings the old one back.
#         A linked item whose folder is away (deleted before or after that) keeps its link, in the trash and through Undo. LibraryService.RestoreBatch, AppOps.Undo.
#  sub-folder: a Workshop video or scene whose project.json names a file in a sub-folder, a local/ link (Steam's folder on the
#         library's file system and on another) and a folder of the library's own: a delete takes the link alone or the whole
#         folder, Undo brings it back playing, a delete without Undo leaves Steam's folder untouched; one added from the
#         Wallpaper Engine folder links or copies its whole folder. LibraryStore.ItemDir, DownloadHelper.VideoFolder.
#         Undo of an item the library got again puts the old details onto it only when every file of the trashed folder is in
#         the new one too, else it is still to undo, the log says why; the trashed folder stays either way. LibraryService.NotIn
#  the bar: a save, a Play or a playlist loaded that names a wallpaper deleted before it leaves it off the bar (All's, a
#         screen's own), also when both run at once, keeps the rest as sent, and tells the page that sent it too
#         (playlist-changed naming no client); Undo puts it where the bar had it, or where a list saved since did; deleted
#         again by a page that still shows it, it makes no second Undo step; a new
#         wallpaper under its name goes on; POST /library/delete takes one off and tells every page. AppOps.SaveSent, KeepPlaces
#         After a restart a saved playlist loads without one deleted before it, with one whose drive is away. LibraryStore.Removed
#  clear library: POST /library/clear takes its wallpapers off All's bar and a screen's own, tells every page, and no later
#         save puts them back; one from outside the library, Steam's files and an older delete's Undo stay. AppOps.ClearLibrary
#         After a restart a saved playlist loads without what was cleared, with what is on a drive that is away; an item that
#         couldn't be deleted keeps its index entry. LibraryStore.ClearIndex
# Runs in its own network namespace (`unshare -rnm` + `scripts/test-netns.sh`), a temp HOME + XDG dirs and a private backend whose player is an
# `exit 1` stub (nothing plays).
# Never touches ~/.config/liascape or the real library; everything it started is stopped on exit.
#
# Usage: scripts/test-item-actions.sh [--no-build]   LIASCAPE_BACKEND_DLL=<dll>: another backend build (a RED run).
#   LIASCAPE_KEEP_TMP=1 keeps the temp folder; a failed run keeps only its logs / screenshots and prints where (last line).
# Needs: dotnet (or DOTNET=…), unshare + ip (iproute2), ffmpeg, curl, jq, python3, mkfifo; cc for § incomplete's Steam-client part.
# Last line `RESULT pass=N fail=M`, exit 0 = pass.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"   # lp_tmp_done: the temp folder goes on exit; LIASCAPE_KEEP_TMP=1 keeps it
if [ -z "${LIASCAPE_ACTIONS_T:-}" ]; then
  . "$ROOT/scripts/test-lock.sh" # one heavy test run at a time on this machine
  BUILD=1; [ "${1:-}" = "--no-build" ] && BUILD=0
  DOTNET=${DOTNET:-$(command -v dotnet || true)}
  [ -n "$DOTNET" ] || { echo "dotnet not found — set DOTNET=/path/to/dotnet"; exit 2; }
  for t in unshare ip ffmpeg curl jq python3 timeout mkfifo; do command -v $t >/dev/null || { echo "missing: $t"; exit 2; }; done
  DLL=${LIASCAPE_BACKEND_DLL:-$ROOT/src/backend/bin/Debug/net10.0/liascape-backend.dll}
  if [ $BUILD = 1 ] && [ -z "${LIASCAPE_BACKEND_DLL:-}" ]; then
    "$DOTNET" build "$ROOT/src/backend" -nologo -v q 2>&1 | grep -E " error |Build succeeded" | sort -u
    [ ${PIPESTATUS[0]} = 0 ] || { echo "dotnet build failed"; exit 2; }
  fi
  [ -f "$DLL" ] || { echo "not built: $DLL (drop --no-build)"; exit 2; }
  T=$(lp_tmp_make liascape-actions)
  mkdir -p "$T/backend"; cp -a "$(dirname "$DLL")/." "$T/backend/" || { echo "ABORT: can't copy the backend build"; exit 2; }
  cleanup() { rc=$?; trap - EXIT INT TERM HUP; lp_tmp_done "$T" liascape-actions- "$rc"; }
  trap cleanup EXIT
  trap 'exit 130' INT TERM HUP
  export DOTNET LIASCAPE_ACTIONS_T=$T
  timeout -k 10 300 unshare -rnm bash "$ROOT/scripts/test-netns.sh" "$T" bash "${BASH_SOURCE[0]}"
  exit $?
fi

T=$LIASCAPE_ACTIONS_T
DLL=$T/backend/liascape-backend.dll
BP=""; WP=""
stopbe() { [ -n "$WP" ] && kill "$WP" 2>/dev/null; [ -n "$BP" ] && { kill "$BP" 2>/dev/null; for _ in $(seq 1 30); do kill -0 "$BP" 2>/dev/null || break; sleep 0.1; done; kill -9 "$BP" 2>/dev/null; }; BP=""; WP=""; }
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
# the backend's xdg-open: records each call's argv, opens nothing
mkdir -p "$T/bin"; OPENED=$T/xdg-open.log; : > "$OPENED"
printf '#!/bin/sh\n{ printf "argc=%%s\\n" "$#"; for a; do printf "arg=%%s\\n" "$a"; done; } >> %s\n' "'$OPENED'" > "$T/bin/xdg-open"
chmod +x "$T/bin/xdg-open"
export PATH=$T/bin:$PATH
PASS=0; FAIL=0
ok() { echo "PASS  $1"; PASS=$((PASS + 1)); }
bad() { echo "FAIL  $1"; FAIL=$((FAIL + 1)); }
check() { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1 — got $2, want $3"; fi; }

LIB=$XDG_DATA_HOME/liascape/library
WE=$T/we/431960
OUT=$T/outside
mkdir -p "$LIB/imported" "$LIB/workshop" "$LIB/local" "$WE" "$OUT"
vid() { ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=blue:s=64x36" -frames:v 2 -c:v libx264 -pix_fmt yuv420p "$1"; }
# a crashed scene with other fields of its own (they must survive the clear)
SC=$LIB/workshop/900000009
mkdir -p "$SC"; printf '{"type":"scene","file":"scene.json","title":"sc"}' > "$SC/project.json"; head -c 16 /dev/zero > "$SC/scene.pkg"
# two more marks for Housekeeping's clear-all: a second scene and a video
SC2=$LIB/workshop/900000010
mkdir -p "$SC2"; printf '{"type":"scene","file":"scene.json","title":"sc2"}' > "$SC2/project.json"; head -c 16 /dev/zero > "$SC2/scene.pkg"
printf '{"900000009":{"title":"sc","isScene":true,"workshopId":"900000009","crashed":true,"whitelist":false,"volume":40},"900000010":{"title":"sc2","isScene":true,"workshopId":"900000010","crashed":true,"speed":1.5}}' > "$LIB/workshop/index.json"
# media to open
mkdir -p "$LIB/imported/v1" "$LIB/imported/g1" "$LIB/imported/p1" "$LIB/imported/bad"
vid "$LIB/imported/v1/v1.mp4"
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=red:s=32x32:rate=4:duration=1" "$LIB/imported/g1/g1.gif"
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=green:s=32x18" -frames:v 1 "$LIB/imported/p1/p1.png"
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=green:s=32x18" -frames:v 1 "$LIB/imported/p1/p1.jpg"
printf '{"v1":{"title":"v1","crashed":true},"g1":{"title":"g1"},"p1":{"title":"p1"}}' > "$LIB/imported/index.json"
mkdir -p "$WE/920000001"; vid "$WE/920000001/v.mp4"; ln -s "$WE/920000001" "$LIB/local/920000001"
# § incomplete: what an interrupted Steam download leaves — a scene's files all 0 bytes, a video's file 0 bytes (both Steam's
# folders, linked), the library's own copy of an empty scene; Steam's client is the fake one, failing to start until the
# Steam-client part (fail-init)
for id in 940000001 940000002 940000005 940000006 940000008; do mkdir -p "$WE/$id"; ln -s "$WE/$id" "$LIB/local/$id"; done
# § files changed: an empty scene Steam will make whole in place, and a whole one whose preview it will rewrite
: > "$WE/940000005/project.json"; : > "$WE/940000005/scene.pkg"; : > "$WE/940000005/preview.gif"
printf '{"type":"scene","file":"scene.json","title":"whole scene"}' > "$WE/940000006/project.json"; head -c 16 /dev/zero > "$WE/940000006/scene.pkg"
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=red:s=32x32:rate=4:duration=1" "$WE/940000006/preview.gif"
# …and a whole one whose files/ can't be listed (a link to host init's fds, unreadable even to the namespace's root)
printf '{"type":"scene","file":"scene.json","title":"unlisted files scene"}' > "$WE/940000008/project.json"; head -c 16 /dev/zero > "$WE/940000008/scene.pkg"
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=red:s=32x32:rate=4:duration=1" "$WE/940000008/preview.gif"
ln -s /proc/1/fd "$WE/940000008/files"
mkdir -p "$LIB/workshop/940000007"   # a preset of the scene Steam will make whole
printf '{"dependency":"940000005","preset":{"rate":100},"preview":"preview.jpg","tags":["Unspecified"],"title":"preset of refetched","visibility":"public"}' > "$LIB/workshop/940000007/project.json"
: > "$WE/940000001/project.json"; : > "$WE/940000001/scene.pkg"; : > "$WE/940000001/preview.gif"
printf '{"type":"video","file":"v.mp4","title":"ev"}' > "$WE/940000002/project.json"; : > "$WE/940000002/v.mp4"
mkdir -p "$LIB/workshop/940000003"; : > "$LIB/workshop/940000003/project.json"; : > "$LIB/workshop/940000003/scene.pkg"
mkdir -p "$LIB/workshop/940000004"   # a preset of the empty scene (Wallpaper Engine's format): whole itself, its base not
printf '{"dependency":"940000001","preset":{"rate":100},"preview":"preview.jpg","tags":["Unspecified"],"title":"preset of empty","visibility":"public"}' > "$LIB/workshop/940000004/project.json"
printf '{"940000001":{"title":"empty scene","isScene":true,"workshopId":"940000001"},"940000002":{"title":"empty video","workshopId":"940000002"},"940000005":{"title":"refetched scene","isScene":true,"workshopId":"940000005"},"940000006":{"title":"whole scene","isScene":true,"workshopId":"940000006"},"940000008":{"title":"unlisted files scene","isScene":true,"workshopId":"940000008"}}' > "$LIB/local/index.json"
jq -c '. + {"940000003":{"title":"empty copy","isScene":true,"workshopId":"940000003"},"940000004":{"title":"preset of empty","workshopId":"940000004"},"940000007":{"title":"preset of refetched","workshopId":"940000007"}}' "$LIB/workshop/index.json" > "$T/wsidx" && mv "$T/wsidx" "$LIB/workshop/index.json"
FAKECC=${CC:-$(command -v cc || command -v gcc || true)}
if [ -n "$FAKECC" ] && "$FAKECC" -shared -fPIC -O1 -o "$T/steamclient.so" "$ROOT/scripts/test-fixtures/fake_steamclient.c"; then
  : > "$WE/fail-init"
  export LIASCAPE_STEAM_CLIENT_LIB=$T/steamclient.so FAKE_UGC_DIR=$WE LIASCAPE_STEAM_APP_LINGER_MS=0
fi
# § trash fails: two items to trash together. The second's folder name is 250 bytes: fine as a folder, but its saved entry in
# the trash, `<key>.meta.json`, would be 260 — over a file name's 255, so that one write fails (ENAMETOOLONG) like a full disk's
TRK=$(printf 'k%.0s' $(seq 1 250))
mkdir -p "$LIB/imported/trok" "$LIB/imported/$TRK"
cp "$LIB/imported/v1/v1.mp4" "$LIB/imported/trok/trok.mp4"; cp "$LIB/imported/v1/v1.mp4" "$LIB/imported/$TRK/$TRK.mp4"
jq -c --arg k "$TRK" '. + {"trok": {"title": "trok", "volume": 31}, ($k): {"title": "trlong", "volume": 32}}' "$LIB/imported/index.json" > "$T/impidx" && mv "$T/impidx" "$LIB/imported/index.json"
vid "$OUT/o.mp4"
ln -s "$OUT/o.mp4" "$LIB/imported/bad/escape.mp4"
printf '[Desktop Entry]\nType=Application\nName=x\nExec=touch %s/pwned\n' "$T" > "$LIB/imported/bad/desk.mp4"
printf '\x00\x00\x00\x18ftypisom\x00\x00\x02\x00isomiso2[Desktop Entry]\nType=Application\nExec=touch %s/pwned\n' "$T" > "$LIB/imported/bad/forged.mp4"
cp "$LIB/imported/g1/g1.gif" "$LIB/imported/bad/gif.mp4"
cp "$LIB/imported/bad/desk.mp4" "$LIB/imported/bad/desk.png"
printf '#!/bin/sh\ntouch %s/pwned\n' "$T" > "$LIB/imported/bad/script.png"; chmod +x "$LIB/imported/bad/script.png"
cp "$LIB/imported/v1/v1.mp4" "$LIB/imported/bad/video.png"
cp "$LIB/imported/v1/v1.mp4" "$LIB/imported/bad/clip.bin"; ln -s clip.bin "$LIB/imported/bad/link.mp4"
cp "$LIB/imported/v1/v1.mp4" "$LIB/imported/bad/video.txt"
mkdir -p "$LIB/imported/bad/dir.mp4"
mkfifo "$LIB/imported/bad/fifo.mp4"
cat > "$XDG_CONFIG_HOME/liascape/settings.json" <<EOF
{"WorkshopFolder":"$WE","AutoAddWeWallpapersToLibrary":false,"AllowScenes":true,"NoAudio":true}
EOF
# § link: the stand-in file server listens on loopback, which only a test lets a link reach; a small cap; Steam's details
# for the Workshop links from a file (a video, a web wallpaper, a scene), never Steam
export LIASCAPE_TEST_LINK_LOOPBACK=1 LIASCAPE_LINK_MAX_BYTES=200000 LIASCAPE_STEAM_CM_FIXTURE=$T/steam-cm.json
cat > "$LIASCAPE_STEAM_CM_FIXTURE" <<'EOF'
{"930000001": {"title": "Link Workshop Video", "tags": ["Video", "Everyone", "1920 x 1080"]},
 "930000002": {"title": "Link Web Wallpaper", "tags": ["Web", "Everyone"]},
 "930000003": {"title": "Link Workshop Scene", "tags": ["Scene", "Everyone"]}}
EOF

LOG=$T/backend.log
startbe() {   # …and again after a stopbe
rm -f "$XDG_CONFIG_HOME/liascape/serve.port"
# the item folders' watcher (Web/FolderWatch.cs): a short debounce and stable time, so § files changed hears a change soon
export LIASCAPE_WATCH_DEBOUNCE_MS=300 LIASCAPE_WATCH_STABLE_MS=600
export LIASCAPE_TEST_ITEMS_PASS_HOLD=$T/passhold # while this file is there a look waits at its end (§ files changed)
# the delete of `slo` takes this long (§ undo fails: a bar saved while a delete runs)
export LIASCAPE_TEST_TRASH_SLOW=slo=4000
# the library's own copy, downloaded again, waits this long before it is put in place (§ incomplete)
export LIASCAPE_TEST_REDOWNLOAD_SWAP=940000003=2000
(cd /tmp && exec "$DOTNET" "$DLL" serve >> "$LOG" 2>&1) & BP=$!
for _ in $(seq 1 300); do [ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] && break; kill -0 $BP 2>/dev/null || break; sleep 0.1; done
[ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] || { bad "backend didn't start"; tail -15 "$LOG"; exit 1; }
PORT=$(cat "$XDG_CONFIG_HOME/liascape/serve.port"); U=http://127.0.0.1:$PORT
TOKEN=$(cat "$XDG_CONFIG_HOME/liascape/serve.token")
for _ in $(seq 1 50); do curl -sf -m 2 -H "X-Liascape-Token: $TOKEN" "$U/health" >/dev/null && break; sleep 0.1; done
}
startbe
api() { curl -s -m 10 -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' "$@"; }
# POST $1 with JSON $2 → "<status> <body>"
postc() { api -o "$T/body" -w '%{http_code}' -X POST "$U$1" -d "$2"; }
item() { api "$U/library" | jq -c --arg t "$1" '[.[] | select(.title == $t)][0]'; }

# the WebSocket's events, one JSON per line (a minimal client: the stdlib has none)
listen() {
rm -f "$T/events.jsonl.ready"
python3 -I - "$PORT" "$TOKEN" "$T/events.jsonl" <<'PY' & WP=$!
import socket, sys, base64, os, json
port, token, out = int(sys.argv[1]), sys.argv[2], sys.argv[3]
s = socket.create_connection(("127.0.0.1", port))
key = base64.b64encode(os.urandom(16)).decode()
s.sendall((f"GET /events?token={token} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
           f"Sec-WebSocket-Key: {key}\r\nSec-WebSocket-Version: 13\r\n\r\n").encode())
buf = b""
while b"\r\n\r\n" not in buf: buf += s.recv(4096)
head, buf = buf.split(b"\r\n\r\n", 1)
if b" 101 " not in head.split(b"\r\n")[0]: sys.exit("no websocket: " + head.decode(errors="replace"))
open(out + ".ready", "w").close()
def need(n):
    global buf
    while len(buf) < n:
        c = s.recv(65536)
        if not c: sys.exit(0)
        buf += c
while True:
    need(2); op, ln = buf[0] & 0x0F, buf[1] & 0x7F; i = 2
    if ln == 126: need(4); ln = int.from_bytes(buf[2:4], "big"); i = 4
    elif ln == 127: need(10); ln = int.from_bytes(buf[2:10], "big"); i = 10
    need(i + ln); data, buf = buf[i:i + ln], buf[i + ln:]
    if op == 1:
        with open(out, "a") as f: f.write(data.decode() + "\n")
PY
for _ in $(seq 1 50); do [ -e "$T/events.jsonl.ready" ] && break; sleep 0.1; done
[ -e "$T/events.jsonl.ready" ] || bad "the WebSocket didn't open"
}
listen

echo "== crash: clear a scene's crash mark"
SCP=$(item sc | jq -r .videoPath)
check "the scene shows as crashed" "$(item sc | jq -c .hasCrashed)" true
check "POST /library/clear-crash → cleared" "$(postc /library/clear-crash "$(jq -nc --arg p "$SCP" '{path: $p}')") $(cat "$T/body")" '200 {"cleared":true}'
check "…the mark gone from its index entry, its other fields kept" \
  "$(jq -c '.["900000009"] | [(.crashed // false), .whitelist, .volume, .title, .isScene]' "$LIB/workshop/index.json")" '[false,false,40,"sc",true]'
check "…/library says it isn't crashed" "$(item sc | jq -c .hasCrashed)" false
got=""; for _ in $(seq 1 30); do got=$(jq -c --arg p "$SCP" 'select(.type == "library-item-changed" and .payload.path == $p) | .payload' "$T/events.jsonl" 2>/dev/null | head -1); [ -n "$got" ] && break; sleep 0.1; done
check "…every page told: library-item-changed {path, hasCrashed:false}" "$got" "$(jq -nc --arg p "$SCP" '{path: $p, hasCrashed: false}')"
# the startup's background passes (Steam facts, frame sizes) write the index too: wait until it's quiet
m0=""; for _ in $(seq 1 40); do m=$(stat -c %Y.%s "$LIB/workshop/index.json"); [ "$m" = "$m0" ] && break; m0=$m; sleep 0.5; done; sleep 1.1
check "a second clear changes nothing" "$(postc /library/clear-crash "$(jq -nc --arg p "$SCP" '{path: $p}')") $(cat "$T/body")" '200 {"cleared":false}'
check "…and leaves index.json unwritten" "$(stat -c %Y.%s "$LIB/workshop/index.json")" "$m0"
check "a path outside the library → nothing cleared" "$(postc /library/clear-crash "$(jq -nc --arg p "$OUT/o.mp4" '{path: $p}')") $(cat "$T/body")" '200 {"cleared":false}'
check "…no index made for it" "$(ls "$OUT")" "o.mp4"
n=$(grep -c library-item-changed "$T/events.jsonl" 2>/dev/null); sleep 0.3
check "…and no event for either" "$(grep -c library-item-changed "$T/events.jsonl" 2>/dev/null)" "$n"

echo "== crash: Housekeeping's clear-all"
SC2P=$(item sc2 | jq -r .videoPath); V1P=$(item v1 | jq -r .videoPath)
check "sc2 and v1 show as crashed, sc not" "$(api "$U/library" | jq -c '[.[] | select(.hasCrashed) | .title] | sort')" '["sc2","v1"]'
check "POST /library/clear-crash-all → cleared 2" "$(postc /library/clear-crash-all '{}') $(cat "$T/body")" '200 {"cleared":2}'
check "…no item crashed in /library" "$(api "$U/library" | jq -c '[.[] | select(.hasCrashed)] | length')" 0
check "…both marks gone from their index entries, other fields kept" \
  "$(jq -c '.["900000010"] | [(.crashed // false), .speed, .title]' "$LIB/workshop/index.json") $(jq -c '.v1 | [(.crashed // false), .title]' "$LIB/imported/index.json")" '[false,1.5,"sc2"] [false,"v1"]'
for p in "$SC2P" "$V1P"; do
  got=""; for _ in $(seq 1 30); do got=$(jq -c --arg p "$p" 'select(.type == "library-item-changed" and .payload.path == $p) | .payload' "$T/events.jsonl" 2>/dev/null | head -1); [ -n "$got" ] && break; sleep 0.1; done
  check "…every page told for $(basename "$p"): library-item-changed {path, hasCrashed:false}" "$got" "$(jq -nc --arg p "$p" '{path: $p, hasCrashed: false}')"
done
n=$(grep -c library-item-changed "$T/events.jsonl" 2>/dev/null)
check "a second clear-all clears nothing" "$(postc /library/clear-crash-all '{}') $(cat "$T/body")" '200 {"cleared":0}'
sleep 0.3
check "…and sends no event" "$(grep -c library-item-changed "$T/events.jsonl" 2>/dev/null)" "$n"

echo "== open: a library video / GIF / picture in the user's own app"
opened() { cat "$OPENED"; }
open_ok() {   # $1 label, $2 path asked, $3 the argv expected (the resolved file)
  : > "$OPENED"
  local st; st=$(postc /open/media "$(jq -nc --arg p "$2" '{path: $p}')")
  check "$1 → 200" "$st" 200
  for _ in $(seq 1 50); do [ -s "$OPENED" ] && break; sleep 0.1; done
  check "…xdg-open got exactly the resolved file" "$(opened | tr '\n' '|')" "argc=1|arg=$3|"
}
open_no() {   # $1 label, $2 path
  : > "$OPENED"
  local st; st=$(timeout 8 curl -s -m 6 -o /dev/null -w '%{http_code}' -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' \
    -X POST "$U/open/media" -d "$(jq -nc --arg p "$2" '{path: $p}')")
  sleep 0.3
  check "$1 → 403, nothing opened" "$st $(opened | wc -l)" "403 0"
}
open_ok "a library video" "$LIB/imported/v1/v1.mp4" "$(realpath "$LIB/imported/v1/v1.mp4")"
open_ok "a library GIF" "$LIB/imported/g1/g1.gif" "$(realpath "$LIB/imported/g1/g1.gif")"
open_ok "a library PNG" "$LIB/imported/p1/p1.png" "$(realpath "$LIB/imported/p1/p1.png")"
open_ok "a library JPEG" "$LIB/imported/p1/p1.jpg" "$(realpath "$LIB/imported/p1/p1.jpg")"
open_ok "a Workshop item's video through its local/ link" "$LIB/local/920000001/v.mp4" "$(realpath "$WE/920000001/v.mp4")"
open_no "a video outside the library" "$OUT/o.mp4"
open_no "a library symlink escaping it" "$LIB/imported/bad/escape.mp4"
open_no "a .. path" "$LIB/imported/bad/../v1/v1.mp4"
open_no "a .desktop renamed .mp4" "$LIB/imported/bad/desk.mp4"
open_no "a .desktop behind a forged MP4 box" "$LIB/imported/bad/forged.mp4"
open_no "a GIF named .mp4" "$LIB/imported/bad/gif.mp4"
open_no "a .desktop renamed .png" "$LIB/imported/bad/desk.png"
open_no "a script renamed .png" "$LIB/imported/bad/script.png"
open_no "a video named .png" "$LIB/imported/bad/video.png"
open_no "a link named .mp4 to a .bin" "$LIB/imported/bad/link.mp4"
open_no "a non-media extension (a real video named .txt)" "$LIB/imported/bad/video.txt"
open_no "a directory named .mp4" "$LIB/imported/bad/dir.mp4"
open_no "a FIFO named .mp4 (answered, not hung)" "$LIB/imported/bad/fifo.mp4"
open_no "a relative path" "imported/v1/v1.mp4"
check "nothing ran the planted .desktop" "$([ -e "$T/pwned" ] && echo ran || echo no)" no

echo "== import: a gif and videos keep their own format"
SRC=$T/src; mkdir -p "$SRC"
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=red:s=64x36:rate=4:duration=1" "$SRC/ig.gif"
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=blue:s=64x36" -frames:v 2 -c:v libvpx-vp9 "$SRC/iw.webm"
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=blue:s=64x36" -frames:v 2 -c:v libx264 -pix_fmt yuv420p -f matroska "$SRC/im.MKV"
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=blue:s=64x36:rate=4:duration=1" -c:v libx264 -pix_fmt yuv420p -f mpegts "$SRC/it.ts"
# $1 the source, $2 the title, $3 the extension it must be stored under
imp() {
  local want=$LIB/imported/$2/$2.$3 got
  got=$(postc /library/import "$(jq -nc --arg p "$1" --arg t "$2" '{path: $p, title: $t}')"; echo " $(jq -r .videoPath "$T/body")")
  check "import $(basename "$1") → stored as $2.$3" "$got" "200 $want"
  check "…the source's own bytes" "$(cmp -s "$1" "$want" && echo same || echo differ)" same
  check "…its thumbnail extracted" "$(item "$2" | jq -r .thumbnailPath)" "$LIB/imported/$2/$2.jpg"
}
imp "$SRC/ig.gif" ig gif
imp "$SRC/iw.webm" iw webm
imp "$SRC/im.MKV" im mkv
# a container the library doesn't name (LibraryService.ImportedMediaExts): .mp4, which the player plays whatever is inside
imp "$SRC/it.ts" it mp4
# a picture: its own bytes and extension under a still's name (LibraryService.StillName), never re-encoded, apart from the
# <key>.jpg thumbnail beside it
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=yellow:s=64x36" -frames:v 1 "$SRC/ip.png"
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=yellow:s=64x36" -frames:v 1 "$SRC/ij.jpg"
imp "$SRC/ip.png" ip still.png
imp "$SRC/ij.jpg" ij still.jpg
# another file under a title already taken is its own item beside it; a source that doesn't exist imports nothing
cp "$SRC/iw.webm" "$SRC/other.webm"
check "another file titled iw → its own item, iw (1)" "$(postc /library/import "$(jq -nc --arg p "$SRC/other.webm" '{path: $p, title: "iw"}')") $(jq -r .videoPath "$T/body")" \
  "200 $LIB/imported/iw (1)/iw (1).webm"
cp "$SRC/ip.png" "$SRC/slash.png"
check "a title with a slash → the slash left out of its name" "$(postc /library/import "$(jq -nc --arg p "$SRC/slash.png" '{path: $p, title: "a/b"}')") $(jq -r .videoPath "$T/body")" \
  "200 $LIB/imported/ab/ab.still.png"
check "a source that doesn't exist → 400, nothing imported" "$(postc /library/import "$(jq -nc --arg p "$SRC/nope.mp4" '{path: $p, title: "nope"}')") $([ -e "$LIB/imported/nope" ] && echo made || echo none)" \
  "400 none"
# what the UI tells a gif from a video by (components/mediaAssets.ts): the gif is its own animated preview, a video has none
check "the gif lists as its own animated preview (a card plays it as a gif)" "$(item ig | jq -c '[.videoPath == .animatedThumbnailPath, .isScene]')" '[true,false]'
check "the webm and mkv list as videos, with no gif" "$(item iw | jq -c '[.videoPath, .animatedThumbnailPath]') $(item im | jq -c '[.videoPath, .animatedThumbnailPath]')" \
  "[\"$LIB/imported/iw/iw.webm\",null] [\"$LIB/imported/im/im.mkv\",null]"
ctype() { api -o /dev/null -w '%{content_type}' "$U/media?path=$(jq -rn --arg p "$1" '$p|@uri')"; }
check "/media serves each as its own type" "$(ctype "$LIB/imported/ig/ig.gif") $(ctype "$LIB/imported/iw/iw.webm") $(ctype "$LIB/imported/im/im.mkv")" \
  "image/gif video/webm video/x-matroska"
open_ok "the imported gif in the user's own app (a GIF named .mp4 is refused)" "$LIB/imported/ig/ig.gif" "$(realpath "$LIB/imported/ig/ig.gif")"
open_ok "the imported mkv in the user's own app" "$LIB/imported/im/im.mkv" "$(realpath "$LIB/imported/im/im.mkv")"
# importing the same file again reuses its folder and name
check "importing the gif again → the same item" "$(postc /library/import "$(jq -nc --arg p "$SRC/ig.gif" '{path: $p, title: "ig"}')") $(jq -r .videoPath "$T/body") $(ls "$LIB/imported" | grep -c '^ig')" \
  "200 $LIB/imported/ig/ig.gif 1"
check "delete takes the gif item away" "$(postc /library/delete "$(item ig)") $(item ig) $([ -e "$LIB/imported/ig" ] && echo left || echo gone)" "200 null gone"
# a URL download from an unknown site lands in imported/ too, its <key>.gif the PREVIEW of the video beside it
# (Helpers/DownloadHelper.cs): the video stays the media, and a video link that broke never turns into its preview
mkdir -p "$LIB/imported/dl1" "$LIB/imported/dl2"
vid "$LIB/imported/dl1/dl1.webm"; cp "$SRC/ig.gif" "$LIB/imported/dl1/dl1.gif"
ln -s "$T/gone.mp4" "$LIB/imported/dl2/dl2.mp4"; cp "$SRC/ig.gif" "$LIB/imported/dl2/dl2.gif"
jq -c '. + {"dl1": {"title": "dl1"}, "dl2": {"title": "dl2"}}' "$LIB/imported/index.json" > "$T/idx" && mv "$T/idx" "$LIB/imported/index.json"
check "a download's video stays its media, its gif the preview" "$(item dl1 | jq -c '[.videoPath, .animatedThumbnailPath]')" \
  "[\"$LIB/imported/dl1/dl1.webm\",\"$LIB/imported/dl1/dl1.gif\"]"
check "a download whose video link broke still names that link, never its preview gif" "$(item dl2 | jq -c '[.videoPath, .animatedThumbnailPath]')" \
  "[\"$LIB/imported/dl2/dl2.mp4\",\"$LIB/imported/dl2/dl2.gif\"]"

echo "== link: an import from a pasted link (Web/LinkImportOps.cs)"
# a stand-in file server on loopback: files by name, one without a name (its Content-Disposition names it), a page, a page
# served as video/mp4, redirects (on to itself, to cloud metadata, the LAN, file:, round in a loop), files over the cap
# (one saying so, one sending no length), a 404. Every request logged with its User-Agent.
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=yellow:s=64x36" -frames:v 1 "$SRC/lj.jpg"
: > "$T/files.log"
python3 -I - "$T/files.port" "$T/files.log" "$LIB/imported/v1/v1.mp4" "$SRC/lj.jpg" <<'PY' & FP=$!
import http.server, sys
port_file, log, video, jpg = sys.argv[1:5]
V = open(video, "rb").read(); J = open(jpg, "rb").read()
class H(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"
    def log_message(self, *a): pass
    def send(self, code, body=b"", ctype=None, extra=()):
        self.send_response(code)
        if ctype: self.send_header("Content-Type", ctype)
        for k, v in extra: self.send_header(k, v)
        self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body)
    def do_GET(self):
        p = self.path.split("?")[0]
        with open(log, "a") as f: f.write(f"{p} {self.headers.get('User-Agent', '')[:20]}\n")
        go = lambda to: self.send(302, extra=[("Location", to)])
        if p in ("/files/neon.mp4", "/files/redir-target.mp4", "/files/again.mp4", "/files/creds-target.mp4"): self.send(200, V, "video/mp4")
        elif p == "/files/still.jpg": self.send(200, J, "image/jpeg")
        elif p == "/v/abc": self.send(200, V, "video/mp4", [("Content-Disposition", 'attachment; filename="Sunset Loop.mp4"')])
        elif p == "/v/octet": self.send(200, V, "application/octet-stream", [("Content-Disposition", 'attachment; filename="Octet Loop.mp4"')])
        elif p == "/files/broken.jpg": self.send(200, b"\xff\xd8\xff\xe0" + b"not a picture " * 8, "image/jpeg")
        elif p in ("/page", "/v/page"): self.send(200, b"<!doctype html><title>a page</title>", "text/html; charset=utf-8")
        elif p == "/files/fake.mp4": self.send(200, b"<!doctype html><title>log in</title>" + b" " * 64, "video/mp4")
        elif p == "/r/ok": go("/files/redir-target.mp4")
        elif p == "/r/meta.mp4": go("http://169.254.169.254/latest/meta-data/x.mp4")
        elif p == "/r/lan.mp4": go("http://192.168.1.1/a.mp4")
        elif p == "/r/file.mp4": go("file:///etc/passwd")
        elif p == "/r/loop.mp4": go("/r/loop.mp4")
        elif p == "/r/creds.mp4": go(f"http://user:secret@127.0.0.1:{self.server.server_address[1]}/files/creds-target.mp4")
        elif p == "/files/big.mp4": self.send(200, b"\0" * 300000, "video/mp4")
        elif p == "/files/endless.mp4":
            self.send_response(200); self.send_header("Content-Type", "video/mp4"); self.send_header("Transfer-Encoding", "chunked"); self.end_headers()
            try:
                for _ in range(40):
                    chunk = b"\0" * 10000
                    self.wfile.write(b"%x\r\n" % len(chunk) + chunk + b"\r\n")
                self.wfile.write(b"0\r\n\r\n")
            except (BrokenPipeError, ConnectionResetError): pass
        else: self.send(404, b"no", "text/plain")
s = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
open(port_file, "w").write(str(s.server_address[1]))
s.serve_forever()
PY
for _ in $(seq 1 50); do [ -s "$T/files.port" ] && break; sleep 0.1; done
S=http://127.0.0.1:$(cat "$T/files.port")
link() { postc "$1" "$(jq -nc --arg u "$2" '{url: $u}')"; }
resolve() { echo "$(link /library/link "$1") $(jq -c "${2:-.}" "$T/body")"; }
importl() { echo "$(link /library/import-link "$1") $(jq -c "${2:-.}" "$T/body")"; }
trash_left() { find "$LIB/.trash" -mindepth 1 -maxdepth 1 -name 'link-*' 2>/dev/null | wc -l; }

check "a file's link resolves to it, by its name" "$(resolve "$S/files/neon.mp4?token=SECRET-IN-QUERY")" \
  "200 $(jq -nc --arg u "$S/files/neon.mp4?token=SECRET-IN-QUERY" '{kind: "direct", id: $u, title: "neon", source: "127.0.0.1", media: "video", inLibrary: false}')"
check "…nothing fetched to say so (the name told)" "$(grep -c neon "$T/files.log" 2>/dev/null || true)" 0
: > "$T/events.jsonl"
check "importing it → imported/neon/neon.mp4" "$(importl "$S/files/neon.mp4?token=SECRET-IN-QUERY" .videoPath)" "200 \"$LIB/imported/neon/neon.mp4\""
check "…its bytes the server's" "$(cmp -s "$LIB/imported/v1/v1.mp4" "$LIB/imported/neon/neon.mp4" && echo same || echo differ)" same
check "…fetched once, with the Firefox User-Agent" "$(grep neon "$T/files.log")" "/files/neon.mp4 Mozilla/5.0 (X11; Li"
check "…the item names the link as its source and page, with a thumbnail" "$(item neon | jq -c '[.sourceId, .pageUrl, (.thumbnailPath != null)]')" \
  "$(jq -nc --arg u "$S/files/neon.mp4?token=SECRET-IN-QUERY" '[$u, $u, true]')"
got=""; for _ in $(seq 1 30); do got=$(jq -c --arg u "$S/files/neon.mp4?token=SECRET-IN-QUERY" 'select(.type == "download-progress" and .payload.id == $u and .payload.done) | .payload.value' "$T/events.jsonl" 2>/dev/null | head -1); [ -n "$got" ] && break; sleep 0.1; done
check "…its progress told like a Browse card's: download-progress {id: the link, done}" "$got" 1
check "…the top bar's progress line had it: library-ops \"link\" started and ended" "$(grep -c 'library-ops: link \(started\|ended\)' "$LOG")" 2
check "…the library's trash keeps nothing of it" "$(trash_left)" 0
check "the same link again → already in the library, nothing fetched" "$(importl "$S/files/neon.mp4?token=SECRET-IN-QUERY") $(grep -c neon "$T/files.log")" \
  '200 {"already":true,"title":"neon"} 1'
check "…and its resolve says so" "$(resolve "$S/files/neon.mp4?token=SECRET-IN-QUERY" .inLibrary)" "200 true"
check "a picture's link → stored as it came, the server's own bytes" "$(importl "$S/files/still.jpg" .videoPath) $(cmp -s "$SRC/lj.jpg" "$LIB/imported/still/still.still.jpg" && echo same || echo differ)" \
  "200 \"$LIB/imported/still/still.still.jpg\" same"
check "a redirect on the same server is followed" "$(importl "$S/r/ok" .videoPath)" "200 \"$LIB/imported/ok/ok.mp4\""
check "an unknown site's address: its answer looked at, named by its Content-Disposition" "$(resolve "$S/v/abc" '[.kind, .title, .media]')" '200 ["direct","Sunset Loop","video"]'
check "…and imported as that file" "$(importl "$S/v/abc" .videoPath)" "200 \"$LIB/imported/Sunset Loop/Sunset Loop.mp4\""
check "a generic binary answer at a nameless address: its Content-Disposition's file name gives its kind" "$(importl "$S/v/octet" .videoPath)" \
  "200 \"$LIB/imported/Octet Loop/Octet Loop.mp4\""
check "a picture whose bytes can't be read → refused, no item folder left" \
  "$(importl "$S/files/broken.jpg" .error) $([ -e "$LIB/imported/broken" ] && echo left || echo none) $(trash_left)" \
  "400 \"The link's picture couldn't be read.\" none 0"
unsupported='"That site isn'"'"'t supported. Import takes a Steam Workshop item, a MoeWalls, DesktopHut, MotionBgs or Wallhaven page, or a link straight to a video or picture."'
check "an unknown site's page → it isn't supported, in plain words (resolve)" "$(resolve "$S/page" .error)" "400 $unsupported"
check "…and import, landing nothing" "$(importl "$S/v/page" .error) $(trash_left)" "400 $unsupported 0"
n0=$(ls "$LIB/imported" | wc -l)
check "a page served as video/mp4 → refused by its first bytes, nothing kept" "$(importl "$S/files/fake.mp4" .error) $(ls "$LIB/imported" | wc -l) $(trash_left)" \
  "400 \"The link's file isn't a video.\" $n0 0"
private_msg() { echo "\"The link leads to $1, which is this computer or your own network: only public addresses are fetched.\""; }
check "a redirect to cloud metadata (169.254.169.254) → refused" "$(importl "$S/r/meta.mp4" .error)" "400 $(private_msg 169.254.169.254)"
check "a redirect into the LAN (192.168.1.1) → refused" "$(importl "$S/r/lan.mp4" .error)" "400 $(private_msg 192.168.1.1)"
check "a link straight into the LAN (10.0.0.5) → refused" "$(importl "http://10.0.0.5/a.mp4" .error)" "400 $(private_msg 10.0.0.5)"
check "a redirect to file: → refused" "$(importl "$S/r/file.mp4" .error)" '400 "The link leads on to a file: address, which isn'"'"'t fetched."'
check "a redirect loop → refused" "$(importl "$S/r/loop.mp4" .error)" '400 "The link redirects too many times."'
check "a redirect to an address with a user name and password in it → refused, never fetched" "$(importl "$S/r/creds.mp4" .error) $(grep -c creds-target "$T/files.log" || true)" \
  '400 "A link with a user name or password in it isn'"'"'t imported." 0'
check "a file: link itself → only web links" "$(importl "file:///etc/passwd" .error)" '400 "Only web links (http or https) can be imported."'
toobig="\"It's bigger than 200000 bytes, the most an import from a link fetches.\""
check "a file over the cap by its Content-Length → refused before its body" "$(importl "$S/files/big.mp4" .error) $(trash_left)" "400 $toobig 0"
check "a file over the cap with no length → cut off at the cap, nothing kept" "$(importl "$S/files/endless.mp4" .error) $(ls "$LIB/imported" | wc -l) $(trash_left)" \
  "400 $toobig $n0 0"
check "a link the server doesn't have → its answer" "$(importl "$S/files/gone.mp4" .error)" '400 "The server answered 404 (Not Found)."'
check "the link's query (a token in it) never reaches the log" "$(grep -c SECRET-IN-QUERY "$LOG" || true)" 0
# a Workshop item's link goes through /download's path, by the download mode's fallback order: the default "Use the Steam
# app" with no Steam client and no sign-in here → the item's page in the Steam app (the stub xdg-open records it), the
# dialog's progress line its note; nothing is refused up front. Stop in the Steam to-do ends the import as skipped
: > "$OPENED"
WSPAGE="https://steamcommunity.com/sharedfiles/filedetails/?id=930000001"
check "a Workshop link resolves to the item (Steam's details), nothing refused up front" \
  "$(resolve "https://steamcommunity.com/workshop/filedetails/?id=930000001" '[.kind, .id, .title, .media, has("blocked")]')" \
  "200 [\"workshop\",\"$WSPAGE\",\"Link Workshop Video\",\"video\",false]"
( api -o "$T/wsbody" -w '%{http_code}' -X POST "$U/library/import-link" -d "$(jq -nc --arg u "$WSPAGE" '{url: $u}')" > "$T/wscode" ) & IP=$!
for _ in $(seq 1 50); do grep -q "arg=steam://url/CommunityFilePage/930000001" "$OPENED" && break; sleep 0.1; done
check "…its import opens the item's page in the Steam app (the order's last step)" "$(cat "$OPENED" | tr '\n' '|')" "argc=1|arg=steam://url/CommunityFilePage/930000001|"
got=""; for _ in $(seq 1 30); do got=$(jq -r --arg u "$WSPAGE" 'select(.type == "download-progress" and .payload.id == $u and .payload.status != null) | .payload.status' "$T/events.jsonl" 2>/dev/null | grep -c "^Opened in Steam: subscribe there and it downloads here$"); [ "$got" -gt 0 ] && break; sleep 0.1; done
check "…the dialog's progress line says \"Opened in Steam: subscribe there and it downloads here\"" "$([ "${got:-0}" -gt 0 ] && echo yes || echo no)" yes
api -o /dev/null -X POST "$U/steam-todo/stop"
wait $IP
check "…Stop in the Steam to-do ends the import as skipped, nothing imported" "$(cat "$T/wscode") $(jq -c .skipped "$T/wsbody") $(item "Link Workshop Video")" "200 true null"
check "a Workshop scene's link → a scene" "$(resolve "https://steamcommunity.com/sharedfiles/filedetails/?id=930000003" .media)" '200 "scene"'
check "a Workshop web wallpaper's link → refused (it can't play)" "$(resolve "https://steamcommunity.com/sharedfiles/filedetails/?id=930000002" .error)" \
  '400 "That Workshop item is a web or application wallpaper, which Liascape doesn'"'"'t play."'
check "a Workshop id Steam has no item for → says so" "$(resolve "https://steamcommunity.com/sharedfiles/filedetails/?id=930000099" .error)" \
  '400 "Steam has no public Workshop item with that id, or Steam couldn'"'"'t be reached."'
# a web source's page goes to that site (no network here: it can't be reached), never anywhere else
check "a MoeWalls page → fetched from MoeWalls (unreachable in this test)" \
  "$(importl "https://moewalls.com/anime/neon-rain-live-wallpaper/" '.error | startswith("MoeWalls couldn'"'"'t be reached")')" "400 true"
check "a MoeWalls page resolves to a video from MoeWalls, named from its address" \
  "$(resolve "https://moewalls.com/anime/neon-rain-live-wallpaper/" '[.kind, .title, .source, .media]')" '200 ["site","Neon Rain","MoeWalls","video"]'
# a Wallhaven page holds a still, named by its id as its Browse card is (WebSource.LinkMedia, LinkTitle)
check "a Wallhaven page resolves to a picture from Wallhaven, named by its id" \
  "$(resolve "https://wallhaven.cc/w/mpk1ky" '[.kind, .title, .source, .media]')" '200 ["site","Wallhaven mpk1ky","Wallhaven","image"]'
check "…and its import asks Wallhaven's API (unreachable in this test)" \
  "$(importl "https://wallhaven.cc/w/mpk1ky" '.error | startswith("Wallhaven couldn'"'"'t be reached")')" "400 true"

echo "== incomplete: Workshop items an interrupted Steam download left empty"
ES=$(item "empty scene" | jq -r .videoPath); EV=$(item "empty video" | jq -r .videoPath); EC=$(item "empty copy" | jq -r .videoPath)
check "/library lists the empty scene, the empty video and the empty copy as download incomplete (whole items not)" \
  "$(api "$U/library" | jq -c '[.[] | select(.title == "empty scene" or .title == "empty video" or .title == "empty copy" or .title == "sc" or .title == "v1") | [.title, (.downloadIncomplete // false)]] | sort')" \
  '[["empty copy",true],["empty scene",true],["empty video",true],["sc",false],["v1",false]]'
check "…the empty scene still lists as a scene" "$(item "empty scene" | jq -c .isScene)" true
WHY="Its download is incomplete: Steam left its files empty. Redownload it from its sidebar."
ls0=$(jq -c '.LastSession // null' "$XDG_CONFIG_HOME/liascape/settings.json")
for p in "$ES" "$EV"; do
  check "/apply of $(basename "$(dirname "$p")")/$(basename "$p") → refused with why" "$(postc /apply "$(jq -nc --arg p "$p" '{path: $p}')" | cut -c1) $(jq -r .error "$T/body")" "5 $WHY"
done
check "…nothing saved as the session" "$(jq -c '.LastSession // null' "$XDG_CONFIG_HOME/liascape/settings.json")" "$ls0"
check "play-from on it → refused with why" "$(postc /playlist/play-from "$(jq -nc --arg a "$ES" --arg b "$SCP" '{paths: [$a, $b], startIndex: 0}')") $(jq -r .message "$T/body")" "200 $WHY"
check "a playlist of only such items → refused with why" "$(postc /playlist/play "$(jq -nc --arg a "$ES" --arg b "$EV" '{paths: [$a, $b]}')") $(jq -r .message "$T/body")" "200 $WHY"
EP=$(item "preset of empty" | jq -r .videoPath)
check "a preset of the empty scene: itself whole, greyed with its base's reason" "$(item "preset of empty" | jq -c '[(.downloadIncomplete // false), .presetReason]')" \
  '[false,"Its base scene'"'"'s download is incomplete"]'
check "…/apply of it → refused with that reason" "$(postc /apply "$(jq -nc --arg p "$EP" '{path: $p}')" | cut -c1) $(jq -r .error "$T/body")" "5 Its base scene's download is incomplete"
check "redownload of a whole item → refused" "$(postc /library/redownload "$(jq -nc --arg p "$SCP" '{path: $p}')") $(jq -r .error "$T/body")" \
  "400 Its download is complete: nothing to download again."
check "redownload of a path outside the library → refused" "$(postc /library/redownload "$(jq -nc --arg p "$OUT/o.mp4" '{path: $p}')") $(jq -r .error "$T/body")" \
  "400 Only a Workshop item in the library can be downloaded again."
: > "$OPENED"
check "redownload with no Steam client and no sign-in → its page in the Steam app (the order's last step)" \
  "$(postc /library/redownload "$(jq -nc --arg p "$ES" '{path: $p}')") $(jq -c '[.done, .openedInSteam, .message]' "$T/body")" \
  '200 [false,true,"Opened in Steam: unsubscribe and subscribe again there to download it again"]'
for _ in $(seq 1 50); do [ -s "$OPENED" ] && break; sleep 0.1; done
check "…xdg-open got the item's Steam page" "$(tr '\n' '|' < "$OPENED")" "argc=1|arg=steam://url/CommunityFilePage/940000001|"
api -o /dev/null -X POST "$U/steam-todo/stop"
check "…still download incomplete" "$(item "empty scene" | jq -c .downloadIncomplete)" true
check "redownload of the library's own copy, no Steam client → the one-off's route has no page: refused, its files left alone" \
  "$(postc /library/redownload "$(jq -nc --arg p "$EC" '{path: $p}')") $(jq -r '.error | startswith("Couldn'"'"'t use the Steam app")' "$T/body") $(ls "$LIB/workshop/940000003" | tr '\n' ' ')" \
  "409 true project.json scene.pkg "
if [ -n "${LIASCAPE_STEAM_CLIENT_LIB:-}" ]; then
  # Steam's client answers now; its DownloadItem installs the item again over the empty files (template-<id>)
  rm -f "$WE/fail-init"; : > "$WE/refetch-940000001"
  mkdir -p "$WE/template-940000001"; printf '{"type":"scene","file":"scene.json","title":"empty scene"}' > "$WE/template-940000001/project.json"
  head -c 16 /dev/zero > "$WE/template-940000001/scene.pkg"; cp "$LIB/imported/g1/g1.gif" "$WE/template-940000001/preview.gif"
  # a card's Cancel ends the request while Steam downloads (held at 50 %)
  dones() { jq -c 'select(.type == "download-progress" and .payload.id == "https://steamcommunity.com/sharedfiles/filedetails/?id=940000001" and .payload.done == true)' "$T/events.jsonl" 2>/dev/null | wc -l; }
  : > "$WE/hold-install"; : > "$OPENED"; rm -f "$WE/downloads"; d0=$(dones)
  curl -s -m 60 -o /dev/null -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' -X POST "$U/library/redownload" -d "$(jq -nc --arg p "$ES" '{path: $p}')" & RP=$!
  for _ in $(seq 1 100); do [ -s "$WE/downloads" ] && break; sleep 0.1; done
  check "redownload under way: Steam's DownloadItem took it" "$(tr '\n' ' ' < "$WE/downloads" 2>/dev/null)" "940000001 "
  kill "$RP" 2>/dev/null; wait "$RP" 2>/dev/null
  for _ in $(seq 1 80); do [ "$(dones)" -gt "$d0" ] && break; sleep 0.1; done
  check "…its request ended (Cancel): the redownload ends too" "$([ "$(dones)" -gt "$d0" ] && echo yes || echo no)" yes
  check "…no Steam page opened, the item still incomplete, its files as they were" \
    "$(tr '\n' '|' < "$OPENED") $(item "empty scene" | jq -c .downloadIncomplete) $(wc -c < "$WE/940000001/project.json")" " true 0"
  rm -f "$WE/hold-install" "$WE/downloads"
  check "redownload through the Steam app → Steam's DownloadItem, whole again" \
    "$(postc /library/redownload "$(jq -nc --arg p "$ES" '{path: $p}')") $(jq -c '[.done, .openedInSteam]' "$T/body") $(cat "$WE/downloads" 2>/dev/null | tr '\n' ' ')" \
    "200 [true,false] 940000001 "
  check "…/library: no longer download incomplete" "$(item "empty scene" | jq -c .downloadIncomplete)" false
  got=""; for _ in $(seq 1 30); do got=$(jq -c --arg p "$ES" 'select(.type == "library-item-changed" and .payload.path == $p) | .payload' "$T/events.jsonl" 2>/dev/null | head -1); [ -n "$got" ] && break; sleep 0.1; done
  check "…every page told: library-item-changed {path, downloadIncomplete:false}" "$got" "$(jq -nc --arg p "$ES" '{path: $p, downloadIncomplete: false}')"
  # the library's own copy: the download takes the place of the very folder that was found incomplete, and of nothing else.
  # What happens in between is done while the swap is held (LIASCAPE_TEST_REDOWNLOAD_SWAP)
  OC=$LIB/workshop/940000003; cp -a "$OC" "$T/oc.empty"
  mkdir -p "$WE/template-940000003"; printf '{"type":"scene","file":"scene.json","title":"empty copy"}' > "$WE/template-940000003/project.json"
  head -c 4000 /dev/urandom > "$WE/template-940000003/scene.pkg"
  waits() { grep -c "test: LIASCAPE_TEST_REDOWNLOAD_SWAP" "$LOG"; }
  between() { # WHAT…: a redownload with WHAT done before its swap → HELD, "<status> <its error or message>"
    local n rp; n=$(waits); : > "$WE/refetch-940000003"
    curl -s -m 40 -o "$T/oc.body" -w '%{http_code}' -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' -X POST "$U/library/redownload" \
      -d "$(jq -nc --arg p "$EC" '{path: $p}')" > "$T/oc.code" & rp=$!
    for _ in $(seq 1 150); do [ "$(waits)" -gt "$n" ] && break; sleep 0.1; done
    [ "$(waits)" -gt "$n" ] || bad "the download isn't held before its swap — proved nothing"
    "$@"; wait "$rp"; HELD="$(cat "$T/oc.code") $(jq -r '.error // .message' "$T/oc.body")"
  }
  ocsum() { (cd "$OC" 2>/dev/null && find . -type f -print0 | sort -z | xargs -0 -r sha1sum) | sha1sum | cut -c1-12; }
  left() { find "$LIB/.trash" -maxdepth 1 \( -name 'redl-*' -o -name 'copy-*' \) | wc -l; }
  mine() { printf '{"type":"scene","file":"scene.json","title":"empty copy"}' > "$OC/project.json"; head -c 5000 /dev/urandom > "$OC/scene.pkg"; WAS=$(ocsum); }
  another() { rm -r "$OC"; mkdir "$OC"; mine; }
  KEPT="409 It changed in your library while it was downloaded again. Yours was kept, and the download dropped."
  between another
  check "own copy: a whole folder in its place before the swap stays, the download goes" "$HELD $(ocsum) $(left)" "$KEPT $WAS 0"
  rm -r "$OC"; cp -a "$T/oc.empty" "$OC"; between mine
  check "own copy: the same folder with other files by then stays too" "$HELD $(ocsum) $(left)" "$KEPT $WAS 0"
  rm -r "$OC"; cp -a "$T/oc.empty" "$OC"; between rm -r "$OC"
  check "own copy: gone from the library by then, it doesn't come back" "$HELD $([ -e "$OC" ] && echo there) $(left)" "409 It isn't in the library any more.  0"
  cp -a "$T/oc.empty" "$OC"; between true
  check "own copy: left alone, it is whole again" "$HELD $(cmp -s "$OC/scene.pkg" "$WE/template-940000003/scene.pkg" && echo whole) $(item "empty copy" | jq -c .downloadIncomplete) $(left)" \
    "200 Downloaded again whole false 0"
  rm -rf "${WE:?}/940000003" "$WE/template-940000003"
else
  echo "SKIP  redownload through the Steam app — no C compiler for the fake steamclient.so"
fi
echo "== files changed: Steam rewrites a Workshop item's folder in place"
RS=$(item "refetched scene" | jq -r .videoPath); WS=$(item "whole scene" | jq -r .videoPath)
RV0=$(item "refetched scene" | jq -r .filesVersion); WV0=$(item "whole scene" | jq -r .filesVersion)
check "the empty one lists as download incomplete, both with a files version" \
  "$(item "refetched scene" | jq -c .downloadIncomplete) $([ ${#RV0} -ge 8 ] && [ ${#WV0} -ge 8 ] && echo yes)" "true yes"
PR=$(item "preset of refetched" | jq -r .videoPath)
check "…its preset greyed with its base's reason" "$(item "preset of refetched" | jq -c .presetReason)" '"Its base scene'"'"'s download is incomplete"'
WGIF=$WE/940000006/preview.gif; WQ=$(jq -rn --arg u "$WGIF" '$u | @uri')
api -o "$T/still0.jpg" "$U/still?u=$WQ&w=64"
# Steam's download lands: the empty files whole, at the same paths
printf '{"type":"scene","file":"scene.json","title":"refetched scene"}' > "$WE/940000005/project.json"
head -c 16 /dev/zero > "$WE/940000005/scene.pkg"; cp "$WGIF" "$WE/940000005/preview.gif"
# …and the whole one's preview another picture, at the same path
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=blue:s=48x48:rate=4:duration=1" "$WGIF"
# …and the one with an unreadable files/ its preview too
US=$(item "unlisted files scene" | jq -r .videoPath); UV0=$(item "unlisted files scene" | jq -r .filesVersion)
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=blue:s=48x48:rate=4:duration=1" "$WE/940000008/preview.gif"
evt() { jq -c --arg p "$1" 'select(.type == "library-item-changed" and .payload.path == $p) | .payload' "$T/events.jsonl" 2>/dev/null | tail -1; }
got=""; for _ in $(seq 1 100); do got=$(evt "$RS"); [ -n "$got" ] && [ -n "$(evt "$WS")" ] && [ -n "$(evt "$PR")" ] && [ -n "$(evt "$US")" ] && break; sleep 0.1; done
RV1=$(item "refetched scene" | jq -r .filesVersion); WV1=$(item "whole scene" | jq -r .filesVersion)
check "the made-whole one: /library says whole, a new files version" "$(item "refetched scene" | jq -c .downloadIncomplete) $([ "$RV1" != "$RV0" ] && echo new)" "false new"
check "…every page told without a library read: library-item-changed {downloadIncomplete:false, filesVersion}" \
  "$(jq -c '[.downloadIncomplete, .filesVersion]' <<< "${got:-null}")" "[false,\"$RV1\"]"
check "the rewritten preview: a new files version, every page told that alone" \
  "$([ "$WV1" != "$WV0" ] && echo new) $(evt "$WS" | jq -c 'del(.path)')" "new {\"filesVersion\":\"$WV1\"}"
UV1=$(evt "$US" | jq -r '.filesVersion // empty')
check "an unreadable files/: the item's other files still told, its rewritten preview a new files version" \
  "$([ -n "$UV0" ] && [ -n "$UV1" ] && [ "$UV1" != "$UV0" ] && echo told)" "told"
check "the preset of the made-whole one: /library and every page say it plays" \
  "$(item "preset of refetched" | jq -c .presetReason) $(evt "$PR" | jq -c 'del(.path)')" 'null {"presetReason":null}'
# a copy placed after the start, its index entry only after the watcher looked at it (a download's folder comes first): the
# pages read it, then its preview is another picture. The first change of an item new here is told like any other
mkdir -p "$LIB/workshop/940000009"
printf '{"type":"scene","file":"scene.json","title":"new copy"}' > "$LIB/workshop/940000009/project.json"; head -c 16 /dev/zero > "$LIB/workshop/940000009/scene.pkg"
cp "$T/still0.jpg" "$LIB/workshop/940000009/preview.jpg"
sleep 2 # the watcher's look (0.3 s after the last write) finds no entry
jq -c '. + {"940000009":{"title":"new copy","isScene":true,"workshopId":"940000009"}}' "$LIB/workshop/index.json" > "$T/wsidx" && mv "$T/wsidx" "$LIB/workshop/index.json"
NS=$(item "new copy" | jq -r .videoPath); NV0=$(item "new copy" | jq -r .filesVersion)
sleep 1.5 # …and the one the index's write asked for
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=blue:s=48x48" -frames:v 1 "$LIB/workshop/940000009/preview.jpg"
got=""; for _ in $(seq 1 50); do got=$(evt "$NS"); [ -n "$got" ] && break; sleep 0.1; done
NV1=$(item "new copy" | jq -r .filesVersion)
check "an item the watcher saw before its index entry came: its rewritten preview told too" \
  "$([ "${#NV0}" -ge 8 ] && [ "$NV1" != "$NV0" ] && echo new) $(jq -c 'del(.path)' <<< "${got:-null}")" "new {\"filesVersion\":\"$NV1\"}"
# a copy that comes while a look is under way, after it listed the folders: the pages read it before that look ends. Its
# preview is rewritten before the look is let go, so the next one, which nothing here can time, always finds the new file
touch "$T/passhold"; touch "$LIB/workshop/.look" # any write there asks for a look
for _ in $(seq 1 100); do [ -e "$T/passhold.in" ] && break; sleep 0.1; done
mkdir -p "$LIB/workshop/940000010"
printf '{"type":"scene","file":"scene.json","title":"mid-look copy"}' > "$LIB/workshop/940000010/project.json"; head -c 16 /dev/zero > "$LIB/workshop/940000010/scene.pkg"
cp "$T/still0.jpg" "$LIB/workshop/940000010/preview.jpg"
jq -c '. + {"940000010":{"title":"mid-look copy","isScene":true,"workshopId":"940000010"}}' "$LIB/workshop/index.json" > "$T/wsidx" && mv "$T/wsidx" "$LIB/workshop/index.json"
MI=$(item "mid-look copy"); MS=$(jq -r .videoPath <<< "$MI"); MV0=$(jq -r .filesVersion <<< "$MI")
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=blue:s=48x48" -frames:v 1 "$LIB/workshop/940000010/preview.jpg"
held=$([ -e "$T/passhold.in" ] && echo held || echo "no look was held (proved nothing)")
rm -f "$T/passhold" "$LIB/workshop/.look"
got=""; for _ in $(seq 1 50); do got=$(evt "$MS"); [ -n "$got" ] && break; sleep 0.1; done
MV1=$(item "mid-look copy" | jq -r .filesVersion)
check "an item that came in the middle of the watcher's look: its rewritten preview told too" \
  "$held $([ "${#MV0}" -ge 8 ] && [ "$MV1" != "$MV0" ] && echo new) $(jq -c 'del(.path)' <<< "${got:-null}")" "held new {\"filesVersion\":\"$MV1\"}"
api -o "$T/still1.jpg" -w '%{http_code}' "$U/still?u=$WQ&w=64&fv=$WV1" > "$T/code"
api -o "$T/still2.jpg" "$U/still?u=$WQ&w=64"
check "/still with fv: answered as without it, the new picture" \
  "$(cat "$T/code") $(cmp -s "$T/still1.jpg" "$T/still2.jpg" && echo same) $(cmp -s "$T/still0.jpg" "$T/still1.jpg" || echo changed)" "200 same changed"
# a Workshop update that changes only the scene's options: an open sidebar reads them again with the files version
printf '{"type":"scene","file":"scene.json","title":"whole scene","general":{"properties":{"spin":{"order":1,"text":"Spin","type":"slider","value":2,"min":0,"max":10}}}}' > "$WE/940000006/project.json"
WV2=$WV1; for _ in $(seq 1 50); do WV2=$(evt "$WS" | jq -r '.filesVersion // empty'); [ "$WV2" != "$WV1" ] && break; sleep 0.1; done
check "a scene's options alone rewritten: a new files version, every page told" \
  "$([ -n "$WV2" ] && [ "$WV2" != "$WV1" ] && echo new) $([ "$WV2" = "$(item "whole scene" | jq -r .filesVersion)" ] && echo same)" "new same"
# a value one page saves: every page told, with the page that saved it, which leaves its own word out
saved_by() { api -H "X-Liascape-Client: page-a" -X POST "$U/library/$1" -d "$(jq -nc --arg p "$WS" --argjson v "$2" '{path: $p} + $v')" > /dev/null; sleep 0.3; evt "$WS" | jq -c "[$3]"; }
check "a volume saved: told, with its page" "$(saved_by volume '{"intValue":37}' '.volumeOverride, .client')" '[37,"page-a"]'
check "…a speed" "$(saved_by speed '{"doubleValue":1.5}' '.speedOverride, .client')" '[1.5,"page-a"]'
PV0=$(item "whole scene" | jq -r .scenePropsVersion)
PV1=$(saved_by scene-props '{"name":"spin","value":7}' '.scenePropsVersion, .client')
check "…an option: a new options version, /library's" "$([ "$PV1" != "[\"$PV0\",\"page-a\"]" ] && echo new) $PV1" "new [\"$(item "whole scene" | jq -r .scenePropsVersion)\",\"page-a\"]"
check "…its reset: none" "$(saved_by scene-props '{"name":"spin","reset":true}' '.scenePropsVersion, .client')" '[null,"page-a"]'

echo "== moved out: a wallpaper's folder leaves workshop/, and the next change there still shows at once (not at the 60 s look)"
check "the backend runs on a .NET whose folder watcher goes on (10.0.15 or newer)" "$(v=$(grep -o 'listening on .*, \.NET [0-9.]*' "$LOG" | tail -1 | sed 's/.* //'); [ -n "$v" ] && printf '%s\n' 10.0.15 "$v" | sort -V -C && echo yes) $(grep -c 'its folder watcher can go silent' "$LOG")" "yes 0"
# the backend moves a folder out for a trash and for a Redownload's swap. Each over a fresh backend: once silent, a watcher
# stays silent. The change that follows is another item's rewritten preview
newer() { # COLOUR WHAT: "new copy"'s preview rewritten → its files version told within 8 s
  local n v got=""
  n=$(wc -l < "$T/events.jsonl")
  ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=$1:s=48x48" -frames:v 1 "$LIB/workshop/940000009/preview.jpg"
  for _ in $(seq 1 80); do
    got=$(tail -n "+$((n + 1))" "$T/events.jsonl" | jq -c --arg p "$NS" 'select(.type == "library-item-changed" and .payload.path == $p) | .payload.filesVersion' | tail -1)
    [ -n "$got" ] && break; sleep 0.1
  done
  v=$(item "new copy" | jq -c .filesVersion); check "$2" "${got:-null}" "$v"
}
hears() { # WHAT: the start's own look is through and the watcher listens: a rewritten preview is told (tried until it is)
  local i n
  for i in $(seq 1 20); do
    n=$(wc -l < "$T/events.jsonl")
    ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=$([ $((i % 2)) = 1 ] && echo green || echo blue):s=48x48" -frames:v 1 "$LIB/workshop/940000009/preview.jpg"
    for _ in $(seq 1 20); do
      tail -n "+$((n + 1))" "$T/events.jsonl" | jq -e --arg p "$NS" 'select(.type == "library-item-changed" and .payload.path == $p)' > /dev/null && { ok "$1"; return; }
      sleep 0.1
    done
  done
  bad "$1 (proved nothing)"
}
printf '{"type":"scene","file":"scene.json","title":"goes"}' > "$T/goes.json"
stopbe; mkdir -p "$LIB/workshop/940000011/sub"; cp "$T/goes.json" "$LIB/workshop/940000011/project.json"; head -c 16 /dev/zero > "$LIB/workshop/940000011/scene.pkg"
jq -c '. + {"940000011":{"title":"goes","isScene":true,"workshopId":"940000011"}}' "$LIB/workshop/index.json" > "$T/wsidx" && mv "$T/wsidx" "$LIB/workshop/index.json"
startbe; listen; hears "before anything left: a rewritten preview is told"
check "an item goes to the trash" "$(postc /library/trash "$(jq -nc --argjson i "$(item goes)" '{items: [$i]}')") $([ -e "$LIB/workshop/940000011" ] && echo left || echo gone)" "200 gone"
sleep 2; newer red "after a trash: another item's rewritten preview is told"
postc /library/undo '{}' > /dev/null; postc /library/delete "$(item goes)" > /dev/null # nothing of it stays for the sections below
if [ -n "${LIASCAPE_STEAM_CLIENT_LIB:-}" ]; then
  stopbe; startbe; listen; hears "a new start: a rewritten preview is told"
  : > "$LIB/workshop/940000003/project.json"; : > "$LIB/workshop/940000003/scene.pkg" # empty again (§ incomplete made it whole)
  mkdir -p "$WE/template-940000003"; printf '{"type":"scene","file":"scene.json","title":"empty copy"}' > "$WE/template-940000003/project.json"
  head -c 4000 /dev/urandom > "$WE/template-940000003/scene.pkg"; : > "$WE/refetch-940000003"
  check "the library's own copy is downloaded again" "$(postc /library/redownload "$(jq -nc --arg p "$EC" '{path: $p}')") $(cmp -s "$LIB/workshop/940000003/scene.pkg" "$WE/template-940000003/scene.pkg" && echo whole)" "200 whole"
  sleep 2; newer yellow "after a Redownload: another item's rewritten preview is told"
  rm -rf "${WE:?}/940000003" "$WE/template-940000003"
fi

echo "== trash fails: an item whose saved entry can't be written stays in the library"
OKP=$(item trok | jq -r .videoPath); LONGP=$(item trlong | jq -r .videoPath)
check "both are in the library" "$([ -n "$OKP" ] && [ "$OKP" != null ] && [ "$LONGP" != null ] && echo yes)" yes
check "POST /library/trash of both → 200, the batch, the long one named in failed" \
  "$(postc /library/trash "$(jq -nc --argjson a "$(item trok)" --argjson b "$(item trlong)" '{items: [$a, $b]}')") $(jq -c '[.failed[] | [.title, (.videoPath | endswith("/'"$TRK.mp4"'"))]]' "$T/body")" \
  '200 [["trlong",true]]'
BATCH=$(jq -r .batch "$T/body")
UV=$(jq .undo.version "$T/body")
check "…its answer carries the Undo stack: one step, as /library/undo-depth says" \
  "$(jq -c .undo "$T/body") $(jq -e '.undo.depth == 1' "$T/body")" "$(api "$U/library/undo-depth" | jq -c .) true"
check "…the one that could be saved is trashed: gone from /library and its index, its folder and entry in the batch" \
  "$(item trok) $(jq -c 'has("trok")' "$LIB/imported/index.json") $([ -d "$LIB/imported/trok" ] && echo left) $([ -f "$BATCH/imported/trok.meta.json" ] && [ -d "$BATCH/imported/trok" ] && echo kept)" \
  "null false  kept"
check "…the other stays in /library with its index entry (fields as they were) and its files" \
  "$(item trlong | jq -c '[.title, .volumeOverride]') $(jq -c --arg k "$TRK" '.[$k] | [.title, .volume]' "$LIB/imported/index.json") $([ -f "$LIB/imported/$TRK/$TRK.mp4" ] && echo files)" \
  '["trlong",32] ["trlong",32] files'
check "…nothing of it in the batch: no saved entry (not even a cut-short one), no folder" \
  "$(find "$BATCH" -name "$TRK*" | wc -l)" 0
check "Undo restores the one trashed, and nothing else changes" \
  "$(postc /library/undo '{}') $(jq -c '[.ok, .count]' "$T/body") $(item trok | jq -c .volumeOverride) $(item trlong | jq -c .volumeOverride)" "200 [true,1] 31 32"
check "…its answer names the item it brought back" "$(jq -c '[.paths[] | endswith("/trok.mp4")]' "$T/body")" "[true]"
check "…its answer carries the stack too: no step left, a newer version" "$(jq -c --argjson v "$UV" '[.undo.depth, .undo.version > $v]' "$T/body")" "[0,true]"

echo "== trash fails: an item whose folder can't be moved to the trash stays in the library"
stick() { mount --bind "$1" "$1" || bad "can't make $1 a mount point: the folder moves, so nothing below is proved"; }
IMP=$LIB/imported
for k in mvok mvno mvraw mvnew mvgone; do mkdir -p "$IMP/$k"; cp "$IMP/v1/v1.mp4" "$IMP/$k/$k.mp4"; done
MVRAW='{"title":"mvraw",  "addedAt":"2026-01-01T00:00:00Z","futureField":[1, 2]}'   # an entry this build keeps as it is
python3 -I -c '
import sys
p, raw = sys.argv[1], sys.argv[2]
s = open(p).read(); i = s.index("{")
new = "".join("\n  \"%s\": {\"title\": \"%s\", \"volume\": %d, \"workshopId\": null, \"crashed\": true}," % (k, k, v) for k, v in (("mvok", 51), ("mvno", 52), ("mvgone", 53)))
open(p + ".t", "w").write(s[:i + 1] + "\n  \"mvraw\": " + raw + "," + new + s[i + 1:])' "$IMP/index.json" "$MVRAW" && mv "$IMP/index.json.t" "$IMP/index.json"
for k in mvno mvraw mvnew; do stick "$IMP/$k"; done
declare -A MV; for k in mvok mvno mvraw mvnew mvgone; do MV[$k]=$(item $k); done
check "all five are in the library, mvnew with no index entry" \
  "$(for k in mvok mvno mvraw mvnew mvgone; do jq -r .title <<< "${MV[$k]}"; done | tr '\n' ' ')$(jq -c 'has("mvnew")' "$IMP/index.json")" "mvok mvno mvraw mvnew mvgone false"
batch() { local a=(); for k; do a+=("${MV[$k]}"); done; printf '%s\n' "${a[@]}" | jq -sc '{items: .}'; }
answer() { jq -c '[.failed[].title]' "$T/body"; }
DEPTH=$(api "$U/library/undo-depth" | jq .depth)
cp "$IMP/index.json" "$T/mvidx"
check "a trash of only stuck ones → 200, all in failed, no Undo step" \
  "$(postc /library/trash "$(batch mvno mvraw mvnew)") $(answer) $(jq .undo.depth "$T/body")" "200 [\"mvno\",\"mvraw\",\"mvnew\"] $DEPTH"
check "…their index byte for byte as it was (a kept entry's bytes, none for the one that had none)" \
  "$(cmp "$T/mvidx" "$IMP/index.json" && echo same) $(grep -cF "\"mvraw\": $MVRAW" "$IMP/index.json")" "same 1"
check "…nothing of them in the trash, no saved entry" "$(find "$LIB/.trash" -name 'mv*' | wc -l)" 0
check "…each still in /library, mvno crashed as before" \
  "$(for k in mvno mvraw mvnew; do item $k | jq -r .title; done | tr '\n' ' ')$(item mvno | jq -c '[.volumeOverride, .hasCrashed]')" "mvno mvraw mvnew [52,true]"
vp() { jq -r .videoPath <<< "${MV[$1]}"; }
postc /playlist/state "$(jq -nc --arg a "$(vp mvok)" --arg b "$(vp mvno)" --arg c "$(vp mvraw)" '{videoPaths: [$a, $b, $c]}')" > /dev/null
inbar() { api "$U/playlist/state${1:+?screen=$1}" | jq -r '.videoPaths[] | split("/")[-2]' | tr '\n' ' '; }
check "the playlist holds three of them" "$(inbar)" "mvok mvno mvraw "
# a screen the library remembers, not connected (nothing plays here), with a playlist bar of its own
echo '{"Screens":[{"Id":"s1","Name":"Screen 1"}],"NextId":2}' > "$XDG_CONFIG_HOME/liascape/screens.json"
postc "/playlist/state?screen=s1" "$(jq -nc --arg a "$(vp mvno)" --arg b "$(vp mvok)" '{videoPaths: [$a, $b]}')" > /dev/null
check "a screen's own bar holds two" "$(inbar s1)" "mvno mvok "
rm -r "$IMP/mvgone"
check "a batch of one that moves, two stuck and one whose folder is gone → the stuck ones in failed, one Undo step" \
  "$(postc /library/trash "$(batch mvno mvok mvgone mvraw)") $(answer) $(jq .undo.depth "$T/body")" "200 [\"mvno\",\"mvraw\"] $((DEPTH + 1))"
check "…the one that moved and the one already gone leave the index, the stuck ones keep their entries" \
  "$(jq -c '[has("mvok"), has("mvgone"), .mvno.volume]' "$IMP/index.json") $(grep -cF "\"mvraw\": $MVRAW" "$IMP/index.json")" "[false,false,52] 1"
BATCH=$(jq -r .batch "$T/body")
check "…the trash holds the two alone" "$(find "$BATCH" -mindepth 2 -maxdepth 2 -printf '%f\n' | sort | tr '\n' ' ')" "mvgone.meta.json mvok mvok.meta.json "
check "…the stuck ones stay on the playlist" "$(inbar)" "mvno mvraw "
check "…and on the screen's own bar" "$(inbar s1)" "mvno "
postc /library/volume "$(jq -nc --arg p "$(vp mvno)" '{path: $p, intValue: 57}')" > /dev/null
check "Undo brings back the one that moved, and leaves a stuck one's volume set meanwhile" \
  "$(postc /library/undo '{}') $(item mvok | jq -c .volumeOverride) $(item mvno | jq -c .volumeOverride) $([ -f "$IMP/mvok/mvok.mp4" ] && echo files)" "200 51 57 files"
check "…its answer never names the stuck ones" "$(jq -c '[.paths[] | split("/")[-2] | select(. == "mvno" or . == "mvraw")]' "$T/body")" "[]"
umount "$IMP/mvno"
check "once its folder can move, its delete works" "$(postc /library/trash "$(batch mvno)") $(answer) $(item mvno)" "200 [] null"
# a local/ item is a link into Steam's folder: only the link moves, or stays (its source's folder a mount of its own: EXDEV)
LK=$(api "$U/library" | jq -c '[.[] | select(.videoPath | contains("/local/920000001/"))][0]')
check "the linked item is in the library" "$(jq -r '.videoPath | split("/")[-2]' <<< "$LK")" 920000001
stick "$LIB/local"; cp "$LIB/local/index.json" "$T/mvlocal"
check "a link that can't be moved: in failed, the link and its index as they were" \
  "$(postc /library/trash "$(jq -c '{items: [.]}' <<< "$LK")") $(jq '.failed | length' "$T/body") $(readlink "$LIB/local/920000001") $(cmp "$T/mvlocal" "$LIB/local/index.json" && echo same)" \
  "200 1 $WE/920000001 same"
umount "$LIB/local"
check "…one that can: the link alone is in the trash, Steam's folder untouched" \
  "$(postc /library/trash "$(jq -c '{items: [.]}' <<< "$LK")") $(jq '.failed | length' "$T/body") $(readlink "$(jq -r .batch "$T/body")/local/920000001") $([ -L "$LIB/local/920000001" ] || echo gone) $([ -f "$WE/920000001/v.mp4" ] && echo files)" \
  "200 0 $WE/920000001 gone files"
for k in mvraw mvnew; do umount "$IMP/$k"; done

echo "== bars told: a trash or an Undo tells every page which bars it changed"
postas() { api -o "$T/body" -w '%{http_code}' -H "X-Liascape-Client: $1" -X POST "$U$2" -d "$3"; }
bar() { local s=$1 a=() k; shift; for k; do a+=("$(vp "$k")"); done; postc "/playlist/state${s:+?screen=$s}" "$(printf '%s\n' "${a[@]}" | jq -Rsc '{videoPaths: (split("\n") | map(select(. != "")))}')" > /dev/null; }
# the playlist-changed events since `fresh`, as [bar, page]; $1: how many to wait for, then as long again as any may take
told() { for _ in $(seq 1 30); do [ "$(grep -c '"playlist-changed"' "$T/events.jsonl")" -ge "$1" ] && break; sleep 0.1; done; sleep 0.4
  jq -c 'select(.type == "playlist-changed") | [.payload.screen, .payload.client]' "$T/events.jsonl" | sort | tr '\n' ' '; }
fresh() { sleep 0.4; : > "$T/events.jsonl"; }
bar "" mvok mvraw mvnew; bar s1 mvnew mvok; fresh
check "a delete of one on two bars: an event for each, with the page that asked" \
  "$(postas page-1 /library/trash "$(batch mvok)") $(answer) $(told 2)" '200 [] ["all","page-1"] ["s1","page-1"] '
bar "" mvok mvnew
check "a page's save made with its older list: the edit is kept, the deleted item stays off" "$(inbar)" "mvnew "
fresh
check "the Undo, asked by no page: an event for each" "$(postc /library/undo '{}') $(told 2)" '200 ["all",null] ["s1",null] '
check "…the item where it was, around the edit" "$(inbar)/ $(inbar s1)" "mvok mvnew / mvnew mvok "
bar "" mvnew mvok
check "…and a save with it is saved whole again" "$(inbar)" "mvnew mvok "
fresh
check "Delete from source: the same" "$(postas page-2 /workshop/delete-from-source "$(batch mvok)") $(answer) $(told 2)" '200 [] ["all","page-2"] ["s1","page-2"] '
fresh
check "…and its Undo, from that page" "$(postas page-2 /library/undo '{}') $(told 2)" '200 ["all","page-2"] ["s1","page-2"] '
bar "" mvnew; fresh
check "one on the screen's bar alone: only that bar's" "$(postas page-1 /library/trash "$(batch mvok)") $(told 1)" '200 ["s1","page-1"] '
postc /library/undo '{}' > /dev/null; bar s1 mvnew; fresh
check "one on no bar: no event" "$(postas page-1 /library/trash "$(batch mvok)") $(told 1)" "200 "
check "…nor for its Undo" "$(postas page-1 /library/undo '{}') $(told 1) $(inbar)/ $(inbar s1)" "200  mvnew / mvnew "

echo "== undo fails: an item that can't be put back stays in the trash, and another Undo brings it back"
for k in una unb unc und; do mkdir -p "$IMP/$k"; cp "$IMP/v1/v1.mp4" "$IMP/$k/$k.mp4"; done
jq '. + {una: {title: "una", volume: 61}, unb: {title: "unb", volume: 62}, unc: {title: "unc", volume: 63}, und: {title: "und", volume: 64, sourceUrl: "import:/src/und.mp4"}}' "$IMP/index.json" > "$T/unidx" && mv "$T/unidx" "$IMP/index.json"
for k in una unb unc und sc2; do MV[$k]=$(item $k); done
check "the five are in the library" "$(for k in una unb unc und sc2; do jq -r .title <<< "${MV[$k]}"; done | tr '\n' ' ')" "una unb unc und sc2 "
trash() { postc /library/trash "$(batch "$@")" > /dev/null; BATCH=$(jq -r .batch "$T/body"); }
undo() { postc /library/undo '{}' > /dev/null; jq -c '[.ok, .count, ([.failed[]?.title] | sort), ([.paths[] | split("/")[-1]] | sort)]' "$T/body"; }
depth() { api "$U/library/undo-depth" | jq .depth; }
kept() { [ -f "$BATCH/imported/$1/$1.mp4" ] && [ -f "$BATCH/imported/$1.meta.json" ] && echo kept || echo LOST; }
details() { jq -c --arg k "$1" '.[$k].volume' "$IMP/index.json"; }
D0=$(depth)
# one of two sources read-only (a mount: root writes through file modes)
postc /playlist/state "$(jq -nc --arg a "$(vp una)" --arg b "$(vp sc2)" '{videoPaths: [$a, $b]}')" > /dev/null
postc "/playlist/state?screen=s1" "$(jq -nc --arg a "$(vp unb)" --arg b "$(vp una)" --arg c "$(vp sc2)" --arg d "$(vp unc)" '{videoPaths: [$a, $b, $c, $d]}')" > /dev/null
trash una sc2
stick "$IMP"; mount -o remount,ro,bind "$IMP" || bad "can't make the library folder read-only: proved nothing"
V0=$(api "$U/library/undo-depth" | jq .version)
check "the screen's own bar loses both" "$(inbar s1)" "unb unc "
check "Undo of two, one's library folder read-only: that one in failed, the other back alone in paths" "$(undo)" '[true,1,["una"],["900000010"]]'
check "…its video is still on the disk, in the library or its trash" "$(find "$LIB" -name una.mp4 | wc -l)" 1
check "…its files and saved entry are still in the trash, no entry in the index" "$(kept una) $(details una)" "kept null"
check "…the step is still there, its count newer" "$(jq -c --argjson v "$V0" '[.undo.depth, .undo.version > $v]' "$T/body") $(depth)" "[$((D0 + 1)),true] $((D0 + 1))"
check "…the other is back whole: its details, its place on the playlist, nothing of it left in the trash" \
  "$(item sc2 | jq -c .speedOverride) $(inbar)$(find "$BATCH" -name '900000010*' | wc -l)" "1.5 workshop 0"
check "…and its place on the screen's own bar, without the one still in the trash" "$(inbar s1)" "unb workshop unc "
umount "$IMP"
check "once it's writable, a second Undo brings it back alone" "$(undo)" '[true,1,[],["una.mp4"]]'
check "…with its files, details and place on the playlist, its batch gone, the step done" \
  "$([ -f "$IMP/una/una.mp4" ] && echo files) $(details una) $(inbar)$([ -e "$BATCH" ] && echo left) $(depth)" "files 61 una workshop  $D0"
check "…and to its place on the screen's own bar" "$(inbar s1)" "unb una workshop unc "
# an index file that can't be written (a mount point can't be replaced) though the folder can move
trash unc; cp "$IMP/index.json" "$T/unidx"
stick "$IMP/index.json"
check "Undo while the index can't be written: failed, nothing back" "$(undo)" '[false,0,["unc"],[]]'
check "…its files and saved entry are in the trash, not in the library without their details" \
  "$(kept unc) $([ -e "$IMP/unc" ] && echo there) $(cmp "$T/unidx" "$IMP/index.json" && echo same)" "kept  same"
umount "$IMP/index.json"
check "…and back with its details once it can" "$(undo) $(details unc) $([ -f "$IMP/unc/unc.mp4" ] && echo files)" '[true,1,[],["unc.mp4"]] 63 files'
# the library got the same item again (the same source) while its old copy was in the trash: the new files stay, with the old details
trash und; mkdir "$IMP/und"; cp "$IMP/und/../v1/v1.mp4" "$IMP/und/und.mp4"; echo new > "$IMP/und/new.txt"
jq '.und = {title: "und again", volume: 74, sourceUrl: "import:/src/und.mp4"}' "$IMP/index.json" > "$T/unidx" && mv "$T/unidx" "$IMP/index.json"
check "Undo of one the library got again: the new folder stays, the old entry's details are back, the old copy stays in the trash, the step is done" \
  "$(undo) $(cat "$IMP/und/new.txt") $(details und) $(kept und) $(depth)" "[true,1,[],[\"und.mp4\"]] new 64 kept $D0"
# …but not when what came back is a link to a file that is gone: the trash has the only files
trash und; mkdir "$IMP/und"; ln -s "$T/nowhere/und.mp4" "$IMP/und/und.mp4"
jq '.und = {title: "und", volume: 74, sourceUrl: "import:/src/und.mp4"}' "$IMP/index.json" > "$T/unidx" && mv "$T/unidx" "$IMP/index.json"
check "the same item again as a dead link: the old copy stays in the trash" "$(undo) $(jq -c '.failed[0].nameTaken' "$T/body") $(kept und) $(details und)" '[false,0,["und"],[]] false kept 74'
rm -r "$IMP/und"
check "…and is back once the link is gone" "$(undo) $(details und) $([ -f "$IMP/und/und.mp4" ] && echo files)$([ -e "$BATCH" ] && echo left)" '[true,1,[],["und.mp4"]] 64 files'
trash und; mv "$BATCH/imported/und" "$IMP/und"   # as an Undo leaves it that could write no index, nor move the folder back
check "its own folder already in the library, its entry still in the trash: Undo writes the entry" "$(undo) $(details und) $([ -e "$BATCH" ] && echo left)" '[true,1,[],["und.mp4"]] 64 '
# another item took the name meanwhile: neither loses a file or its details, whichever comes back
UN=$T/un; mkdir -p "$UN/old" "$UN/copy" "$UN/link"
cp "$IMP/v1/v1.mp4" "$UN/old/wall.mp4"; for d in copy link; do { cat "$IMP/v1/v1.mp4"; echo "$d"; } > "$UN/$d/wall.mp4"; done
printf '{"type":"video","file":"wall.mp4","title":"wall"}' > "$UN/link/project.json"
sum() { [ -d "$1/" ] && (cd "$1/" && find -L . -type f -print0 | sort -z | xargs -0 sha1sum | sha1sum | cut -c1-12) || echo NONE; }
entry() { jq -c '.wall | [.title, .volume, .sourceUrl]' "$IMP/index.json"; }
setvol() { postc /library/volume "$(jq -nc --arg p "$(vp "$1")" --argjson v "$2" '{path: $p, intValue: $v}')" > /dev/null; }
for how in copy link; do
  D1=$(depth)
  postc /library/import "$(jq -nc --arg p "$UN/old/wall.mp4" '{path: $p, title: "wall"}')" > /dev/null; MV[wold]=$(cat "$T/body"); setvol wold 71
  postc /playlist/state "$(jq -nc --arg a "$(vp una)" --arg b "$(vp wold)" --arg c "$(vp unb)" '{videoPaths: [$a, $b, $c]}')" > /dev/null
  OLDSUM=$(sum "$IMP/wall"); OLDENTRY=$(entry)
  trash wold; OLDBATCH=$BATCH
  if [ $how = copy ]; then postc /library/import "$(jq -nc --arg p "$UN/copy/wall.mp4" '{path: $p, title: "wall"}')" > /dev/null
  else postc /library/import-found "$(jq -nc --arg p "$UN/link" '{paths: [$p], copy: false}')" > /dev/null; fi
  for _ in $(seq 1 100); do jq -e '.wall.sourceUrl' "$IMP/index.json" > /dev/null && [ "$(item wall)" != null ] && break; sleep 0.1; done
  MV[wnew]=$(item wall); setvol wnew 44; NEWSUM=$(sum "$IMP/wall"); NEWENTRY=$(entry); TO=$(readlink "$IMP/wall"); SRCSUM=$(sum "$UN/$how")
  check "$how: another wallpaper has the name of the deleted one" "$(jq -r '.videoPath | split("/")[-2]' <<< "${MV[wnew]}") $NEWENTRY $TO" \
    "wall [\"wall\",44,\"import:$UN/$([ $how = copy ] && echo copy/wall.mp4 || echo link)\"] $([ $how = link ] && echo "$UN/link")"
  same() { [ "$(sum "$IMP/wall")" = "$NEWSUM" ] && [ "$(entry)" = "$NEWENTRY" ] && [ "$(readlink "$IMP/wall")" = "$TO" ] && [ "$(sum "$UN/$how")" = "$SRCSUM" ] && echo same; }
  check "$how: Undo → the deleted one in failed, its name taken" "$(undo) $(jq -c '.failed[0].nameTaken' "$T/body")" '[false,0,["wall"],[]] true'
  check "$how: …it is in the trash whole, a step for another Undo, on no playlist" \
    "$(sum "$OLDBATCH/imported/wall") $([ -f "$OLDBATCH/imported/wall.meta.json" ] && echo entry) $(depth) $(inbar)" "$OLDSUM entry $((D1 + 1)) una unb "
  check "$how: …and the new one's files, entry and source are as they were" "$(same)" same
  if [ $how = link ]; then
    mv "$UN/link" "$UN/away"
    check "link: its folder gone, the dead link still holds the name" "$(undo) $(jq -c '.failed[0].nameTaken' "$T/body") $(readlink "$IMP/wall") $(entry) $(sum "$OLDBATCH/imported/wall")" \
      "[false,0,[\"wall\"],[]] true $TO $NEWENTRY $OLDSUM"
    mv "$UN/away" "$UN/link"
  fi
  trash wnew; NEWBATCH=$BATCH
  check "$how: the new one deleted, the next Undo brings the old one back before it" "$(undo) $(sum "$IMP/wall") $(entry) $(inbar)" "[true,1,[],[\"wall.mp4\"]] $OLDSUM $OLDENTRY una wall unb "
  check "$how: …the new one waits in the trash whole, now that the old one has the name" \
    "$(undo) $(sum "$NEWBATCH/imported/wall") $([ -f "$NEWBATCH/imported/wall.meta.json" ] && echo entry) $(sum "$IMP/wall") $(entry)" "[false,0,[\"wall\"],[]] $NEWSUM entry $OLDSUM $OLDENTRY"
  postc /library/delete "${MV[wold]}" > /dev/null
  check "$how: …and comes back once that is gone" "$(undo) $(same) $(depth)" "[true,1,[],[\"wall.mp4\"]] same $D1"
  postc /library/delete "${MV[wnew]}" > /dev/null
  check "$how: its source is untouched by all of it" "$(sum "$UN/$how")" "$SRCSUM"
done
# a linked item whose folder is away (an unplugged drive): the link itself is trashed and brought back, never dropped
D1=$(depth)
postc /library/import-found "$(jq -nc --arg p "$UN/link" '{paths: [$p], copy: false}')" > /dev/null
for _ in $(seq 1 100); do jq -e '.wall.sourceUrl' "$IMP/index.json" > /dev/null && [ "$(item wall)" != null ] && break; sleep 0.1; done
MV[wl]=$(item wall); setvol wl 45; LSUM=$(sum "$IMP/wall"); LENTRY=$(entry)
check "a linked item to delete" "$(readlink "$IMP/wall") $LENTRY" "$UN/link [\"wall\",45,\"import:$UN/link\"]"
postc /playlist/state "$(jq -nc --arg a "$(vp una)" --arg b "$(vp wl)" --arg c "$(vp unb)" '{videoPaths: [$a, $b, $c]}')" > /dev/null
trash wl; mv "$UN/link" "$UN/away"
check "deleted, then its folder away: Undo brings the link back, with its entry and its place" \
  "$(undo) $(readlink "$IMP/wall") $(entry) $(inbar)$([ -e "$BATCH" ] && echo left) $(depth)" "[true,1,[],[\"wall.mp4\"]] $UN/link $LENTRY una wall unb  $D1"
mv "$UN/away" "$UN/link"
check "…its folder there again: the item whole" "$(sum "$IMP/wall") $(item wall | jq -c '[.title, .volumeOverride]')" "$LSUM [\"wall\",45]"
mv "$UN/link" "$UN/away"; trash wl
check "deleted while its folder is away: the link is in the trash, not left in the library" \
  "$(answer) $(readlink "$BATCH/imported/wall") $([ -L "$IMP/wall" ] && echo left) $(entry)" "[] $UN/link  [null,null,null]"
check "…Undo, its folder still away: the link and its entry are back" "$(undo) $(readlink "$IMP/wall") $(entry) $(depth)" "[true,1,[],[\"wall.mp4\"]] $UN/link $LENTRY $D1"
mv "$UN/away" "$UN/link"
check "…and the item is whole once its folder is there" "$(sum "$IMP/wall") $(item wall | jq -c '[.title, .volumeOverride]')" "$LSUM [\"wall\",45]"
postc /library/delete "${MV[wl]}" > /dev/null
# a step that can't work now, over an older one: it's tried again first, then lets the older one be undone
trash una; OLDER=$(depth); trash unb
cp "$BATCH/imported/unb.meta.json" "$T/unb.meta"; printf '{"Source":"imp' > "$BATCH/imported/unb.meta.json"
check "Undo of one whose saved entry is torn: failed" "$(undo) $(kept unb)" '[false,0,["unb"],[]] kept'
check "…the next Undo tries it again" "$(undo) $(kept unb)" '[false,0,["unb"],[]] kept'
check "…and the one after undoes the older delete" "$(undo) $(depth)" "[true,1,[],[\"una.mp4\"]] $OLDER"
printf '{}' > "$BATCH/imported/unb.meta.json"
for _ in $(seq 1 9); do [ "$(depth)" -gt 1 ] || break; undo > /dev/null; done   # the steps above it, this one tried again under them
check "an entry that names no item never takes the folder with it" "$(undo) $(kept unb)" '[false,0,["unb"],[]] kept'
cp "$T/unb.meta" "$BATCH/imported/unb.meta.json"
check "with its entry readable again it comes back" "$(undo) $(details unb) $(depth)" '[true,1,[],["unb.mp4"]] 62 0'
trash unb; rm -r "$BATCH"
check "a batch deleted by hand: nothing back, said so, no step left behind" "$(undo) $(jq -r .message "$T/body") $(depth)" \
  "[false,0,[],[]] Can't restore unb: its files aren't in the trash any more 0"
# two deleted together, the bar saved while that runs with the second put before the first: both have place 0. The first can't come
# back and the bar has another playlist by then: the second still goes on it
mkdir -p "$IMP/slo"; cp "$IMP/v1/v1.mp4" "$IMP/slo/slo.mp4"
jq '.slo = {title: "slo", volume: 65}' "$IMP/index.json" > "$T/unidx" && mv "$T/unidx" "$IMP/index.json"; MV[slo]=$(item slo)
bar "" una; B1=$(batch una slo)
postc /library/trash "$B1" > /dev/null & P1=$!
for _ in $(seq 1 200); do [ -e "$IMP/una" ] || break; sleep 0.02; done
bar "" slo una
[ ! -e "$IMP/una" ] && [ -e "$IMP/slo" ] && kill -0 $P1 2>/dev/null || bad "the bar wasn't saved while the delete ran: proved nothing"
wait $P1; BATCH=$(jq -r .batch "$T/body"); bar "" unc
cp "$BATCH/imported/una.meta.json" "$T/una.meta"; printf '{"Source":"imp' > "$BATCH/imported/una.meta.json"
check "two with one place on the bar, the first can't come back: the second is back, on the playlist loaded since" "$(undo) $(inbar)" '[true,1,["una"],["slo.mp4"]] slo unc '
cp "$T/una.meta" "$BATCH/imported/una.meta.json"
check "…and the first once it can" "$(undo) $(details una) $(depth)" '[true,1,[],["una.mp4"]] 61 0'
postc /library/delete "${MV[slo]}" > /dev/null

echo "== sub-folder: an item whose project.json names a file in a sub-folder goes and comes back whole"
# Steam's stand-in folder on the library's file system and on another one (a tmpfs mounted here)
OTHER=$T/other; mkdir -p "$OTHER"; mount -t tmpfs tmpfs "$OTHER" || bad "sub-folder: can't mount a second file system: the cross-file-system cases prove nothing"
dev() { stat -c %d "$1"; }
check "sub-folder: Steam's stand-in folders are on the library's file system and on another" \
  "$([ "$(dev "$WE")" = "$(dev "$LIB")" ] && echo same) $([ "$(dev "$OTHER")" != "$(dev "$LIB")" ] && echo other)" "same other"
nested() {   # $1 folder, $2 video | scene, $3 title
  if [ $2 = video ]; then
    mkdir -p "$1/videos"; cp "$IMP/v1/v1.mp4" "$1/videos/clip.mp4"; echo more > "$1/videos/more.txt"
    printf '{"type":"video","file":"videos/clip.mp4","title":"%s"}' "$3" > "$1/project.json"
  else
    mkdir -p "$1/scenes"; echo '{}' > "$1/scenes/main.json"; head -c 16 /dev/zero > "$1/scene.pkg"
    printf '{"type":"scene","file":"scenes/main.json","title":"%s"}' "$3" > "$1/project.json"
  fi
  echo picture > "$1/preview.jpg"
}
entered() { jq --arg k "$2" --arg t "$3" --argjson s "$([ $4 = scene ] && echo true || echo false)" '.[$k] = {title: $t, volume: 27, workshopId: $k, isScene: $s}' "$LIB/$1/index.json" > "$T/sidx" && mv "$T/sidx" "$LIB/$1/index.json"; }
vol() { jq -c --arg k "$2" '.[$k].volume' "$LIB/$1/index.json"; }
plays() {   # $1 item, $2 kind: its card, and a video's own bytes over /media
  local p; p=$(vp "$1"); [ "$(item "$1" | jq -r .videoPath)" = "$p" ] || { echo unlisted; return; }
  if [ $2 = video ]; then api -o "$T/served" "$U/media?path=$(jq -rn --arg p "$p" '$p|@uri')"; cmp -s "$T/served" "$IMP/v1/v1.mp4" && echo plays
  else item "$1" | jq -r 'if .isScene and (.downloadIncomplete | not) then "plays" else "broken" end'; fi
}
is() { [ "$1" = "$2" ] && echo "$3" || echo "NOT-$3"; }
N=0
# (the library's own folder is on the library's file system only, whatever Steam's is on)
for how in "video link $WE" "scene link $WE" "video link $OTHER" "scene link $OTHER" "video folder $LIB/workshop" "scene folder $LIB/workshop"; do
  read -r kind form at <<< "$how"; N=$((N + 1)); ID=96000000$N; K=sub$N; STEAMS=$at/$ID; D1=$(depth)
  L="sub-folder, a $kind as a $form"; [ "$at" = "$OTHER" ] && L="$L to another file system"
  nested "$STEAMS" $kind $K; WHOLE=$(sum "$STEAMS"); S=workshop
  [ $form = link ] && { S=local; ln -s "$STEAMS" "$LIB/local/$ID"; }
  entered $S $ID $K $kind; MV[$K]=$(item $K); HAS=$(readlink "$LIB/$S/$ID")
  check "$L: in the library" "$(vp $K) $(plays $K $kind)" "$LIB/$S/$ID$([ $kind = video ] && echo /videos/clip.mp4) plays"
  trash $K
  check "$L: its delete takes $([ $form = link ] && echo "the link alone, Steam's folder untouched" || echo "the whole folder")" \
    "$(answer) $([ -e "$LIB/$S/$ID" ] || [ -L "$LIB/$S/$ID" ] && echo left) $(vol $S $ID) $(readlink "$BATCH/$S/$ID") $(is "$(sum "$BATCH/$S/$ID")" "$WHOLE" whole) $([ $form = link ] && is "$(sum "$STEAMS")" "$WHOLE" untouched)" \
    "[]  null $HAS whole $([ $form = link ] && echo untouched)"
  check "$L: …Undo brings it back with its details, and it plays" \
    "$(undo | jq -c '.[:3]') $(readlink "$LIB/$S/$ID") $(is "$(sum "$LIB/$S/$ID")" "$WHOLE" whole) $(vol $S $ID) $(plays $K $kind) $([ -e "$BATCH" ] && echo left) $(depth)" \
    "[true,1,[]] $HAS whole 27 plays  $D1"
  check "$L: a delete without Undo leaves nothing of it in the library$([ $form = link ] && echo ", Steam's folder untouched")" \
    "$(postc /library/delete "${MV[$K]}" | cut -c1-3) $([ -e "$LIB/$S/$ID" ] || [ -L "$LIB/$S/$ID" ] && echo left) $(vol $S $ID) $([ $form = link ] && is "$(sum "$STEAMS")" "$WHOLE" untouched)" \
    "200  null $([ $form = link ] && echo untouched)"
done
# the library got the item again without all of the trashed one's files: those are the only ones, and stay
ID=960000007; OWN=$LIB/workshop/$ID; nested "$OWN" video sub7; entered workshop $ID sub7 video; MV[sub7]=$(item sub7); WHOLE=$(sum "$OWN"); D1=$(depth)
trash sub7; OLD=$BATCH/workshop/$ID
nested "$OWN" video sub7; entered workshop $ID sub7 video; rm "$OWN/videos/more.txt"
stays() { check "sub-folder, the item again $1: the trashed folder and its entry stay, the log says why" \
  "$(undo) $(is "$(sum "$OLD")" "$WHOLE" whole) $([ -f "$OLD.meta.json" ] && echo entry) $(depth) $(grep "undo: workshop/$ID stays" "$LOG" | tail -1 | sed 's/.*trash: //')" \
  "[false,0,[\"sub7\"],[]] whole entry $((D1 + 1)) the library's own copy lacks videos/more.txt"; }
stays "without one of its files"
echo "more than it was" > "$OWN/videos/more.txt"; stays "with another size of one"
rm "$OWN/videos/more.txt"; ln -s "$T/nowhere/more.txt" "$OWN/videos/more.txt"; stays "with a dead link for one"
rm "$OWN/videos/more.txt"; echo more > "$OWN/videos/more.txt"; echo new > "$OWN/new.txt"
check "sub-folder, the item again with every file: it is back with its details, the trashed one stays in the trash" \
  "$(undo) $(cat "$OWN/new.txt") $(vol workshop $ID) $(is "$(sum "$OLD")" "$WHOLE" whole) $(depth)" "[true,1,[],[\"clip.mp4\"]] new 27 whole $D1"
postc /library/delete "${MV[sub7]}" > /dev/null
# added from the Wallpaper Engine folder: the item's own folder is linked, or copied, never the sub-folder
ID=960000008; nested "$WE/$ID" video sub8; WHOLE=$(sum "$WE/$ID")
WESRC=$(api "$U/sources" | jq 'map(.name) | index("Wallpaper Engine (Local)")')
add() { api -m 30 -o "$T/dl.body" -w '%{http_code}' -X POST "$U/download" -d "$(jq -nc --argjson s "$WESRC" --argjson o "$1" --arg i "$ID" --arg p "$WE/$ID/videos/clip.mp4" '{source: $s, apply: false, oneOff: $o, result: {title: "sub8", thumbnailUrl: "", pageUrl: $p, workshopId: $i}}')"; }
check "sub-folder, added from the Wallpaper Engine folder: a link to the item's folder" "$(add false) $(readlink "$LIB/local/$ID")" "200 $WE/$ID"
MV[sub8]=$(item sub8); postc /library/delete "${MV[sub8]}" > /dev/null
check "sub-folder, downloaded without subscribing: a copy of the whole folder" "$(add true) $(is "$(sum "$LIB/workshop/$ID")" "$WHOLE" whole)" "200 whole"
MV[sub8]=$(item sub8); postc /library/delete "${MV[sub8]}" > /dev/null
check "…both deleted, Steam's folder is as it was" "$([ -e "$LIB/local/$ID" ] || [ -e "$LIB/workshop/$ID" ] && echo left) $(is "$(sum "$WE/$ID")" "$WHOLE" untouched) $(depth)" " untouched $D1"
umount "$OTHER"

echo "== the bar: a deleted wallpaper leaves the playlist bars, and no later save puts it back"
body() { local a=(); for k; do a+=("$(vp $k)"); done; printf '%s\n' "${a[@]}" | jq -Rnc '{videoPaths: [inputs]}'; }
save() { curl -s -m 10 -o /dev/null -w '%{http_code}' -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' -H 'X-Liascape-Client: page-1' "$U/playlist/state${2:+?screen=$2}" -d "$1"; }
told() { wc -l < "$T/events.jsonl"; }
# what the pages were told since line $1: each playlist-changed's client and screen
since() { local g=""; for _ in $(seq 1 20); do g=$(tail -n +$(($1 + 1)) "$T/events.jsonl" | jq -c 'select(.type == "playlist-changed") | [.payload.client, .payload.screen]' 2>/dev/null | sort -u | tr '\n' ' '); [ -n "$g" ] && break; sleep 0.1; done; echo "$g"; }
trash1() { trash "$1"; [ "$(item "$1")" = null ] || bad "$1 wasn't deleted: proved nothing"; }
check "the three are in the library, nothing to undo" "$(for k in una unc und; do item $k | jq -r .title; done | tr '\n' ' ')$(depth)" "una unc und 0"
save "$(body una und unc)" > /dev/null; save "$(body und unc)" s1 > /dev/null; sleep 0.3
N=$(told); trash1 und
check "a delete takes it off both bars" "$(inbar)| $(inbar s1)" "una unc | unc "
check "…and tells every page, the one that asked too" "$(since $N)" '[null,"all"] [null,"s1"] '
sleep 0.3; N=$(told)
check "a page that still has it saves its bar: it stays off, the rest as sent" "$(save "$(body unc und una)") $(inbar)" "200 unc una "
check "…and that page is told to read the bar" "$(since $N)" '[null,"all"] '
check "…a screen's own bar the same" "$(save "$(body und unc)" s1) $(inbar s1)" "200 unc "
sleep 0.3; N=$(told); save "$(body una unc)" > /dev/null
check "a save without it names its page, which skips it" "$(since $N)" '["page-1","all"] '
postc /playlist/play "$(jq -nc --argjson b "$(body una und unc)" '{paths: $b.videoPaths}')" > /dev/null
check "a Play that names it saves the bar without it" "$(inbar)" "una unc "
sleep 0.3; N=$(told)
check "Undo puts it back where it was, on both bars" "$(undo) $(inbar)| $(inbar s1)" '[true,1,[],["und.mp4"]] una und unc | und unc '
check "…and tells every page" "$(since $N)" '[null,"all"] [null,"s1"] '
B1=$(batch und); trash1 und; D1=$(depth)
check "deleted again by a page that still shows it: no failure, no Undo step of its own" \
  "$(postc /library/trash "$B1") $(jq -c '[.failed[].title]' "$T/body") $(($(jq .undo.depth "$T/body") - D1))" "200 [] 0"
check "…nothing of it in the trash" "$([ -e "$(jq -r .batch "$T/body")" ] && echo there)" ""
check "…so one Undo brings it back, where it was on both bars" "$(undo) $(item und | jq -r .title) $(inbar)| $(inbar s1)" '[true,1,[],["und.mp4"]] und una und unc | und unc '
trash1 und
check "deleted once more after that Undo, then undone: on both bars again" "$(undo) $(inbar)| $(inbar s1)" '[true,1,[],["und.mp4"]] una und unc | und unc '
save "$(body una)" > /dev/null; trash1 und; save "$(body unc und una)" > /dev/null
check "a playlist loaded after the delete: in the bar without it" "$(inbar)" "unc una "
check "…and Undo puts it where that playlist has it" "$(undo) $(inbar)" '[true,1,[],["und.mp4"]] unc und una '
save "$(body una)" > /dev/null; trash1 unc; trash1 und; save "$(body unc und una)" > /dev/null
check "two deleted before it: neither in the bar" "$(inbar)" "una "
check "…each Undo puts its own back in place" "$(undo) $(inbar)| $(undo) $(inbar)" '[true,1,[],["und.mp4"]] und una | [true,1,[],["unc.mp4"]] unc und una '
postc /playlist/save "$(jq -nc --argjson b "$(body unc und una)" '{name: "named", playlist: $b}')" > /dev/null
save "$(body una)" > /dev/null; trash1 und
check "a saved playlist played by name (the tray's, the switcher's): in the bar without it" "$(postc /playlist/play-named '{"name":"named"}') $(inbar)" "200 unc una "
check "…and Undo puts it where that playlist has it" "$(undo) $(inbar)" '[true,1,[],["und.mp4"]] unc und una '
BADRACE=""
for i in $(seq 1 15); do
  save "$(body una und unc)" > /dev/null; B1=$(batch und); S1=$(body unc und una)
  postc /library/trash "$B1" > /dev/null & P1=$!
  save "$S1" > /dev/null & wait $! $P1
  [ "$(inbar)" = "unc una " ] || BADRACE="$BADRACE$i: $(inbar); "
  api -X POST "$U/library/undo" -d '{}' > /dev/null
done
check "a delete and a save of the bar at once, 15 times: the save's order, without the deleted one" "$BADRACE" ""
save "$(body una und unc)" > /dev/null; trash1 und
postc /library/import "$(jq -nc --arg p "$UN/copy/wall.mp4" '{path: $p, title: "und"}')" > /dev/null
save "$(body una und)" > /dev/null
check "a new wallpaper under the deleted one's name goes on the bar" "$(inbar)" "una und "
sleep 0.3; N=$(told); MV[und]=$(item und)
check "POST /library/delete takes one off the bar too" "$(postc /library/delete "${MV[und]}") $(item und) $(inbar)" "200 null una "
check "…and tells every page" "$(since $N)" '[null,"all"] '

echo "== the bar, after a restart: a saved playlist names a wallpaper deleted before the backend's last start"
loaded() { postc /playlist/load '{"name":"old"}' > /dev/null; jq -r '.videoPaths[] | split("/")[-2]' "$T/body" | tr '\n' ' '; }
MV[und]=$(jq -nc --arg p "$IMP/und/und.mp4" '{videoPath: $p}')
mkdir -p "$T/drive/930000099"; cp "$IMP/v1/v1.mp4" "$T/drive/930000099/v.mp4"; ln -s "$T/drive/930000099" "$LIB/local/930000099"
MV[away]=$(jq -nc --arg p "$LIB/local/930000099/v.mp4" '{videoPath: $p}')
# a whole source on a drive that is away: no folder, no index
MV[offsrc]=$(jq -nc --arg p "$LIB/moewalls/gone/gone.mp4" '{videoPath: $p}')
postc /playlist/save "$(jq -nc --argjson b "$(body una und away offsrc unc)" '{name: "old", playlist: $b}')" > /dev/null
SAVED=$(sha256sum < "$XDG_DATA_HOME/liascape/playlists/old.json")
stopbe; mv "$T/drive" "$T/drive-away"; startbe
[ -L "$LIB/local/930000099" ] && [ ! -e "$LIB/local/930000099" ] && [ ! -e "$LIB/moewalls" ] || bad "nothing is away: proved nothing"
check "it loads without that one; one whose drive is away stays, so does one whose source's folder is" "$(loaded)" "una 930000099 gone unc "
check "…its file is as it was" "$(sha256sum < "$XDG_DATA_HOME/liascape/playlists/old.json")" "$SAVED"
check "…played by name: in the bar without it" "$(postc /playlist/play-named '{"name":"old"}') $(inbar)" "200 una 930000099 gone unc "
cp "$IMP/index.json" "$T/impok"; printf '{"una": {' > "$IMP/index.json"
check "an index that can't be read: nothing is taken for deleted" "$(loaded)" "una und 930000099 gone unc "
cp "$T/impok" "$IMP/index.json"

echo "== clear library: its wallpapers leave the playlist bars, every page is told, no later save puts them back"
listen
OUTV=$(jq -nc --arg p "$OUT/o.mp4" '{videoPath: $p}'); MV[outside]=$OUTV
save "$(body una away unc)" > /dev/null; save "$(body unc outside una)" s1 > /dev/null; sleep 0.3
check "both bars hold them" "$(inbar)| $(inbar s1)" "una 930000099 unc | unc outside una "
trash1 unc; DEP=$(depth); STEAM=$(find "$WE" -type f | wc -l); sleep 1; N=$(told)   # that delete's own events are in
check "POST /library/clear → 200, the library empty" "$(postc /library/clear '{}') $(api "$U/library" | jq length)" "200 0"
check "…they are off both bars, one from outside the library stays" "$(inbar)| $(inbar s1)" "| outside "
check "…every page is told, the one that asked too" "$(since $N)" '[null,"all"] [null,"s1"] '
check "…and to read the library" "$(tail -n +$((N + 1)) "$T/events.jsonl" | grep -c '"library-synced"')" 1
check "…Steam's files are untouched, and a wallpaper deleted before it still has its Undo" "$(find "$WE" -type f | wc -l) $(depth)" "$STEAM $DEP"
sleep 0.3; N=$(told)
check "a page that still has them saves its bar: they stay off" "$(save "$(body una outside away)") $(inbar)" "200 outside "
check "…and that page is told to read the bar" "$(since $N)" '[null,"all"] '
check "…a screen's own bar the same" "$(save "$(body una outside)" s1) $(inbar s1)" "200 outside "
check "the Undo of the delete before it: that one is back, in the library and on the bars" \
  "$(undo) $(api "$U/library" | jq length) $(inbar)| $(inbar s1)" '[true,1,[],["unc.mp4"]] 1 outside unc | unc outside '
sleep 0.3; N=$(told); save "$(body outside)" > /dev/null; sleep 0.3; N=$(told)
check "a clear that takes nothing off All's bar names only the screen's" "$(postc /library/clear '{}') $(since $N)" '200 [null,"s1"] '

echo "== clear library, after a restart: a saved playlist names what was cleared"
stopbe; startbe
check "the library is still empty, the source that was away still has no folder" "$(api "$U/library" | jq length) $([ -e "$LIB/moewalls" ] && echo made)" "0 "
check "it loads without the cleared ones; one whose source is away stays" "$(loaded)" "gone "
check "…played by name: in the bar without them" "$(postc /playlist/play-named '{"name":"old"}') $(inbar)" "200 gone "
# one item can't be deleted (a read-only mount), and a source's folder is there but empty: the mount point of a drive that is away
stopbe
for k in una unc; do mkdir -p "$IMP/$k"; cp "$OUT/o.mp4" "$IMP/$k/$k.mp4"; done
printf '{"una":{"title":"una","volume":41},"unc":{"title":"unc","volume":42}}' > "$IMP/index.json"; printf '{"x": {' > "$IMP/index.json.bad-20260101T000000Z"
mkdir -p "$LIB/moewalls" "$LIB/workshop/bare"; printf '{"x": {' > "$LIB/workshop/index.json"; printf '{"x": {' > "$LIB/workshop/index.json.bad-20260101T000000Z"
stick "$IMP/una"; mount -o remount,ro,bind "$IMP/una" || bad "can't make una read-only: proved nothing"
startbe
check "both are in the library" "$(for k in una unc; do item $k | jq -c '[.title, .volumeOverride]'; done | tr '\n' ' ')" '["una",41] ["unc",42] '
check "a clear that can't delete one: it stays, with its index entry, the other's is gone" \
  "$(postc /library/clear '{}') $(api "$U/library" | jq -c '[.[] | [.title, .volumeOverride]]') $(jq -c 'map_values(.volume)' "$IMP/index.json")" '200 [["una",41]] {"una":41}'
check "…an index set aside stays with it; a source emptied starts a fresh one, its set-aside file gone" \
  "$(ls "$IMP" | grep -c 'index.json.bad-') $(jq -c . "$LIB/workshop/index.json") $(ls "$LIB/workshop" | grep -c 'index.json.bad-')" "1 {} 0"
check "…a source's folder that held nothing gets no index" "$(ls -A "$LIB/moewalls")" ""
stopbe; startbe
check "…after a restart the playlist loads with the one that stayed, and the one that is away" "$(loaded)" "una gone "
umount "$IMP/una"; rmdir "$LIB/moewalls"

kill "$FP" 2>/dev/null
stopbe

echo "== browse download: no wallpaper until it is whole"
# the site: a page naming a video, and the video sent as $T/site.mode says: "hold" (half of it, then nothing until $T/site.go),
# "drop" (half, then the connection closed), "whole", "gone" (a page instead, as 200), "gone-as-mp4" (the page sent as video/mp4),
# "empty"; "thumb": the video whole, its thumbnail held
SITEV=$T/site.mp4; { cat "$LIB/imported/v1/v1.mp4"; head -c 150000 /dev/zero; } > "$SITEV"
python3 -I - "$T/site.port" "$T/site" "$SITEV" "$SRC/lj.jpg" <<'PY' & FP=$!
import http.server, os, sys, time
port_file, ctl, video, jpg = sys.argv[1:5]
V = open(video, "rb").read(); J = open(jpg, "rb").read()
class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def head(self, n, ctype):
        self.send_response(200); self.send_header("Content-Type", ctype); self.send_header("Content-Length", str(n)); self.end_headers()
    def body(self, b, ctype, how):
        self.head(len(b), ctype)
        if how == "whole": self.wfile.write(b); return
        self.wfile.write(b[:len(b) // 2]); self.wfile.flush()
        if how == "drop": return
        for _ in range(1200):
            if os.path.exists(ctl + ".go"): break
            time.sleep(0.05)
        try: self.wfile.write(b[len(b) // 2:])
        except OSError: pass
    def do_GET(self):
        mode = open(ctl + ".mode").read().strip()
        if self.path.startswith("/page"):
            b = f"<html><video><source type='video/mp4' src='http://{self.headers['Host']}/rain.mp4'></video></html>".encode()
            self.body(b, "text/html", "whole")
        elif mode in ("gone", "gone-as-mp4") and self.path == "/rain.mp4":
            self.body(b"\n<!doctype html><title>Not here any more</title>", "text/html" if mode == "gone" else "video/mp4", "whole")
        elif mode == "empty" and self.path == "/rain.mp4": self.body(b"", "video/mp4", "whole")
        elif self.path == "/thumb.jpg": self.body(J, "image/jpeg", "hold" if mode == "thumb" else "whole")
        else: self.body(V, "video/mp4", mode if mode in ("hold", "drop") else "whole")
s = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H); s.daemon_threads = True
open(port_file, "w").write(str(s.server_address[1]))
s.serve_forever()
PY
for _ in $(seq 1 50); do [ -s "$T/site.port" ] && break; sleep 0.1; done
SITE=http://127.0.0.1:$(cat "$T/site.port")
startbe() {
  rm -f "$XDG_CONFIG_HOME/liascape/serve.port"
  (cd /tmp && exec env LIASCAPE_TEST_MEDIA_LOOPBACK=1 "$DOTNET" "$DLL" serve >> "$LOG" 2>&1) & BP=$!
  for _ in $(seq 1 300); do [ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] && break; kill -0 $BP 2>/dev/null || break; sleep 0.1; done
  PORT=$(cat "$XDG_CONFIG_HOME/liascape/serve.port"); U=http://127.0.0.1:$PORT; TOKEN=$(cat "$XDG_CONFIG_HOME/liascape/serve.token")
  for _ in $(seq 1 50); do api -f "$U/health" >/dev/null && break; sleep 0.1; done
}
within() { for _ in $(seq 1 $(($1 * 10))); do "${@:2}" && return 0; sleep 0.1; done; return 1; }
# the download as Browse asks for it, in the background: $CP the request, its status in $T/dl.code once it is answered
download() {
  echo "$1" > "$T/site.mode"; rm -f "$T/site.go" "$T/dl.code"
  curl -s -m 60 -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' -o "$T/dl.body" -w '%{http_code}' -X POST "$U/download" \
    -d "$(jq -nc --argjson s "$SRCNO" --arg u "$SITE" --arg t "${2:-Half Rain}" --arg p "${3:-/page}" '{source: $s, apply: false, result: {title: $t, thumbnailUrl: ($u + "/thumb.jpg"), pageUrl: ($u + $p)}}')" > "$T/dl.code" & CP=$!
}
# some of what is being fetched is on disk, in a file that isn't there otherwise
partly() { [ -n "$(find "$LIB" -type f -newer "$T/mark" -size +"${1:-60}"k)" ]; }
thumb_on() { [ -n "$(find "$LIB" -type f -newer "$T/mark" -name '*.jpg')" ]; }
rains() { api "$U/library" | jq -c '[.[] | select(.videoPath | test("Half Rain|desktophut")) | .title]'; }
# what the library folder holds of it: item folders, and staging folders
left() { echo "$(find "$LIB/desktophut" -mindepth 1 -maxdepth 1 -type d 2>/dev/null | wc -l) $(find "$LIB/.trash" -mindepth 1 -maxdepth 1 -type d \( -name 'download-*' -o -name 'link-*' \) 2>/dev/null | wc -l)"; }
clean() { [ "$(left)" = "0 0" ]; }
wipe() { rm -rf "$LIB/desktophut"; }   # a RED run: what one case left doesn't decide the next
startbe
SRCNO=$(api "$U/sources" | jq 'map(.name | ascii_downcase) | index("desktophut")')
[ -n "$SRCNO" ] && [ "$SRCNO" != null ] || bad "no DesktopHut in /sources (proved nothing)"

touch "$T/mark"; download hold
if within 10 partly; then :; else bad "half the video never reached the disk (proved nothing): $(cat "$T/dl.body" 2>/dev/null)"; fi
check "half of it here: /library lists nothing of it" "$(rains)" "[]"
kill "$CP" 2>/dev/null; wait "$CP" 2>/dev/null
within 5 clean
check "cancelled there: nothing listed, nothing left on disk" "$(rains) $(left)" "[] 0 0"; wipe

download drop; wait "$CP"
check "the connection dropped half-way: the download fails, nothing listed, nothing left" "$(cat "$T/dl.code") $(rains) $(left)" "500 [] 0 0"; wipe

# a site that has the file no more, or won't give it, and says so with a page and no error status
PAGEWHY="The site sent a web page, not the wallpaper's file."
for m in "gone|$PAGEWHY" "gone-as-mp4|$PAGEWHY" "empty|The site sent an empty file."; do
  download "${m%%|*}"; wait "$CP"
  check "a page instead of the video, or nothing (${m%%|*}): the download fails and says why, nothing listed, nothing left" \
    "$(cat "$T/dl.code") $(jq -r .error "$T/dl.body") $(rains) $(left)" "500 ${m#*|} [] 0 0"; wipe
done

# the same card asked for again: a selection of cards with one the library has, or one still downloading, among them
download whole; wait "$CP"; download drop; wait "$CP"
check "asked for again once it is in: answered with the library's item, nothing fetched, still one" \
  "$(cat "$T/dl.code") $(jq -r .videoPath "$T/dl.body") $(rains) $(left)" "200 $LIB/desktophut/Half Rain/Half Rain.mp4 [\"Half Rain\"] 1 0"; wipe
touch "$T/mark"; download hold; C1=$CP; within 10 partly || bad "half the video never reached the disk (proved nothing)"
download hold; sleep 0.5; touch "$T/site.go"; wait "$C1" "$CP"
check "asked for twice at once: both answered, one item" "$(cat "$T/dl.code") $(rains) $(left)" '200 ["Half Rain"] 1 0'; wipe
touch "$T/mark"; download hold; C1=$CP; within 10 partly || bad "half the video never reached the disk (proved nothing)"
download hold; sleep 0.5; kill "$C1"; wait "$C1" 2>/dev/null; touch "$T/site.go"; wait "$CP"
check "asked for twice, the first cancelled: the second brings it" "$(cat "$T/dl.code") $(rains) $(left)" '200 ["Half Rain"] 1 0'; wipe

# a title longer than a file name can be, cut where its files' names still fit; another that starts the same is its own item
LT=$(printf '雨%.0s' $(seq 100)); LT0=${LT:0:81}; LT1="${LT:0:80} (1)"
download whole "${LT}a" "/page?a"; wait "$CP"; CODES=$(cat "$T/dl.code"); download whole "${LT}b" "/page?b"; wait "$CP"
check "a long title: two that start the same are two items, whole, with their pictures and titles" \
  "$CODES $(cat "$T/dl.code") $(for k in "$LT0" "$LT1"; do cmp -s "$SITEV" "$LIB/desktophut/$k/$k.mp4" && [ -s "$LIB/desktophut/$k/$k.jpg" ] && echo whole; done | paste -sd' ') $(jq -c --arg t "$LT" '[.[].title | ltrimstr($t)] | sort' "$LIB/desktophut/index.json") $(left)" \
  '200 200 whole whole ["a","b"] 2 0'; wipe

# an index that can't be read or written (/proc/self/mem: a read of it fails for the namespace's root too): a title the library
# has already and a new one. What was there stays as it was
download whole; wait "$CP"; DH=$LIB/desktophut; HAD=$(cd "$DH/Half Rain" && find . -type f -print0 | sort -z | xargs -0 sha1sum)
mv "$DH/index.json" "$T/index.aside"; ln -s /proc/self/mem "$DH/index.json"
for t in "Half Rain" "No Entry"; do
  download whole "$t" "/page?index"; wait "$CP"
  check "an index that can't be read, \"$t\": the download fails and says why, nothing of it left, what was there untouched" \
    "$(cat "$T/dl.code") $(jq -r '.error | contains("index")' "$T/dl.body") $(left) $([ "$(cd "$DH/Half Rain" && find . -type f -print0 | sort -z | xargs -0 sha1sum)" = "$HAD" ] && echo untouched) $(readlink "$DH/index.json")" \
    "500 true 1 0 untouched /proc/self/mem"
done
rm "$DH/index.json"; mv "$T/index.aside" "$DH/index.json"
download whole "No Entry" "/page?index"; wait "$CP"
check "…readable again: the download asked for again is one item" "$(cat "$T/dl.code") $(left) $(jq -c 'keys' "$DH/index.json")" '200 2 0 ["Half Rain","No Entry"]'; wipe

# a trash batch waiting for its Undo, and a link named like a download's folder to one of the user's: a start deletes neither's files
mkdir -p "$LIB/.trash/0badcafe/imported/kept" "$T/theirs"; echo keep > "$LIB/.trash/0badcafe/imported/kept/kept.mp4"; echo mine > "$T/theirs/mine.mp4"
ln -s "$T/theirs" "$LIB/.trash/download-$(printf 'a%.0s' $(seq 32))"
for how in KILL TERM; do
  touch "$T/mark"; download hold; within 10 partly || bad "SIG$how: half the video never reached the disk (proved nothing)"
  kill -$how "$BP"; wait "$BP" 2>/dev/null; wait "$CP" 2>/dev/null; startbe
  check "SIG$how half-way, a new start: no half file listed" "$(rains)" "[]"
  within 10 clean
  check "…and nothing of it left on disk" "$(left)" "0 0"
  if [ $how = KILL ]; then
    download whole; wait "$CP"
    check "…downloaded again: one item under its own name, whole, with its thumbnail and page" \
      "$(cat "$T/dl.code") $(rains) $(cmp -s "$SITEV" "$LIB/desktophut/Half Rain/Half Rain.mp4" && echo whole || echo half) $(ls "$LIB/desktophut" | grep -v '^index' | paste -sd,) $(item "Half Rain" | jq -c --arg u "$SITE/page" '[.sourceId == $u, .thumbnailPath != null]')" \
      '200 ["Half Rain"] whole Half Rain [true,true]'
    api -o /dev/null -X POST "$U/library/delete" -d "$(item "Half Rain")"
  fi
  wipe
done
touch "$T/mark"; download thumb; within 10 partly 100 || bad "the whole video never reached the disk (proved nothing)"; within 5 thumb_on || bad "the thumbnail never started (proved nothing)"
check "the video whole, its thumbnail still coming: not listed yet" "$(rains)" "[]"
kill -KILL "$BP"; wait "$BP" 2>/dev/null; wait "$CP" 2>/dev/null; startbe; within 10 clean
check "SIGKILL there, a new start: nothing listed, nothing left" "$(rains) $(left)" "[] 0 0"; wipe
# an import from a pasted link, cut off: its folder in the trash goes too
echo hold > "$T/site.mode"; rm -f "$T/site.go"; touch "$T/mark"
api -o /dev/null -X POST "$U/library/import-link" -d "$(jq -nc --arg u "$SITE/rain.mp4" '{url: $u}')" & CP=$!
within 10 partly || bad "the link's half never reached the disk (proved nothing)"
kill -KILL "$BP"; wait "$BP" 2>/dev/null; wait "$CP" 2>/dev/null; startbe; within 10 clean
check "SIGKILL during a link's import, a new start: nothing listed, nothing left" "$(item rain) $(left)" "null 0 0"
# a network gone mid-body: the connection stays open and nothing more comes
stopbe; export LIASCAPE_DOWNLOAD_STALL_MS=1500; startbe
download hold; within 15 test -s "$T/dl.code"
check "the site sends no more half-way: the download ends by itself, says why, nothing listed, nothing left" \
  "$(cat "$T/dl.code") $(jq -c .error "$T/dl.body" 2>/dev/null) $(rains) $(left)" '500 "The server stopped sending the file." [] 0 0'
kill "$CP" 2>/dev/null; wait "$CP" 2>/dev/null; stopbe; unset LIASCAPE_DOWNLOAD_STALL_MS; startbe; wipe
check "the starts left the trash's batch and what the link leads to alone" "$(cat "$LIB/.trash/0badcafe/imported/kept/kept.mp4") $(cat "$T/theirs/mine.mp4")" "keep mine"
kill "$FP" 2>/dev/null

echo "== workshop copy: one the backend died in is cleared at the next start"
# a FIFO in a sub-folder (copied after the folder's own files) holds the copy half-way
WC=$WE/950000001; mkdir -p "$WC/sub"; vid "$WC/v.mp4"; printf '{"type":"video","file":"v.mp4","title":"Half Copy"}' > "$WC/project.json"; mkfifo "$WC/sub/hold.bin"
KC=$WE/950000002; cp -r "$WC" "$KC"; sed -i 's/Half Copy/Half Keep/' "$KC/project.json"; ln -s "$KC" "$LIB/local/950000002"
jq -c '. + {"950000002": {"title": "Half Keep", "workshopId": "950000002"}}' "$LIB/local/index.json" > "$T/lidx" && mv "$T/lidx" "$LIB/local/index.json"
wsums() { (cd "$WE" && find 950000001 950000002 -printf '%y %p %s %T@\n' | sort; sha1sum 95000000[12]/v.mp4 95000000[12]/project.json) | sha1sum; }
WSUM=$(wsums)
# what no start may clear: folders that may hold an item's only copy, an Undo's batch, names that only start the same
A32=$(printf 'b%.0s' $(seq 32)); STAY="keep-0badcaf1 relink-0badcaf1 redl-0badcaf1 redl-old-0badcaf1 0badcaf1 copy-0badcaf1 copy-$A32-old copy-${A32}b"
for d in $STAY; do mkdir -p "$LIB/.trash/$d"; echo "$d" > "$LIB/.trash/$d/only.txt"; done
ln -s "$T/theirs" "$LIB/.trash/copy-$A32"
stay() { for d in $STAY; do [ "$(cat "$LIB/.trash/$d/only.txt" 2>/dev/null)" = "$d" ] || echo "$d is gone"; done; }
# the folders in the trash that are neither these nor there before the section
kinds() { ls "$LIB/.trash" | sort; }
WAS=$(kinds | grep -vx "copy-$A32")
# the folder's own file is in the copy, the sub-folder the copy waits in too (a copied file keeps its write time, a folder doesn't)
halfway() { local d; d=$(find "$LIB/.trash" -mindepth 2 -maxdepth 2 -type d -name sub -newer "$T/mark"); [ -n "$d" ] && [ -s "$(dirname "$d")/v.mp4" ]; }
new() { comm -13 <(echo "$WAS") <(kinds) | paste -sd,; }
settled() { [ -z "$(new)" ]; }
WESRC=$(api "$U/sources" | jq 'map(.name) | index("Wallpaper Engine (Local)")')
oneoff() { api -m 30 -o "$T/dl.body" -w '%{http_code}' -X POST "$U/download" -d "$(jq -nc --argjson s "$WESRC" --arg p "$WC/v.mp4" '{source: $s, apply: false, oneOff: true, result: {title: "Half Copy", thumbnailUrl: "", pageUrl: $p, workshopId: "950000001"}}')"; }
keep() { api -m 30 -o "$T/dl.body" -w '%{http_code}' -X POST "$U/workshop/unsubscribe-keep" -d '{"workshopId":"950000002"}'; }
for how in oneoff keep; do
  touch "$T/mark"; sleep 0.05; $how > /dev/null & CP=$!
  within 10 halfway || bad "$how: the copy never got half-way (proved nothing): $(cat "$T/dl.body" 2>/dev/null)"
  kill -KILL "$BP"; wait "$BP" 2>/dev/null; wait "$CP" 2>/dev/null; startbe; within 10 settled
  check "$how killed half-way, a new start: the half copy is gone, every other folder of the trash is there" "$(new) $(stay)" " "
  check "…the library's item and Steam's files are as they were" "$([ -e "$LIB/workshop/950000001" ] && echo landed) $(readlink "$LIB/local/950000002") $([ "$(wsums)" = "$WSUM" ] && echo unchanged)" " $KC unchanged"
done
check "a link named like a copy is unlinked, what it leads to untouched" "$([ -L "$LIB/.trash/copy-$A32" ] && echo there) $(cat "$T/theirs/mine.mp4")" " mine"
rm "$WC/sub/hold.bin" "$KC/sub/hold.bin"
check "done again: both are the library's own, whole, nothing left in the trash" \
  "$(oneoff) $(keep) $(cmp "$WC/v.mp4" "$LIB/workshop/950000001/v.mp4" && echo whole) $([ ! -L "$LIB/local/950000002" ] && cmp "$KC/v.mp4" "$LIB/local/950000002/v.mp4" && echo whole) $(new)" "200 200 whole whole "
# an index that can't be read: a download that makes an item takes it back, one of an item that is there leaves it; Steam's
# folder is never touched
IW=$WE/950000003; cp -r "$WC" "$IW"; ISUM=$(cd "$IW" && find . -type f -print0 | sort -z | xargs -0 sha1sum)
there() { api -m 30 -o "$T/dl.body" -w '%{http_code} ' -X POST "$U/download" -d "$(jq -nc --argjson s "$WESRC" --arg p "$WE/$1/v.mp4" --arg w "$1" --argjson o "$2" '{source: $s, apply: false, oneOff: $o, result: {title: "No Entry", thumbnailUrl: "", pageUrl: $p, workshopId: $w}}')"; jq -r '.error | contains("index")' "$T/dl.body"; }
for s in local workshop; do mv "$LIB/$s/index.json" "$T/index.$s"; ln -s /proc/self/mem "$LIB/$s/index.json"; done
check "an index that can't be read: a new link, a new copy and one there already all fail and say why" "$(there 950000003 false) $(there 950000003 true) $(there 950000001 true)" "500 true 500 true 500 true"
check "…no link, copy or staging folder left, the one that was there and Steam's files untouched" \
  "$(ls -d "$LIB/local/950000003" "$LIB/workshop/950000003" 2>/dev/null | wc -l) $(new) $(cmp "$WC/v.mp4" "$LIB/workshop/950000001/v.mp4" && echo whole) $([ "$(cd "$IW" && find . -type f -print0 | sort -z | xargs -0 sha1sum)" = "$ISUM" ] && echo untouched)" "0  whole untouched"
for s in local workshop; do rm "$LIB/$s/index.json"; mv "$T/index.$s" "$LIB/$s/index.json"; done
stopbe

echo "RESULT pass=$PASS fail=$FAIL"
[ $FAIL = 0 ]
