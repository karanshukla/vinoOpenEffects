# Architecture

How frames move from the physical webcam to apps like Zoom, and why each layer is structured the way it is.

## Process model

```
 vinoopeneffects (GUI)      vinoopeneffects-ctl (CLI)      scripts, Waybar, ...
          │                          │                            │
          └──────────── D-Bus session bus ────────────────────────┘
                                     │
                          vinoopeneffects-daemon
              ┌──────────────────────┼───────────────────────┐
         D-Bus server          GStreamer worker         PipeWire provide node
         (tokio)               (worker thread)          (pw_main_loop thread)
```

Only the daemon touches the camera, ML models, or PipeWire. The GUI and CLI are stateless D-Bus clients. CI enforces crate boundaries: `core` cannot depend on GStreamer, GTK, libadwaita, or PipeWire, and `cli`/`gui` only depend on `shared`.

- `shared` — D-Bus constants/helpers, `state.toml` config, legacy `openeffects` migration, `doctor` probes, and SHA-256 verification.
- `core` — ML inference (`ort`), gesture classification, and effect implementations (no media-stack dependencies).
- `daemon` — D-Bus server, GStreamer capture pipeline, `oe_effects` element, and PipeWire provide node.
- `cli`, `gui` — Stateless D-Bus clients (`gui/build.rs` generates proxies from `data/dbus/*.xml` via `zbus_xmlgen`).
- `tests/integration` — `videotestsrc` pipeline tests and `#[ignore]`d D-Bus round-trip tests.

