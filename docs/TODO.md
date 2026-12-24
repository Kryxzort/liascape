# liascape — TODO

Running list of things found while working that aren't done yet. Newest context first within each section.
Delete an item in the commit that does it (the commit message is the record). Product work only — the repo is public;
one person's own reminders go in their gitignored `CLAUDE.local.md` / `docs/NIGHT-NOTES.md`. Design of the player: `docs/player/architecture.md`.

## Queued (in order — the next thing to pick up)
### 0.1.0 (the release's work, before everything below)

53. [ ] The UI matrix spreads a probe's cells over parallel stacks by name (`app/shell/cell-filter.js`), which holds
       only where no cell builds on an earlier one. A static read found probe-intro, -libops and -layout's dependent
       cells (now set up on their own); two probes are left unsure: probe-sidebar (its `place:lib:*` cells' set-up)
       and probe-steam (cells that set up through shared helpers, e.g. `side:oneOff:modes`, `browse:warm`,
       `browse:recent`). Run each of their cells alone in a nightly (`--only '<cell>'`), and give one that fails alone
       but passes after its neighbours its own set-up, or the probe `// shards: one stack`.
60. [ ] The review's minor findings on the quick switcher grid, the test homes in RAM and the quiet-disk gate (each
       checked, none blocking; fix the real ones test-first, say why for the rest):
       - Switcher (`src/player/src/bin/liascape-switcher/`): stills are prefetched for a row past the visible ones (kept:
         a scroll's glide finds its pictures ready; decide whether the row costs more than it saves); on a short surface
         (1920×300) no first-row card takes a click: not reproduced in `layout.rs` (every height 100-1080 px hits the
         picked card and the first row), so look at a real short surface (`scripts/test-switcher.sh` with a 300 px
         output) for what else covers the cards.
       - Test homes in RAM (`scripts/test-tmp.sh`): a folder kept by `LIASCAPE_KEEP_TMP` stays registered after a
         SIGKILL and the next run reaps it; the over-cap guard's TERM waits on a run's foreground child;
         `scripts/test-dev-native.sh` puts a release build tree under RAM scratch. Name `Guard: backend-stop late` in
         `scripts/test-backend-stop.sh`. `src/player/tests/scene.rs`: an earlier GPU sample can excuse later frame loss.
       - Quiet-disk gate (`scripts/when-quiet.sh`): a timing test's own disk activity counts as other work's; name the
         disk cells' guards.
36. [ ] (owner) The playlist's Play still feels slow, in your own window. A Play while the player isn't running now keeps
       "Starting" until the playlist's item shows, and the bar learns that item (before, "Starting" ended ~300 ms early,
       and when the player had been gone a few seconds the bar never heard what played: probe-plbar `bar:playCold`).
       Measured in a private window (1080p outputs, the release player, videos; `node scripts/bench-live-ui.mjs play
       --from single|playlist|cold`, `scripts/test-settings-latency.sh`): the bar rings the new item ~310 ms after the press
       from a single wallpaper, ~455–620 ms from a playing playlist and ~740 ms from a stopped player. Left:
       - The owner's own window, playlist and monitors: how it feels.
       - The cold Play's two costs, each a design call. The player's start takes ~235–290 ms from the spawn to its first
         answer: two execs of the binary (~55 ms), EGL (~100 ms) and the render worker's three lanes one after another
         (~107 ms). The wallpaper it restores opens beside the Play's item and is thrown away at the switch: that item's
         first frame comes 135 ms after the switch with nothing restored, 250 ms with it. Options: a `serve` flag that
         restores the state but not the shown wallpaper, passed when a switch follows (a Resume-mode Play of the same
         Decided (owner, 2026-12-20): the player's render lanes stay as they are, neither started in the background nor
         after the first wallpaper shows.
         the background.
       - A real scene's load is item 1.
56. [ ] probe-intro's logo timing cells `look:theme`, `look:waitToggles` and `intro:reduced` fail together in a whole
       run of probe-intro on 2 jobs with a hot SSD: the UI shows through 986 ms after the logo starts (want <= 600),
       4075 ms (want <= 3600), and never before the sampling ends. Each passes alone. Find what in a whole run delays
       the logo's hand-off (an earlier cell's backend or page still busy, or the bounds too tight for 2 jobs) and fix it.
