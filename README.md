<p align="center">
  <img src="https://raw.githubusercontent.com/karanshukla/vinoOpenEffects/main/docs/assets/vinoopeneffects.svg" width="112" alt="vinoOpenEffects logo">
</p>

# vinoOpenEffects

[![CI](https://github.com/karanshukla/vinoOpenEffects/actions/workflows/ci.yml/badge.svg)](https://github.com/karanshukla/vinoOpenEffects/actions/workflows/ci.yml)
[![Coverage](https://coveralls.io/repos/github/karanshukla/vinoOpenEffects/badge.svg?branch=main)](https://coveralls.io/github/karanshukla/vinoOpenEffects?branch=main)
[![License](https://img.shields.io/badge/license-GPL--3.0-blue)](https://github.com/karanshukla/vinoOpenEffects/blob/main/LICENSE)
[![Language](https://img.shields.io/badge/language-Rust-orange?logo=rust&logoColor=white)](https://www.rust-lang.org/)

Local webcam effects for Linux running on Intel NPU or CPU. It creates a **vinoOpenEffects Virtual Camera** in PipeWire for apps like Zoom, OBS, and browsers.

Based on [openeffects](https://github.com/funinkina/openeffects) by Aryan Kushwaha, with Intel NPU support added and lower CPU and battery usage.

- Portrait blur and background replacement (solid color or custom image)
- Studio Light to brighten and adjust contrast on your face separately from the background
- Center Stage to crop and zoom automatically for one person or a group
- Emoji reactions from the GUI, CLI, or hand gestures (thumbs up, thumbs down, heart, or wave)

Everything runs locally, and the physical webcam only opens while an app is actively reading from the virtual camera.

## Requirements

- Wayland, PipeWire, and WirePlumber (`x86_64`)
- Python 3.11+ and `curl` for model downloads

See [docs/install.md](docs/install.md) for distro-specific package notes.

## Quick start

Install the latest release into `~/.local` without root:

```bash
curl -fsSL https://github.com/karanshukla/vinoOpenEffects/releases/latest/download/install.sh | bash
```

The installer downloads SHA-256-verified models and uses [ovfetch](https://github.com/karanshukla/ovfetch) to install the ONNX Runtime build for your NPU or CPU. Pass `-s -- --no-gui` after `bash` to skip the GUI, or run `scripts/install.sh` from a source checkout to build from source.

To update later, use **Check for Updates** in the window menu or run `vinoopeneffects-upgrade`.

## Usage

Open **vinoOpenEffects** from your app launcher, or use the CLI:

```bash
vinoopeneffects-ctl start                          # advertise the virtual camera
vinoopeneffects-ctl portrait-blur --on --strength 70
vinoopeneffects-ctl doctor                         # check the installation
```

Then select **vinoOpenEffects Virtual Camera** in your video app. See [docs/cli.md](docs/cli.md) for all commands.

## Documentation

- [docs/install.md](docs/install.md) — requirements, distro support, install options, runtime files, uninstalling, and migrating from `openeffects`
- [docs/cli.md](docs/cli.md) — `vinoopeneffects-ctl` reference, Waybar, and keybinds
- [docs/troubleshooting.md](docs/troubleshooting.md) — `doctor` checks and common fixes
- [docs/hardware.md](docs/hardware.md) — NPU, GPU, and CPU behavior and camera notes
- [docs/architecture.md](docs/architecture.md) — process model, D-Bus API, pipeline, and effects
- [docs/development.md](docs/development.md) — build dependencies, tests, CI, and releases
- [CONTRIBUTING.md](CONTRIBUTING.md) — testing priorities and pre-push checks
- [SECURITY.md](SECURITY.md) — privacy model and vulnerability reporting
- [CHANGELOG.md](CHANGELOG.md) — release history

## Credits & License

vinoOpenEffects started as a fork of [openeffects](https://github.com/funinkina/openeffects) by Aryan Kushwaha and is now a separate project. Both are licensed under GPL-3.0-or-later. See [NOTICE](NOTICE) and [LICENSE](LICENSE).
