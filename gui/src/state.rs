//! Pure UI state model for the VinoUI frontend: daemon state mirroring,
//! slider trailing debounce / echo holdoff, and formatting helpers.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use shared::dbus::{
    EFFECT_IDS, VariantMap, i32_value, str_value, u32_value, value_as_bool, value_as_i32,
    value_as_str_array, value_as_string, value_as_u32,
};
use vino_ui::Tone;

use crate::config::GuiConfig;
use crate::constants::{
    BG_BLUR, BG_IMAGE_PRESETS, BG_PRESETS, BG_REPLACE, BLUR_LEVELS, FRAMING_LEVELS, FRAMING_MODES,
};
use crate::dbus_client::{CameraInfo, CmdTx, GuiCommand, UiUpdate};
use crate::models::{self, UserPaths};

/// Trailing debounce for slider/color drags: one `SetParam` per pause, since each
/// makes the daemon save, reapply the pipeline and broadcast.
pub const SLIDER_DEBOUNCE: Duration = Duration::from_millis(120);
/// How long after the last move daemon echoes are ignored, so a stale echo
/// can't snap a slider or color picker back mid-drag.
pub const SLIDER_ECHO_HOLDOFF: Duration = Duration::from_millis(1000);

#[derive(Debug, Clone)]
pub struct CenterStageState {
    pub enabled: bool,
    pub zoom: String,
    pub mode: String,
    pub expanded: bool,
}

impl Default for CenterStageState {
    fn default() -> Self {
        Self {
            enabled: false,
            zoom: "normal".into(),
            mode: "single".into(),
            expanded: false,
        }
    }
}

impl CenterStageState {
    pub fn apply(&mut self, params: &VariantMap) {
        if let Some(on) = params.get("enabled").and_then(value_as_bool) {
            self.enabled = on;
        }
        if let Some(zoom) = params.get("zoom").and_then(value_as_string) {
            self.zoom = zoom;
        }
        if let Some(mode) = params.get("mode").and_then(value_as_string) {
            self.mode = mode;
        }
    }

    pub fn summary(&self) -> String {
        if !self.enabled {
            return "Off".into();
        }
        let zoom = label_for(FRAMING_LEVELS, &self.zoom);
        let mode = label_for(FRAMING_MODES, &self.mode);
        format!("{zoom} zoom · {}", mode.to_lowercase())
    }
}

#[derive(Debug, Clone)]
pub struct BackgroundState {
    pub blur_enabled: bool,
    pub bg_enabled: bool,
    pub mode: String,
    pub blur_strength: u32,
    pub background: String,
    pub custom_color: [u8; 3],
    pub custom_hex: String,
    pub custom_hsv: [f32; 3],
    pub custom_color_open: bool,
    pub preset_images: Vec<(&'static str, PathBuf)>,
    pub expanded: bool,
    pending_color: Option<(String, Instant)>,
    last_color_input: Option<Instant>,
}

impl Default for BackgroundState {
    fn default() -> Self {
        let rgb = [0x1e, 0x1e, 0x2e];
        Self {
            blur_enabled: false,
            bg_enabled: false,
            mode: BG_BLUR.into(),
            blur_strength: 66,
            background: String::new(),
            custom_color: rgb,
            custom_hex: rgb_to_hex(rgb),
            custom_hsv: rgb_to_hsv(rgb),
            custom_color_open: false,
            preset_images: Vec::new(),
            expanded: true,
            pending_color: None,
            last_color_input: None,
        }
    }
}

impl BackgroundState {
    pub fn is_on(&self) -> bool {
        self.blur_enabled || self.bg_enabled
    }

    pub fn set_custom_rgb(&mut self, rgb: [u8; 3]) {
        self.custom_color = rgb;
        self.custom_hex = rgb_to_hex(rgb);
        let [h, s, v] = rgb_to_hsv(rgb);
        // Keep the existing hue when picking greyscale so the hue bar doesn't jump to red.
        self.custom_hsv = [if s > 0.0 { h } else { self.custom_hsv[0] }, s, v];
    }

    pub fn current_mode(&self) -> &'static str {
        if self.bg_enabled {
            BG_REPLACE
        } else if self.blur_enabled {
            BG_BLUR
        } else if self.mode == BG_REPLACE {
            BG_REPLACE
        } else {
            BG_BLUR
        }
    }

