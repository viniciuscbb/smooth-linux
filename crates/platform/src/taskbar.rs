//! Crash-safe Zorin OS taskbar hide/restore and X11 strut reservation (`_NET_WM_STRUT_PARTIAL`).
use crate::util::{data_dir, Monitor};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, PropMode};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

pub const PLACE: &str = "--strip";
const DOCK_EXTENSIONS: &[&str] = &[
    "zorin-dash@zorinos.com",
    "zorin-taskbar@zorinos.com",
    "dash-to-dock@micxgx.gmail.com",
    "ubuntu-dock@ubuntu.com",
    "dash-to-panel@jderose9.github.com",
    "dock-from-dash@fthx",
];

fn note() -> PathBuf {
    data_dir().join("taskbar.txt")
}

fn parse_uuid_lines(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect()
}

fn parse_gvariant_list(text: &str) -> Vec<String> {
    let inner = text.trim();
    if inner.starts_with("@as") {
        return vec![];
    }
    inner
        .trim_matches(|c| c == '[' || c == ']')
        .split(',')
        .map(|p| p.trim().trim_matches('\'').trim_matches('"'))
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

fn enabled_extensions() -> Vec<String> {
    if let Ok(out) = Command::new("gnome-extensions")
        .args(["list", "--enabled"])
        .stderr(Stdio::null())
        .output()
    {
        if out.status.success() {
            let list = parse_uuid_lines(&String::from_utf8_lossy(&out.stdout));
            if !list.is_empty() {
                return list;
            }
        }
    }
    crate::util::gsettings_get("org.gnome.shell", "enabled-extensions")
        .map(|s| parse_gvariant_list(&s))
        .unwrap_or_default()
}

fn ext_cmd(action: &str, uuid: &str) {
    let _ = Command::new("gnome-extensions")
        .args([action, uuid])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

pub fn explorer_bars() -> Vec<isize> {
    vec![]
}

pub fn hidden() -> bool {
    note().exists()
}

pub fn hide() {
    if hidden() {
        return;
    }
    let enabled = enabled_extensions();
    let to_hide: Vec<&str> = DOCK_EXTENSIONS
        .iter()
        .copied()
        .filter(|uuid| enabled.iter().any(|e| e == uuid))
        .collect();
    if to_hide.is_empty() {
        return;
    }
    let _ = smooth_core::store::write_atomic(&note(), to_hide.join("\n").as_bytes());
    for uuid in to_hide {
        ext_cmd("disable", uuid);
    }
}

pub fn cover() {}

pub fn cover_again() {}

pub fn give_back(_time: Duration) {
    restore();
}

pub fn restore() {
    crate::keys::restore_gnome_keys();
    let Ok(text) = std::fs::read_to_string(note()) else { return };
    for uuid in text.lines().map(str::trim).filter(|s| !s.is_empty()) {
        ext_cmd("enable", uuid);
    }
    let _ = std::fs::remove_file(note());
}

pub fn finish(_time: Duration) -> bool {
    true
}

pub fn settle() {}

pub fn place(_args: &[String]) {}

/// Reserves a screen edge via EWMH `_NET_WM_STRUT_PARTIAL` on our overlay window.
pub struct Strip {
    wid: u32,
}

impl Strip {
    pub fn new(hwnd: isize, _message: u32) -> Strip {
        Strip { wid: hwnd as u32 }
    }
    pub fn set(&self, m: &Monitor, top: bool, height: i32) {
        if self.wid == 0 || std::env::var_os("DISPLAY").is_none() {
            return;
        }
        let Ok((conn, screen_num)) = RustConnection::connect(None) else { return };
        let screen_h = conn.setup().roots[screen_num].height_in_pixels as i32;
        let Some(strut_p) = conn.intern_atom(false, b"_NET_WM_STRUT_PARTIAL").ok().and_then(|c| c.reply().ok()).map(|r| r.atom) else { return };
        let Some(strut) = conn.intern_atom(false, b"_NET_WM_STRUT").ok().and_then(|c| c.reply().ok()).map(|r| r.atom) else { return };
        let h = height.max(0) as u32;
        let start_x = m.x.max(0) as u32;
        let end_x = (m.x + m.w - 1).max(0) as u32;
        let (top_h, bot_h) = if top { (h, 0) } else { (0, ((screen_h - (m.y + m.h)).max(0) as u32) + h) };
        let vals12: [u32; 12] = if top {
            [0, 0, top_h, 0, 0, 0, 0, 0, start_x, end_x, 0, 0]
        } else {
            [0, 0, 0, bot_h, 0, 0, 0, 0, 0, 0, start_x, end_x]
        };
        let vals4: [u32; 4] = [0, 0, top_h, bot_h];
        let _ = conn.change_property32(PropMode::REPLACE, self.wid, strut_p, AtomEnum::CARDINAL, &vals12);
        let _ = conn.change_property32(PropMode::REPLACE, self.wid, strut, AtomEnum::CARDINAL, &vals4);
        let _ = conn.flush();
    }
}

impl Drop for Strip {
    fn drop(&mut self) {
        if self.wid == 0 || std::env::var_os("DISPLAY").is_none() {
            return;
        }
        if let Ok((conn, _)) = RustConnection::connect(None) {
            if let Ok(Ok(r)) = conn.intern_atom(false, b"_NET_WM_STRUT_PARTIAL").map(|c| c.reply()) {
                let _ = conn.delete_property(self.wid, r.atom);
            }
            if let Ok(Ok(r)) = conn.intern_atom(false, b"_NET_WM_STRUT").map(|c| c.reply()) {
                let _ = conn.delete_property(self.wid, r.atom);
            }
            let _ = conn.flush();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parse_enabled_lists() {
        let lines = "zorin-dash@zorinos.com\n\nzorin-taskbar@zorinos.com\n";
        assert_eq!(parse_uuid_lines(lines), vec!["zorin-dash@zorinos.com", "zorin-taskbar@zorinos.com"]);
        let gv = "['zorin-taskbar@zorinos.com', 'zorin-menu@zorinos.com']";
        assert_eq!(parse_gvariant_list(gv), vec!["zorin-taskbar@zorinos.com", "zorin-menu@zorinos.com"]);
        assert!(parse_gvariant_list("@as []").is_empty());
    }
}
