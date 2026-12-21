//! Background effect section, driving `portrait_blur` and `bg_replace`:
//! Blur strength buckets, built-in & custom images, and solid color swatches.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Instant;

use shared::dbus::{str_value, u32_value};
use vino_ui::eframe::egui::{
    self, Color32, CornerRadius, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2, vec2,
};
use vino_ui::{Button, Icon, Row, icons, theme, widgets};

use crate::constants::{BG_BLUR, BG_MODES, BG_PRESETS, BG_REPLACE, BLUR_LEVELS};
use crate::dbus_client::{CmdTx, GuiCommand};
use crate::pages::effect_section;
use crate::state::{BackgroundState, hsv_to_rgb, is_valid_hex_color, parse_hex_color, rgb_to_hex};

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
            state.custom_color_open = false;
            state.clear_pending_color();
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
    let enabled = ui.is_enabled();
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
                    let tint = if enabled {
                        Color32::WHITE
                    } else {
                        Color32::WHITE.gamma_multiply(0.45)
                    };
                    if let Some(tex) = preset_textures.get(label) {
                        let uv = crate::preview::cover_uv_rect(tex.resolution(), rect);
                        painter.add(
                            egui::epaint::RectShape::filled(rect, radius, tint)
                                .with_texture(tex.id(), uv),
                        );
                    } else {
                        painter.rect_filled(rect, radius, p.field);
                    }
                    let stroke = if selected || resp.has_focus() {
                        Stroke::new(2.0, dim(p.accent, enabled))
                    } else {
                        Stroke::new(1.0, dim(p.edge, enabled))
                    };
                    painter.rect_stroke(rect, radius, stroke, StrokeKind::Inside);
                }
                resp.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::RadioButton, enabled, selected, *label)
                });
                if resp.on_hover_text(*label).clicked() {
                    state.clear_pending_color();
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
                    if enabled && resp.hovered() {
                        p.pressed
                    } else {
                        p.field
                    },
                );
                let stroke = if resp.has_focus() {
                    Stroke::new(2.0, p.accent)
                } else {
                    Stroke::new(1.0, dim(p.edge, enabled))
                };
                painter.rect_stroke(rect, radius, stroke, StrokeKind::Inside);
                let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(16.0));
                icons::paint(painter, icon_rect, Icon::Plus, dim(p.text, enabled));
            }
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, enabled, "Choose image")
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
    let enabled = ui.is_enabled();
    widgets::group_section(ui, |ui| {
        widgets::small(ui, "Solid colors");
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(8.0, 8.0);
            for (label, hex) in BG_PRESETS {
                let rgb = parse_hex_color(hex).unwrap_or([0x1e, 0x1e, 0x2e]);
                let fill = dim(Color32::from_rgb(rgb[0], rgb[1], rgb[2]), enabled);
                let selected = state.background.eq_ignore_ascii_case(hex);
                let (rect, resp) = ui.allocate_exact_size(Vec2::splat(SWATCH_SIZE), Sense::click());
                if ui.is_rect_visible(rect) {
                    let painter = ui.painter();
                    let radius = SWATCH_SIZE * 0.5;
                    painter.circle_filled(rect.center(), radius - 1.0, fill);
                    let border = if selected || resp.has_focus() {
                        Stroke::new(2.0, dim(p.accent, enabled))
                    } else if dark {
                        Stroke::new(
                            1.5,
                            dim(
                                Color32::from_rgba_unmultiplied(
                                    255,
                                    255,
                                    255,
                                    SWATCH_DARK_BORDER_ALPHA,
                                ),
                                enabled,
                            ),
                        )
                    } else {
                        Stroke::new(1.0, dim(p.edge, enabled))
                    };
                    painter.circle_stroke(rect.center(), radius - 1.0, border);
                }
                resp.widget_info(|| {
                    egui::WidgetInfo::selected(egui::Role::RadioButton, enabled, selected, *label)
                });
                if resp.on_hover_text(*label).clicked() {
                    state.clear_pending_color();
                    state.background = (*hex).into();
                    state.set_custom_rgb(rgb);
                    state.bg_enabled = true;
                    state.blur_enabled = false;
                    set_background(cmd_tx, hex);
                }
            }

            // Custom color toggle button.
            let is_custom = is_valid_hex_color(&state.background)
                && !BG_PRESETS
                    .iter()
                    .any(|(_, h)| h.eq_ignore_ascii_case(&state.background));
            let custom_fill = Color32::from_rgb(
                state.custom_color[0],
                state.custom_color[1],
                state.custom_color[2],
            );
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(SWATCH_SIZE), Sense::click());
            if ui.is_rect_visible(rect) {
                let painter = ui.painter();
                let radius = SWATCH_SIZE * 0.5;
                let swatch_fill = if is_custom { custom_fill } else { p.field };
                painter.circle_filled(rect.center(), radius - 1.0, dim(swatch_fill, enabled));
                let stroke = if is_custom || state.custom_color_open || resp.has_focus() {
                    Stroke::new(2.0, dim(p.accent, enabled))
                } else {
                    Stroke::new(1.0, dim(p.edge, enabled))
                };
                painter.circle_stroke(rect.center(), radius - 1.0, stroke);
                let icon_color = if is_custom {
                    contrasting_ink(state.custom_color)
                } else {
                    p.text
                };
                let icon_rect = Rect::from_center_size(rect.center(), Vec2::splat(14.0));
                icons::paint(painter, icon_rect, Icon::Plus, dim(icon_color, enabled));
            }
            resp.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, enabled, "Custom color")
            });
            if resp.on_hover_text("Custom color…").clicked() {
                state.custom_color_open = !state.custom_color_open;
            }
        });

        if state.custom_color_open {
            if !ui.ctx().text_edit_focused()
                && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            {
                state.custom_color_open = false;
                return;
            }
            ui.add_space(8.0);
            show_inline_color_picker(ui, state, cmd_tx);
        }
    });
}