    fn color_holdoff_active(&self, now: Instant) -> bool {
        self.last_color_input
            .is_some_and(|at| now.saturating_duration_since(at) < SLIDER_ECHO_HOLDOFF)
    }

    pub fn queue_custom_color(&mut self, hex: String, now: Instant) {
        self.last_color_input = Some(now);
        self.pending_color = Some((hex, now));
    }

    pub fn clear_pending_color(&mut self) {
        self.pending_color = None;
    }

    pub fn has_pending(&self) -> bool {
        self.pending_color.is_some()
    }

    /// Flush a debounced custom color drag once the quiet window has elapsed.
    pub fn flush(&mut self, now: Instant, cmd_tx: &CmdTx) {
        let ready = self
            .pending_color
            .as_ref()
            .is_some_and(|(_, at)| now.saturating_duration_since(*at) >= SLIDER_DEBOUNCE);
        if ready && let Some((hex, _)) = self.pending_color.take() {
            let _ = cmd_tx.send(GuiCommand::SetParam {
                id: "bg_replace".into(),
                key: "background".into(),
                value: str_value(&hex),
            });
            let _ = cmd_tx.send(GuiCommand::SetEnabled {
                id: "bg_replace".into(),
                on: true,
            });
            let _ = cmd_tx.send(GuiCommand::SetEnabled {
                id: "portrait_blur".into(),
                on: false,
            });
        }
    }

    pub fn apply(&mut self, id: &str, params: &VariantMap, now: Instant) {
        match id {
            "portrait_blur" => {
                if let Some(on) = params.get("enabled").and_then(value_as_bool) {
                    self.blur_enabled = on;
                }
                if let Some(strength) = params.get("strength").and_then(value_as_u32) {
                    self.blur_strength = nearest_blur_level(strength);
                }
            }
            "bg_replace" => {
                if let Some(on) = params.get("enabled").and_then(value_as_bool) {
                    self.bg_enabled = on;
                }
                if let Some(bg) = params.get("background").and_then(value_as_string)
                    && !self.color_holdoff_active(now)
                {
                    if let Some(rgb) = parse_hex_color(&bg) {
                        self.set_custom_rgb(rgb);
                    }
                    self.background = bg;
                }
            }
            _ => {}
        }
        self.mode = self.current_mode().into();
    }

    /// Display name of the current replacement background, or empty if none.
    pub fn bg_display_name(&self) -> String {
        let bg = self.background.as_str();
        if bg.starts_with('#') {
            if let Some((label, _)) = BG_PRESETS.iter().find(|(_, h)| h.eq_ignore_ascii_case(bg)) {
                (*label).into()
            } else if is_valid_hex_color(bg) {
                "Custom color".into()
            } else {
                String::new()
            }
        } else if !bg.is_empty() {
            if let Some((label, _)) = self
                .preset_images
                .iter()
                .find(|(_, path)| path.to_str() == Some(bg))
            {
                (*label).into()
            } else {
                std::path::Path::new(bg)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| bg.to_string())
            }
        } else {
            String::new()
        }
    }

    /// Custom (non-preset) image file name and full path, if one is active.
    pub fn custom_image(&self) -> Option<(String, &str)> {
        let bg = self.background.as_str();
        if bg.is_empty() || bg.starts_with('#') {
            return None;
        }
        if self
            .preset_images
            .iter()
            .any(|(_, path)| path.to_str() == Some(bg))
        {
            return None;
        }
        let name = std::path::Path::new(bg)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| bg.to_string());
        Some((name, bg))
    }

    pub fn summary(&self) -> String {
        if !self.is_on() {
            return "Off".into();
        }
        if self.current_mode() == BG_REPLACE {
            let name = self.bg_display_name();
            if name.is_empty() {
                "Replace".into()
            } else {
                format!("Replace · {name}")
            }
        } else {
            let label = BLUR_LEVELS
                .iter()
                .find(|(v, _)| *v == self.blur_strength)
                .map_or("Medium", |(_, label)| *label);
            format!("Blur · {label}")
        }
    }
}

#[derive(Debug, Clone)]
pub enum PendingParam {
    U32(u32),
    I32(i32),
}

#[derive(Debug, Clone)]
struct PendingSlider {
    value: PendingParam,
    changed_at: Instant,
}

#[derive(Debug, Clone)]
pub struct StudioLightState {
    pub enabled: bool,
    pub intensity: u32,
    pub brightness: i32,
    pub contrast: u32,
    pub auto_light: bool,
    pub auto_strength: u32,
    pub bg_brightness: i32,
    pub expanded: bool,
    pending: HashMap<&'static str, PendingSlider>,
    last_input: HashMap<&'static str, Instant>,
}

