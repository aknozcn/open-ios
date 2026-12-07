//! Curves at fixed times and the animator on small scenes. Times are in
//! microseconds on a clock the tests move by hand.

use super::*;
use crate::device::Device;
use crate::diag::Diagnostics;
use crate::display::{paint_frame, rasterize};
use crate::layout::layout_root;
use crate::scene::{Alignment, FrameDim, Op, SceneNode, Span, Transaction};
use crate::style::ColorValue;
use crate::text::TextSystem;

const MS: u64 = 1000;
const SPAN: Span = Span { line: 1, col: 1 };

fn linear(seconds: f32) -> AnimSpec {
    AnimSpec::new(Curve::Linear { duration: seconds })
}

fn close(a: f32, b: f32, tolerance: f32) {
    assert!((a - b).abs() <= tolerance, "{a} != {b} (+-{tolerance})");
}

fn at(spec: AnimSpec, ms: u64) -> Sample {
    Timing::new(spec).at(ms * MS)
}

// ---- curves -----------------------------------------------------------

#[test]
fn linear_goes_straight_and_stops() {
    let spec = linear(0.4);
    close(at(spec, 0).progress, 0.0, 1e-6);
    close(at(spec, 100).progress, 0.25, 1e-5);
    close(at(spec, 200).progress, 0.5, 1e-5);
    assert!(!at(spec, 399).done);
    assert_eq!(
        at(spec, 400),
        Sample {
            progress: 1.0,
            done: true
        }
    );
    assert_eq!(at(spec, 5000).progress, 1.0);
    assert_eq!(Timing::new(spec).total_us(), Some(400_000));
}

#[test]
fn ease_curves_start_and_end_where_linear_does_and_bend_the_right_way() {
    let ease_in = |ms| at(AnimSpec::new(Curve::EaseIn { duration: 1.0 }), ms).progress;
    let ease_out = |ms| at(AnimSpec::new(Curve::EaseOut { duration: 1.0 }), ms).progress;
    let ease_in_out = |ms| at(AnimSpec::new(Curve::EaseInOut { duration: 1.0 }), ms).progress;
    let all: [&dyn Fn(u64) -> f32; 3] = [&ease_in, &ease_out, &ease_in_out];
    for f in all {
        close(f(0), 0.0, 1e-4);
        close(f(999), 1.0, 0.01);
    }
    // Ease in is slow at first, ease out is fast at first, in-out is symmetric.
    assert!(ease_in(250) < 0.25);
    assert!(ease_out(250) > 0.25);
    close(ease_in_out(500), 0.5, 1e-3);
    close(ease_in_out(250) + ease_in_out(750), 1.0, 2e-3);
    // Monotonic.
    for f in all {
        let values: Vec<f32> = (0..=20).map(|i| f(i * 50)).collect();
        assert!(values.windows(2).all(|w| w[1] >= w[0] - 1e-6), "{values:?}");
    }
    // Known values of the CSS curves.
    close(ease_in(500), 0.3154, 0.003);
    close(ease_out(500), 0.6846, 0.003);
    close(ease_in_out(250), 0.1291, 0.003);
}

#[test]
fn a_critically_damped_spring_matches_the_memo() {
    let spring = AnimSpec::new(Curve::Spring {
        response: 0.5,
        damping: 1.0,
    });
    close(at(spring, 100).progress, 0.358, 0.001);
    close(at(spring, 200).progress, 0.715, 0.001);
    assert!(at(spring, 100).progress < at(spring, 200).progress);
    // Done when within a thousandth: 9.2 / omega is about 0.73 s.
    let total = Timing::new(spring).total_us().expect("ends");
    assert!((700_000..800_000).contains(&total), "{total}");
    assert!(!at(spring, 600).done);
    assert!(at(spring, 800).done);
    assert_eq!(at(spring, 800).progress, 1.0);
}

