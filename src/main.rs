#![allow(dead_code)]
mod app;
mod diag;
mod formats;
mod render;
mod util;
mod views;

use std::path::PathBuf;

fn print_check(path: &std::path::Path) -> bool {
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    let diags = match ext.as_str() {
        "mdl" => formats::mdl::Model::load(path).map(|m| formats::mdl_check::check(&m)),
        "spr" => formats::spr::Sprite::load(path).map(|s| s.diags),
        "bsp" => formats::bsp::Bsp::load(path, &[]).map(|b| b.diags),
        _ => Err("неподдерживаемый формат".into()),
    };
    println!("== {}", path.display());
    match diags {
        Ok(d) => {
            for x in &d {
                let s = match x.severity {
                    diag::Severity::Error => "ОШИБКА",
                    diag::Severity::Warning => "ВНИМАНИЕ",
                    diag::Severity::Info => "инфо",
                };
                println!("  [{s}] {}", x.title);
                if !x.detail.is_empty() {
                    println!("         {}", x.detail);
                }
            }
            if d.is_empty() {
                println!("  проблем не найдено");
            }
            !d.iter().any(|x| x.severity == diag::Severity::Error)
        }
        Err(e) => {
            println!("  [НЕ ЗАГРУЖАЕТСЯ] {e}");
            false
        }
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(|a| a == "--check").unwrap_or(false) {
        let mut ok = true;
        for a in &args[1..] {
            ok &= print_check(std::path::Path::new(a));
        }
        std::process::exit(if ok { 0 } else { 1 });
    }
    if args.first().map(|a| a == "-h" || a == "--help").unwrap_or(false) {
        println!("goldsrc-viewer [ФАЙЛ|ПАПКА]          — открыть просмотрщик\ngoldsrc-viewer --check ФАЙЛ...        — проверить файлы и вывести проблемы в консоль");
        return Ok(());
    }
    let initial = args.first().map(PathBuf::from);
    let opts = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default().with_title("GoldSrc Viewer — CS 1.6").with_inner_size([1400.0, 860.0]).with_drag_and_drop(true),
        depth_buffer: 24,
        multisampling: 4,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native("goldsrc-viewer", opts, Box::new(move |cc| Ok(Box::new(app::App::new(cc, initial)))))
}
