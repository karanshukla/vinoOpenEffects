//! The live preview: the daemon's virtual camera through `pipewiresrc` into a
//! GStreamer `appsink`, uploaded to an `egui::TextureHandle` and drawn with
//! cover-fit cropping. Runs only while the Effects page is active and the
//! window is visible, so hiding or closing releases the real camera.

use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use gst::prelude::*;
use gst_video::prelude::*;
use gstreamer as gst;
use gstreamer_app as gst_app;
use gstreamer_video as gst_video;
use vino_ui::eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Layout, Pos2, Rect, RichText, Sense, Stroke,
    StrokeKind, TextureHandle, TextureOptions, Ui, Vec2, pos2, vec2,
};
use vino_ui::{Icon, a11y, icons, theme, widgets};

use crate::constants::VCAM_NODE_NAME;
use crate::dbus_client::{CmdTx, GuiCommand};
use crate::state::AppState;

/// How long to wait for the first frame before saying something is wrong.
/// Covers the camera opening and the models loading on first use; a missing
/// PipeWire target would otherwise sit silent for pipewiresrc's own 30 s.
const NO_FRAMES_TIMEOUT: Duration = Duration::from_secs(10);
const NODE_REREGISTER: Duration = Duration::from_secs(2);

/// Preview frame canvas colour.
pub(crate) const PREVIEW_BG: Color32 = Color32::from_rgb(0x0b, 0x0b, 0x0d);
/// Preview status text over `PREVIEW_BG` (WCAG AA checked in `ui_tests`).
pub(crate) const PREVIEW_STATUS_TEXT: Color32 = Color32::from_rgb(0xd8, 0xd8, 0xde);
/// Translucent pill fill over live video (WCAG AA checked over white & black).
pub(crate) const PILL_BG: [u8; 4] = [14, 14, 17, 178];
pub(crate) const PILL_HOVER: [u8; 4] = [30, 30, 36, 204];
pub(crate) const PILL_COMPARING: [u8; 4] = [60, 60, 70, 230];
pub(crate) const PILL_TEXT: Color32 = Color32::from_rgb(0xf2, 0xf2, 0xf5);
const PILL_BORDER: Color32 = Color32::from_rgba_premultiplied(42, 42, 42, 42);

#[derive(Default)]
struct FrameSlot {
    width: usize,
    height: usize,
    rgba: Vec<u8>,
    seq: u64,
    error: Option<String>,
}

pub struct PreviewPlayer {
    slot: Arc<Mutex<FrameSlot>>,
    pipeline: Option<gst::Pipeline>,
    texture: Option<TextureHandle>,
    last_seq: u64,
    pub has_frames: bool,
    attempt_started: Option<Instant>,
    pub problem: Option<String>,
    pub restarting_services: bool,
    restart_rx: Option<mpsc::Receiver<Result<(), String>>>,
    /// Disabled in headless unit tests so tests never open GStreamer/PipeWire.
    enabled: bool,
}

impl PreviewPlayer {
    pub fn new(enabled: bool) -> Self {
        Self {
            slot: Arc::new(Mutex::new(FrameSlot::default())),
            pipeline: None,
            texture: None,
            last_seq: 0,
            has_frames: false,
            attempt_started: None,
            problem: None,
            restarting_services: false,
            restart_rx: None,
            enabled,
        }
    }

    pub fn is_running(&self) -> bool {
        self.pipeline.is_some()
    }

    pub fn start(&mut self, ctx: &egui::Context) {
        if !self.enabled {
            return;
        }
        self.has_frames = false;
        self.problem = None;
        self.attempt_started = Some(Instant::now());
        if let Ok(mut slot) = self.slot.lock() {
            slot.error = None;
        }

        if self.pipeline.is_none() {
            match self.build_pipeline(ctx) {
                Ok(pipeline) => self.pipeline = Some(pipeline),
                Err(err) => {
                    self.show_problem(
                        missing_plugin().unwrap_or_else(|| format!("Preview unavailable: {err}")),
                    );
                    return;
                }
            }
        }

        if let Some(pipeline) = &self.pipeline
            && let Err(err) = pipeline.set_state(gst::State::Playing)
        {
            self.show_problem(format!("Could not start preview: {err}"));
        }
    }

    pub fn stop(&mut self) {
        self.attempt_started = None;
        if let Some(pipeline) = &self.pipeline {
            let _ = pipeline.set_state(gst::State::Null);
        }
        self.has_frames = false;
    }

    pub fn drop_pipeline(&mut self) {
        self.attempt_started = None;
        if let Some(pipeline) = self.pipeline.take() {
            let _ = pipeline.set_state(gst::State::Null);
        }
        self.has_frames = false;
    }

