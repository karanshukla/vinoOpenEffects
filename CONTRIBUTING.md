# Contributing

vinoOpenEffects is developed on a Fedora laptop with an Intel NPU and an integrated webcam, so test reports from other hardware and distros are especially helpful.

## Priority testing areas

1. **Other cameras:** UVC webcams, external cameras, or mode/frame rate/color issues. Attach `vinoopeneffects-ctl doctor --json` and `v4l2-ctl --list-formats-ext -d /dev/videoN`.
2. **Other video apps:** Zoom, Teams, OBS, Firefox, Chromium, and Flatpak builds. Include the app name, version, and `journalctl --user -u vinoopeneffects-daemon`.
3. **Other hardware and distros:** Different NPU generations, OpenVINO GPU, CPU-only machines, and `scripts/install.sh` on non-Fedora distros.

## Setup

```bash
# Install system packages first: see docs/development.md#environments
cargo build --workspace
cargo test --workspace
```

Building and running tests works without models, ONNX Runtime, or a camera. See [Running your own build](docs/development.md#running-your-own-build) to install from a checkout.

## Before you push

Run formatting, clippy, and tests:

```bash
cargo fmt --all && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

Guidelines:

- **Hardware-free tests:** Tests must not require a camera, NPU, audio server, or running daemon. Print `skipping: ...` or use `#[ignore = "why"]` for hardware-only checks and note manual verification in the PR.
- **Golden frames:** If `golden_frames_are_unchanged` fails intentionally, update the digest and note it in the PR.
- **Comments and docs:** Prefer extracting, naming, or pinning rules with tests before adding comments, and link the test from the code ([docs/comment-style.md](docs/comment-style.md), checked by `shared/tests/doc_links.rs`). Put longer rationale in `docs/`.
- **Commits:** Use conventional commit prefixes (`feat:`, `fix:`, `docs:`, `refactor:`, `test:`, `ci:`, `chore:`).
- **Documentation updates:** Update `docs/` when user-visible behavior changes and keep `README.md` concise.

See [docs/development.md](docs/development.md) for CI jobs, golden frames, and releases.
