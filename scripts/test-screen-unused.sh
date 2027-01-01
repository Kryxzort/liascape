#!/usr/bin/env bash
# "Don't use this screen" on a real Wayland compositor (`set out:<c>.enabled false`, src/player/src/wl.rs `set_shown`):
# the real liascape-player on a private headless Sway with three outputs, judged by Sway's own picture of each (grim)
# and the layer surfaces the player asked it for. Out of use, the compositor's background (magenta) shows and the
# player has no surface there; back in use, the screen shows what its group shows. Around it: a video shared with the
# other screen (it keeps its frames, position and gain), many toggles at once and in a row, a held mouse button, a
# layer set meanwhile, off in a transition, while paused and while a scene loads, unplugged and replugged, the last
# screen in use, a crash restore. And a screen in use that gets another scale or place, and what a screen unplugged and
# back shows with no app to put it right: its fit (a restart in between too), its own playlist, its own wallpaper when
# both screens slept.
# Hermetic: a temp HOME / XDG dirs, its own Sway (WLR_BACKENDS=headless) and player socket, no audio (`--ao null`), the
# fake VRAM probe, synthetic scenes (no LWE, no assets). Never the desktop's compositor or player. Takes the test lock.
#
# Usage: scripts/test-screen-unused.sh [--no-build]   LIASCAPE_PLAYER_BIN=<dir with liascape-player and
#   liascape-scene-worker>: another build (a RED run). LIASCAPE_KEEP_TMP=1 keeps the temp folder.
#   A failure keeps the player's event log (state/liascape/liascape-player/events.jsonl) and its Wayland log.
# Needs (the dev shell has them): cargo, sway (with swaybg), swaymsg, grim, ffmpeg, jq, python3.
# Last line `RESULT pass=N fail=M`, exit 0 = pass.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"
. "$ROOT/scripts/test-lock.sh"
for t in cargo sway swaymsg grim ffmpeg jq python3 timeout; do command -v $t >/dev/null || { echo "missing: $t (run in the dev shell)"; exit 2; }; done
PB=${LIASCAPE_PLAYER_BIN:-$ROOT/src/player/target/debug}
if [ "${1:-}" != "--no-build" ] && [ -z "${LIASCAPE_PLAYER_BIN:-}" ]; then
  cargo build --quiet --manifest-path "$ROOT/src/player/Cargo.toml" --bin liascape-player --bin liascape-scene-worker \
    || { echo "cargo build failed"; exit 2; }
fi
for b in liascape-player liascape-scene-worker; do [ -x "$PB/$b" ] || { echo "not built: $PB/$b"; exit 2; }; done
T=$(lp_tmp_make liascape-su)   # short: unix socket paths must be < 108 bytes
mkdir -p "$T/bin" "$T/home" "$T/run" "$T/state" "$T/pad" "$T/slow" "$T/slower"; chmod 700 "$T/run"
# copies: a rebuild mid-run must not change what is under test
cp "$PB/liascape-player" "$PB/liascape-scene-worker" "$T/bin/" || { echo "ABORT: can't copy the player"; exit 2; }
SP=""; PP=""; MP=""; PASS=0; FAIL=0
gentle() { [ -n "$1" ] || return 0; kill -TERM "$1" 2>/dev/null; for _ in $(seq 1 50); do kill -0 "$1" 2>/dev/null || return 0; sleep 0.1; done; kill -KILL "$1" 2>/dev/null; }
cleanup() { rc=$?; trap - EXIT INT TERM HUP; gentle "$MP"; gentle "$PP"; gentle "$SP"; wait 2>/dev/null
  [ -z "$SP" ] || ! kill -0 "$SP" 2>/dev/null || { echo "LEFT RUNNING: sway $SP"; rc=1; }
  lp_tmp_done "$T" liascape-su- "$rc"; exit "$rc"; }
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
ok() { PASS=$((PASS + 1)); echo "  ok   $*"; }
bad() { FAIL=$((FAIL + 1)); echo "  FAIL $*"; }
check() { [ "$2" = "$3" ] && ok "$1" || bad "$1: $2, want $3"; }