    pub fn restart_pipeline(&mut self, ctx: &egui::Context) {
        self.drop_pipeline();
        self.start(ctx);
    }

    pub fn show_problem(&mut self, text: impl Into<String>) {
        self.attempt_started = None;
        self.has_frames = false;
        self.problem = Some(text.into());
    }

    /// Restart WirePlumber and the daemon off the UI thread, then reconnect.
    pub fn restart_services(&mut self, ctx: &egui::Context) {
        self.drop_pipeline();
        self.restarting_services = true;
        self.problem = Some("Restarting camera services…".into());
        let (tx, rx) = mpsc::channel();
        self.restart_rx = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let out = std::process::Command::new("systemctl")
                .args(["--user", "restart", "wireplumber", "vinoopeneffects-daemon"])
                .output();
            std::thread::sleep(NODE_REREGISTER);
            let res = match out {
                Ok(out) if out.status.success() => Ok(()),
                Ok(out) => Err(format!(
                    "Restart failed: {}",
                    String::from_utf8_lossy(&out.stderr).trim()
                )),
                Err(_) => Err("Could not run systemctl.".into()),
            };
            let _ = tx.send(res);
            ctx.request_repaint();
        });
    }

    /// Poll for new frames, bus errors, timeouts, and service restart results.
    pub fn poll(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.restart_rx
            && let Ok(result) = rx.try_recv()
        {
            self.restart_rx = None;
            self.restarting_services = false;
            match result {
                Ok(()) => self.restart_pipeline(ctx),
                Err(err) => self.show_problem(err),
            }
        }

        // Poll GStreamer bus for errors without needing a GLib main loop.
        if let Some(pipeline) = &self.pipeline
            && let Some(bus) = pipeline.bus()
        {
            while let Some(msg) = bus.pop_filtered(&[gst::MessageType::Error]) {
                if let gst::MessageView::Error(err) = msg.view() {
                    let text = err.error().to_string();
                    self.drop_pipeline();
                    let friendly = if text.contains("target not found") {
                        "Virtual camera not found in PipeWire. Restart camera services.".to_string()
                    } else {
                        format!("Preview error: {text}")
                    };
                    self.show_problem(friendly);
                    break;
                }
            }
        }

        // Pull latest frame from the appsink slot if sequence advanced.
        let mut new_image = None;
        let mut slot_err = None;
        if let Ok(mut slot) = self.slot.lock() {
            if let Some(err) = slot.error.take() {
                slot_err = Some(err);
            } else if slot.seq != self.last_seq && slot.width > 0 && slot.height > 0 {
                self.last_seq = slot.seq;
                new_image = Some(egui::ColorImage::from_rgba_unmultiplied(
                    [slot.width, slot.height],
                    &slot.rgba,
                ));
            }
        }
        if let Some(err) = slot_err {
            self.drop_pipeline();
            self.show_problem(err);
        } else if let Some(image) = new_image {
            self.has_frames = true;
            self.problem = None;
            self.attempt_started = None;
            match &mut self.texture {
                Some(tex) => tex.set(image, TextureOptions::LINEAR),
                None => {
                    self.texture =
                        Some(ctx.load_texture("camera-preview", image, TextureOptions::LINEAR));
                }
            }
        }

        if let Some(started) = self.attempt_started {
            if !self.has_frames && started.elapsed() >= NO_FRAMES_TIMEOUT {
                self.show_problem("No video from virtual camera");
            } else if !self.has_frames {
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        }
    }

    /// `pipewiresrc target-object=vinoopeneffects ! videoconvert ! video/x-raw,format=RGBA ! appsink`
    fn build_pipeline(&self, ctx: &egui::Context) -> Result<gst::Pipeline, anyhow::Error> {
        let src = gst::ElementFactory::make("pipewiresrc")
            .property("target-object", VCAM_NODE_NAME)
            .build()?;
        let convert = gst::ElementFactory::make("videoconvert").build()?;
        let caps = gst_video::VideoCapsBuilder::new()
            .format(gst_video::VideoFormat::Rgba)
            .build();
        let appsink = gst_app::AppSink::builder()
            .caps(&caps)
            .drop(true)
            .max_buffers(1)
            .sync(false)
            .build();

        let slot = Arc::clone(&self.slot);
        let repaint_ctx = ctx.clone();
        appsink.set_callbacks(
            gst_app::AppSinkCallbacks::builder()
                .new_sample(move |sink| {
                    let sample = sink.pull_sample().map_err(|_| gst::FlowError::Eos)?;
                    let caps = sample.caps().ok_or(gst::FlowError::Error)?;
                    let info =
                        gst_video::VideoInfo::from_caps(caps).map_err(|_| gst::FlowError::Error)?;
                    let buffer = sample.buffer().ok_or(gst::FlowError::Error)?;
                    let frame = gst_video::VideoFrameRef::from_buffer_ref_readable(buffer, &info)
                        .map_err(|_| gst::FlowError::Error)?;

                    let width = frame.width() as usize;
                    let height = frame.height() as usize;
                    let stride = frame.plane_stride()[0] as usize;
                    let row_bytes = width * 4;
                    let data = frame.plane_data(0).map_err(|_| gst::FlowError::Error)?;

                    if let Ok(mut guard) = slot.lock() {
                        guard.width = width;
                        guard.height = height;
                        guard.rgba.resize(row_bytes * height, 0);
                        if stride == row_bytes {
                            guard.rgba.copy_from_slice(&data[..row_bytes * height]);
                        } else {
                            for y in 0..height {
                                let src_row = &data[y * stride..y * stride + row_bytes];
                                let dst_row = &mut guard.rgba[y * row_bytes..(y + 1) * row_bytes];
                                dst_row.copy_from_slice(src_row);
                            }
                        }
                        guard.seq = guard.seq.wrapping_add(1);
                    }
                    repaint_ctx.request_repaint();
                    Ok(gst::FlowSuccess::Ok)
                })
                .build(),
        );

        let pipeline = gst::Pipeline::new();
        pipeline.add_many([&src, &convert, appsink.upcast_ref()])?;
        gst::Element::link_many([&src, &convert, appsink.upcast_ref()])?;
        Ok(pipeline)
    }

    /// Paint the preview canvas and its floating overlay controls into `rect`.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        narrow: bool,
        state: &mut AppState,
        cmd_tx: &CmdTx,
    ) {
        let radius = CornerRadius::same(12);
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, radius, PREVIEW_BG);

        if self.has_frames
            && let Some(tex) = &self.texture
        {
            let uv = cover_uv_rect(tex.resolution(), rect);
            let mut mesh = egui::Mesh::with_texture(tex.id());
            mesh.add_rect_with_uv(rect, uv, Color32::WHITE);
            painter.add(egui::Shape::mesh(mesh));
        }

        // Subtle border around the frame.
        let p = theme::palette(ui.ctx());
        painter.rect_stroke(rect, radius, Stroke::new(1.0, p.rule), StrokeKind::Inside);

        // Allocate an accessible region for the preview itself.
        let preview_resp = ui.interact(rect, ui.scope_id().with("camera-preview"), Sense::hover());
        preview_resp.widget_info(|| {
            let mut info = egui::WidgetInfo::new(egui::Role::Image);
            info.label = Some("Camera preview".into());
            info
        });

        // Centered status or problem notice.
        if let Some(problem) = self.problem.clone() {
            let center_rect = rect.shrink2(vec2(24.0, 24.0));
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(center_rect)
                    .layout(Layout::top_down(Align::Center)),
            );
            child.add_space(((center_rect.height() - 80.0) / 2.0).max(0.0));
            let lbl = child.add(
                egui::Label::new(
                    RichText::new(&problem)
                        .size(13.5)
                        .color(PREVIEW_STATUS_TEXT),
                )
                .wrap(),
            );
            a11y::live(&lbl);
            child.add_space(12.0);
            child.horizontal(|ui| {
                let busy = self.restarting_services;
                if pill_button(ui, "Try again", None, false, !busy, "Reconnect to the virtual camera").clicked() {
                    self.restart_pipeline(ui.ctx());
                }
                ui.add_space(8.0);
                if pill_button(
                    ui,
                    "Restart camera services",
                    None,
                    false,
                    !busy,
                    "Restarts WirePlumber and the camera service. Other apps may briefly lose camera or audio.",
                )
                .clicked()
                {
                    self.restart_services(ui.ctx());
                }
            });
        } else if !self.has_frames {
            let center_rect = rect.shrink2(vec2(24.0, 24.0));
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(center_rect)
                    .layout(Layout::top_down(Align::Center)),
            );
            child.add_space(((center_rect.height() - 28.0) / 2.0).max(0.0));
            child.horizontal(|ui| {
                widgets::spinner(ui);
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Connecting…")
                        .size(13.5)
                        .color(PREVIEW_STATUS_TEXT),
                );
            });
        }

        let pad = 12.0;
        let inner = rect.shrink(pad);

        // Top row: camera picker (left) + live pill (right).
        let top_rect = Rect::from_min_max(
            inner.min,
            pos2(inner.max.x, (inner.min.y + 34.0).min(inner.max.y)),
        );
        let mut top_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(top_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        camera_picker(&mut top_ui, state, cmd_tx, narrow);
        top_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if self.has_frames {
                let text = if narrow {
                    "Live"
                } else {
                    "Virtual camera live"
                };
                live_pill(ui, text, p.on);
            }
        });

        // Bottom row: Hold to compare (left) + virtual camera node pill (right).
        let bottom_rect = Rect::from_min_max(
            pos2(inner.min.x, (inner.max.y - 34.0).max(inner.min.y)),
            inner.max,
        );
        let mut bottom_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(bottom_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        let compare_enabled = !state.bypass;
        let compare_resp = pill_button(
            &mut bottom_ui,
            "Hold to compare",
            Some(Icon::FlipH),
            state.comparing,
            compare_enabled,
            "View original camera feed",
        );
        let key_held = compare_resp.has_focus()
            && bottom_ui.input(|i| i.key_down(egui::Key::Space) || i.key_down(egui::Key::Enter));
        let pointer_held = compare_resp.is_pointer_button_down_on();
        let want_compare = compare_enabled && (pointer_held || key_held);
        if want_compare && !state.comparing {
            state.start_compare(cmd_tx);
        } else if !want_compare && state.comparing {
            state.end_compare(cmd_tx);
        }

        if !narrow {
            bottom_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let name = if state.virtual_camera == "—" {
                    VCAM_NODE_NAME
                } else {
                    state.virtual_camera.as_str()
                };
                node_pill(ui, name);
            });
        }
    }
}

