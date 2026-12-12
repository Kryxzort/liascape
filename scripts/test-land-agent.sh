#!/usr/bin/env bash
# scripts/land-agent.sh in a throwaway repo with fake agent worktrees; the builds, the UI matrix and CodeRabbit are stubs
# (its LAND_AGENT_* commands), nothing is pushed (LAND_NO_PUSH). Cases: a dry run moves nothing and runs nothing; a
# report naming a leftover docs/TODO.md doesn't carry refuses (a queued one, "nothing left" and --ack don't); a real
# landing over a TODO edit on both sides (the merge driver) with a matrix cell that fails in the full run but passes
# alone; a cell that fails alone stops it, so do one that doesn't run alone, one the change edits, a run that died and too
# many failed cells (what a cell's edit is: scripts/edited-cells.py; the flakes: scripts/flake-log.sh); a changed probe runs that probe (--probe), its failed cells alone in it;
# --skip-matrix skips only a FULL verdict's run (an edited probe and the changed cells still run); CodeRabbit findings
# stop it until --reviewed, which reuses the matrix stamp;
# no completed review (the rate limit, a missing or crashed CLI) refuses with exit 6 and --skip-review <why> lands; a code conflict stops with the file named and nothing moved; a docs-only change
# skips the builds and the matrix; a locked worktree lands but stays; --pr-review <N> (a stub gh, no network) takes a
# complete CodeRabbit review of a GitHub PR for the local one (findings stop it until --reviewed), and refuses a stale PR
# (an equal diff after a rebase stands) and one pushed to while it is read, a review in progress, skipped, rate-limited, half posted, of another commit or of
# the last push only, a missing summary, gh failing, and --skip-review beside it.
#   bash scripts/test-land-agent.sh        LIASCAPE_KEEP_TMP=1 keeps the temp folder (the last line says where)
set -u
# no stdin: the matrix stub reads it as a child of the real script might, and the caller's may never end
exec </dev/null
ROOT=$(cd "$(dirname "$0")/.." && pwd -P)
# no test lock: a few seconds of git in a small temp repo, nothing heavy (like scripts/test-merge-docs.sh)
. "$ROOT/scripts/test-tmp.sh"
T=$(mktemp -d /tmp/liascape-landagent-XXXXXX)
cleanup() { rc=$?; trap - EXIT INT TERM HUP; lp_tmp_done "$T" /tmp/liascape-landagent- "$rc"; }
trap cleanup EXIT INT TERM HUP
fail=0; ok() { echo "PASS $1"; }; bad() { echo "FAIL $1"; fail=1; }
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t.invalid GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t.invalid
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1

# ---- stubs: every step appends its name to $T/steps ----
mkdir -p "$T/bin"
cat > "$T/bin/coderabbit" <<'S'
#!/usr/bin/env bash
echo "coderabbit $*" >> "$STUB_LOG"
[ "${CR_MODE:-}" = limit ] && { echo '{"type":"error","errorType":"rate_limit","message":"Rate limit exceeded","recoverable":true,"metadata":{"waitTime":"6 minutes"}}'; echo 'Error: An unexpected error occurred.'; exit 1; }
[ "${CR_MODE:-}" = crash ] && { echo '{"type":"review_context","reviewType":"all"}'; echo "Error: not signed in"; exit 1; }
echo '{"type":"review_context","reviewType":"all"}'
[ "${CR_FINDINGS:-0}" = 0 ] || echo '{"type":"finding","severity":"major","file":"src/x.cs","comment":"a stub finding"}'
echo "{\"type\":\"complete\",\"status\":\"review_completed\",\"findings\":${CR_FINDINGS:-0}}"
S
cat > "$T/bin/matrix" <<'S'
#!/usr/bin/env bash
# a full run fails $MX_CELL (one a line); alone (--only) each passes unless MX_ALONE=fail (norun: the --only matched nothing;
# error: no result; MX_ALONE_FAIL: only this one fails)
echo "matrix $*${LIASCAPE_MATRIX_SCREEN:+ [screen $LIASCAPE_MATRIX_SCREEN]}" >> "$STUB_LOG"
# the real matrix script rejects an empty argument ("unknown arg ")
for a in "$@"; do [ -n "$a" ] || { echo "    unknown arg $a"; exit 2; }; done
cat >/dev/null   # a child reading the caller's stdin must not eat its list of cells
only=""; n=0; n1=""; for a in "$@"; do [ -z "$n1" ] || only=$a; n1=""; [ "$a" = --only ] && n1=1; done
only=$(printf '%s' "$only" | sed -E 's/^\^\(?//; s/\)?\$$//; s/\\//g')   # the cells of an anchored --only: ^(a|b)$
last=${only##*|}   # the cell being rerun (the cells the change edits come first)
# a probe (--probe): PASS / FAIL lines, its <NAME> pass=… fail=… line and exit code, no MATRIX line (as the real probes
# print); a whole run fails $PX_CELL (PX_MODE=died: it ends without its summary; setup: its set-up threw), alone it passes
# unless PX_ALONE=fail / norun
case " $* " in
  *" --probe "*" --only "*) case "${PX_ALONE:-pass}" in
      fail) echo "FAIL  $last"; echo "STUB pass=0 fail=1"; exit 1 ;;
      norun) echo "PASS  another:cell"; echo "STUB pass=1 fail=0"; exit 0 ;; esac
    # each selected cell runs, in the order given; PX_LEAVES=<cell>: that cell, run before, leaves state that fails the rerun one
    k=0; f=0; ran=""; IFS='|' read -ra sel <<<"$only"
    for c in "${sel[@]}"; do
      if [ "$c" = "$last" ] && [ -n "${PX_LEAVES:-}" ] && [[ "|$ran|" = *"|$PX_LEAVES|"* ]]; then echo "FAIL  $c"; f=$((f + 1)); else echo "PASS  $c"; k=$((k + 1)); fi
      ran+="|$c"
    done
    echo "STUB pass=$k fail=$f"; [ $f = 0 ]; exit ;;
  *" --probe "*) [ -z "${PX_WHOLE:-}" ] || { echo "PROBE_PREVIEW $PX_WHOLE"; exit 0; }
    echo "PASS  lib:click"; [ -n "${PX_CELL:-}" ] || { echo "STUB pass=1 fail=0"; exit 0; }
    while IFS= read -r c; do echo "FAIL  $c"; echo "        - a stub violation"; n=$((n + 1)); done <<<"$PX_CELL"
    case "${PX_MODE:-}" in died) exit 139 ;; setup) echo "ERROR setup: a stub throw"; n=$((n + 1)) ;; killed) exit 1 ;; esac
    echo "STUB pass=1 fail=$n"; exit 1 ;;
  *" --only "*) case "${MX_ALONE:-pass}" in
      fail) echo "FAIL  $last"; echo "MATRIX pass=0 fail=1 error=0 skip=0 setup=0 known=0"; exit 1 ;;
      error) echo "ERROR $last"; echo "MATRIX pass=0 fail=0 error=1 skip=0 setup=0 known=0"; exit 1 ;;
      norun) echo "MATRIX pass=0 fail=0 error=0 skip=0 setup=0 known=0"; exit 0 ;; esac
    [ "${MX_ALONE_FAIL:-}" = "$last" ] && { echo "FAIL  $last"; echo "MATRIX pass=0 fail=1 error=0 skip=0 setup=0 known=0"; exit 1; }
    echo "PASS  $last"; echo "MATRIX pass=1 fail=0 error=0 skip=0 setup=0 known=0"; exit 0 ;;
esac
[ "${MX_MODE:-}" = abort ] && { echo "ABORT: the backend did not start"; exit 1; }
if [ -n "${MX_CELL:-}" ]; then
  echo "== failures (all shards)"
  while IFS= read -r c; do echo "FAIL $c"; echo "        - a stub violation"; n=$((n + 1)); done <<<"$MX_CELL"
  # died: one shard ended without its summary, so its later cells never ran (test-ui-matrix.sh counts it as an error)
  echo "MATRIX pass=9 fail=$n error=$([ "${MX_MODE:-}" = died ] && echo 1 || echo 0) skip=0 setup=0 known=0"; exit 1; fi
