# Decisions

Choices that ruled out a tempting alternative, so nobody "fixes" them back. Format and when to add one:
`.claude/rules/writing-rules.md` § `docs/decisions.md`. The story behind each is in its commit (`git log -S`).

## Backend/API

### Draw the tray from a native helper's pixmaps, not Electron's Tray or an icon name — 2026-11-29
Electron's `Tray` keeps the 100+ MB main process alive with the window closed; `liascape-tray` (Rust, ksni) idles at
about 6 MB with no wakeups. It sends pixmaps only, no `IconName`: Quickshell's tray (DMS, noctalia) draws a named icon
from the theme without falling back to the pixmap, waybar falls back; pixmaps work in all three. `src/tray/src/menu.rs`,
`scripts/test-tray.sh`.

### Keep making previews after Liascape quits, in a detached worker — 2026-11-29
The owner wants the whole library ready the next time the app opens. `serve`'s stop hands the queue's rest to one detached
`previews-worker` at idle priority that exits when it is empty and stops when the app starts again; not stopping the work
with the app, nor keeping `serve` alive for it (its 3 s stop budget). `.claude/rules/backend/api.md` § Preview backfill,
`scripts/test-preview-backfill.sh` case 8.

### Run the agent window in a private compositor, not an output of the session's Hyprland — 2026-11-12
Removing an output always warps the cursor to another monitor's centre (`cursor:no_warps` doesn't stop it), and an output
that stays is a workspace the owner's keys can land on. `scripts/agent-window.sh` only reads Hyprland.

### Serve media from a second listener — 2026-11-12
Chromium's 6 connections per origin filled with slow media loads and API calls queued behind. Media gets the API's
port + 1 (`ApiSecurity.PickPorts`). Rejected: `localhost:<port>` (`[::1]` first, where another user could listen for the
token), HTTP/2 (needs TLS), a random port (races the first thumbnails). Matrix `browse:mediaPool`.

### Authenticate media URLs with `?token=`, not a cookie — 2026-11-11
`<img>`/`<video>` and the WebSocket can't send headers, so GET/HEAD may carry `?token=`; writes need the header. A cookie
is ambient: sent with any request another page triggers (CSRF). `Web/ApiSecurity.cs`.

### Admit the Vite dev origin only while the backend serves no UI — 2026-11-11
Only when `LIASCAPE_UI_DIR` is unset; Vite's `/__liascape/token` answers only `Sec-Fetch-Site: same-origin` and the served
HTML never holds the token. `app/ui/vite.config.ts`.

### Load the `SteamClientLibPath` setting's library, by design — 2026-11-11
A setting naming code to run is a code-execution path; it stays (users point it at their own Steam client), protected by
the API token like every write, not an allow-list.

### Report a missing dependency with a warning, never hide the control — 2026-10-28
Owner: "make missing libraries fail loudly". `/health/features` lists each silent degradation; the UI marks the rows,
which stay usable. `wl-copy` is left out: the UI copies with `navigator.clipboard`.

### Default the volume keys to the playing item's own volume — 2026-10-26
`VolumeKeyTarget=auto`: a new global pushed onto an overridden item snapped back on the next save. `PlayerHelper.AdjustVolume`.

### Reuse the last port across app launches — 2026-10-25
The UI's origin includes the port; a new one per launch reset every localStorage pref. `app/shell/main.js`.

### Forward CLI actions to the running backend — 2026-10-25
Run in a one-shot process, a switch happened behind the backend's back. Never fall back to running locally once the POST
was sent: a doubled next skips one, a doubled toggle undoes itself. The launcher's bash sends it (`/dev/tcp`, one request)
rather than a .NET process with a `/health` check first (~100 ms a press) or a native helper (one more binary in every
package). `scripts/liascape`, `Web/ActionForward.cs`.

### Monitor auto-mute per stream with a 10 ms parec latency — 2026-10-20
`@DEFAULT_MONITOR@` hears our own audio and oscillates; parec's default buffering held the first data ~2 s, 10 ms gets it
in ~65 ms. `Helpers/AudioMonitor.cs`.

## Steam & sources

