//! BSP map viewer: free-fly camera, entities, statistics and diagnostics.

use super::camera::{project, FlyCam};
use crate::formats::bsp::{entity_color, is_invisible_brush, Bsp};
use crate::render::gl::{box_corners, Lines};
use crate::render::map::*;
use eframe::egui::{self, Color32, RichText};
use eframe::glow;
use glam::{Mat4, Vec3};
use std::sync::{Arc, Mutex};

use crate::app::Pane;

pub struct MapView {
    pub bsp: Bsp,
    gl: Arc<Mutex<Option<MapGl>>>,
    cam: FlyCam,
    requested_pane: Option<Pane>,
    textures: bool,
    lightmaps: bool,
    wireframe: bool,
    brightness: f32,
    show_tools: bool,
    show_triggers: bool,
    show_brush_ents: bool,
    show_markers: bool,
    show_labels: bool,
    show_info_diags: bool,
    bg: [f32; 3],
    ent_filter: String,
    selected_ent: Option<usize>,
    hidden_tex: Vec<bool>,
    tex_previews: Vec<Option<egui::TextureHandle>>,
    tex_filter: String,
    mouse_look: bool,
    grab_ctx: Option<egui::Context>,
}

impl MapView {
    pub fn new(bsp: Bsp, gl: &glow::Context) -> Self {
        let mgl = MapGl::new(gl, &bsp);
        let mut cam = FlyCam::default();
        let spawn = bsp.entities.iter().find(|e| e.classname() == "info_player_start" || e.classname() == "info_player_deathmatch");
        if let Some(o) = spawn.and_then(|e| e.origin()) {
            cam.yaw = spawn.unwrap().angles().y.to_radians();
            cam.pitch = -0.25;
            cam.pos = o + Vec3::Z * 80.0 - Vec3::new(cam.yaw.cos(), cam.yaw.sin(), 0.0) * 120.0;
        } else {
            let (mn, mx) = bsp.bounds;
            cam.pos = (mn + mx) * 0.5;
        }
        let n = bsp.textures.len();
        MapView {
            bsp,
            gl: Arc::new(Mutex::new(Some(mgl))),
            cam,
            requested_pane: None,
            textures: true,
            lightmaps: true,
            wireframe: false,
            brightness: 1.3,
            show_tools: false,
            show_triggers: false,
            show_brush_ents: true,
            show_markers: true,
            show_labels: true,
            show_info_diags: true,
            bg: [0.35, 0.45, 0.55],
            ent_filter: String::new(),
            selected_ent: None,
            hidden_tex: vec![false; n],
            tex_previews: vec![None; n],
            tex_filter: String::new(),
            mouse_look: false,
            grab_ctx: None,
        }
    }

    fn set_mouse_look(&mut self, ctx: &egui::Context, on: bool) {
        use egui::{viewport::CursorGrab, ViewportCommand};
        self.mouse_look = on;
        if on {
            // Locked works on Wayland; X11 only supports Confined, so request that first as a fallback.
            ctx.send_viewport_cmd(ViewportCommand::CursorGrab(CursorGrab::Confined));
            ctx.send_viewport_cmd(ViewportCommand::CursorGrab(CursorGrab::Locked));
            ctx.send_viewport_cmd(ViewportCommand::CursorVisible(false));
            self.grab_ctx = Some(ctx.clone());
        } else {
            ctx.send_viewport_cmd(ViewportCommand::CursorGrab(CursorGrab::None));
            ctx.send_viewport_cmd(ViewportCommand::CursorVisible(true));
            self.grab_ctx = None;
        }
    }

    pub fn destroy(&mut self, gl: &glow::Context) {
        if let Some(ctx) = self.grab_ctx.clone() {
            self.set_mouse_look(&ctx, false);
        }
        if let Some(g) = self.gl.lock().unwrap().take() {
            g.destroy(gl);
        }
    }

    fn goto_entity(&mut self, i: usize) {
        self.selected_ent = Some(i);
        let e = &self.bsp.entities[i];
        let target = match (e.origin(), e.brush_model()) {
            (_, Some(m)) if m < self.bsp.models.len() => {
                let bm = &self.bsp.models[m];
                (bm.mins + bm.maxs) * 0.5 + e.origin().unwrap_or(Vec3::ZERO)
            }
            (Some(o), _) => o,
            _ => return,
        };
        let back = -self.cam.forward() * 160.0;
        self.cam.pos = target + back + Vec3::Z * 40.0;
        let d = (target - self.cam.pos).normalize();
        self.cam.yaw = d.y.atan2(d.x);
        self.cam.pitch = d.z.asin();
    }

