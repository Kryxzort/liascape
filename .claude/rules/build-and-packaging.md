---
paths:
  - "scripts/liascape"
  - "scripts/install.sh"
  - "scripts/PKGBUILD"
  - "scripts/build-appimage.sh"
  - "scripts/appimage/**"
  - "scripts/test-appimage.sh"
  - "scripts/rootfs.sh"
  - "scripts/aur-publish.sh"
  - "scripts/test-aur-publish.sh"
  - "scripts/.SRCINFO"
  - "scripts/electron-bundle.sh"
  - "scripts/test-electron-bundle.sh"
  - "scripts/lwe.sh"
  - "scripts/dev.sh"
  - "scripts/dev-stop.sh"
  - "scripts/dev/**"
  - "flake.nix"
  - "flake.lock"
  - ".envrc"
  - "deps.json"
  - "third_party/lwe/**"
  - "app/shell/package.json"
  - "src/backend/liascape-backend.csproj"
  - "src/player/Cargo.toml"
---

# Build, packaging and the launcher

The install layout and every build knob are documented in the header of `scripts/install.sh` (read it); the launcher
is `scripts/liascape` (why a shell script: `docs/decisions.md` § Build & distribution).

## One build, one layout
- `scripts/install.sh` is the only imperative build: `PKGBUILD` and `scripts/build-appimage.sh` run it (`DESTDIR=… PREFIX=/usr`). Add a new file, dependency or helper there, not in a package script. The flake is the one exception: it builds the same layout declaratively — change both.
- `install.sh` preflights every toolchain before any side effect and hard-fails without liascape-player's (it plays every wallpaper: never a build without it). `--no-scenes` is the only optional part.
- The desktop entries come from `scripts/install-entries.sh`, which quotes a path for `Exec` (a folder with a space); never write an `Exec` path raw. An entry a launcher starts puts `env` before a path with `%` (GLib drops it otherwise), as the autostart entry does (`Autostart.cs` `DesktopProgram`). Guard: `scripts/test-autostart.sh` § installed.
- Internal executables go in `<prefix>/libexec/liascape/` (`LIBEXECDIR`; the PKGBUILD's is `/usr/lib`, so `/usr/lib/liascape/`: Arch's guidelines rule out `/usr/libexec`), never on `PATH`; only `bin/liascape` is user-facing. The launcher and the backend look in both.
- The launcher resolves everything from its own real path (`readlink -f`) and lets an already-set `LIASCAPE_*` win; keep it relocatable (install.sh, AppImage and the flake share it).
- CLI commands and flags (`liascape help` lists them; `Program.cs` parses them) may change freely before the first release (`CLAUDE.md` § Hard rules).

## The AppImage
- Build it inside an Ubuntu 22.04 tree (`scripts/build-appimage.sh`; `scripts/rootfs.sh` enters it with `unshare` and
  `chroot`, no container engine and no root): its glibc is the oldest the image runs on. Every download and build stays
  in `~/.cache/liascape/` (`rootfs/`, `appimage/`), never in the repo.
- Bundle the media stack built from the pins in `scripts/appimage/sources.txt` (`scripts/appimage/media.sh`): libmpv,
  FFmpeg with dav1d, libplacebo, libass with fribidi / harfbuzz / freetype, SDL2, lz4, libdisplay-info, Electron's
  libxkbcommon, and a static `ffmpeg` / `ffprobe`. Take the rest from the host: glibc, GL / EGL / Vulkan, Wayland,
  PipeWire (1.0.5 or newer: the image compiles against its headers, the pin in `sources.txt`), PulseAudio, VA-API, libdrm, fontconfig, zlib, libcuda, and .NET's
  libstdc++ and Electron's GTK / NSS. The image's own C++ (the LWE core needs GCC 13) links libstdc++ statically with
  its symbols hidden (`scripts/appimage/env.sh`). A new library the player or the LWE core links is built in `media.sh`
  or added to the host list in `scripts/appimage/smoke.sh`, which fails on any other. Its libmpv has no Lua: an mpv
  option only a Lua build knows (`ytdl`, `load-*`) is set best-effort (`SCRIPT_TRIMS` in `src/player/src/sources/mpv.rs`).
