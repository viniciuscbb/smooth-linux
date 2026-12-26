//! System tray (StatusNotifierItem) discovery over D-Bus.
use crate::image::Pixels;
use crate::Post;
use std::sync::Arc;
use std::time::Duration;
use zbus::blocking::{Connection, Proxy};

#[derive(Clone, Debug, Default)]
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

#[derive(Clone, Debug)]
pub enum Event {
    Icons(Vec<Icon>),
    Balloon { hwnd: isize, title: String, body: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    Left,
    Double,
    Right,
    Middle,
}

fn fetch_items(conn: &Connection) -> Vec<Icon> {
    let Ok(watcher) = Proxy::new(conn, "org.kde.StatusNotifierWatcher", "/StatusNotifierWatcher", "org.kde.StatusNotifierWatcher") else {
        return vec![];
    };
    let Ok(items) = watcher.get_property::<Vec<String>>("RegisteredStatusNotifierItems") else {
        return vec![];
    };
    let mut out = vec![];
    for (idx, raw) in items.into_iter().enumerate() {
        let (service, path) = raw.split_once('/').map(|(s, p)| (s.to_string(), format!("/{p}"))).unwrap_or((raw, "/StatusNotifierItem".into()));
        let tip = Proxy::new(conn, service.as_str(), path.as_str(), "org.kde.StatusNotifierItem")
            .ok()
            .and_then(|p| p.get_property::<String>("Title").ok().or_else(|| p.get_property::<String>("Id").ok()))
            .unwrap_or_else(|| service.clone());
        let icon_name = Proxy::new(conn, service.as_str(), path.as_str(), "org.kde.StatusNotifierItem")
            .ok()
            .and_then(|p| p.get_property::<String>("IconName").ok())
            .unwrap_or_default();
        let image = (!icon_name.is_empty()).then(|| crate::apps::icon(&icon_name, 32)).flatten().map(Arc::new);
        out.push(Icon {
            hwnd: idx as isize + 1,
            uid: idx as u32 + 1,
            pin_key: format!("{service}{path}"),
            tip,
            image,
            hidden: false,
            service,
            path,
        });
    }
    out
}

pub fn start(post: Post<Event>) {
    crate::util::thread("tray", move || {
        let Ok(conn) = Connection::session() else { return };
        let mut last_keys: Vec<String> = vec![];
        loop {
            let items = fetch_items(&conn);
            let keys: Vec<String> = items.iter().map(|i| i.pin_key.clone()).collect();
            if keys != last_keys {
                last_keys = keys;
                post(Event::Icons(items));
            }
            std::thread::sleep(Duration::from_secs(5));
        }
    });
}

pub fn stop() {}

pub fn click(i: &Icon, c: Click, x: i32, y: i32) {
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

pub fn owner_pid(_i: &Icon) -> u32 {
    0
}

pub fn double_click_time() -> Duration {
    Duration::from_millis(400)
}
