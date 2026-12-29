//! Loading, decoding, SVG rasterising, saving, shrinking and blurring pictures (premultiplied BGRA).
use crate::Result;
use image::imageops::FilterType;
use image::DynamicImage;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pixels {
    pub w: u32,
    pub h: u32,
    /// Premultiplied BGRA.
    pub bgra: Vec<u8>,
}

impl Pixels {
    pub fn rgba(&self) -> Vec<u8> {
        self.bgra.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect()
    }
    pub fn shrink(&self, w: u32, h: u32) -> Pixels {
        let (w, h) = (w.clamp(1, self.w.max(1)), h.clamp(1, self.h.max(1)));
        let mut out = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            let (y0, y1) = (y * self.h / h, ((y + 1) * self.h / h).max(y * self.h / h + 1));
            for x in 0..w {
                let (x0, x1) = (x * self.w / w, ((x + 1) * self.w / w).max(x * self.w / w + 1));
                let mut s = [0u32; 4];
                for yy in y0..y1 {
                    for p in self.bgra[((yy * self.w + x0) * 4) as usize..((yy * self.w + x1) * 4) as usize].chunks_exact(4) {
                        for i in 0..4 {
                            s[i] += p[i] as u32;
                        }
                    }
                }
                let n = ((y1 - y0) * (x1 - x0)).max(1);
                out.extend(s.map(|v| (v / n) as u8));
            }
        }
        Pixels { w, h, bgra: out }
    }
    pub fn blur(&mut self, radius: usize) {
        let (w, h) = (self.w as usize, self.h as usize);
        if w == 0 || h == 0 || radius == 0 {
            return;
        }
        let mut tmp = vec![0u8; self.bgra.len()];
        let pass = |src: &[u8], dst: &mut [u8], n: usize, lines: usize, step: usize, line: usize| {
            for l in 0..lines {
                let at = |i: isize| l * line + (i.clamp(0, n as isize - 1) as usize) * step;
                for c in 0..4 {
                    let r = radius as isize;
                    let mut sum: u32 = (-r..=r).map(|i| src[at(i) + c] as u32).sum();
                    for i in 0..n as isize {
                        dst[at(i) + c] = (sum / (2 * r as u32 + 1)) as u8;
                        sum = sum + src[at(i + r + 1) + c] as u32 - src[at(i - r) + c] as u32;
                    }
                }
            }
        };
        for _ in 0..3 {
            pass(&self.bgra, &mut tmp, w, h, 4, w * 4);
            pass(&tmp, &mut self.bgra, h, w, w * 4, 4);
        }
    }
}

