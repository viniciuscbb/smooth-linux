//! Keyboard layouts on Linux (GNOME `input-sources` + XKB `setxkbmap`/X11): list, detect current,
//! and switch between configured layouts.
use crate::Post;
use smooth_core::keyboard::{label, next, Layout};
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::Duration;
use x11rb::connection::Connection;
use x11rb::protocol::xkb::{self, MapPart};
use x11rb::rust_connection::RustConnection;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    pub window: isize,
    pub layouts: Vec<Layout>,
    /// Currently active layout id (0-based XKB group index).
    pub id: isize,
    /// Optional input method mode indicator (e.g. CJK IME).
    pub sign: Option<&'static str>,
    pub refused: bool,
}

impl Now {
    pub fn layout(&self) -> Option<&Layout> {
        self.layouts.iter().find(|l| l.id == self.id)
    }
}

fn layout_name(code: &str) -> (String, String, String) {
    let base = code.split('+').next().unwrap_or(code);
    let variant = code.split_once('+').map(|(_, v)| v).unwrap_or("");
    let (lang, region, name) = match base {
        "br" => ("pt", "BR", "Português (Brasil)"),
        "pt" => ("pt", "PT", "Português"),
        "us" => ("en", "US", "English (US)"),
        "gb" | "uk" => ("en", "GB", "English (UK)"),
        "es" => ("es", "ES", "Español"),
        "latam" => ("es", "419", "Español (Latinoamérica)"),
        "fr" => ("fr", "FR", "Français"),
        "de" => ("de", "DE", "Deutsch"),
        "it" => ("it", "IT", "Italiano"),
        "pl" => ("pl", "PL", "Polski"),
        "ru" => ("ru", "RU", "Русский"),
        "ua" => ("uk", "UA", "Українська"),
        "jp" => ("ja", "JP", "日本語"),
        "kr" => ("ko", "KR", "한국어"),
        "cn" => ("zh", "CN", "中文"),
        "tr" => ("tr", "TR", "Türkçe"),
        "ar" | "ara" => ("ar", "SA", "العربية"),
        "ir" => ("fa", "IR", "فارسی"),
        "il" => ("he", "IL", "עברית"),
        "gr" => ("el", "GR", "Ελληνικά"),
        "cz" => ("cs", "CZ", "Čeština"),
        "hu" => ("hu", "HU", "Magyar"),
        "nl" => ("nl", "NL", "Nederlands"),
        "se" => ("sv", "SE", "Svenska"),
        "no" => ("nb", "NO", "Norsk"),
        "dk" => ("da", "DK", "Dansk"),
        "fi" => ("fi", "FI", "Suomi"),
        "vn" => ("vi", "VN", "Tiếng Việt"),
        "th" => ("th", "TH", "ไทย"),
        "in" => ("hi", "IN", "हिन्दी"),
        other => (other, "", other),
    };
    let full = if variant.is_empty() {
        name.to_string()
    } else {
        format!("{name} ({variant})")
    };
    (lang.to_string(), region.to_string(), full)
}

fn gnome_sources() -> Vec<String> {
    let Ok(out) = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.input-sources", "sources"])
        .stderr(Stdio::null())
        .output()
    else {
        return vec![];
    };
    if !out.status.success() {
        return vec![];
    }
    let s = String::from_utf8_lossy(&out.stdout);
    // Format: [('xkb', 'br'), ('xkb', 'us'), ('ibus', 'anthy')]
    let mut res = vec![];
    let mut rest = s.as_ref();
    while let Some(start) = rest.find('(') {
        let after = &rest[start + 1..];
        let Some(end) = after.find(')') else { break };
        let tuple = &after[..end];
        let parts: Vec<&str> = tuple
            .split(',')
            .map(|p| p.trim().trim_matches('\'').trim_matches('"'))
            .collect();
        if parts.len() >= 2 && !parts[1].is_empty() {
            res.push(parts[1].to_string());
        }
        rest = &after[end + 1..];
    }
    res
}

