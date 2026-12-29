//! Installed Linux applications (`.desktop`, Flatpak, Steam), icon theme resolution, launch, pins, recent files.
use crate::image::{self, Pixels};
use crate::util::{gsettings_get, home_dir};
use crate::{Post, Result};
use smooth_core::removal::{Entry, Remove};
use smooth_core::tasks::Shortcut;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

const STEAM: &str = "steam:";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    pub id: String,
    pub name: String,
    pub target: String,
    pub shared: bool,
    pub place: String,
    pub folder: String,
    pub remove: Remove,
}

#[derive(Clone, Debug)]
struct DesktopMeta {
    exec: String,
    try_exec: String,
    path: String,
    icon: String,
    categories: String,
    terminal: bool,
    dbus_activatable: bool,
    startup_wm: String,
    flatpak_id: String,
    name: String,
    visible: bool,
    source_id: Option<String>,
    is_ghost: bool,
}

static META_CACHE: OnceLock<Mutex<HashMap<String, DesktopMeta>>> = OnceLock::new();
static ICON_CACHE: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
static ICON_THEME: OnceLock<String> = OnceLock::new();

fn meta_map() -> &'static Mutex<HashMap<String, DesktopMeta>> {
    META_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn ensure_meta() {
    let empty = meta_map().lock().is_ok_and(|g| g.is_empty());
    if empty {
        let _ = installed();
    }
}

fn icon_theme() -> &'static str {
    ICON_THEME
        .get_or_init(|| gsettings_get("org.gnome.desktop.interface", "icon-theme").unwrap_or_else(|| "Zorin".into()))
        .as_str()
}

fn push_unique_dir(dirs: &mut Vec<PathBuf>, p: PathBuf) {
    if !dirs.contains(&p) {
        dirs.push(p);
    }
}

pub(crate) fn xdg_user_dir(key: &str) -> Option<PathBuf> {
    let h = home_dir()?;
    let cfg = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| h.join(".config"))
        .join("user-dirs.dirs");
    if let Ok(text) = std::fs::read_to_string(cfg) {
        let prefix = format!("{key}=");
        for line in text.lines() {
            let s = line.trim();
            if let Some(rest) = s.strip_prefix(&prefix) {
                let raw = rest.trim().trim_matches('"');
                let expanded = if let Some(tail) = raw.strip_prefix("$HOME/") {
                    h.join(tail)
                } else if raw == "$HOME" {
                    h.clone()
                } else {
                    PathBuf::from(raw)
                };
                if !expanded.as_os_str().is_empty() {
                    return Some(expanded);
                }
            }
        }
    }
    let fallback = match key {
        "XDG_DOWNLOAD_DIR" => "Downloads",
        "XDG_DESKTOP_DIR" => "Desktop",
        "XDG_DOCUMENTS_DIR" => "Documents",
        "XDG_PICTURES_DIR" => "Pictures",
        "XDG_MUSIC_DIR" => "Music",
        "XDG_VIDEOS_DIR" => "Videos",
        _ => return None,
    };
    Some(h.join(fallback))
}

pub(crate) fn desktop_dirs() -> Vec<PathBuf> {
    let mut dirs = vec![];
    if let Some(h) = home_dir() {
        push_unique_dir(&mut dirs, h.join(".local/share/applications"));
        push_unique_dir(&mut dirs, h.join(".local/share/flatpak/exports/share/applications"));
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_DIRS") {
        for part in xdg.split(':') {
            let trimmed = part.trim();
            if !trimmed.is_empty() {
                push_unique_dir(&mut dirs, PathBuf::from(trimmed).join("applications"));
            }
        }
    }
    for fallback in [
        "/usr/local/share/applications",
        "/usr/share/zorin/applications",
        "/usr/share/gnome/applications",
        "/usr/share/applications",
        "/var/lib/flatpak/exports/share/applications",
        "/var/lib/snapd/desktop/applications",
    ] {
        push_unique_dir(&mut dirs, PathBuf::from(fallback));
    }
    dirs
}

