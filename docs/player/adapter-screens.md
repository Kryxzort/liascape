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
known in the group it has, and the next switch syncs again. A screen All takes back with an apply or a Play is
regrouped with `switch_follows`: it keeps its picture until that switch starts, or All's old one would flash up on it. `GroupOf` / `ConnectorsOf` / `Connected` read the last
sync. Triggers: `Ready` once per player process, `ReapplyAll`, an events subscribe, `output.added|removed|changed`, a
`/screens` change; one pending at a time (`screens:sync`).

A switch names a target: `"all"` goes to `out:*` while no screen is own, else to `outs:all`; a screen's id to
`outs:<id>`. Each target has its own intent (`_intent`, `_ownIntent`), put back by `ReconcileShown`; by
`ReconcileScreens` after a sync that moved an output, or that an `output.added` came before (unplugged and back between
two looks, the outputs read the same), while some screen (connected or not) has its own wallpaper; by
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
  doesn't touch, and also with nothing wanted or laid while another switch still has parts to bring (`PartsToCome`):
  unnamed, those would show later. The sync that runs ahead of such a switch says so (`Sync(switchFollows: true)`) and
  sends no part.
- With nothing to switch (the option, an arrangement, a screen in or out of use, a replug, Follow All while its picture is
  shown already): the sync's one `outputs.span`.

A part a switch brings holds from its first frame on screen: an effect's start, a cut's handoff (a cut fades the old
sound out for 30 ms first, the old picture still up). So until then the sync leaves the parts alone (`LayoutWaits`), and
a `screens:laid` pass puts right what differs once it shows, failed or was cancelled. An arrangement changed meanwhile
goes out as every part in one `outputs.span`, which the player hands to the waiting switch (its reply's `with`): the old
picture stays where it is and the new one comes in the new arrangement. The `screens:laid`
pass also sets the own fit of a screen that stays behind alone, which the switch's `fit` can't name. A command with the app
closed waits for that pass before it exits (`WaitLayout`). The rotation's own switches change no layout and bring none.

## Scene frame rate

`out:<c>.scene_fps` is the screen's own (`ScreenSetup.SceneFps`, 0 = its refresh rate) or the global `SceneFps`
(`ScreenRules.SceneFps`); there is no per-wallpaper level. A screen following All has its own too: the player holds each
output to its rate and ticks the shared scene at the highest of them (`docs/player/modules/scene-source.md` § Rates), so
nothing drifts and no source is added. Every part of one picture takes the global, since two halves at different rates
would tear, and an output keeps it until the switch that takes it out of the picture has started.

Every sync sends the rates that differ from the player's `state` (`PutSceneFps`): a change of a screen, a replug, a new
player's first sync, the reapply. A change of the global alone sends them without the rest of a sync (`QueueSceneFps`). A
rate the player didn't take is asked for again at the next switch, as a group is.

## A wallpaper set per screen

A library item's own volume, speed and scene properties are the same on every screen, or set per screen (the sidebar's
choice, `POST /library/per-screen {path, on}`). Its index entry then has `screens`, a place → `{volume, speed, sceneProps,
sceneLoudnessFp}`; a place is `"all"` (the screens following All) or a screen's id. `{}` is chosen with nothing set yet;
no `screens` is the same everywhere.

What a source plays with, nothing multiplied: the item's drag, its value on that place, its own value, the screen's
drag, the screen's value, the global's drag, the global. `LibMeta.At(place)` gives the entry as it is on a place, with the
loudness of the audio configuration its scene properties make there, and `Desired`, `SourceProps`, the loudness seeds and
a program's items all read that one. The place comes from `Lvl.Place`: the own screen every output showing the source
belongs to, else `"all"`.

No value lands on another screen's picture, and no source is added for it: a switch loads a source of its own, so the same
wallpaper on All and on an own screen is two sources whether or not it is set per screen; outputs share one only within a
group (following All, a replug, one picture across the screens), and that one is All's. A screen that starts to follow, or
to have its own wallpaper, shows the shared source until its switch: All's values hold. While no output shows a source (loading,
built ahead) its place isn't known, and a pass leaves these properties as it was created with.

- A save with `place` is there alone, dropped when it equals what the place has without it; one on an item that is the same
  everywhere is refused (409). One without a place is for every screen: the item's own value, cleared on every place. That is
  a multi-selection's edit, and a script's.
- The volume keys and `liascape volume` act on what All plays, so on `"all"`. The tray shows that one.
- "Same everywhere" keeps All's values, or the item's own where All has none. If that drops a value, it is a step on
  the Undo stack (`AppOps.ScreensUndo`), and the pictures its picture slots name stay until that step is gone.
- A scene is estimated once per place with properties of its own (`SceneLoudnessPlanner.Places`); a measurement that completes
  re-pins only the sources in its configuration.
- A place whose screen `screens.json` has no more goes with the item's next per-screen save. A trash keeps the whole entry,
  so its Undo brings these back. A preset is an item of its own, with its own `screens` over its preset values.
