#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod app;
mod engine;
mod model;
mod vault;
mod voice;

use std::sync::mpsc;

fn main() -> eframe::Result {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|arg| arg == "--version")
    {
        println!("Elsewire {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }

    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/Elsewire.png"))
        .expect("bundled Elsewire icon");
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_app_id("Elsewire")
            .with_icon(icon)
            .with_inner_size([1120.0, 760.0])
            .with_min_inner_size([480.0, 560.0]),
        ..Default::default()
    };

    let (actions, inbox) = mpsc::sync_channel(1);
    let (results, views) = mpsc::channel();
    std::thread::scope(|scope| {
        eframe::run_native(
            "Elsewire",
            options,
            Box::new(|cc| {
                let ctx = cc.egui_ctx.clone();
                scope.spawn(move || {
                    let mut client = engine::Engine::default();
                    while let Ok(action) = inbox.recv() {
                        if results.send(client.handle(action)).is_err() {
                            break;
                        }
                        ctx.request_repaint();
                    }
                });
                Ok(Box::new(app::App::new(cc, actions, views)))
            }),
        )
    })
}
