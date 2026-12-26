//! GNOME / Zorin OS wallpaper reading, listing, cropping and changing.
use crate::image::{self, Pixels};
use crate::util::{gsettings_get, gsettings_set, home_dir, system_look};
use std::path::Path;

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

pub fn current(_x: i32, _y: i32) -> Picture {
    let key = if system_look().dark { "picture-uri-dark" } else { "picture-uri" };
    let uri = gsettings_get("org.gnome.desktop.background", key)
        .or_else(|| gsettings_get("org.gnome.desktop.background", "picture-uri"))
        .unwrap_or_default();
    let path = percent_decode(uri.strip_prefix("file://").unwrap_or(&uri));
    if !path.is_empty() && Path::new(&path).is_file() {
        return Picture::File(path);
    }
    // Fallback to Zorin default wallpapers if present
    for fallback in ["/usr/share/backgrounds/Zorin-Dark.jpg", "/usr/share/backgrounds/Zorin.jpg"] {
        if Path::new(fallback).is_file() {
            return Picture::File(fallback.into());
        }
    }
    Picture::Colour(24, 28, 42)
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

pub fn set(path: &str) -> bool {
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
