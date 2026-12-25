#!/usr/bin/env bash
# Install a release on an image-based distro and stream from it: boots the
# distro's own container image with its systemd, makes /usr read-only, and runs
# this script again inside as a normal user (.github/workflows/images.yml).
#
#   scripts/image-smoke.sh quay.io/fedora-ostree-desktops/silverblue:45
#
# VINOOPENEFFECTS_RELEASE_DIR is a directory of release files to install instead
# of the latest release. With no camera the daemon captures its test pattern, so
# this covers GStreamer, the models on the CPU, PipeWire and the virtual camera,
# but not a real webcam, an NPU or the GUI.
set -euo pipefail

frames=60
ctl="$HOME/.local/bin/vinoopeneffects-ctl"

on_host() {
    local image="$1" box="image-smoke-$$" release="${VINOOPENEFFECTS_RELEASE_DIR:-}" mount=() env=()
    if [ -n "$release" ]; then
        mount=(-v "$(realpath "$release"):/release:ro")
        env=(-e VINOOPENEFFECTS_RELEASE_BASE=file:///release)
    fi
    # shellcheck disable=SC2064 # expand now: $box is local
    trap "docker rm -f '$box' >/dev/null" EXIT
    docker image inspect "$image" >/dev/null 2>&1 || docker pull -q "$image"
    docker run -d --name "$box" --privileged --cgroupns=private --tmpfs /run:exec --tmpfs /tmp:exec \
        -v "$(realpath "$0"):/image-smoke.sh:ro" "${mount[@]}" \
        --entrypoint /sbin/init "$image" systemd.unit=multi-user.target >/dev/null
    docker exec "$box" bash -euc '
        touch /run/ostree-booted
        for _ in $(seq 60); do [ -S /run/dbus/system_bus_socket ] && break; sleep 1; done
        mkdir -p /var/home
        useradd -m -d /var/home/tester tester
        mount --bind /usr /usr
        # Busy while a boot-time service still writes there.
        for _ in $(seq 60); do mount -o remount,bind,ro /usr && break; sleep 1; done
        loginctl enable-linger tester
        run=/run/user/$(id -u tester)
        for _ in $(seq 60); do [ -S "$run/bus" ] && exit 0; sleep 1; done
        systemctl --no-pager --failed; exit 1'
    docker exec -u tester -w /var/home/tester -e HOME=/var/home/tester "${env[@]}" "$box" \
        bash -c 'export XDG_RUNTIME_DIR=/run/user/$(id -u); export DBUS_SESSION_BUS_ADDRESS=unix:path=$XDG_RUNTIME_DIR/bus; exec bash /image-smoke.sh'
}

fail() {
    echo "FAIL: $*" >&2
    journalctl --user --no-pager -n 80 >&2 || true
    "$ctl" doctor >&2 || true
    exit 1
}

read_frames() {
    timeout 60 gst-launch-1.0 -q pipewiresrc target-object=vinoopeneffects num-buffers="$frames" \
        ! videoconvert ! video/x-raw,format=RGB ! filesink location="$HOME/frames.rgb"
}

in_image() {
    # shellcheck source=/dev/null
    (. /etc/os-release && echo "== $PRETTY_NAME ${VARIANT_ID:-}")
    ! touch /usr/write-test 2>/dev/null || fail "/usr is writable, so this proves nothing"

    local base="${VINOOPENEFFECTS_RELEASE_BASE:-https://github.com/karanshukla/vinoOpenEffects/releases/latest/download}" bin
    curl -fsSL "$base/install.sh" | bash || fail "install.sh"
    for bin in "$HOME"/.local/bin/vinoopeneffects{,-ctl,-daemon}; do
        ! ldd "$bin" | grep 'not found' || fail "$bin is missing a library"
    done

    systemctl --user start pipewire.socket wireplumber.service || fail "PipeWire"
    # The first call D-Bus-activates the daemon through its systemd unit.
    "$ctl" portrait-blur --on --strength 70 || fail "portrait-blur"
    "$ctl" start || fail "start"
    # A consumer that connects before WirePlumber has the node gets "target not found".
    local try
    for try in 1 2 3 4 5; do
        read_frames && break
        [ "$try" -lt 5 ] || fail "no frames from the virtual camera"
        sleep 2
    done
    [ "$(tr -d '\0' <"$HOME/frames.rgb" | head -c 1000000 | wc -c)" = 1000000 ] || fail "the frames are black"
    "$ctl" status
    # It exits 1 over the missing webcam.
    "$ctl" doctor --json >"$HOME/doctor.json" || true
    "$ctl" doctor || true
    python3 - "$HOME/doctor.json" <<'PY' || fail "doctor"
import json, sys

report = json.load(open(sys.argv[1]))
checks = report["checks"] if isinstance(report, dict) else report
sys.exit(any(c["status"].lower() == "fail" and c["group"] != "camera" for c in checks))
PY
    echo "== streamed $frames frames through the virtual camera"
}

if [ $# -gt 0 ]; then on_host "$1"; else in_image; fi