#[test]
fn springs_overshoot_when_they_bounce_and_do_not_when_over_damped() {
    let bouncy = AnimSpec::new(Curve::Spring {
        response: 0.5,
        damping: 0.7,
    });
    let peak = (0..=100)
        .map(|i| at(bouncy, i * 10).progress)
        .fold(0.0f32, f32::max);
    assert!(peak > 1.02, "{peak}");
    close(peak, 1.046, 0.01);
    let heavy = AnimSpec::new(Curve::Spring {
        response: 0.5,
        damping: 2.0,
    });
    let values: Vec<f32> = (0..=150).map(|i| at(heavy, i * 10).progress).collect();
    assert!(values.iter().all(|v| *v <= 1.0 + 1e-5), "{values:?}");
    assert!(values.windows(2).all(|w| w[1] >= w[0] - 1e-6));
    // Both end at 1 and say so.
    assert!(at(bouncy, 5000).done && at(heavy, 20000).done);
}

#[test]
fn an_interpolating_spring_follows_its_physics() {
    // omega = sqrt(100 / 1) = 10 rad/s, zeta = 15 / (2 * 10) = 0.75.
    let spring = AnimSpec::new(Curve::InterpolatingSpring {
        mass: 1.0,
        stiffness: 100.0,
        damping: 15.0,
    });
    // Underdamped: 1 - e^(-zeta w t) (cos(wd t) + zeta w / wd sin(wd t)), wd = 6.614.
    close(at(spring, 100).progress, 0.2982, 0.002);
    close(at(spring, 300).progress, 0.9329, 0.003);
    assert!(at(spring, 3000).done);
    // A spring without mass or stiffness has nothing to move: instant.
    let broken = AnimSpec::new(Curve::InterpolatingSpring {
        mass: 0.0,
        stiffness: 0.0,
        damping: 0.0,
    });
    assert!(at(broken, 0).done);
}

#[test]
fn delay_repeat_autoreverse_and_speed() {
    // A delay holds the start value.
    let delayed = AnimSpec {
        delay: 0.5,
        ..linear(1.0)
    };
    assert_eq!(at(delayed, 499).progress, 0.0);
    close(at(delayed, 1000).progress, 0.5, 1e-5);
    assert!(at(delayed, 1500).done);
    assert_eq!(Timing::new(delayed).total_us(), Some(1_500_000));
    // Speed 2 takes half the time (the delay is not scaled).
    let fast = AnimSpec {
        speed: 2.0,
        ..linear(1.0)
    };
    close(at(fast, 250).progress, 0.5, 1e-5);
    assert!(at(fast, 500).done);
    // Three plays, each from 0 again.
    let thrice = AnimSpec {
        repeat_count: 3,
        ..linear(1.0)
    };
    close(at(thrice, 1250).progress, 0.25, 1e-5);
    close(at(thrice, 2500).progress, 0.5, 1e-5);
    assert!(!at(thrice, 2999).done);
    assert!(at(thrice, 3000).done);
    // Auto-reversing: the second play goes back.
    let back = AnimSpec {
        repeat_count: 2,
        autoreverses: true,
        ..linear(1.0)
    };
    close(at(back, 250).progress, 0.25, 1e-5);
    close(at(back, 1250).progress, 0.75, 1e-5);
    assert!(at(back, 2000).done);
    // For ever: never done, and the same every period.
    let forever = AnimSpec {
        forever: true,
        autoreverses: true,
        ..linear(1.0)
    };
    for k in 0..5 {
        let a = at(forever, k * 2000 + 300);
        assert!(!a.done);
        close(a.progress, 0.3, 1e-4);
        close(at(forever, k * 2000 + 1300).progress, 0.7, 1e-4);
    }
    assert!(Timing::new(forever).forever());
    assert_eq!(Timing::new(forever).total_us(), None);
}

#[test]
fn none_zero_length_and_odd_numbers_are_instant_or_clamped() {
    assert!(at(AnimSpec::new(Curve::None), 0).done);
    assert!(at(linear(0.0), 0).done);
    assert!(at(linear(-3.0), 0).done);
    // A speed of 0 or less is clamped, never a division by zero.
    let stuck = AnimSpec {
        speed: 0.0,
        ..linear(1.0)
    };
    assert!(at(stuck, 10).progress.is_finite());
    let odd = AnimSpec {
        speed: f32::INFINITY,
        delay: f32::INFINITY,
        ..linear(1.0)
    };
    assert!(at(odd, 10).progress.is_finite());
}

// ---- scenes -----------------------------------------------------------

