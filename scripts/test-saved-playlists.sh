#!/usr/bin/env bash
# Hermetic test of deleting and renaming a saved playlist (src/backend/Helpers/PlaylistService.cs, AppOps.DeletePlaylist /
# RenamePlaylist / Undo, ServerHost /playlist/delete, /playlist/rename):
#  delete:   POST /playlist/delete {name} takes it off /playlist/names into the library's trash (never deleted), one Undo
#            step; POST /library/undo answers kind "playlist" and brings it back byte for byte; an unknown name → 404
#  rename:   POST /playlist/rename {name, newName} moves it (its own Name field follows, the rest as saved, no temp file
#            left) and answers the name it is saved under; a name another playlist has → 409 {error} with both as they
#            were; an unknown one → 404; an empty new name → 400; the same name → 200, nothing changed
#  bar:      the playlist bar saved as it follows a rename (the bar's name, the tray's playlist name) and, after a delete,
#            is an unsaved playlist (no name); the Undo of that delete names the bar again; a bar saved as another one
#            is left alone
#  screens:  every bar saved as the playlist follows, each screen's own (playlist_state.<id>.json) and All's: two screens on
#            one playlist and a third on another, a rename, a delete and its Undo; the third untouched, the items and settings
#            as they were; the same with All's bar and one screen's; an unplugged screen's; a screen that loaded another
#            playlist between the delete and its Undo keeps that one
#  reused:   the Undo of a delete whose name was saved again since brings it back under a free name, the new one untouched
#  switcher: the quick switcher's pick naming a playlist renamed since its list was read goes to the new name; one
#            deleted since answers why (409) and leaves the bar as it was
#  restore:  a restore names the playlist the bar was saved as (the bar's name, above); after a backend restart the
#            renamed playlist and the bar's name are still there
#  session:  the playlist last played (settings.json LastSession, a screen's Session) holds what its bar holds after an edit:
#            what a restore replays
#  moves:    each rename, delete and Undo of one is logged for the player (playlist-moves.json: the resume point's key, old →
#            new, a rising seq), here with none running; a refused or empty rename logs nothing, and the log outlives the
#            backend; one move per rename, whatever the number of screens on the playlist (the player keeps a point for each
#            under the one key). What the player does with it: scripts/test-liascape-player-adapter.sh (LIASCAPE_IT_ONLY=rename)
#  late:     a bar saved with a name from before a rename or a delete (a page's save on its way, a second page) gets the name the
#            playlist has now, none for a deleted one; an older name never leads to a new playlist saved under one between
#  races:    this script is the other liascape process: it holds a state file's lock (FileLock's flock on <file>.lock) and
#            changes the file while a request waits for it. A rename, a delete, an Undo and a partial save of the bar keep that
#            change, and so do a wallpaper's delete and its Undo; a rename, a save, a delete and an Undo of a saved playlist wait for it; a second rename, or the Undo,
#            waits for the operation before it. No step is timed: a request that doesn't wait is given 0.5 s to show it
#  missed:   the bar's list edited while the player is away and the app closed: the next app, or `liascape restore`, gives the
#            edit to the rotation that holds what the bar held before (Helpers/MissedEdits.cs, playlist-missed.json), whichever
#            way the player left, app after app, on every bar, across a rename; any other rotation keeps its items; a Play, a
#            wallpaper and a stop end the wait; nothing is written while the player takes the edits. A python stand-in answers
#            on the player's socket. With a real player: scripts/test-liascape-player-adapter.sh § "screens: playlist settings
#            saved while the player restarts"
#  picked:   a wallpaper picked in place of the playlist while the player is away, the bar edited before or after it and the app
#            closed: the next app, `liascape restore` or a volume key ends the playlist, puts the pick on and leaves no edit
#            waiting; an edit alone, or a Play since the pick, keeps the playlist and gives it the edit; on All and on a screen
#  trash:    a deleted playlist in the trash's list (GET /library/trash `playlists`, Settings' dialog) and back from it by
#            /library/trash/restore {playlists: [batch]}: after a restart, byte for byte, the bars that still hold its wallpapers,
#            the tray and the resume point as after an Undo; its name saved again refuses it with both as they are; several of
#            one name; the Undo steps and the list agree, over two processes too; with a wallpaper in one request; one that can't
#            be read is listed with why and hides no other; a name that isn't a deleted playlist's folder → 400
#  kept:     the session a Play left stays: an edit of the bar made before it and still being saved (LIASCAPE_TEST_SESSION_HOLD)
#            doesn't put its own list there, and a saved playlist that is refused writes neither the session nor the bar
# Runs in its own network namespace (`unshare -rnm` + `scripts/test-netns.sh`), a temp HOME + XDG dirs and a private backend
# whose player is an `exit 1` stub, or § missed's stand-in (nothing plays: the rotation's side is the UI matrix's plDelete / plRename cells, and per
# screen test-liascape-player-adapter.sh § "screens: a saved playlist renamed and deleted").
# Never touches ~/.local/share/liascape or ~/.config/liascape; everything it started is stopped on exit.
#
# Usage: scripts/test-saved-playlists.sh [--no-build]   LIASCAPE_BACKEND_DLL=<dll>: another backend build (a RED run).
#   LIASCAPE_KEEP_TMP=1 keeps the temp folder; a failed run keeps only its logs and prints where (last line).
# Needs: dotnet (or DOTNET=…), unshare + ip (iproute2), curl, jq, sha256sum, flock, python3.
# Last line `RESULT pass=N fail=M`, exit 0 = pass.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"   # lp_tmp_done: the temp folder goes on exit; LIASCAPE_KEEP_TMP=1 keeps it
if [ -z "${LIASCAPE_SAVEDPL_T:-}" ]; then
  . "$ROOT/scripts/test-lock.sh" # one heavy test run at a time on this machine
  BUILD=1; [ "${1:-}" = "--no-build" ] && BUILD=0
  DOTNET=${DOTNET:-$(command -v dotnet || true)}
  [ -n "$DOTNET" ] || { echo "dotnet not found — set DOTNET=/path/to/dotnet"; exit 2; }
  for t in unshare ip curl jq timeout sha256sum flock python3; do command -v $t >/dev/null || { echo "missing: $t"; exit 2; }; done
  DLL=${LIASCAPE_BACKEND_DLL:-$ROOT/src/backend/bin/Debug/net10.0/liascape-backend.dll}
  if [ $BUILD = 1 ] && [ -z "${LIASCAPE_BACKEND_DLL:-}" ]; then
    "$DOTNET" build "$ROOT/src/backend" -nologo -v q 2>&1 | grep -E " error |Build succeeded" | sort -u
    [ ${PIPESTATUS[0]} = 0 ] || { echo "dotnet build failed"; exit 2; }
  fi
  [ -f "$DLL" ] || { echo "not built: $DLL (drop --no-build)"; exit 2; }
  T=$(lp_tmp_make liascape-savedpl)
  mkdir -p "$T/backend"; cp -a "$(dirname "$DLL")/." "$T/backend/" || { echo "ABORT: can't copy the backend build"; exit 2; }
  cleanup() { rc=$?; trap - EXIT INT TERM HUP; lp_tmp_done "$T" liascape-savedpl- "$rc"; }
  trap cleanup EXIT
  trap 'exit 130' INT TERM HUP
  export DOTNET LIASCAPE_SAVEDPL_T=$T
  timeout -k 10 900 unshare -rnm bash "$ROOT/scripts/test-netns.sh" "$T" bash "${BASH_SOURCE[0]}"
  exit $?
fi

