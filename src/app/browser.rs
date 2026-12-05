//! File navigation, lazy directory tree and recent files.

use super::*;
use egui::{Key, PointerButton};

enum Navigation {
    Back,
    Forward,
    Parent,
}

impl App {
    fn reset_search(&mut self) {
        self.search_results = None;
        self.search_job = None;
        if !self.filter.is_empty() {
            self.search();
        }
    }

    fn refresh(&mut self) {
        self.entries.clear();
        self.reset_search();
    }

    fn set_root(&mut self, path: PathBuf) {
        self.dir = path;
        self.filter.clear();
        self.selected = None;
        self.path_edit = None;
        self.reset_search();
        self.save_config();
    }

    fn go_to(&mut self, path: PathBuf) {
        let path = std::fs::canonicalize(&path).unwrap_or(path);
        if path != self.dir && path.is_dir() {
            let old = self.dir.clone();
            self.set_root(path);
            self.back.push(old);
            self.forward.clear();
        }
    }

    fn navigate(&mut self, action: Navigation) {
        match action {
            Navigation::Parent => {
                if let Some(parent) = self.dir.parent() {
                    self.go_to(parent.to_path_buf());
                }
            }
            Navigation::Back | Navigation::Forward => {
                let (from, to) = if matches!(action, Navigation::Back) {
                    (&mut self.back, &mut self.forward)
                } else {
                    (&mut self.forward, &mut self.back)
                };
                while let Some(path) = from.pop() {
                    if path.is_dir() {
                        to.push(self.dir.clone());
                        self.set_root(path);
                        break;
                    }
                }
            }
        }
    }

    pub(super) fn browser_hotkeys(&mut self, ctx: &egui::Context) {
        let editing = ctx.text_edit_focused();
        let action = ctx.input_mut(|i| {
            if i.pointer.button_pressed(PointerButton::Extra1) || (!editing && i.modifiers.alt && i.consume_key(egui::Modifiers::ALT, Key::ArrowLeft)) {
                Some(Navigation::Back)
            } else if i.pointer.button_pressed(PointerButton::Extra2) || (!editing && i.modifiers.alt && i.consume_key(egui::Modifiers::ALT, Key::ArrowRight)) {
                Some(Navigation::Forward)
            } else if !editing && i.consume_key(egui::Modifiers::NONE, Key::Backspace) {
                Some(Navigation::Parent)
            } else {
                None
            }
        });
        if let Some(action) = action {
            self.navigate(action);
            ctx.request_repaint();
        }
    }

    fn path_bar(&mut self, ui: &mut egui::Ui) {
        let mut go = None;
        if let Some(edit) = &mut self.path_edit {
            let response = ui.add(egui::TextEdit::singleline(edit).id_salt("path_edit").desired_width(f32::INFINITY));
            if response.lost_focus() {
                if ui.input(|i| i.key_pressed(Key::Enter)) {
                    go = Some(resolve_path(&self.dir, edit.trim()));
                }
                self.path_edit = None;
            }
        } else {
            let ancestors: Vec<_> = self.dir.ancestors().collect();
            let mut width = (ui.available_width() - 30.0).max(0.0);
            let mut count = 0;
            for path in &ancestors {
                let label = breadcrumb_name(path);
                let font = egui::TextStyle::Button.resolve(ui.style());
                let needed = ui.painter().layout_no_wrap(label, font, ui.visuals().text_color()).size().x
                    + 2.0 * ui.spacing().button_padding.x + ui.spacing().item_spacing.x;
                if needed > width {
                    break;
                }
                width -= needed;
                count += 1;
            }
            let row = ui.horizontal(|ui| {
                if count < ancestors.len() {
                    ui.menu_button("…", |ui| {
                        for path in ancestors[count..].iter().rev() {
                            if ui.button(path.display().to_string()).clicked() {
                                go = Some(path.to_path_buf());
                                ui.close();
                            }
                        }
                    });
                }
                for path in ancestors[..count].iter().rev() {
                    if ui.small_button(breadcrumb_name(path)).on_hover_text(path.display().to_string()).clicked() {
                        go = Some(path.to_path_buf());
                    }
                }
                if count == 0 {
                    ui.add(egui::Label::new(self.dir.display().to_string()).truncate());
                }
                ui.allocate_space(egui::vec2(ui.available_width(), 0.0));
            });
            if row.response.contains_pointer() && ui.input(|i| i.pointer.button_clicked(PointerButton::Secondary)) {
                self.path_edit = Some(self.dir.display().to_string());
                let id = ui.make_persistent_id("path_edit");
                ui.memory_mut(|m| m.request_focus(id));
                ui.ctx().request_repaint();
            }
        }
        if let Some(path) = go {
            if path.is_dir() {
                self.go_to(path);
            } else if path.is_file() {
                self.pending = Some(std::fs::canonicalize(&path).unwrap_or(path));
            } else {
                self.error = Some(format!("Путь не найден: {}", path.display()));
            }
        }
    }