    fn update_camera(&mut self, ui: &egui::Ui, resp: &egui::Response) {
        let ctx = ui.ctx();
        let dt = ctx.input(|i| i.stable_dt).min(0.1);
        if self.mouse_look {
            // RMB held: cursor is hidden and grabbed, use raw mouse motion (not limited by window edges)
            let d = ctx.input(|i| {
                i.raw.events.iter().fold(egui::Vec2::ZERO, |acc, e| if let egui::Event::MouseMoved(v) = e { acc + *v } else { acc })
            });
            self.cam.yaw -= d.x * 0.0022;
            self.cam.pitch = (self.cam.pitch - d.y * 0.0022).clamp(-1.55, 1.55);
            ctx.set_cursor_icon(egui::CursorIcon::None);
        } else if resp.dragged_by(egui::PointerButton::Primary) {
            let d = resp.drag_delta();
            self.cam.yaw -= d.x * 0.004;
            self.cam.pitch = (self.cam.pitch - d.y * 0.004).clamp(-1.55, 1.55);
        }
        if resp.hovered() {
            let s = ui.input(|i| i.smooth_scroll_delta.y);
            if s != 0.0 {
                self.cam.speed = (self.cam.speed * (1.0 + s * 0.002)).clamp(20.0, 5000.0);
            }
        }
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let mut mv = Vec3::ZERO;
        let mut boost = 1.0;
        ctx.input(|i| {
            use egui::Key;
            if i.key_down(Key::W) {
                mv += self.cam.forward();
            }
            if i.key_down(Key::S) {
                mv -= self.cam.forward();
            }
            if i.key_down(Key::D) {
                mv += self.cam.right();
            }
            if i.key_down(Key::A) {
                mv -= self.cam.right();
            }
            if i.key_down(Key::E) || i.key_down(Key::Space) {
                mv += Vec3::Z;
            }
            if i.key_down(Key::Q) || i.key_down(Key::C) {
                mv -= Vec3::Z;
            }
            if i.modifiers.shift {
                boost = 3.0;
            }
            if i.modifiers.ctrl {
                boost = 0.3;
            }
        });
        if mv != Vec3::ZERO {
            self.cam.pos += mv.normalize() * self.cam.speed * boost * dt;
            ctx.request_repaint();
        }
        if ctx.input(|i| !i.keys_down.is_empty()) {
            ctx.request_repaint();
        }
    }