fn node(id: NodeId, kind: Kind, children: &[NodeId]) -> Op {
    Op::Create(SceneNode {
        id,
        kind,
        children: children.to_vec(),
        span: SPAN,
        view_name: None,
    })
}

fn set(id: NodeId, kind: Kind) -> Op {
    Op::SetProps {
        id,
        kind,
        span: SPAN,
        view_name: None,
    }
}

fn tx(ops: Vec<Op>) -> Transaction {
    Transaction { ops }
}

fn red() -> Kind {
    Kind::Color(ColorValue::Fixed(Color::rgb(255, 0, 0)))
}

fn fixed(w: f32, h: f32) -> Kind {
    Kind::Modified(Modifier::Frame {
        width: FrameDim::Fixed(w),
        height: FrameDim::Fixed(h),
        alignment: Alignment::CENTER,
    })
}

const TOP_LEADING: Alignment = Alignment { x: 0.0, y: 0.0 };

/// A scene, its layout and the animator that watches it.
struct Rig {
    scene: Scene,
    text: TextSystem,
    animator: Animator,
    layout: Option<LayoutNode>,
}

impl Rig {
    fn new(ops: Vec<Op>) -> Self {
        let mut scene = Scene::new();
        scene.commit(tx(ops)).expect("scene");
        let mut rig = Rig {
            scene,
            text: TextSystem::new().expect("fonts"),
            animator: Animator::new(),
            layout: None,
        };
        rig.settle();
        rig
    }

    /// Commits `ops` (with `animate` on `root`, if given) and lays out.
    fn commit(&mut self, ops: Vec<Op>, animate: Option<(NodeId, AnimSpec)>) {
        let mut ops = ops;
        if let Some((id, spec)) = animate {
            ops.push(Op::Animate { id, spec });
        }
        self.scene.commit(tx(ops)).expect("commit");
        self.settle();
    }

    fn settle(&mut self) {
        let mut diags = Diagnostics::new("t");
        let layout = layout_root(
            &self.scene,
            &Device::Iphone16.info(),
            &mut self.text,
            &mut diags,
        )
        .expect("layout");
        let animations = self.scene.animations().to_vec();
        self.animator.begin(&layout, &self.scene, &animations);
        self.layout = Some(layout);
    }

    /// Moves the clock to `ms` and returns what is painted.
    fn at(&mut self, ms: u64) -> LayoutNode {
        self.animator.advance(ms * MS);
        self.animator.present(self.layout.as_ref().expect("layout"))
    }

    /// The pixels at the time `ms`.
    fn pixels(&mut self, ms: u64) -> tiny_skia::Pixmap {
        let shown = self.at(ms);
        let device = Device::Iphone16.info();
        let frame = paint_frame(&shown, &device, &mut self.text).expect("paint");
        let list = crate::compose::Compositor::new().flatten(&frame, 0);
        rasterize(&list, 1.0, &mut self.text).expect("raster")
    }
}

fn frame_of(layout: &LayoutNode, id: NodeId) -> Rect {
    layout.find(id).unwrap_or_else(|| panic!("node {id}")).frame
}

/// A red 50 x 50 square at the top leading corner of the safe area, moved by
/// an `.offset` of `x`. Ids: 1 stack, 2 offset, 3 frame, 4 color.
fn moving_square(x: f32) -> Vec<Op> {
    vec![
        node(
            1,
            Kind::ZStack {
                alignment: TOP_LEADING,
            },
            &[2],
        ),
        node(2, Kind::Modified(Modifier::Offset { x, y: 0.0 }), &[3]),
        node(3, fixed(50.0, 50.0), &[4]),
        node(4, red(), &[]),
        Op::SetRoot(1),
    ]
}

fn offset(x: f32) -> Op {
    set(2, Kind::Modified(Modifier::Offset { x, y: 0.0 }))
}

/// The x of node 4 in the layout of the rig (the end state).
fn x_now(rig: &Rig) -> f32 {
    frame_of(rig.layout.as_ref().expect("layout"), 4).x
}

