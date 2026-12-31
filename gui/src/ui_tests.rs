//! Headless VinoUI widget, layout-breakpoint, and WCAG AA accessibility tests.

use std::path::PathBuf;
use std::sync::mpsc;

use shared::dbus::{VariantMap, bool_value, str_value};
use tokio::sync::mpsc as tokio_mpsc;
use vino_ui::eframe::egui::{self, Color32, Role};
use vino_ui::egui_kittest::Harness;
use vino_ui::egui_kittest::kittest::{NodeT, Queryable};
use vino_ui::theme;

use crate::app::{Page, VinoOpenEffectsApp};
use crate::config::DEFAULT_SIZE;
use crate::constants::{BG_IMAGE_PRESETS, BG_PRESETS, BUNDLED_MODELS};
use crate::dbus_client::{CameraInfo, GuiCommand, UiUpdate};
use crate::pages::background::contrasting_ink;
use crate::preview::{
    PILL_BG, PILL_BORDER, PILL_COMPARING, PILL_HOVER, PILL_TEXT, PREVIEW_BG, PREVIEW_STATUS_TEXT,
};
use crate::state::{AUTO_LIGHT_NO_ACCEL, AUTO_LIGHT_ON_CPU, parse_hex_color};
use vino_ui::Tone;

const AA_TEXT: f64 = 4.5;
/// WCAG 1.4.11 minimum for UI component boundaries.
const AA_UI: f64 = 3.0;

type Rgba = [f64; 4];

fn c32(c: Color32) -> Rgba {
    [
        f64::from(c.r()),
        f64::from(c.g()),
        f64::from(c.b()),
        f64::from(c.a()) / 255.0,
    ]
}

fn rgba_arr(c: [u8; 4]) -> Rgba {
    [
        f64::from(c[0]),
        f64::from(c[1]),
        f64::from(c[2]),
        f64::from(c[3]) / 255.0,
    ]
}

fn over(fg: Rgba, bg: Rgba) -> Rgba {
    let a = fg[3];
    [
        fg[0] * a + bg[0] * (1.0 - a),
        fg[1] * a + bg[1] * (1.0 - a),
        fg[2] * a + bg[2] * (1.0 - a),
        1.0,
    ]
}

