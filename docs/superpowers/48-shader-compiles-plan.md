# #48: a first-ever scene load's shader compiles — what is left

The open part of `docs/TODO.md` "Scene wallpapers load faster — the rest". The prewarm is built: the player builds
the running rotations' scenes and every `scene.prewarm` ahead of their first apply
([scene-worker.md](../player/modules/scene-worker.md) § The prewarm), and the backend asks for the library's newest
scenes at every player process it meets and for each scene that lands (`src/backend/Web/ScenePrewarmOps.cs`). A scene
applied the moment it lands still pays (the prewarm yields to the apply), and so does one past the library pass's
bound. What follows is what the prewarm doesn't reach yet. Fork paths are in the pinned fork (`third_party/lwe/PIN`);
player paths are under `src/player/`.

## The split (measured)

`scene_load.py --keep-pages --cold-caches both,nv,lwe` (no disk reads), release, medians of 5 (warm 15):

| scene | warm | first-ever | NVIDIA's part (`cold_nv`) | the core's part (`cold_lwe`) |
|---|---|---|---|---|
| 3042492564 | 452 | 818 | +210 | +136 |
| 3163060610 | 375 | 711 | +191 | +116 |
| 2388299037 | 459 | 661 | +98 | +81 |

A prewarmed first apply (`--prewarmed`) is as fast as a warm one: 426 / 340 / 433 against first-ever 828 / 705 /
682. The prewarm itself runs 0.73–0.97 s per scene, at nice 19 on a low-priority context.

## 2. A prewarm with no textures (a fork question)

A prewarm holds the scene's whole build, textures included, for under a second (2921510865 held 3.6 GB playing),
so it waits for free VRAM of the scene's need + 512 MiB (scene-worker.md § The prewarm), and a heavy scene beside a
playing one may wait long. QUESTION for the owner (the fork is theirs): a compile-only build — textures' headers
read for their formats (`TEX0FORMAT`, `CPass::shaderFormatOf`), no pixel decode or upload — would need almost no
VRAM and could run beside anything.

## 4. Fewer and parallel links in the core (fork; only for a scene applied before its prewarm)

NVIDIA's part is ≥ 150 ms on two of three large scenes, the bar this plan set for doing it. The core's phase
timers (`WPENGINE_TIMING`, read by `scene_load.py` as `b_gl_first` / `b_gl_repeat`; `--keep-pages --cold-caches
both,nv,lwe`, release, medians of 3, warm 9) split the driver's compiles and links into the pairs a build links first
and the ones it links again:

| scene (programs / pairs) | `cold_nv`: first / repeat | warm: first / repeat | `cold` build | warm build |
|---|---|---|---|---|
| 3042492564 (253 / 68) | 303 / 23 | 14 / 35 | 866 | 358 |
| 3163060610 (162 / 48) | 269 / 53 | 17 / 64 | 688 | 297 |
| 2388299037 (69 / 30) | 123 / 32 | 4 / 36 | 636 | 379 |

So the registry alone saves the repeats (23–53 ms of a first-ever load, 35–64 ms of every warm one); only parallel
links reach the first links' 123–303 ms.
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

- the owner has answered 2's and 4's fork questions, and what they chose is built and measured;
- then this file is deleted and its still-true facts moved to `scene-worker.md` / `scene-lwe-core.md`.