T=$LIASCAPE_SAVEDPL_T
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
mkdir -p "$T/bin"; printf '#!/bin/sh\nexit 1\n' > "$T/bin/liascape-player"; chmod +x "$T/bin/liascape-player"
export LIASCAPE_PLAYER_BIN=$T/bin/liascape-player
PASS=0; FAIL=0
ok() { echo "PASS  $1"; PASS=$((PASS + 1)); }
bad() { echo "FAIL  $1"; FAIL=$((FAIL + 1)); }
check() { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1 — got $2, want $3"; fi; }

D=$XDG_DATA_HOME/liascape; P=$D/playlists; C=$XDG_CONFIG_HOME/liascape
cat > "$C/settings.json" <<EOF
{"AutoAddWeWallpapersToLibrary":false,"NoAudio":true,"ShowTrayIcon":false}
EOF
# § screens: three with a playlist of their own and one back on All (s4); with no player none is connected
screens_own() { jq -n '{Screens: [range(1; 5) | {Id: "s\(.)", Name: "Screen \(.)", Connector: "VIRTUAL-\(.)", Follow: (. == 4)}], NextId: 5}' > "$C/screens.json"; }
screens_own
mkdir -p "$D/library/imported/a" "$D/library/imported/b"
head -c 4096 /dev/urandom > "$D/library/imported/a/a.mp4"; head -c 4096 /dev/urandom > "$D/library/imported/b/b.mp4"
A=$D/library/imported/a/a.mp4 B=$D/library/imported/b/b.mp4

LOG=$T/backend.log
startbe() {
  rm -f "$C/serve.port"
  (cd /tmp && exec "$DOTNET" "$DLL" serve >> "$LOG" 2>&1) & BP=$!
  for _ in $(seq 1 300); do [ -s "$C/serve.port" ] && break; kill -0 $BP 2>/dev/null || break; sleep 0.1; done
  [ -s "$C/serve.port" ] || { bad "backend didn't start"; tail -15 "$LOG"; exit 1; }
  PORT=$(cat "$C/serve.port"); U=http://127.0.0.1:$PORT
  TOKEN=$(cat "$C/serve.token")
  for _ in $(seq 1 50); do curl -sf -m 2 -H "X-Liascape-Token: $TOKEN" "$U/health" >/dev/null && break; sleep 0.1; done
}
get() { curl -s -m 10 -H "X-Liascape-Token: $TOKEN" "$U$1"; }
post() { curl -s -m 30 -o "$T/body" -w '%{http_code}\n' -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' -X POST --data "$2" "$U$1"; }
names() { get /playlist/names | jq -c .; }
depth() { get /library/undo-depth | jq -r '.depth'; }
save() { post /playlist/save "{\"name\":\"$1\",\"playlist\":{\"videoPaths\":$2,\"name\":\"$1\"}}" >/dev/null; }
sum() { sha256sum < "$P/$1.json" 2>/dev/null | cut -d' ' -f1; }
barname() { jq -r '.Name // .name // ""' "$C/playlist_state.json" 2>/dev/null; }
trayname() { get /tray | jq -r '.playlist.name // ""'; }
tmpfiles() { find "$P" -maxdepth 1 -name '.*.tmp' | wc -l; }

startbe

echo "== delete"
save Alpha "[\"$A\"]"; save Beta "[\"$B\"]"
S_ALPHA=$(sum Alpha)
d0=$(depth)
check "POST /playlist/delete → 200" "$(post /playlist/delete '{"name":"Alpha"}')" "200"
check "…gone from /playlist/names" "$(names)" '["Beta"]'
check "…its file out of the playlists folder" "$([ -e "$P/Alpha.json" ] && echo there || echo gone)" "gone"
check "…kept in the library's trash, not deleted" "$(grep -rl --include='*.json' "$A" "$D/library/.trash" 2>/dev/null | wc -l)" "1"
check "…one Undo step" "$(depth)" "$((d0 + 1))"
check "an unknown name → 404" "$(post /playlist/delete '{"name":"Nope"}')" "404"
check "Undo → 200" "$(post /library/undo '')" "200"
check "…answers kind playlist and its name" "$(jq -c '[.ok, .kind, .count, .title]' "$T/body" 2>/dev/null)" '[true,"playlist",1,"Alpha"]'
check "…Alpha listed again" "$(names)" '["Alpha","Beta"]'
check "…byte for byte as it was" "$(sum Alpha)" "$S_ALPHA"
check "…its Undo step used" "$(depth)" "$d0"
# both answers carry the Undo stack they left (the page shows its Undo button from them)
check "…its answer carries the stack after it" "$(jq -c .undo "$T/body")" "$(get /library/undo-depth | jq -c .)"
v0=$(get /library/undo-depth | jq -r .version)
post /playlist/delete '{"name":"Alpha"}' >/dev/null
check "a delete's answer names it and carries the stack after it" "$(jq -c '[.name, .undo]' "$T/body")" "[\"Alpha\",$(get /library/undo-depth | jq -c .)]"
check "…a step more, its version newer" "$(jq -c --argjson d "$d0" --argjson v "$v0" '[.undo.depth == $d + 1, .undo.version > $v]' "$T/body")" "[true,true]"
post /library/undo '' >/dev/null

echo "== rename"
S_BETA=$(sum Beta)
check "POST /playlist/rename → 200" "$(post /playlist/rename '{"name":"Alpha","newName":"Gamma"}')" "200"
check "…answers the name it is saved under" "$(jq -r '.name' "$T/body" 2>/dev/null)" "Gamma"
check "…listed under the new name only" "$(names)" '["Beta","Gamma"]'
check "…its items as saved, its own name the new one" "$(jq -c '[.VideoPaths, .Name]' "$P/Gamma.json" 2>/dev/null)" "[[\"$A\"],\"Gamma\"]"
check "…no temp file left" "$(tmpfiles)" "0"
S_GAMMA=$(sum Gamma)
check "a name another playlist has → 409" "$(post /playlist/rename '{"name":"Gamma","newName":"Beta"}')" "409"
check "…with why" "$(jq -r '.error | length > 0' "$T/body" 2>/dev/null)" "true"
check "…both as they were" "$(sum Gamma) $(sum Beta) $(names)" "$S_GAMMA $S_BETA [\"Beta\",\"Gamma\"]"
check "an unknown name → 404" "$(post /playlist/rename '{"name":"Nope","newName":"Other"}')" "404"
check "an empty new name → 400" "$(post /playlist/rename '{"name":"Gamma","newName":"  "}')" "400"
check "a name longer than a file name can be → 500 with why" "$(post /playlist/rename "{\"name\":\"Gamma\",\"newName\":\"$(printf 'x%.0s' $(seq 1 300))\"}") $(jq -r '.error | length > 0' "$T/body" 2>/dev/null)" "500 true"
check "…it and the others as they were, no temp file" "$(sum Gamma) $(names) $(tmpfiles)" "$S_GAMMA [\"Beta\",\"Gamma\"] 0"
save playlist "[\"$A\"]"
check "an empty name names none: delete → 404" "$(post /playlist/delete '{"name":""}') $(names)" '404 ["Beta","Gamma","playlist"]'
rm -f "$P/playlist.json"
check "the same name → 200, nothing changed" "$(post /playlist/rename '{"name":"Gamma","newName":"Gamma"}') $(sum Gamma)" "200 $S_GAMMA"

echo "== bar"
post /playlist/state "{\"videoPaths\":[\"$A\"],\"name\":\"Gamma\"}" >/dev/null
check "the bar saved as Gamma (set-up)" "$(barname) $(trayname)" "Gamma Gamma"
post /playlist/rename '{"name":"Gamma","newName":"Delta"}' >/dev/null
check "a rename of the bar's playlist: the bar's name follows" "$(barname)" "Delta"
check "…and the tray's" "$(trayname)" "Delta"
check "…the bar's items as they were" "$(jq -c '.VideoPaths' "$C/playlist_state.json")" "[\"$A\"]"
post /playlist/rename '{"name":"Beta","newName":"Epsilon"}' >/dev/null
check "a rename of another playlist leaves the bar's name alone" "$(barname)" "Delta"
post /playlist/delete '{"name":"Delta"}' >/dev/null
check "a delete of the bar's playlist: the bar is unsaved" "$(barname)" ""
check "…and the tray says so" "$(trayname)" ""
check "…the bar's items stay" "$(jq -c '.VideoPaths' "$C/playlist_state.json")" "[\"$A\"]"
post /library/undo '' >/dev/null
check "the Undo of that delete names the bar again" "$(barname) $(trayname) $(names)" 'Delta Delta ["Delta","Epsilon"]'

echo "== screens"
bar() { jq -r '.Name // "" | if . == "" then "-" else . end' "$C/playlist_state$1.json" 2>/dev/null; }
bars() { echo "$(bar .s1) $(bar .s2) $(bar .s3) $(bar .s4) $(bar "")"; }   # the three screens', the one on All's, All's
rest() { jq -cS 'del(.Name)' "$C"/playlist_state*.json | sha256sum; }      # every bar but its name
setbar() { post "/playlist/state?screen=$1" "{\"videoPaths\":$2,\"settings\":{\"intervalSeconds\":$3,\"overrideGlobalSettings\":true},\"name\":\"$4\"}" >/dev/null; }
save Pair "[\"$A\",\"$B\"]"; save Solo "[\"$B\"]"
setbar s1 "[\"$A\",\"$B\"]" 61 Pair; setbar s2 "[\"$B\",\"$A\"]" 62 Pair; setbar s3 "[\"$B\"]" 63 Solo; setbar s4 "[\"$A\"]" 64 Pair
check "two screens on Pair, a third on Solo, one back on All last on Pair, All on Delta (set-up)" "$(bars)" "Pair Pair Solo Pair Delta"
R0=$(rest)
post /playlist/rename '{"name":"Pair","newName":"Duo"}' >/dev/null
check "a rename: every screen's bar saved as it follows, the third's and All's don't" "$(bars)" "Duo Duo Solo Duo Delta"
check "…their items and settings as they were" "$(rest)" "$R0"
check "…and the tray still names All's" "$(trayname)" "Delta"
post /playlist/delete '{"name":"Duo"}' >/dev/null
check "a delete: those bars are unsaved" "$(bars)" "- - Solo - Delta"
check "…one Undo step for all of them" "$(jq -r .undo.depth "$T/body")" "1"
post /library/undo '' >/dev/null
check "its Undo names each of them again" "$(bars)" "Duo Duo Solo Duo Delta"
check "…items and settings as they were all along" "$(rest)" "$R0"
post /playlist/delete '{"name":"Duo"}' >/dev/null; setbar s2 "[\"$B\"]" 62 Solo; post /library/undo '' >/dev/null
check "a screen that loaded another playlist before the Undo keeps it" "$(bars)" "Duo Solo Solo Duo Delta"
# All's shared bar and a screen's own saved as one playlist
post /playlist/rename '{"name":"Solo","newName":"Mono"}' >/dev/null; setbar s1 "[\"$A\"]" 61 Delta
check "All and a screen on Delta (set-up)" "$(bars)" "Delta Mono Mono Duo Delta"
post /playlist/rename '{"name":"Delta","newName":"Shared"}' >/dev/null
check "a rename: both follow, the tray too" "$(bars) $(trayname)" "Shared Mono Mono Duo Shared Shared"
post /playlist/delete '{"name":"Shared"}' >/dev/null
check "a delete: both unsaved, the tray too" "$(bars) $(trayname)" "- Mono Mono Duo - "
post /library/undo '' >/dev/null
check "its Undo names both again" "$(bars) $(trayname)" "Shared Mono Mono Duo Shared Shared"
post /playlist/rename '{"name":"Shared","newName":"Delta"}' >/dev/null
rm -f "$P/Duo.json" "$P/Mono.json"
check "the playlists as the next section wants them" "$(names) $(barname) $(depth)" '["Delta","Epsilon"] Delta 0'

echo "== reused"
S_DELTA=$(sum Delta)
post /playlist/delete '{"name":"Delta"}' >/dev/null
save Delta "[\"$B\"]"
S_NEW=$(sum Delta)
post /library/undo '' >/dev/null
check "the Undo of a delete whose name was taken since → ok, under a free name" "$(jq -c '[.ok, .kind]' "$T/body" 2>/dev/null) $(jq -r '.title' "$T/body")" '[true,"playlist"] Delta (2)'
check "…the new Delta untouched" "$(sum Delta)" "$S_NEW"
check "…the old one back as Delta (2), as it was but its name" "$(jq -c '[.VideoPaths, .Name]' "$P/Delta (2).json" 2>/dev/null)" "[[\"$A\"],\"Delta (2)\"]"
check "…all three listed" "$(names)" '["Delta","Delta (2)","Epsilon"]'
# the refused rename has no Undo step: an Undo after it undoes the step before it (none left here)
post /playlist/rename '{"name":"Delta","newName":"Epsilon"}' >/dev/null
check "a rename to a taken name → 409" "$(jq -r '.error' "$T/body" 2>/dev/null)" 'Another playlist is called "Epsilon". Pick another name.'
check "a refused rename adds no Undo step" "$(depth)" "0"

# a saved file that isn't JSON (damaged by hand) deletes and comes back like any other, and never blocks the steps under it
echo 'not json' > "$P/Broken.json"
post /playlist/delete '{"name":"Broken"}' >/dev/null; save Broken "[\"$B\"]"; post /library/undo '' >/dev/null
check "an unreadable playlist's delete undone beside a new one of its name" "$(jq -c '[.ok, .title]' "$T/body" 2>/dev/null) $(cat "$P/Broken (2).json" 2>/dev/null)" '[true,"Broken (2)"] not json'
post /playlist/delete '{"name":"Broken"}' >/dev/null; rm -rf "$D"/library/.trash/pl-*
post /library/undo '' >/dev/null
check "an Undo whose file is gone from the trash says so and drops its step" "$(jq -c '[.ok, (.message | length > 0)]' "$T/body" 2>/dev/null) $(depth)" "[false,true] 0"
rm -f "$P"/Broken*.json

echo "== switcher"
save Zeta "[\"$A\",\"$B\"]"
post /playlist/state "{\"videoPaths\":[\"$B\"],\"name\":\"Epsilon\"}" >/dev/null
BAR0=$(jq -cS . "$C/playlist_state.json")
post /playlist/rename '{"name":"Zeta","newName":"Eta"}' >/dev/null
# picked <old name> <new name>: the pick's answer and the playlist it put in the bar, from another bar (Epsilon); while the
# old name is still saved the pick plays that one and proves nothing
picked() {
  local code
  [ ! -e "$P/$1.json" ] && [ -e "$P/$2.json" ] || { echo "the rename never happened, proved nothing"; return; }
  code=$(post /switcher/pick "{\"path\":\"$A\",\"playlist\":\"$1\"}"); echo "$code $(barname)"
}
check "a pick naming a playlist renamed since plays it under its new name" "$(picked Zeta Eta)" "200 Eta"
post /playlist/state "$BAR0" >/dev/null
post /playlist/rename '{"name":"Eta","newName":"Iota"}' >/dev/null
check "…renamed twice since: its newest name" "$(picked Zeta Iota)" "200 Iota"
post /playlist/rename '{"name":"Iota","newName":"Eta"}' >/dev/null
post /playlist/state "{\"videoPaths\":[\"$A\",\"$B\"],\"name\":\"Eta\"}" >/dev/null
check "…and when it is the bar's own" "$(picked Zeta Eta)" "200 Eta"
post /playlist/state "$BAR0" >/dev/null
# the old name saved again is a playlist of its own: deleted, a pick of it never plays the renamed one
save Zeta "[\"$A\"]"; post /playlist/delete '{"name":"Zeta"}' >/dev/null
check "a pick naming a deleted playlist whose name was once another's → 409" "$(post /switcher/pick "{\"path\":\"$A\",\"playlist\":\"Zeta\"}") $(jq -r '.error' "$T/body")" '409 no playlist named "Zeta"'
post /playlist/delete '{"name":"Eta"}' >/dev/null
check "a pick naming a playlist deleted since → 409" "$(post /switcher/pick "{\"path\":\"$A\",\"playlist\":\"Eta\"}")" "409"
check "…with why" "$(jq -r '.error | test("Eta")' "$T/body" 2>/dev/null)" "true"
check "…the bar as it was" "$(jq -cS . "$C/playlist_state.json")" "$BAR0"

echo "== restore"
post /playlist/rename '{"name":"Epsilon","newName":"Theta"}' >/dev/null
stopbe; startbe
check "after a restart the renamed playlist is listed and the bar is saved as it" "$(names) $(barname)" '["Delta","Delta (2)","Theta"] Theta'
check "…and the tray says so" "$(trayname)" "Theta"

echo "== session"
stopbe
SETS0=$(cat "$C/settings.json") SCR0=$(cat "$C/screens.json") BAR0=$(cat "$C/playlist_state.json") BARS1=$(cat "$C/playlist_state.s1.json")
sess() { jq -c '.LastSession | [.Playlist, .Paths]' "$C/settings.json"; }
sess1() { jq -c '.Screens[] | select(.Id == "s1") | .Session | [.Playlist, .Paths]' "$C/screens.json"; }
played() { jq "$1 = {Playlist: $2, Paths: [\"$A\", \"$B\"]}" "$3" > "$T/j" && cp "$T/j" "$3"; }   # as a Play leaves it
played .LastSession true "$C/settings.json"; played '(.Screens[] | select(.Id == "s1") | .Session)' true "$C/screens.json"
startbe
post /playlist/state "{\"videoPaths\":[\"$B\",\"$A\"],\"name\":\"\"}" >/dev/null
check "the playlist last played follows a reorder of its bar" "$(sess)" "[true,[\"$B\",\"$A\"]]"
post /playlist/state "{\"videoPaths\":[\"$B\"],\"name\":\"\"}" >/dev/null
check "…and an item taken out of it: a restore doesn't bring it back" "$(sess)" "[true,[\"$B\"]]"
check "…a screen's own is left alone" "$(sess1)" "[true,[\"$A\",\"$B\"]]"
setbar s1 "[\"$A\"]" 61 ""
check "a screen's own playlist follows its own bar" "$(sess1) $(sess)" "[true,[\"$A\"]] [true,[\"$B\"]]"
post /playlist/state '{"videoPaths":[],"name":""}' >/dev/null
check "an emptied bar leaves it" "$(sess)" "[true,[\"$B\"]]"
stopbe; played .LastSession false "$C/settings.json"; startbe
post /playlist/state "{\"videoPaths\":[\"$A\"],\"name\":\"\"}" >/dev/null
check "a single wallpaper's session is no playlist's: a bar edit leaves it" "$(sess)" "[false,[\"$A\",\"$B\"]]"
stopbe
printf '%s\n' "$SETS0" > "$C/settings.json"; printf '%s\n' "$SCR0" > "$C/screens.json"
printf '%s\n' "$BAR0" > "$C/playlist_state.json"; printf '%s\n' "$BARS1" > "$C/playlist_state.s1.json"
startbe

echo "== moves"
# the moves logged since the $1th, a trashed playlist's own key shortened
M=$D/playlist-moves.json
nmoves() { jq length "$M" 2>/dev/null || echo 0; }
moves() { jq -c --argjson n "$1" '.[$n:] | map([.from, .to] | map(sub("^trash:pl-.*"; "trash")))' "$M" 2>/dev/null; }
save Mu "[\"$A\"]"
setbar s1 "[\"$A\"]" 61 Mu; setbar s2 "[\"$A\"]" 62 Mu; setbar s3 "[\"$B\"]" 63 Theta   # two screens on it, a third on All's
m0=$(nmoves)
post /playlist/rename '{"name":"Mu","newName":"Nu"}' >/dev/null
post /playlist/rename '{"name":"Nu","newName":"Nu"}' >/dev/null
post /playlist/rename '{"name":"Nu","newName":"Delta"}' >/dev/null
post /playlist/rename '{"name":"Nu","newName":"X/i"}' >/dev/null
check "renames are logged by the names they are saved under, a refused or an empty one isn't" "$(moves "$m0")" '[["name:Mu","name:Nu"],["name:Nu","name:Xi"]]'
check "…one move each, and both screens' bars follow, the third's and All's don't" "$(bar .s1) $(bar .s2) $(bar .s3) $(barname)" "Xi Xi Theta Theta"
m1=$(nmoves)
post /playlist/delete '{"name":"Xi"}' >/dev/null; save Xi "[\"$B\"]"; post /library/undo '' >/dev/null
check "a delete sets the point aside, its Undo as another name gives it back" "$(moves "$m1")" '[["name:Xi","trash"],["trash","name:Xi (2)"]]'
check "…the same key both times" "$(jq -r --argjson n "$m1" '.[$n].to == .[$n + 1].from' "$M" 2>/dev/null)" "true"
check "the seq rises" "$(jq '[.[].seq] | . == (sort | unique)' "$M" 2>/dev/null)" "true"
S_M=$(sha256sum < "$M" 2>/dev/null)
stopbe; startbe
check "the log outlives the backend" "$(sha256sum < "$M" 2>/dev/null)" "$S_M"

echo "== late"
late() { post /playlist/state "{\"videoPaths\":[\"$B\"],\"name\":\"$1\"}" >/dev/null; echo "[$(barname)]"; }   # a bar saved as $1 → its name then
save Kappa "[\"$A\"]"
post /playlist/state "{\"videoPaths\":[\"$A\"],\"name\":\"Kappa\"}" >/dev/null
post /playlist/rename '{"name":"Kappa","newName":"Lambda"}' >/dev/null
check "a bar saved with the old name after a rename has the new one" "$(late Kappa)" "[Lambda]"
check "…its items the save's" "$(jq -c .VideoPaths "$C/playlist_state.json")" "[\"$B\"]"
setbar s1 "[\"$B\"]" 61 Kappa
check "…a screen's own bar too" "$(bar .s1)" "Lambda"
post /playlist/delete '{"name":"Lambda"}' >/dev/null
check "after its delete a bar saved with its name, or the older one, is unsaved" "$(late Lambda) $(late Kappa)" "[] []"
save Lambda "[\"$A\"]"
check "a new playlist of that name: a bar saved as it has it, the older name still leads nowhere" "$(late Lambda) $(late Kappa)" "[Lambda] []"
post /library/undo '' >/dev/null
check "the deleted one back under a free name: the older name leads to it" "$(late Kappa) $(late Lambda)" "[Lambda (2)] [Lambda]"
check "a name no playlist ever had stays" "$(late Nowhere)" "[Nowhere]"
save One "[\"$A\",\"$B\"]"
post /playlist/rename '{"name":"One","newName":"Two"}' >/dev/null; post /playlist/rename '{"name":"Two","newName":"Three"}' >/dev/null
save Two "[\"$A\"]"
check "renamed twice, a new playlist saved under the name between: a pick of the first name plays the renamed one" "$(picked One Three)" "200 Three"
post /playlist/delete '{"name":"Three"}' >/dev/null
check "…and once that is deleted, none" "$(post /switcher/pick "{\"path\":\"$A\",\"playlist\":\"One\"}")" "409"

echo "== races"
SB=$C/playlist_state.json
declare -A BG
hold() { exec 9>>"$1.lock"; flock -w 5 9 || bad "$(basename "$1").lock never came free — proved nothing"; }   # as FileLock.Hold in another process
letgo() { flock -u 9; exec 9>&-; }
soon() { local i; for i in $(seq 1 50); do "$@" && return 0; sleep 0.01; done; return 1; }
# bgpost <key> <route> <body>: sent, not waited for; its body and code in $T/bg.<key>, $T/code.<key>
bgpost() {
  rm -f "$T/code.$1" "$T/bg.$1"
  curl -s -m 30 -o "$T/bg.$1" -w '%{http_code}' -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' -X POST --data "$3" "$U$2" > "$T/code.$1" 9>&- & BG[$1]=$!
}
answered() { [ -s "$T/code.$1" ]; }
gone() { [ ! -e "$1" ]; }
moved() { ! cmp -s "$SB" "$T/bar0"; }
always() { true; }
# edit <file> <jq> <copy>: the other process's write, whole like AtomicFile's, made from what it read when it took the lock
edit() { jq "$2" "$3" > "$T/edit" && mv "$T/edit" "$1"; }
# meanwhile <route> <body> <jq> <command...>: the request waits at All's bar (the command holds once it got that far) while
# the other process changes it → the bar's name, items and the field only the other process knows
meanwhile() {
  hold "$SB"; cp "$SB" "$T/bar0"
  bgpost m "$1" "$2"
  soon "${@:4}" || bad "$1 never got to the bar — proved nothing"
  soon moved
  edit "$SB" "$3" "$T/bar0"
  letgo; wait "${BG[m]}"
  jq -c '[.Name, .VideoPaths, .Other]' "$SB"
}
save Rho "[\"$A\"]"
setrho() { post /playlist/state "{\"videoPaths\":[\"$A\"],\"name\":\"$1\"}" >/dev/null; }
setrho Rho
check "a rename while another process edits the bar: the new name, the edit kept, nothing else written" \
  "$(meanwhile /playlist/rename '{"name":"Rho","newName":"Sigma"}' ".VideoPaths = [\"$B\"] | .Other = 1" test -e "$P/Sigma.json")" "[\"Sigma\",[\"$B\"],1]"
check "a delete meanwhile: unsaved, the edit kept" \
  "$(meanwhile /playlist/delete '{"name":"Sigma"}' ".VideoPaths = [\"$A\"] | .Other = 2" gone "$P/Sigma.json")" "[null,[\"$A\"],2]"
check "its Undo meanwhile: named again, the edit kept" \
  "$(meanwhile /library/undo '' ".VideoPaths = [\"$B\"] | .Other = 3" test -e "$P/Sigma.json")" "[\"Sigma\",[\"$B\"],3]"
check "a rename while another playlist is loaded into the bar: that one's name stays" \
  "$(meanwhile /playlist/rename '{"name":"Sigma","newName":"Tau"}' '.Name = "Theta" | .Other = 4' test -e "$P/Tau.json" | jq -c '[.[0], .[2]]')" '["Theta",4]'
check "a save of the bar's name alone meanwhile: the edit kept" \
  "$(meanwhile /playlist/state '{"name":"Tau"}' ".VideoPaths = [\"$A\"]" always | jq -c '.[:2]')" "[\"Tau\",[\"$A\"]]"

# the first one waits at the bar, its file moved already: the second must not begin
m2=$(nmoves)
hold "$SB"
bgpost r1 /playlist/rename '{"name":"Tau","newName":"Upsilon"}'
soon test -e "$P/Upsilon.json" || bad "the first rename never began — proved nothing"
bgpost r2 /playlist/rename '{"name":"Upsilon","newName":"Phi"}'
soon test -e "$P/Phi.json" && early=yes || early=no
letgo; wait "${BG[r1]}" "${BG[r2]}"
check "a second rename waits for the first one's bars" "$early $(cat "$T/code.r1" "$T/code.r2")" "no 200200"
check "…the bar on the last name, the moves in their order" "$(barname) $(moves "$m2")" 'Phi [["name:Tau","name:Upsilon"],["name:Upsilon","name:Phi"]]'
d1=$(depth)
hold "$SB"
bgpost r1 /playlist/delete '{"name":"Phi"}'
soon gone "$P/Phi.json" || bad "the delete never began — proved nothing"
bgpost r2 /library/undo ''
soon answered r2 && early=yes || early=no
letgo; wait "${BG[r1]}" "${BG[r2]}"
check "an Undo waits for the delete to be through" "$early $(jq -c '[.ok, .title]' "$T/bg.r2")" 'no [true,"Phi"]'
check "…the playlist back, the bar named again, its step used" "$([ -e "$P/Phi.json" ] && echo back) $(barname) $(depth)" "back Phi $d1"

post /playlist/state "{\"videoPaths\":[\"$A\",\"$B\"],\"name\":\"Phi\"}" >/dev/null
check "a wallpaper's delete while the bar is edited: off the bar, the edit kept" \
  "$(meanwhile /library/trash "{\"items\":[{\"videoPath\":\"$A\",\"title\":\"a\"}]}" '.VideoPaths += ["/x/c.mp4"]' gone "$A" | jq -c '.[:2]')" "[\"Phi\",[\"$B\",\"/x/c.mp4\"]]"
check "its Undo meanwhile: back where it was, the edit kept" \
  "$(meanwhile /library/undo '' '.VideoPaths += ["/x/d.mp4"]' test -e "$A" | jq -c '.[:2]')" "[\"Phi\",[\"$A\",\"$B\",\"/x/c.mp4\",\"/x/d.mp4\"]]"

# the saved playlists' own lock
hold "$P"; cp "$P/Phi.json" "$T/phi0"
bgpost r1 /playlist/rename '{"name":"Phi","newName":"Chi"}'
soon test -e "$P/Chi.json"
edit "$P/Phi.json" ".VideoPaths = [\"$B\"]" "$T/phi0"
letgo; wait "${BG[r1]}"
check "a rename while another process saves the playlist: the save is what moves, no old one left" \
  "$(jq -c .VideoPaths "$P/Chi.json") $([ -e "$P/Phi.json" ] && echo left || echo gone)" "[\"$B\"] gone"
# waits <route> <body>: whether the request leaves Chi.json alone (its sum, none when it isn't there) while the lock is held, then its code
waits() {
  local s0 early=waited
  s0=$(sum Chi); changed() { [ "$(sum Chi)" != "$s0" ] || answered w; }
  hold "$P"; bgpost w "$1" "$2"; soon changed && early="didn't wait"
  letgo; wait "${BG[w]}"; echo "$early $(cat "$T/code.w")"
}
check "a save waits for it" "$(waits /playlist/save "{\"name\":\"Chi\",\"playlist\":{\"videoPaths\":[\"$A\"],\"name\":\"Chi\"}}") $(jq -c .VideoPaths "$P/Chi.json")" "waited 200 [\"$A\"]"
check "a delete waits for it" "$(waits /playlist/delete '{"name":"Chi"}') $([ -e "$P/Chi.json" ] && echo there || echo gone)" "waited 200 gone"
check "its Undo waits for it" "$(waits /library/undo '') $([ -e "$P/Chi.json" ] && echo back || echo gone)" "waited 200 back"
echo "== trash"
# another liascape process on the same library, with a config of its own
start2() {
  mkdir -p "$T/cfg2/liascape"; cp "$C/settings.json" "$T/cfg2/liascape/"; rm -f "$T/cfg2/liascape/serve.port"
  (cd /tmp && exec env XDG_CONFIG_HOME="$T/cfg2" "$DOTNET" "$DLL" serve >> "$T/backend2.log" 2>&1) & BP2=$!
  for _ in $(seq 1 300); do [ -s "$T/cfg2/liascape/serve.port" ] && break; sleep 0.1; done
  U2=http://127.0.0.1:$(cat "$T/cfg2/liascape/serve.port"); TK2=$(cat "$T/cfg2/liascape/serve.token")
  for _ in $(seq 1 50); do curl -sf -m 2 -H "X-Liascape-Token: $TK2" "$U2/health" >/dev/null && break; sleep 0.1; done
}
on2() { ( U=$U2 TOKEN=$TK2; "$@" ); }   # a helper asked of the other process
TR=$D/library/.trash
listed() { get /library/trash | jq -c '[.playlists[]?.name]'; }
prow() { get /library/trash | jq -c --arg n "$1" '[.playlists[]? | select(.name == $n)][0]'; }
restorepl() { # NAME… → the code; every deleted playlist of these names, the answer in $T/body
  post /library/trash/restore "$(get /library/trash | jq -c '{playlists: [.playlists[]? | select(.name as $t | $ARGS.positional | index($t)) | .batch]}' --args "$@")"; }
saidpl() { jq -c '[[.restoredPlaylists[]?.name], [.failedPlaylists[]?.name]]' "$T/body" 2>/dev/null; }
del() { post /playlist/delete "{\"name\":\"$1\"}" >/dev/null; }
trashsum() { (cd "$TR" && find . -type f -print0 | sort -z | xargs -0 -r sha256sum) | sha256sum; }
rm -rf "$TR"/pl-*; stopbe; startbe
S3='{"overrideGlobalSettings":true,"rotationIntervalSeconds":77}'
post /playlist/save "{\"name\":\"Night\",\"playlist\":{\"videoPaths\":[\"$B\",\"$A\",\"/gone/x.mp4\"],\"name\":\"Night\",\"settings\":$S3}}" >/dev/null
S_NIGHT=$(sum Night); post /playlist/state "{\"videoPaths\":[\"$B\",\"$A\"],\"name\":\"Night\"}" >/dev/null
setbar s1 "[\"$A\"]" 61 Night; setbar s2 "[\"$B\"]" 62 Night; setbar s3 "[\"$B\"]" 63 Theta
del Night
check "a deleted playlist is listed with its name, wallpapers and when" \
  "$(prow Night | jq -c --arg d "$(date -u +%Y-%m-%d)" '[.name, .count, (.deletedAt[0:10] >= "2026" and (.deletedAt | length) > 10), .blocked, (.batch | test("^pl-[0-9a-f]{8}$"))]')" '["Night",3,true,null,true]'
setbar s2 "[\"/x/other.mp4\"]" 62 ""
stopbe; startbe
check "after a restart too, with nothing to undo" "$(listed) $(depth)" '["Night"] 0'
check "restored" "$(restorepl Night) $(saidpl)" '200 [["Night"],[]]'
check "…byte for byte: its order, its own settings, a wallpaper that is gone" "$(sum Night)" "$S_NIGHT"
check "…saved and listed, out of the trash, its folder gone" "$(names | jq -c 'index("Night") != null') $(listed) $(ls -d "$TR"/pl-* 2>/dev/null | wc -l)" "true [] 0"
check "…All's bar and the screen's that still hold its wallpapers are it again; another list's, another playlist's aren't" "$(barname) $(bar .s1) [$(bar .s2)] $(bar .s3)" "Night Night [-] Theta"
check "…the tray says so" "$(trayname)" "Night"
check "…its resume point back under its name" "$(moves -2)" '[["name:Night","trash"],["trash","name:Night"]]'

del Night; save Night "[\"$A\"]"; NEW=$(sum Night); BEFORE=$(trashsum)
check "its name saved again: the list says which has it" "$(prow Night | jq -c '.blocked | contains("\"Night\"")')" "true"
check "…a restore leaves both as they are" "$(restorepl Night) $(saidpl) $(jq -r '.failedPlaylists[0].gone, (.failedPlaylists[0].reason | contains("\"Night\""))' "$T/body" | xargs) $(sum Night) $(trashsum)" "200 [[],[\"Night\"]] false true $NEW $BEFORE"
check "…and its Undo step" "$(depth)" "1"
del Night
check "several deleted of one name are several entries, the newest first" "$(get /library/trash | jq -c '[.playlists[]? | [.name, .count]]')" '[["Night",1],["Night",3]]'
ONE=$(get /library/trash | jq -r '.playlists[-1].batch // "none"')
check "…the older one back, the other stays" "$(post /library/trash/restore "{\"playlists\":[\"$ONE\"]}") $(sum Night) $(get /library/trash | jq -c '[.playlists[]?.count]')" "200 $S_NIGHT [1]"
check "…its Undo step went with it" "$(depth)" "1"
check "a second restore of it: gone, no failure of its own" "$(post /library/trash/restore "{\"playlists\":[\"$ONE\"]}") $(jq -c '[.failedPlaylists[]?.gone]' "$T/body")" "200 [true]"
post /library/undo '' >/dev/null
check "the Undo of the other brings it under a free name, and it leaves the list" "$(jq -r .title "$T/body") $(sum "Night (2)" | grep -c .) $(listed) $(depth)" "Night (2) 1 [] 0"
rm -f "$P/Night (2).json"

BP2=""; start2; trap 'stopbe; kill "$BP2" 2>/dev/null' EXIT
del Night
check "another process lists it" "$(on2 listed)" '["Night"]'
on2 restorepl Night >/dev/null
check "…and restores it" "$(saidpl) $(sum Night) $(listed)" "[[\"Night\"],[]] $S_NIGHT []"
post /library/undo '' >/dev/null
check "an Undo here of the one restored there: said, the step goes, nothing doubled" "$(jq -c '[.ok, .kind, (.message | contains("Night") and (contains("/") | not))]' "$T/body") $(depth) $(names | jq -c '[.[] | select(startswith("Night"))]')" '[false,"playlist",true] 0 ["Night"]'
del Night; post /library/undo '' >/dev/null
check "one an Undo brought back is in no process's list" "$(listed) $(on2 listed)" "[] []"
del Night; b=$(get /library/trash | jq -r '.playlists[0].batch // "none"'); pids=""
for i in 1 2 3 4 5; do
  curl -s -m 15 -o "$T/once.a$i" -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' -X POST --data "{\"playlists\":[\"$b\"]}" "$U/library/trash/restore" & pids+=" $!"
  curl -s -m 15 -o "$T/once.b$i" -H "X-Liascape-Token: $TK2" -H 'Content-Type: application/json' -X POST --data "{\"playlists\":[\"$b\"]}" "$U2/library/trash/restore" & pids+=" $!"
done; wait $pids
check "ten restores at once from two processes: back once" "$(cat "$T"/once.[ab]* | jq -sc '[([.[].restoredPlaylists[]?] | length), ([.[].failedPlaylists[]? | select(.gone)] | length)]') $(sum Night) $(names | jq -c '[.[] | select(startswith("Night"))]')" "[1,9] $S_NIGHT [\"Night\"]"
# a restore by the other process while the delete here still waits at the bar
post /playlist/state "{\"videoPaths\":[\"$B\"],\"name\":\"Night\"}" >/dev/null; d2=$(depth)
hold "$SB"; bgpost r1 /playlist/delete '{"name":"Night"}'
soon gone "$P/Night.json" || bad "the delete never began — proved nothing"
b=$(on2 get /library/trash | jq -r '.playlists[0].batch // "none"')
curl -s -m 15 -o "$T/mid" -H "X-Liascape-Token: $TK2" -H 'Content-Type: application/json' -X POST --data "{\"playlists\":[\"$b\"]}" "$U2/library/trash/restore" 9>&- & MID=$!
soon test -e "$P/Night.json" && early=yes || early=no
letgo; wait "${BG[r1]}" $MID
check "a restore there during a delete here waits for its end" "$early $(jq -c '[.restoredPlaylists[]?.name]' "$T/mid") $(sum Night)" "no [\"Night\"] $S_NIGHT"
kill "$BP2" 2>/dev/null; wait "$BP2" 2>/dev/null; trap 'stopbe' EXIT

# a wallpaper and the playlist it was on, both deleted, back in one request: in either order of the deletes
both() { post /library/trash/restore "$(get /library/trash | jq -c '{items: [.items[] | {batch, source, key}], playlists: [.playlists[]?.batch]}')" >/dev/null; }
delA() { post /library/trash "{\"items\":[{\"videoPath\":\"$A\",\"title\":\"a\"}]}" >/dev/null; }
post /playlist/state "{\"videoPaths\":[\"$A\",\"$B\"],\"name\":\"Night\"}" >/dev/null
delA; del Night; both
check "the wallpaper deleted first, then the playlist: both back, the bar as it was" "$(jq -c '[.Name, .VideoPaths]' "$SB") $(listed)" "[\"Night\",[\"$A\",\"$B\"]] []"
del Night; delA; both
check "the playlist first, then the wallpaper: the same" "$(jq -c '[.Name, .VideoPaths]' "$SB") $(listed)" "[\"Night\",[\"$A\",\"$B\"]] []"

del Night; ok1=$(ls -d "$TR"/pl-*); mkdir -p "$TR/pl-0badcafe" "$TR/pl-0badcaf1" "$TR/pl-0badcaf2" "$T/theirs"
echo '{"VideoPa' > "$TR/pl-0badcafe/playlist.json"
echo "{\"VideoPaths\":[\"$A\"],\"Name\":\"Older\"}" > "$TR/pl-0badcaf1/playlist.json"; echo '{"Na' > "$TR/pl-0badcaf1/deleted.json"
echo '{}' > "$T/theirs/playlist.json"; ln -s "$T/theirs" "$TR/pl-0badcaf3"
check "one that can't be read is listed with why, one with no record by the name it holds, an empty folder and a link not" \
  "$(get /library/trash | jq -c '[.playlists[]? | [.batch[0:11], .name, .count, (.blocked != null)]] | map(select(.[0] | startswith("pl-0badcaf"))) | sort')" '[["pl-0badcaf1","Older",1,false],["pl-0badcafe","Unnamed playlist",0,true]]'
check "…and the good one still is" "$(prow Night | jq -c '[.count, .blocked]')" "[3,null]"
BEFORE=$(trashsum)
check "a restore of the unreadable one: refused with why, it stays" "$(post /library/trash/restore '{"playlists":["pl-0badcafe"]}') $(jq -c '[.failedPlaylists[]? | [.gone, (.reason | length > 0)]]' "$T/body") $(trashsum)" "200 [[false,true]] $BEFORE"
refuse() { check "$1 → 400" "$(post /library/trash/restore "$2")" "400"; }
refuse "a path as a playlist" '{"playlists":["../../playlists"]}'
refuse "a path behind a good name" '{"playlists":["pl-0badcaf1/../pl-0badcafe"]}'
refuse "a wallpapers' batch as a playlist" '{"playlists":["deadbeef"]}'
refuse "a name with a line end" '{"playlists":["pl-0badcaf1\n"]}'
refuse "no name" '{"playlists":[null]}'
refuse "one bad name among good ones" "{\"playlists\":[\"$(basename "$ok1")\",\"..\"]}"
refuse "a bad playlist among good wallpapers" '{"items":[{"batch":"deadbeef","source":"imported","key":"x"}],"playlists":["/etc"]}'
check "nothing moved" "$(trashsum) $([ -e "$P/Night.json" ] && echo there || echo gone)" "$BEFORE gone"
check "a link as a deleted playlist leads nowhere" "$(post /library/trash/restore '{"playlists":["pl-0badcaf3"]}') $(jq -c '[.failedPlaylists[]?.gone]' "$T/body") $([ -e "$T/theirs/playlist.json" ] && echo there)" "200 [true] there"
restorepl Older Night >/dev/null
check "both back in one request, the unreadable one still there" "$(saidpl | jq -c '.[0] | sort') $(sum Night) $(jq -c .VideoPaths "$P/Older.json") $(listed)" "[\"Night\",\"Older\"] $S_NIGHT [\"$A\"] [\"Unnamed playlist\"]"

check "no request gave up on a lock and wrote without it" "$(grep -c 'FileLock:.*writing unlocked' "$LOG")" "0"

echo "== missed"
# A stand-in for the player, on its socket: it answers what the backend asks, holds programs (their key and items, in a file
# each process reads as it starts, its snapshot) and writes down every request. Nothing plays
cat > "$T/player.py" <<'PY'
import json, os, socket, sys, threading
sock, snap, log = sys.argv[1:]
progs = json.load(open(snap)); out = open(log, "a", buffering=1); gate = threading.Lock()
OUTPUTS = [{"name": "VIRTUAL-1", "group": "s1", "enabled": True}, {"name": "VIRTUAL-2", "group": "s2", "enabled": True},
           {"name": "VIRTUAL-3", "group": "s3", "enabled": True}, {"name": "VIRTUAL-4", "group": "all", "enabled": True}]
shows = {}  # what a switch put on an output (its connector -> a path): shown at once
def graph():
    g = {}
    for i, (c, p) in enumerate(shows.items()): g["lay:%s:main" % c] = {"kind": "layer", "content": "src%d" % i}; g["src%d" % i] = {"kind": "video", "path": p}
    return g
def save():
    with open(snap + ".tmp", "w") as f: json.dump(progs, f)
    os.replace(snap + ".tmp", snap)
def answer(cmd, a):
    path = a.get("path") or ""
    pid, _, prop = path.partition(".")
    if cmd == "hello": return {"pid": os.getpid(), "capabilities": []}
    if cmd == "state": return {"programs": [{"id": p} for p in progs], "outputs": OUTPUTS, "transitions": [], "graph": graph()}
    if cmd == "create": progs[a["id"]] = dict(a["props"]); return {}
    if cmd == "destroy": return {} if progs.pop(a["id"], None) else None
    if cmd == "stop": progs.clear(); shows.clear(); return {}
    if cmd == "transition":
        shows.update({o["name"]: a["to"]["path"] for o in OUTPUTS if a["outputs"] in ("out:*", "outs:" + o["group"])})
        return {"corr": "tr-2"}
    if cmd == "set" and path.startswith("out:") and prop == "group":
        for o in OUTPUTS:
            if "out:" + o["name"] == pid: o["group"] = a["value"]
        return {}
    if cmd == "program.play": return {"corr": "tr-1", "path": progs[a["id"]]["items"][0]["path"]}
    if cmd == "program.rekey" and "moves" in a:
        for m in a["moves"]:
            for p in progs.values():
                if p["key"] == m["from"]: p["key"] = m["to"]
        return {"applied": 0}
    if cmd == "program.rekey": progs[a["id"]]["key"] = a["key"]; return {}
    if pid.startswith("prog:"):
        if pid not in progs: return None
        if cmd == "get": return {"value": progs[pid].get(prop)}
        if cmd == "set": progs[pid][prop] = a["value"]; return {}
    return {"value": None} if cmd == "get" else {}
def serve(c):
    try:
        for line in c.makefile("r"):
            r = json.loads(line); a = r.get("args") or {}
            with gate:
                res = answer(r["cmd"], a); out.write(json.dumps([r["cmd"], a["outputs"] + " " + os.path.basename(a["to"]["path"]) if r["cmd"] == "transition" else a.get("path") or a.get("id") or ""]) + "\n"); save()
            c.sendall((json.dumps({"id": r["id"], "ok": True, "result": res} if res is not None else
                {"id": r["id"], "ok": False, "error": {"code": "no_such_node", "message": "no such node"}}) + "\n").encode())
    except (OSError, ValueError): pass
if os.path.exists(sock): os.remove(sock)
s = socket.socket(socket.AF_UNIX); s.bind(sock); s.listen(32)
while True: threading.Thread(target=serve, args=(s.accept()[0],), daemon=True).start()
PY
SOCK=$H/rt/liascape/liascape-player.sock; SNAP=$T/snap.json; PLOG=$T/player.log; MF=$D/playlist-missed.json; PP=""
Cc=/x/c.mp4; Dd=/x/d.mp4
mkdir -p "$(dirname "$SOCK")"
player_up() { : > "$PLOG"; python3 "$T/player.py" "$SOCK" "$SNAP" "$PLOG" & PP=$!; for _ in $(seq 1 100); do [ -S "$SOCK" ] && return; sleep 0.05; done; bad "the stand-in player didn't start"; }
player_gone() { kill "$PP" 2>/dev/null; wait "$PP" 2>/dev/null; PP=""; [ "${1:-}" = crash ] || rm -f "$SOCK"; }   # a crash leaves its socket file
trap 'stopbe; player_gone' EXIT
# program <id> <key> <item>...: that program alone (more: programs) in the snapshot
program() { jq -n --arg id "$1" --arg k "$2" '{($id): {key: $k, items: [$ARGS.positional[] | {path: ., props: {}, skip: false}], defaults: {}}}' --args "${@:3}"; }
list() { jq -nc '$ARGS.positional' --args "$@"; }
edit_bar() { post "/playlist/state${E_ON:+?screen=$E_ON}" "{\"videoPaths\":$(list "$@")}" >/dev/null; }
name_bar() { post "/playlist/state${E_ON:+?screen=$E_ON}" "{\"videoPaths\":$(list "${@:2}"),\"name\":\"$1\",\"settings\":{\"overrideGlobalSettings\":false}}" >/dev/null; }
held() { jq -r --arg id "${1:-prog:main}" '.[$id] | if . then "\(.key): \([.items[].path | split("/")[-1][0:1]] | join(" "))" else "none" end' "$SNAP"; }
waits_for() { jq -c '[to_entries[] | "\(.key) \(.value.was | length)"] | join(", ")' "$MF" 2>/dev/null || echo none; }   # which bars have an edit waiting, and how many lists
until_is() { local i; for i in $(seq 1 "$1"); do [ "$("${@:3}")" = "$2" ] && break; sleep 0.1; done; "${@:3}"; }
compared() { grep -q '"prog:.*\.while_parked"' "$PLOG" && echo yes || echo no; }   # an app compared a rotation with what is saved; its list comes last
# the app opens with the player there (it must be seen comparing) and has sent what it will
next_app() { player_up; startbe; [ "$(until_is 100 yes compared)" = yes ] || bad "the next app never compared the rotation, proved nothing"; sleep 0.7; }
disturbed() { grep -cE '^\["(create|destroy|transition|stop|program\.play|program\.next)"' "$PLOG"; }
# a fresh start: nothing waits, the bar holds [a, b] with no name, the player [a, b] under the key "bar"; no session is saved
# (a wallpaper there would say it replaced the playlist) and the screens are as at the start (a Play on All made every one follow)
fresh() { stopbe; player_gone; rm -f "$MF"; screens_own; edit "$C/settings.json" 'del(.LastSession)' "$C/settings.json"; jq -n --argjson l "$(list "$A" "$B")" '{VideoPaths: $l, Name: ""}' > "$C/playlist_state.json"; program prog:main bar "$A" "$B" > "$SNAP"; }

for gone in "" crash; do
  fresh; next_app
  check "the app opened with the rotation there: nothing sent (${gone:-upgrade})" "$(held) $(waits_for)" "bar: a b none"
  [ -n "$gone" ] || { edit_bar "$B" "$A"; check "an edit with the player there: taken, nothing written down" "$(until_is 30 "bar: b a" held) $(waits_for)" "bar: b a none"; edit_bar "$A" "$B"; until_is 30 "bar: a b" held >/dev/null; }
  player_gone $gone; edit_bar "$Cc"; edit_bar "$B" "$Cc"; stopbe
  check "edited while the player is away, the app closed: the player as it was" "$(held)" "bar: a b"
  next_app
  check "…the next app gives it the edit, last one first" "$(until_is 30 "bar: b c" held)" "bar: b c"
  check "…and no switch" "$(disturbed)" "0"
done
check "…what it was goes once the player has kept the edit for a while" "$(sleep 13; until_is 60 none waits_for)" "none"

fresh; startbe; edit_bar "$B" "$Cc"; stopbe; startbe; edit_bar "$Cc" "$Dd"; stopbe
next_app; check "edited in one app, then in another, no player for either" "$(until_is 30 "bar: c d" held)" "bar: c d"

fresh; startbe; edit_bar "$B" "$Cc"; stopbe; player_up
"$DOTNET" "$DLL" restore >> "$LOG" 2>&1
check "liascape restore gives it the edit" "$(until_is 30 "bar: b c" held) $(disturbed)" "bar: b c 0"

# this app's own Play, then the same
fresh; echo '{}' > "$SNAP"; player_up; startbe
check "a Play (set-up)" "$(post /playlist/play "{\"paths\":$(list "$A" "$B"),\"settings\":{\"overrideGlobalSettings\":false}}") $(until_is 50 "bar: a b" held)" "200 bar: a b"
player_gone; edit_bar "$B" "$A"; stopbe; next_app
check "the list of the app's own Play, edited while the player is away" "$(until_is 30 "bar: b a" held) $(disturbed)" "bar: b a 0"

# it took the edit, crashed before it wrote it down, the app closed
fresh; startbe; edit_bar "$B" "$Cc"; cp "$SNAP" "$T/snap0"; player_up
check "the player back, it takes the edit (set-up)" "$(until_is 100 "bar: b c" held)" "bar: b c"
player_gone crash; stopbe; cp "$T/snap0" "$SNAP"; next_app
check "…crashed before its snapshot, the app closed: it gets it again" "$(until_is 30 "bar: b c" held)" "bar: b c"

# a screen's own bar beside All's
fresh; jq -s add <(program prog:main bar "$A" "$B") <(program prog:s1 bar:s1 "$B" "$A") > "$T/two"; mv "$T/two" "$SNAP"
jq -n --argjson l "$(list "$B" "$A")" '{VideoPaths: $l, Name: ""}' > "$C/playlist_state.s1.json"
startbe; edit_bar "$B" "$Cc"; E_ON=s1 edit_bar "$Dd"; stopbe; next_app
check "All's list and a screen's own, each its own edit" "$(until_is 30 "bar: b c" held), $(until_is 30 "bar:s1: d" held prog:s1)" "bar: b c, bar:s1: d"

# a rename, a delete of its playlist
for how in rename delete; do
  pl=Omega-$how   # a name each: every player process gets the whole log of moves
  fresh; program prog:main "name:$pl" "$A" "$B" > "$SNAP"; startbe
  save $pl "$(list "$A" "$B")"; name_bar $pl "$A" "$B"; rm -f "$MF"; edit_bar "$B" "$Cc"
  want="bar: b c"; [ $how = rename ] && want="name:Psi: b c"
  if [ $how = rename ]; then post /playlist/rename '{"name":"Omega-rename","newName":"Psi"}' >/dev/null; else post /playlist/delete '{"name":"Omega-delete"}' >/dev/null; fi
  stopbe; next_app
  check "edited, then its playlist's $how" "$(until_is 30 "$want" held)" "$want"
done; rm -f "$P/Psi.json"

echo "-- not the bar's"
other() { # $1 = what, $2 = the player's program by then, $3 = the key and list it must keep
  fresh; startbe; edit_bar "$B" "$Cc"; stopbe
  [ "$(waits_for)" != none ] || bad "$1: nothing waited, proved nothing"
  echo "$2" > "$SNAP"; next_app
  check "$1 keeps its items, what waited goes" "$(held) $(until_is 20 none waits_for)" "$3 none"
}
other "another list under the bar (a session replayed)" "$(program prog:main bar "$A" "$Dd")" "bar: a d"
other "the same list as another playlist's" "$(program prog:main name:Other "$A" "$B")" "name:Other: a b"
fresh; startbe; edit_bar "$B" "$Cc"; edit_bar; stopbe; next_app
check "the bar emptied: the rotation plays on, what waited goes" "$(held) $(until_is 20 none waits_for)" "bar: a b none"
# what ends the wait: the player comes back on the very list the edit was made from, as a rotation of its own
ends() { # $1 = what, $2... = the command
  fresh; startbe; edit_bar "$B" "$Cc"
  [ "$(waits_for)" != none ] || bad "$1: nothing waited, proved nothing"
  "${@:2}" >/dev/null; check "$1: nothing waits any more" "$(until_is 30 none waits_for)" "none"
}
ends "a Play" post /playlist/play "{\"paths\":$(list "$A" "$B"),\"settings\":{\"overrideGlobalSettings\":false}}"
ends "a wallpaper in its place" post /apply "{\"path\":\"$A\"}"
ends "a stop" post /stop '{}'

echo "-- the file"
fresh; startbe
for i in $(seq 1 20); do edit_bar "/x/$i.mp4"; done; edit_bar "$B" "$Cc"
check "twenty edits: sixteen lists kept" "$(waits_for)" '"all 16"'
stopbe; next_app; check "…the one the player holds among them" "$(until_is 30 "bar: b c" held)" "bar: b c"
# another process adds a bar of its own while this one waits for the file
fresh; startbe; edit_bar "$B"; cp "$MF" "$T/mf0" 2>/dev/null
hold "$MF"; bgpost w /playlist/state "{\"videoPaths\":$(list "$Cc")}"; soon answered w && early=yes || early=no
edit "$MF" '.s9 = {taken: 0, was: [{key: "bar:s9", list: "x"}]}' "$T/mf0"; letgo; wait "${BG[w]}"
check "another process's own is kept, the write waits for it" "$early $(waits_for)" 'no "all 2, s9 1"'
check "…and no temp file is left" "$(find "$D" -maxdepth 1 -name '.playlist-missed*.tmp' | wc -l)" "0"
echo '{"all":{"was":[nu' > "$MF"; edit_bar "$B" "$Cc"
check "one that can't be read is written anew" "$(waits_for | grep -c '^"all ')" "1"

echo "== picked"
# With the player away: the bar edited and a wallpaper picked in the playlist's place, either first, then the app closed. Who
# meets the player next ends the playlist it brings back, whatever edit of its bar waits (no edit goes to it or waits on), and
# puts the pick on. With no pick, or a Play since, the playlist plays with the edit. On All, and on a screen of its own beside
# All's playlist (an apply or a Play on All ends every screen's own)
# "pick edit" met by the app doesn't need EndIfReplaced's DropMissed: the app's compare drops the edits of a playlist that is
# gone by itself (PlayerProgram.Reconcile, `gone`). The restore and the key don't compare: only theirs fail without it
PICK=$D/library/imported/p/p.mp4; mkdir -p "${PICK%/*}"; head -c 4096 /dev/urandom > "$PICK"
went_on() { jq -rs 'map(select(.[0] == "transition") | .[1]) | unique | join(", ")' "$PLOG"; }   # the switches the player was sent
now_is() { echo "$(held prog:main) | $(held prog:s1) | $(went_on)"; }
picked() { # $1 = who meets the player, $2 = all | s1, $3 = programs and switches wanted, $4... = what is done meanwhile
  local by=$1 on=$2 want=$3 x said; shift 3; said="$* on $on, met by the $by"
  fresh
  jq -n --argjson l "$(list "$A" "$B")" '{VideoPaths: $l, Name: ""}' > "$C/playlist_state.s1.json"
  jq -s add <(program prog:main bar "$A" "$B") <(program prog:s1 bar:s1 "$A" "$B") > "$T/two"; mv "$T/two" "$SNAP"
  next_app; player_gone   # the app has seen its screens
  for x in "$@"; do
    case $x in
      edit) E_ON=${on#all}; edit_bar "$B" "$Cc"; E_ON="" ;;
      pick) [ "$(post /apply "{\"path\":\"$PICK\",\"screen\":\"$on\"}")" = 200 ] || bad "$said: the pick was refused: $(cat "$T/body")" ;;
      play) [ "$(post /playlist/play "{\"paths\":$(list "$A" "$B"),\"screen\":\"$on\",\"settings\":{\"overrideGlobalSettings\":false}}")" = 200 ] && [ "$(jq -r '.message // ""' "$T/body")" = "" ] || bad "$said: the Play was refused: $(cat "$T/body")" ;;
    esac
  done
  stopbe
  case "$*" in *edit) [ "$(waits_for)" != none ] || bad "$said: no edit waited, proved nothing" ;; esac
  player_up
  case $by in
    app) startbe ;;
    restore) "$DOTNET" "$DLL" restore >> "$LOG" 2>&1 || bad "$said: the restore exits $?" ;;
    key) "$DOTNET" "$DLL" volume up >> "$LOG" 2>&1 ;;
  esac
  x=$(until_is 50 "$want" now_is); sleep 0.5
  check "$said" "$x, then $(now_is)" "$want, then $want"
  case "$*" in *pick*play*|edit) ;; *) check "…no edit waits any more" "$(until_is 20 none waits_for)" "none" ;; esac
}
for by in app restore key; do
  for do in "edit pick" "pick edit"; do
    picked $by all "none | none | out:* p.mp4" $do
    picked $by s1 "bar: a b | none | outs:s1 p.mp4" $do
  done
  [ $by = key ] && continue   # it sends the playlist nothing: the next of the two others does
  picked $by all "bar: b c | bar:s1: a b | " edit
  picked $by s1 "bar: a b | bar:s1: b c | " edit
  picked $by all "bar: b c | none | " pick play edit
  picked $by s1 "bar: a b | bar:s1: b c | " pick play edit