62. [ ] **More wallpaper sources** (owner: support all of them). Every source is one `IBrowseSource`
       (`src/backend/Services/IBrowseSource.cs`, listed in `BrowseSources.All`); a website is a `WebSource` in
       `src/backend/Scrapers/`; Settings' Browse sources switch each one (`AppSettings.SourcesOn`, a keyed source starts
       off through `IBrowseSource.OnByDefault`; Wallhaven, `src/backend/Scrapers/WallhavenSource.cs`, is the API-read
       example). Left, in this order:
       1. (owner) Pexels Videos waits on the owner's call: Pexels' API guidelines say "You may not copy or replicate
          core functionality of Pexels (including making Pexels content available as a wallpaper app)", and its terms
          of service bar its content's use as a wallpaper. Build it (the user's own free key in `SecretStore`, never
          settings.json or the repo; the "Photos provided by Pexels" link and the videographer's credit) only once
          Pexels allows it in writing; else drop it beside the skipped ones. Skipped as redundant: Pixabay, Unsplash,
          Wallpaper Waifu, MyLiveWallpapers (a ring of look-alike clone domains), Alpha Coders, Coverr.
       2. Drop Moewalls? (owner's call). Measured on each scraped site's newest 100 (the list Browse
          reads), matched by title and the card still's picture: DesktopHut shares 0 with either, 100 unique;
          Moewalls shares 12 with MotionBgs, 0 with DesktopHut, 88 unique; MotionBgs shares 12 with Moewalls, 0 with
          DesktopHut, 88 unique. No site is mostly duplicates; Moewalls adds least (the same overlap as MotionBgs but
          no frame-size labels or tag lists).
       3. UI (owner's idea): ONE Browse view, no source pills — a Sources section heads the filter column (a checkbox
          per enabled source with its result count, click a name to show only it, a key mark linking to Settings);
          results merge into one grid, each card badged with its source, each source streaming in on its own (a slow or
          failing one shows a warning by its checkbox, never blocks the grid). Source-only filters sit in a section
          titled with the source. Sort: Newest merges by date; Popular interleaves (Wallhaven sorts on its own side,
          its latest by `date_added` and a search by `relevance`; its `toplist` waits for this sort). Defaults: only
          sources that need no setup; a keyed source starts unchecked and asks for its key in place when checked, never
          on first launch. A source switched on or off in Settings joins or leaves the column through `usePresence`
          (today's pills pop in and out when another page's save flips one while Browse shows).
4. [ ] (owner) Browse feels slow: the rest, now that the card pictures wait on neither the resolver nor each other
       (`scripts/test-card-pictures.sh`, matrix `browse:gifAfterStill`), a search's way back and a search made again
       show the list kept from lately (probe-steam `browse:recent`) and the placeholders ask nothing in a search's typing
       pause (`browse:moreWhileTyping`) and the cards hold no compositing layer at rest (matrix `browse:cardLayers`), a
       card asks for its still only within half a screen of the view and for its gif only on screen (matrix
       `browse:nearStills`), and a card's still is made from its preview's download as soon as it is in, not after the
       gif's trim (`scripts/test-card-pictures.sh` "still before trim"). A fresh search in the agent window (`node
       scripts/bench-live-ui.mjs browse` with words never searched, median of 3): the first card 0.85 s after the search
       (typical profile 1.2 s), the 35 cards on screen all pictured 4.0 s after it (typical profile 4.8 s).
       - Measure the owner's window again with the CDP recorder: how long a `/still` or `/anim` now waits in the browser's
         queue for a media connection (it was ~97 % of each one's time) and whether any answer still lands at 5 s.
       - The search's pictures: what is left is mostly the downloads (each card's whole preview, 0.6–0.9 MB, ~5–8 MB/s
         for all six connections here; 12 parallel downloads measured 1.1–1.6× the throughput of 6). Make the still
         from a smaller download: the CDN's resized picture (`?imw=640&imh=360&ima=fit&impolicy=Letterbox`: 38 KB
         instead of 650 KB, but 1.5 s for its first resize, so measure it) or the preview's first frames streamed into
         the frame extraction, the gif's download left for `/anim` (a second download where the gif shows: weigh it
         against `.claude/rules/backend/api.md` § Remote card previews).
       - "Use the Steam app" mode's Workshop pages over the Steam app connection it already holds (ISteamUGC's query
         calls in `SteamClientUgc`'s child session, the fake steamclient taught them). Unmeasured: the agent window has no
         Steam client. The anonymous session answers a warm page in 0.3–1.5 s (`node scripts/bench-live-ui.mjs browse`,
         its `lists`), so it pays off only if the Steam app's answer is faster than that.
       - The main thread: 410 stalls ≥ 50 ms (48 s, worst 463 ms) in the owner's 170 min. In the bench's Browse run (Vite
         dev, 145 Hz) the frames over budget are 35–79 a run (16–37 over two frames), at the typical profile's 60 Hz
         93–344 (37–196); script 0.6–1.5 s a run (4.1–7.8 s typical), the compositor commit and Layerize 0.36–0.83 s
         (1.1–3.4 s), layout 0.09–0.21 s (0.7–3.7 s), style 0.14–0.43 s, intersection observers 0.1–0.4 s (0.4–2.3 s), the
         bench's own `shown` poll 0.05–0.17 s (`mainThreadMs.benchEval`). The next page's scroll (`scrollFrameMs`) has p95
         frame gaps of 32–42 ms at 144 Hz (150–200 frames missed), 130–200 ms on the typical profile (300–700 missed). A run's totals swing with its lists' answer times (a next page in
         0.5–15 s), so a cut under about a third of one phase doesn't show in them: time it on a fixed list. Layerize leads
         most tasks over budget at 145 Hz (29 of 62); at 60 Hz layout does (112 of 257, then Layerize 73): layouts of 11–50
         changed boxes at ~7 ms each, cause not found (size containment on the cards changed nothing). The cards' hover
         download buttons no longer paint at rest (hidden by `visibility`, matrix `browse:restPaint`): Layerize over a
         scroll of 367 cards fell from 133–154 ms to 101–106 ms. Of the intersection work, content-visibility's own
         observer over every card is about 60 % (it stays, index.css `.card`); Browse's load-more observer watches every
         placeholder card (72 on a 367-card list) where one per screen would do; nearScreen's few dozen don't show. Of the
         script (measured before cards rendered only on a change), React rendering a list change (a search's answer, its
         way back, a page appended) is 0.13–0.14 s in 4 tasks (0.35–0.58 s typical, its longest task 260–400 ms): every
         card of the new list mounts at once, those far below the view too, and the dev build's `jsxDEV` is about a fifth
         of it. The cards' own renders after it (a still asked for and in, a gif mounted) were 0.09–0.15 s in 50–76 tasks
         (0.58–0.97 s typical). The card hover glow's fade is its own item. A list change's way back is React creating
         every card's shell plus usePresence laying out the grid; mounting card bodies after the change's frame cuts that
         task by a quarter but shows pictures 0.1–0.2 s later and no fewer frames over budget, so it isn't built.
         Mounting only cards near the view is the owner's call (a plain box until a card nears the view on a fast
         scroll). Next: the 60 Hz layouts' cause, then the load-more observer's placeholders; a fixed list, three runs a
         side and both profiles.
       - The bench's first step waits out its 60 s when Browse comes back showing the list it kept (no page-1 read: every
         typical-profile run here, after the high ones): let it count the kept list as the step's answer.
       Never more requests to steamcommunity.com than now (`SteamGate`). Guard: the bench's numbers before / after, a probe
       cell per behaviour added.

32. [ ] (night) The player's timing tests wait for a quiet machine (`scripts/when-quiet.sh`: fewer than a quarter of the
       cores busy, set from CPU and memory-bandwidth load measured beside them; its header has the table). Left: the same
       beside a disk-IO generator (2, 3, 4, 5 writers, under the test lock, by night only: the SSD overheats by day), and
       lower the bound if writes break the three tests below it. Two unthrottled O_DIRECT writers (1.4 GB/s) took the
       system SSD from 74 to 84 °C in 16 s, so only one run of one test was measured (it passed): the series needs
       writers capped to a rate the drive holds for a whole cell (~7 min), and enough free memory (the first try was
       stopped for low memory while the desktop held swap nearly full). The gate also holds while /'s drive is busy
       half the time or more (its header says why); if writes break the tests below that, lower that disk bound.

23. [ ] **Packaging** (first-release blocker): the AUR package `liascape-git` is ready (`scripts/PKGBUILD`,
       `bash scripts/test-aur-publish.sh`). Left:
       - [ ] The AUR upload (`bash scripts/aur-publish.sh --push`): upload with the owner present; then the README's Arch
         section leads with `paru -S liascape-git`.

27. [ ] (owner) **The first release**, 0.1.0. Ready: the release notes `docs/release/0.1.0.md` (their pictures load from the
       tag), `CHANGELOG.md`, the version 0.1.0 everywhere it is stamped. Left, in order:
       - The quick switcher ships in 0.1.0 (the owner's call): the notes and `CHANGELOG.md` keep its lines.
       - 0.1.0's changelog lists only `Added:` lines (`docs/decisions.md` § List Only Added In A First Release's Changelog);
         Changed and Fixed start at 0.1.1. `scripts/changelog.sh` does it by itself for a first release.
       - What the 0.1.0 block says of compatibility and `LegacyTakeover.cs`, with the README's AppImage download:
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

1. [ ] (owner) Scene wallpapers load faster — the rest (`src/player/tests/onmachine/scene_load.py`, private headless
       player). Plan: `docs/superpowers/48-shader-compiles-plan.md`. Done: `--preload`, the fork's texture upload
       context, the spare worker, the prewarm, and the backend asking for it (the library's newest 100 scenes at each
       new player, each scene that lands). Left: the owner's check that a scene picked from the Library now feels as
       quick as a rotation's. In the plan: (2) QUESTION for the owner: a compile-only build in the fork, no textures
       uploaded, so a prewarm needs almost no video memory and need not wait for room (it waits for the scene's need +
       512 MiB now); (4) QUESTION for the owner: one program per distinct pair and parallel links in the fork, for a
       scene applied before its prewarm (NVIDIA's part of a first-ever load is 98–210 ms; with its cache empty the phase
       timers measure 123–303 ms of first links and 23–53 ms of repeated pairs, and the repeats cost 35–64 ms of every
       warm load too). QUESTION for the owner: the library pass stops at 100 scenes because NVIDIA's shader disk cache
       has a size cap (not measured here; ~0.6 MB a large scene) — raise the cap for the scene worker
       (`__GL_SHADER_DISK_CACHE_SIZE`) and ask for the whole library? QUESTION for the owner, the warm load's own tail
       (perf, `--prewarm` builds): PNG textures decoding in the fork's 4-thread pool (stb_image's inflate and unfilter)
       run to the end of the build, 147–416 ms of 3042492564's 454 ms, 118–335 of 3163060610's 369; options: more
       pool threads on machines with the cores (the cap of 4 keeps a load beside a playing scene off the rest of the
       machine), a faster inflater (libdeflate: a new dependency for the fork and the packages), or the decoded pixels
       kept on disk (hundreds of MB a scene). 2921510865 (3.6 GB of VRAM) wasn't measured beside a busy desktop. Not
       worth it (tried): caching the units' preprocessing. Since fork patch 0133 it costs 28 ms of 3042492564's build,
       21 of 3163060610's, 9.5 of 2388299037's (`--lwe-smoke` with `WPENGINE_HEALTH=` empty: the smoke's health report
       skips every shader cache read). A shader-cache kind keyed by the unit's text, combos and filled slots, storing
       each include it read and each texture format / flags it asked and checking them again on a hit, gave
       byte-identical units (2,436 in 8 scenes, also under other user properties) and cut that to 8 / 6 / 3 ms, every
       warm unit a hit inside the real worker, but apply → first frame didn't move (`scene_load.py`, interleaved, warm
       medians of 16: 459 → 468, 394 → 403, 452 → 455 ms; fastest build 289 / 288, 220 / 222, 269 / 267): the render
       thread then waits longer for the texture decodes at the first frame (the perf above). Worth retrying only once
       those stop being the build's tail.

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
       - Gap row E6 (`g_EffectTextureProjectionMatrix`, fixed in fork patch 0151), against WE's frames: 3414858021's
         eyes through `--lwe-smoke` at its plain capture's scene times on a core at d4f4dcb and one at 1ad66b8 (on
         bd9bce0 → 1ad66b8 the left eye's crop came closer to WE's and the right one's farther, under window droplets
         that 0149 / 0150 also change; only the pair without and with 0151 isolates the irises; numbers in the audit
         row), and
         3185025875's eyes (`iris_follow_cursor` on two small layers) against a new capture with the pointer held off
         the canvas centre (`scripts/dev/we-ref-capture.sh 3185025875 --pointer …`, Proton); the library has none.
       - Gap row G32 (text `anchor`, decoded in its row): capture 2922240701 (topleft) and 2890767643 (bottomleft)
         at a mismatched size (a `--size WxH` for `scripts/dev/we-ref-capture.sh`), trace what writes WE's insets, crop
         ours to the window's aspect in `scene_we_compare.sh`, then port it with the visible rect from the host.
       - Scenes with a video texture crash WE under Proton, so 13 library scenes have no WE frames, among them
         3243449890 and 3326873240, whose default album covers would show gap row G34's instance pictures in WE.
         The cause is known: Wine's winegstreamer media source lacks `IMFMediaSourceEx`, which WE's source
         wrapper needs. No winetricks verb supplies it (`docs/player/spikes/we-proton.md` § Findings for the
         renderer). Owner's call, one of three:
         - Windows 10/11's own Media Foundation DLLs in the capture's private prefix;
         - a Wine patch giving that source `IMFMediaSourceEx`, in a Proton build of our own;
         - WE's DirectShow path (`--we-setting videoframework=dshow.lav.vmr9`) with winetricks' `lavfilters`.
         Then capture those scenes and compare them (`scene_we_compare.sh`).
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
58. [ ] The matrix cell "Hover Hand-Off With Motion Off" (`single × clip:hoverHandoffNoMotion`) fails in a
       nightly 2-shard run ("the card never played its full clip before the hover — proved nothing", after
       `appear:previewOrder` and `clip:shortToFull` in its shard) and passes alone, after its shard's last 24 cells,
       after all 88 cells before it in that shard (with `--nightly`, so the motion-off judge is on) and under 24 busy
       loops at nice 0. A passing run makes its full clip in about 4 s (backfill: "made … ahead of its card"), so the
       30 s wait is not a starved encoder, and the cell never sees what it waits on. Left to try: the other shard's
       cells running at the same time (two stacks at once under one lock), and a pointer left over a card (a hovered
       card shows the real file, never `_full`). Make the
       cell's failure message name what the card showed (kinds seen, card box, hover) and wait for the full clip
       bounded, never loosen it. Reproduce with `--jobs 1 --nightly --only '^(<the shard's 88 earlier
       cells>|single × clip:hoverHandoffNoMotion)$'`; the nightly's log lists them (shard 1 lines before the
       failure).