- Give every bundled library an `$ORIGIN` RUNPATH beside what loads it (`scripts/appimage/bundle.sh`); never set
  `LD_LIBRARY_PATH` in `scripts/appimage/AppRun` (it would reach every program the app starts). AppRun puts the image's
  `ffmpeg` / `ffprobe` first on `PATH` and passes Electron `--no-sandbox` (`LIASCAPE_ELECTRON_NO_SANDBOX=1`, read by
  the launcher) only where unprivileged user namespaces are refused: an image can't carry a setuid sandbox helper.
  Guard: `scripts/test-appimage.sh`.
- A libmpv patch goes in patches/mpv/ as a `.patch` file (applied in order to the pinned release; `LIASCAPE_MPV_SRC=<tree>`
  builds another tree instead). The PKGBUILD and the flake use the distro's mpv: a patch they need takes its own route.

## The AUR package
- Regenerate `scripts/.SRCINFO` whenever `scripts/PKGBUILD` changes; `bash scripts/aur-publish.sh --check` compares
  them (makepkg, or makepkg in an Arch tree). Only the maintainer uploads (`bash scripts/aur-publish.sh --push`); the
  staged commit always sits on the AUR's latest. Guard: `scripts/test-aur-publish.sh`.

## Electron
- The launcher's order: `LIASCAPE_ELECTRON`, then `electron45`, then the copy `install.sh` bundles into `lib/liascape/electron/`, then a plain `electron` on PATH (it may be another major, so one installed after the bundle never takes over). Use the system's where there is one: the PKGBUILD's `electron45` depend (Arch's convention; it sets `LIASCAPE_BUNDLE_ELECTRON=0`), the flake's `electron` binding and the devShell's `LIASCAPE_ELECTRON`. Elsewhere `install.sh` bundles `app/shell`'s lockfile Electron when none of the three is there at install time; `electron45` counts by its name, a plain `electron` only when `electron --version` reports the lockfile's major (another major, or one that fails to run, counts as none, and `--dry-run` says why) (`scripts/electron-bundle.sh`, Guard: `scripts/test-electron-bundle.sh`), and a reinstall replaces or removes it; the AppImage gets the same copy (`LIASCAPE_BUNDLE_ELECTRON=1`). Never bundle where a system Electron exists: the prebuilt can't load its libs on NixOS and adds ~300 MB; NixOS never reaches this path (the flake), and the size lands only where nothing else would run the window.
- One supported major everywhere, the bundled copy included: the flake's `electron_45`, `app/shell/package.json` + its lockfile with the exact-version `allowScripts` entry, the launcher's and PKGBUILD's `electron45` name, and the AppImage move together; nixpkgs fails to evaluate an EOL major (insecure), so move rather than allow it. Never below 42 — older Chromium crash-loops the GPU process on NVIDIA with kernel ≥ 6.12.
- The shell's Chromium profile is `~/.config/liascape-shell`, apart from the backend's `~/.config/liascape`.

## Nix
- `liascape-player` is wrapped with `--prefix LD_LIBRARY_PATH : /run/opengl-driver/lib` (libmpv's nvdec needs NVIDIA's `libcuda.so.1`, outside the store).
- Run cargo through the devShell without the shell's stray `LD_LIBRARY_PATH`: `env -u LD_LIBRARY_PATH nix develop -c …` (`scripts/lwe.sh --nix` does this).
- The devShell's `RUSTC_WRAPPER` (`liascape-sccache`) runs sccache with its own TMPDIR (`/tmp/liascape-sccache-<uid>`): the one shared server keeps the TMPDIR of the call that started it, and a test run's or `nix develop`'s own folder is deleted while it lives on. Keep it a wrapper, never a bare `sccache`; a script needs no TMPDIR care of its own around a Rust build. Guard: `scripts/test-sccache-tmpdir.sh`.
- Don't run a blind `nix flake update`: diff the lock and build first.

