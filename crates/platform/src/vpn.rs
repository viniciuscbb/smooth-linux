//! VPN connections configured in NetworkManager (`nmcli`): list and connect/disconnect.
use std::process::{Command, Stdio};

pub const PAGE: &str = "ms-settings:network-vpn";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Vpn {
    pub name: String,
    pub connected: bool,
}

pub fn list() -> Vec<Vpn> {
    let out = Command::new("nmcli")
        .env("LC_ALL", "C")
        .args(["-t", "-f", "NAME,TYPE,STATE", "connection", "show"])
        .stderr(Stdio::null())
        .output();
    let Ok(out) = out else { return vec![] };
    if !out.status.success() {
        return vec![];
    }
    let mut vpns = vec![];
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let parts: Vec<&str> = line.split(':').collect();
        if parts.len() < 3 {
            continue;
        }
        let kind = parts[parts.len() - 2];
        let state = parts[parts.len() - 1];
        if !matches!(kind, "vpn" | "wireguard") {
            continue;
        }
        let name = parts[..parts.len() - 2].join(":");
        let connected = state.eq_ignore_ascii_case("activated") || state.eq_ignore_ascii_case("activating");
        if !name.is_empty() {
            vpns.push(Vpn { name, connected });
        }
    }
    vpns
}

pub fn switch(name: &str, on: bool) -> bool {
    let action = if on { "up" } else { "down" };
    Command::new("nmcli")
        .env("LC_ALL", "C")
        .args(["connection", action, "id", name])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}