impl Default for StudioLightState {
    fn default() -> Self {
        Self {
            enabled: false,
            intensity: 50,
            brightness: 0,
            contrast: 50,
            auto_light: false,
            auto_strength: 50,
            bg_brightness: 0,
            expanded: false,
            pending: HashMap::new(),
            last_input: HashMap::new(),
        }
    }
}

impl StudioLightState {
    fn holdoff_active(&self, key: &'static str, now: Instant) -> bool {
        self.last_input
            .get(key)
            .is_some_and(|at| now.saturating_duration_since(*at) < SLIDER_ECHO_HOLDOFF)
    }

    pub fn queue_u32(&mut self, key: &'static str, value: u32, now: Instant) {
        self.last_input.insert(key, now);
        self.pending.insert(
            key,
            PendingSlider {
                value: PendingParam::U32(value),
                changed_at: now,
            },
        );
    }

    pub fn queue_i32(&mut self, key: &'static str, value: i32, now: Instant) {
        self.last_input.insert(key, now);
        self.pending.insert(
            key,
            PendingSlider {
                value: PendingParam::I32(value),
                changed_at: now,
            },
        );
    }

    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Flush any debounced slider values whose quiet window has elapsed.
    pub fn flush(&mut self, now: Instant, cmd_tx: &CmdTx) {
        let ready: Vec<&'static str> = self
            .pending
            .iter()
            .filter(|(_, p)| now.saturating_duration_since(p.changed_at) >= SLIDER_DEBOUNCE)
            .map(|(k, _)| *k)
            .collect();
        for key in ready {
            if let Some(p) = self.pending.remove(key) {
                let value = match p.value {
                    PendingParam::U32(v) => u32_value(v),
                    PendingParam::I32(v) => i32_value(v),
                };
                let _ = cmd_tx.send(GuiCommand::SetParam {
                    id: "studio_light".into(),
                    key: key.into(),
                    value,
                });
            }
        }
    }

    pub fn apply(&mut self, params: &VariantMap, now: Instant) {
        if let Some(on) = params.get("enabled").and_then(value_as_bool) {
            self.enabled = on;
        }
        if let Some(v) = params.get("intensity").and_then(value_as_u32)
            && !self.holdoff_active("intensity", now)
        {
            self.intensity = v;
        }
        if let Some(v) = params.get("brightness").and_then(value_as_i32)
            && !self.holdoff_active("brightness", now)
        {
            self.brightness = v;
        }
        if let Some(v) = params.get("contrast").and_then(value_as_u32)
            && !self.holdoff_active("contrast", now)
        {
            self.contrast = v;
        }
        if let Some(v) = params.get("bg_brightness").and_then(value_as_i32)
            && !self.holdoff_active("bg_brightness", now)
        {
            self.bg_brightness = v;
        }
        if let Some(on) = params.get("auto_light").and_then(value_as_bool) {
            self.auto_light = on;
        }
        if let Some(v) = params.get("auto_strength").and_then(value_as_u32)
            && !self.holdoff_active("auto_strength", now)
        {
            self.auto_strength = v;
        }
    }

    pub fn summary(&self, auto_light_runs: bool) -> &'static str {
        if !self.enabled {
            "Off"
        } else if self.auto_light && auto_light_runs {
            "On · Auto Light"
        } else {
            "On"
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct ReactionsState {
    pub enabled: bool,
    pub expanded: bool,
}

impl ReactionsState {
    pub fn apply(&mut self, params: &VariantMap) {
        if let Some(on) = params.get("enabled").and_then(value_as_bool) {
            self.enabled = on;
        }
    }

    pub fn summary(&self) -> &'static str {
        if self.enabled {
            "Gestures on"
        } else {
            "Gestures off"
        }
    }
}

/// A daemon state the user should act on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusBanner {
    pub title: &'static str,
    /// Whether the banner offers Start; "disconnected" reconnects on its own.
    pub startable: bool,
}

/// The banner for `status`; `None` for the normal states.
pub fn status_banner(status: &str) -> Option<StatusBanner> {
    let (title, startable) = match status {
        "stopped" => ("Virtual camera stopped", true),
        "error" => ("Virtual camera stopped unexpectedly", true),
        "disconnected" => ("Can't reach the camera service", false),
        _ => return None,
    };
    Some(StatusBanner { title, startable })
}

