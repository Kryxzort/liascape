//! The canvas a puppet (skeleton-animated) image layer is drawn on, as LWE sizes it
//! (`CImage::puppetCanvasSize`), for the video-memory estimate (`scene::vram_estimate`): with the
//! model's `autosize` and a skeleton that moves, the canvas grows symmetrically about the layer's
//! centre to hold the mesh in every frame of every animation and in the rest pose, and the layer's
//! two composites and its effects' FBOs take that size. One puppet can grow far past its editor
//! size (a 4096 × 2296 layer on a 14972 × 12734 canvas): its targets, not its texture, are then
//! most of the scene's memory. CPU only: the MDL's vertex positions, bone weights and animation
//! keys are read (LWE's `Puppet::parse`), never an image or the GPU.
//!
//! Where it can differ from LWE: a rest matrix is used as its pose (LWE decomposes and recomposes
//! it, the same matrix unless it is skewed), every key of an animation is measured (LWE's frame
//! times reach the same keys), and a puppet with more work than [`MAX_SKINS`] measures evenly
//! spaced frames only. Guards: the unit tests below and `scene::vram_estimate`'s puppet tests.

use std::io;

/// A canvas edge never counted past this: the largest texture a desktop GPU makes (a corrupt
/// track can name any size; LWE's FBO would fail rather than take more).
pub const MAX_EDGE: f64 = 32768.0;
/// Vertex skinnings one canvas may take (vertices × measured poses); past it frames are strided.
/// An 8089-vertex puppet with two 900-frame animations is 14.6 M: its whole scene reads in 1.1 s in
/// a debug build, on `lia-vram-est`.
pub const MAX_SKINS: u64 = 32_000_000;

// LWE's bounds (`Puppet::parse`): a file past them is corrupt
const MAX_MESHES: u32 = 64;
const MAX_STRINGS: u32 = 16;
const MAX_BONES: u32 = 0x80;
const MAX_ANIMATIONS: u32 = 0x400;
const MAX_CURVES: u32 = 16;
const MAX_EVENTS: u32 = 0x10000;

/// The vertex format's components in file order and their sizes (LWE's `kFormatBits` /
/// `kFormatSizes`): position (vec3 or vec4), normal, tangent, blend indices, blend weights,
/// texcoords, colour.
const FORMAT_BITS: [u32; 26] = [
    0x1, 0x10000, 0x2000000, 0x2, 0x4, 0x800000, 0x1000000, 0x8, 0x10, 0x20, 0x40, 0x80, 0x100,
    0x200, 0x400, 0x800, 0x1000, 0x2000, 0x4000, 0x20000, 0x40000, 0x80000, 0x100000, 0x200000,
    0x400000, 0x8000,
];
const FORMAT_SIZES: [usize; 26] = [
    12, 16, 12, 12, 16, 16, 16, 8, 12, 16, 8, 12, 16, 8, 12, 16, 8, 12, 16, 8, 12, 16, 8, 12, 16,
    16,
];
const POS3: u32 = 0x1;
const POS4: u32 = 0x10000;
const BLEND_INDICES: u32 = 0x800000;
const BLEND_WEIGHTS: u32 = 0x1000000;

/// A 4 × 4 matrix, `m[row][col]`, acting on column vectors.
type Mat = [[f32; 4]; 4];
const IDENTITY: Mat = [
    [1.0, 0.0, 0.0, 0.0],
    [0.0, 1.0, 0.0, 0.0],
    [0.0, 0.0, 1.0, 0.0],
    [0.0, 0.0, 0.0, 1.0],
];

fn mul(a: &Mat, b: &Mat) -> Mat {
    let mut m = [[0.0f32; 4]; 4];
    for (r, row) in m.iter_mut().enumerate() {
        for (c, v) in row.iter_mut().enumerate() {
            *v = (0..4).map(|k| a[r][k] * b[k][c]).sum();
        }
    }
    m
}

