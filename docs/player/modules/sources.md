# Sources: mpv, SourceHost, render worker

Covers `src/player/src/sources/` (`mod.rs`, `mpv.rs`, `host.rs`, `render_worker.rs`, `reaper.rs`, `color.rs`,
`snapshot.rs`, `frame_skip.rs`) and `src/player/src/mpv/`. Rules: `.claude/rules/player/sources.md` (the Source contract,
mpv options, async calls, hwdec, load fencing, onset, teardown, `SourceHost`, render worker). Scene sources:
[scene-source.md](scene-source.md).

## `MpvSource`

One mpv core and one render context per source, opened in two halves: `prepare_core` (eventfd, `mpv_create`,
fixed options, `mpv_initialize`, observers; no GL, `Send`) on an `lia-open` thread, then `open_with_core` on the
loop (render context, props, `loadfile`). `open` runs both in a row (stepped mode, tests, the harness). The load
is async: a missing file opens fine, then reports `Error` naming the path and mpv's last error line.

Why some fixed options are what they are:

- `dither=ordered` — the default blue-noise dither builds its matrix on the CPU in every new render context's
  first render, ~25–30 ms on the loop per switch.
- No built-in Lua scripts or bindings (`SCRIPT_TRIMS`): each is a Lua VM on its own thread serving an OSD nobody
  can open on a wallpaper (a core's create + destroy 37–47 ms → 4–6 ms of CPU).
- `clipboard-backends=` empty (`CLIPBOARD_OFF`): mpv ≥ 0.40 starts a clipboard in every core, with its own X
  connection when there is no `WAYLAND_DISPLAY`; when that X server goes away Xlib's default handler `exit(1)`s from
  mpv's thread and atexit tears EGL down under the loop (SIGSEGV). An explicit `vdpau` decoder still opens X.
  Skipped trims log `mpv.options_skipped` once.

**Async core calls.** `render.h` forbids the render thread from waiting on core functions: a synchronous
`mpv_set_property` stalled 4–72 ms per call, an async one costs 120–160 µs at worst. mpv's reply queue holds 1000
entries, hence one `volume-gain` in flight.

## Property map pitfalls

- `cache: true` → `auto` (mpv's normal policy); `yes` would RAM-cache every local wallpaper.
- `demuxer_*_mib` → bytes (mpv rejects `1.5MiB`); 0 = mpv's default 150/50 MiB.
- `fps_cap` never reaches a still: libavfilter's `fps` emits a frame only once it knows how long it lasts, and an
  image at `image-display-duration=inf` gives neither a next pts nor a timed EOF — its one frame went in and
  nothing came out, so capped images never became `Ready`. `want_vf` decides from the kind at open, then mpv's
  `current-tracks/video/image` flag re-pushes `vf` when the extension guessed wrong.
- `af` always ends in `@liascape-tempo:scaletempo2`: with pitch correction mpv adds its own tempo filter only while
  `speed` ≠ 1, and each add/drop rebuilds the audio chain (3–5 ms of digital silence; every slider drag across 1×
  hit it). With ours present the chain is built once; at 1× scaletempo2 is bit-exact.
- `no_audio` → `aid no`/`auto`; `auto` re-inits the AO even after a no-audio start.

## Hardware decoding

Where the render context lives decides the mode:

- **On the loop** (worker off, stepped, harness, synchronous opens): copy modes only, `gpu-hwdec-interop=no`;
  `mpv_hwdec(v, None)` maps every interop name to its `-copy` twin and `auto` to
  `nvdec-copy,vaapi-copy,auto-copy`. Two traps this avoids: mpv's default interop creates a CUDA context inside
  `mpv_render_context_create` on our loop whenever libmpv can load `libcuda.so.1` (65–90 ms per switch, whatever
  `hwdec` says); and mpv's own `auto` order reaches `vulkan-copy`, whose `vkCreateDevice` holds an NVIDIA
  process-wide lock every GL call on the loop waits on — 230–320 ms per switch when no X server is reachable
  (headless tests, an Xwayland-less session; 7–22 ms with one). An explicit `vulkan` keeps that limit.
- **On the render worker** (default for real-clock sources): zero-copy through the interop
  `render_worker::hwdec_interop_for` picks from `GL_VENDOR` (NVIDIA `cuda`, AMD/Intel `vaapi`, else none) — never
  mpv's `auto` interop, which on the render API loads every interop eagerly (on NVIDIA a second CUDA context via
  nvidia-vaapi-driver). The interop is set on the core only for an attach the loop doesn't wait for and a source
  that would decode zero-copy (`host::wants_hwdec_interop`); each zero-copy decoder is followed by its copy twin,
  so a failed interop falls back to copy, never software. `vulkan`, `vdpau` and `amf` stay copy (mpv's GL renderer
  has no Vulkan interop). `LIASCAPE_PLAYER_HWDEC_INTEROP=off` restores copy modes; `cuda|vaapi|drmprime|all` forces.
- **libcuda:** libmpv's nixpkgs RUNPATH lacks `/run/opengl-driver/lib`, so lane 0 dlopens `libcuda.so.1` by soname,
  else from that dir, before any interop — a loaded soname satisfies every later lookup.

Measured (release, headless): zero-copy 4K60 takes 49 % → 7 % of a core, loop max busy 9.8 → 1.4 ms, but its attach
2 → 112 ms (why lanes exist) and ~60 MiB VRAM per source. Copy modes at 1080p30: `nvdec-copy` 9.8 %, `vulkan-copy`
14.4 %, software 27.7 % of a core — hence `nvdec-copy` first. AMD/Intel `vaapi` zero-copy: unmeasured.

## Fast speeds

A `speed` > 1 that outruns the decoder made mpv's VO drop nearly every frame as late (a 4K120 clip: 10–16 frames/s
at 2×). `FrameSkip` (`sources/frame_skip.rs`) then sets `vd-lavc-skipframe=nonref`: 121 even frames/s at 2×. Why only
`nonref`: `docs/decisions.md` § Skip only non-reference frames at a fast speed.