/// Cached on-disk model storage summary for Preferences so rendering does not
/// walk `~/.local/share/vinoopeneffects/models` and `~/.cache/vinoopeneffects`
/// on every frame.
#[derive(Debug, Clone)]
pub struct ModelsDiskInfo {
    pub subtitle: String,
    pub can_delete: bool,
    pub confirm_text: String,
}

impl Default for ModelsDiskInfo {
    fn default() -> Self {
        Self {
            subtitle: empty_models_subtitle(false).to_string(),
            can_delete: false,
            confirm_text: confirm_body(&[], false),
        }
    }
}

impl ModelsDiskInfo {
    /// Scan the user and system model directories once and build display strings.
    pub fn probe() -> Self {
        let paths = UserPaths::current();
        let system = paths
            .as_ref()
            .map(models::system_dirs_with_models)
            .unwrap_or_default();
        let (subtitle, can_delete) = match &paths {
            Some(p) if p.has_models() => (
                format!(
                    "{} in {}",
                    models::format_size(p.size()),
                    models::tilde(&p.models)
                ),
                true,
            ),
            _ => (empty_models_subtitle(!system.is_empty()).to_string(), false),
        };
        let confirm_text = confirm_body(&system, models::upgrade_command().is_some());
        Self {
            subtitle,
            can_delete,
            confirm_text,
        }
    }
}

pub const AUTO_LIGHT_NO_ACCEL: &str = "Requires an Intel NPU or GPU";
pub const AUTO_LIGHT_ON_CPU: &str = "Doesn't run with the processor set to CPU";
pub const AUTO_LIGHT_GPU_MISSING: &str = "The processor is set to GPU, which isn't available";

#[derive(Debug, Clone)]
pub struct AppState {
    pub bypass: bool,
    /// True while "Hold to compare" is pressed; transient bypass echoes must
    /// not flip the master Effects switch.
    pub comparing: bool,
    pub status: String,
    pub models_ready: Option<bool>,
    pub virtual_camera: String,
    pub inference_requested: String,
    pub inference_active: String,
    pub inference_available: Vec<String>,
    pub inference_detail: String,
    pub inference_degraded: bool,
    pub cameras: Vec<CameraInfo>,
    pub active_camera: String,
    pub center_stage: CenterStageState,
    pub background: BackgroundState,
    pub studio_light: StudioLightState,
    pub reactions: ReactionsState,
    pub config: GuiConfig,
    pub start_at_login: bool,
    pub session_autostart_supported: bool,
    pub models_disk: ModelsDiskInfo,
    pub confirm_delete_models: bool,
    pub deleting_models: bool,
    pub delete_error: Option<String>,
    pub toast: Option<(Tone, String)>,
}

impl AppState {
    pub fn new(config: GuiConfig, preset_images: Vec<(&'static str, PathBuf)>) -> Self {
        Self {
            bypass: false,
            comparing: false,
            status: String::new(),
            models_ready: None,
            virtual_camera: "—".into(),
            inference_requested: "auto".into(),
            inference_active: "cpu".into(),
            inference_available: Vec::new(),
            inference_detail: String::new(),
            inference_degraded: false,
            cameras: Vec::new(),
            active_camera: String::new(),
            center_stage: CenterStageState::default(),
            background: BackgroundState {
                preset_images,
                ..BackgroundState::default()
            },
            studio_light: StudioLightState::default(),
            reactions: ReactionsState::default(),
            config,
            start_at_login: false,
            session_autostart_supported: true,
            models_disk: ModelsDiskInfo::default(),
            confirm_delete_models: false,
            deleting_models: false,
            delete_error: None,
            toast: None,
        }
    }

    /// Why Auto light can't run with the current processor choice, if it can't:
    /// it runs on an NPU or GPU, never the CPU.
    pub fn auto_light_blocker(&self) -> Option<&'static str> {
        let has = |device: &str| self.inference_available.iter().any(|s| s == device);
        if !has("npu") && !has("gpu") {
            return Some(AUTO_LIGHT_NO_ACCEL);
        }
        match self.inference_requested.as_str() {
            "cpu" => Some(AUTO_LIGHT_ON_CPU),
            "gpu" if !has("gpu") => Some(AUTO_LIGHT_GPU_MISSING),
            _ => None,
        }
    }

