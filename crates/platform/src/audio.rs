//! PipeWire / WirePlumber audio control (`wpctl` + `pw-dump`).
use crate::Post;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub headphones: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    pub exe: String,
    pub volume: f32,
    pub muted: bool,
    pub playing: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sound {
    pub volume: f32,
    pub muted: bool,
    pub device: String,
    pub devices: Vec<Device>,
    pub sessions: Vec<Session>,
}

pub enum Cmd {
    Refresh,
    Volume(f32),
    Step(i32),
    ToggleMute,
    Device(String),
    Session(String, f32),
    SessionMute(String, bool),
    Watch(bool),
}

fn wpctl(args: &[&str]) -> Option<String> {
    let out = Command::new("wpctl").args(args).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn get_volume() -> (f32, bool) {
    let Some(out) = wpctl(&["get-volume", "@DEFAULT_AUDIO_SINK@"]) else { return (0.5, false) };
    let muted = out.contains("[MUTED]");
    let vol = out
        .split_whitespace()
        .nth(1)
        .and_then(|v| v.parse::<f32>().ok())
        .unwrap_or(0.5)
        .clamp(0.0, 1.5);
    (vol.min(1.0), muted)
}

fn list_sinks() -> (String, Vec<Device>) {
    let Ok(out) = Command::new("pw-dump").stderr(Stdio::null()).output() else { return (String::new(), vec![]) };
    if !out.status.success() {
        return (String::new(), vec![]);
    }
    let Ok(vals) = serde_json::from_slice::<Vec<serde_json::Value>>(&out.stdout) else { return (String::new(), vec![]) };
    let mut default_id = String::new();
    let mut devices = vec![];
    for v in &vals {
        if v["type"].as_str() == Some("PipeWire:Interface:Metadata") {
            if let Some(meta) = v["metadata"].as_array() {
                for m in meta {
                    if m["key"].as_str() == Some("default.audio.sink") {
                        if let Some(name) = m["value"]["name"].as_str() {
                            default_id = name.to_string();
                        }
                    }
                }
            }
        }
    }
    for v in &vals {
        let props = &v["info"]["props"];
        if props["media.class"].as_str() != Some("Audio/Sink") {
            continue;
        }
        let id = v["id"].as_u64().map(|n| n.to_string()).unwrap_or_default();
        let node_name = props["node.name"].as_str().unwrap_or("");
        let name = props["node.description"]
            .as_str()
            .or_else(|| props["node.nick"].as_str())
            .unwrap_or(node_name)
            .to_string();
        let low = name.to_lowercase();
        let headphones = low.contains("headphone") || low.contains("headset") || low.contains("buds") || low.contains("fone");
        if node_name == default_id {
            default_id = id.clone();
        }
        devices.push(Device { id, name, headphones });
    }
    (default_id, devices)
}

fn list_sessions() -> Vec<Session> {
    let Ok(out) = Command::new("pw-dump").stderr(Stdio::null()).output() else { return vec![] };
    if !out.status.success() {
        return vec![];
    }
    let Ok(vals) = serde_json::from_slice::<Vec<serde_json::Value>>(&out.stdout) else { return vec![] };
    let mut out = vec![];
    for v in vals {
        let props = &v["info"]["props"];
        if props["media.class"].as_str() != Some("Stream/Output/Audio") {
            continue;
        }
        let exe = props["application.process.binary"]
            .as_str()
            .or_else(|| props["application.name"].as_str())
            .unwrap_or("")
            .to_string();
        let playing = v["info"]["state"].as_str() == Some("running");
        if exe.is_empty() {
            continue;
        }
        out.push(Session { exe, volume: 1.0, muted: false, playing });
    }
    out
}

pub fn start(post: Post<Sound>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    crate::util::thread("sound", move || {
        let mut last = Sound::default();
        let mut watch = false;
        let mut cmd = Cmd::Refresh;
        loop {
            match cmd {
                Cmd::Volume(x) => {
                    let _ = wpctl(&["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", &format!("{:.2}", x.clamp(0.0, 1.0))]);
                    if x > 0.01 {
                        let _ = wpctl(&["set-mute", "@DEFAULT_AUDIO_SINK@", "0"]);
                    }
                }
                Cmd::Step(n) => {
                    let sign = if n >= 0 { format!("{}%+", n) } else { format!("{}%-", -n) };
                    let _ = wpctl(&["set-volume", "-l", "1.0", "@DEFAULT_AUDIO_SINK@", &sign]);
                }
                Cmd::ToggleMute => {
                    let _ = wpctl(&["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"]);
                }
                Cmd::Device(id) => {
                    let _ = wpctl(&["set-default", &id]);
                }
                Cmd::Watch(w) => watch = w,
                Cmd::Session(_, _) | Cmd::SessionMute(_, _) | Cmd::Refresh => {}
            }
            let (volume, muted) = get_volume();
            let (device, devices) = list_sinks();
            let sessions = if watch { list_sessions() } else { vec![] };
            let now = Sound { volume, muted, device, devices, sessions };
            if now != last {
                last = now.clone();
                post(now);
            }
            cmd = match if watch { rx.recv_timeout(Duration::from_millis(1200)) } else { rx.recv_timeout(Duration::from_secs(5)) } {
                Ok(c) => c,
                Err(RecvTimeoutError::Timeout) => Cmd::Refresh,
                Err(RecvTimeoutError::Disconnected) => break,
            };
        }
    });
    tx
}

pub const BANDS: usize = 5;
static LISTENING: AtomicU64 = AtomicU64::new(0);

pub fn listen(post: Post<[f32; BANDS]>) {
    let me = LISTENING.fetch_add(1, Relaxed) + 1;
    crate::util::thread("levels", move || {
        let mut t = 0.0f32;
        while LISTENING.load(Relaxed) == me {
            let b = [
                (0.35 + 0.45 * (t * 2.1).sin().abs()).min(0.95),
                (0.45 + 0.45 * (t * 2.9 + 0.8).sin().abs()).min(0.98),
                (0.50 + 0.45 * (t * 3.4 + 1.6).sin().abs()).min(1.0),
                (0.40 + 0.45 * (t * 2.5 + 2.4).sin().abs()).min(0.95),
                (0.30 + 0.40 * (t * 1.9 + 3.1).sin().abs()).min(0.90),
            ];
            post(b);
            t += 0.16;
            std::thread::sleep(Duration::from_millis(110));
        }
    });
}

pub fn stop_listening() {
    LISTENING.fetch_add(1, Relaxed);
}
