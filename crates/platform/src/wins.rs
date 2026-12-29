//! X11 EWMH window listing, activation, moving between monitors, closing, minimizing, fullscreen detection, and watching.
use crate::util::{file_stem, gsettings_get, monitors};
use crate::Post;
use smooth_core::config::Profile;
use smooth_core::layout::{land, Sides};
use smooth_core::tasks::Aside;
use smooth_core::{rect, Rect};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{self, Atom, AtomEnum, ClientMessageEvent, ConnectionExt as _, EventMask, Property};
use x11rb::rust_connection::RustConnection;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Win {
    pub hwnd: isize,
    pub title: String,
    pub aumid: String,
    pub exe: String,
    pub pid: u32,
    pub minimized: bool,
    pub monitor: isize,
}

#[derive(Clone, Default)]
struct Owner {
    aumid: String,
    exe: String,
    pid: u32,
}

#[derive(Default)]
pub struct Lister {
    owners: RefCell<HashMap<isize, Owner>>,
}

struct WinX11 {
    conn: RustConnection,
    root: u32,
    atoms: HashMap<&'static [u8], Atom>,
}

static WIN_X: OnceLock<Mutex<Option<WinX11>>> = OnceLock::new();

fn connect() -> Option<(RustConnection, u32)> {
    if std::env::var_os("DISPLAY").is_none() {
        return None;
    }
    let (conn, screen) = RustConnection::connect(None).ok()?;
    let root = conn.setup().roots[screen].root;
    Some((conn, root))
}

fn with_x11<T>(mut f: impl FnMut(&mut WinX11) -> Option<T>) -> Option<T> {
    if std::env::var_os("DISPLAY").is_none() {
        return None;
    }
    let mutex = WIN_X.get_or_init(|| Mutex::new(None));
    let mut guard = mutex.lock().ok()?;
    for attempt in 0..2 {
        if guard.is_none() {
            let (conn, root) = connect()?;
            *guard = Some(WinX11 { conn, root, atoms: HashMap::new() });
        }
        if let Some(wx) = guard.as_mut() {
            if let Some(res) = f(wx) {
                return Some(res);
            }
        }
        if attempt == 0 {
            *guard = None;
        }
    }
    None
}

fn cached_atom(wx: &mut WinX11, name: &'static [u8]) -> Option<Atom> {
    if let Some(&a) = wx.atoms.get(name) {
        return Some(a);
    }
    let a = wx.conn.intern_atom(false, name).ok()?.reply().ok()?.atom;
    wx.atoms.insert(name, a);
    Some(a)
}

fn atom(conn: &RustConnection, name: &[u8]) -> Option<Atom> {
    conn.intern_atom(false, name).ok()?.reply().ok().map(|r| r.atom)
}

fn get_prop_u32_vec(conn: &RustConnection, win: u32, prop: Atom) -> Vec<u32> {
    let Ok(Ok(r)) = conn.get_property(false, win, prop, AtomEnum::ANY, 0, 1024).map(|c| c.reply()) else {
        return vec![];
    };
    r.value32().map(|it| it.collect()).unwrap_or_default()
}

fn get_prop_string(conn: &RustConnection, win: u32, prop: Atom) -> String {
    let Ok(Ok(r)) = conn.get_property(false, win, prop, AtomEnum::ANY, 0, 1024).map(|c| c.reply()) else {
        return String::new();
    };
    String::from_utf8_lossy(&r.value).trim_end_matches('\0').to_string()
}

fn win_title_cached(wx: &mut WinX11, win: u32) -> String {
    if let Some(a) = cached_atom(wx, b"_NET_WM_NAME") {
        let s = get_prop_string(&wx.conn, win, a);
        if !s.is_empty() {
            return s;
        }
    }
    get_prop_string(&wx.conn, win, AtomEnum::WM_NAME.into())
}

fn win_class(conn: &RustConnection, win: u32) -> String {
    let raw = get_prop_string(conn, win, AtomEnum::WM_CLASS.into());
    raw.split('\0').filter(|s| !s.is_empty()).last().unwrap_or("").to_string()
}

fn win_pid_cached(wx: &mut WinX11, win: u32) -> u32 {
    cached_atom(wx, b"_NET_WM_PID")
        .and_then(|a| get_prop_u32_vec(&wx.conn, win, a).first().copied())
        .unwrap_or(0)
}

fn win_states_cached(wx: &mut WinX11, win: u32) -> Vec<Atom> {
    cached_atom(wx, b"_NET_WM_STATE")
        .map(|a| get_prop_u32_vec(&wx.conn, win, a))
        .unwrap_or_default()
}

