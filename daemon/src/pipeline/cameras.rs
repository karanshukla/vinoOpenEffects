use std::io::Write;
use std::process::{Command, Stdio};

use anyhow::{Context, Result, anyhow, ensure};
use gst::prelude::*;
use gstreamer as gst;
use serde::{Deserialize, Serialize};
use tracing::warn;

use super::PipelineFormat;
use super::probe::PIPEWIRE_NODE_NAME;

/// Runs the daemon as [`print_cameras`] instead.
pub const LIST_CAMERAS_ARG: &str = "--list-cameras";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraInfo {
    /// The stable id saved as `app.camera.selected`: PipeWire's `node.name`,
    /// or `/dev/videoN`.
    pub id: String,
    pub name: String,
    pub path: String,
    pub api: String,
    /// The mode the virtual camera should advertise for it, when its caps say.
    pub format: Option<PipelineFormat>,
}

/// The cameras present now, listed by a child process. PipeWire's GStreamer
/// plugin (seen in 1.6.2 and 1.6.12) leaves node listeners behind when a device
/// monitor stops, and the next node change crashes the process; one left
/// running keeps listing unplugged cameras. The child exits without stopping
/// its monitor.
pub fn enumerate() -> Vec<CameraInfo> {
    list_in_child().unwrap_or_else(|err| {
        warn!("could not list cameras: {err:#}");
        Vec::new()
    })
}

fn list_in_child() -> Result<Vec<CameraInfo>> {
    // Not `current_exe()`: that path is gone once an upgrade replaces the binary.
    let out = Command::new("/proc/self/exe")
        .arg(LIST_CAMERAS_ARG)
        .stdin(Stdio::null())
        .stderr(Stdio::inherit())
        .output()
        .context("start the camera lister")?;
    ensure!(out.status.success(), "camera lister: {}", out.status);
    serde_json::from_slice(&out.stdout).context("read the camera list")
}

/// The [`LIST_CAMERAS_ARG`] child: print the cameras as JSON and exit.
pub fn print_cameras() -> Result<()> {
    gst::init()?;
    let monitor = gst::DeviceMonitor::new();
    let _ = monitor.add_filter(Some("Video/Source"), None);
    monitor.start().context("DeviceMonitor start failed")?;
    let cameras = dedup(
        monitor
            .devices()
            .iter()
            .filter_map(device_to_info)
            .collect(),
    );
    let mut stdout = std::io::stdout().lock();
    serde_json::to_writer(&mut stdout, &cameras)?;
    stdout.flush()?;
    // Dropping the monitor would stop it (see `enumerate`).
    std::process::exit(0)
}

pub fn autodetect() -> Option<CameraInfo> {
    pick_default_camera(enumerate())
}

fn pick_default_camera(cameras: Vec<CameraInfo>) -> Option<CameraInfo> {
    if cameras.is_empty() {
        return None;
    }

    let mut best: Option<(usize, bool, usize, u32)> = None;
    for (idx, camera) in cameras.iter().enumerate() {
        let matched = heuristic_match(camera);
        let video_num = video_device_number(&camera.path)
            .or_else(|| video_device_number(&camera.id))
            .unwrap_or(u32::MAX);
        let key = (
            matched.unwrap_or(0),
            matched.is_some(),
            usize::MAX - idx,
            u32::MAX - video_num,
        );
        if best.is_none_or(|current| key > current) {
            best = Some(key);
        }
    }

    let best_key = best?;
    cameras
        .into_iter()
        .enumerate()
        .find(|(idx, camera)| {
            let matched = heuristic_match(camera);
            let video_num = video_device_number(&camera.path)
                .or_else(|| video_device_number(&camera.id))
                .unwrap_or(u32::MAX);
            (
                matched.unwrap_or(0),
                matched.is_some(),
                usize::MAX - *idx,
                u32::MAX - video_num,
            ) == best_key
        })
        .map(|(_, camera)| camera)
}

fn heuristic_match(camera: &CameraInfo) -> Option<usize> {
    const NEEDLES: [&str; 4] = ["front", "integrated", "built-in", "camera"];
    let haystack = format!("{} {} {}", camera.name, camera.id, camera.path).to_lowercase();
    NEEDLES
        .iter()
        .any(|needle| haystack.contains(needle))
        .then_some(camera.name.len())
}

