//! P6d rules (docs/design/layout-algorithm.md R20 and R21): `GeometryReader`
//! and custom `Layout`, absolute frames on the iPhone 16 (safe rect
//! `0, 59, 393, 759`).

use std::cell::{Cell, RefCell};

use super::*;
use crate::device::Device;
use crate::geometry::{self, Proxy, Tracker, MAX_ROUNDS};
use crate::scene::nested::{Modifier as M, Node, NodeKind};
use crate::scene::{edges, Insets};
use crate::style::ColorValue;

const SPAN: Span = Span { line: 1, col: 1 };
const IDEAL: Proposal = Proposal { w: None, h: None };

fn node(kind: NodeKind) -> Node {
    Node { kind, span: SPAN }
}

fn color() -> Node {
    node(NodeKind::Color(ColorValue::Fixed(Color {
        r: 255,
        g: 0,
        b: 0,
        a: 255,
    })))
}

fn wrap(modifier: M, child: Node) -> Node {
    node(NodeKind::Modified {
        modifier,
        child: Box::new(child),
    })
}

fn sized(w: f32, h: f32) -> Node {
    wrap(
        M::Frame {
            width: FrameDim::Fixed(w),
            height: FrameDim::Fixed(h),
            alignment: Alignment::CENTER,
        },
        color(),
    )
}

fn reader(children: Vec<Node>) -> Node {
    node(NodeKind::GeometryReader { children })
}

fn custom(children: Vec<Node>) -> Node {
    node(NodeKind::CustomLayout {
        name: "Mine".into(),
        epoch: 0,
        children,
    })
}

fn hstack(spacing: f32, children: Vec<Node>) -> Node {
    node(NodeKind::Stack {
        axis: Axis::Horizontal,
        spacing: Some(spacing),
        alignment: Alignment::CENTER,
        children,
    })
}

type MeasureFn = dyn Fn(NodeId, Proposal, &mut dyn LayoutAccess) -> Option<Size>;
type PlaceFn = dyn Fn(NodeId, Rect, Proposal, &mut dyn LayoutAccess) -> bool;

/// A scripted front-end.
struct Fake {
    measure: Box<MeasureFn>,
    place: Box<PlaceFn>,
    measures: Cell<usize>,
    places: Cell<usize>,
    seen: RefCell<Vec<Proposal>>,
}

impl Fake {
    fn new(measure: Box<MeasureFn>, place: Box<PlaceFn>) -> Self {
        Fake {
            measure,
            place,
            measures: Cell::new(0),
            places: Cell::new(0),
            seen: RefCell::new(Vec::new()),
        }
    }
}

impl LayoutCallbacks for Fake {
    fn size_that_fits(
        &self,
        node: NodeId,
        proposal: Proposal,
        pass: &mut dyn LayoutAccess,
    ) -> Option<Size> {
        self.measures.set(self.measures.get() + 1);
        self.seen.borrow_mut().push(proposal);
        (self.measure)(node, proposal, pass)
    }

    fn place_subviews(
        &self,
        node: NodeId,
        bounds: Rect,
        proposal: Proposal,
        pass: &mut dyn LayoutAccess,
    ) -> bool {
        self.places.set(self.places.get() + 1);
        (self.place)(node, bounds, proposal, pass)
    }
}

/// A row: the sum of the ideal widths, the tallest height; each subview at the
/// running x, top aligned, with the ideal proposal.
fn row() -> Fake {
    Fake::new(
        Box::new(|_, _, pass| {
            let (mut w, mut h) = (0.0_f32, 0.0_f32);
            for i in 0..pass.child_count() {
                let size = pass.measure(i, IDEAL)?;
                w += size.w;
                h = h.max(size.h);
            }
            Some(Size { w, h })
        }),
        Box::new(|_, bounds, _, pass| {
            let mut x = bounds.x;
            for i in 0..pass.child_count() {
                let Some(size) = pass.measure(i, IDEAL) else {
                    return false;
                };
                pass.place(i, (x, bounds.y), (0.0, 0.0), IDEAL);
                x += size.w;
            }
            true
        }),
    )
}