    fn places(&mut self, ui: &mut egui::Ui) {
        let mut go = None;
        egui::CollapsingHeader::new("Места").show(ui, |ui| {
            for game in &self.games {
                let name = breadcrumb_name(game);
                if ui.button(&name).on_hover_text(game.display().to_string()).clicked() {
                    go = Some(game.clone());
                }
                for m in ["cstrike", "cstrike_downloads", "valve"] {
                    let path = game.join(m);
                    if path.is_dir() && ui.button(format!("{name} › {m}")).on_hover_text(path.display().to_string()).clicked() {
                        go = Some(path);
                    }
                }
            }
            if let Some(home) = std::env::var_os("HOME") {
                if ui.button("Домашняя папка").clicked() {
                    go = Some(PathBuf::from(home));
                }
            }
            if ui.button("/").clicked() {
                go = Some(PathBuf::from("/"));
            }
        });
        if let Some(path) = go {
            self.go_to(path);
        }
    }

    fn visible_entries(&mut self) -> Vec<(usize, Entry)> {
        if !self.filter.is_empty() {
            return self.search_results.iter().flat_map(|(_, paths)| paths).map(|path| (0, Entry {
                path: path.clone(),
                name: breadcrumb_name(path),
                is_dir: false,
                size: None,
            })).collect();
        }
        let flags = self.show_flags();
        let mut rows = Vec::new();
        let mut stack = vec![(0, self.entries.entry(self.dir.clone()).or_insert_with(|| read_entries(&self.dir, flags)).clone().into_iter())];
        while let Some((depth, entries)) = stack.last_mut() {
            if let Some(entry) = entries.next() {
                let depth = *depth;
                let children = if entry.is_dir && self.expanded.contains(&entry.path) {
                    let children = self.entries.entry(entry.path.clone()).or_insert_with(|| read_entries(&entry.path, flags));
                    Some(children.clone().into_iter())
                } else {
                    None
                };
                rows.push((depth, entry));
                if let Some(children) = children {
                    stack.push((depth + 1, children));
                }
            } else {
                stack.pop();
            }
        }
        rows
    }