/// The inverse of an affine matrix (its last row 0 0 0 1); a singular one gives non-finite
/// values, as glm's inverse does, and its vertices are then never measured.
fn inverse_affine(m: &Mat) -> Mat {
    let a = |r: usize, c: usize| m[r][c];
    let det = a(0, 0) * (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1))
        - a(0, 1) * (a(1, 0) * a(2, 2) - a(1, 2) * a(2, 0))
        + a(0, 2) * (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0));
    let d = 1.0 / det;
    let mut i = IDENTITY;
    i[0][0] = (a(1, 1) * a(2, 2) - a(1, 2) * a(2, 1)) * d;
    i[0][1] = (a(0, 2) * a(2, 1) - a(0, 1) * a(2, 2)) * d;
    i[0][2] = (a(0, 1) * a(1, 2) - a(0, 2) * a(1, 1)) * d;
    i[1][0] = (a(1, 2) * a(2, 0) - a(1, 0) * a(2, 2)) * d;
    i[1][1] = (a(0, 0) * a(2, 2) - a(0, 2) * a(2, 0)) * d;
    i[1][2] = (a(0, 2) * a(1, 0) - a(0, 0) * a(1, 2)) * d;
    i[2][0] = (a(1, 0) * a(2, 1) - a(1, 1) * a(2, 0)) * d;
    i[2][1] = (a(0, 1) * a(2, 0) - a(0, 0) * a(2, 1)) * d;
    i[2][2] = (a(0, 0) * a(1, 1) - a(0, 1) * a(1, 0)) * d;
    for row in i.iter_mut().take(3) {
        row[3] = -(0..3).map(|k| row[k] * m[k][3]).sum::<f32>();
    }
    i
}

/// A key's local matrix: translate · rotate (glm's quaternion from euler angles x, y, z) · scale.
fn key_matrix(k: &[f32; 9]) -> Mat {
    let (cx, sx) = ((k[3] * 0.5).cos(), (k[3] * 0.5).sin());
    let (cy, sy) = ((k[4] * 0.5).cos(), (k[4] * 0.5).sin());
    let (cz, sz) = ((k[5] * 0.5).cos(), (k[5] * 0.5).sin());
    let w = cx * cy * cz + sx * sy * sz;
    let x = sx * cy * cz - cx * sy * sz;
    let y = cx * sy * cz + sx * cy * sz;
    let z = cx * cy * sz - sx * sy * cz;
    let r = [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - w * z),
            2.0 * (x * z + w * y),
        ],
        [
            2.0 * (x * y + w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - w * x),
        ],
        [
            2.0 * (x * z - w * y),
            2.0 * (y * z + w * x),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ];
    let mut m = IDENTITY;
    for row in 0..3 {
        for col in 0..3 {
            m[row][col] = r[row][col] * k[6 + col];
        }
        m[row][3] = k[row];
    }
    m
}

struct Vertex {
    pos: [f32; 3],
    bones: [u32; 4],
    weights: [f32; 4],
}

struct Bone {
    parent: i32,
    local: Mat,
    rest: Mat,
}

struct Animation {
    frames: u32,
    /// Per bone: its flags (bit 0: not animated here) and `frames + 1` keys of 9 floats.
    tracks: Vec<(u32, Vec<[f32; 9]>)>,
}

#[derive(Default)]
struct Model {
    meshes: u32,
    /// LWE draws no puppet without one (`CImage::loadPuppetMesh`: "has no triangles").
    triangles: usize,
    vertices: Vec<Vertex>,
    bones: Vec<Bone>,
    animations: Vec<Animation>,
}

fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> io::Result<&'a [u8]> {
        let end = self
            .at
            .checked_add(n)
            .filter(|e| *e <= self.data.len())
            .ok_or_else(|| bad(format!("truncated at {}", self.at)))?;
        let data: &'a [u8] = self.data;
        let s = &data[self.at..end];
        self.at = end;
        Ok(s)
    }
    fn skip(&mut self, n: usize) -> io::Result<()> {
        self.take(n).map(|_| ())
    }
    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> io::Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn f32(&mut self) -> io::Result<f32> {
        Ok(f32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn str(&mut self) -> io::Result<&'a [u8]> {
        let data: &'a [u8] = self.data;
        let rest = &data[self.at.min(data.len())..];
        let n = rest
            .iter()
            .position(|b| *b == 0)
            .ok_or_else(|| bad(format!("unterminated string at {}", self.at)))?;
        let s = &rest[..n];
        self.at += n + 1;
        Ok(s)
    }
    /// A u32 length and that many bytes.
    fn blob(&mut self) -> io::Result<&'a [u8]> {
        let n = self.u32()? as usize;
        self.take(n)
    }
    fn skip_blob(&mut self) -> io::Result<()> {
        self.blob().map(|_| ())
    }
}

