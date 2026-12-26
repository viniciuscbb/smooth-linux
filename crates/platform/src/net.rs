//! Wi-Fi, Ethernet and Bluetooth via `nmcli` and `bluetoothctl`.
use crate::Post;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Sender};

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
    let out = Command::new(cmd).args(args).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn wifi_status(net: &mut Net) {
    net.wifi = run_out("nmcli", &["radio", "wifi"]).map(|s| s.trim() == "enabled");
    net.online = false;
    net.wireless = false;
    net.name.clear();
    net.bars = 0;
    if let Some(out) = run_out("nmcli", &["-t", "-f", "TYPE,STATE,CONNECTION", "device"]) {
        for line in out.lines() {
            let parts: Vec<&str> = line.split(':').collect();
            if parts.len() >= 3 && parts[1] == "connected" {
                match parts[0] {
                    "ethernet" => {
                        net.online = true;
                        net.wireless = false;
                        net.name = parts[2].to_string();
                        net.bars = 4;
                        break;
                    }
                    "wifi" if !net.online => {
                        net.online = true;
                        net.wireless = true;
                        net.name = parts[2].to_string();
                        net.bars = 3;
                    }
                    _ => {}
                }
            }
        }
    }
}

fn scan_wifi(rescan: bool) -> Vec<Wifi> {
    let known: Vec<String> = run_out("nmcli", &["-t", "-f", "NAME,TYPE", "connection", "show"])
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_suffix(":802-11-wireless").map(str::to_string))
        .collect();
    let out = if rescan {
        run_out("nmcli", &["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "dev", "wifi", "list", "--rescan", "yes"])
            .or_else(|| run_out("nmcli", &["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "dev", "wifi", "list"]))
    } else {
        run_out("nmcli", &["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "dev", "wifi", "list"])
    };
    let Some(out) = out else {
        return vec![];
    };
    let mut list: Vec<Wifi> = vec![];
    for line in out.lines() {
        let parts: Vec<&str> = line.split(':').collect();
        if parts.len() < 4 {
            continue;
        }
        let connected = parts[0].trim() == "*";
        let ssid = parts[1].replace("\\:", ":").trim().to_string();
        if ssid.is_empty() {
            continue;
        }
        let signal = parts[2].parse::<u32>().unwrap_or(0).min(100);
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

fn bt_status() -> (Option<bool>, Vec<Bluetooth>) {
    let Some(show) = run_out("bluetoothctl", &["show"]) else { return (None, vec![]) };
    let powered = show.lines().find(|l| l.trim_start().starts_with("Powered:")).map(|l| l.contains("yes"));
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

pub fn start(post: Post<Net>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    crate::util::thread("network", move || {
        let mut net = Net::default();
        let mut last = None;
        let mut cmd = Cmd::Refresh;
        loop {
            let scan = matches!(cmd, Cmd::Scan);
            let devices = matches!(cmd, Cmd::Devices);
            let bt_change = matches!(cmd, Cmd::BluetoothPower(_));
            match cmd {
                Cmd::WifiPower(on) => {
                    let _ = Command::new("nmcli").args(["radio", "wifi", if on { "on" } else { "off" }]).status();
                }
                Cmd::BluetoothPower(on) => {
                    let _ = Command::new("bluetoothctl").args(["power", if on { "on" } else { "off" }]).status();
                }
                Cmd::Connect(ssid, pw) => {
                    net.failed = None;
                    let ok = match pw {
                        Some(p) if !p.is_empty() => Command::new("nmcli").args(["dev", "wifi", "connect", &ssid, "password", &p]).status().is_ok_and(|s| s.success()),
                        _ => Command::new("nmcli").args(["dev", "wifi", "connect", &ssid]).status().is_ok_and(|s| s.success()),
                    };
                    if !ok {
                        net.failed = Some(ssid);
                    }
                }
                Cmd::Disconnect => {
                    if let Some(dev) = run_out("nmcli", &["-t", "-f", "DEVICE,TYPE,STATE", "device"]).and_then(|o| {
                        o.lines().find(|l| l.contains(":wifi:connected")).and_then(|l| l.split(':').next().map(str::to_string))
                    }) {
                        let _ = Command::new("nmcli").args(["dev", "disconnect", &dev]).status();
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
            if scan {
                net.networks = scan_wifi(true);
                net.scanning = false;
            }
            if devices || bt_change {
                let (bt, devs) = bt_status();
                net.bluetooth = bt;
                net.devices = devs;
            } else if net.bluetooth.is_none() {
                let (bt, _) = bt_status();
                net.bluetooth = bt;
            }
            if net.wireless {
                if let Some(cur) = net.networks.iter().find(|w| w.connected) {
                    net.bars = match cur.signal {
                        0..=15 => 1,
                        16..=45 => 2,
                        46..=75 => 3,
                        _ => 4,
                    };
                }
            }
            if last.as_ref() != Some(&net) {
                last = Some(net.clone());
                post(net.clone());
            }
            cmd = match rx.recv() {
                Ok(c) => c,
                Err(_) => break,
            };
        }
    });
    tx
}
