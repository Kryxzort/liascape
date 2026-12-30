//! How long after the player presents a picture the compositor shows it: per output, a running figure from
//! `wp_presentation` feedback (`crate::wl` asks with each present; the `frames` probe's `screen` shows it).
//!
//! A present asks for feedback only together with a frame it draws, so an idle output costs nothing. The figure is
//! the median of the last [`WINDOW`] answers: one frame that missed its refresh doesn't move it, and an output gone
//! idle keeps it. It starts over ([`ScreenLatency::clear`]) when the output's refresh, size or scale changes or its
//! surface is made anew. A discarded frame was never on screen and is only counted. The times are read on the compositor's own
//! presentation clock ([`clock_ns`]), whichever that is.
//! Guards: the unit tests here; end to end on a headless Sway: `scripts/test-present-latency.sh`.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

/// Answers the figure is taken over: about a second of an animating 60 Hz output, two of a 30 fps video.
pub const WINDOW: usize = 64;
/// Requests waited for at a time. The protocol has no way to give one back, so a compositor that doesn't answer keeps
/// an object for each: presents past this many go unmeasured.
pub const MAX_IN_FLIGHT: usize = 8;
/// A request unanswered for this long is given up (`lost`), so answers a compositor drops now and then don't use up
/// the places. Each one given up with no answer since doubles the wait (up to 2^[`MAX_DOUBLINGS`] times): one that
/// never answers is asked ever more rarely, never once a second for good.
const GIVE_UP: Duration = Duration::from_secs(1);
const MAX_DOUBLINGS: u32 = 16;
/// A longer wait is no presentation delay (the monitor was off, the clock jumped).
const LONGEST_NS: i64 = 1_000_000_000;

/// `wp_presentation_feedback.kind` bits.
const VSYNC: u32 = 0x1;
const HW_CLOCK: u32 = 0x2;
const HW_COMPLETION: u32 = 0x4;
const ZERO_COPY: u32 = 0x8;

/// Names one request for feedback in the whole process: an answer that comes after its output was unplugged or its
/// surface made anew matches none.
static SERIAL: AtomicU64 = AtomicU64::new(1);

/// Now on clock `id` (`wp_presentation.clock_id`, a `clockid_t`); `None` when this system can't read it.
pub fn clock_ns(id: u32) -> Option<i64> {
    let id = libc::clockid_t::try_from(id).ok()?;
    let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
    // SAFETY: `ts` outlives the call; an unknown clock only returns an error.
    (unsafe { libc::clock_gettime(id, &mut ts) } == 0).then(|| ts.tv_sec * 1_000_000_000 + ts.tv_nsec)
}

/// The `presented` event's split time in ns, saturating (a value that large is then refused as a wait).
pub fn event_ns(sec_hi: u32, sec_lo: u32, nsec: u32) -> i64 {
    let sec = (u64::from(sec_hi) << 32) | u64::from(sec_lo);
    i64::try_from(sec)
        .unwrap_or(i64::MAX)
        .saturating_mul(1_000_000_000)
        .saturating_add(i64::from(nsec))
}

/// A present the compositor hasn't answered for yet.
#[derive(Debug, Clone, Copy)]
struct InFlight {
    serial: u64,
    asked: Instant,
    /// When the present began and when its commit was made, on the presentation clock.
    began: i64,
    committed: i64,
}

#[derive(Debug, Clone, Copy)]
struct Sample {
    /// When the answer came.
    at: Instant,
    /// Present to screen.
    latency: i64,
    /// The present's own part of it: the blit and swap up to the commit.
    swap: i64,
}

/// One output's figure.
#[derive(Debug, Default)]
pub struct ScreenLatency {
    samples: VecDeque<Sample>,
    in_flight: VecDeque<InFlight>,
    /// Asked for on the surface, but no commit has carried it yet (the swap failed): it rides on the next one.
    armed: Option<u64>,
    /// The latest measured answer: the time to the next refresh it named (0 = it can't say) and its `kind` bits.
    last: Option<(u32, u32)>,
    /// Requests given up since the last answer ([`GIVE_UP`]).
    silent: u32,
    pub presented: u64,
    pub discarded: u64,
    /// Answers whose time can't be a wait for the screen (before the present, or over a second after it).
    pub refused: u64,
    /// Presents not asked about, [`MAX_IN_FLIGHT`] being unanswered.
    pub unmeasured: u64,
    /// Requests given up; an answer that still comes is ignored.
    pub lost: u64,
}

