# Development

Build setup, tests, CI jobs, and releases. See [CONTRIBUTING.md](../CONTRIBUTING.md) for pre-push checks.

## Environments

Requires Rust 1.92+ (`rust-version` in `Cargo.toml`) plus GStreamer, GTK 4, libadwaita, and PipeWire development packages:

```bash
# Fedora (primary dev target)
sudo dnf install gcc pkgconf-pkg-config clang-devel \
  gstreamer1-devel gstreamer1-plugins-base-devel gstreamer1-plugins-bad-free-devel \
  gtk4-devel libadwaita-devel pipewire-devel \
  gstreamer1-plugins-base gstreamer1-plugins-good

# Debian / Ubuntu
sudo apt install build-essential pkg-config libclang-dev \
  libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev \
  libgtk-4-dev libadwaita-1-dev \
  libpipewire-0.3-dev libspa-0.2-dev gstreamer1.0-plugins-base gstreamer1.0-plugins-good

# Arch
sudo pacman -S --needed base-devel clang gstreamer gst-plugins-base gst-plugins-good \
  gtk4 libadwaita pipewire

# openSUSE Tumbleweed
sudo zypper install gcc pkgconf clang-devel gstreamer-devel gstreamer-plugins-base-devel \
  gtk4-devel libadwaita-devel pipewire-devel gstreamer-plugins-good
```

- `clang` is needed for `bindgen` in `pipewire-sys`/`libspa-sys`.
- The GUI requires libadwaita 1.7+; on Ubuntu 24.04 and Debian 12, build only the daemon and CLI (`cargo build -p vinoopeneffects-daemon -p vinoopeneffects-ctl`).
- On Fedora Atomic or openSUSE Aeon, build inside a toolbox or distrobox ([install.md](install.md#fedora-atomic-and-other-image-based-distros)).

For the GUI live preview, install the PipeWire source and GTK 4 sink plugins:

| Distro | PipeWire source | GTK 4 sink |
|---|---|---|
| Fedora | `pipewire-gstreamer` | `gstreamer1-plugin-gtk4` |
| Debian / Ubuntu | `gstreamer1.0-pipewire` | `gstreamer1.0-gtk4` |
| Arch | `gst-plugin-pipewire` | `gst-plugin-gtk4` |
| openSUSE | `gstreamer-plugin-pipewire` | `gstreamer-plugins-rs` |

To run inference and model-backed tests locally:

- **ONNX Runtime:** Install `libonnxruntime.so` via `cargo install ovfetch --locked && ovfetch install --prefix ~/.local/lib/vinoopeneffects/ort` (or set `ORT_DYLIB_PATH`). Building with `--no-default-features` links a static CPU-only runtime instead.
- **Models:** Run `scripts/fetch-models.sh` to download and verify the bundled models into `~/.local/share/vinoopeneffects/models`.

`vinoopeneffects-core` builds and tests without any of the system media/GUI packages above.

## Running your own build

```bash
scripts/install.sh                       # build release and install to ~/.local
systemctl --user restart vinoopeneffects-daemon
```

Or run the daemon in the foreground while iterating:

```bash
systemctl --user stop vinoopeneffects-daemon
RUST_LOG=debug cargo run -p vinoopeneffects-daemon -- --start
```

Run `scripts/uninstall.sh` to remove the install, user models, and cache (`--purge` also removes config and backgrounds).

## Tests

```bash
cargo test --workspace                    # full test suite
cargo test -p vinoopeneffects-core        # pure logic, no media stack
cargo test -p vinoopeneffects-core gesture
```

Tests do not require a camera, NPU, audio server, or running daemon. Model-backed and display-backed tests skip when unavailable; `#[ignore]`d D-Bus integration tests run against a live daemon via `cargo test -- --ignored`.

**Golden frames:** `core/src/effects/golden_tests.rs` pins pixel outputs of the effect chain via SHA-256 digests. Update the digest only when rendering changes intentionally.

## CI

`ci.yml` runs on every PR and push to `main`:

| Job | Checks |
|---|---|
| `fmt` | `cargo fmt --all --check` |
| `clippy` | `cargo clippy --workspace --all-targets -- -D warnings` |
| `test` | `cargo test --workspace` under `xvfb-run` with `VINOOPENEFFECTS_REQUIRE_DISPLAY=1` |
| `core` | Enforces crate boundaries (`core` has no media/GUI deps; clients depend only on `shared`) and runs `core` tests |
| `coverage` | `cargo llvm-cov` coverage threshold and Coveralls upload |
| `build-npu` | `cargo check` of the daemon with and without default features |
| `msrv` | `cargo +1.92 test --workspace --no-run` |
| `install` | `shellcheck scripts/*.sh` plus scratch-prefix install, upgrade, and `--uninstall` / `--purge` checks |
| `release-bundle` | Verifies `git archive` source bundle and `VINOOPENEFFECTS_VERSION` reporting |
| `deny` | `cargo deny check` |
| `fedora` | Non-blocking `cargo build` and `cargo test --locked` on `fedora:latest` |

`models.yml` runs model-backed tests with models and CPU ONNX Runtime installed and fails if any test skips.

## Releases

Releases use sequential tags (`v1`, `v2`, ...) rather than semver:

```bash
scripts/release.sh --dry-run
git cliff --unreleased --tag vN --prepend CHANGELOG.md   # merge via PR
scripts/release.sh                                      # tag origin/main and push
```

Pushing the tag triggers `.github/workflows/release.yml`, which publishes the release notes, source archive, `x86_64` binaries (built on Ubuntu 26.04 with `VINOOPENEFFECTS_VERSION`), `install.sh`, and `SHA256SUMS` ([install.md](install.md#from-a-release)). Local builds report `dev` for `--version` and the About dialog.

### Changelog

`CHANGELOG.md` is generated with [git-cliff](https://git-cliff.org) from conventional commits (`feat:`, `fix:`, `docs:`, ...) using `cliff.toml`.

```bash
git cliff --unreleased
```
