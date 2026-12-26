//! Live window thumbnails on X11 via XComposite (`NameWindowPixmap` + downscaled `GetImage`).
//! Falls back gracefully to nothing when running headless (`--render`) or for unmapped windows.
use crate::painter::Bitmap;
use smooth_shapes::Rect;
use std::collections::HashMap;
use std::rc::Rc;
use x11rb::connection::Connection;
use x11rb::protocol::composite::{self, Redirect};
use x11rb::protocol::xproto::{self, ConnectionExt as _, ImageFormat};
use x11rb::rust_connection::RustConnection;

pub struct Thumbs {
    _win: isize,
    conn: Option<RustConnection>,
    shown: Vec<(isize, Rect, f32)>,
    cache: HashMap<isize, (Rc<Bitmap>, std::time::Instant)>,
}

impl Thumbs {
    pub fn new(win: isize) -> Thumbs {
        let conn = if std::env::var_os("DISPLAY").is_some() {
            RustConnection::connect(None).ok().and_then(|(c, _)| {
                composite::query_version(&c, 0, 4).ok()?.reply().ok()?;
                Some(c)
            })
        } else {
            None
        };
        Thumbs { _win: win, conn, shown: vec![], cache: HashMap::new() }
    }
    pub fn show(&mut self, list: &[(isize, Rect)], radius: f32) {
        self.shown = list.iter().map(|&(src, r)| (src, r, radius)).collect();
        let active: Vec<isize> = list.iter().map(|&(s, _)| s).collect();
        self.cache.retain(|k, _| active.contains(k));
    }
    /// Re-establish XComposite connection after a graphics/display reset.
    pub fn recover(&mut self) {
        self.cache.clear();
        if self.conn.is_none() && std::env::var_os("DISPLAY").is_some() {
            self.conn = RustConnection::connect(None).ok().and_then(|(c, _)| {
                composite::query_version(&c, 0, 4).ok()?.reply().ok()?;
                Some(c)
            });
        }
    }
    /// True while XComposite is connected (or running headless).
    pub fn healthy(&self) -> bool {
        self.conn.is_some() || std::env::var_os("DISPLAY").is_none()
    }
    /// Whether `list` is the exact set of thumbnails currently shown.
    pub fn shows(&self, list: &[(isize, Rect)]) -> bool {
        self.shown.len() == list.len()
            && self
                .shown
                .iter()
                .zip(list)
                .all(|((a, ra, _), (b, rb))| a == b && (ra.x - rb.x).abs() < 0.5 && (ra.y - rb.y).abs() < 0.5 && (ra.w - rb.w).abs() < 0.5 && (ra.h - rb.h).abs() < 0.5)
    }
    /// Whether at least one window in `list` currently has a cached/live thumbnail.
    pub fn any(&self, list: &[(isize, Rect)]) -> bool {
        !list.is_empty() && list.iter().any(|(src, _)| self.shown.iter().any(|(s, _, _)| s == src))
    }
    pub fn clear(&mut self) {
        self.shown.clear();
        self.cache.clear();
    }
    /// Snapshot a window's pixels for drawing into preview cards or Alt+Tab.
    pub fn capture(&mut self, src: isize, max_w: u32, max_h: u32) -> Option<Rc<Bitmap>> {
        if let Some((b, ts)) = self.cache.get(&src) {
            if ts.elapsed().as_millis() < 350 {
                return Some(b.clone());
            }
        }
        let conn = self.conn.as_ref()?;
        let wid = src as u32;
        if wid == 0 {
            return None;
        }
        let _ = composite::redirect_window(conn, wid, Redirect::AUTOMATIC);
        let geom = conn.get_geometry(wid).ok()?.reply().ok()?;
        let (sw, sh) = (geom.width as u32, geom.height as u32);
        if sw == 0 || sh == 0 {
            return None;
        }
        let pixmap = conn.generate_id().ok()?;
        let ok = composite::name_window_pixmap(conn, wid, pixmap).ok()?.check().is_ok();
        let target_drawable = if ok { pixmap } else { wid };
        let img = conn.get_image(ImageFormat::Z_PIXMAP, target_drawable, 0, 0, sw as u16, sh as u16, !0).ok()?.reply().ok();
        if ok {
            let _ = xproto::free_pixmap(conn, pixmap);
        }
        let img = img?;
        if img.depth < 24 || img.data.len() < (sw * sh * 4) as usize {
            return None;
        }
        let k = (max_w as f32 / sw as f32).min(max_h as f32 / sh as f32).min(1.0);
        let dw = ((sw as f32 * k).round() as u32).max(1);
        let dh = ((sh as f32 * k).round() as u32).max(1);
        let mut bgra = vec![0u8; (dw * dh * 4) as usize];
        for y in 0..dh {
            let sy = ((y as u64 * sh as u64) / dh as u64) as u32;
            for x in 0..dw {
                let sx = ((x as u64 * sw as u64) / dw as u64) as u32;
                let si = ((sy * sw + sx) * 4) as usize;
                let di = ((y * dw + x) * 4) as usize;
                bgra[di] = img.data[si];
                bgra[di + 1] = img.data[si + 1];
                bgra[di + 2] = img.data[si + 2];
                bgra[di + 3] = 255;
            }
        }
        let bmp = Bitmap::new(dw, dh, bgra);
        self.cache.insert(src, (bmp.clone(), std::time::Instant::now()));
        Some(bmp)
    }
    pub fn items(&self) -> &[(isize, Rect, f32)] {
        &self.shown
    }
}

impl Drop for Thumbs {
    fn drop(&mut self) {
        self.clear();
    }
}
