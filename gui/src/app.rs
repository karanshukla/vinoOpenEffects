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
    App, Button, ChipKind, Row, Tone, a11y, about, family, input, logo, theme, update, widgets,
    window,
};

use crate::config::GuiConfig;
use crate::constants::{BG_IMAGE_PRESETS, REACTION_BUTTONS};
use crate::dbus_client::{CmdTx, GuiCommand, UiUpdate};
use crate::models::{self, UserPaths};
use crate::pages::{background, center_stage, preferences, reactions, studio_light};
use crate::portal;
use crate::preview::PreviewPlayer;
use crate::state::{AppState, ModelsDiskInfo, ensure_preset_images, status_banner};

pub const MIN_WINDOW_SIZE: [f32; 2] = [340.0, 320.0];
/// From this window width the header is one row: name, tabs, status, switch.
const ONE_ROW_HEADER_FROM: f32 = 860.0;
/// The Effects page's margin, and the gap between preview and controls.
const EFFECTS_GAP: f32 = 12.0;
/// Between two effect groups.
const CARD_GAP: f32 = 4.0;
/// Minimum content width for placing preview and controls side by side; under
/// it a stacked preview is the bigger one.
const SIDE_BY_SIDE_FROM: f32 = 860.0;
/// Width of the controls column beside the preview in the wide layout.
const CONTROLS_WIDTH: f32 = 364.0;
/// A stacked preview's least height, and the most of the page it takes.
const STACKED_PREVIEW_MIN_HEIGHT: f32 = 224.0;
const STACKED_PREVIEW_MAX_SHARE: f32 = 0.6;
/// Safety deadline for waiting on the daemon's `Quit` reply before closing anyway.
const QUIT_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Effects,
    Preferences,
    Appearance,
    About,
}

