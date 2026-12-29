//! Wi-Fi, Ethernet and Bluetooth via `nmcli` and `bluetoothctl`.
//!
//! Forces `LC_ALL=C` on every `nmcli` / `bluetoothctl` call so localized desktops (PT-BR, ES, etc.)
//! parse cleanly, posts network status before probing BlueZ, and watches `nmcli monitor` so
//! boot-time DHCP / Wi-Fi association and cable plug/unplug update immediately.
use crate::Post;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wifi {
    pub ssid: String,
    pub signal: u32,
    pub secure: bool,
    pub known: bool,
    pub connected: bool,
    pub profile: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bluetooth {
    pub name: String,
    pub connected: bool,
    pub battery: Option<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Net {
    pub online: bool,
    pub name: String,
    pub wireless: bool,
    pub bars: u8,
    pub wifi: Option<bool>,
    pub scanning: bool,
    pub bluetooth: Option<bool>,
    pub networks: Vec<Wifi>,
    pub blocked: bool,
    pub failed: Option<String>,
    pub devices: Vec<Bluetooth>,
}

pub enum Cmd {
    Refresh,
    Scan,
    Devices,
    WifiPower(bool),
    BluetoothPower(bool),
    Connect(String, Option<String>),
    Check(String, u8),
    Disconnect,
}

fn run_out(cmd: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(cmd)
        .args(args)
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn run_ok(cmd: &str, args: &[&str]) -> bool {
    Command::new(cmd)
        .args(args)
        .env("LC_ALL", "C")
        .env("LANG", "C")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn signal_to_bars(signal: u32) -> u8 {
    match signal {
        0..=15 => 1,
        16..=45 => 2,
        46..=75 => 3,
        _ => 4,
    }
}

/// Split an `nmcli -t` colon-delimited line while respecting `\:` escapes.
fn split_nm_terse(line: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut esc = false;
    for ch in line.chars() {
        if esc {
            cur.push(ch);
            esc = false;
        } else if ch == '\\' {
            esc = true;
        } else if ch == ':' {
            parts.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
    }
    parts.push(cur);
    parts
}

fn is_connected_state(state: &str) -> bool {
    let s = state.trim();
    s.eq_ignore_ascii_case("connected") || s.to_ascii_lowercase().starts_with("connected ")
}

/// Parse `LC_ALL=C nmcli -t -f TYPE,STATE,CONNECTION device` output into `(online, wireless, name, bars)`.
fn parse_nm_devices(out: &str) -> (bool, bool, String, u8) {
    let mut fallback: Option<(bool, String, u8)> = None;
    for line in out.lines() {
        let parts = split_nm_terse(line);
        if parts.len() < 3 || !is_connected_state(&parts[1]) {
            continue;
        }
        let kind = parts[0].trim();
        let conn_name = parts[2].trim();
        match kind {
            "ethernet" => {
                return (true, false, conn_name.to_string(), 4);
            }
            "wifi" => {
                fallback.get_or_insert_with(|| (true, conn_name.to_string(), 3));
            }
            "bridge" | "bond" | "team" | "tun" | "wireguard" | "gsm" | "cdma" | "bt" if fallback.is_none() && !conn_name.is_empty() && conn_name != "--" => {
                // Keep lower-priority connected uplink if neither ethernet nor wifi is reported.
                fallback = Some((false, conn_name.to_string(), 4));
            }
            _ => {}
        }
    }
    match fallback {
        Some((wireless, name, bars)) => (true, wireless, name, bars),
        None => (false, false, String::new(), 0),
    }
}

fn active_wifi_signal() -> Option<u32> {
    let out = run_out("nmcli", &["-t", "-f", "IN-USE,SIGNAL", "dev", "wifi", "list", "--rescan", "no"])?;
    for line in out.lines() {
        let parts = split_nm_terse(line);
        if parts.len() >= 2 && parts[0].trim() == "*" {
            if let Ok(sig) = parts[1].trim().parse::<u32>() {
                return Some(sig.min(100));
            }
        }
    }
    None
}

fn wifi_status(net: &mut Net) {
    net.wifi = run_out("nmcli", &["radio", "wifi"]).map(|s| s.trim().eq_ignore_ascii_case("enabled"));
    let (online, wireless, name, mut bars) = run_out("nmcli", &["-t", "-f", "TYPE,STATE,CONNECTION", "device"])
        .map(|out| parse_nm_devices(&out))
        .unwrap_or((false, false, String::new(), 0));
    if wireless {
        if let Some(sig) = active_wifi_signal() {
            bars = signal_to_bars(sig);
        }
    }
    net.online = online;
    net.wireless = wireless;
    net.name = name;
    net.bars = bars;
}

fn scan_wifi(rescan: bool) -> Vec<Wifi> {
    let known: Vec<String> = run_out("nmcli", &["-t", "-f", "NAME,TYPE", "connection", "show"])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let parts = split_nm_terse(l);
            (parts.len() >= 2 && parts[1] == "802-11-wireless").then(|| parts[0].clone())
        })
        .collect();
    let out = if rescan {
        run_out("nmcli", &["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "dev", "wifi", "list", "--rescan", "yes"])
            .or_else(|| run_out("nmcli", &["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "dev", "wifi", "list"]))
    } else {
        run_out("nmcli", &["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "dev", "wifi", "list", "--rescan", "no"])
    };
    let Some(out) = out else {
        return vec![];
    };
    let mut list: Vec<Wifi> = vec![];
    for line in out.lines() {
        let parts = split_nm_terse(line);
        if parts.len() < 4 {
            continue;
        }
        let connected = parts[0].trim() == "*";
        let ssid = parts[1].trim().to_string();
        if ssid.is_empty() {
            continue;
        }
        let signal = parts[2].trim().parse::<u32>().unwrap_or(0).min(100);
        let secure = !parts[3].trim().is_empty() && parts[3].trim() != "--";
        if let Some(ex) = list.iter_mut().find(|w| w.ssid == ssid) {
            ex.connected |= connected;
            ex.signal = ex.signal.max(signal);
            continue;
        }
        list.push(Wifi {
            known: known.contains(&ssid),
            profile: ssid.clone(),
            ssid,
            signal,
            secure,
            connected,
        });
    }
    list.sort_by_key(|w| (!w.connected, !w.known, std::cmp::Reverse(w.signal)));
    list
}

fn bt_powered() -> Option<bool> {
    let show = run_out("bluetoothctl", &["show"])?;
    show.lines()
        .find(|l| l.trim_start().starts_with("Powered:"))
        .map(|l| l.contains("yes"))
}

fn bt_status() -> (Option<bool>, Vec<Bluetooth>) {
    let powered = bt_powered();
    let mut devices = vec![];
    if powered == Some(true) {
        if let Some(out) = run_out("bluetoothctl", &["devices", "Paired"]) {
            for line in out.lines() {
                let mut it = line.splitn(3, ' ');
                if it.next() != Some("Device") {
                    continue;
                }
                let Some(mac) = it.next() else { continue };
                let name = it.next().unwrap_or(mac).trim().to_string();
                let info = run_out("bluetoothctl", &["info", mac]).unwrap_or_default();
                let connected = info.contains("Connected: yes");
                let battery = info
                    .lines()
                    .find(|l| l.trim_start().starts_with("Battery Percentage:"))
                    .and_then(|l| l.split('(').nth(1))
                    .and_then(|s| s.split(')').next())
                    .and_then(|n| n.trim().parse::<u8>().ok());
                devices.push(Bluetooth { name, connected, battery });
            }
        }
    }
    (powered, devices)
}

/// Watch `nmcli monitor` so connection changes (boot DHCP, Wi-Fi associate, cable plug, wake)
/// trigger an immediate status refresh without polling.
fn spawn_nm_monitor(tx: Sender<Cmd>) {
    crate::util::thread("net-watch", move || {
        loop {
            let Ok(mut child) = Command::new("nmcli")
                .arg("monitor")
                .env("LC_ALL", "C")
                .env("LANG", "C")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
            else {
                std::thread::sleep(Duration::from_secs(10));
                continue;
            };
            let Some(stdout) = child.stdout.take() else {
                let _ = child.wait();
                std::thread::sleep(Duration::from_secs(5));
                continue;
            };
            let mut last_sent = Instant::now() - Duration::from_secs(10);
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let low = line.to_ascii_lowercase();
                if low.contains("connected")
                    || low.contains("disconnected")
                    || low.contains("connectivity")
                    || low.contains("primary connection")
                    || low.contains("state")
                    || low.contains("unavailable")
                {
                    if last_sent.elapsed() >= Duration::from_millis(350) {
                        last_sent = Instant::now();
                        if tx.send(Cmd::Refresh).is_err() {
                            let _ = child.kill();
                            let _ = child.wait();
                            return;
                        }
                    }
                }
            }
            let _ = child.wait();
            if tx.send(Cmd::Refresh).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_secs(3));
        }
    });
}

pub fn start(post: Post<Net>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    spawn_nm_monitor(tx.clone());
    crate::util::thread("network", move || {
        let started = Instant::now();
        let mut net = Net::default();
        let mut last: Option<Net> = None;
        let mut cmd = Cmd::Refresh;
        let mut bt_checked = false;
        loop {
            let scan = matches!(cmd, Cmd::Scan);
            let devices = matches!(cmd, Cmd::Devices);
            let bt_change = matches!(cmd, Cmd::BluetoothPower(_));
            match cmd {
                Cmd::WifiPower(on) => {
                    let _ = run_ok("nmcli", &["radio", "wifi", if on { "on" } else { "off" }]);
                }
                Cmd::BluetoothPower(on) => {
                    let _ = run_ok("bluetoothctl", &["power", if on { "on" } else { "off" }]);
                }
                Cmd::Connect(ssid, pw) => {
                    net.failed = None;
                    let ok = match pw {
                        Some(p) if !p.is_empty() => run_ok("nmcli", &["dev", "wifi", "connect", &ssid, "password", &p]),
                        _ => run_ok("nmcli", &["dev", "wifi", "connect", &ssid]),
                    };
                    if !ok {
                        net.failed = Some(ssid);
                    }
                }
                Cmd::Disconnect => {
                    if let Some(dev) = run_out("nmcli", &["-t", "-f", "DEVICE,TYPE,STATE", "device"]).and_then(|o| {
                        o.lines().find_map(|l| {
                            let p = split_nm_terse(l);
                            (p.len() >= 3 && p[1] == "wifi" && is_connected_state(&p[2])).then(|| p[0].clone())
                        })
                    }) {
                        let _ = run_ok("nmcli", &["dev", "disconnect", &dev]);
                    }
                }
                Cmd::Check(_, _) | Cmd::Refresh | Cmd::Scan | Cmd::Devices => {}
            }
            if scan {
                net.scanning = true;
                last = Some(net.clone());
                post(net.clone());
            }
            wifi_status(&mut net);
            // Publish network online/Wi-Fi state immediately before touching BlueZ so a slow
            // bluetoothd at boot never delays the network indicator.
            if !scan && last.as_ref() != Some(&net) {
                last = Some(net.clone());
                post(net.clone());
            }
            if scan {
                net.networks = scan_wifi(true);
                net.scanning = false;
                if net.wireless {
                    if let Some(cur) = net.networks.iter().find(|w| w.connected) {
                        net.bars = signal_to_bars(cur.signal);
                    }
                }
            }
            if devices || bt_change {
                let (bt, devs) = bt_status();
                net.bluetooth = bt;
                net.devices = devs;
                bt_checked = true;
            } else if !bt_checked {
                // Only check controller power state (fast single call, no per-device info queries).
                net.bluetooth = bt_powered();
                bt_checked = true;
            }
            if last.as_ref() != Some(&net) {
                last = Some(net.clone());
                post(net.clone());
            }
            // Retry quickly during early boot if NetworkManager is still connecting.
            let wait = if !net.online && started.elapsed() < Duration::from_secs(45) {
                Duration::from_secs(2)
            } else {
                Duration::from_secs(30)
            };
            cmd = match rx.recv_timeout(wait) {
                Ok(mut c) => {
                    // Coalesce burst Refresh events from `nmcli monitor`, keeping explicit user actions.
                    while let Ok(next) = rx.try_recv() {
                        if matches!(c, Cmd::Refresh) || !matches!(next, Cmd::Refresh) {
                            c = next;
                        }
                    }
                    c
                }
                Err(RecvTimeoutError::Timeout) => Cmd::Refresh,
                Err(RecvTimeoutError::Disconnected) => break,
            };
        }
    });
    tx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nm_devices_including_external_and_escaped_names() {
        let sample = "\
lo:connected (externally):lo
wifi:connected:My\\:Home\\:5G
ethernet:disconnected:--
";
        assert_eq!(parse_nm_devices(sample), (true, true, "My:Home:5G".into(), 3));

        let wired = "\
wifi:connected:OfficeWiFi
ethernet:connected (externally):Wired connection 1
";
        assert_eq!(parse_nm_devices(wired), (true, false, "Wired connection 1".into(), 4));

        let offline = "\
wifi:connecting (getting IP configuration):OfficeWiFi
ethernet:unavailable:--
";
        assert_eq!(parse_nm_devices(offline), (false, false, String::new(), 0));
    }

    #[test]
    fn maps_signal_strength_to_bars() {
        assert_eq!(signal_to_bars(10), 1);
        assert_eq!(signal_to_bars(35), 2);
        assert_eq!(signal_to_bars(68), 3);
        assert_eq!(signal_to_bars(92), 4);
    }
}