export HOME=$T/home XDG_RUNTIME_DIR=$T/run XDG_STATE_HOME=$T/state XDG_CONFIG_HOME=$T/home/.config XDG_CACHE_HOME=$T/home/.cache XDG_DATA_HOME=$T/home/.local/share
unset WAYLAND_DISPLAY SWAYSOCK DISPLAY HYPRLAND_INSTANCE_SIGNATURE PULSE_SERVER PIPEWIRE_REMOTE
export DBUS_SESSION_BUS_ADDRESS=unix:path=$T/no-bus
# the drivers' shader cache too: the caller's __GL_SHADER_DISK_CACHE_PATH is the user's real one
export __GL_SHADER_DISK_CACHE_PATH=$T/nv-shader-cache
export LIASCAPE_PLAYER_SOCKET=$T/run/p.sock LIASCAPE_PLAYER_VRAM_PROBE=none LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES=1
# the pointer from the player's own surfaces, as on a compositor that offers no other
export LIASCAPE_PLAYER_POINTER_SOURCE=surface
export LIASCAPE_TRANSITIONS_DIR=$ROOT/transitions

for c in green blue; do
  ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=$([ $c = green ] && echo 0x00ff00 || echo 0x0000ff):size=640x360:rate=30" \
    -f lavfi -i "sine=frequency=440" -t 60 -c:v libx264 -preset ultrafast -pix_fmt yuv420p -c:a aac "$T/$c.mp4" \
    || { echo "ABORT: ffmpeg can't make the clips"; exit 2; }
done
# pictures, not clips, where a colour or an edge is measured: RGB all the way, so every channel is 0 or 255 on the screen
still() { # <name> <0xrrggbb> <WxH>
  ffmpeg -nostdin -loglevel error -y -f lavfi -i "color=c=$2:size=$3,format=rgb24" -frames:v 1 "$T/$1.png" \
    || { echo "ABORT: ffmpeg can't make the pictures"; exit 2; }
}
still square 0x00ff00 360x360
still green 0x00ff00 640x360; still yellow 0xffff00 640x360; still blue 0x0000ff 640x360; still cyan 0x00ffff 640x360
scene() { # <dir> <load ms> <r,g,b>: a synthetic scene of one colour (src/player/src/scene/synthetic.rs)
  echo '{"type":"scene","title":"unused","file":"scene.json","preview":"preview.png"}' > "$T/$1/project.json"
  head -c 16 /dev/zero > "$T/$1/scene.pkg"
  echo "{\"pattern\":\"solid\",\"rgb\":[$3],\"native\":[640,360],\"load_ms\":$2}" > "$T/$1/liascape-synthetic.json"
}
scene pad 0 255,255,255
scene slow 3000 255,255,0
scene slower 4000 0,255,255