fn f32s<const N: usize>(b: &[u8]) -> [f32; N] {
    std::array::from_fn(|i| f32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap()))
}

/// 16 floats as glm stores them (column-major) into a `Mat`; fewer leave the identity's rest.
fn matrix(b: &[u8]) -> Mat {
    let mut f = [
        1.0f32, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];
    for (i, v) in f.iter_mut().enumerate().take(b.len() / 4) {
        *v = f32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap());
    }
    std::array::from_fn(|r| std::array::from_fn(|c| f[c * 4 + r]))
}

/// The 4-digit version after a 4-letter tag; `None` when the tag differs.
fn version_of(marker: &[u8], tag: &[u8]) -> Option<u32> {
    if marker.len() != 8 || &marker[..4] != tag {
        return None;
    }
    std::str::from_utf8(&marker[4..]).ok()?.parse().ok()
}

fn parse_meshes(r: &mut Reader, version: u32, out: &mut Model) -> io::Result<()> {
    let default_format = r.u32()?;
    let strings = r.u32()?;
    let meshes = r.u32()?;
    if meshes == 0 || meshes > MAX_MESHES || strings > MAX_STRINGS {
        return Err(bad("bad mesh header"));
    }
    out.meshes = meshes;
    for _ in 0..meshes {
        for _ in 0..strings {
            r.str()?;
        }
        let flags = if version >= 4 { r.u32()? } else { 0 };
        if flags & 2 != 0 {
            r.u32()?;
        }
        let mut format = default_format;
        if version >= 17 {
            r.skip(24)?;
            format = r.u32()?;
        } else if version >= 15 {
            format = r.u32()?;
        }
        // bit 25 is rejected, and exactly one of the two position forms is required
        if format & 0x2000000 != 0 || (format & POS3 != 0) == (format & POS4 != 0) {
            return Err(bad("unsupported vertex format"));
        }
        let mut offsets = [0usize; 26];
        let mut stride = 0usize;
        for i in 0..FORMAT_BITS.len() {
            offsets[i] = stride;
            if format & FORMAT_BITS[i] != 0 {
                stride += FORMAT_SIZES[i];
            }
        }
        let pos_at = if format & POS3 != 0 {
            offsets[0]
        } else {
            offsets[1]
        };
        let has_bones = format & BLEND_INDICES != 0 && format & BLEND_WEIGHTS != 0;
        let index_size = if flags & 1 != 0 { 4 } else { 2 };
        let vertices = r.blob()?;
        let indices_len = r.blob()?.len();
        if vertices.len() % stride != 0 || indices_len % (index_size * 3) != 0 {
            return Err(bad("vertex/index data not a whole number of records"));
        }
        out.triangles += indices_len / (index_size * 3);
        for v in vertices.chunks_exact(stride) {
            let mut vertex = Vertex {
                pos: f32s::<3>(&v[pos_at..]),
                bones: [0; 4],
                weights: [0.0; 4],
            };
            if has_bones {
                let b = &v[offsets[5]..offsets[5] + 16];
                vertex.bones = std::array::from_fn(|i| {
                    u32::from_le_bytes(b[i * 4..i * 4 + 4].try_into().unwrap())
                });
                vertex.weights = f32s::<4>(&v[offsets[6]..]);
            }
            out.vertices.push(vertex);
        }
        if version >= 21 {
            if r.u8()? != 0 {
                r.u32()?;
                r.skip_blob()?;
            }
            if r.u8()? != 0 {
                r.skip_blob()?;
            }
        }
        if version >= 23 {
            let groups = r.u32()?;
            for _ in 0..groups {
                r.skip(8)?;
                r.str()?;
                r.u32()?;
                let a = r.u32()? as usize;
                r.skip(a * 4)?;
                let b = r.u32()? as usize;
                r.skip(b * 4)?;
            }
        }
    }
    Ok(())
}

