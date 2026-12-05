//! Sprite viewer (2D).

use crate::app::Pane;
use crate::formats::spr::{Sprite, FORMAT_NAMES, TYPE_NAMES};
use eframe::egui::{self, Color32, RichText};

#[derive(PartialEq, Clone, Copy)]
enum Mode {
    Game,
    Raw,
}

pub struct SpriteView {
    pub spr: Sprite,
    path: std::path::PathBuf,
    frame: usize,
    playing: bool,
    fps: f32,
    acc: f32,
    zoom: f32,
    bg: [f32; 3],
    mode: Mode,
    textures: Vec<Option<egui::TextureHandle>>,
    tex_key: (Mode, [u8; 3]),
    show_info: bool,
    show_origin: bool,
    filter: bool,
}

impl SpriteView {
    pub fn new(spr: Sprite, path: std::path::PathBuf) -> Self {
        let n = spr.frames.len();
        let zoom = if spr.frames.first().map(|f| f.width.max(f.height) <= 64).unwrap_or(false) { 4.0 } else { 1.0 };
        SpriteView {
            spr,
            path,
            frame: 0,
            playing: true,
            fps: 10.0,
            acc: 0.0,
            zoom,
            bg: [0.0, 0.0, 0.0],
            mode: Mode::Game,
            textures: vec![None; n],
            tex_key: (Mode::Game, [0, 0, 0]),
            show_info: true,
            show_origin: false,
            filter: false,
        }
    }

    fn bg8(&self) -> [u8; 3] {
        [(self.bg[0] * 255.0) as u8, (self.bg[1] * 255.0) as u8, (self.bg[2] * 255.0) as u8]
    }

    fn frame_tex(&mut self, ctx: &egui::Context, i: usize) -> egui::TextureHandle {
        let key = (self.mode, self.bg8());
        if key != self.tex_key {
            self.textures.iter_mut().for_each(|t| *t = None);
            self.tex_key = key;
        }
        if let Some(t) = &self.textures[i] {
            return t.clone();
        }
        let f = &self.spr.frames[i];
        let bg = self.bg8();
        let mut px = Vec::with_capacity(f.rgba.len());
        for c in f.rgba.chunks(4) {
            let out = match (self.mode, self.spr.tex_format) {
                (Mode::Raw, _) => [c[0], c[1], c[2], c[3]],
                (Mode::Game, 1) => [bg[0].saturating_add(c[0]), bg[1].saturating_add(c[1]), bg[2].saturating_add(c[2]), 255],
                (Mode::Game, _) => {
                    let a = c[3] as u32;
                    let mix = |s: u8, d: u8| ((s as u32 * a + d as u32 * (255 - a)) / 255) as u8;
                    [mix(c[0], bg[0]), mix(c[1], bg[1]), mix(c[2], bg[2]), 255]
                }
            };
            px.extend_from_slice(&out);
        }
        let opts = if self.filter { egui::TextureOptions::LINEAR } else { egui::TextureOptions::NEAREST };
        let t = ctx.load_texture(format!("spr{i}"), egui::ColorImage::from_rgba_unmultiplied([f.width as usize, f.height as usize], &px), opts);
        self.textures[i] = Some(t.clone());
        t
    }

    pub fn tick(&mut self, ctx: &egui::Context) {
        let n = self.spr.frames.len();
        if self.playing && n > 1 {
            let dt = ctx.input(|i| i.stable_dt).min(0.1);
            let interval = self.spr.frames[self.frame].interval.filter(|&v| v > 0.0).unwrap_or(1.0 / self.fps.max(0.1));
            self.acc += dt;
            while self.acc >= interval {
                self.acc -= interval;
                self.frame = (self.frame + 1) % n;
            }
            ctx.request_repaint();
        }
    }

    pub fn shortcuts(&mut self, ctx: &egui::Context, files_use_arrows: bool) {
        let n = self.spr.frames.len();
        if n == 0 {
            return;
        }
        if !ctx.text_edit_focused() {
            ctx.input(|i| {
                if i.key_pressed(egui::Key::Space) {
                    self.playing = !self.playing;
                }
                if !files_use_arrows && !i.modifiers.alt && i.key_pressed(egui::Key::ArrowRight) {
                    self.playing = false;
                    self.frame = (self.frame + 1) % n;
                }
                if !files_use_arrows && !i.modifiers.alt && i.key_pressed(egui::Key::ArrowLeft) {
                    self.playing = false;
                    self.frame = (self.frame + n - 1) % n;
                }
            });
        }
    }

