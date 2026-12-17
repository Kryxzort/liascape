//! dmabuf scene-frame transport (`docs/player/modules/scene-frame-transport.md`; evidence `docs/player/spikes/dmabuf.md`). GPU: each test
//! drives a [`SceneSource`] whose `liascape-scene-worker` renders `liascape-synthetic.json` into a
//! 3-slot ring of exported `GL_RGBA8` textures; the source imports them once and latches
//! only frames whose acquire fence already signalled. SKIP without EGL (`LIASCAPE_REQUIRE_GPU=1`
//! fails instead). One test at a time (`GPU`): their frame-rate and timing assertions must
//! not compete with each other for the GPU.

mod common;

use std::sync::Mutex;
use std::time::{Duration, Instant};

use glow::HasContext;
use liascape_player::gfx::{Gfx, Tex};
use liascape_player::scene::fonts::StandIn;
use liascape_player::scene::synthetic::{MARKER, PROBE, Pattern, SyntheticSpec, grad_rgb, marker_rgb};
use liascape_player::sources::Source;
use liascape_player::sources::scene::{OutputDemand, SceneOpts, SceneSource};
use liascape_player::worker::RestartBudget;

static GPU: Mutex<()> = Mutex::new(());

fn gpu_lock() -> std::sync::MutexGuard<'static, ()> {
    GPU.lock().unwrap_or_else(|e| e.into_inner())
}

fn crash_dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("liascape-scene-test-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// The worker's NVIDIA shader cache in the test's own crash dir (`common::shader_cache_dir`).
fn private_shader_cache(o: &mut SceneOpts) {
    let dir = common::shader_cache_dir(&o.crash_dir);
    o.env.push((
        liascape_player::gfx::shader_cache::PATH_ENV.into(),
        dir.to_string_lossy().into_owned(),
    ));
}

fn spec(pattern: Pattern) -> SyntheticSpec {
    SyntheticSpec {
        pattern,
        native: [1920, 1080],
        ..SyntheticSpec::default()
    }
}

/// A synthetic scene source ticking at 144 Hz into a 1920×1080 demand.
fn open(gfx: &Gfx, name: &str, s: &SyntheticSpec) -> SceneSource {
    open_with(gfx, name, s, |_| {})
}

fn open_with(
    gfx: &Gfx,
    name: &str,
    s: &SyntheticSpec,
    tweak: impl FnOnce(&mut SceneOpts),
) -> SceneSource {
    let dir = common::synthetic_scene(name, s);
    let mut o = SceneOpts::new(dir, env!("CARGO_BIN_EXE_liascape-scene-worker"));
    o.synthetic = true;
    o.tick_hz = 144.0;
    o.max_size = [1920, 1080];
    o.env = vec![("LIASCAPE_PLAYER_ALLOW_SYNTHETIC_SCENES".into(), "1".into())];
    o.crash_dir = crash_dir(name);
    private_shader_cache(&mut o);
    tweak(&mut o);
    SceneSource::open_opts(gfx, o).expect("open the scene source")
}

/// Run `update` (waiting ≤ 1 ms on the wake fd between calls) until `f` says stop or
/// `limit` passes; `f` gets the source and whether its texture changed. Returns whether
/// `f` stopped it.
fn run(
    gfx: &Gfx,
    src: &mut SceneSource,
    limit: Duration,
    mut f: impl FnMut(&mut SceneSource, bool) -> bool,
) -> bool {
    let end = Instant::now() + limit;
    while Instant::now() < end {
        let mut p = libc::pollfd {
            fd: src.wake_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        unsafe { libc::poll(&mut p, 1, 1) };
        let changed = src.update(gfx);
        assert!(src.error().is_none(), "scene error: {:?}", src.error());
        if f(src, changed) {
            return true;
        }
    }
    false
}

/// Read a `w`×`h` RGBA block at GL `(x, y)` (bottom-left origin = image top).
fn read_block(gfx: &Gfx, tex: &Tex, x: u32, y: u32, w: u32, h: u32) -> Vec<u8> {
    let mut px = vec![0u8; (w * h * 4) as usize];
    unsafe {
        let fbo = gfx.fbo(tex);
        gfx.gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo.id));
        gfx.gl.read_pixels(
            x as i32,
            y as i32,
            w as i32,
            h as i32,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelPackData::Slice(Some(&mut px)),
        );
        gfx.gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        gfx.gl.delete_framebuffer(fbo.id);
    }
    px
}

/// The latched texture shows exactly frame `seq`: its top-left marker and its far-corner
/// gradient probe (a torn or stale frame fails one of them).
fn check_frame(gfx: &Gfx, tex: &Tex, seq: u64) -> Result<(), String> {
    let c = read_block(gfx, tex, MARKER / 2, MARKER / 2, 1, 1);
    let (x0, y0) = (tex.w - PROBE, tex.h - PROBE);
    let px = read_block(gfx, tex, x0, y0, PROBE, PROBE);
    check_pixels(seq, &c, &px)
}

/// `check_frame`'s verdict on the marker pixel `c` and the probe block `px` read from frame `seq`.
fn check_pixels(seq: u64, c: &[u8], px: &[u8]) -> Result<(), String> {
    let want = marker_rgb(seq);
    if c[..3] != want {
        return Err(format!("frame {seq}: marker {:?}, want {want:?}", &c[..3]));
    }
    for ly in 0..PROBE {
        for lx in 0..PROBE {
            let i = ((ly * PROBE + lx) * 4) as usize;
            let want = grad_rgb(lx, ly, seq);
            if px[i..i + 3] != want || px[i + 3] != 255 {
                return Err(format!(
                    "frame {seq}: probe ({lx},{ly}) = {:?}, want {want:?}+255",
                    &px[i..i + 4]
                ));
            }
        }
    }
    Ok(())
}

/// `check_frame` without the wait: each frame's marker and probe are read into a pixel buffer
/// behind a fence, judged once the fence has signalled. A synchronous `glReadPixels` waits for
/// the GPU, and while another client holds the GPU that wait stalls the loop that sends the
/// ticks — the measurement then loses the frames it measures. The slot's release fence is made
/// after these reads, so the worker never renders into a slot before they ran. Not
/// `Gfx::start_read_back`: that copies the whole 8 MB frame, 144 times a second, for 257 pixels.
#[derive(Default)]
struct FrameChecks {
    pending: std::collections::VecDeque<(u64, glow::Buffer, glow::Fence, Instant)>,
    checked: u64,
    /// issue → readable of each frame's reads: how long this context waited for the GPU
    waits: Vec<Duration>,
}

impl FrameChecks {
    /// Queue the reads of frame `seq` from `tex` (the latched texture).
    fn read(&mut self, gfx: &Gfx, tex: &Tex, seq: u64) {
        let gl = &gfx.gl;
        let probe = (PROBE * PROBE * 4) as i32;
        unsafe {
            let fbo = gfx.fbo(tex);
            let buf = gl.create_buffer().expect("a pixel buffer");
            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, Some(buf));
            gl.buffer_data_size(glow::PIXEL_PACK_BUFFER, 4 + probe, glow::STREAM_READ);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo.id));
            let m = (MARKER / 2) as i32;
            let at = glow::PixelPackData::BufferOffset;
            gl.read_pixels(m, m, 1, 1, glow::RGBA, glow::UNSIGNED_BYTE, at(0));
            let (x0, y0) = ((tex.w - PROBE) as i32, (tex.h - PROBE) as i32);
            let p = PROBE as i32;
            gl.read_pixels(x0, y0, p, p, glow::RGBA, glow::UNSIGNED_BYTE, at(4));
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.delete_framebuffer(fbo.id);
            gl.bind_buffer(glow::PIXEL_PACK_BUFFER, None);
            let fence = gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0).expect("a fence");
            gl.flush();
            self.pending.push_back((seq, buf, fence, Instant::now()));
        }
    }

    /// Judge every queued frame whose reads have finished (waiting up to `wait` for each),
    /// appending failures to `bad`.
    fn judge(&mut self, gfx: &Gfx, wait: Duration, bad: &mut Vec<String>) {
        let gl = &gfx.gl;
        while let Some(&(seq, buf, fence, at)) = self.pending.front() {
            let st = unsafe { gl.client_wait_sync(fence, 0, wait.as_nanos() as i32) };
            if st != glow::ALREADY_SIGNALED && st != glow::CONDITION_SATISFIED {
                if wait.is_zero() {
                    return;
                }
                bad.push(format!("frame {seq}: its pixels weren't readable within {wait:?}"));
            } else {
                let mut px = vec![0u8; 4 + (PROBE * PROBE * 4) as usize];
                unsafe {
                    gl.bind_buffer(glow::PIXEL_PACK_BUFFER, Some(buf));
                    gl.get_buffer_sub_data(glow::PIXEL_PACK_BUFFER, 0, &mut px);
                    gl.bind_buffer(glow::PIXEL_PACK_BUFFER, None);
                }
                if let Err(e) = check_pixels(seq, &px[..4], &px[4..]) {
                    bad.push(e);
                }
                self.checked += 1;
                self.waits.push(at.elapsed());
            }
            unsafe {
                gl.delete_sync(fence);
                gl.delete_buffer(buf);
            }
            self.pending.pop_front();
        }
    }

    /// The p90 of the judged frames' read waits (issue → readable), ms; 0 with none.
    fn wait_p90_ms(&self) -> f64 {
        let mut w = self.waits.clone();
        w.sort();
        w.get(w.len() * 9 / 10)
            .map_or(0.0, |d| d.as_secs_f64() * 1e3)
    }
}

/// Latch `frames` frames, checking every one; returns the latched seqs.
fn transport_run(gfx: &Gfx, src: &mut SceneSource, frames: u64) -> Vec<u64> {
    let mut seqs = Vec::new();
    let mut errors = Vec::new();
    run(gfx, src, Duration::from_secs(20), |s, changed| {
        if changed {
            let seq = s.latched_seq().expect("a latched frame");
            if let Err(e) = check_frame(gfx, s.texture().unwrap(), seq) {
                errors.push(e);
            }
            seqs.push(seq);
        }
        s.stats().ticks_sent >= frames && seqs.last().is_some_and(|l| *l + 1 >= frames)
    });
    assert!(
        errors.is_empty(),
        "{} bad frames: {:?}",
        errors.len(),
        &errors[..errors.len().min(5)]
    );
    assert!(
        seqs.windows(2).all(|w| w[1] > w[0]),
        "latched seqs must strictly increase: {seqs:?}"
    );
    seqs
}

#[test]
fn transport_never_shows_stale_torn_or_out_of_order() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    let mut src = open(&gfx, "transport", &spec(Pattern::FrameIndex));
    let seqs = transport_run(&gfx, &mut src, 600);
    let st = src.stats();
    println!(
        "transport: {} latched of {} ticks, stats {st:?}",
        seqs.len(),
        st.ticks_sent
    );
    assert!(
        seqs.len() >= 590,
        "only {} of 600 frames latched",
        seqs.len()
    );
    assert_eq!(src.sync(), Some("fence"), "fence mode by default");
    assert_eq!(src.size(), Some((1920, 1080)));
}

#[test]
fn latch_never_waits_on_an_unsignalled_fence() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    let mut s = spec(Pattern::FrameIndex);
    s.gpu_work = 4000; // the spike's saturation load: ~6 ms of GPU per 1080p frame
    let mut src = open(&gfx, "gpuload", &s);
    // Warm up until frames flow.
    assert!(run(&gfx, &mut src, Duration::from_secs(10), |s, _| s
        .stats()
        .latched
        >= 10));
    let mut costs = Vec::new();
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(2) {
        let mut p = libc::pollfd {
            fd: src.wake_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        unsafe { libc::poll(&mut p, 1, 1) };
        let t0 = Instant::now();
        src.update(&gfx);
        costs.push(t0.elapsed());
    }
    costs.sort();
    let p99 = costs[costs.len() * 99 / 100];
    let max = *costs.last().unwrap();
    let st = src.stats();
    println!(
        "gpu load: {} updates, p50 {:?} p99 {p99:?} max {max:?}; stats {st:?}",
        costs.len(),
        costs[costs.len() / 2]
    );
    assert!(st.stale_reuses > 0, "the GPU was never behind? {st:?}");
    assert!(p99 <= Duration::from_millis(1), "update p99 {p99:?}");
    // Waiting on a worker fence would cost a frame's GPU time (~6 ms) — never anything near.
    assert!(max < Duration::from_millis(4), "update max {max:?}");
}

#[test]
fn killed_worker_keeps_last_frame() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    let mut src = open_with(&gfx, "killed", &spec(Pattern::FrameIndex), |o| {
        o.budget = RestartBudget {
            window: Duration::from_secs(60),
            max: 0,
        };
    });
    assert!(run(&gfx, &mut src, Duration::from_secs(10), |s, _| s
        .stats()
        .latched
        >= 30));
    let pid = src.pid().unwrap();
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
    // Let anything in flight land first (a frame whose fence was pending may still latch).
    run(&gfx, &mut src, Duration::from_millis(200), |_, _| false);
    let tex_id = src.texture().expect("a held texture").id;
    let seq = src.latched_seq().unwrap();
    let held = read_block(&gfx, src.texture().unwrap(), 0, 0, 64, 64);
    check_frame(&gfx, src.texture().unwrap(), seq).unwrap();
    for _ in 0..20 {
        run(&gfx, &mut src, Duration::from_millis(100), |_, _| false);
        let tex = src.texture().expect("the texture never goes away");
        assert_eq!(tex.id, tex_id);
        assert_eq!(
            read_block(&gfx, tex, 0, 0, 64, 64),
            held,
            "the held frame changed"
        );
        check_frame(&gfx, tex, seq).unwrap();
    }
    assert!(src.pid().is_none(), "no restart with a zero budget");
}

/// The suspend false-hang (`docs/player/modules/scene-crash-policy.md` § A suspend is not a
/// hang): while the GPU
/// finishes nothing — NVIDIA saving VRAM before a suspend, the GPU waking after it — the
/// worker's frames' acquire fences don't signal, so the compositor latches none, releases
/// none, and soon holds all three slots; the worker then can't render the next tick and waits
/// for a `Release`. That is the GPU, not a hung worker: it must not be killed. Synthetic
/// `gpu_stall: [500, 2000]` = for 2 s from 0.5 s after the worker's start every frame's fence
/// is held back (a stand-in signalled at the end) — > 3 × the 600 ms hang timeout. After it
/// the frames flow again from the same worker, never restarted.
///
/// Load-proof: the latch series is recorded from the
/// open, not from "10 frames latched" — under a loaded suite the worker's start-up can take long
/// enough that the stall (timed from the worker's start) begins before such a window
/// opens, so part of its gap would fall outside the measurement. The gap is any ≥ 1.6 s pause
/// after a first latch (never the start-up), and the timeout is 600 ms (at 300 a CPU-starved
/// normal frame could pass for a hang).
#[test]
fn gpu_stall_that_starves_the_worker_is_not_a_hang() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    let sp = SyntheticSpec {
        gpu_stall: Some([500, 2000]),
        ..spec(Pattern::FrameIndex)
    };
    let mut src = open_with(&gfx, "gpu-stall", &sp, |o| {
        o.hang_timeout = Duration::from_millis(600);
    });
    // (time, latched) at every change, from the open until frames flowed ≥ 1 s past the stall.
    let t0 = Instant::now();
    let mut series = vec![(Duration::ZERO, src.stats().latched)];
    let stall_gap = |series: &[(Duration, u64)]| {
        series
            .windows(2)
            .filter(|w| w[0].1 > 0) // a pause after the first latch, never the start-up
            .map(|w| (w[1].0 - w[0].0, w[1].0, w[1].1))
            .max_by_key(|g| g.0)
    };
    let mut first_pid = None;
    run(&gfx, &mut src, Duration::from_secs(20), |s, _| {
        let l = s.stats().latched;
        if l > 0 && first_pid.is_none() {
            first_pid = s.pid();
        }
        if series.last().is_some_and(|x| x.1 != l) {
            series.push((t0.elapsed(), l));
        }
        stall_gap(&series).is_some_and(|(gap, at, l0)| {
            gap >= Duration::from_millis(1600)
                && t0.elapsed() >= at + Duration::from_secs(1)
                && l >= l0 + 30
        })
    });
    let pid = first_pid.expect("a worker that latched a frame");
    let st = src.stats();
    let (gap, at, l0) = stall_gap(&series).unwrap_or_default();
    println!("longest latch gap {gap:?} ending at {at:?}, stats {st:?}");
    assert_eq!(st.restarts, 0, "no restart: the worker was starved, not hung ({st:?})");
    assert!(
        gap >= Duration::from_millis(1600),
        "the stall held every frame back (longest gap between latches {gap:?})"
    );
    assert_eq!(src.pid(), Some(pid), "the same worker");
    assert!(
        st.latched >= l0 + 30,
        "frames flowed again after the stall: {:?}",
        &series[series.len().saturating_sub(3)..]
    );
    check_frame(&gfx, src.texture().unwrap(), src.latched_seq().unwrap()).unwrap();
}

