#!/bin/bash
# liascape-x86_64.AppImage: one file that runs on any glibc distro as new as Ubuntu 22.04's (2.35), with no mpv, FFmpeg
# or SDL2 installed and no sandbox (a Flatpak's would cut a wallpaper app off from layer-shell and from starting its own
# helpers). It is built inside an Ubuntu 22.04 tree (scripts/rootfs.sh: no root, no container engine): there
#   1. scripts/appimage/provision.sh   the build's packages and toolchains (Rust, Node, .NET, meson)
#   2. scripts/appimage/media.sh       libmpv and its FFmpeg, libplacebo, libass, SDL2 … from the pins in
#                                      scripts/appimage/sources.txt (patches/mpv/*.patch on top, when there are any)
#   3. scripts/install.sh              the app, staged as AppDir/usr (LIBEXECDIR=/usr/lib: every executable sits beside
#                                      the libraries it loads), with Electron from app/shell's lockfile
#   4. scripts/appimage/bundle.sh      the media stack's libraries with an $ORIGIN RUNPATH, ffmpeg / ffprobe, AppRun; packed
# The host provides glibc, GL / EGL / Vulkan, Wayland, PipeWire (1.0.5 or newer), PulseAudio, VA-API, libdrm, fontconfig,
# zlib, libcuda, .NET's libstdc++ and Electron's GTK / NSS stack, like any desktop app's.
#
# Usage: scripts/build-appimage.sh [--help]
#   Writes liascape-x86_64.AppImage at the repo root. Needs curl, unshare (util-linux) and subordinate ids for the user
#   (/etc/subuid). Everything it downloads and builds stays in ~/.cache/liascape/ (rootfs/, appimage/); a second run
#   rebuilds only what changed. Heavy (FFmpeg, mpv, the LWE core, the player): run it under scripts/test-lock.sh.
#   LIASCAPE_MPV_SRC=<mpv tree>  build that libmpv instead of the pinned release (a patch in progress)
# Guard: scripts/test-appimage.sh
set -euo pipefail

case "${1:-}" in
  "") ;;
  -h|--help) sed -n '2,20p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
  *) echo "build-appimage.sh: unknown option '$1' (see --help)" >&2; exit 2 ;;
esac

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"  # physical path: a symlinked alias makes MSBuild delete its own outputs
C="${LIASCAPE_APPIMAGE_CACHE:-$HOME/.cache/liascape/appimage}"
TREE=appimage-build
IMAGE="$ROOT/liascape-x86_64.AppImage"
R="$ROOT/scripts/rootfs.sh"

mkdir -p "$C"
# one build per cache at a time: each deletes and remakes the folders another would be compiling in
exec 9>"$C/.lock"
flock -n 9 || { echo "another AppImage build holds $C: waiting"; flock 9; }

bash "$R" fetch ubuntu-22.04
[ -e "$(bash "$R" path "$TREE")/.rootfs-ready" ] || { echo "==> the build tree ($TREE, from ubuntu-22.04)"; bash "$R" clone ubuntu-22.04 "$TREE"; }
mkdir -p "$C/opt" "$C/work"

binds=(--ro-bind "$ROOT:/src" --bind "$C:/cache" --bind "$C/opt:/opt/liascape")
if [ -n "${LIASCAPE_MPV_SRC:-}" ]; then binds+=(--ro-bind "$(cd "$LIASCAPE_MPV_SRC" && pwd -P):/mpv-src"); fi
inside() { bash "$R" run "${binds[@]}" "$TREE" -- bash -c "$1"; }

inside 'bash /src/scripts/appimage/provision.sh'
inside 'bash /src/scripts/appimage/media.sh'

echo "==> the repo's files, copied into the build tree (its builds stay there, the repo's own are untouched)"
# git's ignore rules decide what is a source; what they leave out (node_modules, target/, build/) is the copy's own
inside 'rsync -a --delete --exclude=/.git --filter=":- .gitignore" /src/ /cache/work/liascape/'

echo "==> install.sh, staged as AppDir/usr"
inside '. /src/scripts/appimage/env.sh && rm -rf /cache/work/AppDir && cd /cache/work/liascape &&
        DESTDIR=/cache/work/AppDir PREFIX=/usr LIBEXECDIR=/usr/lib LIASCAPE_BUNDLE_ELECTRON=1 bash scripts/install.sh'
inside 'bash /src/scripts/appimage/bundle.sh /cache/work/AppDir /cache/work/liascape-x86_64.AppImage'
cp "$C/work/liascape-x86_64.AppImage" "$IMAGE.part" && mv "$IMAGE.part" "$IMAGE"
echo "built $IMAGE ($(du -h "$IMAGE" | cut -f1))"
