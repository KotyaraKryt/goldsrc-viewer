//! Studio model viewer: animation playback, bones, hitboxes, attachments, diagnostics.

use super::camera::{project, OrbitCam};
use crate::diag::Diag;
use crate::formats::mdl::{self, Model, Pose};
use crate::formats::mdl_check::{self, hitgroup_name};
use crate::render::gl::box_corners;
use crate::render::model::*;
use eframe::egui::{self, Color32, RichText};
use eframe::glow;
use glam::{EulerRot, Mat4, Vec3};
use std::sync::{Arc, Mutex};

use crate::app::Pane;

pub struct ModelView {
    pub model: Model,
    pub diags: Vec<Diag>,
    gl: Arc<Mutex<Option<ModelGl>>>,
    seq: usize,
    frame: f32,
    playing: bool,
    speed: f32,
    force_loop: bool,
    blend: [f32; 2],
    ctrl: Vec<f32>,
    body: Vec<usize>,
    skin: usize,
    remove_motion: bool,
    show_tex: bool,
    show_light: bool,
    show_solid: bool,
    show_wire: bool,
    show_bones: bool,
    show_bone_names: bool,
    show_hitboxes: bool,
    show_attach: bool,
    show_normals: bool,
    show_grid: bool,
    show_bbox: bool,
    show_eye: bool,
    show_info_diags: bool,
    first_person: bool,
    right_hand: bool,
    cam: OrbitCam,
    bg: [f32; 3],
    selected_bone: Option<usize>,
    hover_bone: Option<usize>,
    selected_hitbox: Option<usize>,
    hover_hitbox: Option<usize>,
    selected_tex: usize,
    selected_diag: Option<usize>,
    /// keyboard navigation happened: scroll the selected list item into view
    nav_scroll: Option<Pane>,
    seq_filter: String,
    nav_pane: Pane,
    requested_pane: Option<Pane>,
    tex_previews: Vec<Option<egui::TextureHandle>>,
    tex_zoom: f32,
    last_pose: Option<Pose>,
    last_mats: Vec<Mat4>,
    bounds: (Vec3, Vec3),
    fitted: bool,
    vert_count_per_bone: Vec<usize>,
    seq_problem: Vec<bool>,
    last_event_flash: Option<(String, f64)>,
}

impl ModelView {
    pub fn new(model: Model, gl: &glow::Context) -> Self {
        let diags = mdl_check::check(&model);
        let tex: Vec<(u32, u32, &[u8])> = model.textures.iter().map(|t| (t.width, t.height, t.rgba.as_slice())).collect();
        let mgl = ModelGl::new(gl, &tex);
        let ctrl = (0..model.controllers.len()).map(|j| model.controller_default(j)).collect();
        let body = vec![0; model.bodyparts.len()];
        let mut vc = vec![0usize; model.bones.len()];
        for bp in &model.bodyparts {
            for sm in &bp.models {
                for &b in &sm.vert_bone {
                    if let Some(c) = vc.get_mut(b as usize) {
                        *c += 1;
                    }
                }
            }
        }
        let mut seq_problem = vec![false; model.sequences.len()];
        for d in &diags {
            if let Some((s, _)) = d.seq {
                if d.severity != crate::diag::Severity::Info {
                    if let Some(x) = seq_problem.get_mut(s) {
                        *x = true;
                    }
                }
            }
        }
        let is_v = mdl_check::model_kind(&model) == mdl_check::Kind::ViewModel;
        let ntex = model.textures.len();
        let mut v = ModelView {
            model,
            diags,
            gl: Arc::new(Mutex::new(Some(mgl))),
            seq: 0,
            frame: 0.0,
            playing: true,
            speed: 1.0,
            force_loop: true,
            blend: [0.5, 0.5],
            ctrl,
            body,
            skin: 0,
            remove_motion: true,
            show_tex: true,
            show_light: true,
            show_solid: true,
            show_wire: false,
            show_bones: false,
            show_bone_names: false,
            show_hitboxes: false,
            show_attach: false,
            show_normals: false,
            show_grid: true,
            show_bbox: false,
            show_eye: false,
            show_info_diags: true,
            first_person: false,
            right_hand: false,
            cam: OrbitCam::default(),
            bg: [0.24, 0.26, 0.30],
            selected_bone: None,
            hover_bone: None,
            selected_hitbox: None,
            hover_hitbox: None,
            selected_tex: 0,
            selected_diag: None,
            nav_scroll: None,
            seq_filter: String::new(),
            nav_pane: Pane::List,
            requested_pane: None,
            tex_previews: vec![None; ntex],
            tex_zoom: 1.0,
            last_pose: None,
            last_mats: vec![],
            bounds: (Vec3::splat(-16.0), Vec3::splat(16.0)),
            fitted: false,
            vert_count_per_bone: vc,
            seq_problem,
            last_event_flash: None,
        };
        if let Ok(dbg) = std::env::var("HLV_SHOW") {
            v.show_bones = dbg.contains("bones");
            v.show_hitboxes = dbg.contains("hitboxes");
            v.show_attach = dbg.contains("attach");
            v.show_bone_names = dbg.contains("names");
            if dbg.contains("problems") {
                v.requested_pane = Some(Pane::Problems);
            }
            if dbg.contains("modeltab") {
                v.requested_pane = Some(Pane::Props);
            }
            if let Some(n) = dbg.split(',').find_map(|x| x.strip_prefix("hb=")).and_then(|x| x.parse::<usize>().ok()) {
                v.selected_hitbox = Some(n);
                v.selected_bone = v.model.hitboxes.get(n).map(|h| h.bone.max(0) as usize);
                v.requested_pane = Some(Pane::Bones);
            }
        }
        if is_v {
            v.first_person = true;
            v.right_hand = true;
            v.cam.fov = 74.0; // CS default fov 90 horizontal ≈ 74 vertical at 4:3
        }
        // idle-ish start sequence for players
        if let Some(i) = v.model.sequences.iter().position(|s| s.label.eq_ignore_ascii_case("idle1")) {
            if v.model.sequences.first().map(|s| s.label.eq_ignore_ascii_case("dummy")).unwrap_or(false) {
                v.seq = i;
            }
        }
        v
    }

    pub fn destroy(&mut self, gl: &glow::Context) {
        if let Some(g) = self.gl.lock().unwrap().take() {
            g.destroy(gl);
        }
    }

    fn fit_camera(&mut self) {
        let (mn, mx) = self.bounds;
        self.cam.target = (mn + mx) * 0.5;
        let r = ((mx - mn).length() * 0.5).max(4.0);
        self.cam.dist = r / (self.cam.fov.to_radians() * 0.5).tan() * 1.15;
        self.cam.yaw = 0.0;
        self.cam.pitch = 0.15;
    }

    fn set_seq(&mut self, s: usize) {
        if s < self.model.sequences.len() {
            self.seq = s;
            self.frame = 0.0;
        }
    }

    fn body_value(&self) -> i32 {
        self.model.bodyparts.iter().zip(&self.body).map(|(bp, &i)| i as i32 * bp.base).sum()
    }

    fn advance(&mut self, dt: f32, now: f64) {
        let Some(sd) = self.model.sequences.get(self.seq) else { return };
        let nf = sd.numframes.max(1) as f32;
        if self.playing && nf > 1.0 {
            let prev = self.frame;
            self.frame += dt * sd.fps.max(0.0) * self.speed;
            // like the GoldSrc client: the cycle is numframes-1 intervals long (last frame == first frame)
            let end = nf - 1.0;
            if self.frame >= end {
                if sd.looping() || self.force_loop {
                    self.frame %= end;
                } else {
                    self.frame = nf - 1.0;
                    self.playing = false;
                }
            }
            // events crossed this tick
            for e in &sd.events {
                let ef = e.frame as f32;
                let crossed = if self.frame >= prev { ef > prev && ef <= self.frame } else { ef > prev || ef <= self.frame };
                if crossed {
                    self.last_event_flash = Some((format!("событие {} «{}» (кадр {})", e.event, e.options, e.frame), now));
                }
            }
        }
    }

