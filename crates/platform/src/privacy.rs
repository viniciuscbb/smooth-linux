//! Microphone and webcam privacy indicator detection on Linux (PipeWire + `/dev/video*`).
use crate::Post;
use std::process::{Command, Stdio};
use std::time::Duration;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InUse {
    pub microphone: Vec<String>,
    pub camera: Vec<String>,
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
    let mut apps = vec![];
    let Ok(procs) = std::fs::read_dir("/proc") else { return apps };
    let my_pid = std::process::id();
    for e in procs.flatten() {
        let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else { continue };
        if pid == my_pid {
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
        loop {
            let now = InUse { microphone: active_mic(), camera: active_camera() };
            if now != last {
                last = now.clone();
                post(now);
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    });
}
