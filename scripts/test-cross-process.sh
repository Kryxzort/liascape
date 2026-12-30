#!/usr/bin/env bash
# Hermetic test of read-modify-writes across liascape PROCESSES: the in-process locks (SettingsService's,
# LibraryStore's) don't reach the CLI or the daemons, so a keybind run locally (no backend answers) or
# `liascape restore`'s WE sync could lose an update another process saved meanwhile. Fires N concurrent
# `liascape volume-up` with no backend running — each one a local load → +5 → save of settings.json — and
# expects every step to land. Temp HOME + every XDG dir; never touches the real settings, a backend or a
# player (no serve.port → nothing to forward to; no player socket → the live push is a no-op).
# Then a settings.json that can't be read: the CLI's save and a backend's /settings set it aside whole, never over it.
# And `liascape apply` with the app closed: on every screen, as the app's own; a wallpaper that isn't there: refused before
# anything changes, by the CLI, /apply and a restore. A playlist bar, a saved playlist, a screens file and an unsubscribe queue
# that can't be read: set aside the same way. Two backends queueing unsubscribes at once: none lost.
#
# Usage: scripts/test-cross-process.sh [--no-build]
#   LIASCAPE_KEEP_TMP=1 keeps the temp folder; a failed run keeps only its logs / screenshots and prints where (last line).
# Needs: dotnet (or DOTNET=…), jq, curl. Last line `RESULT pass=N fail=M`, exit 0 = pass.
set -u
. "$(dirname "${BASH_SOURCE[0]}")/test-lock.sh" # one heavy test run at a time on this machine
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)  # physical path: a symlinked alias makes MSBuild delete its own outputs
. "$ROOT/scripts/test-tmp.sh"   # lp_tmp_done: the temp folder goes on exit; LIASCAPE_KEEP_TMP=1 keeps it
. "$ROOT/scripts/test-no-network.sh"   # lp_no_lookup: a name that resolves inside fails the run
BUILD=1; [ "${1:-}" = "--no-build" ] && BUILD=0
[ -n "${LIASCAPE_NETNS:-}" ] && BUILD=0   # built outside, before the namespace
DOTNET=${DOTNET:-$(command -v dotnet || true)}
[ -n "$DOTNET" ] || { echo "dotnet not found — set DOTNET=/path/to/dotnet"; exit 2; }
command -v jq >/dev/null || { echo "missing: jq"; exit 2; }
# LIASCAPE_XP_DLL: another backend build to test (an older commit's, for a RED run)
DLL=${LIASCAPE_XP_DLL:-$ROOT/src/backend/bin/Debug/net10.0/liascape-backend.dll}
if [ $BUILD = 1 ]; then
  "$DOTNET" build "$ROOT/src/backend" -nologo -v q 2>&1 | grep -E " error |Build succeeded" | sort -u
  [ ${PIPESTATUS[0]} = 0 ] || { echo "dotnet build failed"; exit 2; }
fi
[ -f "$DLL" ] || { echo "not built: $DLL (drop --no-build)"; exit 2; }

# Everything from here on runs in its own network namespace (scripts/test-netns.sh, as this user): what the suite starts
# (the backend, the player, mpv, ffmpeg) reaches no real network and looks no name up, under the backend's own
# LIASCAPE_TEST_NO_NETWORK guard. exec'd in place: this pid keeps the test lock.
if [ -z "${LIASCAPE_NETNS:-}" ]; then
  NSD=$(lp_tmp_make liascape-ns)
  LIASCAPE_NETNS=$NSD exec unshare -rnm bash "$ROOT/scripts/test-netns.sh" --own-uid "$NSD" bash "${BASH_SOURCE[0]}" "$@"
