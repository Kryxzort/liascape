//! The cards' moving pictures: one small libmpv core per card in view, playing the item's preview clip (the backend's
//! own, `ClipStore`), else its animated preview, else its still, looped and silent, rendered into the card's texture
//! through the render API on the switcher's own GL context (as `liascape-player`'s sources render: the same
//! `glFenceSync` stub, FLIP_Y = 0, the render context freed with GL current before its core). Cores open one per
//! frame after the carousel first shows, so a dozen shader compiles never hold up the open; ones out of view a while
//! are closed on the player's reaper thread (`mpv_terminate_destroy` can take tens of ms).

use std::ffi::c_void;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

use liascape_player::mpv::{EndReason, Event, Handle, RenderContext};
use liascape_player::sources::mpv::{CLIPBOARD_OFF, SCRIPT_TRIMS, get_proc_address, on_wake, reset_gl, set_optional};

use crate::render::{Target, delete_target, target};

/// Cores kept open at most (the 7 in view and the next few either side).
const KEEP: usize = 12;

pub struct Tile {
    pub item: usize,
    files: Vec<String>,
    at: usize,
    core: Option<Handle>,
    ctx: Option<RenderContext>,
    pub target: Option<Target>,
    /// When its first frame was drawn (ms on the switcher's clock): the picture fades in from there.
    pub shown_at: Option<f64>,
    /// No file of its chain plays: the card keeps its plain fill.
    pub failed: bool,
    used: u64,
}

pub struct Tiles {
    tiles: Vec<Tile>,
    wake: OwnedFd,
    size: (u32, u32),
    tick: u64,
}

impl Tiles {
    pub fn new() -> Result<Tiles, String> {
        let fd = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) };
        if fd < 0 {
            return Err(format!("eventfd: {}", std::io::Error::last_os_error()));
        }
        Ok(Tiles {
            tiles: Vec::new(),
            wake: unsafe { OwnedFd::from_raw_fd(fd) },
            size: (16, 9),
            tick: 0,
        })
    }

    /// A second fd on the same eventfd, for the loop to wait on.
    pub fn wake_dup(&self) -> Result<OwnedFd, String> {
        self.wake.try_clone().map_err(|e| format!("dup: {e}"))
    }

    pub fn drain_wake(&self) {
        let mut v = 0u64;
        unsafe { libc::read(self.wake.as_raw_fd(), &mut v as *mut u64 as *mut c_void, 8) };
    }

    pub fn get(&self, item: usize) -> Option<&Tile> {
        self.tiles.iter().find(|t| t.item == item)
    }

    /// The cores open (the trace's `cores`: the grid keeps one).
    pub fn count(&self) -> usize {
        self.tiles.len()
    }

    /// Close one core the last `want` didn't name (the grid plays only its picked card live; one a frame, as they open,
    /// so leaving the strip never closes a dozen render contexts in one frame). Whether one closed.
    pub fn close_unwanted(&mut self, gl: &glow::Context) -> bool {
        let Some(at) = self.tiles.iter().position(|t| t.used != self.tick) else {
            return false;
        };
        let t = self.tiles.swap_remove(at);
        close(gl, t);
        true
    }

    /// Cards are drawn from textures this size (px; the centre card's): a change re-renders each one's frame.
    pub fn set_size(&mut self, gl: &glow::Context, w: u32, h: u32) {
        let (w, h) = (w.max(16), h.max(9));
        if (w, h) == self.size {
            return;
        }
        self.size = (w, h);
        for t in &mut self.tiles {
            if let Some(old) = t.target.take() {
                delete_target(gl, old);
            }
            if t.ctx.is_some() {
                t.target = target(gl, w, h).ok();
                // the current frame again, at the new size (a still never sends another)
                render(gl, t, self.size);
            }
        }
    }

    /// Open a core for the first of `wanted` (items, nearest first) that has none, keeping `KEEP` at most (those
    /// longest out of `wanted` close first). At most one opens per call: the caller calls it once a frame. `may_open`
    /// false (the strip still moving, `anim::SCROLL_REST_MS`) only keeps the wanted ones from closing.
    pub fn want(&mut self, gl: &glow::Context, wanted: &[(usize, Vec<String>)], may_open: bool) {
        self.tick += 1;
        for (item, _) in wanted {
            if let Some(t) = self.tiles.iter_mut().find(|t| t.item == *item) {
                t.used = self.tick;
            }
        }
        if !may_open {
            return;
        }
        let Some((item, files)) = wanted.iter().find(|(i, f)| !f.is_empty() && self.get(*i).is_none()) else {
            return;
        };
        while self.tiles.len() >= KEEP {
            let Some(old) = self
                .tiles
                .iter()
                .enumerate()
                .min_by_key(|(_, t)| t.used)
                .map(|(i, _)| i)
            else {
                break;
            };
            if self.tiles[old].used == self.tick {
                return; // all wanted now
            }
            let t = self.tiles.swap_remove(old);
            close(gl, t);
        }
        let mut t = Tile {
            item: *item,
            files: files.clone(),
            at: 0,
            core: None,
            ctx: None,
            target: None,
            shown_at: None,
            failed: false,
            used: self.tick,
        };
        if let Err(e) = open(gl, &mut t, self.wake.as_raw_fd(), self.size) {
            eprintln!("liascape-switcher: a preview won't play: {e}");
            // what it opened goes as a closed tile's does: the core on the reaper, never torn down on the loop
            release(gl, &mut t);
            t.failed = true;
        }
        self.tiles.push(t);
    }

    /// After a wake: each core's events (a file that failed moves to the next of its chain), each new frame
    /// rendered. Whether any card's picture changed.
    pub fn pump(&mut self, gl: &glow::Context, now_ms: f64) -> bool {
        let mut changed = false;
        let size = self.size;
        for t in &mut self.tiles {
            let mut next = false;
            if let Some(core) = &t.core {
                loop {
                    match core.wait_event(0.0) {
                        Event::None => break,
                        Event::EndFile {
                            reason: EndReason::Error,
                            ..
                        } => next = true,
                        _ => {}
                    }
                }
            }
            if next {
                t.at += 1;
                if t.at < t.files.len()
                    && let Some(core) = &t.core
                    && core.command(&["loadfile", &t.files[t.at]]).is_ok()
                {
                    continue;
                }
                t.failed = true;
                let doomed = std::mem::replace(
                    t,
                    Tile {
                        item: t.item,
                        files: Vec::new(),
                        at: 0,
                        core: None,
                        ctx: None,
                        target: None,
                        shown_at: None,
                        failed: true,
                        used: t.used,
                    },
                );
                close(gl, doomed);
                changed = true;
                continue;
            }
            if t.ctx.as_ref().is_some_and(|c| c.frame_pending()) && render(gl, t, size) {
                if t.shown_at.is_none() {
                    t.shown_at = Some(now_ms);
                }
                changed = true;
            }
        }
        changed
    }
}

