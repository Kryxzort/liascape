// The UI matrix holds new cells while the system SSD is hot: scripts/test-ui-matrix.sh keeps LIASCAPE_MATRIX_THERMAL_HOLD's
// file (scripts/test-lock.sh lt_thermal_gate) saying how many of the run's stacks may start a cell now, and stack i waits
// while i is not below that number. A cell already running finishes; no file means the drive is cool. probe-matrix.js
// waits with its shard's number; every other probe runs one stack and waits in its cell runner (cellGate), after its
// --only filter and before the cell: none of them has a per-cell limit, and the run's ceiling grows by the time held.
// Guard: scripts/test-lock-thermal.sh
const fs = require("fs");

// resolves once stack `stack` may start a cell; the ms it waited
async function thermalGate(file, stack, pollMs = 500) {
  const t0 = Date.now();
  if (!file) return 0;
  for (;;) {
    let allowed = NaN;
    try { allowed = parseInt(fs.readFileSync(file, "utf8"), 10); } catch { /* no file: the drive is cool */ }
    if (!(stack >= allowed)) return Date.now() - t0;
    await new Promise((r) => setTimeout(r, pollMs));
  }
}

// a one-stack probe's cell runner: resolves once the gate lets it start its next cell
const cellGate = (pollMs) => thermalGate(process.env.LIASCAPE_MATRIX_THERMAL_HOLD, 0, pollMs);

module.exports = { thermalGate, cellGate };