fi
lp_netns_entered
lp_no_lookup "RESULT pass=0 fail=1" || exit 1
T=$(lp_tmp_make liascape-xp)
mkdir -p "$T/backend"; cp -a "$(dirname "$DLL")/." "$T/backend/" || { echo "ABORT: can't copy the backend build"; exit 2; }
DLL=$T/backend/liascape-backend.dll
mkdir -p "$T/home/.config/liascape" "$T/home/.cache" "$T/home/.local/share" "$T/rt" "$T/st"
export HOME=$T/home XDG_CONFIG_HOME=$T/home/.config XDG_CACHE_HOME=$T/home/.cache XDG_DATA_HOME=$T/home/.local/share
export LIASCAPE_SECRETS=file # Helpers/SecretStore.cs: the Steam secrets never reach the session's keyring from a test
# never the desktop's session bus: a test backend puts no tray icon in the user's bar (Helpers/TrayHelper.cs)
export DBUS_SESSION_BUS_ADDRESS=unix:path=$T/no-bus
# the player: an `exit 1` stub, so no real liascape-player ever starts here
mkdir -p "$T/bin"; printf '#!/bin/sh\nexit 1\n' > "$T/bin/liascape-player"; chmod +x "$T/bin/liascape-player"
export LIASCAPE_PLAYER_BIN=$T/bin/liascape-player
export XDG_RUNTIME_DIR=$T/rt XDG_STATE_HOME=$T/st DOTNET_CLI_TELEMETRY_OPTOUT=1 DOTNET_NOLOGO=1
unset LIASCAPE_PLAYER_SOCKET LD_LIBRARY_PATH WAYLAND_DISPLAY DISPLAY HYPRLAND_INSTANCE_SIGNATURE SWAYSOCK LIASCAPE_UI_DIR LIASCAPE_PORT
# (a stopped serve leaves a previews worker behind, which would go on in the checkout once the temp folder is gone)
cleanup() { rc=$?; [ -n "$BP" ] && kill "$BP" 2>/dev/null; pkill -f "$T/backend/.*previews-worker"; lp_tmp_done "$T" liascape-xp- "$rc"; }
BP=""
trap cleanup EXIT
pass=0; fail=0
ok()  { echo "  ok   $*"; pass=$((pass+1)); }
bad() { echo "  FAIL $*"; fail=$((fail+1)); }
SJ=$XDG_CONFIG_HOME/liascape/settings.json

N=16
for round in 1 2 3; do
  echo '{"Volume":0,"VolumeKeyTarget":"global","AutoMute":false}' > "$SJ"
  pids=()
  for _ in $(seq 1 $N); do "$DOTNET" "$DLL" volume-up >>"$T/cli.log" 2>&1 & pids+=($!); done
  codes=0; for p in "${pids[@]}"; do wait "$p" || codes=$((codes+1)); done
  v=$(jq -r '.Volume' "$SJ" 2>/dev/null)
  want=$((N*5))
  [ "$codes" = 0 ] || bad "round $round: $codes of $N command runs exited non-zero ($(tail -2 "$T/cli.log" | tr '\n' ' '))"
  if [ "$v" = "$want" ]; then ok "round $round: $N concurrent local volume-ups → $v"
  else bad "round $round: $N concurrent local volume-ups → $v, expected $want (lost $(( (want - ${v:-0}) / 5 )))"; fi
done