fn parse_desktop(path: &Path, is_ghost: bool) -> Option<(String, DesktopMeta)> {
    let text = std::fs::read_to_string(path).ok()?;
    let mut in_entry = false;
    let mut name = String::new();
    let mut exec = String::new();
    let mut try_exec = String::new();
    let mut workdir = String::new();
    let mut icon = String::new();
    let mut categories = String::new();
    let mut startup_wm = String::new();
    let mut flatpak_id = String::new();
    let mut source_id: Option<String> = None;
    let mut no_display = false;
    let mut hidden = false;
    let mut terminal = false;
    let mut dbus_activatable = false;
    let mut kind = String::new();
    for line in text.lines() {
        let s = line.trim();
        if let Some(rest) = s.strip_prefix("# Source:") {
            if source_id.is_none() {
                if let Some(fname) = Path::new(rest.trim()).file_name() {
                    source_id = Some(fname.to_string_lossy().into_owned());
                }
            }
            continue;
        }
        if s.starts_with('[') && s.ends_with(']') {
            in_entry = s == "[Desktop Entry]";
            continue;
        }
        if !in_entry || s.starts_with('#') {
            continue;
        }
        let Some((k, v)) = s.split_once('=') else { continue };
        let val = v.trim();
        match k.trim() {
            "Type" => kind = val.to_string(),
            "Name" if name.is_empty() => name = val.to_string(),
            "Exec" => exec = val.to_string(),
            "TryExec" => try_exec = val.to_string(),
            "Path" => workdir = val.to_string(),
            "Icon" => icon = val.to_string(),
            "Categories" => categories = val.to_string(),
            "StartupWMClass" => startup_wm = val.to_string(),
            "X-Flatpak" => flatpak_id = val.to_string(),
            "DBusActivatable" => dbus_activatable = val.eq_ignore_ascii_case("true"),
            "X-IconMatcher-Source" => {
                if let Some(fname) = Path::new(val).file_name() {
                    source_id = Some(fname.to_string_lossy().into_owned());
                }
            }
            "NoDisplay" => no_display = val.eq_ignore_ascii_case("true"),
            "Hidden" => hidden = val.eq_ignore_ascii_case("true"),
            "Terminal" => terminal = val.eq_ignore_ascii_case("true"),
            _ => {}
        }
    }
    if kind != "Application" || name.is_empty() || exec.is_empty() {
        return None;
    }
    let id = path.file_name()?.to_string_lossy().into_owned();
    let visible = !no_display && !hidden;
    Some((
        id,
        DesktopMeta {
            exec,
            try_exec,
            path: workdir,
            icon,
            categories,
            terminal,
            dbus_activatable,
            startup_wm,
            flatpak_id,
            name,
            visible,
            source_id,
            is_ghost,
        },
    ))
}

fn clean_exec_env(exec: &str) -> (String, Vec<String>, Vec<(String, String)>) {
    let tokens = crate::util::split_args(exec);
    let mut raw: Vec<String> = Vec::with_capacity(tokens.len());
    for t in tokens {
        if t.starts_with('%') && t.len() == 2 {
            continue;
        }
        raw.push(t);
    }
    // Extract leading `env` wrapper and `KEY=VALUE` assignments (common in AppImage desktop files).
    let mut envs: Vec<(String, String)> = vec![];
    let mut start = 0usize;
    if raw.get(start).is_some_and(|t| t == "env" || t == "/usr/bin/env") {
        start += 1;
        while let Some(t) = raw.get(start) {
            if !t.starts_with('-') {
                if let Some((k, v)) = t.split_once('=') {
                    if !k.is_empty() {
                        envs.push((k.to_string(), v.to_string()));
                        start += 1;
                        continue;
                    }
                }
            }
            break;
        }
    }
    if start >= raw.len() {
        return (String::new(), vec![], envs);
    }
    let mut tail = raw.split_off(start);
    let prog = tail.remove(0);

    // Strip empty Flatpak file-forwarding markers (`@@u @@` / `@@ @@`) left behind after removing
    // `%U`/`%F`/`%u`/`%f`, and drop `--file-forwarding` + trailing bare `--` when no files are
    // forwarded so Flatpak apps (like Telegram) do not block on `xdg-document-portal`.
    let is_flatpak = Path::new(&prog)
        .file_name()
        .and_then(|s| s.to_str())
        .is_some_and(|b| b.eq_ignore_ascii_case("flatpak"));
    if is_flatpak {
        let mut cleaned: Vec<String> = Vec::with_capacity(tail.len());
        let mut i = 0;
        let mut has_forwarded = false;
        while i < tail.len() {
            if (tail[i] == "@@u" || tail[i] == "@@") && i + 1 < tail.len() && tail[i + 1] == "@@" {
                i += 2;
                continue;
            }
            if tail[i] == "@@u" || tail[i] == "@@" {
                has_forwarded = true;
            }
            cleaned.push(tail[i].clone());
            i += 1;
        }
        if !has_forwarded {
            cleaned.retain(|a| a != "--file-forwarding");
            while cleaned.last().is_some_and(|a| a == "--") {
                cleaned.pop();
            }
        }
        tail = cleaned;
    }

    (prog, tail, envs)
}

fn clean_exec(exec: &str) -> (String, Vec<String>) {
    let (prog, args, _) = clean_exec_env(exec);
    (prog, args)
}

fn exec_hints(m: &DesktopMeta) -> Vec<String> {
    let mut out = vec![];
    let push = |v: &mut Vec<String>, s: &str| {
        let s = s.trim();
        if !s.is_empty() && !v.iter().any(|x| x.eq_ignore_ascii_case(s)) {
            v.push(s.to_string());
        }
    };
    let (prog, args) = clean_exec(&m.exec);
    push(&mut out, &prog);
    if let Some(base) = Path::new(&prog).file_name().and_then(|s| s.to_str()) {
        push(&mut out, base);
        if base.eq_ignore_ascii_case("flatpak") {
            for a in &args {
                if let Some(cmd) = a.strip_prefix("--command=") {
                    push(&mut out, cmd);
                }
            }
        }
    }
    if !m.try_exec.is_empty() {
        push(&mut out, &m.try_exec);
        if let Some(base) = Path::new(&m.try_exec).file_name().and_then(|s| s.to_str()) {
            push(&mut out, base);
        }
    }
    if !m.flatpak_id.is_empty() {
        push(&mut out, &m.flatpak_id);
    }
    out
}

