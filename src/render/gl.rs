//! Small glow helpers: shader programs, textures, dynamic line buffers.

use eframe::glow::{self, HasContext};
use glam::{Mat4, Vec3};

pub struct Program {
    pub id: glow::Program,
}

impl Program {
    pub fn new(gl: &glow::Context, vs: &str, fs: &str) -> Program {
        unsafe {
            let p = gl.create_program().expect("create program");
            let mut shaders = vec![];
            for (kind, src) in [(glow::VERTEX_SHADER, vs), (glow::FRAGMENT_SHADER, fs)] {
                let s = gl.create_shader(kind).expect("create shader");
                gl.shader_source(s, &format!("#version 330 core\n{src}"));
                gl.compile_shader(s);
                if !gl.get_shader_compile_status(s) {
                    panic!("shader compile error: {}", gl.get_shader_info_log(s));
                }
                gl.attach_shader(p, s);
                shaders.push(s);
            }
            gl.link_program(p);
            if !gl.get_program_link_status(p) {
                panic!("program link error: {}", gl.get_program_info_log(p));
            }
            for s in shaders {
                gl.detach_shader(p, s);
                gl.delete_shader(s);
            }
            Program { id: p }
        }
    }
    pub fn bind(&self, gl: &glow::Context) {
        unsafe { gl.use_program(Some(self.id)) }
    }
    fn loc(&self, gl: &glow::Context, name: &str) -> Option<glow::UniformLocation> {
        unsafe { gl.get_uniform_location(self.id, name) }
    }
    pub fn mat4(&self, gl: &glow::Context, name: &str, m: &Mat4) {
        unsafe { gl.uniform_matrix_4_f32_slice(self.loc(gl, name).as_ref(), false, &m.to_cols_array()) }
    }
    pub fn vec3(&self, gl: &glow::Context, name: &str, v: Vec3) {
        unsafe { gl.uniform_3_f32(self.loc(gl, name).as_ref(), v.x, v.y, v.z) }
    }
    pub fn vec4(&self, gl: &glow::Context, name: &str, v: [f32; 4]) {
        unsafe { gl.uniform_4_f32(self.loc(gl, name).as_ref(), v[0], v[1], v[2], v[3]) }
    }
    pub fn f32(&self, gl: &glow::Context, name: &str, v: f32) {
        unsafe { gl.uniform_1_f32(self.loc(gl, name).as_ref(), v) }
    }
    pub fn i32(&self, gl: &glow::Context, name: &str, v: i32) {
        unsafe { gl.uniform_1_i32(self.loc(gl, name).as_ref(), v) }
    }
    pub fn destroy(&self, gl: &glow::Context) {
        unsafe { gl.delete_program(self.id) }
    }
}

pub fn texture_rgba(gl: &glow::Context, w: u32, h: u32, rgba: &[u8], nearest: bool, mipmaps: bool) -> glow::Texture {
    unsafe {
        let t = gl.create_texture().expect("create texture");
        gl.bind_texture(glow::TEXTURE_2D, Some(t));
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
        gl.tex_image_2d(glow::TEXTURE_2D, 0, glow::RGBA8 as i32, w as i32, h as i32, 0, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelUnpackData::Slice(Some(rgba)));
        let mag = if nearest { glow::NEAREST } else { glow::LINEAR };
        let min = if mipmaps {
            if nearest {
                glow::NEAREST_MIPMAP_LINEAR
            } else {
                glow::LINEAR_MIPMAP_LINEAR
            }
        } else {
            mag
        };
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, mag as i32);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, min as i32);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::REPEAT as i32);
        gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::REPEAT as i32);
        if mipmaps {
            gl.generate_mipmap(glow::TEXTURE_2D);
        }
        t
    }
}

/// A vertex array + buffer with interleaved float attributes.
pub struct Mesh {
    pub vao: glow::VertexArray,
    pub vbo: glow::Buffer,
    pub stride: i32,
}

impl Mesh {
    /// `layout` = component counts of each float attribute, in order.
    pub fn new(gl: &glow::Context, layout: &[i32]) -> Mesh {
        unsafe {
            let vao = gl.create_vertex_array().unwrap();
            let vbo = gl.create_buffer().unwrap();
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            let stride: i32 = layout.iter().sum::<i32>() * 4;
            let mut off = 0;
            for (i, &n) in layout.iter().enumerate() {
                gl.enable_vertex_attrib_array(i as u32);
                gl.vertex_attrib_pointer_f32(i as u32, n, glow::FLOAT, false, stride, off);
                off += n * 4;
            }
            gl.bind_vertex_array(None);
            Mesh { vao, vbo, stride }
        }
    }
    pub fn upload(&self, gl: &glow::Context, data: &[f32], dynamic: bool) {
        unsafe {
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
            let bytes = std::slice::from_raw_parts(data.as_ptr() as *const u8, std::mem::size_of_val(data));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, if dynamic { glow::STREAM_DRAW } else { glow::STATIC_DRAW });
        }
    }
    pub fn upload_bytes(&self, gl: &glow::Context, bytes: &[u8]) {
        unsafe {
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STATIC_DRAW);
        }
    }
    pub fn bind(&self, gl: &glow::Context) {
        unsafe { gl.bind_vertex_array(Some(self.vao)) }
    }
    pub fn destroy(&self, gl: &glow::Context) {
        unsafe {
            gl.delete_vertex_array(self.vao);
            gl.delete_buffer(self.vbo);
        }
    }
}

