// The UI matrix's cell for Settings → Housekeeping → Reset all settings (`settings:resetAll`), required by probe-matrix.js.
// A module of its own so probe-matrix.js carries one line for it (scripts/matrix-cells-for.sh maps a change here to this
// cell alone).
//
// What it holds: the button's two-step arming (a countdown, then a confirm), every setting back at its default, and the
// wallpaper that plays going on with them, live: the oracle (probe-matrix.js § oracle) reads the settings back from the
// backend and compares them with what every source runs (gain, speed, no_audio, fit), so a default saved but never
// applied to the player fails there. Nothing is restarted or switched by it (noSwitch), and what isn't a setting the user
// can edit (the library's Workshop folder) stays.
"use strict";

// set before the page loads, each away from its default and each live on a playing video
const AWAY = { volume: 40, speed: 1.5, noAudio: true, videoScale: "fit", settingsLevel: "advanced" };
const DEFAULTS = { volume: 100, speed: 1, noAudio: false, videoScale: "fill", settingsLevel: "standard" };

module.exports = (d) => {
  const { ui, post, sleep, getSettings } = d;

  return {
    "resetAll": { states: ["single", "paused"], noSwitch: true,
      async pre(c) {
        const s = await getSettings();
        c.workshop0 = s.workshopFolder;
        await post("/settings", { ...s, ...AWAY });
      },
      async run(c) {
        // the arming: Reset Settings → "Reset in 3s…" (disabled) → "Confirm — reset all"
        await ui(`m.tab("Settings");
          const btn = (t) => [...document.querySelectorAll(".settings button")].find((b) => b.textContent.trim() === t);
          for (let i = 0; i < 60 && !btn("Reset Settings"); i++) await m.sleep(100);
          m.click(btn("Reset Settings"), "Reset Settings");`);
        await sleep(300);
        c.armed = await ui(`const b = [...document.querySelectorAll(".settings button")].find((b) => /^Reset in \\d+s/.test(b.textContent.trim())); return !!b && b.disabled;`);
        await ui(`const btn = (t) => [...document.querySelectorAll(".settings button")].find((b) => b.textContent.trim() === t);
          for (let i = 0; i < 80 && !btn("Confirm — reset all"); i++) await m.sleep(100);
          m.click(btn("Confirm — reset all"), "Confirm");`);
        await sleep(1000);
      }, check(c) {
        const v = [];
        const b = c.before.s, a = c.after.s;
        for (const [k, away] of Object.entries(AWAY)) if (b[k] !== away) v.push(`the cell proved nothing: ${k} was ${JSON.stringify(b[k])} before the reset, expected ${JSON.stringify(away)}`);
        if (!c.armed) v.push("the first click didn't leave a disabled \"Reset in Ns…\" countdown (a reset must be confirmed after a wait)");
        for (const [k, def] of Object.entries(DEFAULTS)) if (a[k] !== def) v.push(`${k} is ${JSON.stringify(a[k])} after Reset all settings, expected the default ${JSON.stringify(def)}`);
        if (a.workshopFolder !== c.workshop0) v.push(`workshopFolder ${JSON.stringify(c.workshop0)} → ${JSON.stringify(a.workshopFolder)}: it isn't a setting the reset owns`);
        if (c.before.cur?.path !== c.after.cur?.path) v.push(`the playing wallpaper changed with the reset (${c.before.cur?.path} → ${c.after.cur?.path})`);
        return v;
      } },
  };
};
