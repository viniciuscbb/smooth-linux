//! Real-time X11 live behind-the-window backdrop capture via XComposite (`NameWindowPixmap`).
//!
//! Captures only the visible non-Smooth windows overlapping the active glass regions on the
//! current virtual desktop, composites them at quarter resolution over the monitor's unblurred
//! wallpaper, applies a fast separable Gaussian-like frosted blur + Acrylic saturation boost,
//! and skips delivery when the blurred region hash is unchanged.
use crate::image::Pixels;
use crate::util::Monitor;
use x11rb::connection::Connection;
use x11rb::protocol::composite;
use x11rb::protocol::xproto::{self, Atom, AtomEnum, ConnectionExt as _, ImageFormat, MapState};
use x11rb::rust_connection::RustConnection;

const SCALE: i32 = 4;
const BLUR_RADIUS: usize = 4;
const ROI_PAD_PX: i32 = 36;

struct Atoms {
    client_list: Atom,
    current_desktop: Atom,
    wm_desktop: Atom,
    wm_state: Atom,
    state_hidden: Atom,
    wm_type: Atom,
    type_dock: Atom,
    type_desktop: Atom,
    wm_pid: Atom,
}

impl Atoms {
    fn intern(conn: &RustConnection) -> Option<Self> {
        let a = |name: &[u8]| conn.intern_atom(false, name).ok()?.reply().ok().map(|r| r.atom);
        Some(Self {
            client_list: a(b"_NET_CLIENT_LIST_STACKING").or_else(|| a(b"_NET_CLIENT_LIST"))?,
            current_desktop: a(b"_NET_CURRENT_DESKTOP").unwrap_or(0),
            wm_desktop: a(b"_NET_WM_DESKTOP").unwrap_or(0),
            wm_state: a(b"_NET_WM_STATE").unwrap_or(0),
            state_hidden: a(b"_NET_WM_STATE_HIDDEN").unwrap_or(0),
            wm_type: a(b"_NET_WM_WINDOW_TYPE").unwrap_or(0),
            type_dock: a(b"_NET_WM_WINDOW_TYPE_DOCK").unwrap_or(0),
            type_desktop: a(b"_NET_WM_WINDOW_TYPE_DESKTOP").unwrap_or(0),
            wm_pid: a(b"_NET_WM_PID").unwrap_or(0),
        })
    }
}

struct XLive {
    conn: RustConnection,
    root: u32,
    atoms: Atoms,
}

pub struct LiveCapturer {
    x: Option<XLive>,
    blur_tmp: Vec<u8>,
}

impl Default for LiveCapturer {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveCapturer {
    pub fn new() -> Self {
        Self { x: None, blur_tmp: Vec::new() }
    }

    fn ensure(&mut self) -> Option<&XLive> {
        if self.x.is_none() && std::env::var_os("DISPLAY").is_some() {
            let (conn, screen_num) = RustConnection::connect(None).ok()?;
            composite::query_version(&conn, 0, 4).ok()?.reply().ok()?;
            let root = conn.setup().roots[screen_num].root;
            let atoms = Atoms::intern(&conn)?;
            self.x = Some(XLive { conn, root, atoms });
        }
        self.x.as_ref()
    }

