//! libpipewire's `pw_thread_loop_stop`, wrapped so that stopping a thread loop whose thread has
//! only just started can't hang its caller for good.
//!
//! **The race** (libpipewire 1.6.9, `spa/plugins/support/loop.c` `loop_queue_invoke`): the stop
//! invokes `do_stop` on the loop, then joins the loop's thread. The invoke reads which thread runs
//! the loop without holding the loop's lock; while that thread hasn't entered the loop yet it reads
//! "none", takes the lock and runs `do_stop` on the caller instead of waking the loop. If the
//! thread enters in that gap, it holds the lock until it sleeps in its poll, so `do_stop` clears
//! `running` while it sleeps and nothing wakes it: the join waits forever.
//!
//! mpv's PipeWire output (`ao_pipewire.c`) starts a thread loop and stops it straight away when
//! the server refuses the connection, so every audio reload while PipeWire is down rolls that die:
//! a PipeWire restart froze a playing clip's core for good, about one kill in six under load. A
//! bare start-then-stop loop hangs within a few hundred rounds (the test below).
//!
//! **The fix**: the real stop runs while a helper thread wakes the loop every [`KICK`] until it
//! returns; a woken loop sees `running` cleared and leaves. The binary exports this symbol
//! (`build.rs`), so libmpv's calls, and libpipewire's own from `pw_thread_loop_destroy`, land
//! here first; [`counts`] shows they do.

use std::ffi::{c_char, c_int, c_void};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

/// How often a stop that hasn't returned wakes its loop. A healthy stop returns well within one
/// interval; a raced one costs at most about this much.
const KICK: Duration = Duration::from_millis(10);

static STOPS: AtomicU64 = AtomicU64::new(0);
static WOKEN: AtomicU64 = AtomicU64::new(0);

/// `(stops, woken)`: thread-loop stops through this wrapper since start, and how many of them
/// returned only after a wake (a raced stop, or a slow one).
pub fn counts() -> (u64, u64) {
    (STOPS.load(Ordering::Relaxed), WOKEN.load(Ordering::Relaxed))
}

/// The first two fields of `struct pw_loop` (stable since 0.3).
#[repr(C)]
struct PwLoop {
    system: *mut c_void,
    loop_: *mut SpaLoop,
}

/// `struct spa_loop`: one `struct spa_interface` (type, version, callbacks).
#[repr(C)]
struct SpaLoop {
    type_: *const c_char,
    version: u32,
    funcs: *const SpaLoopMethods,
    data: *mut c_void,
}

/// `spa_invoke_func_t`.
type InvokeFn = unsafe extern "C" fn(
    loop_: *mut c_void,
    is_async: bool,
    seq: u32,
    data: *const c_void,
    size: usize,
    user_data: *mut c_void,
) -> c_int;

/// The head of `struct spa_loop_methods` (version 0) up to `invoke`.
#[repr(C)]
struct SpaLoopMethods {
    version: u32,
    add_source: *const c_void,
    update_source: *const c_void,
    remove_source: *const c_void,
    invoke: Option<
        unsafe extern "C" fn(
            object: *mut c_void,
            func: Option<InvokeFn>,
            seq: u32,
            data: *const c_void,
            size: usize,
            block: bool,
            user_data: *mut c_void,
        ) -> c_int,
    >,
}

/// An opaque `struct pw_thread_loop`.
#[repr(C)]
pub struct PwThreadLoop {
    _private: [u8; 0],
}

unsafe extern "C" {
    fn pw_thread_loop_get_loop(l: *mut PwThreadLoop) -> *mut PwLoop;
    fn pw_thread_loop_in_thread(l: *mut PwThreadLoop) -> bool;
}

type StopFn = unsafe extern "C" fn(*mut PwThreadLoop);

/// libpipewire's own `pw_thread_loop_stop` (the next definition after this binary's).
fn real_stop() -> Option<StopFn> {
    static REAL: OnceLock<Option<StopFn>> = OnceLock::new();
    *REAL.get_or_init(|| {
        // SAFETY: a NUL-terminated name; the symbol, when found, has this signature.
        let p = unsafe { libc::dlsym(libc::RTLD_NEXT, c"pw_thread_loop_stop".as_ptr()) };
        (!p.is_null()).then(|| unsafe { std::mem::transmute::<*mut c_void, StopFn>(p) })
    })
}

unsafe extern "C" fn nothing(
    _: *mut c_void,
    _: bool,
    _: u32,
    _: *const c_void,
    _: usize,
    _: *mut c_void,
) -> c_int {
    0
}

/// Wake `l`'s thread: an empty, non-blocking invoke (`pw_loop_invoke`, an inline before 1.4).
///
/// # Safety
/// `l` is a live thread loop.
unsafe fn wake(l: *mut PwThreadLoop) {
    // SAFETY: a live thread loop has a loop whose interface carries its methods.
    unsafe {
        let pl = pw_thread_loop_get_loop(l);
        if pl.is_null() || (*pl).loop_.is_null() {
            return;
        }
        let sl = (*pl).loop_;
        let Some(m) = (*sl).funcs.as_ref() else {
            return;
        };
        if let Some(invoke) = m.invoke {
            invoke(
                (*sl).data,
                Some(nothing),
                0,
                std::ptr::null(),
                0,
                false,
                std::ptr::null_mut(),
            );
        }
    }
}

