# Troubleshooting

Start with `doctor`. It checks the daemon, inference runtime, models, cameras, PipeWire, GUI dependencies, and config, and prints fixes next to failures:

```bash
vinoopeneffects-ctl doctor          # exits 1 if any check fails
vinoopeneffects-ctl doctor --json   # JSON output for bug reports or scripts
```

`doctor` works even when the daemon is stopped.

Next, check the daemon logs:

```bash
journalctl --user -u vinoopeneffects-daemon -e
```

For verbose logs, stop the service and run the daemon in the foreground with `RUST_LOG=debug`:

```bash
systemctl --user stop vinoopeneffects-daemon
RUST_LOG=debug vinoopeneffects-daemon --start
```

## Failing checks

| Check | Likely cause | Fix |
|---|---|---|
| `daemon: dbus` | Daemon stopped and cannot be activated | Follow the printed fix or run `systemctl --user start vinoopeneffects-daemon` |
| `daemon: activation` | Missing D-Bus activation file | Re-run `scripts/install.sh` |
| `daemon: systemd` | User unit missing or failed | Check `journalctl --user -u vinoopeneffects-daemon -e` |
| `inference: build` | Built with `--no-default-features` (CPU-only) | Rebuild with default features for NPU support |
| `inference: onnxruntime` | `libonnxruntime.so` missing or lacks OpenVINO EP | Run `ovfetch install --prefix ~/.local/lib/vinoopeneffects/ort`, or set `ORT_DYLIB_PATH` |
| `inference: npu` | No `/dev/accel/accel*` bound to `intel_vpu`, or user lacks permission | Normal without an Intel NPU (`auto` uses the GPU or CPU). For permission warnings: `sudo usermod -aG render $USER` and log out/in |
| `inference: npu-failure` | Model failed to compile on NPU; `auto` skips the NPU | Check `ovfetch detect`, then run `vinoopeneffects-ctl inference --retry` |
| `models: <id>` | Model missing or failed SHA-256 check | Run `scripts/fetch-models.sh` |
| `camera: devices` | No V4L2 or PipeWire camera found | Connect a webcam and check `ls /dev/video*` |
| `camera: selected` | Selected camera missing or is an IR sensor | Run `vinoopeneffects-ctl camera list`, then `vinoopeneffects-ctl camera select /dev/videoN` |
| `pipeline: pipewire` | PipeWire is not running | Run `systemctl --user start pipewire.service` |
| `pipeline: virtual camera` | Virtual camera node is only active when armed | Run `vinoopeneffects-ctl start` |
| `pipeline: capture` | GStreamer's webcam source (`v4l2src`) missing | Install the package suggested by `doctor` |
| `gui: sink` | `appsink` missing | Install the package suggested by `doctor` |
| `gui: pipewiresrc` | PipeWire GStreamer plugin missing | Install the package suggested by `doctor` |
| `config: state.toml` | Syntax error or unknown keys (broken files move to `state.toml.bad-<time>`) | Fix or delete `state.toml` |

`models: iat_lowlight` is optional and not downloaded by `fetch-models.sh`.

## Common symptoms

### An app does not list "vinoOpenEffects Virtual Camera"

The virtual camera appears once the daemon is armed (`vinoopeneffects-ctl start`). Verify with `pw-cli ls Node | grep vinoopeneffects`. If you upgraded from `openeffects`, re-select the camera because the name changed.

Only apps with PipeWire camera support see it:

- **Chromium-based browsers (Chrome, Edge, Brave):** Enable **PipeWire Camera support** in `chrome://flags` and restart.
- **V4L2-only apps:** Apps that only read `/dev/video*` directly cannot see PipeWire virtual cameras.

### The camera LED stays off and apps show black

The physical webcam opens only while a consumer is actively streaming. Check `doctor`'s `camera: selected` line and the daemon journal to see if opening the device failed.

### The GUI preview says "No video from virtual camera" or "Virtual camera not found in PipeWire"

The preview waits for the virtual camera and never shows the physical webcam in its place. If the page also says the virtual camera stopped, click **Start**. Otherwise the daemon could not open the webcam, or WirePlumber lost track of the node: click **Restart camera services** in the preview or run `systemctl --user restart wireplumber vinoopeneffects-daemon`.

### The video feed lags or frame rate drops in dim light

See [hardware.md](hardware.md#cameras): another app may be opening the camera in raw 1080p or may have left `exposure_dynamic_framerate` enabled.

### Effects are enabled but nothing changes

Check `inference: onnxruntime` and `models:` in `doctor`. Missing models are logged once in the daemon journal.

### The NPU is not being used

Run `vinoopeneffects-ctl inference` to see the requested/active providers and any fallback reason. After a failed NPU compile, `auto` uses the GPU or CPU until the driver or runtime changes. Inspect with `ovfetch detect`, then run `vinoopeneffects-ctl inference --retry` (or **Retry NPU** in the GUI).

### Clients cannot reach a freshly installed daemon

Reload D-Bus activation config or log out and back in:

```bash
busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus ReloadConfig
```

## Reporting a bug

Open a GitHub issue with `vinoopeneffects-ctl doctor --json`, your distro, the video app you are using, and relevant lines from `journalctl --user -u vinoopeneffects-daemon`. For security bugs, see [SECURITY.md](../SECURITY.md).
