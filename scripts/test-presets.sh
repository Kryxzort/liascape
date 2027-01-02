#!/usr/bin/env bash
# Hermetic test of Wallpaper Engine presets in the library (src/backend/Helpers/Presets.cs, LibraryService):
#  1. library: a preset folder (project.json: no `type`, a `preset` object, the base's Workshop id as `dependency`) lists
#     as its own scene item (`isPreset`, `baseWorkshopId`, its own title and preview, nothing borrowed from the base),
#     linked to its base scene by Workshop id whatever form the base has (a `local/<id>` link, the library's own copy at
#     that path once Steam's folder is gone, `workshop/<id>`, an `imported/` folder with that Workshop id), greyed with
#     its reason when it can't play (no base, a malformed preset file, a base that is a preset / a video / a web
#     wallpaper; a legacy settings file changes none of it); the WE auto-import brings presets in only with scene support on; a preset added from
#     Browse's "Wallpaper Engine (Local)" brings its base from that folder the same way (a link), one whose base isn't
#     there needs it, one whose base there is a web wallpaper says so when that folder's project.json names the id (never
#     added); a scene base landing beats a saved non-scene kind; trashing a preset leaves its base alone.
#     A preset in the library before its base: the page's wait for it (POST /library/preset-base) ends once the base is there,
#     was given up or the preset is deleted, and holds up no apply, settings save or stop.
#  2. layered properties (SceneProperties): a preset's sidebar lists its base's properties with the preset's values as
#     their defaults (conditions read them too); the card's own tweaks go to the preset's index entry only (a tweak equal
#     to the preset's value drops, Reset returns to it); the base's tweaks never reach the preset or the other way round;
#     no base → no properties and a tweak is refused. Loudness per item: a preset's offline estimate runs on its base's
#     folder with its merged map and lands under its own path (the stub player answers `scene-loudness`). A bool saved
#     as 0 / 1 reads as false / true. Preset images and videos: a scenetexture value `files/<name>` goes to the player as
#     the image's or video's real path inside the preset's own folder (a video made with ffmpeg for WE's own preset file
#     of 2843309472); a path out of it, a link out, not an image or a video, or a missing file sends nothing. Picked
#     files: a picture (or, where the scene takes one, a video) the user picks for a slot is copied into Liascape's own
#     folder and saved as that card's tweak (a preset's image stays its default), sent to the player, replaced (the old
#     copy deleted), reset; a file that can't load in a scene says why; a trashed card keeps its copy for its Undo;
#     with a saved entry, an index or a source's folder that can't be read no copy is deleted. Only the copies a change takes
#     out of its own item go, never one because nothing names it: a library, or one source of it, on a drive that isn't
#     mounted, at a start and while another scene's slot is set and reset. No two items share a copy.
#  3. the base trashed: its presets read "Needs its base scene" and the WebSocket says `library-synced`; Undo makes them
#     playable again (playing them: the adapter IT § presets).
# Runs in its own network namespace (`unshare -rnm` + `scripts/test-netns.sh`) with a temp HOME + XDG dirs and a private backend whose Steam servers
# are an empty fixture (LIASCAPE_STEAM_CM_FIXTURE) and which refuses every real server (LIASCAPE_TEST_NO_NETWORK=1). The
# player is a stub binary that never plays (nothing is played here); the base scene is synthetic.
# Never touches ~/.config/liascape or the real library; everything it started is stopped on exit.
#
# Usage: scripts/test-presets.sh [--no-build]   LIASCAPE_BACKEND_DLL=<dll>: another backend build (a RED run).
#   LIASCAPE_KEEP_TMP=1 keeps the temp folder; a failed run keeps only its logs and prints where (last line).
# Needs: dotnet (or DOTNET=…), unshare + ip (iproute2), ffmpeg, curl, jq, flock. Last line `RESULT pass=N fail=M`, exit 0 = pass.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"   # lp_tmp_done: the temp folder goes on exit; LIASCAPE_KEEP_TMP=1 keeps it
if [ -z "${LIASCAPE_PRESETS_T:-}" ]; then
  . "$ROOT/scripts/test-lock.sh" # one heavy test run at a time on this machine
  BUILD=1; [ "${1:-}" = "--no-build" ] && BUILD=0
  DOTNET=${DOTNET:-$(command -v dotnet || true)}
  [ -n "$DOTNET" ] || { echo "dotnet not found — set DOTNET=/path/to/dotnet"; exit 2; }
  for t in unshare ip ffmpeg curl jq flock timeout; do command -v $t >/dev/null || { echo "missing: $t"; exit 2; }; done
  DLL=${LIASCAPE_BACKEND_DLL:-$ROOT/src/backend/bin/Debug/net10.0/liascape-backend.dll}
  if [ $BUILD = 1 ] && [ -z "${LIASCAPE_BACKEND_DLL:-}" ]; then
    "$DOTNET" build "$ROOT/src/backend" -nologo -v q 2>&1 | grep -E " error |Build succeeded" | sort -u
    [ ${PIPESTATUS[0]} = 0 ] || { echo "dotnet build failed"; exit 2; }
  fi
  [ -f "$DLL" ] || { echo "not built: $DLL (drop --no-build)"; exit 2; }
  T=$(lp_tmp_make liascape-presets)
  mkdir -p "$T/backend"; cp -a "$(dirname "$DLL")/." "$T/backend/" || { echo "ABORT: can't copy the backend build"; exit 2; }
  cleanup() { rc=$?; trap - EXIT INT TERM HUP; lp_tmp_done "$T" liascape-presets- "$rc"; }
  trap cleanup EXIT
  trap 'exit 130' INT TERM HUP
  export DOTNET LIASCAPE_PRESETS_T=$T LIASCAPE_PRESETS_FIXTURES=$ROOT/scripts/test-fixtures/presets
  timeout -k 10 300 unshare -rnm bash "$ROOT/scripts/test-netns.sh" "$T" bash "${BASH_SOURCE[0]}"
  exit $?
fi

T=$LIASCAPE_PRESETS_T
FX=$LIASCAPE_PRESETS_FIXTURES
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
export LIASCAPE_TEST_NO_NETWORK=1 LIASCAPE_STEAM_CM_FIXTURE=$T/steam-cm.json
echo '{}' > "$LIASCAPE_STEAM_CM_FIXTURE"
# the player's binary is a stub: nothing here ever plays. Once
# $T/stub-loudness exists it answers `scene-loudness <dir> --props <json>` (the offline estimate) with a fingerprint of
# exactly what it was given and logs the call in $T/loudness-calls
mkdir -p "$T/bin"
cat > "$T/bin/liascape-player" <<EOF
#!/bin/sh
[ "\$1" = scene-loudness ] && [ -e "$T/stub-loudness" ] || exit 1
[ "\$3" = --sound-props ] && { echo '{"sound_props":[]}'; exit 0; }   # which options its sounds follow: no estimate
printf '%s %s\n' "\$2" "\$4" >> "$T/loudness-calls"
printf '{"fingerprint":"fp-%s","lufs":-20,"peak_dbfs":-3,"model":"stub"}\n' "\$(printf '%s %s' "\$2" "\$4" | sha1sum | cut -c1-12)"
EOF
chmod +x "$T/bin/liascape-player"
stubfp() { echo "fp-$(printf '%s %s' "$1" "$2" | sha1sum | cut -c1-12)"; }   # $1 = dir, $2 = props: the stub's fingerprint
export LIASCAPE_PLAYER_BIN=$T/bin/liascape-player
PASS=0; FAIL=0
ok() { echo "PASS  $1"; PASS=$((PASS + 1)); }
bad() { echo "FAIL  $1"; FAIL=$((FAIL + 1)); }
check() { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1 — got $2, want $3"; fi; }

LIB=$XDG_DATA_HOME/liascape/library
WE=$T/we/431960
SETTINGS=$XDG_CONFIG_HOME/liascape/settings.json
mkdir -p "$LIB/imported" "$LIB/workshop" "$LIB/local" "$WE"
PNG=iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAADElEQVR4nGNgaGgAAAMEAYFL09IQAAAAAElFTkSuQmCC
# A synthetic base scene the way liascape-player's tests write one (the adapter IT's mk_scene: project.json type scene +
# scene.pkg + preview.png + liascape-synthetic.json) with a property set a preset can change: `color`, `clock`, and
# `style`, shown only while `clock` is on. $1 = item folder, $2 = title
mk_base() {
  mkdir -p "$1"
  jq -nc --arg t "$2" '{type: "scene", title: $t, file: "scene.json", preview: "preview.png", general: {properties: {
    color: {order: 0, text: "Colour", type: "color", value: "1 0 0"},
    clock: {order: 1, text: "Show clock", type: "bool", value: true},
    style: {order: 2, text: "Style", type: "combo", value: 1, options: [{label: "A", value: 1}, {label: "B", value: 2}],
            condition: "clock.value"}}}}' > "$1/project.json"
  head -c 16 /dev/zero > "$1/scene.pkg"
  printf '{"pattern":"solid","rgb":[255,0,0],"native":[640,360]}' > "$1/liascape-synthetic.json"
  echo "$PNG" | base64 -d > "$1/preview.png"
}
# A preset in Wallpaper Engine's confirmed shape (.claude/rules/backend/library.md § Presets): WE's own settings beside
# the property values. $1 = item folder, $2 = dependency (JSON: a digit string, or null for none), $3 = title,
# $4 = property values (a JSON object), $5 = preview file name ("" = none)
mk_preset() {
  mkdir -p "$1"
  jq -nc --argjson dep "$2" --arg t "$3" --argjson v "$4" --arg pv "${5:-}" \
    '{contentrating: "Everyone", preset: ({_d0: null, alignment: 0, alignmentx: 50, rate: 100, wec_brs: 50, wec_e: false} + $v),
      tags: ["Unspecified"], title: $t, visibility: "public"} + (if $dep == null then {} else {dependency: $dep} end)
      + (if $pv == "" then {} else {preview: $pv} end)' > "$1/project.json"
  [ -n "${5:-}" ] && preview "$1/$5"
  return 0
}
preview() {   # a small preview image of the file's own type
  case "$1" in
    *.gif) ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=red:s=32x18:rate=4:duration=0.5" "$1" ;;
    *) ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=blue:s=32x18" -frames:v 1 "$1" ;;
  esac
}
# a field-level change of an index (or settings) file while the backend runs: under its own cross-process lock
# (Helpers/FileLock.cs: an flock on <file>.lock), written through a temp file + rename like the backend's own writes
jqset() {   # $1 = file, $2 = jq filter, then jq args
  local f=$1 flt=$2; shift 2
  flock "$f.lock" sh -c '[ -s "$1" ] || echo "{}" > "$1"; f=$1; flt=$2; shift 2; jq "$flt" "$@" "$f" > "$f.tmp" && mv "$f.tmp" "$f"' _ "$f" "$flt" "$@"
}
idx() { jqset "$LIB/$1/index.json" "$2" "${@:3}"; }

