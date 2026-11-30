---
paths:
  - "app/ui/src/components/**"
  - "app/ui/src/views/**"
  - "app/ui/src/hooks/**"
  - "app/ui/src/App.tsx"
  - "app/ui/src/App.css"
  - "app/ui/src/index.css"
  - "app/ui/src/main.tsx"
---

# UI design rules (React renderer, `app/ui/src`)

The owner's look-and-feel decisions and why: `docs/decisions.md` § UI.
The bar: the UI itself is a work of art (`docs/decisions.md` § "Make the UI itself a work of art") — consistent and correct is
the floor; a new element is designed to delight within the toggles and the frame budget.

## Every new UI element (a panel, row, control, badge or overlay) — done only when all hold
- **Theme**: colours only from the theme vars (`--accent`, `--accent-fg`, `--accent-hover`, `--text`, `--subtext*`, `--bg-*`, `--surface*`, `--danger`, `--success`, `--warn`); never a hard-coded colour.
- **Glow**: hover / active / focused / "on" states glow like their neighbours through `var(--glow)` / `var(--glow-sm)`, or add the element's own glow override to the `:root.no-glow` block at the end of `index.css`.
- **Motion — nothing pops**: appear/leave (transform + opacity; keep exits mounted with `hooks/useLinger.ts`), position changes glide, size/state changes morph (framer `layout`, or a FLIP: measure before the change, play the difference back on transform), a list's cards leave and join through `app/ui/src/hooks/usePresence.ts` (Guard: probe-presence), content changes slide or cross-fade, chevrons ROTATE with the springy overshoot (one icon, never a swap), numbers and bars ease.
- **Motion off**: `:root.no-motion` (the "Smooth window animations" toggle AND `prefers-reduced-motion`) = nothing moves, short fades (`docs/decisions.md` § "Fade, never move, with motion off"): an appear, a leave or a content swap cross-fades in place on opacity alone in `--fade-dur` / `FADE_MS` (an exit stays mounted `FADE_EXIT_MS`, a little longer: `useLinger`); every slide, zoom, morph, tilt, spring or glide becomes that fade, or nothing — a hover hold or pointer feedback stays still, a highlight or a caret changes at once; no loop but the spinner; never a flash. CSS under `:root.no-motion`, components through `useMotion()` (framer: `FADE` / `useFadeOff`, `components/motion.ts`), `motionOn(settings)` outside React. Never read `settings.morphs` directly. Guard: each motion-off cell judges its frames with `app/shell/motion-off.js` (only opacity changes, in-between frames on appear and leave).
- **Transparency**: panel/menu fills through `--tr` / `--tr-strong` (`color-mix(… P%)`, P = opacity). Under `:root.bg-live` (live wallpaper behind every tab) a docked panel has no fill of its own: its cards carry the darkness, text over the wallpaper gets `filter: drop-shadow(0 0 3.5px #000)`.
- **Controls**: the themed checkbox/radio (inside `.ck`, `.settings` or `.side-panel`), `components/Select.tsx` (never a native `<select>`), `components/NumInput.tsx` (never a raw `<input type=number>` for a setting), `app/ui/src/components/Segmented.tsx` for any pick-one-of-a-few switch (its sliding highlight, keys and variants; never a row of buttons with an `.on` fill of their own), lucide icons (never emoji) centred on their chip: a whole-pixel glyph with equal whole-pixel margins (Guard: probe-icons `icon:centre:*`, which finds every icon chip on screen).
- **Reuse first**: before building a control, look in `app/ui/src/components/` and the other tab's sidebar for one that already does it (copy: `CopyButton.tsx` / the ID pill; a control's own menu: `ContextMenu.tsx`; go-to: `LocateButton.tsx`; an item's sidebar: `ItemSide.tsx` (one for both tabs, `docs/decisions.md` § "One sidebar for an item, the same on both tabs"); mute: `MuteButton.tsx` (the sidebar's preview volume and Settings' Volume row); a Workshop item's creator / favourite / comments / counts and a row that leads to other wallpapers (`WsListRow`: the creator, a scene's presets, a preset's base): `WorkshopSocial.tsx`; a sidebar's number pills: `sidePills.tsx`; a short list the user orders: `OrderList.tsx`; a one-time tip where something is first met: `Tip.tsx`, its id in `tips.ts`; an empty view that says how to fill it: `NoMatch`); the same action looks and acts the same on every tab. A control used in a second place becomes one shared component, never a copy.
- **Placement**: a fixed overlay inside a card, the playlist bar or a transformed parent portals to `<body>`; pick its z-index against the existing layers in `index.css` (bar glow / filter drawer 45, Steam to-do and drawer 46, modals 50, selection toolbar 55, locator 85, dropdowns 90/91, the window's opening 100).
- **Fit**: a new row or chip takes its container's spacing (never a `margin: 0` over the container's rhythm) and its siblings' fill and edge; the probe measures both with data that shows it (a tag row needs tags). Guard: probe-sidebar `look:sideRhythm`.
- **Proof**: a probe cell covering motion on/off (per-frame samples that pass through in-between states), `no-glow` and `bg-live`, and mid-animation screenshots you LOOKED at. Procedure: the `ui-verify` skill.

