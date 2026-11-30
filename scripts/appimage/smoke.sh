#!/bin/bash
# Inside one of scripts/test-appimage.sh's distro trees (no network, no mpv / FFmpeg / SDL2): unpack the image at
# /liascape.AppImage, check every ELF in it links, then run what it ships. One line per check, `ok …` or `FAIL …`;
# exits 1 when any failed.
set -uo pipefail
export HOME=/tmp/home XDG_RUNTIME_DIR=/tmp/run XDG_CONFIG_HOME=/tmp/home/.config XDG_STATE_HOME=/tmp/home/.local/state
export XDG_CACHE_HOME=/tmp/home/.cache XDG_DATA_HOME=/tmp/home/.local/share
mkdir -p "$HOME" "$XDG_RUNTIME_DIR"; chmod 700 "$XDG_RUNTIME_DIR"
fails=0
ok() { echo "ok   $*"; }
bad() { echo "FAIL $*"; fails=$((fails + 1)); }

# what this distro has, so a pass can't come from a system copy
sys="$(ldconfig -p | grep -oE 'lib(mpv|avcodec|avformat|SDL2-2\.0|placebo|ass)\.so[^ ]*' | sort -u | tr '\n' ' ')"
[ -z "$sys" ] && ok "the distro has no libmpv, FFmpeg, SDL2, libplacebo or libass" \
  || bad "the distro has $sys (the image's own would prove nothing)"
for t in mpv ffmpeg ffprobe; do command -v "$t" >/dev/null && bad "the distro has $t on PATH"; done

# a copy with the AppImage magic blanked: a host that runs AppImages through binfmt_misc would hand the exec to an
# interpreter this tree doesn't have (scripts/appimage/provision.sh does the same for appimagetool)
cp /liascape.AppImage /tmp/liascape.AppImage && printf '\0\0\0' | dd of=/tmp/liascape.AppImage bs=1 seek=8 count=3 conv=notrunc status=none
cd /tmp && ./liascape.AppImage --appimage-extract >/dev/null 2>&1 || { bad "--appimage-extract"; exit 1; }
rm -f /tmp/liascape.AppImage
I=/tmp/squashfs-root L=/tmp/squashfs-root/usr/lib/liascape
[ -x "$I/AppRun" ] && ok "unpacked" || { bad "no AppRun in the image"; exit 1; }

# every ELF: no library left unresolved. The image's own libraries resolve inside the image, never to a system copy, and
# outside Electron and .NET (whose needs are their own) an ELF links only the image's libraries and the ones a desktop
# always has: no libstdc++ (the image's C++ links it in statically, scripts/appimage/env.sh).
host_ok='^(libc|libm|libdl|libpthread|librt|libmvec|ld-linux-x86-64|libgcc_s|libEGL|libGL|libGLX|libOpenGL|libvulkan|libwayland-(client|egl|cursor)|libpipewire-0\.3|libpulse|libva|libva-drm|libdrm|libfontconfig|libz)\.so'
own="$(cd "$L" && ls lib*.so* 2>/dev/null | tr '\n' ' ')"
nelf=0
while IFS= read -r -d '' f; do
  [ "$(head -c4 "$f" | od -An -c | tr -d ' ')" = 177ELF ] || continue
  nelf=$((nelf + 1)); rel="${f#$I/}"
  case "$rel" in
    # .NET's LTTng trace provider: the runtime loads it only where liblttng-ust is installed (it is optional)
    */libcoreclrtraceptprovider.so) continue ;;
  esac
  out="$(ldd "$f" 2>&1)"
  if grep -q "not found" <<<"$out"; then bad "$rel: $(grep 'not found' <<<"$out" | awk '{print $1}' | tr '\n' ' ')not found"; continue; fi
  needed="$(readelf -d "$f" 2>/dev/null | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p')"
  # only what this file names itself: a system library it also loads may bring the system's copy of one of the image's
  # sonames in its own right (Electron's GTK its harfbuzz), and that one is the system's to resolve
  for so in $needed; do
    [[ " $own " == *" $so "* ]] || continue
    p="$(awk -v s="$so" '$1 == s && $2 == "=>" { print $3 }' <<<"$out")"
    [[ "$p" == "$I/"* ]] || bad "$rel: $so resolves to '${p}', not the image's"
  done
  case "$rel" in usr/lib/liascape/electron/*|usr/lib/liascape/backend/*) continue ;; esac
  for so in $needed; do
    [[ " $own " == *" $so "* ]] && continue
    grep -qE "$host_ok" <<<"$so" || bad "$rel links $so from the system (not in the image, not a library every desktop has)"
  done
  # executables: every symbol they and their libraries bind is there, in a version the system's libraries have
  if [ -x "$f" ] && [[ "$rel" != *.so* ]]; then
    r="$(ldd -r "$f" 2>&1 | grep -E 'undefined symbol|version .* not found' | head -3)"
    [ -z "$r" ] || bad "$rel: $r"
  fi
done < <(find "$I" -type f -print0)
[ "$nelf" -gt 20 ] && ok "$nelf ELF files link" || bad "only $nelf ELF files found (proved nothing)"
for f in "$L"/lib*.so*; do
  [ -L "$f" ] && continue
  rp="$(readelf -d "$f" | sed -n 's/.*(RUNPATH).*\[\(.*\)\]/\1/p')"
  [ "$rp" = '$ORIGIN' ] || bad "${f#$I/}: RUNPATH '${rp}', not \$ORIGIN"
done
ok "the bundled libraries' RUNPATH checked: $(ls "$L"/lib*.so* | wc -l) files"
grep -v '^ *#' "$I/AppRun" | grep -q LD_LIBRARY_PATH && bad "AppRun sets LD_LIBRARY_PATH"

# what the image runs
out="$("$I/AppRun" help 2>&1)" && grep -qi "liascape" <<<"$out" && ok "liascape help (the backend runs)" \
  || bad "liascape help: $(head -3 <<<"$out")"
T="$L/tools"
"$T/ffmpeg" -hide_banner -loglevel error -f lavfi -i testsrc2=size=320x180:rate=30 -f lavfi -i sine=frequency=440:sample_rate=48000 \
  -t 3 -c:v libx264 -preset veryfast -pix_fmt yuv420p -c:a aac /tmp/clip.mp4 && ok "ffmpeg encodes a clip (x264, aac)" \
  || bad "ffmpeg encoding a clip"
d="$("$T/ffprobe" -v error -show_entries format=duration -of csv=p=0 /tmp/clip.mp4 2>&1)"
[[ "$d" == 3.* || "$d" == 2.9* ]] && ok "ffprobe reads it ($d s)" || bad "ffprobe: '$d'"
"$T/ffmpeg" -hide_banner -nostdin -i /tmp/clip.mp4 -af loudnorm=I=-14:TP=-1.5:LRA=11:print_format=json -f null - 2>&1 \
  | grep -q input_i && ok "ffmpeg's loudnorm (the volume levelling)" || bad "ffmpeg loudnorm"

P="$L/liascape-player"
ctl() { "$P" ctl --timeout-ms 2000 "$@" 2>/dev/null; }
"$P" serve --headless --outputs 320x180@30 --clock real --ao null > /tmp/player.log 2>&1 & pid=$!
for _ in $(seq 1 100); do ctl hello >/dev/null && break; sleep 0.1; done
if ctl hello >/dev/null; then
  ok "liascape-player serves (headless, on the distro's EGL)"
  id="$(ctl create '{"kind":"source","props":{"path":"/tmp/clip.mp4","loop":true}}' | sed -n 's/.*"id" *: *"\([^"]*\)".*/\1/p')"
  t=0
  for _ in $(seq 1 100); do
    t="$(ctl get "{\"path\":\"$id.time_pos\"}" | sed -n 's/.*"value" *: *\([0-9.]*\).*/\1/p')"
    awk -v t="${t:-0}" 'BEGIN { exit !(t >= 1.0) }' && break
    sleep 0.1
  done
  awk -v t="${t:-0}" 'BEGIN { exit !(t >= 1.0) }' && ok "libmpv plays the clip (source ${id:-?} at ${t} s)" \
    || { bad "libmpv: source '${id:-none}' never reached 1 s (time_pos '${t}')"; tail -5 /tmp/player.log; }
  ctl quit >/dev/null
