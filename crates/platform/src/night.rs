//! Night Light status and toggle on GNOME / Zorin OS via `gsettings`.
use std::process::{Command, Stdio};

pub fn get() -> Option<bool> {
    let out = Command::new("gsettings")
        .args(["get", "org.gnome.settings-daemon.plugins.color", "night-light-enabled"])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    match String::from_utf8_lossy(&out.stdout).trim() {
        "true" => Some(true),
        "false" => Some(false),
        _ => None,
    }
}

pub fn switch(on: bool) {
    let _ = Command::new("gsettings")
        .args([
            "set",
            "org.gnome.settings-daemon.plugins.color",
            "night-light-enabled",
            if on { "true" } else { "false" },
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}