fn luminance(c: Rgba) -> f64 {
    let lin = |v: f64| {
        let v = v / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

fn contrast(a: Rgba, b: Rgba) -> f64 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

#[test]
fn preview_status_text_meets_aa() {
    let ratio = contrast(c32(PREVIEW_STATUS_TEXT), c32(PREVIEW_BG));
    assert!(ratio >= AA_TEXT, "preview status text {ratio:.2}:1");
}

#[test]
fn pill_text_meets_aa_over_any_video() {
    const WHITE: Rgba = [255.0, 255.0, 255.0, 1.0];
    const BLACK: Rgba = [0.0, 0.0, 0.0, 1.0];
    let fg = c32(PILL_TEXT);
    for (name, bg) in [
        ("pill", PILL_BG),
        ("hover", PILL_HOVER),
        ("comparing", PILL_COMPARING),
    ] {
        for video in [WHITE, BLACK] {
            let ratio = contrast(fg, over(rgba_arr(bg), video));
            assert!(ratio >= AA_TEXT, "{name} pill text {ratio:.2}:1");
        }
    }
}

#[test]
fn pill_border_meets_aa_ui_over_preview_bg() {
    let border = over(
        rgba_arr(PILL_BORDER.to_srgba_unmultiplied()),
        c32(PREVIEW_BG),
    );
    let ratio = contrast(border, c32(PREVIEW_BG));
    assert!(ratio >= AA_UI, "pill border vs preview bg {ratio:.2}:1");
}

#[test]
fn swatch_border_stands_out_on_dark_canvas() {
    let canvas = c32(theme::DARK.bg);
    let border = c32(theme::DARK.muted);
    let ratio = contrast(border, canvas);
    assert!(ratio >= AA_UI, "swatch border vs dark canvas {ratio:.2}:1");
    for (name, hex) in BG_PRESETS {
        let rgb = parse_hex_color(hex).unwrap();
        let swatch = [f64::from(rgb[0]), f64::from(rgb[1]), f64::from(rgb[2]), 1.0];
        let ratio = contrast(border, swatch);
        assert!(ratio >= AA_UI, "swatch border vs {name} {ratio:.2}:1");
    }
}

struct TestApp {
    styled: bool,
    zoom: f32,
    app: VinoOpenEffectsApp,
}

fn make_harness(
    width: f32,
    height: f32,
    zoom: f32,
    setup: impl FnOnce(&mut VinoOpenEffectsApp),
) -> (
    Harness<'static, TestApp>,
    tokio_mpsc::UnboundedReceiver<GuiCommand>,
    mpsc::Sender<UiUpdate>,
) {
    let (cmd_tx, cmd_rx) = tokio_mpsc::unbounded_channel();
    let (update_tx, update_rx) = mpsc::channel();
    let mut app = VinoOpenEffectsApp::for_test(cmd_tx, update_rx);
    setup(&mut app);
    let mut h = Harness::builder()
        .with_size((width, height))
        .build_ui_state(
            |ui, state: &mut TestApp| {
                if !state.styled {
                    theme::install(ui.ctx());
                    if (state.zoom - 1.0).abs() > f32::EPSILON {
                        ui.ctx().set_zoom_factor(state.zoom);
                    }
                    state.styled = true;
                    ui.ctx().request_repaint();
                }
                state.app.draw_ui(ui);
            },
            TestApp {
                styled: false,
                zoom,
                app,
            },
        );
    h.run_steps(3);
    (h, cmd_rx, update_tx)
}

#[test]
fn wide_effects_page_renders_preview_and_all_four_effect_sections() {
    let (h, _cmd_rx, _update_tx) = make_harness(960.0, 680.0, 1.0, |_| {});
    assert!(
        h.query_by_role_and_label(Role::Switch, "Center Stage")
            .is_some()
    );
    assert!(
        h.query_by_role_and_label(Role::Switch, "Background")
            .is_some()
    );
    assert!(
        h.query_by_role_and_label(Role::Switch, "Studio Light")
            .is_some()
    );
    assert!(
        h.query_by_role_and_label(Role::Switch, "Gesture Reactions")
            .is_some()
    );
    assert!(
        h.query_by_role_and_label(Role::Button, "Hold to compare")
            .is_some()
    );
    assert!(
        h.query_by_role_and_label(Role::Switch, "All effects")
            .is_some()
    );
}

#[test]
fn narrow_and_zoomed_layouts_render_cleanly_with_top_tabs() {
    let (h_narrow, _rx1, _tx1) = make_harness(520.0, 680.0, 1.0, |_| {});
    assert!(
        h_narrow
            .query_by_role_and_label(Role::Tab, "Effects")
            .is_some()
    );
    assert!(
        h_narrow
            .query_by_role_and_label(Role::Tab, "Preferences")
            .is_some()
    );
    assert!(
        h_narrow
            .query_by_role_and_label(Role::Tab, "Appearance")
            .is_some()
    );
    assert!(
        h_narrow
            .query_by_role_and_label(Role::Tab, "About")
            .is_some()
    );

    let (h_zoomed, _rx2, _tx2) = make_harness(960.0, 680.0, 2.0, |_| {});
    assert!(
        h_zoomed
            .query_by_role_and_label(Role::Tab, "Effects")
            .is_some()
    );
    assert!(
        h_zoomed
            .query_by_role_and_label(Role::Tab, "Preferences")
            .is_some()
    );
}

#[test]
fn master_effects_switch_sends_bypass_commands() {
    let (mut h, mut cmd_rx, _update_tx) = make_harness(960.0, 680.0, 1.0, |_| {});
    h.get_by_role_and_label(Role::Switch, "All effects").click();
    h.run_steps(2);
    assert!(matches!(
        cmd_rx.try_recv(),
        Ok(GuiCommand::SetBypass { on: true })
    ));

    h.get_by_role_and_label(Role::Switch, "All effects").click();
    h.run_steps(2);
    assert!(matches!(
        cmd_rx.try_recv(),
        Ok(GuiCommand::SetBypass { on: false })
    ));
}

#[test]
fn preferences_page_shows_camera_processor_models_and_startup() {
    let (mut h, _cmd_rx, update_tx) = make_harness(960.0, 680.0, 1.0, |app| {
        app.page = Page::Preferences;
    });
    let _ = update_tx.send(UiUpdate::Cameras {
        cameras: vec![CameraInfo {
            id: "cam-0".into(),
            name: "Integrated Webcam".into(),
        }],
        active: "cam-0".into(),
    });
    let caps: VariantMap = [
        ("models_ready".into(), bool_value(true)),
        ("virtual_camera".into(), str_value("vinoopeneffects")),
        ("inference_active".into(), str_value("npu")),
    ]
    .into();
    let _ = update_tx.send(UiUpdate::Capabilities(caps));
    h.run_steps(3);

    assert!(h.query_by_label("Camera").is_some());
    assert!(h.query_by_label("Processor").is_some());
    assert!(h.query_by_label("Models").is_some());
    assert!(h.query_by_label("Startup").is_some());
    for model in BUNDLED_MODELS {
        assert!(
            h.query_by_label(model.name).is_some(),
            "missing {}",
            model.name
        );
    }
    assert!(
        h.query_by_role_and_label(Role::Switch, "Start at login")
            .is_some()
    );
    assert!(
        h.query_by_role_and_label(Role::Switch, "Run in background")
            .is_some()
    );
}

#[test]
fn about_page_shows_updates_and_other_vinopilot_apps() {
    let (h, _cmd_rx, _update_tx) = make_harness(960.0, 680.0, 1.0, |app| {
        app.page = Page::About;
    });
    assert!(h.query_by_label("Updates").is_some());
    assert!(h.query_by_label("Check for updates").is_some());
    assert!(h.query_by_label("Other vinoPilot apps").is_some());
    assert!(h.query_by_label("Based on openeffects").is_some());
}

#[test]
fn daemon_status_and_inference_banners_trigger_actions() {
    let (mut h, mut cmd_rx, update_tx) = make_harness(960.0, 680.0, 1.0, |_| {});
    let _ = update_tx.send(UiUpdate::Status("stopped".into()));
    let caps: VariantMap = [
        ("inference_degraded".into(), bool_value(true)),
        ("inference_detail".into(), str_value("NPU compiler missing")),
    ]
    .into();
    let _ = update_tx.send(UiUpdate::Capabilities(caps));
    h.run_steps(3);

    assert!(h.query_by_label("Start").is_some());
    assert!(h.query_by_label("Retry NPU").is_some());

    h.get_by_label("Start").click();
    h.run_steps(2);
    assert!(matches!(cmd_rx.try_recv(), Ok(GuiCommand::Start)));

    h.get_by_label("Retry NPU").click();
    h.run_steps(2);
    assert!(matches!(cmd_rx.try_recv(), Ok(GuiCommand::RetryInference)));
}

fn drain_cmds(rx: &mut tokio_mpsc::UnboundedReceiver<GuiCommand>) -> Vec<GuiCommand> {
    let mut out = Vec::new();
    while let Ok(cmd) = rx.try_recv() {
        out.push(cmd);
    }
    out
}

#[test]
fn center_stage_expand_toggle_and_options_send_commands() {
    let (mut h, mut cmd_rx, _tx) = make_harness(960.0, 680.0, 1.0, |_| {});
    h.get_by_role_and_label(Role::Button, "Expand Center Stage")
        .click();
    h.get_by_role_and_label(Role::Switch, "Center Stage")
        .click();
    h.run_steps(2);

    let cmds = drain_cmds(&mut cmd_rx);
    assert!(
        cmds.iter()
            .any(|c| matches!(c, GuiCommand::SetEnabled { id, on: true } if id == "center_stage")),
        "{cmds:?}"
    );

    h.get_by_role_and_label(Role::RadioButton, "Tight").click();
    h.get_by_role_and_label(Role::RadioButton, "Whole Group")
        .click();
    h.run_steps(2);

    let cmds = drain_cmds(&mut cmd_rx);
    assert!(
        cmds.iter().any(|c| matches!(
            c,
            GuiCommand::SetParam { id, key, value }
                if id == "center_stage"
                    && key == "zoom"
                    && shared::dbus::value_as_string(value).as_deref() == Some("tight")
        )),
        "{cmds:?}"
    );
    assert!(
        cmds.iter().any(|c| matches!(
            c,
            GuiCommand::SetParam { id, key, value }
                if id == "center_stage"
                    && key == "mode"
                    && shared::dbus::value_as_string(value).as_deref() == Some("group")
        )),
        "{cmds:?}"
    );
}

#[test]
fn background_blur_replace_swatches_and_custom_color_send_commands() {
    let (mut h, mut cmd_rx, _tx) = make_harness(960.0, 900.0, 1.0, |_| {});
    h.get_by_role_and_label(Role::Switch, "Background").click();
    h.run_steps(2);
    let cmds = drain_cmds(&mut cmd_rx);
    assert!(
        cmds.iter()
            .any(|c| matches!(c, GuiCommand::SetEnabled { id, on: true } if id == "portrait_blur")),
        "{cmds:?}"
    );

    h.get_by_role_and_label(Role::RadioButton, "High").click();
    h.run_steps(2);
    let cmds = drain_cmds(&mut cmd_rx);
    assert!(
        cmds.iter().any(|c| matches!(
            c,
            GuiCommand::SetParam { id, key, value }
                if id == "portrait_blur"
                    && key == "strength"
                    && shared::dbus::value_as_u32(value) == Some(100)
        )),
        "{cmds:?}"
    );

    h.get_by_role_and_label(Role::RadioButton, "Replace")
        .click();
    h.run_steps(2);
    drain_cmds(&mut cmd_rx);

    h.get_by_role_and_label(Role::RadioButton, "Charcoal")
        .click();
    h.run_steps(2);
    let cmds = drain_cmds(&mut cmd_rx);
    assert!(
        cmds.iter().any(|c| matches!(
            c,
            GuiCommand::SetParam { id, key, value }
                if id == "bg_replace"
                    && key == "background"
                    && shared::dbus::value_as_string(value).as_deref() == Some("#1e1e2e")
        )),
        "{cmds:?}"
    );

    h.get_by_role_and_label(Role::RadioButton, "Custom color…")
        .click();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Apply color").click();
    h.run_steps(2);
    let cmds = drain_cmds(&mut cmd_rx);
    assert!(
        cmds.iter()
            .any(|c| matches!(c, GuiCommand::SetParam { id, key, .. } if id == "bg_replace" && key == "background")),
        "{cmds:?}"
    );
}

#[test]
fn a_picked_background_image_is_sent_and_marked() {
    let (mut h, mut cmd_rx, _tx) = make_harness(960.0, 900.0, 1.0, |app| {
        app.state.background.preset_images = BG_IMAGE_PRESETS
            .iter()
            .map(|preset| (preset.label, PathBuf::from("/presets").join(preset.file)))
            .collect();
    });
    h.get_by_role_and_label(Role::Switch, "Background").click();
    h.run_steps(2);
    h.get_by_role_and_label(Role::RadioButton, "Replace")
        .click();
    h.run_steps(2);
    drain_cmds(&mut cmd_rx);

    let picked = &BG_IMAGE_PRESETS[1];
    h.get_by_role_and_label(Role::RadioButton, picked.label)
        .click();
    h.run_steps(2);
    let path = format!("/presets/{}", picked.file);
    let cmds = drain_cmds(&mut cmd_rx);
    assert!(
        cmds.iter().any(|c| matches!(
            c,
            GuiCommand::SetParam { id, key, value }
                if id == "bg_replace"
                    && key == "background"
                    && shared::dbus::value_as_string(value).as_deref() == Some(path.as_str())
        )),
        "{cmds:?}"
    );
    for preset in BG_IMAGE_PRESETS {
        let tile = h.get_by_role_and_label(Role::RadioButton, preset.label);
        let on = tile.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True);
        assert_eq!(on, preset.label == picked.label, "{}", preset.label);
    }
}

#[test]
fn studio_light_expand_and_npu_auto_light_toggle() {
    let (mut h, mut cmd_rx, update_tx) = make_harness(960.0, 1200.0, 1.0, |_| {});
    let caps: VariantMap = [(
        "inference_available".into(),
        shared::dbus::str_array_value(&["cpu", "npu"]),
    )]
    .into();
    let _ = update_tx.send(UiUpdate::Capabilities(caps));
    h.run_steps(2);

    h.get_by_role_and_label(Role::Button, "Expand Studio Light")
        .click();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Switch, "Studio Light")
        .click();
    h.run_steps(2);
    let cmds = drain_cmds(&mut cmd_rx);
    assert!(
        cmds.iter()
            .any(|c| matches!(c, GuiCommand::SetEnabled { id, on: true } if id == "studio_light")),
        "{cmds:?}"
    );

    h.get_by_role_and_label(Role::Switch, "Brighten dark frames")
        .click();
    h.run_steps(2);
    let cmds = drain_cmds(&mut cmd_rx);
    assert!(
        cmds.iter().any(|c| matches!(
            c,
            GuiCommand::SetParam { id, key, value }
                if id == "studio_light"
                    && key == "auto_light"
                    && shared::dbus::value_as_bool(value) == Some(true)
        )),
        "{cmds:?}"
    );
}

