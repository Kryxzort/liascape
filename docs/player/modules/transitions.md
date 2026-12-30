# Transition recipe

Covers `src/player/src/recipes/transition.rs` and `src/player/src/onset.rs`. Rules:
`.claude/rules/player/recipes.md` § Transition recipe; invariants #1, #4–#8 in `docs/player/invariants.md`.

`Transitions::start`/`cancel`/`tick` only issue graph `create`/`set`/`destroy` and Animator calls. A
`TransitionReq` is `{outputs (alias), to (B's create props), effect_id (None = cut), params, duration_ms, method:
full-live|reveal|frozen, align: now|end, origin}`.

## State machine

```text
start() → Scheduled → WaitingReady → WaitingStart → Running → Handoff → Done
          B created    B Ready        align instant;  effect     layers → B, fx and
          paused,      (READY_TIMEOUT, snapshots ready; animating  snapshots destroyed,
          xfade −96    LOADING_READY_ no graves on              A released → graveyard
                       TIMEOUT while   the outputs
                       B `loading`)
pre-Running ── superseded / cancel / B failed ──▶ abort: B destroyed, A restored exactly
Running     ── new start on an overlapping output ──▶ commit (→ Handoff)
Running     ── cancel / B failed ──▶ snap back to A
```

With no A on any requested output (after supersedes ran) the request runs as a cut whatever effect it asked for;
an A on any one output keeps the effect.

## Per method

t0 = effect start, D = duration, gains animated in linear amplitude (`AnimUnit::GainLinear`), never shorter than
30 ms (D = 0 cuts the picture at once; `done` waits for the gains).

| method | picture | A (not shared) | B |
|---|---|---|---|
| full-live | fx `from = A` | `gain.xfade` k·cos over max(D, 30 ms), k = its current level | unpaused at t0; `gain.xfade` sin over max(D, 30 ms), held for audio |
| reveal | fx `from` = snapshot of A | `gain.anticlick` → −96 in 30 ms, paused after `AUDIO_SETTLE_TAIL` more | unpaused at t0; xfade sin, held for audio |
| frozen | fx `from` = snapshot of A | as reveal | stays paused on its first frame at −96; at handoff unpaused, anticlick 30 ms ramp in, held for audio |
| cut | swap at t0 + 30 ms (t0 if no A was ramped) | audible (`onset::audible`) → anticlick −96 over 30 ms; ended, paused, soundless (no audio track, `no_audio`, a scene without sound, image, colour) or at −96 (muted, volume 0, gated) → set at once | unpaused at the swap, xfade 0→1 over 30 ms; never held |

**Held onsets.** A held cell un-pauses B at −96 and records a `PendingOnset`; the ramp is added only when B's
`AudioFlowing` arrives, starting at that instant (never backdated), or after `ONSET_TIMEOUT` (150 ms,
`transition.onset_timeout`). mpv/PipeWire's audio-out restart lags an un-pause by ~19 ms, so a ramp started at the
un-pause ran its early part on no audio. `onset::has_audio` (`video`/`scene`, not `no_audio`, `has_audio` not
false) skips the wait for anything that can't be heard. `done` waits for an outstanding onset; `commit_unseen`
drops a pending onset instead (nothing shows B any more).

**A's hold-then-pause** lands `AUDIO_SETTLE_TAIL` (15 ms) after its 30 ms ramp because the gain push is async
and mpv buffers audio a few ms behind the graph value. It is a measured fixed tail, not a confirmation.

reveal/frozen snapshot only an A whose picture can still change; a still (by kind: image, colour, snapshot) or an
A that has ended is held as itself. With snapshots the effect starts one iteration later (the copy opens on the
host's next `sync`).

## Align

`now` = when B is ready. `end`: the lead A is the first requested output's A; a lead that never ends (still,
scene) or is absent starts now. A non-shared A gets `loop=false` at `start` (restored on cancel/failure, and
rewound if it ended because of it).