    pub fn pane_ui(&mut self, ui: &mut egui::Ui, pane: Pane) {
        match pane {
            Pane::Viewport | Pane::Timeline if self.spr.frames.is_empty() => { ui.weak("В спрайте нет кадров"); }
            Pane::Viewport => self.viewport(ui),
            Pane::Timeline => self.controls(ui),
            Pane::List => self.frames(ui),
            Pane::Bones => { ui.weak("Только для моделей"); }
            Pane::Props => self.info(ui),
            Pane::Textures => self.palette(ui),
            Pane::Problems => {
                super::diag_list(ui, &self.spr.diags, &mut self.show_info, None, false);
            }
            _ => {}
        }
    }

    fn info(&mut self, ui: &mut egui::Ui) {
        let fps = self.fps.max(0.1);
        let total: f32 = self.spr.frames.iter().map(|f| f.interval.filter(|&v| v > 0.0).unwrap_or(1.0 / fps)).sum();
        ui.label(RichText::new(self.path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default()).strong());
        egui::Grid::new("sprinfo").num_columns(2).striped(true).show(ui, |ui| {
            let s = &self.spr;
            let mut row = |a: &str, b: String| {
                ui.label(a);
                ui.label(b);
                ui.end_row();
            };
            row("Тип", TYPE_NAMES.get(s.kind as usize).map(|x| x.to_string()).unwrap_or(format!("{}", s.kind)));
            row("Формат", FORMAT_NAMES.get(s.tex_format as usize).map(|x| x.to_string()).unwrap_or(format!("{}", s.tex_format)));
            row("Размер", format!("{}x{}", s.width, s.height));
            row("Кадров", format!("{} (в заголовке {})", s.frames.len(), s.numframes));
            row("Радиус", format!("{:.1}", s.radius));
            row("Длина луча", format!("{:.1}", s.beamlength));
            row("Синхронизация", if s.synctype == 0 { "синхронно".into() } else { "случайно".into() });
            row("Палитра", format!("{} цветов", s.palette_size));
            row("Длительность", format!("{total:.2} с при {fps:.1} fps"));
            if let Some(f) = s.frames.get(self.frame) {
                row("Текущий кадр", format!("#{} {}x{} начало ({}, {}){}", self.frame, f.width, f.height, f.origin[0], f.origin[1], f.group.map(|g| format!(" группа {g}")).unwrap_or_default()));
            }
        });
    }

