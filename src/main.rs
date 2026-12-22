#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod autostart;
mod config;
mod hardware;
mod models;
mod processes;
mod startup;
mod telemetry;
mod tray;
mod tweaks;
mod ui;
mod widget_win32;
mod win32;

use eframe::egui::{IconData, Vec2, ViewportBuilder};
use std::sync::Arc;

fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let start_minimized = args.iter().any(|a| {
        let l = a.to_lowercase();
        l == "--minimized" || l == "-minimized" || l == "/minimized"
    });

    let Some(instance) = win32::SingleInstance::acquire() else {
        // Another instance is already running and has been signaled to show.
        return Ok(());
    };

    let (rgba, w, h) = win32::make_ico_rgba(false);
    let icon = Arc::new(IconData {
        rgba,
        width: w,
        height: h,
    });

    let viewport = ViewportBuilder::default()
        .with_title("Optimizador PC")
        .with_inner_size(Vec2::new(1100.0, 720.0))
        .with_min_inner_size(Vec2::new(920.0, 600.0))
        .with_transparent(true)
        .with_icon(icon)
        .with_visible(!start_minimized);

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "Optimizador PC",
        options,
        Box::new(move |cc| {
            Ok(Box::new(ui::OptimizerApp::new(
                cc,
                Some(instance),
                start_minimized,
            )))
        }),
    )
}
