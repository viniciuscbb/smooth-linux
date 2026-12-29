//! Battery, power profiles, and display brightness on Linux.
use crate::Post;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU8, Ordering::Relaxed};
use std::sync::mpsc::{channel, Sender};

// 0 = unknown, 1 = Efficiency, 2 = Balanced, 3 = Performance
static CACHED_MODE: AtomicU8 = AtomicU8::new(0);

fn store_cached_mode(m: Option<Mode>) {
    let v = match m {
        None => 0,
        Some(Mode::Efficiency) => 1,
        Some(Mode::Balanced) => 2,
        Some(Mode::Performance) => 3,
    };
    CACHED_MODE.store(v, Relaxed);
}

fn load_cached_mode() -> Option<Mode> {
    match CACHED_MODE.load(Relaxed) {
        1 => Some(Mode::Efficiency),
        2 => Some(Mode::Balanced),
        3 => Some(Mode::Performance),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
    pub plugged: bool,
    pub saver: bool,
    pub minutes: Option<u32>,
}

fn read_u64(path: &Path) -> Option<u64> {
    std::fs::read_to_string(path).ok()?.trim().parse().ok()
}

pub fn battery() -> Option<Battery> {
    let dir = std::fs::read_dir("/sys/class/power_supply").ok()?;
    let mut bat: Option<PathBuf> = None;
    let mut plugged = false;
    for e in dir.flatten() {
        let p = e.path();
        let kind = std::fs::read_to_string(p.join("type")).unwrap_or_default();
        match kind.trim() {
            "Battery" if bat.is_none() => {
                if p.join("capacity").exists() {
                    bat = Some(p);
                }
            }
            "Mains" => {
                if read_u64(&p.join("online")) == Some(1) {
                    plugged = true;
                }
            }
            _ => {}
        }
    }
    let bp = bat?;
    let percent = read_u64(&bp.join("capacity"))?.min(100) as u8;
    let status = std::fs::read_to_string(bp.join("status")).unwrap_or_default();
    let charging = status.trim().eq_ignore_ascii_case("Charging");
    // Use cached power profile from the background `schemes()` thread so reading battery never
    // blocks the UI/startup thread on `powerprofilesctl` / system D-Bus.
    let saver = load_cached_mode() == Some(Mode::Efficiency);
    let now = read_u64(&bp.join("energy_now")).or_else(|| read_u64(&bp.join("charge_now")));
    let rate = read_u64(&bp.join("power_now")).or_else(|| read_u64(&bp.join("current_now")));
    let minutes = match (now, rate) {
        (Some(n), Some(r)) if r > 0 && !charging && !plugged => Some(((n as u128 * 60) / r as u128).min(3600) as u32),
        _ => None,
    };
    Some(Battery { percent, charging, plugged: plugged || charging, saver, minutes })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Efficiency,
    Balanced,
    Performance,
}

pub fn mode() -> Option<Mode> {
    let out = Command::new("powerprofilesctl").arg("get").stderr(Stdio::null()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let res = match String::from_utf8_lossy(&out.stdout).trim() {
        "power-saver" => Some(Mode::Efficiency),
        "balanced" => Some(Mode::Balanced),
        "performance" => Some(Mode::Performance),
        _ => None,
    };
    store_cached_mode(res);
    res
}

pub fn set_mode(m: Mode) -> bool {
    let name = match m {
        Mode::Efficiency => "power-saver",
        Mode::Balanced => "balanced",
        Mode::Performance => "performance",
    };
    let ok = Command::new("powerprofilesctl").args(["set", name]).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success());
    if ok {
        store_cached_mode(Some(m));
    }
    ok
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plan {
    pub id: u128,
    pub name: String,
    pub active: bool,
}

pub fn plans() -> Vec<Plan> {
    vec![]
}

pub fn set_plan(_id: u128) -> bool {
    false
}

pub enum Pick {
    Refresh,
    Mode(Mode),
    Plan(u128),
}

/// Read and switch power profiles off the main thread so Quick Settings opens immediately.
pub fn schemes(post: Post<(Option<Mode>, Vec<Plan>)>) -> Sender<Pick> {
    let (tx, rx) = channel::<Pick>();
    crate::util::thread("power", move || {
        while let Ok(first) = rx.recv() {
            let mut next = first;
            for later in rx.try_iter() {
                next = later;
            }
            match next {
                Pick::Refresh => {}
                Pick::Mode(m) => {
                    let _ = set_mode(m);
                }
                Pick::Plan(id) => {
                    let _ = set_plan(id);
                }
            }
            post((mode(), plans()));
        }
    });
    tx
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub monitor: isize,
    pub level: f32,
}

pub enum Cmd {
    Refresh,
    Set(isize, f32),
}

fn backlight_dir() -> Option<PathBuf> {
    std::fs::read_dir("/sys/class/backlight").ok()?.flatten().map(|e| e.path()).find(|p| p.join("max_brightness").exists())
}

fn read_backlight() -> Option<f32> {
    let d = backlight_dir()?;
    let max = read_u64(&d.join("max_brightness"))? as f32;
    let cur = read_u64(&d.join("brightness"))? as f32;
    (max > 0.0).then_some((cur / max).clamp(0.05, 1.0))
}

fn write_backlight(level: f32) -> bool {
    let Some(d) = backlight_dir() else { return false };
    let Some(max) = read_u64(&d.join("max_brightness")) else { return false };
    let val = ((level.clamp(0.05, 1.0) * max as f32).round() as u64).max(1);
    std::fs::write(d.join("brightness"), val.to_string()).is_ok()
}

fn set_xrandr_brightness(name: &str, level: f32) -> bool {
    Command::new("xrandr")
        .args(["--output", name, "--brightness", &format!("{:.2}", level.clamp(0.15, 1.0))])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

fn read_xrandr_brightness(name: &str) -> Option<f32> {
    let out = Command::new("xrandr").arg("--verbose").stderr(Stdio::null()).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let mut in_out = false;
    for line in text.lines() {
        if !line.starts_with(' ') && !line.starts_with('\t') {
            in_out = line.starts_with(name) && line.contains(" connected");
        } else if in_out {
            if let Some(rest) = line.trim().strip_prefix("Brightness:") {
                return rest.trim().parse::<f32>().ok().map(|v| v.clamp(0.0, 1.0));
            }
        }
    }
    None
}

/// Whether multiple monitors are currently mirrored onto the same desktop rectangle.
pub fn duplicated() -> bool {
    let mons = crate::util::monitors();
    mons.len() > 1 && mons.windows(2).any(|w| w[0].x == w[1].x && w[0].y == w[1].y)
}

pub fn brightness(post: Post<Vec<Screen>>) -> Sender<Cmd> {
    let (tx, rx) = channel::<Cmd>();
    crate::util::thread("brightness", move || {
        let mut screens: Vec<Screen> = vec![];
        while let Ok(first) = rx.recv() {
            let (mut look, mut set) = (false, vec![]);
            for c in std::iter::once(first).chain(rx.try_iter()) {
                match c {
                    Cmd::Refresh => look = true,
                    Cmd::Set(m, v) => {
                        set.retain(|s: &(isize, f32)| s.0 != m);
                        set.push((m, v.clamp(0.15, 1.0)));
                    }
                }
            }
            let mons = crate::util::monitors();
            for (m, v) in set {
                let ok = if mons.first().is_some_and(|f| f.id == m) && write_backlight(v) {
                    true
                } else if let Some(mon) = mons.iter().find(|x| x.id == m) {
                    set_xrandr_brightness(&mon.name, v)
                } else {
                    false
                };
                if ok {
                    if let Some(s) = screens.iter_mut().find(|s| s.monitor == m) {
                        s.level = v;
                    }
                }
            }
            if look {
                screens = mons
                    .iter()
                    .enumerate()
                    .filter_map(|(i, mon)| {
                        let lvl = if i == 0 {
                            read_backlight().or_else(|| read_xrandr_brightness(&mon.name))
                        } else {
                            read_xrandr_brightness(&mon.name)
                        };
                        lvl.map(|level| Screen { monitor: mon.id, level })
                    })
                    .collect();
                post(screens.clone());
            }
        }
    });
    tx
}