/// Matches libpipewire's `void pw_thread_loop_stop(struct pw_thread_loop *loop)`.
///
/// # Safety
/// The caller's contract with libpipewire: `l` is a live thread loop.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pw_thread_loop_stop(l: *mut PwThreadLoop) {
    let Some(real) = real_stop() else {
        // Nothing to forward to: libpipewire isn't loaded, so no loop exists either.
        return;
    };
    STOPS.fetch_add(1, Ordering::Relaxed);
    // SAFETY (both calls): `l` is live, per the caller.
    // On the loop's own thread the real stop joins itself whatever is done here.
    if l.is_null() || unsafe { pw_thread_loop_in_thread(l) } {
        return unsafe { real(l) };
    }
    let done = Mutex::new(false);
    let cv = Condvar::new();
    let l_addr = l as usize;
    std::thread::scope(|s| {
        let kicker = std::thread::Builder::new()
            .name("pw-stop-kick".into())
            .spawn_scoped(s, || {
                let mut woke = false;
                let mut g = done.lock().unwrap_or_else(|e| e.into_inner());
                // The stop may have returned before this thread first looks.
                while !*g {
                    g = cv
                        .wait_timeout(g, KICK)
                        .unwrap_or_else(|e| e.into_inner())
                        .0;
                    if *g {
                        break;
                    }
                    woke = true;
                    // SAFETY: the stop hasn't returned, so the caller hasn't destroyed the loop.
                    unsafe { wake(l_addr as *mut PwThreadLoop) };
                }
                if woke {
                    WOKEN.fetch_add(1, Ordering::Relaxed);
                }
            });
        // SAFETY: `l` is live, per the caller.
        unsafe { real(l) };
        *done.lock().unwrap_or_else(|e| e.into_inner()) = true;
        cv.notify_one();
        // Without a helper (no thread to spare) this is libpipewire's stop as it was.
        drop(kicker);
    });
}

/// Keeps this module in every binary that links libmpv: an unreferenced `#[no_mangle]` item in
/// the library could be left out of the link, and libmpv would bind libpipewire's stop instead.
pub fn keep() {
    std::hint::black_box(pw_thread_loop_stop as unsafe extern "C" fn(*mut PwThreadLoop));
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" {
        fn pw_init(argc: *mut c_int, argv: *mut *mut *mut c_char);
        fn pw_thread_loop_new(name: *const c_char, props: *const c_void) -> *mut PwThreadLoop;
        fn pw_thread_loop_start(l: *mut PwThreadLoop) -> c_int;
        fn pw_thread_loop_lock(l: *mut PwThreadLoop);
        fn pw_thread_loop_unlock(l: *mut PwThreadLoop);
        fn pw_thread_loop_destroy(l: *mut PwThreadLoop);
    }

    /// What mpv's PipeWire output does when the server is down (`ao_pipewire.c`: lock, start,
    /// the connect fails, unlock, stop, destroy), many times over, with the stop found the way
    /// libmpv finds it: the first `pw_thread_loop_stop` in the process's global scope. Without
    /// the wrapper a round hangs within a few hundred.
    #[test]
    fn a_thread_loop_stopped_as_it_starts_never_hangs() {
        const ROUNDS: u64 = 3000;
        // SAFETY: a NUL-terminated name; the symbol has this signature.
        let stop = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"pw_thread_loop_stop".as_ptr()) };
        assert!(!stop.is_null(), "no pw_thread_loop_stop in the process");
        let stop = unsafe { std::mem::transmute::<*mut c_void, StopFn>(stop) };
        let round = std::sync::Arc::new(AtomicU64::new(0));
        let r = round.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            // SAFETY: plain libpipewire use, each loop destroyed once after its stop.
            unsafe {
                pw_init(std::ptr::null_mut(), std::ptr::null_mut());
                for i in 0..ROUNDS {
                    r.store(i, Ordering::Relaxed);
                    let l = pw_thread_loop_new(c"stop-race".as_ptr(), std::ptr::null());
                    assert!(!l.is_null());
                    pw_thread_loop_lock(l);
                    assert_eq!(pw_thread_loop_start(l), 0);
                    pw_thread_loop_unlock(l);
                    stop(l);
                    pw_thread_loop_destroy(l);
                }
            }
            let _ = tx.send(());
        });
        let mut last = u64::MAX;
        loop {
            match rx.recv_timeout(Duration::from_secs(2)) {
                Ok(()) => break,
                Err(_) => {
                    let now = round.load(Ordering::Relaxed);
                    assert_ne!(
                        now, last,
                        "pw_thread_loop_stop hung for good in round {now} of {ROUNDS}"
                    );
                    last = now;
                }
            }
        }
        let (stops, woken) = counts();
        println!("{ROUNDS} rounds: {stops} stops through the wrapper, {woken} needed a wake");
        assert!(
            stops >= ROUNDS,
            "the process's stop isn't the wrapper ({stops} stops)"
        );
    }
}
