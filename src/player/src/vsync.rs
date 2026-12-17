//! The vblank grid of a frame-paced output, and how a scene's ticks lock to it.
//!
//! A scene ticks on its own timer at `scene_rate(scene_fps, refresh)`, the refresh rounded to
//! whole Hz (`out:<c>.refresh_hz`). An output refreshes at its exact rate (59.94, 143.86 Hz) and
//! presents the newest latched frame at each vblank, so a free-running tick at a rate equal to
//! (or a whole multiple or divisor of) the refresh beats against the vblank: every so often two
//! frames land in one refresh (one is never shown) and the next refresh repeats. When the tick
//! rate is harmonic to the exact refresh ([`lock`]), the scene ticks on the output's vblank grid
//! instead ([`VsyncGrid`], fed by its frame callbacks): the content clock then advances by
//! exactly one grid step per shown frame. Guard:
//! `tests/scene.rs::a_scene_at_the_refresh_never_beats_against_the_vblank`, end to end on a headless Sway:
//! `scripts/test-scene-vblank.sh`.

use std::time::{Duration, Instant};

/// A tick rate within this fraction of a multiple or divisor of the exact refresh locks to it
/// (`scene_fps` 60 on 59.94 Hz, 30 on 59.94, 144 on 143.86; 0 = the rounded refresh).
pub const LOCK_TOL: f64 = 0.01;

/// A late callback moves the grid this fraction of the way: a callback is the vblank plus the
/// loop's dispatch delay, so the earliest ones are the truest — an earlier one is taken at once.
const LATE_FOLLOW: f64 = 0.125;

/// A grid not refreshed by a callback for this long is restarted at the next one (the exact
/// refresh in mHz is ±8 ppm: over seconds the extrapolated phase would wander).
const STALE: Duration = Duration::from_secs(1);

/// Ticks go this far after the vblank (at most a quarter refresh): a tick sent at the vblank
/// itself would race that vblank's present when the callback is dispatched late, showing its
/// frame one refresh early one time and on time the next.
const TICK_OFFSET: Duration = Duration::from_millis(2);

/// One output's vblank phase and exact period.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VsyncGrid {
    /// A vblank (a frame callback's arrival, filtered).
    pub at: Instant,
    pub period: Duration,
}

impl VsyncGrid {
    pub fn new(at: Instant, period: Duration) -> VsyncGrid {
        VsyncGrid { at, period }
    }

    /// The period from a refresh in mHz (`OutputInfo::refresh_mhz`); `None` for 0.
    pub fn period_of(refresh_mhz: u32) -> Option<Duration> {
        (refresh_mhz > 0).then(|| Duration::from_secs_f64(1000.0 / refresh_mhz as f64))
    }

    /// A frame callback arrived at `at` on an output refreshing every `period`.
    pub fn observe(&mut self, at: Instant, period: Duration) {
        let stale = at.saturating_duration_since(self.at) > STALE;
        if period != self.period || stale {
            *self = VsyncGrid::new(at, period);
            return;
        }
        let pred = snap(self.at, self.period, at);
        if at <= pred {
            self.at = at;
        } else {
            self.at = pred + (at - pred).mul_f64(LATE_FOLLOW);
        }
    }
}

/// How a scene ticking at `hz` locks to an output refreshing every `period`: the grid step its
/// ticks snap to (`period / m` when `hz` ≈ m × the refresh, else the period) and how many steps
/// apart they go (`k` when `hz` ≈ the refresh / k, else 1). `None` = not harmonic (the scene
/// ticks on its own timer: 240 on a 144 Hz output, a throttled rate).
pub fn lock(hz: f64, period: Duration) -> Option<(Duration, u32)> {
    let refresh = 1.0 / period.as_secs_f64();
    if !(hz > 0.0 && refresh.is_finite() && refresh > 0.0) {
        return None;
    }
    let near = |x: f64| {
        let n = x.round();
        (n >= 1.0 && (x / n - 1.0).abs() <= LOCK_TOL).then_some(n as u32)
    };
    if hz >= refresh {
        near(hz / refresh).map(|m| (period / m, 1))
    } else {
        near(refresh / hz).map(|k| (period, k))
    }
}

/// The tick offset after a vblank for an output refreshing every `period`.
pub fn tick_offset(period: Duration) -> Duration {
    TICK_OFFSET.min(period / 4)
}

/// The point of the grid `anchor + j × step` nearest `t`.
pub fn snap(anchor: Instant, step: Duration, t: Instant) -> Instant {
    let s = step.as_secs_f64();
    if s <= 0.0 {
        return t;
    }
    if t >= anchor {
        let j = ((t - anchor).as_secs_f64() / s).round();
        anchor + step.mul_f64(j)
    } else {
        let j = ((anchor - t).as_secs_f64() / s).round();
        anchor - step.mul_f64(j)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hz(h: f64) -> Duration {
        Duration::from_secs_f64(1.0 / h)
    }

    #[test]
    fn harmonic_rates_lock_and_others_run_free() {
        let p = hz(59.94);
        assert_eq!(lock(60.0, p), Some((p, 1)), "the rounded refresh");
        assert_eq!(lock(59.94, p), Some((p, 1)));
        assert_eq!(lock(30.0, p), Some((p, 2)), "a divisor");
        assert_eq!(lock(15.0, p), Some((p, 4)));
        assert_eq!(lock(120.0, p), Some((p / 2, 1)), "a multiple");
        assert_eq!(lock(144.0, hz(143.86)), Some((hz(143.86), 1)));
        assert_eq!(lock(240.0, hz(143.86)), None, "240 on 144 Hz: no common grid");
        assert_eq!(lock(22.3, p), None, "a throttled rate");
        assert_eq!(lock(0.0, p), None);
    }

    #[test]
    fn the_grid_keeps_the_earliest_phase_and_follows_a_late_one_slowly() {
        let p = hz(60.0);
        let t0 = Instant::now();
        let mut g = VsyncGrid::new(t0, p);
        // a callback dispatched 3 ms late moves the grid only an eighth of that
        g.observe(t0 + p * 5 + Duration::from_millis(3), p);
        let shift = g.at - snap(t0, p, g.at);
        assert!(shift <= Duration::from_micros(400), "late: {shift:?}");
        // an earlier one is taken at once
        let early = t0 + p * 6 - Duration::from_millis(1);
        g.observe(early, p);
        assert_eq!(g.at, early);
        // a new period, or a long gap, restarts it
        g.observe(early + Duration::from_millis(5), hz(144.0));
        assert_eq!(g.period, hz(144.0));
        let later = early + Duration::from_secs(2);
        g.observe(later, hz(144.0));
        assert_eq!(g.at, later);
    }

    #[test]
    fn snap_finds_the_nearest_grid_point_both_ways() {
        let t0 = Instant::now() + Duration::from_secs(1);
        let s = Duration::from_millis(10);
        assert_eq!(snap(t0, s, t0 + Duration::from_millis(24)), t0 + s * 2);
        assert_eq!(snap(t0, s, t0 + Duration::from_millis(26)), t0 + s * 3);
        assert_eq!(snap(t0, s, t0 - Duration::from_millis(14)), t0 - s);
    }

    #[test]
    fn the_offset_is_at_most_a_quarter_refresh() {
        assert_eq!(tick_offset(hz(60.0)), TICK_OFFSET);
        assert_eq!(tick_offset(hz(500.0)), hz(500.0) / 4);
    }
}