    /// Builds GPU frame data from the current animation state.
    fn build_frame(&mut self, aspect: f32) -> (ModelFrame, Mat4) {
        let m = &self.model;
        let adj = m.controller_adj(&self.ctrl);
        let pose = m.calc_pose(self.seq, self.frame, self.blend, &adj, self.remove_motion);
        let mats = m.bone_matrices(&pose);

        let (view, proj) = if self.first_person {
            (Mat4::look_to_rh(Vec3::ZERO, Vec3::X, Vec3::Z), Mat4::perspective_rh_gl(self.cam.fov.to_radians(), aspect, 0.5, 4096.0))
        } else {
            (self.cam.view(), self.cam.proj(aspect))
        };
        let mirror = if self.right_hand { Mat4::from_scale(Vec3::new(1.0, -1.0, 1.0)) } else { Mat4::IDENTITY };
        let mvp = proj * view * mirror;

        let mut f = ModelFrame { mvp, view, clear: self.bg, wireframe: self.show_wire, solid: self.show_solid, light_dir: Vec3::new(-0.3, 0.6, -0.75).normalize(), ..Default::default() };
        let body = self.body_value();
        let skin = self.skin.min(m.skins.len().saturating_sub(1));
        let mut bmin = Vec3::splat(f32::MAX);
        let mut bmax = Vec3::splat(f32::MIN);
        let id = Mat4::IDENTITY;
        for (pi, _bp) in m.bodyparts.iter().enumerate() {
            let smi = self.body.get(pi).copied().unwrap_or_else(|| m.submodel_index(body, pi));
            let Some(sm) = m.bodyparts[pi].models.get(smi) else { continue };
            let tv: Vec<Vec3> = sm.verts.iter().zip(&sm.vert_bone).map(|(v, &b)| mats.get(b as usize).unwrap_or(&id).transform_point3(*v)).collect();
            let tn: Vec<Vec3> = sm.norms.iter().zip(&sm.norm_bone).map(|(n, &b)| mats.get(b as usize).unwrap_or(&id).transform_vector3(*n).normalize_or_zero()).collect();
            for v in &tv {
                bmin = bmin.min(*v);
                bmax = bmax.max(*v);
            }
            for mesh in &sm.meshes {
                let tex_idx = m.skins.get(skin).and_then(|s| s.get(mesh.skinref.max(0) as usize)).map(|&t| t.max(0) as usize).unwrap_or(mesh.skinref.max(0) as usize);
                let tex = m.textures.get(tex_idx);
                let (tw, th) = tex.map(|t| (t.width as f32, t.height as f32)).unwrap_or((64.0, 64.0));
                let tflags = tex.map(|t| t.flags).unwrap_or(0);
                let mut flags = 0;
                if tflags & mdl::NF_CHROME != 0 {
                    flags |= F_CHROME;
                }
                if tflags & mdl::NF_FULLBRIGHT != 0 {
                    flags |= F_FULLBRIGHT;
                }
                if tflags & mdl::NF_MASKED != 0 {
                    flags |= F_MASKED;
                }
                if tflags & mdl::NF_ADDITIVE != 0 {
                    flags |= F_ADDITIVE;
                }
                if !self.show_tex || tex.is_none() {
                    flags |= F_NOTEX;
                }
                if !self.show_light {
                    flags |= F_NOLIGHT;
                }
                let start = (f.verts.len() / 8) as i32;
                for tri in &mesh.tris {
                    for v in tri {
                        let p = tv.get(v.vert as usize).copied().unwrap_or(Vec3::ZERO);
                        let n = tn.get(v.norm as usize).copied().unwrap_or(Vec3::Z);
                        f.verts.extend_from_slice(&[p.x, p.y, p.z, n.x, n.y, n.z, v.s as f32 / tw, v.t as f32 / th]);
                    }
                }
                let count = (f.verts.len() / 8) as i32 - start;
                if count > 0 {
                    f.draws.push(Draw { tex: tex_idx, flags, start, count });
                }
            }
            if self.show_normals {
                for tri in sm.meshes.iter().flat_map(|ms| ms.tris.iter()) {
                    for v in tri {
                        if let (Some(p), Some(n)) = (tv.get(v.vert as usize), tn.get(v.norm as usize)) {
                            f.overlay.line(*p, *p + *n * 2.0, [0.2, 0.9, 1.0, 0.6]);
                        }
                    }
                }
            }
        }
        if bmin.x <= bmax.x {
            self.bounds = (bmin, bmax);
        }

        // grid
        if self.show_grid && !self.first_person {
            let size = ((self.bounds.1 - self.bounds.0).length() * 1.5).max(64.0);
            let step = if size > 400.0 { 32.0 } else if size > 120.0 { 16.0 } else { 8.0 };
            let n = (size / step).ceil() as i32;
            let z = 0.0f32.min(self.bounds.0.z);
            let z = if self.bounds.0.z > -1.0 { self.bounds.0.z.min(0.0) } else { z };
            for i in -n..=n {
                let a = i as f32 * step;
                let e = n as f32 * step;
                let c = if i == 0 { [0.6, 0.6, 0.6, 0.6] } else { [0.5, 0.5, 0.5, 0.25] };
                f.lines.line(Vec3::new(a, -e, z), Vec3::new(a, e, z), c);
                f.lines.line(Vec3::new(-e, a, z), Vec3::new(e, a, z), c);
            }
            f.lines.line(Vec3::ZERO, Vec3::X * 16.0, [1.0, 0.2, 0.2, 1.0]);
            f.lines.line(Vec3::ZERO, Vec3::Y * 16.0, [0.2, 1.0, 0.2, 1.0]);
            f.lines.line(Vec3::ZERO, Vec3::Z * 16.0, [0.3, 0.4, 1.0, 1.0]);
        }
        if self.show_bbox {
            if let Some(sd) = m.sequences.get(self.seq) {
                f.lines.aabb(sd.bbmin, sd.bbmax, [1.0, 1.0, 0.3, 0.8]);
            }
            if (m.bbmax - m.bbmin).length() > 0.0 {
                f.lines.aabb(m.bbmin, m.bbmax, [0.3, 1.0, 1.0, 0.6]);
            }
        }
        if self.show_eye {
            let e = m.eyepos;
            f.overlay.line(e - Vec3::X * 3.0, e + Vec3::X * 3.0, [1.0, 0.4, 1.0, 1.0]);
            f.overlay.line(e - Vec3::Y * 3.0, e + Vec3::Y * 3.0, [1.0, 0.4, 1.0, 1.0]);
            f.overlay.line(e - Vec3::Z * 3.0, e + Vec3::Z * 3.0, [1.0, 0.4, 1.0, 1.0]);
            f.overlay.line(e, e + Vec3::X * 12.0, [1.0, 0.4, 1.0, 1.0]);
        }

        let bone_problem: Vec<bool> = (0..m.bones.len()).map(|b| self.diags.iter().any(|d| d.bone == Some(b) && d.severity != crate::diag::Severity::Info)).collect();
        if self.show_bones {
            for (i, b) in m.bones.iter().enumerate() {
                let p = mats[i].w_axis.truncate();
                let sel = self.selected_bone == Some(i);
                let hov = self.hover_bone == Some(i);
                let col = if sel {
                    [1.0, 1.0, 0.0, 1.0]
                } else if hov {
                    [1.0, 0.7, 0.2, 1.0]
                } else if bone_problem[i] {
                    [1.0, 0.25, 0.25, 1.0]
                } else {
                    [0.3, 0.8, 1.0, 0.9]
                };
                if b.parent >= 0 && (b.parent as usize) < mats.len() {
                    let pp = mats[b.parent as usize].w_axis.truncate();
                    f.overlay.line(pp, p, col);
                }
                let s = if sel { 1.5 } else { 0.6 };
                f.overlay.line(p - Vec3::X * s, p + Vec3::X * s, col);
                f.overlay.line(p - Vec3::Y * s, p + Vec3::Y * s, col);
                f.overlay.line(p - Vec3::Z * s, p + Vec3::Z * s, col);
                if sel {
                    // local axes of selected bone
                    let mx = mats[i];
                    f.overlay.line(p, p + mx.x_axis.truncate().normalize() * 6.0, [1.0, 0.2, 0.2, 1.0]);
                    f.overlay.line(p, p + mx.y_axis.truncate().normalize() * 6.0, [0.2, 1.0, 0.2, 1.0]);
                    f.overlay.line(p, p + mx.z_axis.truncate().normalize() * 6.0, [0.3, 0.4, 1.0, 1.0]);
                }
            }
        }
        if self.show_hitboxes {
            for (i, h) in m.hitboxes.iter().enumerate() {
                let Some(bm) = mats.get(h.bone.max(0) as usize) else { continue };
                let c = hitgroup_color(h.group);
                let sel = self.selected_hitbox == Some(i);
                let hov = self.hover_hitbox == Some(i);
                let dim = self.selected_hitbox.is_some() && !sel;
                let col = if sel {
                    [1.0, 1.0, 0.0, 1.0]
                } else if hov {
                    [1.0, 0.75, 0.3, 1.0]
                } else if dim {
                    [c[0], c[1], c[2], 0.35]
                } else {
                    [c[0], c[1], c[2], 0.9]
                };
                f.overlay.boxed(&box_corners(h.min, h.max, bm), col);
                if sel {
                    // thicker look: two extra nested outlines + face diagonals
                    let e = (h.max - h.min) * 0.02;
                    f.overlay.boxed(&box_corners(h.min - e, h.max + e, bm), col);
                    f.overlay.boxed(&box_corners(h.min + e, h.max - e, bm), col);
                    let p = box_corners(h.min, h.max, bm);
                    for (a, b) in [(0, 3), (1, 2), (4, 7), (5, 6), (0, 5), (1, 4), (2, 7), (3, 6), (0, 6), (2, 4), (1, 7), (3, 5)] {
                        f.overlay.line(p[a], p[b], [1.0, 1.0, 0.0, 0.35]);
                    }
                }
            }
        }
        if self.show_attach {
            for a in &m.attachments {
                let Some(bm) = mats.get(a.bone.max(0) as usize) else { continue };
                let p = bm.transform_point3(a.org);
                let c = [1.0, 0.3, 1.0, 1.0];
                f.overlay.line(p - Vec3::X * 2.0, p + Vec3::X * 2.0, c);
                f.overlay.line(p - Vec3::Y * 2.0, p + Vec3::Y * 2.0, c);
                f.overlay.line(p - Vec3::Z * 2.0, p + Vec3::Z * 2.0, c);
                f.overlay.line(bm.w_axis.truncate(), p, [1.0, 0.3, 1.0, 0.4]);
            }
        }
        self.last_mats = mats;
        self.last_pose = Some(pose);
        (f, mvp)
    }

