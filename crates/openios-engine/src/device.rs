//! Device table (spec §8).

use crate::layout::Rect;

/// A supported device.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Device {
    #[default]
    Iphone16,
    IphoneSe,
}

/// Screen geometry in points.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceInfo {
    pub name: &'static str,
    pub width_pt: u32,
    pub height_pt: u32,
    pub scale: u32,
    pub safe_top: u32,
    pub safe_bottom: u32,
}

impl DeviceInfo {
    /// The area, in points, the status bar is drawn in: the whole top
    /// safe-area inset. Mask it when comparing with real screenshots.
    pub fn status_bar(&self) -> Rect {
        Rect {
            x: 0.0,
            y: 0.0,
            w: self.width_pt as f32,
            h: self.safe_top as f32,
        }
    }
}

impl Device {
    /// Geometry of this device.
    pub fn info(self) -> DeviceInfo {
        match self {
            Device::Iphone16 => DeviceInfo {
                name: "iphone-16",
                width_pt: 393,
                height_pt: 852,
                scale: 3,
                safe_top: 59,
                safe_bottom: 34,
            },
            Device::IphoneSe => DeviceInfo {
                name: "iphone-se",
                width_pt: 375,
                height_pt: 667,
                scale: 2,
                safe_top: 20,
                safe_bottom: 0,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_matches_spec() {
        let a = Device::default().info();
        assert_eq!(
            (a.name, a.width_pt, a.height_pt, a.scale),
            ("iphone-16", 393, 852, 3)
        );
        assert_eq!((a.safe_top, a.safe_bottom), (59, 34));
        let b = Device::IphoneSe.info();
        assert_eq!(
            (b.name, b.width_pt, b.height_pt, b.scale),
            ("iphone-se", 375, 667, 2)
        );
        assert_eq!((b.safe_top, b.safe_bottom), (20, 0));
        let bar = a.status_bar();
        assert_eq!((bar.x, bar.y, bar.w, bar.h), (0.0, 0.0, 393.0, 59.0));
    }
}