pub fn installed() -> Vec<App> {
    let mut out: Vec<App> = vec![];
    let mut metas: HashMap<String, DesktopMeta> = HashMap::new();
    for dir in desktop_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        for e in entries.flatten() {
            let p = e.path();
            if !p.is_file() || p.extension().is_none_or(|x| x != "desktop") {
                continue;
            }
            let Some((id, m)) = parse_desktop(&p, false) else { continue };
            if metas.contains_key(&id) {
                continue;
            }
            if m.visible {
                let (prog, _) = clean_exec(&m.exec);
                let is_flatpak = p.to_string_lossy().contains("flatpak");
                let remove = if is_flatpak {
                    let fp_id = id.strip_suffix(".desktop").unwrap_or(&id).to_string();
                    Remove::Package(fp_id)
                } else {
                    Remove::No
                };
                let shared = home_dir().is_none_or(|h| !dir.starts_with(&h));
                out.push(App {
                    id: id.clone(),
                    name: m.name.clone(),
                    target: prog,
                    shared,
                    place: dir.to_string_lossy().into_owned(),
                    folder: String::new(),
                    remove,
                });
            }
            metas.insert(id, m);
        }
    }
    // Also index ghost entries generated by icon-matcher@peppodev without exposing them in Start.
    if let Some(h) = home_dir() {
        let ghost_dir = h.join(".local/share/applications/icons-matched");
        if let Ok(entries) = std::fs::read_dir(&ghost_dir) {
            for e in entries.flatten() {
                let p = e.path();
                if !p.is_file() || p.extension().is_none_or(|x| x != "desktop") {
                    continue;
                }
                let Some((id, m)) = parse_desktop(&p, true) else { continue };
                metas.entry(id).or_insert(m);
            }
        }
    }
    if let Ok(mut guard) = meta_map().lock() {
        *guard = metas;
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    out
}

/// Group Start menu apps into GNOME / Zorin app folders when configured.
pub fn sort_into_folders(apps: &mut [App]) {
    let raw = gsettings_get("org.gnome.desktop.app-folders", "folder-children").unwrap_or_default();
    let children: Vec<String> = raw
        .trim_matches(|c| c == '[' || c == ']')
        .split(',')
        .map(|s| s.trim().trim_matches('\'').trim_matches('"').to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if children.is_empty() {
        return;
    }
    let parse_list = |s: String| -> Vec<String> {
        s.trim_matches(|c| c == '[' || c == ']')
            .split(',')
            .map(|p| p.trim().trim_matches('\'').trim_matches('"').to_string())
            .filter(|p| !p.is_empty())
            .collect()
    };
    let mut folders: Vec<(String, Vec<String>, Vec<String>, Vec<String>)> = vec![];
    for child in children {
        let schema = format!("org.gnome.desktop.app-folders.folder:/org/gnome/desktop/app-folders/folders/{child}/");
        let name = gsettings_get(&schema, "name").unwrap_or_else(|| child.clone());
        // Skip `.directory` placeholders if untranslated; use a readable folder title.
        let title = name.strip_suffix(".directory").unwrap_or(&name).replace("X-GNOME-", "").replace('-', " ").trim().to_string();
        if title.is_empty() {
            continue;
        }
        let app_list = gsettings_get(&schema, "apps").map(parse_list).unwrap_or_default();
        let cats = gsettings_get(&schema, "categories").map(parse_list).unwrap_or_default();
        let excluded = gsettings_get(&schema, "excluded-apps").map(parse_list).unwrap_or_default();
        folders.push((title, app_list, cats, excluded));
    }
    if folders.is_empty() {
        return;
    }
    let metas = meta_map().lock().ok().map(|g| g.clone()).unwrap_or_default();
    for app in apps.iter_mut() {
        if app.id.starts_with(STEAM) {
            continue;
        }
        let app_cats: Vec<&str> = metas
            .get(&app.id)
            .map(|m| m.categories.split(';').filter(|c| !c.is_empty()).collect())
            .unwrap_or_default();
        for (title, app_list, cats, excluded) in &folders {
            if excluded.iter().any(|e| e == &app.id) {
                continue;
            }
            let by_id = app_list.iter().any(|a| a == &app.id);
            let by_cat = !cats.is_empty() && cats.iter().any(|c| app_cats.iter().any(|ac| ac.eq_ignore_ascii_case(c)));
            if by_id || by_cat {
                app.folder = title.clone();
                break;
            }
        }
    }
}

pub fn listed(_e: &Entry) -> bool {
    false
}

pub fn uninstall(r: &Remove) -> std::result::Result<bool, String> {
    match r {
        Remove::No | Remove::List => Ok(false),
        Remove::Steam(n) => Ok(crate::util::open(&format!("steam://uninstall/{n}"))),
        Remove::Package(fp) => {
            let ok = Command::new("flatpak")
                .args(["uninstall", "-y", fp])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            Ok(ok)
        }
        Remove::Entry(e) => Ok(crate::util::run(&e.command, "", false)),
    }
}

fn steam_libs() -> Vec<PathBuf> {
    let mut libs = vec![];
    let Some(h) = home_dir() else { return libs };
    for base in [
        h.join(".local/share/Steam"),
        h.join(".steam/steam"),
        h.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
    ] {
        if base.join("steamapps").is_dir() && !libs.contains(&base) {
            libs.push(base);
        }
    }
    libs
}

pub fn steam() -> Vec<App> {
    use smooth_core::feeds::vdf;
    let mut out: Vec<App> = vec![];
    for l in steam_libs() {
        for f in std::fs::read_dir(l.join("steamapps")).into_iter().flatten().flatten() {
            let n = f.file_name().to_string_lossy().into_owned();
            if !(n.starts_with("appmanifest_") && n.ends_with(".acf")) {
                continue;
            }
            let Ok(t) = std::fs::read_to_string(f.path()) else { continue };
            if let (Some(id), Some(name)) = (vdf(&t, "appid").first(), vdf(&t, "name").first()) {
                let place = vdf(&t, "installdir")
                    .first()
                    .map(|d| l.join("steamapps/common").join(d).to_string_lossy().into_owned())
                    .unwrap_or_default();
                let remove = Remove::Steam(id.to_string());
                let id = format!("{STEAM}{id}");
                if !name.starts_with("Steamworks") && !out.iter().any(|a| a.id == id) {
                    out.push(App { id, name: name.to_string(), place, remove, ..Default::default() });
                }
            }
        }
    }
    out
}

fn normalize_id(s: &str) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_lowercase()).collect()
}

