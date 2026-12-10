# Security

vinoOpenEffects captures webcam frames, runs local ML models on them, and publishes the result as a PipeWire virtual camera. It runs as your regular user (never root) and listens only on the D-Bus session bus.

## Reporting

Use [private vulnerability reporting](https://github.com/karanshukla/vinoOpenEffects/security/advisories/new) instead of a public issue. If a bug also affects [upstream openeffects](https://github.com/funinkina/openeffects), mention it so disclosure can be coordinated.

## Local processing and downloads

All inference runs locally with no telemetry or cloud calls. Network access only happens when you run a download script, and each download is verified:

- **Bundled models** (`scripts/fetch-models.sh`): SHA-256 checked against `data/models/*/manifest.toml`.
- **ONNX Runtime** (`ovfetch install`): verified against `ovfetch`'s hash ledger and `SHA256SUMS`.
- **Experimental IAT checkpoint** (`scripts/export-iat.py`): pinned commit, checkpoint SHA-256, and exported model SHA-256 checked against its manifest.

The daemon verifies each model's SHA-256 before loading it, and `vinoopeneffects-ctl doctor` checks them on demand.

## Threat model

| Threat | Mitigation |
|---|---|
| Remote control over camera or effects | Daemon binds only to the local D-Bus session bus with no network socket |
| Camera left active when unused | Physical webcam opens only while a consumer is streaming and closes shortly after disconnect ([architecture.md](docs/architecture.md#the-camera-opens-only-when-someone-is-watching)) |
| Sandboxed app reading the feed | Flatpak/portal apps still go through xdg-desktop-portal's camera permission prompt |
| Malicious background image | Decoded as your user by the `image` crate (JPEG and PNG only) with default allocation limits |
| Tampered model file | SHA-256 verified against the committed manifest before loading |
| Compromised dependency or CI action | crates.io only (`deny.toml`), committed `Cargo.lock`, CI actions pinned to commit SHAs, Dependabot cooldown |

## Out of scope

- **Other processes running as your user:** Any unsandboxed process under your user can talk to the session D-Bus service, read the virtual camera, or open `/dev/video*` directly.
- **Tampered ONNX Runtime binary:** The daemon loads `libonnxruntime.so` from `ORT_DYLIB_PATH` or `~/.local`; anything able to write there already has user code execution.
- **Apps opening the physical camera directly:** Apps that select your real webcam bypass all effects.
- **Segmentation misses:** Portrait blur and background replacement are visual effects, not a privacy barrier. Segmentation can miss edges or fast motion (while the model loads, the whole frame is blurred or replaced rather than shown raw).
- **Root-level attackers.**