## Layout discipline (owner-approved; the item sidebar built on it: `docs/decisions.md` § "One sidebar for an item, the same on both tabs")
- Decide visual details yourself, and write every visual decision beyond the brief as one report line ("added X, because Y").
- One skeleton per concept: the Library's and Browse's item sidebars share one layout; a probe fails when their section
  order differs (probe-hidden `same:*`).
- Each area has one job: info pills = facts and tags, the action area = actions, rows = navigation.
- Show a state on the control that changes it, never twice (no "Subscribed" card beside an Unsubscribe button).
- Every addition names what it replaces (merges into or removes), or says in the report why it can't.
- No hint text under buttons: a reason goes in the disabled control's tooltip or its right-click menu.
- Icons only where they carry meaning; none on a row that is already fully clickable.
- Filters live in the filter column, never as top-bar pills.
- Every UI review compares Browse and Library screenshots side by side.

## Icon motion
- Give every icon its role's motion, never a one-off: act (a verb plays its meaning once on hover — `app/ui/src/components/iconMotion.ts` RECIPES by lucide class), hold (trash lid / folder flap / X / crosshair open while hovered — index.css § icon motion), direction (one nudge; Play launches — out to the right, a fresh one springs in, one accent ring ripples off its button), disclosure (chevrons rotate), object (tilt while hovered — the default), status (glow only, never moves), progress (the only loops), toggle (the new state pops once on a user change, never on mount).
- Start every one-shot from the icon's rest state (first keyframe = rest), even a "pop in": a first keyframe off rest jumps the moment the hover lands. Guard: probe-icons `icon:act:*` (starts at rest).
- Time it with the `:root` springs only: `--spring` / `--spring-dur` for an icon's gesture, `--spring-soft` / `--spring-soft-dur` for turns and returns, `--press-dur` for the press; never a new cubic-bezier for an icon.
- Every icon button squeezes on press through the `scale` property alone (it composes with the rest); a new state-glyph control (like `.seg-opt`, `.ns-btn`, `.wf-seg`) joins the exclusions in both index.css and `iconMotion.ts` SKIP.
- A part that must move on its own (a lid, a flap) uses lucide's SVG children or a two-part icon from `createLucideIcon` (`app/ui/src/components/icons.ts`); no other icon library.
- The magnet (`ref={magnetRef}`, `app/ui/src/components/magnet.ts`) only on a primary action, never on a list's items (a grid of leaning buttons is noise and a listener per card). It leans toward a pointer within the box + 28 px, at most 3 px across / 2 px down, on `translate` alone (it composes with a hover lift on `transform`), written in the pointer's own `pointermove` (no `requestAnimationFrame`), and springs home on `--spring-soft`.
- Springs: `--spring` is a 650 ms damped spring (ζ ≈ 0.42), `--spring-soft` 500 ms (ζ ≈ 0.62), both sampled into CSS `linear()` on `:root` and read by `iconMotion.ts` `tokens()`; a gesture travels 2–5 viewBox units, a turn is 90°–360°.
- One delegated `pointerover` listener plays every one-shot (never one per icon), and never restarts a one-shot that is running. Under `:root.no-motion` no one-shot starts and every icon transition is `none`. Status icons glow statically (`drop-shadow`) and nothing under `no-glow`. Guards: probe-icons `icon:perf`, `icon:*:off`, `icon:status`, `icon:loops`.
- Opt-out from the press squeeze and object tilt: the segmented control, the number stepper, the filter column's tri-state switch, and a section chip's glyph (`.ssection-ico`, `.side-sec-ico`, `.wf-gico`) never acts.
- Guard: `--probe probe-icons.js` (a new acting icon gets an `icon:act:<name>` cell).

