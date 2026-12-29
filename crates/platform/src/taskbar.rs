//! Crash-safe Zorin/GNOME taskbar & top-bar hide/restore, and WM-managed X11 strut reservation (`_NET_WM_STRUT_PARTIAL`).
use crate::util::{data_dir, home_dir, Monitor};
use std::cell::Cell;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::shape::{self, SK, SO};
use x11rb::protocol::xproto::{
    self, AtomEnum, ClientMessageEvent, ColormapAlloc, ConfigureWindowAux, ConnectionExt as _, CreateWindowAux,
    EventMask, PropMode, StackMode, VisualClass, WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

pub const PLACE: &str = "--strip";
pub const HIDE_PANEL_UUID: &str = "smooth-hide-panel@smooth-linux";
const DISABLE_PREFIX: &str = "disable:";

const DOCK_EXTENSIONS: &[&str] = &[
    "zorin-dash@zorinos.com",
    "zorin-taskbar@zorinos.com",
    "dash-to-dock@micxgx.gmail.com",
    "ubuntu-dock@ubuntu.com",
    "dash-to-panel@jderose9.github.com",
    "dock-from-dash@fthx",
];

const HIDE_PANEL_METADATA: &str = r#"{
  "uuid": "smooth-hide-panel@smooth-linux",
  "name": "Smooth Hide Top Panel",
  "description": "Temporarily hides the GNOME top bar while Smooth is running and restores it on exit.",
  "shell-version": ["45", "46", "47", "48", "49"]
}
"#;

const HIDE_PANEL_JS: &str = r#"import * as Main from 'resource:///org/gnome/shell/ui/main.js';
import { Extension } from 'resource:///org/gnome/shell/extensions/extension.js';

export default class SmoothHidePanelExtension extends Extension {
    _apply() {
        const box = this._box ?? Main.layoutManager.panelBox;
        if (!box) return;
        this._applying = true;
        try {
            try {
                Main.layoutManager.removeChrome(box);
            } catch (_) {}
            Main.layoutManager.addChrome(box, {
                affectsStruts: false,
                trackFullscreen: false,
                affectsInputRegion: false,
            });
            box.set_height(0);
            box.hide();
            if (Main.panel) {
                Main.panel.hide();
            }
            if (typeof Main.layoutManager._queueUpdateRegions === 'function') {
                Main.layoutManager._queueUpdateRegions();
            }
        } finally {
            this._applying = false;
        }
    }

    enable() {
        const box = Main.layoutManager.panelBox;
        this._box = box;
        this._applying = false;
        this._apply();
        this._visId = box.connect('notify::visible', () => {
            if (!this._applying && box.visible) {
                box.hide();
            }
        });
        this._heightId = box.connect('notify::height', () => {
            if (!this._applying && box.height > 0) {
                box.set_height(0);
            }
        });
        if (Main.panel) {
            this._panelVisId = Main.panel.connect('notify::visible', () => {
                if (!this._applying && Main.panel.visible) {
                    Main.panel.hide();
                }
            });
        }
        this._monId = Main.layoutManager.connect('monitors-changed', () => {
            this._apply();
        });
    }

    disable() {
        const box = this._box ?? Main.layoutManager.panelBox;
        this._applying = true;
        try {
            if (this._visId && box) {
                box.disconnect(this._visId);
                this._visId = 0;
            }
            if (this._heightId && box) {
                box.disconnect(this._heightId);
                this._heightId = 0;
            }
            if (this._panelVisId && Main.panel) {
                Main.panel.disconnect(this._panelVisId);
                this._panelVisId = 0;
            }
            if (this._monId) {
                Main.layoutManager.disconnect(this._monId);
                this._monId = 0;
            }
            if (box) {
                try {
                    Main.layoutManager.removeChrome(box);
                } catch (_) {}
                Main.layoutManager.addChrome(box, {
                    affectsStruts: true,
                    trackFullscreen: true,
                });
                box.set_height(-1);
                box.show();
            }
            if (Main.panel) {
                Main.panel.show();
            }
            if (typeof Main.layoutManager._queueUpdateRegions === 'function') {
                Main.layoutManager._queueUpdateRegions();
            }
        } finally {
            this._applying = false;
            this._box = null;
        }
    }
}
"#;

