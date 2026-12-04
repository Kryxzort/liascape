#!/usr/bin/env bash
# Dev mode with hot reload. Starts two invisible background services (Vite HMR + dotnet watch)
# as systemd user units, then you just launch the app normally — main.js auto-detects Liascape's Vite on
# :5173 (its marker header, app/shell/vite-detect.js) and loads the UI with HMR (edits apply live, no rebuild, no Stop-hook). The C# backend is
# `dotnet watch -- serve` on a pinned port (5174), so .cs edits recompile in ~seconds without losing
# the open window.
set -e
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"  # physical path: a symlinked alias makes MSBuild delete its own outputs

# The dotnet-watch backend runs with WorkingDirectory=repo and finds this build through its repo-relative fallback
# (PlayerStatus.ResolveBinary), so no env wiring is needed. set -e aborts loudly if the toolchain is missing.
# The release player and tray: built when missing or older than their sources (`liascape-dev` and every landing that
# touches them do the same in the background: scripts/dev/native-builds.sh).
echo "==> building liascape-player and liascape-tray (what is missing or stale)"
bash "$ROOT/scripts/dev/native-builds.sh"

# The units' definitions live in-tree (scripts/dev/*.service, @ROOT@ = this checkout's physical path):
# (re)installed on every run, so a change to them reaches the running dev setup.
UNITS="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user"
mkdir -p "$UNITS"
for u in liascape-vite liascape-watch; do
  sed "s|@ROOT@|$ROOT|g" "$ROOT/scripts/dev/$u.service" > "$UNITS/$u.service"
done
systemctl --user daemon-reload
systemctl --user enable --now liascape-vite.service liascape-watch.service

echo "==> dev services:"
systemctl --user --no-pager --plain is-active liascape-vite.service liascape-watch.service || true
echo "    Vite HMR : http://localhost:5173"
echo "    backend  : 127.0.0.1:5174  (dotnet watch)"
echo ""
echo "Now launch the app (liascape, or your launcher) — it auto-uses HMR while these run."
echo "Logs : journalctl --user -fu liascape-vite   |   journalctl --user -fu liascape-watch"
echo "Stop : systemctl --user stop liascape-vite liascape-watch   (or: scripts/dev-stop.sh)"
