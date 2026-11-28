# Agent model × effort benchmark

One fixed task, six configurations, one run each (2026-11-29). It shows a trend, not a ranking: a second run per
configuration would be needed to tell a real gap from luck.

## The task
The docs merge driver's rebase bug (`scripts/merge-docs.py`: a deleted item came back, new items were misplaced).
Each run got the same brief, in its own clone cut at 6122d8b2 with no later history, and no subagents or CodeRabbit.

## Grading
- **Hidden test**: the finished fix's `scripts/test-merge-docs.sh` (79acebbb), which no run saw. It covers the bug plus
  edge cases that two CodeRabbit rounds found on the reference fix.
- **History replay**: 234 merges built from the last 60 changes to each of `docs/TODO.md` and `docs/decisions.md`
  against an unchanged other side, both ways round; each must come back byte for byte. The old driver gets 8 wrong,
  the reference fix 2.
- **Cost**: tokens from each run's transcript at API prices (Opus 5.5 $4 / $20 per million in / out, cache reads
  $0.20; Sonnet 5.5 $2 / $10, $0.10; cache writes assumed at 1.25× input).

## Results

| Model, effort | Hidden test | History wrong | Time | Tool calls | Est. cost |
|---|---|---|---|---|---|
| Opus 5.5, xhigh | 19/22 | 0/234 | 29 min | 86 | $5.93 |
| Sonnet 5.5, xhigh | 19/22 | 3/234 | 19 min | 70 | $2.75 |
| Opus 5.5, high | 17/22 | 0/234 | 13 min | 52 | $2.75 |
| Opus 5.5, medium | 15/22 | 2/234 | 6 min | 34 | $1.48 |
| Sonnet 5.5, high | 14/22 | 15/234 | 5 min | 18 | $0.61 |
| Sonnet 5.5, medium | 14/22 | 4/234 | 1 min | 8 | $0.21 |

Every run stayed in its clone, and every transcript shows the expected model id.

## What it says
- Opus gets better with effort at every step. Sonnet only becomes careful at xhigh: at medium and high it skipped
  replaying real history, and at high its broader fix broke more merges than the old driver did, while its report
  said nothing got worse.
- At the same estimated cost, Sonnet xhigh and Opus high are close: Sonnet passed more hidden checks, Opus kept real
  history perfect and finished in two thirds of the time.
- No run found every edge case the reference needed two CodeRabbit rounds for, so the review step still earns its
  place after any configuration.

## Defaults taken from it
- Implementation, debugging, anything ambiguous: Opus high; Opus xhigh for the hardest or longest tasks.
- Sonnet xhigh where Opus usage is short; never Sonnet medium or high for implementation.
- Landing and judging review findings: Opus medium. Mechanical edits with no judgment: Sonnet medium.