echo "MATRIX pass=10 fail=0 error=0 skip=0 setup=0 known=0"
S
chmod +x "$T/bin/coderabbit" "$T/bin/matrix"
unset LIASCAPE_MATRIX_SCREEN
export STUB_LOG=$T/steps PATH="$T/bin:$PATH" LAND_NO_PUSH=1 LAND_AGENT_STATE=$T/state
export LAND_AGENT_UI_CMD='echo ui >> "$STUB_LOG"' LAND_AGENT_BACKEND_CMD='echo backend >> "$STUB_LOG"' \
  LAND_AGENT_RULES_CMD='echo rules >> "$STUB_LOG"' LAND_AGENT_MATRIX_CMD=matrix LAND_AGENT_CODERABBIT=coderabbit

# ---- the throwaway repo: the real landing scripts, a stub check-rules, a TODO, a central UI file and a backend file ----
R=$T/repo; mkdir -p "$R/scripts" "$R/docs" "$R/app/ui/src/components" "$R/app/shell" "$R/src"
cd "$R" || exit 1
git init -q -b lp-player
git config merge.liascape-docs.driver "python3 $ROOT/scripts/merge-docs.py %O %A %B"
cp "$ROOT/scripts/land.sh" "$ROOT/scripts/land-agent.sh" "$ROOT/scripts/matrix-cells-for.sh" scripts/
cp "$ROOT/scripts/edited-cells.py" "$ROOT/scripts/flake-log.sh" "$ROOT/scripts/land-agent-pr-review.py" scripts/
printf '#!/usr/bin/env bash\necho "RESULT problems=0"\n' > scripts/check-rules.sh
printf 'docs/TODO.md merge=liascape-docs\n' > .gitattributes
printf '.claude/worktrees/\nbuild-out/\n' > .gitignore
cat > docs/TODO.md <<'X'
# TODO

## Queued (in order)
1. [ ] Make the volume slider's thumb glow on hover.

2. [ ] The thing agent A builds.

3. [ ] Item three.
X
echo 'export const store = 1;' > app/ui/src/store.ts
echo 'export const Card = 1;' > app/ui/src/components/CardPreview.tsx
echo 'class X { int a = 1; }' > src/x.cs
printf '// the sidebar probe (LIASCAPE_MATRIX_SCREEN=1920x1080 for one picture)\n// look:strip: run with LIASCAPE_MATRIX_SCREEN=2560x1440\n' > app/shell/probe-sidebar.js; echo '// the hidden probe' > app/shell/probe-hidden.js
cat > app/shell/probe-cells.js <<'X'
const cell = async (name, fn) => {
  console.log(name, await fn());
};
const STUB = `
  window.answer = 1;
`;
const PANEL = "panel";
const openPanel = async () => {
  await click(PANEL);
};
app.whenReady().then(async () => {
  await load(STUB);
  await cell("a:open", async () => {
    await openPanel();
  });
  for (const m of ["on", "off"]) {
    await cell(`a:motion:${m}`, async () => {
      check(m);
    });
  }
  await cell("b:other", async () => {
    check(1);
  });
  await cell("c:local", async () => {
    const run = () => {
      check(5);
    };
    run();
  });
});
X
cat > app/shell/probe-matrix.js <<'X'
C["cardApply"] = { async run(c) {
  go(1);
} };
C["next"] = { async run(c) {
  go(2);
} };
X
git add .gitattributes .gitignore docs scripts app src; git commit -qm base

steps() { cat "$T/steps" 2>/dev/null | tr '\n' ' '; }
mkagent() {  # <name>: a worktree on its own branch from lp-player
  git worktree add -q -b "worktree-$1" "$R/.claude/worktrees/$1" lp-player
}
commit_in() { git -C "$1" add -- "${@:3}" && git -C "$1" commit -qm "$2"; }
land() { : > "$T/steps"; out=$(bash "$R/scripts/land-agent.sh" "$@" 2>&1); code=$?; }
tip() { git -C "$R" rev-parse lp-player; }

# The agent's work: the item it built deleted, a central UI file changed (the matrix verdict FULL), a follow-up queued.
A=$R/.claude/worktrees/agent-a; mkagent agent-a
python3 - "$A/docs/TODO.md" <<'P'
import sys; p = sys.argv[1]; s = open(p).read()
s = s.replace("2. [ ] The thing agent A builds.\n\n", "")
s = s.replace("3. [ ] Item three.\n", "3. [ ] Item three.\n\n4. [ ] Keyboard nudges for the volume slider's scrubber (arrow keys step 5 %).\n")
open(p, "w").write(s)
P
echo 'export const store = 2;' > "$A/app/ui/src/store.ts"
commit_in "$A" "Build agent A's thing" docs/TODO.md app/ui/src/store.ts
mkdir -p "$A/build-out"; echo junk > "$A/build-out/obj"   # ignored build output: removed with the worktree
# Meanwhile lp-player queues an item next to the one A deleted (the docs merge driver's case).
python3 - "$R/docs/TODO.md" <<'P'
import sys; p = sys.argv[1]; s = open(p).read()
s = s.replace("2. [ ] The thing agent A builds.\n", "2. [ ] The thing agent A builds.\n\n5. [ ] Something lp-player queued meanwhile.\n")
open(p, "w").write(s)
P
commit_in "$R" "Queue meanwhile" docs/TODO.md
base=$(tip); ahead=$(git -C "$A" rev-parse HEAD)

# ---- 1. dry run ----
land "$A" --dry-run
[ $code = 0 ] && ok "dry run exits 0" || bad "dry run exit $code: $out"
grep -q 'would rebase' <<<"$out" && grep -q 'would run the full UI matrix' <<<"$out" && grep -q 'would run: coderabbit review --agent --base lp-player' <<<"$out" \
  && grep -q 'would run: bash scripts/land.sh' <<<"$out" && grep -q 'would remove the worktree' <<<"$out" && ok "dry run prints every step" || bad "dry run steps: $out"
[ "$(tip)" = "$base" ] && [ "$(git -C "$A" rev-parse HEAD)" = "$ahead" ] && [ -d "$A" ] && [ -z "$(steps)" ] && [ ! -e "$T/state" ] \
  && ok "dry run moved nothing and ran nothing" || bad "dry run changed something (steps: $(steps))"

# ---- 2. the report's leftovers ----
cat > "$T/report-bad.md" <<'X'
Built agent A's thing (app/ui/src/store.ts:1).
Left: the scrubber's touch drag on the playlist bar's crossfade handle.
X
land "$A" --report "$T/report-bad.md"
[ $code = 5 ] && grep -q "crossfade handle" <<<"$out" && ok "an unqueued leftover refuses (exit 5, the line named)" || bad "unqueued leftover: exit $code: $out"
[ "$(tip)" = "$base" ] && [ -d "$A" ] && ! grep -q '^ui$' "$T/steps" && ok "the refusal comes before the builds, nothing landed" || bad "refusal landed or built: $(steps)"
cat > "$T/report-list.md" <<'X'
## Follow-ups
- the crossfade handle's touch drag on the playlist bar
X
land "$A" --report "$T/report-list.md" --dry-run
grep -q "crossfade handle's touch drag" <<<"$out" && ok "a list under a Follow-ups heading is checked" || bad "list under heading missed: $out"
cat > "$T/report-ok.md" <<'X'
Built agent A's thing. Nothing left over.
Follow-up queued: keyboard nudges for the volume slider's scrubber.
X
land "$A" --report "$T/report-ok.md" --dry-run
[ $code = 0 ] && grep -q "leftovers are all in docs/TODO.md" <<<"$out" && ok "a queued follow-up and 'nothing left' pass" || bad "queued follow-up flagged: exit $code: $out"
land "$A" --report "$T/report-bad.md" --ack "the owner dropped the crossfade drag" --dry-run
[ $code = 0 ] && grep -q "landing anyway (--ack): the owner dropped the crossfade drag" <<<"$out" && ok "--ack overrides with its reason" || bad "--ack: exit $code: $out"