/// A scene the VRAM guard stops (`stop_for_vram`) gives its ring back — the worker's
/// exported slots stay alive while the compositor holds their imports (~3 × the export size
/// of GPU memory, for a scene stopped *because* it used too much) — keeping exactly the slot
/// on screen: the last frame stays shown, unchanged, from one imported slot.
#[test]
fn vram_stopped_scene_keeps_only_its_shown_slot() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    let mut src = open(&gfx, "vram-slots", &spec(Pattern::FrameIndex));
    assert!(run(&gfx, &mut src, Duration::from_secs(10), |s, _| s
        .stats()
        .latched
        >= 20));
    assert_eq!(src.stats().slots, 3, "a playing scene holds its ring of 3");
    src.stop_for_vram(1800.0, 1536.0);
    let tex_id = src.texture().expect("the shown frame").id;
    let seq = src.latched_seq().unwrap();
    let held = read_block(&gfx, src.texture().unwrap(), 0, 0, 64, 64);
    check_frame(&gfx, src.texture().unwrap(), seq).unwrap();
    let end = Instant::now() + Duration::from_secs(1);
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
        src.update(&gfx);
        let tex = src.texture().expect("the stopped scene's frame never goes away");
        assert_eq!(tex.id, tex_id, "the same imported texture");
    }
    let tex = src.texture().unwrap();
    assert_eq!(read_block(&gfx, tex, 0, 0, 64, 64), held, "the held frame changed");
    check_frame(&gfx, tex, seq).unwrap();
    let st = src.stats();
    assert_eq!(
        (st.slots, st.rings, st.queued),
        (1, 1, 0),
        "after a VRAM stop only the shown slot stays imported: {st:?}"
    );
    assert!(src.vram_stopped().is_some());
    assert!(src.error().is_some(), "a VRAM stop is reported as the source's error");
    // A path change still brings a new worker, whose first frame replaces the kept slot.
    let other = common::synthetic_scene("vram-slots-next", &spec(Pattern::FrameIndex));
    src.apply("path", &PropValue::Str(other.display().to_string()))
        .unwrap();
    assert!(
        run(&gfx, &mut src, Duration::from_secs(10), |s, _| s
            .texture()
            .is_some_and(|t| t.id != tex_id)
            && s.stats().slots == 3),
        "a new worker's ring after the path change: {:?}",
        src.stats()
    );
    assert!(src.vram_stopped().is_none());
}

#[test]
fn restart_replaces_ring_after_first_new_frame() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    let mut src = open(&gfx, "restart", &spec(Pattern::FrameIndex));
    assert!(run(&gfx, &mut src, Duration::from_secs(10), |s, _| s
        .stats()
        .latched
        >= 30));
    let pid = src.pid().unwrap();
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
    run(&gfx, &mut src, Duration::from_millis(50), |_, _| false);
    let old_id = src.texture().unwrap().id;
    let old_seq = src.latched_seq().unwrap();
    let old_gen = src.stats().latched_gen;
    let held = read_block(&gfx, src.texture().unwrap(), 0, 0, 64, 64);
    let mut held_checks = 0;
    let swapped = run(&gfx, &mut src, Duration::from_secs(10), |s, _| {
        let tex = s.texture().expect("never without a texture");
        if s.stats().latched_gen == old_gen {
            // Still the dead worker's frame: same texture, same pixels.
            assert_eq!(tex.id, old_id);
            assert_eq!(read_block(&gfx, tex, 0, 0, 64, 64), held);
            assert!(s.stats().rings <= 2, "{:?}", s.stats());
            held_checks += 1;
            false
        } else {
            true
        }
    });
    assert!(swapped, "no frame from the restarted worker within 10 s");
    assert!(held_checks > 0);
    let st = src.stats();
    assert_ne!(src.texture().unwrap().id, old_id, "the new ring's texture");
    assert_eq!(
        st.rings, 1,
        "the old ring is dropped at the first new latch: {st:?}"
    );
    assert_eq!(st.restarts, 1);
    let seq = src.latched_seq().unwrap();
    assert!(
        seq > old_seq,
        "seqs continue across the restart ({old_seq} → {seq})"
    );
    check_frame(&gfx, src.texture().unwrap(), seq).unwrap();
    assert_ne!(src.pid(), Some(pid));
}

/// Drive `src` until `stop`, checking every latched frame whole; returns the longest single
/// `update` (the loop's stretch for this source).
fn run_timed(
    gfx: &Gfx,
    src: &mut SceneSource,
    limit: Duration,
    mut stop: impl FnMut(&mut SceneSource) -> bool,
) -> Duration {
    let mut longest = Duration::ZERO;
    let end = Instant::now() + limit;
    while Instant::now() < end && !stop(src) {
        let mut p = libc::pollfd {
            fd: src.wake_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        unsafe { libc::poll(&mut p, 1, 1) };
        let t = Instant::now();
        let changed = src.update(gfx);
        longest = longest.max(t.elapsed());
        assert!(src.error().is_none(), "scene error: {:?}", src.error());
        if changed && let Some(seq) = src.latched_seq() {
            // A latched frame always has its slot's texture: never one before its image.
            let tex = src.texture().expect("a latched frame's texture");
            check_frame(gfx, tex, seq).unwrap();
        }
    }
    longest
}

/// NVIDIA's global driver lock holds a dmabuf import 0.2–4 ms per slot under contention (more
/// while a game loads); the loop never waits for it. Stand-in: every import held 300 ms.
#[test]
fn a_slow_dmabuf_import_never_blocks_the_loop() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    let delay = Duration::from_millis(300);
    liascape_player::gfx::dmabuf::set_import_delay(delay);
    let mut src = open(&gfx, "slow-import", &spec(Pattern::FrameIndex));
    let longest = run_timed(&gfx, &mut src, Duration::from_secs(20), |s| {
        s.stats().latched >= 10
    });
    assert!(src.stats().latched >= 10, "{:?}", src.stats());
    assert!(
        longest < delay / 3,
        "an update took {longest:?} with imports held {delay:?}: the loop waited for one"
    );
}

/// Every import made or skipped and every dropped one's image destroyed, within 5 s.
fn imports_settle() -> bool {
    use liascape_player::gfx::dmabuf::{images_pending_free, imports_in_flight};
    let end = Instant::now() + Duration::from_secs(5);
    while Instant::now() < end {
        if imports_in_flight() == 0 && images_pending_free() == 0 {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    false
}

/// One output's demand: the size the scene's ring is exported at.
fn demand(w: u32, h: u32) -> Vec<OutputDemand> {
    vec![OutputDemand {
        name: "out:T".into(),
        width: w,
        height: h,
        refresh_hz: 60.0,
        scene_fps: 0.0,
    }]
}

/// A resize while an export's imports are still on their way and none of its frames is queued
/// (paused): they are stale — dropped, never bound or shown — and the next export's frames show,
/// whole, at its size; the frame shown before stays until then.
#[test]
fn a_stale_import_after_a_resize_is_dropped() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    let mut src = open(&gfx, "stale-import", &spec(Pattern::FrameIndex));
    run_timed(&gfx, &mut src, Duration::from_secs(20), |s| {
        s.stats().latched >= 3
    });
    let delay = Duration::from_millis(400);
    liascape_player::gfx::dmabuf::set_import_delay(delay);
    src.apply("paused", &PropValue::Bool(true)).unwrap();
    src.set_demand(&demand(640, 360));
    let mut longest = run_timed(&gfx, &mut src, Duration::from_secs(20), |s| {
        s.stats().imports_pending == 3
    });
    let st = src.stats();
    assert!(
        st.buffer_sets == 2 && st.imports_pending == 3,
        "the 640×360 export's imports never were on their way — proved nothing: {st:?}"
    );
    src.set_demand(&demand(960, 540));
    longest = longest.max(run_timed(&gfx, &mut src, Duration::from_secs(20), |s| {
        s.stats().buffer_sets == 3
    }));
    src.apply("paused", &PropValue::Bool(false)).unwrap();
    let latched = src.stats().latched;
    longest = longest.max(run_timed(&gfx, &mut src, Duration::from_secs(20), |s| {
        let tex = s.texture().expect("the shown frame stays");
        assert_ne!(
            (tex.w, tex.h),
            (640, 360),
            "a frame of the stale export showed"
        );
        s.stats().latched >= latched + 5
            && (tex.w, tex.h) == (960, 540)
            && s.stats().imports_pending == 0
    }));
    let st = src.stats();
    assert_eq!(
        src.texture().map(|t| (t.w, t.h)),
        Some((960, 540)),
        "{st:?}"
    );
    assert_eq!((st.resizes, st.buffer_sets), (2, 3), "{st:?}");
    assert_eq!(
        st.imports_dropped, 3,
        "the 640×360 export's three imports: {st:?}"
    );
    assert_eq!(
        (st.rings, st.slots, st.imports_pending),
        (1, 3, 0),
        "{st:?}"
    );
    assert!(longest < delay / 3, "an update took {longest:?}");
    assert!(imports_settle(), "a dropped import was never made or freed");
}

/// A resize while the first export's imports are on their way, its load frame queued in one of
/// them: that slot's import is kept (the load's only frame until it latches), the rest dropped,
/// and the scene loads and plays at the new size.
#[test]
fn a_resize_during_the_first_imports_still_loads() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    let delay = Duration::from_millis(300);
    liascape_player::gfx::dmabuf::set_import_delay(delay);
    let mut src = open(&gfx, "first-import-resize", &spec(Pattern::FrameIndex));
    run_timed(&gfx, &mut src, Duration::from_secs(20), |s| {
        s.stats().imports_pending > 0
    });
    let st = src.stats();
    assert!(
        st.imports_pending > 0 && st.latched == 0,
        "the first export's imports never were on their way at the resize — proved nothing: {st:?}"
    );
    src.set_demand(&demand(640, 360));
    let longest = run_timed(&gfx, &mut src, Duration::from_secs(20), |s| {
        s.stats().latched >= 5
            && s.texture().is_some_and(|t| (t.w, t.h) == (640, 360))
            && s.stats().imports_pending == 0
    });
    let st = src.stats();
    assert!(src.is_ready() && st.latched >= 5, "never loaded: {st:?}");
    assert_eq!(
        src.texture().map(|t| (t.w, t.h)),
        Some((640, 360)),
        "{st:?}"
    );
    assert!(st.imports_dropped >= 2, "{st:?}");
    assert_eq!(
        (st.rings, st.slots, st.imports_pending),
        (1, 3, 0),
        "{st:?}"
    );
    assert!(longest < delay / 3, "an update took {longest:?}");
    assert!(imports_settle(), "a dropped import was never made or freed");
}

/// Dropping a source, then its display, while its imports are on their way waits for none of
/// them, and leaves none behind: the ones not made yet are never made.
#[test]
fn teardown_cancels_imports_on_their_way() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    liascape_player::gfx::dmabuf::set_import_delay(Duration::from_millis(500));
    let mut src = open(&gfx, "teardown-import", &spec(Pattern::FrameIndex));
    run_timed(&gfx, &mut src, Duration::from_secs(20), |s| {
        s.stats().imports_pending > 0
    });
    assert!(
        src.stats().imports_pending > 0 && liascape_player::gfx::dmabuf::imports_in_flight() > 0,
        "no import on its way at the teardown — proved nothing: {:?}",
        src.stats()
    );
    let t = Instant::now();
    drop(src);
    drop(gfx);
    let took = t.elapsed();
    assert!(
        took < Duration::from_millis(150),
        "the teardown waited {took:?} for the imports"
    );
    assert!(
        imports_settle(),
        "an import on its way at the teardown was left behind"
    );
}

#[test]
fn fdpoll_fallback_is_equally_correct() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    let mut src = open_with(&gfx, "fdpoll", &spec(Pattern::FrameIndex), |o| {
        o.env.push(("LIASCAPE_SCENE_SYNC".into(), "fdpoll".into()));
    });
    let seqs = transport_run(&gfx, &mut src, 300);
    assert_eq!(src.sync(), Some("fdpoll"));
    assert!(
        seqs.len() >= 295,
        "only {} of 300 frames latched",
        seqs.len()
    );
}

#[test]
fn scene_texture_holds_image_top_at_t0() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    let mut s = spec(Pattern::SplitTb);
    s.rgb = [255, 0, 0];
    s.rgb2 = [0, 0, 255];
    let mut src = open(&gfx, "split", &s);
    assert!(run(&gfx, &mut src, Duration::from_secs(10), |s, _| s
        .stats()
        .latched
        >= 2));
    let tex = src.texture().unwrap();
    // Image top at texture row 0 = GL's low y — no flip in the worker.
    assert_eq!(read_block(&gfx, tex, 960, 10, 1, 1), vec![255, 0, 0, 255]);
    assert_eq!(read_block(&gfx, tex, 960, 1070, 1, 1), vec![0, 0, 255, 255]);
}

#[test]
fn scene_frame_is_opaque() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    let mut s = spec(Pattern::Solid);
    s.rgb = [10, 200, 30];
    s.alpha = 0.0; // like every LWE core pixel
    let mut src = open(&gfx, "opaque", &s);
    assert!(run(&gfx, &mut src, Duration::from_secs(10), |s, _| s
        .stats()
        .latched
        >= 2));
    assert_eq!(
        read_block(&gfx, src.texture().unwrap(), 100, 100, 1, 1),
        vec![10, 200, 30, 255]
    );
}

#[test]
fn huge_native_scene_exports_at_cover_size() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    let mut s = spec(Pattern::FrameIndex);
    s.native = [7467, 4200];
    let mut src = open(&gfx, "huge", &s);
    assert!(run(&gfx, &mut src, Duration::from_secs(10), |s, _| s
        .stats()
        .latched
        >= 2));
    assert_eq!(src.size(), Some((1920, 1080)));
    assert_eq!(src.native(), Some([7467, 4200]));
    let t = src.texture().unwrap();
    assert_eq!((t.w, t.h), (1920, 1080));
    check_frame(&gfx, t, src.latched_seq().unwrap()).unwrap();
}

#[test]
fn four_workers_latch_independently() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    // One worker's update cost per loop iteration, then four's.
    let per_iter = |srcs: &mut Vec<SceneSource>, frames: u64| -> (Duration, Vec<Vec<u64>>) {
        let mut seqs = vec![Vec::new(); srcs.len()];
        let mut spent = Duration::ZERO;
        let mut iters = 0u32;
        let end = Instant::now() + Duration::from_secs(20);
        // Warm up: every source has frames flowing.
        while Instant::now() < end && srcs.iter().any(|s| s.stats().latched < 5) {
            std::thread::sleep(Duration::from_millis(1));
            for s in srcs.iter_mut() {
                s.update(&gfx);
            }
        }
        let base: Vec<u64> = srcs.iter().map(|s| s.stats().latched).collect();
        while Instant::now() < end
            && srcs
                .iter()
                .zip(&base)
                .any(|(s, b)| s.stats().latched - b < frames)
        {
            std::thread::sleep(Duration::from_millis(1));
            let t = Instant::now();
            let changed: Vec<bool> = srcs.iter_mut().map(|s| s.update(&gfx)).collect();
            spent += t.elapsed();
            iters += 1;
            for (i, c) in changed.into_iter().enumerate() {
                if c {
                    let s = &srcs[i];
                    let seq = s.latched_seq().unwrap();
                    check_frame(&gfx, s.texture().unwrap(), seq).unwrap();
                    seqs[i].push(seq);
                }
                assert!(srcs[i].error().is_none(), "{:?}", srcs[i].error());
            }
        }
        (spent / iters.max(1), seqs)
    };
    let mut one = vec![open(&gfx, "four-solo", &spec(Pattern::FrameIndex))];
    let (cost1, _) = per_iter(&mut one, 150);
    drop(one);
    let mut four: Vec<SceneSource> = (0..4)
        .map(|i| open(&gfx, &format!("four-{i}"), &spec(Pattern::FrameIndex)))
        .collect();
    let (cost4, seqs) = per_iter(&mut four, 150);
    for (i, s) in seqs.iter().enumerate() {
        assert!(s.len() >= 140, "worker {i}: only {} frames", s.len());
        assert!(s.windows(2).all(|w| w[1] > w[0]), "worker {i} out of order");
    }
    let pids: std::collections::HashSet<_> = four.iter().map(|s| s.pid().unwrap()).collect();
    assert_eq!(pids.len(), 4, "one worker process each");
    println!("update cost per iteration: 1 worker {cost1:?}, 4 workers {cost4:?}");
    assert!(
        cost4 <= cost1.mul_f64(4.5),
        "4 workers cost {cost4:?} per iteration vs {cost1:?} for one"
    );
}

/// The worker's CPU time so far, summed over its threads' `schedstat` run time (ns — not the
/// 10 ms-tick `utime + stime`), and each thread's (name, time) for the report.
fn proc_cpu(pid: u32) -> (Duration, Vec<(String, Duration)>) {
    let mut total = Duration::ZERO;
    let mut per = Vec::new();
    for e in std::fs::read_dir(format!("/proc/{pid}/task"))
        .unwrap()
        .flatten()
    {
        let ns: u64 = std::fs::read_to_string(e.path().join("schedstat"))
            .ok()
            .and_then(|s| s.split_whitespace().next()?.parse().ok())
            .unwrap_or(0);
        let name = std::fs::read_to_string(e.path().join("comm")).unwrap_or_default();
        total += Duration::from_nanos(ns);
        per.push((name.trim().to_string(), Duration::from_nanos(ns)));
    }
    (total, per)
}

