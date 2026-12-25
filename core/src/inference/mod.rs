pub mod engine;
pub mod hand;
pub mod manifest;
pub mod models;
pub mod registry;

pub use shared::npu_failure as failure;

const INTRA_THREADS: usize = 2;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

/// Set once the NPU path has failed in `auto` mode, so later model loads skip
/// NPU instead of paying for another failed compile each.
static ACCEL_FAILED: AtomicBool = AtomicBool::new(false);

/// Set once the GPU path has failed in `auto` mode, so later model loads skip
/// GPU instead of paying for another failed compile each.
static GPU_FAILED: AtomicBool = AtomicBool::new(false);

pub fn reset_accel_failed() {
    ACCEL_FAILED.store(false, Ordering::Relaxed);
    GPU_FAILED.store(false, Ordering::Relaxed);
}

const COMPILE_FIX: &str = "check the NPU driver and compiler with `ovfetch detect`, then run `vinoopeneffects-ctl inference --retry`";
#[cfg(feature = "npu")]
const RUNTIME_FIX: &str =
    "run scripts/install.sh, which installs the OpenVINO onnxruntime with `ovfetch install`";

fn fingerprint() -> failure::Fingerprint {
    failure::current(loaded_runtime())
}

/// Why `auto` skips the NPU: a compile failure recorded on this driver and runtime.
fn recorded_failure() -> Option<String> {
    let record = failure::read(&failure::default_path()?, &fingerprint())?;
    Some(format!(
        "NPU skipped after earlier failure ({}); run `vinoopeneffects-ctl inference --retry`",
        record.reason
    ))
}

fn remember_failure(reason: &str) {
    let Some(path) = failure::default_path() else {
        return;
    };
    let record = failure::Record {
        device: "npu".into(),
        reason: reason.into(),
        fingerprint: fingerprint(),
    };
    if let Err(err) = failure::write(&path, &record) {
        tracing::warn!(%err, path = %path.display(), "could not save the NPU failure record");
    }
}

/// Forget every NPU/GPU failure, in this process and on disk; true if one was recorded.
pub fn forget_failures() -> bool {
    let was_failed = ACCEL_FAILED.swap(false, Ordering::Relaxed);
    let was_gpu_failed = GPU_FAILED.swap(false, Ordering::Relaxed);
    let on_disk = failure::default_path().is_some_and(|p| failure::clear(&p));
    was_failed || was_gpu_failed || on_disk
}

/// The accelerators `provider` tries, in order, ahead of the CPU; `None` if it
/// isn't a provider (pinned by
/// `tests::a_picked_device_is_followed_only_by_the_ones_after_it`).
fn accelerators(provider: &str) -> Option<&'static [&'static str]> {
    match provider {
        "auto" | "npu" => Some(&["npu", "gpu"]),
        "gpu" => Some(&["gpu"]),
        "cpu" => Some(&[]),
        _ => None,
    }
}

/// `provider` named one device, and `active` isn't it.
pub fn fell_back(provider: &str, active: &str) -> bool {
    matches!(provider, "npu" | "gpu") && active != provider
}

/// The reason reported for a picked device that isn't the one in use.
fn not_used(picked: &str, reason: &str) -> String {
    format!("{} not used: {reason}", picked.to_ascii_uppercase())
}

/// An NPU exists but `active` isn't it, for a provider that would use it.
pub fn degraded(provider: &str, active: &str) -> bool {
    degraded_on(npu_present(), provider, active)
}

fn degraded_on(npu_present: bool, provider: &str, active: &str) -> bool {
    npu_present && matches!(provider, "auto" | "npu") && active != "npu"
}

#[derive(Debug, Clone)]
pub struct NpuProbe {
    pub available: bool,
    pub reason: Option<String>,
}