# ---- 3. a cell that fails alone stops the landing ----
MX_CELL="idle × cardApply" MX_ALONE=fail land "$A" --skip-review "case 3"
[ $code = 1 ] && grep -q "fail alone too" <<<"$out" && grep -q "idle × cardApply" <<<"$out" && ok "a cell failing alone stops it, named" || bad "fail alone: exit $code: $out"
[ "$(tip)" = "$base" ] && [ -d "$A" ] && ok "nothing landed on a real matrix failure" || bad "landed despite a real failure"
grep -q -- "--only ^idle × cardApply\\$" "$T/steps" && ok "the failed cell ran alone (--only, anchored)" || bad "rerun args: $(grep -- --only "$T/steps")"

# ---- 4. CodeRabbit findings stop it; --reviewed lands; a flake is named ----
rm -f "$T"/state/matrix-*.ok
MX_CELL="playing × itemVol" CR_FINDINGS=2 land "$A"
[ $code = 4 ] && grep -q "2 finding(s)" <<<"$out" && ok "CodeRabbit findings stop it (exit 4)" || bad "findings: exit $code: $out"
grep -q "passed alone" <<<"$out" && grep -q "playing × itemVol" <<<"$out" && ok "a cell passing alone is named a flake and the run goes on" || bad "flake: $out"
grep -q '"findings":2' "$T"/state/agent-a-coderabbit-*.jsonl 2>/dev/null && ok "the review is saved for the lander" || bad "no saved review"
[ "$(tip)" = "$base" ] && ok "nothing landed with findings to judge" || bad "landed with findings"
grep -q '^ui$' "$T/steps" && grep -q '^backend$' "$T/steps" && grep -q '^rules$' "$T/steps" && ok "the builds, lint and check-rules ran" || bad "steps: $(steps)"
land "$A" --reviewed
[ $code = 0 ] && ok "--reviewed lands" || bad "--reviewed: exit $code: $out"
! grep -q '^coderabbit' "$T/steps" && ! grep -q '^matrix' "$T/steps" && ok "no second review, the matrix stamp of this head reused" || bad "reran: $(steps)"
new=$(git -C "$R" log -1 --format=%s lp-player)
[ "$new" = "Build agent A's thing" ] && git -C "$R" merge-base --is-ancestor "$base" lp-player && ok "lp-player fast-forwarded to A's rebased commit" || bad "lp-player tip: $new"
todo=$(git -C "$R" show lp-player:docs/TODO.md)
! grep -q "The thing agent A builds" <<<"$todo" && grep -q "Something lp-player queued meanwhile" <<<"$todo" && grep -q "Keyboard nudges" <<<"$todo" \
  && ok "the TODO edits on both sides merged" || bad "TODO after landing: $todo"
[ ! -e "$A" ] && ! git -C "$R" rev-parse -q --verify refs/heads/worktree-agent-a >/dev/null && ok "the worktree (with its ignored build output) and its branch are gone" || bad "worktree or branch left"

# ---- 5. no completed review refuses (exit 6); a matrix verdict naming cells runs --changed ----
B=$R/.claude/worktrees/agent-b; mkagent agent-b
echo 'export const Card = 2;' > "$B/app/ui/src/components/CardPreview.tsx"; commit_in "$B" "Change the card preview" app/ui/src/components/CardPreview.tsx
bbase=$(tip)
CR_MODE=limit land "$B"
[ $code = 6 ] && grep -q "rate limit" <<<"$out" && grep -q -- "--skip-review" <<<"$out" && [ "$(tip)" = "$bbase" ] \
  && ok "a rate-limited review refuses (exit 6) with the way out named, and lp-player doesn't move" || bad "rate limit: exit $code, tip $(tip): $out"
grep -q -- "^matrix --changed $bbase" "$T/steps" && ok "a cell verdict runs the --changed cells from the base" || bad "changed run: $(grep '^matrix' "$T/steps")"
LAND_AGENT_CODERABBIT=no-such-coderabbit land "$B"
[ $code = 6 ] && [ "$(tip)" = "$bbase" ] && ok "a missing CodeRabbit CLI refuses too (exit 6)" || bad "no CLI: exit $code, tip $(tip): $out"
land "$B" --skip-review "case 5: the limit is spent"
[ $code = 0 ] && grep -q "the limit is spent" <<<"$out" && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Change the card preview" ] \
  && ok "--skip-review <why> lands it and prints the reason" || bad "B not landed: exit $code: $out"

# ---- 5b. a matrix that fails naming no cell stops with its log; a review that never completes refuses, nothing lands
G=$R/.claude/worktrees/agent-g; mkagent agent-g
echo 'export const store = 3;' > "$G/app/ui/src/store.ts"; commit_in "$G" "Change the store again" app/ui/src/store.ts
gbase=$(tip)
MX_MODE=abort land "$G" --skip-review "case 5b"
[ $code = 1 ] && grep -q "failed without naming a cell" <<<"$out" && [ "$(tip)" = "$gbase" ] && ok "a matrix failing without a cell stops it, its log named" || bad "matrix abort: exit $code: $out"
CR_MODE=crash land "$G"
[ $code = 6 ] && grep -q "CodeRabbit didn't finish" <<<"$out" && [ "$(tip)" = "$gbase" ] \
  && ok "a review that ends without its complete record refuses (exit 6), nothing lands" || bad "review crash: exit $code: $out"
land "$G" --reviewed
[ $code != 0 ] && [ "$(tip)" = "$gbase" ] && ok "--reviewed doesn't accept the partial output of a crashed review" || bad "--reviewed after a crash: exit $code, tip $(tip): $out"
land "$G" --skip-review "case 5b: crashed CLI"
[ $code = 0 ] && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Change the store again" ] && ok "--skip-review lands after a crashed review" || bad "G not landed: exit $code: $out"

# ---- 5c. a change to a probe alone runs that probe (--probe), not "nothing"; a deleted probe runs nothing; its failed
# cells run again alone through the same probe ----
P=$R/.claude/worktrees/agent-p; mkagent agent-p
echo '// lib:reflow fixed' >> "$P/app/shell/probe-sidebar.js"; git -C "$P" rm -q app/shell/probe-hidden.js
commit_in "$P" "Fix The Sidebar Probe's Reflow Cell" app/shell/probe-sidebar.js
pbase=$(tip)
land "$P" --skip-review "case 5c" --dry-run
grep -q 'would run the probe-sidebar.js UI matrix: LIASCAPE_MATRIX_SCREEN=2560x1440 matrix --probe probe-sidebar.js' <<<"$out" && ok "a dry run names the changed probe's run" || bad "probe dry run: $out"
PX_CELL="lib:reflow" PX_ALONE=fail land "$P" --skip-review "case 5c"
[ $code = 1 ] && grep -q "fail alone too" <<<"$out" && grep -q "lib:reflow" <<<"$out" && [ "$(tip)" = "$pbase" ] \
  && ok "a probe cell failing alone stops it, named" || bad "probe fail alone: exit $code: $out"
grep -q -- '^matrix --probe probe-sidebar.js \[screen 2560x1440\]$' "$T/steps" && ok "a changed probe runs with --probe <file>, on the largest screen its file asks for" \
  || bad "probe run: $(grep '^matrix' "$T/steps")"
grep -q -- '--probe probe-sidebar.js .*--only ^lib:reflow\$ \[screen 2560x1440\]' "$T/steps" && ok "its failed cell ran alone in the same probe (--probe, --only anchored)" \
  || bad "probe rerun args: $(grep -- --only "$T/steps")"
