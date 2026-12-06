#!/usr/bin/env bash
# Hermetic test of the dead-export check (scripts/check-dead-exports.sh, Knip over app/ui):
#   clean:   the tree as committed passes
#   export:  a new `export const` nothing imports fails, naming the export
#   type:    a new unused exported type fails
#   local:   an export used only in its own file fails (it should lose `export`)
#   used:    the same export imported by another file passes
# Works on a copy of app/ui's sources in a temp folder (node_modules linked), never the checkout's files.
# Usage: bash scripts/test-dead-exports.sh   Needs app/ui/node_modules (npm ci). Last line `RESULT pass=N fail=M`.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"
. "$ROOT/scripts/test-lock.sh" # one heavy test run at a time on this machine
[ -x "$ROOT/app/ui/node_modules/.bin/knip" ] || { echo "missing app/ui/node_modules (cd app/ui && npm ci)"; exit 2; }
T=$(mktemp -d /tmp/liascape-deadexports-XXXXXX)
trap 'rc=$?; trap - EXIT INT TERM HUP; lp_tmp_done "$T" /tmp/liascape-deadexports- "$rc"' EXIT INT TERM HUP
U="$T/ui"; mkdir -p "$U"
for f in src lint knip.json package.json tsconfig.json tsconfig.app.json tsconfig.node.json vite.config.ts index.html eslint.config.js; do
  cp -r "$ROOT/app/ui/$f" "$U/"
done
ln -s "$ROOT/app/ui/node_modules" "$U/node_modules"
M="$U/src/components/motion.ts"
pass=0; fail=0
ok() { pass=$((pass+1)); echo "PASS $1"; }
bad() { fail=$((fail+1)); echo "FAIL $1"; }
run() { (cd "$U" && node_modules/.bin/knip 2>&1); }
out=$(run) && ok "clean: the committed tree passes" || bad "clean: $out"
printf '\nexport const PLANTED_DEAD = 1;\n' >> "$M"
out=$(run); rc=$?
[ $rc -ne 0 ] && echo "$out" | grep -q PLANTED_DEAD && ok "export: a dead export fails and is named" || bad "export: rc=$rc $out"
echo "$out" | sed 's/^/    /'
sed -i '/PLANTED_DEAD/d' "$M"
printf '\nexport type PlantedDeadType = { a: 1 };\n' >> "$M"
out=$(run); rc=$?
[ $rc -ne 0 ] && echo "$out" | grep -q PlantedDeadType && ok "type: a dead exported type fails" || bad "type: rc=$rc $out"
sed -i '/PlantedDeadType/d' "$M"
printf '\nexport const PLANTED_LOCAL = 2;\nconst planted_use = PLANTED_LOCAL + 1;\nvoid planted_use;\n' >> "$M"
out=$(run); rc=$?
[ $rc -ne 0 ] && echo "$out" | grep -q PLANTED_LOCAL && ok "local: an export only its own file uses fails" || bad "local: rc=$rc $out"
printf 'import { PLANTED_LOCAL } from "./motion";\nexport const PLANTED_USER = PLANTED_LOCAL;\n' > "$U/src/components/plantedUser.ts"
printf 'import { PLANTED_USER } from "./plantedUser";\nvoid PLANTED_USER;\n' >> "$M"
out=$(run); rc=$?
[ $rc -eq 0 ] && ok "used: an export another file imports passes" || bad "used: rc=$rc $out"
echo "RESULT pass=$pass fail=$fail"
[ $fail -eq 0 ]