# damaged settings: a settings.json that can't be read (a hand edit's typo, an empty file after a power cut, a value of the
# wrong kind) is set aside whole by the next save, never written over with the defaults, whoever saves: the CLI or /settings
CF=$XDG_CONFIG_HOME/liascape
same() { [ "$2" = "$3" ] && ok "$1" || bad "$1: got '$2', expected '$3'"; }
aside() { find "$CF" -maxdepth 1 -name 'settings.json.bad-*' | sort; }
start_serve() { # its log goes on where the last one's ended
  rm -f "$CF/serve.port"
  "$DOTNET" "$DLL" serve >> "$T/backend.log" 2>&1 & BP=$!
  for _ in $(seq 1 200); do [ -s "$CF/serve.port" ] && break; kill -0 $BP 2>/dev/null || break; sleep 0.1; done
}
stop_serve() { kill "$BP" 2>/dev/null; wait "$BP" 2>/dev/null; BP=""; }
damaged() { # $1 = what it is, $2 = the file's text; then a CLI save
  rm -f "$SJ" "$CF"/settings.json.bad-*
  printf '%s' "$2" > "$SJ"
  "$DOTNET" "$DLL" volume-down >>"$T/cli.log" 2>&1; local rc=$?
  same "$1: the save itself lands" "$rc $(jq -r .Volume "$SJ" 2>/dev/null)" "0 95"
  same "$1: the damaged file is kept whole beside it" "$(aside | wc -l) $(cat $(aside) /dev/null)" "1 $2"
}
damaged "a trailing comma" '{"Volume":30,"Theme":"Nord","VolumeKeyTarget":"global","LastSession":{"Paths":["/a.mp4"]},}'
damaged "a value of the wrong kind" '{"Volume":"loud","Theme":"Nord"}'
damaged "an empty file" ''
rm -f "$SJ" "$CF"/settings.json.bad-*
"$DOTNET" "$DLL" volume-down >>"$T/cli.log" 2>&1
same "no settings yet: nothing is set aside" "$(aside | wc -l) $(jq -r .Volume "$SJ")" "0 95"
printf '%s' '{"Volume":30,"Theme":"Nord",}' > "$SJ"
start_serve
api() { curl -s -m 20 -H "X-Liascape-Token: $(cat "$CF/serve.token")" -H 'Content-Type: application/json' "http://127.0.0.1:$(cat "$CF/serve.port")$1" "${@:2}"; }
health() { api /health/features | jq -r '.features[] | select(.id == "settings-file") | .reason'; }
same "a backend started on a damaged file leaves it as it is" "$(cat "$SJ")" '{"Volume":30,"Theme":"Nord",}'
case "$(health)" in "settings.json can't be read"*) ok "…and says so in the feature health" ;; *) bad "…its feature health says: $(health)" ;; esac
same "a refused /settings leaves it as it is" "$(api /settings -o /dev/null -w '%{http_code}' -d '{"volume":"loud"}') $(cat "$SJ") $(aside | wc -l)" '400 {"Volume":30,"Theme":"Nord",} 0'
same "/settings on it answers 200" "$(api /settings -o /dev/null -w '%{http_code}' -d '{"volume":44}')" "200"
same "…saves the change" "$(jq -r .Volume "$SJ")" "44"
same "…and keeps the damaged file whole" "$(aside | wc -l) $(cat $(aside) /dev/null)" '1 {"Volume":30,"Theme":"Nord",}'
case "$(health)" in *"set aside as $(basename "$(aside)")"*) ok "…named in the feature health" ;; *) bad "…the feature health says: $(health)" ;; esac
stop_serve

# nothing told: settings.json can hold private values, so what is said of a damaged one is the kind of fault and its line, never
# a word of the file (the JSON reader's own message quotes it); the file set aside is the user's alone, and one damaged file
# makes one, however many starts, reads and saves follow
rm -f "$SJ" "$CF"/settings.json.bad-*; : > "$T/backend.log"
SECRET=tokS3CRETabc123
printf '{"Volume":30,\n"Theme":%s}' "$SECRET" > "$SJ"; chmod 644 "$SJ"
start_serve
H1=$(health); stop_serve
start_serve
H2=$(health)
same "two starts and a read on a damaged file set nothing aside" "$(aside | wc -l) $(cat "$SJ" | wc -c)" "0 $(printf '{"Volume":30,\n"Theme":%s}' "$SECRET" | wc -c)"
for v in 41 42 43; do api /settings -o /dev/null -d "{\"volume\":$v}"; done
H3=$(health); stop_serve
start_serve; stop_serve
same "three saves and two more starts: one file set aside, the last save kept" "$(aside | wc -l) $(jq -r .Volume "$SJ")" "1 43"
same "…readable by the user alone, whatever the damaged one was" "$(stat -c %a $(aside)) $(stat -c %a "$SJ")" "600 600"
case "$H1" in *"can't be read (not valid JSON at line 2)"*) ok "the feature health says what kind of fault, and its line" ;; *) bad "the feature health says: $H1" ;; esac
printf '{"Volume":30,\n"Theme":%s}' "$SECRET" > "$SJ"; chmod 644 "$SJ"
"$DOTNET" "$DLL" volume-down >"$T/told.log" 2>&1
same "damaged anew: a second one, the first as it was" "$(aside | wc -l) $(cat $(aside) | grep -c "$SECRET")" "2 2"
same "…readable by the user alone from the CLI too" "$(stat -c %a $(aside) | sort -u)" "600"
grep -q "settings.json can't be read (not valid JSON at line 2); set aside as" "$T/told.log" && ok "…the CLI says so" || bad "…the CLI said: $(cat "$T/told.log")"
same "no word of the file in the CLI's output, the backend's log or the feature health" \
  "$(cat "$T/told.log" "$T/backend.log" - <<<"$H1$H2$H3" | grep -ciE "s3cret|tokS")" "0"