/// On a hybrid CPU (Intel P + E cores: `/sys/devices/cpu_core/cpus`), the performance cores;
/// `None` elsewhere.
fn performance_cores() -> Option<Vec<usize>> {
    let list = std::fs::read_to_string("/sys/devices/cpu_core/cpus").ok()?;
    let mut cpus = Vec::new();
    for part in list.trim().split(',').filter(|p| !p.is_empty()) {
        match part.split_once('-') {
            Some((a, b)) => cpus.extend(a.parse::<usize>().ok()?..=b.parse::<usize>().ok()?),
            None => cpus.push(part.parse().ok()?),
        }
    }
    (!cpus.is_empty()).then_some(cpus)
}

/// Pin every thread of `pid` to `cpus` (threads it starts later inherit the affinity).
fn pin_threads(pid: u32, cpus: &[usize]) {
    for e in std::fs::read_dir(format!("/proc/{pid}/task"))
        .unwrap()
        .flatten()
    {
        let Ok(tid) = e.file_name().to_string_lossy().parse::<i32>() else {
            continue;
        };
        unsafe {
            let mut set: libc::cpu_set_t = std::mem::zeroed();
            for &c in cpus {
                libc::CPU_SET(c, &mut set);
            }
            libc::sched_setaffinity(tid, std::mem::size_of::<libc::cpu_set_t>(), &set);
        }
    }
}

/// A user-space hardware counter (`HW_CYCLES` / `HW_INSTRUCTIONS`) over every current thread
/// of `pid` (one `perf_event_open` per thread; on a hybrid CPU the P-core PMU — the threads are
/// pinned there). `None` where counters aren't permitted (`perf_event_paranoid` > 2, a
/// container).
struct Counter(Vec<i32>);

const HW_CYCLES: u64 = 0;
const HW_INSTRUCTIONS: u64 = 1;

impl Counter {
    fn open(pid: u32, event: u64) -> Option<Counter> {
        let pmu: u64 = std::fs::read_to_string("/sys/devices/cpu_core/type")
            .ok()
            .and_then(|t| t.trim().parse().ok())
            .unwrap_or(0);
        let mut fds = Vec::new();
        for e in std::fs::read_dir(format!("/proc/{pid}/task"))
            .ok()?
            .flatten()
        {
            let tid: i32 = e.file_name().to_string_lossy().parse().ok()?;
            // struct perf_event_attr (128 bytes): type HARDWARE, size, config = (pmu << 32) |
            // event, flags exclude_kernel | exclude_hv.
            let mut a = [0u8; 128];
            a[4..8].copy_from_slice(&128u32.to_ne_bytes());
            a[8..16].copy_from_slice(&((pmu << 32) | event).to_ne_bytes());
            a[40..48].copy_from_slice(&((1u64 << 5) | (1 << 6)).to_ne_bytes());
            let fd =
                unsafe { libc::syscall(libc::SYS_perf_event_open, a.as_ptr(), tid, -1, -1, 0u64) }
                    as i32;
            if fd < 0 {
                fds.iter().for_each(|f| unsafe {
                    libc::close(*f);
                });
                return None;
            }
            fds.push(fd);
        }
        Some(Counter(fds))
    }

    fn read(&self) -> u64 {
        self.0
            .iter()
            .map(|&fd| {
                let mut v = 0u64;
                unsafe { libc::read(fd, (&mut v as *mut u64).cast(), 8) };
                v
            })
            .sum()
    }
}

impl Drop for Counter {
    fn drop(&mut self) {
        self.0.iter().for_each(|f| unsafe {
            libc::close(*f);
        });
    }
}

/// The spike's pass criteria (`dmabuf.md`: ≥ 143 fps, 0 out-of-order, < 5 % CPU per process)
/// through the real transport, trivial and under 3.7 ms-class GPU load; every latched frame
/// checked. Prints the numbers the rules doc quotes.
///
/// The worker's CPU is measured as the cost of its work, not of where the scheduler put it
/// (`docs/player/modules/scene-frame-transport.md` § Measured): its threads are pinned to
/// the performance cores of a hybrid CPU (the same work — a constant ~178 k user instructions a
/// frame — took 214–231 µs of CPU on a P-core and 276–290 µs on an E-core of this i9-12900K),
/// its run time is read per thread from `schedstat` (ns), and the asserted figure is the
/// **median of 1 s windows** (a burst of other load on a shared machine moves one window),
/// measured ≥ 5 s and up to 15 s while it's over budget. Sustained contention still inflates
/// CPU time with the work unchanged (memory-streaming load: 7×), so the work itself is asserted
/// too — user instructions per frame (hardware counter) and wake-ups per frame — and a CPU
/// figure over budget with that work in budget is reported as contention, not failed.
///
/// The frame rate holds beside any CPU load (48 busy loops on 24 cores: 143.6–144.2 fps) but
/// not beside another GPU client: the worker's context is low priority, so a default-priority
/// client drawing 10 ms passes back to back leaves it ~90 of 144 frames a second. Frames
/// lost that way — ticked, not rendered, while a low-priority context waited for the GPU
/// before or after the run (`gpu_look`) — skip the test for load (`common::skip_for_load`); a
/// tick the loop owed and never sent, or a rendered frame never latched, fails whatever the
/// GPU did. Every latched frame is read back without waiting (`FrameChecks`): a synchronous
/// read waits behind the other client's work and starves the tick loop itself.
#[test]
fn transport_meets_the_spike_budget() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    let mut machine = Vec::new();
    for (label, work) in [("trivial", 0u32), ("load", 2500)] {
        let mut s = spec(Pattern::FrameIndex);
        s.gpu_work = work;
        // the GPU as the worker gets it, before the worker is there and after it's gone
        let look0 = gpu_look(Duration::from_millis(500));
        let mut src = open(&gfx, &format!("budget-{label}"), &s);
        assert!(run(&gfx, &mut src, Duration::from_secs(10), |s, _| s
            .stats()
            .latched
            >= 20));
        let pid = src.pid().unwrap();
        let fast = performance_cores();
        if let Some(cpus) = &fast {
            pin_threads(pid, cpus);
        }
        let (instr, cycles) = (
            Counter::open(pid, HW_INSTRUCTIONS),
            Counter::open(pid, HW_CYCLES),
        );
        let (ins0, cyc0, sw0) = (
            instr.as_ref().map(|i| i.read()),
            cycles.as_ref().map(|c| c.read()),
            ctx_switches(pid),
        );
        let (cpu0, l0, f0, t0) = (
            proc_cpu(pid).0,
            src.stats().latched,
            src.stats().frames_received,
            Instant::now(),
        );
        let st0 = src.stats();
        // (wall, worker CPU) at each 1 s window's edge
        let mut edges = vec![(t0, cpu0)];
        let mut upd = Duration::ZERO;
        let mut bad = Vec::new();
        let mut checks = FrameChecks::default();
        let mut last = src.latched_seq().unwrap();
        // ≥ 5 s; up to 15 s while the median window is over budget (other load comes and goes)
        while t0.elapsed() < Duration::from_secs(15)
            && (t0.elapsed() < Duration::from_secs(5) || median_cpu(&edges) >= CPU_BUDGET_PCT)
        {
            if edges.last().unwrap().0.elapsed() >= Duration::from_secs(1) {
                edges.push((Instant::now(), proc_cpu(pid).0));
            }
            let mut p = libc::pollfd {
                fd: src.wake_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            unsafe { libc::poll(&mut p, 1, 1) };
            let t = thread_cpu();
            let changed = src.update(&gfx);
            upd += thread_cpu() - t;
            if changed {
                let seq = src.latched_seq().unwrap();
                if seq <= last {
                    bad.push(format!("out of order {last} → {seq}"));
                }
                last = seq;
                checks.read(&gfx, src.texture().unwrap(), seq);
            }
            checks.judge(&gfx, Duration::ZERO, &mut bad);
        }
        let secs = t0.elapsed().as_secs_f64();
        let st1 = src.stats();
        let fps = (st1.latched - l0) as f64 / secs;
        checks.judge(&gfx, Duration::from_secs(1), &mut bad);
        // Where the frames went: the ticks this loop sent, the frames the worker rendered for
        // them, the frames latched — and how long this context's own reads waited for the GPU.
        let rate = |a: u64, b: u64| (a - b) as f64 / secs;
        let (ticked, rendered_fps) = (
            rate(st1.ticks_sent, st0.ticks_sent),
            rate(st1.frames_received, st0.frames_received),
        );
        let gpu_wait = checks.wait_p90_ms();
        let (cpu1, threads) = proc_cpu(pid);
        let rendered = (src.stats().frames_received - f0).max(1) as f64;
        let instr_per_frame = instr
            .as_ref()
            .map(|i| (i.read() - ins0.unwrap()) as f64 / rendered);
        let cycles_per_frame = cycles
            .as_ref()
            .map(|c| (c.read() - cyc0.unwrap()) as f64 / rendered);
        let switches_per_frame = (ctx_switches(pid) - sw0) as f64 / rendered;
        drop((instr, cycles));
        edges.push((Instant::now(), cpu1));
        let worker_cpu = median_cpu(&edges);
        let windows = cpu_windows(&edges);
        let whole = (cpu1 - cpu0).as_secs_f64() / secs * 100.0;
        let comp_cpu = upd.as_secs_f64() / secs * 100.0;
        let mut lat = src.latencies_ms();
        lat.sort_by(f32::total_cmp);
        let (p50, p99) = (lat[lat.len() / 2], lat[lat.len() * 99 / 100]);
        let threads: Vec<String> = threads
            .iter()
            .map(|(n, d)| format!("{n} {:.0} ms", d.as_secs_f64() * 1e3))
            .collect();
        let work = match (instr_per_frame, cycles_per_frame) {
            (Some(i), Some(c)) => format!(
                "{:.0} k user instructions in {:.0} k user cycles",
                i / 1e3,
                c / 1e3
            ),
            (Some(i), None) => format!("{:.0} k user instructions", i / 1e3),
            _ => "user instructions not countable here".into(),
        };
        println!(
            "budget {label}: {fps:.2} fps ({ticked:.1} ticks/s sent, {rendered_fps:.1} frames/s \
             rendered; this context's reads waited p90 {gpu_wait:.2} ms for the GPU), bad {}, \
             worker CPU {worker_cpu:.2} % (median of the \
             1 s windows {windows:.2?} over {secs:.1} s; whole {whole:.2} %; pinned to {}; \
             threads' totals {threads:?}); per frame {work}, {switches_per_frame:.2} context \
             switches; compositor update CPU {comp_cpu:.2} %, tick→latch p50 {p50:.2} p99 \
             {p99:.2} ms, stats {:?}",
            bad.len(),
            if fast.is_some() {
                "the P-cores"
            } else {
                "nothing: not a hybrid CPU"
            },
            src.stats()
        );
        drop(src);
        let look1 = gpu_look(Duration::from_millis(500));
        let gpu_busy = look0.0.max(look1.0);
        println!(
            "budget {label}: a low-priority context waited for the GPU p50 {:.2} / p90 {:.2} ms \
             before, p50 {:.2} / p90 {:.2} ms after",
            look0.0, look0.1, look1.0, look1.1
        );
        assert!(bad.is_empty(), "{label}: {:?}", &bad[..bad.len().min(5)]);
        assert_eq!(
            checks.checked,
            st1.latched - l0,
            "{label}: every latched frame is checked"
        );
        if fps < FPS_FLOOR {
            // Frames the loop never ticked for or never latched are the transport's, whatever the
            // GPU did; only frames the worker didn't render while another client held the GPU are
            // the machine's (its context is low priority on purpose: it yields to the desktop).
            // A worker that slow holds the ticks back too: the source keeps ≤ 2 unanswered
            // (`MAX_INFLIGHT`), and the worker renders the newest, so ~2 ticks a rendered frame.
            let ticks_owed = FPS_FLOOR.min(1.9 * rendered_fps);
            let loop_kept_up = ticked >= ticks_owed && fps >= rendered_fps - 1.0;
            assert!(
                loop_kept_up && gpu_busy >= GPU_BUSY_MS,
                "{label}: {fps:.2} fps ({ticked:.1} ticks/s sent of {ticks_owed:.1} owed, \
                 {rendered_fps:.1} frames/s rendered; a low-priority context waited p50 \
                 {gpu_busy:.2} ms for the GPU, {GPU_BUSY_MS} ms = busy)"
            );
            machine.push(format!(
                "{label}: {fps:.2} fps, the worker rendered {rendered_fps:.1} of {ticked:.1} \
                 ticks/s while another client held the GPU (a low-priority context waited p50 \
                 {gpu_busy:.2} ms for it)"
            ));
        }
        // The worker's work per frame, independent of contention: its user instructions and
        // its wake-ups. Measured 175–178 k (debug worker) and exactly 4 (the tick and the
        // release each wake the protocol thread, then the renderer) — any growth is real cost.
        if let Some(i) = instr_per_frame {
            assert!(
                i < INSTR_BUDGET_PER_FRAME,
                "{label}: {:.0} k user instructions per frame (budget {:.0} k)",
                i / 1e3,
                INSTR_BUDGET_PER_FRAME / 1e3
            );
        }
        // A tick the worker couldn't render (another GPU client held the GPU) wakes it twice, with
        // no release after it: 2.25 a tick and 2.25 a rendered frame = 4.5 a frame when all render.
        let ticks_in = (st1.ticks_sent - st0.ticks_sent) as f64;
        assert!(
            switches_per_frame * rendered < 2.25 * (ticks_in + rendered),
            "{label}: {switches_per_frame:.2} context switches per frame ({rendered} frames for \
             {ticks_in} ticks)"
        );
        // CPU time per frame is not the work: it moves with the clock (cores idle at 0.8 GHz
        // under the `powersave` governor, 5.3 GHz boosted — a light periodic load rarely ramps
        // them) and with other load (the same instructions took 0.3 → 5.4 M user cycles a
        // frame against 12 memory-streaming processes). Over budget with the work unchanged
        // (both checks above passed, on a counting machine) = the machine, not the worker:
        // said so, not failed. Without counters the CPU budget must hold as measured. The
        // compositor's `update` (this thread's CPU time inside it) moves the same way: over
        // budget only counts as the machine when the worker's figure does too.
        if worker_cpu >= CPU_BUDGET_PCT && instr_per_frame.is_some() {
            println!(
                "budget {label}: MACHINE, NOT WORK — worker CPU {worker_cpu:.2} % (compositor update \
                 {comp_cpu:.2} %) over {secs:.1} s with the per-frame work within budget \
                 ({work}); load {}",
                std::fs::read_to_string("/proc/loadavg")
                    .unwrap_or_default()
                    .trim()
            );
            continue;
        }
        assert!(
            worker_cpu < CPU_BUDGET_PCT,
            "{label}: worker CPU {worker_cpu:.2} %"
        );
        assert!(
            comp_cpu < CPU_BUDGET_PCT,
            "{label}: compositor update CPU {comp_cpu:.2} %"
        );
    }
    // Under the floor only for the machine: skipped for load, never a pass.
    if !machine.is_empty() {
        let why = machine.join("; ");
        assert!(
            common::skip_for_load("transport_meets_the_spike_budget", &why),
            "{why}: the GPU was busy, so the floor proves nothing — run it again on a quiet \
             desktop (scripts/test-player.sh names it as skipped for load)"
        );
    }
}

/// The spike's frame-rate floor (`dmabuf.md`): 144 ticks a second, one frame of slack.
const FPS_FLOOR: f64 = 143.0;

/// How long a low-priority context may wait for the GPU (`gpu_look`, p50) before the GPU
/// counts as held by another client. Measured on a 3070 Ti beside the desktop: 0.16 ms with
/// nothing else, 0.8 ms beside a default-priority client drawing 1 ms passes back to back (the
/// floor held), 3.0–3.3 ms beside 3.7 ms passes (the worker's 3.7 ms frames: 82–85 fps) and
/// 16.7 ms beside 10 ms passes (trivial frames: 90–93 fps).
const GPU_BUSY_MS: f64 = 1.0;

/// How long a low-priority context — the scene worker's kind — waits for the GPU, for `d`: a
/// one-pixel clear behind a fence every 5 ms on a context of its own (its own thread), each
/// polled until it signalled. Returns the p50 and p90, ms. A default-priority context isn't
/// always kept waiting by another client when the worker is (`transport_meets_the_spike_budget`).
fn gpu_look(d: Duration) -> (f64, f64) {
    std::thread::spawn(move || {
        let gfx = Gfx::new_offscreen_with(liascape_player::gfx::OffscreenOpts {
            priority: Some(liascape_player::gfx::Priority::Low),
            robust: false,
        })
        .expect("a low-priority context");
        let tex = gfx.tex(1, 1);
        let fbo = gfx.fbo(&tex);
        let gl = &gfx.gl;
        let mut waits = Vec::new();
        let end = Instant::now() + d;
        while Instant::now() < end {
            unsafe {
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo.id));
                gl.clear_color(0.0, 0.0, 0.0, 1.0);
                gl.clear(glow::COLOR_BUFFER_BIT);
                let f = gl.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0).unwrap();
                gl.flush();
                let t = Instant::now();
                loop {
                    let st = gl.client_wait_sync(f, 0, 0);
                    if st == glow::ALREADY_SIGNALED
                        || st == glow::CONDITION_SATISFIED
                        || t.elapsed() > Duration::from_millis(200)
                    {
                        break;
                    }
                    std::thread::sleep(Duration::from_micros(100));
                }
                waits.push(t.elapsed());
                gl.delete_sync(f);
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        waits.sort();
        let ms = |q: usize| waits[(waits.len() * q / 100).min(waits.len() - 1)].as_secs_f64() * 1e3;
        (ms(50), ms(90))
    })
    .join()
    .expect("the GPU look")
}

