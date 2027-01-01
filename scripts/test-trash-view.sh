#!/usr/bin/env bash
# Hermetic test of the deleted wallpapers' list and their way back (Settings → Deleted wallpapers): src/backend/Helpers/LibraryTrash.cs,
# AppOps.RestoreTrashed, GET /library/trash, POST /library/trash/restore {items: [{batch, source, key}]}.
#  list:     a delete's wallpapers with title, when, size and picture, the newest first; the batch keeps where they were on the bar
#  restart:  the same list from a backend started since, whose Undo knows nothing of them
#  restore:  one of two back: its files byte for byte, its index entry as it was (volume, scene properties, a field this build
#            doesn't know in an entry it can't read), its place on the bar; the other stays; then that one, and the batch is gone
#  other bar: a bar that holds another playlist by then gets nothing, one with no name neither unless the rest it had is on it; in
#            the run that deleted them and after a restart, on All's bar and a screen's own; a bar whose wallpapers were all deleted,
#            at once or one by one, gets them back one by one, each in its place, unless something else is on it by then; an Undo after such a restore puts the
#            rest in their places too, and onto another bar by the number it had
#  renamed:  a playlist renamed since the delete (once, twice, by another process, while the delete or the restore runs), an unnamed bar
#            saved under a name, a deleted playlist brought back: the wallpaper returns to its place there; never to a new playlist
#            under the old name, to a copy saved under another name or to another list saved since; All's bar and a screen's own; a
#            rename in the middle of a long restore, by this process or another, is answered before its end; one killed in the
#            middle leaves the bar and the trash with what each had then
#  undo:     in the run that deleted them: a restore takes the wallpaper out of the Undo step, whose Undo brings the rest alone; after
#            an Undo the list is empty and a restore of the same is `gone`; a restored one deleted again is undone again
#  copies:   one wallpaper deleted two and three times, each time another copy, restored in different orders, by this process or
#            another, Undo pressed until nothing is left: every copy's files still exist, in the library or the trash, and the
#            chosen one keeps its own details
#  meanwhile: a restore while the delete that took the wallpaper still runs, by this process or another: it stays on the bar and
#            in no Undo step
#  once:     ten restores of one wallpaper at once, five from each of two backend processes on one library: it is back once
#  taken:    another wallpaper has its name (its folder, or an index entry alone): the list and the restore say which, both copies
#            and the index stay byte for byte
#  again:    the same wallpaper imported again, the same Workshop id downloaded again, in the same folder or in the library's other
#            Workshop folder: the new copy, its index entry and the bar stay byte for byte, the trash keeps the old one; once the
#            new one is deleted, the old one comes back
#  between:  a download that takes the name between the check and the move (LIASCAPE_TEST_RESTORE_SLOW): a folder with files, an empty
#            one, a link whose target is gone: each stays as it is, and so does the trash's
#  busy:     another process holds the restores' lock too long: a restore, an Undo and the mending of one cut short change nothing;
#            once it lets go each works
#  old:      a batch of an earlier build (a record with no title, time or places): listed and restored
#  hidden:   staging a crash cut short, a record whose folder is gone, a link in the trash: not listed; a deleted saved playlist is
#            no wallpaper (its own list: scripts/test-saved-playlists.sh § trash)
#  torn:     a record that can't be read is listed with why, and stays
#  refused:  a path, "..", an unknown source, a batch that is no batch, nothing at all → 400, nothing touched
#  index:    an index.json that can't be read, or read but not written: refused with why, the folder still in the trash; a delete
#            that can't write it leaves the wallpaper in the library; the entry a delete cut short left doesn't take the name
#  cut short: a restore killed between the folder's move and the index's write: the next start writes the entry; never for
#            another folder of that name
#  delete cut short: a delete killed between its record and its folder's move, or before its entry left the index: the next start
#            ends it, the wallpaper whole in the trash
#  list during a delete: the list read, by this process and another, between a delete's record and its folder's move: the record
#            stays, the wallpaper is listed and comes back whole
#  delete during an Undo: another process deletes the wallpaper between its folder's way back and its entry's: its details stay
#            with it in the trash, and the index keeps nothing of it
#  link in its place: the library's own copy deleted while Steam has the item, whose folder the sync links: Undo and the list's
#            restore bring the copy back in the link's place, so it outlives Steam's folder; the link's target away; a failed move, an
#            index that can't be written and a kill at each step (one swap, or three moves) lose neither; the other Workshop folder
#  unread:   a trash that can't be read is a 500, never an empty list
#  steam:    a link into Steam's folder whose item Steam has removed: listed with what a restore means, back as the link (`waits`);
#            one whose unsubscribe still waits: taken back; Wallpaper Engine moved to another Steam library: the link follows; a link
#            the user made to a folder of their own never does
#  nothing here ever deletes a wallpaper: at the end every one that wasn't restored is still in the trash
# Runs in its own network namespace (`unshare -rnm` + `scripts/test-netns.sh`), a temp HOME + XDG dirs, private backends whose
# player is an `exit 1` stub. It deletes and restores wallpapers, so it stops at once unless the library it would use is inside its
# own scratch folder.
#
# Usage: scripts/test-trash-view.sh [--no-build]   LIASCAPE_BACKEND_DLL=<dll>: another backend build (a RED run).
#   LIASCAPE_KEEP_TMP=1 keeps the temp folder; a failed run keeps only its logs and prints where (last line).
# Needs: dotnet (or DOTNET=…), unshare + ip (iproute2), curl, jq, sha256sum.
# Last line `RESULT pass=N fail=M`, exit 0 = pass.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"   # lp_tmp_done: the temp folder goes on exit; LIASCAPE_KEEP_TMP=1 keeps it
if [ -z "${LIASCAPE_TRASHVIEW_T:-}" ]; then
  . "$ROOT/scripts/test-lock.sh" # one heavy test run at a time on this machine
  BUILD=1; [ "${1:-}" = "--no-build" ] && BUILD=0
  DOTNET=${DOTNET:-$(command -v dotnet || true)}
  [ -n "$DOTNET" ] || { echo "dotnet not found — set DOTNET=/path/to/dotnet"; exit 2; }
  for t in unshare ip curl jq timeout sha256sum; do command -v $t >/dev/null || { echo "missing: $t"; exit 2; }; done
  DLL=${LIASCAPE_BACKEND_DLL:-$ROOT/src/backend/bin/Debug/net10.0/liascape-backend.dll}
  if [ $BUILD = 1 ] && [ -z "${LIASCAPE_BACKEND_DLL:-}" ]; then
    "$DOTNET" build "$ROOT/src/backend" -nologo -v q 2>&1 | grep -E " error |Build succeeded" | sort -u
    [ ${PIPESTATUS[0]} = 0 ] || { echo "dotnet build failed"; exit 2; }
  fi
  [ -f "$DLL" ] || { echo "not built: $DLL (drop --no-build)"; exit 2; }
  T=$(lp_tmp_make liascape-trashview)
  mkdir -p "$T/backend"; cp -a "$(dirname "$DLL")/." "$T/backend/" || { echo "ABORT: can't copy the backend build"; exit 2; }
  cleanup() { rc=$?; trap - EXIT INT TERM HUP; lp_tmp_done "$T" liascape-trashview- "$rc"; }
  trap cleanup EXIT
  trap 'exit 130' INT TERM HUP
  export DOTNET LIASCAPE_TRASHVIEW_T=$T
  timeout -k 10 600 unshare -rnm bash "$ROOT/scripts/test-netns.sh" "$T" bash "${BASH_SOURCE[0]}"
  exit $?
fi

T=$LIASCAPE_TRASHVIEW_T
DLL=$T/backend/liascape-backend.dll
BP=""; BP2=""
stopone() { [ -n "$1" ] && { kill "$1" 2>/dev/null; for _ in $(seq 1 40); do kill -0 "$1" 2>/dev/null || break; sleep 0.1; done; kill -9 "$1" 2>/dev/null; }; }
stopbe() { stopone "$BP"; BP=""; }
trap 'stopbe; stopone "$BP2"' EXIT
trap 'exit 130' INT TERM HUP
unset LD_LIBRARY_PATH WAYLAND_DISPLAY DISPLAY HYPRLAND_INSTANCE_SIGNATURE SWAYSOCK LIASCAPE_UI_DIR LIASCAPE_PORT LIASCAPE_PLAYER_SOCKET
H=$T/home
mkdir -p "$H/.config/liascape" "$H/.cache" "$H/.local/share" "$H/rt" "$H/st"
export HOME=$H XDG_CONFIG_HOME=$H/.config XDG_CACHE_HOME=$H/.cache XDG_DATA_HOME=$H/.local/share XDG_RUNTIME_DIR=$H/rt XDG_STATE_HOME=$H/st
export DBUS_SESSION_BUS_ADDRESS=unix:path=$T/no-bus LIASCAPE_SECRETS=file DOTNET_CLI_TELEMETRY_OPTOUT=1 DOTNET_NOLOGO=1 LIASCAPE_TEST_NO_NETWORK=1
mkdir -p "$T/bin"; printf '#!/bin/sh\nexit 1\n' > "$T/bin/liascape-player"; chmod +x "$T/bin/liascape-player"
export LIASCAPE_PLAYER_BIN=$T/bin/liascape-player
D=$XDG_DATA_HOME/liascape; LIB=$D/library; TR=$LIB/.trash; WE=$T/steam/steamapps/workshop/content/431960

