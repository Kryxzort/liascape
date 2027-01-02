//! liascape-player CLI entry point.
//!
//! ```text
//! liascape-player --version
//! liascape-player serve [--clock real|stepped] [--ao <mpv ao>] [--socket <path>]
//!                 [--log-level error|warn|info|debug|trace] [--restore [--session-start]
//!                 [--switch-follows <outputs>]] [--debug]
//!                 [--no-supervise] [--render-worker on|off]          (Wayland outputs)
//! liascape-player serve --headless [--outputs 1920x1080@60[,…]] [--redraw-policy content|every_tick]
//!                 [same options]
//! liascape-player ctl <verb> ['<json args>']
//! liascape-player ctl subscribe <prefix…>
//! ```
//!
//! `serve` without `--headless` draws on every `wl_output` of `$WAYLAND_DISPLAY` (`docs/player/modules/wayland.md`).
//! `ctl` is the command API's client (`docs/player/modules/command-api.md`).
//!
//! `serve` is **supervised** by default (`supervise.rs`, `docs/player/modules/persistence.md` § Supervisor): this
//! process stays a small supervisor and runs the compositor as a child
//! (`serve --supervised …`), restarting it with `--restore` after a crash. `--no-supervise`
//! runs the compositor in this process (tests that don't test supervision). `--restore`
//! restores `<state>/snapshot.json` (`docs/player/modules/persistence.md`); `--session-start` with it marks a session
//! start (boot / `liascape restore`): each restored program starts per its `start_mode`
//! (`docs/player/modules/programs.md` § Playlist start and resume points) — the supervisor gives it to its first child only, never
//! to a restart. `--switch-follows <outputs>` (`out:*`, `outs:<group>`) says the caller switches those outputs at
//! once: what they showed is restored but not opened, unless that switch fails or shows nothing within a second;
//! the first child's too. Exit codes: 0 clean, 1 refused at startup (never retried — e.g. already running), 2 usage, 3 compositor connection lost
//! mid-run (restarted when supervised), 4 the supervisor gave up (5 real crashes in 60 s,
//! or the compositor/EGL never became available), 5 compositor/EGL not available *yet*
//! (retried with backoff when supervised, `docs/player/modules/persistence.md` § Supervisor).
//! `--supervised` / `--restarted <spec>` are internal (the supervisor passes them).

use std::process::ExitCode;

use liascape_player::log::Level;
use liascape_player::runtime::{ClockMode, ServeOpts, Supervised, serve};
use liascape_player::supervise::{self, RestartInfo};

const SERVE_USAGE: &str = "usage: liascape-player serve [--headless [--outputs WxH@HZ[:MAKE:MODEL][,…]] \
                           [--redraw-policy content|every_tick]] [--clock real|stepped] \
                           [--ao <mpv ao>] [--socket <path>] \
                           [--log-level error|warn|info|debug|trace] [--restore [--session-start] \
                           [--switch-follows <outputs>]] \
                           [--no-supervise] [--debug] [--render-worker on|off]";

