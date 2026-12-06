//! Compositor tests on the iPhone 16 (safe rect `0, 59, 393, 759`), with
//! absolute frames. Scroll views here are the `column` of the layout tests: 20
//! buttons of 100 pt, content 2000 pt, max offset 1241.

use super::*;
use crate::device::Device;
use crate::display::{paint_view_frame, rasterize};
use crate::layout::scroll_tests::*;
use crate::layout::LayoutNode;
use crate::scene::nested::{Modifier as M, Node};
use crate::scene::Axis;
use crate::style::{Color, EnvValue};
use crate::text::TextSystem;

const MAX: f32 = 2000.0 - SAFE_HEIGHT;

fn frame_of(layout: &LayoutNode) -> Frame {
    paint_view_frame(layout, &Device::Iphone16.info())
}

#[test]
fn paint_keeps_content_coordinates_and_the_regions_know_the_viewport() {
    let layout = layout(&column(20));
    let frame = frame_of(&layout);
    assert_eq!(frame.regions.len(), 1);
    let region = frame.regions[0];
    assert_eq!(region.id, 1);
    assert_eq!(region.parent, None);
    assert_eq!(
        (region.viewport.y, region.viewport.h),
        (SAFE_TOP, SAFE_HEIGHT)
    );
    assert_eq!(region.content, (393.0, 2000.0));
    assert_eq!(region.max_offset, (0.0, MAX));
    // The layout does not know the offset: the last row is at 1900 below the top.
    let last = find(&layout, "Button")[19].frame;
    assert_frame(last, (0.0, SAFE_TOP + 1900.0, 393.0, 100.0));
    // The display list wraps the content in a region, nothing else.
    let ops = &frame.list.ops;
    assert_eq!(ops.first(), Some(&Op::PushScroll { region: 1 }));
    assert_eq!(ops.last(), Some(&Op::PopScroll));
}

#[test]
fn scroll_to_clamps_to_the_content_and_ignores_unscrollable_axes() {
    let layout = layout(&column(20));
    let regions = regions(&layout);
    let mut c = Compositor::new();
    assert_eq!(c.offset(1), (0.0, 0.0));
    assert_eq!(c.scroll_to(&regions, 1, 0.0, 300.0), Ok((0.0, 300.0)));
    assert_eq!(c.offset(1), (0.0, 300.0));
    // Absolute, not relative.
    assert_eq!(c.scroll_to(&regions, 1, 0.0, 120.0), Ok((0.0, 120.0)));
    assert_eq!(c.scroll_to(&regions, 1, 0.0, 99_999.0), Ok((0.0, MAX)));
    assert_eq!(c.scroll_to(&regions, 1, 0.0, -40.0), Ok((0.0, 0.0)));
    // The view only scrolls vertically.
    assert_eq!(c.scroll_to(&regions, 1, 50.0, 10.0), Ok((0.0, 10.0)));
    // Not finite counts as 0; an unknown node is an error.
    assert_eq!(
        c.scroll_to(&regions, 1, f32::NAN, f32::INFINITY),
        Ok((0.0, 0.0))
    );
    assert_eq!(
        c.scroll_to(&regions, 2, 0.0, 10.0),
        Err(ScrollError::UnknownRegion)
    );
}

#[test]
fn a_disabled_region_ignores_input_but_not_scroll_to() {
    let root = wrap(M::Environment(EnvValue::ScrollDisabled(true)), column(20));
    let layout = layout(&root);
    let regions = regions(&layout);
    assert!(regions[0].disabled);
    let mut c = Compositor::new();
    assert_eq!(c.wheel(&regions, 100.0, 300.0, 0.0, 50.0), None);
    assert_eq!(c.offset(regions[0].id), (0.0, 0.0));
    // `scrollTo` from code is not user input.
    assert_eq!(
        c.scroll_to(&regions, regions[0].id, 0.0, 50.0),
        Ok((0.0, 50.0))
    );
}

