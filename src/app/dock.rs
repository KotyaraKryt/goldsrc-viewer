//! Dock layout, tab dispatch and native tool windows.

use super::{App, View, config_path};
use eframe::egui::{self, RichText};
use egui_dock::{DockArea, DockState, Node, NodeIndex, NodePath, TabViewer, Translations};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Pane {
    Files, Recent, Viewport, Timeline, List, Bones, Props, Textures, Problems,
}

impl Pane {
    const ALL: [Self; 9] = [Self::Files, Self::Recent, Self::Viewport, Self::Timeline, Self::List, Self::Bones, Self::Props, Self::Textures, Self::Problems];
    const INSPECTOR: [Self; 5] = [Self::List, Self::Bones, Self::Props, Self::Textures, Self::Problems];
}

fn default_dock() -> DockState<Pane> {
    use Pane::*;
    let mut dock = DockState::new(vec![Viewport]);
    let tree = dock.main_surface_mut();
    let [middle, _] = tree.split_left(NodeIndex::root(), 0.21, vec![Files, Recent]);
    let [center, right] = tree.split_right(middle, 0.65, vec![List, Bones, Props, Textures]);
    let [viewport, _] = tree.split_below(center, 0.85, vec![Timeline]);
    tree.split_below(right, 0.64, vec![Problems]);
    dock.set_focused_node_and_surface(NodePath::new(egui_dock::SurfaceIndex::main(), viewport));
    dock
}

type Detached = Vec<(Pane, egui::ViewportId)>;

pub(super) struct Layout {
    dock: DockState<Pane>,
    detached: Detached,
    fullscreen: Option<(DockState<Pane>, Detached)>,
    saved: Option<Vec<u8>>,
    context: Option<egui::Context>,
}

impl Layout {
    pub(super) fn load() -> Self {
        let saved = std::fs::read(config_path().with_file_name("layout.json")).ok();
        let dock = saved.as_deref().and_then(decode_layout).unwrap_or_else(default_dock);
        Self { dock, detached: vec![], fullscreen: None, saved, context: None }
    }

    pub(super) fn save(&mut self, ctx: Option<&egui::Context>) {
        if let Some(ctx) = ctx {
            self.context = Some(ctx.clone());
        }
        let (dock, detached) = self.fullscreen.as_ref().map(|(d, w)| (d, w)).unwrap_or((&self.dock, &self.detached));
        let Ok(data) = encode_layout(dock, detached, self.context.as_ref()) else { return };
        if self.saved.as_ref() == Some(&data) {
            return;
        }
        let path = config_path().with_file_name("layout.json");
        let temp = path.with_extension(format!("{}.tmp", std::process::id()));
        if std::fs::create_dir_all(path.parent().unwrap()).and_then(|()| std::fs::write(&temp, &data)).and_then(|()| std::fs::rename(temp, path)).is_ok() {
            self.saved = Some(data);
        }
    }

    fn contains(&self, pane: Pane) -> bool {
        self.dock.find_tab(&pane).is_some() || self.detached.iter().any(|&(p, _)| p == pane)
    }

    fn remove(&mut self, pane: Pane) {
        if let Some(path) = self.dock.find_tab(&pane) {
            self.dock.remove_tab(path);
        }
        self.detached.retain(|&(p, _)| p != pane);
    }

    fn toggle(&mut self, panes: &[Pane]) {
        if panes.iter().any(|&p| self.contains(p)) {
            for &pane in panes {
                self.remove(pane);
            }
        } else {
            for &pane in panes.iter().rev() {
                self.dock.push_to_focused_leaf(pane);
            }
        }
    }

    fn toggle_fullscreen(&mut self) {
        if let Some((dock, detached)) = self.fullscreen.take() {
            self.dock = dock;
            self.detached = detached;
        } else {
            let dock = std::mem::replace(&mut self.dock, DockState::new(vec![Pane::Viewport]));
            self.fullscreen = Some((dock, std::mem::take(&mut self.detached)));
        }
    }
}