! grep -q -- 'probe-hidden' "$T/steps" && ok "a deleted probe isn't run" || bad "the deleted probe ran: $(grep probe-hidden "$T/steps")"
PX_CELL="lib:reflow" land "$P" --skip-review "case 5c"
[ $code = 0 ] && grep -q "passed alone" <<<"$out" && ! grep -q "covers nothing" <<<"$out" \
  && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Fix The Sidebar Probe's Reflow Cell" ] \
  && ok "a probe cell passing alone is a flake: the probe-only change lands" || bad "probe flake: exit $code: $out"

# a probe the branch adds runs too (the selection lists no names), and one naming no screen runs on the default one
N=$R/.claude/worktrees/agent-n; mkagent agent-n
echo '// a new probe' > "$N/app/shell/probe-new.js"; commit_in "$N" "Add A Probe" app/shell/probe-new.js
land "$N" --skip-review "case 5c"
[ $code = 0 ] && grep -qx -- 'matrix --probe probe-new.js' "$T/steps" && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Add A Probe" ] \
  && ok "a new probe that names no screen runs on the default one and lands" || bad "new probe: exit $code: $out / $(grep '^matrix' "$T/steps")"
# a probe judged as a whole (probe-plmenu.js: PROBE_<NAME> PASS, no cells) lands on that line, stops on FAIL
Q=$R/.claude/worktrees/agent-q; mkagent agent-q
echo '// a whole probe' > "$Q/app/shell/probe-plmenu.js"; commit_in "$Q" "Add A Whole Probe" app/shell/probe-plmenu.js
qbase=$(tip)
PX_WHOLE=FAIL land "$Q" --skip-review "case 5c"
[ $code = 1 ] && [ "$(tip)" = "$qbase" ] && ok "a whole probe's FAIL line stops it" || bad "whole probe FAIL: exit $code: $out"
PX_WHOLE=PASS land "$Q" --skip-review "case 5c"
[ $code = 0 ] && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Add A Whole Probe" ] && ok "a whole probe's PASS line lands it" || bad "whole probe PASS: exit $code: $out"
# a diagnostic prints no PASS / FAIL to judge: never run as a probe
[ -z "$(cd "$R" && echo '// x' > app/shell/probe-lag.js && bash scripts/matrix-cells-for.sh --probes 2>/dev/null)" ] \
  && ok "a diagnostic probe (no PASS / FAIL) isn't selected" || bad "a diagnostic probe was selected"
rm "$R/app/shell/probe-lag.js"
# a file another probe guards (the app logo's: probe-logo.js) names that probe for --probes, though the change edits no
# probe file (its own repo: no commit here moves the landing cases' lp-player)
M=$T/mcf; mkdir -p "$M/scripts" "$M/app/shell" "$M/app/ui/src"
cp "$ROOT/scripts/matrix-cells-for.sh" "$M/scripts/"; echo '// logo' > "$M/app/shell/probe-logo.js"; echo 'export {};' > "$M/app/ui/src/themeLight.ts"
git -C "$M" init -q; git -C "$M" add scripts app; git -C "$M" -c user.name=t -c user.email=t@t.invalid commit -qm base
echo '// x' >> "$M/app/ui/src/themeLight.ts"
o=$(cd "$M" && bash scripts/matrix-cells-for.sh --probes 2>/dev/null)
[ "$o" = probe-logo.js ] && ok "a file its own probe guards (themeLight.ts) selects that probe" || bad "themeLight.ts selected: '$o' (want probe-logo.js)"

# ---- 5d. --skip-matrix skips only the full run: an edited probe and a verdict's changed cells still run ----
S=$R/.claude/worktrees/agent-s; mkagent agent-s
echo '// lib:strip tightened' >> "$S/app/shell/probe-sidebar.js"; echo 'export const Card = 3;' > "$S/app/ui/src/components/CardPreview.tsx"
commit_in "$S" "Tighten The Card Preview" app/shell/probe-sidebar.js app/ui/src/components/CardPreview.tsx
sbase=$(tip)
land "$S" --skip-review "case 5d" --skip-matrix "nightly run"
grep -q -- '^matrix --probe probe-sidebar.js \[screen 2560x1440\]$' "$T/steps" && ok "--skip-matrix still runs an edited probe" \
  || bad "--skip-matrix probe: $(grep '^matrix' "$T/steps")"
grep -qx -- "matrix --changed $sbase" "$T/steps" && ok "--skip-matrix still runs a verdict's changed cells" \
  || bad "--skip-matrix changed cells: $(grep '^matrix' "$T/steps")"
[ $code = 0 ] && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Tighten The Card Preview" ] && ok "the changed-cells change lands under --skip-matrix" \
  || bad "--skip-matrix changed: exit $code: $out"
U=$R/.claude/worktrees/agent-u; mkagent agent-u
echo 'export const store = 4;' > "$U/app/ui/src/store.ts"; echo '// another cell' >> "$U/app/shell/probe-new.js"
commit_in "$U" "Change The Store Once More" app/ui/src/store.ts app/shell/probe-new.js
land "$U" --skip-review "case 5d" --skip-matrix "nightly run"
[ "$(grep '^matrix' "$T/steps")" = "matrix --probe probe-new.js" ] && grep -q "no full UI matrix (--skip-matrix): nightly run" <<<"$out" \
  && ok "--skip-matrix skips a FULL verdict's run, said with its reason, the edited probe still run" \
  || bad "--skip-matrix full: $(grep '^matrix' "$T/steps") / $out"
[ $code = 0 ] && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Change The Store Once More" ] && ok "the full-verdict change lands under --skip-matrix" \
  || bad "--skip-matrix full landing: exit $code: $out"

# ---- 5e. a failed cell run again alone: which landings a rerun may stand for ----
E=$R/.claude/worktrees/agent-flakes; mkagent agent-flakes
echo 'export const store = 5;' > "$E/app/ui/src/store.ts"; commit_in "$E" "Change The Store For Flakes" app/ui/src/store.ts
ebase=$(tip); two=$'idle × cardApply\nsingle × next'
# a case that has to stop: no stamp of an earlier one, and a review finding behind the matrix, so one that passes exits 4
stop() { rm -f "$T"/state/matrix-*.ok; CR_FINDINGS=1 land "$@"; }
stays() { [ $code = 1 ] && [ "$(tip)" = "$ebase" ]; }
MX_CELL=$two MX_ALONE_FAIL="single × next" stop "$E"
stays && grep -q "fail alone too" <<<"$out" && grep -A9 "fail alone too" <<<"$out" | grep -q "single × next" \
  && ok "one of two failing alone stops it (each was run)" || bad "two, one fails twice: exit $code: $out"
MX_CELL="idle × cardApply" MX_ALONE=norun stop "$E"
stays && ok "a rerun that ran no cell stops it" || bad "rerun ran nothing: exit $code: $out"
MX_CELL="idle × cardApply" MX_ALONE=error stop "$E"
stays && ok "a rerun that errors stops it" || bad "rerun errors: exit $code: $out"
MX_CELL="idle × cardApply" MX_MODE=died stop "$E"
stays && grep -q "ended before its last cell" <<<"$out" && ! grep -q -- --only "$T/steps" && ok "a shard that died stops it, nothing run again" \
  || bad "dead shard: exit $code: $out"
MX_CELL=$(for i in 1 2 3 4 5 6 7; do echo "idle × c$i"; done) stop "$E"
stays && grep -q "7 cells failed" <<<"$out" && ! grep -q -- --only "$T/steps" && ok "more failed cells than load loses stop it, none run again" \
  || bad "seven failures: exit $code: $out"
MX_CELL=$two land "$E" --skip-review "case 5e"
[ $code = 0 ] && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Change The Store For Flakes" ] && ok "two cells that fail once and pass alone land" \
  || bad "two flakes: exit $code: $out"
tail -n 1 <<<"$out" | grep -q "passed alone: idle × cardApply, single × next" && ok "the landing's last line names them" || bad "last line: $(tail -n 1 <<<"$out")"
[ "$(grep -c "landing.*probe-matrix.js.*single × next" "$T/state/flakes.tsv" 2>/dev/null)" = 1 ] && ok "the flake log has them" || bad "flake log: $(cat "$T/state/flakes.tsv" 2>&1)"

