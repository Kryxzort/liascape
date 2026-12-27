# The adapter's screens (`src/backend/Player/LiascapePlayerScreens.cs`, `src/backend/Player/ScreenSpan.cs`)

How the C# adapter maps the user's screens to the player's outputs. The rest of the adapter: `docs/player/adapter.md`;
its rules: `.claude/rules/backend/player-adapter.md` § Screens and output groups.

## Outputs, groups and targets

Every output in `state.outputs` is matched to a setup in `screens.json` (`ScreenIdentity.Match`: serial + make +
model, else make + model + connector; outputs with a serial first) or gets a new one following All. The serial comes
from the output's description, else from `MonitorDetector` (off the queue, ≤ every 30 s). Each output's `group` is
`all` while its screen follows All, else the screen's id; `enabled` is the setup's `Use`, but the first connected
screen in the carousel's order is in use while every one in use is unplugged. The sync sets only what differs, into
use before groups before out of use (the player keeps its last output in use); an output whose set isn't taken stays
known in the group it has, and the next switch syncs again. `GroupOf` / `ConnectorsOf` / `Connected` read the last
sync. Triggers: `Ready` once per player process, `ReapplyAll`, an events subscribe, `output.added|removed|changed`, a
`/screens` change; one pending at a time (`screens:sync`).

A switch names a target: `"all"` goes to `out:*` while no screen is own, else to `outs:all`; a screen's id to
`outs:<id>`. Each target has its own intent (`_intent`, `_ownIntent`), put back by `ReconcileShown`; by
`ReconcileScreens` after a sync that moved an output while some screen (connected or not) has its own wallpaper; by
`ShowAllAgain` for a screen put back on All with nothing else following it. With no intent (the app restarted) the
last two use the saved sessions, unless nothing shows (stopped). A switch's target is read back from its
`transition.scheduled` outputs (`TargetOf`); its start announces `wallpaper-changed {path, screen}`.

## One picture across the screens

"Show as one picture across the screens" (`ScreensFile.Span`, off by default) draws All's wallpaper over the bounding box
of the connected screens in use that follow All, at their places in the arrangement. `ScreenSpan.Parts` says which part
`[x, y, w, h, canvas w, canvas h]` each one draws: logical sizes, or pixels for all of them while one's logical size is
unknown; positions that overlap are put apart as the arrangement draws them (`Spread`, the same rule as
`app/ui/src/components/screenSnap.ts`). Fewer than two such screens: no parts. The fit is one for the whole picture
(`ScreensFile.SpanFit`, unset = the global one); a screen's own fit counts again once it has no part.

The player remembers the part per connector (`docs/player/modules/composition.md`). `_laid` is what it has, and only what
differs is sent, by one of two ways:

- With the switch that changes it. `LayoutFor(target, …)` gives the parts and fit that hold once that switch has started,
  and they go in the `transition` (or `program.play`, whose first item is the switch): the picture leaving keeps its place,
  the one coming is laid out from its first frame. Every connector whose part changes is named, also one the switch
  doesn't touch. The sync that runs ahead of such a switch says so (`Sync(switchFollows: true)`) and sends no part.
- With nothing to switch (the option, an arrangement, a screen in or out of use, a replug, Follow All while its picture is
  shown already): the sync's one `outputs.span`.

A part a switch brings holds from its start, so while one that changes the layout waits, the sync leaves the parts alone
(`LayoutWaits`) and a `screens:laid` pass puts right what differs once it started, failed or was cancelled. An
arrangement changed meanwhile isn't sent into the waiting switch (that would load it again): its older parts can show for
a frame or two. The same pass sets the own fit of a screen that stays behind alone, which the switch's `fit` can't name.
A command with the app closed waits for that pass before it exits (`WaitLayout`). The rotation's own switches change no
layout and bring none.