fn run(root: &Node, callbacks: Option<&dyn LayoutCallbacks>) -> (LayoutNode, Vec<String>) {
    let scene = root.to_scene().expect("scene");
    let mut text = TextSystem::new().expect("fonts");
    let mut diags = Diagnostics::new("t.swift");
    let layout = layout_root_with(
        &scene,
        &Device::Iphone16.info(),
        &mut text,
        &mut diags,
        callbacks,
    )
    .expect("layout");
    let notes = diags.into_vec().into_iter().map(|d| d.message).collect();
    (layout, notes)
}

fn find<'a>(node: &'a LayoutNode, kind: &str) -> Vec<&'a LayoutNode> {
    let mut found = Vec::new();
    if node.kind == kind {
        found.push(node);
    }
    for child in &node.children {
        found.extend(find(child, kind));
    }
    found
}

/// Frames are snapped to device pixels (a third of a point here).
macro_rules! assert_near {
    ($a:expr, $b:expr) => {{
        let (a, b) = ($a, $b);
        let ok = |x: f32, y: f32| (x - y).abs() <= 0.2;
        assert!(
            ok(a.0, b.0) && ok(a.1, b.1) && ok(a.2, b.2) && ok(a.3, b.3),
            "{a:?} is not near {b:?}"
        );
    }};
}

fn frame(node: &LayoutNode) -> (f32, f32, f32, f32) {
    let f = node.frame;
    (f.x, f.y, f.w, f.h)
}

// ---- R21 GeometryReader

#[test]
fn a_reader_takes_the_whole_proposal_and_content_sits_top_leading() {
    let root = reader(vec![sized(50.0, 30.0)]);
    let (layout, notes) = run(&root, None);
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(layout.kind, "GeometryReader");
    assert_near!(frame(&layout), (0.0, 59.0, 393.0, 759.0));
    // The content does not affect the size and is not centered.
    assert_near!(frame(&layout.children[0]), (0.0, 59.0, 50.0, 30.0));
}

#[test]
fn reader_children_overlap_at_the_corner() {
    let root = reader(vec![sized(50.0, 30.0), sized(20.0, 70.0)]);
    let (layout, _) = run(&root, None);
    assert_near!(frame(&layout.children[0]), (0.0, 59.0, 50.0, 30.0));
    assert_near!(frame(&layout.children[1]), (0.0, 59.0, 20.0, 70.0));
}

#[test]
fn reader_content_is_proposed_the_full_size() {
    // A color child fills what it is proposed.
    let root = reader(vec![color()]);
    let (layout, _) = run(&root, None);
    assert_near!(frame(&layout.children[0]), (0.0, 59.0, 393.0, 759.0));
}

#[test]
fn an_unspecified_proposal_gives_ten_by_ten() {
    let root = wrap(
        M::FixedSize {
            horizontal: true,
            vertical: true,
        },
        reader(vec![color()]),
    );
    let (layout, _) = run(&root, None);
    let reader = find(&layout, "GeometryReader")[0];
    assert_eq!((reader.frame.w, reader.frame.h), (10.0, 10.0));
}

#[test]
fn a_reader_is_greedy_in_a_stack() {
    let root = hstack(10.0, vec![reader(vec![color()]), sized(100.0, 20.0)]);
    let (layout, _) = run(&root, None);
    let reader = find(&layout, "GeometryReader")[0];
    assert_eq!((reader.frame.x, reader.frame.w), (0.0, 283.0));
}

#[test]
fn proxy_values_inside_the_safe_area() {
    let root = reader(vec![color()]);
    let (layout, _) = run(&root, None);
    let reports = geometry::proxies(&layout, &Device::Iphone16.info());
    assert_eq!(reports.len(), 1);
    let proxy = reports[0].proxy;
    assert_eq!(proxy.size, (393.0, 759.0));
    assert_eq!(proxy.origin, (0.0, 59.0));
    assert_eq!(proxy.safe, Proxy::ZERO.safe);
}

#[test]
fn a_reader_that_ignores_the_safe_area_sees_its_insets() {
    let root = wrap(
        M::IgnoresSafeArea { edges: edges::ALL },
        reader(vec![color()]),
    );
    let (layout, _) = run(&root, None);
    let proxy = geometry::proxies(&layout, &Device::Iphone16.info())[0].proxy;
    assert_eq!(proxy.size, (393.0, 852.0));
    assert_eq!(proxy.origin, (0.0, 0.0));
    assert_eq!(proxy.safe.top, 59.0);
    assert_eq!(proxy.safe.bottom, 34.0);
    assert_eq!((proxy.safe.leading, proxy.safe.trailing), (0.0, 0.0));
}