/// This thread's CPU time (`CLOCK_THREAD_CPUTIME_ID`: time it was preempted doesn't count).
fn thread_cpu() -> Duration {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
    Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
}

/// The spike's CPU budget per process (`dmabuf.md`).
const CPU_BUDGET_PCT: f64 = 5.0;

/// The worker's user instructions per 144 fps synthetic frame: measured 175–178 k (debug
/// worker, either config — `gpu_work` loops on the GPU) and ~102 k (release); 1.4× the debug
/// figure, so +40 % of user-space work fails whatever the machine is doing.
const INSTR_BUDGET_PER_FRAME: f64 = 250e3;

/// The worker's CPU % per window between consecutive `edges` (wall, CPU) ≥ 0.5 s apart, sorted.
fn cpu_windows(edges: &[(Instant, Duration)]) -> Vec<f64> {
    let mut w: Vec<f64> = edges
        .windows(2)
        .filter(|w| w[1].0 - w[0].0 >= Duration::from_millis(500))
        .map(|w| (w[1].1 - w[0].1).as_secs_f64() / (w[1].0 - w[0].0).as_secs_f64() * 100.0)
        .collect();
    w.sort_by(f64::total_cmp);
    w
}

/// The median of [`cpu_windows`] (∞ before the first window).
fn median_cpu(edges: &[(Instant, Duration)]) -> f64 {
    let w = cpu_windows(edges);
    w.get(w.len() / 2).copied().unwrap_or(f64::INFINITY)
}

/// Voluntary context switches of every thread of `pid` — its wake-ups (involuntary ones are
/// other load preempting it).
fn ctx_switches(pid: u32) -> u64 {
    std::fs::read_dir(format!("/proc/{pid}/task"))
        .map(|d| {
            d.flatten()
                .filter_map(|e| std::fs::read_to_string(e.path().join("status")).ok())
                .flat_map(|s| {
                    s.lines()
                        .filter_map(|l| {
                            let (k, v) = l.split_once(':')?;
                            (k == "voluntary_ctxt_switches")
                                .then(|| v.trim().parse::<u64>().ok())?
                        })
                        .collect::<Vec<_>>()
                })
                .sum()
        })
        .unwrap_or(0)
}

/// The names of a process's threads.
fn thread_names(pid: u32) -> Vec<String> {
    std::fs::read_dir(format!("/proc/{pid}/task"))
        .map(|d| {
            d.flatten()
                .filter_map(|e| std::fs::read_to_string(e.path().join("comm")).ok())
                .map(|c| c.trim().to_string())
                .collect()
        })
        .unwrap_or_default()
}

/// A scene without sound has nothing to play: its worker never starts the audio thread (it
/// polled for a sound 50×/s for the scene's whole life); one with sound does.
#[test]
fn audio_thread_only_for_a_scene_with_sound() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    for sound in [false, true] {
        let mut s = spec(Pattern::Solid);
        s.has_audio = sound;
        let mut src = open(&gfx, &format!("audio-thread-{sound}"), &s);
        assert!(run(&gfx, &mut src, Duration::from_secs(10), |s, _| s
            .stats()
            .latched
            >= 10));
        let names = thread_names(src.pid().unwrap());
        assert_eq!(
            names.iter().any(|n| n == "lia-scene-audio"),
            sound,
            "has_audio {sound}: worker threads {names:?}"
        );
    }
}

#[test]
fn worker_context_is_low_priority() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    let Some(granted) = gfx.context_priority() else {
        println!("SKIP: no EGL_IMG_context_priority on this display");
        return;
    };
    // The compositor keeps the driver default (see `gfx::OffscreenOpts`) — above the worker.
    assert_eq!(
        granted,
        liascape_player::gfx::Priority::Medium,
        "the compositor's default"
    );
    let mut src = open(&gfx, "prio", &spec(Pattern::Solid));
    assert!(run(&gfx, &mut src, Duration::from_secs(10), |s, _| s
        .stats()
        .latched
        >= 1));
    let tail = src.log_tail();
    assert!(
        tail.iter()
            .any(|l| l.contains("context priority requested low, granted low")),
        "{tail:?}"
    );
}

// ---------------------------------------------------------------- the `scene` Source kind

use common::harness::Harness;
use liascape_player::anim::PropPath;
use liascape_player::graph::PropValue;
use liascape_player::sources::SourceEvent;
use serde_json::json;

/// A harness (GPU + catalogue, else SKIP) with the scene lock held first.
fn harness(outputs: &[&str]) -> Option<(std::sync::MutexGuard<'static, ()>, Harness)> {
    let g = gpu_lock();
    let h = Harness::new(outputs)?;
    Some((g, h))
}

fn readies(h: &Harness, id: &str) -> usize {
    h.src_events
        .iter()
        .filter(|(_, i, e)| i == id && *e == SourceEvent::Ready)
        .count()
}

fn set(h: &mut Harness, path: &str, v: PropValue) {
    h.graph
        .set(&PropPath(path.to_string()), v)
        .unwrap_or_else(|e| panic!("set {path}: {e}"));
}

/// Tick for `d` of wall time (the harness clock follows the wall).
fn tick_for(h: &mut Harness, d: Duration) {
    let end = Instant::now() + d;
    while Instant::now() < end {
        h.tick();
    }
}

/// Ready is the first *latched* frame, at exactly `position` (the clock waits for it), and
/// it comes once.
#[test]
fn scene_ready_is_first_latched_frame() {
    let Some((_g, mut h)) = harness(&["VIRTUAL-1"]) else {
        return;
    };
    let id = h.scene(
        "t5-ready",
        &spec(Pattern::FrameIndex),
        json!({"position": 5.0}),
    );
    h.show("VIRTUAL-1", &id);
    let ok = h.tick_until(Duration::from_secs(10), |h| {
        h.host.scene(&id).is_some_and(|s| s.texture().is_some())
    });
    assert!(ok, "no frame: {:?}", h.src_events);
    let s = h.scene_src(&id);
    assert_eq!(readies(&h, &id), 1, "Ready with the first latched frame");
    assert!(h.bool(&format!("{id}.ready")));
    assert_eq!(
        (s.latched_seq(), s.latched_t()),
        (Some(0), Some(5.0)),
        "the frame of t = position"
    );
    assert_eq!(h.corner(&id), Some(marker_rgb(0)[0]));
    assert_eq!(h.str(&format!("{id}.kind")), "scene");
    tick_for(&mut h, Duration::from_millis(500));
    assert_eq!(readies(&h, &id), 1, "one Ready per load");
    assert!(h.scene_src(&id).stats().latched > 5, "it plays on");
    let tp = h.f64(&format!("{id}.time_pos"));
    assert!(
        (5.3..6.0).contains(&tp),
        "time_pos {tp} after ~0.5 s from 5.0"
    );
    assert_eq!(
        h.f64(&format!("{id}.width")),
        640.0,
        "exported at the output's cover size"
    );
}

/// A scene opened paused shows its first frame (Ready) and nothing else: exactly one tick.
#[test]
fn paused_scene_readies_with_its_first_frame() {
    let Some((_g, mut h)) = harness(&["VIRTUAL-1"]) else {
        return;
    };
    let id = h.scene(
        "t5-paused",
        &spec(Pattern::FrameIndex),
        json!({"paused": true}),
    );
    h.show("VIRTUAL-1", &id);
    h.wait_ready(&id);
    let px0 = h.corner(&id).expect("a frame");
    let t0 = h.f64(&format!("{id}.time_pos"));
    tick_for(&mut h, Duration::from_secs(1));
    let st = h.scene_src(&id).stats();
    assert_eq!(st.ticks_sent, 1, "exactly one tick: {st:?}");
    assert_eq!(st.latched, 1, "{st:?}");
    assert_eq!(h.corner(&id), Some(px0), "identical for 1 s");
    assert_eq!(h.f64(&format!("{id}.time_pos")), t0, "the clock is stopped");
    assert_eq!(readies(&h, &id), 1);
}

/// `paused` freezes the picture at once (no latch after the apply) and the clock; resuming
/// continues the clock where it stopped (within one tick).
#[test]
fn pause_freezes_picture_exactly() {
    let Some((_g, mut h)) = harness(&["VIRTUAL-1"]) else {
        return;
    };
    let id = h.scene("t5-pause", &spec(Pattern::FrameIndex), json!({}));
    h.show("VIRTUAL-1", &id);
    h.wait_ready(&id);
    tick_for(&mut h, Duration::from_millis(300));
    // Pause with a tick in flight: its frame must never latch.
    let ok = h.tick_until(Duration::from_secs(2), |h| {
        let st = h.scene_src(&id).stats();
        st.ticks_sent > st.frames_received
    });
    assert!(ok, "a tick in flight");
    let latched = h.scene_src(&id).stats().latched;
    let seq = h.scene_src(&id).latched_seq();
    let px = h.corner(&id);
    set(&mut h, &format!("{id}.paused"), PropValue::Bool(true));
    h.tick(); // the apply
    let frozen = h.f64(&format!("{id}.time_pos"));
    tick_for(&mut h, Duration::from_millis(500));
    let s = h.scene_src(&id);
    assert_eq!(s.stats().latched, latched, "no latch after the apply");
    assert_eq!(s.latched_seq(), seq);
    assert_eq!(h.corner(&id), px, "the held texture is exact");
    assert_eq!(h.f64(&format!("{id}.time_pos")), frozen, "time_pos frozen");
    set(&mut h, &format!("{id}.paused"), PropValue::Bool(false));
    h.tick();
    let resumed = h.f64(&format!("{id}.time_pos"));
    assert!(
        resumed >= frozen && resumed - frozen <= 1.0 / 30.0 + 0.02,
        "resume continues: {frozen} → {resumed}"
    );
    let ok = h.tick_until(Duration::from_secs(2), |h| {
        h.scene_src(&id).stats().latched > latched
    });
    assert!(ok, "frames flow again");
    let t = h.scene_src(&id).latched_t().unwrap();
    assert!(
        t >= frozen && t - frozen < 0.2,
        "the first frame after the resume: {t} vs {frozen}"
    );
}

/// `time_pos` advances at `speed` (speed scales a scene's animation), a
/// live `position` set jumps the clock.
#[test]
fn scene_clock_follows_speed_and_position() {
    let Some((_g, mut h)) = harness(&["VIRTUAL-1"]) else {
        return;
    };
    let id = h.scene(
        "t5-speed",
        &spec(Pattern::FrameIndex),
        json!({"speed": 2.0}),
    );
    h.show("VIRTUAL-1", &id);
    h.wait_ready(&id);
    let tp = format!("{id}.time_pos");
    let rate = |h: &mut Harness| {
        let (t0, w0) = (h.f64(&tp), Instant::now());
        tick_for(h, Duration::from_millis(800));
        (h.f64(&tp) - t0) / w0.elapsed().as_secs_f64()
    };
    let r = rate(&mut h);
    assert!((r - 2.0).abs() < 0.2, "speed 2: {r:.3} scene s per s");
    set(&mut h, &format!("{id}.speed"), PropValue::F64(0.5));
    h.tick();
    let r = rate(&mut h);
    assert!((r - 0.5).abs() < 0.1, "speed 0.5 live: {r:.3}");
    set(&mut h, &format!("{id}.position"), PropValue::F64(100.0));
    h.tick();
    let t = h.f64(&tp);
    assert!((100.0..100.1).contains(&t), "jumped: {t}");
    let ok = h.tick_until(Duration::from_secs(2), |h| {
        h.scene_src(&id).latched_t().is_some_and(|t| t >= 100.0)
    });
    assert!(ok, "frames of the new time");
}

/// The tick rate follows the outputs' `scene_fps` (WE's default 15), live, same worker.
#[test]
fn scene_tick_rate_follows_demand() {
    let Some((_g, mut h)) = harness(&["VIRTUAL-1"]) else {
        return;
    };
    let id = h.scene("t5-fps", &spec(Pattern::FrameIndex), json!({}));
    h.show("VIRTUAL-1", &id);
    h.wait_ready(&id);
    tick_for(&mut h, Duration::from_millis(300));
    let pid = h.scene_src(&id).pid();
    let fps = |h: &mut Harness, d: Duration| {
        let (l0, w0) = (h.scene_src(&id).stats().latched, Instant::now());
        tick_for(h, d);
        (h.scene_src(&id).stats().latched - l0) as f64 / w0.elapsed().as_secs_f64()
    };
    let f15 = fps(&mut h, Duration::from_secs(2));
    assert!(
        (f15 - 15.0).abs() <= 2.0,
        "default scene_fps 15 (WE's): {f15:.2}/s"
    );
    set(&mut h, "out:VIRTUAL-1.scene_fps", PropValue::F64(60.0));
    tick_for(&mut h, Duration::from_millis(500));
    let f60 = fps(&mut h, Duration::from_secs(1));
    assert!((f60 - 60.0).abs() <= 3.0, "scene_fps 60: {f60:.2}/s");
    assert_eq!(h.scene_src(&id).pid(), pid, "same worker");
    assert_eq!(h.scene_src(&id).tick_hz(), 60.0);
}

/// Wait until `deadline` or until a wake fd is readable, to the microsecond (`ppoll`).
fn wait_until(fds: &[std::os::fd::RawFd], deadline: Instant) {
    let d = deadline.saturating_duration_since(Instant::now());
    let mut pfds: Vec<libc::pollfd> = fds
        .iter()
        .map(|&fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        })
        .collect();
    let ts = libc::timespec {
        tv_sec: d.as_secs() as libc::time_t,
        tv_nsec: d.subsec_nanos() as libc::c_long,
    };
    unsafe {
        libc::ppoll(
            pfds.as_mut_ptr(),
            pfds.len() as libc::nfds_t,
            &ts,
            std::ptr::null(),
        )
    };
}

/// `vblanks` refreshes of output VIRTUAL-1 at exactly `mhz`, as the runtime runs them: the loop
/// wakes on the scene's wake fd, at the main tick (1 / the rounded refresh), at the pace timer's
/// deadline (`SourceHost::paced_ticks`) and at each vblank — the frame callback: the output
/// presents the scene's newest latched frame (its count is sampled) and the scene learns the
/// vblank grid (`SourceHost::set_vsync`). Returns the latched count shown at each vblank.
fn vblank_run(h: &mut Harness, id: &str, mhz: u32, vblanks: usize) -> Vec<u64> {
    use liascape_player::vsync::VsyncGrid;
    let period = VsyncGrid::period_of(mhz).unwrap();
    let main = Duration::from_secs_f64(1.0 / (mhz as f64 / 1000.0).round());
    let mut grid: Option<VsyncGrid> = None;
    let start = Instant::now();
    let (mut next_vb, mut next_main) = (start + period, start + main);
    let mut shown = Vec::with_capacity(vblanks);
    while shown.len() < vblanks {
        let pace = h.host.paced_ticks().0;
        let deadline = [Some(next_vb), Some(next_main), pace]
            .into_iter()
            .flatten()
            .min()
            .unwrap();
        wait_until(&h.host.wake_fds(), deadline);
        let now = Instant::now();
        h.host.update(&h.gfx, &mut h.graph);
        assert!(h.scene_src(id).error().is_none());
        while next_main <= now {
            next_main += main;
        }
        if now >= next_vb {
            shown.push(h.scene_src(id).stats().latched);
            let g = grid.get_or_insert(VsyncGrid::new(now, period));
            g.observe(now, period);
            h.host.set_vsync("VIRTUAL-1", *g);
            next_vb += period;
        }
    }
    shown
}

/// Over a run of vblanks showing a scene that should advance every `every` refreshes: frames
/// never shown (two latched within one refresh) and refreshes off that cadence (a frame held
/// longer or shorter than `every`).
fn beats(shown: &[u64], every: usize) -> (u64, usize) {
    let (mut skipped, mut off) = (0, 0);
    let mut held = 0;
    let mut first = true;
    for w in shown.windows(2) {
        let d = w[1] - w[0];
        if d == 0 {
            held += 1;
            continue;
        }
        skipped += d - 1;
        if !first && held + 1 != every {
            off += 1;
        }
        first = false;
        held = 0;
    }
    (skipped, off)
}