fn is_generic_launcher(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "env" | "sh" | "bash" | "zsh" | "python" | "python3" | "node" | "electron" | "java" | "flatpak" | "xdg-open"
    )
}

/// Non-blocking variant of `match_window` for the very first boot frame before background
/// `.desktop` scanning finishes: returns `None` immediately if the cache is not yet populated.
pub fn match_window_cached(wm_class: &str, exe: &str, title: &str) -> Option<String> {
    if meta_map().lock().is_ok_and(|g| g.is_empty()) {
        return None;
    }
    match_window(wm_class, exe, title)
}

/// Match an X11 window (`WM_CLASS`, executable path, window title) to a `.desktop` ID using
/// deterministic + executable + `icon-matcher@peppodev`-style heuristic scoring.
pub fn match_window(wm_class: &str, exe: &str, title: &str) -> Option<String> {
    ensure_meta();
    let wm = wm_class.trim();
    let wm_low = wm.to_lowercase();
    let title_norm = normalize_id(title);
    let m = meta_map().lock().ok()?;
    let resolve = |id: &str, d: &DesktopMeta| -> String {
        if let Some(src) = &d.source_id {
            if m.contains_key(src) {
                return src.clone();
            }
        }
        id.to_string()
    };

    // Tier 1a: Exact StartupWMClass match (preferring visible non-ghost entries first).
    if !wm.is_empty() {
        for pass in 0..2 {
            for (id, d) in m.iter() {
                let ok_pass = if pass == 0 { d.visible && !d.is_ghost } else { !d.visible || d.is_ghost };
                if ok_pass && !d.startup_wm.is_empty() && d.startup_wm.eq_ignore_ascii_case(wm) {
                    return Some(resolve(id, d));
                }
            }
        }
        // Tier 1b: Exact desktop id or Flatpak id match.
        for cand in [wm.to_string(), format!("{wm}.desktop"), format!("{wm_low}.desktop")] {
            if let Some((id, d)) = m.iter().find(|(k, _)| k.eq_ignore_ascii_case(&cand)) {
                return Some(resolve(id, d));
            }
        }
        if let Some((id, d)) = m.iter().find(|(_, d)| !d.flatpak_id.is_empty() && d.flatpak_id.eq_ignore_ascii_case(wm)) {
            return Some(resolve(id, d));
        }
        // Tier 1c: Steam game windows (`steam_app_<appid>`).
        if let Some(appid) = wm_low.strip_prefix("steam_app_") {
            let needle = format!("steam://rungameid/{appid}");
            if let Some((id, d)) = m.iter().find(|(_, d)| d.exec.contains(&needle)) {
                return Some(resolve(id, d));
            }
        }
    }

    // Tier 2: Executable / AppImage / Flatpak command match.
    if !exe.is_empty() {
        let exe_base = Path::new(exe).file_name().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
        let exe_stem = exe_base
            .strip_suffix(".appimage")
            .unwrap_or(&exe_base)
            .strip_suffix("-server")
            .unwrap_or(exe_base.strip_suffix(".appimage").unwrap_or(&exe_base))
            .to_string();
        if !exe_base.is_empty() && !is_generic_launcher(&exe_base) {
            for pass in 0..2 {
                for (id, d) in m.iter() {
                    let ok_pass = if pass == 0 { d.visible && !d.is_ghost } else { !d.visible || d.is_ghost };
                    if !ok_pass {
                        continue;
                    }
                    for h in exec_hints(d) {
                        let hl = h.to_lowercase();
                        let hstem = hl.strip_suffix(".appimage").unwrap_or(&hl);
                        if h.eq_ignore_ascii_case(exe) || hl == exe_base || (!exe_stem.is_empty() && hstem == exe_stem) {
                            return Some(resolve(id, d));
                        }
                    }
                }
            }
        }
    }

    // Tier 3: `icon-matcher@peppodev` heuristic scoring (minimum score 60).
    const GENERIC_SHORT: &[&str] = &["application", "app", "desktop", "client", "launcher", "main", "gui"];
    let mut best: Option<(i32, bool, String)> = None;
    for (id, d) in m.iter() {
        if d.is_ghost || d.icon.is_empty() {
            continue;
        }
        let desk = id.strip_suffix(".desktop").unwrap_or(id).to_lowercase();
        let short_id = desk.rsplit('.').next().unwrap_or(&desk).to_string();
        let desk_norm = normalize_id(&desk);
        let short_norm = normalize_id(&short_id);
        let name_low = d.name.to_lowercase();
        let name_norm = normalize_id(&d.name);

        // Guard against subprocesses (e.g. `steam_app_1234` matching `steam.desktop`).
        if !wm_low.is_empty()
            && (wm_low.starts_with(&format!("{desk}_"))
                || wm_low.starts_with(&format!("{desk}-"))
                || wm_low.starts_with(&format!("{short_id}_"))
                || wm_low.starts_with(&format!("{short_id}-")))
        {
            continue;
        }

        let mut score = 0i32;
        if !wm_low.is_empty() {
            if desk == wm_low {
                score = score.max(93);
            }
            if name_low == wm_low {
                score = score.max(85);
            }
            if wm_low.len() > 2 && desk.contains(&wm_low) {
                score = score.max(80);
            }
            if desk.len() > 2 && wm_low.contains(&desk) {
                score = score.max(70);
            }
            if short_id.len() > 2 && !GENERIC_SHORT.contains(&short_id.as_str()) && wm_low.contains(&short_id) {
                score = score.max(66);
            }
            if wm_low.len() > 2 && name_low.contains(&wm_low) {
                score = score.max(60);
            }
            if name_low.len() > 2 && wm_low.contains(&name_low) {
                score = score.max(55);
            }
        }
        if title_norm.len() > 2 {
            if title_norm == desk_norm {
                score = score.max(98);
            }
            if title_norm == name_norm {
                score = score.max(95);
            }
            if title_norm == short_norm && !GENERIC_SHORT.contains(&short_id.as_str()) {
                score = score.max(94);
            }
            if desk_norm.len() > 2 && title_norm.contains(&desk_norm) {
                score = score.max(68);
            }
            if name_norm.contains(&title_norm) {
                score = score.max(65);
            }
        }
        if score >= 60 {
            let cand_key = (score, d.visible);
            if best.as_ref().is_none_or(|(bs, bv, _)| cand_key > (*bs, *bv)) {
                best = Some((score, d.visible, resolve(id, d)));
            }
        }
    }
    best.map(|(_, _, id)| id)
}