#[test]
fn a_moving_square_follows_the_memo_at_fixed_ticks() {
    let mut rig = Rig::new(moving_square(20.0));
    let x0 = x_now(&rig);
    rig.commit(vec![offset(220.0)], Some((1, linear(0.4))));
    let x1 = x_now(&rig);
    close(x1 - x0, 200.0, 0.01);
    // Before any advance, nothing shows of it: the end state.
    let before = rig.animator.present(rig.layout.as_ref().unwrap());
    assert_eq!(
        frame_of(&before, 4),
        frame_of(rig.layout.as_ref().unwrap(), 4)
    );
    // Then the frame is where the curve puts it: 70, 120, 220 of 20 to 220.
    for (ms, moved) in [
        (0, 0.0),
        (100, 50.0),
        (200, 100.0),
        (300, 150.0),
        (400, 200.0),
    ] {
        let shown = rig.at(ms);
        close(frame_of(&shown, 4).x, x0 + moved, 0.01);
        close(frame_of(&shown, 4).w, 50.0, 0.01);
    }
    assert!(!rig.animator.has_work(), "idle after the end");
    // Asking again, or later, gives the end state.
    close(frame_of(&rig.at(5000), 4).x, x1, 0.01);
}

#[test]
fn the_value_does_not_depend_on_how_often_time_moves() {
    let run = |steps: &[u64]| {
        let mut rig = Rig::new(moving_square(20.0));
        let x0 = x_now(&rig);
        rig.commit(vec![offset(220.0)], Some((1, linear(0.4))));
        let mut last = 0.0;
        for &ms in steps {
            last = frame_of(&rig.at(ms), 4).x - x0;
        }
        last
    };
    let a = run(&[250]);
    let b = run(&[16, 32, 48, 100, 250]);
    let c = run(&[250, 250, 250]);
    assert_eq!(a, b);
    assert_eq!(a, c);
    close(a, 125.0, 0.01);
}

#[test]
fn a_change_outside_an_animation_snaps() {
    let mut rig = Rig::new(moving_square(20.0));
    rig.commit(vec![offset(220.0)], None);
    assert!(!rig.animator.has_work());
    let x1 = x_now(&rig);
    close(frame_of(&rig.at(100), 4).x, x1, 0.01);
    // The curve `none` (animation(nil)) inside an animated transaction snaps too.
    rig.commit(
        vec![
            offset(20.0),
            Op::Animate {
                id: 2,
                spec: AnimSpec::new(Curve::None),
            },
        ],
        Some((1, linear(0.4))),
    );
    let x2 = x_now(&rig);
    close(x1 - x2, 200.0, 0.01);
    close(frame_of(&rig.at(200), 4).x, x2, 0.01);
}

#[test]
fn the_innermost_animation_wins() {
    let mut rig = Rig::new(moving_square(0.0));
    let x0 = x_now(&rig);
    rig.commit(
        vec![
            offset(100.0),
            Op::Animate {
                id: 3,
                spec: linear(1.0),
            },
        ],
        Some((1, linear(0.1))),
    );
    // The square (inside 3) moves with 1 s, not with the 0.1 s of the whole.
    close(frame_of(&rig.at(500), 4).x, x0 + 50.0, 0.01);
}

#[test]
fn a_new_change_starts_from_where_the_square_is() {
    let mut rig = Rig::new(moving_square(0.0));
    let x0 = x_now(&rig);
    rig.commit(vec![offset(200.0)], Some((1, linear(1.0))));
    close(frame_of(&rig.at(500), 4).x, x0 + 100.0, 0.01);
    // Halfway there it is told to go back: it starts at 100, not at 200 or 0.
    rig.commit(vec![offset(0.0)], Some((1, linear(1.0))));
    close(frame_of(&rig.at(500), 4).x, x0 + 100.0, 0.01);
    close(frame_of(&rig.at(1000), 4).x, x0 + 50.0, 0.01);
    close(frame_of(&rig.at(1500), 4).x, x0, 0.01);
    assert!(!rig.animator.has_work());
}

#[test]
fn a_node_that_did_not_change_keeps_its_animation_through_a_commit() {
    let mut rig = Rig::new(moving_square(0.0));
    let x0 = x_now(&rig);
    rig.commit(vec![offset(200.0)], Some((1, linear(1.0))));
    close(frame_of(&rig.at(250), 4).x, x0 + 50.0, 0.01);
    // An unrelated commit, not animated: the move goes on.
    rig.commit(
        vec![set(
            4,
            Kind::Color(ColorValue::Fixed(Color::rgb(255, 0, 0))),
        )],
        None,
    );
    close(frame_of(&rig.at(500), 4).x, x0 + 100.0, 0.01);
}