/// A scene whose tick rate is the refresh (`scene_fps` 0) or a divisor of it (30 on ~60 Hz)
/// ticks on the output's vblank grid, not on a timer at the rounded refresh: at 59.5 Hz
/// (`refresh_hz` 60) a 60 Hz timer puts two frames in one refresh every 2 s (one never shown)
/// and holds one for 3 refreshes instead of 2 every 4 s at 30. Over 4 s each: every refresh
/// shows a new frame (every other at 30), none skipped.
#[test]
fn a_scene_at_the_refresh_never_beats_against_the_vblank() {
    let Some((_g, mut h)) = harness(&["VIRTUAL-1"]) else {
        return;
    };
    h.graph
        .set_observed(
            &PropPath("out:VIRTUAL-1.refresh_hz".into()),
            PropValue::I64(60),
        )
        .unwrap();
    set(&mut h, "out:VIRTUAL-1.scene_fps", PropValue::F64(0.0));
    let id = h.scene("vsync-lock", &spec(Pattern::FrameIndex), json!({}));
    h.show("VIRTUAL-1", &id);
    h.wait_ready(&id);
    tick_for(&mut h, Duration::from_millis(300));
    assert_eq!(h.scene_src(&id).tick_hz(), 60.0, "scene_fps 0 = the rounded refresh");
    let at_refresh = vblank_run(&mut h, &id, 59_500, 240);
    let (skipped, off) = beats(&at_refresh, 1);
    let advanced = at_refresh.last().unwrap() - at_refresh[0];
    let at: Vec<usize> = (1..at_refresh.len())
        .filter(|&i| at_refresh[i] - at_refresh[i - 1] != 1)
        .collect();
    eprintln!("scene_fps 0 at 59.5 Hz: {advanced} frames over 239 refreshes, {skipped} never shown, {off} held (off at refreshes {at:?})");
    set(&mut h, "out:VIRTUAL-1.scene_fps", PropValue::F64(30.0));
    tick_for(&mut h, Duration::from_millis(300));
    let half = vblank_run(&mut h, &id, 59_500, 240);
    let (skipped30, off30) = beats(&half, 2);
    let advanced30 = half.last().unwrap() - half[0];
    eprintln!("scene_fps 30 at 59.5 Hz: {advanced30} frames over 239 refreshes, {skipped30} never shown, {off30} off the 2-refresh cadence");
    assert!(advanced >= 230, "a new frame at (nearly) every refresh: {advanced}");
    assert_eq!((skipped, off), (0, 0), "scene_fps 0: never shown, held");
    assert!(advanced30 >= 115, "a new frame every other refresh: {advanced30}");
    assert_eq!((skipped30, off30), (0, 0), "scene_fps 30: never shown, off cadence");
}

/// The worker GPU budget, live on one worker. A scene whose worker reports 20 ms of
/// GPU per frame (the synthetic `report_gpu_ms` knob — 600 ms/s at 30 fps) is throttled to
/// half its latched rate when its outputs miss 10 % of their frames, steps back up × 1.25 after
/// 5 s calm (a virtual budget clock), and `auto` off lifts the cap at once — the tick rate
/// follows each change, same pid. A light worker (the plain synthetic scene: its real
/// `GL_TIME_ELAPSED` reading is a fraction of a ms) is never throttled for the same misses.
#[test]
fn scene_budget_throttles_live_and_recovers() {
    let Some((_g, mut h)) = harness(&["VIRTUAL-1"]) else {
        return;
    };
    // 30 fps (20 ms × 30 = 600 ms of GPU a second; at WE's default 15 it would be under the
    // budget's 400 ms/s load bar)
    set(&mut h, "out:VIRTUAL-1.scene_fps", PropValue::F64(30.0));
    let mut heavy = spec(Pattern::FrameIndex);
    heavy.report_gpu_ms = Some(20.0);
    let id = h.scene("t8-heavy", &heavy, json!({}));
    h.show("VIRTUAL-1", &id);
    h.wait_ready(&id);
    tick_for(&mut h, Duration::from_millis(2500));
    let pid = h.scene_src(&id).pid();
    let fps = |h: &mut Harness, d: Duration| {
        let (l0, w0) = (h.scene_src(&id).stats().latched, Instant::now());
        tick_for(h, d);
        (h.scene_src(&id).stats().latched - l0) as f64 / w0.elapsed().as_secs_f64()
    };
    assert_eq!(h.scene_src(&id).gpu_ms().0, Some(20.0), "the knob's GPU time arrives");
    assert_eq!(h.scene_src(&id).throttle_cap(), None);
    let t0 = Duration::from_secs(1000);
    let budget = |h: &mut Harness, at: Duration, missed: f64, auto: bool| {
        h.host
            .scene_mut(&id)
            .expect("hosted")
            .observe_budget(at, missed, auto);
    };
    budget(&mut h, t0, 0.0, true);
    assert_eq!(h.scene_src(&id).throttle_cap(), None, "clean outputs: no cap");
    budget(&mut h, t0 + Duration::from_millis(500), 10.0, true);
    let cap = h.scene_src(&id).throttle_cap().expect("throttled");
    assert!((14.0..=16.0).contains(&cap), "half of ~30 fps: {cap}");
    assert_eq!(h.scene_src(&id).tick_hz(), cap, "ticks at the cap");
    assert_eq!(h.scene_src(&id).demand_hz(), 30.0, "the demand is kept");
    tick_for(&mut h, Duration::from_millis(500));
    let f = fps(&mut h, Duration::from_secs(2));
    assert!((f - cap).abs() <= 2.0, "throttled to {cap}: {f:.2}/s");
    assert_eq!(h.scene_src(&id).pid(), pid, "same worker");
    // Calm for 5 s of the budget's clock: one step up.
    budget(&mut h, t0 + Duration::from_secs(1), 0.0, true);
    budget(&mut h, t0 + Duration::from_millis(5500), 0.0, true);
    assert_eq!(h.scene_src(&id).throttle_cap(), Some(cap), "not before 5 s calm");
    budget(&mut h, t0 + Duration::from_secs(6), 0.0, true);
    assert_eq!(h.scene_src(&id).throttle_cap(), Some(cap * 1.25));
    // The setting off: fixed fps again at once.
    budget(&mut h, t0 + Duration::from_secs(7), 10.0, false);
    assert_eq!(h.scene_src(&id).throttle_cap(), None);
    assert_eq!(h.scene_src(&id).tick_hz(), 30.0);
    budget(&mut h, t0 + Duration::from_secs(10), 50.0, false);
    assert_eq!(h.scene_src(&id).throttle_cap(), None, "off never throttles");
    tick_for(&mut h, Duration::from_millis(500));
    let f = fps(&mut h, Duration::from_secs(2));
    assert!((f - 30.0).abs() <= 2.0, "back at 30: {f:.2}/s");
    assert_eq!(h.scene_src(&id).pid(), pid, "same worker");

    let light = h.scene("t8-light", &spec(Pattern::FrameIndex), json!({}));
    h.show("VIRTUAL-1", &light);
    h.wait_ready(&light);
    tick_for(&mut h, Duration::from_millis(2500));
    let (p50, p95) = h.scene_src(&light).gpu_ms();
    let (p50, p95) = (p50.expect("measured GPU time"), p95.unwrap());
    println!("light synthetic scene: gpu_ms p50 {p50:.3} p95 {p95:.3}");
    assert!(p50 > 0.0 && p50 < 5.0, "a trivial frame: {p50} ms");
    for i in 0..10 {
        h.host
            .scene_mut(&light)
            .unwrap()
            .observe_budget(t0 + Duration::from_millis(500 * i), 10.0, true);
    }
    assert_eq!(h.scene_src(&light).throttle_cap(), None, "a light worker is never the cause");
}

/// A live `path` change is a new worker on the new folder, the old frame held (never None)
/// until the new one's first frame — not a crash, not a restart.
#[test]
fn path_change_restarts_worker_and_holds_frame() {
    let Some((_g, mut h)) = harness(&["VIRTUAL-1"]) else {
        return;
    };
    let mut red = spec(Pattern::Solid);
    red.rgb = [255, 0, 0];
    let mut blue = spec(Pattern::Solid);
    blue.rgb = [0, 0, 255];
    let blue_dir = common::synthetic_scene("t5-path-blue", &blue);
    let id = h.scene("t5-path-red", &red, json!({}));
    h.show("VIRTUAL-1", &id);
    h.wait_ready(&id);
    let pid = h.scene_src(&id).pid().unwrap();
    let px = |h: &Harness| {
        let t = h
            .scene_src(&id)
            .texture()
            .expect("the texture is never None");
        common::read_rgba(&h.gfx, t, 100, 100)
    };
    assert_eq!(px(&h)[..3], [255, 0, 0]);
    set(
        &mut h,
        &format!("{id}.path"),
        PropValue::Str(blue_dir.to_str().unwrap().into()),
    );
    let mut reds = 0;
    let ok = h.tick_until(Duration::from_secs(10), |h| {
        let p = px(h);
        if p[..3] == [255, 0, 0] {
            reds += 1;
        }
        p[..3] == [0, 0, 255]
    });
    assert!(ok, "the new folder's frame: {:?}", h.src_events);
    let s = h.scene_src(&id);
    assert_ne!(s.pid(), Some(pid), "a new worker");
    assert!(reds >= 1, "the old frame was held meanwhile");
    let st = s.stats();
    assert_eq!((st.restarts, st.spawns), (0, 2), "not a crash: {st:?}");
    assert_eq!(readies(&h, &id), 2, "Ready once per load");
    assert!(
        !h.src_events
            .iter()
            .any(|(_, i, e)| i == &id && matches!(e, SourceEvent::Error { .. })),
        "{:?}",
        h.src_events
    );
    assert!(s.error().is_none() && s.broken().is_none());
}

/// A demand change that moves the largest output (a 2560×1440 output shows the scene too)
/// re-exports the ring once at the new cover size; the texture is never None meanwhile and
/// the old slots go once a new frame latched.
#[test]
fn demand_change_reexports_without_black() {
    let Some((_g, mut h)) = harness(&["VIRTUAL-1"]) else {
        return;
    };
    let mut s = spec(Pattern::FrameIndex);
    s.native = [3840, 2160];
    let id = h.scene("t5-demand", &s, json!({}));
    h.show("VIRTUAL-1", &id);
    h.wait_ready(&id);
    assert_eq!(
        h.scene_src(&id).size(),
        Some((640, 360)),
        "VIRTUAL-1's cover size"
    );
    let pid = h.scene_src(&id).pid();
    h.add_graph_output("BIG", 2560, 1440);
    h.show("BIG", &id);
    let ok = h.tick_until(Duration::from_secs(10), |h| {
        assert!(h.scene_src(&id).texture().is_some(), "never None");
        h.scene_src(&id).size() == Some((2560, 1440))
    });
    assert!(ok, "re-exported: {:?}", h.scene_src(&id).stats());
    tick_for(&mut h, Duration::from_millis(200));
    let src = h.scene_src(&id);
    let st = src.stats();
    assert_eq!((st.resizes, st.buffer_sets), (1, 2), "{st:?}");
    assert_eq!((st.rings, st.slots), (1, 3), "the old slots went: {st:?}");
    assert_eq!(src.pid(), pid, "same worker");
    assert_eq!(src.max_size(), [2560, 1440]);
    let tex = src.texture().unwrap();
    let seq = src.latched_seq().unwrap();
    check_frame(&h.gfx, tex, seq).expect("a whole frame at the new size");
}

// ---------------------------------------------------------------- real scenes

use std::path::{Path, PathBuf};

/// `patches/lwe/tests/fixtures/<name>` — real LWE projects that need no WE assets
/// (`min-scene`: a clear colour; `fail-scene`: its renderer build throws).
fn lwe_fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../patches/lwe/tests/fixtures")
        .join(name)
}

/// The worker was built with LWE (`--features` lists `lwe`); else the real-scene tests SKIP.
fn worker_has_lwe() -> bool {
    std::process::Command::new(env!("CARGO_BIN_EXE_liascape-scene-worker"))
        .arg("--features")
        .output()
        .ok()
        .and_then(|o| serde_json::from_slice::<Vec<String>>(&o.stdout).ok())
        .is_some_and(|f| f.iter().any(|x| x == "lwe"))
}

/// A fresh empty directory (an "assets dir" with nothing in it).
fn empty_dir(name: &str) -> PathBuf {
    static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let d = std::env::temp_dir().join(format!(
        "liascape-scene-test-{}-{name}-{}",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A real (non-synthetic) scene source on `dir` with `assets`.
fn open_real(
    gfx: &Gfx,
    name: &str,
    dir: &Path,
    assets: Option<&Path>,
    tweak: impl FnOnce(&mut SceneOpts),
) -> SceneSource {
    let mut o = SceneOpts::new(dir, env!("CARGO_BIN_EXE_liascape-scene-worker"));
    o.id = name.into();
    o.max_size = [640, 360];
    o.assets_dir = assets.map(|a| a.display().to_string());
    o.crash_dir = crash_dir(name);
    private_shader_cache(&mut o);
    tweak(&mut o);
    SceneSource::open_opts(gfx, o).expect("open the scene source")
}

/// `update` until `f` stops it or `limit` passes (errors allowed); whether `f` stopped it.
fn pump(
    gfx: &Gfx,
    src: &mut SceneSource,
    limit: Duration,
    mut f: impl FnMut(&mut SceneSource) -> bool,
) -> bool {
    let end = Instant::now() + limit;
    while Instant::now() < end {
        let mut p = libc::pollfd {
            fd: src.wake_fd(),
            events: libc::POLLIN,
            revents: 0,
        };
        unsafe { libc::poll(&mut p, 1, 2) };
        src.update(gfx);
        if f(src) {
            return true;
        }
    }
    false
}

fn crash_records(dir: &Path) -> usize {
    std::fs::read_dir(dir)
        .map(|r| {
            r.flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
                .count()
        })
        .unwrap_or(0)
}

/// A cold LWE build blocks the worker's renderer for up to seconds: its protocol thread keeps
/// answering pings meanwhile, so a 1.5 s load against a 300 ms hang timeout readies without
/// a single restart (RED with the reader not covering the load: `Hung` → restarts).
#[test]
fn slow_scene_load_keeps_the_heartbeat() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    let s = SyntheticSpec {
        load_ms: 1500,
        ..spec(Pattern::Solid)
    };
    let mut src = open_with(&gfx, "slow-load", &s, |o| {
        o.hang_timeout = Duration::from_millis(300);
    });
    let t = Instant::now();
    let ready = pump(&gfx, &mut src, Duration::from_secs(6), |s| s.is_ready());
    let took = t.elapsed();
    println!(
        "slow load: ready {ready} after {took:?}, stats {:?}",
        src.stats()
    );
    assert!(ready, "never ready: {:?} {:?}", src.error(), src.log_tail());
    assert!(
        took >= Duration::from_millis(1400),
        "the load took its time: {took:?}"
    );
    assert_eq!(src.stats().restarts, 0, "a slow load is not a hang");
    assert!(src.error().is_none() && src.broken().is_none());
}

/// Corpus under load: a load slowed by a saturated CPU outlasts the worker's base load bound
/// (`LIASCAPE_SCENE_LOAD_TIMEOUT_MS`, here 1 s) but keeps getting CPU time — it is covered
/// (Ready, no restart) up to the cap (4 × the bound); one asleep past the bound (a deadlock) is
/// still a hang, and so is one still busy at the cap. With a fixed bound the busy load
/// would be killed as hung at ~1.3 s and restarted, from scratch, every time.
#[test]
fn starved_scene_load_outlasts_the_load_timeout() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    // (load_ms, busy, ready without a restart?)
    for (load_ms, busy, covered) in [
        (2500, true, true),
        (2500, false, false),
        (6000, true, false),
    ] {
        let s = SyntheticSpec {
            load_ms,
            load_busy: busy,
            ..spec(Pattern::Solid)
        };
        let name = format!("starved-load-{load_ms}-{busy}");
        let mut src = open_with(&gfx, &name, &s, |o| {
            o.hang_timeout = Duration::from_millis(300);
            o.env
                .push(("LIASCAPE_SCENE_LOAD_TIMEOUT_MS".into(), "1000".into()));
        });
        let t = Instant::now();
        let ended = pump(&gfx, &mut src, Duration::from_secs(10), |s| {
            s.is_ready() || s.stats().restarts > 0
        });
        let took = t.elapsed();
        let restarts = src.stats().restarts;
        println!(
            "load {load_ms} ms busy {busy}: after {took:?} ready {} restarts {restarts}",
            src.is_ready()
        );
        assert!(ended, "{name}: neither ready nor restarted in 10 s");
        if covered {
            assert!(
                src.is_ready() && restarts == 0,
                "{name}: a starved load is not a hang"
            );
            assert!(
                took >= Duration::from_millis(2400),
                "{name}: the load took its time: {took:?}"
            );
        } else {
            assert!(
                !src.is_ready() && restarts >= 1,
                "{name}: must be killed as hung"
            );
            // the bound (1 s; the cap, 4 s, when busy) + the hang timeout and a ping period
            let bound = if busy { 4000 } else { 1000 };
            assert!(
                took < Duration::from_millis(bound + 1200),
                "{name}: hung only after {took:?}"
            );
        }
    }
}

/// Corpus under load: the observed `loading` (what the transition recipe waits on past its 10 s)
/// is true exactly while a live worker loads — from the open to the first frame — and false
/// once the scene shows a frame or its load failed (a B whose load failed must fail its switch
/// at once, not after `LOADING_READY_TIMEOUT`).
#[test]
fn scene_loading_spans_the_load_only() {
    use liascape_player::graph::PropValue;
    use liascape_player::scene::synthetic::Fail;
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    let loading = |s: &SceneSource| s.read("loading") == Some(PropValue::Bool(true));
    for fail in [false, true] {
        let s = SyntheticSpec {
            load_ms: 1200,
            fail: fail.then_some(Fail::Load),
            ..spec(Pattern::Solid)
        };
        let name = format!("loading-span-{fail}");
        let mut src = open_with(&gfx, &name, &s, |o| {
            o.hang_timeout = Duration::from_millis(300);
        });
        assert!(loading(&src), "{name}: loading from the open");
        // inside the load: still loading, no frame
        pump(&gfx, &mut src, Duration::from_millis(600), |_| false);
        assert!(loading(&src) && !src.is_ready(), "{name}: loading mid-load");
        let ended = pump(&gfx, &mut src, Duration::from_secs(6), |s| {
            s.is_ready() || s.error().is_some()
        });
        assert!(ended, "{name}: neither ready nor failed");
        if fail {
            assert!(src.error().is_some(), "{name}: the load failed");
        } else {
            assert!(src.is_ready(), "{name}: ready");
        }
        assert!(!loading(&src), "{name}: not loading after its end");
        assert_eq!(src.stats().restarts, 0, "{name}");
    }
}

/// The real LWE path end to end without WE's assets (D7 fixture `min-scene`, a 64×32 clear
/// colour): load + build in the worker, blit into the ring at the cover size, alpha forced to
/// 1, Ready.
#[test]
fn min_scene_renders_through_the_worker() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    if !worker_has_lwe() {
        println!("SKIP: liascape-scene-worker built without LWE");
        return;
    }
    let assets = empty_dir("min");
    let mut src = open_real(
        &gfx,
        "min",
        &lwe_fixture("min-scene"),
        Some(&assets),
        |_| {},
    );
    assert!(
        pump(&gfx, &mut src, Duration::from_secs(10), |s| s.is_ready()
            || s.error().is_some()),
        "never ready"
    );
    assert!(
        src.error().is_none(),
        "{:?} {:?}",
        src.error(),
        src.log_tail()
    );
    assert_eq!(src.native(), Some([64, 32]));
    assert_eq!(src.size(), Some((64, 32)), "never above native");
    let tex = src.texture().expect("a frame");
    for (x, y) in [(32, 16), (1, 1), (62, 30)] {
        let c = read_block(&gfx, tex, x, y, 1, 1);
        for (i, want) in [51u8, 102, 153, 255].iter().enumerate() {
            assert!(
                (c[i] as i32 - *want as i32).abs() <= 1,
                "pixel ({x},{y}) = {c:?}, want the clear colour 51 102 153 255"
            );
        }
    }
}

