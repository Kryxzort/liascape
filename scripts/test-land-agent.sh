#!/usr/bin/env bash
# scripts/land-agent.sh in a throwaway repo with fake agent worktrees; the builds, the UI matrix and CodeRabbit are stubs
# (its LAND_AGENT_* commands), nothing is pushed (LAND_NO_PUSH) but § 5g's sweep, to a bare repo in the temp folder. Cases: a dry run moves nothing and runs nothing; a
# report naming a leftover docs/TODO.md doesn't carry refuses (a queued one, "nothing left" and --ack don't); a real
# landing over a TODO edit on both sides (the merge driver) with a matrix cell that fails in the full run but passes
# alone; a cell that fails again after the cells its stack ran before it stops it (order-dependence, § 5i), so does a replay whose earlier cell ends in ERROR, prints nothing or fails newly, and so do one that doesn't run alone, one the change edits, a run that died and too
# many failed cells (what a cell's edit is: scripts/edited-cells.py; the flakes: scripts/flake-log.sh); a changed probe runs
# only the cells it adds or edits, with the changed files' probe cells and the matrix's, in one parallel run (--plan, 4
# stacks), its failed cells alone in it; how a probe's cells spread over the stacks (cell-filter.js, every probe through it);
# --skip-matrix skips only a FULL verdict's run (an edited probe's cells and the changed cells still run) and a sweep's whole
# probes (set-up every cell names, edited in more than 4 probes or the same lines in two: each one's first cell runs, an
# ordinary landing keeps its edited cells); under --skip-matrix the cells' budget (LIASCAPE_LAND_CELL_BUDGET): the run stops at
# it, the parts it cut named, recorded once pushed with the cells that failed before the cut, the landing goes on, but a
# failed cell the change edits stops it; CodeRabbit findings
# stop it until --reviewed, which reuses the matrix stamp;
# no completed review (the rate limit, a missing or crashed CLI) refuses with exit 6 and --skip-review <why> lands; a code conflict stops with the file named and nothing moved; a docs-only change
# skips the builds and the matrix; a locked worktree lands but stays; --pr-review <N> (a stub gh, no network) takes a
# complete CodeRabbit review of a GitHub PR for the local one (findings stop it until --reviewed), and refuses a stale PR
# (an equal diff after a rebase stands; whitespace in a string literal is another diff) and one pushed to while it is
# read, a review in progress, skipped, rate-limited, half posted, missing a batch's comment, of another commit or of
# the last push only, a missing summary, gh failing, and --skip-review beside it; a saved review stands for the same
# bytes only; a commit in the worktree while a review runs or is read refuses, and land.sh refuses any head but the
# one it is given.
#   bash scripts/test-land-agent.sh        LIASCAPE_KEEP_TMP=1 keeps the temp folder (the last line says where)
set -u
# no stdin: the matrix stub reads it as a child of the real script might, and the caller's may never end
exec </dev/null
ROOT=$(cd "$(dirname "$0")/.." && pwd -P)
# no test lock: a few seconds of git in a small temp repo, nothing heavy (like scripts/test-merge-docs.sh)
. "$ROOT/scripts/test-tmp.sh"
T=$(lp_tmp_make liascape-landagent)
cleanup() { rc=$?; trap - EXIT INT TERM HUP; lp_tmp_done "$T" liascape-landagent- "$rc"; }
trap cleanup EXIT INT TERM HUP
fail=0; ok() { echo "PASS $1"; }; bad() { echo "FAIL $1"; fail=1; }
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t.invalid GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t.invalid
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1

# ---- stubs: every step appends its name to $T/steps ----
mkdir -p "$T/bin"
cat > "$T/bin/coderabbit" <<'S'
#!/usr/bin/env bash
if [ "${1:-}" = usage ]; then   # the slot check: CR_SLOT=full|free|garbage|error
  echo "usage-check" >> "$STUB_LOG"
  case "${CR_SLOT:-garbage}" in
    full) echo '{"type":"status","phase":"usage","includedReviews":{"state":"available","limit":3,"remaining":0,"nextAvailableInMs":1174328,"rollingWindowMs":3600000}}' ;;
    free) echo '{"type":"status","phase":"usage","includedReviews":{"state":"available","limit":3,"remaining":2,"nextAvailableInMs":0,"rollingWindowMs":3600000}}' ;;
    error) echo "Error: not signed in"; exit 1 ;;
    *) echo "not json at all" ;;
  esac
  exit 0
fi
echo "coderabbit $*" >> "$STUB_LOG"
# CR_COMMIT_IN=<worktree>: another process commits there while the review runs
[ -z "${CR_COMMIT_IN:-}" ] || { echo 'class Sneak {}' > "$CR_COMMIT_IN/src/sneak-cr.cs"; git -C "$CR_COMMIT_IN" add src/sneak-cr.cs; git -C "$CR_COMMIT_IN" commit -qm "Sneak B in"; }
[ "${CR_MODE:-}" = limit ] && { echo '{"type":"error","errorType":"rate_limit","message":"Rate limit exceeded","recoverable":true,"metadata":{"waitTime":"6 minutes"}}'; echo 'Error: An unexpected error occurred.'; exit 1; }
[ "${CR_MODE:-}" = crash ] && { echo '{"type":"review_context","reviewType":"all"}'; echo "Error: not signed in"; exit 1; }
echo '{"type":"review_context","reviewType":"all"}'
[ "${CR_FINDINGS:-0}" = 0 ] || echo '{"type":"finding","severity":"major","file":"src/x.cs","comment":"a stub finding"}'
echo "{\"type\":\"complete\",\"status\":\"review_completed\",\"findings\":${CR_FINDINGS:-0}}"
S
cat > "$T/bin/matrix" <<'S'
#!/usr/bin/env bash
# a full run fails $MX_CELL (one a line); alone (--only) each passes unless MX_ALONE=fail (norun: the --only matched nothing;
# error: no result; MX_ALONE_FAIL: only this one fails; MX_LEAVES=<cell>: that cell, selected before it, leaves state that
# fails it)
[ -n "${STUB_INNER:-}" ] || echo "matrix $*${LIASCAPE_MATRIX_SCREEN:+ [screen $LIASCAPE_MATRIX_SCREEN]}" >> "$STUB_LOG"
# the real matrix script rejects an empty argument ("unknown arg ")
for a in "$@"; do [ -n "$a" ] || { echo "    unknown arg $a"; exit 2; }; done
[ -n "${STUB_INNER:-}" ] || cat >/dev/null   # a child reading the caller's stdin must not eat its list of cells
# --plan <file> (land-agent's one run): each entry logged (`entry <probe> <screen> <--only>`) and run as a run of its own (a
# probe entry: PASS for each cell its --only names, FAIL for $PX_CELL's), its verdict between the markers
plan=""; budget=0; n1=""; n2=""
for a in "$@"; do [ -z "$n1" ] || plan=$a; [ -z "$n2" ] || budget=$a; n1=""; n2=""; [ "$a" = --plan ] && n1=1; [ "$a" = --budget ] && n2=1; done
if [ -n "$plan" ]; then
  # the header names each unit (one stack's share of an entry): the matrix's MX_UNITS (1), each probe 1; then every unit's
  # live lines prefixed "[n] ": MX_RAN for the matrix's (its cells' result lines in the order each stack ran them), else
  # each failed cell on the matrix's first unit; a probe's own PASS / FAIL lines
  echo "== plan: stub"; u=0; first=(); res=""
  while read -r pr sc on; do
    first+=("$u"); k=1; [ "$pr" != probe-matrix.js ] || k=${MX_UNITS:-1}
    for i in $(seq 0 $((k - 1))); do echo "   [$((u + i))] $pr $i/$k"; done; u=$((u + k))
  done < "$plan"
  # --budget <s>: each entry takes STUB_ENTRY_SECS of make-believe time; one that would start once the budget is spent is
  # cut (its markers, and a FAIL line it recorded before the cut when it is STUB_CUT_FAIL's probe: STUB_CUT_CELL, cut:failed
  # by default)
  bad=0; spent=0; e=0
  while read -r pr sc on; do
    u=${first[$e]}; e=$((e + 1))
    if [ "$budget" -gt 0 ] && [ "$spent" -ge "$budget" ]; then
      echo "cut $pr $sc $on" >> "$STUB_LOG"
      res+="=== CUT $pr"$'\n'; [ "${STUB_CUT_FAIL:-}" != "$pr" ] || res+="FAIL  ${STUB_CUT_CELL:-cut:failed}"$'\n'; res+="=== END $pr rc=cut"$'\n'; continue
    fi
    spent=$((spent + ${STUB_ENTRY_SECS:-0}))
    echo "entry $pr $sc $on" >> "$STUB_LOG"
    if [ "$pr" = probe-matrix.js ]; then o=$(STUB_INNER=1 "$0" </dev/null); r=$?
      if [ -n "${MX_RAN:-}" ]; then printf '%s\n' "$MX_RAN"; elif [ -n "${MX_CELL:-}" ]; then while IFS= read -r c; do echo "[$u] FAIL  $c"; done <<<"$MX_CELL"; fi
    else o=$(STUB_INNER=1 PX_SEL=$on "$0" --probe "$pr" </dev/null); r=$?
      grep -E '^(PASS|FAIL|ERROR) ' <<<"$o" | sed "s/^/[$u] /"; fi
    res+="=== RESULT $pr"$'\n'"$o"$'\n'"=== END $pr rc=$r"$'\n'; [ $r = 0 ] || bad=1
  done < "$plan"
  printf '%s' "$res"
  echo "PLAN failed=$bad"; exit "${STUB_PLAN_RC:-$bad}"   # STUB_PLAN_RC: the run fails outside every entry
