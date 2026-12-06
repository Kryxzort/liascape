//! `liascape-scene-worker --prewarm <scene dir> [--parent-pid P] [--assets <dir>] [--steam <dir>]
//! [--props <JSON object>]`: build a scene once, offscreen, so both shader caches hold its work
//! (`docs/player/modules/scene-worker.md` § The prewarm), then exit. The player runs it
//! (`worker::prewarm`) for the scenes it expects to play; a later first apply of the scene then
//! skips the core's text passes, glslang + SPIRV-Cross and the driver's compile and link.
//!
//! It loads the way a scene worker does (the same user properties, the same low-priority
//! context, the same cache dirs and environment) and renders the build's first frame into a 1×1
//! target; no ring, no audio, no frames after it. A scene whose warm mark is there
//! (`scene::warm`) ends before any GL work. Prints one JSON line: `{"ok": true, "warm": bool,
//! "load_ms"?, "build_ms"?}` or `{"ok": false, "error"}` (exit 1).

use std::path::{Path, PathBuf};

use liascape_player::gfx::shader_cache;
use liascape_player::scene::warm;
use serde_json::{Map, Value, json};

/// The warm mark's key for a load of `dir` by this worker.
pub fn key(dir: &Path, assets: Option<&Path>, props: &Map<String, Value>) -> String {
    #[cfg(feature = "lwe")]
    let core = super::lwe::core_path();
    #[cfg(not(feature = "lwe"))]
    let core: Option<PathBuf> = None;
    warm::key(
        dir,
        assets,
        props,
        core.as_deref(),
        &warm::driver(),
        &warm::cache_env(),
    )
}

/// After a scene's load: its shader work is in the caches now, so a prewarm of it has nothing
/// to do — if the scene is still the version built (`built`: its key taken before the load;
/// `scene::warm::mark_built`). Never fails the load.
pub fn mark_loaded(built: &str, dir: &Path, assets: Option<&Path>, props: &Map<String, Value>) {
    if let Some(d) = shader_cache::lwe_dir_from_env()
        && let Err(e) = warm::mark_built(&d, built, &key(dir, assets, props))
    {
        elog!("prewarm: can't leave the warm mark: {e}");
    }
}

fn done(v: Value) -> ! {
    let ok = v["ok"] == json!(true);
    println!("{v}");
    // `_exit`: a scene may have started its video threads (scenes.md § Worker host lifecycle)
    unsafe { libc::_exit(if ok { 0 } else { 1 }) }
}

pub fn run(args: &[String], knobs: &super::Knobs) -> ! {
    let mut dir = None;
    let mut parent: Option<i32> = None;
    let mut assets = None;
    let mut steam = None;
    let mut props = Map::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--prewarm" => dir = it.next().map(PathBuf::from),
            "--parent-pid" => parent = it.next().and_then(|v| v.parse().ok()),
            "--assets" => assets = it.next().map(PathBuf::from),
            "--steam" => steam = it.next().map(PathBuf::from),
            "--props" => match it.next().map(|v| serde_json::from_str::<Value>(v)) {
                Some(Ok(Value::Object(m))) => props = m,
                _ => done(json!({"ok": false, "error": "--props takes a JSON object"})),
            },
            other => done(json!({"ok": false, "error": format!("unknown argument {other:?}")})),
        }
    }
    let Some(dir) = dir else {
        done(json!({"ok": false, "error": "--prewarm needs a scene folder"}))
    };
    if let Some(parent) = parent {
        unsafe {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            if libc::getppid() != parent {
                std::process::exit(3);
            }
        }
    }
    super::skip_core_handler();
    // work nobody waits for: behind every other process, a playing scene's worker included
    unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 19) };
    let key = key(&dir, assets.as_deref(), &props);
    let cache = shader_cache::lwe_dir_from_env();
    if cache.as_deref().is_some_and(|c| warm::is_warm(c, &key)) {
        done(json!({"ok": true, "warm": true}))
    }
    if knobs.prewarm_sleep_ms > 0 {
        std::thread::sleep(std::time::Duration::from_millis(knobs.prewarm_sleep_ms));
    }
    let synthetic = std::env::var("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES").as_deref() == Ok("1")
        && dir.join("liascape-synthetic.json").is_file();
    let r = if synthetic {
        // the test scenes compile nothing: only the mark is theirs
        Ok(json!({"ok": true, "warm": false}))
    } else {
        build(&dir, assets.as_deref(), steam.as_deref(), &props)
    };
    match r {
        Ok(v) => {
            // `key` was taken before the build: a scene changed meanwhile isn't marked
            let now = self::key(&dir, assets.as_deref(), &props);
            if let Some(c) = &cache
                && let Err(e) = warm::mark_built(c, &key, &now)
            {
                elog!("prewarm: can't leave the warm mark: {e}");
            }
            done(v)
        }
        Err(e) => done(json!({"ok": false, "error": e})),
    }
}

#[cfg(feature = "lwe")]
fn build(
    dir: &Path,
    assets: Option<&Path>,
    steam: Option<&Path>,
    props: &Map<String, Value>,
) -> Result<Value, String> {
    use liascape_player::gfx::{Gfx, OffscreenOpts, Priority};
    // as `run_renderer`: NVIDIA keeps nothing unless its cache folder exists before the context
    let _ = shader_cache::ensure_from_env();
    let gfx = Gfx::new_offscreen_with(OffscreenOpts {
        priority: Some(Priority::Low),
        robust: true,
    })
    .map_err(|e| format!("no GPU context ({e})"))?;
    let (video_hwdec, _) = super::video_hwdec(&gfx);
    let opts = super::render::LoadOpts {
        dir,
        assets,
        steam_dir: steam,
        properties: props,
        screen: (0, 0),
        video_hwdec,
    };
    let scene = super::render::LweScene::load(&gfx, &opts, None, |name, r| {
        if let Err(e) = r {
            elog!("prewarm: property {name}: {e}");
        }
    })?;
    let (load_ms, build_ms) = (scene.load_ms, scene.build_ms);
    let v = json!({"ok": true, "warm": false, "load_ms": load_ms, "build_ms": build_ms});
    // kept until `_exit`, as the worker's own quit does: never torn down under its video threads
    std::mem::forget(scene);
    std::mem::forget(gfx);
    Ok(v)
}

#[cfg(not(feature = "lwe"))]
fn build(
    _: &Path,
    _: Option<&Path>,
    _: Option<&Path>,
    _: &Map<String, Value>,
) -> Result<Value, String> {
    Err("liascape-scene-worker was built without LWE (cargo feature `lwe`)".into())
}