#[test]
fn sync_forgets_gone_regions_and_clamps_to_shrunken_content() {
    let layout20 = layout(&column(20));
    let regions20 = regions(&layout20);
    let mut c = Compositor::new();
    c.scroll_to(&regions20, 1, 0.0, 1200.0).unwrap();
    // The same view with fewer rows (max offset 400 - 759 < 0 -> 0 here, so use 12).
    let layout12 = self::layout(&column(12));
    let regions12 = regions(&layout12);
    assert_eq!(regions12[0].max_offset, (0.0, 1200.0 - SAFE_HEIGHT));
    c.sync(&regions12);
    assert_eq!(c.offset(1), (0.0, 1200.0 - SAFE_HEIGHT));
    // A region that is gone takes its offset with it.
    c.sync(&[]);
    assert_eq!(c.offset(1), (0.0, 0.0));
    assert_eq!(c, Compositor::new());
}

#[test]
fn the_screen_layout_applies_the_offset_and_leaves_the_layout_alone() {
    let layout = layout(&column(20));
    let regions = regions(&layout);
    let mut c = Compositor::new();
    c.scroll_to(&regions, 1, 0.0, 300.0).unwrap();
    let screen = c.screen_layout(&layout);
    assert_frame(
        find(&screen, "Button")[0].frame,
        (0.0, SAFE_TOP - 300.0, 393.0, 100.0),
    );
    // The scroll view itself, and its viewport, stay put.
    assert_frame(screen.frame, (0.0, SAFE_TOP, 393.0, SAFE_HEIGHT));
    assert_eq!(
        screen.scroll_info().unwrap().viewport,
        layout.scroll_info().unwrap().viewport
    );
    // The original is untouched.
    assert_frame(
        find(&layout, "Button")[0].frame,
        (0.0, SAFE_TOP, 393.0, 100.0),
    );
    // At the end the last row ends at the bottom of the viewport.
    c.scroll_to(&regions, 1, 0.0, 99_999.0).unwrap();
    let screen = c.screen_layout(&layout);
    assert_frame(
        find(&screen, "Button")[19].frame,
        (0.0, SAFE_TOP + SAFE_HEIGHT - 100.0, 393.0, 100.0),
    );
}

#[test]
fn horizontal_and_two_axis_offsets_move_the_content_sideways() {
    let cells = (0..10).map(|_| sized(Some(100.0), None, color())).collect();
    let layout = layout(&scroll_view(true, false, stack(Axis::Horizontal, cells)));
    let regions = regions(&layout);
    let mut c = Compositor::new();
    // The vertical offset is ignored on a horizontal view.
    assert_eq!(c.scroll_to(&regions, 1, 250.0, 40.0), Ok((250.0, 0.0)));
    let screen = c.screen_layout(&layout);
    let colors = find(&screen, "Color");
    assert_frame(colors[0].frame, (-250.0, SAFE_TOP, 100.0, SAFE_HEIGHT));
    assert_frame(colors[3].frame, (50.0, SAFE_TOP, 100.0, SAFE_HEIGHT));

    let both = layout_of_both();
    let regions = self::regions(&both);
    assert_eq!(c.scroll_to(&regions, 1, 100.0, 100.0), Ok((100.0, 100.0)));
    assert_frame(
        find(&c.screen_layout(&both), "Color")[0].frame,
        (-100.0, SAFE_TOP - 100.0, 600.0, 900.0),
    );
}

fn layout_of_both() -> LayoutNode {
    layout(&scroll_view(
        true,
        true,
        sized(Some(600.0), Some(900.0), color()),
    ))
}