#[test]
fn headless_time_starts_at_the_commit_a_window_starts_at_its_first_tick() {
    // Headless: the clock of the commit is the start.
    let mut rig = Rig::new(moving_square(0.0));
    let x0 = x_now(&rig);
    rig.animator.sync_clock(1_000 * MS);
    rig.commit(vec![offset(100.0)], Some((1, linear(1.0))));
    close(frame_of(&rig.at(1_500), 4).x, x0 + 50.0, 0.01);
    // Live: before the first tick the picture shows the start values, the
    // first tick is the start.
    let mut rig = Rig::new(moving_square(0.0));
    rig.animator.set_live(true);
    rig.commit(vec![offset(100.0)], Some((1, linear(1.0))));
    let before = rig.animator.present(rig.layout.as_ref().unwrap());
    close(frame_of(&before, 4).x, x0, 0.01);
    assert!(rig.animator.has_work());
    close(frame_of(&rig.at(7_000), 4).x, x0, 0.01);
    close(frame_of(&rig.at(7_500), 4).x, x0 + 50.0, 0.01);
    close(frame_of(&rig.at(8_000), 4).x, x0 + 100.0, 0.01);
    assert!(!rig.animator.has_work());
}

#[test]
fn opacity_fades_through_the_pixels() {
    // A black square in an opacity group, on white.
    let ops = |opacity| {
        vec![
            node(
                1,
                Kind::ZStack {
                    alignment: TOP_LEADING,
                },
                &[2],
            ),
            node(2, Kind::Modified(Modifier::Opacity(opacity)), &[3]),
            node(3, fixed(50.0, 50.0), &[4]),
            node(4, Kind::Color(ColorValue::Fixed(Color::BLACK)), &[]),
            Op::SetRoot(1),
        ]
    };
    let mut rig = Rig::new(ops(0.0));
    rig.commit(
        vec![set(2, Kind::Modified(Modifier::Opacity(1.0)))],
        Some((1, linear(0.3))),
    );
    let square = frame_of(rig.layout.as_ref().unwrap(), 4);
    let (px, py) = ((square.x + 25.0) as u32, (square.y + 25.0) as u32);
    let probe = |pixels: &tiny_skia::Pixmap| i32::from(pixels.pixel(px, py).expect("pixel").red());
    assert_eq!(probe(&rig.pixels(0)), 255);
    let mid = probe(&rig.pixels(150));
    assert!((126..=128).contains(&mid), "{mid}");
    assert_eq!(probe(&rig.pixels(300)), 0);
}

#[test]
fn colors_and_corner_radius_interpolate() {
    let ops = |color: Color, radius: f32| {
        vec![
            node(
                1,
                Kind::ZStack {
                    alignment: TOP_LEADING,
                },
                &[2],
            ),
            node(
                2,
                Kind::Modified(Modifier::Clip(ShapeKind::RoundedRectangle { radius })),
                &[3],
            ),
            node(3, fixed(50.0, 50.0), &[4]),
            node(4, Kind::Color(ColorValue::Fixed(color)), &[]),
            Op::SetRoot(1),
        ]
    };
    let mut rig = Rig::new(ops(Color::rgb(255, 0, 0), 0.0));
    rig.commit(
        vec![
            set(4, Kind::Color(ColorValue::Fixed(Color::rgb(0, 0, 255)))),
            set(
                2,
                Kind::Modified(Modifier::Clip(ShapeKind::RoundedRectangle { radius: 20.0 })),
            ),
        ],
        Some((1, linear(1.0))),
    );
    let shown = rig.at(500);
    let Content::Fill { color, .. } = shown.find(4).unwrap().content else {
        panic!("a color");
    };
    assert_eq!((color.r, color.g, color.b), (128, 0, 128));
    let Content::Clip(ShapeKind::RoundedRectangle { radius }) = shown.find(2).unwrap().content
    else {
        panic!("a rounded clip");
    };
    close(radius, 10.0, 0.01);
    // Rectangle to rounded and back works through radius 0.
    let end = rig.at(1000);
    let Content::Clip(ShapeKind::RoundedRectangle { radius }) = end.find(2).unwrap().content else {
        panic!("a rounded clip");
    };
    close(radius, 20.0, 0.01);
}

