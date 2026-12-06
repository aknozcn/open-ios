//! A fixed status bar: the time and a full battery (spec §7).
//!
//! It is drawn on top of the view, only inside
//! [`DeviceInfo::status_bar`](crate::DeviceInfo::status_bar), and is not part
//! of the layout tree.

use tiny_skia::{FillRule, PathBuilder, Pixmap, Stroke, Transform};

use super::{paint_of, rounded_rect};
use crate::device::DeviceInfo;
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

pub fn draw(
    pixmap: &mut Pixmap,
    device: &DeviceInfo,
    text: &mut TextSystem,
) -> Result<(), EngineError> {
    let bar = device.status_bar();
    let scale = device.scale as f32;
    let sizes = sizes(device);
    let middle = bar.y + bar.h / 2.0;

    let time = text.layout(TIME, TextOptions::new(Font::new(sizes.font, SEMIBOLD)))?;
    let origin = (bar.x + sizes.margin, middle - time.height / 2.0);
    text.draw(pixmap, &time, origin, scale, Color::BLACK);

    let (width, height) = sizes.battery;
    let (left, top) = (bar.x + bar.w - sizes.margin - width, middle - height / 2.0);
    let transform = Transform::from_scale(scale, scale);
    let faint = paint_of(Color::BLACK.faded(0.35));
    let solid = paint_of(Color::BLACK);
    // The outline, the charge inside it and the terminal on the right.
    let outline = tiny_skia::Rect::from_xywh(left + 0.5, top + 0.5, width - 3.0, height - 1.0)
        .and_then(|rect| rounded_rect(rect, height / 3.5));
    if let Some(path) = outline {
        let stroke = Stroke {
            width: 1.0,
            ..Stroke::default()
        };
        pixmap.stroke_path(&path, &faint, &stroke, transform, None);
    }
    let charge = tiny_skia::Rect::from_xywh(left + 2.0, top + 2.0, width - 6.0, height - 4.0)
        .and_then(|rect| rounded_rect(rect, height / 6.0));
    if let Some(path) = charge {
        pixmap.fill_path(&path, &solid, FillRule::Winding, transform, None);
    }
    let terminal =
        tiny_skia::Rect::from_xywh(left + width - 1.5, top + height / 3.0, 1.5, height / 3.0);
    if let Some(rect) = terminal {
        let path = PathBuilder::from_rect(rect);
        pixmap.fill_path(&path, &faint, FillRule::Winding, transform, None);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Device;

    #[test]
    fn draws_deterministically_inside_its_rect() {
        let mut text = TextSystem::new().unwrap();
        for device in [Device::Iphone16, Device::IphoneSe] {
            let device = device.info();
            let (w, h) = (
                device.width_pt * device.scale,
                device.height_pt * device.scale,
            );
            let mut render = || {
                let mut pixmap = Pixmap::new(w, h).unwrap();
                draw(&mut pixmap, &device, &mut text).unwrap();
                pixmap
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