fn win_type_cached(wx: &mut WinX11, win: u32) -> Vec<Atom> {
    cached_atom(wx, b"_NET_WM_WINDOW_TYPE")
        .map(|a| get_prop_u32_vec(&wx.conn, win, a))
        .unwrap_or_default()
}

fn win_rect(conn: &RustConnection, root: u32, win: u32) -> Option<Rect> {
    let geom = conn.get_geometry(win).ok()?.reply().ok()?;
    let tr = conn.translate_coordinates(win, root, 0, 0).ok()?.reply().ok()?;
    Some(rect(tr.dst_x as f32, tr.dst_y as f32, geom.width as f32, geom.height as f32))
}

fn send_ewmh_cached(wx: &mut WinX11, win: u32, msg_type: &'static [u8], data: [u32; 5]) -> bool {
    let Some(a) = cached_atom(wx, msg_type) else { return false };
    let ev = ClientMessageEvent::new(32, win, a, data);
    let ok = wx
        .conn
        .send_event(false, wx.root, EventMask::SUBSTRUCTURE_NOTIFY | EventMask::SUBSTRUCTURE_REDIRECT, ev)
        .is_ok();
    let _ = wx.conn.flush();
    ok
}

pub fn title(h: isize) -> String {
    with_x11(|wx| Some(win_title_cached(wx, h as u32))).unwrap_or_default()
}

/// Whether window `h` lives on a different virtual desktop than the active one.
pub fn elsewhere(h: isize) -> bool {
    if h == 0 {
        return false;
    }
    with_x11(|wx| {
        let wm_desk = cached_atom(wx, b"_NET_WM_DESKTOP")?;
        let cur_desk = cached_atom(wx, b"_NET_CURRENT_DESKTOP")?;
        let wd = get_prop_u32_vec(&wx.conn, h as u32, wm_desk).first().copied()?;
        let cd = get_prop_u32_vec(&wx.conn, wx.root, cur_desk).first().copied()?;
        Some(wd != 0xFFFF_FFFF && wd != cd)
    })
    .unwrap_or(false)
}

/// Whether the bar and Alt+Tab show windows from all workspaces by default (GNOME settings).
pub fn all_desktops() -> (bool, bool) {
    let switcher_all = gsettings_get("org.gnome.shell.app-switcher", "current-workspace-only")
        .is_some_and(|v| v == "false");
    let dock_all = gsettings_get("org.gnome.shell.extensions.dash-to-dock", "isolate-workspaces")
        .is_some_and(|v| v == "false");
    (dock_all, switcher_all)
}

pub fn front_is_locked() -> bool {
    false
}

/// Whether `h` is a normal app window (not a dock, desktop, or skip-taskbar popup).
pub fn stays(h: isize) -> bool {
    if h == 0 {
        return false;
    }
    with_x11(|wx| {
        let wid = h as u32;
        let skip_tb = cached_atom(wx, b"_NET_WM_STATE_SKIP_TASKBAR").unwrap_or(0);
        let dock_t = cached_atom(wx, b"_NET_WM_WINDOW_TYPE_DOCK").unwrap_or(0);
        let desktop_t = cached_atom(wx, b"_NET_WM_WINDOW_TYPE_DESKTOP").unwrap_or(0);
        let states = win_states_cached(wx, wid);
        if states.contains(&skip_tb) {
            return Some(false);
        }
        let wtypes = win_type_cached(wx, wid);
        if wtypes.contains(&dock_t) || wtypes.contains(&desktop_t) {
            return Some(false);
        }
        Some(!win_title_cached(wx, wid).is_empty())
    })
    .unwrap_or(false)
}

pub fn profile(_h: isize, _app: &str) -> Option<Profile> {
    None
}