fn video_device_number(path: &str) -> Option<u32> {
    path.strip_prefix("/dev/video")?.parse().ok()
}

/// The mode the virtual camera advertises, from the camera's caps (without
/// opening it). The capture pipeline pins it on the source, so frames are
/// never rescaled. Preference order:
/// 1. the default mode (1280x720) if the camera supports it natively
/// 2. the mode with the area closest to the default, among modes >= 24 fps
/// 3. the mode with the area closest to the default, regardless of fps
fn preferred_format(caps: &gst::Caps) -> Option<PipelineFormat> {
    let mut modes: Vec<(u32, u32, i32)> = Vec::new();
    for s in caps.iter() {
        let name = s.name().as_str();
        if name != "video/x-raw" && name != "image/jpeg" {
            continue;
        }
        let (Ok(w), Ok(h)) = (s.get::<i32>("width"), s.get::<i32>("height")) else {
            continue;
        };
        if w <= 0 || h <= 0 {
            continue;
        }
        let fps = best_fps(s);
        if fps <= 0 {
            continue;
        }
        match modes
            .iter_mut()
            .find(|(mw, mh, _)| *mw == w as u32 && *mh == h as u32)
        {
            Some(m) if better_fps(fps, m.2) => m.2 = fps,
            Some(_) => {}
            None => modes.push((w as u32, h as u32, fps)),
        }
    }
    if modes.is_empty() {
        return None;
    }

    let target_area = (super::WIDTH * super::HEIGHT) as i64;
    let pick = |candidates: &[(u32, u32, i32)]| -> Option<(u32, u32, i32)> {
        candidates
            .iter()
            .min_by_key(|(w, h, _)| ((*w as i64 * *h as i64) - target_area).abs())
            .copied()
    };

    let smooth: Vec<_> = modes.iter().copied().filter(|(_, _, f)| *f >= 24).collect();
    let (width, height, fps) = pick(&smooth).or_else(|| pick(&modes))?;
    Some(PipelineFormat { width, height, fps })
}

/// Pick the structure's frame rate closest to 30 fps (handles fixed fractions,
/// lists of fractions, and ranges).
fn best_fps(s: &gst::StructureRef) -> i32 {
    fn frac_to_fps(f: gst::Fraction) -> i32 {
        if f.denom() <= 0 {
            return 0;
        }
        ((f.numer() as f64 / f.denom() as f64).round() as i32).clamp(0, 120)
    }

    if let Ok(f) = s.get::<gst::Fraction>("framerate") {
        return frac_to_fps(f);
    }
    if let Ok(list) = s.get::<gst::List>("framerate") {
        let mut best = 0;
        for v in list.iter() {
            if let Ok(f) = v.get::<gst::Fraction>() {
                let fps = frac_to_fps(f);
                if better_fps(fps, best) {
                    best = fps;
                }
            }
        }
        return best;
    }
    if let Ok(range) = s.get::<gst::FractionRange>("framerate") {
        let max = frac_to_fps(range.max());
        return max.min(super::FPS);
    }
    0
}

/// `a` beats `b` if it is closer to the 30 fps sweet spot (ties -> lower rate).
fn better_fps(a: i32, b: i32) -> bool {
    let d = |f: i32| (f - super::FPS).abs();
    d(a) < d(b) || (d(a) == d(b) && a < b)
}

/// A source element for `info`, built by hand rather than with
/// `gst::Device::create_element` so `target-object` is the stable `node.name`,
/// not a serial that changes when the node is recreated.
pub fn build_source_for(info: &CameraInfo) -> Result<gst::Element> {
    match info.api.as_str() {
        "pipewire" => {
            if gst::ElementFactory::find("pipewiresrc").is_none() {
                return Err(anyhow!("pipewiresrc plugin missing"));
            }
            gst::ElementFactory::make("pipewiresrc")
                .property("target-object", info.id.as_str())
                .build()
                .context("create pipewiresrc")
        }
        "v4l2" => {
            if gst::ElementFactory::find("v4l2src").is_none() {
                return Err(anyhow!("v4l2src plugin missing"));
            }
            let device_path = if info.path.is_empty() {
                info.id.as_str()
            } else {
                info.path.as_str()
            };
            gst::ElementFactory::make("v4l2src")
                .property("device", device_path)
                .property("extra-controls", fixed_framerate_controls())
                .build()
                .context("create v4l2src")
        }
        other => Err(anyhow!("unknown camera api: {other}")),
    }
}

