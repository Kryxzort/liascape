// The cells a probe runs: LIASCAPE_ONLY (a regex over the cell names) and, on one of scripts/test-ui-matrix.sh's
// parallel stacks, LIASCAPE_SHARD "<i>/<N>": a cell runs on the stack its name hashes to. By name, never by position: a
// probe asks ONLY.test(name) for its set-up too (set up only when one of its cells runs), outside and before its cells,
// so where a cell runs can't depend on what ran first. Within a stack the cells keep the probe's order (a cell that
// empties the library still runs last). null = every cell.  Guard: scripts/test-land-agent.sh § 5f
function shardOf(name, n) {
  let h = 0x811c9dc5; // FNV-1a
  for (const ch of name) h = Math.imul(h ^ ch.codePointAt(0), 0x01000193) >>> 0;
  return h % n;
}
function cellFilter(env = process.env) {
  const re = env.LIASCAPE_ONLY ? new RegExp(env.LIASCAPE_ONLY) : null;
  const m = /^(\d+)\/(\d+)$/.exec(env.LIASCAPE_SHARD || "");
  if (!m || +m[2] <= 1) return re;
  const i = +m[1], n = +m[2];
  return { test: (name) => (!re || re.test(name)) && shardOf(name, n) === i };
}
module.exports = cellFilter;