## Item sidebar
- One `<aside class="side-panel">` per tab beside the grid, from the top bar's bottom to the window's bottom, width `--side-w` = `clamp(300px, 26vw, 400px)`. From 900 px wide it docks (the grid and the playlist bar end at its left edge and the grid re-fits its columns); below, it floats over the page with a scrim that closes it. It scrolls on its own, down to a 430 px window. Guard: probe-layout `resize:side:*`.
- Its body under the picture stays invisible until its asynchronous parts are in (a scene's properties; at most 450 ms, then whatever it has), then fades in once; reserve a row (the duration) rather than letting it pop in, and cache a scene's properties per path for the session. Never put a section above content the user already sees.
- Rows follow `settingsLevel`: Volume, scene properties and the file actions are Basic; Speed, the loudness line and the Workshop ID Standard. A row hidden by the level still shows when this item has its own value for it.
- Opening it (closed → open) slides the whole panel in from the window's edge on `--side-slide` (528 ms) while the cards glide to their new columns, nearest the panel first, and stay in view under its fill (its `::before`), which fades in over the slide; the content cascades in from 30 % of the slide and from far off (head 192 px, picture 240 px, body 288 px), on `--spring-soft`, each block fading in over its first 120 ms (`app/ui/src/components/sideMotion.ts`, `app/ui/src/hooks/useSideMotion.ts`). Closing slides it out in 260 ms, the fill thinning first and the cards gliding back, then unmounts on a timer a little later (`SIDE_CLOSE_MS`, never an animation-end event); the card goes back to where it was on screen before the opening, its glide ending there (`app/ui/src/hooks/gridKeys.ts` `sideReturn`; scrolled or switched while open, the shown card keeps its place; Guard: probe-sidebar `place:*`). An item switch slides the content like a carousel by where the new card sits (`SidePanel.tsx`). Under `no-motion` the panel fades in and out and a switch cross-fades. Guard: probe-sidebar `side:open:*`, `side:close`, `side:motionOff`.

## Performance
- Keep `content-visibility:auto` on every grid card and playlist bar item (`.pl-item`), each holding its real size while skipped: a card's height from its `aspect-ratio` with `min-height: 0` (no intrinsic or remembered height props it taller), a bar item's from `contain-intrinsic-size`. A placeholder of another height moves every row the user hasn't seen, and a kept scroll offset lands on another row. Guard: probe-layout `tabs:keep`, `tabs:browse`.
- Never write a measured size into a custom property on `.app` or `:root` that changes on a tab switch: every element inherits it, so each write restyles the whole page. Position against the element itself (`anchor()`, as the sidebar does to `.topbar`), and skip a write that didn't change. Guard: probe-layout `perf:tabs`.
- Cards are `memo`'d and read their own slice (`useStore(s => …)`); never lift per-card state into a parent that re-renders the list. Stable keys (`pageUrl` / `videoPath`).
- Hand a list's cards one handler per action that takes the item (`app/ui/src/hooks/useStableFn.ts`), never a fresh closure per card: it re-renders every card on any change of the list. Guard: probe-layout `perf:sidebar`.
- The Library page and the playlist bar stay mounted across tab switches, hidden by `<Activity>` (`App.tsx`): reset what a fresh page starts without (a selection) on leaving (`app/ui/src/hooks/useResetOnLeave.ts`), keep its scroll offset (the browser brings it back with the page), and scope a rule that reacts to a page's parts to the shown page (`.app[data-page=…]`, as the sidebar's docking does). Guard: probe-layout `tabs:keep`, `perf:tabs`.
- Browse is built on each visit and comes back as it was left: its list lives in the store (no request on the way back), its offset in `app/ui/src/hooks/useKeptScroll.ts`, restored in a ResizeObserver's first callback (from the first frame, nothing forced) and only onto the same view; another source, search, filter or sort starts at the top (`browseFor`, the request the shown list answers). Guard: probe-layout `tabs:browse`.
- The playlist bar's row stays mounted while folded and the fold is a transform/opacity slide (`app/ui/src/hooks/useBarFold.ts`); never `{!collapsed && …}` a list (the click unmounted ~300 items in one task). Guard: probe-layout `perf:plFold`, `look:plFold`.
- Never measure layout in a mount effect (it forces the new page's layout inside the click): size from a ResizeObserver callback, or read on the user's next input. Guard: probe-layout `perf:tabs`.
- Animate transform / opacity / filter only. Glow is a static shadow toggled by state (pulse via opacity on a composited layer); never animate a blur radius. No `backdrop-filter: blur`.
- Decode or animate nothing while `!appActive` (the store's focus/visibility flag) — it caused the main-thread freeze.
- Chromium opens 6 HTTP/1.1 connections per origin and slow `/img` loads can hold them all, so media loads from the backend's media origin (`MEDIA` in `api/client.ts`, the API's port + 1) and an API call never queues behind them. Guard: matrix `browse:mediaPool`. Within the media origin a list being replaced drops at once and its cards abort their unfinished image loads (`components/Card.tsx`), so the new list's thumbnails don't wait behind the old. Guard: matrix `browse:switchSource`. A Browse card asks for its gif (`/anim`) only once its still (`/still`, lazy) is in: the still's request already downloads the gif both are made from, and gifs asked at mount queue ahead of the stills on screen. Guard: matrix `browse:gifAfterStill`.
- A card shows, hovered and not, the first kind it has in "On hover" / "Not hovered" (`app/ui/src/components/mediaAssets.ts` `usePreviewKinds`; nothing unhovered while `!appActive`, but a gif played as a video holds its paused frame: `components/MotionThumb.tsx`, Guard: matrix `appear:gifVideo`). Unhovered, every video preview on screen plays its item's clip (`app/ui/src/components/clipSource.ts`, `/clip`), sized from its box by the shared ResizeObserver (never a layout read), never the full file: a full-size `<video>` holds one of the media origin's 6 connections while it plays. Only the hovered card plays its real file; a clip is asked for only while "Not hovered" shows the video. Swap a preview's video only through `app/ui/src/components/PreviewPlayer.tsx` (it continues at the same moment). Guard: matrix `appear:previewOrder`, `appear:videoThumbs`, `clip:size`, `clip:shortToFull`, `clip:hoverHandoff`.
- Keep a gif `<img>` mounted once it has shown and hide it (`visibility: hidden` or opacity 0: unpainted, so none of its frames decode); never unmount it or swap its `src`: either restarts the gif (`components/MotionThumb.tsx` keepHidden). Guard: matrix `appear:gifResume`.

## Interaction rules
- Tooltips (`title=`) only when they tell something you can't see (an unclear icon-only control, a warning's reason, a setting's explanation, a value a short form hides). Never one that repeats the label, explains a click, names an obvious icon, or sits on cards / bar items. Icon-only controls always get an `aria-label`.
- Focus rings only while tabbing: `.kbd-nav` (set by `hooks/focusRing.ts`). Never add a focus style that bypasses it. Guard: probe-sidebar `look:focusRing`.
- Right-click menus are `components/ContextMenu.tsx` only, and only a control's own, for a variant of its action (Unsubscribe → keep the files, Subscribe → download without subscribing); a card has none: its Unsubscribe and Hide / Unhide are the sidebar's, acting on the selection when the card is in it (`docs/decisions.md` § "One sidebar for an item, the same on both tabs"; Guard: probe-hidden `menu:none`, `hide:*`). A right-click on an item opens its sidebar on every tab without applying it or clearing the selection (`focusLib` / `focusBrowse`); a plain click does the tab's main action (Library: apply, and an open sidebar moves to the card; Browse: the sidebar); Ctrl / Shift-click only select (`docs/decisions.md` § "Left click does the tab's main action, right click opens the item sidebar"). Guard: probe-select `*:plainClick`, `*:modClick`, `*:rightClickSel`.
- One right-hand panel per page: the filter panel and the item sidebar share the right side, so opening one closes the other in the store (`setFiltersOpen`, `focusLib` / `focusBrowse`). The filter panel takes the sidebar's width, dock breakpoint and slide (index.css `.wf-col`), so a swap never moves the grid; a docked panel's closed state is remembered per page, the sidebar's never. Guard: probe-filters `swap:*`, `motion:match`, `panel:persist`.
- A page's filter toggle and sort are one split button in the top bar (`app/ui/src/components/SortFilterButton.tsx`), never a row above the grid (`docs/decisions.md` § "Filter the Workshop in a column of three-way switches"); the top bar never wraps from 761 px up (Browse's source pills scroll in their strip, `app/ui/src/components/SourcePills.tsx`; below 1280 px the sort, below 1000 px Import / Undo / Stop fold to their icons and the background work's words to their count (one item's work keeps its words), below 860 px the search to a magnifier that opens in place, `app/ui/src/hooks/useTopbarCompact.ts`; a new control re-measures the fullest bar, Undo and Stop showing, before it picks its width). The status slot (`app/ui/src/components/TopbarStatus.tsx`) stays in the bar with the same room on every tab, so its words never move a control. Guard: probe-filters `split:*`, `search:*`, probe-layout `resize:*`.
- The item sidebar's focus lives in the store by PATH / page URL (`libFocus` / `browseFocus`); per-open work keys on it so a `library-item-changed` never replays an animation. Guard: probe-sidebar `lib:still`.
- A portal still bubbles through the React tree: wrap portal content in a `display: contents` element that stops click/contextmenu/pointerdown/keydown, or declare it outside the clickable parent. Guard: `--probe probe-plmenu.js`.
- While a slider is held, swallow every key (`hooks/rangeDrag.ts`, `shortcutsBlocked()`). Guard: matrix `keys:sliderHeld`.
- Grid keys go through `gridOwnsKey` (`hooks/gridKeys.ts`): never while a menu, dropdown, modal or held slider owns them.
- Sliders drag-preview live (throttled ~90 ms `api.preview` naming the edited items' paths) and persist debounced (250 ms, one timer per field); unmount flushes a pending persist.
- A numeric field shows exactly what is typed while focused, commits only a complete in-range value, and clamps on blur/Enter (`NumInput`). A transition duration of 0 ms is a cut.
- A Settings row whose only control is a checkbox/radio is a `<label>` (click anywhere ticks it).
- A missing dependency shows a `WarnIcon` on its row (`components/FeatureWarn.tsx`); the control stays usable.
- The password field in `components/SteamPasswordModal.tsx` is uncontrolled: read once on submit, emptied, never in React state or the store.
- Smooth wheel scrolling: every `.scroll` container and the playlist bar row takes the ref `useSmoothScroll(ref, axis)` returns (it fills `ref` too, and binds whenever the element appears); notched wheels glide, touchpads and motion off scroll natively. Never set `scrollbar-width` / `scrollbar-color` (Chromium then ignores `::-webkit-scrollbar`).
- Settings levels: a row's level comes from `LEVEL_OF_KEY` in `src/settingsLevel.ts` (or `Row`'s `lv`); hidden settings stay saved and live. Tests find rows by label (`m.row(label)`), so a rename updates `app/shell/probe-*.js` too.