- **full-live** ends at A's end: start = end − D, where end is the minimum of
  `now + (duration − time_pos)/speed` (`time_pos` = the shown frame's pts, mirrored every tick) over the samples
  taken as A's last 24 frames appeared (`END_WINDOW`): a video playing straight from its load reads up to ~30 ms
  early for its first second (`now − time_pos`, measured; cause open, `docs/TODO.md`), and an all-time minimum kept
  that. It aims at the raw minimum: a half-frame "centring" made the handoff land 10–14 ms before A's last frame had
  its full duration. The handoff now lands 0…one output frame after `Ended` plus one clip frame. A speed change rescales the minimum
  (`t + (end − t)·s0/s1`) rather than restart from a `time_pos` that may be 100 ms stale (`Position` is
  rate-limited). A start instant missed between two ticks is backdated ≤ one tick; one already past at the first
  evaluation starts at once and A holds its last frame for the difference (`Tr::end_hold`).
- **The effect follows A's end** (`follow_a_end`, every Running tick): when a speed-up moves A's end earlier by
  more than `COMPRESS_MIN_GAIN` (10 ms), the effect's remaining progress and both xfade ramps are compressed to the
  new end with `Animator::compress_to` (value continuous, same curve), never to less than `COMPRESS_FLOOR`
  (100 ms) left and never under the 30 ms gain floor. Never stretched: after a slow-down the effect ends before A,
  invisibly. Measured over a 60-seed speed-drag storm: −4.6…+10.8 ms vs A's end (uncompressed, up to +391 ms).
- **reveal/frozen/cut** start at A's `Ended` (tracked from events, so an A that ended before the request counts).
- **A shared looping A** keeps its loop and sends no `Ended`. Its boundaries anchor on mpv's `time_pos` drop, which
  happens while the last frame is still shown: boundary = drop + one frame (+ k·length). reveal/frozen copy A's
  last frame at the drop tick and start at the boundary (+0.0 ms vs the visible wrap); full-live ends on the
  first reachable boundary once a drop was seen (before that, the `time_pos` estimate runs ~17 ms ahead). A speed
  change in the wait moves every boundary: the one chosen (`target_end`) and the drop behind it are dropped, the
  rescaled estimate decides whether this pass's end is still a whole effect away (else the next one's), and the next
  drop anchors again. Once the effect runs, `follow_a_end` ends it with that same boundary at the
  new speed, rescaled like the estimate (`target_end`; never with the pass then playing): each output's transition follows for itself, compressed only. One started at once on a clip shorter than itself keeps its length.
- **Bounded:** an A that never reaches its end (errored without `Ended`, stalled, no duration) starts the effect
  after its remaining play time + `ALIGN_SLACK` (10 s), `transition.align_fallback`. An A `Error` counts as ended
  at once. For a shared looping A it is the chosen boundary + `ALIGN_SLACK` once one is chosen: that can be a pass
  later than the one the wait began in.
- **A late loop-off:** a loop turned off in a pass's last half second ends one pass later on a file with sound
  (more on a clip shorter than that: [looping.md](looping.md)), and A counts the passes after the one shown
  (`extra_passes`): the end estimate and the fallback count them, its samples restart when the count goes up and
  carry on across each wrap into a counted pass (those of its early 0, while the pass before's last frame still
  shows, left out). A full-live effect then ends with the last of them, never over it. The wait is on the
  player clock, so a pause freezes it.

## A switch in a pause

A request made while the user paused (`player.paused`) with `align: now` is `still` (`transition.scheduled
{still}`, `state.transitions[].still`): while it is in flight `Runtime::now` runs although the player stays paused,
so it plays exactly like an unpaused switch — same effect, method and duration — on still frames. Every source
stays effectively paused (`SourceHost`: `node.paused || player.paused`): A holds the frame it paused on, B its first
frame (a scene its first rendered one), B's onset ramp lands at once (no audio can flow; the pause gate holds B
silent and its resume waits for B's audio), and B is left paused on that frame. Only the play clock thaws: the
rotations' `Runtime::rotation_now` stays frozen, so a countdown doesn't move. A rule's hold (cover, low VRAM)
freezes it as before, until the hold lifts. An `align: end` request in a pause waits for A's end, which the pause
holds back, so it stays frozen. A resume mid-effect turns it into an ordinary running switch.

## Interrupt, cancel, failure

`start` creates B first, then resolves every in-flight transition sharing an output: pre-Running → abort
(`cancelled {reason: "superseded"}`; A's loop restored without a rewind, so the new request proceeds from A as it
is); Running → commit (layers → B, fx/snapshots destroyed, B to 0 dB over 30 ms — a still-paused `frozen` B
un-paused at −96 with its 30 ms ramp held for audio, like its own handoff — A released, `handoff {committed: true}`);
Handoff → left to settle. Only then is A captured. Entering Running, a transition force-starts any other
transition's pending onset on its A's, so two transitions never fight one gain slot; never at `start`, where a
committed frozen B becomes the new A before its audio flows.

`cancel`: pre-Running → abort (an A that ended only because `end` turned its loop off is rewound); Running → snap
back (layers → A, A's gains ramped back over 30 ms, B to −96 then destroyed); after handoff → `unsupported`.
Restores are exact: each gain is recorded as `Animator::live_target_of` while a ramp is live, else the current
value. B `Error`, destruction or no Ready in time → the same abort or snap-back with `transition.failed`; after
handoff B's errors aren't the recipe's business. `restore_a` un-pausing an A the recipe had held puts its anticlick
at −96 and holds the ramp for its audio like an onset.

## The layout a switch brings

`transition`'s optional `spans` (as `outputs.span`'s; [composition.md](composition.md) § Spanned outputs) and `fit`
come with B, checked with the rest of the request before B is made. They are set (`Transitions::lay_out`) in the frame
B starts to show: the effect's first, a cut's swap. Until then nothing changes, an `align: end` wait included; from
then on A keeps the place it had (`Transitions::framings` → `Graph::framing`) until the effect ends.