#[test]
fn a_nested_reader_reports_its_global_origin() {
    let root = wrap(
        M::Padding(Insets {
            top: 20.0,
            leading: 12.0,
            bottom: 0.0,
            trailing: 0.0,
        }),
        reader(vec![reader(vec![color()])]),
    );
    let (layout, _) = run(&root, None);
    let reports = geometry::proxies(&layout, &Device::Iphone16.info());
    assert_eq!(reports.len(), 2);
    assert_eq!(reports[0].proxy.origin, (12.0, 79.0));
    assert_eq!(reports[0].proxy.size, (381.0, 739.0));
    // The inner reader fills the outer one at its corner.
    assert_eq!(reports[1].proxy.origin, (12.0, 79.0));
}

#[test]
fn the_tracker_reports_a_change_once() {
    let device = Device::Iphone16.info();
    let (layout, _) = run(&reader(vec![color()]), None);
    let mut tracker = Tracker::new();
    let mut diags = Diagnostics::new("t.swift");
    let first = tracker.changed(&layout, &device, &mut diags);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].proxy.size, (393.0, 759.0));
    // The front-end rebuilt from it: the same layout is settled.
    assert!(tracker.changed(&layout, &device, &mut diags).is_empty());
    // A new size is a change again.
    let narrow = wrap(
        M::Frame {
            width: FrameDim::Fixed(200.0),
            height: FrameDim::UNSET,
            alignment: Alignment::CENTER,
        },
        reader(vec![color()]),
    );
    let (layout, _) = run(&narrow, None);
    let again = tracker.changed(&layout, &device, &mut diags);
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].proxy.size.0, 200.0);
    assert!(diags.into_vec().is_empty());
}

#[test]
fn the_tracker_stops_after_the_round_cap() {
    // A reader whose size never settles: every round a different width.
    let device = Device::Iphone16.info();
    let mut tracker = Tracker::new();
    let mut diags = Diagnostics::new("t.swift");
    let mut rounds = 0;
    for width in 100..130 {
        let root = wrap(
            M::Frame {
                width: FrameDim::Fixed(width as f32),
                height: FrameDim::UNSET,
                alignment: Alignment::CENTER,
            },
            reader(vec![color()]),
        );
        let (layout, _) = run(&root, None);
        if tracker.changed(&layout, &device, &mut diags).is_empty() {
            break;
        }
        rounds += 1;
    }
    assert_eq!(rounds, MAX_ROUNDS);
    let notes = diags.into_vec();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].code, "OI3060");
    assert!(notes[0].message.contains("8 rounds"));
}

#[test]
fn the_tracker_forgets_readers_that_are_gone() {
    let device = Device::Iphone16.info();
    let mut tracker = Tracker::new();
    let mut diags = Diagnostics::new("t.swift");
    let (with, _) = run(&reader(vec![color()]), None);
    assert_eq!(tracker.changed(&with, &device, &mut diags).len(), 1);
    let (without, _) = run(&color(), None);
    assert!(tracker.changed(&without, &device, &mut diags).is_empty());
    // The same node id back again is new to the front-end: reported again.
    assert_eq!(tracker.changed(&with, &device, &mut diags).len(), 1);
}

// ---- R20 custom Layout

#[test]
fn a_custom_row_measures_and_places_its_subviews() {
    let root = custom(vec![sized(40.0, 20.0), sized(60.0, 30.0)]);
    let fake = row();
    let (layout, notes) = run(&root, Some(&fake));
    assert!(notes.is_empty(), "{notes:?}");
    assert_eq!(layout.kind, "CustomLayout");
    // 100 x 30 centered in 0, 59, 393, 759.
    assert_near!(frame(&layout), (146.5, 423.5, 100.0, 30.0));
    assert_near!(frame(&layout.children[0]), (146.5, 423.5, 40.0, 20.0));
    assert_near!(frame(&layout.children[1]), (186.5, 423.5, 60.0, 30.0));
    // Each callback ran once: results are cached and placement happens once.
    assert_eq!(fake.measures.get(), 1);
    assert_eq!(fake.places.get(), 1);
}