# the library this run uses, resolved, must be in its own scratch folder, and that folder one lp_tmp_make made
private() {
  local t lib; t=$(realpath -m "$T"); lib=$(realpath -m "$LIB")
  case "$(basename "$t")" in liascape-trashview-?*) ;; *) echo "ABORT: $t is not this test's scratch folder"; exit 2 ;; esac
  case "$lib" in "$t"/home/*) ;; *) echo "ABORT: the library $lib is outside the scratch folder $t"; exit 2 ;; esac
}
private

PASS=0; FAIL=0
ok() { echo "PASS  $1"; PASS=$((PASS + 1)); }
bad() { echo "FAIL  $1"; FAIL=$((FAIL + 1)); }
check() { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1 — got $2, want $3"; fi; }
has() { case "$2" in *"$3"*) ok "$1" ;; *) bad "$1 — got $2, want …$3…" ;; esac; }

mkdir -p "$WE"
cat > "$XDG_CONFIG_HOME/liascape/settings.json" <<EOF
{"WorkshopFolder":"$WE","AutoAddWeWallpapersToLibrary":false,"AllowScenes":true,"NoAudio":true}
EOF
# index SOURCE JQ [args]: one edit of a source's index.json by the test itself
index() { local f=$LIB/$1/index.json; shift; [ -e "$f" ] || { mkdir -p "$(dirname "$f")"; echo '{}' > "$f"; }; jq "$@" "$f" > "$T/idx" && cp "$T/idx" "$f"; }
# video SOURCE KEY [entry]: a wallpaper with bytes of its own and its index entry
video() {
  private; local d=$LIB/$1/$2 e=${3:-}; mkdir -p "$d"
  [ -n "$e" ] || e=$(jq -cn --arg k "$2" --arg u "https://x.invalid/$2-$RANDOM" '{title: $k, sourceUrl: $u}')
  head -c 20000 /dev/urandom > "$d/$2.mp4"; printf 'jpg %s' "$RANDOM$RANDOM" > "$d/$2.jpg"
  index "$1" --arg k "$2" --argjson e "$e" '.[$k] = $e'
}
# many PREFIX N: small ones, PREFIX1 … PREFIXN, in imported/
many() {
  private; local i d
  for i in $(seq 1 "$2"); do d=$LIB/imported/$1$i; mkdir -p "$d"; echo "$1$i $RANDOM" > "$d/$1$i.mp4"; echo jpg > "$d/$1$i.jpg"; done
  index imported --arg p "$1" --argjson n "$2" '. + ([range(1; $n + 1) | {key: "\($p)\(.)", value: {title: "\($p)\(.)", sourceUrl: "https://x.invalid/\($p)\(.)"}}] | from_entries)'
}
# scene SOURCE ID TITLE: a Wallpaper Engine scene's folder with an entry
scene() {
  private; local d=$LIB/$1/$2; mkdir -p "$d"
  printf '{"type":"scene","file":"scene.json","title":"%s"}' "$3" > "$d/project.json"; head -c 9000 /dev/urandom > "$d/scene.pkg"; printf 'jpg' > "$d/preview.jpg"
  index "$1" --arg k "$2" --arg t "$3" '.[$k] = {title: $t, workshopId: $k, isScene: true, volume: 40, sceneProps: {speed: 1.5, name: "x"}}'
}
sum() { (cd "$1" 2>/dev/null && find . -printf '%y %P %l\n' | sort | grep -v '^d $' ; cd "$1" 2>/dev/null && find . -type f -print0 | sort -z | xargs -0 -r sha256sum) | sha256sum | cut -c1-16; }
# an entry as the user set it, without what the backend adds by itself
own() { entry "$1" "$2" | jq -c '[.title, .volume, .speed, .sceneProps, .sourceUrl, .workshopId]'; }
entry() { jq -cS --arg k "$2" '.[$k] // "none"' "$LIB/$1/index.json" 2>/dev/null; }

LOG=$T/backend.log
startbe() { # [VAR=value …]
  private; rm -f "$XDG_CONFIG_HOME/liascape/serve.port"
  (cd /tmp && exec env "$@" "$DOTNET" "$DLL" serve >> "$LOG" 2>&1) & BP=$!
  for _ in $(seq 1 300); do [ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] && break; kill -0 $BP 2>/dev/null || break; sleep 0.1; done
  [ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] || { bad "backend didn't start"; tail -15 "$LOG"; exit 1; }
  U=http://127.0.0.1:$(cat "$XDG_CONFIG_HOME/liascape/serve.port"); TOKEN=$(cat "$XDG_CONFIG_HOME/liascape/serve.token")
  for _ in $(seq 1 50); do curl -sf -m 2 -H "X-Liascape-Token: $TOKEN" "$U/health" >/dev/null && break; sleep 0.1; done
}
# another liascape process on the same library, with a config of its own
start2() {
  private; mkdir -p "$T/cfg2/liascape"; cp "$XDG_CONFIG_HOME/liascape/settings.json" "$T/cfg2/liascape/"; rm -f "$T/cfg2/liascape/serve.port"
  (cd /tmp && exec env XDG_CONFIG_HOME="$T/cfg2" "$DOTNET" "$DLL" serve >> "$T/backend2.log" 2>&1) & BP2=$!
  for _ in $(seq 1 300); do [ -s "$T/cfg2/liascape/serve.port" ] && break; sleep 0.1; done
  U2=http://127.0.0.1:$(cat "$T/cfg2/liascape/serve.port"); TK2=$(cat "$T/cfg2/liascape/serve.token")
  for _ in $(seq 1 50); do curl -sf -m 2 -H "X-Liascape-Token: $TK2" "$U2/health" >/dev/null && break; sleep 0.1; done
}
stop2() { stopone "$BP2"; BP2=""; }
get() { curl -s -m 15 -H "X-Liascape-Token: $TOKEN" "$U$1"; }
post() { curl -s -m 15 -o "$T/body" -w '%{http_code}\n' -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' -X POST --data "$2" "$U$1"; }
trash() { get /library/trash; }
titles() { trash | jq -c '[.items[].title | select(test("^C[0-9]$") | not)]'; } # (without § copies' many)
row() { trash | jq -c --arg t "$1" '[.items[] | select(.title == $t)][0]'; }
idof() { row "$1" | jq -c '{batch, source, key}'; }
# delete TITLE…: one request, as the Library's Delete
delete() { get /library | jq -c '{items: [.[] | select(.title as $t | $ARGS.positional | index($t))]}' --args "$@" > "$T/del"; post "${DEL:-/library/trash}" "$(cat "$T/del")" >/dev/null; }
restore() { # TITLE… → the HTTP code; the answer in $T/body
  local ids; ids=$(trash | jq -c '{items: [.items[] | select(.title as $t | $ARGS.positional | index($t)) | {batch, source, key}]}' --args "$@"); post /library/trash/restore "$ids"; }
said() { jq -c '[([.restored[].title] | sort), ([.failed[].title] | sort)]' "$T/body" 2>/dev/null; }
reason() { jq -r '.failed[0].reason // ""' "$T/body" 2>/dev/null; }
bar() { get "/playlist/state${SCR:-}" | jq -c '[.videoPaths[] | split("/")[-2]]' 2>/dev/null; }
setbar() { local n=$1; shift; post "/playlist/state${SCR:-}" "$(jq -cn --arg n "$n" --arg l "$LIB" '{videoPaths: [$ARGS.positional[] | $l + "/imported/" + . + "/" + . + ".mp4"], name: (if $n == "" then null else $n end)}' --args "$@")" >/dev/null; }
inlib() { [ -e "$LIB/$1" ] && echo yes || echo no; }

for k in a b c d e; do video imported $k; done
index imported '.a.volume = 35 | .a.speed = 1.25'
startbe

echo "== list"
check "an empty trash lists nothing" "$(trash | jq -c .)" '{"items":[],"playlists":[]}'
A=$(sum "$LIB/imported/a"); B=$(sum "$LIB/imported/b"); AE=$(own imported a)
setbar "" a b c d
delete a b; sleep 1.1; delete d
check "the newest delete first" "$(titles | jq -c '[.[0], (.[1:] | sort)]')" '["d",["a","b"]]'
R=$(row a)
check "a row names its place, never a path to use" "$(jq -c '[.source, .key, (.batch | test("^[0-9a-f]{8}$"))]' <<<"$R")" '["imported","a",true]'
check "its size on disk is its files'" "$(jq .diskBytes <<<"$R")" "$(find "$TR" -path '*/imported/a/*' -type f -printf '%s\n' | awk '{s+=$1} END {print s}')"
AGE=$(( $(date +%s) - $(date -d "$(jq -r .deletedAt <<<"$R")" +%s) ))
check "when it was deleted is now" "$(( AGE >= 0 && AGE <= 60 ))" "1"
check "its picture is served" "$(curl -s -o /dev/null -w '%{http_code}' -m 5 -H "X-Liascape-Token: $TOKEN" -G --data-urlencode "path=$(jq -r .thumbnailPath <<<"$R")" "$U/media")" "200"
check "nothing keeps it from coming back" "$(jq -c '[.blocked, .note, .link]' <<<"$R")" '[null,null,false]'
check "no temp file in the trash" "$(find "$TR" -name '*.tmp' | wc -l)" "0"

echo "== restart"
stopbe; startbe
check "the same list" "$(titles | jq -c '[.[0], (.[1:] | sort)]')" '["d",["a","b"]]'
check "no Undo for them" "$(get /library/undo-depth | jq .depth)" "0"

echo "== restore"
check "restore a → 200" "$(restore a)" "200"
check "it says so" "$(said)" '[["a"],[]]'
check "a's files are back byte for byte" "$(sum "$LIB/imported/a")" "$A"
check "its index entry as it was" "$(own imported a)" "$AE"
check "its place on the bar too" "$(bar)" '["a","c"]'
check "b and d stay" "$(titles)" '["d","b"]'
restore b d >/dev/null
check "the two others at once" "$(said)" '[["b","d"],[]]'
check "b byte for byte" "$(sum "$LIB/imported/b")" "$B"
check "the bar is whole again" "$(bar | jq -c sort)" '["a","b","c","d"]'
check "nothing is left of their batches" "$(find "$TR" -mindepth 1 | wc -l)" "0"
get /library >/dev/null
# an entry this build can't read keeps every byte of it
index imported '.e = {title: "e", volume: "loud", futureField: {x: [1, 2]}}'; E=$(entry imported e)
delete e; stopbe; startbe
restore e >/dev/null
check "an entry this build can't read is back as it was" "$(entry imported e)" "$E"
index imported '.e = {title: "e", sourceUrl: "https://x.invalid/e"}'

echo "== other bar"
setbar Mine a b c; delete b; stopbe; startbe
setbar Other c d
restore b >/dev/null
check "a bar with another playlist by then is left alone" "$(inlib imported/b) $(bar)" 'yes ["c","d"]'
setbar "" a b c; delete b; stopbe; startbe
setbar "" d e
restore b >/dev/null
check "another bar with no name either is left alone" "$(inlib imported/b) $(bar)" 'yes ["d","e"]'
setbar "" a b c; delete b; stopbe; startbe
setbar "" a c d
restore b >/dev/null
check "the same unnamed bar, grown since: back in its place" "$(bar)" '["a","b","c","d"]'
echo '{"Screens":[{"Id":"s1","Name":"Screen 1"}],"NextId":2}' > "$XDG_CONFIG_HOME/liascape/screens.json"
again() { if [ "$1" = restart ]; then stopbe; startbe; fi; }
onebyone() { local k; for k in "$@"; do restore "$k" >/dev/null; done; }
otherbar() { # LABEL NAME ANOTHER-NAME WHEN: the bar of $SCR
  local l="$1, $4" n=$2 o=$3 w=$4
  setbar "$n" a b c; delete b; again "$w"; setbar "$o" c d; restore b >/dev/null
  check "$l: another playlist by then: left alone" "$(inlib imported/b) $(bar)" 'yes ["c","d"]'
  setbar "$n" a b c; delete b; again "$w"; setbar "$o" c d; setbar "$n" a c; restore b >/dev/null
  check "$l: another one meanwhile, the same again by then: back in its place" "$(bar)" '["a","b","c"]'
  setbar "$n" a b c d; delete a b c d; again "$w"; onebyone c a d b
  check "$l: all deleted at once, restored one by one" "$(bar)" '["a","b","c","d"]'
  setbar "$n" a b c d; delete a b c d; again "$w"; restore d b >/dev/null; restore a c >/dev/null
  check "$l: all deleted at once, restored in two goes" "$(bar)" '["a","b","c","d"]'
  setbar "$n" a b c d; delete b; delete a d; delete c; again "$w"; onebyone b c a d
  check "$l: all deleted in three goes, restored one by one" "$(bar)" '["a","b","c","d"]'
  setbar "$n" a b c d; delete b; delete a; delete d; delete c; again "$w"; onebyone d c b a
  check "$l: all deleted one by one, restored the other way round" "$(bar)" '["a","b","c","d"]'
  setbar "$n" a b c d; delete b; delete a; again "$w"; onebyone b a
  check "$l: two neighbours deleted one by one, the first one back first" "$(bar)" '["a","b","c","d"]'
}
undo() { local i; for i in $(seq 1 "$1"); do post /library/undo '' >/dev/null; done; }
thenundo() { # LABEL NAME ANOTHER-NAME: the bar of $SCR
  local l=$1 n=$2 o=$3
  setbar "$n" a b c d; delete b; delete d; restore b >/dev/null; undo 1
  check "$l: Undo of a later delete after a restore: in its place" "$(bar)" '["a","b","c","d"]'
  setbar "$n" a b c d; delete b; delete d; delete a; restore b >/dev/null; undo 2
  check "$l: two Undos after a restore: each in its place" "$(bar)" '["a","b","c","d"]'
  setbar "$n" a b c d; delete b; delete c d; restore b >/dev/null; undo 1
  check "$l: Undo of a later delete of two after a restore: both in their places" "$(bar)" '["a","b","c","d"]'
  setbar "$n" a b c; delete b; setbar "$o" c d; undo 1
  check "$l: Undo onto another playlist: by the number it had" "$(bar)" '["c","b","d"]'
}
for SCR in "" "?screen=s1"; do
  L=$([ -n "$SCR" ] && echo "a screen's own bar" || echo "All's bar")
  for w in "in the same run" restart; do
    otherbar "$L, a saved playlist" Mine Other "$w"
    otherbar "$L, no name" "" "" "$w"
    setbar "" a b; delete a b; again "$w"; restore a >/dev/null; setbar "" a d; restore b >/dev/null
    check "$L, no name, $w: all deleted, something else beside the first one back: left alone" "$(bar)" '["a","d"]'
    setbar "" a b; delete a; delete b; again "$w"; setbar "" d; onebyone b a
    check "$L, no name, $w: all deleted, something else on it: left alone" "$(bar)" '["d"]'
  done
  thenundo "$L, a saved playlist" Mine Other
  thenundo "$L, no name" "" ""
  setbar Mine a b c; delete b c; setbar Other d b; restore b c >/dev/null
  check "$L: another playlist that names one of the two deleted gets that one alone" "$(bar)" '["d","b"]'
done
SCR=""; stopbe; rm "$XDG_CONFIG_HOME/liascape/screens.json"; startbe; setbar "" a b c d

echo "== renamed"
echo '{"Screens":[{"Id":"s1","Name":"Screen 1"}],"NextId":2}' > "$XDG_CONFIG_HOME/liascape/screens.json"; stopbe; startbe
# the page's requests: `saveas NAME KEY…` the shown bar saved under a name, which it has from then on; `saved` the same with no other
# playlist left; `named OLD NEW`; `dropped NAME` a saved playlist deleted
saveas() {
  local n=$1; shift
  post /playlist/save "$(jq -cn --arg n "$n" --arg s "$([ -n "$SCR" ] && echo s1 || echo all)" --arg l "$LIB" '{name: $n, screen: $s, playlist: {name: $n, settings: {}, videoPaths: [$ARGS.positional[] | $l + "/imported/" + . + "/" + . + ".mp4"]}}' --args "$@")" >/dev/null
  setbar "$n" "$@"
}
saved() { private; rm -f "$D"/playlists/*.json; saveas "$@"; }
named() { post /playlist/rename "{\"name\":\"$1\",\"newName\":\"$2\"}"; }
dropped() { post /playlist/delete "{\"name\":\"$1\"}" >/dev/null; }
barname() { get "/playlist/state$SCR" | jq -r '.name // "-"'; }
listback() { post /library/trash/restore "$(trash | jq -c --arg n "$1" '{playlists: [.playlists[] | select(.name == $n) | .batch]}')" >/dev/null; }
for SCR in "" "?screen=s1"; do
  for w in "in the same run" restart; do
    L="$([ -n "$SCR" ] && echo "a screen's own bar" || echo "All's bar"), $w"
    saved Mine a b c; delete b; c=$(named Mine Yours); again "$w"; restore b >/dev/null
    check "$L: its playlist renamed since: back in its place there" "$c $(barname) $(bar)" '200 Yours ["a","b","c"]'
    saved Mine a b c d; delete b; delete a; named Mine Yours >/dev/null; delete c d; named Yours Third >/dev/null; again "$w"; onebyone c b d a
    check "$L: renamed between the deletes and after them: each in its place" "$(barname) $(bar)" 'Third ["a","b","c","d"]'
    saved Mine a b c; delete b; named Mine Yours >/dev/null; saveas Mine c d; again "$w"; restore b >/dev/null
    check "$L: a new playlist under the old name gets nothing" "$(inlib imported/b) $(barname) $(bar)" 'yes Mine ["c","d"]'
    saved Mine a b c; delete b; named Mine Yours >/dev/null; saveas Mine c d; again "$w"; setbar Yours a c; restore b >/dev/null
    check "$L: …the renamed one does" "$(barname) $(bar)" 'Yours ["a","b","c"]'
    saved Other d; setbar "" a b c; delete b; saveas Fresh a c; again "$w"; restore b >/dev/null
    check "$L: no name then, saved under one since: back in its place" "$(barname) $(bar)" 'Fresh ["a","b","c"]'
    saved Other d; setbar "" a b c; delete b; setbar "" d e; saveas Fresh d e; again "$w"; restore b >/dev/null
    check "$L: another list saved under a name since gets nothing" "$(inlib imported/b) $(barname) $(bar)" 'yes Fresh ["d","e"]'
    saved Mine a b c; delete b; saveas Copy a c; again "$w"; restore b >/dev/null
    check "$L: a copy saved under another name gets nothing" "$(inlib imported/b) $(barname) $(bar)" 'yes Copy ["a","c"]'
    saved Mine a b c; delete b; saveas Copy a c; again "$w"; setbar Mine a c; restore b >/dev/null
    check "$L: …the original does" "$(barname) $(bar)" 'Mine ["a","b","c"]'
    saved Mine a b c; delete b; dropped Mine; saveas Mine c d; again "$w"; restore b >/dev/null
    check "$L: its playlist deleted, a new one under that name: gets nothing" "$(inlib imported/b) $(barname) $(bar)" 'yes Mine ["c","d"]'
    saved Mine a b c; delete b; dropped Mine; again "$w"; listback Mine; restore b >/dev/null
    check "$L: its playlist deleted and brought back: back in its place" "$(barname) $(bar)" 'Mine ["a","b","c"]'
    saved Mine a b c; dropped Mine; delete b; again "$w"; listback Mine; restore b >/dev/null
    check "$L: deleted once its playlist was, which is back first: back in its place" "$(barname) $(bar)" 'Mine ["a","b","c"]'
  done
  L=${L%, *}
  saved Mine a b c d; delete b; delete d; named Mine Yours >/dev/null; restore b >/dev/null; undo 1
  check "$L: renamed, then a restore and an Undo: each in its place" "$(barname) $(bar)" 'Yours ["a","b","c","d"]'
  saved Mine a b c; delete b; dropped Mine; saveas Mine c d; undo 1; setbar "Mine (2)" a c; restore b >/dev/null
  check "$L: its playlist undone under a free name: back in its place there" "$(barname) $(bar)" 'Mine (2) ["a","b","c"]'
done
SCR=""
start2
saved Mine a b c; delete b
check "another process renames it" "$(U=$U2 TOKEN=$TK2 named Mine Yours)" "200"
setbar Yours a c; restore b >/dev/null
check "renamed by another process: back in its place" "$(barname) $(bar)" 'Yours ["a","b","c"]'
stop2
# a delete held at the bar while the playlist is renamed
saved Mine a b c
exec 9>> "$XDG_CONFIG_HOME/liascape/playlist_state.json.lock"; flock 9
delete b 9>&- & w1=$!
for _ in $(seq 1 50); do [ -e "$LIB/imported/b" ] || break; sleep 0.05; done
[ -e "$LIB/imported/b" ] && bad "the delete never began — proved nothing"
named Mine Yours 9>&- > "$T/named" & w2=$!
sleep 0.5; exec 9>&-; wait $w1 $w2
restore b >/dev/null
check "renamed while the delete ran: back in its place" "$(cat "$T/named") $(barname) $(bar)" '200 Yours ["a","b","c"]'
# …and while the restore runs
stopbe; startbe LIASCAPE_TEST_RESTORE_SLOW=b=1500
saved Mine a b c; delete b; restore b >/dev/null & w1=$!
sleep 0.7; [ -e "$LIB/imported/b" ] && bad "the restore is over already — proved nothing"
named Mine Yours >/dev/null; wait $w1
check "renamed while the restore ran: back in its place" "$(barname) $(bar)" 'Yours ["a","b","c"]'
# a long restore: every item takes 100 ms, 40 of them more than another process waits for a lock. It goes in turns, so a rename
# in the middle is answered while wallpapers still wait in the trash (no time measured: a slow machine only makes the restore longer)
stopbe; many l 40; startbe "LIASCAPE_TEST_RESTORE_SLOW=*=100"; start2
all=$(jq -cn '[range(1; 41) | "l\(.)"]'); mapfile -t LS < <(jq -r '.[]' <<<"$all")
waiting() { find "$TR" -mindepth 3 -maxdepth 3 -path '*/imported/l*' -name '*.meta.json' | wc -l; }
longrestore() { trash | jq -c '{items: [.items[] | select(.title | test("^l[0-9]+$")) | {batch, source, key}]}' > "$T/long"
  curl -s -m 60 -o "$T/longbody" -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' --data @"$T/long" "$U/library/trash/restore" & LR=$!
  for _ in $(seq 1 200); do [ "$(waiting)" -lt 40 ] && return; sleep 0.02; done; bad "the long restore never began — proved nothing"; }
