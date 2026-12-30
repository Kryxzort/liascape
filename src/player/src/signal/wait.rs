//! How a Signal's thread sleeps: until a socket has something to read, a deadline, a wake-up from the
//! runtime, or its stop — never on a timer that only looks whether anything happened.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Ends a source's thread, waking it out of [`Stop::wait`]; [`Stop::wake`] only wakes it.
pub struct Stop {
    set: AtomicBool,
    /// An eventfd: readable for one wait after a wake, for good once stopped.
    wake: File,
}

impl Stop {
    pub fn new() -> io::Result<Arc<Stop>> {
        // SAFETY: a new fd, owned by the `File` alone.
        let wake = unsafe {
            let fd = libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK);
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            File::from_raw_fd(fd)
        };
        Ok(Arc::new(Stop {
            set: AtomicBool::new(false),
            wake,
        }))
    }

    pub fn stop(&self) {
        self.set.store(true, Ordering::Release);
        let _ = (&self.wake).write(&1u64.to_ne_bytes());
    }

    /// End the wait the thread is in, or its next one: what it waits for has changed.
    pub fn wake(&self) {
        let _ = (&self.wake).write(&1u64.to_ne_bytes());
    }

    pub fn stopped(&self) -> bool {
        self.set.load(Ordering::Acquire)
    }

    /// Sleep until `sock` is readable (or hung up), `until` has passed, a wake, or the stop. Whether
    /// `sock` can be read without blocking; a signal can end the wait early. It takes the wake, so
    /// look at what a wake announces after each wait, whatever else ended it.
    pub fn wait(&self, sock: Option<BorrowedFd>, until: Option<Instant>) -> io::Result<bool> {
        let mut fds = [
            pollfd(self.wake.as_raw_fd()),
            // poll skips a negative fd
            pollfd(sock.map_or(-1, |s| s.as_raw_fd())),
        ];
        let left = until.map(|u| u.saturating_duration_since(Instant::now()));
        poll(&mut fds, left)?;
        if fds[0].revents != 0 && !self.stopped() {
            let _ = (&self.wake).read(&mut [0u8; 8]);
            // A stop in between was taken with the wake: it must stay readable
            if self.stopped() {
                self.wake();
            }
        }
        Ok(fds[1].revents != 0)
    }

    /// Sleep for `d`, or until the stop.
    pub fn pause(&self, d: Duration) {
        let end = Instant::now() + d;
        while !self.stopped() && Instant::now() < end {
            if self.wait(None, Some(end)).is_err() {
                std::thread::sleep(end.saturating_duration_since(Instant::now()));
            }
        }
    }
}

pub fn pollfd(fd: i32) -> libc::pollfd {
    libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    }
}

/// Wait for any of `fds` (`None` = for ever).
pub fn poll(fds: &mut [libc::pollfd], timeout: Option<Duration>) -> io::Result<()> {
    // Rounded up: a deadline less than 1 ms away must not become a spin of 0 ms polls
    let ms = timeout.map_or(-1, |t| {
        t.as_nanos().div_ceil(1_000_000).min(i32::MAX as u128) as i32
    });
    // SAFETY: `fds` is a valid array of its own length.
    if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, ms) } >= 0 {
        return Ok(());
    }
    let e = io::Error::last_os_error();
    if e.kind() == io::ErrorKind::Interrupted {
        Ok(())
    } else {
        Err(e)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::os::fd::AsFd;
    use std::os::unix::net::UnixStream;
    use std::thread::JoinHandle;

    /// A source's loop on a thread whose wake-ups can be counted.
    pub(crate) struct Watched {
        tid: i32,
        thread: JoinHandle<()>,
    }

    impl Watched {
        pub(crate) fn spawn(f: impl FnOnce() + Send + 'static) -> Watched {
            let (tx, rx) = std::sync::mpsc::channel();
            let thread = std::thread::spawn(move || {
                // SAFETY: gettid never fails.
                tx.send(unsafe { libc::gettid() }).unwrap();
                f()
            });
            Watched {
                tid: rx.recv().unwrap(),
                thread,
            }
        }

        /// How often the thread has gone to sleep so far: each wake-up ends in one more.
        fn sleeps(&self) -> u64 {
            let status = format!("/proc/self/task/{}/status", self.tid);
            std::fs::read_to_string(status)
                .expect("the thread has ended")
                .lines()
                .find_map(|l| l.strip_prefix("voluntary_ctxt_switches:"))
                .and_then(|n| n.trim().parse().ok())
                .unwrap()
        }

        /// Nothing happens for a second, in which a 100 ms timeout wakes about ten times.
        pub(crate) fn assert_idle(&self) {
            self.assert_idle_for(Duration::from_secs(1));
        }

        /// Nothing happens for `d`, long enough for the timeout it guards against to end several
        /// times. Two wake-ups are allowed: the sleep it may still be on its way to, and a page the
        /// kernel makes it wait for.
        pub(crate) fn assert_idle_for(&self, d: Duration) {
            let before = self.sleeps();
            std::thread::sleep(d);
            let woke = self.sleeps() - before;
            assert!(woke <= 2, "{woke} wake-ups in {d:?} with nothing to do");
        }

        /// The stop reaches it. With no timeout left to notice it by, a missed one never ends.
        pub(crate) fn assert_ends(self) {
            wait_for("the thread's end", || self.thread.is_finished());
            self.thread.join().unwrap();
        }
    }

    pub(crate) fn wait_for(what: &str, f: impl Fn() -> bool) {
        let t = Instant::now();
        while !f() {
            assert!(
                t.elapsed() < Duration::from_secs(5),
                "timed out waiting for {what}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_wait_ends_for_the_socket_the_deadline_and_the_stop() {
        let stop = Stop::new().unwrap();
        let (mut ours, mut theirs) = UnixStream::pair().unwrap();
        let until = Instant::now() + Duration::from_micros(1500);
        assert!(!stop.wait(Some(ours.as_fd()), Some(until)).unwrap());
        assert!(Instant::now() >= until, "one wait reaches the deadline");

        theirs.write_all(b"x").unwrap();
        assert!(stop.wait(Some(ours.as_fd()), None).unwrap());
        assert_eq!(ours.read(&mut [0u8; 8]).unwrap(), 1);
        drop(theirs);
        assert!(stop.wait(Some(ours.as_fd()), None).unwrap(), "a hang-up");

        let (quiet, _open) = UnixStream::pair().unwrap();
        stop.stop();
        for _ in 0..2 {
            assert!(!stop.wait(Some(quiet.as_fd()), None).unwrap());
        }
    }

    /// One wake ends one wait, also a wait begun after it; a stop beside it still ends every one.
    #[test]
    fn a_wake_ends_one_wait() {
        let stop = Stop::new().unwrap();
        stop.wake();
        assert!(!stop.wait(None, None).unwrap());
        let until = Instant::now() + Duration::from_millis(20);
        stop.wait(None, Some(until)).unwrap();
        assert!(Instant::now() >= until, "the wake was taken");
        assert!(!stop.stopped());

        stop.wake();
        stop.stop();
        for _ in 0..2 {
            stop.wait(None, None).unwrap();
        }
    }

    #[test]
    fn a_stop_ends_a_pause_and_a_wake_does_not() {
        let stop = Stop::new().unwrap();
        let s = stop.clone();
        let t = Watched::spawn(move || s.pause(Duration::from_secs(3600)));
        t.assert_idle();
        stop.wake();
        t.assert_idle();
        stop.stop();
        t.assert_ends();
    }
}