    /// Capture, composite, blur, and saturate the **entire monitor** behind Smooth so newly opened
    /// panels anywhere on screen immediately show the true blurred live desktop on frame 1 (never
    /// flashing an uncaptured wallpaper region).
    ///
    /// Returns `(blurred_quarter_res_pixels, full_screen_hash, visible_roi_hash)` so callers can
    /// skip unchanged frames and silently refresh off-ROI pixels without waking the compositor.
    pub fn capture(
        &mut self,
        m: &Monitor,
        regions: &[(i32, i32, u32, u32)],
        base_wall: Option<&Pixels>,
        dark: bool,
    ) -> Option<(Pixels, u64, u64)> {
        if m.w <= 0 || m.h <= 0 {
            return None;
        }
        let cw = ((m.w + SCALE - 1) / SCALE).max(1) as usize;
        let ch = ((m.h + SCALE - 1) / SCALE).max(1) as usize;

        // Ensure XComposite is alive before producing a live backdrop — never emit a raw wallpaper
        // fallback when X11 capture isn't available.
        let ok = if let Some(xl) = self.ensure() {
            let mut canvas = init_canvas(cw, ch, base_wall, dark);
            let captured = composite_windows(xl, m, (0, 0, m.w, m.h), &mut canvas, cw, ch);
            if !captured {
                self.x = None;
                return None;
            }
            blur_full_buf(&mut canvas, &mut self.blur_tmp, cw, ch, BLUR_RADIUS);
            let sat = if dark { 1.55 } else { 1.35 };
            saturate_bgra_subrect(&mut canvas, cw, ch, 0, 0, cw, ch, sat);
            let full_hash = fnv1a_subrect(&canvas, cw, 0, 0, cw, ch);
            let roi_hash = if let Some((rx0, ry0, rx1, ry1)) = roi_union(regions, m.w, m.h, ROI_PAD_PX) {
                let qx0 = ((rx0 / SCALE) as usize).min(cw);
                let qy0 = ((ry0 / SCALE) as usize).min(ch);
                let qx1 = (((rx1 + SCALE - 1) / SCALE) as usize).min(cw);
                let qy1 = (((ry1 + SCALE - 1) / SCALE) as usize).min(ch);
                fnv1a_subrect(&canvas, cw, qx0, qy0, qx1, qy1)
            } else {
                full_hash
            };
            Some((Pixels { w: cw as u32, h: ch as u32, bgra: canvas }, full_hash, roi_hash))
        } else {
            None
        };
        ok
    }
}

fn init_canvas(cw: usize, ch: usize, base: Option<&Pixels>, dark: bool) -> Vec<u8> {
    if let Some(w) = base {
        if w.w as usize == cw && w.h as usize == ch && w.bgra.len() == cw * ch * 4 {
            return w.bgra.clone();
        }
        if w.w > 0 && w.h > 0 && w.bgra.len() == (w.w * w.h * 4) as usize {
            let mut out = vec![0u8; cw * ch * 4];
            for y in 0..ch {
                let sy = (y * w.h as usize / ch).min(w.h as usize - 1);
                for x in 0..cw {
                    let sx = (x * w.w as usize / cw).min(w.w as usize - 1);
                    let si = (sy * w.w as usize + sx) * 4;
                    let di = (y * cw + x) * 4;
                    out[di..di + 4].copy_from_slice(&w.bgra[si..si + 4]);
                }
            }
            return out;
        }
    }
    let px = if dark { [32u8, 26, 22, 255] } else { [238u8, 236, 232, 255] };
    px.repeat(cw * ch)
}

fn prop_u32_vec(conn: &RustConnection, win: u32, prop: Atom) -> Option<Vec<u32>> {
    if prop == 0 {
        return Some(vec![]);
    }
    let r = conn.get_property(false, win, prop, AtomEnum::ANY, 0, 1024).ok()?.reply().ok()?;
    Some(r.value32().map(|it| it.collect()).unwrap_or_default())
}

struct Candidate {
    wid: u32,
    wx: i32,
    wy: i32,
    ww: i32,
    wh: i32,
    ix0: i32,
    iy0: i32,
    ix1: i32,
    iy1: i32,
    depth: u8,
}

fn composite_windows(
    xl: &XLive,
    m: &Monitor,
    roi: (i32, i32, i32, i32),
    canvas: &mut [u8],
    cw: usize,
    ch: usize,
) -> bool {
    let Some(wins) = prop_u32_vec(&xl.conn, xl.root, xl.atoms.client_list) else {
        return false;
    };
    let cur_desk = prop_u32_vec(&xl.conn, xl.root, xl.atoms.current_desktop)
        .and_then(|v| v.first().copied());
    let my_pid = std::process::id();
    let (grx0, gry0, grx1, gry1) = (m.x + roi.0, m.y + roi.1, m.x + roi.2, m.y + roi.3);

    // Walk top-to-bottom so we can occlusion-cull everything behind a fully covering opaque window.
    let mut visible: Vec<Candidate> = Vec::with_capacity(6);
    for &wid in wins.iter().rev() {
        if visible.len() >= 8 {
            break;
        }
        if xl.atoms.wm_pid != 0 {
            if prop_u32_vec(&xl.conn, wid, xl.atoms.wm_pid).and_then(|v| v.first().copied()) == Some(my_pid) {
                continue;
            }
        }
        if let Some(cd) = cur_desk {
            if let Some(wd) = prop_u32_vec(&xl.conn, wid, xl.atoms.wm_desktop).and_then(|v| v.first().copied()) {
                if wd != cd && wd != 0xFFFF_FFFF {
                    continue;
                }
            }
        }
        if xl.atoms.state_hidden != 0 {
            if prop_u32_vec(&xl.conn, wid, xl.atoms.wm_state)
                .is_some_and(|st| st.contains(&xl.atoms.state_hidden))
            {
                continue;
            }
        }
        let wtypes = prop_u32_vec(&xl.conn, wid, xl.atoms.wm_type).unwrap_or_default();
        if xl.atoms.type_dock != 0 && wtypes.contains(&xl.atoms.type_dock) {
            continue;
        }
        let Ok(Ok(attr)) = xl.conn.get_window_attributes(wid).map(|c| c.reply()) else { continue };
        if attr.map_state != MapState::VIEWABLE {
            continue;
        }
        let Ok(Ok(geom)) = xl.conn.get_geometry(wid).map(|c| c.reply()) else { continue };
        if xl.atoms.type_desktop != 0 && wtypes.contains(&xl.atoms.type_desktop) && geom.depth < 32 {
            continue;
        }
        let Ok(Ok(tr)) = xl.conn.translate_coordinates(wid, xl.root, 0, 0).map(|c| c.reply()) else { continue };
        let (wx, wy, ww, wh) = (tr.dst_x as i32, tr.dst_y as i32, geom.width as i32, geom.height as i32);
        let ix0 = wx.max(grx0);
        let iy0 = wy.max(gry0);
        let ix1 = (wx + ww).min(grx1);
        let iy1 = (wy + wh).min(gry1);
        if ix1 <= ix0 || iy1 <= iy0 {
            continue;
        }
        let covers_all = geom.depth == 24 && ix0 <= grx0 && iy0 <= gry0 && ix1 >= grx1 && iy1 >= gry1;
        visible.push(Candidate { wid, wx, wy, ww, wh, ix0, iy0, ix1, iy1, depth: geom.depth });
        if covers_all {
            break;
        }
    }

    // Paint bottom-to-top onto quarter-resolution canvas.
    for c in visible.into_iter().rev() {
        let sx = (c.ix0 - c.wx).clamp(0, c.ww.saturating_sub(1));
        let sy = (c.iy0 - c.wy).clamp(0, c.wh.saturating_sub(1));
        let sw = (c.ix1 - c.ix0).min(c.ww - sx);
        let sh = (c.iy1 - c.iy0).min(c.wh - sy);
        if sw <= 0 || sh <= 0 {
            continue;
        }
        let Ok(pixmap) = xl.conn.generate_id() else { continue };
        let named = composite::name_window_pixmap(&xl.conn, c.wid, pixmap)
            .ok()
            .and_then(|ck| ck.check().ok())
            .is_some();
        let drawable = if named { pixmap } else { c.wid };
        let img = xl
            .conn
            .get_image(ImageFormat::Z_PIXMAP, drawable, sx as i16, sy as i16, sw as u16, sh as u16, !0)
            .ok()
            .and_then(|ck| ck.reply().ok());
        if named {
            let _ = xproto::free_pixmap(&xl.conn, pixmap);
        }
        let Some(img) = img else { continue };
        if img.depth < 24 || img.data.len() < (sw as usize) * (sh as usize) * 4 {
            continue;
        }
        let alpha_blend = c.depth >= 32 && img.depth >= 32;
        let sw_u = sw as usize;
        let sh_u = sh as usize;
        let lx0 = (c.ix0 - m.x).max(0);
        let ly0 = (c.iy0 - m.y).max(0);
        let lx1 = (c.ix1 - m.x).min(m.w);
        let ly1 = (c.iy1 - m.y).min(m.h);
        let qx0 = (lx0 / SCALE).max(0) as usize;
        let qy0 = (ly0 / SCALE).max(0) as usize;
        let qx1 = ((lx1 + SCALE - 1) / SCALE).min(cw as i32) as usize;
        let qy1 = ((ly1 + SCALE - 1) / SCALE).min(ch as i32) as usize;

        for qy in qy0..qy1 {
            let py = qy as i32 * SCALE;
            let sy0 = (py - ly0).clamp(0, sh - 1) as usize;
            let sy1 = (sy0 + 2).min(sh_u - 1);
            let row0 = sy0 * sw_u;
            let row1 = sy1 * sw_u;
            for qx in qx0..qx1 {
                let px = qx as i32 * SCALE;
                let sx0 = (px - lx0).clamp(0, sw - 1) as usize;
                let sx1 = (sx0 + 2).min(sw_u - 1);
                let i00 = (row0 + sx0) * 4;
                let i10 = (row0 + sx1) * 4;
                let i01 = (row1 + sx0) * 4;
                let i11 = (row1 + sx1) * 4;
                let b = ((img.data[i00] as u32 + img.data[i10] as u32 + img.data[i01] as u32 + img.data[i11] as u32 + 2) >> 2) as u8;
                let g = ((img.data[i00 + 1] as u32 + img.data[i10 + 1] as u32 + img.data[i01 + 1] as u32 + img.data[i11 + 1] as u32 + 2) >> 2) as u8;
                let r = ((img.data[i00 + 2] as u32 + img.data[i10 + 2] as u32 + img.data[i01 + 2] as u32 + img.data[i11 + 2] as u32 + 2) >> 2) as u8;
                let di = (qy * cw + qx) * 4;
                if !alpha_blend {
                    canvas[di] = b;
                    canvas[di + 1] = g;
                    canvas[di + 2] = r;
                    canvas[di + 3] = 255;
                } else {
                    let a = ((img.data[i00 + 3] as u32 + img.data[i10 + 3] as u32 + img.data[i01 + 3] as u32 + img.data[i11 + 3] as u32 + 2) >> 2) as u16;
                    if a >= 254 {
                        canvas[di] = b;
                        canvas[di + 1] = g;
                        canvas[di + 2] = r;
                        canvas[di + 3] = 255;
                    } else if a > 0 {
                        let inv = 255 - a;
                        canvas[di] = (b as u16 + (canvas[di] as u16 * inv + 127) / 255).min(255) as u8;
                        canvas[di + 1] = (g as u16 + (canvas[di + 1] as u16 * inv + 127) / 255).min(255) as u8;
                        canvas[di + 2] = (r as u16 + (canvas[di + 2] as u16 * inv + 127) / 255).min(255) as u8;
                        canvas[di + 3] = 255;
                    }
                }
            }
        }
    }
    true
}

/// Union bounding box `(x0, y0, x1, y1)` of all monitor-local rects, padded and clamped to `w × h`.
pub(crate) fn roi_union(regions: &[(i32, i32, u32, u32)], w: i32, h: i32, pad: i32) -> Option<(i32, i32, i32, i32)> {
    let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for &(rx, ry, rw, rh) in regions {
        if rw == 0 || rh == 0 {
            continue;
        }
        x0 = x0.min(rx);
        y0 = y0.min(ry);
        x1 = x1.max(rx + rw as i32);
        y1 = y1.max(ry + rh as i32);
    }
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let x0 = (x0 - pad).clamp(0, w);
    let y0 = (y0 - pad).clamp(0, h);
    let x1 = (x1 + pad).clamp(0, w);
    let y1 = (y1 + pad).clamp(0, h);
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1, y1))
}