Every switch of `vd-lavc-skipframe` holds mpv's picture 130–210 ms (a 1080p120 clip at 2–4×: 30–50 missed frames on a
240 Hz output), so `FrameSkip` switches as rarely as it can: a load's first frame starts the same 500 ms settle as a
switch (its first render and the decoder's start drop frames of their own), and a release needs a speed at least 10 %
under the one skipping started at, so a speed nudged around it keeps skipping.

## Load fencing and events

Every `loadfile` is async; its reply carries the playlist entry id and START_FILE/END_FILE carry the entry they
belong to, so events and observed props are attributed to a load and a superseded load's events are dropped.
Restart-first happens for paused clips and images, frame-first for most playing videos. `Position` comes from
`time-pos`, rate-limited to 100 ms, per pass of a pass list ([looping.md](looping.md)). On a looping file
`time-pos` drops to 0 while the last frame is still shown; frame 0 follows one frame later — the transition recipe
anchors loop boundaries on it.

**Dropped first frame.** vo_libmpv drops a frame the API user didn't render within 200 ms and stops reporting it; a
paused source, an image or a clip at its end has no next frame, so a loop busy past 200 ms left it never Ready.
`refetch_lost_frame`'s seek to the same position (300 ms, backing off ×2 to 2.4 s) gives a new PLAYBACK_RESTART and
the same frame; a playing source would restart a merely slow decode. `source.frame_refetched` logs it.

**The first frame before its size.** mpv sends a load's `dwidth`/`dheight` only after its first frame was shown:
rendered, or given up on after the VO's 200 ms wait (a switch's B was Ready ~200 ms late, one VO drop each). The
first frame is rendered at once into a 16×16 stand-in (`PROVISIONAL_SIZE`), again once the size arrives (with the
restart); only a frame at the load's own size readies, so the stand-in is never shown.

**`AudioFlowing`.** `audio-pts` is observed only while armed (it changes at the audio-buffer rate and woke the loop
all day; the first notification after `observe` is the current value and is skipped). It includes the audio driver
delay and doesn't move while paused, unlike `time-pos`. The picture-advance confirmation covers an unavailable
`audio-pts` (no track selected yet, or the track ended): with audio playing the picture can't run ahead of it.
`has_audio` reads `true` while unknown, so a real wait is never skipped.

## Rendering, wakeups, teardown

