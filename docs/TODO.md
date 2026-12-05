# liascape — TODO

Running list of things found while working that aren't done yet. Newest context first within each section.
Delete an item in the commit that does it (the commit message is the record). Product work only — the repo is public;
one person's own reminders go in their gitignored `CLAUDE.local.md` / `docs/NIGHT-NOTES.md`. Design of the player: `docs/player/architecture.md`.

## Queued (in order — the next thing to pick up)
46. [ ] Motion off still moves three things (the nightly motion-off judge, first night it ran; each reproduces alone):
       probe-intro `intro:off`: `.intro-ring` keeps its `intro-ring` scale animation, `.intro-card` and the Library's
       `.card.lib` fly by `element.animate()` (transform 260 ms, translate 480 ms); `.dl-fill`'s `transition: width .2s`
       (`app/ui/src/index.css`) runs with motion off in probe-import `import:link:off|reduced` and probe-steam
       `steam:todoMotion:off`. Make each jump with motion off (`.claude/rules/ui/design.md` § Motion off); the judge's
       cells are the guard (`--nightly --probe <file> --only '<cell>'`).
35. [ ] (owner) Keybinds act at once: `liascape volume up` / `down` isn't instant, and every other keybind command gets
       the same treatment. Measure key → heard / seen change per step on a private backend and player, through the
       installed and the dev launcher: the launcher's bash, .NET's start, `ActionForward` (a `/health` request, then
       `/action`, two `HttpClient`s), the action itself (settings lock and write, player queue), the player's volume ramp.
       Also repeated presses and a held key: none lost, none queued behind a slow one. Then cut the largest steps (a
       native client over the control socket or the API instead of a .NET process per press is one candidate).