/// IK targets and constraints the later animation sections repeat per animation.
#[derive(Default)]
struct Counts {
    targets: u32,
    constraints: u32,
}

fn parse_skeleton(
    r: &mut Reader,
    version: u32,
    out: &mut Model,
    counts: &mut Counts,
) -> io::Result<()> {
    let n = r.u32()?;
    if n > MAX_BONES {
        return Err(bad("too many bones"));
    }
    let first = out.bones.len();
    for b in 0..n {
        r.str()?;
        r.u32()?;
        let parent = r.u32()? as i32;
        if parent != -1 && (parent < 0 || parent as u32 >= b) {
            return Err(bad("bone parent out of order"));
        }
        let m = matrix(r.blob()?);
        r.str()?;
        out.bones.push(Bone {
            parent,
            local: m,
            rest: m,
        });
    }
    if version >= 2 {
        counts.targets = r.u16()? as u32;
        for _ in 0..counts.targets {
            r.str()?;
            r.u32()?;
            r.u32()?;
            r.skip(64)?;
        }
        if r.u8()? != 0 {
            // the rest matrices: one per bone (to its parent), then one per IK target
            for i in 0..n as usize {
                out.bones[first + i].rest = matrix(r.take(64)?);
            }
            r.skip(counts.targets as usize * 64)?;
        }
        counts.constraints = r.u32()?;
        for _ in 0..counts.constraints {
            r.skip(12)?;
            let flags = if version > 3 { r.u32()? } else { 0 };
            if flags & 2 != 0 {
                r.skip(8)?;
            }
        }
    }
    Ok(())
}

fn skip_float_tracks(r: &mut Reader, count: u32) -> io::Result<()> {
    for _ in 0..count {
        r.u32()?;
        r.skip_blob()?;
    }
    Ok(())
}

fn parse_animations(
    r: &mut Reader,
    version: u32,
    counts: &Counts,
    out: &mut Model,
) -> io::Result<()> {
    let count = r.u32()?;
    if count > MAX_ANIMATIONS {
        return Err(bad("too many animations"));
    }
    for _ in 0..count {
        r.skip(8)?;
        r.str()?;
        r.str()?;
        let fps = r.f32()?;
        let frames = r.u32()?;
        let flags = r.u32()?;
        let tracks = r.u32()?;
        let samples = frames as usize + 1;
        let mut anim = Animation {
            frames,
            tracks: Vec::new(),
        };
        for _ in 0..tracks {
            let track_flags = r.u32()?;
            let keys = r.blob()?;
            if keys.len() != samples.saturating_mul(36) {
                return Err(bad("track length isn't (frames + 1) · 36"));
            }
            anim.tracks.push((
                track_flags,
                keys.as_chunks::<36>()
                    .0
                    .iter()
                    .map(|k| f32s::<9>(k))
                    .collect(),
            ));
        }
        if version > 1 {
            skip_float_tracks(r, counts.targets)?;
            skip_float_tracks(r, counts.constraints)?;
        }
        if version > 2 {
            let curves = r.u32()?;
            if curves > MAX_CURVES {
                return Err(bad("too many curves"));
            }
            skip_float_tracks(r, curves)?;
            if r.u8()? != 0 {
                skip_float_tracks(r, tracks)?;
            }
        }
        if version > 3 && r.u8()? != 0 {
            // blend-shape weights per mesh (skipped: LWE's canvas skins the unmorphed mesh)
            for _ in 0..out.meshes {
                if r.u32()? & 1 != 0 {
                    r.u32()?;
                    let shapes = r.u16()?;
                    for _ in 0..shapes {
                        r.u16()?;
                        r.skip_blob()?;
                    }
                }
            }
        }
        if version > 4 {
            r.skip(24)?;
        }
        if version > 5 && r.u8()? != 0 {
            skip_float_tracks(r, tracks)?;
        }
        if flags & 1 != 0 {
            r.skip(18)?;
        }
        let events = r.u32()?;
        if events > MAX_EVENTS {
            return Err(bad("too many animation events"));
        }
        for _ in 0..events {
            r.u32()?;
            r.str()?;
        }
        if fps > 0.0 && frames > 0 {
            out.animations.push(anim);
        }
    }
    Ok(())
}

