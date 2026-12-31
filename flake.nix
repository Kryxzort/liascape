{
  description = "Liascape — live wallpaper manager for Wayland (video + Wallpaper Engine scenes)";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
  # .NET alone, while `nixpkgs` is older than its fix (`dotnetPkgs` below)
  inputs.nixpkgs-dotnet.url = "github:NixOS/nixpkgs/0a961f2ba865a8881a7689536f72d7a37a9b0c9b";

  outputs =
    {
      self,
      nixpkgs,
      nixpkgs-dotnet,
    }:
    let
      system = "x86_64-linux";
      pkgs = nixpkgs.legacyPackages.${system};
      inherit (pkgs) lib;

      # Where .NET comes from. Before 10.0.15 its FileSystemWatcher stops for good, with no Error, once a folder is moved out
      # of the tree it watches and anything else happens there right after (dotnet/runtime#133420): a trash, a Redownload's
      # swap or a folder the user moves out left src/backend/Web/FolderWatch.cs with its 60 s look alone. Falls back to
      # `nixpkgs` by itself once that ships 10.0.15; delete this and the input then
      # (.claude/rules/build-and-packaging.md § .NET).
      dotnetPkgs =
        if lib.versionAtLeast pkgs.dotnet-runtime_10.version "10.0.15" then
          pkgs
        else
          nixpkgs-dotnet.legacyPackages.${system};

      # The app's Electron: one major for the flake, app/shell/package.json (+ its `allowScripts` key) and the
      # AppImage (.claude/rules/build-and-packaging.md § Electron). An EOL major is marked insecure by nixpkgs and
      # fails to evaluate: move all three to a supported one together.
      electron = pkgs.electron_45;

      # one version for the app: the UI's package.json, which Settings' About shows too (app/ui/vite.config.ts appVersion)
      version = (lib.importJSON ./app/ui/package.json).version;

      # Runtime tools the backend shells out to. On NixOS these have no global FHS path, so we bake
      # them onto the wrapper's PATH — this is what makes liascape "just work" without the user
      # installing ffmpeg etc. themselves.
      runtimeTools = with pkgs; [
        ffmpeg # thumbnails, imports, previews, lengths, loudness (ffmpeg + ffprobe)
        libsecret # secret-tool: the Steam sign-in in the system keyring (Helpers/SecretStore.cs; no keyring → a 0600 file)
      ];

      # The PipeWire daemon the player's tests run privately (src/player/tests/common/pw.rs, which scripts/test-player.sh
      # points at it through LIASCAPE_TEST_PIPEWIRE), never the dev shell's, a package's or a user's. PipeWire before
      # 1.6.12 reuses an async link's io in pw_impl_link_activate without resetting it, so a reactivated producer's link
      # hands over one stale quantum of the old sound (a path change, a seek or a pause replays it, then a quantum of
      # silence): issue #5564, fixed upstream by 8b8a9b2c ("impl-link: drop stale data when activating a link").
      # tests/api.rs::a_measured_path_change_sounds_no_worse_than_a_plain_one counts those holes and failed about 1 run
      # in 8 on 1.6.9. The override drops itself once nixpkgs ships 1.6.12; delete it then (docs/decisions.md).
      test-pipewire =
        if lib.versionAtLeast pkgs.pipewire.version "1.6.12" then
          pkgs.pipewire
        else
          pkgs.pipewire.overrideAttrs (old: {
            patches = (old.patches or [ ]) ++ [
              (pkgs.fetchpatch {
                name = "pipewire-impl-link-drop-stale-data.patch";
                url = "https://gitlab.freedesktop.org/pipewire/pipewire/-/commit/8b8a9b2c6091964e64765722345691ab230caba9.patch";
                hash = "sha256-xkidwviN1iYWdpAHJoZPEs5GQFn39GY0wFWZgQ1QGDo=";
              })
            ];
            # upstream's own suite is upstream's to run; the tests only need the daemon, built as fast as it can be
            doCheck = false;
          });

      # Fonts for scenes' text: a scene's `systemfont_consolas` asks fontconfig for Consolas like any app does, and the scene
      # worker adds its alias rules (src/player/fontconfig/liascape-scene-fonts.conf, compiled in) plus these folders
      # (LIASCAPE_SCENE_FONT_DIRS, set on the player's wrapper; the worker inherits it). Open stand-ins for the Windows
      # families (docs/decisions.md § "Scene fonts come from fontconfig, not a Windows install"): Liberation (Arial, Times
      # New Roman, Courier New), Carlito / Caladea (Calibri, Cambria), Cascadia Mono (Consolas), Selawik (Segoe UI),
      # Comic Neue (Comic Sans MS), Wine's Tahoma. nixpkgs has no Selawik or Wine fonts package: fetched here from their
      # own releases (OFL, LGPL).
      selawik = pkgs.stdenvNoCC.mkDerivation {
        pname = "selawik";
        version = "1.01";
        src = pkgs.fetchzip {
          url = "https://github.com/microsoft/Selawik/releases/download/1.01/Selawik_Release.zip";
          hash = "sha256-BbjXJ8HFXrRklMOnGXyZIZeQ5Oksda4AqQXHmNqN6AQ=";
          stripRoot = false;
        };
        installPhase = "install -Dm644 -t $out/share/fonts/truetype *.ttf";
        meta.license = lib.licenses.ofl;
      };
      wine-tahoma = pkgs.runCommand "wine-tahoma-10.0" { meta.license = lib.licenses.lgpl21Plus; } ''
        install -Dm644 ${
          pkgs.fetchurl {
            url = "https://gitlab.winehq.org/wine/wine/-/raw/wine-10.0/fonts/tahoma.ttf";
            hash = "sha256-kPGrrU2gzgPaXSJ37nWpYAzoEtN8kOq3bgg4/6eTflU=";
          }
        } $out/share/fonts/truetype/tahoma.ttf
        install -Dm644 ${
          pkgs.fetchurl {
            url = "https://gitlab.winehq.org/wine/wine/-/raw/wine-10.0/fonts/tahomabd.ttf";
            hash = "sha256-wpNCupmgT5gxk3VvAett6Ub9TTO6C7cGGv8R5whxtvI=";
          }
        } $out/share/fonts/truetype/tahomabd.ttf
      '';
      openSceneFonts = [
        pkgs.liberation_ttf
        pkgs.carlito
        pkgs.caladea
        pkgs.cascadia-code
        selawik
        pkgs.comic-neue
        wine-tahoma
      ];
      # The real core web fonts (Arial, Verdana, Comic Sans MS, Times New Roman, Courier New, Georgia, Impact, Trebuchet MS):
      # nixpkgs' corefonts unpacks Microsoft's own installers, the only form their licence lets anyone pass on, so nothing
      # here ships a Microsoft font. It is unfree: this one package (and nothing else) is allowed for the app's fonts, so
      # `nix build` works without `allowUnfree`; it builds locally (no binary cache serves unfree packages).
      corefonts =
        (import nixpkgs {
          inherit system;
          config.allowUnfreePredicate = p: lib.getName p == "corefonts";
        }).corefonts;
      fontDirs = fonts: lib.concatMapStringsSep ":" (p: "${p}/share/fonts") fonts;

      # 1) React UI → static dist/.
      ui = pkgs.buildNpmPackage {
        pname = "liascape-ui";
        inherit version;
        src = ./app/ui;
        npmDepsHash = "sha256-uURo0vuuvzv5cMW8xvZImZLvQUhY4sET72bA/4l79Cw=";
        npmBuildScript = "build";
        installPhase = ''
          runHook preInstall
          mkdir -p $out
          cp -r dist/. $out/
          runHook postInstall
        '';
      };

      # 2) C# .NET 10 backend (headless web API + CLI). Self-contained so it carries its own runtime.
      backend = dotnetPkgs.buildDotnetModule {
        pname = "liascape-backend";
        inherit version;
        src = ./src/backend;
        projectFile = "liascape-backend.csproj";
        nugetDeps = ./deps.json;
        dotnet-sdk = dotnetPkgs.dotnet-sdk_10;
        dotnet-runtime = dotnetPkgs.dotnet-runtime_10;
        selfContainedBuild = true;
        runtimeId = "linux-x64";
        # the csproj's AssemblyName: the executable is `liascape-backend`
        executables = [ "liascape-backend" ];
      };

      # 3) LWE (linux-wallpaperengine) `next-v2` core — the scene worker's renderer.
      # third_party/lwe/PIN is the single source of truth: the owner's fork at `rev` = upstream's
      # pinned `next-v2` commit (`base`) + our patches as commits (patches/lwe/*.patch is the same set
      # as `git format-patch`; `scripts/lwe.sh verify` proves it). Fetched by hash, submodules
      # included; only the `linux-wallpaperengine-core` target is built (no CEF/webhelper, no GLFW
      # frontend). Output: lib/liblinux-wallpaperengine-core.so* + include/linux-wallpaperengine/*.h
      # = what `LIASCAPE_LWE_CORE_DIR` points at.
      lwePin = builtins.fromJSON (builtins.readFile ./third_party/lwe/PIN);
      lwe-src = pkgs.fetchFromGitHub {
        owner = lwePin.owner;
        repo = lwePin.name;
        rev = lwePin.rev;
        hash = lwePin.nix_hash;
        fetchSubmodules = true;
      };
      lwe-core = pkgs.stdenv.mkDerivation {
        pname = "lwe-core";
        version = "${lwePin.version}-${builtins.substring 0 7 lwePin.rev}";
        src = lwe-src;
        nativeBuildInputs = [
          pkgs.cmake
          pkgs.pkg-config
        ];
        buildInputs = [
          pkgs.SDL2
          pkgs.freetype
          # text objects: `systemfont_*` and glyphs the scene's font lacks are looked up through fontconfig
          pkgs.fontconfig
          # text shaping (GPOS kerning, ligatures), as WE shapes with HarfBuzz
          pkgs.harfbuzz
          pkgs.glm
          pkgs.lz4
          pkgs.zlib
          pkgs.libGL
          # video textures: demux and decode (with NVDEC / VAAPI / Vulkan), the CUDA frames' device
          pkgs.ffmpeg
        ];
        cmakeFlags = [
          "-DWPBUILD_CORE=ON"
          "-DWPBUILD_WEBHELPER=OFF"
          "-DWPBUILD_FRONTEND=OFF"
          "-DWPBUILD_DEVVIEWER=OFF"
          "-DWPBUILD_TESTS=OFF"
          "-DWPBUILD_VERSION_OVERRIDE=${lwePin.version}"
        ];
        # the core *target* only: `all` would compile the dev-viewer/webhelper OBJECT libraries,
        # which are declared before their option gate and need GLFW/CEF headers
        buildPhase = ''
          runHook preBuild
          cmake --build . --target linux-wallpaperengine-core -j$NIX_BUILD_CORES
          runHook postBuild
        '';
        installPhase = ''
          runHook preInstall
          mkdir -p $out/lib $out/include/linux-wallpaperengine
          cp -P lib/liblinux-wallpaperengine-core.so* $out/lib/
          cp ../include/linux-wallpaperengine/*.h generated/version.h $out/include/linux-wallpaperengine/
          echo ${lwePin.rev} > $out/REV
          runHook postInstall
        '';
      };

      # 3b) liascape-player (Rust): the compositor that plays every wallpaper. See docs/player/architecture.md and
      # .claude/rules/player/core.md. bindgenHook + pkg-config: the libmpv FFI.
      liascape-player = pkgs.rustPlatform.buildRustPackage {
        pname = "liascape-player";
        inherit version;
        src = ./src/player;
        cargoLock.lockFile = ./src/player/Cargo.lock;
        nativeBuildInputs = [
          pkgs.pkg-config
          pkgs.rustPlatform.bindgenHook
          pkgs.makeWrapper
        ];
        buildInputs = [
          pkgs.mpv-unwrapped
          pkgs.wayland
          pkgs.libGL
          pkgs.libxkbcommon
          pkgs.pipewire
          # liascape-switcher's text: the app's fonts and their fallbacks (src/bin/liascape-switcher/text.rs)
          pkgs.fontconfig
        ];
        # the suite is ours to run (scripts/test-player.sh): its timing tests would fail an install on a busy machine
        doCheck = false;
        # feature `lwe` (default): liascape-scene-worker links LWE's core (build.rs; RUNPATH = this)
        LIASCAPE_LWE_CORE_DIR = "${lwe-core}";
        # libmpv's nvdec hwdec needs the NVIDIA proprietary driver's libcuda.so.1, which on
        # NixOS lives outside the Nix store at /run/opengl-driver/lib (the standard impure
        # GPU-driver mount `hardware.nvidia` provides) — buildInputs can't express that. --prefix
        # (not --set) so a caller's own LD_LIBRARY_PATH is extended, not clobbered; harmless on
        # non-NVIDIA machines (the path simply doesn't exist, so the prefix contributes nothing).
        # LIASCAPE_SCENE_FONT_DIRS: the scene fonts above, for every scene worker the player starts (a caller's own value wins).
        postInstall = ''
          wrapProgram $out/bin/liascape-player --prefix LD_LIBRARY_PATH : /run/opengl-driver/lib \
            --suffix PATH : ${pkgs.ffmpeg}/bin \
            --set-default LIASCAPE_SCENE_FONT_DIRS ${fontDirs (openSceneFonts ++ [ corefonts ])}
        '';
      };

      # 3c) liascape-tray (Rust): the tray icon, a StatusNotifierItem the backend starts (src/tray/, pure Rust: zbus).
      liascape-tray = pkgs.rustPlatform.buildRustPackage {
        pname = "liascape-tray";
        inherit version;
        src = ./src/tray;
        cargoLock.lockFile = ./src/tray/Cargo.lock;
        # its suite is ours to run too (scripts/test-tray.sh): it waits on real timers
        doCheck = false;
      };

      # 4) Electron shell sources (plain JS; electron comes from nixpkgs (`electron` above), not the bundled
      # prebuilt which can't dlopen its libs on NixOS). Only the runtime files, the same list install.sh stages: the
      # UI matrix's probes and CDP helpers stay in the repo.
      shellSrc = pkgs.runCommand "liascape-shell-src" { } ''
        files="$(bash ${./scripts/shell-runtime-files.sh} ${./app/shell})" || exit 1
        while read -r f; do install -Dm644 ${./app/shell}/$f $out/$f; done <<< "$files"
      '';

      liascape = pkgs.stdenvNoCC.mkDerivation {
        pname = "liascape";
        inherit version;
        dontUnpack = true;
        nativeBuildInputs = [ pkgs.makeWrapper ];

        # The same layout install.sh makes (scripts/liascape resolves libexec/ + lib/ relative to itself):
        # bin/liascape, libexec/liascape/<the internal executables>, lib/liascape/{ui,shell,transitions}.
        installPhase = ''
          runHook preInstall
          mkdir -p $out/bin $out/libexec/liascape $out/lib/liascape $out/share/applications

          # transitions assets (shaders + manifest + preview frames), the UI bundle, the Electron shell
          cp -r ${./transitions} $out/lib/liascape/transitions
          ln -s ${ui} $out/lib/liascape/ui
          ln -s ${shellSrc} $out/lib/liascape/shell

          # the internal executables, off PATH (the player finds its scene worker next to its own exe too)
          ln -s ${backend}/bin/liascape-backend $out/libexec/liascape/liascape-backend
          ln -s ${liascape-player}/bin/liascape-player $out/libexec/liascape/liascape-player
          ln -s ${liascape-player}/bin/liascape-scene-worker $out/libexec/liascape/liascape-scene-worker
          ln -s ${liascape-player}/bin/liascape-switcher $out/libexec/liascape/liascape-switcher
          ln -s ${liascape-tray}/bin/liascape-tray $out/libexec/liascape/liascape-tray

          # the one command: bare = the app (nixpkgs' electron — the bundled prebuilt can't load its libs
          # here), `liascape <command>` = the backend's CLI, `liascape ctl …` = the player's
          install -Dm755 ${./scripts/liascape} $out/bin/liascape
          patchShebangs $out/bin/liascape
          wrapProgram $out/bin/liascape \
            --set-default LIASCAPE_ELECTRON ${electron}/bin/electron \
            --prefix PATH : ${lib.makeBinPath runtimeTools}

          cat > $out/share/applications/liascape.desktop <<EOF
          [Desktop Entry]
          Name=Liascape
          Comment=Live wallpaper manager (Wayland)
          Exec=$out/bin/liascape
          Icon=liascape
          Type=Application
          Categories=Utility;
          Keywords=wallpaper;live wallpaper;animated;video;scene;Wallpaper Engine;Wayland;
          StartupWMClass=liascape
          EOF
          # the quick switcher's hidden entry (scripts/install.sh writes the same): KWin before Plasma 6.8 takes a
          # screenshot only for a program an entry like this names, by its Exec's real path
          cat > $out/share/applications/liascape-switcher.desktop <<EOF
          [Desktop Entry]
          Type=Application
          Name=Liascape quick switcher
          Comment=Pick a wallpaper on screen (bind "liascape switcher" to a key)
          Exec=$out/libexec/liascape/liascape-switcher
          Icon=liascape
          NoDisplay=true
          X-KDE-DBUS-Restricted-Interfaces=org.kde.KWin.ScreenShot2
          EOF
          # the scalable icon and its hicolor PNGs (48–512), the same list install.sh installs
          bash ${./scripts/install-icons.sh} $out/share/icons ${./app/icon}

          runHook postInstall
        '';

        meta = {
          description = "Live wallpaper manager for Wayland (video + Wallpaper Engine scenes)";
          homepage = "https://github.com/Kryxzort/liascape";
          platforms = [ "x86_64-linux" ];
          mainProgram = "liascape";
        };
      };
    in
    {
      packages.${system} = {
        inherit
          ui
          backend
          lwe-core
          liascape-player
          liascape-tray
          liascape
          test-pipewire
          ;
        default = liascape;
      };
      apps.${system}.default = {
        type = "app";
        program = "${liascape}/bin/liascape";
      };

      # Dev shell for hot-reload (scripts/dev.sh: Vite HMR + `dotnet watch` + `cargo build` for
      # liascape-player). `inputsFrom` the backend + liascape-player derivations gives this shell their
      # EXACT build env — pkg-config path AND the stdenv cc wrapper's RPATH injection, so `cargo`/`rustc`
      # resolve the same mpv-unwrapped/wayland/libGL/pipewire liascape-player links against. Plus
      # dotnet-sdk_10 + node + the runtime tools the dev backend shells out to. On NixOS the systemd dev units run
      # `nix develop -c …`; run the whole thing with `nix develop -c bash scripts/dev.sh`.
      devShells.${system}.default = pkgs.mkShell {
        inputsFrom = [
          backend
          liascape-player
          lwe-core # cmake + SDL2/freetype/glm/lz4/zlib/GL: `scripts/lwe.sh build` for patch work
        ];
        packages = [
          dotnetPkgs.dotnet-sdk_10
          pkgs.nodejs
          pkgs.cargo
          pkgs.rustc
          pkgs.clippy
          pkgs.rustfmt
          pkgs.rust-analyzer
          pkgs.sccache
          pkgs.mold
          pkgs.cargo-nextest
          # language servers for editors and Claude Code's code-intelligence plugins (rust-analyzer is above)
          pkgs.csharp-ls
          pkgs.typescript-language-server
          pkgs.typescript
          electron
          # scripts/test-switcher.sh: a private headless Sway (layer-shell, screencopy, a virtual keyboard and pointer),
          # keys typed and clicks made into it, its screen read back
          pkgs.sway
          pkgs.wtype
          pkgs.wlrctl
          pkgs.grim
          # …and counts what the switcher's listing opens (its clip store read once)
          pkgs.strace
          # …and a private headless KWin (no screencopy: the switcher copies the desktop through its screenshot). Its
          # binary alone: kwin in `packages` would bring its propagated -dev outputs and half of Plasma with them.
          (pkgs.runCommand "kwin-wayland" { } ''
            mkdir -p $out/bin
            ln -s ${pkgs.kdePackages.kwin}/bin/kwin_wayland $out/bin/kwin_wayland
          '')
        ] ++ runtimeTools;
        DOTNET_ROOT = "${dotnetPkgs.dotnet-sdk_10}/share/dotnet";
        # the app's Electron for the launcher, scripts/agent-window.sh and the UI matrix (scripts/test-ui-matrix.sh)
        LIASCAPE_ELECTRON = "${electron}/bin/electron";
        # Shared compile cache (~/.cache/sccache): every git worktree (one per agent) has its own
        # target/, so without it each one recompiles all dependencies from scratch.
        # The server one rustc call starts serves every build until it idles out, and it keeps that call's TMPDIR for
        # its temp files; a test run's (scripts/test-player.sh) or `nix develop`'s own nix-shell.* folder is deleted
        # while it lives on, and then every Rust build on the machine fails "sccache: Failed to create temp dir".
        # sccache has no setting of its own for that folder, so every call (the server-starting one among them) gets a
        # stable one; rustc's temp files land there too, nothing reads TMPDIR at compile time.
        # Guard: scripts/test-sccache-tmpdir.sh
        RUSTC_WRAPPER = "${pkgs.writeShellScript "liascape-sccache" ''
          d=/tmp/liascape-sccache-$(${pkgs.coreutils}/bin/id -u)
          [ -d "$d" ] || ${pkgs.coreutils}/bin/mkdir -m 700 "$d" 2>/dev/null
          # not under $HOME (a suite's private HOME is deleted too); a folder another user made, or a link, is never
          # used: sccache then keeps the caller's TMPDIR
          if [ -d "$d" ] && [ ! -L "$d" ] && [ -O "$d" ]; then export TMPDIR=$d; fi
          exec ${pkgs.sccache}/bin/sccache "$@"
        ''}";
        # mold links several times faster than the default linker; dev shell only (the package build keeps the default)
        CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUSTFLAGS = "-C link-arg=-fuse-ld=mold";
        # `cargo build` links liascape-scene-worker against the pinned core (feature `lwe`, default).
        # Patch work on LWE: `LWE_DEV_SRC=<fork checkout> bash scripts/lwe.sh build`, then
        # LIASCAPE_LWE_CORE_DIR=$PWD/build/lwe-core for cargo (UPSTREAM.md § linux-wallpaperengine).
        LIASCAPE_LWE_CORE_DIR = "${lwe-core}";
        # a dev build's scene workers get the package's open scene fonts; corefonts stays out (entering the shell would
        # fetch Microsoft's installers first), so a dev player shows Arial with Liberation Sans unless the system has it
        LIASCAPE_SCENE_FONT_DIRS = fontDirs openSceneFonts;
      };
    };
}