saved Mine a "${LS[@]}" c; post /playlist/save '{"name":"Else","playlist":{"name":"Else","videoPaths":[],"settings":{}}}' >/dev/null
delete "${LS[@]}"; longrestore
named Mine Yours > "$T/named"; w=$(waiting)
check "a long restore: a rename meanwhile is answered before its end" "$(cat "$T/named") $([ "$w" -gt 0 ] && echo waiting)" "200 waiting"
(U=$U2 TOKEN=$TK2 named Else Otherwise) > "$T/named"; w=$(waiting)
check "a long restore: …and another process's of another playlist" "$(cat "$T/named") $([ "$w" -gt 0 ] && echo waiting)" "200 waiting"
wait $LR
check "a long restore: all are back, in their places in the renamed playlist" "$(jq '.restored | length' "$T/longbody") $(barname) $(bar)" "40 Yours $(jq -c '["a"] + . + ["c"]' <<<"$all")"
check "a long restore: nothing is left of its batch" "$(titles) $(waiting)" "[] 0"
stop2
# killed in the middle: what is on the bar stays there, the rest is in the trash with its places
delete "${LS[@]}"; longrestore
for _ in $(seq 1 200); do n=$(bar | jq length); [ "$n" -gt 2 ] || [ "$(waiting)" = 0 ] && break; sleep 0.02; done
kill -9 "$BP"; wait "$BP" $LR 2>/dev/null; BP=""
[ "$(waiting)" -gt 0 ] || bad "the restore was over before it was killed — proved nothing"
startbe; on=$(bar); left=$(trash | jq -c '[.items[].title]')
check "a restore killed between two turns: some are on the bar, the rest is listed, none is lost" \
  "$(jq -cn --argjson on "$on" --argjson left "$left" '[($on | length) > 2, ($left | length) > 0]') $(( $(ls -d "$LIB"/imported/l* | wc -l) + $(jq length <<<"$left") ))" "[true,true] 40"