/// Fast zero-allocation 3-pass separable box blur across an entire `w × h` BGRA buffer using
/// fixed-point reciprocal multiplication instead of integer division.
fn blur_full_buf(buf: &mut [u8], tmp: &mut Vec<u8>, w: usize, h: usize, radius: usize) {
    if w == 0 || h == 0 || radius == 0 || buf.len() < w * h * 4 {
        return;
    }
    let bytes = w * h * 4;
    if tmp.len() < bytes {
        tmp.resize(bytes, 0);
    }
    let tmp_slice = &mut tmp[..bytes];
    let r = radius as isize;
    let mult = (1u64 << 24) / (2 * radius + 1) as u64;
    let stride = w * 4;

    let pass_h = |src: &[u8], dst: &mut [u8]| {
        for y in 0..h {
            let row = y * stride;
            let mut acc = [0u32; 4];
            for dx in -r..=r {
                let x = dx.clamp(0, w as isize - 1) as usize;
                let i = row + x * 4;
                acc[0] += src[i] as u32;
                acc[1] += src[i + 1] as u32;
                acc[2] += src[i + 2] as u32;
                acc[3] += src[i + 3] as u32;
            }
            for x in 0..w {
                let o = row + x * 4;
                dst[o] = ((acc[0] as u64 * mult + (1 << 23)) >> 24).min(255) as u8;
                dst[o + 1] = ((acc[1] as u64 * mult + (1 << 23)) >> 24).min(255) as u8;
                dst[o + 2] = ((acc[2] as u64 * mult + (1 << 23)) >> 24).min(255) as u8;
                dst[o + 3] = ((acc[3] as u64 * mult + (1 << 23)) >> 24).min(255) as u8;
                let xo = (x as isize - r).max(0) as usize;
                let xi = (x + radius + 1).min(w - 1);
                let io = row + xo * 4;
                let ii = row + xi * 4;
                acc[0] = acc[0] + src[ii] as u32 - src[io] as u32;
                acc[1] = acc[1] + src[ii + 1] as u32 - src[io + 1] as u32;
                acc[2] = acc[2] + src[ii + 2] as u32 - src[io + 2] as u32;
                acc[3] = acc[3] + src[ii + 3] as u32 - src[io + 3] as u32;
            }
        }
    };

    let pass_v = |src: &[u8], dst: &mut [u8]| {
        for x in 0..w {
            let col = x * 4;
            let mut acc = [0u32; 4];
            for dy in -r..=r {
                let y = dy.clamp(0, h as isize - 1) as usize;
                let i = y * stride + col;
                acc[0] += src[i] as u32;
                acc[1] += src[i + 1] as u32;
                acc[2] += src[i + 2] as u32;
                acc[3] += src[i + 3] as u32;
            }
            for y in 0..h {
                let o = y * stride + col;
                dst[o] = ((acc[0] as u64 * mult + (1 << 23)) >> 24).min(255) as u8;
                dst[o + 1] = ((acc[1] as u64 * mult + (1 << 23)) >> 24).min(255) as u8;
                dst[o + 2] = ((acc[2] as u64 * mult + (1 << 23)) >> 24).min(255) as u8;
                dst[o + 3] = ((acc[3] as u64 * mult + (1 << 23)) >> 24).min(255) as u8;
                let yo = (y as isize - r).max(0) as usize;
                let yi = (y + radius + 1).min(h - 1);
                let io = yo * stride + col;
                let ii = yi * stride + col;
                acc[0] = acc[0] + src[ii] as u32 - src[io] as u32;
                acc[1] = acc[1] + src[ii + 1] as u32 - src[io + 1] as u32;
                acc[2] = acc[2] + src[ii + 2] as u32 - src[io + 2] as u32;
                acc[3] = acc[3] + src[ii + 3] as u32 - src[io + 3] as u32;
            }
        }
    };

    for _ in 0..3 {
        pass_h(buf, tmp_slice);
        pass_v(tmp_slice, buf);
    }
}

