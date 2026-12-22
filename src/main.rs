// No console window behind the app on Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod assistant;
mod backup;
mod buffer;
mod commands;
mod editor;
mod git;
mod highlight;
mod lang;
mod overlays;
mod panels;
mod search;
mod settings;
mod terminal;
mod theme;

use eframe::egui;
use std::path::PathBuf;

fn main() -> eframe::Result {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-v") {
        println!("corten {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!("Usage: corten [FOLDER or FILES]\n\nWithout arguments, Corten opens what you had open last time.");
        return Ok(());
    }
    let paths: Vec<PathBuf> = args.into_iter().map(PathBuf::from).collect();

    let mut viewport = egui::ViewportBuilder::default()
        .with_title(app::NAME)
        .with_app_id("corten")
        .with_inner_size([1280.0, 820.0])
        .with_min_inner_size([560.0, 360.0])
        .with_drag_and_drop(true);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(icon);
    }
    if cfg!(target_os = "macos") {
        // The window buttons sit inside our own title bar.
        viewport = viewport.with_fullsize_content_view(true).with_titlebar_shown(false).with_title_shown(false);
    }
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions { viewport, ..Default::default() };
    #[cfg(target_os = "macos")]
    {
        // The default menu quits at once on Cmd+Q, without asking about unsaved files.
        use winit::platform::macos::EventLoopBuilderExtMacOS;
        options.event_loop_builder = Some(Box::new(|b| {
            b.with_default_menu(false);
        }));
    }
    eframe::run_native("corten", options, Box::new(|cc| Ok(Box::new(app::App::new(cc, paths)))))
}