## Settings words (names and hints)
- A name says what the setting does, from the user's side, in sentence case: a short verb phrase for a behaviour
  ("Pause behind windows", "Stay paused when switching", "Mute when other apps play audio"), a plain noun for a value
  ("Loudness target", "Video preview quality"). Familiar product terms are fine ("Audio normalization"); internals aren't.
- A name is honest: it says what really happens, not what we wish it did ("other apps play audio", not "other audio
  plays", when it can't tell the sounds apart). Units go in the name only for a raw number ("Come back after (ms)").
- A hint exists only when it adds something the name doesn't: no hint that repeats its name, a default, or the obvious.
- A hint starts lowercase and runs one plain sentence, or two or three short ones ("when reached, switches even
  mid-video. A pause stops it. 0 turns the limit off."): what it does or when, then what 0 / off means, then a cost
  or a need ("needs Wallpaper Engine", "the heaviest, noticeable at 4K").
- No em dashes, semicolons or `·` lists; commas and periods only. Examples go in parentheses, an open list ends in
  `…` ("(Spotify, Strawberry, browsers, VLC…)").
- No reassurance or decoration ("so switching never blasts your ears", "peeking through between the cards"), no
  internals (how it measures, which process, engine defaults), no history.
- A choice row's hint explains the CHOSEN option only ("Frozen: both hold still…"), or, when the options compare
  better side by side, one short "Option: what it does." sentence each ("Auto: … This wallpaper: … Global: …").
- Before renaming, grep `app/shell/probe-*.js` and `scripts/test-*.sh`: tests find rows by name.

## Comment tags (grep these)
- `// PERF:` perf-critical — don't "simplify". `// COOL:` motion/glow intent. `// API:` coupling to a backend contract.
