// The UI matrix's cells for what each monitor shows and keeps (`monitor:*`), required by probe-matrix.js. A module of its
// own so probe-matrix.js carries one line for them (scripts/matrix-cells-for.sh maps a change here to these cells alone).
//
// The screens all follow All here (what a screen of its own shows and keeps is probe-screens.js's): (a) a wallpaper switched
// while one is unplugged must be on it when it returns, and the one still plugged must not blink; (b) Settings → Scene frame
// rate holds for an output that comes back. Both run on the stack's two virtual outputs.
"use strict";

const OUTPUTS = [["VIRTUAL-1", 640, 360], ["VIRTUAL-2", 320, 180]];

module.exports = (d) => {
  const { ctl, ui, post, waitFor, screen, pget, samePid, SC, TITLE } = d;

  const plugIn = (name) => ctl.call("headless.add_output", { name, width: OUTPUTS.find((o) => o[0] === name)[1], height: OUTPUTS.find((o) => o[0] === name)[2], hz: 60 });
  // every output back, whatever a cell that died left unplugged (the next cell's reset does the same)
  async function replugAll() {
    const have = (await ctl.call("state")).outputs.map((o) => o.name);
    for (const [name] of OUTPUTS) if (!have.includes(name)) await plugIn(name).catch(() => {});
  }
  const shownBy = async () => screen(await ctl.call("state"));
  const setSceneFps = (fps) => ui(`m.tab("Settings"); let i = null; for (let n = 0; n < 60 && !(i = m.input("Scene frame rate", "input.num")); n++) await m.sleep(100);
      m.setValue(i, ${fps}, "scene frame rate");`);

  return {
    // an output unplugged while a video plays, a switch to another wallpaper meanwhile, the output plugged again
    "replugOne": { states: ["single", "playlist"], switch: true,
      async run(c) {
        try {
          await ctl.call("headless.remove_output", { name: "VIRTUAL-2" });
          c.one = await waitFor(async () => Object.keys(await shownBy()).length === 1, 3000, 50);
          // the switch is the backend's own (what a click on the card posts): this cell is about the outputs
          await post("/apply", { path: c.other });
          c.target = c.other;
          c.alone = await waitFor(async () => Object.values(await shownBy()).every((p) => p === c.other), 8000, 100);
          await plugIn("VIRTUAL-2");
          c.back = await waitFor(async () => { const s = Object.values(await shownBy()); return s.length === 2 && s.every((p) => p === c.other); }, 8000, 100);
          c.final = await shownBy();
        } finally { await replugAll(); }
      }, check(c) {
        const v = [];
        if (!c.one) v.push("VIRTUAL-2 was unplugged but the player still lists two outputs showing content");
        if (!c.alone) v.push(`the output left didn't show ${TITLE(c.other)} after the switch (${JSON.stringify(c.final)})`);
        if (!c.back) v.push(`VIRTUAL-2 plugged again doesn't show ${TITLE(c.other)} like VIRTUAL-1 (${JSON.stringify(Object.fromEntries(Object.entries(c.final || {}).map(([k, p]) => [k, TITLE(p)])))})`);
        return v;
      } },

    // plugged again, an output renders at the rate Settings says
    "fpsSurvivesReplug": { states: ["scene"],
      async run(c) {
        try {
          await setSceneFps(30);
          c.set = await waitFor(async () => (await pget("out:VIRTUAL-2.scene_fps")) === 30, 5000, 100);
          await ctl.call("headless.remove_output", { name: "VIRTUAL-2" });
          await waitFor(async () => (await ctl.call("state")).outputs.every((o) => o.name !== "VIRTUAL-2"), 3000, 50);
          await plugIn("VIRTUAL-2");
          c.back = await waitFor(async () => (await pget("out:VIRTUAL-2.scene_fps")) === 30, 6000, 100);
          c.fpsBack = await pget("out:VIRTUAL-2.scene_fps");
          c.shows = await waitFor(async () => Object.values(await shownBy()).filter((p) => p === SC[0]).length === 2, 5000, 100);
        } finally { await replugAll(); }
      }, check(c) {
        const v = [];
        if (!c.set) v.push("out:VIRTUAL-2.scene_fps never became 30");
        if (!c.back) v.push(`VIRTUAL-2 plugged again renders at ${JSON.stringify(c.fpsBack)}, not at the 30 fps Settings says`);
        if (!c.shows) v.push("VIRTUAL-2 plugged again doesn't show the scene");
        return [...v, ...samePid(c, SC[0])];
      } },
  };
};
