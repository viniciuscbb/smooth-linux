//! Common Linux helpers: data directory, time, GNOME look, X11 RandR monitors, launching, SHA-256, session.
use sha2::{Digest, Sha256};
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

pub(crate) fn gsettings_get(schema: &str, key: &str) -> Option<String> {
    let out = Command::new("gsettings").args(["get", schema, key]).stderr(Stdio::null()).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    Some(s.trim_matches('\'').to_string())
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
    false
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemLook {
    pub dark: bool,
    pub transparency: bool,
    pub animations: bool,
    pub h24: bool,
    pub polish: bool,
    pub accent: Option<u32>,
}

pub fn system_look() -> SystemLook {
    let scheme = gsettings_get("org.gnome.desktop.interface", "color-scheme").unwrap_or_default();
    let gtk = gsettings_get("org.gnome.desktop.interface", "gtk-theme").unwrap_or_default().to_lowercase();
    let dark = scheme.contains("dark") || (!scheme.contains("light") && gtk.contains("dark"));
    let animations = gsettings_get("org.gnome.desktop.interface", "enable-animations").is_none_or(|v| v != "false");
    let clock = gsettings_get("org.gnome.desktop.interface", "clock-format").unwrap_or_default();
    let h24 = !clock.contains("12h");
    let lang = std::env::var("LC_ALL").or_else(|_| std::env::var("LANG")).unwrap_or_default().to_lowercase();
    let polish = lang.starts_with("pl");
    let accent = gsettings_get("org.gnome.desktop.interface", "accent-color").and_then(|s| match s.as_str() {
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
    });
    SystemLook { dark, transparency: true, animations, h24, polish, accent }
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

pub fn pressed(_k: u16) -> bool {
    false
}

pub fn open(target: &str) -> bool {
    if target.is_empty() {
        return false;
    }
    Command::new("xdg-open")
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .is_ok()
}

pub fn run(target: &str, args: &str, admin: bool) -> bool {
    if target.is_empty() {
        return false;
    }
    if target.contains("://") && args.is_empty() && !admin {
        return open(target);
    }
    let mut cmd = if admin {
        let mut c = Command::new("pkexec");
        c.arg(target);
        c
    } else {
        Command::new(target)
    };
    if !args.is_empty() {
        cmd.args(split_args(args));
    }
    if let Some(dir) = Path::new(target).parent().filter(|p| p.is_dir()) {
        cmd.current_dir(dir);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().is_ok()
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

pub fn sha256(b: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(b);
    let digest = h.finalize();
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

pub fn file_stem(path: &str) -> String {
    Path::new(path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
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
    pub fn restart() {
        spawn("systemctl", &["reboot"]);
    }
    pub fn shut_down() {
        spawn("systemctl", &["poweroff"]);
    }
}

pub fn give_back() {}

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
}
