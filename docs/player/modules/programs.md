# Programs (player-side rotation)

Covers `src/player/src/recipes/program/` (`mod.rs` engine, `rule.rs`, `order.rs`, `pick.rs`, `store.rs`,
`resume.rs`). Rules: `.claude/rules/player/recipes.md` § Programs. The contract it runs is the rotation in
`.claude/rules/backend/player-adapter.md` § Rotation (`pick` = the backend's `PickEffect` + `PickDuration`).

A program is a graph node `prog:<name>` whose settings are live props; the recipe turns them into `transition`
requests on the player clock. `create`/`set` → `Programs::configure`; `destroy` stops the rotation and leaves the
picture (an armed pre-Running switch is cancelled). Randomness is seeded from the node's `seed` (SplitMix64) and
its state is in the snapshot, so a restarted player's shuffles continue instead of replaying.

## The engine (`Programs::tick`)

Runs right after `Transitions::tick` on both clocks; its actions go through `Transitions::start` (or
`transition_parked`). Transition events reach it on the next tick, which is why the `transition`/`cancel` verbs
and output removal stash the outbox instead of dropping it.

- **Clocks.** Play time and countdown advance with `Runtime::rotation_now` (every paused interval excised), so a
  user pause, the low-VRAM hold and the cover hold stop them — through an effect played on the still frames too,
  when `Runtime::now` runs — and a wall-clock jump never shows. Play time is wall rate; the timer countdown is scaled by
  the current source's `speed`. No rule starts a switch under a hold; a rule an edit made true meanwhile waits for
  the resume.
- **Commit** at the program's own `transition.started` (B becomes current, play time 0 from that instant); a
  `handoff` commits a step whose `started` was missed. A step is planned, never pre-fetched. Another client's
  `cancelled` drops the pending step; another client's switch makes the program request nothing until it settles,
  then either an item's path is current (reason `items`) or the program goes `idle` — never for an output whose
  rejoin waits (`rejoin_due`), which still shows the group it left.
- **Timer** (`mode: timer`, `interval_ms > 0`): countdown at 0 → `align: now`, mid-video. With nothing else that can
  play (one item, or every other one skipped, broken or failed) it only restarts its countdown (`Prog::can_rotate`).
  This and the other rules wait for the handoff of an effect longer than their time.
- **On end** (`mode: on_end`, `interval_ms` = the minimum): max reached → `align: now`. A still or scene past its
  minimum → `align: now` (the `scenes_after_ms` rule with separate scene timing). A video, once its effect handed
  off: minimum reachable within the current loop → `align: end` (`program.armed`), else held with `loop` on and
  re-checked every tick, so the request goes in during the loop that reaches the minimum. Arming waits for the
  current effect's handoff (a request during a Running effect would commit it early) and never happens while
  parked (a parked A never ends).
- **B's props:** `defaults` ∪ the item's `props` (item wins) + `path`, plus `loop: true` under `on_end` with a
  minimum so a short clip loops until the reaching loop.
- **Breaks:** an `Error` from the current item → the next playable item at once (`align: now`), reason `vram`
  for a VRAM stop (not marked), else `broken` (marked and passed over). Nothing else playable: its last frame stays
  until something is, which then comes at once (`Prog::stuck`: the error comes once, and it has no end to wait for).
  With a switch on its way (the program's own `align: now` one: a Random, a Previous, a picked item, the timer's; or
  another client's), the last frame stays until that B shows, and the next item comes at once only if it can't
  (`Prog::broke_held`).
- **Low video memory:** under the low-VRAM hold's `switch` mode, the runtime asks `Programs::vram_next` for the
  next playable item that fits (never the shown one), reason `low_vram`, the one switch a hold starts
  ([scene-gpu-budget.md](scene-gpu-budget.md) § The low-VRAM rule).
- **Failures never spin:** `transition.failed` or a refused request → `program.failed {backoff_ms}` on the ladder
  `BACKOFF_MS` (1, 2, 4, 8, 16, 30 s; a handoff resets it), the path marked failed until the items change, then the
  next playable item. A failed armed switch (`align: end`) leaves the video it waited on alone: after the backoff the
  next playable item is armed for the same end (`Prog::armed_failed`; at once only if that end is reached). Nothing
  playable → `program.empty` once. When every playable item has failed the marks are
  cleared and retried at the ladder's pace (≤ 6 requests a minute). A request with no output of its set in use is no
  failure: the program waits for one (`Programs::on_no_output`). A restored item with no picture in the time a
  switch's B gets is given up the same way (`Programs::on_source_given_up`). The ladder stands in a pause or a hold, and
  while another client's switch to the program's outputs is on its way.
- **User verbs** (`program.next|prev|random|play`) are always `align: now` with the program's effect pick (made in
  a pause too: the effect plays on the still frames, `transitions.md` § A switch in a pause, and the rotation clock
  stays frozen) and supersede an armed switch. `next` while
  armed takes the armed B; a verb while the program's own `now` request hasn't started goes on from that step
  (`Order::plan_after`: ten `next`s in a burst land ten items on); during a Running effect the recipe commits B
  and `next` goes past it. `prev` passes over history items that broke or can't play (one of them would only fall
  forward again); at the session's first item → `{corr: null}`; `state.programs[].can_prev` tells
  the backend beforehand, so its "previous" leaves a user pause alone. `state.programs[].upcoming` lists what
  successive `next`s play from here (`Order::upcoming`: a history walked back, then the rest of the cycle, skipped
  items passed over; it ends where the cycle reshuffles or wraps, or an item would come twice): the quick switcher's
  right-hand side, so it is what Next follows by construction.
