---
paths:
  - "src/player/src/gfx/**"
  - "src/player/src/wl.rs"
  - "src/player/src/redraw.rs"
  - "src/player/src/screen_latency.rs"
  - "src/player/src/headless.rs"
  - "src/player/src/probe/frames.rs"
  - "src/player/src/api/capture.rs"
  - "src/player/tests/gfx_basic.rs"
  - "src/player/tests/compose.rs"
  - "src/player/tests/effects_all.rs"
  - "src/player/tests/common/mod.rs"
  - "src/player/tests/onmachine/outputs.sh"
---

# liascape-player: EGL, GL, effects, composition and the Wayland backend

Crate-wide rules (the graph, units, clocks) are in `.claude/rules/player/core.md`. Walkthroughs and
measurements: `docs/player/modules/gfx-egl.md`, `docs/player/modules/composition.md`, `docs/player/modules/wayland.md`.

## EGL ownership (`src/player/src/gfx/egl.rs`)
- Share EGL teardown through `Rc<Shared>`: `Gfx`, every `WindowTarget` and every `GlKeepAlive` hold a clone, and
  only the last drop tears down. Never hand out a `&Gfx`-tied borrow or a copied `Display` — dropping `Gfx` first
  would `eglTerminate` under a live surface (UB).
- There is one `EGLDisplay` per process and `eglInitialize` is not refcounted: keep `display_acquire`/
  `display_release` and terminate only for the last user; unbind a context only if it is the current one. Guard
  `src/player/tests/gfx_basic.rs` `two_gfx_on_one_display_survive_each_others_drop`.
- Fetch `eglGetPlatformDisplayEXT` by name; never use `khronos-egl`'s core `get_platform_display` — glvnd's core
  dispatch rejects `EGL_PLATFORM_SURFACELESS_MESA` with `EGL_BAD_PARAMETER`.
- Display order for offscreen: surfaceless Mesa platform first, then `EGL_EXT_platform_device` (software devices
  last). Check `EGL_KHR_surfaceless_context` by name before a surfaceless `eglMakeCurrent`.
- Keep `khronos-egl`'s `static` feature: `dynamic` can't find `libEGL` under the nix devShell (no rpath). A missing
  `libEGL` therefore fails in the dynamic linker; every later failure must stay a clean `Err`, never a panic.