#[test]
fn auto_light_runs_on_a_gpu_and_says_when_the_cpu_is_picked() {
    let (mut h, _rx, update_tx) = make_harness(960.0, 1200.0, 1.0, |app| {
        app.state.studio_light.expanded = true;
        app.state.studio_light.enabled = true;
    });
    let caps = |requested: &str| -> VariantMap {
        [
            ("inference_requested".into(), str_value(requested)),
            (
                "inference_available".into(),
                shared::dbus::str_array_value(&["gpu", "cpu"]),
            ),
        ]
        .into()
    };
    let _ = update_tx.send(UiUpdate::Capabilities(caps("auto")));
    h.run_steps(3);
    assert!(h.query_by_label(AUTO_LIGHT_NO_ACCEL).is_none());
    assert!(h.query_by_label(AUTO_LIGHT_ON_CPU).is_none());

    let _ = update_tx.send(UiUpdate::Capabilities(caps("cpu")));
    h.run_steps(3);
    assert!(h.query_by_label(AUTO_LIGHT_ON_CPU).is_some());
}

#[test]
fn reactions_expand_toggle_and_trigger_emoji() {
    let (mut h, mut cmd_rx, _tx) = make_harness(960.0, 1200.0, 1.0, |_| {});
    h.get_by_role_and_label(Role::Button, "Expand Gesture Reactions")
        .click();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Switch, "Gesture Reactions")
        .click();
    h.run_steps(2);
    let cmds = drain_cmds(&mut cmd_rx);
    assert!(
        cmds.iter()
            .any(|c| matches!(c, GuiCommand::SetEnabled { id, on: true } if id == "reactions")),
        "{cmds:?}"
    );

    h.get_by_role_and_label(Role::Button, "Heart").click();
    h.run_steps(2);
    let cmds = drain_cmds(&mut cmd_rx);
    assert!(
        cmds.iter()
            .any(|c| matches!(c, GuiCommand::TriggerReaction { id } if id == "heart")),
        "{cmds:?}"
    );
}

