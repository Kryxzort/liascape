# Upstream tracking

`liascape-player` (`src/player/`, `docs/player/architecture.md`) absorbs techniques from other GPL-3.0
Wayland wallpaper tools and compiles the MIT `gl-transitions` GLSL catalogue. This file is the
single source of truth for what came from where, how recently it was reviewed, and how to catch
up — `scripts/gen-credits.py` reads it (plus `patches/*/*.patch` headers, once any exist) to
generate `CREDITS.md`.

Do not hand-edit `CREDITS.md`; edit this file (or a patch header) and run
`python3 scripts/gen-credits.py`.

---

## mpvpaper

- **Project**: <https://github.com/GhostNaN/mpvpaper>
- **License**: GPL-3.0
- **Relationship**: **absorbed, not vendored.** mpvpaper is small (~2k lines of C); its value to
  this project is proven techniques, not code to pull in wholesale. No mpvpaper source file is
  copied into this repo — each row below is reimplemented in Rust against its own measured
  constraints, documented in full in the player rules (`.claude/rules/player/`).
- **Last reviewed**: commit `fc5ed28` (2026-08-28). A periodic look at mpvpaper's changelog
  replaces a code sync — there is nothing to merge, only techniques to notice.

### Adopted techniques

| Technique | Where (file:symbol) | Source | License |
|---|---|---|---|
| Fence-leak mitigation: hand libmpv's render API a `get_proc_address` whose `glFenceSync` always returns a null sync, so mpv's fence bookkeeping for buffer reuse (direct rendering / PBO uploads) turns into a no-op instead of accumulating real GL sync objects — safe only because neither direct rendering nor PBO uploads are enabled here | `src/player/src/sources/mpv.rs:stub_fence_sync` | mpvpaper 1.9, [PR #132](https://github.com/GhostNaN/mpvpaper/pull/132) by manv-3 | GPL-3.0 |
| One `wlr-layer-shell` surface per output, each independently configurable | `src/player/src/wl.rs:WlState::make_surface` | mpvpaper's per-monitor launch model | GPL-3.0 |
| Configurable layer-shell layer (background / bottom / top / overlay) | `src/player/src/wl.rs` (`out:<connector>.layer` property, `docs/player/modules/wayland.md` § Wayland) | mpvpaper's `-layer` flag | GPL-3.0 |
| Auto-pause / auto-stop when the wallpaper is hidden, and pause when a window is fullscreen/maximized/active (`wlr-foreign-toplevel`) | pause-when-covered (hypr, sway, `wlr-foreign-toplevel`), `docs/player/modules/signals.md` | mpvpaper's `--auto-pause` / `--auto-stop` | GPL-3.0 |

### How to resync

1. Check mpvpaper's commit log past `fc5ed28` for anything touching: the render-API fence
   workaround, layer-shell surface setup, `-layer`, or the auto-pause/auto-stop toplevel logic —
   those are the only parts of mpvpaper this project tracks.
2. If a technique above changed (e.g. the fence stub becomes unnecessary on a newer libmpv, or
   mpvpaper adds a new per-output capability worth having): update the row above, re-verify the
   corresponding Rust code against the new measurement (the "why it's safe" reasoning in
   `docs/player/modules/sources.md` § Sources "Fence-leak mitigation" must still hold), and bump this file's
   *Last reviewed* commit + date.
3. Nothing here is a patch to re-apply — there is no mpvpaper source in this tree to diff against.
   "Resync" means re-reading mpvpaper's source for the four techniques above, not merging commits.

---

## linux-wallpaperengine (LWE)

- **Project**: <https://github.com/Almamu/linux-wallpaperengine>
- **License**: GPL-3.0
- **Relationship**: **forked + pinned, built from source** (Phase 2, owner decision D3). The core
  library (`linux-wallpaperengine-core`, its C API `include/linux-wallpaperengine/*.h`) is what
  `liascape-scene-worker` links (`docs/player/modules/scene-lwe-core.md` §"LWE core"); the
  frontend, dev-viewer and CEF webhelper are not built. Evidence: `docs/player/spikes/lwe-core.md`.
  - **Fork**: <https://github.com/Kryxzort/linux-wallpaperengine>, branch **`livepaper/next-v2`** =
    upstream `next-v2` at the base commit + our patches as commits. The build fetches the fork **by
    commit hash** (survives upstream rewriting or deleting anything; patches stay PR-able upstream).
    Submodules (glslang/SPIRV-Cross/kissfft forks of Almamu's, stb, json, quickjs, …) are still
    fetched from their own upstream URLs at the PIN's commits — not forked.
  - **Pin**: `third_party/lwe/PIN` (JSON: `repo`, `branch`, `rev`, `base`, `version`, `nix_hash`,
    `submodules`) — the single source of truth: the flake reads it (`lwe-src`, `lwe-core`),
    `scripts/lwe.sh` reads it, `src/player/tests/lwe_build.rs` checks both stay in step.
    Today: `rev` **`8d38b3c`** (fork, 2026-12-28: + 0186, a particle material's `cullmode` "normal" culls the back, not the front (the birds of 3479521040, the rain of 3276522107); 0185, a particle system takes the whole turn of its parents, x and y too (3276522107's wind in the right window); 0184, a ribbon's vertices are cheaper to make; 0183, a rope or trail faces the eye, 2000 px before the middle of a 2D scene; 0182, a `ropetrail`'s texture scrolls, scales and fades as in WE; 0181, a `ropetrail` draws a trail behind each particle, not one line through all of them (long lines across the sky of 3319542538 and 3516106265); 0180, a `rope` runs through its particles, not half a width beside them; 0179, a world-space particle system's emitter origin is neither scaled nor turned; 0178, a world-space system's particles live in the scene, so the object's scale and angles reach their spawn distances and velocities and not their sprites or forces (3319542538's and 3516106265's shooting stars were 3 times too thick, 3174556087's splashes squashed away); 0177, a world-space child spreads and starts out by its child entry's scale, which 0176 had taken off everything; 0176, a world-space child particle system's sprites and emitter origin ignore its child entry's scale, a local one keeps it (2511663284's firefly trails were 400-1000 px glows); 0175, a smoothstep whose second edge is the first plus or minus a width of 0 is a step, as WE's shader compiler (FXC) makes it, where GLSL leaves it undefined (3490034653's dialog bar was missing); 0174, `dependencies` that lead back to a layer (two layers that mask each other, a layer that names its child) build it once instead of recursing until the worker crashed; 0173, a hidden layer another names in `dependencies` still draws its composite, all but its last draw onto the screen (3042865984's rain takes its flow mask from one); 0172, a compose layer another layer names in `dependencies` draws through its composite, effects or none, so a clipping mask reading `_rt_imageLayerComposite_<id>_a` sees the background under it (3243449890's clock triangles drew black); 0170–0171, upstream PRs #631 (the binary parsers refuse malformed Workshop assets) and #694 (the frontend's PulseAudio capture stream no longer leaks); 0169, an image-less `createLayer` with a colour is WE's solid layer (`models/util/solidlayer.json`, `_depthtest` in a perspective scene), so 2890767643's progress bar gets its `size`; 0168, the phase timers `WPENGINE_TIMING` (a project's load and its build split into phases, one JSON line each on stderr); 0167, a text layer's picture under its effects starts as the background under it (`copybackground`), so an effect that raises its alpha outside the glyphs shows the scene, not black (3042492564's clock rim from its `shine` rays); 0166, an effect's own alpha constant is what its pass reads, not the layer's alpha (WE's stock opacity effect did nothing, and the layer's alpha was applied twice under it); 0165, a sampler the program compiles out reports no missing render target (WE's stock particle and generic shaders declare `_rt_FullDepthBuffer` under SOFTBLENDING, and the scene health run marked 84 of 106 scenes degraded for it); 0155–0164 as `CREDITS.md` lists them; 0154, `g_TexelSize` is a pixel of the screen the scene shows on (gap row E9: blur, sharpen and bloom kernels stepped by scene pixels where WE steps by the window's); 0152–0153, a camera object's origin pans a 2D scene's view (gap row G17's pan: the active camera's world position is WE's eye, moving the view before the zoom, and the parallax centres on it); 0151, `g_EffectTextureProjectionMatrix` is the layer's own (gap row E6: a pointer-following effect on a layer that doesn't fill the screen took the pointer to the wrong place); 0150, an image layer's `instance` textures replace its material's (G34: dock icons and default album covers drew plain white); 0149, a sequence sprite sheet plays over its particle's lifetime, `sequencemultiplier` times; 0148, a picture picked into a slot while the scene plays reads in its own texture format; 0146–0147, a picture slot set to an animated GIF plays it and one set while the scene plays shows at once; 0098–0145 as `CREDITS.md` lists them; 0091–0097, the leftovers batch — HarfBuzz text and WE's font fallback chain, world-space particles, slots WE leaves to the pass, instanceoverride scripts, parent timelines, the simplex note, rope subdivision (the audit's "Leftovers result"); 0086–0090, batch F2 shape objects, volumetric lights and puppet IK; 0072–0085, batches F3–F9 (the audit's F-results); 0071, batch F1 shadows, light cookies, tube and directional lights; 0065–0070, the WE coverage batch (SceneScript API); 0063–0064, the shader sweep and WE's shader preprocessing rules; 0061–0062, the scene health report `WPENGINE_HEALTH`; 0057–0060, 3414858021's fixes — script angles in degrees, the pointer trail's y, HLSL-lenient shader compiles, a failed parent's children; 0056 = batch B14 3D scenes; 0055 = B13 HDR bloom; 0054 = B12 puppet warp; 0051–0053 = B11 particles; 0048–0050 = B4 text; 0046–0047 = B7 and a B8 fix; 0045 = B8; 0038–0044 = B10; 0037 = E41; 0031–0036 = B9; 0030 = B6; 0029 = B5; 0024–0028 = B3; 0022–0023 = B2; 0019–0021 = B1) on `base` **`ddea3b4`** (upstream `next-v2` 2026-08-03,
    "chore: formatting"), CMake version `0.0.1`. `base` stays upstream `next-v2`: the fixes upstream
    merged on **`main`** only (which has diverged from `next-v2` — 13 commits since `ddea3b4`, `next-v2` 36
    ahead of `main`) are **cherry-picked onto the fork branch as ordinary patches** (0007–0014), after
    ours, keeping their authors + `(cherry picked from commit …)` + `Origin: upstream-PR` — so the branch
    only ever fast-forwards. When `next-v2` gains them, a rebase onto it drops those picks.
  - **Patches**: `patches/lwe/NNNN-*.patch` = `git format-patch base..rev` of the fork branch
    (generated by `bash scripts/lwe.sh patches`, never edited by hand). Each carries `Origin:` /
    `Why:` / `Status:` trailers; `CREDITS.md` lists them. `bash scripts/lwe.sh
    verify` proves base + patches == rev.
