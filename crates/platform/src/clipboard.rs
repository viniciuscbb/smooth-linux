//! X11 CLIPBOARD reading, ownership lookup, privacy filtering, and writing (text, file URIs, PNG images).
use crate::image::{self, Pixels};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _};
use x11rb::rust_connection::RustConnection;

#[derive(Clone, Debug)]
pub enum Clip {
    Text(String),
    Files(Vec<String>),
    Image(Pixels),
    Png(Vec<u8>),
}

static CLIP_X: OnceLock<Mutex<Option<(RustConnection, u32, u32)>>> = OnceLock::new();

fn with_clip_x<T>(mut f: impl FnMut(&RustConnection, u32, u32) -> Option<T>) -> Option<T> {
    if std::env::var_os("DISPLAY").is_none() {
        return None;
    }
    let mutex = CLIP_X.get_or_init(|| Mutex::new(None));
    let mut guard = mutex.lock().ok()?;
    for attempt in 0..2 {
        if guard.is_none() {
            let (conn, _) = RustConnection::connect(None).ok()?;
            let clip = conn.intern_atom(false, b"CLIPBOARD").ok()?.reply().ok()?.atom;
            let pid = conn.intern_atom(false, b"_NET_WM_PID").ok()?.reply().ok()?.atom;
            *guard = Some((conn, clip, pid));
        }
        if let Some((conn, clip, pid)) = guard.as_ref() {
            if let Some(v) = f(conn, *clip, *pid) {
                return Some(v);
            }
        }
        if attempt == 0 {
            *guard = None;
        }
    }
    None
}

pub fn owner() -> isize {
    with_clip_x(|conn, clip, _| {
        let r = conn.get_selection_owner(clip).ok()?.reply().ok()?;
        Some(r.owner as isize)
    })
    .unwrap_or(0)
}

pub fn owner_program() -> Option<String> {
    with_clip_x(|conn, clip, pid_atom| {
        let win = conn.get_selection_owner(clip).ok()?.reply().ok()?.owner;
        if win == 0 {
            return None;
        }
        let prop = conn.get_property(false, win, pid_atom, AtomEnum::CARDINAL, 0, 1).ok()?.reply().ok()?;
        let pid = prop.value32()?.next()?;
        crate::util::process_path(pid)
    })
}

pub fn watch(_h: isize) {}

fn is_password_manager(exe: &str) -> bool {
    let low = exe.rsplit('/').next().unwrap_or(exe).to_ascii_lowercase();
    ["keepassxc", "keepass", "bitwarden", "1password", "enpass", "seahorse"].iter().any(|p| low.contains(p))
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(b) = u8::from_str_radix(hex, 16) {
                    out.push(b);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn cmd_out(bin: &str, args: &[&str]) -> Option<Vec<u8>> {
    let out = Command::new(bin).args(args).stderr(Stdio::null()).output().ok()?;
    (out.status.success() && !out.stdout.is_empty()).then_some(out.stdout)
}

pub fn read(_owner: isize) -> Option<Clip> {
    read_changed(0, &mut 0)
}

pub fn read_text(_owner: isize) -> Option<String> {
    cmd_out("xclip", &["-selection", "clipboard", "-o"]).map(|b| String::from_utf8_lossy(&b).into_owned())
}

pub fn reader() -> isize {
    0
}

pub fn write_secret(owner: isize, t: &str) -> bool {
    write(owner, &Clip::Text(t.to_string()))
}

pub fn read_changed(_owner: isize, last: &mut u32) -> Option<Clip> {
    if owner_program().as_deref().is_some_and(is_password_manager) {
        return None;
    }
    // Prefer xclip if present, otherwise empty cleanly
    let targets = cmd_out("xclip", &["-selection", "clipboard", "-t", "TARGETS", "-o"])
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    if targets.is_empty() || targets.contains("x-kde-passwordManagerHint") {
        return None;
    }
    let hash = crate::util::sha256(targets.as_bytes());
    let sig = u32::from_le_bytes(hash.as_bytes()[..4].try_into().unwrap_or([0; 4]));
    if targets.contains("image/png") {
        if let Some(png) = cmd_out("xclip", &["-selection", "clipboard", "-t", "image/png", "-o"]) {
            let h = u32::from_le_bytes(crate::util::sha256(&png).as_bytes()[..4].try_into().unwrap_or([0; 4]));
            if h == *last {
                return None;
            }
            *last = h;
            return Some(Clip::Png(png));
        }
    }
    if targets.contains("text/uri-list") {
        if let Some(raw) = cmd_out("xclip", &["-selection", "clipboard", "-t", "text/uri-list", "-o"]) {
            let s = String::from_utf8_lossy(&raw);
            let files: Vec<String> = s
                .lines()
                .filter_map(|l| l.trim().strip_prefix("file://"))
                .map(percent_decode)
                .collect();
            if !files.is_empty() {
                let h = u32::from_le_bytes(crate::util::sha256(s.as_bytes()).as_bytes()[..4].try_into().unwrap_or([0; 4]));
                if h == *last {
                    return None;
                }
                *last = h;
                return Some(Clip::Files(files));
            }
        }
    }
    if let Some(raw) = cmd_out("xclip", &["-selection", "clipboard", "-o"]) {
        let text = String::from_utf8_lossy(&raw).into_owned();
        if text.is_empty() {
            return None;
        }
        let h = u32::from_le_bytes(crate::util::sha256(text.as_bytes()).as_bytes()[..4].try_into().unwrap_or([0; 4])) ^ sig;
        if h == *last {
            return None;
        }
        *last = h;
        return Some(Clip::Text(text));
    }
    None
}

pub fn write(_owner: isize, c: &Clip) -> bool {
    use std::io::Write;
    let spawn_pipe = |mime: &str, bytes: &[u8]| -> bool {
        let Ok(mut child) = Command::new("xclip")
            .args(["-selection", "clipboard", "-t", mime, "-i"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            return false;
        };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(bytes);
        }
        child.wait().is_ok_and(|s| s.success())
    };
    match c {
        Clip::Text(t) => spawn_pipe("UTF8_STRING", t.as_bytes()),
        Clip::Files(f) => {
            let body = f.iter().map(|p| format!("file://{p}")).collect::<Vec<_>>().join("\n");
            spawn_pipe("text/uri-list", body.as_bytes())
        }
        Clip::Png(b) => spawn_pipe("image/png", b),
        Clip::Image(p) => {
            let tmp = std::env::temp_dir().join("smooth_clip.png");
            if image::save_png(&tmp, p).is_ok() {
                if let Ok(b) = std::fs::read(&tmp) {
                    let _ = std::fs::remove_file(&tmp);
                    return spawn_pipe("image/png", &b);
                }
            }
            false
        }
    }
}