fi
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
      # PX_FAILFIRST: a selection of several cells fails its first and never runs its last (no PASS, no FAIL); alone each passes
      if [ -n "${PX_FAILFIRST:-}" ] && [ "${#sel[@]}" -gt 1 ]; then
        [ "$c" != "${sel[-1]}" ] || continue
        [ "$k$f" != 00 ] || { echo "FAIL  $c"; f=$((f + 1)); continue; }
      fi
      [ -z "${PX_FIRSTONLY:-}" ] || [ "$k" = 0 ] || break
      if [ "$c" = "$last" ] && [ -n "${PX_LEAVES:-}" ] && [[ "|$ran|" = *"|$PX_LEAVES|"* ]]; then echo "FAIL  $c"; f=$((f + 1)); else echo "PASS  $c"; k=$((k + 1)); fi
      ran+="|$c"
    done
    echo "STUB pass=$k fail=$f"; [ $f = 0 ]; exit ;;
  # a plan's probe entry (PX_SEL = its --only, `-` every cell; PX_NOCELL: the --only matched no cell; PX_FIRSTONLY: it
  # exits after its first cell; PX_FAILFIRST: a selection of several cells fails its first and never runs its last)
  *" --probe "*) [ -z "${PX_WHOLE:-}" ] || { echo "PROBE_PREVIEW $PX_WHOLE"; exit 0; }
    [ -z "${PX_NOCELL:-}" ] || { echo "STUB pass=0 fail=0"; exit 0; }
    if [ -n "${PX_FAILFIRST:-}" ] && [ "${PX_SEL:--}" != - ]; then
      IFS='|' read -ra sel <<<"$(printf '%s' "$PX_SEL" | sed -E 's/^\^\(?//; s/\)?\$$//; s/\\//g')"
      if [ "${#sel[@]}" -gt 1 ]; then echo "FAIL  ${sel[0]}"; echo "        - a stub violation"
        for c in "${sel[@]:1:${#sel[@]}-2}"; do echo "PASS  $c"; done; echo "STUB pass=$((${#sel[@]} - 2)) fail=1"; exit 1; fi
    fi
    # an anchored --only (a sweep's first and last cells: ^(first|last)$, ^name$ for one) names those cells
    k=0; if [ -n "${PX_PRE:-}" ]; then for c in ${PX_PRE//|/ }; do echo "PASS  $c"; k=$((k + 1)); done; fi
    if [ "${PX_SEL:--}" = - ]; then echo "PASS  lib:click"; k=$((k + 1)); else IFS='|' read -ra sel <<<"$(printf '%s' "$PX_SEL" | sed -E 's/^\^\(?//; s/\)?\$$//; s/\\//g')"
      for c in "${sel[@]}"; do [ -z "${PX_FIRSTONLY:-}" ] || [ "$k" = 0 ] || break
        grep -qxF -- "$c" <<<"${PX_CELL:-}" || { echo "PASS  $c"; k=$((k + 1)); }; done; fi
    [ -n "${PX_CELL:-}" ] || { echo "STUB pass=$k fail=0"; exit 0; }
    while IFS= read -r c; do echo "FAIL  $c"; echo "        - a stub violation"; n=$((n + 1)); done <<<"$PX_CELL"
    case "${PX_MODE:-}" in died) exit 139 ;; setup) echo "ERROR setup: a stub throw"; n=$((n + 1)) ;; killed) exit 1 ;; esac
    echo "STUB pass=$k fail=$n"; exit 1 ;;
  *" --only "*) case "${MX_ALONE:-pass}" in
      fail) echo "FAIL  $last"; echo "MATRIX pass=0 fail=1 error=0 skip=0 setup=0 known=0"; exit 1 ;;
      error) echo "ERROR $last"; echo "MATRIX pass=0 fail=0 error=1 skip=0 setup=0 known=0"; exit 1 ;;
      norun) echo "MATRIX pass=0 fail=0 error=0 skip=0 setup=0 known=0"; exit 0 ;; esac
    [ "${MX_ALONE_FAIL:-}" = "$last" ] && { echo "FAIL  $last"; echo "MATRIX pass=0 fail=1 error=0 skip=0 setup=0 known=0"; exit 1; }
    [ -n "${MX_LEAVES:-}" ] && [ "$only" != "$last" ] && [[ "|${only%|*}|" = *"|$MX_LEAVES|"* ]] \
      && { echo "FAIL  $last"; echo "MATRIX pass=0 fail=1 error=0 skip=0 setup=0 known=0"; exit 1; }
    # the cells selected before it each print their result, as in a real rerun; MX_PRED=<cell>:ERROR|FAIL|MISS: that one
    # ends in ERROR / FAIL / prints nothing
    IFS='|' read -ra psel <<<"$only"
    for ((i = 0; i < ${#psel[@]} - 1; i++)); do
      r=PASS; [ "${MX_PRED:-}" = "" ] || [ "${MX_PRED%:*}" != "${psel[$i]}" ] || r=${MX_PRED##*:}
      [ "$r" = MISS ] || echo "$r  ${psel[$i]}"
    done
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
cp "$ROOT/scripts/edited-cells.py" "$ROOT/scripts/flake-log.sh" "$ROOT/scripts/land-agent-pr-review.py" "$ROOT/scripts/land-agent-diff-id.py" scripts/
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
echo '// the hidden probe' > app/shell/probe-hidden.js
# the probes the landing's --only runs select from list their cells (app/shell/list-cells.js, which the landing asks which cells a
# selection names): stubs shaped like the real ones, a cell for each name the arms' regexes pick here
cp "$ROOT/scripts/arm-cell-counts.py" scripts/; cp "$ROOT/app/shell/list-cells.js" "$ROOT/app/shell/cell-list.js" app/shell/
stubprobe() {   # $1 = file, $2... = the cell names; stdin = comment lines the file keeps
  { echo 'const { app } = require("electron");'; echo 'const { listing } = require("./cell-list");'
    echo 'const cell = async (name, fn) => { if (listing(name)) return; await fn(); };'
    echo 'const go = null;   // set-up every cell names (a sweep edits it: § 5g)'
    echo 'app.whenReady().then(async () => {'; shift
    for n in "$@"; do printf '  await cell("%s", async () => {}, go);\n' "$n"; done
    echo '  app.exit(0);'; echo '});'; cat; } > "$1"
}
stubprobe app/shell/probe-sidebar.js lib:thumbFollows lib:reflow lib:strip preview:ytLink zz:other <<'X'
// the sidebar probe (LIASCAPE_MATRIX_SCREEN=1920x1080 for one picture)
// look:strip: run with LIASCAPE_MATRIX_SCREEN=2560x1440
X
stubprobe app/shell/probe-firstrun.js welcome: tip:again zz:other </dev/null
stubprobe app/shell/probe-logo.js logo:welcome zz:other </dev/null
stubprobe app/shell/probe-layout.js scroll:bound dock:hover look:plFold perf:plFold perf:dockRepaint perf:barFar zz:other </dev/null
stubprobe app/shell/probe-plbar.js bar:wheel bar:gap </dev/null
stubprobe app/shell/probe-presence.js bar:remove </dev/null
echo 'export {};' > app/ui/src/components/PlaylistBar.tsx
echo '// the outside-link rules (probe-sidebar preview:ytLink)' > app/shell/outside-links.js
cat > app/shell/probe-cells.js <<'X'
const { app } = require("electron");
const { listing } = require("./cell-list");
const load = async () => {}, click = async () => {}, check = () => {};
const cell = async (name, fn) => {
  if (listing(name)) return;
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
  app.exit(0);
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
grep -q 'would rebase' <<<"$out" && grep -q 'central files changed: the full UI matrix' <<<"$out" && grep -qx '    probe-matrix.js - -' <<<"$out" && grep -q 'would run: coderabbit review --agent --base lp-player' <<<"$out" \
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
[ $code = 1 ] && grep -q "fail again" <<<"$out" && grep -q "idle × cardApply" <<<"$out" && ok "a cell failing alone stops it, named" || bad "fail alone: exit $code: $out"
[ "$(tip)" = "$base" ] && [ -d "$A" ] && ok "nothing landed on a real matrix failure" || bad "landed despite a real failure"
grep -q -- "--only ^idle × cardApply\\$" "$T/steps" && ok "the failed cell ran alone (--only, anchored)" || bad "rerun args: $(grep -- --only "$T/steps")"

# ---- 4. CodeRabbit findings stop it; --reviewed lands; a flake is named ----
rm -f "$T"/state/matrix-*.ok
MX_CELL="playing × itemVol" CR_FINDINGS=2 land "$A"
[ $code = 4 ] && grep -q "2 finding(s)" <<<"$out" && ok "CodeRabbit findings stop it (exit 4)" || bad "findings: exit $code: $out"
grep -q "passed again" <<<"$out" && grep -q "playing × itemVol" <<<"$out" && ok "a cell passing alone is named a flake and the run goes on" || bad "flake: $out"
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
grep -qF -- 'entry probe-matrix.js - × .*(appear|clip:|card' "$T/steps" && ok "a cell verdict runs the change's cells (the plan's matrix entry)" || bad "changed run: $(grep '^matrix\|^entry' "$T/steps")"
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

# ---- 5c. a change to a probe runs the cells it adds or edits, with the cells a changed file's arm names in that probe,
# all in ONE run with the matrix's (--plan), never the probe whole; a deleted probe runs nothing; a failed cell runs
# again alone through the same probe ----
P=$R/.claude/worktrees/agent-p; mkagent agent-p
sed -i 's/cell("lib:reflow", async () => {}, go);/cell("lib:reflow", async () => { check(2); }, go);/' "$P/app/shell/probe-sidebar.js"
echo '// x' >> "$P/app/shell/outside-links.js"; git -C "$P" rm -q app/shell/probe-hidden.js
commit_in "$P" "Fix The Sidebar Probe's Reflow Cell" app/shell/probe-sidebar.js app/shell/outside-links.js
pbase=$(tip)
land "$P" --skip-review "case 5c" --dry-run
grep -qF 'would run one UI run of these cells, 4 stacks at a time' <<<"$out" && grep -qxF '    probe-sidebar.js 2560x1440 preview:ytLink|lib:reflow' <<<"$out" \
  && ok "a dry run names the run's probe cells (the edited one, the changed file's) on the probe's largest screen" || bad "probe dry run: $out"
PX_CELL="preview:ytLink" PX_ALONE=fail land "$P" --skip-review "case 5c"
[ $code = 1 ] && grep -q "fail again" <<<"$out" && grep -q "preview:ytLink" <<<"$out" && [ "$(tip)" = "$pbase" ] \
  && ok "a probe cell failing alone stops it, named" || bad "probe fail alone: exit $code: $out"
[ "$(grep -c -- '--plan' "$T/steps")" = 1 ] && grep -qxF -- 'entry probe-sidebar.js 2560x1440 preview:ytLink|lib:reflow' "$T/steps" \
  && ok "an edited probe runs only its selected cells, in one run (--plan --jobs 4)" || bad "probe run: $(grep '^matrix\|^entry' "$T/steps")"
! grep -qE -- '^matrix --probe probe-sidebar.js( \[screen [0-9x]+\])?$|^entry probe-sidebar.js [^ ]+ -$' "$T/steps" \
  && ok "no whole-probe run of the edited probe" || bad "a whole-probe run: $(grep '^matrix\|^entry' "$T/steps")"
grep -q -- '^matrix --jobs 4 --plan ' "$T/steps" && ok "the day's run takes 4 stacks" || bad "jobs: $(grep '^matrix' "$T/steps")"
grep -qF -- '--probe probe-sidebar.js --only ^(lib:reflow|preview:ytLink)$ [screen 2560x1440]' "$T/steps" \
  && ok "its failed cell ran again in the same probe, after the cell the change edits, which also ran before it (--probe, --only anchored)" \
  || bad "probe rerun args: $(grep -- --only "$T/steps")"
! grep -q -- 'probe-hidden' "$T/steps" && ok "a deleted probe isn't run" || bad "the deleted probe ran: $(grep probe-hidden "$T/steps")"
PX_CELL="preview:ytLink" land "$P" --skip-review "case 5c" --jobs 2
[ $code = 0 ] && grep -q "passed again" <<<"$out" && ! grep -q "covers nothing" <<<"$out" && grep -q -- '^matrix --jobs 2 --plan ' "$T/steps" \
  && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Fix The Sidebar Probe's Reflow Cell" ] \
  && ok "a probe cell passing alone is a flake: the probe-only change lands (--jobs 2 taken)" || bad "probe flake: exit $code: $out"

# a probe the branch adds runs every cell (all of them are new), and one naming no screen runs on the default one
N=$R/.claude/worktrees/agent-n; mkagent agent-n
echo '// a new probe' > "$N/app/shell/probe-new.js"; commit_in "$N" "Add A Probe" app/shell/probe-new.js
land "$N" --skip-review "case 5c"
[ $code = 0 ] && grep -qx -- 'entry probe-new.js - -' "$T/steps" && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Add A Probe" ] \
  && ok "a new probe that names no screen runs whole on the default one and lands" || bad "new probe: exit $code: $out / $(grep '^matrix\|^entry' "$T/steps")"
# a probe judged as a whole (probe-plmenu.js: PROBE_<NAME> PASS, no cells) lands on that line, stops on FAIL
Q=$R/.claude/worktrees/agent-q; mkagent agent-q
printf '// a whole probe\nconsole.log(ok ? "PROBE_PLMENU PASS" : "PROBE_PLMENU FAIL");\n' > "$Q/app/shell/probe-plmenu.js"; commit_in "$Q" "Add A Whole Probe" app/shell/probe-plmenu.js
qbase=$(tip)
PX_WHOLE=FAIL land "$Q" --skip-review "case 5c"
[ $code = 1 ] && [ "$(tip)" = "$qbase" ] && ok "a whole probe's FAIL line stops it" || bad "whole probe FAIL: exit $code: $out"
PX_WHOLE=PASS land "$Q" --skip-review "case 5c"
[ $code = 0 ] && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Add A Whole Probe" ] && ok "a whole probe's PASS line lands it" || bad "whole probe PASS: exit $code: $out"
# an edit to a probe with no cell function (its one PROBE_<NAME> line is its one cell) runs it
Q2=$R/.claude/worktrees/agent-q2; mkagent agent-q2
echo 'console.log("checked");' >> "$Q2/app/shell/probe-plmenu.js"; commit_in "$Q2" "Check More In The Whole Probe" app/shell/probe-plmenu.js
PX_WHOLE=PASS land "$Q2" --skip-review "case 5c"
[ $code = 0 ] && grep -qx -- 'entry probe-plmenu.js - -' "$T/steps" && ok "an edit to a probe judged as a whole runs it" || bad "edited whole probe: exit $code: $(grep '^matrix\|^entry' "$T/steps") / $out"
# a probe entry whose cells matched none passed nothing; a run that fails outside its entries is no pass either
Z=$R/.claude/worktrees/agent-z; mkagent agent-z
sed -i 's/check(2);/check(3);/' "$Z/app/shell/probe-sidebar.js"; commit_in "$Z" "Tune The Reflow Cell" app/shell/probe-sidebar.js
zbase=$(tip)
PX_NOCELL=1 land "$Z" --skip-review "case 5c"
[ $code = 1 ] && grep -qE "matched none|no PASS for lib:reflow" <<<"$out" && [ "$(tip)" = "$zbase" ] \
  && ok "a probe entry that ran no cell stops it (proved nothing)" || bad "no cell ran: exit $code: $out"
STUB_PLAN_RC=1 land "$Z" --skip-review "case 5c"
[ $code = 1 ] && grep -q "failed outside" <<<"$out" && [ "$(tip)" = "$zbase" ] \
  && ok "a UI run that fails with every entry passing stops it" || bad "run failed outside its entries: exit $code: $out"
land "$Z" --skip-review "case 5c"
[ $code = 0 ] && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Tune The Reflow Cell" ] && ok "the same change lands on a clean run" || bad "Z: exit $code: $out"
# a diagnostic prints no PASS / FAIL to judge: never run as a probe
[ -z "$(cd "$R" && echo '// x' > app/shell/probe-lag.js && bash scripts/matrix-cells-for.sh --probe-cells 2>/dev/null)" ] \
  && ok "a diagnostic probe (no PASS / FAIL) isn't selected" || bad "a diagnostic probe was selected"
rm "$R/app/shell/probe-lag.js"
# a file another probe guards (the app logo's: probe-logo.js) names that probe for --probe-cells, though the change edits no
# probe file (its own repo: no commit here moves the landing cases' lp-player)
M=$T/mcf; mkdir -p "$M/scripts" "$M/app/shell" "$M/app/ui/src"
cp "$ROOT/scripts/matrix-cells-for.sh" "$M/scripts/"; echo '// logo' > "$M/app/shell/probe-logo.js"; echo 'export {};' > "$M/app/ui/src/themeLight.ts"
git -C "$M" init -q; git -C "$M" add scripts app; git -C "$M" -c user.name=t -c user.email=t@t.invalid commit -qm base
echo '// x' >> "$M/app/ui/src/themeLight.ts"
o=$(cd "$M" && bash scripts/matrix-cells-for.sh --probe-cells 2>/dev/null)
[ "$o" = "$(printf 'probe-logo.js\tlogo:topbar|logo:about|logo:welcome|logo:theme|logo:glow|logo:bgLive|logo:crisp')" ] && ok "a file its own probe guards (themeLight.ts) selects that probe's cells" || bad "themeLight.ts selected: '$o' (want the logo cells)"

# a file only another probe covers (Welcome.tsx, ImportDialog.tsx, the item files' watcher …) selects that probe: whole when
# its arm names no cells, else only the named ones (<file><TAB><regex>, the cells of every arm joined); the diagnostics never
M2=$T/mcf2; mkdir -p "$M2/scripts" "$M2/app/shell" "$M2/app/ui/src/components" "$M2/src/backend/Web"
cp "$ROOT/scripts/matrix-cells-for.sh" "$M2/scripts/"
for f in firstrun logo import layout sidebar preview look; do echo "// $f" > "$M2/app/shell/probe-$f.js"; done
echo 'export {};' > "$M2/app/ui/src/components/Welcome.tsx"; echo 'export {};' > "$M2/app/ui/src/components/ImportDialog.tsx"
echo 'class W {}' > "$M2/src/backend/Web/ItemFilesWatch.cs"
git -C "$M2" init -q; git -C "$M2" add scripts app src; git -C "$M2" -c user.name=t -c user.email=t@t.invalid commit -qm base
probes_of() { (cd "$M2" && bash scripts/matrix-cells-for.sh --probe-cells 2>/dev/null | tr '\t' '~' | tr '\n' ' '); }
echo '// x' >> "$M2/app/ui/src/components/Welcome.tsx"
o=$(probes_of)
[ "$o" = "probe-firstrun.js~welcome:|tip:again probe-logo.js~logo:welcome " ] && ok "Welcome.tsx selects the first-run cells of its own and the logo's welcome cell (--only)" || bad "Welcome.tsx selected: '$o'"
echo '// x' >> "$M2/src/backend/Web/ItemFilesWatch.cs"
o=$(probes_of)
[ "$o" = "probe-firstrun.js~welcome:|tip:again probe-logo.js~logo:welcome probe-sidebar.js~lib:thumbFollows " ] && ok "an arm that names cells selects only them (--only)" || bad "ItemFilesWatch.cs selected: '$o'"
echo '// x' >> "$M2/app/ui/src/components/ImportDialog.tsx"
o=$(probes_of)
[ "$o" = "probe-firstrun.js~welcome:|tip:again probe-import.js~import:button|import:files|import:drop|import:cancel probe-layout.js~resize:library:800x600|resize:library:1400x900 probe-logo.js~logo:welcome probe-sidebar.js~lib:sceneFile:pick|lib:thumbFollows " ] \
  && ok "one probe's cells from several arms are joined" || bad "ImportDialog.tsx selected: '$o'"
# a probe one arm wants whole stays whole when another arm names cells of it
echo '// libops' > "$M2/app/shell/probe-libops.js"; echo 'class L {}' > "$M2/src/backend/Web/LibraryOps.cs"; echo 'class F {}' > "$M2/src/backend/Web/LibraryFactsOps.cs"
git -C "$M2" add app src; git -C "$M2" -c user.name=t -c user.email=t@t.invalid commit -qm more
echo '// x' >> "$M2/src/backend/Web/LibraryFactsOps.cs"; o=$(probes_of)
[ "$o" = "probe-libops.js~libops:combined|libops:single " ] || bad "LibraryFactsOps.cs selected: '$o'"
echo '// x' >> "$M2/src/backend/Web/LibraryOps.cs"; o=$(probes_of)
[ "$o" = "probe-libops.js " ] && ok "a probe one arm wants whole stays whole beside another arm's cells" || bad "libops: '$o'"
# the same with the other direction of a changed pair: ContextMenu.tsx names probe-hidden.js's `same:` and `unsub:` cells (and the steam probe's),
# HiddenItems.cs wants it whole; together the hidden probe is named alone, with no selector, the steam probe keeps its cells
mkdir -p "$M2/src/backend/Helpers"; echo '// hidden' > "$M2/app/shell/probe-hidden.js"; echo '// steam' > "$M2/app/shell/probe-steam.js"
echo 'export {};' > "$M2/app/ui/src/components/ContextMenu.tsx"; echo 'class H {}' > "$M2/src/backend/Helpers/HiddenItems.cs"
git -C "$M2" add app src; git -C "$M2" -c user.name=t -c user.email=t@t.invalid commit -qm hidden
echo '// x' >> "$M2/app/ui/src/components/ContextMenu.tsx"; o=$(probes_of)
steamre='probe-steam.js~steam:sub:keepMenu|side:unsub:|side:resub|side:oneOff:menu|steam:subMerge:labels'
[ "$o" = "probe-hidden.js~same:|unsub:(undo|failed) $steamre " ] || bad "ContextMenu.tsx selected: '$o'"
echo '// x' >> "$M2/src/backend/Helpers/HiddenItems.cs"; o=$(probes_of)
[ "$o" = "probe-hidden.js $steamre " ] && ok "a probe wanted whole by one changed file and by cells by another is named whole, the other probes keep their cells" || bad "hidden: '$o'"
# the landing runs them: a branch that changes only Welcome.tsx and the item files' watcher runs the first-run and logo
# probes' named cells and the sidebar probe's named cell, and no matrix cell
W=$R/.claude/worktrees/agent-w; mkagent agent-w
mkdir -p "$W/src/backend/Web"; echo 'export {};' > "$W/app/ui/src/components/Welcome.tsx"; echo 'class W {}' > "$W/src/backend/Web/ItemFilesWatch.cs"
commit_in "$W" "Reword The Welcome Page" app/ui/src/components/Welcome.tsx src/backend/Web/ItemFilesWatch.cs
land "$W" --skip-review "case 5c: probe-only files"
[ $code = 0 ] && grep -qx -- 'entry probe-firstrun.js - welcome:|tip:again' "$T/steps" && grep -qx -- 'entry probe-logo.js - logo:welcome' "$T/steps" \
  && grep -qx -- 'entry probe-sidebar.js 2560x1440 lib:thumbFollows' "$T/steps" && [ "$(grep -c '^entry' "$T/steps")" = 3 ] && [ "$(grep -c '^matrix' "$T/steps")" = 1 ] \
  && ok "a branch changing only files another probe covers runs that probe's named cells, all in one run" \
  || bad "probe-only files: exit $code: $out / $(grep '^matrix\|^entry' "$T/steps")"

# a file that has matrix cells and also names other probes (Settings.tsx, PlaylistBar.tsx, index.css …) selects both: its cells in
# the verdict, the other probes in --probe-cells (whole, or the cells its arm names)
M3=$T/mcf3; mkdir -p "$M3/scripts" "$M3/app/shell" "$M3/app/ui/src/components" "$M3/app/ui/src/views"
cp "$ROOT/scripts/matrix-cells-for.sh" "$M3/scripts/"
for f in settings cardpreview layout plbar presence; do echo "// $f" > "$M3/app/shell/probe-$f.js"; done
echo 'export {};' > "$M3/app/ui/src/views/Settings.tsx"; echo 'export {};' > "$M3/app/ui/src/components/PlaylistBar.tsx"
git -C "$M3" init -q; git -C "$M3" add scripts app; git -C "$M3" -c user.name=t -c user.email=t@t.invalid commit -qm base
echo '// x' >> "$M3/app/ui/src/views/Settings.tsx"
o=$(cd "$M3" && bash scripts/matrix-cells-for.sh --probe-cells 2>/dev/null | tr '\t' '~' | tr '\n' ' '); v=$(cd "$M3" && bash scripts/matrix-cells-for.sh 2>/dev/null)
[ "$o" = "probe-cardpreview.js~cardpv:present|cardpv:size|cardpv:shape|cardpv:preset probe-settings.js~levels:|hint:transition|loudness:|vram:capMax|settings:sceneFps|text:wrapHint " ] && [[ "$v" == "× .*("* ]] \
  && ok "Settings.tsx selects its matrix cells and its own cells of the card preview and settings probes" || bad "Settings.tsx selected: '$o' / '$v'"
git -C "$M3" checkout -q -- app
echo '// x' >> "$M3/app/ui/src/components/PlaylistBar.tsx"
o=$(cd "$M3" && bash scripts/matrix-cells-for.sh --probe-cells 2>/dev/null | tr '\t' '~' | tr '\n' ' ')
[ "$o" = "probe-layout.js~scroll:bound|dock:hover|look:plFold|perf:plFold|perf:dockRepaint|perf:barFar\$ probe-plbar.js~bar:wheel|bar:gap probe-presence.js~bar:remove " ] \
  && ok "PlaylistBar.tsx selects the other probes' named cells only" || bad "PlaylistBar.tsx selected: '$o'"
# --probes keeps its older contract, a probe file a line: the land-agent.sh that lands a change is the one already on the
# branch, which runs `for p in $(… --probes …)` as `--probe "$p"`, so a cell there was started as an app (app/shell/lib:preset)
o=$(cd "$M3" && bash scripts/matrix-cells-for.sh --probes 2>/dev/null); words=""
for p in $o; do [ -f "$M3/app/shell/$p" ] || words+=" $p"; done
[ "$(tr '\n' ' ' <<<"$o")" = "probe-layout.js probe-plbar.js probe-presence.js " ] && [ -z "$words" ] \
  && ok "--probes names probe files only, each word a probe an older land-agent.sh can run" || bad "--probes for an older land-agent.sh: '$o' (not probes:$words)"

# no arm makes a landing run more than 20 cells of other probes (a whole probe counts all of its cells): by day a change
# runs its own controls, the rest is the nightly run's. Counted from each probe's own cell list (scripts/arm-cell-counts.py runs
# app/shell/list-cells.js on it: the probe's setup against stubs, each cell function returning its name instead of running);
# also fails a `runs` regex that matches no cell, and a probe that can't list its cells (never a guessed count).
# First the counter on stub probes shaped like the real ones (an electron `app`, the `cell` function with the listing line, the
# cells in loops over literal lists): a template counts every value of its loop (3 sizes bound as one pair, 3 modes, a ternary's
# 2, the 2 calls of the helper it sits in), and a regex is matched against the concrete names
bodyprobe() {   # $1 = file, stdin = the body of its whenReady callback
  { cat <<'X'
const { app } = require("electron");
const { listing } = require("./cell-list");
const cell = async (name, fn) => { if (listing(name)) return; await fn(); };
app.whenReady().then(async () => {
X
    cat; echo "  app.exit(0);"; echo "});"; } > "$1"
}
mkcount() {   # $1 = a fixture root: the lister's cell function helper beside its probes
  mkdir -p "$1/scripts" "$1/app/shell"; cp "$ROOT/app/shell/cell-list.js" "$1/app/shell/"
}
C=$T/count; mkcount "$C"
bodyprobe "$C/app/shell/probe-fx.js" <<'X'
const SIZES = [[800, 600], [1100, 700], [1400, 900]];
async function hold(name) { await cell(`hold:${name}`, async () => {}); }
for (const [w, h] of SIZES) { await cell(`resize:a:${w}x${h}`, async () => {}); await cell(`resize:b:${w}x${h}`, async () => {}); }
for (const mode of ["on", "off", "reduced"]) { await cell(`mode:${mode}`, async () => {}); }
for (const motion of [true, false]) { await cell(`pair${motion ? "" : "Off"}`, async () => {}); }
await hold("x"); await hold("y"); await cell("plain", async () => {});
X
cat > "$C/scripts/matrix-cells-for.sh" <<'X'
case "$f" in
  a) runs probe-fx.js ;;
  b) runs probe-fx.js resize: ;;
  c) runs probe-fx.js 'resize:a:1100x700|plain' ;;
  d) runs probe-fx.js 'mode:|hold:' ;;
  e) runs probe-fx.js '^hold:x$' ;;
  esac
X
o=$(python3 -I "$ROOT/scripts/arm-cell-counts.py" "$C" 2>&1 | awk -F'\t' '{ printf "%s:%s ", $3, $1 }')
[ "$o" = "a:14 b:6 d:5 c:2 e:1 " ] && ok "the arm counter counts every cell a probe's own list names" || bad "arm counter on the fixture: '$o' (want a:14 b:6 d:5 c:2 e:1)"
o=$(python3 -I "$ROOT/scripts/arm-cell-counts.py" --check 20 "$C" 2>&1) && ok "a helper's literal arguments are its cells' names" || bad "fixture --check: $o"
# the cap: 21 cells under one regex are over it; a regex that names no cell fails, naming the arm
C2=$T/count2; mkcount "$C2"
bodyprobe "$C2/app/shell/probe-fy.js" <<'X'
for (const k of ([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20])) { await cell(`big:${k}`, async () => {}); }
await cell("small", async () => {});
X
cat > "$C2/scripts/matrix-cells-for.sh" <<'X'
case "$f" in
  big) runs probe-fy.js 'big:' ;;
  none) runs probe-fy.js 'nomatch:' ;;
  ok) runs probe-fy.js small ;;
  esac