impl ScreenLatency {
    /// A present is about to commit: the serial to ask feedback under, or `None` when a request already waits for
    /// that commit or too many are unanswered.
    pub fn request(&mut self, now: Instant) -> Option<u64> {
        if self.armed.is_some() {
            return None;
        }
        let patience = GIVE_UP * (1 << self.silent.min(MAX_DOUBLINGS));
        if self.in_flight.front().is_some_and(|f| now.saturating_duration_since(f.asked) > patience) {
            self.in_flight.pop_front();
            self.silent += 1;
            self.lost += 1;
        }
        if self.in_flight.len() >= MAX_IN_FLIGHT {
            self.unmeasured += 1;
            return None;
        }
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
        self.armed = Some(serial);
        Some(serial)
    }

    /// The present that began at `began` made its commit at `committed` (presentation clock), at `now`.
    pub fn on_commit(&mut self, began: i64, committed: i64, now: Instant) {
        if let Some(serial) = self.armed.take() {
            self.in_flight.push_back(InFlight { serial, asked: now, began, committed });
        }
    }

    /// The present `serial` asked about, now answered. `None`: not this output's, given up, or still armed.
    fn answered(&mut self, serial: u64) -> Option<InFlight> {
        let i = self.in_flight.iter().position(|f| f.serial == serial)?;
        self.silent = 0;
        self.in_flight.remove(i)
    }

    /// `serial` is answered though no present of ours committed it: its swap failed and another commit on the surface
    /// (a layer change) carried it. Nothing to measure; kept armed, the next present would wait for an answer that
    /// has already come.
    fn disarm(&mut self, serial: u64) -> bool {
        self.armed.take_if(|s| *s == serial).is_some()
    }

    /// The frame asked about under `serial` turned to light at `at` (presentation clock). `false`: not this output's.
    pub fn on_presented(&mut self, serial: u64, at: i64, refresh_ns: u32, kind: u32, now: Instant) -> bool {
        let Some(f) = self.answered(serial) else {
            return self.disarm(serial);
        };
        let latency = at.saturating_sub(f.began);
        if !(0..=LONGEST_NS).contains(&latency) {
            self.refused += 1;
            return true;
        }
        self.presented += 1;
        self.last = Some((refresh_ns, kind));
        self.samples.push_back(Sample { at: now, latency, swap: f.committed - f.began });
        if self.samples.len() > WINDOW {
            self.samples.pop_front();
        }
        true
    }

    /// The frame asked about under `serial` was never shown. `false`: not this output's.
    pub fn on_discarded(&mut self, serial: u64) -> bool {
        if self.answered(serial).is_none() {
            return self.disarm(serial);
        }
        self.discarded += 1;
        true
    }

    /// Another refresh rate, size, scale or surface: what was measured says nothing about it. The totals stay.
    pub fn clear(&mut self) {
        self.samples.clear();
        self.in_flight.clear();
        self.armed = None;
        self.last = None;
    }

    /// Answers in the window.
    pub fn count(&self) -> usize {
        self.samples.len()
    }

    /// The running figure, ms: the window's median (`None` before the first answer).
    pub fn latency_ms(&self) -> Option<f64> {
        rank_ms(&self.sorted(|s| s.latency), 0.5)
    }

    fn sorted(&self, of: impl Fn(&Sample) -> i64) -> Vec<i64> {
        let mut v: Vec<i64> = self.samples.iter().map(of).collect();
        v.sort_unstable();
        v
    }

