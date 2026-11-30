#!/bin/bash
# Inside the AppImage's build tree (Ubuntu 22.04): the distro packages the build needs, then the toolchains Ubuntu's are
# too old for (Rust, Node, .NET, meson) into /cache/tools. Each step runs once; a changed list or version reruns it.
# Nothing here is bundled: the media stack is built from source (media.sh), and what the image takes from the host
# (GL / EGL, Wayland, PipeWire, PulseAudio, VA-API, libdrm, fontconfig) only needs its headers.
set -euo pipefail
. /src/scripts/appimage/env.sh

NODE_VERSION=26.13.1
DOTNET_CHANNEL=10.0
MESON_VERSION=1.9.2

PKGS="build-essential git curl ca-certificates xz-utils zstd pkg-config nasm ninja-build cmake patchelf
  rsync file python3 python3-pip clang libclang-dev desktop-file-utils
  libwayland-dev libegl-dev libgl-dev libdrm-dev libva-dev libpulse-dev libfontconfig-dev zlib1g-dev libglm-dev
  libxkbcommon0 libxkbcommon-dev hwdata"
# GCC 13 (the LWE core is C++20 with <format>) from Ubuntu's toolchain PPA; env.sh links its libstdc++ statically, so the
# image asks no newer libstdc++ of the host than glibc 2.35's distros have
PPA_KEY=60C317803A41BA51845E371A1E9377A2BA9EF27F
PPA_PKGS="gcc-13 g++-13"

stamp=/etc/liascape-provisioned
want="$(echo "$PKGS $PPA_KEY $PPA_PKGS" | tr -s ' \n' ' ' | sha256sum | cut -c1-16)"
if [ "$(cat "$stamp" 2>/dev/null)" != "$want" ]; then
  echo "==> apt: the build's packages"
  export DEBIAN_FRONTEND=noninteractive
  apt-get update -qq
  # shellcheck disable=SC2086
  apt-get install -y -qq --no-install-recommends $PKGS >/dev/null
  mkdir -p /etc/apt/keyrings
  curl -fsSL "https://keyserver.ubuntu.com/pks/lookup?op=get&search=0x$PPA_KEY" > /etc/apt/keyrings/ubuntu-toolchain-r.asc
  echo "deb [signed-by=/etc/apt/keyrings/ubuntu-toolchain-r.asc] https://ppa.launchpadcontent.net/ubuntu-toolchain-r/test/ubuntu jammy main" \
    > /etc/apt/sources.list.d/ubuntu-toolchain-r.list
  apt-get update -qq
  # shellcheck disable=SC2086
  apt-get install -y -qq --no-install-recommends $PPA_PKGS >/dev/null
  apt-get clean
  echo "$want" > "$stamp"
fi

mkdir -p "$TOOLS" "$HOME"
once() { # once <name> <version>: true when <name> is not yet at <version> (done_ records it when the caller succeeds)
  [ "$(cat "$TOOLS/.$1" 2>/dev/null)" != "$2" ] || return 1
  # what is there is about to be replaced: an interruption must not leave it recorded. Guard: scripts/test-appimage.sh
  rm -f "$TOOLS/.$1"
}
done_() { echo "$2" > "$TOOLS/.$1"; }

if once rust stable; then
  echo "==> Rust (rustup, stable)"
  url=https://static.rust-lang.org/rustup/dist/x86_64-unknown-linux-gnu/rustup-init
  curl -fsSL -o /tmp/rustup-init "$url"
  echo "$(curl -fsSL "$url.sha256" | cut -d' ' -f1)  /tmp/rustup-init" | sha256sum -c --quiet
  chmod +x /tmp/rustup-init
  /tmp/rustup-init -y -q --no-modify-path --profile minimal --default-toolchain stable
  done_ rust stable
fi

if once node "$NODE_VERSION"; then
  echo "==> Node $NODE_VERSION"
  f="node-v$NODE_VERSION-linux-x64.tar.xz"
  curl -fsSL -o "/tmp/$f" "https://nodejs.org/dist/v$NODE_VERSION/$f"
  (cd /tmp && curl -fsSL "https://nodejs.org/dist/v$NODE_VERSION/SHASUMS256.txt" | grep " $f\$" | sha256sum -c --quiet)
  rm -rf "$TOOLS/node"; mkdir -p "$TOOLS/node"
  tar -xJf "/tmp/$f" -C "$TOOLS/node" --strip-components=1
  done_ node "$NODE_VERSION"
fi

if once dotnet "$DOTNET_CHANNEL"; then
  echo "==> .NET SDK $DOTNET_CHANNEL"
  curl -fsSL -o /tmp/dotnet-install.sh https://dot.net/v1/dotnet-install.sh
  rm -rf "$DOTNET_ROOT"
  bash /tmp/dotnet-install.sh --channel "$DOTNET_CHANNEL" --install-dir "$DOTNET_ROOT" --no-path >/dev/null
  done_ dotnet "$DOTNET_CHANNEL"
fi

if once meson "$MESON_VERSION"; then
  echo "==> meson $MESON_VERSION"
  pip3 install -q --user --no-warn-script-location "meson==$MESON_VERSION"
  done_ meson "$MESON_VERSION"
fi

if [ ! -x "$TOOLS/appimagetool" ]; then
  echo "==> appimagetool"
  curl -fsSL -o "$TOOLS/appimagetool.part" \
    https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage
  # its AppImage magic (bytes 8–10) blanked: a host that runs AppImages through binfmt_misc (NixOS's appimage-run) hands
  # every exec of it to an interpreter this tree doesn't have, and the exec fails with ENOENT. The runtime doesn't read it.
  printf '\0\0\0' | dd of="$TOOLS/appimagetool.part" bs=1 seek=8 count=3 conv=notrunc status=none
  chmod 755 "$TOOLS/appimagetool.part" && mv "$TOOLS/appimagetool.part" "$TOOLS/appimagetool"
fi
echo "==> toolchains: rustc $(rustc --version | cut -d' ' -f2), node $(node --version), dotnet $(dotnet --version), meson $(meson --version)"