40. [ ] Four faults found reviewing the slow-backend opening and the picked scene files:
       - The Library's Retry does nothing while a read of the pass before it hangs: Retry joins that pass, and no request
         has a time limit (`store/index.ts` `retryLibrary` / `resync`). Guard: a hung read, then Retry returns and reads again.
       - A library the backend refused (an HTTP error) shows as "Liascape's backend isn't answering" when another read of
         the same pass hangs: the error waits for every read (`readBackend` `libFailed`). Guard: a /library 500 with a side
         read held shows the backend's own words.
       - Hidden cards show in the Library while a side read hangs: the 15 s fallback (`init`) publishes the cards without
         the hidden ones, even when /hidden answered. Guard: a hidden card, a side read held past 15 s, the card stays out.
       - A picked scene file can be deleted while an Undo still needs it when a source's folder can't be read:
         `LibraryStore.ReadIndex` takes the unreadable index for none (`AtomicFile.ReadJson`'s `File.Exists`). Guard:
         `scripts/test-presets.sh` § 2 picked files, an unreadable index folder keeps the pick.
36. [ ] (owner) The playlist's Play still feels slow, in your own window: the bar's Play now shows "Starting" within a
       frame of the press, and a Play of a library-sized playlist reaches the player in ~50 ms, not ~3 s. Both were measured
       in a private window over a copy of the library (`node scripts/bench-live-ui.mjs play`: Vite dev and built UI, shuffle,
       from a single wallpaper and from a playing playlist). Left: the owner's own window, playlist and monitors, and a Play
       while the player isn't running (the bench's cold runs timed no switch: the player's event log restarts with it). A
       real scene's load is item 1.
37. [ ] (owner) The dev stack runs current native builds: only `scripts/dev.sh` builds the release player, scene worker and
       tray, so a login session (`liascape-watch`, `liascape-dev`) kept a days-old player and had no tray binary at all
       ("tray: not started: no liascape-tray"), with nothing shown in the app. Build what is missing or older than its
       sources when a landing touches `src/player` or `src/tray`, never restarting a playing player; and the app's status
       says when "Show a tray icon" is on but the helper is missing.
38. [ ] (owner) Changing the volume from the tray's menu doesn't need the menu reopened per step: the bar draws and closes
       a dbusmenu menu (noctalia 4 hides it after every `triggered()`; the protocol has no keep-open flag), so the Volume
       submenu offers preset levels (0 / 25 / 50 / 75 / 100 %, the current one ticked), one pick and done. Guard:
       scripts/test-tray.sh.
39. [ ] (owner) Low VRAM can switch to a light wallpaper instead of freezing: one more choice of the low-VRAM setting
       (`player.vram_low_mode`, beside the modes there now; live, like every setting). With it, a wallpaper that doesn't fit
       gives its place to a light one and comes back when memory allows: a timed playlist goes to its next item that fits; a
       single wallpaper, or a playlist where nothing fits, shows a light stand-in (a picture or a video; which one, and
       whether the user picks it, is settled in the brainstorm). It switches only once memory has stayed low for 10 s, so a
       short spike doesn't (until then the hold acts as `stop` does now: the last frame, memory freed). Composes with manual next / previous, random, advance on
       end, restore, and a transition already running, which finishes instead of stopping half-way in every mode (a 3.65 GB
       scene was held at 84 % of the running effect for an hour on an 8 GB card). The now-playing line says why.
       Also `vram.held` logs again on every re-check (200 events in 44 min): once per hold. And agent rigs
       (`agent-window.sh`): `up` refuses while free VRAM is under 2.5 GB, and an idle rig is taken down.
43. [ ] Glow off: two hovers show only as their glow, so with Glow effects off nothing says the pointer is on them
       (probe-look `glowOff:hover`, nightly, red for both): Settings' Mute wallpapers button while it is on
       (`.side-mute.on`) and Browse's Filters button while its panel is open or a filter is on (`.ss-filter.on`). Give
       each a hover its neighbours have without a glow (a fill, a border).

45. [ ] probe-filters `search:keep` fails under load and passes alone (twice in the flake log): at 840 px, after a blur
       holding "k1" the search reads folded where it should stay open. Find whether the blur lands before the held query
       is seen (an order the load exposes) and fix it, or delete the cell if a cheaper one guards the same.
47. [ ] Three faults in the nightly's own checks: the motion-off recorder (`app/shell/motion-off.js`) looks a
       transition's or an animation's effect up with `ev.target.getAnimations()`, which holds no ::before / ::after
       effect, so nothing moving on a pseudo-element is ever reported (needs `{ subtree: true }` matched on
       `effect.pseudoElement`; a planted ::after case in probe-look `judge:planted`); `app/shell/motion-off-judge.js`
       swallows a failed JSONL write, the run's only gate, so the run passes; and `probe-preview.js` is a stand-alone
       diagnostic (it takes a URL) that `.claude/skills/ui-verify/SKILL.md` lists among the matrix's probes and
       `scripts/matrix-cells-for.sh` doesn't name: run with `--probe` it dies before its first cell and the run waits
       out its 90-minute ceiling. List it with the diagnostics, out of the skill's probe list.
4. [ ] (owner) Browse feels slow: the rest, now that the card pictures wait on neither the resolver nor each other
       (`scripts/test-card-pictures.sh`, matrix `browse:gifAfterStill`), a search's way back and a search made again
       show the list kept from lately (probe-steam `browse:recent`) and the placeholders ask nothing in a search's typing
       pause (`browse:moreWhileTyping`).
       - Measure the owner's window again with the CDP recorder: how long a `/still` or `/anim` now waits in the browser's
         queue for a media connection (it was ~97 % of each one's time) and whether any answer still lands at 5 s.
       - "Use the Steam app" mode's Workshop pages over the Steam app connection it already holds (ISteamUGC's query
         calls in `SteamClientUgc`'s child session, the fake steamclient taught them). Unmeasured: the agent window has no
         Steam client. The anonymous session answers a warm page in 0.3–1.5 s (`node scripts/bench-live-ui.mjs browse`,
         its `lists`), so it pays off only if the Steam app's answer is faster than that.
       - The main thread: 410 stalls ≥ 50 ms (48 s, worst 463 ms) in the owner's 170 min. The bench's Browse run has
         124–225 tasks over a 144 Hz frame, nearly all rendering frames (`ProxyMain::BeginMainFrame`: paint, layerize,
         the commit wait) as cards mount and their pictures land; its worst are major GCs (60–250 ms, Vite dev's React)
         and once a 2.5 s layout of 207 dirty objects in a next-page scroll (not seen again in 14 runs). Find what the
         frames over budget spend and cut it, repeated three times a side.
       Never more requests to steamcommunity.com than now (`SteamGate`). Guard: the bench's numbers before / after, a probe
       cell per behaviour added.

32. [ ] The player's timing tests (`a_fast_speed_the_decoder_cant_sustain_skips_frames_evenly`,
       `a_scene_workers_crash_never_drops_another_outputs_tone`, `align_end_hands_off_as_a_last_frame_ends`,
       `crash_never_touches_other_outputs`) wait for a load under a quarter of the cores (`scripts/when-quiet.sh`), but load
       is a proxy: they pass at load 24 of 24 cores when the load is busy threads alone, and failed at load 7-12 (also
       alone, under the test lock) when other suites' players, decoders and builds ran beside them. Find which contention
       breaks them (the GPU, disk IO, memory, the audio graph: `/proc/pressure/*`, `nvidia-smi`, by night for IO), then wait
       on that measure instead, or make the test judge against its own quiet window like the tone test's.

23. [ ] **Packaging** (first-release blocker): the AUR package `liascape-git` is ready (`scripts/PKGBUILD`,
       `bash scripts/test-aur-publish.sh`). Left:
       - [ ] The AUR upload (`bash scripts/aur-publish.sh --push`): upload with the owner present; then the README's Arch
         section leads with `paru -S liascape-git`.

27. [ ] (owner) **The first release**, 0.1.0. Ready: the release notes `docs/release/0.1.0.md` (their pictures load from the
       tag), `CHANGELOG.md`, the version 0.1.0 everywhere it is stamped. Left, in order:
       - The quick switcher landed (the notes and `CHANGELOG.md` name it; not in the release: take its lines out), and the two AppImage
         night rebuilds with `bash scripts/test-appimage.sh`: the tray's and the switcher's ("Before the first release").
       - What "Before the first release" says of compatibility and `LegacyTakeover.cs`, with the README's AppImage download:
         prepared as one commit, "Turn Compatibility Back On At The 0.1.0 Tag" (branch `release-0.1.0-at-tag`), to land last.
       - `bash scripts/changelog.sh 0.1.0`: it dates the section and adds the entries landed since (read the commits it
         names as having no trailer); commit it.
       - The owner's wording: the README says "ours don't freeze the current wallpaper on its last frame", which holds for
         the Full-live transition style only; the default, Reveal, holds the old one's last frame like Wallpaper Engine
         (`AppSettings.TransitionMethod`). Reword it, or make Full-live the default.
       - With the owner: the tag `v0.1.0` and its push, the GitHub release with the notes (their first line as its title)
         and `liascape-x86_64.AppImage`, the AUR upload (item 23; the notes' AUR lines need it).
       Then straight on to the rest of this queue for the next release.

42. [ ] (owner) The rest of the per-element look-toggle cells, once a check for the whole app covers them (the colour
       lint, probe-look's `glowOff:*` / `motionOff:hover` and the nightly motion-off judge took the theme, glow-off and
       motion-off stillness parts): the `bg-live` cells (probe-filters `wf:liveBg`, probe-sidebar `look:liveBg`, the
       bg-live lines of the mixed look cells) wait for a once-for-the-app bg-live check (no docked panel fills
       itself, its cards fill through `--tr` / `--tr-strong`, text over the wallpaper takes its halo); the motion-off cells that judge an appear,
       a leave or a swap's fade wait for a judge that can tell what should have faded (a pop moves nothing, so the
       nightly judge can't see it); the mixed look cells' Latte and no-glow lines can go with them.

44. [ ] Say the once-for-the-app look checks where a session reads them first: `.claude/agents/liascape-implementer.md`
       § Build and test (`npm run lint` checks a UI change's colours; it needs no theme, glow-off or motion-off stillness
       cell of its own) and `CLAUDE.md`'s UI matrix line (the nightly run passes `--nightly`). An agent doesn't edit
       either file on another agent's word; `.claude/rules/ui/design.md` and `.claude/rules/testing.md` already say it.

1. [ ] (owner) Scene wallpapers load faster — the rest (`src/player/tests/onmachine/scene_load.py`, private headless
       player). Plan for the first-ever load's compiles: `docs/superpowers/48-shader-compiles-plan.md`. Done: the worker loads the project beside its EGL setup (`--preload`); the fork's texture upload context
       and the Container's remembered lookups (in the pin since `ff7cf61`); the spare worker (`player.scene_spare`, skips
       spawn → `Hello` for every apply after a run's first: warm 65–135 ms, cold 70–215 ms faster). Left: a first-ever
       load's NVIDIA compiles. 2921510865 (3.6 GB of VRAM) wasn't measured beside a busy desktop. Not worth it (tried):
       caching the units' preprocessing. Since fork patch 0133 it costs 28 ms of 3042492564's build, 21 of 3163060610's,
       9.5 of 2388299037's (`--lwe-smoke` with `WPENGINE_HEALTH=` empty: the smoke's health report skips every shader
       cache read). A shader-cache kind keyed by the unit's text, combos and filled slots, storing each include it read
       and each texture format / flags it asked and checking them again on a hit, gave byte-identical units (2,436 in 8
       scenes, also under other user properties) and cut that to 8 / 6 / 3 ms, every warm unit a hit inside the real
       worker, but apply → first frame didn't move (`scene_load.py`, interleaved, warm medians of 16: 459 → 468, 394 →
       403, 452 → 455 ms; fastest build 289 / 288, 220 / 222, 269 / 267). Likely the render thread then just waits
       longer for the texture uploads at the first frame (inferred, not measured). Worth retrying only once those stop
       being the build's tail.

2. [ ] (owner) How fast is WE on native Windows: the switches of `docs/player/reports/scene-load-we.md` (done under
       Proton) timed on the owner's Windows install (needs the owner to boot it): from WE's open of B's `project.json`
       to B's first frame and complete picture, cold / after a boot / warm. Include 3426575339, whose video textures
       crash WE under Proton. Also record each scene's GPU memory while it plays (Task Manager → Details, the
       "Dedicated GPU memory" column for `wallpaper64.exe`, or `nvidia-smi`), with 2921510865 among them (3.6 GB in
       liascape-player, the heaviest seen), to compare with the player's `vram` probe per scene. And, if convenient,
       play preset 2843309472 with its Volume up: its slot video should stay silent (the player plays a slot's video
       silent, assuming WE never plays a video texture's sound).

3. [ ] (owner) Scenes checked against real Wallpaper Engine, every feature, every scene, and as fast and lean as
       WE. Nothing about scenes counts as done until it matches WE's own frames
       (`docs/player/spikes/we-proton.md`: `scripts/dev/we-ref-capture.sh`, `scene_we_compare.sh`).
       - The harness as a gate: rerun every library scene, set a fail line per scene (masks for WE's unseeded
         randomness), look at every failing side-by-side; rerun nightly and on every new download.
       - Every row of `docs/player/spikes/we-lwe-gap-audit.md` with a real Workshop scene that uses it (a library
         scene, else Workshop items downloaded one-off into a private test corpus outside the owner's library and
         Steam subscriptions, scanned for the feature, kept if they cover a row or another test, deleted if not,
         repeated until each row has one; never committed); no hand-built scenes. Find candidates with the Workshop's
         own feature tags (Browse's Features filter: Audio responsive, HDR, 3D, Customizable, Media Integration,
         Puppet Warp, Video Texture), else a keyword search (an effect's or object's name); keep trying new items
         until one uses the feature. A feature with no scene is
         unverified, not done; each row marked pass / fail against WE with its evidence.
       - The repo's own test scene (owner 2026-11-26: "we could make them toggles"): one big scene with a user-property
         toggle per feature (puppets + IK, particles, text and clock, effects and blend modes, 3D models and lights, audio
         response, scripts, video textures …), each feature in its own region; the harness captures each toggle alone,
         all on, and the whole-frame features on / off. Small separate scenes only for what can't be toggled or affects
         the whole frame (bloom / HDR, camera, colour grading, the clock). Made in WE's own editor with our own images,
         saved with WE's captured frames as their expected output; hermetic pixel tests against those frames. Made on
         Windows: the owner starts a session there and a Claude session drives the editor. Write the spec (each toggle,
         its region, how it is captured) before that session.
       - Check LWE's logic per row against the decompiled WE; fix what differs, starting with puppets.
       - Sound a script starts: 2922240701 (every sound object `startsilent`, its radio started by a user property
         and by track clicks) against WE — the delay from the property to the first sample, track after track,
         stop, and the wallpaper's volume and auto-mute on it. The scenes with some sounds started by a click:
         2325974975, 3289734539, 3371313623.
       - The audio piece: a private PipeWire with a null sink fed a fixed track, so music-reactive scenes compare too.
       - Performance against WE as well, in the same harness: per scene, apply → first frame, steady RAM and VRAM, CPU
         and GPU time per frame, ours beside WE's; a gap is a row to fix like a wrong picture (read how WE loads,
         caches and shares textures and shaders where it beats us). Folds in item 1's remaining load work.

