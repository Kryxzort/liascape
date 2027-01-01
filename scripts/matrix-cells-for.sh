#!/usr/bin/env bash
# Which UI-matrix cells a change can affect: `scripts/test-ui-matrix.sh --changed [<rev>]` runs only those.
# Prints FULL (run everything), NONE (the matrix covers nothing that changed) or a regex over cell names
# (`<state> × <control>`, the same as --only); why, per file, goes to stderr.
#
# Usage: scripts/matrix-cells-for.sh [--probe-cells | --probes] [<rev>]
#   no rev: the uncommitted change (staged + unstaged vs HEAD, plus untracked files) — "before I commit";
#   <rev>:  everything since it (e.g. the commit the last full run passed on).
#   --probe-cells: instead, the other probes' cells the change needs, a line a probe (scripts/land-agent.sh runs them all with
#   the matrix's in one parallel run, test-ui-matrix.sh --plan): an edited probe's (app/shell/probe-*.js but probe-matrix.js,
#   still in the tree) added and edited cells (scripts/edited-cells.py --patterns: none when it edits only set-up no cell
#   names, every cell of a new probe), never the whole of a probe it edits (whole probes are the nightly run's), and the cells
#   of the ones that alone guard a changed file or sit beside its matrix cells (`runs <probe> [<cells>]` in the arms below:
#   Welcome.tsx -> probe-firstrun.js, the filter column -> probe-filters.js, PlaylistBar.tsx -> its cells and probe-plbar.js's
#   ...). An arm whose text names a long probe (probe-sidebar.js, -steam.js, -layout.js) runs its named cells, not the whole.
#   A line is the file name alone (every cell: a new probe, or an arm that names none) or `<file><TAB><regex>` (only the
#   cells it matches, for --only). Their cells are no matrix cell, so the verdict alone says NONE for them:
#   the verdict names the matrix's own cells (probe-matrix.js), --probe-cells the other probes', and one changed file can give both
#   (Settings.tsx and PlaylistBar.tsx select matrix cells and other probes' named cells); the verdict is NONE when no arm adds a
#   matrix cell and none says FULL: only docs, or files that only other probes guard (--probe-cells lists those), changed. A diagnostic
#   (probe-preview.js ...) and the nightly probe-look.js are never listed. Guard: scripts/test-land-agent.sh § 5c.
#   --probes: the same probes' file names only, a line each: the contract of the land-agent.sh a branch is landed by
#   (the one already on lp-player), which runs each word as `--probe <word>`; a cell there would start as an app.
#
# Conservative on purpose: a file this table doesn't know, or one most of the app runs through (PlayerHelper,
# LiascapePlayerMedia, ServerHost, AppOps, the UI store/API/App, the whole Rust player, the transitions, the
# matrix's own runner/oracle), means FULL — the matrix exists to catch seams, and a narrow guess that misses
# one is worse than 20 minutes. The full run stays the gate before a merge or a release build.
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)"
cd "$ROOT"
PROBES=0; case "${1:-}" in --probe-cells) PROBES=1; shift ;; --probes) PROBES=names; shift ;; esac
REV=${1:-}

if [ -n "$REV" ]; then
  FILES=$(git diff --name-only "$REV" --)
else
  FILES=$( { git diff --name-only HEAD --; git ls-files --others --exclude-standard; } | sort -u)
fi

# control families (matched anywhere after "× ", so the seq:/seq3:/seq5: chains that contain them run too)
LIB='itemVol|itemSpd|playlistBarVol|trash|sel[A-Z]|cardToggle|cardApply|race:index|normalize|cli:volume'
PL='pl[A-Z]|playlistBar|race:playlist|shuffle|cardToggle'
SET='set:|g[A-Z]|globalDrag|appear|race:settings|cli:volume|autoMute|normalize'
AUTOMUTE='autoMute|mute'
MODAL='itemVol|itemSpd|playlistBarVol|selVol|previewDrag|globalDrag|cli:volume-up:modalOpen'
CARD='card|sel[A-Z]|trash|itemVol|itemSpd'
# the scene cells: every control on a scene, the scene switches, the GPU / VRAM settings
SCENE='[sS]cene|vram|next:[sv]→[sv]'
# keys while a slider is held (hooks/rangeDrag.ts) / numeric fields that snap on blur (components/NumInput.tsx)
KEYS='keys:'
NUM='num:|plTr'
# programs at the seams: the cover Signal, the start choice, parked rotation, the expert tier, a backend
# that comes and goes, the keybinds (program/ = the states programArmed / programHeld / coverHeld)
PROG='program|cover|plStart|parked|expert|restart:backend|cli:'

