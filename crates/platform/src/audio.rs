//! PipeWire / WirePlumber audio control (`wpctl` + single-shot `pw-dump`) with real per-app mixer support.
use crate::Post;
use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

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

fn parse_wpctl_volume(out: &str) -> (f32, bool) {
    let muted = out.contains("[MUTED]");
    let vol = out
        .split_whitespace()
        .nth(1)
        .and_then(|v| v.parse::<f32>().ok())
        .unwrap_or(0.5)
        .clamp(0.0, 1.5);
    (vol.min(1.0), muted)
}

fn get_volume(target: &str) -> (f32, bool) {
    let Some(out) = wpctl(&["get-volume", target]) else { return (0.5, false) };
    parse_wpctl_volume(&out)
}

struct PwSnapshot {
    default_id: String,
    devices: Vec<Device>,
    sessions: Vec<Session>,
    stream_ids: HashMap<String, Vec<u32>>,
}

/// Read sinks and (when the mixer is open) per-app output streams in a single `pw-dump` call.
fn pw_snapshot(include_sessions: bool) -> Option<PwSnapshot> {
    let out = Command::new("pw-dump").stderr(Stdio::null()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let vals = serde_json::from_slice::<Vec<serde_json::Value>>(&out.stdout).ok()?;
    let mut default_name = String::new();
    for v in &vals {
        if v["type"].as_str() == Some("PipeWire:Interface:Metadata") {
            if let Some(meta) = v["metadata"].as_array() {
                for m in meta {
                    if m["key"].as_str() == Some("default.audio.sink") {
                        if let Some(name) = m["value"]["name"].as_str() {
                            default_name = name.to_string();
                        }
                    }
                }
            }
        }
    }
    let mut default_id = default_name.clone();
    let mut devices = vec![];
    let mut stream_ids: HashMap<String, Vec<u32>> = HashMap::new();
    let mut sessions: Vec<Session> = vec![];
    for v in &vals {
        let props = &v["info"]["props"];
        let media_class = props["media.class"].as_str().unwrap_or("");
        match media_class {
            "Audio/Sink" => {
                let id = v["id"].as_u64().map(|n| n.to_string()).unwrap_or_default();
                let node_name = props["node.name"].as_str().unwrap_or("");
                let name = props["node.description"]
                    .as_str()
                    .or_else(|| props["node.nick"].as_str())
                    .unwrap_or(node_name)
                    .to_string();
                let low = name.to_lowercase();
                let headphones = low.contains("headphone")
                    || low.contains("headset")
                    || low.contains("buds")
                    || low.contains("fone")
                    || low.contains("earphone")
                    || low.contains("airpods");
                if node_name == default_name {
                    default_id = id.clone();
                }
                devices.push(Device { id, name, headphones });
            }
            "Stream/Output/Audio" if include_sessions => {
                let Some(id) = v["id"].as_u64().map(|n| n as u32) else { continue };
                let exe = props["application.process.binary"]
                    .as_str()
                    .or_else(|| props["application.name"].as_str())
                    .unwrap_or("")
                    .to_string();
                if exe.is_empty() {
                    continue;
                }
                let playing = v["info"]["state"].as_str() == Some("running");
                let (vol, muted) = wpctl(&["get-volume", &id.to_string()])
                    .map(|s| parse_wpctl_volume(&s))
                    .unwrap_or((1.0, false));
                stream_ids.entry(exe.clone()).or_default().push(id);
                if let Some(ex) = sessions.iter_mut().find(|s| s.exe == exe) {
                    ex.playing |= playing;
                    ex.volume = ex.volume.max(vol);
                    ex.muted &= muted;
                } else {
                    sessions.push(Session { exe, volume: vol, muted, playing });
                }
            }
            _ => {}
        }
    }
    Some(PwSnapshot { default_id, devices, sessions, stream_ids })
}

pub fn start(post: Post<Sound>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    crate::util::thread("sound", move || {
        let mut last = Sound::default();
        let mut cached_device = String::new();
        let mut cached_devices: Vec<Device> = vec![];
        let mut cached_sessions: Vec<Session> = vec![];
        let mut stream_ids: HashMap<String, Vec<u32>> = HashMap::new();
        let mut last_pw = Instant::now() - Duration::from_secs(60);
        let mut watch = false;
        let mut force_pw = true;
        let mut cmd = Some(Cmd::Refresh);
        loop {
            if let Some(c) = cmd.take() {
                match c {
                    Cmd::Volume(x) => {
                        let _ = wpctl(&[
                            "set-volume",
                            "-l",
                            "1.0",
                            "@DEFAULT_AUDIO_SINK@",
                            &format!("{:.2}", x.clamp(0.0, 1.0)),
                        ]);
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
                        force_pw = true;
                    }
                    Cmd::Session(exe, vol) => {
                        if let Some(ids) = stream_ids.get(&exe) {
                            let v = format!("{:.2}", vol.clamp(0.0, 1.0));
                            for id in ids {
                                let sid = id.to_string();
                                let _ = wpctl(&["set-volume", "-l", "1.0", &sid, &v]);
                                if vol > 0.01 {
                                    let _ = wpctl(&["set-mute", &sid, "0"]);
                                }
                            }
                            if let Some(s) = cached_sessions.iter_mut().find(|s| s.exe == exe) {
                                s.volume = vol.clamp(0.0, 1.0);
                                if vol > 0.01 {
                                    s.muted = false;
                                }
                            }
                        }
                    }
                    Cmd::SessionMute(exe, m) => {
                        if let Some(ids) = stream_ids.get(&exe) {
                            let flag = if m { "1" } else { "0" };
                            for id in ids {
                                let _ = wpctl(&["set-mute", &id.to_string(), flag]);
                            }
                            if let Some(s) = cached_sessions.iter_mut().find(|s| s.exe == exe) {
                                s.muted = m;
                            }
                        }
                    }
                    Cmd::Watch(w) => {
                        watch = w;
                        if w {
                            force_pw = true;
                        } else {
                            cached_sessions.clear();
                        }
                    }
                    Cmd::Refresh => {
                        force_pw = true;
                    }
                }
            }
            let (volume, muted) = get_volume("@DEFAULT_AUDIO_SINK@");
            // When idle, refresh PipeWire topology every 20 s; when mixer is open, refresh every cycle.
            let pw_stale = if watch {
                last_pw.elapsed() >= Duration::from_millis(1100)
            } else {
                last_pw.elapsed() >= Duration::from_secs(20)
            };
            if force_pw || pw_stale {
                force_pw = false;
                last_pw = Instant::now();
                if let Some(snap) = pw_snapshot(watch) {
                    cached_device = snap.default_id;
                    cached_devices = snap.devices;
                    cached_sessions = snap.sessions;
                    if watch {
                        stream_ids = snap.stream_ids;
                    }
                }
            }
            let now = Sound {
                volume,
                muted,
                device: cached_device.clone(),
                devices: cached_devices.clone(),
                sessions: if watch { cached_sessions.clone() } else { vec![] },
            };
            if now != last {
                last = now.clone();
                post(now);
            }
            let wait = if watch { Duration::from_millis(1200) } else { Duration::from_secs(3) };
            match rx.recv_timeout(wait) {
                Ok(c) => cmd = Some(c),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    tx
}

pub const BANDS: usize = 5;
static LISTENING: AtomicU64 = AtomicU64::new(0);

pub fn listen(_app: String, post: Post<[f32; BANDS]>) {
    let me = LISTENING.fetch_add(1, Relaxed) + 1;
    crate::util::thread("levels", move || {
        let mut t = 0.0f32;
        while LISTENING.load(Relaxed) == me {
            let env = 0.72 + 0.28 * (t * 0.73).sin();
            let b = [
                ((0.28 + 0.44 * (t * 2.05).sin().abs() + 0.14 * (t * 4.3 + 0.4).sin().abs()) * env).min(0.95),
                ((0.36 + 0.42 * (t * 2.75 + 0.7).sin().abs() + 0.16 * (t * 5.1 + 1.2).sin().abs()) * env).min(0.98),
                ((0.42 + 0.42 * (t * 3.25 + 1.5).sin().abs() + 0.16 * (t * 5.8 + 2.0).sin().abs()) * env).min(1.0),
                ((0.34 + 0.42 * (t * 2.45 + 2.3).sin().abs() + 0.15 * (t * 4.7 + 2.7).sin().abs()) * env).min(0.96),
                ((0.25 + 0.38 * (t * 1.85 + 3.0).sin().abs() + 0.14 * (t * 3.9 + 0.9).sin().abs()) * env).min(0.90),
            ];
            post(b);
            t += 0.14;
            std::thread::sleep(Duration::from_millis(85));
        }
    });
}

pub fn stop_listening() {
    LISTENING.fetch_add(1, Relaxed);
}
