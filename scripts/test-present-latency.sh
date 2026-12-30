#!/usr/bin/env bash
# How long after a present the player's picture reaches the screen (src/player/src/screen_latency.rs, the frames
# probe's `screen`), against a second reading of the same frames: the real liascape-player on a private headless Sway,
# through a proxy (scripts/test-fixtures/wl-feedback-proxy.py) that times every commit and the compositor's answer to it.
# - A scene at the refresh (58.823 Hz) waits most of a refresh; the figure is the proxy's and near that refresh.
# - A static picture asks for nothing: no present, no answer; the figure is kept and ages. A new refresh starts it over.
# - Two outputs at 58.823 and 142.857 Hz have each their own figure, with a scene and with one shared 30 fps video;
#   an output turned off and on again starts anew, the other one goes on.
# - Through a proxy that changes the answers: every frame shown 40 ms later; one in three discarded; the presentation
#   clock CLOCK_REALTIME; a clock nobody can read; no wp_presentation at all; no answer ever (bounded, still presenting).
# Headless Sway shows a frame when it commits its output: there is no scanout, no vsync flag and no variable refresh
# rate here (unit tests in screen_latency.rs), and its modes are the ones whose period is a whole ms, as it paces them
# (test-scene-vblank.sh). What a real display adds is only measurable on one: docs/player/modules/wayland.md § Present
# to screen.
# Hermetic: a temp HOME / XDG dirs, its own Sway (WLR_BACKENDS=headless), player socket and proxy, no audio
# (`--ao null`), the fake VRAM probe. Never the desktop's compositor or player. Takes the test lock.
#
# Usage: scripts/test-present-latency.sh [--no-build]   LIASCAPE_PLAYER_BIN=<dir with liascape-player and
#   liascape-scene-worker>: another build (a RED run). LIASCAPE_KEEP_TMP=1 keeps the temp folder.
# Needs (the dev shell has them): cargo, sway, swaymsg, jq, ffmpeg, python3.
# Last line `RESULT pass=N fail=M`, exit 0 = pass.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"
. "$ROOT/scripts/test-lock.sh"
for t in cargo sway swaymsg jq timeout ffmpeg python3; do command -v $t >/dev/null || { echo "missing: $t (run in the dev shell)"; exit 2; }; done
PROXY=$ROOT/scripts/test-fixtures/wl-feedback-proxy.py
python3 -I "$PROXY" --selftest >/dev/null || { echo "ABORT: the proxy reads messages wrong"; exit 2; }
PB=${LIASCAPE_PLAYER_BIN:-$ROOT/src/player/target/debug}
if [ "${1:-}" != "--no-build" ] && [ -z "${LIASCAPE_PLAYER_BIN:-}" ]; then
  cargo build --quiet --manifest-path "$ROOT/src/player/Cargo.toml" --bin liascape-player --bin liascape-scene-worker \
    || { echo "cargo build failed"; exit 2; }
fi
for b in liascape-player liascape-scene-worker; do [ -x "$PB/$b" ] || { echo "not built: $PB/$b"; exit 2; }; done
T=$(lp_tmp_make liascape-pl)   # short: unix socket paths must be < 108 bytes
mkdir -p "$T/bin" "$T/home" "$T/run" "$T/state" "$T/scene"; chmod 700 "$T/run"
# copies: a rebuild mid-run must not change what is under test
cp "$PB/liascape-player" "$PB/liascape-scene-worker" "$T/bin/" || { echo "ABORT: can't copy the player"; exit 2; }
SP=""; PP=""; XP=""; PASS=0; FAIL=0; RUN=0
gentle() { [ -n "$1" ] || return 0; kill -TERM "$1" 2>/dev/null; for _ in $(seq 1 50); do kill -0 "$1" 2>/dev/null || return 0; sleep 0.1; done; kill -KILL "$1" 2>/dev/null; }
cleanup() { rc=$?; trap - EXIT INT TERM HUP; gentle "$PP"; gentle "$XP"; gentle "$SP"; wait 2>/dev/null; lp_tmp_done "$T" liascape-pl- "$rc"; }
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
ok() { PASS=$((PASS + 1)); echo "  ok   $*"; }
bad() { FAIL=$((FAIL + 1)); echo "  FAIL $*"; }
check() { local what=$1; shift; if "$@"; then ok "$what"; else bad "$what"; fi; }

