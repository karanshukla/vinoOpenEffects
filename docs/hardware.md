# Hardware

Execution provider behavior, benchmarking commands, and webcam quirks.

## NPU, GPU and CPU

| Provider | Selection | Behavior |
|---|---|---|
| NPU (Intel, OpenVINO EP) | `auto` when `/dev/accel/accel*` (`intel_vpu`) and OpenVINO EP are available, or explicit `npu` | Runs all models, including Auto light |
| GPU (Intel, OpenVINO EP) | `auto` or `npu` when no NPU is usable and the GPU is, or explicit `gpu` | Runs all models |
| CPU | when the accelerators tried aren't usable, or explicit `cpu` | Runs all models except Auto light |

Change the provider with `vinoopeneffects-ctl inference auto|npu|gpu|cpu` (saved to `state.toml` and swappable while streaming) or `VINOOPENEFFECTS_EP` in the daemon environment. See [architecture.md](architecture.md#inference) for details.

If OpenVINO EP is missing, the device cannot be opened, or a model fails to compile, the daemon moves on from the NPU to the GPU to the CPU. A picked device is tried first, then only the ones after it: `npu` falls back to the GPU and then the CPU, `gpu` to the CPU. `vinoopeneffects-ctl inference` shows the picked device, the one in use and why. A GPU failure is only remembered until the daemon restarts. When an NPU is present but unused, the state is reported as `degraded` with a reason and fix. Machines without an NPU run on the GPU or CPU normally.

An NPU compile failure is cached under `$XDG_STATE_HOME/vinoopeneffects/` keyed by driver and runtime versions so `auto` skips the NPU until `vinoopeneffects-ctl inference --retry` or a driver/runtime update.

**NPU device permissions:** Fedora makes `/dev/accel/accel*` world read-write, while Debian and Ubuntu restrict them to the `render` group (`0660`). If your user lacks permission, run `sudo usermod -aG render $USER` and log out and back in.

**ONNX Runtime:** `scripts/install.sh` installs the OpenVINO build of ONNX Runtime (which also includes the CPU provider) via [ovfetch](https://github.com/karanshukla/ovfetch). Update it with `ovfetch install --prefix ~/.local/lib/vinoopeneffects/ort` (add `--build` to compile a newer OpenVINO build) and verify with `vinoopeneffects-ctl doctor`.

## Benchmarking

```bash
VINOOPENEFFECTS_EP=cpu vinoopeneffects-daemon --bench-inference [ITERS] [FRAME.png]
VINOOPENEFFECTS_EP=npu vinoopeneffects-daemon --bench-inference [ITERS] [FRAME.png]
scripts/bench-video.sh [CLIP] [SECONDS]
```

`bench-video.sh` requires the `npu` build, OpenVINO ONNX Runtime, and installed models (reading package energy via RAPL requires root).

## Cameras

- **Native mode matching:** The virtual camera matches the physical camera's preferred native mode in raw or MJPEG, so webcams that only reach higher resolutions in MJPEG are not capped to lower raw modes.
- **USB bandwidth on raw modes:** Raw uncompressed YUYV at high resolutions can saturate USB bandwidth on some webcams and drop frame rate. Select **vinoOpenEffects Virtual Camera** instead of opening the physical camera in raw mode.
- **Dynamic frame rate:** Some UVC webcams let auto-exposure drop the frame rate in dim light when `exposure_dynamic_framerate` is on. The daemon resets it to `0` on open; for direct webcam use, run `v4l2-ctl -d /dev/video0 -c exposure_dynamic_framerate=0`.
- **IR sensors:** Laptops with Windows Hello cameras expose an IR node alongside the RGB webcam. `vinoopeneffects-ctl doctor` tags nodes as `RGB`, `IR`, or `meta` and warns if an IR node is selected.
