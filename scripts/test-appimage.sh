#!/usr/bin/env bash
# The AppImage (scripts/build-appimage.sh):
#   1. AppRun: the image's Electron and its own ffmpeg / ffprobe first on PATH, no LD_LIBRARY_PATH, and Electron's
#      --no-sandbox only where unprivileged user namespaces are refused (a stub `unshare` says which) or the user asks;
#   2. the built image in distro trees that have no mpv, FFmpeg or SDL2, only what a desktop has (GL / EGL, Wayland,
#      PipeWire, PulseAudio, VA-API, fontconfig, GTK): every ELF links (`ldd`), the image's libraries resolve inside it,
#      and its backend, ffmpeg / ffprobe, liascape-player playing a clip through libmpv, the scene worker, the tray
#      helper and Electron run (scripts/appimage/smoke.sh, with no network).
#
#   bash scripts/test-appimage.sh [--image FILE] [--distros "ubuntu-22.04 ubuntu-24.04 arch"] [--apprun-only]
#   (default image: liascape-x86_64.AppImage at the repo root). The distro trees are made once (scripts/rootfs.sh, in
#   ~/.cache/liascape/rootfs/appimage-test-*; the first run downloads their packages). LIASCAPE_KEEP_TMP=1 keeps the
#   temp folder.
set -uo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"

IMAGE="$ROOT/liascape-x86_64.AppImage"
DISTROS="ubuntu-22.04 ubuntu-24.04 arch"
APPRUN_ONLY=0
while [ $# -gt 0 ]; do
  case "$1" in
    --image) IMAGE="$(realpath "$2")"; shift 2 ;;
    --distros) DISTROS="$2"; shift 2 ;;
    --apprun-only) APPRUN_ONLY=1; shift ;;
    -h|--help) sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//'; exit 0 ;;
    *) echo "test-appimage.sh: unknown option '$1'" >&2; exit 2 ;;
  esac
done
. "$ROOT/scripts/test-lock.sh"
. "$ROOT/scripts/test-tmp.sh"

T="$(mktemp -d /tmp/liascape-appimage-XXXXXX)"
cleanup() { rc=$?; trap - EXIT INT TERM HUP; lp_tmp_done "$T" /tmp/liascape-appimage- "$rc"; }
trap cleanup EXIT INT TERM HUP
fails=0
ok() { echo "ok   $*"; }
bad() { echo "FAIL $*"; fails=$((fails + 1)); }

echo "== AppRun"
# an image's layout with the real AppRun and launcher, and an Electron that writes down how it was started
A="$T/app"
mkdir -p "$A/usr/bin" "$A/usr/lib/liascape/electron" "$A/usr/lib/liascape/shell" "$A/usr/lib/liascape/tools" "$T/yes" "$T/no"
install -m755 "$ROOT/scripts/appimage/AppRun" "$A/AppRun"
install -m755 "$ROOT/scripts/liascape" "$A/usr/bin/liascape"
cat > "$A/usr/lib/liascape/electron/electron" <<EOF
#!/bin/bash
{ echo "args: \$*"; echo "path1: \${PATH%%:*}"; echo "ldpath: \${LD_LIBRARY_PATH-unset}"; } > "$T/started"
EOF
chmod 755 "$A/usr/lib/liascape/electron/electron"
printf '#!/bin/sh\nexit 0\n' > "$T/yes/unshare"; printf '#!/bin/sh\nexit 1\n' > "$T/no/unshare"; chmod 755 "$T"/yes/unshare "$T"/no/unshare
start() { # start <unshare dir> [VAR=value…]: run the image's AppRun bare (the app) and print what Electron was given
  local d="$1"; shift; rm -f "$T/started"
  env -u LIASCAPE_ELECTRON -u LIASCAPE_ELECTRON_NO_SANDBOX -u LD_LIBRARY_PATH "$@" PATH="$T/$d:/usr/bin:/bin:$PATH" \
    "$A/AppRun" >/dev/null 2>&1
  cat "$T/started" 2>/dev/null
}
s="$(start yes)"
[ -n "$s" ] || bad "AppRun never started the image's Electron (proved nothing)"
grep -q -- "--no-sandbox" <<<"$s" && bad "user namespaces allowed: Electron got --no-sandbox ($s)" \
  || ok "user namespaces allowed: Electron keeps its sandbox"
