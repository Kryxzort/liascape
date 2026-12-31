//! The switcher's GL drawing: the blurred, dimmed desktop behind, the cards (rounded, bordered, with their
//! glow and shadow), the words. Everything is premultiplied, drawn with `ONE, ONE_MINUS_SRC_ALPHA` onto transparent
//! black: the compositor blends the surface over the desktop, so where nothing is drawn the desktop shows as it is.
//! Coordinates are pixels with the origin top-left; textures hold their image's top row at t = 0 (mpv's FLIP_Y = 0,
//! CPU uploads), so a quad's `uv` runs top-down like its pixels.

use glow::HasContext;

use crate::turn::Uv;

const VS: &str = r#"#version 330 core
uniform vec4 u_rect;   // x, y, w, h (px, top-left origin)
uniform vec2 u_view;   // target size (px)
uniform float u_yflip; // 1: the window (row 0 at the bottom), -1: an FBO (row 0 = t 0)
out vec2 v_px;
out vec2 v_uv;
void main() {
    vec2 c = vec2(float(gl_VertexID & 1), float(gl_VertexID >> 1));
    vec2 p = u_rect.xy + c * u_rect.zw;
    v_px = p;
    v_uv = c;
    gl_Position = vec4(p.x / u_view.x * 2.0 - 1.0, u_yflip * (1.0 - 2.0 * p.y / u_view.y), 0.0, 1.0);
}
"#;

/// A card: the rounded box `u_box` with its fill or picture, darkening, border, and outside it the glow and the
/// drop shadow.
const CARD_FS: &str = r#"#version 330 core
in vec2 v_px;
uniform vec4 u_box;       // x, y, w, h
uniform float u_radius;
uniform vec4 u_fill;      // premultiplied
uniform sampler2D u_tex;
uniform float u_tex_a;    // the picture over the fill (0 = none)
uniform float u_dim;      // black over the content
uniform float u_border_w;
uniform vec4 u_border;    // premultiplied
uniform vec4 u_glow;      // premultiplied; .a 0 = none
uniform float u_glow_r;
uniform float u_shadow_a;
uniform float u_shadow_r;
uniform float u_shadow_y;
uniform float u_opacity;
uniform float u_hollow;
out vec4 o;
float sd(vec2 p, vec2 b, float r) {
    vec2 q = abs(p) - b + r;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}
void main() {
    vec2 half_ = u_box.zw * 0.5;
    vec2 c = u_box.xy + half_;
    float d = sd(v_px - c, half_, u_radius);
    float cov = clamp(0.5 - d, 0.0, 1.0);
    vec4 col = u_fill;
    if (u_tex_a > 0.0) {
        vec2 uv = (v_px - u_box.xy) / u_box.zw;
        col = mix(col, vec4(texture(u_tex, uv).rgb, 1.0), u_tex_a);
    }
    col.rgb *= 1.0 - u_dim;
    float band = clamp(d + u_border_w + 0.5, 0.0, 1.0);
    col = mix(col, u_border, band * step(0.001, u_border_w));
    col *= cov;
    vec4 behind = vec4(0.0);
    if (u_shadow_a > 0.0) {
        float ds = sd(v_px - c - vec2(0.0, u_shadow_y), half_, u_radius);
        float s = 1.0 - smoothstep(-u_shadow_r * 0.5, u_shadow_r, ds);
        behind = vec4(0.0, 0.0, 0.0, u_shadow_a * s * s);
    }
    if (u_glow.a > 0.0 && u_glow_r > 0.0) {
        float g = 1.0 - clamp(max(d, 0.0) / u_glow_r, 0.0, 1.0);
        vec4 gl = u_glow * g * g;
        behind = gl + behind * (1.0 - gl.a);
    }
    if (u_hollow > 0.5) behind *= clamp(d + 0.5, 0.0, 1.0);
    o = (col + behind * (1.0 - col.a)) * u_opacity;
}
"#;

/// One label: R = the text's coverage, G = its blurred shadow.
const LABEL_FS: &str = r#"#version 330 core
in vec2 v_uv;
uniform sampler2D u_tex;
uniform vec4 u_color;   // premultiplied
uniform vec4 u_shadow;  // premultiplied
out vec4 o;
void main() {
    vec2 cs = texture(u_tex, v_uv).rg;
    o = u_color * cs.r + u_shadow * cs.g * (1.0 - u_color.a * cs.r);
}
"#;