/// The parts of an MDL the canvas needs (LWE's `Puppet::parse`): what a damaged file gives before
/// the damage, as LWE plays it; `None` when no mesh was read.
fn parse(data: &[u8]) -> Option<Model> {
    let mut r = Reader { data, at: 0 };
    let mut out = Model::default();
    let version = version_of(r.str().ok()?, b"MDLV").filter(|v| (1..=23).contains(v))?;
    let read = (|| -> io::Result<()> {
        parse_meshes(&mut r, version, &mut out)?;
        let mut counts = Counts::default();
        while r.at + 9 <= data.len() {
            let marker = r.str()?.to_vec();
            if marker.len() != 8 || &marker[..2] != b"MD" {
                break;
            }
            let end = r.u32()? as usize;
            if end < r.at || end > data.len() {
                return Err(bad("bad section end"));
            }
            if let Some(v) = version_of(&marker, b"MDLS").filter(|v| *v >= 1) {
                parse_skeleton(&mut r, v, &mut out, &mut counts)?;
            } else if let Some(v) = version_of(&marker, b"MDLA").filter(|v| *v >= 1) {
                parse_animations(&mut r, v, &counts, &mut out)?;
            }
            r.at = end;
        }
        Ok(())
    })();
    if read.is_err() && out.meshes == 0 {
        return None;
    }
    let bones = out.bones.len();
    out.animations.retain(|a| a.tracks.len() == bones);
    Some(out)
}

/// The canvas LWE draws the puppet in `mdl` on for a layer of `size` with `autosize`: `size` when
/// the skeleton never moves the mesh (no bones, no animation and a rest pose that is the bind) or
/// LWE wouldn't draw the puppet (no mesh, no triangle); never smaller than `size`, never grown
/// past [`MAX_EDGE`].
pub fn canvas(mdl: &[u8], size: (f64, f64)) -> (f64, f64) {
    canvas_bounded(mdl, size, MAX_SKINS)
}

fn canvas_bounded(mdl: &[u8], size: (f64, f64), max_skins: u64) -> (f64, f64) {
    let Some(m) = parse(mdl) else { return size };
    // LWE's `m_puppetSkinned`: bones, and an animation or a rest pose that isn't the bind
    let rest_moves = m.bones.iter().any(|b| b.rest != b.local);
    if m.triangles == 0 || m.bones.is_empty() || (m.animations.is_empty() && !rest_moves) {
        return size;
    }
    let world = |local: &dyn Fn(usize) -> Mat| {
        let mut w: Vec<Mat> = Vec::with_capacity(m.bones.len());
        for (b, bone) in m.bones.iter().enumerate() {
            let l = local(b);
            // a parent always comes before its child (`parse_skeleton`)
            let wb = match usize::try_from(bone.parent) {
                Ok(p) => mul(&w[p], &l),
                Err(_) => l,
            };
            w.push(wb);
        }
        w
    };
    let bind_inverse: Vec<Mat> = world(&|b| m.bones[b].local)
        .iter()
        .map(inverse_affine)
        .collect();
    let (mut max_x, mut max_y) = ((size.0 / 2.0) as f32, (size.1 / 2.0) as f32);
    let mut measure = |local: &dyn Fn(usize) -> Mat| {
        let skin: Vec<Mat> = world(local)
            .iter()
            .zip(&bind_inverse)
            .map(|(w, i)| mul(w, i))
            .collect();
        for v in &m.vertices {
            let (mut x, mut y, mut total) = (0.0f32, 0.0f32, 0.0f32);
            for c in 0..4 {
                let (weight, bone) = (v.weights[c], v.bones[c] as usize);
                let Some(s) = skin.get(bone).filter(|_| weight != 0.0) else {
                    continue;
                };
                let [px, py, pz] = v.pos;
                x += weight * (s[0][0] * px + s[0][1] * py + s[0][2] * pz + s[0][3]);
                y += weight * (s[1][0] * px + s[1][1] * py + s[1][2] * pz + s[1][3]);
                total += weight;
            }
            if total == 0.0 {
                (x, y) = (v.pos[0], v.pos[1]);
            }
            // f32::max ignores a NaN (a singular bind), as LWE's std::max does
            max_x = max_x.max(x.abs());
            max_y = max_y.max(y.abs());
        }
    };
    measure(&|b| m.bones[b].rest);
    let poses: u64 = 1 + m
        .animations
        .iter()
        .map(|a| a.frames as u64 + 1)
        .sum::<u64>();
    let step = (m.vertices.len() as u64 * poses)
        .div_ceil(max_skins.max(1))
        .max(1) as usize;
    for a in &m.animations {
        let last = a.frames as usize;
        let frames = (0..=last)
            .step_by(step)
            .chain((!last.is_multiple_of(step)).then_some(last));
        for k in frames {
            measure(&|b| {
                let (flags, keys) = &a.tracks[b];
                // a track flagged 1 leaves its bone in the pose under it: the rest
                match keys.get(k) {
                    Some(key) if flags & 1 == 0 => key_matrix(key),
                    _ => m.bones[b].rest,
                }
            });
        }
    }
    let edge = |max: f32, own: f64| (max.ceil() as f64 * 2.0).min(MAX_EDGE).max(own);
    (edge(max_x, size.0), edge(max_y, size.1))
}

