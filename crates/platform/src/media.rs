//! MPRIS2 media session watcher and controller over D-Bus (`zbus`).
use crate::image::Pixels;
use crate::Post;
use std::collections::HashMap;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::OwnedValue;

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub app: String,
    pub title: String,
    pub artist: String,
    pub cover: Option<Arc<Pixels>>,
    pub playing: bool,
    pub position: f64,
    pub duration: f64,
    pub at: Instant,
    pub can_next: bool,
    pub can_prev: bool,
    pub can_seek: bool,
    pub sources: usize,
}

impl Track {
    pub fn now(&self) -> f64 {
        let p = self.position + if self.playing { self.at.elapsed().as_secs_f64() } else { 0.0 };
        if self.duration > 0.0 { p.min(self.duration) } else { p }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cmd {
    Sessions,
    Changed,
    Song,
    Toggle,
    Next,
    Prev,
    Seek(f64),
    Other,
    Players,
    Preview(u64, Button),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Previous,
    Play,
    Pause,
    Next,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Player {
    pub key: u64,
    pub app: String,
    pub playing: bool,
    pub can_play_pause: bool,
    pub can_prev: bool,
    pub can_next: bool,
}

fn list_mpris(conn: &Connection) -> Vec<String> {
    let Ok(proxy) = Proxy::new(conn, "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus") else {
        return vec![];
    };
    let Ok(names) = proxy.call::<_, _, Vec<String>>("ListNames", &()) else {
        return vec![];
    };
    names.into_iter().filter(|n| n.starts_with("org.mpris.MediaPlayer2.")).collect()
}

fn read_track(conn: &Connection, bus: &str, sources: usize) -> Option<Track> {
    let p = Proxy::new(conn, bus, "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player").ok()?;
    let status: String = p.get_property("PlaybackStatus").unwrap_or_default();
    let playing = status == "Playing";
    let meta: HashMap<String, OwnedValue> = p.get_property("Metadata").unwrap_or_default();
    let str_of = |key: &str| -> Option<String> {
        let v = meta.get(key)?;
        let zbus::zvariant::Value::Str(s) = &**v else { return None };
        Some(s.to_string())
    };
    let title = str_of("xesam:title").unwrap_or_default();
    if title.is_empty() {
        return None;
    }
    let artist = meta
        .get("xesam:artist")
        .and_then(|v| {
            let zbus::zvariant::Value::Array(arr) = &**v else { return None };
            let list: Vec<String> = arr
                .iter()
                .filter_map(|item| match item {
                    zbus::zvariant::Value::Str(s) => Some(s.to_string()),
                    _ => None,
                })
                .collect();
            (!list.is_empty()).then(|| list.join(", "))
        })
        .unwrap_or_default();
    let length_us = meta
        .get("mpris:length")
        .and_then(|v| match &**v {
            zbus::zvariant::Value::I64(n) => Some(*n),
            zbus::zvariant::Value::U64(n) => Some(*n as i64),
            zbus::zvariant::Value::I32(n) => Some(*n as i64),
            zbus::zvariant::Value::U32(n) => Some(*n as i64),
            _ => None,
        })
        .unwrap_or(0);
    let pos_us: i64 = p.get_property("Position").unwrap_or(0);
    let can_next: bool = p.get_property("CanGoNext").unwrap_or(true);
    let can_prev: bool = p.get_property("CanGoPrevious").unwrap_or(true);
    let can_seek: bool = p.get_property("CanSeek").unwrap_or(false);
    let art_url = str_of("mpris:artUrl").unwrap_or_default();
    let cover = art_url
        .strip_prefix("file://")
        .and_then(|path| crate::image::load(path, 192).ok())
        .map(Arc::new);
    let app = bus.strip_prefix("org.mpris.MediaPlayer2.").unwrap_or(bus).split('.').next().unwrap_or(bus).to_string();
    Some(Track {
        app,
        title,
        artist,
        cover,
        playing,
        position: (pos_us.max(0) as f64) / 1_000_000.0,
        duration: (length_us.max(0) as f64) / 1_000_000.0,
        at: Instant::now(),
        can_next,
        can_prev,
        can_seek,
        sources,
    })
}

pub fn start(post: Post<Option<Track>>, post_players: Post<Vec<Player>>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    crate::util::thread("media", move || {
        let Ok(conn) = Connection::session() else { return };
        let mut idx = 0usize;
        let mut last_title = String::new();
        let mut last_playing = false;
        let mut last_players: Vec<Player> = vec![];
        loop {
            let buses = list_mpris(&conn);
            let players: Vec<Player> = buses
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    let p = Proxy::new(&conn, b.as_str(), "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player").ok();
                    let playing = p.as_ref().and_then(|x| x.get_property::<String>("PlaybackStatus").ok()).is_some_and(|s| s == "Playing");
                    let app = b.strip_prefix("org.mpris.MediaPlayer2.").unwrap_or(b).split('.').next().unwrap_or(b).to_string();
                    Player { key: i as u64 + 1, app, playing, can_play_pause: true, can_prev: true, can_next: true }
                })
                .collect();
            if players != last_players {
                last_players = players.clone();
                post_players(players);
            }
            let current = if buses.is_empty() {
                None
            } else {
                Some(&buses[idx % buses.len()])
            };
            let track = current.and_then(|b| read_track(&conn, b, buses.len()));
            let key = track.as_ref().map(|t| (t.title.clone(), t.playing)).unwrap_or_default();
            if key.0 != last_title || key.1 != last_playing {
                last_title = key.0;
                last_playing = key.1;
                post(track);
            }
            match rx.recv_timeout(Duration::from_secs(2)) {
                Ok(cmd) => match cmd {
                    Cmd::Other if !buses.is_empty() => idx = (idx + 1) % buses.len(),
                    Cmd::Toggle => {
                        if let Some(b) = current {
                            if let Ok(p) = Proxy::new(&conn, b.as_str(), "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player") {
                                let _ = p.call_noreply("PlayPause", &());
                            }
                        }
                    }
                    Cmd::Next => {
                        if let Some(b) = current {
                            if let Ok(p) = Proxy::new(&conn, b.as_str(), "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player") {
                                let _ = p.call_noreply("Next", &());
                            }
                        }
                    }
                    Cmd::Prev => {
                        if let Some(b) = current {
                            if let Ok(p) = Proxy::new(&conn, b.as_str(), "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player") {
                                let _ = p.call_noreply("Previous", &());
                            }
                        }
                    }
                    Cmd::Seek(sec) => {
                        if let Some(b) = current {
                            if let Ok(p) = Proxy::new(&conn, b.as_str(), "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player") {
                                let us = (sec * 1_000_000.0) as i64;
                                let _ = p.call_noreply("Seek", &(us,));
                            }
                        }
                    }
                    Cmd::Preview(k, btn) => {
                        if let Some(b) = buses.get(k.saturating_sub(1) as usize) {
                            if let Ok(p) = Proxy::new(&conn, b.as_str(), "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player") {
                                let m = match btn {
                                    Button::Previous => "Previous",
                                    Button::Play => "Play",
                                    Button::Pause => "Pause",
                                    Button::Next => "Next",
                                };
                                let _ = p.call_noreply(m, &());
                            }
                        }
                    }
                    _ => {}
                },
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
    });
    tx
}
