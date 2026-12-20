//! Main VinoUI window: responsive sidebar/tabs shell, live camera preview +
//! effect controls, Preferences, and shared About + Updates page.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use vino_ui::eframe::{
    self,
    egui::{
        self, Align, Layout, RichText, TextureHandle, TextureOptions, Ui, ViewportCommand, vec2,
    },
};
use vino_ui::{
    App, Button, ChipKind, Icon, Row, Tone, a11y, about, family, input, logo, theme, update,
    widgets, window,
};

use crate::config::GuiConfig;
use crate::constants::{BG_IMAGE_PRESETS, REACTION_BUTTONS};
use crate::dbus_client::{CmdTx, GuiCommand, UiUpdate};
use crate::models::{self, UserPaths};
use crate::pages::{background, center_stage, preferences, reactions, studio_light};
use crate::portal;
use crate::preview::PreviewPlayer;
use crate::state::{AppState, ensure_preset_images, status_banner};

/// Minimum content width for placing preview and controls side by side.
const SIDE_BY_SIDE_FROM: f32 = 680.0;
/// Width of the controls column beside the preview in the wide layout.
const CONTROLS_WIDTH: f32 = 380.0;
/// Preview height when stacked above the controls on narrow windows.
const NARROW_PREVIEW_HEIGHT: f32 = 224.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Effects,
    Preferences,
    About,
}

impl Page {
    pub const ALL: [Page; 3] = [Page::Effects, Page::Preferences, Page::About];

    pub fn title(self) -> &'static str {
        match self {
            Page::Effects => "Effects",
            Page::Preferences => "Preferences",
            Page::About => about::TITLE,
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Page::Effects => Icon::Camera,
            Page::Preferences => Icon::Settings,
            Page::About => Icon::Info,
        }
    }
}

pub struct VinoOpenEffectsApp {
    pub page: Page,
    pub state: AppState,
    pub preview: PreviewPlayer,
    cmd_tx: CmdTx,
    update_rx: mpsc::Receiver<UiUpdate>,
    image_pick_rx: Option<mpsc::Receiver<Result<Option<PathBuf>, String>>>,
    delete_rx: Option<mpsc::Receiver<Result<(), String>>>,
    updater: update::Updater,
    preset_textures: HashMap<&'static str, TextureHandle>,
    emoji_textures: HashMap<&'static str, TextureHandle>,
    textures_loaded: bool,
    app_title_bar: bool,
    focused: bool,
    kde_header: Option<theme::KdeHeader>,
    text_scale: f32,
    quitting: bool,
    last_saved_size: Option<[f32; 2]>,
}

fn build_updater() -> update::Updater {
    let updater = update::Updater::new(App::OpenEffects, shared::version::VERSION);
    match models::upgrade_command() {
        Some(path) => updater.with_command([path.to_string_lossy().into_owned()]),
        None => updater,
    }
}

impl VinoOpenEffectsApp {
    pub fn new(
        ctx: &egui::Context,
        cmd_tx: CmdTx,
        update_rx: mpsc::Receiver<UiUpdate>,
        config: GuiConfig,
        app_title_bar: bool,
    ) -> Self {
        let mut state = AppState::new(config, ensure_preset_images());
        state.start_at_login = shared::systemd::is_enabled();
        state.session_autostart_supported = shared::systemd::session_target_active() != Some(false);

        let mut app = Self {
            page: Page::Effects,
            state,
            preview: PreviewPlayer::new(true),
            cmd_tx,
            update_rx,
            image_pick_rx: None,
            delete_rx: None,
            updater: build_updater(),
            preset_textures: HashMap::new(),
            emoji_textures: HashMap::new(),
            textures_loaded: false,
            app_title_bar,
            focused: false,
            kde_header: theme::kde_header(),
            text_scale: 1.0,
            quitting: false,
            last_saved_size: None,
        };
        app.follow_text_scale(ctx);
        app
    }