impl Lister {
    pub fn list(&self, all_desktops: bool) -> Vec<(Win, Option<Aside>)> {
        let owners_ref = &self.owners;
        with_x11(|wx| {
            let client_list = cached_atom(wx, b"_NET_CLIENT_LIST_STACKING")
                .or_else(|| cached_atom(wx, b"_NET_CLIENT_LIST"))?;
            let skip_tb = cached_atom(wx, b"_NET_WM_STATE_SKIP_TASKBAR").unwrap_or(0);
            let hidden = cached_atom(wx, b"_NET_WM_STATE_HIDDEN").unwrap_or(0);
            let dock_t = cached_atom(wx, b"_NET_WM_WINDOW_TYPE_DOCK").unwrap_or(0);
            let desktop_t = cached_atom(wx, b"_NET_WM_WINDOW_TYPE_DESKTOP").unwrap_or(0);
            let wm_desk = cached_atom(wx, b"_NET_WM_DESKTOP").unwrap_or(0);
            let cur_desk = if all_desktops {
                None
            } else {
                cached_atom(wx, b"_NET_CURRENT_DESKTOP")
                    .and_then(|a| get_prop_u32_vec(&wx.conn, wx.root, a).first().copied())
            };
            let my_pid = std::process::id();
            let mons = monitors();
            let mut wins = get_prop_u32_vec(&wx.conn, wx.root, client_list);
            // EWMH stacking list is bottom-to-top; upstream expects front-to-back.
            wins.reverse();
            let mut owners = owners_ref.borrow_mut();
            let mut out = vec![];
            for wid in wins {
                let wtypes = win_type_cached(wx, wid);
                if wtypes.contains(&dock_t) || wtypes.contains(&desktop_t) {
                    continue;
                }
                let pid = win_pid_cached(wx, wid);
                if pid == my_pid {
                    continue;
                }
                if let (Some(cd), true) = (cur_desk, wm_desk != 0) {
                    if let Some(wd) = get_prop_u32_vec(&wx.conn, wid, wm_desk).first().copied() {
                        if wd != 0xFFFF_FFFF && wd != cd {
                            continue;
                        }
                    }
                }
                let t = win_title_cached(wx, wid);
                if t.is_empty() {
                    continue;
                }
                let states = win_states_cached(wx, wid);
                let aside = states.contains(&skip_tb).then_some(Aside::Asked);
                let o = owners
                    .entry(wid as isize)
                    .or_insert_with(|| Owner {
                        aumid: win_class(&wx.conn, wid),
                        exe: crate::util::process_path(pid).unwrap_or_default(),
                        pid,
                    })
                    .clone();
                let monitor = win_rect(&wx.conn, wx.root, wid)
                    .and_then(|r| {
                        let (cx, cy) = (r.cx() as i32, r.cy() as i32);
                        mons.iter().find(|m| cx >= m.x && cx < m.x + m.w && cy >= m.y && cy < m.y + m.h).map(|m| m.id)
                    })
                    .or_else(|| mons.first().map(|m| m.id))
                    .unwrap_or(1);
                out.push((
                    Win {
                        hwnd: wid as isize,
                        title: t,
                        aumid: o.aumid,
                        exe: o.exe,
                        pid: o.pid,
                        minimized: states.contains(&hidden),
                        monitor,
                    },
                    aside,
                ));
            }
            let live: HashSet<isize> = out.iter().map(|(w, _)| w.hwnd).collect();
            owners.retain(|k, _| live.contains(k));
            Some(out)
        })
        .unwrap_or_default()
    }
}

pub fn monitor_of(h: isize) -> isize {
    let mons = monitors();
    if h != 0 {
        if let Some(r) = with_x11(|wx| win_rect(&wx.conn, wx.root, h as u32)) {
            let (cx, cy) = (r.cx() as i32, r.cy() as i32);
            if let Some(m) = mons.iter().find(|m| cx >= m.x && cx < m.x + m.w && cy >= m.y && cy < m.y + m.h) {
                return m.id;
            }
        }
    }
    mons.first().map(|m| m.id).unwrap_or(1)
}

pub fn foreground() -> isize {
    with_x11(|wx| {
        let a = cached_atom(wx, b"_NET_ACTIVE_WINDOW")?;
        Some(get_prop_u32_vec(&wx.conn, wx.root, a).first().copied().map_or(0, |w| w as isize))
    })
    .unwrap_or(0)
}

pub fn root_owner(h: isize) -> isize {
    h
}

pub fn exists(h: isize) -> bool {
    if h == 0 {
        return false;
    }
    with_x11(|wx| Some(wx.conn.get_window_attributes(h as u32).is_ok_and(|c| c.reply().is_ok()))).unwrap_or(false)
}

pub fn minimized(h: isize) -> bool {
    if h == 0 {
        return false;
    }
    with_x11(|wx| {
        let hidden = cached_atom(wx, b"_NET_WM_STATE_HIDDEN")?;
        Some(win_states_cached(wx, h as u32).contains(&hidden))
    })
    .unwrap_or(false)
}

pub fn is_consent(h: isize) -> bool {
    if h == 0 {
        return false;
    }
    with_x11(|wx| {
        let cls = win_class(&wx.conn, h as u32).to_lowercase();
        Some(cls.contains("polkit") || cls.contains("gcr-prompter"))
    })
    .unwrap_or(false)
}