    fn palette(&self, ui: &mut egui::Ui) {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(16.0 * 14.0, 16.0 * 14.0), egui::Sense::hover());
        let p = ui.painter_at(rect);
        for i in 0..self.spr.palette_size.min(256) {
            let c = &self.spr.palette[i * 3..i * 3 + 3];
            let r = egui::Rect::from_min_size(rect.min + egui::vec2((i % 16) as f32 * 14.0, (i / 16) as f32 * 14.0), egui::vec2(13.0, 13.0));
            p.rect_filled(r, 0.0, Color32::from_rgb(c[0], c[1], c[2]));
        }
    }

    fn frames(&mut self, ui: &mut egui::Ui) {
        let n = self.spr.frames.len();
        let ctx2 = ui.ctx().clone();
        ui.horizontal_wrapped(|ui| {
            for i in 0..n {
                let t = self.frame_tex(&ctx2, i);
                let f = &self.spr.frames[i];
                let s = 48.0 / f.width.max(f.height) as f32;
                let r = ui.add(egui::Button::image(egui::Image::new((t.id(), egui::vec2(f.width as f32 * s, f.height as f32 * s)))).selected(self.frame == i));
                if r.on_hover_text(format!("#{i}")).clicked() {
                    self.frame = i;
                    self.playing = false;
                }
            }
        });
    }

    fn controls(&mut self, ui: &mut egui::Ui) {
        let n = self.spr.frames.len();
        let fps = self.fps.max(0.1);
        let total: f32 = self.spr.frames.iter().map(|f| f.interval.filter(|&v| v > 0.0).unwrap_or(1.0 / fps)).sum();
        let elapsed: f32 = self.spr.frames[..self.frame].iter().map(|f| f.interval.filter(|&v| v > 0.0).unwrap_or(1.0 / fps)).sum::<f32>() + 0.0;
        ui.horizontal_wrapped(|ui| {
            if ui.button(if self.playing { "⏸" } else { "▶" }).clicked() {
                self.playing = !self.playing;
            }
            let mut f = self.frame;
            if ui.add(egui::Slider::new(&mut f, 0..=n - 1).text("кадр")).changed() {
                self.frame = f;
                self.playing = false;
            }
            ui.add(egui::DragValue::new(&mut self.fps).range(0.1..=120.0).suffix(" fps")).on_hover_text("В игре частота задаётся сущностью (framerate), по умолчанию 10");
            ui.monospace(format!("⏱ {elapsed:.2} / {total:.2} с"));
            ui.separator();
            ui.add(egui::Slider::new(&mut self.zoom, 0.25..=16.0).logarithmic(true).text("масштаб"));
            ui.separator();
            ui.selectable_value(&mut self.mode, Mode::Game, "Как в игре").on_hover_text("Смешивание с фоном по формату спрайта (Additive/IndexAlpha/AlphaTest)");
            ui.selectable_value(&mut self.mode, Mode::Raw, "Сырые пиксели");
            ui.label("Фон");
            ui.color_edit_button_rgb(&mut self.bg);
            ui.checkbox(&mut self.show_origin, "Начало координат");
            if ui.checkbox(&mut self.filter, "Сглаживание").changed() {
                self.tex_key.1 = [1, 2, 3]; // force rebuild
            }
        });
    }

    fn viewport(&mut self, ui: &mut egui::Ui) {
        let rect = ui.available_rect_before_wrap();
        let resp = ui.allocate_rect(rect, egui::Sense::drag());
        if resp.hovered() {
            let s = ui.input(|i| i.smooth_scroll_delta.y);
            if s != 0.0 {
                self.zoom = (self.zoom * (1.0 + s * 0.002)).clamp(0.25, 16.0);
            }
        }
        let p = ui.painter_at(rect);
        // checkerboard background for raw mode
        if self.mode == Mode::Raw {
            let cs = 16.0;
            let mut y = rect.top();
            let mut row = 0;
            while y < rect.bottom() {
                let mut x = rect.left();
                let mut col = row;
                while x < rect.right() {
                    let c = if col % 2 == 0 { Color32::from_gray(60) } else { Color32::from_gray(90) };
                    p.rect_filled(egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(cs, cs)).intersect(rect), 0.0, c);
                    x += cs;
                    col += 1;
                }
                y += cs;
                row += 1;
            }
        } else {
            let bg = self.bg8();
            p.rect_filled(rect, 0.0, Color32::from_rgb(bg[0], bg[1], bg[2]));
        }
        let t = self.frame_tex(ui.ctx(), self.frame);
        let f = &self.spr.frames[self.frame];
        let size = egui::vec2(f.width as f32, f.height as f32) * self.zoom;
        let r = egui::Rect::from_center_size(rect.center(), size);
        p.image(t.id(), r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        p.rect_stroke(r, 0.0, (1.0, Color32::from_white_alpha(40)), egui::StrokeKind::Outside);
        if self.show_origin {
            // origin is the offset of the upper-left corner relative to the sprite center (y up)
            let o = r.left_top() + egui::vec2(-f.origin[0] as f32, f.origin[1] as f32) * self.zoom;
            p.line_segment([o - egui::vec2(8.0, 0.0), o + egui::vec2(8.0, 0.0)], (1.5, Color32::RED));
            p.line_segment([o - egui::vec2(0.0, 8.0), o + egui::vec2(0.0, 8.0)], (1.5, Color32::RED));
        }
        p.text(rect.left_bottom() + egui::vec2(8.0, -8.0), egui::Align2::LEFT_BOTTOM, "колесо — масштаб, Пробел — пауза, стрелки — кадры", egui::FontId::proportional(11.0), Color32::from_white_alpha(140));
    }
}
