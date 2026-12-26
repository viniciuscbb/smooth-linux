//! Fast pixel effects on premultiplied RGBA / BGRA buffers (box blur approximation to Gaussian).
use std::cell::RefCell;

/// Convert premultiplied BGRA bytes to premultiplied RGBA in place (or copy).
pub fn swap_rb(buf: &mut [u8]) {
    for px in buf.chunks_exact_mut(4) {
        px.swap(0, 2);
    }
}

/// Convert premultiplied RGBA8 pixels directly into premultiplied BGRA8 in one streaming pass.
#[inline]
pub fn copy_rgba_to_bgra(src: &[u8], dst: &mut [u8]) {
    let n = src.len().min(dst.len()) & !3;
    for (s, d) in src[..n].chunks_exact(4).zip(dst[..n].chunks_exact_mut(4)) {
        d[0] = s[2];
        d[1] = s[1];
        d[2] = s[0];
        d[3] = s[3];
    }
}

thread_local! {
    static SHADOW_A: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static SHADOW_B: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static SHADOW_XLUT: RefCell<Vec<(usize, usize, u32)>> = const { RefCell::new(Vec::new()) };
}

/// Fast single-channel Gaussian-approximated drop-shadow blur operating only on the alpha channel
/// of a pure-black premultiplied RGBA8 buffer (`R = G = B = 0`). Uses 4× downsampling for large
/// panels and pooled scratch buffers so cold glass bakes stay sub-millisecond with zero heap churn.
pub fn blur_shadow_alpha_inplace(data: &mut [u8], pw: usize, ph: usize, sigma: f32) {
    if pw == 0 || ph == 0 || data.len() < pw * ph * 4 || sigma <= 0.4 {
        return;
    }
    let ds = if pw >= 96 && ph >= 96 && sigma >= 5.0 {
        4usize
    } else if pw >= 32 && ph >= 32 && sigma >= 3.0 {
        2usize
    } else {
        1usize
    };
    let dw = pw.div_ceil(ds).max(1);
    let dh = ph.div_ceil(ds).max(1);
    let count = dw * dh;
    let boxes = boxes_for_gauss(sigma / ds as f32, 3);

    SHADOW_A.with_borrow_mut(|buf_a| {
        SHADOW_B.with_borrow_mut(|buf_b| {
            if buf_a.len() < count {
                buf_a.resize(count, 0);
            }
            if buf_b.len() < count {
                buf_b.resize(count, 0);
            }
            let a = &mut buf_a[..count];
            let b = &mut buf_b[..count];

            if ds == 1 {
                for (i, dst) in a.iter_mut().enumerate() {
                    *dst = data[i * 4 + 3];
                }
            } else {
                let shift = if ds == 4 { 4u32 } else { 2u32 };
                let round = 1u32 << (shift - 1);
                for y in 0..dh {
                    let sy_base = y * ds;
                    for x in 0..dw {
                        let sx_base = x * ds;
                        let mut acc = 0u32;
                        for dy in 0..ds {
                            let iy = (sy_base + dy).min(ph - 1);
                            let row = iy * pw;
                            for dx in 0..ds {
                                let ix = (sx_base + dx).min(pw - 1);
                                acc += data[(row + ix) * 4 + 3] as u32;
                            }
                        }
                        a[y * dw + x] = ((acc + round) >> shift) as u8;
                    }
                }
            }

            for r in boxes {
                if r == 0 {
                    continue;
                }
                box_blur_1ch_h(a, b, dw, dh, r);
                box_blur_1ch_v(b, a, dw, dh, r);
            }

            if ds == 1 {
                for (i, &alpha) in a.iter().enumerate() {
                    data[i * 4 + 3] = alpha;
                }
            } else {
                let inv_ds = 1.0 / ds as f32;
                let max_x = (dw - 1) as f32;
                let max_y = (dh - 1) as f32;
                SHADOW_XLUT.with_borrow_mut(|xlut| {
                    xlut.clear();
                    xlut.reserve(pw);
                    for x in 0..pw {
                        let fx = (x as f32 + 0.5) * inv_ds - 0.5;
                        let ix0 = fx.floor().clamp(0.0, max_x) as usize;
                        let ix1 = (ix0 + 1).min(dw - 1);
                        let wx = ((fx - ix0 as f32).clamp(0.0, 1.0) * 256.0).round() as u32;
                        xlut.push((ix0, ix1, wx));
                    }
                    for y in 0..ph {
                        let fy = (y as f32 + 0.5) * inv_ds - 0.5;
                        let iy0 = fy.floor().clamp(0.0, max_y) as usize;
                        let iy1 = (iy0 + 1).min(dh - 1);
                        let wy = ((fy - iy0 as f32).clamp(0.0, 1.0) * 256.0).round() as u32;
                        let inv_wy = 256 - wy;
                        let row0 = &a[iy0 * dw..(iy0 + 1) * dw];
                        let row1 = &a[iy1 * dw..(iy1 + 1) * dw];
                        let dst_row = &mut data[y * pw * 4..(y + 1) * pw * 4];
                        for (x, &(ix0, ix1, wx)) in xlut.iter().enumerate() {
                            let inv_wx = 256 - wx;
                            let top = row0[ix0] as u32 * inv_wx + row0[ix1] as u32 * wx;
                            let bot = row1[ix0] as u32 * inv_wx + row1[ix1] as u32 * wx;
                            dst_row[x * 4 + 3] = ((top * inv_wy + bot * wy + 32768) >> 16) as u8;
                        }
                    }
                });
            }
        });
    });
}

