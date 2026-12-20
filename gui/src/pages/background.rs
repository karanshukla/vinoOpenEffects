//! Background effect section, driving `portrait_blur` and `bg_replace`:
//! Blur strength buckets, built-in & custom images, and solid color swatches.

use std::collections::HashMap;
use std::path::PathBuf;

use shared::dbus::{str_value, u32_value};
use vino_ui::eframe::egui::{
    self, Color32, CornerRadius, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2, vec2,
};
use vino_ui::{Button, Icon, Row, a11y, icons, theme, widgets};

use crate::constants::{BG_BLUR, BG_MODES, BG_PRESETS, BG_REPLACE, BLUR_LEVELS};
use crate::dbus_client::{CmdTx, GuiCommand};
use crate::pages::effect_section;
use crate::state::{BackgroundState, parse_hex_color, rgb_to_hex};

const IMAGE_THUMB_SIZE: Vec2 = vec2(60.0, 40.0);
const SWATCH_SIZE: f32 = 30.0;

/// Swatch border alpha in dark mode so dark presets stand out >= 3:1 against
/// the dark page canvas (checked by `ui_tests::swatch_border_stands_out_on_dark_canvas`).
pub(crate) const SWATCH_DARK_BORDER_ALPHA: u8 = 153;

/// Enable the chosen mode's effect and disable the other one.
pub fn set_mode(cmd_tx: &CmdTx, replace: bool) {
    let _ = cmd_tx.send(GuiCommand::SetEnabled {
        id: "bg_replace".into(),
        on: replace,
    });
    let _ = cmd_tx.send(GuiCommand::SetEnabled {
        id: "portrait_blur".into(),
        on: !replace,
    });
}

/// Set the background value and switch to Replace mode.
pub fn set_background(cmd_tx: &CmdTx, value: &str) {
    let _ = cmd_tx.send(GuiCommand::SetParam {
        id: "bg_replace".into(),
        key: "background".into(),
        value: str_value(value),
    });
    set_mode(cmd_tx, true);
}

pub fn show(
    ui: &mut Ui,
    state: &mut BackgroundState,
    cmd_tx: &CmdTx,
    preset_textures: &HashMap<&'static str, TextureHandle>,
    on_pick_image: &mut bool,
) {
    let summary = state.summary();
    let mut on = state.is_on();
    let mut expanded = state.expanded;

    let toggled = effect_section(ui, "Background", &summary, &mut on, &mut expanded, |ui| {
        let enabled = state.is_on();
        let mode = state.current_mode();

        ui.add_enabled_ui(enabled, |ui| {
            Row::new("Mode").show(ui, |ui, _| {
                let mut current = mode;
                if widgets::segmented(ui, "Mode", &mut current, BG_MODES) {
                    let replace = current == BG_REPLACE;
                    state.bg_enabled = replace;
                    state.blur_enabled = !replace;
                    state.mode = current.into();
                    set_mode(cmd_tx, replace);
                }
            });

            if mode == BG_BLUR {
                Row::new("Strength").show(ui, |ui, _| {
                    let mut strength = state.blur_strength;
                    if widgets::segmented(ui, "Strength", &mut strength, BLUR_LEVELS) {
                        state.blur_strength = strength;
                        let _ = cmd_tx.send(GuiCommand::SetParam {
                            id: "portrait_blur".into(),
                            key: "strength".into(),
                            value: u32_value(strength),
                        });
                    }
                });
            } else {
                show_images_section(ui, state, cmd_tx, preset_textures, on_pick_image);
                if let Some((name, full_path)) = state.custom_image() {
                    let full_owned = full_path.to_string();
                    Row::new(&name).help(&full_owned).show(ui, |_, _| {});
                }
                show_colors_section(ui, state, cmd_tx);
            }
        });
    });

    state.expanded = expanded;
    if toggled {
        if on {
            let replace = state.mode == BG_REPLACE;
            state.bg_enabled = replace;
            state.blur_enabled = !replace;
            set_mode(cmd_tx, replace);
        } else {
            state.blur_enabled = false;
            state.bg_enabled = false;
            let _ = cmd_tx.send(GuiCommand::SetEnabled {
                id: "portrait_blur".into(),
                on: false,
            });
            let _ = cmd_tx.send(GuiCommand::SetEnabled {
                id: "bg_replace".into(),
                on: false,
            });
        }
    }
}