X
o=$(python3 -I "$ROOT/scripts/arm-cell-counts.py" --check 20 "$C2" 2>&1); rc=$?
[ $rc = 1 ] && grep -q 'big: 21 cells of other probes (fy=21)' <<<"$o" && grep -q "none: probe-fy.js 'nomatch:' matches no cell" <<<"$o" && ! grep -q '^ok:' <<<"$o" \
  && ok "an arm over the cap and a regex matching no cell fail the check, naming the arm" || bad "fixture 2 --check: rc=$rc: $o"
# fail closed: a probe whose setup fails, one that makes cells in a loop over what only a running stack answers (listed once, not
# as often as they run), one that never ends and a file that isn't there can't list: every arm selecting from them fails naming the
# probe, and the whole-probe arm too; one probe listing fine beside them stays clean
C3=$T/count3; mkcount "$C3"
cat > "$C3/app/shell/probe-throws.js" <<'X'
const { app } = require("electron");
const { listing } = require("./cell-list");
const cell = async (name, fn) => { if (listing(name)) return; await fn(); };
const results = [];
app.whenReady().then(async () => {
  try { throw new Error("no sources"); await cell("late", async () => {}); } catch (e) { results.push({ name: "setup", v: [e.message] }); console.log(`ERROR setup: ${e.message}`); }
  app.exit(results.length ? 1 : 0);
});
X
bodyprobe "$C3/app/shell/probe-loops.js" <<'X'
const r = await fetch("http://127.0.0.1:1/items");
for (const it of await r.json()) { await cell(`row:${it.id}`, async () => {}); }
X
cat > "$C3/app/shell/probe-hangs.js" <<'X'
const { app } = require("electron");
app.whenReady().then(() => { setInterval(() => {}, 1000); });
X
bodyprobe "$C3/app/shell/probe-fine.js" <<'X'
await cell("fine:a", async () => {}); await cell("fine:b", async () => {});
X
cat > "$C3/scripts/matrix-cells-for.sh" <<'X'
case "$f" in
  narrow) runs probe-throws.js 'late' ;;
  whole) runs probe-loops.js ;;
  hang) runs probe-hangs.js ;;
  gone) runs probe-nope.js ;;
  fine) runs probe-fine.js ;;
  esac