9. [ ] (owner) Split the biggest files so agents can work in them: `src/player/src/runtime.rs`, `app/ui/src/index.css`
       and `app/shell/probe-matrix.js` into modules / partials by area, no behaviour change (the full player suite and the
       full UI matrix green before and after, the same cell list), and trim comments that only restate the code
       (`.claude/rules/writing-rules.md` § Code comments).

11. [ ] (owner's night of choice, real session) Rerun `src/player/tests/onmachine/scenes.sh crash` on a quiet
       machine. The 2026-11-27 run (43/52) overlapped agents' hermetic suites; it now takes the test lock, so none can.
       It must show: DP-1's tone with 0 drops in every event AND in every quiet window (the new "quiet windows (no
       event)" check — drops there are the machine's, not a worker's); DP-1's pacing within its quiet windows; DP-2
       holding its frame (the first grim now waits for a killed worker's reap: the failing pair was the dying worker's
       own last frame, markers 2013 → 2014, latching after the first grim). Hermetically nothing couples:
       `tests/api.rs` `a_scene_workers_crash_never_drops_another_outputs_tone` (private PipeWire, a video's tone on one
       output, a soundless and a sounding synthetic scene killed and hung on the other) saw 0 drops and no lost bus
       cycle in 36 events over six runs, idle and under 24 / 48 busy threads, pacing never missed, loop busy ≤ 6.2 ms;
       in the real run two of the three failing events were a soundless scene (no worker stream on the bus) with the
       loop ≤ 2.6 ms busy. A drop or slip that still shows on a quiet machine with clean quiet windows is a real coupling outside
       these (the GPU: a worker's EGL context going and coming on the real outputs): chase it then.

## Ready-to-do backlog (owner, 2026-11-16: next after Queued; each gets a short brainstorm before it starts)
- [ ] **Multi-monitor management** (per-monitor wallpapers, user-facing; none of it built): UI assignment, per-output
      rotation, which monitor actions target, `/current` + preview per output, `--restore`, hotplug defaults, and which
      screens are heard (v1 "First screen" / "All screens", later a sound priority list). Design (top-bar screen
      carousel, follow All, per-screen popover): `docs/superpowers/specs/2026-11-17-multi-monitor-design.md`; plan:
      `docs/superpowers/plans/2026-11-17-multi-monitor-v1.md`. Once outputs differ, a looping A shared on `align:end`
      must re-anchor its cached boundary (`target_end`) after a speed change at the next wrap. The quick switcher's
      Enter then plays on the screen it opened on, by the spec's "Keybinds act on" rule (today: every screen,
      `SwitcherOps.Pick`).
- [ ] **Web wallpapers**: WE `web` items via CEF / LWE's `webhelper`, an optional build module, gated on the NVIDIA
      LINEAR-dmabuf external-only risk (`docs/player/architecture.md` § Not built). Once it plays, take Web out of
      `WorkshopTags.Unplayable` and the Browse type filter. The same web player serves Lively's web wallpapers (next).
- [ ] **More wallpaper sources** (owner: support all of them): first one source interface (search, page, details,
      download, filters/sort) that Browse, the sidebar and the download queue use, with the MoeWalls / MotionBGs /
      DesktopHut scrapers (`src/backend/Scrapers/`) moved onto it and sources switched on/off in Settings; then Wallhaven
      (stills, keyless for SFW, 45 calls/min) and Pexels Videos (the user's own free key, never one in the repo; its
      "Photos provided by Pexels" link required). Skipped as redundant: Pixabay, Unsplash, Wallpaper Waifu,
      MyLiveWallpapers (a ring of look-alike clone domains), Alpha Coders, Coverr. Once the interface lands, compare the
      three scraped sites' top 100 for duplicates and drop one that adds little.
      UI (owner's idea): ONE Browse view, no source pills — a Sources section heads the filter column (a checkbox per
      enabled source with its result count, click a name to show only it, a key mark linking to Settings); results merge
      into one grid, each card badged with its source, each source streaming in on its own (a slow or failing one shows a
      warning by its checkbox, never blocks the grid). Source-only filters sit in a section titled with the source.
      Sort: Newest merges by date; Popular interleaves. Defaults: only sources that need no setup; a keyed source starts
      unchecked and asks for its key in place when checked, never on first launch.