    /// Headless constructor for `egui_kittest` tests: no GStreamer, no systemd,
    /// no desktop theme polling.
    #[cfg(test)]
    pub fn for_test(cmd_tx: CmdTx, update_rx: mpsc::Receiver<UiUpdate>) -> Self {
        Self {
            page: Page::Effects,
            state: AppState::new(GuiConfig::default(), Vec::new()),
            preview: PreviewPlayer::new(false),
            cmd_tx,
            update_rx,
            image_pick_rx: None,
            delete_rx: None,
            updater: update::Updater::new(App::OpenEffects, shared::version::VERSION),
            preset_textures: HashMap::new(),
            emoji_textures: HashMap::new(),
            textures_loaded: false,
            app_title_bar: false,
            focused: true,
            kde_header: None,
            text_scale: 1.0,
            quitting: false,
            last_saved_size: None,
        }
    }

    fn follow_text_scale(&mut self, ctx: &egui::Context) {
        let scale = theme::text_scale();
        if (scale - self.text_scale).abs() > f32::EPSILON {
            self.text_scale = scale;
            ctx.set_zoom_factor(scale);
        }
    }

    fn ensure_textures(&mut self, ctx: &egui::Context) {
        if self.textures_loaded {
            return;
        }
        self.textures_loaded = true;
        for preset in BG_IMAGE_PRESETS {
            if let Ok(img) = image::load_from_memory(preset.bytes) {
                let rgba = img.to_rgba8();
                let color = egui::ColorImage::from_rgba_unmultiplied(
                    [rgba.width() as usize, rgba.height() as usize],
                    rgba.as_raw(),
                );
                let tex = ctx.load_texture(
                    format!("bg-preset-{}", preset.file),
                    color,
                    TextureOptions::LINEAR,
                );
                self.preset_textures.insert(preset.label, tex);
            }
        }
        for reaction in REACTION_BUTTONS {
            if let Ok(img) = image::load_from_memory(reaction.png) {
                let rgba = img.to_rgba8();
                let color = egui::ColorImage::from_rgba_unmultiplied(
                    [rgba.width() as usize, rgba.height() as usize],
                    rgba.as_raw(),
                );
                let tex = ctx.load_texture(
                    format!("emoji-{}", reaction.id),
                    color,
                    TextureOptions::LINEAR,
                );
                self.emoji_textures.insert(reaction.id, tex);
            }
        }
    }