    pub fn tick(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let dt = ctx.input(|i| i.stable_dt).min(0.1);
        self.advance(dt, now);
    }

    pub fn take_requested_pane(&mut self) -> Option<Pane> {
        self.requested_pane.take()
    }

    pub fn pane_ui(&mut self, ui: &mut egui::Ui, pane: Pane) {
        let now = ui.input(|i| i.time);
        match pane {
            Pane::Viewport => self.viewport(ui, now),
            Pane::Timeline => self.timeline(ui),
            Pane::List => self.anim_tab(ui),
            Pane::Bones => self.bones_tab(ui),
            Pane::Props => self.model_tab(ui),
            Pane::Textures => self.textures_tab(ui),
            Pane::Problems => {
                let scroll = self.nav_scroll == Some(Pane::Problems);
                if let Some(i) = super::diag_list(ui, &self.diags, &mut self.show_info_diags, self.selected_diag, scroll) {
                    self.goto_diag(i);
                }
            }
            _ => {}
        }
        if self.nav_scroll == Some(pane) {
            self.nav_scroll = None;
        }
    }

    pub fn shortcuts(&mut self, ctx: &egui::Context, pane: Pane, files_use_arrows: bool) {
        self.nav_pane = pane;
        if ctx.text_edit_focused() {
            return;
        }
        let mut nav = None;
        ctx.input(|i| {
            use egui::Key;
            if i.key_pressed(Key::Space) {
                self.playing = !self.playing;
            }
            let nf = self.model.num_frames(self.seq) as f32;
            if !files_use_arrows && !i.modifiers.alt && i.key_pressed(Key::ArrowRight) {
                self.playing = false;
                self.frame = (self.frame.floor() + 1.0) % nf;
            }
            if !files_use_arrows && !i.modifiers.alt && i.key_pressed(Key::ArrowLeft) {
                self.playing = false;
                self.frame = (self.frame.floor() - 1.0).rem_euclid(nf);
            }
            let dy = i.key_pressed(Key::ArrowDown) as i32 - i.key_pressed(Key::ArrowUp) as i32;
            if dy != 0 && !files_use_arrows {
                nav = Some((dy, i.modifiers.shift));
            }
            if i.key_pressed(Key::B) {
                self.show_bones = !self.show_bones;
            }
            if i.key_pressed(Key::H) {
                self.show_hitboxes = !self.show_hitboxes;
            }
            if i.key_pressed(Key::W) {
                self.show_wire = !self.show_wire;
            }
            if i.key_pressed(Key::N) {
                self.show_bone_names = !self.show_bone_names;
            }
            if i.key_pressed(Key::T) {
                self.show_tex = !self.show_tex;
            }
            if i.key_pressed(Key::F) {
                self.fitted = false;
            }
            if i.key_pressed(Key::Escape) {
                self.selected_hitbox = None;
                self.selected_bone = None;
            }
        });
        if let Some((dy, shift)) = nav {
            self.vertical_nav(dy, shift);
        }
    }

