// `npm run lint`'s check of src/store/playlistBar.ts: whose bar an edit, a read, a delete or a load lands in while the
// carousel moves to another screen. Each case drives the module itself against a fake backend whose every request waits until
// the case answers it, so an answer comes exactly as late as the case says.
//   node lint/playlist-bar.mjs
import { playlistBars } from "../src/store/playlistBar.ts";

const J = JSON.stringify, SAVE_MS = 20, RETRY = { first: 30, most: 120, tellAfter: 100 };
const tick = () => new Promise((r) => setImmediate(r));
const pause = (ms) => new Promise((r) => setTimeout(r, ms));

function world(disk) {
  const w = { disk: structuredClone(disk), at: "all", on: { of: "all", ...bar(disk.all) }, calls: [], sent: [], tried: [], told: [], seen: [] };
  // `old`: the request is worked on at once and only its answer is late (a slow read carries what was there when it was asked)
  // `noSave` / `noRead`: such a request fails at once with this error
  // the backend's trash: `del` takes an item off every bar, `undel` puts it where it was; a save that names a trashed one is
  // kept without it, its place noted (AppOps.SaveSent, KeepPlaces)
  const trashed = new Map();
  w.del = (p) => { const at = {}; for (const of in w.disk) { const l = [...w.disk[of]], i = l.indexOf(p); if (i >= 0) { at[of] = i; w.disk[of] = l.filter((x) => x !== p); } } trashed.set(p, at); };
  w.undel = (p) => { for (const [of, i] of Object.entries(trashed.get(p))) w.disk[of] = [...w.disk[of]].toSpliced(i, 0, p); trashed.delete(p); };
  // the top bar's Undo of `p`; its answer waits for `late`
  w.undo = async (p, late) => {
    const post = async () => { w.undel(p); await late; return { kind: "trash", paths: [p] }; };
    await (w.b.undo ? w.b.undo(post) : w.b.saved().then(post)); await w.b.sync();
  };
  // the trash list's restore of `p`
  w.listRestore = async (p) => {
    const post = async () => { w.undel(p); return { restored: [{ videoPath: p }] }; };
    await w.b.restore(post); await w.b.sync();
  };
  // a delete of `p` that goes through, whole
  w.gone = async (p) => { const t = await w.b.trashStart(new Set([p])); w.del(p); const end = w.b.trashEnd(t, new Set()); await w.rest(); await end; };
  const call = (kind, of, work) => new Promise((ok, no) => {
    const down = kind === "save" ? w.noSave : w.noRead;
    if (kind === "save") w.tried.push(of);
    if (down) return no(down);
    const c = { kind, of, old: undefined, work, go: async () => { w.calls.splice(w.calls.indexOf(c), 1); ok(c.old !== undefined ? c.old : work()); await tick(); },
      fail: async (e = new Error("down")) => { w.calls.splice(w.calls.indexOf(c), 1); no(e); await tick(); } };
    w.calls.push(c);
  });
  w.b = playlistBars({
    target: () => w.at, shown: () => w.on, show: (b) => { w.on = b; w.seen.push(b.videoPaths.join("")); },
    read: (of) => call("read", of, () => structuredClone(w.disk[of] === undefined ? null : { ...bar(w.disk[of], w.names?.[of] ?? null), settings: w.sets?.[of] ?? null })),
    save: (of, b) => call("save", of, () => { // what it leaves out stays as saved
      if (b.videoPaths) { b.videoPaths.forEach((p, i) => { if (trashed.has(p)) trashed.get(p)[of] = i; }); w.disk[of] = b.videoPaths.filter((p) => !trashed.has(p)); }
      if ("name" in b) (w.names ??= {})[of] = b.name;
      if ("settings" in b) (w.sets ??= {})[of] = b.settings;
      w.sent.push([of, b.videoPaths?.join("") ?? null]); }),
    failed: (e, kept) => w.told.push([e.message, kept]),
  }, SAVE_MS, RETRY);
  w.edit = (paths) => { w.on = { ...w.on, videoPaths: [...paths] }; w.b.edited(); };
  w.set = (settings) => { w.on = { ...w.on, settings }; w.b.edited(false); };
  w.pick = (of) => { w.at = of; const done = w.b.follow(); return done; };
  w.next = (kind, of) => w.calls.find((c) => c.kind === kind && c.of === of);
  // every request answered, in order, until none is left (and no save is waiting for the edits to pause)
  w.rest = async () => { for (let quiet = 0; quiet < 2;) { await tick(); if (w.calls.length) { quiet = 0; await w.calls[0].go(); } else { quiet++; await pause(SAVE_MS + 10); } } };
  return w;
}
const AWAY = new TypeError("away"), FULL = Object.assign(new Error("full"), { status: 500 }), BAD = Object.assign(new Error("bad"), { status: 400 });
// waited for, never timed: a busy machine only takes longer
const until = async (f) => { for (const t0 = Date.now(); !f() && Date.now() - t0 < 3000;) await pause(5); };
// three more tries of a save have failed
const outage = async (w) => { const n = w.tried.length; await until(() => w.tried.length >= n + 3); await tick(); };
// saves work again: the next try is on its way
const up = async (w) => { w.noSave = null; await until(() => w.calls.some((c) => c.kind === "save")); };
const ended = (p, ms = 2000) => Promise.race([p.then(() => "done", (e) => e.message), pause(ms).then(() => "hangs")]);
const bar = (paths, name = null) => ({ videoPaths: [...paths], settings: null, name });
// a delete of b whose request failed, b off both bars at the backend; the library's answer waits for `w.lib`
async function lost() {
  const w = world({ all: "abc", X: "xby" }), t = await w.b.trashStart(new Set(["b"]));
  void w.pick("X"); await w.rest(); void w.pick("all"); await w.rest();
  const end = w.b.trashFailed(t, () => new Promise((ok) => { w.lib = (l) => ok(new Set(l)); })); await w.rest();
  w.disk.all = ["a", "c"]; w.disk.X = ["x", "y"]; w.sent.length = 0;
  return [w, end];
}
const shown = (w) => `${w.on.of}:${w.on.videoPaths.join("")}`;