- **Live edits** diff the old configuration against the new: `interval_ms` retimes the countdown; under `on_end` a
  new minimum or `transition` cancels an armed switch and re-arms it to the same B next tick; `on_end → timer`
  starts a full countdown; `items`/`order` reorder keeping the current item (history `[current]`, clocks kept) and
  cancel an armed B that is no longer next. An edit to only items' `props`/`skip` never reorders, and `skip`
  going false clears that item's broken/failed mark (the backend is the authority). An edit never resets play time.
- **Parked** (no output): phase `parked`, behaviour per `while_parked`: `rotate` keeps both clocks and switches
  through `transition_parked` (no sooner than `PARKED_MIN_PLAY_MS` after the last commit, so a 0-minimum image
  can't switch every tick; end-of-video switches wait for an output); `hold` stops clocks and rules. With several
  programs only the one whose item is the parked wallpaper (its owner) follows `while_parked`; the others hold.
- **Output sets:** a program switches the outputs of its `outputs` alias — `out:*`, or an output group
  `outs:<group>` whose members change while it runs (the backend runs `prog:main` on `outs:all` and one program per
  screen with its own playlist). The runtime tells each program its set's state every tick (`SetState`): shown,
  empty (outputs exist, none in its group: clocks and rules stand, phase `parked`, whatever `while_parked` says),
  or parked. An output that joins a group no other output shows gets that group's parked wallpaper, where that is what
  it showed last (the program just goes on), else its program's current item back as
  a cut, its countdown going on (`Programs::rejoin`, `reason: rejoin`); one that joins a group a peer shows takes
  the peer's picture or joins its live transition, and one that leaves drops out of its old group's transition
  still showing its picture (`Runtime::regroup`).
- **`keep`:** no rotation rule fires, the countdown stands, a video item keeps `loop` on, an armed end switch is
  cancelled (`program.disarmed {why: keep}`). User verbs still switch and the keep holds the new item; a broken
  item or failed B still moves on. Lifting it resets play time and gives a full countdown, so a long keep never
  trips the maximum the instant it ends.

## Persistence

- `<state>/program.json` = each program's settable props and order, written on `lia-snapshot` only when a
  definition changed (`Programs::def_dirty`), at startup and on a clean exit — never by the 2 s refresh. Its `rev`
  pairs it with the snapshot's dynamic half (`ProgramSnap`: cursor, history, current path, clocks, last effect,
  failures, broken).
- `--restore` re-creates each program, then gives it its cursor and clocks when its first output (or the parked slot)
  shows its saved `current_path` (`program.restored`). A switch on its way whose B the same snapshot holds as what the
  program's outputs show ([persistence.md](persistence.md) § Snapshot) is saved as started (`Prog::snap`): B current,
  its history step taken, its own clocks, plus what `program.json` learns only at its start (a reshuffled `order`, the
  `playing_key`). So a crash or a quit during a load comes back on the incoming item and goes on from it. A `rev`
  mismatch (a crash between the two writes) re-anchors the cursor on `current_path`; anything else leaves it `idle`
  (`program.restore_mismatch`). A `current_path` no longer among the items (removed while it loaded or played) is still
  the current one, the cursor where the edit left it: the item that was to come next does. Its first tick re-arms per the rule (the snapshot saved an armed end switch as A where
  it plays). The supervisor's no-restore restart comes back without programs.

