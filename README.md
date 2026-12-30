<p align="center"><img src="app/icon/liascape-night.svg" alt="" width="128"></p>

# Liascape

Liascape is a Linux app that puts wallpapers on your Wayland desktop.
The idea may sound simple, but the execution isn't.
Liascape goes further than any wallpaper app has gone. Ever.

**Liascape supports:**
- Videos
- GIFs
- Pictures
- Wallpaper Engine scenes
- Wallpaper Engine and Lively Wallpaper web wallpapers (coming soon)

## This is the last wallpaper app you'll ever need

The sheer overengineering has already added everything.

Browse and download from Wallpaper Engine's Workshop, MoeWalls, DesktopHut, Wallhaven and more!
Got your own videos, GIFs and pictures? Import a folder (or keep one watched so new files show up by themselves), drop
files on the window, or paste a link.
Lively Wallpaper packages (a folder or `.zip`) import the same way when they hold a video, GIF or picture.

![Browsing the Wallpaper Engine Workshop](docs/readme/browse-workshop.png)

### Want cool transitions?

Sure, 122 of them.
Unlike Wallpaper Engine, ours don't freeze the current wallpaper on its last frame.
Unlike other Linux wallpaper apps, you don't need a PNG: use them on scenes, videos, GIFs or whatever your heart desires.

![Transitions](docs/readme/transitions.gif)

### Make playlists

<!-- stand-in until the animations are refined further -->
![The playlist bar](docs/readme/playlist-bar.gif)

The playlist bar's cards rise and grow under your pointer, like a macOS dock, so you can look cool while changing your wallpaper.
Create, save, load, rename and delete playlists, and override the global settings with per-playlist ones!
Find the wallpaper that's playing with the click of a button.
Everything's thought of.

### Got more than one screen?

Show the same wallpaper on all of them, spread one picture across them, or give each its own wallpaper or playlist.
Pick a screen at the top of the window, and whatever you click in your library goes there.
Click its picture to name it, set its volume, speed, fit and scene frame rate, or keep scenes off it. All's picture opens the settings for all of them, where you drag your screens into the order they stand in.
A wallpaper can have its own volume, speed and scene options on each screen too: right-click it and pick "Set per screen".

### Filter through wallpapers

<img src="docs/readme/filters.gif" alt="Filters" height="540">

### Make it behave how you want

Normalize audio, auto-mute wallpapers or pause them behind windows: the choice is yours.

![Settings](docs/readme/settings.png)

### Tinker with your wallpapers without limits!

<!-- stand-in until the sidebar rework -->
<img src="docs/readme/scene-sidebar.gif" alt="A scene's sidebar" height="540">

## Quirks

Uh, some things do get a bit quirky sometimes, but do I blame them? No.

