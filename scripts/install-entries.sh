#!/bin/bash
# Writes the desktop entries of an install.sh install (the flake writes its own: a Nix store path never needs quoting): the
# app's, and the quick switcher's own, never shown in a menu. KWin (KDE Plasma before 6.8) takes a screenshot only for a
# program whose desktop entry asks for its interface, the entry whose Exec resolves to the caller's executable; the switcher
# copies the desktop behind it that way for its blur (src/player/src/bin/liascape-switcher/kwin_capture.rs).
# Usage: scripts/install-entries.sh <applications dir> <liascape's path> <liascape-switcher's path>
# Guard: scripts/test-autostart.sh § installed
set -e
[ $# = 3 ] || { echo "usage: install-entries.sh <applications dir> <liascape's path> <liascape-switcher's path>" >&2; exit 2; }
DEST=$1

# One argument of an Exec line as the Desktop Entry spec wants it, the same as the backend's for the autostart entry
# (src/backend/Helpers/Autostart.cs DesktopArg): unquoted, a space in the install folder ends the program's name there and
# the menu can't start it. `%` is doubled; one with a reserved character goes in double quotes with `"`, a backtick, `$`
# and `\` escaped, then every backslash written twice (the string escape is read first). A control character can't be
# written at all.
desktop_arg() {
  local v=${1//%/%%} special=$'[ "\'\\\\><~|&;$*?#()`]'
  if [[ $v == *[[:cntrl:]]* ]]; then
    echo "install-entries.sh: a desktop entry can't hold the control character in this path: $1" >&2
    return 1
  fi
  if [[ ! $v =~ $special ]]; then printf '%s' "$v"; return; fi
  printf '"%s"' "$(printf '%s' "$v" | sed -e 's/["`$\\]/\\&/g' -e 's/\\/\\\\/g')"
}
APP=$(desktop_arg "$2")
# GLib (GNOME's menu, `gio launch`) looks for the program before turning `%%` back into `%`, and drops the entry: `env`
# starts such a one, the path an argument. Never the switcher's: KWin matches its Exec to the program itself, and nothing
# launches it. The backend does the same for the autostart entry (Autostart.cs DesktopProgram).
[[ $2 != *%* || $2 == *=* ]] || APP="env $APP"
SWITCHER=$(desktop_arg "$3")

mkdir -p "$DEST"
cat > "$DEST/liascape.desktop" <<EOF
[Desktop Entry]
Name=Liascape
Comment=Live wallpaper manager (Wayland)
Exec=$APP
Icon=liascape
Type=Application
Categories=Utility;
Keywords=wallpaper;live wallpaper;animated;video;scene;Wallpaper Engine;Wayland;
StartupWMClass=liascape
EOF
cat > "$DEST/liascape-switcher.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Liascape quick switcher
Comment=Pick a wallpaper on screen (bind "liascape switcher" to a key)
Exec=$SWITCHER
Icon=liascape
NoDisplay=true
X-KDE-DBUS-Restricted-Interfaces=org.kde.KWin.ScreenShot2
EOF