pub fn follow(_rooms: &[(isize, Sides, Sides)]) {}

pub fn activate(h: isize) {
    front(h);
}

pub fn front(h: isize) {
    if h == 0 {
        return;
    }
    let _ = with_x11(|wx| {
        let wid = h as u32;
        // If the window lives on a different virtual desktop, switch to its desktop first so
        // Mutter raises and focuses it reliably (e.g. Dota 2 match found on another workspace).
        if let (Some(wm_desk), Some(cur_desk)) = (cached_atom(wx, b"_NET_WM_DESKTOP"), cached_atom(wx, b"_NET_CURRENT_DESKTOP")) {
            let win_d = get_prop_u32_vec(&wx.conn, wid, wm_desk).first().copied();
            let cur_d = get_prop_u32_vec(&wx.conn, wx.root, cur_desk).first().copied();
            if let (Some(wd), Some(cd)) = (win_d, cur_d) {
                if wd != 0xFFFF_FFFF && wd != cd {
                    send_ewmh_cached(wx, wx.root, b"_NET_CURRENT_DESKTOP", [wd, 0, 0, 0, 0]);
                }
            }
        }
        // Clear `_NET_WM_STATE_DEMANDS_ATTENTION` when bringing the window forward.
        if let Some(demands) = cached_atom(wx, b"_NET_WM_STATE_DEMANDS_ATTENTION") {
            send_ewmh_cached(wx, wid, b"_NET_WM_STATE", [0, demands, 0, 2, 0]);
        }
        // Source indication `2` (pager/taskbar) bypasses Mutter's focus-stealing prevention.
        Some(send_ewmh_cached(wx, wid, b"_NET_ACTIVE_WINDOW", [2, 0, 0, 0, 0]))
    });
}

pub fn let_forward() {}

pub static FOLLOW: AtomicBool = AtomicBool::new(false);
pub static LIVE_WATCH: AtomicBool = AtomicBool::new(false);
pub static NO_BANNERS: AtomicBool = AtomicBool::new(false);

pub fn let_banner() -> bool {
    false
}