/// An MDL (tests): MDLV0023 with one mesh of `vertices` (position, bone indices, weights) and its
/// triangles `0 1 2`, `3 4 5`…, an MDLS0004 of `bones` (parent, bind matrix, rest matrix — both
/// column-major as glm stores them; a rest is written for every bone when any has one) and an
/// MDLA0006 of `animations` (fps, then per bone its flags and keys of 9 floats: position, euler
/// angles, scale), with the later versions' empty fields.
#[cfg(test)]
pub(crate) type TestBone = (i32, [f32; 16], Option<[f32; 16]>);
#[cfg(test)]
pub(crate) type TestTrack = (u32, Vec<[f32; 9]>);

#[cfg(test)]
pub(crate) fn build_mdl(
    vertices: &[([f32; 3], [u32; 4], [f32; 4])],
    bones: &[TestBone],
    animations: &[(f32, Vec<TestTrack>)],
) -> Vec<u8> {
    let u = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
    let f = |b: &mut Vec<u8>, v: f32| b.extend_from_slice(&v.to_le_bytes());
    let s = |b: &mut Vec<u8>, v: &str| {
        b.extend_from_slice(v.as_bytes());
        b.push(0);
    };
    let mut b = Vec::new();
    s(&mut b, "MDLV0023");
    let format = POS3 | BLEND_INDICES | BLEND_WEIGHTS | 0x8;
    u(&mut b, format);
    u(&mut b, 1);
    u(&mut b, 1);
    s(&mut b, "materials/p.json");
    u(&mut b, 0);
    for _ in 0..6 {
        f(&mut b, 0.0);
    }
    u(&mut b, format);
    u(&mut b, vertices.len() as u32 * 52);
    for (p, bi, w) in vertices {
        p.iter().for_each(|v| f(&mut b, *v));
        bi.iter().for_each(|v| u(&mut b, *v));
        w.iter().for_each(|v| f(&mut b, *v));
        f(&mut b, 0.0);
        f(&mut b, 0.0);
    }
    let tris = vertices.len() / 3;
    u(&mut b, tris as u32 * 6);
    for i in 0..tris * 3 {
        b.extend_from_slice(&(i as u16).to_le_bytes());
    }
    b.push(0);
    b.push(0);
    u(&mut b, 0);
    let section = |b: &mut Vec<u8>, tag: &str, body: Vec<u8>| {
        s(b, tag);
        let end = b.len() + 4 + body.len();
        u(b, end as u32);
        b.extend(body);
    };
    if !bones.is_empty() {
        let mut k = Vec::new();
        u(&mut k, bones.len() as u32);
        for (i, (parent, local, _)) in bones.iter().enumerate() {
            s(&mut k, &format!("bone{i}"));
            u(&mut k, 0);
            u(&mut k, *parent as u32);
            u(&mut k, 64);
            local.iter().for_each(|v| f(&mut k, *v));
            s(&mut k, "{}");
        }
        k.extend_from_slice(&0u16.to_le_bytes());
        let rest = bones.iter().any(|b| b.2.is_some());
        k.push(rest as u8);
        if rest {
            for (_, local, r) in bones {
                r.unwrap_or(*local).iter().for_each(|v| f(&mut k, *v));
            }
        }
        u(&mut k, 0);
        section(&mut b, "MDLS0004", k);
    }
    if !animations.is_empty() {
        let mut a = Vec::new();
        u(&mut a, animations.len() as u32);
        for (i, (fps, tracks)) in animations.iter().enumerate() {
            let frames = tracks.first().map_or(1, |t| t.1.len() as u32 - 1);
            u(&mut a, i as u32);
            u(&mut a, 0);
            s(&mut a, "anim");
            s(&mut a, "loop");
            f(&mut a, *fps);
            u(&mut a, frames);
            u(&mut a, 0);
            u(&mut a, tracks.len() as u32);
            for (flags, keys) in tracks {
                u(&mut a, *flags);
                u(&mut a, keys.len() as u32 * 36);
                keys.iter().flatten().for_each(|v| f(&mut a, *v));
            }
            u(&mut a, 0); // curves
            a.push(0); // bone alpha
            a.push(0); // blend shapes
            a.extend_from_slice(&[0u8; 24]);
            a.push(0);
            u(&mut a, 0); // events
        }
        section(&mut b, "MDLA0006", a);
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    /// glm's column-major identity with a translation.
    pub(crate) fn moved(x: f32, y: f32) -> [f32; 16] {
        [
            1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, x, y, 0.0, 1.0,
        ]
    }

    /// A key: position, euler angles (radians), unit scale.
    fn key(x: f32, y: f32, turn: f32) -> [f32; 9] {
        [x, y, 0.0, 0.0, 0.0, turn, 1.0, 1.0, 1.0]
    }

    /// Two triangles over ±50 × ±25, every vertex on bone 0.
    fn quad() -> Vec<([f32; 3], [u32; 4], [f32; 4])> {
        let v = |x: f32, y: f32| ([x, y, 0.0], [0, 0, 0, 0], [1.0, 0.0, 0.0, 0.0]);
        vec![
            v(-50.0, -25.0),
            v(50.0, -25.0),
            v(50.0, 25.0),
            v(-50.0, -25.0),
            v(50.0, 25.0),
            v(-50.0, 25.0),
        ]
    }

    #[test]
    fn an_animation_that_moves_a_bone_grows_the_canvas_both_ways() {
        let mdl = build_mdl(
            &quad(),
            &[(-1, moved(0.0, 0.0), None)],
            &[(
                30.0,
                vec![(
                    0,
                    vec![key(0.0, 0.0, 0.0), key(100.0, 0.0, 0.0), key(0.0, 0.0, 0.0)],
                )],
            )],
        );
        // the mesh reaches x = 150 in frame 1: the canvas holds it either side of the centre
        assert_eq!(canvas(&mdl, (100.0, 50.0)), (300.0, 50.0));
        // a bigger layer keeps its own size
        assert_eq!(canvas(&mdl, (400.0, 80.0)), (400.0, 80.0));
    }

    #[test]
    fn a_turn_a_child_bone_and_the_rest_pose_count_too() {
        let quarter = std::f32::consts::FRAC_PI_2;
        let turn = build_mdl(
            &quad(),
            &[(-1, moved(0.0, 0.0), None)],
            &[(
                10.0,
                vec![(0, vec![key(0.0, 0.0, 0.0), key(0.0, 0.0, quarter)])],
            )],
        );
        // a quarter turn stands the quad up: 50 either side on both axes
        assert_eq!(canvas(&turn, (100.0, 50.0)), (100.0, 100.0));
        // bone 1 under bone 0: bone 0's move carries it; a track flagged 1 keeps its bone at rest
        let child: Vec<_> = quad()
            .into_iter()
            .map(|(p, _, w)| (p, [1, 0, 0, 0], w))
            .collect();
        let mdl = build_mdl(
            &child,
            &[(-1, moved(0.0, 0.0), None), (0, moved(0.0, 0.0), None)],
            &[(
                10.0,
                vec![
                    (0, vec![key(0.0, 0.0, 0.0), key(0.0, 40.0, 0.0)]),
                    (1, vec![key(500.0, 0.0, 0.0), key(500.0, 0.0, 0.0)]),
                ],
            )],
        );
        assert_eq!(canvas(&mdl, (100.0, 50.0)), (100.0, 130.0));
        // a rest pose apart from the bind poses the mesh with no animation (MDLS v2's matrices)
        let rest = build_mdl(
            &quad(),
            &[(-1, moved(0.0, 0.0), Some(moved(-30.5, 0.0)))],
            &[],
        );
        assert_eq!(canvas(&rest, (100.0, 50.0)), (162.0, 50.0));
    }

    #[test]
    fn a_still_or_unusable_puppet_keeps_its_layers_size() {
        let size = (100.0, 50.0);
        // no bones: nothing moves the mesh, however far it reaches
        let wide: Vec<_> = quad()
            .into_iter()
            .map(|([x, y, z], b, w)| ([x * 10.0, y, z], b, w))
            .collect();
        assert_eq!(canvas(&build_mdl(&wide, &[], &[]), size), size);
        // bones with no animation and their rest at the bind
        let still = build_mdl(&wide, &[(-1, moved(0.0, 0.0), None)], &[]);
        assert_eq!(canvas(&still, size), size);
        // no triangle: LWE draws no puppet
        let moving = |v: &[([f32; 3], [u32; 4], [f32; 4])]| {
            build_mdl(
                v,
                &[(-1, moved(0.0, 0.0), None)],
                &[(
                    30.0,
                    vec![(0, vec![key(0.0, 0.0, 0.0), key(900.0, 0.0, 0.0)])],
                )],
            )
        };
        assert_eq!(canvas(&moving(&quad()[..2]), size), size);
        assert_ne!(canvas(&moving(&quad()), size), size);
        // not an MDL, or one newer than LWE reads
        assert_eq!(canvas(b"PNG\0", size), size);
        let mut newer = moving(&quad());
        newer[4..8].copy_from_slice(b"0024");
        assert_eq!(canvas(&newer, size), size);
    }

    #[test]
    fn a_damaged_puppet_never_panics_and_a_huge_one_is_capped() {
        let mdl = build_mdl(
            &quad(),
            &[(-1, moved(0.0, 0.0), None)],
            &[(
                30.0,
                vec![(0, vec![key(0.0, 0.0, 0.0), key(1.0e9, 0.0, 0.0)])],
            )],
        );
        assert_eq!(canvas(&mdl, (100.0, 50.0)), (MAX_EDGE, 50.0));
        // cut anywhere: what was read before the cut, as LWE plays it
        for n in 0..mdl.len() {
            let (w, h) = canvas(&mdl[..n], (100.0, 50.0));
            assert!(
                w.is_finite() && h.is_finite() && w >= 100.0 && h >= 50.0,
                "{n}"
            );
        }
        // a singular bind measures nothing of its vertices
        let flat = [0.0f32; 16];
        let mdl = build_mdl(
            &quad(),
            &[(-1, flat, None)],
            &[(
                30.0,
                vec![(0, vec![key(0.0, 0.0, 0.0), key(100.0, 0.0, 0.0)])],
            )],
        );
        assert_eq!(canvas(&mdl, (100.0, 50.0)), (100.0, 50.0));
    }

    #[test]
    fn a_puppet_past_the_work_bound_measures_spaced_frames_and_the_last() {
        let mut keys = vec![key(0.0, 0.0, 0.0); 1001];
        keys[1000] = key(100.0, 0.0, 0.0);
        keys[1] = key(0.0, 1000.0, 0.0);
        let mdl = build_mdl(
            &quad(),
            &[(-1, moved(0.0, 0.0), None)],
            &[(30.0, vec![(0, keys)])],
        );
        assert_eq!(canvas(&mdl, (100.0, 50.0)), (300.0, 2050.0));
        // 6 vertices × 1002 poses past a bound of 600: every 11th frame, the last always
        assert_eq!(canvas_bounded(&mdl, (100.0, 50.0), 600), (300.0, 50.0));
    }
}