### Merge Browse's sources into one grid that never moves a card you saw — 2026-12-24
Owner's call: one view, no source pills, nothing reordered under the eye. Not a block per source as it answers: a Refresh
would reshuffle it into turns, so an empty grid waits 300 ms for the others and a later source joins below what was seen.
Not one `/browse` per source (6–7 requests on 6 connections). `store/browseMerge.ts`, probe-filters `src:*`.

### Read Wallhaven's tags with the download, not while browsing — 2026-12-19
Wallhaven's search names no tags or uploader; asking each card's detail would spend its 45-calls-a-minute limit on
browsing. A card's sidebar shows what the search answered, the download asks for the detail and its item keeps the
tags. No sort menu and no tag filter for it in the UI either. `WallhavenSource`, scraper-selftest "wallhaven …".

### Pick a creator's or a scene's list in the filter column — 2026-11-27
Owner's call: Author / Presets of fields the sidebar's rows fill, not top-bar pills. Steam can't search authors, so a bare
word is never tried as a profile name (a request per typo). `Helpers/SteamAuthors.cs`, probe-steam `list:*`.

### Browse the Workshop over Steam's client protocol, anonymously — 2026-11-11
Scraping the browse page (30 a page, AND-only tags, a read per detail) trips Steam's per-IP limit and locks the user's
browser out too; `QueryFiles` gives 100 a page with tags and previews. One shared session: its logon costs more than a page.

### Gate every steamcommunity.com request app-wide — 2026-11-11
Owner's call: Steam must never block the user's IP, so no code path can burst on its own. `Helpers/SteamGate.cs`.

### AND Workshop features, OR genres, each switchable — 2026-11-11
Features stack on one item (Steam ANDs them); an item usually has one genre, so AND would find nothing. Owner asked for
an all/any switch on both. `WorkshopTags.Build`.

### Drop untagged items under any age filter — 2026-11-11
Owner: "a 'everyone' user encountering a untagged 'mature' is a tragedy". `WorkshopTags.Build`.

### Offer two Workshop download modes, the Steam page the last resort — 2026-11-26
`steamapp` (no login given to Liascape) and `subscribe`; what the mode can't do falls to the sign-in (when usable under
`steamapp`: the user gave that trust), then the Steam page, which needs no login and so never exceeds the trust chosen.
Replaced a third mode and "no mode uses another's way". `.claude/rules/backend/sources-steam.md`.

### Drive the Steam client through its own `steamclient.so` — 2026-11-11
`libsteam_api.so` is Valve's redistributable, not ours to ship. A short-lived child calls ISteamUGC by vtable slot.

### Hold the Steam app connection while the Liascape window is open — 2026-11-26
Connected, Steam shows "Playing Wallpaper Engine": a connection per download blinked it (a friends' popup each), one per
Browse visit blinked as the user moved tabs, and one for the backend's lifetime would show the user in-game all day and
pause Steam's downloads. `scripts/test-steam-app-hold.sh`.

### Queue the Steam pages the user must click, one at a time, advanced by Next — 2026-11-11
Steam shows one page, so N at once lost all but one. Steam's subscribed state is never read (it needs a client connection
the page route avoids). The one auto-advance (owner's ask): a subscribe entry whose files appear. `Web/SteamTodo.cs`.

### Report Workshop download phases, not a percent — 2026-11-11
Steam may reserve a file's full size before writing it, so a size-based percent sat empty for a minute.

### Open an unsubscribe page only for items in a Steam Workshop folder — 2026-11-11
An owned `workshop/<id>` copy (a one-off) is never a subscription. `WorkshopDownloader.UnsubscribeInSteamApp`.

### Offer a password sign-in beside the QR — 2026-11-11
The QR needs the Steam mobile app. Nothing retries a sign-in by itself: repeated attempts extend Steam's block.

### Keep Steam tokens in the system keyring, a 0600 file as fallback — 2026-11-11
Owner's call: settings.json is posted by the UI and read by every process. Keyring-only would break sign-in on bare
compositors; the file is as safe as Chromium's "basic" store. `Helpers/SecretStore.cs`.

### Show Favourites and In my library as sets in the filter column — 2026-11-21
Owner's call: favourites are a subset of the Workshop, so a three-way row in group Yours (from a cache, local search and
sorts), not a pill swapping Browse to Steam's favourites list (no search, two sorts). Probe-steam `yours:*`.

