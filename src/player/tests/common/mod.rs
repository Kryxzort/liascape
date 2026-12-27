//! Shared test harness for `gfx` integration tests (this task's `gfx_basic.rs`; later
//! tasks — effect shaders, layer composition, mpv textures — extend this module rather
//! than duplicating it).

pub mod come_up;
pub mod harness;
pub mod load;
pub mod pw;

use std::path::{Path, PathBuf};
use std::process::Command;

use glow::HasContext;
use liascape_player::gfx::{Gfx, Tex, shader_cache};

/// `LIASCAPE_REQUIRE_GPU`: set (any value but empty or `0`)
/// for a run that is *supposed* to have a GPU — a missing GPU-test precondition (no EGL
/// device, no `transitions/` catalogue) then fails the test loudly instead of printing
/// `SKIP` and passing. Unset (the default, e.g. the sandboxed `nix build` check phase), they
/// skip as before. Not covered on purpose: preconditions that aren't the GPU's — the opt-in
/// Wayland test (`LIASCAPE_PLAYER_TEST_WAYLAND`), a private PipeWire's binaries, python3 / the repo
/// for `credits`; ffmpeg is never a skip (`ensure_clip` panics without it).
pub const REQUIRE_GPU_ENV: &str = "LIASCAPE_REQUIRE_GPU";

/// Whether [`REQUIRE_GPU_ENV`] is on.
pub fn require_gpu() -> bool {
    std::env::var_os(REQUIRE_GPU_ENV).is_some_and(|v| !v.is_empty() && v != "0")
}

/// Record `test` as skipped for load the way `scripts/when-quiet.sh` does: a line in
/// `LIASCAPE_LOAD_SKIPS`, which `scripts/test-player.sh` names at the end of its run and counts as
/// INCOMPLETE (exit 75), never as a pass. `true` when recorded (the caller stops judging).
/// `false` on a retry (its first try failed for real) and outside `test-player.sh` (a bare
/// `cargo nextest run` would show a skip as a pass): the caller then fails with `why`.
#[allow(dead_code)]
pub fn skip_for_load(test: &str, why: &str) -> bool {
    use std::io::Write;
    let retry = std::env::var("NEXTEST_ATTEMPT")
        .ok()
        .and_then(|a| a.parse::<u32>().ok())
        .is_some_and(|a| a > 1);
    let Some(file) = std::env::var_os("LIASCAPE_LOAD_SKIPS").filter(|f| !f.is_empty()) else {
        return false;
    };
    if retry {
        return false;
    }
    let bin = std::env::var("NEXTEST_BINARY_ID").unwrap_or_else(|_| "?".into());
    let why = why.replace(['\t', '\n'], " ");
    let recorded = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&file)
        .and_then(|mut f| writeln!(f, "{bin} {test}\t{why}"))
        .is_ok();
    if recorded {
        println!("SKIPPED FOR LOAD: {test}: {why}");
    }
    recorded
}

/// Skip the calling test because a GPU-test precondition is missing: prints `SKIP:
/// <reason>` — or, under [`REQUIRE_GPU_ENV`], panics with it. Callers return right after.
pub fn skip_gpu(reason: &str) {
    if require_gpu() {
        panic!("{REQUIRE_GPU_ENV} is set but a GPU test would skip: {reason}");
    }
    println!("SKIP: {reason}");
}

/// NVIDIA's shader disk cache folder for the processes a test spawns in `root` (its own temp
/// dir). Every spawn helper sets it ([`private_shader_cache`]): left alone, a child inherits the
/// caller's `__GL_SHADER_DISK_CACHE_PATH` (a desktop's real cache, which `serve` and the scene
/// worker create and fill), and unsetting it only sends the driver to its default
/// `~/.cache/nvidia`, still the user's home. Guard `tests/api.rs`
/// `spawned_serve_never_inherits_the_shader_cache_path`.
#[allow(dead_code)]
pub fn shader_cache_dir(root: &Path) -> PathBuf {
    root.join("nv-shader-cache")
}

