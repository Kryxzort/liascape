#!/bin/bash
# Inside the AppImage's build tree, after install.sh staged the app into <AppDir>/usr: bring in the media stack and pack.
#   bundle.sh <AppDir> <output .AppImage>
# Every library the image's executables need from $MEDIA is copied beside them (usr/lib/liascape/, under its soname)
# with an $ORIGIN RUNPATH, followed through what those libraries need in turn; everything else they link is the host's
# (glibc, libstdc++, GL / EGL, Wayland, PipeWire, PulseAudio, VA-API, libdrm, fontconfig, zlib). Electron gets the
# libxkbcommon it links (its own RUNPATH is $ORIGIN), and so does the quick switcher (liascape-switcher's keymaps). The
# static ffmpeg / ffprobe go in usr/lib/liascape/tools/.
set -euo pipefail
. /src/scripts/appimage/env.sh
A="$1" OUT="$2"
L="$A/usr/lib/liascape"
[ -x "$L/liascape-player" ] || { echo "bundle.sh: no $L/liascape-player (install.sh with LIBEXECDIR=/usr/lib first)" >&2; exit 1; }

needed() { readelf -d "$1" 2>/dev/null | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p'; }

echo "==> the media stack's libraries, beside the executables"
queue=("$L/liascape-player" "$L/liascape-scene-worker" "$L/liascape-switcher")
for f in "$L"/liblinux-wallpaperengine-core.so*; do [ -L "$f" ] || queue+=("$f"); done
own=("${queue[@]}")
while [ ${#queue[@]} -gt 0 ]; do
  f="${queue[0]}"; queue=("${queue[@]:1}")
  for so in $(needed "$f"); do
    [ -e "$MEDIA/lib/$so" ] || continue
    [ -e "$L/$so" ] && continue
    cp -L "$MEDIA/lib/$so" "$L/$so"; chmod 755 "$L/$so"
    queue+=("$L/$so"); own+=("$L/$so")
  done
done
mkdir -p "$L/tools"
install -m755 "$STATIC/bin/ffmpeg" "$STATIC/bin/ffprobe" "$L/tools/"
cp -L /usr/lib/x86_64-linux-gnu/libxkbcommon.so.0 "$L/electron/libxkbcommon.so.0"
cp -L /usr/lib/x86_64-linux-gnu/libxkbcommon.so.0 "$L/libxkbcommon.so.0"; chmod 755 "$L/libxkbcommon.so.0"
own+=("$L/libxkbcommon.so.0")

echo "==> RUNPATH \$ORIGIN, stripped"
for f in "${own[@]}"; do
  strip --strip-unneeded "$f"
  patchelf --set-rpath '$ORIGIN' "$f"
done
strip --strip-unneeded "$L/tools/ffmpeg" "$L/tools/ffprobe" "$L/electron/libxkbcommon.so.0"
patchelf --set-rpath '$ORIGIN' "$L/electron/libxkbcommon.so.0"

echo "==> AppRun, the desktop entry and the icon"
install -m755 /src/scripts/appimage/AppRun "$A/AppRun"
# install.sh's entry and icon, at the image's root where appimagetool looks; Exec is a bare name (an AppImage has no
# fixed path, and desktop integration tools put the image's own path there)
sed 's|^Exec=.*|Exec=liascape|' "$A/usr/share/applications/liascape.desktop" > "$A/liascape.desktop"
cp "$A/usr/share/icons/hicolor/scalable/apps/liascape.svg" "$A/liascape.svg"
# no entry can name the image's switcher (its path changes with every mount): KDE Plasma before 6.8 leaves its backdrop
# dimmed, not blurred; 6.8 and later ask for no entry
rm -f "$A/usr/share/applications/liascape-switcher.desktop"
# .DirIcon (what file managers show for the image) must be a PNG: appimagetool reports an SVG one as an error. The
# icon's PNGs are committed beside its SVG (app/icon/generate.py draws them) and install.sh put them in hicolor.
cp "$A/usr/share/icons/hicolor/256x256/apps/liascape.png" "$A/.DirIcon"

echo "==> packing"
# whoever runs the image must be able to run what the build user could (the publish leaves some files at 0744)
chmod -R a+rX "$A"
rm -f "$OUT"
# appimagetool is an AppImage itself: unpacked to run, so the build tree needs no FUSE
ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$TOOLS/appimagetool" --no-appstream "$A" "$OUT"
echo "built $OUT ($(du -h "$OUT" | cut -f1))"