fn show_images_section(
    ui: &mut Ui,
    state: &mut BackgroundState,
    cmd_tx: &CmdTx,
    preset_textures: &HashMap<&'static str, TextureHandle>,
    on_pick_image: &mut bool,
) {
    let p = theme::palette(ui.ctx());
    widgets::group_section(ui, |ui| {
        widgets::small(ui, "Images");
        ui.add_space(6.0);
        let presets: Vec<(&'static str, PathBuf)> = state.preset_images.clone();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            for (label, path) in &presets {
                let path_str = path.to_string_lossy();
                let selected = state.background == path_str.as_ref();
                let (rect, resp) = ui.allocate_exact_size(IMAGE_THUMB_SIZE, Sense::click());
                if ui.is_rect_visible(rect) {
                    let painter = ui.painter();
                    let radius = CornerRadius::same(8);
                    if let Some(tex) = preset_textures.get(label) {
                        let uv = crate::preview::cover_uv_rect(tex.size(), rect);
                        let mut mesh = egui::Mesh::with_texture(tex.id());
                        mesh.add_rect_with_uv(rect, uv, Color32::WHITE);
                        painter.add(egui::Shape::mesh(mesh));
                    } else {
                        painter.rect_filled(rect, radius, p.field);
                    }
                    let stroke = if selected || resp.has_focus() {
                        Stroke::new(2.0, p.accent)
                    } else {
                        Stroke::new(1.0, p.edge)
                    };
                    painter.rect_stroke(rect, radius, stroke, StrokeKind::Inside);
                }
                resp.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::RadioButton,
                        ui.is_enabled(),
                        selected,
                        *label,
                    )
                });
                if resp.on_hover_text(*label).clicked() {
                    state.background = path_str.into_owned();
                    state.bg_enabled = true;
                    state.blur_enabled = false;
                    set_background(cmd_tx, &state.background);
                }
            }

            // "Choose image…" tile.
            let (rect, resp) = ui.allocate_exact_size(IMAGE_THUMB_SIZE, Sense::click());
            if ui.is_rect_visible(rect) {
                let painter = ui.painter();
                let radius = CornerRadius::same(8);
                painter.rect_filled(
                    rect,
                    radius,
                    if resp.hovered() { p.pressed } else { p.field },
                );
                let stroke = if resp.has_focus() {
                    Stroke::new(2.0, p.accent)
                } else {
                    Stroke::new(1.0, p.edge)
                };
                painter.rect_stroke(rect, radius, stroke, StrokeKind::Inside);
                let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(16.0));
                icons::paint(painter, icon_rect, Icon::Plus, p.text);
            }
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), "Choose image")
            });
            if resp.on_hover_text("Choose image…").clicked() {
                *on_pick_image = true;
            }
        });
    });
}

fn show_colors_section(ui: &mut Ui, state: &mut BackgroundState, cmd_tx: &CmdTx) {
    let p = theme::palette(ui.ctx());
    let dark = ui.visuals().dark_mode;
    widgets::group_section(ui, |ui| {
        widgets::small(ui, "Solid colors");
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            for (label, hex) in BG_PRESETS {
                let rgb = parse_hex_color(hex).unwrap_or([0x1e, 0x1e, 0x2e]);
                let fill = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
                let selected = state.background == *hex;
                let (rect, resp) = ui.allocate_exact_size(Vec2::splat(SWATCH_SIZE), Sense::click());
                if ui.is_rect_visible(rect) {
                    let painter = ui.painter();
                    let radius = SWATCH_SIZE * 0.5;
                    painter.circle_filled(rect.center(), radius - 1.0, fill);
                    let border = if selected || resp.has_focus() {
                        Stroke::new(2.0, p.accent)
                    } else if dark {
                        Stroke::new(
                            1.5,
                            Color32::from_rgba_unmultiplied(
                                255,
                                255,
                                255,
                                SWATCH_DARK_BORDER_ALPHA,
                            ),
                        )
                    } else {
                        Stroke::new(1.0, p.edge)
                    };
                    painter.circle_stroke(rect.center(), radius - 1.0, border);
                }
                resp.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::RadioButton,
                        ui.is_enabled(),
                        selected,
                        *label,
                    )
                });
                if resp.on_hover_text(*label).clicked() {
                    state.background = (*hex).into();
                    state.custom_color = rgb;
                    state.bg_enabled = true;
                    state.blur_enabled = false;
                    set_background(cmd_tx, hex);
                }
            }

            // Custom color toggle button.
            let is_custom = state.background.starts_with('#')
                && !BG_PRESETS.iter().any(|(_, h)| *h == state.background);
            let custom_fill = Color32::from_rgb(
                state.custom_color[0],
                state.custom_color[1],
                state.custom_color[2],
            );
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(SWATCH_SIZE), Sense::click());
            if ui.is_rect_visible(rect) {
                let painter = ui.painter();
                let radius = SWATCH_SIZE * 0.5;
                painter.circle_filled(
                    rect.center(),
                    radius - 1.0,
                    if is_custom { custom_fill } else { p.field },
                );
                let stroke = if is_custom || state.custom_color_open || resp.has_focus() {
                    Stroke::new(2.0, p.accent)
                } else {
                    Stroke::new(1.0, p.edge)
                };
                painter.circle_stroke(rect.center(), radius - 1.0, stroke);
                let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(14.0));
                icons::paint(painter, icon_rect, Icon::Plus, p.text);
                a11y::decorative(ui, resp.id.with("plus"));
            }
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), "Custom color")
            });
            if resp.on_hover_text("Custom color…").clicked() {
                state.custom_color_open = !state.custom_color_open;
            }
        });

        if state.custom_color_open {
            ui.add_space(8.0);
            let mut srgb = state.custom_color;
            if egui::color_picker::color_edit_button_srgb(ui, &mut srgb).changed() {
                state.custom_color = srgb;
                let hex = rgb_to_hex(srgb);
                state.background = hex.clone();
                state.bg_enabled = true;
                state.blur_enabled = false;
                set_background(cmd_tx, &hex);
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let hex = rgb_to_hex(state.custom_color);
                widgets::mono(ui, &hex);
                if ui.add(Button::secondary("Apply color").small()).clicked() {
                    state.background = hex.clone();
                    state.bg_enabled = true;
                    state.blur_enabled = false;
                    set_background(cmd_tx, &hex);
                    state.custom_color_open = false;
                }
            });
        }
    });
}
