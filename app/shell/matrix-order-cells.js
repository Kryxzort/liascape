// The UI matrix's cells for a shuffled playlist that advances on the end of each video (`shuffle:advanceOnEnd`), required
// by probe-matrix.js. A module of its own so probe-matrix.js carries one line for them (scripts/matrix-cells-for.sh maps a
// change here to these cells alone).
//
// k1..k3 play 30 s, so twelve end-of-video advances over them would take six minutes. The cell imports four 2 s clips of
// its own instead (clipFixture) and plays the shuffle over them: twelve plays take ~25 s, the same as `shuffle:rotation`'s
// twelve 2 s timer switches. The order contract is the one of the other shuffle cells (probe-matrix.js § "the order a
// shuffle plays"): every cycle one pass over the playlist bar, no item twice in a row, not the playlist bar's own order.
// What this adds is the pair: every switch after the first is the program's own aligned one (`align: end`, origin
// `program:`), no sooner than the clip can have ended.
"use strict";

const N_CLIPS = 4;     // a cycle; three cycles = twelve plays tell "a fresh order each cycle" from "the playlist bar's order"
const CLIP_SECS = 2;
const PLAYS = 12;
const TITLES = Array.from({ length: N_CLIPS }, (_, i) => `shAe${i + 1}`);

module.exports = (d) => {
  const { K, events, ui, post, http, sleep, waitFor, PS, clipFixture, dropFixture, shuffleOrder, notPlaylistBarOrder } = d;

  // a clip that an earlier run of this cell left in the library (it died between the import and its cleanup)
  async function dropLeftovers() {
    for (const i of (await http("GET", "/library")).json || []) if (TITLES.includes(i.title)) await post("/library/delete", i);
  }
  const names = (c, paths) => paths.map((p) => `c${c.clips.indexOf(p) + 1}`);

  return {
    "advanceOnEnd": { states: ["idle"], switch: true,
      // imported and the playlist posted before the UI loads: it reads the bar like a real session's
      async pre(c) {
        await dropLeftovers();
        c.clips = [];
        for (const t of TITLES) c.clips.push(await clipFixture(t, CLIP_SECS));
        c.have = c.clips.every(Boolean);
        if (!c.have) return;
        await post("/playlist/state", { videoPaths: c.clips, name: null,
          settings: PS({ order: 1, switchWhenVideoEnds: true, intervalSeconds: 0, transitionDurationMs: 300 }) });
      },
      async run(c) {
        if (!c.have) return;
        const t0 = Date.now();
        await ui(`m.click(document.querySelector(".play-btn"), "Play");`);
        const sched = () => events.filter((e) => e._t >= t0 && e.event === "transition.scheduled");
        c.done = await waitFor(() => sched().length >= PLAYS, 75000, 100);
        c.sched = sched().slice(0, PLAYS).map((e) => ({ path: e.path, align: e.align, origin: String(e.origin) }));
        c.started = events.filter((e) => e._t >= t0 && e.event === "transition.started").map((e) => e._t);
        await post("/stop"); // an advancing rotation would go on through the snapshot
        c.ps = (await http("GET", "/playlist/state")).json;
        // the clips go back out of the library, the playlist bar to the usual three
        await post("/playlist/state", { videoPaths: [K[0], K[1], K[2]], settings: PS(), name: null });
        for (const p of c.clips) await dropFixture(p);
        await sleep(300);
      }, exp: { paused: false }, check(c) {
        if (!c.have) return [`couldn't import the ${CLIP_SECS} s clips (${JSON.stringify(c.clips)})`];
        const plays = c.sched.map((s) => s.path), bar = c.clips, nm = (l) => names(c, l);
        const v = c.done ? [] : [`only ${c.sched.length} of ${PLAYS} plays in 75 s with ${CLIP_SECS} s clips and advance-on-end`];
        v.push(...shuffleOrder(nm(plays), nm(bar)), ...notPlaylistBarOrder(nm(plays), nm(bar), 0));
        // each switch after the first is the program's own, aligned to the end of the clip on screen
        c.sched.slice(1).forEach((s, i) => {
          if (s.align !== "end") v.push(`play ${i + 2} was align ${s.align}, expected end (advance-on-end)`);
          if (!s.origin.startsWith("program:")) v.push(`play ${i + 2} came from ${s.origin}, expected the rotation's program`);
        });
        // no sooner than a clip can end: a timer or a "now" switch would put them well under that
        const gaps = c.started.slice(1).map((t, i) => t - c.started[i]);
        const early = gaps.filter((g) => g < CLIP_SECS * 1000 / 2);
        if (early.length) v.push(`${early.length} plays began under ${CLIP_SECS * 500} ms after the one before (gaps ${JSON.stringify(gaps)} ms): not waiting for the clip's end`);
        if (c.ps?.settings?.order !== 1) v.push(`playlist order ${c.ps?.settings?.order}, expected 1 (shuffle)`);
        if (c.ps?.settings?.switchWhenVideoEnds !== true) v.push(`switchWhenVideoEnds ${c.ps?.settings?.switchWhenVideoEnds}, expected true`);
        if (JSON.stringify(c.ps?.videoPaths) !== JSON.stringify(bar)) v.push("the playlist bar was reordered or changed while the shuffle played");
        return v;
      } },
  };
};
