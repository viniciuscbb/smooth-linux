//! MPRIS2 media session watcher and controller over D-Bus (`zbus`) with cached file/HTTPS cover art
//! and exact `SetPosition` scrubbing.
use crate::image::Pixels;
use crate::Post;
use std::collections::HashMap;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use zbus::blocking::{Connection, Proxy};
use zbus::zvariant::{ObjectPath, OwnedValue};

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
    pub source: Option<usize>,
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
    Source(usize),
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

static QUIET: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// Players the user asked to keep out of the pill (e.g. a browser).
pub fn quiet(players: &[String]) {
    if let Ok(mut g) = QUIET.lock() {
        *g = players.iter().map(|s| s.to_ascii_lowercase()).collect();
    }
}

fn is_quiet(bus: &str) -> bool {
    let app = bus.strip_prefix("org.mpris.MediaPlayer2.").unwrap_or(bus).to_ascii_lowercase();
    QUIET.lock().ok().is_some_and(|g| g.iter().any(|q| !q.is_empty() && app.contains(q)))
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

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(b) = u8::from_str_radix(hex, 16) {
                    out.push(b);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn load_cover(url: &str, cache: &mut (String, Option<Arc<Pixels>>)) -> Option<Arc<Pixels>> {
    if url.is_empty() {
        cache.0.clear();
        cache.1 = None;
        return None;
    }
    if cache.0 == url {
        return cache.1.clone();
    }
    let px = if let Some(path) = url.strip_prefix("file://") {
        let decoded = percent_decode(path);
        crate::image::load(&decoded, 192).ok().map(Arc::new)
    } else if url.starts_with("https://") {
        crate::web::fetch(url, 2 * 1024 * 1024, |_| {})
            .ok()
            .and_then(|bytes| crate::image::decode(&bytes, 192).ok())
            .map(Arc::new)
    } else {
        None
    };
    cache.0 = url.to_string();
    cache.1 = px.clone();
    px
}

fn read_track(
    conn: &Connection,
    bus: &str,
    source: usize,
    sources: usize,
    cover_cache: &mut (String, Option<Arc<Pixels>>),
) -> Option<(Track, Option<String>)> {
    let p = Proxy::new(conn, bus, "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player").ok()?;
    let status: String = p.get_property("PlaybackStatus").unwrap_or_default();
    let playing = status == "Playing";
    let meta: HashMap<String, OwnedValue> = p.get_property("Metadata").unwrap_or_default();
    let str_of = |key: &str| -> Option<String> {
        let v = meta.get(key)?;
        match &**v {
            zbus::zvariant::Value::Str(s) => Some(s.to_string()),
            zbus::zvariant::Value::ObjectPath(o) => Some(o.to_string()),
            _ => None,
        }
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
    let track_id = str_of("mpris:trackid");
    let pos_us: i64 = p.get_property("Position").unwrap_or(0);
    let can_next: bool = p.get_property("CanGoNext").unwrap_or(true);
    let can_prev: bool = p.get_property("CanGoPrevious").unwrap_or(true);
    let can_seek: bool = p.get_property("CanSeek").unwrap_or(false);
    let art_url = str_of("mpris:artUrl").unwrap_or_default();
    let cover = load_cover(&art_url, cover_cache);
    let app = bus
        .strip_prefix("org.mpris.MediaPlayer2.")
        .unwrap_or(bus)
        .split('.')
        .next()
        .unwrap_or(bus)
        .to_string();
    Some((
        Track {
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
            source: Some(source),
            sources,
        },
        track_id,
    ))
}

pub fn start(post: Post<Option<Track>>, post_players: Post<Vec<Player>>) -> Sender<Cmd> {
    let (tx, rx) = channel();
    crate::util::thread("media", move || {
        let Ok(conn) = Connection::session() else { return };
        let mut idx = 0usize;
        let mut pinned_bus: Option<String> = None;
        let mut cover_cache: (String, Option<Arc<Pixels>>) = (String::new(), None);
        let mut last_sig: Option<(String, String, bool, usize, bool)> = None;
        let mut last_players: Vec<Player> = vec![];
        let mut force_post = false;
        loop {
            let buses: Vec<String> = list_mpris(&conn).into_iter().filter(|b| !is_quiet(b)).collect();
            let players: Vec<Player> = buses
                .iter()
                .enumerate()
                .map(|(i, b)| {
                    let p = Proxy::new(&conn, b.as_str(), "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player").ok();
                    let playing = p
                        .as_ref()
                        .and_then(|x| x.get_property::<String>("PlaybackStatus").ok())
                        .is_some_and(|s| s == "Playing");
                    let can_play = p.as_ref().and_then(|x| x.get_property::<bool>("CanPlay").ok()).unwrap_or(true);
                    let can_pause = p.as_ref().and_then(|x| x.get_property::<bool>("CanPause").ok()).unwrap_or(true);
                    let can_prev = p.as_ref().and_then(|x| x.get_property::<bool>("CanGoPrevious").ok()).unwrap_or(true);
                    let can_next = p.as_ref().and_then(|x| x.get_property::<bool>("CanGoNext").ok()).unwrap_or(true);
                    let app = b
                        .strip_prefix("org.mpris.MediaPlayer2.")
                        .unwrap_or(b)
                        .split('.')
                        .next()
                        .unwrap_or(b)
                        .to_string();
                    Player {
                        key: i as u64 + 1,
                        app,
                        playing,
                        can_play_pause: can_play || can_pause,
                        can_prev,
                        can_next,
                    }
                })
                .collect();
            if players != last_players {
                last_players = players.clone();
                post_players(players.clone());
            }
            // Prefer an actively playing source unless the user explicitly cycled to a specific bus.
            if let Some(ref pb) = pinned_bus {
                if let Some(pos) = buses.iter().position(|b| b == pb) {
                    idx = pos;
                } else {
                    pinned_bus = None;
                }
            }
            if pinned_bus.is_none() {
                if let Some(pos) = players.iter().position(|p| p.playing) {
                    idx = pos;
                }
            }
            let cur_idx = if buses.is_empty() { 0 } else { idx % buses.len() };
            let current = buses.get(cur_idx);
            let read = current.and_then(|b| read_track(&conn, b, cur_idx, buses.len(), &mut cover_cache));
            let (track, track_id) = match read {
                Some((t, tid)) => (Some(t), tid),
                None => (None, None),
            };
            let playing_now = track.as_ref().is_some_and(|t| t.playing);
            let cur_pos = track.as_ref().map(|t| t.position).unwrap_or(0.0);
            let sig = track.as_ref().map(|t| {
                (t.title.clone(), t.artist.clone(), t.playing, t.sources, t.cover.is_some())
            });
            if force_post || sig != last_sig {
                force_post = false;
                last_sig = sig;
                post(track);
            }
            let wait = if playing_now { Duration::from_secs(2) } else { Duration::from_secs(5) };
            match rx.recv_timeout(wait) {
                Ok(cmd) => match cmd {
                    Cmd::Source(n) if !buses.is_empty() => {
                        idx = n % buses.len();
                        pinned_bus = Some(buses[idx].clone());
                        force_post = true;
                    }
                    Cmd::Toggle => {
                        if let Some(b) = current {
                            if let Ok(p) = Proxy::new(&conn, b.as_str(), "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player") {
                                let _ = p.call_noreply("PlayPause", &());
                                force_post = true;
                            }
                        }
                    }
                    Cmd::Next => {
                        if let Some(b) = current {
                            if let Ok(p) = Proxy::new(&conn, b.as_str(), "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player") {
                                let _ = p.call_noreply("Next", &());
                                force_post = true;
                            }
                        }
                    }
                    Cmd::Prev => {
                        if let Some(b) = current {
                            if let Ok(p) = Proxy::new(&conn, b.as_str(), "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player") {
                                let _ = p.call_noreply("Previous", &());
                                force_post = true;
                            }
                        }
                    }
                    Cmd::Seek(sec) => {
                        if let Some(b) = current {
                            if let Ok(p) = Proxy::new(&conn, b.as_str(), "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Player") {
                                let target_us = (sec.max(0.0) * 1_000_000.0) as i64;
                                let set_ok = track_id
                                    .as_deref()
                                    .and_then(|id| ObjectPath::try_from(id).ok())
                                    .is_some_and(|op| p.call_noreply("SetPosition", &(op, target_us)).is_ok());
                                if !set_ok {
                                    let delta_us = ((sec - cur_pos) * 1_000_000.0) as i64;
                                    let _ = p.call_noreply("Seek", &(delta_us,));
                                }
                                force_post = true;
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
                                force_post = true;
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