## Playlist start and resume points

Program props `key` (`name:<saved name>` | `bar` | "") and `start_mode` (`start_over` | `resume`, read at the next
start only). `program.play {from?: start|resume|index}` applies `resume::plan_start`: `start` → sequential: the
first playable item; shuffle: a fresh permutation whose first ≠ the last played. `index` → that item at 0.
`resume` → the key's resume point exactly (order, cursor, history, `position`, play time), with the countdown
re-timed by `resume::resumed_remaining` to the interval it plays under now (used up → a full interval); a point
whose items changed re-anchors by the reorder rule; none → as `start`. `resume` of the playlist already playing
switches nothing (`{corr: null, resumed: true}`) and leaves a pause for the backend to lift. Its `spans` and `fit`
are the layout that first item comes with, as `transition`'s ([transitions.md](transitions.md) § The layout a switch
brings); nothing switched, nothing is set. The program's own switches bring none: the layout stays.

Resume points live in `<state>/resume.json` (≤ 50 keys, least recently put dropped), put whatever the mode when a
keyed program is destroyed, stopped, re-keyed (the adapter sets `key` before `items`) and on `quit`. A `set` of `key`
is another playlist loaded: the old one's point is put then, and until an item of the new one starts (or a Play) nothing
is put for either, so the old one's place never lands in the new one's order or over its point. `Prog::playing_key` is
the playlist what plays belongs to; `program.json` keeps it beside `key`, so a restored rotation is still that playlist
playing. There is one per
key and program (`ResumePoint::program`): two screens on one playlist, or All and a screen, resume each where it was
itself. A program with none of its own takes the key's most recent one, so a playlist picked for another screen goes
on from where it last played.

A renamed playlist keeps its points: `program.rekey {moves: [{seq, from, to}]}` → `{applied_seq, applied}`
(`Programs::rekey`). Each move takes every program's point of `from` to `to` (a screen unplugged or back on All too),
over whatever a playlist that is gone left there, and gives each program playing `from` the new key (`cfg.key` and
`playing_key`) without the point a real key change puts; no order, position or clock moves. The backend sends its
whole log of moves every time, and each half passes over those it had: the points up to `resume.json`'s `moved_seq`
(applied again, a move would drop the points it moved), a program's key up to its own `key_seq` in `program.json`
(a key set live counts as newer than every move known, so a new playlist saved under an old name keeps it). Each count
is written with what it counts, so whichever of the two files a crash or a failed write left behind, the repeat brings
that one up to date. A player restored from mismatched files and stopped before the backend's replay loses that resume
point. Logged as `program.rekeyed`; by hand:
`liascape ctl program.rekey '{"moves": [{"seq": 1, "from": "name:A", "to": "name:B"}]}'` (a `seq` above
`moved_seq`; the backend's are ms since 1970, so a larger one would mute its next renames).

What plays can go on as another playlist without a rename: the bar saved under a name, its playlist deleted (the bar is
an unsaved one then), that delete's Undo. `program.rekey {id, key}` (`Programs::rekey_playing`) says so for one program:
the old key keeps the place it had, everything after is `key`'s: the next point, a resumed Play that plays on. The
backend sends it when the bar's key changes and its list is the one the player has, a `set` of `key` when the list is
another (`PlayerProgram.SetKey`); a saved playlist with exactly the list that plays therefore counts as the one playing.

The backend's side (`LiascapePlayerProgram.MovePoint`, `src/backend/Helpers/PlaylistMoves.cs`): a rename logs one move,
`name:<old>` → `name:<new>` (the saved file's name, the same on every screen), in the data dir's `playlist-moves.json`
(the newest 50) and sends the log; so does every player process it meets, before a program is loaded into it, and a
stall's end. A delete moves the points to `trash:<its trash folder>`, where only its Undo finds them.

`serve --restore --session-start` (boot, `liascape restore`; first supervised child only) removes a `start_over`
program's saved item from the snapshot before the restore and starts it per `plan_start(start)` with a cut (with its screen still missing: once that is there, with that first
item for a full interval); a
`resume` program restores exactly. A crash restart or upgrade restores exactly whatever the mode.
