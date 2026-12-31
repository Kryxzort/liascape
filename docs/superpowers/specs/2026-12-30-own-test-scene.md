# Liascape's own Wallpaper Engine test scene

Goal: one WE scene of our own whose features switch on one by one, captured in real WE, so a hermetic test can compare
our picture with WE's feature by feature. This settles what to build, so the Windows session only executes.

Sources: row ids are those of `docs/player/spikes/we-lwe-gap-audit.md` ("audit"); "coverage" is
`docs/player/spikes/we-coverage.md`; how WE is captured is `docs/player/spikes/we-proton.md` ("proton"). **[check]**
marks what nobody has verified about WE's editor; the session (§ 8) checks it before relying on it. Editor facts without
it come from WE 2.9.78's own files (its UI texts, default projects) or are counted over 106 Workshop scenes.

## 1. Five scenes

One scene can't hold everything: the camera, bloom and the 3D projection belong to the whole scene.

| Scene | Why apart | States to capture |
|---|---|---|
| `main` (2D, 1920 × 1080) | 24 toggles, each in its own cell | off, 24 alone, all on, two more signals for `t_audio` = 28 |
| `whole` (2D, 1920 × 1080) | each toggle changes the whole frame | off, 8 alone, a second `w_shake` and a second `w_anchor` = 11 |
| `hdr` (2D, 1920 × 1080) | WE turns HDR on only for a literal `bloom` and `hdr` `true`, never a bound one (`scene_is_fp16` in `scripts/dev/we_ref_tool.py`) | off, 2 alone = 3 |
| `space` (3D, 1920 × 1080) | needs a perspective camera; lights cross regions | off, 9 alone = 10 |
| `video` (2D, 640 × 360) | a video texture crashes WE under Proton (proton § Findings) | 1, on Windows |

1920 × 1080 is the capture window's own size, so nothing is rescaled. All scenes: camera parallax, shake and fade off,
zoom 1, no sound object, clear colour black, one backdrop layer (flat grey 24 / 255 with 1 px cell borders) that is
always on: the capture waits for a frame with light in it.

## 2. How a toggle works

- Each toggle is one bool user property, default `false`, and one group layer whose visibility is bound to it;
  everything of that feature hangs under the group. WE hides a hidden parent's children (G03), and 56 groups in Workshop
  scenes are bound this way (the editor's "Bind User Property"). No script is needed; should one be, the group's
  `visible` takes `export function update () { return engine.userProperties.<name>; }`.
- In `whole` a toggle binds the setting itself (`bloom`, `cameraparallax`, `camerashake`, `zoom`: library scenes bind
  all four) or an effect's `visible` (E41).
- Property keys are the names below: the editor's property dialog has a "Key" field (left alone it makes
  `newproperty1`).
- `toggles.json` beside the scenes holds, per toggle: its cell, states, shots, pointer, pass class, rows. The capture
  driver, the compare and the test all read it; nothing else repeats it.

## 3. `main`: layout

- 6 columns A–F by 4 rows 1–4 of 320 × 260 px cells. Column c and row r counted from 0: the cell's top left is (320 c,
  260 r) in frame px (y down), its centre (320 c + 160, 950 − 260 r) in scene units (y up).
- Content stays in the inner 288 × 228 px, a 16 px margin on each side. The bottom 40 px stay empty: the capture's clock
  strip and the 3 % the compare leaves out.
- No feature may leave its cell, by construction:
  - effects run on a layer no bigger than the inner cell, and end at that layer's quad;
  - particles have a fixed speed and lifetime, and speed × lifetime + size ends inside the inner cell;
  - bloom is off.
- And by measurement: `<toggle> alone` against `off` must be equal outside the cell, in WE's frames (checked at capture)
  and in ours (checked by the test). `all on` must equal each `alone` frame inside its cell. A toggle that fails either
  is moved to a scene of its own.

### The toggles

Class (§ 5): P pixels, B blobs, V values, S statistic. *Red* = rows not ported yet, expected to fail (§ 7).