    pub fn inference_status_text(&self) -> String {
        let active = match self.inference_active.as_str() {
            "npu" => "Using NPU",
            "gpu" => "Using GPU",
            "mixed" => "Using more than one processor",
            _ => "Using CPU",
        };
        if !self.inference_detail.is_empty() {
            format!("{active}: {}", self.inference_detail)
        } else {
            active.into()
        }
    }

    pub fn inference_banner_text(&self) -> Option<String> {
        if !self.inference_degraded {
            return None;
        }
        let reason = if self.inference_detail.is_empty() {
            "the NPU is unavailable"
        } else {
            self.inference_detail.as_str()
        };
        let target = match self.inference_active.as_str() {
            "gpu" => "GPU",
            _ => "CPU",
        };
        Some(format!("Running effects on {target}: {reason}"))
    }

    pub fn show_toast(&mut self, tone: Tone, msg: impl Into<String>) {
        self.toast = Some((tone, msg.into()));
    }

    pub fn start_compare(&mut self, cmd_tx: &CmdTx) {
        if self.bypass || self.comparing {
            return;
        }
        self.comparing = true;
        let _ = cmd_tx.send(GuiCommand::SetBypass { on: true });
    }

    pub fn end_compare(&mut self, cmd_tx: &CmdTx) {
        if !self.comparing {
            return;
        }
        self.comparing = false;
        let _ = cmd_tx.send(GuiCommand::SetBypass { on: false });
    }

    pub fn apply_update(&mut self, update: UiUpdate, now: Instant) {
        match update {
            UiUpdate::AllState(state) => {
                for id in EFFECT_IDS {
                    let params = extract_effect_params(&state, id);
                    self.apply_effect(id, &params, now);
                }
                if let Some(on) = state.get("bypass").and_then(value_as_bool)
                    && !self.comparing
                {
                    self.bypass = on;
                }
            }
            UiUpdate::EffectChanged { id, params } => self.apply_effect(&id, &params, now),
            UiUpdate::Bypass(on) => {
                if !self.comparing {
                    self.bypass = on;
                }
            }
            UiUpdate::Status(status) => self.status = status,
            UiUpdate::InferenceChanged { active, detail } => {
                self.inference_active = active;
                self.inference_detail = detail;
            }
            UiUpdate::Capabilities(caps) => self.apply_capabilities(&caps),
            UiUpdate::Cameras { cameras, active } => {
                self.cameras = cameras;
                self.active_camera = active;
            }
            UiUpdate::Disconnected => self.status = "disconnected".into(),
            UiUpdate::DaemonQuit => {}
        }
    }

    fn apply_effect(&mut self, id: &str, params: &VariantMap, now: Instant) {
        match id {
            "center_stage" => self.center_stage.apply(params),
            "portrait_blur" | "bg_replace" => self.background.apply(id, params, now),
            "studio_light" => self.studio_light.apply(params, now),
            "reactions" => self.reactions.apply(params),
            _ => {}
        }
    }

    fn apply_capabilities(&mut self, caps: &VariantMap) {
        self.models_ready = Some(
            caps.get("models_ready")
                .and_then(value_as_bool)
                .unwrap_or(false),
        );
        self.virtual_camera = caps
            .get("virtual_camera")
            .and_then(value_as_string)
            .unwrap_or_else(|| "—".into());
        if let Some(req) = caps.get("inference_requested").and_then(value_as_string) {
            self.inference_requested = req;
        }
        self.inference_active = caps
            .get("inference_active")
            .and_then(value_as_string)
            .unwrap_or_else(|| "cpu".into());
        self.inference_available = caps
            .get("inference_available")
            .and_then(value_as_str_array)
            .unwrap_or_default();
        self.inference_detail = caps
            .get("inference_detail")
            .and_then(value_as_string)
            .unwrap_or_default();
        self.inference_degraded = caps
            .get("inference_degraded")
            .and_then(value_as_bool)
            .unwrap_or(false);
    }
}

/// `id`'s params from `GetAllState()`, unprefixed like an `EffectChanged` payload.
fn extract_effect_params(state: &VariantMap, id: &str) -> VariantMap {
    let prefix = format!("{id}.");
    state
        .iter()
        .filter_map(|(k, v)| {
            k.strip_prefix(prefix.as_str())
                .and_then(|key| v.try_clone().ok().map(|v| (key.to_string(), v)))
        })
        .collect()
}