fn resolve_icon_path(name: &str) -> Option<String> {
    if name.is_empty() {
        return None;
    }
    if Path::new(name).is_file() {
        return Some(name.to_string());
    }
    let cache = ICON_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(g) = cache.lock() {
        if let Some(hit) = g.get(name) {
            return hit.clone();
        }
    }
    let theme = icon_theme();
    let mut roots = vec![];
    if let Some(h) = home_dir() {
        push_unique_dir(&mut roots, h.join(".local/share/icons"));
        push_unique_dir(&mut roots, h.join(".local/share/flatpak/exports/share/icons"));
    }
    for r in [
        "/var/lib/flatpak/exports/share/icons",
        "/usr/share/icons",
        "/usr/share/zorin/icons",
        "/usr/local/share/icons",
    ] {
        push_unique_dir(&mut roots, PathBuf::from(r));
    }

    let themes = [theme, "WhiteSur", "ZorinBlue-Light", "ZorinBlue-Dark", "Zorin", "Adwaita", "hicolor", "breeze", "Papirus"];
    let sizes = [
        "512x512", "256x256", "128x128", "scalable", "96x96", "64x64", "48x48", "32x32", "24x24", "16x16",
        "128", "64", "48", "32", "22", "16",
    ];
    let cats = ["apps", "categories", "devices", "places", "actions", "status"];
    let exts = ["png", "svg", "xpm"];

    let lower = name.to_lowercase();
    let candidates: Vec<&str> = if lower != name { vec![name, lower.as_str()] } else { vec![name] };

    let mut found = None;
    'outer: for cand_name in &candidates {
        // Direct files in icon roots (e.g. ~/.local/share/icons/openbot.png or com.t3tools.T3Code.desktop.png)
        for root in &roots {
            let bare = root.join(cand_name);
            if bare.is_file() {
                found = Some(bare.to_string_lossy().into_owned());
                break 'outer;
            }
            for ext in exts {
                let cand = root.join(format!("{cand_name}.{ext}"));
                if cand.is_file() {
                    found = Some(cand.to_string_lossy().into_owned());
                    break 'outer;
                }
            }
        }
        // Standard Freedesktop/hicolor/Zorin (`theme/size/cat/name.ext`) and WhiteSur/Papirus (`theme/cat/size/name.ext`)
        for root in &roots {
            for th in themes {
                let theme_dir = root.join(th);
                if !theme_dir.is_dir() {
                    continue;
                }
                for sz in sizes {
                    for cat in cats {
                        let d1 = theme_dir.join(sz).join(cat);
                        if d1.is_dir() {
                            for ext in exts {
                                let cand = d1.join(format!("{cand_name}.{ext}"));
                                if cand.is_file() {
                                    found = Some(cand.to_string_lossy().into_owned());
                                    break 'outer;
                                }
                            }
                        }
                        let d2 = theme_dir.join(cat).join(sz);
                        if d2.is_dir() {
                            for ext in exts {
                                let cand = d2.join(format!("{cand_name}.{ext}"));
                                if cand.is_file() {
                                    found = Some(cand.to_string_lossy().into_owned());
                                    break 'outer;
                                }
                            }
                        }
                    }
                }
            }
        }
        for ext in exts {
            let cand = PathBuf::from(format!("/usr/share/pixmaps/{cand_name}.{ext}"));
            if cand.is_file() {
                found = Some(cand.to_string_lossy().into_owned());
                break 'outer;
            }
        }
    }
    if let Ok(mut g) = cache.lock() {
        g.insert(name.to_string(), found.clone());
    }
    found
}

