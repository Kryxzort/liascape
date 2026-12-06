#!/usr/bin/env bash
# Hermetic test of the nightly motion-off judge's gate (app/shell/motion-off-judge.js): its JSONL file is the run's only
# record of what moved with motion off, so a finding it can't write down must fail the run, never vanish. The judge is
# loaded under plain node with a stand-in `electron` (no window, no display); a stand-in page reports one finding, a
# probe's `PASS <cell>` line settles it, `app.exit(0)` ends the run. Cases:
#   written:      LIASCAPE_OUT is a folder → the finding is in motion-off-judge.jsonl, the exit code stays 0
#   unwritable:   LIASCAPE_OUT is a folder that doesn't exist → the exit code is not 0 and a MOTION-OFF line says why
#   no-out:       LIASCAPE_OUT unset → the same
#   nothing:      no finding and an unwritable folder → the exit code stays 0 (only a lost finding fails)
# Every file is under a temp folder, removed on exit.
# Usage: bash scripts/test-motion-off-judge.sh   Needs: node. Last line `RESULT pass=N fail=M`.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"
T=$(mktemp -d /tmp/liascape-mojudge-XXXXXX)
trap 'rc=$?; trap - EXIT INT TERM HUP; lp_tmp_done "$T" /tmp/liascape-mojudge- "$rc"' EXIT INT TERM HUP
mkdir -p "$T/out"

cat > "$T/harness.js" <<'EOF'
// argv[2] = "finding" | "none": whether the stand-in page reports a finding. Prints `EXIT <code>` for the code the run ends with.
const Module = require("module");
const handlers = {}, wc = { on: (n, f) => { handlers[n] = f; } };
let created, exitCode = null;
const app = { on: (n, f) => { if (n === "web-contents-created") created = f; }, exit: (c) => { exitCode = c; } };
const load = Module._load;
Module._load = function (req, ...r) { return req === "electron" ? { app } : load.call(this, req, ...r); };
process.type = "browser";
require(process.env.JUDGE);
setImmediate(() => setImmediate(() => {
  created({}, wc);
  if (process.argv[2] === "finding")
    handlers["console-message"]({ message: '[motion-off] ' + JSON.stringify({ kind: "transition", prop: "transform", el: "div.planted" }) });
  console.log("PASS some:cell");
  app.exit(0);
  console.log("EXIT " + exitCode);
}));
EOF

pass=0; fail=0
check() { if [ "$2" = ok ]; then pass=$((pass + 1)); echo "PASS $1"; else fail=$((fail + 1)); echo "FAIL $1 — $3"; fi; }
run() { # <finding|none> <out dir or empty>: the harness's output; its own exit code is the harness's, not the run's
  local out=$2; if [ -n "$out" ]; then env -u LIASCAPE_OUT JUDGE="$ROOT/app/shell/motion-off-judge.js" LIASCAPE_OUT="$out" node "$T/harness.js" "$1" 2>&1
  else env -u LIASCAPE_OUT JUDGE="$ROOT/app/shell/motion-off-judge.js" node "$T/harness.js" "$1" 2>&1; fi
}
exit_of() { grep -o '^EXIT .*' | tail -1 | sed 's/^EXIT //'; }

o=$(run finding "$T/out"); c=$(echo "$o" | exit_of)
{ [ "$c" = 0 ] && [ "$(wc -l < "$T/out/motion-off-judge.jsonl" 2>/dev/null)" = 1 ]; } \
  && check written ok || check written bad "exit '$c', lines '$(wc -l < "$T/out/motion-off-judge.jsonl" 2>/dev/null)': $o"

o=$(run finding "$T/missing/dir"); c=$(echo "$o" | exit_of)
{ [[ "$c" =~ ^[0-9]+$ ]] && [ "$c" != 0 ] && echo "$o" | grep -q 'could not record'; } \
  && check unwritable ok || check unwritable bad "the run ended with exit '${c:-none}', not failing on a lost finding: $o"

o=$(run finding ""); c=$(echo "$o" | exit_of)
{ [[ "$c" =~ ^[0-9]+$ ]] && [ "$c" != 0 ]; } \
  && check no-out ok || check no-out bad "the run ended with exit '${c:-none}', not failing on a lost finding: $o"

o=$(run none "$T/missing/dir"); c=$(echo "$o" | exit_of)
[ "$c" = 0 ] && check nothing ok || check nothing bad "exit '$c' with nothing to record: $o"

echo "RESULT pass=$pass fail=$fail"
[ "$fail" = 0 ]
