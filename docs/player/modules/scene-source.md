# The `scene` source kind

Covers `src/player/src/sources/scene.rs` (`SceneSource`), scene handling in `sources/host.rs`, `scene/assets.rs`,
`scene/pointer.rs`, `signal/cursor.rs`, `signal/cursor_session.rs` and the visualiser half of `audio/sysmon.rs`. Rules:
`.claude/rules/player/scenes.md` § The `scene` source kind, § Transitions with scenes. Process side:
[scene-worker.md](scene-worker.md); crash handling: [scene-crash-policy.md](scene-crash-policy.md).

A scene is a graph `Source` like any other (`create {kind: source, props: {kind: scene, path: <item folder>, …}}`):
the transition recipe, aliases, snapshot and adapter stay kind-agnostic; only places that meant "can be heard" or
"never ends" learned about scenes (`onset::kind_has_audio`, `never_ends`).

## Opening and demand

`SourceHost` opens a scene on the loop, never the `lia-open` pool (no core to make, and the worker's PDEATHSIG
follows the spawning thread). A non-synthetic scene without a resolved WE assets dir fails at open with the
resolver's hint and spawns no worker — never a 1×1 render loop.

Every `sync` ends with each scene's demand (`host::demand_for`: the outputs from `Graph::outputs_of`, i.e. where
`srcs:` holds it — shown or held by a transition), cached per `Graph::demand_rev`: recomputing it per sync (once per
worker frame) was the top of the compositor's profile mid-transition. The worker is spawned at the first demand
that names an output, so its ring is exported at the right size; a node created but not shown has no worker.
`max_size` = the largest width and height over those outputs (a change sends `Resize`, re-exported without a black
frame). With every output unplugged (parked) nothing changes.

**Rates.** The scene ticks at the highest `scene_rate(scene_fps, refresh)` over its outputs: `scene_fps` is WE's
`fps` (default 15, 0 = the refresh) and is not capped by the refresh — WE's own render loop sleeps so that `fps`
frames fill each second and presents without waiting for vsync, so a scene runs at `fps` even above the monitor's
refresh. Each output presents its frames at most at `eff_fps(scene_fps, refresh)` (≤ its refresh;
[scene-gpu-budget.md](scene-gpu-budget.md)). `ToWorker::Rate` tells LWE the demand so a simulation effect
(cursor ripple) steps at it whatever rate ticks arrive at.

**Vblank lock** (`src/player/src/vsync.rs`). `refresh_hz` is whole Hz, an output's real refresh isn't (59.94,
143.86): a timer at the rounded rate puts two frames into one refresh every few seconds (one never shown) and then
repeats one. So when the tick rate is within 1 % of a multiple or divisor of the exact refresh (`refresh_mhz`) of the
output asking for the highest rate, and that output has frame callbacks, the ticks follow its vblank grid
(`SceneSource::pace`): the runtime feeds each callback to the grid (the earliest dispatch is the truest; a late one
moves it an eighth of the way), the slots sit `tick_offset` (≤ 2 ms, ≤ a quarter refresh) after the vblank so a tick
never races that vblank's present, and a one-shot pace timer (`Runtime::arm_scene_pace`) wakes the loop at each slot.
A rate with no common grid (240 on 144 Hz, a throttled rate), headless and stepped runs keep the scene's own timer.
Other outputs showing the scene take its newest frame at their own vblanks: one worker can't follow two grids.

## Clock, Ready, pause

