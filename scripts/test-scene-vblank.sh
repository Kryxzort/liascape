#!/usr/bin/env bash
# End-to-end check that a scene at the refresh (or half of it) never beats against the vblank on a fractional refresh
# (src/player/src/vsync.rs): the real liascape-player on a private headless Sway output at 58.823 Hz (refresh_hz 59),
# then 142.857 Hz (143), playing a synthetic scene (no LWE, no assets) with scene_fps 0 (= the refresh). Headless Sway
# reports a fractional mode but paces whole-millisecond frames (59.94 Hz runs at 62.5), so the modes are the ones whose
# period is a whole ms (17, 7): there its vblank is the mode. The frames probe counts, per output, scene frames
# presented new / repeated / never shown and the gaps between frame callbacks in refreshes; each case resets it, plays
# LIASCAPE_VBLANK_SECONDS (default 60) and judges every present a new frame (no repeat, none never shown) and every
# callback one refresh apart. A divisor rate (half the refresh) isn't judged here: its output idles between frames, and
# headless Sway's frame timer starts at each commit, so an idle output has no vblank grid of its own to lock to
# (`tests/scene.rs::a_scene_at_the_refresh_never_beats_against_the_vblank` covers it on an emulated one).
# Hermetic: a temp HOME / XDG dirs, its own Sway (WLR_BACKENDS=headless) and player socket, no audio (`--ao null`),
# the fake VRAM probe. Never the desktop's compositor or player. Takes the test lock.
#
# Usage: scripts/test-scene-vblank.sh [--no-build]   LIASCAPE_PLAYER_BIN=<dir with liascape-player and
#   liascape-scene-worker>: another build (a RED run). LIASCAPE_KEEP_TMP=1 keeps the temp folder.
# Needs (the dev shell has them): cargo, sway, swaymsg, jq.
# Last line `RESULT pass=N fail=M`, exit 0 = pass.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"
. "$ROOT/scripts/test-lock.sh"
for t in cargo sway swaymsg jq timeout; do command -v $t >/dev/null || { echo "missing: $t (run in the dev shell)"; exit 2; }; done
SECS=${LIASCAPE_VBLANK_SECONDS:-60}
PB=${LIASCAPE_PLAYER_BIN:-$ROOT/src/player/target/debug}
if [ "${1:-}" != "--no-build" ] && [ -z "${LIASCAPE_PLAYER_BIN:-}" ]; then
  cargo build --quiet --manifest-path "$ROOT/src/player/Cargo.toml" --bin liascape-player --bin liascape-scene-worker \
    || { echo "cargo build failed"; exit 2; }
fi
for b in liascape-player liascape-scene-worker; do [ -x "$PB/$b" ] || { echo "not built: $PB/$b"; exit 2; }; done
T=$(lp_tmp_make liascape-vb)   # short: unix socket paths must be < 108 bytes
mkdir -p "$T/bin" "$T/home" "$T/run" "$T/state" "$T/scene"; chmod 700 "$T/run"
# copies: a rebuild mid-run must not change what is under test
cp "$PB/liascape-player" "$PB/liascape-scene-worker" "$T/bin/" || { echo "ABORT: can't copy the player"; exit 2; }
SP=""; PP=""; PASS=0; FAIL=0
gentle() { [ -n "$1" ] || return 0; kill -TERM "$1" 2>/dev/null; for _ in $(seq 1 50); do kill -0 "$1" 2>/dev/null || return 0; sleep 0.1; done; kill -KILL "$1" 2>/dev/null; }
cleanup() { rc=$?; trap - EXIT INT TERM HUP; gentle "$PP"; gentle "$SP"; wait 2>/dev/null; lp_tmp_done "$T" /tmp/liascape-vb- "$rc"; }
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
ok() { PASS=$((PASS + 1)); echo "  ok   $*"; }
bad() { FAIL=$((FAIL + 1)); echo "  FAIL $*"; }

export HOME=$T/home XDG_RUNTIME_DIR=$T/run XDG_STATE_HOME=$T/state XDG_CONFIG_HOME=$T/home/.config XDG_CACHE_HOME=$T/home/.cache
unset WAYLAND_DISPLAY SWAYSOCK DISPLAY HYPRLAND_INSTANCE_SIGNATURE
# the drivers' shader cache too: the caller's __GL_SHADER_DISK_CACHE_PATH is the user's real one
export __GL_SHADER_DISK_CACHE_PATH=$T/nv-shader-cache
export LIASCAPE_PLAYER_SOCKET=$T/run/p.sock LIASCAPE_PLAYER_VRAM_PROBE=none LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES=1

# a synthetic scene: the frame index drawn into every frame (src/player/src/scene/synthetic.rs)
echo '{"type":"scene","title":"vblank","file":"scene.json","preview":"preview.png"}' > "$T/scene/project.json"
head -c 16 /dev/zero > "$T/scene/scene.pkg"
echo '{"pattern":"frame_index","native":[1920,1080]}' > "$T/scene/liascape-synthetic.json"