    pub fn shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.text_edit_focused() {
            return;
        }
        ctx.input(|i| {
            use egui::Key;
            if i.key_pressed(Key::L) {
                self.lightmaps = !self.lightmaps;
            }
            if i.key_pressed(Key::T) {
                self.textures = !self.textures;
            }
            if i.key_pressed(Key::F) {
                self.wireframe = !self.wireframe;
            }
            if i.key_pressed(Key::G) {
                self.show_markers = !self.show_markers;
            }
            if i.key_pressed(Key::R) {
                self.show_triggers = !self.show_triggers;
            }
        });
    }

    fn build_frame(&self, aspect: f32) -> MapFrame {
        let mvp = self.cam.proj(aspect) * self.cam.view();
        let mut models = vec![ModelDraw { visible: false, offset: Vec3::ZERO, blend: 0, alpha: 1.0, color: [1.0; 3] }; self.bsp.models.len()];
        if let Some(m) = models.first_mut() {
            m.visible = true;
        }
        let mut lines = Lines::default();
        let mut overlay = Lines::default();
        for (i, e) in self.bsp.entities.iter().enumerate() {
            let cls = e.classname();
            let sel = self.selected_ent == Some(i);
            if let Some(mi) = e.brush_model() {
                if mi == 0 || mi >= models.len() {
                    continue;
                }
                let invisible = is_invisible_brush(cls);
                let mut md = ModelDraw { visible: self.show_brush_ents && (!invisible || self.show_triggers), offset: e.origin().unwrap_or(Vec3::ZERO), blend: 0, alpha: 1.0, color: [1.0; 3] };
                let rendermode: i32 = e.get("rendermode").and_then(|v| v.parse().ok()).unwrap_or(0);
                let amt: f32 = e.get("renderamt").and_then(|v| v.parse().ok()).unwrap_or(255.0);
                match rendermode {
                    1 | 2 => {
                        md.blend = 1;
                        md.alpha = (amt / 255.0).max(0.08);
                    }
                    5 => {
                        md.blend = 2;
                        md.alpha = (amt / 255.0).max(0.08);
                    }
                    _ => {}
                }
                if invisible {
                    md.blend = 1;
                    md.alpha = 0.35;
                    md.color = [1.0, 0.7, 0.3];
                }
                models[mi] = md;
                if sel {
                    let bm = &self.bsp.models[mi];
                    overlay.aabb(bm.mins + md.offset, bm.maxs + md.offset, [1.0, 1.0, 0.0, 1.0]);
                }
            } else if self.show_markers {
                let Some(o) = e.origin() else { continue };
                let c = entity_color(cls);
                let col = if sel { [1.0, 1.0, 0.0, 1.0] } else { [c[0], c[1], c[2], 0.9] };
                let is_player = matches!(cls, "info_player_start" | "info_player_deathmatch" | "info_vip_start" | "hostage_entity");
                let (mn, mx) = if is_player { (Vec3::new(-16.0, -16.0, -36.0), Vec3::new(16.0, 16.0, 36.0)) } else { (Vec3::splat(-8.0), Vec3::splat(8.0)) };
                let yaw = e.angles().y.to_radians();
                let m = Mat4::from_translation(o) * Mat4::from_rotation_z(yaw);
                let target = if sel { &mut overlay } else { &mut lines };
                target.boxed(&box_corners(mn, mx, &m), col);
                if is_player || e.get("angle").is_some() || e.get("angles").is_some() {
                    let dir = Vec3::new(yaw.cos(), yaw.sin(), 0.0);
                    target.line(o, o + dir * 24.0, col);
                }
            }
        }
        let mut hidden = self.hidden_tex.clone();
        for (i, t) in self.bsp.textures.iter().enumerate() {
            if t.is_sky() || (t.is_tool() && !self.show_tools && !self.show_triggers) {
                hidden[i] = true;
            }
            if t.is_tool() && self.show_tools {
                hidden[i] = self.hidden_tex[i];
            }
        }
        MapFrame { mvp, models, hidden_tex: hidden, textures: self.textures, lightmaps: self.lightmaps, wireframe: self.wireframe, brightness: self.brightness, lines, overlay, clear: self.bg }
    }

    pub fn take_requested_pane(&mut self) -> Option<Pane> {
        self.requested_pane.take()
    }

    pub fn release_mouse_look(&mut self, ctx: &egui::Context) {
        if self.mouse_look && !ctx.input(|i| i.pointer.secondary_down()) {
            self.set_mouse_look(ctx, false);
        }
    }

    pub fn pane_ui(&mut self, ui: &mut egui::Ui, pane: Pane) {
        match pane {
            Pane::Viewport => self.viewport(ui),
            Pane::Timeline => { ui.weak("нет таймлайна у карты"); }
            Pane::List => self.entities_tab(ui),
            Pane::Bones => { ui.weak("Только для моделей"); }
            Pane::Props => {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    self.view_tab(ui);
                    ui.separator();
                    self.stats_tab(ui);
                });
            }
            Pane::Textures => self.textures_tab(ui),
            Pane::Problems => {
                super::diag_list(ui, &self.bsp.diags, &mut self.show_info_diags, None, false);
            }
            _ => {}
        }
    }

    fn viewport(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        let resp = ui.allocate_rect(rect, egui::Sense::click_and_drag());
        let (rmb_pressed, rmb_down) = ui.input(|i| (i.pointer.button_pressed(egui::PointerButton::Secondary), i.pointer.button_down(egui::PointerButton::Secondary)));
        if !self.mouse_look && rmb_pressed && resp.hovered() {
            self.set_mouse_look(ui.ctx(), true);
        } else if self.mouse_look && !rmb_down {
            self.set_mouse_look(ui.ctx(), false);
        }
        if resp.hovered() || resp.dragged() || self.mouse_look {
            self.update_camera(ui, &resp);
        }
        let aspect = rect.width() / rect.height().max(1.0);
        let frame = self.build_frame(aspect);
        let mvp = frame.mvp;

        // pick entity on click
        if resp.clicked() {
            if let Some(hp) = resp.interact_pointer_pos() {
                let mut best = (16.0f32, None);
                for (i, e) in self.bsp.entities.iter().enumerate() {
                    let p = match (e.brush_model(), e.origin()) {
                        (Some(m), o) if m > 0 && m < self.bsp.models.len() => (self.bsp.models[m].mins + self.bsp.models[m].maxs) * 0.5 + o.unwrap_or(Vec3::ZERO),
                        (None, Some(o)) => o,
                        _ => continue,
                    };
                    if let Some(sp) = project(&mvp, p, rect) {
                        let d = sp.distance(hp);
                        if d < best.0 {
                            best = (d, Some(i));
                        }
                    }
                }
                if let Some(i) = best.1 {
                    self.selected_ent = Some(i);
                    self.requested_pane = Some(Pane::List);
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

        let painter = ui.painter_at(rect);
        if self.show_labels && self.show_markers {
            for (i, e) in self.bsp.entities.iter().enumerate() {
                if e.brush_model().is_some() && self.selected_ent != Some(i) {
                    continue;
                }
                let Some(o) = e.origin().or_else(|| e.brush_model().and_then(|m| self.bsp.models.get(m)).map(|bm| (bm.mins + bm.maxs) * 0.5)) else { continue };
                let dist = (o - self.cam.pos).length();
                if dist > 700.0 && self.selected_ent != Some(i) {
                    continue;
                }
                if let Some(sp) = project(&mvp, o, rect) {
                    let col = if self.selected_ent == Some(i) { Color32::YELLOW } else { Color32::from_white_alpha(200) };
                    painter.text(sp, egui::Align2::CENTER_BOTTOM, e.classname(), egui::FontId::proportional(11.0), col);
                }
            }
        }
        let p = self.cam.pos;
        painter.text(
            rect.left_top() + egui::vec2(8.0, 8.0),
            egui::Align2::LEFT_TOP,
            format!("pos {:.0} {:.0} {:.0}   yaw {:.0}° pitch {:.0}°   скорость {:.0}", p.x, p.y, p.z, self.cam.yaw.to_degrees().rem_euclid(360.0), -self.cam.pitch.to_degrees(), self.cam.speed),
            egui::FontId::monospace(13.0),
            Color32::WHITE,
        );
        let errs = self.bsp.diags.iter().filter(|d| d.severity == crate::diag::Severity::Error).count();
        let warns = self.bsp.diags.iter().filter(|d| d.severity == crate::diag::Severity::Warning).count();
        if errs + warns > 0 {
            painter.text(
                rect.left_top() + egui::vec2(8.0, 28.0),
                egui::Align2::LEFT_TOP,
                format!("⛔ {errs}  ⚠ {warns} — см. вкладку «Проблемы»"),
                egui::FontId::proportional(13.0),
                if errs > 0 { Color32::from_rgb(255, 110, 110) } else { Color32::from_rgb(255, 200, 60) },
            );
        }
        painter.text(
            rect.left_bottom() + egui::vec2(8.0, -8.0),
            egui::Align2::LEFT_BOTTOM,
            "ПКМ (зажать) — обзор мышью, ЛКМ+тянуть — обзор, WASD — полёт, Space/E — вверх, C/Q — вниз, Shift — быстро, Ctrl — медленно, колесо — скорость | T текстуры, L свет, F сетка, G сущности, R триггеры, клик — выбрать сущность",
            egui::FontId::proportional(11.0),
            Color32::from_white_alpha(140),
        );
    }

    fn view_tab(&mut self, ui: &mut egui::Ui) {
        ui.checkbox(&mut self.textures, "Текстуры (T)");
        ui.checkbox(&mut self.lightmaps, "Освещение / лайтмапы (L)");
        ui.add(egui::Slider::new(&mut self.brightness, 0.3..=3.0).text("Яркость"));
        ui.checkbox(&mut self.wireframe, "Сетка (F)");
        ui.checkbox(&mut self.show_brush_ents, "Брашевые сущности (двери, func_wall...)");
        ui.checkbox(&mut self.show_triggers, "Невидимые зоны: триггеры, buyzone, bomb target (R)");
        ui.checkbox(&mut self.show_tools, "Служебные текстуры (clip, null, origin...)");
        ui.checkbox(&mut self.show_markers, "Точечные сущности (G)");
        ui.checkbox(&mut self.show_labels, "Подписи сущностей рядом");
        super::color_edit(ui, "Фон (небо)", &mut self.bg);
        ui.separator();
        ui.add(egui::Slider::new(&mut self.cam.fov, 60.0..=130.0).text("FOV"));
        ui.add(egui::Slider::new(&mut self.cam.speed, 20.0..=5000.0).logarithmic(true).text("Скорость полёта"));
        ui.horizontal(|ui| {
            ui.label("Позиция");
            ui.add(egui::DragValue::new(&mut self.cam.pos.x).speed(4.0));
            ui.add(egui::DragValue::new(&mut self.cam.pos.y).speed(4.0));
            ui.add(egui::DragValue::new(&mut self.cam.pos.z).speed(4.0));
        });
        ui.separator();
        ui.label(RichText::new("Быстрый переход").strong());
        let mut go = None;
        ui.horizontal_wrapped(|ui| {
            for (label, cls) in [("CT спавн", "info_player_start"), ("T спавн", "info_player_deathmatch"), ("Бомбплент", "func_bomb_target"), ("Заложники", "hostage_entity"), ("Байзона", "func_buyzone")] {
                let list: Vec<usize> = self.bsp.entities.iter().enumerate().filter(|(_, e)| e.classname() == cls).map(|(i, _)| i).collect();
                if !list.is_empty() && ui.button(format!("{label} ({})", list.len())).clicked() {
                    // cycle through
                    let cur = self.selected_ent.and_then(|s| list.iter().position(|&x| x == s)).map(|p| (p + 1) % list.len()).unwrap_or(0);
                    go = Some(list[cur]);
                    if cls.starts_with("func_") {
                        self.show_triggers = true;
                    }
                }
            }
        });
        if let Some(i) = go {
            self.goto_entity(i);
        }
        ui.separator();
        let c = &self.bsp.counts;
        ui.label(format!("Файл: {}", self.bsp.path.display()));
        ui.label(format!("Граней: {}, треугольников: {}", c.faces, self.bsp.vertices.len() / 3));
        ui.label(format!("Брашевых моделей: {}", c.models));
        let (mn, mx) = self.bsp.bounds;
        ui.label(format!("Размеры: {:.0} × {:.0} × {:.0}", mx.x - mn.x, mx.y - mn.y, mx.z - mn.z));
        if let Some(w) = self.bsp.entities.first() {
            if let Some(s) = w.get("skyname") {
                ui.label(format!("Небо: {s}"));
            }
            if let Some(s) = w.get("wad") {
                ui.label(RichText::new(format!("WAD: {s}")).small());
            }
        }
        for w in &self.bsp.wads_found {
            ui.label(RichText::new(format!("✔ {}", w.display())).small().color(Color32::from_rgb(120, 220, 120)));
        }
    }

    fn entities_tab(&mut self, ui: &mut egui::Ui) {
        if let Some(i) = self.selected_ent {
            if let Some(e) = self.bsp.entities.get(i) {
                egui::Frame::group(ui.style()).show(ui, |ui| {
                    ui.label(RichText::new(format!("#{i} {}", e.classname())).strong().color(Color32::YELLOW));
                    egui::Grid::new("entprops").num_columns(2).striped(true).show(ui, |ui| {
                        for (k, v) in &e.props {
                            super::kv(ui, k, v.clone());
                        }
                    });
                });
                if ui.button("📍 Перелететь к сущности").clicked() {
                    self.goto_entity(i);
                }
            }
        }
        ui.horizontal(|ui| {
            ui.label("🔍");
            ui.text_edit_singleline(&mut self.ent_filter);
        });
        // class summary
        let mut classes: std::collections::BTreeMap<&str, usize> = Default::default();
        for e in &self.bsp.entities {
            *classes.entry(e.classname()).or_default() += 1;
        }
        let mut set_filter = None;
        ui.collapsing(format!("Классы ({})", classes.len()), |ui| {
            for (c, n) in &classes {
                if ui.selectable_label(false, format!("{n:>4}  {c}")).clicked() {
                    set_filter = Some(c.to_string());
                }
            }
        });
        if let Some(f) = set_filter {
            self.ent_filter = f;
        }
        let filter = self.ent_filter.to_lowercase();
        let mut go = None;
        egui::ScrollArea::vertical().id_salt("entlist").auto_shrink([false, false]).show(ui, |ui| {
            for (i, e) in self.bsp.entities.iter().enumerate() {
                let name = e.get("targetname").unwrap_or("");
                let line = format!("{i:>4} {} {}", e.classname(), name);
                if !filter.is_empty() && !line.to_lowercase().contains(&filter) && !e.props.iter().any(|(_, v)| v.to_lowercase().contains(&filter)) {
                    continue;
                }
                let c = entity_color(e.classname());
                let r = ui.selectable_label(self.selected_ent == Some(i), RichText::new(line).monospace().color(Color32::from_rgb((c[0] * 255.0) as u8, (c[1] * 255.0) as u8, (c[2] * 255.0) as u8)));
                if r.clicked() {
                    self.selected_ent = Some(i);
                }
                if r.double_clicked() {
                    go = Some(i);
                }
            }
        });
        if let Some(i) = go {
            self.goto_entity(i);
        }
    }

    fn textures_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("🔍");
            ui.text_edit_singleline(&mut self.tex_filter);
        });
        ui.label(RichText::new("Снимите галочку, чтобы скрыть грани с текстурой").small());
        let ctx = ui.ctx().clone();
        let filter = self.tex_filter.to_lowercase();
        egui::ScrollArea::vertical().id_salt("textures").auto_shrink([false, false]).show(ui, |ui| {
            for (i, t) in self.bsp.textures.iter().enumerate() {
                if !filter.is_empty() && !t.name.to_lowercase().contains(&filter) && !t.source.to_lowercase().contains(&filter) {
                    continue;
                }
                ui.horizontal(|ui| {
                    let mut vis = !self.hidden_tex[i];
                    if ui.checkbox(&mut vis, "").changed() {
                        self.hidden_tex[i] = !vis;
                    }
                    let h = self.tex_previews[i].get_or_insert_with(|| {
                        let (w, hh, d) = match &t.rgba {
                            Some(d) => (t.width as usize, t.height as usize, d.clone()),
                            None => (16, 16, crate::util::checker_rgba(16, 16)),
                        };
                        ctx.load_texture(format!("bsptex{i}"), egui::ColorImage::from_rgba_unmultiplied([w, hh], &d), egui::TextureOptions::NEAREST)
                    });
                    ui.add(egui::Image::new((h.id(), egui::vec2(40.0, 40.0))));
                    ui.vertical(|ui| {
                        ui.monospace(format!("{}  {}x{}", t.name, t.width, t.height));
                        let col = if t.rgba.is_none() { Color32::from_rgb(255, 90, 90) } else { Color32::GRAY };
                        ui.label(RichText::new(&t.source).small().color(col));
                    });
                });
            }
        });
    }

    fn stats_tab(&mut self, ui: &mut egui::Ui) {
        let c = self.bsp.counts.clone();
        let rows: [(&str, usize, usize); 14] = [
            ("models", c.models, 512),
            ("planes", c.planes, 32767),
            ("vertices", c.vertices, 65535),
            ("nodes", c.nodes, 32767),
            ("texinfo", c.texinfo, 8192),
            ("faces", c.faces, 65535),
            ("clipnodes", c.clipnodes, 32767),
            ("leaves", c.leaves, 8192),
            ("marksurfaces", c.marksurfaces, 65535),
            ("edges", c.edges, 256000),
            ("surfedges", c.surfedges, 512000),
            ("textures", c.textures, 512),
            ("lightdata", c.lighting, 0x600000),
            ("entdata", c.entdata, 0x80000),
        ];
        ui.label("Использование лимитов движка/компилятора (как в выводе hlcsg/hlbsp):");
        egui::Grid::new("limits").num_columns(3).striped(true).show(ui, |ui| {
            for (n, v, max) in rows {
                ui.monospace(n);
                let f = v as f32 / max as f32;
                let col = if f > 1.0 {
                    Color32::from_rgb(220, 60, 60)
                } else if f > 0.9 {
                    Color32::from_rgb(230, 170, 40)
                } else {
                    Color32::from_rgb(70, 160, 90)
                };
                ui.add(egui::ProgressBar::new(f.min(1.0)).fill(col).desired_width(140.0).text(format!("{:.0}%", f * 100.0)));
                ui.monospace(format!("{v} / {max}"));
                ui.end_row();
            }
            ui.monospace("AllocBlock");
            match self.bsp.alloc_blocks {
                Some(n) => {
                    let f = n as f32 / 64.0;
                    ui.add(egui::ProgressBar::new(f).desired_width(140.0).text(format!("{n}/64")));
                    ui.monospace("блоков лайтмап");
                }
                None => {
                    ui.colored_label(Color32::RED, "ПЕРЕПОЛНЕН");
                    ui.monospace("> 64");
                }
            }
            ui.end_row();
        });
        ui.separator();
        ui.label(format!("visdata: {} байт", c.visibility));
        ui.label(format!("встроенные текстуры: {} КБ", c.texdata / 1024));
        ui.label(format!("сущностей: {}", self.bsp.entities.len()));
    }
}