else
  bad "liascape-player didn't serve: $(tail -3 /tmp/player.log)"
fi
kill "$pid" 2>/dev/null; wait "$pid" 2>/dev/null

if [ -x "$L/liascape-scene-worker" ]; then
  # it takes no --version: its usage exit (2) after loading is the pass (0 too, should it learn the flag); a loader
  # error, any other exit or a signal is not
  w="$(LD_BIND_NOW=1 "$L/liascape-scene-worker" --version 2>&1)"; rc=$?
  if grep -qE "error while loading|symbol lookup error|undefined symbol" <<<"$w" || { [ "$rc" != 2 ] && [ "$rc" != 0 ]; }; then
    bad "liascape-scene-worker (exit $rc): $(tail -3 <<<"$w")"
  else
    ok "liascape-scene-worker loads the LWE core with every symbol bound (exit $rc)"
  fi
else
  bad "no liascape-scene-worker in the image (scenes would never play)"
fi
if [ -x "$L/liascape-tray" ]; then
  # an unknown flag: its usage exit (2) once it loaded, before any D-Bus; a loader error, any other exit or a signal is not
  t="$(LD_BIND_NOW=1 "$L/liascape-tray" --smoke 2>&1)"; rc=$?
  if [ "$rc" = 2 ] && grep -q "usage: liascape-tray" <<<"$t"; then ok "liascape-tray loads (its usage, exit 2)"
  else bad "liascape-tray (exit $rc): $(tail -3 <<<"$t")"; fi
else
  bad "no liascape-tray in the image (\"Show a tray icon\" would show nothing)"
fi
if [ -x "$L/liascape-switcher" ]; then
  # --help: its text once it loaded, before any Wayland; a loader error, any other exit or a signal is not
  t="$(LD_BIND_NOW=1 "$L/liascape-switcher" --help 2>&1)"; rc=$?
  if [ "$rc" = 0 ] && grep -q "liascape switcher" <<<"$t"; then ok "liascape-switcher loads (its --help)"
  else bad "liascape-switcher (exit $rc): $(tail -3 <<<"$t")"; fi
else
  bad "no liascape-switcher in the image (\"liascape switcher\" would do nothing)"
fi
# Chromium logs its missing D-Bus before the version: only the version line counts
e="$("$L/electron/electron" --no-sandbox --version 2>&1)"; v="$(grep -m1 -E '^v[0-9]+\.' <<<"$e")"
[ -n "$v" ] && ok "Electron runs ($v)" || bad "Electron: $(tail -3 <<<"$e")"

[ "$fails" = 0 ] && echo "all passed" || echo "$fails failed"
[ "$fails" = 0 ]
