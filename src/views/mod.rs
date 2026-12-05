pub mod camera;
pub mod map_view;
pub mod model_view;
pub mod sprite_view;

use crate::diag::{Diag, Severity};
use eframe::egui::{self, Color32, RichText};

pub fn sev_icon(s: Severity) -> (&'static str, Color32) {
    match s {
        Severity::Error => ("⛔", Color32::from_rgb(255, 90, 90)),
        Severity::Warning => ("⚠", Color32::from_rgb(255, 200, 60)),
        Severity::Info => ("ℹ", Color32::from_rgb(120, 180, 255)),
    }
}

pub fn diag_summary(diags: &[Diag]) -> RichText {
    let e = diags.iter().filter(|d| d.severity == Severity::Error).count();
    let w = diags.iter().filter(|d| d.severity == Severity::Warning).count();
    let i = diags.iter().filter(|d| d.severity == Severity::Info).count();
    let txt = format!("⚠ Проблемы ({e} ⛔ {w} ⚠ {i} ℹ)");
    if e > 0 {
        RichText::new(txt).color(Color32::from_rgb(255, 110, 110))
    } else if w > 0 {
        RichText::new(txt).color(Color32::from_rgb(255, 200, 60))
    } else {
        RichText::new(txt)
    }
}

/// Shows the list of diagnostics; returns the index the user clicked ("перейти").
pub fn diag_list(ui: &mut egui::Ui, diags: &[Diag], show_info: &mut bool, selected: Option<usize>, scroll: bool) -> Option<usize> {
    let mut clicked = None;
    ui.checkbox(show_info, "Показывать информационные (ℹ)");
    if diags.iter().all(|d| d.severity == Severity::Info) {
        ui.label(RichText::new("✔ Серьёзных проблем не найдено").color(Color32::from_rgb(120, 220, 120)));
    }
    egui::ScrollArea::vertical().id_salt("diags").auto_shrink([false, false]).show(ui, |ui| {
        for (i, d) in diags.iter().enumerate() {
            if d.severity == Severity::Info && !*show_info {
                continue;
            }
            let (icon, col) = sev_icon(d.severity);
            let mut fr = egui::Frame::group(ui.style());
            if selected == Some(i) {
                fr = fr.stroke(egui::Stroke::new(1.5, ui.visuals().selection.bg_fill)).fill(ui.visuals().faint_bg_color);
            }
            let r = fr.show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(icon).color(col));
                    ui.label(RichText::new(&d.title).strong().color(col));
                });
                if !d.detail.is_empty() {
                    ui.label(&d.detail);
                }
                if d.bone.is_some() || d.seq.is_some() {
                    if ui.small_button("➡ показать").clicked() {
                        clicked = Some(i);
                    }
                }
            });
            if selected == Some(i) && scroll {
                r.response.scroll_to_me(Some(egui::Align::Center));
            }
        }
    });
    clicked
}

pub fn color_edit(ui: &mut egui::Ui, label: &str, c: &mut [f32; 3]) {
    ui.horizontal(|ui| {
        ui.label(label);
        ui.color_edit_button_rgb(c);
    });
}

/// Interface layout/appearance preferences shared by all views (persisted in the config).
#[derive(Clone, PartialEq)]
pub struct UiPrefs {
    pub theme: u8, // 0 dark, 1 light, 2 system
    pub zoom: f32,
    pub compact: bool,
    pub accent: [u8; 3],
}

impl Default for UiPrefs {
    fn default() -> Self {
        Self { theme: 0, zoom: 1.0, compact: false, accent: [0, 92, 128] }
    }
}

impl UiPrefs {
    pub fn to_config(&self) -> String {
        format!(
            "theme={}\nzoom={}\ncompact={}\naccent={},{},{}\n",
            self.theme, self.zoom, self.compact as u8, self.accent[0], self.accent[1], self.accent[2]
        )
    }

    pub fn read_config_line(&mut self, line: &str) {
        let Some((k, v)) = line.split_once('=') else { return };
        let b = v == "1";
        match k {
            "theme" => self.theme = v.parse().unwrap_or(0).min(2),
            "zoom" => self.zoom = v.parse().unwrap_or(1.0f32).clamp(0.6, 2.5),
            "compact" => self.compact = b,
            "accent" => {
                let c: Vec<u8> = v.split(',').filter_map(|x| x.parse().ok()).collect();
                if c.len() == 3 {
                    self.accent = [c[0], c[1], c[2]];
                }
            }
            _ => {}
        }
    }

