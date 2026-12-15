// The UI matrix's cells for Settings → Debug mode (`debug:*`), required by probe-matrix.js. A module of its own so
// probe-matrix.js carries one line for them (scripts/matrix-cells-for.sh maps a change here to these cells alone).
//
// Debug mode is an Expert row: ticked, the page gets the `window.liascapeDbg` bridge and the on-screen readout (the HUD,
// `.dbg-hud`, shown unless "Show debug overlay" is off); unticked, both go. It is page-only (the player is never asked for
// anything), so what these cells add to the usual checks is that a playing or paused wallpaper doesn't notice: the
// oracle's playback checks run after each one, and noSwitch fails a switch the toggle caused. The matrix loads the page
// without `?debug`, so the bridge is there only while the setting is on (DEBUG_ON, ui/src/debug/debugFlag.ts).
"use strict";

module.exports = (d) => {
  const { ui, post, sleep, getSettings } = d;

  // what the page has now: the bridge, the readout, and (bridge there) a metrics sample
  const SEEN = `const hud = document.querySelector(".dbg-hud");
    return { bridge: typeof window.liascapeDbg, hud: !!hud && hud.getClientRects().length > 0,
      metrics: window.liascapeDbg ? String(await window.liascapeDbg.metrics()).slice(0, 80) : null };`;
  const level = `for (let i = 0; i < 60 && !document.querySelector('[data-settings-level] [data-level="expert"]'); i++) await m.sleep(100);
    m.click(document.querySelector('[data-settings-level] [data-level="expert"]'), "level expert"); await m.sleep(400);`;
  const open = (label) => `m.tab("Settings"); ${level} for (let i = 0; i < 60 && !m.row(${JSON.stringify(label)}); i++) await m.sleep(100);`;
  const tick = (label, on) => `m.setCheck(m.input(${JSON.stringify(label)}), ${on}, ${JSON.stringify(label)});`;
  // the page after the control: give a mount / unmount a moment
  const settle = async (c, pred) => {
    for (let i = 0; i < 30; i++) { c.seen = await ui(SEEN); if (pred(c.seen)) return; await sleep(100); }
  };
  const debugOn = async (extra = {}) => { const s = await getSettings(); await post("/settings", { ...s, debugMode: true, ...extra }); };

  return {
    "on": { states: ["single", "paused"], noSwitch: true,
      async pre(c) { c.s0 = (await getSettings()).debugMode; },
      async run(c) {
        await ui(open("Debug mode") + tick("Debug mode", true));
        await settle(c, (x) => x.bridge === "object" && x.hud);
      }, check(c) {
        const v = [];
        if (c.s0 !== false) v.push(`the cell proved nothing: debugMode was ${c.s0} before`);
        if (c.after.s.debugMode !== true) v.push(`debugMode ${c.after.s.debugMode} after ticking Debug mode`);
        if (c.seen?.bridge !== "object") v.push(`window.liascapeDbg is ${c.seen?.bridge} with Debug mode on`);
        if (!c.seen?.hud) v.push("no debug readout on screen with Debug mode on (Show debug overlay defaults on)");
        if (!/fps/i.test(c.seen?.metrics ?? "")) v.push(`liascapeDbg.metrics() answered ${JSON.stringify(c.seen?.metrics)}`);
        return v;
      } },

    // the readout off, the bridge stays (tooling drives the page through it)
    "overlayOff": { states: ["single", "paused"], noSwitch: true,
      async pre(c) { await debugOn(); c.s0 = (await getSettings()).debugOverlay; },
      async run(c) {
        await ui(open("Show debug overlay") + tick("Show debug overlay", false));
        await settle(c, (x) => x.bridge === "object" && !x.hud);
      }, check(c) {
        const v = [];
        if (c.s0 !== true) v.push(`the cell proved nothing: debugOverlay was ${c.s0} before`);
        if (c.after.s.debugOverlay !== false) v.push(`debugOverlay ${c.after.s.debugOverlay} after unticking Show debug overlay`);
        if (c.after.s.debugMode !== true) v.push("Debug mode went off with the overlay");
        if (c.seen?.hud) v.push("the readout is still on screen with Show debug overlay off");
        if (c.seen?.bridge !== "object") v.push(`window.liascapeDbg is ${c.seen?.bridge}: the bridge must stay while Debug mode is on`);
        return v;
      } },

    // off: the bridge and the readout both go, and the player carries on
    "off": { states: ["single", "paused"], noSwitch: true,
      async pre(c) { await debugOn(); c.s0 = (await getSettings()).debugMode; },
      async run(c) {
        await ui(open("Debug mode") + tick("Debug mode", false));
        await settle(c, (x) => x.bridge === "undefined" && !x.hud);
      }, check(c) {
        const v = [];
        if (c.s0 !== true) v.push(`the cell proved nothing: debugMode was ${c.s0} before`);
        if (c.after.s.debugMode !== false) v.push(`debugMode ${c.after.s.debugMode} after unticking Debug mode`);
        if (c.seen?.bridge !== "undefined") v.push(`window.liascapeDbg is ${c.seen?.bridge} with Debug mode off`);
        if (c.seen?.hud) v.push("the readout is still on screen with Debug mode off");
        return v;
      } },
  };
};