grep -q "^path1: $A/usr/lib/liascape/tools$" <<<"$s" && ok "the image's ffmpeg / ffprobe come first on PATH" \
  || bad "PATH doesn't start with the image's tools: $(grep path1 <<<"$s")"
grep -q "^ldpath: unset$" <<<"$s" && ok "no LD_LIBRARY_PATH" || bad "AppRun set $(grep ldpath <<<"$s")"
s="$(start no)"
grep -q "^args: --no-sandbox $A/usr/lib/liascape/shell$" <<<"$s" && ok "user namespaces refused: Electron gets --no-sandbox" \
  || bad "user namespaces refused: Electron got '$(grep args <<<"$s")'"
s="$(start no LIASCAPE_ELECTRON_NO_SANDBOX=0)"
if [ -z "$s" ]; then bad "LIASCAPE_ELECTRON_NO_SANDBOX=0: Electron never started (proved nothing)"
elif grep -q -- "--no-sandbox" <<<"$s"; then bad "LIASCAPE_ELECTRON_NO_SANDBOX=0 was overruled"
else ok "the user's LIASCAPE_ELECTRON_NO_SANDBOX=0 wins"; fi
s="$(start yes LIASCAPE_ELECTRON_NO_SANDBOX=1)"
grep -q -- "--no-sandbox" <<<"$s" && ok "the user's LIASCAPE_ELECTRON_NO_SANDBOX=1 wins" || bad "LIASCAPE_ELECTRON_NO_SANDBOX=1 was ignored"

echo "== the build's own guards"
# a toolchain being replaced has no stamp until it is in: an interrupted change of version, then the old version asked for
# again, must install, not trust the old stamp over a deleted folder
eval "$(sed -n '/^once() {/,/^}/p; /^done_() {/p' "$ROOT/scripts/appimage/provision.sh")"
TOOLS="$T/tools"; mkdir -p "$TOOLS"; done_ node 1
once node 1 && bad "a recorded toolchain is installed again"
once node 2 || bad "a changed version isn't installed (proved nothing)"
once node 1 && ok "an interrupted toolchain change leaves no stamp" || bad "an interrupted toolchain change kept the old version's stamp"
# one build per cache: a second waits (no rootfs, no network: a curl that fails, a rootfs folder of its own)
mkdir -p "$T/cache" "$T/nonet"; printf '#!/bin/sh\nexit 1\n' > "$T/nonet/curl"; chmod 755 "$T/nonet/curl"
(exec 8>"$T/cache/.lock"; flock 8
 LIASCAPE_APPIMAGE_CACHE="$T/cache" LIASCAPE_ROOTFS_DIR="$T/rootfs" PATH="$T/nonet:$PATH" \
   timeout 3 bash "$ROOT/scripts/build-appimage.sh" 8>&- > "$T/second.log" 2>&1; echo "$?" > "$T/second.rc")
[ "$(cat "$T/second.rc")" = 124 ] && grep -q "another AppImage build" "$T/second.log" && ok "a second build of one cache waits" \
  || bad "a second build of one cache didn't wait (exit $(cat "$T/second.rc")): $(tail -2 "$T/second.log")"

