# `vinoopeneffects-ctl` CLI reference

`vinoopeneffects-ctl` controls `vinoopeneffects-daemon` over the D-Bus session bus, starting the daemon on demand if needed.

Every command supports `--help`. Effect subcommands print their current state when run with no flags.

## Quick start

```bash
vinoopeneffects-ctl start                       # advertise the virtual camera
vinoopeneffects-ctl portrait-blur --on --strength 70
vinoopeneffects-ctl background ~/Pictures/office.jpg
vinoopeneffects-ctl studio-light --on --intensity 60 --brightness 10
vinoopeneffects-ctl status
```

## Daemon lifecycle

| Command | Description |
|---|---|
| `vinoopeneffects-ctl start` | Advertise the virtual camera (physical camera opens when a consumer connects) |
| `vinoopeneffects-ctl stop` | Stop the pipeline and release the camera |
| `vinoopeneffects-ctl status` | Print status, inference provider, model readiness, and output sink |
| `vinoopeneffects-ctl status --short` | One-word status (for Waybar) |
| `vinoopeneffects-ctl status --json` | JSON status |
| `vinoopeneffects-ctl inference [ep]` | View or switch inference provider (`auto`, `npu`, `gpu`, `cpu`); `--retry` retries a failed NPU |
| `vinoopeneffects-ctl doctor` | Check daemon, NPU, models, cameras, pipeline, GUI, and config |
| `vinoopeneffects-ctl watch` | Stream `EffectChanged` and `BypassChanged` signals until interrupted |

## Inference execution provider (`inference`)

Switch between the Intel NPU, Intel GPU and CPU at runtime:

```bash
vinoopeneffects-ctl inference          # show requested, active, available EPs, and fallback detail
vinoopeneffects-ctl inference npu      # use Intel NPU (OpenVINO EP)
vinoopeneffects-ctl inference gpu      # use Intel GPU (OpenVINO EP)
vinoopeneffects-ctl inference cpu      # use CPU
vinoopeneffects-ctl inference auto     # use the NPU, else the GPU, else the CPU
vinoopeneffects-ctl inference --retry  # clear recorded NPU failure and reload
vinoopeneffects-ctl inference --json   # JSON output
```

`npu` and `gpu` are preferences: if the picked device is missing or a model fails to load on it, the next one in NPU, GPU, CPU order runs and `detail` says why. `active` shows `degraded` when an NPU is present but not running all models. A failed NPU compile is remembered so `auto` skips the NPU across restarts until `--retry` or a driver/runtime update.

Selections persist to `~/.config/vinoopeneffects/state.toml` under `[inference] provider`, and can be overridden with `VINOOPENEFFECTS_EP`.

## Autostart

Control whether the daemon starts at login (`systemctl --user enable/disable vinoopeneffects-daemon.service`):

```bash
vinoopeneffects-ctl autostart enable
vinoopeneffects-ctl autostart disable
vinoopeneffects-ctl autostart status
```