- **`SceneClock`:** scene seconds advancing at `speed`, paused intervals excised, starting only once the load's
  first frame is shown (like a video's `time_pos`, nothing passes while the worker starts). A live `position` set
  jumps it. `Tick.t` is the clock at send; `time_pos` reads it.
- **Ready** = the load's first latched frame, at exactly `position`: before it exactly one tick is sent, paused or
  not. One `Ready` per load; a worker restart is not a load, a `path` change is.
- **Pause** (the effective one: node, player, holds) stops ticks and latching at once — a frame in flight at the
  pause never latches, so the held texture is exactly the one shown when it applied. A paused mpv video still
  presents 2–3 queued frames; a paused scene doesn't, which is why only videos need the recipe's snapshot to freeze.
  A `position` set while paused ticks once at the new time.
- **`path`** (live) = a new worker on the new folder (the old frame stays until the new one latches), clock back to
  0, `Ready` again — not a crash.
- **Stepped mode:** no self-ticking; `step_to(t)` sends one tick at `t`, and the step is done when the latched
  frame's seq ≥ that tick's seq. Never compare `t`: it crosses JSON twice and serde_json's float parsing can land an
  ulp off (a step at `t = 0.192` never finished).
- `AudioFlowing` comes from the worker's stream ([scene-audio.md](scene-audio.md)), at once when the scene has no
  sound or the clock is stepped.

Prop semantics: `kind` change and `color` → `unsupported`; `loop`, `hwdec`, `fps_cap`, `cache`, `demuxer_*`, `af`,
`audio_delay`, `preview` are stored only; `gain.*`, `no_audio` and `speed` drive the worker's stream. Observed:
`ready`, `time_pos`, `duration` 0, `width`/`height` (export size), `has_audio` (from the worker's `Ready`, `true`
until then; turned `true` by `HasAudio` when a `startsilent` sound first plays), `loading`, `broken`.

## Transitions with scenes

A scene B is held in `srcs:` by its transition, so its worker spawns at `start`; opened paused it readies with its
first frame. reveal/frozen hold a scene A by a snapshot of its latched frame. A scene is never a still but never
ends: `align: end` on a lead A that is a scene starts now (it has no duration and no `Ended`, so it used to wait out
`ALIGN_SLACK`), and the parked path hands off at once. A crash mid-effect holds B's frame and restarts it; a B that
breaks mid-effect fails the transition and snaps back.

A slow scene load is waited for: `WaitingReady` fails a B with no first frame at `READY_TIMEOUT` (10 s) unless its
observed `loading` is true, then up to `LOADING_READY_TIMEOUT` (50 s), with A playing untouched. 50 s sits under the
backend's own 60 s wait, so the backend gets the player's verdict. A heavy scene's load measured 7 s quiet and
13–20 s with 24–48 CPU-bound threads; scenes already playing kept their frame rate while it loaded. Running the
load at a lower CPU priority would only stretch it ~10× under contention, so it isn't done.

Test gotcha: a worker's first frame takes > 100 ms (its EGL setup alone), so an interrupt chain with plain 100 ms
gaps only ever supersedes; choose gaps by condition.

## Assets, properties, inputs

- **WE assets dir** (`scene/assets.rs`): the first dir holding `shaders/genericimage2.vert` among
  `player.scene_assets` → `LIASCAPE_WE_ASSETS_DIR` → each Steam root and every library its `libraryfolders.vdf`
  lists → `<lib>/steamapps/common/wallpaper_engine/assets`; the error names every candidate tried.
  `player.scene_assets` is live (`Runtime::update_scene_assets`; observed `scene_assets_resolved`). The `scene`
  capability = the worker resolves and (assets or synthetic scenes allowed); `liascape-player scene-check` prints
  the same verdict plus whether the worker was built with LWE.
- **User properties:** `scene_props` (a map) goes as `Start.properties` (applied after load, before the first
  frame) and live as `SetProperty` per changed entry, typed by JSON shape (bool, number, `[r,g,b(,a)]` 0–1,
  string). A removed key keeps its value until the scene reopens — LWE has no reset, so the backend sends defaults
  explicitly.
- **A file in a `scenetexture` slot** (a preset's own image, a file the user picked in the sidebar, the fork's
  `GLPlayer::kFileFormats`). What the core does with the value (`CPass::userTextureName` →
  `RenderContext::resolveTexture`): `""` keeps the slot's own texture; a relative name is a WE texture looked up in
  the scene's containers (`materials/<name>.tex`, what a scene's own default names); an absolute path is a file.
  An image file's (png, jpg, jpeg, bmp, tga, gif) loads through stb; one that doesn't load, or is over 64 MiB,
  16384 px a side or 64 Mpx, keeps the slot's texture. A GIF of more than one frame (`isAnimatedGif`: its block
  headers walked, no pixel decoded) plays instead, through FFmpeg's GIF demuxer alone (`GLPlayer::kGifFormats`):
  looped at its frames' own delays (the loop ends at the last frame's own end, `VideoDecoder m_lastDuration`: a GIF's
  "frame rate" is its 100 fps time base), silent, on the scene clock, its transparency kept. A video file's (mp4,
  m4v, webm, mkv, mov) plays there, streamed from the file (no byte cap), looped, silent and on the scene clock like
  a video texture; it opens only as MP4 / QuickTime or Matroska / WebM through the `file` protocol (FFmpeg picks a
  demuxer by the bytes). One that doesn't open so, or whose header says over 8192 px a side or 7680 × 4320 px, keeps
  the slot's texture, and a frame over those caps as displayed (a stream that grows, a stretching sample aspect) is
  not shown. A video in any pass slot plays while its pass lives.
- **A slot set live.** Each pass remembers its slots that name a `scenetexture` property (`CPass` `UserTextureSlot`)
  and listens to those properties: a `SetProperty` raises a flag on the host's thread, and the next render (GL
  current) resolves the new value and puts its texture where the old one sat in the unit's chain, under anything an
  effect override or a bind put on top of it, so a pick shows at once, as in WE. `""` or a file that doesn't load
  gives the unit's own texture back (logged, `missing_asset`). The unit's resolution and texel uniforms follow the new
  texture, a video or animated GIF starts or stops counting as one the pass plays (`trackVideoTextures`), and a
  replaced file no pass holds any more leaves the texture cache with its pixels or decoder
  (`TextureCache::forget`, `RenderContext::forgetFileTexture`: only a host's absolute path). A slot's
  `TEXnFORMAT` combo (and its `components` combos) is compiled into the pass's program from the texture bound there,
  so the pass records each such slot's format at the build (`CPass` `m_compiledFormats`) and a pick of another format
  (an RGBA picture where a single-channel mask was, or back) builds the program again (`CPass::rebuildProgram`: same
  attribute locations, every uniform moved to the new program by name, the old one deleted; a failed compile keeps
  the old program). A pick of the same format keeps the program: only the texture changes. Guards: host_api_test
  `usertexture_follows_a_live_pick`, `usertexture_follows_a_picks_format`, `usertexture_plays_an_animated_gif`.
- **Who sets one.** A Workshop preset's own `files/<name>` (resolved against the preset folder, the backend's
  `SceneProperties.PresetImage`), or a file the user picked: the backend copies it into
  `<data>/scene-files/<pick id>/<name>` (`Helpers/SceneFiles.cs`) and sends that copy's path; nothing else names a
  file. `file` and `directory` properties exist only in web wallpapers' `project.json` (a scene never reads them).