#[cfg(feature = "npu")]
pub fn probe_npu() -> NpuProbe {
    use ort::ep::ExecutionProvider;
    if !npu_present() {
        return NpuProbe {
            available: false,
            reason: Some("no Intel NPU found in /dev/accel".into()),
        };
    }
    if shared::accel::probe().denied() {
        return NpuProbe {
            available: false,
            reason: Some(format!(
                "cannot open /dev/accel; {}",
                shared::accel::PERMISSION_FIX
            )),
        };
    }
    if let Err(e) = ensure_runtime() {
        return NpuProbe {
            available: false,
            reason: Some(format!("onnxruntime unavailable: {e}")),
        };
    }
    if !ort::ep::OpenVINO::is_available().unwrap_or(false) {
        return NpuProbe {
            available: false,
            reason: Some(format!("onnxruntime lacks OpenVINO support; {RUNTIME_FIX}")),
        };
    }
    NpuProbe {
        available: true,
        reason: None,
    }
}

#[cfg(not(feature = "npu"))]
pub fn probe_npu() -> NpuProbe {
    NpuProbe {
        available: false,
        reason: Some("built without `npu` feature (CPU-only build)".into()),
    }
}

static PROBED_NPU: std::sync::OnceLock<NpuProbe> = std::sync::OnceLock::new();

pub fn probe_npu_cached() -> &'static NpuProbe {
    PROBED_NPU.get_or_init(probe_npu)
}

#[cfg(feature = "npu")]
pub fn probe_gpu() -> NpuProbe {
    use ort::ep::ExecutionProvider;
    if !gpu_present() {
        return NpuProbe {
            available: false,
            reason: Some("no Intel GPU found in /dev/dri".into()),
        };
    }
    if let Err(e) = ensure_runtime() {
        return NpuProbe {
            available: false,
            reason: Some(format!("onnxruntime unavailable: {e}")),
        };
    }
    if !ort::ep::OpenVINO::is_available().unwrap_or(false) {
        return NpuProbe {
            available: false,
            reason: Some(format!("onnxruntime lacks OpenVINO support; {RUNTIME_FIX}")),
        };
    }
    NpuProbe {
        available: true,
        reason: None,
    }
}

#[cfg(not(feature = "npu"))]
pub fn probe_gpu() -> NpuProbe {
    NpuProbe {
        available: false,
        reason: Some("built without `npu` feature (CPU-only build)".into()),
    }
}

static PROBED_GPU: std::sync::OnceLock<NpuProbe> = std::sync::OnceLock::new();

pub fn probe_gpu_cached() -> &'static NpuProbe {
    PROBED_GPU.get_or_init(probe_gpu)
}

pub fn available_providers() -> Vec<&'static str> {
    let mut out = Vec::new();
    if probe_npu_cached().available {
        out.push("npu");
    }
    if probe_gpu_cached().available {
        out.push("gpu");
    }
    out.push("cpu");
    out
}

pub fn env_ep() -> Option<String> {
    std::env::var("VINOOPENEFFECTS_EP")
        .map(|v| v.trim().to_ascii_lowercase())
        .ok()
        .filter(|v| !v.is_empty())
}

pub fn requested_ep() -> String {
    env_ep().unwrap_or_else(|| "auto".into())
}

pub fn effective_ep(configured: &str) -> String {
    env_ep().unwrap_or_else(|| configured.trim().to_ascii_lowercase())
}

/// The provider models will land on for `provider` before any is loaded, plus
/// why it isn't the preferred hardware when one exists.
pub fn predicted_active(provider: &str) -> (&'static str, Option<String>) {
    predicted_active_with(provider, npu_blocker(provider), gpu_blocker(provider))
}

fn predicted_active_with(
    provider: &str,
    npu_block: Option<Option<String>>,
    gpu_block: Option<Option<String>>,
) -> (&'static str, Option<String>) {
    let mut why = None;
    let mut active = "cpu";
    let order = accelerators(provider).unwrap_or_default();
    for (i, &device) in order.iter().enumerate() {
        let block = match device {
            "npu" => &npu_block,
            _ => &gpu_block,
        };
        match block {
            None => {
                active = device;
                break;
            }
            Some(reason) if i == 0 => why = reason.clone(),
            Some(_) => {}
        }
    }
    if provider != "auto" {
        why = why.map(|reason| not_used(provider, &reason));
    }
    (active, why)
}

