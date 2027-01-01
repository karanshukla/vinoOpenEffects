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
/// A live preview this long without a new frame has lost the virtual camera.
const FRAME_STALL: Duration = Duration::from_secs(3);
/// How long quitting waits for the camera to be released.
const RELEASE_TIMEOUT: Duration = Duration::from_millis(500);
const NOTICE_BUTTON_GAP: f32 = 8.0;
const PILL_BUTTON_HEIGHT: f32 = 30.0;

/// Preview frame canvas colour.
pub(crate) const PREVIEW_BG: Color32 = Color32::from_rgb(0x0b, 0x0b, 0x0d);
/// Preview status text over `PREVIEW_BG` (WCAG AA checked in `ui_tests`).
pub(crate) const PREVIEW_STATUS_TEXT: Color32 = Color32::from_rgb(0xd8, 0xd8, 0xde);
/// Translucent pill fill over live video (WCAG AA checked over white & black).
pub(crate) const PILL_BG: [u8; 4] = [14, 14, 17, 178];
pub(crate) const PILL_HOVER: [u8; 4] = [30, 30, 36, 204];
pub(crate) const PILL_COMPARING: [u8; 4] = [60, 60, 70, 230];
pub(crate) const PILL_TEXT: Color32 = Color32::from_rgb(0xf2, 0xf2, 0xf5);
pub(crate) const PILL_BORDER: [u8; 4] = [130, 134, 142, 200];

#[derive(Default)]
struct FrameSlot {
    width: usize,
    height: usize,
    rgba: Vec<u8>,
    seq: u64,
}

/// Starts something on its own thread and stops it there once dropped.
/// `pipewiresrc` blocks inside its state change until the virtual camera
/// exists, so on the UI thread a stopped daemon meant no window at all
/// (pinned by `tests::a_start_that_blocks_never_holds_up_the_ui`).
struct Worker {
    _stop: mpsc::Sender<()>,
    failure: mpsc::Receiver<String>,
    thread: std::thread::JoinHandle<()>,
}

impl Worker {
    fn spawn(
        start: impl FnOnce() -> Result<(), String> + Send + 'static,
        stop: impl FnOnce() + Send + 'static,
    ) -> Self {
        let (stop_tx, stop_rx) = mpsc::channel::<()>();
        let (failure_tx, failure) = mpsc::channel();
        let thread = std::thread::spawn(move || {
            if let Err(err) = start() {
                let _ = failure_tx.send(err);
            }
            // Returns when the `Worker` is dropped: nothing is ever sent.
            let _ = stop_rx.recv();
            stop();
        });
        Self {
            _stop: stop_tx,
            failure,
            thread,
        }
    }
}

struct RunningPipeline {
    pipeline: gst::Pipeline,
    worker: Worker,
}

impl RunningPipeline {
    fn start(pipeline: gst::Pipeline, ctx: &egui::Context) -> Self {
        let (playing, stopping, ctx) = (pipeline.clone(), pipeline.clone(), ctx.clone());
        let worker = Worker::spawn(
            move || {
                let started = playing.set_state(gst::State::Playing);
                ctx.request_repaint();
                started.map(|_| ()).map_err(|err| err.to_string())
            },
            move || {
                let _ = stopping.set_state(gst::State::Null);
            },
        );
        Self { pipeline, worker }
    }
}

