//! System tray (StatusNotifierItem) discovery over D-Bus with `IconPixmap` ARGB32 decoding and PID lookup.
use crate::image::Pixels;
use crate::Post;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::time::Duration;
use zbus::blocking::{Connection, Proxy};

static TRAY_RUNNING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Icon {
    pub hwnd: isize,
    pub uid: u32,
    pub pin_key: String,
    pub tip: String,
    pub image: Option<Arc<Pixels>>,
    pub hidden: bool,
    pub service: String,
    pub path: String,
}

impl Icon {
    pub fn available(&self) -> bool {
        !self.hidden
    }
    pub fn of_windows(&self) -> bool {
        false
    }
}

pub type Badges = HashMap<isize, Arc<Pixels>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    Going,
    Paused,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub percent: u8,
    pub pace: Pace,
}

#[derive(Clone, Debug)]
pub enum Event {
    Icons(Vec<Icon>),
    Badges(Badges),
    Progress(HashMap<isize, Progress>),
    Balloon { hwnd: isize, title: String, body: String, icon: Option<Icon> },
}

pub fn return_tasks() {}
pub fn ask_again() {}
pub fn balloon_clicked(_i: &Icon) -> bool {
    false
}
pub fn window_pid(_w: isize) -> u32 {
    0
}

#[derive(Default)]
pub struct Hover;
impl Hover {
    pub fn to(&mut self, _i: &Icon, _x: i32, _y: i32, _place: smooth_core::Rect) {}
    pub fn rest(&mut self) {}
    pub fn end(&mut self) {}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    Left,
    Double,
    Right,
    Middle,
}

/// Decode a StatusNotifierItem `IconPixmap` (`a(iiay)` in big-endian ARGB32) into premultiplied BGRA.
fn decode_pixmap(pixmaps: Vec<(i32, i32, Vec<u8>)>) -> Option<Pixels> {
    let best = pixmaps
        .into_iter()
        .filter(|(w, h, data)| *w > 0 && *h > 0 && data.len() >= (*w as usize) * (*h as usize) * 4)
        .min_by_key(|(w, h, _)| {
            let side = (*w).max(*h);
            // Prefer >= 24px icons closest to 32px; fall back to largest available if all smaller.
            if side >= 24 { (side - 32).abs() } else { 1000 - side }
        })?;
    let (w, h, raw) = (best.0 as u32, best.1 as u32, best.2);
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for px in raw[..(w as usize * h as usize * 4)].chunks_exact(4) {
        let (a, r, g, b) = (px[0], px[1], px[2], px[3]);
        let a16 = a as u16;
        let pm = |v: u8| ((v as u16 * a16 + 127) / 255) as u8;
        bgra.push(pm(b));
        bgra.push(pm(g));
        bgra.push(pm(r));
        bgra.push(a);
    }
    let p = Pixels { w, h, bgra };
    Some(if w > 48 || h > 48 { p.shrink(32, 32) } else { p })
}

fn load_theme_icon(theme_path: &str, name: &str) -> Option<Pixels> {
    if theme_path.is_empty() || name.is_empty() {
        return None;
    }
    let dir = Path::new(theme_path);
    for ext in ["png", "svg"] {
        let p = dir.join(format!("{name}.{ext}"));
        if p.is_file() {
            if let Ok(px) = crate::image::load(&p.to_string_lossy(), 32) {
                return Some(px);
            }
        }
    }
    None
}