export HOME=$T/home XDG_RUNTIME_DIR=$T/run XDG_STATE_HOME=$T/state XDG_CONFIG_HOME=$T/home/.config XDG_CACHE_HOME=$T/home/.cache XDG_DATA_HOME=$T/home/.local/share
unset WAYLAND_DISPLAY SWAYSOCK DISPLAY HYPRLAND_INSTANCE_SIGNATURE
# the drivers' shader cache too: the caller's __GL_SHADER_DISK_CACHE_PATH is the user's real one
export __GL_SHADER_DISK_CACHE_PATH=$T/nv-shader-cache
export LIASCAPE_PLAYER_SOCKET=$T/run/p.sock LIASCAPE_PLAYER_VRAM_PROBE=none LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES=1

# a synthetic scene (src/player/src/scene/synthetic.rs), a new frame at every refresh, and a 30 fps clip with sound
echo '{"type":"scene","title":"latency","file":"scene.json","preview":"preview.png"}' > "$T/scene/project.json"
head -c 16 /dev/zero > "$T/scene/scene.pkg"
echo '{"pattern":"frame_index","native":[1920,1080]}' > "$T/scene/liascape-synthetic.json"
ffmpeg -nostdin -loglevel error -y -f lavfi -i testsrc2=size=320x180:rate=30 -f lavfi -i sine=frequency=440:sample_rate=48000 \
  -t 4 -c:v libx264 -preset ultrafast -pix_fmt yuv420p -c:a aac "$T/clip.mp4" || { echo "ABORT: ffmpeg can't make the clip"; exit 2; }

SLOW=58.823 SLOW_MS=17 FAST=142.857 FAST_MS=7
# (no position: outputs on top of each other would each show the other's surface)
printf 'output * mode --custom 1920x1080@%sHz\nxwayland disable\n' $SLOW > "$T/sway.cfg"
(export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1; exec sway --unsupported-gpu -c "$T/sway.cfg" > "$T/sway.log" 2>&1) & SP=$!
for _ in $(seq 1 100); do ls "$T"/run/wayland-[0-9] >/dev/null 2>&1 && ls "$T"/run/sway-ipc.*.sock >/dev/null 2>&1 && break; sleep 0.05; done
SWAY_DISPLAY=$(ls "$T"/run/wayland-[0-9] 2>/dev/null | head -1); SWAYSOCK=$(ls "$T"/run/sway-ipc.*.sock 2>/dev/null | head -1); export SWAYSOCK
[ -n "$SWAY_DISPLAY" ] && [ -n "$SWAYSOCK" ] || { echo "ABORT: sway didn't start: $(tail -3 "$T/sway.log")"; exit 2; }
A=$(swaymsg -t get_outputs -r | jq -r '.[0].name')