## On a real desktop session (not hermetic)
- [ ] The quick switcher (`liascape switcher`) on the owner's Hyprland: it opens on the focused monitor, over a
      full-screen window, with the desktop blurred, in well under 300 ms; so far measured only in a private headless
      Sway (`scripts/test-switcher.sh` § drive). Judge its look and motion by eye against the app's.
- [ ] The night runs `programs.sh crash` and the 8 h soak (`scenes.sh soak --minutes 480`); `scenes.sh crash` is its
      own Queued item. A regression they find is a bug to fix; frozen-onset micro-gaps (2–10 ms) don't count unless the
      owner hears them.
- [ ] Seam probe at start-up: the on-machine `scenes.sh` reports 0 start-up seam frames now that a restored layer waits
      for its source's `Ready` (hermetic guard: `src/player/tests/api.rs` `restore_waits_for_ready_no_seam`).
- [ ] The window's opening on the owner's own window (the Vite dev build, a busy start: the backend still scanning):
      the window opens on the logo, and the split / cascade plays rather than the lift; measured only in the agent
      window so far (`scripts/agent-window.sh`), where every start took the cards path before and after.

## Before the first release
- [ ] The AppImage with the quick switcher: `scripts/appimage/{provision,bundle,smoke}.sh` carry `liascape-switcher`
      (libxkbcommon's headers to build it, its `libxkbcommon.so.0` bundled beside it, a `--help` smoke) but no image
      was built since: run `bash scripts/test-appimage.sh` and fix what it finds.
- [ ] Turn compatibility back on: CLAUDE.md § Hard rules, `.claude/rules/backend/state-files.md` and
      `.claude/rules/build-and-packaging.md` say formats, settings and CLI flags may change freely only while no one
      else runs Liascape. At release: never break a CLI flag or a state-file format again (an old file must load).
- [ ] Delete `src/backend/Helpers/LegacyTakeover.cs` (it stops a session the old mpvpaper / LWE engine left running and
      replays it on the player) and its rule line in `.claude/rules/backend/player-adapter.md` once every install that
      ran the old engine has started a build with liascape-player as the only engine.
- [ ] The AppImage with the tray helper: rebuild it (`bash scripts/test-lock.sh bash scripts/build-appimage.sh`, heavy IO:
      a night run) and run `scripts/test-appimage.sh` on all three trees. Its smoke check `liascape-tray loads` fails on
      the image built before the tray landed (no `usr/lib/liascape/liascape-tray`); install.sh stages it, so the new
      image should carry it.

## Upstream PRs (once the project is done)
- [ ] Draft PRs offering the LWE fork's patches upstream (Almamu/linux-wallpaperengine), several small focused ones,
      AI assistance disclosed. Drafts only: opening them publishes under the owner's name, so the owner approves each.

## UI
- [ ] The top bar's row bobs a pixel between tabs: it is as tall as each page's tallest control (Settings' level switch,
      Browse's source pills), so the tabs and the logo beside them sit up to 1.3 px lower on Settings than on the Library.
      Give the row one height on every tab so a tab switch moves nothing, and pin it in probe-logo `logo:topbar:*`.
- [ ] The item sidebar's "Scene properties" header breaks apart once "Reset all" shows (any property changed) at the
      sidebar's usual widths (about 364 px, a 1400 px window): the title wraps to two lines and the count "· 2" splits
      into "·" over "2", "Reset all" wraps too (`ScenePropsEditor.tsx` `.sp-head`). Keep the title and its count on one
      line (the button gives way, e.g. to its icon). Seen in probe-sidebar's `side-file-*.png` shots.
- [ ] The quick switcher on KDE Plasma dims the desktop behind but can't blur it: KWin has no wlr-screencopy. Copy it
      through KWin's own screenshot interface (`org.kde.KWin.ScreenShot2`, which asks for the app's desktop entry to
      name it) or the screenshot portal, then blur it as on wlroots (`src/player/src/bin/liascape-switcher/wl.rs`).
- [ ] The quick switcher's search takes keys through xkbcommon (dead keys and compose work) but no input method, so a
      Japanese or Chinese title can't be typed: add `zwp_text_input_v3` (the compositor's IME) to it.
- [ ] The quick switcher draws titles glyph by glyph without shaping: an Arabic or Hebrew title comes out unjoined and
      left to right, and scripts that need shaping (Devanagari, Thai) look wrong. Shape each run (`rustybuzz`) in its
      bidi order (`unicode-bidi`) before rasterizing, and measure the width and the "…" cut from the shaped glyphs
      (`src/player/src/bin/liascape-switcher/text.rs` `label`).
- [ ] The quick switcher follows "Smooth window animations" but not the desktop's own reduce-motion, which the app's
      window does (`prefers-reduced-motion`): read it (the settings portal, GNOME's `enable-animations`, KDE's
      `AnimationDurationFactor`) and fade instead of moving there too.
- [ ] The sidebar's scene properties: every answer replaces the whole list (`ScenePropsEditor.tsx` `landed`), so one that
      lands after a newer one's shows the older values until the next change (two rows changed quickly, a slow copy).
      Drop an answer older than the newest shown.
- [ ] A preset's own picture replaced in place (a Workshop update, the same path) keeps its old preview in the sidebar's
      picture slot: the tile's URL is the path alone (`ScenePropsEditor.tsx` `SceneFileView`). Add the file's time to it.