#[test]
fn flatten_replaces_a_region_by_a_clip_and_a_translation_and_adds_the_indicator() {
    let layout = layout(&column(20));
    let frame = frame_of(&layout);
    let mut c = Compositor::new();
    c.scroll_to(&frame.regions, 1, 0.0, 620.5).unwrap();
    let list = c.flatten(&frame, 0);
    let ops = &list.ops;
    assert_eq!(
        ops[0],
        Op::PushClip {
            rect: [0.0, SAFE_TOP, 393.0, SAFE_HEIGHT],
            shape: Shape::Rectangle
        }
    );
    assert_eq!(
        ops[1],
        Op::PushTranslate {
            dx: 0.0,
            dy: -620.5
        }
    );
    assert!(!ops
        .iter()
        .any(|op| matches!(op, Op::PushScroll { .. } | Op::PopScroll)));
    // The region closes before the indicator is drawn on top of it.
    let pop_translate = ops.iter().rposition(|op| *op == Op::PopTranslate).unwrap();
    assert_eq!(ops[pop_translate + 1], Op::PopClip);
    let bars: Vec<_> = ops
        .iter()
        .enumerate()
        .filter(|(_, op)| matches!(op, Op::FillRRect { .. }))
        .collect();
    assert_eq!(bars.len(), 1, "one vertical indicator");
    assert!(bars[0].0 > pop_translate);
    let Op::FillRRect { rect, radius, .. } = bars[0].1 else {
        unreachable!()
    };
    // Track: 759 - 2*2 = 755 pt. Thumb: 755 * 759 / 2000 = 286.5 pt. At half
    // the scrollable range (620.5 of 1241) it sits in the middle of the track.
    assert_eq!(*radius, 1.5);
    assert!((rect[0] - (393.0 - 3.0 - 2.0)).abs() < 0.01, "{rect:?}");
    assert!(
        (rect[2] - 3.0).abs() < 0.01 && (rect[3] - 286.5).abs() < 0.6,
        "{rect:?}"
    );
    let middle = SAFE_TOP + 2.0 + (755.0 - rect[3]) / 2.0;
    assert!((rect[1] - middle).abs() < 0.6, "{rect:?} vs {middle}");
    // The result is a plain, balanced list that survives the wire format.
    assert_eq!(DisplayList::parse(&list.encode()).unwrap(), list);
}

#[test]
fn indicators_follow_the_environment_and_the_content_size() {
    let hidden = layout(&wrap(
        M::Environment(EnvValue::ScrollIndicators(false)),
        column(20),
    ));
    let list = Compositor::new().flatten(&frame_of(&hidden), 0);
    assert!(!list.ops.iter().any(|op| matches!(op, Op::FillRRect { .. })));
    // Nothing to scroll to: no indicator.
    let short = layout(&scroll_view(
        false,
        true,
        sized(Some(100.0), Some(200.0), color()),
    ));
    let list = Compositor::new().flatten(&frame_of(&short), 0);
    assert!(!list.ops.iter().any(|op| matches!(op, Op::FillRRect { .. })));
    // A disabled view shows none either.
    let disabled = layout(&wrap(
        M::Environment(EnvValue::ScrollDisabled(true)),
        column(20),
    ));
    let list = Compositor::new().flatten(&frame_of(&disabled), 0);
    assert!(!list.ops.iter().any(|op| matches!(op, Op::FillRRect { .. })));
}

#[test]
fn flatten_drops_ops_outside_the_visible_content() {
    let layout = layout(&column(20));
    let frame = frame_of(&layout);
    let all = frame.list.ops.len();
    let mut c = Compositor::new();
    let flat = c.flatten(&frame, 0).ops;
    // Rows below the viewport are not kept: 20 rows, about 8 visible.
    assert!(flat.len() < all, "{} !< {all}", flat.len());
    c.scroll_to(&frame.regions, 1, 0.0, 1000.0).unwrap();
    let scrolled = c.flatten(&frame, 0).ops;
    let rect_ys = |ops: &[Op]| -> Vec<f32> {
        ops.iter()
            .filter_map(|op| match op {
                Op::FillShape { rect, .. } => Some(rect[1]),
                _ => None,
            })
            .collect()
    };
    let ys = rect_ys(&scrolled);
    assert!(!ys.is_empty());
    // Everything kept intersects the visible content [1059 - 59, ...).
    let top = SAFE_TOP + 1000.0;
    assert!(ys
        .iter()
        .all(|y| *y + 100.0 > top && *y < top + SAFE_HEIGHT));
    assert!(ys.len() < 20);
}

fn pixel(map: &tiny_skia::Pixmap, x: u32, y: u32) -> (u8, u8, u8) {
    let p = map.pixel(x, y).unwrap();
    (p.red(), p.green(), p.blue())
}