pub fn pid(h: isize) -> u32 {
    if h == 0 {
        return 0;
    }
    with_x11(|wx| Some(win_pid_cached(wx, h as u32))).unwrap_or(0)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Landing {
    pub monitor: isize,
    pub seen: Rect,
    place: Rect,
    maximized: bool,
}

pub fn landing(h: isize, x: i32, y: i32) -> Option<Landing> {
    with_x11(|wx| {
        let wid = h as u32;
        let mons = monitors();
        let to = mons.iter().find(|m| x >= m.x && x < m.x + m.w && y >= m.y && y < m.y + m.h)?;
        let r = win_rect(&wx.conn, wx.root, wid)?;
        let was = mons.iter().find(|m| r.cx() as i32 >= m.x && (r.cx() as i32) < m.x + m.w && r.cy() as i32 >= m.y && (r.cy() as i32) < m.y + m.h).unwrap_or(to);
        let states = win_states_cached(wx, wid);
        let max_h = cached_atom(wx, b"_NET_WM_STATE_MAXIMIZED_HORZ").unwrap_or(0);
        let max_v = cached_atom(wx, b"_NET_WM_STATE_MAXIMIZED_VERT").unwrap_or(0);
        let maximized = states.contains(&max_h) && states.contains(&max_v);
        if maximized && was.id == to.id {
            return None;
        }
        let work = rect(to.x as f32, to.y as f32, to.w as f32, to.h as f32);
        let seen = if maximized { work } else { land((r.w, r.h), (x as f32, y as f32), work) };
        Some(Landing { monitor: to.id, seen, place: seen, maximized })
    })
}

pub fn move_to(h: isize, l: &Landing) -> bool {
    with_x11(|wx| {
        let wid = h as u32;
        if let (Some(max_h), Some(max_v)) = (cached_atom(wx, b"_NET_WM_STATE_MAXIMIZED_HORZ"), cached_atom(wx, b"_NET_WM_STATE_MAXIMIZED_VERT")) {
            send_ewmh_cached(wx, wid, b"_NET_WM_STATE", [0, max_h, max_v, 2, 0]);
        }
        let flags = 0b0000_1111_0000_0000 | 2;
        let ok = send_ewmh_cached(
            wx,
            wid,
            b"_NET_MOVERESIZE_WINDOW",
            [flags, l.place.x as i32 as u32, l.place.y as i32 as u32, l.place.w.max(64.0) as u32, l.place.h.max(64.0) as u32],
        );
        if l.maximized {
            if let (Some(max_h), Some(max_v)) = (cached_atom(wx, b"_NET_WM_STATE_MAXIMIZED_HORZ"), cached_atom(wx, b"_NET_WM_STATE_MAXIMIZED_VERT")) {
                send_ewmh_cached(wx, wid, b"_NET_WM_STATE", [1, max_h, max_v, 2, 0]);
            }
        }
        Some(ok)
    })
    .unwrap_or(false)
}

pub fn peek(_target: Option<(isize, isize)>) -> bool {
    false
}

pub fn minimize(h: isize) {
    if h == 0 {
        return;
    }
    let _ = with_x11(|wx| Some(send_ewmh_cached(wx, h as u32, b"WM_CHANGE_STATE", [3, 0, 0, 0, 0])));
}

/// Maximise (`up == true`), or restore a maximised window / minimise a normal one (`up == false`).
pub fn resize(h: isize, up: bool) {
    if h == 0 {
        return;
    }
    let _ = with_x11(|wx| {
        let wid = h as u32;
        let max_h = cached_atom(wx, b"_NET_WM_STATE_MAXIMIZED_HORZ")?;
        let max_v = cached_atom(wx, b"_NET_WM_STATE_MAXIMIZED_VERT")?;
        if up {
            Some(send_ewmh_cached(wx, wid, b"_NET_WM_STATE", [1, max_h, max_v, 2, 0]))
        } else {
            let states = win_states_cached(wx, wid);
            if states.contains(&max_h) || states.contains(&max_v) {
                Some(send_ewmh_cached(wx, wid, b"_NET_WM_STATE", [0, max_h, max_v, 2, 0]))
            } else {
                Some(send_ewmh_cached(wx, wid, b"WM_CHANGE_STATE", [3, 0, 0, 0, 0]))
            }
        }
    });
}

/// Snap `h` to the left or right half of its monitor's work area.
pub fn halve(h: isize, right: bool) {
    if h == 0 || fullscreen(h).is_some() {
        return;
    }
    let mon_id = monitor_of(h);
    let mons = monitors();
    let Some(m) = mons.iter().find(|m| m.id == mon_id).or_else(|| mons.first()) else { return };
    let (wl, wt, wr, wb) = crate::taskbar::work_area(m.id).unwrap_or((m.x, m.y, m.x + m.w, m.y + m.h));
    let mid = (wl + wr) / 2;
    let (x, w) = if right { (mid, (wr - mid).max(64)) } else { (wl, (mid - wl).max(64)) };
    let h_px = (wb - wt).max(64);
    let _ = with_x11(|wx| {
        let wid = h as u32;
        if let (Some(max_h), Some(max_v)) = (cached_atom(wx, b"_NET_WM_STATE_MAXIMIZED_HORZ"), cached_atom(wx, b"_NET_WM_STATE_MAXIMIZED_VERT")) {
            send_ewmh_cached(wx, wid, b"_NET_WM_STATE", [0, max_h, max_v, 2, 0]);
        }
        let flags = 0b0000_1111_0000_0000 | 2;
        Some(send_ewmh_cached(wx, wid, b"_NET_MOVERESIZE_WINDOW", [flags, x as u32, wt as u32, w as u32, h_px as u32]))
    });
}

/// Move `h` to the next monitor to the left or right.
pub fn next_screen(h: isize, right: bool) {
    let mut all = monitors();
    if all.len() <= 1 {
        return;
    }
    all.sort_by_key(|m| (m.x, m.y));
    let cur = monitor_of(h);
    let Some(at) = all.iter().position(|m| m.id == cur) else { return };
    let next = &all[(at + if right { 1 } else { all.len() - 1 }) % all.len()];
    if let Some(l) = landing(h, next.x + next.w / 2, next.y + next.h / 2) {
        move_to(h, &l);
    }
}

/// True when `process` currently owns an open popup/menu window not listed in `known`.
pub fn menu_of(process: u32, known: impl Fn(isize) -> bool) -> bool {
    if process == 0 {
        return false;
    }
    with_x11(|wx| {
        let fg = cached_atom(wx, b"_NET_ACTIVE_WINDOW")
            .and_then(|a| get_prop_u32_vec(&wx.conn, wx.root, a).first().copied())
            .unwrap_or(0);
        if fg != 0 && !known(fg as isize) && win_pid_cached(wx, fg) == process {
            return Some(true);
        }
        Some(false)
    })
    .unwrap_or(false)
}

pub fn shell_overlay(_h: isize) -> bool {
    false
}

pub fn hide_bubble(_h: isize) {}

pub fn close(h: isize) {
    if h == 0 {
        return;
    }
    let _ = with_x11(|wx| Some(send_ewmh_cached(wx, h as u32, b"_NET_CLOSE_WINDOW", [0, 2, 0, 0, 0])));
}

pub fn hung(_h: isize) -> bool {
    false
}

pub fn is_shell(pid: u32) -> bool {
    if pid == 0 || pid == std::process::id() {
        return true;
    }
    crate::util::process_path(pid).is_some_and(|p| p.ends_with("/gnome-shell"))
}

pub fn end_task(pid: u32) -> bool {
    !is_shell(pid) && end(pid)
}

pub fn end(pid: u32) -> bool {
    unsafe { libc::kill(pid as i32, libc::SIGTERM) == 0 }
}

pub fn elevated(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/status"))
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("Uid:")).and_then(|l| l.split_whitespace().nth(1)).map(|u| u == "0"))
        .unwrap_or(false)
}