- [ ] Settings → Getting Workshop wallpapers: the "Use the Steam app" hint says Steam shows you playing Wallpaper Engine
      "until a minute after you leave the Workshop", but the Steam app connection is now held while Liascape's window
      is open and let go about 15 s after it closes (`SteamClientHold`, `docs/decisions.md` § "Hold the Steam app
      connection while the Liascape window is open"). Say that instead (the README's Quirks already do).
- [ ] The Library's scroll misses most of its frames with nothing else running: wheeling the grid (`node
      scripts/bench-live-ui.mjs libscroll`, agent window at 144 Hz, ~50 preview clips playing) shows a new page state
      every ~17 ms on the shipped build (~21 ms on Vite dev) against a 6.9 ms frame, ~80 ms on `--profile typical`
      against 16.7 ms. Find where each frame goes (the trace's `commit` time is the largest share) and get it to one
      frame; judge it by `frameMs`.
- [ ] A matrix cell that hangs: twice a shard's probe sat in one cell (`scene × sceneProp:restart` for 30 min; 90 min
      after `single × pause:appBg`, next in order `single × load:duringRestart`, ignoring SIGTERM), neither reproduced
      alone. The runner now names a hung cell as an ERROR with its last phase and log lines: read that the next time it
      fires. The probe's own waits still have no timeout: `http()` on the backend, `js()` on the page, `ctlClient`'s
      `connect()` (its timeout starts only after the connection).
- [ ] A change to a file only another probe covers lands with no run of it: `scripts/land-agent.sh` runs a probe only
      when the probe's own file changed, so `Welcome.tsx`, `Intro.tsx`, the filter column, `ImportDialog.tsx` and the
      other files `scripts/matrix-cells-for.sh` maps to "nothing in the matrix (--probe …)" get no UI check at all. Make
      those arms name their probe (and its cells) as data that `--probes` prints, so the landing runs them. Guard: a
      case in `scripts/test-land-agent.sh`.
- [ ] A cell the change leaves alone that fails in the whole run and passes alone lands as a load flake, though the
      change may have made an earlier cell of its shard (one the change also left alone) leave state that fails it:
      `scripts/land-agent.sh` reruns it after the cells the change edits only, so such an order-dependent failure waits
      for the nightly run. Rerun it after the cells its shard ran before it (the shard's log has them), or at least
      after the ones the change's other files map to (`scripts/matrix-cells-for.sh`). Guard: a case in
      `scripts/test-land-agent.sh`.
- [ ] The other probes (`--probe probe-sidebar.js`, `probe-steam.js`, …) and the matrix's fuzz steps have no per-cell
      limit: only the run's ceiling (5400 s for another probe) ends a hung cell there. Give their loops the heartbeat
      probe-matrix.js writes (`LIASCAPE_MATRIX_CELL_FILE`, `LIASCAPE_MATRIX_RESUME_AFTER`) so `test-ui-matrix.sh` names
      and skips the cell. Guard: a hang test cell per probe in `scripts/test-matrix-watchdog.sh`.
- [ ] Probe cells out of step with today's app: `probe-steam ws:comment*` assume a window short enough for the comments
      to start below the fold (pass at 480 px, fail on a taller one: size the window in the cell); `probe-steam
      steam:sub:keepMenu` fails about one full run in two.
- [ ] probe-steam cells that failed once each in a whole probe (two runs on one tree, the machine loaded;
      `steam:modal:error` passes alone): `steam:modal:error` and `steam:modal:confirm` ("ERROR Cannot read properties
      of null (reading 'click')": what the cell clicks is gone or not there yet; `openPw()` clicks
      `[data-steam-signin="password"]` without waiting for it), and `look:dlCentre` ("1920x1080: no arrow pixels at
      rest — proved nothing": the card's download button not shown yet at that size). Make each wait for what it
      clicks or measures.
- [ ] probe-icons `icon:centre:libSide` failed in both whole probes of one tree, each time on the Library sidebar's
      "Open in your default app" chip at 840×700 at rest, its glyph drawn in the close-up: once "a chip shows only
      when hovered and it isn't its ::before" (no chip pixels between its captures with and without the chip), once
      "no glyph pixels — proved nothing" (none between those with and without the glyph). Likely a capture taken
      before the page repainted after `pixel-centre.js` changed its style (it waits 120 ms): check, then wait for a
      frame drawn after the change. `icon:centre:library` failed once the same way ("no glyph pixels" on the playlist
      bar's Playlist settings at 840×700, in one of the two).
- [ ] A preset's "Download it again" (the sidebar's needs-base notice, `BaseNotice` in `components/ItemSide.tsx`) reads
      its one-off route once when it opens and never again: a download-mode change or a sign-out under the open sidebar
      keeps the old route, so a one-off read under "Use the Steam app" shows disabled "Sign in to Steam to download without
      subscribing" after a switch to "Subscribe with Steam login" signed out, where a fresh read gives a plain download
      (the item's Steam page). Ask again when the mode or the sign-in changes, as the sidebar's Download menu does
      (`routeKey`). Guard: probe-sidebar `lib:preset:needsBase` (a GET /workshop/one-off after the change; its pp1 check
      keeps the signed-in route answered after the sign-out, so answer it as the backend would: no route).
- [ ] An item trashed outside this page (`POST /library/trash` from another window or client) never reaches an open
      page: `AppOps.Trash` (`src/backend/Web/AppOps.cs`) broadcasts nothing, so the Library keeps the card and the live
      background (`components/WallpaperBg.tsx`) a removed video until the next library read. Broadcast `library-synced`
      on a trash and an undo. Guard: probe-settings `bg:removed` with the trash posted by the probe.
- [ ] probe-filters `search:keep` fails inside the whole probe and passes alone: "840 px, room: after a blur holding
      "k1" it is folded reading "k1" (want open)". An earlier cell leaves something that takes the status slot's room (a
      wallpaper playing, the bar's width); make the cell set up its own state.
- [ ] Text that changes in place pops, against design.md's "content changes slide or cross-fade … numbers and bars
      ease" (only `components/SideTitle.tsx` does it). Add two shared primitives in `components/`: a `SwapText` (keyed on
      the value: the old line leaves and the new arrives with a short slide or cross-fade, width morphing on the soft
      spring; `no-motion` = a cross-fade) and an `EaseNumber` (counts roll or ease; `no-motion` = instant). Then convert
      status lines and counts, the playlist bar's now-playing, sidebar facts on an item switch, setting values, button
      labels that change state; never text being typed or selected. Guard: a probe cell per primitive (per-frame
      in-between states) plus one per converted area.
- [ ] Make Knip (`npx knip@5` in `app/ui`) a check: 23 unused exports when last counted (e.g. `SIDE_SLIDE_MS`,
      `useFilterDocked`, `presetsUsing`, `locateFx`). Per export: drop `export` when only its own file uses it, delete it
      when nothing does (a probe reading it through the page counts as a use). Then add Knip as a devDependency with a
      `knip.json` and a `scripts/check-*` hook so new dead exports fail.
- [ ] A failure recorder for the UI matrix: when a cell fails, `app/shell/cdp.js` saves the last ~20 actions (clicks,
      typing, waits, with timings), the console and failed network requests since the cell began, a screenshot and the
      DOM, next to the cell's log. Cheaper than porting the probes to Playwright for the part of its trace viewer that
      matters; new probes may still use Playwright over CDP if it proves itself.
- [ ] UI matrix fuzz: `playlistBarDrag:lastToSecond` fails "a switch was requested" (a playlist-bar drag of the last
      item to second asks the player to switch). Replay: `scripts/test-ui-matrix.sh --fuzz-replay 'pending:seq:itemSpdDrag+next:shown,itemVolReset:other,seq:plTrEffect+next,itemVolDrag:other,seq3:playlistBarRemove+trashUndo+next,playlistBarVol:off,seq5:playlistBarDrag+next+pause+resume+next,playlistBarDrag:lastToSecond'`.
      Find whether the drag really switches (a product bug) or the cell misreads a switch an earlier step queued.
- [ ] The UI × player-state matrix doesn't cover yet: auto-mute's "Only mute for media players" (needs a private
      dbus-daemon + a fake MPRIS player), Settings → Clear settings and Debug mode, a shuffle with advance-on-end (12
      plays of ≥ 10 s clips is too slow for a cell), deleting a saved playlist (no UI for it), per-monitor content.
- [ ] The macro feature = the rules system: triggers → actions with exceptions, run inside the player (research in
      `docs/superpowers/specs/2026-10-29-rules-recon.md`). "A game is running" is one of its first triggers, not a
      separate setting: detection notes and the cases to compose with in
      `docs/superpowers/plans/2026-10-29-game-running-signal-DRAFT.md`; what it does (pause, mute, stop) is the user's
      rule, so no default to pick up front. Owner 2026-11-10: it should be general-purpose enough to build intricate
      setups the built-in triggers/actions can't express (scripting for advanced users is the escape hatch).

## liascape-player
- [ ] A picture picked into a scene's picture slot while the scene plays shows in the format the slot's own texture
      had when the scene opened: a slot whose own texture is single-channel (a mask) reads the picked RGBA picture as
      one channel until the scene opens again. The LWE core compiles a slot's `TEXnFORMAT` shader combo at the build
      (`CPass::rebindUserTextures` swaps the texture, not the program); rebuild the pass's program on a format change.
- [ ] A PipeWire restart can wedge an mpv core for good (about 1 kill in 6 under load): the audio bus reconnects but
      that player's mpv stays stuck (found hardening `i7_bus_reconnects_after_pipewire_restart`). Find why the core
      wedges; then the test can detect it (a `sources {mpv: false}` probe skipping the synchronous mpv reads, an
      `audio_device` probe field) and rerun.
- [ ] Rename the rotation's code identifiers to the UI's labels (`IntervalSeconds` in `Models/CustomPlaylist.cs` and
      the settings → switch-every / minimum play time, …).
- [ ] Explicit sync back on NVIDIA once egl-wayland2 > 1.0.2 ships: 1.0.2 leaks one queued `wl_buffer.release` per
      present with explicit sync (upstream fix 6235dd8, unreleased), so `serve` defaults `__NV_DISABLE_EXPLICIT_SYNC=1`
      and drains libwayland's default queue every iteration. With a fixed driver drop the env default, keep the drain
      (`docs/player/modules/wayland.md` § NVIDIA: explicit sync and the default queue).
- [ ] Slow IO against the player's own deadlines. Recipe, under `scripts/test-lock.sh` on a quiet night: 2 writers
      `while :; do dd if=/dev/zero of=<scratch>/io-N.bin bs=1M count=256 conv=fsync,notrunc status=none; done`, plus
      `posix_fadvise(DONTNEED)` every 3 s on the debug `liascape-scene-worker` (own `CARGO_TARGET_DIR`) and every
      library `ldd` lists for it (IO pressure `some` avg10 40–60 %). With the come-up waits start-aware
      (`tests/common/come_up.rs`), the last run still failed transition 1–3 of 32, supervise 2–5 of 21, program 4 of 73,
      each slow IO against a product deadline: `align_end_video_a_to_scene_b` (B's cold start must land in A's last 3 s),
      `scene_b_broken_mid_effect_snaps_back`, `cancel_waiting_restores_a`, `crash_restores` (the 1.5 s
      `RESTART_BUDGET`), `clean_quit_not_restarted` (the final snapshot's fsync),
      `fourth_restart_in_a_minute_starts_without_program`,
      `spare_worker_dies_with_the_player_and_returns_after_the_restore`, `program_survives_a_crash` (once also an
      unexplained post-crash "program idle, item 0 from 0"), program.rs's stepped "no frame within 2 s",
      `vram_stopped_scene_advances_without_broken_flag`. Decide per deadline: widen it under IO pressure or accept it.
      A product bug seen there: the snapshot lagged a switch by 2.4 s (fsync on a busy disk), so a supervised restart
      brought back the previous wallpaper (the backend's reapply restores settings, never the wallpaper). Seen once
      each under a busy desktop, never unloaded: `stepped_align_end_reveal`, `bus_down_falls_back_to_default_device`.
- [ ] Not ported (C6 decode): WE's `g_PointerPositionLast` starts at 0 0, so a freshly loaded scene's first frame sees a
      move from the top-left corner to the cursor; ours places the first position as a jump (fork patch 0106). Single
      frame, likely invisible: check against a WE reference before porting.
- [ ] Measure A/V sync where it is seen and heard, not on the bus meter: a source's texture changes about a frame
      before mpv's target time (vo_libmpv draws as soon as a frame is queued; only its flip waits), and the bus
      compensates 3 quanta (`audio::bus` `REPORTED_QUANTA` on top of PipeWire's 2) while `Bus::latency` names 2.
      Find the real sound-minus-picture at the screen and the speaker, then fix whichever is off. Read on the texture
      (`tests/api.rs::a_looping_videos_sound_has_no_gap_and_stays_in_sync`, 30 fps): −11 ms at quantum 1024, −30 ms
      at 64, so it moves with the quantum too.
- [ ] A sound stream's first moments after a start or a seek aren't all heard. A start loses a few ms of its head: at
      quantum 64, 136 starts of an AAC clip (half played plain) lost 0 quanta in 6, 1 in 69, 2 in 43, 3 to 6 in 16, 12
      and 19 (25 ms) in one each; at 1024, 59 of 60 lost none and one lost a quantum (more on a busy machine). Same in a
      fresh player and in one whose bus already runs, and no node loses a cycle. In 4 of the 136 the sound then went
      silent for 0.1 s or more within its first 0.7 s (2 played plain, 1 while the recorder lost cycles). A seek starts
      one quantum before its target now and then (1 s → 978.7 ms at 1024, 998.7 ms at 64; plain too). Loop wraps keep
      their heads. Where to look first (not measured yet): whether mpv's stream runs cycles before the bus sink's end
      of the new link is there (the bus's main loop, not its real-time data loop, sets the link up); then start the
      stream heard from its first sample.
- [ ] The other recording tests in `src/player/tests/api.rs` (the `*_never_skips_bus_cycles` ones, the scene sound
      ones) record through `record_sink`, whose `pw-record` handles every cycle on a SCHED_OTHER main thread: at
      quantum 64 on a busy machine it records 10–60 cycles less per run (measured), which they count as the player's
      lost cycles. Move them to `record_sink_rt` and their verdicts to each node's own count (`lost_cycles`), minding
      rtkit's burst budget (`common::pw::RT_WAIT`).
- [ ] `src/player/tests/transition.rs::handoff_no_seam` failed once in a whole-suite run ("B's frame went 18 → 23 over
      3.7 ms", allowed 2) and passed its retry and 20 of 20 alone: find out whether B really jumps under load.
- [ ] `src/player/tests/api.rs::crash_never_touches_other_outputs` failed in two whole-suite runs on a busy machine,
      each time another way (a frame held 136 ms, then 21.6 frames/s against 30 around a kill; the loop 8.4 ms busy
      against 5), and passed 10 of 10 alone before and after loops became pass lists: find out whether a killed scene
      worker really touches the other output under load.
- [ ] A live `path` change on a video waits for its new file's measurement (`sources::passes`, about 30 ms) with the
      old file still playing and its picture held, and on a stalled mount for as long as the mount stalls (the
      measurement's `stat` has no bound); a file replaced between its measurement and mpv's open plays that load with
      the old file's pass lengths. Stop the old file at once, bound the wait (playing plain past it) and bind the list
      to the file measured (an open descriptor).
- [ ] `src/player/tests/api.rs::a_looping_videos_sound_has_no_gap_and_stays_in_sync` needs a quiet machine: in one
      whole-suite run under CPU pressure every run of one of its variants lost graph cycles in the player's own node
      (1 and 7, each a quantum of exact silence it can't tell from a gap) or had its captures miss the first white edge
      or the first after the seek, so it failed both tries; alone it passed 3 of 3 with no run repeated. Let a run that
      lost cycles still be judged: `pw-profiler` reports every cycle, so exempt only the holes at the cycles it names.
- [ ] `src/player/tests/api.rs::a_fast_speed_the_decoder_cant_sustain_skips_frames_evenly` failed both tries in a
      whole-suite run under CPU pressure (13.5 frames/s dropped at 2× while skipping; then 21.6 presents/s, one held
      590 ms) and passed 3 of 3 alone on the branch and on its base: find out whether the skipping holds under load.
- [ ] Desktop pointer on Sway and other compositors: only Hyprland gives a global cursor (`signal/cursor.rs`; Sway's
      IPC has none), so elsewhere a scene sees only the pointer over its own surface.
- [ ] The scene transport's budget test fails on a busy desktop: `tests/scene.rs::transport_meets_the_spike_budget`
      measured its trivial scene at 77–116 fps against the 143 fps floor in four runs under the test lock (load average
      8–10 from the desktop's own player, compositor and Electron; `stale_reuses` 380 of 1308 latches), with no
      frame bad and worker CPU under 5 %. Find whether the frames are lost in the worker, the transport or the
      headless compositor's clock, then fix that or judge the floor only when the CPU isn't contended.
- [ ] (owner) Test homes and scratch in RAM: the suites' private HOME / XDG dirs and the UI matrix's scratch go under
      `/dev/shm` (a switch moves them back to disk), so runs write less to the SSD and don't wait for it to cool. Build
      trees and downloads stay on disk; each run caps what it may put in RAM, falls back to disk when there is too
      little free, and removes its own on every exit, a killed run included.

## Backend structure
- [ ] Trash drops an item from the library's index even when its saved entry (`.trash/<batch>/<source>/<key>.meta.json`)
      couldn't be written (a full disk, a read-only folder): its Undo then can't bring the item back, and a picture
      picked for one of its scene's slots is swept with it (`LibraryService.Trash` ignores the write's error). Keep the
      index entry until the saved entry is written, and tell the user the trash failed for that item.
- [ ] One source of truth for the player's command API: the C# adapter's request/result/event types
      (`src/backend/Player/`) are hand-written copies of `src/player/src/api/` shapes; a renamed field only shows up
      when the adapter integration test happens to exercise it. Derive a JSON Schema from the Rust types (`schemars`),
      commit it, and add a test that checks it is current and that every C# DTO field exists in it with a matching
      type (or generate the C# types from it). Same idea later for the UI's `api/client.ts` vs the backend's web API.
- [ ] The shared HttpClient (`src/backend/HttpClientProvider.cs`: the scrapers' pages, the sites' downloads,
      steamcommunity.com) follows a site's redirects to any address, this machine and the LAN included. Give its
      connect the image proxy's public-address check (`ApiSecurity.PublicOnlyHttp`), with a test switch for the
      loopback fakes every hermetic suite points it at.
- [ ] Code comments cite closed TODO items by name (`TODO F5`, `TODO F6`, `TODO F7`, `TODO "Reaper trim at shutdown"`,
      `TODO "No explicit cap on concurrent lia-open worker threads"`, `docs/TODO.md "Offline scene loudness →
      integration"`, … in `src/player/src/` and `src/backend/Player/`): rewrite each to say why the code is so, or link
      the `docs/player/modules/` page or guard test that holds it (`.claude/rules/writing-rules.md` § Code comments).

## Older backlog
- [ ] The tray's menu with the app closed follows the wallpaper only when the bar says it is about to open the menu
      (dbusmenu `AboutToShow`) and after a click in it: in a bar that doesn't say so (noctalia 5 doesn't reliably) it names
      the wallpaper of the last read while a rotation goes on. Fix: the tray listens to the player's own events too
      (its socket's `events`), without waking for anything else.
- [ ] `scripts/test-backend-stop.sh` § libop flakes on its "proved nothing" guard ("libop: an encode runs … got no"):
      the High clip of a 60 s 1080p fixture encodes in ~2 s, and the four `/clip?info=1` calls before the `pgrep` check
      can outlast it. Make the fixtures' encode outlast the requests (longer or larger fixtures, or check after the
      first request), not a longer wait.
