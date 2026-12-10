//! NV12 (the decoder's output) to RGB, BT.709 limited range.

/// One decoded picture: Y plane then interleaved UV plane, `stride` bytes per
/// row. The picture shown is the top-left `width` x `height` part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nv12 {
    pub data: Vec<u8>,
    pub stride: usize,
    pub width: u32,
    pub height: u32,
    /// Rows in the Y plane (the UV plane starts after them).
    pub rows: usize,
}

/// BT.709 limited range to full-range RGB, fixed point (8 fractional bits).
pub fn yuv_to_rgb(y: u8, u: u8, v: u8) -> [u8; 3] {
    let c = (i32::from(y) - 16).max(0) * 298;
    let d = i32::from(u) - 128;
    let e = i32::from(v) - 128;
    // 1.164, 1.793 (V to R), 0.213 and 0.533 (to G), 2.112 (U to B) in 1/256.
    let r = (c + 459 * e + 128) >> 8;
    let g = (c - 55 * d - 136 * e + 128) >> 8;
    let b = (c + 541 * d + 128) >> 8;
    [clamp(r), clamp(g), clamp(b)]
}

fn clamp(v: i32) -> u8 {
    v.clamp(0, 255) as u8
}

impl Nv12 {
    /// True when the buffer holds both planes of the picture.
    pub fn is_valid(&self) -> bool {
        let (w, h) = (self.width as usize, self.height as usize);
        w > 0
            && h > 0
            && self.stride >= w
            && self.rows >= h
            && self.data.len() >= self.stride * self.rows + self.stride * h.div_ceil(2)
    }

    /// The colour at (x, y) as RGB.
    pub fn rgb(&self, x: u32, y: u32) -> [u8; 3] {
        let (x, y) = (x as usize, y as usize);
        let luma = self.data[y * self.stride + x];
        let uv = self.stride * self.rows + (y / 2) * self.stride + (x / 2) * 2;
        yuv_to_rgb(luma, self.data[uv], self.data[uv + 1])
    }

    /// The whole picture as RGBA bytes (for PNG files).
    pub fn to_rgba(&self) -> Vec<u8> {
        if !self.is_valid() {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(self.width as usize * self.height as usize * 4);
        for y in 0..self.height {
            for x in 0..self.width {
                let [r, g, b] = self.rgb(x, y);
                out.extend_from_slice(&[r, g, b, 255]);
            }
        }
        out
    }

    /// Draws the picture, scaled to `rect` (x, y, w, h), into a 0x00RRGGBB
    /// buffer `dst_w` pixels wide; pixels outside `rect` are black.
    /// Nearest-neighbour: cheap enough for every frame.
    pub fn draw_fit(&self, dst: &mut [u32], dst_w: usize, rect: (u32, u32, u32, u32)) {
        dst.fill(0);
        let (rx, ry, rw, rh) = rect;
        if !self.is_valid() || rw == 0 || rh == 0 || dst_w == 0 {
            return;
        }
        let dst_h = dst.len() / dst_w;
        for oy in 0..rh as usize {
            let py = ry as usize + oy;
            if py >= dst_h {
                break;
            }
            let sy = (oy as u64 * u64::from(self.height) / u64::from(rh)) as u32;
            for ox in 0..rw as usize {
                let px = rx as usize + ox;
                if px >= dst_w {
                    break;
                }
                let sx = (ox as u64 * u64::from(self.width) / u64::from(rw)) as u32;
                let [r, g, b] = self.rgb(sx, sy);
                dst[py * dst_w + px] = u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limited_range_black_white_and_primaries() {
        assert_eq!(yuv_to_rgb(16, 128, 128), [0, 0, 0]);
        assert_eq!(yuv_to_rgb(235, 128, 128), [255, 255, 255]);
        // BT.709 red is about Y=63, U=102, V=240.
        let [r, g, b] = yuv_to_rgb(63, 102, 240);
        assert!(r > 240 && g < 15 && b < 15, "{r} {g} {b}");
        // Below black is clamped.
        assert_eq!(yuv_to_rgb(0, 128, 128), [0, 0, 0]);
    }

    fn tiny() -> Nv12 {
        // 2x2 picture, stride 4 (padding), 2 rows: left column black, right white.
        let mut data = vec![0u8; 4 * 2 + 4];
        data[0] = 16;
        data[1] = 235;
        data[4] = 16;
        data[5] = 235;
        data[8..12].copy_from_slice(&[128, 128, 128, 128]);
        Nv12 {
            data,
            stride: 4,
            width: 2,
            height: 2,
            rows: 2,
        }
    }

    #[test]
    fn a_tiny_buffer_converts_and_ignores_padding() {
        let p = tiny();
        assert!(p.is_valid());
        let rgba = p.to_rgba();
        assert_eq!(rgba.len(), 16);
        assert_eq!(&rgba[0..4], &[0, 0, 0, 255]);
        assert_eq!(&rgba[4..8], &[255, 255, 255, 255]);
    }

    #[test]
    fn it_scales_into_a_rectangle_and_blacks_the_rest() {
        let p = tiny();
        let mut dst = vec![1u32; 6 * 4];
        p.draw_fit(&mut dst, 6, (1, 0, 4, 4));
        assert_eq!(dst[0], 0); // outside
        assert_eq!(dst[1], 0); // black column of the picture
        assert_eq!(dst[4], 0x00FF_FFFF); // white column
        assert_eq!(dst[5], 0); // outside on the right
    }

    #[test]
    fn a_short_buffer_is_not_valid() {
        let mut p = tiny();
        p.data.truncate(8);
        assert!(!p.is_valid());
        assert!(p.to_rgba().is_empty());
    }
}
