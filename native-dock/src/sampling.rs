//! Premultiplied bilinear sprite sampling with continuous subpixel geometry.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MeshVertex {
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub u: f32,
    pub v: f32,
}

#[derive(Clone, Copy)]
struct CrumpleTri {
    i0: usize,
    i1: usize,
    i2: usize,
    avg_z: f32,
    normal: [f32; 3],
    backfacing: bool,
    // Signed crease strength per edge opposite (i0, i1, i2):
    // >0 = ridge highlight, <0 = valley darkening.
    edge_crease: [f32; 3],
}

impl Default for CrumpleTri {
    fn default() -> Self {
        Self {
            i0: 0,
            i1: 0,
            i2: 0,
            avg_z: 0.0,
            normal: [0.0, 0.0, 1.0],
            backfacing: false,
            edge_crease: [0.0; 3],
        }
    }
}

#[derive(Clone, Copy)]
pub struct Target {
    pub bits: *mut u8,
    pub width: usize,
    pub height: usize,
    pub clip: [i32; 4],
    pub opaque: bool,
}
impl Target {
    // Cached sprites retain their device size while moving. Fixed interpolation
    // weights avoid inverse affine math and floating point work for every pixel.
    unsafe fn translate(self, source: &[u8], size: [usize; 2], origin: [f32; 2], opacity: f32) {
        let x256 = (origin[0] * 256.).round() as i32;
        let y256 = (origin[1] * 256.).round() as i32;
        let ox = x256.div_euclid(256);
        let oy = y256.div_euclid(256);
        let fx = x256.rem_euclid(256) as u32;
        let fy = y256.rem_euclid(256) as u32;
        let opacity = (opacity.clamp(0., 1.) * 256.).round() as u32;
        if opacity == 0 {
            return;
        }
        let sw = size[0] as i32;
        let sh = size[1] as i32;
        let left = ox.max(self.clip[0]).max(0);
        let top = oy.max(self.clip[1]).max(0);
        let right = (ox + sw + 1).min(self.clip[2]).min(self.width as i32);
        let bottom = (oy + sh + 1).min(self.clip[3]).min(self.height as i32);
        if left >= right || top >= bottom {
            return;
        }
        let dest = std::slice::from_raw_parts_mut(self.bits, self.width * self.height * 4);
        let channels = if self.opaque { 3 } else { 4 };

        // Fast path when X is pixel-aligned (fx == 0), including exact alignment (fy == 0)
        // and pure vertical subpixel scrolling.
        if fx == 0 {
            let x_left = left.max(ox);
            let x_right = right.min(ox + sw);
            if x_left >= x_right {
                return;
            }
            let sx_start = (x_left - ox) as usize * 4;
            let byte_len = (x_right - x_left) as usize * 4;
            let dst_start = x_left as usize * 4;
            let blend_single_row = |dst_row: &mut [u8], src_row: &[u8], weight: u32| {
                let w = weight * opacity;
                if w == 0 {
                    return;
                }
                for (dst, src) in dst_row[dst_start..dst_start + byte_len]
                    .chunks_exact_mut(4)
                    .zip(src_row[sx_start..sx_start + byte_len].chunks_exact(4))
                {
                    let a = src[3] as u32;
                    if a == 0 {
                        continue;
                    }
                    let alpha = (a * w + 32768) >> 16;
                    if alpha == 0 {
                        continue;
                    }
                    if alpha >= 255 && w == 65536 {
                        dst[..channels].copy_from_slice(&src[..channels]);
                    } else {
                        let inv = 255 - alpha;
                        for c in 0..channels {
                            let value = (src[c] as u32 * w + 32768) >> 16;
                            dst[c] = (value + (dst[c] as u32 * inv + 127) / 255).min(255) as u8;
                        }
                    }
                }
            };
            if fy == 0 {
                let y_top = top.max(oy);
                let y_bottom = bottom.min(oy + sh);
                for y in y_top..y_bottom {
                    let sy = (y - oy) as usize;
                    let row0 = &source[sy * size[0] * 4..(sy + 1) * size[0] * 4];
                    let dst_row =
                        &mut dest[y as usize * self.width * 4..(y as usize + 1) * self.width * 4];
                    blend_single_row(dst_row, row0, 256);
                }
                return;
            }
            let wy0 = 256 - fy;
            let wy1 = fy;
            if oy >= top && oy < bottom {
                let row0 = &source[0..size[0] * 4];
                let dst_row =
                    &mut dest[oy as usize * self.width * 4..(oy as usize + 1) * self.width * 4];
                blend_single_row(dst_row, row0, wy0);
            }
            let inner_top = top.max(oy + 1);
            let inner_bottom = bottom.min(oy + sh);
            for y in inner_top..inner_bottom {
                let sy = (y - oy) as usize;
                let row0 = &source[sy * size[0] * 4..(sy + 1) * size[0] * 4];
                let row1 = &source[(sy - 1) * size[0] * 4..sy * size[0] * 4];
                let dst_row =
                    &mut dest[y as usize * self.width * 4..(y as usize + 1) * self.width * 4];
                if opacity == 256 {
                    for ((dst, s0), s1) in dst_row[dst_start..dst_start + byte_len]
                        .chunks_exact_mut(4)
                        .zip(row0[sx_start..sx_start + byte_len].chunks_exact(4))
                        .zip(row1[sx_start..sx_start + byte_len].chunks_exact(4))
                    {
                        if (s0[3] | s1[3]) == 0 {
                            continue;
                        }
                        let alpha = (s0[3] as u32 * wy0 + s1[3] as u32 * wy1 + 128) >> 8;
                        if alpha == 0 {
                            continue;
                        }
                        if alpha == 255 {
                            dst[0] = ((s0[0] as u32 * wy0 + s1[0] as u32 * wy1 + 128) >> 8) as u8;
                            dst[1] = ((s0[1] as u32 * wy0 + s1[1] as u32 * wy1 + 128) >> 8) as u8;
                            dst[2] = ((s0[2] as u32 * wy0 + s1[2] as u32 * wy1 + 128) >> 8) as u8;
                            if !self.opaque {
                                dst[3] = 255;
                            }
                        } else {
                            let inv = 255 - alpha;
                            for c in 0..channels {
                                let value = (s0[c] as u32 * wy0 + s1[c] as u32 * wy1 + 128) >> 8;
                                dst[c] =
                                    (value + (dst[c] as u32 * inv + 127) / 255).min(255) as u8;
                            }
                        }
                    }
                } else {
                    for ((dst, s0), s1) in dst_row[dst_start..dst_start + byte_len]
                        .chunks_exact_mut(4)
                        .zip(row0[sx_start..sx_start + byte_len].chunks_exact(4))
                        .zip(row1[sx_start..sx_start + byte_len].chunks_exact(4))
                    {
                        if (s0[3] | s1[3]) == 0 {
                            continue;
                        }
                        let a_raw = s0[3] as u32 * wy0 + s1[3] as u32 * wy1;
                        let alpha = (((a_raw + 128) >> 8) * opacity + 128) >> 8;
                        if alpha == 0 {
                            continue;
                        }
                        let inv = 255 - alpha;
                        for c in 0..channels {
                            let v_raw = s0[c] as u32 * wy0 + s1[c] as u32 * wy1;
                            let value = (((v_raw + 128) >> 8) * opacity + 128) >> 8;
                            dst[c] = (value + (dst[c] as u32 * inv + 127) / 255).min(255) as u8;
                        }
                    }
                }
            }
            let y_end = oy + sh;
            if y_end >= top && y_end < bottom && sh > 0 {
                let row1 = &source[(sh as usize - 1) * size[0] * 4..sh as usize * size[0] * 4];
                let dst_row = &mut dest
                    [y_end as usize * self.width * 4..(y_end as usize + 1) * self.width * 4];
                blend_single_row(dst_row, row1, wy1);
            }
            return;
        }

        let weights = [
            (256 - fx) * (256 - fy),
            fx * (256 - fy),
            (256 - fx) * fy,
            fx * fy,
        ];
        for y in top..bottom {
            let sy = y - oy;
            for x in left..right {
                let sx = x - ox;
                if sx >= 1 && sx < sw && sy >= 1 && sy < sh {
                    let o0 = (sy as usize * size[0] + sx as usize) * 4;
                    let o2 = ((sy as usize - 1) * size[0] + sx as usize) * 4;
                    if (source[o0 + 3] | source[o0 - 1] | source[o2 + 3] | source[o2 - 1]) == 0 {
                        continue;
                    }
                }
                let mut sample = [0u32; 4];
                for (i, (qx, qy)) in [(sx, sy), (sx - 1, sy), (sx, sy - 1), (sx - 1, sy - 1)]
                    .into_iter()
                    .enumerate()
                {
                    let w = weights[i];
                    if w == 0 || qx < 0 || qy < 0 || qx >= sw || qy >= sh {
                        continue;
                    }
                    let offset = (qy as usize * size[0] + qx as usize) * 4;
                    if source[offset + 3] == 0 {
                        continue;
                    }
                    for c in 0..4 {
                        sample[c] += source[offset + c] as u32 * w;
                    }
                }
                let alpha = (((sample[3] + 32768) >> 16) * opacity + 128) >> 8;
                if alpha == 0 {
                    continue;
                }
                let offset = (y as usize * self.width + x as usize) * 4;
                for c in 0..channels {
                    let value = (((sample[c] + 32768) >> 16) * opacity + 128) >> 8;
                    dest[offset + c] = (value
                        + (dest[offset + c] as u32 * (255 - alpha) + 127) / 255)
                        .min(255) as u8;
                }
            }
        }
    }
    unsafe fn axis_aligned(self, source: &[u8], size: [usize; 2], r: [f32; 4], opacity: f32) {
        let pad = ((r[2] - r[0]) / size[0] as f32)
            .max((r[3] - r[1]) / size[1] as f32)
            .max(1.);
        let left = ((r[0] - pad).floor() as i32).max(self.clip[0]).max(0);
        let top = ((r[1] - pad).floor() as i32).max(self.clip[1]).max(0);
        let right = ((r[2] + pad).ceil() as i32)
            .min(self.clip[2])
            .min(self.width as i32);
        let bottom = ((r[3] + pad).ceil() as i32)
            .min(self.clip[3])
            .min(self.height as i32);
        if left >= right || top >= bottom {
            return;
        }
        let opacity = (opacity.clamp(0., 1.) * 256.).round() as u32;
        if opacity == 0 {
            return;
        }
        let axis = |a: i32, b: i32, start: f32, end: f32, source: usize| -> Vec<(i32, u32)> {
            (a..b)
                .map(|v| {
                    let p = (v as f32 + 0.5 - start) / (end - start) * source as f32 - 0.5;
                    let i = p.floor();
                    (i as i32, ((p - i) * 256.).round() as u32)
                })
                .collect()
        };
        let xs = axis(left, right, r[0], r[2], size[0]);
        let ys = axis(top, bottom, r[1], r[3], size[1]);
        let sw = size[0] as i32;
        let sh = size[1] as i32;
        let channels = if self.opaque { 3 } else { 4 };
        let dest = std::slice::from_raw_parts_mut(self.bits, self.width * self.height * 4);
        for (yy, (sy, fy)) in ys.into_iter().enumerate() {
            let wy0 = 256 - fy;
            let wy1 = fy;
            let dst_row_offset = (top as usize + yy) * self.width * 4;
            if sy >= 0 && sy + 1 < sh {
                let row0 = &source[sy as usize * size[0] * 4..(sy as usize + 1) * size[0] * 4];
                let row1 = &source[(sy as usize + 1) * size[0] * 4..(sy as usize + 2) * size[0] * 4];
                for (xx, &(sx, fx)) in xs.iter().enumerate() {
                    if sx >= 0 && sx + 1 < sw {
                        let s = sx as usize * 4;
                        let a00 = row0[s + 3];
                        let a10 = row0[s + 7];
                        let a01 = row1[s + 3];
                        let a11 = row1[s + 7];
                        if (a00 | a10 | a01 | a11) == 0 {
                            continue;
                        }
                        let wx0 = 256 - fx;
                        let wx1 = fx;
                        let w00 = wx0 * wy0;
                        let w10 = wx1 * wy0;
                        let w01 = wx0 * wy1;
                        let w11 = wx1 * wy1;
                        let offset = dst_row_offset + (left as usize + xx) * 4;
                        if (a00 & a10 & a01 & a11) == 255 && opacity == 256 {
                            for c in 0..3 {
                                let v = row0[s + c] as u32 * w00
                                    + row0[s + 4 + c] as u32 * w10
                                    + row1[s + c] as u32 * w01
                                    + row1[s + 4 + c] as u32 * w11;
                                dest[offset + c] = ((v + 32768) >> 16) as u8;
                            }
                            if !self.opaque {
                                dest[offset + 3] = 255;
                            }
                            continue;
                        }
                        let sample_a = a00 as u32 * w00
                            + a10 as u32 * w10
                            + a01 as u32 * w01
                            + a11 as u32 * w11;
                        let alpha = (((sample_a + 32768) >> 16) * opacity + 128) >> 8;
                        if alpha == 0 {
                            continue;
                        }
                        let inv = 255 - alpha;
                        for c in 0..channels {
                            let sample_c = row0[s + c] as u32 * w00
                                + row0[s + 4 + c] as u32 * w10
                                + row1[s + c] as u32 * w01
                                + row1[s + 4 + c] as u32 * w11;
                            let value = (((sample_c + 32768) >> 16) * opacity + 128) >> 8;
                            dest[offset + c] =
                                (value + (dest[offset + c] as u32 * inv + 127) / 255).min(255) as u8;
                        }
                        continue;
                    }
                    let weights = [
                        (256 - fx) * wy0,
                        fx * wy0,
                        (256 - fx) * wy1,
                        fx * wy1,
                    ];
                    let mut sample = [0u32; 4];
                    for (i, (qx, qy)) in [(sx, sy), (sx + 1, sy), (sx, sy + 1), (sx + 1, sy + 1)]
                        .into_iter()
                        .enumerate()
                    {
                        let w = weights[i];
                        if w == 0 || qx < 0 || qy < 0 || qx >= sw || qy >= sh {
                            continue;
                        }
                        let off = (qy as usize * size[0] + qx as usize) * 4;
                        if source[off + 3] == 0 {
                            continue;
                        }
                        for c in 0..4 {
                            sample[c] += source[off + c] as u32 * w;
                        }
                    }
                    let alpha = (((sample[3] + 32768) >> 16) * opacity + 128) >> 8;
                    if alpha == 0 {
                        continue;
                    }
                    let offset = dst_row_offset + (left as usize + xx) * 4;
                    for c in 0..channels {
                        let value = (((sample[c] + 32768) >> 16) * opacity + 128) >> 8;
                        dest[offset + c] = (value
                            + (dest[offset + c] as u32 * (255 - alpha) + 127) / 255)
                            .min(255) as u8;
                    }
                }
                continue;
            }
            for (xx, &(sx, fx)) in xs.iter().enumerate() {
                let weights = [
                    (256 - fx) * wy0,
                    fx * wy0,
                    (256 - fx) * wy1,
                    fx * wy1,
                ];
                let mut sample = [0u32; 4];
                for (i, (qx, qy)) in [(sx, sy), (sx + 1, sy), (sx, sy + 1), (sx + 1, sy + 1)]
                    .into_iter()
                    .enumerate()
                {
                    let w = weights[i];
                    if w == 0 || qx < 0 || qy < 0 || qx >= sw || qy >= sh {
                        continue;
                    }
                    let offset = (qy as usize * size[0] + qx as usize) * 4;
                    if source[offset + 3] == 0 {
                        continue;
                    }
                    for c in 0..4 {
                        sample[c] += source[offset + c] as u32 * w;
                    }
                }
                let alpha = (((sample[3] + 32768) >> 16) * opacity + 128) >> 8;
                if alpha == 0 {
                    continue;
                }
                let offset = dst_row_offset + (left as usize + xx) * 4;
                for c in 0..channels {
                    let value = (((sample[c] + 32768) >> 16) * opacity + 128) >> 8;
                    dest[offset + c] = (value
                        + (dest[offset + c] as u32 * (255 - alpha) + 127) / 255)
                        .min(255) as u8;
                }
            }
        }
    }
    pub unsafe fn draw_area(
        self,
        source: &[u8],
        size: [usize; 2],
        r: [f32; 4],
        transform: [f32; 4],
        opacity: f32,
        tint: Option<[f32; 3]>,
    ) {
        if transform[3].abs() >= 0.00001
            || transform[2] <= 0.00001
            || size[0] == 0
            || size[1] == 0
            || (r[2] - r[0]) <= 0.0
            || (r[3] - r[1]) <= 0.0
        {
            self.draw(source, size, r, transform, opacity, tint);
            return;
        }
        let [cx, cy, scale, _] = transform;
        let dst = if (scale - 1.).abs() < 0.00001 {
            r
        } else {
            [
                cx + (r[0] - cx) * scale,
                cy + (r[1] - cy) * scale,
                cx + (r[2] - cx) * scale,
                cy + (r[3] - cy) * scale,
            ]
        };
        let dst_w = dst[2] - dst[0];
        let dst_h = dst[3] - dst[1];
        if dst_w <= 0.0 || dst_h <= 0.0 {
            return;
        }
        let span_x = size[0] as f32 / dst_w;
        let span_y = size[1] as f32 / dst_h;
        if span_x <= 1.05 || span_y <= 1.05 || span_x > 3.5 || span_y > 3.5 {
            self.draw(source, size, r, transform, opacity, tint);
            return;
        }
        let left = (dst[0].floor() as i32).max(self.clip[0]).max(0);
        let top = (dst[1].floor() as i32).max(self.clip[1]).max(0);
        let right = (dst[2].ceil() as i32)
            .min(self.clip[2])
            .min(self.width as i32);
        let bottom = (dst[3].ceil() as i32)
            .min(self.clip[3])
            .min(self.height as i32);
        if left >= right || top >= bottom {
            return;
        }
        let opacity_i = (opacity.clamp(0., 1.) * 256.).round() as u32;
        if opacity_i == 0 {
            return;
        }
        #[derive(Clone, Copy)]
        struct TapList {
            len: usize,
            taps: [(usize, u32); 5],
        }
        let build_taps = |a: i32, b: i32, start: f32, span: f32, src_len: usize| -> Vec<TapList> {
            (a..b)
                .map(|p| {
                    let s0 = ((p as f32 - start) * span).max(0.0);
                    let s1 = ((p as f32 + 1.0 - start) * span).min(src_len as f32);
                    let mut list = TapList {
                        len: 0,
                        taps: [(0, 0); 5],
                    };
                    if s1 <= s0 {
                        return list;
                    }
                    let i0 = (s0.floor() as usize).min(src_len - 1);
                    let i1 = (s1.ceil() as usize).saturating_sub(1).min(src_len - 1);
                    let mut sum = 0u32;
                    let mut max_idx = 0usize;
                    let mut max_w = 0u32;
                    for i in i0..=i1 {
                        if list.len >= 5 {
                            break;
                        }
                        let overlap = (((i + 1) as f32).min(s1) - (i as f32).max(s0)).max(0.0);
                        let w = ((overlap / span) * 1024.0).round() as u32;
                        if w > 0 {
                            if w > max_w {
                                max_w = w;
                                max_idx = list.len;
                            }
                            list.taps[list.len] = (i, w);
                            list.len += 1;
                            sum += w;
                        }
                    }
                    if sum > 1024 && list.len > 0 {
                        list.taps[max_idx].1 = list.taps[max_idx].1.saturating_sub(sum - 1024);
                    }
                    list
                })
                .collect()
        };
        let xs = build_taps(left, right, dst[0], span_x, size[0]);
        let ys = build_taps(top, bottom, dst[1], span_y, size[1]);
        let tint_i = tint.map(|t| t.map(|c| (c.clamp(0., 1.) * 256.).round() as u32));
        let channels = if self.opaque { 3 } else { 4 };
        let dest = std::slice::from_raw_parts_mut(self.bits, self.width * self.height * 4);
        for (yy, y_list) in ys.iter().enumerate() {
            if y_list.len == 0 {
                continue;
            }
            let dst_row = (top as usize + yy) * self.width * 4;
            for (xx, x_list) in xs.iter().enumerate() {
                if x_list.len == 0 {
                    continue;
                }
                let mut acc = [0u32; 4];
                for &(sy, wy) in &y_list.taps[..y_list.len] {
                    let row = &source[sy * size[0] * 4..(sy + 1) * size[0] * 4];
                    for &(sx, wx) in &x_list.taps[..x_list.len] {
                        let s = sx * 4;
                        let a = row[s + 3] as u32;
                        if a == 0 {
                            continue;
                        }
                        let w = wx * wy;
                        acc[3] += a * w;
                        if tint_i.is_none() {
                            acc[0] += row[s] as u32 * w;
                            acc[1] += row[s + 1] as u32 * w;
                            acc[2] += row[s + 2] as u32 * w;
                        }
                    }
                }
                if acc[3] == 0 {
                    continue;
                }
                let a_255 = (acc[3] + (1 << 19)) >> 20;
                let alpha = ((a_255 * opacity_i + 128) >> 8).min(255);
                if alpha == 0 {
                    continue;
                }
                let inv = 255 - alpha;
                let offset = dst_row + (left as usize + xx) * 4;
                if let Some(t) = tint_i {
                    for c in 0..3 {
                        let value = (t[c] * alpha + 128) >> 8;
                        dest[offset + c] =
                            (value + (dest[offset + c] as u32 * inv + 127) / 255).min(255) as u8;
                    }
                } else {
                    for c in 0..3 {
                        let c_255 = (acc[c] + (1 << 19)) >> 20;
                        let value = ((c_255 * opacity_i + 128) >> 8).min(alpha);
                        dest[offset + c] =
                            (value + (dest[offset + c] as u32 * inv + 127) / 255).min(255) as u8;
                    }
                }
                if channels == 4 {
                    dest[offset + 3] =
                        (alpha + (dest[offset + 3] as u32 * inv + 127) / 255).min(255) as u8;
                }
            }
        }
    }
    // The UI thread owns this DIB; callers flush GDI/GDI+ before accessing it.
    pub unsafe fn draw(
        self,
        source: &[u8],
        size: [usize; 2],
        r: [f32; 4],
        transform: [f32; 4],
        opacity: f32,
        tint: Option<[f32; 3]>,
    ) {
        if (transform[2] - 1.).abs() < 0.00001
            && transform[3].abs() < 0.00001
            && ((r[2] - r[0]) - size[0] as f32).abs() < 0.01
            && ((r[3] - r[1]) - size[1] as f32).abs() < 0.01
        {
            self.translate(source, size, [r[0], r[1]], opacity);
            return;
        }
        if transform[3].abs() < 0.00001 && transform[2] > 0.00001 {
            let [cx, cy, scale, _] = transform;
            let scaled = if (scale - 1.).abs() < 0.00001 {
                r
            } else {
                [
                    cx + (r[0] - cx) * scale,
                    cy + (r[1] - cy) * scale,
                    cx + (r[2] - cx) * scale,
                    cy + (r[3] - cy) * scale,
                ]
            };
            self.axis_aligned(source, size, scaled, opacity);
            return;
        }
        let [cx, cy, scale, angle] = transform;
        if size[0] == 0
            || size[1] == 0
            || (r[2] - r[0]).abs() < 1e-6
            || (r[3] - r[1]).abs() < 1e-6
            || scale.abs() < 1e-6
        {
            return;
        }
        let opacity_i = (opacity.clamp(0., 1.) * 256.).round() as u32;
        if opacity_i == 0 {
            return;
        }
        let angle = angle.to_radians();
        let (sin, cos) = angle.sin_cos();
        let forward = |x: f32, y: f32| {
            [
                cx + ((x - cx) * cos - (y - cy) * sin) * scale,
                cy + ((x - cx) * sin + (y - cy) * cos) * scale,
            ]
        };
        let pad = ((r[2] - r[0]) / size[0] as f32)
            .max((r[3] - r[1]) / size[1] as f32)
            .max(1.);
        let corners = [
            forward(r[0] - pad, r[1] - pad),
            forward(r[2] + pad, r[1] - pad),
            forward(r[0] - pad, r[3] + pad),
            forward(r[2] + pad, r[3] + pad),
        ];
        let left = (corners
            .iter()
            .map(|p| p[0])
            .fold(f32::INFINITY, f32::min)
            .floor() as i32)
            .max(self.clip[0])
            .max(0);
        let top = (corners
            .iter()
            .map(|p| p[1])
            .fold(f32::INFINITY, f32::min)
            .floor() as i32)
            .max(self.clip[1])
            .max(0);
        let right = (corners
            .iter()
            .map(|p| p[0])
            .fold(f32::NEG_INFINITY, f32::max)
            .ceil() as i32)
            .min(self.clip[2])
            .min(self.width as i32);
        let bottom = (corners
            .iter()
            .map(|p| p[1])
            .fold(f32::NEG_INFINITY, f32::max)
            .ceil() as i32)
            .min(self.clip[3])
            .min(self.height as i32);
        if left >= right || top >= bottom {
            return;
        }
        let rw = (r[2] - r[0]) as f64;
        let rh = (r[3] - r[1]) as f64;
        let scale64 = scale as f64;
        let inv_sx = size[0] as f64 / (scale64 * rw);
        let inv_sy = size[1] as f64 / (scale64 * rh);
        let cos64 = cos as f64;
        let sin64 = sin as f64;
        let du_dx = (cos64 * inv_sx * 65536.0).round() as i64;
        let dv_dx = (-sin64 * inv_sy * 65536.0).round() as i64;
        let sw = size[0] as i32;
        let sh = size[1] as i32;
        let row_bytes = size[0] * 4;
        let tint_i = tint.map(|t| t.map(|c| (c.clamp(0., 1.) * 256.).round() as u32));
        let dest = std::slice::from_raw_parts_mut(self.bits, self.width * self.height * 4);
        let cx64 = cx as f64;
        let cy64 = cy as f64;
        let r0_64 = r[0] as f64;
        let r1_64 = r[1] as f64;
        let sw64 = size[0] as f64;
        let sh64 = size[1] as f64;
        for y in top..bottom {
            let dx0 = (left as f64 + 0.5 - cx64) / scale64;
            let dy = (y as f64 + 0.5 - cy64) / scale64;
            let px0 = cx64 + dx0 * cos64 + dy * sin64;
            let py0 = cy64 - dx0 * sin64 + dy * cos64;
            let sx0 = (px0 - r0_64) / rw * sw64 - 0.5;
            let sy0 = (py0 - r1_64) / rh * sh64 - 0.5;
            let mut u = (sx0 * 65536.0).round() as i64;
            let mut v = (sy0 * 65536.0).round() as i64;
            let dst_row = y as usize * self.width * 4;
            for x in left..right {
                let u_cur = u;
                let v_cur = v;
                u += du_dx;
                v += dv_dx;
                let ix = (u_cur >> 16) as i32;
                let iy = (v_cur >> 16) as i32;
                if ix < -1 || iy < -1 || ix >= sw || iy >= sh {
                    continue;
                }
                let fx = ((u_cur >> 8) & 255) as u32;
                let fy = ((v_cur >> 8) & 255) as u32;
                let wx0 = 256 - fx;
                let wy0 = 256 - fy;
                let w00 = wx0 * wy0;
                let w10 = fx * wy0;
                let w01 = wx0 * fy;
                let w11 = fx * fy;
                let dst = dst_row + x as usize * 4;
                if ix >= 0 && iy >= 0 && ix + 1 < sw && iy + 1 < sh {
                    let s = iy as usize * row_bytes + ix as usize * 4;
                    let a00 = source[s + 3];
                    let a10 = source[s + 7];
                    let a01 = source[s + row_bytes + 3];
                    let a11 = source[s + row_bytes + 7];
                    if (a00 | a10 | a01 | a11) == 0 {
                        continue;
                    }
                    if (a00 & a10 & a01 & a11) == 255 && opacity_i == 256 && tint_i.is_none() {
                        for c in 0..3 {
                            let val = source[s + c] as u32 * w00
                                + source[s + 4 + c] as u32 * w10
                                + source[s + row_bytes + c] as u32 * w01
                                + source[s + row_bytes + 4 + c] as u32 * w11;
                            dest[dst + c] = ((val + 32768) >> 16) as u8;
                        }
                        if !self.opaque {
                            dest[dst + 3] = 255;
                        }
                        continue;
                    }
                    let sample_a = a00 as u32 * w00
                        + a10 as u32 * w10
                        + a01 as u32 * w01
                        + a11 as u32 * w11;
                    let alpha = (((sample_a + 32768) >> 16) * opacity_i + 128) >> 8;
                    if alpha == 0 {
                        continue;
                    }
                    let inv = 255 - alpha;
                    if let Some(t) = tint_i {
                        for c in 0..3 {
                            let value = (alpha * t[c] + 128) >> 8;
                            dest[dst + c] =
                                (value + (dest[dst + c] as u32 * inv + 127) / 255).min(255) as u8;
                        }
                    } else {
                        for c in 0..3 {
                            let sample_c = source[s + c] as u32 * w00
                                + source[s + 4 + c] as u32 * w10
                                + source[s + row_bytes + c] as u32 * w01
                                + source[s + row_bytes + 4 + c] as u32 * w11;
                            let value = (((sample_c + 32768) >> 16) * opacity_i + 128) >> 8;
                            dest[dst + c] =
                                (value + (dest[dst + c] as u32 * inv + 127) / 255).min(255) as u8;
                        }
                    }
                    if !self.opaque {
                        dest[dst + 3] =
                            (alpha + (dest[dst + 3] as u32 * inv + 127) / 255).min(255) as u8;
                    }
                    continue;
                }
                let taps = [
                    (ix, iy, w00),
                    (ix + 1, iy, w10),
                    (ix, iy + 1, w01),
                    (ix + 1, iy + 1, w11),
                ];
                let mut sample_a = 0u32;
                let mut offsets = [usize::MAX; 4];
                for (index, (qx, qy, w)) in taps.into_iter().enumerate() {
                    if w != 0 && qx >= 0 && qy >= 0 && qx < sw && qy < sh {
                        let offset = qy as usize * row_bytes + qx as usize * 4;
                        offsets[index] = offset;
                        sample_a += source[offset + 3] as u32 * w;
                    }
                }
                let alpha = (((sample_a + 32768) >> 16) * opacity_i + 128) >> 8;
                if alpha == 0 {
                    continue;
                }
                let inv = 255 - alpha;
                if let Some(t) = tint_i {
                    for c in 0..3 {
                        let value = (alpha * t[c] + 128) >> 8;
                        dest[dst + c] =
                            (value + (dest[dst + c] as u32 * inv + 127) / 255).min(255) as u8;
                    }
                } else {
                    for c in 0..3 {
                        let mut sample_c = 0u32;
                        for (index, (_, _, w)) in taps.into_iter().enumerate() {
                            let offset = offsets[index];
                            if offset != usize::MAX {
                                sample_c += source[offset + c] as u32 * w;
                            }
                        }
                        let value = (((sample_c + 32768) >> 16) * opacity_i + 128) >> 8;
                        dest[dst + c] =
                            (value + (dest[dst + c] as u32 * inv + 127) / 255).min(255) as u8;
                    }
                }
                if !self.opaque {
                    dest[dst + 3] =
                        (alpha + (dest[dst + 3] as u32 * inv + 127) / 255).min(255) as u8;
                }
            }
        }
    }

