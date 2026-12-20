//! Effect control sections and the Preferences page.

pub mod background;
pub mod center_stage;
pub mod preferences;
pub mod reactions;
pub mod studio_light;

use vino_ui::eframe::egui::{self, Ui};
use vino_ui::{ButtonKind, Icon, Row, widgets};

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
            let expand_icon = if *expanded {
                Icon::ArrowUp
            } else {
                Icon::ChevronDown
            };
            if widgets::icon_button(ui, ButtonKind::Ghost, expand_icon, &expand_label).clicked() {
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

/// A small muted section sub-heading inside an effect group.
pub fn sub_label(ui: &mut Ui, text: &str) {
    widgets::group_section(ui, |ui| {
        widgets::small(ui, text);
    });
}
