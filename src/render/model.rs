//! GPU side of the model viewer. Geometry is skinned on the CPU every frame.

use super::gl::*;
use eframe::glow::{self, HasContext};
use glam::Mat4;

const VS: &str = r#"
layout(location=0) in vec3 a_pos;
layout(location=1) in vec3 a_nrm;
layout(location=2) in vec2 a_uv;
uniform mat4 u_mvp;
uniform mat4 u_view;
out vec3 v_nrm;
out vec2 v_uv;
out vec2 v_chrome;
void main() {
    v_nrm = a_nrm;
    v_uv = a_uv;
    vec3 vn = normalize((u_view * vec4(a_nrm, 0.0)).xyz);
    v_chrome = vn.xy * 0.5 + 0.5;
    gl_Position = u_mvp * vec4(a_pos, 1.0);
}
"#;

const FS: &str = r#"
in vec3 v_nrm;
in vec2 v_uv;
in vec2 v_chrome;
uniform sampler2D u_tex;
uniform int u_flags;      // 1 chrome, 2 fullbright, 4 masked, 8 additive, 16 no texture, 32 no light, 64 flat color
uniform vec3 u_light_dir;
uniform vec4 u_color;
out vec4 o_col;
void main() {
    vec2 uv = (u_flags & 1) != 0 ? v_chrome : v_uv;
    vec4 c = (u_flags & 16) != 0 ? vec4(0.75, 0.75, 0.75, 1.0) : texture(u_tex, uv);
    if ((u_flags & 4) != 0 && c.a < 0.5) discard;
    if ((u_flags & 64) != 0) c = u_color;
    float l = 1.0;
    if ((u_flags & 2) == 0 && (u_flags & 32) == 0) {
        float d = dot(normalize(v_nrm), -u_light_dir);
        // GoldSrc-like half-lambert: ambient + shade
        l = 0.45 + 0.7 * clamp(d * 0.6 + 0.4, 0.0, 1.0);
    }
    o_col = vec4(c.rgb * l, (u_flags & 8) != 0 ? 1.0 : c.a);
}
"#;

pub const F_CHROME: i32 = 1;
pub const F_FULLBRIGHT: i32 = 2;
pub const F_MASKED: i32 = 4;
pub const F_ADDITIVE: i32 = 8;
pub const F_NOTEX: i32 = 16;
pub const F_NOLIGHT: i32 = 32;

#[derive(Clone)]
pub struct Draw {
    pub tex: usize,
    pub flags: i32,
    pub start: i32,
    pub count: i32,
}

#[derive(Clone, Default)]
pub struct ModelFrame {
    /// pos3 nrm3 uv2
    pub verts: Vec<f32>,
    pub draws: Vec<Draw>,
    pub lines: Lines,
    pub overlay: Lines,
    pub mvp: Mat4,
    pub view: Mat4,
    pub clear: [f32; 3],
    pub wireframe: bool,
    pub solid: bool,
    pub light_dir: glam::Vec3,
}

pub struct ModelGl {
    prog: Program,
    mesh: Mesh,
    lines: LineRenderer,
    textures: Vec<glow::Texture>,
    white: glow::Texture,
}

impl ModelGl {
    pub fn new(gl: &glow::Context, textures: &[(u32, u32, &[u8])]) -> Self {
        let tex = textures.iter().map(|(w, h, d)| texture_rgba(gl, *w, *h, d, false, true)).collect();
        ModelGl {
            prog: Program::new(gl, VS, FS),
            mesh: Mesh::new(gl, &[3, 3, 2]),
            lines: LineRenderer::new(gl),
            textures: tex,
            white: texture_rgba(gl, 1, 1, &[255, 255, 255, 255], true, false),
        }
    }

    pub fn paint(&self, gl: &glow::Context, info: &eframe::egui::PaintCallbackInfo, f: &ModelFrame) {
        begin_3d(gl, info, f.clear);
        // grid & helpers first (depth tested)
        self.lines.draw(gl, &f.mvp, &f.lines, true, 1.0);
        if !f.verts.is_empty() {
            self.mesh.upload(gl, &f.verts, true);
            self.mesh.bind(gl);
            self.prog.bind(gl);
            self.prog.mat4(gl, "u_mvp", &f.mvp);
            self.prog.mat4(gl, "u_view", &f.view);
            self.prog.vec3(gl, "u_light_dir", f.light_dir);
            self.prog.i32(gl, "u_tex", 0);
            unsafe {
                gl.active_texture(glow::TEXTURE0);
                if f.solid {
                    // opaque pass, then additive pass
                    for pass in 0..2 {
                        for d in &f.draws {
                            let additive = d.flags & F_ADDITIVE != 0;
                            if (pass == 0) == additive {
                                continue;
                            }
                            if additive {
                                gl.enable(glow::BLEND);
                                gl.blend_func(glow::ONE, glow::ONE);
                                gl.depth_mask(false);
                            } else {
                                gl.disable(glow::BLEND);
                                gl.depth_mask(true);
                            }
                            gl.bind_texture(glow::TEXTURE_2D, Some(*self.textures.get(d.tex).unwrap_or(&self.white)));
                            self.prog.i32(gl, "u_flags", d.flags);
                            gl.draw_arrays(glow::TRIANGLES, d.start, d.count);
                        }
                    }
                    gl.depth_mask(true);
                    gl.disable(glow::BLEND);
                }
                if f.wireframe {
                    gl.polygon_mode(glow::FRONT_AND_BACK, glow::LINE);
                    gl.enable(glow::POLYGON_OFFSET_LINE);
                    gl.polygon_offset(-1.0, -1.0);
                    self.prog.i32(gl, "u_flags", 64);
                    self.prog.vec4(gl, "u_color", if f.solid { [0.0, 0.0, 0.0, 1.0] } else { [0.85, 0.85, 0.85, 1.0] });
                    for d in &f.draws {
                        gl.draw_arrays(glow::TRIANGLES, d.start, d.count);
                    }
                    gl.disable(glow::POLYGON_OFFSET_LINE);
                    gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);
                }
            }
        }
        // bones etc. on top
        self.lines.draw(gl, &f.mvp, &f.overlay, false, 1.0);
        end_3d(gl);
    }

    pub fn destroy(&self, gl: &glow::Context) {
        self.prog.destroy(gl);
        self.mesh.destroy(gl);
        self.lines.destroy(gl);
        unsafe {
            for t in &self.textures {
                gl.delete_texture(*t);
            }
            gl.delete_texture(self.white);
        }
    }
}
