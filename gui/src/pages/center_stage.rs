//! Center Stage effect section: switch in the header, zoom and tracking-mode
//! segmented controls inside.

use shared::dbus::str_value;
use vino_ui::eframe::egui::Ui;
use vino_ui::{Row, widgets};

use crate::constants::{FRAMING_LEVELS, FRAMING_MODES};
use crate::dbus_client::{CmdTx, GuiCommand};
use crate::pages::effect_section;
use crate::state::CenterStageState;

pub fn show(ui: &mut Ui, state: &mut CenterStageState, cmd_tx: &CmdTx) {
    let summary = state.summary();
    let mut on = state.enabled;
    let mut expanded = state.expanded;

    let toggled = effect_section(ui, "Center Stage", &summary, &mut on, &mut expanded, |ui| {
        ui.add_enabled_ui(state.enabled, |ui| {
            Row::new("Zoom").show(ui, |ui, _| {
                let mut current = FRAMING_LEVELS
                    .iter()
                    .find(|(id, _)| *id == state.zoom)
                    .map_or("normal", |(id, _)| *id);
                if widgets::segmented(ui, "Zoom", &mut current, FRAMING_LEVELS) {
                    state.zoom = current.into();
                    let _ = cmd_tx.send(GuiCommand::SetParam {
                        id: "center_stage".into(),
                        key: "zoom".into(),
                        value: str_value(current),
                    });
                }
            });

            Row::new("Tracking").show(ui, |ui, _| {
                let mut current = FRAMING_MODES
                    .iter()
                    .find(|(id, _)| *id == state.mode)
                    .map_or("single", |(id, _)| *id);
                if widgets::segmented(ui, "Tracking", &mut current, FRAMING_MODES) {
                    state.mode = current.into();
                    let _ = cmd_tx.send(GuiCommand::SetParam {
                        id: "center_stage".into(),
                        key: "mode".into(),
                        value: str_value(current),
                    });
                }
            });
        });
    });

    state.expanded = expanded;
    if toggled {
        state.enabled = on;
        let _ = cmd_tx.send(GuiCommand::SetEnabled {
            id: "center_stage".into(),
            on,
        });
    }
}