## .NET
- Build and run the backend with .NET 10.0.15 or newer, never an older 10.0: its FileSystemWatcher stops for good, with no Error, once a folder is moved out of the watched tree and anything else happens there within about 2 ms (dotnet/runtime#133420), and `src/backend/Web/FolderWatch.cs` is left with its 60 s look.
- The flake's second input, `nixpkgs-dotnet`, brings only .NET (`dotnetPkgs`: the backend package and the dev shell), because the locked `nixpkgs` is older. Delete both once that one ships 10.0.15; `scripts/check-rules.sh` says when, and fails a flake whose backend would get an older one.
- A self-contained publish bundles 10.0.16 when its SDK knows nothing newer than 10.0.14 (`LiascapeFixedDotnet` in the csproj), and refuses to bundle an older one (`LiascapeRefuseOldDotnet`). `serve` logs its .NET, and warns below 10.0.15. Guard: `scripts/test-item-actions.sh` § moved out, `scripts/test-folder-import.sh` § watch.

## LWE core (scenes)
- Built from the owner's fork at the commit in `third_party/lwe/PIN`, with `patches/lwe/` on top, by `scripts/lwe.sh fetch prepare build check`. Patch and upstream policy: `UPSTREAM.md`.
- A cargo build that bakes a Nix store core into the worker's RUNPATH (the devShell's `LIASCAPE_LWE_CORE_DIR`, no `LIASCAPE_LWE_RPATH`) roots it: `build.rs` `root_core` points the indirect GC root `<target>/<profile>/lwe-core-gcroot` at it and re-points it when the core changes (a new pin), so a garbage collection never takes a built worker's core (every worker would exit 127) and an old core goes once no build dir names it. Guard: `src/player/tests/lwe_build.rs::worker_build_roots_its_core`.

## Dev stack
- `bash scripts/dev.sh` installs and starts the systemd user units `liascape-vite` (HMR :5173) and `liascape-watch` (`dotnet watch … serve`, :5174, media :5175) from `scripts/dev/`; `bash scripts/dev-stop.sh` stops them. Launch the app normally; `app/shell/main.js` detects Liascape's Vite by its marker header (`app/shell/vite-detect.js`).
- The release player and tray the dev stack runs stay current through `scripts/dev/native-builds.sh` (a crate built when a binary is missing or older than its sources): `dev.sh` in the foreground, `liascape-dev` on every start and `land-agent.sh` after a landing that touches `src/player` or `src/tray` in the background. It never starts, stops or signals a process; a playing player moves onto the new build through the backend's in-place upgrade. Guard: `scripts/test-dev-native.sh`, `scripts/test-land-agent.sh` § 7a.
- The dev backend keeps `serve.token` across `dotnet watch` restarts; Vite's dev-only `/__liascape/token` (`app/ui/vite.config.ts`) hands it to a page opened without `?token=`. A browser tab without Electron: `http://localhost:5173/?api=5174&token=$(cat ~/.config/liascape/serve.token)`.

## Binary resolution (backend)
- `PlayerStatus.ResolveBinary`: `LIASCAPE_PLAYER_BIN` → next to `liascape-backend` → `<prefix>/libexec/liascape/` → `<prefix>/lib/liascape/` → the repo's release build, then its debug build → `PATH`. A missing player is an error with its reason (`/player-engine` `available:false`, `/apply` refuses with it), never a fallback; it never crashes. Guard: `scripts/test-player-binary.sh`.
- `TrayHelper.ResolveBinary` finds `liascape-tray` the same way (`LIASCAPE_TRAY_BIN` first; the launcher exports it from libexec); a missing tray is logged (`tray: not started: …`) and reported by `/health/features` (`tray`: a warning on "Show a tray icon", in the summary while it is on); nothing else changes. Every install (install.sh, the flake, the PKGBUILD's `cargo fetch`, the AppImage through install.sh) builds `src/tray` with `--locked`.
