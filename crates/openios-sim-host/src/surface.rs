//! What the window process keeps of an app (docs/design/animation-and-scroll.md,
//! R2, R5): the app's last frame as painted (scrolled content in content
//! coordinates, with its scroll regions) and the `Compositor` that scrolls it.
//! Scrolling therefore needs no call into the app process: pointer and wheel
//! input move the compositor, a redraw flattens the kept frame at the current
//! offsets and rasterizes it. The app only hears about offsets when a region
//! settles and before a pointer event ([`Surface::reports`]).
//!
//! Pure: no window, no clock. Every method that moves time takes `now_us`,
//! microseconds on the window process's clock.

use openios_engine::compose::wire::decode_regions;
use openios_engine::compose::{Compositor, Frame, Phase, Routed, ScrollRegion, ScrollReport};
use openios_engine::display::DisplayList;

/// While something moves, the picture is redrawn at most this often.
pub const REDRAW_EVERY_US: u64 = 16_000;

/// The app's frame and the scroll state of its regions.
#[derive(Debug, Default)]
pub struct Surface {
    frame: Option<Frame>,
    comp: Compositor,
    /// The picture is behind the frame or the offsets.
    dirty: bool,
    /// Time of the last [`Surface::compose`].
    drawn_us: u64,
}

impl Surface {
    pub fn new(scale: f32) -> Self {
        let mut comp = Compositor::new();
        comp.set_scale(scale);
        Self {
            frame: None,
            comp,
            dirty: false,
            drawn_us: 0,
        }
    }

    /// True once a frame arrived.
    pub fn has_frame(&self) -> bool {
        self.frame.is_some()
    }

    /// Adopts a frame of the app: its display list (`OIDL` bytes) and, if it
    /// has scroll regions, the `SCRL` section. Offsets of regions that stay
    /// are kept (clamped to the new content). Bad bytes are an error and leave
    /// the old frame.
    pub fn set_frame(&mut self, list: &[u8], scroll: Option<&[u8]>) -> Result<(), String> {
        let list = DisplayList::parse(list)
            .map_err(|e| format!("the app sent a frame that cannot be read: {e}"))?;
        let regions = match scroll {
            Some(bytes) => decode_regions(bytes)
                .map_err(|e| format!("the app sent scroll regions that cannot be read: {e}"))?,
            None => Vec::new(),
        };
        self.comp.sync(&regions);
        self.frame = Some(Frame { list, regions });
        self.dirty = true;
        Ok(())
    }

    /// A new app is on screen: it knows no offsets yet (its node ids differ,
    /// so a region is matched by its key when its first frame comes).
    pub fn new_app(&mut self) {
        self.comp.forget_reports();
    }

    fn regions(&self) -> &[ScrollRegion] {
        self.frame.as_ref().map_or(&[], |f| &f.regions)
    }

    /// Routes a pointer event (device points). See [`Routed`].
    pub fn pointer(&mut self, phase: Phase, x: f32, y: f32, now_us: u64) -> Routed {
        let Some(frame) = &self.frame else {
            return Routed::Pass;
        };
        let routed = self.comp.pointer(&frame.regions, phase, x, y, now_us);
        if routed != Routed::Pass {
            self.dirty = true;
        }
        routed
    }

    /// A wheel turn at a point. Notches ease over 120 ms; touchpad pixels move
    /// the content 1:1 at once. Returns whether a region will move.
    pub fn wheel(&mut self, at: (f32, f32), by: (f32, f32), pixels: bool, now_us: u64) -> bool {
        let Some(frame) = &self.frame else {
            return false;
        };
        let moved = if pixels {
            self.comp.advance(&frame.regions, now_us);
            self.comp.wheel(&frame.regions, at.0, at.1, by.0, by.1)
        } else {
            self.comp.wheel_at(&frame.regions, at.0, at.1, by, now_us)
        };
        if moved.is_some() {
            self.dirty = true;
        }
        moved.is_some()
    }