/// Fast 3-pass separable box blur limited strictly to `[x0..x1) × [y0..y1)` of a `w × h` BGRA buffer.
#[cfg(test)]
pub(crate) fn blur_subrect(buf: &mut [u8], w: usize, h: usize, x0: usize, y0: usize, x1: usize, y1: usize, radius: usize) {
    let (x0, y0, x1, y1) = (x0.min(w), y0.min(h), x1.min(w), y1.min(h));
    if x1 <= x0 || y1 <= y0 || radius == 0 {
        return;
    }
    let rw = x1 - x0;
    let rh = y1 - y0;
    let mut sub = vec![0u8; rw * rh * 4];
    for y in 0..rh {
        let so = ((y0 + y) * w + x0) * 4;
        let doff = y * rw * 4;
        sub[doff..doff + rw * 4].copy_from_slice(&buf[so..so + rw * 4]);
    }
    let mut tmp = vec![0u8; sub.len()];
    let r = radius as isize;
    let div = (2 * radius + 1) as u32;
    let pass_h = |src: &[u8], dst: &mut [u8]| {
        for y in 0..rh {
            let row = y * rw * 4;
            let mut acc = [0u32; 4];
            for dx in -r..=r {
                let x = dx.clamp(0, rw as isize - 1) as usize;
                let i = row + x * 4;
                for c in 0..4 {
                    acc[c] += src[i + c] as u32;
                }
            }
            for x in 0..rw {
                let o = row + x * 4;
                for c in 0..4 {
                    dst[o + c] = (acc[c] / div) as u8;
                }
                let xo = (x as isize - r).max(0) as usize;
                let xi = (x + radius + 1).min(rw - 1);
                let io = row + xo * 4;
                let ii = row + xi * 4;
                for c in 0..4 {
                    acc[c] = acc[c] + src[ii + c] as u32 - src[io + c] as u32;
                }
            }
        }
    };
    let pass_v = |src: &[u8], dst: &mut [u8]| {
        let stride = rw * 4;
        for x in 0..rw {
            let col = x * 4;
            let mut acc = [0u32; 4];
            for dy in -r..=r {
                let y = dy.clamp(0, rh as isize - 1) as usize;
                let i = y * stride + col;
                for c in 0..4 {
                    acc[c] += src[i + c] as u32;
                }
            }
            for y in 0..rh {
                let o = y * stride + col;
                for c in 0..4 {
                    dst[o + c] = (acc[c] / div) as u8;
                }
                let yo = (y as isize - r).max(0) as usize;
                let yi = (y + radius + 1).min(rh - 1);
                let io = yo * stride + col;
                let ii = yi * stride + col;
                for c in 0..4 {
                    acc[c] = acc[c] + src[ii + c] as u32 - src[io + c] as u32;
                }
            }
        }
    };
    for _ in 0..3 {
        pass_h(&sub, &mut tmp);
        pass_v(&tmp, &mut sub);
    }
    for y in 0..rh {
        let so = y * rw * 4;
        let doff = ((y0 + y) * w + x0) * 4;
        buf[doff..doff + rw * 4].copy_from_slice(&sub[so..so + rw * 4]);
    }
}