/// Open `t`'s core, render context and target, each kept in `t` as soon as it exists, so a failure part-way leaves
/// them for `release`.
fn open(gl: &glow::Context, t: &mut Tile, wake: i32, size: (u32, u32)) -> Result<(), String> {
    let core: &Handle = t.core.insert(Handle::create().map_err(|e| e.to_string())?);
    let vd_threads = "2";
    for (k, v) in [
        ("vo", "libmpv"),
        ("config", "no"),
        ("terminal", "no"),
        ("idle", "yes"),
        ("keep-open", "yes"),
        ("keep-open-pause", "no"),
        ("loop-file", "inf"),
        ("image-display-duration", "inf"),
        // cover the card: keep the aspect and crop what overflows
        ("keepaspect", "yes"),
        ("panscan", "1.0"),
        ("aid", "no"),
        ("ao", "null"),
        ("hwdec", "no"),
        ("gpu-hwdec-interop", "no"),
        // required by the glFenceSync stub (liascape_player::sources::mpv's `stub_fence_sync`)
        ("opengl-pbo", "no"),
        ("dither", "ordered"),
        ("osd-level", "0"),
        ("input-default-bindings", "no"),
        ("vd-lavc-threads", vd_threads),
        ("demuxer-max-bytes", "8MiB"),
        ("demuxer-max-back-bytes", "1MiB"),
    ] {
        core.set_option(k, v).map_err(|e| format!("{k}: {e}"))?;
    }
    set_optional(core, &SCRIPT_TRIMS);
    set_optional(core, &CLIPBOARD_OFF);
    core.initialize().map_err(|e| e.to_string())?;
    // SAFETY: the eventfd outlives every core (Tiles owns it; cores close before it, or the process ends)
    unsafe { core.set_wakeup_callback(Some(on_wake), wake as usize as *mut c_void) };
    // SAFETY: the switcher's one GL context is current on this (its only GL) thread; the context drops before the
    // core (`close`) with it current
    let ctx = unsafe { RenderContext::create(core, get_proc_address) }.map_err(|e| e.to_string())?;
    unsafe { ctx.set_update_callback(Some(on_wake), wake as usize as *mut c_void) };
    t.ctx = Some(ctx);
    reset_gl(gl);
    core.command(&["loadfile", &t.files[0]]).map_err(|e| e.to_string())?;
    t.target = Some(target(gl, size.0, size.1)?);
    Ok(())
}

/// Render `t`'s pending frame into its target: whether it drew.
fn render(gl: &glow::Context, t: &mut Tile, size: (u32, u32)) -> bool {
    let (Some(ctx), Some(tg)) = (&t.ctx, &t.target) else {
        return false;
    };
    let res = unsafe { ctx.render(tg.fbo.0.get(), size.0, size.1, glow::RGBA8, false) };
    reset_gl(gl);
    res.is_ok()
}

fn close(gl: &glow::Context, mut t: Tile) {
    release(gl, &mut t);
}

/// Let go of what `t` holds: the render context first, with GL current (it frees GL objects), then the core off this
/// thread (`mpv_terminate_destroy` can take tens of ms).
fn release(gl: &glow::Context, t: &mut Tile) {
    if let Some(core) = &t.core {
        unsafe { core.set_wakeup_callback(None, std::ptr::null_mut()) };
    }
    if let Some(ctx) = t.ctx.take() {
        drop(ctx);
        reset_gl(gl);
    }
    if let Some(tg) = t.target.take() {
        delete_target(gl, tg);
    }
    if let Some(core) = t.core.take() {
        liascape_player::sources::reaper::reap(core);
    }
}
