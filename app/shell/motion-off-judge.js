// The nightly motion-off judge: with motion off nothing moves (.claude/rules/ui/design.md § Motion off), in every cell of
// every probe, not only the cells written for it. `scripts/test-ui-matrix.sh --nightly` loads this into each probe's
// Electron (NODE_OPTIONS=--require) and never by day (.claude/rules/testing.md § What runs when). It installs
// motion-off.js's WATCH in every page the probe loads; what WATCH reports is put on the cell whose result line comes next
// (the probes print `PASS  <cell>` / `FAIL  <cell>` when a cell ends), printed as `MOTION-OFF  <cell>: …` lines and
// written to <LIASCAPE_OUT>/motion-off-judge.jsonl, which fails the run (test-ui-matrix.sh). The probe's own verdicts and
// exit code stay its own, except that a finding the judge couldn't write down fails the run (the file is the run's only
// gate: a lost line would pass it). Guards: probe-look judge:planted, scripts/test-motion-off-judge.sh.
if (process.type === "browser") {
  const fs = require("fs");
  const path = require("path");
  const { WATCH } = require("./motion-off");
  const OUT = process.env.LIASCAPE_OUT;
  const file = OUT ? path.join(OUT, "motion-off-judge.jsonl") : null;
  let pending = [];
  let lost = 0; // findings that never reached the file
  const log = console.log.bind(console);
  // a cell's result line: everything noted since the last one belongs to it
  const settle = (cell) => {
    if (!pending.length) return;
    const seen = new Set();
    for (const r of pending) {
      const key = `${r.kind} ${r.el} ${r.prop ?? r.name ?? (r.props ?? []).join(",")}`;
      if (seen.has(key)) continue;
      seen.add(key);
      const what = r.kind === "transition" ? `a transition of ${r.prop}` : r.kind === "animation" ? `the animation ${r.name} (${r.props.join(", ")})`
        : r.kind === "script animation" ? `element.animate() of ${r.props.join(", ")} over ${r.ms} ms` : `its inline position, frame by frame (${(r.values ?? []).join(" → ")})`;
      log(`MOTION-OFF  ${cell}: ${r.el}${r.pseudo ?? ""} moved with motion off — ${what}${r.in ? ` (in ${r.in})` : ""}`);
      try {
        if (!file) throw new Error("LIASCAPE_OUT is not set");
        fs.appendFileSync(file, JSON.stringify({ cell, ...r }) + "\n");
      } catch (e) {
        lost++;
        log(`MOTION-OFF  ${cell}: could not record the finding above (${e.message}) — the run fails`);
      }
    }
    pending = [];
  };
  console.log = (...a) => {
    log(...a);
    const m = /^(PASS|FAIL|ERROR|KNOWN|SKIP|SETUP)\s+([^\n]+)/.exec(String(a[0] ?? ""));
    if (m) settle(m[2].split(" — ")[0].trim());
  };
  process.on("exit", () => { settle("(after the last cell)"); if (lost && !process.exitCode) process.exitCode = 1; });
  // electron isn't loadable while --require runs: the probe's own script has to start first
  setImmediate(() => {
    const { app } = require("electron");
    // a probe ends with app.exit(), which runs no "exit" handler
    const exit = app.exit.bind(app);
    app.exit = (code) => { settle("(after the last cell)"); exit(lost && !code ? 1 : code); };
    app.on("web-contents-created", (_e, wc) => {
      wc.on("dom-ready", () => { wc.executeJavaScript(WATCH, true).catch(() => { /* a page that went away */ }); });
      wc.on("console-message", (...a) => {
        const msg = String(a[0]?.message ?? a[2] ?? "");
        if (!msg.startsWith("[motion-off] ")) return;
        try { pending.push(JSON.parse(msg.slice(13))); } catch { /* not ours */ }
      });
    });
  });
}
