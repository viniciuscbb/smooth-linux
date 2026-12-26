//! Global hotkeys on X11 via `GrabKey` and synthetic `Ctrl+V` pasting via `XTest`.
use crate::Post;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::time::{SystemTime, UNIX_EPOCH};
use x11rb::connection::Connection;
use x11rb::protocol::xproto::{ConnectionExt as _, GrabMode, KeyButMask, ModMask};
use x11rb::protocol::xtest;
use x11rb::rust_connection::RustConnection;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Win,
    App(usize, bool),
    Quick,
    Tray,
    Search,
    Clips,
    Switch(bool),
    SwitchDone,
    SwitchKey(u16),
    VolumeUp,
    VolumeDown,
    Mute,
}

static RUNNING: AtomicBool = AtomicBool::new(false);
static SNIP: AtomicU64 = AtomicU64::new(0);
pub static WIN: AtomicBool = AtomicBool::new(true);
pub static ALT_TAB: AtomicBool = AtomicBool::new(false);
pub static VOLUME: AtomicBool = AtomicBool::new(false);
pub static CLIPS: AtomicBool = AtomicBool::new(true);
pub static SWITCHING: AtomicBool = AtomicBool::new(false);

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn since_snip() -> Option<u64> {
    let t = SNIP.load(Relaxed);
    (t != 0).then(|| now_secs().saturating_sub(t))
}

pub fn busy() -> bool {
    false
}

/// Synthesise `Ctrl+V` via X11 XTest extension into the focused window.
pub fn paste() {
    let _ = (|| -> Option<()> {
        let (conn, _) = RustConnection::connect(None).ok()?;
        let setup = conn.setup();
        let min = setup.min_keycode;
        let max = setup.max_keycode;
        let map = conn.get_keyboard_mapping(min, max - min + 1).ok()?.reply().ok()?;
        let kpk = map.keysyms_per_keycode as usize;
        let find = |sym: u32| -> Option<u8> {
            for i in 0..=(max - min) as usize {
                for j in 0..kpk {
                    if map.keysyms.get(i * kpk + j).copied() == Some(sym) {
                        return Some(min + i as u8);
                    }
                }
            }
            None
        };
        let ctrl = find(0xffe3)?; // Control_L
        let v = find(b'v' as u32)?;
        xtest::fake_input(&conn, x11rb::protocol::xproto::KEY_PRESS_EVENT, ctrl, 0, 0, 0, 0, 0).ok()?;
        xtest::fake_input(&conn, x11rb::protocol::xproto::KEY_PRESS_EVENT, v, 0, 0, 0, 0, 0).ok()?;
        xtest::fake_input(&conn, x11rb::protocol::xproto::KEY_RELEASE_EVENT, v, 0, 0, 0, 0, 0).ok()?;
        xtest::fake_input(&conn, x11rb::protocol::xproto::KEY_RELEASE_EVENT, ctrl, 0, 0, 0, 0, 0).ok()?;
        let _ = conn.flush();
        Some(())
    })();
}

pub fn start(post: Post<Key>) {
    if RUNNING.swap(true, Relaxed) {
        return;
    }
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
        let find = |sym: u32| -> Option<u8> {
            for i in 0..=(max - min) as usize {
                for j in 0..kpk {
                    if map.keysyms.get(i * kpk + j).copied() == Some(sym) {
                        return Some(min + i as u8);
                    }
                }
            }
            None
        };
        let grab = |code: u8, mods: ModMask| {
            for lock in [ModMask::default(), ModMask::LOCK, ModMask::M2, ModMask::LOCK | ModMask::M2] {
                let _ = conn.grab_key(true, root, mods | lock, code, GrabMode::ASYNC, GrabMode::ASYNC);
            }
        };
        // Super+V -> Clipboard, Super+A -> Quick settings, Super+1..9 -> Apps, Print -> mark snip time
        if let Some(v) = find(b'v' as u32) {
            grab(v, ModMask::M4);
        }
        if let Some(a) = find(b'a' as u32) {
            grab(a, ModMask::M4);
        }
        if let Some(s) = find(b's' as u32) {
            grab(s, ModMask::M4 | ModMask::SHIFT);
        }
        let mut digit_codes = [0u8; 9];
        for i in 0..9 {
            if let Some(d) = find(b'1' as u32 + i as u32) {
                digit_codes[i] = d;
                grab(d, ModMask::M4);
                grab(d, ModMask::M4 | ModMask::SHIFT);
            }
        }
        let kc_v = find(b'v' as u32).unwrap_or(0);
        let kc_a = find(b'a' as u32).unwrap_or(0);
        let kc_s = find(b's' as u32).unwrap_or(0);
        let _ = conn.flush();
        while RUNNING.load(Relaxed) {
            let Ok(Some(ev)) = conn.poll_for_event() else {
                std::thread::sleep(std::time::Duration::from_millis(16));
                continue;
            };
            if let x11rb::protocol::Event::KeyPress(kp) = ev {
                let state = kp.state;
                let super_on = state.contains(KeyButMask::MOD4);
                let shift_on = state.contains(KeyButMask::SHIFT);
                if super_on && kp.detail == kc_v {
                    post(Key::Clips);
                } else if super_on && kp.detail == kc_a {
                    post(Key::Quick);
                } else if super_on && shift_on && kp.detail == kc_s {
                    SNIP.store(now_secs(), Relaxed);
                } else if super_on {
                    if let Some(idx) = digit_codes.iter().position(|&c| c != 0 && c == kp.detail) {
                        post(Key::App(idx, shift_on));
                    }
                }
            }
        }
    });
}

pub fn stop() {
    RUNNING.store(false, Relaxed);
}