/// Display label for a stored option value (first option if unknown).
pub fn label_for(options: &[(&str, &'static str)], value: &str) -> &'static str {
    options
        .iter()
        .find(|(name, _)| *name == value)
        .or(options.first())
        .map(|(_, label)| *label)
        .unwrap_or_default()
}

/// Nearest blur-level bucket for a raw strength value.
pub fn nearest_blur_level(strength: u32) -> u32 {
    BLUR_LEVELS
        .iter()
        .min_by_key(|(level, _)| (*level as i64 - strength as i64).abs())
        .map(|(level, _)| *level)
        .unwrap_or(66)
}

pub fn is_valid_hex_color(hex: &str) -> bool {
    hex.strip_prefix('#')
        .is_some_and(|rest| rest.len() == 6 && rest.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub fn parse_hex_color(hex: &str) -> Option<[u8; 3]> {
    let rest = hex.strip_prefix('#')?;
    if rest.len() != 6 || !rest.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&rest[0..2], 16).ok()?;
    let g = u8::from_str_radix(&rest[2..4], 16).ok()?;
    let b = u8::from_str_radix(&rest[4..6], 16).ok()?;
    Some([r, g, b])
}

pub fn rgb_to_hex(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

/// Convert sRGB `[0..=255; 3]` to HSV `[h, s, v]` each in `0.0..=1.0`.
pub fn rgb_to_hsv(rgb: [u8; 3]) -> [f32; 3] {
    let r = f32::from(rgb[0]) / 255.0;
    let g = f32::from(rgb[1]) / 255.0;
    let b = f32::from(rgb[2]) / 255.0;
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let h = if delta <= 1e-6 {
        0.0
    } else if (max - r).abs() <= 1e-6 {
        ((g - b) / delta).rem_euclid(6.0) / 6.0
    } else if (max - g).abs() <= 1e-6 {
        ((b - r) / delta + 2.0) / 6.0
    } else {
        ((r - g) / delta + 4.0) / 6.0
    };
    let s = if max <= 1e-6 { 0.0 } else { delta / max };
    [h, s, max]
}

/// Convert HSV `[h, s, v]` (each `0.0..=1.0`) to sRGB `[0..=255; 3]`.
pub fn hsv_to_rgb([h, s, v]: [f32; 3]) -> [u8; 3] {
    let h = h.rem_euclid(1.0) * 6.0;
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match h.floor() as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let to_u8 = |ch: f32| ((ch + m).clamp(0.0, 1.0) * 255.0).round() as u8;
    [to_u8(r), to_u8(g), to_u8(b)]
}

/// Write the bundled preset background images to the user's data dir (if not
/// already present) and return their paths: the daemon loads backgrounds from disk.
pub fn ensure_preset_images() -> Vec<(&'static str, PathBuf)> {
    let Some(base_dir) = dirs::data_dir().or_else(dirs::runtime_dir) else {
        return Vec::new();
    };
    let dir = base_dir.join("vinoopeneffects/backgrounds");
    let _ = std::fs::create_dir_all(&dir);
    BG_IMAGE_PRESETS
        .iter()
        .map(|preset| {
            let path = dir.join(preset.file);
            if !path.exists() {
                let _ = std::fs::write(&path, preset.bytes);
            }
            (preset.label, path)
        })
        .collect()
}

pub fn empty_models_subtitle(has_system_models: bool) -> &'static str {
    if has_system_models {
        "No user models downloaded. System models aren't affected."
    } else {
        "No downloaded models"
    }
}

/// What Delete does, in the inline confirmation row.
pub fn confirm_body(system: &[PathBuf], upgrade: bool) -> String {
    let effect = if system.is_empty() {
        let fetch = if upgrade {
            "run vinoopeneffects-upgrade"
        } else {
            "run scripts/fetch-models.sh from your checkout"
        };
        format!("AI effects will stop working until you download the models again ({fetch}).")
    } else {
        let dirs: Vec<String> = system.iter().map(|d| d.display().to_string()).collect();
        format!(
            "System models in {} will still be used.",
            dirs.join(" and ")
        )
    };
    format!("{effect} The camera will briefly pause; your backgrounds and settings are kept.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use shared::dbus::{bool_value, str_value};

    #[test]
    fn nearest_blur_level_rounds_to_bucket() {
        assert_eq!(nearest_blur_level(0), 33);
        assert_eq!(nearest_blur_level(50), 66);
        assert_eq!(nearest_blur_level(66), 66);
        assert_eq!(nearest_blur_level(90), 100);
        assert_eq!(nearest_blur_level(500), 100);
    }

    #[test]
    fn hex_color_validation_and_round_trip() {
        assert!(is_valid_hex_color("#ff0080"));
        assert!(is_valid_hex_color("#FF0080"));
        assert!(!is_valid_hex_color("ff0080"));
        assert!(!is_valid_hex_color("#ff00"));
        assert!(!is_valid_hex_color("#fff; } * { color: red"));
        assert_eq!(parse_hex_color("#1e1e2e"), Some([0x1e, 0x1e, 0x2e]));
        assert_eq!(rgb_to_hex([0xff, 0x00, 0x80]), "#ff0080");
    }

    #[test]
    fn status_banner_covers_actionable_states_only() {
        assert!(status_banner("running").is_none());
        assert!(status_banner("starting").is_none());
        assert_eq!(
            status_banner("stopped"),
            Some(StatusBanner {
                title: "Virtual camera stopped",
                startable: true,
            })
        );
        assert_eq!(
            status_banner("error"),
            Some(StatusBanner {
                title: "Virtual camera stopped unexpectedly",
                startable: true,
            })
        );
        assert_eq!(
            status_banner("disconnected"),
            Some(StatusBanner {
                title: "Can't reach the camera service",
                startable: false,
            })
        );
    }

    #[test]
    fn compare_ignores_transient_bypass_echoes() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut state = AppState::new(GuiConfig::default(), Vec::new());
        let now = Instant::now();
        state.start_compare(&tx);
        assert!(state.comparing);
        assert!(!state.bypass);
        assert!(matches!(
            rx.try_recv(),
            Ok(GuiCommand::SetBypass { on: true })
        ));

        // Echo arrives while comparing: must not flip bypass.
        state.apply_update(UiUpdate::Bypass(true), now);
        assert!(!state.bypass);

        state.end_compare(&tx);
        assert!(!state.comparing);
        assert!(matches!(
            rx.try_recv(),
            Ok(GuiCommand::SetBypass { on: false })
        ));
    }

    #[test]
    fn slider_debounce_and_echo_holdoff() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut sl = StudioLightState::default();
        let t0 = Instant::now();
        sl.intensity = 75;
        sl.queue_u32("intensity", 75, t0);

        // Before debounce window: nothing sent.
        sl.flush(t0 + Duration::from_millis(50), &tx);
        assert!(rx.try_recv().is_err());

        // Stale echo during holdoff: ignored.
        let stale: VariantMap = [("intensity".into(), u32_value(20))].into();
        sl.apply(&stale, t0 + Duration::from_millis(200));
        assert_eq!(sl.intensity, 75);

        // After debounce window: flushed once.
        sl.flush(t0 + SLIDER_DEBOUNCE, &tx);
        assert!(matches!(
            rx.try_recv(),
            Ok(GuiCommand::SetParam { id, key, .. }) if id == "studio_light" && key == "intensity"
        ));

        // After holdoff expires: daemon echo is accepted.
        sl.apply(&stale, t0 + SLIDER_ECHO_HOLDOFF + Duration::from_millis(1));
        assert_eq!(sl.intensity, 20);
    }

    #[test]
    fn confirm_body_mentions_upgrade_or_checkout_or_system_models() {
        let release = confirm_body(&[], true);
        assert!(release.contains("vinoopeneffects-upgrade"));
        assert!(release.contains("stop working"));
        assert!(release.contains("backgrounds and settings are kept"));
        let checkout = confirm_body(&[], false);
        assert!(checkout.contains("scripts/fetch-models.sh"));
        let sys = confirm_body(
            &[PathBuf::from("/usr/local/share/vinoopeneffects/models")],
            true,
        );
        assert!(sys.contains("/usr/local/share/vinoopeneffects/models will still be used"));
        assert!(!sys.contains("stop working"));
    }

    #[test]
    fn empty_subtitle_mentions_system_models_only_when_present() {
        assert_eq!(empty_models_subtitle(false), "No downloaded models");
        assert!(empty_models_subtitle(true).contains("System models"));
    }

    #[test]
    fn background_summary_tracks_blur_and_replace() {
        let mut bg = BackgroundState::default();
        let now = Instant::now();
        assert_eq!(bg.summary(), "Off");

        let blur_on: VariantMap = [
            ("enabled".into(), bool_value(true)),
            ("strength".into(), u32_value(100)),
        ]
        .into();
        bg.apply("portrait_blur", &blur_on, now);
        assert_eq!(bg.summary(), "Blur · High");

        // Preset hex lookup must be case-insensitive.
        let replace_on: VariantMap = [
            ("enabled".into(), bool_value(true)),
            ("background".into(), str_value("#1E1E2E")),
        ]
        .into();
        bg.apply("bg_replace", &replace_on, now);
        assert_eq!(bg.summary(), "Replace · Charcoal");
    }

    #[test]
    fn custom_color_debounce_and_echo_holdoff() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut bg = BackgroundState::default();
        let t0 = Instant::now();
        bg.background = "#123456".into();
        bg.queue_custom_color("#123456".into(), t0);

        // Before debounce window: nothing sent.
        bg.flush(t0 + Duration::from_millis(50), &tx);
        assert!(rx.try_recv().is_err());

        // Stale echo during holdoff: ignored.
        let stale: VariantMap = [("background".into(), str_value("#000000"))].into();
        bg.apply("bg_replace", &stale, t0 + Duration::from_millis(200));
        assert_eq!(bg.background, "#123456");

        // After debounce window: flushed once.
        bg.flush(t0 + SLIDER_DEBOUNCE, &tx);
        assert!(matches!(
            rx.try_recv(),
            Ok(GuiCommand::SetParam { id, key, .. }) if id == "bg_replace" && key == "background"
        ));

        // After holdoff expires: daemon echo is accepted.
        bg.apply(
            "bg_replace",
            &stale,
            t0 + SLIDER_ECHO_HOLDOFF + Duration::from_millis(1),
        );
        assert_eq!(bg.background, "#000000");
    }

    #[test]
    fn hsv_round_trips_across_primaries_and_neutrals() {
        for rgb in [
            [0, 0, 0],
            [255, 255, 255],
            [255, 0, 0],
            [0, 255, 0],
            [0, 0, 255],
            [0x1e, 0x1e, 0x2e],
            [0x1b, 0x3a, 0x5b],
            [0x3b, 0x2e, 0x4a],
        ] {
            let back = hsv_to_rgb(rgb_to_hsv(rgb));
            for i in 0..3 {
                assert!(rgb[i].abs_diff(back[i]) <= 1, "rgb {rgb:?} -> {back:?}");
            }
        }
    }

    #[test]
    fn inference_status_text_covers_npu_gpu_and_cpu() {
        let mut state = AppState::new(GuiConfig::default(), Vec::new());
        state.inference_active = "npu".into();
        assert_eq!(state.inference_status_text(), "Using NPU");
        state.inference_active = "gpu".into();
        assert_eq!(state.inference_status_text(), "Using GPU");
        state.inference_active = "cpu".into();
        assert_eq!(state.inference_status_text(), "Using CPU");
        state.inference_active = "gpu".into();
        state.inference_detail = "NPU unavailable".into();
        assert_eq!(state.inference_status_text(), "Using GPU: NPU unavailable");
    }

    #[test]
    fn auto_light_needs_an_accelerator_the_processor_choice_can_reach() {
        let blocker = |requested: &str, available: &[&str]| {
            let mut state = AppState::new(GuiConfig::default(), Vec::new());
            state.inference_requested = requested.into();
            state.inference_available = available.iter().map(|s| s.to_string()).collect();
            state.auto_light_blocker()
        };
        assert_eq!(blocker("auto", &["cpu"]), Some(AUTO_LIGHT_NO_ACCEL));
        assert_eq!(blocker("auto", &["gpu", "cpu"]), None);
        assert_eq!(blocker("auto", &["npu", "cpu"]), None);
        assert_eq!(blocker("npu", &["gpu", "cpu"]), None);
        assert_eq!(
            blocker("gpu", &["npu", "cpu"]),
            Some(AUTO_LIGHT_GPU_MISSING)
        );
        assert_eq!(
            blocker("cpu", &["npu", "gpu", "cpu"]),
            Some(AUTO_LIGHT_ON_CPU)
        );
    }

    #[test]
    fn studio_light_summary_names_auto_light_only_when_it_runs() {
        let light = StudioLightState {
            enabled: true,
            auto_light: true,
            ..StudioLightState::default()
        };
        assert_eq!(light.summary(true), "On · Auto Light");
        assert_eq!(light.summary(false), "On");
    }
}