/// Emoji-free VinoUI inline HSV + hex color picker (avoids egui's built-in
/// color picker which embeds `"📋"` U+1F4CB, missing from VinoUI's fonts).
fn show_inline_color_picker(ui: &mut Ui, state: &mut BackgroundState, cmd_tx: &CmdTx) {
    let p = theme::palette(ui.ctx());
    let picker_w = ui.available_width().clamp(160.0, 260.0);
    let mut hsv_changed = false;

    // 2D Saturation (x) × Value (y) square for the active hue.
    let (sv_rect, sv_resp) = ui.allocate_exact_size(vec2(picker_w, 108.0), Sense::click_and_drag());
    if (sv_resp.clicked() || sv_resp.dragged())
        && let Some(pos) = sv_resp.interact_pointer_pos()
    {
        state.custom_hsv[1] = ((pos.x - sv_rect.left()) / sv_rect.width()).clamp(0.0, 1.0);
        state.custom_hsv[2] = (1.0 - (pos.y - sv_rect.top()) / sv_rect.height()).clamp(0.0, 1.0);
        hsv_changed = true;
    }
    if ui.is_rect_visible(sv_rect) {
        let painter = ui.painter();
        let mut mesh = egui::Mesh::default();
        let cols = 12usize;
        let rows = 12usize;
        for row in 0..=rows {
            let v = 1.0 - (row as f32 / rows as f32);
            let y = sv_rect.top() + sv_rect.height() * (row as f32 / rows as f32);
            for col in 0..=cols {
                let s = col as f32 / cols as f32;
                let x = sv_rect.left() + sv_rect.width() * s;
                let [r, g, b] = hsv_to_rgb([state.custom_hsv[0], s, v]);
                mesh.colored_vertex(egui::pos2(x, y), Color32::from_rgb(r, g, b));
            }
        }
        let stride = (cols + 1) as u32;
        for row in 0..rows as u32 {
            for col in 0..cols as u32 {
                let tl = row * stride + col;
                mesh.add_triangle(tl, tl + 1, tl + stride);
                mesh.add_triangle(tl + 1, tl + stride + 1, tl + stride);
            }
        }
        painter.add(egui::Shape::mesh(mesh));
        painter.rect_stroke(
            sv_rect,
            CornerRadius::same(4),
            Stroke::new(1.0, p.edge),
            StrokeKind::Inside,
        );
        let marker = egui::pos2(
            sv_rect.left() + state.custom_hsv[1] * sv_rect.width(),
            sv_rect.top() + (1.0 - state.custom_hsv[2]) * sv_rect.height(),
        );
        let ink = contrasting_ink(hsv_to_rgb(state.custom_hsv));
        painter.circle_stroke(marker, 5.5, Stroke::new(2.0, ink));
    }
    sv_resp.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::Role::Slider,
            ui.is_enabled(),
            "Color saturation and brightness",
        )
    });

    ui.add_space(6.0);

    // Horizontal rainbow Hue bar.
    let (hue_rect, hue_resp) =
        ui.allocate_exact_size(vec2(picker_w, 16.0), Sense::click_and_drag());
    if (hue_resp.clicked() || hue_resp.dragged())
        && let Some(pos) = hue_resp.interact_pointer_pos()
    {
        state.custom_hsv[0] = ((pos.x - hue_rect.left()) / hue_rect.width()).clamp(0.0, 1.0);
        hsv_changed = true;
    }
    if ui.is_rect_visible(hue_rect) {
        let painter = ui.painter();
        let stops = 6usize;
        let mut mesh = egui::Mesh::default();
        for i in 0..=stops {
            let t = i as f32 / stops as f32;
            let x = hue_rect.left() + hue_rect.width() * t;
            let [r, g, b] = hsv_to_rgb([t, 1.0, 1.0]);
            let c = Color32::from_rgb(r, g, b);
            mesh.colored_vertex(egui::pos2(x, hue_rect.top()), c);
            mesh.colored_vertex(egui::pos2(x, hue_rect.bottom()), c);
        }
        for i in 0..stops as u32 {
            let base = i * 2;
            mesh.add_triangle(base, base + 2, base + 1);
            mesh.add_triangle(base + 2, base + 3, base + 1);
        }
        painter.add(egui::Shape::mesh(mesh));
        painter.rect_stroke(
            hue_rect,
            CornerRadius::same(4),
            Stroke::new(1.0, p.edge),
            StrokeKind::Inside,
        );
        let hx = hue_rect.left() + state.custom_hsv[0] * hue_rect.width();
        let handle = Rect::from_center_size(egui::pos2(hx, hue_rect.center().y), vec2(6.0, 16.0));
        painter.rect_filled(handle, CornerRadius::same(3), Color32::WHITE);
        painter.rect_stroke(
            handle,
            CornerRadius::same(3),
            Stroke::new(1.5, Color32::from_rgb(0x11, 0x12, 0x14)),
            StrokeKind::Inside,
        );
    }
    hue_resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Slider, ui.is_enabled(), "Hue"));

    if hsv_changed {
        let rgb = hsv_to_rgb(state.custom_hsv);
        state.custom_color = rgb;
        let hex = rgb_to_hex(rgb);
        state.custom_hex = hex.clone();
        state.background = hex.clone();
        state.bg_enabled = true;
        state.blur_enabled = false;
        state.queue_custom_color(hex, Instant::now());
    }

    ui.add_space(6.0);

    ui.horizontal_wrapped(|ui| {
        let field_resp = ui.add(widgets::field(&mut state.custom_hex, "#1e1e2e", 92.0));
        field_resp
            .ctx
            .accesskit_node_builder(field_resp.id, |node| {
                node.set_label("Hex color");
            });
        if field_resp.changed() {
            let trimmed = state.custom_hex.trim();
            let normalized = if trimmed.starts_with('#') {
                trimmed.to_string()
            } else {
                format!("#{trimmed}")
            };
            if let Some(rgb) = parse_hex_color(&normalized) {
                state.custom_color = rgb;
                let [h, s, v] = crate::state::rgb_to_hsv(rgb);
                state.custom_hsv = [if s > 0.0 { h } else { state.custom_hsv[0] }, s, v];
                let hex = rgb_to_hex(rgb);
                state.background = hex.clone();
                state.bg_enabled = true;
                state.blur_enabled = false;
                state.queue_custom_color(hex, Instant::now());
            }
        }
        let hex = rgb_to_hex(state.custom_color);
        widgets::copy_button(ui, &hex, "Background color");
        if ui.add(Button::secondary("Apply color").small()).clicked() {
            state.clear_pending_color();
            state.custom_hex = hex.clone();
            state.background = hex.clone();
            state.bg_enabled = true;
            state.blur_enabled = false;
            set_background(cmd_tx, &hex);
            state.custom_color_open = false;
        }
    });
}

fn dim(color: Color32, enabled: bool) -> Color32 {
    if enabled {
        color
    } else {
        color.gamma_multiply(0.45)
    }
}

/// High-contrast foreground (`black` or `white`) over an arbitrary sRGB custom swatch.
pub(crate) fn contrasting_ink(rgb: [u8; 3]) -> Color32 {
    let lin = |c: u8| {
        let v = f64::from(c) / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    let luma = 0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2]);
    if luma > 0.179 {
        Color32::from_rgb(0x11, 0x12, 0x14)
    } else {
        Color32::WHITE
    }
}
