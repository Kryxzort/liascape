#!/bin/bash
# Inside the AppImage's build tree: libmpv and everything it and the LWE core need that a distro may not have, built
# from the pinned sources in scripts/appimage/sources.txt, so the image plays where no mpv or FFmpeg is installed.
#
#   $MEDIA   shared libraries the image bundles: FFmpeg (+ dav1d), libplacebo, libass (+ fribidi, harfbuzz, freetype),
#            SDL2, lz4, libdisplay-info, libmpv
#   $STATIC  static libraries linked into the image's own ffmpeg / ffprobe (x264, dav1d, zlib): those two need nothing
#            but glibc
#   $BUILDONLY  headers of what the image takes from the host: PipeWire (Ubuntu 22.04's is older than the player's
#            bindings), NVIDIA's codec headers (libcuda is loaded at run time)
#
# FFmpeg's hardware decoders reach the host's drivers: VA-API through the host's libva, NVDEC through the driver's
# libcuda (dlopen'd). Each part is rebuilt only when its version, its build steps or its patches change.
# A patched libmpv (patches/mpv/*.patch, applied in order) or another mpv tree (LIASCAPE_MPV_SRC, bound at /mpv-src by
# build-appimage.sh) builds in place of the release.
set -euo pipefail
shopt -s inherit_errexit   # unpack runs in $(…), where errexit is otherwise off
. /src/scripts/appimage/env.sh
SRC_LIST=/src/scripts/appimage/sources.txt
DL=$CACHE/sources
WORK=$CACHE/build
mkdir -p "$DL" "$WORK" "$MEDIA" "$STATIC" "$BUILDONLY" "$STACK/.stamps"

line() { awk -v n="$1" '$1 == n { print; exit }' "$SRC_LIST"; }
version() { line "$1" | awk '{ print $2 }'; }

# unpack <name> → prints a fresh source dir for it (a clean copy every build)
unpack() {
  local name="$1" ver url sum f d
  read -r _ ver url sum < <(line "$name") || true
  [ -n "$ver" ] || { echo "media.sh: $name is not in $SRC_LIST" >&2; exit 1; }
  d="$WORK/$name-$ver"; rm -rf "$d"
  case "$url" in
    git+*)
      f="$DL/$name-$sum"
      if [ ! -d "$f/.git" ]; then
        # cached only once the clone, the checkout and every submodule are in: a half-made one is made again
        rm -rf "$f.part"
        { git clone -q "${url#git+}" "$f.part" &&
          git -C "$f.part" -c advice.detachedHead=false checkout -q "$sum" &&
          git -C "$f.part" submodule -q update --init --recursive; } >&2 ||
          { echo "media.sh: fetching $name at $sum failed" >&2; rm -rf "$f.part"; exit 1; }
        mv "$f.part" "$f"
      fi
      [ "$(git -C "$f" rev-parse HEAD)" = "$sum" ] || { echo "media.sh: $f is not at $sum" >&2; exit 1; }
      cp -a "$f" "$d" ;;
    *)
      f="$DL/$name-$ver.${url##*.}"
      [ -s "$f" ] || { curl -fsSL -o "$f.part" "$url" && mv "$f.part" "$f"; }
      [ "$(sha256sum "$f" | cut -d' ' -f1)" = "$sum" ] || { echo "media.sh: $f: sha256 differs from $SRC_LIST" >&2; rm -f "$f"; exit 1; }
      mkdir -p "$d"; tar -xf "$f" -C "$d" --strip-components=1 ;;
  esac
  echo "$d"
}