/// A real scene's project loads on the worker's preload thread, beside its EGL setup, and the
/// `Start` takes that load instead of loading again (`docs/player/modules/scene-worker.md` § The
/// worker binary): the load log line says it waited for a preload.
#[test]
fn real_scene_project_loads_beside_the_egl_setup() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    if !worker_has_lwe() {
        println!("SKIP: liascape-scene-worker built without LWE");
        return;
    }
    let assets = empty_dir("preload");
    let mut src = open_real(
        &gfx,
        "preload",
        &lwe_fixture("min-scene"),
        Some(&assets),
        |_| {},
    );
    assert!(
        pump(&gfx, &mut src, Duration::from_secs(10), |s| s.is_ready()
            || s.error().is_some()),
        "never ready"
    );
    assert!(src.error().is_none(), "{:?}", src.error());
    let tail = src.log_tail().join("\n");
    assert!(
        tail.lines()
            .any(|l| l.contains("lwe: loaded") && l.contains("; preloaded, waited")),
        "the Start loaded the project again:\n{tail}"
    );
    assert!(
        tail.lines().any(|l| l.contains("gfx: context priority") && l.contains(" ms")),
        "no EGL setup time in the log:\n{tail}"
    );
}

/// On NVIDIA a real scene's worker loads libcuda before the build, so the driver initialises
/// beside it and LWE's video textures hand their CUDA frames to GL through the CUDA–GL interop
/// (`docs/player/modules/scene-lwe-core.md`, video textures); `LIASCAPE_PLAYER_HWDEC_INTEROP=off`
/// keeps it out, as it keeps the compositor's CUDA interop out. Read from the worker's own
/// mappings: nothing else in a scene without video loads libcuda. The core is told the same
/// interop (`cuda`, or `no` with copy modes), so each video opens only what that list leads to
/// (host_api_test `video_players_load_only_the_hosts_interop`; `video_players_share_one_cuda_context`
/// plays two on one device).
#[test]
fn real_scene_worker_loads_libcuda_for_video_textures() {
    use liascape_player::sources::render_worker::HWDEC_INTEROP_ENV;
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    if !worker_has_lwe() {
        println!("SKIP: liascape-scene-worker built without LWE");
        return;
    }
    let vendor = unsafe { gfx.gl.get_parameter_string(glow::VENDOR) };
    if !vendor.to_ascii_lowercase().contains("nvidia") {
        println!("SKIP: GL vendor {vendor:?} has no CUDA interop");
        return;
    }
    if liascape_player::sources::render_worker::preload_libcuda().is_none() {
        println!("SKIP: no libcuda on this machine");
        return;
    }
    for (knob, want) in [("on", true), ("off", false)] {
        let assets = empty_dir("libcuda");
        let mut src = open_real(
            &gfx,
            &format!("libcuda-{knob}"),
            &lwe_fixture("min-scene"),
            Some(&assets),
            |o| o.env.push((HWDEC_INTEROP_ENV.into(), knob.into())),
        );
        assert!(
            pump(&gfx, &mut src, Duration::from_secs(10), |s| s.is_ready()
                || s.error().is_some()),
            "{knob}: never ready"
        );
        assert!(src.error().is_none(), "{knob}: {:?}", src.error());
        let pid = src.pid().expect("a live worker");
        let maps = std::fs::read_to_string(format!("/proc/{pid}/maps")).unwrap();
        let tail = src.log_tail().join("\n");
        assert_eq!(
            maps.contains("libcuda.so"),
            want,
            "{HWDEC_INTEROP_ENV}={knob}: libcuda mapped in the worker? log:\n{tail}"
        );
        assert_eq!(
            tail.contains("hwdec: libcuda loaded"),
            want,
            "{HWDEC_INTEROP_ENV}={knob}: the log tail:\n{tail}"
        );
        // LWE's video players are told to load that interop only, or none (copy modes)
        let told = if want {
            "video textures decode with hwdec nvdec,nvdec-copy,vaapi-copy,auto-copy, gpu-hwdec-interop cuda"
        } else {
            "video textures decode with hwdec nvdec-copy,vaapi-copy,auto-copy, gpu-hwdec-interop no"
        };
        assert!(
            tail.contains(told),
            "{HWDEC_INTEROP_ENV}={knob}: want {told:?} in the log tail:\n{tail}"
        );
    }
}