/// The backdrop: the blurred desktop (`u_tex_a` of it) under the dim.
const BG_FS: &str = r#"#version 330 core
in vec2 v_uv;
uniform sampler2D u_tex;
uniform float u_tex_a;
uniform vec2 u_uv_o;    // where the picture is read (`turn.rs` Uv)
uniform vec2 u_uv_x;
uniform vec2 u_uv_y;
uniform vec4 u_dim;     // premultiplied
uniform float u_opacity;
out vec4 o;
void main() {
    vec4 b = vec4(0.0);
    if (u_tex_a > 0.0) {
        vec2 uv = u_uv_o + v_uv.x * u_uv_x + v_uv.y * u_uv_y;
        b = vec4(texture(u_tex, uv).rgb, 1.0) * u_tex_a;
    }
    o = (u_dim + b * (1.0 - u_dim.a)) * u_opacity;
}
"#;

/// One direction of a gaussian blur (and, with `u_sigma` 0, a plain copy: the downsample).
const BLUR_FS: &str = r#"#version 330 core
in vec2 v_uv;
uniform sampler2D u_tex;
uniform vec2 u_step;
uniform float u_sigma;
uniform float u_swizzle; // 1: the source is BGRA bytes uploaded as RGBA
out vec4 o;
void main() {
    vec4 acc = texture(u_tex, v_uv);
    float tw = 1.0;
    int r = int(ceil(u_sigma * 3.0));
    for (int i = 1; i <= r; i++) {
        float w = exp(-float(i * i) / (2.0 * u_sigma * u_sigma));
        acc += w * (texture(u_tex, v_uv + u_step * float(i)) + texture(u_tex, v_uv - u_step * float(i)));
        tw += 2.0 * w;
    }
    acc /= tw;
    o = vec4(u_swizzle > 0.5 ? acc.bgr : acc.rgb, 1.0);
}
"#;

pub type Rgba = [f32; 4];

/// `#rrggbb` → linear-free sRGB floats (the UI draws in sRGB too), alpha 1; a bad value is magenta.
pub fn hex(s: &str) -> Rgba {
    let h = s.trim().trim_start_matches('#');
    let p = |i: usize| u8::from_str_radix(h.get(i..i + 2).unwrap_or("ff"), 16).unwrap_or(255) as f32 / 255.0;
    if h.len() < 6 {
        return [1.0, 0.0, 1.0, 1.0];
    }
    [p(0), p(2), p(4), 1.0]
}

/// `c` at alpha `a`, premultiplied.
pub fn pm(c: Rgba, a: f32) -> Rgba {
    let a = a.clamp(0.0, 1.0) * c[3];
    [c[0] * a, c[1] * a, c[2] * a, a]
}

pub struct Texture {
    pub id: glow::Texture,
    pub w: u32,
    pub h: u32,
}

pub struct Target {
    pub tex: Texture,
    pub fbo: glow::Framebuffer,
}

/// A card's look for [`Renderer::card`].
#[derive(Clone, Copy)]
pub struct Card {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub radius: f32,
    pub fill: Rgba,
    pub tex_a: f32,
    pub dim: f32,
    pub border_w: f32,
    pub border: Rgba,
    pub glow: Rgba,
    pub glow_r: f32,
    pub shadow_a: f32,
    pub shadow_r: f32,
    pub shadow_y: f32,
    pub opacity: f32,
    /// Its glow and shadow only outside it: a ring drawn over another card (the grid's highlight) never tints it.
    pub hollow: bool,
}

impl Card {
    pub fn plain(x: f32, y: f32, w: f32, h: f32, radius: f32, fill: Rgba) -> Card {
        Card {
            x,
            y,
            w,
            h,
            radius,
            fill,
            tex_a: 0.0,
            dim: 0.0,
            hollow: false,
            border_w: 0.0,
            border: [0.0; 4],
            glow: [0.0; 4],
            glow_r: 0.0,
            shadow_a: 0.0,
            shadow_r: 0.0,
            shadow_y: 0.0,
            opacity: 1.0,
        }
    }
}