#[test]
fn the_viewport_clips_the_scrolled_content_when_rasterized() {
    // A white 100 pt header above a scroll view of red content.
    let white = {
        let mut n = color();
        if let crate::scene::nested::NodeKind::Color(value) = &mut n.kind {
            *value = crate::style::ColorValue::Fixed(Color {
                r: 255,
                g: 255,
                b: 255,
                a: 255,
            });
        }
        n
    };
    let header = sized(None, Some(100.0), white);
    let content = sized(None, Some(2000.0), color());
    let root = stack(
        Axis::Vertical,
        vec![header, scroll_view(false, true, content)],
    );
    let layout = layout(&root);
    let frame = frame_of(&layout);
    let mut c = Compositor::new();
    let id = frame.regions[0].id;
    c.scroll_to(&frame.regions, id, 0.0, 350.0).unwrap();
    let list = c.flatten(&frame, 0);
    let scale = Device::Iphone16.info().scale as f32;
    let mut text = TextSystem::new().unwrap();
    let map = rasterize(&list, scale, &mut text).unwrap();
    let at = |y: f32| pixel(&map, (100.0 * scale) as u32, (y * scale) as u32);
    // The header band (59..159) stays white although the content is scrolled
    // up under it; the viewport (159..818) shows the content.
    assert_eq!(at(100.0), (255, 255, 255));
    assert_eq!(at(300.0), (255, 0, 0));
    assert_eq!(at(817.0), (255, 0, 0));
    // A frame that was not flattened cannot be rasterized.
    assert!(rasterize(&frame.list, scale, &mut text).is_err());
}

#[test]
fn hit_tests_use_the_screen_layout_and_stop_at_the_viewport() {
    let title = sized(None, Some(100.0), color());
    let root = stack(Axis::Vertical, vec![title, column(20)]);
    let layout = layout(&root);
    let regions = regions(&layout);
    // Node ids in pre-order: 1 stack, 2 title frame, 3 color, 4 scroll view,
    // 5 content stack, 6 + 3*row the button of a row.
    let button = |row: u64| 6 + 3 * row;
    let mut c = Compositor::new();
    // At offset 0 the first row is right under the title.
    let hit = |c: &Compositor, x: f32, y: f32| c.screen_layout(&layout).hit_button(x, y);
    assert_eq!(hit(&c, 100.0, SAFE_TOP + 110.0), Some(button(0)));
    assert_eq!(regions[0].id, 4);
    c.scroll_to(&regions, 4, 0.0, 350.0).unwrap();
    // The viewport starts at y 159. Content y = (y - 159) + 350: y 200 is 391,
    // row 3.
    assert_eq!(hit(&c, 100.0, 200.0), Some(button(3)));
    assert_eq!(hit(&c, 100.0, 208.0), Some(button(3)));
    // Row 3 is partly scrolled up under the title: its frame reaches y 150,
    // but the viewport clips it, so the point hits nothing.
    let screen = c.screen_layout(&layout);
    let row3 = find(&screen, "Button")[3].frame;
    assert!(row3.y < 150.0 && row3.y + row3.h > 150.0, "{row3:?}");
    assert_eq!(hit(&c, 100.0, 150.0), None);
    assert_eq!(hit(&c, 100.0, 60.0), None);
    // Below the last row nothing is left after the maximum offset.
    c.scroll_to(&regions, 4, 0.0, 99_999.0).unwrap();
    assert_eq!(hit(&c, 100.0, 817.0), Some(button(19)));
}

/// An outer vertical scroll view holding a short inner one (200 pt of a
/// 1000 pt content) and 2000 pt below it.
fn nested() -> LayoutNode {
    let inner = sized(
        None,
        Some(200.0),
        scroll_view(false, true, sized(None, Some(1000.0), color())),
    );
    let outer = scroll_view(
        false,
        true,
        stack(
            Axis::Vertical,
            vec![inner, sized(None, Some(2000.0), color())],
        ),
    );
    layout(&outer)
}

