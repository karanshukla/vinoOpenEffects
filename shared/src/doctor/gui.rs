use std::path::Path;

use super::types::{Check, Status};

pub struct DistroInfo {
    pub id: String,
    pub id_like: String,
    /// Booted from an rpm-ostree image (`/run/ostree-booted`): Silverblue, Kinoite, Bazzite.
    pub ostree: bool,
    /// `/` is mounted read-only (SteamOS, Vanilla OS): the package manager can't change it.
    pub read_only: bool,
}

pub fn detect_distro(os_release: &str) -> DistroInfo {
    let mut id = String::new();
    let mut id_like = String::new();
    for line in os_release.lines() {
        let line = line.trim();
        if let Some(val) = line.strip_prefix("ID=") {
            id = val.trim_matches('"').to_ascii_lowercase();
        } else if let Some(val) = line.strip_prefix("ID_LIKE=") {
            id_like = val.trim_matches('"').to_ascii_lowercase();
        }
    }
    DistroInfo {
        id,
        id_like,
        ostree: false,
        read_only: false,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Fedora,
    Debian,
    Arch,
    Suse,
    Other,
}

fn family(d: &DistroInfo) -> Family {
    let (id, like) = (d.id.as_str(), d.id_like.as_str());
    let is = |name: &str| id == name || like.split_whitespace().any(|l| l == name);
    if is("fedora") || is("rhel") || is("centos") {
        Family::Fedora
    } else if is("debian") || is("ubuntu") {
        Family::Debian
    } else if is("arch") {
        Family::Arch
    } else if id.starts_with("opensuse") || is("suse") || is("opensuse") {
        Family::Suse
    } else {
        Family::Other
    }
}

/// openSUSE's image-based editions, where zypper can't change the read-only root.
fn transactional_suse(d: &DistroInfo) -> bool {
    ["microos", "aeon", "kalpa"]
        .iter()
        .any(|name| d.id.contains(name))
}

/// One GStreamer element and the package that ships it in each distro family.
pub struct GstPlugin {
    pub element: &'static str,
    /// Plugin file name, for the fallback probe when `gst-inspect-1.0` isn't installed.
    pub file: &'static str,
    fedora: &'static str,
    debian: &'static str,
    arch: &'static str,
    suse: &'static str,
}

pub const APP_SINK: GstPlugin = GstPlugin {
    element: "appsink",
    file: "libgstapp.so",
    fedora: "gstreamer1-plugins-base",
    debian: "gstreamer1.0-plugins-base",
    arch: "gst-plugins-base",
    suse: "gstreamer-plugins-base",
};

pub const PIPEWIRE_SRC: GstPlugin = GstPlugin {
    element: "pipewiresrc",
    file: "libgstpipewire.so",
    fedora: "pipewire-gstreamer",
    debian: "gstreamer1.0-pipewire",
    arch: "gst-plugin-pipewire",
    suse: "gstreamer-plugin-pipewire",
};

/// The webcam source. The same package has `jpegdec`, for cameras that send MJPEG.
pub const V4L2_SRC: GstPlugin = GstPlugin {
    element: "v4l2src",
    file: "libgstvideo4linux2.so",
    fedora: "gstreamer1-plugins-good",
    debian: "gstreamer1.0-plugins-good",
    arch: "gst-plugins-good",
    suse: "gstreamer-plugins-good",
};

/// The package that provides `plugin` on this distro, and the command that installs it.
pub fn package_remedy(plugin: &GstPlugin, distro: Option<&DistroInfo>) -> (String, String) {
    let Some(d) = distro else {
        return generic_remedy(plugin);
    };
    // Endless, Vanilla OS and SteamOS look like Debian or Arch, but apt and pacman can't change the image.
    let image = d.ostree || d.read_only;
    match family(d) {
        Family::Fedora if d.ostree => (
            plugin.fedora.into(),
            format!("rpm-ostree install {}, then reboot", plugin.fedora),
        ),
        Family::Fedora if image => image_remedy(plugin.fedora),
        Family::Fedora => (
            plugin.fedora.into(),
            format!("sudo dnf install {}", plugin.fedora),
        ),
        Family::Debian if image => image_remedy(plugin.debian),
        Family::Debian => (
            plugin.debian.into(),
            format!("sudo apt install {}", plugin.debian),
        ),
        Family::Arch if image => image_remedy(plugin.arch),
        Family::Arch => (
            plugin.arch.into(),
            format!("sudo pacman -S {}", plugin.arch),
        ),
        Family::Suse if transactional_suse(d) || image => (
            plugin.suse.into(),
            format!(
                "sudo transactional-update pkg install {}, then reboot",
                plugin.suse
            ),
        ),
        Family::Suse => (
            plugin.suse.into(),
            format!("sudo zypper install {}", plugin.suse),
        ),
        Family::Other => generic_remedy(plugin),
    }
}

fn image_remedy(pkg: &str) -> (String, String) {
    (
        pkg.into(),
        format!("install {pkg} using your image's package tool"),
    )
}

fn generic_remedy(plugin: &GstPlugin) -> (String, String) {
    (
        format!("the GStreamer plugin that provides {}", plugin.element),
        format!(
            "install your distro's package for {} ({} on Fedora, {} on Debian/Ubuntu)",
            plugin.element, plugin.fedora, plugin.debian
        ),
    )
}

pub fn app_sink_verdict(sink_found: bool, distro: Option<&DistroInfo>) -> Check {
    if sink_found {
        Check::new(
            "gui",
            "sink",
            Status::Ok,
            "appsink element available for live preview",
            None,
        )
    } else {
        let (pkg, cmd) = package_remedy(&APP_SINK, distro);
        Check::new(
            "gui",
            "sink",
            Status::Fail,
            format!("appsink element missing (needs {pkg}); live preview cannot render frames"),
            Some(cmd),
        )
    }
}

/// The GUI preview reads the virtual camera with `pipewiresrc`; some distros package it apart from PipeWire.
pub fn pipewire_src_verdict(found: bool, distro: Option<&DistroInfo>) -> Check {
    if found {
        Check::new(
            "gui",
            "pipewiresrc",
            Status::Ok,
            "pipewiresrc element available for live preview",
            None,
        )
    } else {
        let (pkg, cmd) = package_remedy(&PIPEWIRE_SRC, distro);
        Check::new(
            "gui",
            "pipewiresrc",
            Status::Fail,
            format!(
                "pipewiresrc element missing (needs {pkg}); the live preview cannot read the virtual camera"
            ),
            Some(cmd),
        )
    }
}

/// The daemon opens the webcam with `v4l2src`; openSUSE Kalpa's image doesn't ship it.
pub fn v4l2_src_verdict(found: bool, distro: Option<&DistroInfo>) -> Check {
    if found {
        Check::new(
            "pipeline",
            "capture",
            Status::Ok,
            "v4l2src element available to open the webcam",
            None,
        )
    } else {
        let (pkg, cmd) = package_remedy(&V4L2_SRC, distro);
        Check::new(
            "pipeline",
            "capture",
            Status::Fail,
            format!("v4l2src element missing (needs {pkg}); the daemon cannot open a webcam"),
            Some(cmd),
        )
    }
}

pub fn probe_v4l2_src() -> bool {
    probe_gst_plugin(&V4L2_SRC)
}

pub fn probe_app_sink() -> bool {
    probe_gst_plugin(&APP_SINK)
}

pub fn probe_pipewire_src() -> bool {
    probe_gst_plugin(&PIPEWIRE_SRC)
}

fn probe_gst_plugin(plugin: &GstPlugin) -> bool {
    use std::process::Command;

    if Command::new("gst-inspect-1.0")
        .arg(plugin.element)
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
    {
        return true;
    }

    let plugin_dirs = [
        "/usr/lib64/gstreamer-1.0",
        "/usr/lib/gstreamer-1.0",
        "/usr/lib/x86_64-linux-gnu/gstreamer-1.0",
        "/usr/lib/aarch64-linux-gnu/gstreamer-1.0",
        "/usr/local/lib/gstreamer-1.0",
    ];
    plugin_dirs
        .iter()
        .any(|dir| Path::new(dir).join(plugin.file).exists())
}

pub fn probe_distro() -> Option<DistroInfo> {
    std::fs::read_to_string("/etc/os-release")
        .or_else(|_| std::fs::read_to_string("/usr/lib/os-release"))
        .ok()
        .map(|c| DistroInfo {
            ostree: Path::new("/run/ostree-booted").exists(),
            read_only: std::fs::read_to_string("/proc/self/mounts")
                .is_ok_and(|m| root_read_only(&m)),
            ..detect_distro(&c)
        })
}

/// Whether `/proc/self/mounts` has `/` mounted `ro` (the last `/` entry is the one in effect).
fn root_read_only(mounts: &str) -> bool {
    mounts
        .lines()
        .rev()
        .filter_map(|line| {
            let mut fields = line.split_whitespace().skip(1);
            (fields.next() == Some("/"))
                .then(|| fields.nth(1))
                .flatten()
        })
        .next()
        .is_some_and(|opts| opts.split(',').any(|o| o == "ro"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_distro_detection() {
        let fedora = "NAME=\"Fedora Linux\"\nID=fedora\nVERSION_ID=41\n";
        let info = detect_distro(fedora);
        assert_eq!(info.id, "fedora");

        let ubuntu = "NAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=debian\n";
        let info = detect_distro(ubuntu);
        assert_eq!(info.id, "ubuntu");
        assert_eq!(info.id_like, "debian");
    }

    #[test]
    fn test_app_sink_verdict_fedora_names_gstreamer1_plugins_base() {
        let distro = DistroInfo {
            id: "fedora".into(),
            id_like: "".into(),
            ostree: false,
            read_only: false,
        };
        let c = app_sink_verdict(false, Some(&distro));
        assert_eq!(c.status, Status::Fail);
        assert!(c.detail.contains("gstreamer1-plugins-base"));
        assert_eq!(
            c.fix,
            Some("sudo dnf install gstreamer1-plugins-base".into())
        );
    }

    #[test]
    fn test_app_sink_verdict_ubuntu_names_pkg() {
        let distro = DistroInfo {
            id: "ubuntu".into(),
            id_like: "debian".into(),
            ostree: false,
            read_only: false,
        };
        let c = app_sink_verdict(false, Some(&distro));
        assert_eq!(c.status, Status::Fail);
        assert!(c.detail.contains("gstreamer1.0-plugins-base"));
        assert_eq!(
            c.fix,
            Some("sudo apt install gstreamer1.0-plugins-base".into())
        );
    }

    fn distro(os_release: &str, ostree: bool) -> DistroInfo {
        DistroInfo {
            ostree,
            ..detect_distro(os_release)
        }
    }

    #[test]
    fn image_based_debian_and_arch_get_no_apt_or_pacman() {
        let endless = distro("ID=endless\nID_LIKE=debian\n", true);
        let (pkg, cmd) = package_remedy(&PIPEWIRE_SRC, Some(&endless));
        assert_eq!(pkg, "gstreamer1.0-pipewire");
        assert_eq!(
            cmd,
            "install gstreamer1.0-pipewire using your image's package tool"
        );
        let steamos = DistroInfo {
            read_only: true,
            ..distro("ID=steamos\nID_LIKE=arch\n", false)
        };
        assert_eq!(
            package_remedy(&APP_SINK, Some(&steamos)).1,
            "install gst-plugins-base using your image's package tool"
        );
        let suse = DistroInfo {
            read_only: true,
            ..distro(
                "ID=\"opensuse-slowroll\"\nID_LIKE=\"suse opensuse\"\n",
                false,
            )
        };
        assert!(
            package_remedy(&APP_SINK, Some(&suse))
                .1
                .starts_with("sudo transactional-update pkg install")
        );
    }

    #[test]
    fn root_read_only_reads_the_last_root_mount() {
        assert!(root_read_only(
            "/dev/sda3 / btrfs rw,relatime 0 0\n/dev/sda3 / btrfs ro,relatime 0 0\n"
        ));
        assert!(!root_read_only(
            "/dev/vda1 / ext4 rw,relatime 0 0\nproc /proc proc ro,nosuid 0 0\n"
        ));
        assert!(!root_read_only(""));
    }

    #[test]
    fn atomic_fedora_layers_with_rpm_ostree() {
        let kinoite = distro("ID=fedora\nVARIANT_ID=kinoite\n", true);
        let (_, cmd) = package_remedy(&APP_SINK, Some(&kinoite));
        assert_eq!(
            cmd,
            "rpm-ostree install gstreamer1-plugins-base, then reboot"
        );
        let bazzite = distro("ID=bazzite\nID_LIKE=\"fedora\"\n", true);
        let (_, cmd) = package_remedy(&PIPEWIRE_SRC, Some(&bazzite));
        assert_eq!(cmd, "rpm-ostree install pipewire-gstreamer, then reboot");
    }

    #[test]
    fn a_missing_webcam_source_fails_and_names_plugins_good() {
        assert_eq!(v4l2_src_verdict(true, None).status, Status::Ok);
        let kalpa = distro("ID=\"opensuse-kalpa\"\nID_LIKE=\"suse opensuse\"\n", false);
        let c = v4l2_src_verdict(false, Some(&kalpa));
        assert_eq!(c.status, Status::Fail);
        assert_eq!(
            c.fix.as_deref(),
            Some("sudo transactional-update pkg install gstreamer-plugins-good, then reboot")
        );
    }

    #[test]
    fn opensuse_names_plugins_base_and_transactional_update_on_aeon() {
        let tw = distro(
            "ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n",
            false,
        );
        let (pkg, cmd) = package_remedy(&APP_SINK, Some(&tw));
        assert_eq!(pkg, "gstreamer-plugins-base");
        assert_eq!(cmd, "sudo zypper install gstreamer-plugins-base");
        let aeon = distro("ID=\"opensuse-aeon\"\nID_LIKE=\"suse opensuse\"\n", false);
        let (_, cmd) = package_remedy(&PIPEWIRE_SRC, Some(&aeon));
        assert_eq!(
            cmd,
            "sudo transactional-update pkg install gstreamer-plugin-pipewire, then reboot"
        );
    }

    #[test]
    fn arch_and_debian_name_their_pipewire_plugin() {
        let arch = distro("ID=arch\n", false);
        assert_eq!(
            package_remedy(&PIPEWIRE_SRC, Some(&arch)).1,
            "sudo pacman -S gst-plugin-pipewire"
        );
        let pop = distro("ID=pop\nID_LIKE=\"ubuntu debian\"\n", false);
        assert_eq!(
            package_remedy(&PIPEWIRE_SRC, Some(&pop)).1,
            "sudo apt install gstreamer1.0-pipewire"
        );
    }

    #[test]
    fn unknown_distro_names_the_element_not_a_package_manager() {
        let void = distro("ID=void\n", false);
        let (_, cmd) = package_remedy(&APP_SINK, Some(&void));
        assert!(cmd.contains("appsink"), "{cmd}");
        assert!(!cmd.starts_with("sudo"), "{cmd}");
    }

    #[test]
    fn pipewire_src_verdict_fails_with_a_fix() {
        assert_eq!(pipewire_src_verdict(true, None).status, Status::Ok);
        let c = pipewire_src_verdict(false, Some(&distro("ID=fedora\n", false)));
        assert_eq!(c.status, Status::Fail);
        assert_eq!(
            c.fix.as_deref(),
            Some("sudo dnf install pipewire-gstreamer")
        );
    }

    #[test]
    fn test_app_sink_verdict_ok() {
        let c = app_sink_verdict(true, None);
        assert_eq!(c.status, Status::Ok);
    }
}