pub struct Renderer {
    card: glow::Program,
    label: glow::Program,
    bg: glow::Program,
    blur: glow::Program,
    vao: glow::VertexArray,
    /// The target's size in px.
    pub view: (u32, u32),
    yflip: f32,
}

unsafe fn program(gl: &glow::Context, fs: &str) -> Result<glow::Program, String> {
    unsafe {
        let p = gl.create_program()?;
        let mut shaders = Vec::new();
        for (kind, src) in [(glow::VERTEX_SHADER, VS), (glow::FRAGMENT_SHADER, fs)] {
            let s = gl.create_shader(kind)?;
            gl.shader_source(s, src);
            gl.compile_shader(s);
            if !gl.get_shader_compile_status(s) {
                return Err(format!("shader: {}", gl.get_shader_info_log(s)));
            }
            gl.attach_shader(p, s);
            shaders.push(s);
        }
        gl.link_program(p);
        if !gl.get_program_link_status(p) {
            return Err(format!("program: {}", gl.get_program_info_log(p)));
        }
        for s in shaders {
            gl.detach_shader(p, s);
            gl.delete_shader(s);
        }
        Ok(p)
    }
}

/// A texture of `w`×`h` in `internal` (RGBA8 / RG8), linear, clamped, with `data` (rows top-down) or none.
pub fn texture(gl: &glow::Context, w: u32, h: u32, internal: u32, format: u32, data: Option<&[u8]>) -> Texture {
    texture_of(gl, w, h, internal, format, glow::UNSIGNED_BYTE, data)
}

/// [`texture`] from pixels of another type (`UNSIGNED_INT_2_10_10_10_REV`: a 10-bit desktop).
pub fn texture_of(
    gl: &glow::Context,
    w: u32,
    h: u32,
    internal: u32,
    format: u32,
    ty: u32,
    data: Option<&[u8]>,
) -> Texture {
    unsafe {
        let id = gl.create_texture().expect("glCreateTexture");
        gl.bind_texture(glow::TEXTURE_2D, Some(id));
        for (k, v) in [
            (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
            (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        ] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, k, v as i32);
        }
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            internal as i32,
            w as i32,
            h as i32,
            0,
            format,
            ty,
            glow::PixelUnpackData::Slice(data),
        );
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
        gl.bind_texture(glow::TEXTURE_2D, None);
        Texture { id, w, h }
    }
}

pub fn target(gl: &glow::Context, w: u32, h: u32) -> Result<Target, String> {
    let tex = texture(gl, w.max(1), h.max(1), glow::RGBA8, glow::RGBA, None);
    unsafe {
        let fbo = gl.create_framebuffer()?;
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(tex.id),
            0,
        );
        let st = gl.check_framebuffer_status(glow::FRAMEBUFFER);
        gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        if st != glow::FRAMEBUFFER_COMPLETE {
            gl.delete_framebuffer(fbo);
            gl.delete_texture(tex.id);
            return Err(format!("framebuffer incomplete (0x{st:x})"));
        }
        Ok(Target { tex, fbo })
    }
}

pub fn delete_target(gl: &glow::Context, t: Target) {
    unsafe {
        gl.delete_framebuffer(t.fbo);
        gl.delete_texture(t.tex.id);
    }
}

pub fn delete_texture(gl: &glow::Context, t: Texture) {
    unsafe { gl.delete_texture(t.id) }
}

impl Renderer {
    pub fn new(gl: &glow::Context) -> Result<Renderer, String> {
        unsafe {
            Ok(Renderer {
                card: program(gl, CARD_FS)?,
                label: program(gl, LABEL_FS)?,
                bg: program(gl, BG_FS)?,
                blur: program(gl, BLUR_FS)?,
                vao: gl.create_vertex_array()?,
                view: (1, 1),
                yflip: 1.0,
            })
        }
    }