X
o=$(LIASCAPE_LIST_CELLS_TIMEOUT=2 python3 -I "$ROOT/scripts/arm-cell-counts.py" --check 20 "$C3" 2>&1); rc=$?
[ $rc = 1 ] && for p in narrow:probe-throws.js whole:probe-loops.js hang:probe-hangs.js gone:probe-nope.js; do grep -q "^${p%%:*}: ${p##*:} can't list its cells" <<<"$o" || rc=9; done
[ $rc = 1 ] && ! grep -q '^fine:' <<<"$o" && grep -q 'no sources' <<<"$o" && grep -q '"row:' <<<"$o" \
  && ok "a probe that can't list its cells fails every arm selecting from it, naming it and why" || bad "fixture 3 --check: rc=$rc: $o"
# a `runs` call is read the way the shell reads it: a quoted file name and regex count (a 21-cell selection written with quotes
# is over the cap), and syntax the counter can't resolve (a variable, a substitution, a third argument) fails closed
C6=$T/count6; mkcount "$C6"
bodyprobe "$C6/app/shell/probe-fy.js" <<'X'
for (const k of ([0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20])) { await cell(`big:${k}`, async () => {}); }
await cell("small", async () => {});
X
cat > "$C6/scripts/matrix-cells-for.sh" <<'X'
case "$f" in
  q1) add "x" "y"; runs "probe-fy.js" 'big:' ;;
  q2) runs probe-fy.js "$SEL" ;;
  q3) runs 'probe-fy.js' small extra ;;
  q4) runs probe-fy.js "$(echo big:)" ;;
  q5) runs probe-fy.js small ;;
  esac
X
o=$(python3 -I "$ROOT/scripts/arm-cell-counts.py" --check 20 "$C6" 2>&1); rc=$?
good=1; [ $rc = 1 ] || good=0; grep -q 'q1: 21 cells of other probes (fy=21)' <<<"$o" || good=0
for a in q2 q3 q4; do grep -q "^$a: .*can't be read as a .runs. call" <<<"$o" || good=0; done; ! grep -q '^q5' <<<"$o" || good=0
[ $good = 1 ] && ok "a quoted runs call is counted and one with syntax the counter can't read fails the check, naming the arm" || bad "fixture 6 --check: rc=$rc: $o"
# without --check the counts still fail where a list is missing, rather than print a short number
o=$(python3 -I "$ROOT/scripts/arm-cell-counts.py" "$C3" 2>&1 >/dev/null); rc=$?
[ $rc != 0 ] && grep -q "can't list its cells" <<<"$o" && ok "the counts without --check fail on a probe that can't list" || bad "fixture 3 counts: rc=$rc: $o"
# no arm names a diagnostic or the nightly-only probe-look.js (a run of one would pass nothing), however the `runs` call is
# written: after `;` or `&&`, with the file quoted, or as the unhyphenated probe.js
C7=$T/count7; mkcount "$C7"; bodyprobe "$C7/app/shell/probe-dbg.js" <<'X'
await cell("dbg:a", async () => {});
X
cat > "$C7/scripts/matrix-cells-for.sh" <<'X'
case "$f" in
  d1) add "x" "y"; runs probe-dbg.js ;;
  d2) echo y && runs "probe-look.js" 'a' ;;
  d3) add x y; runs probe.js ;;
  d4) true; runs probe-lag2.js x ;;
  d5) runs 'probe-round2.js' ;;
  esac
X
o=$(python3 -I "$ROOT/scripts/arm-cell-counts.py" --check 20 "$C7" 2>&1); rc=$?
good=1; [ $rc = 1 ] || good=0; for a in d1 d2 d3 d4 d5; do grep -q "^$a: .* diagnostic or probe-look.js" <<<"$o" || good=0; done
[ $good = 1 ] && ok "an arm naming a diagnostic or probe-look.js fails the check however its runs call is written" || bad "fixture 7 --check: rc=$rc: $o"
! grep -qE '^ *runs probe-(dbg|interact|lag2?|parity|polish|preview|round2|look)\.js|; runs probe-(dbg|interact|lag2?|parity|polish|preview|round2|look)\.js' "$ROOT/scripts/matrix-cells-for.sh" \
  && ok "no arm of the real table names a diagnostic or probe-look.js" || bad "an arm names a diagnostic or probe-look.js"

# the real probes: listed without a display, a backend or a window, each name on one line, in seconds; the arms the landing runs
# on a PlaylistBar.tsx edit select the cells their regexes name
t0=$SECONDS
o=$(cd "$ROOT/app/shell" && env -u DISPLAY node list-cells.js probe-plbar.js 2>&1); rc=$?
[ $rc = 0 ] && node -e 'const l = JSON.parse(process.argv[1]); process.exit(l.includes("bar:wheel") && l.includes("bar:gap") && l.length > 5 ? 0 : 1)' "$o" && [ $((SECONDS - t0)) -lt 20 ] \
  && ok "list-cells.js lists the real probe-plbar.js's cells (bar:wheel, bar:gap) with no display" || bad "list-cells.js on probe-plbar.js: rc=$rc: ${o:0:300}"