ctl() { timeout 15 "$T/bin/liascape-player" ctl "$@"; }
mode() { swaymsg "output $1 mode --custom 1920x1080@$2Hz" >/dev/null; }
# the player on Sway through a proxy in mode $1; ends the one before
player() {
  gentle "$PP"; gentle "$XP"; PP=""; XP=""
  RUN=$((RUN + 1)); LOG=$T/answers-$RUN.jsonl; : > "$LOG"
  python3 -I "$PROXY" --listen "$T/run/px$RUN" --upstream "$SWAY_DISPLAY" --log "$LOG" --mode "$1" 2> "$T/proxy-$RUN.log" & XP=$!
  for _ in $(seq 1 100); do [ -S "$T/run/px$RUN" ] && break; sleep 0.05; done
  WAYLAND_DISPLAY=$T/run/px$RUN "$T/bin/liascape-player" serve --clock real --ao null --no-supervise > "$T/player-$RUN.log" 2>&1 & PP=$!
  for _ in $(seq 1 200); do ctl hello >/dev/null 2>&1 && break; sleep 0.1; done
  ctl hello >/dev/null 2>&1 || { echo "ABORT: the player didn't come up: $(tail -3 "$T/player-$RUN.log" "$T/proxy-$RUN.log")"; exit 2; }
}
source_() { ctl create "{\"kind\":\"source\",\"props\":$1}" | jq -r .id; }
show() { # <output> <source>: scenes run at the output's refresh
  { ctl set "{\"path\":\"out:$1.scene_fps\",\"value\":0}" && ctl set "{\"path\":\"lay:$1:main.content\",\"value\":\"$2\"}"; } >/dev/null \
    || { echo "ABORT: can't show $2 on $1"; exit 2; }
}
frames() { ctl probe '{"name":"frames"}' | jq -c --arg o "$1" '.outputs[] | select(.name == $o)'; }
num() { jq -r "$2 // 0" <<<"$1"; }
is() { awk -v a="$1" -v op="$2" -v b="$3" 'BEGIN { exit !(op == "<" ? a < b : op == ">" ? a > b : op == ">=" ? a >= b : a == b) }'; }
# the proxy's median (commit to shown) over the last 64 frames of the $1-th surface asked about (0 = the first)
truth() {
  jq -s --argjson n "$1" '[.[] | select(.surface == $n and .ms != null) | .ms] | .[-64:] | sort | if length < 64 then null else .[31] end' "$LOG"
}
# the figure of output $2 agrees with the proxy's of surface $3; sets S (its `screen`) and MS (its latency)
TOL_MS=1.5
agrees() { # <what> <output> <surface>
  local t f swap; t=$(truth "$3"); f=$(frames "$2"); S=$(jq -c .screen <<<"$f"); MS=$(num "$S" .latency_ms); swap=$(num "$S" .swap_ms)
  echo "  $1: $MS ms after the present ($swap of it the swap), the proxy $t ms after the commit; p95 $(num "$S" .p95_ms), $(num "$S" .count) answers, $(num "$S" .discarded) discarded"
  [ "$t" != null ] && [ "$(num "$S" .count)" = 64 ] || { bad "$1: too few answers ($(num "$S" .count); proxy: $t; screen: $S): proved nothing"; return; }
  if is "$(awk "BEGIN { d = $MS - $swap - $t; print (d < 0 ? -d : d) }")" "<" $TOL_MS; then ok "$1: the figure is the compositor's"
  else bad "$1: the figure is $MS ms ($swap swapping), the proxy's $t ms"; fi
}
near_refresh() { # <what> <period ms>: a frame presented right after a refresh waits for the next one
  is "$MS" ">" "$(awk "BEGIN { print $2 * 0.5 }")" && is "$MS" "<" "$(awk "BEGIN { print $2 * 1.25 }")" \
    && ok "$1: most of a refresh ($2 ms)" || bad "$1: $MS ms, not most of a refresh of $2 ms"
}
SCENE="{\"kind\":\"scene\",\"path\":\"$T/scene\"}"

echo "== one output ($A, $SLOW Hz)"
player pass
ID=$(source_ "$SCENE"); show "$A" "$ID"; sleep 4
agrees "a scene at the refresh" "$A" 0; near_refresh "a scene at the refresh" $SLOW_MS
show "$A" "$(source_ '{"kind":"color","color":[0,0,255]}')"; sleep 1
f0=$(frames "$A"); n0=$(wc -l < "$LOG"); sleep 2.5; f1=$(frames "$A"); n1=$(wc -l < "$LOG")
[ "$(num "$f0" .screen.count)" = 64 ] || bad "a static picture: no figure to keep: proved nothing"
check "a static picture asks for nothing ($n0 answers, $n1 after 2.5 s)" [ "$n0 $(num "$f0" .totals.presents)" = "$n1 $(num "$f1" .totals.presents)" ]
check "its figure is kept ($(num "$f1" .screen.latency_ms) ms, $(num "$f1" .screen.age_ms) ms old)" \
  is "$(num "$f1" ".screen | select(.latency_ms == $(num "$f0" .screen.latency_ms)) | .age_ms")" ">" 2400
