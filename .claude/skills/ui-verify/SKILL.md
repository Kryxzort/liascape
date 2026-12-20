---
name: ui-verify
description: Verify a Liascape UI change (app/ui, app/shell) in the hermetic UI matrix or one probe — run the cells, look at mid-animation screenshots, sample motion per frame. Use after changing anything visible in the Electron/React UI and before calling it done.
---

# Verifying a UI change

Everything runs in the hermetic stack of `scripts/test-ui-matrix.sh` (own HOME, backend, player, audio, Xvfb). Never
drive the owner's running app. Run long jobs in the background and wait on their exit.

## 1. Pick the run
- While working and before a commit: only the cells the change touches, named: `--only '<regex>'` (`scripts/matrix-cells-for.sh` prints the matrix cells a change can affect and the probes; pick from them). Never a whole probe by day.
- A probe's cells: `bash scripts/test-ui-matrix.sh --probe probe-sidebar.js --only 'lib:reflow|preview:'` (or `probe-layout.js`, `probe-plbar.js`, `probe-filters.js`, `probe-steam.js`, `probe-health.js`, `probe-expert.js`, `probe-plmenu.js`, `probe-settings.js`, `probe-presence.js`).
- Stand-alone diagnostics, never `--probe` or a plan entry (they take a URL, read no `LIASCAPE_URL` and print no cells: the runner refuses them, exit 2; a nightly plan of every probe lists only the `probe-*.js` that read `LIASCAPE_URL`): `electron app/shell/probe-preview.js "<url>"` (the per-wallpaper modal's live drag names its item; exit 0 = pass), `probe-dbg.js`, `probe-lag.js`, `probe-lag2.js`, `probe-parity.js`, `probe-polish.js`, `probe-round2.js`, `probe-interact.js`, `probe.js`.
- Layout at many sizes: add `LIASCAPE_MATRIX_SCREEN=2560x1440`.
- The landing runs the `--changed` cells and the probe cells the change needs (`scripts/matrix-cells-for.sh --probe-cells`), in one run over 4 stacks, by day within a ~10-minute budget (the rest left to the nightly: the `land-agent` skill); an edit to a probe never runs it whole. The nightly run, and one before a merge to main or a release build, is the full one, the full matrix and every probe whole, each with `--nightly` (6 stacks by default with it, 4 without; `--jobs 2` + `LIASCAPE_MATRIX_NICE=1` while the owner works): it adds the motion-off judge over every cell and probe-look's cells (the glow-off states, the motion-off sweep). Never `--nightly` by day but to rerun a cell a nightly run failed (`--nightly --probe probe-look.js --only '<cell>'`). A failed probe cell's bisect starts from the landings that swept that probe or whose budget cut it (`<git common dir>/land-agent/sweeps`: `.claude/rules/testing.md` § What runs when) and the report names them.
- Last line `MATRIX …`; results and screenshots in `$LIASCAPE_MATRIX_OUT` (default: a dir printed at the end).
- A failed cell leaves `failures/<cell with every run of other characters as _>/` beside its log (`<out>/failures/idle_mx_recFail/`; `/tmp/liascape-mx-last/[shard-N/]failures/…` after a failed run): `actions.json` (its last 20 actions with timings), `console.log`, `network.json` (failed requests), `screen.png`, `dom.html`, `summary.json`; read these before rerunning the cell.

## 2. A new element needs its own cell
- Add a cell to the probe of its area covering what it does with motion on, its fade with motion off when it appears, leaves or swaps, and its `bg-live` fill (`.claude/rules/ui/design.md` § Every new UI element, Proof). Its theme colours are the lint's (`npm run lint`), its glow-off states probe-look's `glowOff:*` and its stillness with motion off the nightly judge's: no cell of its own for those unless it does something of its own per toggle.
- Use real input events (`webContents.sendInputEvent`) for hover, drag and right-click; find elements by `data-*` attributes or labels.
- Show it RED on the old UI where you can: `--ui-dir <a build of the base commit>`.

## 3. Motion: sample per frame, don't trust a still
- A still screenshot can't show a missing animation. In the probe, sample the property per animation frame (`requestAnimationFrame` loop reading `getComputedStyle(el).transform` / `opacity` / box) and assert it passes through in-between values for ≥ 3 frames — and with motion off, that it jumps.
- Check that only transform / opacity / filter animate (`el.getAnimations()`).

## 4. Look at it
- Capture mid-animation shots (`win.webContents.capturePage()` during the transition, as the probes' `shot()` helpers do): at least the start, the middle and the end, plus `no-glow` and `bg-live` variants. Open them as one labelled contact sheet, not one Read per shot: `montage <shots> -tile 3x -geometry 640x+4+4 -label '%f' sheet.png` (ImageMagick), then a full-size crop only where the sheet shows something to check. Each image stays in your context for every later call.
- Look for: a glow missing next to glowing neighbours, an element popping in, a white native control, an off-centre icon, text unreadable over the live wallpaper.

## 5. Report
- Name the cells/probes run, their pass counts, and which screenshots you looked at.
