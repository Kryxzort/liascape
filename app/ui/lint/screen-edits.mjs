// `npm run lint`'s check of src/store/screenEdits.ts: which screen an edit of the settings popover is previewed on and saved
// to, and when, while the popover closes, another opens or the screen leaves All. Each case drives the module itself against
// a fake backend whose every save waits until the case answers it.
//   node lint/screen-edits.mjs
import { screenEdits } from "../src/store/screenEdits.ts";

const J = JSON.stringify, SAVE_MS = 120, PREVIEW_MS = 15;
const pause = (ms) => new Promise((r) => setTimeout(r, ms));
const tick = () => new Promise((r) => setImmediate(r));
const S = (id, more = {}) => ({ id, name: id, connected: true, use: true, follows: false, volume: null, muted: false, speed: null, fpsCap: null, fit: null, ...more });

function world(...screens) {
  const w = { view: { keybinds: "all", soundFrom: ["R", "all"], screens }, calls: [], saves: [], previews: [], refused: [] };
  const save = (id, patch) => new Promise((ok, no) => { w.saves.push(`${id} ${J(patch)}`); w.calls.push({ ok, no }); });
  w.e = screenEdits({
    save, saveAll: (patch) => save("all", patch),
    preview: async (id, v) => { w.previews.push(`${id} ${J(v)}`); await w.slow; },
    show: () => { w.view = w.e.over(w.view); },
    refused: (id, why) => { w.refused.push(`${id} ${why}`); },
  }, SAVE_MS, PREVIEW_MS);
  w.is = (id) => w.view.screens.find((x) => x.id === id);
  // what the backend sends: its own screens, never the page's edits
  w.event = (...now) => { w.view = w.e.over({ keybinds: "all", soundFrom: ["R", "all"], screens: now }); };
  w.answer = async (why) => { const c = w.calls.shift(); if (why) c?.no(new Error(why)); else c?.ok(); for (let i = 0; i < 4; i++) await tick(); };
  return w;
}