- An output named in `spans` but not in `outputs` (one staying in the picture whose canvas shrinks) gets its own in
  that same frame: later, two screens would show the old canvas with a hole; earlier, the layout would change for a
  switch that may still fail. `fit` is for the main layers of `outputs` only.
- Abort: nothing was set. Snap-back: put back, but what was set again meanwhile (`outputs.span`, a `set`) stays, for an
  output that was unplugged in between too.
- Interrupted while running: B commits in the layout it brought, which is the next switch's old side. Superseded before
  its effect: a request for all of its outputs that names neither `spans` nor `fit` (a program's `next` while its Play
  still loads) takes the layout over, but for the parts that a switch requested in between names; any other has to
  bring its own.
- An output that leaves a waiting switch (another group, out of use) leaves its part too, and has it again if it is back
  before B shows. One only unplugged keeps it.
- The newest word on an output's part holds, and is the picture's it was said for. `outputs.span` while a switch waits to
  move a picture goes to that switch, all of it (`Transitions::respan`; the reply's `with`): B comes in it, A stays where
  it is; if B never shows, it is set then. With several waiting it is the newest's, and the others have it for theirs.
  While that one moves nothing it is set at once, and in its layout. A switch that starts to show overrules what older
  ones still had to set or put back (`Transitions::outdate`), on screen and in a snapshot. The part of an output whose
  own older switch still waits goes to that one's B.
- An output that isn't there has its rectangle kept for when it is, once B is current (or set, if it comes during the
  effect: A then lies on it where it did as it went, in the fit A has beside it). With no output at all
  (`transition_parked`) that is at once.
- The snapshot saves B with the layout it brings, set yet or not, and an A still waited for with the one it has
  (`TransitionStatus::to_come`). Beside a handoff still settling, the newer switch's B is the one saved.

## Release and graveyard

At handoff/commit each A is released: still shown by some layer → restored (playing, audible, its own loop);
paused → destroyed at once; at −96 → buried; its own xfade landing at −96 within 30 ms → buried then; else ramped
to −96 over 30 ms, then buried. A grave a layer shows again in time is restored. Graves are processed at the top of
`tick` so a source's final −96 dB reaches it in that iteration's `sync` before the node goes. A transition can't
enter Running while a grave on its outputs is pending: at most two streams per output. `transition.done` = settle
time passed and no graves left.

A shown by a layer outside the request is never paused, ramped, loop-changed or destroyed; reveal/frozen hold it
via a snapshot. Mixing two audible wallpapers is out of scope (`docs/TODO.md`).

## Events and hotplug

Per corr, in order: `transition.scheduled` (with `origin`), `.started {start_ms, a, b}` (`a`/`b` are audio
snapshots for the dropout detector; `start_ms` may be ≤ one tick before `at_ms`), `.handoff {committed}`, `.done`
— or `.cancelled`/`.failed` after `scheduled`/`started`. Times are on the player clock. `held_sources()` feeds the
`srcs:` alias's transition half.

`adopt_output(new, like)`: the newest transition covering `like` takes `new` onto that output's side and carries it
through every later phase. `drop_output`: a side left with no layer destroys its fx/snapshot and releases its A;
the lead is re-picked if its side went; a transition left with no output commits at once (`commit_unseen`) and
returns its B for the runtime to park or retire. `settle_output`: an output that stays on screen while it leaves a
transition it was the only output of (a regroup; the last output in use removed, its picture moving to another): a
running one commits as a newer request would (B unpaused into its onset), one before its effect is cancelled (A
stays) — never `commit_unseen`, which leaves B paused and silent.

`adopt_a(output, a)`: a restored wallpaper that shows on an output while a switch asked for over its empty layer still
waits for B becomes that switch's A, with the effect asked for ([persistence.md](persistence.md) § Snapshot).

## Tests

`tests/transition.rs` uses `tests/common/harness.rs` (graph, animator, stepped clock, `Gfx`, `SourceHost`,
composer; `VIRTUAL-n` 640×360, `ao: null`). Each harness tick waits ≥ 2 ms (`MIN_TICK`: otherwise a gain ramp
becomes a tick storm, since every push's mpv reply wakes the fd) and steps the clock by the wall delta; `tick_to`
carries the excess so virtual time never drifts from mpv's. `FrameIndex` markers alias neighbours in limited range
(4 reads as 3): compare ± 1.
