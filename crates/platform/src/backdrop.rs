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
use x11rb::protocol::shm;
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
    state_fullscreen: Atom,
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
            state_fullscreen: a(b"_NET_WM_STATE_FULLSCREEN").unwrap_or(0),
            wm_type: a(b"_NET_WM_WINDOW_TYPE").unwrap_or(0),
            type_dock: a(b"_NET_WM_WINDOW_TYPE_DOCK").unwrap_or(0),
            type_desktop: a(b"_NET_WM_WINDOW_TYPE_DESKTOP").unwrap_or(0),
            wm_pid: a(b"_NET_WM_PID").unwrap_or(0),
        })
    }
}

struct ShmGet {
    seg: u32,
    ptr: *mut u8,
    cap: usize,
}

unsafe impl Send for ShmGet {}

impl ShmGet {
    const fn empty() -> Self {
        Self { seg: 0, ptr: std::ptr::null_mut(), cap: 0 }
    }
    fn detach(&mut self, conn: &RustConnection) {
        if self.seg != 0 {
            let _ = shm::detach(conn, self.seg);
            self.seg = 0;
        }
        if !self.ptr.is_null() {
            unsafe {
                libc::shmdt(self.ptr as *const libc::c_void);
            }
            self.ptr = std::ptr::null_mut();
        }
        self.cap = 0;
    }
    fn ensure(&mut self, conn: &RustConnection, bytes: usize) -> bool {
        if self.cap >= bytes && !self.ptr.is_null() && self.seg != 0 {
            return true;
        }
        self.detach(conn);
        let cap = bytes.next_power_of_two().max(524_288);
        let shmid = unsafe { libc::shmget(libc::IPC_PRIVATE, cap, libc::IPC_CREAT | 0o600) };
        if shmid < 0 {
            return false;
        }
        let ptr = unsafe { libc::shmat(shmid, std::ptr::null(), 0) };
        if ptr as isize == -1 {
            unsafe {
                libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut());
            }
            return false;
        }
        let Ok(seg) = conn.generate_id() else {
            unsafe {
                libc::shmdt(ptr);
                libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut());
            }
            return false;
        };
        // `read_only = false` so Xorg can write captured window pixels directly into shared memory.
        let attached = shm::attach(conn, seg, shmid as u32, false)
            .ok()
            .and_then(|c| c.check().ok())
            .is_some();
        unsafe {
            libc::shmctl(shmid, libc::IPC_RMID, std::ptr::null_mut());
        }
        if !attached {
            unsafe {
                libc::shmdt(ptr);
            }
            return false;
        }
        self.seg = seg;
        self.ptr = ptr as *mut u8;
        self.cap = cap;
        true
    }
}

impl Drop for ShmGet {
    fn drop(&mut self) {
        if !self.ptr.is_null() {
            unsafe {
                libc::shmdt(self.ptr as *const libc::c_void);
            }
            self.ptr = std::ptr::null_mut();
        }
    }
}

struct XLive {
    conn: RustConnection,
    root: u32,
    atoms: Atoms,
    has_shm: bool,
    shm: ShmGet,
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

    fn ensure(&mut self) -> Option<&mut XLive> {
        if self.x.is_none() && std::env::var_os("DISPLAY").is_some() {
            let (conn, screen_num) = RustConnection::connect(None).ok()?;
            composite::query_version(&conn, 0, 4).ok()?.reply().ok()?;
            let root = conn.setup().roots[screen_num].root;
            let atoms = Atoms::intern(&conn)?;
            let has_shm = shm::query_version(&conn).ok().and_then(|c| c.reply().ok()).is_some();
            self.x = Some(XLive { conn, root, atoms, has_shm, shm: ShmGet::empty() });
        }
        self.x.as_mut()
    }

    /// Capture, composite, blur, and saturate the **entire monitor** behind Smooth so newly opened
    /// panels anywhere on screen immediately show the true blurred live desktop on frame 1 (never
    /// flashing an uncaptured wallpaper region).
    ///
    /// Uses front-to-back pixel occlusion culling + zero-copy MIT-SHM `shm::get_image` so maximized
    /// 32-bit Electron/GTK windows stop immediately after 1 capture (~2 ms) instead of downloading
    /// all hidden windows stacked behind them.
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