# the probes: the same, and the cells the change itself edits
F=$R/.claude/worktrees/agent-cells; mkagent agent-cells
sed -i 's/check(1);/check(2);/' "$F/app/shell/probe-cells.js"; commit_in "$F" "Tighten The Other Cell" app/shell/probe-cells.js
ebase=$(tip)
PX_CELL="b:other" stop "$F"
stays && grep -q "the change adds or edits" <<<"$out" && grep -q "    b:other" <<<"$out" && ! grep -q -- --only "$T/steps" \
  && ok "an edited cell that fails in the whole run stops it, however it does alone" || bad "edited cell: exit $code: $out"
PX_CELL="a:open" PX_ALONE=norun stop "$F"
stays && ok "a probe rerun that ran another cell stops it" || bad "probe rerun ran another: exit $code: $out"
for m in died setup killed; do
  PX_CELL="a:open" PX_MODE=$m stop "$F"
  stays && grep -q "ended before its last cell" <<<"$out" && ! grep -q -- --only "$T/steps" && ok "a probe that $m before its last cell stops it" \
    || bad "probe $m: exit $code: $out"
done
PX_CELL="a:open" land "$F" --skip-review "case 5e"
[ $code = 0 ] && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Tighten The Other Cell" ] && ok "a cell the change leaves alone is still a flake in an edited probe" \
  || bad "unedited cell: exit $code: $out"
grep -qF -- '--only ^(b:other|a:open)$' "$T/steps" && ok "its rerun runs the cells the change edits first (order-dependence)" \
  || bad "rerun order: $(grep -- --only "$T/steps")"
G=$R/.claude/worktrees/agent-cells2; mkagent agent-cells2
sed -i 's/check(2);/check(3);/' "$G/app/shell/probe-cells.js"; commit_in "$G" "Tighten The Other Cell Again" app/shell/probe-cells.js
ebase=$(tip)
PX_CELL="a:open" PX_LEAVES="b:other" stop "$G"
stays && grep -q "fail alone too" <<<"$out" && ok "a cell that fails after an edited cell's state, rerun after it, stops it" \
  || bad "edited cell's state: exit $code: $out"
H=$R/.claude/worktrees/agent-mxcells; mkagent agent-mxcells
sed -i 's/go(2);/go(3);/' "$H/app/shell/probe-matrix.js"; commit_in "$H" "Change The Next Cell" app/shell/probe-matrix.js
ebase=$(tip)
MX_CELL="single × seq:mute+next" stop "$H"
stays && grep -q "the change adds or edits" <<<"$out" && ok "an edited matrix cell (in a sequence too) has to pass in the whole run" || bad "edited matrix cell: exit $code: $out"
MX_CELL="idle × cardApply" land "$H" --skip-review "case 5e"
[ $code = 0 ] && ok "another matrix cell is a flake" || bad "unedited matrix cell: exit $code: $out"
# a line added to the cell runner (a probe's shared wrapper) edits no cell: a failed cell of it is rerun alone, a flake when it passes
W=$R/.claude/worktrees/agent-wrapper; mkagent agent-wrapper
sed -i 's/^  console.log(name, await fn());/  if (listing(name)) return;\n&/' "$W/app/shell/probe-cells.js"; commit_in "$W" "Let A Probe List Its Cells" app/shell/probe-cells.js
ebase=$(tip)
PX_CELL="b:other" land "$W" --skip-review "case 5e"
[ $code = 0 ] && ok "a failed cell of a probe whose runner alone changed is rerun alone and lands as a flake" || bad "runner edit: exit $code: $out"
grep -q "the change adds or edits" <<<"$out" && bad "runner edit: named b:other as edited: $out"
# what counts as edited, read straight from the diff
edited() {  # <sed script>: the fixture probe's cells that edit changes
  git -C "$R" show lp-player:app/shell/probe-cells.js | sed "$1" > "$R/app/shell/probe-cells.js"
  (cd "$R" && printf '%s\n' a:open a:motion:on b:other b:new c:local | python3 -I "$ROOT/scripts/edited-cells.py" app/shell/probe-cells.js lp-player | tr '\n' ' ')
  git -C "$R" show lp-player:app/shell/probe-cells.js > "$R/app/shell/probe-cells.js"
}
is() { local got; got=$(edited "$2"); [ "$got" = "$3" ] && ok "edited cells: $1" || bad "edited cells: $1: got '$got', want '$3'"; }
is "a helper's are the cells naming it" 's/click(PANEL)/click("other")/' "a:open "
is "a constant's are the cells naming a helper that reads it" 's/PANEL = "panel"/PANEL = "other"/' "a:open "
is "a removed line of a cell" '/check(m);/d' "a:motion:on "
is "a loop's are the cells in it" 's/\["on", "off"\]/["on"]/' "a:motion:on "
is "a line added in the cell runner is none's" 's/^  console.log(name, await fn());/  if (listing(name)) return;\n&/' ""
is "a line changed in the cell runner is none's" 's/console.log(name, await fn());/console.log(name, await fn(), 1);/' ""
is "a line of a helper named run inside a cell is that cell's" 's/check(5);/check(6);/' "c:local "
is "a renamed one" 's/"b:other"/"b:renamed"/' "b:other "
is "a new one, not its neighbours" 's/^  await cell("b:other"/  await cell("b:new", go);\n&/' "b:new "
is "set-up no cell names, and a comment, are none's" 's/window.answer = 1/window.answer = 2/; s|^  await load|  // why\n  await load|' ""
echo 'await cell("z", go);' > "$R/app/shell/probe-z.js"
[ "$(cd "$R" && echo z | python3 -I "$ROOT/scripts/edited-cells.py" app/shell/probe-z.js lp-player)" = z ] && ok "edited cells: a new probe's are all of them" || bad "edited cells: new probe"
rm "$R/app/shell/probe-z.js"
# the flake log sees a second run
export FLAKE_LOG=$T/fl.tsv; fl() { bash "$ROOT/scripts/flake-log.sh" "$@"; }
[ -z "$(fl add nightly aaa probe-matrix.js "idle × next")" ] && [ -z "$(fl add nightly aaa probe-matrix.js "idle × next")" ] \
  && fl add landing bbb probe-matrix.js "idle × next" | grep -q "failed in 2 runs" && fl list | grep -q "^2 run(s).*idle × next.*AGAIN" \
  && ok "a flake seen in a second run is said, the same run twice isn't" || bad "flake log: $(fl list)"
unset FLAKE_LOG

# ---- 6. a code conflict stops with the file named, nothing moved ----
C=$R/.claude/worktrees/agent-c; mkagent agent-c
echo 'class X { int a = 3; }' > "$C/src/x.cs"; commit_in "$C" "Set a to 3" src/x.cs
echo 'class X { int a = 2; }' > "$R/src/x.cs"; commit_in "$R" "Set a to 2" src/x.cs
cbase=$(tip); chead=$(git -C "$C" rev-parse HEAD)
land "$C" --skip-review "case 6"
[ $code = 3 ] && grep -q "conflicts in" <<<"$out" && grep -q "src/x.cs" <<<"$out" && grep -q "hand the conflict back to the agent" <<<"$out" \
  && ok "a code conflict stops (exit 3) naming the file" || bad "conflict: exit $code: $out"
gd=$(git -C "$C" rev-parse --git-dir)
[ "$(tip)" = "$cbase" ] && [ "$(git -C "$C" rev-parse HEAD)" = "$chead" ] && [ ! -d "$gd/rebase-merge" ] && [ ! -d "$gd/rebase-apply" ] \
  && [ -z "$(git -C "$C" status --porcelain)" ] && ok "nothing moved: the rebase aborted, both branches as they were" || bad "conflict left state behind"
[ -z "$(steps)" ] && ok "no build ran after the conflict" || bad "steps after conflict: $(steps)"