#[test]
fn preferences_processor_and_inline_delete_confirmation() {
    let (mut h, mut cmd_rx, update_tx) = make_harness(960.0, 900.0, 1.0, |app| {
        app.page = Page::Preferences;
        app.state.confirm_delete_models = true;
        app.state.delete_error = Some("Could not delete".into());
    });
    let caps: VariantMap = [
        ("models_ready".into(), bool_value(false)),
        (
            "inference_available".into(),
            shared::dbus::str_array_value(&["cpu", "npu"]),
        ),
    ]
    .into();
    let _ = update_tx.send(UiUpdate::Capabilities(caps));
    h.run_steps(3);

    assert!(h.query_by_role_and_label(Role::Button, "Delete").is_some());
    assert!(h.query_by_role_and_label(Role::Button, "Cancel").is_some());
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "Dismiss").click();
    h.run_steps(2);
    for label in ["Auto", "NPU", "GPU", "CPU"] {
        assert!(
            h.query_by_role_and_label(Role::RadioButton, label)
                .is_some(),
            "missing processor option {label}"
        );
    }
    h.get_by_role_and_label(Role::RadioButton, "GPU").click();
    h.run_steps(2);
    h.get_by_role_and_label(Role::RadioButton, "CPU").click();
    h.run_steps(2);

    let cmds = drain_cmds(&mut cmd_rx);
    assert!(
        cmds.iter()
            .any(|c| matches!(c, GuiCommand::SetInferenceProvider(p) if p == "gpu")),
        "{cmds:?}"
    );
    assert!(
        cmds.iter()
            .any(|c| matches!(c, GuiCommand::SetInferenceProvider(p) if p == "cpu")),
        "{cmds:?}"
    );
}

