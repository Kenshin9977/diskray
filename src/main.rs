#![windows_subsystem = "windows"]

use eframe::egui;

mod app;
mod taskbar;
mod treemap;
mod ui;

fn main() -> eframe::Result {
    let start = std::env::args().nth(1);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("diskray")
            .with_inner_size([1300.0, 820.0])
            .with_min_inner_size([760.0, 480.0])
            .with_icon(std::sync::Arc::new(egui::IconData {
                // 64×64 RGBA, rendu depuis assets/diskray.svg.
                rgba: include_bytes!("../assets/icon-64.rgba").to_vec(),
                width: 64,
                height: 64,
            })),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        "diskray",
        options,
        Box::new(move |cc| Ok(Box::new(app::App::new(cc, start)))),
    )
}