# ---- 7. docs only: no builds, no matrix; a locked worktree lands but stays ----
D=$R/.claude/worktrees/agent-d; mkagent agent-d
echo "More words." >> "$D/docs/TODO.md"; commit_in "$D" "Reword the TODO" docs/TODO.md
git -C "$R" worktree lock "$D"
land "$D" --skip-review "case 7"
[ $code = 0 ] && grep -q "docs-only change: no builds" <<<"$out" && grep -q "covers nothing" <<<"$out" && ok "a docs-only change skips the builds and the matrix" || bad "docs only: exit $code: $out"
[ "$(steps)" = "rules " ] && ok "only check-rules ran" || bad "docs-only steps: $(steps)"
[ -d "$D" ] && grep -q "is locked" <<<"$out" && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Reword the TODO" ] && ok "a locked worktree lands and stays" || bad "locked: $out"
git -C "$R" worktree unlock "$D"

# ---- 7a. a landing that touches src/tray (or src/player) starts the dev stack's native builds in the checkout it
# landed in, after the fast-forward; one that doesn't (every case above) never does ----
# (a name of its own: case 5c's agent-n may still be there when 5c didn't land)
NB=$R/.claude/worktrees/agent-native; mkagent agent-native
mkdir -p "$NB/src/tray/src"; echo 'fn main() {}' > "$NB/src/tray/src/main.rs"; commit_in "$NB" "Change the tray" src/tray/src/main.rs
land "$NB" --skip-review "case 7a" --dry-run
grep -q "would build the native binaries" <<<"$out" && ! grep -q '^native$' "$T/steps" && ok "dry run: says it would build the native binaries, builds nothing" || bad "native dry run: $out / $(steps)"
LAND_AGENT_NATIVE_CMD='echo "native $(git rev-parse --abbrev-ref HEAD) $(git log -1 --format=%s)" >> "$STUB_LOG"' land "$NB" --skip-review "case 7a"
[ $code = 0 ] && grep -qx "native lp-player Change the tray" "$T/steps" && ok "a landing touching src/tray builds the native binaries in the landed checkout" || bad "native: exit $code, steps $(steps): $out"
grep -q "^native" "$T/steps" && [ "$(grep -n '' "$T/steps" | grep native | cut -d: -f1)" = "$(wc -l < "$T/steps")" ] && ok "the native build comes last, after the fast-forward" || bad "native order: $(steps)"

# ---- 7b. the branch moves during the checks and drops the item a leftover relied on: the second round refuses ----
printf '\n6. [ ] Shader warmup for the spare scene worker pool.\n' >> "$R/docs/TODO.md"; commit_in "$R" "Queue the warmup" docs/TODO.md
F=$R/.claude/worktrees/agent-f; mkagent agent-f
echo 'class F {}' > "$F/src/f.cs"; commit_in "$F" "Add F" src/f.cs
printf 'Added F.\nLeft: shader warmup for the spare scene worker pool (queued).\n' > "$T/report-f.md"
cat > "$T/move.sh" <<S
[ -e "$T/moved" ] && exit 0; : > "$T/moved"
python3 -c 'import sys; p = sys.argv[1]; s = open(p).read(); open(p, "w").write(s.replace("\n6. [ ] Shader warmup for the spare scene worker pool.\n", ""))' "$R/docs/TODO.md"
git -C "$R" commit -qam "Drop the warmup"
S
LAND_AGENT_UI_CMD="echo ui >> \"\$STUB_LOG\"; bash $T/move.sh" land "$F" --report "$T/report-f.md" --skip-review "case 7b"
[ $code = 5 ] && grep -q "moved during the checks" <<<"$out" && grep -q "shader warmup" <<<"$out" && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Drop the warmup" ] \
  && ok "a leftover whose item the moving branch dropped is refused on the next round" || bad "moved branch: exit $code: $out"

# ---- 7c. --pr-review <N>: a GitHub PR's CodeRabbit review stands for the local one, judged like it ----
# A stub gh answers from fixture files ($GH_FIX: the PR, its reviews, its issue comments, its inline comments, its diff)
# for PR $GH_PR only; GH_FAIL=1 fails every call. No network: nothing reaches GitHub.
cat > "$T/bin/gh" <<'S'
#!/usr/bin/env bash
echo "gh $*" >> "$STUB_LOG"
[ -z "${GH_FAIL:-}" ] || { echo "HTTP 502: Bad Gateway (https://api.github.com/graphql)" >&2; exit 1; }
case "$*" in *"pulls/$GH_PR"*|*"issues/$GH_PR/"*) ;; *) echo "gh: Not Found (HTTP 404)" >&2; exit 1 ;; esac
case "$*" in
  *"application/vnd.github.v3.diff"*) cat "$GH_FIX/pr.diff" ;;
  *"/pulls/$GH_PR/reviews"*) cat "$GH_FIX/reviews.json" ;;
  *"/issues/$GH_PR/comments"*) cat "$GH_FIX/comments.json" ;;
  *"/pulls/$GH_PR/comments"*) cat "$GH_FIX/review-comments.json" ;;
  *"/pulls/$GH_PR"*) if [ -n "${GH_MOVED:-}" ] && [ -e "$GH_FIX/read" ]; then sed "s/\"sha\": \"[0-9a-f]*\", \"ref\": \"agent/\"sha\": \"$GH_MOVED\", \"ref\": \"agent/" "$GH_FIX/pull.json"
                      else : > "$GH_FIX/read"; cat "$GH_FIX/pull.json"; fi ;;
  *) echo "gh stub: unexpected $*" >&2; exit 1 ;;
