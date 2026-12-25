# Development

Build setup, tests, CI jobs, and releases. See [CONTRIBUTING.md](../CONTRIBUTING.md) for pre-push checks.

## Environments

Requires Rust 1.95+ (`rust-version` in `Cargo.toml`) plus GStreamer and PipeWire development packages:

```bash
# Fedora (primary dev target)
sudo dnf install gcc pkgconf-pkg-config clang-devel \
  gstreamer1-devel gstreamer1-plugins-base-devel gstreamer1-plugins-bad-free-devel \
  pipewire-devel \
  gstreamer1-plugins-base gstreamer1-plugins-good

# Debian / Ubuntu
sudo apt install build-essential pkg-config libclang-dev \
  libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev \
  libpipewire-0.3-dev libspa-0.2-dev gstreamer1.0-plugins-base gstreamer1.0-plugins-good

# Arch
sudo pacman -S --needed base-devel clang gstreamer gst-plugins-base gst-plugins-good \
  pipewire

# openSUSE Tumbleweed
sudo zypper install gcc pkgconf clang-devel gstreamer-devel gstreamer-plugins-base-devel \
  pipewire-devel gstreamer-plugins-good
```

- `clang` is needed for `bindgen` in `pipewire-sys`/`libspa-sys`.
- On Fedora Atomic or openSUSE Aeon, build inside a toolbox or distrobox ([install.md](install.md#fedora-atomic-and-other-image-based-distros)).

For the GUI live preview, install the PipeWire source and GStreamer base (`appsink`) plugins:

| Distro | PipeWire source | Base plugins (`appsink`) |
|---|---|---|
| Fedora | `pipewire-gstreamer` | `gstreamer1-plugins-base` |
| Debian / Ubuntu | `gstreamer1.0-pipewire` | `gstreamer1.0-plugins-base` |
| Arch | `gst-plugin-pipewire` | `gst-plugins-base` |
| openSUSE | `gstreamer-plugin-pipewire` | `gstreamer-plugins-base` |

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

Tests do not require a camera, NPU, display server, audio server, or running daemon. Model-backed tests skip when unavailable; `#[ignore]`d D-Bus integration tests run against a live daemon via `cargo test -- --ignored`.

**Golden frames:** `core/src/effects/golden_tests.rs` pins pixel outputs of the effect chain via SHA-256 digests. Update the digest only when rendering changes intentionally.

## CI

`ci.yml` runs on every PR and push to `main`:

| Job | Checks |
|---|---|
| `fmt` | `cargo fmt --all --check` |
| `clippy` | `cargo clippy --workspace --all-targets -- -D warnings` |
| `test` | `cargo test --workspace` (including headless VinoUI `egui_kittest` tests) |
| `core` | Enforces crate boundaries (`core` has no media/GUI deps; clients depend only on `shared`; GUI has no GTK4/libadwaita) and runs `core` tests |
| `coverage` | `cargo llvm-cov` coverage threshold and Coveralls upload |
| `build-npu` | `cargo check` of the daemon with and without default features |
| `msrv` | `cargo +1.95 test --workspace --no-run` |
| `install` | `shellcheck scripts/*.sh` plus scratch-prefix install, upgrade, and `--uninstall` / `--purge` checks |
| `release-bundle` | Verifies `git archive` source bundle and `VINOOPENEFFECTS_VERSION` reporting |
| `deny` | `cargo deny check` |
| `fedora` | Non-blocking `cargo build` and `cargo test --locked` on `fedora:latest` |

`images.yml` runs `scripts/image-smoke.sh` on Fedora Atomic, Bazzite and openSUSE Aeon images: weekly, and on PRs that touch installing or the doctor.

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