pub fn behind_desktop() -> Vec<isize> {
    vec![]
}

pub fn lies_over(h: isize, ours: isize) -> bool {
    if h == 0 || ours == 0 {
        return false;
    }
    with_x11(|wx| {
        let stack = cached_atom(wx, b"_NET_CLIENT_LIST_STACKING")?;
        let wins = get_prop_u32_vec(&wx.conn, wx.root, stack);
        let pos_h = wins.iter().position(|&w| w == h as u32)?;
        let pos_ours = wins.iter().position(|&w| w == ours as u32)?;
        Some(pos_h > pos_ours)
    })
    .unwrap_or(false)
}

pub fn scaled() -> Vec<isize> {
    vec![]
}

pub fn fills(h: isize, monitor: isize) -> bool {
    if h == 0 {
        return false;
    }
    let mons = monitors();
    let Some(m) = mons.iter().find(|m| m.id == monitor) else { return false };
    with_x11(|wx| {
        let r = win_rect(&wx.conn, wx.root, h as u32)?;
        Some(r.w >= m.w as f32 * 0.96 && r.h >= m.h as f32 * 0.96 && (r.x as i32) <= m.x + 8 && (r.y as i32) <= m.y + 8)
    })
    .unwrap_or(false)
}

pub fn start_host(_h: isize) -> bool {
    false
}

pub fn start_open() -> bool {
    false
}

pub fn presenting() -> bool {
    game_running()
}

pub fn watch_xbox(_post: Post<bool>) {}

pub fn fullscreen(h: isize) -> Option<isize> {
    if h == 0 {
        return None;
    }
    with_x11(|wx| {
        let wid = h as u32;
        let fs = cached_atom(wx, b"_NET_WM_STATE_FULLSCREEN")?;
        if !win_states_cached(wx, wid).contains(&fs) {
            return None;
        }
        let pid = win_pid_cached(wx, wid);
        if pid == std::process::id() {
            return None;
        }
        let r = win_rect(&wx.conn, wx.root, wid)?;
        let (cx, cy) = (r.cx() as i32, r.cy() as i32);
        monitors().iter().find(|m| cx >= m.x && cx < m.x + m.w && cy >= m.y && cy < m.y + m.h).map(|m| m.id)
    })
}

pub fn reaches(h: isize, _monitor: isize, (l, t, r, b): (i32, i32, i32, i32)) -> bool {
    if h == 0 {
        return false;
    }
    with_x11(|wx| {
        let q = win_rect(&wx.conn, wx.root, h as u32)?;
        Some((q.x as i32) < r && (q.right() as i32) > l && (q.y as i32) < b && (q.bottom() as i32) > t)
    })
    .unwrap_or(false)
}

pub fn game_running() -> bool {
    let fg = foreground();
    fg != 0 && fullscreen(fg).is_some()
}

pub fn listed_game(_exe: &str) -> bool {
    false
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    List,
    Foreground,
    Moved,
    Taskbar,
    Banner,
    Bubble(isize),
    /// A client window raised or cleared `_NET_WM_STATE_DEMANDS_ATTENTION` or ICCCM `WM_HINTS` UrgencyHint.
    Attention(isize, bool),
}

/// ICCCM `WM_HINTS` `UrgencyHint` bit (`1 << 8`).
pub(crate) fn wm_hints_urgent(vals: &[u32]) -> bool {
    vals.first().is_some_and(|&flags| (flags & (1 << 8)) != 0)
}

pub(crate) fn states_demand_attention(states: &[u32], demands_atom: u32) -> bool {
    demands_atom != 0 && states.contains(&demands_atom)
}

