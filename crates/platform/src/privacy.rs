//! Microphone and webcam privacy indicator detection on Linux (ALSA fast-path + PipeWire + `/dev/video*`).
use crate::Post;
use std::os::unix::fs::MetadataExt;
use std::process::{Command, Stdio};
use std::time::Duration;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InUse {
    pub microphone: Vec<String>,
    pub camera: Vec<String>,
}

/// System boot Unix timestamp in seconds (from `/proc/stat`).
pub fn boot() -> u64 {
    std::fs::read_to_string("/proc/stat")
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("btime ")?.trim().parse::<u64>().ok())
        })
        .unwrap_or(0)
}

/// Whether another program is currently capturing/sharing the screen via PipeWire.
pub fn shared() -> bool {
    let Ok(out) = Command::new("pw-dump").stderr(Stdio::null()).output() else { return false };
    if !out.status.success() {
        return false;
    }
    let Ok(vals) = serde_json::from_slice::<Vec<serde_json::Value>>(&out.stdout) else { return false };
    vals.iter().any(|v| {
        let props = &v["info"]["props"];
        let media_class = props["media.class"].as_str().unwrap_or("");
        let state = v["info"]["state"].as_str().unwrap_or("");
        let name = props["node.name"].as_str().unwrap_or("").to_ascii_lowercase();
        state == "running" && media_class == "Stream/Input/Video" && (name.contains("screen") || name.contains("xdg-desktop-portal") || name.contains("obs") || name.contains("discord") || name.contains("zoom") || name.contains("meet"))
    })
}

/// Zero-spawn check of ALSA capture substreams in `/proc/asound`.
/// Returns `true` immediately when any onboard/USB/PCI microphone is actively recording.
fn any_alsa_capture_running() -> bool {
    let Ok(cards) = std::fs::read_dir("/proc/asound") else { return false };
    for card in cards.flatten() {
        let name = card.file_name();
        if !name.to_string_lossy().starts_with("card") {
            continue;
        }
        let Ok(pcms) = std::fs::read_dir(card.path()) else { continue };
        for pcm in pcms.flatten() {
            let pname = pcm.file_name();
            let ps = pname.to_string_lossy();
            if !ps.starts_with("pcm") || !ps.ends_with('c') {
                continue;
            }
            let Ok(subs) = std::fs::read_dir(pcm.path()) else { continue };
            for sub in subs.flatten() {
                if !sub.file_name().to_string_lossy().starts_with("sub") {
                    continue;
                }
                if let Ok(status) = std::fs::read_to_string(sub.path().join("status")) {
                    if status.contains("RUNNING") {
                        return true;
                    }
                }
            }
        }
    }
    false
}

fn has_video_device() -> bool {
    let Ok(devs) = std::fs::read_dir("/dev") else { return false };
    devs.flatten().any(|e| e.file_name().to_string_lossy().starts_with("video"))
}

fn active_mic() -> Vec<String> {
    let Ok(out) = Command::new("pw-dump").stderr(Stdio::null()).output() else { return vec![] };
    if !out.status.success() {
        return vec![];
    }
    let Ok(vals) = serde_json::from_slice::<Vec<serde_json::Value>>(&out.stdout) else { return vec![] };
    let mut apps = vec![];
    for v in vals {
        let props = &v["info"]["props"];
        let media_class = props["media.class"].as_str().unwrap_or("");
        let state = v["info"]["state"].as_str().unwrap_or("");
        if media_class == "Stream/Input/Audio" && state == "running" {
            let name = props["application.name"]
                .as_str()
                .or_else(|| props["node.name"].as_str())
                .unwrap_or("Audio Input")
                .to_string();
            if !apps.contains(&name) {
                apps.push(name);
            }
        }
    }
    apps
}

fn active_camera() -> Vec<String> {
    if !has_video_device() {
        return vec![];
    }
    let mut apps = vec![];
    let Ok(procs) = std::fs::read_dir("/proc") else { return apps };
    let my_pid = std::process::id();
    let my_uid = unsafe { libc::geteuid() };
    for e in procs.flatten() {
        let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else { continue };
        if pid == my_pid {
            continue;
        }
        // Skip processes owned by other users (whose `/proc/<pid>/fd` is unreadable anyway).
        if e.metadata().is_ok_and(|m| m.uid() != my_uid) {
            continue;
        }
        let Ok(fds) = std::fs::read_dir(format!("/proc/{pid}/fd")) else { continue };
        let using = fds.flatten().any(|fd| {
            std::fs::read_link(fd.path()).is_ok_and(|t| t.to_string_lossy().starts_with("/dev/video"))
        });
        if using {
            if let Some(exe) = crate::util::process_path(pid) {
                if !apps.contains(&exe) {
                    apps.push(exe);
                }
            }
        }
    }
    apps
}

pub fn watch(post: Post<InUse>) {
    crate::util::thread("privacy", move || {
        let mut last = InUse::default();
        let mut tick = 0u32;
        loop {
            // Only spawn `pw-dump` when ALSA reports active capture, when a mic was already active,
            // or every 18 s (3 ticks) as a low-overhead fallback for Bluetooth/virtual PipeWire mics.
            let check_pw = any_alsa_capture_running() || !last.microphone.is_empty() || tick % 3 == 0;
            let microphone = if check_pw { active_mic() } else { Vec::new() };
            let camera = active_camera();
            let now = InUse { microphone, camera };
            if now != last {
                last = now.clone();
                post(now);
            }
            tick = tick.wrapping_add(1);
            std::thread::sleep(Duration::from_secs(6));
        }
    });
}