    pub(super) fn browser(&mut self, ui: &mut egui::Ui) {
        self.files_hovered = ui.rect_contains_pointer(ui.available_rect_before_wrap());
        ui.horizontal(|ui| {
            if ui.add_enabled(!self.back.is_empty(), egui::Button::new("◀")).on_hover_text("Назад (Alt+←)").clicked() {
                self.navigate(Navigation::Back);
            }
            if ui.add_enabled(!self.forward.is_empty(), egui::Button::new("▶")).on_hover_text("Вперёд (Alt+→)").clicked() {
                self.navigate(Navigation::Forward);
            }
            if ui.add_enabled(self.dir.parent().is_some(), egui::Button::new("⬆")).on_hover_text("Родительская папка (Backspace)").clicked() {
                self.navigate(Navigation::Parent);
            }
            if ui.button("⟳").on_hover_text("Обновить").clicked() {
                self.refresh();
            }
        });
        self.path_bar(ui);
        self.places(ui);
        ui.horizontal_wrapped(|ui| {
            let mut changed = ui.checkbox(&mut self.show_mdl, "mdl").changed();
            changed |= ui.checkbox(&mut self.show_spr, "spr").changed();
            changed |= ui.checkbox(&mut self.show_bsp, "bsp").changed();
            changed |= ui.checkbox(&mut self.hide_seq_files, "скрыть T/01").on_hover_text("Скрыть вспомогательные xxxT.mdl и xxx01.mdl").changed();
            if changed {
                self.refresh();
            }
        });
        let response = ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("поиск во вложенных папках").desired_width(f32::INFINITY));
        if response.changed() {
            self.selected = None;
            self.reset_search();
        }
        ui.separator();
        if self.search_job.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak("Поиск…");
            });
        } else if let Some((_, paths)) = &self.search_results {
            ui.weak(format!("Найдено: {}", paths.len()));
        }

        let rows = self.visible_entries();
        if (self.files_hovered || self.files_focused) && !ui.ctx().text_edit_focused() {
            self.tree_keys(ui, &rows);
        }
        let reveal = std::mem::take(&mut self.reveal_selection);
        let mut enter = None;
        egui::ScrollArea::vertical().id_salt("browser_tree").auto_shrink([false, false]).show(ui, |ui| {
            for (depth, entry) in &rows {
                let response = self.tree_row(ui, *depth, entry);
                if reveal && self.selected.as_ref() == Some(&entry.path) {
                    response.scroll_to_me(None);
                }
                if response.clicked() || response.double_clicked() {
                    self.selected = Some(entry.path.clone());
                    ui.memory_mut(|memory| memory.surrender_focus(response.id));
                    if entry.is_dir && !(response.double_clicked() || ui.input(|i| i.modifiers.ctrl)) {
                        if !self.expanded.remove(&entry.path) {
                            self.expanded.insert(entry.path.clone());
                        }
                        ui.ctx().request_repaint();
                    } else {
                        enter = Some(entry);
                    }
                }
            }
        });
        if let Some(entry) = enter {
            self.enter_entry(entry);
        }
    }

    fn tree_row(&self, ui: &mut egui::Ui, depth: usize, entry: &Entry) -> egui::Response {
        let height = ui.spacing().interact_size.y.max(17.0);
        let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::click());
        if !ui.is_rect_visible(rect) {
            return response;
        }
        let selected = self.selected.as_ref() == Some(&entry.path) || self.current.as_ref() == Some(&entry.path);
        let visuals = ui.visuals();
        let painter = ui.painter_at(rect);
        if selected || response.hovered() {
            painter.rect_filled(rect, 3.0, if selected { visuals.selection.bg_fill } else { visuals.widgets.hovered.weak_bg_fill });
        }

        let guide = egui::Stroke::new(1.0, visuals.widgets.inactive.bg_stroke.color);
        let indent = (depth as f32 * 12.0).min(rect.width() * 0.5);
        for i in 0..(indent / 12.0) as usize {
            let x = rect.left() + 9.0 + i as f32 * 12.0;
            painter.line_segment([egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom() + ui.spacing().item_spacing.y)], guide);
        }

        let weak = if selected { visuals.selection.stroke.color.gamma_multiply(0.75) } else { visuals.weak_text_color() };
        let font = egui::TextStyle::Body.resolve(ui.style());
        let small = egui::TextStyle::Small.resolve(ui.style());
        let size = entry.size.or_else(|| {
            (!self.filter.is_empty()).then(|| entry.path.metadata().ok().map(|m| m.len())).flatten()
        });
        let mut right = rect.right() - 3.0;
        if let Some(bytes) = size {
            let size_rect = painter.text(egui::pos2(right, rect.center().y), egui::Align2::RIGHT_CENTER, format!("{} КБ", bytes.div_ceil(1024)), small.clone(), weak);
            right = size_rect.left() - 6.0;
        }
        let left = rect.left() + 4.0 + indent;
        let text = painter.with_clip_rect(egui::Rect::from_min_max(egui::pos2(left, rect.top()), egui::pos2(right.max(left), rect.bottom())));
        let (label, color) = if entry.is_dir {
            let icon = if self.expanded.contains(&entry.path) { "▼ 📂" } else { "▶ 📁" };
            let color = if self.entries.get(&entry.path).is_some_and(Vec::is_empty) { weak } else { visuals.text_color() };
            (format!("{icon} {}", entry.name), color)
        } else {
            (entry.name.clone(), file_color(&entry.path, visuals.dark_mode))
        };
        let color = if selected { visuals.selection.stroke.color } else { color };
        let label_rect = text.text(egui::pos2(left, rect.center().y), egui::Align2::LEFT_CENTER, label, font, color);
        if !self.filter.is_empty() {
            if let Some(parent) = entry.path.parent().and_then(|p| p.strip_prefix(&self.dir).ok()).filter(|p| !p.as_os_str().is_empty()) {
                text.text(egui::pos2(label_rect.right() + 6.0, rect.center().y), egui::Align2::LEFT_CENTER, parent.display().to_string(), small, weak);
            }
        }
        response.on_hover_text(entry.path.display().to_string())
    }

    fn enter_entry(&mut self, entry: &Entry) {
        if entry.is_dir {
            self.go_to(entry.path.clone());
        } else {
            self.pending = Some(entry.path.clone());
        }
    }

    fn tree_keys(&mut self, ui: &egui::Ui, rows: &[(usize, Entry)]) {
        let key = ui.input_mut(|i| {
            if i.modifiers.alt {
                return None;
            }
            [Key::ArrowUp, Key::ArrowDown, Key::ArrowLeft, Key::ArrowRight, Key::Enter]
                .into_iter().find(|&key| i.consume_key(egui::Modifiers::NONE, key))
        });
        let Some(key) = key else { return };
        let current = self.selected.as_ref().or(self.current.as_ref());
        let index = rows.iter().position(|(_, entry)| Some(&entry.path) == current);
        match key {
            Key::ArrowUp | Key::ArrowDown => {
                let new = index.map_or(if key == Key::ArrowUp { rows.len().saturating_sub(1) } else { 0 }, |i| {
                    if key == Key::ArrowUp { i.saturating_sub(1) } else { (i + 1).min(rows.len() - 1) }
                });
                self.selected = rows.get(new).map(|(_, entry)| entry.path.clone());
                self.reveal_selection = true;
            }
            _ => {
                let Some(index) = index else { return };
                let (depth, entry) = &rows[index];
                match key {
                    Key::Enter => self.enter_entry(entry),
                    Key::ArrowRight if entry.is_dir => { self.expanded.insert(entry.path.clone()); }
                    Key::ArrowLeft => {
                        if !self.expanded.remove(&entry.path) {
                            if let Some((_, parent)) = rows[..index].iter().rev().find(|(d, _)| d < depth) {
                                self.selected = Some(parent.path.clone());
                                self.reveal_selection = true;
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        ui.ctx().request_repaint();
    }

    pub(super) fn cycle_files(&mut self, ctx: &egui::Context) {
        if ctx.text_edit_focused() {
            return;
        }
        let (next, prev) = ctx.input(|i| (i.key_pressed(Key::PageDown), i.key_pressed(Key::PageUp)));
        if !(next || prev) {
            return;
        }
        let files: Vec<_> = self.visible_entries().into_iter().filter(|(_, e)| !e.is_dir).map(|(_, e)| e.path).collect();
        if files.is_empty() {
            return;
        }
        let cur = self.current.as_ref().and_then(|c| files.iter().position(|f| f == c));
        let idx = match cur {
            Some(i) if next => (i + 1) % files.len(),
            Some(i) => (i + files.len() - 1) % files.len(),
            None => 0,
        };
        self.selected = Some(files[idx].clone());
        self.reveal_selection = true;
        self.pending = self.selected.clone();
    }

    pub(super) fn recent_ui(&mut self, ui: &mut egui::Ui, menu: bool) {
        if self.recent.is_empty() {
            ui.weak("Недавних файлов нет");
            return;
        }
        if ui.button("Очистить").clicked() {
            self.recent.clear();
            self.save_config();
            return;
        }
        egui::ScrollArea::vertical().id_salt("recent_list").max_height(if menu { 480.0 } else { f32::INFINITY }).show(ui, |ui| {
            for path in self.recent.clone() {
                let icon = match ext_of(&path).as_str() {
                    "mdl" => "👤",
                    "spr" => "🖼",
                    _ => "📦",
                };
                let title = file_label(&path, format!("{icon} {}", breadcrumb_name(&path)), ui.visuals().dark_mode);
                let row = ui.vertical(|ui| {
                    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                    let selected = self.current.as_ref() == Some(&path);
                    ui.add_sized([ui.available_width(), ui.spacing().interact_size.y], egui::Button::selectable(selected, title))
                        .union(ui.weak(path.parent().unwrap_or(Path::new("")).display().to_string()))
                });
                let response = row.inner.on_hover_text(path.display().to_string());
                if response.clicked() {
                    self.pending = Some(path.clone());
                    if menu {
                        ui.close();
                    }
                }
                response.context_menu(|ui| {
                    if ui.button("Показать в файлах").clicked() {
                        if let Some(parent) = path.parent() {
                            self.go_to(parent.to_path_buf());
                            self.filter.clear();
                            self.reset_search();
                            match ext_of(&path).as_str() {
                                "mdl" => self.show_mdl = true,
                                "spr" => self.show_spr = true,
                                "bsp" => self.show_bsp = true,
                                _ => {}
                            }
                            if is_aux_mdl(&path) {
                                self.hide_seq_files = false;
                            }
                            self.entries.clear();
                            self.selected = Some(path.clone());
                            self.reveal_selection = true;
                            self.activate_pane = Some(Pane::Files);
                        }
                        ui.close();
                    }
                    if ui.button("Убрать из списка").clicked() {
                        self.recent.retain(|p| p != &path);
                        self.save_config();
                        ui.close();
                    }
                });
            }
        });
    }
}

fn resolve_path(root: &Path, text: &str) -> PathBuf {
    if text == "~" || text.starts_with("~/") {
        return PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(text.get(2..).unwrap_or(""));
    }
    root.join(text)
}

fn breadcrumb_name(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

fn read_entries(dir: &Path, flags: [bool; 4]) -> Vec<Entry> {
    let Ok(entries) = std::fs::read_dir(dir) else { return vec![] };
    let mut rows: Vec<_> = entries.flatten().filter_map(|entry| {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            return None;
        }
        let metadata = path.metadata().ok()?;
        let is_dir = metadata.is_dir();
        if is_dir || (metadata.is_file() && wanted_ext(&path, flags)) {
            Some(Entry { path, name, is_dir, size: (!is_dir).then_some(metadata.len()) })
        } else {
            None
        }
    }).collect();
    rows.sort_by_cached_key(|entry| (!entry.is_dir, entry.name.to_lowercase(), entry.name.clone()));
    rows
}