- [ ] `scripts/lwe.sh --nix` loses the caller's `LIASCAPE_LWE_CORE_DIR`: the devShell sets it to the store core, so
      `build` tries to install into the read-only store. Workaround: `nix develop -c env LIASCAPE_LWE_CORE_DIR=<dir>
      bash scripts/lwe.sh build …`. Fix: carry the caller's value (or the `build/lwe-core` default) across the re-exec.
- [ ] Scene A's sound warbles during a transition (owner, not always): when the outgoing A is a scene, the transition
      sometimes plays "loud quiet loud quiet", "like audio in reverse or some ghost". Not reproduced in 39 recorded
      transitions on a private PipeWire (quantum 64, every method and mode, A at 0.8–1.25×, the compositor SIGSTOPped
      mid-fade, the owner's own pairs): A's stream is the scene's own sound × the equal-power fade, to the dB. Not
      covered: a real output chain with filters, a real compositor stall of seconds. When it happens, note the time and
      whether A's sound or B's warbles (most of those A's had no sound at all, so it may be B's video fading in). Tools:
      `src/player/tests/onmachine/transition_audio/` (`rig.sh up`, `record.py`, `srccmp.py`, `afade.py`, `sine.py`).
- [ ] Optional: a backend instance id in a WS hello (the page could tell a restart from a dropped socket). Not needed
      while every reopen re-reads; only worth it if `resync` ever gets expensive.

## Follow-up projects (each gets its own brainstorm)
- [ ] **Experimental: render a scene with real Wallpaper Engine** (owner, 2026-11-06: "maybe as a future experimental
      feature"; after the port, not instead of it): an opt-in per-scene backend that runs WE itself under Proton and
      imports its frames as a graph source (dmabuf, like the scene worker), for scenes the port still gets wrong. Borrow
      wallpiper's Vulkan dmabuf capture layer and `GetCursorPos` / Progman shim, not its daemon
      (`docs/player/spikes/wallpiper-ref.md`); the reference-capture setup (`scripts/dev/we-ref-capture.sh`,
      `docs/player/spikes/we-proton.md`) is its first half; Steam is not needed. Open: cost per instance, bridging
      pause / transitions / audio bus / pointer / properties / per-monitor, a clean WE install.
- [ ] **Deferred (owner, 2026-10-29: "overengineering at this time"): the app's background vs the desktop for scenes**
      — `WallpaperBg` can only play a video, so with a scene on the desktop the app shows the last video / a random one.
      Options: a transparent Electron window over the real desktop, or the player streaming its output frames to the
      UI. A gif preview was rejected (360p).
- [ ] **Lively Wallpaper wallpapers** (owner): import Lively's shared packages (a `.zip` or folder with `LivelyInfo.json`
      at its root) through Import and the folder import (`Helpers/FolderScanner.cs`); no Browse source (Lively has no
      central catalogue). Video / gif / stream types play with what exists; the web type needs the web player above,
      mapping `LivelyProperties.json` onto the properties editor and calling the page's `livelyPropertyListener` (later
      `livelyAudioListener`). Application type (Unity / Godot / .exe) not planned, as for WE. Lively is GPL-3.0: only its
      LivelyInfo / LivelyProperties C# models + parsing fit (notices kept, a row in UPSTREAM.md / CREDITS.md). Format
      docs: the project's GitHub wiki (lively-community/lively).