    /// True while a region moves.
    pub fn is_active(&self) -> bool {
        self.comp.is_active()
    }

    /// The redraw timer's question: a new frame or a new offset is waiting, or
    /// something moves and the last picture is a frame old.
    pub fn wants_draw(&self, now_us: u64) -> bool {
        self.frame.is_some()
            && (self.dirty
                || (self.comp.is_active()
                    && now_us.saturating_sub(self.drawn_us) >= REDRAW_EVERY_US))
    }

    /// The step before the pixels: moves time on and returns the kept frame as
    /// a plain display list at the offsets of `now_us`.
    pub fn compose(&mut self, now_us: u64) -> Option<DisplayList> {
        let frame = self.frame.as_ref()?;
        self.comp.advance(&frame.regions, now_us);
        self.dirty = false;
        self.drawn_us = now_us;
        Some(self.comp.flatten(frame, now_us))
    }

    /// The offsets the app has not been told about (see
    /// `Compositor::take_reports`).
    pub fn reports(&mut self, force: bool) -> Vec<ScrollReport> {
        match &self.frame {
            Some(frame) => self.comp.take_reports(&frame.regions, force),
            None => Vec::new(),
        }
    }

    /// The offset of region `id` as shown.
    pub fn offset(&self, id: u64) -> (f32, f32) {
        self.comp.offset(id)
    }