static TOP_BAR_NEEDS_RELOAD: AtomicBool = AtomicBool::new(false);
static HIDDEN_IN_SESSION: AtomicBool = AtomicBool::new(false);
static TASKBAR_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

fn tb_lock() -> &'static Mutex<()> {
    TASKBAR_LOCK.get_or_init(|| Mutex::new(()))
}

fn note() -> PathBuf {
    data_dir().join("taskbar.txt")
}

fn hide_panel_dir() -> Option<PathBuf> {
    home_dir().map(|h| h.join(".local/share/gnome-shell/extensions").join(HIDE_PANEL_UUID))
}

fn is_gnome_session() -> bool {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_lowercase();
    desktop.contains("gnome") || desktop.contains("zorin") || desktop.contains("ubuntu")
}

/// Write the lightweight GNOME Shell companion extension that hides the built-in top panel while Smooth runs.
/// Returns `true` if files were freshly created or updated.
pub fn install_hide_panel_extension() -> bool {
    let Some(dir) = hide_panel_dir() else { return false };
    let meta = dir.join("metadata.json");
    let js = dir.join("extension.js");
    let up_to_date = std::fs::read_to_string(&meta).is_ok_and(|s| s == HIDE_PANEL_METADATA)
        && std::fs::read_to_string(&js).is_ok_and(|s| s == HIDE_PANEL_JS);
    if up_to_date {
        return false;
    }
    let _ = std::fs::create_dir_all(&dir);
    let _ = smooth_core::store::write_atomic(&meta, HIDE_PANEL_METADATA.as_bytes());
    let _ = smooth_core::store::write_atomic(&js, HIDE_PANEL_JS.as_bytes());
    true
}

