mod app;
mod config;
mod constants;
mod dbus_client;
mod models;
mod pages;
mod portal;
mod preview;
mod state;
#[cfg(test)]
mod ui_tests;

use std::sync::{Arc, mpsc as std_mpsc};

use tokio::sync::mpsc;
use vino_ui::eframe::{self, egui};
use vino_ui::{theme, window};

use constants::APP_ID;
use dbus_client::{GuiCommand, UiUpdate};

fn main() -> eframe::Result {
    if std::env::args().nth(1).as_deref() == Some("--version") {
        println!("vinoopeneffects {}", shared::version::VERSION);
        return Ok(());
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .init();

    shared::migrate::migrate_legacy_paths().log();

    if let Err(err) = gstreamer::init() {
        tracing::warn!("GStreamer init failed, live preview disabled: {err}");
    }

    let config = config::GuiConfig::load_or_default();
    let initial_size = config.initial_size();
    let app_title_bar = window::app_title_bar_unless(config.system_title_bar);

    let viewport = window::viewport(
        egui::ViewportBuilder::default()
            .with_app_id(APP_ID)
            .with_title("vinoOpenEffects")
            .with_inner_size(initial_size)
            .with_min_inner_size(app::MIN_WINDOW_SIZE),
        app_title_bar,
    );

    eframe::run_native(
        "vinoOpenEffects",
        eframe::NativeOptions {
            viewport,
            // With vsync, KWin can stall a hidden or minimized window waiting on frame callbacks.
            glow_options: eframe::egui_glow::GlowConfiguration {
                vsync: false,
                ..Default::default()
            },
            ..Default::default()
        },
        Box::new(move |cc| {
            theme::install(&cc.egui_ctx);
            theme::use_mode(&cc.egui_ctx, theme::ThemeMode::parse(&config.theme));
            theme::use_system_colours(&cc.egui_ctx, config.system_colors);

            let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<GuiCommand>();
            let (update_tx, update_rx) = std_mpsc::channel::<UiUpdate>();
            let wake_ctx = cc.egui_ctx.clone();
            dbus_client::spawn(
                cmd_rx,
                update_tx,
                Arc::new(move || wake_ctx.request_repaint()),
            );

            Ok(Box::new(app::VinoOpenEffectsApp::new(
                &cc.egui_ctx,
                cmd_tx,
                update_rx,
                config,
                app_title_bar,
            )))
        }),
    )
}