    fn viewport(&mut self, ui: &mut egui::Ui, now: f64) {
        let rect = ui.available_rect_before_wrap();
        let resp = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        if !self.fitted {
            // compute bounds once from the current pose
            let _ = self.build_frame(1.0);
            self.fit_camera();
            self.fitted = true;
        }
        if !self.first_person {
            if resp.dragged_by(egui::PointerButton::Primary) {
                let d = resp.drag_delta();
                self.cam.rotate(d.x, d.y);
            }
            if resp.dragged_by(egui::PointerButton::Secondary) || resp.dragged_by(egui::PointerButton::Middle) {
                let d = resp.drag_delta();
                self.cam.pan(d.x, d.y);
            }
            if resp.hovered() {
                let s = ui.input(|i| i.smooth_scroll_delta.y);
                if s != 0.0 {
                    self.cam.zoom(s);
                }
            }
            if resp.double_clicked() {
                self.fit_camera();
            }
        }
        let aspect = rect.width() / rect.height().max(1.0);
        let (frame, mvp) = self.build_frame(aspect);

        // picking: bone joints (when bones are shown) first, then hitboxes by ray
        self.hover_bone = None;
        self.hover_hitbox = None;
        if let Some(hp) = resp.hover_pos() {
            if self.show_bones {
                let mut best = (14.0f32, None);
                for (i, m) in self.last_mats.iter().enumerate() {
                    if let Some(sp) = project(&mvp, m.w_axis.truncate(), rect) {
                        let d = sp.distance(hp);
                        if d < best.0 {
                            best = (d, Some(i));
                        }
                    }
                }
                self.hover_bone = best.1;
            }
            if self.hover_bone.is_none() && self.show_hitboxes {
                self.hover_hitbox = self.pick_hitbox(&mvp, rect, hp);
            }
            if resp.clicked() {
                if let Some(b) = self.hover_bone {
                    self.selected_bone = Some(b);
                    self.selected_hitbox = None;
                    self.requested_pane = Some(Pane::Bones);
                    self.nav_scroll = Some(Pane::Bones);
                } else if let Some(h) = self.hover_hitbox {
                    self.selected_hitbox = Some(h);
                    self.selected_bone = Some(self.model.hitboxes[h].bone.max(0) as usize);
                    self.requested_pane = Some(Pane::Bones);
                    self.nav_scroll = Some(Pane::Bones);
                } else if self.show_hitboxes || self.show_bones {
                    self.selected_hitbox = None;
                }
            }
        }

        let gl = self.gl.clone();
        let frame = Arc::new(frame);
        let cb = eframe::egui_glow::CallbackFn::new(move |info, painter| {
            if let Some(g) = gl.lock().unwrap().as_ref() {
                g.paint(painter.gl(), &info, &frame);
            }
        });
        ui.painter().add(egui::PaintCallback { rect, callback: Arc::new(cb) });

        // labels
        let painter = ui.painter_at(rect);
        if self.show_bones {
            for (i, m) in self.last_mats.iter().enumerate() {
                let show = self.show_bone_names || self.selected_bone == Some(i) || self.hover_bone == Some(i);
                if !show {
                    continue;
                }
                if let Some(sp) = project(&mvp, m.w_axis.truncate(), rect) {
                    let col = if self.selected_bone == Some(i) { Color32::YELLOW } else { Color32::from_rgb(200, 230, 255) };
                    painter.text(sp + egui::vec2(6.0, -6.0), egui::Align2::LEFT_BOTTOM, format!("{} {}", i, self.model.bones[i].name), egui::FontId::proportional(12.0), col);
                }
            }
        }
        if self.show_attach {
            for (i, a) in self.model.attachments.iter().enumerate() {
                if let Some(bm) = self.last_mats.get(a.bone.max(0) as usize) {
                    if let Some(sp) = project(&mvp, bm.transform_point3(a.org), rect) {
                        painter.text(sp + egui::vec2(5.0, 5.0), egui::Align2::LEFT_TOP, format!("att{i} {}", a.name), egui::FontId::proportional(11.0), Color32::from_rgb(255, 120, 255));
                    }
                }
            }
        }
        if self.show_hitboxes {
            for (i, col) in [(self.selected_hitbox, Color32::YELLOW), (self.hover_hitbox, Color32::from_rgb(255, 190, 80))] {
                let Some(i) = i else { continue };
                let Some(h) = self.model.hitboxes.get(i) else { continue };
                let Some(bm) = self.last_mats.get(h.bone.max(0) as usize) else { continue };
                if let Some(sp) = project(&mvp, bm.transform_point3((h.min + h.max) * 0.5), rect) {
                    let bone = self.model.bones.get(h.bone.max(0) as usize).map(|b| b.name.as_str()).unwrap_or("?");
                    painter.text(sp, egui::Align2::CENTER_CENTER, format!("hitbox {i} · {} · {bone}", hitgroup_name(h.group)), egui::FontId::proportional(12.0), col);
                }
            }
        }
        // HUD
        let sd = self.model.sequences.get(self.seq);
        let hud = format!(
            "{}  кадр {:.1}/{}  ⏱ {}  {}",
            sd.map(|s| s.label.as_str()).unwrap_or("-"),
            self.frame,
            self.model.num_frames(self.seq).saturating_sub(1),
            sd.map(|s| time_text(s, self.frame, self.speed)).unwrap_or_default(),
            if self.first_person { "[вид из глаз]" } else { "" }
        );
        painter.text(rect.left_top() + egui::vec2(8.0, 8.0), egui::Align2::LEFT_TOP, hud, egui::FontId::monospace(13.0), Color32::WHITE);
        let errs = self.diags.iter().filter(|d| d.severity == crate::diag::Severity::Error).count();
        let warns = self.diags.iter().filter(|d| d.severity == crate::diag::Severity::Warning).count();
        if errs + warns > 0 {
            let r = painter.text(
                rect.left_top() + egui::vec2(8.0, 28.0),
                egui::Align2::LEFT_TOP,
                format!("⛔ {errs}  ⚠ {warns} — открыть «Проблемы»"),
                egui::FontId::proportional(13.0),
                if errs > 0 { Color32::from_rgb(255, 110, 110) } else { Color32::from_rgb(255, 200, 60) },
            );
            if ui.input(|i| i.pointer.primary_clicked()) && ui.input(|i| i.pointer.interact_pos()).map(|p| r.contains(p)).unwrap_or(false) {
                self.requested_pane = Some(Pane::Problems);
            }
        }
        painter.text(
            rect.left_bottom() + egui::vec2(8.0, -8.0),
            egui::Align2::LEFT_BOTTOM,
            format!("ЛКМ — вращать / выбрать кость или хитбокс, ПКМ/СКМ — двигать, колесо — zoom | Пробел — пауза, ⬅/➡ — кадры, {} | B кости, H хитбоксы, N имена, W сетка, T текстуры, F центр, Esc — снять выбор", self.nav_hint()),
            egui::FontId::proportional(11.0),
            Color32::from_white_alpha(140),
        );
        if let Some((txt, t)) = &self.last_event_flash {
            if now - t < 1.0 {
                painter.text(rect.right_top() + egui::vec2(-8.0, 8.0), egui::Align2::RIGHT_TOP, format!("⚡ {txt}"), egui::FontId::proportional(13.0), Color32::from_rgb(255, 220, 80));
            }
        }
        if self.playing {
            ui.ctx().request_repaint();
        }
    }

    /// Ray-casts the mouse position against the oriented hitboxes; returns the smallest box hit.
    fn pick_hitbox(&self, mvp: &Mat4, rect: egui::Rect, p: egui::Pos2) -> Option<usize> {
        let x = (p.x - rect.left()) / rect.width() * 2.0 - 1.0;
        let y = 1.0 - (p.y - rect.top()) / rect.height() * 2.0;
        let inv = mvp.inverse();
        let near = inv.project_point3(Vec3::new(x, y, -1.0));
        let far = inv.project_point3(Vec3::new(x, y, 1.0));
        let mut best: Option<(f32, usize)> = None;
        for (i, h) in self.model.hitboxes.iter().enumerate() {
            let Some(bm) = self.last_mats.get(h.bone.max(0) as usize) else { continue };
            let ib = bm.inverse();
            let o = ib.transform_point3(near);
            let d = ib.transform_point3(far) - o;
            // slab test in hitbox space, t in [0,1] along near..far
            let (mut t0, mut t1) = (0.0f32, 1.0f32);
            let mut hit = true;
            for k in 0..3 {
                if d[k].abs() < 1e-9 {
                    if o[k] < h.min[k] || o[k] > h.max[k] {
                        hit = false;
                        break;
                    }
                } else {
                    let a = (h.min[k] - o[k]) / d[k];
                    let b = (h.max[k] - o[k]) / d[k];
                    t0 = t0.max(a.min(b));
                    t1 = t1.min(a.max(b));
                    if t0 > t1 {
                        hit = false;
                        break;
                    }
                }
            }
            // among boxes under the cursor prefer the smallest (big shield/body boxes enclose others)
            let vol = (h.max - h.min).abs().element_product();
            if hit && best.map(|(v, _)| vol < v).unwrap_or(true) {
                best = Some((vol, i));
            }
        }
        best.map(|(_, i)| i)
    }

    fn goto_diag(&mut self, i: usize) {
        let Some(d) = self.diags.get(i).cloned() else { return };
        self.selected_diag = Some(i);
        if let Some((s, f)) = d.seq {
            self.seq = s;
            self.frame = f as f32;
            self.playing = false;
        }
        if let Some(b) = d.bone {
            self.selected_bone = Some(b);
            self.show_bones = true;
        }
    }

    /// ⬆/⬇ act on the list of the current tab.
    fn vertical_nav(&mut self, dir: i32, shift: bool) {
        let step = |cur: Option<usize>, n: usize| -> Option<usize> {
            if n == 0 {
                return None;
            }
            Some(match cur {
                None => if dir > 0 { 0 } else { n - 1 },
                Some(c) => (c as i64 + dir as i64).rem_euclid(n as i64) as usize,
            })
        };
        self.nav_scroll = Some(self.nav_pane);
        match self.nav_pane {
            Pane::List => {
                if let Some(s) = step(Some(self.seq), self.model.sequences.len()) {
                    self.seq = s;
                    self.frame = 0.0;
                }
            }
            Pane::Bones => {
                if shift || self.model.hitboxes.is_empty() {
                    self.selected_bone = step(self.selected_bone, self.model.bones.len());
                    self.selected_hitbox = None;
                    self.show_bones = true;
                } else {
                    self.selected_hitbox = step(self.selected_hitbox, self.model.hitboxes.len());
                    if let Some(h) = self.selected_hitbox {
                        self.selected_bone = Some(self.model.hitboxes[h].bone.max(0) as usize);
                    }
                    self.show_hitboxes = true;
                }
            }
            Pane::Props => {
                if self.model.skins.len() > 1 {
                    self.skin = step(Some(self.skin), self.model.skins.len()).unwrap_or(0);
                } else if let Some(pi) = self.model.bodyparts.iter().position(|b| b.models.len() > 1) {
                    self.body[pi] = step(Some(self.body[pi]), self.model.bodyparts[pi].models.len()).unwrap_or(0);
                }
            }
            Pane::Textures => {
                self.selected_tex = step(Some(self.selected_tex), self.model.textures.len()).unwrap_or(0);
            }
            Pane::Problems => {
                let visible: Vec<usize> = (0..self.diags.len()).filter(|&i| self.show_info_diags || self.diags[i].severity != crate::diag::Severity::Info).collect();
                let pos = self.selected_diag.and_then(|d| visible.iter().position(|&x| x == d));
                if let Some(p) = step(pos, visible.len()) {
                    self.goto_diag(visible[p]);
                }
            }
            _ => {}
        }
    }

