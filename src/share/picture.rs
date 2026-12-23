//! Pixel conversions between what the screen gives, what the codec takes and what the window draws.

/// Size to encode: fits in the limit, keeps the shape, and has even sides as the codec needs.
pub fn fit(w: u32, h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    let scale = (max_w as f64 / w.max(1) as f64).min(max_h as f64 / h.max(1) as f64).min(1.0);
    let side = |v: u32| ((v as f64 * scale).round() as u32 & !1).max(64);
    (side(w), side(h))
}

/// Resizes a BGRA picture with linear filtering.
pub fn resize(src: &[u8], sw: usize, sh: usize, dw: usize, dh: usize, out: &mut Vec<u8>) {
    out.resize(dw * dh * 4, 0);
    // Position of a pixel in the source: the left or upper neighbour and the weight of the other one.
    let steps = |s: usize, d: usize| -> Vec<(usize, usize, u32)> {
        (0..d)
            .map(|i| {
                let at = ((i as f32 + 0.5) * s as f32 / d as f32 - 0.5).clamp(0.0, (s - 1) as f32);
                let first = at as usize;
                (first, (first + 1).min(s - 1), ((at - first as f32) * 256.0) as u32)
            })
            .collect()
    };
    let xs = steps(sw, dw);
    for ((y0, y1, wy), row) in steps(sh, dh).into_iter().zip(out.chunks_exact_mut(dw * 4)) {
        let (a, b) = (&src[y0 * sw * 4..][..sw * 4], &src[y1 * sw * 4..][..sw * 4]);
        for (&(x0, x1, wx), px) in xs.iter().zip(row.chunks_exact_mut(4)) {
            for c in 0..3 {
                let top = a[x0 * 4 + c] as u32 * (256 - wx) + a[x1 * 4 + c] as u32 * wx;
                let bottom = b[x0 * 4 + c] as u32 * (256 - wx) + b[x1 * 4 + c] as u32 * wx;
                px[c] = ((top * (256 - wy) + bottom * wy) >> 16) as u8;
            }
            px[3] = 255;
        }
    }
}

/// BGRA to NV12, BT.709 with limited range. Sides have to be even.
pub fn to_nv12(bgra: &[u8], w: usize, h: usize, out: &mut Vec<u8>) {
    out.resize(w * h * 3 / 2, 0);
    let (luma, chroma) = out.split_at_mut(w * h);
    for (row, line) in bgra.chunks_exact(w * 4).zip(luma.chunks_exact_mut(w)) {
        for (p, y) in row.chunks_exact(4).zip(line) {
            *y = ((16 * 1024 + 512 + 187 * p[2] as i32 + 629 * p[1] as i32 + 63 * p[0] as i32) >> 10) as u8;
        }
    }
    for (rows, line) in bgra.chunks_exact(w * 8).zip(chroma.chunks_exact_mut(w)) {
        let (a, b) = rows.split_at(w * 4);
        for ((a, b), uv) in a.chunks_exact(8).zip(b.chunks_exact(8)).zip(line.chunks_exact_mut(2)) {
            let sum = |c: usize| a[c] as i32 + a[c + 4] as i32 + b[c] as i32 + b[c + 4] as i32;
            let (b, g, r) = (sum(0), sum(1), sum(2));
            uv[0] = ((128 * 4096 + 2048 - 103 * r - 347 * g + 450 * b) >> 12) as u8;
            uv[1] = ((128 * 4096 + 2048 + 450 * r - 409 * g - 41 * b) >> 12) as u8;
        }
    }
}

/// NV12 with the given line length to BGRA.
pub fn to_bgra(nv12: &[u8], stride: usize, lines: usize, w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![255u8; w * h * 4];
    let (luma, chroma) = nv12.split_at(stride * lines);
    for (y, row) in out.chunks_exact_mut(w * 4).enumerate() {
        let (ys, uvs) = (&luma[y * stride..][..w], &chroma[y / 2 * stride..][..w]);
        for ((px, ys), uv) in row.chunks_exact_mut(8).zip(ys.chunks_exact(2)).zip(uvs.chunks_exact(2)) {
            let (u, v) = (uv[0] as i32 - 128, uv[1] as i32 - 128);
            let (r, g, b) = (1836 * v + 512, -218 * u - 546 * v + 512, 2163 * u + 512);
            for (p, y) in px.chunks_exact_mut(4).zip(ys) {
                let y = 1192 * (*y as i32 - 16);
                p[0] = ((y + b) >> 10).clamp(0, 255) as u8;
                p[1] = ((y + g) >> 10).clamp(0, 255) as u8;
                p[2] = ((y + r) >> 10).clamp(0, 255) as u8;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_fit_and_are_even() {
        assert_eq!(fit(2560, 1440, 1920, 1080), (1920, 1080));
        assert_eq!(fit(1921, 401, 1920, 1080), (1920, 400));
        assert_eq!(fit(801, 601, 1920, 1080), (800, 600));
        assert_eq!(fit(1080, 1920, 1920, 1080), (608, 1080));
    }

    #[test]
    fn colors_survive_the_conversions() {
        for color in [[0u8, 0, 0], [255, 255, 255], [250, 20, 30], [20, 240, 40], [10, 30, 230], [120, 130, 140]] {
            let src: Vec<u8> = [color[0], color[1], color[2], 255].repeat(9 * 6);
            let (mut small, mut nv12) = (Vec::new(), Vec::new());
            resize(&src, 9, 6, 4, 4, &mut small);
            to_nv12(&small, 4, 4, &mut nv12);
            let back = to_bgra(&nv12, 4, 4, 4, 4);
            for p in back.chunks_exact(4) {
                assert!(p.iter().zip(&color).all(|(a, b)| a.abs_diff(*b) <= 4), "{color:?} became {p:?}");
            }
        }
    }
}
