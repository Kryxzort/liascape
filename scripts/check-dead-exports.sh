#!/usr/bin/env bash
# Fails when app/ui has an export nothing else uses (Knip, app/ui/knip.json): drop the `export` when only its own file
# uses it, delete it when nothing does. `npm run lint` runs the same check. Usage: bash scripts/check-dead-exports.sh
# Needs app/ui/node_modules (npm ci). Exit 0 = clean; Knip's report on stdout.
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
[ -x "$ROOT/app/ui/node_modules/.bin/knip" ] || { echo "missing app/ui/node_modules (cd app/ui && npm ci)"; exit 2; }
cd "$ROOT/app/ui" && exec node_modules/.bin/knip