    fn nav_hint(&self) -> &'static str {
        match self.nav_pane {
            Pane::List => "⬆/⬇ — анимации",
            Pane::Bones if self.model.hitboxes.is_empty() => "⬆/⬇ — кости",
            Pane::Bones => "⬆/⬇ — хитбоксы, Shift+⬆/⬇ — кости",
            Pane::Props => "⬆/⬇ — скины / части тела",
            Pane::Textures => "⬆/⬇ — текстуры",
            Pane::Problems => "⬆/⬇ — проблемы",
            _ => "",
        }
    }

    fn timeline(&mut self, ui: &mut egui::Ui) {
        let nf = self.model.num_frames(self.seq);
        ui.horizontal_wrapped(|ui| {
            if ui.button(if self.playing { "⏸" } else { "▶" }).on_hover_text("Пробел").clicked() {
                self.playing = !self.playing;
                if self.playing && self.frame >= nf as f32 - 1.0 {
                    self.frame = 0.0;
                }
            }
            if ui.button("⏮").clicked() {
                self.frame = 0.0;
            }
            if ui.button("◀").on_hover_text("Кадр назад (стрелка влево)").clicked() {
                self.playing = false;
                self.frame = (self.frame.floor() - 1.0).rem_euclid(nf as f32);
            }
            if ui.button("▶|").on_hover_text("Кадр вперёд (стрелка вправо)").clicked() {
                self.playing = false;
                self.frame = (self.frame.floor() + 1.0) % nf as f32;
            }
            ui.label("Скорость");
            ui.add(egui::DragValue::new(&mut self.speed).range(0.0..=10.0).speed(0.01).suffix("x"));
            ui.checkbox(&mut self.force_loop, "Зациклить");
            ui.separator();
            if let Some(sd) = self.model.sequences.get(self.seq) {
                ui.monospace(time_text(sd, self.frame, self.speed));
            }
            let mut fr = self.frame;
            let w = ui.available_width() - 10.0;
            ui.spacing_mut().slider_width = w.max(100.0);
            if ui.add(egui::Slider::new(&mut fr, 0.0..=(nf.saturating_sub(1)) as f32).show_value(false)).changed() {
                self.frame = fr;
                self.playing = false;
            }
        });
        // event markers
        let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 14.0), egui::Sense::hover());
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 2.0, Color32::from_gray(35));
        if let Some(sd) = self.model.sequences.get(self.seq) {
            let x = |f: f32| rect.left() + f / (nf.max(2) - 1) as f32 * rect.width();
            for i in 0..nf {
                if nf < 120 || i % 10 == 0 {
                    p.line_segment([egui::pos2(x(i as f32), rect.bottom() - 4.0), egui::pos2(x(i as f32), rect.bottom())], (1.0, Color32::from_gray(90)));
                }
            }
            for e in &sd.events {
                let ex = x(e.frame as f32);
                p.circle_filled(egui::pos2(ex, rect.center().y), 4.0, Color32::from_rgb(255, 200, 60));
            }
            p.line_segment([egui::pos2(x(self.frame), rect.top()), egui::pos2(x(self.frame), rect.bottom())], (2.0, Color32::WHITE));
        }
    }

    fn anim_tab(&mut self, ui: &mut egui::Ui) {
        let m = &self.model;
        let Some(sd) = m.sequences.get(self.seq).cloned() else {
            ui.label("Нет последовательностей");
            return;
        };
        egui::Grid::new("seqinfo").num_columns(2).striped(true).show(ui, |ui| {
            ui.label("Последовательность");
            ui.label(RichText::new(format!("#{} {}", self.seq, sd.label)).strong());
            ui.end_row();
            ui.label("Кадров / FPS");
            ui.label(format!("{} @ {:.1} fps", sd.numframes, sd.fps));
            ui.end_row();
            ui.label("Длительность");
            let dur = seq_duration(&sd);
            ui.label(RichText::new(fmt_time(dur)).strong()).on_hover_text("Как в игре: (кадров − 1) / fps. Для зацикленной анимации — длина одного цикла.");
            ui.end_row();
            if (self.speed - 1.0).abs() > 1e-3 && self.speed > 0.0 {
                ui.label(format!("При скорости ×{:.2}", self.speed));
                ui.label(fmt_time(dur / self.speed));
                ui.end_row();
            }
            ui.label("Цикл");
            ui.label(if sd.looping() { "да (loop)" } else { "нет" });
            ui.end_row();
            ui.label("Activity");
            ui.label(format!("{} (вес {})", activity_name(sd.activity), sd.actweight));
            ui.end_row();
            ui.label("Движение");
            ui.label(format!("{} {:?}", motion_flags(sd.motiontype), sd.linearmovement.to_array()));
            ui.end_row();
            ui.label("Группа");
            ui.label(format!("{} ({})", sd.seqgroup, m.seqgroups.get(sd.seqgroup.max(0) as usize).map(|g| g.label.as_str()).unwrap_or("?")));
            ui.end_row();
            ui.label("Блендов");
            ui.label(format!("{}", sd.numblends));
            ui.end_row();
        });
        ui.checkbox(&mut self.remove_motion, "Убрать движение корня (как в игре)").on_hover_text("Игра убирает перемещение motionbone по осям из флагов движения (X/Y/Z) — модель бежит на месте.");
        if sd.numblends > 1 {
            ui.separator();
            let (s, e) = (sd.blendstart[0], sd.blendend[0]);
            ui.label(format!("Бленды: {} шт., тип {}{}", sd.numblends, motion_flags(sd.blendtype[0]), if sd.numblends == 9 { " (CS: наклон по взгляду)" } else { "" }));
            if (e - s).abs() > 1e-6 {
                let mut deg = s + (e - s) * self.blend[0];
                if ui.add(egui::Slider::new(&mut deg, s.min(e)..=s.max(e)).suffix("°").text("угол")).changed() {
                    self.blend[0] = (deg - s) / (e - s);
                }
            } else {
                let n = (sd.numblends - 1).max(1) as f32;
                let mut idx = self.blend[0] * n;
                if ui.add(egui::Slider::new(&mut idx, 0.0..=n).text("бленд №")).changed() {
                    self.blend[0] = idx / n;
                }
            }
        }
        if !sd.events.is_empty() {
            ui.collapsing(format!("События ({})", sd.events.len()), |ui| {
                for e in &sd.events {
                    if ui.selectable_label(false, format!("кадр {:>3}: {} {}  «{}»", e.frame, e.event, event_name(e.event), e.options)).clicked() {
                        self.frame = e.frame as f32;
                        self.playing = false;
                    }
                }
            });
        }
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("🔍");
            ui.text_edit_singleline(&mut self.seq_filter);
        });
        let filter = self.seq_filter.to_lowercase();
        let mut clicked = None;
        egui::ScrollArea::vertical().id_salt("seqlist").auto_shrink([false, false]).show(ui, |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
            for (i, s) in self.model.sequences.iter().enumerate() {
                if !filter.is_empty() && !s.label.to_lowercase().contains(&filter) {
                    continue;
                }
                let warn = if self.seq_problem[i] { " ⚠" } else { "" };
                let txt = format!("{:>3}  {}  [{}f {:.2}с{}]{}", i, s.label, s.numframes, seq_duration(s), if s.looping() { " ⟲" } else { "" }, warn);
                let mut rt = RichText::new(txt).monospace();
                if self.seq_problem[i] {
                    rt = rt.color(Color32::from_rgb(255, 200, 60));
                }
                let r = ui.selectable_label(self.seq == i, rt);
                if r.clicked() {
                    clicked = Some(i);
                }
                if self.seq == i && self.nav_scroll == Some(Pane::List) {
                    r.scroll_to_me(Some(egui::Align::Center));
                }
            }
        });
        if let Some(i) = clicked {
            self.set_seq(i);
            self.playing = true;
        }
    }

    fn bones_tab(&mut self, ui: &mut egui::Ui) {
        let scroll = self.nav_scroll == Some(Pane::Bones);
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut self.show_bones, "Кости (B)");
            ui.checkbox(&mut self.show_bone_names, "Имена (N)");
            ui.checkbox(&mut self.show_hitboxes, "Хитбоксы (H)");
            ui.checkbox(&mut self.show_attach, "Аттачменты");
        });
        if let Some(hi) = self.selected_hitbox.filter(|&h| h < self.model.hitboxes.len()) {
            let h = self.model.hitboxes[hi].clone();
            let c = hitgroup_color(h.group);
            let col = Color32::from_rgb((c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8);
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("🎯 Хитбокс #{hi}")).strong().color(Color32::YELLOW));
                    ui.label(RichText::new(format!("группа {} · {}", h.group, hitgroup_name(h.group))).color(col));
                });
                let size = h.max - h.min;
                egui::Grid::new("hbinfo").num_columns(2).show(ui, |ui| {
                    super::kv(ui, "Кость", format!("#{} {}", h.bone, self.model.bones.get(h.bone.max(0) as usize).map(|b| b.name.as_str()).unwrap_or("?")));
                    super::kv(ui, "Min", format!("{:.2} {:.2} {:.2}", h.min.x, h.min.y, h.min.z));
                    super::kv(ui, "Max", format!("{:.2} {:.2} {:.2}", h.max.x, h.max.y, h.max.z));
                    super::kv(ui, "Размер", format!("{:.2} × {:.2} × {:.2}", size.x, size.y, size.z));
                    if let Some(mult) = cs_damage_mult(h.group) {
                        super::kv(ui, "Урон в CS", mult);
                    }
                });
                let issues: Vec<String> = self.diags.iter().filter(|d| d.bone == Some(h.bone.max(0) as usize) && d.title.contains("Хитбокс")).map(|d| d.title.clone()).collect();
                for i in issues {
                    ui.label(RichText::new(format!("⚠ {i}")).color(Color32::from_rgb(255, 200, 60)));
                }
            });
        }
        if let Some(b) = self.selected_bone.filter(|&b| b < self.model.bones.len()) {
            let bone = self.model.bones[b].clone();
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.label(RichText::new(format!("#{b} {}", bone.name)).strong().color(Color32::YELLOW));
                egui::Grid::new("boneinfo").num_columns(2).show(ui, |ui| {
                    ui.label("Родитель");
                    if bone.parent >= 0 {
                        if ui.link(format!("#{} {}", bone.parent, self.model.bones.get(bone.parent as usize).map(|b| b.name.as_str()).unwrap_or("?"))).clicked() {
                            self.selected_bone = Some(bone.parent as usize);
                        }
                    } else {
                        ui.label("— (корень)");
                    }
                    ui.end_row();
                    if let Some(p) = &self.last_pose {
                        let lp = p.pos[b];
                        let (z, y, x) = p.rot[b].to_euler(EulerRot::ZYX);
                        ui.label("Локальная позиция");
                        ui.monospace(format!("{:8.2} {:8.2} {:8.2}", lp.x, lp.y, lp.z));
                        ui.end_row();
                        ui.label("Локальный поворот");
                        ui.monospace(format!("{:8.1}° {:8.1}° {:8.1}°", x.to_degrees(), y.to_degrees(), z.to_degrees())).on_hover_text("roll(X) pitch(Y) yaw(Z)");
                        ui.end_row();
                        ui.label("Длина до родителя");
                        let refl = Vec3::new(bone.value[0], bone.value[1], bone.value[2]).length();
                        let r = lp.length();
                        let txt = format!("{r:.2} (референс {refl:.2})");
                        if bone.parent >= 0 && refl > 1.0 && ((r / refl) > 1.25 || (r / refl) < 0.8) {
                            ui.label(RichText::new(txt + " ⚠ растянута").color(Color32::from_rgb(255, 200, 60)));
                        } else {
                            ui.monospace(txt);
                        }
                        ui.end_row();
                    }
                    if let Some(m) = self.last_mats.get(b) {
                        let w = m.w_axis.truncate();
                        ui.label("Мировая позиция");
                        ui.monospace(format!("{:8.2} {:8.2} {:8.2}", w.x, w.y, w.z));
                        ui.end_row();
                    }
                    ui.label("Вершин привязано");
                    ui.label(format!("{}", self.vert_count_per_bone.get(b).copied().unwrap_or(0)));
                    ui.end_row();
                    let hb: Vec<String> = self.model.hitboxes.iter().filter(|h| h.bone == b as i32).map(|h| format!("группа {} ({})", h.group, hitgroup_name(h.group))).collect();
                    if !hb.is_empty() {
                        ui.label("Хитбоксы");
                        ui.label(hb.join(", "));
                        ui.end_row();
                    }
                    let ctl: Vec<String> = bone.controller.iter().enumerate().filter(|(_, c)| **c >= 0).map(|(j, c)| format!("{}→#{c}", ["X", "Y", "Z", "XR", "YR", "ZR"][j])).collect();
                    if !ctl.is_empty() {
                        ui.label("Контроллеры");
                        ui.label(ctl.join(", "));
                        ui.end_row();
                    }
                    ui.label("Флаги");
                    ui.label(format!("{:#x}", bone.flags));
                    ui.end_row();
                });
                let issues: Vec<String> = self.diags.iter().filter(|d| d.bone == Some(b)).map(|d| d.title.clone()).collect();
                for i in issues {
                    ui.label(RichText::new(format!("⚠ {i}")).color(Color32::from_rgb(255, 200, 60)));
                }
            });
        }
        ui.separator();
        egui::ScrollArea::vertical().id_salt("bonetree").auto_shrink([false, false]).show(ui, |ui| {
            let roots: Vec<usize> = (0..self.model.bones.len()).filter(|&i| self.model.bones[i].parent < 0 || self.model.bones[i].parent as usize >= self.model.bones.len()).collect();
            for r in roots {
                self.bone_tree(ui, r, 0);
            }
            if !self.model.hitboxes.is_empty() {
                ui.separator();
                ui.label(RichText::new("🎯 Хитбоксы").strong());
                for (i, h) in self.model.hitboxes.iter().enumerate() {
                    let c = hitgroup_color(h.group);
                    let name = self.model.bones.get(h.bone.max(0) as usize).map(|b| b.name.as_str()).unwrap_or("?");
                    let r = ui.selectable_label(
                        self.selected_hitbox == Some(i),
                        RichText::new(format!("{i:>2} {name} — {} ({})", h.group, hitgroup_name(h.group))).color(Color32::from_rgb((c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8)),
                    );
                    if self.selected_hitbox == Some(i) && scroll {
                        r.scroll_to_me(Some(egui::Align::Center));
                    }
                    if r.clicked() {
                        self.selected_hitbox = Some(i);
                        self.selected_bone = Some(h.bone.max(0) as usize);
                        self.show_hitboxes = true;
                    }
                }
            }
            if !self.model.attachments.is_empty() {
                ui.separator();
                ui.label(RichText::new("Аттачменты").strong());
                for (i, a) in self.model.attachments.iter().enumerate() {
                    let name = self.model.bones.get(a.bone.max(0) as usize).map(|b| b.name.as_str()).unwrap_or("?");
                    if ui.selectable_label(false, format!("{i} «{}» → {name} {:?}", a.name, a.org.to_array())).clicked() {
                        self.selected_bone = Some(a.bone.max(0) as usize);
                        self.show_attach = true;
                    }
                }
            }
        });
    }

    fn bone_tree(&mut self, ui: &mut egui::Ui, b: usize, depth: usize) {
        if depth > 128 {
            return;
        }
        let children: Vec<usize> = (0..self.model.bones.len()).filter(|&i| self.model.bones[i].parent == b as i32 && i != b).collect();
        let problem = self.diags.iter().any(|d| d.bone == Some(b) && d.severity != crate::diag::Severity::Info);
        let mut txt = RichText::new(format!("{} {}{}", b, self.model.bones[b].name, if problem { " ⚠" } else { "" }));
        if problem {
            txt = txt.color(Color32::from_rgb(255, 200, 60));
        }
        if self.vert_count_per_bone.get(b).copied().unwrap_or(0) == 0 {
            txt = txt.italics();
        }
        let selected = self.selected_bone == Some(b);
        if children.is_empty() {
            ui.horizontal(|ui| {
                ui.add_space(18.0);
                let r = ui.selectable_label(selected, txt);
                if selected && self.nav_scroll == Some(Pane::Bones) {
                    r.scroll_to_me(Some(egui::Align::Center));
                }
                if r.clicked() {
                    self.selected_bone = Some(b);
                    self.selected_hitbox = None;
                    self.show_bones = true;
                }
            });
        } else {
            let id = ui.make_persistent_id(("bone", b));
            egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, depth < 6)
                .show_header(ui, |ui| {
                    let r = ui.selectable_label(selected, txt);
                    if selected && self.nav_scroll == Some(Pane::Bones) {
                        r.scroll_to_me(Some(egui::Align::Center));
                    }
                    if r.clicked() {
                        self.selected_bone = Some(b);
                        self.selected_hitbox = None;
                        self.show_bones = true;
                    }
                })
                .body(|ui| {
                    for c in children {
                        self.bone_tree(ui, c, depth + 1);
                    }
                });
        }
    }

    fn model_tab(&mut self, ui: &mut egui::Ui) {
        use super::{kv, section};
        egui::ScrollArea::vertical().id_salt("modeltab").auto_shrink([false, false]).show(ui, |ui| {
            section(ui, "Отображение", true, |ui| {
                egui::Grid::new("dispflags").num_columns(2).spacing([12.0, 2.0]).show(ui, |ui| {
                    ui.checkbox(&mut self.show_solid, "Поверхность");
                    ui.checkbox(&mut self.show_tex, "Текстуры (T)");
                    ui.end_row();
                    ui.checkbox(&mut self.show_light, "Освещение");
                    ui.checkbox(&mut self.show_wire, "Сетка (W)");
                    ui.end_row();
                    ui.checkbox(&mut self.show_normals, "Нормали");
                    ui.checkbox(&mut self.show_grid, "Пол / оси");
                    ui.end_row();
                    ui.checkbox(&mut self.show_bbox, "BBox");
                    ui.checkbox(&mut self.show_eye, "Позиция глаз");
                    ui.end_row();
                });
                ui.horizontal(|ui| {
                    ui.label("Фон");
                    ui.color_edit_button_rgb(&mut self.bg);
                    if ui.button("⌖ Центрировать (F)").clicked() {
                        self.fit_camera();
                    }
                });
            });
            section(ui, "Камера", true, |ui| {
                if ui.checkbox(&mut self.first_person, "Вид из глаз (как v_ модель в игре)").changed() && !self.first_person {
                    self.cam.fov = 50.0;
                    self.fitted = false;
                }
                if self.first_person {
                    ui.add(egui::Slider::new(&mut self.cam.fov, 40.0..=110.0).text("FOV"));
                }
                ui.checkbox(&mut self.right_hand, "Зеркально (cl_righthand 1)").on_hover_text("Клиент CS 1.6 по умолчанию отражает v_ модели: в файле оружие «левое», в игре — в правой руке.");
            });
            if !self.model.bodyparts.is_empty() || self.model.skins.len() > 1 {
                section(ui, "Части тела и скины", true, |ui| {
                    egui::Grid::new("bodyparts").num_columns(2).min_col_width(60.0).show(ui, |ui| {
                        for (pi, bp) in self.model.bodyparts.iter().enumerate() {
                            let cur = self.body[pi];
                            if crate::util::looks_garbage(&bp.name) {
                                ui.label(RichText::new(format!("часть {pi}")).weak()).on_hover_text(format!("Имя в файле не задано или повреждено: «{}»", bp.name));
                            } else {
                                ui.label(RichText::new(&bp.name).weak());
                            }
                            egui::ComboBox::from_id_salt(("bp", pi)).width(170.0).selected_text(bp.models.get(cur).map(|m| m.name.as_str()).unwrap_or("?")).truncate().show_ui(ui, |ui| {
                                for (i, sm) in bp.models.iter().enumerate() {
                                    ui.selectable_value(&mut self.body[pi], i, format!("{i}: {} ({} верш.)", sm.name, sm.verts.len()));
                                }
                            });
                            ui.end_row();
                        }
                        if self.model.skins.len() > 1 {
                            ui.label(RichText::new("Скин").weak());
                            let skin_name = |i: usize| -> String {
                                // name a skin by the textures it swaps in
                                let base = &self.model.skins[0];
                                let diff: Vec<&str> = self.model.skins[i].iter().zip(base).filter(|(a, b)| a != b).filter_map(|(&t, _)| self.model.textures.get(t as usize).map(|t| t.name.as_str())).collect();
                                if i == 0 || diff.is_empty() { format!("{i}") } else { format!("{i}: {}", diff.join(", ")) }
                            };
                            egui::ComboBox::from_id_salt("skin").width(170.0).selected_text(skin_name(self.skin)).truncate().show_ui(ui, |ui| {
                                for i in 0..self.model.skins.len() {
                                    ui.selectable_value(&mut self.skin, i, skin_name(i));
                                }
                            });
                            ui.end_row();
                        }
                    });
                    ui.label(RichText::new(format!("pev->body = {}", self.body_value())).monospace().weak());
                });
            }
            if !self.model.controllers.is_empty() {
                section(ui, "Контроллеры костей", true, |ui| {
                    for (j, c) in self.model.controllers.iter().enumerate() {
                        let bone = self.model.bones.get(c.bone.max(0) as usize).map(|b| b.name.as_str()).unwrap_or("?");
                        let name = if c.index == 4 { "рот".to_string() } else { format!("#{}", c.index) };
                        let (lo, hi) = (c.start.min(c.end), c.start.max(c.end));
                        ui.add(egui::Label::new(RichText::new(format!("{name} · {} · {bone}", c.type_name())).weak()).truncate());
                        ui.add(egui::Slider::new(&mut self.ctrl[j], lo..=hi));
                    }
                });
            }
            let m = &self.model;
            let tris: usize = m.bodyparts.iter().flat_map(|b| b.models.iter()).flat_map(|s| s.meshes.iter()).map(|ms| ms.tris.len()).sum();
            let verts: usize = m.bodyparts.iter().flat_map(|b| b.models.iter()).map(|s| s.verts.len()).sum();
            section(ui, "Информация", true, |ui| {
                egui::Grid::new("minfo").num_columns(2).striped(true).show(ui, |ui| {
                    kv(ui, "Файл", m.path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default());
                    kv(ui, "Папка", m.path.parent().map(|p| p.display().to_string()).unwrap_or_default());
                    kv(ui, "Внутреннее имя", m.name.clone());
                    kv(ui, "Тип", match mdl_check::model_kind(m) {
                        mdl_check::Kind::Player => "модель игрока",
                        mdl_check::Kind::ViewModel => "v_ модель",
                        mdl_check::Kind::WorldModel => "p_/w_ модель",
                        mdl_check::Kind::Other => "прочая",
                    });
                    kv(ui, "Размер", format!("{} КБ", m.file_len / 1024));
                    kv(ui, "Кости", m.bones.len().to_string());
                    kv(ui, "Анимации", format!("{} (групп: {})", m.sequences.len(), m.seqgroups.len()));
                    kv(ui, "Вершины / треуг.", format!("{verts} / {tris}"));
                    kv(ui, "Текстуры", format!("{}{}", m.textures.len(), if m.texture_file.is_some() { " (из T.mdl)" } else { "" }));
                    kv(ui, "Скины", m.skins.len().to_string());
                    kv(ui, "Хитбоксы", m.hitboxes.len().to_string());
                    kv(ui, "Аттачменты", m.attachments.len().to_string());
                    kv(ui, "Флаги", format!("{:#x}", m.flags));
                    kv(ui, "Eye position", format!("{:?}", m.eyepos.to_array()));
                });
            });
        });
    }

    fn textures_tab(&mut self, ui: &mut egui::Ui) {
        ui.add(egui::Slider::new(&mut self.tex_zoom, 0.25..=4.0).text("Масштаб"));
        let ctx = ui.ctx().clone();
        egui::ScrollArea::vertical().id_salt("textab").auto_shrink([false, false]).show(ui, |ui| {
            for (i, t) in self.model.textures.iter().enumerate() {
                let h = self.tex_previews[i].get_or_insert_with(|| {
                    ctx.load_texture(format!("mdltex{i}"), egui::ColorImage::from_rgba_unmultiplied([t.width as usize, t.height as usize], &t.rgba), egui::TextureOptions::NEAREST)
                });
                let mut flags = vec![];
                for (bit, n) in [(mdl::NF_FLATSHADE, "flat"), (mdl::NF_CHROME, "chrome"), (mdl::NF_FULLBRIGHT, "fullbright"), (mdl::NF_ADDITIVE, "additive"), (mdl::NF_MASKED, "masked")] {
                    if t.flags & bit != 0 {
                        flags.push(n);
                    }
                }
                let sel = self.selected_tex == i;
                let mut fr = egui::Frame::new().inner_margin(4.0).corner_radius(4.0);
                if sel {
                    fr = fr.stroke(egui::Stroke::new(1.5, ui.visuals().selection.bg_fill)).fill(ui.visuals().faint_bg_color);
                }
                let r = fr.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(format!("#{i} {}  {}x{}  {}", t.name, t.width, t.height, flags.join(" "))).monospace());
                    ui.add(egui::Image::new((h.id(), egui::vec2(t.width as f32, t.height as f32) * self.tex_zoom)));
                });
                let r = r.response.interact(egui::Sense::click());
                if r.clicked() {
                    self.selected_tex = i;
                }
                if sel && self.nav_scroll == Some(Pane::Textures) {
                    r.scroll_to_me(Some(egui::Align::Center));
                }
            }
        });
    }
}

