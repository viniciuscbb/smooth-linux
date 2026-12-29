//! Laptop brightness key watcher via `/sys/class/backlight` so the pill shows brightness changes.
use crate::Post;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU8, Ordering::Relaxed};
use std::time::Duration;

static ACTIVE: AtomicBool = AtomicBool::new(false);
static GEN: AtomicU32 = AtomicU32::new(0);
static LAST_LEVEL: AtomicU8 = AtomicU8::new(255);

fn backlight_dir() -> Option<PathBuf> {
    let entries = std::fs::read_dir("/sys/class/backlight").ok()?;
    for e in entries.flatten() {
        let p = e.path();
        if p.join("brightness").is_file() && p.join("max_brightness").is_file() {
            return Some(p);
        }
    }
    None
}

fn read_percent(dir: &PathBuf) -> Option<u8> {
    let cur: f64 = std::fs::read_to_string(dir.join("brightness")).ok()?.trim().parse().ok()?;
    let max: f64 = std::fs::read_to_string(dir.join("max_brightness")).ok()?.trim().parse().ok()?;
    if max <= 0.0 {
        return None;
    }
    Some(((cur / max) * 100.0).round().clamp(0.0, 100.0) as u8)
}

pub fn restore() {}
pub fn wake() {}
pub fn volume_ends(_yes: bool) {}

pub fn told(level: u8, _changed: bool) {
    LAST_LEVEL.store(level, Relaxed);
}

pub fn replace(on: bool, post: impl FnOnce() -> Post<u8>) {
    if !on {
        stop();
        return;
    }
    if ACTIVE.swap(true, Relaxed) {
        return;
    }
    let Some(dir) = backlight_dir() else {
        ACTIVE.store(false, Relaxed);
        return;
    };
    let me = GEN.fetch_add(1, Relaxed) + 1;
    let post = post();
    crate::util::thread("indicator", move || {
        let mut last = read_percent(&dir).unwrap_or(50);
        LAST_LEVEL.store(last, Relaxed);
        while ACTIVE.load(Relaxed) && GEN.load(Relaxed) == me {
            std::thread::sleep(Duration::from_millis(250));
            if let Some(now) = read_percent(&dir) {
                let told = LAST_LEVEL.load(Relaxed);
                if now != last {
                    last = now;
                    if now != told {
                        LAST_LEVEL.store(now, Relaxed);
                        post(now);
                    }
                }
            }
        }
    });
}

pub fn stop() {
    ACTIVE.store(false, Relaxed);
    GEN.fetch_add(1, Relaxed);
}
