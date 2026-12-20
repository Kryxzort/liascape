#!/usr/bin/env bash
# Land a finished agent's worktree on lp-player with the checks a lander would otherwise run by hand, in order:
#   1. rebase onto the branch (the docs merge driver settles docs/TODO.md and docs/decisions.md; a code conflict stops
#      here with the files named and nothing moved: it goes back to the agent), then npm ci in app/ui and app/shell where the
#      rebase changed the lock or node_modules is missing;
#   2. with --report: refuse while the agent's report names a part left undone or a follow-up that docs/TODO.md (the
#      rebased one, so the agent's own queued items count) doesn't carry, matched by the line's rarest words;
#   3. UI build + lint, backend build, scripts/check-rules.sh (the builds are skipped for a docs-only change);
#   4. the UI cells, in ONE run over --jobs stacks (scripts/test-ui-matrix.sh --plan): the matrix's (when
#      scripts/matrix-cells-for.sh says FULL, a passing full run of this very commit — the stamp a run here leaves, or
#      --matrix-result newer than the head — or a run now, none with --skip-matrix; otherwise the --changed cells) and the
#      other probes' cells the change reaches (`matrix-cells-for.sh --probe-cells`: the cells each changed file's arm names, every
#      cell of a probe that alone guards a file whose arm names none (LibraryOps.cs: probe-libops.js), an edited probe's
#      added and edited cells; never the whole of a probe the branch edits, that is the nightly run's: a sweep of set-up
#      every cell names, in more than 4 probes or the same lines in two or more, runs each one's first cell under
#      --skip-matrix). Under --skip-matrix (a day landing) the run has a budget, LIASCAPE_LAND_CELL_BUDGET seconds (600):
#      the parts it hasn't finished by then are stopped, named and left to the nightly run like a sweep's probes, and
#      the landing goes on; a cell that failed before the cut goes to the nightly too, with its failure noted, unless the
#      change edits it (scripts/edited-cells.py), which stops the landing. Each entry is judged
#      as a run of its own. A few failed cells run again, each on one stack of the same tree after the cells its stack
#      ran before it in the run (the last 24, read from the run's log) and the cells the change edits, any of which may
#      leave state behind: all passing again are load flakes (named here and in the last line, logged by
#      scripts/flake-log.sh) and the landing goes on. It stops on one that fails, errors or doesn't run again, on a cell
#      the change itself adds or edits (scripts/edited-cells.py), on more failed cells than flakes come in, and on a run
#      that ended before its last cell;
#   5. the local CodeRabbit review (`coderabbit review --agent --base <branch>`), saved for the lander; findings stop
#      the landing until they are judged (`--reviewed` reuses the saved review of the same diff, byte for byte:
#      scripts/land-agent-diff-id.py); no completed review (its rate limit, a missing or failing CLI, a review
#      without its closing record) refuses with nothing landed: wait for the limit (`coderabbit usage`) and run again,
#      or `--skip-review <why>` where that is allowed. With
#      --pr-review <N> a complete CodeRabbit review of GitHub PR N, of this very change, stands for the local one and is
#      judged the same way (scripts/land-agent-pr-review.py: stale, partial, skipped or rate-limited refuses with exit 6);
#      when a local review will be needed, `coderabbit usage --agent` (its includedReviews.remaining, a rolling hour) is
#      read before the builds: no slot free stops at once with exit 6 and nothing built; an unreadable answer goes on;
#   6. scripts/land.sh (fast-forward, check-rules, push unless LAND_NO_PUSH=1), handed the commit the checks and the
#      review were of: a commit made in the worktree since (or during the review) refuses with nothing landed; a
#      change to src/player or src/tray then starts the dev stack's native builds in the landed checkout
#      (scripts/dev/native-builds.sh --background);
#   7. the worktree and its branch removed by `git worktree remove` / `git branch -d`, which refuse to lose work (a
#      locked worktree, its agent maybe still running, is left for scripts/reap-worktrees.sh).
# Never stashes, never `add -A` / `commit -a`, never force-pushes; the only files it deletes are the landed worktree's,
# through git.
#
#   bash scripts/land-agent.sh <worktree> [options]
#     --report <file>       the agent's report, checked for leftovers docs/TODO.md doesn't carry
#     --ack <reason>        land despite those leftovers (the reason is printed for the night notes)
#     --reviewed            the saved CodeRabbit findings for this diff were judged: land without a new review
#     --skip-review <why>   land with no CodeRabbit review, the reason printed: for a nightly run or the owner, when the
#                           review can't be had (exit 6); never to save the time of one
#     --pr-review <N>       the review is CodeRabbit's on GitHub PR N (gh), when the local CLI's limit is spent: its head
#                           or diff must be this branch's, its review complete; saved and judged like a local one
#     --matrix-result <f>   a full matrix run's output (its MATRIX line with fail=0 error=0 setup=0), newer than the head
#     --skip-matrix <why>   no full UI matrix run for a FULL verdict and no whole probes for a sweep (left to a nightly
#                           run; say why); the other probes' cells the change reaches, a swept probe's first cell and a
#                           verdict's changed cells still run, within the budget (LIASCAPE_LAND_CELL_BUDGET)
#     --keep                land, but leave the worktree and its branch
#     --branch <name>       the branch to land on (default lp-player)
#     --dry-run             print the steps and the read-only findings; change nothing
#     --jobs <n>            the UI run's parallel stacks (default 4: the SSD that holds / overheats under a sustained
#                           6; the test lock waits for it to cool between runs)
#   LIASCAPE_LAND_CELL_BUDGET=<s> (default 600, 0 = none): under --skip-matrix, the UI run's budget (test-ui-matrix.sh
#   --budget). LAND_NO_PUSH=1 is passed on to land.sh. LAND_AGENT_STATE=<dir>: where reviews, matrix logs and stamps go (default
#   <git common dir>/land-agent). For tests, each step's command (run with `bash -c` in the worktree):
#   LAND_AGENT_UI_CMD, LAND_AGENT_BACKEND_CMD, LAND_AGENT_RULES_CMD, LAND_AGENT_MATRIX_CMD (the matrix script; its
#   arguments are appended), LAND_AGENT_CODERABBIT (the CLI), LAND_AGENT_NATIVE_CMD (run in the landed checkout), LAND_AGENT_NPM_CMD (npm ci, run in app/ui or app/shell after
#   a rebase that changed that lock or where node_modules is missing).
# Exit: 0 landed (or a clean dry run); 1 usage or a failed check; 3 a code conflict; 4 CodeRabbit findings to judge;
#   5 leftovers docs/TODO.md doesn't carry; 6 no completed CodeRabbit review (rate limit, CLI missing or failing).
#   Guard: scripts/test-land-agent.sh
set -euo pipefail
usage() { sed -n '/^#   bash scripts\/land-agent.sh/,/^#   Guard: scripts/p' "${BASH_SOURCE[0]}" | sed 's/^# \{0,1\}//' >&2; exit 1; }
say() { echo "land-agent: $*"; }
die() { echo "land-agent: $*" >&2; exit "${2:-1}"; }

wt="" report="" ack="" reviewed=0 skip_review="" pr_review="" matrix_result="" skip_matrix="" keep=0 branch=lp-player dry=0 jobs=4
while [ $# -gt 0 ]; do
  case "$1" in
    --report) report=${2:?--report needs a file}; shift ;;
    --ack) ack=${2:?--ack needs a reason}; shift ;;
    --reviewed) reviewed=1 ;;
    --skip-review) skip_review=${2:?--skip-review needs a reason}; shift ;;
    --pr-review) pr_review=${2:?--pr-review needs a PR number}; shift ;;
    --matrix-result) matrix_result=${2:?--matrix-result needs a file}; shift ;;
    --skip-matrix) skip_matrix=${2:?--skip-matrix needs a reason}; shift ;;
    --keep) keep=1 ;;
    --branch) branch=${2:?--branch needs a name}; shift ;;
    --dry-run) dry=1 ;;
    --jobs) jobs=${2:?--jobs needs a number}; shift ;;
    -h|--help) usage ;;
    -*) echo "land-agent: unknown option $1" >&2; usage ;;
    *) [ -z "$wt" ] || usage; wt=$1 ;;
  esac
  shift