#[test]
fn preview_problem_and_live_states_and_toast_render() {
    let (mut h, _rx, _tx) = make_harness(1200.0, 720.0, 1.0, |app| {
        app.preview.show_problem("No video from virtual camera");
    });
    assert!(
        h.query_by_role_and_label(Role::Button, "Try again")
            .is_some()
    );
    assert!(
        h.query_by_role_and_label(Role::Button, "Restart camera services")
            .is_some()
    );

    h.state_mut()
        .app
        .state
        .show_toast(Tone::Info, "Models deleted");
    h.run_steps(1);
    assert!(h.state().app.state.toast.is_some());

    // Wide preview shows full "Virtual camera live".
    h.state_mut().app.preview.problem = None;
    h.state_mut().app.preview.has_frames = true;
    h.run_steps(2);
    assert!(
        h.query_by_role_and_label(Role::Label, "Virtual camera live")
            .is_some()
    );
}

#[test]
fn one_row_header_keeps_title_tabs_and_master_switch_non_overlapping() {
    let (h, _rx, _tx) = make_harness(860.0, 680.0, 1.0, |app| {
        app.app_title_bar = true;
    });
    assert_eq!(
        h.root().accesskit_node().label().as_deref(),
        Some("vinoOpenEffects")
    );
    let title = h
        .get_by_role_and_label(Role::Heading, "vinoOpenEffects")
        .rect();
    let effects_tab = h.get_by_role_and_label(Role::Tab, "Effects").rect();
    let about_tab = h.get_by_role_and_label(Role::Tab, "About").rect();
    let switch = h.get_by_role_and_label(Role::Switch, "All effects").rect();
    let minimise = h.get_by_role_and_label(Role::Button, "Minimise").rect();
    let close = h.get_by_role_and_label(Role::Button, "Close").rect();

    assert!(title.right() < effects_tab.left());
    assert!(
        about_tab.right() < switch.left(),
        "tabs {about_tab:?} overlap switch {switch:?}"
    );
    assert!(
        switch.right() < minimise.left(),
        "switch {switch:?} overlaps window buttons {minimise:?}"
    );
    assert!(minimise.right() < close.left());
}

