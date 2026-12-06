//! A fixed status bar: the time and a full battery (spec §7).
//!
//! It is painted on top of the view, only inside
//! [`DeviceInfo::status_bar`](crate::DeviceInfo::status_bar), and is not part
//! of the layout tree.

use crate::device::DeviceInfo;
use crate::display::paint::text_op;
use crate::display::Op;
use crate::style::{Color, Font, SEMIBOLD};
use crate::text::{TextOptions, TextSystem};
use crate::EngineError;

const TIME: &str = "9:41";

/// Sizes in points.
struct Sizes {
    font: f32,
    /// Distance of the time from the left and of the battery from the right.
    margin: f32,
    battery: (f32, f32),
}

/// Devices with a tall inset (notch or island) use larger items.
fn sizes(device: &DeviceInfo) -> Sizes {
    if device.safe_top > 24 {
        Sizes {
            font: 17.0,
            margin: 34.0,
            battery: (27.0, 13.0),
        }
    } else {
        Sizes {
            font: 12.0,
            margin: 8.0,
            battery: (24.0, 11.0),
        }
    }
}

/// The ops of the status bar.
pub fn ops(device: &DeviceInfo, text: &mut TextSystem) -> Result<Vec<Op>, EngineError> {
    let bar = device.status_bar();
    let sizes = sizes(device);
    let middle = bar.y + bar.h / 2.0;
    let mut ops = Vec::new();

    let time = text.layout(TIME, TextOptions::new(Font::new(sizes.font, SEMIBOLD)))?;
    let origin = (bar.x + sizes.margin, middle - time.height / 2.0);
    ops.extend(text_op(&time, origin, Color::BLACK));

    let (width, height) = sizes.battery;
    let (left, top) = (bar.x + bar.w - sizes.margin - width, middle - height / 2.0);
    let faint = rgba(Color::BLACK.faded(0.35));
    let solid = rgba(Color::BLACK);
    // The outline, the charge inside it and the terminal on the right.
    ops.push(Op::StrokeRRect {
        rect: [left + 0.5, top + 0.5, width - 3.0, height - 1.0],
        radius: height / 3.5,
        width: 1.0,
        rgba: faint,
    });
    ops.push(Op::FillRRect {
        rect: [left + 2.0, top + 2.0, width - 6.0, height - 4.0],
        radius: height / 6.0,
        rgba: solid,
    });
    ops.push(Op::FillRRect {
        rect: [left + width - 1.5, top + height / 3.0, 1.5, height / 3.0],
        radius: 0.0,
        rgba: faint,
    });
    Ok(ops)
}

fn rgba(color: Color) -> [u8; 4] {
    [color.r, color.g, color.b, color.a]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display::{rasterize, DisplayList};
    use crate::Device;

    #[test]
    fn draws_deterministically_inside_its_rect() {
        let mut text = TextSystem::new().unwrap();
        for device in [Device::Iphone16, Device::IphoneSe] {
            let device = device.info();
            let w = device.width_pt * device.scale;
            let mut render = || {
                let list = DisplayList {
                    width: device.width_pt as f32,
                    height: device.height_pt as f32,
                    background: [0, 0, 0, 0],
                    ops: ops(&device, &mut text).unwrap(),
                };
                rasterize(&list, device.scale as f32, &mut text).unwrap()
            };
            let pixmap = render();
            assert_eq!(pixmap.data(), render().data());
            let limit = (device.status_bar().h as u32 * device.scale * w) as usize;
            let (inside, outside) = pixmap.pixels().split_at(limit);
            assert!(outside.iter().all(|p| p.alpha() == 0), "{}", device.name);
            // Ink on both sides: the time and the battery.
            for right in [false, true] {
                let inked = inside
                    .iter()
                    .enumerate()
                    .any(|(i, p)| p.alpha() > 0 && (i as u32 % w > w / 2) == right);
                assert!(inked, "{} {right}", device.name);
            }
        }
    }
}