impl Page {
    pub const ALL: [Page; 4] = [
        Page::Effects,
        Page::Preferences,
        Page::Appearance,
        Page::About,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Page::Effects => "Effects",
            Page::Preferences => "Preferences",
            Page::Appearance => "Appearance",
            Page::About => about::TITLE,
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
    pub(crate) app_title_bar: bool,
    focused: bool,
    kde_header: Option<theme::KdeHeader>,
    text_scale: Option<f32>,
    quitting: bool,
    quitting_since: Option<Instant>,
    last_saved_size: Option<[f32; 2]>,
    last_page: Option<Page>,
    /// False in headless tests so tests never probe systemd or user model dirs.
    probe_host: bool,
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
        state.models_disk = ModelsDiskInfo::probe();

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
            // Startup already synced theme/text scale, so don't re-query the desktop on frame 1.
            focused: true,
            kde_header: theme::kde_header(),
            text_scale: None,
            quitting: false,
            quitting_since: None,
            last_saved_size: None,
            last_page: None,
            probe_host: true,
        };
        app.follow_text_scale(ctx, theme::desktop_text_scale());
        app
    }

    /// Headless constructor for `egui_kittest` tests: no GStreamer, no systemd,
    /// no desktop theme polling, no filesystem scanning.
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
            text_scale: None,
            quitting: false,
            quitting_since: None,
            last_saved_size: None,
            last_page: None,
            probe_host: false,
        }
    }

    fn follow_text_scale(&mut self, ctx: &egui::Context, scale: Option<f32>) {
        if scale != self.text_scale {
            self.text_scale = scale;
            ctx.set_zoom_factor(scale.unwrap_or(1.0));
        }
    }

    fn refresh_preferences_state(&mut self) {
        if !self.probe_host {
            return;
        }
        self.state.start_at_login = shared::systemd::is_enabled();
        self.state.models_disk = ModelsDiskInfo::probe();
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
                self.quitting_since = None;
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
                    self.state.background.clear_pending_color();
                    self.state.background.background = s.clone();
                    self.state.background.bg_enabled = true;
                    self.state.background.blur_enabled = false;
                    background::set_background(&self.cmd_tx, &s);
                }
                Ok(None) => {}
                Err(err) => {
                    tracing::warn!(%err, "background image picker failed");
                    self.state.show_toast(Tone::Error, err);
                }
            }
        }

        if let Some(rx) = &self.delete_rx
            && let Ok(res) = rx.try_recv()
        {
            self.delete_rx = None;
            self.state.deleting_models = false;
            self.state.confirm_delete_models = false;
            self.refresh_preferences_state();
            match res {
                Ok(()) => self.state.show_toast(Tone::Info, "Models deleted"),
                Err(why) => self.state.delete_error = Some(why),
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let (target_page, close_win) = ctx.input(|i| {
            let ctrl = i.modifiers.command && !i.modifiers.shift && !i.modifiers.alt;
            let page = if !ctrl {
                None
            } else if i.key_pressed(egui::Key::Num1) {
                Some(Page::Effects)
            } else if i.key_pressed(egui::Key::Num2) || i.key_pressed(egui::Key::Comma) {
                Some(Page::Preferences)
            } else if i.key_pressed(egui::Key::Num3) {
                Some(Page::Appearance)
            } else if i.key_pressed(egui::Key::Num4) {
                Some(Page::About)
            } else {
                None
            };
            (
                page,
                ctrl && (i.key_pressed(egui::Key::W) || i.key_pressed(egui::Key::Q)),
            )
        });
        if let Some(page) = target_page {
            self.page = page;
        }
        if close_win {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    fn handle_close_request(&mut self, ctx: &egui::Context, now: Instant) {
        if let Some(since) = self.quitting_since {
            if now.saturating_duration_since(since) >= QUIT_TIMEOUT {
                self.quitting_since = None;
                self.preview.drop_pipeline();
                ctx.send_viewport_cmd(ViewportCommand::Close);
                return;
            }
            ctx.request_repaint_after(Duration::from_millis(200));
        }

        let close_requested = ctx.input(|i| i.viewport().close_requested());
        if !close_requested {
            return;
        }

        if self.state.comparing {
            self.state.end_compare(&self.cmd_tx);
        }

        if self.quitting {
            self.preview.drop_pipeline();
            return;
        }

        let keep_running = self.state.config.keep_running_in_background
            || self.state.start_at_login
            || self.state.status == "disconnected";
        self.preview.drop_pipeline();
        // Set either way, or the rest of this frame starts the preview again.
        self.quitting = true;
        if keep_running {
            return;
        }

        self.quitting_since = Some(now);
        ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        let _ = self.cmd_tx.send(GuiCommand::QuitDaemon);
    }

    fn sync_preview_lifecycle(&mut self, ctx: &egui::Context) {
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        let want_live = self.page == Page::Effects && !minimized && !self.quitting;
        self.preview.poll_restart(ctx, want_live);
        if want_live {
            if !self.preview.is_running()
                && self.preview.problem.is_none()
                && !self.preview.restarting_services
            {
                self.preview.start(ctx);
            }
            self.preview.poll(ctx);
        } else {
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

    /// Draw the master Effects switch directly into a `Layout::right_to_left`
    /// container so it stays right-aligned and takes only its natural width.
    fn draw_master_switch_rtl(&mut self, ui: &mut Ui, text_color: egui::Color32) {
        let mut effects_on = !self.state.bypass;
        let before = effects_on;
        ui.add(
            egui::Label::new(
                RichText::new("Effects")
                    .size(13.5)
                    .family(theme::semibold())
                    .color(text_color),
            )
            .selectable(false),
        );
        ui.add_space(8.0);
        widgets::switch(ui, &mut effects_on, "All effects");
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
            ui.add_space(8.0);
        }
        if let Some(msg) = self.state.inference_banner_text() {
            widgets::banner(ui, Tone::Warn, &msg, |ui| {
                if ui.add(Button::secondary("Retry NPU").small()).clicked() {
                    let _ = self.cmd_tx.send(GuiCommand::RetryInference);
                }
            });
            ui.add_space(8.0);
        }
    }

    fn draw_effects_cards(&mut self, ui: &mut Ui) {
        let mut pick_image = false;
        let auto_light_blocker = self.state.auto_light_blocker();
        ui.add_enabled_ui(!self.state.bypass, |ui| {
            center_stage::show(ui, &mut self.state.center_stage, &self.cmd_tx);
            ui.add_space(CARD_GAP);
            background::show(
                ui,
                &mut self.state.background,
                &self.cmd_tx,
                &self.preset_textures,
                &mut pick_image,
            );
            ui.add_space(CARD_GAP);
            studio_light::show(
                ui,
                &mut self.state.studio_light,
                auto_light_blocker,
                &self.cmd_tx,
            );
            ui.add_space(CARD_GAP);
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

    fn draw_effects_page(&mut self, ui: &mut Ui) {
        let avail = ui.available_size();
        let wide_split = avail.x >= SIDE_BY_SIDE_FROM;

        if wide_split {
            let controls_col_w = CONTROLS_WIDTH + widgets::SCROLL_GAP + widgets::SCROLL_BAR;
            let preview_w = (avail.x - controls_col_w - EFFECTS_GAP).max(200.0);
            let col_h = avail.y.max(120.0);
            let preview_col_h = (avail.y - EFFECTS_GAP).max(120.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = EFFECTS_GAP;
                // Left column: banners + live preview canvas.
                ui.allocate_ui_with_layout(
                    vec2(preview_w, preview_col_h),
                    Layout::top_down(Align::Min),
                    |ui| {
                        self.draw_banners(ui);
                        let rect = ui.available_rect_before_wrap();
                        let frame_rect = egui::Rect::from_min_size(
                            rect.min,
                            vec2(rect.width().max(120.0), rect.height().max(120.0)),
                        );
                        ui.allocate_rect(frame_rect, egui::Sense::hover());
                        self.preview
                            .show(ui, frame_rect, &mut self.state, &self.cmd_tx);
                    },
                );

                // Right column: independently scrolling effect cards with the scrollbar at the edge.
                ui.allocate_ui_with_layout(
                    vec2(controls_col_w, col_h),
                    Layout::top_down(Align::Min),
                    |ui| {
                        widgets::page_scroll(ui, "Effects", CONTROLS_WIDTH, |ui| {
                            self.draw_effects_cards(ui);
                        });
                    },
                );
            });
        } else {
            widgets::page_scroll(ui, "Effects", f32::INFINITY, |ui| {
                self.draw_banners(ui);
                let preview_w = ui.available_width().max(200.0);
                let (frame_rect, _) = ui.allocate_exact_size(
                    vec2(preview_w, stacked_preview_height(preview_w, avail.y)),
                    egui::Sense::hover(),
                );
                self.preview
                    .show(ui, frame_rect, &mut self.state, &self.cmd_tx);
                ui.add_space(EFFECTS_GAP);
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

    /// Tabs at every width instead of a sidebar, whose 200 points the preview
    /// needs more (checked by
    /// `ui_tests::the_preview_gets_most_of_the_default_window`).
    fn draw_header(&mut self, ui: &mut Ui, one_row: bool) {
        let ctx = ui.ctx().clone();
        let colors = theme::header(&ctx, self.kde_header.as_ref(), self.focused);
        let frame =
            widgets::header_frame(colors, theme::palette(&ctx)).inner_margin(egui::Margin {
                left: EFFECTS_GAP as i8,
                right: window::BAR_GAP as i8,
                top: window::BAR_GAP as i8,
                bottom: 0,
            });
        egui::Panel::top("header")
            .show_separator_line(false)
            .frame(frame)
            .show(ui, |ui| {
                if self.app_title_bar {
                    window::drag(ui, ui.clip_rect(), "header-drag");
                }
                ui.style_mut().interaction.selectable_labels = false;
                ui.horizontal(|ui| {
                    logo::open_effects(ui, 22.0);
                    ui.add_space(6.0);
                    widgets::window_title(ui, "vinoOpenEffects", colors.text);
                    if one_row {
                        ui.add_space(16.0);
                        self.draw_tabs(ui, colors);
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if self.app_title_bar {
                            ui.allocate_ui_with_layout(
                                vec2(window::controls_width(), window::BUTTON),
                                Layout::right_to_left(Align::Center),
                                window::controls,
                            );
                            ui.add_space(12.0);
                        }
                        if one_row {
                            if self.page == Page::Effects {
                                self.draw_master_switch_rtl(ui, colors.text);
                                ui.add_space(12.0);
                            }
                            self.status_chip(ui);
                        }
                    });
                });
                if !one_row {
                    ui.horizontal_wrapped(|ui| self.draw_tabs(ui, colors));
                }
            });
    }

    fn draw_tabs(&mut self, ui: &mut Ui, colors: theme::Header) {
        ui.spacing_mut().item_spacing = vec2(18.0, 0.0);
        a11y::tab_list(ui, "Pages");
        for page in Page::ALL {
            let title = match (page, self.updater.available()) {
                (Page::About, Some(tag)) => format!("{} ({tag})", page.title()),
                _ => page.title().to_owned(),
            };
            if widgets::tab(ui, &title, self.page == page, true, colors).clicked() {
                self.page = page;
            }
        }
    }

    /// Render the full window UI into `ui` (shared between `eframe::App::ui` and tests).
    pub fn draw_ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        ctx.accesskit_node_builder(egui::accesskit_root_id(), |node| {
            node.set_label("vinoOpenEffects");
        });
        let now = Instant::now();
        self.ensure_textures(&ctx);
        self.drain_channels(&ctx, now);
        self.state.studio_light.flush(now, &self.cmd_tx);
        self.state.background.flush(now, &self.cmd_tx);
        if self.state.studio_light.has_pending() || self.state.background.has_pending() {
            ctx.request_repaint_after(Duration::from_millis(60));
        }
        self.handle_shortcuts(&ctx);
        if self.page != Page::Effects && self.state.comparing {
            self.state.end_compare(&self.cmd_tx);
        }
        if self.last_page != Some(self.page) {
            if self.page == Page::Preferences {
                self.refresh_preferences_state();
            }
            self.last_page = Some(self.page);
        }
        about::remind(
            &ctx,
            &mut self.updater,
            self.state.config.update_reminders,
            self.state.config.auto_update,
        );
        self.handle_close_request(&ctx, now);
        self.sync_preview_lifecycle(&ctx);

        let p = theme::palette(&ctx);
        let win_w = ctx.content_rect().width();
        let one_row = win_w >= ONE_ROW_HEADER_FROM;
        let inset = match self.page {
            Page::Effects => EFFECTS_GAP,
            _ => widgets::content_inset(win_w),
        };
        self.draw_header(ui, one_row);

        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(p.bg).inner_margin(egui::Margin {
                left: inset.round() as i8,
                right: 0,
                top: EFFECTS_GAP as i8,
                bottom: 0,
            }))
            .show(ui, |ui| {
                if !one_row {
                    ui.horizontal(|ui| {
                        self.status_chip(ui);
                        if self.page == Page::Effects {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                ui.add_space(widgets::SCROLL_GAP + widgets::SCROLL_BAR);
                                self.draw_master_switch_rtl(ui, p.text);
                            });
                        }
                    });
                    ui.add_space(8.0);
                }

                match self.page {
                    Page::Effects => self.draw_effects_page(ui),
                    Page::Preferences => {
                        let actions =
                            widgets::page_scroll(ui, "Preferences", widgets::WIDE_MAX, |ui| {
                                preferences::show(ui, &mut self.state, &self.cmd_tx, &self.updater)
                            });
                        if actions.start_delete_models
                            && self.delete_rx.is_none()
                            && let Some(paths) = UserPaths::current()
                        {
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
                    Page::Appearance => {
                        widgets::page_scroll(ui, "Appearance", widgets::CONTENT_MAX, |ui| {
                            let mut mode = theme::ThemeMode::parse(&self.state.config.theme);
                            if window::appearance_group(
                                ui,
                                &mut mode,
                                &mut self.state.config.system_title_bar,
                                &mut self.app_title_bar,
                                &mut self.state.config.system_colors,
                            ) {
                                self.state.config.theme = mode.as_str().into();
                                self.state.config.save();
                            }
                        });
                    }
                    Page::About => {
                        widgets::page_scroll(ui, about::TITLE, widgets::CONTENT_MAX, |ui| {
                            self.draw_about_page(ui);
                        });
                    }
                }
            });

        if let Some((tone, msg)) = self.state.toast.clone()
            && widgets::toast(&ctx, tone, &msg)
        {
            self.state.toast = None;
        }

        if self.app_title_bar {
            window::edges(ui);
        }
    }
}

/// 16:9 across the page, within the stacked preview's bounds.
fn stacked_preview_height(width: f32, page_height: f32) -> f32 {
    (width * 9.0 / 16.0)
        .min(page_height * STACKED_PREVIEW_MAX_SHARE)
        .max(STACKED_PREVIEW_MIN_HEIGHT)
}

/// The window size to reopen at, or `None` for one too small to be real. The
/// window is created before the text scale is applied, so the size is saved
/// without it (pinned by `tests::the_saved_size_does_not_shrink_with_text_scale`).
fn size_to_save(content: egui::Vec2, zoom: f32) -> Option<[f32; 2]> {
    let size = content * zoom;
    (size.x >= MIN_WINDOW_SIZE[0] && size.y >= MIN_WINDOW_SIZE[1]).then_some([size.x, size.y])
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
            self.follow_text_scale(&ctx, theme::desktop_text_scale());
            if self.page == Page::Preferences {
                self.refresh_preferences_state();
            }
        } else if !now_focused && self.focused && self.state.comparing {
            self.state.end_compare(&self.cmd_tx);
        }
        self.focused = now_focused;

        // Track window size for persistence on exit.
        if !window::maximised(ui)
            && let Some(size) = size_to_save(ctx.content_rect().size(), ctx.zoom_factor())
        {
            self.last_saved_size = Some(size);
        }

        self.draw_ui(ui);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if self.state.comparing {
            self.state.end_compare(&self.cmd_tx);
        }
        self.preview.shut_down();
        if let Some([w, h]) = self.last_saved_size {
            self.state.config.window_width = Some(w);
            self.state.config.window_height = Some(h);
            self.state.config.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_saved_size_does_not_shrink_with_text_scale() {
        assert_eq!(size_to_save(vec2(960.0, 680.0), 1.0), Some([960.0, 680.0]));
        assert_eq!(size_to_save(vec2(480.0, 340.0), 2.0), Some([960.0, 680.0]));
    }

    #[test]
    fn a_window_too_small_to_be_real_is_not_saved() {
        assert_eq!(size_to_save(vec2(1.0, 1.0), 1.0), None);
    }

    #[test]
    fn a_stacked_preview_is_16_by_9_until_it_would_crowd_out_the_controls() {
        assert_eq!(stacked_preview_height(640.0, 1000.0), 360.0);
        assert_eq!(stacked_preview_height(800.0, 600.0), 360.0);
        assert_eq!(
            stacked_preview_height(320.0, 300.0),
            STACKED_PREVIEW_MIN_HEIGHT
        );
    }
}
