//! Preferences page: Camera, Processor, Models (with inline delete
//! confirmation), Startup, and Window.

use vino_ui::eframe::egui::{self, Ui};
use vino_ui::update::Updater;
use vino_ui::{Button, ChipKind, Column, Row, Tone, theme, widgets, window};

use crate::constants::BUNDLED_MODELS;
use crate::dbus_client::{CmdTx, GuiCommand};
use crate::state::AppState;

pub const KEEP_RUNNING_SUBTITLE: &str = "Keep effects active after closing this window";
pub const KEEP_RUNNING_FORCED: &str = "Always on while Start at Login is enabled";
pub const UNSUPPORTED_SESSION_SUBTITLE: &str =
    "Unsupported in this session. Start from your compositor config.";

const PROCESSOR_OPTIONS: &[(&str, &str)] = &[
    ("auto", "Auto"),
    ("npu", "NPU"),
    ("gpu", "GPU"),
    ("cpu", "CPU"),
];

pub struct PrefsActions {
    pub start_delete_models: bool,
}

pub fn show(
    ui: &mut Ui,
    state: &mut AppState,
    cmd_tx: &CmdTx,
    app_title_bar: &mut bool,
    updater: &Updater,
) -> PrefsActions {
    let mut actions = PrefsActions {
        start_delete_models: false,
    };

    if let Some(err) = state.delete_error.clone() {
        widgets::banner(ui, Tone::Error, &err, |ui| {
            if ui.add(Button::secondary("Dismiss").small()).clicked() {
                state.delete_error = None;
            }
        });
        ui.add_space(12.0);
    }

    widgets::columns(ui, |ui, column| match column {
        Column::Left => {
            show_camera_group(ui, state, cmd_tx);
            show_processor_group(ui, state, cmd_tx);
            show_startup_group(ui, state);
            if window::desktop_group(
                ui,
                &mut state.config.system_title_bar,
                app_title_bar,
                &mut state.config.system_colors,
            ) {
                state.config.save();
            }
            if vino_ui::about::updates_group(
                ui,
                updater,
                &mut state.config.update_reminders,
                &mut state.config.auto_update,
            ) {
                state.config.save();
            }
        }
        Column::Right => {
            show_models_group(ui, state, &mut actions);
        }
    });

    actions
}

fn show_camera_group(ui: &mut Ui, state: &mut AppState, cmd_tx: &CmdTx) {
    widgets::group_label(ui, "Camera");
    widgets::group(ui, |ui| {
        Row::new("Source").show(ui, |ui, named| {
            let selected_label = state
                .cameras
                .iter()
                .find(|c| c.id == state.active_camera)
                .or_else(|| state.cameras.first())
                .map(|c| c.name.clone())
                .unwrap_or_else(|| "No cameras found".into());
            ui.add_enabled_ui(!state.cameras.is_empty(), |ui| {
                let resp = widgets::combo(ui, "prefs-camera-source", selected_label, 210.0)
                    .show_ui(ui, |ui| {
                        for cam in &state.cameras {
                            let is_active = cam.id == state.active_camera;
                            if ui.selectable_label(is_active, &cam.name).clicked() && !is_active {
                                state.active_camera = cam.id.clone();
                                let _ =
                                    cmd_tx.send(GuiCommand::SelectCamera { id: cam.id.clone() });
                            }
                        }
                    });
                named(resp.response);
            });
        });

        let vcam = state.virtual_camera.clone();
        Row::new("Virtual camera")
            .help("Select this camera in Zoom, OBS, or your browser")
            .show(ui, |ui, _| {
                if vcam != "—" {
                    widgets::copy_button(ui, &vcam, "Virtual camera name");
                }
                widgets::mono(ui, &vcam);
            });
    });
}

fn show_processor_group(ui: &mut Ui, state: &mut AppState, cmd_tx: &CmdTx) {
    widgets::group_label(ui, "Processor");
    widgets::group_help(
        ui,
        "Auto picks the best available hardware (NPU, then GPU, then CPU).",
    );
    let status = state.inference_status_text();
    widgets::group(ui, |ui| {
        Row::new("Run models on").help(&status).show(ui, |ui, _| {
            let mut current = PROCESSOR_OPTIONS
                .iter()
                .find(|(id, _)| *id == state.inference_requested)
                .map_or("auto", |(id, _)| *id);
            if widgets::segmented(ui, "Run models on", &mut current, PROCESSOR_OPTIONS) {
                state.inference_requested = current.into();
                let _ = cmd_tx.send(GuiCommand::SetInferenceProvider(current.into()));
            }
        });
    });
}