/// `None` if `provider` (`auto` or `npu`) should try the NPU, else why not:
/// `Some(None)` when there is simply no NPU and `auto` shouldn't mention it.
fn npu_blocker(provider: &str) -> Option<Option<String>> {
    let probe = probe_npu_cached();
    if !probe.available {
        let quiet = provider == "auto" && !npu_present();
        return Some(if quiet { None } else { probe.reason.clone() });
    }
    if provider == "auto" {
        if ACCEL_FAILED.load(Ordering::Relaxed) {
            return Some(Some(format!(
                "NPU failed earlier in this run; {COMPILE_FIX}"
            )));
        }
        if let Some(reason) = recorded_failure() {
            return Some(Some(reason));
        }
    }
    None
}

/// `None` if `provider` should try OpenVINO GPU, else why not: `Some(None)` when
/// `auto` shouldn't mention it. A GPU that failed earlier is still tried when
/// it's the one picked.
fn gpu_blocker(provider: &str) -> Option<Option<String>> {
    let probe = probe_gpu_cached();
    if !probe.available {
        let quiet = provider == "auto";
        return Some(if quiet { None } else { probe.reason.clone() });
    }
    if provider != "gpu" && GPU_FAILED.load(Ordering::Relaxed) {
        return Some(None);
    }
    None
}

/// A session builder with the shared CPU settings and no accelerator attached.
fn base_builder() -> anyhow::Result<ort::session::builder::SessionBuilder> {
    use ort::memory::{AllocationDevice, AllocatorType, MemoryInfo, MemoryType};
    ensure_runtime()?;
    let env = environment()?;
    let cpu = MemoryInfo::new(
        AllocationDevice::CPU,
        0,
        AllocatorType::Device,
        MemoryType::Default,
    )
    .map_err(|e| anyhow::anyhow!("create CPU memory info: {e}"))?;
    ort::session::Session::builder(env)
        .map_err(|e| anyhow::anyhow!("create ORT session builder: {e}"))?
        .with_intra_threads(INTRA_THREADS)
        .map_err(|e| anyhow::anyhow!("set intra-op threads: {e}"))?
        .with_intra_op_spinning(false)
        .map_err(|e| anyhow::anyhow!("disable intra-op spinning: {e}"))?
        .with_memory_pattern(false)
        .map_err(|e| anyhow::anyhow!("disable memory pattern: {e}"))?
        .with_allocator(cpu)
        .map_err(|e| anyhow::anyhow!("set non-arena CPU allocator: {e}"))
}

pub fn build_session(provider: &str) -> anyhow::Result<ort::session::builder::SessionBuilder> {
    with_execution_provider(base_builder()?, provider)
}

pub struct LoadedSession {
    pub session: ort::session::Session,
    pub active_ep: &'static str,
    pub fallback: Option<String>,
}

