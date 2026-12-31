//! Which way up the desktop's copy is, on a turned or mirrored output, and where the backdrop reads it.
//!
//! wlr-screencopy says nothing of the output's transform, and compositors differ: wlroots (Sway, river, Wayfire, labwc)
//! and Hyprland before 0.57 copy the output's own buffer, still turned as it is scanned out; Hyprland since 0.57 copies
//! the desktop upright. KWin's picture (`kwin_capture.rs`) is always upright.

use std::io::{Read, Write};
use std::time::Duration;

use sctk::reexports::client::protocol::wl_output::Transform;
use smithay_client_toolkit as sctk;

/// Where the backdrop reads its picture: for the screen's (`u`, `v`), 0-1 from the top left, the point `o + u·x + v·y` of
/// the texture.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Uv {
    pub o: [f32; 2],
    pub x: [f32; 2],
    pub y: [f32; 2],
}

impl Uv {
    pub const UPRIGHT: Uv = Uv {
        o: [0.0, 0.0],
        x: [1.0, 0.0],
        y: [0.0, 1.0],
    };

    /// For a copy whose content is transformed by `t`, as `wl_output.transform` says it (mirrored about the vertical
    /// axis first, then turned counter-clockwise), and stored bottom row first when `y_invert`.
    /// Guard: tests::a_transformed_copy_reads_upright
    pub fn of(t: Transform, y_invert: bool) -> Uv {
        let (o, x, y) = match t {
            Transform::_90 => ([0.0, 1.0], [0.0, -1.0], [1.0, 0.0]),
            Transform::_180 => ([1.0, 1.0], [-1.0, 0.0], [0.0, -1.0]),
            Transform::_270 => ([1.0, 0.0], [0.0, 1.0], [-1.0, 0.0]),
            Transform::Flipped => ([1.0, 0.0], [-1.0, 0.0], [0.0, 1.0]),
            Transform::Flipped90 => ([0.0, 0.0], [0.0, 1.0], [1.0, 0.0]),
            Transform::Flipped180 => ([0.0, 1.0], [1.0, 0.0], [0.0, -1.0]),
            Transform::Flipped270 => ([1.0, 1.0], [0.0, -1.0], [-1.0, 0.0]),
            _ => ([0.0, 0.0], [1.0, 0.0], [0.0, 1.0]),
        };
        let up = |p: [f32; 2], o: f32| if y_invert { [p[0], o - p[1]] } else { p };
        Uv {
            o: up(o, 1.0),
            x: up(x, 0.0),
            y: up(y, 0.0),
        }
    }
}

/// The transform still in a `copy` (its width and height) of an output with `transform` and the current `mode`: none
/// when the compositor turned it back. A quarter turn shows in the copy's shape; a half turn, a mirroring and a square
/// mode don't, so there `upright` says whether this compositor copies upright.
/// Guard: tests::a_copy_the_compositor_turned_back_is_left_alone
pub fn left_in(
    transform: Transform,
    mode: Option<(i32, i32)>,
    copy: (u32, u32),
    upright: impl FnOnce() -> bool,
) -> Transform {
    let quarter = matches!(
        transform,
        Transform::_90 | Transform::_270 | Transform::Flipped90 | Transform::Flipped270
    );
    let turned_back = match mode {
        _ if transform == Transform::Normal => true,
        Some((w, h)) if quarter && w != h && copy.0 != copy.1 => (w > h) != (copy.0 > copy.1),
        _ => upright(),
    };
    if turned_back { Transform::Normal } else { transform }
}

/// Whether this Hyprland copies an output upright: since 0.57 (its commit "render: always render in normal transform").
/// It says its version on its own socket, waited on for 50 ms at most; one that doesn't answer counts as a current one.
pub fn hyprland_copies_upright() -> bool {
    version().as_deref().is_none_or(upright_since)
}

fn upright_since(version: &str) -> bool {
    let mut parts = version.split('.').map(|p| p.parse::<u32>());
    match (parts.next(), parts.next()) {
        (Some(Ok(major)), Some(Ok(minor))) => (major, minor) >= (0, 57),
        _ => true,
    }
}

