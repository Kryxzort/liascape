//! The switcher's motion, on the app's own timings (`app/ui/index.html`'s springs, `components/motion.ts`):
//! the carousel glides on `--spring-soft` (a damped spring, ζ ≈ 0.62, about 8 % overshoot, at rest in 500 ms); with
//! motion off nothing moves and every appear, leave and swap is a linear fade of `FADE_MS`
//! (`docs/decisions.md` § "Fade, never move, with motion off").

/// `components/motion.ts` FADE_MS: the one fade with motion off.
pub const FADE_MS: f64 = 120.0;
/// How long the open takes with motion on: the dim and blur fade in, the cards rise into place.
pub const OPEN_MS: f64 = 260.0;
/// The close: everything fades out (and the cards sink a little with motion on).
pub const CLOSE_MS: f64 = 160.0;
/// Each card further from the centre starts its rise this much later.
pub const STAGGER_MS: f64 = 28.0;
/// The strip and the grid trading places (motion on: the strip sinks away as the grid's cards rise in, staggered from
/// the picked one; off: a `FADE_MS` cross-fade).
pub const VIEW_MS: f64 = 240.0;
/// A preview's first frame fades in over this (motion on; `FADE_MS` off).
pub const PREVIEW_FADE_MS: f64 = 180.0;
/// The carousel's content changing under a search: the old strip fades out as the new fades in.
pub const SWAP_MS: f64 = 160.0;
/// No preview opens until the strip has been this long without a step and is within half a card of its place: a core's
/// render context and its first frame (its shaders compiled) take the loop's time, and a fast scroll would pay one a
/// frame for cards it only passes. Guard: scripts/test-switcher.sh § drive "a fast scroll"
pub const SCROLL_REST_MS: f64 = 120.0;

/// A damped spring toward `target` (unit mass).
#[derive(Debug, Clone, Copy)]
pub struct Spring {
    pub x: f64,
    pub v: f64,
    pub target: f64,
    omega: f64,
    zeta: f64,
}

impl Spring {
    /// `--spring-soft`: its peak (≈ 8 %) about 155 ms in, at rest by 500 ms.
    pub fn soft(at: f64) -> Spring {
        Spring {
            x: at,
            v: 0.0,
            target: at,
            omega: 26.0,
            zeta: 0.62,
        }
    }

    /// Advance by `dt` seconds (1 ms substeps: a stall never makes it blow up).
    pub fn step(&mut self, dt: f64) {
        let mut left = dt.clamp(0.0, 0.25);
        while left > 0.0 {
            let h = left.min(0.001);
            let a = -self.omega * self.omega * (self.x - self.target) - 2.0 * self.zeta * self.omega * self.v;
            self.v += a * h;
            self.x += self.v * h;
            left -= h;
        }
        if self.settled() {
            self.x = self.target;
            self.v = 0.0;
        }
    }

    /// Within a thousandth of a card of its place, all but still (a fiftieth of a card a second).
    pub fn settled(&self) -> bool {
        (self.x - self.target).abs() < 1e-3 && self.v.abs() < 2e-2
    }

    /// Jump there (motion off).
    pub fn snap(&mut self, to: f64) {
        self.x = to;
        self.target = to;
        self.v = 0.0;
    }
}

/// 0 → 1 over `ms` from `start_ms` (clamped), for fades.
pub fn progress(now_ms: f64, start_ms: f64, ms: f64) -> f64 {
    if ms <= 0.0 {
        1.0
    } else {
        ((now_ms - start_ms) / ms).clamp(0.0, 1.0)
    }
}

/// Ease-out cubic: fast start, gentle landing (the open's dim and rise).
pub fn ease_out(t: f64) -> f64 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// The spring's step response at `t` seconds (0 → 1, overshooting like the carousel): the cards' rise into place.
pub fn spring_soft_at(t: f64) -> f64 {
    let mut s = Spring::soft(0.0);
    s.target = 1.0;
    s.step(t);
    s.x
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_soft_spring_overshoots_a_little_and_rests_within_half_a_second() {
        let mut s = Spring::soft(0.0);
        s.target = 1.0;
        let mut peak: f64 = 0.0;
        let mut peak_at = 0.0;
        for i in 1..=500 {
            s.step(0.001);
            if s.x > peak {
                peak = s.x;
                peak_at = i as f64;
            }
        }
        assert!((1.05..1.12).contains(&peak), "overshoot {peak}");
        assert!((120.0..220.0).contains(&peak_at), "peak at {peak_at} ms");
        assert!(s.settled() && s.x == 1.0, "at rest by 500 ms: {s:?}");
    }

    #[test]
    fn a_long_stall_moves_it_a_quarter_second_and_never_blows_it_up() {
        let mut s = Spring::soft(0.0);
        s.target = 3.0;
        s.step(5.0);
        assert!(s.x.is_finite() && s.x > 0.0 && s.x < 3.3, "{s:?}");
        for _ in 0..60 {
            s.step(0.016);
        }
        assert!(s.settled() && s.x == 3.0, "then on to its place: {s:?}");
    }

    #[test]
    fn fades_are_clamped_and_linear() {
        assert_eq!(progress(0.0, 10.0, FADE_MS), 0.0);
        assert_eq!(progress(70.0, 10.0, FADE_MS), 0.5);
        assert_eq!(progress(500.0, 10.0, FADE_MS), 1.0);
        assert_eq!(progress(5.0, 10.0, 0.0), 1.0);
    }
}