fn decode_layout(data: &[u8]) -> Option<DockState<Pane>> {
    let dock = serde_json::from_slice::<DockState<Pane>>(data).ok()?;
    if !matches!(dock.get_surface(egui_dock::SurfaceIndex::main()), Some(egui_dock::Surface::Main(_))) {
        return None;
    }
    let mut seen = std::collections::HashSet::new();
    dock.iter_all_tabs().all(|(_, pane)| seen.insert(*pane)).then_some(())?;
    Some(dock)
}

fn encode_layout(dock: &DockState<Pane>, detached: &Detached, ctx: Option<&egui::Context>) -> serde_json::Result<Vec<u8>> {
    let mut dock = dock.clone();
    for &(pane, _) in detached {
        dock.push_to_first_leaf(pane);
    }
    for index in 1..dock.surfaces_count() {
        let surface = egui_dock::SurfaceIndex(index);
        // DockArea's in-app windows store their live position in egui's Area state.
        let id = egui::Id::from(format!("window {surface:?}"));
        let position = ctx.and_then(|ctx| egui::AreaState::load(ctx, id)).map(|area| area.left_top_pos());
        let size = dock.get_surface(surface).and_then(egui_dock::Surface::node_tree)
            .and_then(egui_dock::Tree::root_node).and_then(Node::rect)
            .filter(|rect| rect.is_finite() && rect.is_positive()).map(|rect| rect.size());
        if let Some(window) = dock.get_window_state_mut(surface) {
            if let Some(position) = position.filter(|p| p.is_finite()) {
                window.set_position(position);
            }
            if let Some(size) = size {
                window.set_size(size);
            }
        }
    }
    // The dock recomputes node geometry. Rect::NOTHING does not round-trip through JSON.
    for (_, node) in dock.iter_all_nodes_mut() {
        node.set_rect(egui::Rect::ZERO);
        if let Node::Leaf(leaf) = node {
            leaf.viewport = egui::Rect::ZERO;
        }
    }
    serde_json::to_vec(&dock)
}

impl App {
    fn pane_title(&self, pane: Pane) -> RichText {
        use Pane::*;
        RichText::new(match (pane, &self.view) {
            (Files, _) => "📂 Файлы",
            (Recent, _) => "🕘 Недавние",
            (Viewport, _) => "👁 Просмотр",
            (Timeline, View::Sprite(_)) => "⏱ Проигрыватель",
            (Timeline, _) => "⏱ Таймлайн",
            (List, View::Model(_)) => "🎞 Анимации",
            (List, View::Map(_)) => "🎯 Сущности",
            (List, View::Sprite(_)) => "🎞 Кадры",
            (List, View::None) => "🎞 Список",
            (Bones, _) => "💀 Кости",
            (Props, View::Model(_)) => "👤 Модель",
            (Props, View::Map(_)) => "📊 Карта",
            (Props, View::Sprite(_)) => "📦 Спрайт",
            (Props, View::None) => "📦 Свойства",
            (Textures, View::Sprite(_)) => "🖼 Палитра",
            (Textures, _) => "🖼 Текстуры",
            (Problems, View::None) => "⚠ Проблемы",
            (Problems, view) => return crate::views::diag_summary(match view {
                View::Model(m) => &m.diags,
                View::Map(m) => &m.bsp.diags,
                View::Sprite(s) => &s.spr.diags,
                View::None => unreachable!(),
            }),
        })
    }

    fn pane_ui(&mut self, ui: &mut egui::Ui, pane: Pane) {
        match pane {
            Pane::Files => self.browser(ui),
            Pane::Recent => self.recent_ui(ui, false),
            _ => match &mut self.view {
                View::None if pane == Pane::Viewport => {
                    ui.centered_and_justified(|ui| {
                        ui.label(RichText::new("GoldSrc Viewer — модели, спрайты и карты GoldSrc / CS 1.6\n\nВыберите файл в панели слева или перетащите его в окно").size(18.0).weak());
                    });
                }
                View::None => { ui.weak("Откройте файл"); }
                View::Model(m) => m.pane_ui(ui, pane),
                View::Map(m) => m.pane_ui(ui, pane),
                View::Sprite(s) if matches!(pane, Pane::Timeline | Pane::List | Pane::Props | Pane::Textures) => {
                    egui::ScrollArea::vertical().show(ui, |ui| s.pane_ui(ui, pane));
                }
                View::Sprite(s) => s.pane_ui(ui, pane),
            },
        }
    }