59. [ ] After `scripts/test-player.sh`, every Rust build fails with "sccache: Failed to create temp dir … No such file
       or directory" until the shared compile cache's server exits on its own: the suite exports `TMPDIR` as its temp
       root (`liascape-pr-*`, under `/dev/shm`), the first cargo call starts the dev shell's sccache server
       (`RUSTC_WRAPPER = "sccache"`, `flake.nix`) with that `TMPDIR`, and the suite deletes the root at exit while the
       server lives on (a `test-matrix-watchdog.sh` build in another worktree fails this way). Start
       the server outside the suite's temp root (its own `TMPDIR` for sccache, or `sccache --stop-server` at the
       suite's exit when it started one). Guard: a build through sccache right after a test-player run.
55. [ ] A live path change to a video can stay silent a little longer than a plain load of the same file: on the tests'
       fixed PipeWire, `tests/api.rs::a_measured_path_change_sounds_no_worse_than_a_plain_one` failed its median check
       once in 16 runs (90.7 ms measured against 68.0 ms plain, 1.3 ms past the 21.4 ms slack), with no hole in any run.
       Find why that run's measured changes were slower (the measurement's wait, the machine's load) before touching
       the slack.
61. [ ] (owner's call) A cold player start's first frame comes ~320 ms after the spawn (hermetic, release player,
       headless 1080p, a 1080p clip with hwdec auto), and the render worker's two extra lanes cost ~60 ms of it.
       NVIDIA serialises context creation, making a context current and CUDA's init across the whole process, the
       loop's GL included: starting the lanes in the background answers ~61 ms sooner but brings the first frame no
       sooner (measured). The one option left: start the extra lanes once the first wallpaper shows, ~30 ms sooner,
       but that wallpaper's drawing stalls ~50 ms right after it appears. Decide whether that is worth it.
66. [ ] (owner) A Bocchi the Rock scene is broken: ask the owner which of the ten it is and what looked wrong. None of
       them fails when played from private copies: no crash marks, and frames to two minutes (with and without a
       2560 x 1440 screen) match their previews (2908585704 switches day / night with the time of day; 2922240701 stays
       on its default page, preset1). The one fault found, 2904908532's track-name text script failing on its
       `import`, is fixed (fork patch 0158). Once the owner names the scene and the fault, reproduce it in a private
       player and fix it.
67. [ ] Delete and rename a saved playlist. Today a saved playlist can be saved, listed and loaded, but not deleted
       or renamed. In Load Playlist each row gets a rename (edited in place) and a delete; a delete goes to the trash
       like a Library delete and the top bar's Undo brings it back. A rename to a name another playlist has is refused
       with why, and both stay as they were. Each works alongside:
       - the playlist that plays now: the rotation keeps going; the playlist bar and the tray show the new name, or,
         after a delete, that the bar is an unsaved playlist;
       - the quick switcher: Enter on a card of a saved playlist renamed since it opened plays it under its new name;
         one deleted since says so and plays nothing;
       - a restore at login or `liascape restore`: it names the playlist the bar was saved as, and follows the rename or
         the delete;
       - Undo: a refused rename leaves both playlists intact; the Undo of a delete whose name was taken since brings it
         back under a free name, never over the new one;
       - playlists per screen: every screen whose own playlist it is follows, as the shared one does.

## Ready-to-do backlog (owner, 2026-11-16: next after Queued; each gets a short brainstorm before it starts)
53. [ ] **Multi-monitor management** (per-monitor wallpapers, user-facing; started): the player's output groups,
       "Don't use this screen" and programs on a group are built; the backend keeps screen setups (`screens.json`),
       matches the player's outputs to them, keeps their groups and applies a wallpaper on one screen (`/apply
       {screen}`, most recent wins) or plays a playlist on one (`prog:<id>`, its own bar), each screen's volume,
       mute, speed, frame-rate cap, fit and "Allow scenes" live, the sound rule ("First screen" / "All screens") and
       "Scene frame rate" (`sceneFps`), `--screen` and the keybind reach (guards: the adapter IT's screens
       sections, `LIASCAPE_IT_ONLY=screens`; player-selftest; `test-settings-merge.sh` § sceneFps); the top bar's screen
       carousel picks the screen a Library click or Browse's download applies to and whose wallpaper is marked
       playing (guard: probe-screens).
       Left: the plan's UI Tasks 12–13 (the playlist bar and now playing per screen: Play, the bar's list and the
       now-playing line are still All's; the per-screen popover behind the carousel's chip, whose click does nothing
       yet, and the arrangement; Settings' per-monitor scene fps rows give way to "Scene frame rate": until then a
       `SceneMonitors` entry still sets its output's over it); later a sound priority list. Design:
       `docs/superpowers/specs/2026-11-17-multi-monitor-design.md`; plan:
       `docs/superpowers/plans/2026-11-17-multi-monitor-v1.md`. Once outputs differ, a looping A shared on `align:end`
       must re-anchor its cached boundary (`target_end`) after a speed change at the next wrap. The quick switcher's
       Enter then plays on the screen it opened on, by the spec's "Keybinds act on" rule (today: every screen,
       `SwitcherOps.Pick`).
- [ ] **Web wallpapers**: WE `web` items via CEF / LWE's `webhelper`, an optional build module, gated on the NVIDIA
      LINEAR-dmabuf external-only risk (`docs/player/architecture.md` § Not built). Once it plays, take Web out of
      `WorkshopTags.Unplayable` and the Browse type filter. The same web player serves Lively's web wallpapers (next).

## On a real desktop session (not hermetic)
- [ ] "Don't use this screen" on a real Wayland session: taking an output out of use (`set out:<c>.enabled false`)
      destroys its layer surface so the compositor's own background shows, and back in use it gets a new surface showing
      what its group shows. The headless backend's half is tested; the Wayland half (`wl.rs` `set_shown`) has no hermetic
      test (the agent window has no layer shell). Check once the screens popover exists.
- [ ] (owner) Keybinds act at once, the owner's own case: a volume / next / random key bound in the compositor, through
      `liascape-dev` and the installed `liascape`, timed from the key to the change heard and seen (the compositor's
      spawn, mpv's audio buffer and PipeWire's, a real library's `next` / `random`), or the owner's word that it is
      instant. Measured so far on a private backend and a headless player with no audio device: the command answers in
      4 ms (dev launcher 9 ms) and the player holds the new volume under 1 ms later; one request a press is guarded by
      `scripts/test-keybind-forward.sh`.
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
- [ ] Turn compatibility back on: CLAUDE.md § Hard rules, `.claude/rules/backend/state-files.md` and
      `.claude/rules/build-and-packaging.md` say formats, settings and CLI flags may change freely only while no one
      else runs Liascape. At release: never break a CLI flag or a state-file format again (an old file must load).
- [ ] Delete `src/backend/Helpers/LegacyTakeover.cs` (it stops a session the old mpvpaper / LWE engine left running and
      replays it on the player) and its rule line in `.claude/rules/backend/player-adapter.md` once every install that
      ran the old engine has started a build with liascape-player as the only engine.

## Upstream PRs (once the project is done)
- [ ] Draft PRs offering the LWE fork's patches upstream (Almamu/linux-wallpaperengine), several small focused ones,
      AI assistance disclosed. Drafts only: opening them publishes under the owner's name, so the owner approves each.

## UI
- [ ] The quick switcher on KDE Plasma dims the desktop behind but can't blur it: KWin has no wlr-screencopy. Copy it
      through KWin's own screenshot interface (`org.kde.KWin.ScreenShot2`, which asks for the app's desktop entry to
      name it) or the screenshot portal, then blur it as on wlroots (`src/player/src/bin/liascape-switcher/wl.rs`).
- [ ] `scripts/test-switcher.sh` § pick fails "the library isn't under /tmp: the relative path proves nothing" on every
      run: its temp root is in `/dev/shm` now (`scripts/test-tmp.sh`), so the check that a relative path sent to
      `/switcher/pick` is refused never runs. Name a real wallpaper relative to the folder `serve` runs in instead (run
      `serve` from `/` and strip the leading `/`).
- [ ] The Library's scroll still misses frames on a slower PC: `libscroll --profile typical` (a Library of ~350 cards and a
      ~320-item playlist, ~45 previews playing) shows a frame every ~17–21 ms at the median and ~130 ms at p95 against
      16.7 ms. A fast wheel glide holds the cards still (`app/ui/src/components/fastScroll.ts`) and a card's hover-only
      controls are unpainted at rest; what is left: each row of cards coming into content-visibility's range is still a
      full Layerize (~16 ms at the 4× slowed CPU, ~40 a glide: the p95), with the playing previews' layers making it
      dearer; content-visibility's own observer takes ~4.5 ms of each ordinary ~12 ms frame (computed twice a frame over
      every card and every playlist bar item, the bar's off-screen items about half of it); and a glide between half a
      screen and a screen a second stays under the hold and mounts and drops previews (and hovers) as rows pass.
- [ ] The quick switcher's search shows what an input method composes underlined at the caret, but not the IME's own
      highlighted part (the preedit's cursor range, which Chinese and Japanese IMEs use to mark the clause being
      converted): draw that range inverted (`src/player/src/bin/liascape-switcher/ime.rs`). Its candidate list is the
      IME's or the compositor's own popup: `zwp_text_input_v3` never sends the candidates to the app.
- [ ] A matrix cell that hangs: twice a shard's probe sat in one cell (`scene × sceneProp:restart` for 30 min; 90 min
      after `single × pause:appBg`, next in order `single × load:duringRestart`, ignoring SIGTERM), neither reproduced
      alone. The runner now names a hung cell as an ERROR with its last phase and log lines: read that the next time it
      fires. The probe's own waits still have no timeout: `http()` on the backend, `js()` on the page, `ctlClient`'s
      `connect()` (its timeout starts only after the connection).
- [ ] The arms of `scripts/matrix-cells-for.sh` that add matrix cells and name another probe only in log text
      (`Card.tsx`, `Settings.tsx`, `MuteButton.tsx`, `index.css`, `motion-off.js` …) run none of that probe: follows the
      item that has the landing run the probe cells guarding a file only they cover. Name each arm's guarding cells
      (index.css only its no-motion and look cells) and check each named cell exists in its probe.
- [ ] The other probes (`--probe probe-sidebar.js`, `probe-steam.js`, …) and the matrix's fuzz steps have no per-cell
      limit: only the run's ceiling (5400 s for another probe) ends a hung cell there. Give their loops the heartbeat
      probe-matrix.js writes (`LIASCAPE_MATRIX_CELL_FILE`, `LIASCAPE_MATRIX_RESUME_AFTER`) so `test-ui-matrix.sh` names
      and skips the cell. Guard: a hang test cell per probe in `scripts/test-matrix-watchdog.sh`.
- [ ] probe-steam `steam:sub:keepMenu` was reported failing about one full-probe run in two; it passed 8 of 8 alone,
      6 of 6 with its four neighbours, 6 of 6 under 32 CPU burners and 4 of 4 with every cell before it (22 cells), so
      no cause is known. Next time it fails in a nightly run, keep that run's failing line (which check) and the load
      beside it, then fix that check; a frame-count check (`between(ws, 1)`, the fade-out `ops`) is the first suspect
      on a loaded machine. (`ws:comment*` already size the window to 480 px themselves and pass at 1400x900 and 1920x1080.)
- [ ] probe-icons `icon:centre:libSide` fails in whole probe runs, on the Library sidebar's "Open in your default app"
      chip at 840×700 at rest, its glyph drawn in the close-up: "a chip shows only when hovered and it isn't its
      ::before" (no chip pixels between its captures with and without the chip) or "no glyph pixels — proved nothing"
      (none between those with and without the glyph); `icon:centre:library` fails the same way ("no glyph pixels" on
      the playlist bar's Playlist settings at 840×700). It is not the 120 ms wait in `pixel-centre.js`: with every wait
      cut to 0 and with 36 busy loops beside the run, `icon:centre` (all seven scenes) stays green (`capturePage`
      draws a fresh frame itself). The cells pass alone and in whole `--jobs 1` runs on a quiet machine, so the
      failure needs load or what the cells before it leave on the page (a sidebar still open, a setting, a running
      preview). The failure messages carry the chip's page state when it was measured (opacity through its ancestors,
      covered or not, the animations running on it). When the nightly run (or any whole run) fails it, keep the page
      state the failure prints AND that shard's cell order (the cells that ran before it in the same Electron, from the
      shard's cells log), then fix the cause and delete this item.
- [ ] The UI matrix's failure recorder (`app/shell/failure-recorder.js`) covers probe-matrix.js's cells and the cells of
      probe-sidebar / -settings / -expert / -libops / -cardpreview; hook it into the other probes' cell runners
      (probe-steam, -filters, -layout, -plbar, -health, -hidden, -icons, -import, -intro, -look, -presence, -select,
      -firstrun, -logo, -recover) and into a fuzz run's failing step.
- [ ] The UI × player-state matrix doesn't cover yet: deleting a saved playlist (neither a UI nor an API route exists
      to delete one: it needs the feature first). Content assigned per monitor waits for the Multi-monitor management
      item (the app assigns none today; the unplug / replug and per-monitor scene frame rate cells are in).
- [ ] (owner) Auto-mute "Only mute for media players": a player Paused while its sound still plays — unmute after the
      delay (today, pinned by `autoMute:mpris:statusFlip`) or stay muted until the sound stops? Change the cell with the answer.
- [ ] Text that changes in place still pops in Browse's selection toolbar ("N selected", "Download N" / "Subscribe N"):
      convert it to `components/SwapText.tsx` / `components/EaseNumber.tsx` with a probe cell, as the other places are
      (probe-plbar `text:count:*`, probe-settings `text:swap:*` / `text:wrapHint`, probe-libops `text:opCount`, probe-steam
      `text:favCount` / `text:dlLine`, probe-hidden `text:hideTile` / `text:selNote`, probe-import `text:watched`). Left
      open with it: a wrapped hint whose new wording takes another number of lines (Settings' Transition style hint,
      `SwapText block`, in a window narrow enough to wrap it) takes its new height at once, so the rows under it jump a
      line: glide them (a FLIP of the section) or keep the hint's height for its longest wording; and the sidebar's "applies to N selected" note still pops in and out at 1 ↔ 2
      selected. Never text being typed or selected, nor a number the user's hand drags (that one follows it).
- [ ] The macro feature = the rules system: triggers → actions with exceptions, run inside the player (research in
      `docs/superpowers/specs/2026-10-29-rules-recon.md`). "A game is running" is one of its first triggers, not a
      separate setting: detection notes and the cases to compose with in
      `docs/superpowers/plans/2026-10-29-game-running-signal-DRAFT.md`; what it does (pause, mute, stop) is the user's
      rule, so no default to pick up front. Owner 2026-11-10: it should be general-purpose enough to build intricate
      setups the built-in triggers/actions can't express (scripting for advanced users is the escape hatch).

## liascape-player
- [ ] The nightly player run can fail `tests/scene.rs::transport_meets_the_spike_budget` ("load: compositor update CPU
      5.94 %") while the test passes alone (33 s): its worker-CPU check says "MACHINE, NOT WORK" and skips for load when
      the per-frame work is within budget, but the compositor-update check beside it has no such branch, so a busy
      machine fails it. Give it the same judgement (the compositor's per-frame work within budget → skipped for load by
      name), keeping the failure for real work over budget.
- [ ] The adapter self-test (`player-selftest`) fails alone and every time on "a no-op resolver pass cost 2 requests
      (want 1: the `state` read, no `set`)": a full effective-settings pass over a source that already runs every value
      sends one request more. Find which (`LiascapePlayerMedia.ApplyEffective`): a value put back needlessly, or a
      request of another part of the backend that the count picks up.
- [ ] The other scene-sound tests that judge timing or level (the 400 ms of
      `a_radio_turned_on_right_after_the_scene_is_applied_is_heard_at_once`, the scene recording tests) don't check that the worker's sound thread got real-time: when the suite has
      spent rtkit's budget they judge a SCHED_OTHER stream under load, as the radio test did. Start a refused scene again
      the way it does (`tests/api.rs` `scene_sound_refused_rt`).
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
- [ ] The recording tests in `src/player/tests/api.rs` (the `*_never_skips_bus_cycles` ones, the dropout and scene-crash
      ones) record through `record_sink_rt` now, but their verdicts still count the runs of exact silence the recording
      shows, and a cycle the recorder itself lost can't be told from the player's. `lost_cycles` (each node's own
      `xrun_count`) has no times, so it can't excuse or blame one run, and it drops every node that has left the graph
      (the mpv and scene nodes torn down at each switch, where the race is). Base the verdicts on it: read it before
      and after the recording and compare per node, or find a source with times (the profiler's per-cycle records).
- [ ] On a real desktop a video's picture reaches the screen a little after the player presents it (the compositor
      shows a commit at its next refresh or later), so its sound may lead it by up to a refresh or two: the hermetic
      measurement (`tests/api.rs::a_videos_sound_leaves_the_sink_when_its_picture_is_presented`) stops at the present
      (sound 0 to one refresh ahead) and the sink. Measure on a Wayland session with `wp_presentation` feedback and
      a real sink's reported latency; if the sound leads by more than half a frame, draw the picture that much ahead
      (`video-timing-offset`, 0 now).
- [ ] `src/player/tests/api.rs::a_looping_videos_sound_has_no_gap_and_stays_in_sync` can fail a first try beside 72
      CPU busy loops with no graph cycle lost: "fewer than 3 wraps in 14 s of a 4 s loop", the wrap at about 3.2 s
      not found in the recording (q1024, 4 s of sound; the later two read 0 ms); the retry passes. Find whether
      the sound at that wrap is really changed or the chirp tracker (`chirp_track`) loses it, and fix that.
- [ ] The same test excuses a run of exact silence only where the profiler names the cycles lost over it
      (`explained_holes`); cycles lost on a loop wrap or beside the file's own second of silence (the run then merges
      with it) still fail the wrap or own-silence check, and that run is tried again; at quantum 64 a stall's run can
      also outlast the cycles named by a few (mpv's stream refilling after it), which stays a gap. Only stops of the
      whole player for 40 ms (`SIGSTOP`) show it, where every variant can fail all 3 runs (a stop mid-pass is excused);
      no run under CPU load shows it yet: hold those checks to the profiler's cycles too if a loaded run ever fails them.
- [ ] `src/player/tests/api.rs::a_fast_speed_the_decoder_cant_sustain_skips_frames_evenly` held one frame 590 ms once,
      in a whole-suite run (21.6 presents/s), and that hold isn't reproduced: beside CPU burners and memory-bandwidth load
      (`scripts/when-quiet.sh`'s header) the skipping held and no frame was held again, while two bounds failed: the VO drops
      (up to 3.3/s, once 15.8/s) and the present intervals' p95 (up to 2.3× their p50, the bound 1.6×). The nightly full
      suite watches for it; investigate the next sighting from that run's log (what else ran, which frame was held).

## Backend structure
- [ ] (owner) The library's trash is never emptied; when should it be? Every deleted wallpaper stays on disk under
      `library/.trash`, with the staging of any copy a crash cut short: nothing calls `AppOps.PurgeTrash`. The Undo stack
      is only in memory, so after a restart the app has no way to bring those items back or to free their space.
      Recommended: at the backend's start, delete only batches older than a set number of days (say 30), so neither a crash
      nor a failed Undo costs files at once. Also needed: a place in the app that shows what is in the trash and restores
      it after a restart. Purge nothing before the owner has answered: the first purge deletes everything ever deleted.
      An item whose name another wallpaper took meanwhile can only come back once that one is gone, and not after a
      restart. Bringing it back under a free name ("wall (1)") needs every place that names a wallpaper by its path to
      tell the two apart first (saved playlists, hidden, recent, the sessions and bars of each screen, the player's
      resume points: `docs/decisions.md` § Library).
- [ ] Unsubscribe and "Delete and unsubscribe" leave the page's playlist bar as it was (`deleteFromSource`,
      `unsubscribeWorkshop` never read it again, and the backend announces no `playlist-changed` for a trash): the bar keeps an
      empty tile for an item the backend took off the playlist, and the bar's next save puts its path back.
- [ ] A delete whose request itself fails (the backend away, a 500) says nothing and leaves its items off the page's playlist
      bar though they are still in the library (`trashItems` throws before it puts them back); an unsubscribe from the
      library that fails so says nothing either (`deleteFromSource`).
- [ ] `GET /library` didn't answer the page for over 1.2 s once, right after a delete in a UI matrix run whose library
      was in RAM (the playlist read sent beside it took 6 ms), and nothing logged why. Have the backend log a slow
      `/library` with the step it spent its time in (the indexes, the item folders, the subscription state), so the next one
      names its cause.
- [ ] The rest of the web API under the UI's compile-time check (`scripts/test-backend-api-shapes.sh`: `[ApiShape]` C#
      types → `app/ui/src/api/backend.gen.ts` → `backend.check.ts` / `satisfies` in `client.ts`). Covered: the library,
      playlists, `/current`, settings' own answers (themes, health, autostart, monitors), Browse's results and every
      request record. Still anonymous objects the check can't see: the Steam and Workshop answers (`/steam/status`,
      `/workshop/*`, `/steam-todo`, subscribe, `/steam/app-presence`), `/player-engine`,
      `/cache/size` and `/cache/clear`, `/library/redownload`, the import-link / download extras, the small
      `{queued}` / `{cleared}` / `{added}` / `{features}` / `{ops}` wrappers; the store's `settings` (a
      `Record<string, unknown>`: its keys against the generated `AppSettings`); and the WS events' payloads (only their
      names are checked).
- [ ] The adapter-vs-schema check (`scripts/check-player-api-schema.py`) resolves a field to the shape that produces it:
      a read of `p` from `state.programs[]` is checked against `ProgramStatus` (a rename of `path` there is missed while
      another shape still has a `path`), and a compared string (`Str(p, "phase") is "scheduled"`) against that shape's
      own enum, not the union of every `phase`. Needs the variable's origin tracked through `foreach` / `Select` loops.
- [ ] HTTP(S) proxy support for the shared client, if a user asks: today `HttpClientProvider.Client` ignores
      `HTTP(S)_PROXY` (`UseProxy = false`) because a local proxy fails the public-address check (the connect would
      name the proxy's address, not the site's).

## Older backlog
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
- [ ] **Lively Wallpaper web and stream packages** (owner): a folder or `.zip` package with a video, gif or picture imports
      (`src/backend/Helpers/LivelyPackage.cs`); a web or stream one is skipped with its reason. Left:
      - Web: needs the web player above; `LivelyProperties.json` mapped onto the properties editor, the page's
        `livelyPropertyListener` called (later `livelyAudioListener`).
      - Stream: a library item is a file in its own folder today. It needs an item that keeps an address (http / https
        only) behind a play path in the library; the player opening that address with a timeout, reconnects and what shows
        while offline, reaching only public addresses as the backend's own fetches do (mpv fetches by itself, and a
        playlist can name other addresses or local files); a card picture, previews, loudness and frame size without
        reading a file; and for a YouTube page a resolver (the player turns mpv's yt-dlp hook off).
      Our own reader, from the project's wiki only: Lively is GPL-3.0, none of its code is copied or read. Applications
      (Unity / Godot / .exe) are never supported, and there is no Browse source (Lively has no central catalogue).
- [ ] An import that fails after the dialog closed says nothing: a picture ffmpeg can't read, or a Lively zip whose content
      isn't what it states, is only named in the backend's log. Say in the app which files didn't come in, and why.
- [ ] The compositor's CPU per scene worker mid-transition: `scenes.sh workers` on the real outputs of a quiet machine
      against the 0.6 % per-worker bound (it passed 2/2 only on a loaded machine, where CPU % is noise). If it fails, the
      next lever is one release fence reused for every slot not sampled since it was made.
- [ ] The VRAM rules on Intel are untested on real hardware: an Arc card on xe and on i915 (the memory-region query,
      and on i915 the used estimate summed from every DRM client), and an integrated GPU reporting no total.
- [ ] An integrated Intel GPU has no per-scene memory limit: its graphics memory is system RAM, which the VRAM limit
      doesn't count; decide whether "Video memory cap" should cap a scene's shared memory there.
- [ ] The item sidebar's open still has long main frames: `node scripts/bench-live-ui.mjs sidebar` gives overBudget
      ~100–119 / over2Frames ~9–19 (high) and ~54–72 / ~41–50 (typical), unmoved by the panel's top and the kept card's
      row (below). A trace of one open + close (`Layerize` ~6 ms on each of ~85 main frames, a hit test and a restyle of
      14–18 elements on most) shows what is left. Injecting CSS in the agent window, one open + close, long frames
      (> 7 ms) base ~28–36: the grid's playing preview `<video>`s hidden → ~20–23 (frames 82 → 95, layerize 144 → 110
      ms: re-layerizing with video layers); the cards' hover transitions off → ~33–38 (frames 82 → 66: the cards sliding
      under the resting pointer restyle 14–18 elements a frame; owned by "Card hover glow fades on opacity"); the "Loading
      comments…" spinner off → no change (a delayed spinner was built and measured the same, so left out). Next: stop the
      hover from changing under the glide (a card gliding under a resting pointer shouldn't start a hover transition
      until it settles), and find what keeps a main frame on every refresh with no script animation of its own (60–90
      frames of one open + close even with the cards' glide and the panel's animations stubbed out).
- [ ] "Pause behind windows" has only the pause action; Wallpaper Engine's "Mute" and "Stop" variants aren't built.
- [ ] The command queue's stall breaker tripped 6× in ~25 min of `src/player/tests/onmachine/speedstorm.py` while every
      verb answered in < 3 ms; not reproduced in a 25 min re-run. The next trip: read its `no reply to … (waited …; gen2
      GCs …, thread-pool queue …)` log line first.
- [ ] A looping video above 1× holds its picture 13–45 ms at every wrap (a 1080p120 clip at 2–4× on a 240 Hz
      output: one or two missed frames per wrap; none at 1×). It is mpv's seek back to the file's head: the
      pass list and plain `loop-file` hold the same. A short clip at a fast speed wraps often (a 6 s clip at 2×: 0.33
      missed/s, all of them at wraps). Hiding it needs the head decoded ahead of the wrap (e.g. a second core
      that cuts over). Also: speed changes that cross 1× on a clip the decoder can't play at the higher speed switch
      `FrameSkip` off and on again each time, and each switch holds the picture 130–210 ms.
- [ ] **Scene compatibility leftovers**, beside the Queued item "Scenes checked against real Wallpaper Engine" (which
      works down every row of `docs/player/spikes/we-lwe-gap-audit.md`). Each is a fork patch; rerun the corpus, compare
      and health runners after each (UPSTREAM.md).
      - Single scenes: a compose layer with children of its own that another
        layer names in `dependencies` leaves its composite empty (no scene in the library; WE gives it the dependency's
        last draw too), and a dependency later in the scene's list than its reader is drawn before it (3509243656; WE's
        loader only marks it: check whether WE keeps the list's order); 2890767643's percentage text: its
        progress-bar script copies a text layer with `createLayer (thisScene.getLayer ('Style1'))`, which gives a plain
        object and no text (decode which of a WE layer's properties `JSON.stringify` sees, gap audit § createLayer with a
        colour). The scene health report's other degraded scenes (`docs/player/reports/scene-health.md`) are the
        scripts' own errors, which WE's V8 throws too: a script bound to `visible` writing `.x` (3219908811,
        3243449890), `event` / `scene` out of scope (3042492564, 3326873240), a mangled `AUDIO_RESOLUTION_16` (3163060610), `update` exported twice
        (3432999904), layers that aren't in the scene (2890767643, 2904908532).
      - World-space particle systems (system flags bit 0) take their object's scale and, as children, their own angles in
        ours; WE applies neither (measured with still sprites). Six library scenes scale one: 2815800031, 3174556087,
        3233141951, 3243449890, 3319542538, 3516106265. Measure first whether WE scales the distances an emitter spawns
        at (gap audit, "Random particles, shafts and text against WE").
      - The 0.5 s reference frames of parallax scenes (3233141951, 3219908811, 3363252053, 3354740764, 2951169110,
        3289734539): WE's pointer arrives late in the capture; nudge earlier, or take that frame from wallpiper.
      - Owner's call: WE's cursor ripple (3184155462) scales with the frame time, weak at WE's 240 fps on Windows and
        strong at Liascape's 15 fps default; offer WE's fps presets or a per-scene "match WE fps"?
      - Owner's call: WE moves a sprite sheet on by at most one frame per drawn frame, so 3363252053's fireworks (0.03 s a
        frame) loop 10 % slower than ours at 30 fps and at 45 % speed at 15. Follow WE, or keep the author's speed and
        skip frames as now? Five library scenes have such a sheet (gap audit, the same section).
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