M4=$T/count4; mkcount "$M4"; cp "$ROOT"/app/shell/*.js "$M4/app/shell/"
cat > "$M4/scripts/matrix-cells-for.sh" <<'X'
case "$f" in
  bar) runs probe-layout.js 'scroll:bound|dock:hover|look:plFold|perf:plFold|perf:dockRepaint|perf:barFar$'; runs probe-plbar.js 'bar:wheel|bar:gap'; runs probe-presence.js 'bar:remove' ;;
  esac
X
o=$(python3 -I "$ROOT/scripts/arm-cell-counts.py" "$M4" 2>&1 | awk -F'\t' '{ printf "%s %s", $1, $2 }')
[ "$o" = "15 layout=9 plbar=4 presence=2" ] && ok "the PlaylistBar.tsx arm counts the real probes' lists: 9 + 4 + 2" || bad "PlaylistBar.tsx arm on the real probes: '$o' (want 15 layout=9 plbar=4 presence=2)"
# five arms have a cap of their own, a little over what they run now: the hidden cards' and the background operations' probes run
# whole for the file they guard, the item sidebar's cells sit in five probes and the playlist bar's edits in three, and the screen
# carousel is most of what probe-screens tests
o=$(python3 -I "$ROOT/scripts/arm-cell-counts.py" --check 20 --allow src/backend/Helpers/HiddenItems.cs=34 \
    --allow src/backend/Web/LibraryOps.cs=26 --allow app/ui/src/components/ItemSide.tsx=23 --allow app/ui/src/store/playlistBar.ts=24 \
    --allow app/ui/src/components/ScreenCarousel.tsx=23 "$ROOT" 2>&1) \
  && ok "no arm of matrix-cells-for.sh runs more than 20 cells of other probes (five: their own cap), each named cell exists" || bad "arms over the cap: $o"

# the landing runs both: the --changed cells and each other probe's cells
G2=$R/.claude/worktrees/agent-g2; mkagent agent-g2
echo 'export const bar = 2;' > "$G2/app/ui/src/components/PlaylistBar.tsx"; commit_in "$G2" "Reshape The Playlist Bar" app/ui/src/components/PlaylistBar.tsx
g2base=$(tip)
land "$G2" --skip-review "case 5c: cells and probes"
[ $code = 0 ] && grep -q -- '^entry probe-matrix.js - × ' "$T/steps" \
  && grep -qx -- 'entry probe-plbar.js - bar:wheel|bar:gap' "$T/steps" && grep -qx -- 'entry probe-presence.js - bar:remove' "$T/steps" \
  && grep -qxF -- 'entry probe-layout.js - scroll:bound|dock:hover|look:plFold|perf:plFold|perf:dockRepaint|perf:barFar$' "$T/steps" && [ "$(grep -c '^entry' "$T/steps")" = 4 ] \
  && [ "$(grep -c '^matrix' "$T/steps")" = 1 ] && ok "a branch changing a file with matrix cells and other probes' cells runs both, in one run" \
  || bad "cells and probes: exit $code: $out / $(grep '^matrix\|^entry' "$T/steps")"

# the stamp of a passed probe run names the cells it was asked for as well as the head: a stamp of a whole run (or of the flat
# <head>.<probe> name) is no pass of its named cells, and a stamp of the named cells stands for them
selkey() { printf '%s' "$1" | sha1sum | cut -c1-10; }
K1=$R/.claude/worktrees/agent-k1; mkagent agent-k1
echo '// k1' >> "$K1/app/ui/src/components/PlaylistBar.tsx"; commit_in "$K1" "Nudge The Playlist Bar" app/ui/src/components/PlaylistBar.tsx
k1=$(git -C "$K1" rev-parse HEAD); mkdir -p "$T/state"
: > "$T/state/matrix-$k1.probe-plbar.js.ok"; : > "$T/state/matrix-$k1.probe-plbar.js.$(selkey '--probe probe-plbar.js').ok"
land "$K1" --skip-review "case 5c: stamps of another selection"
[ $code = 0 ] && grep -qx -- 'entry probe-plbar.js - bar:wheel|bar:gap' "$T/steps" \
  && ok "a passed stamp of the whole probe or without its cells doesn't stand for the probe's named cells" || bad "k1: exit $code: $out / $(grep '^matrix\|^entry' "$T/steps")"
K2=$R/.claude/worktrees/agent-k2; mkagent agent-k2
echo '// k2' >> "$K2/app/ui/src/components/PlaylistBar.tsx"; commit_in "$K2" "Settle The Playlist Bar" app/ui/src/components/PlaylistBar.tsx
k2=$(git -C "$K2" rev-parse HEAD)
: > "$T/state/matrix-$k2.probe-plbar.js.$(selkey '--probe probe-plbar.js --only bar:wheel|bar:gap').ok"
land "$K2" --skip-review "case 5c: a stamp of the same selection"
[ $code = 0 ] && ! grep -q -- 'probe-plbar.js' "$T/steps" && grep -qx -- 'entry probe-presence.js - bar:remove' "$T/steps" && grep -q 'probe-plbar.js already passed' <<<"$out" \
  && ok "a passed stamp of the same head and the same cells stands for that probe run" || bad "k2: exit $code: $out / $(grep '^matrix\|^entry' "$T/steps")"
# a probe that exits 0 after the first of its selected cells passed no cell after it: each cell the regex names must print its PASS
K3=$R/.claude/worktrees/agent-k3; mkagent agent-k3
echo '// k3' >> "$K3/app/ui/src/components/PlaylistBar.tsx"; commit_in "$K3" "Steady The Playlist Bar" app/ui/src/components/PlaylistBar.tsx
PX_FIRSTONLY=1 land "$K3" --skip-review "case 5c: only the first cell ran"
[ $code != 0 ] && grep -q 'dock:hover' <<<"$out" && grep -q 'no PASS' <<<"$out" && ! grep -q '^coderabbit' "$T/steps" \
  && ok "a selected probe run that passed only some of its cells stops the landing, naming the missing ones" || bad "k3: exit $code: $out"

# ---- 5d. --skip-matrix skips only the full run: an edited probe's cells and a verdict's changed cells still run ----
S=$R/.claude/worktrees/agent-s; mkagent agent-s
sed -i 's/cell("lib:strip", async () => {}, go);/cell("lib:strip", async () => { check(2); }, go);/' "$S/app/shell/probe-sidebar.js"
echo 'export const Card = 3;' > "$S/app/ui/src/components/CardPreview.tsx"
commit_in "$S" "Tighten The Card Preview" app/shell/probe-sidebar.js app/ui/src/components/CardPreview.tsx
land "$S" --skip-review "case 5d" --skip-matrix "nightly run"
grep -qxF -- 'entry probe-sidebar.js 2560x1440 lib:strip' "$T/steps" && ok "--skip-matrix still runs an edited probe's cells" \
  || bad "--skip-matrix probe: $(grep '^matrix\|^entry' "$T/steps")"
grep -qF -- 'entry probe-matrix.js - × .*(appear|clip:|card' "$T/steps" && [ "$(grep -c -- '--plan' "$T/steps")" = 1 ] \
  && ok "--skip-matrix still runs a verdict's changed cells, in the same run" || bad "--skip-matrix changed cells: $(grep '^matrix\|^entry' "$T/steps")"
[ $code = 0 ] && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Tighten The Card Preview" ] && ok "the changed-cells change lands under --skip-matrix" \
  || bad "--skip-matrix changed: exit $code: $out"
U=$R/.claude/worktrees/agent-u; mkagent agent-u
echo 'export const store = 4;' > "$U/app/ui/src/store.ts"; echo '// another cell' >> "$U/app/shell/probe-new.js"
commit_in "$U" "Change The Store Once More" app/ui/src/store.ts app/shell/probe-new.js
land "$U" --skip-review "case 5d" --skip-matrix "nightly run"
[ -z "$(grep '^matrix\|^entry' "$T/steps")" ] && grep -q "no full UI matrix (--skip-matrix): nightly run" <<<"$out" \
  && ok "--skip-matrix skips a FULL verdict's run, said with its reason; a probe edit no cell holds runs nothing" \
  || bad "--skip-matrix full: $(grep '^matrix\|^entry' "$T/steps") / $out"
[ $code = 0 ] && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Change The Store Once More" ] && ok "the full-verdict change lands under --skip-matrix" \
  || bad "--skip-matrix full landing: exit $code: $out"

# a failed cell passes alone, but another cell the probe was asked for never ran: the rerun of the failed one stands for it only
K4=$R/.claude/worktrees/agent-k4; mkagent agent-k4
echo '// k4' >> "$K4/app/ui/src/components/PlaylistBar.tsx"; commit_in "$K4" "Calm The Playlist Bar" app/ui/src/components/PlaylistBar.tsx
k4base=$(tip)
rm -f "$T"/state/matrix-*.ok
PX_FAILFIRST=1 land "$K4" --skip-review "case 5c: a failed cell and a cell that never ran"
[ $code != 0 ] && grep -q 'no PASS for' <<<"$out" && grep -q 'perf:barFar' <<<"$out" && [ "$(tip)" = "$k4base" ] && ! grep -q '^coderabbit' "$T/steps" \
  && ok "a failed cell that passes alone doesn't stand for a selected cell that printed no PASS" || bad "k4: exit $code: $out"

# ---- 5e. a failed cell run again alone: which landings a rerun may stand for ----
E=$R/.claude/worktrees/agent-flakes; mkagent agent-flakes
echo 'export const store = 5;' > "$E/app/ui/src/store.ts"; commit_in "$E" "Change The Store For Flakes" app/ui/src/store.ts
ebase=$(tip); two=$'idle × cardApply\nsingle × next'
# a case that has to stop: no stamp of an earlier one, and a review finding behind the matrix, so one that passes exits 4
stop() { rm -f "$T"/state/matrix-*.ok; CR_FINDINGS=1 land "$@"; }
stays() { [ $code = 1 ] && [ "$(tip)" = "$ebase" ]; }
MX_CELL=$two MX_ALONE_FAIL="single × next" stop "$E"
stays && grep -q "fail again" <<<"$out" && grep -A9 "fail again" <<<"$out" | grep -q "single × next" \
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
tail -n 1 <<<"$out" | grep -q "passed again: idle × cardApply, single × next" && ok "the landing's last line names them" || bad "last line: $(tail -n 1 <<<"$out")"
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
grep -qF -- '--only ^(b:other|a:open)$' "$T/steps" && ok "its rerun runs the cells the change edits first, the one its stack ran before it once (order-dependence)" \
  || bad "rerun order: $(grep -- --only "$T/steps")"
G=$R/.claude/worktrees/agent-cells2; mkagent agent-cells2
sed -i 's/check(2);/check(3);/' "$G/app/shell/probe-cells.js"; commit_in "$G" "Tighten The Other Cell Again" app/shell/probe-cells.js
ebase=$(tip)
PX_CELL="a:open" PX_LEAVES="b:other" stop "$G"
stays && grep -q "fail again" <<<"$out" && ok "a cell that fails after an edited cell's state, rerun after it, stops it" \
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

# ---- 5f. how a probe's cells go over the run's stacks: each cell on exactly one (app/shell/cell-filter.js, by name,
# --only still applied), and never more stacks than an --only has alternatives (scripts/test-ui-matrix.sh) ----
o=$(node -e '
  const f = require(process.argv[1]), names = Array.from({ length: 60 }, (_, i) => `c${i}:x`), seen = new Map();
  for (let i = 0; i < 4; i++) { const t = f({ LIASCAPE_SHARD: `${i}/4`, LIASCAPE_ONLY: "^c[0-4]" });
    for (const n of names) if (t.test(n)) seen.set(n, (seen.get(n) || 0) + 1); }
  const want = names.filter((n) => /^c[0-4]/.test(n));
  const all = f({ LIASCAPE_SHARD: "0/1" }) === null && f({}) === null;
  console.log(want.every((n) => seen.get(n) === 1) && seen.size === want.length && all ? "ok" : JSON.stringify([...seen]));
' "$ROOT/app/shell/cell-filter.js" 2>&1)
[ "$o" = ok ] && ok "cell-filter.js: the shards split the --only's cells, each on one stack; one shard is every cell" || bad "cell-filter.js: $o"
eval "$(sed -n '/^alternatives() {/,/print n }'"'"'; }/p' "$ROOT/scripts/test-ui-matrix.sh")"
[ "$(alternatives 'a|b:c|d' 2>/dev/null)" = 3 ] && [ "$(alternatives '^(a|b)$' 2>/dev/null)" = 1 ] && [ "$(alternatives 'a\|b|[|]' 2>/dev/null)" = 2 ] \
  && ok "test-ui-matrix.sh counts an --only's alternatives (groups, escapes and classes are one)" \
  || bad "alternatives: $(alternatives 'a|b:c|d' 2>&1) $(alternatives '^(a|b)$' 2>&1) $(alternatives 'a\|b|[|]' 2>&1)"
# every probe that picks its cells by --only takes them through cell-filter.js (or says it can't shard), so --probe <file>
# --jobs N spreads its cells over N stacks: one building its own regex from LIASCAPE_ONLY would run every shard's cells on
# each stack
o=$(cd "$ROOT/app/shell" && for f in probe-*.js; do
  [ "$f" = probe-matrix.js ] && continue
  if grep -q 'new RegExp(E.LIASCAPE_ONLY)' "$f"; then echo "$f"
  elif grep -q 'ONLY.test(' "$f" && ! grep -q 'require("./cell-filter")' "$f" && ! grep -q '^// shards: one stack' "$f"; then echo "$f"; fi
done)
[ -z "$o" ] && ok "every probe that picks cells by --only takes them through cell-filter.js" || bad "probes with their own cell regex: $(tr '\n' ' ' <<<"$o")"
# by day a run takes 4 stacks (the SSD that holds / overheats under a sustained 6), the nightly 6; the env or --jobs wins
eval "$(sed -n '/^default_jobs() {/,/^}/p' "$ROOT/scripts/test-ui-matrix.sh")"
o="$(NIGHTLY="" LIASCAPE_MATRIX_JOBS="" default_jobs 2>&1) $(NIGHTLY=1 LIASCAPE_MATRIX_JOBS="" default_jobs 2>&1) $(NIGHTLY=1 LIASCAPE_MATRIX_JOBS=2 default_jobs 2>&1)"
[ "$o" = "4 6 2" ] && ok "test-ui-matrix.sh takes 4 stacks by day, 6 with --nightly, LIASCAPE_MATRIX_JOBS over both" || bad "default jobs (day nightly env): '$o'"
JOBS=4; eval "$(sed -n '/^shards_for() {/,/^}/p' "$ROOT/scripts/test-ui-matrix.sh")"
[ "$(shards_for probe-settings.js "" 2>/dev/null)" = 4 ] && [ "$(shards_for probe-settings.js 'tray|autostart' 2>/dev/null)" = 2 ] \
  && [ "$(shards_for probe-expert.js "" 2>/dev/null)" = 1 ] && [ "$(shards_for probe-matrix.js "" 2>/dev/null)" = 4 ] \
  && ok "test-ui-matrix.sh --probe spreads a probe's cells over --jobs stacks (no more than its --only names; one for a probe with no filter)" \
  || bad "shards_for: settings $(shards_for probe-settings.js "" 2>&1) / $(shards_for probe-settings.js 'tray|autostart' 2>&1), expert $(shards_for probe-expert.js "" 2>&1)"
# probe-filters' Workshop cells (wf:cycle …) act on the column an earlier cell (wf:workshopOnly) opened: split by name they
# ran without it (a landing failed 8 of them), so it stays on one stack whatever its --only names
[ "$(shards_for probe-filters.js "" 2>/dev/null)" = 1 ] && [ "$(shards_for probe-filters.js 'wf:workshopOnly|wf:cycle|wf:post' 2>/dev/null)" = 1 ] \
  && ok "test-ui-matrix.sh keeps probe-filters.js (cells that build on earlier ones) on one stack" \
  || bad "shards_for probe-filters.js: $(shards_for probe-filters.js "" 2>&1) / $(shards_for probe-filters.js 'wf:workshopOnly|wf:cycle|wf:post' 2>&1)"
# test-ui-matrix.sh --changed names the other probes' runs by the cells the landing runs (every cell where the line is a file
# name alone), never a whole edited probe
M5=$T/mcf5; mkdir -p "$M5/scripts" "$M5/app/shell" "$M5/app/ui/src/components"
cp "$ROOT/scripts/matrix-cells-for.sh" "$ROOT/scripts/edited-cells.py" "$M5/scripts/"
for f in probe-sidebar.js probe-filters.js probe-libops.js; do echo '// a probe' > "$M5/app/shell/$f"; done
cat > "$M5/app/shell/probe-select.js" <<'X'
const cell = async (name, fn) => { await fn(); };
await cell("box:a", async () => { check(1); });
await cell("box:b", async () => { check(1); });
X
for f in app/shell/type-icon.js app/ui/src/components/LibraryOpsLine.tsx; do echo '// x' > "$M5/$f"; done
git -C "$M5" init -q; git -C "$M5" add scripts app; git -C "$M5" -c user.name=t -c user.email=t@t.invalid commit -qm base
for f in app/shell/type-icon.js app/ui/src/components/LibraryOpsLine.tsx; do echo '// y' >> "$M5/$f"; done
sed -i '2s/check(1);/check(2);/' "$M5/app/shell/probe-select.js"
o=$(eval "$(sed -n '/^probe_hints() {/,/^}/p' "$ROOT/scripts/test-ui-matrix.sh")"; cd "$M5" && ROOT=$M5 probe_hints "" 2>&1 | sort)
[ "$o" = "== this change needs cells of probe-filters.js too: --probe probe-filters.js --only 'filter:type:icon'
== this change needs cells of probe-select.js too: --probe probe-select.js --only 'box:a'
== this change needs cells of probe-sidebar.js too: --probe probe-sidebar.js --only 'lib:type:icon'
== this change needs every cell of probe-libops.js: --probe probe-libops.js" ] \
  && ok "test-ui-matrix.sh --changed names the probe cells the landing runs (an edited probe's edited cells, an arm's, every cell)" || bad "--changed probe hints: '$o'"

# ---- 5g. a sweep: the branch edits set-up every cell names (a constant each cell passes) in more than 4 probes, or the same lines in
# two or more: under --skip-matrix each swept probe runs its first and last cells (its one cell when it lists one), the
# whole probes are the nightly run's, said in the summary and, once pushed, recorded for the nightly (<state>/sweeps);
# without it every cell runs, in the one run; an ordinary landing (a few probes, their cells edited) keeps its cells ----
sweep_edit() { sed -i "s/^const go = [^;]*;/const go = $2;/" "$1"; }
V=$R/.claude/worktrees/agent-sweep; mkagent agent-sweep
for f in sidebar firstrun logo layout plbar presence; do sweep_edit "$V/app/shell/probe-$f.js" 'Promise.resolve()'; done
commit_in "$V" "Hold Every Probe's Cells" app/shell/probe-{sidebar,firstrun,logo,layout,plbar,presence}.js
land "$V" --skip-review "case 5g" --dry-run
grep -qxF '    probe-logo.js - logo:welcome|zz:other' <<<"$out" && grep -qxF '    probe-plbar.js - bar:gap|bar:wheel' <<<"$out" \
  && grep -q "6 edited probes select every cell (more than 4): all of them in this run" <<<"$out" && ! grep -q '^land-agent: sweep:' <<<"$out" \
  && ok "a sweep without --skip-matrix runs every cell of each swept probe, in the one run, said" || bad "sweep without --skip-matrix: $out"
land "$V" --skip-review "case 5g" --skip-matrix "nightly run"
[ "$(grep -c -- '--plan' "$T/steps")" = 1 ] && [ "$(grep -c '^entry' "$T/steps")" = 6 ] \
  && grep -qxF 'entry probe-sidebar.js 2560x1440 ^(lib:thumbFollows|zz:other)$' "$T/steps" && grep -qxF 'entry probe-firstrun.js - ^(welcome:|zz:other)$' "$T/steps" \
  && grep -qxF 'entry probe-logo.js - ^(logo:welcome|zz:other)$' "$T/steps" && grep -qxF 'entry probe-layout.js - ^(scroll:bound|zz:other)$' "$T/steps" \
  && grep -qxF 'entry probe-plbar.js - ^(bar:wheel|bar:gap)$' "$T/steps" && grep -qxF 'entry probe-presence.js - ^bar:remove$' "$T/steps" \
  && ok "a sweep of more than 4 probes under --skip-matrix runs each one's first and last cells (a one-cell probe its one), in one run" \
  || bad "sweep entries: $(grep '^matrix\|^entry' "$T/steps")"
grep -q "whole probes are the nightly run's (--skip-matrix: nightly run)" <<<"$out" && [ $code = 0 ] \
  && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Hold Every Probe's Cells" ] \
  && ok "the sweep lands, its whole probes left to the nightly run, said" || bad "sweep landing: exit $code: $out"
[ "$(tail -n 1 <<<"$out")" = "land-agent: sweep: 6 probes left to the nightly: probe-firstrun.js, probe-layout.js, probe-logo.js, probe-plbar.js, probe-presence.js, probe-sidebar.js" ] \
  && ok "the landing's summary names the probes it left to the nightly" || bad "sweep summary: $(tail -n 3 <<<"$out")"
[ ! -e "$T/state/sweeps" ] && grep -q "not recorded for the nightly: not pushed (LAND_NO_PUSH)" <<<"$out" \
  && ok "a sweep landed without a push is not recorded for the nightly, said" || bad "unpushed sweep recorded: $(cat "$T/state/sweeps" 2>&1) / $out"
# the same lines in two probes (a line every probe shares) are a sweep too; pushed (to a bare repo of the test's), the
# landing records its commit, the date and the probes in <state>/sweeps for the nightly run
V2=$R/.claude/worktrees/agent-sweep2; mkagent agent-sweep2
for f in firstrun logo; do sweep_edit "$V2/app/shell/probe-$f.js" 'undefined'; done
commit_in "$V2" "Hold Two Probes' Cells" app/shell/probe-firstrun.js app/shell/probe-logo.js
git init -q --bare "$T/origin.git"; git -C "$R" remote add origin "$T/origin.git"
LAND_NO_PUSH='' land "$V2" --skip-review "case 5g" --skip-matrix "nightly run"
git -C "$R" remote remove origin
[ $code = 0 ] && [ "$(grep -c '^entry' "$T/steps")" = 2 ] && grep -qxF 'entry probe-firstrun.js - ^(welcome:|zz:other)$' "$T/steps" \
  && grep -qxF 'entry probe-logo.js - ^(logo:welcome|zz:other)$' "$T/steps" && grep -q "(the same lines in each:" <<<"$out" \
  && ok "the same runner line in two probes is a sweep: each runs its first and last cells" || bad "shared-line sweep: exit $code: $(grep '^entry' "$T/steps") / $out"
v2tip=$(tip)
[ "$(git -C "$T/origin.git" rev-parse lp-player 2>/dev/null)" = "$v2tip" ] && [ "$(wc -l < "$T/state/sweeps" 2>/dev/null)" = 1 ] \
  && grep -qxE "$v2tip	[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9:]{8}Z	probe-firstrun.js,probe-logo.js" "$T/state/sweeps" \
  && ok "a pushed sweep is recorded for the nightly: the landed commit, the date, the probes" || bad "sweep record: $(cat "$T/state/sweeps" 2>&1) / $out"
# a push that fails (an unreachable remote) is retried, each failure named, and the landing says the branch moved but is
# not pushed, with the command that finishes it
V2b=$R/.claude/worktrees/agent-nopush; mkagent agent-nopush
echo "x" > "$V2b/nopush.txt"; commit_in "$V2b" "Add A File Nobody Can Push" nopush.txt
git -C "$R" remote add origin "$T/no-such-origin.git"
LAND_NO_PUSH='' LAND_PUSH_TRIES=2 LAND_PUSH_GAP=0 land "$V2b" --skip-review "case 5g" --skip-matrix "nightly run"
git -C "$R" remote remove origin
nptip=$(tip)
[ $code != 0 ] && [ "$(grep -cE 'land: push [12] of 2 failed \(exit [1-9][0-9]*\)' <<<"$out")" = 2 ] \
  && [ "$(git -C "$V2b" rev-parse HEAD)" = "$nptip" ] \
  && grep -qF "land: lp-player moved to ${nptip:0:8} but not pushed: run git push origin lp-player" <<<"$out" \
  && ok "a push that fails is retried, named, and the unpushed move said with its fix" || bad "unreachable remote: exit $code / $out"
# an ordinary landing: two probes' own cells edited, and the same edit to one cell of two probes, keep their cells
V3=$R/.claude/worktrees/agent-ordinary; mkagent agent-ordinary
sed -i 's/cell("lib:strip", async () => {[^}]*}, go);/cell("lib:strip", async () => { check(5); }, go);/' "$V3/app/shell/probe-sidebar.js"
sed -i 's/cell("dock:hover", async () => {}, go);/cell("dock:hover", async () => { check(1); }, go);/' "$V3/app/shell/probe-layout.js"
for f in firstrun logo; do sed -i 's/cell("zz:other", async () => {}, go);/cell("zz:other", async () => { check(9); }, go);/' "$V3/app/shell/probe-$f.js"; done
commit_in "$V3" "Check More In Four Probes" app/shell/probe-{sidebar,layout,firstrun,logo}.js
land "$V3" --skip-review "case 5g" --skip-matrix "nightly run"
[ $code = 0 ] && [ "$(grep -c '^entry' "$T/steps")" = 4 ] && grep -qxF 'entry probe-sidebar.js 2560x1440 lib:strip' "$T/steps" \
  && grep -qxF 'entry probe-layout.js - dock:hover' "$T/steps" && grep -qxF 'entry probe-firstrun.js - zz:other' "$T/steps" \
  && grep -qxF 'entry probe-logo.js - zz:other' "$T/steps" && ! grep -qE "select every cell|^land-agent: sweep:" <<<"$out" \
  && [ "$(wc -l < "$T/state/sweeps")" = 1 ] \
  && ok "an ordinary landing (a few probes, their cells edited) runs exactly its edited cells under --skip-matrix" \
  || bad "ordinary landing: exit $code: $(grep '^entry' "$T/steps") / $out"

# ---- 5h. a day landing's cells get a time budget (LIASCAPE_LAND_CELL_BUDGET, 600 s by default) under --skip-matrix:
# the run stops at it, the parts it cut are named, left to the nightly run (said in the summary, recorded once pushed,
# with the cells that failed before the cut) and the landing goes on; a failed cell the change edits still stops it;
# without --skip-matrix there is no budget ----
budget_edit() {  # <worktree> <n>: one cell edited in each of four probes
  sed -i "s/cell(\"lib:strip\", async () => {[^}]*}, go);/cell(\"lib:strip\", async () => { check($2); }, go);/" "$1/app/shell/probe-sidebar.js"
  sed -i "s/cell(\"dock:hover\", async () => {[^}]*}, go);/cell(\"dock:hover\", async () => { check($2); }, go);/" "$1/app/shell/probe-layout.js"
  for f in firstrun logo; do sed -i "s/cell(\"zz:other\", async () => {[^}]*}, go);/cell(\"zz:other\", async () => { check($2); }, go);/" "$1/app/shell/probe-$f.js"; done
}
B1=$R/.claude/worktrees/agent-budget; mkagent agent-budget; budget_edit "$B1" 21
commit_in "$B1" "Check Four Probes Within Budget" app/shell/probe-{sidebar,layout,firstrun,logo}.js
land "$B1" --skip-review "case 5h" --skip-matrix "nightly run" --dry-run
grep -q "at most 600 s of cells (LIASCAPE_LAND_CELL_BUDGET)" <<<"$out" && ok "a day landing's dry run says its cells' budget" \
  || bad "budget dry run: no budget said: $out"
land "$B1" --skip-review "case 5h" --dry-run
grep -q "no budget for the cells (no --skip-matrix)" <<<"$out" && ok "a landing without --skip-matrix gives its cells no budget, said" \
  || bad "budget without --skip-matrix: $out"
# within the budget (no time spent): every cell runs as before, nothing left
STUB_ENTRY_SECS=0 land "$B1" --skip-review "case 5h" --skip-matrix "nightly run"
[ $code = 0 ] && grep -qE -- '--budget 600( |$)' "$T/steps" && [ "$(grep -c '^entry' "$T/steps")" = 4 ] && ! grep -q '^cut' "$T/steps" \
  && ! grep -qE "budget \(600 s\) ran out|^land-agent: budget:" <<<"$out" && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Check Four Probes Within Budget" ] \
  && ok "a day landing within its 600 s budget runs every cell as before and leaves nothing" \
  || bad "within budget: exit $code: $(grep '^matrix\|^entry\|^cut' "$T/steps") / $out"
B2=$R/.claude/worktrees/agent-budget2; mkagent agent-budget2; budget_edit "$B2" 22
commit_in "$B2" "Check Four Probes Past Budget" app/shell/probe-{sidebar,layout,firstrun,logo}.js
# past it (300 s an entry against 600): two parts run, two are cut, named, recorded once pushed; it lands
git -C "$R" remote add origin "$T/origin.git"; recs=$(wc -l < "$T/state/sweeps")
STUB_ENTRY_SECS=300 LAND_NO_PUSH='' land "$B2" --skip-review "case 5h" --skip-matrix "nightly run"
git -C "$R" remote remove origin
cutp=$(sed -n 's/^cut \([^ ]*\) .*/\1/p' "$T/steps" | sort | paste -sd,)
cutlast=$(sed -n 's/^cut \([^ ]*\) .*/\1/p' "$T/steps" | tail -n 1)
[ $code = 0 ] && [ "$(grep -c '^entry' "$T/steps")" = 2 ] && [ "$(grep -c '^cut' "$T/steps")" = 2 ] \
  && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Check Four Probes Past Budget" ] \
  && ok "a day landing past its budget stops there and still lands" || bad "past budget: exit $code: $(grep '^matrix\|^entry\|^cut' "$T/steps") / $out"
