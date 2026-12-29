//! Common Linux helpers: data directory, time, GNOME look, X11 RandR monitors, launching, SHA-256, session.
use sha2::{Digest, Sha256};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use x11rb::connection::Connection;
use x11rb::protocol::randr;
use x11rb::protocol::xproto;
use x11rb::rust_connection::RustConnection;

static X_UTIL: OnceLock<Mutex<Option<(RustConnection, usize, u32)>>> = OnceLock::new();
static GLOBAL_SCALE: OnceLock<f32> = OnceLock::new();
static MON_CACHE: OnceLock<Mutex<Option<(Instant, Vec<Monitor>)>>> = OnceLock::new();

fn with_x_util<T>(mut f: impl FnMut(&RustConnection, usize, u32) -> Option<T>) -> Option<T> {
    if std::env::var_os("DISPLAY").is_none() {
        return None;
    }
    let mutex = X_UTIL.get_or_init(|| Mutex::new(None));
    let mut guard = mutex.lock().ok()?;
    for attempt in 0..2 {
        if guard.is_none() {
            let (conn, screen_num) = RustConnection::connect(None).ok()?;
            let root = conn.setup().roots[screen_num].root;
            *guard = Some((conn, screen_num, root));
        }
        if let Some((conn, screen_num, root)) = guard.as_ref() {
            if let Some(res) = f(conn, *screen_num, *root) {
                return Some(res);
            }
        }
        if attempt == 0 {
            *guard = None;
        }
    }
    None
}

pub fn hwnd(h: isize) -> isize {
    h
}

pub fn read(path: impl AsRef<Path>) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

pub fn live_glass() -> bool {
    true
}

pub fn see_behind(_h: isize) -> bool {
    true
}

pub fn data_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("SMOOTH_HOME") {
        return p.into();
    }
    if let Some(xdg) = std::env::var_os("XDG_DATA_HOME") {
        return PathBuf::from(xdg).join("smooth");
    }
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".local/share/smooth");
    }
    std::env::temp_dir().join("smooth")
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// Convert UTC epoch seconds to local wall-clock epoch seconds using `libc::localtime_r`.
pub fn to_local(utc: i64) -> i64 {
    let t = utc as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let ptr = unsafe { libc::localtime_r(&t, &mut tm) };
    if ptr.is_null() {
        return utc;
    }
    utc + tm.tm_gmtoff as i64
}

pub fn local_now() -> i64 {
    to_local(now())
}