# build <name> <function>: run the function in the part's fresh source dir unless the stamp says this exact recipe built
build() {
  local name="$1" fn="$2" key stamp="$STACK/.stamps/$1" d
  # a part is rebuilt when anything built before it was (each key covers the ones before it)
  key="$(echo "$CHAIN"; line "$name"; declare -f "$fn"; [ "$name" != mpv ] || mpv_inputs)"
  key="$(printf '%s' "$key" | sha256sum | cut -c1-16)"; CHAIN="$key"
  if [ "$(cat "$stamp" 2>/dev/null)" = "$key" ]; then echo "==> $name $(version "$name"): built"; return; fi
  echo "==> $name $(version "$name")"
  # the last recipe's stamp goes first: a build that fails half-installed must not pass for it if that recipe is back
  rm -f "$stamp"
  d="$(unpack "$name")"
  # (not `( … ) || …`: errexit is off on the left of ||, so a failed step would let the next ones run)
  local rc=0
  set +e; (set -e; cd "$d"; "$fn") > "$WORK/$name.log" 2>&1; rc=$?; set -e
  [ "$rc" = 0 ] || { echo "media.sh: $name failed; the end of its log:" >&2; tail -40 "$WORK/$name.log" >&2; exit 1; }
  echo "$key" > "$stamp"
  rm -rf "$d"
}

meson_() { # meson_ <prefix> [options…]: a release build of the current dir into <prefix>/lib
  local p="$1"; shift
  meson setup _b --prefix="$p" --libdir=lib --buildtype=release -Db_ndebug=true "$@"
  ninja -C _b -j"$JOBS"
  ninja -C _b install
}