fn dynamic_to_pixels(img: DynamicImage, max: u32) -> Pixels {
    let img = if max > 0 && (img.width() > max || img.height() > max) {
        img.resize(max, max, FilterType::Triangle)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut bgra = Vec::with_capacity((w * h * 4) as usize);
    for p in rgba.pixels() {
        let a = p[3] as u16;
        let pm = |v: u8| ((v as u16 * a + 127) / 255) as u8;
        bgra.push(pm(p[2]));
        bgra.push(pm(p[1]));
        bgra.push(pm(p[0]));
        bgra.push(p[3]);
    }
    Pixels { w, h, bgra }
}

pub fn load(path: &str, max: u32) -> Result<Pixels> {
    let bytes = crate::vault::read(path).map_err(|e| e.to_string())?;
    let low = path.to_lowercase();
    if low.ends_with(".svg") || low.ends_with(".svgz") {
        return load_svg(&bytes, if max > 0 { max } else { 128 });
    }
    decode(&bytes, max)
}

pub fn load_svg(bytes: &[u8], px: u32) -> Result<Pixels> {
    let opt = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_data(bytes, &opt).map_err(|e| e.to_string())?;
    let sz = tree.size();
    let max = sz.width().max(sz.height()).max(1.0);
    let scale = px.max(16) as f32 / max;
    let w = (sz.width() * scale).round().max(1.0) as u32;
    let h = (sz.height() * scale).round().max(1.0) as u32;
    let mut pm = resvg::tiny_skia::Pixmap::new(w, h).ok_or_else(|| "cannot allocate svg pixmap".to_string())?;
    resvg::render(&tree, resvg::tiny_skia::Transform::from_scale(scale, scale), &mut pm.as_mut());
    let mut bgra = pm.take();
    for p in bgra.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    Ok(Pixels { w, h, bgra })
}

pub fn decode(bytes: &[u8], max: u32) -> Result<Pixels> {
    if bytes.starts_with(b"<svg") || bytes.starts_with(b"<?xml") {
        return load_svg(bytes, if max > 0 { max } else { 128 });
    }
    let img = image::load_from_memory(bytes).map_err(|e| e.to_string())?;
    Ok(dynamic_to_pixels(img, max))
}

pub fn png(p: &Pixels) -> Result<Vec<u8>> {
    let mut rgba = Vec::with_capacity(p.bgra.len());
    for px in p.bgra.chunks_exact(4) {
        let a = px[3];
        if a == 0 {
            rgba.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
        } else {
            let un = |v: u8| ((v as u16 * 255 + (a as u16 / 2)) / a as u16).min(255) as u8;
            rgba.extend_from_slice(&[un(px[2]), un(px[1]), un(px[0]), a]);
        }
    }
    let buf = image::RgbaImage::from_raw(p.w, p.h, rgba).ok_or_else(|| "invalid image buffer".to_string())?;
    let mut out = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(buf)
        .write_to(&mut out, image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

pub fn save_png(path: &Path, p: &Pixels) -> Result<()> {
    let data = png(p)?;
    std::fs::write(path, data).map_err(|e| e.to_string())
}

/// Invert a dark monochrome tray icon so it reads clearly on dark glass. Returns `None` if already bright or colourful.
pub fn for_dark(p: &Pixels) -> Option<Pixels> {
    let mut total = 0u64;
    let mut lum_sum = 0u64;
    let mut sat_sum = 0u64;
    for px in p.bgra.chunks_exact(4) {
        let a = px[3] as u64;
        if a < 24 {
            continue;
        }
        let b = (px[0] as u64 * 255 / a).min(255);
        let g = (px[1] as u64 * 255 / a).min(255);
        let r = (px[2] as u64 * 255 / a).min(255);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        lum_sum += (r * 299 + g * 587 + b * 114) / 1000;
        sat_sum += max - min;
        total += 1;
    }
    if total == 0 || lum_sum / total > 80 || sat_sum / total > 35 {
        return None;
    }
    let mut bgra = p.bgra.clone();
    for px in bgra.chunks_exact_mut(4) {
        let a = px[3];
        px[0] = a.saturating_sub(px[0]);
        px[1] = a.saturating_sub(px[1]);
        px[2] = a.saturating_sub(px[2]);
    }
    Some(Pixels { w: p.w, h: p.h, bgra })
}

/// Invert a light monochrome tray icon so it reads clearly on light glass. Returns `None` if already dark or colourful.
pub fn for_light(p: &Pixels) -> Option<Pixels> {
    let mut total = 0u64;
    let mut lum_sum = 0u64;
    let mut sat_sum = 0u64;
    for px in p.bgra.chunks_exact(4) {
        let a = px[3] as u64;
        if a < 24 {
            continue;
        }
        let b = (px[0] as u64 * 255 / a).min(255);
        let g = (px[1] as u64 * 255 / a).min(255);
        let r = (px[2] as u64 * 255 / a).min(255);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        lum_sum += (r * 299 + g * 587 + b * 114) / 1000;
        sat_sum += max - min;
        total += 1;
    }
    if total == 0 || lum_sum / total < 190 || sat_sum / total > 35 {
        return None;
    }
    let mut bgra = p.bgra.clone();
    for px in bgra.chunks_exact_mut(4) {
        let a = px[3];
        px[0] = a.saturating_sub(px[0]);
        px[1] = a.saturating_sub(px[1]);
        px[2] = a.saturating_sub(px[2]);
    }
    Some(Pixels { w: p.w, h: p.h, bgra })
}

/// Round off the corners of a full-square icon (e.g. games) smoothly.
pub fn round_off(mut p: Pixels) -> Pixels {
    let (w, h) = (p.w as usize, p.h as usize);
    if w < 8 || h < 8 {
        return p;
    }
    // Only round off icons whose four corners are mostly opaque.
    let corners = [(1, 1), (w - 2, 1), (1, h - 2), (w - 2, h - 2)];
    if !corners.iter().all(|&(x, y)| p.bgra[(y * w + x) * 4 + 3] > 200) {
        return p;
    }
    let r = (w.min(h) as f32 * 0.22).max(2.0);
    let (fw, fh) = (w as f32, h as f32);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let dx = (r - fx).max(0.0).max(fx - (fw - r));
            let dy = (r - fy).max(0.0).max(fy - (fh - r));
            if dx > 0.0 && dy > 0.0 {
                let d = dx.hypot(dy) - r;
                if d > -0.5 {
                    let cov = (0.5 - d).clamp(0.0, 1.0);
                    let i = (y * w + x) * 4;
                    for c in 0..4 {
                        p.bgra[i + c] = (p.bgra[i + c] as f32 * cov).round() as u8;
                    }
                }
            }
        }
    }
    p
}

pub fn trim(p: Pixels) -> Pixels {
    let (w, h) = (p.w as usize, p.h as usize);
    let on = |x: usize, y: usize| p.bgra[(y * w + x) * 4 + 3] > 12;
    let (mut x0, mut y0, mut x1, mut y1) = (w, h, 0, 0);
    for y in 0..h {
        for x in 0..w {
            if on(x, y) {
                (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x + 1), y1.max(y + 1));
            }
        }
    }
    if x1 <= x0 {
        return p;
    }
    let s = (x1 - x0).max(y1 - y0);
    if s * 100 >= w.max(h) * 92 {
        return p;
    }
    let (cx, cy) = (x0 + x1, y0 + y1);
    let mut out = vec![0u8; s * s * 4];
    for y in 0..s {
        for x in 0..s {
            let (sx, sy) = (((cx + 2 * x) as isize - s as isize) / 2, ((cy + 2 * y) as isize - s as isize) / 2);
            if sx >= 0 && sy >= 0 && (sx as usize) < w && (sy as usize) < h {
                let i = (sy as usize * w + sx as usize) * 4;
                out[(y * s + x) * 4..][..4].copy_from_slice(&p.bgra[i..i + 4]);
            }
        }
    }
    Pixels { w: s as u32, h: s as u32, bgra: out }
}
