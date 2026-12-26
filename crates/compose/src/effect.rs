//! Fast pixel effects on premultiplied RGBA / BGRA buffers (box blur approximation to Gaussian).

/// Convert premultiplied BGRA bytes to premultiplied RGBA in place (or copy).
pub fn swap_rb(buf: &mut [u8]) {
    for px in buf.chunks_exact_mut(4) {
        px.swap(0, 2);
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