| Cell (centre) | Property | What is in it | Rows | Class |
|---|---|---|---|---|
| A1 (160, 950) | `t_puppet` | puppet figure, two animation layers (one additive), a layer attached to a bone | G06, G08, G09, S26 | P |
| B1 (480, 950) | `t_ik` | an arm with an IK target; a strip with bone physics that has settled | coverage F3: IK (solver inferred), bone physics; P40. *Red*: physics, IK limits | P |
| C1 (800, 950) | `t_morph` | a puppet's blend shape and bone alpha | coverage F3: blend shapes, bone alpha (mixing inferred) | P |
| D1 (1120, 950) | `t_timeline` | squares with alpha / origin / angles / scale keys; loop, mirror, single, wrap, start paused, one timeline parented to another | G01, G02 | P |
| E1 (1440, 950) | `t_tree` | parent chains, a hidden parent, text and particles under a turned parent, turned layers of all nine alignments | G03, G04, G30, G31, P36 | P |
| F1 (1760, 950) | `t_tilt` | image, text and particles with `perspective`, turned about x and y, off z 0 | G20, G21, G22, E43 | P |
| A2 (160, 690) | `t_blend` | 32 swatches, `colorBlendMode` 0–31, over a colour ramp | E2, E27, E28 | P |
| B2 (480, 690) | `t_fx` | stock blur and colour effects on an image, a text and a group; clamped, unclamped and nearest sampling | T1, E3, E31, E32, E34, E41 | P |
| C2 (800, 690) | `t_compose` | compose layers with `copybackground` on / off, a layer read through `_rt_imageLayerComposite_…_a` / `_b`, one read before its place in the list, a `ledsource` layer | E30, E33, E46, G33 | P |
| D2 (1120, 690) | `t_pass` | our multi-pass effect: FBO formats, `fit`, `uvs: repeat`, `swap`, `copy`, two targetless passes; alpha to coverage, `alphawriting` | E23, E24, E26, E38, E39 | P |
| E2 (1440, 690) | `t_uniform` | readouts of the engine's shader values | E6, E7, E9–E12, E15, E16, C5 | V |
| F2 (1760, 690) | `t_shader` | readouts of our shader's odd annotations: string and bare-number defaults, broken `[COMBO]` JSON, `require`, a varying only the vertex unit declares, per-slot formats | E17–E20, E22, E45 | V |
| A3 (160, 430) | `t_move` | emitters with fixed values: speed, drag, gravity, oscillation, turbulence, periodic bursts, prewarm, every override | P1, P3, P4, P13, P15–P18, P32, P33, P39, P41 | B |
| B3 (480, 430) | `t_child` | static / follow / spawn / death children, scaled and turned, local and world-space | P2, P36. *Red*: follow children, scaled forces, turned static child (`docs/TODO.md`, "Scene compatibility leftovers") | B |
| C3 (800, 430) | `t_stock` | the stock-only operators, initializers and emitters, one small system each | P10, P22–P28, P34. *Red*: `layerimage`, vortex_v2, `controlpointangle`, cone | B |
| D3 (1120, 430) | `t_rope` | rope, ropetrail, spritetrail, upright and fixed sprites, both culled sides | P29, P30. *Red*: a spritetrail's mirrored texture | P |
| E3 (1440, 430) | `t_sheet` | particle sheets by lifetime and random frame; an image sheet | P8, P9, P38 | P; random frame S |
| F3 (1760, 430) | `t_colour` | still particles: fixed colours × `colorn`, colour change; a patch of 400 random ones | P5, P7, P12, P31; the patch P6, P7 | P; the patch S |
| A4 (160, 170) | `t_text` | our font: line breaks, both alignments, wrapping, row limit, ellipsis, padding, three sizes, accented and CJK characters | T2–T5, T10 | P |
| B4 (480, 170) | `t_textbox` | text background, outline, shadow, blur | T6, T7. *Red*: all | P |
| C4 (800, 170) | `t_script` | readouts of script results: events and their order, vectors, timers, layer calls, `createLayer`, `lookAtYaw`, modules | S1–S9, S19, S20, S22, S24–S26, S28–S35, S37–S39 | V |
| D4 (1120, 170) | `t_pointer` | layers that light up on enter / leave / down / click, a control point on the mouse, a cursor ripple, pointer readouts | S10, S23, E4, E5, P35, C5. *Red*: a puppet's `hitBox` | P, V |
| E4 (1440, 170) | `t_props` | text input, a combo with "0.5", a combo bound straight to a number, a condition on a slider, a binding to a missing property, a picked picture | U1, U4–U7, E40, S15 | P, V |
| F4 (1760, 170) | `t_audio` | bars of the 16 / 32 / 64 bands left and right, script buffers, an audio-driven emitter | E8, A1, A3–A5, S17, P20, P21 | V |