/// Point `cmd`'s NVIDIA shader cache at [`shader_cache_dir`]`(root)`.
#[allow(dead_code)]
pub fn private_shader_cache<'a>(cmd: &'a mut Command, root: &Path) -> &'a mut Command {
    cmd.env(shader_cache::PATH_ENV, shader_cache_dir(root))
}

/// The NVIDIA shader cache folder of this test process itself: [`PROCESS_SHADER_CACHE`] points
/// the process's own `__GL_SHADER_DISK_CACHE_PATH` here.
#[allow(dead_code)]
pub fn process_shader_cache_dir() -> PathBuf {
    std::env::temp_dir().join(format!("liascape-test-nv-{}", std::process::id()))
}

/// Not everything GL in a suite is a spawn a helper can configure: the test process makes its
/// own EGL contexts ([`headless_gl`], compiling real shaders), and `SourceHost` / `SceneSource`
/// spawn scene workers that inherit this process's environment. So before `main` (one thread,
/// no context yet: the only point where changing the environment is sound) every suite that
/// includes this module moves its own variable off the caller's cache. Created up front, so
/// the in-process driver caches as it would on a desktop, and removed at exit
/// ([`PROCESS_SHADER_CACHE_CLEANUP`]). LWE's shader text cache
/// ([`shader_cache::LWE_DIR_ENV`]) moves into the same folder: every player and worker a suite
/// spawns inherits it, and its default is the user's `~/.cache/liascape`. Guards `tests/api.rs`
/// `spawned_serve_never_inherits_the_shader_cache_path`,
/// `tests/scene.rs` `real_workers_keep_the_shader_cache_in_the_tests_dir`.
#[used]
#[unsafe(link_section = ".init_array")]
static PROCESS_SHADER_CACHE: extern "C" fn() = private_process_shader_cache;

/// Removes [`process_shader_cache_dir`] when the test process exits normally, so runs don't
/// pile compiled shaders up in the temp dir; its spawned players are gone by then
/// (`PR_SET_PDEATHSIG` or an explicit kill).
#[used]
#[unsafe(link_section = ".fini_array")]
static PROCESS_SHADER_CACHE_CLEANUP: extern "C" fn() = remove_process_shader_cache;

extern "C" fn private_process_shader_cache() {
    process_tmp::setup(); // temp_dir() below must already be this process's own root
    let dir = process_shader_cache_dir();
    let _ = std::fs::create_dir_all(&dir);
    // SAFETY: `.init_array` runs before `main`, with no other thread to read the environment.
    unsafe {
        std::env::set_var(shader_cache::PATH_ENV, &dir);
        std::env::set_var(shader_cache::LWE_DIR_ENV, dir.join("lwe"));
        // and none of the package's scene fonts (the devShell names the flake's): a font test sees
        // only its own fixture fonts
        std::env::remove_var(liascape_player::scene::fonts::DIRS_ENV);
    }
}

extern "C" fn remove_process_shader_cache() {
    let _ = std::fs::remove_dir_all(process_shader_cache_dir());
}

/// The process's own temp root (`TMPDIR` is moved into it before `main`, and it is removed at exit, pass or fail:
/// `src/test_tmp.rs`). Every `std::env::temp_dir()` of a test, or of a process it spawns, lands inside.
#[path = "../../src/test_tmp.rs"]
#[allow(dead_code)]
pub mod process_tmp;

/// Create a real, surfaceless [`Gfx`] for a test, or skip cleanly.
///
/// Returns `None` **only** when [`Gfx::new_offscreen`] fails (no EGL device at all — e.g.
/// a sandboxed `nix build` check phase with no `/dev/dri`), printing `"SKIP: no EGL
/// device"` plus the reason so a skipped run still says why ([`skip_gpu`]: under
/// `LIASCAPE_REQUIRE_GPU=1` it panics instead). On this machine (NVIDIA 595.84) it always
/// succeeds, so tests that call this genuinely exercise the GPU here — they are not
/// quietly skipped on the owner's box.
///
/// Callers: `let Some(gfx) = headless_gl() else { return };`
pub fn headless_gl() -> Option<Gfx> {
    match Gfx::new_offscreen() {
        Ok(gfx) => Some(gfx),
        Err(e) => {
            skip_gpu(&format!("no EGL device ({e})"));
            None
        }
    }
}