done
[ -n "$wt" ] || usage
case "$jobs" in ''|*[!0-9]*|0) die "--jobs wants a positive number" ;; esac
budget=${LIASCAPE_LAND_CELL_BUDGET:-600}
case "$budget" in ''|*[!0-9]*) die "LIASCAPE_LAND_CELL_BUDGET wants seconds (0 = none)" ;; esac
# a PR's review stands in for the local one, never for none: both together would say the branch was and wasn't reviewed
[ -z "$pr_review" ] || [ -z "$skip_review" ] || die "--pr-review and --skip-review together: --pr-review is a review, --skip-review none"
[ -z "$pr_review" ] || [[ "$pr_review" =~ ^[1-9][0-9]*$ ]] || die "--pr-review needs a PR number, not $pr_review"
[ -z "$report" ] || [ -r "$report" ] || die "can't read the report $report"
[ -z "$matrix_result" ] || [ -r "$matrix_result" ] || die "can't read the matrix result $matrix_result"

root=$(git -C "$(dirname "${BASH_SOURCE[0]}")/.." rev-parse --show-toplevel)
[ -d "$wt" ] || die "no such worktree: $wt"
wt=$(cd "$wt" && git rev-parse --show-toplevel)
[ "$wt" != "$root" ] || die "give the agent's worktree, not the main checkout"
common() { (cd "$1" && cd "$(git rev-parse --git-common-dir)" && pwd -P); }
[ "$(common "$wt")" = "$(common "$root")" ] || die "$wt is not a worktree of $root"
br=$(git -C "$wt" symbolic-ref --short -q HEAD) || die "$wt has no branch checked out (a detached HEAD)"
[ "$br" != "$branch" ] || die "$wt has $branch itself checked out"
git -C "$root" rev-parse -q --verify "refs/heads/$branch" >/dev/null || die "no branch $branch"
state=${LAND_AGENT_STATE:-$(common "$root")/land-agent}
name=${wt##*/}

dirty=$(git -C "$wt" status --porcelain --untracked-files=no)
new=$(git -C "$wt" ls-files --others --exclude-standard)
[ -z "$dirty" ] || die "$wt has uncommitted tracked changes — the agent commits or drops them first:
$dirty"
[ -z "$new" ] || die "$wt has files git doesn't track or ignore — commit or delete them first (removing the worktree would lose them):
$new"
[ -z "$(git -C "$root" status --porcelain --untracked-files=no)" ] || die "$root has uncommitted tracked changes — they'd block the fast-forward"
[ "$(git -C "$root" symbolic-ref --short -q HEAD)" = "$branch" ] || die "$root doesn't have $branch checked out"
[ -n "$(git -C "$root" config merge.liascape-docs.driver)" ] ||
  say "warning: the docs merge driver isn't set in this clone (bash scripts/setup-clone.sh): TODO / decisions edits on both sides will stop the rebase"

if [ "$dry" = 1 ]; then
  base=$(git -C "$wt" merge-base HEAD "$branch")
  say "dry run for $name ($br): $(git -C "$wt" rev-list --count "$base..HEAD") commit(s) over $branch"
  git -C "$wt" log --oneline "$base..HEAD" | sed 's/^/    /'
else
  mkdir -p "$state"
fi

# ---- 1. rebase -------------------------------------------------------------------------------------------------------
# $at: the commit the checks, the matrix and the review are of, from the rebase on. The worktree must stay there until
# land.sh (which is handed it and refuses any other head): a commit made in it meanwhile would land unchecked and
# unreviewed. Guard: scripts/test-land-agent.sh § 7c (a commit in the worktree while the review is read)
at=""
stay() {  # <what was running>
  local now; now=$(git -C "$wt" rev-parse HEAD)
  [ -z "$at" ] || [ "$now" = "$at" ] ||
    die "$wt moved from ${at:0:8} to ${now:0:8} $1: that commit was never checked or reviewed — nothing landed; run this again"
}
rebase() {
  if [ "$dry" = 1 ]; then say "would rebase $br onto $branch ($(git -C "$root" rev-parse --short "$branch"))"; return; fi
  stay "during the checks"
  local before; before=$(git -C "$wt" rev-parse HEAD)
  if ! git -C "$wt" rebase -q "$branch" >"$state/$name-rebase.log" 2>&1; then
    local files; files=$(git -C "$wt" diff --name-only --diff-filter=U 2>/dev/null || true)
    git -C "$wt" rebase --abort 2>/dev/null || true
    die "rebasing $br onto $branch conflicts in:
$(printf '%s\n' "$files" | sed 's/^/    /')
nothing moved (git's output: $state/$name-rebase.log): hand the conflict back to the agent (rebase $wt onto $branch and resolve it there), then run this again" 3
  fi
  at=$(git -C "$wt" rev-parse HEAD)
  say "rebased onto $branch ($(git -C "$root" rev-parse --short "$branch")): $(git -C "$wt" rev-list --count "$branch..HEAD") commit(s) to land"
  install_packages "$before"
}
# The worktree's own node_modules predate the rebase: npm ci in app/ui and app/shell when the rebase changed that lock or
# node_modules is missing, else nothing (the UI build + lint would otherwise run against stale packages). A marker in the state
# dir (per worktree and package) stands from before the install until it succeeds: a failed `npm ci` can leave node_modules
# behind, and the next attempt sees the rebase done and the lock unchanged, so it would check against stale packages.
# Guard: scripts/test-land-agent.sh § 7e, 7f
install_packages() {  # <head before the rebase>
  local d pending todo=()
  # every marker first: an install that fails stops the landing before the next package is looked at, and the next attempt
  # sees the rebase done and that package's lock unchanged
  for d in app/ui app/shell; do
    [ -f "$wt/$d/package-lock.json" ] || continue
    pending="$state/$name-npm-pending-${d//\//-}"
    if [ -e "$pending" ] || [ ! -e "$wt/$d/node_modules" ] || ! git -C "$wt" diff --quiet "$1" HEAD -- "$d/package-lock.json"; then
      if [ "$dry" != 1 ]; then mkdir -p "$state"; : > "$pending"; fi
      todo+=("$d")
    fi
  done
  for d in "${todo[@]}"; do
    run_in_wt "npm ci in $d" "cd $d && $npm_cmd"
    rm -f "$state/$name-npm-pending-${d//\//-}"
  done
}

# ---- 2. the report's leftovers -----------------------------------------------------------------------------------------
# A line that names something left undone (or a list under such a heading) is carried when one docs/TODO.md item holds
# three of its four rarest words (rarest = in the fewest items; two of two or three); a line with none is not.
leftovers() {  # <report> <todo>: prints the leftovers the TODO doesn't carry; exit 5 when there are any
  python3 -I - "$1" "$2" <<'PY'
import re, sys
rep = open(sys.argv[1], encoding="utf-8", errors="replace").read().splitlines()
try: todo = open(sys.argv[2], encoding="utf-8", errors="replace").read().splitlines()
except OSError: todo = []
TOK = re.compile(r"[a-z0-9][a-z0-9_.:/'-]*[a-z0-9]")
def stem(t):  # hook / hooks / hook's are one word; paths and cell names stay as written
    t = t.strip("'")
    if t.endswith("'s"): t = t[:-2]
    return t[:-1] if len(t) > 4 and t.endswith("s") and not t.endswith("ss") and not re.search(r"[:/._]", t) else t
def toks(s): return {stem(t) for t in TOK.findall(s.lower())}
items, cur = [], None
for ln in todo:
    if re.match(r"\s*(\d+\.|[-*]) \[[ x]\]", ln): cur = [ln]; items.append(cur)
    elif ln.startswith("#") or not ln.strip(): cur = None
    elif cur is not None: cur.append(ln)
items = [toks(" ".join(i)) for i in items]
TRIG = re.compile(r"(?i)(\bleft\s*[:—–-]|\bleft (to do|undone|over|open|for)\b|what'?s left|\b(is|are|was|remains?|still) left\b"
                  r"|\bleftovers?\b|\bfollow[- ]?ups?\b|\bundone\b|\bunfinished\b|\bout of scope\b|\bdeferred\b"
                  r"|\bnot (yet )?(done|built|implemented|fixed|wired|covered|handled|finished|addressed)\b"
                  r"|\bstill (to do|open|missing|needs?|to be|fails?|failing|broken|flaky)\b|\bwhat remains\b|\bremains (to|open|undone)\b"
                  r"|\bremaining (work|parts?|items?|steps?|bits?)\b)")
NEG = re.compile(r"(?i)\b(nothing|none|no|zero|without)\b[^.;]{0,25}\b(left|leftovers?|follow[- ]?ups?|remain\w*|undone|unfinished|open)\b")
HEAD = re.compile(r"^\s*(#+\s+.*|\*\*[^*]+\*\*\s*:?|[^.!?]{1,40}:(\*\*)?)\s*$")
LIST = re.compile(r"^\s*([-*•]|\d+[.)])\s+")
STOP = set("""that this with from have been were will would should could they them their there then than when what which
while into onto over under about after before because also just only still left part parts done undone follow followup
follow-up follow-ups leftover leftovers item items todo queue queued later work needs need make made more most some such
each every other same does doesn't didn't isn't aren't wasn't can't won't it's here where like very much many able being
both either those these your owner agent report branch commit commits test tests file files line lines code change
changes remaining remains deferred unfinished scope yet built implemented fixed wired covered handled finished addressed
open missing step steps bits want wants into once case cases thing things time pass passes fail fails""".split())
def cands(s):
    out = []
    for t in toks(TRIG.sub(" ", s)):
        if t in STOP: continue
        if re.search(r"[:/._]", t) or (len(t) >= 4 and not t.isdigit()): out.append(t)
    return out
def live(s): return bool(TRIG.search(s)) and not NEG.search(s)
# what to judge: a line naming a leftover, and each list item under a heading or label naming leftovers (an indented
# continuation of a wrapped item joins it)
entries, under = [], False
for ln in rep:
    s = ln.strip()
    if not s: continue
    is_list = bool(LIST.match(ln))
    if s.startswith("#") or (not is_list and HEAD.match(s)):
        under = live(s)
        if under and len(cands(s)) >= 2: entries.append(s)
        continue
    if under and is_list:
        if not NEG.search(s): entries.append(s)
        continue
    if under and ln[:1] in " \t" and entries: entries[-1] += " " + s; continue
    under = False
    if live(s): entries.append(s)
df = {}
def freq(w):
    if w not in df: df[w] = sum(1 for i in items if w in i)
    return df[w]
found, seen = [], set()
for s in entries:
    if s in seen: continue
    seen.add(s)
    c = sorted(set(cands(s)), key=lambda w: (freq(w), -len(w)))[:4]
    # carried: one item holds 3 of the 4 rarest (2 of 2 or 3, 1 of 1): two common words meet in many items
    if c and max(sum(w in i for w in c) for i in items or [set()]) >= min(len(c), max(2, -(-3 * len(c) // 5))): continue
    found.append(f"    {s[:160]}\n        rarest words: {', '.join(c) if c else '(none)'}")
if found: print("\n".join(found))
sys.exit(5 if found else 0)
PY
}
check_report() {
  [ -n "$report" ] || return 0
  local out rc=0
  out=$(leftovers "$report" "$wt/docs/TODO.md") || rc=$?
  if [ "$rc" = 0 ]; then say "the report's leftovers are all in docs/TODO.md"; return 0; fi
  [ "$rc" = 5 ] || die "the report check failed (exit $rc)"
  echo "land-agent: the report names parts left over that docs/TODO.md doesn't carry:"
  echo "$out"
  if [ -n "$ack" ]; then say "landing anyway (--ack): $ack"; return 0; fi
  [ "$dry" = 1 ] && { say "(dry run: a real run stops here)"; return 0; }
  die "queue them in docs/TODO.md (a commit in $wt, or on $branch), or pass --ack '<why they need no item>'" 5
}

# ---- 3. builds, lint, rules ----------------------------------------------------------------------------------------------
run_in_wt() {  # <label> <command>
  if [ "$dry" = 1 ]; then say "would run $1: $2"; return 0; fi
  say "$1 …"
  local log; log="$state/$name-$(echo "$1" | tr -c 'a-zA-Z0-9\n' '-').log"
  if (cd "$wt" && bash -c "$2") >"$log" 2>&1; then say "$1: ok"
  else tail -n 30 "$log" | sed 's/^/    /' >&2; die "$1 failed (full output: $log)"; fi
}
docs_only() {
  local f
  while IFS= read -r f; do
    case "$f" in docs/*|.claude/*|*.md|'') ;; *) return 1 ;; esac
  done < <(git -C "$wt" diff --name-only "$(git -C "$wt" merge-base HEAD "$branch")" HEAD)
}
if command -v nix >/dev/null 2>&1 && [ -f "$root/flake.nix" ]; then devsh="env -u LD_LIBRARY_PATH nix develop -c"; else devsh=""; fi
# npm ci runs inside app/ui or app/shell (install_packages): name the lock wrapper by the worktree's absolute path,
# a relative scripts/test-lock.sh is not found there. Guard: scripts/test-land-agent.sh § 7e
npm_cmd=${LAND_AGENT_NPM_CMD:-"bash $(printf '%q' "$wt")/scripts/test-lock.sh $devsh npm ci --no-audit --no-fund"}
ui_cmd=${LAND_AGENT_UI_CMD:-"bash scripts/test-lock.sh $devsh bash -c 'cd app/ui && npm run build && npm run lint'"}
# No build server: VBCSCompiler / an MSBuild node outlive the build and keep the caller's open fds (a `flock` around the
# landing), so the next landing waits on a lock nothing uses. Guard: scripts/test-land-agent.sh § 7c
backend_cmd=${LAND_AGENT_BACKEND_CMD:-"DOTNET_CLI_USE_MSBUILD_SERVER=0 bash scripts/test-lock.sh $devsh dotnet build src/backend -p:UseSharedCompilation=false -nodeReuse:false"}
rules_cmd=${LAND_AGENT_RULES_CMD:-"bash scripts/check-rules.sh"}
checks() {
  if docs_only; then say "docs-only change: no builds"
  else run_in_wt "UI build + lint" "$ui_cmd"; run_in_wt "backend build" "$backend_cmd"; fi
  run_in_wt "check-rules" "$rules_cmd"
}

# ---- 4. the UI matrix ----------------------------------------------------------------------------------------------------
# The matrix takes the test lock itself but needs the dev shell for dotnet, ffmpeg and the player's native deps.
matrix_cmd=${LAND_AGENT_MATRIX_CMD:-"$devsh bash scripts/test-ui-matrix.sh"}
passing() { grep -E '^MATRIX ' "$1" | tail -n 1 | grep -qE ' fail=0 error=0 .*setup=0'; }
# another probe prints no MATRIX line: its exit code says, with at least one PASS (an --only that matched nothing
# proved nothing) and no FAIL / ERROR cell; probe-plmenu.js prints one PROBE_<NAME> PASS for the whole
probe_passing() { grep -qE '^(PASS |PROBE_[A-Z]+ PASS)' "$1" && ! grep -qE '^((FAIL|ERROR) |PROBE_[A-Z]+ FAIL)' "$1"; }
# The most failed cells a run may have and still be judged by reruns: the full runs on record (850 cells) that lost cells to
# load lost 1 to 4 of them, the one run that was really off lost 28. More is a broken tree or an overloaded machine, and
# each rerun is a whole stack's start-up. Guard: scripts/test-land-agent.sh § 5e
MAX_RERUNS=6
# A failed run whose every cell had its say (else a crash could hide the cells after it): exit 1, a summary whose failures
# are exactly the named cells, nothing outside a cell (an ERROR line of a probe is its set-up or its timeout).
run_complete() {  # <log> <exit code> <probe or empty> <number of failed cells>
  [ "$2" = 1 ] || return 1
  if [ -n "$3" ]; then
    grep -qE '^(ERROR|FAIL +(the )?probe( |:))' "$1" && return 1
    [ "$(grep -E '^[A-Z]+ (pass=[0-9]+ fail=[0-9]+|[0-9]+/[0-9]+ passed)$' "$1" | tail -n 1 \
      | awk '{ if (sub(/^fail=/, "", $3)) print $3; else { split($2, a, "/"); print a[2] - a[1] } }')" = "$4" ]
  else
    grep -q '^ERROR:' "$1" && return 1
    [ "$(grep -E '^MATRIX ' "$1" | tail -n 1 | sed -nE 's/^MATRIX .*fail=([0-9]+) error=([0-9]+) .*setup=([0-9]+).*/\1 \2 \3/p' | awk '{print $1 + $2 + $3}')" = "$4" ]
  fi
}
# the rerun passed the cell: its PASS and no FAIL / ERROR / SETUP of it (a run that matched no cell, or skipped it,
# proves nothing). Judged by the cell alone; replay_complete judges the cells replayed before it.
rerun_passed() {  # <log> <cell>
  sed -nE 's/^PASS +//p' "$1" | grep -qxF -- "$2" && ! sed -nE 's/^(FAIL|ERROR|SETUP) +//p' "$1" | grep -qxF -- "$2"
}
# A replay stands for the run only when it recreated the state the run had: each cell it ran before the target printed a
# PASS (or KNOWN), or a FAIL when that cell failed in the run too ($3, one a line). An ERROR / SETUP, a FAIL the run didn't
# have, or no result at all means that cell didn't do what it did before, so the target's pass proves nothing: not a load
# flake (testing.md § A red result: passed again after the cells its stack ran before it). Prints the first offender.
# Guard: scripts/test-land-agent.sh § 5i
replay_complete() {  # <replay log> <the cells it ran before the target, one a line> <the cells that failed in the run>
  local p w
  while IFS= read -r p; do
    [ -n "$p" ] || continue
    for w in ERROR SETUP; do
      sed -nE "s/^$w +//p" "$1" | grep -qxF -- "$p" && { echo "$p ($w in the replay)"; return 1; }
    done
    sed -nE 's/^(PASS|KNOWN) +//p' "$1" | grep -qxF -- "$p" && continue
    if sed -nE 's/^FAIL +//p' "$1" | grep -qxF -- "$p"; then
      grep -qxF -- "$p" <<<"$3" && continue
      echo "$p (failed in the replay, passed in the run)"; return 1
    fi
    echo "$p (no result in the replay)"; return 1
  done <<<"$2"
}
# A cell the change leaves alone can still fail for it: an earlier cell of its stack (one the change leaves alone too) may
# now leave state behind that fails it. So the rerun replays what its stack ran before it in the run, read from the plan
# run's whole log ($planlog): its `== plan:` header names each unit (`   [n] <probe> <i/N> …`, one stack's share of one
# entry) and every unit's own lines follow prefixed "[n] ", each cell's result in the order it ran. An entry's own log
# (judge's) is its summary, in no running order. Only the last PRECEDING_MAX of them: each cell's reset() restores the
# run's baseline settings, so what a cell leaves behind is mostly read by the next few; and 6 reruns (MAX_RERUNS) × 24 =
# 144 replayed cells, about one stack's share of a full matrix run (850 cells over 6 stacks), so the worst landing pays
# one more stack's run, not another whole matrix. Guard: scripts/test-land-agent.sh § 5i
PRECEDING_MAX=24
planlog=""
# Exit 2 when the cell's own failed line isn't in the log (the format moved on): nothing is printed then, as for a cell that
# ran first in its stack (exit 0), and the caller says so rather than replay nothing in silence.
preceding_cells() {  # <the plan run's log> <the entry's probe file> <cell>: one a line, in the order they ran
  awk -v cell="$3" -v probe="$2" -v max="$PRECEDING_MAX" '
    /^== plan:/ { inhdr = 1; next }
    inhdr && match($0, /^   \[[0-9]+\] /) { split(substr($0, RLENGTH + 1), w, " "); u = substr($0, 5, RLENGTH - 6); if (w[1] == probe) mine[u] = 1; next }
    { inhdr = 0 }
    match($0, /^\[[0-9]+\] /) {
      s = substr($0, 2, RLENGTH - 3); if (!(s in mine)) next
      line = substr($0, RLENGTH + 1)
      if (probe != "probe-matrix.js") { if (!match(line, /^(PASS|FAIL|ERROR) +/)) next }
      else if (!match(line, /^(PASS|FAIL|ERROR|SETUP|KNOWN) +/) || index(line, " × ") == 0) next
      res = substr(line, 1, 4); name = substr(line, RLENGTH + 1)
      if (name == cell && res != "PASS" && res != "KNOW") {
        from = n[s] - max + 1; if (from < 1) from = 1
        for (i = from; i <= n[s]; i++) print ran[s, i]
        found = 1; exit
      }
      ran[s, ++n[s]] = name
    }
    END { exit found ? 0 : 2 }' "$1"
}
# The stamp of a passed run: the head, which run it was (a probe's file, full, changed) and the arguments that picked its cells.
# One keyed by the head alone would stand for a run of other cells of the same probe (named ones for a whole run, or the reverse).
# Guard: scripts/test-land-agent.sh § 5c (stamps)
selkey() { printf '%s' "$*" | sha1sum | cut -c1-10; }
stamp() {  # <head> <label> <the run's arguments…>
  local h=$1 l=$2; shift 2; echo "$state/matrix-$h.$l.$(selkey "$@").ok"
}
# A probe run of named cells (--only) passed only if every cell the regex names printed its PASS: a probe that exits 0 after
# its first cell, or skips one, proves nothing for the rest. The names are the probe's own list (arm-cell-counts.py --names).
# $ran_exempt (one cell a line): cells that failed in this run and passed run again alone, so the log has no PASS for them.
# Guard: scripts/test-land-agent.sh § 5c (a failed cell beside a cell that never ran)
ran_exempt=""
selected_ran() {  # <log> <probe> <the run's arguments…>
  local log=$1 probe=$2 only="" a prev=""; shift 2
  for a in "$@"; do [ "$prev" != --only ] || only=$a; prev=$a; done
  [ -n "$only" ] || return 0
  local names missing="" c
  names=$(python3 -I "$root/scripts/arm-cell-counts.py" --names "$probe" "$only" "$wt" 2>&1) \
    || die "can't tell which cells '$only' selects in $probe: $names"
  while IFS= read -r c; do
    [ -z "$ran_exempt" ] || ! grep -qxF -- "$c" <<<"$ran_exempt" || continue
    sed -nE 's/^PASS +//p' "$log" | grep -qxF -- "$c" || missing+="${missing:+, }$c"
  done <<<"$names"
  [ -z "$missing" ] || die "$probe exited 0 but printed no PASS for ${missing} (of the cells '$only' selects; $log): a run that stopped early or skipped a cell proves nothing for it"
}
flakes=""
swept_left=()   # the probes a sweep leaves to the nightly run (sweep, record_sweep, the summary)
cut_left=()     # the parts (probe files) the day budget cut, left to the nightly run the same way (matrix, record_sweep)
cut_failed=()   # "<probe> <cell>: failed before the cut", for the record and the summary
left_list() { printf '%s\n' "$@" | sort -u | paste -sd, | sed 's/,/, /g'; }
escape_re() { printf '%s' "$1" | sed 's/[][\\.*+?^${}()|/]/\\&/g'; }
# the largest private screen a probe's file asks for (probe-sidebar's look:strip:1920x1080 proves nothing on the default
# 1400x900), unless the lander set one; the matrix's own cells take the run's (empty: the lander's or the default)
screen_of() {
  [ "$1" != probe-matrix.js ] || return 0
  echo "${LIASCAPE_MATRIX_SCREEN:-$(grep -oE 'LIASCAPE_MATRIX_SCREEN=[0-9]+x[0-9]+' "$wt/app/shell/$1" 2>/dev/null \
    | sed 's/.*=//' | awk -Fx '$1 * $2 > a { a = $1 * $2; s = $0 } END { print s }' || true)}"
}
# One entry of the landing's run judged, its failed cells run again alone; 0 = passed (maybe with flakes). The entry's
# arguments are what a run of it alone would take (--probe <file> --only <cells>, --changed <base>, none for the full
# matrix): its stamp is keyed by them and a probe's --only names the cells that must each print a PASS.
judge() {  # <label> <its log> <its exit code> <the entry's arguments…>
  local label=$1 log=$2 rc=$3; shift 3
  # a probe other than probe-matrix.js (label = its file): its own pass test, cell names and log, the reruns in it
  local probe="" pass=passing cellre='^(FAIL|ERROR|SETUP) .+ × .+' screen=""
  case "$label" in probe-*.js) probe=$label; pass=probe_passing; cellre='^FAIL +[^ :]'; screen=$(screen_of "$probe") ;; esac
  mx() { (cd "$wt" && if [ -n "$screen" ]; then LIASCAPE_MATRIX_SCREEN=$screen bash -c "$1"; else bash -c "$1"; fi); }
  local head; head=$(git -C "$wt" rev-parse HEAD)
  if [ "$rc" = 0 ] && "$pass" "$log"; then
    [ -z "$probe" ] || selected_ran "$log" "$probe" "$@"
    say "${probe:-matrix}: $(if [ -n "$probe" ]; then echo "$(grep -cE '^(PASS |PROBE_[A-Z]+ PASS)' "$log") cell(s) passed"; else grep -E '^MATRIX ' "$log" | tail -n 1; fi)"
    : > "$(stamp "$head" "$label" "$@")"; return 0; fi
  grep -q '^FAIL real network' "$log" && die "the matrix reached a real server (see $log)"
  # the cells a changed file's arm or an edited cell names, gone from the probe: the run proved nothing
  [ -z "$probe" ] || [ "$rc" != 0 ] || grep -qE '^(PASS|FAIL|ERROR) |^PROBE_[A-Z]+ ' "$log" \
    || die "$probe: the cells this change needs matched none (a name scripts/matrix-cells-for.sh or scripts/edited-cells.py gives that the probe no longer has; see $log)"
  local cells; cells=$(grep -E "$cellre" "$log" | grep -v '^FAIL real network' | sed -E 's/^(FAIL|ERROR|SETUP) +//' | sort -u || true)
  [ -n "$cells" ] || { tail -n 20 "$log" | sed 's/^/    /' >&2; die "the matrix failed without naming a cell (exit $rc; $log)"; }
  local n; n=$(wc -l <<<"$cells")
  local named; named=$(sed 's/^/    /' <<<"$cells")
  run_complete "$log" "$rc" "$probe" "$n" || { tail -n 20 "$log" | sed 's/^/    /' >&2; die "the run ended before its last cell (exit $rc; $log), so no rerun can stand for it; it had failed:
$named"; }
  [ "$n" -le "$MAX_RERUNS" ] || die "$n cells failed, more than the $MAX_RERUNS a run loses to load (see $log):
$named"
  local edited; edited=$(cd "$wt" && python3 -I "$root/scripts/edited-cells.py" "app/shell/${probe:-probe-matrix.js}" "$mxbase" <<<"$cells") || die "scripts/edited-cells.py failed"
  [ -z "$edited" ] || die "the change adds or edits these failed cells: they have to pass in the whole run (see $log):
$(sed 's/^/    /' <<<"$edited")"
  # a cell the change edits may leave state behind that fails a later one: each rerun selects them too, and a probe runs
  # what it selects in its own order, so those before the failed cell run before it, as in the whole run, and the rerun
  # fails if they do (testing.md § A red result: order-dependent). Guard: scripts/test-land-agent.sh § 5e
  local before; before=$(cd "$wt" && python3 -I "$root/scripts/edited-cells.py" --patterns "app/shell/${probe:-probe-matrix.js}" "$mxbase") \
    || die "scripts/edited-cells.py failed"; [ -z "$before" ] || before=$(tr '\n' '|' <<<"$before")
  say "${probe:-matrix}: $(grep -E '^(MATRIX|[A-Z]+) (pass=|[0-9]+/)' "$log" | tail -n 1 || echo "exit $rc") — running the failed cells again, each on one stack after the cells its stack ran before it (at most $PRECEDING_MAX)${before:+ and the cells the change edits}"
  local c p real="" flaky="" alone prev sel gap
  while IFS= read -r c; do
    alone="$state/matrix-$head-alone.log"
    prev=$(preceding_cells "$planlog" "${probe:-probe-matrix.js}" "$c") || { prev=""
      echo "land-agent: warning: $c: the earlier-cells parse found no result line for it in $planlog, so its rerun replays only the cells the change edits (if any), not the cells its stack ran before it (has the run's output format changed?)"; }
    # the cell itself last (the stub reruns in the order given; a real probe runs what it selects in its own order, the
    # whole run's)
    sel=$( { printf '%s' "$before" | tr '|' '\n'; [ -z "$prev" ] || while IFS= read -r p; do escape_re "$p"; echo; done <<<"$prev"; } \
      | grep -v '^$' | grep -vxF -- "$(escape_re "$c")" | awk '!seen[$0]++' | tr '\n' '|' || true)
    mx "$matrix_cmd --no-build --jobs 1 ${probe:+--probe $(printf '%q' "$probe") }--only $(printf '%q' "^${sel:+(}${sel}$(escape_re "$c")${sel:+)}\$")" >"$alone" 2>&1 </dev/null || true
    if rerun_passed "$alone" "$c"; then
      if gap=$(replay_complete "$alone" "$prev" "$cells"); then flaky+="$c"$'\n'
      else real+="    $c: passed, but the cells replayed before it didn't all run as in the run — $gap"$'\n'; fi
    else real+="    $c"$'\n'; fi
  done <<<"$cells"
  [ -z "$flaky" ] || { echo "land-agent: passed again (load flakes; the run's parallel stacks load the machine):"; printf '%s' "$flaky" | sed 's/^/    /'; }
  [ -z "$real" ] || die "these cells fail again on one stack after the cells run before them (or don't run, or pass after a replay that didn't complete) — the change's failure, maybe order-dependent (see $log):
$real"
  while IFS= read -r c; do
    flakes+="${flakes:+, }${probe:+$probe }$c"
    FLAKE_LOG="$state/flakes.tsv" bash "$root/scripts/flake-log.sh" add landing "${head:0:12}" "${probe:-probe-matrix.js}" "$c" | sed 's/^/land-agent: /'
  done < <(printf '%s' "$flaky")
  # the cells that failed passed again; every other selected cell must have printed its PASS in the run, as on the direct path
  if [ -n "$probe" ]; then ran_exempt=$flaky; selected_ran "$log" "$probe" "$@"; ran_exempt=""; fi
  : > "$(stamp "$head" "$label" "$@")"
}
# A sweep: the branch edits set-up every cell of a probe names (a helper or constant they share; a line of the cell
# runner edits no cell: scripts/edited-cells.py) in many probes, so the --probe-cells lines select every cell of each, whole
# probes in all but name: 20 of them are over an hour on 4 stacks and past the run's 90-minute ceiling on the 2 a hot
# SSD allows. A sweep is more than SWEEP_MAX such probes (4: one whole probe a stack, the run about as long as its longest
# probe), or two or more whose edits are the same lines (a line every probe shares: what breaks one breaks each). Under
# --skip-matrix (by day) its whole probes are the nightly run's, like a FULL verdict's matrix: each swept probe runs its
# first and last cells (its one cell when it lists one): a broken shared line fails in the first, one that breaks only
# once the probe's state has built up in the last. The summary names the probes left, and a pushed landing records them
# in <state>/sweeps (`<commit> <date> <probe,…>`, tab-separated), which the nightly run reads to name a swept probe that
# fails first in its bisect (.claude/rules/testing.md § What runs when). Without --skip-matrix they all run now, in the
# one run. A probe the branch edits only some cells of, a new one and one a changed file's arm names keep their cells
# either way. Guard: scripts/test-land-agent.sh § 5g
SWEEP_MAX=4
cells_of() { python3 -I "$root/scripts/arm-cell-counts.py" --names "$1" "$2" "$wt" 2>/dev/null; }   # <probe> <regex>
sweep() {  # <base>: rewrites plist
  local base=$1 line p only all sel keys=() swept=() i=0 idx=()
  for line in "${plist[@]}"; do
    i=$((i + 1)); p=${line%%$'\t'*}; only=""; [ "$p" = "$line" ] || only=${line#*$'\t'}
    git -C "$wt" cat-file -e "$base:app/shell/$p" 2>/dev/null || continue   # new: every cell is new
    ! git -C "$wt" diff --quiet "$base" HEAD -- "app/shell/$p" || continue    # not edited: an arm's cells
    idx+=("$((i - 1))"); swept+=("$p|$only")
  done
  [ ${#swept[@]} -ge 2 ] || return 0   # one edited probe is never a sweep: no listing for an ordinary landing
  local kept=() kidx=() ends=() s n
  for n in "${!swept[@]}"; do
    s=${swept[$n]}; p=${s%%|*}; only=${s#*|}
    # every cell selected? A probe that can't list its cells (one judged whole) isn't swept: it runs as selected
    all=$(cells_of "$p" '.*') || continue; [ -n "$all" ] || continue
    if [ -n "$only" ]; then sel=$(cells_of "$p" "$only") || continue; [ "$(wc -l <<<"$sel")" -ge "$(wc -l <<<"$all")" ] || continue; fi
    kept+=("$p"); kidx+=("${idx[$n]}"); ends+=("$(printf '%s\n' "$(head -n 1 <<<"$all")" "$(tail -n 1 <<<"$all")" | uniq)")
    keys+=("$(git -C "$wt" diff -U0 "$base" HEAD -- "app/shell/$p" | grep -E '^[+-]' | grep -vE '^(\+\+\+|---) (a/|b/|/dev/null)' \
      | sed -E 's/^([+-])[[:space:]]+/\1/; s/[[:space:]]+$//' | grep -vxE '[+-]' | sort -u | sha1sum)")
  done
  local why=""
  if [ ${#kept[@]} -gt "$SWEEP_MAX" ]; then why="more than $SWEEP_MAX"
  elif [ ${#kept[@]} -ge 2 ] && [ "$(printf '%s\n' "${keys[@]}" | sort -u | wc -l)" = 1 ]; then why="the same lines in each"; fi
  [ -n "$why" ] || return 0
  if [ -z "$skip_matrix" ]; then
    say "${#kept[@]} edited probes select every cell ($why): all of them in this run; by day --skip-matrix leaves them to the nightly run"
    return 0
  fi
  say "${#kept[@]} edited probes select every cell ($why: ${kept[*]}): whole probes are the nightly run's (--skip-matrix: $skip_matrix); each runs its first and last cells now"
  local re c
  for n in "${!kept[@]}"; do
    re=""; while IFS= read -r c; do re+="${re:+|}$(escape_re "$c")"; done <<<"${ends[$n]}"
    [[ "${ends[$n]}" != *$'\n'* ]] || re="($re)"
    plist[${kidx[$n]}]="${kept[$n]}"$'\t'"^$re\$"
  done
  swept_left=("${kept[@]}")
}

# Every cell the landing needs, in ONE run over parallel stacks (test-ui-matrix.sh --plan, --jobs N): the matrix's (the
# verdict's changed cells, or the full run for a FULL verdict unless --skip-matrix), and the other probes' cells
# (`matrix-cells-for.sh --probe-cells`: what each changed file's arm names, an edited probe's added and edited cells).
# Never an edited probe whole: whole probes are the nightly run's (a sweep's: sweep above). Each entry is then judged as
# a run of its own.
# By day (--skip-matrix) the run gets $budget seconds of cells (test-ui-matrix.sh --budget: counted from its stacks'
# start, past it the running stacks stop the way a stopped run's do and nothing new starts). A wall-clock cap rather
# than a pick of cells by past durations: it needs no timing record, holds for new cells and a loaded machine alike,
# and the cells that did run are judged as before. A cut part is not a failure: it is named and left to the nightly run
# (recorded with a sweep's probes), and so is a cell of it that failed before the cut, its failure noted in the record
# (no rerun alone: that would spend time past the budget); only a failed cell the change edits stops the landing, since
# it has to pass in the whole run (judge). Guard: scripts/test-land-agent.sh § 5c, § 5f, § 5g, § 5h
matrix() {
  local base verdict probes head; base=$(git -C "$wt" merge-base HEAD "$branch"); head=$(git -C "$wt" rev-parse HEAD)
  mxbase=$base   # what judge compares the cells with
  swept_left=() cut_left=() cut_failed=()   # what a sweep and the budget leave to the nightly run
  verdict=$(bash "$wt/scripts/matrix-cells-for.sh" "$base" 2>/dev/null) || die "scripts/matrix-cells-for.sh failed in $wt"
  probes=$(bash "$wt/scripts/matrix-cells-for.sh" --probe-cells "$base" 2>/dev/null) || die "scripts/matrix-cells-for.sh --probe-cells failed in $wt"
  # each entry: its line of the plan, its label and the arguments a run of it alone would take (its stamp's key)
  local lines="" labels=() eargs=() p only line plist=()
  entry() { lines+="$1 ${2:--} ${3:--}"$'\n'; labels+=("$4"); eargs+=("$5"); }   # <probe> <screen> <--only> <label> <args, %q-quoted>
  case "$verdict" in
    NONE) ;;
    FULL)
      # --skip-matrix spares only this run: the other probes' cells and a verdict's changed cells are cheap and the
      # change's own. Guard: scripts/test-land-agent.sh § 5d
      if [ -n "$skip_matrix" ]; then say "no full UI matrix (--skip-matrix): $skip_matrix"
      elif [ -f "$(stamp "$head" full)" ]; then say "a full UI matrix already passed on ${head:0:8}"
      elif [ -n "$matrix_result" ] && [ "$(stat -c %Y "$matrix_result")" -gt "$(git -C "$wt" log -1 --format=%ct HEAD)" ] && passing "$matrix_result"; then
        say "the full UI matrix passed in $matrix_result (newer than ${head:0:8})"
      else
        [ -z "$matrix_result" ] || say "$matrix_result is older than ${head:0:8} or not a pass: running the full matrix"
        say "central files changed: the full UI matrix"; entry probe-matrix.js "" "" full ""
      fi ;;
    *) if [ -f "$(stamp "$head" changed --changed "$base")" ]; then say "the changed cells already passed on ${head:0:8}"
       else entry probe-matrix.js "" "$verdict" changed "--changed $(printf '%q' "$base")"; fi ;;
  esac
  # the other probes the change reaches: their cells are in no matrix run, the full one included. A line is a probe's file
  # name (every cell: a new probe, or a changed file only it guards whose arm names none) or <file><TAB><cells> (the cells
  # the changed files' arms and the probe's own edits name: --only). Guard: scripts/test-land-agent.sh § 5c
  [ -z "$probes" ] || mapfile -t plist <<<"$probes"
  [ ${#plist[@]} -eq 0 ] || sweep "$base"
  for line in "${plist[@]}"; do
    p=${line%%$'\t'*}; only=""; [ "$p" = "$line" ] || only=${line#*$'\t'}
    if [ -f "$(stamp "$head" "$p" --probe "$p" ${only:+--only "$only"})" ]; then say "$p already passed on ${head:0:8}"; continue; fi
    entry "$p" "$(screen_of "$p")" "$only" "$p" "--probe $(printf '%q' "$p")${only:+ --only $(printf '%q' "$only")}"
  done
  if [ ${#labels[@]} -eq 0 ]; then [ "$verdict" != NONE ] || [ -n "$probes" ] || say "the UI matrix covers nothing this changes"; return 0; fi
  local plan="$state/plan-$head.txt" log="$state/matrix-$head-plan.log" cmd b=0 bsaid
  [ -z "$skip_matrix" ] || b=$budget
  if [ "$b" -gt 0 ]; then bsaid="at most $b s of cells (LIASCAPE_LAND_CELL_BUDGET), the rest left to the nightly run"
  elif [ -n "$skip_matrix" ]; then bsaid="no budget for the cells (LIASCAPE_LAND_CELL_BUDGET=0)"
  else bsaid="no budget for the cells (no --skip-matrix)"; fi
  cmd="$matrix_cmd --jobs $jobs --plan $(printf '%q' "$plan")$([ "$b" = 0 ] || echo " --budget $b")"
  if [ "$dry" = 1 ]; then say "would run one UI run of these cells, $jobs stacks at a time, $bsaid ($matrix_cmd --jobs $jobs --plan <file>):"
    printf '%s' "$lines" | sed 's/^/    /'; return 0; fi
  printf '%s' "$lines" > "$plan"
  say "one UI run of ${#labels[@]} part(s), $jobs stacks at a time, $bsaid (output: $log) …"
  local rc=0; (cd "$wt" && bash -c "$cmd") >"$log" 2>&1 </dev/null || rc=$?
  planlog=$log   # what each failed cell's stack ran before it (preceding_cells)
  # each entry's verdict between its markers, judged like a run of its own
  local d="$state/plan-$head"; mkdir -p "$d"; rm -f -- "$d"/*
  awk -v d="$d" '/^=== (RESULT|CUT) / { f = d "/" $3 ".log"; printf "" > f; next }
    /^=== END / && f { sub(/^rc=/, "", $4); print $4 > (d "/" $3 ".rc"); close(f); f = ""; next }
    f { print > f }' "$log"
  # a run that failed while every entry passed failed outside them (a stack's start-up, a check after the entries): no
  # entry's verdict covers it. A nullglob array, not `compgen -G`: nixpkgs' bash (the dev shell's) has no programmable
  # completion: compgen is missing there and the check would never fire. Guard: scripts/test-land-agent.sh § 5c (in the dev shell)
  local rcs; shopt -s nullglob; rcs=("$d"/*.rc); shopt -u nullglob
  if [ "$rc" != 0 ] && [ ${#rcs[@]} -gt 0 ] && ! grep -qvxE '0|cut' "${rcs[@]}"; then
    tail -n 20 "$log" | sed 's/^/    /' >&2; die "the UI run failed outside its entries (exit $rc, every entry passed; $log)"; fi
  local i label elog erc
  for i in "${!labels[@]}"; do
    label=${labels[$i]}; p=$label; case "$label" in full|changed) p=probe-matrix.js ;; esac
    if [ ! -f "$d/$p.rc" ]; then tail -n 20 "$log" | sed 's/^/    /' >&2; die "the UI run gave no verdict for $p (exit $rc; $log)"; fi
    elog="$state/matrix-$head$([ "$p" = probe-matrix.js ] || echo "-$p").log"; mv -f "$d/$p.log" "$elog"
    erc=$(cat "$d/$p.rc")
    # cut by the budget: the nightly run's, its cells that failed before the cut too (noted), but one the change edits
    if [ "$erc" = cut ]; then
      local failed edited c
      failed=$(grep -E '^(FAIL|ERROR|SETUP) ' "$elog" | sed -E 's/^(FAIL|ERROR|SETUP) +//' | sort -u || true)
      if [ -n "$failed" ]; then
        edited=$(cd "$wt" && python3 -I "$root/scripts/edited-cells.py" "app/shell/$p" "$mxbase" <<<"$failed") || die "scripts/edited-cells.py failed"
        [ -z "$edited" ] || die "$p: the change adds or edits these cells, which failed before the cells' budget cut the run: they have to pass (see $log):
$(sed 's/^/    /' <<<"$edited")"
        while IFS= read -r c; do cut_failed+=("$p $c: failed before the cut"); done <<<"$failed"
        say "$p: failed before the cells' budget cut the run, left to the nightly: $(paste -sd, <<<"$failed" | sed 's/,/, /g')"
      fi
      cut_left+=("$p"); continue
    fi
    eval "judge \"\$label\" \"\$elog\" \"\$erc\" ${eargs[$i]}"
  done
  rm -f -- "$d"/*; rmdir "$d"
  [ ${#cut_left[@]} -eq 0 ] || say "the cells' budget ($b s) ran out: left to the nightly: $(left_list "${cut_left[@]}")"
}

# ---- 5. CodeRabbit ----------------------------------------------------------------------------------------------------
cr=${LAND_AGENT_CODERABBIT:-coderabbit}
# No completed review lands nothing: an unreviewed branch is what the review is there to stop. The ways out: run again
# once the CLI works (the limit frees hourly), or --skip-review <why> for a nightly run or the owner.
norev() { die "$1: no review, so nothing is landed — run again when it works, or --skip-review '<why>' where allowed" 6; }
# Stop before the builds when the CLI says no review slot is free: they would be heat for nothing. The signal is the CLI's
# own `usage --agent` record (includedReviews: remaining of limit in a rolling window, nextAvailableInMs); anything else
# (no CLI, an error, output that isn't that record) goes on and lets the real review decide.
slot_check() {
  [ "$dry" != 1 ] && [ -z "$skip_review" ] && [ -z "$pr_review" ] && [ "$reviewed" != 1 ] || return 0
  command -v "${cr%% *}" >/dev/null 2>&1 || return 0
  local out wait
  out=$(bash -c "$cr usage --agent" 2>/dev/null) || return 0
  wait=$(printf '%s\n' "$out" | python3 -c '
import json, sys
for l in sys.stdin:
    try: r = json.loads(l)["includedReviews"]
    except Exception: continue
    if r.get("state") == "available" and r.get("remaining") == 0:
        print(max(1, -(-int(r.get("nextAvailableInMs") or 0) // 60000))); break
' 2>/dev/null) || return 0
  [ -n "$wait" ] || return 0
  die "no CodeRabbit slot free (0 reviews left in its rolling hour; the next frees in about $wait min); nothing built — run again then, or use --pr-review / --skip-review <why>" 6
}
review() {
  if [ -n "$skip_review" ]; then say "no CodeRabbit review (--skip-review): $skip_review"; return 0; fi
  # keyed by the agent's diff, not the head: a rebase onto a moved branch keeps a judged review valid. Every byte of the
  # diff counts (not `git patch-id`, which drops whitespace, so "a b" → "ab" in a literal kept a review of the other).
  # Guard: scripts/test-land-agent.sh § 7c (--reviewed after a whitespace change)
  local id out rev=${at:-HEAD}
  stay "before the review"
  id=$(python3 -I "$root/scripts/land-agent-diff-id.py" "$wt" "$(git -C "$wt" merge-base "$rev" "$branch")" "$rev" | cut -c1-12) \
    || die "couldn't take the identity of $br's diff (above)"
  out="$state/$name-coderabbit-${id:-empty}.jsonl"
  if [ "$dry" = 1 ]; then
    if [ -n "$pr_review" ]; then say "would read PR #$pr_review's CodeRabbit review through gh (in $wt) → $out"
    else say "would run: $cr review --agent --base $branch (in $wt) → $out"; fi
    return 0
  fi
  if [ "$reviewed" = 1 ]; then
    { [ -f "$out" ] && grep -q '"type":"complete"' "$out"; } \
      || die "--reviewed, but no saved completed review of this diff ($out): it changed since or never finished — review again (or --skip-review <why>)"
    local from; from=$(grep -o '"type":"complete".*"source":"github_pr","pr":[0-9]*' "$out" | grep -o '[0-9]*$' | tail -n 1 || true)
    say "CodeRabbit's findings in $out${from:+ (its review of PR #$from)} were judged (--reviewed)"; return 0
  fi
  if [ -n "$pr_review" ]; then pr_review_step "$out" "$rev"; return 0; fi
  if ! command -v "${cr%% *}" >/dev/null 2>&1; then norev "no CodeRabbit CLI ($cr)"; fi
  say "CodeRabbit review … (→ $out)"
  local rc=0; (cd "$wt" && bash -c "$cr review --agent --base $(printf '%q' "$branch")") >"$out" 2>&1 || rc=$?
  # the CLI reads the worktree as it finds it: a commit made there meanwhile may be in this review, which then isn't
  # the review of $at's diff it would be saved as
  if [ "$(git -C "$wt" rev-parse HEAD)" != "$rev" ]; then mv -f "$out" "$state/$name-coderabbit-moved.txt"; stay "during the review"; fi
  # the CLI's refusal: {"type":"error","errorType":"rate_limit","message":"Rate limit exceeded",…} and exit 1 (only that
  # record: a finding's text may well mention a rate limit)
  if grep -qE '^\{"type":"error","errorType":"rate_limit"' "$out"; then
    mv -f "$out" "$state/$name-coderabbit-refused.txt"
    norev "CodeRabbit refused (its rate limit; 'coderabbit usage' says when it frees)"
  fi
  local n; n=$(grep -o '"type":"complete"[^}]*"findings":[0-9]*' "$out" | grep -o '[0-9]*$' | tail -n 1 || true)
  if [ "$rc" != 0 ] || [ -z "$n" ]; then
    # moved aside: a partial review must never pass for a saved one under --reviewed
    mv -f "$out" "$state/$name-coderabbit-failed.txt"
    norev "CodeRabbit didn't finish (exit $rc; output in $state/$name-coderabbit-failed.txt)"
  fi
  if [ "$n" = 0 ]; then say "CodeRabbit: no findings"; return 0; fi
  die "CodeRabbit: $n finding(s) in $out — judge each against the code, fix the real ones in $wt (test-first), then run this again (--reviewed if nothing changed)" 4
}

# A complete CodeRabbit review of GitHub PR N, of this very change, saved where a local one goes and judged like it.
# Guard: scripts/test-land-agent.sh § 7c
pr_review_step() {  # <out>
  say "CodeRabbit's review of PR #$pr_review … (→ $1)"
  local rc=0 msg; msg=$(python3 -I "$root/scripts/land-agent-pr-review.py" "$wt" "$branch" "$pr_review" "$1" "$2" 2>&1) || rc=$?
  case "$rc" in
    0) say "$msg"; say "CodeRabbit (PR #$pr_review): no findings" ;;
    4) say "$msg"; die "CodeRabbit (PR #$pr_review): $(grep -o '"findings":[0-9]*' "$1" | tail -n 1 | cut -d: -f2) finding(s) in $1 — judge each against the code, fix the real ones in $wt (test-first), then run this again (--reviewed if nothing changed)" 4 ;;
    *) die "$msg
no usable review of PR #$pr_review, so nothing is landed — run again once CodeRabbit's review of this change is complete on the PR, or without --pr-review once the local CLI's limit frees" 6 ;;
  esac
}

# ---- 6. land, 7. remove ------------------------------------------------------------------------------------------------
land() {
  if [ "$dry" = 1 ]; then say "would run: bash scripts/land.sh $wt $branch${LAND_NO_PUSH:+ (LAND_NO_PUSH)}"; return 0; fi
  local rc=0; bash "$root/scripts/land.sh" "$wt" "$branch" "$at" | tee "$state/$name-land.log" || rc=1
  [ "$rc" = 0 ] || die "scripts/land.sh refused (above)"
  record_sweep
}
# The probes a sweep or the day budget left, once the landing really pushed (land.sh's "land: pushed" line): the nightly
# run reads <state>/sweeps to name such a probe that fails first in its bisect (`<commit> <date> <probe,…>`, then the cells
# that failed before a cut, `<probe> <cell>: failed before the cut; …`, when there are any; tab-separated). Never for a dry run, LAND_NO_PUSH or a
# landing with nothing to push. Guard: scripts/test-land-agent.sh § 5g, § 5h
record_sweep() {
  [ $(( ${#swept_left[@]} + ${#cut_left[@]} )) -gt 0 ] || return 0
  if ! grep -q '^land: pushed ' "$state/$name-land.log"; then
    say "what this landing left is not recorded for the nightly: not pushed${LAND_NO_PUSH:+ (LAND_NO_PUSH)}"; return 0; fi
  printf '%s\t%s\t%s\n' "$(git -C "$root" rev-parse "$branch")" "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
    "$(printf '%s\n' "${swept_left[@]}" "${cut_left[@]}" | grep . | sort -u | paste -sd,)$([ ${#cut_failed[@]} -eq 0 ] \
      || printf '\t%s' "$(printf '%s\n' "${cut_failed[@]}" | paste -sd ';' | sed 's/;/; /g')")" >> "$state/sweeps"
  say "recorded for the nightly in $state/sweeps"
}
# ---- 6b. the dev stack's native builds -----------------------------------------------------------------------------------
# A landing that touches src/player or src/tray rebuilds the release player and tray in the checkout it landed in, so
# the dev stack (`liascape-dev`, the dotnet-watch backend) never runs a days-old player or lacks a tray. In the
# background: the landing doesn't wait for a release build, and nothing running is stopped or restarted
# (scripts/dev/native-builds.sh). A failure to start it is said; the landing stands.
native_cmd=${LAND_AGENT_NATIVE_CMD:-"bash scripts/dev/native-builds.sh --background"}
native() {  # <the branch's tip before the landing>
  local from=$1
  [ "$dry" = 1 ] && from=$(git -C "$wt" merge-base HEAD "$branch")
  git -C "$root" diff --name-only "$from" "$([ "$dry" = 1 ] && git -C "$wt" rev-parse HEAD || echo "$branch")" -- src/player src/tray | grep -q . || return 0
  if [ "$dry" = 1 ]; then say "would build the native binaries (src/player, src/tray) in $root: $native_cmd"; return 0; fi
  say "src/player or src/tray changed: building the native binaries in $root"
  (cd "$root" && bash -c "$native_cmd") 2>&1 | sed 's/^/    /' || say "the native build didn't start (above): run bash scripts/dev/native-builds.sh in $root"
}
cleanup() {
  if [ "$keep" = 1 ]; then say "kept $wt and $br (--keep)"; return 0; fi
  if [ "$dry" = 1 ]; then say "would remove the worktree $wt and the branch $br (git worktree remove; git branch -d)"; return 0; fi
  if git -C "$root" worktree list --porcelain | awk -v w="worktree $wt" '$0 == w {f = 1; next} /^worktree /{f = 0} f && /^locked/ {found = 1} END {exit !found}'; then
    say "$wt is locked (its agent may still be running): left in place — once it has stopped, \`git worktree unlock\` it and run bash scripts/reap-worktrees.sh --go"
    return 0
  fi
  git -C "$root" worktree remove "$wt" || die "git wouldn't remove $wt (above); nothing else was touched"
  git -C "$root" branch -d -q "$br" || die "git wouldn't delete the branch $br (above)"
  say "removed $wt and $br"
}

rebase
check_report
slot_check
for round in 1 2 3; do
  base_at=$(git -C "$root" rev-parse "$branch")
  checks
  matrix
  [ "$round" -gt 1 ] || review
  # The branch moved while the checks ran: rebase again and repeat the builds and the matrix (the tree is a new one; a
  # stamp is per head). The review stands: the agent's diff is the same.
  if [ "$dry" = 1 ] || [ "$(git -C "$root" rev-parse "$branch")" = "$base_at" ]; then break; fi
  [ "$round" = 3 ] && die "$branch keeps moving under the checks: try again later"
  say "$branch moved during the checks: rebasing again"
  rebase
  check_report
done
landed_from=$(git -C "$root" rev-parse "$branch")
land
native "$landed_from"
cleanup
[ "$dry" = 1 ] && say "dry run: nothing changed" || say "landed $name${ack:+ (leftovers acknowledged: $ack)}${flakes:+ (load flakes that passed again: $flakes)}"
# the summary's last line: what this landing left unverified until the nightly run
[ ${#swept_left[@]} -eq 0 ] || say "sweep: ${#swept_left[@]} probes left to the nightly: $(printf '%s\n' "${swept_left[@]}" | paste -sd, | sed 's/,/, /g')"
[ ${#cut_left[@]} -eq 0 ] || say "budget: ${#cut_left[@]} parts left to the nightly: $(left_list "${cut_left[@]}")$([ ${#cut_failed[@]} -eq 0 ] || echo " (${#cut_failed[@]} cell(s) failed before the cut)")"