/// A scene's `systemfont_consolas` asks fontconfig for Consolas like any app, through the
/// system's configuration plus the worker's alias rules (`scene::fonts::ALIASES`), and the worker
/// reports in its `Ready` which family it was shown with (`render::font_stand_ins`). Hermetic: the
/// worker's fontconfig sees only a test configuration (`FONTCONFIG_FILE`) whose one folder holds
/// two freely licensed faces copied from this system (DejaVu Sans Mono and DejaVu Sans, never a
/// Microsoft font), renamed as they are scanned. With the mono one named "Cascadia Mono" and the
/// other "Inconsolata" (the core's own second choice), the alias puts Cascadia Mono first: the
/// text draws with it (LWE's font line) and the report says "Consolas shown with Cascadia Mono".
/// With the other named "Consolas", the real family wins over the alias and nothing is reported.
/// The text layers can't draw without WE's assets (none here); the core still picks their font.
#[test]
fn scene_text_reports_the_family_fontconfig_matched() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    if !worker_has_lwe() {
        println!("SKIP: liascape-scene-worker built without LWE");
        return;
    }
    let face = |family: &str| {
        std::process::Command::new("fc-match")
            .args(["-f", "%{file}", family])
            .output()
            .ok()
            .map(|o| PathBuf::from(String::from_utf8_lossy(&o.stdout).into_owned()))
            .filter(|p| {
                p.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("DejaVu"))
            })
    };
    let (Some(mono), Some(sans)) = (face("DejaVu Sans Mono"), face("DejaVu Sans")) else {
        println!("SKIP: fc-match finds no DejaVu Sans / DejaVu Sans Mono here");
        return;
    };
    let root = empty_dir("fonts");
    let fonts = root.join("fonts");
    std::fs::create_dir_all(&fonts).unwrap();
    for f in [&mono, &sans] {
        std::fs::copy(f, fonts.join(f.file_name().unwrap())).unwrap();
    }
    let rename = |from: &str, to: &str| {
        format!(
            "<match target=\"scan\"><test name=\"family\"><string>{from}</string></test>\
             <edit name=\"family\" mode=\"assign\" binding=\"same\"><string>{to}</string></edit></match>"
        )
    };
    let conf = |name: &str, sans_as: &str| {
        let p = root.join(format!("{name}.conf"));
        std::fs::write(
            &p,
            format!(
                "<?xml version=\"1.0\"?>\n<fontconfig><dir>{}</dir><cachedir>{}</cachedir>{}{}</fontconfig>\n",
                fonts.display(),
                root.join(format!("fc-cache-{name}")).display(),
                rename("DejaVu Sans Mono", "Cascadia Mono"),
                rename("DejaVu Sans", sans_as),
            ),
        )
        .unwrap();
        p
    };
    let scene = root.join("scene");
    std::fs::create_dir_all(&scene).unwrap();
    std::fs::write(
        scene.join("project.json"),
        r#"{"title":"fonts","type":"scene","file":"scene.json"}"#,
    )
    .unwrap();
    std::fs::write(
        scene.join("scene.json"),
        r#"{"camera":{"center":"0 0 -1","eye":"0 0 0","up":"0 1 0"},
            "general":{"clearcolor":"0.2 0.4 0.6","orthogonalprojection":{"width":64,"height":32}},
            "objects":[{"id":1,"name":"mono","text":"Consolas","font":"systemfont_consolas","pointsize":12}]}"#,
    )
    .unwrap();
    let assets = empty_dir("fonts-assets");
    let run = |name: &str, conf: &Path| {
        let mut src = open_real(&gfx, name, &scene, Some(&assets), |o| {
            o.env
                .push(("FONTCONFIG_FILE".into(), conf.display().to_string()));
        });
        assert!(
            pump(&gfx, &mut src, Duration::from_secs(15), |s| s.is_ready()
                || s.error().is_some()),
            "{name}: never ready {:?}",
            src.log_tail()
        );
        assert!(src.error().is_none(), "{name}: {:?} {:?}", src.error(), src.log_tail());
        let tail = src.log_tail().join("\n");
        let got = src
            .font_stand_ins()
            .unwrap_or_else(|| panic!("{name}: no fonts in the Ready:\n{tail}"))
            .to_vec();
        (got, tail)
    };
    let mono_file = fonts.join(mono.file_name().unwrap());
    let (got, tail) = run("fonts-alias", &conf("alias", "Inconsolata"));
    assert!(
        tail.lines()
            .any(|l| l.contains("'mono'") && l.ends_with(&format!("font systemfont_consolas -> {}", mono_file.display()))),
        "the text isn't drawn with the alias's Cascadia Mono ({}):\n{tail}",
        mono_file.display()
    );
    assert_eq!(
        got,
        [StandIn {
            font: "Consolas".into(),
            shown: "Cascadia Mono".into()
        }],
        "{tail}"
    );
    assert!(
        tail.lines().any(|l| l == "fonts: Consolas shown with Cascadia Mono"),
        "no stand-in line in the worker's log:\n{tail}"
    );
    let (got, tail) = run("fonts-real", &conf("real", "Consolas"));
    assert!(
        got.is_empty(),
        "an installed Consolas lost to its stand-in (`accept`, never `prefer`): {got:?}\n{tail}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// Set in the child [`real_workers_keep_the_shader_cache_in_the_tests_dir`] re-runs this binary
/// as: only then does [`lwe_cache_guard_child`] do anything.
const LWE_CACHE_GUARD_ENV: &str = "LIASCAPE_TEST_LWE_CACHE_GUARD";

/// A test's scene workers keep LWE's shader text cache in the test's temp dir, never in the
/// user's `$XDG_CACHE_HOME/liascape/lwe-shaders`: re-runs this binary with `XDG_CACHE_HOME`
/// naming a sentinel and `LIASCAPE_SCENE_SHADER_CACHE_DIR` unset, and loads `min-scene` through
/// the real worker there. The worker creates the cache folder it resolves at every load, so an
/// inherited default would appear in the sentinel.
#[test]
fn real_workers_keep_the_shader_cache_in_the_tests_dir() {
    if !worker_has_lwe() {
        println!("SKIP: liascape-scene-worker built without LWE");
        return;
    }
    let root = crash_dir("lweguard");
    let sentinel = root.join("callers-xdg-cache");
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "lwe_cache_guard_child",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(LWE_CACHE_GUARD_ENV, "1")
        .env("XDG_CACHE_HOME", &sentinel)
        .env_remove(liascape_player::gfx::shader_cache::LWE_DIR_ENV)
        .output()
        .expect("re-run this test binary");
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(
        !sentinel.exists(),
        "a test's worker put its shader text cache under the caller's XDG_CACHE_HOME\n{text}"
    );
    assert!(out.status.success(), "{text}");
    // the child skips where no GPU can load a scene (the nix build sandbox): nothing was proved either way
    if !text.contains("LWE_CACHE_GUARD_LOADED") && text.contains("SKIP:") {
        println!("SKIP: the child couldn't load a real scene here\n{text}");
        return;
    }
    assert!(
        text.contains("LWE_CACHE_GUARD_LOADED"),
        "the child never loaded a real scene: proved nothing\n{text}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// [`real_workers_keep_the_shader_cache_in_the_tests_dir`]'s child: a real-LWE load the way
/// every test makes one; its worker must have made the cache folder the suite gave it.
#[test]
fn lwe_cache_guard_child() {
    if std::env::var_os(LWE_CACHE_GUARD_ENV).is_none() {
        return;
    }
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    let assets = empty_dir("lweguard");
    let mut src = open_real(
        &gfx,
        "lweguard",
        &lwe_fixture("min-scene"),
        Some(&assets),
        |_| {},
    );
    assert!(
        pump(&gfx, &mut src, Duration::from_secs(10), |s| s.is_ready()
            || s.error().is_some()),
        "never ready"
    );
    assert!(src.error().is_none(), "{:?}", src.error());
    let own = PathBuf::from(
        std::env::var_os(liascape_player::gfx::shader_cache::LWE_DIR_ENV)
            .expect("tests/common sets it"),
    );
    assert!(own.is_dir(), "the worker didn't create its own {own:?}");
    println!("LWE_CACHE_GUARD_LOADED");
}

/// `liascape-scene-worker --prewarm <dir>` once: whether it exited 0, its JSON line, and how long
/// the process lived on after printing it.
fn prewarm(dir: &Path, assets: &Path, props: Option<&str>) -> (bool, serde_json::Value, Duration) {
    prewarm_in(dir, assets, props, None)
}

/// [`prewarm`] with `nv` as its NVIDIA shader cache folder (else this process's own).
fn prewarm_in(
    dir: &Path,
    assets: &Path,
    props: Option<&str>,
    nv: Option<&Path>,
) -> (bool, serde_json::Value, Duration) {
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_liascape-scene-worker"));
    cmd.arg("--prewarm").arg(dir).arg("--assets").arg(assets);
    if let Some(nv) = nv {
        cmd.env(liascape_player::gfx::shader_cache::PATH_ENV, nv);
    }
    if let Some(p) = props {
        cmd.args(["--props", p]);
    }
    run_prewarm(cmd)
}

/// Runs a `--prewarm` command: [`prewarm`]'s three answers.
fn run_prewarm(mut cmd: std::process::Command) -> (bool, serde_json::Value, Duration) {
    use std::io::BufRead;
    let mut child = cmd
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("run the worker");
    // its line, read on a thread: a worker stuck in its setup or build is killed, not waited for
    let out = child.stdout.take().unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = std::io::BufReader::new(out).read_line(&mut line);
        let _ = tx.send(line);
    });
    let Ok(line) = rx.recv_timeout(Duration::from_secs(30)) else {
        let _ = child.kill();
        let _ = child.wait();
        panic!("no line within 30 s: killed");
    };
    let t = std::time::Instant::now();
    // how long the process outlived its line: its scene and GPU memory go only with it (waited
    // for, killed if need be, before its line is judged: a bad line never leaves it running)
    let status = loop {
        if let Some(st) = child.try_wait().unwrap() {
            break st;
        }
        if t.elapsed() > Duration::from_secs(5) {
            let _ = child.kill();
            break child.wait().unwrap();
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    let lived = t.elapsed();
    let v = serde_json::from_str(line.trim())
        .unwrap_or_else(|_| panic!("no JSON line: {line:?} (its stderr is above)"));
    (status.success(), v, lived)
}

/// A prewarm of a scene with live video textures ends as cleanly as a worker does
/// (`real_worker_with_video_textures_ends_cleanly`): exit 0 right after its line, never a signal or
/// a hang, with the CUDA interop and with the copy modes — its build's scene and context are never
/// torn down under the decoders' threads before `_exit`. Each run asks for other user properties,
/// so each is a build (no warm mark).
#[test]
fn real_scene_prewarm_with_video_textures_ends_cleanly() {
    use liascape_player::sources::render_worker::HWDEC_INTEROP_ENV;
    let _g = gpu_lock();
    if common::headless_gl().is_none() {
        return;
    }
    if !worker_has_lwe() {
        println!("SKIP: liascape-scene-worker built without LWE");
        return;
    }
    let Some(scene) = video_scene(2) else {
        println!("SKIP: no ffmpeg that encodes H.264");
        return;
    };
    let assets = empty_dir("prewarm-video-assets");
    let mut bad = Vec::new();
    for interop in ["on", "off"] {
        for i in 0..4 {
            let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_liascape-scene-worker"));
            cmd.arg("--prewarm").arg(&scene).arg("--assets").arg(&assets);
            cmd.args(["--props", &format!("{{\"run\": \"{interop}-{i}\"}}")]);
            cmd.env(HWDEC_INTEROP_ENV, interop);
            let (ok, v, lived) = run_prewarm(cmd);
            if !ok || v["warm"] != json!(false) || lived >= Duration::from_secs(1) {
                bad.push((interop, i, ok, v, lived));
            }
        }
    }
    assert!(bad.is_empty(), "prewarms that didn't build and exit 0 at once:\n{bad:#?}");
}

/// `--prewarm` (the player's `worker::prewarm`) builds a real scene offscreen and leaves its warm
/// mark (`scene::warm`) beside the core's text cache, and its process exits right after its line
/// (the scene and its GPU memory go with it); asked again it finds the mark and ends before any
/// GL work (`warm: true`). Other user properties are another build. A scene a worker loaded is
/// warm too, so a prewarm after it plays has nothing to do.
#[test]
fn real_scene_prewarm_marks_the_scene_warm() {
    let _g = gpu_lock();
    if common::headless_gl().is_none() {
        return;
    }
    if !worker_has_lwe() {
        println!("SKIP: liascape-scene-worker built without LWE");
        return;
    }
    let assets = empty_dir("prewarm");
    // a copy of its own: the suite's text cache is shared by this process's tests
    let scene = empty_dir("prewarm-scene");
    for f in std::fs::read_dir(lwe_fixture("min-scene")).unwrap().flatten() {
        std::fs::copy(f.path(), scene.join(f.file_name())).unwrap();
    }
    let (ok, v, lived) = prewarm(&scene, &assets, None);
    assert!(ok, "{v}");
    assert_eq!(v["warm"], json!(false), "the first is a build: {v}");
    assert!(v["build_ms"].as_f64().is_some(), "{v}");
    // the build's scene, context and GPU memory go with the process, right after its line
    assert!(lived < Duration::from_secs(1), "lived on {lived:?} after its line");
    let (ok, v, _) = prewarm(&scene, &assets, None);
    assert!(ok, "{v}");
    assert_eq!(v["warm"], json!(true), "the second finds the mark: {v}");
    assert!(v.get("build_ms").is_none(), "no build: {v}");
    let (_, v, _) = prewarm(&scene, &assets, Some(r#"{"x": 1}"#));
    assert_eq!(v["warm"], json!(false), "other properties are another build: {v}");

    // a load through the real worker leaves the mark too
    let played = empty_dir("prewarm-played");
    for f in std::fs::read_dir(lwe_fixture("min-scene")).unwrap().flatten() {
        std::fs::copy(f.path(), played.join(f.file_name())).unwrap();
    }
    let Some(gfx) = common::headless_gl() else { return };
    let mut src = open_real(&gfx, "prewarm-played", &played, Some(&assets), |_| {});
    assert!(
        pump(&gfx, &mut src, Duration::from_secs(10), |s| s.is_ready() || s.error().is_some()),
        "never ready"
    );
    assert!(src.error().is_none(), "{:?}", src.error());
    drop(src);
    // under the NVIDIA cache folder that worker had (`open_real`): another folder is another key
    let nv = common::shader_cache_dir(&crash_dir("prewarm-played"));
    let (ok, v, _) = prewarm_in(&played, &assets, None, Some(&nv));
    assert!(ok, "{v}");
    assert_eq!(v["warm"], json!(true), "a played scene is warm: {v}");
    let (_, v, _) = prewarm(&played, &assets, None);
    assert_eq!(
        v["warm"],
        json!(false),
        "another NVIDIA cache folder doesn't hold its programs: {v}"
    );
}

/// A scene whose renderer build fails (`fail-scene`: an object with a missing parent — the
/// same outcome as WE's assets missing) is a fatal error: no restart, no crash record, the
/// worker idles until stopped and then exits on its own (never a SIGSEGV loop, `docs/player/spikes/lwe-core.md` §4.4).
#[test]
fn renderer_build_failure_is_broken_not_a_segfault() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    if !worker_has_lwe() {
        println!("SKIP: liascape-scene-worker built without LWE");
        return;
    }
    let assets = empty_dir("failbuild");
    let mut src = open_real(
        &gfx,
        "failbuild",
        &lwe_fixture("fail-scene"),
        Some(&assets),
        |_| {},
    );
    let pid = src.pid().expect("spawned");
    assert!(
        pump(&gfx, &mut src, Duration::from_secs(10), |s| s
            .error()
            .is_some()),
        "no error"
    );
    let e = src.error().unwrap().to_string();
    assert!(e.contains("renderer build failed"), "{e}");
    assert!(
        e.contains(&assets.display().to_string()),
        "names the assets dir: {e}"
    );
    pump(&gfx, &mut src, Duration::from_millis(500), |_| false);
    assert_eq!(src.stats().restarts, 0);
    assert!(src.broken().is_none());
    assert_eq!(crash_records(&crash_dir("failbuild")), 0);
    drop(src);
    let t = Instant::now();
    while unsafe { libc::kill(pid as i32, 0) } == 0 && t.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(
        t.elapsed() < Duration::from_secs(1),
        "the worker went on its own after quit"
    );
}

/// Review Focus #1 at the worker: a missing folder, one without `project.json` (Steam still
/// downloading) and a truncated scene all fail cleanly — `load failed`, no restart, no crash
/// record.
#[test]
fn missing_or_half_downloaded_scene_fails_cleanly() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    if !worker_has_lwe() {
        println!("SKIP: liascape-scene-worker built without LWE");
        return;
    }
    let assets = empty_dir("missing");
    let half = empty_dir("half-downloaded");
    std::fs::write(half.join("scene.pkg"), b"PKGV0001").unwrap();
    let trunc = empty_dir("truncated");
    std::fs::copy(
        lwe_fixture("min-scene/project.json"),
        trunc.join("project.json"),
    )
    .unwrap();
    let full = std::fs::read(lwe_fixture("min-scene/scene.json")).unwrap();
    std::fs::write(trunc.join("scene.json"), &full[..full.len() / 2]).unwrap();
    for (name, dir, want) in [
        (
            "gone",
            PathBuf::from("/nonexistent/431960/123"),
            "does not exist",
        ),
        ("half", half, "no project.json"),
        ("trunc", trunc, "load failed"),
    ] {
        let mut src = open_real(&gfx, name, &dir, Some(&assets), |_| {});
        assert!(
            pump(&gfx, &mut src, Duration::from_secs(10), |s| s
                .error()
                .is_some()),
            "{name}: no error"
        );
        let e = src.error().unwrap().to_string();
        println!("{name}: {e}");
        assert!(e.contains("load failed") && e.contains(want), "{name}: {e}");
        pump(&gfx, &mut src, Duration::from_millis(300), |_| false);
        assert_eq!(src.stats().restarts, 0, "{name}");
        assert!(src.broken().is_none(), "{name}");
        assert_eq!(crash_records(&crash_dir(name)), 0, "{name}");
    }
}

/// On-machine: real Workshop scenes with the owner's WE assets, `LIASCAPE_PLAYER_TEST_SCENES=<the
/// 431960 folder>` (SFW: `~/.local/share/Steam/steamapps/workshop/content/431960`), else SKIP
/// (FAIL under `LIASCAPE_REQUIRE_SCENES=1`). Each: Ready ≤ 3 s (incl. the cold build), frames at 1 s
/// and 3 s of scene time non-blank, opaque and different, exported at the cover size (never
/// native), no GL error. Frames go to `LIASCAPE_PLAYER_TEST_SCENES_OUT` (default
/// `<tmp>/liascape-real-scenes`).
#[test]
fn real_scenes_render_and_animate() {
    let _g = gpu_lock();
    let require = std::env::var("LIASCAPE_REQUIRE_SCENES").is_ok_and(|v| v == "1");
    let skip = |why: &str| {
        assert!(!require, "LIASCAPE_REQUIRE_SCENES=1 but: {why}");
        println!("SKIP: {why}");
    };
    let Some(root) = std::env::var_os("LIASCAPE_PLAYER_TEST_SCENES").map(PathBuf::from) else {
        return skip("LIASCAPE_PLAYER_TEST_SCENES is not set");
    };
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    if !worker_has_lwe() {
        return skip("liascape-scene-worker built without LWE");
    }
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let assets = match liascape_player::scene::assets::resolve(None, &home) {
        Ok(a) => a,
        Err(e) => return skip(&e),
    };
    let out = std::env::var_os("LIASCAPE_PLAYER_TEST_SCENES_OUT")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("liascape-real-scenes"));
    std::fs::create_dir_all(&out).unwrap();
    for id in ["1726902114", "2371103399", "2134765860"] {
        let dir = root.join(id);
        if !dir.is_dir() {
            skip(&format!("{} is not installed", dir.display()));
            continue;
        }
        let mut src = open_real(&gfx, &format!("real-{id}"), &dir, Some(&assets), |o| {
            o.stepped = true;
            o.max_size = [1920, 1080];
        });
        let t = Instant::now();
        src.step_to(0.0);
        let ready = pump(&gfx, &mut src, Duration::from_secs(10), |s| {
            s.is_ready() || s.error().is_some()
        });
        let ready_ms = t.elapsed().as_millis();
        assert!(
            ready && src.error().is_none(),
            "{id}: {:?} {:?}",
            src.error(),
            src.log_tail()
        );
        // 30 fps of scene time, like playback (particles integrate per frame; three far-apart
        // ticks barely move them), capturing the frames at 1 s and 3 s.
        let mut shots = Vec::new();
        for f in 1..=90u32 {
            let at = f as f64 / 30.0;
            src.step_to(at);
            assert!(
                pump(&gfx, &mut src, Duration::from_secs(5), |s| {
                    s.step_status() == liascape_player::sources::StepStatus::Done
                }),
                "{id}: frame at {at} s"
            );
            if f == 30 || f == 90 {
                let tex = src.texture().unwrap();
                let px = read_block(&gfx, tex, 0, 0, tex.w, tex.h);
                let p = out.join(format!("{id}-{}s.png", f / 30));
                gfx.write_png_source(tex, &p).unwrap();
                shots.push((p, px));
            }
        }
        let (w, h) = src.size().unwrap();
        let native = src.native().unwrap();
        let lit = shots[1]
            .1
            .chunks_exact(4)
            .filter(|c| c[0] as u32 + c[1] as u32 + c[2] as u32 > 24)
            .count();
        let opaque = shots[1].1.chunks_exact(4).all(|c| c[3] == 255);
        let changed = shots[0]
            .1
            .chunks_exact(4)
            .zip(shots[1].1.chunks_exact(4))
            .filter(|(a, b)| a[..3] != b[..3])
            .count();
        let gl_errors: Vec<String> = src
            .log_tail()
            .into_iter()
            .filter(|l| l.contains("GL error"))
            .collect();
        println!(
            "{id}: ready {ready_ms} ms, native {native:?} -> export {w}x{h}, lit {lit}, \
             changed 1s->3s {changed} px, shots {} {}",
            shots[0].0.display(),
            shots[1].0.display()
        );
        assert!(ready_ms <= 3000, "{id}: Ready took {ready_ms} ms");
        assert!(w <= native[0] && h <= native[1], "{id}: never above native");
        assert!(
            w >= 1920.min(native[0]) && h >= 1080.min(native[1]),
            "{id}: covers the demand"
        );
        assert!(lit > (w * h / 10) as usize, "{id}: blank frame ({lit} lit)");
        assert!(opaque, "{id}: alpha forced to 1");
        assert!(changed > 0, "{id}: not animating");
        assert!(gl_errors.is_empty(), "{id}: {gl_errors:?}");
    }
}

// ---------------------------------------------------------------- the crash policy

/// A crashed worker's restart resumes at the scene time of the frame it left on screen —
/// exactly that `t`, not the compositor's clock moved on by the outage; the picture is held
/// (identical) from the restart until the new worker's first frame, and `time_pos` never
/// jumps (the scene clock stops while no worker renders) — the restarted worker's first frame
/// is never the outage past the held one.
#[test]
fn crash_holds_last_frame_and_resumes_at_position() {
    let Some((_g, mut h)) = harness(&["VIRTUAL-1"]) else {
        return;
    };
    let id = h.scene(
        "t10-resume",
        &spec(Pattern::FrameIndex),
        json!({"position": 2.0}),
    );
    h.show("VIRTUAL-1", &id);
    h.wait_ready(&id);
    let tp = format!("{id}.time_pos");
    assert!(
        h.tick_until(Duration::from_secs(10), |h| h.f64(&tp) >= 3.0),
        "never reached t = 3"
    );
    let period = 1.0 / h.scene_src(&id).tick_hz();
    let pid = h.scene_src(&id).pid().expect("a worker");
    let gen0 = h.scene_src(&id).stats().latched_gen;
    let kill_tp = h.f64(&tp);
    unsafe { libc::kill(pid as i32, libc::SIGKILL) };
    let mut samples: Vec<(Instant, f64)> = vec![(Instant::now(), kill_tp)];
    // (the held frame's t, the output's marker) once the restart is under way
    let mut held: Option<(f64, [u8; 4])> = None;
    let mut held_checks = 0;
    let ok = h.tick_until(Duration::from_secs(10), |h| {
        samples.push((Instant::now(), h.f64(&tp)));
        let s = h.scene_src(&id);
        if s.stats().latched_gen != gen0 {
            return true;
        }
        if s.stats().restarts >= 1 {
            let px = h.out_corner("VIRTUAL-1");
            match &held {
                None => held = Some((s.latched_t().expect("the held frame"), px)),
                Some((_, p)) => {
                    assert_eq!(&px, p, "the held picture changed during the restart");
                    held_checks += 1;
                }
            }
        }
        false
    });
    assert!(ok, "no frame from the restarted worker: {:?}", h.src_events);
    let (held_t, _) = held.expect("the restart was seen before the new frame");
    assert!(held_checks > 0, "the restart took no tick at all");
    let s = h.scene_src(&id);
    assert_ne!(s.pid(), Some(pid), "a new worker");
    assert_eq!(s.stats().restarts, 1);
    let t_new = s.latched_t().unwrap();
    println!("killed at time_pos {kill_tp:.4}; held t {held_t:.4}; first new frame t {t_new:.4}");
    assert!(
        (t_new - held_t).abs() < 1e-6,
        "the restarted worker's first frame is t = {t_new}, the held frame was t = {held_t}"
    );
    assert!(
        held_t >= kill_tp - period - 0.02,
        "the held frame t = {held_t} is more than a tick before the kill ({kill_tp})"
    );
    let tp_new = h.f64(&tp);
    assert!(
        (tp_new - held_t).abs() <= period + 0.02,
        "time_pos {tp_new} at the first new frame, the held frame was {held_t}"
    );
    for w in samples.windows(2) {
        let (dw, ds) = (
            w[1].0.duration_since(w[0].0).as_secs_f64(),
            w[1].1 - w[0].1,
        );
        assert!(
            ds >= -0.1 && ds <= dw + 0.1,
            "time_pos jumped {:.3} → {:.3} in {dw:.3} s",
            w[0].1,
            w[1].1
        );
    }
    // It plays on from there.
    tick_for(&mut h, Duration::from_millis(400));
    let tp_after = h.f64(&tp);
    assert!(
        (tp_after - held_t - 0.4).abs() <= 0.15,
        "time_pos {tp_after} 0.4 s after resuming at {held_t}"
    );
    assert_eq!(readies(&h, &id), 1, "a restart is not a load");
    assert!(
        !h.src_events
            .iter()
            .any(|(_, i, e)| i == &id && matches!(e, SourceEvent::Error { .. })),
        "{:?}",
        h.src_events
    );
}

/// The green test preview (mpv's ordered dither may move a channel by one).
fn green(px: [u8; 4]) -> bool {
    px[0] <= 3 && px[1] >= 252 && px[2] <= 3
}

/// A worker that crashes before its first frame (every one: `crash_after_ms 0`) has nothing
/// to hold: the source shows its `preview` image while it restarts and once it is broken
/// (3 restarts) — never black, never anything else. `broken` is observed in the graph, one
/// `Error`, no `Ready`.
#[test]
fn crash_before_first_frame_shows_preview() {
    let Some((_g, mut h)) = harness(&["VIRTUAL-1"]) else {
        return;
    };
    let png = common::solid_png("t10-preview-green", [0, 255, 0]);
    let mut sp = spec(Pattern::Solid);
    sp.rgb = [255, 0, 0];
    sp.crash_after_ms = Some(0);
    let id = h.scene(
        "t10-preview",
        &sp,
        json!({"preview": png.to_str().unwrap()}),
    );
    h.show("VIRTUAL-1", &id);
    let mut shown_before_broken = 0;
    let ok = h.tick_until(Duration::from_secs(15), |h| {
        let s = h.scene_src(&id);
        if let Some(t) = s.texture() {
            let px = common::read_rgba(&h.gfx, t, t.w / 2, t.h / 2);
            assert!(green(px), "only the preview may show: {px:?}");
            if s.broken().is_none() {
                shown_before_broken += 1;
            }
        }
        s.broken().is_some()
    });
    assert!(ok, "never broken: {:?}", h.src_events);
    // The preview stays (an image open may still be finishing at the break).
    let ok = h.tick_until(Duration::from_secs(5), |h| {
        h.scene_src(&id).texture().is_some() && green(h.out_corner("VIRTUAL-1"))
    });
    assert!(ok, "the broken scene shows its preview on the output");
    tick_for(&mut h, Duration::from_millis(300));
    assert!(green(h.out_corner("VIRTUAL-1")), "and keeps it");
    println!("preview shown on {shown_before_broken} ticks before the break");
    let s = h.scene_src(&id);
    assert_eq!(s.stats().restarts, 3);
    assert!(s.pid().is_none(), "no worker once broken");
    assert!(h.bool(&format!("{id}.broken")), "observed `broken`");
    assert_eq!(readies(&h, &id), 0, "never a frame of the scene itself");
    let errors = h
        .src_events
        .iter()
        .filter(|(_, i, e)| i == &id && matches!(e, SourceEvent::Error { .. }))
        .count();
    assert_eq!(errors, 1, "{:?}", h.src_events);
}

/// A GPU context loss in the worker (`EGL_NV_robustness_video_memory_purge`, a GPU reset —
/// here the synthetic `context_lost_after_ms`: every worker reports `ContextLost` 600 ms after
/// its start) is a crash restart: the compositor kills and restarts it through the same
/// budget, the frame held meanwhile; the 4th within 60 s is broken, its crash record naming
/// the context loss.
#[test]
fn context_lost_is_a_restart() {
    let Some((_g, mut h)) = harness(&["VIRTUAL-1"]) else {
        return;
    };
    let mut sp = spec(Pattern::FrameIndex);
    sp.context_lost_after_ms = Some(600);
    let id = h.scene("t10-ctxlost", &sp, json!({}));
    h.show("VIRTUAL-1", &id);
    h.wait_ready(&id);
    let pid = h.scene_src(&id).pid().unwrap();
    let gen0 = h.scene_src(&id).stats().latched_gen;
    let ok = h.tick_until(Duration::from_secs(10), |h| {
        assert!(h.scene_src(&id).texture().is_some(), "the frame went away");
        h.scene_src(&id).stats().latched_gen > gen0
    });
    assert!(ok, "no restart after the context loss: {:?}", h.src_events);
    let s = h.scene_src(&id);
    assert_eq!(s.stats().restarts, 1);
    assert_ne!(s.pid(), Some(pid), "a new worker");
    let tail = s.log_tail().join("\n");
    assert!(
        tail.contains("GL context lost"),
        "the restart names the context loss:\n{tail}"
    );
    assert!(s.broken().is_none() && s.error().is_none());
    let ok = h.tick_until(Duration::from_secs(15), |h| {
        h.scene_src(&id).broken().is_some()
    });
    assert!(ok, "never broken after repeated context losses");
    let s = h.scene_src(&id);
    assert_eq!(s.stats().restarts, 3);
    assert!(s.texture().is_some(), "the last frame is kept");
    let reason = s.broken().unwrap().to_string();
    let rec = reason
        .split("crash record ")
        .nth(1)
        .and_then(|r| r.strip_suffix(')'))
        .expect("the record path in the reason");
    let rec: serde_json::Value =
        serde_json::from_slice(&std::fs::read(rec).expect("the crash record")).unwrap();
    assert!(
        rec["reason"]
            .as_str()
            .is_some_and(|r| r.contains("GL context lost")),
        "{rec}"
    );
    assert!(h.bool(&format!("{id}.broken")));
}

// ---- Scene loudness: the shared `Book` across sources (docs/player/modules/scene-loudness.md) ----

fn tone_spec() -> SyntheticSpec {
    SyntheticSpec {
        pattern: Pattern::Solid,
        native: [640, 360],
        has_audio: true,
        tone_hz: 1000.0,
        tone_dbfs: -20.0,
        ..SyntheticSpec::default()
    }
}

/// A learner state of `blocks` blocks at −20 LUFS (`Learner::state_json`'s shape).
fn loud_state(blocks: u64) -> serde_json::Value {
    serde_json::json!({"v": 1, "first": 500, "counts": [blocks], "peak_dbfs": -20.0})
}

fn open_loud(
    gfx: &Gfx,
    name: &str,
    id: &str,
    book: &liascape_player::audio::loudness::SharedBook,
    tweak: impl FnOnce(&mut SceneOpts),
) -> SceneSource {
    open_with(gfx, name, &tone_spec(), |o| {
        o.id = id.into();
        o.tick_hz = 30.0;
        o.max_size = [640, 360];
        o.loudness_window_s = 2.0;
        o.loudness_cap_s = 1e6;
        o.loudness_book = Some(book.clone());
        tweak(o);
    })
}

/// Update every source until `f` says stop or `limit` passes.
fn run_all(
    gfx: &Gfx,
    srcs: &mut [&mut SceneSource],
    limit: Duration,
    mut f: impl FnMut(&mut [&mut SceneSource]) -> bool,
) -> bool {
    let end = Instant::now() + limit;
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(2));
        for s in srcs.iter_mut() {
            s.update(gfx);
            assert!(s.error().is_none(), "scene error: {:?}", s.error());
        }
        if f(srcs) {
            return true;
        }
    }
    false
}