- [ ] The compositor's CPU per scene worker mid-transition: `scenes.sh workers` on the real outputs of a quiet machine
      against the 0.6 % per-worker bound (it passed 2/2 only on a loaded machine, where CPU % is noise). If it fails, the
      next lever is one release fence reused for every slot not sampled since it was made.
- [ ] The item sidebar's open / close glide costs main-thread frames: `node scripts/bench-live-ui.mjs sidebar` went from
      overBudget ~85 / over2Frames ~48 before the full slide to ~93–155 / ~49–86 with it (±30 spread). The long tasks are
      main frames while ~40 cards glide on `translate` / `scale` (`components/sideMotion.ts` playGrid): paint + layerize
      ≈ 7 ms each and IntersectionObserver work for the moving cards. Find what schedules a main frame per animation
      frame and cut it; measure before / after on the same bench, several runs each.
- [ ] Intel GPUs have no VRAM total (`src/player/src/vram.rs` `DrmProbe` needs AMD's `mem_info_vram_total`), so the
      per-scene VRAM limit and the low-VRAM rule never act there.
- [ ] "Pause behind windows" has only the pause action; Wallpaper Engine's "Mute" and "Stop" variants aren't built.
- [ ] Auto-mute cases never tested: a new stream under full CPU saturation (the harness only, lagged by `lia-sysmon`),
      MPRIS through the backend with a Playing player, a Flatpak player. A player without the capability has no
      auto-mute with the app closed (accepted).
- [ ] Tick a scene from the frame callbacks / the exact refresh instead of a rounded-Hz grid, so a scene at
      `scene_fps` = the refresh never beats against the vblank (the presents follow the callbacks, the content clock
      doesn't).
- [ ] An async dmabuf import (Phase 3 finding F5, `runtime::driver_call`): `eglCreateImage` on a helper thread with the
      ring's frames deferred until it lands, so NVIDIA's global driver lock (0.2–4 ms per slot) stops stalling the loop
      on a scene's create / resize; `glEGLImageTargetTexture2DOES` stays on the loop.
- [ ] The command queue's stall breaker tripped 6× in ~25 min of `src/player/tests/onmachine/speedstorm.py` while every
      verb answered in < 3 ms; not reproduced in a 25 min re-run. The next trip: read its `no reply to … (waited …; gen2
      GCs …, thread-pool queue …)` log line first.
- [ ] Missed frames scale with content fps (render worker): 2× ±0.05 every 90 ms → 0.65/s on a 240 Hz output, random
      0.25–4× (up to 240 fps content) 1–1.4/s against 0.16/s at 1×; what's left is the loop's own compose / present.
- [ ] **Scene compatibility leftovers**, beside the Queued item "Scenes checked against real Wallpaper Engine" (which
      works down every row of `docs/player/spikes/we-lwe-gap-audit.md`). Each is a fork patch; rerun the corpus, compare
      and health runners after each (UPSTREAM.md).
      - Upstream PRs to import as labelled patches: #631 (binary parser hardening), #694 (PulseAudio capture-stream leak).
      - Single scenes: 3042492564's clock shows a faint dark rim where its `shine` rays raise the alpha (WE's
        `BlendGlow` keeps it light); 3243449890's compose layer 16613, named in `dependencies`, needs WE's flag 0x1010
        (no WE reference yet); a flag-0x100 image layer gets no last draw; `auto_sway` (3235948233, 3414858021):
        hoisting `M_PI` builds it but the left cloth vanishes; 2325974975's buttons now that hit tests reach text
        layers; random particles / shafts / text (3490034653, 3478602089, 2561227934, 3363252053, 2511663284,
        2951169110); the degraded scenes in `docs/player/reports/scene-health.md`.
      - The 0.5 s reference frames of parallax scenes (3233141951, 3219908811, 3363252053, 3354740764, 2951169110,
        3289734539): WE's pointer arrives late in the capture; nudge earlier, or take that frame from wallpiper.
      - Owner's call: WE's cursor ripple (3184155462) scales with the frame time, weak at WE's 240 fps on Windows and
        strong at Liascape's 15 fps default; offer WE's fps presets or a per-scene "match WE fps"?
      - WE captures (Windows) to confirm decoded / inferred parts: clocks 1884904087, 2134765860; blend modes
        2883756643, 3414858021 / 3432999904; particles 3174556087, 2288455459 and an oscillating scene; puppets
        3463520581 or 3233141951; the three 3D scenes; the camera zoom direction (3516174947 letterboxed at "Lens size"
        0.75).
      - Not ported (0 library users unless named): 3D — directional shadow cascades, light clusters, PCSS, `lightconfig`,
        the `shadows` / `volumetrics` quality settings, volumetrics with SHADOW / COOKIE / fog and directional ones,
        REFLECTION, PBR-mask combos, fog on image / particle shaders, the 3D camera's zoom / parallax, customsortorder,
        text `depthtest`, hit tests of world-placed layers, an output-sized 3D target, a 3D CursorEvent's
        `worldPosition` and WE's type-5 hit branch; HDR displays' `combine_dhdr_upsample` and `combine_video_hdr`;
        puppets and models — bone physics (+ applyBonePhysicsImpulse, gravity / wind), root motion, IK limits (`ikce`,
        `ikrmin/max`), MORPHING_MODIFIERS, IModelLayer's animation-layer API, `perspective` model layers, MDLA v6's
        per-bone track, the scripted layer API (`getAnimationLayer`, `playSingleAnimation`), puppet hit boxes /
        CursorEvent.hitBox, static meshes keeping normals / tangents; particles — the `layerimage` emitter,
        collisionmodel, P24–P27, `controlpointangle0-7`, vortex_v2, the inferred F6 parts (boids, remap shapes, the
        initializers' runtime); a camera object's own `path` / `queuemode`; ITextLayer writes,
        IEffectLayer.transformAttachmentToTexture, .tex flag 64, flag 4's reader (`rad2deg` shader constants).