#[test]
fn scale_and_rotation_effects_interpolate_and_paint_through_a_transform() {
    let ops = |scale: f32, degrees: f32| {
        vec![
            node(
                1,
                Kind::ZStack {
                    alignment: TOP_LEADING,
                },
                &[2],
            ),
            node(
                2,
                Kind::Modified(Modifier::ScaleEffect {
                    x: scale,
                    y: scale,
                    anchor: Alignment::CENTER,
                }),
                &[3],
            ),
            node(
                3,
                Kind::Modified(Modifier::RotationEffect {
                    degrees,
                    anchor: Alignment::CENTER,
                }),
                &[4],
            ),
            node(4, fixed(50.0, 50.0), &[5]),
            node(5, red(), &[]),
            Op::SetRoot(1),
        ]
    };
    let mut rig = Rig::new(ops(1.0, 0.0));
    rig.commit(
        vec![
            set(
                2,
                Kind::Modified(Modifier::ScaleEffect {
                    x: 2.0,
                    y: 2.0,
                    anchor: Alignment::CENTER,
                }),
            ),
            set(
                3,
                Kind::Modified(Modifier::RotationEffect {
                    degrees: 90.0,
                    anchor: Alignment::CENTER,
                }),
            ),
        ],
        Some((1, linear(1.0))),
    );
    let shown = rig.at(500);
    let Content::Effect(scale) = shown.find(2).unwrap().content else {
        panic!("an effect");
    };
    let Content::Effect(turn) = shown.find(3).unwrap().content else {
        panic!("an effect");
    };
    close(scale.sx, 1.5, 1e-4);
    close(turn.degrees, 45.0, 1e-3);
    // Layout is not affected: the frames stay.
    assert_eq!(
        frame_of(&shown, 5),
        frame_of(rig.layout.as_ref().unwrap(), 5)
    );
    // Painted, a square at scale 1.5 turned 45 degrees covers more than the
    // square itself (its corner reaches 50 * 1.5 * 0.7071 = 53 pt from the
    // centre; the side midpoint only 37.5).
    let pixels = rig.pixels(500);
    let square = frame_of(rig.layout.as_ref().unwrap(), 5);
    let (cx, cy) = ((square.x + 25.0) as u32, (square.y + 25.0) as u32);
    assert_eq!(pixels.pixel(cx, cy).unwrap().red(), 255);
    assert_eq!(
        pixels.pixel(cx + 50, cy).unwrap().green(),
        0,
        "the corner reaches here"
    );
    assert_eq!(
        pixels.pixel(cx + 45, cy + 45).unwrap().green(),
        255,
        "off the diamond"
    );
    assert_eq!(
        pixels.pixel(cx + 36, cy).unwrap().green(),
        0,
        "the side midpoint is inside"
    );
}

#[test]
fn a_new_view_fades_in_by_default_and_follows_its_transition() {
    // A column with one row; a second row appears.
    let base = vec![
        node(
            1,
            Kind::Stack {
                axis: crate::scene::Axis::Vertical,
                spacing: Some(0.0),
                alignment: Alignment::CENTER,
            },
            &[2],
        ),
        node(2, fixed(100.0, 40.0), &[3]),
        node(3, red(), &[]),
        Op::SetRoot(1),
    ];
    let mut rig = Rig::new(base);
    rig.commit(
        vec![
            node(4, fixed(100.0, 40.0), &[5]),
            node(5, Kind::Color(ColorValue::Fixed(Color::BLACK)), &[]),
            Op::SetChildren {
                id: 1,
                children: vec![2, 4],
            },
        ],
        Some((1, linear(1.0))),
    );
    // The row is there at once in layout (hit tests), drawn at half opacity.
    assert!(rig.layout.as_ref().unwrap().find(4).is_some());
    let shown = rig.at(500);
    let wrapper = shown
        .children
        .iter()
        .find(|c| c.node == 0)
        .expect("an effect wrapper for the new row");
    let Content::Effect(effect) = wrapper.content else {
        panic!("an effect");
    };
    close(effect.opacity, 0.5, 1e-4);
    assert_eq!(wrapper.children[0].node, 4);
    // Done: no wrapper any more.
    let end = rig.at(1000);
    assert!(end.children.iter().all(|c| c.node != 0));
    assert!(!rig.animator.has_work());
}