/// Controls `v4l2src` applies when it opens the camera. Another app can leave
/// `exposure_dynamic_framerate` on (the driver default is off), letting
/// auto-exposure drop the frame rate in dim light; Chrome resets it on open
/// too. A camera without the control just logs a GStreamer warning.
fn fixed_framerate_controls() -> gst::Structure {
    gst::Structure::builder("controls")
        .field("exposure_dynamic_framerate", 0i32)
        .build()
}

fn device_to_info(device: &gst::Device) -> Option<CameraInfo> {
    let props = device.properties()?;

    let node_name = props.get::<String>("node.name").ok();
    if node_name.as_deref() == Some(PIPEWIRE_NODE_NAME) {
        return None;
    }

    let device_api = props.get::<String>("device.api").ok().unwrap_or_default();
    let v4l2_path = props
        .get::<String>("api.v4l2.path")
        .ok()
        .or_else(|| props.get::<String>("device.path").ok())
        .unwrap_or_default();

    let display = device.display_name().to_string();
    let description = props
        .get::<String>("node.description")
        .ok()
        .or_else(|| props.get::<String>("node.nick").ok())
        .unwrap_or(display);

    let (api, id, path) = if device_api == "v4l2" && !v4l2_path.is_empty() {
        // v4l2src needs no PipeWire camera-access grant, whichever provider found the device.
        (String::from("v4l2"), v4l2_path.clone(), v4l2_path)
    } else if let Some(name) = node_name.clone() {
        (String::from("pipewire"), name, v4l2_path)
    } else if !v4l2_path.is_empty() {
        (String::from("v4l2"), v4l2_path.clone(), v4l2_path)
    } else {
        return None;
    };

    Some(CameraInfo {
        id,
        name: description,
        path,
        api,
        format: device.caps().as_ref().and_then(preferred_format),
    })
}

/// Collapse cameras both device providers found (same non-empty `path`),
/// keeping the v4l2 entry: `pipewiresrc` needs a portal-granted camera
/// permission (`target not found` without it), `v4l2src` doesn't.
fn dedup(mut cams: Vec<CameraInfo>) -> Vec<CameraInfo> {
    cams.sort_by(|a, b| {
        let rank = |c: &CameraInfo| match c.api.as_str() {
            "v4l2" => 0,
            "pipewire" => 1,
            _ => 2,
        };
        rank(a).cmp(&rank(b)).then(a.id.cmp(&b.id))
    });
    let mut seen_paths: Vec<String> = Vec::new();
    let mut seen_ids: Vec<String> = Vec::new();
    cams.retain(|c| {
        if seen_ids.iter().any(|i| i == &c.id) {
            return false;
        }
        if !c.path.is_empty() && seen_paths.iter().any(|p| p == &c.path) {
            return false;
        }
        seen_ids.push(c.id.clone());
        if !c.path.is_empty() {
            seen_paths.push(c.path.clone());
        }
        true
    });
    cams
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cam(id: &str, name: &str, path: &str) -> CameraInfo {
        CameraInfo {
            id: id.into(),
            name: name.into(),
            path: path.into(),
            api: "v4l2".into(),
            format: None,
        }
    }

    #[test]
    fn default_camera_prefers_integrated_camera_names() {
        let picked = pick_default_camera(vec![
            cam("/dev/video8", "HDMI Capture", "/dev/video8"),
            cam("/dev/video2", "Integrated Camera", "/dev/video2"),
        ])
        .unwrap();

        assert_eq!(picked.path, "/dev/video2");
    }

    #[test]
    fn default_camera_tie_breaks_by_lowest_video_number() {
        let picked = pick_default_camera(vec![
            cam("/dev/video4", "USB Camera", "/dev/video4"),
            cam("/dev/video1", "Front Camera", "/dev/video1"),
        ])
        .unwrap();

        assert_eq!(picked.path, "/dev/video1");
    }

    #[test]
    fn default_camera_falls_back_to_enumeration_order() {
        let picked = pick_default_camera(vec![
            cam("/dev/video4", "Capture Card", "/dev/video4"),
            cam("/dev/video1", "DeckLink Input", "/dev/video1"),
        ])
        .unwrap();

        assert_eq!(picked.path, "/dev/video4");
    }
}