/// Sequence length in seconds as the game plays it: (numframes - 1) / fps.
pub fn seq_duration(s: &mdl::Sequence) -> f32 {
    if s.fps > 0.0 && s.numframes > 1 {
        (s.numframes - 1) as f32 / s.fps
    } else {
        0.0
    }
}

fn fmt_time(t: f32) -> String {
    if t >= 60.0 {
        format!("{}:{:05.2}", (t / 60.0) as u32, t % 60.0)
    } else {
        format!("{t:.2} с")
    }
}

/// "0.71 / 4.00 с", plus real time at the current speed.
fn time_text(s: &mdl::Sequence, frame: f32, speed: f32) -> String {
    let dur = seq_duration(s);
    let cur = if s.fps > 0.0 { frame / s.fps } else { 0.0 };
    let mut t = format!("{} / {}", fmt_time(cur), fmt_time(dur));
    if (speed - 1.0).abs() > 1e-3 && speed > 0.0 {
        t.push_str(&format!("  (при ×{speed:.2}: {})", fmt_time(dur / speed)));
    }
    t
}

fn cs_damage_mult(g: i32) -> Option<&'static str> {
    Some(match g {
        1 => "×4 (голова)",
        2 => "×1 (грудь)",
        3 => "×1.25 (живот)",
        4 | 5 => "×1 (руки)",
        6 | 7 => "×0.75 (ноги)",
        8 => "щит — урон не проходит",
        0 => "×1 (generic)",
        _ => return None,
    })
}