/// The effect catalogue's directory, or skip ([`skip_gpu`]) — the `transitions/` assets
/// aren't there (the `nix build` sandbox builds `src/player` alone).
pub fn catalogue_dir() -> Option<std::path::PathBuf> {
    let dir = liascape_player::gfx::Catalogue::resolve_dir();
    if dir.is_none() {
        skip_gpu(
            "no transitions/ directory resolved (LIASCAPE_TRANSITIONS_DIR unset, no \
             ~/.local/lib/liascape/transitions, no repo transitions/ found above the exe \
             or CARGO_MANIFEST_DIR)",
        );
    }
    dir
}

/// Read back one pixel of `tex` at `(x, y)` through a temporary FBO.
///
/// **Origin: GL bottom-left.** `(0, 0)` is the *bottom-left* corner of the texture, not
/// the top-left — this is `glReadPixels`'s native coordinate system, the same one
/// `gl_FragCoord` uses, and this function makes no attempt to flip it (unlike
/// [`liascape_player::gfx::Gfx::write_png`], which flips rows specifically because a PNG's own
/// convention is top-down). Every later task reading pixels back for assertions inherits
/// this origin — don't re-flip here and then get flipped again at the PNG layer.
pub fn read_rgba(gfx: &Gfx, tex: &Tex, x: u32, y: u32) -> [u8; 4] {
    let mut pixel = [0u8; 4];
    unsafe {
        let fbo = gfx.fbo(tex);
        gfx.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo.id));
        gfx.gl.read_pixels(
            x as i32,
            y as i32,
            1,
            1,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelPackData::Slice(Some(&mut pixel)),
        );
        gfx.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        gfx.gl.delete_framebuffer(fbo.id);
    }
    pixel
}