pub fn has_icon(id: &str) -> bool {
    resolve_icon_path(id).is_some()
}

pub fn icon(id: &str, px: i32, _light: bool) -> Option<Pixels> {
    if let Some(app_id) = id.strip_prefix(STEAM) {
        if let Some(p) = resolve_icon_path(&format!("steam_icon_{app_id}")) {
            return image::load(&p, px.max(32) as u32).ok().map(image::trim);
        }
        return None;
    }
    ensure_meta();
    let id_low = id.to_lowercase();
    let stem = Path::new(id)
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_else(|| id_low.clone());
    let desktop_id = format!("{id_low}.desktop");
    // Match desktop file id, StartupWMClass, flatpak id, desktop stem, exec hint, or app name.
    let icon_name = meta_map()
        .lock()
        .ok()
        .and_then(|m| {
            m.get(id)
                .or_else(|| {
                    m.iter()
                        .find(|(k, d)| {
                            k.eq_ignore_ascii_case(id)
                                || k.eq_ignore_ascii_case(&desktop_id)
                                || (!d.startup_wm.is_empty() && d.startup_wm.eq_ignore_ascii_case(id))
                                || (!d.flatpak_id.is_empty() && d.flatpak_id.eq_ignore_ascii_case(id))
                        })
                        .map(|(_, d)| d)
                })
                .or_else(|| {
                    m.iter()
                        .find(|(k, d)| {
                            let k_stem = k.strip_suffix(".desktop").unwrap_or(k);
                            k_stem.eq_ignore_ascii_case(&stem)
                                || exec_hints(d).iter().any(|h| h.eq_ignore_ascii_case(&stem) || h.eq_ignore_ascii_case(id))
                                || d.name.eq_ignore_ascii_case(id)
                        })
                        .map(|(_, d)| d)
                })
                .map(|d| d.icon.clone())
        })
        .unwrap_or_else(|| {
            Path::new(id).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
        });
    let path = resolve_icon_path(&icon_name).or_else(|| resolve_icon_path(&stem)).or_else(|| resolve_icon_path(id))?;
    image::load(&path, px.max(32) as u32).ok().map(image::trim)
}

pub fn preview(path: &str, px: i32) -> Option<Pixels> {
    image::load(path, px.max(32) as u32).ok()
}

pub fn draw_on(path: &str) -> bool {
    crate::util::open(path)
}

pub fn sender_name(id: &str) -> String {
    meta_map()
        .lock()
        .ok()
        .and_then(|m| m.get(id).map(|d| d.name.clone()))
        .unwrap_or_else(|| id.strip_suffix(".desktop").unwrap_or(id).to_string())
}

pub fn sender_icon(id: &str) -> Option<Pixels> {
    icon(id, 64, false)
}

/// If a `DBusActivatable=true` app (e.g. Telegram minimized to the system tray) already owns its
/// session bus name, activate it directly via `org.freedesktop.Application.Activate` in < 5ms
/// without spawning a second Flatpak sandbox. Never triggers cold D-Bus activation (which can stall).
fn activate_running_dbus_app(desktop_id: &str) -> bool {
    let bus_name = desktop_id.strip_suffix(".desktop").unwrap_or(desktop_id);
    if !bus_name.contains('.') {
        return false;
    }
    let Ok(conn) = zbus::blocking::Connection::session() else { return false };
    let has_owner = zbus::blocking::Proxy::new(
        &conn,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
    )
    .ok()
    .and_then(|p| p.call::<_, _, bool>("NameHasOwner", &(bus_name,)).ok())
    .unwrap_or(false);
    if !has_owner {
        return false;
    }
    let obj_path = format!("/{}", bus_name.replace('.', "/").replace('-', "_"));
    let Ok(app) = zbus::blocking::Proxy::new(&conn, bus_name, obj_path.as_str(), "org.freedesktop.Application") else {
        return false;
    };
    let platform_data: HashMap<&str, zbus::zvariant::Value<'_>> = HashMap::new();
    app.call_noreply("Activate", &(platform_data,)).is_ok()
}

fn find_meta(id: &str) -> Option<(String, DesktopMeta)> {
    ensure_meta();
    let m = meta_map().lock().ok()?;
    if let Some(d) = m.get(id) {
        return Some((id.to_string(), d.clone()));
    }
    let with_desk = if id.ends_with(".desktop") { id.to_string() } else { format!("{id}.desktop") };
    m.iter()
        .find(|(k, d)| {
            k.eq_ignore_ascii_case(id)
                || k.eq_ignore_ascii_case(&with_desk)
                || (!d.flatpak_id.is_empty() && d.flatpak_id.eq_ignore_ascii_case(id))
                || (!d.startup_wm.is_empty() && d.startup_wm.eq_ignore_ascii_case(id))
        })
        .map(|(k, d)| (k.clone(), d.clone()))
}