    pub unsafe fn draw_crumpled_mesh(
        self,
        source: &[u8],
        size: [usize; 2],
        vertices: &[MeshVertex],
        cols: usize,
        rows: usize,
        opacity: f32,
        crease_strength: f32,
    ) {
        let opacity = opacity.clamp(0.0, 1.0);
        if opacity <= 0.001 || cols == 0 || rows == 0 || size[0] == 0 || size[1] == 0 {
            return;
        }
        let expected_verts = (cols + 1).saturating_mul(rows + 1);
        let expected_bytes = size[0].saturating_mul(size[1]).saturating_mul(4);
        if vertices.len() < expected_verts || source.len() < expected_bytes {
            return;
        }
        let clip_left = self.clip[0].max(0);
        let clip_top = self.clip[1].max(0);
        let clip_right = self.clip[2].min(self.width as i32);
        let clip_bottom = self.clip[3].min(self.height as i32);
        if clip_left >= clip_right || clip_top >= clip_bottom {
            return;
        }

        let tri_count = cols * rows * 2;
        let mut stack_tris = [CrumpleTri::default(); 256];
        let mut heap_tris = if tri_count > 256 {
            vec![CrumpleTri::default(); tri_count]
        } else {
            Vec::new()
        };
        let tris: &mut [CrumpleTri] = if tri_count <= 256 {
            &mut stack_tris[..tri_count]
        } else {
            &mut heap_tris[..tri_count]
        };

        let make_tri = |i0: usize, i1: usize, i2: usize| -> CrumpleTri {
            let p0 = vertices[i0];
            let p1 = vertices[i1];
            let p2 = vertices[i2];
            let ux = p1.x - p0.x;
            let uy = p1.y - p0.y;
            let uz = p1.z - p0.z;
            let vx = p2.x - p0.x;
            let vy = p2.y - p0.y;
            let vz = p2.z - p0.z;
            let mut nx = uy * vz - uz * vy;
            let mut ny = uz * vx - ux * vz;
            let mut nz = ux * vy - uy * vx;
            let len = (nx * nx + ny * ny + nz * nz).sqrt();
            if len > 1e-6 {
                nx /= len;
                ny /= len;
                nz /= len;
            } else {
                nx = 0.0;
                ny = 0.0;
                nz = 1.0;
            }
            let backfacing = nz < 0.0;
            if backfacing {
                nx = -nx;
                ny = -ny;
                nz = -nz;
            }
            CrumpleTri {
                i0,
                i1,
                i2,
                avg_z: (p0.z + p1.z + p2.z) * (1.0 / 3.0),
                normal: [nx, ny, nz],
                backfacing,
                edge_crease: [0.0; 3],
            }
        };

        let stride = cols + 1;
        for iy in 0..rows {
            for ix in 0..cols {
                let i00 = iy * stride + ix;
                let i10 = i00 + 1;
                let i01 = i00 + stride;
                let i11 = i01 + 1;
                let base = (iy * cols + ix) * 2;
                if ((ix + iy) & 1) == 0 {
                    tris[base] = make_tri(i00, i10, i11);
                    tris[base + 1] = make_tri(i00, i11, i01);
                } else {
                    tris[base] = make_tri(i00, i10, i01);
                    tris[base + 1] = make_tri(i10, i11, i01);
                }
            }
        }

        let cs = crease_strength.clamp(0.0, 2.0);
        if cs > 0.001 {
            let tri_opp_vert = |t: &CrumpleTri, va: usize, vb: usize| -> usize {
                if t.i0 != va && t.i0 != vb {
                    t.i0
                } else if t.i1 != va && t.i1 != vb {
                    t.i1
                } else {
                    t.i2
                }
            };
            let compute_crease = |n_a: [f32; 3], n_b: [f32; 3], va: usize, vb: usize, vc: usize, vd: usize| -> f32 {
                let dot = (n_a[0] * n_b[0] + n_a[1] * n_b[1] + n_a[2] * n_b[2]).clamp(-1.0, 1.0);
                let fold = (1.0 - dot).clamp(0.0, 1.0).sqrt();
                if fold < 0.02 {
                    return 0.0;
                }
                let edge_z = 0.5 * (vertices[va].z + vertices[vb].z);
                let wings_z = 0.5 * (vertices[vc].z + vertices[vd].z);
                if edge_z >= wings_z {
                    fold
                } else {
                    -fold
                }
            };
            for iy in 0..rows {
                for ix in 0..cols {
                    let base = (iy * cols + ix) * 2;
                    let even = ((ix + iy) & 1) == 0;
                    // Diagonal neighbor is always the other triangle in this quad.
                    let n_diag = tris[base + 1].normal;
                    let n0 = tris[base].normal;
                    let (t0_diag_edge, t1_diag_edge) = if even { (1, 2) } else { (0, 1) };
                    let (va, vb) = if even {
                        (tris[base].i0, tris[base].i2)
                    } else {
                        (tris[base].i1, tris[base].i2)
                    };
                    let c_diag = compute_crease(
                        n0,
                        n_diag,
                        va,
                        vb,
                        tri_opp_vert(&tris[base], va, vb),
                        tri_opp_vert(&tris[base + 1], va, vb),
                    );
                    tris[base].edge_crease[t0_diag_edge] = c_diag;
                    tris[base + 1].edge_crease[t1_diag_edge] = c_diag;

                    // Neighbor quads along top, bottom, left, right edges.
                    // Top edge (i00, i10): always belongs to t0 (edge opposite i11 or i01 -> idx 2 in both).
                    if iy > 0 {
                        let nb_idx = ((iy - 1) * cols + ix) * 2 + 1;
                        let nb = tris[nb_idx];
                        let va = tris[base].i0;
                        let vb = tris[base].i1;
                        tris[base].edge_crease[2] = compute_crease(
                            tris[base].normal,
                            nb.normal,
                            va,
                            vb,
                            tris[base].i2,
                            tri_opp_vert(&nb, va, vb),
                        );
                    }
                    // Bottom edge (i11, i01): always belongs to t1 (edge opposite t1.i0).
                    if iy + 1 < rows {
                        let nb_idx = ((iy + 1) * cols + ix) * 2;
                        let nb = tris[nb_idx];
                        let t1 = tris[base + 1];
                        let (va, vb) = (t1.i1, t1.i2);
                        tris[base + 1].edge_crease[0] = compute_crease(
                            t1.normal,
                            nb.normal,
                            va,
                            vb,
                            t1.i0,
                            tri_opp_vert(&nb, va, vb),
                        );
                    }
                    // Left edge: even -> t1 edge 1 (i00, i01); odd -> t0 edge 1 (i00, i01).
                    if ix > 0 {
                        let nb_even = ((ix - 1 + iy) & 1) == 0;
                        let nb_idx = (iy * cols + (ix - 1)) * 2 + usize::from(!nb_even);
                        let nb = tris[nb_idx];
                        let (cur_idx, va, vb) = if even {
                            (base + 1, tris[base + 1].i2, tris[base + 1].i0)
                        } else {
                            (base, tris[base].i2, tris[base].i0)
                        };
                        let cur = tris[cur_idx];
                        tris[cur_idx].edge_crease[1] = compute_crease(
                            cur.normal,
                            nb.normal,
                            va,
                            vb,
                            cur.i1,
                            tri_opp_vert(&nb, va, vb),
                        );
                    }
                    // Right edge: even -> t0 edge 0 (i10, i11); odd -> t1 edge 2 (i10, i11).
                    if ix + 1 < cols {
                        let nb_even = ((ix + 1 + iy) & 1) == 0;
                        let nb_idx = (iy * cols + (ix + 1)) * 2 + usize::from(nb_even);
                        let nb = tris[nb_idx];
                        let (cur_idx, e_idx, va, vb) = if even {
                            (base, 0, tris[base].i1, tris[base].i2)
                        } else {
                            (base + 1, 2, tris[base + 1].i0, tris[base + 1].i1)
                        };
                        let cur = tris[cur_idx];
                        tris[cur_idx].edge_crease[e_idx] = compute_crease(
                            cur.normal,
                            nb.normal,
                            va,
                            vb,
                            tri_opp_vert(&cur, va, vb),
                            tri_opp_vert(&nb, va, vb),
                        );
                    }
                }
            }
        }

        // Painter's sort back-to-front by average Z (+Z is toward the viewer/light).
        tris.sort_unstable_by(|a, b| a.avg_z.total_cmp(&b.avg_z));

        // Top-left directional light: L = normalize(-0.45, -0.68, 0.58).
        let l_len = (0.45_f32 * 0.45 + 0.68 * 0.68 + 0.58 * 0.58).sqrt();
        let lx = -0.45 / l_len;
        let ly = -0.68 / l_len;
        let lz = 0.58 / l_len;
        // Half-vector H = normalize(L + (0, 0, 1)) for subtle paper sheen.
        let h_len = (lx * lx + ly * ly + (lz + 1.0) * (lz + 1.0)).sqrt();
        let hx = lx / h_len;
        let hy = ly / h_len;
        let hz = (lz + 1.0) / h_len;

        let sw = size[0] as i32;
        let sh = size[1] as i32;
        let sw_f = size[0] as f32;
        let sh_f = size[1] as f32;
        let row_bytes = size[0] * 4;
        let dest = std::slice::from_raw_parts_mut(self.bits, self.width * self.height * 4);

        #[inline]
        fn edge_fn(ax: f32, ay: f32, bx: f32, by: f32, px: f32, py: f32) -> f32 {
            (bx - ax) * (py - ay) - (by - ay) * (px - ax)
        }
        #[inline]
        fn is_top_left(ax: f32, ay: f32, bx: f32, by: f32) -> bool {
            (ay == by && bx > ax) || by < ay
        }

        for tri in tris.iter() {
            let v0 = vertices[tri.i0];
            let mut v1 = vertices[tri.i1];
            let mut v2 = vertices[tri.i2];
            let mut ec = tri.edge_crease;
            let mut area = edge_fn(v0.x, v0.y, v1.x, v1.y, v2.x, v2.y);
            if !area.is_finite() || area.abs() < 1e-4 {
                continue;
            }
            if area < 0.0 {
                std::mem::swap(&mut v1, &mut v2);
                ec.swap(1, 2);
                area = -area;
            }
            let inv_area = 1.0 / area;

            let min_x = (v0.x.min(v1.x).min(v2.x).floor() as i32).max(clip_left);
            let min_y = (v0.y.min(v1.y).min(v2.y).floor() as i32).max(clip_top);
            let max_x = (v0.x.max(v1.x).max(v2.x).ceil() as i32).min(clip_right);
            let max_y = (v0.y.max(v1.y).max(v2.y).ceil() as i32).min(clip_bottom);
            if min_x >= max_x || min_y >= max_y {
                continue;
            }

            let [nx, ny, nz] = tri.normal;
            let ndotl = (nx * lx + ny * ly + nz * lz).clamp(0.0, 1.0);
            let ndoth = (nx * hx + ny * hy + nz * hz).clamp(0.0, 1.0);
            let lit = ndotl / lz;
            let back_dim = if tri.backfacing { 0.88 } else { 1.0 };
            let base_shade =
                (1.0 + (lit - 1.0) * 0.58 * cs.min(1.2)) * (1.0 - (1.0 - back_dim) * cs.min(1.0));
            let base_shade = base_shade.clamp(0.38, 1.28);
            let spec = ndoth.powi(10) * 0.14 * cs;
            let base_highlight = ((ndotl - lz).max(0.0) * 0.18 + spec) * cs;

            let tl0 = is_top_left(v1.x, v1.y, v2.x, v2.y);
            let tl1 = is_top_left(v2.x, v2.y, v0.x, v0.y);
            let tl2 = is_top_left(v0.x, v0.y, v1.x, v1.y);

            let e0_dx = v1.y - v2.y;
            let e0_dy = v2.x - v1.x;
            let e1_dx = v2.y - v0.y;
            let e1_dy = v0.x - v2.x;
            let e2_dx = v0.y - v1.y;
            let e2_dy = v1.x - v0.x;

            let px0 = min_x as f32 + 0.5;
            let py0 = min_y as f32 + 0.5;
            let mut e0_row = edge_fn(v1.x, v1.y, v2.x, v2.y, px0, py0);
            let mut e1_row = edge_fn(v2.x, v2.y, v0.x, v0.y, px0, py0);
            let mut e2_row = edge_fn(v0.x, v0.y, v1.x, v1.y, px0, py0);

            for y in min_y..max_y {
                let mut e0 = e0_row;
                let mut e1 = e1_row;
                let mut e2 = e2_row;
                let dst_row = y as usize * self.width * 4;
                for x in min_x..max_x {
                    let inside = (e0 > 0.0 || (e0 == 0.0 && tl0))
                        && (e1 > 0.0 || (e1 == 0.0 && tl1))
                        && (e2 > 0.0 || (e2 == 0.0 && tl2));
                    if inside {
                        let w0 = (e0 * inv_area).clamp(0.0, 1.0);
                        let w1 = (e1 * inv_area).clamp(0.0, 1.0);
                        let w2 = (1.0 - w0 - w1).clamp(0.0, 1.0);

                        let u = (w0 * v0.u + w1 * v1.u + w2 * v2.u).clamp(0.0, 1.0);
                        let v = (w0 * v0.v + w1 * v1.v + w2 * v2.v).clamp(0.0, 1.0);
                        let sx = u * sw_f - 0.5;
                        let sy = v * sh_f - 0.5;
                        let ix = sx.floor() as i32;
                        let iy = sy.floor() as i32;
                        let fx = sx - ix as f32;
                        let fy = sy - iy as f32;

                        let x0 = ix.clamp(0, sw - 1) as usize;
                        let x1 = (ix + 1).clamp(0, sw - 1) as usize;
                        let y0 = iy.clamp(0, sh - 1) as usize;
                        let y1 = (iy + 1).clamp(0, sh - 1) as usize;

                        let p00 = y0 * row_bytes + x0 * 4;
                        let p10 = y0 * row_bytes + x1 * 4;
                        let p01 = y1 * row_bytes + x0 * 4;
                        let p11 = y1 * row_bytes + x1 * 4;

                        let a00 = source[p00 + 3];
                        let a10 = source[p10 + 3];
                        let a01 = source[p01 + 3];
                        let a11 = source[p11 + 3];
                        if (a00 | a10 | a01 | a11) != 0 {
                            let wx0 = 1.0 - fx;
                            let wy0 = 1.0 - fy;
                            let k00 = wx0 * wy0;
                            let k10 = fx * wy0;
                            let k01 = wx0 * fy;
                            let k11 = fx * fy;

                            let sa = a00 as f32 * k00
                                + a10 as f32 * k10
                                + a01 as f32 * k01
                                + a11 as f32 * k11;
                            let a_out_f = (sa * opacity).clamp(0.0, 255.0);
                            let a_out = a_out_f.round() as u32;
                            if a_out > 0 {
                                let mut shade = base_shade;
                                let mut highlight = base_highlight;
                                if cs > 0.001 {
                                    for (w_opp, c_val) in [(w0, ec[0]), (w1, ec[1]), (w2, ec[2])] {
                                        if c_val != 0.0 && w_opp < 0.16 {
                                            let p = 1.0 - w_opp * (1.0 / 0.16);
                                            let band = p * p * (3.0 - 2.0 * p);
                                            if c_val < 0.0 {
                                                shade *= (1.0 + c_val * band * 0.36 * cs.min(1.2))
                                                    .clamp(0.45, 1.0);
                                            } else {
                                                highlight += c_val * band * 0.18 * cs;
                                            }
                                        }
                                    }
                                }
                                let sb = source[p00] as f32 * k00
                                    + source[p10] as f32 * k10
                                    + source[p01] as f32 * k01
                                    + source[p11] as f32 * k11;
                                let sg = source[p00 + 1] as f32 * k00
                                    + source[p10 + 1] as f32 * k10
                                    + source[p01 + 1] as f32 * k01
                                    + source[p11 + 1] as f32 * k11;
                                let sr = source[p00 + 2] as f32 * k00
                                    + source[p10 + 2] as f32 * k10
                                    + source[p01 + 2] as f32 * k01
                                    + source[p11 + 2] as f32 * k11;

                                let cb = (sb * opacity * shade + highlight * 0.96 * a_out_f)
                                    .round()
                                    .clamp(0.0, a_out as f32)
                                    as u32;
                                let cg = (sg * opacity * shade + highlight * 0.98 * a_out_f)
                                    .round()
                                    .clamp(0.0, a_out as f32)
                                    as u32;
                                let cr = (sr * opacity * shade + highlight * a_out_f)
                                    .round()
                                    .clamp(0.0, a_out as f32)
                                    as u32;

                                let dst = dst_row + x as usize * 4;
                                let inv = 255 - a_out;
                                dest[dst] =
                                    (cb + (dest[dst] as u32 * inv + 127) / 255).min(255) as u8;
                                dest[dst + 1] =
                                    (cg + (dest[dst + 1] as u32 * inv + 127) / 255).min(255) as u8;
                                dest[dst + 2] =
                                    (cr + (dest[dst + 2] as u32 * inv + 127) / 255).min(255) as u8;
                                if !self.opaque {
                                    dest[dst + 3] = (a_out + (dest[dst + 3] as u32 * inv + 127) / 255)
                                        .min(255)
                                        as u8;
                                }
                            }
                        }
                    }
                    e0 += e0_dx;
                    e1 += e1_dx;
                    e2 += e2_dx;
                }
                e0_row += e0_dy;
                e1_row += e1_dy;
                e2_row += e2_dy;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn translated_sprite_matches_general_affine_sampler() {
        let source: Vec<u8> = (0..48)
            .flat_map(|n| {
                let a = ((n * 29) % 256) as u8;
                [a / 3, a / 2, a, a]
            })
            .collect();
        for origin in [[0., 0.], [-0.3, 2.6], [3.25, 1.75], [2.999, 2.001]] {
            for factor in [0.7, 1., 1.05, 1.4] {
                for opaque in [false, true] {
                    let mut fast = vec![31u8; 16 * 16 * 4];
                    let mut reference = fast.clone();
                    unsafe {
                        let target = Target {
                            bits: fast.as_mut_ptr(),
                            width: 16,
                            height: 16,
                            clip: [1, 1, 15, 14],
                            opaque,
                        };
                        let r = [
                            origin[0],
                            origin[1],
                            origin[0] + 8. * factor,
                            origin[1] + 6. * factor,
                        ];
                        target.draw(&source, [8, 6], r, [0., 0., 1., 0.], 0.73, None);
                        Target {
                            bits: reference.as_mut_ptr(),
                            ..target
                        }
                        .draw(
                            &source,
                            [8, 6],
                            r,
                            [0., 0., 1.00002, 0.],
                            0.73,
                            None,
                        );
                    }
                    assert!(fast
                        .iter()
                        .zip(&reference)
                        .all(|(a, b)| a.abs_diff(*b) <= 2));
                }
            }
        }
    }

    #[test]
    fn scaled_axis_aligned_sprite_matches_general_affine_sampler() {
        let source: Vec<u8> = (0..48)
            .flat_map(|n| {
                let a = ((n * 29) % 256) as u8;
                [a / 3, a / 2, a, a]
            })
            .collect();
        for origin in [[2.0, 2.0], [3.25, 1.75], [2.999, 2.001]] {
            for opaque in [false, true] {
                let mut fast = vec![31u8; 24 * 24 * 4];
                let mut reference = fast.clone();
                let r = [origin[0], origin[1], origin[0] + 8.0, origin[1] + 6.0];
                let cx = origin[0] + 4.0;
                let cy = origin[1] + 3.0;
                unsafe {
                    let target = Target {
                        bits: fast.as_mut_ptr(),
                        width: 24,
                        height: 24,
                        clip: [1, 1, 23, 22],
                        opaque,
                    };
                    target.draw(&source, [8, 6], r, [cx, cy, 1.055, 0.], 0.85, None);
                    Target {
                        bits: reference.as_mut_ptr(),
                        ..target
                    }
                    .draw(&source, [8, 6], r, [cx, cy, 1.055, 0.0001], 0.85, None);
                }
                assert!(fast
                    .iter()
                    .zip(&reference)
                    .all(|(a, b)| a.abs_diff(*b) <= 2));
            }
        }
    }

    #[test]
    fn rotated_sprite_matches_float_reference() {
        let mut source = vec![0u8; 64 * 64 * 4];
        for y in 0..64usize {
            for x in 0..64usize {
                let dx = x as f32 + 0.5 - 32.0;
                let dy = y as f32 + 0.5 - 32.0;
                let dist = (dx * dx + dy * dy).sqrt();
                let a = if dist > 28.0 {
                    0
                } else if dist > 25.0 {
                    ((28.0 - dist) / 3.0 * 255.0).round() as u8
                } else {
                    255
                };
                let i = (y * 64 + x) * 4;
                let b = ((x * 4) as u32 * a as u32 + 127) / 255;
                let g = ((y * 4) as u32 * a as u32 + 127) / 255;
                let r = (220u32 * a as u32 + 127) / 255;
                source[i] = b as u8;
                source[i + 1] = g as u8;
                source[i + 2] = r as u8;
                source[i + 3] = a;
            }
        }
        let r = [12.25f32, 10.75, 76.25, 74.75];
        let transform = [(r[0] + r[2]) * 0.5, (r[1] + r[3]) * 0.5, 1.0, 27.5];
        let clip = [4, 4, 92, 92];
        let (sin, cos) = transform[3].to_radians().sin_cos();
        for (opacity, tint) in [(1.0f32, None), (0.77, Some([0.85, 0.6, 0.4]))] {
            for opaque in [false, true] {
                let mut fast = vec![29u8; 96 * 96 * 4];
                let mut reference = fast.clone();
                unsafe {
                    Target {
                        bits: fast.as_mut_ptr(),
                        width: 96,
                        height: 96,
                        clip,
                        opaque,
                    }
                    .draw(&source, [64, 64], r, transform, opacity, tint);
                }
                for y in clip[1]..clip[3] {
                    for x in clip[0]..clip[2] {
                        let dx = (x as f32 + 0.5 - transform[0]) / transform[2];
                        let dy = (y as f32 + 0.5 - transform[1]) / transform[2];
                        let px = transform[0] + dx * cos + dy * sin;
                        let py = transform[1] - dx * sin + dy * cos;
                        let sx = (px - r[0]) / (r[2] - r[0]) * 64.0 - 0.5;
                        let sy = (py - r[1]) / (r[3] - r[1]) * 64.0 - 0.5;
                        let ix = sx.floor() as i32;
                        let iy = sy.floor() as i32;
                        if ix < -1 || iy < -1 || ix >= 64 || iy >= 64 {
                            continue;
                        }
                        let fx = sx - ix as f32;
                        let fy = sy - iy as f32;
                        let taps = [
                            (ix, iy, (1. - fx) * (1. - fy)),
                            (ix + 1, iy, fx * (1. - fy)),
                            (ix, iy + 1, (1. - fx) * fy),
                            (ix + 1, iy + 1, fx * fy),
                        ];
                        let mut sample = [0.0f32; 4];
                        let mut offsets = [usize::MAX; 4];
                        for (idx, (qx, qy, w)) in taps.into_iter().enumerate() {
                            if qx >= 0 && qy >= 0 && qx < 64 && qy < 64 {
                                let off = (qy as usize * 64 + qx as usize) * 4;
                                offsets[idx] = off;
                                sample[3] += source[off + 3] as f32 * w;
                            }
                        }
                        sample[3] *= opacity;
                        if sample[3] < 0.001 {
                            continue;
                        }
                        if let Some(t) = tint {
                            for c in 0..3 {
                                sample[c] = t[c] * sample[3];
                            }
                        } else {
                            for (idx, (_, _, w)) in taps.into_iter().enumerate() {
                                let off = offsets[idx];
                                if off != usize::MAX {
                                    for c in 0..3 {
                                        sample[c] += source[off + c] as f32 * w * opacity;
                                    }
                                }
                            }
                        }
                        let dest = (y as usize * 96 + x as usize) * 4;
                        let remaining = 1.0 - sample[3] / 255.0;
                        for c in 0..3 {
                            reference[dest + c] = (sample[c] + reference[dest + c] as f32 * remaining)
                                .round()
                                .clamp(0.0, 255.0) as u8;
                        }
                        if !opaque {
                            reference[dest + 3] =
                                (sample[3] + reference[dest + 3] as f32 * remaining)
                                    .round()
                                    .clamp(0.0, 255.0) as u8;
                        }
                    }
                }
                let max_diff = fast
                    .iter()
                    .zip(&reference)
                    .map(|(a, b)| a.abs_diff(*b))
                    .max()
                    .unwrap_or(0);
                assert!(
                    max_diff <= 2,
                    "opaque={opaque} opacity={opacity} max_diff={max_diff}"
                );
            }
        }
    }

    #[test]
    fn draw_area_conserves_alpha_energy_across_subpixel_shifts() {
        // 2x supersampled thin 2px vertical bar centered in a 24x24 buffer.
        let sw = 24usize;
        let sh = 24usize;
        let mut src = vec![0u8; sw * sh * 4];
        for y in 4..20 {
            for x in 11..13 {
                let i = (y * sw + x) * 4;
                src[i] = 255;
                src[i + 1] = 255;
                src[i + 2] = 255;
                src[i + 3] = 255;
            }
        }

        let mut energies = Vec::new();
        for shift in [0.0f32, 0.25, 0.5, 0.75] {
            let mut dst = vec![0u8; 24 * 24 * 4];
            unsafe {
                let target = Target {
                    bits: dst.as_mut_ptr(),
                    width: 24,
                    height: 24,
                    clip: [0, 0, 24, 24],
                    opaque: false,
                };
                let r = [4.0 + shift, 4.0, 16.0 + shift, 16.0];
                let cx = 10.0 + shift;
                let cy = 10.0;
                target.draw_area(&src, [sw, sh], r, [cx, cy, 0.96, 0.], 1.0, None);
            }
            let sum_a: u64 = dst.chunks_exact(4).map(|p| p[3] as u64).sum();
            energies.push(sum_a as f64);
        }
        let mean = energies.iter().sum::<f64>() / energies.len() as f64;
        assert!(mean > 1000.0);
        for (idx, e) in energies.iter().enumerate() {
            let rel = (e - mean).abs() / mean;
            assert!(
                rel < 0.01,
                "shift idx {idx}: area downsampler energy {e:.1} drifted >1% from mean {mean:.1} (rel={rel:.4})"
            );
        }
    }

    #[test]
    fn crumpled_mesh_renders_faceted_shading_respects_clip_and_premultiplied_invariants() {
        let sw = 40usize;
        let sh = 40usize;
        let mut src = vec![0u8; sw * sh * 4];
        for y in 4..36 {
            for x in 4..36 {
                let i = (y * sw + x) * 4;
                // Uniform warm paper interior, transparent 4px border around it.
                src[i] = 170;
                src[i + 1] = 200;
                src[i + 2] = 220;
                src[i + 3] = 255;
            }
        }

        // 1. Flat 5x5 mesh at opacity=0.5 should have zero diagonal seams or cracks.
        let cols = 5usize;
        let rows = 5usize;
        let mut flat_verts = Vec::with_capacity((cols + 1) * (rows + 1));
        for iy in 0..=rows {
            let v = iy as f32 / rows as f32;
            for ix in 0..=cols {
                let u = ix as f32 / cols as f32;
                flat_verts.push(MeshVertex {
                    x: 10.0 + u * 40.0,
                    y: 10.0 + v * 40.0,
                    z: 0.0,
                    u,
                    v,
                });
            }
        }
        let mut flat_dst = vec![0u8; 64 * 64 * 4];
        unsafe {
            Target {
                bits: flat_dst.as_mut_ptr(),
                width: 64,
                height: 64,
                clip: [0, 0, 64, 64],
                opaque: false,
            }
            .draw_crumpled_mesh(&src, [sw, sh], &flat_verts, cols, rows, 0.5, 0.0);
        }
        for y in 16..44 {
            for x in 16..44 {
                let i = (y * 64 + x) * 4;
                assert!(
                    flat_dst[i + 3].abs_diff(128) <= 2,
                    "crack or double-blend seam at ({x},{y}): a={}",
                    flat_dst[i + 3]
                );
            }
        }

        // 2. Crumpled 5x5 mesh with central ridge, pinched corners, clip rect, and crease_strength=1.0.
        let mut crumpled_verts = Vec::with_capacity((cols + 1) * (rows + 1));
        for iy in 0..=rows {
            let v = iy as f32 / rows as f32;
            for ix in 0..=cols {
                let u = ix as f32 / cols as f32;
                let du = u - 0.5;
                let dv = v - 0.5;
                // Diagonal ridge at u - 0.5 = 0: left facets tilt toward top-left light, right facets away.
                let z = 14.0 * (1.0 - (du * 2.0).abs()) - 6.0 * (dv * 2.0).abs();
                let pinch = 1.0 - 0.25 * (du * du + dv * dv) * 4.0;
                crumpled_verts.push(MeshVertex {
                    x: 32.0 + du * 44.0 * pinch,
                    y: 32.0 + dv * 44.0 * pinch,
                    z,
                    u,
                    v,
                });
            }
        }

        let sentinel = [11u8, 22, 33, 44];
        let mut dst = vec![0u8; 64 * 64 * 4];
        for px in dst.chunks_exact_mut(4) {
            px.copy_from_slice(&sentinel);
        }
        let clip = [12, 12, 52, 52];
        unsafe {
            Target {
                bits: dst.as_mut_ptr(),
                width: 64,
                height: 64,
                clip,
                opaque: false,
            }
            .draw_crumpled_mesh(&src, [sw, sh], &crumpled_verts, cols, rows, 0.85, 1.0);
        }

        // Outside clip rect and inside transparent 4px texel border must stay untouched.
        for y in 0..64i32 {
            for x in 0..64i32 {
                let i = (y as usize * 64 + x as usize) * 4;
                assert!(
                    dst[i] <= dst[i + 3] && dst[i + 1] <= dst[i + 3] && dst[i + 2] <= dst[i + 3]
                        || dst[i..i + 4] == sentinel,
                    "premultiplied invariant violated at ({x},{y}): {:?}",
                    &dst[i..i + 4]
                );
                if x < clip[0] || x >= clip[2] || y < clip[1] || y >= clip[3] {
                    assert_eq!(&dst[i..i + 4], &sentinel, "wrote outside clip at ({x},{y})");
                }
            }
        }
        // Top-left transparent texel border of the mesh stays sentinel.
        assert_eq!(&dst[(12 * 64 + 12) * 4..(12 * 64 + 12) * 4 + 4], &sentinel);

        // Faceted shading: left-facing slope (x=25, y=32) should be brighter than right-facing slope (x=39, y=32).
        let left_i = (32 * 64 + 25) * 4;
        let right_i = (32 * 64 + 39) * 4;
        assert_ne!(&dst[left_i..left_i + 4], &sentinel);
        assert_ne!(&dst[right_i..right_i + 4], &sentinel);
        let left_lum = dst[left_i] as u32 + dst[left_i + 1] as u32 + dst[left_i + 2] as u32;
        let right_lum = dst[right_i] as u32 + dst[right_i + 1] as u32 + dst[right_i + 2] as u32;
        assert!(
            left_lum > right_lum + 30,
            "expected lit left facet ({left_lum}) brighter than shaded right facet ({right_lum})"
        );
    }
}