restore "${LS[@]}" >/dev/null
check "a restore killed between two turns: the rest comes back into its places" "$(barname) $(bar)" \
  "Yours $(jq -cn --argjson all "$all" --argjson on "$on" --argjson left "$left" '["a"] + ($all | map(select(. as $k | ($on + $left) | index($k)))) + ["c"]')"
stopbe; private; rm -rf "$LIB"/imported/l[0-9]*; index imported 'with_entries(select(.key | test("^l[0-9]+$") | not))'; startbe
check "nothing is left in the trash but deleted playlists" "$(titles) $(find "$TR" -mindepth 1 -maxdepth 1 ! -name 'pl-*' | wc -l)" "[] 0"
check "no request gave up on a lock and wrote without it" "$(cat "$LOG" "$T/backend2.log" | grep -c 'FileLock:.*writing unlocked')" "0"
private; rm -rf "$TR"/pl-*; rm -f "$D"/playlists/*.json
stopbe; rm "$XDG_CONFIG_HOME/liascape/screens.json"; startbe; setbar "" a b c d

echo "== copies"
pkg() { sha256sum < "$1/scene.pkg" | cut -c1-12; }
undoall() { local n=0; while [ "$(get /library/undo-depth | jq .depth)" -gt "$1" ] && [ $n -lt 12 ]; do post /library/undo '' >/dev/null; n=$((n + 1)); done; get /library/undo-depth | jq .depth; }
CID=333000000
copies() { # LABEL N RESTORES…: N copies deleted one after another; RESTORES: a copy's number (list restore), "x" (delete it again), "2:n" by the other process
  local label=$1 n=$2 i r d0 want="" live title; shift 2
  CID=$((CID + 1)); d0=$(get /library/undo-depth | jq .depth)
  for i in $(seq 1 "$n"); do scene workshop $CID "C$i"; want="$want $(pkg "$LIB/workshop/$CID")"; delete "C$i"; done
  for r in "$@"; do
    case $r in
      x) delete "$title" ;;
      2:*) title=C${r#2:}; curl -s -m 20 -o "$T/body" -H "X-Liascape-Token: $TK2" -H 'Content-Type: application/json' --data "{\"items\":[$(copyof "$title")]}" "$U2/library/trash/restore"
           live=$(pkg "$LIB/workshop/$CID") ;;
      *) title=C$r; post /library/trash/restore "{\"items\":[$(copyof "$title")]}" >/dev/null; live=$(pkg "$LIB/workshop/$CID") ;;
    esac
  done
  check "$label: Undo comes to an end" "$(undoall "$d0")" "$d0"
  check "$label: every copy's files are still there" "$(for i in $want; do find "$LIB" -path "*/workshop/$CID/scene.pkg" -exec sha256sum {} + | grep -c "^$i"; done | tr '\n' ' ')" "$(for i in $want; do printf '1 '; done)"
  [ -z "${title:-}" ] || check "$label: the chosen one is in the library with its own details" "$(pkg "$LIB/workshop/$CID") $(entry workshop $CID | jq -r .title)" "$live $title"
  check "$label: the others are in the list" "$(trash | jq --arg k $CID '[.items[] | select(.key == $k)] | length')" "$((n - 1))"
}
copyof() { trash | jq -c --arg k "$CID" --arg t "$1" '[.items[] | select(.key == $k and .title == $t)][0] | {batch, source, key}'; }
copies "two, only Undo" 2
copies "two, the older restored" 2 1
copies "two, the newer restored" 2 2
copies "three, only Undo" 3
copies "three, the oldest restored" 3 1
copies "three, the middle one restored" 3 2
copies "three, the newest restored" 3 3
copies "three, the oldest, deleted again, then the middle one" 3 1 x 2
copies "three, the newest, deleted again, then the oldest" 3 3 x 1
start2
copies "two, the older restored by another process" 2 2:1
copies "three, the middle one restored by another process" 3 2:2
copies "three, the oldest by another process, deleted again here, then the newest" 3 2:1 x 3

echo "== meanwhile"
stopbe; startbe LIASCAPE_TEST_TRASH_SLOW=b=2500
meanwhile() { # LABEL URL TOKEN
  setbar "" a b c d; local d0; d0=$(get /library/undo-depth | jq .depth)
  get /library | jq -c '{items: [.[] | select(.title == "a" or .title == "b")] | sort_by(.title)}' > "$T/slow"
  curl -s -m 20 -o /dev/null -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' --data @"$T/slow" "$U/library/trash" & local w=$!
  sleep 1; [ -d "$LIB/imported/b" ] && [ ! -d "$LIB/imported/a" ] || bad "$1: the delete isn't between its two wallpapers — proved nothing"
  curl -s -m 20 -o "$T/body" -H "X-Liascape-Token: $3" -H 'Content-Type: application/json' --data "{\"items\":[$(idof a)]}" "$2/library/trash/restore"
  wait $w
  check "$1: back, and on the bar" "$(said) $(inlib imported/a) $(bar)" '[["a"],[]] yes ["a","c","d"]'
  post /library/undo '' >/dev/null
  check "$1: the Undo step holds the other alone" "$(jq -c '[.ok, .count, .title]' "$T/body") $(bar) $(get /library/undo-depth | jq .depth)" "[true,1,\"b\"] [\"a\",\"b\",\"c\",\"d\"] $d0"
}
meanwhile "a restore during the delete" "$U" "$TOKEN"
meanwhile "a restore by another process during the delete" "$U2" "$TK2"
# one of two can't be trashed (its name is too long for its saved entry) and goes back to its watched folder's, which
# settings.json, a folder by then, can't take: the delete ends all the same, and nobody waits for it for good
LONG=$(printf 'l%.0s' $(seq 250)); CFG=$XDG_CONFIG_HOME/liascape/settings.json; mkdir -p "$T/wf"
video imported "$LONG" "{\"title\":\"long\",\"sourceUrl\":\"import:$T/wf/long.mp4\",\"watchedFrom\":\"$T/wf\"}"
[ -e "$CFG" ] || echo '{}' > "$CFG"; cp "$CFG" "$T/cfg.was"; jq --arg p "$T/wf" '.WatchedFolders = [{Path: $p, Copy: true}]' "$CFG" > "$T/cfg" && cat "$T/cfg" > "$CFG"
get /library | jq -c '{items: [.[] | select(.title == "long" or .title == "b")] | sort_by(.title) | reverse}' > "$T/slow"
curl -s -m 20 -o "$T/slowed" -w '%{http_code}' -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' --data @"$T/slow" "$U/library/trash" > "$T/slowcode" & W=$!
sleep 1; [ "$(jq -c '.WatchedFolders[0].Skip' "$CFG")" = "[\"$T/wf/long.mp4\"]" ] || bad "the watched folder doesn't leave the file out: proved nothing"
mv "$CFG" "$T/cfg.away"; mkdir "$CFG"; wait $W; rmdir "$CFG"; mv "$T/cfg.away" "$CFG"
restore b >/dev/null
check "a delete whose watched folder can't be told what stayed: it ends, and what it took comes back" \
  "$(cat "$T/slowcode") $(jq -c '[.failed[].title]' "$T/slowed") $(said) $(inlib imported/b) $(inlib "imported/$LONG")" '200 ["long"] [["b"],[]] yes yes'
