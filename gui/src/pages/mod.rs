//! Effect control sections and the Preferences page.

pub mod background;
pub mod center_stage;
pub mod preferences;
pub mod reactions;
pub mod studio_light;

use vino_ui::eframe::egui::{
    self, Color32, Role, Sense, Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2,
};
use vino_ui::{Row, theme, widgets};

/// An expandable effect group: a header row with the effect's switch and an
/// expand/collapse toggle, followed by `body` inside the same hairline group
/// when expanded. Returns `true` if the switch was toggled.
pub fn effect_section(
    ui: &mut Ui,
    title: &str,
    summary: &str,
    on: &mut bool,
    expanded: &mut bool,
    body: impl FnOnce(&mut Ui),
) -> bool {
    let mut toggled = false;
    widgets::group(ui, |ui| {
        Row::new(title).help(summary).show(ui, |ui, _| {
            let expand_label = if *expanded {
                format!("Collapse {title}")
            } else {
                format!("Expand {title}")
            };
            if chevron_button(ui, *expanded, &expand_label).clicked() {
                *expanded = !*expanded;
            }
            let before = *on;
            widgets::switch(ui, on, title);
            if *on != before {
                toggled = true;
            }
        });
        if *expanded {
            body(ui);
        }
    });
    toggled
}

/// Ghost icon button with a chevron that smoothly rotates between down (collapsed)
/// and up (expanded), matching `vino_ui`'s disclosure motion.
fn chevron_button(ui: &mut Ui, expanded: bool, label: &str) -> egui::Response {
    let p = theme::palette(ui.ctx());
    let enabled = ui.is_enabled();
    let (rect, response) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
    response.widget_info(|| WidgetInfo::labeled(Role::Button, enabled, label));
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let fill = if enabled && response.is_pointer_button_down_on() {
            p.pressed
        } else if enabled && response.hovered() {
            p.field
        } else {
            Color32::TRANSPARENT
        };
        if fill != Color32::TRANSPARENT {
            painter.rect_filled(rect, 6.0, fill);
        }
        let color = if !enabled {
            p.muted.gamma_multiply(0.5)
        } else if response.hovered() || expanded {
            p.text
        } else {
            p.muted
        };
        let t = theme::animate_spatial(ui.ctx(), response.id.with("chevron"), expanded);
        let angle = t * std::f32::consts::PI;
        let (sin, cos) = angle.sin_cos();
        let c = rect.center();
        let rot = |dx: f32, dy: f32| pos2(c.x + dx * cos - dy * sin, c.y + dx * sin + dy * cos);
        let stroke = Stroke::new(1.6, color);
        let tip = rot(0.0, 2.2);
        painter.line_segment([rot(-4.0, -2.0), tip], stroke);
        painter.line_segment([tip, rot(4.0, -2.0)], stroke);
        if response.has_focus() {
            painter.rect_stroke(rect, 6.0, Stroke::new(2.0, p.accent), StrokeKind::Inside);
        }
    }
    response.on_hover_text(label)
}

/// A small muted section sub-heading inside an effect group.
pub fn sub_label(ui: &mut Ui, text: &str) {
    widgets::group_section(ui, |ui| {
        widgets::small(ui, text);
    });
}
