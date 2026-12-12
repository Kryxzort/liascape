// The UI matrix holds new cells while the system SSD is hot: scripts/test-ui-matrix.sh keeps LIASCAPE_MATRIX_THERMAL_HOLD's
// file (scripts/test-lock.sh lt_thermal_gate) saying how many of the run's stacks may start a cell now, and stack i waits
// while i is not below that number. A cell already running finishes; no file means the drive is cool. probe-matrix.js
// waits with its shard's number; every other probe runs one stack and waits in its cell runner (cellGate), after its
// --only filter and before the cell: none of them has a per-cell limit.
// The gate never rejects: every probe awaits it outside its cell's catch, so a failure here (a file it can't read, any
// other error) lets the cell go and says why on the probe's output, once a reason, rather than end the probe unrecorded.
// The run's ceiling grows by the time this stack really waited here, never by how long the gate holds anyone: a stack
// running a cell, a hung one too, adds nothing to it, so a drive held warm for hours can't keep a hung stack alive.
// LIASCAPE_MATRIX_THERMAL_WAITED's file says "<ms of the waits that ended> [<since when the open one runs, epoch ms>
// <this process's pid>]", one line written whole; the run reads it with lt_thermal_waited (an open wait counts while its
// process lives, so a wait's close that can't be written is written plainly, else the file goes: the ceiling then
// counts less and ends a run sooner, never later; a file that can't go either ends the probe before its cell).
// Guard: scripts/test-lock-thermal.sh § the other probes (each probe's gate after its --only filter, a failing gate, a
// failed close); scripts/test-lock-thermal.sh § the run's ceiling
const fs = require("fs");

const said = new Set();
function say(reason) {
  if (said.has(reason)) return;
  said.add(reason);
  console.log(`== the thermal gate: ${reason}`);
}

// the waited file says `line`, written whole; false when it couldn't be
function noteWait(line) {
  const f = process.env.LIASCAPE_MATRIX_THERMAL_WAITED;
  if (!f) return true;
  const tmp = `${f}.${process.pid}.new`;
  try { fs.writeFileSync(tmp, `${line}\n`); fs.renameSync(tmp, f); return true; } catch (e) {
    try { fs.unlinkSync(tmp); } catch { /* never written */ }
    say(`can't write ${f} (${e.message})`);
    return false;
  }
}

// an open wait closed with `ms` in all: never left open, where it would count on while this process runs its cells
function closeWait(ms) {
  for (let i = 0; i < 3; i++) if (noteWait(`${ms}`)) return;
  const f = process.env.LIASCAPE_MATRIX_THERMAL_WAITED;
  try { fs.writeFileSync(f, `${ms}\n`); return; } catch { /* nor plainly */ }
  try { fs.unlinkSync(f); say(`removed ${f}: the run's ceiling no longer counts this stack's earlier waits`); } catch (e) {
    // the open record stays, and would count this stack's cells (a hung one's too) as waits for as long as it lives: the
    // probe ends here instead, before its cell, which the run records as a probe that ended early; with its pid gone
    // the record counts no more
    console.log(`ABORT the thermal gate: can't close ${f}'s open wait (nor write it: see above; nor remove it: ${e.message}) — ending this probe`);
    process.exit(3);
  }
}

// resolves once stack `stack` may start a cell; the ms it waited
async function thermalGate(file, stack, pollMs = 500) {
  const t0 = Date.now();
  if (!file) return 0;
  let total = null;
  try {
    for (;;) {
      let allowed = NaN;
      try { allowed = parseInt(fs.readFileSync(file, "utf8"), 10); } catch (e) {
        if (e.code !== "ENOENT") say(`can't read ${file} (${e.code || e.message}): cells go on as if the drive were cool`);
      }
      if (!(stack >= allowed)) break;
      if (total === null) {
        total = 0;
        try { total = parseInt(fs.readFileSync(process.env.LIASCAPE_MATRIX_THERMAL_WAITED, "utf8"), 10) || 0; } catch { /* none yet */ }
        noteWait(`${total} ${t0} ${process.pid}`);
      }
      await new Promise((r) => setTimeout(r, pollMs));
    }
  } catch (e) {
    say(`${e.message}: cells go on`);
  }
  if (total !== null) closeWait(total + Date.now() - t0);
  return Date.now() - t0;
}

// a probe's cell runner: resolves once the gate lets it start its next cell (its stack's number in a parallel run, from
// LIASCAPE_MATRIX_STACK; a single stack's 0)
const cellGate = (pollMs) => thermalGate(process.env.LIASCAPE_MATRIX_THERMAL_HOLD, +(process.env.LIASCAPE_MATRIX_STACK || 0), pollMs);

module.exports = { thermalGate, cellGate };