    /// The `frames` probe's `screen`.
    pub fn json(&self, now: Instant) -> Value {
        let latency = self.sorted(|s| s.latency);
        let kind = |bit: u32| self.last.map(|(_, k)| k & bit != 0);
        let age = |s: Option<&Sample>| s.map(|s| now.saturating_duration_since(s.at).as_secs_f64() * 1000.0);
        json!({
            "latency_ms": rank_ms(&latency, 0.5),
            "p95_ms": rank_ms(&latency, 0.95),
            "min_ms": rank_ms(&latency, 0.0),
            "max_ms": rank_ms(&latency, 1.0),
            "swap_ms": rank_ms(&self.sorted(|s| s.swap), 0.5),
            "count": self.count(),
            "age_ms": age(self.samples.back()),
            "oldest_age_ms": age(self.samples.front()),
            // 0 = the compositor can't say when the next refresh comes (a variable refresh rate, no real display)
            "refresh_ms": self.last.filter(|l| l.0 > 0).map(|l| f64::from(l.0) / 1e6),
            "vsync": kind(VSYNC),
            "hw_clock": kind(HW_CLOCK),
            "hw_completion": kind(HW_COMPLETION),
            "zero_copy": kind(ZERO_COPY),
            "presented": self.presented,
            "discarded": self.discarded,
            "refused": self.refused,
            "unmeasured": self.unmeasured,
            "lost": self.lost,
            "in_flight": self.in_flight.len(),
        })
    }
}