for c in "a value of the wrong kind at line 2|{\"Theme\":\"x\",\n\"Volume\":\"loud\"}" "it's empty|" "it holds nothing|null"; do
  rm -f "$CF"/settings.json.bad-*; printf "${c#*|}" > "$SJ"
  "$DOTNET" "$DLL" volume-down >"$T/told.log" 2>&1
  grep -qF "settings.json can't be read (${c%%|*}); set aside as" "$T/told.log" && ok "told as: ${c%%|*}" || bad "told as ${c%%|*}? it said: $(cat "$T/told.log")"
done
# a disk that can't take the fresh file: the damaged one stays where it is, and tries again set nothing aside
rm -f "$CF"/settings.json.bad-*; printf '{"Theme":%s}' "$SECRET" > "$SJ"
for _ in 1 2; do (trap '' XFSZ; ulimit -f 0; DOTNET_EnableWriteXorExecute=0 DOTNET_EnableDiagnostics=0 "$DOTNET" "$DLL" volume-down 2>&1 | cat) > /dev/null; done
same "a save that can't write the fresh file leaves the damaged one in place" "$(aside | wc -l) $(cat "$SJ" 2>/dev/null)" "0 {\"Theme\":$SECRET}"
# an editor that writes in place: half a file under its hand is no damaged one
rm -f "$SJ"; printf '{"Volume":30,"Theme":"No' > "$SJ"
(sleep 0.6; printf 'rd"}' >> "$SJ") &
"$DOTNET" "$DLL" volume-down >>"$T/cli.log" 2>&1; wait $!
same "a file still being written is waited for, never set aside" "$(aside | wc -l) $(jq -c '[.Volume, .Theme]' "$SJ")" '0 [25,"Nord"]'
rm -f "$CF"/settings.json.bad-*

# apply, the app closed: the wallpaper goes on every screen, as the running app's /apply and a Play do: a screen with a
# wallpaper of its own, connected or not, follows All again
rm -f "$CF"/settings.json.bad-* "$CF/serve.port"
: > "$T/a b ü.mp4"
own() { printf '{"Screens":[{"Id":"s1","Name":"Desk","Connector":"DP-1","Follow":false,"Volume":20,"Session":{"Paths":["/own.mp4"],"Playlist":false}},{"Id":"s2","Name":"TV","Connector":"HDMI-A-1"}],"NextId":3}' > "$CF/screens.json"; }
screens() { jq -c '[.Screens[] | [.Id, .Follow, .Session.Paths, .Volume]]' "$CF/screens.json"; }
own
same "one screen has its own wallpaper before it" "$(screens)" '[["s1",false,["/own.mp4"],20],["s2",null,null,null]]'
"$DOTNET" "$DLL" apply "$T/a b ü.mp4" >>"$T/cli.log" 2>&1; rc=$?
same "liascape apply with the app closed: every screen follows All again, its settings kept" "$rc $(screens)" '0 [["s1",true,null,20],["s2",true,null,null]]'
same "…and it is the session a restore plays" "$(jq -c .LastSession "$SJ")" "$(jq -nc --arg p "$T/a b ü.mp4" '{Paths: [$p], Playlist: false}')"
own; mkdir -p "$T/scene"
"$DOTNET" "$DLL" apply "$T/scene" >"$T/refused.log" 2>&1; rc=$?
same "a refused apply leaves the screen its own wallpaper" "$rc $(grep -c 'Play scenes' "$T/refused.log") $(screens)" '1 1 [["s1",false,["/own.mp4"],20],["s2",null,null,null]]'
printf '{bad' > "$CF/screens.json"
"$DOTNET" "$DLL" apply "$T/a b ü.mp4" >>"$T/cli.log" 2>&1; rc=$?
same "a screens file that can't be read refuses no apply on every screen, and stays as it is" "$rc $(cat "$CF/screens.json")" '0 {bad'
rm -f "$CF/screens.json"

