//! Jump lists on Linux: parses `[Desktop Action ...]` quicklists from `.desktop` files
//! and per-app recent files from `~/.local/share/recently-used.xbel`.
use smooth_core::jumps::{Group, Jump};
use std::path::{Path, PathBuf};

fn find_desktop_file(id: &str) -> Option<PathBuf> {
    let clean = id.trim_end_matches(".desktop");
    let fname = format!("{clean}.desktop");
    for dir in crate::apps::desktop_dirs() {
        let p = dir.join(&fname);
        if p.is_file() {
            return Some(p);
        }
        // Flatpak/prefixed id match
        if let Ok(entries) = std::fs::read_dir(&dir) {
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().to_ascii_lowercase();
                if name == fname.to_ascii_lowercase() {
                    return Some(e.path());
                }
            }
        }
    }
    None
}

fn split_exec(exec: &str) -> (String, String) {
    let mut parts = vec![];
    let mut cur = String::new();
    let mut quote = None;
    for ch in exec.chars() {
        match (quote, ch) {
            (None, '"' | '\'') => quote = Some(ch),
            (Some(q), c) if q == c => quote = None,
            (None, c) if c.is_whitespace() => {
                if !cur.is_empty() {
                    parts.push(std::mem::take(&mut cur));
                }
            }
            (_, c) => cur.push(c),
        }
    }
    if !cur.is_empty() {
        parts.push(cur);
    }
    parts.retain(|p| !matches!(p.as_str(), "%f" | "%F" | "%u" | "%U" | "%i" | "%c" | "%k" | "@@u" | "@@"));
    if parts.is_empty() {
        return (String::new(), String::new());
    }
    let exe = parts.remove(0);
    (exe, parts.join(" "))
}

/// `[Desktop Action ...]` quicklist entries offered by the app's `.desktop` file.
pub fn read(id: &str) -> Vec<Group> {
    let Some(path) = find_desktop_file(id) else { return vec![] };
    let Ok(text) = std::fs::read_to_string(path) else { return vec![] };
    let mut actions = vec![];
    let mut section = String::new();
    let mut cur_name = String::new();
    let mut cur_exec = String::new();
    let flush = |section: &str, name: &mut String, exec: &mut String, out: &mut Vec<Jump>| {
        if section.starts_with("Desktop Action ") && !name.is_empty() && !exec.is_empty() {
            let (exe, args) = split_exec(exec);
            if !exe.is_empty() {
                out.push(Jump { label: std::mem::take(name), exe, args });
            }
        }
        name.clear();
        exec.clear();
    };
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            flush(&section, &mut cur_name, &mut cur_exec, &mut actions);
            section = t[1..t.len() - 1].to_string();
        } else if section.starts_with("Desktop Action ") {
            if let Some(v) = t.strip_prefix("Name=") {
                if cur_name.is_empty() {
                    cur_name = v.trim().to_string();
                }
            } else if let Some(v) = t.strip_prefix("Exec=") {
                cur_exec = v.trim().to_string();
            }
        }
    }
    flush(&section, &mut cur_name, &mut cur_exec, &mut actions);
    if actions.is_empty() {
        vec![]
    } else {
        vec![Group { title: String::new(), jumps: actions }]
    }
}

/// Recent files opened by this app from `~/.local/share/recently-used.xbel`.
pub fn recent(id: &str) -> Vec<String> {
    let Some(home) = std::env::var_os("HOME") else { return vec![] };
    let xbel = PathBuf::from(home).join(".local/share/recently-used.xbel");
    let Ok(text) = std::fs::read_to_string(xbel) else { return vec![] };
    let needle = id
        .trim_end_matches(".desktop")
        .rsplit('.')
        .next()
        .unwrap_or(id)
        .to_ascii_lowercase();
    if needle.len() < 2 {
        return vec![];
    }
    let mut found = vec![];
    for block in text.split("<bookmark ") {
        let Some(href_start) = block.find("href=\"file://") else { continue };
        let rest = &block[href_start + 13..];
        let Some(href_end) = rest.find('"') else { continue };
        if !block.to_ascii_lowercase().contains(&needle) {
            continue;
        }
        let decoded = percent_decode(&rest[..href_end]);
        if Path::new(&decoded).is_file() && !found.contains(&decoded) {
            found.push(decoded);
        }
    }
    found.reverse();
    found.truncate(12);
    found
}

fn percent_decode(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(hex) = std::str::from_utf8(&b[i + 1..i + 3]) {
                if let Ok(v) = u8::from_str_radix(hex, 16) {
                    out.push(v);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