esac
S
chmod +x "$T/bin/gh"
export GH_PR=17 GH_FIX=$T/ghfix
# ghfix <worktree> <PR head> <PR base> <mode> [<the diff's from> <to>]: writes CodeRabbit's answers the way GitHub gives
# them (the markers its summary and review carry). Modes: clean (a complete review, no finding), findings (one inline
# comment, one in the review body), inprogress, skipped, ratelimited, nosummary, oldreview (the review is of another
# commit), partial (batch 1 of 2 posted), incremental (the review covers only the last push)
ghfix() {
  local wt=$1 head=$2 base=$3 mode=$4
  mkdir -p "$GH_FIX"
  if [ -n "${5:-}" ]; then git -C "$wt" diff "$5" "$6" > "$GH_FIX/pr.diff"; else git -C "$wt" diff "$base" "$head" > "$GH_FIX/pr.diff"; fi
  python3 - "$GH_FIX" "$head" "$base" "$mode" <<'P'
import json, sys
d, head, base, mode = sys.argv[1:]
bot = {"login": "coderabbitai[bot]"}
json.dump({"number": 17, "head": {"sha": head, "ref": "agent/x"}, "base": {"sha": base, "ref": "lp-player"},
           "html_url": "https://github.invalid/pull/17"}, open(f"{d}/pull.json", "w"))
summary = ("<!-- coderabbit-ai-generated:v1 -->\n\n<!-- This is an auto-generated comment: summarize by coderabbit.ai -->\n"
           # the walkthrough is CodeRabbit's prose about the change: a change to this very flow names a refusal's words
           '<!-- walkthrough_start -->\n## Walkthrough\nIt refuses a summary saying "Review skipped", "Review limit reached" or "Currently processing", '
           "and its `<!-- This is an auto-generated comment: review in progress by coderabbit.ai -->` block.\n<!-- walkthrough_end -->\n"
           f'<!-- change_assessment_commit:"{head}" -->\n<!-- tips_start -->\n<!-- tips_end -->\n')
blocks = {
  "inprogress": "<!-- This is an auto-generated comment: review in progress by coderabbit.ai -->\n> [!NOTE]\n> Currently processing new changes in this PR.\n<!-- end of auto-generated comment: review in progress by coderabbit.ai -->\n",
  "skipped": "<!-- This is an auto-generated comment: skip review by coderabbit.ai -->\n> [!IMPORTANT]\n> Review skipped\n<!-- end of auto-generated comment: skip review by coderabbit.ai -->\n",
  "ratelimited": "<!-- This is an auto-generated comment: rate limited by coderabbit.ai -->\n> [!WARNING]\n> ## Review limit reached\n<!-- end of auto-generated comment: rate limited by coderabbit.ai -->\n",
}
comments = [{"id": 1, "user": {"login": "someone"}, "body": "@coderabbitai review", "updated_at": "2026-12-01T00:00:00Z"}]
if mode != "nosummary":
    comments.append({"id": 2, "user": bot, "updated_at": "2026-12-01T00:05:00Z",
                     "body": summary.replace("<!-- walkthrough_start -->", blocks.get(mode, "") + "<!-- walkthrough_start -->")})
json.dump(comments, open(f"{d}/comments.json", "w"))
status = "<!-- This is an auto-generated comment by CodeRabbit for review status -->\n"
def body(inline, extra, batch="1/1"):
    s = "<!-- coderabbit-ai-generated:v1 -->\n\n<!-- actionable-findings-layout:v1 -->\n\n"
    s += "".join(f"<!-- actionable-inline:{i:064x} -->\n" for i in range(inline))
    if extra:
        s += ('### Additional findings (1)\n<details>\n<summary><sub><img alt="Minor" src="x"></sub> <strong>The stub ceiling '
              'misses a hung shard.</strong></summary>\n<div><code>src/stub.cs</code>, lines <code>303</code></div>\n'
              '<div>The stub body of the finding.</div>\n<!-- ai-agent-prompt:start -->\nfix it\n<!-- ai-agent-prompt:end -->\n'
              '<!-- cr-comment:v1:982cc13df4c3fffa3b24a962 -->\n</details>\n')
    start = "1" * 40 if mode == "incremental" else base
    s += f"<details><summary>Commits</summary>\nReviewing files that changed from the base of the PR and between {start} and {head}.\n</details>\n"
    return s + status + f"<!-- coderabbit-review-publication v1 publication=p1 attempt=a1 batch={batch} -->\n"
reviews, inline = [], []
if mode not in ("inprogress",):
    commit = "2" * 40 if mode == "oldreview" else head
    n = 1 if mode == "findings" else 0
    reviews.append({"id": 900, "user": bot, "state": "COMMENTED", "commit_id": commit, "submitted_at": "2026-12-01T00:04:00Z",
                    "body": body(n, mode == "findings", "1/2" if mode == "partial" else "1/1")})
    if mode == "findings":
        inline.append({"id": 50, "pull_request_review_id": 900, "user": bot, "commit_id": head, "original_commit_id": head,
                       "path": "src/stub.cs", "line": 11, "in_reply_to_id": None, "html_url": "https://github.invalid/c/50",
                       "body": '<!-- coderabbit-ai-generated:v1 -->\n\n**<img alt="Major" src="x"> Major** · **Functional Correctness**\n\n'
                               "**Take the lock before the stub.**\n\nThe inline stub finding.\n"})
    # a reply in a thread is no finding
    inline.append({"id": 51, "pull_request_review_id": 901, "user": bot, "commit_id": head, "path": "src/stub.cs", "line": 2,
                   "in_reply_to_id": 7, "body": "Thanks, resolved."})
json.dump(reviews, open(f"{d}/reviews.json", "w"))
json.dump(inline, open(f"{d}/review-comments.json", "w"))
P
}
prland() { land "$@" --pr-review 17; }
cr_ran() { grep -q '^coderabbit' "$T/steps"; }

# a complete review with no findings lands, the PR named, no local review run
K1=$R/.claude/worktrees/agent-pr1; mkagent agent-pr1
echo 'class P1 {}' > "$K1/src/p1.cs"; commit_in "$K1" "Add P1" src/p1.cs
ghfix "$K1" "$(git -C "$K1" rev-parse HEAD)" "$(tip)" clean
prland "$K1"
[ $code = 0 ] && grep -q "PR #17" <<<"$out" && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Add P1" ] && ! cr_ran && grep -q '^gh ' "$T/steps" \
  && ok "--pr-review: a complete PR review with no findings lands, PR #17 named, no local review" || bad "--pr-review clean: exit $code, steps $(steps): $out"
grep -q '"pr": *17' "$T"/state/agent-pr1-coderabbit-*.jsonl 2>/dev/null && grep -q '"type": *"complete"' "$T"/state/agent-pr1-coderabbit-*.jsonl \
  && ok "--pr-review: the PR review is saved like a local one, its PR number in it" || bad "--pr-review saved: $(cat "$T"/state/agent-pr1-coderabbit-*.jsonl 2>&1)"

# findings stop it (exit 4) until judged; --reviewed then lands without asking GitHub again
K2=$R/.claude/worktrees/agent-pr2; mkagent agent-pr2
echo 'class P2 {}' > "$K2/src/p2.cs"; commit_in "$K2" "Add P2" src/p2.cs
ghfix "$K2" "$(git -C "$K2" rev-parse HEAD)" "$(tip)" findings
k2base=$(tip); prland "$K2"
sv=$(cat "$T"/state/agent-pr2-coderabbit-*.jsonl 2>/dev/null)
[ $code = 4 ] && grep -q "2 finding(s)" <<<"$out" && grep -q "PR #17" <<<"$out" && [ "$(tip)" = "$k2base" ] \
  && ok "--pr-review: the PR review's findings stop it (exit 4), nothing landed" || bad "--pr-review findings: exit $code: $out"
grep -q "The inline stub finding" <<<"$sv" && grep -q "The stub body of the finding" <<<"$sv" && ! grep -q "Thanks, resolved" <<<"$sv" \
  && grep -q '"findings": *2' <<<"$sv" && ok "--pr-review: the inline and the review body's findings are saved, a thread reply isn't" || bad "--pr-review saved findings: $sv"
land "$K2" --reviewed
[ $code = 0 ] && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Add P2" ] && ! grep -q '^gh ' "$T/steps" && ! cr_ran && grep -q "PR #17" <<<"$out" \
  && ok "--pr-review: --reviewed then lands on the saved PR review" || bad "--pr-review --reviewed: exit $code, steps $(steps): $out"

# the PR's head isn't the branch's and its diff differs: stale; an equal diff after lp-player moved (a rebase) stands
K3=$R/.claude/worktrees/agent-pr3; mkagent agent-pr3
echo 'class P3 {}' > "$K3/src/p3.cs"; commit_in "$K3" "Add P3" src/p3.cs
k3head=$(git -C "$K3" rev-parse HEAD); k3base=$(tip)
echo 'class Elsewhere {}' > "$R/src/elsewhere.cs"; commit_in "$R" "Add Elsewhere" src/elsewhere.cs
k3tip=$(tip)
ghfix "$K3" "$k3head" "$k3base" clean "$k3base" "$k3base~1"   # a diff that isn't the branch's
prland "$K3"
[ $code = 6 ] && grep -qi "stale" <<<"$out" && grep -q "${k3head:0:8}" <<<"$out" && grep -q "diff" <<<"$out" && [ "$(tip)" = "$k3tip" ] \
  && ok "--pr-review: a PR whose head and diff aren't the branch's refuses as stale, saying which" || bad "--pr-review stale: exit $code: $out"
ghfix "$K3" "$k3head" "$k3base" clean
rm -f "$GH_FIX/read"; GH_MOVED=$(printf '3%.0s' {1..40}) prland "$K3"
[ $code = 6 ] && grep -q "moved" <<<"$out" && [ "$(tip)" = "$k3tip" ] && ok "--pr-review: a push to the PR between its reads refuses (the diff compared may not be the head's)" \
  || bad "--pr-review moved PR: exit $code: $out"
prland "$K3"
[ $code = 0 ] && grep -q "diff" <<<"$out" && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Add P3" ] \
  && ok "--pr-review: the PR's head before the rebase stands when its diff equals the rebased branch's" || bad "--pr-review equal diff: exit $code: $out"

