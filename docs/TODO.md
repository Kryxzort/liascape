# liascape — TODO

Running list of things found while working that aren't done yet. Newest context first within each section.
Delete an item in the commit that does it (the commit message is the record). Product work only — the repo is public;
one person's own reminders go in their gitignored `CLAUDE.local.md` / `docs/NIGHT-NOTES.md`. Design of the player: `docs/player/architecture.md`.

## Queued (in order — the next thing to pick up)
### 0.1.0 (the release's work, before everything below)

63. [ ] (first-release blocker) Read The Library Index Entry By Entry: an `index.json` that isn't valid JSON (or has an
       entry with a field of the wrong type) must not lose the whole library; skip only the bad entry, log its key and
       field, and keep its bytes on every later write.

53. [ ] The UI matrix spreads a probe's cells over parallel stacks by name (`app/shell/cell-filter.js`), which holds
       only where no cell builds on an earlier one. A static read found probe-intro, -libops and -layout's dependent
       cells (now set up on their own); two probes are left unsure: probe-sidebar (its `place:lib:*` cells' set-up)
       and probe-steam (cells that set up through shared helpers, e.g. `side:oneOff:modes`, `browse:warm`,
       `browse:recent`). Run each of their cells alone in a nightly (`--only '<cell>'`), and give one that fails alone
       but passes after its neighbours its own set-up, or the probe `// shards: one stack`.
54. [ ] (owner) The quick switcher (`liascape switcher`), as used from a keybind on the desktop:
       - Typing through an input method (Japanese, Chinese, Korean) reaches the grid's search box too once that work
         lands: its commits through `App::typed`, its candidate window at the box wherever it is drawn.
64. [ ] (owner) The quick switcher's grid looks and moves like the Library (`src/player/src/bin/liascape-switcher/`):
       - Stills: the grid's look low quality. Pick the source and size from the card's pixel size × the output's scale,
         from the Library's best still, never a small preview.
       - Motion: moving between cards feels motionless. The picked card's highlight and scale glide (the carousel's
         `--spring-soft`), and the card moved to comes alive as a Library card does on hover; still under no-motion.
       - Edge: the grid stops short of the screen's bottom. Let the last row clip past the edge, so more below shows,
         and scroll smoothly into it.
       - Parity: whatever the Library animates (hover lift, glow, rise) the switcher animates too, behind the same
         toggles (motion, glow).
       - Background: a Settings choice of blur (its strength), dimmed transparency (its amount) or the playing
         wallpaper itself, applied live; the default is today's blur.
       Measure the open time and frame times before and after in `scripts/test-switcher.sh`; the open time stays
       within its current budget.
