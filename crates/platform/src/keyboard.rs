//! Keyboard layouts on Linux (GNOME `input-sources` + `/etc/default/keyboard` + XKB/X11):
//! list, detect current, and switch between configured layouts.
use crate::Post;
use smooth_core::keyboard::{label, next, Layout};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use x11rb::connection::Connection;
use x11rb::protocol::xkb::{self, MapPart};
use x11rb::rust_connection::RustConnection;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Now {
    pub window: isize,
    pub layouts: Vec<Layout>,
    /// Currently active layout id (non-zero, upper 16 bits = 1-based index, low bits = IME flag).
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

#[derive(Clone, Debug, PartialEq, Eq)]
struct Source {
    kind: String,
    code: String,
}

impl Source {
    fn new(kind: impl Into<String>, code: impl Into<String>) -> Self {
        Self { kind: kind.into(), code: code.into() }
    }
    fn xkb(code: impl Into<String>) -> Self {
        Self::new("xkb", code)
    }
}

/// Non-zero layout id that encodes the 0-based group index in the upper 16 bits and
/// Windows-compatible low language bits only for CJK IBus IMEs (so `writes_two_ways`
/// never collides with group index 4 and `was.id != 0` always holds for group 0).
fn layout_id(index: usize, src: &Source) -> isize {
    let ime_lang: isize = if src.kind == "ibus" {
        let low = src.code.to_ascii_lowercase();
        if low.contains("pinyin")
            || low.contains("rime")
            || low.contains("wubi")
            || low.contains("chewing")
            || low.contains("bopomofo")
            || low.contains("cangjie")
        {
            0x04
        } else if low.contains("mozc") || low.contains("anthy") || low.contains("kkc") {
            0x11
        } else if low.contains("hangul") {
            0x12
        } else {
            0
        }
    } else {
        0
    };
    (((index as isize) + 1) << 16) | ime_lang
}

fn group_of(id: isize) -> usize {
    ((id >> 16) - 1).max(0) as usize
}

fn layout_name(kind: &str, code: &str) -> (String, String, String) {
    if kind == "ibus" {
        let low = code.to_ascii_lowercase();
        if low.contains("pinyin") || low.contains("rime") || low.contains("wubi") {
            return ("zh".into(), "CN".into(), "中文".into());
        }
        if low.contains("chewing") || low.contains("bopomofo") || low.contains("cangjie") {
            return ("zh".into(), "TW".into(), "中文 (繁體)".into());
        }
        if low.contains("mozc") || low.contains("anthy") || low.contains("kkc") {
            return ("ja".into(), "JP".into(), "日本語".into());
        }
        if low.contains("hangul") {
            return ("ko".into(), "KR".into(), "한국어".into());
        }
        if low.contains("bamboo") || low.contains("unikey") {
            return ("vi".into(), "VN".into(), "Tiếng Việt".into());
        }
    }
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

fn parse_gnome_tuples(s: &str) -> Vec<Source> {
    // Format: [('xkb', 'br'), ('xkb', 'us'), ('ibus', 'anthy')] or @a(ss) []
    let mut res = vec![];
    let mut rest = s;
    while let Some(start) = rest.find('(') {
        let after = &rest[start + 1..];
        let Some(end) = after.find(')') else { break };
        let tuple = &after[..end];
        let parts: Vec<&str> = tuple
            .split(',')
            .map(|p| p.trim().trim_matches('\'').trim_matches('"'))
            .collect();
        if parts.len() >= 2 && !parts[0].is_empty() && !parts[1].is_empty() {
            res.push(Source::new(parts[0], parts[1]));
        }
        rest = &after[end + 1..];
    }
    res
}

fn gnome_key(key: &str) -> Option<Vec<Source>> {
    let out = Command::new("gsettings")
        .args(["get", "org.gnome.desktop.input-sources", key])
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    Some(parse_gnome_tuples(&String::from_utf8_lossy(&out.stdout)))
}

fn gnome_sources() -> Option<Vec<Source>> {
    gnome_key("sources")
}

fn parse_etc_keyboard(txt: &str) -> Vec<Source> {
    let mut layouts = vec![];
    let mut variants = vec![];
    for raw in txt.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(v) = line.strip_prefix("XKBLAYOUT=") {
            let v = v.trim().trim_matches('"').trim_matches('\'');
            layouts = v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        } else if let Some(v) = line.strip_prefix("XKBVARIANT=") {
            let v = v.trim().trim_matches('"').trim_matches('\'');
            variants = v.split(',').map(|s| s.trim().to_string()).collect();
        }
    }
    layouts
        .into_iter()
        .enumerate()
        .map(|(i, l)| match variants.get(i).filter(|v| !v.is_empty()) {
            Some(v) => Source::xkb(format!("{l}+{v}")),
            None => Source::xkb(l),
        })
        .collect()
}

fn etc_keyboard_sources() -> Vec<Source> {
    std::fs::read_to_string("/etc/default/keyboard")
        .map(|txt| parse_etc_keyboard(&txt))
        .unwrap_or_default()
}

fn parse_xkb_query(txt: &str) -> Vec<Source> {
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
            Some(v) => Source::xkb(format!("{l}+{v}")),
            None => Source::xkb(l),
        })
        .collect()
}