/// Load `model` on the requested execution provider (`auto`, `npu`, `gpu`, `cpu`).
/// The picked device is tried first, then those after it in `NPU -> GPU -> CPU`
/// order (`auto` starts at the NPU); a missing or failing accelerator is never
/// an error. `fallback` says why the first choice isn't in use. A NPU compile
/// failure is remembered so `auto` skips the NPU until `--retry` or a
/// driver/runtime change; an explicit `npu` always tries, and a success clears
/// the record.
pub fn load_session(model: &Path, provider: &str) -> anyhow::Result<LoadedSession> {
    use anyhow::Context;
    let load = |mut builder: ort::session::builder::SessionBuilder| {
        builder
            .commit_from_file(model)
            .with_context(|| format!("load {}", model.display()))
    };
    let model_name = || {
        model
            .file_name()
            .unwrap_or(model.as_os_str())
            .to_string_lossy()
    };

    let target = provider.trim().to_ascii_lowercase();
    let Some(order) = accelerators(&target) else {
        anyhow::bail!("unknown execution provider '{target}': expected auto, npu, gpu or cpu");
    };
    let picked = target != "auto";
    let mut why = None;
    for (i, &device) in order.iter().enumerate() {
        let blocked = match device {
            "npu" => npu_blocker(&target),
            _ => gpu_blocker(&target),
        };
        let reason = match blocked {
            Some(reason) => reason,
            None => match build_session(device).and_then(load) {
                Ok(session) => {
                    if target == "npu" && device == "npu" {
                        if forget_failures() {
                            tracing::info!(
                                "NPU compiled on an explicit request; cleared the failure record"
                            );
                        }
                    } else if device == "gpu" {
                        GPU_FAILED.store(false, Ordering::Relaxed);
                    }
                    return Ok(LoadedSession {
                        session,
                        active_ep: device,
                        fallback: why,
                    });
                }
                Err(err) if device == "npu" => {
                    let reason = format!("NPU compile failed for {}: {err:#}", model_name());
                    if !ACCEL_FAILED.swap(true, Ordering::Relaxed) {
                        tracing::error!("{reason}; trying GPU/CPU. {COMPILE_FIX}");
                        remember_failure(&reason);
                    }
                    Some(format!("{reason}; {COMPILE_FIX}"))
                }
                Err(err) => {
                    let reason = format!("GPU compile failed for {}: {err:#}", model_name());
                    if !GPU_FAILED.swap(true, Ordering::Relaxed) {
                        if picked {
                            tracing::warn!("{reason}; running on CPU");
                        } else {
                            tracing::debug!("{reason}; running on CPU");
                        }
                    }
                    Some(reason)
                }
            },
        };
        if i == 0 {
            why = reason.map(|r| if picked { not_used(device, &r) } else { r });
        }
    }

    Ok(LoadedSession {
        session: load(base_builder()?)?,
        active_ep: "cpu",
        fallback: why,
    })
}

/// Load `model` on the NPU or GPU, in [`load_session`]'s order, or fail: for
/// models that are too slow on CPU, where CPU fallback would be a trap.
#[cfg(feature = "npu")]
pub fn load_session_npu(model: &Path, provider: &str) -> anyhow::Result<LoadedSession> {
    use anyhow::Context;

    let target = provider.trim().to_ascii_lowercase();
    let order = accelerators(&target).unwrap_or_default();
    if order.is_empty() {
        anyhow::bail!("needs the NPU or GPU, but provider is {target}");
    }
    let mut reasons = Vec::new();
    for &ep in order {
        let blocked = if ep == "npu" {
            npu_blocker(&target)
        } else {
            gpu_blocker(&target)
        };
        let device = ep.to_ascii_uppercase();
        if let Some(reason) = blocked {
            reasons.push(reason.unwrap_or_else(|| format!("no usable {device}")));
            continue;
        }
        let loaded = build_session(ep).and_then(|mut builder| {
            builder
                .commit_from_file(model)
                .with_context(|| format!("load {} on the {device}", model.display()))
        });
        match loaded {
            Ok(session) => {
                let fallback = reasons
                    .first()
                    .filter(|_| fell_back(&target, ep))
                    .map(|reason| not_used(&target, reason));
                return Ok(LoadedSession {
                    session,
                    active_ep: ep,
                    fallback,
                });
            }
            Err(err) => reasons.push(format!("{err:#}")),
        }
    }
    anyhow::bail!("{}", reasons.join("; "))
}

#[cfg(not(feature = "npu"))]
pub fn load_session_npu(_model: &Path, _provider: &str) -> anyhow::Result<LoadedSession> {
    anyhow::bail!("needs a build with --features npu")
}

#[cfg(feature = "npu")]
/// Whether the kernel exposes an Intel NPU (an `accel` node bound to `intel_vpu`).
pub(crate) fn npu_present() -> bool {
    shared::accel::probe().total > 0
}

#[cfg(not(feature = "npu"))]
pub(crate) fn npu_present() -> bool {
    false
}

