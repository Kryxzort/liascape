#!/usr/bin/env bash
# Hermetic test of the quick switcher (`liascape switcher`: src/player/src/bin/liascape-switcher/, its list and Enter in
# src/backend/Web/SwitcherOps.cs):
#  list:     `liascape-backend switcher-list` with no backend: the library by recent (played newest first, then the newest
#            added), hidden cards left out; a playlist bar with no rotation in its order (sequential) or the ones played
#            lately first (shuffled); a sequential and a shuffled rotation: it opens on what plays, what played to its left
#            in the order it played, to its right what the nexts then play, in order; a bar item hidden in the Library
#            listed but not searched; the saved playlists after the bar, A to Z (what Ctrl+Tab steps through). With two
#            screens, the list of the one Enter acts on ("Keybinds act on"; `--opened-on <json>`, or `-`: named on stdin): its
#            own wallpaper or rotation and bar, All's for one that follows All, out of use, unknown, unplugged or not named;
#            a rotation stepping meanwhile; the only screen; no player (none started); stopped.
#            An unreadable hidden.json: none of the library is listed or searched, and it says so; the playlists as ever.
#  previews: an item's widest preview clip of its current file (another file's clip never), its gif, its still; the clip
#            store read once per listing, however many videos it lists.
#  pick:     `switcher-pick <path>` plays it (no backend: here; a backend serving: through its /switcher/pick, which needs
#            the token and an absolute path); a path it can't play answers why, exit 1; `switcher-pick <path> <playlist>`
#            puts that saved playlist into the bar and plays it from the path (one it doesn't hold, or can't play: why, exit
#            1, the bar and a running rotation's history as they were). Where it plays, by "Keybinds act on" (two monitors of
#            one model, by their serials, with a backend and without): every screen; the screen the switcher opened on alone
#            (following All, with its own wallpaper, a saved playlist, its own rotation, All's rotation; plugged into another
#            port since; out of use, unplugged or the only one: every screen); the one picked in the app.
#  drive:    the real switcher in a private headless Sway (layer-shell, screencopy, a virtual keyboard and pointer): its
#            open time (the median of 3, from `liascape switcher` to its first frame with the carousel) under 300 ms;
#            Right / Left move; typing searches the whole library (a playlist-only item never), Backspace brings the list
#            back; Esc closes without playing; Enter plays the picked one; a click on a side card centres it, on the centre
#            card plays it; the wheel (a mouse on another seat come and gone meanwhile); `liascape switcher` again closes
#            the open one; a theme changed in settings.json while open
#            shows at once; the screen dimmed, the centre card in the theme's accent, nothing left once closed; a fast
#            scroll (30 steps 20 ms apart over 40 previews): while it moves each frame's work under a 60 Hz frame, none
#            two frames apart, and as it lands no preview's core made on the loop, none over 5 ms of it; a search with no
#            match while previews are made goes still once its fades end; the grid: Down
#            opens the playlist in its order on the strip's card, its first frame under 300 ms from the key;
#            Right / Down / Up move, Down on the last row wraps to the top, Up from the top row goes back to the strip;
#            typing finds the playlist's own cards; a click picks a card; Tab shows the library by recent with the
#            playlist's cards marked, Shift+Tab goes back; Ctrl+Tab / Ctrl+Shift+Tab step through the playlists (in
#            the strip too, where Enter then plays that saved playlist from its card); at rest one core plays (the
#            picked card's), the others show their stills; no frame of the grid or the fast scroll spends over 5 ms
#            freeing a closed preview's render context; Esc goes back to the strip, Esc again closes; motion off it
#            still opens (a mid-fade screenshot to judge); a GIF-only and a clip-only card show their first frame, made
#            by `switcher-still` and named as their card's picture by the next listing; every grid still at its card's own
#            pixels, a still smaller than its card giving way to the video's frame; the highlight glides to the card moved
#            to (motion off: at once), a row the screen's edge cuts scrolled into by a fraction of a row, the grid's frame
#            times printed; the background changed live while open: Dim (the desktop sharp, half dimmed), Blur's
#            strength, Wallpaper (the player's own picture, nothing of the desktop), motion off too, Blur after opening on
#            Dim; an input method (scripts/test-fixtures/wl-input-method.py, a zwp_input_method_v2 client the Sway relays
#            the text input to): turned on for the search box, its preedit drawn underlined at the caret and not yet searched
#            (the clause it highlights inverted), its commit "日本" finding a Japanese title, its delete_surrounding_text, the search text sent back, plain keys
#            still typing beside it, the same in the grid (drawn in its search box), turned off on close; the blurred
#            desktop upright on a monitor turned or mirrored each of the eight ways; opened on the
#            second of two identical outputs, Enter names it and (Keybinds act on: the focused screen) plays there alone.
#  kwin:     the real switcher in a private headless KWin (no screencopy; its own bus): the desktop copied through
#            KWin's screenshot (org.kde.KWin.ScreenShot2) and blurred, opening under 1 s; typing, the grid and Esc by a
#            keyboard of KWin's own (org_kde_kwin_fake_input); opened on Dim and on Wallpaper, each shown as on Sway,
#            the copy taken all the same: a live change to Blur (at its strength) has it; with a bus that never answers
#            and with none, the dim alone, as fast.
# Runs in its own network namespace (`unshare -rnm` + `scripts/test-netns.sh --own-uid`), a temp HOME + XDG dirs, a
# private headless liascape-player (no audio), a private headless Sway, then a private headless KWin on its own session
# bus. Never the desktop's compositor, bus or player.
#
# Usage: scripts/test-switcher.sh [--no-build]   LIASCAPE_BACKEND_DLL=<dll>: another backend build (a RED run).
#   LIASCAPE_SWITCHER_SHOTS=<dir>: copy the screenshots there. LIASCAPE_KEEP_TMP=1 keeps the temp folder; a failed run
#   keeps only its logs and screenshots and prints where (last line).
# Needs (the dev shell has them): cargo, dotnet (or DOTNET=…), sway, wtype, wlrctl, grim, ffmpeg, unshare + ip, jq, python3,
# strace, kwin_wayland, dbus-daemon, busctl.
# Last line `RESULT pass=N fail=M`, exit 0 = pass.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"
if [ -z "${LIASCAPE_SWITCHER_T:-}" ]; then
  . "$ROOT/scripts/test-lock.sh"
  BUILD=1; [ "${1:-}" = "--no-build" ] && BUILD=0
  DOTNET=${DOTNET:-$(command -v dotnet || true)}
  [ -n "$DOTNET" ] || { echo "dotnet not found — set DOTNET=/path/to/dotnet"; exit 2; }
  for t in cargo sway wtype wlrctl grim ffmpeg unshare ip jq python3 strace timeout kwin_wayland dbus-daemon busctl; do command -v $t >/dev/null || { echo "missing: $t (run in the dev shell)"; exit 2; }; done
  DLL=${LIASCAPE_BACKEND_DLL:-$ROOT/src/backend/bin/Debug/net10.0/liascape-backend.dll}
  PB=$ROOT/src/player/target/debug
  if [ $BUILD = 1 ]; then
    cargo build --quiet --manifest-path "$ROOT/src/player/Cargo.toml" --bin liascape-player --bin liascape-switcher \
      || { echo "cargo build failed"; exit 2; }
    if [ -z "${LIASCAPE_BACKEND_DLL:-}" ]; then
      "$DOTNET" build "$ROOT/src/backend" -nologo -v q 2>&1 | grep -E " error |Build succeeded" | sort -u
      [ ${PIPESTATUS[0]} = 0 ] || { echo "dotnet build failed"; exit 2; }
    fi
  fi
  [ -f "$DLL" ] || { echo "not built: $DLL (drop --no-build)"; exit 2; }
  [ -x "$PB/liascape-player" ] || { echo "not built: $PB/liascape-player (drop --no-build)"; exit 2; }
  T=$(lp_tmp_make liascape-sw)   # short: unix socket paths must be < 108 bytes
  mkdir -p "$T/backend" "$T/bin"; cp -a "$(dirname "$DLL")/." "$T/backend/" || { echo "ABORT: can't copy the backend build"; exit 2; }
  # copies: a rebuild mid-run must not change what is under test (a RED run may have no switcher at all)
  cp "$PB/liascape-player" "$T/bin/" || { echo "ABORT: can't copy the player"; exit 2; }
  [ -x "$PB/liascape-switcher" ] && cp "$PB/liascape-switcher" "$T/bin/"
  cleanup() { rc=$?; trap - EXIT INT TERM HUP; lp_tmp_done "$T" liascape-sw- "$rc"; }
  trap cleanup EXIT
  trap 'exit 130' INT TERM HUP
  export DOTNET LIASCAPE_SWITCHER_T=$T
  timeout -k 10 600 unshare -rnm bash "$ROOT/scripts/test-netns.sh" --own-uid "$T" bash "${BASH_SOURCE[0]}"
  exit $?
fi

T=$LIASCAPE_SWITCHER_T
DLL=$T/backend/liascape-backend.dll
B=$T/bin/liascape-player
DOTNET=$(readlink -f "$DOTNET")
. "$ROOT/scripts/test-no-network.sh"
lp_netns_entered
PASS=0; FAIL=0
ok() { echo "PASS  $1"; PASS=$((PASS + 1)); }
bad() { echo "FAIL  $1"; FAIL=$((FAIL + 1)); }
check() { if [ "$2" = "$3" ]; then ok "$1"; else bad "$1 — got $2, want $3"; fi; }
SP=""; BP=""; WP=""; SWP=""; DKP=""; DP=""; HBP=""
gentle() { [ -n "$1" ] || return 0; kill -TERM "$1" 2>/dev/null; for _ in $(seq 1 50); do kill -0 "$1" 2>/dev/null || return 0; sleep 0.1; done; kill -9 "$1" 2>/dev/null; }
teardown() {
  gentle "$SWP"; gentle "$BP"
  "$B" ctl --timeout-ms 1000 quit >/dev/null 2>&1
  gentle "$SP"; gentle "$DKP"; gentle "$WP"; gentle "$DP"; gentle "$HBP"
}
lp_no_lookup "RESULT pass=$PASS fail=1" || exit 1
# a crash is a failed check here, never a core dump or a crash dialog (0 would still run systemd-coredump)
ulimit -c 1

unset LD_LIBRARY_PATH WAYLAND_DISPLAY DISPLAY HYPRLAND_INSTANCE_SIGNATURE SWAYSOCK I3SOCK LIASCAPE_UI_DIR LIASCAPE_PORT
unset LIASCAPE_PLAYER_SOCKET PULSE_SINK PULSE_SOURCE PIPEWIRE_RUNTIME_DIR PIPEWIRE_REMOTE LIASCAPE_PLAYER_AUTOMUTE XDG_CURRENT_DESKTOP
H=$T/home
mkdir -p "$H/.config/liascape" "$H/.cache" "$H/.local/share" "$H/rt" "$H/st" && chmod 700 "$H/rt" \
  || { echo "ABORT: can't make the private home and runtime folders"; exit 2; }
export HOME=$H XDG_CONFIG_HOME=$H/.config XDG_CACHE_HOME=$H/.cache XDG_DATA_HOME=$H/.local/share XDG_RUNTIME_DIR=$H/rt XDG_STATE_HOME=$H/st
export DBUS_SESSION_BUS_ADDRESS=unix:path=$T/no-bus LIASCAPE_SECRETS=file DOTNET_CLI_TELEMETRY_OPTOUT=1 DOTNET_NOLOGO=1
export PULSE_SERVER=unix:$H/rt/no-pulse LIASCAPE_PLAYER_BIN=$B LIASCAPE_TRANSITIONS_DIR=$ROOT/transitions
# only now: the teardown's `ctl quit` must never reach a player through an inherited runtime dir or socket
trap teardown EXIT
trap 'exit 130' INT TERM HUP
# what the launcher runs: the backend build under test, the switcher beside it
printf '#!/bin/sh\nexec "%s" "%s" "$@"\n' "$DOTNET" "$DLL" > "$T/bin/liascape-backend"; chmod +x "$T/bin/liascape-backend"
export LIASCAPE_BACKEND=$T/bin/liascape-backend LIASCAPE_SWITCHER_BIN=$T/bin/liascape-switcher LIASCAPE_SWITCHER_TRACE=1
CLI=$T/bin/liascape-backend
C=$XDG_CONFIG_HOME/liascape
D=$XDG_DATA_HOME/liascape
LIB=$D/library/imported
CLIPS=$H/.cache/liascape/video_clips

# ---- the library: five videos, each added a day apart; one hidden in the Library
echo "== fixtures"
mkdir -p "$LIB" "$CLIPS"
IDX='{}'; n=0
for k in aurora beach city desert forest; do
  n=$((n + 1)); mkdir -p "$LIB/$k"
  ffmpeg -nostdin -loglevel error -y -f lavfi -i "testsrc2=size=320x180:rate=30" -t 4 -c:v libx264 -preset ultrafast -pix_fmt yuv420p "$LIB/$k/$k.mp4" \
    || { echo "ABORT: ffmpeg can't make the fixtures"; exit 2; }
  case $k in aurora) t="Aurora Night";; beach) t="Beach Sunset";; city) t="City Rain";; desert) t="Desert Wind";; forest) t="Rainforest Mist";; esac
  IDX=$(jq -c --arg k "$k" --arg t "$t" --argjson at $((1700000000 + n * 86400)) '.[$k] = {title: $t, addedAt: $at}' <<< "$IDX")
done
printf '%s' "$IDX" > "$LIB/index.json"
P() { echo "$LIB/$1/$1.mp4"; }
printf '{"paths":["%s","%s"]}' "$(P city)" "$(P aurora)" > "$D/recent.json"
printf '{"library":{"%s":{"title":"Beach Sunset","hiddenAt":"2026-01-01T00:00:00Z"}}}' "$(P beach)" > "$D/hidden.json"
cat > "$C/settings.json" <<EOF
{"NoAudio":true,"GlobalTransitionEnabled":false,"AutoMute":false,"AutoAddWeWallpapersToLibrary":false,"Theme":"Catppuccin Mocha"}
EOF
list() { "$CLI" switcher-list 2>"$T/list.err"; }
# the list's titles, in order
titles() { jq -r '[.list[] as $i | .items[$i].title] | join(", ")'; }

echo "== list"
J=$(list) || bad "list: switcher-list failed: $(tail -2 "$T/list.err")"
check "list: no playlist → the library by recent (played newest first, then the newest added), the hidden card out" \
  "$(jq -r .mode <<<"$J"): $(titles <<<"$J")" "library: City Rain, Aurora Night, Rainforest Mist, Desert Wind"
check "list: …the search covers all of it" "$(jq -r '"\(.library)/\(.items|length)"' <<<"$J")" "4/4"
check "list: …nothing plays: the selection starts on the first" "$(jq -r '"\(.start) \(.current)"' <<<"$J")" "0 null"
check "list: …and the app's look comes along" "$(jq -r '"\(.look.theme.accent) glows=\(.look.glows) motion=\(.look.motion)"' <<<"$J")" "#89b4fa glows=true motion=true"
echo "== list: an unreadable list of hidden wallpapers"
cp "$D/hidden.json" "$T/hidden.keep"; printf '{"library": {' > "$D/hidden.json"
J=$(list)
check "list: hidden.json unreadable → none of the library, and it says so" "$(jq -r '"\(.hiddenUnread) \(.library) \(.list|length) \(.items|length)"' <<<"$J")" "true 0 0 0"
jq -nc '{VideoPaths: $ARGS.positional, Settings: {Order: 0}}' --args "$(P desert)" "$(P aurora)" > "$C/playlist_state.json"
J=$(list)
check "list: …a playlist lists as ever, nothing for typing to search" "$(jq -r '"\(.hiddenUnread) \(.library)"' <<<"$J") $(titles <<<"$J")" "true 0 Desert Wind, Aurora Night"
rm -f "$C/playlist_state.json"; cp "$T/hidden.keep" "$D/hidden.json"
check "list: …readable again: the library without the hidden card" "$(list | jq -r '"\(.hiddenUnread) \(.library)"')" "false 4"
bar() { jq -nc --argjson o "$1" '{VideoPaths: $ARGS.positional, Settings: {Order: $o}}' --args "${@:2}" > "$C/playlist_state.json"; }
bar 1 "$(P desert)" "$(P aurora)" "$(P forest)"
J=$(list)
check "list: a shuffled playlist, no rotation → the one played lately to the left, the rest in the bar's order" \
  "$(jq -r .mode <<<"$J"): $(titles <<<"$J") start=$(jq -r .start <<<"$J")" "shuffle: Aurora Night, Desert Wind, Rainforest Mist start=1"
