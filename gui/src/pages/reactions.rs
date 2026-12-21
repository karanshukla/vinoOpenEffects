//! Gesture Reactions effect section: the switch turns on gesture triggers;
//! the 10 emoji buttons fire a burst whatever the switch says.

use std::collections::HashMap;

use vino_ui::eframe::egui::{
    self, Color32, CornerRadius, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2, vec2,
};
use vino_ui::{theme, widgets};

use crate::constants::REACTION_BUTTONS;
use crate::dbus_client::{CmdTx, GuiCommand};
use crate::pages::effect_section;
use crate::state::ReactionsState;

const EMOJI_BTN_SIZE: Vec2 = vec2(52.0, 44.0);
const EMOJI_ICON_SIZE: f32 = 26.0;

pub fn show(
    ui: &mut Ui,
    state: &mut ReactionsState,
    cmd_tx: &CmdTx,
    emoji_textures: &HashMap<&'static str, TextureHandle>,
) {
    let summary = state.summary();
    let mut on = state.enabled;
    let mut expanded = state.expanded;

    let toggled = effect_section(
        ui,
        "Gesture Reactions",
        summary,
        &mut on,
        &mut expanded,
        |ui| {
            let p = theme::palette(ui.ctx());
            widgets::group_section(ui, |ui| {
                widgets::small(ui, "Send now");
                ui.add_space(6.0);
                let enabled = ui.is_enabled();
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
                    for reaction in REACTION_BUTTONS {
                        let (rect, resp) = ui.allocate_exact_size(EMOJI_BTN_SIZE, Sense::click());
                        if ui.is_rect_visible(rect) {
                            let painter = ui.painter();
                            let radius = CornerRadius::same(8);
                            let fill = if enabled && resp.is_pointer_button_down_on() {
                                p.pressed
                            } else if enabled && resp.hovered() {
                                p.tint
                            } else {
                                p.field
                            };
                            painter.rect_filled(rect, radius, fill);
                            let stroke = if resp.has_focus() {
                                Stroke::new(2.0, p.accent)
                            } else {
                                Stroke::new(1.0, p.rule_strong)
                            };
                            painter.rect_stroke(rect, radius, stroke, StrokeKind::Inside);

                            if let Some(tex) = emoji_textures.get(reaction.id) {
                                let icon_rect = Rect::from_center_size(
                                    rect.center(),
                                    Vec2::splat(EMOJI_ICON_SIZE),
                                );
                                let tint = if enabled {
                                    Color32::WHITE
                                } else {
                                    Color32::WHITE.gamma_multiply(0.45)
                                };
                                let mut mesh = egui::Mesh::with_texture(tex.id());
                                mesh.add_rect_with_uv(
                                    icon_rect,
                                    Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                                    tint,
                                );
                                painter.add(egui::Shape::mesh(mesh));
                            }
                        }
                        resp.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Button, enabled, reaction.tooltip)
                        });
                        if resp.on_hover_text(reaction.tooltip).clicked() {
                            let _ = cmd_tx.send(GuiCommand::TriggerReaction {
                                id: reaction.id.into(),
                            });
                        }
                    }
                });
            });
        },
    );

    state.expanded = expanded;
    if toggled {
        state.enabled = on;
        let _ = cmd_tx.send(GuiCommand::SetEnabled {
            id: "reactions".into(),
            on,
        });
    }
}
