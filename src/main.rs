#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Arcsplorer's window. Everything about archives lives in the library.

mod ui;

use std::path::PathBuf;

use eframe::egui;

/// What the command line asks for.
#[derive(Default)]
pub struct Start {
    pub paths: Vec<PathBuf>,
    pub search: Option<String>,
    /// Select the first result, to show its preview.
    pub select: bool,
    pub screenshot: Option<PathBuf>,
    /// Start with the item browser.
    pub items: bool,
    pub presets: bool,
}

fn main() -> eframe::Result {
    let mut start = Start::default();
    let mut args = std::env::args_os().skip(1);
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--screenshot") => start.screenshot = args.next().map(PathBuf::from),
            Some("--search") => start.search = args.next().map(|s| s.to_string_lossy().into_owned()),
            Some("--items") => start.items = true,
            Some("--presets") => start.presets = true,
            Some("--select") => start.select = true,
            _ => start.paths.push(PathBuf::from(a)),
        }
    }

    let mut window = egui::ViewportBuilder::default()
        .with_title("Arcsplorer")
        .with_inner_size([1280.0, 760.0])
        .with_min_inner_size([760.0, 420.0])
        .with_drag_and_drop(true)
        // The program draws its own title bar, with the menus and the wave in it.
        .with_decorations(false)
        .with_icon(std::sync::Arc::new(icon()));
    if start.screenshot.is_some() {
        // A check must not get in the way of what the person is doing.
        window = window.with_active(false).with_window_level(egui::WindowLevel::AlwaysOnBottom);
    }
    let options = eframe::NativeOptions {
        viewport: window,
        renderer: eframe::Renderer::Glow,
        // For the 3D view of models.
        depth_buffer: 24,
        multisampling: 4,
        persist_window: start.screenshot.is_none(),
        centered: start.screenshot.is_some(),
        ..Default::default()
    };
    eframe::run_native("Arcsplorer", options, Box::new(|cc| Ok(Box::new(ui::App::new(cc, start)))))
}

fn icon() -> egui::IconData {
    let png = include_bytes!("../assets/icon.png");
    eframe::icon_data::from_png_bytes(png).unwrap_or_default()
}