bar 0 "$(P desert)" "$(P aurora)" "$(P beach)" "$(P forest)"
J=$(list)
check "list: a sequential playlist → its own order (nothing plays)" "$(jq -r .mode <<<"$J"): $(titles <<<"$J")" "sequential: Desert Wind, Aurora Night, Beach Sunset, Rainforest Mist"
# the playlists Ctrl+Tab steps through: the bar first (named by what it was saved as), then each saved one A to Z in its
# own order; the bar's own saved playlist isn't listed again
saved() { mkdir -p "$D/playlists"; jq -nc --arg n "$1" '{Name: $n, VideoPaths: $ARGS.positional, Settings: {Order: 0}}' --args "${@:2}" > "$D/playlists/$1.json"; }
saved Beta "$(P forest)" "$(P desert)"
saved Alpha "$(P city)" "$(P beach)" "$(P aurora)"
saved Mine "$(P desert)"
jq -c '.Name = "Mine"' "$C/playlist_state.json" > "$C/p.tmp" && mv "$C/p.tmp" "$C/playlist_state.json"
J=$(list)
check "list: the saved playlists after the bar, A to Z, each in its own order (the bar's own once)" \
  "$(jq -r '[.playlists[] | "\(.name // "-"): \([.list[] as $i | $J.items[$i].title] | join("+"))"] | join("; ")' --argjson J "$J" <<<"$J")" \
  "Mine: Desert Wind+Aurora Night+Beach Sunset+Rainforest Mist; Alpha: City Rain+Beach Sunset+Aurora Night; Beta: Rainforest Mist+Desert Wind"
check "list: …the card hidden in the Library is in the list, not in what typing searches" \
  "$(jq -r '[.list[] | select(. >= $j.library)] as $x | "\($x|length) \(.items[$x[0]].title)"' --argjson j "$J" <<<"$J")" "1 Beach Sunset"

echo "== previews"
stamp() { python3 -I -c 'import os,sys,hashlib; st=os.stat(sys.argv[1]); t=st.st_mtime_ns//100+621355968000000000; print(hashlib.sha256(f"{t}|{st.st_size}".encode()).hexdigest()[:8])' "$1"; }
item() { python3 -I -c 'import sys,hashlib; print(hashlib.sha256(sys.argv[1].encode()).hexdigest()[:24])' "$1"; }
A=$(P aurora); IA=$(item "$A"); SA=$(stamp "$A")
for w in 320 640; do cp "$A" "$CLIPS/${IA}_${SA}_${w}_2_full.mp4"; done
cp "$A" "$CLIPS/${IA}_00000000_1280_2_full.mp4"   # a clip of an older file at this path: never shown
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=red:size=64x36" -frames:v 1 "$LIB/aurora/aurora.jpg"
ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=blue:size=64x36:rate=5" -t 1 "$LIB/desert/desert.gif"
J=$(list)
pv() { jq -r --arg t "$1" '.items[] | select(.title == $t) | .preview | "\(.clip // "-" | split("/") | last) \(.anim // "-" | split("/") | last) \(.still // "-" | split("/") | last)"' <<<"$J"; }
check "previews: the widest clip of the item's current file, and its still" "$(pv "Aurora Night")" "${IA}_${SA}_640_2_full.mp4 - aurora.jpg"
check "previews: no clip yet → its gif" "$(pv "Desert Wind")" "- desert.gif -"
# the clip store read once a listing: a read a video would cost videos × clips directory entries at every open
nv=$(jq '[.items[] | select(.scene | not)] | length' <<<"$J")
strace -f -qq -e trace=openat -o "$T/list.strace" "$CLI" switcher-list >/dev/null 2>&1
if [ "$nv" -lt 3 ]; then bad "previews: only $nv videos listed: reading the clip store once proves nothing"
else check "previews: the clip store read once for $nv videos" "$(grep -c 'video_clips", .*O_DIRECTORY' "$T/list.strace")" 1; fi
# the other cards' pictures, each its own (for the screenshots)
for f in "city mandelbrot=size=320x180" "forest cellauto=size=320x180:rule=110" "beach smptehdbars=size=320x180"; do
  ffmpeg -nostdin -loglevel error -y -f lavfi -i "${f#* }" -frames:v 1 "$LIB/${f%% *}/${f%% *}.jpg"
done

echo "== pick (a private headless player)"
(cd /tmp && exec "$B" serve --headless --outputs 640x360@60 --clock real --ao null > "$T/player.log" 2>&1) & SP=$!
for _ in $(seq 1 100); do "$B" ctl --timeout-ms 500 hello >/dev/null 2>&1 && break; sleep 0.1; done
shown() { "$B" ctl --timeout-ms 1000 get '{"path":"cur:*.path"}' 2>/dev/null | jq -r '.value // empty'; }
waitshown() { for _ in $(seq 1 100); do [ "$(shown)" = "$1" ] && return 0; sleep 0.1; done; return 1; }
rm -f "$C/playlist_state.json"
"$CLI" switcher-pick "$(P desert)" 2>"$T/pick.err"; rc=$?
check "pick: no backend → it plays here" "$rc $(waitshown "$(P desert)" && echo shown || echo "not shown ($(shown))")" "0 shown"
"$CLI" switcher-pick "$LIB/nope/nope.mp4" 2>"$T/pick-bad.err"; rc=$?
check "pick: a path it can't play → exit 1 with why" "$rc $(grep -c '^liascape switcher-pick: .' "$T/pick-bad.err")" "1 1"
# Enter on a card of a saved playlist (Ctrl+Tab): that playlist into the bar, playing from the card
"$CLI" switcher-pick "$(P city)" Alpha 2>"$T/pick-pl.err"; rc=$?
check "pick: …in a saved playlist → that playlist into the bar, playing from it" \
  "$rc $(jq -r '"\(.Name) \(.VideoPaths | length)"' "$C/playlist_state.json" 2>/dev/null) $(waitshown "$(P city)" && echo shown || echo "not shown ($(shown))")" \
  "0 Alpha 3 shown"
"$CLI" switcher-pick "$(P forest)" Alpha 2>"$T/pick-pl-bad.err"; rc=$?
check "pick: …a card that isn't in that playlist → exit 1 with why" "$rc $(grep -c '^liascape switcher-pick: .' "$T/pick-pl-bad.err")" "1 1"
# what plays again as the checks below expect it: Desert Wind alone, no rotation
"$CLI" stop-playlist >/dev/null 2>&1; rm -f "$C/playlist_state.json"
"$CLI" switcher-pick "$(P desert)" 2>/dev/null; waitshown "$(P desert)" || bad "pick: Desert Wind didn't play again after the saved playlist"
bar 0 "$(P desert)" "$(P aurora)" "$(P beach)" "$(P forest)"
J=$(list)
check "list: a sequential playlist while one of it plays, no rotation → its own order" "$(titles <<<"$J")" "Desert Wind, Aurora Night, Beach Sunset, Rainforest Mist"
check "list: …the selection starts on what plays" "$(jq -r '"\(.start) \(.items[.list[.start]].title) \(.items[.current].title)"' <<<"$J")" "0 Desert Wind Desert Wind"
bar 0 "$(P aurora)" "$(P beach)" "$(P desert)" "$(P forest)"
J=$(list)
check "list: …the ones before it to the left, the ones after it to the right" \
  "$(titles <<<"$J") start=$(jq -r .start <<<"$J")" "Aurora Night, Beach Sunset, Desert Wind, Rainforest Mist start=2"

# A rotation running: the list follows the player's own play order. Every switch here is a user's next (a timer of an
# hour never fires), each one a cut.
settings_rot() { jq -c '.GlobalSwitchWhenVideoEnds = false | .GlobalIntervalSeconds = 3600' "$C/settings.json" > "$C/s.tmp" && mv "$C/s.tmp" "$C/settings.json"; }
settings_rot
# a next, and what it put on screen (empty when nothing new showed within 10 s)
nextshown() {
  local was; was=$(shown)
  "$CLI" next >/dev/null 2>"$T/next.err" || { echo "next failed: $(tail -1 "$T/next.err")"; return; }
  for _ in $(seq 1 100); do local now; now=$(shown); [ -n "$now" ] && [ "$now" != "$was" ] && { echo "$now"; return; }; sleep 0.1; done
}
paths() { jq -r "[$1 as \$i | .items[\$i].path] | join(\" \")"; }
for o in 1 0; do
  name=$([ $o = 1 ] && echo shuffled || echo sequential)
  bar $o "$(P desert)" "$(P aurora)" "$(P city)" "$(P forest)" "$(P beach)"
  "$CLI" play-playlist >/dev/null 2>"$T/play.err" || bad "list: a $name rotation: play-playlist failed: $(tail -1 "$T/play.err")"
  # the rotation's first item on screen (the one before may be of this bar too)
  progpath() { "$B" ctl --timeout-ms 1000 get '{"path":"prog:main.path"}' 2>/dev/null | jq -r '.value // empty'; }
  for _ in $(seq 1 100); do pp=$(progpath); [ -n "$pp" ] && [ "$pp" = "$(shown)" ] && break; sleep 0.1; done
  played="$(shown)"; p=$(nextshown); played="$played $p"; cur=$(nextshown)
  J=$(list)
  check "list: a $name rotation → it opens on what plays" "$(jq -r '.items[.list[.start]].path' <<<"$J")" "$cur"
  check "list: …what played to the left, in the order it played" "$(paths '.list[:.start][]' <<<"$J")" "$played"
  right=$(paths '.list[.start + 1:][]' <<<"$J")
  if [ -z "$right" ]; then bad "list: a $name rotation lists nothing to the right: its next order proves nothing"
  else
    nexts=""; for _ in $right; do nexts="$nexts $(nextshown)"; done
    check "list: …to the right, what the nexts play, in order" "${nexts# }" "$right"
  fi
  "$CLI" stop-playlist >/dev/null 2>&1
done
rm -f "$C/playlist_state.json"

# A saved playlist whose picked card can't play (a Steam download left empty) while a rotation runs: refused with why before
# anything is saved, so the bar and the rotation's history stay as they were (AppOps.PlayNamedPlaylist).
# Guard: this section
echo "== pick: a refused card leaves a running rotation alone"
mkdir -p "$D/library/workshop/940000001"; : > "$D/library/workshop/940000001/v.mp4"
EMPTY=$D/library/workshop/940000001/v.mp4
saved Gamma "$(P city)" "$EMPTY" "$(P aurora)"
progstate() { "$B" ctl --timeout-ms 1000 state 2>/dev/null | jq -c '[.programs[] | select(.id == "prog:main") | .path, .history, .history_index, .order]'; }
bar 0 "$(P desert)" "$(P aurora)" "$(P city)" "$(P forest)" "$(P beach)"
"$CLI" play-playlist >/dev/null 2>"$T/play.err" || bad "pick: a rotation to refuse into: play-playlist failed: $(tail -1 "$T/play.err")"
for _ in $(seq 1 100); do [ -n "$(shown)" ] && [ "$("$B" ctl --timeout-ms 1000 get '{"path":"prog:main.path"}' 2>/dev/null | jq -r '.value // empty')" = "$(shown)" ] && break; sleep 0.1; done
nextshown >/dev/null; nextshown >/dev/null
BAR0=$(jq -cS . "$C/playlist_state.json"); PS0=$(progstate)
"$CLI" switcher-pick "$EMPTY" Gamma 2>"$T/pick-empty.err"; rc=$?
check "pick: …a saved playlist's card that can't play → exit 1 with why" "$rc $(grep -c '^liascape switcher-pick: .' "$T/pick-empty.err")" "1 1"
check "pick: …the playlist bar is as it was" "$(jq -cS . "$C/playlist_state.json")" "$BAR0"
check "pick: …and so is the rotation's history" "$(progstate)" "$PS0"
if [ "$(jq -r '.[1] | length' <<<"$PS0")" -lt 2 ]; then bad "pick: …the rotation has no history to keep: it proves nothing ($PS0)"; fi
"$CLI" stop-playlist >/dev/null 2>&1

# The list's current item and its order come from one read of the player: a rotation step between two reads would mark
# another item playing than the one the list opens on. The seam steps the rotation right after the list's first read.
# Guard: this section
echo "== list: a rotation that steps while the list is made"
bar 0 "$(P desert)" "$(P aurora)" "$(P city)" "$(P forest)" "$(P beach)"
"$CLI" play-playlist >/dev/null 2>"$T/play.err" || bad "list: a rotation to step: play-playlist failed: $(tail -1 "$T/play.err")"
for _ in $(seq 1 100); do [ -n "$(shown)" ] && [ "$("$B" ctl --timeout-ms 1000 get '{"path":"prog:main.path"}' 2>/dev/null | jq -r '.value // empty')" = "$(shown)" ] && break; sleep 0.1; done
nextshown >/dev/null
BEFORE=$(shown)
cat > "$T/step.sh" <<STEP
was=\$("$B" ctl --timeout-ms 1000 get '{"path":"prog:main.path"}' | jq -r '.value // empty')
"$CLI" next >/dev/null 2>&1
for _ in \$(seq 1 100); do
  now=\$("$B" ctl --timeout-ms 1000 get '{"path":"prog:main.path"}' | jq -r '.value // empty')
  [ -n "\$now" ] && [ "\$now" != "\$was" ] && { echo stepped > "$T/stepped"; exit 0; }
  sleep 0.1
done
STEP
rm -f "$T/stepped"
J=$(LIASCAPE_TEST_SWITCHER_AFTER_READ="$T/step.sh" "$CLI" switcher-list 2>"$T/list.err")
if [ ! -s "$T/stepped" ]; then bad "list: the rotation didn't step while the list was made: it proves nothing ($(tail -1 "$T/list.err"))"
else
  check "list: …it marks playing the item it opens on" "$(jq -r '.items[.current].path == .items[.list[.start]].path' <<<"$J")" true
  check "list: …both from one read: what played when the list was read" "$(jq -r '.items[.current].path' <<<"$J")" "$BEFORE"
fi
"$CLI" stop-playlist >/dev/null 2>&1
rm -f "$C/playlist_state.json"

(cd / && exec "$DOTNET" "$DLL" serve > "$T/serve.log" 2>&1) & BP=$!
for _ in $(seq 1 300); do [ -s "$C/serve.port" ] && curl -s -m 1 "http://127.0.0.1:$(cat "$C/serve.port")/health" | grep -q '"ok":true' && break; sleep 0.1; done
PORT=$(cat "$C/serve.port" 2>/dev/null)
check "pick: /switcher/pick refuses a request without the token" \
  "$(curl -s -o /dev/null -w '%{http_code}' -m 5 -X POST -H 'Content-Type: application/json' -d '{"path":"/x"}' "http://127.0.0.1:$PORT/switcher/pick")" 401
# with the token: a body with no path, or a relative one (which would resolve against serve's own folder), is refused
# with why, never a 500 or a play
pickw() { curl -s -w ' %{http_code}' -m 5 -X POST -H 'Content-Type: application/json' \
  -H "X-Liascape-Token: $(cat "$C/serve.token" 2>/dev/null)" -d "$1" "http://127.0.0.1:$PORT/switcher/pick"; }
r=$(pickw '{}'); check "pick: /switcher/pick without a path → 409 with why" "${r##* } $(grep -c '"error":"..' <<<"$r")" "409 1"
rel=$(P aurora); rel=${rel#/}   # serve runs in /: this names a real wallpaper from there, wherever the test's home is
if [ "$(readlink "/proc/$BP/cwd")" != / ] || [ ! -f "/$rel" ]; then bad "pick: $rel names no wallpaper from serve's folder: the relative path proves nothing"
else r=$(pickw "{\"path\":\"$rel\"}"); check "pick: …a relative path → 409 with why" "${r##* } $(grep -c '"error":"..' <<<"$r")" "409 1"; fi
"$CLI" switcher-pick "$(P city)" 2>"$T/pick-fwd.err"; rc=$?
check "pick: a backend serving → through it" "$rc $(waitshown "$(P city)" && echo shown || echo "not shown ($(shown))")" "0 shown"

# Where Enter plays: the "Keybinds act on" rule (Web/ScreenOps.cs ScreenTarget.ForEnter). Two monitors of one model, told
# apart by the serial in their description; each check names what both show after it. First through the backend still
# serving, then with none.
echo "== pick: the screen it opened on"
SJ=$C/screens.json
cp "$D/recent.json" "$T/recent.before"
ctl() { "$B" ctl --timeout-ms 2000 "$@" 2>/dev/null; }
on_out() { ctl get "{\"path\":\"cur:$1.path\"}" | jq -r '.value // empty'; }
seenon() { jq -nc --arg c "$1" --arg s "$2" '{connector: $c, make: "Acme", model: "X1", description: "Acme X1 \($s) (\($c))"}'; }
plug() { ctl headless.add_output "$(seenon "$1" "$2" | jq -c '{name: .connector, width: 320, height: 180, make, model, description}')" >/dev/null; }
unplug() { ctl headless.remove_output "{\"name\":\"$1\"}" >/dev/null; }
sid() { jq -r --arg s "$1" '.Screens[] | select(.Serial == $s) | .Id' "$SJ" 2>/dev/null; }
follows() { jq -r --arg s "$1" '.Screens[] | select(.Serial == $s) | .Follow' "$SJ" 2>/dev/null; }
rule() { jq -c "$1" "$SJ" > "$SJ.tmp" && mv "$SJ.tmp" "$SJ"; }
outs() { local o r=""; for o in $OUTS; do r="$r $(basename "$(on_out "$o")" .mp4)"; done; echo "${r# }"; }
# wait (10 s) until the screens $OUTS show $1, then a moment more (one that follows late would show); what they show
outs_are() { local _; for _ in $(seq 1 100); do [ "$(outs)" = "$1" ] && { sleep 0.4; break; }; sleep 0.1; done; outs; }
enter() { "$CLI" switcher-pick "$@" 2>"$T/enter.err" || echo "exit $? ($(tail -1 "$T/enter.err")): "; }   # nothing when it worked
postw() { curl -s -o /dev/null -m 5 -X POST -H 'Content-Type: application/json' -H "X-Liascape-Token: $(cat "$C/serve.token" 2>/dev/null)" -d "$2" "http://127.0.0.1:$PORT$1"; }
plug VIRTUAL-2 SN42; plug VIRTUAL-3 SN43; unplug VIRTUAL-1
OUTS="VIRTUAL-2 VIRTUAL-3"
for _ in $(seq 1 100); do [ -n "$(sid SN42)" ] && [ -n "$(sid SN43)" ] && break; sleep 0.1; done
[ "$(outs_are "city city")" = "city city" ] && [ -n "$(sid SN43)" ] || bad "screens: two monitors to play on: they show $(outs), ids $(sid SN42) $(sid SN43)"
postw /screens/all '{"keybinds":"focused"}'
check "screens: the focused screen, a backend serving → only the screen it opened on" \
  "$(enter "$(P aurora)" --opened-on "$(seenon VIRTUAL-3 SN43)")$(outs_are "city aurora")" "city aurora"
postw /screens/all '{"keybinds":"all"}'
check "screens: All screens (the default), a backend serving → both, both following All again" \
  "$(enter "$(P forest)" --opened-on "$(seenon VIRTUAL-3 SN43)")$(outs_are "forest forest") $(follows SN43)" "forest forest true"
gentle "$BP"; BP=""
check "screens: All screens, no backend → both" \
  "$(enter "$(P desert)" --opened-on "$(seenon VIRTUAL-3 SN43)")$(outs_are "desert desert")" "desert desert"
rule '.Keybinds = "focused"'
check "screens: the focused screen, no backend: one that follows All gets its own, the other stays" \
  "$(enter "$(P forest)" --opened-on "$(seenon VIRTUAL-3 SN43)")$(outs_are "desert forest") $(follows SN42) $(follows SN43)" "desert forest true false"
check "screens: …one with its own wallpaper gets another" \
  "$(enter "$(P beach)" --opened-on "$(seenon VIRTUAL-3 SN43)")$(outs_are "desert beach")" "desert beach"
S3=$(sid SN43); BAR3=$C/playlist_state.$S3.json
progof() { ctl get "{\"path\":\"prog:$1.path\"}" | jq -r '.value // empty' | xargs -r basename -s .mp4; }
check "screens: …a saved playlist's card → that playlist on it alone, in its own bar, All's bar untouched" \
  "$(enter "$(P city)" Alpha --opened-on "$(seenon VIRTUAL-3 SN43)")$(outs_are "desert city") $(progof "$S3") $(jq -r .Name "$BAR3" 2>/dev/null) $([ -e "$C/playlist_state.json" ] && echo "All's bar written" || echo untouched)" \
  "desert city city Alpha untouched"
check "screens: …a card its own rotation holds → the rotation plays on from it" \
  "$(enter "$(P beach)" --opened-on "$(seenon VIRTUAL-3 SN43)")$(outs_are "desert beach") $(progof "$S3")" "desert beach beach"
# All's rotation on both, then a card of it on one: that one goes on with the playlist from there, the other's rotation stays
bar 0 "$(P desert)" "$(P aurora)" "$(P city)" "$(P forest)" "$(P beach)"
"$CLI" play-playlist >/dev/null 2>"$T/play.err" || bad "screens: a rotation on both: play-playlist failed: $(tail -1 "$T/play.err")"
for _ in $(seq 1 100); do F=$(progof main); [ -n "$F" ] && [ "$(outs)" = "$F $F" ] && break; sleep 0.1; done
[ -n "$F" ] && [ "$(outs)" = "$F $F" ] || bad "screens: a rotation on both: they show $(outs), it plays \"$F\""
G=forest; [ "$F" = forest ] && G=city
check "screens: …a card of All's rotation → its playlist from the card there, All's plays on" \
  "$(enter "$(P $G)" --opened-on "$(seenon VIRTUAL-3 SN43)")$(outs_are "$F $G") $(progof main) $(progof "$S3") $(jq '.VideoPaths | length' "$BAR3" 2>/dev/null)" "$F $G $F $G 5"
"$CLI" stop-playlist >/dev/null 2>&1
# the same monitor on another port by the time of Enter: by its serial, not the connector's name
H=city; [ "$F" = city ] && H=beach
unplug VIRTUAL-3; plug VIRTUAL-4 SN43; OUTS="VIRTUAL-2 VIRTUAL-4"
check "screens: …plugged into another port since → the same monitor" \
  "$(enter "$(P $H)" --opened-on "$(seenon VIRTUAL-3 SN43)")$(outs_are "$F $H") $(sid SN43)" "$F $H $S3"
rule '(.Screens[] | select(.Serial == "SN43") | .Use) = false'
enter "$(P aurora)" --opened-on "$(seenon VIRTUAL-4 SN43)" > "$T/enter.out"; OUTS=VIRTUAL-2
check "screens: …not in use any more → every screen in use" "$(cat "$T/enter.out")$(outs_are aurora) $(follows SN42)" "aurora true"
rule '(.Screens[] | select(.Serial == "SN43") | .Use) = true'
# (a pick that names no screen: every screen, and the player has the monitor in use again before it goes)
OUTS="VIRTUAL-2 VIRTUAL-4"
check "screens: …no screen named → every screen" "$(enter "$(P beach)")$(outs_are "beach beach")" "beach beach"
unplug VIRTUAL-4; OUTS=VIRTUAL-2
check "screens: …unplugged since → every screen" \
  "$(enter "$(P city)" --opened-on "$(seenon VIRTUAL-4 SN43)")$(outs_are city) $(follows SN42)" "city true"
check "screens: …the only screen → as ever, it goes on following All" \
  "$(enter "$(P forest)" --opened-on "$(seenon VIRTUAL-2 SN42)")$(outs_are forest) $(follows SN42)" "forest true"
plug VIRTUAL-4 SN43; OUTS="VIRTUAL-2 VIRTUAL-4"
[ "$(outs_are "forest forest")" = "forest forest" ] || bad "screens: plugged back: they show $(outs)"
rule ".Keybinds = \"picked\" | .Picked = \"$(sid SN42)\""
check "screens: the screen picked in the app → that one, wherever it opened" \
  "$(enter "$(P city)" --opened-on "$(seenon VIRTUAL-4 SN43)")$(outs_are "city forest")" "city forest"

# The list is that of the screen Enter acts on, by the same rule: its own bar, rotation and what plays there, or All's.
# Two screens still (SN42 City Rain of its own, SN43 following All: Rainforest Mist), no backend.
# Guard: this section
echo "== list: the screen Enter acts on"
for_on() { "$CLI" switcher-list --opened-on "$(seenon "$1" "$2")" 2>"$T/list.err"; }
# a listing in one line: the bar's name, its order, its titles in order, the one it opens on, the one marked playing
said() { jq -r '. as $l | "\(.playlists[0].name // "" | if . == "" then "-" else . end) \(.mode): \([.list[] as $i | .items[$i].title] | join(", ")) | \(.items[.list[.start]].title) | \(if .current == null then "none" else .items[.current].title end)"'; }
opens() { said | cut -d'|' -f2-; }
rule '.Keybinds = "focused"'
check "list: a screen's own single wallpaper → it opens on that" "$(for_on VIRTUAL-2 SN42 | opens)" " City Rain | City Rain"
check "list: …the other one follows All → on All's" "$(for_on VIRTUAL-4 SN43 | opens)" " Rainforest Mist | Rainforest Mist"
rule '.Keybinds = "all"'
check "list: keybinds act on all screens → All's, wherever it opened" "$(for_on VIRTUAL-2 SN42 | opens)" " Rainforest Mist | Rainforest Mist"
rule '.Keybinds = "focused"'
enter "$(P beach)" --opened-on "$(seenon VIRTUAL-2 SN42)"
[ "$(outs_are "beach forest")" = "beach forest" ] || bad "list: a hidden card on one screen: they show $(outs)"
J=$(for_on VIRTUAL-2 SN42)
check "list: …a card hidden in the Library playing there → it opens on that, the ones played before it to its left" \
  "$(opens <<<"$J") | $(jq -r '.items[.list[.start - 1]].title' <<<"$J")" " Beach Sunset | Beach Sunset | City Rain"
check "list: …typing still doesn't find it" "$(jq -r '[.items[:.library][] | select(.title == "Beach Sunset")] | length' <<<"$J")" 0
# All's rotation on both, then a saved playlist on SN43 alone
bar 0 "$(P desert)" "$(P forest)"
"$CLI" play-playlist >/dev/null 2>"$T/play.err" || bad "list: a rotation on both: play-playlist failed: $(tail -1 "$T/play.err")"
for _ in $(seq 1 100); do F=$(progof main); [ -n "$F" ] && [ "$(outs)" = "$F $F" ] && break; sleep 0.1; done
rule '.Keybinds = "focused"'
enter "$(P beach)" Alpha --opened-on "$(seenon VIRTUAL-4 SN43)"
[ "$(outs_are "$F beach")" = "$F beach" ] && [ "$(progof "$S3")" = beach ] || bad "list: a playlist of its own on one screen: they show $(outs), its rotation $(progof "$S3")"
case $F in desert) FT="Desert Wind";; *) FT="Rainforest Mist";; esac
OWN="Alpha sequential: City Rain, Beach Sunset, Aurora Night | Beach Sunset | Beach Sunset"
ALLS="- sequential: $(list | titles) | $FT | $FT"
case $ALLS in *"Desert Wind"*"Rainforest Mist"*|*"Rainforest Mist"*"Desert Wind"*) ;; *) bad "list: All's bar isn't listed: \"$ALLS\": the checks after it prove less";; esac
J=$(for_on VIRTUAL-4 SN43)
check "list: a screen's own playlist → its bar around what plays there" "$(said <<<"$J")" "$OWN"
check "list: …its own saved one once, the others after it" "$(jq -r '[.playlists[].name] | join(",")' <<<"$J")" "Alpha,Beta,Gamma,Mine"
check "list: …the search still covers the library" "$(jq -r .library <<<"$J")" "$(list | jq -r .library)"
check "list: …named on stdin, as the switcher does" "$(seenon VIRTUAL-4 SN43 | "$CLI" switcher-list --opened-on - 2>"$T/list.err" | said)" "$OWN"
check "list: …a screen that follows All → All's bar and rotation" "$(for_on VIRTUAL-2 SN42 | said)" "$ALLS"
check "list: …an output Liascape doesn't know → All's" \
  "$("$CLI" switcher-list --opened-on '{"connector":"VIRTUAL-4","make":"Other","model":"Z9","description":""}' 2>"$T/list.err" | said)" "$ALLS"
