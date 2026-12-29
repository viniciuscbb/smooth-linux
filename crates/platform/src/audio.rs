//! PipeWire / WirePlumber audio control (`wpctl` + single-shot `pw-dump`) with live per-app
//! stream tracking, zero-subprocess volume reading from `pw-dump` Props, and per-app dock scroll control.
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
    pub name: String,
    pub pid: u32,
    pub volume: f32,
    pub muted: bool,
    pub playing: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sound {
    pub volume: f32,
    pub muted: bool,
    /// All microphones muted (`None` if there is no capture device).
    pub quiet: Option<bool>,
    pub device: String,
    pub devices: Vec<Device>,
    pub sessions: Vec<Session>,
    /// Set briefly when `SessionStep` changes an app's volume: `(exe, volume 0..=1)`.
    pub stepped: Option<(String, f32)>,
}

pub enum Cmd {
    Refresh,
    Volume(f32),
    Step(i32),
    Chime,
    ToggleMute,
    Device(String),
    Session(String, f32),
    SessionStep(String, i32),
    SessionMute(String, bool),
    Watch(bool),
    WatchMicrophones(bool),
    MuteMicrophones(bool),
}

static RINGING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Start or stop a repeating timer alarm sound using standard Linux sound tools.
pub fn ring(on: bool) {
    let was = RINGING.swap(on, Relaxed);
    if !on || was {
        return;
    }
    crate::util::thread("alarm-ring", move || {
        while RINGING.load(Relaxed) {
            let played = Command::new("canberra-gtk-play")
                .args(["-i", "alarm-clock-elapsed"])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            if !played {
                let _ = Command::new("paplay")
                    .arg("/usr/share/sounds/freedesktop/stereo/alarm-clock-elapsed.oga")
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status();
            }
            for _ in 0..12 {
                if !RINGING.load(Relaxed) {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    });
}

fn mic_muted() -> Option<bool> {
    let out = wpctl(&["get-volume", "@DEFAULT_AUDIO_SOURCE@"])?;
    Some(out.contains("[MUTED]"))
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

/// Extract perceptual volume (0.0..=1.0) and mute state directly from PipeWire node `info.params.Props`.
/// PipeWire stores linear channel amplitude in `channelVolumes` / `volume`, which WirePlumber maps
/// to the perceptual slider via cube-root (`cbrt`).
fn parse_props_volume(v: &serde_json::Value) -> Option<(f32, bool)> {
    let arr = v["info"]["params"]["Props"].as_array()?;
    let mut vol: Option<f32> = None;
    let mut muted: Option<bool> = None;
    for entry in arr {
        if let Some(m) = entry.get("mute").and_then(|x| x.as_bool()) {
            muted = Some(m);
        }
        if let Some(ch) = entry.get("channelVolumes").and_then(|x| x.as_array()) {
            let max_lin = ch.iter().filter_map(|x| x.as_f64()).fold(None::<f32>, |acc, x| {
                let f = (x as f32).max(0.0);
                Some(acc.map_or(f, |a| a.max(f)))
            });
            if let Some(lin) = max_lin {
                vol = Some(lin.cbrt().clamp(0.0, 1.0));
            }
        } else if vol.is_none() {
            if let Some(lin) = entry.get("volume").and_then(|x| x.as_f64()) {
                vol = Some((lin as f32).max(0.0).cbrt().clamp(0.0, 1.0));
            }
        }
    }
    vol.map(|v| (v, muted.unwrap_or(false)))
}

struct PwSnapshot {
    default_id: String,
    devices: Vec<Device>,
    sessions: Vec<Session>,
    stream_ids: HashMap<String, Vec<u32>>,
}

fn parse_pw_dump(bytes: &[u8], fallback_wpctl: bool) -> Option<PwSnapshot> {
    let vals = serde_json::from_slice::<Vec<serde_json::Value>>(bytes).ok()?;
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
            "Stream/Output/Audio" => {
                let Some(id) = v["id"].as_u64().map(|n| n as u32) else { continue };
                let app_name = props["application.name"].as_str().unwrap_or("").to_string();
                let exe = props["application.process.binary"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .or_else(|| (!app_name.is_empty()).then_some(app_name.as_str()))
                    .unwrap_or("")
                    .to_string();
                if exe.is_empty() {
                    continue;
                }
                let pid = props["application.process.id"]
                    .as_u64()
                    .or_else(|| props["application.process.id"].as_str().and_then(|s| s.parse().ok()))
                    .unwrap_or(0) as u32;
                let playing = v["info"]["state"].as_str() == Some("running");
                let (vol, muted) = parse_props_volume(v).unwrap_or_else(|| {
                    if fallback_wpctl {
                        wpctl(&["get-volume", &id.to_string()])
                            .map(|s| parse_wpctl_volume(&s))
                            .unwrap_or((1.0, false))
                    } else {
                        (1.0, false)
                    }
                });
                stream_ids.entry(exe.clone()).or_default().push(id);
                if let Some(ex) = sessions.iter_mut().find(|s| s.exe == exe) {
                    ex.playing |= playing;
                    ex.volume = ex.volume.max(vol);
                    ex.muted &= muted;
                    if ex.pid == 0 && pid != 0 {
                        ex.pid = pid;
                    }
                    if ex.name.is_empty() && !app_name.is_empty() {
                        ex.name = app_name;
                    }
                } else {
                    sessions.push(Session {
                        exe,
                        name: app_name,
                        pid,
                        volume: vol,
                        muted,
                        playing,
                    });
                }
            }
            _ => {}
        }
    }
    Some(PwSnapshot { default_id, devices, sessions, stream_ids })
}

/// Read sinks and per-app output streams in a single `pw-dump` call.
fn pw_snapshot() -> Option<PwSnapshot> {
    let out = Command::new("pw-dump").stderr(Stdio::null()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    parse_pw_dump(&out.stdout, true)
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
        let mut watch_mics = false;
        let mut force_pw = true;
        let mut cmd = Some(Cmd::Refresh);
        loop {
            let mut stepped: Option<(String, f32)> = None;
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
                    Cmd::Chime => {
                        let _ = Command::new("canberra-gtk-play")
                            .args(["-i", "audio-volume-change"])
                            .stdout(Stdio::null())
                            .stderr(Stdio::null())
                            .spawn();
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
                    Cmd::SessionStep(exe, delta_pct) => {
                        if let Some(ids) = stream_ids.get(&exe) {
                            let sign = if delta_pct >= 0 {
                                format!("{}%+", delta_pct)
                            } else {
                                format!("{}%-", -delta_pct)
                            };
                            for id in ids {
                                let sid = id.to_string();
                                let _ = wpctl(&["set-volume", "-l", "1.0", &sid, &sign]);
                                if delta_pct > 0 {
                                    let _ = wpctl(&["set-mute", &sid, "0"]);
                                }
                            }
                            if let Some(s) = cached_sessions.iter_mut().find(|s| s.exe == exe) {
                                s.volume = (s.volume + delta_pct as f32 / 100.0).clamp(0.0, 1.0);
                                if delta_pct > 0 {
                                    s.muted = false;
                                }
                                stepped = Some((exe, s.volume));
                            }
                        } else {
                            force_pw = true;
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
                        }
                    }
                    Cmd::WatchMicrophones(w) => {
                        watch_mics = w;
                    }
                    Cmd::MuteMicrophones(m) => {
                        let _ = wpctl(&["set-mute", "@DEFAULT_AUDIO_SOURCE@", if m { "1" } else { "0" }]);
                    }
                    Cmd::Refresh => {
                        force_pw = true;
                    }
                }
            }
            let (volume, muted) = get_volume("@DEFAULT_AUDIO_SINK@");
            let quiet = if watch_mics || last.quiet.is_some() { mic_muted() } else { None };
            // Keep per-app audio streams fresh for dock audio indicators & wheel scrolling with minimal cost.
            let pw_interval = if watch {
                Duration::from_millis(1100)
            } else if !cached_sessions.is_empty() {
                Duration::from_millis(2200)
            } else {
                Duration::from_secs(4)
            };
            if force_pw || last_pw.elapsed() >= pw_interval {
                force_pw = false;
                last_pw = Instant::now();
                if let Some(snap) = pw_snapshot() {
                    cached_device = snap.default_id;
                    cached_devices = snap.devices;
                    cached_sessions = snap.sessions;
                    stream_ids = snap.stream_ids;
                }
            }
            let now = Sound {
                volume,
                muted,
                quiet,
                device: cached_device.clone(),
                devices: cached_devices.clone(),
                sessions: cached_sessions.clone(),
                stepped,
            };
            if now != last || now.stepped.is_some() {
                last = Sound { stepped: None, ..now.clone() };
                post(now);
            }
            let wait = if watch { Duration::from_millis(1100) } else { Duration::from_millis(2200) };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pipewire_streams_and_cubic_volume() {
        let json = br#"[
            {
                "id": 30,
                "type": "PipeWire:Interface:Metadata",
                "metadata": [{"key": "default.audio.sink", "value": {"name": "alsa_out.1"}}]
            },
            {
                "id": 42,
                "info": {
                    "props": {
                        "media.class": "Audio/Sink",
                        "node.name": "alsa_out.1",
                        "node.description": "Sony WH-1000XM5 Headphones"
                    }
                }
            },
            {
                "id": 99,
                "info": {
                    "state": "running",
                    "props": {
                        "media.class": "Stream/Output/Audio",
                        "application.name": "Spotify",
                        "application.process.binary": "spotify",
                        "application.process.id": "12345"
                    },
                    "params": {
                        "Props": [
                            {"mute": false, "channelVolumes": [0.512, 0.512]}
                        ]
                    }
                }
            }
        ]"#;
        let snap = parse_pw_dump(json, false).unwrap();
        assert_eq!(snap.default_id, "42");
        assert_eq!(snap.devices.len(), 1);
        assert!(snap.devices[0].headphones);
        assert_eq!(snap.sessions.len(), 1);
        let s = &snap.sessions[0];
        assert_eq!(s.exe, "spotify");
        assert_eq!(s.name, "Spotify");
        assert_eq!(s.pid, 12345);
        assert!(s.playing);
        assert!(!s.muted);
        assert!((s.volume - 0.8).abs() < 0.01);
        assert_eq!(snap.stream_ids.get("spotify"), Some(&vec![99]));
    }
}