- **Targets.** Until `Ready` every frame renders into a staging `back` target, promoted to `front` in the update
  that pushes `Ready`: until then the front keeps the old file's last frame. Size = mpv's display size, long edge
  ≤ 4096 (≤ 8192 while spanned outputs show that much of it: `set_canvas`); a resized target swaps only after a successful render. `MPV_RENDER_PARAM_FLIP_Y = 0` into our FBO puts
  the image top at texture row 0 (mpv's FLIP_Y=1 is for a default framebuffer).
- **Wakeups.** Both mpv callbacks `write(2)` to one nonblocking eventfd (the fd number is the callback context:
  no allocation, no mpv call). `poll_events()` and `update()` each drain the fd first, so a signal arriving
  mid-call re-arms it.
- **Fence stub.** The `get_proc_address` given to mpv returns a stub `glFenceSync` that returns 0 (technique from
  mpvpaper, credited in `CREDITS.md`): libmpv's render path otherwise accumulates sync objects. Safe because mpv
  null-checks fences and `glDeleteSync(0)` is a no-op; what mpv's fences guard is buffer reuse for direct
  rendering (`ADVANCED_CONTROL`) and PBO uploads (`opengl-pbo`), neither of which may be enabled with the stub.
- **Teardown in two phases.** `begin_teardown` sends an async `stop` once the last gain push reached mpv (so −96
  lands first) and moves the source to `dying`; it drops once mpv is idle, decided from event order (no
  START_FILE ever seen, or an `idle-active` after the last END_FILE), or after `TEARDOWN_MAX` (500 ms). With the VO
  still live, `mpv_render_context_free` waits on the playloop (21–32 ms). `mpv_terminate_destroy` takes 30–240 ms,
  hence the reaper thread.

## `SourceHost`

The only place a node becomes a live source: `sync` opens/drops sources and forwards drained changes, `update`
updates them and mirrors observed values into the graph. Only changed observed values are written (a scene
updates every frame, and nine path-resolving `set_observed`s per update were the compositor's largest per-worker
cost); the mirror memory is cleared on every forward so a refused `set` is still mirrored back.

**Async opens.** Cores are made by `OpenPool`: a FIFO served by at most `MAX_OPEN_WORKERS` (2) `lia-open` threads,
spawned on demand and gone when idle. A queued job holds its node weakly, so a switch storm's superseded B's are
skipped without making a core; the source opens from the node's current props, so a change made while queued
lands. A burst of 16 creates: loop open share 2–8 ms at cap 2 (uncapped 13–29 ms: more cores land in one `sync`).

`ColorSource` is a 1×1 texture made on the first `update`. `SnapshotSource` copies another source's texture once:
pausing mpv doesn't freeze a texture (a paused core still presents 2–3 queued frames, ~100 ms). `set_audio_route`
sends `audio-device`, then `aid no` + `aid auto`: a dead audio server takes mpv's AO with it and
deselects the track, so a device change alone leaves no AO.

## Render worker (`render_worker.rs`)

`lia-render` lanes own every real-clock `MpvSource`'s render context — creation, first render (shader compile,
LUTs), every render, the free — so the loop only adopts finished textures. Each lane has its own context in the
compositor's share group (`Gfx::share_context`), current for the lane's whole life, and its own glow with real
fences; mpv still gets the fence stub.

- **Lanes.** A render context's creation blocks its lane, and with an interop that is a CUDA context
  (85–220 ms): on one lane the playing wallpaper froze for it at every switch. With an interop there are
  `RENDER_LANES` (3; `LIASCAPE_PLAYER_RENDER_LANES` 1–6): two cover one wallpaper ping-ponging across a switch, the
  third a switch while the previous A still fades or a second wallpaper. Without an interop one lane runs. Each
  extra lane costs a thread, ~4.5 MiB RSS and 50–110 ms at startup.
- **Hand-off.** The loop keeps the core (events, applies, `read`, load fencing, Ready). The worker renders only
  into textures it owns, fences, waits and then publishes; the loop adopts a frame only when its fence has
  signalled (else keeps the previous one) and re-binds the texture (share-group visibility). A texture the loop
  sampled goes back with a release fence the worker waits on.
- **Passes.** A slot skipped because its last frame is still on the GPU gets another pass once that frame is out:
  its wake was spent, so it waited for mpv's next frame or the 100 ms idle backstop — every new source's size
  redraw did (the size arrives while the stand-in is in flight).
- **Ready with a worker.** Frames are tagged with the FILE_LOADED count the worker saw through a weak client (every
  other event masked, so its `wait_event` never takes the core lock). A frame counts for the current load iff its
  tag equals the count at that load's FILE_LOADED — mpv's own event order, not the loop's pump time, so an image
  whose only frame rendered before the loop pumped FILE_LOADED still becomes Ready.
- **Free.** `Drop` hands the core and textures to the worker: render context freed with the lane's context current
  (interop uninit and its CUDA context included), weak client destroyed, textures deleted, then the core to the
  reaper. No GL on the loop.

## Tests

`tests/common::ensure_clip` builds the media with ffmpeg into `target/test-media/` (regenerated only when the spec
stamp differs): 1920×1080@30 H.264 converted with an explicit, tagged BT.709 limited-range matrix.