#[test]
fn narrow_app_title_bar_shows_status_chip_tabs_and_master_switch() {
    let (h, _rx, _tx) = make_harness(360.0, 640.0, 1.0, |app| {
        app.app_title_bar = true;
    });
    let title = h
        .get_by_role_and_label(Role::Heading, "vinoOpenEffects")
        .rect();
    let minimise = h.get_by_role_and_label(Role::Button, "Minimise").rect();
    let switch = h.get_by_role_and_label(Role::Switch, "All effects").rect();
    assert!(
        title.right() <= minimise.left() + 1.0,
        "narrow title {title:?} collides with window controls {minimise:?}"
    );
    assert!(h.query_by_label("Ready").is_some());
    assert!(switch.top() > title.bottom());
    assert!(h.query_by_role_and_label(Role::Tab, "Effects").is_some());
}

#[test]
fn studio_light_sliders_have_exact_accessible_names_without_leading_space() {
    let (mut h, _rx, update_tx) = make_harness(960.0, 1200.0, 1.0, |app| {
        app.state.studio_light.expanded = true;
        app.state.studio_light.enabled = true;
        app.state.studio_light.auto_light = true;
    });
    let caps: VariantMap = [(
        "inference_available".into(),
        shared::dbus::str_array_value(&["cpu", "npu"]),
    )]
    .into();
    let _ = update_tx.send(UiUpdate::Capabilities(caps));
    h.run_steps(3);

    assert!(
        h.query_by_role_and_label(Role::Slider, "Auto light strength")
            .is_some()
    );
    assert!(
        h.query_by_role_and_label(Role::Slider, "Background brightness")
            .is_some()
    );
}

