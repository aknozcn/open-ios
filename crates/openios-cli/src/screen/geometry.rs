//! Sizes and coordinates of the screen mirror: cropping the encoder's
//! padding, fitting the picture into the window, and mapping the mouse back
//! to the phone's 0..65535 touch space.

/// The visible size of a decoded frame. The encoder pads frames (a 1206x2622
/// screen is coded as 1216x2656), so the real screen size from the phone
/// wins whenever it fits inside the coded size.
pub fn crop_size(coded: (u32, u32), screen: Option<(u32, u32)>) -> (u32, u32) {
    let Some((mut sw, mut sh)) = screen else {
        return coded;
    };
    // The phone reports its portrait size; a rotated stream is landscape.
    if (coded.0 > coded.1) != (sw > sh) {
        std::mem::swap(&mut sw, &mut sh);
    }
    if sw == 0 || sh == 0 || sw > coded.0 || sh > coded.1 {
        return coded;
    }
    (sw, sh)
}

/// Where a `src` picture lands in a `dst` window: the biggest rectangle of
/// the same aspect, centred. Returns `(x, y, w, h)`.
pub fn fit_rect(src: (u32, u32), dst: (u32, u32)) -> (u32, u32, u32, u32) {
    if src.0 == 0 || src.1 == 0 || dst.0 == 0 || dst.1 == 0 {
        return (0, 0, 0, 0);
    }
    // Compare src.0/src.1 with dst.0/dst.1 without floats.
    let (w, h) = if u64::from(src.0) * u64::from(dst.1) > u64::from(dst.0) * u64::from(src.1) {
        let h = (u64::from(dst.0) * u64::from(src.1) / u64::from(src.0)) as u32;
        (dst.0, h.max(1))
    } else {
        let w = (u64::from(dst.1) * u64::from(src.0) / u64::from(src.1)) as u32;
        (w.max(1), dst.1)
    };
    ((dst.0 - w) / 2, (dst.1 - h) / 2, w, h)
}

/// A window position as phone touch coordinates (0..=65535 over the picture).
/// Positions outside the picture are clamped to its edge, so a drag that
/// leaves the window still ends on the phone. `None` for an empty picture.
pub fn window_to_device(pos: (f64, f64), rect: (u32, u32, u32, u32)) -> Option<(u16, u16)> {
    let (rx, ry, rw, rh) = rect;
    if rw == 0 || rh == 0 {
        return None;
    }
    let axis = |p: f64, start: u32, len: u32| -> u16 {
        let t = ((p - f64::from(start)) / f64::from(len)).clamp(0.0, 1.0);
        (t * 65535.0).round() as u16
    };
    Some((axis(pos.0, rx, rw), axis(pos.1, ry, rh)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padding_is_cropped_to_the_screen_size() {
        assert_eq!(crop_size((1216, 2656), Some((1206, 2622))), (1206, 2622));
        // Landscape stream, portrait report.
        assert_eq!(crop_size((2656, 1216), Some((1206, 2622))), (2622, 1206));
        // A screen bigger than the coded size is not trusted.
        assert_eq!(crop_size((1000, 2000), Some((1206, 2622))), (1000, 2000));
        assert_eq!(crop_size((1216, 2656), None), (1216, 2656));
    }

    #[test]
    fn the_picture_is_fitted_and_centred() {
        assert_eq!(fit_rect((1206, 2622), (400, 400)), (108, 0, 183, 400));
        assert_eq!(fit_rect((100, 100), (200, 100)), (50, 0, 100, 100));
        assert_eq!(fit_rect((200, 100), (100, 100)), (0, 25, 100, 50));
        assert_eq!(fit_rect((0, 10), (100, 100)), (0, 0, 0, 0));
    }

    #[test]
    fn the_mouse_maps_to_touch_space() {
        let rect = (110, 0, 184, 400);
        assert_eq!(window_to_device((110.0, 0.0), rect), Some((0, 0)));
        assert_eq!(window_to_device((294.0, 400.0), rect), Some((65535, 65535)));
        assert_eq!(window_to_device((202.0, 200.0), rect), Some((32768, 32768)));
        // Outside the picture: clamped.
        assert_eq!(window_to_device((-5.0, 900.0), rect), Some((0, 65535)));
        assert_eq!(window_to_device((1.0, 1.0), (0, 0, 0, 0)), None);
    }
}