fn fetch_items(conn: &Connection, cache: &mut HashMap<String, (String, Option<Arc<Pixels>>)>) -> Vec<Icon> {
    let Ok(watcher) = Proxy::new(
        conn,
        "org.kde.StatusNotifierWatcher",
        "/StatusNotifierWatcher",
        "org.kde.StatusNotifierWatcher",
    ) else {
        return vec![];
    };
    let Ok(items) = watcher.get_property::<Vec<String>>("RegisteredStatusNotifierItems") else {
        return vec![];
    };
    let mut out = vec![];
    let mut active_keys = Vec::with_capacity(items.len());
    for (idx, raw) in items.into_iter().enumerate() {
        let (service, path) = raw
            .split_once('/')
            .map(|(s, p)| (s.to_string(), format!("/{p}")))
            .unwrap_or((raw, "/StatusNotifierItem".into()));
        let pin_key = format!("{service}{path}");
        active_keys.push(pin_key.clone());
        let proxy = Proxy::new(conn, service.as_str(), path.as_str(), "org.kde.StatusNotifierItem").ok();
        let tip = proxy
            .as_ref()
            .and_then(|p| p.get_property::<String>("Title").ok().filter(|s| !s.is_empty()))
            .or_else(|| proxy.as_ref().and_then(|p| p.get_property::<String>("Id").ok().filter(|s| !s.is_empty())))
            .unwrap_or_else(|| service.clone());
        let icon_name = proxy
            .as_ref()
            .and_then(|p| p.get_property::<String>("IconName").ok())
            .unwrap_or_default();
        let image = if let Some((cached_name, cached_img)) = cache.get(&pin_key) {
            if cached_name == &icon_name && cached_img.is_some() {
                cached_img.clone()
            } else {
                None
            }
        } else {
            None
        }
        .or_else(|| {
            let from_name = (!icon_name.is_empty()).then(|| {
                crate::apps::icon(&icon_name, 32, false).or_else(|| {
                    let theme_path = proxy
                        .as_ref()
                        .and_then(|p| p.get_property::<String>("IconThemePath").ok())
                        .unwrap_or_default();
                    load_theme_icon(&theme_path, &icon_name)
                })
            }).flatten();
            let from_pixmap = from_name.or_else(|| {
                let raw_pm = proxy
                    .as_ref()
                    .and_then(|p| p.get_property::<Vec<(i32, i32, Vec<u8>)>>("IconPixmap").ok())?;
                decode_pixmap(raw_pm)
            });
            let arc = from_pixmap.map(Arc::new);
            cache.insert(pin_key.clone(), (icon_name.clone(), arc.clone()));
            arc
        });
        let status = proxy
            .as_ref()
            .and_then(|p| p.get_property::<String>("Status").ok())
            .unwrap_or_default();
        drop(proxy);
        out.push(Icon {
            hwnd: idx as isize + 1,
            uid: idx as u32 + 1,
            pin_key,
            tip,
            image,
            hidden: status.eq_ignore_ascii_case("Passive"),
            service,
            path,
        });
    }
    cache.retain(|k, _| active_keys.contains(k));
    out
}

pub fn start(post: Post<Event>) {
    if TRAY_RUNNING.swap(true, Relaxed) {
        return;
    }
    crate::util::thread("tray", move || {
        let Ok(conn) = Connection::session() else {
            TRAY_RUNNING.store(false, Relaxed);
            return;
        };
        let mut last_sig: Vec<(String, String, bool)> = vec![];
        let mut cache: HashMap<String, (String, Option<Arc<Pixels>>)> = HashMap::new();
        while TRAY_RUNNING.load(Relaxed) {
            let items = fetch_items(&conn, &mut cache);
            let sig: Vec<(String, String, bool)> = items
                .iter()
                .map(|i| (i.pin_key.clone(), i.tip.clone(), i.hidden))
                .collect();
            if sig != last_sig {
                last_sig = sig;
                post(Event::Icons(items));
            }
            std::thread::sleep(Duration::from_secs(8));
        }
    });
}

pub fn stop() {
    TRAY_RUNNING.store(false, Relaxed);
}

pub fn click(i: &Icon, c: Click, x: i32, y: i32, _place: smooth_core::Rect) {
    let Ok(conn) = Connection::session() else { return };
    let Ok(p) = Proxy::new(&conn, i.service.as_str(), i.path.as_str(), "org.kde.StatusNotifierItem") else { return };
    match c {
        Click::Right => {
            let _ = p.call_noreply("ContextMenu", &(x, y));
        }
        Click::Middle => {
            let _ = p.call_noreply("SecondaryActivate", &(x, y));
        }
        Click::Left | Click::Double => {
            let _ = p.call_noreply("Activate", &(x, y));
        }
    }
}

pub fn owner_pid(i: &Icon) -> u32 {
    if i.service.is_empty() {
        return 0;
    }
    let Ok(conn) = Connection::session() else { return 0 };
    let Ok(dbus) = Proxy::new(&conn, "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus") else {
        return 0;
    };
    dbus.call::<_, _, u32>("GetConnectionUnixProcessID", &(i.service.as_str(),)).unwrap_or(0)
}

pub fn double_click_time() -> Duration {
    Duration::from_millis(400)
}
