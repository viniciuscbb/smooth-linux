//! Global hotkeys on X11 via XInput2 (`RawKeyPress`/`RawKeyRelease`/`RawButtonPress`) + passive `GrabKey`,
//! `Alt+Tab` active keyboard grab, crash-safe GNOME keybinding guard, and cached `XTest` synthetic input.
use crate::Post;
use std::collections::HashMap;
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use x11rb::connection::Connection;
use x11rb::protocol::xinput::{self, XIEventMask};
use x11rb::protocol::xproto::{self, ConnectionExt as _, GrabMode, KeyButMask, ModMask};
use x11rb::protocol::xtest;
use x11rb::rust_connection::RustConnection;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Win,
    App(usize, bool),
    Quick,
    System,
    Notifications,
    Sound,
    Tray,
    Search,
    Clips,
    Switch(bool),
    SwitchApp(bool),
    SwitchDone,
    SwitchKey(u16),
    VolumeUp,
    VolumeDown,
    Mute,
    Language,
    Lock(bool, bool),
    Native(u16, bool),
}

static RUNNING: AtomicBool = AtomicBool::new(false);
static SNIP: AtomicU64 = AtomicU64::new(0);
pub static WIN: AtomicBool = AtomicBool::new(true);
/// In games, keep bare Super opening Smooth even while other desktop chords are left alone.
pub static WIN_ONLY: AtomicBool = AtomicBool::new(false);
pub static THEIR_START: AtomicBool = AtomicBool::new(false);
pub static ALT_TAB: AtomicBool = AtomicBool::new(false);
pub static SAME_APP: AtomicBool = AtomicBool::new(false);
pub static VOLUME: AtomicBool = AtomicBool::new(false);
pub static CLIPS: AtomicBool = AtomicBool::new(true);
pub static SEARCH: AtomicBool = AtomicBool::new(true);
pub static NOTES: AtomicBool = AtomicBool::new(false);
pub static LANGUAGE: AtomicU8 = AtomicU8::new(0);
pub static LOCKS: AtomicBool = AtomicBool::new(false);
pub static SWITCHING: AtomicBool = AtomicBool::new(false);
/// User-configured shortcut preferences (independent of temporary game-mode X11 grab suspension),
/// so entering/exiting fullscreen games never spawns `gsettings` or forces GNOME Shell reloads.
pub static USER_WIN: AtomicBool = AtomicBool::new(true);
pub static USER_CLIPS: AtomicBool = AtomicBool::new(true);
pub static USER_NOTES: AtomicBool = AtomicBool::new(false);
pub static USER_ALT_TAB: AtomicBool = AtomicBool::new(false);

pub struct Right;
impl Right {
    pub fn earn() -> Right {
        Right
    }
}

pub fn pasting_by_hand() -> bool {
    false
}

static WAKE_PIPE: OnceLock<(i32, i32)> = OnceLock::new();
static GNOME_LOCK: OnceLock<Mutex<()>> = OnceLock::new();
static XTEST_CACHE: OnceLock<Mutex<Option<(RustConnection, u8, u8, u8)>>> = OnceLock::new();

fn wake_pipe() -> (i32, i32) {
    *WAKE_PIPE.get_or_init(|| {
        let mut fds = [0i32; 2];
        unsafe {
            libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC);
        }
        (fds[0], fds[1])
    })
}

fn wake_keys() {
    let (_, w) = wake_pipe();
    let b = [1u8];
    unsafe {
        let _ = libc::write(w, b.as_ptr() as _, 1);
    }
}

fn drain_wake() {
    let (r, _) = wake_pipe();
    let mut buf = [0u8; 64];
    loop {
        let n = unsafe { libc::read(r, buf.as_mut_ptr() as _, buf.len()) };
        if n <= 0 {
            break;
        }
    }
}