fn serve_main(args: &[String]) -> ExitCode {
    let mut headless = false;
    let mut outputs_given = false;
    let mut outputs = "1920x1080@60".to_string();
    let mut clock = ClockMode::Real;
    let mut ao = None;
    let mut socket = None;
    let mut level = Level::Info;
    let mut restore = false;
    let mut session_start = false;
    let mut switch_follows = None;
    let mut no_supervise = false;
    let mut supervised = false;
    let mut restarted = None;
    let mut redraw_content = false;
    let mut debug = false;
    let mut render_worker: Option<bool> = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut val = |name: &str| -> Result<String, String> {
            it.next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        let r: Result<(), String> = (|| {
            match a.as_str() {
                "--headless" => headless = true,
                "--outputs" => {
                    outputs = val("--outputs")?;
                    outputs_given = true;
                }
                "--clock" => {
                    clock = match val("--clock")?.as_str() {
                        "real" => ClockMode::Real,
                        "stepped" => ClockMode::Stepped,
                        other => return Err(format!("--clock {other:?}: expected real|stepped")),
                    }
                }
                "--ao" => ao = Some(val("--ao")?),
                "--restore" => restore = true,
                "--session-start" => session_start = true,
                "--switch-follows" => switch_follows = Some(val("--switch-follows")?),
                "--no-supervise" => no_supervise = true,
                "--supervised" => supervised = true,
                "--restarted" => restarted = Some(RestartInfo::parse(&val("--restarted")?)?),
                "--redraw-policy" => {
                    redraw_content = match val("--redraw-policy")?.as_str() {
                        "content" => true,
                        "every_tick" => false,
                        other => {
                            return Err(format!(
                                "--redraw-policy {other:?}: expected content|every_tick"
                            ));
                        }
                    }
                }
                "--debug" => debug = true,
                "--render-worker" => {
                    let v = val("--render-worker")?;
                    render_worker = Some(
                        liascape_player::runtime::parse_on_off(&v)
                            .ok_or_else(|| format!("--render-worker {v:?}: expected on|off"))?,
                    );
                }
                "--socket" => socket = Some(std::path::PathBuf::from(val("--socket")?)),
                "--log-level" => {
                    let l = val("--log-level")?;
                    level = serde_json::from_value(serde_json::json!(l)).map_err(|_| {
                        format!("--log-level {l:?}: expected error|warn|info|debug|trace")
                    })?;
                }
                other => return Err(format!("unknown option {other:?}")),
            }
            Ok(())
        })();
        if let Err(e) = r {
            eprintln!("liascape-player serve: {e}\n{SERVE_USAGE}");
            return ExitCode::from(2);
        }
    }
    if !headless && outputs_given {
        eprintln!(
            "liascape-player serve: --outputs only applies with --headless (Wayland outputs come \
             from the compositor)\n{SERVE_USAGE}"
        );
        return ExitCode::from(2);
    }
    if !headless && redraw_content {
        eprintln!(
            "liascape-player serve: --redraw-policy only applies with --headless (Wayland outputs \
             always use the content policy)\n{SERVE_USAGE}"
        );
        return ExitCode::from(2);
    }
    if restarted.is_some() && !supervised {
        eprintln!(
            "liascape-player serve: --restarted is internal (the supervisor passes it)\n{SERVE_USAGE}"
        );
        return ExitCode::from(2);
    }
    let outputs = match liascape_player::headless::parse_outputs(&outputs) {
        Ok(o) => o,
        Err(e) => {
            eprintln!("liascape-player serve: {e}\n{SERVE_USAGE}");
            return ExitCode::from(2);
        }
    };
    if !no_supervise && !supervised {
        // The supervisor: nothing but fork + exec + wait from here on (no thread, no EGL,
        // no PipeWire, no socket).
        let (child, first) = supervise::split_first_only(args);
        return supervise::run(
            child,
            restore,
            first,
            &liascape_player::paths::state_dir(),
        );
    }
    if supervised {
        // Exec'd as /proc/self/exe: comm would be "exe".
        unsafe { libc::prctl(libc::PR_SET_NAME, c"liascape-player".as_ptr()) };
    }
    // SAFETY: the compositor is still single-threaded here (no runtime, bus thread or libmpv
    // yet); every PipeWire stream this process connects — the bus loopback, the meter, mpv's
    // AOs, and the scene workers it spawns with this environment — is an async node.
    unsafe { liascape_player::audio::bus::set_async_streams_env() };
    let opts = ServeOpts {
        outputs,
        clock,
        ao,
        own_socket_dir: socket.is_none() && liascape_player::paths::socket_is_default(),
        socket: socket.unwrap_or_else(liascape_player::paths::socket),
        state_dir: liascape_player::paths::state_dir(),
        log_level: level,
        wayland: !headless,
        restore,
        session_start,
        switch_follows,
        supervised: supervised.then(|| Supervised {
            pid: unsafe { libc::getppid() } as u32,
            restart: restarted,
        }),
        redraw_content,
        debug,
        render_worker: liascape_player::runtime::render_worker_enabled(render_worker),
    };
    match serve(opts) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("liascape-player serve: {e}");
            ExitCode::from(e.exit_code())
        }
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version") => {
            println!("liascape-player {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some("serve") => serve_main(&args[1..]),
        Some("ctl") => liascape_player::ctl::main(&args[1..]),
        Some("scene-check") => scene_check(&args[1..]),
        Some("scene-loudness") => scene_loudness(&args[1..]),
        Some("scene-vram-estimate") => scene_vram_estimate(&args[1..]),
        Some("health") => {
            // `hello.health` for when no player runs (no render worker here: no hwdec interop);
            // the backend's capability report (/health/features) reads it, exit 0
            let out = serde_json::json!({
                "effects": liascape_player::health::effects_here(),
                "vram": liascape_player::health::vram_here(),
                "automute": liascape_player::health::automute_here(),
                "bus": liascape_player::health::bus_here(),
                "realtime": liascape_player::health::realtime_json(None, &[]),
            });
            println!("{out}");
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!(
                "usage: liascape-player --version | liascape-player serve [--headless …] | liascape-player ctl \
                 <verb> ['<json args>'] | liascape-player scene-check [--assets <dir>] | liascape-player \
                 scene-loudness <scene dir> [--assets <dir>] [--props '<json>'] [--model lwe|we] \
                 [--seed-seconds S] [--horizon S] [--cache <dir>|--no-cache] [--sound-props] | liascape-player \
                 scene-vram-estimate <scene dir>… | liascape-player health"
            );
            ExitCode::from(2)
        }
    }
}