The unit attaches to `graphical-session.target` (automatic on GNOME and KDE Plasma; requires `sway-systemd` or `uwsm` on sway/Hyprland, or see [install.md](install.md#desktops)).

## Diagnostics (`doctor`)

```bash
vinoopeneffects-ctl doctor          # human-readable
vinoopeneffects-ctl doctor --json   # JSON output
```

Checks daemon reachability, D-Bus activation and systemd unit status, ONNX Runtime and OpenVINO EP availability, `/dev/accel` NPU nodes, model SHA-256 verification, V4L2 camera classes (`RGB`, `IR`, `meta`), PipeWire virtual camera node, GStreamer webcam source (`v4l2src`), GUI GStreamer preview plugins (`appsink` and `pipewiresrc`), and `state.toml` syntax/keys. Exits `1` if any check fails and `0` otherwise.

## Effects overview

| Command | Effect ID | What it does |
|---|---|---|
| `center-stage` | `center_stage` | Automatic crop and zoom to keep you framed |
| `portrait-blur` | `portrait_blur` | Blur the background |
| `background` | `bg_replace` | Replace the background with a solid color or image |
| `studio-light` | `studio_light` | Brighten and add contrast to the subject |
| `reactions` | `reactions` | Gesture-driven and manual emoji overlay |

List effects and their state:

```bash
vinoopeneffects-ctl effects
```

Enable, disable, or toggle any effect by kebab-case name:

```bash
vinoopeneffects-ctl enable portrait-blur
vinoopeneffects-ctl disable studio-light
vinoopeneffects-ctl toggle reactions
```

### Master passthrough

Bypass all effects without losing individual effect settings:

```bash
vinoopeneffects-ctl passthrough --on
vinoopeneffects-ctl passthrough --off
vinoopeneffects-ctl passthrough
```

## Per-effect commands

### Center Stage

```bash
vinoopeneffects-ctl center-stage --on --zoom tight --mode single
vinoopeneffects-ctl center-stage --crop-left 40 --crop-right 40
vinoopeneffects-ctl center-stage
```

| Flag | Values | Notes |
|---|---|---|
| `--on` / `--off` | — | Enable or disable |
| `--zoom` | `subtle`, `normal`, `tight` | Zoom level |
| `--mode` | `single`, `group` | Framing mode |
| `--crop-top` | `0`–`512` | Top crop inset (px) |
| `--crop-bottom` | `0`–`512` | Bottom crop inset (px) |
| `--crop-left` | `0`–`512` | Left crop inset (px) |
| `--crop-right` | `0`–`512` | Right crop inset (px) |

### Portrait Blur

```bash
vinoopeneffects-ctl portrait-blur --on --strength 75
```

| Flag | Values | Notes |
|---|---|---|
| `--on` / `--off` | — | Enable or disable |
| `--strength` | `0`–`100` | Blur strength |

### Background replace

```bash
vinoopeneffects-ctl background "#1e1e2e"          # solid color (enables effect)
vinoopeneffects-ctl background ~/Pictures/bg.jpg  # image (enables effect)
vinoopeneffects-ctl background none               # clear and disable
vinoopeneffects-ctl background --off              # disable, keep background
vinoopeneffects-ctl background                    # print current background
```

### Studio Light

```bash
vinoopeneffects-ctl studio-light --on --intensity 60 --brightness 10 --contrast 55
```

| Flag | Values | Notes |
|---|---|---|
| `--on` / `--off` | — | Enable or disable |
| `--intensity` | `0`–`100` | Overall intensity |
| `--brightness` | `-100`–`100` | Foreground brightness lift (default `30`) |
| `--contrast` | `0`–`100` | Subject contrast (`50` is neutral) |
| `--bg-brightness` | `-100`–`100` | Background brightness |
| `--auto-light` | `true` / `false` | Low-light enhancer (NPU or GPU only) |
| `--auto-strength` | `0`–`100` | Auto light strength |

### Reactions

```bash
vinoopeneffects-ctl reactions --on
vinoopeneffects-ctl react thumbs-up
vinoopeneffects-ctl react heart
```

Reaction IDs: `heart`, `thumbs-up`, `thumbs-down`, `tada`, `clap`, `wave`, `joy`, `open-mouth`, `cry`, `thinking`.

## Camera

```bash
vinoopeneffects-ctl camera list                 # active camera marked with '*'
vinoopeneffects-ctl camera select /dev/video0
vinoopeneffects-ctl camera info                 # virtual-camera node details
```

## Low-level `set`

Write any parameter directly using `EFFECT.KEY VALUE` (bypasses CLI validation):

```bash
vinoopeneffects-ctl set studio_light.brightness 10
vinoopeneffects-ctl set center_stage.zoom tight
vinoopeneffects-ctl set bg_replace.background "#000000"
```

Values parse as `true`/`false` (bool), integers (number), or string.

## Scripting

Waybar module:

```json
"custom/vinoopeneffects": {
    "exec": "vinoopeneffects-ctl status --short",
    "interval": 5,
    "on-click": "vinoopeneffects-ctl toggle portrait-blur"
}
```

Hyprland keybinds:

```ini
bind = $mod, F1, exec, vinoopeneffects-ctl toggle portrait-blur
bind = $mod, F2, exec, vinoopeneffects-ctl react thumbs-up
```