[ "$(tail -n 1 <<<"$out")" = "land-agent: budget: 2 parts left to the nightly: ${cutp/,/, }" ] \
  && grep -q "the cells' budget (600 s) ran out: left to the nightly: ${cutp/,/, }" <<<"$out" \
  && ok "the landing names the parts its budget left to the nightly, in its output and its summary line" \
  || bad "budget summary ($cutp): $(tail -n 3 <<<"$out")"
[ "$(wc -l < "$T/state/sweeps")" = $((recs + 1)) ] && grep -qxE "$(tip)	[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9:]{8}Z	$cutp" "$T/state/sweeps" \
  && ok "a pushed landing records the parts its budget cut for the nightly, as a sweep's" || bad "budget record ($cutp): $(tail -n 2 "$T/state/sweeps") / $out"
# a failed cell the change edits stops the landing though the budget cut its part; LIASCAPE_LAND_CELL_BUDGET sets the budget
B3=$R/.claude/worktrees/agent-budget3; mkagent agent-budget3; budget_edit "$B3" 23
commit_in "$B3" "Check Four Probes And Fail One" app/shell/probe-{sidebar,layout,firstrun,logo}.js
case "$cutlast" in probe-sidebar.js) ecell=lib:strip ;; probe-layout.js) ecell=dock:hover ;; *) ecell=zz:other ;; esac
before=$(tip)
STUB_ENTRY_SECS=300 STUB_CUT_FAIL=$cutlast STUB_CUT_CELL=$ecell LIASCAPE_LAND_CELL_BUDGET=900 land "$B3" --skip-review "case 5h" --skip-matrix "nightly run"
[ $code = 1 ] && [ "$(tip)" = "$before" ] && grep -qE -- '--budget 900( |$)' "$T/steps" && [ "$(grep -c '^cut' "$T/steps")" = 1 ] \
  && grep -q "$ecell" <<<"$out" && ok "a failed cell the change edits stops the landing though the budget cut its part; LIASCAPE_LAND_CELL_BUDGET sets the budget" \
  || bad "edited cell failed before cut: exit $code: $(grep '^matrix\|^entry\|^cut' "$T/steps") / $out"
# any other cell that failed before the cut is the nightly run's: named, recorded with its failure, landed (the run
# above stamped the parts it passed: gone, so the same parts run and the same one is cut)
rm -f "$T/state"/matrix-*.ok
git -C "$R" remote add origin "$T/origin.git"; recs=$(wc -l < "$T/state/sweeps")
STUB_ENTRY_SECS=300 STUB_CUT_FAIL=$cutlast LIASCAPE_LAND_CELL_BUDGET=900 LAND_NO_PUSH='' land "$B3" --skip-review "case 5h" --skip-matrix "nightly run"
git -C "$R" remote remove origin
[ $code = 0 ] && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Check Four Probes And Fail One" ] \
  && grep -qxF "land-agent: $cutlast: failed before the cells' budget cut the run, left to the nightly: cut:failed" <<<"$out" \
  && [ "$(tail -n 1 <<<"$out")" = "land-agent: budget: 1 parts left to the nightly: $cutlast (1 cell(s) failed before the cut)" ] \
  && [ "$(wc -l < "$T/state/sweeps")" = $((recs + 1)) ] \
  && grep -qxE "$(tip)	[0-9]{4}-[0-9]{2}-[0-9]{2}T[0-9:]{8}Z	$cutlast	$cutlast cut:failed: failed before the cut" "$T/state/sweeps" \
  && ok "a cell the change doesn't edit that failed before the cut lands, named and recorded for the nightly with its failure" \
  || bad "failed before cut: exit $code: $(tail -n 1 "$T/state/sweeps") / $out"

# ---- 5i. a cell the change leaves alone is rerun after the cells its stack ran before it in the run (order-dependence):
# read from the plan run's log, its header naming each unit and every unit's lines prefixed "[n] " ----
O=$R/.claude/worktrees/agent-order; mkagent agent-order
echo 'export const store = 6;' > "$O/app/ui/src/store.ts"; commit_in "$O" "Change The Store In Order" app/ui/src/store.ts
ebase=$(tip)
# the matrix on 2 stacks: unit 1 ran a, b, then failed cardApply; unit 0's cells (z) ran beside it, not before it
ran=$'[0] PASS  idle × z\n[1] PASS  idle × a\n[1] PASS  idle × b\n[0] PASS  idle × y\n[1] FAIL  idle × cardApply\n[1]         - a stub violation\n[1] PASS  idle × c'
MX_UNITS=2 MX_RAN=$ran MX_CELL="idle × cardApply" MX_LEAVES="idle × a" stop "$O"
stays && grep -q "fail again" <<<"$out" && grep -q "idle × cardApply" <<<"$out" \
  && ok "a cell failing after the cells its stack ran before it stops it (order-dependent), though it passes alone" \
  || bad "order-dependent: exit $code: $out"
MX_UNITS=2 MX_RAN=$ran MX_CELL="idle × cardApply" land "$O" --skip-review "case 5i"
[ $code = 0 ] && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Change The Store In Order" ] && ok "a cell passing after them stays a flake and lands" \
  || bad "order flake: exit $code: $out"