printf 'output * mode --custom 1920x1080@58.823Hz position 0 0\nxwayland disable\n' > "$T/sway.cfg"
(export WLR_BACKENDS=headless WLR_LIBINPUT_NO_DEVICES=1; exec sway --unsupported-gpu -c "$T/sway.cfg" > "$T/sway.log" 2>&1) & SP=$!
for _ in $(seq 1 100); do ls "$T"/run/wayland-[0-9] >/dev/null 2>&1 && ls "$T"/run/sway-ipc.*.sock >/dev/null 2>&1 && break; sleep 0.05; done
WAYLAND_DISPLAY=$(basename "$(ls "$T"/run/wayland-[0-9] 2>/dev/null | head -1)"); SWAYSOCK=$(ls "$T"/run/sway-ipc.*.sock 2>/dev/null | head -1)
export WAYLAND_DISPLAY SWAYSOCK
[ -n "$WAYLAND_DISPLAY" ] && [ -n "$SWAYSOCK" ] || { echo "ABORT: sway didn't start: $(tail -3 "$T/sway.log")"; exit 2; }
OUT=$(swaymsg -t get_outputs -r | jq -r '.[0].name')

"$T/bin/liascape-player" serve --clock real --ao null --no-supervise > "$T/player.log" 2>&1 & PP=$!
ctl() { timeout 15 "$T/bin/liascape-player" ctl "$@"; }
for _ in $(seq 1 200); do ctl hello >/dev/null 2>&1 && break; sleep 0.1; done
ctl hello >/dev/null 2>&1 || { echo "ABORT: the player didn't come up: $(tail -3 "$T/player.log")"; exit 2; }
ID=$(ctl create "{\"kind\":\"source\",\"props\":{\"kind\":\"scene\",\"path\":\"$T/scene\"}}" | jq -r .id)
ctl set "{\"path\":\"lay:$OUT:main.content\",\"value\":\"$ID\"}" >/dev/null || { echo "ABORT: can't show the scene"; exit 2; }

# one case: the output's mode, scene_fps, then $SECS of play judged from the frames probe
run() { # <mHz> <scene_fps> <expected callback gap in refreshes>
  local mhz=$1 fps=$2 gap=$3
  swaymsg "output $OUT mode --custom 1920x1080@$(awk "BEGIN{printf \"%.3f\", $mhz/1000}")Hz" >/dev/null
  ctl set "{\"path\":\"out:$OUT.scene_fps\",\"value\":$fps}" >/dev/null
  sleep 3   # the new mode and rate settle (a lock is taken at the first callbacks)
  local real; real=$(swaymsg -t get_outputs -r | jq -r '.[0].current_mode.refresh')
  ctl probe '{"name":"frames","args":{"reset":true}}' >/dev/null
  sleep "$SECS"
  local f; f=$(ctl probe '{"name":"frames"}' | jq -c --arg o "$OUT" '.outputs[] | select(.name == $o)')
  local t; t=$(jq -c .totals <<<"$f")
  local new rep skip gaps
  new=$(jq .scene_new <<<"$t"); rep=$(jq .scene_repeats <<<"$t"); skip=$(jq .scene_skipped <<<"$t"); gaps=$(jq -c .callback_gaps <<<"$t")
  local name="$(awk "BEGIN{printf \"%.2f\", $mhz/1000}") Hz (sway: $real mHz), scene_fps $fps"
  echo "  $name: ${SECS}s, $new new, $rep repeated, $skip never shown, callback gaps 1/2/3/4+ refreshes $gaps"
  local off; off=$(jq --argjson g "$gap" '[to_entries[] | select(.key != ($g - 1)) | .value] | add' <<<"$gaps")
  local on; on=$(jq --argjson g "$gap" '.[$g - 1]' <<<"$gaps")
  local real_mhz=$((1000000000 / (1000000 / mhz * 1000)))   # what headless Sway paces at: whole-ms periods
  [ $((real_mhz - mhz)) -le 10 ] && [ $((mhz - real_mhz)) -le 10 ] \
    || { bad "$name: headless Sway paces at $real_mhz mHz, not the mode: proved nothing"; return; }
  if [ "$on" -lt $((SECS * mhz / 1000 / gap / 2)) ]; then
    bad "$name: only $on callbacks $gap refresh(es) apart over ${SECS}s: proved nothing"
    return
  fi
  if [ "$gap" = 1 ]; then
    [ "$rep" = 0 ] && [ "$skip" = 0 ] && [ "$off" = 0 ] && ok "$name: a new frame at every refresh" \
      || bad "$name: beats against the vblank ($rep repeated, $skip never shown, $off callbacks off one refresh)"
  else
    [ "$skip" = 0 ] && [ "$off" = 0 ] && ok "$name: a new frame every $gap refreshes" \
      || bad "$name: beats against the vblank ($skip never shown, $off callbacks off $gap refreshes)"
  fi
}
echo "== scene at the refresh on a fractional refresh (headless Sway output $OUT)"
run 58823 0 1
run 142857 0 1
echo "RESULT pass=$PASS fail=$FAIL"
[ "$FAIL" = 0 ]