#[test]
fn wheel_input_goes_to_the_innermost_region_that_can_move_and_chains_outwards() {
    let layout = nested();
    let regions = regions(&layout);
    assert_eq!(regions.len(), 2);
    let (outer, inner) = (regions[0], regions[1]);
    assert_eq!(outer.id, 1);
    assert_eq!(inner.parent, Some(1));
    assert_eq!(inner.viewport.h, 200.0);
    let mut c = Compositor::new();
    // Over the inner view: it takes the wheel.
    assert_eq!(c.wheel(&regions, 100.0, 100.0, 0.0, 60.0), Some(inner.id));
    assert_eq!(c.offset(inner.id), (0.0, 60.0));
    assert_eq!(c.offset(outer.id), (0.0, 0.0));
    // Over the lower part: the outer one.
    assert_eq!(c.wheel(&regions, 100.0, 400.0, 0.0, 60.0), Some(outer.id));
    assert_eq!(c.offset(outer.id), (0.0, 60.0));
    // The inner view scrolls to its end (800), then hands the wheel on.
    assert_eq!(c.wheel(&regions, 100.0, 100.0, 0.0, 5000.0), Some(inner.id));
    assert_eq!(c.offset(inner.id), (0.0, 800.0));
    // The outer view has moved by 60, so the inner viewport is at y 59 - 60
    // on screen: y 100 is still inside it.
    assert_eq!(c.wheel(&regions, 100.0, 100.0, 0.0, 60.0), Some(outer.id));
    assert_eq!(c.offset(outer.id), (0.0, 120.0));
    // Scrolling back up is still the inner view's.
    assert_eq!(c.wheel(&regions, 100.0, 100.0, 0.0, -60.0), Some(inner.id));
    assert_eq!(c.offset(inner.id), (0.0, 740.0));
    // A point outside every viewport finds nothing.
    assert_eq!(c.wheel(&regions, 100.0, 20.0, 0.0, 60.0), None);
    // A wheel that cannot move anything reports nothing.
    let mut c = Compositor::new();
    assert_eq!(c.wheel(&regions, 100.0, 400.0, 0.0, -60.0), None);
    assert_eq!(c.wheel(&regions, 100.0, 400.0, 60.0, 0.0), None, "sideways");
    // `input` is the same thing.
    assert_eq!(
        c.input(
            &regions,
            Input::Wheel {
                x: 100.0,
                y: 100.0,
                dx: 0.0,
                dy: 30.0
            }
        ),
        Some(inner.id)
    );
}

#[test]
fn a_nested_viewport_moves_with_the_region_around_it() {
    let layout = nested();
    let regions = regions(&layout);
    let mut c = Compositor::new();
    c.scroll_to(&regions, 1, 0.0, 100.0).unwrap();
    c.scroll_to(&regions, regions[1].id, 0.0, 50.0).unwrap();
    let screen = c.screen_layout(&layout);
    let inner = screen.find(regions[1].id).unwrap();
    // The inner view is 100 pt up on screen, its content a further 50.
    assert_frame(inner.frame, (0.0, SAFE_TOP - 100.0, 393.0, 200.0));
    assert_eq!(inner.scroll_info().unwrap().viewport, inner.frame);
    assert_frame(
        find(inner, "Color")[0].frame,
        (0.0, SAFE_TOP - 150.0, 393.0, 1000.0),
    );
    // Its flattened form nests: clip, translate, clip, translate.
    let frame = frame_of(&layout);
    let ops = c.flatten(&frame, 0).ops;
    let translates: Vec<f32> = ops
        .iter()
        .filter_map(|op| match op {
            Op::PushTranslate { dy, .. } => Some(*dy),
            _ => None,
        })
        .collect();
    assert_eq!(translates, vec![-100.0, -50.0]);
}

#[test]
fn offsets_belong_to_the_compositor_not_to_a_layout_pass() {
    // Two layouts of the same scene give the same regions; the offsets of the
    // compositor survive them and a `sync`.
    let a = layout(&column(20));
    let mut c = Compositor::new();
    c.scroll_to(&regions(&a), 1, 0.0, 77.0).unwrap();
    let b = layout(&column(20));
    c.sync(&regions(&b));
    assert_eq!(c.offset(1), (0.0, 77.0));
    assert_frame(find(&b, "Button")[0].frame, (0.0, SAFE_TOP, 393.0, 100.0));
    let _: Option<Node> = None;
}
