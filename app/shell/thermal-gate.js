// The UI matrix holds new cells while the system SSD is hot: scripts/test-ui-matrix.sh keeps LIASCAPE_MATRIX_THERMAL_HOLD's
// file (scripts/test-lock.sh lt_thermal_gate) saying how many of the run's stacks may start a cell now, and stack i waits
// while i is not below that number. A cell already running finishes; no file means the drive is cool. probe-matrix.js
// waits with its shard's number; every other probe runs one stack and waits in its cell runner (cellGate), after its
// --only filter and before the cell: none of them has a per-cell limit.
// The run's ceiling grows by the time this stack really waited here, never by how long the gate holds anyone: a stack
// running a cell, a hung one too, adds nothing to it, so a drive held warm for hours can't keep a hung stack alive.
// LIASCAPE_MATRIX_THERMAL_WAITED's file says "<ms of the waits that ended> [<since when the open one runs, epoch ms>
// <this process's pid>]", one line written whole; the run reads it with lt_thermal_waited (an open wait counts while its
// process lives). Guard: scripts/test-lock-thermal.sh
const fs = require("fs");

function noteWait(line) {
  const f = process.env.LIASCAPE_MATRIX_THERMAL_WAITED;
  if (!f) return;
  try { fs.writeFileSync(`${f}.${process.pid}.new`, `${line}\n`); fs.renameSync(`${f}.${process.pid}.new`, f); } catch { /* the ceiling then counts less: it ends a run sooner, never later */ }
}

// resolves once stack `stack` may start a cell; the ms it waited
async function thermalGate(file, stack, pollMs = 500) {
  const t0 = Date.now();
  if (!file) return 0;
  let total = null;
  for (;;) {
    let allowed = NaN;
    try { allowed = parseInt(fs.readFileSync(file, "utf8"), 10); } catch { /* no file: the drive is cool */ }
    if (!(stack >= allowed)) break;
    if (total === null) {
      total = 0;
      try { total = parseInt(fs.readFileSync(process.env.LIASCAPE_MATRIX_THERMAL_WAITED, "utf8"), 10) || 0; } catch { /* none yet */ }
      noteWait(`${total} ${t0} ${process.pid}`);
    }
    await new Promise((r) => setTimeout(r, pollMs));
  }
  if (total !== null) noteWait(`${total + Date.now() - t0}`);
  return Date.now() - t0;
}

// a one-stack probe's cell runner: resolves once the gate lets it start its next cell
const cellGate = (pollMs) => thermalGate(process.env.LIASCAPE_MATRIX_THERMAL_HOLD, 0, pollMs);

module.exports = { thermalGate, cellGate };