    /// The scroll regions of the kept frame.
    pub fn region_list(&self) -> &[ScrollRegion] {
        self.regions()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openios_engine::compose::wire::encode_regions;
    use openios_engine::display::{rasterize, Op};
    use openios_engine::layout::Rect;

    const MS: u64 = 1000;

    /// A 400 x 800 screen with one scroll region (viewport y 100..700,
    /// content 2000 tall): a dark band every 100 pt in content coordinates.
    fn app_frame() -> (Vec<u8>, Vec<u8>) {
        let mut ops = vec![Op::PushScroll { region: 1 }];
        for row in 0..20 {
            ops.push(Op::FillRRect {
                rect: [0.0, 100.0 + row as f32 * 100.0, 400.0, 40.0],
                radius: 0.0,
                rgba: [0, 0, 0, 255],
            });
        }
        ops.push(Op::PopScroll);
        let list = DisplayList {
            width: 400.0,
            height: 800.0,
            background: [255, 255, 255, 255],
            ops,
        };
        let region = ScrollRegion {
            id: 1,
            key_hash: 9,
            parent: None,
            viewport: Rect {
                x: 0.0,
                y: 100.0,
                w: 400.0,
                h: 600.0,
            },
            content: (400.0, 2000.0),
            max_offset: (0.0, 1400.0),
            horizontal: false,
            vertical: true,
            indicators: false,
            disabled: false,
        };
        (list.encode(), encode_regions(&[region]))
    }

    /// The pixel row of the first dark band that starts inside the viewport
    /// (by scanning one column), at scale 1.
    fn first_band(surface: &mut Surface, now_us: u64) -> usize {
        let list = surface.compose(now_us).expect("a frame");
        let mut text = crate::TextEngine::new();
        let pixmap = rasterize(&list, 1.0, text.system()).expect("rasterize");
        (101..700)
            .find(|y| {
                let p = pixmap.pixel(200, *y as u32).expect("pixel");
                p.red() == 0 && pixmap.pixel(200, *y as u32 - 1).expect("pixel").red() == 255
            })
            .expect("a band")
    }

    #[test]
    fn a_fling_moves_the_picture_without_a_second_frame() {
        let (list, scroll) = app_frame();
        let mut s = Surface::new(1.0);
        assert!(!s.wants_draw(0));
        s.set_frame(&list, Some(&scroll)).unwrap();
        assert!(s.wants_draw(0));
        // Offset 0: the band at content y 100 is at screen y 100... first band
        // inside the viewport starts at 200 (the one at 100 touches its edge).
        let at_rest = first_band(&mut s, 0);
        assert!(!s.wants_draw(0));
        // Swipe up 100 pt in 100 ms, let go: a fling.
        assert_eq!(s.pointer(Phase::Down, 200.0, 500.0, 0), Routed::Pass);
        let mut t = 0;
        let mut claimed = false;
        for y in [484.0, 468.0, 452.0, 436.0, 420.0, 404.0, 400.0] {
            t += 16 * MS;
            claimed |= s.pointer(Phase::Move, 200.0, y, t) == Routed::Claim;
        }
        assert!(claimed);
        assert_eq!(s.pointer(Phase::Up, 200.0, 400.0, t), Routed::Swallow);
        // The picture follows the offsets at each tick, from the one frame.
        assert!(s.is_active());
        let offsets: Vec<f32> = [100, 300, 800, 3000]
            .into_iter()
            .map(|ms| {
                assert!(s.wants_draw(t + ms * MS));
                s.compose(t + ms * MS);
                s.offset(1).1
            })
            .collect();
        assert!(offsets.windows(2).all(|w| w[1] > w[0]), "{offsets:?}");
        assert!(!s.is_active());
        let later = first_band(&mut s, t + 5000 * MS);
        assert_ne!(at_rest, later);
        // A frame of the app keeps the offset (it only says what is drawn).
        let before = s.offset(1);
        s.set_frame(&list, Some(&scroll)).unwrap();
        assert_eq!(s.offset(1), before);
    }

    #[test]
    fn the_wheel_scrolls_and_the_app_is_told_when_it_settles() {
        let (list, scroll) = app_frame();
        let mut s = Surface::new(1.0);
        s.set_frame(&list, Some(&scroll)).unwrap();
        assert!(s.wheel((200.0, 300.0), (0.0, 60.0), false, 0));
        // Moving: not reported ...
        assert!(s.reports(false).is_empty());
        s.compose(200 * MS);
        // ... settled: reported once, with the region's key.
        let report = s.reports(false);
        assert_eq!(report.len(), 1);
        assert_eq!((report[0].region, report[0].key_hash), (1, 9));
        assert_eq!(report[0].offset, (0.0, 60.0));
        assert!(s.reports(true).is_empty());
        // Touchpad pixels apply at once, 1:1.
        assert!(s.wheel((200.0, 300.0), (0.0, 7.5), true, 300 * MS));
        assert_eq!(s.offset(1), (0.0, 67.5));
        // Outside the region nothing moves.
        assert!(!s.wheel((200.0, 20.0), (0.0, 60.0), false, 400 * MS));
        // A new app starts with 0 for every region: everything is told again.
        s.new_app();
        assert_eq!(s.reports(false).len(), 1);
    }

    #[test]
    fn bad_frames_are_errors_and_keep_the_old_one() {
        let (list, scroll) = app_frame();
        let mut s = Surface::new(1.0);
        s.set_frame(&list, Some(&scroll)).unwrap();
        assert!(s.set_frame(b"not a list", Some(&scroll)).is_err());
        assert!(s
            .set_frame(&list, Some(&scroll[..scroll.len() - 1]))
            .is_err());
        assert!(s.set_frame(&list, Some(&[0xff; 9])).is_err());
        assert_eq!(s.region_list().len(), 1);
        // A frame without a SCRL section has no regions: drawn unscrolled.
        s.set_frame(&list, None).unwrap();
        assert!(s.region_list().is_empty());
        assert!(!s.wheel((200.0, 300.0), (0.0, 60.0), false, 0));
        assert!(s.compose(0).is_some());
        // Nothing arrived yet: nothing to route or draw.
        let mut empty = Surface::new(1.0);
        assert_eq!(empty.pointer(Phase::Down, 1.0, 1.0, 0), Routed::Pass);
        assert!(empty.compose(0).is_none());
        assert!(!empty.wants_draw(1_000_000));
    }
}