grep -qxF -- 'matrix --no-build --jobs 1 --only ^(idle × a|idle × b|idle × cardApply)$' "$T/steps" \
  && ok "the rerun selects its own stack's earlier cells, not another stack's or later ones" || bad "order rerun: $(grep -- --only "$T/steps")"
# the cap: of 30 earlier cells only the last 24 (land-agent.sh PRECEDING_MAX) run again
O2=$R/.claude/worktrees/agent-order2; mkagent agent-order2
echo 'export const store = 7;' > "$O2/app/ui/src/store.ts"; commit_in "$O2" "Change The Store Past The Cap" app/ui/src/store.ts
many=$(for i in $(seq 1 30); do echo "[2] PASS  idle × p$i"; done; echo "[2] FAIL  idle × cardApply")
MX_UNITS=3 MX_RAN=$many MX_CELL="idle × cardApply" land "$O2" --skip-review "case 5i"
sel=$(grep -- '--only' "$T/steps")
[ $code = 0 ] && grep -qF '^(idle × p7|' <<<"$sel" && ! grep -qF 'idle × p6|' <<<"$sel" && grep -qF 'idle × p30|idle × cardApply)$' <<<"$sel" \
  && ok "the replay is capped at the last 24 earlier cells" || bad "cap: exit $code: $sel"
# the first cell of its stack replays nothing and says nothing; a log whose lines the parser can't read (a changed result
# word) is said, naming the cell, and the rerun goes on after the edited cells only
O4=$R/.claude/worktrees/agent-order4; mkagent agent-order4
echo 'export const store = 8;' > "$O4/app/ui/src/store.ts"; commit_in "$O4" "Change The Store First" app/ui/src/store.ts
MX_UNITS=2 MX_RAN=$'[0] PASS  idle × z\n[1] FAIL  idle × cardApply\n[1] PASS  idle × c' MX_CELL="idle × cardApply" land "$O4" --skip-review "case 5i"
[ $code = 0 ] && ! grep -q "warning" <<<"$out" && grep -qxF -- 'matrix --no-build --jobs 1 --only ^idle × cardApply$' "$T/steps" \
  && ok "the first cell of its stack reruns alone, with no warning" || bad "first in shard: exit $code: $(grep -- --only "$T/steps") / $out"
O5=$R/.claude/worktrees/agent-order5; mkagent agent-order5
echo 'export const store = 9;' > "$O5/app/ui/src/store.ts"; commit_in "$O5" "Change The Store Unread" app/ui/src/store.ts
MX_UNITS=2 MX_RAN=$'[1] PASS  idle × a\n[1] FAILED idle × cardApply' MX_CELL="idle × cardApply" land "$O5" --skip-review "case 5i"
[ $code = 0 ] && grep -q "warning: idle × cardApply: the earlier-cells parse found no result line" <<<"$out" \
  && ok "a cell whose line the parser can't find is named in a warning" || bad "unread format: exit $code: $out"
# a replay counts only when the cells it ran before the target ran as in the run: a predecessor that ends in ERROR, prints
# nothing or fails when it passed in the run may have skipped the state that failed the target, so its pass is no flake
O6=$R/.claude/worktrees/agent-order6; mkagent agent-order6
echo 'export const store = 10;' > "$O6/app/ui/src/store.ts"; commit_in "$O6" "Change The Store Replay" app/ui/src/store.ts
ebase=$(tip)
ran=$'[1] PASS  idle × a\n[1] PASS  idle × b\n[1] FAIL  idle × cardApply'
for pred in "idle × a:ERROR" "idle × b:MISS" "idle × a:FAIL"; do
  MX_UNITS=2 MX_RAN=$ran MX_CELL="idle × cardApply" MX_PRED=$pred stop "$O6"
  stays && grep -q "replay" <<<"$out" && grep -q "idle × cardApply" <<<"$out" \
    && ok "a predecessor ending '${pred##*:}' in the replay stops the landing, though the target passed" \
    || bad "replay $pred: exit $code: $out"
done
# a predecessor that failed in the run too and fails again is the run's own state: the target's pass stands
O7=$R/.claude/worktrees/agent-order7; mkagent agent-order7
echo 'export const store = 11;' > "$O7/app/ui/src/store.ts"; commit_in "$O7" "Change The Store Replay Twice" app/ui/src/store.ts
MX_UNITS=2 MX_RAN=$'[1] FAIL  idle × a\n[1] FAIL  idle × cardApply' MX_CELL=$'idle × a\nidle × cardApply' MX_PRED="idle × a:FAIL" land "$O7" --skip-review "case 5i"
[ $code = 0 ] && ok "a predecessor that failed in the run and fails again leaves the target's pass a flake" || bad "replay failed-twice: exit $code: $out"
# a probe: the cell after one the change leaves alone (run before it on its stack) that now leaves state
O3=$R/.claude/worktrees/agent-order3; mkagent agent-order3
sed -i 's/check(2);/check(4);/' "$O3/app/shell/probe-cells.js"; commit_in "$O3" "Tighten The Other Cell In Order" app/shell/probe-cells.js
ebase=$(tip)
PX_PRE="lib:click" PX_CELL="a:open" PX_LEAVES="lib:click" stop "$O3"
stays && grep -q "fail again" <<<"$out" && ok "a probe cell failing after the probe's earlier cell stops it" || bad "probe order: exit $code: $out"
grep -qF -- '--only ^(b:other|lib:click|a:open)$' "$T/steps" && ok "the probe rerun runs the edited cells and the earlier ones, the cell last" \
  || bad "probe order rerun: $(grep -- --only "$T/steps")"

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