fn show_models_group(ui: &mut Ui, state: &mut AppState, actions: &mut PrefsActions) {
    widgets::group_label(ui, "Models");
    if state.models_ready == Some(false) {
        widgets::group_help(
            ui,
            "Some models are missing. Re-run the installer to download them.",
        );
    }
    let p = theme::palette(ui.ctx());
    widgets::group(ui, |ui| {
        for model in BUNDLED_MODELS {
            Row::new(model.name).help(model.purpose).show(ui, |ui, _| {
                match state.models_ready {
                    Some(true) => widgets::chip(ui, ChipKind::Ok, "Ready"),
                    Some(false) => widgets::chip(ui, ChipKind::Warn, "Missing"),
                    None => widgets::chip(ui, ChipKind::Neutral, "Checking…"),
                };
            });
        }

        if state.confirm_delete_models {
            if !state.deleting_models
                && !ui.ctx().text_edit_focused()
                && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            {
                state.confirm_delete_models = false;
                return;
            }
            let body = state.models_disk.confirm_text.clone();
            Row::new("Delete downloaded models?")
                .help(&body)
                .tint(p.error_tint)
                .tone(Tone::Error)
                .show(ui, |ui, _| {
                    if ui
                        .add_enabled(
                            !state.deleting_models,
                            Button::destructive("Delete").small(),
                        )
                        .clicked()
                    {
                        actions.start_delete_models = true;
                    }
                    if ui
                        .add_enabled(!state.deleting_models, Button::ghost("Cancel").small())
                        .clicked()
                    {
                        state.confirm_delete_models = false;
                    }
                });
        } else {
            let subtitle = state.models_disk.subtitle.clone();
            let can_delete = state.models_disk.can_delete;
            Row::new("Downloaded models")
                .help(&subtitle)
                .show(ui, |ui, _| {
                    if state.deleting_models {
                        widgets::spinner(ui);
                    } else if ui
                        .add_enabled(can_delete, Button::secondary("Delete…").small())
                        .clicked()
                    {
                        state.confirm_delete_models = true;
                    }
                });
        }
    });
}

fn show_startup_group(ui: &mut Ui, state: &mut AppState) {
    widgets::group_label(ui, "Startup");
    widgets::group(ui, |ui| {
        let boot_help = if state.session_autostart_supported {
            ""
        } else {
            UNSUPPORTED_SESSION_SUBTITLE
        };
        ui.add_enabled_ui(state.session_autostart_supported, |ui| {
            Row::new("Start at login")
                .help(boot_help)
                .show(ui, |ui, _| {
                    let mut on = state.start_at_login;
                    widgets::switch(ui, &mut on, "Start at login");
                    if on != state.start_at_login {
                        match shared::systemd::set_enabled(on) {
                            Ok(()) => state.start_at_login = on,
                            Err(err) => {
                                tracing::warn!(%err, "failed to change daemon autostart");
                                state.start_at_login = shared::systemd::is_enabled();
                                state.show_toast(
                                    Tone::Error,
                                    format!("Could not update startup setting: {err}"),
                                );
                            }
                        }
                    }
                });
        });

        let keep_help = if state.start_at_login {
            KEEP_RUNNING_FORCED
        } else {
            KEEP_RUNNING_SUBTITLE
        };
        ui.add_enabled_ui(!state.start_at_login, |ui| {
            Row::new("Run in background")
                .help(keep_help)
                .show(ui, |ui, _| {
                    let mut keep = state.start_at_login || state.config.keep_running_in_background;
                    widgets::switch(ui, &mut keep, "Run in background");
                    if !state.start_at_login && keep != state.config.keep_running_in_background {
                        state.config.keep_running_in_background = keep;
                        state.config.save();
                    }
                });
        });
    });
}