#[cfg(feature = "npu")]
/// Whether there's an Intel GPU, the only kind OpenVINO drives.
pub(crate) fn gpu_present() -> bool {
    intel_gpu_in(Path::new("/dev/dri"), Path::new("/sys/class/drm"))
}

/// A `renderD*` node in `dri` that sysfs doesn't give to another vendor.
#[cfg(feature = "npu")]
fn intel_gpu_in(dri: &Path, sysfs: &Path) -> bool {
    const INTEL: &str = "0x8086";
    std::fs::read_dir(dri)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("renderD"))
        .any(|e| {
            std::fs::read_to_string(sysfs.join(e.file_name()).join("device/vendor"))
                .map_or(true, |vendor| vendor.trim() == INTEL)
        })
}

#[cfg(not(feature = "npu"))]
pub(crate) fn gpu_present() -> bool {
    false
}

/// Directories searched for `libonnxruntime.so` when `ORT_DYLIB_PATH` is unset,
/// most specific first: user data directory, user local lib, executable prefix,
/// and system library paths.
#[cfg(feature = "npu")]
fn runtime_dirs() -> Vec<std::path::PathBuf> {
    let mut dirs = Vec::new();
    if let Some(data) = dirs::data_dir() {
        dirs.push(data.join("vinoopeneffects/ort"));
    }
    if let Some(home) = dirs::home_dir() {
        dirs.push(home.join(".local/lib/vinoopeneffects/ort"));
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(prefix) = exe.parent().and_then(Path::parent)
    {
        dirs.push(prefix.join("lib/vinoopeneffects/ort"));
        dirs.push(prefix.join("lib64/vinoopeneffects/ort"));
    }
    dirs.push("/usr/lib/vinoopeneffects/ort".into());
    dirs.push("/usr/lib64/vinoopeneffects/ort".into());
    dirs.push("/usr/local/lib/vinoopeneffects/ort".into());
    dirs
}

/// Load the onnxruntime shared library once, failing with a message instead of
/// ort's panic when none can be found.
#[cfg(feature = "npu")]
pub(crate) fn ensure_runtime() -> anyhow::Result<()> {
    load_runtime()
        .as_ref()
        .map(|_| ())
        .map_err(|e| anyhow::anyhow!("{e}"))
}

/// The process-wide ort environment, created once the runtime is loaded. ort
/// only keeps a weak handle, so this static is what keeps it alive.
#[cfg(feature = "npu")]
fn environment() -> anyhow::Result<&'static ort::environment::Environment> {
    load_runtime()
        .as_ref()
        .map(|(_, env)| env)
        .map_err(|e| anyhow::anyhow!("{e}"))
}

#[cfg(feature = "npu")]
fn load_runtime() -> &'static Result<(std::path::PathBuf, ort::environment::Environment), String> {
    use std::path::PathBuf;
    use std::sync::OnceLock;
    static LOADED: OnceLock<Result<(PathBuf, ort::environment::Environment), String>> =
        OnceLock::new();
    LOADED.get_or_init(|| {
        let path = match std::env::var_os("ORT_DYLIB_PATH").filter(|v| !v.is_empty()) {
            Some(p) => PathBuf::from(p),
            None => runtime_dirs()
                .into_iter()
                .map(|d| d.join("libonnxruntime.so"))
                .find(|p| p.exists())
                .unwrap_or_else(|| "libonnxruntime.so".into()),
        };
        match ort::init_from(&path) {
            Ok(builder) => match builder.build() {
                Ok(env) => {
                    tracing::info!(runtime = %path.display(), "loaded onnxruntime");
                    let _ = LOADED_RUNTIME.set(path.clone());
                    Ok((path, env))
                }
                Err(e) => Err(format!(
                    "cannot create onnxruntime environment ({}): {e}",
                    path.display()
                )),
            },
            Err(e) => Err(format!(
                "cannot load onnxruntime ({}): {e}; set ORT_DYLIB_PATH or install libonnxruntime.so \
                 to ~/.local/lib/vinoopeneffects/ort",
                path.display()
            )),
        }
    })
}