/// "0.57.2" of `Hyprland 0.57.2 built from branch …`.
fn version() -> Option<String> {
    let dir = std::env::var("XDG_RUNTIME_DIR").ok()?;
    let sig = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
    let mut s = std::os::unix::net::UnixStream::connect(format!("{dir}/hypr/{sig}/.socket.sock")).ok()?;
    let wait = Some(Duration::from_millis(50));
    s.set_read_timeout(wait).ok()?;
    s.set_write_timeout(wait).ok()?;
    s.write_all(b"version").ok()?;
    let mut buf = [0u8; 256];
    let n = s.read(&mut buf).ok()?;
    let said = String::from_utf8_lossy(&buf[..n]);
    Some(said.strip_prefix("Hyprland ")?.split_whitespace().next()?.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Transform; 8] = [
        Transform::Normal,
        Transform::_90,
        Transform::_180,
        Transform::_270,
        Transform::Flipped,
        Transform::Flipped90,
        Transform::Flipped180,
        Transform::Flipped270,
    ];

    /// A picture: its width, height and pixels, top row first.
    type Pic = (usize, usize, Vec<u32>);

    fn at(p: &Pic, x: usize, y: usize) -> u32 {
        p.2[y * p.0 + x]
    }

    fn mirrored(p: &Pic) -> Pic {
        let px = (0..p.1).flat_map(|y| (0..p.0).map(move |x| (x, y)));
        (p.0, p.1, px.map(|(x, y)| at(p, p.0 - 1 - x, y)).collect())
    }

    /// A quarter turn counter-clockwise: the right column becomes the top row.
    fn turned(p: &Pic) -> Pic {
        let (w, h) = (p.1, p.0);
        let px = (0..h).flat_map(|y| (0..w).map(move |x| (x, y)));
        (w, h, px.map(|(x, y)| at(p, p.0 - 1 - y, x)).collect())
    }

    /// `desk` as an output with transform `n` (its number in wayland.xml) holds it: "an initial flip around a vertical
    /// axis followed by rotation", each step "90 degrees counter-clockwise".
    fn held(desk: &Pic, n: usize) -> Pic {
        let mut p = if n >= 4 { mirrored(desk) } else { desk.clone() };
        for _ in 0..n % 4 {
            p = turned(&p);
        }
        p
    }

    #[test]
    fn a_transformed_copy_reads_upright() {
        // 1 2 3
        // 4 5 6: every pixel its own, no side as long as the other
        let desk: Pic = (3, 2, vec![1, 2, 3, 4, 5, 6]);
        assert_eq!(turned(&desk), (2, 3, vec![3, 6, 2, 5, 1, 4]), "the turn is counter-clockwise");
        for (n, t) in ALL.into_iter().enumerate() {
            for y_invert in [false, true] {
                let mut copy = held(&desk, n);
                if y_invert {
                    copy.2 = copy.2.chunks(copy.0).rev().flatten().copied().collect();
                }
                let uv = Uv::of(t, y_invert);
                let read: Vec<u32> = (0..6)
                    .map(|i| {
                        // the middle of the screen's pixel, then the copy's pixel there
                        let (u, v) = (((i % 3) as f32 + 0.5) / 3.0, ((i / 3) as f32 + 0.5) / 2.0);
                        let p = |k: usize| uv.o[k] + u * uv.x[k] + v * uv.y[k];
                        at(&copy, (p(0) * copy.0 as f32) as usize, (p(1) * copy.1 as f32) as usize)
                    })
                    .collect();
                assert_eq!(read, desk.2, "{t:?}, y_invert {y_invert}");
            }
        }
        assert_eq!(Uv::of(Transform::Normal, false), Uv::UPRIGHT);
    }

    #[test]
    fn a_copy_the_compositor_turned_back_is_left_alone() {
        let mode = Some((2560, 1440));
        let unasked = || -> bool { panic!("the copy's shape tells") };
        for t in [Transform::_90, Transform::_270, Transform::Flipped90, Transform::Flipped270] {
            assert_eq!(left_in(t, mode, (2560, 1440), unasked), t, "the output's own buffer (wlroots)");
            assert_eq!(left_in(t, mode, (1440, 2560), unasked), Transform::Normal, "upright (Hyprland 0.57)");
            assert_eq!(left_in(t, Some((1080, 1920)), (1080, 1920), unasked), t, "a portrait panel turned");
            // nothing to tell by: a square panel, a mode the compositor didn't name
            for (mode, copy) in [(Some((1440, 1440)), (1440, 1440)), (None, (2560, 1440))] {
                assert_eq!(left_in(t, mode, copy, || false), t);
                assert_eq!(left_in(t, mode, copy, || true), Transform::Normal);
            }
        }
        for t in [Transform::_180, Transform::Flipped, Transform::Flipped180] {
            assert_eq!(left_in(t, mode, (2560, 1440), || false), t);
            assert_eq!(left_in(t, mode, (2560, 1440), || true), Transform::Normal);
        }
        assert_eq!(left_in(Transform::Normal, mode, (2560, 1440), unasked), Transform::Normal);
    }

    #[test]
    fn hyprland_copies_upright_since_0_57() {
        for v in ["0.57.0", "0.57.2", "0.58.0", "1.0.0", "not a version"] {
            assert!(upright_since(v), "{v}");
        }
        for v in ["0.56.2", "0.9.0"] {
            assert!(!upright_since(v), "{v}");
        }
    }
}