A=HEADLESS-1; B=HEADLESS-2; C=HEADLESS-3   # $C stays out of use
cat > "$T/sway.cfg" <<EOF
output $A mode --custom 640x360@60Hz position 0 0
output $B mode --custom 640x360@60Hz position 640 0
output $C mode --custom 640x360@60Hz position 1280 0
output * bg #ff00ff solid_color
default_border none
xwayland disable
EOF
(export WLR_BACKENDS=headless WLR_HEADLESS_OUTPUTS=3 WLR_LIBINPUT_NO_DEVICES=1; exec sway --unsupported-gpu -c "$T/sway.cfg" > "$T/sway.log" 2>&1) & SP=$!
for _ in $(seq 1 100); do ls "$T"/run/wayland-[0-9] >/dev/null 2>&1 && ls "$T"/run/sway-ipc.*.sock >/dev/null 2>&1 && break; sleep 0.05; done
WAYLAND_DISPLAY=$(basename "$(ls "$T"/run/wayland-[0-9] 2>/dev/null | head -1)"); SWAYSOCK=$(ls "$T"/run/sway-ipc.*.sock 2>/dev/null | head -1)
export WAYLAND_DISPLAY SWAYSOCK
[ -n "$WAYLAND_DISPLAY" ] && [ -n "$SWAYSOCK" ] || { echo "ABORT: sway didn't start: $(tail -3 "$T/sway.log")"; exit 2; }
# Sway's own pid, from its socket's name: nixpkgs' wrapper may put a dbus-run-session in front, whose end leaves Sway running
SP=${SWAYSOCK%.sock}; SP=${SP##*.}

# the colour Sway shows on an output: a name when all of nine points across it are that colour, else the points
shown() {
  grim -o "$1" -t ppm "$T/shot.ppm" 2>/dev/null || { echo "no picture"; return; }
  python3 -I - "$T/shot.ppm" <<'PY'
import re, sys
d = open(sys.argv[1], "rb").read()
m = re.match(rb"P6\s+(\d+)\s+(\d+)\s+255\s", d)
w, h = int(m[1]), int(m[2])
at = lambda x, y: tuple(d[m.end() + 3 * (y * w + x):][:3])
pts = [at(x, y) for x in (4, w // 2, w - 5) for y in (4, h // 2, h - 5)]
names = {"background": (255, 0, 255), "green": (0, 255, 0), "blue": (0, 0, 255), "yellow": (255, 255, 0),
         "cyan": (0, 255, 255), "black": (0, 0, 0), "white": (255, 255, 255)}
hit = [n for n, c in names.items() if all(abs(a - b) <= 40 for p in pts for a, b in zip(p, c))]
print(hit[0] if hit else f"mixed {sorted(set(pts))}")
PY
}
# wait (at most $3 s, default 8) for output $1 to show $2; prints what it shows at the end
wait_shown() { local s="" end=$((SECONDS + ${3:-8})); while :; do s=$(shown "$1"); [ "$s" = "$2" ] && break; [ $SECONDS -ge $end ] && break; sleep 0.1; done; echo "$s"; }
sees() { check "$1" "$(wait_shown "$2" "$3" "${4:-8}")" "$3"; }   # <name> <output> <colour> [s]
stays() { # <name> <output> <colour>: for 1.5 s, every picture
  local s i; for i in 1 2 3 4 5 6 7 8 9 10; do s=$(shown "$2"); [ "$s" = "$3" ] || { bad "$1: $s, want $3 all along"; return; }; sleep 0.15; done; ok "$1"; }
# How the green 360x360 picture lies on the 640x360 output $1, measured on three rows. Under `fit` its scale is
# min(640/360, 360/360) = 1: columns 140 to 499, 140 px of black on each side; under `fill` it covers all 640. An edge may
# be 1 px off; a channel up to 40 (of the 255 between any two colours here). Else the measured widths.
framed() {
  grim -o "$1" -t ppm "$T/shot.ppm" 2>/dev/null || { echo "no picture"; return; }
  python3 -I - "$T/shot.ppm" <<'PY'
import re, sys
d = open(sys.argv[1], "rb").read()
m = re.match(rb"P6\s+(\d+)\s+(\d+)\s+255\s", d)
w, h = int(m[1]), int(m[2])
near = lambda c, want: all(abs(a - b) <= 40 for a, b in zip(c, want))
rows = []
for y in (4, h // 2, h - 5):
    row = [tuple(d[m.end() + 3 * (y * w + x):][:3]) for x in range(w)]
    kind = "".join("g" if near(c, (0, 255, 0)) else "k" if near(c, (0, 0, 0)) else "?" for c in row)
    runs = [(r[0][0], len(r[0])) for r in re.finditer(r"g+|k+|\?+", kind)]
    ends = kind.find("g"), kind.rfind("g")
    good = w == 640 and re.fullmatch(r"k+\??g+\??k+", kind) and abs(ends[0] - 140) <= 1 and abs(ends[1] - 499) <= 1
    says = {"g": "green", "k": "black", "?": "other"}
    odd = next((f" ({row[x]} at x={x})" for x in range(w) if kind[x] == "?"), "")
    rows.append("between its bars" if good else f"y={y}: " + ", ".join(f"{says[k]} {n} px" for k, n in runs[:8]) + odd)
print(rows[0] if len(set(rows)) == 1 and rows[0] == "between its bars" else "; ".join(rows))
PY
}
barred() { # <name> <output> [s]: the square with its bars, and still so 1 s later
  local s="" end=$((SECONDS + ${3:-8}))
  while :; do s=$(framed "$2"); [ "$s" = "between its bars" ] && break; [ $SECONDS -ge $end ] && break; sleep 0.1; done
  [ "$s" != "between its bars" ] || { sleep 1; s=$(framed "$2"); }
  check "$1" "$s" "between its bars"
}
# the layers of the surfaces the player has on output $1 now, from what it told the compositor since it started
# (WAYLAND_DEBUG: libwayland's own log of its requests; Sway lists no layer surfaces). Never a bare `[]` unless the log
# names the output and shows a surface made in this run: anything else is "blind: …", which no check expects.
surfaces() {
  python3 -I - "$T/wayland.log" "$1" <<'PY'
import re, sys
want, names, live, made = sys.argv[2], {}, {}, 0
for line in open(sys.argv[1], errors="replace"):
    if m := re.search(r"wl_output[@#](\d+)\.name\(\"([^\"]+)\"\)", line):
        names[m[1]] = m[2]
    elif m := re.search(r"get_layer_surface\(new id zwlr_layer_surface_v1[@#](\d+), wl_surface[@#]\d+, wl_output[@#](\d+), (\d+), \"liascape-player\"\)", line):
        live[m[1]] = [names.get(m[2]), int(m[3])]
        made += 1
    elif m := re.search(r"zwlr_layer_surface_v1[@#](\d+)\.set_layer\((\d+)\)", line):
        live[m[1]][1] = int(m[2])
    elif m := re.search(r"zwlr_layer_surface_v1[@#](\d+)\.destroy\(", line):
        del live[m[1]]
if want not in names.values() or not made or None in (o for o, _ in live.values()):
    print(f"blind: outputs {sorted(set(names.values()))}, {made} surfaces made")
else:
    layers = ["background", "bottom", "top", "overlay"]
    print("[" + ",".join(f'"{layers[l]}"' for o, l in live.values() if o == want) + "]")
PY
}

ctl() { timeout 15 "$T/bin/liascape-player" ctl "$@"; }
put() { ctl set "{\"path\":\"$1\",\"value\":$2}" >/dev/null; }
use() { put "out:$1.enabled" "$2" || bad "set out:$1.enabled $2 was refused"; }
get() { ctl get "{\"path\":\"$1\"}" | jq -c .value; }
play() { ctl transition "{\"outputs\":\"$1\",\"to\":$2,\"effect_id\":\"fade\",\"duration_ms\":$3}" >/dev/null || bad "the switch on $1 was refused"; }
clip() { echo "{\"path\":\"$T/$1.mp4\",\"loop\":true}"; }
moving() { ctl state | jq '.transitions | length'; }
wait_for() { local _; for _ in $(seq 1 $(( ${2:-8} * 10 ))); do eval "$1" && return 0; sleep 0.1; done; return 1; }   # <condition> [s]
has() { [ "$(ctl state | jq --arg o "$1" '[.outputs[] | select(.name == $o)] | length')" = "$2" ]; }   # <output> <0|1>
# A real unplug and replug: the player's own `output.removed` / `output.added` for it, not only Sway's word. (Sway's
# `output … unplug` can't stand in: `create_output` makes a new name, never the same connector again.)
last_event() { ctl logs '{"kind_prefix":"output.","limit":10000}' | jq --arg k "$1" --arg o "out:$2" '[.events[] | select(.kind == $k and .output == $o) | .t_mono_ms] | last // 0'; }
unplug() { # <output>
  local t; t=$(last_event output.removed "$1"); swaymsg output "$1" disable >/dev/null
  wait_for "has $1 0" && [ "$(last_event output.removed "$1")" != "$t" ] || bad "$1 never went (no output.removed): proves nothing"
}
plug() { # <output>
  local t; t=$(last_event output.added "$1"); swaymsg output "$1" enable >/dev/null
  wait_for "has $1 1" && [ "$(last_event output.added "$1")" != "$t" ] || bad "$1 never came back (no output.added): proves nothing"
}
start() { # [args…]: the player, up
  WAYLAND_DEBUG=client "$T/bin/liascape-player" serve --clock real --ao null --no-supervise "$@" >> "$T/player.log" 2> "$T/wayland.log" & PP=$!
  wait_for 'ctl hello >/dev/null 2>&1' 20 || { echo "ABORT: the player didn't come up: $(grep -v "^\[" "$T/wayland.log" | tail -3)"; exit 2; }
}
no_trouble() { # <name>: nothing the Wayland side or a present warned about, no hole composed
  kill -0 "$PP" 2>/dev/null || { bad "$1: the player is gone: $(grep -v "^\[" "$T/wayland.log" | tail -3)"; return; }
  check "$1" "$(ctl logs '{"min_level":"warn","limit":500}' | jq -c '[.events[] | select(.kind | test("^(wl|output|compose|loop)\\.")) | {kind, output, missing, error, t_mono_ms}]')" '[]'
}

echo "== the test's own eyes"
for o in $A $B; do sees "$o shows the compositor's background before the player" $o background 10; done
[ "$FAIL" = 0 ] || { echo "ABORT: no background to tell from a wallpaper: $(tail -3 "$T/sway.log")"; exit 2; }
start
use $C false
mkfifo "$T/ptr.in" "$T/ptr.out"
python3 -I "$ROOT/scripts/test-fixtures/wl-pointer.py" 1920 360 < "$T/ptr.in" > "$T/ptr.out" 2>"$T/ptr.log" & MP=$!
exec 7>"$T/ptr.in" 8<"$T/ptr.out"
read -r -t 5 r <&8 || r=""; [ "$r" = ready ] || bad "no virtual pointer: $(cat "$T/ptr.log")"
ptr() { echo "$*" >&7; local r; read -r -t 5 r <&8; [ "$r" = ok ] || bad "the pointer: $* → $r"; }

echo "== off and on, a video shared with the other screen"
SRC=$(ctl create "{\"kind\":\"source\",\"props\":$(clip green)}" | jq -r .id)
# set on a layer by hand it shows at once, ready or not (a switch waits by itself): a hole of the test's own making
wait_for '[ "$(get "$SRC.ready")" = true ]' || bad "the video never got ready"
for o in $A $B; do put "lay:$o:main.content" "\"$SRC\""; done
sees "$A plays the video" $A green; sees "$B plays the video" $B green
check "$B has the player's surface" "$(surfaces $B)" '["background"]'
loops() { ctl probe '{"name":"loop"}' | jq .iterations; }
source_is() { ctl probe '{"name":"sources"}' | jq -c '[.sources[]? // .[]? | objects | select(has("time_pos")) | [.id, .effective_paused, (.gain_effective_db * 10 | round)]]'; }
n0=$(loops); sleep 2; ON=$(($(loops) - n0))
WAS=$(source_is)
[ "$(jq length <<<"$WAS")" = 1 ] || bad "one shared source expected, got $WAS: proves nothing"
frames() { ctl probe '{"name":"frames"}' | jq -c --arg o $A '.outputs[] | select(.name == $o) | [.totals.presents, (.all.max_ms // 9999 | round)]'; }
N0=$(frames | jq '.[0]')
P0=$(get "$SRC.time_pos"); W0=$(date +%s%3N)
use $B false
sees "$B out of use shows the compositor's background" $B background
check "the player has no surface there" "$(surfaces $B)" '[]'
check "its layer is empty" "$(get "lay:$B:main.content")" '""'
check "the shared video plays on, as loud" "$(source_is)" "$WAS"
# a spinning loop turns tens of thousands of times: the bound is far from both
n0=$(loops); sleep 2; OFF=$(($(loops) - n0))
[ "$ON" -gt 0 ] && [ "$OFF" -le $((ON * 3 + 1000)) ] && ok "no busy loop while it is off ($OFF loop turns in 2 s, $ON with both)" \
  || bad "the loop turns $OFF times in 2 s with $B off, $ON with both in use"
use $B true
sees "$B back in use shows the video again" $B green
# A stutter the switch makes comes every time, one of a busy machine doesn't: one clean round of three will do. Longest
# gap over the last 2 s (the probe's window), a frame being due every 33 ms.
for _ in 1 2 3; do
  ctl probe '{"name":"frames","args":{"reset":true}}' >/dev/null
  use $B false; sleep 0.8; use $B true; sleep 0.8; GAP=$(frames | jq '.[1]')
  [ "$GAP" -le 200 ] && break
done
[ "$GAP" -le 200 ] && ok "$A doesn't stutter at the switches (longest gap $GAP ms)" || bad "$A stuttered at the switches, three times of three (last: a gap of $GAP ms)"
check "with one new surface" "$(surfaces $B)" '["background"]'
check "the same source, as loud" "$(source_is)" "$WAS"
P1=$(get "$SRC.time_pos"); W1=$(date +%s%3N)
N=$(($(frames | jq '.[0]') - N0))
[ "$N" -ge $(((W1 - W0) * 10 / 1000)) ] && ok "$A went on drawing its video ($N in $((W1 - W0)) ms)" || bad "$A drew only $N frames in $((W1 - W0)) ms"
awk -v a="$P0" -v b="$P1" -v ms=$((W1 - W0)) 'BEGIN{d = b - a; if (d < 0) d += 60; d -= ms / 1000; exit !(d > -1 && d < 1)}' \
  && ok "the video kept its clock across both" || bad "the video went from $P0 to $P1 s in $((W1 - W0)) ms"

echo "== many toggles"
# in one write: one loop turn takes them all, the surface buried and asked for again before `process` runs
python3 -I - "$LIASCAPE_PLAYER_SOCKET" "$B" <<'PY' && ok "40 toggles in one write are answered" || bad "40 toggles in one write"
import json, socket, sys
s = socket.socket(socket.AF_UNIX); s.settimeout(10); s.connect(sys.argv[1])
s.sendall("".join(json.dumps({"id": i, "cmd": "set", "args": {"path": f"out:{sys.argv[2]}.enabled", "value": i % 2 == 0}}) + "\n"
                  for i in range(1, 41)).encode())
f = s.makefile(); sys.exit(0 if all(json.loads(f.readline()).get("id") == i for i in range(1, 41)) else 1)
PY
sees "$B, ending in use, shows the video" $B green
check "with one surface" "$(surfaces $B)" '["background"]'
for i in $(seq 1 15); do use $B "$([ $((i % 2)) = 1 ] && echo false || echo true)"; sleep "0.0$((i % 5))"; done
sees "15 toggles in a row, ending out of use: the background" $B background
stays "and it stays" $B background
check "no surface left behind" "$(surfaces $B)" '[]'

echo "== a layer set while out of use"
put "out:$B.layer" '"bottom"'; sleep 0.3
check "makes no surface" "$(surfaces $B)" '[]'
use $B true
sees "back in use" $B green
check "on the layer set meanwhile" "$(surfaces $B)" '["bottom"]'
put "out:$B.layer" '"background"'

echo "== a held button"
# One scene on both screens, the pointer on $B: with $B gone the scene, still on $A, must see the button up. $C, never in
# use, lies past $B: when $B is unplugged Sway moves the pointer there, not onto $A, where a move would let it go anyway.
play 'out:*' "{\"kind\":\"scene\",\"path\":\"$T/pad\"}" 300
sees "one scene on $A" $A white; sees "and on $B" $B white
wait_for '[ "$(moving)" = 0 ]' || bad "the switch never ended"
SC=$(get "lay:$A:main.content")
button() { ctl state | jq --argjson id "$SC" '.workers[] | select(.id == $id) | .pointer[2] // 0 | floor'; }
is_button() { [ "$(button)" = "$1" ]; }
hold() { # press on $B's right edge, seen by the scene
  ptr move 1200 180; ptr move 1270 180; ptr press
  wait_for 'is_button 1' 5 || bad "the press on $B never reached the scene ($(button)): proves nothing"
}
let_go() { # <name>
  wait_for 'is_button 0' 3 && ok "$1" || bad "$1: the scene still sees the button ($(button))"
  check "and the scene still shows on $A" "$(get "lay:$A:main.content")" "$SC"
}
hold; use $B false
let_go "$B out of use lets it go for the scene on $A"
ptr release; use $B true; sees "$B is back" $B white
hold; swaymsg output $B disable >/dev/null; wait_for "has $B 0" || bad "$B never went: proves nothing"
let_go "$B unplugged lets it go for the scene on $A"
ptr release; swaymsg output $B enable >/dev/null; wait_for "has $B 1" || bad "$B never came back"
sees "$B replugged shows the scene" $B white
play 'out:*' "$(clip green)" 300; sees "a video on both again" $B green

echo "== during a transition"
play 'out:*' "$(clip blue)" 4000; sleep 1
[ "$(moving)" -gt 0 ] || bad "no transition was running: proves nothing"
use $B false
sees "$B off mid-fade shows the background at once" $B background 2
[ "$(moving)" -gt 0 ] || bad "the fade was over before $B was off: proves nothing"
use $B true
sees "back in the same fade, $B ends on the new video" $B blue; sees "$A too" $A blue
play 'out:*' "$(clip green)" 1500; sleep 0.5; use $B false
sees "off for the rest of a fade: $A ends on its video" $A green
sees "$B shows the background" $B background
use $B true; sees "then the new video" $B green

echo "== while paused"
put player.paused true; sleep 0.5
use $B false; sees "$B off shows the background" $B background
use $B true; sees "$B back shows the paused picture" $B green
put player.paused false

echo "== while its scene loads"
play "out:$B" "{\"kind\":\"scene\",\"path\":\"$T/slower\"}" 300
wait_for '[ "$(ctl state | jq ".workers | length")" -gt 0 ]' 3 && [ "$(moving)" -gt 0 ] || bad "no scene was loading: proves nothing"
use $B false
sees "$B off shows the background" $B background
wait_for '[ "$(ctl state | jq ".workers | length")" = 0 ]' 10 && ok "the scene only it wanted goes" || bad "a scene nobody shows still has its worker"
use $B true; sees "$B back shows what $A shows" $B green
play 'out:*' "{\"kind\":\"scene\",\"path\":\"$T/slow\"}" 300; sleep 0.5
[ "$(moving)" -gt 0 ] || bad "the scene was already up: proves nothing"
use $B false
sees "a scene for both: $A gets it" $A yellow 15
sees "$B shows the background" $B background
use $B true; sees "then the scene" $B yellow

echo "== unplugged while out of use"
use $B false; sees "$B is off" $B background
swaymsg output $B disable >/dev/null; wait_for "has $B 0" || bad "$B never went: proves nothing"
swaymsg output $B enable >/dev/null; wait_for "has $B 1" || bad "$B never came back"
sees "$B replugged is still out of use" $B background
stays "and stays so" $B background
check "with no surface" "$(surfaces $B)" '[]'
use $B true; sees "back in use it shows the scene" $B yellow

echo "== the last screen in use"
play 'out:*' "$(clip green)" 300; sees "a video on both" $B green
use $B false; sees "$B is off" $B background
ctl set "{\"path\":\"out:$A.enabled\",\"value\":false}" >/dev/null 2>&1 && bad "$A, the last one, went out of use" || ok "$A, the last one, can't go out of use"
stays "$A keeps its picture" $A green
WAS=$(source_is)
swaymsg output $A disable >/dev/null
sees "$A unplugged: $B comes into use with its video" $B green
check "the same source, as loud" "$(source_is)" "$WAS"
swaymsg output $A enable >/dev/null; wait_for "has $A 1" || bad "$A never came back"

echo "== another scale"
# 2 to 1 keeps the pixels: only the surface's buffer scale tells Sway to draw them over the whole screen
use $B false; swaymsg output $B scale 2 >/dev/null; use $B true
sees "$B at scale 2 shows the video" $B green
swaymsg output $B scale 1 >/dev/null
sees "back at scale 1 it covers the screen" $B green
stays "and goes on to" $B green
# a fractional scale draws more pixels than the mode has: news of the output must not bring the mode's size back
swaymsg output $B scale 1.5 >/dev/null
sees "$B at scale 1.5 is covered" $B green
swaymsg output $B position 700 0 >/dev/null; wait_for '[ "$(get "out:$B.x")" = 700 ]' || bad "$B never moved: proves nothing"
sees "moved on the desktop it still is" $B green; stays "and stays so" $B green
swaymsg output $B scale 1 position 640 0 >/dev/null; sees "$B back in its place" $B green

no_trouble "nothing went wrong on the way"

echo "== a crash, restored with a screen out of use"
use $B false; sees "$B is off" $B background
sleep 3   # the snapshot (written within 2 s of the last change)
kill -KILL "$PP"; wait "$PP" 2>/dev/null; PP=""
sees "the crashed player's $A shows the background" $A background
start --restore
sees "$A plays its video again" $A green 15
stays "$B shows the background" $B background
check "the player has no surface there" "$(surfaces $B)" '[]'
check "and never drew one" "$(ctl probe '{"name":"frames"}' | jq -c --arg a $A --arg b $B '[(.outputs | map({(.name): .totals.presents}) | add) | (.[$a] > 0), (.[$b] // 0)]')" '[true,0]'
use $B true; sees "$B back in use shows it too" $B green
no_trouble "nothing went wrong after the restore"

echo "== the fit of a screen that comes back"
# No app runs here to set it again. $A shows the same picture under `fill`: a screen back without its fit looks as $A does.
play 'out:*' "{\"path\":\"$T/square.png\"}" 300
wait_for '[ "$(moving)" = 0 ]' || bad "the switch never ended"
fit_b() { # each part starts from a screen that has its bars, whatever the part before left
  put "lay:$B:main.fit" '"fit"' || bad "the fit was refused"
  barred "$B set to fit has its bars" $B; sees "$A fills" $A green
}
crash() { kill -KILL "$PP"; wait "$PP" 2>/dev/null; PP=""; }
fit_b
unplug $B; sees "$A goes on without it" $A green
plug $B
barred "$B unplugged and back still has its bars" $B
fit_b
unplug $B
sleep 3   # the snapshot (written within 2 s of the last change)
no_trouble "nothing went wrong around the fit"
crash; start --restore
sees "restarted while $B is unplugged: $A shows the picture" $A green 15
has $B 0 || bad "$B was there at the restart: proves nothing"
plug $B
barred "$B, back after a restart without it, has its bars" $B
fit_b
sleep 3
crash
swaymsg output $B disable >/dev/null
wait_for '[ "$(swaymsg -t get_outputs | jq --arg o $B "[.[] | select(.name == \$o and .active)] | length")" = 0 ]' || bad "$B is still on: proves nothing"
start --restore
sees "$B unplugged while no player ran: $A shows the picture" $A green 15
has $B 0 || bad "$B was there at the restart: proves nothing"
plug $B
barred "$B, gone since before the restart, has its bars" $B

echo "== two playlists, and the screen that went first is back first"
# $A: green, yellow; $B, in a group of its own: blue, cyan. A long interval, so nothing moves on by itself meanwhile.
playlist() { # <id> <group> <picture…>
  local id=$1 g=$2; shift 2
  ctl create "$(jq -nc --arg id "$id" --arg g "outs:$g" --arg d "$T" '{kind: "program", id: $id, props: {outputs: $g, mode: "timer",
    interval_ms: 600000, seed: 1, items: [$ARGS.positional[] | {path: "\($d)/\(.).png"}]}}' --args "$@")" >/dev/null \
    && ctl program.play "{\"id\":\"$id\"}" >/dev/null || bad "the playlist $id was refused"
}
goes_on() { # <name> <id> <output> <colour>: its own timer, cut to 4 s, brings the next picture
  put "prog:$2.interval_ms" 4000 || bad "the interval of $2 was refused"
  sees "$1" "$3" "$4" 12
  put "prog:$2.interval_ms" 600000 || bad "the interval of $2 was refused"
}
unplug $C   # out of use it would come into use for the last one to go
put "lay:$B:main.fit" '"fill"'; put "out:$B.group" '"s1"' || bad "the group was refused"
playlist prog:main all green yellow; playlist prog:s1 s1 blue cyan
sees "$A plays its playlist" $A green; sees "$B plays its own" $B blue
THEIRS=$(get "lay:$B:main.content")
unplug $A; stays "$A gone, $B keeps its picture" $B blue
unplug $B
GONE=$(ctl state | jq -c '[(.outputs | length), .parked]')
[ "$GONE" = "[0,$THEIRS]" ] || bad "outputs left and the wallpaper kept: $GONE, want [0,$THEIRS]: proves nothing"
sleep 1
plug $A
sees "$A, first gone and first back, shows its own picture" $A green
stays "and keeps it" $A green
goes_on "its playlist goes on" main $A yellow
plug $B
sees "$B, back after it, shows its own" $B blue
stays "and keeps it" $B blue
goes_on "its playlist goes on too" s1 $B cyan
sees "$A is still on its own" $A yellow
no_trouble "nothing went wrong around the playlists"
echo "== two screens with a wallpaper each, both asleep"
# A video on $A (All's) and a scene on $B (its own, group s1), no playlist: whichever screen goes last or wakes first, each
# comes back with its own. A colour of the other's is the bug, the background a blank screen.
each_own() { # what the part before left is over, both screens there, a wallpaper each
  ctl stop >/dev/null; for o in $A $B; do has $o 1 || plug $o; done
  put "out:$B.group" '"s1"' || bad "the group was refused"
  play outs:all "$(clip green)" 300; play outs:s1 "{\"kind\":\"scene\",\"path\":\"$T/pad\"}" 300
  sees "$1: $A plays its video" $A green; sees "$1: $B plays its scene" $B white
  wait_for '[ "$(moving)" = 0 ]' || bad "the switches never ended"
}
asleep() { # <output> <output>: both go, in that order
  unplug "$1"; sleep 0.5; unplug "$2"
  [ "$(ctl state | jq '.outputs | length')" = 0 ] || bad "an output is left: proves nothing"
  sleep 1
}
own_of() { [ "$1" = $A ] && echo green || echo white; }
awake() { # <name> <output> <output>: both back, in that order, each with its own
  plug "$2"; sees "$1: $2, back first, shows its own" "$2" "$(own_of "$2")"
  plug "$3"; sees "$1: $3, back after it, shows its own" "$3" "$(own_of "$3")"
  stays "$1: $2 keeps its own" "$2" "$(own_of "$2")"
}
for gone in "$A $B" "$B $A"; do
  for back in "$A $B" "$B $A"; do
    n="off ${gone//HEADLESS-/}, on ${back//HEADLESS-/}"
    each_own "$n"; asleep $gone; awake "$n" $back
  done
  n="off ${gone//HEADLESS-/}, then a restart"
  each_own "$n"; asleep $gone; sleep 3   # the snapshot
  crash; start --restore
  [ "$(ctl state | jq '.outputs | length')" = 0 ] || bad "a screen was there at the restart: proves nothing"
  awake "$n" $gone
done
no_trouble "nothing went wrong around the sleep"
echo "RESULT pass=$PASS fail=$FAIL"
[ "$FAIL" = 0 ]
