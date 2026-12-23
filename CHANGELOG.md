# Changelog

What changed for someone using Liascape, newest release first. The format is [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [0.1.0] - Unreleased

The first release.

### Added

- A wallpaper compositor of its own for Wayland, which plays every wallpaper on every monitor, keeps
  playing with the app closed, and starts again with your wallpaper if it crashes.
- Videos, GIFs and pictures as wallpapers; a looping video's sound loops without a gap.
- Wallpaper Engine scenes: particles, puppets, 3D models and lights, HDR and bloom, text, scripts, audio visualizers, the
  playing song and the mouse, with each scene's own properties changed live. Needs Wallpaper Engine installed.
- A file picker for a scene's picture slots: pictures, GIFs, and videos where the scene takes them.
- Wallpaper Engine presets as wallpapers of their own, and a list of a scene's presets in Browse.
- 122 transitions between any two wallpapers in three styles: Reveal, Frozen, and Full-live, where both keep playing.
- Browse: the Wallpaper Engine Workshop with search, filters, sorting, your favourites, comments and creators' lists;
  MoeWalls, DesktopHut and MotionBGs; the Wallpaper Engine folder on your disk.
- Workshop downloads through the Steam app, by signing in to Steam inside Liascape, or without subscribing.
- Importing files and folders, watched folders, files dropped on the window, and wallpapers from a pasted link.
- A library with search, filters, sorting, hidden wallpapers, box selection, and delete with Undo.
- Playlists: a bar whose cards rise and grow under your pointer, saved playlists with their own settings, and rotation on a timer, at a video's end, or between
  a minimum and a maximum play time, with separate timing for scenes and pictures.
- The quick switcher, `liascape switcher`: a carousel of your wallpapers on a key, with search.
- A tray icon to play, pause, switch, mute and start playlists, also with the window closed.
- A command for every action (`liascape next`, `liascape toggle-mute`, …), listed under Settings → Keyboard shortcuts to bind.
- Volume and speed per wallpaper, loudness normalization for videos and scenes, and auto-mute when other apps play audio.
- Pausing behind windows, a scene frame rate per monitor, easing off heavy scenes, and stopping or pausing when video
  memory runs low.
- Themes, and switches for the glow, animations, text shadow and the live wallpaper behind the app.
- "Start with your desktop", and a welcome page and tips on the first run.
- Install from the AppImage, the Nix flake, the PKGBUILD or the install script.

[0.1.0]: https://github.com/Kryxzort/liascape/releases/tag/v0.1.0