#[test]
fn place_honours_the_anchor() {
    let fake = Fake::new(
        Box::new(|_, _, _| Some(Size { w: 200.0, h: 100.0 })),
        Box::new(|_, bounds, _, pass| {
            // Center of the bounds, centered anchor: the subview is centered.
            pass.place(
                0,
                (bounds.x + bounds.w / 2.0, bounds.y + bounds.h / 2.0),
                (0.5, 0.5),
                IDEAL,
            );
            // Bottom trailing corner of the bounds.
            pass.place(
                1,
                (bounds.x + bounds.w, bounds.y + bounds.h),
                (1.0, 1.0),
                IDEAL,
            );
            true
        }),
    );
    let root = custom(vec![sized(40.0, 20.0), sized(10.0, 10.0)]);
    let (layout, _) = run(&root, Some(&fake));
    let (x, y) = (layout.frame.x, layout.frame.y);
    assert_near!(frame(&layout.children[0]), (x + 80.0, y + 40.0, 40.0, 20.0));
    assert_near!(
        frame(&layout.children[1]),
        (x + 190.0, y + 90.0, 10.0, 10.0)
    );
}

#[test]
fn the_proposal_of_place_reaches_the_subview() {
    let fake = Fake::new(
        Box::new(|_, _, _| Some(Size { w: 300.0, h: 100.0 })),
        Box::new(|_, bounds, _, pass| {
            let half = Proposal {
                w: Some(bounds.w / 2.0),
                h: Some(bounds.h),
            };
            pass.place(0, (bounds.x, bounds.y), (0.0, 0.0), half);
            true
        }),
    );
    // A color fills what it is proposed.
    let root = custom(vec![color()]);
    let (layout, _) = run(&root, Some(&fake));
    assert_eq!(
        (layout.children[0].frame.w, layout.children[0].frame.h),
        (150.0, 100.0)
    );
}

#[test]
fn the_callback_gets_the_proposal_of_the_parent() {
    let fake = row();
    // A fixed frame proposes its size to the layout.
    let root = wrap(
        M::Frame {
            width: FrameDim::Fixed(250.0),
            height: FrameDim::Fixed(80.0),
            alignment: Alignment::CENTER,
        },
        custom(vec![sized(10.0, 10.0)]),
    );
    run(&root, Some(&fake));
    assert_eq!(
        fake.seen.borrow()[0],
        Proposal {
            w: Some(250.0),
            h: Some(80.0)
        }
    );
}

#[test]
fn stacks_probe_a_custom_layout_with_zero_and_infinity() {
    let fake = row();
    let root = hstack(0.0, vec![custom(vec![sized(10.0, 10.0)]), color()]);
    run(&root, Some(&fake));
    let seen = fake.seen.borrow();
    assert!(seen.iter().any(|p| p.w == Some(0.0)), "{seen:?}");
    assert!(seen.iter().any(|p| p.w == Some(f32::INFINITY)), "{seen:?}");
}

#[test]
fn an_unplaced_subview_is_centered_and_reported() {
    let fake = Fake::new(
        Box::new(|_, _, _| Some(Size { w: 100.0, h: 60.0 })),
        Box::new(|_, bounds, _, pass| {
            pass.place(0, (bounds.x, bounds.y), (0.0, 0.0), IDEAL);
            true
        }),
    );
    let root = custom(vec![sized(10.0, 10.0), sized(20.0, 20.0)]);
    let (layout, notes) = run(&root, Some(&fake));
    let (x, y) = (layout.frame.x, layout.frame.y);
    assert_near!(frame(&layout.children[1]), (x + 40.0, y + 20.0, 20.0, 20.0));
    assert!(
        notes.iter().any(|n| n.contains("did not place 1 subview")),
        "{notes:?}"
    );
}