    pub(super) fn windows_menu(&mut self, ui: &mut egui::Ui) {
        let font = egui::TextStyle::Button.resolve(ui.style());
        let label = if ui.fonts_mut(|fonts| fonts.has_glyph(&font, '🪟')) { "🪟 Окна" } else { "▣ Окна" };
        ui.menu_button(label, |ui| {
            ui.add_enabled_ui(self.layout.fullscreen.is_none(), |ui| {
                for pane in Pane::ALL {
                    let mut present = self.layout.contains(pane);
                    if ui.checkbox(&mut present, self.pane_title(pane)).changed() {
                        self.layout.toggle(&[pane]);
                    }
                }
            });
            ui.separator();
            if ui.button("Сбросить раскладку").clicked() {
                self.layout.dock = default_dock();
                self.layout.detached.clear();
                self.layout.fullscreen = None;
                self.last_pane = Pane::List;
                ui.close();
            }
        });
    }

    pub(super) fn panel_hotkeys(&mut self, ctx: &egui::Context) {
        use egui::Key;
        ctx.input(|i| {
            if i.key_pressed(Key::F11) {
                self.layout.toggle_fullscreen();
            }
            if self.layout.fullscreen.is_none() {
                for (key, panes) in [(Key::F1, &[Pane::Files][..]), (Key::F2, &Pane::INSPECTOR[..]), (Key::F3, &[Pane::Timeline][..])] {
                    if i.key_pressed(key) {
                        self.layout.toggle(panes);
                    }
                }
            }
        });
    }

    pub(super) fn dock_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        match &mut self.view {
            View::Model(m) => m.tick(&ctx),
            View::Sprite(s) => s.tick(&ctx),
            View::Map(m) => m.release_mouse_look(&ctx),
            View::None => {}
        }

