#!/usr/bin/env bash
# The UI's api/client.ts against the backend's web API: the shapes the backend sends and reads, written from its C# types
# (`liascape-backend api-shapes`, src/backend/Web/ApiShapes.cs: every [ApiShape] type and the types its fields name), must
# be app/ui/src/api/backend.gen.ts as committed; the UI then compiles against them (app/ui/src/api/backend.check.ts and
# client.ts's `satisfies`), so a renamed or removed field on either side fails here and in `npm run build`. Every WS event
# name the UI handles (api/events.ts) must be one the backend broadcasts, and every payload a named type the shapes carry
# (src/backend/Web/Events.cs), sent under its own event's name. Then proves the check bites: copies of the UI's
# files with one field renamed in a reply, in a request, in the generated shapes, and an event the backend never sends,
# must each fail with the name in the finding. No backend server, no network; needs dotnet and app/ui's node_modules.
#   bash scripts/test-backend-api-shapes.sh [--no-build] [--write]   --write rewrites backend.gen.ts from the backend
#   LIASCAPE_KEEP_TMP=1 keeps the temp folder
set -u
ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)
. "$ROOT/scripts/test-tmp.sh"   # lp_tmp_done: the temp folder goes on exit; LIASCAPE_KEEP_TMP=1 keeps it
. "$ROOT/scripts/test-lock.sh"  # one heavy test run at a time on this machine
BUILD=1; WRITE=0
for a in "$@"; do case $a in --no-build) BUILD=0 ;; --write) WRITE=1 ;; *) echo "unknown argument: $a"; exit 2 ;; esac; done
DOTNET=${DOTNET:-$(command -v dotnet || true)}
[ -n "$DOTNET" ] || { echo "dotnet not found — set DOTNET=/path/to/dotnet"; exit 2; }
UI="$ROOT/app/ui"; API="$UI/src/api"; GEN="$API/backend.gen.ts"
TSC="$UI/node_modules/.bin/tsc"
[ -x "$TSC" ] || { echo "no $TSC: run npm ci in app/ui"; exit 2; }
DLL=$ROOT/src/backend/bin/Debug/net10.0/liascape-backend.dll
if [ $BUILD = 1 ]; then
  "$DOTNET" build "$ROOT/src/backend" -nologo -v q 2>&1 | grep -E " error |Build succeeded" | sort -u
  [ "${PIPESTATUS[0]}" = 0 ] || { echo "dotnet build failed"; exit 2; }
fi
[ -f "$DLL" ] || { echo "not built: $DLL (drop --no-build)"; exit 2; }
T=$(lp_tmp_make liascape-apishapes)
cleanup() { rc=$?; trap - EXIT INT TERM HUP; lp_tmp_done "$T" liascape-apishapes- "$rc"; }
trap cleanup EXIT
trap 'exit 130' INT TERM HUP
fail=0; ok() { echo "PASS $1"; }; bad() { echo "FAIL $1"; fail=1; }

# the shapes, from the backend as built: in a network namespace of its own with its own HOME (the command reads no state
# and asks nothing, but nothing of the user's or the network is in reach)
mkdir -p "$T/home"
if ! HOME="$T/home" XDG_CONFIG_HOME="$T/home/.config" XDG_DATA_HOME="$T/home/.local/share" \
    timeout -k 10 60 unshare -rnm bash "$ROOT/scripts/test-netns.sh" "$T" \
    "$DOTNET" "$DLL" api-shapes > "$T/gen.ts" 2> "$T/gen.err"; then
  bad "liascape-backend api-shapes failed:"; sed 's/^/  /' "$T/gen.err"; exit 1
fi
if [ $WRITE = 1 ]; then cp "$T/gen.ts" "$GEN"; echo "wrote $GEN"; fi
if cmp -s "$T/gen.ts" "$GEN"; then
  ok "backend.gen.ts is the backend's shapes ($(grep -c '^export interface' "$GEN") types)"
else
  bad "backend.gen.ts is not what the backend sends and reads (a C# field renamed, added or removed?) — rewrite it with --write and fix what the UI build then names:"
  diff -u "$GEN" "$T/gen.ts" | sed -n '3,40p' | sed 's/^/  /'
fi

# the UI against them: the whole app's type check (what `npm run build` runs first)
if (cd "$UI" && "$TSC" -p tsconfig.app.json --noEmit > "$T/tsc.log" 2>&1); then
  ok "the UI compiles against the backend's shapes"
else
  bad "the UI against the backend's shapes:"; grep -E "error TS" "$T/tsc.log" | head -20 | sed 's/^/  /'
fi