fn hitgroup_color(g: i32) -> [f32; 3] {
    match g {
        1 => [1.0, 0.25, 0.25],
        2 => [0.25, 1.0, 0.25],
        3 => [0.3, 0.5, 1.0],
        4 => [1.0, 1.0, 0.3],
        5 => [1.0, 0.5, 0.1],
        6 => [0.3, 1.0, 1.0],
        7 => [1.0, 0.3, 1.0],
        8 => [0.8, 0.8, 0.8],
        _ => [1.0, 1.0, 1.0],
    }
}

fn motion_flags(t: i32) -> String {
    let mut v = vec![];
    for (bit, n) in [
        (mdl::STUDIO_X, "X"),
        (mdl::STUDIO_Y, "Y"),
        (mdl::STUDIO_Z, "Z"),
        (mdl::STUDIO_XR, "XR"),
        (mdl::STUDIO_YR, "YR"),
        (mdl::STUDIO_ZR, "ZR"),
        (mdl::STUDIO_LX, "LX"),
        (mdl::STUDIO_LY, "LY"),
        (mdl::STUDIO_LZ, "LZ"),
    ] {
        if t & bit != 0 {
            v.push(n);
        }
    }
    if v.is_empty() {
        "—".into()
    } else {
        v.join(" ")
    }
}