        let mut dock = std::mem::replace(&mut self.layout.dock, DockState::new(vec![]));
        dock.translations = translations();
        let mut style = egui_dock::Style::from_egui(ui.style());
        style.tab_bar.height = 24.0;
        style.tab_bar.show_scroll_bar_on_overflow = true;
        style.separator.width = 1.0;
        style.separator.extra = 80.0;
        style.tab.tab_body.inner_margin = egui::Margin::same(4);
        let selection = ui.visuals().selection;
        let tab = &mut style.tab;
        for active in [&mut tab.active, &mut tab.active_with_kb_focus, &mut tab.focused, &mut tab.focused_with_kb_focus] {
            active.bg_fill = selection.bg_fill;
            active.text_color = selection.stroke.color;
        }
        for interaction in [&mut tab.active, &mut tab.active_with_kb_focus, &mut tab.focused, &mut tab.focused_with_kb_focus, &mut tab.inactive, &mut tab.inactive_with_kb_focus, &mut tab.hovered] {
            interaction.corner_radius = egui::CornerRadius { nw: 4, ne: 4, ..Default::default() };
        }
        self.files_hovered = false;
        self.files_focused = dock.find_active_focused().is_some_and(|(_, pane)| *pane == Pane::Files);
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
            let bounds = ui.available_rect_before_wrap();
            DockArea::new(&mut dock).style(style).window_bounds(bounds).show_secondary_button_hint(false).show_inside(ui, self);
        });
        if let Some(pane) = self.detach_request.take()
            && let Some(path) = dock.find_tab(&pane)
        {
            dock.remove_tab(path);
            self.layout.detached.push((pane, egui::ViewportId::from_hash_of(("tool", pane))));
        }

        let focused = dock.find_active_focused().map(|(_, pane)| *pane);
        if ctx.input(|i| i.focused)
            && let Some(pane) = focused.filter(|&p| p != Pane::Viewport)
        {
            self.last_pane = pane;
        }
        self.files_focused = focused == Some(Pane::Files);
        let files_use_arrows = self.files_focused || self.files_hovered;
        if ctx.input(|i| i.focused) {
            self.view_shortcuts(&ctx, files_use_arrows);
        }

        let mut layout_busy = ctx.input(|i| i.pointer.any_down());
        for (pane, id) in std::mem::take(&mut self.layout.detached) {
            self.files_hovered = false;
            let builder = egui::ViewportBuilder::default().with_title(self.pane_title(pane).text()).with_inner_size([420.0, 600.0]);
            let returned = ctx.show_viewport_immediate(id, builder, |ui, class| {
                if class != egui::ViewportClass::EmbeddedWindow && ui.input(|i| i.viewport().close_requested()) {
                    return true;
                }
                layout_busy |= ui.input(|i| i.pointer.any_down());
                let focused = class != egui::ViewportClass::EmbeddedWindow && ui.input(|i| i.viewport().focused == Some(true));
                self.files_focused = focused && pane == Pane::Files;
                if self.files_focused {
                    self.browser_hotkeys(ui.ctx());
                }
                let mut body = |ui: &mut egui::Ui| {
                    if ui.button("Вернуть в окно программы").clicked() {
                        return true;
                    }
                    ui.separator();
                    if pane == Pane::Timeline && matches!(self.view, View::Model(_)) {
                        egui::ScrollArea::vertical().show(ui, |ui| self.pane_ui(ui, pane));
                    } else {
                        self.pane_ui(ui, pane);
                    }
                    if focused {
                        self.last_pane = pane;
                        self.view_shortcuts(ui.ctx(), pane == Pane::Files);
                    }
                    false
                };
                if class == egui::ViewportClass::EmbeddedWindow {
                    body(ui)
                } else {
                    egui::CentralPanel::default().show(ui, body).inner
                }
            });
            if returned {
                ctx.send_viewport_cmd_to(id, egui::ViewportCommand::Close);
                dock.push_to_focused_leaf(pane);
                self.activate_pane = Some(pane);
            } else {
                self.layout.detached.push((pane, id));
            }
        }

        let requested = match &mut self.view {
            View::Model(m) => m.take_requested_pane(),
            View::Map(m) => m.take_requested_pane(),
            _ => None,
        };
        if let Some(pane) = self.activate_pane.take().or(requested) {
            if let Some(&(_, id)) = self.layout.detached.iter().find(|&&(p, _)| p == pane) {
                ctx.send_viewport_cmd_to(id, egui::ViewportCommand::Focus);
            } else if self.layout.fullscreen.is_none() {
                if dock.find_tab(&pane).is_none() {
                    dock.push_to_focused_leaf(pane);
                }
                let path = dock.iter_all_tabs().find_map(|(path, &p)| (p == pane).then_some(path));
                if let Some(path) = path {
                    let _ = dock.set_active_tab(path);
                    if let Ok(leaf) = dock.leaf_mut(path.node_path()) {
                        leaf.collapsed = false;
                    }
                    dock.set_focused_node_and_surface(path.node_path());
                }
            }
            self.last_pane = pane;
            ctx.request_repaint();
        }
        self.layout.dock = dock;
        if !layout_busy {
            self.layout.save(Some(&ctx));
        }
    }

    fn view_shortcuts(&mut self, ctx: &egui::Context, files_use_arrows: bool) {
        match &mut self.view {
            View::Model(m) => {
                let pane = if self.last_pane == Pane::Files && !files_use_arrows { Pane::List } else { self.last_pane };
                m.shortcuts(ctx, pane, files_use_arrows);
            }
            View::Sprite(s) => s.shortcuts(ctx, files_use_arrows),
            View::Map(m) => m.shortcuts(ctx),
            View::None => {}
        }
        if ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { pressed: true, .. }))) {
            ctx.request_repaint();
        }
    }
}