    fn drain_channels(&mut self, ctx: &egui::Context, now: Instant) {
        while let Ok(update) = self.update_rx.try_recv() {
            if matches!(update, UiUpdate::DaemonQuit) {
                self.preview.drop_pipeline();
                self.quitting = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
                continue;
            }
            self.state.apply_update(update, now);
        }

        if let Some(rx) = &self.image_pick_rx
            && let Ok(res) = rx.try_recv()
        {
            self.image_pick_rx = None;
            match res {
                Ok(Some(path)) => {
                    let s = path.to_string_lossy().into_owned();
                    self.state.background.background = s.clone();
                    self.state.background.bg_enabled = true;
                    self.state.background.blur_enabled = false;
                    background::set_background(&self.cmd_tx, &s);
                }
                Ok(None) => {}
                Err(err) => {
                    tracing::warn!(%err, "background image picker failed");
                    self.state.show_toast(err, now);
                }
            }
        }

        if let Some(rx) = &self.delete_rx
            && let Ok(res) = rx.try_recv()
        {
            self.delete_rx = None;
            self.state.deleting_models = false;
            self.state.confirm_delete_models = false;
            match res {
                Ok(()) => self.state.show_toast("Models deleted", now),
                Err(why) => self.state.delete_error = Some(why),
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let (open_prefs, close_win) = ctx.input(|i| {
            let ctrl = i.modifiers.command;
            (
                ctrl && i.key_pressed(egui::Key::Comma),
                ctrl && (i.key_pressed(egui::Key::W) || i.key_pressed(egui::Key::Q)),
            )
        });
        if open_prefs {
            self.page = Page::Preferences;
        }
        if close_win {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    fn handle_close_request(&mut self, ctx: &egui::Context) {
        let close_requested = ctx.input(|i| i.viewport().close_requested());
        if !close_requested || self.quitting {
            return;
        }
        let keep_running =
            self.state.config.keep_running_in_background || self.state.start_at_login;
        if keep_running {
            self.preview.drop_pipeline();
            return;
        }
        self.quitting = true;
        ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        let _ = self.cmd_tx.send(GuiCommand::QuitDaemon);
    }

    fn sync_preview_lifecycle(&mut self, ctx: &egui::Context) {
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        let want_live = self.page == Page::Effects && !minimized && !self.quitting;
        if want_live {
            if !self.preview.is_running()
                && self.preview.problem.is_none()
                && !self.preview.restarting_services
            {
                self.preview.start(ctx);
            }
            self.preview.poll(ctx);
        } else if self.preview.is_running() {
            self.preview.stop();
        }
    }

    fn status_chip(&self, ui: &mut Ui) {
        let shown = if self.state.status == "disconnected" {
            widgets::chip(ui, ChipKind::Err, "Disconnected")
        } else if self.state.status == "error" || self.state.status == "stopped" {
            widgets::chip(ui, ChipKind::Warn, "Stopped")
        } else if self.state.bypass {
            widgets::chip(ui, ChipKind::Neutral, "Effects off")
        } else if self.preview.has_frames {
            widgets::chip(ui, ChipKind::Ok, "Live")
        } else {
            widgets::chip(ui, ChipKind::Neutral, "Ready")
        };
        a11y::live(&shown);
    }

    fn draw_master_switch(&mut self, ui: &mut Ui) {
        let mut effects_on = !self.state.bypass;
        let before = effects_on;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            widgets::switch(ui, &mut effects_on, "All effects");
            ui.label(
                RichText::new("Effects")
                    .size(13.5)
                    .family(theme::semibold()),
            );
        });
        if effects_on != before {
            self.state.bypass = !effects_on;
            let _ = self.cmd_tx.send(GuiCommand::SetBypass { on: !effects_on });
        }
    }

    fn draw_banners(&mut self, ui: &mut Ui) {
        if let Some(b) = status_banner(&self.state.status) {
            let tone = if b.startable { Tone::Warn } else { Tone::Error };
            widgets::banner(ui, tone, b.title, |ui| {
                if b.startable && ui.add(Button::primary("Start").small()).clicked() {
                    let _ = self.cmd_tx.send(GuiCommand::Start);
                }
            });
            ui.add_space(10.0);
        }
        if let Some(msg) = self.state.inference_banner_text() {
            widgets::banner(ui, Tone::Warn, &msg, |ui| {
                if ui.add(Button::secondary("Retry NPU").small()).clicked() {
                    let _ = self.cmd_tx.send(GuiCommand::RetryInference);
                }
            });
            ui.add_space(10.0);
        }
    }

    fn draw_effects_cards(&mut self, ui: &mut Ui) {
        let mut pick_image = false;
        let has_npu = self.state.has_npu();
        ui.add_enabled_ui(!self.state.bypass, |ui| {
            center_stage::show(ui, &mut self.state.center_stage, &self.cmd_tx);
            ui.add_space(12.0);
            background::show(
                ui,
                &mut self.state.background,
                &self.cmd_tx,
                &self.preset_textures,
                &mut pick_image,
            );
            ui.add_space(12.0);
            studio_light::show(ui, &mut self.state.studio_light, has_npu, &self.cmd_tx);
            ui.add_space(12.0);
            reactions::show(
                ui,
                &mut self.state.reactions,
                &self.cmd_tx,
                &self.emoji_textures,
            );
        });

        if pick_image && self.image_pick_rx.is_none() {
            let (tx, rx) = mpsc::channel();
            self.image_pick_rx = Some(rx);
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let res =
                    portal::pick_image("Choose Background Image").map_err(|e| format!("{e:#}"));
                let _ = tx.send(res);
                ctx.request_repaint();
            });
        }
    }

