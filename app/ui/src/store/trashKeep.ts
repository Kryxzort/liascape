// A delete drops its items from the playlist bar before the backend answers, so a pending playlist save can't put them back
// (store `trashItems`). An item whose trash failed stays in the library, so it must stay on the bar too: this puts each
// failed path back where `before` (the bar as it was) had it, around what `current` (the backend's bar) holds now. A pending
// save posted in between had the reduced bar; this is what the next save corrects. Pure, so `lint/trash-keep.mjs` checks it.
export function keepFailed(before: readonly string[], current: readonly string[], failed: ReadonlySet<string>): string[] {
  const out = [...current];
  const have = new Set(out);
  before.forEach((p, i) => {
    if (!failed.has(p) || have.has(p)) return;
    let at = 0;
    for (let j = i - 1; j >= 0; j--) {
      const k = out.indexOf(before[j]);
      if (k >= 0) { at = k + 1; break; }
    }
    out.splice(at, 0, p);
    have.add(p);
  });
  return out;
}
