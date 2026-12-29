//! Wi-Fi hotspot control via NetworkManager (`nmcli`).
use std::process::{Command, Stdio};

pub const PAGE: &str = "ms-settings:network-mobilehotspot";

fn has_wifi_device() -> bool {
    Command::new("nmcli")
        .env("LC_ALL", "C")
        .args(["-t", "-f", "TYPE", "device"])
        .stderr(Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).lines().any(|l| l.trim() == "wifi"))
}

fn active_hotspot() -> Option<String> {
    let out = Command::new("nmcli")
        .env("LC_ALL", "C")
        .args(["-t", "-f", "NAME,TYPE,DEVICE", "connection", "show", "--active"])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let parts: Vec<&str> = line.split(':').collect();
        if parts.len() >= 3 && parts[parts.len() - 2] == "802-11-wireless" {
            let name = parts[..parts.len() - 2].join(":");
            let mode = Command::new("nmcli")
                .env("LC_ALL", "C")
                .args(["-g", "802-11-wireless.mode", "connection", "show", &name])
                .stderr(Stdio::null())
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default();
            if mode == "ap" || name.eq_ignore_ascii_case("Hotspot") {
                return Some(name);
            }
        }
    }
    None
}

/// `None` when there is no Wi-Fi radio capable of sharing a connection.
pub fn get() -> Option<bool> {
    if !has_wifi_device() {
        return None;
    }
    Some(active_hotspot().is_some())
}

pub fn switch(on: bool) -> bool {
    if on {
        Command::new("nmcli")
            .env("LC_ALL", "C")
            .args(["device", "wifi", "hotspot"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    } else if let Some(name) = active_hotspot() {
        Command::new("nmcli")
            .env("LC_ALL", "C")
            .args(["connection", "down", "id", &name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    } else {
        true
    }
}