LOG=$T/backend.log
startbe() {
  rm -f "$XDG_CONFIG_HOME/liascape/serve.port"
  (cd /tmp && exec "$DOTNET" "$DLL" serve >> "$LOG" 2>&1) & BP=$!
  for _ in $(seq 1 300); do [ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] && break; kill -0 $BP 2>/dev/null || break; sleep 0.1; done
  [ -s "$XDG_CONFIG_HOME/liascape/serve.port" ] || { bad "backend didn't start"; tail -15 "$LOG"; exit 1; }
  PORT=$(cat "$XDG_CONFIG_HOME/liascape/serve.port"); U=http://127.0.0.1:$PORT
  TOKEN=$(cat "$XDG_CONFIG_HOME/liascape/serve.token")
  for _ in $(seq 1 50); do curl -sf -m 2 -H "X-Liascape-Token: $TOKEN" "$U/health" >/dev/null && break; sleep 0.1; done
}
api() { curl -s -m 10 -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' "$@"; }
# one library item (by its folder: a scene's or preset's play path IS its folder), as GET /library lists it
item() { api "$U/library" | jq -c --arg p "$1" '[.[] | select(.videoPath == $p)][0]'; }
pf() { item "$1" | jq -c "$2"; }   # $1 = folder, $2 = jq of the item

cat > "$SETTINGS" <<EOF
{"WorkshopFolder":"$WE","AutoAddWeWallpapersToLibrary":false,"AllowScenes":true,"NoAudio":true}
EOF

# ---- the library as it starts ------------------------------------------------------------------------------------------
# Wallpaper Engine's own preset files (from real Workshop items), each as a download would land it: workshop/<id> with
# its preview and an index entry; none of their bases is here
FXIDS=""
for d in "$FX"/*/; do
  id=$(basename "$d"); FXIDS="$FXIDS $id"
  cp -r "$d" "$LIB/workshop/$id"
  preview "$LIB/workshop/$id/$(jq -r .preview "$d/project.json")"
  idx workshop '.[$id] = {title: $t, workshopId: $id}' --arg id "$id" --arg t "$(jq -r .title "$d/project.json")"
done
# presets of the synthetic base 900000001 (it arrives in § base forms)
P1=$LIB/workshop/910000101; mk_preset "$P1" '"900000001"' "Preset one" '{"color":"0 0 1","clock":false}' preview.jpg
P2=$LIB/workshop/910000102; mk_preset "$P2" '"900000001"' "Preset no preview" '{"color":"0 1 0"}' ""
idx workshop '. + {"910000101": {title: "Preset one", workshopId: "910000101"}, "910000102": {title: "Preset no preview", workshopId: "910000102"}}'

startbe
check "the player binary resolves (the stub)" "$(api "$U/player-engine" | jq -r .available)" true

echo "== 1. library: Wallpaper Engine's preset files list as presets that need their base"
[ -n "$FXIDS" ] || bad "no preset fixtures in $FX: proved nothing"
for id in $FXIDS; do
  d=$LIB/workshop/$id pj=$FX/$id/project.json
  check "fixture $id: a preset scene item, its base's id, needs its base, its own title" \
    "$(pf "$d" '[.isPreset, .isScene, .baseWorkshopId, .presetReason, .basePath, .title]')" \
    "$(jq -c --arg d "$d" '[true, true, .dependency, "Needs its base scene", null, .title]' "$pj")"
  case "$(jq -r .preview "$pj")" in
    *.gif) check "…its own animated preview" "$(pf "$d" '[.thumbnailPath, .animatedThumbnailPath]')" "[null,\"$d/preview.gif\"]" ;;
    *) check "…its own preview" "$(pf "$d" '.thumbnailPath')" "\"$d/preview.jpg\"" ;;
  esac
done

echo "== 1. base forms: found by Workshop id, whatever form the base has"
BASE_WE=$WE/900000001
mk_base "$BASE_WE" "Base scene"
ln -s "$BASE_WE" "$LIB/local/900000001"
idx local '.["900000001"] = {title: "Base scene", workshopId: "900000001", isScene: true}'
check "base as local/900000001 (a link to Steam's folder) → plays, its folder and title" \
  "$(pf "$P1" '[.presetReason, .basePath, .baseTitle, .baseWorkshopId]')" "[null,\"$LIB/local/900000001\",\"Base scene\",\"900000001\"]"
check "…every preset of it" "$(pf "$P2" '[.isPreset, .presetReason, .basePath]')" "[true,null,\"$LIB/local/900000001\"]"
check "the base itself is a plain scene" "$(pf "$LIB/local/900000001" '[.isScene, (.isPreset // false), .presetReason]')" '[true,false,null]'
# "Unsubscribe without deleting" (LibraryService.KeepOwnCopy): the link becomes the library's own copy AT THE SAME PATH, then
# Steam deletes its folder. A preset that held on to where the link pointed (or cached it) now points at nothing.
cp -r "$BASE_WE" "$LIB/local/.stage-900000001"
rm "$LIB/local/900000001"; mv "$LIB/local/.stage-900000001" "$LIB/local/900000001"
mv "$BASE_WE" "$T/steam-deleted-900000001"
check "…swapped for the library's own copy at that path (Steam's folder gone) → still plays from that path" \
  "$(pf "$P1" '[.presetReason, .basePath, .baseTitle]') $([ -L "$LIB/local/900000001" ] && echo link || echo copy)" \
  "[null,\"$LIB/local/900000001\",\"Base scene\"] copy"
rm -r "$LIB/local/900000001"; idx local 'del(.["900000001"])'
check "base gone → needs its base scene" "$(pf "$P1" '[.presetReason, .basePath]')" '["Needs its base scene",null]'
mk_base "$LIB/imported/base-copy" "Base scene (imported)"
idx imported '.["base-copy"] = {title: "Base scene (imported)", workshopId: "900000001", isScene: true, sourceUrl: "import:/somewhere/900000001"}'
check "base as an imported folder with Workshop id 900000001 → plays from it" \
  "$(pf "$P1" '[.presetReason, .basePath, .baseTitle]')" "[null,\"$LIB/imported/base-copy\",\"Base scene (imported)\"]"
mk_base "$LIB/workshop/900000001" "Base scene (download)"
idx workshop '.["900000001"] = {title: "Base scene (download)", workshopId: "900000001", isScene: true}'
check "base as workshop/900000001 (beside the imported one) → that one: workshop/ before imported/" \
  "$(pf "$P1" '[.presetReason, .basePath, .baseTitle]')" "[null,\"$LIB/workshop/900000001\",\"Base scene (download)\"]"
mkdir -p "$T/we2"; mk_base "$T/we2/900000001" "Base scene (Steam)"; ln -s "$T/we2/900000001" "$LIB/local/900000001"
idx local '.["900000001"] = {title: "Base scene (Steam)", workshopId: "900000001", isScene: true}'
check "…and local/900000001 before both" "$(pf "$P1" '[.presetReason, .basePath, .baseTitle]')" "[null,\"$LIB/local/900000001\",\"Base scene (Steam)\"]"
rm "$LIB/local/900000001"; idx local 'del(.["900000001"])'
rm -r "$LIB/imported/base-copy"; idx imported 'del(.["base-copy"])'
# the title the download saved for the base (LibMeta.baseTitle): shown while the base has none of its own, or is away
idx workshop 'del(.["900000001"].title) | .["910000101"].baseTitle = "Saved base title"'
check "a base with no title of its own → the preset's saved base title" "$(pf "$P1" '[.presetReason, .baseTitle]')" '[null,"Saved base title"]'
mv "$LIB/workshop/900000001" "$T/base-away"
check "…and while the base is away" "$(pf "$P1" '[.presetReason, .baseTitle]')" '["Needs its base scene","Saved base title"]'
mv "$T/base-away" "$LIB/workshop/900000001"
idx workshop '.["900000001"].title = "Base scene (download)" | del(.["910000101"].baseTitle)'
check "the base's own title wins over the saved one" "$(idx workshop '.["910000101"].baseTitle = "Saved base title"'; pf "$P1" '.baseTitle')" '"Base scene (download)"'
idx workshop 'del(.["910000101"].baseTitle)'
check "a preset with no preview lists none (nothing borrowed from its base, which has one)" \
  "$(pf "$P2" '[.thumbnailPath, .animatedThumbnailPath]') $(pf "$LIB/workshop/900000001" '.thumbnailPath')" \
  "[null,null] \"$LIB/workshop/900000001/preview.png\""

echo "== 1. malformed: greyed with the reason, never resolved through"
mk_preset "$LIB/workshop/910000201" null "No base id" '{"color":"0 0 1"}' preview.jpg
mk_preset "$LIB/workshop/910000202" '"910000202"' "Its own base" '{"color":"0 0 1"}' preview.jpg
mk_preset "$LIB/workshop/900000009" '"900000001"' "A preset as a base" '{"color":"1 1 0"}' preview.jpg
mk_preset "$LIB/workshop/910000203" '"900000009"' "Over a preset" '{"color":"0 0 1"}' preview.jpg
mkdir -p "$LIB/workshop/900000002"; : > "$LIB/workshop/900000002/v.mp4"
printf '{"type":"video","file":"v.mp4","title":"A video"}' > "$LIB/workshop/900000002/project.json"
mk_preset "$LIB/workshop/910000204" '"900000002"' "Over a video" '{"color":"0 0 1"}' preview.jpg
mk_preset "$LIB/workshop/910000205" '"900000003"' "Over a web wallpaper" '{"color":"0 0 1"}' preview.jpg
idx workshop '.["910000205"] = {title: "Over a web wallpaper", workshopId: "910000205", baseKind: "web"}'
check "no base id → its reason" "$(pf "$LIB/workshop/910000201" '[.isPreset, .baseWorkshopId, .presetReason]')" '[true,null,"Its preset file names no base scene"]'
check "its own id as its base → the same" "$(pf "$LIB/workshop/910000202" '[.isPreset, .presetReason, .basePath]')" '[true,"Its preset file names no base scene",null]'
check "the preset used as a base plays itself (its base is a scene)" "$(pf "$LIB/workshop/900000009" '[.isPreset, .presetReason]')" '[true,null]'
check "a base that is itself a preset → its reason" "$(pf "$LIB/workshop/910000203" '.presetReason')" '"Its base is a preset wallpaper, not a scene"'
check "a base that is a video → its reason" "$(pf "$LIB/workshop/910000204" '.presetReason')" '"Its base is a video wallpaper, not a scene"'
check "a base the download found to be a web wallpaper (LibMeta.baseKind), not here → that reason, not 'needs'" \
  "$(pf "$LIB/workshop/910000205" '.presetReason')" '"Its base is a web wallpaper, not a scene"'
# what is here beats what was said: a scene base of that id lands → the preset plays, the saved kind notwithstanding
mk_base "$LIB/workshop/900000003" "Base scene (a scene base lands)"
idx workshop '.["900000003"] = {title: "Base scene (a scene base lands)", workshopId: "900000003", isScene: true}'
check "a scene base lands for a preset saved with a web base → it plays over it" \
  "$(jq -r '.["910000205"].baseKind' "$LIB/workshop/index.json") $(pf "$LIB/workshop/910000205" '[.presetReason, .basePath]')" \
  "web [null,\"$LIB/workshop/900000003\"]"
rm -r "$LIB/workshop/900000003"; idx workshop 'del(.["900000003"])'

echo "== 1. auto-import: presets in the Wallpaper Engine folder come in only with scene support on"
mk_preset "$WE/910000301" '"900000001"' "Subscribed preset" '{"color":"0 0 1"}' preview.jpg
mk_preset "$WE/910000302" '"not-an-id"' "Malformed subscribed preset" '{"color":"0 0 1"}' preview.jpg
jqset "$SETTINGS" '.AllowScenes = false'
check "scene support off: /library/sync adds no preset" \
  "$(api -X POST "$U/library/sync" | jq -c '[.added[] | select(test("91000030"))]') $([ -e "$LIB/local/910000301" ] && echo linked || echo none)" '[] none'
jqset "$SETTINGS" '.AllowScenes = true'
check "scene support on: /library/sync adds local/910000301 (a link), its index entry a scene" \
  "$(api -X POST "$U/library/sync" | jq -c '[.added[] | select(test("91000030"))]') $([ -L "$LIB/local/910000301" ] && echo link) $(jq -c '.["910000301"] | [.isScene, .workshopId, .title]' "$LIB/local/index.json")" \
  "[\"$LIB/local/910000301\"] link [true,\"910000301\",\"Subscribed preset\"]"
check "…a preset over its base, playable" "$(pf "$LIB/local/910000301" '[.isPreset, .presetReason, .basePath]')" "[true,null,\"$LIB/workshop/900000001\"]"
check "…one with no Workshop id as its dependency stays out" "$([ -e "$LIB/local/910000302" ] && echo linked || echo none)" none

echo "== 1. Wallpaper Engine (Local): adding a preset brings its base from that folder the same way"
# Browse's "Wallpaper Engine (Local)" card of a preset (WallpaperEngineScraper: its folder as the page, isPreset); its base
# 900000031 sits beside it in the Wallpaper Engine folder, 900000032 (the other preset's) doesn't
mk_base "$WE/900000031" "Base scene (WE folder)"
mk_preset "$WE/910000331" '"900000031"' "Local preset" '{"color":"0 0 1"}' preview.jpg
mk_preset "$WE/910000332" '"900000032"' "Local preset, base elsewhere" '{"color":"0 0 1"}' preview.jpg
WESRC=$(api "$U/sources" | jq '[.[] | select(.supportsLocalFilter)][0].index')
weadd() { api -o "$T/body" -w '%{http_code}' -X POST "$U/download" -d "$(jq -nc --argjson s "$WESRC" --arg d "$WE/$1" --arg id "$1" \
  '{source: $s, result: {title: $id, thumbnailUrl: "", pageUrl: $d, isScene: true, isPreset: true, workshopId: $id}, apply: false}')"; }
check "add the preset from the Wallpaper Engine folder → 200, local/910000331 a link" \
  "$(weadd 910000331) $([ -L "$LIB/local/910000331" ] && echo link)" "200 link"
for _ in $(seq 1 50); do [ "$(pf "$LIB/local/910000331" '.presetReason')" = null ] && break; sleep 0.1; done
check "…its base comes from the same folder the same way (local/900000031, a link), and the preset plays over it" \
  "$([ -L "$LIB/local/900000031" ] && readlink "$LIB/local/900000031") $(pf "$LIB/local/900000031" '[.isScene, .isPreset]') $(pf "$LIB/local/910000331" '[.presetReason, .basePath]')" \
  "$WE/900000031 [true,false] [null,\"$LIB/local/900000031\"]"
check "a preset whose base isn't in the folder → 200, it needs its base scene, nothing else added" \
  "$(weadd 910000332) $(sleep 1; pf "$LIB/local/910000332" '.presetReason') $([ -e "$LIB/local/900000032" ] && echo added || echo none)" \
  '200 "Needs its base scene" none'
mkdir -p "$WE/900000033"; printf '{"type":"web","file":"index.html","title":"Web base","workshopid":"900000033"}' > "$WE/900000033/project.json"
mk_preset "$WE/910000333" '"900000033"' "Local preset, web base" '{"color":"0 0 1"}' preview.jpg
st=$(weadd 910000333)
for _ in $(seq 1 30); do r=$(pf "$LIB/local/910000333" '.presetReason'); [ "$r" != '"Needs its base scene"' ] && break; sleep 0.1; done
check "a preset whose base in the folder is a web wallpaper → 200, greyed with why, the base not added" \
  "$st $r $([ -e "$LIB/local/900000033" ] && echo added || echo none)" '200 "Its base is a web wallpaper, not a scene" none'
# a folder only its name ties to the id (its project.json names none): no kind is saved from it
mkdir -p "$WE/900000034"; printf '{"type":"web","file":"index.html","title":"Web base by name"}' > "$WE/900000034/project.json"
mk_preset "$WE/910000334" '"900000034"' "Local preset, web base by name" '{"color":"0 0 1"}' preview.jpg
check "a preset whose base folder there is a web wallpaper named only by its folder → needs its base scene, no kind saved" \
  "$(weadd 910000334) $(sleep 1; pf "$LIB/local/910000334" '.presetReason') $(jq -c '.["910000334"].baseKind // null' "$LIB/local/index.json")" \
  '200 "Needs its base scene" null'

stopbe
echo "== 1. asked to play: a preset in the library before its base waits for it, holding up nothing else"
# "Use the Steam app" with no client and no sign-in: each item's page is "opened" (a stub xdg-open) and the test is Steam,
# putting the folders there; the base comes by Steam's own prompt, so the backend waits for its folder
printf '#!/bin/sh\nprintf "%%s\\n" "$1" >> "%s/xdg-open.urls"\n' "$T" > "$T/bin/xdg-open"; chmod +x "$T/bin/xdg-open"
OLDPATH=$PATH; export PATH=$T/bin:$PATH LIASCAPE_WORKSHOP_POLL_MS=200
jq -nc '[1,2,3,4] | map({"91000034\(.)": {tags: ["Preset", "Scene"], title: "Waiting preset \(.)", children: ["90000004\(.)"]},
  "90000004\(.)": {tags: ["Scene"], title: "Late base \(.)"}}) | add' > "$LIASCAPE_STEAM_CM_FIXTURE"
jqset "$SETTINGS" '. + {WorkshopDownloadMode: "steamapp"}'
startbe
STSRC=$(api "$U/sources" | jq '[.[] | select(.supportsTagFilter)][0].index')
pageof() { echo "https://steamcommunity.com/sharedfiles/filedetails/?id=$1"; }
opened() { grep -q "/$1\$" "$T/xdg-open.urls" 2>/dev/null; }
till() { local n=$1; shift; for _ in $(seq 1 $((n * 10))); do "$@" && return 0; sleep 0.1; done; return 1; }
steamput() { rm -rf "$T/put-$1"; "$2" "$T/put-$1" "${@:3}"; mv "$T/put-$1" "$WE/$1"; } # a folder Steam delivered, whole at once
# the preset 91000034$1 downloaded plainly, its base 90000004$1 not there yet
land() {
  curl -s -m 60 -o "$T/dl$1" -w '%{http_code}' -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' -X POST "$U/download" \
    -d "$(jq -nc --argjson s "$STSRC" --arg u "$(pageof "91000034$1")" --arg id "91000034$1" \
      '{source: $s, result: {title: $id, thumbnailUrl: "", pageUrl: $u, isScene: true, workshopId: $id}, apply: false}')" > "$T/dlst$1" & local d=$!
  till 20 opened "91000034$1" || bad "91000034$1: its page never opened ($(tail -3 "$LOG"))"
  steamput "91000034$1" mk_preset "\"90000004$1\"" "Waiting preset $1" '{"color":"0 0 1"}' ""
  wait $d
  till 20 grep -q "90000004$1: a preset's base — waiting" "$LOG" || bad "90000004$1 isn't on its way"
  check "preset $1 downloaded, its base on its way: needs its base scene" "$(cat "$T/dlst$1") $(jq -r .videoPath "$T/dl$1") $(pf "$LIB/local/91000034$1" .presetReason)" \
    "200 $LIB/local/91000034$1 \"Needs its base scene\""
}
# its wait, as the page asks it, in the background: the answer in $T/wait$1. $2 = the item (default: the preset)
ask() { curl -s -m 60 -H "X-Liascape-Token: $TOKEN" -H 'Content-Type: application/json' -X POST "$U/library/preset-base" -w ' %{http_code}' \
  -d "$(jq -nc --arg p "${2:-$LIB/local/91000034$1}" --arg u "$(pageof "91000034$1")" '{path: $p, page: $u}')" > "$T/wait$1" & WP=$!; }
waiting() { kill -0 "$WP" 2>/dev/null && echo waiting || echo "answered $(cat "$T/wait$1")"; }
ms() { date +%s%3N; }
land 1; ask 1
t0=$(ms)
st="$(api -o /dev/null -w '%{http_code}' -X POST "$U/settings" -d '{"volume":41}') $(api -o "$T/body" -w '%{http_code}' -X POST "$U/apply" -d "$(jq -nc --arg p "$LIB/local/91000034X" '{path: $p, screen: "no-such-screen"}')")"
took=$(($(ms) - t0))
sleep 0.5
check "its base on its way: the wait goes on; a settings save and an apply meanwhile are answered (under 3 s)" "$(waiting 1) $st $([ $took -lt 3000 ] && echo soon || echo "$took ms")" "waiting 200 409 soon"
steamput 900000041 mk_base "Late base 1"
wait $WP
check "…its base in: answered at once, it can play" "$(cat "$T/wait1") $(pf "$LIB/local/910000341" .presetReason)" '{"inLibrary":true,"reason":null} 200 null'
ask 1; wait $WP; check "nothing on its way: answered as it is" "$(cat "$T/wait1")" '{"inLibrary":true,"reason":null} 200'
ask 1 "$LIB/local/nothing-here"; wait $WP; check "…an item the library doesn't have: so" "$(cat "$T/wait1")" '{"inLibrary":false,"reason":null} 200'
land 2; ask 2; sleep 0.5; w=$(waiting 2)
st=$(api -o /dev/null -w '%{http_code}' -X POST "$U/library/trash" -d "$(jq -nc --argjson i "$(item "$LIB/local/910000342")" '{items: [$i]}')")
wait $WP
check "the preset deleted while it waits: the wait is over, its base still to come" "$w $st $(cat "$T/wait2") $([ -e "$LIB/local/900000042" ] && echo base)" 'waiting 200 {"inLibrary":false,"reason":null} 200 '
land 3; ask 3; sleep 0.5; w=$(waiting 3)
t0=$(ms); kill "$BP"; till 10 sh -c "! kill -0 $BP 2>/dev/null"; took=$(($(ms) - t0)); wait $WP
check "the backend stopped while one waits: gone within 3 s" "$w $([ $took -lt 3000 ] && echo "in time" || echo "$took ms")" "waiting in time"
stopbe
# a base that never comes: the backend gives it up (LIASCAPE_WORKSHOP_WAIT_MS), and the wait ends then
export LIASCAPE_WORKSHOP_WAIT_MS=6000
startbe
land 4; ask 4; w=$(waiting 4); wait $WP
check "a base given up: the wait ends with why" "$w $(cat "$T/wait4") $(grep -c '900000044 wasn.t fetched' "$LOG")" 'waiting {"inLibrary":true,"reason":"Needs its base scene"} 200 1'
stopbe
unset LIASCAPE_WORKSHOP_WAIT_MS LIASCAPE_WORKSHOP_POLL_MS; export PATH=$OLDPATH; echo '{}' > "$LIASCAPE_STEAM_CM_FIXTURE"
jqset "$SETTINGS" 'del(.WorkshopDownloadMode)'
startbe

echo "== 1. trash: a preset goes, its base stays"
# the base's own fields (the background facts pass may add its frame size or size on disk meanwhile)
base_entry() { jq -cS '.["900000001"] | {title, workshopId, isScene, sceneProps}' "$LIB/workshop/index.json"; }
before=$(base_entry)
st=$(api -o "$T/body" -w '%{http_code}' -X POST "$U/library/trash" -d "$(jq -nc --argjson i "$(item "$P1")" '{items: [$i]}')")
check "trash the preset → 200, it's gone" "$st $(item "$P1")" "200 null"
check "…its base's folder and index entry untouched" \
  "$([ -f "$LIB/workshop/900000001/scene.pkg" ] && echo there) $(base_entry) $(pf "$LIB/workshop/900000001" '[.isScene, .title]')" \
  "there $before [true,\"Base scene (download)\"]"
check "…the other preset of that base still plays" "$(pf "$P2" '.presetReason')" null
check "undo → the preset is back, over its base" "$(api -X POST "$U/library/undo" | jq -c .ok) $(pf "$P1" '[.isPreset, .presetReason]')" 'true [true,null]'
stopbe

echo "== 1. a legacy settings file: PlayerEngine legacy is ignored, presets play"
jqset "$SETTINGS" '.PlayerEngine = "legacy"'
startbe
check "/player-engine names no engine" "$(api "$U/player-engine" | jq -c '[has("engine"), has("active")]')" '[false,false]'
check "a preset whose base is here → playable" "$(pf "$P1" '[.isPreset, .presetReason, .basePath]')" "[true,null,\"$LIB/workshop/900000001\"]"
check "…a missing base still says so first" "$(pf "$LIB/workshop/3009121253" '.presetReason')" '"Needs its base scene"'
check "…a malformed one too" "$(pf "$LIB/workshop/910000201" '.presetReason')" '"Its preset file names no base scene"'
stopbe

# ---- 2. layered properties --------------------------------------------------------------------------------------------
jqset "$SETTINGS" 'del(.PlayerEngine)'
startbe
BASE=$LIB/workshop/900000001
props() { api "$U/library/scene-props?path=$(jq -rn --arg p "$1" '$p|@uri')"; }
prop() { props "$1" | jq -c --arg n "$2" '.props[] | select(.name == $n) | '"$3"; }
setp() { api -o "$T/body" -w '%{http_code}' -X POST "$U/library/scene-props" -d "$(jq -nc --arg p "$1" --arg n "$2" --argjson v "$3" '{path: $p, name: $n, value: $v}')"; }
resetp() { api -o "$T/body" -w '%{http_code}' -X POST "$U/library/scene-props" -d "$(jq -nc --arg p "$1" --arg n "$2" '{path: $p, name: $n, reset: true}')"; }
sp() { jq -c --arg k "$2" '.[$k].sceneProps // null' "$LIB/$1/index.json"; }   # $1 = source, $2 = key

echo "== 2. layered properties: the base's properties, the preset's values as their defaults, the card's own tweaks"
check "the preset lists its base's properties, in its base's order" "$(props "$P1" | jq -c '[.props[].name]')" '["color","clock","style"]'
check "…color: the preset's value is the default and the value, not overridden" \
  "$(prop "$P1" color '[.default, .value, .overridden]')" '["0 0 1","0 0 1",false]'
check "…clock: the preset's false" "$(prop "$P1" clock '[.default, .value]')" '[false,false]'
check "…style hidden (its condition reads the preset's clock)" "$(prop "$P1" style '.visible')" false
check "the base keeps its own defaults" "$(prop "$BASE" color '[.default, .value]') $(prop "$BASE" style '.visible')" '["1 0 0","1 0 0"] true'
check "a tweak on the preset → 200, saved on the preset only" \
  "$(setp "$P1" color '"0 1 0"') $(sp workshop 910000101) $(sp workshop 900000001)" '200 {"color":"0 1 0"} null'
check "…the preset's value stays the default, the tweak is the value" "$(prop "$P1" color '[.default, .value, .overridden]')" '["0 0 1","0 1 0",true]'
check "a tweak equal to the preset's value drops the key" "$(setp "$P1" color '"0 0 1"') $(sp workshop 910000101)" '200 null'
setp "$P1" color '"0 1 0"' >/dev/null
check "reset → back to the preset's value, the key gone" \
  "$(resetp "$P1" color) $(sp workshop 910000101) $(prop "$P1" color '[.value, .overridden]')" '200 null ["0 0 1",false]'
check "a tweak of the base's own color → the preset's view unchanged" \
  "$(setp "$BASE" color '"1 1 0"') $(prop "$P1" color '[.default, .value]') $(sp workshop 910000101)" '200 ["0 0 1","0 0 1"] null'
check "…the base's tweak against the scene's own default" "$(prop "$BASE" color '[.default, .value]') $(sp workshop 900000001)" '["1 0 0","1 1 0"] {"color":"1 1 0"}'
check "a tweak of the preset's clock → the base's view unchanged" \
  "$(setp "$P1" clock true) $(prop "$BASE" clock '[.default, .value]') $(prop "$P1" style '.visible') $(sp workshop 900000001)" \
  '200 [true,true] true {"color":"1 1 0"}'
resetp "$P1" clock >/dev/null; resetp "$BASE" color >/dev/null
check "WE's own settings in a preset (_d0, alignment*, rate, wec_*) never list; the base's list is what shows" \
  "$(props "$LIB/workshop/900000009" | jq -c '[.props[] | [.name, .default]]')" '[["color","1 1 0"],["clock",true],["style","1"]]'
check "a preset whose base is missing → no properties" "$(props "$LIB/workshop/3009121253" | jq -c '.props')" '[]'
check "…a tweak on it → 400, nothing saved" "$(setp "$LIB/workshop/3009121253" color '"0 1 0"') $(sp workshop 3009121253)" '400 null'

echo "== 2. loudness per item: a preset is estimated on its base's folder with its own map, stored under its own path"
NOBASE=$LIB/workshop/3009121253
fp() { jq -r --arg k "$2" '.[$k].sceneLoudnessFp // "none"' "$LIB/$1/index.json"; }
estimate() {   # queue these items (force) and wait for the queue to finish
  api -X POST "$U/library/scene-loudness/estimate" -d "$(jq -nc '{paths: $ARGS.positional, force: true}' --args "$@")" >/dev/null
  for _ in $(seq 1 100); do [ "$(api "$U/library/scene-loudness/status" | jq -r .running)" = false ] && break; sleep 0.1; done
}
: > "$T/stub-loudness"; : > "$T/loudness-calls"
estimate "$P1" "$P2" "$BASE" "$NOBASE"
check "the estimator ran on the base's folder for each: the base {}, preset one its values, preset two its value" \
  "$(sort "$T/loudness-calls" | tr '\n' '|')" \
  "$(printf '%s\n' "$BASE {\"clock\":false,\"color\":[0,0,1]}" "$BASE {\"color\":[0,1,0]}" "$BASE {}" | sort | tr '\n' '|')"
check "each stored under its own path, its own configuration" \
  "$(fp workshop 910000101) $(fp workshop 910000102) $(fp workshop 900000001)" \
  "$(stubfp "$BASE" '{"clock":false,"color":[0,0,1]}') $(stubfp "$BASE" '{"color":[0,1,0]}') $(stubfp "$BASE" '{}')"
check "a preset whose base is missing: not estimated, with the reason" \
  "$(fp workshop 3009121253) $(api "$U/library/scene-loudness/status" | jq -c --arg p "$NOBASE" '[.failed[] | select(.path == $p) | .error]')" \
  'none ["needs its base scene"]'
: > "$T/loudness-calls"
setp "$P1" color '"0 1 0"' >/dev/null
want=$(stubfp "$BASE" '{"clock":false,"color":[0,1,0]}')
for _ in $(seq 1 100); do [ "$(fp workshop 910000101)" = "$want" ] && break; sleep 0.1; done
check "a tweak on the preset re-plans it with the merged map (the base's own configuration unchanged)" \
  "$(cat "$T/loudness-calls") $(fp workshop 910000101) $(fp workshop 900000001)" \
  "$BASE {\"clock\":false,\"color\":[0,1,0]} $want $(stubfp "$BASE" '{}')"
resetp "$P1" color >/dev/null

echo "== 2. bools saved as 0 / 1: WE writes both"
mk_preset "$LIB/workshop/910000401" '"900000001"' "Clock as 0" '{"clock":0}' ""
mk_preset "$LIB/workshop/910000402" '"900000001"' "Clock as 2" '{"clock":2,"color":"0 0 1"}' ""
check "a bool saved as 0 → false (the preset's default; style hidden by it)" \
  "$(prop "$LIB/workshop/910000401" clock '.default') $(prop "$LIB/workshop/910000401" style '.visible')" 'false false'
check "…any other number for a bool → dropped alone (the base's true), the rest applied" \
  "$(prop "$LIB/workshop/910000402" clock '.default') $(prop "$LIB/workshop/910000402" color '.default')" 'true "0 0 1"'

echo "== 2. preset images: a scenetexture value is the preset's own files/<name>, sent as its real path"
# the base the fixtures 3583880694 and 3520333138 name, synthetic: its two image slots (empty by default, as the real
# one's) and the toggles that show them
IB=$LIB/workshop/3354740764
mk_base "$IB" "Image base"
jq '.general.properties += {custom11pnggif: {order: 10, text: "Custom image", type: "bool", value: false},
  custom: {order: 11, text: "Image", type: "scenetexture", value: "", condition: "custom11pnggif.value == true"},
  customtab: {order: 15, text: "Window", type: "bool", value: false},
  customtabimage: {order: 16, text: "Window image", type: "scenetexture", value: "", condition: "customtab.value == true"}}' \
  "$IB/project.json" > "$IB/p.tmp" && mv "$IB/p.tmp" "$IB/project.json"
idx workshop '.["3354740764"] = {title: "Image base", workshopId: "3354740764", isScene: true}'
F1=$LIB/workshop/3583880694 F2=$LIB/workshop/3520333138
real() { realpath -e "$1"; }
check "fixture 3583880694 plays over it" "$(pf "$F1" '[.presetReason, .basePath]')" "[null,\"$IB\"]"
check "…its image slot's default is its own files/eeeeee.png (real path); the empty one stays empty" \
  "$(prop "$F1" custom '.default') $(prop "$F1" customtabimage '.default')" "\"$(real "$F1/files/eeeeee.png")\" \"\""
check "the base's own slots stay empty" "$(prop "$IB" custom '.default')" '""'
# a preset over the image base for each value that must never reach the core as a file to read
mkdir -p "$T/elsewhere"; cp "$F1/files/eeeeee.png" "$T/elsewhere/out.png"
ESC=$LIB/workshop/910000501
mk_preset "$ESC" '"3354740764"' "Escapes" "$(jq -nc --arg abs "$T/elsewhere/out.png" '{custom: "../3583880694/files/eeeeee.png", customtabimage: $abs}')" ""
ESC2=$LIB/workshop/910000502
mk_preset "$ESC2" '"3354740764"' "Escapes 2" '{"custom":"files/link.png","customtabimage":"files/notes.txt","custom11pnggif":1}' ""
mkdir -p "$ESC2/files"; ln -s "$T/elsewhere/out.png" "$ESC2/files/link.png"; echo text > "$ESC2/files/notes.txt"
GONE=$LIB/workshop/910000503
mk_preset "$GONE" '"3354740764"' "Missing image" '{"custom":"files/none.png","custom11pnggif":true}' ""
: > "$T/loudness-calls"
estimate "$F1" "$F2" "$ESC" "$ESC2" "$GONE"
check "the player's map: each preset's own images as real paths, the toggles its values; nothing out of its folder, no text file, no missing file" \
  "$(sort "$T/loudness-calls" | tr '\n' '|')" \
  "$(printf '%s\n' \
    "$IB $(jq -nc --arg a "$(real "$F1/files/eeeeee.png")" '{custom: $a, custom11pnggif: true}')" \
    "$IB $(jq -nc --arg a "$(real "$F2/files/com-resize-unscreen.gif")" --arg b "$(real "$F2/files/4367d2382289f5f8ce92347c4e2417db.gif")" \
         '{custom: $a, custom11pnggif: true, customtab: true, customtabimage: $b}')" \
    "$IB {}" "$IB {\"custom11pnggif\":true}" "$IB {\"custom11pnggif\":true}" | sort | tr '\n' '|')"
SF=$XDG_DATA_HOME/liascape/scene-files
picked() { jq -r --arg k "$2" --arg n "$3" '.[$k].sceneProps[$n] // "none"' "$LIB/$1/index.json"; }   # source, key, name
st=$(setp "$F1" custom "\"$T/elsewhere/out.png\""); FP=$(picked workshop 3583880694 custom)
check "a file picked for the preset's image slot: copied into Liascape's folder as the card's own tweak; the preset's image stays the default" \
  "$st $(dirname "$(dirname "$FP")") $(basename "$FP") $(cmp -s "$FP" "$T/elsewhere/out.png" && echo same) $(prop "$F1" custom '[.default, .value, .overridden]')" \
  "200 $SF out.png same $(jq -nc --arg d "$(real "$F1/files/eeeeee.png")" --arg v "$FP" '[$d, $v, true]')"
check "…reset: back to the preset's image, the copy deleted" \
  "$(resetp "$F1" custom) $(sp workshop 3583880694) $(prop "$F1" custom '.value') $([ -e "$FP" ] && echo kept || echo gone)" \
  "200 null \"$(real "$F1/files/eeeeee.png")\" gone"

echo "== 2. preset videos: a video file in an image slot goes to the player as its real path, like an image"
# fixture 2843309472 (Wallpaper Engine's own preset file) puts `files/All DBZ Toonami Intros [HD].mp4` in its base
# 2388299037's `newproperty` slot, shown while `game` is 10; the base here is a synthetic stand-in with those two, and
# the video (194 MiB in the real item) a second made here
VB=$LIB/workshop/2388299037
mk_base "$VB" "Video base"
jq '.general.properties += {game: {order: 3, text: "Game", type: "combo", value: "1",
    options: [{label: "One", value: "1"}, {label: "Ten", value: "10"}]},
  newproperty: {order: 104, text: "Custom Video", type: "scenetexture", value: "", condition: "game.value ==10"}}' \
  "$VB/project.json" > "$VB/p.tmp" && mv "$VB/p.tmp" "$VB/project.json"
idx workshop '.["2388299037"] = {title: "Video base", workshopId: "2388299037", isScene: true}'
FV=$LIB/workshop/2843309472
VID="$FV/files/$(jq -r '.preset.newproperty | ltrimstr("files/")' "$FV/project.json")"
mkdir -p "$FV/files"
ffmpeg -v error -f lavfi -i color=c=red:s=64x36:r=10 -t 1 -c:v mpeg4 -y "$VID" || bad "ffmpeg couldn't make the preset's video"
check "fixture 2843309472 plays over it; its video slot's default is the video's real path, its combo the preset's" \
  "$(pf "$FV" '[.presetReason, .basePath]') $(prop "$FV" newproperty '.default') $(prop "$FV" game '[.default, .visible]')" \
  "[null,\"$VB\"] \"$(real "$VID")\" [\"10\",true]"
# a video the preset doesn't own, and one that isn't there: nothing sent, the base's own texture stays
cp "$VID" "$T/elsewhere/out.mp4"
VESC=$LIB/workshop/910000504
mk_preset "$VESC" '"2388299037"' "Video escapes" '{"game":"10","newproperty":"files/out.mp4"}' ""
mkdir -p "$VESC/files"; ln -s "$T/elsewhere/out.mp4" "$VESC/files/out.mp4"
VGONE=$LIB/workshop/910000505
mk_preset "$VGONE" '"2388299037"' "Missing video" '{"game":"10","newproperty":"files/none.mp4"}' ""
: > "$T/loudness-calls"
estimate "$FV" "$VESC" "$VGONE"
check "the player's map: the preset's video as its real path beside its other values; a link out or a missing video sends nothing" \
  "$(grep -F "$VB " "$T/loudness-calls" | cut -d' ' -f2- | jq -c '[.newproperty, .game]' | sort | tr '\n' ' ')" \
  "$(printf '%s\n' "$(jq -nc --arg v "$(real "$VID")" '[$v, "10"]')" '[null,"10"]' '[null,"10"]' | sort | tr '\n' ' ')"

echo "== 2. picked files: a picture the user picks for a scene's slot is copied in, saved per item, sent, replaced, reset"
# the files a user would pick, anywhere on the PC (never touched: copied)
PK=$T/picks; mkdir -p "$PK"
preview "$PK/blue.png"; preview "$PK/blink.gif"; cp "$VID" "$PK/clip.mp4"
echo "not a picture" > "$PK/notes.png"; printf 'RIFF\x24\0\0\0WEBPVP8 \x18\0\0\0' > "$PK/pic.webp"; mkdir -p "$PK/folder.png"
st=$(setp "$IB" custom "\"$PK/blue.png\""); P1F=$(picked workshop 3354740764 custom)
check "a PNG picked for the plain scene's slot → 200, saved as Liascape's own copy (the file's name kept, the same bytes)" \
  "$st $(dirname "$(dirname "$P1F")") $(basename "$P1F") $(cmp -s "$P1F" "$PK/blue.png" && echo same)" "200 $SF blue.png same"
check "…the row: the copy as its value, its name and kind, what the picker offers (no video: the scene doesn't take one)" \
  "$(prop "$IB" custom '[.value, .overridden, .file.name, .file.kind, .file.missing, .accepts]')" \
  "$(jq -nc --arg v "$P1F" '[$v, true, "blue.png", "picture", false, ["png","jpg","jpeg","gif"]]')"
: > "$T/loudness-calls"; estimate "$IB"
check "…the player's map sends the copy's path" "$(sort -u "$T/loudness-calls")" "$IB $(jq -nc --arg v "$P1F" '{custom: $v}')"
st=$(setp "$IB" custom "\"$PK/blink.gif\""); P2F=$(picked workshop 3354740764 custom)
check "a GIF picked over it → 200, the new copy saved, the first one deleted" \
  "$st $(basename "$P2F") $([ -e "$P1F" ] && echo kept || echo gone) $(find "$SF" -type f | wc -l)" "200 blink.gif gone 1"
for pick in "notes.png|not a picture: its contents aren't a PNG, JPEG or GIF" \
  "pic.webp|WEBP files don't load in a scene: pick a PNG, JPEG or GIF picture" \
  "clip.mp4|this scene takes a picture here, not a video" "none.png|the file isn't there" "folder.png|not a regular file"; do
  st=$(setp "$IB" custom "\"$PK/${pick%%|*}\"")
  check "picking ${pick%%|*} → 400 with why, the GIF stays, nothing copied" \
    "$st $(jq -r .error "$T/body") $(picked workshop 3354740764 custom) $(find "$SF" -type f | wc -l)" "400 custom: ${pick#*|} $P2F 1"
done
check "a value that isn't a full path → 400 with why" \
  "$(setp "$IB" custom '"files/blue.png"') $(jq -r .error "$T/body") $(picked workshop 3354740764 custom)" "400 custom: not a file's full path $P2F"
jq '.general.supportsvideo = true' "$VB/project.json" > "$VB/p.tmp" && mv "$VB/p.tmp" "$VB/project.json"
st=$(setp "$VB" newproperty "\"$PK/clip.mp4\""); VF=$(picked workshop 2388299037 newproperty)
check "a video picked for a scene that takes one (general.supportsvideo) → 200, its copy; the picker offers videos too" \
  "$st $(basename "$VF") $(cmp -s "$VF" "$PK/clip.mp4" && echo same) $(prop "$VB" newproperty '[.file.kind, (.accepts | join(","))]')" \
  '200 clip.mp4 same ["video","png,jpg,jpeg,gif,mp4,m4v,webm,mkv,mov"]'
st=$(api -o "$T/body" -w '%{http_code}' -X POST "$U/library/trash" -d "$(jq -nc --argjson i "$(item "$VB")" '{items: [$i]}')")
# a saved entry or an index that can't be read may name any pick: nothing is deleted while one can't
META=$(find "$LIB/.trash" -name '*.meta.json' | head -1); cp "$META" "$T/meta.keep"; echo '{' > "$META"
setp "$IB" custom "\"$PK/blue.png\"" >/dev/null; P3F=$(picked workshop 3354740764 custom)
check "a trashed item's saved entry that can't be read: a pick replaced meanwhile deletes nothing" \
  "$([ -n "$META" ] && echo meta) $([ -e "$VF" ] && echo kept || echo gone) $([ -e "$P2F" ] && echo kept || echo gone)" "meta kept kept"
cat "$T/meta.keep" > "$META"
NIX=$LIB/motionbgs/index.json; mkdir -p "${NIX%/*}"; [ -e "$NIX" ] && cp "$NIX" "$T/nix.keep"; echo '{' > "$NIX"
setp "$IB" custom "\"$PK/blink.gif\"" >/dev/null; P4F=$(picked workshop 3354740764 custom)
check "another source's index that can't be read: the same" \
  "$([ -e "$VF" ] && echo kept || echo gone) $([ -e "$P2F" ] && echo kept || echo gone) $([ -e "$P3F" ] && echo kept || echo gone)" "kept kept kept"
rm "$NIX"; [ -e "$T/nix.keep" ] && mv "$T/nix.keep" "$NIX"
# a source's folder the backend can't read at all (its index may name any pick; File.Exists says "none" for it): a folder
# owned by the real root (the namespace's root reads a 000 folder of its own)
MB=$LIB/motionbgs; mv "$MB" "$T/mb.keep"; UNR=
for d in /root /proc/1/fd; do ls "$d" >/dev/null 2>&1 || { UNR=$d; break; }; done
if [ -n "$UNR" ]; then
  ln -s "$UNR" "$MB"
  code=$(setp "$IB" custom "\"$PK/blue.png\""); PN=$(picked workshop 3354740764 custom)
  check "a source's index folder that can't be read: a pick replaced meanwhile deletes nothing" \
    "$code $([ -f "$PN" ] && [ "$PN" != "$P3F" ] && echo new) $([ -e "$P2F" ] && echo kept || echo gone) $([ -e "$P3F" ] && echo kept || echo gone)" "200 new kept kept"
  rm "$MB"
  # a folder on the index's way it can't enter (the source's own folder under one): Directory.Exists says "none" too
  ln -s "$UNR/liascape-unreachable" "$MB"
  code=$(setp "$IB" custom "\"$PK/blink.gif\""); PN2=$(picked workshop 3354740764 custom)
  check "a source's folder under one that can't be entered: a pick replaced meanwhile deletes nothing" \
    "$code $([ -f "$PN2" ] && [ "$PN2" != "$PN" ] && echo new) $([ -e "$P2F" ] && echo kept || echo gone) $([ -e "$P3F" ] && echo kept || echo gone) $([ -e "$PN" ] && echo kept || echo gone)" "200 new kept kept kept"
  rm "$MB"
else bad "no unreadable folder could be made here (proved nothing)"; fi
mv "$T/mb.keep" "$MB"
OWNP=$(picked workshop 3354740764 custom)
resetp "$IB" custom >/dev/null
check "…both readable again: a reset deletes its own copy, and none of those left before" \
  "$([ -f "$VF" ] && echo kept || echo gone) $([ -e "$OWNP" ] && echo kept || echo gone) $([ -e "$P3F" ] && echo kept || echo gone)" "kept gone kept"
: > "$T/loudness-calls"; estimate "$IB"
check "a trashed item keeps its pick (Undo brings the override back); reset of the other: its copy deleted, the map empty" \
  "$st $([ -e "$VF" ] && echo kept) $([ -e "$OWNP" ] && echo kept || echo gone) $(sp workshop 3354740764) $(sort -u "$T/loudness-calls")" \
  "200 kept gone null $IB {}"
check "…Undo: the trashed item's pick is its value again" \
  "$(api -X POST "$U/library/undo" | jq -c .ok) $(prop "$VB" newproperty '[.value, .file.missing]')" "true $(jq -nc --arg v "$VF" '[$v, false]')"
# a preset's slot back on the scene's own texture: a name in the scene, not a file to copy
jq --arg abs "$T/elsewhere/out.png" '.general.properties += {skin: {order: 30, text: "Skin", type: "scenetexture", value: "materials/skin.png"},
  skin2: {order: 31, text: "Skin 2", type: "scenetexture", value: $abs}}' "$IB/project.json" > "$IB/p.tmp" && mv "$IB/p.tmp" "$IB/project.json"
OWN=$LIB/workshop/910000506
mk_preset "$OWN" '"3354740764"' "Own skin" '{"skin":"files/eeeeee.png","skin2":"files/eeeeee.png"}' ""
mkdir -p "$OWN/files"; cp "$F1/files/eeeeee.png" "$OWN/files/"; OWNF=$(real "$OWN/files/eeeeee.png")
check "a preset's slots set to the scene's own defaults → 200, saved as they are, nothing copied" \
  "$(prop "$OWN" skin '.default') $(setp "$OWN" skin '"materials/skin.png"') $(picked workshop 910000506 skin) $(setp "$OWN" skin2 "\"$T/elsewhere/out.png\"") $(picked workshop 910000506 skin2)" \
  "\"$OWNF\" 200 materials/skin.png 200 $T/elsewhere/out.png"
: > "$T/loudness-calls"; estimate "$OWN"
check "…the player's map: the scene's texture by its name, a full path the scene names never" "$(sort -u "$T/loudness-calls")" "$IB {\"skin\":\"materials/skin.png\",\"skin2\":\"\"}"
state() { local f; for f in "$@"; do [ -e "$f" ] && echo kept || echo gone; done | paste -sd' '; }
# no two items share a copy: one picked from Liascape's own folder in the file dialog is copied again
setp "$IB" custom "\"$PK/blue.png\"" >/dev/null; S1F=$(picked workshop 3354740764 custom)
st=$(setp "$F1" custom "\"$S1F\""); S2F=$(picked workshop 3583880694 custom)
check "another item's copy picked for a preset's slot: a copy of its own" \
  "$st $([ "$S1F" != "$S2F" ] && echo own || echo shared) $(cmp -s "$S1F" "$S2F" && echo same)" "200 own same"
resetp "$F1" custom >/dev/null
check "…its reset deletes that one, never the other item's" "$(state "$S1F" "$S2F") $(picked workshop 3354740764 custom)" "kept gone $S1F"
# one item's two slots may name the same copy
setp "$IB" customtabimage "\"$S1F\"" >/dev/null
check "the item's own copy sent for its second slot: saved as it is" "$(picked workshop 3354740764 customtabimage)" "$S1F"
resetp "$IB" custom >/dev/null
check "…the first slot's reset keeps it, the second's deletes it" \
  "$(state "$S1F") $(resetp "$IB" customtabimage) $(state "$S1F")" "kept 200 gone"
# "Set per screen", another picture there, "Same everywhere", a reset, then its Undo: the older entry's pictures are there
perscreen() { api -X POST "$U/library/per-screen" -d "$(jq -nc --arg p "$IB" --argjson on "$1" '{path: $p, on: $on}')" >/dev/null; }
setp "$IB" custom "\"$PK/blue.png\"" >/dev/null; A1F=$(picked workshop 3354740764 custom)
perscreen true
api -X POST "$U/library/scene-props" -d "$(jq -nc --arg p "$IB" --arg v "$PK/blink.gif" '{path: $p, name: "custom", value: $v, place: "all"}')" >/dev/null
A2F=$(jq -r '.["3354740764"].screens.all.sceneProps.custom // "none"' "$LIB/workshop/index.json")
perscreen false; resetp "$IB" custom >/dev/null
check "a wallpaper's pictures from before Same everywhere stay for its Undo, a reset after it too" \
  "$([ "$A1F" != "$A2F" ] && basename "$A2F") $(state "$A1F" "$A2F") $(picked workshop 3354740764 custom)" "blink.gif kept kept none"
check "…Undo: the older entry's pictures are its values again" \
  "$(api -X POST "$U/library/undo" | jq -c .ok) $(state "$A1F" "$A2F") $(picked workshop 3354740764 custom)" "true kept kept $A1F"
api -X POST "$U/library/scene-props" -d "$(jq -nc --arg p "$IB" '{path: $p, name: "custom", reset: true, place: "all"}')" >/dev/null
check "…a reset on one screen deletes its picture alone" "$(state "$A1F" "$A2F") $(picked workshop 3354740764 custom)" "kept gone $A1F"
resetp "$IB" custom >/dev/null
check "…a reset on every screen deletes the other" "$(state "$A1F" "$A2F")" "gone gone"
check "the restored item's pick is still there after all that" "$(state "$VF")" kept
check "the picked files themselves are untouched" "$(ls "$PK" | tr '\n' ' ')" "blink.gif blue.png clip.mp4 folder.png notes.png pic.webp "
stopbe
# the library on a drive that isn't mounted: each start is judged alone, the pick put back in between (the old way of
# deleting what no index names took it at each)
cp -a "$(dirname "$VF")" "$T/pick.keep"
putback() { [ -e "$VF" ] || cp -a "$T/pick.keep" "$(dirname "$VF")"; }
start3() { startbe; for _ in $(seq 1 30); do [ -e "$VF" ] || break; sleep 0.1; done; }   # serve's start-up passes had 3 s
mv "$LIB" "$T/lib.drive"; mkdir "$LIB"   # the mount point, empty
start3; stopbe
check "started with the library's drive away: the pick stays" "$(state "$VF")" kept
putback
WE2=$T/we-synced/431960; mk_base "$WE2/900000098" "From Steam"
jqset "$SETTINGS" '.WorkshopFolder = $w | .AutoAddWeWallpapersToLibrary = true' --arg w "$WE2"
startbe
for _ in $(seq 1 100); do jq -e 'has("900000098")' "$LIB/local/index.json" >/dev/null 2>&1 && break; sleep 0.1; done
stopbe; putback
check "…the auto-import writes an index into the empty folder" "$(jq -c keys "$LIB/local/index.json")" '["900000098"]'
start3; stopbe
check "…and the next start keeps the pick just the same" "$(state "$VF")" kept
putback
jqset "$SETTINGS" '.WorkshopFolder = $w | .AutoAddWeWallpapersToLibrary = false' --arg w "$WE"
mv "$LIB" "$T/lib.mountpoint"; mv "$T/lib.drive" "$LIB"
# one source alone on such a drive (the pick's), while an item of another source names a pick of its own
SC2=$LIB/imported/slots; mk_base "$SC2" "Slots"
cp "$IB/project.json" "$SC2/project.json"; idx imported '.slots = {title: "Slots", isScene: true}'
startbe
setp "$SC2" custom "\"$PK/blue.png\"" >/dev/null; O1F=$(picked imported slots custom)
stopbe
mv "$LIB/workshop" "$T/workshop.drive"; mkdir "$LIB/workshop"
start3
check "one source's drive away, another source names a pick: a start keeps both" "$(state "$VF" "$O1F")" "kept kept"
putback
st=$(setp "$SC2" custom "\"$PK/blink.gif\""); O2F=$(picked imported slots custom)
check "…a new pick for the other source's scene deletes the copy it replaces alone" "$st $(state "$VF" "$O1F" "$O2F")" "200 kept gone kept"
putback
st=$(resetp "$SC2" custom)
check "…its reset, the only pick any index names: its copy alone" "$st $(state "$VF" "$O2F")" "200 kept gone"
putback; stopbe
mv "$LIB/workshop" "$T/workshop.mountpoint"; mv "$T/workshop.drive" "$LIB/workshop"
startbe
check "…mounted again: the item's pick is its value still" "$(prop "$VB" newproperty '[.value, .file.missing]')" "$(jq -nc --arg v "$VF" '[$v, false]')"
resetp "$VB" newproperty >/dev/null
check "…and its reset deletes it" "$(state "$VF")" gone
stopbe
rm -r "$SC2"; idx imported 'del(.slots)'

# ---- 3. the base trashed (no player: the library's side) ----------------------------------------------------------------
echo "== 3. the base trashed: its presets need it again (the WS tells the Library); Undo makes them playable"
startbe
# the backend's WebSocket (/events) as the UI opens it: Host 127.0.0.1:<port>, the token as ?token= → one message per line
python3 - "$PORT" "$TOKEN" > "$T/ws3.log" 2>&1 <<'PY' &
import socket, sys, base64, os
port, token = int(sys.argv[1]), sys.argv[2]
s = socket.create_connection(("127.0.0.1", port))
s.send(("GET /events?token=%s HTTP/1.1\r\nHost: 127.0.0.1:%d\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n"
        "Sec-WebSocket-Key: %s\r\nSec-WebSocket-Version: 13\r\n\r\n" % (token, port, base64.b64encode(os.urandom(16)).decode())).encode())
buf = b""
def need(n):
    global buf
    while len(buf) < n:
        d = s.recv(65536)
        if not d: sys.exit(0)
        buf += d
need(4)
while b"\r\n\r\n" not in buf: need(len(buf) + 1)
head, buf = buf.split(b"\r\n\r\n", 1)
print(head.split(b"\r\n")[0].decode(), flush=True)
while True:
    need(2); n = buf[1] & 0x7f; o = 2
    if n == 126: need(4); n = int.from_bytes(buf[2:4], "big"); o = 4
    elif n == 127: need(10); n = int.from_bytes(buf[2:10], "big"); o = 10
    need(o + n); msg = buf[o:o + n]; op = buf[0] & 0x0f; buf = buf[o + n:]
    if op == 1: print(msg.decode(errors="replace"), flush=True)
PY
WSP=$!
for _ in $(seq 1 50); do grep -q " 101 " "$T/ws3.log" 2>/dev/null && break; sleep 0.1; done
grep -q " 101 " "$T/ws3.log" || bad "WebSocket: $(head -c 200 "$T/ws3.log")"
synced() { grep -c '"library-synced"' "$T/ws3.log"; }
# the startup passes (library sync, facts) send their own library-synced: wait until 2 s go by without one
q=0; for _ in $(seq 1 100); do c=$(synced); sleep 0.5; [ "$(synced)" = "$c" ] && q=$((q + 1)) || q=0; [ $q -ge 4 ] && break; done
check "precondition: both presets play over workshop/900000001" "$(pf "$P1" '.presetReason') $(pf "$P2" '.presetReason')" "null null"
w0=$(synced)
st=$(api -o "$T/body" -w '%{http_code}' -X POST "$U/library/trash" -d "$(jq -nc --argjson i "$(item "$BASE")" '{items: [$i]}')")
check "trash the base → 200; both presets: needs its base scene" \
  "$st $(pf "$P1" '[.isPreset, .presetReason]') $(pf "$P2" '[.isPreset, .presetReason]')" \
  '200 [true,"Needs its base scene"] [true,"Needs its base scene"]'
for _ in $(seq 1 30); do [ "$(synced)" -gt "$w0" ] && break; sleep 0.1; done
check "…the WS says library-synced (the Library greys them out without a reload)" "$([ "$(synced)" -gt "$w0" ] && echo seen || echo none)" seen
w1=$(synced)
check "undo → the base is back, both presets playable again" \
  "$(api -X POST "$U/library/undo" | jq -c .ok) $(pf "$P1" '.presetReason') $(pf "$P2" '.presetReason')" "true null null"
for _ in $(seq 1 30); do [ "$(synced)" -gt "$w1" ] && break; sleep 0.1; done
check "…the WS says library-synced again" "$([ "$(synced)" -gt "$w1" ] && echo seen || echo none)" seen
kill "$WSP" 2>/dev/null
stopbe

echo "== clear library: the pictures picked for its scenes go, a trashed item's and one nobody took out stay"
startbe
setp "$VB" newproperty "\"$PK/clip.mp4\"" >/dev/null; TRF=$(picked workshop 2388299037 newproperty)
api -o /dev/null -X POST "$U/library/trash" -d "$(jq -nc --argjson i "$(item "$VB")" '{items: [$i]}')"
setp "$IB" custom "\"$PK/blue.png\"" >/dev/null; CLF=$(picked workshop 3354740764 custom)
st="$(state "$TRF" "$CLF" "$P3F") $(api -o /dev/null -w '%{http_code}' -X POST "$U/library/clear" -d '{}')"
check "clear library: the copy its scene named goes, no other" "$st $(state "$TRF" "$CLF" "$P3F")" "kept kept kept 200 kept gone kept"
check "…Undo of the delete before it: the trashed item's pick is its value again" \
  "$(api -X POST "$U/library/undo" | jq -c .ok) $(prop "$VB" newproperty '[.value, .file.missing]')" "true $(jq -nc --arg v "$TRF" '[$v, false]')"
stopbe

echo "RESULT pass=$PASS fail=$FAIL"
[ $FAIL = 0 ]