pub fn launch(id: &str, admin: bool) -> bool {
    if id.starts_with(STEAM) {
        return crate::util::open(&format!("steam://rungameid/{}", &id[STEAM.len()..]));
    }
    if let Some((desk_id, m)) = find_meta(id) {
        if !admin && m.dbus_activatable && activate_running_dbus_app(&desk_id) {
            return true;
        }
        let (prog, args, envs) = clean_exec_env(&m.exec);
        let cwd = (!m.path.is_empty()).then(|| PathBuf::from(&m.path));
        if m.terminal {
            let mut cmd = Command::new("x-terminal-emulator");
            cmd.arg("-e").arg(&prog).args(&args);
            for (k, v) in &envs {
                cmd.env(k, v);
            }
            crate::util::configure_child(&mut cmd, cwd.as_deref());
            return cmd.spawn().is_ok();
        }
        return crate::util::run_argv(&prog, &args, &envs, cwd.as_deref(), admin);
    }
    // Fallback: gio launch on desktop file or raw executable path
    if id.ends_with(".desktop") {
        for dir in desktop_dirs() {
            let p = dir.join(id);
            if p.is_file() {
                let mut cmd = Command::new("gio");
                cmd.args(["launch", &p.to_string_lossy()]);
                crate::util::configure_child(&mut cmd, None);
                return cmd.spawn().is_ok();
            }
        }
    }
    crate::util::run(id, "", admin)
}

/// Whether files can be handed to `id`.
pub fn opens_files(id: &str) -> bool {
    !id.starts_with(STEAM)
}

/// Open `files` with an application identified by `.desktop` `id` or executable `exe`.
pub fn open_files(id: &str, exe: &str, files: &[String]) -> bool {
    if files.is_empty() {
        return launch(id, false);
    }
    if let Some((_, m)) = find_meta(id) {
        let (prog, mut args, envs) = clean_exec_env(&m.exec);
        let cwd = (!m.path.is_empty()).then(|| PathBuf::from(&m.path));
        if !prog.is_empty() {
            let is_flatpak = Path::new(&prog)
                .file_name()
                .and_then(|s| s.to_str())
                .is_some_and(|b| b.eq_ignore_ascii_case("flatpak"));
            if is_flatpak {
                args.push("--file-forwarding".into());
                args.push("@@".into());
                args.extend(files.iter().cloned());
                args.push("@@".into());
            } else {
                args.extend(files.iter().cloned());
            }
            return crate::util::run_argv(&prog, &args, &envs, cwd.as_deref(), false);
        }
    }
    if !exe.is_empty() {
        return crate::util::run_argv(exe, files, &[], None, false);
    }
    false
}

/// Whether `file` is a `.desktop` launcher, AppImage, or executable that can be pinned to the bar.
pub fn starts_something(file: &str) -> bool {
    let p = Path::new(file);
    if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("desktop") || e.eq_ignore_ascii_case("appimage")) {
        return true;
    }
    use std::os::unix::fs::PermissionsExt;
    p.is_file() && std::fs::metadata(p).is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
}

/// Turn a dragged `.desktop` or executable path into a `Shortcut`.
pub fn shortcut(file: &str) -> Shortcut {
    let p = Path::new(file);
    if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("desktop")) {
        if let Some((id, m)) = parse_desktop(p, false) {
            let (prog, _) = clean_exec(&m.exec);
            return Shortcut { id, program: prog, file: file.into() };
        }
    }
    Shortcut { id: file.into(), program: file.into(), file: file.into() }
}

pub fn start_pins() -> Option<Vec<Shortcut>> {
    let pins = taskbar_pins();
    (!pins.is_empty()).then_some(pins)
}

