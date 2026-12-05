//! GPU side of the BSP viewer.

use super::gl::*;
use crate::formats::bsp::{Bsp, LM_PAGE};
use eframe::glow::{self, HasContext};
use glam::{Mat4, Vec3};

const VS: &str = r#"
layout(location=0) in vec3 a_pos;
layout(location=1) in vec2 a_uv;
layout(location=2) in vec2 a_lm;
uniform mat4 u_mvp;
uniform vec3 u_offset;
out vec2 v_uv;
out vec2 v_lm;
void main() {
    v_uv = a_uv;
    v_lm = a_lm;
    gl_Position = u_mvp * vec4(a_pos + u_offset, 1.0);
}
"#;

const FS: &str = r#"
in vec2 v_uv;
in vec2 v_lm;
uniform sampler2D u_tex;
uniform sampler2D u_lm;
uniform int u_flags;   // 1 textures, 2 lightmaps, 4 alpha test, 8 flat color
uniform float u_bright;
uniform vec4 u_color;
out vec4 o_col;
void main() {
    vec4 c = (u_flags & 1) != 0 ? texture(u_tex, v_uv) : vec4(0.7, 0.7, 0.7, 1.0);
    if ((u_flags & 4) != 0 && c.a < 0.5) discard;
    if ((u_flags & 8) != 0) { o_col = u_color; return; }
    vec3 l = (u_flags & 2) != 0 ? texture(u_lm, v_lm).rgb : vec3(1.0);
    l = pow(l, vec3(1.0 / 1.4)) * u_bright;
    o_col = vec4(c.rgb * l * u_color.rgb, u_color.a);
}
"#;

/// How one brush model should be drawn this frame.
#[derive(Clone, Copy)]
pub struct ModelDraw {
    pub visible: bool,
    pub offset: Vec3,
    /// 0 normal, 1 alpha blended, 2 additive
    pub blend: u8,
    pub alpha: f32,
    pub color: [f32; 3],
}

#[derive(Clone)]
pub struct MapFrame {
    pub mvp: Mat4,
    pub models: Vec<ModelDraw>,
    pub hidden_tex: Vec<bool>,
    pub textures: bool,
    pub lightmaps: bool,
    pub wireframe: bool,
    pub brightness: f32,
    pub lines: Lines,
    pub overlay: Lines,
    pub clear: [f32; 3],
}

pub struct MapGl {
    prog: Program,
    mesh: Mesh,
    lines: LineRenderer,
    textures: Vec<glow::Texture>,
    alpha_tex: Vec<bool>,
    lm: Vec<glow::Texture>,
    batches: Vec<crate::formats::bsp::Batch>,
}

impl MapGl {
    pub fn new(gl: &glow::Context, bsp: &Bsp) -> Self {
        let mesh = Mesh::new(gl, &[3, 2, 2]);
        let bytes = unsafe { std::slice::from_raw_parts(bsp.vertices.as_ptr() as *const u8, std::mem::size_of_val(bsp.vertices.as_slice())) };
        mesh.upload_bytes(gl, bytes);
        let mut alpha_tex = vec![];
        let textures = bsp
            .textures
            .iter()
            .map(|t| {
                alpha_tex.push(t.name.starts_with('{'));
                match &t.rgba {
                    Some(d) => texture_rgba(gl, t.width, t.height, d, false, true),
                    None => texture_rgba(gl, 16, 16, &crate::util::checker_rgba(16, 16), true, false),
                }
            })
            .collect();
        let lm = bsp.lm_pages.iter().map(|p| texture_rgba(gl, LM_PAGE as u32, LM_PAGE as u32, p, false, false)).collect();
        MapGl { prog: Program::new(gl, VS, FS), mesh, lines: LineRenderer::new(gl), textures, alpha_tex, lm, batches: bsp.batches.clone() }
    }

