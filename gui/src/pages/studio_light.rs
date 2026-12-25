//! Studio Light effect section: Subject sliders, NPU/GPU-gated Auto Light,
//! and Background brightness slider.

use std::time::Instant;

use shared::dbus::bool_value;
use vino_ui::eframe::egui::{Response, Ui};
use vino_ui::{Row, widgets};

use crate::dbus_client::{CmdTx, GuiCommand};
use crate::pages::{effect_section, sub_label};
use crate::state::StudioLightState;

fn set_accessible_name(response: Response, label: &str) -> Response {
    response.ctx.accesskit_node_builder(response.id, |node| {
        node.set_label(label);
    });
    response
}

/// `blocker` is why Auto light can't run, shown beside its disabled switch.
pub fn show(
    ui: &mut Ui,
    state: &mut StudioLightState,
    blocker: Option<&'static str>,
    cmd_tx: &CmdTx,
) {
    let runs = blocker.is_none();
    let summary = state.summary(runs);
    let mut on = state.enabled;
    let mut expanded = state.expanded;
    let now = Instant::now();

    let toggled = effect_section(ui, "Studio Light", summary, &mut on, &mut expanded, |ui| {
        ui.add_enabled_ui(state.enabled, |ui| {
            sub_label(ui, "Subject");

            Row::new("Intensity").show(ui, |ui, named| {
                let mut val = state.intensity;
                if widgets::slider(ui, named, &mut val, 0..=100, "").changed() {
                    state.intensity = val;
                    state.queue_u32("intensity", val, now);
                }
            });

            Row::new("Brightness").show(ui, |ui, named| {
                let mut val = state.brightness;
                if widgets::slider(ui, named, &mut val, -100..=100, "").changed() {
                    state.brightness = val;
                    state.queue_i32("brightness", val, now);
                }
            });

            Row::new("Contrast").show(ui, |ui, named| {
                let mut val = state.contrast;
                if widgets::slider(ui, named, &mut val, 0..=100, "").changed() {
                    state.contrast = val;
                    state.queue_u32("contrast", val, now);
                }
            });

            sub_label(ui, "Auto Light");

            ui.add_enabled_ui(state.enabled && runs, |ui| {
                Row::new("Brighten dark frames")
                    .help(blocker.unwrap_or_default())
                    .show(ui, |ui, _| {
                        let mut auto = state.auto_light;
                        widgets::switch(ui, &mut auto, "Brighten dark frames");
                        if auto != state.auto_light {
                            state.auto_light = auto;
                            let _ = cmd_tx.send(GuiCommand::SetParam {
                                id: "studio_light".into(),
                                key: "auto_light".into(),
                                value: bool_value(auto),
                            });
                        }
                    });
            });

            ui.add_enabled_ui(state.enabled && runs && state.auto_light, |ui| {
                Row::new("Strength").show(ui, |ui, _| {
                    let mut val = state.auto_strength;
                    let resp = widgets::slider(
                        ui,
                        |r| set_accessible_name(r, "Auto light strength"),
                        &mut val,
                        0..=100,
                        "",
                    );
                    if resp.changed() {
                        state.auto_strength = val;
                        state.queue_u32("auto_strength", val, now);
                    }
                });
            });

            sub_label(ui, "Background");

            Row::new("Brightness").show(ui, |ui, _| {
                let mut val = state.bg_brightness;
                let resp = widgets::slider(
                    ui,
                    |r| set_accessible_name(r, "Background brightness"),
                    &mut val,
                    -100..=100,
                    "",
                );
                if resp.changed() {
                    state.bg_brightness = val;
                    state.queue_i32("bg_brightness", val, now);
                }
            });
        });
    });

    state.expanded = expanded;
    if toggled {
        state.enabled = on;
        let _ = cmd_tx.send(GuiCommand::SetEnabled {
            id: "studio_light".into(),
            on,
        });
    }
}
