# Install

Install vinoOpenEffects from a prebuilt `x86_64` release (no Rust toolchain needed) or from a source checkout.

## Requirements

- Wayland, PipeWire, and WirePlumber (`x86_64` is the only tested architecture)
- Source builds: Rust 1.95+, plus GStreamer and PipeWire dev packages ([development.md](development.md#environments))
- GUI live preview: GStreamer `pipewiresrc` and `appsink` (`gstreamer1-plugins-base` on Fedora, `gstreamer1.0-plugins-base` on Debian/Ubuntu, `gst-plugins-base` on Arch); pass `--no-gui` to skip the GUI
- ONNX Runtime: [ovfetch](https://github.com/karanshukla/ovfetch) 0.5.0+ (`cargo install ovfetch --locked`), or the release installer downloads a pinned copy automatically
- Model downloads: Python 3.11+ and `curl` (unless passing `--no-models`)

## Distros

Development targets Fedora KDE. Other distros work with the packages in [development.md](development.md#environments).

| Distro | Status | Notes |
|---|---|---|
| Fedora 42+ | Primary target | — |
| Fedora Atomic 44+ (Silverblue, Kinoite, Bazzite, Bluefin) | Supported | Nothing to layer; [details](#fedora-atomic-and-other-image-based-distros) |
| Ubuntu 26.04, Debian 13 | Supported | NPU users need the `render` group ([hardware.md](hardware.md)) |
| Ubuntu 24.04, Debian 12 | Supported (source build) | Install Rust 1.95+ via `rustup` |
| Arch | Untested | Install `gst-plugin-pipewire` separately |
| openSUSE Tumbleweed | Untested | — |
| openSUSE Leap 15 | Unsupported | Python is too old |
| openSUSE Aeon | Supported | Nothing to layer |
| openSUSE Kalpa | Untested | Layer `gstreamer-plugins-good` |

Run `vinoopeneffects-ctl doctor` after installing to see exact package names for any missing runtime dependency.

### Fedora Atomic and other image-based distros

Because `/usr` is read-only, use the default `~/.local` install (or `/usr/local`, which maps to `/var/usrlocal` on Fedora Atomic). Run the release installer directly on the host:

```bash
curl -fsSL https://github.com/karanshukla/vinoOpenEffects/releases/latest/download/install.sh | bash
```

Silverblue, Kinoite, Bazzite, Bluefin and Aeon already ship the GStreamer and PipeWire packages it needs, so there is nothing to layer and no reboot. openSUSE Kalpa leaves out the webcam source: run `sudo transactional-update pkg install gstreamer-plugins-good`, then reboot.

CI installs a release on the Silverblue, Kinoite, Bazzite and Aeon images with `/usr` read-only and streams from the virtual camera ([images.yml](../.github/workflows/images.yml)). That covers the test pattern on a CPU, not a real webcam, an NPU or the GUI.

- If you removed packages from your image, `vinoopeneffects-ctl doctor` prints the `rpm-ostree` or `transactional-update` command for whatever is missing.
- If `vinoopeneffects-ctl status` says the daemon is not activatable, run `systemctl --user daemon-reload` or log out and back in.

If host libraries are older than Ubuntu 26.04's or when building from source, build inside a matching toolbox or distrobox:

```bash
toolbox create --release "$(rpm -E %fedora)" vinoopeneffects
toolbox enter vinoopeneffects
sudo dnf install rust cargo  # plus Fedora packages from development.md
cargo install ovfetch --locked
scripts/install.sh
```

The toolbox shares `$HOME` and the session bus, so the install lands in `~/.local` and runs on the host. Run `vinoopeneffects-ctl doctor` on the host. On openSUSE Aeon/MicroOS, use a Tumbleweed distrobox and `transactional-update pkg install` for host runtime packages.

## Installing

### From a release

```bash
curl -fsSL https://github.com/karanshukla/vinoOpenEffects/releases/latest/download/install.sh | bash
```

The installer verifies `vinoopeneffects-x86_64-linux.tar.gz` against `SHA256SUMS`, installs prebuilt binaries into `~/.local/bin` (and saves itself as `vinoopeneffects-upgrade`), downloads a pinned `ovfetch` binary if needed to install ONNX Runtime, and downloads the models.

Pass `--no-gui` after `bash -s --` to install only the daemon and `vinoopeneffects-ctl`. Upgrades keep it that way, and `vinoopeneffects-upgrade --gui` adds the window. Other options are `--no-models`, a tag like `v5`, or `--prefix /usr/local` (with `sudo`).

Prebuilt binaries are compiled on Ubuntu 26.04 and require glibc, GStreamer, and PipeWire at least that new. On older distros, build from source or inside a toolbox. On NixOS, enable `programs.nix-ld`.

To upgrade later, choose **Check for updates** on the **About** page or run `vinoopeneffects-upgrade` (or `vinoopeneffects-upgrade v5`). **Preferences** can also remind you once a day while the window is open, or install updates by itself; both are off by default. An automatic install doesn't restart a running daemon, so the camera keeps the old version until the daemon next starts.

### From a checkout

```bash
scripts/install.sh                          # install into ~/.local without root
scripts/install.sh --no-gui                 # daemon and CLI only
scripts/install.sh --no-models              # skip model downloads
scripts/install.sh --build-runtime          # compile a newer OpenVINO runtime via ovfetch
```

For a system-wide install, build as your user first, then install with `sudo`:

```bash
cargo build --release --locked -p vinoopeneffects-daemon -p vinoopeneffects-ctl -p vinoopeneffects
sudo scripts/install.sh --prefix /usr/local
```

If `ovfetch` is outside `~/.cargo/bin`, pass `sudo env PATH="$PATH" scripts/install.sh ...` (and `CARGO_TARGET_DIR=...` if you set one).

Installed files under the prefix:

| Component | Path under prefix |
|---|---|
| `vinoopeneffects-daemon`, `vinoopeneffects-ctl`, `vinoopeneffects` | `bin/` |
| D-Bus interfaces and activation file | `share/dbus-1/interfaces/`, `share/dbus-1/services/` |
| systemd user unit | `share/systemd/user/vinoopeneffects-daemon.service` |
| Desktop entry and icons (GUI) | `share/applications/`, `share/icons/hicolor/` |
| ONNX Runtime | `lib/vinoopeneffects/ort/` |
| Models | `~/.local/share/vinoopeneffects/models/` (or `share/vinoopeneffects/models/` under prefix when run as root) |

`scripts/install.sh` selects the OpenVINO ONNX Runtime build for your NPU/driver (or CPU fallback) via `ovfetch`, reloads the D-Bus session bus, and warns if `bin/` is not on `PATH`. Restart any already-running daemon with `systemctl --user restart vinoopeneffects-daemon`.

By default the daemon starts on demand. For login autostart, see [cli.md](cli.md#autostart).

## Desktops

vinoOpenEffects requires Wayland. Login autostart and portal camera prompts depend on your compositor:

| Desktop | `autostart enable` | Notes |
|---|---|---|
| KDE Plasma | Works | Primary target |
| GNOME | Works | — |
| sway, Hyprland | Only with `sway-systemd` or `uwsm` | Otherwise start from compositor config (below) |
| COSMIC, others | Check with `vinoopeneffects-ctl autostart status` | Checks `graphical-session.target` |

On compositors without `graphical-session.target`, start the daemon from your config:

```
# sway (~/.config/sway/config)
exec systemctl --user start vinoopeneffects-daemon

# Hyprland (~/.config/hypr/hyprland.conf)
exec-once = systemctl --user start vinoopeneffects-daemon
```

Sandboxed apps access the virtual camera through xdg-desktop-portal. On sway or Hyprland, also install `xdg-desktop-portal-gtk` since `xdg-desktop-portal-wlr` and `xdg-desktop-portal-hyprland` do not implement the Camera portal.

## Files at runtime

- `~/.config/vinoopeneffects/state.toml` — daemon state, effect settings, camera, and inference provider (unparseable files move to `state.toml.bad-<time>`).
- `~/.config/vinoopeneffects/gui.toml` — GUI preferences.
- `~/.local/share/vinoopeneffects/backgrounds/` — preset backgrounds extracted on first launch.
- `~/.local/share/vinoopeneffects/models/` — downloaded models (also searched under `<prefix>/share`, `/usr/local/share`, and `/usr/share`).
- `~/.cache/vinoopeneffects/openvino/` — NPU compiled-model cache.

In Preferences, **Downloaded Models** deletes user models and the compile cache without touching settings, backgrounds, or system-wide models. Re-download with `vinoopeneffects-upgrade` or `scripts/fetch-models.sh`.

## Uninstalling

From a release install:

```bash
vinoopeneffects-upgrade --uninstall                 # remove from ~/.local
sudo vinoopeneffects-upgrade --uninstall --prefix /usr/local
vinoopeneffects-upgrade --uninstall --purge         # also remove config and backgrounds
```

From a source checkout:

```bash
scripts/uninstall.sh                        # remove from ~/.local
sudo scripts/uninstall.sh --prefix /usr/local
scripts/uninstall.sh --purge                # also remove config and backgrounds
```

Uninstalling stops and disables the service, removes installed prefix files, and deletes user models and the compile cache. Config and backgrounds stay unless `--purge` is passed.

## Upgrading from openeffects

All binary, service, and camera names changed from upstream `openeffects`:

| Old | New |
|---|---|
| `openeffectsd`, `openeffectsctl`, `openeffects` | `vinoopeneffects-daemon`, `vinoopeneffects-ctl`, `vinoopeneffects` |
| `openeffectsd.service` | `vinoopeneffects-daemon.service` |
| `in.co.funinkina.Daemon.service` | `io.github.karanshukla.vinoopeneffects.Daemon.service` |
| `OE_EP`, `OE_MODELS_DEST` | `VINOOPENEFFECTS_EP`, `VINOOPENEFFECTS_MODELS_DEST` |
| `"OpenEffects Virtual Camera"` | `"vinoOpenEffects Virtual Camera"` |

On first launch, the daemon and GUI migrate `~/.config/openeffects/`, `~/.local/share/openeffects/`, systemd drop-ins under `~/.config/systemd/user/openeffectsd.service.d/`, and enablement symlinks if the new paths do not already exist. Remove the old `openeffects` installation manually, run `systemctl --user daemon-reload`, update scripts/keybinds, and re-select **vinoOpenEffects Virtual Camera** in your video apps.