fn win_urgent(conn: &RustConnection, wid: u32, wm_state: u32, demands_att: u32) -> bool {
    if wm_state != 0 && demands_att != 0 {
        let states = get_prop_u32_vec(conn, wid, wm_state);
        if states_demand_attention(&states, demands_att) {
            return true;
        }
    }
    let hints = get_prop_u32_vec(conn, wid, AtomEnum::WM_HINTS.into());
    wm_hints_urgent(&hints)
}

fn sync_watched_clients(
    conn: &RustConnection,
    root: u32,
    client_list: u32,
    wm_state: u32,
    demands_att: u32,
    my_pid: u32,
    pid_atom: u32,
    watched: &mut HashSet<u32>,
    urgent: &mut HashSet<u32>,
    post: &Post<Change>,
) {
    let clients: HashSet<u32> = get_prop_u32_vec(conn, root, client_list).into_iter().collect();
    // Clear urgency state for windows that closed.
    let closed: Vec<u32> = urgent.iter().copied().filter(|w| !clients.contains(w)).collect();
    for wid in closed {
        urgent.remove(&wid);
        post(Change::Attention(wid as isize, false));
    }
    watched.retain(|w| clients.contains(w));
    for &wid in &clients {
        if !watched.insert(wid) {
            continue;
        }
        if pid_atom != 0 && get_prop_u32_vec(conn, wid, pid_atom).first().copied() == Some(my_pid) {
            continue;
        }
        let _ = conn.change_window_attributes(
            wid,
            &xproto::ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        );
        if win_urgent(conn, wid, wm_state, demands_att) && urgent.insert(wid) {
            post(Change::Attention(wid as isize, true));
        }
    }
    let _ = conn.flush();
}

pub fn watch(post: Post<Change>) {
    crate::util::thread("wins-watch", move || {
        let Some((conn, root)) = connect() else { return };
        let client_list = atom(&conn, b"_NET_CLIENT_LIST").unwrap_or(0);
        let client_stack = atom(&conn, b"_NET_CLIENT_LIST_STACKING").unwrap_or(0);
        let active_win = atom(&conn, b"_NET_ACTIVE_WINDOW").unwrap_or(0);
        let cur_desktop = atom(&conn, b"_NET_CURRENT_DESKTOP").unwrap_or(0);
        let wm_state = atom(&conn, b"_NET_WM_STATE").unwrap_or(0);
        let demands_att = atom(&conn, b"_NET_WM_STATE_DEMANDS_ATTENTION").unwrap_or(0);
        let pid_atom = atom(&conn, b"_NET_WM_PID").unwrap_or(0);
        let wm_hints: u32 = AtomEnum::WM_HINTS.into();
        let my_pid = std::process::id();
        let _ = conn.change_window_attributes(
            root,
            &xproto::ChangeWindowAttributesAux::new()
                .event_mask(EventMask::PROPERTY_CHANGE | EventMask::SUBSTRUCTURE_NOTIFY),
        );
        let _ = conn.flush();
        let mut watched: HashSet<u32> = HashSet::new();
        let mut urgent: HashSet<u32> = HashSet::new();
        if client_list != 0 {
            sync_watched_clients(&conn, root, client_list, wm_state, demands_att, my_pid, pid_atom, &mut watched, &mut urgent, &post);
        }
        let mut last_moved = std::time::Instant::now() - std::time::Duration::from_secs(1);
        while let Ok(ev) = conn.wait_for_event() {
            match ev {
                x11rb::protocol::Event::PropertyNotify(p) if p.window == root && p.state == Property::NEW_VALUE => {
                    if p.atom == client_list || p.atom == client_stack {
                        if client_list != 0 {
                            sync_watched_clients(&conn, root, client_list, wm_state, demands_att, my_pid, pid_atom, &mut watched, &mut urgent, &post);
                        }
                        post(Change::List);
                    } else if p.atom == active_win || p.atom == cur_desktop {
                        post(Change::Foreground);
                    }
                }
                x11rb::protocol::Event::PropertyNotify(p)
                    if p.window != root && (p.atom == wm_state || p.atom == wm_hints) =>
                {
                    let now_urgent = p.state == Property::NEW_VALUE && win_urgent(&conn, p.window, wm_state, demands_att);
                    if now_urgent {
                        if urgent.insert(p.window) {
                            post(Change::Attention(p.window as isize, true));
                        }
                    } else if urgent.remove(&p.window) {
                        post(Change::Attention(p.window as isize, false));
                    }
                }
                x11rb::protocol::Event::DestroyNotify(dn) => {
                    watched.remove(&dn.window);
                    if urgent.remove(&dn.window) {
                        post(Change::Attention(dn.window as isize, false));
                    }
                }
                // Ignore override-redirect windows (Smooth's own overlay `s.raise()`, tooltips, popups)
                // and coalesce rapid ConfigureNotify bursts during fullscreen mode switches.
                x11rb::protocol::Event::ConfigureNotify(cn)
                    if !cn.override_redirect
                        && (FOLLOW.load(Ordering::Relaxed)
                            || LIVE_WATCH.load(Ordering::Relaxed)) =>
                {
                    if last_moved.elapsed() >= std::time::Duration::from_millis(40) {
                        last_moved = std::time::Instant::now();
                        post(Change::Moved);
                    }
                }
                _ => {}
            }
        }
    });
}