fn camera_picker(ui: &mut Ui, state: &mut AppState, cmd_tx: &CmdTx, narrow: bool) {
    let selected_label = state
        .cameras
        .iter()
        .find(|c| c.id == state.active_camera)
        .or_else(|| state.cameras.first())
        .map(|c| c.name.clone())
        .unwrap_or_else(|| "No cameras found".into());
    let width = if narrow { 160.0 } else { 210.0 };
    ui.add_enabled_ui(!state.cameras.is_empty(), |ui| {
        let resp =
            widgets::combo(ui, "preview-camera-picker", selected_label, width).show_ui(ui, |ui| {
                for cam in &state.cameras {
                    let is_active = cam.id == state.active_camera;
                    if ui.selectable_label(is_active, &cam.name).clicked() && !is_active {
                        state.active_camera = cam.id.clone();
                        let _ = cmd_tx.send(GuiCommand::SelectCamera { id: cam.id.clone() });
                    }
                }
            });
        resp.response.on_hover_text("Camera");
    });
}

fn rgba_color(c: [u8; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3])
}

fn live_pill(ui: &mut Ui, text: &str, dot_color: Color32) {
    let galley = ui.painter().layout_no_wrap(
        text.to_string(),
        FontId::new(12.5, theme::medium()),
        PILL_TEXT,
    );
    let size = vec2(galley.size().x + 32.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(14), rgba_color(PILL_BG));
        painter.rect_stroke(
            rect,
            CornerRadius::same(14),
            Stroke::new(1.0, PILL_BORDER),
            StrokeKind::Inside,
        );
        painter.circle_filled(pos2(rect.left() + 13.0, rect.center().y), 4.0, dot_color);
        painter.galley(
            pos2(rect.left() + 23.0, rect.center().y - galley.size().y / 2.0),
            galley,
            PILL_TEXT,
        );
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
    a11y::live(&resp);
}