        // Start transparent so front-to-back `DstOver` tracks exact pixel coverage and skips
        // occluded windows completely without downloading them over X11.
        let mut canvas = vec![0u8; cw * ch * 4];
        let captured = {
            let xl = self.ensure()?;
            composite_windows_front_to_back(xl, m, &mut canvas, cw, ch)
        };
        match captured {
            CaptureStatus::Failed => {
                self.x = None;
                return None;
            }
            CaptureStatus::FullscreenBlocked => {
                // Never stall a fullscreen 3D game/video with XComposite readback during transition.
                return None;
            }
            CaptureStatus::Ok => {}
        }
        fill_uncovered_with_base(&mut canvas, cw, ch, base_wall, dark);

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
    }
}

fn fill_uncovered_with_base(canvas: &mut [u8], cw: usize, ch: usize, base: Option<&Pixels>, dark: bool) {
    let fallback = if dark { [32u8, 26, 22, 255] } else { [238u8, 236, 232, 255] };
    let valid_base = base.filter(|w| w.w > 0 && w.h > 0 && w.bgra.len() == (w.w * w.h * 4) as usize);
    let exact_base = valid_base.filter(|w| w.w as usize == cw && w.h as usize == ch);
    for y in 0..ch {
        let row_off = y * cw;
        for x in 0..cw {
            let di = (row_off + x) * 4;
            let da = canvas[di + 3] as u16;
            if da >= 255 {
                continue;
            }
            let bg = if let Some(w) = exact_base {
                [w.bgra[di], w.bgra[di + 1], w.bgra[di + 2], 255]
            } else if let Some(w) = valid_base {
                let sy = (y * w.h as usize / ch).min(w.h as usize - 1);
                let sx = (x * w.w as usize / cw).min(w.w as usize - 1);
                let si = (sy * w.w as usize + sx) * 4;
                [w.bgra[si], w.bgra[si + 1], w.bgra[si + 2], 255]
            } else {
                fallback
            };
            if da == 0 {
                canvas[di..di + 4].copy_from_slice(&bg);
            } else {
                let inv = 255 - da;
                canvas[di] = (canvas[di] as u16 + (bg[0] as u16 * inv + 127) / 255).min(255) as u8;
                canvas[di + 1] = (canvas[di + 1] as u16 + (bg[1] as u16 * inv + 127) / 255).min(255) as u8;
                canvas[di + 2] = (canvas[di + 2] as u16 + (bg[2] as u16 * inv + 127) / 255).min(255) as u8;
                canvas[di + 3] = 255;
            }
        }
    }
}

fn prop_u32_vec(conn: &RustConnection, win: u32, prop: Atom) -> Option<Vec<u32>> {
    if prop == 0 {
        return Some(vec![]);
    }
    let r = conn.get_property(false, win, prop, AtomEnum::ANY, 0, 1024).ok()?.reply().ok()?;
    Some(r.value32().map(|it| it.collect()).unwrap_or_default())
}