check "list: …no screen named → All's" "$(list | said)" "$ALLS"
rule ".Keybinds = \"picked\" | .Picked = \"$S3\""
check "list: the screen picked in the app → its own, wherever it opened" "$(for_on VIRTUAL-2 SN42 | said)" "$OWN"
rule '.Keybinds = "all"'
# a stdin that never names a screen: only waited for when the screen decides
mkfifo "$T/mute.in"; exec 9<>"$T/mute.in"
t=$(date +%s%3N); S=$("$CLI" switcher-list --opened-on - < "$T/mute.in" 2>"$T/list.err" | said); t=$(( $(date +%s%3N) - t ))
check "list: keybinds act on all screens → All's, never waiting for the screen" "$S $([ $t -lt 2000 ] && echo at once || echo "after $t ms")" "$ALLS at once"
rule '.Keybinds = "focused"'
check "list: …the focused screen, a compositor that never names it → All's" "$("$CLI" switcher-list --opened-on - < "$T/mute.in" 2>"$T/list.err" | said)" "$ALLS"
exec 9>&-
rule '(.Screens[] | select(.Serial == "SN43") | .Use) = false'
check "list: …a screen not in use → All's" "$(for_on VIRTUAL-4 SN43 | said)" "$ALLS"
rule '(.Screens[] | select(.Serial == "SN43") | .Use) = true'
# no player to ask: the bars as they are, nothing playing, and none started for a list
check "list: no player → the screen's own bar all the same" \
  "$(LIASCAPE_PLAYER_SOCKET=$T/none.sock for_on VIRTUAL-4 SN43 | said) $([ -e "$T/none.sock" ] && echo started)" \
  "Alpha sequential: City Rain, Beach Sunset, Aurora Night | City Rain | none "
check "list: …All's for the one that follows All" "$(LIASCAPE_PLAYER_SOCKET=$T/none.sock for_on VIRTUAL-2 SN42 | said)" \
  "- sequential: Desert Wind, Rainforest Mist | Desert Wind | none"
# its rotation stepping, and its bar changing, right after the list's read of the player
cat > "$T/step-own.sh" <<STEP
"$B" ctl --timeout-ms 2000 program.next '{"id":"prog:$S3"}' >/dev/null 2>&1
for _ in \$(seq 1 100); do
  [ "\$("$B" ctl --timeout-ms 1000 get '{"path":"prog:$S3.path"}' | jq -r '.value // empty')" = "$(P aurora)" ] && { echo stepped > "$T/stepped"; exit 0; }
  sleep 0.1
done
STEP
rm -f "$T/stepped"
J=$(LIASCAPE_TEST_SWITCHER_AFTER_READ="$T/step-own.sh" for_on VIRTUAL-4 SN43)
if [ ! -s "$T/stepped" ]; then bad "list: the screen's rotation didn't step while the list was made: it proves nothing"
else check "list: …its rotation stepping while the list is made → what played when it was read" "$(said <<<"$J")" "$OWN"; fi
printf 'jq -c ".VideoPaths = [\\"%s\\"] | .Name = null" "%s" > "%s/b.tmp" && mv "%s/b.tmp" "%s"' "$(P city)" "$BAR3" "$T" "$T" "$BAR3" > "$T/bar-own.sh"
cp "$BAR3" "$T/bar3.before"
J=$(LIASCAPE_TEST_SWITCHER_AFTER_READ="$T/bar-own.sh" for_on VIRTUAL-4 SN43)
check "list: …its bar changing meanwhile → the new bar, whole" "$(said <<<"$J")" "- sequential: City Rain | City Rain | Aurora Night"
cp "$T/bar3.before" "$BAR3"
unplug VIRTUAL-2; OUTS=VIRTUAL-4
check "list: …the only screen, with its own playlist → that" "$(for_on VIRTUAL-4 SN43 | said | cut -d'|' -f2-)" " Aurora Night | Aurora Night"
plug VIRTUAL-2 SN42; unplug VIRTUAL-4
check "list: …unplugged since → All's" "$(for_on VIRTUAL-4 SN43 | said | cut -d: -f1)" "- sequential"
plug VIRTUAL-4 SN43; OUTS="VIRTUAL-2 VIRTUAL-4"
"$CLI" stop >/dev/null 2>&1
for _ in $(seq 1 50); do [ -z "$(on_out VIRTUAL-4)" ] && break; sleep 0.1; done
check "list: …stopped → its bar from the top, nothing playing" "$(for_on VIRTUAL-4 SN43 | said)" \
  "Alpha sequential: City Rain, Beach Sunset, Aurora Night | City Rain | none"

# one monitor again, Beach Sunset's neighbours as the checks below expect them
rule '.Keybinds = "all"'
ctl headless.add_output '{"name":"VIRTUAL-1","width":640,"height":360}' >/dev/null
unplug VIRTUAL-2; unplug VIRTUAL-4
rm -f "$C"/playlist_state*.json
"$CLI" switcher-pick "$(P city)" 2>/dev/null; waitshown "$(P city)" || bad "screens: City Rain isn't back on the one monitor: $(shown)"
rm -f "$SJ"; cp "$T/recent.before" "$D/recent.json"
# the clips again: serve's own sweep may have redone them for its preview quality
for w in 320 640; do cp "$A" "$CLIPS/${IA}_${SA}_${w}_2_full.mp4"; done

