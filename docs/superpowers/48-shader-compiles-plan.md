# #48: a first-ever scene load's shader compiles — what is left

The open part of `docs/TODO.md` "Scene wallpapers load faster — the rest". The prewarm is built: the player builds
the running rotations' scenes and every `scene.prewarm` ahead of their first apply ([scene-worker.md](../player/modules/scene-worker.md)
§ The prewarm). What follows is what it doesn't reach yet. Fork paths are in the pinned fork (`third_party/lwe/PIN`);
player paths are under `src/player/`.

## The split (measured)

`scene_load.py --keep-pages --cold-caches both,nv,lwe` (no disk reads), release, medians of 5 (warm 15):

| scene | warm | first-ever | NVIDIA's part (`cold_nv`) | the core's part (`cold_lwe`) |
|---|---|---|---|---|
| 3042492564 | 452 | 818 | +210 | +136 |
| 3163060610 | 375 | 711 | +191 | +116 |
| 2388299037 | 459 | 661 | +98 | +81 |

A prewarmed first apply (`--prewarmed 1`) is as fast as a warm one: 426 / 340 / 433 against first-ever 828 / 705 /
682. The prewarm itself runs 0.73–0.97 s per scene, at nice 19 on a low-priority context.

## 1. The prewarm's other triggers (player and backend, no fork change)

- **At download / import.** The backend sends `scene.prewarm {path, scene_dir?, scene_props?}` once an item lands
  (the item flow `Web/PreviewBackfill.cs` uses), so a scene downloaded and applied a while later is warm. A scene
  applied the moment it lands still pays (the prewarm yields to the apply).
- **The library after a driver or core update.** A rotation's scenes re-warm at the next player start (the warm
  mark's key holds the NVIDIA module version and the core library); the rest of the library only when played or
  asked for. The backend could ask for the library's scenes, most played first, at idle.

## 2. The prewarm's memory (player; a fork question)

A prewarm holds the scene's whole build, textures included, for under a second: 2921510865 held 3.6 GB playing.
It doesn't run under the low-VRAM hold, but nothing stops one beside a playing heavy scene.
- Player side: skip a job whose known need (`VramState::needs`, else the guesses) doesn't fit the free memory, and
  kill one over `scene_vram_limit_mib` as for a real scene.
- Fork side (QUESTION for the owner, the fork is theirs): a compile-only build — textures' headers read for their
  formats (`TEX0FORMAT`, `CPass::shaderFormatOf`), no pixel decode or upload — would need no VRAM at all.

## 3. Phase timers (fork patch)

`scene_load.py` still reads `b_glsl` / `b_gl_compile` (`phases()`) from a core "built with phase timers"; the pinned
fork has none. A patch gated like the health report (one relaxed atomic load when off): `io`, `shader_text`, `glsl`,
`gl_compile`, `texture`, `texture_finish`, `first_draw`, `build_total`, and the counts of programs and distinct
pairs. It splits NVIDIA's part into first compiles and in-build repeats, which decides 4.

## 4. Fewer and parallel links in the core (fork; only for a scene applied before its prewarm)

NVIDIA's part is ≥ 150 ms on two of three large scenes, the bar this plan set for doing it.
- **One program per distinct pair.** 3042492564 builds 253 programs from 68 distinct vertex + fragment pairs; each
  `CPass` compiles and links its own (`CPass::setupShaders`, `new CPass` in `CImage.cpp`, `CParticle.cpp`,
  `CModel.cpp`, `CLightVolumes.cpp`; `~CPass` deletes it). A per-context registry keyed by the two GLSL texts,
  refcounted in `~CPass`, gives each pair one compile and link. Sharing is safe for uniforms only if every pass
  re-sends what it owns at each draw (`setupRenderUniforms`, the reference uniforms, `g_Texture0..7`): check that
  no pass sets one only at setup.
- **Parallel links.** NVIDIA's 595 driver has `GL_KHR_parallel_shader_compile`: on NVIDIA it makes `glLinkProgram` asynchronous
  once `glMaxShaderCompilerThreadsKHR` is called; LWE reads `GL_LINK_STATUS` and the uniform locations right after
  each link, so the registry has to submit every link first and finish them after the scene graph is built. Poll
  `GL_COMPLETION_STATUS` with a bound (an old driver bug never set it), and count the process's CPU time in the
  worker's `LoadGate` (a render thread that sleeps while driver threads link reads as stalled).
- Measure with the phase timers, base against new, interleaved (alternating `--bin`, ≥ 10 cold loads per scene and
  build, `--keep-pages`), `--capture` frames matching the base's.

Not worth it: `glProgramBinary` (no binary before the first compile; NVIDIA's disk cache already keeps one per
program, `docs/decisions.md` § Fill the shader caches with a hidden build ahead of a scene's first apply).

## Done when

- 1 and 2 are built (the backend asks at download; a prewarm never pushes a playing scene over the card's memory);
- the owner has answered 2's and 4's fork questions, and what they chose is built and measured;
- then this file is deleted and its still-true facts moved to `scene-worker.md` / `scene-lwe-core.md`.