- **`scene_dir` vs `path`.** A preset has no scene of its own: its source's `path` is the preset's folder and
  `scene_dir` the base scene's (`SceneOpts::load_path`; `""` = `path`). Only the worker's `Start` and
  `--preload`, the synthetic check and the Steam library come from `scene_dir`; everything that names the source —
  `scene.*` / `source.*` events, crash records (`WorkerSpec::record_path`), the loudness `Book` key, the snapshot,
  the `workers` probe — names `path`. So two presets of one scene are two sources with two workers, and a switch
  between them is an ordinary S→S transition. A `scene_dir` change is a new worker on the new folder from time 0
  (like a `path` change) that keeps the source's loudness measurement, since the item is the same.
- **Pointer.** Surface samples go through each scene-showing output's `fit_rect` inverse (`scene::pointer`;
  nothing in a letterbox bar) into native scene px, y down. A sample that entered the output is a jump
  (`wp_project_pointer_jump`): WE polls the cursor over the whole desktop and never sees one, so a stroke from where
  it left would draw. LWE's pointer stays at the scene centre until the first sample (at 0,0 a parallax scene sat
  pulled into a corner). A fresh load's first position is no jump: WE's `g_PointerPositionLast` starts at 0 0, so its
  first frame moves the pointer from the top-left corner (cursorripple strokes water along that line). The pointer
  maps only once `Ready` gives the native size, so a load that knew none holds its first tick until the runtime's
  next pointer pass (`Runtime::place_first_pointers`: the desktop reading, else the output's last surface sample);
  a worker restarted over a shown picture is placed with a jump.
- **Desktop pointer** (`signal/cursor.rs`, `signal/cursor_session.rs`): WE reads `GetCursorPos` over the whole
  desktop every frame, other monitors included. `lia-cursor` reads it at the highest demand of the unpaused scenes,
  parked when there are none; the position goes through each output's desktop rect and the layer's fit unclamped (off
  the scene on another monitor). The surface pointer then only contributes buttons. Two sources:
  - **Hyprland** (`hyprland`): polls the read-only `cursorpos` request. Cost at 240 polls/s: `lia-cursor` ~1.4 % of
    a core, Hyprland ~0.6 %.
  - **Any other Wayland compositor** (`cursor-session`): one ext-image-copy-capture cursor session per output (Sway
    1.11+ / wlroots 0.19+), on its own connection. Its `position` event is the hotspot in that output's pixels as the
    user sees them (on Sway 1.12, a 90°-turned output at scale 2: layout point × 2 in the turned frame), sent on each
    move over any window; nothing is captured. Parked, the thread still drains the socket every 500 ms, so a scene
    that starts later begins at the last known position. Limits: wlroots reports only a hardware-plane cursor (no
    positions with `WLR_NO_HARDWARE_CURSORS=1`), and a session says nothing until the first move after it is made.
    Nothing else gives a Sway client the global pointer without root (virtual-pointer and pointer-warp only write it;
    an input-less overlay, foreign-toplevel and Sway's IPC carry no position; libinput needs the `input` group). The
    probe's `reason` says why a compositor without `ext_image_copy_capture_manager_v1`, or one hiding it from a
    sandboxed client, has none.

  No reading yet, a failure or a compositor without either → the surface pointer, its next sample a jump.
  `LIASCAPE_PLAYER_POINTER_SOURCE=hyprland|cursor-session|surface` forces one (read at start).
- **Visualiser input** (`sysmon`): every application playback stream `admit()` lets through (the plug point for a
  per-app list; loopback halves with `node.virtual` excluded, they would double-count) gets a passive capture that
  never reconnects or falls back (never the microphone). Each keeps `RING_FRAMES` stereo frames placed on the graph
  clock; `visual_since` mixes the streams that delivered recently by their place on that clock into one stereo
  stream. The runtime runs it only while a ready scene `wants_audio_input` (project.json
  `general.supportsaudioprocessing`); each such scene keeps its own cursor and gets its frames with its next tick,
  which the worker pushes to LWE in order. Streams playing to a non-default sink count too (WE hears everything
  that plays).
