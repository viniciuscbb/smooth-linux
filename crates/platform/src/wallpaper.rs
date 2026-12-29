//! GNOME / Zorin OS wallpaper reading, listing, cropping and changing.
use crate::image::{self, Pixels};
use crate::util::{gsettings_get, gsettings_set, home_dir, system_look};
use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{Command, Stdio};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picture {
    File(String),
    Colour(u8, u8, u8),
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(v) = u8::from_str_radix(hex, 16) {
                    out.push(v);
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

fn parse_hex_color(s: &str) -> Option<(u8, u8, u8)> {
    let h = s.trim().trim_start_matches('#');
    if h.len() == 6 {
        let v = u32::from_str_radix(h, 16).ok()?;
        return Some((((v >> 16) & 0xff) as u8, ((v >> 8) & 0xff) as u8, (v & 0xff) as u8));
    }
    if h.len() == 12 {
        let r = u16::from_str_radix(&h[0..4], 16).ok()?;
        let g = u16::from_str_radix(&h[4..8], 16).ok()?;
        let b = u16::from_str_radix(&h[8..12], 16).ok()?;
        return Some(((r >> 8) as u8, (g >> 8) as u8, (b >> 8) as u8));
    }
    None
}

/// Extract an image path from a GNOME slideshow / dynamic `.xml` wallpaper descriptor.
fn resolve_xml_wallpaper(xml_path: &str, dark: bool) -> Option<String> {
    let text = std::fs::read_to_string(xml_path).ok()?;
    let mut candidates = Vec::new();
    let mut rest = text.as_str();
    while let Some(start) = rest.find("<file") {
        rest = &rest[start..];
        let Some(gt) = rest.find('>') else { break };
        rest = &rest[gt + 1..];
        let Some(end) = rest.find("</file>") else { break };
        let inner = rest[..end].trim();
        rest = &rest[end + 7..];
        // Handle nested `<size width="..." height="...">path</size>` or plain path.
        if inner.contains("<size") {
            let mut sub = inner;
            while let Some(s) = sub.find("<size") {
                sub = &sub[s..];
                let Some(sgt) = sub.find('>') else { break };
                sub = &sub[sgt + 1..];
                let Some(send) = sub.find("</size>") else { break };
                let p = sub[..send].trim();
                if Path::new(p).is_file() {
                    candidates.push(p.to_string());
                }
                sub = &sub[send + 7..];
            }
        } else if Path::new(inner).is_file() {
            candidates.push(inner.to_string());
        }
    }
    if candidates.is_empty() {
        return None;
    }
    if dark {
        if let Some(d) = candidates.iter().find(|p| p.to_ascii_lowercase().contains("dark") || p.to_ascii_lowercase().contains("night")) {
            return Some(d.clone());
        }
    }
    candidates.into_iter().next()
}

fn resolve_uri(uri: &str, dark: bool) -> Option<String> {
    let raw = uri.trim();
    if raw.is_empty() {
        return None;
    }
    let path = percent_decode(raw.strip_prefix("file://").unwrap_or(raw));
    if path.is_empty() || !Path::new(&path).is_file() {
        return None;
    }
    if path.to_ascii_lowercase().ends_with(".xml") {
        return resolve_xml_wallpaper(&path, dark);
    }
    Some(path)
}

pub fn current(_x: i32, _y: i32) -> Picture {
    let dark = system_look().dark;
    if gsettings_get("org.gnome.desktop.background", "picture-options").as_deref() == Some("none") {
        if let Some(col) = gsettings_get("org.gnome.desktop.background", "primary-color").and_then(|c| parse_hex_color(&c)) {
            return Picture::Colour(col.0, col.1, col.2);
        }
    }
    let keys: &[&str] = if dark {
        &["picture-uri-dark", "picture-uri"]
    } else {
        &["picture-uri", "picture-uri-dark"]
    };
    for &key in keys {
        if let Some(uri) = gsettings_get("org.gnome.desktop.background", key).filter(|s| !s.is_empty()) {
            if let Some(path) = resolve_uri(&uri, dark) {
                return Picture::File(path);
            }
        }
    }
    // Fallback to Zorin default wallpapers if present
    for fallback in ["/usr/share/backgrounds/Zorin-Dark.jpg", "/usr/share/backgrounds/Zorin.jpg"] {
        if Path::new(fallback).is_file() {
            return Picture::File(fallback.into());
        }
    }
    Picture::Colour(24, 28, 42)
}

/// Watch GNOME wallpaper and theme settings live via `dconf watch` (0% idle CPU).
pub fn watch(post: crate::Post<()>) {
    crate::util::thread("wall-watch", move || {
        let Ok(mut child) = Command::new("dconf")
            .args(["watch", "/org/gnome/desktop/"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return;
        };
        let Some(stdout) = child.stdout.take() else { return };
        let reader = BufReader::new(stdout);
        let mut last = std::time::Instant::now() - std::time::Duration::from_secs(1);
        for line in reader.lines().map_while(std::result::Result::ok) {
            let l = line.trim();
            if (l.contains("picture-uri")
                || l.contains("picture-options")
                || l.contains("primary-color")
                || l.contains("color-scheme")
                || l.contains("gtk-theme")
                || l.contains("accent-color"))
                && last.elapsed() >= std::time::Duration::from_millis(250)
            {
                std::thread::sleep(std::time::Duration::from_millis(100));
                last = std::time::Instant::now();
                post(());
            }
        }
        let _ = child.wait();
    });
}

pub fn pixels(p: &Picture, w: u32, h: u32) -> Pixels {
    let plain = |r: u8, g: u8, b: u8| Pixels { w, h, bgra: [b, g, r, 255].repeat((w * h) as usize) };
    match p {
        Picture::Colour(r, g, b) => plain(*r, *g, *b),
        Picture::File(f) => match image::load(f, w.max(h) * 2) {
            Ok(i) => crop(&i, w, h),
            Err(_) => plain(24, 28, 42),
        },
    }
}

fn crop(src: &Pixels, tw: u32, th: u32) -> Pixels {
    if src.w == 0 || src.h == 0 || tw == 0 || th == 0 {
        return Pixels { w: tw.max(1), h: th.max(1), bgra: vec![0; (tw.max(1) * th.max(1) * 4) as usize] };
    }
    let scale = (tw as f32 / src.w as f32).max(th as f32 / src.h as f32);
    let sw = (tw as f32 / scale).min(src.w as f32);
    let sh = (th as f32 / scale).min(src.h as f32);
    let ox = (src.w as f32 - sw) * 0.5;
    let oy = (src.h as f32 - sh) * 0.5;
    let mut bgra = vec![0u8; (tw * th * 4) as usize];
    for y in 0..th {
        let sy = ((oy + (y as f32 + 0.5) * sh / th as f32).floor() as u32).min(src.h - 1);
        for x in 0..tw {
            let sx = ((ox + (x as f32 + 0.5) * sw / tw as f32).floor() as u32).min(src.w - 1);
            let si = ((sy * src.w + sx) * 4) as usize;
            let di = ((y * tw + x) * 4) as usize;
            bgra[di..di + 4].copy_from_slice(&src.bgra[si..si + 4]);
        }
    }
    Pixels { w: tw, h: th, bgra }
}

pub fn set(path: &str, _x: i32, _y: i32) -> bool {
    let uri = format!("file://{path}");
    let ok1 = gsettings_set("org.gnome.desktop.background", "picture-uri", &uri);
    let ok2 = gsettings_set("org.gnome.desktop.background", "picture-uri-dark", &uri);
    ok1 || ok2
}

pub fn choices(max: usize) -> Vec<String> {
    let mut dirs = vec![std::path::PathBuf::from("/usr/share/backgrounds")];
    if let Picture::File(f) = current(0, 0) {
        if let Some(p) = Path::new(&f).parent() {
            dirs.insert(0, p.to_path_buf());
        }
    }
    if let Some(h) = home_dir() {
        dirs.push(h.join("Pictures/Wallpapers"));
        dirs.push(h.join("Pictures"));
    }
    let mut out = vec![];
    for d in dirs {
        let mut v: Vec<_> = std::fs::read_dir(&d)
            .into_iter()
            .flatten()
            .flatten()
            .map(|f| f.path())
            .filter(|p| {
                p.is_file()
                    && p.extension()
                        .is_some_and(|e| ["jpg", "jpeg", "png", "webp", "bmp"].contains(&e.to_string_lossy().to_lowercase().as_str()))
            })
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        v.sort();
        for p in v {
            if !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out.truncate(max);
    out
}