fn xkb_sources() -> Vec<Source> {
    let Ok(out) = Command::new("setxkbmap").arg("-query").stderr(Stdio::null()).output() else {
        return vec![];
    };
    if !out.status.success() {
        return vec![];
    }
    parse_xkb_query(&String::from_utf8_lossy(&out.stdout))
}

/// Resolves the user's actual configured layouts without picking up Mutter's synthetic `,us`
/// XKB fallback group that GNOME always loads alongside a single non-US layout.
fn resolve_sources(gnome: Option<Vec<Source>>, etc_kbd: impl FnOnce() -> Vec<Source>, xkb: impl FnOnce() -> Vec<Source>) -> Vec<Source> {
    let mut codes = match gnome {
        Some(v) if !v.is_empty() => v,
        Some(_) => {
            // GNOME `sources = []` means the single OS default layout from `/etc/default/keyboard`,
            // NOT Mutter's synthetic `br,us` XKB fallback pair.
            let sys = etc_kbd();
            if !sys.is_empty() { sys } else { xkb() }
        }
        None => {
            let cur = xkb();
            if !cur.is_empty() { cur } else { etc_kbd() }
        }
    };
    if codes.is_empty() {
        codes.push(Source::xkb("us"));
    }
    codes
}

fn dconf_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| crate::util::home_dir().map(|h| h.join(".config")))?;
    Some(base.join("dconf/user"))
}

fn file_mtime(path: Option<&std::path::Path>) -> Option<SystemTime> {
    path?.metadata().ok()?.modified().ok()
}

struct CachedSources {
    dconf_mtime: Option<SystemTime>,
    etc_mtime: Option<SystemTime>,
    at: Instant,
    sources: Vec<Source>,
}

static SOURCES_CACHE: OnceLock<Mutex<Option<CachedSources>>> = OnceLock::new();

fn configured_sources() -> Vec<Source> {
    let dconf = dconf_path();
    let dconf_mtime = file_mtime(dconf.as_deref());
    let etc_mtime = file_mtime(Some(std::path::Path::new("/etc/default/keyboard")));
    let cache = SOURCES_CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock() {
        if let Some(c) = guard.as_ref() {
            // On GNOME, any layout change writes `~/.config/dconf/user`, so unchanged mtimes
            // allow returning immediately with zero subprocess spawns. When neither file is
            // observable, refresh at most every 3 seconds.
            let dconf_watched = dconf_mtime.is_some();
            let same = c.dconf_mtime == dconf_mtime && c.etc_mtime == etc_mtime;
            if same && (dconf_watched || c.at.elapsed() < Duration::from_secs(3)) {
                return c.sources.clone();
            }
        }
    }
    let sources = resolve_sources(gnome_sources(), etc_keyboard_sources, xkb_sources);
    if let Ok(mut guard) = cache.lock() {
        *guard = Some(CachedSources { dconf_mtime, etc_mtime, at: Instant::now(), sources: sources.clone() });
    }
    sources
}

fn build_layouts(sources: &[Source]) -> Vec<Layout> {
    let mut all: Vec<Layout> = sources
        .iter()
        .enumerate()
        .map(|(i, src)| {
            let (language, region, name) = layout_name(&src.kind, &src.code);
            Layout { id: layout_id(i, src), short: String::new(), name, language, region }
        })
        .collect();
    label(&mut all);
    all
}

fn configured_layouts() -> (Vec<Source>, Vec<Layout>) {
    let sources = configured_sources();
    let layouts = build_layouts(&sources);
    (sources, layouts)
}

fn current_xkb_group() -> usize {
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
        .map_or(0, |st| u8::from(st.group) as usize)
}

fn current_index(sources: &[Source]) -> usize {
    if sources.len() <= 1 {
        return 0;
    }
    let group = current_xkb_group();
    if group > 0 && group < sources.len() {
        return group;
    }
    // On GNOME/Mutter X11, Super+Space reorders the active layout to XKB group 0 and writes
    // the active source at index 0 of `mru-sources`. Only map group 0 through `mru-sources`
    // when XKB's active group-0 layout actually matches `mru-sources[0]`.
    if let Some(mru) = gnome_key("mru-sources") {
        if let Some(first) = mru.first() {
            let xkb_first = xkb_sources().into_iter().next();
            let matches_xkb = first.kind != "xkb" || xkb_first.as_ref() == Some(first);
            if matches_xkb {
                if let Some(idx) = sources.iter().position(|s| s == first) {
                    return idx;
                }
            }
        }
    }
    0
}

