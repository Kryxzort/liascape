// The cell names of a probe, without running it (scripts/arm-cell-counts.py counts the landing's cells from them): each probe's
// cell function (`cell`, `run` in probe-recover.js) starts with `if (listing(name)) return;`. Only app/shell/list-cells.js turns
// listing on, by setting the global this reads; in every other run `listing` returns false and nothing else changes.
function listing(name) {
  const names = globalThis.__liascapeCellNames;
  if (!names) return false;
  names.push(String(name));
  return true;
}
// a probe that names a cell only after an earlier cell found something to act on (its body is skipped here) asks this
listing.on = () => !!globalThis.__liascapeCellNames;
module.exports = { listing };