echo "== drive (a private headless Sway)"
# the card next to the one it opens on (what plays): the right-hand one, else the left-hand one when what plays is the
# list's last; its title ($T1) and path ($P1), the key that reaches it ($KF), the one back ($KB), its side ($D, ±1)
nb() {
  J=$(list); local n; n=$(jq '.list | length' <<<"$J" 2>/dev/null || echo 0)
  if [ "$(jq '.start + 1' <<<"$J")" -lt "$n" ]; then D=1; KF=Right; KB=Left; else D=-1; KF=Left; KB=Right; fi
  T0=$(jq -r '.items[.list[.start]].title' <<<"$J" 2>/dev/null); T1=""; P1=""
  [ "$n" -ge 2 ] || return 0
  T1=$(jq -r --argjson d $D '.items[.list[.start + $d]].title' <<<"$J"); P1=$(jq -r --argjson d $D '.items[.list[.start + $d]].path' <<<"$J")
}
nb
if [ ! -x "$LIASCAPE_SWITCHER_BIN" ]; then
  bad "drive: no liascape-switcher built"
elif [ -z "$T1" ] || [ "$T1" = null ] || [ "$T0" = "$T1" ]; then
  bad "drive: the list has no two cards to move between (\"$T0\", \"$T1\"): driving it would prove nothing"
else
  W=1280; HH=720
  # a desktop with hard edges, so a blur shows
  ffmpeg -nostdin -loglevel error -y -f lavfi -i "testsrc2=size=${W}x${HH}" -frames:v 1 "$T/desk.png"
  cat > "$T/sway.cfg" <<EOF
