// The UI matrix's start-up deadline (scripts/test-ui-matrix.sh LIASCAPE_MATRIX_STARTUP_LIMIT): the runner loads this into
// every probe's Electron (NODE_OPTIONS=--require), and it creates LIASCAPE_MATRIX_UP_FILE once the probe's first page has
// loaded. Without it the runner can't tell an Electron that never comes up (a stand-alone diagnostic handed no URL, an
// exception before the first window, a page that never loads) from a cell that runs long: such a stack would sit with no
// renderer until the run's ceiling, 90 minutes. Guard: scripts/test-matrix-watchdog.sh startup
// A page that has really finished loading, for a web contents already there when this file loads (the ones created later
// say so themselves, with did-finish-load): not loading and having an address is not enough, a renderer that crashed
// after the navigation committed and before did-finish-load looks the same, and so does a failed load's error page.
// Exported for the guard: scripts/test-matrix-watchdog.sh lateup
const finishedLoad = (wc) => !wc.isDestroyed() && !wc.isCrashed() && !wc.isLoading()
  && wc.getURL() !== "" && !wc.getURL().startsWith("chrome-error:");
module.exports = { finishedLoad };

if (process.type === "browser" && process.env.LIASCAPE_MATRIX_UP_FILE) {
  const fs = require("fs");
  const file = process.env.LIASCAPE_MATRIX_UP_FILE;
  let up = false;
  const mark = () => {
    if (up) return;
    up = true;
    try { fs.writeFileSync(file, `${Date.now()}\n`); } catch (e) { console.error(`matrix-up: could not write ${file}: ${e.message}`); }
  };
  const watch = (wc) => {
    wc.on("did-finish-load", mark);
    if (finishedLoad(wc)) mark();
  };
  // Electron's own `electron` module isn't there while --require runs: required now, "electron" is app/shell's npm package,
  // whose index.js finds no binary and spawns this Electron again to download one, and that child loads this file in turn
  // (thousands of Electrons within minutes). After the probe's script has started it is the built-in one.
  // Guard: scripts/test-matrix-watchdog.sh startup (no Electron of its namespace runs the npm installer)
  setImmediate(() => {
    const { app, webContents } = require("electron");
    app.on("web-contents-created", (_e, wc) => watch(wc));
    // `ready` and the probe's first window, even its page's load, can come before this callback: those already there
    // count too. Guard: scripts/test-matrix-watchdog.sh lateup
    for (const wc of webContents.getAllWebContents()) watch(wc);
  });
}