static APP_WINDOWS: OnceLock<Mutex<HashMap<String, isize>>> = OnceLock::new();

pub fn remember_window(app_id: &str, hwnd: isize) {
    if app_id.is_empty() || hwnd == 0 {
        return;
    }
    let map = APP_WINDOWS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(mut g) = map.lock() {
        g.insert(app_id.to_string(), hwnd);
    }
}

pub fn window_icon(hwnd: isize, target_px: i32) -> Option<crate::image::Pixels> {
    if hwnd == 0 {
        return None;
    }
    let target = target_px.max(48) as u32;
    let raw = with_x11(|wx| {
        let prop = cached_atom(wx, b"_NET_WM_ICON")?;
        let r = wx
            .conn
            .get_property(false, hwnd as u32, prop, AtomEnum::CARDINAL, 0, 262_144)
            .ok()?
            .reply()
            .ok()?;
        let data: Vec<u32> = r.value32()?.collect();
        (!data.is_empty()).then_some(data)
    })?;
    // Walk concatenated (w, h, w*h ARGB u32 pixels...) entries and pick best size.
    let mut idx = 0usize;
    let mut best: Option<(u32, u32, usize, i64)> = None;
    while idx + 2 <= raw.len() {
        let w = raw[idx];
        let h = raw[idx + 1];
        let len = (w as usize).saturating_mul(h as usize);
        if w == 0 || h == 0 || w > 1024 || h > 1024 || idx + 2 + len > raw.len() {
            break;
        }
        let sz = w.max(h);
        let diff = (sz as i64 - target as i64).abs();
        let penalty = if sz < 32 { 10_000 } else if sz < target { diff * 2 } else { diff };
        if best.is_none_or(|b| penalty < b.3) {
            best = Some((w, h, idx + 2, penalty));
        }
        idx += 2 + len;
    }
    let (w, h, start, _) = best?;
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for &argb in &raw[start..start + (w * h) as usize] {
        let a = ((argb >> 24) & 0xff) as u8;
        let r = ((argb >> 16) & 0xff) as u8;
        let g = ((argb >> 8) & 0xff) as u8;
        let b = (argb & 0xff) as u8;
        let au = a as u16;
        let pm = |v: u8| ((v as u16 * au + 127) / 255) as u8;
        bgra.push(pm(b));
        bgra.push(pm(g));
        bgra.push(pm(r));
        bgra.push(a);
    }
    let px = crate::image::Pixels { w, h, bgra };
    let out_sz = target_px.max(32) as u32;
    let trimmed = crate::image::trim(px);
    if trimmed.w > out_sz || trimmed.h > out_sz {
        Some(trimmed.shrink(out_sz, out_sz))
    } else {
        Some(trimmed)
    }
}

pub fn icon(hwnd: isize) -> Option<crate::image::Pixels> {
    window_icon(hwnd, 64)
}

pub fn icon_for_app(app_id: &str, target_px: i32) -> Option<crate::image::Pixels> {
    let hwnd = APP_WINDOWS
        .get()
        .and_then(|m| m.lock().ok())
        .and_then(|g| g.get(app_id).copied())?;
    window_icon(hwnd, target_px)
}

pub fn describe(exe: &str) -> String {
    file_stem(exe)
}

pub fn says(_exe: &str, _what: &str) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_icccm_urgency_and_ewmh_demands_attention() {
        assert!(!wm_hints_urgent(&[]));
        assert!(!wm_hints_urgent(&[0x03])); // InputHint | StateHint only
        assert!(wm_hints_urgent(&[0x100])); // UrgencyHint
        assert!(wm_hints_urgent(&[0x103, 1, 1]));

        assert!(!states_demand_attention(&[10, 20], 30));
        assert!(states_demand_attention(&[10, 30, 20], 30));
        assert!(!states_demand_attention(&[0], 0));
    }
}
