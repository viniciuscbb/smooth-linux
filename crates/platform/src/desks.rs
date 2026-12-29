//! Virtual desktops on X11 via EWMH (`_NET_NUMBER_OF_DESKTOPS`, `_NET_CURRENT_DESKTOP`,
//! `_NET_DESKTOP_NAMES`), with instant `PropertyNotify` updates and GNOME Activities Overview.
use crate::Post;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ClientMessageEvent, ConnectionExt as _, EventMask,
};
use x11rb::protocol::Event;
use x11rb::rust_connection::RustConnection;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Desk {
    /// Stable identifier (index string on EWMH).
    pub id: String,
    /// Workspace name if configured, otherwise empty (UI shows "Desktop N").
    pub name: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Desks {
    pub all: Vec<Desk>,
    pub shown: usize,
}

fn atom(c: &RustConnection, name: &[u8]) -> Option<u32> {
    Some(c.intern_atom(false, name).ok()?.reply().ok()?.atom)
}

fn read_u32(c: &RustConnection, root: u32, prop: u32) -> Option<u32> {
    let r = c.get_property(false, root, prop, AtomEnum::CARDINAL, 0, 1).ok()?.reply().ok()?;
    let val = r.value32()?.next();
    val
}

fn read_names(c: &RustConnection, root: u32, prop: u32) -> Vec<String> {
    let Ok(cookie) = c.get_property(false, root, prop, AtomEnum::ANY, 0, 4096) else { return vec![] };
    let Ok(reply) = cookie.reply() else { return vec![] };
    if reply.value.is_empty() {
        return vec![];
    }
    reply
        .value
        .split(|&b| b == 0)
        .map(|s| String::from_utf8_lossy(s).trim().to_string())
        .collect()
}

fn snapshot(c: &RustConnection, root: u32, a_num: u32, a_cur: u32, a_names: u32) -> Desks {
    let count = read_u32(c, root, a_num).unwrap_or(1).clamp(1, 32) as usize;
    let shown = (read_u32(c, root, a_cur).unwrap_or(0) as usize).min(count.saturating_sub(1));
    let names = read_names(c, root, a_names);
    let all = (0..count)
        .map(|i| Desk {
            id: i.to_string(),
            name: names.get(i).cloned().unwrap_or_default(),
        })
        .collect();
    Desks { all, shown }
}

/// Keeps the watcher alive until dropped.
pub struct Watch(Arc<AtomicBool>);
impl Drop for Watch {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Watch EWMH desktop properties on X11; posts immediately and whenever workspaces change.
pub fn watch(post: Post<Desks>) -> Option<Watch> {
    if std::env::var_os("DISPLAY").is_none() {
        return None;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let stop_bg = stop.clone();
    crate::util::thread("desks", move || {
        let Ok((conn, screen_num)) = RustConnection::connect(None) else { return };
        let root = conn.setup().roots[screen_num].root;
        let (Some(a_num), Some(a_cur), Some(a_names)) = (
            atom(&conn, b"_NET_NUMBER_OF_DESKTOPS"),
            atom(&conn, b"_NET_CURRENT_DESKTOP"),
            atom(&conn, b"_NET_DESKTOP_NAMES"),
        ) else {
            return;
        };
        let _ = conn.change_window_attributes(root, &ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE));
        let _ = conn.flush();

        let mut last = snapshot(&conn, root, a_num, a_cur, a_names);
        post(last.clone());

        while !stop_bg.load(Ordering::Relaxed) {
            match conn.poll_for_event() {
                Ok(Some(Event::PropertyNotify(ev))) => {
                    if ev.atom == a_num || ev.atom == a_cur || ev.atom == a_names {
                        let now = snapshot(&conn, root, a_num, a_cur, a_names);
                        if now != last {
                            last = now.clone();
                            post(now);
                        }
                    }
                }
                Ok(Some(_)) => {}
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(80)),
                Err(_) => break,
            }
        }
    });
    Some(Watch(stop))
}

fn send_root_msg(atom_name: &[u8], data: [u32; 5]) -> bool {
    let Ok((conn, screen_num)) = RustConnection::connect(None) else { return false };
    let root = conn.setup().roots[screen_num].root;
    let Some(a) = atom(&conn, atom_name) else { return false };
    let ev = ClientMessageEvent::new(32, root, a, data);
    let mask = EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY;
    let ok = conn.send_event(false, root, mask, ev).is_ok() && conn.flush().is_ok();
    ok
}

/// Move `by` virtual desktops relative to the current one (positive = right, negative = left).
pub fn go(by: isize) -> bool {
    if by == 0 {
        return true;
    }
    let Ok((conn, screen_num)) = RustConnection::connect(None) else { return false };
    let root = conn.setup().roots[screen_num].root;
    let (Some(a_num), Some(a_cur)) = (atom(&conn, b"_NET_NUMBER_OF_DESKTOPS"), atom(&conn, b"_NET_CURRENT_DESKTOP")) else {
        return false;
    };
    let count = read_u32(&conn, root, a_num).unwrap_or(1).max(1) as isize;
    let cur = read_u32(&conn, root, a_cur).unwrap_or(0) as isize;
    let target = (cur + by).clamp(0, count - 1) as u32;
    if target as isize == cur {
        return false;
    }
    send_root_msg(b"_NET_CURRENT_DESKTOP", [target, 0, 0, 0, 0])
}

/// Add a new virtual desktop and switch to it.
pub fn add() -> bool {
    let Ok((conn, screen_num)) = RustConnection::connect(None) else { return false };
    let root = conn.setup().roots[screen_num].root;
    let Some(a_num) = atom(&conn, b"_NET_NUMBER_OF_DESKTOPS") else { return false };
    let count = read_u32(&conn, root, a_num).unwrap_or(1).clamp(1, 31);
    let ok = send_root_msg(b"_NET_NUMBER_OF_DESKTOPS", [count + 1, 0, 0, 0, 0]);
    if ok {
        let _ = send_root_msg(b"_NET_CURRENT_DESKTOP", [count, 0, 0, 0, 0]);
    }
    ok
}

/// Close the current virtual desktop (when more than one exists).
pub fn close() -> bool {
    let Ok((conn, screen_num)) = RustConnection::connect(None) else { return false };
    let root = conn.setup().roots[screen_num].root;
    let (Some(a_num), Some(a_cur)) = (atom(&conn, b"_NET_NUMBER_OF_DESKTOPS"), atom(&conn, b"_NET_CURRENT_DESKTOP")) else {
        return false;
    };
    let count = read_u32(&conn, root, a_num).unwrap_or(1);
    if count <= 1 {
        return false;
    }
    let cur = read_u32(&conn, root, a_cur).unwrap_or(0);
    if cur + 1 >= count {
        let _ = send_root_msg(b"_NET_CURRENT_DESKTOP", [count - 2, 0, 0, 0, 0]);
    }
    send_root_msg(b"_NET_NUMBER_OF_DESKTOPS", [count - 1, 0, 0, 0, 0])
}

/// Open GNOME Activities Overview / workspace switcher.
pub fn task_view() -> bool {
    Command::new("gdbus")
        .args([
            "call",
            "--session",
            "--dest",
            "org.gnome.Shell",
            "--object-path",
            "/org/gnome/Shell",
            "--method",
            "org.freedesktop.DBus.Properties.Set",
            "org.gnome.Shell",
            "OverviewActive",
            "<true>",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}