/// Notify the hotkey thread that toggles (`WIN`, `ALT_TAB`, `VOLUME`, `CLIPS`, `SWITCHING`) changed.
pub fn sync() {
    if RUNNING.load(Relaxed) {
        wake_keys();
    }
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn mark_snip() {
    SNIP.store(now_secs(), Relaxed);
}

pub fn since_snip() -> Option<u64> {
    let t = SNIP.load(Relaxed);
    (t != 0).then(|| now_secs().saturating_sub(t))
}

pub fn busy() -> bool {
    SWITCHING.load(Relaxed)
}

// --- Crash-safe GNOME keybinding guard ---

fn keys_guard_path() -> PathBuf {
    crate::util::data_dir().join("keys.json")
}

fn load_saved_gnome() -> HashMap<String, String> {
    let Ok(bytes) = std::fs::read(keys_guard_path()) else {
        return HashMap::new();
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

fn save_gnome_map(map: &HashMap<String, String>) {
    let path = keys_guard_path();
    if map.is_empty() {
        let _ = std::fs::remove_file(path);
    } else if let Ok(bytes) = serde_json::to_vec_pretty(map) {
        let _ = smooth_core::store::write_atomic(&path, &bytes);
    }
}

/// Remove a specific binding (e.g. `"<Super>v"` or `"<Alt>Tab"`) from a GVariant string array.
/// Returns `Some(new_gvariant)` only if the binding was present.
pub(crate) fn strip_gvariant_binding(raw: &str, needle: &str) -> Option<String> {
    let t = raw.trim();
    if t.starts_with("@as") || !t.starts_with('[') || !t.ends_with(']') {
        return None;
    }
    let items: Vec<String> = t[1..t.len() - 1]
        .split(',')
        .map(|s| s.trim().trim_matches('\'').trim_matches('"').to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let needle_low = needle.to_ascii_lowercase();
    let kept: Vec<String> = items
        .iter()
        .filter(|item| item.to_ascii_lowercase() != needle_low)
        .cloned()
        .collect();
    if kept.len() == items.len() {
        return None;
    }
    if kept.is_empty() {
        Some("@as []".into())
    } else {
        let body = kept.iter().map(|s| format!("'{s}'")).collect::<Vec<_>>().join(", ");
        Some(format!("[{body}]"))
    }
}

fn claim_key(saved: &mut HashMap<String, String>, dirty: &mut bool, schema: &str, key: &str, target: &str) {
    let id = format!("{schema}|{key}");
    if saved.contains_key(&id) {
        let _ = crate::util::gsettings_set(schema, key, target);
        return;
    }
    let Some(orig) = crate::util::gsettings_raw_get(schema, key) else {
        return;
    };
    if orig.trim() == target.trim() {
        return;
    }
    saved.insert(id, orig);
    *dirty = true;
    let _ = crate::util::gsettings_set(schema, key, target);
}

fn claim_strip(saved: &mut HashMap<String, String>, dirty: &mut bool, schema: &str, key: &str, needle: &str) {
    let id = format!("{schema}|{key}");
    let current = saved
        .get(&id)
        .cloned()
        .or_else(|| crate::util::gsettings_raw_get(schema, key));
    let Some(orig) = current else { return };
    let Some(updated) = strip_gvariant_binding(&orig, needle) else { return };
    if !saved.contains_key(&id) {
        saved.insert(id, orig);
        *dirty = true;
    }
    let _ = crate::util::gsettings_set(schema, key, &updated);
}

fn release_key(saved: &mut HashMap<String, String>, dirty: &mut bool, schema: &str, key: &str) {
    let id = format!("{schema}|{key}");
    if let Some(orig) = saved.remove(&id) {
        let _ = crate::util::gsettings_set(schema, key, &orig);
        *dirty = true;
    }
}

fn claim_strip_many(saved: &mut HashMap<String, String>, dirty: &mut bool, schema: &str, key: &str, needles: &[&str]) {
    let id = format!("{schema}|{key}");
    let orig = saved
        .get(&id)
        .cloned()
        .or_else(|| crate::util::gsettings_raw_get(schema, key));
    let Some(orig) = orig else { return };
    let mut cur = orig.clone();
    let mut changed = false;
    for &n in needles {
        if let Some(u) = strip_gvariant_binding(&cur, n) {
            cur = u;
            changed = true;
        }
    }
    if changed {
        if !saved.contains_key(&id) {
            saved.insert(id, orig);
            *dirty = true;
        }
        let _ = crate::util::gsettings_set(schema, key, &cur);
    } else if saved.contains_key(&id) {
        release_key(saved, dirty, schema, key);
    }
}

fn apply_gnome_keys(win: bool, clips: bool, notes: bool, alt_tab: bool) {
    let _lock = GNOME_LOCK.get_or_init(|| Mutex::new(())).lock();
    let mut saved = load_saved_gnome();
    let mut dirty = false;
    if win {
        claim_key(&mut saved, &mut dirty, "org.gnome.mutter", "overlay-key", "''");
        claim_key(&mut saved, &mut dirty, "org.gnome.shell.keybindings", "toggle-application-view", "@as []");
        claim_strip(&mut saved, &mut dirty, "org.gnome.shell.keybindings", "toggle-overview", "<Super>s");
        for i in 1..=9 {
            claim_key(&mut saved, &mut dirty, "org.gnome.shell.keybindings", &format!("switch-to-application-{i}"), "@as []");
        }
    } else {
        release_key(&mut saved, &mut dirty, "org.gnome.mutter", "overlay-key");
        release_key(&mut saved, &mut dirty, "org.gnome.shell.keybindings", "toggle-application-view");
        release_key(&mut saved, &mut dirty, "org.gnome.shell.keybindings", "toggle-overview");
        for i in 1..=9 {
            release_key(&mut saved, &mut dirty, "org.gnome.shell.keybindings", &format!("switch-to-application-{i}"));
        }
    }
    let mut tray_strip = vec![];
    if clips {
        tray_strip.push("<Super>v");
    }
    if win && notes {
        tray_strip.push("<Super>n");
    }
    if tray_strip.is_empty() {
        release_key(&mut saved, &mut dirty, "org.gnome.shell.keybindings", "toggle-message-tray");
    } else {
        claim_strip_many(&mut saved, &mut dirty, "org.gnome.shell.keybindings", "toggle-message-tray", &tray_strip);
    }
    if alt_tab {
        claim_strip(&mut saved, &mut dirty, "org.gnome.desktop.wm.keybindings", "switch-windows", "<Alt>Tab");
        claim_strip(&mut saved, &mut dirty, "org.gnome.desktop.wm.keybindings", "switch-windows-backward", "<Shift><Alt>Tab");
        claim_strip(&mut saved, &mut dirty, "org.gnome.desktop.wm.keybindings", "switch-applications", "<Alt>Tab");
        claim_strip(&mut saved, &mut dirty, "org.gnome.desktop.wm.keybindings", "switch-applications-backward", "<Shift><Alt>Tab");
    } else {
        release_key(&mut saved, &mut dirty, "org.gnome.desktop.wm.keybindings", "switch-windows");
        release_key(&mut saved, &mut dirty, "org.gnome.desktop.wm.keybindings", "switch-windows-backward");
        release_key(&mut saved, &mut dirty, "org.gnome.desktop.wm.keybindings", "switch-applications");
        release_key(&mut saved, &mut dirty, "org.gnome.desktop.wm.keybindings", "switch-applications-backward");
    }
    if dirty {
        save_gnome_map(&saved);
    }
}

/// Restore every GNOME keybinding that Smooth previously claimed (safe to call on exit, `--restore`, or `--guard`).
pub fn restore_gnome_keys() {
    let _lock = GNOME_LOCK.get_or_init(|| Mutex::new(())).lock();
    let saved = load_saved_gnome();
    if saved.is_empty() {
        return;
    }
    for (id, orig) in &saved {
        if let Some((schema, key)) = id.split_once('|') {
            let _ = crate::util::gsettings_set(schema, key, orig);
        }
    }
    let _ = std::fs::remove_file(keys_guard_path());
}

// --- Cached XTest synthetic keys ---

fn find_keycode(keysyms: &[u32], min: u8, max: u8, kpk: usize, sym: u32) -> Option<u8> {
    if kpk == 0 {
        return None;
    }
    for i in 0..=(max - min) as usize {
        for j in 0..kpk {
            if keysyms.get(i * kpk + j).copied() == Some(sym) {
                return Some(min + i as u8);
            }
        }
    }
    None
}

fn with_xtest(f: impl FnOnce(&RustConnection, u8, u8, u8)) {
    if std::env::var_os("DISPLAY").is_none() {
        return;
    }
    let mutex = XTEST_CACHE.get_or_init(|| Mutex::new(None));
    let Ok(mut guard) = mutex.lock() else { return };
    if guard.is_none() {
        if let Ok((conn, _)) = RustConnection::connect(None) {
            let min = conn.setup().min_keycode;
            let max = conn.setup().max_keycode;
            if let Ok(Ok(map)) = conn.get_keyboard_mapping(min, max - min + 1).map(|c| c.reply()) {
                let kpk = map.keysyms_per_keycode as usize;
                let ctrl = find_keycode(&map.keysyms, min, max, kpk, 0xffe3).unwrap_or(0);
                let v = find_keycode(&map.keysyms, min, max, kpk, b'v' as u32).unwrap_or(0);
                let print = find_keycode(&map.keysyms, min, max, kpk, 0xff61).unwrap_or(0);
                *guard = Some((conn, ctrl, v, print));
            }
        }
    }
    if let Some((conn, ctrl, v, print)) = guard.as_ref() {
        f(conn, *ctrl, *v, *print);
    }
}

/// Synthesise `Ctrl+V` via X11 XTest extension into the focused window.
pub fn paste() {
    with_xtest(|conn, ctrl, v, _| {
        if ctrl == 0 || v == 0 {
            return;
        }
        let _ = xtest::fake_input(conn, xproto::KEY_PRESS_EVENT, ctrl, 0, 0, 0, 0, 0);
        let _ = xtest::fake_input(conn, xproto::KEY_PRESS_EVENT, v, 0, 0, 0, 0, 0);
        let _ = xtest::fake_input(conn, xproto::KEY_RELEASE_EVENT, v, 0, 0, 0, 0, 0);
        let _ = xtest::fake_input(conn, xproto::KEY_RELEASE_EVENT, ctrl, 0, 0, 0, 0, 0);
        let _ = conn.flush();
    });
}

/// Synthesise the `Print` key so GNOME Shell's native interactive screenshot UI opens cleanly.
pub fn press_print() -> bool {
    let mut sent = false;
    with_xtest(|conn, _, _, print| {
        if print == 0 {
            return;
        }
        let ok = xtest::fake_input(conn, xproto::KEY_PRESS_EVENT, print, 0, 0, 0, 0, 0).is_ok()
            && xtest::fake_input(conn, xproto::KEY_RELEASE_EVENT, print, 0, 0, 0, 0, 0).is_ok()
            && conn.flush().is_ok();
        sent = ok;
    });
    sent
}

fn keysym_to_switch_vk(sym: u32) -> Option<u16> {
    match sym {
        0xff1b => Some(0x1B), // VK_ESCAPE
        0xff0d | 0xff8d => Some(0x0D), // VK_RETURN
        0xff08 => Some(0x08), // VK_BACK
        0xffff => Some(0x2E), // VK_DELETE
        0xff51 => Some(0x25), // VK_LEFT
        0xff52 => Some(0x26), // VK_UP
        0xff53 => Some(0x27), // VK_RIGHT
        0xff54 => Some(0x28), // VK_DOWN
        0x0020 => Some(0x20), // VK_SPACE
        0x0030..=0x0039 => Some(sym as u16),
        0x0061..=0x007a => Some((sym - 32) as u16),
        0x0041..=0x005a => Some(sym as u16),
        _ => None,
    }
}

pub fn start(post: Post<Key>) {
    if RUNNING.swap(true, Relaxed) {
        sync();
        return;
    }
    let _ = wake_pipe();
    crate::util::thread("keys", move || {
        let Ok((conn, screen_num)) = RustConnection::connect(None) else {
            RUNNING.store(false, Relaxed);
            return;
        };
        let root = conn.setup().roots[screen_num].root;
        let min = conn.setup().min_keycode;
        let max = conn.setup().max_keycode;
        let Some(map) = conn.get_keyboard_mapping(min, max - min + 1).ok().and_then(|c| c.reply().ok()) else {
            RUNNING.store(false, Relaxed);
            return;
        };
        let kpk = map.keysyms_per_keycode as usize;
        let find = |sym: u32| find_keycode(&map.keysyms, min, max, kpk, sym);

        // Subscribe to XInput2 raw keyboard & mouse-button events for bare Super tap,
        // non-intrusive PrintScreen detection, and reliable Alt release during Alt+Tab.
        if xinput::xi_query_version(&conn, 2, 0).ok().and_then(|c| c.reply().ok()).is_some() {
            let em = xinput::EventMask {
                deviceid: 1, // XIAllMasterDevices
                mask: vec![
                    XIEventMask::RAW_KEY_PRESS
                        | XIEventMask::RAW_KEY_RELEASE
                        | XIEventMask::RAW_BUTTON_PRESS,
                ],
            };
            let _ = xinput::xi_select_events(&conn, root, &[em]);
        }

        let kc_v = find(b'v' as u32).unwrap_or(0);
        let kc_a = find(b'a' as u32).unwrap_or(0);
        let kc_b = find(b'b' as u32).unwrap_or(0);
        let kc_n = find(b'n' as u32).unwrap_or(0);
        let kc_s = find(b's' as u32).unwrap_or(0);
        let kc_x = find(b'x' as u32).unwrap_or(0);
        let kc_grave = find(b'`' as u32).or_else(|| find(0xfe50)).or_else(|| find(b'\'' as u32)).unwrap_or(49);
        let kc_caps = find(0xffe5).unwrap_or(0);
        let kc_num = find(0xff7f).unwrap_or(0);
        let kc_esc = find(0xff1b).unwrap_or(0);
        let kc_tab = find(0xff09).unwrap_or(0);
        let kc_super_l = find(0xffeb).unwrap_or(0);
        let kc_super_r = find(0xffec).unwrap_or(0);
        let kc_alt_l = find(0xffe9).unwrap_or(0);
        let kc_alt_r = find(0xffea).unwrap_or(0);
        let kc_shift_l = find(0xffe1).unwrap_or(0);
        let kc_shift_r = find(0xffe2).unwrap_or(0);
        let kc_print = find(0xff61).unwrap_or(0);
        let kc_vol_up = find(0x1008ff13).unwrap_or(0);
        let kc_vol_dn = find(0x1008ff11).unwrap_or(0);
        let kc_vol_mute = find(0x1008ff12).unwrap_or(0);
        let mut digit_codes = [0u8; 9];
        for i in 0..9 {
            digit_codes[i] = find(b'1' as u32 + i as u32).unwrap_or(0);
        }

        let grab_combo = |code: u8, mods: ModMask| {
            if code == 0 {
                return;
            }
            for lock in [ModMask::default(), ModMask::LOCK, ModMask::M2, ModMask::LOCK | ModMask::M2] {
                let _ = conn.grab_key(true, root, mods | lock, code, GrabMode::ASYNC, GrabMode::ASYNC);
            }
        };

        let apply_grabs = |win: bool, win_only: bool, clips: bool, search: bool, notes: bool, alt_tab: bool, same_app: bool, volume: bool| {
            let _ = conn.ungrab_key(xproto::Grab::ANY, root, ModMask::ANY);
            if clips {
                grab_combo(kc_v, ModMask::M4);
            }
            if win || win_only {
                grab_combo(kc_esc, ModMask::CONTROL);
            }
            if win {
                grab_combo(kc_a, ModMask::M4);
                grab_combo(kc_b, ModMask::M4);
                grab_combo(kc_x, ModMask::M4);
                if search {
                    grab_combo(kc_s, ModMask::M4);
                }
                grab_combo(kc_v, ModMask::M4 | ModMask::CONTROL);
                if notes {
                    grab_combo(kc_n, ModMask::M4);
                }
                for &d in &digit_codes {
                    grab_combo(d, ModMask::M4);
                    grab_combo(d, ModMask::M4 | ModMask::SHIFT);
                }
            }
            if alt_tab {
                grab_combo(kc_tab, ModMask::M1);
                grab_combo(kc_tab, ModMask::M1 | ModMask::SHIFT);
            }
            if same_app {
                grab_combo(kc_grave, ModMask::M1);
                grab_combo(kc_grave, ModMask::M1 | ModMask::SHIFT);
            }
            if volume {
                grab_combo(kc_vol_up, ModMask::default());
                grab_combo(kc_vol_dn, ModMask::default());
                grab_combo(kc_vol_mute, ModMask::default());
            }
            let _ = conn.flush();
        };

        let mut cur_gnome = (
            USER_WIN.load(Relaxed),
            USER_CLIPS.load(Relaxed),
            USER_NOTES.load(Relaxed),
            USER_ALT_TAB.load(Relaxed),
        );
        apply_gnome_keys(cur_gnome.0, cur_gnome.1, cur_gnome.2, cur_gnome.3);

        let mut cur_cfg = (
            WIN.load(Relaxed),
            WIN_ONLY.load(Relaxed),
            CLIPS.load(Relaxed),
            SEARCH.load(Relaxed),
            NOTES.load(Relaxed),
            ALT_TAB.load(Relaxed),
            SAME_APP.load(Relaxed),
            VOLUME.load(Relaxed),
        );
        apply_grabs(cur_cfg.0, cur_cfg.1, cur_cfg.2, cur_cfg.3, cur_cfg.4, cur_cfg.5, cur_cfg.6, cur_cfg.7);

        let (wake_r, _) = wake_pipe();
        let xfd = conn.stream().as_raw_fd();
        let mut super_armed: Option<(u8, Instant)> = None;
        let mut kb_grabbed = false;

        while RUNNING.load(Relaxed) {
            let mut fds = [
                libc::pollfd { fd: xfd, events: libc::POLLIN, revents: 0 },
                libc::pollfd { fd: wake_r, events: libc::POLLIN, revents: 0 },
            ];
            let timeout = if kb_grabbed { 100 } else { -1 };
            unsafe {
                libc::poll(fds.as_mut_ptr(), 2, timeout);
            }
            drain_wake();
            if !RUNNING.load(Relaxed) {
                break;
            }
            if kb_grabbed && !SWITCHING.load(Relaxed) {
                let _ = conn.ungrab_keyboard(x11rb::CURRENT_TIME);
                let _ = conn.flush();
                kb_grabbed = false;
            }
            let want_gnome = (
                USER_WIN.load(Relaxed),
                USER_CLIPS.load(Relaxed),
                USER_NOTES.load(Relaxed),
                USER_ALT_TAB.load(Relaxed),
            );
            if want_gnome != cur_gnome {
                cur_gnome = want_gnome;
                apply_gnome_keys(cur_gnome.0, cur_gnome.1, cur_gnome.2, cur_gnome.3);
            }
            let want_cfg = (
                WIN.load(Relaxed),
                WIN_ONLY.load(Relaxed),
                CLIPS.load(Relaxed),
                SEARCH.load(Relaxed),
                NOTES.load(Relaxed),
                ALT_TAB.load(Relaxed),
                SAME_APP.load(Relaxed),
                VOLUME.load(Relaxed),
            );
            if want_cfg != cur_cfg {
                cur_cfg = want_cfg;
                apply_grabs(cur_cfg.0, cur_cfg.1, cur_cfg.2, cur_cfg.3, cur_cfg.4, cur_cfg.5, cur_cfg.6, cur_cfg.7);
            }

            while let Ok(Some(ev)) = conn.poll_for_event() {
                match ev {
                    x11rb::protocol::Event::XinputRawButtonPress(_) => {
                        // Cancel bare Super tap when user performs Super+click/drag.
                        super_armed = None;
                    }
                    x11rb::protocol::Event::XinputRawKeyPress(e) => {
                        let kc = e.detail as u8;
                        if kc != 0 && kc == kc_print {
                            mark_snip();
                        }
                        if kc != 0 && (kc == kc_super_l || kc == kc_super_r) {
                            if (WIN.load(Relaxed) || WIN_ONLY.load(Relaxed)) && super_armed.is_none() && !SWITCHING.load(Relaxed) {
                                super_armed = Some((kc, Instant::now()));
                            }
                        } else {
                            // Any other key pressed while Super is held disarms bare-Super tap.
                            super_armed = None;
                        }
                    }
                    x11rb::protocol::Event::XinputRawKeyRelease(e) => {
                        let kc = e.detail as u8;
                        if LOCKS.load(Relaxed) && kc != 0 && (kc == kc_caps || kc == kc_num) {
                            if let Ok(Ok(ptr)) = conn.query_pointer(root).map(|c| c.reply()) {
                                let num = kc == kc_num;
                                let on = if num { ptr.mask.contains(KeyButMask::MOD2) } else { ptr.mask.contains(KeyButMask::LOCK) };
                                post(Key::Lock(num, on));
                            }
                        }
                        if let Some((armed_kc, at)) = super_armed {
                            if kc == armed_kc {
                                super_armed = None;
                                if (WIN.load(Relaxed) || WIN_ONLY.load(Relaxed))
                                    && !SWITCHING.load(Relaxed)
                                    && at.elapsed() < Duration::from_millis(650)
                                {
                                    post(Key::Win);
                                }
                            }
                        }
                        if (kc == kc_alt_l || kc == kc_alt_r) && (kb_grabbed || SWITCHING.load(Relaxed)) {
                            if kb_grabbed {
                                let _ = conn.ungrab_keyboard(x11rb::CURRENT_TIME);
                                let _ = conn.flush();
                                kb_grabbed = false;
                            }
                            if SWITCHING.swap(false, Relaxed) {
                                post(Key::SwitchDone);
                            }
                        }
                    }
                    x11rb::protocol::Event::KeyRelease(kr) => {
                        let kc = kr.detail;
                        if (kc == kc_alt_l || kc == kc_alt_r) && (kb_grabbed || SWITCHING.load(Relaxed)) {
                            if kb_grabbed {
                                let _ = conn.ungrab_keyboard(x11rb::CURRENT_TIME);
                                let _ = conn.flush();
                                kb_grabbed = false;
                            }
                            if SWITCHING.swap(false, Relaxed) {
                                post(Key::SwitchDone);
                            }
                        }
                    }
                    x11rb::protocol::Event::KeyPress(kp) => {
                        super_armed = None;
                        let kc = kp.detail;
                        let state = kp.state;
                        let shift_on = state.contains(KeyButMask::SHIFT);
                        let ctrl_on = state.contains(KeyButMask::CONTROL);
                        let super_on = state.contains(KeyButMask::MOD4);
                        let alt_on = state.contains(KeyButMask::MOD1);

                        if kb_grabbed {
                            if !SWITCHING.load(Relaxed) {
                                let _ = conn.ungrab_keyboard(x11rb::CURRENT_TIME);
                                let _ = conn.flush();
                                kb_grabbed = false;
                                continue;
                            }
                            if kc == kc_tab {
                                post(Key::Switch(shift_on));
                                continue;
                            }
                            if kc == kc_alt_l || kc == kc_alt_r || kc == kc_shift_l || kc == kc_shift_r {
                                continue;
                            }
                            if kpk > 0 && kc >= min {
                                let idx = (kc - min) as usize * kpk;
                                if let Some(&sym) = map.keysyms.get(idx) {
                                    if let Some(vk) = keysym_to_switch_vk(sym) {
                                        if vk == 0x1B || vk == 0x0D {
                                            let _ = conn.ungrab_keyboard(x11rb::CURRENT_TIME);
                                            let _ = conn.flush();
                                            kb_grabbed = false;
                                        }
                                        post(Key::SwitchKey(vk));
                                    }
                                }
                            }
                            continue;
                        }

                        if alt_on && kc == kc_tab && ALT_TAB.load(Relaxed) {
                            SWITCHING.store(true, Relaxed);
                            if conn
                                .grab_keyboard(false, root, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)
                                .is_ok()
                            {
                                let _ = conn.flush();
                                kb_grabbed = true;
                            }
                            post(Key::Switch(shift_on));
                        } else if alt_on && kc == kc_grave && SAME_APP.load(Relaxed) {
                            SWITCHING.store(true, Relaxed);
                            if conn
                                .grab_keyboard(false, root, x11rb::CURRENT_TIME, GrabMode::ASYNC, GrabMode::ASYNC)
                                .is_ok()
                            {
                                let _ = conn.flush();
                                kb_grabbed = true;
                            }
                            post(Key::SwitchApp(shift_on));
                        } else if kc != 0 && kc == kc_vol_up && VOLUME.load(Relaxed) {
                            post(Key::VolumeUp);
                        } else if kc != 0 && kc == kc_vol_dn && VOLUME.load(Relaxed) {
                            post(Key::VolumeDown);
                        } else if kc != 0 && kc == kc_vol_mute && VOLUME.load(Relaxed) {
                            post(Key::Mute);
                        } else if ctrl_on && !shift_on && !alt_on && !super_on && kc == kc_esc && (WIN.load(Relaxed) || WIN_ONLY.load(Relaxed)) {
                            post(Key::Win);
                        } else if super_on && ctrl_on && kc == kc_v && WIN.load(Relaxed) {
                            post(Key::Sound);
                        } else if super_on && !ctrl_on && kc == kc_v && CLIPS.load(Relaxed) {
                            post(Key::Clips);
                        } else if super_on && kc == kc_a && WIN.load(Relaxed) {
                            post(Key::Quick);
                        } else if super_on && kc == kc_x && WIN.load(Relaxed) {
                            post(Key::System);
                        } else if super_on && kc == kc_n && WIN.load(Relaxed) && NOTES.load(Relaxed) {
                            post(Key::Notifications);
                        } else if super_on && kc == kc_b && WIN.load(Relaxed) {
                            post(Key::Tray);
                        } else if super_on && !shift_on && kc == kc_s && WIN.load(Relaxed) && SEARCH.load(Relaxed) {
                            post(Key::Search);
                        } else if super_on && WIN.load(Relaxed) {
                            if let Some(idx) = digit_codes.iter().position(|&c| c != 0 && c == kc) {
                                post(Key::App(idx, shift_on));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        if kb_grabbed {
            let _ = conn.ungrab_keyboard(x11rb::CURRENT_TIME);
        }
        let _ = conn.ungrab_key(xproto::Grab::ANY, root, ModMask::ANY);
        let _ = conn.flush();
        restore_gnome_keys();
    });
}

pub fn stop() {
    let was = RUNNING.swap(false, Relaxed);
    SWITCHING.store(false, Relaxed);
    if was {
        wake_keys();
    }
    restore_gnome_keys();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strip_gvariant_binding_preserves_other_keys() {
        assert_eq!(
            strip_gvariant_binding("['<Super>v', '<Super>m']", "<Super>v"),
            Some("['<Super>m']".into())
        );
        assert_eq!(
            strip_gvariant_binding("['<Alt>Tab']", "<Alt>Tab"),
            Some("@as []".into())
        );
        assert_eq!(
            strip_gvariant_binding("['<Super>Tab']", "<Alt>Tab"),
            None
        );
        assert_eq!(strip_gvariant_binding("@as []", "<Alt>Tab"), None);
    }
}