/// Remove the companion top-panel hider extension (used by `--uninstall`).
pub fn remove_hide_panel_extension() {
    let _ = ext_cmd("disable", HIDE_PANEL_UUID);
    remove_from_gsettings(HIDE_PANEL_UUID);
    if let Some(dir) = hide_panel_dir() {
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// Whether GNOME Shell has already discovered `smooth-hide-panel@smooth-linux`.
pub fn hide_panel_loaded() -> bool {
    Command::new("gnome-extensions")
        .args(["info", HIDE_PANEL_UUID])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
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

fn ext_cmd(action: &str, uuid: &str) -> bool {
    Command::new("gnome-extensions")
        .args([action, uuid])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn format_gvariant_list(items: &[String]) -> String {
    if items.is_empty() {
        return "@as []".into();
    }
    let inner: Vec<String> = items.iter().map(|s| format!("'{}'", s.replace('\'', "\\'"))).collect();
    format!("[{}]", inner.join(", "))
}

fn gsettings_set_ext_list(key: &str, items: &[String]) {
    let val = format_gvariant_list(items);
    let _ = Command::new("gsettings")
        .args(["set", "org.gnome.shell", key, &val])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Queue `uuid` in GNOME's `enabled-extensions` so it activates automatically as soon as GNOME Shell reloads.
fn ensure_enabled_in_gsettings(uuid: &str) {
    if let Some(raw) = crate::util::gsettings_get("org.gnome.shell", "disabled-extensions") {
        let mut dis = parse_gvariant_list(&raw);
        let before = dis.len();
        dis.retain(|e| e != uuid);
        if dis.len() != before {
            gsettings_set_ext_list("disabled-extensions", &dis);
        }
    }
    if let Some(raw) = crate::util::gsettings_get("org.gnome.shell", "enabled-extensions") {
        let mut en = parse_gvariant_list(&raw);
        if !en.iter().any(|e| e == uuid) {
            en.push(uuid.to_string());
            gsettings_set_ext_list("enabled-extensions", &en);
        }
    }
}

/// Remove `uuid` from GNOME's `enabled-extensions` so a queued extension never activates after Smooth exits.
fn remove_from_gsettings(uuid: &str) {
    if let Some(raw) = crate::util::gsettings_get("org.gnome.shell", "enabled-extensions") {
        let mut en = parse_gvariant_list(&raw);
        let before = en.len();
        en.retain(|e| e != uuid);
        if en.len() != before {
            gsettings_set_ext_list("enabled-extensions", &en);
        }
    }
}

/// Whether GNOME Shell needs a one-time reload (`Alt+F2 -> r -> Enter` on X11) to discover `smooth-hide-panel@smooth-linux`.
pub fn top_bar_needs_reload() -> bool {
    TOP_BAR_NEEDS_RELOAD.load(Relaxed)
}

pub fn explorer_bars() -> Vec<isize> {
    vec![]
}

pub fn main_bar() -> isize {
    0
}

pub fn close_start() {}

pub fn open_start() {
    let _ = crate::desks::task_view();
}

pub fn calm(_time: Duration) -> bool {
    true
}

pub fn strip_rect(m: &Monitor, edge: smooth_core::config::Edge, deep: i32) -> (i32, i32, i32, i32) {
    use smooth_core::config::Edge;
    let d = deep.max(1);
    match edge {
        Edge::Bottom => (m.x, m.y + m.h - d, m.x + m.w, m.y + m.h),
        Edge::Top => (m.x, m.y, m.x + m.w, m.y + d),
        Edge::Left => (m.x, m.y, m.x + d, m.y + m.h),
        Edge::Right => (m.x + m.w - d, m.y, m.x + m.w, m.y + m.h),
    }
}

pub fn strip_uncovered(work: (i32, i32, i32, i32), m: &Monitor, edge: smooth_core::config::Edge, deep: i32) -> bool {
    use smooth_core::config::Edge;
    let d = deep.max(0);
    match edge {
        Edge::Bottom => work.3 > m.y + m.h - d + 4,
        Edge::Top => work.1 < m.y + d - 4,
        Edge::Left => work.0 < m.x + d - 4,
        Edge::Right => work.2 > m.x + m.w - d + 4,
    }
}

#[derive(Clone, Copy, Default)]
pub struct Rooms;

impl Rooms {
    pub fn now() -> Rooms {
        Rooms
    }
    pub fn follow(&mut self) {}
    pub fn follow_soon(self) {}
}

pub fn hidden() -> bool {
    note().exists()
}

fn enable_hide_panel() {
    if hide_panel_loaded() {
        let _ = ext_cmd("enable", HIDE_PANEL_UUID);
        TOP_BAR_NEEDS_RELOAD.store(false, Relaxed);
    } else {
        ensure_enabled_in_gsettings(HIDE_PANEL_UUID);
        TOP_BAR_NEEDS_RELOAD.store(true, Relaxed);
    }
}

fn apply_saved_hide() {
    let Ok(text) = std::fs::read_to_string(note()) else { return };
    for line in text.lines().map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(uuid) = line.strip_prefix(DISABLE_PREFIX) {
            if uuid == HIDE_PANEL_UUID {
                enable_hide_panel();
            } else {
                let _ = ext_cmd("enable", uuid);
            }
        } else {
            let _ = ext_cmd("disable", line);
        }
    }
}

pub fn hide() {
    let _guard = tb_lock().lock();
    if HIDDEN_IN_SESSION.load(Relaxed) && hidden() {
        return;
    }
    let gnome = is_gnome_session();
    if gnome {
        install_hide_panel_extension();
    }
    if hidden() {
        // Re-assert saved hide state once per session (e.g. after a crash or once GNOME Shell reloads).
        apply_saved_hide();
        HIDDEN_IN_SESSION.store(true, Relaxed);
        return;
    }
    let enabled = enabled_extensions();
    let to_hide: Vec<&str> = DOCK_EXTENSIONS
        .iter()
        .copied()
        .filter(|uuid| enabled.iter().any(|e| e == uuid))
        .collect();
    let mut records: Vec<String> = to_hide.iter().map(|s| s.to_string()).collect();
    let hide_top = gnome && !enabled.iter().any(|e| e == HIDE_PANEL_UUID);
    if hide_top {
        records.push(format!("{DISABLE_PREFIX}{HIDE_PANEL_UUID}"));
    }
    if records.is_empty() {
        HIDDEN_IN_SESSION.store(true, Relaxed);
        return;
    }
    let _ = smooth_core::store::write_atomic(&note(), records.join("\n").as_bytes());
    for uuid in to_hide {
        let _ = ext_cmd("disable", uuid);
    }
    if hide_top {
        enable_hide_panel();
    }
    HIDDEN_IN_SESSION.store(true, Relaxed);
}

/// Hide the desktop taskbar/top bar on a background worker thread so Smooth's first frame never
/// waits on GNOME Shell D-Bus calls during login/boot.
pub fn hide_async(on_done: impl FnOnce() + Send + 'static) {
    crate::util::thread("taskbar-hide", move || {
        hide();
        on_done();
    });
}

pub fn cover() {
    if hidden() && TOP_BAR_NEEDS_RELOAD.load(Relaxed) && hide_panel_loaded() {
        let _ = ext_cmd("enable", HIDE_PANEL_UUID);
        TOP_BAR_NEEDS_RELOAD.store(false, Relaxed);
    }
}

pub fn cover_again() {
    cover();
}

pub fn give_back(_time: Duration) {
    restore();
}

pub fn restore() {
    let _guard = tb_lock().lock();
    crate::keys::restore_gnome_keys();
    HIDDEN_IN_SESSION.store(false, Relaxed);
    TOP_BAR_NEEDS_RELOAD.store(false, Relaxed);
    let Ok(text) = std::fs::read_to_string(note()) else { return };
    for line in text.lines().map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(uuid) = line.strip_prefix(DISABLE_PREFIX) {
            let _ = ext_cmd("disable", uuid);
            // Always clear from dconf/gsettings too, even if GNOME Shell D-Bus is already shutting down.
            remove_from_gsettings(uuid);
        } else if !ext_cmd("enable", line) {
            // During logout/reboot GNOME Shell may already have exited; ensure dconf re-enables the native dock for next boot.
            ensure_enabled_in_gsettings(line);
        }
    }
    let _ = std::fs::remove_file(note());
}

pub fn finish(_time: Duration) -> bool {
    true
}

pub fn settle() {}

pub fn place(_args: &[String]) {}

/// Toggle showing the desktop via EWMH `_NET_SHOWING_DESKTOP`.
pub fn toggle_desktop() -> bool {
    if std::env::var_os("DISPLAY").is_none() {
        return false;
    }
    let Ok((conn, screen_num)) = RustConnection::connect(None) else { return false };
    let root = conn.setup().roots[screen_num].root;
    let Some(atom) = intern(&conn, b"_NET_SHOWING_DESKTOP") else { return false };
    let showing = conn
        .get_property(false, root, atom, AtomEnum::CARDINAL, 0, 1)
        .ok()
        .and_then(|c| c.reply().ok())
        .and_then(|r| r.value32()?.next())
        .unwrap_or(0);
    let next = if showing == 0 { 1 } else { 0 };
    let ev = ClientMessageEvent::new(32, root, atom, [next, 0, 0, 0, 0]);
    let ok = conn
        .send_event(false, root, EventMask::SUBSTRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_REDIRECT, ev)
        .is_ok();
    let _ = conn.flush();
    ok
}

/// Open the desktop's Run dialog if available.
pub fn run_dialog() -> bool {
    Command::new("xdotool")
        .args(["key", "Alt+F2"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

/// The monitor's usable work area (`left, top, right, bottom`) from EWMH `_NET_WORKAREA`.
pub fn work_area(monitor: isize) -> Option<(i32, i32, i32, i32)> {
    let m = crate::util::monitors().into_iter().find(|x| x.id == monitor)?;
    if std::env::var_os("DISPLAY").is_none() {
        return Some((m.x, m.y, m.x + m.w, m.y + m.h));
    }
    let (conn, screen_num) = RustConnection::connect(None).ok()?;
    let root = conn.setup().roots[screen_num].root;
    let atom = intern(&conn, b"_NET_WORKAREA")?;
    let vals: Vec<u32> = conn
        .get_property(false, root, atom, AtomEnum::CARDINAL, 0, 4)
        .ok()?
        .reply()
        .ok()?
        .value32()?
        .collect();
    if vals.len() < 4 {
        return Some((m.x, m.y, m.x + m.w, m.y + m.h));
    }
    let (wx, wy, ww, wh) = (vals[0] as i32, vals[1] as i32, vals[2] as i32, vals[3] as i32);
    let l = wx.max(m.x);
    let t = wy.max(m.y);
    let r = (wx + ww).min(m.x + m.w);
    let b = (wy + wh).min(m.y + m.h);
    Some((l, t, r.max(l), b.max(t)))
}

fn intern(conn: &RustConnection, name: &[u8]) -> Option<u32> {
    conn.intern_atom(false, name).ok()?.reply().ok().map(|r| r.atom)
}

/// Reserves a screen edge via a dedicated, WM-managed (non-override-redirect), invisible,
/// click-through `_NET_WM_WINDOW_TYPE_DOCK` window carrying `_NET_WM_STRUT_PARTIAL`.
///
/// Mutter / GNOME Shell ignores struts set on `override_redirect` overlay windows; keeping a
/// separate managed dock window guarantees maximised windows end cleanly above (or below) Smooth
/// and automatically releases the reserved strip if Smooth exits or crashes.
pub struct Strip {
    conn: Option<RustConnection>,
    screen_num: usize,
    strut_win: u32,
    colormap: u32,
    mapped: Cell<bool>,
}

impl Strip {
    pub fn new(_hwnd: isize, _message: u32) -> Strip {
        if std::env::var_os("DISPLAY").is_none() {
            return Strip { conn: None, screen_num: 0, strut_win: 0, colormap: 0, mapped: Cell::new(false) };
        }
        let Ok((conn, screen_num)) = RustConnection::connect(None) else {
            return Strip { conn: None, screen_num: 0, strut_win: 0, colormap: 0, mapped: Cell::new(false) };
        };
        let screen = &conn.setup().roots[screen_num];
        let root = screen.root;
        let mut visual = screen.root_visual;
        let mut depth = screen.root_depth;
        'find: for d in &screen.allowed_depths {
            if d.depth == 32 {
                for v in &d.visuals {
                    if v.class == VisualClass::TRUE_COLOR {
                        visual = v.visual_id;
                        depth = 32;
                        break 'find;
                    }
                }
            }
        }
        let colormap = if depth == 32 {
            let cm = conn.generate_id().unwrap_or(0);
            if cm != 0 {
                let _ = conn.create_colormap(ColormapAlloc::NONE, cm, root, visual);
            }
            cm
        } else {
            0
        };
        let Ok(wid) = conn.generate_id() else {
            return Strip { conn: None, screen_num: 0, strut_win: 0, colormap: 0, mapped: Cell::new(false) };
        };
        let aux = CreateWindowAux::new()
            .background_pixel(0)
            .border_pixel(0)
            .colormap(colormap);
        if conn
            .create_window(depth, wid, root, 0, 0, 1, 1, 0, WindowClass::INPUT_OUTPUT, visual, &aux)
            .is_err()
        {
            return Strip { conn: None, screen_num: 0, strut_win: 0, colormap: 0, mapped: Cell::new(false) };
        }
        // Set EWMH dock + skip taskbar/pager + sticky + below + borderless hints before mapping.
        if let (Some(wtype), Some(dock)) = (intern(&conn, b"_NET_WM_WINDOW_TYPE"), intern(&conn, b"_NET_WM_WINDOW_TYPE_DOCK")) {
            let _ = conn.change_property32(PropMode::REPLACE, wid, wtype, AtomEnum::ATOM, &[dock]);
        }
        if let Some(state) = intern(&conn, b"_NET_WM_STATE") {
            let flags: Vec<u32> = [
                b"_NET_WM_STATE_SKIP_TASKBAR".as_slice(),
                b"_NET_WM_STATE_SKIP_PAGER",
                b"_NET_WM_STATE_STICKY",
                b"_NET_WM_STATE_BELOW",
            ]
            .into_iter()
            .filter_map(|a| intern(&conn, a))
            .collect();
            if !flags.is_empty() {
                let _ = conn.change_property32(PropMode::REPLACE, wid, state, AtomEnum::ATOM, &flags);
            }
        }
        if let Some(desk) = intern(&conn, b"_NET_WM_DESKTOP") {
            let _ = conn.change_property32(PropMode::REPLACE, wid, desk, AtomEnum::CARDINAL, &[0xFFFF_FFFF]);
        }
        if let Some(pid_a) = intern(&conn, b"_NET_WM_PID") {
            let _ = conn.change_property32(PropMode::REPLACE, wid, pid_a, AtomEnum::CARDINAL, &[std::process::id()]);
        }
        if let Some(motif) = intern(&conn, b"_MOTIF_WM_HINTS") {
            // flags = MWM_HINTS_DECORATIONS (2), decorations = 0 (no border/shadow).
            let _ = conn.change_property32(PropMode::REPLACE, wid, motif, motif, &[2, 0, 0, 0, 0]);
        }
        if let Some(class_a) = intern(&conn, b"WM_CLASS") {
            let _ = conn.change_property8(PropMode::REPLACE, wid, class_a, AtomEnum::STRING, b"smooth-strut\0SmoothStrut\0");
        }
        // Make completely click-through.
        let _ = shape::rectangles(&conn, SO::SET, SK::INPUT, xproto::ClipOrdering::UNSORTED, wid, 0, 0, &[]);
        let _ = conn.flush();
        Strip { conn: Some(conn), screen_num, strut_win: wid, colormap, mapped: Cell::new(false) }
    }

    pub fn set(&self, m: &Monitor, edge: smooth_core::config::Edge, deep: i32) {
        use smooth_core::config::Edge;
        let Some(conn) = self.conn.as_ref() else { return };
        if self.strut_win == 0 {
            return;
        }
        if deep <= 0 {
            if let Some(a) = intern(conn, b"_NET_WM_STRUT_PARTIAL") {
                let _ = conn.delete_property(self.strut_win, a);
            }
            if let Some(a) = intern(conn, b"_NET_WM_STRUT") {
                let _ = conn.delete_property(self.strut_win, a);
            }
            if self.mapped.replace(false) {
                let _ = conn.unmap_window(self.strut_win);
            }
            let _ = conn.flush();
            return;
        }
        let d = deep.max(1) as u32;
        let (x, y, w, h) = match edge {
            Edge::Bottom => (m.x, m.y + m.h - d as i32, m.w.max(1) as u32, d),
            Edge::Top => (m.x, m.y, m.w.max(1) as u32, d),
            Edge::Left => (m.x, m.y, d, m.h.max(1) as u32),
            Edge::Right => (m.x + m.w - d as i32, m.y, d, m.h.max(1) as u32),
        };
        let root_setup = &conn.setup().roots[self.screen_num];
        let screen_w = root_setup.width_in_pixels as i32;
        let screen_h = root_setup.height_in_pixels as i32;
        let (vals12, vals4) = compute_strut(m, screen_w, screen_h, edge, d);

        // ICCCM WM_NORMAL_HINTS (USPosition | PPosition | PSize) so Mutter places the dock at exact (x, y).
        let hints: [u32; 18] = [1 | 4 | 8, x as u32, y as u32, w, h, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let _ = conn.change_property32(PropMode::REPLACE, self.strut_win, AtomEnum::WM_NORMAL_HINTS, AtomEnum::WM_SIZE_HINTS, &hints);
        let _ = conn.configure_window(
            self.strut_win,
            &ConfigureWindowAux::new()
                .x(x)
                .y(y)
                .width(w)
                .height(h)
                .stack_mode(StackMode::BELOW),
        );
        if let Some(strut_p) = intern(conn, b"_NET_WM_STRUT_PARTIAL") {
            let _ = conn.change_property32(PropMode::REPLACE, self.strut_win, strut_p, AtomEnum::CARDINAL, &vals12);
        }
        if let Some(strut) = intern(conn, b"_NET_WM_STRUT") {
            let _ = conn.change_property32(PropMode::REPLACE, self.strut_win, strut, AtomEnum::CARDINAL, &vals4);
        }
        let _ = shape::rectangles(conn, SO::SET, SK::INPUT, xproto::ClipOrdering::UNSORTED, self.strut_win, 0, 0, &[]);
        if !self.mapped.replace(true) {
            let _ = conn.map_window(self.strut_win);
        }
        let _ = conn.flush();
    }
}

pub(crate) fn compute_strut(m: &Monitor, screen_w: i32, screen_h: i32, edge: smooth_core::config::Edge, d: u32) -> ([u32; 12], [u32; 4]) {
    use smooth_core::config::Edge;
    let start_x = m.x.max(0) as u32;
    let end_x = (m.x + m.w - 1).max(0) as u32;
    let start_y = m.y.max(0) as u32;
    let end_y = (m.y + m.h - 1).max(0) as u32;
    match edge {
        Edge::Top => {
            let top_h = (m.y.max(0) as u32) + d;
            ([0, 0, top_h, 0, 0, 0, 0, 0, start_x, end_x, 0, 0], [0, 0, top_h, 0])
        }
        Edge::Bottom => {
            let bot_h = ((screen_h - (m.y + m.h)).max(0) as u32) + d;
            ([0, 0, 0, bot_h, 0, 0, 0, 0, 0, 0, start_x, end_x], [0, 0, 0, bot_h])
        }
        Edge::Left => {
            let left_w = (m.x.max(0) as u32) + d;
            ([left_w, 0, 0, 0, start_y, end_y, 0, 0, 0, 0, 0, 0], [left_w, 0, 0, 0])
        }
        Edge::Right => {
            let right_w = ((screen_w - (m.x + m.w)).max(0) as u32) + d;
            ([0, right_w, 0, 0, 0, 0, start_y, end_y, 0, 0, 0, 0], [0, right_w, 0, 0])
        }
    }
}

impl Drop for Strip {
    fn drop(&mut self) {
        let Some(conn) = self.conn.as_ref() else { return };
        if self.strut_win != 0 {
            if let Some(a) = intern(conn, b"_NET_WM_STRUT_PARTIAL") {
                let _ = conn.delete_property(self.strut_win, a);
            }
            if let Some(a) = intern(conn, b"_NET_WM_STRUT") {
                let _ = conn.delete_property(self.strut_win, a);
            }
            let _ = conn.unmap_window(self.strut_win);
            let _ = conn.destroy_window(self.strut_win);
        }
        if self.colormap != 0 {
            let _ = conn.free_colormap(self.colormap);
        }
        let _ = conn.flush();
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
        assert_eq!(format_gvariant_list(&[]), "@as []");
        assert_eq!(format_gvariant_list(&["a".into(), "b".into()]), "['a', 'b']");
    }

    #[test]
    fn compute_strut_handles_all_four_edges() {
        use smooth_core::config::Edge;
        let m = Monitor { id: 1, name: "DP-1".into(), x: 0, y: 0, w: 1920, h: 1080, scale: 1.0, primary: true };
        let (b12, b4) = compute_strut(&m, 1920, 1080, Edge::Bottom, 62);
        assert_eq!(b12, [0, 0, 0, 62, 0, 0, 0, 0, 0, 0, 0, 1919]);
        assert_eq!(b4, [0, 0, 0, 62]);
        let (t12, t4) = compute_strut(&m, 1920, 1080, Edge::Top, 62);
        assert_eq!(t12, [0, 0, 62, 0, 0, 0, 0, 0, 0, 1919, 0, 0]);
        assert_eq!(t4, [0, 0, 62, 0]);
        let (l12, l4) = compute_strut(&m, 1920, 1080, Edge::Left, 62);
        assert_eq!(l12, [62, 0, 0, 0, 0, 1079, 0, 0, 0, 0, 0, 0]);
        assert_eq!(l4, [62, 0, 0, 0]);
        let (r12, r4) = compute_strut(&m, 1920, 1080, Edge::Right, 62);
        assert_eq!(r12, [0, 62, 0, 0, 0, 0, 0, 1079, 0, 0, 0, 0]);
        assert_eq!(r4, [0, 62, 0, 0]);
    }
}