output * mode --custom ${W}x${HH}@60Hz position 0 0
output * bg $T/desk.png fill
default_border none
seat seat1 fallback false
xwayland disable
EOF
  (export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1; exec sway --unsupported-gpu -c "$T/sway.cfg" > "$T/sway.log" 2>&1) & WP=$!
  for _ in $(seq 1 100); do ls "$XDG_RUNTIME_DIR"/wayland-[0-9] >/dev/null 2>&1 && break; sleep 0.05; done
  export WAYLAND_DISPLAY=$(basename "$(ls "$XDG_RUNTIME_DIR"/wayland-[0-9] 2>/dev/null | head -1)")
  [ -n "$WAYLAND_DISPLAY" ] || bad "drive: sway didn't start: $(tail -3 "$T/sway.log")"
  # A keyboard and a pointer that stay: the headless Sway has none, and one that comes and goes with each key (wtype's,
  # wlrctl's) is gone again before the switcher binds it.
  (exec wtype -s 3600000) & KP=$!
  mkfifo "$T/ptr.in" "$T/ptr.out"
  python3 -I "$ROOT/scripts/test-fixtures/wl-pointer.py" $W $HH < "$T/ptr.in" > "$T/ptr.out" 2>"$T/ptr.log" & PP=$!
  exec 7>"$T/ptr.in" 8<"$T/ptr.out"
  read -r -t 5 ready <&8 || ready=""
  [ "$ready" = ready ] || bad "drive: no virtual pointer: $(cat "$T/ptr.log")"
  ptr() { echo "$*" >&7; local reply; read -r -t 5 reply <&8; [ "$reply" = ok ]; }
  ms() { date +%s%3N; }
  # start the switcher (its trace to $T/sw.N.jsonl, its exit code to …jsonl.rc); $SWT = the ms just before
  NOPEN=0
  open() {
    NOPEN=$((NOPEN + 1)); SWL=$T/sw.$NOPEN.jsonl; SWT=$(ms)
    (bash "$ROOT/scripts/liascape" switcher 2>"$SWL"; echo $? > "$SWL.rc") & SWP=$!
  }
  # its trace's events matching the jq filter $1, one a line
  evs() { grep -h '^{' "$SWL" 2>/dev/null | jq -c "select($1)" 2>/dev/null; }
  nev() { evs "$1" | grep -c .; }
  # wait (at most $3 s) until more than $1 events match $2; print the newest
  next_ev() { local i; for i in $(seq 1 $(( ${3:-5} * 20 ))); do
      [ "$(nev "$2")" -gt "$1" ] && { evs "$2" | tail -1; return 0; }; sleep 0.05; done; return 1; }
  ev() { next_ev 0 "$1" "${2:-5}"; }
  # run "$2…" and print the event matching $1 it brought
  after() { local f=$1 n; shift; n=$(nev "$f"); "$@" >/dev/null; next_ev "$n" "$f" 3; }
  # wait (at most $1 s, default 3) for it to end: "exit <code>" or "still open"
  gone() { for _ in $(seq 1 $(( ${1:-3} * 20 ))); do [ -s "$SWL.rc" ] && { echo "exit $(cat "$SWL.rc")"; return; }; sleep 0.05; done; echo "still open"; }
  key() { wtype -k "$1"; }
  # of a trace's frames and queries: the first frame after the query "z" names how many cards were waiting for a core,
  # then how many frames came 1-1.8 s after that query
  QUIET_JQ='(map(.ev == "query" and .q == "z") | index(true)) as $i
    | if $i == null then "0 0" else .[$i].ms as $q
      | "\([.[$i + 1:][] | select(.ev == "frame")][0].waiting // 0) \([.[] | select(.ev == "frame" and .ms > $q + 1000 and .ms <= $q + 1800)] | length)" end'
  settings() { jq -c "$1" "$C/settings.json" > "$C/settings.json.tmp" && mv "$C/settings.json.tmp" "$C/settings.json"; }
  shot() { grim -t ppm "$T/$1.ppm" 2>/dev/null; grim "$T/$1.png" 2>/dev/null; [ -n "${LIASCAPE_SWITCHER_SHOTS:-}" ] && mkdir -p "$LIASCAPE_SWITCHER_SHOTS" && cp "$T/$1.png" "$LIASCAPE_SWITCHER_SHOTS/"; }
  # Measures of a screenshot (a PPM): `ppm px <shot> X Y` → R G B; `ppm row <shot> Y X0 X1` → the row's mean (all
  # channels) and how sharp it is (its steepest step between neighbours over its range: about 1 at a hard edge, near 0
  # blurred); `ppm diff <a> <b> Y X0 X1` → the largest difference between two shots' rows;
  # `ppm size <shot>` → its width and height;
  # `ppm near <shot> #rrggbb X0 X1 Y0 Y1` → how much of that box is about that colour, in percent.
  ppm() { python3 -I - "$@" <<'PY'
import sys
def load(name):
    d = open(name, 'rb').read()
    parts, i = [], 0
    while len(parts) < 4:
        while d[i:i+1].isspace(): i += 1
        j = i
        while not d[j:j+1].isspace(): j += 1
        parts.append(d[i:j]); i = j
    return d[i+1:], int(parts[1])
def row(name, y, x0, x1):
    d, w = load(name)
    return [tuple(d[(y*w+x)*3:(y*w+x)*3+3]) for x in range(x0, x1)]
op, a = sys.argv[1], sys.argv[2:]
if op == 'px':
    print('%d %d %d' % row(a[0], int(a[2]), int(a[1]), int(a[1]) + 1)[0])
elif op == 'row':
    r = row(a[0], *map(int, a[1:4]))
    steps = max(sum(abs(p[c] - q[c]) for c in range(3)) for p, q in zip(r, r[1:]))
    rng = sum(max(p[c] for p in r) - min(p[c] for p in r) for c in range(3))
    print('%d %.2f' % (sum(sum(p) for p in r) / len(r) / 3, steps / (rng + 1)))
elif op == 'diff':
    ra, rb = row(a[0], *map(int, a[2:5])), row(a[1], *map(int, a[2:5]))
    print(max(abs(p[c] - q[c]) for p, q in zip(ra, rb) for c in range(3)))
elif op == 'size':
    d, w = load(a[0])
    print(w, len(d) // 3 // w)
elif op == 'near':
    want = [int(a[1][i:i+2], 16) for i in (1, 3, 5)]
    x0, x1, y0, y1 = map(int, a[2:6])
    cells = [p for y in range(y0, y1) for p in row(a[0], y, x0, x1)]
    print(100 * sum(sum((p[c] - want[c]) ** 2 for c in range(3)) < 5000 for p in cells) // len(cells))
PY
  }
  px() { ppm px "$T/$1.ppm" "$2" "$3"; }
  # the layout (layout.rs): the centre card 16:9, at most 28 % of the width and 40 % of the height, its middle at 42 %
  CW=$(python3 -I -c "print(round(min($W*0.28, $HH*0.40*16/9)))"); MID=$(python3 -I -c "print(round($HH*0.42))")
  TOP=$(python3 -I -c "print(int($MID - round($CW*9/16)/2))")
  # `near <shot> #rrggbb`: the pixel on the centre card's top edge nearest that colour, and how near (d², 0 = it)
  near() {
    local best=999999 at="" y r g b d
    for y in $(seq $((TOP - 3)) $((TOP + 3))); do
      read -r r g b <<<"$(px "$1" $((W / 2)) "$y")"
      d=$(( (r - 16#${2:1:2}) ** 2 + (g - 16#${2:3:2}) ** 2 + (b - 16#${2:5:2}) ** 2 ))
      [ "$d" -lt "$best" ] && { best=$d; at="$r,$g,$b"; }
    done
    echo "$best $at"
  }
  # a row of the desktop no card, title or search box covers, across the red bar's edge into the green one
  RY=620; RX0=100; RX1=330
  for _ in $(seq 1 60); do shot before; [ "$(px before 8 700)" != "0 0 0" ] && break; sleep 0.1; done
  read -r mean0 sharp0 <<<"$(ppm row "$T/before.ppm" $RY $RX0 $RX1)"

  # a first open warms the caches (the CLI's and the GPU's); then three measured ones
  open; ev '.ev == "shown"' 10 >/dev/null || bad "drive: the first open never showed: $(tail -3 "$SWL")"
  key Escape; [ "$(gone)" = "exit 0" ] || bad "drive: the first open didn't close on Esc"
  times=()
  for _ in 1 2 3; do
    open; l=$(ev '.ev == "shown"' 10)
    times+=($(( $(jq -r '.wall_ms // 0' <<<"$l" 2>/dev/null || echo 0) - SWT )))
    key Escape; gone >/dev/null
  done
  med=$(printf '%s\n' "${times[@]}" | sort -n | sed -n 2p)
  echo "      open times (ms, keybind → first frame): ${times[*]}"
  if [ -n "$med" ] && [ "$med" -gt 0 ] && [ "$med" -lt 300 ]; then ok "drive: it opens in ${med} ms (median of 3; under 300)"
  else bad "drive: open time ${med:-?} ms (median of ${times[*]}), want under 300"; fi
  check "drive: …with the desktop copied for the blur" "$(jq -r .capture <<<"$l")" done

  # hidden.json unreadable: typing finds nothing, and it says why (the words: model.rs's test; the look: this shot)
  cp "$XDG_DATA_HOME/liascape/hidden.json" "$T/hidden.keep"; printf '{"library": {' > "$XDG_DATA_HOME/liascape/hidden.json"
  open; ev '.ev == "shown"' 10 >/dev/null; ev '.ev == "selected"' 5 >/dev/null
  wtype rain
  check "drive: an unreadable list of hidden wallpapers → the library isn't searched" "$(ev '.ev == "query" and .q == "rain"' 3 | jq -r '.titles | length')" 0
  sleep 0.5; shot hidden-unread
  key Escape; [ "$(gone 1)" = "exit 0" ] || { key Escape; gone >/dev/null; }
  cp "$T/hidden.keep" "$XDG_DATA_HOME/liascape/hidden.json"

  open; ev '.ev == "shown"' 10 >/dev/null
  check "drive: it opens on what plays (the list's start)" "$(ev '.ev == "selected"' 2 | jq -r .title)" "$T0"
  check "drive: $KF → the one beside it" "$(after '.ev == "selected"' key $KF | jq -r .title)" "$T1"
  sleep 0.05; shot moving
  check "drive: $KB → back" "$(after '.ev == "selected"' key $KB | jq -r .title)" "$T0"
  sleep 0.7; shot open
  read -r mean sharp <<<"$(ppm row "$T/open.ppm" $RY $RX0 $RX1)"
  if [ "$mean" -lt $((mean0 * 6 / 10)) ]; then ok "drive: the desktop behind is dimmed (its mean $mean0 → $mean)"; else bad "drive: not dimmed: its mean $mean0 → $mean"; fi
  if python3 -I -c "import sys; sys.exit(not ($sharp < 0.2 and $sharp0 > 0.5))"; then ok "drive: …and blurred (its steepest step $sharp0 → $sharp of its range)"
  else bad "drive: not blurred: its steepest step $sharp0 → $sharp of its range"; fi
  read -r d rgb <<<"$(near open "#89b4fa")"
  if [ "$d" -lt 900 ]; then ok "drive: the centre card's edge is the theme's accent ($rgb)"; else bad "drive: the centre card's edge is $rgb, not the accent #89b4fa"; fi
  wtype rain
  check "drive: typing searches the whole library, best first" "$(ev '.ev == "query" and .q == "rain"' 3 | jq -r '.titles | join(", ")')" "Rainforest Mist, City Rain"
  sleep 0.5; shot search
  wtype -k BackSpace -k BackSpace -k BackSpace -k BackSpace
  ev '.ev == "query" and .q == ""' 3 >/dev/null
  check "drive: Backspace to empty → the list again, where it was" "$(evs '.ev == "selected"' | tail -1 | jq -r .title)" "$T0"
  wtype beach
  check "drive: a card hidden in the Library is never found" "$(ev '.ev == "query" and .q == "beach"' 3 | jq -r '.titles | length')" 0
  sleep 0.4; shot nomatch
  before=$(shown)
  key Escape
  check "drive: Esc closes" "$(gone)" "exit 0"
  check "drive: …without playing anything" "$(nev '.ev == "pick"') $(shown)" "0 $before"
  sleep 0.1; shot closed
  check "drive: …and leaves nothing on screen" \
    "$(ppm diff "$T/before.ppm" "$T/closed.ppm" $RY $RX0 $RX1) $(ppm diff "$T/before.ppm" "$T/closed.ppm" "$MID" 0 $W)" "0 0"

  open; ev '.ev == "shown"' 10 >/dev/null; after '.ev == "selected"' key $KF >/dev/null; key Return
  check "drive: Enter plays the picked one" "$(ev '.ev == "pick"' 3 | jq -r .path) $(gone 15)" "$P1 exit 0"
  check "drive: …the player shows it" "$(waitshown "$P1" && echo yes || echo "no ($(shown))")" yes

  nb
  open; ev '.ev == "shown"' 10 >/dev/null; sleep 0.6
  # the neighbour where the centre card doesn't cover it, then the centre card
  ptr move $((W / 2 + D * CW * 9 / 10)) "$MID"
  check "drive: a click on a side card brings it to the centre" "$(after '.ev == "selected"' ptr click | jq -r .title)" "$T1"
  sleep 0.6
  ptr move $((W / 2)) "$MID"; ptr click
  check "drive: a click on the centre card plays it" "$(ev '.ev == "pick"' 3 | jq -r .path) $(gone 15)" "$P1 exit 0"
  check "drive: …the player shows it" "$(waitshown "$P1" && echo yes || echo "no ($(shown))")" yes

  # Keys pressed before it opens (the list still being made; here held back a second and a half): kept, and done as it
  # opens, so the card played is the one beside what plays (model.rs `Early`).
  nb
  printf 'sleep 1.5\n' > "$T/slow-list.sh"
  export LIASCAPE_TEST_SWITCHER_AFTER_READ=$T/slow-list.sh
  open; ev '.ev == "frame"' 5 >/dev/null; sleep 0.3   # its first, transparent frame: it has the keyboard
  key $KF; key Return
  early=$(nev '.ev == "shown"')
  unset LIASCAPE_TEST_SWITCHER_AFTER_READ
  played="$(ev '.ev == "pick"' 5 | jq -r .path) $(gone 15)"
  if [ "$early" != 0 ]; then bad "drive: keys pressed before it opens: it had opened already: it proves nothing"
  else check "drive: keys pressed before it opens are done as it opens: $KF, Enter → the one beside what plays" "$played" "$P1 exit 0"; fi
  [ -s "$SWL.rc" ] || { key Escape; gone >/dev/null; }
  waitshown "$P1"

  nb
  open; ev '.ev == "shown"' 10 >/dev/null; sleep 0.5
  # a mouse on another seat comes and goes (its pointer made and gone at once): this seat's pointer must stay bound
  python3 -I "$ROOT/scripts/test-fixtures/wl-pointer.py" $W $HH seat1 </dev/null >"$T/ptr2.out" 2>"$T/ptr2.log"
  [ "$(cat "$T/ptr2.out")" = ready ] || bad "drive: no mouse on a second seat ($(cat "$T/ptr2.log")): the wheel after it proves less"
  sleep 0.3
  ptr move $((W / 2)) $((MID + 1))
  check "drive: the wheel moves along (a mouse on another seat came and went)" \
    "$(after '.ev == "selected"' ptr wheel $D | jq -r .title)" "$T1"
  key Escape; gone >/dev/null

  open; ev '.ev == "shown"' 10 >/dev/null; FIRST=$SWP; SWL1=$SWL
  bash "$ROOT/scripts/liascape" switcher 2>"$T/sw.again.log"; rc=$?
  SWP=$FIRST; SWL=$SWL1
  check "drive: \`liascape switcher\` again closes the open one" "$rc $(gone)" "0 exit 0"

  # the look, live: settings.json written as the app writes it (atomically) while the switcher is open
  open; ev '.ev == "shown"' 10 >/dev/null; sleep 0.6
  check "drive: Glows off while open → at once" "$(after '.ev == "look"' settings '.Glows = false' | jq -r .glows)" false
  sleep 0.4; shot noglow
  read -r _ _ b1 <<<"$(px open $((W / 2)) $((TOP - 8)))"; read -r _ _ b0 <<<"$(px noglow $((W / 2)) $((TOP - 8)))"
  if [ $((b1 - b0)) -gt 15 ]; then ok "drive: …the centre card's glow goes (the blue above its edge $b1 → $b0)"
  else bad "drive: the glow above the centre card: blue $b1 with glows, $b0 without"; fi
  check "drive: \"Live wallpaper behind all tabs\" while open → at once" \
    "$(after '.ev == "look"' settings '.LiveWallpaperBehindAllTabs = true' | jq -r .translucent)" true
  sleep 0.4; shot translucent
  read -r m0 _ <<<"$(ppm row "$T/noglow.ppm" $RY $RX0 $RX1)"; read -r m1 _ <<<"$(ppm row "$T/translucent.ppm" $RY $RX0 $RX1)"
  if [ "$m1" -gt $((m0 + 8)) ]; then ok "drive: …the desktop shows through more (its mean $m0 → $m1)"; else bad "drive: translucent: its mean $m0 → $m1"; fi
  check "drive: another theme and motion off while open → at once" \
    "$(after '.ev == "look"' settings '.Theme = "Catppuccin Latte" | .Morphs = false | .LiveWallpaperBehindAllTabs = false' | jq -r '"\(.accent) motion=\(.motion)"')" \
    "$(list | jq -r .look.theme.accent) motion=false"
  sleep 0.4; shot latte
  accent=$(list | jq -r .look.theme.accent)
  read -r d rgb <<<"$(near latte "$accent")"
  if [ "$d" -lt 900 ]; then ok "drive: …the centre card's edge in its accent ($rgb)"; else bad "drive: the centre card's edge is $rgb after the theme change, not $accent"; fi
  check "drive: motion off: $KF still moves" "$(after '.ev == "selected"' key $KF | jq -r .title)" "$T1"
  sleep 0.05; shot fade
  key Escape; gone >/dev/null

  # a listing that fails: the switcher says why, in the default look (nothing named one), and Esc closes it
  printf '#!/bin/sh\necho "the library disk is gone" >&2\nexit 1\n' > "$T/bin/broken-backend"; chmod +x "$T/bin/broken-backend"
  LIASCAPE_BACKEND=$T/bin/broken-backend open
  ev '.ev == "shown"' 10 >/dev/null; sleep 0.6; shot listfail
  red=$(ppm near "$T/listfail.ppm" "#f38ba8" $((W / 2 - 100)) $((W / 2 + 100)) $((MID + 2)) $((MID + 22)))
  if [ "${red:-0}" -ge 3 ]; then ok "drive: a listing that fails → the reason on screen ($red % of its line's box in the theme's red)"
  else bad "drive: a listing that fails: no reason on screen ($red % red where it goes)"; fi
  key Escape; check "drive: …Esc closes it" "$(gone)" "exit 0"

  # an input method (zwp_text_input_v3): the fixture is the IME (zwp_input_method_v2) the headless Sway relays to
  jq -c '.forest.title = "日本の森"' "$LIB/index.json" > "$LIB/index.json.tmp" && mv "$LIB/index.json.tmp" "$LIB/index.json"
  mkfifo "$T/im.in" "$T/im.out"
  python3 -I "$ROOT/scripts/test-fixtures/wl-input-method.py" < "$T/im.in" > "$T/im.out" 2>"$T/im.log" & IMP=$!
  exec 5>"$T/im.in" 6<"$T/im.out"
  read -r -t 5 ready <&6 || ready=""
  [ "$ready" = ready ] || bad "drive: no input method: $(cat "$T/im.log")"
  imc() { echo "$*" >&5; local reply; read -r -t 8 reply <&6; echo "$reply"; }
  open; ev '.ev == "shown"' 10 >/dev/null; sleep 0.5
  check "drive: an input method is turned on for the search box" "$(imc wait-active)" ok
  shot im-none
  check "drive: a preedit is traced with the IME's cursor" \
    "$(after '.ev == "preedit"' imc preedit 3 3 にほん | jq -c '[.text, .cursor]')" '["にほん",[3,3]]'
  check "drive: …and is not in the search yet" "$(nev '.ev == "query"')" 0
  sleep 0.4; shot im-preedit
  # the underline under what is composed: the search box's row at 72 % of its height, from the text's left edge
  SY=$(python3 -I -c "print(int($MID + round($CW * 9 / 16) / 2 + 18 + 66 + 0.5))")
  UY=$(python3 -I -c "print(int($SY + 44 * 0.72 + 0.5))")
  ud=0
  for y in $((UY - 1)) "$UY" $((UY + 1)); do
    d=$(ppm diff "$T/im-none.ppm" "$T/im-preedit.ppm" "$y" 466 470); [ "$d" -gt "$ud" ] && ud=$d
  done
  if [ "$ud" -gt 60 ]; then ok "drive: …and drawn at the caret, underlined (the underline's rows differ by $ud)"
  else bad "drive: the preedit isn't drawn under the search box's text (largest difference $ud, want over 60)"; fi
  # the clause the IME converts (the second of three characters): inverted, the box in its cell filled with the words'
  # colour and the character cut out of it; the ones beside it as they were. A full-width character is 15 px wide, the
  # first starts at 464. ("Catppuccin Latte" by now)
  ink=$(list | jq -r .look.theme.textColor)
  cell() { ppm near "$T/$1.ppm" "$ink" $((464 + 15 * $2 + 2)) $((464 + 15 * $2 + 13)) $((SY + 15)) $((SY + 29)); }
  check "drive: a clause the IME highlights is traced" \
    "$(after '.ev == "preedit"' imc preedit 3 6 にほん | jq -c '[.text, .cursor]')" '["にほん",[3,6]]'
  sleep 0.4; shot im-marked
  c0=$(cell im-preedit 1); c1=$(cell im-marked 1)
  if [ "$c1" -gt 50 ] && [ "$c1" -gt $((c0 + 15)) ]; then ok "drive: …and drawn inverted (the words' colour covers $c0 % → $c1 % of its cell)"
  else bad "drive: the highlighted clause isn't inverted (the words' colour covers $c0 % → $c1 % of its cell)"; fi
  check "drive: …the characters beside it are not" "$(cell im-marked 0) $(cell im-marked 2)" "$(cell im-preedit 0) $(cell im-preedit 2)"
  check "drive: a cursor inside a character (the IME's mistake) → no highlight, still open" \
    "$(after '.ev == "preedit"' imc preedit 1 5 にほん | jq -c '[.text, .cursor]') $([ -e "$SWL.rc" ] && echo closed || echo open)" '["にほん",null] open'
  check "drive: the IME's commit goes into the search and finds the title" \
    "$(after '.ev == "query" and .q == "日本"' imc commit 日本 | jq -r '.titles | join(", ")')" "日本の森"
  sleep 0.2
  check "drive: …the composition ends with it" "$(evs '.ev == "preedit"' | tail -1 | jq -r .text)" ""
  check "drive: …and the IME is told the search text" "$(imc wait-text 日本)" ok
  check "drive: delete_surrounding_text cuts the search text (one character: three bytes)" \
    "$(after '.ev == "query" and .q == "日"' imc delete 3 0 | jq -r '.titles | join(", ")')" "日本の森"
  check "drive: keys the IME doesn't take still type (xkbcommon alongside it)" \
    "$(after '.ev == "query" and .q == "日x"' wtype x | jq -r .q)" "日x"
  check "drive: …and the IME is told that text too" "$(imc wait-text 日x)" ok
  imc delete 100 0 >/dev/null
  check "drive: more than there is empties the search → the list again" "$(ev '.ev == "query" and .q == ""' 3 | jq -r '.titles | length')" 4
  # the same in the grid (the same list, its box atop the cards): the preedit and the commit are drawn in that box
  after '.ev == "view"' key Down >/dev/null; ev '.ev == "grid_shown"' 3 >/dev/null; sleep 0.6; shot im-grid-none
  check "drive: the grid is up for the input method" "$(evs '.ev == "view"' | tail -1 | jq -r .view)" grid
  # the most two shots differ on the rows of the grid's search box (layout.rs `grid_search`), where its text starts
  gbox() { local y d most=0; for y in $(seq 84 3 108); do
      d=$(ppm diff "$T/$1.ppm" "$T/$2.ppm" "$y" 466 500); [ "$d" -gt "$most" ] && most=$d; done; echo "$most"; }
  check "drive: the grid: an input method's preedit is traced" \
    "$(after '.ev == "preedit"' imc preedit 3 3 にほん | jq -r .text)" にほん
  sleep 0.4; shot im-grid-preedit; gd=$(gbox im-grid-none im-grid-preedit)
  if [ "$gd" -gt 60 ]; then ok "drive: …and drawn in the grid's search box (its rows differ by $gd)"
  else bad "drive: the preedit isn't drawn in the grid's search box (largest difference $gd, want over 60)"; fi
  check "drive: the grid: the IME's commit searches its cards and stays in the grid" \
    "$(after '.ev == "query" and .q == "日本"' imc commit 日本 | jq -r '.titles | join(", ")') / $(evs '.ev == "view"' | tail -1 | jq -r .view)" "日本の森 / grid"
  sleep 0.4; shot im-grid-commit; gd=$(gbox im-grid-none im-grid-commit)
  if [ "$gd" -gt 60 ]; then ok "drive: …the committed text drawn there (its rows differ by $gd)"
  else bad "drive: the committed text isn't drawn in the grid's search box (largest difference $gd, want over 60)"; fi
  check "drive: …and the IME is told that text" "$(imc wait-text 日本)" ok
  after '.ev == "query" and .q == ""' imc delete 100 0 >/dev/null
  after '.ev == "view"' key Escape >/dev/null
  key Escape; gone >/dev/null
  check "drive: closing turns the IME off" "$(imc wait-inactive)" ok
  exec 5>&- 6<&-
  gentle "$IMP"

  # A fast scroll: a library of 40 more videos, each with its preview clip, and 30 steps a key repeat's pace apart.
  # While it scrolls (to 100 ms after the last step, before the strip rests: anim.rs SCROLL_REST_MS) each frame's own
  # work on the loop (drawing, the previews' frames, a preview opened) stays under a 60 Hz frame and no frame waits
  # two: a step must never cost a preview's open on the loop. The previews open once it rests.
  python3 -I - "$LIB" "$CLIPS" "$(P city)" <<'PY'
import hashlib, json, os, shutil, sys
lib, clips, src = sys.argv[1:4]
idx = json.load(open(os.path.join(lib, 'index.json')))
for k in range(1, 41):
    name = 'many%02d' % k
    d = os.path.join(lib, name); os.makedirs(d, exist_ok=True)
    f = os.path.join(d, name + '.mp4'); shutil.copyfile(src, f)
    st = os.stat(f)
    stamp = hashlib.sha256(f"{st.st_mtime_ns // 100 + 621355968000000000}|{st.st_size}".encode()).hexdigest()[:8]
    item = hashlib.sha256(f.encode()).hexdigest()[:24]
    shutil.copyfile(src, os.path.join(clips, f"{item}_{stamp}_640_2_full.mp4"))
    idx[name] = {'title': 'Many %02d' % k, 'addedAt': 1800000000 + k}
open(os.path.join(lib, 'index.json'), 'w').write(json.dumps(idx))
PY
  settings '.Morphs = true'
  open; ev '.ev == "shown"' 10 >/dev/null; sleep 1.5
  s0=$(evs '.ev == "selected"' | tail -1 | jq -r .index)
  n0=$(nev '.ev == "frame"')
  wtype -d 20 $(for _ in $(seq 1 30); do printf -- '-k Right '; done)
  sleep 0.8
  s1=$(evs '.ev == "selected"' | tail -1 | jq -r .index); tl=$(evs '.ev == "selected"' | tail -1 | jq -r .ms)
  evs '.ev == "frame"' | tail -n +$((n0 + 1)) | jq -c --argjson tl "$tl" 'select(.ms <= $tl + 100)' > "$T/scroll-frames.jsonl"
  read -r nf wmax wp95 tmax slow <<<"$(jq -s -r '[.[].work_ms] as $w | ($w | sort) as $s
    | "\(length) \($s[-1] // 0) \($s[(length * 0.95 | floor)] // 0) \([.[].tiles_ms] | max // 0) \([.[].gap_ms | select(. != null and . > 34)] | length)"' "$T/scroll-frames.jsonl")"
  echo "      fast scroll: $((s1 - s0)) steps, $nf frames, work max ${wmax} ms (p95 ${wp95}, previews ${tmax}), $slow frames over two 60 Hz frames apart"
  if [ $((s1 - s0)) -lt 20 ] || [ "$nf" -lt 20 ]; then bad "drive: a fast scroll moved $((s1 - s0)) cards in $nf frames: it proves nothing"
  elif python3 -I -c "import sys; sys.exit(not ($wmax < 16.7 and $slow == 0))"; then
    ok "drive: a fast scroll: each frame's work under a 60 Hz frame (max ${wmax} ms), none two frames apart"
  else bad "drive: a fast scroll: a frame's work up to ${wmax} ms (previews ${tmax}), $slow frames over two 60 Hz frames apart"; fi
  # …and as it lands: once the strip rests the previews of the cards now in view open, none of their cores made on the
  # loop's thread and no frame spending more than a few ms of the loop on one (a core is made and initialized on an
  # opener thread; only its render context and its file are started on the loop: tiles.rs `Tiles::want`)
  sleep 2
  evs '.ev == "frame"' | tail -n +$((n0 + 1)) | jq -c --argjson tl "$tl" 'select(.ms > $tl + 100)' > "$T/rest-frames.jsonl"
  read -r rn omax opened onloop rwmax <<<"$(jq -s -r '"\(length) \([.[].open_ms // 0] | max // 0) \([.[].opened // 0] | add // 0) \([.[] | .made_on_loop // .opened // 0] | add // 0) \([.[].work_ms] | max // 0)"' "$T/rest-frames.jsonl")"
  echo "      as it lands: $rn frames, $opened previews opened ($onloop of their cores made on the loop), open max ${omax} ms, work max ${rwmax} ms"
  if [ "$opened" -lt 5 ]; then bad "drive: as a fast scroll lands only $opened previews opened: it proves nothing"
  elif [ "$onloop" = 0 ] && python3 -I -c "import sys; sys.exit(not ($omax < 5))"; then
    ok "drive: as a fast scroll lands: $opened previews open, no core made on the loop, none over 5 ms of its frame (max ${omax} ms)"
  else bad "drive: as a fast scroll lands: $onloop of $opened previews' cores made on the loop, an open up to ${omax} ms of its frame"; fi
  SCROLL_SWL=$SWL   # its closes (the oldest core of 12 going for a new card) are judged with the grid's below
  key Escape; gone >/dev/null

  # A search that finds nothing while previews are still being made: the cores that come or wait after it are for cards
  # no longer shown, and the switcher goes still once its fades end, neither drawing on to start them (tiles.rs
  # `Tiles::unstarted`) nor for the frames of the hidden cards' playing previews (`Tiles::pump`). It types as the
  # first core is asked for; a try where none was being made or waiting for its start as the search's first letter
  # landed proves nothing and is tried again. A switcher that dies after the query draws nothing either: it has to be
  # open until the Esc and close on it with 0, else the try fails.
  idle=""; died=""
  for _ in 1 2 3; do
    open; ev '.ev == "frame" and (.waiting // 0) > 0' 5 >/dev/null
    wtype zqxj
    ev '.ev == "query" and .q == "zqxj"' 3 >/dev/null || died="the search never landed"
    sleep 2
    # the first frame after the first letter's query ("z" finds nothing either), and the frames 1-1.8 s after it
    read -r wt late <<<"$(evs '.ev == "frame" or .ev == "query"' | jq -s -r "$QUIET_JQ")"
    [ -z "$died" ] && [ -s "$SWL.rc" ] && died="it ended before the Esc (exit $(cat "$SWL.rc"))"
    key Escape; end=$(gone)
    [ -z "$died" ] && [ "$end" != "exit 0" ] && died="Esc after it left it $end"
    [ -n "$died" ] && break
    if [ "$wt" -gt 0 ]; then idle=$late; break; fi
  done
  if [ -n "$died" ]; then bad "drive: a search with no match while previews are made: $died"
  elif [ -z "$idle" ]; then bad "drive: no search landed while a preview was made or waiting in 3 tries: it proves nothing"
  elif [ "$idle" -le 3 ]; then ok "drive: a search with no match while previews are made: still after it ($idle frames 1-1.8 s on)"
  else bad "drive: a search with no match while previews are made: $idle frames 1-1.8 s after it (it never goes still)"; fi

  # A card whose only preview is a still picture (a picture wallpaper, a scene with a JPEG, a video with no clip yet): it
  # sends one frame, so only its own fade keeps the frames coming (tiles.rs `Tiles::fading`), to the fade's end (anim.rs
  # `Frames`). Found by a search, alone: at rest the card is the picture, not its dark fill or something between. The
  # search waits until the opening has come to rest: its own frames (about 0.7 s of them) would carry the fade.
  mkdir -p "$LIB/plain"; cp "$(P city)" "$LIB/plain/plain.mp4"; cp "$LIB/index.json" "$T/index.before"
  ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=red:size=320x180" -frames:v 1 "$LIB/plain/plain.jpg"
  jq -c '.plain = {title: "Plain Red", addedAt: 1700000001}' "$T/index.before" > "$LIB/index.json"
  open; ev '.ev == "shown"' 10 >/dev/null; sleep 1.5
  wtype plain
  found=$(ev '.ev == "query" and .q == "plain"' 3 | jq -r '.titles | join(", ")')
  sleep 2; shot plain
  read -r r g b <<<"$(px plain $((W / 2)) "$MID")"
  if [ "$found" != "Plain Red" ]; then bad "drive: a still preview: the search found \"$found\", not the one card: it proves nothing"
  elif [ "$r" -ge 240 ] && [ "$g" -le 20 ]; then ok "drive: a card whose only preview is a still picture shows it whole ($r,$g,$b)"
  else bad "drive: a card whose only preview is a still picture stays part-faded: $r,$g,$b, not red"; fi
  key Escape; gone >/dev/null
  rm -r "$LIB/plain"; mv "$T/index.before" "$LIB/index.json"

  # The grid (Down from the strip): a bar of ten of the many cards (sequential, nothing of it playing), the saved
  # playlists of § list besides (Alpha, Beta, Mine); every many card with a still of its own. The look most people
  # see (the dark theme, glow on) for its screenshots: the light theme and glow off are § drive's above.
  settings '.Theme = "Catppuccin Mocha" | .Glows = true'
  for c in 0:red 1:green 2:blue 3:yellow; do
    ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=${c#*:}:size=320x180" -frames:v 1 "$T/still${c%%:*}.jpg"
  done
  for k in $(seq 1 40); do n=$(printf 'many%02d' "$k"); cp "$T/still$((k % 4)).jpg" "$LIB/$n/$n.jpg"; done
  bar 0 $(for k in $(seq 1 10); do P "$(printf 'many%02d' "$k")"; done)
  ten=$(for k in $(seq 1 10); do printf 'Many %02d,' "$k"; done); ten=${ten%,}
  many() { printf 'Many %02d' "$1"; }
  sel() { evs '.ev == "selected"' | tail -1 | jq -r .title; }
  # the wheel moves the cards under a still pointer: the one hovered is the one that came under it, never the one that
  # glided away (layout.rs `Pointer`)
  open; ev '.ev == "shown"' 10 >/dev/null; sleep 0.8
  ptr move $((W / 2)) "$MID"; sleep 0.2
  h0=$(after '.ev == "hover"' ptr move $((W / 2 + CW * 9 / 10)) "$MID" | jq -r .title)
  check "drive: the wheel under a still pointer: the card that came under it is the hovered one" \
    "$h0, $(after '.ev == "hover"' ptr wheel 1 | jq -r .title), $(sel)" "Many 02, Many 03, Many 02"
  ptr move 5 5; key Escape; gone >/dev/null

  open; ev '.ev == "shown"' 10 >/dev/null; sleep 0.5
  t0=$(ms); key Down
  v=$(ev '.ev == "view"' 3); gs=$(ev '.ev == "grid_shown"' 3)
  check "drive: the grid: Down opens the playlist in its order, on the strip's card" \
    "$(jq -r '"\(.view) \(.tab) \(.titles | join(","))"' <<<"$v") / $(sel)" "grid playlist $ten / Many 01"
  gms=$(( $(jq -r '.wall_ms // 0' <<<"$gs" 2>/dev/null || echo 0) - t0 ))
  if [ "$gms" -gt 0 ] && [ "$gms" -lt 300 ]; then ok "drive: the grid opens in ${gms} ms (under 300)"
  else bad "drive: the grid took ${gms} ms from Down to its first frame, want under 300"; fi
  NC=$(jq -r '.cols // 0' <<<"$v")
  if [ "$NC" -lt 2 ] || [ "$NC" -ge 10 ]; then bad "drive: the grid has $NC columns for ten cards: its two directions prove nothing"; fi
  sleep 0.6; shot grid
  # every card's picture at its own pixels, grown as when picked (layout.rs Grid, anim.rs PICK_SCALE): never a smaller
  # picture enlarged nor a larger one shrunk on the GPU
  read -r GW GH <<<"$(python3 -I -c "
import math; w, c = $W, $NC; cw = math.floor((w - 96 - 22 * (c - 1)) / c); ch = round(cw * 9 / 16)
print(round(cw * 1.04), round(ch * 1.04))")"
  check "drive: the grid: every still at its card's own size (${GW}×${GH})" \
    "$(evs '.ev == "still"' | jq -r '"\(.w)x\(.h)"' | sort -u | tr '\n' ' ')" "${GW}x${GH} "
  nr=$(nev '.ev == "ring"'); nf=$(nev '.ev == "frame"')
  check "drive: the grid: Right → the next card" "$(after '.ev == "selected"' key Right | jq -r .title)" "Many 02"
  # the highlight glides there on the soft spring (motion on): it passes between the two columns
  sleep 0.6
  check "drive: the grid: …the highlight glides to it" \
    "$(evs '.ev == "ring"' | tail -n +$((nr + 1)) | jq -s -r '[.[] | select(.c > 0.05 and .c < 0.95)] | length > 2')" true
  # …and no title is made again while its card grows and shrinks (its width limit is the card's slot, not the card as
  # drawn: app/grid.rs, a title per frame shaped and uploaded again doubled the grid's worst frame)
  check "drive: the grid: …no title made again as the cards glide" \
    "$(evs '.ev == "frame"' | tail -n +$((nf + 1)) | jq -s -r '"\([.[].labels_made // "none"] | if any(. == "none") then "none" else add end) made"')" "0 made"
  check "drive: …Down → a row down" "$(after '.ev == "selected"' key Down | jq -r .title)" "$(many $((2 + NC)))"
  check "drive: …Up → a row up" "$(after '.ev == "selected"' key Up | jq -r .title)" "Many 02"
  # down to the last row (a shorter one: its last card), then once more: the top row, the same column
  at=1; for _ in $(seq 1 $((9 / NC))); do after '.ev == "selected"' key Down >/dev/null; at=$(( at + NC > 9 ? 9 : at + NC )); done
  check "drive: …Down to the last row" "$(sel)" "$(many $((at + 1)))"
  # the screen's edge cuts the last row shown: a row down scrolls just enough to show it whole, a fraction of a row
  check "drive: …the grid scrolls into a row the edge cuts by a fraction of a row" \
    "$(evs '.ev == "selected"' | tail -1 | jq -r '.scroll > 0 and .scroll < 1')" true
  check "drive: …Down on the last row wraps to the top" "$(after '.ev == "selected"' key Down | jq -r .title)" "$(many $((at % NC + 1)))"
  check "drive: …Up from the top row → the strip, on the grid's card" \
    "$(after '.ev == "view"' key Up | jq -r .view) $(sel)" "strip $(many $((at % NC + 1)))"
  after '.ev == "view"' key Down >/dev/null
  wtype many
  # (the library holds 40 "Many" cards: only the playlist's ten are found, in the library's order)
  check "drive: the grid: typing searches the playlist's own cards" \
    "$(ev '.ev == "query" and .q == "many"' 3 | jq -r '.titles | sort | join(",")')" "$ten"
  wtype -k BackSpace -k BackSpace -k BackSpace -k BackSpace; ev '.ev == "query" and .q == ""' 3 >/dev/null
  # the first row's third card (Many 02 is picked), from the layout (layout.rs Grid: 48 px sides, 22 px gaps, 16:9,
  # the cards from y 144)
  read -r gx gy <<<"$(python3 -I -c "
import math; w, c = $W, $NC; cw = math.floor((w - 96 - 22 * (c - 1)) / c); left = round((w - (c * cw + (c - 1) * 22)) / 2)
print(int(left + 2 * (cw + 22) + cw / 2), int(144 + round(cw * 9 / 16) / 2))")"
  ptr move "$gx" "$gy"
  check "drive: the grid: a click on a card picks it" "$(after '.ev == "selected"' ptr click | jq -r .title)" "Many 03"
  libtitles=$(list | jq -r '[.items[:.library][].title] | join(",")')
  v=$(after '.ev == "view"' key Tab)
  check "drive: the grid: Tab → the Library by recent" "$(jq -r '"\(.tab) \(.titles | join(","))"' <<<"$v")" "library $libtitles"
  check "drive: …the playlist's cards marked" "$(jq -r '[.marked[] as $k | .titles[$k]] | sort | join(",")' <<<"$v")" "$ten"
  sleep 0.6; shot grid-library
  check "drive: …Shift+Tab → the playlist again" "$(after '.ev == "view"' wtype -M shift -k Tab -m shift | jq -r .tab)" playlist
  check "drive: the grid: Ctrl+Tab → the next playlist, in its order" \
    "$(after '.ev == "view"' wtype -M ctrl -k Tab -m ctrl | jq -r '"\(.view) \(.playlist): \(.titles | join(","))"')" \
    "grid Alpha: City Rain,Beach Sunset,Aurora Night"
  check "drive: …Ctrl+Shift+Tab → back" "$(after '.ev == "view"' wtype -M ctrl -M shift -k Tab -m shift -m ctrl | jq -r .playlist)" Playlist
  # at rest: the picked card's preview is the one core left open (the strip's close one a frame), the rest stills
  sleep 1.5
  check "drive: the grid: only the picked card plays live, the others show their stills" \
    "$(evs '.ev == "frame"' | tail -1 | jq -r '"cores=\(.cores) stills=\(.stills > 4)"')" "cores=1 stills=true"
  # A search that hides every card while the pick glides (Right, the letters at once): the switcher goes still once
  # the search's fades end; a hidden card's lift, never stepped again, asks for no frames (grid.rs `retire`). No ring
  # glide after the Right proves nothing.
  nr=$(nev '.ev == "ring"')
  key Right; wtype zqxj
  ev '.ev == "query" and .q == "zqxj"' 3 >/dev/null; sleep 2
  late=$(evs '.ev == "frame" or .ev == "query"' | jq -s -r '(map(.ev == "query" and .q == "zqxj") | rindex(true)) as $i
    | if $i == null then "none" else .[$i].ms as $q | [.[] | select(.ev == "frame" and .ms > $q + 1000 and .ms <= $q + 1800)] | length end')
  if [ "$(nev '.ev == "ring"')" -le "$nr" ]; then bad "drive: the grid: no glide after Right before the search: it proves nothing"
  elif [ "$late" = none ]; then bad "drive: the grid: the search that hides a gliding card never landed"
  elif [ "$late" -le 3 ]; then ok "drive: the grid: a search hiding a gliding card: still after it ($late frames 1-1.8 s on)"
  else bad "drive: the grid: a search hiding a gliding card: $late frames 1-1.8 s after it (it never goes still)"; fi
  wtype -k BackSpace -k BackSpace -k BackSpace -k BackSpace; ev '.ev == "query" and .q == ""' 3 >/dev/null
  # …and the closes cost the loop no frame: a preview's render context is freed only once its core has let go of its
  # picture (`stop`, then its `Idle`: tiles.rs `Tiles::retire`), so `mpv_render_context_free` never waits on the core's
  # thread. Every frame of this grid session and of the fast scroll's, each frame's frees under 5 ms; none seen proves
  # nothing.
  read -r nfree fmax <<<"$(grep -h '^{' "$SCROLL_SWL" "$SWL" 2>/dev/null | jq -s -r \
    '[.[] | select(.ev == "frame")] | "\([.[].frees // 0] | add // 0) \([.[].free_ms // 0] | max // 0)"')"
  echo "      the strip's and the grid's closes: $nfree render contexts freed, the most a frame spent on it ${fmax} ms"
  if [ "${nfree:-0}" -lt 3 ]; then bad "drive: previews' closes: only ${nfree:-0} render contexts freed: it proves nothing"
  elif python3 -I -c "import sys; sys.exit(not ($fmax <= 5))"; then
    ok "drive: previews' closes: $nfree render contexts freed, none over 5 ms of its frame (max ${fmax} ms)"
  else bad "drive: previews' closes: a frame spent ${fmax} ms freeing a render context (want 5 at most)"; fi
  # the grid session's frames: the loop's work and the previews' share of it (ms), the most and the median
  evs '.ev == "frame"' > "$T/grid-frames.jsonl"
  read -r gn gwmax gwmed gtmax gtmed <<<"$(jq -s -r '([.[].work_ms] | sort) as $w | ([.[].tiles_ms] | sort) as $t
    | "\(length) \($w[-1] // 0) \($w[(length / 2 | floor)] // 0) \($t[-1] // 0) \($t[(length / 2 | floor)] // 0)"' "$T/grid-frames.jsonl")"
  echo "      grid frames: $gn frames, work max $gwmax median $gwmed, previews max $gtmax median $gtmed (ms)"
  # no frame of it held up by a preview made again at another size (mpv's first frame at a new size: tens of ms)
  if python3 -I -c "import sys; sys.exit(not ($gwmax < 33.4))"; then ok "drive: the grid's frames: none over two 60 Hz frames of work (max $gwmax ms)"
  else bad "drive: the grid's frames: one took $gwmax ms of work (want under two 60 Hz frames)"; fi
  check "drive: the grid: Esc → the strip" "$(after '.ev == "view"' key Escape | jq -r .view) $(gone 1)" "strip still open"
  key Escape
  check "drive: …Esc again closes" "$(gone)" "exit 0"

  # motion off: the grid fades in, nothing moves (screenshot grid-fade, mid-fade, to judge by eye)
  settings '.Morphs = false'
  open; ev '.ev == "shown"' 10 >/dev/null; sleep 0.4
  key Down; sleep 0.05; shot grid-fade
  check "drive: motion off: Down still opens the grid" "$(ev '.ev == "view"' 3 | jq -r .view)" grid
  # …and moving in it the highlight is on the next card at once: no glide (and no picked card's growth on a spring)
  # (Right has to move the pick: an ignored key makes no ring either)
  sleep 0.3; nr=$(nev '.ev == "ring"'); i0=$(evs '.ev == "selected"' | tail -1 | jq -r '.index // "none"')
  moved=$(after '.ev == "selected"' key Right | jq -r '.index // "none"'); sleep 0.4
  check "drive: motion off: Right in the grid moves the highlight at once" \
    "from $i0 to $moved, $(( $(nev '.ev == "ring"') - nr )) rings" "from $i0 to $([ "$i0" = none ] && echo none || echo $((i0 + 1))), 0 rings"
  key Escape; key Escape; gone >/dev/null
  settings '.Morphs = true'

  # A card with no JPEG or PNG still shows a first frame, as the Library does: Gif Only has only its GIF, Clip Only only
  # a video and its preview clip (both new here: no frame of theirs made yet). The CLI makes the frame
  # (`switcher-still`, the Library's own cache) off the loop; the next listing names that frame as their card's picture.
  # a card's picture for the grid (a JPEG or PNG), or "-"
  pc() { jq -r --arg t "$1" '.items[] | select(.title == $t) | .preview.card // "-" | split("/") | last' <<<"$J"; }
  mkdir -p "$LIB/many41" "$LIB/many42" "$LIB/many43"; cp "$(P city)" "$LIB/many41/many41.mp4"; cp "$(P city)" "$LIB/many42/many42.mp4"
  # Small Still: a video whose still (64×36) is far smaller than its card: its card shows the video's own frame
  cp "$(P city)" "$LIB/many43/many43.mp4"
  ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=blue:size=64x36" -frames:v 1 "$LIB/many43/many43.jpg"
  ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=green:size=64x36:rate=5" -t 1 "$LIB/many42/many42.gif"
  CO=$LIB/many41/many41.mp4 GO=$LIB/many42/many42.mp4
  cp "$CO" "$CLIPS/$(item "$CO")_$(stamp "$CO")_640_2_full.mp4"
  jq -c '.many41 = {title: "Clip Only", addedAt: 1800000100} | .many42 = {title: "Gif Only", addedAt: 1800000101}' \
    "$LIB/index.json" > "$LIB/index.tmp" && mv "$LIB/index.tmp" "$LIB/index.json"
  jq -c '.many43 = {title: "Small Still", addedAt: 1800000102}' "$LIB/index.json" > "$LIB/index.tmp" && mv "$LIB/index.tmp" "$LIB/index.json"
  J=$(list)
  if [ "$(pv "Gif Only") $(pc "Gif Only")" != "- many42.gif - -" ] || [ "$(pv "Clip Only" | cut -d' ' -f2-) $(pc "Clip Only")" != "- - -" ]; then
    bad "drive: the grid's first frames: the fixtures aren't GIF-only and clip-only ($(pv "Gif Only") / $(pv "Clip Only")): it proves nothing"
  fi
  bar 0 "$(P aurora)" "$GO" "$CO" "$LIB/many43/many43.mp4"
  open; ev '.ev == "shown"' 10 >/dev/null; sleep 0.3
  key Down; ev '.ev == "view"' 3 >/dev/null
  for t in "Gif Only" "Clip Only"; do
    check "drive: the grid: $t (no JPEG or PNG still) shows its first frame" \
      "$(ev ".ev == \"still\" and .title == \"$t\"" 30 >/dev/null && echo shown || echo "a plain card")" shown
  done
  # sharp: a still smaller than its card gives way to the video's own frame at the card's width (stills.rs `pick`)
  check "drive: the grid: a still smaller than its card shows the video's frame instead, sharp" \
    "$(ev '.ev == "still" and .title == "Small Still"' 30 | jq -r '"\(.file | test("_still640\\.jpg$")) \(.src_w >= '"$GW"')"')" "true true"
  sleep 0.3; shot grid-frames
  key Escape; key Escape; gone >/dev/null
  J=$(list)
  check "drive: …the next listing names the frame made as their card's picture" \
    "$(pc "Gif Only" | grep -c '_still640\.jpg$') $(pc "Clip Only" | grep -c '_still640\.jpg$')" "1 1"

  # Ctrl+Tab in the strip, then Enter: that saved playlist into the bar, playing from the strip's card
  # the bar's own card (aurora) is in Alpha too, so Ctrl+Tab keeps it picked rather than opening on Alpha's start
  PA=$(P aurora)
  open; ev '.ev == "shown"' 10 >/dev/null; sleep 0.3
  check "drive: the strip: Ctrl+Tab → the next playlist" "$(after '.ev == "view"' wtype -M ctrl -k Tab -m ctrl | jq -r '"\(.view) \(.playlist)"')" "strip Alpha"
  check "drive: …Ctrl+Shift+Tab → back" \
    "$(after '.ev == "view"' wtype -M ctrl -M shift -k Tab -m shift -m ctrl | jq -r '"\(.view) \(.playlist)"')" "strip Playlist"
  after '.ev == "view"' wtype -M ctrl -k Tab -m ctrl >/dev/null
  key Return
  check "drive: …Enter plays that playlist from its card" "$(ev '.ev == "pick"' 3 | jq -r '"\(.playlist) \(.path)"') $(gone 15)" "Alpha $PA exit 0"
  check "drive: …the bar is that playlist, the player shows the card" \
    "$(jq -r .Name "$C/playlist_state.json" 2>/dev/null) $(waitshown "$PA" && echo yes || echo "no ($(shown))")" "Alpha yes"
  "$CLI" stop-playlist >/dev/null 2>&1

  # The background (Settings → "Quick switcher background"), changed live while open: Dim shows the desktop itself,
  # sharp, under the dim's amount; Blur's strength blurs it again; Wallpaper shows what plays (a magenta picture here,
  # on the player's own output) and nothing of the desktop; back to Blur.
  ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=magenta:size=640x360" -frames:v 1 "$T/magenta.png"
  "$CLI" switcher-pick "$T/magenta.png" >/dev/null 2>&1
  waitshown "$T/magenta.png" || bad "drive: the background: the magenta wallpaper never showed ($(shown)): it proves nothing"
  read -r dr dg db <<<"$(px before 8 700)"
  open; ev '.ev == "shown"' 10 >/dev/null; sleep 0.6
  check "drive: the background: blur by default" "$(evs '.ev == "backdrop"' | tail -1 | jq -r '"\(.mode) \(.shows) \(.sigma | round)"')" "blur blur 30"
  shot bg-blur30; read -r _ sharp30 <<<"$(ppm row "$T/bg-blur30.ppm" $RY $RX0 $RX1)"
  settings '.SwitcherBackground = "dim" | .SwitcherDim = 50'
  check "drive: the background: Dim, live" "$(ev '.ev == "backdrop" and .mode == "dim"' 8 | jq -r '"\(.shows) \(.dim)"')" "desktop 0.5"
  sleep 0.5; shot bg-dim
  read -r r g b <<<"$(px bg-dim 8 700)"; read -r _ sharpd <<<"$(ppm row "$T/bg-dim.ppm" $RY $RX0 $RX1)"
  # half the desktop's pixel, half the theme's darkest colour (Mocha's crust, #11111b)
  if python3 -I -c "import sys; e=[($dr+17)/2, ($dg+17)/2, ($db+27)/2]; sys.exit(not (max(abs(a-b) for a, b in zip(e, [$r, $g, $b])) < 14 and $sharpd > 0.5))"; then
    ok "drive: the background: Dim shows the desktop sharp under half a dim ($dr,$dg,$db → $r,$g,$b; steepest step $sharpd)"
  else bad "drive: the background: Dim shows $r,$g,$b (want about half of $dr,$dg,$db), steepest step $sharpd"; fi
  settings '.SwitcherBackground = "blur" | .SwitcherBlurPx = 6'
  check "drive: the background: Blur's strength, live" "$(ev '.ev == "backdrop" and .mode == "blur" and .sigma == 6' 8 | jq -r .shows)" blur
  sleep 0.5; shot bg-blur6
  read -r _ sharp6 <<<"$(ppm row "$T/bg-blur6.ppm" $RY $RX0 $RX1)"
  # (a gaussian of 6 px spreads the bars' edge over about 15 px: its steepest step near 1/15 of the range)
  if python3 -I -c "import sys; sys.exit(not ($sharp6 > $sharp30 * 1.5 and $sharp6 > 0.05))"; then ok "drive: …a weaker blur is sharper (steepest step $sharp30 → $sharp6)"
  else bad "drive: …a weaker blur isn't sharper (steepest step $sharp30 → $sharp6)"; fi
  settings '.SwitcherBackground = "wallpaper"'
  check "drive: the background: Wallpaper, live: the playing wallpaper itself" \
    "$(ev '.ev == "backdrop" and .mode == "wallpaper" and .shows == "wallpaper"' 8 | jq -r .shows)" wallpaper
  sleep 0.5; shot bg-wall
  read -r r g b <<<"$(px bg-wall 8 700)"; read -r r2 g2 b2 <<<"$(px bg-wall $((W - 8)) 8)"
  if python3 -I -c "import sys; sys.exit(not max(abs(a - b) for a, b in zip([$r, $g, $b, $r2, $g2, $b2], [255, 0, 255] * 2)) < 24)"; then
    ok "drive: …its picture, nothing of the desktop ($r,$g,$b and $r2,$g2,$b2: magenta)"
  else bad "drive: …not the wallpaper's picture: $r,$g,$b and $r2,$g2,$b2, want magenta"; fi
  # (a new event after the change: the open's own blur 30 doesn't count)
  nb=$(nev '.ev == "backdrop" and .mode == "blur" and .sigma == 30')
  settings '.SwitcherBackground = "blur" | .SwitcherBlurPx = 30'
  check "drive: the background: back to Blur" "$(next_ev "$nb" '.ev == "backdrop" and .mode == "blur" and .sigma == 30' 8 | jq -r .shows)" blur
  key Escape; gone >/dev/null
  # motion off the change cross-fades in FADE_MS too: Dim then Wallpaper with motion off still apply
  settings '.Morphs = false | .SwitcherBackground = "dim"'
  open; ev '.ev == "shown"' 10 >/dev/null; sleep 0.3
  settings '.SwitcherBackground = "wallpaper"'
  check "drive: the background: motion off, Wallpaper live too" \
    "$(ev '.ev == "backdrop" and .mode == "wallpaper" and .shows == "wallpaper"' 8 | jq -r .shows)" wallpaper
  # the desktop is copied whatever the background is (wl.rs `surface_enter`): opened on Dim, Blur still has a picture
  settings '.SwitcherBackground = "blur"'
  check "drive: the background: opened on Dim, Blur live has the desktop's picture" \
    "$(ev '.ev == "backdrop" and .mode == "blur"' 8 | jq -r .shows)" blur
  key Escape; gone >/dev/null
  settings '.Morphs = true | .SwitcherBackground = "blur"'

  # A turned or mirrored monitor, all eight transforms: the blurred desktop behind stands as the desktop itself does
  # (turn.rs). The desktop is four quarters of one colour each, so every transform but none moves some of them. The
  # control: grim's own picture of it, upright whatever the transform. Each corner of the switcher's backdrop is then
  # that corner's colour under the dim the trace names, over the theme's darkest colour, and nearer to it than to any
  # other quarter's (the blur's reach is far from its middle: only rounding is let through). Translucency's lighter dim
  # keeps the four well apart.
  SWS=$(ls "$XDG_RUNTIME_DIR"/sway-ipc.*.sock 2>/dev/null | head -1)
  sw() { swaymsg -s "$SWS" "$@"; }
  ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=red:size=640x360" -f lavfi -i "color=c=lime:size=640x360" \
    -f lavfi -i "color=c=blue:size=640x360" -f lavfi -i "color=c=yellow:size=640x360" \
    -filter_complex "[0][1][2][3]xstack=inputs=4:layout=0_0|w0_0|0_h0|w0_h0" -frames:v 1 "$T/quarters.png"
  settings '.LiveWallpaperBehindAllTabs = true'
  sw output HEADLESS-1 bg "$T/quarters.png" stretch >/dev/null 2>&1
  crust=$(list | jq -r .look.theme.bgCrust)
  # a shot's four corners, 40 px in, a line each: top left, top right, bottom left, bottom right
  corners() { local w h x y; read -r w h <<<"$(ppm size "$T/$1.ppm")"
    for y in 40 $((h - 40)); do for x in 40 $((w - 40)); do px "$1" "$x" "$y"; done; done; }
  # those of the desktop, each the picture's own quarter (a full channel over 200, an empty one under 55)
  desk_stands() { awk '{ s = s ($1 > 200) ($2 > 200) ($3 > 200) " "; for (i = 1; i < 4; i++) if ($i >= 55 && $i <= 200) s = s "? " }
    END { exit s != "100 010 001 110 " }' "$T/turn-desk.txt"; }
  for t in normal 90 180 270 flipped flipped-90 flipped-180 flipped-270; do
    sw output HEADLESS-1 transform "$t" >/dev/null 2>&1
    # the desktop drawn again for it
    stands=no
    for _ in $(seq 1 60); do shot turn-desk; corners turn-desk > "$T/turn-desk.txt"
      [ "$(sw -t get_outputs -r | jq -r '.[] | select(.name == "HEADLESS-1").transform')" = "$t" ] && desk_stands && { stands=yes; break; }; sleep 0.1; done
    if [ $stands = no ]; then
      bad "drive: a monitor turned \"$t\": its desktop's corners are $(tr '\n' ',' < "$T/turn-desk.txt"): it proves nothing"; continue; fi
    open; l=$(ev '.ev == "shown"' 10); sleep 0.6; shot "turn-$t"; corners "turn-$t" > "$T/turn-got.txt"
    dim=$(evs '.ev == "backdrop"' | tail -1 | jq -r 'select(.shows == "blur") | .dim')
    key Escape; gone >/dev/null
    check "drive: a monitor turned \"$t\": the blurred desktop stands as the desktop does" \
      "$(jq -r .capture <<<"$l") $(python3 -I - "$T/turn-desk.txt" "$T/turn-got.txt" "${dim:-none}" "$crust" <<'PY'
import sys
desk, got = ([tuple(map(int, l.split())) for l in open(f)] for f in sys.argv[1:3])
if sys.argv[3] == 'none' or len(got) != 4: sys.exit(print('no blurred desktop'))
dim, crust = float(sys.argv[3]), [int(sys.argv[4][i:i+2], 16) for i in (1, 3, 5)]
want = [[c * (1 - dim) + k * dim for c, k in zip(p, crust)] for p in desk]
off = lambda p, q: max(abs(a - b) for a, b in zip(p, q))
at = [min(range(4), key=lambda k: off(g, want[k])) for g in got]
print('upright' if at == [0, 1, 2, 3] and max(map(off, got, want)) < 6 else 'quarters %s, %s want %s' % (at, got, want))
PY
)" "done upright"
  done
  sw output HEADLESS-1 transform normal >/dev/null 2>&1; sw output HEADLESS-1 bg "$T/desk.png" fill >/dev/null 2>&1
  settings '.LiveWallpaperBehindAllTabs = false'

  # Two outputs of one make and model: the switcher tells the pick which one it opened on, and Enter plays there alone
  # when the keybinds act on the focused screen. The player's outputs are the Sway's, by the words the switcher named.
  # Guard: this section
  sw create_output >/dev/null 2>&1
  for _ in $(seq 1 60); do [ "$(sw -t get_outputs -r 2>/dev/null | jq length)" = 2 ] && break; sleep 0.05; done
  sw output HEADLESS-2 position $W 0 >/dev/null 2>&1
  # open on output $1, press the keys after it, then Enter: $PICKED = the pick's trace
  enter_on() {
    sw focus output "$1" >/dev/null 2>&1; shift; sleep 0.2
    open; ev '.ev == "shown"' 10 >/dev/null; sleep 0.3
    local k; for k in "$@"; do after '.ev == "selected"' key "$k" >/dev/null; done
    key Return; PICKED=$(ev '.ev == "pick"' 3); gone 15 >/dev/null
  }
  enter_on HEADLESS-1; SC1=$(jq -c .screen <<<"$PICKED")
  enter_on HEADLESS-2; SC2=$(jq -c .screen <<<"$PICKED")
  check "drive: Enter names the screen it opened on" "$(jq -r .connector <<<"$SC1") $(jq -r .connector <<<"$SC2")" "HEADLESS-1 HEADLESS-2"
  if [ "$(jq -c '[.make, .model]' <<<"$SC1")" != "$(jq -c '[.make, .model]' <<<"$SC2")" ]; then bad "drive: the two outputs aren't of one model: $SC1 $SC2"; fi
  for sc in "$SC1" "$SC2"; do
    ctl headless.add_output "$(jq -c '{name: .connector, width: 320, height: 180, make, model, description}' <<<"$sc")" >/dev/null
  done
  OUTS="HEADLESS-1 HEADLESS-2"
  "$CLI" switcher-pick "$(P city)" 2>/dev/null
  [ "$(outs_are "city city")" = "city city" ] || bad "drive: two screens to play on: they show $(outs)"
  rule '.Keybinds = "focused"'
  nb; enter_on HEADLESS-2 "$KF"
  check "drive: opened on the second of two identical screens, Enter plays there alone" \
    "$(jq -r .path <<<"$PICKED") $(outs_are "city $(basename "$P1" .mp4)")" "$P1 city $(basename "$P1" .mp4)"
  if [ "$P1" = "$(P city)" ]; then bad "drive: the card beside what plays is what plays: it proves nothing"; fi
  # its list is that screen's from now on, and waiting to know the screen costs no opening time
  # ($OPENED: the card it opened on; not in a subshell, where `open` would reuse this shell's next trace)
  opened_on() { sw focus output "$1" >/dev/null 2>&1; sleep 0.2; open; ev '.ev == "shown"' 10 >/dev/null; OPENED=$(ev '.ev == "selected"' 2 | jq -r .title); key Escape; gone >/dev/null; }
  opened_on HEADLESS-2; o2=$OPENED; opened_on HEADLESS-1
  check "drive: …its list then opens on what plays there, the other screen's on what plays there" "$o2 / $OPENED" "$T1 / City Rain"
  times=()
  for _ in 1 2 3; do
    sw focus output HEADLESS-2 >/dev/null 2>&1; sleep 0.2; open; l=$(ev '.ev == "shown"' 10)
    times+=($(( $(jq -r '.wall_ms // 0' <<<"$l" 2>/dev/null || echo 0) - SWT ))); key Escape; gone >/dev/null
  done
  own=$(printf '%s\n' "${times[@]}" | sort -n | sed -n 2p)
  echo "      open times on a screen of its own (ms): ${times[*]}"
  if [ "$own" -gt 0 ] && [ "$own" -lt 300 ]; then ok "drive: …opening in ${own} ms (median of 3; under 300)"
  else bad "drive: open time on a screen of its own ${own} ms (median of ${times[*]}), want under 300"; fi
  # every screen on All again, on the player's own output alone, for the KWin below
  rule '.Keybinds = "all"'; "$CLI" switcher-pick "$(P city)" 2>/dev/null
  [ "$(outs_are "city city")" = "city city" ] || bad "drive: the two screens didn't go back to All's: they show $(outs)"
  unplug HEADLESS-1; unplug HEADLESS-2
  exec 7>&- 8<&-
  gentle "$PP"; gentle "$KP"
fi

echo "== kwin (a private headless KWin: no screencopy, its own screenshot)"
if [ ! -x "$LIASCAPE_SWITCHER_BIN" ]; then
  bad "kwin: no liascape-switcher built"
elif ! declare -F open >/dev/null; then
  bad "kwin: the drive never set up (see its failure above)"
elif ! command -v kwin_wayland >/dev/null || ! command -v dbus-daemon >/dev/null || ! command -v busctl >/dev/null; then
  bad "kwin: no kwin_wayland, dbus-daemon or busctl (run in the dev shell)"
else
  gentle "$WP"; WP=""
  # its own session bus, no service activation (nothing of the desktop's starts on it): KWin serves
  # org.kde.KWin.ScreenShot2 there
  cat > "$T/kbus.conf" <<EOF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path=$T/kbus</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
EOF
  (exec dbus-daemon --config-file="$T/kbus.conf" --nofork > "$T/kbus.log" 2>&1) & DP=$!
  for _ in $(seq 1 100); do [ -S "$T/kbus" ] && break; sleep 0.05; done
  NOBUS=$DBUS_SESSION_BUS_ADDRESS
  export DBUS_SESSION_BUS_ADDRESS=unix:path=$T/kbus
  # (the first variable: a KWin before 6.8 else gives its fake input, the keyboard below, only to a program an entry
  # names)
  (unset WAYLAND_DISPLAY; export KWIN_WAYLAND_NO_PERMISSION_CHECKS=1 XKB_DEFAULT_LAYOUT=us
   exec kwin_wayland --virtual --no-lockscreen --no-global-shortcuts --no-kactivities \
    --socket kwin-0 --width $W --height $HH > "$T/kwin.log" 2>&1) & WP=$!
  for _ in $(seq 1 200); do [ -S "$XDG_RUNTIME_DIR/kwin-0" ] && busctl --user status org.kde.KWin >/dev/null 2>&1 && break; sleep 0.05; done
  export WAYLAND_DISPLAY=kwin-0
  # KWin without Plasma's shell draws no desktop: the same picture with hard edges, on the background layer. Its client
  # holds a keyboard too: KWin has no virtual-keyboard protocol for wtype.
  ffmpeg -nostdin -loglevel error -y -i "$T/desk.png" "$T/desk.ppm"
  mkfifo "$T/desk.in" "$T/desk.out"
  python3 -I "$ROOT/scripts/test-fixtures/wl-desk.py" "$T/desk.ppm" < "$T/desk.in" > "$T/desk.out" 2>"$T/desk.log" & DKP=$!
  exec 7>"$T/desk.in" 8<"$T/desk.out"
  read -r -t 10 ready <&8 || ready=""
  [ "$ready" = ready ] || bad "kwin: no desktop picture: $(cat "$T/desk.log"; tail -3 "$T/kwin.log")"
  # `kkey <evdev code>…`: each key pressed and let go
  kkey() {
    local c reply
    for c in "$@"; do
      # (a write to a client that died would end this script with SIGPIPE)
      kill -0 "$DKP" 2>/dev/null || { bad "kwin: key $c: the keyboard's client is gone: $(cat "$T/desk.log")"; return 1; }
      echo "key $c" >&7; reply=""; read -r -t 5 reply <&8
      [ "$reply" = ok ] || { bad "kwin: key $c never went in: ${reply:-no answer}"; return 1; }
    done
  }
  # `kshot <name>`: the screen as KWin's own screenshot shows it (the switcher included) → $T/<name>.ppm
  kshot() {
    rm -f "$T/kshot.fifo" "$T/$1.raw"; mkfifo "$T/kshot.fifo"
    (exec cat "$T/kshot.fifo" > "$T/$1.raw") & local cp=$!
    local meta
    meta=$(exec 9<>"$T/kshot.fifo"; DBUS_SESSION_BUS_ADDRESS=unix:path=$T/kbus timeout 5 busctl --user --json=short call org.kde.KWin /org/kde/KWin/ScreenShot2 \
      org.kde.KWin.ScreenShot2 CaptureActiveScreen 'a{sv}h' 1 native-resolution b true 9)
    for _ in $(seq 1 50); do kill -0 "$cp" 2>/dev/null || break; sleep 0.1; done
    kill "$cp" 2>/dev/null; wait "$cp" 2>/dev/null
    python3 -I - "$T/$1.raw" "$T/$1.ppm" "$meta" <<'PY'
import json, sys
m = {k: v["data"] for k, v in json.loads(sys.argv[3])["data"][0].items()}
w, h, stride, f = m["width"], m["height"], m["stride"], m["format"]
order = {4: (2, 1, 0), 5: (2, 1, 0), 6: (2, 1, 0), 16: (0, 1, 2), 17: (0, 1, 2), 18: (0, 1, 2)}[f]
d = open(sys.argv[1], "rb").read()
out = bytearray()
for y in range(h):
    row = d[y * stride:y * stride + w * 4]
    px = bytearray(w * 3)
    for c in range(3):
        px[c::3] = row[order[c]::4]
    out += px
open(sys.argv[2], "wb").write(b"P6\n%d %d\n255\n" % (w, h) + bytes(out))
PY
    [ -z "${LIASCAPE_SWITCHER_SHOTS:-}" ] || { mkdir -p "$LIASCAPE_SWITCHER_SHOTS"
      ffmpeg -nostdin -loglevel error -y -i "$T/$1.ppm" "$LIASCAPE_SWITCHER_SHOTS/$1.png"; }
  }
  # the dark theme again (the drive ended on a light one, whose veil brightens): its dim darkens what is behind
  settings '.Theme = "Catppuccin Mocha" | .Morphs = true | .SwitcherBackground = "blur" | .SwitcherBlurPx = 30 | .SwitcherDim = 50'
  # what plays, for the Wallpaper background: a magenta picture
  ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=magenta:size=640x360" -frames:v 1 "$T/magenta.png"
  "$CLI" switcher-pick "$T/magenta.png" >/dev/null 2>&1
  waitshown "$T/magenta.png" || bad "kwin: the magenta wallpaper never showed ($(shown)): the Wallpaper background proves nothing"
  # KWin fades its first frames in: the desktop as it settles (two shots alike), the measure's baseline
  kshot kbefore
  for _ in $(seq 1 30); do
    sleep 0.2; cp "$T/kbefore.ppm" "$T/kprev.ppm"; kshot kbefore
    [ "$(ppm diff "$T/kprev.ppm" "$T/kbefore.ppm" $RY $RX0 $RX1)" = 0 ] && break
  done
  read -r kmean0 ksharp0 <<<"$(ppm row "$T/kbefore.ppm" $RY $RX0 $RX1)"

  open; l=$(ev '.ev == "shown"' 10)
  took=$(( $(jq -r '.wall_ms // 0' <<<"$l" 2>/dev/null || echo 0) - SWT ))
  if [ -n "$l" ] && [ "$took" -gt 0 ] && [ "$took" -lt 1000 ]; then ok "kwin: it opens in $took ms (under 1000: the ask never holds it)"
  else bad "kwin: it never showed in time (${took} ms): $(tail -3 "$SWL")"; fi
  check "kwin: …with the desktop copied through KWin's screenshot" "$(jq -r .capture <<<"$l")" done
  check "kwin: …the screen's whole picture, in its own pixels" "$(ev '.ev == "desktop"' 1 | jq -c '[.via, .size]')" "[\"kwin\",[$W,$HH]]"
  sleep 0.7; kshot kopen
  read -r kmean ksharp <<<"$(ppm row "$T/kopen.ppm" $RY $RX0 $RX1)"
  if [ "$kmean" -lt $((kmean0 * 6 / 10)) ]; then ok "kwin: the desktop behind is dimmed (its mean $kmean0 → $kmean)"; else bad "kwin: not dimmed: its mean $kmean0 → $kmean"; fi
  if python3 -I -c "import sys; sys.exit(not ($ksharp < 0.2 and $ksharp0 > 0.5))"; then ok "kwin: …and blurred (its steepest step $ksharp0 → $ksharp of its range)"
  else bad "kwin: not blurred: its steepest step $ksharp0 → $ksharp of its range"; fi
  check "kwin: …as strong as Settings says" "$(evs '.ev == "backdrop"' | tail -1 | jq -r '"\(.mode) \(.shows) \(.sigma | round)"')" "blur blur 30"

  # the same keys as on Sway: each letter lands once with the text input on (r a i n), Backspace; Down opens the grid
  # (Rainforest Mist has a Japanese title since the drive: rain finds City Rain alone)
  kkey 19 30 23 49; ev '.ev == "query" and .q == "rain"' 3 >/dev/null; sleep 0.3
  check "kwin: typing searches, each key once" "$(evs '.ev == "query"' | tail -1 | jq -r '"\(.q): \(.titles | join(", "))"')" \
    "rain: City Rain"
  kkey 14 14 14 14; ev '.ev == "query" and .q == ""' 3 >/dev/null
  check "kwin: Down opens the grid" "$(after '.ev == "view"' kkey 108 | jq -r .view) $(ev '.ev == "grid_shown"' 3 | jq -r .ev)" "grid grid_shown"
  ev '.ev == "still"' 10 >/dev/null || bad "kwin: the grid: no card's picture came"
  i0=$(evs '.ev == "selected"' | tail -1 | jq -r '.index // "none"')
  check "kwin: the grid: Right → the next card" "from $i0 to $(after '.ev == "selected"' kkey 106 | jq -r '.index // "none"')" \
    "from $i0 to $([ "${i0:-none}" = none ] && echo "a number" || echo $((i0 + 1)))"
  check "kwin: the grid: Esc → the strip" "$(after '.ev == "view"' kkey 1 | jq -r .view) $(gone 1)" "strip still open"
  kkey 1; check "kwin: …Esc again closes" "$(gone)" "exit 0"

  # Opened on Dim: the desktop itself, sharp under half a dim; KWin is asked all the same, as Sway is, so a live change
  # to Blur has the picture from before the switcher drew
  read -r dr dg db <<<"$(px kbefore 8 700)"
  settings '.SwitcherBackground = "dim" | .SwitcherBlurPx = 6'
  open; l=$(ev '.ev == "shown"' 10); sleep 0.7
  check "kwin: the background: opened on Dim: no picture drawn, the desktop copied all the same" \
    "$(evs '.ev == "backdrop"' | tail -1 | jq -r '"\(.mode) \(.shows) \(.dim)"') $(jq -r .capture <<<"$l")" "dim desktop 0.5 done"
  kshot kbg-dim
  read -r r g b <<<"$(px kbg-dim 8 700)"; read -r _ sharpd <<<"$(ppm row "$T/kbg-dim.ppm" $RY $RX0 $RX1)"
  # half the desktop's pixel, half the theme's darkest colour (Mocha's crust, #11111b)
  if python3 -I -c "import sys; e=[($dr+17)/2, ($dg+17)/2, ($db+27)/2]; sys.exit(not (max(abs(a-b) for a, b in zip(e, [$r, $g, $b])) < 14 and $sharpd > 0.5))"; then
    ok "kwin: …the desktop sharp under half a dim ($dr,$dg,$db → $r,$g,$b; steepest step $sharpd)"
  else bad "kwin: …it shows $r,$g,$b (want about half of $dr,$dg,$db), steepest step $sharpd"; fi
  settings '.SwitcherBackground = "blur"'
  check "kwin: …from Dim, Blur live, at the strength set" \
    "$(ev '.ev == "backdrop" and .mode == "blur"' 8 | jq -r '"\(.shows) \(.sigma)"' | sed 's/\.0$//')" "blur 6"
  sleep 0.7; kshot kbg-blur6; read -r _ sharp6 <<<"$(ppm row "$T/kbg-blur6.ppm" $RY $RX0 $RX1)"
  if python3 -I -c "import sys; sys.exit(not ($sharp6 > $ksharp * 1.5 and 0.05 < $sharp6 < 0.5))"; then ok "kwin: …blurred, sharper than at 30 (steepest step $ksharp → $sharp6)"
  else bad "kwin: …a blur of 6: steepest step $sharp6 (at 30: $ksharp, the desktop: $ksharp0)"; fi
  kkey 1; gone >/dev/null

  # opened on Wallpaper: what plays, nothing of the desktop; Blur live from there too
  settings '.SwitcherBackground = "wallpaper" | .SwitcherBlurPx = 30'
  open; l=$(ev '.ev == "shown"' 10)
  check "kwin: the background: opened on Wallpaper" \
    "$(ev '.ev == "backdrop" and .mode == "wallpaper" and .shows == "wallpaper"' 8 | jq -r .shows) $(jq -r .capture <<<"$l")" "wallpaper done"
  sleep 0.7; kshot kbg-wall
  read -r r g b <<<"$(px kbg-wall 8 700)"; read -r r2 g2 b2 <<<"$(px kbg-wall $((W - 8)) 8)"
  if python3 -I -c "import sys; sys.exit(not max(abs(a - b) for a, b in zip([$r, $g, $b, $r2, $g2, $b2], [255, 0, 255] * 2)) < 24)"; then
    ok "kwin: …its picture, nothing of the desktop ($r,$g,$b and $r2,$g2,$b2: magenta)"
  else bad "kwin: …not the wallpaper's picture: $r,$g,$b and $r2,$g2,$b2, want magenta"; fi
  settings '.SwitcherBackground = "blur"'
  check "kwin: …from Wallpaper, Blur live, at the strength set" \
    "$(ev '.ev == "backdrop" and .mode == "blur"' 8 | jq -r '"\(.shows) \(.sigma)"' | sed 's/\.0$//')" "blur 30"
  FIRST=$SWP; SWL1=$SWL
  bash "$ROOT/scripts/liascape" switcher 2>"$T/sw.kagain.log"
  SWP=$FIRST; SWL=$SWL1
  check "kwin: \`liascape switcher\` again closes it" "$(gone)" "exit 0"

  # a bus that takes the connection and never says a word: the open waits CAPTURE_WAIT_MS for it, no longer
  (exec python3 -I -c 'import signal, socket, sys
s = socket.socket(socket.AF_UNIX); s.bind(sys.argv[1]); s.listen(16); signal.pause()' "$T/hbus") & HBP=$!
  for _ in $(seq 1 100); do [ -S "$T/hbus" ] && break; sleep 0.05; done
  [ -S "$T/hbus" ] || bad "kwin: no silent bus to ask on: the bound proves nothing"
  export DBUS_SESSION_BUS_ADDRESS=unix:path=$T/hbus
  open; l=$(ev '.ev == "shown"' 10)
  took=$(( $(jq -r '.wall_ms // 0' <<<"$l" 2>/dev/null || echo 0) - SWT ))
  check "kwin: with a bus that never answers → it opens on the dim alone" \
    "$(jq -r .capture <<<"$l") $(evs '.ev == "backdrop"' | tail -1 | jq -r '"\(.mode) \(.shows)"')" "failed blur dim"
  if [ -n "$l" ] && [ "$took" -gt 0 ] && [ "$took" -lt 1000 ]; then ok "kwin: …in $took ms, never held by it"; else bad "kwin: …the bus that never answers held it: ${took} ms"; fi
  kkey 1; gone >/dev/null; gentle "$HBP"; HBP=""

  # no KWin to ask (a bus that isn't there): the dim alone, at once
  export DBUS_SESSION_BUS_ADDRESS=$NOBUS
  open; l=$(ev '.ev == "shown"' 10)
  took=$(( $(jq -r '.wall_ms // 0' <<<"$l" 2>/dev/null || echo 0) - SWT ))
  check "kwin: with no bus to ask on → it opens on the dim alone" \
    "$(jq -r .capture <<<"$l") $(evs '.ev == "backdrop"' | tail -1 | jq -r '"\(.mode) \(.shows)"')" "failed blur dim"
  if [ -n "$l" ] && [ "$took" -gt 0 ] && [ "$took" -lt 1000 ]; then ok "kwin: …in $took ms"; else bad "kwin: …it took ${took} ms"; fi
  sleep 0.7; kshot kdim
  read -r kmean _ <<<"$(ppm row "$T/kdim.ppm" $RY $RX0 $RX1)"
  if [ "$kmean" -lt $((kmean0 * 6 / 10)) ]; then ok "kwin: …dimmed all the same (its mean $kmean0 → $kmean)"; else bad "kwin: the dim alone: its mean $kmean0 → $kmean"; fi
  FIRST=$SWP; SWL1=$SWL
  bash "$ROOT/scripts/liascape" switcher 2>"$T/sw.kagain2.log"
  SWP=$FIRST; SWL=$SWL1; gone >/dev/null
  exec 7>&- 8<&-
  gentle "$DKP"; gentle "$WP"; WP=""; gentle "$DP"
fi

echo "RESULT pass=$PASS fail=$FAIL"
[ "$FAIL" = 0 ]