b_nvcodec() { make PREFIX="$BUILDONLY" install; }
b_zlib() { ./configure --prefix="$STATIC" --static; make -j"$JOBS"; make install; }
b_x264() {
  ./configure --prefix="$STATIC" --enable-static --enable-pic --disable-cli --disable-opencl --disable-lavf --disable-swscale
  make -j"$JOBS"; make install
}
b_dav1d() {
  meson_ "$MEDIA" -Denable_tools=false -Denable_tests=false -Ddefault_library=shared
  rm -rf _b && meson_ "$STATIC" -Denable_tools=false -Denable_tests=false -Ddefault_library=static
}
b_pipewire() {
  # only libpipewire and the SPA headers: what the player, mpv and SDL2 compile against (the host's library runs)
  meson_ "$BUILDONLY" -Dauto_features=disabled -Dsession-managers=[] -Dexamples=disabled -Dtests=disabled \
    -Dpipewire-jack=disabled -Dpipewire-v4l2=disabled -Dflatpak=disabled -Ddbus=disabled \
    -Dlegacy-rtkit=false
}
b_freetype() {
  # no harfbuzz here (it builds on freetype); no optional codecs, so it needs nothing but glibc
  meson_ "$MEDIA" -Dauto_features=disabled -Dzlib=internal
}
b_harfbuzz() {
  meson_ "$MEDIA" -Dauto_features=disabled -Dfreetype=enabled
}
b_fribidi() { meson_ "$MEDIA" -Ddocs=false -Dtests=false -Dbin=false; }
b_libass() {
  ./configure --prefix="$MEDIA" --disable-static --enable-shared --enable-fontconfig --disable-require-system-font-provider
  make -j"$JOBS"; make install
}
b_lz4() { make -j"$JOBS" -C lib PREFIX="$MEDIA" install; }
b_sdl2() {
  # the LWE core uses SDL2 for threads, timers and its audio driver: PipeWire and PulseAudio, both loaded at run time
  cmake -S . -B _b -G Ninja -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX="$MEDIA" -DCMAKE_INSTALL_LIBDIR=lib \
    -DSDL_SHARED=ON -DSDL_STATIC=OFF -DSDL_TEST=OFF -DSDL_VIDEO=OFF -DSDL_RENDER=OFF -DSDL_JOYSTICK=OFF -DSDL_HAPTIC=OFF \
    -DSDL_HIDAPI=OFF -DSDL_SENSOR=OFF -DSDL_POWER=OFF -DSDL_AUDIO=ON -DSDL_PIPEWIRE=ON -DSDL_PIPEWIRE_SHARED=ON \
    -DSDL_PULSEAUDIO=ON -DSDL_PULSEAUDIO_SHARED=ON -DSDL_ALSA=OFF -DSDL_JACK=OFF -DSDL_SNDIO=OFF -DSDL_OSS=OFF \
    -DSDL_LIBSAMPLERATE=OFF -DSDL_DBUS=OFF -DSDL_IBUS=OFF -DSDL_LIBUDEV=OFF -DSDL_WAYLAND=OFF -DSDL_X11=OFF
  ninja -C _b -j"$JOBS"; ninja -C _b install
}
# FFmpeg twice: shared libraries for libmpv and the LWE core (hardware decoding on), and the static ffmpeg / ffprobe the
# backend runs for thumbnails, preview clips (x264) and loudness (software only: they must run on any machine)
b_ffmpeg() {
  local common=(--disable-autodetect --disable-doc --disable-debug --enable-zlib --enable-iconv --enable-libdav1d)
  PKG_CONFIG_PATH="$MEDIA/lib/pkgconfig:$BUILDONLY/lib/pkgconfig" ./configure --prefix="$MEDIA" \
    --enable-shared --disable-static --disable-programs --enable-pic "${common[@]}" \
    --enable-vaapi --enable-libdrm --enable-ffnvcodec --enable-cuda --enable-nvdec --enable-cuvid
  make -j"$JOBS"; make install
  make distclean
  PKG_CONFIG_PATH="$STATIC/lib/pkgconfig" ./configure --prefix="$STATIC" --pkg-config-flags=--static \
    --enable-static --disable-shared --enable-gpl --enable-libx264 --disable-ffplay "${common[@]}" \
    --extra-cflags="-I$STATIC/include" --extra-ldflags="-L$STATIC/lib"
  make -j"$JOBS"; make install
}
b_libdisplay_info() { meson_ "$MEDIA"; }  # mpv's DRM support (VA-API through DRM) requires it
b_libplacebo() {
  # OpenGL only: libmpv renders into the player's GL context (no Vulkan, no shader compiler)
  meson_ "$MEDIA" -Dauto_features=disabled -Dopengl=enabled -Ddemos=false -Dtests=false
}
mpv_inputs() { # what else decides the mpv build: the patches and an mpv tree given instead of the release
  cat /src/patches/mpv/*.patch 2>/dev/null || true
  # (every file's content: a patch in progress is often edits not committed, and new files git doesn't track yet)
  [ ! -d /mpv-src ] || (cd /mpv-src && find . -path ./.git -prune -o -type f -print0 | sort -z | xargs -0 -r sha256sum)
}
b_mpv() {
  if [ -d /mpv-src ]; then
    find . -mindepth 1 -delete; cp -a /mpv-src/. .
  fi
  local p
  for p in /src/patches/mpv/*.patch; do [ -e "$p" ] || continue; echo "applying $p"; patch -p1 --forward < "$p"; done
  # libmpv only, with what the player asks of it: OpenGL rendering into its own EGL context, VA-API (through DRM, as
  # dmabufs into GL) and NVDEC (CUDA–GL interop) zero-copy, PipeWire and PulseAudio out, libass subtitles
  meson_ "$MEDIA" -Dauto_features=disabled -Dlibmpv=true -Dcplayer=false -Dtests=false \
    -Dgl=enabled -Degl=enabled -Dplain-gl=enabled -Ddrm=enabled -Dvaapi=enabled -Dvaapi-drm=enabled \
    -Dcuda-hwaccel=enabled -Dcuda-interop=enabled -Dpipewire=enabled -Dpulse=enabled -Diconv=enabled -Dzlib=enabled
}

# a new compiler, link flags or shared build step rebuild everything
CHAIN="$("$CC" --version | head -1) $LDFLAGS $(declare -f meson_ unpack | sha256sum)"
build nv-codec-headers b_nvcodec
build zlib b_zlib
build x264 b_x264
build dav1d b_dav1d
build pipewire b_pipewire
build freetype b_freetype
build harfbuzz b_harfbuzz
build fribidi b_fribidi
build libass b_libass
build lz4 b_lz4
build sdl2 b_sdl2
build libdisplay-info b_libdisplay_info
build ffmpeg b_ffmpeg
build libplacebo b_libplacebo
build mpv b_mpv
echo "==> media stack in $MEDIA: $(cd "$MEDIA/lib" && ls *.so.* 2>/dev/null | grep -cE '\.so\.[0-9]+$') libraries; ffmpeg and ffprobe in $STATIC/bin"
