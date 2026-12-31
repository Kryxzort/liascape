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

/// A Library card's hover and its focused state (`app/ui/src/index.css` `.card:hover`, `.card.focused`): lifted this many
/// CSS px…
pub const LIFT_PX: f32 = 3.0;
/// …over its transform's `.14s ease`…
pub const HOVER_MS: f64 = 140.0;
/// …and its shadow and glow's `.2s ease` (`0 1px 3px` at rest, `0 8px 24px` lifted).
pub const SHADOW_MS: f64 = 200.0;
/// The grid's picked card grows by this much on the soft spring as it is picked, on top of the Library's lift (the
/// Library has no picked card that grows; the strip's centre card is its largest).
pub const PICK_SCALE: f32 = 0.04;

/// CSS's `ease` (`cubic-bezier(.25, .1, .25, 1)`) at `t` (0-1): the Library's hover curve.
pub fn ease_css(t: f64) -> f64 {
    if t <= 0.0 || t >= 1.0 {
        return t.clamp(0.0, 1.0);
    }
    let (x1, y1, x2, y2) = (0.25, 0.1, 0.25, 1.0);
    let bez = |a: f64, b: f64, u: f64| 3.0 * a * u * (1.0 - u).powi(2) + 3.0 * b * u * u * (1.0 - u) + u.powi(3);
    // the curve's parameter whose x is t (bisection: x(u) rises)
    let (mut lo, mut hi) = (0.0, 1.0);
    for _ in 0..30 {
        let mid = (lo + hi) * 0.5;
        if bez(x1, x2, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    bez(y1, y2, (lo + hi) * 0.5)
}

/// A value easing to its target over a fixed time on [`ease_css`] (a CSS transition): a change mid-way starts from
/// where it stands.
#[derive(Debug, Clone, Copy)]
pub struct Tween {
    from: f32,
    to: f32,
    at: f64,
    ms: f64,
}

impl Tween {
    pub fn new(v: f32) -> Tween {
        Tween {
            from: v,
            to: v,
            at: 0.0,
            ms: 0.0,
        }
    }

    pub fn at(&self, now: f64) -> f32 {
        self.from + (self.to - self.from) * ease_css(progress(now, self.at, self.ms)) as f32
    }

    /// Head for `to` over `ms` from `now` (0: there at once, also when it already heads there: motion turned off
    /// mid-tween ends it). Guard: tests::motion_turned_off_mid_tween_ends_it_at_once
    pub fn set(&mut self, to: f32, now: f64, ms: f64) {
        if to == self.to && (ms > 0.0 || self.done(now)) {
            return;
        }
        self.from = self.at(now);
        self.to = to;
        self.at = now;
        self.ms = ms;
    }

    pub fn done(&self, now: f64) -> bool {
        now - self.at >= self.ms
    }

    pub fn target(&self) -> f32 {
        self.to
    }
}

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

/// Whether the loop draws again on a frame callback. What still moved in the frame on screen decides, not the clock at the
/// callback: an animation that ended between the two is drawn once more, at its end (a fade stopped a frame short leaves
/// its card part see-through for as long as nothing else draws). Guard: tests::a_fade_is_drawn_to_its_end
#[derive(Debug, Default)]
pub struct Frames {
    moving: bool,
}

impl Frames {
    /// A frame was drawn; `moving`: something still moved at that frame's own time.
    pub fn drawn(&mut self, moving: bool) {
        self.moving = moving;
    }

    /// At the frame callback; `moving`: something moves now.
    pub fn again(&self, moving: bool) -> bool {
        moving || self.moving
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

/// How far the grid has come in `p` (0-1, eased) of the way from where it stood when the view last changed (`from`, 0
/// the strip alone, 1 the grid alone) to the view now shown. Guard: tests::a_reversed_view_change_starts_from_where_it_stood
pub fn view_amount(from: f32, to_grid: bool, p: f32) -> f32 {
    let to = if to_grid { 1.0 } else { 0.0 };
    from + (to - from) * p
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fade_is_drawn_to_its_end() {
        // the loop at 60 Hz: a frame at each callback while `Frames` asks for one
        for ms in [FADE_MS, SWAP_MS, PREVIEW_FADE_MS] {
            let mut frames = Frames::default();
            let (mut now, mut shown, mut n) = (0.0, 0.0, 0);
            loop {
                shown = progress(now, 0.0, ms).max(shown);
                frames.drawn(now < ms);
                n += 1;
                now += 1000.0 / 60.0;
                if !frames.again(now < ms) || n > 100 {
                    break;
                }
            }
            assert_eq!(shown, 1.0, "a {ms} ms fade stopped short");
            assert!(n < 14, "and the loop rests after it: {n} frames");
        }
    }

    #[test]
    fn a_reversed_view_change_starts_from_where_it_stood() {
        // Down, then Up a third of the way in: the grid was 0.3 in, and goes out from 0.3, not from fully in
        assert_eq!(view_amount(0.3, false, 0.0), 0.3);
        assert!((view_amount(0.3, false, 0.5) - 0.15).abs() < 1e-6);
        assert_eq!(view_amount(0.3, false, 1.0), 0.0);
        // and back in from there
        assert_eq!(view_amount(0.3, true, 0.0), 0.3);
        assert_eq!(view_amount(0.3, true, 1.0), 1.0);
        // from rest it is the plain 0-to-1 and 1-to-0
        assert_eq!(view_amount(0.0, true, 0.25), 0.25);
        assert_eq!(view_amount(1.0, false, 0.25), 0.75);
    }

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
    fn the_css_ease_matches_the_browsers_curve() {
        assert_eq!(ease_css(0.0), 0.0);
        assert!((ease_css(1.0) - 1.0).abs() < 1e-6);
        // cubic-bezier(.25, .1, .25, 1) at x = .5 is about .8024
        assert!((ease_css(0.5) - 0.8024).abs() < 0.002, "{}", ease_css(0.5));
    }

    #[test]
    fn a_tween_eases_there_and_turns_back_from_where_it_stands() {
        let mut t = Tween::new(0.0);
        t.set(1.0, 0.0, HOVER_MS);
        assert!(t.at(HOVER_MS * 0.5) > 0.5 && t.at(HOVER_MS) == 1.0);
        let mid = t.at(70.0);
        t.set(0.0, 70.0, HOVER_MS);
        assert!((t.at(70.0) - mid).abs() < 1e-6, "no jump when it turns back");
        assert!(t.done(70.0 + HOVER_MS) && t.at(70.0 + HOVER_MS) == 0.0);
        t.set(1.0, 500.0, 0.0);
        assert_eq!(t.at(500.0), 1.0, "0 ms: there at once (motion off)");
    }

    #[test]
    fn motion_turned_off_mid_tween_ends_it_at_once() {
        let mut t = Tween::new(1.0);
        t.set(0.0, 0.0, HOVER_MS);
        t.set(0.0, 40.0, 0.0);
        assert!(t.done(40.0) && t.at(40.0) == 0.0, "a hover-out in flight stops where it heads ({})", t.at(40.0));
    }

    #[test]
    fn fades_are_clamped_and_linear() {
        assert_eq!(progress(0.0, 10.0, FADE_MS), 0.0);
        assert_eq!(progress(70.0, 10.0, FADE_MS), 0.5);
        assert_eq!(progress(500.0, 10.0, FADE_MS), 1.0);
        assert_eq!(progress(5.0, 10.0, 0.0), 1.0);
    }
}
