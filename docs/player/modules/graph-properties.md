# Graph and properties

Covers `src/player/src/graph/` (`mod.rs`, `props.rs`): the player's single source of truth. Rules:
`.claude/rules/player/core.md` § Graph and properties. The schema itself (every prop, type, default, range) is
`props.rs`; read it there.

## Nodes and ids

Every output, layer, source, effect and program is a `Node` with typed props. Outputs are `out:<connector>`,
given explicitly; creating one also creates `lay:<connector>:main` with empty `content`. Other nodes auto-id as
`src<n>`/`lay<n>`/`fx<n>`/`prog<n>` (independent counters) or take the caller's id. The `player` node exists from
`Graph::new()`. Node ids may contain `:` but never `.`: a `PropPath` splits at the first `.`, so
`src7.gain.xfade` is node `src7`, prop `gain.xfade`.

## Aliases (`Graph::resolve`)

- `out:*`, `lay:*:main` — every output / main layer, sorted by id.
- `outs:<group>` — every output in use (`enabled`) whose `group` is `<group>`, sorted by id: an output group. The
  backend gives each screen following All the group `all` and each screen with its own wallpaper its own group, and
  targets switches and programs at the group, so its members can change while they run. A group name has no `.`,
  `:`, `*` or spaces.
- `cur:<c>` / `cur:*` — the source an output's main layer shows: the source itself, an effect's `to` side
  mid-transition, nothing when `content` is unset or dangling.
- `srcs:<c>` / `srcs:*` — every source whose picture is on that output (any layer, directly or as either effect
  side) plus every source an in-flight transition on it holds (pending B, held A's); `snapshot` sources and the
  recipe's graves excluded. The transition half is pushed by the runtime after every start/cancel/tick
  (`Graph::set_transition_sources`), and a parked wallpaper stays in it (`Graph::set_parked`). Global settings go
  here because `cur:` misses an in-flight transition's pending B, which would then take over with the old value.
- Anything else is a concrete id.

A broadcast alias that matches nothing is still type-checked and succeeds with no targets; an unknown connector or
concrete id is `no_such_node`.

## Change tracking

- `drain_changes()` returns every `set` since the last call, one entry per resolved node, in order; the runtime
  forwards them through `SourceHost`. Creation is never a change (there is no live source yet to forward it to).
- `set_observed`/`set_observed_on` write what a live source reports (`ready`, `duration`, `time_pos`, size,
  `paused`, `kind`, `loading`, …), bypass `read_only` and never enter `drain_changes`.
- `set_animated` (the Animator's per-tick writes) and `gain.<slot>` sets don't move `picture_rev`; every other
  mutation that can change a picture does. The redraw policy compares it per output.
- `demand_rev` moves only on routing changes (what shows what, sizes, `span`, `scene_fps`); scene demand and the
  `redraw::Routes` cache are rebuilt only when it moves.

## Snapshot shape (`state.graph`)

One object keyed by node id; each node has `kind` plus every schema prop, defaults included. A source's `kind` prop
(`video`, `image`, `color`, `snapshot`, `scene`) overwrites the node kind there, so recognise sources by their extra
fields: `gain` (only the set slots, dB) and `gain_effective_db` (their sum, clamped to [−96, 12]).

## Which screens are heard (`src/player/src/heard.rs`)

Once output groups show different wallpapers, `player.sound_from` `{order, screens}` says who is heard: `order` is the
user's list (connectors, `all`, `loudest`), `screens` every connector in the arrangement's order (it settles ties). The
first entry that applies wins:

- A connector stands for what its group shows (one following All: All's wallpaper). It is passed over while the output is
  gone or out of use, or its wallpaper has no sound: no audio stream, a broken scene, a silent track (`loudness_lufs` at
  −96 or below). A muted screen or a volume of 0 is the user's silence, not a missing sound: it isn't passed over.
- `all` = every one. `loudest` = the highest of `loudness_lufs` + `gain.user` + `gain.override` + `gain.screen`, each where
  its ramp ends, so nothing in the music can move it.
- An empty list, fewer than two groups showing something or none with sound: every one is heard.

The player decides because a rotation goes on with the app closed, and its next item may have no sound. The backend sends
the list and each source's `loudness_lufs` (`.claude/rules/backend/player-adapter.md` § Targeting).

The choice is worked out with every `sync_sources` and written to `gain.heard` (0 or −96) as a 30 ms ramp; every source
keeps playing. A switch's B, or a restored source waiting for its picture, gets before it shows the value it will have
then, so the transition fades it in as audible or not at all. An effect counts as showing its incoming side, so who is
heard changes as a switch's effect starts. Under a full-live effect another screen's source then comes or goes over the
rest of that effect, in equal power and on the play clock, so a pause holds both; an effect cut short ends it in 30 ms.
Only effects on the groups heard before and after set that length. Under reveal and frozen it takes 30 ms, as the
effect's own outgoing side does. That outgoing side keeps its value (the transition takes it out) unless a new
`sound_from` wouldn't have heard it. A source two groups show is heard if either group is. While an output that shows
nothing yet waits for the wallpaper that will be heard (a restart), the others stay silent if they were, so none plays
in its place; one already heard plays on. An empty output a switch is on its way to goes by the switch's wallpaper, also
while the old one opens to stand in for it; that one counts once it is on the layer.
Reported by `player.sound_by` (the entry), `out:<c>.heard` and the event `sound.heard`. Guards: `heard.rs` unit tests,
`src/player/tests/api.rs` `the_sound_list_picks_who_is_heard`, `a_fade_hands_the_sound_to_another_screen`,
`a_handover_keeps_to_its_own_effect`, `a_reveal_hands_the_sound_over_at_once`,
`tests/supervise.rs` `a_restart_keeps_the_same_screen_heard`, `a_slow_switch_and_its_stand_in_are_heard_as_they_show`,
adapter IT § "screens: who is heard".

## Player-level pause

`player.paused` is a writable bool the player owns (restored from the snapshot, never re-asserted by the backend).
It must not be written into each source's `paused`: the recipe holds sources paused on purpose (pending B, reveal
and frozen A's), and a resume would un-pause them. Instead:

- `SourceHost` applies `node.paused || player.paused || holds` to every source it hosts; the node keeps what a
  `set` or the recipe put there, so a recipe-held source comes back held after the resume. The holds are the cover
  hold and the low-VRAM hold (`Runtime::held`).
- The `paused` mirror (a source's real state echoed into the graph) is suspended while the player is paused, so the
  OR'd value never corrupts the node.
- `Runtime::now` excises paused time, so the Animator and the recipe freeze without knowing about the pause. In
  stepped mode the virtual-time advance is gated the same way.
- The `sources` probe shows `effective_paused` beside the node's raw `paused`; it is deliberately not a graph prop.