/// Downsample one window's BGRA pixels by `SCALE` and under-composite (`DstOver`) into `canvas`,
/// returning the number of newly opaque (`alpha >= 254`) pixels added.
#[allow(clippy::too_many_arguments)]
fn blend_under_quarter(
    img_data: &[u8],
    sw: i32,
    sh: i32,
    lx0: i32,
    ly0: i32,
    qx0: usize,
    qy0: usize,
    qx1: usize,
    qy1: usize,
    alpha_blend: bool,
    canvas: &mut [u8],
    cw: usize,
) -> usize {
    let sw_u = sw as usize;
    let sh_u = sh as usize;
    let mut newly_opaque = 0usize;
    for qy in qy0..qy1 {
        let py = qy as i32 * SCALE;
        let sy0 = (py - ly0).clamp(0, sh - 1) as usize;
        let sy1 = (sy0 + 2).min(sh_u - 1);
        let row0 = sy0 * sw_u;
        let row1 = sy1 * sw_u;
        for qx in qx0..qx1 {
            let di = (qy * cw + qx) * 4;
            let da = canvas[di + 3] as u16;
            if da >= 254 {
                continue;
            }
            let px = qx as i32 * SCALE;
            let sx0 = (px - lx0).clamp(0, sw - 1) as usize;
            let sx1 = (sx0 + 2).min(sw_u - 1);
            let i00 = (row0 + sx0) * 4;
            let i10 = (row0 + sx1) * 4;
            let i01 = (row1 + sx0) * 4;
            let i11 = (row1 + sx1) * 4;
            let sb = (img_data[i00] as u32 + img_data[i10] as u32 + img_data[i01] as u32 + img_data[i11] as u32 + 2) >> 2;
            let sg = (img_data[i00 + 1] as u32 + img_data[i10 + 1] as u32 + img_data[i01 + 1] as u32 + img_data[i11 + 1] as u32 + 2) >> 2;
            let sr = (img_data[i00 + 2] as u32 + img_data[i10 + 2] as u32 + img_data[i01 + 2] as u32 + img_data[i11 + 2] as u32 + 2) >> 2;
            let sa = if alpha_blend {
                ((img_data[i00 + 3] as u32 + img_data[i10 + 3] as u32 + img_data[i01 + 3] as u32 + img_data[i11 + 3] as u32 + 2) >> 2) as u16
            } else {
                255u16
            };
            if sa == 0 {
                continue;
            }
            if da == 0 {
                canvas[di] = sb as u8;
                canvas[di + 1] = sg as u8;
                canvas[di + 2] = sr as u8;
                canvas[di + 3] = sa as u8;
                if sa >= 254 {
                    newly_opaque += 1;
                }
            } else {
                let inv = 255 - da;
                canvas[di] = (canvas[di] as u16 + (sb as u16 * inv + 127) / 255).min(255) as u8;
                canvas[di + 1] = (canvas[di + 1] as u16 + (sg as u16 * inv + 127) / 255).min(255) as u8;
                canvas[di + 2] = (canvas[di + 2] as u16 + (sr as u16 * inv + 127) / 255).min(255) as u8;
                let na = (da + (sa * inv + 127) / 255).min(255);
                canvas[di + 3] = na as u8;
                if na >= 254 {
                    newly_opaque += 1;
                }
            }
        }
    }
    newly_opaque
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CaptureStatus {
    Ok,
    FullscreenBlocked,
    Failed,
}

fn composite_windows_front_to_back(
    xl: &mut XLive,
    m: &Monitor,
    canvas: &mut [u8],
    cw: usize,
    ch: usize,
) -> CaptureStatus {
    let Some(wins) = prop_u32_vec(&xl.conn, xl.root, xl.atoms.client_list) else {
        return CaptureStatus::Failed;
    };
    let cur_desk = prop_u32_vec(&xl.conn, xl.root, xl.atoms.current_desktop)
        .and_then(|v| v.first().copied());
    let my_pid = std::process::id();
    let (grx0, gry0, grx1, gry1) = (m.x, m.y, m.x + m.w, m.y + m.h);
    let total_px = cw * ch;
    let done_threshold = total_px.saturating_sub((total_px / 400).max(8));
    let mut opaque_total = 0usize;
    let mut captured_wins = 0usize;

    // Walk top-to-bottom (front-to-back): fetch ONLY the tight uncovered sub-rectangle of each
    // visible window via MIT-SHM `shm::get_image`, and stop immediately once the screen is opaque!
    for &wid in wins.iter().rev() {
        if captured_wins >= 8 || opaque_total >= done_threshold {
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
        let wstates = if xl.atoms.wm_state != 0 {
            prop_u32_vec(&xl.conn, wid, xl.atoms.wm_state).unwrap_or_default()
        } else {
            vec![]
        };
        if xl.atoms.state_hidden != 0 && wstates.contains(&xl.atoms.state_hidden) {
            continue;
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
        // Never invoke XComposite `name_window_pixmap`/`get_image` on a fullscreen window (e.g.
        // Vulkan/OpenGL games), as readback stalls the GPU/Xorg during unredirection transitions.
        if xl.atoms.state_fullscreen != 0 && wstates.contains(&xl.atoms.state_fullscreen) {
            if captured_wins == 0 {
                return CaptureStatus::FullscreenBlocked;
            }
            continue;
        }

        // Compute tight uncovered quarter-res bbox inside this window BEFORE touching XComposite.
        let win_qx0 = ((ix0 - m.x).max(0) / SCALE) as usize;
        let win_qy0 = ((iy0 - m.y).max(0) / SCALE) as usize;
        let win_qx1 = (((ix1 - m.x).min(m.w) + SCALE - 1) / SCALE).min(cw as i32) as usize;
        let win_qy1 = (((iy1 - m.y).min(m.h) + SCALE - 1) / SCALE).min(ch as i32) as usize;
        let (mut uqx0, mut uqy0, mut uqx1, mut uqy1) = (usize::MAX, usize::MAX, 0usize, 0usize);
        for qy in win_qy0..win_qy1 {
            let row = qy * cw;
            for qx in win_qx0..win_qx1 {
                if canvas[(row + qx) * 4 + 3] < 254 {
                    uqx0 = uqx0.min(qx);
                    uqy0 = uqy0.min(qy);
                    uqx1 = uqx1.max(qx + 1);
                    uqy1 = uqy1.max(qy + 1);
                }
            }
        }
        if uqx1 <= uqx0 || uqy1 <= uqy0 {
            // 100% occluded by opaque window(s) in front — skip with ZERO X11 image reads!
            continue;
        }

        // Clip X11 GetImage strictly to the uncovered sub-rectangle.
        let fx0 = (m.x + uqx0 as i32 * SCALE).max(ix0);
        let fy0 = (m.y + uqy0 as i32 * SCALE).max(iy0);
        let fx1 = (m.x + uqx1 as i32 * SCALE).min(ix1);
        let fy1 = (m.y + uqy1 as i32 * SCALE).min(iy1);
        let sx = (fx0 - wx).clamp(0, ww.saturating_sub(1));
        let sy = (fy0 - wy).clamp(0, wh.saturating_sub(1));
        let sw = (fx1 - fx0).min(ww - sx);
        let sh = (fy1 - fy0).min(wh - sy);
        if sw <= 0 || sh <= 0 {
            continue;
        }
        let lx0 = (fx0 - m.x).max(0);
        let ly0 = (fy0 - m.y).max(0);

        let Ok(pixmap) = xl.conn.generate_id() else { continue };
        let named = composite::name_window_pixmap(&xl.conn, wid, pixmap)
            .ok()
            .and_then(|ck| ck.check().ok())
            .is_some();
        let drawable = if named { pixmap } else { wid };

        let needed = (sw as usize) * (sh as usize) * 4;
        let mut blended = false;
        if xl.has_shm && xl.shm.ensure(&xl.conn, needed) {
            if let Ok(Ok(rep)) = shm::get_image(
                &xl.conn,
                drawable,
                sx as i16,
                sy as i16,
                sw as u16,
                sh as u16,
                !0,
                u8::from(ImageFormat::Z_PIXMAP),
                xl.shm.seg,
                0,
            )
            .map(|ck| ck.reply())
            {
                if rep.depth >= 24 && (rep.size as usize) >= needed {
                    let slice = unsafe { std::slice::from_raw_parts(xl.shm.ptr, needed) };
                    let alpha_blend = geom.depth >= 32 && rep.depth >= 32;
                    opaque_total += blend_under_quarter(
                        slice,
                        sw,
                        sh,
                        lx0,
                        ly0,
                        uqx0,
                        uqy0,
                        uqx1,
                        uqy1,
                        alpha_blend,
                        canvas,
                        cw,
                    );
                    captured_wins += 1;
                    blended = true;
                }
            }
        }
        if !blended {
            if let Some(img) = xl
                .conn
                .get_image(ImageFormat::Z_PIXMAP, drawable, sx as i16, sy as i16, sw as u16, sh as u16, !0)
                .ok()
                .and_then(|ck| ck.reply().ok())
            {
                if img.depth >= 24 && img.data.len() >= needed {
                    let alpha_blend = geom.depth >= 32 && img.depth >= 32;
                    opaque_total += blend_under_quarter(
                        &img.data,
                        sw,
                        sh,
                        lx0,
                        ly0,
                        uqx0,
                        uqy0,
                        uqx1,
                        uqy1,
                        alpha_blend,
                        canvas,
                        cw,
                    );
                    captured_wins += 1;
                }
            }
        }
        if named {
            let _ = xproto::free_pixmap(&xl.conn, pixmap);
        }
    }
    CaptureStatus::Ok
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

    #[test]
    fn front_to_back_under_composite_respects_occlusion() {
        let (cw, ch) = (16, 16);
        let mut canvas = vec![0u8; cw * ch * 4];
        // Front window: opaque red covering left half (x 0..32 -> qx 0..8)
        let front = [0u8, 0, 220, 255].repeat(32 * 64);
        let added = blend_under_quarter(&front, 32, 64, 0, 0, 0, 0, 8, 16, true, &mut canvas, cw);
        assert_eq!(added, 8 * 16);
        // Back window: opaque blue covering whole 64x64 -> must ONLY show on right half (qx 8..16)!
        let back = [220u8, 0, 0, 255].repeat(64 * 64);
        let added2 = blend_under_quarter(&back, 64, 64, 0, 0, 0, 0, 16, 16, false, &mut canvas, cw);
        assert_eq!(added2, 8 * 16);
        // Left half stays red, right half is blue.
        assert_eq!(&canvas[(8 * cw + 3) * 4..(8 * cw + 3) * 4 + 4], &[0, 0, 220, 255]);
        assert_eq!(&canvas[(8 * cw + 12) * 4..(8 * cw + 12) * 4 + 4], &[220, 0, 0, 255]);
    }
}