    fn draw_effects_page(&mut self, ui: &mut Ui, inset: f32) {
        let avail = ui.available_size();
        let wide_split = avail.x >= SIDE_BY_SIDE_FROM;

        if wide_split {
            let preview_w = (avail.x - CONTROLS_WIDTH - inset - 16.0).max(260.0);
            let preview_h = (avail.y - 20.0).max(240.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 16.0;
                // Left column: banners + live preview canvas.
                ui.allocate_ui_with_layout(
                    vec2(preview_w, preview_h),
                    Layout::top_down(Align::Min),
                    |ui| {
                        self.draw_banners(ui);
                        let rect = ui.available_rect_before_wrap();
                        let frame_rect = egui::Rect::from_min_size(
                            rect.min,
                            vec2(rect.width().max(200.0), rect.height().max(200.0)),
                        );
                        ui.allocate_rect(frame_rect, egui::Sense::hover());
                        self.preview
                            .show(ui, frame_rect, false, &mut self.state, &self.cmd_tx);
                    },
                );

                // Right column: independently scrolling effect cards.
                ui.allocate_ui_with_layout(
                    vec2(CONTROLS_WIDTH + widgets::SCROLL_GAP, preview_h),
                    Layout::top_down(Align::Min),
                    |ui| {
                        widgets::page_scroll(ui, "Effects", CONTROLS_WIDTH, |ui| {
                            self.draw_effects_cards(ui);
                        });
                    },
                );
            });
        } else {
            let max_w = (avail.x - widgets::SCROLL_GAP - widgets::SCROLL_BAR).max(260.0);
            widgets::page_scroll(ui, "Effects", max_w, |ui| {
                self.draw_banners(ui);
                let preview_w = ui.available_width().max(200.0);
                let (frame_rect, _) = ui.allocate_exact_size(
                    vec2(preview_w, NARROW_PREVIEW_HEIGHT),
                    egui::Sense::hover(),
                );
                self.preview
                    .show(ui, frame_rect, true, &mut self.state, &self.cmd_tx);
                ui.add_space(14.0);
                self.draw_effects_cards(ui);
            });
        }
    }

    fn draw_about_page(&mut self, ui: &mut Ui) {
        about::page_with_updates(ui, &mut self.updater);
        ui.add_space(16.0);
        widgets::group_label(ui, "Credits");
        widgets::group(ui, |ui| {
            Row::new("Based on openeffects")
                .help("Original author: Aryan Kushwaha · GPL-3.0-or-later")
                .show(ui, |ui, _| {
                    let resp = ui
                        .add(Button::secondary("Upstream").small())
                        .on_hover_text("https://github.com/funinkina/openeffects");
                    if resp.clicked() {
                        let _ = family::open("https://github.com/funinkina/openeffects");
                    }
                });
        });
    }

    /// Render the full window UI into `ui` (shared between `eframe::App::ui` and tests).
    pub fn draw_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let now = Instant::now();
        self.ensure_textures(&ctx);
        self.drain_channels(&ctx, now);
        self.state.studio_light.flush(now, &self.cmd_tx);
        if self.state.studio_light.has_pending() {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
        self.handle_shortcuts(&ctx);
        self.handle_close_request(&ctx);
        self.sync_preview_lifecycle(&ctx);

        let p = theme::palette(&ctx);
        let win_w = ctx.content_rect().width();
        let use_sidebar = win_w >= widgets::SIDEBAR_FROM;
        let inset = if use_sidebar {
            widgets::page_inset(win_w)
        } else {
            widgets::content_inset(win_w)
        };

        if use_sidebar {
            let sb_w = widgets::sidebar_width(win_w);
            egui::Panel::left("sidebar")
                .resizable(false)
                .show_separator_line(false)
                .exact_size(sb_w)
                .frame(widgets::sidebar_frame(p))
                .show(ui, |ui| {
                    if self.app_title_bar {
                        let brand_rect = egui::Rect::from_min_size(
                            ui.cursor().min,
                            vec2(ui.available_width(), 46.0),
                        );
                        window::drag(ui, brand_rect, "sidebar-brand");
                    }
                    widgets::sidebar_brand(
                        ui,
                        Some(logo::open_effects),
                        "vinoOpenEffects",
                        "Virtual camera",
                    );
                    ui.add_space(16.0);
                    a11y::tab_list(ui, "Pages");
                    for page in Page::ALL {
                        let selected = self.page == page;
                        if widgets::nav_item(
                            ui,
                            page.icon(),
                            page.title(),
                            page.title(),
                            selected,
                            None,
                        )
                        .clicked()
                        {
                            self.page = page;
                        }
                    }
                    widgets::sidebar_foot(ui, |ui| self.status_chip(ui));
                    widgets::panel_rule(ui, widgets::Edge::Left);
                });

            if self.app_title_bar {
                let page_title = self.page.title();
                let show_master = self.page == Page::Effects;
                window::bar(
                    ui,
                    inset,
                    |ui| {
                        widgets::title(ui, page_title);
                    },
                    |ui| {
                        if show_master {
                            self.draw_master_switch(ui);
                        }
                    },
                );
            }
        } else {
            let colors = theme::header(&ctx, self.kde_header.as_ref(), self.focused);
            egui::Panel::top("narrow-header")
                .show_separator_line(false)
                .frame(widgets::header_frame(colors, p))
                .show(ui, |ui| {
                    if self.app_title_bar {
                        let drag_rect = ui.available_rect_before_wrap();
                        window::drag(ui, drag_rect, "narrow-header-drag");
                    }
                    ui.horizontal(|ui| {
                        logo::open_effects(ui, 22.0);
                        ui.add_space(8.0);
                        widgets::window_title(ui, "vinoOpenEffects", colors.text);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if self.app_title_bar {
                                window::controls(ui);
                                ui.add_space(10.0);
                            }
                            if self.page == Page::Effects {
                                self.draw_master_switch(ui);
                            }
                        });
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 18.0;
                        a11y::tab_list(ui, "Pages");
                        for page in Page::ALL {
                            let active = self.page == page;
                            if widgets::tab(ui, page.title(), active, true, colors).clicked() {
                                self.page = page;
                            }
                        }
                    });
                });
        }

        let top_pad: f32 = if use_sidebar && self.app_title_bar {
            8.0
        } else {
            16.0
        };
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(p.bg).inner_margin(egui::Margin {
                left: inset.round() as i8,
                right: 0,
                top: top_pad.round() as i8,
                bottom: 0,
            }))
            .show(ui, |ui| {
                if use_sidebar && !self.app_title_bar {
                    ui.horizontal(|ui| {
                        widgets::title(ui, self.page.title());
                        if self.page == Page::Effects {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add_space(widgets::SCROLL_GAP);
                                self.draw_master_switch(ui);
                            });
                        }
                    });
                    ui.add_space(12.0);
                }

                match self.page {
                    Page::Effects => self.draw_effects_page(ui, inset),
                    Page::Preferences => {
                        let actions =
                            widgets::page_scroll(ui, "Preferences", widgets::WIDE_MAX, |ui| {
                                preferences::show(ui, &mut self.state, &self.cmd_tx)
                            });
                        if actions.start_delete_models && self.delete_rx.is_none() {
                            if let Some(paths) = UserPaths::current() {
                                self.state.deleting_models = true;
                                let (tx, rx) = mpsc::channel();
                                self.delete_rx = Some(rx);
                                let ctx = ui.ctx().clone();
                                std::thread::spawn(move || {
                                    let res = models::delete(&paths);
                                    let _ = tx.send(res);
                                    ctx.request_repaint();
                                });
                            }
                        }
                    }
                    Page::About => {
                        widgets::page_scroll(ui, about::TITLE, widgets::CONTENT_MAX, |ui| {
                            self.draw_about_page(ui);
                        });
                    }
                }
            });

        if let Some(msg) = self.state.active_toast(now).map(str::to_owned) {
            if widgets::toast(&ctx, Tone::Info, &msg) {
                self.state.toast = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(250));
            }
        }

        if self.app_title_bar {
            window::edges(ui);
        }
    }
}

impl eframe::App for VinoOpenEffectsApp {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        input::faster_touchpad(raw);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        let now_focused = ctx.input(|i| i.focused);
        if now_focused && !self.focused {
            theme::follow_desktop(&ctx);
            self.kde_header = theme::kde_header();
            self.follow_text_scale(&ctx);
        }
        self.focused = now_focused;

        // Track window size for persistence on exit.
        let rect = ctx.content_rect();
        if rect.width() >= 340.0 && rect.height() >= 320.0 {
            self.last_saved_size = Some([rect.width(), rect.height()]);
        }

        self.draw_ui(ui);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.preview.drop_pipeline();
        if let Some([w, h]) = self.last_saved_size {
            self.state.config.window_width = Some(w);
            self.state.config.window_height = Some(h);
            self.state.config.save();
        }
    }
}
