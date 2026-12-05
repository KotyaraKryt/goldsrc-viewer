//! Application shell: file browser, loading, view switching.

use crate::formats::{bsp::Bsp, mdl::Model, spr::Sprite};
use crate::views::{map_view::MapView, model_view::ModelView, sprite_view::SpriteView, UiPrefs};
use eframe::egui::{self, Color32, RichText};
use eframe::glow;
mod browser;
mod dock;

pub(crate) use dock::Pane;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

enum View {
    None,
    Model(Box<ModelView>),
    Sprite(Box<SpriteView>),
    Map(Box<MapView>),
}

#[derive(Clone)]
struct Entry {
    path: PathBuf,
    name: String,
    is_dir: bool,
    size: Option<u64>,
}

pub struct App {
    view: View,
    current: Option<PathBuf>,
    dir: PathBuf,
    entries: HashMap<PathBuf, Vec<Entry>>,
    expanded: HashSet<PathBuf>,
    selected: Option<PathBuf>,
    reveal_selection: bool,
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    filter: String,
    search_results: Option<(String, Vec<PathBuf>)>,
    search_job: Option<(String, std::sync::mpsc::Receiver<Vec<PathBuf>>)>,
    games: Vec<PathBuf>,
    show_mdl: bool,
    show_spr: bool,
    show_bsp: bool,
    hide_seq_files: bool,
    error: Option<String>,
    pending: Option<PathBuf>,
    recent: Vec<PathBuf>,
    path_edit: Option<String>,
    prefs: UiPrefs,
    applied: Option<UiPrefs>,
    layout: dock::Layout,
    detach_request: Option<Pane>,
    activate_pane: Option<Pane>,
    last_pane: Pane,
    files_hovered: bool,
    files_focused: bool,
    gl: Option<Arc<glow::Context>>,
    frame_no: u64,
}

fn config_path() -> PathBuf {
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".config"));
    base.join("hl-viewer").join("config.txt")
}

/// Steam installation roots that may exist on Linux.
fn steam_roots() -> Vec<PathBuf> {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    [
        ".steam/steam",
        ".steam/root",
        ".steam/debian-installation",
        ".local/share/Steam",
        ".var/app/com.valvesoftware.Steam/.local/share/Steam",
        "snap/steam/common/.local/share/Steam",
    ]
    .iter()
    .map(|r| home.join(r))
    .filter(|p| p.is_dir())
    .collect()
}

/// Finds Half-Life installations: every Steam library (libraryfolders.vdf) plus folders
/// of recently opened files that look like a game root (contain cstrike/ or valve/).
fn find_game_dirs(recent: &[PathBuf]) -> Vec<PathBuf> {
    let mut libs: Vec<PathBuf> = vec![];
    for root in steam_roots() {
        libs.push(root.clone());
        for vdf in [root.join("steamapps/libraryfolders.vdf"), root.join("config/libraryfolders.vdf")] {
            if let Ok(text) = std::fs::read_to_string(vdf) {
                for line in text.lines() {
                    let parts: Vec<&str> = line.split('"').collect();
                    // line looks like:   "path"		"/some/library"
                    if parts.len() >= 4 && parts[1] == "path" {
                        libs.push(PathBuf::from(parts[3]));
                    }
                }
            }
        }
    }
    let mut out: Vec<PathBuf> = vec![];
    let mut push = |p: PathBuf| {
        let c = std::fs::canonicalize(&p).unwrap_or(p);
        if c.is_dir() && !out.contains(&c) {
            out.push(c);
        }
    };
    for lib in libs {
        for name in ["Half-Life", "Counter-Strike", "Half-Life 1"] {
            push(lib.join("steamapps/common").join(name));
        }
    }
    if let Some(home) = std::env::var_os("HOME") {
        let nextclient = PathBuf::from(home).join("nextclient-run");
        if nextclient.join("cstrike").is_dir() {
            push(nextclient);
        }
    }
    for r in recent {
        // .../<root>/<mod>/maps/x.bsp or .../<root>/<mod>/models/.../x.mdl
        for anc in r.ancestors().skip(1) {
            if anc.join("cstrike").is_dir() || anc.join("valve").is_dir() {
                push(anc.to_path_buf());
                break;
            }
        }
    }
    out
}

