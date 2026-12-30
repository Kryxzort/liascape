// `npm run lint`'s check of src/store/itemEdits.ts: a library read that was asked before a change of an item was saved never
// puts the old value back, and one asked after it always shows what the backend says.
//   node lint/item-edits.mjs
import { itemEdits } from "../src/store/itemEdits.ts";

const DISK = [{ videoPath: "a", volume: 50, speed: 1 }, { videoPath: "b", volume: 50, speed: 1 }];
const a = (items) => { const { volume, speed } = items.find((i) => i.videoPath === "a"); return `${volume} ${speed}`; };
const world = () => itemEdits();

const CASES = {
  "nothing changed: the read as it is": () => [world().over(DISK, 1) === DISK, true],
  "a read asked while a drag waits to be saved keeps the drag's value": () => {
    const e = world(); e.note("a", { volume: 20 }, 0, true);
    return [a(e.over(DISK, 1)), "20 1"];
  },
  "a read asked while the save is on its way keeps it": () => {
    const e = world(); e.note("a", { volume: 20 }, 0, true); const done = e.saving("a"); done(1); // read 1 was asked before the answer
    return [a(e.over(DISK, 1)), "20 1"];
  },
  "a read asked once it was saved shows the backend's": () => {
    const e = world(); e.note("a", { volume: 20 }, 0, true); e.saving("a")(1);
    return [a(e.over([{ videoPath: "a", volume: 33, speed: 1 }], 2)), "33 1"];
  },
  "a refused save: the next read shows what holds": () => {
    const e = world(); e.note("a", { volume: 20 }, 0, true); e.saving("a")(null);
    return [a(e.over(DISK, 1)), "50 1"];
  },
  "a value set after the save went out stays": () => {
    const e = world(); e.note("a", { volume: 20 }, 0, true); const done = e.saving("a"); e.note("a", { volume: 30 }, 0, true); done(0);
    return [a(e.over(DISK, 1)), "30 1"];
  },
  "…and so it does when that save is refused": () => {
    const e = world(); e.note("a", { volume: 20 }, 0, true); const done = e.saving("a"); e.note("a", { volume: 30 }, 0, true); done(null);
    return [a(e.over(DISK, 1)), "30 1"];
  },
  "a change the backend told of: over a read asked before it, not one after": () => {
    const e = world(); e.note("a", { volume: 20 }, 3);
    return [`${a(e.over(DISK, 3))}, ${a(e.over(DISK, 4))}`, "20 1, 50 1"];
  },
  "each field its own; the other items are the read's own objects": () => {
    const e = world(); e.note("a", { volume: 20 }, 0, true); const got = e.over([{ videoPath: "a", volume: 50, speed: 2 }, DISK[1]], 1);
    return [`${a(got)} ${got[1] === DISK[1]}`, "20 2 true"];
  },
  "an item no read has any more stays away": () => {
    const e = world(); e.note("gone", { volume: 20 }, 0, true);
    return [e.over(DISK, 1).length, 2];
  },
};
let bad = 0;
for (const [name, run] of Object.entries(CASES)) {
  const [got, want] = run();
  if (got !== want) { console.error(`item-edits: ${name}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`); bad++; }
}
if (bad) process.exit(1);
