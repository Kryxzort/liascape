---
paths:
  - "src/player/src/bin/liascape-switcher/**"
  - "src/backend/Web/SwitcherOps.cs"
  - "scripts/test-switcher.sh"
---

# The quick switcher (`liascape switcher`)

A native layer-shell client built with the player (`src/player/src/bin/liascape-switcher/`), started by the launcher for
a compositor keybind. Why it is its own small client: `docs/decisions.md` § "Open the quick switcher as its own small
layer-shell client". Guard for everything below: `scripts/test-switcher.sh`.

## What it shows and does
- Ask the CLI for everything, never a state file or the API directly (the player's own socket only for its
  `capture`, `wallpaper.rs`): `$LIASCAPE_BACKEND switcher-list --opened-on -` at every open
  (the list, the search corpus `library`, the playlists, the look) and `switcher-pick <path> [<playlist>]` on Enter
  (`data.rs`). Both work with the app closed; the pick goes through a running backend when there is one
  (`ActionForward.TryPost`).
- Build the list's order in `SwitcherOps.List` only, and open on what plays (`start`); the switcher only moves through
  it and searches the first `library` items (`model.rs`), so a card hidden in the Library or only in the bar is never
  found. The owner's rule: what played to the left of what plays, the latest nearest; what plays next to the right.
  A playlist bar with a rotation running follows the player's own order, sequential or shuffled: the right side is the
  program's `upcoming` (`Order::upcoming`: what successive nexts play, to the cycle's end), never an order guessed
  beside it. With no rotation, the bar's order (sequential) or the ones played lately left of the rest (shuffled); with
  no bar, the library, its rest by newest added to the right; what plays is in that list even when it is hidden in the
  Library (the search still leaves it out). With an unreadable `hidden.json` the library is left out of the list and the
  search and the switcher says so (`hiddenUnread`, `Model::empty_words`), never listed whole. Read the
  clip store once per listing (`ClipStore.WidestFiles`), never once per video: the list names the whole library.
  Read the player once for it (`src/backend/Player/PlayerState.cs`: the screens, what plays and the rotation's order of one `state`),
  never a second read for what plays: a rotation step between two reads marks another item playing than the one the list
  opens on.
- List what Enter goes on with: the target by `ScreenTarget.ForEnter`, then whose bar, rotation and picture that target
  shows by `ScreenTarget.ShownBy` (its own, or All's while it follows All), the same two `Pick` uses; never All's
  unconditionally, never a rule of the list's own. The list reads only: no screen sync, no player started (with none
  running every known screen counts as connected).
- Start `switcher-list --opened-on -` at the switcher's own start and name the output on its stdin at `surface_enter`
  (`data.rs` `fetch`): the CLI reads the library meanwhile and waits for that line only when it decides (keybinds on the
  focused screen, a screen with its own wallpaper; 3 s, then All's). Never start the CLI after the window is up (its whole
  start on top of the opening time), never ask the compositor's focus instead: Enter names the output of
  `surface_enter`, and only Hyprland and Sway say theirs. Guard: `scripts/test-switcher.sh` § "list: the screen Enter
  acts on", § drive "…its list then opens on what plays there".
- List what Ctrl+Tab steps through in `SwitcherOps.List`'s `playlists`: that list first, then each saved playlist A to
  Z in its own order (the bar's own saved one not again). Enter on a saved playlist's card names it
  (`switcher-pick <path> <name>`): it goes into the bar and plays from the card (`AppOps.PlayNamedPlaylist`'s `from`). A card that can't
  play is refused before the bar is saved: a running rotation keeps its history.
- Keep the view, the grid's tab, the playlist and what each key does in `model.rs` (pure, unit-tested): Down from the
  strip opens the fullscreen grid of the same playlist on the same card; there the arrows move both ways, Up from the
  top row or Esc goes back to the strip (Esc again closes), Down on the last row wraps to the top; Tab / Shift+Tab
  switch Playlist and Library (by recent, the playlist's cards marked); Ctrl+Tab / Ctrl+Shift+Tab step through
  `playlists`, round, in both views. A switch keeps the card where the new list has it. Typing in the Playlist tab
  finds only its own cards; the strip and the Library tab search the library. A held Up stops at the top row and a
  held Esc never closes after closing the grid. Text from outside the keys (an input method's commit) goes through
  `App::typed`, as a key's. A key pressed before the list is in is kept and done as it opens (`Early`), Esc at once.
- A listing that fails still opens the switcher, saying the CLI's reason in the app's default look (`app.rs` `look_drawn`);
  Esc or a click closes it.
- Enter fades it out and gives the keyboard back at once, then waits for the pick: a pick that fails brings it back
  with the CLI's reason. One switcher at a time (`$XDG_RUNTIME_DIR/liascape-switcher.lock`); running it again closes it.
- Open the lock without following a link, and without `XDG_RUNTIME_DIR` only in a folder of this user's own that no one
  else can write to (`main.rs` `private_dir`). Signal the pid the lock names only when the kernel lists it as the
  lock's holder (`holds_lock`, `/proc/locks`): a crashed switcher's pid can belong to anything since.
- Read one keyboard and one pointer, each kept with its seat; let one go only when its own seat loses it, then take
  another seat's (`wl.rs` `lose_input`).
- Type through the compositor's input method too (`ime.rs`, `zwp_text_input_v3`, bound only when offered; without it
  the switcher is what it was): enable it on the seat's `enter` (content type, the caret's rectangle, the search text as
  the surrounding text), tell it each change of the text with its cause, and apply an IME batch only at `done`: delete,
  then insert the commit, then show the new preedit (drawn underlined at the caret, never in `query` until committed;
  the range the IME highlights inverted in the theme's colours, `text::spans`; a cursor off the text's character
  boundaries hidden).
  The IME grabs the keyboard in the compositor, so a key it takes never reaches the xkbcommon path; filter none here.
  Guard: `scripts/test-switcher.sh` § drive "an input method", `ime.rs` tests.
- Where Enter plays is the backend's call, by the "Keybinds act on" rule (`ScreenTarget.ForEnter`): the switcher only
  names the output it opened on (`switcher-pick … --opened-on <json>`: connector, make, model and description, so two
  monitors of one model are told apart by `ScreenIdentity`, never by the connector alone). `all`: every screen follows
  All again. `focused`: the screen it opened on. `picked`: the carousel's. A screen gone or out of use, or the only one
  while it follows All: every screen. On one screen a card goes on with the rotation that screen shows, in its own bar
  (`SwitcherOps.PickOn`), the others play on. Guard: `scripts/test-switcher.sh` § "pick: the screen it opened on".

## Drawing
- Draw premultiplied with real alpha onto transparent black: unlike the player's surfaces the compositor blends this one
  over the desktop. Keep the layer `Overlay`, all edges anchored, exclusive zone −1, keyboard `Exclusive`, no output
  named (the compositor's focused one), namespace `liascape-switcher`.
- Copy the desktop once (wlr-screencopy, shm) after the surface's first, fully transparent frame lands on its output,
  then blur it on the GPU, keeping the copy to blur again when the strength changes; take every shm format a compositor
  offers for it (`app.rs` `upload_format`: 24-bit on wlroots' headless outputs, 10-bit on a 10-bit monitor); open on the
  dim alone when the compositor can't copy or the copy takes longer than `CAPTURE_WAIT_MS` (a later copy could hold the
  switcher's own dim). Copy it whatever the background is: the list that names it isn't in yet, and a live change to
  Blur needs one from before the switcher drew.
- Draw the copy upright on a turned or mirrored output (`turn.rs`): screencopy never says which way up it is. wlroots
  and Hyprland before 0.57 copy the output's own buffer, transformed as `wl_output.transform` says; Hyprland since 0.57
  copies the desktop upright. Decide by the copy's shape against the output's mode (`left_in`), and where that can't tell
  (a half turn, a mirroring, a square panel) by Hyprland's version, asked on its socket only then; KWin's picture is
  always upright. Guards: `turn.rs` tests, `scripts/test-switcher.sh` § drive "a monitor turned".
- On KWin (no screencopy) ask its `org.kde.KWin.ScreenShot2` for the output's picture instead, off the loop
  (`kwin_capture.rs`: `CaptureScreen` by the output's name, native resolution, the caller's windows hidden, raw pixels
  down a pipe), at the same moment, under the same `CAPTURE_WAIT_MS` and through the same blur (`App::blur_desktop`); a
  refusal, no KWin or no bus is the dim alone. KWin before Plasma 6.8 serves only a program a desktop entry names with
  `X-KDE-DBUS-Restricted-Interfaces=org.kde.KWin.ScreenShot2`, by its Exec's real path: install.sh and the flake write
  `liascape-switcher.desktop`; the AppImage can't (its path moves).
- Draw the background `look.background` names (Settings → "Quick switcher background", `app.rs` `backdrop_layer`):
  blur (the copy at `blurPx` × the scale, under the theme's dim), dim (no picture: the dim alone at its amount, so the
  compositor shows the live desktop through it, KDE too) or wallpaper (the player's `capture` of the switcher's output,
  else of its first, asked over the player's socket off the loop, `wallpaper.rs`: a screencopy holds the windows; the
  blur's dim while it comes or when no player answers). A live change cross-fades the old mode out (`SWAP_MS`,
  `FADE_MS` with motion off).
- Follow the app's look from `switcher-list`'s `look`, live (settings.json watched while open): the theme's colours,
  glow on/off, motion (the carousel's `--spring-soft` glide and staggered rise, the grid's rise staggered from the
  picked card, its row scroll and the tabs' underline gliding, the search box gliding between the strip and the grid,
  the grid's highlight gliding to the card moved to while that card lifts and grows on the same spring, a hovered card
  lifting and glowing as a Library card does (none while the cards move under a still pointer, then the one that came
  under it; none once it leaves: `layout::Pointer`): `anim::LIFT_PX`, `HOVER_MS`, `SHADOW_MS`, `app/grid.rs` `Lift`, a card's
  lift dropped the frame it isn't drawn (`grid::retire`: nothing else steps it); a click hits a card where the last
  frame drew it, lifted and grown, and only in the view coming in (`layout::topmost`; its slot answers only before a frame
  drew that view, `layout::hit_drawn`) and the search box where it is drawn mid-glide (`app.rs` `search_hit`); a still or
  a preview's first frame fading in, and a reversed view change running on from the grid's amount it had, keep frames
  coming (`Stills::fading`, `Tiles::fading`, `anim::view_amount`), up to one drawn at the animation's end
  (`anim::Frames`); off: only `FADE_MS` opacity fades, the highlight and the
  picked card's lift at once),
  or the desktop's reduce-motion (`desktop_motion.rs`: the settings portal's `enable-animations`, else KDE's
  `AnimationDurationFactor` 0, the user's `kdeglobals` over the `XDG_CONFIG_DIRS` ones; read once at start off the loop,
  bounded to 250 ms, no answer = motion),
  translucency (the chrome's fills at 65 % and a lighter dim). Timings come from `anim.rs`, the UI's own values.
- Play previews as the player's sources do (`tiles.rs`): the render API with `sources::mpv::get_proc_address` (its
  `glFenceSync` stub needs `opengl-pbo=no`), FLIP_Y 0, the render context dropped with GL current before its core, cores
  closed on `sources::reaper`, a half-opened one too (`tiles.rs` `release`). Close a started preview in two steps
  (`tiles.rs` `retire`): `stop` its core, then free its render context once the core says `Idle` (`Tiles::free_idle`,
  `DYING_LIMIT` at most): freed with the VO still up, `mpv_render_context_free` waits on the core's thread, 8-35 ms of
  the loop a close. The ones letting go count toward `KEEP`, and one retires a frame. Make and initialize each core on an
  opener thread (`tiles.rs` `make_core`, `OPENERS` at once) and give it only its render context, its `loadfile` and its
  texture on the loop, one a frame, only after the first frame with the carousel, so neither the open nor a frame
  waits on a core's start or a shader compile; a core whose card went before it came goes to the reaper without a
  render context (`Tiles::pump`). A core whose card isn't wanted (scrolled past, hidden by a search) never asks for
  a frame: neither to start it (`Tiles::unstarted`) nor for its pictures (`Tiles::pump`).
- Show the grid's cards from their stills (`stills.rs`: a JPEG or PNG decoded and scaled to cover the card, at its own
  buffer px grown by `anim::PICK_SCALE`, on two worker threads, uploaded as a plain texture, all of them under
  `BUDGET_BYTES`), never a core per card; a still smaller than its card gives way to the item's video's frame
  (`stills.rs` `pick`: the listing's `frame` when made, else `switcher-still <video> <width>` at `frame_width`), never a
  small picture enlarged. Sample a preview drawn smaller than it is made from its mip levels (`tiles.rs` `mip`, made
  again after each frame), never by rendering it again at another size: mpv's first frame at a new size takes the loop
  tens of ms. A card with no
  JPEG or PNG (only a GIF, a WebP or a video) shows a first frame from the Library's own `/still` cache: the listing's
  `card` when one is made, else its `frameOf`, which the same workers hand to `$LIASCAPE_BACKEND switcher-still`
  (ffmpeg, never on the loop, never a listing waiting on it). Only the picked card plays live (`tiles.rs`), and once
  the grid is in the strip's other cores close, one a frame (`Tiles::close_unwanted`). Run the grid's rows to the
  screen's bottom, its last one cut there (no fade), and scroll by just enough (a fraction of a row) to show the picked
  row whole (`layout.rs` `Grid::follow`). Ask only for the cards in view and the rows beside them, the picked card's first; lay
  out at most `NEW_TITLES` new card titles a frame (`src/player/src/bin/liascape-switcher/app/grid.rs`), so the
  grid shows within a frame of Down.
- Map font files (`text.rs` `map`), never read one whole: a fallback face (a 20-40 MB CJK font) loads on the loop the
  first time a title needs it.
- Shape every title before it is drawn (`text.rs` `shape_line`): bidi runs from `unicode-bidi` in visual order, each
  split into stretches of one face and shaped by `rustybuzz`; measure the width and cut the "…" from the shaped glyphs
  (`fit_line`: the ellipsis is shaped with the kept prefix, the cut falls on a cluster start), never from per-character
  advances. A face is given to the shaper only when a title needs it (`Chain::shaper`), so a fallback face stays mapped,
  not read.
- Exit through `libc::_exit` after the last frame and never drop the `App` (`main.rs` `run` forgets it): libmpv aborts
  when a preview's core goes before its render context, and EGL's teardown under running mpv threads crashes.

## Trace
- `LIASCAPE_SWITCHER_TRACE=1` prints one JSON line per event on stderr (`shown` with `wall_ms`, `selected`, `query`,
  `view` (the view, tab, playlist, columns, titles, marks), `grid_shown` with `wall_ms`, `frame` (with its `cores`
  and `stills`, and the previews' cost on the loop by part, `tiles.rs` `Cost`: `pump_ms`, `render_ms`, `first_ms`,
  `free_ms`, `target_ms`; the grid's drawing `grid_ms`, the swap `swap_ms`, the titles rasterized `labels_made`),
  `still` (a grid card's picture uploaded: its `title`, size `w` `h`, `file`, `src_w` `src_h`),
  `selected` (with the grid's `scroll`), `hover` (the `title` of the card the pointer came over, null: none), `ring` (the grid's highlight while it glides), `backdrop` (the background's
  `mode`, what it `shows`, `dim`, `sigma`), `desktop` (KWin's picture: its `size`, or the `error`, and `took_ms`), `pick`,
  `picked`, `look`, `close`); the test drives and times the switcher by them. Rename one only
  with the test.