full=0; parts=(); probes=()
add() { parts+=("$1"); echo "  $2 → $1" >&2; }
# another probe's own file: no matrix cell, the probe runs its added and edited cells (scripts/edited-cells.py; every cell of
# a new probe, none for an edit only set-up no cell names makes, nothing for a deleted one). A probe with no cell function,
# judged by its one PROBE_<NAME> line (probe-plmenu.js), is one cell: an edit runs it. Guard: scripts/test-land-agent.sh § 5c
probe() {
  local b=${1#app/shell/} pat; echo "  $1 → nothing in the matrix (--probe $b: its added and edited cells)" >&2
  [ -f "$1" ] || return 0
  if grep -q 'PROBE_[A-Z]* ' "$1" && ! grep -qE '^\s*(const|let|async function|function) (cell|run)\b' "$1"; then probes+=("$b"); return 0; fi
  pat=$(python3 -I "$ROOT/scripts/edited-cells.py" --patterns "$1" "${REV:-HEAD}") || { echo "scripts/edited-cells.py failed on $1" >&2; exit 2; }
  if grep -qx '\.\*' <<<"$pat"; then probes+=("$b"); elif [ -n "$pat" ]; then probes+=("$b"$'\t'"$(paste -sd'|' <<<"$pat")"); fi
  return 0
}
# a file only another probe guards: that probe, whole, or with `--only <cells>` when the arm names cells (a name that
# matches none fails the landing: a run that passed no cell proves nothing). Never for a diagnostic or probe-look.js
# (nothing to judge by day). Guard: scripts/test-land-agent.sh § 5c
runs() { [ -f "app/shell/$1" ] && probes+=("$1${2:+$'\t'$2}"); return 0; }
for f in $FILES; do
  case "$f" in
    docs/*|.claude/*|*.md|LICENSE*|.gitignore) echo "  $f → nothing (docs)" >&2 ;;
    scripts/git-hooks/*|scripts/changelog.sh|scripts/test-changelog.sh|.github/*|scripts/matrix-cells-for.sh|scripts/check-rules.sh|scripts/land-agent.sh|scripts/test-land-agent.sh|scripts/edited-cells.py|scripts/flake-log.sh|scripts/test-player.sh|scripts/when-quiet.sh|scripts/test-when-quiet.sh|src/player/.config/nextest.toml|scripts/test-settings-*.sh|scripts/measure-*|scripts/gen-credits.py) echo "  $f → nothing (a test/tool script)" >&2 ;;
    scripts/test-workshop-social.sh|scripts/test-fixtures/fake-steam-community.mjs|scripts/test-library-facts.sh|scripts/test-clip-sweep.sh|scripts/test-preview-backfill.sh|scripts/test-item-actions.sh|scripts/test-cache-clear.sh|scripts/test-backend-stop.sh|scripts/test-presets.sh|\
    scripts/test-steam-signin.sh|scripts/test-fixtures/drive-steam-client.mjs|scripts/test-fixtures/fake_steamclient.c|src/backend/Web/SteamSelfTest.cs|scripts/test-steam-app-hold.sh) echo "  $f → nothing (its own script — run it)" >&2 ;;
    # the tray icon: its own script, the Settings row its probe cells
    src/tray/*|src/backend/Helpers/TrayHelper.cs|src/backend/Helpers/RecentWallpapers.cs|scripts/test-tray.sh) echo "  $f → nothing in the matrix (bash scripts/test-tray.sh; --probe probe-settings.js --only tray)" >&2; runs probe-settings.js tray ;;
    # "Start with your desktop": the entry and the detection have their own script, the Settings row its probe cells
    scripts/install-entries.sh) echo "  $f → nothing in the matrix (bash scripts/test-autostart.sh)" >&2 ;;
    src/backend/Helpers/Autostart.cs|scripts/test-autostart.sh) echo "  $f → nothing in the matrix (bash scripts/test-autostart.sh; --probe probe-settings.js --only autostart)" >&2; runs probe-settings.js autostart ;;
    # how long "Use the Steam app" holds Steam: the page's word (the Workshop on Browse) and the shell's window-shown signal
    app/ui/src/hooks/useSteamAppPresence.ts|app/shell/preload.js) echo "  $f → nothing in the matrix (--probe probe-steam.js --only browse:appPresence; bash scripts/test-steam-app-hold.sh; the picker: --probe probe-sidebar.js --only lib:sceneFile)" >&2; runs probe-steam.js browse:appPresence; runs probe-sidebar.js lib:sceneFile ;;
    # the library's background operations and the top bar's line that shows them: their own script + probe
    src/backend/Web/LibraryOps.cs|app/ui/src/components/LibraryOpsLine.tsx|app/ui/src/components/libraryOps.ts)
      echo "  $f → nothing in the matrix (bash scripts/test-clip-sweep.sh + --probe probe-libops.js)" >&2; runs probe-libops.js ;;
    # the Library's status line in the playlist bar's head (a status message, the background work, the hint), and the notices
    # beside their controls on the other tabs
    app/ui/src/components/BarStatus.tsx|app/ui/src/components/Notice.tsx)
      echo "  $f → nothing in the matrix (--probe probe-libops.js libops:status / libops:combined / libops:single, notice:, bar:status:room; --probe probe-layout.js look:vramHold)" >&2; runs probe-libops.js 'libops:status|libops:combined|libops:single|notice:|bar:status:room'; runs probe-layout.js 'look:vramHold'; runs probe-screens.js 'screens:status:(perScreen|loop)|screens:bar:single'; runs probe-select.js perf:drag ;;
    # what couldn't be done with an item or a Browse list, on its card, in its sidebar and in the grid
    app/ui/src/components/FailedNote.tsx|app/ui/src/components/GridMsg.tsx)
      echo "  $f → nothing in the matrix (--probe probe-libops.js notice:browseFail* / failOff / browseGrid / browseMore)" >&2; runs probe-libops.js 'notice:(browseFail|failOff|browseGrid|browseMore)' ;;
    # a sidebar notice's glide in and out: a preset's, a failure's
    app/ui/src/hooks/useNoteGlide.ts)
      echo "  $f → nothing in the matrix (--probe probe-sidebar.js lib:preset:needsBase; --probe probe-libops.js notice:browseFail)" >&2; runs probe-sidebar.js 'lib:preset:needsBase'; runs probe-libops.js 'notice:browseFail' ;;
    # the top bar's screen carousel and the store's screen selection
    app/ui/src/components/ScreenCarousel.tsx)
      echo "  $f → nothing in the matrix (--probe probe-screens.js screens:car:, screens:apply:, screens:ring:, screens:pop:)" >&2; runs probe-screens.js 'screens:(car|apply|ring):|screens:pop:(open|single|onlyUnused)' ;;
    # the settings behind the carousel's chip, their rows and the arrangement (npm run lint checks the saves' and the snap's rules)
    app/ui/src/components/ScreenPopover.tsx|app/ui/src/store/screenEdits.ts)
      echo "  $f → nothing in the matrix (app/ui/lint/screen-edits.mjs; --probe probe-screens.js screens:pop: screens:all: screens:span:)" >&2; runs probe-screens.js 'screens:pop:(open|rename|volume|saveAfterClose|follower|followAll|playlist|scenes|dontUse|unplugged|single|look)|screens:all:(followers|reach|focused|sound$|soundGone)|screens:span:(shown|draws|leaves)' ;;
    app/ui/src/components/ScreenMap.tsx|app/ui/src/components/screenSnap.ts)
      echo "  $f → nothing in the matrix (app/ui/lint/screen-snap.mjs; --probe probe-screens.js screens:map:)" >&2; runs probe-screens.js 'screens:map:' ;;
    # what a screen shows, on the carousel's chip and in the arrangement
    app/ui/src/components/ScreenPicture.tsx)
      echo "  $f → nothing in the matrix (--probe probe-screens.js screens:car:order screens:car:look screens:pop:look screens:span:look)" >&2; runs probe-screens.js 'screens:car:(order|look)|screens:pop:look|screens:span:look' ;;
    # a value with its way back to the global one: the item sidebar's volume and speed, a screen's
    app/ui/src/components/GlobalRow.tsx)
      add "$MODAL" "$f (+ --probe probe-screens.js screens:pop:; probe-sidebar.js look:sideRhythm)"; runs probe-screens.js 'screens:pop:(volume|follower|look)'; runs probe-sidebar.js 'look:sideRhythm' ;;
    # a wallpaper's own values set per screen, in its sidebar
    app/ui/src/components/PerScreen.tsx|app/ui/src/components/itemPlace.ts)
      echo "  $f → nothing in the matrix (--probe probe-screens.js --only screens:item:)" >&2; runs probe-screens.js 'screens:item:' ;;
    # a library read against what was just changed on an item (npm run lint checks it too)
    app/ui/src/store/itemEdits.ts)
      echo "  $f → nothing in the matrix (app/ui/lint/item-edits.mjs; --probe probe-sidebar.js --only lib:volume)" >&2; runs probe-sidebar.js 'lib:volume' ;;
    # whose playlist the bar shows: its chip, and the rules of every read and save of it (npm run lint checks them too)
    app/ui/src/components/BarTarget.tsx)
      echo "  $f → nothing in the matrix (--probe probe-screens.js screens:bar:)" >&2; runs probe-screens.js 'screens:bar:' ;;
    app/ui/src/store/playlistBar.ts)
      add "$PL|restart:|trash:" "$f (+ app/ui/lint/playlist-bar.mjs; --probe probe-screens.js screens:bar:; probe-plbar.js bar:play, bar:heldRead, bar:waitingEdit, bar:oldRead, bar:lateSave, bar:saveFails; probe-hidden.js undo:readFails, unsub:bar, bar:)"; runs probe-screens.js 'screens:bar:'; runs probe-plbar.js 'bar:(play|heldRead|waitingEdit|oldRead|lateSave|saveFails)'; runs probe-hidden.js 'undo:readFails|unsub:bar|bar:' ;;
    # the top bar's search field and the widths its controls fold at: the matrix's Browse cells type into the search
    app/ui/src/components/TopbarSearch.tsx|app/ui/src/hooks/useTopbarCompact.ts)
      add "browse:" "$f (+ LIASCAPE_MATRIX_SCREEN=2560x1440 … --probe probe-filters.js search: split:; --probe probe-layout.js resize:)"; runs probe-filters.js 'search:open|search:keep|search:escape|search:off|search:look|search:fold:800|search:fold:1100'; runs probe-layout.js 'resize:library:800x600|resize:library:1400x900' ;;
    # the library's Steam tags / trailers / frame sizes: the filter column's data
    src/backend/Web/LibraryFactsOps.cs) echo "  $f → nothing in the matrix (bash scripts/test-library-facts.sh + --probe probe-filters.js --only '^lib:'; the size on disk: --probe probe-steam.js --only lib:ws:size; its progress: --probe probe-libops.js)" >&2; runs probe-filters.js '^lib:'; runs probe-steam.js lib:ws:size; runs probe-libops.js 'libops:combined|libops:single' ;;
    # the shell's dev-server detection: the matrix loads a built UI through LIASCAPE_VITE, which skips it
    app/shell/vite-detect.js|scripts/test-vite-detect.sh) echo "  $f → nothing in the matrix (bash scripts/test-vite-detect.sh)" >&2 ;;
    # the dev stack's native builds: their own script
    scripts/dev/native-builds.sh|scripts/dev/liascape-dev|scripts/dev.sh|scripts/test-dev-native.sh) echo "  $f → nothing in the matrix (bash scripts/test-dev-native.sh)" >&2 ;;
    # feature health: the player self-test's table and its own probe
    src/backend/Helpers/FeatureHealth.cs) echo "  $f → nothing in the matrix (player-selftest FeatureHealthAssertions; --probe probe-health.js)" >&2; runs probe-health.js ;;
    scripts/agent-window.sh|scripts/bench-live-ui.mjs|app/shell/cdp.js|app/shell/drive.js) echo "  $f → nothing (the agent window and its drivers — run: bash scripts/agent-window.sh up)" >&2 ;;
    # folder import and watched folders: their own script + probe (the matrix imports single files through /library/import)
    src/backend/Helpers/FolderScanner.cs|src/backend/Helpers/Mounts.cs|src/backend/Helpers/LivelyPackage.cs|src/backend/Web/FolderImportOps.cs|src/backend/Web/ImportFailures.cs|src/backend/Web/PendingImports.cs|src/backend/Web/FolderWatch.cs|src/backend/Models/WatchedFolder.cs|scripts/test-folder-import.sh)
      echo "  $f → nothing in the matrix (bash scripts/test-folder-import.sh + --probe probe-import.js)" >&2; runs probe-import.js 'import:button|import:settings|import:steam|import:lively|import:drop|import:failed' ;;
    # the error modal: the failed imports in it, and an error's own text
    app/ui/src/store/importFailures.ts|app/ui/src/components/ErrorModal.tsx)
      echo "  $f → nothing in the matrix (--probe probe-import.js --only import:failed; the store's errors in it: --probe probe-hidden.js --only 'undo:|bar:failed|error:')" >&2; runs probe-import.js import:failed; runs probe-hidden.js 'undo:fails|undo:readFails|bar:failed|error:' ;;
    # a Workshop item's files changed in place (its own watcher pass on FolderWatch's watchers)
    src/backend/Web/ItemFilesWatch.cs)
      echo "  $f → nothing in the matrix (bash scripts/test-item-actions.sh § files changed + --probe probe-sidebar.js --only lib:thumbFollows)" >&2; runs probe-sidebar.js lib:thumbFollows ;;
    app/ui/src/components/ImportDialog.tsx|app/ui/src/components/ImportButton.tsx|app/ui/src/components/importPick.ts)
      echo "  $f → nothing in the matrix (--probe probe-import.js; the top bar's widths: --probe probe-layout.js resize:; a picture slot's picker: --probe probe-sidebar.js --only lib:sceneFile)" >&2; runs probe-import.js 'import:button|import:files|import:drop|import:cancel'; runs probe-layout.js 'resize:library:800x600|resize:library:1400x900'; runs probe-sidebar.js lib:sceneFile:pick ;;
    # first-run help: the Library's welcome, the one-time tips, the empty states that teach — their own probe
    app/ui/src/components/Welcome.tsx|app/ui/src/components/Tip.tsx|app/ui/src/components/tips.ts)
      echo "  $f → nothing in the matrix (--probe probe-firstrun.js; its logo: --probe probe-logo.js)" >&2; runs probe-firstrun.js 'welcome:|tip:again'; runs probe-logo.js logo:welcome ;;
    # the app logo in the app (the top bar, the welcome, Settings' About), its picture picked by theme, the version About shows
    app/ui/src/components/Logo.tsx|app/ui/src/themeLight.ts|app/ui/src/version.ts)
      echo "  $f → nothing in the matrix (--probe probe-logo.js; the top bar's widths: --probe probe-layout.js resize:)" >&2; runs probe-logo.js 'logo:topbar|logo:about|logo:welcome|logo:theme|logo:glow|logo:bgLive|logo:crisp'; runs probe-layout.js 'resize:library:800x600' ;;
    # an import from a link: its own script section, scraper-selftest's link cases and the probe's import:link: cells
    src/backend/Helpers/LinkImport.cs|src/backend/Web/LinkImportOps.cs)
      echo "  $f → nothing in the matrix (bash scripts/test-item-actions.sh § link; scraper-selftest; --probe probe-import.js --only import:link)" >&2; runs probe-import.js import:link ;;
    src/backend/Helpers/LibraryStore.cs|src/backend/Helpers/LibraryService.cs|src/backend/Helpers/Presets.cs) add "$LIB" "$f" ;;
    src/backend/Helpers/PlaylistService.cs|src/backend/Helpers/PlaylistMoves.cs|src/backend/Helpers/MissedEdits.cs|src/backend/Models/CustomPlaylist*.cs) add "$PL" "$f" ;;
    src/backend/Helpers/SettingsService.cs|src/backend/Models/AppSettings.cs) add "$SET|cover|plStart|parked|expert" "$f" ;;
    src/backend/Helpers/AudioMonitor.cs) add "$AUTOMUTE" "$f" ;;
    # the "Only mute for media players" cells and the fake MPRIS player they use
    app/shell/matrix-mpris-cells.js|app/shell/fake-mpris.js) add "autoMute:mpris:" "$f" ;;
    # the probes' client of the player's socket: probe-screens.js's, and the matrix driver's own (every cell reads through it)
    app/shell/player-ctl.js) add "stopButton\$" "$f (+ --probe probe-screens.js screens:car:, screens:ring:, screens:status:)"; runs probe-screens.js 'screens:(car|ring|status):' ;;
    # the shuffle + advance-on-end cell and the short clips it plays
    app/shell/matrix-order-cells.js) add "shuffle:advanceOnEnd" "$f" ;;
    # Settings → Reset all settings on a playing video
    app/shell/matrix-reset-cells.js) add "settings:resetAll" "$f" ;;
    # Settings → Debug mode and Show debug overlay
    app/shell/matrix-debug-cells.js) add "debug:" "$f" ;;
    # what each monitor shows and keeps: an output unplugged over a switch, the scene frame rate
    app/shell/matrix-monitor-cells.js) add "monitor:" "$f" ;;
    src/backend/Helpers/AtomicFile.cs) add "race:|$LIB|$PL|$SET" "$f" ;;
    src/backend/Helpers/ImportService.cs) add "cardApply" "$f (the matrix imports its clips with it)" ;;
    # a preset's base fetched with it, by the preset's own mode and action: its own scripts
    src/backend/Web/PresetDownloads.cs) echo "  $f → nothing in the matrix (bash scripts/test-steam-signin.sh: § 2 presets, § 3 k.; bash scripts/test-presets.sh)" >&2 ;;
    # the shared Workshop details cache and the favourites cache: their own script
    src/backend/Helpers/WorkshopDetailsCache.cs|src/backend/Helpers/WorkshopFavorites.cs) echo "  $f → nothing in the matrix (bash scripts/test-workshop-social.sh)" >&2 ;;
    src/backend/Scrapers/*|src/backend/Services/*|src/backend/Helpers/Steam*|src/backend/Web/SteamOps.cs|\
    src/backend/Helpers/Workshop*|src/backend/Helpers/DownloadHelper.cs|src/backend/Web/WorkshopSocialOps.cs|src/backend/Web/WorkshopSubOps.cs|src/backend/Models/WorkshopList.cs)
      echo "  $f → nothing (Browse/download/Steam: not in the matrix — test it by hand / its own script)" >&2 ;;
    # the scene worker, its compositor side, the scene helpers, the VRAM rules and their probes: only scenes use them
    src/player/src/sources/scene.rs|src/player/src/worker/*|src/player/src/scene/*|src/player/src/bin/liascape-scene-worker/*|\
    src/player/src/vram.rs|src/player/src/probe/workers.rs|src/player/src/probe/vram.rs) add "$SCENE" "$f" ;;
    app/ui/src/views/Settings.tsx) add "$SET|$SCENE|$NUM|cover|plStart|expert" "$f (+ --probe probe-cardpreview.js — the card preview; --probe probe-settings.js — its rows' own cells)"; runs probe-cardpreview.js 'cardpv:present|cardpv:size|cardpv:shape|cardpv:preset'; runs probe-settings.js 'levels:|hint:transition|loudness:|vram:capMax|settings:sceneFps|text:wrapHint'; runs probe-import.js text:watched ;;
    # the live background behind Settings (and every tab under bg-live)
    app/ui/src/components/WallpaperBg.tsx) add "pause:appBg" "$f (+ --probe probe-settings.js — bg:)"; runs probe-settings.js bg: ;;
    # the mute chip the item sidebar's preview volume and Settings → Sound's Volume row share
    app/ui/src/components/MuteButton.tsx) add "$SET|$MODAL|noAudio" "$f (+ --probe probe-settings.js — mute:; --probe probe-sidebar.js — preview:volume, look:previewVolume)"; runs probe-settings.js mute:; runs probe-sidebar.js 'preview:volume|look:previewVolume' ;;
    # copy feedback: Settings' Copy buttons and the Library sidebar's Workshop ID pill
    app/ui/src/components/CopyButton.tsx|app/ui/src/hooks/useCopied.ts)
      echo "  $f → nothing in the matrix (--probe probe-settings.js copy:; probe-icons.js — the ID pill)" >&2; runs probe-settings.js copy:; runs probe-icons.js icon:object ;;
    # a line of text / a count that changes in place: the cells are in the probes of the areas that use them
    app/ui/src/components/SwapText.tsx|app/ui/src/components/EaseNumber.tsx)
      echo "  $f → nothing in the matrix (the text: cells of probe-plbar, -settings, -libops, -steam, -hidden, -import, -select, -filters)" >&2
      runs probe-plbar.js 'text:count:'; runs probe-settings.js 'text:swap:|text:wrapHint'; runs probe-libops.js text:opCount
      runs probe-steam.js 'text:favCount|text:dlLine'; runs probe-hidden.js 'text:hideTile|text:selNote'; runs probe-import.js text:watched
      runs probe-select.js text:selBar; runs probe-filters.js text:srcCount ;;
    # the controls' right-click menus (Unsubscribe → keep the files, Download → without subscribing) and the menu itself
    app/ui/src/components/ContextMenu.tsx|app/ui/src/components/menuItems.tsx|app/ui/src/components/subscribeMode.ts|app/ui/src/components/wsSubState.ts)
      echo "  $f → nothing in the matrix (--probe probe-steam.js — steam:sub:, steam:subMerge:, side:; --probe probe-hidden.js same:)" >&2; runs probe-steam.js 'steam:sub:keepMenu|side:unsub:|side:resub|side:oneOff:menu|steam:subMerge:labels'; runs probe-hidden.js 'same:|unsub:(undo|failed)' ;;
    # the item sidebars' creator / favourite / comments / counts and number pills, the Workshop's list pills and the shared
    # Workshop ID pill
    app/ui/src/components/WorkshopSocial.tsx|app/ui/src/components/WorkshopIdPill.tsx|app/ui/src/components/sidePills.tsx|app/ui/src/components/sideFormat.ts)
      add "browse:" "$f (+ --probe probe-steam.js — ws:, lib:ws:, side:copyIdPill, side:idPill:still; probe-settings.js copy:sidebarPill, sources:live, sources:none; probe-filters.js split:noWrap)"; runs probe-steam.js 'ws:comments$|ws:counts|ws:creator$|ws:favorite$|side:copyIdPill|side:idPill:still|text:favCount'; runs probe-settings.js 'copy:sidebarPill|sources:live|sources:none'; runs probe-filters.js split:noWrap ;;
    # Steam's cooldown notice (Browse's grid, the item sidebar, the Author field, a held download's step) and the reads that
    # wait for its end
    app/ui/src/components/SteamCooldown.tsx|app/ui/src/hooks/useAfterCooldown.ts|app/ui/src/components/DownloadStep.tsx|app/ui/src/components/downloadStatus.ts)
      add "browse:" "$f (+ --probe probe-steam.js — cool:, ws:, list:)"; runs probe-steam.js cool: ;;
    app/ui/src/hooks/rangeDrag.ts) add "$KEYS|$MODAL" "$f" ;;
    # the rotation's h/m/s fields (the maximum's floor at the minimum, drafts) and their hints
    app/ui/src/components/PlayTimeInput.tsx|app/ui/src/components/rotHint.ts)
      add "$SET|$PL|minPlay|maxPlay|global:sceneTiming|playlist:sceneTiming" "$f (+ --probe probe-settings.js playtime:)"; runs probe-settings.js playtime: ;;
    app/ui/src/components/NumInput.tsx) add "$NUM|$SET" "$f (+ --probe probe-expert.js — the stepper: − / +, hold, wheel, keys, roll, look)"; runs probe-expert.js 'stepper:' ;;
    # the scene properties editor: its parser/values/conditions and the sidebar section (cells sceneProp:*)
    src/backend/Helpers/SceneProperties.cs|app/ui/src/components/ScenePropsEditor.tsx|app/ui/src/components/scenePropsCache.ts) add "$SCENE|$MODAL" "$f (+ --probe probe-sidebar.js --only lib:sceneFile)"; runs probe-sidebar.js lib:sceneFile ;;
    # a picture slot's picked files (Liascape's own copies): their script section, the self-test and the sidebar's row
    src/backend/Helpers/SceneFiles.cs) echo "  $f → nothing in the matrix (bash scripts/test-presets.sh § 2 picked files; player-selftest SceneFileAssertions; --probe probe-sidebar.js --only lib:sceneFile)" >&2; runs probe-sidebar.js lib:sceneFile ;;
    # the item sidebar (it replaced the card settings modal): the cells that open it + its own probe
    app/ui/src/components/ItemSide.tsx|app/ui/src/components/itemRemoval.ts|app/ui/src/components/SidePanel.tsx|app/ui/src/components/sideMotion.ts|app/ui/src/hooks/useSideMotion.ts|app/ui/src/components/SideTitle.tsx|app/ui/src/components/sidePreview.ts|app/ui/src/components/YouTubeEmbed.tsx|app/ui/src/hooks/useLinger.ts|app/ui/src/hooks/gridKeys.ts|app/ui/src/components/motion.ts|app/ui/src/components/flipGlide.ts)
      add "$MODAL|sceneProp|appear|$KEYS" "$f (+ scripts/test-ui-matrix.sh --probe probe-sidebar.js — the sidebar probe, its lib:clearCrash / lib:preset:needsBase / preview:open / look:previewOpen / look:iconCentre / side:title*; probe-steam.js side:, steam:sub:, lib:ws:; probe-hidden.js — the same item on both tabs, Hide; probe-layout.js perf:sidebar; probe-filters.js motion:match)"; runs probe-sidebar.js 'preview:open|look:previewOpen|side:open:(slide|glide|cascade|together|rowLeaves|focusGlow|anchor|hover|resize)|side:close|side:titleSelect|lib:preset:needsBase$'; runs probe-steam.js 'side:aboutTall|side:browseTitle|side:getHint|text:dlLine'; runs probe-hidden.js 'text:hideTile|text:selNote'; runs probe-layout.js perf:sidebar; runs probe-filters.js motion:match ;;
    app/ui/src/components/PlaylistBar.tsx|app/ui/src/hooks/useSmoothScroll.ts|app/ui/src/hooks/useDockLift.ts|app/ui/src/hooks/useBarFold.ts)
      add "$PL|plStart|plTr|travel:|hoverPreview|global:sceneTiming|playlist:sceneTiming" "$f (+ --probe probe-plbar.js — wheel + gap hover; probe-presence.js bar:remove; probe-layout.js dock:, scroll:, look:plFold, perf:tabs, perf:plFold, perf:dockRepaint, perf:barFar, perf:glideHold)"; runs probe-plbar.js 'bar:wheel|bar:gap'; runs probe-presence.js bar:remove; runs probe-layout.js 'scroll:bound|dock:hover|look:plFold|perf:plFold|perf:dockRepaint|perf:barFar$'; runs probe-screens.js 'screens:bar:(follows|own|edit|single|look)' ;;
    # the bar's items skipped far from its view, and none empty in a glide or a drag that brings them on screen
    app/ui/src/hooks/useFarItems.ts)
      add "$PL|travel:" "$f (+ --probe probe-layout.js perf:barFar, perf:barFarGlide)"; runs probe-layout.js perf:barFar ;;
    # the segmented control: the playlist modal's order / start switches, the sidebar's preview strip (the level picker is in App.tsx)
    app/ui/src/components/Segmented.tsx)
      add "$PL|plStart|$MODAL|sceneProp|appear" "$f (+ --probe probe-layout.js seg:, probe-sidebar.js look:strip, probe-expert.js)"; runs probe-layout.js seg:; runs probe-sidebar.js look:strip; runs probe-expert.js 'Standard|each level|a changed setting' ;;
    # every dialog's backdrop: closing, it lets the pointer through (nine dialogs; the shared rule's own cell)
    app/ui/src/components/ModalBackdrop.tsx) echo "  $f → nothing in the matrix (--probe probe-plbar.js --only dialog:close, dialog:escape; its use while Undo is clicked: dialog:delete)" >&2; runs probe-plbar.js 'dialog:close|dialog:delete|dialog:escape' ;;
    # the playlist bar's Save / Load dialogs: a saved playlist saved, loaded, renamed, deleted
    app/ui/src/components/LoadPlaylistModal.tsx|app/ui/src/components/SavePlaylistModal.tsx)
      add "plSave|plLoad|plRename|plDelete" "$f (+ --probe probe-plbar.js dialog:; bash scripts/test-saved-playlists.sh)"; runs probe-plbar.js 'dialog:' ;;
    # a card's playlist tick: its pop, and what it plays when the Library shows again
    app/ui/src/components/PlaylistToggle.tsx) add "$PL|plStart|plTr|travel:|global:sceneTiming|playlist:sceneTiming" "$f (+ --probe probe-icons.js icon:toggle; probe-layout.js perf:tabs)"; runs probe-icons.js icon:toggle; runs probe-layout.js perf:tabs ;;
    app/ui/src/components/Playlist*) add "$PL|plStart|plTr|travel:|global:sceneTiming|playlist:sceneTiming" "$f" ;;
    # the health warning icon (Settings rows + the playlist modal's Transitions field): drawn only — the modal cells must still open
    app/ui/src/components/FeatureWarn.tsx) add "plTr|plStart|$NUM" "$f" ;;
    app/ui/src/components/LibraryCard.tsx|app/ui/src/views/Library.tsx|app/ui/src/components/MotionThumb.tsx|app/ui/src/hooks/useResetOnLeave.ts) add "$CARD|$KEYS|travel:|appear|clip:" "$f (+ --probe probe-presence.js lib:; probe-select.js — box selection; probe-layout.js tabs:keep, perf:tabs, perf:restControls, perf:restControlsTab; probe-sidebar.js lib:type:icon; probe-steam.js — lib:yours:, side:unsub:copying; probe-libops.js bar:status:kept)"; runs probe-presence.js 'lib:trash|lib:undo'; runs probe-select.js 'plainClick|lib:selWords'; runs probe-libops.js bar:status:kept; runs probe-steam.js side:unsub:copying; runs probe-layout.js 'tabs:keep|perf:tabs|perf:restControls|perf:restControlsTab'; runs probe-sidebar.js lib:type:icon ;;
    # the SCENE / PRESET tag on both tabs' cards and sidebars
    app/ui/src/components/TypeIcon.tsx) add "$CARD|browse:" "$f (+ --probe probe-sidebar.js lib:type:icon; --probe probe-filters.js filter:type:icon; --probe probe-icons.js)"; runs probe-sidebar.js lib:type:icon; runs probe-filters.js filter:type:icon; runs probe-icons.js icon:centre: ;;
    # Browse's Sources section and its merge of the sources into one grid: probe-filters' src: cells (the stack's own
    # /browse/many); the probes' shim over their own /browse stubs and the only(name) helper every Browse probe uses
    app/ui/src/components/SourcesSection.tsx|app/ui/src/components/sourceWarn.ts|app/ui/src/store/browseMerge.ts)
      add "browse:" "$f (+ --probe probe-filters.js src:, text:srcCount, probe-firstrun.js src:fresh, probe-settings.js sources:)"; runs probe-filters.js 'src:|text:srcCount'; runs probe-firstrun.js 'src:fresh'; runs probe-settings.js 'sources:live|sources:none' ;;
    app/shell/browse-source.js)
      echo "  $f → nothing in the matrix (--probe probe-filters.js --only src:, and the Browse cells of the probes that require it)" >&2; runs probe-filters.js 'src:|wf:workshopOnly|local:weFolder'; runs probe-hidden.js hide:web; runs probe-steam.js 'list:noPills|browse:warm' ;;
    app/shell/type-icon.js) echo "  $f → nothing in the matrix (--probe probe-sidebar.js --only lib:type:icon, probe-filters.js --only filter:type:icon)" >&2; runs probe-sidebar.js lib:type:icon; runs probe-filters.js filter:type:icon ;;
    # a scene that presets play: the question before it goes (the Library's and the Browse sidebar's deletes / unsubscribes)
    app/ui/src/components/baseConfirm.ts|app/ui/src/components/BaseSceneConfirm.tsx) add "$CARD|$KEYS" "$f (+ --probe probe-sidebar.js — lib:baseDelete*, lib:preset:*)"; runs probe-sidebar.js 'lib:baseDelete|lib:preset:' ;;
    # the cards' hover (data-hover on a card and its button), held while the grid glides beside the sidebar
    app/ui/src/components/cardHover.ts) add "$CARD|appear|clip:hoverHandoff" "$f (+ --probe probe-sidebar.js side:open:hover, look:dlHover; probe-cardpreview.js cardpv:hover; probe-layout.js perf:restControls, perf:glideHold; probe-icons.js icon:hold)"; runs probe-sidebar.js 'side:open:hover|look:dlHover'; runs probe-cardpreview.js cardpv:hover; runs probe-layout.js 'perf:restControls|perf:glideHold'; runs probe-icons.js icon:hold; runs probe-select.js 'lib:pressHover|perf:drag' ;;
    # what a card shows hovered and not ("On hover" / "Not hovered"), the list control that orders them, the on-screen gating
    app/ui/src/components/mediaAssets.ts|app/ui/src/components/autoplay.ts|app/ui/src/components/fastScroll.ts|app/ui/src/components/OrderList.tsx)
      add "appear|clip:|$CARD" "$f (+ --probe probe-cardpreview.js — cardpv:preset, cardpv:order, cardpv:orderCtl; probe-layout.js perf:glideHold, perf:browseCards)"; runs probe-cardpreview.js 'cardpv:preset|cardpv:order'; runs probe-layout.js 'perf:glideHold|perf:browseCards' ;;
    # the preview clips: the backend's store, the card's clip and its hand-overs
    app/ui/src/components/PreviewPlayer.tsx|app/ui/src/components/clipSource.ts|src/backend/Web/ClipStore.cs) add "appear:(video|gifVideo)|clip:" "$f (+ --probe probe-cardpreview.js; ClipStore: bash scripts/test-clip-sweep.sh, --probe probe-libops.js)"; runs probe-cardpreview.js; runs probe-libops.js libops:previews ;;
    # the previews made ahead of their cards (the backend's queue on ClipStore's worker, the page's report of what is on screen)
    src/backend/Web/PreviewBackfill.cs|app/ui/src/components/previewQueue.ts) add "appear:(previewOrder|gifResume|gifVideo)\$|cardApply\$" "$f (+ bash scripts/test-preview-backfill.sh, --probe probe-libops.js libops:backfill)"; runs probe-libops.js libops:backfill ;;
    # Settings' live card preview: the real cards on the Settings tab (the cells that toggle the card settings there)
    app/ui/src/components/CardPreview.tsx) add "appear|clip:|$CARD" "$f (+ LIASCAPE_MATRIX_SCREEN=1920x1080 scripts/test-ui-matrix.sh --probe probe-cardpreview.js)"; runs probe-cardpreview.js ;;
    # cards leaving and joining the Library / Browse grids and the playlist bar (hooks/usePresence.ts)
    app/ui/src/hooks/usePresence.ts) add "$CARD|$PL|browse:" "$f (+ --probe probe-presence.js; probe-plbar.js; probe-layout.js tabs:keep, tabs:browse, perf:tabs)"; runs probe-presence.js 'lib:trash|bar:remove|browse:filter'; runs probe-plbar.js bar:leave; runs probe-layout.js 'tabs:keep|tabs:browse' ;;
    # the hidden cards: their file has its own script, the menu, Hide / Undo / Unhide and the Hidden row their probe
    scripts/test-saved-playlists.sh) echo "  $f → nothing (its own script — run it)" >&2 ;;
    src/backend/Helpers/HiddenItems.cs|scripts/test-hidden.sh) echo "  $f → nothing in the matrix (bash scripts/test-hidden.sh; --probe probe-hidden.js hide:)" >&2; runs probe-hidden.js 'hide:' ;;
    # the deleted wallpapers' and playlists' list in Settings and their way back
    src/backend/Helpers/LibraryTrash.cs|src/backend/Helpers/TrashedPlaylists.cs|app/ui/src/components/TrashDialog.tsx|app/ui/src/components/trashEntries.ts|scripts/test-trash-view.sh)
      echo "  $f → nothing in the matrix (bash scripts/test-trash-view.sh, test-saved-playlists.sh; --probe probe-hidden.js --only trash:)" >&2; runs probe-hidden.js 'trash:' ;;
    # the shell itself: no matrix cell loads main.js; probe-recover.js runs it as a child per cell
    app/shell/main.js|app/shell/renderer-recovery.js) echo "  $f → nothing in the matrix (--probe probe-recover.js; the page's flags: --probe probe-intro.js)" >&2; runs probe-recover.js; runs probe-intro.js 'intro:absent|intro:plays|intro:once' ;;
    # the shell's outside-link rules: the sidebar probe runs them with a recording openExternal
    app/shell/outside-links.js) echo "  $f → nothing in the matrix (--probe probe-sidebar.js --only preview:ytLink)" >&2; runs probe-sidebar.js preview:ytLink ;;
    # the window's opening: only a page the shell opens with ?intro plays it, so no matrix cell sees it
    app/ui/src/components/Intro.tsx|app/ui/public/logo-lavender.svg|app/ui/public/favicon.svg) echo "  $f → nothing in the matrix (--probe probe-intro.js; --probe probe-logo.js)" >&2; runs probe-intro.js 'intro:plays|intro:once|intro:absent|intro:firstFrame|intro:click|intro:key|intro:off|intro:reduced|intro:cards|intro:scroll|intro:wait:fit'; runs probe-logo.js logo:welcome ;;
    # the themes are colours alone: picking one, the warnings', green and red words' contrast in each
    src/backend/Helpers/ThemeService.cs) add "appear:theme" "$f (+ --probe probe-health.js 'the warnings read', probe-hidden.js trash:taken)"; runs probe-health.js 'the warnings read'; runs probe-hidden.js 'trash:taken$' ;;
    # the warnings', green and red words' contrast the probes share: the cells that call it
    app/shell/warn-contrast.js) echo "  $f → nothing in the matrix (--probe probe-health.js, probe-hidden.js, probe-import.js, probe-filters.js, probe-layout.js, probe-sidebar.js, probe-steam.js: the cells that call warnReads)" >&2; runs probe-health.js 'the warnings read'; runs probe-hidden.js 'trash:taken$'; runs probe-import.js import:look; runs probe-filters.js 'lib:crashed$|wf:library$'; runs probe-layout.js 'look:vramHold$'; runs probe-sidebar.js 'lib:preset:needsBase$|lib:incomplete$'; runs probe-steam.js 'steam:row:rejected|steam:todo$|cool:browse$|ws:commentPost' ;;
    # the motion-off judge the probes share: the matrix's appear:morphs + every probe's motion-off cells
    # the pixel-centre judge for round icon buttons: the probes that call it
    app/shell/pixel-centre.js) echo "  $f → nothing in the matrix (--probe probe-icons.js --only icon:centre, probe-sidebar.js --only look:iconCentre, probe-filters.js --only wf:emblem:centre)" >&2; runs probe-icons.js icon:centre; runs probe-sidebar.js look:iconCentre; runs probe-filters.js wf:emblem:centre ;;
    app/shell/motion-off.js) add "appear:morphs" "$f (+ --probe probe-sidebar.js motion:, probe-filters.js, probe-layout.js, probe-select.js, probe-steam.js, probe-expert.js, probe-cardpreview.js — their motion-off cells; its WATCH: --nightly --probe probe-look.js --only 'judge:|motionOff:')"; runs probe-sidebar.js side:motionOff; runs probe-filters.js wf:noMotion; runs probe-layout.js 'motion:switch|tabs:slide:off'; runs probe-select.js look:motion:off; runs probe-steam.js steam:todoMotion; runs probe-expert.js 'stepper: a step rolls'; runs probe-cardpreview.js cardpv:motion; runs probe-plbar.js text:count:on; runs probe-settings.js text:swap:on ;;
    # the nightly motion-off judge: loaded only by --nightly, which a landing never passes
    app/shell/motion-off-judge.js|scripts/test-motion-off-judge.sh) echo "  $f → nothing by day (bash scripts/test-motion-off-judge.sh; --nightly --probe probe-look.js --only 'judge:|motionOff:')" >&2 ;;
    # the colour lint: npm run lint runs it, no probe
    app/ui/lint/*) echo "  $f → nothing (cd app/ui && npm run lint)" >&2 ;;
    app/ui/src/hooks/travelToPlaying.ts|app/ui/src/components/LocateButton.tsx)
      add "travel:" "$f (+ --probe probe-layout.js --only browse:locate — Browse's, perf:barFarGlide; probe-sidebar.js look:locator)"; runs probe-layout.js 'browse:locate|perf:barFarGlide'; runs probe-sidebar.js look:locator ;;
    # box selection in the Library / Browse grids: the selection cells + its own probe
    app/ui/src/hooks/useMarquee.ts) add "$CARD|browse:" "$f (+ LIASCAPE_MATRIX_SCREEN=1920x1080 scripts/test-ui-matrix.sh --probe probe-select.js)"; runs probe-select.js 'box|autoscroll|perf:drag' ;;
    # the grids' column fit and the cards' stable handlers (a tab switch, a sidebar focus)
    app/ui/src/hooks/useGridFit.ts|app/ui/src/hooks/useStableFn.ts)
      add "$CARD|$KEYS|browse:" "$f (+ --probe probe-layout.js — perf:tabs, perf:sidebar, resize:)"; runs probe-layout.js 'perf:tabs|perf:sidebar|resize:library:800x600|resize:library:1400x900' ;;
    app/ui/src/index.css) add "$CARD|$PL|$MODAL|appear|$KEYS" "$f (+ LIASCAPE_MATRIX_SCREEN=2560x1440 … --probe probe-layout.js — sizes, tab slide, dock hover, perf:skeleton, perf:gridScroll, perf:glideHold, perf:restControls, perf:restControlsTab; --probe probe-icons.js — icon motion, icon:centre:* — every icon chip centred; --probe probe-sidebar.js side:open:restyle)"; runs probe-layout.js 'tabs:slide|dock:hover|perf:skeleton|perf:gridScroll|perf:glideHold|perf:restControls|perf:restControlsTab'; runs probe-icons.js icon:centre:; runs probe-sidebar.js side:open:restyle ;;
    # the icon motion vocabulary: one-shots on every icon button, the magnet on the primary actions, the two-part icons
    app/ui/src/components/iconMotion.ts|app/ui/src/components/magnet.ts|app/ui/src/components/icons.ts)
      add "$CARD|$PL|$MODAL|appear" "$f (+ --probe probe-icons.js — every role; probe-layout.js perf:idle)"; runs probe-icons.js 'icon:hold|icon:loops|icon:magnet|icon:press|icon:status|icon:toggle|icon:playRing'; runs probe-layout.js perf:idle ;;
    app/ui/src/components/Card.tsx|app/ui/src/components/nearScreen.ts|app/ui/src/components/pictureRetry.ts|app/ui/src/views/Browse.tsx|app/ui/src/components/WsSetLoad.tsx|app/ui/src/views/localSet.ts|app/ui/src/components/facets.ts|app/ui/src/hooks/useKeptScroll.ts|app/ui/src/hooks/useBrowseFocusShown.ts)
      add "browse:" "$f (+ scripts/test-ui-matrix.sh --probe probe-presence.js browse:filter; --probe probe-sidebar.js — the sidebar probe; --probe probe-steam.js — side:oneOff:, steam:subMerge:, yours:; --probe probe-filters.js — the Workshop filter column, filter:type:icon; --probe probe-select.js — box selection; --probe probe-layout.js — tabs:browse, perf:tabs, perf:browseCards)"; runs probe-presence.js browse:filter; runs probe-sidebar.js browse:; runs probe-steam.js 'side:oneOff:|steam:subMerge:'; runs probe-filters.js filter:type:icon; runs probe-layout.js 'tabs:browse|perf:browseCards'; runs probe-select.js 'text:selBar|br:box' ;;
    # the filter panel and the top bar's split button: not in the matrix (Browse needs the network) — its own probe stubs
    # /browse (hooks/filterMorph.ts: gone, listed so its deletion maps here)
    app/ui/src/components/WorkshopFilterColumn.tsx|app/ui/src/components/workshopFilter.ts|app/ui/src/components/SortFilterButton.tsx|app/ui/src/hooks/filterMorph.ts)
      echo "  $f → nothing in the matrix (run LIASCAPE_MATRIX_SCREEN=2560x1440 scripts/test-ui-matrix.sh --probe probe-filters.js; probe-layout.js resize:)" >&2; runs probe-filters.js 'wf:collapse|wf:cycle|wf:drawer|wf:clearAll|wf:segments|wf:match|wf:post|wf:workshopOnly|wf:rightClick|split:toggle|split:present|src:mark'; runs probe-layout.js 'resize:library:800x600|resize:library:1400x900' ;;
    app/shell/probe-matrix.js)
      # the cells whose definitions the diff touches: each changed line's enclosing top-level statement must
      # be a cell (`C[…] = …`, or a `for` loop defining cells); a helper / the oracle / the runner → FULL
      names=$(git diff -U0 ${REV:-HEAD} -- "$f" 2>/dev/null | python3 -c '
import re, sys
new = open(sys.argv[1]).read().split("\n")
lines = set()
for h in re.finditer(r"^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@", sys.stdin.read(), re.M):
    a, n = int(h.group(1)), int(h.group(2) or 1)
    lines.update(range(a, a + max(n, 1)))   # a pure deletion (n=0) still names the statement at that spot
out = set()
for ln in sorted(lines):
    k = min(ln, len(new)) - 1
    while k > 0 and not re.match(r"\S", new[k]): k -= 1     # the top-level line this one belongs to
    while k > 0 and (new[k].startswith((" ", "\t", "}", ")")) or new[k].strip() == "" or new[k].startswith("//")): k -= 1
    top = new[k]
    m = re.match(r"(?:for \(.*\) )?C\[[`\x22]([^`\x22$]*)", top)
    if not m: print("FULL"); sys.exit()
    out.add(re.escape(m.group(1)) if m.group(1) else "FULL")
print("FULL" if "FULL" in out or not out else "|".join(sorted(out)))
' "$f")
      if [ "$names" = FULL ] || [ -z "$names" ]; then full=1; echo "  $f → FULL (runner/oracle/helpers changed)" >&2
      else add "$names" "$f (cells in the diff)"; fi ;;
    # the player's rotation program + the covered Signal, and the backend adapter that feeds the program: every rotation, every
    # keybind, every user switch runs through them — the whole matrix (the PROG families alone would miss the plain cells)
    src/player/src/recipes/program/*|src/player/src/signal/*|src/backend/Player/LiascapePlayerProgram.cs)
      full=1; echo "  $f → FULL (the program / the Signals: all rotation runs in them; the $PROG cells above all)" >&2 ;;
    # the diagnostics print no PASS / FAIL to judge: never run as a probe, unmapped like any other file
    app/shell/probe.js|app/shell/probe-dbg.js|app/shell/probe-interact.js|app/shell/probe-lag.js|app/shell/probe-lag2.js|app/shell/probe-parity.js|\
    app/shell/probe-polish.js|app/shell/probe-preview.js|app/shell/probe-round2.js) full=1; echo "  $f → FULL (a diagnostic, no cells of its own)" >&2 ;;
    # nightly only: by day every cell of it SKIPs, so a landing's run of it would pass nothing
    app/shell/probe-look.js) echo "  $f → nothing by day (--nightly --probe probe-look.js)" >&2 ;;
    # the other probes, a new one included: their added and edited cells (--probe-cells)
    app/shell/probe-*.js) probe "$f" ;;
    *) full=1; echo "  $f → FULL (central or unmapped)" >&2 ;;
  esac
done

if [ "$PROBES" != 0 ]; then
  # one line per probe: its file name alone (every cell), or <file><TAB><regex of its cells>; a probe wanted whole by any
  # arm (or new) runs every cell, else the cells its arms and its edits name, joined
  [ ${#probes[@]} -eq 0 ] || printf '%s\n' "${probes[@]}" | awk -F'\t' '
    !($1 in seen) { seen[$1] = 1; order[++n] = $1 }
    $2 == "" { whole[$1] = 1; next }
    !(($1 SUBSEP $2) in dup) { dup[$1, $2] = 1; re[$1] = re[$1] (re[$1] == "" ? "" : "|") $2 }
    END { for (i = 1; i <= n; i++) { p = order[i]; if (whole[p] || re[p] == "") print p; else print p "\t" re[p] } }' | sort \
    | if [ "$PROBES" = names ]; then cut -f1; else cat; fi
elif [ "$full" = 1 ]; then echo FULL
elif [ ${#parts[@]} -eq 0 ]; then echo NONE
else (IFS='|'; echo "× .*(${parts[*]})"); fi