`t_props` also needs `p_text` (text input, "Abc"), `p_combo` (combo, "0.5"), `p_num` (slider 0–1, 0.25), `p_colour`
(colour, 1 0.5 0) and `p_picture` (picture, our card).

## 4. The other scenes

`whole` shows a test card: grey ramp, colour bars, a checker, four bright spots, a near and a far layer, readouts in the
middle. Never two toggles at once.

| Property | What | Rows | How it is judged |
|---|---|---|---|
| `w_bloom` (bool) | LDR bloom, tinted | E36, E37 | P |
| `w_parallax` (bool) | delay 0.1; the pointer goes to a corner by 0.3 s and stays | G10–G15, E1 | P; `g_ParallaxPosition` V |
| `w_shake` (bool) | speed 0, amplitude 5, roughness 0.5: a fixed offset; speed 1 as a second state | G16 | P |
| `w_zoom` (slider, 1; captured at 1.25) | `general.zoom` | G18 | P |
| `w_camera` (bool) | a camera object, panned and zoomed | G17 (a pass already; kept as a control) | P |
| `w_grade` (bool) | our colour-grading effect on a full-screen layer | E2, E41 | P |
| `w_clock` (bool) | `g_Daytime`, `engine.timeOfDay` and a script's `Date` as readouts | C1, S18 | V, against the capture's wall time |
| `w_anchor` (bool) | text at all nine anchors, captured in a 1920 × 800 and an 800 × 1080 window | G32, E9, E10, C5. *Red*: G32 | P |

`hdr`: `h_image` (brightness 0.5–4 swatches: E23, E35, E42) and `h_particle` (particle brightness: P11), both P. Values
below about 13 / 255 are left out: the capture has them in 8-bit linear (proton § The FP16 swap chain).

`space`: a room seen by a fixed camera, each toggle a whole-frame picture, all P except the readouts: `s_mesh` (G19,
G24, G25, E29: a lit mesh, one with REFLECTION and a normal map), `s_lights` (G26, E13: point, spot, tube, directional),
`s_shadow` and `s_cookie` (coverage F1), `s_volume` (coverage F2 volumetrics, G27 shape), `s_fog` (G28, E14), `s_skin`
(coverage F4: skinned and morphed), `s_sort` (G29), `s_data` (S37 `createModelData`, V for its script half). *Red*:
directional shadow cascades, volumetrics with shadow / cookie / fog, REFLECTION, `customsortorder`.

`video`: one layer with our clip and one whose clip a script pauses at 3 s (coverage `IVideoTexture`).

### Not covered, and why

| Rows | Why |
|---|---|
| G05, G17's path, G23, E25, P37 | already a pass against WE, or parity |
| G07 | the editor writes only its current model version; old ones exist only in old Workshop items |
| T8 | system fonts are the machine's, never the repo's; library scenes cover it |
| S11–S14 | media events need a media session; the capture has it off, and on Windows it would show the owner's |
| S16, S21, S36 across restarts, U8, and the live half of E37, E41, G15, P14, P19 | WE ignores a property change without its UI (proton § Answers 4), so only the value at load is captured. Our host tests keep the live half |
| A6, A7 and every sound row | no picture; needs WE's sound recorded (`docs/TODO.md`, "The audio piece") |
| C3, C6, C7, P38's seed | days of uptime, the desktop's cursor, pacing: not a frame |
| U2, U3, E21, E44, G34, P40 (particles) | no visible difference, or the same as a covered row |

