<p align="center"><img src="docs/assets/vinoopeneffects.svg" width="96" height="96" alt="vinoOpenEffects logo"></p>

<h1 align="center">vinoOpenEffects</h1>

<p align="center">Webcam effects for video calls on Linux, running on your Intel NPU.</p>

<p align="center"><img src="docs/assets/demo.svg" width="800" alt="A video call next to the vinoOpenEffects window. Turning on Background blurs the room, turning on Center Stage zooms in on the caller, and a thumbs up sends thumbs-up emoji floating up the screen."></p>

vinoOpenEffects adds a virtual webcam with effects built in. Pick **vinoOpenEffects Virtual Camera** in Zoom, OBS or your browser and you're done. Your video never leaves your machine, and the real webcam only turns on while an app is using the virtual one.

Based on [openeffects](https://github.com/funinkina/openeffects) by Aryan Kushwaha, with Intel NPU support added and lower CPU and battery usage.

## What it does

- Blurs your background, or replaces it with a colour or an image.
- **Studio Light** lights your face separately from the room behind you.
- **Center Stage** zooms and crops to keep you, or your group, in frame.
- Sends emoji reactions when you give a thumbs up, thumbs down, heart or wave.

## Install

```bash
curl -fsSL https://github.com/karanshukla/vinoOpenEffects/releases/latest/download/install.sh | bash
```

No root needed. The installer checks every model it downloads, and uses [ovfetch](https://github.com/karanshukla/ovfetch) to get the right runtime for your NPU or CPU. For the terminal command without the window, add `-s -- --no-gui` after `bash`.

| To | Run |
|---|---|
| Check the install | `vinoopeneffects-ctl doctor` |
| Upgrade | `vinoopeneffects-upgrade`, or **Check for updates** in the window |
| Add or drop the window later | `vinoopeneffects-upgrade --gui` or `vinoopeneffects-upgrade --no-gui` |
| Uninstall | `vinoopeneffects-upgrade --uninstall` (`--purge` also removes settings and backgrounds) |
| Build from source | `scripts/install.sh` in a clone |

## Requirements

- Wayland, PipeWire and WirePlumber on `x86_64`.
- Python 3.11 or newer and `curl`, to download the models.
- An Intel NPU is best. It runs on the GPU or CPU without one ([details](docs/hardware.md)).

[Installing](docs/install.md) has the packages for your distro.

## Usage

Open **vinoOpenEffects** from your app menu and turn on what you want. Or use the terminal:

```bash
vinoopeneffects-ctl start                            # turn on the virtual camera
vinoopeneffects-ctl portrait-blur --on --strength 70
```

[The command reference](docs/cli.md) has the rest, plus Waybar and keybinds.

## Docs

[Installing](docs/install.md) · [Command reference](docs/cli.md) · [Troubleshooting](docs/troubleshooting.md) · [Hardware](docs/hardware.md) · [Architecture](docs/architecture.md) · [Development](docs/development.md) · [Contributing](CONTRIBUTING.md) · [Security](SECURITY.md) · [Changelog](CHANGELOG.md)

## License

[GPL-3.0-or-later](LICENSE). vinoOpenEffects started as a fork of [openeffects](https://github.com/funinkina/openeffects) by Aryan Kushwaha and is now a separate project under the same licence. See [NOTICE](NOTICE). Part of [vinoPilot](https://vinopilot.ca): Copilot+ PC features for Linux, running locally on an Intel NPU.