- **Scene compatibility isn't perfect.**
  A lot of effort has gone into making it better than the upstream [linux-wallpaperengine](https://github.com/Almamu/linux-wallpaperengine), but I can't guarantee perfection.
  If you notice a difference between how Wallpaper Engine renders a scene and how Liascape does, please open an issue. I'd love to fill in the gaps.
- **Windows fonts don't look perfect by default.**
  I can't legally ship Windows fonts in the repo, so you'll have to get them yourself in **very legal and ethical ways!**
  If Liascape can't find a Windows font on your computer, it uses a look-alike with a similar feel.
- **Steam shows you as playing Wallpaper Engine.**
  Workshop downloads through the Steam app (the default way) need you to own Wallpaper Engine, because Liascape poses as Wallpaper Engine to make Steam download the wallpapers. While it does that, Steam also shows you as playing it.
  The status lasts from your first Workshop download until a few seconds after you close Liascape's window.
  Don't want that? Pick "Subscribe with Steam login" in Settings → Getting Workshop wallpapers and sign in to Steam there instead.

## Okay, but how do I use it!?

Simple:

1. [Install Liascape](#install).
2. Open it (`liascape`, or from your app launcher) and embrace the beautiful UI.
3. Pick a way in from the welcome: download your cute wallpapers from the Workshop or the Browse tab, or bring your own files.
4. Tinker with the wallpapers to your heart's content.
5. Set Liascape's settings however you see fit.
6. Turn on **Start with your desktop** in Settings, so your wallpaper comes back when you log in.
   If your compositor doesn't run autostart entries (plain Hyprland or Sway, for example), Settings tells you and gives you the line to add to its config.
7. Done!

Want keybinds? Every action is a command (`liascape next`, `liascape toggle-mute` and so on), and Settings → Keyboard shortcuts lists them all with a Copy button. With more than one screen, `next`, `previous`, `random` and `toggle-loop-current` take `--screen <name, connector, focused or all>` to act on one of them (`focused`, the screen you are on, works on Hyprland and Sway).

### Quick switcher

`liascape switcher` pops up a carousel of your wallpapers over a dimmed, blurred desktop, even with the app closed.
Settings → Look & feel → Quick switcher background picks what shows behind it instead: the desktop blurred (how strongly), the desktop dimmed (how much), or the playing wallpaper on its own.
It opens on the wallpaper playing now, with your playlist around it in its play order: what already played to the left, what plays next to the right, in the order it will (shuffled too). With no playlist it lists your library, the recently played ones to the left.
With more than one screen, "Keybinds act on" (in the settings of All in the top bar's screen carousel) decides which one it shows and plays on: a screen with its own wallpaper gets its own playlist and what plays there.
Left / Right, the mouse wheel or a click pick one; typing searches your whole library (with your input method too: Japanese, Chinese and Korean titles work where the compositor offers one); Enter (or clicking the centre card) plays it; Esc or a click outside closes it.
Down opens a fullscreen grid of the playlist, where the arrows move both ways; Tab switches it to your whole library (the playlist's cards marked) and back, and Up from the top row or Esc returns to the carousel.
Ctrl+Tab steps through your saved playlists in the carousel and the grid alike; Enter on a saved playlist's card plays that playlist from it.
Bind it to a key in your compositor:

- **Hyprland:** in `hyprland.lua`, `hl.bind("SUPER + W", hl.dsp.exec_cmd("liascape switcher"))`, and `hl.layer_rule({ match = { namespace = "^liascape-switcher$" }, no_anim = true })` so it opens without Hyprland's own animation (a version that still reads `hyprland.conf`: `bind = SUPER, W, exec, liascape switcher`, plus a `no_anim` layer rule for the namespace `liascape-switcher`)
- **Sway:** `bindsym $mod+w exec liascape switcher`
- **KDE Plasma:** System Settings → Shortcuts → Add New → Command or Script, command `liascape switcher`. The desktop behind is blurred through KWin's own screenshot; an AppImage on Plasma older than 6.8 only dims it (KWin there lets only installed programs take screenshots).
- **GNOME:** not supported: GNOME has no layer-shell for overlays like this one.

Pressing the key again while it's open closes it.

Liascape also puts an icon in your bar's tray: right-click it to pause, switch wallpapers, mute or start a playlist, scroll over it for the volume, even with the window closed; left-click opens the app.
Don't want it? Turn off **Show a tray icon** in Settings → Startup.

The rest you'll learn by using Liascape.

## Install

As with any other application, Liascape depends on 24 packages (and 422 more that npm and Cargo fetch for you while it builds).

**You'll need:**
- A Wayland compositor that supports wlr-layer-shell, such as Hyprland, Sway or KDE Plasma. GNOME doesn't (deserved af, stop using GNOME), so Liascape can't draw a wallpaper there.
- An x86-64 machine.
- PipeWire 1.0.5 or newer. Ubuntu 24.04, Debian 13 and current rolling distros have it; Ubuntu 22.04's and Debian 12's own are too old (on 22.04, PipeWire's own PPA works).

**Optional, for the features that use them:**
- **Wallpaper Engine** (bought on Steam and installed): needed for its scenes and for Workshop downloads. Videos, GIFs, pictures, MoeWalls and DesktopHut work without it.
- **Steam**: for Workshop downloads. Liascape asks the running Steam app by default; you can sign in to Steam inside Liascape instead (Settings → Getting Workshop wallpapers).
- **playerctl**: a backup for "Only mute for media players", only used when Liascape can't listen to your audio itself (Settings tells you when).
- **xdg-utils**: to open a wallpaper in your default app.
- **libsecret** (`secret-tool`): keeps your Steam sign-in in the system keyring instead of a file only you can read.
- **Windows fonts or their look-alikes**: for scenes that use them (see Quirks).

If something a feature needs is missing, Settings tells you at the top: what doesn't work and why.

<details>
<summary><b>Any distro: the AppImage</b></summary>

One file that brings Electron, mpv, FFmpeg and the rest with it. It runs on any distro as new as Ubuntu 22.04, and it
only needs what a desktop already has: your graphics drivers, PipeWire, fontconfig and GTK 3 (for the
window). Downloads come with the first release; until then, build it yourself (no root needed, and the first build
takes a while since it compiles mpv and FFmpeg):

```bash
git clone https://github.com/Kryxzort/liascape.git
cd liascape
bash scripts/build-appimage.sh
./liascape-x86_64.AppImage
```

</details>

<details>
<summary><b>NixOS and Nix</b></summary>

The flake brings everything with it, Electron and ffmpeg included. You need flakes enabled
(`nix.settings.experimental-features = [ "nix-command" "flakes" ];`).

```bash
nix run github:Kryxzort/liascape             # try it without installing
nix profile install github:Kryxzort/liascape # install it
```

The first install compiles Liascape on your PC, so give it a while.

Or add it to your system config:

```nix
# flake.nix
inputs.liascape.url = "github:Kryxzort/liascape";

# your configuration
environment.systemPackages = [ inputs.liascape.packages.${pkgs.system}.default ];
```

To install from a clone instead (your own changes, say), run `nix profile install .` in it; `git add` new files first, or
Nix doesn't see them. `scripts/install.sh` isn't for NixOS. To work on the code, `nix develop` gives you a shell with every
build dependency.

</details>

<details>
<summary><b>Arch</b></summary>

```bash
sudo pacman -S --needed base-devel rust clang cmake git wayland libxkbcommon libglvnd mpv pipewire libpulse sdl2 \
  freetype2 fontconfig harfbuzz glm lz4 zlib ffmpeg dotnet-sdk aspnet-targeting-pack nodejs npm
paru -S --needed electron45-bin   # or any AUR helper
```

Optional, for scenes that use Windows fonts (look-alikes, then the real ones):

```bash
paru -S --needed ttf-liberation ttf-carlito ttf-caladea ttf-cascadia-code ttf-selawik ttf-comic-neue ttf-tahoma ttf-ms-fonts
```

Then [build it](#then-build-it).

</details>

<details>
<summary><b>Debian / Ubuntu</b></summary>

```bash
sudo apt install build-essential pkg-config cargo rustc libclang-dev libwayland-dev libegl-dev libmpv-dev \
  libpipewire-0.3-dev cmake git libsdl2-dev libfreetype-dev libfontconfig-dev libharfbuzz-dev libglm-dev liblz4-dev \
  zlib1g-dev libavformat-dev libavcodec-dev libswresample-dev libswscale-dev libavutil-dev libgl-dev ffmpeg \
  libxkbcommon-dev pulseaudio-utils dotnet-sdk-10.0 nodejs npm
```

Liascape needs Rust 1.89 and Node.js 22.12, or newer. If your release's `rustc` is older, install Rust with [rustup](https://rustup.rs) instead; if its `nodejs` is, get Node.js from [nodejs.org](https://nodejs.org/en/download).

There's no Electron package here, so the install script brings Liascape's own copy of Electron 45 (about 300 MB), the
way Discord and VS Code bring theirs. If you already have an `electron45` binary on your `PATH`, it uses that instead.
If your release has no .NET 10 package, leave `dotnet-sdk-10.0` out of the line above (or it installs nothing) and
install the SDK for your user with Microsoft's `dotnet-install.sh`.

Then [build it](#then-build-it).

</details>

<details>
<summary><b>Fedora</b></summary>

```bash
sudo dnf install gcc gcc-c++ make pkgconf cargo rust clang-devel wayland-devel mesa-libEGL-devel mpv-libs-devel \
  pipewire-devel cmake git SDL2-devel freetype-devel fontconfig-devel harfbuzz-devel glm-devel lz4-devel zlib-devel \
  ffmpeg-free-devel ffmpeg-free libglvnd-devel libxkbcommon-devel pulseaudio-utils dotnet-sdk-10.0 nodejs npm
```

There's no Electron package here, so the install script brings Liascape's own copy of Electron 45 (about 300 MB), the
way Discord and VS Code bring theirs. If you already have an `electron45` binary on your `PATH`, it uses that instead.
If your release has no .NET 10 package, leave `dotnet-sdk-10.0` out of the line above (or it installs nothing) and
install the SDK for your user with Microsoft's `dotnet-install.sh`.

Then [build it](#then-build-it).

</details>

### Then build it

```bash
git clone https://github.com/Kryxzort/liascape.git
cd liascape
bash scripts/install.sh
```

This installs the `liascape` command to `~/.local/bin` with a desktop entry, so make sure `~/.local/bin` is on your
`PATH`. If a build package is missing, the script stops and prints the exact line to install it, and it says so if your
Rust or Node.js is too old (it doesn't check for .NET, so install that first). Run it again to update.

[contribution, issues and license section not written yet]

This README was written by an Emilia-obsessed meat bag, not a clanker. The same can't be guaranteed for the codebase (^﹏^)