const CASES = {
  async "an edit just before a switch is saved to the bar it was made in"() {
    const w = world({ all: "abc", X: "xy" });
    w.edit("ab"); void w.pick("X"); await w.rest();
    return [[shown(w), "X:xy"], [w.disk, { all: ["a", "b"], X: "xy" }], [w.sent, [["all", "ab"]]]];
  },
  async "an edit made while the picked bar is still being read is the shown bar's"() {
    const w = world({ all: "abc", X: "xy" });
    void w.pick("X"); await tick();
    w.edit("ac"); await w.next("read", "X").go(); await w.rest();
    return [[shown(w), "X:xy"], [w.disk.all, ["a", "c"]], [w.disk.X, "xy"]];
  },
  async "a slow read of A that lands after B was picked is dropped"() {
    const w = world({ all: "abc", A: "a", B: "b" });
    void w.pick("A"); await tick(); const slow = w.next("read", "A");
    void w.pick("B"); await tick(); await w.next("read", "B").go();
    await slow.go(); await w.rest();
    return [[shown(w), "B:b"]];
  },
  async "…and one that lands before B's list is here shows neither: the old bar stays until B's comes"() {
    const w = world({ all: "abc", A: "a", B: "b" });
    void w.pick("A"); await tick(); void w.pick("B"); await tick();
    await w.next("read", "A").go(); const mid = shown(w); await w.rest();
    return [[mid, "all:abc"], [shown(w), "B:b"]];
  },
  async "A → B → A: an older answer that comes after a newer one is dropped"() {
    const w = world({ all: "abc", A: "a", B: "b" });
    void w.pick("A"); await tick(); const c = w.next("read", "A"); c.old = c.work();
    void w.pick("B"); await tick(); w.disk.A = "az"; void w.pick("A"); await tick();
    await w.calls.findLast((x) => x.kind === "read" && x.of === "A").go(); const mid = shown(w);
    await c.go(); await w.rest();
    return [[mid, "A:az"], [shown(w), "A:az"]];
  },
  async "a resync just after an edit, its answer applied late (the pass waits on its other reads), keeps the edit"() {
    const w = world({ all: "abc" });
    w.edit("ab"); const pass = w.b.ask("all"); await tick();
    for (let c; (c = w.calls[0]); ) await c.go();
    await pause(SAVE_MS + 10); await w.rest(); w.b.bring(await pass);
    return [[shown(w), "all:ab"], [w.disk.all, ["a", "b"]]];
  },
  // the target moves by itself: `pick` stands for whatever moved it (the store calls follow() on each change)
  async "an edit, then its screen is unplugged: saved to that screen, one made before All's list is here too"() {
    const w = world({ all: "abc", X: "xyz" });
    void w.pick("X"); await w.rest();
    w.edit("xy"); void w.pick("all"); await tick(); w.edit("x"); await w.rest();
    return [[shown(w), "all:abc"], [w.disk, { all: "abc", X: ["x"] }]];
  },
  async "unplugged and back before All's list came: its bar stays with the edit made meanwhile, All's late list is dropped"() {
    const w = world({ all: "abc", X: "xyz" });
    void w.pick("X"); await w.rest();
    void w.pick("all"); await tick(); const c = w.next("read", "all");
    w.edit("xy"); void w.pick("X"); await c.go(); const mid = shown(w); await w.rest();
    return [[mid, "X:xy"], [shown(w), "X:xy"], [w.disk, { all: "abc", X: ["x", "y"] }]];
  },
  async "…and gone again: All's list is read anew, not the one asked before it changed"() {
    const w = world({ all: "abc", X: "xyz" });
    void w.pick("X"); await w.rest();
    void w.pick("all"); await tick(); const c = w.next("read", "all"); c.old = c.work();
    void w.pick("X"); await tick(); w.disk.all = "abcd"; void w.pick("all"); await tick();
    await c.go(); await w.rest();
    return [[shown(w), "all:abcd"]];
  },
  async "the one screen left becomes own, then follows All again: an edit before each goes to the bar it was made in"() {
    const w = world({ all: "abc", X: "xyz" });
    w.edit("ab"); void w.pick("X"); await w.rest(); const own = shown(w);
    w.edit("xy"); void w.pick("all"); await w.rest();
    return [[own, "X:xyz"], [shown(w), "all:ab"], [w.disk, { all: ["a", "b"], X: ["x", "y"] }]];
  },
  async "a resync's read of A that lands after B was picked is dropped"() {
    const w = world({ all: "abc", B: "b" });
    const pass = w.b.ask("all"); await tick();
    void w.pick("B"); await tick(); await w.next("read", "B").go();
    await w.next("read", "all").go(); w.b.bring(await pass); await w.rest();
    return [[shown(w), "B:b"]];
  },
  async "A → B → A: the first read of A, asked before an edit, never undoes it"() {
    const w = world({ all: "abc", B: "b" });
    const pass = w.b.ask("all"); await tick(); const c = w.next("read", "all"); c.old = c.work();
    w.edit("a"); await pause(SAVE_MS + 10); await w.next("save", "all").go();
    await c.go(); w.b.bring(await pass);
    return [[shown(w), "all:a"], [w.disk.all, ["a"]]];
  },
  async "back to a bar whose save is still on its way: read after the save"() {
    const w = world({ all: "abc", B: "b" });
    w.edit("a"); void w.pick("B"); await tick(); await w.next("read", "B").go();
    void w.pick("all"); await tick();
    const early = !!w.next("read", "all"); await w.rest();
    return [[early, false], [shown(w), "all:a"]];
  },
  async "a resync during an edit keeps the edit"() {
    const w = world({ all: "abc" });
    const pass = w.b.ask("all"); await tick(); w.edit("ab");
    await w.next("read", "all").go(); w.b.bring(await pass); await w.rest();
    return [[shown(w), "all:ab"], [w.disk.all, ["a", "b"]]];
  },
  async "one bar's saves go out one after the other"() {
    const w = world({ all: "abc" });
    w.edit("ab"); await pause(SAVE_MS + 10); w.edit("a"); await pause(SAVE_MS + 10);
    const n = w.calls.length; await w.rest();
    return [[n, 1], [w.disk.all, ["a"]]];
  },
  async "another client's change drops the answer asked before it"() {
    const w = world({ all: "abc" }); w.disk.all = "abz";
    const pass = w.b.ask("all"); await tick(); const c = w.next("read", "all"); c.old = c.work();
    w.disk.all = "abcd"; void w.b.sync(); await tick();
    await c.go(); w.b.bring(await pass); const mid = shown(w); await w.rest();
    return [[mid, "all:abc"], [shown(w), "all:abcd"]];
  },
  async "a read that fails keeps the shown bar under its own name, and the next try brings the picked one"() {
    const w = world({ all: "abc", X: "xy" });
    void w.pick("X"); await tick(); await w.next("read", "X").fail(); const mid = shown(w);
    w.edit("ab"); void w.b.follow(); await w.rest();
    return [[mid, "all:abc"], [shown(w), "X:xy"], [w.disk.all, ["a", "b"]]];
  },
  async "Play before the picked bar is here plays that bar, not the shown one"() {
    const w = world({ all: "abc", X: "xy" });
    void w.pick("X"); await tick(); const p = w.b.barFor("X"); await w.rest();
    return [[(await p).videoPaths.join(""), "xy"]];
  },
  async "a playlist loaded for A lands in A though B is shown when it comes"() {
    const w = world({ all: "abc", B: "b" });
    void w.pick("B"); await w.rest(); w.b.put("all", bar("nm", "N")); await w.rest();
    return [[shown(w), "B:b"], [w.disk.all, ["n", "m"]], [w.names.all, "N"]];
  },
  async "a playlist loaded for a bar on its way back: shown as loaded"() {
    const w = world({ all: "abc", B: "b" });
    void w.pick("B"); await w.rest(); void w.pick("all"); await tick(); const c = w.next("read", "all"); c.old = c.work();
    w.b.put("all", bar("nm", "N")); await c.go(); await w.rest();
    return [[shown(w), "all:nm"], [w.disk.all, ["n", "m"]]];
  },
  async "a delete: an edit just before it is saved whole first, and one during it leaves the item to the backend"() {
    const w = world({ all: "abcd" });
    w.edit("abc"); const p = w.b.trashStart(new Set(["b"])); await tick();
    const off = shown(w); await w.next("save", "all").go(); const t = await p, before = J(w.disk.all);
    w.edit("a"); w.del("b"); await pause(SAVE_MS + 10); await w.next("save", "all").go();
    const end = w.b.trashEnd(t, new Set()); await w.rest(); await end;
    return [[off, "all:ac"], [before, J(["a", "b", "c"])], [shown(w), "all:a"], [w.sent.at(-1), ["all", "ab"]], [w.disk.all, ["a"]]];
  },
  async "a delete that fails after a switch: the item is back on the bar it was on, and on the one shown meanwhile"() {
    const w = world({ all: "abc", X: "xby" });
    const t = await w.b.trashStart(new Set(["b"])); w.edit("ac"); // an edit while b is off it
    void w.pick("X"); await w.rest(); const mid = shown(w);
    w.edit("yx"); await w.rest(); // X's too
    const end = w.b.trashEnd(t, new Set(["b"])); await w.rest(); await end; await w.rest();
    return [[mid, "X:xy"], [w.disk.all, ["a", "b", "c"]], [[...w.disk.X].sort().join(""), "bxy"], [w.on.of, "X"], [w.on.videoPaths.includes("b"), true]];
  },
  async "a delete that fails after another playlist was loaded into its bar puts nothing into it"() {
    const w = world({ all: "abc", X: "x" });
    const t = await w.b.trashStart(new Set(["b"])); w.b.put("all", bar("nm", "N")); void w.pick("X"); await w.rest();
    const end = w.b.trashEnd(t, new Set(["b"])); await w.rest(); await end; await w.rest();
    return [[w.disk.all, ["n", "m"]], [shown(w), "X:x"]];
  },
  async "a delete whose request failed: the items are back at once, in their places around an edit made meanwhile, and saved"() {
    const w = world({ all: "abcd" });
    const t = await w.b.trashStart(new Set(["b"])), off = shown(w);
    w.edit("ac"); await pause(SAVE_MS + 10); await w.next("save", "all").go(); // d taken off while b is
    const end = w.b.trashFailed(t, async () => new Set("abc")), back = shown(w); await w.rest(); await end; await w.rest();
    return [[off, "all:acd"], [back, "all:abc"], [shown(w), "all:abc"], [w.disk.all, ["a", "b", "c"]]];
  },
  async "…with the bar unreadable they stay on it"() {
    const w = world({ all: "abc" });
    const t = await w.b.trashStart(new Set(["b"])); const end = w.b.trashFailed(t, async () => new Set("abc")); await tick();
    for (let c; (c = w.calls[0]);) { await c.fail(); await tick(); }
    await end;
    return [[shown(w), "all:abc"]];
  },
  async "…and one of two that did go, only the answer lost, leaves no tile"() {
    const w = world({ all: "abcd" });
    const t = await w.b.trashStart(new Set(["b", "c"])); const end = w.b.trashFailed(t, async () => new Set("abd")), back = shown(w); await tick();
    await w.next("save", "all").go(); w.disk.all = ["a", "b", "d"]; // the backend saves it without c, which is in the trash
    await w.next("read", "all").go(); const mid = shown(w); await w.rest(); await end; await w.rest();
    return [[back, "all:abcd"], [mid, "all:abd"], [shown(w), "all:abd"], [w.disk.all, ["a", "b", "d"]]];
  },
  async "…and one whose bar got another playlist meanwhile puts nothing into it"() {
    const w = world({ all: "abc" });
    const t = await w.b.trashStart(new Set(["b"])); w.b.put("all", bar("nm", "N")); const end = w.b.trashFailed(t, async () => new Set("abc")); await w.rest(); await end; await w.rest();
    return [[shown(w), "all:nm"], [w.disk.all, ["n", "m"]]];
  },
  async "…done, only the answer lost, and undone before the library answers without it: it stays on every bar"() {
    const out = [];
    for (const during of [false, true]) { // `during`: the bar's last read is asked before the Undo and answered after it
      const [w, end] = await lost();
      const undo = () => { w.disk.all = ["a", "b", "c"]; w.disk.X = ["x", "b", "y"]; void w.b.sync(); };
      let c;
      if (during) { w.lib("acxy"); await tick(); c = w.next("read", "all"); c.old = c.work(); undo(); await tick(); await w.calls.findLast((x) => x.kind === "read").go(); await c.go(); }
      else { undo(); await w.rest(); w.lib("acxy"); }
      await w.rest(); await end; await w.rest(); const all = shown(w);
      void w.pick("X"); await w.rest();
      out.push([all, "all:abc"], [shown(w), "X:xby"], [w.sent, []], [w.disk, { all: ["a", "b", "c"], X: ["x", "b", "y"] }]);
    }
    return out;
  },
  async "…not done, and deleted again before the library answers with it: it is back on no bar"() {
    const [w, end] = await lost();
    const t = await w.b.trashStart(new Set(["b"])), again = w.b.trashEnd(t, new Set()); await w.rest(); await again;
    w.lib("abcxy"); await w.rest(); await end; await w.rest(); const all = shown(w);
    void w.pick("X"); await w.rest();
    return [[all, "all:ac"], [shown(w), "X:xy"], [w.sent, []], [w.disk, { all: ["a", "c"], X: ["x", "y"] }]];
  },
  // ---- one item deleted twice
  async "deleted, undone before that delete's answer, the bar edited, deleted and undone again: it is on the bar, whatever the late answer says"() {
    const out = [];
    for (const of of ["all", "X"]) for (const lost of [false, true]) {
      const w = world({ all: "abc", X: "abc" }); if (of === "X") { void w.pick("X"); await w.rest(); }
      const t = await w.b.trashStart(new Set(["b"])); w.del("b");
      const u = w.undo("b"); await w.rest(); await u; const back = shown(w);
      w.edit([...w.on.videoPaths, "d"]); await w.rest();
      await w.gone("b"); const off = shown(w);
      const u2 = w.undo("b"); await w.rest(); await u2;
      const end = lost ? w.b.trashFailed(t, async () => new Set("abcd")) : w.b.trashEnd(t, new Set()); await w.rest(); await end; await w.rest();
      out.push([back, `${of}:abc`], [off, `${of}:acd`], [shown(w), `${of}:abcd`], [[...w.disk[of]].join(""), "abcd"]);
    }
    return out;
  },
  async "deleted again after an edit, while its first delete is still to fail, and undone: it is on every bar it was on"() {
    const w = world({ all: "abc", X: "xby" }), t = await w.b.trashStart(new Set(["b"]));
    w.edit("acd"); void w.pick("X"); await w.rest(); w.edit("xyz"); await w.rest();
    await w.gone("b"); const off = J(Object.values(w.disk).map((l) => [...l].join("")));
    const u = w.undo("b"); await w.rest(); await u;
    const end = w.b.trashFailed(t, async () => new Set("abcdxyz")); await w.rest(); await end; await w.rest();
    return [[off, J(["acd", "xyz"])], [shown(w), "X:xbyz"], [Object.values(w.disk).map((l) => [...l].join("")), ["abcd", "xbyz"]]];
  },
  async "deleted again while its first delete fails: it stays off the bar until the second ends, which alone says whether it is back"() {
    const out = [];
    for (const lost of [false, true]) for (const second of ["goes", "stays"]) {
      const w = world({ all: "abc" }), set = new Set(["b"]);
      const t1 = await w.b.trashStart(set), t2 = await w.b.trashStart(set); w.seen.length = 0;
      const e1 = lost ? w.b.trashFailed(t1, async () => new Set("abc")) : w.b.trashEnd(t1, set); await w.rest(); await e1; await w.rest();
      const mid = shown(w), flashed = w.seen.some((l) => l.includes("b"));
      if (second === "goes") w.del("b");
      const e2 = w.b.trashEnd(t2, second === "goes" ? new Set() : set); await w.rest(); await e2; await w.rest(); const last = shown(w);
      if (second === "goes") { const u = w.undo("b"); await w.rest(); await u; }
      out.push([mid, "all:ac"], [flashed, false], [last, second === "goes" ? "all:ac" : "all:abc"], [shown(w), "all:abc"], [[...w.disk.all].join(""), "abc"]);
    }
    return out;
  },
  async "…the second one failing first: it is back once the first has failed too"() {
    const w = world({ all: "abc" }), set = new Set(["b"]);
    const t1 = await w.b.trashStart(set), t2 = await w.b.trashStart(set);
    const e2 = w.b.trashEnd(t2, set); await w.rest(); await e2; await w.rest(); const mid = shown(w);
    const e1 = w.b.trashFailed(t1, async () => new Set("abc")); await w.rest(); await e1; await w.rest();
    return [[mid, "all:ac"], [shown(w), "all:abc"], [[...w.disk.all].join(""), "abc"]];
  },
  async "an edit made while the Undo is answered keeps what it brings back"() {
    const w = world({ all: "abc" }); await w.gone("b");
    let go; const u = w.undo("b", new Promise((ok) => { go = ok; })); await tick();
    w.edit("acd"); await w.rest(); const mid = [...w.disk.all].join(""); go(); await w.rest(); await u; await w.rest();
    return [[mid, "acd"], [shown(w), "all:abcd"], [[...w.disk.all].join(""), "abcd"]];
  },
  async "restored from the trash's list before its delete's answer, the bar edited meanwhile: it stays on the bar"() {
    const w = world({ all: "abc" }), t = await w.b.trashStart(new Set(["b"])); w.del("b");
    const r = w.listRestore("b"); await w.rest(); await r; const back = shown(w);
    w.edit([...w.on.videoPaths].filter((p) => p !== "c")); await w.rest(); const mid = w.disk.all.join("");
    const end = w.b.trashEnd(t, new Set()); await w.rest(); await end;
    return [[back, "all:abc"], [mid, "ab"], [shown(w), "all:ab"], [w.disk.all, ["a", "b"]]];
  },
  async "one restored from the trash's list, taken off the bar, then deleted and undone: the Undo doesn't put it on the bar again"() {
    const w = world({ all: "abc" }); await w.gone("b");
    const l = w.listRestore("b"); await w.rest(); await l; const back = shown(w);
    w.edit("ac"); await w.rest(); await w.gone("b"); w.seen.length = 0;
    const u = w.undo("b"); await w.rest(); await u; await w.rest();
    return [[back, "all:abc"], [w.seen.some((l) => l.includes("b")), false], [shown(w), "all:ac"], [[...w.disk.all].join(""), "ac"]];
  },
  async "a delete that went through: every bar as the backend left it, nothing saved over it"() {
    const w = world({ all: "abc", X: "xby" });
    const t = await w.b.trashStart(new Set(["b"])); void w.pick("X"); await w.rest();
    w.disk.all = ["a", "c"]; w.disk.X = ["x", "y"];
    const end = w.b.trashEnd(t, new Set()); await w.rest(); await end;
    return [[shown(w), "X:xy"], [w.sent, []]];
  },
  // ---- what a read brings while the bar is edited, for All's bar and a screen's own alike
  async "an answer older than an edit: the edit stays, and the bar is read again once it is saved, on a screen's bar too"() {
    const w = world({ all: "abc", X: "xyz" });
    void w.pick("X"); await w.rest();
    void w.b.sync(); await tick(); const c = w.next("read", "X"); c.old = c.work();
    w.edit("xy"); await pause(SAVE_MS + 10); await w.next("save", "X").go();
    await c.go(); const mid = shown(w), again = !!w.next("read", "X"); await w.rest();
    return [[mid, "X:xy"], [again, true], [shown(w), "X:xy"], [w.disk, { all: "abc", X: ["x", "y"] }]];
  },
  async "a setting changed while the bar is read: the setting stays, the items another client saved come at once, both are saved"() {
    const w = world({ all: "abc" });
    w.disk.all = "abz"; const end = w.b.sync(); await tick();
    w.set({ intervalSeconds: 9 }); await w.next("read", "all").go(); const mid = [shown(w), w.on.settings];
    await w.rest(); await end;
    return [[mid, ["all:abz", { intervalSeconds: 9 }]], [shown(w), "all:abz"], [w.on.settings, { intervalSeconds: 9 }], [w.disk.all, ["a", "b", "z"]], [w.sets.all, { intervalSeconds: 9 }]];
  },
  async "a name set by the backend (a rename) comes though the bar was edited meanwhile, on a screen's bar too"() {
    const w = world({ all: "abc", X: "xyz" }); w.names = { X: "Old" };
    void w.pick("X"); await w.rest();
    w.names.X = "New"; void w.b.sync(); await tick(); w.edit("xy"); await w.next("read", "X").go();
    // the backend saves a renamed playlist's old name as its new one
    await w.next("save", "X").go(); w.names.X = "New"; await w.rest();
    return [[w.on.name, "New"], [shown(w), "X:xy"]];
  },
  async "an edit made while a read waits for the saves is newer than its answer, on every bar"() {
    const out = [];
    for (const of of ["all", "X"]) {
      const w = world({ all: "abc", X: "abc" }); if (of === "X") { void w.pick("X"); await w.rest(); }
      w.edit("ab"); void w.b.sync(); await tick(); const first = !!w.next("save", of) && !w.next("read", of);
      w.edit("a"); await w.next("save", of).go(); await tick();
      const c = w.next("read", of); c.old = c.work(); // "ab": asked before the second edit's save
      await pause(SAVE_MS + 10); await w.next("save", of).go(); await c.go(); const mid = shown(w); await w.rest();
      out.push([first, true], [mid, `${of}:a`], [shown(w), `${of}:a`], [w.disk[of], ["a"]]);
    }
    return out;
  },
  async "a read asked before a rename, a delete or an Undo never applies after that action's own read, on every bar"() {
    const out = [];
    for (const of of ["all", "X"]) for (const kind of ["sync", "pass"]) {
      const w = world({ all: "abc", X: "abc" }); w.names = { [of]: "Old" };
      void w.pick("X"); await w.rest(); if (of === "all") { void w.pick("all"); await w.rest(); }
      const pass = kind === "pass" ? w.b.ask(of) : void w.b.sync(); await tick(); const c = w.next("read", of); c.old = c.work();
      w.names[of] = "New"; void w.b.sync(); await tick(); await w.calls.findLast((x) => x.kind === "read").go(); const own = w.on.name;
      await c.go(); if (pass) w.b.bring(await pass); await w.rest();
      out.push([own, "New"], [w.on.name, "New"], [w.on.of, of]);
    }
    return out;
  },
  async "an older answer never replaces the items a newer one brought beside a setting's edit"() {
    const w = world({ all: "abc" });
    const p1 = w.b.ask("all"); await tick(); const c1 = w.next("read", "all"); c1.old = c1.work();
    w.disk.all = "abz"; const p2 = w.b.ask("all"); await tick(); const c2 = w.calls.findLast((x) => x.kind === "read");
    w.set({ intervalSeconds: 9 }); await c2.go(); w.b.bring(await p2); const newer = shown(w);
    await c1.go(); w.b.bring(await p1); const mid = shown(w); await w.rest();
    return [[newer, "all:abz"], [mid, "all:abz"], [w.on.settings, { intervalSeconds: 9 }]];
  },
  async "a rename waits for every bar's saves, not only the shown one's"() {
    const w = world({ all: "abc", X: "xyz" });
    w.edit("ab"); void w.pick("X"); await tick(); await w.next("read", "X").go(); w.edit("xy");
    let done = false; const p = w.b.saved().then(() => { done = true; }); await tick();
    const both = [!!w.next("save", "all"), !!w.next("save", "X")];
    await w.next("save", "X").go(); const early = done; await w.next("save", "all").go(); await p;
    return [[both, [true, true]], [early, false], [w.disk, { all: ["a", "b"], X: ["x", "y"] }]];
  },
  async "one bar's save on its way holds back no other bar's read"() {
    const w = world({ all: "abc", X: "xy" });
    w.edit("ab"); void w.pick("X"); await tick();
    const read = !!w.next("read", "X"); await w.rest();
    return [[read, true]];
  },
  async "a resync replaced by a newer one is over only once the newer one's list is here"() {
    const w = world({ all: "abc" });
    let done = false; const p = w.b.sync().then(() => { done = true; }); await tick(); const c = w.next("read", "all"); c.old = c.work();
    w.disk.all = "abcd"; void w.b.sync(); await tick(); await c.go(); const early = done; await w.rest(); await p;
    return [[early, false], [shown(w), "all:abcd"]];
  },
  async "saved as a playlist, another screen picked before the answer: that bar gets the name, nothing else of it changes"() {
    const w = world({ all: "abc", X: "xy" });
    const at = w.b.here(); void w.pick("X"); await w.rest(); w.disk.all = "abcd"; w.b.name(at, "N"); await w.rest();
    return [[w.names, { all: "N" }], [w.disk.all, "abcd"], [shown(w), "X:xy"], [w.on.name, null]];
  },
  async "saved as a playlist, another one loaded into the bar before the answer: it keeps the loaded one's name"() {
    const w = world({ all: "abc" });
    const at = w.b.here(); w.b.put("all", bar("nm", "M")); w.b.name(at, "N"); await w.rest();
    return [[w.names.all, "M"], [w.on.name, "M"]];
  },
  async "two screens on the same playlist: an edit on one changes that one's bar alone"() {
    const w = world({ all: "abc", X: "xy", Y: "xy" }); w.names = { X: "P", Y: "P" };
    void w.pick("X"); await w.rest(); w.edit("x"); void w.pick("Y"); await w.rest();
    return [[shown(w), "Y:xy"], [w.disk.X, ["x"]], [w.disk.Y, "xy"], [w.names, { X: "P", Y: "P" }]];
  },
  async "an Undo waits for the edit made just before it"() {
    const w = world({ all: "abc" });
    w.edit("ab"); let done = false; const p = w.b.saved().then(() => { done = true; }); await tick();
    const early = done; await w.rest(); await p;
    return [[early, false], [w.disk.all, ["a", "b"]]];
  },
  // ---- a save that fails: the edit stays, and is saved once the backend takes it
  async "a save that failed, then a read of the bar: the edit stays, and is saved by itself once saves work again"() {
    const w = world({ all: "abc" });
    w.noSave = FULL; w.edit("ab"); await pause(SAVE_MS + 10); void w.b.sync(); await w.rest(); const mid = shown(w);
    await up(w); await w.rest();
    return [[mid, "all:ab"], [shown(w), "all:ab"], [w.disk.all, ["a", "b"]]];
  },
  async "the socket back up asks for the bar: the edit goes out with that, not at the next try"() {
    const w = world({ all: "abc" });
    w.noSave = w.noRead = AWAY; w.edit("ab"); await outage(w);
    w.noSave = w.noRead = null; const pass = w.b.ask("all"); await tick(); const first = w.calls[0]?.kind; await w.rest(); w.b.bring(await pass);
    return [[first, "save"], [shown(w), "all:ab"], [w.disk.all, ["a", "b"]]];
  },
  async "tries grow apart, and none runs once everything is saved"() {
    const w = world({ all: "abc" });
    // 30 + 60 + 120 + 120 + 120 ms apart at least, whatever the machine does
    w.noSave = AWAY; w.edit("ab"); await until(() => w.tried.length); const t0 = Date.now(); await until(() => w.tried.length > 5); const took = Date.now() - t0, n = w.tried.length;
    await up(w); await w.rest(); const after = w.tried.length; await pause(2 * RETRY.most);
    return [[n > 5 && took > 400 ? "calm" : `${n} tries in ${took} ms`, "calm"], [w.tried.length, after], [w.sent.length, 1]];
  },
  async "a switch while the save fails: the bar left keeps its edit, shown again and saved later"() {
    const w = world({ all: "abc", X: "xy" });
    w.noSave = FULL; w.edit("ab"); void w.pick("X"); await w.rest(); const x = shown(w);
    void w.pick("all"); await w.rest(); const back = shown(w); void w.pick("X"); await w.rest();
    await up(w); await w.rest();
    return [[x, "X:xy"], [back, "all:ab"], [shown(w), "X:xy"], [w.disk, { all: ["a", "b"], X: "xy" }]];
  },
  async "…with no read answered either, the bar left can still be shown: all of it is known here"() {
    const w = world({ all: "abc", X: "xy" });
    w.noSave = FULL; w.edit("ab"); void w.pick("X"); await w.rest();
    w.noSave = w.noRead = AWAY; void w.pick("all"); await outage(w); const back = shown(w), play = (await w.b.barFor("all")).videoPaths.join("");
    return [[back, "all:ab"], [play, "ab"]];
  },
  async "several edits on two bars while it is away: one save a bar once it is back, the newest"() {
    const w = world({ all: "abc", X: "xyz" });
    w.noSave = FULL; w.edit("ab"); await pause(SAVE_MS + 10); w.edit("a"); void w.pick("X"); await w.rest();
    w.edit("xy"); await pause(SAVE_MS + 10); w.edit("x"); await outage(w);
    await up(w); await w.rest();
    return [[[...w.sent].sort(), [["X", "x"], ["all", "a"]]], [w.disk, { all: ["a"], X: ["x"] }], [shown(w), "X:x"]];
  },
  async "a hidden bar's name saved after its failed edit loses nothing of the edit"() {
    const w = world({ all: "abc", X: "xy" });
    const at = w.b.here(); w.noSave = FULL; w.edit("ab"); void w.pick("X"); await w.rest(); w.b.name(at, "N"); await outage(w);
    await up(w); await w.rest();
    return [[w.disk.all, ["a", "b"]], [w.names, { all: "N" }], [w.sent, [["all", "ab"]]]];
  },
  async "…and that name alone, unsaved, takes nothing of the bar's answer but the name"() {
    const w = world({ all: "abc", X: "xy" });
    const at = w.b.here(); void w.pick("X"); await w.rest(); w.noSave = FULL; w.b.name(at, "N"); w.disk.all = "abcd";
    void w.pick("all"); await w.rest();
    return [[shown(w), "all:abcd"], [w.on.name, "N"]];
  },
  async "an edit made while a save is failing goes out after it, whole"() {
    const w = world({ all: "abc" });
    w.edit("ab"); await pause(SAVE_MS + 10); w.edit("a"); await pause(SAVE_MS + 10); await w.next("save", "all").fail(); await w.rest();
    return [[w.sent, [["all", "a"]]], [shown(w), "all:a"]];
  },
  async "said once however many tries fail, again only after everything was saved, and never when it recovers soon"() {
    const w = world({ all: "abc" });
    w.noSave = AWAY; w.edit("ab"); await until(() => w.tried.length); await up(w); await w.rest(); const soon = w.told.length;
    w.noSave = AWAY; w.edit("a"); await until(() => w.told.length); w.edit("b"); await outage(w); const once = [...w.told];
    await up(w); await w.rest(); w.noSave = FULL; w.edit("c"); await until(() => w.told.length > 1); await outage(w);
    return [[soon, 0], [once, [["away", true]]], [w.told, [["away", true], ["full", true]]]];
  },
  async "a refusal (4xx) is said, never sent again, and the bar is as last saved; the next edit is saved"() {
    const w = world({ all: "abc" });
    w.noSave = BAD; w.edit("ab"); await until(() => w.tried.length); await pause(2 * RETRY.most); await w.rest(); const mid = [shown(w), w.tried.length, w.told];
    w.noSave = null; w.edit("ac"); await w.rest();
    return [[mid, ["all:abc", 1, [["bad", false]]]], [w.disk.all, ["a", "c"]], [shown(w), "all:ac"]];
  },
  async "…with an edit made while it was on its way: that one stays and is sent"() {
    const w = world({ all: "abc" });
    w.edit("ab"); await pause(SAVE_MS + 10); w.edit("a"); await w.next("save", "all").fail(BAD); await w.rest();
    return [[shown(w), "all:a"], [w.disk.all, ["a"]], [w.told, [["bad", false]]]];
  },
  async "who waits for the saves never hangs: a rename or an Undo is told why, a Play, a read and a delete go on with the edit"() {
    const w = world({ all: "abc", X: "xy" });
    w.noSave = FULL; w.edit("ab"); const out = [await ended(w.b.saved())];
    void w.pick("X"); await w.rest(); const p = w.b.barFor("all"); await w.rest();
    out.push((await p).videoPaths.join(""), await ended(w.b.saved()), await ended(w.b.trashStart(new Set(["y"]))));
    w.noSave = BAD; out.push(await ended(w.b.saved())); w.noSave = null; out.push(await ended(w.b.saved()));
    return [[out, ["full", "ab", "full", "done", "bad", "done"]]];
  },
  async "a delete that goes through while an edit is unsaved: what went comes back on no bar, the edit stays"() {
    const w = world({ all: "abcd", X: "xy" });
    w.noSave = FULL; w.edit("abc"); const t = await w.b.trashStart(new Set(["b"])); w.disk.all = ["a", "c", "d"];
    const end = w.b.trashEnd(t, new Set()); await w.rest(); await end; const mid = shown(w);
    void w.pick("X"); await w.rest(); void w.pick("all"); await w.rest(); const back = shown(w);
    await up(w); await w.rest();
    return [[mid, "all:ac"], [back, "all:ac"], [w.disk.all, ["a", "c"]]];
  },
  async "a delete that fails while an edit is unsaved: its item is back on the bar it was on, shown or not, with the edit"() {
    const w = world({ all: "abcd", X: "xy" });
    w.noSave = FULL; w.edit("abc"); const t = await w.b.trashStart(new Set(["b"])); w.edit("a"); void w.pick("X"); await w.rest();
    w.noSave = w.noRead = AWAY; const end = await ended(w.b.trashFailed(t, async () => { throw AWAY; }));
    w.noRead = null; await up(w); await w.rest();
    return [[end, "done"], [w.disk.all, ["a", "b"]], [shown(w), "X:xy"]];
  },
  async "what the backend made of a late save (an item trashed elsewhere) is read once it is in"() {
    const w = world({ all: "abc" });
    w.noSave = AWAY; w.edit("ab"); await until(() => w.tried.length); await up(w);
    await w.next("save", "all").go(); w.disk.all = ["a"]; await w.rest();
    return [[shown(w), "all:a"]];
  },
};

// all at once: each has a world of its own and mostly waits
let bad = 0;
await Promise.all(Object.entries(CASES).map(async ([name, run]) => {
  let got;
  try { got = await Promise.race([run(), pause(20_000).then(() => [["never ended", ""]])]); } catch (e) { got = [[`threw ${e.message}`, ""]]; }
  for (const [is, want] of got) if (J(is) !== J(want)) { console.error(`playlist-bar: ${name}: got ${J(is)}, want ${J(want)}`); bad++; }
}));
process.exit(bad ? 1 : 0); // (a case may leave its saves failing, tried again for ever)