fn box_blur_1ch_h(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let mult = ((1u64 << 24) / (2 * r + 1) as u64) as u64;
    let w_max = w as isize - 1;
    for y in 0..h {
        let row = y * w;
        let mut acc = 0u32;
        for dx in -(r as isize)..=(r as isize) {
            acc += src[row + dx.clamp(0, w_max) as usize] as u32;
        }
        for x in 0..w {
            dst[row + x] = ((acc as u64 * mult + (1 << 23)) >> 24).min(255) as u8;
            let x_out = (x as isize - r as isize).max(0) as usize;
            let x_in = (x + r + 1).min(w - 1);
            acc = acc + src[row + x_in] as u32 - src[row + x_out] as u32;
        }
    }
}

fn box_blur_1ch_v(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let mult = ((1u64 << 24) / (2 * r + 1) as u64) as u64;
    let h_max = h as isize - 1;
    for x in 0..w {
        let mut acc = 0u32;
        for dy in -(r as isize)..=(r as isize) {
            acc += src[dy.clamp(0, h_max) as usize * w + x] as u32;
        }
        for y in 0..h {
            dst[y * w + x] = ((acc as u64 * mult + (1 << 23)) >> 24).min(255) as u8;
            let y_out = (y as isize - r as isize).max(0) as usize;
            let y_in = (y + r + 1).min(h - 1);
            acc = acc + src[y_in * w + x] as u32 - src[y_out * w + x] as u32;
        }
    }
}

/// Three-pass separable box blur approximating a Gaussian blur with deviation `sigma`.
/// Operates on premultiplied RGBA8 (4 bytes/px).
pub fn blur_rgba(src: &[u8], w: usize, h: usize, sigma: f32) -> Vec<u8> {
    if w == 0 || h == 0 || src.len() != w * h * 4 || sigma <= 0.3 {
        return src.to_vec();
    }
    let boxes = boxes_for_gauss(sigma, 3);
    let mut a = src.to_vec();
    let mut b = vec![0u8; a.len()];
    for r in boxes {
        if r == 0 {
            continue;
        }
        box_blur_h(&a, &mut b, w, h, r);
        box_blur_v(&b, &mut a, w, h, r);
    }
    a
}