#[test]
fn a_subview_placed_twice_keeps_the_last_placement() {
    let fake = Fake::new(
        Box::new(|_, _, _| Some(Size { w: 100.0, h: 60.0 })),
        Box::new(|_, bounds, _, pass| {
            pass.place(0, (bounds.x, bounds.y), (0.0, 0.0), IDEAL);
            pass.place(0, (bounds.x + 30.0, bounds.y + 5.0), (0.0, 0.0), IDEAL);
            true
        }),
    );
    let (layout, notes) = run(&custom(vec![sized(10.0, 10.0)]), Some(&fake));
    let (x, y) = (layout.frame.x, layout.frame.y);
    assert_near!(frame(&layout.children[0]), (x + 30.0, y + 5.0, 10.0, 10.0));
    assert!(
        notes.iter().any(|n| n.contains("more than once")),
        "{notes:?}"
    );
}

#[test]
fn without_callbacks_the_subviews_overlap_and_a_note_says_so() {
    let root = custom(vec![sized(40.0, 20.0), sized(60.0, 30.0)]);
    let (layout, notes) = run(&root, None);
    assert_near!(frame(&layout), (166.5, 423.5, 60.0, 30.0));
    assert_near!(frame(&layout.children[0]), (166.5, 423.5, 40.0, 20.0));
    assert_near!(frame(&layout.children[1]), (166.5, 423.5, 60.0, 30.0));
    assert_eq!(notes.len(), 1);
    assert!(notes[0].contains("did not run"), "{notes:?}");
}

#[test]
fn a_bad_size_from_the_callback_becomes_zero() {
    let fake = Fake::new(
        Box::new(|_, _, _| {
            Some(Size {
                w: f32::INFINITY,
                h: 5.0,
            })
        }),
        Box::new(|_, _, _, _| true),
    );
    let (layout, notes) = run(&custom(vec![]), Some(&fake));
    assert_eq!((layout.frame.w, layout.frame.h), (0.0, 0.0));
    assert!(
        notes.iter().any(|n| n.contains("returned the size")),
        "{notes:?}"
    );
}

#[test]
fn measuring_a_missing_subview_fails_softly() {
    let fake = Fake::new(
        Box::new(|_, _, pass| {
            assert!(pass.measure(5, IDEAL).is_none());
            Some(Size { w: 1.0, h: 1.0 })
        }),
        Box::new(|_, _, _, pass| {
            assert!(!pass.place(5, (0.0, 0.0), (0.0, 0.0), IDEAL));
            true
        }),
    );
    let (layout, _) = run(&custom(vec![]), Some(&fake));
    assert_eq!((layout.frame.w, layout.frame.h), (1.0, 1.0));
}

#[test]
fn custom_layouts_nest() {
    // Rust -> callback -> Rust -> callback -> Rust: the inner row is a subview
    // of the outer one, which is a row too.
    let fake = row();
    let inner = custom(vec![sized(10.0, 10.0), sized(20.0, 25.0)]);
    let root = custom(vec![inner, sized(5.0, 5.0)]);
    let (layout, notes) = run(&root, Some(&fake));
    assert!(notes.is_empty(), "{notes:?}");
    let (x, y) = (layout.frame.x, layout.frame.y);
    assert_eq!((layout.frame.w, layout.frame.h), (35.0, 25.0));
    let outer = &layout.children;
    assert_near!(frame(&outer[0]), (x, y, 30.0, 25.0));
    assert_near!(frame(&outer[0].children[1]), (x + 10.0, y, 20.0, 25.0));
    assert_near!(frame(&outer[1]), (x + 30.0, y, 5.0, 5.0));
}

#[test]
fn a_reader_inside_a_custom_layout_gets_its_cell() {
    let fake = Fake::new(
        Box::new(|_, _, _| Some(Size { w: 200.0, h: 100.0 })),
        Box::new(|_, bounds, _, pass| {
            let cell = Proposal {
                w: Some(bounds.w / 2.0),
                h: Some(bounds.h),
            };
            pass.place(0, (bounds.x + 100.0, bounds.y), (0.0, 0.0), cell);
            true
        }),
    );
    let root = custom(vec![reader(vec![color()])]);
    let (layout, _) = run(&root, Some(&fake));
    let reports = geometry::proxies(&layout, &Device::Iphone16.info());
    assert!((reports[0].proxy.size.0 - 100.0).abs() < 0.2);
    assert_eq!(reports[0].proxy.size.1, 100.0);
    assert!((reports[0].proxy.origin.0 - layout.frame.x - 100.0).abs() < 0.2);
}
