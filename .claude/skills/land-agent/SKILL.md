---
name: land-agent
description: Land a finished agent's worktree branch on lp-player — rebase, builds, lint, check-rules, the UI matrix, the local CodeRabbit review, the fast-forward, the worktree removed — then judge what the script can't (each review finding, a conflict, a matrix failure, leftovers). Use when an implementer agent has reported its work done.
---

# Landing an agent's branch

The script does the mechanical part and stops, with nothing landed, wherever a judgement is needed. Run it from the
main checkout (it must have lp-player checked out and no uncommitted tracked changes). Its header lists every option.

## 1. Run the script
- Save the agent's final report to a file, then, in the background (a full matrix takes 10–20 min):
  `bash scripts/land-agent.sh <worktree> --report <report file>`. Try `--dry-run` first when unsure what it will do.
- Exit 0: landed and pushed (`LAND_NO_PUSH=1` skips the push), the worktree and its branch removed (a locked one, its
  agent maybe still running, stays: `scripts/reap-worktrees.sh` takes it later).
- The UI check is one run over 4 parallel stacks (`--jobs <n>` to change it): the matrix's cells and the other probes'
  cells the change reaches (`scripts/matrix-cells-for.sh --probe-cells`), each probe on the largest `LIASCAPE_MATRIX_SCREEN`
  its file names: an edited probe's (`app/shell/probe-*.js`) added and edited cells, all of a new one, never the whole of
  one it edits (that is the nightly run's; a sweep's: § 4); and the cells of each probe that alone guards a file the branch changes
  (`Welcome.tsx` → probe-firstrun.js, the filter column → probe-filters.js …): the `runs <probe> [<cells>]` calls in
  `scripts/matrix-cells-for.sh`, every cell when the arm names none. Diagnostics and probe-look.js are never selected.
- After the rebase it runs `npm ci` in `app/ui` / `app/shell` when that lock changed or `node_modules` is missing, so the lint sees the rebased packages.
- Its reviews, matrix logs and stamps stay in `<git common dir>/land-agent/`; a rerun reuses a passing matrix of the
  same head and, with `--reviewed`, the judged review of the same diff.

## 2. Exit 3: a code conflict
- Hand it back to the agent that wrote the branch (or a fresh one with its report): the files the script named, and
  "rebase onto lp-player and resolve". Never resolve another agent's code conflict blind; a `docs/TODO.md` or
  `docs/decisions.md` conflict the merge driver couldn't settle (both sides changed one item) you may merge by hand.
- No merge driver set (the script warns): `bash scripts/setup-clone.sh` once.

## 3. Exit 5: leftovers the TODO doesn't carry
- Read each line it printed. A real leftover → a `docs/TODO.md` item (Queued when it was agreed work, else its
  section), committed on lp-player or by the agent in its worktree; then run again.
- Not a leftover (a word match on something done, a note with no product work) → `--ack '<why>'`; the reason is printed.

## 4. A matrix failure
- Up to 6 failed cells run again, each on one stack after the cells its stack ran before it (the last 24, from the run's
  log) and the cells the change edits. All pass: load flakes, listed, named in the last line (put them in your
  report) and logged; a `flake-log:` line says one failed in an earlier run too: queue its item (fix or delete) now.
  A `warning: <cell>: the earlier-cells parse found no result line` means that rerun replayed no earlier cell (the
  matrix's output format moved): fix `preceding_cells` in `scripts/land-agent.sh` before trusting that flake.
- "the change adds or edits these failed cells": they have to pass in the whole run. Back to the agent: the cell depends on
  the ones before it or on timing. "ended before its last cell" or more than 6 failed: no rerun judges that; read the log
  (a crash, a timeout, an overloaded machine), then run the landing again once the cause is gone.
- A cell that fails again (or doesn't run again): order-dependent or the change's own; rerun it on lp-player too (`.claude/rules/testing.md` § A red result). Fails on both → older
  than the branch: a TODO item with the cell and its cause; a cell of the full run is then passed with `--skip-matrix
  '<cell> fails on lp-player too, queued'`, but a changed cell or an edited probe's cell runs even so: fix it on lp-player
  first. Fails only on the branch → back to the agent with the cell and the log the script named.
- Where full runs belong to the night, pass `--skip-matrix 'nightly run'` by day: it skips a FULL verdict's run and a
  sweep's whole probes (the probe cells the change reaches and a verdict's changed cells still run); run the full matrix
  before the next merge to main.
- A sweep (the branch edits set-up every cell names, a helper or constant they share, in more than 4 probes, or the same
  lines in two or more) runs only each swept probe's first and last cells under `--skip-matrix`: a cell between shows
  in the nightly run, which bisects it over the day's landings. The last line (`sweep: N probes left to the nightly: …`)
  names them; put it in your report. Once pushed, the landing appends them to `<git common dir>/land-agent/sweeps` for
  the nightly (`.claude/rules/testing.md` § What runs when). Without `--skip-matrix` every cell of them runs now.
- Under `--skip-matrix` the UI run has a budget (`LIASCAPE_LAND_CELL_BUDGET`, 600 s; `docs/decisions.md` § Spend
  minutes, not hours, verifying a day landing): the parts it hasn't finished by then are stopped, named (`the cells'
  budget (600 s) ran out: …`, last line `budget: N parts left to the nightly: …`; put it in your report), recorded in the
  same `sweeps` file once pushed, and the landing goes on. A cell that failed before the cut goes there too, noted
  (`<probe> <cell>: failed before the cut`), unless the change edits it: that one stops the landing. Never raise
  the budget to fit a run in by day: what it leaves is the nightly run's.

## 5. Exit 4: CodeRabbit findings
- Open the saved review. For each finding read the code it points at and decide: real (a bug, a broken rule, a missing
  guard) or not (a misread, a style wish against the repo's rules). Never apply one unread.
- Real ones: fix test-first in the worktree (or send them to the agent), commit, run again; the new diff gets a new
  review (exit 6 when the limit is spent: § 5b). None real: run again with `--reviewed`.

## 5b. Exit 6: no completed review
- The rate limit, a missing or failing CLI, a review without its closing record: nothing landed, lp-player unmoved. The
  script never lands an unreviewed branch on its own.
- Before any build the script reads `coderabbit usage --agent`: no free review slot stops it at once (exit 6, "nothing built"); an unreadable answer goes on.
- Wait for the limit (`coderabbit usage` says when it frees; 3 reviews per repo per rolling hour) and run again; the
  matrix stamp of the same head is reused. A CLI that fails for another reason (not signed in): fix that, run again.
- A branch put up as a GitHub PR because the limit was spent: once CodeRabbit's review there is complete, `--pr-review <N>`
  takes it as the landing's review (saved and judged like a local one: findings exit 4, then `--reviewed`). A stale PR
  (neither its head nor its diff is the rebased branch's), a review in progress, skipped, rate-limited, half posted, of
  the last push only or of a PR stacked on another branch (ask `@coderabbitai full review` on a PR based on lp-player)
  refuses with exit 6 and the reason; cite the PR number it prints.
- `--skip-review '<why>'` only where it is allowed: a nightly run, or the owner said so. The reason is printed; give it
  in the report. Never to save the wait by day.

## 6. After landing
- Tell the owner what landed (short hash and title), the flakes, every `--ack` reason and the findings judged not real.
- A night run also adds that line to the checkout's own night notes, when it keeps them (a gitignored file).
