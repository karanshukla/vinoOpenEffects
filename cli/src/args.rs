use clap::{Parser, Subcommand, ValueEnum};

#[derive(Debug, Parser)]
#[command(
    name = "vinoopeneffects-ctl",
    about = "Control the vinoOpenEffects daemon",
    long_about = "Control the vinoOpenEffects daemon over D-Bus.\n\n\
        Run an effect subcommand with no flags to print its state, or pass flags\n\
        to change settings. Use `set` for raw key/value updates.",
    version = shared::version::VERSION
)]
pub(crate) struct Cli {
    #[command(subcommand)]
    pub(crate) command: Command,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Show daemon status and capabilities.
    Status {
        /// Output JSON.
        #[arg(long)]
        json: bool,
        /// Print one-word status (for Waybar).
        #[arg(long)]
        short: bool,
    },
    /// Check daemon, NPU, models, cameras, and GUI dependencies.
    Doctor {
        /// Output JSON.
        #[arg(long)]
        json: bool,
    },
    /// Advertise the virtual camera (opens physical camera on demand).
    Start,
    /// Stop the pipeline and release the camera.
    Stop,
    /// View or switch inference provider (auto, npu, gpu, cpu).
    Inference {
        /// Provider (auto, npu, gpu, cpu); omit to show current status.
        provider: Option<String>,
        /// Clear recorded NPU failures and reload models.
        #[arg(long, conflicts_with = "provider")]
        retry: bool,
        /// Output JSON.
        #[arg(long)]
        json: bool,
    },

    /// List all effects and their state.
    Effects,

    /// Enable an effect.
    Enable {
        #[arg(value_enum)]
        effect: EffectArg,
    },
    /// Disable an effect.
    Disable {
        #[arg(value_enum)]
        effect: EffectArg,
    },
    /// Toggle an effect on or off.
    Toggle {
        #[arg(value_enum)]
        effect: EffectArg,
    },

    /// Center Stage: auto crop and zoom.
    CenterStage(CenterStageArgs),

    /// Portrait Blur: blur the background.
    PortraitBlur {
        #[command(flatten)]
        toggle: EnableFlags,
        /// Blur strength (0-100).
        #[arg(long, value_parser = clap::value_parser!(u8).range(0..=100))]
        strength: Option<u8>,
    },

    /// Background: replace the background with a color or image.
    Background {
        /// `none` to clear and disable, `#RRGGBB`, or an image path; omit to print current.
        value: Option<String>,
        /// Disable without clearing the stored background.
        #[arg(long)]
        off: bool,
    },

    /// Studio Light: brighten and add contrast to your face.
    StudioLight(StudioLightArgs),

    /// Reactions: toggle gesture-triggered emoji overlays.
    Reactions {
        #[command(flatten)]
        toggle: EnableFlags,
    },
    /// Trigger a one-shot emoji burst.
    React {
        #[arg(value_enum)]
        reaction: Reaction,
    },

    /// Bypass all effects (raw camera passthrough).
    Passthrough {
        /// Bypass all effects.
        #[arg(long)]
        on: bool,
        /// Re-enable effects.
        #[arg(long, conflicts_with = "on")]
        off: bool,
    },

    /// Set a raw effect parameter (EFFECT.KEY VALUE).
    Set {
        /// e.g. studio_light.brightness
        assignment: String,
        value: String,
    },

    /// Select a camera or inspect virtual camera info.
    Camera {
        #[command(subcommand)]
        command: CameraCommand,
    },

    /// Manage daemon autostart on login.
    Autostart {
        #[command(subcommand)]
        command: AutostartCommand,
    },

    /// Stream effect changes until interrupted.
    Watch,
}

#[derive(Debug, clap::Args)]
pub(crate) struct CenterStageArgs {
    #[command(flatten)]
    pub(crate) toggle: EnableFlags,
    /// Zoom level.
    #[arg(long, value_enum)]
    pub(crate) zoom: Option<Zoom>,
    /// Framing mode.
    #[arg(long, value_enum)]
    pub(crate) mode: Option<Mode>,
    /// Manual crop inset from the top edge (0-512 px).
    #[arg(long, value_parser = clap::value_parser!(u32).range(0..=512))]
    pub(crate) crop_top: Option<u32>,
    /// Manual crop inset from the bottom edge (0-512 px).
    #[arg(long, value_parser = clap::value_parser!(u32).range(0..=512))]
    pub(crate) crop_bottom: Option<u32>,
    /// Manual crop inset from the left edge (0-512 px).
    #[arg(long, value_parser = clap::value_parser!(u32).range(0..=512))]
    pub(crate) crop_left: Option<u32>,
    /// Manual crop inset from the right edge (0-512 px).
    #[arg(long, value_parser = clap::value_parser!(u32).range(0..=512))]
    pub(crate) crop_right: Option<u32>,
}

#[derive(Debug, clap::Args)]
pub(crate) struct StudioLightArgs {
    #[command(flatten)]
    pub(crate) toggle: EnableFlags,
    /// Overall intensity (0-100).
    #[arg(long, value_parser = clap::value_parser!(u8).range(0..=100))]
    pub(crate) intensity: Option<u8>,
    /// Brightness lift (-100 to 100).
    #[arg(long, value_parser = clap::value_parser!(i8).range(-100..=100))]
    pub(crate) brightness: Option<i8>,
    /// Contrast (0-100).
    #[arg(long, value_parser = clap::value_parser!(u8).range(0..=100))]
    pub(crate) contrast: Option<u8>,
    /// Background brightness (-100 to 100).
    #[arg(long, value_parser = clap::value_parser!(i8).range(-100..=100))]
    pub(crate) bg_brightness: Option<i8>,
    /// Low-light enhancer (NPU or GPU only; no-op without one).
    #[arg(long)]
    pub(crate) auto_light: Option<bool>,
    /// Auto light strength (0-100).
    #[arg(long, value_parser = clap::value_parser!(u8).range(0..=100))]
    pub(crate) auto_strength: Option<u8>,
}