/// `liascape-player scene-vram-estimate <scene dir>…` — what each scene's worker will use of video
/// memory, estimated from its files (`scene::vram_estimate`): one JSON line per folder, `{path,
/// need_mib, parts}` or `{path, error}`. Exit 0, 1 = some folder had no estimate, 2 = usage.
fn scene_vram_estimate(args: &[String]) -> ExitCode {
    use liascape_player::scene::vram_estimate;
    if args.is_empty() || args.iter().any(|a| a.starts_with('-')) {
        eprintln!("usage: liascape-player scene-vram-estimate <scene dir>…");
        return ExitCode::from(2);
    }
    let mut code = ExitCode::SUCCESS;
    for dir in args {
        let line = match vram_estimate::parts(std::path::Path::new(dir)) {
            Ok(p) => serde_json::json!({
                "path": dir,
                "need_mib": p.need_mib().round(),
                "parts": {
                    "textures_mib": p.textures_mib, "video_mib": p.video_mib,
                    "composites_mib": p.composites_mib, "text_mib": p.text_mib,
                    "effect_fbos_mib": p.effect_fbos_mib, "scene_mib": p.scene_mib,
                    "particles_mib": p.particles_mib, "videos": p.videos,
                },
            }),
            Err(e) => {
                code = ExitCode::from(1);
                serde_json::json!({"path": dir, "error": e.to_string()})
            }
        };
        println!("{line}");
    }
    code
}

/// `liascape-player scene-loudness <scene dir> [--assets <dir>] [--props '<json>'] [--model lwe|we]
/// [--seed-seconds S] [--horizon S] [--cache <dir>|--no-cache]` — the OFFLINE loudness estimate of
/// a WE scene (`scene::loudness_estimate`; docs/player/modules/scene-loudness.md §"Scene loudness" →
/// "Offline estimate"): one JSON object `{path, estimated: true, model, fingerprint, lufs,
/// lufs_if_coherent, peak_dbfs, audible_s, horizon_s, state, seed {weight_s, state}, confidence
/// {level, notes}, sounds, files, cache, ms}` — `state`/`seed.state` are the live learner's
/// `state_json` shape (a `loudness_seed`).
/// `--props` = the item's `scene_props` (name → value) over project.json's defaults; `--model`
/// `lwe` (default: what liascape-player plays — LWE with fork patch 0018, WE's rules) or `we`
/// (the same plan; another fingerprint prefix). `--assets` = WE's
/// assets dir for sounds the scene takes from it (else resolved like `scene-check`). Per-file
/// stats are cached (`$XDG_CACHE_HOME/liascape/scene-loudness`), so a re-estimate is a re-mix.
/// `--horizon S` simulates exactly the first S s of play (validation against a recording).
/// `--sound-props`: only `{path, sound_props: [name]}`, the user properties its sounds are bound to
/// (nothing is decoded: it answers at once for a scene never measured).
/// Exit 0, 1 = not a scene / unreadable (the error as `{path, error}`), 2 = usage.
fn scene_loudness(args: &[String]) -> ExitCode {
    use liascape_player::scene::loudness_estimate as le;
    let usage = || {
        eprintln!(
            "usage: liascape-player scene-loudness <scene dir> [--assets <dir>] [--props '<json>'] \
             [--model lwe|we] [--seed-seconds S] [--horizon S] [--cache <dir>|--no-cache] [--sound-props]"
        );
        ExitCode::from(2)
    };
    let (mut dir, mut assets, mut opts) = (None, None, le::Opts::default());
    let mut cache_dir = le::Cache::default_dir();
    let mut sound_props = false;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--assets" => assets = it.next().map(std::path::PathBuf::from),
            "--props" => match it
                .next()
                .map(|v| serde_json::from_str::<serde_json::Value>(v))
            {
                Some(Ok(serde_json::Value::Object(m))) => opts.props = Some(m),
                _ => {
                    eprintln!("liascape-player scene-loudness: --props needs a JSON object");
                    return ExitCode::from(2);
                }
            },
            "--model" => match it.next().and_then(|m| le::Model::parse(m)) {
                Some(m) => opts.model = m,
                None => return usage(),
            },
            "--seed-seconds" => match it.next().and_then(|v| v.parse::<f64>().ok()) {
                Some(s) if s > 0.0 => opts.seed_s = s,
                _ => return usage(),
            },
            "--horizon" => match it.next().and_then(|v| v.parse::<f64>().ok()) {
                Some(s) if s > 0.0 => opts.horizon_s = Some(s),
                _ => return usage(),
            },
            "--cache" => cache_dir = it.next().map(std::path::PathBuf::from),
            "--no-cache" => cache_dir = None,
            "--sound-props" => sound_props = true,
            other if !other.starts_with("--") && dir.is_none() => {
                dir = Some(std::path::PathBuf::from(other))
            }
            _ => return usage(),
        }
    }
    let Some(dir) = dir else { return usage() };
    let assets = assets.or_else(|| {
        let home = std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_default();
        liascape_player::scene::assets::resolve(None, &home).ok()
    });
    match le::SceneDir::open(&dir, assets.as_deref()) {
        Ok(scene) if sound_props => {
            let names = le::sound_props(&le::parse_sounds(&scene.scene));
            println!("{}", serde_json::json!({"path": dir, "sound_props": names}));
            ExitCode::SUCCESS
        }
        Ok(scene) => {
            let mut cache = le::Cache::new(cache_dir);
            println!("{}", le::estimate_scene(&scene, &opts, &mut cache));
            ExitCode::SUCCESS
        }
        Err(e) => {
            println!("{}", serde_json::json!({"path": dir, "error": e}));
            ExitCode::from(1)
        }
    }
}