pub fn short_path(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

pub(crate) fn gsettings_raw_get(schema: &str, key: &str) -> Option<String> {
    let out = Command::new("gsettings").args(["get", schema, key]).stderr(Stdio::null()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub(crate) fn gsettings_get(schema: &str, key: &str) -> Option<String> {
    let s = gsettings_raw_get(schema, key)?;
    Some(s.trim_matches('\'').to_string())
}

pub fn system_lang() -> &'static str {
    let raw = std::env::var("LC_ALL")
        .or_else(|_| std::env::var("LC_MESSAGES"))
        .or_else(|_| std::env::var("LANG"))
        .unwrap_or_default();
    let tag = raw.split(['.', '@']).next().unwrap_or("");
    smooth_core::i18n::detect(tag)
}

/// Whether the system's numeric locale uses a comma as the decimal mark.
pub fn decimal_comma() -> bool {
    let raw = std::env::var("LC_ALL")
        .or_else(|_| std::env::var("LC_NUMERIC"))
        .or_else(|_| std::env::var("LANG"))
        .unwrap_or_default();
    let tag = raw.split(['.', '@']).next().unwrap_or("").to_ascii_lowercase();
    let lang = tag.split(['_', '-']).next().unwrap_or("");
    matches!(
        lang,
        "pt" | "pl" | "de" | "es" | "fr" | "it" | "cs" | "hu" | "ru" | "tr" | "vi"
            | "nl" | "sv" | "nb" | "nn" | "no" | "da" | "fi" | "ro" | "uk" | "bg"
            | "hr" | "sr" | "sk" | "sl" | "el" | "id" | "ca" | "eu" | "gl"
    )
}

pub fn thousand_points() -> bool {
    decimal_comma()
}

pub fn zero_digit(_language: &str) -> Option<char> {
    None
}

/// First day of the week for the current locale: `0` = Monday, `6` = Sunday.
pub fn first_day() -> usize {
    let raw = std::env::var("LC_TIME")
        .or_else(|_| std::env::var("LC_ALL"))
        .or_else(|_| std::env::var("LANG"))
        .unwrap_or_default()
        .to_ascii_lowercase();
    if raw.starts_with("en_us") || raw.starts_with("en_ca") || raw.starts_with("ja_") || raw.starts_with("ko_") || raw.starts_with("pt_br") {
        6
    } else {
        0
    }
}

pub fn short_date(d: smooth_core::date::Date) -> String {
    let raw = std::env::var("LC_TIME")
        .or_else(|_| std::env::var("LC_ALL"))
        .or_else(|_| std::env::var("LANG"))
        .unwrap_or_default()
        .to_ascii_lowercase();
    if raw.starts_with("en_us") {
        format!("{}/{}/{}", d.m, d.d, d.y)
    } else if raw.starts_with("ja_") || raw.starts_with("zh_") || raw.starts_with("ko_") {
        format!("{}/{:02}/{:02}", d.y, d.m, d.d)
    } else {
        format!("{:02}/{:02}/{}", d.d, d.m, d.y)
    }
}

fn map_xkb_source(kind: &str, id: &str) -> Option<&'static str> {
    let base = id.split('+').next().unwrap_or(id).to_ascii_lowercase();
    if kind == "ibus" {
        return match base.as_str() {
            s if s.contains("pinyin") || s.contains("rime") || s.contains("wubi") => Some("zh-CN"),
            s if s.contains("chewing") || s.contains("bopomofo") || s.contains("cangjie") => Some("zh-TW"),
            s if s.contains("mozc") || s.contains("anthy") || s.contains("kkc") => Some("ja"),
            s if s.contains("hangul") => Some("ko"),
            s if s.contains("bamboo") || s.contains("unikey") => Some("vi"),
            _ => None,
        };
    }
    match base.as_str() {
        "us" | "gb" | "uk" | "ie" | "au" | "nz" => Some("en"),
        "br" | "pt" => Some("pt"),
        "pl" => Some("pl"),
        "de" | "at" | "ch" => Some("de"),
        "es" | "latam" => Some("es"),
        "fr" | "be" | "ca" => Some("fr"),
        "it" => Some("it"),
        "cz" => Some("cs"),
        "hu" => Some("hu"),
        "ru" => Some("ru"),
        "tr" => Some("tr"),
        "vn" => Some("vi"),
        "jp" => Some("ja"),
        "kr" => Some("ko"),
        "cn" => Some("zh-CN"),
        "tw" => Some("zh-TW"),
        _ => None,
    }
}

pub(crate) fn parse_input_sources(raw: &str) -> Vec<String> {
    let mut out = vec![];
    let mut rest = raw;
    while let Some(open) = rest.find('(') {
        rest = &rest[open + 1..];
        let Some(close) = rest.find(')') else { break };
        let tuple = &rest[..close];
        rest = &rest[close + 1..];
        let parts: Vec<&str> = tuple
            .split(',')
            .map(|s| s.trim().trim_matches('\'').trim_matches('"'))
            .collect();
        if parts.len() >= 2 {
            if let Some(code) = map_xkb_source(parts[0], parts[1]) {
                if !out.iter().any(|x| x == code) {
                    out.push(code.to_string());
                }
            }
        }
    }
    out
}

/// Languages for which the user has a keyboard layout or IME installed in GNOME.
pub fn typed_languages() -> Vec<String> {
    gsettings_raw_get("org.gnome.desktop.input-sources", "sources")
        .map(|s| parse_input_sources(&s))
        .unwrap_or_default()
}

pub(crate) fn gsettings_set(schema: &str, key: &str, value: &str) -> bool {
    Command::new("gsettings")
        .args(["set", schema, key, value])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

pub fn win11() -> bool {
    true
}

pub fn build() -> u32 {
    26100
}

pub fn all_dark() -> bool {
    system_look().dark
}

pub fn set_all_dark(dark: bool) {
    let _ = gsettings_set("org.gnome.desktop.interface", "color-scheme", if dark { "prefer-dark" } else { "default" });
}

pub fn contrast() -> Option<smooth_core::color::Contrast> {
    let high = gsettings_get("org.gnome.desktop.a11y.interface", "high-contrast")
        .is_some_and(|v| v == "true");
    if !high {
        return None;
    }
    use smooth_core::color::rgb;
    if system_look().dark {
        Some(smooth_core::color::Contrast {
            window: rgb(0x000000),
            text: rgb(0xffffff),
            highlight: rgb(0x8ee3f0),
            highlight_text: rgb(0x000000),
            link: rgb(0x75e9fc),
        })
    } else {
        Some(smooth_core::color::Contrast {
            window: rgb(0xffffff),
            text: rgb(0x000000),
            highlight: rgb(0x1c5e75),
            highlight_text: rgb(0xffffff),
            link: rgb(0x003c75),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemLook {
    pub dark: bool,
    pub transparency: bool,
    pub animations: bool,
    pub h24: bool,
    pub language: &'static str,
    pub accent: Option<u32>,
}

pub(crate) fn parse_interface_look(text: &str) -> (String, String, bool, bool, Option<u32>) {
    let mut scheme = String::new();
    let mut gtk = String::new();
    let mut animations = true;
    let mut h24 = true;
    let mut accent = None;
    for line in text.lines() {
        let Some(rest) = line.trim().strip_prefix("org.gnome.desktop.interface ") else {
            continue;
        };
        let Some((k, raw)) = rest.split_once(' ') else { continue };
        let val = raw.trim().trim_matches('\'');
        match k {
            "color-scheme" => scheme = val.to_string(),
            "gtk-theme" => gtk = val.to_lowercase(),
            "enable-animations" => animations = val != "false",
            "clock-format" => h24 = !val.contains("12h"),
            "accent-color" => {
                accent = match val {
                    "blue" => Some(0x3584e4),
                    "teal" => Some(0x2190a4),
                    "green" => Some(0x3a944a),
                    "yellow" => Some(0xc88800),
                    "orange" => Some(0xed5b00),
                    "red" => Some(0xe62d42),
                    "pink" => Some(0xd56199),
                    "purple" => Some(0x9141ac),
                    "slate" => Some(0x6f8396),
                    _ => None,
                };
            }
            _ => {}
        }
    }
    (scheme, gtk, animations, h24, accent)
}

pub fn system_look() -> SystemLook {
    let language = system_lang();
    if let Ok(out) = Command::new("gsettings")
        .args(["list-recursively", "org.gnome.desktop.interface"])
        .stderr(Stdio::null())
        .output()
    {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            let (scheme, gtk, animations, h24, accent) = parse_interface_look(&text);
            let dark = scheme.contains("dark") || (!scheme.contains("light") && gtk.contains("dark"));
            return SystemLook { dark, transparency: true, animations, h24, language, accent };
        }
    }
    SystemLook { dark: true, transparency: true, animations: true, h24: true, language, accent: None }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    pub id: isize,
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub scale: f32,
    pub primary: bool,
}

fn global_scale() -> f32 {
    *GLOBAL_SCALE.get_or_init(|| {
        if let Some(s) = gsettings_get("org.gnome.desktop.interface", "scaling-factor") {
            if let Some(n) = s.split_whitespace().last().and_then(|v| v.parse::<f32>().ok()) {
                if n >= 1.0 && n <= 4.0 {
                    return n;
                }
            }
        }
        if let Some(s) = gsettings_get("org.gnome.desktop.interface", "text-scaling-factor") {
            if let Ok(n) = s.parse::<f32>() {
                if (0.75..=3.0).contains(&n) {
                    return n;
                }
            }
        }
        1.0
    })
}

pub fn monitors() -> Vec<Monitor> {
    let cache = MON_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(g) = cache.lock() {
        if let Some((at, ref mons)) = *g {
            if at.elapsed() < Duration::from_secs(2) {
                return mons.clone();
            }
        }
    }
    let scale = global_scale();
    let x11_mons = with_x_util(|conn, screen_num, root| {
        let screen = &conn.setup().roots[screen_num];
        let primary = randr::get_output_primary(conn, root).ok()?.reply().ok().map(|r| r.output).unwrap_or(0);
        let res = randr::get_screen_resources_current(conn, root).ok()?.reply().ok()?;
        let mut out = vec![];
        for (idx, &output) in res.outputs.iter().enumerate() {
            let Ok(info) = randr::get_output_info(conn, output, res.config_timestamp).ok()?.reply() else { continue };
            if info.crtc == 0 || info.connection != randr::Connection::CONNECTED {
                continue;
            }
            let Ok(crtc) = randr::get_crtc_info(conn, info.crtc, res.config_timestamp).ok()?.reply() else { continue };
            if crtc.width == 0 || crtc.height == 0 {
                continue;
            }
            let name = String::from_utf8_lossy(&info.name).to_string();
            out.push(Monitor {
                id: (output as isize).max(idx as isize + 1),
                name,
                x: crtc.x as i32,
                y: crtc.y as i32,
                w: crtc.width as i32,
                h: crtc.height as i32,
                scale,
                primary: output == primary,
            });
        }
        if out.is_empty() {
            out.push(Monitor {
                id: 1,
                name: "default".into(),
                x: 0,
                y: 0,
                w: screen.width_in_pixels as i32,
                h: screen.height_in_pixels as i32,
                scale,
                primary: true,
            });
        }
        if !out.iter().any(|m| m.primary) {
            out[0].primary = true;
        }
        out.sort_by_key(|m| (!m.primary, m.x, m.y));
        Some(out)
    });
    let result = x11_mons.unwrap_or_else(|| {
        vec![Monitor { id: 1, name: "headless".into(), x: 0, y: 0, w: 1920, h: 1080, scale: 1.0, primary: true }]
    });
    if let Ok(mut g) = cache.lock() {
        *g = Some((Instant::now(), result.clone()));
    }
    result
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorName {
    pub path: String,
    pub label: String,
}

pub fn monitor_names() -> std::collections::HashMap<String, MonitorName> {
    monitors()
        .into_iter()
        .map(|m| (m.name.clone(), MonitorName { path: m.name.clone(), label: m.name }))
        .collect()
}

/// Active display refresh rate in Hz (from XRandR), clamped to `60..=120` Hz so animations
/// match high-refresh monitors without excessive software CPU usage.
pub fn refresh_hz() -> u32 {
    with_x_util(|conn, _, root| {
        let res = randr::get_screen_resources_current(conn, root).ok()?.reply().ok()?;
        let mut best_hz = 0u32;
        for &output in &res.outputs {
            let Ok(info) = randr::get_output_info(conn, output, res.config_timestamp).ok()?.reply() else { continue };
            if info.crtc == 0 || info.connection != randr::Connection::CONNECTED {
                continue;
            }
            let Ok(crtc) = randr::get_crtc_info(conn, info.crtc, res.config_timestamp).ok()?.reply() else { continue };
            if let Some(mode) = res.modes.iter().find(|m| m.id == crtc.mode) {
                let denom = (mode.htotal as u64) * (mode.vtotal as u64);
                if denom > 0 && mode.dot_clock > 0 {
                    let mut hz = (mode.dot_clock as f64) / (denom as f64);
                    if mode.mode_flags.contains(randr::ModeFlag::INTERLACE) {
                        hz *= 2.0;
                    }
                    if mode.mode_flags.contains(randr::ModeFlag::DOUBLE_SCAN) {
                        hz *= 0.5;
                    }
                    let rounded = hz.round() as u32;
                    if (30..=360).contains(&rounded) {
                        best_hz = best_hz.max(rounded);
                    }
                }
            }
        }
        (best_hz > 0).then_some(best_hz)
    })
    .unwrap_or(60)
    .clamp(60, 120)
}

pub fn cursor() -> (i32, i32) {
    with_x_util(|conn, _, root| {
        let q = xproto::query_pointer(conn, root).ok()?.reply().ok()?;
        Some((q.root_x as i32, q.root_y as i32))
    })
    .unwrap_or((0, 0))
}

pub fn monitor_at(x: i32, y: i32) -> isize {
    let ms = monitors();
    ms.iter()
        .find(|m| x >= m.x && x < m.x + m.w && y >= m.y && y < m.y + m.h)
        .or_else(|| ms.first())
        .map_or(1, |m| m.id)
}

pub fn pressed(k: u16) -> bool {
    let syms: &[u32] = match k {
        0x1B => &[0xff1b],         // Escape
        0x10 => &[0xffe1, 0xffe2], // Shift_L / Shift_R
        0x11 => &[0xffe3, 0xffe4], // Control_L / Control_R
        0x12 => &[0xffe9, 0xffea], // Alt_L / Alt_R
        0x09 => &[0xff09],         // Tab
        0x0D => &[0xff0d, 0xff8d], // Return
        0x20 => &[0x0020],         // Space
        _ => return false,
    };
    with_x_util(|conn, _, _| {
        let min = conn.setup().min_keycode;
        let max = conn.setup().max_keycode;
        let map = xproto::get_keyboard_mapping(conn, min, max - min + 1).ok()?.reply().ok()?;
        let km = xproto::query_keymap(conn).ok()?.reply().ok()?;
        let kpk = map.keysyms_per_keycode as usize;
        if kpk == 0 {
            return Some(false);
        }
        for i in 0..=(max - min) as usize {
            let kc = min + i as u8;
            let down = km.keys[(kc / 8) as usize] & (1 << (kc % 8)) != 0;
            if !down {
                continue;
            }
            for j in 0..kpk {
                if let Some(sym) = map.keysyms.get(i * kpk + j) {
                    if syms.contains(sym) {
                        return Some(true);
                    }
                }
            }
        }
        Some(false)
    })
    .unwrap_or(false)
}

/// Sanitize autostart/launcher env vars so child apps (especially Flatpak/Qt apps like Telegram)
/// do not inherit Smooth's `DESKTOP_AUTOSTART_ID` or `GIO_LAUNCHED_DESKTOP_FILE` and stall on
/// `gnome-session` / portal registration, and detach into their own session via `setsid`.
pub(crate) fn configure_child(cmd: &mut Command, cwd: Option<&Path>) {
    cmd.env_remove("DESKTOP_AUTOSTART_ID")
        .env_remove("DESKTOP_STARTUP_ID")
        .env_remove("GIO_LAUNCHED_DESKTOP_FILE")
        .env_remove("GIO_LAUNCHED_DESKTOP_FILE_PID")
        .env_remove("NOTIFY_SOCKET")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(dir) = cwd.filter(|p| p.is_dir()) {
        cmd.current_dir(dir);
    } else if let Some(home) = home_dir().filter(|p| p.is_dir()) {
        cmd.current_dir(home);
    }
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
}

fn spawn_detached(bin: &str, args: &[&str]) -> bool {
    let mut cmd = Command::new(bin);
    cmd.args(args);
    configure_child(&mut cmd, None);
    cmd.spawn().is_ok()
}

/// Map legacy `ms-settings:*` / `windowsdefender:` / `taskmgr.exe` targets to native Linux desktop apps.
pub fn linux_settings_cmd(target: &str) -> Option<(&'static str, &'static [&'static str])> {
    if target.eq_ignore_ascii_case("taskmgr.exe") {
        return Some(("gnome-system-monitor", &[]));
    }
    if target.starts_with("windowsdefender:") {
        return Some(("gnome-control-center", &["privacy"]));
    }
    let rest = target.strip_prefix("ms-settings:")?;
    let page = rest.split('?').next().unwrap_or(rest);
    Some(match page {
        "" => ("gnome-control-center", &[]),
        "display" => ("gnome-control-center", &["display"]),
        "sound" | "sound-devices" | "apps-volume" => ("gnome-control-center", &["sound"]),
        "bluetooth" => ("gnome-control-center", &["bluetooth"]),
        "network-wifi" | "network-mobilehotspot" | "network-airplanemode" => ("gnome-control-center", &["wifi"]),
        "network" | "network-vpn" => ("gnome-control-center", &["network"]),
        "personalization-background" => ("gnome-control-center", &["background"]),
        "personalization-colors" | "taskbar" => ("zorin-appearance", &[]),
        "appsfeatures" | "appsfeatures-app" | "defaultapps" => ("gnome-control-center", &["applications"]),
        "startupapps" => ("gnome-session-properties", &[]),
        "windowsupdate" => ("update-manager", &[]),
        "powersleep" | "batterysaver" => ("gnome-control-center", &["power"]),
        "storagesense" => ("baobab", &[]),
        "mousetouchpad" => ("gnome-control-center", &["mouse"]),
        "easeofaccess-keyboard" => ("gnome-control-center", &["keyboard"]),
        "easeofaccess" => ("gnome-control-center", &["universal-access"]),
        "regionlanguage" => ("gnome-control-center", &["system", "region"]),
        "dateandtime" => ("gnome-control-center", &["system", "datetime"]),
        "yourinfo" => ("gnome-control-center", &["system", "users"]),
        "about" => ("gnome-control-center", &["system", "about"]),
        "printers" => ("gnome-control-center", &["printers"]),
        "privacy" | "privacy-location" => ("gnome-control-center", &["privacy"]),
        "notifications" | "privacy-notifications" => ("gnome-control-center", &["notifications"]),
        _ => ("gnome-control-center", &[]),
    })
}

pub fn open(target: &str) -> bool {
    if target.is_empty() {
        return false;
    }
    if target.starts_with("ms-screenclip:") {
        crate::keys::mark_snip();
        let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_lowercase();
        if (desktop.contains("gnome") || desktop.contains("zorin")) && crate::keys::press_print() {
            return true;
        }
        return spawn_detached("gnome-screenshot", &["-i"])
            || spawn_detached("flameshot", &["gui"])
            || spawn_detached("spectacle", &[])
            || spawn_detached("xfce4-screenshooter", &[])
            || crate::keys::press_print();
    }
    if target == "ms-settings:nightlight" {
        if let Some(cur) = gsettings_get("org.gnome.settings-daemon.plugins.color", "night-light-enabled") {
            let next = if cur == "true" { "false" } else { "true" };
            if gsettings_set("org.gnome.settings-daemon.plugins.color", "night-light-enabled", next) {
                return true;
            }
        }
        return spawn_detached("gnome-control-center", &["display"]);
    }
    if let Some((bin, args)) = linux_settings_cmd(target) {
        if spawn_detached(bin, args) {
            return true;
        }
        // Clean fallbacks for non-Zorin GNOME desktops.
        return match bin {
            "zorin-appearance" => spawn_detached("gnome-control-center", &["background"]),
            "update-manager" => spawn_detached("gnome-software", &["--mode=updates"]),
            "baobab" => spawn_detached("gnome-disks", &[]),
            "gnome-session-properties" => spawn_detached("gnome-control-center", &["applications"]),
            _ => spawn_detached("gnome-control-center", &[]),
        };
    }
    spawn_detached("xdg-open", &[target])
}

pub fn run_argv(target: &str, args: &[String], envs: &[(String, String)], cwd: Option<&Path>, admin: bool) -> bool {
    if target.is_empty() {
        return false;
    }
    let mut cmd = if admin {
        let mut c = Command::new("pkexec");
        c.arg(target);
        c
    } else {
        Command::new(target)
    };
    cmd.args(args);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    configure_child(&mut cmd, cwd);
    cmd.spawn().is_ok()
}

pub fn run(target: &str, args: &str, admin: bool) -> bool {
    if target.is_empty() {
        return false;
    }
    if target.contains("://") && args.is_empty() && !admin {
        return open(target);
    }
    let argv = if args.is_empty() { vec![] } else { split_args(args) };
    run_argv(target, &argv, &[], None, admin)
}

pub(crate) fn split_args(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut esc = false;
    for ch in s.chars() {
        if esc {
            cur.push(ch);
            esc = false;
        } else if ch == '\\' && quote != Some('\'') {
            esc = true;
        } else if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                cur.push(ch);
            }
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
        } else if ch.is_whitespace() {
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

pub fn edit(path: &str) -> bool {
    open(path)
}

pub fn system(name: &str) -> String {
    match name.to_ascii_lowercase().as_str() {
        "taskmgr.exe" => "gnome-system-monitor".into(),
        "explorer.exe" => files(),
        "control.exe" => "gnome-control-center".into(),
        "cmd.exe" | "powershell.exe" | "wt.exe" => "x-terminal-emulator".into(),
        "notepad.exe" => "gnome-text-editor".into(),
        "calc.exe" => "gnome-calculator".into(),
        _ => name.to_string(),
    }
}

pub fn explorer() -> String {
    files()
}

pub fn files() -> String {
    for bin in ["nautilus", "nemo", "dolphin", "thunar", "pcmanfm"] {
        if Command::new("which").arg(bin).stderr(Stdio::null()).output().is_ok_and(|o| o.status.success()) {
            return bin.to_string();
        }
    }
    "xdg-open".into()
}

pub fn empty_recycle_bin() {
    let _ = spawn_detached("gio", &["trash", "--empty"]);
}

pub fn recycle(files: &[String]) -> bool {
    if files.is_empty() {
        return false;
    }
    let mut args = vec!["trash"];
    for f in files {
        args.push(f.as_str());
    }
    Command::new("gio")
        .args(&args)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

pub fn reveal(path: &str) {
    let p = Path::new(path);
    let uri = format!("file://{}", path);
    let ok = Command::new("dbus-send")
        .args([
            "--session",
            "--dest=org.freedesktop.FileManager1",
            "--type=method_call",
            "/org/freedesktop/FileManager1",
            "org.freedesktop.FileManager1.ShowItems",
            &format!("array:string:{uri}"),
            "string:",
        ])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        if let Some(parent) = p.parent() {
            open(&parent.to_string_lossy());
        } else {
            open(path);
        }
    }
}

pub fn earn_foreground() {}

pub fn thread(name: &str, f: impl FnOnce() + Send + 'static) {
    let r = std::thread::Builder::new().name(name.into()).stack_size(2 * 1024 * 1024).spawn(f);
    if let Err(e) = r {
        eprintln!("cannot start thread {name}: {e}");
    }
}

pub fn process_path(pid: u32) -> Option<String> {
    std::fs::read_link(format!("/proc/{pid}/exe")).ok().map(|p| {
        let s = p.to_string_lossy().into_owned();
        s.strip_suffix(" (deleted)").unwrap_or(&s).to_string()
    })
}

pub fn started(pid: u32) -> Option<SystemTime> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let rparen = stat.rfind(')')?;
    let ticks: u64 = stat[rparen + 2..].split_whitespace().nth(19)?.parse().ok()?;
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) }.max(1) as u64;
    let boot = crate::privacy::boot();
    if boot == 0 {
        return None;
    }
    Some(UNIX_EPOCH + Duration::from_secs(boot + ticks / hz))
}

pub fn ancestry(mut pid: u32) -> Vec<u32> {
    let mut chain = vec![];
    for _ in 0..32 {
        if pid <= 1 || chain.contains(&pid) {
            break;
        }
        chain.push(pid);
        let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else { break };
        let Some(rparen) = stat.rfind(')') else { break };
        let Some(ppid) = stat[rparen + 2..].split_whitespace().nth(1).and_then(|s| s.parse::<u32>().ok()) else { break };
        pid = ppid;
    }
    chain
}

pub fn account_picture() -> Option<String> {
    if let Some(h) = home_dir() {
        let face = h.join(".face");
        if face.is_file() {
            return Some(face.to_string_lossy().into_owned());
        }
    }
    if let Ok(u) = std::env::var("USER") {
        let acc = PathBuf::from(format!("/var/lib/AccountsService/icons/{u}"));
        if acc.is_file() {
            return Some(acc.to_string_lossy().into_owned());
        }
    }
    None
}

pub fn sha256(b: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(b);
    let digest = h.finalize();
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn file_stem(path: &str) -> String {
    let base = path.rsplit(['/', '\\']).next().unwrap_or(path);
    Path::new(base).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

pub fn idle_seconds() -> u32 {
    with_x_util(|conn, _, root| {
        let info = x11rb::protocol::screensaver::query_info(conn, root).ok()?.reply().ok()?;
        Some(info.ms_since_user_input / 1000)
    })
    .unwrap_or(0)
}

pub fn user_name() -> String {
    if let Ok(u) = std::env::var("USER") {
        if let Ok(passwd) = std::fs::read_to_string("/etc/passwd") {
            for line in passwd.lines() {
                let mut parts = line.split(':');
                if parts.next() == Some(u.as_str()) {
                    let gecos = parts.nth(3).unwrap_or("");
                    let name = gecos.split(',').next().unwrap_or("").trim();
                    if !name.is_empty() {
                        return name.to_string();
                    }
                }
            }
        }
        return u;
    }
    String::new()
}

pub mod session {
    use std::process::{Command, Stdio};
    fn spawn(cmd: &str, args: &[&str]) {
        let _ = Command::new(cmd).args(args).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
    }
    pub fn lock() {
        spawn("loginctl", &["lock-session"]);
    }
    pub fn sign_out() {
        spawn("gnome-session-quit", &["--logout", "--no-prompt"]);
    }
    pub fn sleep() {
        spawn("systemctl", &["suspend"]);
    }
    pub fn hibernate() {
        spawn("systemctl", &["hibernate"]);
    }
    pub fn can_hibernate() -> bool {
        std::fs::read_to_string("/sys/power/state").is_ok_and(|s| s.split_whitespace().any(|w| w == "disk"))
    }
    pub fn restart(recovery: bool) {
        if recovery {
            spawn("systemctl", &["reboot", "--firmware-setup"]);
        } else {
            spawn("systemctl", &["reboot"]);
        }
    }
    pub fn shut_down() {
        spawn("systemctl", &["poweroff"]);
    }
}

pub fn give_back() {}

/// Ends the current background thread without unwinding the whole process.
pub fn end_thread() -> ! {
    unsafe { libc::pthread_exit(std::ptr::null_mut()) }
}

/// Exits the process immediately with `code`.
pub fn end_process(code: u32) -> ! {
    std::process::exit(code as i32)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sha256_matches_standard() {
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
    #[test]
    fn split_args_handles_quotes() {
        assert_eq!(split_args("--foo \"bar baz\" 'qux'"), vec!["--foo", "bar baz", "qux"]);
    }
    #[test]
    fn linux_settings_uris_map_to_native_tools() {
        assert_eq!(linux_settings_cmd("ms-settings:display"), Some(("gnome-control-center", &["display"][..])));
        assert_eq!(linux_settings_cmd("ms-settings:sound"), Some(("gnome-control-center", &["sound"][..])));
        assert_eq!(linux_settings_cmd("ms-settings:bluetooth"), Some(("gnome-control-center", &["bluetooth"][..])));
        assert_eq!(linux_settings_cmd("ms-settings:network-wifi"), Some(("gnome-control-center", &["wifi"][..])));
        assert_eq!(linux_settings_cmd("ms-settings:personalization-colors"), Some(("zorin-appearance", &[][..])));
        assert_eq!(linux_settings_cmd("ms-settings:taskbar"), Some(("zorin-appearance", &[][..])));
        assert_eq!(linux_settings_cmd("ms-settings:windowsupdate"), Some(("update-manager", &[][..])));
        assert_eq!(linux_settings_cmd("ms-settings:storagesense"), Some(("baobab", &[][..])));
        assert_eq!(linux_settings_cmd("taskmgr.exe"), Some(("gnome-system-monitor", &[][..])));
        assert_eq!(linux_settings_cmd("windowsdefender:"), Some(("gnome-control-center", &["privacy"][..])));
        assert_eq!(linux_settings_cmd("https://example.com"), None);
    }
    #[test]
    fn parses_gnome_input_sources() {
        assert_eq!(
            parse_input_sources("[('xkb', 'br'), ('xkb', 'us+intl'), ('ibus', 'mozc-jp')]"),
            vec!["pt", "en", "ja"]
        );
        assert!(parse_input_sources("@a(ss) []").is_empty());
    }
    #[test]
    fn parses_interface_look_in_one_shot() {
        let dump = "\
org.gnome.desktop.interface color-scheme 'prefer-dark'
org.gnome.desktop.interface gtk-theme 'ZorinBlue-Dark'
org.gnome.desktop.interface enable-animations true
org.gnome.desktop.interface clock-format '24h'
org.gnome.desktop.interface accent-color 'blue'
";
        let (scheme, gtk, anim, h24, accent) = parse_interface_look(dump);
        assert_eq!(scheme, "prefer-dark");
        assert_eq!(gtk, "zorinblue-dark");
        assert!(anim);
        assert!(h24);
        assert_eq!(accent, Some(0x3584e4));
    }
}