    pub fn paint(&self, gl: &glow::Context, info: &eframe::egui::PaintCallbackInfo, f: &MapFrame) {
        begin_3d(gl, info, f.clear);
        self.prog.bind(gl);
        self.prog.mat4(gl, "u_mvp", &f.mvp);
        self.prog.i32(gl, "u_tex", 0);
        self.prog.i32(gl, "u_lm", 1);
        self.prog.f32(gl, "u_bright", f.brightness);
        self.mesh.bind(gl);
        let base_flags = (f.textures as i32) | ((f.lightmaps as i32) << 1);
        unsafe {
            gl.enable(glow::CULL_FACE);
            gl.cull_face(glow::BACK);
            gl.front_face(glow::CW);
            for pass in 0..3u8 {
                match pass {
                    0 => {
                        gl.disable(glow::BLEND);
                        gl.depth_mask(true);
                    }
                    1 => {
                        gl.enable(glow::BLEND);
                        gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
                        gl.depth_mask(false);
                    }
                    _ => {
                        gl.enable(glow::BLEND);
                        gl.blend_func(glow::SRC_ALPHA, glow::ONE);
                        gl.depth_mask(false);
                    }
                }
                let mut cur_model = usize::MAX;
                for b in &self.batches {
                    let Some(md) = f.models.get(b.model) else { continue };
                    if !md.visible || md.blend != pass || f.hidden_tex.get(b.texture).copied().unwrap_or(false) {
                        continue;
                    }
                    if cur_model != b.model {
                        cur_model = b.model;
                        self.prog.vec3(gl, "u_offset", md.offset);
                        self.prog.vec4(gl, "u_color", [md.color[0], md.color[1], md.color[2], md.alpha]);
                    }
                    let mut flags = base_flags;
                    if self.alpha_tex.get(b.texture).copied().unwrap_or(false) {
                        flags |= 4;
                    }
                    self.prog.i32(gl, "u_flags", flags);
                    gl.active_texture(glow::TEXTURE0);
                    gl.bind_texture(glow::TEXTURE_2D, self.textures.get(b.texture).copied());
                    gl.active_texture(glow::TEXTURE1);
                    gl.bind_texture(glow::TEXTURE_2D, self.lm.get(b.lm_page).copied());
                    gl.draw_arrays(glow::TRIANGLES, b.start as i32, b.count as i32);
                }
            }
            gl.disable(glow::BLEND);
            gl.depth_mask(true);
            gl.disable(glow::CULL_FACE);
            if f.wireframe {
                gl.polygon_mode(glow::FRONT_AND_BACK, glow::LINE);
                gl.enable(glow::POLYGON_OFFSET_LINE);
                gl.polygon_offset(-1.0, -1.0);
                gl.enable(glow::BLEND);
                gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
                self.prog.i32(gl, "u_flags", 8);
                self.prog.vec4(gl, "u_color", [1.0, 1.0, 1.0, 0.35]);
                let mut cur_model = usize::MAX;
                for b in &self.batches {
                    let Some(md) = f.models.get(b.model) else { continue };
                    if !md.visible || f.hidden_tex.get(b.texture).copied().unwrap_or(false) {
                        continue;
                    }
                    if cur_model != b.model {
                        cur_model = b.model;
                        self.prog.vec3(gl, "u_offset", md.offset);
                    }
                    gl.draw_arrays(glow::TRIANGLES, b.start as i32, b.count as i32);
                }
                gl.disable(glow::POLYGON_OFFSET_LINE);
                gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);
            }
        }
        self.lines.draw(gl, &f.mvp, &f.lines, true, 1.0);
        self.lines.draw(gl, &f.mvp, &f.overlay, false, 1.0);
        end_3d(gl);
    }

    pub fn destroy(&self, gl: &glow::Context) {
        self.prog.destroy(gl);
        self.mesh.destroy(gl);
        self.lines.destroy(gl);
        unsafe {
            for t in self.textures.iter().chain(self.lm.iter()) {
                gl.delete_texture(*t);
            }
        }
    }
}