/// Remove a file entry from `~/.local/share/recently-used.xbel` without touching the file itself.
pub fn forget_recent(path: &str) {
    let Some(h) = home_dir() else { return };
    let xbel = h.join(".local/share/recently-used.xbel");
    let Ok(xml) = std::fs::read_to_string(&xbel) else { return };
    let encoded = path.replace(' ', "%20");
    let needle1 = format!("href=\"file://{path}\"");
    let needle2 = format!("href=\"file://{encoded}\"");
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml.as_str();
    while let Some(start) = rest.find("<bookmark ") {
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        let Some(end_rel) = after.find("</bookmark>") else {
            out.push_str(after);
            rest = "";
            break;
        };
        let end = end_rel + "</bookmark>".len();
        let block = &after[..end];
        if !block.contains(&needle1) && !block.contains(&needle2) {
            out.push_str(block);
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    if out.len() != xml.len() {
        let _ = std::fs::write(xbel, out);
    }
}

pub fn taskbar_pins() -> Vec<Shortcut> {
    let raw = gsettings_get("org.gnome.shell", "favorite-apps").unwrap_or_default();
    let mut out = vec![];
    for part in raw.trim_matches(|c| c == '[' || c == ']').split(',') {
        let id = part.trim().trim_matches('\'').trim_matches('"');
        if id.is_empty() {
            continue;
        }
        out.push(Shortcut { id: id.to_string(), program: String::new(), file: String::new() });
    }
    out
}

pub fn recent(max: usize) -> Vec<(String, String)> {
    let Some(h) = home_dir() else { return vec![] };
    let path = h.join(".local/share/recently-used.xbel");
    let Ok(xml) = std::fs::read_to_string(path) else { return vec![] };
    let mut out = vec![];
    let segs: Vec<&str> = xml.split("href=\"file://").skip(1).collect();
    for seg in segs.into_iter().rev() {
        let Some(end) = seg.find('"') else { continue };
        let file = seg[..end].replace("%20", " ");
        let p = Path::new(&file);
        if p.is_file() && !out.iter().any(|(_, existing)| existing == &file) {
            let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
            out.push((name, file));
            if out.len() >= max {
                break;
            }
        }
    }
    out
}

pub fn write_link(at: &Path, exe: &str, args: &str, about: &str) -> Result<()> {
    let exec_line = if args.trim().is_empty() {
        format!("\"{exe}\"")
    } else {
        format!("\"{exe}\" {args}")
    };
    let is_autostart = at.parent().and_then(|p| p.file_name()).is_some_and(|n| n == "autostart");
    let extra = if is_autostart {
        "X-GNOME-Autostart-enabled=true\nX-GNOME-Autostart-Phase=Panel\nX-GNOME-Autostart-Delay=0\n"
    } else {
        ""
    };
    let content = format!(
        "[Desktop Entry]\nType=Application\nName=Smooth\nComment={about}\nExec={exec_line}\nTerminal=false\nStartupNotify=false\nCategories=System;\n{extra}"
    );
    std::fs::write(at, content).map_err(|e| e.to_string())
}

pub fn watch(post: Post<()>) {
    crate::util::thread("apps-watch", move || {
        let mut last_count = desktop_dirs()
            .into_iter()
            .filter_map(|d| std::fs::read_dir(d).ok())
            .map(|r| r.count())
            .sum::<usize>();
        loop {
            std::thread::sleep(Duration::from_secs(10));
            let count = desktop_dirs()
                .into_iter()
                .filter_map(|d| std::fs::read_dir(d).ok())
                .map(|r| r.count())
                .sum::<usize>();
            if count != last_count {
                last_count = count;
                post(());
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clean_exec_and_parse_desktop_work() {
        let (prog, args, envs) = clean_exec_env("env DESKTOPINTEGRATION=1 /opt/app/my.appimage --flag %U");
        assert_eq!(prog, "/opt/app/my.appimage");
        assert_eq!(args, vec!["--flag"]);
        assert_eq!(envs, vec![("DESKTOPINTEGRATION".into(), "1".into())]);
        assert_eq!(normalize_id("T3 Code (Beta)"), "t3codebeta");

        // Flatpak Telegram desktop Exec: must strip empty `@@u %U @@`, `--file-forwarding`, and trailing `--`.
        let (fp_prog, fp_args, _) = clean_exec_env(
            "/usr/bin/flatpak run --branch=stable --arch=x86_64 --command=Telegram --file-forwarding org.telegram.desktop -- @@u %U @@",
        );
        assert_eq!(fp_prog, "/usr/bin/flatpak");
        assert_eq!(
            fp_args,
            vec!["run", "--branch=stable", "--arch=x86_64", "--command=Telegram", "org.telegram.desktop"]
        );

        let (fp2_prog, fp2_args, _) = clean_exec_env(
            "/usr/bin/flatpak run --branch=stable --command=marktext --file-forwarding com.github.marktext.marktext --new-window @@ %F @@",
        );
        assert_eq!(fp2_prog, "/usr/bin/flatpak");
        assert_eq!(
            fp2_args,
            vec!["run", "--branch=stable", "--command=marktext", "com.github.marktext.marktext", "--new-window"]
        );

        let tmp = std::env::temp_dir().join(format!("smooth_test_{}.desktop", std::process::id()));
        let content = "\
# Source: /home/user/.local/share/applications/example.desktop
[Desktop Entry]
Type=Application
Name=Example App
Exec=env FOO=1 /opt/example/example.appimage %U
Path=/tmp
Icon=example-icon
StartupWMClass=ExampleClass
X-Flatpak=org.example.App
DBusActivatable=true
NoDisplay=true
X-IconMatcher-Source=/home/user/.local/share/applications/example.desktop
";
        std::fs::write(&tmp, content).expect("write temp desktop");
        let (id, meta) = parse_desktop(&tmp, true).expect("parse desktop");
        let _ = std::fs::remove_file(&tmp);
        assert!(id.ends_with(".desktop"));
        assert_eq!(meta.startup_wm, "ExampleClass");
        assert_eq!(meta.flatpak_id, "org.example.App");
        assert_eq!(meta.path, "/tmp");
        assert!(meta.dbus_activatable);
        assert_eq!(meta.source_id.as_deref(), Some("example.desktop"));
        assert!(!meta.visible);
        assert!(meta.is_ghost);
    }

    #[test]
    fn resolves_installed_local_apps_when_present() {
        let _ = installed();
        let cases = [
            ("TelegramDesktop", "", "Telegram", "org.telegram.desktop.desktop"),
            ("com.t3tools.T3Code", "", "T3 Code", "t3_code_beta.desktop"),
            ("Gnome-terminal", "", "Terminal", "org.gnome.Terminal.desktop"),
            ("Antigravity", "", "Antigravity", "antigravity.desktop"),
            ("HTTPie", "", "HTTPie", "io.httpie.Httpie.desktop"),
        ];
        for (wm, exe, title, expected) in cases {
            let present = meta_map().lock().is_ok_and(|m| m.contains_key(expected));
            if !present {
                continue;
            }
            let matched = match_window(wm, exe, title);
            assert_eq!(matched.as_deref(), Some(expected), "match_window({wm:?}, {exe:?}, {title:?})");
            let px = icon(expected, 64, false);
            assert!(px.is_some(), "expected real icon for {expected}");
        }
    }
}