const CASES = {
  async "a drag previews on its screen as it goes, the last value always, and is saved once"() {
    const w = world(S("L"), S("R"));
    for (let v = 1; v <= 12; v++) { w.e.edit("R", { volume: v }, "drag"); await pause(5); }
    const mid = w.saves.length; await pause(SAVE_MS + 20);
    const n = w.previews.length;
    return [[mid, 0], [w.previews.every((p) => p.startsWith("R ")), true], [n >= 3 && n <= 9, true], [w.previews.at(-1), 'R {"volume":12}'], [w.saves, ['R {"volume":12}']], [w.is("L").volume, null]];
  },
  async "a save waiting out the debounce goes to the screen it was made on, another edited meanwhile"() {
    const w = world(S("L"), S("R"));
    w.e.edit("R", { volume: 30 }, "drag"); w.e.edit("L", { volume: 70 }, "drag"); await pause(SAVE_MS + 20);
    return [[w.saves, ['R {"volume":30}', 'L {"volume":70}']], [w.is("R").volume, 30], [w.is("L").volume, 70]];
  },
  async "a speed drag doesn't replace a volume's save"() {
    const w = world(S("R"));
    w.e.edit("R", { volume: 30 }, "drag"); w.e.edit("R", { speed: 2 }, "drag"); await pause(SAVE_MS + 20);
    await w.answer(); await w.answer();
    return [[w.saves, ['R {"volume":30}', 'R {"speed":2}']]];
  },
  async "a place stepped twice is one save of both its numbers"() {
    const w = world(S("R"));
    w.e.edit("R", { x: 1, y: 1 }, "step"); w.e.edit("R", { x: 5, y: 6 }, "step"); await pause(SAVE_MS + 20); await w.answer(); await w.answer();
    return [[w.saves, ['R {"x":5,"y":6}']]];
  },
  async "…less the one edited again since"() {
    const w = world(S("R"));
    w.e.edit("R", { x: 1, y: 1 }, "step"); await pause(SAVE_MS / 2); w.e.edit("R", { x: 5 }, "step"); await pause(SAVE_MS + 20); await w.answer(); await w.answer();
    return [[w.saves, ['R {"y":1}', 'R {"x":5}']]];
  },
  async "a view sent before the save doesn't put the control back; one sent after it does"() {
    const w = world(S("R", { volume: 80 }));
    w.e.edit("R", { volume: 30 }, "drag"); w.event(S("R", { volume: 80 })); const waiting = w.is("R").volume;
    await pause(SAVE_MS + 20); w.event(S("R", { volume: 80 })); const sent = w.is("R").volume;
    await w.answer(); w.event(S("R", { volume: 55 }));
    return [[waiting, 30], [sent, 30], [w.is("R").volume, 55]];
  },
  async "a reset to Global drops the drag's save"() {
    const w = world(S("R"));
    w.e.edit("R", { volume: 30 }, "drag"); w.e.edit("R", { volume: null }); await pause(SAVE_MS + 20);
    return [[w.saves, ['R {"volume":null}']], [w.is("R").volume, null]];
  },
  async "a newer edit of a field waiting its turn behind another save is the one sent"() {
    const w = world(S("R"));
    w.e.edit("R", { name: "A" }); await tick(); w.e.edit("R", { fit: "fit" }); w.e.edit("R", { fit: "fill" });
    await tick(); const first = [...w.saves]; await w.answer(); await w.answer();
    return [[first, ['R {"name":"A"}']], [w.saves, ['R {"name":"A"}', 'R {"fit":"fill"}']]];
  },
  async "an answer to an older save leaves the newer edit over the view"() {
    const w = world(S("R", { fit: null }));
    w.e.edit("R", { fit: "fit" }); await tick(); w.e.edit("R", { fit: "fill" }); await w.answer();
    w.event(S("R", { fit: "fit" }));
    return [[w.is("R").fit, "fill"]];
  },
  async "back on All right after a drag: the drag is saved first, the screen follows at once"() {
    const w = world(S("R"));
    w.e.edit("R", { volume: 30 }, "drag"); w.e.edit("R", { follow: true });
    const follows = w.is("R").follows; await tick(); await w.answer(); await w.answer();
    return [[follows, true], [w.saves, ['R {"volume":30}', 'R {"follow":true}']], [w.refused, []]];
  },
  async "a screen put back on All elsewhere drops its waiting volume, not its fit"() {
    const w = world(S("R"));
    w.e.edit("R", { volume: 30 }, "drag"); w.e.edit("R", { fit: "fit" }, "step"); w.event(S("R", { follows: true }));
    await pause(SAVE_MS + 20);
    return [[w.saves, ['R {"fit":"fit"}']], [w.is("R").volume, null], [w.is("R").fit, "fit"]];
  },
  async "a follower's waiting scene frame rate is saved, but not once it shows part of one picture"() {
    const w = world(S("R", { follows: true }));
    w.e.edit("R", { sceneFps: 30 }, "step"); w.event(S("R", { follows: true })); await pause(SAVE_MS + 20); await w.answer();
    w.e.edit("R", { sceneFps: 60 }, "step"); w.event(S("R", { follows: true, part: [0, 0, 1, 1, 2, 1] })); await pause(SAVE_MS + 20);
    return [[w.saves, ['R {"sceneFps":30}']], [w.refused, []]];
  },
  async "an unplugged screen's last edit is saved, nothing more is previewed there"() {
    const w = world(S("R"));
    w.e.edit("R", { volume: 30 }, "drag"); await tick(); w.e.edit("R", { volume: 31 }, "drag");
    const n = w.previews.length; w.event(S("R", { connected: false })); await pause(SAVE_MS + 20);
    return [[w.previews.length, n], [w.saves, ['R {"volume":31}']]];
  },
  async "a play on the screen while its return to All is still on its way: it isn't shown following"() {
    const w = world(S("R"));
    w.e.edit("R", { follow: true }); await tick(); w.e.taking("R")(); w.event(S("R"));
    return [[w.is("R").follows, false]];
  },
  async "a return to All asked while a play is on its way stays: it is the newer of the two"() {
    const w = world(S("R"));
    const covers = w.e.taking("R"); w.e.edit("R", { follow: true }); await tick(); covers(); w.event(S("R"));
    return [[w.is("R").follows, true]];
  },
  async "saved() ends once the edits made before it are answered"() {
    const w = world(S("R"));
    w.e.edit("R", { volume: 30 }, "drag"); let done = false; const p = w.e.saved("R").then(() => { done = true; });
    await pause(5); const early = done; await w.answer(); await p;
    return [[early, false], [w.saves, ['R {"volume":30}']]];
  },
  async "a save goes out only once the drag's last preview is answered: it can't land after it"() {
    const w = world(S("R")); let land;
    w.slow = new Promise((r) => { land = r; });
    w.e.edit("R", { volume: 30 }, "drag"); w.e.edit("R", { volume: null }); await pause(10); const early = [...w.saves];
    land(); await pause(5);
    return [[early, []], [w.saves, ['R {"volume":null}']]];
  },
  async "saved(all) waits for every screen's edits: what plays on All next brings them all back"() {
    const w = world(S("L"), S("R")); let done = false;
    w.e.edit("R", { follow: true }); const p = w.e.saved("all").then(() => { done = true; }); await pause(5); const early = done;
    await w.answer(); await p;
    return [[early, false], [w.saves, ['R {"follow":true}']]];
  },
  async "a refused save says why and lets the next view show what holds"() {
    const w = world(S("R", { use: true }));
    w.e.edit("R", { use: false }); await tick(); const hoped = w.is("R").use; await w.answer("R is the last screen in use");
    w.event(S("R", { use: true }));
    return [[hoped, false], [w.refused, ["R R is the last screen in use"]], [w.is("R").use, true]];
  },
  async "the rules on All"() {
    const w = world(S("R"));
    w.e.edit("all", { soundFrom: ["all", "R"] }); await tick(); w.event(S("R")); const over = w.view.soundFrom.join(); await w.answer();
    return [[over, "all,R"], [w.saves, ['all {"soundFrom":["all","R"]}']]];
  },
};

let bad = 0;
for (const [name, run] of Object.entries(CASES)) {
  let got;
  try { got = await Promise.race([run(), pause(3000).then(() => [["never ended", ""]])]); } catch (e) { got = [[`threw ${e.message}`, ""]]; }
  for (const [is, want] of got) if (J(is) !== J(want)) { console.error(`screen-edits: ${name}: got ${J(is)}, want ${J(want)}`); bad++; }
}
if (bad) process.exit(1);