done

echo "== session kept"
# Each on All and on a screen of its own: the session a Play left stays, whatever else saves its bar meanwhile
sess_of() { if [ "$1" = all ]; then sess; else sess1; fi; }
# last <all | s1> <path>...: the playlist last played there
last() { local l; l=$(list "${@:2}"); if [ "$1" = all ]; then edit "$C/settings.json" ".LastSession = {Playlist: true, Paths: $l}" "$C/settings.json"
  else edit "$C/screens.json" "(.Screens[] | select(.Id == \"$1\") | .Session) = {Playlist: true, Paths: $l}" "$C/screens.json"; fi; }
barof() { [ "$1" = all ] && echo "$SB" || echo "$C/playlist_state.$1.json"; }
export LIASCAPE_TEST_SESSION_HOLD=$T/sessionhold # while this file is there a bar's edit waits before it writes the session
for on in all s1; do
  fresh; last $on "$A" "$B"; cp "$SB" "$C/playlist_state.s1.json"; next_app
  : > "$LIASCAPE_TEST_SESSION_HOLD"
  bgpost e "/playlist/state?screen=$on" "{\"videoPaths\":$(list "$B" "$Cc")}"
  for _ in $(seq 1 100); do [ -e "$LIASCAPE_TEST_SESSION_HOLD.in" ] && break; sleep 0.1; done
  [ -e "$LIASCAPE_TEST_SESSION_HOLD.in" ] || bad "$on: the edit never got to the session, proved nothing"
  post /playlist/play "{\"paths\":$(list "$A"),\"screen\":\"$on\"}" >/dev/null
  check "a Play while an edit made before it is on its way to the session (set-up, $on)" "$(sess_of $on) $(answered e && echo early || echo waits)" "[true,[\"$A\"]] waits"
  rm "$LIASCAPE_TEST_SESSION_HOLD"; wait "${BG[e]}"
  check "…the edit then leaves the Play's list" "$(sess_of $on)" "[true,[\"$A\"]]"