## 5. What makes a frame comparable

**Scene time.** Shots are asked for at 2, 5 and 7 s. WE's clock is 0.1–1.1 s ahead of the request (proton § The scene
clock), so they land at 2.1–3.1, 5.1–6.1 and 7.1–8.1 s. Everything that moves by a timeline, a script or a sheet
therefore **holds** state A over 1.5–3.5 s, moves over 3.5–6.5 s and holds state B over 6.5–9 s. The first and last
shots then don't depend on the exact time; the middle one is compared at the time read from its clock strip. The driver
retakes a capture whose outer shots miss their hold.

| What | How it is made comparable |
|---|---|
| random particles (`t_move`, `t_child`, `t_stock`, `t_rope`) | every initializer has min = max, a point emitter, one burst at the start; places come from a control-point sequence, never a random draw. Nothing faster than 30 scene px/s, so one 30 fps frame is 1 px |
| turbulence, oscillation | fixed phase, frequency and scale (min = max) |
| boids, `random` rows, random frames | S: 400 still particles, never pixels |
| bone physics | judged at 7 s only, at rest |
| scripts | no `Math.random`, no `Date` outside `w_clock` |
| wall clock | V: the value against the capture's wall time, off by 2 s at most |
| audio | one steady signal per capture (110 Hz left, 1 kHz right, noise), started before WE; judged at 5 and 7 s, when the bars have settled |
| layer edges | WE draws with MSAA x8 (the capture's setting), our core without: `we-ref-capture.sh` gets `--msaa none`, and one `main` all-on capture at x8 is kept to know what the edges cost. Alpha to coverage (E39) needs x8, so `t_pass` keeps it |
| pointer | parked at the canvas centre, which is a cell border, except for `t_pointer` and `w_parallax` |

**Readouts.** Where a row is about a number, our effect `own_readout` draws it as bits, like the capture's clock strip:
16 rows of 14 px, each 18 cells of 16 px (lit guard, 16 bits, unlit guard) = 288 × 224 px. Shader values are written by
the shader, script values through its constants. `toggles.json` gives each row's name and range. This compares WE's
numbers exactly, whatever the blending around them.

**Pass lines**, per cell, at 1:1, starting values:

| Class | Passes when |
|---|---|
| P | mean absolute difference ≤ 2 / 255 and ≤ 0.5 % of the pixels off by more than 24 / 255; the middle shot 4 / 255 and 2 % |
| B | the same number of blobs, each centre within 3 px, width within 10 % |
| V | every guard reads, integers equal, fractions within 2 steps of 65 535; audio bars within 10 % |
| S | mean and 10th / 50th / 90th percentile of the measured quantity (hue, brightness, size, frame) inside WE's own range over 5 runs, widened by half that range |

Every state is captured three times (S: five). The final line is the larger of the starting value and twice WE's largest
difference between its own runs. A line is raised only with the cause written beside it in `toggles.json`.

## 6. Assets

All made by `scripts/dev/own_scene_assets.py` (to write; Pillow, fontTools, plain Python, ffmpeg for the clip), same
bytes on every run:

| File | Size | What |
|---|---|---|
| `own_card.png` | 512 × 512 | red = x, green = y, blue a checker, corner marks: shows place, turn, mirroring and sampling |
| `own_disc.png`, `own_dot.png` | 256 × 256, 32 × 32 | an alpha ramp; a hard white particle |
| `own_sheet.png`, `.gif` | 256 × 64, 4 frames | numbered by 1–4 bars |
| `own_figure.psd`, `.png` | 512 × 512 | body, three-part arm, hair strip. WE 2.9.78 imports a puppet from a PSD (limbs, joints, bones); the group and marker names it expects **[check]**. The PNG is for rigging by hand |
| `own_normal.png`, `own_mask.png`, `own_cookie.png` | 256 × 256 | bump, gradient, two-colour cookie |
| `own_font.ttf` | ~40 glyphs | block glyphs: letters, digits, "é", three CJK characters |
| `own_room.obj`, `own_bend.fbx` | under 1000 triangles | floor, cubes, sphere; a three-bone bar with one blend shape (Blender's exporter, run headless). The editor's file dialog takes `.obj` and `.fbx`; whether an FBX blend shape survives **[check]** |
| `own_clip.mp4` | 320 × 180, 12 s, 30 fps | the frame number as bits, one colour a second |
| `own_readout`, `own_passes`, `own_annot`, `own_grade` | text | our effects: `effect.json`, material, `.vert`, `.frag` |

The test signals of `t_audio` are generated at capture time and never committed.

**Keeping WE's files out.** The repo is public, and the editor does copy stock files into a project: every one of the
2157 uses of a stock effect in the 106 Workshop scenes ships that effect's `effect.json`, and 84 scenes ship stock
shaders. They can't just be deleted: WE keeps them at `assets/effects/<name>/shaders/effects/…`, the project needs them
at `shaders/effects/…`.

- `own_scene_assets.py strip <project>` moves every file whose content is also under WE's `assets/` out of the project
  and writes it down in `stock.json`: its path in the project, its path in `assets/`, its SHA-256, WE's version.
- `own_scene_assets.py stage <scene> <assets dir> <out>` builds the playable copy: links to our files plus the listed
  stock files from the machine's own WE install. The capture, the compare and the test only ever open a staged copy,
  outside the repo. A stock file whose hash differs (another WE version) is used and reported.
- `own_scene_assets.py check <project>` is the gate before a commit: every file is on the committed allow-list (our
  assets, and what the editor made from them), and none has the bytes, or for text the whitespace-stripped content, of a
  file under `assets/`. A copy can also come from another WE version (55 in the Workshop scenes did not match the
  install read), so a file at a stock path fails whatever its content.
- Text that needs a stock font names `fonts/NotoSans-Regular.ttf`: WE and our core find it in `assets/`, no copy.
- Never start from a preset or a template; build particle systems from an empty one.
- Left out: `shaders/blobs*`, backups, any preview not made by our script.
- The check also fails on a Windows user folder, an account name or a Workshop id in any file. Import from a neutral
  folder such as `C:\own-scene`. Never publish the scene to the Workshop.

## 7. Capture and test

### Capture

Proton on Linux is enough once the scenes exist, so Windows is needed only for the editor and `video`. The capture runs
the Windows install's own WE, its shader compiler and its fonts (proton § Trust). What it can't give: video textures,
media events, exact dark tones in `hdr`, and sound until the audio piece exists. One check of D3D11 against DXVK: the
session captures `main` all on in Windows, and it must meet the pass lines against Proton's. The editor's "Render Video"
offers a PNG sequence with a chosen FPS and duration; if frame n is scene time n / fps **[check]**, it gives Windows'
frames without a capture tool, `video`'s among them (it says it leaves out sound and interaction).

What works today, for one state (`$S` = the folder of staged scenes, `$W` = `~/.cache/liascape/we-ref`):

```bash
# a private copy with the clock strip: WE then never writes into the repo
python3 -I scripts/dev/we_ref_tool.py clock-inject $S/main $W/probe-scenes/own-main
scripts/dev/we-ref-capture.sh $W/probe-scenes/own-main --prop t_blend=true --tag t_blend-r1 --times 2,5,7 --docs -
# ours at the same scene times, whole frame, by eye
bash src/player/tests/onmachine/scene_we_compare.sh --dir $W/probe-scenes --refs $W/captures/t_blend-r1 \
    --only own-main --report-dir - --sbs-dir -
```

Tags `-r1` to `-r3`, not `--repeat`: its `r1/` folders aren't what the compare reads.

To add:

| Tool | Addition |
|---|---|
| `scripts/dev/own-scene.sh` (new) | `capture [scene [toggle]]`: stages, then every state of `toggles.json`, three runs, retakes; checks bleed, holds and WE's own spread; `expect`: cuts the cells into `expected/`; `compare`: ours against them, cell by cell, with a contact sheet |
| `we-ref-capture.sh` | `--size WxH` (`w_anchor`; the same as row G32's need), `--msaa` and `--click T` (`t_pointer`, by xdotool) |
| `--lwe-smoke` | `--click T`, and a real window size, not only the `--screen` hint, for `w_anchor` |
| `scene_we_compare.sh` | the crop to the window's aspect (G32) |
| the audio piece (`docs/TODO.md`) | a private PipeWire with a null sink for `t_audio`; until then `t_audio` is captured on Windows only |

Cost: 52 states × 3 runs, plus two more runs for the three toggles with an S part = 162 captures. Each takes about 26 s
(8.6 s to the first frame, 7 s of scene, up to 10 s to stop: proton § Answers 5), so a little over an hour, unattended,
under the test lock. A changed scene recaptures only its changed toggles.

### The hermetic test

- **Where:** `src/player/tests/fixtures/own-scene/`: `toggles.json`, one folder per scene,
  `expected/<scene>/<state>-<shot>.png` (`main`: the 320 × 260 cell only; the others: the frame without its bottom 3 %),
  `stock.json`, and `expected/manifest.json` (WE's version, scene times, measured spread).
- **Size:** at most 10 MB in all, checked by `own_scene_assets.py check`. `main` is 28 × 3 small crops of flat art; if
  the full frames of the other scenes pass the budget, they are stored at half size and compared at half size.
- **Harness:** a new `src/player/tests/own_scene.rs` runs the built worker's `--lwe-smoke` once per state, with
  `--prop`, `--shots` at the manifest's scene times, `--shot-width 1920`, `--screen 1920x1080` (`w_anchor`: its two window
  sizes, the shot as wide as the window), `--unpaced` (except `video`), and `WPENGINE_PARTICLE_SEED=7`; `t_audio` adds `--tone` and `--tone-channel`, `t_pointer` and `w_parallax`
  `--pointer`. It uses `tests/common`'s private folders and compares in Rust with the classes of § 5. Not
  `host_api_test`: that one tests the core's API on tiny scenes, and has no pictures from WE.
- **WE's assets:** the stock shaders and script classes are WE's and never in the repo, so the test stages its scenes
  from a WE install (`scene::assets::resolve`) and skips without one. `scripts/test-player.sh --nightly` sets
  `LIASCAPE_REQUIRE_OWN_SCENE=1` (to add), under which a skip is a failure. (`LIASCAPE_REQUIRE_SCENES=1` won't do: it
  also demands Workshop scenes, and no script sets it.)
- **WE's version:** the stock files differ between versions, and one machine can hold two installs (the capture takes
  the Windows one, `resolve` Steam's on Linux). The nightly run points `LIASCAPE_WE_ASSETS_DIR` at the version in the
  manifest; on another one the test runs and a failure names both versions first.
- **Red list:** a toggle's *red* parts are layers of their own, listed in `toggles.json` with their row and rectangle
  and left out of the verdict. The test fails when one starts to pass, so the list only shrinks.
- **RED first:** before the test counts, each toggle is shown to fail once with its feature broken (its group hidden).
- **Run time:** by day one run, `main` all on, which judges 24 cells at once. Nightly: all 52 states and `video`. A
  state is a cold scene build plus 8 s of frames at a few ms each; expected to be a few minutes in all, measured when it
  is built.

## 8. The session

Before Windows, on Linux (an ordinary task): the asset script and its check, our four effects tried in our own renderer,
`toggles.json`, `own-scene.sh` tried on a dummy scene, and a first scene file for each scene written by script. Put all
of it in one folder the session can read.

Two ways to build, chosen in step 3. **Scripted**: a script writes the layers into the scene file, the editor opens and
saves it. **By hand**: every layer is made in the editor. The order below holds for both. After every step: save, run
the file check, copy the project to a dated folder. **P** = a person may have to do it, because it is drawing or
dragging in the editor's canvas; the Claude session tries it first and says so.

1. Note WE's and the editor's version. Make an empty 1920 × 1080 scene, import `own_card.png`, save. *Check:* the files
   it wrote, and any path or account name in them. Default projects hold `project.json`, `scene.json`, `materials/`,
   `models/` and each picture beside its `.tex`; no Workshop package had a drive path in its JSON.
2. Make one group with one layer, bind the group to a property with the key `t_blend`, add one stock effect, save. Run
   `strip`, `stage` and the file check on it: the staged copy must look the same. Open it with
   `wallpaper64.exe -control openWallpaper -file <project.json> -playInWindow Ref`, off and on. *Check:* the layer
   appears only when on.
3. Open the script-made `main` in the editor, save it, compare the files. *Check:* no layer, binding, effect or script
   lost. This decides scripted or by hand, toggle by toggle.
4. Readouts and text: `t_uniform`, `t_shader`, `t_script`, `t_props`, `t_text`, `t_textbox`. *Check (every toggle from
   here on):* alone it draws only inside its cell, off it draws nothing, the editor's log has no error. **Stopping here
   leaves a usable scene**: numbers for the rows no Workshop scene shows.
5. Pictures and effects: `t_blend`, `t_fx`, `t_compose`, `t_pass`, `t_tree`, `t_tilt`, `t_timeline`. *Check:* timelines
   hold over 1.5–3.5 and 6.5–9 s.
6. Particles: `t_move`, `t_child`, `t_stock`, `t_rope`, `t_sheet`, `t_colour`. *Check:* two starts give the same
   picture, but for the random patches.
7. `t_pointer`, `t_audio`. *Check:* each layer reacts to its own event; the bars move to a tone played on the PC.
8. `whole`, then `hdr`. *Check:* `hdr`'s file has `bloom` and `hdr` as plain `true`.
9. `space`. *Check:* `own_bend.fbx` keeps its bones and blend shape; which fog settings can be bound (no Workshop scene
   binds one): an unbindable one gets a second copy of the scene.
10. Puppets, **P**: `t_puppet`, `t_morph`, `t_ik`: mesh, bones, weights, animations, the blend shape, the IK target, the
    physics strip. Try `own_figure.psd` first: it may bring mesh and bones by itself, leaving weights and animations.
    Last because the editor alone writes the model file. *Check:* the pose holds; the strip rests by 7 s.
11. `video`: import the clip, capture it here with "Render Video" as PNGs, else a window capture. *Check:* the bits in
    the frame give the clip's position.
12. Capture `main` all on and `t_audio` here too, in a 1920 × 1080 window. Save lossless PNGs.
13. Final file check on all five projects, then copy the projects and captures to the folder of step 0.

Back on Linux: the projects into the fixtures folder, `own-scene.sh capture`, every contact sheet looked at, `expect`,
the test. A row that passes or fails there gets its verdict in the audit.

## 9. Questions for the owner

1. **May a script write the parts of the scene that would only be typing in the editor**, with WE's editor opening and
   saving the result? Recommended: yes. There are hundreds of layers (32 blend swatches alone), WE still draws every
   expected frame, and step 3 proves the editor accepts it.
2. **Will you do the puppet steps (step 10) if the session can't?** WE may read mesh and bones from our PSD; weights,
   animations and physics are set in the editor's canvas. Recommended: yes. Otherwise those three toggles are left out
   and puppets stay checked by library scenes only.
3. **Should what only this scene uses be ported when it shows a difference** (text outline and shadow, bone physics,
   vortex_v2)? No library scene has them. Recommended: yes, but after every row a library scene uses; until then they
   stay on the red list.
4. **Up to 10 MB of scenes and pictures in the public repo?** Recommended: yes. The test then works in any clone with WE
   installed.