pub(crate) fn saturate_bgra_subrect(buf: &mut [u8], w: usize, h: usize, x0: usize, y0: usize, x1: usize, y1: usize, amount: f32) {
    let (x0, y0, x1, y1) = (x0.min(w), y0.min(h), x1.min(w), y1.min(h));
    for y in y0..y1 {
        let row = &mut buf[(y * w + x0) * 4..(y * w + x1) * 4];
        for px in row.chunks_exact_mut(4) {
            let b = px[0] as f32;
            let g = px[1] as f32;
            let r = px[2] as f32;
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            px[0] = (luma + (b - luma) * amount).round().clamp(0.0, 255.0) as u8;
            px[1] = (luma + (g - luma) * amount).round().clamp(0.0, 255.0) as u8;
            px[2] = (luma + (r - luma) * amount).round().clamp(0.0, 255.0) as u8;
        }
    }
}

pub(crate) fn fnv1a_subrect(buf: &[u8], w: usize, x0: usize, y0: usize, x1: usize, y1: usize) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for y in (y0..y1).step_by(2) {
        let row = &buf[(y * w + x0) * 4..(y * w + x1) * 4];
        for px in row.chunks_exact(8) {
            let v = u64::from_le_bytes([px[0], px[1], px[2], px[3], px[4], px[5], px[6], px[7]]);
            h ^= v;
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roi_union_pads_and_clamps() {
        assert_eq!(roi_union(&[(100, 200, 300, 50), (420, 210, 100, 40)], 1920, 1080, 20), Some((80, 180, 540, 270)));
        assert_eq!(roi_union(&[(0, 1040, 1920, 40)], 1920, 1080, 36), Some((0, 1004, 1920, 1080)));
        assert_eq!(roi_union(&[], 1920, 1080, 20), None);
    }

    #[test]
    fn blur_and_hash_detect_live_changes() {
        let (w, h) = (32, 32);
        let mut a = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                a[i..i + 4].copy_from_slice(if x < 16 { &[20, 40, 200, 255] } else { &[220, 180, 30, 255] });
            }
        }
        let mut b = a.clone();
        blur_subrect(&mut a, w, h, 4, 4, 28, 28, 3);
        saturate_bgra_subrect(&mut a, w, h, 4, 4, 28, 28, 1.4);
        // Center seam must now be blended smoothly instead of hard step.
        let mid = (16 * w + 16) * 4;
        assert!(a[mid] > 40 && a[mid + 2] > 60, "expected blended seam pixel, got {:?}", &a[mid..mid + 4]);
        let ha = fnv1a_subrect(&a, w, 4, 4, 28, 28);
        let hb = fnv1a_subrect(&b, w, 4, 4, 28, 28);
        assert_ne!(ha, hb);
        blur_subrect(&mut b, w, h, 4, 4, 28, 28, 3);
        saturate_bgra_subrect(&mut b, w, h, 4, 4, 28, 28, 1.4);
        assert_eq!(ha, fnv1a_subrect(&b, w, 4, 4, 28, 28));
    }

    #[test]
    fn full_buf_blur_blurs_entire_monitor_not_only_dock_roi() {
        let (w, h) = (64, 36);
        let mut buf = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                // Sharp vertical split across the entire canvas (top & bottom)
                buf[i..i + 4].copy_from_slice(if x < 32 { &[10, 20, 220, 255] } else { &[220, 200, 10, 255] });
            }
        }
        let mut tmp = Vec::new();
        blur_full_buf(&mut buf, &mut tmp, w, h, BLUR_RADIUS);
        // Upper region (where panels open, far above the dock) must also be smoothly blurred.
        let top_mid = (6 * w + 32) * 4;
        assert!(buf[top_mid] > 50 && buf[top_mid + 2] > 50, "expected upper screen seam to be blurred, got {:?}", &buf[top_mid..top_mid + 4]);
    }
}