- A second context (`Gfx::share_context`, the render worker's lanes) must be on the same `EGLDisplay` and config.
- Make every GL call on the loop's context. A shared context made current on another thread stalls the loop on
  NVIDIA's process-wide lock at its first `eglMakeCurrent`; the render worker pays that once at startup only.

## GL helpers (`src/player/src/gfx/gl.rs`)
- Reuse `Gfx::empty_vao` for fullscreen-triangle draws (core profile needs a bound VAO).
- `tests/common::read_rgba` is GL bottom-left origin and never flipped; `Gfx::write_png` flips to top-down PNG
  order; `write_png_source` writes a raw source texture (already image-top at row 0) without a flip. Never re-flip
  what the other already flipped.
- Encode PNGs with fdeflate `Compression::Fast`. Guard `src/player/tests/gfx_basic.rs`
  `write_png_is_fast_enough_for_the_loop`.

## Effects (`src/player/src/gfx/effects.rs`)
- Never edit anything under `transitions/` for this crate: the assets are shared with the UI. Adapt at load time
  (`rewrite_header`, the `//<<BODY>>` splice in `Catalogue::program`); a driver needing a GLSL prelude gets it there.
- `rewrite_header` must fail loud when `#version 300 es` is missing from either wrapper or the precision line is
  missing from `wrap.frag.template` — the asset changed shape. An unknown uniform `type` in the manifest fails at
  `Catalogue::load`, not at draw time.
- A failed effect compile is cached (`Catalogue::failed`), logged once, and drawn as a cut at progress 0.5 — never
  re-compiled per frame, never a transparent frame. Guard `src/player/tests/compose.rs`
  `uncompilable_effect_draws_a_cut_not_black`.
- `EffectProgram::draw` draws into whatever FBO/viewport is bound and restores no state; the caller owns the target.
- When no catalogue resolves (`src/player` built without the repo around it), tests skip through
  `tests/common::catalogue_dir`; the runtime still serves cuts (`Catalogue::empty`).

## Composition (`src/player/src/gfx/compose.rs`)
- Keep `compose_output` stateless with respect to frames: a missing texture draws transparent. Holding the last
  good frame is the source's job.
- Flip exactly once: `flip_v = true` only on the plain-`Source` → target blit; `false` for `render_side`'s inputs
  (the effect wrapper flips them) and for the effect result → target. A second flip turns every transition upside
  down. Guard `src/player/tests/compose.rs` `effect_progress_endpoints_match_plain_source` (a Y-uniform test can't
  catch it). Placement coordinates are GL bottom-left; never flip placement.
- Draw premultiplied (`rgb * opacity`, `a * opacity`) with `GL_ONE, GL_ONE_MINUS_SRC_ALPHA` onto transparent black.
  Apply layer opacity in the separate result → target pass; the effect shader has no opacity input.
- Draw a spanned output (`out:<c>.span`, `src/player/src/gfx/span.rs`) in the canvas's coordinates: fit on the canvas,
  then its part; an effect through `Catalogue::program_spanned`, never per output or from output-sized copies (a slide
  needs what another output shows). `span` null stays the plain path, nothing added. Guards
  `src/player/tests/compose.rs` `spanned_outputs_draw_one_picture`, `every_effect_runs_across_spanned_outputs`,
  `spanned_effects_keep_the_bars_and_a_missing_side`.
- Keep `fit_rect` exact `f64`; round to whole pixels only at the `gl.viewport` call.
- `Composer::last_missing` reports holes in a visible layer (the seam probe); a recipe must never show a source
  before it is `Ready`. Guards `src/player/tests/compose.rs` `last_missing_names_every_hole_in_a_visible_layer`,
  `src/player/tests/api.rs` `switches_never_compose_a_hole`.

## Capture (`src/player/src/api/capture.rs`)
- Never read back synchronously on the loop for `capture`: `Gfx::start_read_back` (PBO + fence + flush), poll with
  `Gfx::map_read_back` (timeout 0) after every dispatch and on a 1 ms timer, encode on `lia-capture`, unmap on the
  loop with its own context (`Gfx::end_read_back`). Keep one spare PBO per size (`SPARE_IDLE`).
- The capture reply is deferred and per-client FIFO, like `step`'s. `quit` finishes every capture in flight
  (`Capturer::shutdown`). `write_png` / `write_png_source` stay synchronous for tests and `--lwe-smoke`.
- Guard `src/player/tests/api.rs` `capture_encodes_off_the_loop`.

## GPU tests
- Route every GPU precondition through `tests/common::skip_gpu` (via `headless_gl` / `catalogue_dir`): unset prints
  `SKIP:` and returns; `LIASCAPE_REQUIRE_GPU=1` panics instead. Never add a GPU test that skips on its own. Guard
  `src/player/tests/gfx_basic.rs` `require_gpu_turns_a_missing_gpu_into_a_failure`.
- Not GPU preconditions, not routed through it: the opt-in Wayland test (`LIASCAPE_PLAYER_TEST_WAYLAND`), private
  PipeWire binaries, ffmpeg (`ensure_clip` panics without it).
- `SKIP: no EGL device` on a machine with a GPU is a real `Gfx::new_offscreen` failure — read its error, don't
  reach for environment variables.

## Wayland backend (`src/player/src/wl.rs`)
- sctk handlers only record (outputs, configures, frame callbacks, pointer); GPU work and graph changes run after
  the dispatch (`apply_output_changes`, `pointer_events`, `render_paced`).
- One EGL context serves every output and every source (`Gfx::new_wayland`).
- Ignore Hyprland's headless `FALLBACK` output (`wl::is_placeholder_output`) so the player parks.
- A missing `zwlr_layer_shell_v1` is an `Err` naming the compositors that have it and `--headless`.
- One layer surface per `wl_output`: namespace `liascape-player`, all edges anchored, exclusive zone −1, no
  keyboard, opaque region = the whole surface. Fractional scale renders at the ceiling integer scale.
- `out:<c>.layer` is live: `set_layer` + commit on layer-shell v2+ with a mapped surface; otherwise re-create the
  surface on the new layer (a `set_layer` before mapping is lost on Hyprland).
- A re-plugged connector gets its remembered output props back. Guard `src/player/tests/supervise.rs`
  `output_props_survive_replug`.

## Present
- In `present`: make the window current, disable scissor, full viewport, `glDrawBuffer(GL_BACK)` every time, blit
  the FBO, clear alpha only to 1 (the EGL config is ARGB: the compositor must never blend what's behind), request the
  frame callback, then `eglSwapBuffers`. Surfaceless-first contexts start with draw buffer `GL_NONE`, so skipping
  `glDrawBuffer` silently drops every write.
- Request the frame callback before the swap (it rides on the swap's commit). A failed swap leaves it armed
  (`frame_armed`): never request a second; set `frame_pending` only after a successful swap.
- Ask for presentation feedback only in `present`, before the swap like the frame callback, one request per commit and
  at most `MAX_IN_FLIGHT` unanswered; time the present on the compositor's own clock (`screen_latency::clock_ns`),
  never `Instant`. Clear an output's `ScreenLatency` with its surface, size and refresh rate. Guards: units in
  `src/player/src/screen_latency.rs`, `scripts/test-present-latency.sh`.
- Back off failed presents (`present_backoff`) and log `output.present_failed` rate-limited.
- A new scale is a new buffer even with the same pixels (4K, 1 ↔ 2): the surface's `set_buffer_scale` goes with it
  (`buffer_due`). Guards: unit `a_new_scale_is_a_new_buffer`, `scripts/test-screen-unused.sh` § another scale.
- `out:<c>.width` / `height` are the window target's buffer once there is one, never the mode (`drawn_px`): compose lays
  the picture out by them. Guards: unit `an_output_keeps_the_size_it_draws`, the same script section.
- On resize make the window's context current before re-creating the FBO; on failure keep the old targets.
- Use swap interval 0 on every window — interval 1 blocks the single loop thread and drags other outputs down.
- Terminate `eglCreatePlatformWindowSurface`'s attrib list with `ATTRIB_NONE`; an empty slice is
  `EGL_BAD_PARAMETER`.

## NVIDIA explicit sync and the default queue
- `wl::apply_driver_env` (first thing in `serve`, Wayland only, before any thread) sets
  `__NV_DISABLE_EXPLICIT_SYNC=1` unless the caller set it — egl-wayland2 ≤ 1.0.2 otherwise leaks one queued
  `wl_closure` per present. A caller's value wins.
- `Wayland::dispatch_default_queue` runs every loop iteration (step 0 of `process`): EGL's proxies live on
  libwayland's default queue, which wayland-rs never dispatches. Keep both parts.
- Guard `src/player/tests/api.rs` `t20e_wayland_present_heap_stays_flat` (opt-in, `LIASCAPE_PLAYER_TEST_WAYLAND`).

## NVIDIA shader disk cache (`src/player/src/gfx/shader_cache.rs`)
- `serve` and the scene worker's GL modes call `shader_cache::ensure_from_env` before any EGL/GL: the driver ignores a
  missing `__GL_SHADER_DISK_CACHE_PATH` dir (never creates it) and recompiles every shader. Create it 0700 only when
  set, absolute and missing, never with `__GL_SHADER_DISK_CACHE=0`; never change the variable; a failure is a debug
  log, never fatal. Mesa creates its own. Guards `src/player/tests/api.rs` `serve_creates_the_shader_cache_dir`,
  `src/player/tests/worker.rs` `renderer_creates_the_shader_cache_dir`.
- Tests never touch the caller's cache: every spawn in `src/player/tests/` points the variable into its test's temp
  dir (`common::private_shader_cache`, `worker.rs` `spec`, `scene.rs` `private_shader_cache`), and `tests/common`
  moves the test process's own value to a per-process temp dir before `main` (its in-process GL, the workers
  `SourceHost` spawns). Unsetting isn't enough: the driver then uses `~/.cache/nvidia`. A new spawn site uses the
  helper; the on-machine scripts set it in their private dirs. Guards `src/player/tests/api.rs`
  `spawned_serve_never_inherits_the_shader_cache_path`, `src/player/tests/worker.rs`
  `spawned_worker_never_inherits_the_shader_cache_path`.

## Redraw policy (`src/player/src/redraw.rs`)
- Every output presents on its own frame callbacks; nothing waits on another output.
- Draw an output only if, since its last present, `picture_rev` moved, an animated value changed on a node it shows
  (`Redraw::mark_nodes`), a shown source has a new texture, the backend asked, or something non-gain animates on
  it (`animating_on`, then every callback). An animation on one output never wakes another.
- Otherwise the output is idle: no draw, no callback request.
- `shown_nodes` per output come from the `redraw::Routes` cache, rebuilt only when `Graph::demand_rev` moves; never
  re-derive from the graph per wake.
- Headless composes every tick unless `--redraw-policy content`. Guard `src/player/tests/api.rs`
  `mixed_content_static_output_stays_idle`.
- Keep the animator tick timer running when idle (`docs/decisions.md` § "Keep the animator tick timer running while
  every output is idle").

## Hotplug and pointer
- A removed output's GPU side goes to a dead list, freed in `process` with the context current surfaceless
  (`Gfx::make_current_surfaceless`), window target before its `wl_surface` (field order `gl` then `surface`).
- Wayland hotplug runs the same add/remove path as headless hotplug in the runtime (adopt into a live transition,
  else the same wallpaper as the first output, else unpark; retire/park on remove), plus `redraw.forget`.
- A `closed` layer surface whose output remains is re-created (`wl.surface_recreated`).
- End a surface only through `WlState::bury`: it resets the pacing and the configure and lets go a held mouse button. Out
  of use (`set_shown`) = no surface at all. Guard `scripts/test-screen-unused.sh`.
- Pointer samples only `set_observed` `out:<c>.pointer` — never a picture change; motion logs are rate-limited.

## Seam probe (`src/player/src/probe/frames.rs`)
- Count `Composer::last_missing` per output in both render paths (`note_composed`); never clear `last_seam` on
  `reset`. Guard unit `seam_runs_count_frames_and_edges`.

## On-machine check (`src/player/tests/onmachine/outputs.sh`)
- Run it manually (exit 0 = pass). It uses a private `XDG_RUNTIME_DIR`/`XDG_STATE_HOME` and an absolute
  `WAYLAND_DISPLAY`, runs under `prlimit --core=1:1`, and its `EXIT` trap restores monitors, cursor and workspaces.
- On a Lua-config Hyprland use `hyprctl eval` (`keyword` is refused) and re-enable with an explicit
  `disabled = false` and the recorded mode — never `preferred,auto`.
- Keep socket paths under 108 bytes (`mktemp` in `$TMPDIR`/`/tmp`).