# nothing there: a path that leads to no wallpaper (a typo, a drive that isn't connected, a library item whose link is dead, a
# scene's folder, a relative path) is refused with why and a non-zero exit, the bar, the session and the screens as they were
own; printf '{"VideoPaths":["/p1.mp4","/p2.mp4"],"Name":"Mine"}' > "$CF/playlist_state.json"
printf '{"NoAudio":true,"ShowTrayIcon":false,"AllowScenes":true,"AutoAddWeWallpapersToLibrary":false,"LastSession":{"Paths":["/p1.mp4","/p2.mp4"],"Playlist":true}}' > "$SJ"
LI=$XDG_DATA_HOME/liascape/library/imported; mkdir -p "$LI/dead" "$LI/round"
ln -s "$T/drive/gone.mp4" "$LI/dead/gone.mp4"; ln -s round.mp4 "$LI/round/round.mp4"; ln -s "$T/drive/scene" "$T/scenelink"
state() { cat "$CF/playlist_state.json" "$CF/screens.json" "$XDG_DATA_HOME/liascape/recent.json" 2>/dev/null; jq -c .LastSession "$SJ"; }
S0=$(state)
WHY='isn'"'"'t there: it was moved or deleted, or the drive it is on isn'"'"'t connected.'
refused() { # $1 = the app closed / open, then what isn't there: its path
  local how=$1 p; shift
  for p; do
    "$DOTNET" "$DLL" apply "$p" >"$T/refused.log" 2>&1; rc=$?
    same "$how: liascape apply of ${p#"$T"/} is refused with why" "$rc $(grep -cF "\"$(basename "$p")\" $WHY" "$T/refused.log")" "1 1"
  done
  same "$how: …the bar, the session, the screens and Recent as they were" "$(state)" "$S0"
}
GONE=("$T/typo ü.mp4" "$LI/dead/gone.mp4" "$LI/round/round.mp4" "$T/drive/scene" "$T/scenelink" "$T/scene-typo/")
refused "the app closed" "${GONE[@]}"
(cd "$T" && "$DOTNET" "$DLL" apply "a b ü.mp4") >"$T/refused.log" 2>&1; rc=$?
same "a relative path is refused, whatever folder it is typed in" "$rc $(grep -c "absolute path" "$T/refused.log") $(state)" "2 1 $S0"
start_serve
refused "the app open" "${GONE[@]}"
posta() { api /apply -o "$T/body" -w '%{http_code}' -d "$(jq -nc --arg p "$1" '{path: $p}')" | cut -c1; }
same "/apply of one that isn't there" "$(posta "$T/typo.mp4") $(jq -r .error "$T/body") $(state)" "5 \"typo.mp4\" $WHY $S0"
same "/apply of a relative path, and of none" "$(posta "a b ü.mp4") $(posta "") $(jq -r .error "$T/body") $(state)" "5 5 Give the wallpaper's absolute path. $S0"
stop_serve
# a single wallpaper on a drive that isn't connected yet at login: the restore says so and keeps the session, for the next one
printf '{"NoAudio":true,"ShowTrayIcon":false,"LastSession":{"Paths":["%s"],"Playlist":false}}' "$T/drive/last.mp4" > "$SJ"
S0=$(state)
"$DOTNET" "$DLL" restore >"$T/refused.log" 2>&1; rc=$?
same "a restore keeps the session of a wallpaper that isn't there" "$rc $(state)" "1 $S0"
# next and random pass over what isn't there: they land on the one item that is, never on a dead link
mkdir -p "$LI/live"; : > "$LI/live/live.mp4"
for v in next next random random; do "$DOTNET" "$DLL" $v >>"$T/cli.log" 2>&1; jq -r '.LastSession.Paths[0]' "$SJ"; done > "$T/steps.txt"
same "next and random pass over what isn't there" "$(sort -u "$T/steps.txt")" "$LI/live/live.mp4"
rm "$LI/live/live.mp4"; S0=$(state)
"$DOTNET" "$DLL" next >"$T/refused.log" 2>&1; rc=$?
same "…and say so when nothing is, the session kept" "$rc $(grep -c "No wallpaper in the library is there" "$T/refused.log") $(state)" "1 1 $S0"
rm -rf "$LI" "$T/scenelink"; rm -f "$CF/screens.json" "$CF/playlist_state.json"