index imported --arg k "$LONG" 'del(.[$k])'; rm -r "${LIB:?}/imported/$LONG"; cat "$T/cfg.was" > "$CFG"
stop2; stopbe; startbe

echo "== undo"
setbar "" a b c d
delete a b
d0=$(get /library/undo-depth | jq .depth)
restore a >/dev/null
check "restored in the run that deleted it: its place is back" "$(bar)" '["a","c","d"]'
check "the Undo step stays for the other" "$(get /library/undo-depth | jq .depth)" "$d0"
post /library/undo '' >/dev/null
check "Undo brings the other alone" "$(jq -c '[.ok, .count, .title, (.failed | length)]' "$T/body")" '[true,1,"b",0]'
check "in its place" "$(bar)" '["a","b","c","d"]'
delete c; restore c >/dev/null
check "the last one of a step takes the step along, and the answer says so" "$(jq .undo.depth "$T/body") $(get /library/undo-depth | jq .depth)" "$((d0 - 1)) $((d0 - 1))"
delete c; ID=$(idof c); post /library/undo '' >/dev/null
check "after an Undo the trash is empty" "$(titles)" '[]'
C=$(sum "$LIB/imported/c")
post /library/trash/restore "{\"items\":[$ID]}" >/dev/null
check "a restore of what an Undo brought back is gone, and changes nothing" "$(jq -c '[.restored, .failed[0].gone]' "$T/body") $(sum "$LIB/imported/c")" "[[],true] $C"
delete a; restore a >/dev/null; delete a; post /library/undo '' >/dev/null
check "restored, deleted again, undone" "$(jq -c '[.ok, .title]' "$T/body") $(own imported a)" "[true,\"a\"] $AE"

echo "== once"
delete a; ID=$(idof a)
start2
check "the second process lists it" "$(curl -s -m 10 -H "X-Liascape-Token: $TK2" "$U2/library/trash" | jq -c '[.items[].title | select(test("^C[0-9]$") | not)]')" '["a"]'
for i in 1 2 3 4 5; do
  curl -s -m 20 -o "$T/once.1$i" -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' --data "{\"items\":[$ID]}" "$U/library/trash/restore" & W="${W:-} $!"
  curl -s -m 20 -o "$T/once.2$i" -H "X-Liascape-Token: $TK2" -H 'Content-Type: application/json' --data "{\"items\":[$ID]}" "$U2/library/trash/restore" & W="$W $!"
done
wait $W
check "ten asks, two processes: back once, gone for the others" "$(cat "$T"/once.* | jq -sc '[([.[].restored[]] | length), ([.[].failed[] | select(.gone)] | length)]')" '[1,9]'
check "its files and its entry whole" "$(sum "$LIB/imported/a") $(own imported a)" "$A $AE"
# the other process restored one an Undo step here still names: the Undo says so, and the step goes
delete b; ID=$(idof b); d1=$(get /library/undo-depth | jq .depth)
curl -s -m 20 -o /dev/null -H "X-Liascape-Token: $TK2" -H 'Content-Type: application/json' --data "{\"items\":[$ID]}" "$U2/library/trash/restore"
post /library/undo '' >/dev/null
check "an Undo of what another process restored" "$(jq -c '[.ok, (.failed | length)]' "$T/body") $(get /library/undo-depth | jq .depth) $(sum "$LIB/imported/b")" "[false,0] $((d1 - 1)) $B"
stop2

echo "== taken"
delete a; video imported a '{"title":"Newcomer","sourceUrl":"https://y.invalid/new"}'
N=$(sum "$LIB/imported/a"); I=$(sha256sum < "$LIB/imported/index.json"); K=$(sum "$TR")
has "the list says which wallpaper has the name" "$(row a | jq -r .blocked)" '"Newcomer"'
restore a >/dev/null
check "a restore is refused" "$(said)" '[[],["a"]]'
has "and says which" "$(reason)" '"Newcomer"'
check "both copies and the index as they were" "$(sum "$LIB/imported/a") $(sha256sum < "$LIB/imported/index.json") $(sum "$TR")" "$N $I $K"
rm -rf "$LIB/imported/a" # its entry alone is left, as while an import puts a folder's new files in place
restore a >/dev/null
check "an index entry alone holds the name too" "$(said) $(inlib imported/a) $(entry imported a | jq -r .title)" '[[],["a"]] no Newcomer'
index imported 'del(.a)'
restore a >/dev/null
check "the name free again: it comes back" "$(said) $(sum "$LIB/imported/a") $(own imported a)" "[[\"a\"],[]] $A $AE"