# every WS event the UI handles is one the backend broadcasts
events_check() {  # EVENTS_TS → findings on stdout
  local sent; sent=$(grep -rhoE 'Broadcast\("[a-z-]+"' "$ROOT/src/backend" --include='*.cs' | sed -E 's/.*"(.*)"/\1/' | sort -u)
  grep -oE 'type: "[a-z-]+"' "$1" | sed -E 's/.*"(.*)"/\1/' | sort -u | while read -r e; do
    grep -qxF "$e" <<< "$sent" || echo "the UI handles WS \`$e\`, which the backend never broadcasts"
  done
}
if [ -z "$(events_check "$API/events.ts")" ]; then ok "every WS event api/events.ts handles is one the backend broadcasts"
else bad "WS events:"; events_check "$API/events.ts" | sed 's/^/  /'; fi

# every payload is a named type, never an anonymous object, and an Events record goes out under its own name (a form of
# `download-progress` is Events.DownloadProgress…)
payload_check() {  # SOURCE_DIR → findings on stdout
  python3 -I - "$1" <<'PY'
import pathlib, re, sys
# strings and comments, so a bracket in one doesn't count and a commented-out call isn't read
SKIP = re.compile(r'"(?:\\.|[^"\\\n])*"|\'(?:\\.|[^\'\\\n])*\'|//[^\n]*|/\*.*?\*/', re.S)
blank = lambda m: re.sub(r'[^\n]', ' ', m.group())
root = pathlib.Path(sys.argv[1])
for p in sorted(root.rglob("*.cs")):
    if {"bin", "obj"} & set(p.relative_to(root).parts): continue
    src = p.read_text(encoding="utf-8"); code = SKIP.sub(blank, src)
    for m in re.finditer(r'\bBroadcast\(\s*"([a-z-]+)"\s*,', src):
        if not code.startswith("Broadcast", m.start()): continue
        i, depth = m.end(), 1
        while i < len(code) and depth:   # the payload: up to the call's own closing bracket
            depth += (code[i] in "([{") - (code[i] in ")]}"); i += 1
        payload, at, name = code[m.end():i - 1], f"{p}:{code.count(chr(10), 0, m.start()) + 1}", m[1]
        # made before and sent by its variable: what that name was last given
        if re.fullmatch(r'\s*\w+\s*', payload):
            payload = (re.findall(r'\b' + payload.strip() + r'\s*=(?![=>])([^;]*)', code[:m.start()]) or [""])[-1]
        if re.search(r'\bnew\s*\{\s*[A-Za-z]', payload): print(f'{at}: Broadcast("{name}" with an anonymous payload')
        want = "".join(w.capitalize() for w in name.split("-"))
        for record in sorted(set(re.findall(r'\bnew\s+(?:\w+\.)*Events\.(\w+)', payload))):
            if not record.startswith(want): print(f"{at}: WS `{name}` sent with Events.{record}, not Events.{want}")
PY
}
if out=$(payload_check "$ROOT/src/backend" 2>&1) && [ -z "$out" ]; then ok "every WS payload is a named type, sent under its own event's name"
else bad "WS payloads:"; sed 's/^/  /' <<< "$out"; fi

# the check bites: the API files alone, compiled as the app compiles them, with one thing renamed
mkdir -p "$T/base"
cp "$API/client.ts" "$API/backend.check.ts" "$GEN" "$T/base/"
# events.ts with React's one import declared here: the copies have no node_modules beside them
sed 's/^import { useEffect } from "react";$/declare function useEffect(run: () => unknown, deps: unknown[]): void;/' "$API/events.ts" > "$T/base/events.ts"
python3 -I - "$UI/tsconfig.app.json" "$T/tsconfig.json" <<'PY'
import json, re, sys
src = re.sub(r'/\*.*?\*/', '', open(sys.argv[1]).read(), flags=re.S)
o = json.loads(src)["compilerOptions"]
for k in ("tsBuildInfoFile", "types", "jsx"): o.pop(k, None)
o["types"] = []
json.dump({"compilerOptions": o, "include": ["m/*.ts"]}, open(sys.argv[2], "w"))
PY
compile() { (cd "$T" && "$TSC" -p tsconfig.json --noEmit 2>&1); }
rm -rf "$T/m"; cp -r "$T/base" "$T/m"
if out=$(compile); then ok "the API files compile alone (the mutants' baseline)"; else bad "the API files alone:"; echo "$out" | head | sed 's/^/  /'; fi