/// What [`ensure_clip`] generates. Every video is 1920×1080 @ 30 fps (but [`ClipSpec::Passes`]),
/// H.264 (`libx264`, `yuv420p`, tagged BT.709 limited range so mpv decodes with the same matrix
/// ffmpeg encoded with), in Matroska. Colours are built in `rgb24` first and converted once, so
/// the only colour error is the RGB→YUV→RGB round trip (plus mpv's output dither) —
/// that's what the ±3 colour tolerances in `tests/sources.rs` account for.
#[allow(dead_code)] // each integration-test binary compiles this module; not all use every variant
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ClipSpec {
    /// One solid colour for `secs`, with a stereo 48 kHz sine at `tone_hz`, peak
    /// amplitude `tone_dbfs` dBFS on both channels (PCM s16le, so the level is exact).
    Solid {
        rgb: [u8; 3],
        secs: f64,
        tone_hz: f64,
        tone_dbfs: f64,
    },
    /// `frames` frames; frame `n`'s top-left 64×64 block is `(n,n,n)`, the rest mid-grey
    /// `(128,128,128)` — for frame-exact seek checks. No audio. `n` survives the YUV round
    /// trip to within ±1 (neutral grey has no chroma, so only luma quantisation applies).
    FrameIndex { frames: u32 },
    /// [`ClipSpec::FrameIndex`]'s exact visual pattern, plus a stereo 48 kHz sine at
    /// `tone_hz`, −20 dBFS peak (a `b_has_audio`/onset-wait test needs a
    /// frame-marker-readable B that also has a real audio track — `FrameIndex` itself
    /// deliberately never does).
    FrameIndexWithAudio { frames: u32, tone_hz: f64 },
    /// A solid colour for `secs` whose audio track (stereo 48 kHz sine, −20 dBFS) lasts only
    /// `audio_secs` — a selected audio track that stops producing audio almost at once (the
    /// onset wait's "a source that never reports audio for long" case).
    ShortAudio {
        rgb: [u8; 3],
        secs: f64,
        audio_secs: f64,
    },
    /// A single 1920×1080 PNG of one colour (lossless RGB, no YUV involved).
    Image { rgb: [u8; 3] },
    /// Top half `top`, bottom half `bottom`, for `secs` — the orientation pin
    /// (`tests/sources.rs::source_texture_holds_image_top_at_t0`). No audio.
    SplitV {
        top: [u8; 3],
        bottom: [u8; 3],
        secs: f64,
    },
    /// `frames` frames at `fps`, `w`×`h`, every frame ONE uniform grey: frame `n` is
    /// `16 + 4·n` (`frames` ≤ 56, so 16…236), no audio — the torn-frame test: a
    /// composed picture that isn't uniform is a partial frame, a level that goes backwards
    /// (outside a loop wrap) is a stale texture, one off the ladder is uninitialised memory.
    /// [`flash_index`] decodes a pixel back to `n`.
    Flash {
        w: u32,
        h: u32,
        fps: u32,
        frames: u32,
    },
    /// ffmpeg's `testsrc2` (a moving pattern: every frame differs, so decode + upload cost
    /// what real content costs) at `w`×`h`, `fps`, `secs` long, no audio — the
    /// render-worker A/B (`tests/api.rs::bench_render_worker_ab`: 1080p30, 4K60, 1080p120).
    /// `ultrafast` CRF 23 instead of the near-lossless default: a 4K60 clip stays small and
    /// quick to make.
    TestSrc { w: u32, h: u32, fps: u32, secs: u32 },
    /// [`ClipSpec::TestSrc`] in a fixed `P B b B` GOP pattern (x264, 3 B-frames, no adaptive
    /// placement, B-pyramid: the middle B is a reference): every second frame is a
    /// non-reference one, evenly spaced — the frames `vd-lavc-skipframe=nonref` skips
    /// (`tests/api.rs::a_fast_speed_the_decoder_cant_sustain_skips_frames_evenly`).
    BFrames { w: u32, h: u32, fps: u32, secs: u32 },
    /// `frames` frames of ffmpeg's `testsrc` at 64×64 and `rate` (an ffmpeg rate: `60`,
    /// `24000/1001`), in the container `ext` names (`mkv`, `mp4`): a pass list's frames, whose
    /// stamps round the way each container's do (`tests/sources.rs`
    /// `every_pass_decodes_every_frame`). With `chirp`, one second of [`chirp`] as mono 48 kHz
    /// PCM (Matroska): every sample has one place in its pass.
    Passes {
        rate: &'static str,
        frames: u32,
        ext: &'static str,
        chirp: bool,
    },
    /// A solid colour for `secs` as WebM: VP9 (320×240, 30 fps, BT.709 limited range, tagged) and a stereo 48 kHz
    /// Opus sine at `tone_hz`, −20 dBFS.
    Webm { rgb: [u8; 3], secs: f64, tone_hz: f64 },
    /// An animated GIF (64×64, 10 fps) of `frames` frames alternating pure red and pure blue, colours its palette
    /// holds exactly.
    Gif { frames: u32 },
}

/// [`ClipSpec::Passes`]'s chirp, sample `i` of its one second: a sweep from 300 Hz up, at
/// 16000 of 32768 (ffmpeg rounds to the nearest step).
#[allow(dead_code)]
pub fn chirp(i: usize) -> i16 {
    let t = i as f64 / 48_000.0;
    (16_000.0 * (std::f64::consts::TAU * (300.0 * t + 400.0 * t * t)).sin()).round() as i16
}

/// [`ClipSpec::Flash`]'s frame index for a decoded pixel, if it is one: grey (channels within
/// ±3) and on the `16 + 4·n` ladder within ±1 (a neutral grey survives the YUV round trip
/// within ±1 — `docs/player/modules/sources.md` § Tests), so a step of 4 never decodes to a neighbour.
#[allow(dead_code)]
pub fn flash_index(px: [u8; 4]) -> Option<u32> {
    let [r, g, b, _] = px.map(i32::from);
    if (r - g).abs() > 3 || (g - b).abs() > 3 || !(15..=237).contains(&g) {
        return None;
    }
    let n = ((g - 16) as f64 / 4.0).round() as i32;
    ((g - (16 + 4 * n)).abs() <= 1).then_some(n.max(0) as u32)
}