    /// Start a frame on the window (`w`×`h` px): cleared to transparent, blending premultiplied.
    pub fn begin_window(&mut self, gl: &glow::Context, w: u32, h: u32) {
        self.view = (w.max(1), h.max(1));
        self.yflip = 1.0;
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.draw_buffer(glow::BACK);
            gl.disable(glow::SCISSOR_TEST);
            gl.viewport(0, 0, w as i32, h as i32);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            gl.bind_vertex_array(Some(self.vao));
        }
    }

    unsafe fn quad(&self, gl: &glow::Context, p: glow::Program, rect: [f32; 4]) {
        unsafe {
            gl.use_program(Some(p));
            let u = |n: &str| gl.get_uniform_location(p, n);
            gl.uniform_4_f32(u("u_rect").as_ref(), rect[0], rect[1], rect[2], rect[3]);
            gl.uniform_2_f32(u("u_view").as_ref(), self.view.0 as f32, self.view.1 as f32);
            gl.uniform_1_f32(u("u_yflip").as_ref(), self.yflip);
        }
    }

    unsafe fn draw(&self, gl: &glow::Context) {
        unsafe { gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4) }
    }

    /// The backdrop over the whole target: `blurred`'s picture, read as its `Uv` says (`tex_a` of it), under `dim`, the
    /// whole `opacity` of itself over what is drawn.
    pub fn backdrop(&self, gl: &glow::Context, blurred: Option<(&Texture, Uv)>, tex_a: f32, dim: Rgba, opacity: f32) {
        unsafe {
            let p = self.bg;
            self.quad(gl, p, [0.0, 0.0, self.view.0 as f32, self.view.1 as f32]);
            let u = |n: &str| gl.get_uniform_location(p, n);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, blurred.map(|b| b.0.id));
            gl.uniform_1_i32(u("u_tex").as_ref(), 0);
            gl.uniform_1_f32(u("u_tex_a").as_ref(), if blurred.is_some() { tex_a } else { 0.0 });
            let uv = blurred.map_or(Uv::UPRIGHT, |b| b.1);
            gl.uniform_2_f32_slice(u("u_uv_o").as_ref(), &uv.o);
            gl.uniform_2_f32_slice(u("u_uv_x").as_ref(), &uv.x);
            gl.uniform_2_f32_slice(u("u_uv_y").as_ref(), &uv.y);
            gl.uniform_4_f32_slice(u("u_dim").as_ref(), &dim);
            gl.uniform_1_f32(u("u_opacity").as_ref(), opacity);
            self.draw(gl);
        }
    }

    pub fn card(&self, gl: &glow::Context, c: &Card, tex: Option<&Texture>) {
        if c.opacity <= 0.0 || c.w <= 0.0 || c.h <= 0.0 {
            return;
        }
        let m = (c.glow_r.max(c.shadow_r * 1.6 + c.shadow_y.abs())).ceil() + 2.0;
        unsafe {
            let p = self.card;
            self.quad(gl, p, [c.x - m, c.y - m, c.w + 2.0 * m, c.h + 2.0 * m]);
            let u = |n: &str| gl.get_uniform_location(p, n);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, tex.map(|t| t.id));
            gl.uniform_1_i32(u("u_tex").as_ref(), 0);
            gl.uniform_4_f32(u("u_box").as_ref(), c.x, c.y, c.w, c.h);
            gl.uniform_1_f32(u("u_radius").as_ref(), c.radius.min(c.w * 0.5).min(c.h * 0.5));
            gl.uniform_4_f32_slice(u("u_fill").as_ref(), &c.fill);
            gl.uniform_1_f32(u("u_tex_a").as_ref(), if tex.is_some() { c.tex_a } else { 0.0 });
            gl.uniform_1_f32(u("u_dim").as_ref(), c.dim);
            gl.uniform_1_f32(u("u_border_w").as_ref(), c.border_w);
            gl.uniform_4_f32_slice(u("u_border").as_ref(), &c.border);
            gl.uniform_4_f32_slice(u("u_glow").as_ref(), &c.glow);
            gl.uniform_1_f32(u("u_glow_r").as_ref(), c.glow_r);
            gl.uniform_1_f32(u("u_shadow_a").as_ref(), c.shadow_a);
            gl.uniform_1_f32(u("u_shadow_r").as_ref(), c.shadow_r.max(0.001));
            gl.uniform_1_f32(u("u_shadow_y").as_ref(), c.shadow_y);
            gl.uniform_1_f32(u("u_opacity").as_ref(), c.opacity);
            gl.uniform_1_f32(u("u_hollow").as_ref(), if c.hollow { 1.0 } else { 0.0 });
            self.draw(gl);
        }
    }

    /// A label's texture with its top-left at `x`, `y` (the pad included).
    pub fn label(&self, gl: &glow::Context, t: &Texture, x: f32, y: f32, color: Rgba, shadow: Rgba) {
        if color[3] <= 0.0 && shadow[3] <= 0.0 {
            return;
        }
        unsafe {
            let p = self.label;
            self.quad(gl, p, [x.round(), y.round(), t.w as f32, t.h as f32]);
            let u = |n: &str| gl.get_uniform_location(p, n);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(t.id));
            gl.uniform_1_i32(u("u_tex").as_ref(), 0);
            gl.uniform_4_f32_slice(u("u_color").as_ref(), &color);
            gl.uniform_4_f32_slice(u("u_shadow").as_ref(), &shadow);
            self.draw(gl);
        }
    }

    /// The part of a label inside `clip` (`x, y, w, h`), in another colour: the words over a highlight.
    pub fn label_in(&self, gl: &glow::Context, t: &Texture, x: f32, y: f32, color: Rgba, clip: [f32; 4]) {
        let [cx, cy, cw, ch] = clip.map(|v| v.round() as i32);
        unsafe {
            gl.enable(glow::SCISSOR_TEST);
            // GL counts from the bottom
            gl.scissor(cx, self.view.1 as i32 - cy - ch, cw.max(0), ch.max(0));
        }
        self.label(gl, t, x, y, color, [0.0; 4]);
        unsafe { gl.disable(glow::SCISSOR_TEST) }
    }

    /// The desktop picture `src` (`bgra`: shm bytes uploaded as RGBA) blurred by about `sigma` of its px: down to
    /// a quarter (two halvings), a gaussian each way there. The result is a quarter-size RGBA texture, its top row
    /// where `src`'s is.
    pub fn blur(&mut self, gl: &glow::Context, src: &Texture, bgra: bool, sigma: f32) -> Result<Texture, String> {
        let (w1, h1) = ((src.w / 2).max(1), (src.h / 2).max(1));
        let (w2, h2) = ((w1 / 2).max(1), (h1 / 2).max(1));
        let a = target(gl, w1, h1)?;
        let b = target(gl, w2, h2)?;
        let c = target(gl, w2, h2)?;
        self.yflip = -1.0;
        unsafe {
            gl.disable(glow::BLEND);
            gl.disable(glow::SCISSOR_TEST);
            gl.bind_vertex_array(Some(self.vao));
        }
        let pass = |r: &mut Renderer, from: &Texture, to: &Target, step: (f32, f32), sigma: f32, swz: bool| unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(to.fbo));
            gl.viewport(0, 0, to.tex.w as i32, to.tex.h as i32);
            r.view = (to.tex.w, to.tex.h);
            let p = r.blur;
            r.quad(gl, p, [0.0, 0.0, to.tex.w as f32, to.tex.h as f32]);
            let u = |n: &str| gl.get_uniform_location(p, n);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(from.id));
            gl.uniform_1_i32(u("u_tex").as_ref(), 0);
            gl.uniform_2_f32(u("u_step").as_ref(), step.0, step.1);
            gl.uniform_1_f32(u("u_sigma").as_ref(), sigma);
            gl.uniform_1_f32(u("u_swizzle").as_ref(), if swz { 1.0 } else { 0.0 });
            r.draw(gl);
        };
        let s = (sigma / 4.0).max(0.5);
        pass(self, src, &a, (0.0, 0.0), 0.0, bgra);
        pass(self, &a.tex, &b, (0.0, 0.0), 0.0, false);
        pass(self, &b.tex, &c, (1.0 / w2 as f32, 0.0), s, false);
        pass(self, &c.tex, &b, (0.0, 1.0 / h2 as f32), s, false);
        unsafe { gl.bind_framebuffer(glow::FRAMEBUFFER, None) };
        self.yflip = 1.0;
        delete_target(gl, a);
        delete_target(gl, c);
        unsafe { gl.delete_framebuffer(b.fbo) };
        Ok(b.tex)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_colours_parse_and_premultiply() {
        assert_eq!(hex("#ff8000"), [1.0, 128.0 / 255.0, 0.0, 1.0]);
        assert_eq!(hex("bad"), [1.0, 0.0, 1.0, 1.0]);
        let p = pm(hex("#ffffff"), 0.5);
        assert_eq!(p, [0.5, 0.5, 0.5, 0.5]);
    }
}
