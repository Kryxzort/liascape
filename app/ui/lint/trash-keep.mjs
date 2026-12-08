// `npm run lint`'s check of src/store/trashKeep.ts: after a delete whose trash failed for some items, those items go back
// on the playlist bar where they were (the delete took every requested item off the bar before the answer, so a playlist
// save that fired meanwhile had them gone). Each case runs the function itself.
//   node lint/trash-keep.mjs
import { afterFailedTrash, keepFailed } from "../src/store/trashKeep.ts";

const cases = [
  // [name, bar before the delete, the backend's bar afterwards, failed, expected]
  ["a failed item returns to its place", ["a", "b", "c", "d"], ["a", "d"], ["b"], ["a", "b", "d"]],
  ["several failed ones keep their order", ["a", "b", "c", "d", "e"], ["a", "e"], ["b", "d"], ["a", "b", "d", "e"]],
  ["a failed first item returns first", ["a", "b", "c"], ["c"], ["a"], ["a", "c"]],
  ["a failed last item returns last", ["a", "b", "c"], ["a"], ["c"], ["a", "c"]],
  ["one the backend kept is not doubled", ["a", "b", "c"], ["a", "b"], ["b"], ["a", "b"]],
  ["a path not on the bar before is not added", ["a", "b"], ["a"], ["z"], ["a"]],
  ["a trashed item stays off", ["a", "b", "c"], ["a", "c"], [], ["a", "c"]],
  ["every item failed", ["a", "b"], [], ["a", "b"], ["a", "b"]],
];
let bad = 0;
for (const [name, before, current, failed, want] of cases) {
  const got = keepFailed(before, current, new Set(failed));
  if (JSON.stringify(got) !== JSON.stringify(want)) { console.error(`trash-keep: ${name}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`); bad++; }
}
// what the store does with it: the bar to show and whether to save it. A failed item is saved back even when the backend's
// bar already holds it (a playlist save sent meanwhile may land after that read, without it); and nothing goes back into
// a bar another playlist replaced while the trash ran (it would join that playlist and be saved under its name)
const after = [
  // [name, before, current, failed, same bar, expected {bar, save}]
  ["a failed item comes back and is saved", ["a", "b"], ["a"], ["b"], true, { bar: ["a", "b"], save: true }],
  ["the backend's bar already holds it: saved all the same", ["a", "b"], ["a", "b"], ["b"], true, { bar: ["a", "b"], save: true }],
  ["another playlist loaded meanwhile: left alone", ["a", "b"], ["x", "y"], ["b"], false, { bar: ["x", "y"], save: false }],
  ["nothing failed: nothing saved", ["a", "b"], ["a"], [], true, { bar: ["a"], save: false }],
];
for (const [name, before, current, failed, same, want] of after) {
  const got = afterFailedTrash(before, current, new Set(failed), same);
  if (JSON.stringify(got) !== JSON.stringify(want)) { console.error(`trash-keep: ${name}: got ${JSON.stringify(got)}, want ${JSON.stringify(want)}`); bad++; }
}
if (bad) process.exit(1);
