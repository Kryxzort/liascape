# Sourced inside the AppImage's build tree (scripts/build-appimage.sh enters it): where everything lives there.
#   /src            the repo, read-only
#   /cache          ~/.cache/liascape/appimage: sources/, tools/ (Rust, Node, .NET), home/ (their caches), work/
#   /opt/liascape   the media stack: media/ (bundled into the image), static/ (linked into ffmpeg / ffprobe), build/
#                   (needed only to build: headers of what the image takes from the host)
export CACHE=/cache STACK=/opt/liascape
export MEDIA=$STACK/media STATIC=$STACK/static BUILDONLY=$STACK/build
export TOOLS=$CACHE/tools
export HOME=$CACHE/home
export RUSTUP_HOME=$TOOLS/rustup CARGO_HOME=$TOOLS/cargo DOTNET_ROOT=$TOOLS/dotnet
export PATH=$TOOLS/node/bin:$DOTNET_ROOT:$CARGO_HOME/bin:$TOOLS/python/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
export PYTHONUSERBASE=$TOOLS/python
export npm_config_cache=$HOME/npm NUGET_PACKAGES=$HOME/nuget
export DOTNET_CLI_TELEMETRY_OPTOUT=1 DOTNET_NOLOGO=1 DOTNET_SKIP_FIRST_TIME_EXPERIENCE=1
# the SDK itself needs ICU otherwise (the backend runs invariant anyway), and no build server outlives the build
export DOTNET_SYSTEM_GLOBALIZATION_INVARIANT=1 MSBUILDDISABLENODEREUSE=1 DOTNET_CLI_USE_MSBUILD_SERVER=0 UseSharedCompilation=false
# GCC 13 for the LWE core's C++20 (<format>), with its libstdc++ linked in statically and kept private (no C++ type
# crosses a library boundary: the core's API is C), so no host needs GCC 13's libstdc++. Only libstdc++'s symbols are
# hidden: --exclude-libs,ALL would hide a library's own API too where libtool links it from a convenience archive (libass)
export CC=gcc-13 CXX=g++-13
export LDFLAGS="-static-libstdc++ -Wl,--exclude-libs,libstdc++.a"
export PKG_CONFIG_PATH=$MEDIA/lib/pkgconfig:$BUILDONLY/lib/pkgconfig:$BUILDONLY/share/pkgconfig
export CMAKE_PREFIX_PATH=$MEDIA:$BUILDONLY
export LIBCLANG_PATH=/usr/lib/llvm-14/lib
export LWE_SRC_CACHE=$CACHE/lwe-src
export JOBS="${JOBS:-$(nproc)}"
