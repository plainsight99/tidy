//! Tidy: a small disk cleaner for macOS, Windows and Linux.
//!
//! A single native binary: Rust + egui, drawn with OpenGL. No browser engine, no web view.
//! See README.md for an overview and docs/ARCHITECTURE.md for how the code fits together.

// Release builds on Windows are GUI apps: no console window behind the main window.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod platform;
mod reminder;
mod scan;
mod ui;

use std::path::PathBuf;

/// `--screenshot <path.png>`: open unfocused, save one frame to `path.png`, then quit.
/// Used for docs and automated checks; scans are not run and no settings are saved.
fn main() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let screenshot: Option<PathBuf> = args
        .iter()
        .position(|a| a == "--screenshot")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from);

    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title("Tidy")
        .with_inner_size([1080.0, 700.0])
        .with_min_inner_size([860.0, 560.0]);

    let mut options = eframe::NativeOptions::default();
    if screenshot.is_some() {
        // Open without taking focus so a check never gets in the person's way.
        viewport = viewport.with_active(false);
        #[cfg(target_os = "windows")]
        {
            viewport = viewport.with_window_level(eframe::egui::WindowLevel::AlwaysOnBottom);
        }
        #[cfg(target_os = "macos")]
        {
            options.event_loop_builder = Some(Box::new(|builder| {
                use winit::platform::macos::EventLoopBuilderExtMacOS;
                builder.with_activate_ignoring_other_apps(false);
            }));
        }
    }
    options.viewport = viewport;

    eframe::run_native(
        "Tidy",
        options,
        Box::new(move |cc| Ok(Box::new(ui::App::new(cc, screenshot)))),
    )
}