#[test]
fn switching_page_ends_active_compare() {
    let (mut h, mut cmd_rx, _tx) = make_harness(960.0, 680.0, 1.0, |app| {
        app.state.comparing = true;
    });
    h.state_mut().app.page = Page::Preferences;
    h.run_steps(2);

    assert!(!h.state().app.state.comparing);
    let cmds = drain_cmds(&mut cmd_rx);
    assert!(
        cmds.iter()
            .any(|c| matches!(c, GuiCommand::SetBypass { on: false })),
        "{cmds:?}"
    );
}

#[test]
fn error_toast_stays_open_until_dismissed() {
    let (mut h, _rx, _tx) = make_harness(960.0, 680.0, 1.0, |app| {
        app.state.show_toast(Tone::Error, "Portal unavailable");
    });
    assert!(h.state().app.state.toast.is_some());
    h.get_by_role_and_label(Role::Button, "Dismiss").click();
    h.run_steps(2);
    assert!(h.state().app.state.toast.is_none());
}

#[test]
fn custom_swatch_contrasting_ink_meets_aa_for_light_and_dark_colors() {
    let samples = [
        [0, 0, 0],
        [255, 255, 255],
        [255, 230, 0],
        [24, 32, 64],
        [128, 128, 128],
        [240, 240, 240],
    ];
    for rgb in samples {
        let fg = c32(contrasting_ink(rgb));
        let bg = [f64::from(rgb[0]), f64::from(rgb[1]), f64::from(rgb[2]), 1.0];
        let ratio = contrast(fg, bg);
        assert!(
            ratio >= AA_TEXT,
            "ink contrast over {rgb:?} was {ratio:.2}:1"
        );
    }
}

#[test]
fn master_bypass_disables_reaction_buttons_in_accessibility_tree() {
    let (h, _rx, _tx) = make_harness(960.0, 1200.0, 1.0, |app| {
        app.state.reactions.expanded = true;
        app.state.bypass = true;
    });
    let heart = h.get_by_role_and_label(Role::Button, "Heart");
    assert!(heart.accesskit_node().is_disabled());
}

fn preview_rect(h: &Harness<'static, TestApp>) -> egui::Rect {
    h.get_by_role_and_label(Role::Image, "Camera preview")
        .rect()
}

#[test]
fn the_problem_notice_buttons_are_centred_in_the_preview() {
    for (width, height) in [(1200.0, 700.0), (400.0, 700.0), (340.0, 700.0)] {
        let (h, _rx, _tx) = make_harness(width, height, 1.0, |app| {
            app.preview.show_problem("No video from virtual camera");
        });
        let preview = preview_rect(&h);
        let buttons = h
            .get_by_role_and_label(Role::Button, "Try again")
            .rect()
            .union(
                h.get_by_role_and_label(Role::Button, "Restart camera services")
                    .rect(),
            );
        assert!(
            (buttons.center().x - preview.center().x).abs() < 2.0,
            "{width} px window: buttons {buttons:?} in preview {preview:?}"
        );
        assert!(preview.contains_rect(buttons));
    }
}

#[test]
fn a_preview_problem_is_retried_when_the_effects_page_is_reopened() {
    let (mut h, _rx, _tx) = make_harness(960.0, 680.0, 1.0, |app| {
        app.preview.show_problem("No video from virtual camera");
    });
    h.state_mut().app.page = Page::Preferences;
    h.run_steps(2);
    h.state_mut().app.page = Page::Effects;
    h.run_steps(2);
    assert_eq!(h.state().app.preview.problem, None);
}

#[test]
fn the_preview_gets_most_of_the_default_window() {
    let [width, height] = DEFAULT_SIZE;
    let (h, _rx, _tx) = make_harness(width, height, 1.0, |app| app.app_title_bar = true);
    let preview = preview_rect(&h);
    assert!(
        preview.width() * preview.height() > 0.55 * width * height,
        "{preview:?}"
    );
}