# mutant FILE OLD NEW WANT: OLD → NEW once in FILE must fail the compile with a finding containing WANT
mutant() {
  local file=$1 old=$2 new=$3 want=$4 out
  rm -rf "$T/m"; cp -r "$T/base" "$T/m"
  python3 -I - "$T/m/$file" "$old" "$new" <<'PY' || { bad "mutant setup: \`$old\` not found once in $file"; return; }
import sys
p, old, new = sys.argv[1:4]
s = open(p).read()
if s.count(old) != 1: sys.exit(1)
open(p, "w").write(s.replace(old, new))
PY
  old=${old//$'\n'/} new=${new//$'\n'/}   # an anchor over several lines still reports on one
  if out=$(compile); then bad "$file with \`$old\` → \`$new\` still compiles"
  elif grep -qF -- "$want" <<< "$out"; then ok "$file with \`$old\` → \`$new\` fails, naming $want"
  else bad "$file with \`$old\` → \`$new\` fails without naming $want:"; echo "$out" | head -5 | sed 's/^/  /'; fi
}
# anchored in LibraryItem: another answer's shape names a videoPath too
mutant backend.gen.ts $'export interface LibraryItem {\n  title?: string;\n  videoPath?: string;' \
  $'export interface LibraryItem {\n  title?: string;\n  videoFile?: string;' '"videoPath"'
mutant client.ts "title: string; videoPath: string;" "title: string; videoFile: string;" '"videoFile"'
mutant backend.gen.ts "  vramHold?: string | null;" "  vramHeld?: string | null;" '"vramHold"'
mutant client.ts "jpost(\"/library/volume\", { path, intValue, place } satisfies" "jpost(\"/library/volume\", { path, value: intValue, place } satisfies" "'value'"
mutant client.ts "speedOverride: number | null;" "speedOverride: string | null;" '"speedOverride"'
mutant client.ts "inSteamTodo: boolean;" "inTodo: boolean;" '"inTodo"'
mutant backend.gen.ts "  autoNext?: boolean;" "  autoGo?: boolean;" '"autoNext"'
mutant client.ts "notApplied?: string" "notPlayed?: string" '"notPlayed"'
mutant events.ts "usedMib: number;" "usedMiB: number;" 'scene-vram-stopped.usedMiB'
mutant backend.gen.ts $'export interface EventsPauseChanged {\n  paused?: boolean;' \
  $'export interface EventsPauseChanged {\n  isPaused?: boolean;' 'pause-changed.paused'
mutant backend.gen.ts $'export interface ClipStoreQualitiesAnswer {\n  qualities?:' $'export interface ClipStoreQualitiesAnswer {\n  levels?:' '"qualities"'
mutant backend.gen.ts "  screens?: Record<string, string>;" "  shows?: Record<string, string>;" '"screens"'
mkdir -p "$T/cs"
echo 'EventBus.Broadcast("pause-changed", new { paused = true });' > "$T/cs/a.cs"
echo 'EventBus.Broadcast("pause-changed", new Events.MuteChanged(true));' > "$T/cs/b.cs"
printf '%s\n' 'EventBus.Broadcast("pause-changed",' '    new { paused = true });' > "$T/cs/c.cs"
echo 'EventBus.Broadcast("pause-changed", on ? new Events.PauseChanged(true) : new { paused = false });' > "$T/cs/d.cs"
printf '%s\n' 'var p = new { paused = true };' 'EventBus.Broadcast("pause-changed", p);' > "$T/cs/e.cs"
mkdir -p "$T/cs-ok"
printf '%s\n' 'EventBus.Broadcast("tray-changed", new { });' '// EventBus.Broadcast("pause-changed", new { paused = true });' \
  'EventBus.Broadcast("pause-changed", new Events.PauseChanged(f(")", x))); var other = new { paused = true };' > "$T/cs-ok/a.cs"
out=$(payload_check "$T/cs")
for c in "a.cs:1: .*anonymous|an anonymous payload" "b.cs:1: .*Events.MuteChanged|another event's record" "c.cs:1: .*anonymous|an anonymous payload on the next line" \
  "d.cs:1: .*anonymous|one in a conditional" "e.cs:2: .*anonymous|one sent by its variable"; do
  if grep -q "${c%%|*}" <<< "$out"; then ok "the payload check names ${c#*|}"; else bad "the payload check misses ${c#*|}: $out"; fi
done
if out=$(payload_check "$T/cs-ok" 2>&1) && [ -z "$out" ]; then ok "an empty payload, a commented-out call and an object beside the call pass it"; else bad "the payload check names what is fine: $out"; fi
cp "$API/events.ts" "$T/events.ts"
sed -i 's/type: "pause-changed"/type: "pause-toggled"/' "$T/events.ts"
if events_check "$T/events.ts" | grep -qF '`pause-toggled`'; then ok "events.ts with an event the backend never sends fails, naming it"
else bad "events.ts with \`pause-toggled\` passes the event check"; fi

[ $fail = 0 ] && echo "RESULT pass" || echo "RESULT fail"
exit $fail