if [ "$APPRUN_ONLY" = 0 ]; then
  [ -s "$IMAGE" ] || { bad "no image at $IMAGE (build it: bash scripts/build-appimage.sh)"; exit 1; }
  R="$ROOT/scripts/rootfs.sh"
  # what a desktop has, and nothing that brings mpv, FFmpeg or SDL2 (binutils only for the test's readelf)
  pkgs_ubuntu_22="binutils libegl1 libegl-mesa0 libgl1-mesa-dri libgbm1 libwayland-client0 libwayland-egl1 libpipewire-0.3-0
    libpulse0 libva2 libva-drm2 libdrm2 libfontconfig1 fonts-dejavu-core libgtk-3-0 libnss3 libasound2 libcups2 libatspi2.0-0"
  pkgs_ubuntu_24="binutils libegl1 libegl-mesa0 libgl1-mesa-dri libgbm1 libwayland-client0 libwayland-egl1 libpipewire-0.3-0t64
    libpulse0 libva2 libva-drm2 libdrm2 libfontconfig1 fonts-dejavu-core libgtk-3-0t64 libnss3 libasound2t64 libcups2t64
    libatspi2.0-0t64"
  pkgs_arch="binutils mesa wayland libpipewire libpulse libva libdrm fontconfig ttf-dejavu gtk3 nss alsa-lib libcups"
  # 22.04 ships PipeWire 0.3; the image needs 1.0.5 (README), which 22.04's desktops get from PipeWire's own PPA
  pw_ppa_key=FC43B7352BCC0EC8AF2EEB8B25088A0359807596
  pw_ppa="deb [signed-by=/etc/apt/keyrings/pipewire.asc] https://ppa.launchpadcontent.net/pipewire-debian/pipewire-upstream/ubuntu jammy main"
  for d in $DISTROS; do
    echo "== $d"
    case "$d" in
      ubuntu-22.04) pkgs="$pkgs_ubuntu_22"
        # (the PPA is https: its certificates first; and a PPA apt couldn't reach must fail the setup, not leave 0.3)
        inst='export DEBIAN_FRONTEND=noninteractive; apt-get update -qq && apt-get install -y -qq --no-install-recommends ca-certificates >/dev/null && '
        inst+="mkdir -p /etc/apt/keyrings && cp /pipewire.asc /etc/apt/keyrings/ && echo '$pw_ppa' > /etc/apt/sources.list.d/pipewire.list && "
        inst+='apt-get update -qq && apt-get install -y -qq --no-install-recommends $0 >/dev/null && '
        inst+='dpkg --compare-versions "$(dpkg-query -W -f="\${Version}" libpipewire-0.3-0)" ge 1.0.5' ;;
      ubuntu-24.04) pkgs="$pkgs_ubuntu_24"; inst='export DEBIAN_FRONTEND=noninteractive; apt-get update -qq && apt-get install -y -qq --no-install-recommends $0 >/dev/null' ;;
      arch) pkgs="$pkgs_arch"; inst='pacman -Syu --noconfirm --needed $0 >/dev/null' ;;
      *) bad "unknown distro $d"; continue ;;
    esac
    tree="appimage-test-$d" want="$(echo "$pkgs $inst" | tr -s ' \n' ' ' | sha256sum | cut -c1-16)"
    if [ "$(cat "$(bash "$R" path "$tree")/.liascape-test-pkgs" 2>/dev/null)" != "$want" ]; then
      bash "$R" rm "$tree"
      bash "$R" clone "$d" "$tree" || { bad "$d: no tree"; continue; }
      key=()
      if [[ "$inst" == *pipewire.asc* ]]; then
        curl -fsSL "https://keyserver.ubuntu.com/pks/lookup?op=get&search=0x$pw_ppa_key" > "$T/pipewire.asc" \
          || { bad "$d: PipeWire's PPA key"; continue; }
        key=(--ro-bind "$T/pipewire.asc:/pipewire.asc")
      fi
      # shellcheck disable=SC2016
      bash "$R" run "${key[@]}" "$tree" -- bash -c "$inst && echo $want > /.liascape-test-pkgs" "$(echo "$pkgs" | tr -s ' \n' ' ')" \
        || { bad "$d: installing the desktop's packages"; continue; }
    fi
    # the host's resolver list as it is now, a loopback stub too (a networked run shares the host's network)
    printf 'nameserver 127.0.0.53\nnameserver 192.0.2.7\n' > "$T/resolv.conf"
    got="$(LIASCAPE_RESOLV_CONF="$T/resolv.conf" bash "$R" run "$tree" -- cat /etc/resolv.conf 2>&1)"
    [ "$got" = "$(cat "$T/resolv.conf")" ] && ok "$d: the tree resolves as the host does now" || bad "$d: the tree's resolv.conf is '$got'"
    bash "$R" run --no-net --ro-bind "$IMAGE:/liascape.AppImage" --ro-bind "$ROOT/scripts/appimage/smoke.sh:/smoke.sh" "$tree" \
      -- bash /smoke.sh > "$T/smoke-$d.log" 2>&1
    rc=$?
    sed 's/^/    /' "$T/smoke-$d.log"
    [ "$rc" = 0 ] && ok "$d: the image runs" || bad "$d: the image's checks failed"
  done
fi

echo
[ "$fails" = 0 ] && echo "PASS: test-appimage" || echo "FAIL: test-appimage ($fails)"
[ "$fails" = 0 ]
