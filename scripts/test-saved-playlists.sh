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
# Runs in its own network namespace (`unshare -rnm` + `scripts/test-netns.sh`), a temp HOME + XDG dirs and a private backend
# whose player is an `exit 1` stub (nothing plays: the rotation's side is the UI matrix's plDelete / plRename cells, and per
# screen test-liascape-player-adapter.sh § "screens: a saved playlist renamed and deleted").
# Never touches ~/.local/share/liascape or ~/.config/liascape; everything it started is stopped on exit.
#
# Usage: scripts/test-saved-playlists.sh [--no-build]   LIASCAPE_BACKEND_DLL=<dll>: another backend build (a RED run).
#   LIASCAPE_KEEP_TMP=1 keeps the temp folder; a failed run keeps only its logs and prints where (last line).
# Needs: dotnet (or DOTNET=…), unshare + ip (iproute2), curl, jq, sha256sum, flock.
# Last line `RESULT pass=N fail=M`, exit 0 = pass.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"   # lp_tmp_done: the temp folder goes on exit; LIASCAPE_KEEP_TMP=1 keeps it
if [ -z "${LIASCAPE_SAVEDPL_T:-}" ]; then
  . "$ROOT/scripts/test-lock.sh" # one heavy test run at a time on this machine
  BUILD=1; [ "${1:-}" = "--no-build" ] && BUILD=0
  DOTNET=${DOTNET:-$(command -v dotnet || true)}
  [ -n "$DOTNET" ] || { echo "dotnet not found — set DOTNET=/path/to/dotnet"; exit 2; }
  for t in unshare ip curl jq timeout sha256sum flock; do command -v $t >/dev/null || { echo "missing: $t"; exit 2; }; done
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
  timeout -k 10 300 unshare -rnm bash "$ROOT/scripts/test-netns.sh" "$T" bash "${BASH_SOURCE[0]}"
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
jq -n '{Screens: [range(1; 5) | {Id: "s\(.)", Name: "Screen \(.)", Connector: "VIRTUAL-\(.)", Follow: (. == 4)}], NextId: 5}' > "$C/screens.json"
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
check "no request gave up on a lock and wrote without it" "$(grep -c 'FileLock:.*writing unlocked' "$LOG")" "0"

stopbe
echo "RESULT pass=$PASS fail=$FAIL"
[ "$FAIL" = 0 ]