fn node_pill(ui: &mut Ui, name: &str) {
    let galley = ui.painter().layout_no_wrap(
        name.to_string(),
        FontId::new(12.0, egui::FontFamily::Monospace),
        PILL_TEXT,
    );
    let size = vec2(galley.size().x + 20.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(14), rgba_color(PILL_BG));
        painter.rect_stroke(
            rect,
            CornerRadius::same(14),
            Stroke::new(1.0, PILL_BORDER),
            StrokeKind::Inside,
        );
        painter.galley(
            pos2(rect.left() + 10.0, rect.center().y - galley.size().y / 2.0),
            galley,
            PILL_TEXT,
        );
    }
    resp.on_hover_text("Select this camera in Zoom, OBS, or your browser");
}

fn pill_button(
    ui: &mut Ui,
    label: &str,
    icon: Option<Icon>,
    active: bool,
    enabled: bool,
    tooltip: &str,
) -> egui::Response {
    let text_color = if enabled {
        PILL_TEXT
    } else {
        PILL_TEXT.gamma_multiply(0.5)
    };
    let galley = ui.painter().layout_no_wrap(
        label.to_string(),
        FontId::new(12.5, theme::medium()),
        text_color,
    );
    let icon_w = if icon.is_some() { 20.0 } else { 0.0 };
    let size = vec2(galley.size().x + icon_w + 22.0, 30.0);
    let sense = if enabled {
        Sense::click_and_drag()
    } else {
        Sense::hover()
    };
    let (rect, resp) = ui.allocate_exact_size(size, sense);
    if ui.is_rect_visible(rect) {
        let bg = if active {
            rgba_color(PILL_COMPARING)
        } else if enabled && resp.hovered() {
            rgba_color(PILL_HOVER)
        } else {
            rgba_color(PILL_BG)
        };
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(15), bg);
        let stroke = if resp.has_focus() {
            Stroke::new(2.0, theme::palette(ui.ctx()).accent)
        } else {
            Stroke::new(1.0, PILL_BORDER)
        };
        painter.rect_stroke(rect, CornerRadius::same(15), stroke, StrokeKind::Inside);
        let mut x = rect.left() + 11.0;
        if let Some(ic) = icon {
            let icon_rect =
                Rect::from_center_size(pos2(x + 7.0, rect.center().y), Vec2::splat(14.0));
            icons::paint(painter, icon_rect, ic, text_color);
            x += icon_w;
        }
        painter.galley(
            pos2(x, rect.center().y - galley.size().y / 2.0),
            galley,
            text_color,
        );
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, enabled, label));
    resp.on_hover_text(tooltip)
}