fn event_name(e: i32) -> &'static str {
    match e {
        5001 => "(вспышка att0)",
        5011 => "(вспышка att1)",
        5021 => "(вспышка att2)",
        5031 => "(вспышка att3)",
        5002 => "(искры)",
        5004 => "(звук)",
        5005 => "(звук голоса)",
        5050 => "(звук)",
        1000..=1999 => "(серверное)",
        _ => "",
    }
}

fn activity_name(a: i32) -> String {
    const N: [&str; 77] = [
        "ACT_RESET", "ACT_IDLE", "ACT_GUARD", "ACT_WALK", "ACT_RUN", "ACT_FLY", "ACT_SWIM", "ACT_HOP", "ACT_LEAP", "ACT_FALL", "ACT_LAND", "ACT_STRAFE_LEFT", "ACT_STRAFE_RIGHT", "ACT_ROLL_LEFT", "ACT_ROLL_RIGHT", "ACT_TURN_LEFT", "ACT_TURN_RIGHT",
        "ACT_CROUCH", "ACT_CROUCHIDLE", "ACT_STAND", "ACT_USE", "ACT_SIGNAL1", "ACT_SIGNAL2", "ACT_SIGNAL3", "ACT_TWITCH", "ACT_COWER", "ACT_SMALL_FLINCH", "ACT_BIG_FLINCH", "ACT_RANGE_ATTACK1", "ACT_RANGE_ATTACK2", "ACT_MELEE_ATTACK1",
        "ACT_MELEE_ATTACK2", "ACT_RELOAD", "ACT_ARM", "ACT_DISARM", "ACT_EAT", "ACT_DIESIMPLE", "ACT_DIEBACKWARD", "ACT_DIEFORWARD", "ACT_DIEVIOLENT", "ACT_BARNACLE_HIT", "ACT_BARNACLE_PULL", "ACT_BARNACLE_CHOMP", "ACT_BARNACLE_CHEW", "ACT_SLEEP",
        "ACT_INSPECT_FLOOR", "ACT_INSPECT_WALL", "ACT_IDLE_ANGRY", "ACT_WALK_HURT", "ACT_RUN_HURT", "ACT_HOVER", "ACT_GLIDE", "ACT_FLY_LEFT", "ACT_FLY_RIGHT", "ACT_DETECT_SCENT", "ACT_SNIFF", "ACT_BITE", "ACT_THREAT_DISPLAY", "ACT_FEAR_DISPLAY",
        "ACT_EXCITED", "ACT_SPECIAL_ATTACK1", "ACT_SPECIAL_ATTACK2", "ACT_COMBAT_IDLE", "ACT_WALK_SCARED", "ACT_RUN_SCARED", "ACT_VICTORY_DANCE", "ACT_DIE_HEADSHOT", "ACT_DIE_CHESTSHOT", "ACT_DIE_GUTSHOT", "ACT_DIE_BACKSHOT", "ACT_FLINCH_HEAD",
        "ACT_FLINCH_CHEST", "ACT_FLINCH_STOMACH", "ACT_FLINCH_LEFTARM", "ACT_FLINCH_RIGHTARM", "ACT_FLINCH_LEFTLEG", "ACT_FLINCH_RIGHTLEG",
    ];
    if a == 0 {
        return "—".into();
    }
    N.get(a as usize).map(|s| s.to_string()).unwrap_or_else(|| format!("{a}"))
}