done
unset LIASCAPE_TEST_SESSION_HOLD
# a saved playlist nothing in which can play here (a scene, no Wallpaper Engine), into an emptied bar
SC=$D/library/imported/sc; mkdir -p "$SC"; echo '{"type":"scene","file":"scene.json"}' > "$SC/project.json"; echo x > "$SC/scene.pkg"
for on in all s1; do
  fresh; save_none() { jq -nc '{VideoPaths: [], Name: ""}' > "$(barof $on)"; }
  last $on "$A" "$B"; save_none; edit "$C/screens.json" ".Keybinds = \"picked\" | .Picked = \"$on\"" "$C/screens.json"; next_app
  save Scenes "$(list "$SC")"
  if [ $on = all ]; then route=/playlist/play-named body='{"name":"Scenes"}' SF=$C/settings.json; else route=/switcher/pick body="{\"path\":\"$SC\",\"playlist\":\"Scenes\"}" SF=$C/screens.json; fi
  files() { stat -c %i "$(barof $on)" "$SF" | xargs; }   # a save is a new file
  i0=$(files)
  check "a playlist that can't play is refused, with why ($on)" "$(post $route "$body") $(jq -r '.error | test("can play")' "$T/body")" "409 true"
  check "…the session is the one there was" "$(sess_of $on)" "[true,[\"$A\",\"$B\"]]"
  check "…neither it nor the bar was written, even for a moment" "$(files)" "$i0"
  # another process's change while the refused Play is on its way stays: an edit of the bar, a Play
  hold "$(barof $on)"; bgpost r $route "$body"; soon answered r
  edit "$(barof $on)" ".VideoPaths = [\"$B\"]" "$(barof $on)"; letgo; wait "${BG[r]}"
  check "…an edit of the bar made meanwhile stays" "$(cat "$T/code.r") $(jq -c .VideoPaths "$(barof $on)")" "409 [\"$B\"]"
  save_none; last $on "$A" "$B"; hold "$SF"; bgpost r $route "$body"; soon answered r
  last $on "$B"; letgo; wait "${BG[r]}"
  check "…and so does a Play" "$(cat "$T/code.r") $(sess_of $on)" "409 [true,[\"$B\"]]"
done
stopbe; player_gone
echo "RESULT pass=$PASS fail=$FAIL"
[ "$FAIL" = 0 ]