/// Blur a sub-rectangle of a `tiny_skia::Pixmap` (premultiplied RGBA) in place using a fast
/// downsampled blur so large menus/popovers remain crisp and fast even on software rendering.
pub fn blur_region_inplace(data: &mut [u8], pw: usize, ph: usize, x0: usize, y0: usize, x1: usize, y1: usize, sigma: f32) {
    let x0 = x0.min(pw);
    let y0 = y0.min(ph);
    let x1 = x1.min(pw);
    let y1 = y1.min(ph);
    if x1 <= x0 || y1 <= y0 || sigma <= 0.5 {
        return;
    }
    let rw = x1 - x0;
    let rh = y1 - y0;
    // Pad sample box by up to 2x sigma so edges don't bleed black.
    let pad = (sigma * 1.5).ceil() as usize;
    let sx0 = x0.saturating_sub(pad);
    let sy0 = y0.saturating_sub(pad);
    let sx1 = (x1 + pad).min(pw);
    let sy1 = (y1 + pad).min(ph);
    let sw = sx1 - sx0;
    let sh = sy1 - sy0;
    let mut region = vec![0u8; sw * sh * 4];
    for y in 0..sh {
        let s_off = ((sy0 + y) * pw + sx0) * 4;
        let d_off = y * sw * 4;
        region[d_off..d_off + sw * 4].copy_from_slice(&data[s_off..s_off + sw * 4]);
    }
    // Downsample by 2 for speed when region is big enough.
    let blurred = if sw >= 32 && sh >= 32 && sigma >= 4.0 {
        let dw = (sw / 2).max(1);
        let dh = (sh / 2).max(1);
        let mut small = vec![0u8; dw * dh * 4];
        for y in 0..dh {
            for x in 0..dw {
                let mut acc = [0u32; 4];
                for dy in 0..2 {
                    for dx in 0..2 {
                        let ix = (x * 2 + dx).min(sw - 1);
                        let iy = (y * 2 + dy).min(sh - 1);
                        let i = (iy * sw + ix) * 4;
                        for c in 0..4 {
                            acc[c] += region[i + c] as u32;
                        }
                    }
                }
                let o = (y * dw + x) * 4;
                for c in 0..4 {
                    small[o + c] = (acc[c] / 4) as u8;
                }
            }
        }
        let sb = blur_rgba(&small, dw, dh, sigma * 0.5);
        // Bilinear upsample back into region
        for y in 0..rh {
            let fy = ((y + (y0 - sy0)) as f32 + 0.5) * 0.5 - 0.5;
            let iy0 = fy.floor().clamp(0.0, (dh - 1) as f32) as usize;
            let iy1 = (iy0 + 1).min(dh - 1);
            let ty = (fy - iy0 as f32).clamp(0.0, 1.0);
            for x in 0..rw {
                let fx = ((x + (x0 - sx0)) as f32 + 0.5) * 0.5 - 0.5;
                let ix0 = fx.floor().clamp(0.0, (dw - 1) as f32) as usize;
                let ix1 = (ix0 + 1).min(dw - 1);
                let tx = (fx - ix0 as f32).clamp(0.0, 1.0);
                let p00 = (iy0 * dw + ix0) * 4;
                let p10 = (iy0 * dw + ix1) * 4;
                let p01 = (iy1 * dw + ix0) * 4;
                let p11 = (iy1 * dw + ix1) * 4;
                let d = ((y0 + y) * pw + (x0 + x)) * 4;
                for c in 0..4 {
                    let top = sb[p00 + c] as f32 * (1.0 - tx) + sb[p10 + c] as f32 * tx;
                    let bot = sb[p01 + c] as f32 * (1.0 - tx) + sb[p11 + c] as f32 * tx;
                    data[d + c] = (top * (1.0 - ty) + bot * ty).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
        return;
    } else {
        blur_rgba(&region, sw, sh, sigma)
    };
    let ox = x0 - sx0;
    let oy = y0 - sy0;
    for y in 0..rh {
        let s_off = ((oy + y) * sw + ox) * 4;
        let d_off = ((y0 + y) * pw + x0) * 4;
        data[d_off..d_off + rw * 4].copy_from_slice(&blurred[s_off..s_off + rw * 4]);
    }
}

/// Adjust saturation of premultiplied RGBA8 buffer in place. `amount = 1.0` leaves unchanged.
pub fn saturate_rgba(buf: &mut [u8], amount: f32) {
    if (amount - 1.0).abs() < 0.01 {
        return;
    }
    for px in buf.chunks_exact_mut(4) {
        let a = px[3] as f32;
        if a <= 0.0 {
            continue;
        }
        let r = px[0] as f32;
        let g = px[1] as f32;
        let b = px[2] as f32;
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        px[0] = (luma + (r - luma) * amount).round().clamp(0.0, a) as u8;
        px[1] = (luma + (g - luma) * amount).round().clamp(0.0, a) as u8;
        px[2] = (luma + (b - luma) * amount).round().clamp(0.0, a) as u8;
    }
}

/// Adjust saturation of premultiplied BGRA8 buffer in place. `amount = 1.0` leaves unchanged.
pub fn saturate_bgra(buf: &mut [u8], amount: f32) {
    if (amount - 1.0).abs() < 0.01 {
        return;
    }
    for px in buf.chunks_exact_mut(4) {
        let a = px[3] as f32;
        if a <= 0.0 {
            continue;
        }
        let b = px[0] as f32;
        let g = px[1] as f32;
        let r = px[2] as f32;
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        px[0] = (luma + (b - luma) * amount).round().clamp(0.0, a) as u8;
        px[1] = (luma + (g - luma) * amount).round().clamp(0.0, a) as u8;
        px[2] = (luma + (r - luma) * amount).round().clamp(0.0, a) as u8;
    }
}

fn boxes_for_gauss(sigma: f32, n: usize) -> Vec<usize> {
    let w_ideal = ((12.0 * sigma * sigma / n as f32) + 1.0).sqrt();
    let mut wl = w_ideal.floor() as i32;
    if wl % 2 == 0 {
        wl -= 1;
    }
    wl = wl.max(1);
    let wu = wl + 2;
    let m_ideal = (12.0 * sigma * sigma - (n as i32 * wl * wl) as f32 - (4 * n as i32 * wl) as f32 - (3 * n as i32) as f32) / (-4 * wl - 4) as f32;
    let m = m_ideal.round() as usize;
    (0..n).map(|i| ((if i < m { wl } else { wu } - 1) / 2).max(0) as usize).collect()
}

fn box_blur_h(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let inv = 1.0 / (2 * r + 1) as f32;
    for y in 0..h {
        let row = y * w * 4;
        let mut acc = [0u32; 4];
        // Initialize sliding window with clamped left edge
        for dx in -(r as isize)..=(r as isize) {
            let x = dx.clamp(0, w as isize - 1) as usize;
            let i = row + x * 4;
            for c in 0..4 {
                acc[c] += src[i + c] as u32;
            }
        }
        for x in 0..w {
            let o = row + x * 4;
            for c in 0..4 {
                dst[o + c] = (acc[c] as f32 * inv).round().clamp(0.0, 255.0) as u8;
            }
            let x_out = (x as isize - r as isize).max(0) as usize;
            let x_in = (x + r + 1).min(w - 1);
            let i_out = row + x_out * 4;
            let i_in = row + x_in * 4;
            for c in 0..4 {
                acc[c] = acc[c] + src[i_in + c] as u32 - src[i_out + c] as u32;
            }
        }
    }
}

fn box_blur_v(src: &[u8], dst: &mut [u8], w: usize, h: usize, r: usize) {
    let inv = 1.0 / (2 * r + 1) as f32;
    let stride = w * 4;
    for x in 0..w {
        let col = x * 4;
        let mut acc = [0u32; 4];
        for dy in -(r as isize)..=(r as isize) {
            let y = dy.clamp(0, h as isize - 1) as usize;
            let i = y * stride + col;
            for c in 0..4 {
                acc[c] += src[i + c] as u32;
            }
        }
        for y in 0..h {
            let o = y * stride + col;
            for c in 0..4 {
                dst[o + c] = (acc[c] as f32 * inv).round().clamp(0.0, 255.0) as u8;
            }
            let y_out = (y as isize - r as isize).max(0) as usize;
            let y_in = (y + r + 1).min(h - 1);
            let i_out = y_out * stride + col;
            let i_in = y_in * stride + col;
            for c in 0..4 {
                acc[c] = acc[c] + src[i_in + c] as u32 - src[i_out + c] as u32;
            }
        }
    }
}