fn default_dir(games: &[PathBuf]) -> PathBuf {
    games.first().cloned().unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()))
}

/// Recursive file search running on a background thread.
fn search_files(root: PathBuf, q: String, show: [bool; 4]) -> Vec<PathBuf> {
    let mut out = vec![];
    let mut seen = std::collections::HashSet::new();
    let mut stack = vec![(root, 0usize)];
    let mut visited_dirs = 0usize;
    while let Some((d, depth)) = stack.pop() {
        if out.len() >= 3000 || visited_dirs > 100_000 {
            break;
        }
        visited_dirs += 1;
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let p = e.path();
            if ft.is_dir() {
                // real directories only: symlinks in ~/.steam point back into the same install
                if depth < 10 && !e.file_name().to_string_lossy().starts_with('.') && seen.insert(p.clone()) {
                    stack.push((p, depth + 1));
                }
            } else if wanted_ext(&p, show) && p.file_name().map(|n| n.to_string_lossy().to_lowercase().contains(&q)).unwrap_or(false) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

fn wanted_ext(p: &Path, show: [bool; 4]) -> bool {
    match ext_of(p).as_str() {
        "mdl" => show[0] && !(show[3] && is_aux_mdl(p)),
        "spr" => show[1],
        "bsp" => show[2],
        _ => false,
    }
}

fn ext_of(p: &Path) -> String {
    p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

/// Sequence-group files (xxx01.mdl) and texture files (xxxT.mdl) are not standalone models.
fn is_aux_mdl(p: &Path) -> bool {
    let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let dir = p.parent().unwrap_or(Path::new("."));
    let check = |base: &str| crate::util::find_ci(dir, &format!("{base}.mdl")).is_some();
    if let Some(b) = stem.strip_suffix('T').or_else(|| stem.strip_suffix('t')) {
        if !b.is_empty() && check(b) {
            return true;
        }
    }
    if stem.len() > 2 && stem.as_bytes()[stem.len() - 2..].iter().all(u8::is_ascii_digit) {
        let b = &stem[..stem.len() - 2];
        if !b.is_empty() && check(b) {
            return true;
        }
    }
    false
}

impl App {
    pub fn new(cc: &eframe::CreationContext, initial: Option<PathBuf>) -> Self {
        let mut dir: Option<PathBuf> = None;
        let mut recent = vec![];
        let mut prefs = UiPrefs::default();
        if let Ok(s) = std::fs::read_to_string(config_path()) {
            for line in s.lines() {
                prefs.read_config_line(line);
                if let Some(d) = line.strip_prefix("dir=") {
                    if Path::new(d).is_dir() {
                        dir = Some(PathBuf::from(d));
                    }
                } else if let Some(r) = line.strip_prefix("recent=") {
                    if Path::new(r).is_file() {
                        recent.push(PathBuf::from(r));
                    }
                }
            }
        }
        let games = find_game_dirs(&recent);
        let dir = dir.unwrap_or_else(|| default_dir(&games));
        let dir = std::fs::canonicalize(&dir).unwrap_or(dir);
        let mut app = App {
            view: View::None,
            current: None,
            dir: dir.clone(),
            entries: HashMap::new(),
            expanded: HashSet::new(),
            selected: None,
            reveal_selection: false,
            back: vec![],
            forward: vec![],
            filter: String::new(),
            search_results: None,
            search_job: None,
            games: vec![],
            show_mdl: true,
            show_spr: true,
            show_bsp: true,
            hide_seq_files: true,
            error: None,
            pending: None,
            recent,
            path_edit: None,
            prefs: UiPrefs::default(),
            applied: None,
            layout: dock::Layout::load(),
            detach_request: None,
            activate_pane: None,
            last_pane: Pane::List,
            files_hovered: false,
            files_focused: false,
            gl: cc.gl.clone(),
            frame_no: 0,
        };
        app.games = games;
        app.prefs = prefs;
        if let Some(p) = initial {
            let p = std::fs::canonicalize(&p).unwrap_or(p);
            if p.is_dir() {
                app.dir = p;
            } else {
                if let Some(d) = p.parent() {
                    app.dir = d.to_path_buf();
                }
                app.pending = Some(p);
            }
        }
        app
    }

    fn save_config(&self) {
        let mut s = format!("dir={}\n", self.dir.display());
        s.push_str(&self.prefs.to_config());
        for r in self.recent.iter().take(15) {
            s.push_str(&format!("recent={}\n", r.display()));
        }
        let p = config_path();
        if let Some(d) = p.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(p, s);
    }

    fn show_flags(&self) -> [bool; 4] {
        [self.show_mdl, self.show_spr, self.show_bsp, self.hide_seq_files]
    }

    fn search(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel();
        let (root, q, flags) = (self.dir.clone(), self.filter.to_lowercase(), self.show_flags());
        std::thread::spawn(move || {
            let _ = tx.send(search_files(root, q, flags));
        });
        self.search_job = Some((self.filter.clone(), rx));
    }

    fn poll_search(&mut self, ctx: &egui::Context) {
        if let Some((q, rx)) = &self.search_job {
            match rx.try_recv() {
                Ok(res) => {
                    // ignore results of an outdated query
                    if *q == self.filter {
                        self.search_results = Some((q.clone(), res));
                    }
                    self.search_job = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(50)),
                Err(_) => self.search_job = None,
            }
        }
    }

    fn open(&mut self, path: PathBuf) {
        let Some(gl) = self.gl.clone() else {
            self.error = Some("Нет OpenGL контекста".into());
            return;
        };
        let t0 = std::time::Instant::now();
        let result: Result<View, String> = match ext_of(&path).as_str() {
            "mdl" => Model::load(&path).map(|m| View::Model(Box::new(ModelView::new(m, &gl)))),
            "spr" => Sprite::load(&path).map(|s| View::Sprite(Box::new(SpriteView::new(s, path.clone())))),
            "bsp" => Bsp::load(&path, &[]).map(|b| View::Map(Box::new(MapView::new(b, &gl)))),
            e => Err(format!("неподдерживаемый формат .{e}")),
        };
        match result {
            Ok(v) => {
                self.destroy_view();
                self.view = v;
                self.error = None;
                eprintln!("загружено {} за {:?}", path.display(), t0.elapsed());
                self.recent.retain(|p| p != &path);
                self.recent.insert(0, path.clone());
                self.recent.truncate(15);
                self.games = find_game_dirs(&self.recent);
                self.current = Some(path);
                self.save_config();
            }
            Err(e) => self.error = Some(format!("{}:\n{e}", path.display())),
        }
    }

    fn destroy_view(&mut self) {
        if let Some(gl) = &self.gl {
            match &mut self.view {
                View::Model(m) => m.destroy(gl),
                View::Map(m) => m.destroy(gl),
                _ => {}
            }
        }
        self.view = View::None;
    }

    /// Debug helper: HLV_SHOT=/path/out.ppm [HLV_SHOT_FRAMES=n] saves a screenshot and exits.
    fn debug_screenshot(&mut self, ctx: &egui::Context) {
        let Ok(out) = std::env::var("HLV_SHOT") else { return };
        self.frame_no += 1;
        let n: u64 = std::env::var("HLV_SHOT_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(30);
        if self.frame_no == n {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(Default::default()));
        }
        ctx.request_repaint();
        let shot = ctx.input(|i| {
            i.raw.events.iter().find_map(|e| if let egui::Event::Screenshot { image, .. } = e { Some(image.clone()) } else { None })
        });
        if let Some(img) = shot {
            let mut data = format!("P6\n{} {}\n255\n", img.size[0], img.size[1]).into_bytes();
            for p in &img.pixels {
                data.extend_from_slice(&[p.r(), p.g(), p.b()]);
            }
            let _ = std::fs::write(out, data);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

fn file_label(p: &Path, text: String, dark: bool) -> RichText {
    RichText::new(text).color(file_color(p, dark))
}

fn file_color(p: &Path, dark: bool) -> Color32 {
    match (ext_of(p).as_str(), dark) {
        ("mdl", true) => Color32::from_rgb(140, 200, 255),
        ("spr", true) => Color32::from_rgb(255, 210, 120),
        ("bsp", true) => Color32::from_rgb(140, 230, 140),
        ("mdl", false) => Color32::from_rgb(20, 80, 160),
        ("spr", false) => Color32::from_rgb(150, 90, 0),
        ("bsp", false) => Color32::from_rgb(20, 120, 30),
        _ => Color32::GRAY,
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        if self.gl.is_none() {
            self.gl = frame.gl().cloned();
        }
        let ctx = ui.ctx().clone();
        self.debug_screenshot(&ctx);
        self.poll_search(&ctx);
        // drag & drop
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        if let Some(p) = dropped.into_iter().next() {
            self.pending = Some(p);
        }
        self.browser_hotkeys(&ctx);
        self.cycle_files(&ctx);
        self.panel_hotkeys(&ctx);
        // Ctrl +/-/0 are handled by egui itself: take its zoom into our prefs
        if let Some(a) = &self.applied {
            if (ctx.zoom_factor() - a.zoom).abs() > 1e-3 {
                self.prefs.zoom = ctx.zoom_factor();
                if let Some(a) = self.applied.as_mut() {
                    a.zoom = self.prefs.zoom;
                }
            }
        }
        if self.applied.as_ref() != Some(&self.prefs) {
            let dragging = ctx.input(|i| i.pointer.any_down());
            let zoom_changed = self.applied.as_ref().map(|a| (a.zoom - self.prefs.zoom).abs() > 1e-3).unwrap_or(true);
            let first = self.applied.is_none();
            self.prefs.apply(&ctx, !dragging || first);
            if !(zoom_changed && dragging && !first) {
                self.applied = Some(self.prefs.clone());
                if !first && !dragging {
                    self.save_config();
                }
            } else {
                // remember everything except the pending zoom
                let mut a = self.prefs.clone();
                a.zoom = self.applied.as_ref().map(|x| x.zoom).unwrap_or(1.0);
                self.applied = Some(a);
            }
        }
        if let Some(p) = self.pending.take() {
            self.open(p);
        }

        egui::Panel::top("top").show(ui, |ui| {
            ui.horizontal(|ui| {
                self.windows_menu(ui);
                ui.menu_button("🕘", |ui| self.recent_ui(ui, true)).response.on_hover_text("Недавние");
                ui.menu_button("🎨 Вид", |ui| self.prefs.menu(ui));
                ui.separator();
                match &self.current {
                    Some(p) => {
                        ui.label(RichText::new(p.file_name().unwrap_or_default().to_string_lossy()).strong());
                        ui.label(RichText::new(p.parent().map(|d| d.display().to_string()).unwrap_or_default()).weak().small());
                    }
                    None => {
                        ui.label("Откройте .mdl, .spr или .bsp слева или перетащите файл в окно");
                    }
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(RichText::new("PgUp/PgDn — пред./след. файл").weak().small());
                });
            });
        });

        if let Some(e) = self.error.clone() {
            egui::Panel::bottom("error").show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("⛔ {e}")).color(Color32::from_rgb(255, 110, 110)));
                    if ui.button("✖").clicked() {
                        self.error = None;
                    }
                });
            });
        }

        self.dock_ui(ui);
    }

    fn on_exit(&mut self, _gl: Option<&glow::Context>) {
        self.save_config();
        self.layout.save(None);
        self.destroy_view();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run with HLV_TEST_DIR=~/.steam cargo test -- --nocapture
    #[test]
    fn search_and_detect() {
        println!("games: {:?}", find_game_dirs(&[]));
        let Some(d) = std::env::var_os("HLV_TEST_DIR") else { return };
        let t = std::time::Instant::now();
        let r = search_files(PathBuf::from(d), "dust2".into(), [true, true, true, true]);
        println!("{} results in {:?}: {:?}", r.len(), t.elapsed(), r.iter().take(5).collect::<Vec<_>>());
        assert!(!r.is_empty());
    }
}