fn current_layout_id(sources: &[Source], layouts: &[Layout]) -> isize {
    let idx = current_index(sources);
    layouts.get(idx).or_else(|| layouts.first()).map_or(0, |l| l.id)
}

fn switch_group(id: isize) -> bool {
    if std::env::var_os("DISPLAY").is_none() {
        return false;
    }
    let Ok((conn, _)) = RustConnection::connect(None) else { return false };
    if xkb::use_extension(&conn, 1, 0).ok().and_then(|c| c.reply().ok()).is_none() {
        return false;
    }
    let group = (group_of(id).min(3) as u8).into();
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
    configured_sources()
        .iter()
        .enumerate()
        .map(|(i, src)| layout_id(i, src))
        .collect()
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
        let (sources, layouts) = configured_layouts();
        let id = current_layout_id(&sources, &layouts);
        let mut now = Now {
            window: 0,
            layouts,
            id,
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
                            (h, next(&all, new.id, by))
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
                    let (sources, layouts) = configured_layouts();
                    let id = current_layout_id(&sources, &layouts);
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

#[cfg(test)]
mod tests {
    use super::*;
    use smooth_core::config::Config;

    #[test]
    fn single_gnome_layout_ignores_mutter_us_fallback() {
        let sources = resolve_sources(
            Some(vec![Source::xkb("br")]),
            || vec![Source::xkb("br")],
            || vec![Source::xkb("br"), Source::xkb("us")],
        );
        assert_eq!(sources, vec![Source::xkb("br")]);
        let ids: Vec<_> = sources.iter().enumerate().map(|(i, s)| layout_id(i, s)).collect();
        assert_eq!(ids.len(), 1);
        assert_ne!(ids[0], 0);
        assert!(!Config::default().status.names_keyboard(&ids));
    }

    #[test]
    fn empty_gnome_sources_uses_etc_default_keyboard_not_xkb_fallback() {
        let etc = parse_etc_keyboard("XKBMODEL=\"pc105\"\nXKBLAYOUT=\"br\"\nXKBVARIANT=\"\"\n");
        let sources = resolve_sources(
            Some(vec![]),
            || etc.clone(),
            || vec![Source::xkb("br"), Source::xkb("us")],
        );
        assert_eq!(sources, vec![Source::xkb("br")]);
        let ids: Vec<_> = sources.iter().enumerate().map(|(i, s)| layout_id(i, s)).collect();
        assert!(!Config::default().status.names_keyboard(&ids));
    }

    #[test]
    fn multiple_layouts_show_automatically_in_auto_mode() {
        let sources = resolve_sources(
            Some(vec![Source::xkb("br"), Source::xkb("us"), Source::xkb("es")]),
            || vec![Source::xkb("br")],
            || vec![Source::xkb("br"), Source::xkb("us")],
        );
        let ids: Vec<_> = sources.iter().enumerate().map(|(i, s)| layout_id(i, s)).collect();
        assert_eq!(ids.len(), 3);
        assert!(Config::default().status.names_keyboard(&ids));
        let layouts = build_layouts(&sources);
        assert_eq!(layouts.iter().map(|l| l.short.as_str()).collect::<Vec<_>>(), vec!["PT", "EN", "ES"]);
    }

    #[test]
    fn layout_ids_are_nonzero_and_only_cjk_ibus_writes_two_ways() {
        for i in 0..8 {
            let id = layout_id(i, &Source::xkb("br"));
            assert_ne!(id, 0);
            assert_eq!(group_of(id), i);
            assert!(!smooth_core::keyboard::writes_two_ways(id), "index {i} must not collide with CJK IME bits");
        }
        let jp = layout_id(0, &Source::new("ibus", "mozc-jp"));
        assert!(smooth_core::keyboard::writes_two_ways(jp));
        assert!(Config::default().status.names_keyboard(&[jp]));
    }

    #[test]
    fn parses_gnome_tuples_and_etc_keyboard_variants() {
        assert_eq!(
            parse_gnome_tuples("[('xkb', 'br'), ('xkb', 'us+intl'), ('ibus', 'anthy')]"),
            vec![Source::xkb("br"), Source::xkb("us+intl"), Source::new("ibus", "anthy")]
        );
        assert_eq!(parse_gnome_tuples("@a(ss) []"), vec![]);
        assert_eq!(
            parse_etc_keyboard("XKBLAYOUT=\"br,us\"\nXKBVARIANT=\",intl\"\n"),
            vec![Source::xkb("br"), Source::xkb("us+intl")]
        );
    }
}