/// UV rectangle for `ContentFit::Cover` cropping of `image_size` into `target_rect`.
pub fn cover_uv_rect(image_size: [usize; 2], target_rect: Rect) -> Rect {
    let img_w = image_size[0] as f32;
    let img_h = image_size[1] as f32;
    let dst_w = target_rect.width();
    let dst_h = target_rect.height();
    if img_w <= 0.0 || img_h <= 0.0 || dst_w <= 0.0 || dst_h <= 0.0 {
        return Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
    }
    let img_aspect = img_w / img_h;
    let dst_aspect = dst_w / dst_h;
    if img_aspect > dst_aspect {
        let keep = dst_aspect / img_aspect;
        let pad = (1.0 - keep) * 0.5;
        Rect::from_min_max(pos2(pad, 0.0), pos2(1.0 - pad, 1.0))
    } else {
        let keep = img_aspect / dst_aspect;
        let pad = (1.0 - keep) * 0.5;
        Rect::from_min_max(pos2(0.0, pad), pos2(1.0, 1.0 - pad))
    }
}

/// Which GStreamer plugin the preview lacks, in words, with the package that
/// has it (`docs/install.md`).
fn missing_plugin() -> Option<String> {
    let (what, packages) = [
        (
            "pipewiresrc",
            "PipeWire",
            "pipewire-gstreamer, gstreamer1.0-pipewire or gst-plugin-pipewire",
        ),
        (
            "videoconvert",
            "video convert",
            "gstreamer1-plugins-base or gstreamer1.0-plugins-base",
        ),
        (
            "appsink",
            "app sink",
            "gstreamer1-plugins-base or gstreamer1.0-plugins-base",
        ),
    ]
    .into_iter()
    .find(|(element, _, _)| gst::ElementFactory::find(element).is_none())
    .map(|(_, what, packages)| (what, packages))?;
    Some(format!("Missing GStreamer {what} plugin ({packages})."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cover_uv_crops_wider_image_horizontally() {
        let target = Rect::from_min_size(Pos2::ZERO, vec2(400.0, 400.0));
        let uv = cover_uv_rect([1600, 800], target);
        assert!((uv.min.x - 0.25).abs() < 1e-5);
        assert!((uv.max.x - 0.75).abs() < 1e-5);
        assert_eq!(uv.min.y, 0.0);
        assert_eq!(uv.max.y, 1.0);
    }

    #[test]
    fn cover_uv_crops_taller_image_vertically() {
        let target = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 400.0));
        let uv = cover_uv_rect([400, 400], target);
        assert_eq!(uv.min.x, 0.0);
        assert_eq!(uv.max.x, 1.0);
        assert!((uv.min.y - 0.25).abs() < 1e-5);
        assert!((uv.max.y - 0.75).abs() < 1e-5);
    }

    #[test]
    fn cover_uv_keeps_matching_aspect_full_frame() {
        let target = Rect::from_min_size(Pos2::ZERO, vec2(640.0, 360.0));
        let uv = cover_uv_rect([1280, 720], target);
        assert_eq!(uv, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)));
    }
}
