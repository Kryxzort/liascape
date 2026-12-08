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

// What the store does after a delete some of whose items stayed: the bar to show and whether to save it. Saved whenever an
// item failed, even when `current` already holds it: a playlist save sent meanwhile (without it) may land after that read,
// and the next save is what corrects the saved bar. `sameBar` false (another playlist loaded into the bar while the trash
// ran): nothing goes back, or the item would join that playlist and be saved under its name.
export function afterFailedTrash(
  before: readonly string[], current: readonly string[], failed: ReadonlySet<string>, sameBar: boolean,
): { bar: string[]; save: boolean } {
  if (!sameBar || failed.size === 0) return { bar: [...current], save: false };
  return { bar: keepFailed(before, current, failed), save: true };
}