/// Shared --on / --off pair for effect subcommands.
#[derive(Debug, clap::Args)]
pub(crate) struct EnableFlags {
    /// Enable the effect.
    #[arg(long)]
    pub(crate) on: bool,
    /// Disable the effect.
    #[arg(long, conflicts_with = "on")]
    pub(crate) off: bool,
}

impl EnableFlags {
    pub(crate) fn resolve(&self) -> Option<bool> {
        if self.on {
            Some(true)
        } else if self.off {
            Some(false)
        } else {
            None
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum EffectArg {
    CenterStage,
    PortraitBlur,
    BgReplace,
    StudioLight,
    Reactions,
}

impl EffectArg {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::CenterStage => "center_stage",
            Self::PortraitBlur => "portrait_blur",
            Self::BgReplace => "bg_replace",
            Self::StudioLight => "studio_light",
            Self::Reactions => "reactions",
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum Zoom {
    Subtle,
    Normal,
    Tight,
}

impl Zoom {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Subtle => "subtle",
            Self::Normal => "normal",
            Self::Tight => "tight",
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum Mode {
    Single,
    Group,
}

impl Mode {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Single => "single",
            Self::Group => "group",
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub(crate) enum Reaction {
    Heart,
    ThumbsUp,
    ThumbsDown,
    Tada,
    Clap,
    Wave,
    Joy,
    OpenMouth,
    Cry,
    Thinking,
}

impl Reaction {
    pub(crate) fn id(self) -> &'static str {
        match self {
            Self::Heart => "heart",
            Self::ThumbsUp => "thumbs_up",
            Self::ThumbsDown => "thumbs_down",
            Self::Tada => "tada",
            Self::Clap => "clap",
            Self::Wave => "wave",
            Self::Joy => "joy",
            Self::OpenMouth => "open_mouth",
            Self::Cry => "cry",
            Self::Thinking => "thinking",
        }
    }
}

#[derive(Debug, Subcommand)]
pub(crate) enum CameraCommand {
    /// List available cameras.
    List,
    /// Select a camera by id or /dev/videoN path.
    Select { id: String },
    /// Show virtual-camera node info.
    Info,
}

#[derive(Debug, Subcommand)]
pub(crate) enum AutostartCommand {
    /// Start daemon automatically at login.
    Enable,
    /// Disable daemon autostart.
    Disable,
    /// Show autostart and daemon status.
    Status,
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;
    use shared::dbus::{EFFECT_IDS, REACTION_IDS};

    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("vinoopeneffects-ctl").chain(args.iter().copied()))
    }

    #[test]
    fn clap_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn effect_args_cover_every_daemon_effect() {
        let ids: Vec<_> = EffectArg::value_variants().iter().map(|e| e.id()).collect();
        assert_eq!(ids, EFFECT_IDS);
    }

    #[test]
    fn reaction_args_cover_every_daemon_reaction() {
        let ids: Vec<_> = Reaction::value_variants().iter().map(|r| r.id()).collect();
        assert_eq!(ids, REACTION_IDS);
    }

    #[test]
    fn zoom_and_mode_ids_match_config_values() {
        let zooms: Vec<_> = Zoom::value_variants().iter().map(|z| z.id()).collect();
        assert_eq!(zooms, ["subtle", "normal", "tight"]);
        let modes: Vec<_> = Mode::value_variants().iter().map(|m| m.id()).collect();
        assert_eq!(modes, ["single", "group"]);
    }

    #[test]
    fn enable_flags_resolve() {
        let flags = |on, off| EnableFlags { on, off }.resolve();
        assert_eq!(flags(true, false), Some(true));
        assert_eq!(flags(false, true), Some(false));
        assert_eq!(flags(false, false), None);
    }

    #[test]
    fn on_and_off_conflict() {
        assert!(parse(&["portrait-blur", "--on", "--off"]).is_err());
        assert!(parse(&["passthrough", "--on", "--off"]).is_err());
    }

    #[test]
    fn numeric_flags_are_range_checked() {
        assert!(parse(&["portrait-blur", "--strength", "100"]).is_ok());
        assert!(parse(&["portrait-blur", "--strength", "101"]).is_err());
        assert!(parse(&["center-stage", "--crop-top", "512"]).is_ok());
        assert!(parse(&["center-stage", "--crop-top", "513"]).is_err());
        assert!(parse(&["studio-light", "--brightness=-100"]).is_ok());
        assert!(parse(&["studio-light", "--brightness=-101"]).is_err());
        assert!(parse(&["studio-light", "--bg-brightness", "101"]).is_err());
    }

    #[test]
    fn kebab_case_values_parse_to_enums() {
        let cli = parse(&["enable", "bg-replace"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::Enable {
                effect: EffectArg::BgReplace
            }
        ));

        let cli = parse(&["react", "thumbs-up"]).unwrap();
        assert!(matches!(
            cli.command,
            Command::React {
                reaction: Reaction::ThumbsUp
            }
        ));

        assert!(parse(&["enable", "not-an-effect"]).is_err());
    }

    #[test]
    fn studio_light_auto_light_takes_an_explicit_bool() {
        let cli = parse(&["studio-light", "--auto-light", "false"]).unwrap();
        let Command::StudioLight(args) = cli.command else {
            panic!("expected studio-light");
        };
        assert_eq!(args.auto_light, Some(false));
    }
}