#[cfg(feature = "npu")]
static LOADED_RUNTIME: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// The onnxruntime library this process loaded, if any.
#[cfg(feature = "npu")]
fn loaded_runtime() -> Option<&'static Path> {
    LOADED_RUNTIME.get().map(std::path::PathBuf::as_path)
}

#[cfg(not(feature = "npu"))]
fn loaded_runtime() -> Option<&'static Path> {
    None
}

/// Where OpenVINO keeps compiled blobs, so later starts skip the NPU compile.
#[cfg(feature = "npu")]
fn compile_cache_dir() -> Option<String> {
    let dir = dirs::cache_dir()?.join("vinoopeneffects/openvino");
    std::fs::create_dir_all(&dir).ok()?;
    dir.to_str().map(str::to_owned)
}

#[cfg(not(feature = "npu"))]
pub(crate) fn ensure_runtime() -> anyhow::Result<()> {
    environment().map(|_| ())
}

/// The process-wide ort environment; ort only keeps a weak handle, so this
/// static keeps it alive.
#[cfg(not(feature = "npu"))]
fn environment() -> anyhow::Result<&'static ort::environment::Environment> {
    use std::sync::OnceLock;
    static ENV: OnceLock<Result<ort::environment::Environment, String>> = OnceLock::new();
    ENV.get_or_init(|| ort::init().build().map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| anyhow::anyhow!("create onnxruntime environment: {e}"))
}

#[cfg(feature = "npu")]
fn with_execution_provider(
    builder: ort::session::builder::SessionBuilder,
    requested: &str,
) -> anyhow::Result<ort::session::builder::SessionBuilder> {
    use ort::ep::{ExecutionProvider, OpenVINO};

    let (device, strict) = match requested {
        "cpu" => return Ok(builder),
        "auto" => {
            if !ACCEL_FAILED.load(Ordering::Relaxed) && probe_npu_cached().available {
                ("NPU", false)
            } else if !GPU_FAILED.load(Ordering::Relaxed) && probe_gpu_cached().available {
                ("GPU", false)
            } else {
                return Ok(builder);
            }
        }
        "npu" => {
            let probe = probe_npu_cached();
            if !probe.available {
                anyhow::bail!(
                    "NPU requested but unavailable: {}",
                    probe.reason.as_deref().unwrap_or("unknown error")
                );
            }
            ("NPU", true)
        }
        "gpu" => {
            let probe = probe_gpu_cached();
            if !probe.available {
                anyhow::bail!(
                    "GPU requested but unavailable: {}",
                    probe.reason.as_deref().unwrap_or("unknown error")
                );
            }
            ("GPU", true)
        }
        other => {
            anyhow::bail!("unknown execution provider '{other}': expected auto, npu, gpu or cpu")
        }
    };
    let mut ep = OpenVINO::default().with_device_type(device);
    if let Some(dir) = compile_cache_dir() {
        ep = ep.with_cache_dir(dir);
    }
    if !OpenVINO::is_available().unwrap_or(false) {
        anyhow::ensure!(
            !strict,
            "OpenVINO execution provider unavailable (is ORT_DYLIB_PATH an onnxruntime-openvino build?)"
        );
        ACCEL_FAILED.store(true, Ordering::Relaxed);
        GPU_FAILED.store(true, Ordering::Relaxed);
        tracing::info!("onnxruntime has no OpenVINO EP; using CPU");
        return Ok(builder);
    }
    let registered = if strict {
        ep.build().error_on_failure()
    } else {
        ep.build()
    };
    builder
        .with_execution_providers([registered])
        .map_err(|e| anyhow::anyhow!("register OpenVINO EP ({device}): {e}"))
}