# damaged bars: All's bar, a screen's own and a saved playlist that can't be read: empty to a reader, left as they are by it, set
# aside whole by the next save, named in the feature health; never a word of them told
rm -f "$CF"/*.bad-*; : > "$T/backend.log"
PL=$XDG_DATA_HOME/liascape/playlists; mkdir -p "$PL"
HURT=$(printf '{"VideoPaths":["/p1.mp4"],\n"Name":%s}' "$SECRET")
printf '{"NoAudio":true,"ShowTrayIcon":false}' > "$SJ"
for f in "$CF/playlist_state.json" "$CF/playlist_state.s1.json" "$PL/Mine.json" "$PL/Other.json"; do printf '%s' "$HURT" > "$f"; touch -d '1 minute ago' "$f"; done
bads() { find "$1" -maxdepth 1 -name "$2.bad-*" | sort; }
why() { api /health/features | jq -r --arg id "$1" '.features[] | select(.id == $id) | .reason'; }
start_serve
R=$(api /playlist/state; api "/playlist/state?screen=s1"; api /playlist/load -d '{"name":"Mine"}'); H1=$(why playlist-files); stop_serve; start_serve
same "a start and a read leave damaged playlists as they are" "$(cat "$CF/playlist_state.json" "$CF/playlist_state.s1.json" "$PL/Mine.json") $(find "$CF" "$PL" -name '*.bad-*' | wc -l)" "$HURT$HURT$HURT 0"
n=0; for f in playlist_state.json playlist_state.s1.json Mine.json Other.json; do [[ "$H1" == *"$f can't be read (not valid JSON at line 2)"* ]] && n=$((n+1)); done
same "…each named in the feature health with its fault" "$n" "4"
for v in 1 2; do for q in "" "?screen=s1"; do api "/playlist/state$q" -o /dev/null -d "{\"videoPaths\":[\"/n$v.mp4\"]}"; done; api /playlist/save -o /dev/null -d "{\"name\":\"Mine\",\"playlist\":{\"videoPaths\":[\"/n$v.mp4\"],\"name\":\"Mine\"}}"; done
for f in "$CF/playlist_state.json" "$CF/playlist_state.s1.json" "$PL/Mine.json"; do
  same "two saves of ${f##*/}: saved, the damaged one kept whole, once" "$(jq -c .VideoPaths "$f") $(bads "$(dirname "$f")" "$(basename "$f")" | wc -l) $(cat "$f".bad-*)" "[\"/n2.mp4\"] 1 $HURT"
done
same "…the saved playlists' list doesn't show it" "$(api /playlist/names | jq -c .)" '["Mine","Other"]'
H2=$(why playlist-files); [[ "$H2" == *"set aside as $(basename "$(bads "$CF" playlist_state.json)")"* && "$H2" == *"$(basename "$(bads "$PL" Mine.json)")"* ]] && ok "…named in the feature health" || bad "…the feature health says: $H2"
rm -f "$CF"/*.bad-* "$PL"/*.bad-* "$PL/Other.json"
same "…until they are gone" "$(why playlist-files)" ""

# damaged screens: no screens to a reader; the next change (the screen sync's, a Settings one) sets the file aside whole, and a
# fresh one's new screens take no id a bar beside it has
printf '{"Screens":[{"Id":"s1","Name":%s}],\n"NextId":2,}' "$SECRET" > "$CF/screens.json"; HURT=$(cat "$CF/screens.json"); touch -d '1 minute ago' "$CF/screens.json"
api /screens -o /dev/null; H3=$(why screens-file)
same "a read leaves a damaged screens file as it is" "$(cat "$CF/screens.json") $(bads "$CF" screens.json | wc -l)" "$HURT 0"
[[ "$H3" == *"screens.json can't be read (not valid JSON at line 1)"* ]] && ok "…named in the feature health" || bad "…the feature health says: $H3"
for k in focused picked; do C=$(api /screens/all -o "$T/body" -w '%{http_code}' -d "{\"keybinds\":\"$k\"}"); done
same "two changes: saved, the damaged one kept whole, once" "$C $(jq -c '[.Keybinds, .NextId]' "$CF/screens.json") $(bads "$CF" screens.json | wc -l) $(cat "$CF"/screens.json.bad-*)" "200 [\"picked\",2] 1 $HURT"
H4=$(why screens-file); [[ "$H4" == *"set aside as $(basename "$(bads "$CF" screens.json)")"* ]] && ok "…named in the feature health" || bad "…the feature health says: $H4"
stop_serve
same "no word of a playlist or the screens in the backend's log, its answers or the feature health" "$(cat "$T/backend.log" - <<<"$R$H1$H2$H3$H4" | grep -ciE "s3cret|tokS")" "0"
# one that can't be set aside refuses the save, the file as it was (a folder that lets nothing in or out)
rm -f "$CF"/*.bad-*; printf '{bad' > "$CF/playlist_state.json"; touch -d '1 minute ago' "$CF/playlist_state.json"
start_serve; chmod 500 "$CF"
C=$(api /playlist/state -o "$T/body" -w '%{http_code}' -d '{"videoPaths":["/n.mp4"]}'); chmod 700 "$CF"; stop_serve
same "a bar that can't be set aside stays as it is" "$(cat "$CF/playlist_state.json") $(bads "$CF" playlist_state.json | wc -l)" "{bad 0"
rm -f "$CF/playlist_state.json"

# the unsubscribe queue: two backends on one library, each queueing its own unsubscribes at once. Every id stays queued, through
# the drains after the Undo window too (none has a folder in Steam's: nothing opens, each is noted as unsubscribed)
Q=$CF/workshop_unsub.json; rm -f "$Q"
unsub() { # $1 = a backend's port, $2 = the first of its 40 ids
  seq "$2" $(($2 + 39)) | xargs -P 8 -I{} curl -s -m 20 -o /dev/null -w '%{http_code}\n' -H "X-Liascape-Token: $(cat "$CF/serve.token")" -H 'Content-Type: application/json' \
    -d '{"workshopId":"{}"}' "http://127.0.0.1:$1/workshop/unsubscribe"
}
queued() { jq -r '.Pending + .Blocked | unique | length' "$Q"; }
start_serve; B1=$BP; P1=$(cat "$CF/serve.port")
start_serve; P2=$(cat "$CF/serve.port")
if [ "$P1" = "$P2" ] || ! kill -0 "$B1" 2>/dev/null; then bad "two backends at once (ports $P1 $P2): proved nothing"; fi
unsub "$P1" 820000100 > "$T/u1" & U1=$!; unsub "$P2" 820000200 > "$T/u2"; wait $U1
same "two backends queue 40 unsubscribes each at once: all answered, none lost" "$(sort -u "$T/u1" "$T/u2") $(queued)" "200 80"
for _ in $(seq 1 200); do [ "$(jq '.Pending | length' "$Q")" = 0 ] && break; sleep 0.1; done
same "…and none once both have sent theirs" "$(jq -r '[(.Pending | length), (.Blocked | length)] | @tsv' "$Q")" "0	80"
kill "$B1" 2>/dev/null; wait "$B1" 2>/dev/null; stop_serve

# a damaged queue: left as it is by a start and a read, set aside whole by the next change, named in the feature health
rm -f "$CF"/*.bad-*; HURT=$(printf '{"Pending":[],\n"Blocked":[%s]}' "$SECRET"); printf '%s' "$HURT" > "$Q"; touch -d '1 minute ago' "$Q"; : > "$T/backend.log"
start_serve; api /workshop/queue -o /dev/null; H1=$(why unsubscribe-queue)
same "a start and a read leave a damaged unsubscribe queue as it is" "$(cat "$Q") $(bads "$CF" workshop_unsub.json | wc -l)" "$HURT 0"
[[ "$H1" == *"workshop_unsub.json can't be read (not valid JSON at line 2)"* ]] && ok "…named in the feature health" || bad "…the feature health says: $H1"
for i in 820000301 820000302; do api /workshop/unsubscribe -o /dev/null -d "{\"workshopId\":\"$i\"}"; done
same "two unsubscribes: queued, the damaged one kept whole, once" "$(jq -c .Blocked "$Q") $(bads "$CF" workshop_unsub.json | wc -l) $(cat "$CF"/workshop_unsub.json.bad-*)" "[\"820000301\",\"820000302\"] 1 $HURT"
H2=$(why unsubscribe-queue); [[ "$H2" == *"set aside as $(basename "$(bads "$CF" workshop_unsub.json)")"* ]] && ok "…named in the feature health" || bad "…the feature health says: $H2"
stop_serve
same "no word of it in the backend's log or the feature health" "$(cat "$T/backend.log" - <<<"$H1$H2" | grep -ciE "s3cret|tokS")" "0"

echo "RESULT pass=$pass fail=$fail"
[ $fail = 0 ]
