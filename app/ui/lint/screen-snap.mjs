// `npm run lint`'s check of src/components/screenSnap.ts: where a screen's tile lands in the arrangement when it is let go
// or moved by an arrow key, and how tiles that would lie over each other are drawn.
//   node lint/screen-snap.mjs
import { snap, spread, step } from "../src/components/screenSnap.ts";

const J = JSON.stringify;
const A = { id: "A", x: 0, y: 0, w: 640, h: 360 }, B = { id: "B", x: 640, y: 0, w: 320, h: 180 }, C = { id: "C", x: 960, y: 0, w: 640, h: 360 };
const at = (t, x, y) => ({ ...t, x, y });
const C2 = at(C, 640, 0); // touching A
const over = (a, b) => a.x < b.x + b.w && b.x < a.x + a.w && a.y < b.y + b.h && b.y < a.y + a.h;
const apart = (ts) => ts.every((a, i) => ts.slice(i + 1).every((b) => !over(a, b)));
const walk = (t, others, keys) => keys.reduce((r, k) => ({ ...r, ...(step(r, others, k) ?? {}) }), t);

const cases = [
  ["let go left of A: flush, tops in line", snap(at(B, -290, 20), [A]), { x: -320, y: 0 }],
  ["let go right of A, low: bottoms in line", snap(at(B, 700, 190), [A]), { x: 640, y: 180 }],
  ["let go right of A, halfway: middles in line", snap(at(B, 660, 85), [A]), { x: 640, y: 90 }],
  ["let go above A", snap(at(B, 10, -150), [A]), { x: 0, y: -180 }],
  ["let go below A, at its right end", snap(at(B, 330, 340), [A]), { x: 320, y: 360 }],
  ["let go on A: beside it, never over it", over(at(B, ...Object.values(snap(at(B, 300, 100), [A]))), A), false],
  ["let go where two touch: above them, never over the other", snap(at(B, 600, 40), [A, C2]), { x: 640, y: -180 }],
  ["nothing else on the map: it stays", snap(at(B, 5, 6), []), { x: 5, y: 6 }],
  ["ArrowLeft from A's right goes over to its left", walk(B, [A], ["ArrowLeft"]), at(B, -320, 0)],
  ["ArrowRight back", walk(at(B, -320, 0), [A], ["ArrowRight"]), at(B, 640, 0)],
  ["ArrowUp from A's right: above it", walk(B, [A], ["ArrowUp"]), at(B, 320, -180)],
  ["ArrowDown along A's right side: top, middle, bottom", walk(B, [A], ["ArrowDown", "ArrowDown"]), at(B, 640, 180)],
  ["ArrowRight past the last place does nothing", step(at(B, 640, 0), [A], "ArrowRight"), null],
  ["a key that isn't an arrow does nothing", step(B, [A], "Enter"), null],
  ["ArrowLeft with three: into the next free place", apart([A, C, walk(at(B, 1600, 0), [A, C], ["ArrowLeft"])]), true],
  ["a layout without overlaps is drawn as it is", spread([A, B]), [A, B]],
  ["every screen at 0,0: side by side", spread([A, at(B, 0, 0), at(C, 0, 0)]), [A, at(B, 640, 0), at(C, 960, 0)]],
  ["the neighbour of a screen grown since stays on its right", spread([{ ...A, w: 3840, h: 2160 }, { ...B, x: 1920, w: 1920, h: 1080 }])[1].x, 3840],
  ["…and one under it, under", (({ x, y }) => ({ x, y }))(spread([{ ...A, w: 3840, h: 2160 }, { ...B, x: 0, y: 1080, w: 1920, h: 1080 }])[1]), { x: 0, y: 2160 }],
];
let bad = 0;
for (const [name, is, want] of cases) if (J(is) !== J(want)) { console.error(`screen-snap: ${name}: got ${J(is)}, want ${J(want)}`); bad++; }
// every place an arrow reaches is flush and over nothing, and each is reached from any other
const from = at(B, 1280, 0), seen = new Map([[J([from.x, from.y]), from]]);
for (const t of seen.values()) for (const k of ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"]) {
  const n = walk(t, [A, C2], [k]);
  if (!apart([A, C2, n])) { console.error(`screen-snap: ${k} from ${J(t)} lands on another tile: ${J(n)}`); bad++; }
  seen.set(J([n.x, n.y]), seen.get(J([n.x, n.y])) ?? n);
}
// beside two that touch: 3 places at each end, 6 along the top and 6 along the bottom
if (seen.size !== 6 + 2 * 6) { console.error(`screen-snap: the arrows reach ${seen.size} places beside two screens, want 18`); bad++; }
if (bad) process.exit(1);