### Ask Steam for a whole library's details in one request; never cache "can't tell" as "none" — 2026-11-12
CM `GetDetails` takes 1000 ids (100–1000 all came back in ~600 ms; the web API's ~200 cap is a URL length). A failed check
stores nothing (WE's offline mode caches "none" for good). `Web/LibraryFactsOps.cs`.

### Keep the Workshop in Steam's own sort orders — 2026-06-02
Results arrive page by page in Steam's order; a client-side sort would reshuffle what infinite scroll loaded. Lists held
whole sort client-side.

## Library

### Leave a deleted wallpaper in the trash when another took its name — 2026-12-25
Undo doesn't bring it back as "wall (1)". Its saved playlists, hidden mark, recent list, sessions (each screen's too), playlist
bars, clips and the player's resume points name it by its path, and the new wallpaper has that same path: which of the two an entry
means can't be told, and the files are written by several processes, not in one step. A key of its own per item, apart from the
title, would lift this. `LibraryService.SameItem`, `scripts/test-item-actions.sh` § undo fails.

### Keep a still's own bytes, under a name apart from its thumbnail — 2026-12-19
A picture that becomes a wallpaper (an import, a link, a Browse download) lands as it came, `<key>.still.<ext>`
(`LibraryService.StillName`), never re-encoded to a `<key>.png`: a 4K JPEG turned into a PNG costs several times its size
on disk, and the player shows either. The `.still` part keeps it apart from the card's `<key>.jpg` thumbnail. Guard:
`scripts/test-item-actions.sh` § import, scraper-selftest "download: a still, as the library lists it".

### Copy a picked scene file into Liascape's own folder — 2026-11-30
A `scenetexture` pick (the sidebar's Browse; it replaced leaving file properties uneditable) is copied into
`scene-files/` and the override names the copy, not the user's file: `/media` previews only Liascape's folders, the
picture survives its original moving, and the core only reads a file Liascape checked. `file` / `directory` (web
wallpapers' only) and `usershortcut` (a Windows app) stay listed with a reason. `.claude/rules/backend/library.md`
§ Scene properties.

### Play a preset as its own item over its base scene's folder — 2026-11-20
Copying the scene into each preset costs hundreds of MB each, goes stale when the base updates and fights the overrides.
`.claude/rules/backend/library.md` § Presets.

### Name failed imports in the error modal until it's closed — 2026-12-27
An import runs on after its dialog, its page and even the window are gone, and a line that leaves after 8 s (`tell`) is
missed. The backend keeps each failure until a user closed the modal on any page, so a page opened later still tells it and
one closed elsewhere never comes back; not an event alone (lost with no page open), not a list of its own in Settings.
`src/backend/Web/ImportFailures.cs`, probe-import `import:failed:later`.

### Remove only the link when a watched folder's file goes — 2026-11-18
A copy stays as the user's own; nothing leaves while the folder is missing or empty (an unmounted drive).

### Normalize video loudness with one fixed gain capped by the true peak — 2026-11-11
`g = min(target − I, −1 − TP)`: a quiet item with big peaks plays under the target, no limiter (the owner checked the worst
by ear). ffmpeg's `loudnorm` at playback falls back to dynamic mode for a third of videos and pumps.

### Set scene normalization once per play — 2026-11-06
Owner decision: gain moving mid-play is audible, so a playing scene keeps its gain until its first 60 s window lands, then
once more at most. `.claude/rules/backend/player-adapter.md` § Scenes and loudness.

## Settings & state

### The most recent action wins: a screen made own, All brings every screen back — 2026-11-17
Apply or Play on a screen makes it own and leaves the others alone; Apply or Play on All makes every screen follow All
again, ending their own wallpapers, with no undo. Keeping each screen's own choice under an All apply would make "All"
mean "the screens that happen to follow" and hide what plays where. `Web/ScreenOps.cs` `ApplyOn`; adapter IT §
"screens: apply on a screen (most recent wins)".

### Give a screen its own sound and speed only with its own wallpaper — 2026-12-25
Screens following All show one decoded source, which keeps them in sync at about one screen's cost, so a follower's
volume, mute, speed and frame rate cap are All's; its own would need a second, drifting decoder. Fit and scene
frame rate are per screen. `ScreenOps.Patch` answers 400, the popover's rows rest and say why. Probe-screens `screens:pop:follower`.

### Order card previews in two lists, not toggles — 2026-11-15
"On hover" / "Not hovered" each order video / GIF / still; three toggles couldn't say every order. Matrix `appear:previewOrder`.

### Use four settings levels, Standard by default, and never reset a hidden value — 2026-11-06
Owner's final call: Basic · Standard · Advanced · Expert. A hidden changed value gets the "tucked away" note; a bulk reset
also reset deliberate choices. `src/settingsLevel.ts`.

### Fold "Resume from last" into the playlist start setting — 2026-11-01
A single wallpaper always comes back at its position; a playlist follows "When the playlist starts again".

### Use one interval field: "Switch every" or "Minimum play time" — 2026-10-28
Advance-on-end off: a timer; on: the same value is the minimum and `MaxPlaySeconds` the maximum.
`.claude/rules/backend/player-adapter.md` § Rotation.

## UI

### Check the look toggles once for the app, nightly, with no contrast sweep — 2026-11-30
Theme colours by the lint (`app/ui/lint/colours.mjs`), glow off by state kind and motion off by one judge over every cell
(probe-look, `app/shell/motion-off-judge.js`), not a cell per element; the last two only nightly, a failure a fix item
for the morning. No contrast sweep: see-through chrome makes some wallpaper unreadable behind text by design.

### Open the quick switcher as its own small layer-shell client — 2026-11-30
`liascape switcher` is a native Wayland client built with the player (`liascape-switcher`: its EGL and libmpv), asking
the CLI for its list. A second Electron window measured 541 ms to its first frame cold and 310–355 ms warm, and has no
layer-shell (no overlay over full-screen windows, no exclusive keyboard); drawing it inside the player would add text,
keyboard and image decoding to its loop and take the wallpaper down with a switcher crash. The native one shows its
carousel about 210 ms after the key (a private headless Sway; ~150 ms of it the CLI's list, with the window's start
beside it). `.claude/rules/player/switcher.md`, `scripts/test-switcher.sh` § drive.

### Hold the window's opening for a slow backend, up to 15 s — 2026-11-30
The logo waits for the first library read as a loading screen (its ring repeating) and turns into the cards, replacing
a 1.2 s cap that lifted onto a blank Library. Past `BACKEND_DOWN_MS` (`app/ui/src/store/index.ts`) the backend counts as
down: the logo lifts onto the Library's error with Retry. Probe-intro intro:wait:*, intro:failed, intro:dead.

### One sidebar for an item, the same on both tabs — 2026-11-27
Two copies drifted: `components/ItemSide.tsx` serves both tabs. Right-click opens it, so a card menu at the pointer
collides (tried, reverted): Hide and Unsubscribe are its actions. Hide only hides, per grid. Probe-hidden `same:*`.

### Teach in place, never with a step-by-step tour — 2026-11-26
A welcome in the empty Library, one dismissible tip per non-obvious thing where it is met. `--probe probe-firstrun.js`.

### Let input pass through the window's opening, never end it — 2026-11-26
Input already works through it at full speed, so a skip would only cut the library's arrival short. Probe-intro
intro:click, intro:key, intro:scroll.

### A lone video always loops — 2026-11-14
No "Loop videos" switch: play-once-and-freeze is too niche for a setting that freezes every video.

### Left click does the tab's main action, right click opens the item sidebar — 2026-11-14
A click applies in the Library and opens the item in Browse; right-click opens the sidebar everywhere, applying nothing; no
item menus. `.claude/rules/ui/design.md` § Interaction rules.

### Fade, never move, with motion off — 2026-11-12
Motion off serves people sensitive to motion and people saving its cost: an opacity fade moves nothing and runs on the
compositor, while an instant change makes panels pop. `.claude/rules/ui/design.md` § Motion off.

### Let a hidden gif preview keep its own clock; hold its frame only as a video — 2026-11-18
Holding a gif's frame needs our own decoder (40 gifs: twice the renderer CPU, ~400 MB); only "Play GIF previews as videos"
holds it. Matrix `appear:gifResume`, `appear:gifVideo`.

### Play every on-screen video preview, each as a small clip — 2026-11-18
The wallpaper's file holds a connection. Owner's terms: no storage options; one clip per item, sized to its box, on the one
preview worker and line. `scripts/test-clip-sweep.sh`, matrix `clip:*`.

### Keep the Library page mounted across tab switches; don't virtualise the grid — 2026-11-12
`content-visibility` already skips off-screen cards; the cost was the rebuild, and windowing breaks keyboard reveal, box
selection, locate-playing and probes. Probe-layout `tabs:keep`, `perf:tabs`.

### Make the UI itself a work of art — 2026-11-12
Every control designed, not defaulted; "correct and consistent" is the floor, within the toggles and the frame budget.
`.claude/rules/ui/design.md`.

### Show tooltips only for what can't be seen — 2026-11-11
Owner: "not everything needs a tooltip". `.claude/rules/ui/design.md` § Interaction rules.

### Show focus rings only while tabbing — 2026-11-11
Owner: no outlines on clicks. Chromium rings a clicked button after any key; `.kbd-nav` limits it to Tab. `hooks/focusRing.ts`.

### Make the sidebar's picture the Play control — 2026-11-11
The Play row was "redundant clutter": the picture is the button, a playing item gets a green frame.

### Open previews on the gif or still, never the video, and remember the pick per sidebar — 2026-11-11
Owner: "dont force mp4 when the preview is a still image". Browse items rarely have a video, so the pick isn't shared.

### Loop trailers on the player's "ended", not YouTube's `loop=1` — 2026-11-11
YouTube's loop restarted early. `components/YouTubeEmbed.tsx`.

### Filter the Library and the local Wallpaper Engine folder in the page — 2026-11-12
Owner's call: the Workshop's column, matched in the page against saved tags, else project.json. Each list keeps its own
filter (a shared one empties a local list); not a backend filter (a request per click is slower). Probe-filters `lib:*`.

### Filter the Workshop in a column of three-way switches — 2026-11-11
Owner's pick over dropdowns and chips; clicking a name only includes, so hiding is deliberate. On the right, one panel at
a time with the item sidebar (left column, pill, edge handle rejected). Probe-filters `split:*`, `panel:*`.

### Keep the playlist bar's items 112 px tall at every Thumbnail shape; the dock aims at a fixed rise — 2026-11-12
A fixed width made widescreen items too small and the bar's height move; a 1.16× magnify needed a header gap the owner
found too big. `hooks/useDockLift.ts`; probe-plbar `bar:shape`.

### Bounce the playlist bar's dock only when entering, stopping or leaving — 2026-11-11
A bounce on every item during a sweep stutters. Probe-plbar `bar:bounce`.

### Travel to the playing wallpaper once per session, spotlit in the playing green — 2026-11-10
Never again that session, so a later switch never moves the user's scroll; green is what the playing item already pulses.

### Replace the card settings and preview modals with an item sidebar — 2026-11-10
Owner asked for a Wallpaper Engine-style sidebar. `.claude/rules/ui/design.md` § Item sidebar.

### Default NVIDIA to hardware GL through ANGLE on EGL — 2026-10-28
SwiftShader cost CPU every frame; native Wayland wants Vulkan and XWayland crashed the GPU process. `LIASCAPE_SOFTGL=1`
brings SwiftShader back. `app/shell/main.js`.

### Let numeric fields be emptied while focused — 2026-10-28
Owner: empty the field freely; snap to the minimum only on focus out. `components/NumInput.tsx`.

### Use the app's own dropdown, never a native `<select>` — 2026-06-24
Native selects can't be themed, made translucent or smooth-scrolled on Chromium/Linux.

### Never blur behind panels (`backdrop-filter`) — 2026-06-24
Its paint cost, and the owner's request; translucency is `--tr` / `--tr-strong`.

## Player (`liascape-player`)

### Override pw_thread_loop_stop to wake a racing loop — 2026-12-15
libpipewire's stop can hang for good on a loop whose thread is just starting (`loop_queue_invoke` reads the loop's thread
without its lock and runs `do_stop` inline while that thread sleeps in its poll), and mpv's PipeWire output starts and
stops one on every reload while PipeWire is down, freezing the core. The player exports its own `pw_thread_loop_stop`
(`src/player/src/mpv/pw_loop_stop.rs`), which calls the real stop while a helper wakes the loop until it returns. Patching or
pinning libpipewire fixes only the Nix builds (the AUR and AppImage use the system's), an mpv change has to wait for a release,
and a watchdog or killing the core can't free one stuck in a join (its destroy blocks too) and leaks a thread every time.
Once upstream fixes the race the wake is a no-op. Guards: `mpv::pw_loop_stop::tests::a_thread_loop_stopped_as_it_starts_never_hangs`,
`tests/api.rs::i7_bus_reconnects_after_pipewire_restart` (fails when libmpv doesn't use the override).

### Fill the shader caches with a hidden build ahead of a scene's first apply, not program binaries — 2026-12-06
A scene's first-ever load compiles everything (WE's text passes, glslang + SPIRV-Cross, the driver), 200–370 ms more
than a warm one; the player builds the rotation's scenes ahead in a `--prewarm` worker that exits after the first
frame, so both caches hold the work. Ruled out: `glProgramBinary` (no binary before the first compile, NVIDIA's disk
cache already keeps one per program) and parallel links in the core (a fork-wide change that still pays at the
apply). `src/player/src/worker/prewarm.rs`, `tests/api.rs::prewarm_builds_scenes_ahead_and_yields_to_an_apply`.

### Switch to the playlist's next item that fits, else show a still, when video memory stays low — 2026-12-05
`player.vram_low_mode` `switch` picks the stand-in itself, with no setting of its own: a rotating playlist goes on to
its next item whose known need (a scene's measured VRAM, else an estimate by kind) fits; a single wallpaper, a kept
item or a playlist where nothing fits shows the held item's last frame, memory freed, as `stop` does. Ruled out: a
user-picked stand-in (one more setting to explain, and a fixed picture or video may not fit either) and coming back to
the skipped item once memory allows (a rotation simply reaches it again in turn). `src/player/src/runtime.rs`
`vram_switch`, `tests/program.rs::low_vram_switch_goes_to_the_next_item_that_fits`.

### Loop a video as a list of its own passes measured from its tail, not with `loop-file` — 2026-11-29
`loop-file` seeks only once the picture is over: one or two graph quanta of silence per wrap. Ruled out: a libmpv
patch that decodes across the seek (other distributions' libmpv wouldn't carry it); an EDL of header durations (the
picture drifts by their error every wrap); filling every pass's missing sound (sub-2 ms gaps add up into holes);
`advanced_editlist=0` for every file (it moves a file with real edits); ending a loop turned off in a pass's last half
second with that pass (its next head, already queued, plays after the last frame: `extra_passes`).
`.claude/rules/player/sources.md` § Looping.

### Skip only non-reference frames at a fast speed, only once mpv falls behind — 2026-11-26
Measured at 2× on a 4K120 clip: `framedrop=decoder+vo` gave 42 uneven frames/s, `framedrop=no` drifted from the audio,
`bidir` breaks P-frames; a speed or frame-rate threshold alone would halve clips the decoder handles.

### Make liascape-player the only engine, no fallback — 2026-11-22
Owner: "even with issues, it's better than the previous engine". A missing binary is an error with its reason; a
regression is a bug to fix. `scripts/test-player-binary.sh`.

### Keep the pointer's arrival jump, not WE's first-frame corner stroke — 2026-11-20
Owner: WE's stroke from 0,0 is a quirk. `scene_fps_quirks.py` cancels it with a parked pointer.

### Decode scene video textures with FFmpeg, not mpv — 2026-11-20
Owner's call over an mpv patch only the flake could ship: FFmpeg's `primary_ctx` gives one CUDA context on every install.

### Scene fonts come from fontconfig, not a Windows install — 2026-11-18
Owner's call: Microsoft's fonts pass on only inside their installers, so nothing ships or reads them from a Windows partition.

### Keep a spare scene worker while scenes play or are in the rotation — 2026-11-18
Owner's call: ~60 MiB PSS is worth 65–135 ms off each scene apply; video-only users pay nothing.

### Run one scene worker per scene source, not per output — ~2026-10-27
Owner's call: half the GPU time and VRAM, the animation in sync across monitors; per-output rate is a present gate.

### Default `scene_fps` to WE's own `fps` (15), not capped by the refresh rate — 2026-10-27
Owner's call, from WE's frame limiter: scenes run at their author's rate, not the monitor's.

### A scene's minimum play time beats its maximum — ~2026-11
Owner's call: a maximum below the minimum is raised to it on save, never refused.

### Count a GPU context loss as a crash restart, through the same budget — 2026-10-28
The protocol carries no reset kind, so a separate allowance could loop forever.

### Spawn scene workers on the loop with `posix_spawn` — 2026-10-27
A spawn thread makes the pid late for every kill and reap path; never `fork` (the player's memory is never copied).

### Lower only the scene worker's GL context priority, never a load's CPU priority — ~2026-10-27
`High` on the compositor's contexts did nothing measurable; `nice` / `SCHED_IDLE` stretched a load 10× under contention.

### Default `__NV_DISABLE_EXPLICIT_SYNC=1` and drain libwayland's default queue every iteration — 2026-10-25
egl-wayland2 ≤ 1.0.2 leaks one `wl_closure` per present otherwise (loop p99 ≈ 1.6 ms). `src/player/src/wl.rs`.

### Decode loop-rendered sources in copy modes only — 2026-10-25
mpv's own interop and `auto` order cost 65–320 ms per switch on the loop; zero-copy only on render-worker lanes.

### Fix glibc's mmap threshold at 128 KiB and trim after each reaper batch — 2026-10-25
Freed decoder buffers pinned RSS. `M_ARENA_MAX` was rejected: nothing measurable, more lock contention.

### Keep the animator tick timer running while every output is idle — ~2026-10-25
About 23 µs a tick; stopping it means every start, phase, step and stop path re-arming it, and a missed one freezes an animation.

## Build & distribution

### List Only Added In A First Release's Changelog — 2026-12-24
Owner's call: 0.1.0's changelog lists only `Added:` lines; Changed, Fixed and Removed start at 0.1.1. Ruled out: listing
the fixes to things no user ever had, which read as a record of the build, not of the product. Enforced by the first-release
mode of `scripts/changelog.sh`, guarded by `scripts/test-changelog.sh`.

### Run the tests' private PipeWire with upstream's async-link fix until nixpkgs ships 1.6.12 — 2026-12-16
PipeWire before 1.6.12 replays an async link's unread quantum when its producer reactivates (issue #5564, upstream
8b8a9b2c), so the measured path-change test counted holes that weren't the player's. Only the tests' daemon gets the
patch (flake `test-pipewire`, `scripts/test-player.sh`), never the dev shell, a package or a user's PipeWire; not loosening
the test's count. The override drops itself at nixpkgs' 1.6.12; delete it then. `docs/player/modules/audio-bus.md`.

### Spend minutes, not hours, verifying a day landing — 2026-12-18
Owner's call: day landings took hours while the nightly run gates main anyway. A day landing is the builds, lint,
check-rules, one CodeRabbit pass and at most ~10 minutes of the directly changed cells, the rest named and left to the
nightly. Ruled out: every changed probe whole by day, which held the landing queue for hours and moved main no sooner
(`scripts/land-agent.sh` § the UI cells, `scripts/test-land-agent.sh` § 5h).

### Ask for PipeWire 1.0.5 instead of reading an older one's time another way — 2026-12-01
The audio bus places every captured sample by its buffer's `time`, which PipeWire has since 1.0.5; the AppImage's libmpv
needs 0.3.50 on top. Falling back to the time of reading on an older one is a few lines, but it gives up the placement the bus's
sync and gap-free captures rest on, only for Debian 12 and still not Ubuntu 22.04, and no test hears it. The README and the release
notes say 1.0.5 (`.claude/rules/build-and-packaging.md` § The AppImage, `scripts/test-appimage.sh`).

### Make the user command a shell launcher, not the C# binary — 2026-10-28
The GUI and `liascape ctl` need neither .NET's startup nor its runtime; one script serves install.sh, the AppImage and the
flake. `scripts/liascape`.