#[allow(dead_code)]
fn hex(rgb: [u8; 3]) -> String {
    format!("0x{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

/// Serialises clip generation inside one test binary (tests run on parallel threads and
/// several may ask for the same clip at once).
#[allow(dead_code)]
static CLIP_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A synthetic WE scene folder for `liascape-scene-worker`'s synthetic renderer:
/// `<crate>/target/test-media/scenes/<name>/` with `project.json` (`type: scene`), a 16-byte
/// placeholder `scene.pkg`, a 1×1 `preview.png` of `spec.rgb` and `liascape-synthetic.json`
/// (`spec`). Rewritten on every call (temp dir + rename), serialised like clips.
#[allow(dead_code)]
pub fn synthetic_scene(
    name: &str,
    spec: &liascape_player::scene::synthetic::SyntheticSpec,
) -> std::path::PathBuf {
    let _guard = CLIP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/test-media/scenes");
    std::fs::create_dir_all(&root).expect("create target/test-media/scenes");
    let dir = root.join(name);
    let tmp = root.join(format!(".{name}.tmp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).unwrap();
    let project = serde_json::json!({
        "type": "scene",
        "title": format!("liascape-player synthetic scene {name}"),
        "file": "scene.json",
        "preview": "preview.png",
    });
    std::fs::write(tmp.join("project.json"), project.to_string()).unwrap();
    std::fs::write(tmp.join("scene.pkg"), [0u8; 16]).unwrap();
    std::fs::write(
        tmp.join("liascape-synthetic.json"),
        serde_json::to_vec_pretty(spec).unwrap(),
    )
    .unwrap();
    {
        let f = std::fs::File::create(tmp.join("preview.png")).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(f), 1, 1);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().unwrap();
        w.write_image_data(&spec.rgb).unwrap();
    }
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::rename(&tmp, &dir).unwrap();
    dir
}

/// Gives the scene folder `dir` (a [`synthetic_scene`]: its worker never reads the package) a real
/// `scene.pkg` whose `scene.json` has a `canvas`-sized scene and one image layer per `layers`
/// size, so the low-VRAM guard has an estimate for it (`scene::vram_estimate`); returns that
/// estimate (MiB).
#[allow(dead_code)] // not every test target uses every helper
pub fn give_estimated_package(dir: &std::path::Path, canvas: (u32, u32), layers: &[(u32, u32)]) -> f64 {
    use liascape_player::scene::{pkg, vram_estimate};
    let objects: Vec<serde_json::Value> = layers
        .iter()
        .map(|(w, h)| serde_json::json!({"image": "models/layer.json", "size": format!("{w} {h}")}))
        .collect();
    let scene = serde_json::json!({
        "general": {"orthogonalprojection": {"width": canvas.0, "height": canvas.1}},
        "objects": objects,
    });
    let bytes = serde_json::to_vec(&scene).unwrap();
    let tmp = dir.join(format!(".scene.pkg.tmp-{}", std::process::id()));
    std::fs::write(&tmp, pkg::build("PKGV0021", &[("scene.json", &bytes)])).unwrap();
    std::fs::rename(&tmp, dir.join("scene.pkg")).unwrap();
    vram_estimate::need_mib(dir).expect("the package's estimate")
}

/// A solid `rgb` 8×8 PNG at `<crate>/target/test-media/<name>.png` (a scene's `preview`
/// image in the crash-policy tests); written via a temp name + rename.
#[allow(dead_code)] // not every test target uses every helper
pub fn solid_png(name: &str, rgb: [u8; 3]) -> std::path::PathBuf {
    let _guard = CLIP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/test-media");
    std::fs::create_dir_all(&root).expect("create target/test-media");
    let path = root.join(format!("{name}.png"));
    let tmp = root.join(format!(".{name}.png.tmp-{}", std::process::id()));
    {
        let f = std::fs::File::create(&tmp).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(f), 8, 8);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().unwrap();
        w.write_image_data(&rgb.repeat(64)).unwrap();
    }
    std::fs::rename(&tmp, &path).unwrap();
    path
}

/// A `w`×`h` PNG at `<crate>/target/test-media/<name>.png` with pixel `(x, y)` (top-left origin)
/// = `at(x, y)`; written via a temp name + rename.
#[allow(dead_code)] // not every test target uses every helper
pub fn drawn_png(name: &str, (w, h): (u32, u32), at: impl Fn(u32, u32) -> [u8; 3]) -> PathBuf {
    let _guard = CLIP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/test-media");
    std::fs::create_dir_all(&root).expect("create target/test-media");
    let path = root.join(format!("{name}.png"));
    let tmp = root.join(format!(".{name}.png.tmp-{}", std::process::id()));
    let px: Vec<u8> = (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).flat_map(|(x, y)| at(x, y)).collect();
    {
        let f = std::fs::File::create(&tmp).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(f), w, h);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header().unwrap().write_image_data(&px).unwrap();
    }
    std::fs::rename(&tmp, &path).unwrap();
    path
}

/// Generate (once) a synthetic test clip into `<crate>/target/test-media/` with `ffmpeg`
/// from `PATH` and return its path. A clip is regenerated only when it's missing or its
/// `<name>.spec` stamp (the `Debug` form of `spec`) differs — so changing a spec under
/// the same name can't silently reuse stale media. Generation writes to a temp name and
/// renames into place, so a half-written file is never picked up.
///
/// Panics (failing the test, with ffmpeg's stderr) if `ffmpeg` is missing or fails —
/// callers check [`headless_gl`] first, so the GPU-less `nix build` sandbox skips before
/// ever getting here.
#[allow(dead_code)]
pub fn ensure_clip(name: &str, spec: ClipSpec) -> std::path::PathBuf {
    let _guard = CLIP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/test-media");
    std::fs::create_dir_all(&dir).expect("create target/test-media");
    let ext = match spec {
        ClipSpec::Image { .. } => "png",
        ClipSpec::Passes { ext, .. } => ext,
        ClipSpec::Webm { .. } => "webm",
        ClipSpec::Gif { .. } => "gif",
        _ => "mkv",
    };
    let out = dir.join(format!("{name}.{ext}"));
    let stamp = dir.join(format!("{name}.spec"));
    let want = format!("{spec:?}");
    if out.exists() && std::fs::read_to_string(&stamp).ok().as_deref() == Some(want.as_str()) {
        return out;
    }

    // Every video: build in rgb24, convert once to BT.709 limited-range yuv420p, and tag
    // the stream so the decoder (mpv) uses the same matrix.
    const TO_YUV: &str = "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p";
    let video_codec = [
        "-c:v",
        "libx264",
        "-preset",
        "veryfast",
        "-crf",
        "4",
        "-colorspace",
        "bt709",
        "-color_primaries",
        "bt709",
        "-color_trc",
        "bt709",
        "-color_range",
        "tv",
    ];
    let tmp = dir.join(format!("{name}.tmp-{}.{ext}", std::process::id()));
    let mut args: Vec<String> = ["-nostdin", "-hide_banner", "-loglevel", "error", "-y"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let mut push = |v: &[&str]| args.extend(v.iter().map(|s| s.to_string()));
    match spec {
        ClipSpec::Solid {
            rgb,
            secs,
            tone_hz,
            tone_dbfs,
        } => {
            let amp = 10f64.powf(tone_dbfs / 20.0);
            let ch = format!("{amp}*sin(2*PI*{tone_hz}*t)");
            push(&[
                "-f",
                "lavfi",
                "-i",
                &format!("color=c={}:s=1920x1080:r=30:d={secs}", hex(rgb)),
                "-f",
                "lavfi",
                "-i",
                &format!("aevalsrc={ch}|{ch}:s=48000:d={secs}"),
                "-vf",
                &format!("format=rgb24,{TO_YUV}"),
            ]);
            push(&video_codec);
            push(&["-c:a", "pcm_s16le"]);
        }
        ClipSpec::FrameIndex { frames } => {
            let secs = frames as f64 / 30.0;
            push(&[
                "-f",
                "lavfi",
                "-i",
                &format!("color=c=0x808080:s=1920x1080:r=30:d={secs}"),
                "-f",
                "lavfi",
                "-i",
                &format!("color=c=black:s=64x64:r=30:d={secs}"),
                "-filter_complex",
                &format!(
                    "[1]format=rgb24,geq=r=N:g=N:b=N[box];[0]format=rgb24[bg];\
                     [bg][box]overlay=0:0:format=rgb,format=rgb24,{TO_YUV}[v]"
                ),
                "-map",
                "[v]",
                "-frames:v",
                &frames.to_string(),
            ]);
            push(&video_codec);
        }
        ClipSpec::FrameIndexWithAudio { frames, tone_hz } => {
            let secs = frames as f64 / 30.0;
            let amp = 10f64.powf(-20.0 / 20.0);
            let ch = format!("{amp}*sin(2*PI*{tone_hz}*t)");
            push(&[
                "-f",
                "lavfi",
                "-i",
                &format!("color=c=0x808080:s=1920x1080:r=30:d={secs}"),
                "-f",
                "lavfi",
                "-i",
                &format!("color=c=black:s=64x64:r=30:d={secs}"),
                "-f",
                "lavfi",
                "-i",
                &format!("aevalsrc={ch}|{ch}:s=48000:d={secs}"),
                "-filter_complex",
                &format!(
                    "[1]format=rgb24,geq=r=N:g=N:b=N[box];[0]format=rgb24[bg];\
                     [bg][box]overlay=0:0:format=rgb,format=rgb24,{TO_YUV}[v]"
                ),
                "-map",
                "[v]",
                "-map",
                "2:a",
                "-frames:v",
                &frames.to_string(),
            ]);
            push(&video_codec);
            push(&["-c:a", "pcm_s16le"]);
        }
        ClipSpec::ShortAudio {
            rgb,
            secs,
            audio_secs,
        } => {
            let amp = 10f64.powf(-20.0 / 20.0);
            let ch = format!("{amp}*sin(2*PI*440*t)");
            push(&[
                "-f",
                "lavfi",
                "-i",
                &format!("color=c={}:s=1920x1080:r=30:d={secs}", hex(rgb)),
                "-f",
                "lavfi",
                "-i",
                &format!("aevalsrc={ch}|{ch}:s=48000:d={audio_secs}"),
                "-vf",
                &format!("format=rgb24,{TO_YUV}"),
            ]);
            push(&video_codec);
            push(&["-c:a", "pcm_s16le"]);
        }
        ClipSpec::Image { rgb } => {
            push(&[
                "-f",
                "lavfi",
                "-i",
                &format!("color=c={}:s=1920x1080", hex(rgb)),
                "-vf",
                "format=rgb24",
                "-frames:v",
                "1",
            ]);
        }
        ClipSpec::SplitV { top, bottom, secs } => {
            push(&[
                "-f",
                "lavfi",
                "-i",
                &format!("color=c={}:s=1920x540:r=30:d={secs}", hex(top)),
                "-f",
                "lavfi",
                "-i",
                &format!("color=c={}:s=1920x540:r=30:d={secs}", hex(bottom)),
                "-filter_complex",
                &format!("[0]format=rgb24[a];[1]format=rgb24[b];[a][b]vstack,{TO_YUV}[v]"),
                "-map",
                "[v]",
            ]);
            push(&video_codec);
        }
        ClipSpec::Flash { w, h, fps, frames } => {
            assert!(
                frames <= 56,
                "Flash: at most 56 frames (grey 16 + 4n ≤ 236)"
            );
            let secs = frames as f64 / fps as f64;
            // A 16×16 geq per frame, scaled up with `neighbor`: uniform, and cheap to make.
            push(&[
                "-f",
                "lavfi",
                "-i",
                &format!("color=c=black:s=16x16:r={fps}:d={secs}"),
                "-vf",
                &format!(
                    "format=rgb24,geq=r=16+4*N:g=16+4*N:b=16+4*N,\
                     scale={w}:{h}:flags=neighbor,format=rgb24,{TO_YUV}"
                ),
                "-frames:v",
                &frames.to_string(),
            ]);
            push(&video_codec);
        }
        ClipSpec::BFrames { w, h, fps, secs } => {
            push(&[
                "-f",
                "lavfi",
                "-i",
                &format!("testsrc2=s={w}x{h}:r={fps}:d={secs}"),
                "-t",
                &secs.to_string(),
                "-vf",
                TO_YUV,
                "-c:v",
                "libx264",
                "-preset",
                "veryfast",
                "-crf",
                "23",
                "-g",
                &(2 * fps).to_string(),
                "-x264-params",
                "bframes=3:b-adapt=0:b-pyramid=normal:scenecut=0",
                "-colorspace",
                "bt709",
                "-color_primaries",
                "bt709",
                "-color_trc",
                "bt709",
                "-color_range",
                "tv",
            ]);
        }
        ClipSpec::Passes {
            rate,
            frames,
            ext: _,
            chirp,
        } => {
            push(&["-f", "lavfi", "-i", &format!("testsrc=s=64x64:r={rate}")]);
            if chirp {
                push(&[
                    "-f",
                    "lavfi",
                    "-i",
                    "aevalsrc=16000/32768*sin(2*PI*(300*t+400*t*t)):s=48000:d=1",
                    "-map",
                    "0:v",
                    "-map",
                    "1:a",
                    "-c:a",
                    "pcm_s16le",
                ]);
            }
            push(&["-vf", TO_YUV, "-frames:v", &frames.to_string()]);
            push(&video_codec);
        }
        ClipSpec::Webm { rgb, secs, tone_hz } => {
            let ch = format!("0.1*sin(2*PI*{tone_hz}*t)");
            push(&[
                "-f",
                "lavfi",
                "-i",
                &format!("color=c={}:s=320x240:r=30:d={secs}", hex(rgb)),
                "-f",
                "lavfi",
                "-i",
                &format!("aevalsrc={ch}|{ch}:s=48000:d={secs}"),
                "-vf",
                &format!("format=rgb24,{TO_YUV}"),
                "-c:v",
                "libvpx-vp9",
                "-deadline",
                "realtime",
                "-cpu-used",
                "8",
                "-crf",
                "10",
                "-b:v",
                "0",
                "-colorspace",
                "bt709",
                "-color_primaries",
                "bt709",
                "-color_trc",
                "bt709",
                "-color_range",
                "tv",
                "-c:a",
                "libopus",
            ]);
        }
        ClipSpec::Gif { frames } => {
            push(&[
                "-f",
                "lavfi",
                "-i",
                "color=c=black:s=64x64:r=10",
                "-vf",
                "format=rgb24,geq=r='255*mod(N\\,2)':g=0:b='255*(1-mod(N\\,2))'",
                "-frames:v",
                &frames.to_string(),
                "-loop",
                "0",
            ]);
        }
        ClipSpec::TestSrc { w, h, fps, secs } => {
            push(&[
                "-f",
                "lavfi",
                "-i",
                &format!("testsrc2=s={w}x{h}:r={fps}:d={secs}"),
                "-t",
                &secs.to_string(),
                "-vf",
                TO_YUV,
                "-c:v",
                "libx264",
                "-preset",
                "ultrafast",
                "-crf",
                "23",
                "-g",
                &(2 * fps).to_string(),
                "-colorspace",
                "bt709",
                "-color_primaries",
                "bt709",
                "-color_trc",
                "bt709",
                "-color_range",
                "tv",
            ]);
        }
    }
    args.push(tmp.to_string_lossy().into_owned());

    let res = Command::new("ffmpeg")
        .args(&args)
        .output()
        .unwrap_or_else(|e| panic!("ensure_clip({name}): can't run ffmpeg from PATH: {e}"));
    assert!(
        res.status.success(),
        "ensure_clip({name}): ffmpeg failed ({}): {}\nargs: {args:?}",
        res.status,
        String::from_utf8_lossy(&res.stderr)
    );
    std::fs::rename(&tmp, &out).expect("rename generated clip into place");
    std::fs::write(&stamp, want).expect("write clip spec stamp");
    out
}