The daemon activates on demand via D-Bus or systemd (`vinoopeneffects-daemon --start`) and migrates legacy `openeffects` user state before loading config ([install.md](install.md#upgrading-from-openeffects)).

## D-Bus API

The daemon owns `io.github.karanshukla.vinoopeneffects.Daemon` at `/io/github/karanshukla/vinoopeneffects/Daemon` on the session bus, defined by [`data/dbus/`](../data/dbus):

| Interface | Members |
|---|---|
| `Daemon1` | Methods: `Start`, `Stop`, `Quit`, `SetInferenceProvider`, `RetryInference`; Properties: `Status`, `Capabilities`; Signals: `StatusChanged`, `InferenceChanged` |
| `Effects1` | Methods: `ListEffects`, `SetEnabled`, `SetParam`, `GetParams`, `GetAllState`, `SetBypass`, `GetBypass`, `TriggerReaction`; Signals: `EffectChanged`, `BypassChanged` |
| `Devices1` | Methods: `ListCameras`, `SelectCamera`; Properties: `VirtualCameraInfo`, `ActiveCamera` |

Effect IDs are `center_stage`, `portrait_blur`, `bg_replace`, `studio_light`, and `reactions`. The daemon persists canonical state to `~/.config/vinoopeneffects/state.toml` and sends full state snapshots to the worker on updates.

## The camera opens only when someone is watching

```
                         consumer connects                consumer leaves
 provide node  PAUSED ──────────────────────▶ STREAMING ─────────────────▶ PAUSED
 (LED off)                                        │                          │
                                                  ▼                          ▼
 worker                                 build + start capture        grace window, then
                                        pipeline (LED on)            tear down (LED off)
```

At startup, the daemon advertises a `libpipewire` `Video/Source` node without opening the physical webcam. The provide node's `state_changed` callback opens the camera on `STREAMING` and closes it on `PAUSED`, `UNCONNECTED`, or error.

- **Release grace period:** Closing waits through `CAPTURE_RELEASE_GRACE` so brief portal probe connect/disconnect blips from browsers do not thrash hardware open/close.
- **Fault recovery and watchdog:** On capture error, EOS, or a silent frame stall (`CAPTURE_STALL`), the worker drops the capture pipeline, clears `Bridge` (sending black frames), sets status to `error`, and retries opening while a consumer stays connected (unless no camera exists).
- **Zero idle wakeups:** The worker blocks on a single inbox with no polling timeouts when idle, the frame tick thread parks when no consumer is streaming, and closing capture calls `malloc_trim`.

### The provide node

`libpipewire` runs on its own `pw_main_loop` thread, communicating with the daemon via channels and a shared latest-frame `Bridge`.

- `media.class = Video/Source` so WirePlumber exposes the node as a camera.
- `DRIVER` so the virtual source drives the PipeWire graph via a dedicated absolute-deadline tick thread; without it, consumers see a black "no active stream" screen.
- `RT_PROCESS` so PipeWire does not schedule the node asynchronously (`node.async = true`), which causes a connect/crash/retry loop in Chromium.
- `SPA_META_Header` negotiated on buffers with stamped `seq` and `pts`, because WebRTC consumers dereference header metadata without a null check.
- Always outputs I420 at the selected camera's native resolution and frame rate (emitting limited-range black until the first processed frame arrives). Switching to a camera with a different native mode re-advertises the node.

## Capture pipeline

```
 v4l2src / pipewiresrc → capsfilter → decodebin → videoconvert → videoscale → capsfilter
   (real camera)        (native mode,                                          (I420)
                         raw or MJPEG)                                            │
          ┌───────────────────────────────────────────────────────────────────────┘
          ▼
 queue (leaky) → videoconvert → RGBA → oe_effects → videoconvert → videoscale
                                                                      │
                                                   appsink (latest frame, drop old)
                                                                      │
                                                   Bridge → provide node → consumers
```

- **Camera selection:** Uses the configured camera (honoring explicit `/dev/videoN` paths) or autodetects. V4L2 takes precedence over PipeWire for physical devices because `v4l2src` needs no portal camera grant; `pipewiresrc` is used only for PipeWire-only nodes.
- **Native mode pinning:** Pins the source capsfilter to the virtual camera's native mode in raw or MJPEG (`decodebin` decodes MJPEG dynamically in `pad-added`).
- **Fixed frame rate:** Sets `exposure_dynamic_framerate=0` on open so dim light does not drop the frame rate.
- **Startup and latest-frame semantics:** Waits synchronously for `PLAYING` to surface caps errors early, and drops stale frames in `queue` and `appsink` to minimize latency.

## The `oe_effects` element

An in-place CPU `GstBaseTransform` maps GObject properties onto `core::effects::Settings`, packs RGBA frames into a reusable buffer, and delegates to `core::effects::Effects::process`.

When all effects and reaction bursts are inactive, it switches to passthrough so GStreamer skips it. A background timer evicts unused inference sessions after an idle period and reloads them on demand.

## Effects

Effects run per frame in fixed order:

1. **Gestures** on the raw frame before lighting or crop changes; confirmed gestures queue a reaction.
2. **Denoise** whenever Auto light, Studio Light, or Center Stage is enabled.
3. **Auto light** (opt-in, NPU or GPU only).
4. **Center Stage** computes framing on the full frame; masked effects run only on the cropped ROI before a single upscale to output size.
5. **Reactions** last, so emoji overlays are never cropped or blurred.

### Denoise

Gain, contrast, and zoom amplify sensor noise. Recursive temporal averaging blends static pixels with history while block-based motion detection (expanded to neighboring blocks) and per-pixel spike bypass (`PIXEL_MOVING`) prevent smearing moving subjects or thin edges. History resets on resolution changes, skipped frames, or passthrough gaps, and keeps fractional precision so Auto light gain multiplies averaged values without banding.

### The person mask

Studio Light, Portrait blur, and Background replace share one selfie segmentation mask computed at most once per frame:

- **Cadence:** Segmentation runs periodically (`SEG_INTERVAL`), with tracked hands painted into the mask before temporal EMA smoothing.
- **Guided filter:** Fits linear coefficients on subsampled pixels and applies them at full-resolution luma each frame so mask edges snap to real image boundaries, followed by smoothstep edge shaping.

### Portrait blur and Background replace

Both composite `out = fg·mask + bg·(1-mask)`. Background replace uses the chosen image or color for `bg`. Portrait blur builds `bg` with a background-weighted separable box blur (premultiplying foreground weight out before blurring) so foreground colors do not bleed into halos.

### Studio Light

Applies masked brightness and contrast to the foreground (pivoting contrast around the subject's mean luma, holding the previous pivot when mask coverage is tiny) plus independent background brightness.

**Auto light** runs an IAT low-light model on the NPU or GPU only (too slow on CPU). It extracts a smoothed low-resolution luminance gain map relative to the input, applies it at full resolution, and fades it out in well-lit scenes via a mean-luma gate.

### Center Stage

YuNet face detection drives an EMA-smoothed square normalized crop clamped at `CS_MIN_CROP` zoom. Detection runs periodically (`FACE_INTERVAL`) and holds steady when no face is visible. Framing targets the eye midpoint with balanced headroom, or the union of heads in `group` mode. When combined with masked effects, the ROI is extracted at whole-pixel bounds and the exact fractional crop is applied during the final upscale.

Framing locks inside a comfort zone (`CS_COMFORT_POS` and zoom ratio bounds) to ignore small head movements, and only reframes after movement persists for `CS_CONFIRM` frames (or `CS_FAST_CONFIRM` on large breaches).

### Reactions

Renders rising emoji bursts triggered manually or via geometric rules over MediaPipe hand landmarks (thumbs up/down, two-hand heart, open-palm wave) with a hold-to-confirm debounce.

## Inference

Inference uses ONNX Runtime (`ort`), discovering `<dir>/<id>/manifest.toml` across `~/.local/share/vinoopeneffects/models`, `<prefix>/share/vinoopeneffects/models`, `/usr/local/share`, and `/usr/share`, verifying each model's SHA-256 before loading.

Models:

- MediaPipe selfie segmentation (person mask)
- YuNet (Center Stage face detection)
- MediaPipe palm detection & hand landmarks (gesture reactions and hand masking)
- IAT low-light (experimental Auto light, not fetched by default)

### Lazy loading and warm-up

Models load lazily on a background thread so streaming never stalls, running one blank inference so OpenVINO compiles before returning. Enabled effects' models are also warmed at daemon startup so OpenVINO's compile cache (`~/.cache/vinoopeneffects/openvino`) is populated early. While waiting for the first person mask, Portrait blur and Background replace treat the whole frame as background rather than exposing the raw room.

### Runtime library loading

With the default `npu` feature, `libonnxruntime.so` loads dynamically from `ORT_DYLIB_PATH` or the first match in `~/.local/share/vinoopeneffects/ort`, `~/.local/lib/vinoopeneffects/ort`, `<prefix>/lib[64]/vinoopeneffects/ort`, and `/usr/{lib,lib64,local/lib}/vinoopeneffects/ort`. Building with `--no-default-features` links a CPU-only runtime statically.

### Execution provider selection and runtime swaps

- `VINOOPENEFFECTS_EP` overrides `[inference] provider` in `state.toml`.
- `auto` and `npu` try the NPU, the GPU, then the CPU; `gpu` tries the GPU, then the CPU. The reason is in `inference_detail`, and `inference_degraded` is set when an NPU is present but unused.
- NPU compile failures write `$XDG_STATE_HOME/vinoopeneffects/npu-failure.toml` keyed by driver and runtime versions so `auto` skips the NPU until `vinoopeneffects-ctl inference --retry` or an explicit `npu` request.
- Changing providers builds a new engine off the frame path, reloads active models, and swaps atomically without interrupting video.