pub const LINE_VS: &str = r#"
layout(location=0) in vec3 a_pos;
layout(location=1) in vec4 a_col;
uniform mat4 u_mvp;
out vec4 v_col;
void main() { v_col = a_col; gl_Position = u_mvp * vec4(a_pos, 1.0); gl_PointSize = 6.0; }
"#;
pub const LINE_FS: &str = r#"
in vec4 v_col;
out vec4 o_col;
void main() { o_col = v_col; }
"#;

/// Accumulates colored line segments.
#[derive(Default, Clone)]
pub struct Lines {
    pub data: Vec<f32>,
}

impl Lines {
    pub fn line(&mut self, a: Vec3, b: Vec3, c: [f32; 4]) {
        self.data.extend_from_slice(&[a.x, a.y, a.z, c[0], c[1], c[2], c[3], b.x, b.y, b.z, c[0], c[1], c[2], c[3]]);
    }
    pub fn count(&self) -> i32 {
        (self.data.len() / 7) as i32
    }
    /// Oriented box given by 8 corners (as produced by `box_corners`).
    pub fn boxed(&mut self, p: &[Vec3; 8], c: [f32; 4]) {
        const E: [(usize, usize); 12] = [(0, 1), (1, 3), (3, 2), (2, 0), (4, 5), (5, 7), (7, 6), (6, 4), (0, 4), (1, 5), (2, 6), (3, 7)];
        for (a, b) in E {
            self.line(p[a], p[b], c);
        }
    }
    pub fn aabb(&mut self, min: Vec3, max: Vec3, c: [f32; 4]) {
        self.boxed(&box_corners(min, max, &Mat4::IDENTITY), c);
    }
}

pub fn box_corners(min: Vec3, max: Vec3, m: &Mat4) -> [Vec3; 8] {
    let mut out = [Vec3::ZERO; 8];
    for (i, o) in out.iter_mut().enumerate() {
        let p = Vec3::new(if i & 1 != 0 { max.x } else { min.x }, if i & 2 != 0 { max.y } else { min.y }, if i & 4 != 0 { max.z } else { min.z });
        *o = m.transform_point3(p);
    }
    out
}

/// Sets up viewport/scissor/depth for a 3D paint callback and clears the area.
pub fn begin_3d(gl: &glow::Context, info: &eframe::egui::PaintCallbackInfo, clear: [f32; 3]) {
    let vp = info.viewport_in_pixels();
    let clip = info.clip_rect_in_pixels();
    unsafe {
        gl.viewport(vp.left_px, vp.from_bottom_px, vp.width_px, vp.height_px);
        gl.enable(glow::SCISSOR_TEST);
        // scissor = viewport ∩ clip rect, so we never paint over the surrounding UI
        let x0 = vp.left_px.max(clip.left_px);
        let y0 = vp.from_bottom_px.max(clip.from_bottom_px);
        let x1 = (vp.left_px + vp.width_px).min(clip.left_px + clip.width_px);
        let y1 = (vp.from_bottom_px + vp.height_px).min(clip.from_bottom_px + clip.height_px);
        gl.scissor(x0, y0, (x1 - x0).max(0), (y1 - y0).max(0));
        gl.clear_color(clear[0], clear[1], clear[2], 1.0);
        gl.depth_mask(true);
        gl.clear_depth_f32(1.0);
        gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
        gl.enable(glow::DEPTH_TEST);
        gl.depth_func(glow::LEQUAL);
        gl.disable(glow::CULL_FACE);
        gl.disable(glow::BLEND);
    }
}

pub fn end_3d(gl: &glow::Context) {
    unsafe {
        gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);
        gl.disable(glow::DEPTH_TEST);
        gl.disable(glow::CULL_FACE);
        gl.depth_mask(true);
        gl.enable(glow::BLEND);
        gl.bind_vertex_array(None);
        gl.use_program(None);
        gl.active_texture(glow::TEXTURE1);
        gl.bind_texture(glow::TEXTURE_2D, None);
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, None);
    }
}

pub struct LineRenderer {
    pub prog: Program,
    pub mesh: Mesh,
}

impl LineRenderer {
    pub fn new(gl: &glow::Context) -> Self {
        Self { prog: Program::new(gl, LINE_VS, LINE_FS), mesh: Mesh::new(gl, &[3, 4]) }
    }
    pub fn draw(&self, gl: &glow::Context, mvp: &Mat4, lines: &Lines, depth_test: bool, width: f32) {
        if lines.data.is_empty() {
            return;
        }
        unsafe {
            if depth_test {
                gl.enable(glow::DEPTH_TEST);
            } else {
                gl.disable(glow::DEPTH_TEST);
            }
            gl.enable(glow::BLEND);
            gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
            gl.line_width(width);
        }
        self.prog.bind(gl);
        self.prog.mat4(gl, "u_mvp", mvp);
        self.mesh.upload(gl, &lines.data, true);
        self.mesh.bind(gl);
        unsafe {
            gl.draw_arrays(glow::LINES, 0, lines.count());
            gl.line_width(1.0);
            gl.enable(glow::DEPTH_TEST);
        }
    }
    pub fn destroy(&self, gl: &glow::Context) {
        self.prog.destroy(gl);
        self.mesh.destroy(gl);
    }
}