fn loud(s: &SceneSource, k: &str) -> serde_json::Value {
    s.worker_info()["loudness"][k].clone()
}

/// A source dropped without its teardown (`Drop`) still leaves its path: the older source of
/// the path measures on (without the `Drop`, the dropped one would stay the head and nothing
/// would be measured any more). Also: the newer source measures only from its first segment.
#[test]
fn dropped_scene_source_hands_its_loudness_over() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    let book = liascape_player::audio::loudness::Book::shared();
    let mut a = open_loud(&gfx, "loud-drop", "a", &book, |_| {});
    assert!(run_all(&gfx, &mut [&mut a], Duration::from_secs(10), |s| {
        loud(s[0], "seconds").as_f64().unwrap_or(0.0) >= 0.5
    }), "a measures");
    let mut b = open_loud(&gfx, "loud-drop", "b", &book, |_| {});
    assert_eq!(loud(&b, "measuring"), serde_json::json!(false), "b pending until it sounds");
    assert_eq!(loud(&a, "measuring"), serde_json::json!(true));
    assert!(run_all(&gfx, &mut [&mut a, &mut b], Duration::from_secs(10), |s| {
        loud(s[1], "measuring") == serde_json::json!(true)
    }), "b takes over at its first segment");
    assert!(b.worker_info()["loudness"]["received"].as_u64().unwrap() > 0);
    assert_eq!(loud(&a, "measuring"), serde_json::json!(false));
    drop(b);
    assert_eq!(loud(&a, "measuring"), serde_json::json!(true), "a measures on after b's drop");
    let s0 = loud(&a, "seconds").as_f64().unwrap();
    assert!(run_all(&gfx, &mut [&mut a], Duration::from_secs(10), |s| {
        loud(s[0], "seconds").as_f64().unwrap_or(0.0) >= s0 + 0.5
    }), "a's segments count again");
}

/// A meter switched off at the cap comes back on once the path's measurement isn't capped
/// any more (here: a second source adopts a seed with room under its own cap) — `update` must
/// ask again, else `a` stays silent to the book for good.
#[test]
fn scene_meter_comes_back_on_when_the_path_is_no_longer_capped() {
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    let book = liascape_player::audio::loudness::Book::shared();
    // a: cap 1 s, seeded with 1 s → capped from the start: its worker never meters.
    let mut a = open_loud(&gfx, "loud-meter", "a", &book, |o| {
        o.loudness_window_s = 1.0;
        o.loudness_cap_s = 1.0;
        o.loudness_seed = Some(loud_state(10));
    });
    run_all(&gfx, &mut [&mut a], Duration::from_millis(1500), |_| false);
    assert_eq!(loud(&a, "capped"), serde_json::json!(true));
    assert_eq!(loud(&a, "meter"), serde_json::json!(false));
    assert_eq!(loud(&a, "received"), serde_json::json!(0), "nothing metered while capped");
    // b joins with a longer seed under a large cap: adopted, the path isn't capped any more.
    let mut b = open_loud(&gfx, "loud-meter", "b", &book, |o| {
        o.loudness_window_s = 1.0;
        o.loudness_cap_s = 1e6;
        o.loudness_seed = Some(loud_state(20));
        o.paused = true;
    });
    assert_eq!(loud(&a, "capped"), serde_json::json!(false));
    assert!(run_all(&gfx, &mut [&mut a, &mut b], Duration::from_secs(5), |s| {
        loud(s[0], "received").as_u64().unwrap_or(0) > 0
    }), "a meters again: {}", a.worker_info()["loudness"]);
    assert_eq!(loud(&a, "meter"), serde_json::json!(true));
    assert_eq!(loud(&a, "measuring"), serde_json::json!(true), "b (paused) is pending");
    let s0 = loud(&a, "seconds").as_f64().unwrap();
    assert!(run_all(&gfx, &mut [&mut a, &mut b], Duration::from_secs(5), |s| {
        loud(s[0], "seconds").as_f64().unwrap_or(0.0) >= s0 + 0.5
    }), "a measures");
}

/// A scene of `n` video layers, each its own 64 × 64 H.264 video texture (`TEXV0005` / `TEXB0004`, as WE stores
/// one), drawn with a shader the scene carries itself, so no WE assets are needed. `None` without an ffmpeg that
/// encodes H.264 (libx264).
fn video_scene(n: usize) -> Option<PathBuf> {
    let d = empty_dir("video-scene");
    let mp4 = d.join("v.mp4");
    let encoded = std::process::Command::new("ffmpeg")
        .args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc=s=64x64:d=2:r=30"])
        .args(["-pix_fmt", "yuv420p", "-c:v", "libx264", "-movflags", "+faststart"])
        .arg(&mp4)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !encoded {
        return None;
    }
    let video = std::fs::read(&mp4).ok()?;
    std::fs::remove_file(&mp4).ok()?;
    let u32s = |v: &[u32]| v.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    let mut tex = b"TEXV0005\0TEXI0001\0".to_vec();
    tex.extend(u32s(&[0, 32 | 2, 64, 64, 64, 64, 0]));
    tex.extend(b"TEXB0004\0");
    tex.extend(u32s(&[1, 0xffff_ffff, 1]));
    // one image, one mipmap: TEXB0004's editor fields (an empty name), its size, the bytes uncompressed
    tex.extend(u32s(&[1, 0, 0]));
    tex.push(0);
    tex.extend(u32s(&[0, 64, 64, 0, video.len() as u32, video.len() as u32]));
    tex.extend(&video);
    let write = |rel: &str, bytes: &[u8]| {
        let p = d.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    };
    write(
        "shaders/lia_video.vert",
        b"uniform mat4 g_ModelViewProjectionMatrix;\nattribute vec3 a_Position;\nattribute vec2 a_TexCoord;\n\
          varying vec2 v_TexCoord;\nvoid main() {\n\tgl_Position = g_ModelViewProjectionMatrix * vec4(a_Position, 1.0);\n\
          \tv_TexCoord = a_TexCoord;\n}\n",
    );
    write(
        "shaders/lia_video.frag",
        b"uniform sampler2D g_Texture0;\nvarying vec2 v_TexCoord;\n\
          void main() {\n\tgl_FragColor = texture(g_Texture0, v_TexCoord);\n}\n",
    );
    let mut objects = Vec::new();
    for i in 1..=n {
        let material = json!({"passes": [{"shader": "lia_video", "blending": "normal", "depthtest": "disabled",
            "depthwrite": "disabled", "cullmode": "nocull", "textures": [format!("v{i}")]}]});
        write(&format!("materials/v{i}.json"), material.to_string().as_bytes());
        write(&format!("materials/v{i}.tex"), &tex);
        write(&format!("models/v{i}.json"), json!({"material": format!("materials/v{i}.json")}).to_string().as_bytes());
        objects.push(json!({"id": i, "name": format!("video{i}"), "image": format!("models/v{i}.json"),
            "size": "16 16", "origin": format!("{} 16 0", 8 + 16 * (i - 1))}));
    }
    write("project.json", json!({"title": "video textures", "type": "scene", "file": "scene.json"}).to_string().as_bytes());
    let scene = json!({"camera": {"center": "0 0 -1", "eye": "0 0 0", "up": "0 1 0"},
        "general": {"clearcolor": "0 0 0.5", "orthogonalprojection": {"width": 64, "height": 32}},
        "objects": objects});
    write("scene.json", scene.to_string().as_bytes());
    Some(d)
}

/// The video decoder threads running in `pid` (LWE's `wp-video`, one per video texture, and libavcodec's own
/// `av:<codec>:…` when it decodes in software): the video textures are decoding.
fn decoder_threads(pid: i32) -> usize {
    std::fs::read_dir(format!("/proc/{pid}/task"))
        .map(|r| {
            r.flatten()
                .filter(|t| {
                    std::fs::read_to_string(t.path().join("comm"))
                        .is_ok_and(|c| c.starts_with("av:") || c.starts_with("wp-video"))
                })
                .count()
        })
        .unwrap_or(0)
}

/// A real worker whose scene has live video textures ends cleanly however it is stopped: `Quit` during the load,
/// right after the first frame (the decoders' busiest moment) and later, with the CUDA interop and with the copy
/// modes. Clean = `_exit(0)`, reaped by `worker::reap` before its SIGKILL deadline: never a signal, never a
/// panic's 101. Red: `exit` on `Quit` (the NVIDIA EGL driver's exit handler tears the driver down under the video
/// decoders' threads, which segfault in it), and an `eprintln!` from the frame in flight after the
/// compositor closed the worker's stderr (EPIPE → a panic on the render thread: 101, or an unwinding that hangs
/// until the reaper's SIGKILL).
#[test]
fn real_worker_with_video_textures_ends_cleanly() {
    use liascape_player::sources::render_worker::HWDEC_INTEROP_ENV;
    use liascape_player::worker::reap;
    let _g = gpu_lock();
    let Some(gfx) = common::headless_gl() else {
        return;
    };
    if !worker_has_lwe() {
        println!("SKIP: liascape-scene-worker built without LWE");
        return;
    }
    let Some(scene) = video_scene(2) else {
        println!("SKIP: no ffmpeg that encodes H.264");
        return;
    };
    let assets = empty_dir("video-assets");
    let (mut ends, mut decoding) = (Vec::new(), 0);
    for interop in ["on", "off"] {
        // seconds after the first frame (`None`: inside the load); the decoders are busiest right after it
        let stops = [None, Some(0.0), Some(0.2), Some(0.2), Some(0.2), Some(0.2), Some(0.2), Some(1.0)];
        for (i, after) in stops.into_iter().enumerate() {
            let mut src = open_real(&gfx, &format!("video-end-{interop}-{i}"), &scene, Some(&assets), |o| {
                o.env.push((HWDEC_INTEROP_ENV.into(), interop.into()))
            });
            match after {
                None => assert!(
                    pump(&gfx, &mut src, Duration::from_secs(10), |s| s.loading()),
                    "{interop}: never loading"
                ),
                Some(after) => {
                    assert!(
                        pump(&gfx, &mut src, Duration::from_secs(10), |s| s.is_ready()
                            || s.error().is_some()),
                        "{interop}: never ready"
                    );
                    assert!(src.error().is_none(), "{interop}: {:?}", src.error());
                    pump(&gfx, &mut src, Duration::from_secs_f64(after), |_| false);
                }
            }
            let pid = src.pid().expect("a live worker") as i32;
            if after.is_some() && decoder_threads(pid) > 0 {
                decoding += 1;
            }
            drop(src);
            let t = Instant::now();
            let end = loop {
                match reap::ended(pid) {
                    Some(e) => break Some(e),
                    None if t.elapsed() > Duration::from_secs(5) => break None,
                    None => std::thread::sleep(Duration::from_millis(10)),
                }
            };
            ends.push((interop, after, end));
        }
    }
    let clean = |e: &reap::Ended| e.code == Some(0) && e.signal.is_none() && !e.killed;
    let bad: Vec<_> = ends.iter().filter(|(_, _, e)| !e.as_ref().is_some_and(clean)).collect();
    assert!(bad.is_empty(), "workers that didn't end with a clean exit 0 (interop, s after ready, how):\n{bad:#?}");
    assert!(decoding > 0, "no stopped worker had a decoder thread running: the check proved nothing");
}