#[test]
fn move_and_scale_transitions_and_an_asymmetric_one() {
    let slide = Kind::Modified(Modifier::Transition {
        insertion: TransitionEffect {
            edge: 2,
            ..TransitionEffect::IDENTITY
        },
        removal: TransitionEffect {
            edge: 4,
            opacity: true,
            scale: 0.5,
            ..TransitionEffect::IDENTITY
        },
    });
    let base = vec![
        node(
            1,
            Kind::Stack {
                axis: crate::scene::Axis::Vertical,
                spacing: Some(0.0),
                alignment: Alignment::CENTER,
            },
            &[2],
        ),
        node(2, fixed(100.0, 40.0), &[3]),
        node(3, red(), &[]),
        Op::SetRoot(1),
    ];
    let mut rig = Rig::new(base);
    // Insertion: moves in from the leading edge by its own width.
    rig.commit(
        vec![
            node(4, slide, &[5]),
            node(5, fixed(100.0, 40.0), &[6]),
            node(6, Kind::Color(ColorValue::Fixed(Color::BLACK)), &[]),
            Op::SetChildren {
                id: 1,
                children: vec![2, 4],
            },
        ],
        Some((1, linear(1.0))),
    );
    let effect_at = |rig: &mut Rig, ms| {
        let shown = rig.at(ms);
        fn first(node: &LayoutNode) -> Option<Effect> {
            if let (0, Content::Effect(e)) = (node.node, &node.content) {
                return Some(*e);
            }
            node.children.iter().find_map(first)
        }
        first(&shown)
    };
    let e = effect_at(&mut rig, 250).expect("effect");
    close(e.dx, -75.0, 1e-3);
    close(e.opacity, 1.0, 1e-6);
    assert!(effect_at(&mut rig, 1000).is_none());
    // Removal: the row stays as a ghost, moves to the trailing edge, fades and
    // shrinks, then goes.
    rig.commit(
        vec![
            Op::SetChildren {
                id: 1,
                children: vec![2],
            },
            Op::Remove(4),
            Op::Remove(5),
            Op::Remove(6),
        ],
        Some((1, linear(1.0))),
    );
    assert!(rig.layout.as_ref().unwrap().find(4).is_none());
    let e = effect_at(&mut rig, 1500).expect("the ghost has an effect");
    close(e.dx, 50.0, 1e-3);
    close(e.opacity, 0.5, 1e-4);
    close(e.sx, 0.75, 1e-4);
    let shown = rig.at(1500);
    assert!(shown.find(5).is_some(), "the removed row is still drawn");
    assert!(effect_at(&mut rig, 2100).is_none());
    assert!(rig.at(2100).find(5).is_none(), "and gone afterwards");
    assert!(!rig.animator.has_work());
}

#[test]
fn nothing_animates_without_an_animate_op_and_a_first_layout_does_not_fade() {
    let mut rig = Rig::new(moving_square(20.0));
    assert!(!rig.animator.has_work());
    // A commit that adds a view but is not animated: no transition.
    rig.commit(
        vec![
            node(5, fixed(10.0, 10.0), &[6]),
            node(6, red(), &[]),
            Op::SetChildren {
                id: 1,
                children: vec![2, 5],
            },
        ],
        None,
    );
    assert!(!rig.animator.has_work());
    assert!(rig.at(10).children.iter().all(|c| c.node != 0));
}

#[test]
fn reset_forgets_what_is_in_flight() {
    let mut rig = Rig::new(moving_square(0.0));
    let x0 = x_now(&rig);
    rig.commit(vec![offset(100.0)], Some((1, linear(1.0))));
    close(frame_of(&rig.at(250), 4).x, x0 + 25.0, 0.01);
    rig.animator.reset();
    assert!(!rig.animator.has_work());
    close(frame_of(&rig.at(260), 4).x, x0 + 100.0, 0.01);
}

#[test]
fn default_spec_is_a_critically_damped_half_second_spring() {
    let spec = default_spec();
    close(at(spec, 100).progress, 0.358, 0.001);
}

// ---- timing goldens ---------------------------------------------------