    /// Applies theme, scale and spacing to the egui context.
    pub fn apply(&self, ctx: &egui::Context, allow_zoom: bool) {
        ctx.set_theme(match self.theme {
            1 => egui::ThemePreference::Light,
            2 => egui::ThemePreference::System,
            _ => egui::ThemePreference::Dark,
        });
        if allow_zoom && (ctx.zoom_factor() - self.zoom).abs() > 1e-3 {
            ctx.set_zoom_factor(self.zoom);
        }
        let accent = Color32::from_rgb(self.accent[0], self.accent[1], self.accent[2]);
        let compact = self.compact;
        ctx.all_styles_mut(|s| {
            s.visuals.selection.bg_fill = accent;
            // text on the accent: white or black, whichever reads better
            let lum = 0.299 * accent.r() as f32 + 0.587 * accent.g() as f32 + 0.114 * accent.b() as f32;
            s.visuals.selection.stroke.color = if lum > 150.0 { Color32::BLACK } else { Color32::WHITE };
            if compact {
                s.spacing.item_spacing = egui::vec2(5.0, 2.0);
                s.spacing.button_padding = egui::vec2(3.0, 0.0);
                s.spacing.interact_size.y = 16.0;
            } else {
                s.spacing.item_spacing = egui::vec2(8.0, 3.0);
                s.spacing.button_padding = egui::vec2(4.0, 1.0);
                s.spacing.interact_size.y = 18.0;
            }
        });
    }

    /// Settings menu contents ("Вид").
    pub fn menu(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Оформление").strong());
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.theme, 0, "Тёмная");
            ui.selectable_value(&mut self.theme, 1, "Светлая");
            ui.selectable_value(&mut self.theme, 2, "Как в системе");
        });
        ui.horizontal(|ui| {
            ui.label("Масштаб");
            if ui.button("−").on_hover_text("Ctrl −").clicked() {
                self.zoom = ((self.zoom - 0.1) * 20.0).round() / 20.0;
            }
            // applied on release only: changing the scale while dragging moves the slider under the cursor
            ui.add(egui::Slider::new(&mut self.zoom, 0.6..=2.5).step_by(0.05).fixed_decimals(2).suffix("×"));
            if ui.button("+").on_hover_text("Ctrl +").clicked() {
                self.zoom = ((self.zoom + 0.1) * 20.0).round() / 20.0;
            }
            if ui.button("1×").on_hover_text("Ctrl 0").clicked() {
                self.zoom = 1.0;
            }
        });
        self.zoom = self.zoom.clamp(0.6, 2.5);
        ui.checkbox(&mut self.compact, "Компактный режим");
        ui.horizontal(|ui| {
            ui.label("Акцентный цвет");
            let mut c = Color32::from_rgb(self.accent[0], self.accent[1], self.accent[2]);
            if ui.color_edit_button_srgba(&mut c).changed() {
                self.accent = [c.r(), c.g(), c.b()];
            }
            for (name, rgb) in [("синий", [0, 92, 128]), ("зелёный", [40, 110, 50]), ("оранжевый", [170, 90, 20]), ("фиолет.", [100, 60, 150])] {
                if ui.small_button(name).clicked() {
                    self.accent = rgb;
                }
            }
        });
        if ui.button("Сбросить вид").clicked() {
            *self = UiPrefs::default();
        }
    }
}

/// Collapsible section with a bold header; remembers its open state.
pub fn section<R>(ui: &mut egui::Ui, title: &str, default_open: bool, body: impl FnOnce(&mut egui::Ui) -> R) -> Option<R> {
    let r = egui::CollapsingHeader::new(RichText::new(title).strong().size(13.5)).default_open(default_open).show(ui, |ui| {
        ui.add_space(2.0);
        let r = body(ui);
        ui.add_space(4.0);
        r
    });
    r.body_returned
}

/// Key/value row for a two-column Grid. Long values are truncated (full text on hover),
/// so they can never stretch the panel.
pub fn kv(ui: &mut egui::Ui, key: &str, value: impl Into<String>) {
    let value = value.into();
    ui.label(RichText::new(key).weak());
    ui.add(egui::Label::new(value.clone()).truncate()).on_hover_text(value);
    ui.end_row();
}