60. [ ] The review's minor findings on the quick switcher grid, the test homes in RAM and the quiet-disk gate (each
       checked, none blocking; fix the real ones test-first, say why for the rest):
       - Switcher (`src/player/src/bin/liascape-switcher/`): a still that arrives after the grid settles fades in only on
         the next input (`app.rs`, no frame asked); the search box is hit-tested at the strip's place during its fade
         (`app.rs` `click`); a reversed grid fade restarts near full opacity; on a short surface (1920×300) no first-row
         card takes a click (`layout.rs`); stills are prefetched for a row past the visible ones; the six-titles-a-frame
         budget misses re-rasterized titles and spins when fonts fail (`app/grid.rs`); switching playlists drops the
         selected card when both hold it (`model.rs`); a still arriving after `make_current` fails is still uploaded.
       - Switcher backend: a saved playlist whose selected card is unplayable (others playable) is saved before
         `PlayFrom` refuses it, so a running rotation's history resets (`AppOps.PlayNamedPlaylist`); the list and its
         current item come from two playback reads, so a rotation step between them marks the wrong one playing
         (`SwitcherOps`). `scripts/test-switcher.sh`'s fast-scroll open walks the old five-item bar, not the 40 fixtures.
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
57. [ ] The other popLayout lists (the Steam to-do panel's rows, the scene properties editor) sit in the app's layout group
       like the watched-folder rows do (they are out of the group now): a row's unmount dirties every layout node, which
       measures the page with the row still in it and glides again from there. Check whether a row that leaves lets
       another row or button of those lists glide twice, with a second row left in the list, and give them the same fix.
62. [ ] **More wallpaper sources** (owner: support all of them). Every source is one `IBrowseSource`
       (`src/backend/Services/IBrowseSource.cs`, listed in `BrowseSources.All`); a website is a `WebSource` in
       `src/backend/Scrapers/`; Settings' Browse sources switch each one (`AppSettings.SourcesOn`, a keyed source starts
       off through `IBrowseSource.OnByDefault`; Wallhaven, `src/backend/Scrapers/WallhavenSource.cs`, is the API-read
       example). Left, in this order:
       1. A Wallhaven page imported from its link lands with no card picture in the Library: a link brings no
          thumbnail address and a still's download makes none (`src/backend/Helpers/DownloadHelper.cs`, a Browse card
          brings Wallhaven's large thumbnail). Make the card picture from the picture itself, as a file import does.
       2. Pexels Videos (the user's own free key, never one in the repo; its "Photos provided by Pexels" link required).
          Skipped as redundant: Pixabay, Unsplash, Wallpaper Waifu, MyLiveWallpapers (a ring of look-alike clone
          domains), Alpha Coders, Coverr.
       3. Compare the three scraped sites' top 100 for duplicates and drop one that adds little.
       4. UI (owner's idea): ONE Browse view, no source pills — a Sources section heads the filter column (a checkbox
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
       - The main thread: 410 stalls ≥ 50 ms (48 s, worst 463 ms) in the owner's 170 min. The bench's Browse run (Vite
         dev, its own evaluations 0.08–0.2 s: `mainThreadMs.benchEval`): the next page's scroll
         (`scrollFrameMs`) has p95 frame gaps of 32–42 ms at 144 Hz (150–200 frames missed) and 130–200 ms on the
         typical profile (300–700 missed), 56–81 tasks over budget a run at 144 Hz; Layerize and commit 0.7–1.0 s,
         script 0.9–1.2 s (React's renders among it), the IntersectionObservers 0.26–0.38 s. Cut the next largest,
         three runs a side.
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
       512 MiB now); (3) the phase timers back as a fork patch; (4) QUESTION for the owner: one program per distinct
       pair and parallel links in the fork, for a scene applied before its prewarm (NVIDIA's part of a first-ever load
       is 98–210 ms). QUESTION for the owner: the library pass stops at 100 scenes because NVIDIA's shader disk cache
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

43. [ ] A scene prewarmed for the first time is judged by an estimate from its package (its textures' decoded sizes
       and the like), not a flat 1 GiB guess, so a 3.6 GB scene is never prewarmed beside a heavy one on a guess. Today
       a scene's need is the most its worker was measured at once it played, else the low-VRAM guard's 1024 MiB guess
       for a scene (`Runtime::prewarm_vram`, `VRAM_SCENE_GUESS_MIB`); `switch` mode judges unplayed scenes by the same
       guess and would use the estimate too.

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
       - Gap row G17's last part: a camera object's own camera path (`path`, `queuemode`) isn't read; every library
         scene's file is `{"paths": []}`, so it needs a Workshop scene with a real one.
       - Scenes with a video texture crash WE under Proton (`docs/player/spikes/we-proton.md` § Findings for the
         renderer: Proton's Media Foundation), so 13 library scenes have no WE frames, among them 3243449890 and
         3326873240, whose default album covers would show gap row G34's instance pictures in WE. Try Windows' own
         Media Foundation DLLs in the capture's private prefix, then capture and compare those scenes.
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
66. [ ] (owner) A Bocchi the Rock scene is broken. The library has ten Workshop scenes of that name or series (two titled
       just "Bocchi the Rock": 2906499523 and 3371313623); which one and what looks wrong isn't said. Check each in a
       private headless player against what its package asks for (crash marks, `scene-check`, its first frames), find
       the broken one or ones, fix the cause in the player or the LWE fork, and ask the owner which one they meant if
       none fails.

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

## On a real desktop session (not hermetic)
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
- [ ] A library `index.json` the backend can't read for another reason than its content (a read error from the disk,
      a file it isn't allowed to read) still counts as empty for a write (`LibraryStore.LoadForWrite`'s last catch), so
      the next change of that source (a volume change, the background facts pass) replaces it with only that change's
      entry. Refuse the write instead, as for an index that isn't JSON, and say so in the log and in feature health;
      the hermetic suites run as namespace root, where a permission can't stop a read, so the guard needs another way
      to make the read fail.
- [ ] Trashing an item that has no library index entry yet (one that arrived moments ago, before the background facts
      pass gave it one) moves its folder into the trash without a saved entry (`LibraryService.TrashOne`), and Undo
      (`RestoreAll`) only brings back folders a saved entry names: the item, and an imported copy's files, are gone
      for good. Save an entry with no details for it so Undo brings the folder back, with a guard in
      `scripts/test-library-facts.sh` § 8 (trash it before the pass, Undo, the folder is back).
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
- [ ] The top bar's height jumps in a window narrower than 761 px when its status gains or loses words: the bar wraps in
      fixed rows (`index.css` `.topbar` `--row`) and an empty status is hidden, so the status adds or removes a whole row
      at once. Animate that row in and out (the bar's height morphing on the soft spring; `no-motion` = a fade), and
      pin it in probe-logo `logo:topbar:*`.
- [ ] The quick switcher on KDE Plasma dims the desktop behind but can't blur it: KWin has no wlr-screencopy. Copy it
      through KWin's own screenshot interface (`org.kde.KWin.ScreenShot2`, which asks for the app's desktop entry to
      name it) or the screenshot portal, then blur it as on wlroots (`src/player/src/bin/liascape-switcher/wl.rs`).
- [ ] The quick switcher's search takes keys through xkbcommon (dead keys and compose work) but no input method, so a
      Japanese or Chinese title can't be typed: add `zwp_text_input_v3` (the compositor's IME) to it.
- [ ] `scripts/test-switcher.sh` § pick fails "the library isn't under /tmp: the relative path proves nothing" on every
      run: its temp root is in `/dev/shm` now (`scripts/test-tmp.sh`), so the check that a relative path sent to
      `/switcher/pick` is refused never runs. Name a real wallpaper relative to the folder `serve` runs in instead.
- [ ] The Library's scroll still misses frames on a slower PC: a fast wheel glide now holds the cards still
      (`app/ui/src/components/fastScroll.ts`: no preview mounts or drops, no hover, the on-screen watchers paused), which
      cut Chromium's full re-layout of the ~200 compositor layers (Layerize) from ~300 to ~125 per `libscroll` glide
      (p95 at 147 Hz 17–21 → 10.4 ms). `--profile typical` still takes ~28 ms a frame at the median and ~95 ms at p95
      against 16.7 ms, with ~90–100 Layerizes over 3 ms per glide. What is left in a fast glide: cards entering
      content-visibility range (each a new paint chunk: a full Layerize, ~2–6 per quarter second), the
      content-visibility observer's intersections each frame, and the hover's own cost once the glide slows.
- [ ] Hovering a Library or Browse card lays out every compositor layer again on each frame of its glow's fade: `.card`
      transitions `box-shadow` (a blur radius growing, against `.claude/rules/ui/design.md` § Performance), which changes
      the card's painted bounds every frame (~29 full Layerizes per hover at 144 Hz, 3–8 ms each with previews playing).
      Fade a static glow on opacity instead, with the same look.
- [ ] A touchpad's scroll (native, not the wheel glide) still mounts and drops preview videos as cards pass, and
      hovers them: hold the cards still while it scrolls fast too (`fastScroll.ts` reads only the glide's own speed; a
      native scroll needs a speed measured without a layout read in its scroll event).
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
- [ ] Text that changes in place still pops in most places, against design.md's "content changes slide or cross-fade …
      numbers and bars ease". Built: `components/SwapText.tsx` (a line keyed on what it says: the old words leave, the
      new rise in, the width morphs on the soft spring; `no-motion` = a cross-fade) and `components/EaseNumber.tsx` (a step
      of one rolls, a jump counts through its numbers; `no-motion` = a cross-fade / its end), used by the playlist bar's
      count, Settings' Volume hint and the sidebar's Subscribe / Unsubscribe labels ("Subscribing…", "Unsubscribing…")
      (probe-plbar `text:count:*`, probe-settings `text:swap:*`, probe-steam `side:resub[Off]`, `steam:sub:workshop`). The
      status line, the now-playing line and an item switch's sidebar facts already cross-fade or slide. Left to convert, one
      probe cell per area: the Browse selection toolbar ("N selected", "Download N" / "Subscribe N"), the sidebar's
      "applies to N selected" note and a Workshop item's favourite count, the sidebar's download line ("Downloading 42%"
      and its step words; a progress number eases between ticks rather than rolling), the top bar's "4 / 6" operation
      count (steps many times a second: ease it, never roll each step), the watched folders' "N wallpapers, M left out"
      line, the Hide / Unhide tile's label and a long hint that changes with a pick (wrapped text, which SwapText's
      one-line box doesn't carry yet). Never text being typed or selected, nor a
      number the user's hand drags (that one follows it).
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
- [ ] Three of the LWE core's own scene tests fail on the pinned core (`bash scripts/lwe.sh test`, seen on bd9bce0 and
      on 1ad66b8): `shadow_occludes_a_lit_point` (a spot light's occluder casts no shadow: the centre reads 255),
      `volumetric_lights_glow` (a point light's volume doesn't glow white at its centre) and `animation_layer_api` (a
      layer's animation API leaves its square off x 6..9; its `thisObject` and `ended` checks fail first). Find the
      cause: a core regression, or the tests' expectations against this machine's driver.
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
      (`scripts/when-quiet.sh`'s header) the skipping and the pacing held, only the VO drop bound failed. The nightly full
      suite watches for it; investigate the next sighting from that run's log (what else ran, which frame was held).
- [ ] A killed scene worker's restart is spawned on the player's loop and lengthens that tick by about 1-1.5 ms
      (`tests/api.rs::crash_never_touches_other_outputs`, measured with and without the kill: median longest tick 3.4
      against 2.2 ms beside 8 memory-bandwidth threads), so under memory load the kill pushed the loop past its 5 ms
      bound in 5 of 45 runs (5.1-15.5 ms) and never without it. Spawn the restart off the loop.
- [ ] Desktop pointer on Sway and other compositors: only Hyprland gives a global cursor (`signal/cursor.rs`; Sway's
      IPC has none), so elsewhere a scene sees only the pointer over its own surface.

## Backend structure
- [ ] One source of truth for the player's command API, the rest: build the parts still only declared in
      `src/player/src/api/schema.rs` from their structs where they are made, so a rename on the player's side changes
      the schema (and fails `scripts/test-player-api-schema.sh`) too: the events the backend subscribes to other than `transition.*` (`source.broken`, `source.rejected`,
      `scene.*`, `vram.*`, `program.*`), `hello`/`state`'s `vram_hold`, `vram_switch`, `health.vram` and
      `scene_renderer_missing`, the outbox entries, `logs`' records, the `snapshot` probe and `scene-check`'s line.
      Same idea later for the UI's `api/client.ts` against the backend's web API.
- [ ] The adapter-vs-schema check (`scripts/check-player-api-schema.py`) resolves a field to the shape that produces it:
      a read of `p` from `state.programs[]` is checked against `ProgramStatus` (a rename of `path` there is missed while
      another shape still has a `path`), and a compared string (`Str(p, "phase") is "scheduled"`) against that shape's
      own enum, not the union of every `phase`. Needs the variable's origin tracked through `foreach` / `Select` loops.
- [ ] HTTP(S) proxy support for the shared client, if a user asks: today `HttpClientProvider.Client` ignores
      `HTTP(S)_PROXY` (`UseProxy = false`) because a local proxy fails the public-address check (the connect would
      name the proxy's address, not the site's).

## Older backlog
- [ ] The tray's menu with the app closed misses a pause or resume made in the player until a click or a menu open: it
      follows only the player's wallpaper events, because `player.paused` also fires on a cover-hold (a window over the
      wallpaper), which would read the CLI each time a window covers it. Tell a user's pause apart from a cover-hold (the
      event's reason, or a topic of its own) and follow the user's. Guard: `scripts/test-tray.sh` (a player-side pause
      moves the menu; a cover-hold makes no read).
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
- [ ] The VRAM rules on Intel are untested on real hardware: an Arc card on xe and on i915 (the memory-region query,
      and on i915 the used estimate summed from every DRM client), and an integrated GPU reporting no total.
- [ ] An integrated Intel GPU has no per-scene memory limit: its graphics memory is system RAM, which the VRAM limit
      doesn't count; decide whether "Video memory cap" should cap a scene's shared memory there.
- [ ] The item sidebar's open still has long main frames: `node scripts/bench-live-ui.mjs sidebar` gives overBudget
      ~72–118 / over2Frames ~17–26 now (the glide's groups start and end together), and `--profile typical` didn't move
      (~63–69 / ~46–54 before and after). Left: every main frame during the
      open re-layerizes the whole page, ~2–6 ms of it from the grid's playing preview `<video>`s; frames still come on
      every refresh while the panel's own content loads (the "Loading comments…" spinner rotates an `<svg>`, React's
      work, `gridKeys.ts` keepCardInView's 12 rAF steps); the panel's animated style re-lays it out each frame for its
      `anchor()` top ("Layout: Anchor positioning"); and the cards' hover box-shadow transitions as they pass under a
      resting pointer run on the main thread. Cut what keeps the frames coming, then make each one cheaper.
- [ ] Run alone, probe-sidebar `side:open:glide` fails: the first open after the page loads glides only the clicked card
      ("1 cards changed place — proved nothing"); a second open glides them all. Find whether the first open in the app
      really skips the grid's glide, fix it, and let the cell pass alone.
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