/// `liascape-player scene-check [--assets <dir>]`: can scenes play here? One JSON
/// line `{worker, features, assets_dir, ok, reason}`, exit 0 = yes / 1 = no (the backend's
/// adapter reads it when no player runs). The same rule as `hello`'s `scene` capability: the
/// worker resolves and was built with LWE, and WE's assets dir resolves (`--assets`, else
/// `LIASCAPE_WE_ASSETS_DIR`, else every Steam library) — with `LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES=1`
/// the assets are optional (hermetic tests).
fn scene_check(args: &[String]) -> ExitCode {
    let mut explicit = None;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--assets" => explicit = it.next().map(std::path::PathBuf::from),
            other => {
                eprintln!("liascape-player scene-check: unknown option {other:?}");
                return ExitCode::from(2);
            }
        }
    }
    let worker = liascape_player::paths::scene_worker_bin();
    let asked = worker.as_ref().and_then(|w| {
        std::process::Command::new(w)
            .arg("--features")
            .stdin(std::process::Stdio::null())
            .output()
            .ok()
    });
    // A worker the loader can't start (its LWE core gone) answers nothing: say that, not "built
    // without LWE".
    let missing = liascape_player::worker::RENDERER_MISSING;
    let cant_load_detail = asked
        .as_ref()
        .filter(|o| o.status.code() == Some(liascape_player::worker::LOADER_FAILED))
        .map(|o| {
            let err = String::from_utf8_lossy(&o.stderr);
            err.lines()
                .find(|l| !l.trim().is_empty())
                .unwrap_or("the loader couldn't start it")
                .trim()
                .to_string()
        });
    let cant_load = cant_load_detail.as_ref().map(|d| format!("{missing} ({d})"));
    let features: Vec<String> = asked
        .and_then(|o| serde_json::from_slice(&o.stdout).ok())
        .unwrap_or_default();
    let home = std::env::var_os("HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_default();
    let assets = liascape_player::scene::assets::resolve(explicit.as_deref(), &home);
    let synthetic = std::env::var("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES").as_deref() == Ok("1");
    let reason = if worker.is_none() {
        Some("liascape-scene-worker not found (LIASCAPE_SCENE_WORKER_BIN, next to liascape-player, PATH)".into())
    } else if cant_load.is_some() {
        cant_load
    } else if synthetic {
        None
    } else if !features.iter().any(|f| f == "lwe") {
        Some("liascape-scene-worker was built without LWE (install.sh --no-scenes)".to_string())
    } else {
        assets.as_ref().err().cloned()
    };
    let ok = reason.is_none();
    let out = liascape_player::worker::renderer::SceneCheckOutput {
        worker,
        features,
        ok,
        reason,
        assets_dir: assets.ok(),
        // as `hello.scene_renderer_missing`: the backend greys every scene with it
        renderer_missing: cant_load_detail.map(|detail| {
            liascape_player::worker::renderer::RendererMissing {
                reason: missing.to_string(),
                detail,
            }
        }),
    };
    println!("{}", serde_json::to_string(&out).unwrap_or_default());
    if ok {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(1)
    }
}