/// The nearest-rank `p` quantile of sorted ns, in ms.
fn rank_ms(sorted: &[i64], p: f64) -> Option<f64> {
    let last = sorted.len().checked_sub(1)?;
    let i = ((p * sorted.len() as f64).ceil() as usize).saturating_sub(1);
    Some(sorted[i.min(last)] as f64 / 1e6)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: i64 = 1_000_000;

    /// One present that began at `began` ms, swapped in 1 ms and was shown `latency` ms after it began.
    fn shown(s: &mut ScreenLatency, began: i64, latency: i64) {
        let serial = s.request(Instant::now()).expect("asked");
        s.on_commit(began * MS, (began + 1) * MS, Instant::now());
        assert!(s.on_presented(serial, (began + latency) * MS, 0, 0, Instant::now()));
    }

    #[test]
    fn the_figure_is_the_median_so_a_late_frame_never_moves_it() {
        let mut s = ScreenLatency::default();
        assert_eq!(s.latency_ms(), None);
        for i in 0..21 {
            shown(&mut s, i * 17, if i % 7 == 3 { 34 } else { 17 });
        }
        assert_eq!(s.latency_ms(), Some(17.0));
        let j = s.json(Instant::now());
        assert_eq!((j["max_ms"].as_f64(), j["swap_ms"].as_f64()), (Some(34.0), Some(1.0)), "{j}");
        assert_eq!((j["count"].as_u64(), j["presented"].as_u64()), (Some(21), Some(21)), "{j}");
    }

    #[test]
    fn a_lasting_change_moves_the_figure_within_the_window() {
        let mut s = ScreenLatency::default();
        for i in 0..200 {
            shown(&mut s, i * 17, 17);
        }
        for i in 0..WINDOW as i64 / 2 + 1 {
            shown(&mut s, 10_000 + i * 17, 9);
        }
        assert_eq!((s.count(), s.latency_ms()), (WINDOW, Some(9.0)));
    }

    #[test]
    fn a_discarded_frame_is_counted_and_never_measured() {
        let mut s = ScreenLatency::default();
        shown(&mut s, 0, 17);
        let serial = s.request(Instant::now()).unwrap();
        s.on_commit(20 * MS, 21 * MS, Instant::now());
        assert!(s.on_discarded(serial));
        assert!(!s.on_presented(serial, 40 * MS, 0, 0, Instant::now()), "answered once");
        assert_eq!((s.count(), s.presented, s.discarded), (1, 1, 1));
    }

    #[test]
    fn a_failed_swap_keeps_its_request_for_the_next_commit() {
        let mut s = ScreenLatency::default();
        let serial = s.request(Instant::now()).expect("asked");
        // the swap failed: no commit; the present tried again 100 ms later asks nothing new
        assert_eq!(s.request(Instant::now()), None);
        s.on_commit(100 * MS, 101 * MS, Instant::now());
        assert!(s.on_presented(serial, 110 * MS, 0, 0, Instant::now()));
        assert_eq!(s.latency_ms(), Some(10.0), "measured from the present that made the commit");
        assert_eq!(s.unmeasured, 0);
    }

    #[test]
    fn a_new_refresh_or_surface_starts_over_and_ignores_the_old_answers() {
        let mut s = ScreenLatency::default();
        shown(&mut s, 0, 17);
        let old = s.request(Instant::now()).unwrap();
        s.on_commit(20 * MS, 21 * MS, Instant::now());
        s.clear();
        assert_eq!((s.count(), s.latency_ms()), (0, None));
        assert!(!s.on_presented(old, 37 * MS, 0, 0, Instant::now()));
        assert!(!s.on_discarded(old));
        shown(&mut s, 40, 7);
        assert_eq!((s.count(), s.latency_ms(), s.presented), (1, Some(7.0), 2), "the totals stay");
    }

    #[test]
    fn an_answer_for_another_output_is_not_taken() {
        let (mut a, mut b) = (ScreenLatency::default(), ScreenLatency::default());
        let (sa, sb) = (a.request(Instant::now()).unwrap(), b.request(Instant::now()).unwrap());
        assert_ne!(sa, sb);
        a.on_commit(0, MS, Instant::now());
        b.on_commit(0, MS, Instant::now());
        assert!(!b.on_presented(sa, 5 * MS, 0, 0, Instant::now()));
        assert!(a.on_presented(sa, 5 * MS, 0, 0, Instant::now()));
        assert_eq!((a.count(), b.count()), (1, 0));
    }

    #[test]
    fn a_request_another_commit_carried_never_takes_a_place() {
        let mut s = ScreenLatency::default();
        for _ in 0..2 * MAX_IN_FLIGHT {
            // each time the swap fails, and a layer change's commit carries the request
            let discarded = s.request(Instant::now()).expect("asked");
            assert!(s.on_discarded(discarded));
            let presented = s.request(Instant::now()).expect("asked again");
            assert!(s.on_presented(presented, 5 * MS, 0, 0, Instant::now()));
            assert!(!s.on_presented(presented, 5 * MS, 0, 0, Instant::now()), "answered once");
        }
        assert_eq!((s.count(), s.presented, s.discarded, s.in_flight.len()), (0, 0, 0, 0));
        shown(&mut s, 0, 17);
        assert_eq!(s.latency_ms(), Some(17.0));
    }

    /// A present every 10 ms over `ms` from `t0`: the serials asked, each with when.
    fn presents(s: &mut ScreenLatency, t0: Instant, ms: std::ops::Range<u64>) -> Vec<(u64, u64)> {
        let mut asked = Vec::new();
        for at in ms.step_by(10) {
            let now = t0 + Duration::from_millis(at);
            asked.extend(s.request(now).map(|serial| (serial, at)));
            s.on_commit(at as i64 * MS, at as i64 * MS, now);
            assert!(s.in_flight.len() <= MAX_IN_FLIGHT);
        }
        asked
    }

    #[test]
    fn a_compositor_that_never_answers_is_asked_ever_more_rarely() {
        let (mut s, t0) = (ScreenLatency::default(), Instant::now());
        let asked = presents(&mut s, t0, 0..1000);
        assert_eq!((asked.len(), s.in_flight.len(), s.lost), (MAX_IN_FLIGHT, MAX_IN_FLIGHT, 0));
        // an hour: a place comes free after 1, 2, 4 … 2048 s
        let more = presents(&mut s, t0, 1000..3_600_000);
        assert_eq!((more.len(), s.in_flight.len(), s.lost), (12, MAX_IN_FLIGHT, 12), "{more:?}");
        assert_eq!(s.count(), 0);
    }

    #[test]
    fn answers_dropped_now_and_then_never_use_up_the_places() {
        let (mut s, t0) = (ScreenLatency::default(), Instant::now());
        let (mut dropped, mut answered) = (Vec::new(), 0);
        for at in (0..60_000).step_by(10) {
            for (serial, at) in presents(&mut s, t0, at..at + 10) {
                // one in fifty is never answered: two a second
                if at % 500 == 0 {
                    dropped.push(serial);
                    continue;
                }
                let now = t0 + Duration::from_millis(at + 5);
                assert!(s.on_presented(serial, (at as i64 + 5) * MS, 0, 0, now));
                answered += 1;
            }
        }
        assert_eq!((dropped.len(), answered, s.unmeasured), (120, 5880, 0));
        assert!(s.lost >= 115, "{} given up", s.lost);
        // an answer to one given up is nobody's
        assert!(!s.on_presented(dropped[0], 5 * MS, 0, 0, t0) && !s.on_discarded(dropped[1]));
        assert_eq!((s.presented, s.discarded, s.latency_ms()), (5880, 0, Some(5.0)));
    }

    #[test]
    fn places_lost_all_at_once_come_back() {
        let (mut s, t0) = (ScreenLatency::default(), Instant::now());
        presents(&mut s, t0, 0..200); // the monitor is off: no answer to any of them
        let first = t0 + Duration::from_secs(60);
        for i in 0..20 {
            let now = first + Duration::from_millis(10 * i);
            let serial = s.request(now).expect("a place");
            s.on_commit(0, 0, now);
            assert!(s.on_presented(serial, MS, 0, 0, now));
        }
        assert_eq!((s.lost, s.in_flight.len()), (MAX_IN_FLIGHT as u64, 0));
    }

    #[test]
    fn the_window_says_how_old_its_answers_are() {
        let (mut s, t0) = (ScreenLatency::default(), Instant::now());
        assert!(s.json(t0)["age_ms"].is_null() && s.json(t0)["oldest_age_ms"].is_null());
        for sec in [0, 60] {
            let now = t0 + Duration::from_secs(sec);
            let serial = s.request(now).unwrap();
            s.on_commit(0, 0, now);
            s.on_presented(serial, MS, 0, 0, now);
        }
        let j = s.json(t0 + Duration::from_secs(61));
        assert_eq!((j["age_ms"].as_f64(), j["oldest_age_ms"].as_f64()), (Some(1000.0), Some(61_000.0)), "{j}");
    }

    #[test]
    fn a_time_that_is_no_wait_is_refused() {
        let mut s = ScreenLatency::default();
        for at in [-MS, LONGEST_NS + 1, i64::MAX, event_ns(u32::MAX, u32::MAX, 0)] {
            let serial = s.request(Instant::now()).unwrap();
            s.on_commit(0, 0, Instant::now());
            assert!(s.on_presented(serial, at, 0, 0, Instant::now()));
        }
        assert_eq!((s.count(), s.refused, s.presented), (0, 4, 0));
    }

    #[test]
    fn a_variable_refresh_reads_as_unknown_and_the_kind_bits_are_named() {
        let mut s = ScreenLatency::default();
        for (refresh, kind) in [(4_170_000, VSYNC | HW_CLOCK), (0, HW_COMPLETION | ZERO_COPY)] {
            let serial = s.request(Instant::now()).unwrap();
            s.on_commit(0, 0, Instant::now());
            s.on_presented(serial, MS, refresh, kind, Instant::now());
            let j = s.json(Instant::now());
            assert_eq!(j["refresh_ms"].as_f64(), (refresh > 0).then_some(4.17), "{j}");
            let bits = ["vsync", "hw_clock", "hw_completion", "zero_copy"].map(|k| j[k].as_bool().unwrap());
            let synced = refresh > 0;
            assert_eq!(bits, [synced, synced, !synced, !synced], "{j}");
        }
    }

    #[test]
    fn event_times_join_their_halves() {
        assert_eq!(event_ns(0, 5, 7), 5_000_000_007);
        assert_eq!(event_ns(1, 0, 0), (1i64 << 32) * 1_000_000_000);
    }

    #[test]
    fn a_clock_is_read_by_its_id() {
        let mono = clock_ns(libc::CLOCK_MONOTONIC as u32).expect("CLOCK_MONOTONIC");
        assert!((0..MS * 1000).contains(&(crate::audio::meter::mono_ns() - mono)));
        assert!(clock_ns(libc::CLOCK_REALTIME as u32).is_some());
        assert_eq!((clock_ns(4242), clock_ns(u32::MAX)), (None, None));
    }
}