#[test]
fn a_mid_sized_window_stacks_a_full_width_preview_above_the_controls() {
    let (h, _rx, _tx) = make_harness(800.0, 900.0, 1.0, |_| {});
    let preview = preview_rect(&h);
    let first = h.get_by_role_and_label(Role::Switch, "Center Stage").rect();
    assert!(preview.width() > 700.0, "{preview:?}");
    assert!(first.top() > preview.bottom());
}

#[test]
fn the_controls_column_keeps_options_beside_their_labels() {
    let [width, height] = DEFAULT_SIZE;
    let (h, _rx, _tx) = make_harness(width, height, 1.0, |app| {
        app.state.center_stage.enabled = true;
        app.state.center_stage.expanded = true;
        app.state.background.blur_enabled = true;
    });
    for (label, option) in [("Tracking", "Whole Group"), ("Strength", "High")] {
        let label = h.get_by_role_and_label(Role::Label, label).rect();
        let option = h.get_by_role_and_label(Role::RadioButton, option).rect();
        assert!(
            label.y_range().intersects(option.y_range()) && option.right() < width,
            "{label:?} {option:?}"
        );
    }
}

#[test]
fn inline_color_picker_supports_keyboard_adjustment_for_sv_and_hue() {
    let (mut h, _cmd_rx, _update_tx) = make_harness(960.0, 1100.0, 1.0, |app| {
        app.state.background.bg_enabled = true;
        app.state.background.expanded = true;
        app.state.background.custom_color_open = true;
        app.state.background.custom_hsv = [0.5, 0.5, 0.5];
    });

    // Focus SV square by clicking its center, then adjust with arrow keys (+ Shift).
    h.get_by_role_and_label(Role::Slider, "Color saturation and brightness")
        .click();
    h.run_steps(2);
    let sv_after_click = h.state().app.state.background.custom_hsv;

    h.key_press(egui::Key::ArrowRight);
    h.run_steps(2);
    assert!(
        h.state().app.state.background.custom_hsv[1] > sv_after_click[1] + 0.04,
        "ArrowRight should increase saturation"
    );

    let s_before_shift = h.state().app.state.background.custom_hsv[1];
    h.key_press_modifiers(egui::Modifiers::SHIFT, egui::Key::ArrowLeft);
    h.run_steps(2);
    assert!(
        (h.state().app.state.background.custom_hsv[1] - (s_before_shift - 0.01)).abs() < 0.005,
        "Shift+ArrowLeft should decrease saturation by fine step"
    );

    let v_before = h.state().app.state.background.custom_hsv[2];
    h.key_press(egui::Key::ArrowUp);
    h.run_steps(2);
    assert!(
        h.state().app.state.background.custom_hsv[2] > v_before + 0.04,
        "ArrowUp should increase brightness"
    );

    // Focus Hue bar by clicking its center, then adjust with ArrowRight.
    h.get_by_role_and_label(Role::Slider, "Hue").click();
    h.run_steps(2);
    let hue_after_click = h.state().app.state.background.custom_hsv[0];
    h.key_press(egui::Key::ArrowRight);
    h.run_steps(2);
    assert!(
        h.state().app.state.background.custom_hsv[0] > hue_after_click + 0.04,
        "ArrowRight should increase hue"
    );
}

/// Not clicked: the page saves to the user's own gui.toml.
#[test]
fn appearance_offers_theme_and_system_title_bar_off() {
    let (h, _rx, _tx) = make_harness(960.0, 680.0, 1.0, |app| app.page = Page::Appearance);
    for (label, expected) in [
        ("System", egui::accesskit::Toggled::True),
        ("Light", egui::accesskit::Toggled::False),
        ("Dark", egui::accesskit::Toggled::False),
    ] {
        let radio = h.get_by_role_and_label(Role::RadioButton, label);
        assert_eq!(radio.accesskit_node().toggled(), Some(expected), "{label}");
    }
    let switch = h.get_by_role_and_label(Role::Switch, "System title bar");
    assert_eq!(
        switch.accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::False)
    );
}