impl TabViewer for App {
    type Tab = Pane;

    fn id(&mut self, pane: &mut Pane) -> egui::Id {
        egui::Id::new(*pane)
    }

    fn title(&mut self, pane: &mut Pane) -> egui::WidgetText {
        self.pane_title(*pane).text().to_owned().into()
    }

    fn ui(&mut self, ui: &mut egui::Ui, pane: &mut Pane) {
        self.pane_ui(ui, *pane);
    }

    fn context_menu(&mut self, ui: &mut egui::Ui, pane: &mut Pane, _path: NodePath) {
        if *pane != Pane::Viewport && ui.button("Открыть в отдельном окне").clicked() {
            self.detach_request = Some(*pane);
            ui.close();
        }
    }

    fn scroll_bars(&self, pane: &Pane) -> [bool; 2] {
        [false, *pane == Pane::Timeline && matches!(self.view, View::Model(_))]
    }
}

fn translations() -> Translations {
    let mut t = Translations::default();
    t.tab_context_menu.close_button = "Закрыть".into();
    t.tab_context_menu.eject_button = "Сделать плавающей вкладкой".into();
    t.tab_context_menu.hide_tab_bar_button = "Скрыть строку вкладок".into();
    t.tab_context_menu.show_tab_bar_button = "Показать строку вкладок".into();
    t.leaf.close_button_disabled_tooltip = "Некоторые вкладки нельзя закрыть".into();
    t.leaf.close_all_button = "Закрыть окно".into();
    t.leaf.close_all_button_menu_hint = "ПКМ — закрыть окно".into();
    t.leaf.close_all_button_modifier_hint = "Shift — закрыть окно".into();
    t.leaf.close_all_button_modifier_menu_hint = "Shift или ПКМ — закрыть окно".into();
    t.leaf.close_all_button_disabled_tooltip = "Некоторые вкладки в окне нельзя закрыть".into();
    t.leaf.minimize_button = "Свернуть окно".into();
    t.leaf.minimize_button_menu_hint = "ПКМ — свернуть окно".into();
    t.leaf.minimize_button_modifier_hint = "Shift — свернуть окно".into();
    t.leaf.minimize_button_modifier_menu_hint = "Shift или ПКМ — свернуть окно".into();
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dock_layout_round_trips_with_floating_and_detached_panes() {
        let mut dock = default_dock();
        dock.remove_tab(dock.find_tab(&Pane::Recent).unwrap());
        let path = dock.find_tab(&Pane::Textures).unwrap();
        let floating = dock.detach_tab(path, egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(400.0, 400.0)));
        let detached = vec![(Pane::Recent, egui::ViewportId::from_hash_of(Pane::Recent))];

        let bytes = encode_layout(&dock, &detached, None).unwrap();
        let mut restored = decode_layout(&bytes).unwrap();
        assert_eq!(restored.iter_all_tabs().count(), Pane::ALL.len());
        assert_eq!(restored.find_tab(&Pane::Textures).unwrap().surface, floating);
        assert!(restored.find_main_surface_tab(&Pane::Recent).is_some());

        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let mut viewer = App::new(&cc, None);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 860.0))),
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| DockArea::new(&mut restored).show_inside(ui, &mut viewer));
        let pane_rect = |pane| restored.leaf(restored.find_tab(&pane).unwrap().node_path()).unwrap().rect;
        let files = pane_rect(Pane::Files);
        let viewport = pane_rect(Pane::Viewport);
        let timeline = pane_rect(Pane::Timeline);
        let list = pane_rect(Pane::List);
        assert!(files.right() <= viewport.left() && viewport.right() <= list.left());
        assert!((0.15..0.30).contains(&(files.width() / 1400.0)));
        assert!(viewport.bottom() <= timeline.top() && timeline.height() < viewport.height() * 0.25);
    }
}