#[cfg(not(feature = "npu"))]
fn with_execution_provider(
    builder: ort::session::builder::SessionBuilder,
    requested: &str,
) -> anyhow::Result<ort::session::builder::SessionBuilder> {
    match requested {
        "cpu" | "auto" => Ok(builder),
        other => anyhow::bail!("execution provider '{other}' needs a build with --features npu"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn degraded_means_an_npu_exists_and_is_not_used() {
        assert!(!degraded_on(false, "auto", "cpu"), "no NPU is just CPU");
        assert!(!degraded_on(false, "npu", "cpu"));
        assert!(degraded_on(true, "auto", "cpu"));
        assert!(degraded_on(true, "auto", "gpu"));
        assert!(degraded_on(true, "npu", "mixed"));
        assert!(!degraded_on(true, "auto", "npu"));
        assert!(
            !degraded_on(true, "cpu", "cpu"),
            "an explicit cpu is never degraded"
        );
        assert!(!degraded_on(true, "gpu", "gpu"));
    }

    #[test]
    fn predicted_active_follows_npu_gpu_cpu_order() {
        assert_eq!(predicted_active_with("auto", None, None), ("npu", None));
        assert_eq!(
            predicted_active_with("auto", Some(None), None),
            ("gpu", None)
        );
        assert_eq!(
            predicted_active_with("auto", Some(Some("npu err".into())), None),
            ("gpu", Some("npu err".into()))
        );
        assert_eq!(
            predicted_active_with("auto", Some(None), Some(None)),
            ("cpu", None)
        );
        assert_eq!(
            predicted_active_with("auto", Some(Some("npu err".into())), Some(None)),
            ("cpu", Some("npu err".into()))
        );
        assert_eq!(
            predicted_active_with("gpu", Some(None), None),
            ("gpu", None)
        );
        assert_eq!(
            predicted_active_with("gpu", None, Some(Some("no gpu".into()))),
            ("cpu", Some("GPU not used: no gpu".into())),
            "a picked GPU never goes up to the NPU"
        );
        assert_eq!(predicted_active_with("cpu", None, None), ("cpu", None));
    }

    #[cfg(feature = "npu")]
    #[test]
    fn only_an_intel_gpu_counts() {
        let dir = tempfile::tempdir().unwrap();
        let (dri, sys) = (dir.path().join("dri"), dir.path().join("sys"));
        std::fs::create_dir(&dri).unwrap();
        assert!(!intel_gpu_in(&dri, &sys));
        let add = |node: &str, vendor: &str| {
            std::fs::write(dri.join(node), b"").unwrap();
            let device = sys.join(node).join("device");
            std::fs::create_dir_all(&device).unwrap();
            std::fs::write(device.join("vendor"), format!("{vendor}\n")).unwrap();
        };
        add("card0", "0x8086");
        add("renderD128", "0x1002");
        assert!(!intel_gpu_in(&dri, &sys));
        add("renderD129", "0x8086");
        assert!(intel_gpu_in(&dri, &sys));
    }

    #[test]
    fn a_picked_npu_falls_back_to_the_gpu_before_the_cpu() {
        let no_npu = || Some(Some("no npu".into()));
        let why = Some("NPU not used: no npu".to_string());
        assert_eq!(predicted_active_with("npu", None, None), ("npu", None));
        assert_eq!(
            predicted_active_with("npu", no_npu(), None),
            ("gpu", why.clone())
        );
        assert_eq!(
            predicted_active_with("npu", no_npu(), Some(Some("no gpu".into()))),
            ("cpu", why)
        );
    }

    #[test]
    fn a_picked_device_is_followed_only_by_the_ones_after_it() {
        assert_eq!(accelerators("auto"), Some(&["npu", "gpu"][..]));
        assert_eq!(accelerators("npu"), Some(&["npu", "gpu"][..]));
        assert_eq!(accelerators("gpu"), Some(&["gpu"][..]));
        assert_eq!(accelerators("cpu"), Some(&[][..]));
        assert_eq!(accelerators("tpu"), None);
    }

    #[test]
    fn only_a_picked_device_can_be_fallen_back_from() {
        assert!(fell_back("npu", "gpu"));
        assert!(fell_back("gpu", "cpu"));
        assert!(!fell_back("npu", "npu"));
        assert!(!fell_back("auto", "cpu"));
        assert!(!fell_back("cpu", "cpu"));
    }
}