- **Last synced**: 2026-10-28 (base `ddea3b4` — upstream `next-v2` had nothing newer; upstream `main`
  checked up to `38a5d60`, every one of its 13 commits since `ddea3b4` triaged below).

| patch | what | status |
|---|---|---|
| 0001 build: `WPBUILD_VERSION_OVERRIDE` | configure without a git tag (fetched trees have no `.git`) | candidate-for-upstream |
| 0002 build: drop `gmpxx.h`, declare glm | two undeclared build deps (spike §1) | candidate-for-upstream |
| 0003 audio: host audio output driver | `wp_config_set_audio_output` + `wp_context_audio_pull` / `_stream_count` / `_driver_name`: no SDL device, the host pulls a unity-gain F32 mix at a rate it controls (dB gains, ramps, speed with pitch correction are ours) | candidate-for-upstream |
| 0004 render: guard a failed renderer build | the 2nd `wp_render_frame` after a failed build dereferenced a null wallpaper (spike §4.4) | candidate-for-upstream |
| 0005 scripting: timers on the host clock | `engine.setTimeout/setInterval` followed `steady_clock`; now the context's `renderTime` (pause freezes them) | candidate-for-upstream |
| 0006 audio: resample buffer by output channels | a mono sound on a stereo output overflowed the heap (FFmpeg ≥ 7 API branch) — found by 0003's test | candidate-for-upstream |
| 0007 upstream #618 (`58a7f14`) | scripting: JS→vec conversion threw for every valid vector (a missing `!`) | upstream (main) |
| 0008 upstream #619 (`5da5073`) | scripting: free a ScriptableObject's opaque adapter in a JS finalizer (leaked per object) | upstream (main) |
| 0009 upstream #613 (`bbd59c0`) | render: effect FBOs sized from the image's resolved size, not its texture | upstream (main) |
| 0010 upstream #677 (`681acde`), **half** | video: `MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME = 0` in the core's `GLPlayer`; its Wayland `eglSwapInterval(0)` half is for the frontend's output (not built here, no `WaylandOutputViewport` in next-v2) — left out | upstream (main), adapted |
| 0011 upstream #674 (`84e3b26`) + the indentation of `14f5b9b` | render: album texture read falls back to `glGetTexImage` below GL 4.5 — `GLEW_VERSION_4_5` → glad's `GLAD_GL_VERSION_4_5` | upstream (main), adapted |
| 0012 upstream #652 (`01bebb2`) | data: a vector field written as a number broadcasts; text `padding` is a `vec2` (the "x y" string SIGABRT, corpus 3233141951 / 3326873240) | upstream (main) |
| 0013 upstream #634 (`1a856e8`) | audio: an SDL context with audio disabled opens no device — `settings.audio.enabled` → next-v2's `config.enableAudio` | upstream (main), adapted |
| 0014 upstream #692 (`eff5d74`) | data: `"particle": null`/`"None"` on a text object is not a particle system; a particle without a material is skipped (the `CParticle::CParticle` SIGSEGV, corpus 1884904087 / 2047150134 — their clock text objects carry `"particle": null`) | upstream (main) |
| 0015 data: optional JSON fails soft | `JsonExtensions::optional` is `noexcept`; a value of the wrong type threw inside it → `terminate` (SIGABRT past the C API's `catch`). Now absent/default + a log line | candidate-for-upstream |
| 0016 filesystem: case-insensitive fallback | a path no mountpoint has exactly is matched ignoring ASCII case (pkg file list, directory walked per component inside its base) — WE runs on a case-insensitive FS (corpus 3354740764) | candidate-for-upstream |
| 0017 render: leave out a broken effect | an image effect whose pass can't be built (a packaged shader that doesn't compile) is left out, the image renders — it used to drop the object (corpus 2189783622: black). A passthrough/fullscreen layer still goes whole (part of a post-process chain blacked out 3432999904 in a trial run) | candidate-for-upstream |
| 0018 audio: WE's sound-object semantics | `CSound` plays a sound object as Wallpaper Engine 2.8.485 does (decompiled: `docs/player/spikes/we-sound-semantics.md` § 4) — `sound` a string or a list; ONE random file per start; each stream at `volume²` (a `DynamicValue`: user properties incl. `{name, condition}` bindings, live, unclamped), mixed by `HostAudioDriver::pull`; `loop` back to back (one file loops natively), `random` + a uniform `mintime`..`maxtime` gap, `single` once; the schedule on the host's clock (`renderTime`); a volume rise from 0 restarts a stopped non-`single` object; `startsilent` never starts (no SceneScript sound API); `WPENGINE_SOUND_SEED` seeds the picks. One driver slot per object for life (`replaceStream`), so `wp_context_audio_stream_count` counts objects that can play. Also a per-stream `decodeFrame` packet counter (was a shared static). Spatialization not done | candidate-for-upstream |
| 0019 config: debug switches start off | `Configuration` never initialised `baseOnly`/`noSolidFinal`/`passLog`: a non-zero `noSolidFinal` (heap garbage) dropped the final draw of every solid layer, so solid layers came and went with the heap layout (found by 0020's tests) | candidate-for-upstream |
| 0020 scripting: property scripts run as in WE | B1 of `docs/player/spikes/we-lwe-gap-audit.md` (S1–S9, S33–S35, S38): a property script's module is compiled (`JS_EVAL_FLAG_COMPILE_ONLY`), evaluated (`JS_EvalFunction`) and its namespace kept (`JS_GetModuleNamespace`; LWE kept the Promise, so nothing ran and `null` was written every frame); evaluated on the first tick once the scene exists, then `init(value)`, `applyUserProperties` once, `update(value)` per tick; undefined/null returns write nothing; Vec3/Vec4 keep z/w; `thisLayer`/`thisObject` module-scoped per script; scale/angles/visible bound to the rendered values. The JS is **WE's own, read at run time from the user's WE assets** (`scripts/jsclasses/baseclasses.js` as the prelude, `scripts/jsmodules/*.js` for `import 'WEMath'`/`'WEColor'`/`'WEVector'`) — never copied into this repo or the fork; the native Vec/WEMath/WEColor adapters are gone (C++ only marshals). Also: the layer adapter's get/set (never installed), the engine object's magic/registration (every `engine.*` call failed), timer refcounts, text scripts' `thisScene`/`engine` | candidate-for-upstream |
| 0021 scripting: a missing layer property reads undefined quietly | 0020's layer getter went through `getProperty`, which logs per miss: a script calling a layer method LWE lacks (`getTextureAnimation()`) logged 90 lines/s | candidate-for-upstream |
| 0022 render: object alpha and colour live; `g_Color4` = (colour, alpha) | B2 of `docs/player/spikes/we-lwe-gap-audit.md` (E2, E3): `g_Brightness`/`g_UserAlpha`/`g_Alpha`/`g_Color`/`g_Color4`/`g_CompositeColor` are bound to the live values (passing the `const T&` getters bound the by-value overloads — copies taken at setup, so no animation, user property or script reached the shader); `g_Color4` is WE's (`g_Color.rgb`, `g_Alpha`), not the colour's own w (1), so genericimage2–4 layers with an alpha draw translucent | candidate-for-upstream |
| 0023 data: property keyframe animations | B2 (G01, G02): a value's `animation` (curves `c0..c3`, bezier `back`/`front` handles, `step`; `fps`/`length`/`mode` loop·mirror·single, `startpaused`, `wraploop`, `relative`) is evaluated as wallpaper64.exe 2.8.485 does (decoded; addresses in the commit) and written every frame before the script tick, for object properties and effect constants alike (`PropertyAnimation`, `Scene::animatedValues`). Not done: `timeofday`, shared `parent`/`children` timelines, `random`, events, the SceneScript animation API | candidate-for-upstream |
| 0024 render: one particle random source | B3 of `docs/player/spikes/we-lwe-gap-audit.md` (P38): every particle system draws from the scene's one generator (`CScene::getParticleRng`; WE's scene+0x1f08, GH 0x140223090) instead of its own; a `randomframe` frame is one draw from it (it was seeded by the particle's slot address, so frames repeated per slot). `WPENGINE_PARTICLE_SEED` seeds it | candidate-for-upstream |
| 0025 render: particle initializers draw as in WE | B3 (P6, P7), spawn interpreter GH 0x140260d80: `colorrandom` draws one t for R, G and B (they were drawn apart: off-palette colours); `exponent` (pow(rand, exponent)) is read by lifetimerandom, colorrandom, alpharandom, velocityrandom and rotationrandom (per axis) too; lifetimes ≥ 0.001 s | candidate-for-upstream |
| 0026 render: particle timing as in WE | B3 (P1, P3, P4, P13, P14, P18, P19): `starttime` prewarm in 0.05 s steps (0.2 s from maxcount 500; GH 0x140254cc0) — systems started empty; the `rate` override scales the system's whole step, ≥ 0.01 (GH 0x140255d00); `count` scales the emitters' rate (and a mapsequence count) unless flags 0x20, the pool stays `maxcount`; overrides read every frame (live); one emitter timer for box and sphere (delay, duration, periodic windows that reload the burst; the burst adds to the frame's emission); a hidden system with particles is cleared and its emitters reloaded; operators run on the system's own clock | candidate-for-upstream |
| 0027 render: colorn as an HSV shift | B3 (P5): a system's reference colour (its first colorrandom's mid-point, else its colorchange startvalue, else white; GH 0x1401f2210); a `colorn` the object sets that differs from it by ≥ 0.9/255 (and flags without 8) shifts colorrandom's min/max in HSV by (colorn − reference) (GH 0x1401ff240 op 0xb), or is the spawn colour of a system without a colour source; it multiplied in RGB. Re-evaluated every step | candidate-for-upstream |
| 0028 render: sprite-sheet frames cross-fade | B3 (P8): `SPRITESHEETBLEND` unless particle flags bit 1 or `randomframe` (GH 0x1401fffb0). `SPRITESHEETBLENDNPOT` (padded sheets) not done | candidate-for-upstream |
| 0029 render: parallax and camera as in WE | B5 of `docs/player/spikes/we-lwe-gap-audit.md` (G10–G12, G14/E1, G15, G16, G18, G19, G17 zoom), decoded (camera update GH 0x1401b8af0, render-loop offset GH 0x1401b9b50, shake GH 0x1401c7680, zoom GH 0x1401afbf0): the parallax target `W·(0.5(1−infl) + mx·infl)` (y up) eased by `k = min(1, (1 − delay/3)·10·dt)` (delay ≤ 0 snaps; it was read as a bool, so 14 of 25 scenes never moved); each object moved by `(root.origin − pos)·amount·root.parallaxDepth` (depth 0 stays, default depth 1 1, `cameraparallax` live); `g_ParallaxPosition` = pos / size, clamped; `general.zoom` × the active camera object's zoom scales the view about the centre; `camerashake` = `(cos t, sin 1.333t)`, `t = speed²·g_Time`, `^roughness³`, × amplitude·0.01·H; fov/nearz/farz from `general`; WE's defaults. Not done: camera-object pan and paths, `g_EffectTextureProjectionMatrix`, text parallax | candidate-for-upstream |
| 0030 render: hierarchy as in WE | B6 of `docs/player/spikes/we-lwe-gap-audit.md` (G03, G04 particles, P36, G31), decoded (effectively visible GH 0x1401b50e0, image model matrix GH 0x1402277d0, alignment offset GH 0x140230a80): an object draws only when it and every ancestor are visible (`CScene::isEffectivelyVisible`; image, text, particle and the particle reset ask it), live; an image's last pass always targets the screen (it was decided at build from `visible`, so an image hidden at load never showed); a particle system's origin/scale/z angle are in its parent's space and resolved every frame (`CObject::resolveTransform`, moved from CImage), so it follows a moving or scripted parent; an aligned image turns about its origin. Not done: text parent transforms (B4), a sound under a hidden parent | candidate-for-upstream |
| 0031 render: engine uniforms as in WE | B9 (E4, E5, C1, C3, S18), decoded (uniform switch GH 0x14010a0e0, tick GH 0x1401afbf0, time of day GH 0x14013f370): `g_Frametime` = the frame's dt; `g_PointerState` = xy 1 while the left button is down, z 1 on the press frame; `g_Daytime`/`engine.timeOfDay` = the local time of day (they read 0); `g_Time` wraps at 432000 s | candidate-for-upstream |
| 0032 render: bloom live and tinted | B9 (E36, E37): the bloom passes' strength/threshold/tint follow `general` live (literals at load; `bloomtint` never parsed); the bloom chain is built when bloom is on or user-bound and skipped per frame while off (it existed only when on at load); a chain that can't build is left out | candidate-for-upstream |
| 0033 render: annotation defaults as written | B9 (E17, E45): a float `default` string is that float (`stoi` → 0), a vector default given as a number broadcasts (it threw); malformed `[COMBO]` JSON stays skipped, as WE does (E18 parity) | candidate-for-upstream |
| 0034 render: fragment gets vertex-only varyings | B9 (E19): a varying the fragment uses but only the vertex unit declares is declared in the fragment (2189783622's foliagesway built again) | candidate-for-upstream |
| 0035 data: textinput/combo values as written | B9 (U1, U2, U4): a textinput default without JSON quotes; listed as `WP_PROPERTY_TYPE_TEXT_INPUT` (the listing threw); combo values keep non-integer numbers; `WP_PROPERTY_TYPE_FILE` = 5 (it was BOOLEAN's 4) | candidate-for-upstream |
| 0036 render: usertextures read their property | B9 (E40, property side): a non-system usertexture is the value of the scenetexture property it names; none picked keeps the fallback quietly | candidate-for-upstream |
| 0037 render: effect visibility live | E41: an effect whose `visible` is bound to a user property or a script is built even when hidden at load; each frame the image compares its effects' visibility with the chain's, and on a change re-picks the passes that run and sets up their targets (ping-pong, the pass that draws to the scene, the layer blending on the last running pass). A literal-false effect is still not built; a script on `visible` runs like a layer property's; a passthrough layer with no visible effect draws nothing. Not done: `getEffect()` in SceneScript | candidate-for-upstream |
| 0038 scripting: the SceneScript layer/scene API | B10 (S15, S16, S19, S20, S24–S27, S29–S32, S37): getLayer by index for every layer type (groups/camera objects are CGroup, sounds are scriptable), one JS object per layer, enumerateLayers/getLayerCount/getLayerIndex/sortLayer; ILayer id/solid/size/getParent/getChildren/getEffect/getTextureAnimation; IEffect.visible live; ITextureAnimation on the layer's own clock; ISoundLayer play/stop/pause/isPlaying/volume; IScene setters and getter fixes; engine canvasSize/screenResolution/userProperties/is*()/registerAsset/isObjectValid; applyUserProperties on every change; text scripts get the real layer, init (value), live script properties, the events, and run while hidden | candidate-for-upstream |
| 0039 scripting: media events in full | B10 (S11–S14): MediaPropertiesEvent's albumArtist/subTitle/genres/contentType (`wp_project_notify_track_metadata_extra`), thumbnail colours from the art, mediaStatusChanged (`wp_project_notify_media_status`), replay to a scene built later, `wp_project_uses_media` | candidate-for-upstream |
| 0040 scripting: effect/constant scripts, getAnimation | B10: thisObject of an effect-visible script is the IEffect; shader-constant scripts run (S4 for effects); getAnimation/IAnimation (S26); media events in a fixed order | candidate-for-upstream |
| 0041 scripting: cursor events | B10 (S10, S23): enter/leave/move/down/up/click on solid image layers under the cursor; input.cursorWorldPosition/cursorLeftDown/cursorScreenPosition | candidate-for-upstream |
| 0042 scripting: persistent localStorage | B10 (S36): get/set/delete/clear with locations, typed values, one JSON file per project in `wp_config_set_storage_dir` | candidate-for-upstream |
| 0043 scripting: clicks only on shown layers | B10 (S10): press/release/click go to shown layers (2325974975's Hide button) | candidate-for-upstream |
| 0044 scripting: console writable | B10: `console.log = …` no longer throws; console.warn/info/debug | candidate-for-upstream |
| 0048 render: text layers are image layers | B4 (T1/E34, T3, T4, T8, T10, G04 text, G13, G30), decoded (text constructor GH 0x14027c1b0, property table GH 0x14027e130, layout GH 0x1401dd330, placement GH 0x14027c600, size GH 0x14027dd90): `Text : Image`, CText a CImage whose texture is its laid-out text, so effects/parent/angles/parallax/alpha/blend modes apply; 300 dpi glyphs (`FT_Set_Char_Size (0, pt·64, 300)`); lines at `\n`, WE's block box and line alignment; the quad offset from the origin by the alignment; padding only with effects; `systemfont_*` → WE's Windows family via fontconfig (metric-compatible fallbacks), a font's missing glyphs from fontconfig; UTF-8; FBOs resized in place when the text changes | candidate-for-upstream |
| 0049 data: text strings, colour properties | B4: a text of 2–4 words stayed a string (it was read as a zero vector, so it vanished); a colour user property written `"1 1 1"` is white (0..1, as WE's picker writes it; 117 such properties read as 0..255 → black) | candidate-for-upstream |
| 0050 render: text wrap, rows, spacing, script alignment | B4 (T2, T5, S28): `limitwidth`/`maxwidth` word wrap, `limitrows`/`maxrows` with `limituseellipsis` "…", `blockalign` justification, `spacing`; maxwidth/maxrows layer properties; ITextLayer.horizontalalign/verticalalign writable | candidate-for-upstream |
| 0051 render: particle operators as WE's interpreter runs them | B11 (P15, P22, P28, P31–P33): decoded GH 0x140265800 — size/alpha/colour reset per step and multiplied by each operator; WE's drag, oscillate*, controlpointattract (offset, full threshold, falloff, delete), plain vortex, per-axis simplex turbulence; override bindings with the 0x10/0x40/0x80 opt-outs; boxrandom speeds | candidate-for-upstream |
| 0052 render: child particle systems | B11 (P2): static / eventfollow / eventspawn / eventdeath children (WE's defaults, shared overrides, pooled instances, one renderer per event child) | candidate-for-upstream |
| 0053 render: control point overrides, scene space, transform | B11 (P10, P34, P35): instanceoverride controlpoint0–7 (live), flags bit 1 = scene space (not point 0), pointer/scene points unrotated and unscaled, local offsets mirrored like emitter origins | candidate-for-upstream |
| 0054 render: puppet warp — WE's MDL loader, skinning, animation-layer mixing and attachments | B12 (G06–G09): decoded GH 0x1402873f0 (vertex layout from the format word, every MDLV ≤ 0023, MDLS/MDLA/MDAT sections), CPU skinning, layer clock / weight / normal + additive mixing, `attachment`, effect-less puppets drawn in place; follows PR #625's parsing and autosize where WE agrees | candidate-for-upstream |
| 0055 render: HDR scenes and FBO formats | B13 (E35, E23), decoded (scene tick GH 0x1401afbf0, targets GH 0x1401af5b0, chain GH 0x1401b3b10, parameters GH 0x1401b42b0, keys GH 0x1401c7880, FBO formats GH 0x140216080 / 0x1402116c0): a `general.hdr` scene renders into RGBA16F (scene, composites, compose targets, copies) and blooms with WE's HDR chain (hdr_downsample_bloom, hdr_downsample levels `_rt_<2<<i>FrameBuffer`, hdr_upsample(_cubic) back up, combine_hdr_upsample_linear), bloomhdr* read and live; effect FBOs take their `format` (rg88, r8, the f formats; rgba_backbuffer half float with HDR); LDR bloom defaults 2 / 0.65. WE gates HDR on post-processing Ultra; LWE: unless WPENGINE_HDR=0 | candidate-for-upstream |
| 0056 render: 3D scenes | B14 (G22, G24–G26, G28, G29 part, E13, E14): no `orthogonalprojection` = a perspective scene (GH 0x1401b6c60/0x1401b3f70), the active camera object's view and fov, the 3D shake; WE's object matrix (Rz·Ry·Rx, parents) for layers; `model` objects (static MDL meshes, generic4) with a depth buffer; point/spot lights packed as g_LCluster_* and WE's PerformLighting_V1 loop; distance/height fog; `transparentsorting` back to front (ours); texture flags with unknown bits load | candidate-for-upstream |
| 0057 scripting: a script sees angles in degrees | 3414858021: SceneScript `angles` are degrees, the scene and renderer radians — property scripts' value in/out and `thisLayer.angles` get/set scale by 180/π (the library's scripts use `WEMath.rad2deg`, `· 360`, "degrees" sliders); 3414858021's body sway of ~1° was 55° | candidate-for-upstream |
| 0058 render: pointer control point y down | 3414858021: a pointer-linked control point (flags 1) took the host's y-down pointer as y up in the system's y-down space — every cursor trail mirrored about the middle row (upstream's #400 conversion) | candidate-for-upstream |
| 0059 render: HLSL-lenient shader compiles | 3414858021: line continuations spliced, a fragment's written varyings copied to globals, a vec4 × vec2 truncated to the narrower vector (glslang error → swizzle → retry), a stray `#endif` dropped — its head's compose layer (depthparallax / iris_movement__) built again | candidate-for-upstream |
| 0060 render: a failed parent still places its children | `resolveTransform` continues through the scene data of a parent that wasn't built (it stopped there, so the children sat at the scene origin) | candidate-for-upstream |
| 0061 core: a scene health report | `WPENGINE_HEALTH=<path>` (read per project load; off = one atomic load per call site, nothing rendered differs): JSON lines of what the core built and left out — each object built or not, `dropped` / `effect_dropped` reasons, glslang/GL `shader_error`, `missing_asset`, `script_error` (layer, property, phase), `unsupported`, the HLSL-lenient rewrites in use, each drawable's canvas bbox / alpha / finiteness at frames 1 and 31; thread-local scopes name the layer, effect and shader. The smoke's `health.json`; `docs/player/reports/scene-health.md` | candidate-for-upstream |
| 0062 core: a health script error carries its line | a `script_error` record has the line/column of the stack's first frame and that source line: QuickJS names no callee in "not a function" | candidate-for-upstream |
| 0170 upstream #631 (open, head `29b517b`), squashed | data: the binary parsers refuse malformed Workshop assets — exact reads (a short one throws), a sized string or a `.pkg` file count checked against the bytes left, `MemoryStream` seeks inside its buffer, a `.tex` mipmap neither negative, over 1 GiB nor past the stream, an animated `.tex` with no frames refused (it was a SIGSEGV). The PR's Catch2 file goes to next-v2's `tests/Tests/`; ours is `patches/lwe/tests/binary_parser_test.cpp` | upstream (open PR), adapted |
| 0171 upstream #694 (`a0ddce5`) | audio: the frontend's PulseAudio capture keeps its stream while it records the default sink's monitor and disconnects one it replaces (each sink/source event left one more recording on the server) — main's `PulseAudioPlaybackRecorder` is next-v2's frontend `Audio::Pulseaudio`; the core Liascape builds has no PulseAudio client | upstream (main), adapted |

**Upstream `main` since `ddea3b4`, not picked** (2026-10-28): `a76a18a` #670 `--hwdec` (a frontend CLI option
plumbed into `GLPlayer` through the frontend's `ApplicationContext` — no such setting in the core's C API, and
liascape-player plays videos itself), `96da7d9` #643 (X11 fullscreen detector — not in next-v2), `cc31c51` #639 (CEF
paint bound to the FBO id — next-v2's webhelper already uploads into the wallpaper *texture* through shared
memory), `14f5b9b` / `38a5d60` (formatting: the second reverts the first except #674's indentation, folded into
0011); checked 2026-12-24: `9e47eec` #700 (main's ScriptEngine never unregistered its `MediaSource` album art
listener — next-v2's core ScriptEngine registers none: the host pushes album art through `Project`, which calls the
current scene's engine), `40e40b5` #704 (main's PulseAudio playing detector aborting or hanging when the audio server
restarts — the core's `AudioPlayingDetector` only asks the host's `mute_check` callback, and next-v2's PulseAudio
client is the frontend, which Liascape doesn't build).

### Adopted techniques

*(none — LWE is built, not absorbed: its changes are the patch series above, credited in
`CREDITS.md` § Patches.)*

### How to resync

`scripts/lwe.sh` does the mechanics (`bash scripts/lwe.sh` prints its commands; `--nix` first runs
it inside this repo's devShell). The source cache is `~/.cache/liascape/src/lwe-<rev>`
(`LWE_SRC_CACHE`).

1. `bash scripts/lwe.sh fetch` (the cache clone at the current pin), then
   `bash scripts/lwe.sh rebase <new upstream rev>` — re-applies every `patches/lwe/*.patch` onto
   that rev in a scratch worktree, prints `ok`/`CONFLICT` per patch, changes nothing.
2. In a checkout of the fork: `git fetch https://github.com/Almamu/linux-wallpaperengine next-v2`,
   rebase `livepaper/next-v2` onto the new base (fix conflicts there — one topic per commit; keep
   the `Origin:`/`Why:`/`Status:` trailers), push the branch to the fork
   (`git -c credential.helper= -c credential.helper='!gh auth git-credential' push
   https://github.com/Kryxzort/linux-wallpaperengine.git livepaper/next-v2`; `--force-with-lease`
   for a rebase of that branch only). Patch work builds in place with
   `LWE_DEV_SRC=<checkout> bash scripts/lwe.sh build test` (then `LIASCAPE_LWE_CORE_DIR=$PWD/build/lwe-core`
   for cargo).
3. Update `third_party/lwe/PIN`: `rev` (new branch head), `base`, `date`, `version` (upstream's
   tag), `submodules` (`git submodule status` of the new rev), and `nix_hash` (set a fake hash,
   `nix build .#lwe-core`, copy the `got:` hash). Take it only from a fetch whose log has no
   `Failed to clone` and a `checked out` line for every submodule: when a clone fails and is
   retried, git leaves a submodule whose HEAD already sat at its commit empty (nixpkgs' fetchgit
   too), and that tree's hash is no one else's. A fetch that has never seen a store path with the
   hash proves it: `nix-build` of a `fetchFromGitHub` with the PIN's values.
4. `bash scripts/lwe.sh fetch patches verify` (regenerates `patches/lwe/`), then
   `python3 scripts/gen-credits.py`; `nm` the new core into
   `src/player/tests/fixtures/lwe_exports.txt` if the API changed.
5. `bash scripts/lwe.sh build check test` (with `LIASCAPE_WE_ASSETS_DIR=<WE assets>` for the audio-mix
   test), `cargo test --test lwe_build --test credits`, `nix build .#liascape-player`, then the scene
   corpus runner (Phase 2 Task 13) over the owner's Workshop folder `431960` — the same set of
   scenes must start, none newly blank.
6. Re-check upstream `main` (`gh api repos/Almamu/linux-wallpaperengine/compare/<last checked>...main`)
   and the open candidate PRs (design spec §7): #625 (puppet-warp skeletal animation; superseded by our 0054, which
   credits it) — #692, #677, #631 and #694 are in (0014, 0010, 0170, 0171). An imported one becomes a fork commit (`git cherry-pick -x`: git's rename
   detection maps main's `src/WallpaperEngine/…` onto next-v2's `src/core/WallpaperEngine/…`) keeping the
   original author, with `Origin: upstream-PR`, `Upstream-PR: <url>`, `Adapted-by: liascape`, appended
   after the existing patches (the branch fast-forwards).
7. Record the new pin and date here.

---

## gl-transitions

- **Project**: <https://github.com/gl-transitions/gl-transitions>
- **License**: MIT (`transitions/LICENSE.gl-transitions`; per-effect license in `transitions/manifest.json`, MIT when none is given)
- **Relationship**: **bundled, not vendored as source.** `transitions/` holds the already-bundled
  GLSL effect catalogue (122 of 125 upstream effects), regenerated from a gl-transitions checkout
  by `scripts/generate_transitions.py` (strips headers into `transitions/manifest.json`, rewrites each
  `uniform` into a `const` with its parsed default, wraps with the shared GLES/WebGL2 template,
  validates with `glslangValidator`). `liascape-player` is a second consumer of that same bundle
  (`transitions/` is shared with the Electron UI's live previews) — it never edits `transitions/`
  itself, only adapts the bundle at load time.

### Adopted techniques

| Technique | Where (file:symbol) | Source | License |
|---|---|---|---|
| Compile the bundled gl-transitions catalogue as desktop-GL 3.3 core programs: rewrite the shared `#version 300 es` header to `#version 330 core`, splice each effect body into the wrapper template, bind `fromTex`/`toTex`/`progress`/`ratio` per the manifest | `src/player/src/gfx/effects.rs:Catalogue::{load,program}` | gl-transitions catalogue via `transitions/` (122 effects, see `transitions/README.md`) | MIT |

### How to resync

1. Re-run `scripts/generate_transitions.py <path to a fresh gl-transitions checkout>` to refresh
   `transitions/` (this regenerates the bundle every consumer shares — do this once, not per
   consumer).
2. Run `src/player/tests/effects_all.rs` (`cargo test --test effects_all`, from `src/player/`) — it compiles every
   catalogue entry under desktop GL 3.3 core and fails loudly if a new effect body needs a
   compatibility shim `Catalogue::program`'s assembly step doesn't yet provide
   (`docs/player/modules/composition.md` § Effects "Measured: no compatibility shim needed...").
3. Re-run the UI's own effect preview check (`app/ui`) — the same regenerated `transitions/` feeds
   both consumers from one source of truth.