# ---- 7b2. the default backend build starts no build server (one left holding the caller's fds, e.g. a flock, blocks later landings) ----
dflt=$(grep -m1 '^backend_cmd=' "$ROOT/scripts/land-agent.sh")
grep -q 'dotnet build src/backend' <<<"$dflt" && grep -q 'UseSharedCompilation=false' <<<"$dflt" && grep -q 'nodeReuse:false' <<<"$dflt" \
  && grep -q 'DOTNET_CLI_USE_MSBUILD_SERVER=0' <<<"$dflt" \
  && ok "the default backend build uses no shared compiler, no node reuse, no MSBuild server" || bad "default backend build may leave a build server: $dflt"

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
  *"/pulls/$GH_PR/reviews"*) cat "$GH_FIX/reviews.json"
    # GH_COMMIT_IN=<worktree>: another process commits there while the review is read (once)
    if [ -n "${GH_COMMIT_IN:-}" ] && [ ! -e "$GH_FIX/committed" ]; then : > "$GH_FIX/committed"
      echo 'class Sneak {}' > "$GH_COMMIT_IN/src/sneak-gh.cs"; git -C "$GH_COMMIT_IN" add src/sneak-gh.cs; git -C "$GH_COMMIT_IN" commit -qm "Sneak B in"; fi ;;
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
# commit), partial (batch 1 of 2 posted), nopub (no publication record), posted (its body says 2 inline comments were
# posted, one is there), twobatch (two batches, each saying 1 inline comment was posted, one of the two there; no
# actionable-inline markers), twobatchok (both there). GH_FROM=<sha>: where the review's commit range starts (default the
# PR base)
ghfix() {
  local wt=$1 head=$2 base=$3 mode=$4
  mkdir -p "$GH_FIX"; rm -f "$GH_FIX/committed"
  if [ -n "${5:-}" ]; then git -C "$wt" diff "$5" "$6" > "$GH_FIX/pr.diff"; else git -C "$wt" diff "$base" "$head" > "$GH_FIX/pr.diff"; fi
  python3 - "$GH_FIX" "$head" "$base" "$mode" <<'P'
import json, os, sys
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
def body(inline, extra, batch="1/1", posted=None):
    s = "<!-- coderabbit-ai-generated:v1 -->\n\n<!-- actionable-findings-layout:v1 -->\n\n"
    s += "".join(f"<!-- actionable-inline:{i:064x} -->\n" for i in range(inline))
    if extra:
        s += ('### Additional findings (1)\n<details>\n<summary><sub><img alt="Minor" src="x"></sub> <strong>The stub ceiling '
              'misses a hung shard.</strong></summary>\n<div><code>src/stub.cs</code>, lines <code>303</code></div>\n'
              '<div>The stub body of the finding.</div>\n<!-- ai-agent-prompt:start -->\nfix it\n<!-- ai-agent-prompt:end -->\n'
              '<!-- cr-comment:v1:982cc13df4c3fffa3b24a962 -->\n</details>\n')
    if posted is not None:
        s += f"**Actionable comments posted: {posted}**\n"
    start = os.environ.get("GH_FROM") or base
    s += f"<details><summary>Commits</summary>\nReviewing files that changed from the base of the PR and between {start} and {head}.\n</details>\n"
    return s + status + ("" if mode == "nopub" else f"<!-- coderabbit-review-publication v1 publication=p1 attempt=a1 batch={batch} -->\n")
reviews, inline = [], []
def comment(i, rid):
    return {"id": i, "pull_request_review_id": rid, "user": bot, "commit_id": head, "original_commit_id": head,
            "path": "src/stub.cs", "line": i, "in_reply_to_id": None, "html_url": f"https://github.invalid/c/{i}",
            "body": f"**Major**\n\nThe inline stub finding {i}.\n"}
if mode in ("twobatch", "twobatchok"):
    # one publication posted as two GitHub reviews, each counting its own inline comments
    for rid, b in ((900, "1/2"), (902, "2/2")):
        reviews.append({"id": rid, "user": bot, "state": "COMMENTED", "commit_id": head, "submitted_at": "2026-12-01T00:04:00Z",
                        "body": body(0, False, b, posted=1)})
    inline += [comment(60, 900)] + ([comment(61, 902)] if mode == "twobatchok" else [])
elif mode not in ("inprogress",):
    commit = "2" * 40 if mode == "oldreview" else head
    n = 1 if mode in ("findings", "posted") else 0
    reviews.append({"id": 900, "user": bot, "state": "COMMENTED", "commit_id": commit, "submitted_at": "2026-12-01T00:04:00Z",
                    "body": body(n, mode in ("findings", "posted"), "1/2" if mode == "partial" else "1/1", 2 if mode == "posted" else None)})
    if mode in ("findings", "posted"):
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

# a review in progress, skipped, rate-limited, of another commit, half posted, with no publication record we read or
# fewer inline comments than it says it posted (its body's findings don't make up for them), and no summary
K5=$R/.claude/worktrees/agent-pr5; mkagent agent-pr5
echo 'class P5 {}' > "$K5/src/p5.cs"; commit_in "$K5" "Add P5" src/p5.cs
k5head=$(git -C "$K5" rev-parse HEAD); k5base=$(tip)
for m in "inprogress:in progress" "skipped:skipped" "ratelimited:rate limit" "nosummary:summary" "oldreview:no CodeRabbit review of" \
         "partial:batch" "posted:names 2 inline" "twobatch:names 2 inline" "nopub:publication record"; do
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

# the review's range has to hold all the landing brings, the heads matching or not: one starting at the agent's first
# commit (a review of the last push only, or a PR stacked on a branch holding that commit) leaves that commit unreviewed
K6=$R/.claude/worktrees/agent-pr6; mkagent agent-pr6
echo 'class P6a {}' > "$K6/src/p6a.cs"; commit_in "$K6" "Add P6a" src/p6a.cs; k6first=$(git -C "$K6" rev-parse HEAD)
echo 'class P6b {}' > "$K6/src/p6b.cs"; commit_in "$K6" "Add P6b" src/p6b.cs; k6head=$(git -C "$K6" rev-parse HEAD); k6base=$(tip)
GH_FROM=$k6first ghfix "$K6" "$k6head" "$k6base" clean
prland "$K6"
[ $code = 6 ] && grep -q "full review" <<<"$out" && grep -q "${k6first:0:8}\.\.${k6head:0:8}" <<<"$out" && [ "$(tip)" = "$k6base" ] \
  && ! ls "$T"/state/agent-pr6-coderabbit-*.jsonl >/dev/null 2>&1 && ok "--pr-review: a review of the last push only refuses (exit 6), nothing saved" \
  || bad "--pr-review incremental: exit $code: $out"
ghfix "$K6" "$k6head" "$k6first" clean   # the PR's base is the agent's first commit: its head is the branch's all the same
prland "$K6"
[ $code = 6 ] && grep -q "full review" <<<"$out" && grep -q "${k6first:0:8}\.\.${k6head:0:8}" <<<"$out" && [ "$(tip)" = "$k6base" ] \
  && ! ls "$T"/state/agent-pr6-coderabbit-*.jsonl >/dev/null 2>&1 && ok "--pr-review: a stacked PR with the branch's head refuses (exit 6): its base's commit went unreviewed" \
  || bad "--pr-review stacked: exit $code: $out"
ghfix "$K6" "$k6head" "$k6base" clean
prland "$K6"
[ $code = 0 ] && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Add P6b" ] && ok "--pr-review: a review of both commits from the base lands" || bad "--pr-review whole: exit $code: $out"

# "Actionable comments posted: N" counts one batch's inline comments: two batches of one each are two, both read here
K5b=$R/.claude/worktrees/agent-pr5b; mkagent agent-pr5b
echo 'class P5b {}' > "$K5b/src/p5b.cs"; commit_in "$K5b" "Add P5b" src/p5b.cs
ghfix "$K5b" "$(git -C "$K5b" rev-parse HEAD)" "$(tip)" twobatchok
k5bbase=$(tip); prland "$K5b"
[ $code = 4 ] && grep -q "2 finding(s)" <<<"$out" && grep -q "stub finding 60" "$T"/state/agent-pr5b-coderabbit-*.jsonl && grep -q "stub finding 61" "$T"/state/agent-pr5b-coderabbit-*.jsonl \
  && [ "$(tip)" = "$k5bbase" ] && ok "--pr-review: two batches' posted counts add up, and both batches' comments are read" || bad "--pr-review twobatchok: exit $code: $out"

# the reviewed change is every byte of it: whitespace inside a string literal is a different program. An honest PR diff
# from before lp-player moved the agent's lines down (new line numbers, new blob ids) is still the same change.
printf 'class K7 {\n  int a = 1;\n  int b = 2;\n  int c = 3;\n  int d = 4;\n  int e = 5;\n  string msg = "x";\n  int f = 6;\n  int g = 7;\n}\n' > "$R/src/k7.cs"
commit_in "$R" "Add K7" src/k7.cs
K7=$R/.claude/worktrees/agent-pr7; mkagent agent-pr7
sed -i 's/"x"/"a b"/' "$K7/src/k7.cs"; commit_in "$K7" "Say a b" src/k7.cs
k7head=$(git -C "$K7" rev-parse HEAD); k7base=$(tip)
sed -i 's/^class K7 {$/\/\/ moved down by one line\nclass K7 {/' "$R/src/k7.cs"; commit_in "$R" "Move K7 down" src/k7.cs
k7tip=$(tip); k7pr=$(printf '7%.0s' {1..40})   # the PR's head: another commit with the same change
ghfix "$K7" "$k7pr" "$k7base" clean "$k7base" "$k7head"
sed -i 's/"a b"/"ab"/' "$GH_FIX/pr.diff"
prland "$K7"
[ $code = 6 ] && grep -qi "stale" <<<"$out" && [ "$(tip)" = "$k7tip" ] && ! ls "$T"/state/agent-pr7-coderabbit-*.jsonl >/dev/null 2>&1 \
  && ok "--pr-review: a PR diff differing only in a string literal's whitespace is another change (exit 6, nothing saved)" || bad "--pr-review whitespace: exit $code: $out"
ghfix "$K7" "$k7pr" "$k7base" clean "$k7base" "$k7head"
prland "$K7"
[ $code = 0 ] && [ "$(git -C "$R" log -1 --format=%s lp-player)" = "Say a b" ] \
  && ok "--pr-review: the same change before a rebase that moved its lines stands" || bad "--pr-review rebased equal diff: exit $code: $out"

# a saved review stands for the same bytes only: a whitespace edit inside a literal after it needs a new review
K8=$R/.claude/worktrees/agent-k8; mkagent agent-k8
printf 'class K8 { string m = "a b"; }\n' > "$K8/src/k8.cs"; commit_in "$K8" "Add K8" src/k8.cs
k8base=$(tip); CR_FINDINGS=1 land "$K8" --skip-matrix "case 7c"
[ $code = 4 ] && ok "a local review's finding stops K8 (exit 4)" || bad "K8 review: exit $code: $out"
printf 'class K8 { string m = "ab"; }\n' > "$K8/src/k8.cs"; git -C "$K8" add src/k8.cs; git -C "$K8" commit -q --amend -m "Add K8"
land "$K8" --reviewed --skip-matrix "case 7c"
[ $code = 1 ] && grep -q "no saved completed review of this diff" <<<"$out" && [ "$(tip)" = "$k8base" ] \
  && ok "--reviewed refuses after a whitespace change inside a string literal (the saved review is of other bytes)" || bad "--reviewed whitespace: exit $code: $out"

# the landing is bound to the commit the review was of: a commit made in the worktree while the review is read (on the
# PR, or by the local CLI) is refused, and land.sh itself refuses a worktree whose head isn't the one it is given
K9=$R/.claude/worktrees/agent-pr9; mkagent agent-pr9
echo 'class P9 {}' > "$K9/src/p9.cs"; commit_in "$K9" "Add P9" src/p9.cs
k9base=$(tip); ghfix "$K9" "$(git -C "$K9" rev-parse HEAD)" "$k9base" clean
GH_COMMIT_IN=$K9 prland "$K9"
[ $code = 6 ] && grep -q "moved" <<<"$out" && [ "$(tip)" = "$k9base" ] && ! ls "$T"/state/agent-pr9-coderabbit-*.jsonl >/dev/null 2>&1 \
  && ok "--pr-review: a commit in the worktree while the PR review is read refuses (exit 6), nothing saved or landed" || bad "--pr-review worktree moved: exit $code, tip $(git -C "$R" log -1 --format=%s lp-player): $out"
K10=$R/.claude/worktrees/agent-k10; mkagent agent-k10
echo 'class K10 {}' > "$K10/src/k10.cs"; commit_in "$K10" "Add K10" src/k10.cs; k10a=$(git -C "$K10" rev-parse HEAD)
k10base=$(tip); CR_COMMIT_IN=$K10 land "$K10" --skip-matrix "case 7c"
[ $code = 1 ] && grep -q "moved" <<<"$out" && [ "$(tip)" = "$k10base" ] \
  && ok "a commit in the worktree while the local review runs refuses, nothing landed" || bad "local review worktree moved: exit $code, tip $(git -C "$R" log -1 --format=%s lp-player): $out"
o=$(bash "$R/scripts/land.sh" "$K10" lp-player "$k10a" 2>&1); c=$?
[ $c != 0 ] && grep -q "${k10a:0:8}" <<<"$o" && [ "$(tip)" = "$k10base" ] \
  && ok "land.sh refuses a worktree whose head isn't the reviewed one, nothing moved" || bad "land.sh expected head: exit $c: $o"

# ---- 7d. no free review slot stops before the builds ----
S1=$R/.claude/worktrees/agent-s1; mkagent agent-s1
echo 'export const Card = 5;' > "$S1/app/ui/src/components/CardPreview.tsx"; commit_in "$S1" "Change the card preview for the slot" app/ui/src/components/CardPreview.tsx
s1base=$(tip)
CR_SLOT=full land "$S1" --skip-matrix "case 7d"
[ $code = 6 ] && grep -q "no CodeRabbit slot free" <<<"$out" && grep -q "nothing built" <<<"$out" && [ "$(tip)" = "$s1base" ] \
  && ! grep -qE '^(ui|backend|rules|matrix|coderabbit)' "$T/steps" && ok "a full review slot refuses (exit 6) before any build, rules or review step" || bad "full slot: exit $code, steps $(steps): $out"
for m in "--reviewed" "--pr-review 17" "--skip-review x"; do
  CR_SLOT=full land "$S1" $m --skip-matrix "case 7d"
  ! grep -q "slot free" <<<"$out" && ! grep -q '^usage-check' "$T/steps" && ok "a full slot isn't asked about under $m" || bad "$m: exit $code: $out"
done
S2=$R/.claude/worktrees/agent-s2; mkagent agent-s2
echo 'export const Card = 6;' > "$S2/app/ui/src/components/CardPreview.tsx"; commit_in "$S2" "Change the card preview once more" app/ui/src/components/CardPreview.tsx
for m in garbage error; do
  CR_SLOT=$m land "$S2" --skip-matrix "case 7d" --dry-run
  [ $code = 0 ] && ! grep -q "slot free" <<<"$out" && ok "an unreadable or failing usage ($m) doesn't block" || bad "slot $m: exit $code: $out"
done
CR_SLOT=free land "$S2" --skip-matrix "case 7d"
[ $code = 0 ] && grep -q '^usage-check' "$T/steps" && grep -q '^ui' "$T/steps" && grep -q '^coderabbit review' "$T/steps" \
  && ok "a free slot runs the builds and the review as before" || bad "free slot: exit $code, steps $(steps): $out"

# ---- 7e. a rebase that changes app/ui/package-lock.json runs npm ci in app/ui before the UI build; an unchanged lock (with
# its node_modules there) runs nothing; a missing node_modules runs it too ----
export LAND_AGENT_NPM_CMD='echo "npm ${PWD##*/}" >> "$STUB_LOG"'
echo '{"v":1}' > "$R/app/ui/package-lock.json"; commit_in "$R" "Lock the UI packages" app/ui/package-lock.json
L1=$R/.claude/worktrees/agent-l1; mkagent agent-l1; mkdir -p "$L1/app/ui/node_modules"
echo 'class L1 {}' > "$L1/src/l1.cs"; commit_in "$L1" "Add L1" src/l1.cs
echo '{"v":2}' > "$R/app/ui/package-lock.json"; commit_in "$R" "Bump the UI packages" app/ui/package-lock.json
land "$L1" --skip-review "case 7d"
[ $code = 0 ] && [ "$(steps | sed 's/matrix.*//')" = "npm ui ui backend rules " ] \
  && ok "a rebase that changed the UI's lock runs npm ci in app/ui before the UI build" || bad "lock changed: exit $code, steps $(steps): $out"
L2=$R/.claude/worktrees/agent-l2; mkagent agent-l2; mkdir -p "$L2/app/ui/node_modules"
echo 'class L2 {}' > "$L2/src/l2.cs"; commit_in "$L2" "Add L2" src/l2.cs
land "$L2" --skip-review "case 7d"
[ $code = 0 ] && ! grep -q '^npm' "$T/steps" && ok "an unchanged lock with node_modules runs no npm" || bad "lock unchanged: exit $code, steps $(steps): $out"
L3=$R/.claude/worktrees/agent-l3; mkagent agent-l3
echo 'class L3 {}' > "$L3/src/l3.cs"; commit_in "$L3" "Add L3" src/l3.cs
land "$L3" --skip-review "case 7d"
[ "$(steps | sed 's/matrix.*//')" = "npm ui ui backend rules " ] && ok "a missing node_modules runs npm ci" || bad "no node_modules: exit $code, steps $(steps): $out"
unset LAND_AGENT_NPM_CMD
# the default npm command, run where install_packages runs it (inside app/ui), finds the lock wrapper
NW=$T/npm-wt; mkdir -p "$NW/scripts" "$NW/app/ui"
printf '#!/usr/bin/env bash\necho "locked: $*"\n' > "$NW/scripts/test-lock.sh"
ndflt=$(grep -m1 '^npm_cmd=' "$ROOT/scripts/land-agent.sh")
nout=$(cd "$NW/app/ui" && wt=$NW devsh="" && unset LAND_AGENT_NPM_CMD && eval "$ndflt" && bash -c "${npm_cmd/npm ci/true npm ci}" 2>&1)
grep -q '^locked: true npm ci' <<<"$nout" && ok "the default npm ci finds the lock wrapper from inside app/ui" || bad "default npm ci from app/ui: $nout"

# ---- 7f. an `npm ci` that fails after the rebase leaves node_modules: the next attempt (rebase done, lock unchanged) installs again ----
export LAND_AGENT_NPM_CMD="echo \"npm \${PWD##*/}\" >> \"\$STUB_LOG\"; [ ! -e $T/npm-fails ]"
echo '{"v":3}' > "$R/app/ui/package-lock.json"; commit_in "$R" "Bump the UI packages again" app/ui/package-lock.json
L5=$R/.claude/worktrees/agent-l5; mkagent agent-l5; mkdir -p "$L5/app/ui/node_modules"
echo 'class L5 {}' > "$L5/src/l5.cs"; commit_in "$L5" "Add L5" src/l5.cs
echo '{"v":4}' > "$R/app/ui/package-lock.json"; commit_in "$R" "Bump the UI packages a third time" app/ui/package-lock.json
: > "$T/npm-fails"
land "$L5" --skip-review "case 7f: the install fails"
[ $code != 0 ] && [ "$(steps)" = "npm ui " ] && ok "an npm ci that fails stops the landing before the checks" || bad "failing npm: exit $code, steps $(steps): $out"
rm -f "$T/npm-fails"
land "$L5" --skip-review "case 7f: the second attempt"
[ $code = 0 ] && [ "$(steps | sed 's/matrix.*//')" = "npm ui ui backend rules " ] \
  && ok "the attempt after a failed npm ci installs again, though the rebase is done and the lock unchanged" || bad "second attempt: exit $code, steps $(steps): $out"
L6=$R/.claude/worktrees/agent-l6; mkagent agent-l6; mkdir -p "$L6/app/ui/node_modules"
echo 'class L6 {}' > "$L6/src/l6.cs"; commit_in "$L6" "Add L6" src/l6.cs
land "$L6" --skip-review "case 7f: nothing pending"
[ $code = 0 ] && ! grep -q '^npm' "$T/steps" && ok "an install that succeeded leaves nothing pending: the next worktree's unchanged lock runs no npm" || bad "after success: exit $code, steps $(steps): $out"
# both locks change and the first install (app/ui) fails: app/shell has its marker too, so the next attempt installs it
echo '{"v":5}' > "$R/app/ui/package-lock.json"; echo '{"v":5}' > "$R/app/shell/package-lock.json"
commit_in "$R" "Lock both packages" app/ui/package-lock.json app/shell/package-lock.json
L7=$R/.claude/worktrees/agent-l7; mkagent agent-l7; mkdir -p "$L7/app/ui/node_modules" "$L7/app/shell/node_modules"
echo 'class L7 {}' > "$L7/src/l7.cs"; commit_in "$L7" "Add L7" src/l7.cs
echo '{"v":6}' > "$R/app/ui/package-lock.json"; echo '{"v":6}' > "$R/app/shell/package-lock.json"
commit_in "$R" "Bump both packages" app/ui/package-lock.json app/shell/package-lock.json
: > "$T/npm-fails"
land "$L7" --skip-review "case 7f: both locks, the first install fails"
[ $code != 0 ] && [ "$(steps)" = "npm ui " ] && ok "with both locks changed the UI's failing install stops the landing" || bad "both locks, failing npm: exit $code, steps $(steps): $out"
rm -f "$T/npm-fails"
land "$L7" --skip-review "case 7f: both locks, the second attempt"
[ $code = 0 ] && [ "$(steps | sed 's/matrix.*//')" = "npm ui npm shell ui backend rules " ] \
  && ok "the attempt after it installs app/shell too, not only the package that failed" || bad "both locks, second attempt: exit $code, steps $(steps): $out"
unset LAND_AGENT_NPM_CMD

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