fn xkb_sources() -> Vec<String> {
    let Ok(out) = Command::new("setxkbmap").arg("-query").stderr(Stdio::null()).output() else {
        return vec![];
    };
    if !out.status.success() {
        return vec![];
    }
    let txt = String::from_utf8_lossy(&out.stdout);
    let mut layouts = vec![];
    let mut variants = vec![];
    for line in txt.lines() {
        if let Some(v) = line.strip_prefix("layout:") {
            layouts = v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        } else if let Some(v) = line.strip_prefix("variant:") {
            variants = v.split(',').map(|s| s.trim().to_string()).collect();
        }
    }
    layouts
        .into_iter()
        .enumerate()
        .map(|(i, l)| match variants.get(i).filter(|v| !v.is_empty()) {
            Some(v) => format!("{l}+{v}"),
            None => l,
        })
        .collect()
}

fn configured_layouts() -> Vec<Layout> {
    let mut codes = gnome_sources();
    if codes.is_empty() {
        codes = xkb_sources();
    }
    if codes.is_empty() {
        codes.push("us".into());
    }
    let mut all: Vec<Layout> = codes
        .iter()
        .enumerate()
        .map(|(i, code)| {
            let (language, region, name) = layout_name(code);
            Layout { id: i as isize, short: String::new(), name, language, region }
        })
        .collect();
    label(&mut all);
    all
}

fn current_group() -> isize {
    if std::env::var_os("DISPLAY").is_none() {
        return 0;
    }
    let Ok((conn, _)) = RustConnection::connect(None) else { return 0 };
    if xkb::use_extension(&conn, 1, 0).ok().and_then(|c| c.reply().ok()).is_none() {
        return 0;
    }
    xkb::get_state(&conn, xkb::ID::USE_CORE_KBD.into())
        .ok()
        .and_then(|c| c.reply().ok())
        .map_or(0, |st| u8::from(st.group) as isize)
}

fn switch_group(id: isize) -> bool {
    if std::env::var_os("DISPLAY").is_none() {
        return false;
    }
    let Ok((conn, _)) = RustConnection::connect(None) else { return false };
    if xkb::use_extension(&conn, 1, 0).ok().and_then(|c| c.reply().ok()).is_none() {
        return false;
    }
    let group = (id.clamp(0, 3) as u8).into();
    let ok = xkb::latch_lock_state(
        &conn,
        xkb::ID::USE_CORE_KBD.into(),
        x11rb::protocol::xproto::ModMask::from(0u8),
        x11rb::protocol::xproto::ModMask::from(0u8),
        true,
        group,
        x11rb::protocol::xproto::ModMask::from(0u8),
        false,
        0,
    )
    .is_ok()
        && conn.flush().is_ok();
    let _ = MapPart::KEY_SYMS; // keep xkb MapPart available if needed
    ok
}

pub fn ids() -> Vec<isize> {
    let n = gnome_sources().len().max(xkb_sources().len()).max(1);
    (0..n as isize).collect()
}

pub enum Ask {
    Look(isize),
    Choose(isize, isize),
    Next(isize, i32),
}

pub fn start(post: Post<Now>) -> Sender<Ask> {
    const LOOKS: [u64; 2] = [60, 240];
    let (tx, rx) = channel();
    crate::util::thread("keyboard", move || {
        let mut now = Now {
            window: 0,
            layouts: configured_layouts(),
            id: current_group(),
            sign: None,
            refused: false,
        };
        post(now.clone());
        let (mut window, mut looks) = (0, LOOKS.len());
        loop {
            let ask = match LOOKS.get(looks) {
                Some(ms) => rx.recv_timeout(Duration::from_millis(*ms)),
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            let mut new = now.clone();
            match ask {
                Err(RecvTimeoutError::Disconnected) => return,
                Ok(ask) => {
                    let (h, to) = match ask {
                        Ask::Look(h) => (h, None),
                        Ask::Choose(h, id) => (h, Some(id)),
                        Ask::Next(h, by) => {
                            let all: Vec<isize> = new.layouts.iter().map(|l| l.id).collect();
                            (h, next(&all, current_group(), by))
                        }
                    };
                    (window, looks) = (h, 0);
                    if let Some(id) = to {
                        new.refused = !switch_group(id);
                        if !new.refused {
                            new.id = id;
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {
                    looks += 1;
                    new.refused = false;
                    let layouts = configured_layouts();
                    let cur = current_group();
                    let id = if layouts.iter().any(|l| l.id == cur) { cur } else { layouts.first().map_or(0, |l| l.id) };
                    new.window = window;
                    new.layouts = layouts;
                    new.id = id;
                }
            }
            if new != now {
                now = new;
                post(now.clone());
            }
        }
    });
    tx
}