pub struct PreviewPlayer {
    slot: Arc<Mutex<FrameSlot>>,
    scratch_rgba: Vec<u8>,
    pipeline: Option<RunningPipeline>,
    /// The last dropped pipeline's thread, until it has let go of the camera.
    releasing: Option<std::thread::JoinHandle<()>>,
    playing: bool,
    texture: Option<TextureHandle>,
    last_seq: u64,
    pub has_frames: bool,
    last_frame: Option<Instant>,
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
            scratch_rgba: Vec::new(),
            pipeline: None,
            releasing: None,
            playing: false,
            texture: None,
            last_seq: 0,
            has_frames: false,
            last_frame: None,
            attempt_started: None,
            problem: None,
            restarting_services: false,
            restart_rx: None,
            enabled,
        }
    }

    pub fn is_running(&self) -> bool {
        self.playing
    }

    fn discard_buffered_frame(&mut self) {
        if let Ok(slot) = self.slot.lock() {
            self.last_seq = slot.seq;
        }
    }

    pub fn start(&mut self, ctx: &egui::Context) {
        if !self.enabled {
            return;
        }
        self.has_frames = false;
        self.problem = None;
        self.attempt_started = Some(Instant::now());
        self.discard_buffered_frame();

        self.release_pipeline();
        match self.build_pipeline(ctx) {
            Ok(pipeline) => {
                self.pipeline = Some(RunningPipeline::start(pipeline, ctx));
                self.playing = true;
            }
            Err(err) => {
                self.playing = false;
                self.show_problem(
                    missing_plugin().unwrap_or_else(|| format!("Preview unavailable: {err}")),
                );
            }
        }
    }

    /// The preview went out of sight: release the camera, and forget any
    /// problem so coming back tries again (checked by
    /// `ui_tests::a_preview_problem_is_retried_when_the_effects_page_is_reopened`,
    /// `tests::stopping_keeps_the_restarting_services_notice`).
    pub fn stop(&mut self) {
        if !self.restarting_services {
            self.problem = None;
        }
        self.drop_pipeline();
    }

    pub fn drop_pipeline(&mut self) {
        self.attempt_started = None;
        self.playing = false;
        self.release_pipeline();
        self.has_frames = false;
        self.discard_buffered_frame();
    }

    fn release_pipeline(&mut self) {
        if let Some(running) = self.pipeline.take() {
            self.releasing = Some(running.worker.thread);
        }
    }

    /// Drop the pipeline and give its thread a moment to finish, so quitting
    /// doesn't tear GStreamer down under it.
    pub fn shut_down(&mut self) {
        self.drop_pipeline();
        let deadline = Instant::now() + RELEASE_TIMEOUT;
        while self.releasing.as_ref().is_some_and(|t| !t.is_finished()) && Instant::now() < deadline
        {
            std::thread::sleep(Duration::from_millis(10));
        }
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

    /// Drain a completed background service-restart result regardless of which page is open.
    pub fn poll_restart(&mut self, ctx: &egui::Context, want_live: bool) {
        if let Some(rx) = &self.restart_rx
            && let Ok(result) = rx.try_recv()
        {
            self.restart_rx = None;
            self.restarting_services = false;
            match result {
                Ok(()) if want_live => self.restart_pipeline(ctx),
                Ok(()) => self.problem = None,
                Err(err) => self.show_problem(err),
            }
        }
    }

    /// Poll for new frames, bus errors/EOS, and no-frame timeouts.
    pub fn poll(&mut self, ctx: &egui::Context) {
        // Poll GStreamer bus for errors/EOS without needing a GLib main loop.
        if let Some(running) = &self.pipeline
            && let Some(bus) = running.pipeline.bus()
        {
            while let Some(msg) =
                bus.pop_filtered(&[gst::MessageType::Error, gst::MessageType::Eos])
            {
                match msg.view() {
                    gst::MessageView::Error(err) => {
                        let text = err.error().to_string();
                        self.drop_pipeline();
                        let friendly = if text.contains("target not found") {
                            "Virtual camera not found in PipeWire. Restart camera services."
                                .to_string()
                        } else {
                            format!("Preview error: {text}")
                        };
                        self.show_problem(friendly);
                        break;
                    }
                    gst::MessageView::Eos(_) => {
                        self.drop_pipeline();
                        self.show_problem("No video from virtual camera");
                        break;
                    }
                    _ => {}
                }
            }
        }

        // After the bus, whose error says more about the same failure.
        if let Some(running) = &self.pipeline
            && let Ok(err) = running.worker.failure.try_recv()
        {
            self.drop_pipeline();
            self.show_problem(format!("Could not start preview: {err}"));
        }

        // Swap out the latest RGBA buffer under the lock, then convert outside it.
        let mut frame_dims = None;
        if let Ok(mut slot) = self.slot.lock()
            && slot.seq != self.last_seq
            && slot.width > 0
            && slot.height > 0
            && slot.rgba.len() == slot.width * slot.height * 4
        {
            self.last_seq = slot.seq;
            std::mem::swap(&mut self.scratch_rgba, &mut slot.rgba);
            frame_dims = Some([slot.width, slot.height]);
        }

        if let Some(dims) = frame_dims {
            let image = egui::ColorImage::from_rgba_unmultiplied(dims, &self.scratch_rgba);
            self.has_frames = true;
            self.last_frame = Some(Instant::now());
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

        if self.stalled(Instant::now()) {
            self.restart_pipeline(ctx);
        } else if self.has_frames {
            ctx.request_repaint_after(FRAME_STALL);
        }

        if let Some(started) = self.attempt_started {
            if !self.has_frames && started.elapsed() >= NO_FRAMES_TIMEOUT {
                self.show_problem("No video from virtual camera");
            } else if !self.has_frames {
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        }
    }

    /// Live, but the frames stopped: the daemon went away, and `pipewiresrc`
    /// waits for its node without an error (`stream_properties`).
    fn stalled(&self, now: Instant) -> bool {
        self.has_frames
            && self
                .last_frame
                .is_some_and(|at| now.saturating_duration_since(at) >= FRAME_STALL)
    }

    /// `pipewiresrc target-object=vinoopeneffects ! videoconvert ! video/x-raw,format=RGBA ! appsink`
    fn build_pipeline(&self, ctx: &egui::Context) -> Result<gst::Pipeline, anyhow::Error> {
        let src = gst::ElementFactory::make("pipewiresrc")
            .property("target-object", VCAM_NODE_NAME)
            .property("stream-properties", stream_properties())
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
                    if width == 0 || height == 0 {
                        return Ok(gst::FlowSuccess::Ok);
                    }
                    let row_bytes = width.checked_mul(4).ok_or(gst::FlowError::Error)?;
                    let raw_stride = frame.plane_stride()[0];
                    if raw_stride < row_bytes as i32 {
                        return Err(gst::FlowError::Error);
                    }
                    let stride = raw_stride as usize;
                    let data = frame.plane_data(0).map_err(|_| gst::FlowError::Error)?;
                    let needed = (height - 1)
                        .checked_mul(stride)
                        .and_then(|n| n.checked_add(row_bytes))
                        .ok_or(gst::FlowError::Error)?;
                    if data.len() < needed {
                        return Err(gst::FlowError::Error);
                    }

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

    /// "Try again" and "Restart camera services", centred: side by side, or
    /// stacked where the preview is too narrow for both.
    fn notice_buttons(&mut self, ui: &mut Ui) {
        const RETRY: &str = "Try again";
        const RESTART: &str = "Restart camera services";
        let enabled = !self.restarting_services;
        let (mut retry, mut restart) = (false, false);
        let mut buttons = |ui: &mut Ui| {
            ui.spacing_mut().item_spacing = Vec2::splat(NOTICE_BUTTON_GAP);
            let hint = "Reconnect to the virtual camera";
            retry = pill_button(ui, RETRY, None, false, enabled, hint).clicked();
            let hint = "Restarts WirePlumber and the camera service. Other apps may briefly lose camera or audio.";
            restart = pill_button(ui, RESTART, None, false, enabled, hint).clicked();
        };
        let width =
            pill_button_width(ui, RETRY) + NOTICE_BUTTON_GAP + pill_button_width(ui, RESTART);
        if width <= ui.available_width() {
            ui.allocate_ui_with_layout(
                vec2(width, PILL_BUTTON_HEIGHT),
                Layout::left_to_right(Align::Center),
                buttons,
            );
        } else {
            buttons(ui);
        }
        if retry {
            self.restart_pipeline(ui.ctx());
        }
        if restart {
            self.restart_services(ui.ctx());
        }
    }

    /// Paint the preview canvas and its floating overlay controls into `rect`.
    pub fn show(&mut self, ui: &mut Ui, rect: Rect, state: &mut AppState, cmd_tx: &CmdTx) {
        let radius = CornerRadius::from(theme::shape::MEDIUM);
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, radius, PREVIEW_BG);

        if self.has_frames
            && let Some(tex) = &self.texture
        {
            let uv = cover_uv_rect(tex.resolution(), rect);
            painter.add(
                egui::epaint::RectShape::filled(rect, radius, Color32::WHITE)
                    .with_texture(tex.id(), uv),
            );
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

        let pad = 12.0;
        let inner = rect.shrink(pad);
        let compact = is_compact_preview(rect.width());

        let top_rect = Rect::from_min_max(
            inner.min,
            pos2(inner.max.x, (inner.min.y + 34.0).min(inner.max.y)),
        );
        let bottom_rect = Rect::from_min_max(
            pos2(inner.min.x, (inner.max.y - 34.0).max(inner.min.y)),
            inner.max,
        );

        // Centered status or problem notice strictly between the top and bottom overlay bars.
        let middle_top = (top_rect.bottom() + 6.0).min(bottom_rect.top());
        let middle_bottom = (bottom_rect.top() - 6.0).max(middle_top);
        let middle_rect = Rect::from_min_max(
            pos2((inner.min.x + 12.0).min(inner.max.x), middle_top),
            pos2((inner.max.x - 12.0).max(inner.min.x), middle_bottom),
        );

        if let Some(problem) = self.problem.clone() {
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(middle_rect)
                    .layout(Layout::top_down(Align::Center)),
            );
            child.add_space(((middle_rect.height() - 72.0) / 2.0).max(0.0));
            let lbl = child.add(
                egui::Label::new(
                    RichText::new(&problem)
                        .size(13.5)
                        .color(PREVIEW_STATUS_TEXT),
                )
                .wrap(),
            );
            a11y::live(&lbl);
            child.add_space(10.0);
            self.notice_buttons(&mut child);
        } else if !self.has_frames {
            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(middle_rect)
                    .layout(Layout::centered_and_justified(egui::Direction::LeftToRight)),
            );
            child.horizontal(|ui| {
                let text = "Connecting…";
                let galley = ui.painter().layout_no_wrap(
                    text.to_string(),
                    FontId::new(13.5, theme::medium()),
                    PREVIEW_STATUS_TEXT,
                );
                let content_w = 18.0 + 6.0 + galley.size().x;
                let left_pad = ((ui.available_width() - content_w) * 0.5).max(0.0);
                ui.add_space(left_pad);
                widgets::spinner(ui);
                ui.add_space(6.0);
                let lbl = ui.label(RichText::new(text).size(13.5).color(PREVIEW_STATUS_TEXT));
                a11y::live(&lbl);
            });
        }

        // Top row: camera picker (left) + live pill (right).
        let mut top_ui = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(top_rect)
                .layout(Layout::left_to_right(Align::Center)),
        );
        camera_picker(&mut top_ui, state, cmd_tx, rect.width());
        top_ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if self.has_frames {
                let text = if compact {
                    "Live"
                } else {
                    "Virtual camera live"
                };
                live_pill(ui, text, p.on);
            }
        });

        // Bottom row: Hold to compare (left) + virtual camera node pill (right).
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
            && bottom_ui.input(|i| {
                i.focused && (i.key_down(egui::Key::Space) || i.key_down(egui::Key::Enter))
            });
        let pointer_held = compare_resp.is_pointer_button_down_on();
        let want_compare = compare_enabled && (pointer_held || key_held);
        if want_compare && !state.comparing {
            state.start_compare(cmd_tx);
        } else if !want_compare && state.comparing {
            state.end_compare(cmd_tx);
        }

        if !compact {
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

/// Without these WirePlumber links a preview whose node is missing to the
/// default source, the real webcam: raw video under a "live" pill, and a
/// camera too busy for the daemon to open. Lingering, the stream waits for the
/// node instead, and links again after the daemon restarts
/// (pinned by `tests::the_preview_never_falls_back_to_the_real_camera`).
fn stream_properties() -> gst::Structure {
    gst::Structure::builder("props")
        .field("node.dont-fallback", true)
        .field("node.linger", true)
        .build()
}

/// Below this preview canvas width, shorten the live pill and hide the node pill
/// so top and bottom overlay bars never collide.
pub(crate) fn is_compact_preview(preview_width: f32) -> bool {
    preview_width < 420.0
}

pub(crate) fn camera_picker_width(preview_width: f32) -> f32 {
    (preview_width * 0.52).clamp(110.0, 210.0)
}

fn camera_picker(ui: &mut Ui, state: &mut AppState, cmd_tx: &CmdTx, preview_width: f32) {
    let selected_label = state
        .cameras
        .iter()
        .find(|c| c.id == state.active_camera)
        .or_else(|| state.cameras.first())
        .map(|c| c.name.clone())
        .unwrap_or_else(|| "No cameras found".into());
    let width = camera_picker_width(preview_width);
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
        resp.response
            .ctx
            .accesskit_node_builder(resp.response.id, |node| {
                node.set_label("Camera");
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
        let radius = CornerRadius::from(theme::shape::full(rect.height()));
        painter.rect_filled(rect, radius, rgba_color(PILL_BG));
        painter.rect_stroke(
            rect,
            radius,
            Stroke::new(1.0, rgba_color(PILL_BORDER)),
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
        let radius = CornerRadius::from(theme::shape::full(rect.height()));
        painter.rect_filled(rect, radius, rgba_color(PILL_BG));
        painter.rect_stroke(
            rect,
            radius,
            Stroke::new(1.0, rgba_color(PILL_BORDER)),
            StrokeKind::Inside,
        );
        painter.galley(
            pos2(rect.left() + 10.0, rect.center().y - galley.size().y / 2.0),
            galley,
            PILL_TEXT,
        );
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, name));
    resp.on_hover_text("Select this camera in Zoom, OBS, or your browser");
}

/// An icon-less [`pill_button`]'s width.
fn pill_button_width(ui: &Ui, label: &str) -> f32 {
    let font = FontId::new(12.5, theme::medium());
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font, PILL_TEXT);
    galley.size().x + 22.0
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
    let size = vec2(galley.size().x + icon_w + 22.0, PILL_BUTTON_HEIGHT);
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
        let radius = CornerRadius::from(theme::shape::full(rect.height()));
        painter.rect_filled(rect, radius, bg);
        let stroke = if resp.has_focus() {
            Stroke::new(2.0, theme::palette(ui.ctx()).accent)
        } else {
            Stroke::new(1.0, rgba_color(PILL_BORDER))
        };
        painter.rect_stroke(rect, radius, stroke, StrokeKind::Inside);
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
    fn the_preview_never_falls_back_to_the_real_camera() {
        gst::init().unwrap();
        let props = stream_properties();
        assert_eq!(props.get::<bool>("node.dont-fallback"), Ok(true));
        assert_eq!(props.get::<bool>("node.linger"), Ok(true));
    }

    #[test]
    fn a_start_that_blocks_never_holds_up_the_ui() {
        let (node_appears, node) = mpsc::channel::<()>();
        let (stopped_tx, stopped) = mpsc::channel();
        let worker = Worker::spawn(
            move || {
                let _ = node.recv();
                Err("target not found".into())
            },
            move || stopped_tx.send(()).unwrap(),
        );
        assert!(worker.failure.try_recv().is_err());

        node_appears.send(()).unwrap();
        assert_eq!(worker.failure.recv().unwrap(), "target not found");
        assert!(stopped.try_recv().is_err());

        drop(worker);
        stopped.recv_timeout(Duration::from_secs(10)).unwrap();
    }

    #[test]
    fn stopping_keeps_the_restarting_services_notice() {
        let mut player = PreviewPlayer::new(false);
        player.restarting_services = true;
        player.problem = Some("Restarting camera services…".into());
        player.stop();
        assert!(player.problem.is_some());
    }

    #[test]
    fn a_live_preview_stalls_once_frames_stop() {
        let mut player = PreviewPlayer::new(false);
        let now = Instant::now();
        assert!(!player.stalled(now));
        player.has_frames = true;
        player.last_frame = Some(now);
        assert!(!player.stalled(now + FRAME_STALL - Duration::from_millis(1)));
        assert!(player.stalled(now + FRAME_STALL));
    }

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

    #[test]
    fn stop_clears_running_state_and_discards_buffered_frames() {
        let mut player = PreviewPlayer::new(false);
        player.playing = true;
        player.has_frames = true;
        {
            let mut slot = player.slot.lock().unwrap();
            slot.width = 4;
            slot.height = 4;
            slot.rgba = vec![255; 4 * 4 * 4];
            slot.seq = 7;
        }
        assert!(player.is_running());

        player.stop();
        assert!(!player.is_running());
        assert!(!player.has_frames);
        assert_eq!(player.last_seq, 7);
    }

    #[test]
    fn compact_preview_and_camera_picker_width_prevent_overlay_collision() {
        assert!(is_compact_preview(260.0));
        assert!(is_compact_preview(419.0));
        assert!(!is_compact_preview(420.0));
        assert_eq!(camera_picker_width(200.0), 110.0);
        assert_eq!(camera_picker_width(300.0), 156.0);
        assert_eq!(camera_picker_width(600.0), 210.0);
    }
}