# a review in progress, skipped, rate-limited, of another commit, half posted or of the last push only, and no summary
K5=$R/.claude/worktrees/agent-pr5; mkagent agent-pr5
echo 'class P5 {}' > "$K5/src/p5.cs"; commit_in "$K5" "Add P5" src/p5.cs
k5head=$(git -C "$K5" rev-parse HEAD); k5base=$(tip)
for m in "inprogress:in progress" "skipped:skipped" "ratelimited:rate limit" "nosummary:summary" "oldreview:no CodeRabbit review of" \
         "partial:batch" "incremental:full review"; do
  ghfix "$K5" "$k5head" "$k5base" "${m%%:*}"
  prland "$K5"
  [ $code = 6 ] && grep -qi "${m#*:}" <<<"$out" && [ "$(tip)" = "$k5base" ] && ! ls "$T"/state/agent-pr5-coderabbit-*.jsonl >/dev/null 2>&1 && ! cr_ran \
    && ok "--pr-review: ${m%%:*} refuses (exit 6, '${m#*:}'), nothing saved or landed" || bad "--pr-review ${m%%:*}: exit $code: $out"
done
ghfix "$K5" "$k5head" "$k5base" clean
GH_FAIL=1 prland "$K5"
[ $code = 6 ] && grep -q "gh" <<<"$out" && grep -q "502" <<<"$out" && [ "$(tip)" = "$k5base" ] && ok "--pr-review: gh failing refuses (exit 6), its error shown" || bad "--pr-review gh fail: exit $code: $out"
land "$K5" --skip-review "the owner" --pr-review 17
[ $code = 1 ] && grep -q -- "--pr-review and --skip-review together" <<<"$out" && [ -z "$(steps)" ] \
  && ok "--pr-review with --skip-review is refused before anything runs" || bad "--pr-review + --skip-review: exit $code: $out"
land "$K5" --pr-review 17 --dry-run
[ $code = 0 ] && grep -q "would read PR #17" <<<"$out" && ! grep -q '^gh ' "$T/steps" && ok "--pr-review dry run: says it, asks GitHub nothing" || bad "--pr-review dry run: $out"

# ---- 8. safety: no stash, add -A, commit -a, force push, rm -rf in the script ----
grep -nE 'git[^|;&]* (stash|add +(-A|--all|\.)( |$)|commit +-a|push[^|;&]*(-f|--force))|rm -rf' "$ROOT/scripts/land-agent.sh" \
  && bad "a forbidden command in land-agent.sh" || ok "no stash / add -A / commit -a / force push / rm -rf in land-agent.sh"

# ---- 9. the Claude Code hooks (.claude/hooks/), each well under 2 s ----
H=$ROOT/.claude/hooks
ms() { echo $(( ($(date +%s%N) - $1) / 1000000 )); }
json() { python3 -c 'import json, sys; print(json.dumps({"cwd": sys.argv[1], "tool_input": {sys.argv[2]: sys.argv[3]}}))' "$R" "$1" "$2"; }
guard() { json command "$1" | bash "$H/git-guard.sh" 2>/dev/null; }
for c in 'git stash' 'git stash push -u -m x' 'cd x && git add -A' 'git -C /x add .' 'git add --all' 'git commit -am "x"' \
         'git -c user.name=a commit -a -m x' 'rtk git stash list' 'git --no-pager stash' 'git add "."' "git add '.'" \
         'git commit -m "Explain things" --all' 'git commit -vam x' $'git status\ngit stash' 'env A=1 git stash' '/usr/bin/git add -A'; do
  guard "$c"; [ $? = 2 ] || bad "git-guard let through: $c"; done
for c in 'git add scripts/x.sh docs/TODO.md' 'git commit --amend --no-edit' 'git commit -m "Add all files"' 'git status' \
         'git add ./x' 'echo stash' 'git log --grep stash' 'git -C /x commit -m t' 'git commit -m "Explain --all usage"' \
         'git commit -m "fix -a flag"' 'git commit -F msg.txt' 'git commit -m "Never git stash here"' "echo 'git stash' > notes.txt" \
         'git commit --author "a <b>" -m x' 'unbalanced "quote'; do
  guard "$c"; [ $? = 0 ] || bad "git-guard refused: $c"; done
t0=$(date +%s%N); guard 'ls'; tg=$(ms "$t0")
ok "git-guard refuses stash / add -A / add . / commit -a in every spelling and lets named adds and message text through (${tg} ms)"
# check-rules after an edit: the edited file's own checkout; silent when clean or outside docs/ and .claude/
t0=$(date +%s%N); o=$(json file_path "$R/docs/TODO.md" | bash "$H/check-rules-after-edit.sh" 2>&1); rc=$?; tc=$(ms "$t0")
[ $rc = 0 ] && [ -z "$o" ] && ok "check-rules hook: clean = silent, exit 0 (${tc} ms)" || bad "check-rules hook clean: $rc $o"
printf '#!/usr/bin/env bash\necho "PROBLEM docs/TODO.md: a stub problem"; echo "RESULT problems=1"; exit 1\n' > "$R/scripts/check-rules.sh"
o=$(json file_path "$R/docs/TODO.md" | bash "$H/check-rules-after-edit.sh" 2>&1); rc=$?
[ $rc = 2 ] && grep -q "PROBLEM docs/TODO.md: a stub problem" <<<"$o" && ok "check-rules hook: a problem goes to Claude (exit 2)" || bad "check-rules hook problem: $rc $o"
o=$(json file_path "$R/.claude/skills/x/SKILL.md" | bash "$H/check-rules-after-edit.sh" 2>&1); rc=$?
[ $rc = 2 ] && ok "check-rules hook: a new file under .claude/ (its folder not made yet) is checked" || bad "check-rules hook .claude: $rc $o"
o=$(json file_path "src/x.cs" | bash "$H/check-rules-after-edit.sh" 2>&1); rc=$?
[ $rc = 0 ] && [ -z "$o" ] && ok "check-rules hook: a code edit (relative path) is left alone" || bad "check-rules hook code: $rc $o"
E=$R/.claude/worktrees/agent-e; mkagent agent-e
o=$(json file_path "$E/docs/TODO.md" | bash "$H/check-rules-after-edit.sh" 2>&1); rc1=$?
cp "$R/scripts/check-rules.sh" "$E/scripts/check-rules.sh"; git -C "$R" checkout -q -- scripts/check-rules.sh
o=$(json file_path "$E/docs/TODO.md" | bash "$H/check-rules-after-edit.sh" 2>&1); rc2=$?
git -C "$E" checkout -q -- scripts/check-rules.sh
[ $rc1 = 0 ] && [ $rc2 = 2 ] && ok "check-rules hook: an agent worktree's edit runs that worktree's check-rules, not the main checkout's" \
  || bad "check-rules hook worktree: main failing → $rc1 (want 0), worktree failing → $rc2 (want 2)"
# session start: the first Queued titles and an agent worktree holding a commit lp-player lacks
echo x > "$E/e.txt"; commit_in "$E" "Agent E's unlanded work" e.txt
t0=$(date +%s%N); o=$(CLAUDE_PROJECT_DIR=$R bash "$H/session-start.sh" 2>&1); ts=$(ms "$t0")
grep -q "^Queued in docs/TODO.md" <<<"$o" && grep -q "^  1\. Make the volume slider's thumb glow" <<<"$o" && ! grep -q '\[ \]' <<<"$o" \
  && ok "session start lists the Queued titles (${ts} ms)" || bad "session start queue: $o"
grep -q "agent-e: 1 commit(s) not on lp-player — last: Agent E's unlanded work" <<<"$o" && ! grep -q "agent-d" <<<"$o" \
  && ok "session start names the unlanded agent worktree, not a landed one" || bad "session start worktrees: $o"
for t in "$tg" "$tc" "$ts"; do [ "$t" -lt 2000 ] || bad "a hook took $t ms (budget 2000)"; done

[ $fail = 0 ] && echo "RESULT ok" || { echo "RESULT fail"; exit 1; }