mode "$A" $FAST; sleep 1.5; f1=$(frames "$A")
[ "$(num "$f1" .refresh_mhz)" = "$(num "$f0" .refresh_mhz)" ] && bad "the refresh didn't change: proved nothing"
check "a new refresh starts the figure over ($(num "$f1" .screen.count) answers in it)" [ "$(num "$f1" .screen.count)" -lt 10 ]
mode "$A" $SLOW; sleep 1

echo "== two outputs ($SLOW and $FAST Hz)"
swaymsg create_output >/dev/null; sleep 1
B=$(swaymsg -t get_outputs -r | jq -r --arg a "$A" '[.[].name | select(. != $a)][0] // ""')
[ -n "$B" ] || { echo "ABORT: sway made no second output"; exit 2; }
mode "$B" $FAST; sleep 1
show "$A" "$ID"; show "$B" "$ID"; sleep 4
agrees "a scene on $A" "$A" 0; near_refresh "a scene on $A" $SLOW_MS
agrees "the same scene on $B" "$B" 1; near_refresh "the same scene on $B" $FAST_MS
V=$(source_ "{\"kind\":\"video\",\"path\":\"$T/clip.mp4\",\"loop\":true}"); show "$A" "$V"; show "$B" "$V"; sleep 4
agrees "a 30 fps video on $A" "$A" 0
agrees "the same video on $B" "$B" 1
a0=$(num "$(frames "$A")" .screen.presented); b0=$(num "$(frames "$B")" .screen.presented)
swaymsg "output $B disable" >/dev/null; sleep 1
[ -z "$(frames "$B")" ] || bad "$B is still there: proved nothing"
swaymsg "output $B enable" >/dev/null; sleep 1; show "$B" "$V"; sleep 4
b1=$(num "$(frames "$B")" .screen.presented); a1=$(num "$(frames "$A")" .screen.presented)
check "$B back again starts anew ($b0 answers before, $b1 since)" [ "$b1" -gt 0 -a "$b1" -lt "$b0" ]
check "$A went on meanwhile ($a0 answers, then $a1)" [ "$a1" -gt "$a0" ]
agrees "the video on $B, back again" "$B" 2
swaymsg "output $B unplug" >/dev/null

echo "== other answers"
again() { player "$1"; ID=$(source_ "$SCENE"); show "$A" "$ID"; sleep 4; }
again late=40
agrees "frames shown 40 ms later" "$A" 0; check "they read 40 ms later ($MS ms)" is "$MS" ">" $((40 + SLOW_MS / 2))
again discard=3
agrees "one frame in three discarded" "$A" 0; near_refresh "one frame in three discarded" $SLOW_MS
check "the discarded ones are counted" is "$(awk "BEGIN { d = $(num "$S" .discarded); print d / (d + $(num "$S" .presented) + 1) }")" ">" 0.25
again realtime
agrees "times on CLOCK_REALTIME" "$A" 0; near_refresh "times on CLOCK_REALTIME" $SLOW_MS
for m in badclock:4242 hide:wp_presentation; do
  again "${m%%:*}"; f=$(frames "$A"); why=$(num "$f" .screen.unavailable)
  check "${m%%:*}: the figure says why it is missing ($why)" [ "${why/${m#*:}/}" != "$why" ]
  check "${m%%:*}: it presents all the same ($(num "$f" .totals.presents)), and asks for nothing" \
    [ "$(num "$f" .totals.presents)" -gt 100 -a "$(wc -l < "$LOG")" = 0 ]
done
again mute; f=$(frames "$A")
check "no answer ever: $(num "$f" .screen.in_flight) requests wait, no more" [ "$(num "$f" .screen.in_flight)" = 8 ]
# given up 1, 2, 4 s after they were asked, the next at 8: this looks 4-6 s in
lost=$(num "$f" .screen.lost); check "no answer ever: asked again ever more rarely ($lost given up)" [ "$lost" -ge 1 -a "$lost" -le 4 ]
check "no answer ever: it presents all the same ($(num "$f" .totals.presents)), with no figure" \
  [ "$(num "$f" .totals.presents)" -gt 100 -a "$(num "$f" .screen.count)" = 0 ]
echo "RESULT pass=$PASS fail=$FAIL"
[ "$FAIL" = 0 ]