/// Three squares in one stack, all moved by one transaction with an ease
/// in-out of one second: a red one that moves, a blue one that fades and a
/// green one that grows and turns. Ids: 1 stack; 10 offset, 20 opacity, 30
/// scale, 31 rotation, each over a 50 x 50 frame and a color.
fn three_squares(moved: bool) -> Vec<Op> {
    let green = Kind::Color(ColorValue::Fixed(Color::rgb(0, 160, 0)));
    let blue = Kind::Color(ColorValue::Fixed(Color::rgb(0, 80, 255)));
    let (x, opacity, scale, degrees) = if moved {
        (120.0, 0.2, 1.5, 90.0)
    } else {
        (0.0, 1.0, 1.0, 0.0)
    };
    vec![
        node(
            1,
            Kind::Stack {
                axis: crate::scene::Axis::Vertical,
                spacing: Some(60.0),
                alignment: Alignment::CENTER,
            },
            &[10, 20, 30],
        ),
        node(10, Kind::Modified(Modifier::Offset { x, y: 0.0 }), &[11]),
        node(11, fixed(50.0, 50.0), &[12]),
        node(12, red(), &[]),
        node(20, Kind::Modified(Modifier::Opacity(opacity)), &[21]),
        node(21, fixed(50.0, 50.0), &[22]),
        node(22, blue, &[]),
        node(
            30,
            Kind::Modified(Modifier::ScaleEffect {
                x: scale,
                y: scale,
                anchor: Alignment::CENTER,
            }),
            &[31],
        ),
        node(
            31,
            Kind::Modified(Modifier::RotationEffect {
                degrees,
                anchor: Alignment::CENTER,
            }),
            &[32],
        ),
        node(32, fixed(50.0, 50.0), &[33]),
        node(33, green, &[]),
        Op::SetRoot(1),
    ]
}

/// The frames at 0, 250, 500 and 1000 ms side by side, cropped to the squares.
fn timing_sheet() -> tiny_skia::Pixmap {
    let mut rig = Rig::new(three_squares(false));
    let updates = three_squares(true)
        .into_iter()
        .filter_map(|op| match op {
            Op::Create(n) => Some(set(n.id, n.kind)),
            _ => None,
        })
        .collect();
    rig.commit(
        updates,
        Some((1, AnimSpec::new(Curve::EaseInOut { duration: 1.0 }))),
    );
    let ticks = [0u64, 250, 500, 1000];
    let (w, h) = (393u32, 440u32);
    let top = 190u32;
    let mut sheet = tiny_skia::Pixmap::new(w * ticks.len() as u32, h).expect("sheet");
    for (i, ms) in ticks.into_iter().enumerate() {
        let frame = rig.pixels(ms);
        let part = frame
            .clone_rect(tiny_skia::IntRect::from_xywh(0, top as i32, w, h).expect("rect"))
            .expect("crop");
        sheet.draw_pixmap(
            (i as u32 * w) as i32,
            0,
            part.as_ref(),
            &tiny_skia::PixmapPaint::default(),
            tiny_skia::Transform::identity(),
            None,
        );
    }
    sheet
}

#[test]
fn the_timing_golden_matches_at_fixed_ticks() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/anim/timing.png");
    let actual = timing_sheet();
    if std::env::var_os("OPENIOS_BLESS").is_some() {
        actual.save_png(&path).expect("write golden");
        return;
    }
    let golden = tiny_skia::Pixmap::load_png(&path).unwrap_or_else(|e| {
        panic!(
            "cannot read {} ({e}); create it with OPENIOS_BLESS=1",
            path.display()
        )
    });
    assert_eq!(
        (golden.width(), golden.height()),
        (actual.width(), actual.height())
    );
    let mismatches = golden
        .pixels()
        .iter()
        .zip(actual.pixels())
        .filter(|(e, a)| {
            [
                (e.red(), a.red()),
                (e.green(), a.green()),
                (e.blue(), a.blue()),
                (e.alpha(), a.alpha()),
            ]
            .iter()
            .any(|&(x, y)| x.abs_diff(y) > 2)
        })
        .count();
    assert!(
        mismatches * 1000 <= golden.pixels().len(),
        "{mismatches} pixels differ from {}",
        path.display()
    );
}