echo "== again"
again() { # LABEL SOURCE KEY TITLE: what holds it now stays, the trash keeps the old one
  local n i k b; n=$(sum "$LIB/$2/$3"); i=$(sha256sum < "$LIB/$2/index.json"); k=$(sum "$TR"); b=$(bar)
  has "$1: the list says it is in the library again" "$(row "$4" | jq -r .blocked)" "in your library again"
  restore "$4" >/dev/null
  check "$1: refused" "$(said)" "[[],[\"$4\"]]"
  check "$1: the new copy, its entry and the bar unchanged, the old one still in the trash" "$(sum "$LIB/$2/$3") $(sha256sum < "$LIB/$2/index.json") $(sum "$TR") $(bar)" "$n $i $k $b"
}
scene workshop 111000111 "Scene One"; OLD=$(sum "$LIB/workshop/111000111"); OE=$(own workshop 111000111)
delete "Scene One"; stopbe; startbe
scene workshop 111000111 "Scene One Again"; index workshop '."111000111".volume = 77'
again "the same Workshop id downloaded again" workshop 111000111 "Scene One"
delete "Scene One Again"
restore "Scene One" >/dev/null
check "the new one deleted: the old one comes back" "$(said) $(sum "$LIB/workshop/111000111") $(own workshop 111000111)" "[[\"Scene One\"],[]] $OLD $OE"
check "the newer copy is in the trash" "$(titles)" '["Scene One Again"]'
scene workshop 111000222 "Scene Two"; delete "Scene Two"
mkdir -p "$WE/111000222"; cp "$LIB"/workshop/111000111/* "$WE/111000222/"; mkdir -p "$LIB/local"; ln -s "$WE/111000222" "$LIB/local/111000222"
index local '."111000222" = {title: "Scene Two by Steam", workshopId: "111000222", isScene: true, volume: 12}'
mkdir -p "$LIB/workshop"; again "the same Workshop id through Steam" local 111000222 "Scene Two"
check "…and no second copy of it" "$(inlib workshop/111000222)" "no"
# a file imported again by the real import
head -c 15000 /dev/urandom > "$T/movie.mp4"
post /library/import "$(jq -cn --arg p "$T/movie.mp4" '{path: $p, title: "movie"}')" >/dev/null
MT=$(get /library | jq -r '[.[] | select(.videoPath | contains("/imported/movie"))][0].title')
if [ "$MT" != null ] && [ -n "$MT" ]; then
  MK=$(get /library | jq -r '[.[] | select(.videoPath | contains("/imported/movie"))][0].videoPath | split("/")[-2]')
  index imported --arg k "$MK" '.[$k].volume = 5'; delete "$MT"
  post /library/import "$(jq -cn --arg p "$T/movie.mp4" '{path: $p, title: "movie"}')" >/dev/null
  index imported --arg k "$MK" '.[$k].volume = 66'
  again "the same file imported again" imported "$MK" "$MT"
else bad "the import of $T/movie.mp4 gave no library item: $(cat "$T/body")"; fi

echo "== between"
between() { # LABEL MAKE CHECK: MAKE takes imported/f's name while the restore waits between its check and its move
  local k; k=$(sum "$TR")
  local ids; ids=$(trash | jq -c '{items: [.items[] | select(.title == "f") | {batch, source, key}]}')
  curl -s -m 20 -o "$T/between" -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' --data "$ids" "$U/library/trash/restore" & local w=$!
  sleep 0.8; [ -e "$LIB/imported/f" ] && bad "$1: the restore was over before the name was taken — proved nothing"
  eval "$2"; wait $w
  check "$1: refused" "$(jq -c '[(.restored | length), .failed[0].title, .failed[0].gone]' "$T/between")" '[0,"f",false]'
  check "$1: what took the name is untouched" "$(eval "$3")" "$4"
  check "$1: the trash as it was, no entry in the index" "$(sum "$TR") $(entry imported f)" "$k \"none\""
  rm -rf "$LIB/imported/f"
}
video imported f; F=$(sum "$LIB/imported/f"); delete f; stopbe; startbe LIASCAPE_TEST_RESTORE_SLOW=f=2000
between "a download's folder" 'mkdir "$LIB/imported/f"; echo new > "$LIB/imported/f/f.mp4"' 'cat "$LIB/imported/f/f.mp4"' new
between "a folder just made" 'mkdir "$LIB/imported/f"' 'ls -A "$LIB/imported/f" | wc -l' 0
between "a link whose target is gone" 'ln -s /nowhere/f "$LIB/imported/f"' 'readlink "$LIB/imported/f"' /nowhere/f
restore f >/dev/null
check "then it comes back whole" "$(said) $(sum "$LIB/imported/f")" "[[\"f\"],[]] $F"
stopbe; startbe

echo "== busy"
video imported busy; BY=$(sum "$LIB/imported/busy"); delete busy; K=$(sum "$TR"); LK=$XDG_DATA_HOME/liascape/trash-restore.lock
hold() { flock "$LK" sleep 60 & HP=$!; sleep 0.3; flock -n "$LK" true && bad "the lock isn't held: proved nothing"; }
letgo() { pkill -P $HP 2>/dev/null; wait $HP 2>/dev/null; }
hold; restore busy >/dev/null
check "a restore while another process holds the lock: refused with why, the trash as it was" \
  "$(said) $(reason) $(inlib imported/busy) $(sum "$TR")" "[[],[\"busy\"]] Another Liascape window or command is restoring something right now. Try again in a moment. no $K"
d0=$(get /library/undo-depth | jq .depth); post /library/undo '' >/dev/null
check "…an Undo: nothing moved, its step stays" "$(jq -c '[.ok, [.failed[].title]]' "$T/body") $(inlib imported/busy) $(sum "$TR") $(get /library/undo-depth | jq .depth)" "[false,[\"busy\"]] no $K $d0"
rec=$(find "$TR" -name busy.meta.json); mv "${rec%.meta.json}" "$LIB/imported/busy"; trash >/dev/null
check "…one cut short: its record stays" "$([ -e "$rec" ] && echo record)" record
# (the library's read gave the folder an entry of its own meanwhile, which would hold the name)
letgo; mv "$LIB/imported/busy" "${rec%.meta.json}"; index imported 'del(.busy)'; restore busy >/dev/null
check "let go: it comes back whole" "$(said) $(reason) $(sum "$LIB/imported/busy")" "[[\"busy\"],[]]  $BY"

echo "== old"
video imported g '{"title":"Old One","sourceUrl":"https://x.invalid/g","volume":9}'; G=$(sum "$LIB/imported/g"); GE=$(entry imported g)
mkdir -p "$TR/0ld00000" "$TR/01dba7c4/imported"; rmdir "$TR/0ld00000"
jq -c '{Source: "imported", Key: "g", IsScene: false, Meta: {Title: .g.title, SourceUrl: .g.sourceUrl, Volume: .g.volume, IsScene: false, Crashed: false, Whitelist: false}, Raw: null, RawField: null}' "$LIB/imported/index.json" > "$TR/01dba7c4/imported/g.meta.json"
mv "$LIB/imported/g" "$TR/01dba7c4/imported/g"; index imported 'del(.g)'; touch -d '2026-03-04 05:06:07 UTC' "$TR/01dba7c4/imported/g.meta.json"
check "an earlier build's batch: its index title, the time its record was written" "$(row "Old One" | jq -c '[.key, .deletedAt[0:19], .blocked]')" '["g","2026-03-04T05:06:07",null]'
restore "Old One" >/dev/null
check "restored" "$(said) $(sum "$LIB/imported/g") $(entry imported g | jq -c '[.title, .volume]')" "[[\"Old One\"],[]] $G $(jq -c '[.title, .volume]' <<<"$GE")"

echo "== hidden"
BEFORE=$(titles)
mkdir -p "$TR/import-0badcafe/imported/x" "$TR/download-$(printf 'a%.0s' $(seq 32))" "$TR/redl-old-0badcafe" "$TR/pl-0badcafe" "$TR/deadbeef/imported" "$T/theirs/imported/x"
echo '{"Source":"imported","Key":"x","IsScene":false}' | tee "$TR/import-0badcafe/imported/x.meta.json" "$TR/deadbeef/imported/x.meta.json" > "$T/theirs/imported/x.meta.json"
echo '{}' > "$TR/pl-0badcafe/playlist.json"; ln -s "$T/theirs" "$TR/abcdef01"
check "staging, a saved playlist, a record with no folder, a link: none is a deleted wallpaper" "$(titles)" "$BEFORE"
post /library/trash/restore '{"items":[{"batch":"abcdef01","source":"imported","key":"x"}]}' >/dev/null
check "a batch that is a link leads nowhere" "$(jq -c '.failed[0].gone' "$T/body") $(inlib imported/x) $([ -d "$T/theirs/imported/x" ] && echo there)" "true no there"

echo "== torn"
video imported h; delete h; rec=$(find "$TR" -name h.meta.json); cp "$rec" "$T/h.keep"; echo '{"Sour' > "$rec"
check "a torn record is listed by its name, with why" "$(row h | jq -c '[.key, (.blocked | length > 0)]')" '["h",true]'
restore h >/dev/null
check "and stays" "$(said) $(inlib imported/h) $(row h | jq -r .key)" '[[],["h"]] no h'
cp "$T/h.keep" "$rec"; restore h >/dev/null
check "readable again: back" "$(said) $(inlib imported/h)" '[["h"],[]] yes'

echo "== refused"
delete h; b=$(idof h | jq -r .batch); K=$(sum "$TR"); mkdir -p "$T/outside"; echo mine > "$T/outside/mine"
refuse() { check "$1 → 400" "$(post /library/trash/restore "$2")" "400"; }
refuse "a key with a path" "{\"items\":[{\"batch\":\"$b\",\"source\":\"imported\",\"key\":\"../../../../outside\"}]}"
refuse "a key \"..\"" "{\"items\":[{\"batch\":\"$b\",\"source\":\"imported\",\"key\":\"..\"}]}"
refuse "a source that is no source" "{\"items\":[{\"batch\":\"$b\",\"source\":\"../imported\",\"key\":\"h\"}]}"
refuse "a batch with a path" "{\"items\":[{\"batch\":\"../.trash/$b\",\"source\":\"imported\",\"key\":\"h\"}]}"
refuse "staging as a batch" '{"items":[{"batch":"import-0badcafe","source":"imported","key":"x"}]}'
refuse "one bad name among good ones" "{\"items\":[{\"batch\":\"$b\",\"source\":\"imported\",\"key\":\"h\"},{\"batch\":\"$b\",\"source\":\"imported\",\"key\":\"/etc\"}]}"
refuse "no names" '{"items":[]}'
refuse "an empty body" '{}'
check "nothing moved" "$(sum "$TR") $(inlib imported/h) $(cat "$T/outside/mine")" "$K no mine"
check "without the token: 401" "$(curl -s -o /dev/null -w '%{http_code}' -m 5 "$U/library/trash")" "401"

echo "== index"
cp "$LIB/imported/index.json" "$T/index.keep"; rm "$LIB/imported/index.json"; ln -s /proc/self/mem "$LIB/imported/index.json"
restore h >/dev/null
check "an index that can't be read: refused with why, its folder still in the trash" "$(said) $([ -n "$(reason)" ] && echo why) $(inlib imported/h) $(sum "$TR")" "[[],[\"h\"]] why no $K"
rm "$LIB/imported/index.json"; cp "$T/index.keep" "$LIB/imported/index.json"
restore h >/dev/null
check "readable again: back" "$(said) $(inlib imported/h)" '[["h"],[]] yes'
# a mount point can't be replaced: the index can be read, never written, while folders still move
stick() { mount --bind "$LIB/imported/index.json" "$LIB/imported/index.json" || bad "can't make the index unwritable: proved nothing"; }
unstick() { umount "$LIB/imported/index.json"; }
H1=$(sum "$LIB/imported/h"); HE=$(own imported h); HR=$(entry imported h)
stick; delete h
check "a delete that can't write the index: named in failed, the wallpaper in the library, nothing in the trash" \
  "$(jq -c '[.failed[].title]' "$T/body") $(sum "$LIB/imported/h") $(own imported h) $(row h)" "[\"h\"] $H1 $HE null"
unstick; delete h; K=$(sum "$TR"); stick; restore h >/dev/null
check "an index that can be read but not written: refused with why, folder and record back in the trash, no entry" \
  "$(said) $(reason) $(inlib imported/h) $(sum "$TR") $(entry imported h)" "[[],[\"h\"]] Your library's index couldn't be written. It is still in the trash. no $K \"none\""
unstick
# a delete killed after the folder's move: its entry is still in the index file
rec=$(find "$TR" -name h.meta.json); index imported --argjson e "$HR" '.h = $e'; stopbe; startbe
check "the entry a delete cut short left doesn't hold the name" "$(row h | jq -c .blocked)" "null"
restore h >/dev/null
check "…it comes back whole" "$(said) $(sum "$LIB/imported/h") $(own imported h)" "[[\"h\"],[]] $H1 $HE"

echo "== cut short"
video imported i; index imported '.i.volume = 33 | .i.speed = 1.5'; I1=$(sum "$LIB/imported/i"); IE=$(own imported i)
delete i; stopbe; rec=$(find "$TR" -name i.meta.json); jq -c '.Returning = true' "$rec" > "$T/rec"; cp "$T/rec" "$rec"; mv "${rec%.meta.json}" "$LIB/imported/i"; startbe
check "a restore killed before its entry was written: the next start writes it" "$(own imported i) $(sum "$LIB/imported/i") $([ -e "$rec" ] && echo record)" "$IE $I1 "
delete i; stopbe; rec=$(find "$TR" -name i.meta.json); mv "${rec%.meta.json}" "$T/i.away"; mkdir "$LIB/imported/i"; echo new > "$LIB/imported/i/i.mp4"; startbe; trash >/dev/null
check "another folder of that name gets nothing of it" "$(entry imported i | jq -r '.volume? // "none"') $(cat "$LIB/imported/i/i.mp4") $([ -e "$rec" ] && echo record)" "none new record"
stopbe; rm -r "$LIB/imported/i"; mv "$T/i.away" "${rec%.meta.json}"; index imported 'del(.i)'; startbe
restore i >/dev/null

# the same by a real kill, of an Undo between its folder's move and its entry
killbe() { kill -9 "$BP" 2>/dev/null; wait "$BP" 2>/dev/null; BP=""; }
stopbe; startbe LIASCAPE_TEST_UNDO_HELD=i=20000; delete i
curl -s -m 20 -o /dev/null -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' --data '' "$U/library/undo" & w=$!
for _ in $(seq 1 50); do [ -d "$LIB/imported/i" ] && break; sleep 0.1; done
[ -d "$LIB/imported/i" ] && [ "$(entry imported i)" = '"none"' ] || bad "the Undo isn't between its move and its entry — proved nothing"
killbe; wait $w; startbe
check "an Undo killed before its entry was written: the wallpaper is back whole" "$(own imported i) $(sum "$LIB/imported/i") $(row i)" "$IE $I1 null"

echo "== delete cut short"
stopbe; startbe LIASCAPE_TEST_TRASH_HELD=q=20000
video imported q; index imported '.q.volume = 61'; Q1=$(sum "$LIB/imported/q"); QE=$(own imported q)
get /library | jq -c '{items: [.[] | select(.title == "q")]}' > "$T/held"
curl -s -m 20 -o /dev/null -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' --data @"$T/held" "$U/library/trash" & w=$!
for _ in $(seq 1 50); do [ -n "$(find "$TR" -name q.meta.json)" ] && break; sleep 0.1; done
[ -n "$(find "$TR" -name q.meta.json)" ] && [ -d "$LIB/imported/q" ] || bad "the delete isn't between its record and its move — proved nothing"
killbe; wait $w; startbe
check "killed before its folder moved: the next start ends it, the wallpaper is in the trash alone" \
  "$(row q | jq -c '[.key, .blocked]') $(entry imported q) $(inlib imported/q) $(get /library | jq '[.[] | select(.title == "q")] | length')" '["q",null] "none" no 0'
restore q >/dev/null
check "…and comes back whole" "$(said) $(sum "$LIB/imported/q") $(own imported q)" "[[\"q\"],[]] $Q1 $QE"
delete q; stopbe; rec=$(find "$TR" -name q.meta.json); jq -c .Meta "$rec" > "$T/meta"
# (the record's own entry as an index holds it: no nulls, camelCase)
index imported --slurpfile e "$T/meta" '.q = ($e[0] | with_entries(select(.value != null) | .key |= (.[:1] | ascii_downcase) + .[1:]))'; startbe
check "killed before its entry left the index: the next start takes it out" "$(entry imported q) $(row q | jq -c .key)" '"none" "q"'
restore q >/dev/null
check "…and it comes back whole" "$(said) $(sum "$LIB/imported/q") $(own imported q)" "[[\"q\"],[]] $Q1 $QE"

echo "== list during a delete"
stopbe; startbe LIASCAPE_TEST_TRASH_HELD=m=2500; start2
heldlist() { # LABEL URL TOKEN
  local w r m me; video imported m; index imported '.m.volume = 44'; m=$(sum "$LIB/imported/m"); me=$(own imported m)
  get /library | jq -c '{items: [.[] | select(.title == "m")]}' > "$T/held"
  curl -s -m 20 -o /dev/null -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' --data @"$T/held" "$U/library/trash" & w=$!
  sleep 1; [ -n "$(find "$TR" -name m.meta.json)" ] && [ -d "$LIB/imported/m" ] || bad "$1: the delete isn't between its record and its move — proved nothing"
  curl -s -m 20 -o /dev/null -H "X-Liascape-Token: $3" "$2/library/trash" & r=$!
  wait $w $r
  check "$1: the deleted wallpaper is in the list, its entry out of the index" "$(row m | jq -c '[.key, .blocked]') $(entry imported m) $(inlib imported/m)" '["m",null] "none" no'
  restore m >/dev/null
  check "$1: and comes back whole" "$(said) $(sum "$LIB/imported/m") $(own imported m)" "[[\"m\"],[]] $m $me"
}
heldlist "the list read during a delete" "$U" "$TOKEN"
heldlist "the list read by another process during a delete" "$U2" "$TK2"

echo "== delete during an Undo"
stopbe; startbe LIASCAPE_TEST_UNDO_HELD=n=2500
video imported n; index imported '.n.volume = 55'; N=$(sum "$LIB/imported/n"); NE=$(own imported n)
get /library | jq -c '{items: [.[] | select(.title == "n")]}' > "$T/held"
delete n
curl -s -m 20 -o /dev/null -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' --data '' "$U/library/undo" & w=$!
sleep 1; [ -d "$LIB/imported/n" ] && [ "$(entry imported n)" = '"none"' ] || bad "the Undo isn't between its move and its entry — proved nothing"
curl -s -m 20 -o /dev/null -H "X-Liascape-Token: $TK2" -H 'Content-Type: application/json' --data @"$T/held" "$U2/library/trash"
wait $w
check "deleted by another process during its Undo: in the list, nothing left in the index" "$(row n | jq -c '[.key, .blocked]') $(entry imported n) $(inlib imported/n)" '["n",null] "none" no'
restore n >/dev/null
check "deleted by another process during its Undo: comes back whole" "$(said) $(sum "$LIB/imported/n") $(own imported n)" "[[\"n\"],[]] $N $NE"
stop2; stopbe; startbe

echo "== link in its place"
order() { get /playlist/state | jq -c '[.videoPaths[] | split("/") | .[-2:] | join("/")]'; }
bars() { post /playlist/state "$(jq -cn --arg l "$LIB" '{videoPaths: [$ARGS.positional[] | $l + "/" + .], name: null}' --args "$@")" >/dev/null; }
undo() { curl -s -m 20 -o "$T/body" -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' --data '' "$U/library/undo"; }
# linked ID TITLE: the library's own copy deleted while Steam still has the item, whose folder the sync then links
linked() {
  scene local "$1" "$2"; mkdir -p "$WE/$1"; cp "$LIB/local/$1"/* "$WE/$1/"
  OWN=$(sum "$LIB/local/$1"); OWNE=$(own local "$1"); bars imported/c/c.mp4 "local/$1" imported/d/d.mp4
  delete "$2"; post /library/sync '' >/dev/null; index local --arg k "$1" '.[$k].volume = 88'
  [ "$(readlink "$LIB/local/$1")" = "$WE/$1" ] || bad "$2: the sync made no link — proved nothing"
}
# back LABEL ID TITLE: its own files with its own details in the library, nothing of it in the trash, Steam's folder untouched
back() {
  local s; s=$(sum "$WE/$2"); [ -e "$WE/$2" ] && [ "$s" != "$OWN" ] && bad "$1: Steam's folder has changed"
  rm -rf "${WE:?}/$2" "$T/away"  # Steam removes its folder
  check "$1: the wallpaper outlives Steam's folder, whole and with its details" \
    "$([ -L "$LIB/local/$2" ] && echo link) $(sum "$LIB/local/$2") $(own local "$2") $(get /library | jq --arg t "$3" '[.[] | select(.title == $t)] | length')" " $OWN $OWNE 1"
  check "$1: nothing of it is left in the trash" "$(row "$3") $(find "$TR" -name "*$2*")" "null "
}
linked 444000001 "Kept One"; undo
check "Undo over Steam's link: back, in its place on the bar" "$(jq -c '[.ok, (.failed | length)]' "$T/body") $(order)" '[true,0] ["c/c.mp4","local/444000001","d/d.mp4"]'
back "Undo over Steam's link" 444000001 "Kept One"
linked 444000002 "Kept Two"
check "the list offers it" "$(row "Kept Two" | jq -c '[.link, .blocked]')" '[false,null]'
restore "Kept Two" >/dev/null
check "restored from the list over Steam's link: back, in its place on the bar" "$(said) $(order)" '[["Kept Two"],[]] ["c/c.mp4","local/444000002","d/d.mp4"]'
back "restored from the list" 444000002 "Kept Two"
linked 444000003 "Kept Three"; mv "$WE" "$T/away"; mkdir "$WE"; undo
back "Undo while the link's drive is away" 444000003 "Kept Three"
mkdir -p "$WE"
linked 444000004 "Kept Four"; rm -r "${WE:?}/444000004"; restore "Kept Four" >/dev/null
check "from the list, Steam's folder gone already" "$(said)" '[["Kept Four"],[]]'
back "from the list, Steam's folder gone" 444000004 "Kept Four"

# a move that fails, and an index that can't be written: the folder in the trash, the link and its entry in the library
fails() { # LABEL ID TITLE HOW…: `undo` or `restore TITLE`
  local l=$1 i=$2 t=$3 b; shift 3; b="$(readlink "$LIB/local/$i") $(sha256sum < "$LIB/local/index.json") $(sum "$(dirname "$(find "$TR" -name "$i.meta.json")")/$i")"
  "$@" >/dev/null
  check "$l: the link and its entry stay, the folder is in the trash and listed" "$(readlink "$LIB/local/$i") $(sha256sum < "$LIB/local/index.json") $(sum "$(dirname "$(find "$TR" -name "$i.meta.json")")/$i") $(find "$TR" -name ".*$i*") $(row "$t" | jq -c '[.key, .link, .blocked]')" "$b  [\"$i\",false,null]"
}
swaps() { # LABEL ID TITLE: whichever way the file system swaps
  linked "$2" "$3"; local f; f=$(find "$TR" -type d -name "$2")
  mount --bind "$f" "$f" || bad "can't make the move fail: proved nothing"
  fails "$1: an Undo whose move fails" "$2" "$3" undo
  fails "$1: a restore whose move fails" "$2" "$3" restore "$3"
  umount "$f"
  mount --bind "$LIB/local/index.json" "$LIB/local/index.json" || bad "can't make the index unwritable: proved nothing"
  fails "$1: an Undo that can't write the index" "$2" "$3" undo
  fails "$1: a restore that can't write the index" "$2" "$3" restore "$3"
  umount "$LIB/local/index.json"
  undo; back "$1: the next Undo" "$2" "$3"
}
swaps "one step" 444000005 "Kept Five"
stopbe; startbe LIASCAPE_TEST_NO_EXCHANGE=1
swaps "in three moves" 444000006 "Kept Six"

# killed: nothing is lost, and the next start ends it (an Undo) or takes it back
killed() { # LABEL ID TITLE HOOK [VAR=value]
  linked "$2" "$3"; stopbe; startbe "$4=$2=20000" ${5:-}
  local id w; id=$(idof "$3")
  curl -s -m 20 -o /dev/null -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' --data "{\"items\":[$id]}" "$U/library/trash/restore" & w=$!
  for _ in $(seq 1 50); do grep -q '"Returning":true' "$(find "$TR" -name "$2.meta.json")" && break; sleep 0.1; done; sleep 0.3
  STATE="$([ -L "$LIB/local/$2" ] && echo link || { [ -d "$LIB/local/$2" ] && echo folder || echo nothing; }) $(entry local "$2" | jq .volume)"
  killbe; wait $w; startbe; trash >/dev/null
}
killed "killed with the link away" 444000007 "Kept Seven" LIASCAPE_TEST_SWAP_LINK_AWAY LIASCAPE_TEST_NO_EXCHANGE=1
check "killed with the link away: it is the library's again, the folder listed" \
  "$STATE, $(readlink "$LIB/local/444000007") $(entry local 444000007 | jq .volume) $(row "Kept Seven" | jq -c '[.link, .blocked]') $(find "$TR" -name '.*444000007*')" "nothing 88, $WE/444000007 88 [false,null] "
restore "Kept Seven" >/dev/null; back "…and it can be restored" 444000007 "Kept Seven"
killed "killed with the folder moved" 444000008 "Kept Eight" LIASCAPE_TEST_SWAP_FOLDER_MOVED LIASCAPE_TEST_NO_EXCHANGE=1
check "killed with the folder moved: that was between" "$STATE" "folder 88"
back "killed with the folder moved, the next start" 444000008 "Kept Eight"
killed "killed before its entry" 444000009 "Kept Nine" LIASCAPE_TEST_RESTORE_MOVED
check "killed before its entry was written: that was between" "$STATE" "folder 88"
back "killed before its entry was written, the next start" 444000009 "Kept Nine"

# the other Workshop folder: a download of its own (workshop/) deleted, then the same item subscribed (local/, a link)
other() { # ID TITLE
  scene workshop "$1" "$2"; mkdir -p "$WE/$1"; cp "$LIB/workshop/$1"/* "$WE/$1/"; OWN=$(sum "$LIB/workshop/$1"); OWNE=$(own workshop "$1")
  delete "$2"; post /library/sync '' >/dev/null; bars imported/c/c.mp4 "local/$1" imported/d/d.mp4
  [ -L "$LIB/local/$1" ] || bad "$2: the sync made no link — proved nothing"
}
other 444000010 "Kept Ten"; undo
check "Undo while Steam has it in the other Workshop folder: it isn't there twice, the deleted one stays listed" \
  "$(jq -c '[.ok, (.failed | length)]' "$T/body") $(inlib workshop/444000010) $(inlib local/444000010) $(row "Kept Ten" | jq -c '[.source, .blocked != null]')" '[false,1] no yes ["workshop",true]'
rm -r "${WE:?}/444000010"
check "Steam's folder gone: the list offers it" "$(row "Kept Ten" | jq -c .blocked)" null
restore "Kept Ten" >/dev/null
check "…it comes back alone, whole, where the link stood on the bar" \
  "$(said) $(sum "$LIB/workshop/444000010") $(own workshop 444000010) $([ -L "$LIB/local/444000010" ] && echo link) $(entry local 444000010) $(order)" \
  "[[\"Kept Ten\"],[]] $OWN $OWNE  \"none\" [\"c/c.mp4\",\"workshop/444000010\",\"d/d.mp4\"]"
other 444000011 "Kept Eleven"; rm -r "${WE:?}/444000011"; undo
check "Undo over a link that leads nowhere in the other folder: back alone, whole" \
  "$(sum "$LIB/workshop/444000011") $(own workshop 444000011) $([ -L "$LIB/local/444000011" ] && echo link) $(entry local 444000011) $(order)" "$OWN $OWNE  \"none\" [\"c/c.mp4\",\"workshop/444000011\",\"d/d.mp4\"]"
scene workshop 444000012 "Both A"; mkdir -p "$WE/444000012"; cp "$LIB/workshop/444000012"/* "$WE/444000012/"; ln -s "$WE/444000012" "$LIB/local/444000012"
index local '."444000012" = {title: "Both B", workshopId: "444000012", isScene: true}'
delete "Both A" "Both B"; undo
check "both deleted together: Undo brings back both" "$(jq -c '[.count, (.failed | length)]' "$T/body") $(inlib workshop/444000012) $(inlib local/444000012)" "[2,0] yes yes"
# an imported folder's link: only the same source's; the user's own folder it leads to is never touched
mine() { mkdir -p "$T/mine"; echo "$1" > "$T/mine/mine.mp4"; ln -s "$T/mine" "$LIB/imported/z"; index imported --arg u "$2" '.z = {title: "z", sourceUrl: $u}'; MINE=$(sum "$T/mine"); }
video imported z '{"title":"z","sourceUrl":"/x/z"}'; Z=$(sum "$LIB/imported/z"); delete z; mine other /x/other; undo
check "another wallpaper's link: Undo leaves it" "$(readlink "$LIB/imported/z") $(entry imported z | jq -r .sourceUrl) $(row z | jq -r .source)" "$T/mine /x/other imported"
rm "$LIB/imported/z"; mine same /x/z; restore z >/dev/null
check "the same wallpaper's link: the folder is back, the user's own untouched" "$(said) $(sum "$LIB/imported/z") $([ "$(sum "$T/mine")" = "$MINE" ] && echo same)" "[[\"z\"],[]] $Z same"

echo "== unread"
mv "$TR" "$T/trash.keep"
check "no trash at all is an empty list" "$(trash | jq -c .)" '{"items":[],"playlists":[]}'
echo x > "$TR"
check "a trash that can't be read: 500 with words" "$(curl -s -o "$T/body" -w '%{http_code}' -m 5 -H "X-Liascape-Token: $TOKEN" "$U/library/trash") $(jq -r .error "$T/body")" "500 what you deleted can't be read"
rm "$TR"; mv "$T/trash.keep" "$TR"

echo "== steam"
Q=$XDG_CONFIG_HOME/liascape/workshop_unsub.json
mkdir -p "$WE/222000333"; cp "$LIB"/workshop/111000111/* "$WE/222000333/"; ln -s "$WE/222000333" "$LIB/local/222000333"
index local '."222000333" = {title: "Steams", workshopId: "222000333", isScene: true, volume: 21}'
DEL=/workshop/delete-from-source delete Steams
check "its unsubscribe waits" "$(jq -c '.Pending' "$Q")" '["222000333"]'
restore Steams >/dev/null
check "restored in time: the unsubscribe is taken back" "$(said) $(jq -c '[.Pending, .Blocked]' "$Q") $(readlink "$LIB/local/222000333")" "[[\"Steams\"],[]] [[],[]] $WE/222000333"
delete Steams; rm -rf "$WE/222000333"; stopbe; startbe
check "Steam has removed its files: listed, a link of no size, with what a restore means" "$(row Steams | jq -c '[.link, .diskBytes, .blocked, (.note | contains("Steam"))]')" '[true,0,null,true]'
restore Steams >/dev/null
check "back as the link it was, waiting for Steam" "$(jq -c '[.restored[0].title, .restored[0].waits]' "$T/body") $(readlink "$LIB/local/222000333") $(entry local 222000333 | jq .volume)" "[\"Steams\",true] $WE/222000333 21"

# Wallpaper Engine in another Steam library since, the old folder still there
WE2=$T/steam2/steamapps/workshop/content/431960; mkdir -p "$WE2" "$WE/222000444"; cp "$LIB"/workshop/111000111/* "$WE/222000444/"; ln -s "$WE/222000444" "$LIB/local/222000444"
index local '."222000444" = {title: "Moved", workshopId: "222000444", isScene: true, volume: 22}'
moved() { stopbe; jq --arg w "$1" '.WorkshopFolder = $w' "$XDG_CONFIG_HOME/liascape/settings.json" > "$T/set" && cp "$T/set" "$XDG_CONFIG_HOME/liascape/settings.json"; startbe; }
delete Moved; mv "$WE/222000444" "$WE2/"; moved "$WE2"
check "Steam has it in another library now: nothing to say" "$(row Moved | jq -c '[.blocked, .note]')" "[null,null]"
restore Moved >/dev/null
check "the restored link leads there, and the library lists it" "$(jq -c '.restored[0].waits' "$T/body") $(readlink "$LIB/local/222000444") $(get /library | jq -c '[.[] | select(.title == "Moved") | .volumeOverride // .volume] | length')" "false $WE2/222000444 1"
rm "$LIB/local/222000444"; ln -s "$WE/222000444" "$LIB/local/222000444"; mkdir "$WE/222000444"; cp "$WE2"/222000444/* "$WE/222000444/"
delete Moved; rm -rf "$WE/222000444" "$WE2/222000444"; stopbe; startbe
restore Moved >/dev/null
check "Steam has removed it: the link leads to where Steam downloads it now" "$(jq -c '.restored[0].waits' "$T/body") $(readlink "$LIB/local/222000444")" "true $WE2/222000444"
# a link the user made to a folder of their own, gone since, named like an item Steam has
mkdir -p "$T/mine/222000555" "$WE2/222000555"; cp "$LIB"/workshop/111000111/* "$T/mine/222000555/"; ln -s "$T/mine/222000555" "$LIB/local/222000555"
index local '."222000555" = {title: "Mine", workshopId: "222000555", isScene: true, volume: 23}'
delete Mine; rm -rf "$T/mine/222000555"; cp "$LIB"/workshop/111000111/* "$WE2/222000555/"; stopbe; startbe
check "a link to the user's own folder, gone since: nothing said of Steam" "$(row Mine | jq -c .note)" '"The files it links to can'"'"'t be found now."'
restore Mine >/dev/null
check "…restored, it leads where the user pointed it" "$(jq -c '.restored[0].waits' "$T/body") $(readlink "$LIB/local/222000555")" "false $T/mine/222000555"
# the Wallpaper Engine folder has any name, and the user moved it and changed the setting while the wallpaper was in the trash
W1=$T/disk-a/wallpapers W2=$T/disk-b/wallpapers; mkdir -p "$W1/222000666" "$T/disk-b"; cp "$LIB"/workshop/111000111/* "$W1/222000666/"
moved "$W1"; post /library/sync '{}' >/dev/null
check "(a sync links it)" "$(readlink "$LIB/local/222000666")" "$W1/222000666"
index local '."222000666".title = "Custom"'
delete Custom; mv "$W1" "$W2"; moved "$W2"
check "its folder moved and the setting changed: nothing to say" "$(row Custom | jq -c '[.blocked, .note]')" "[null,null]"
restore Custom >/dev/null
check "…restored, it leads to the folder of today" "$(jq -c '.restored[0].waits' "$T/body") $(readlink "$LIB/local/222000666")" "false $W2/222000666"
mv "$W2" "$W1"; moved "$W1"; post /library/sync '{}' >/dev/null
check "…and follows when that moves too" "$(readlink "$LIB/local/222000666")" "$W1/222000666"

echo "== nothing deleted"
check "every wallpaper that wasn't restored is still in the trash" "$(titles | jq -c sort)" "$(jq -cn --arg m "${MT:-}" '["Scene One Again", "Scene Two", $m] | sort')"
stopbe

echo "RESULT pass=$PASS fail=$FAIL"
[ $FAIL = 0 ]
