#!/usr/bin/env bash
# The backend's liascape-player adapter (src/backend/Player/*.cs) against the player's command-API schema
# (docs/player/api.schema.json, generated from src/player/src/api/schema.rs; tests/api_schema.rs keeps it current):
# every verb the adapter calls, every args key and literal value it sends, every get/set path, the program node's
# props, and every field it reads, with the type its own check expects (scripts/check-player-api-schema.py).
# Then proves the check bites: copies of the sources with one field renamed or mistyped each, and a copy of the schema
# with a field the adapter reads renamed, must each fail with the finding named. Static: no build, no player, no
# network, under a second.
#   bash scripts/test-player-api-schema.sh        LIASCAPE_KEEP_TMP=1 keeps the temp folder
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"   # lp_tmp_done: the temp folder goes on exit; LIASCAPE_KEEP_TMP=1 keeps it
CHECK="$ROOT/scripts/check-player-api-schema.py"
SCHEMA="$ROOT/docs/player/api.schema.json"
SRC="$ROOT/src/backend/Player"
T=$(mktemp -d /tmp/liascape-apischema-XXXXXX)
cleanup() { rc=$?; trap - EXIT INT TERM HUP; lp_tmp_done "$T" /tmp/liascape-apischema- "$rc"; }
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
fail=0; ok() { echo "PASS $1"; }; bad() { echo "FAIL $1"; fail=1; }

if [ ! -f "$SCHEMA" ]; then
  echo "FAIL no $SCHEMA: generate it with LIASCAPE_WRITE_API_SCHEMA=1 bash scripts/test-player.sh -E 'test(=api_schema_is_current)'"
  exit 1
fi

# the adapter as it is
if python3 -I "$CHECK" --schema "$SCHEMA" --src "$SRC" > "$T/real.log" 2>&1; then
  ok "the adapter matches the schema ($(tail -1 "$T/real.log" | sed 's/^PASS //'))"
else
  bad "the adapter against the schema:"; sed 's/^/  /' "$T/real.log"
fi

# mutant FILE OLD NEW WANT: the sources with OLD → NEW once in FILE must fail with a finding containing WANT
mutant() {
  local file=$1 old=$2 new=$3 want=$4 d
  d=$(mktemp -d "$T/src-XXXXXX")
  cp "$SRC"/*.cs "$d/"
  python3 -I - "$d/$file" "$old" "$new" <<'PY' || { bad "mutant setup: \`$old\` not found once in $file"; return; }
import sys
p, old, new = sys.argv[1:4]
s = open(p).read()
if s.count(old) < 1:
    sys.exit(1)
open(p, 'w').write(s.replace(old, new, 1))
PY
  if python3 -I "$CHECK" --schema "$SCHEMA" --src "$d" > "$d/check.log" 2>&1; then
    bad "$file: \`$old\` → \`$new\` went unnoticed (the check proved nothing)"
  elif grep -qF -- "$want" "$d/check.log"; then
    ok "$file: \`$old\` → \`$new\` is caught ($want)"
  else
    bad "$file: \`$old\` → \`$new\` failed without naming \`$want\`:"; sed 's/^/  /' "$d/check.log"
  fi
}

mutant LiascapePlayerProgram.cs '"can_prev"' '"can_go_back"' 'reads `can_go_back`, which the player never sends'
mutant PlayerStatus.cs 't.ValueKind == JsonValueKind.Number' 't.ValueKind == JsonValueKind.String' 'reads `total_mib` as string'
mutant LiascapePlayerClient.cs 'Call("outbox.ack"' 'Call("outbox.acknowledge"' 'calls `outbox.acknowledge`'
mutant LiascapePlayerMedia.cs '["kind_prefix"]' '["kind_starts"]' '`logs` takes no arg `kind_starts`'
mutant LiascapePlayerMedia.cs '["path"] = "player.paused", ["value"] = false' '["path"] = "player.pausd", ["value"] = false' 'a player has no property `pausd`'
mutant LiascapePlayerMedia.cs '["path"] = "player.paused", ["value"] = false' '["path"] = "player.paused", ["value"] = 0' '`player.paused` is boolean, set sends number'
mutant LiascapePlayerProgram.cs 'st.TryGetProperty("programs"' 'st.TryGetProperty("capabilities"' "off \`state\`'s reply"
mutant LiascapePlayerMedia.cs '"armed" or "switching"' '"armed" or "switchin"' 'compares `phase` with "switchin"'
mutant LiascapePlayerProgram.cs '("max_ms", (double)spec.MaxMs)' '("max_mss", (double)spec.MaxMs)' 'a program has no property `max_mss`'

# the player renames a field the adapter reads: the real adapter fails against that schema
python3 -I - "$SCHEMA" "$T/renamed.json" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1]))
st = doc['$defs']['ProgramStatus']['properties']
st['can_go_back'] = st.pop('can_prev')
json.dump(doc, open(sys.argv[2], 'w'))
PY
if python3 -I "$CHECK" --schema "$T/renamed.json" --src "$SRC" > "$T/renamed.log" 2>&1; then
  bad "a schema with ProgramStatus.can_prev renamed went unnoticed"
elif grep -qF 'reads `can_prev`, which the player never sends' "$T/renamed.log"; then
  ok "the player renaming ProgramStatus.can_prev fails the adapter"
else
  bad "the renamed schema failed without naming can_prev:"; sed 's/^/  /' "$T/renamed.log"
fi

[ "$fail" = 0 ] && echo "PASS player API schema" || echo "FAIL player API schema"
exit "$fail"
