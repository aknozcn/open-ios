//! Inertia, rubber band, wheel easing, pointer routing and the `SCRL` codec.
//! Times are in milliseconds on the tests' own clock, passed to the compositor
//! as microseconds; the numbers follow docs/design/animation-and-scroll.md
//! (viewport 600 pt, content 2000 pt, so the largest offset is 1400).

use super::motion::*;
use super::wire::*;
use super::*;
use crate::display::DisplayList;

const MS: u64 = 1000;

fn region(id: NodeId, vertical: bool, horizontal: bool, content: (f32, f32)) -> ScrollRegion {
    ScrollRegion {
        id,
        key_hash: 100 + id,
        parent: None,
        viewport: Rect {
            x: 0.0,
            y: 100.0,
            w: 400.0,
            h: 600.0,
        },
        content,
        max_offset: ((content.0 - 400.0).max(0.0), (content.1 - 600.0).max(0.0)),
        horizontal,
        vertical,
        indicators: true,
        disabled: false,
    }
}

fn list() -> Vec<ScrollRegion> {
    vec![region(1, true, false, (400.0, 2000.0))]
}

fn near(a: f32, b: f32, eps: f32) {
    assert!((a - b).abs() <= eps, "{a} is not within {eps} of {b}");
}

/// Presses at `(x, y0)` at `t0` ms, moves in steps of 10 ms to `(x, y1)`, and
/// lets go at `t0 + dur`. Returns the time of the release in microseconds.
fn swipe(
    c: &mut Compositor,
    regions: &[ScrollRegion],
    x: f32,
    y: (f32, f32),
    t0: u64,
    dur: u64,
) -> u64 {
    let at = |ms: u64| (t0 + ms) * MS;
    assert_eq!(c.pointer(regions, Phase::Down, x, y.0, at(0)), Routed::Pass);
    let steps = dur / 10;
    for k in 1..=steps {
        let yy = y.0 + (y.1 - y.0) * (k * 10) as f32 / dur as f32;
        c.pointer(regions, Phase::Move, x, yy, at(k * 10));
    }
    assert_eq!(
        c.pointer(regions, Phase::Up, x, y.1, at(dur)),
        Routed::Swallow
    );
    at(dur)
}

// MARK: the math

#[test]
fn deceleration_matches_the_design_numbers() {
    // Release at 1000 pt/s = 1 pt/ms from 0.
    near(decel_position(0.0, 1.0, 100.0) as f32, 90.63, 0.01);
    near(decel_position(0.0, 1.0, 500.0) as f32, 315.93, 0.01);
    // Stops at 2300 ms at 494.5 pt (before pixel snapping).
    near(decel_stop_ms(1.0) as f32, 2300.3, 0.1);
    near(
        decel_position(0.0, 1.0, decel_stop_ms(1.0)) as f32,
        494.5,
        0.05,
    );
    // A fling slower than the stop speed never starts.
    assert_eq!(decel_stop_ms(0.005), 0.0);
    // Reach: 100 pt away is reached, 600 pt away is not (the fling dies at
    // 494.5), nor is a bound behind the fling.
    assert!(decel_reach_ms(0.0, 1.0, 100.0).is_some());
    assert_eq!(decel_reach_ms(0.0, 1.0, 600.0), None);
    assert_eq!(decel_reach_ms(0.0, 1.0, -10.0), None);
}

#[test]
fn rubber_band_numbers() {
    // 100 pt past the top of a 600 pt viewport shows 50.38 pt.
    near(rubber_band(100.0, 600.0) as f32, 50.38, 0.01);
    assert_eq!(rubber_band(0.0, 600.0), 0.0);
    assert_eq!(rubber_band(-5.0, 600.0), 0.0);
    // It grows with the pull but never reaches the viewport length.
    assert!(rubber_band(10_000.0, 600.0) < 600.0);
    assert!(rubber_band(200.0, 600.0) > rubber_band(100.0, 600.0));
}

#[test]
fn spring_returns_without_overshoot_from_rest() {
    // Critically damped: from 50 pt away at rest it only approaches.
    let mut last = 50.0;
    for k in 1..40 {
        let (u, _) = spring(50.0, 0.0, f64::from(k) * 0.05);
        assert!((0.0..=last).contains(&u), "{u} after {last}");
        last = u;
    }
    near(spring(50.0, 0.0, 0.0).0 as f32, 50.0, 1e-4);
    // Progress 0.358 at 100 ms (the memo's table for response 0.5 s).
    near((1.0 - spring(1.0, 0.0, 0.1).0) as f32, 0.358, 0.001);
}

// MARK: fling

#[test]
fn a_fling_decelerates_and_stops_at_a_pixel() {
    let regions = list();
    let mut c = Compositor::new();
    c.set_scale(2.0);
    c.sync(&regions);
    c.scroll_to(&regions, 1, 0.0, 100.0).unwrap();
    // 1 pt/ms upwards for 100 ms: the content moves 1 pt/ms.
    let up = swipe(&mut c, &regions, 200.0, (500.0, 400.0), 0, 100);
    // Raw offset at the release: 100 + 80 (from the claim at 20 ms, no jump)
    // + 10: the finger moved 100 pt, the content follows from the claim.
    let start = c.offset(1).1;
    near(start, 100.0 + 90.0, 0.01);
    assert!(c.is_active());
    // Fixed ticks: the offset at a time is x0 + v0 (d^t - 1) / ln d.
    for (after, extra) in [(100u64, 90.63), (500, 315.93)] {
        c.advance(&regions, up + after * MS);
        near(c.offset(1).1, start + extra, 0.02);
    }
    // After the stop time it rests on a device pixel (scale 2).
    c.advance(&regions, up + 2400 * MS);
    assert!(!c.is_active());
    let end = c.offset(1).1;
    near(end, start + 494.5, 0.5);
    assert_eq!((end * 2.0).fract(), 0.0, "{end} is on a device pixel");
    // Resting: more time changes nothing.
    c.advance(&regions, up + 10_000 * MS);
    assert_eq!(c.offset(1).1, end);
}

#[test]
fn the_offset_at_a_time_does_not_depend_on_the_tick_rate() {
    let regions = list();
    let run = |ticks: u64| {
        let mut c = Compositor::new();
        c.sync(&regions);
        c.scroll_to(&regions, 1, 0.0, 100.0).unwrap();
        let up = swipe(&mut c, &regions, 200.0, (500.0, 400.0), 0, 100);
        let end = up + 800 * MS;
        for k in 1..=ticks {
            c.advance(&regions, up + (end - up) * k / ticks);
        }
        c.offset(1)
    };
    let (one, many) = (run(1), run(80));
    assert_eq!(one, many);
}

#[test]
fn a_slow_release_does_not_fling() {
    let regions = list();
    let mut c = Compositor::new();
    c.sync(&regions);
    c.scroll_to(&regions, 1, 0.0, 300.0).unwrap();
    // Drag, then hold still for 200 ms before letting go.
    c.pointer(&regions, Phase::Down, 200.0, 500.0, 0);
    c.pointer(&regions, Phase::Move, 200.0, 480.0, 10 * MS);
    c.pointer(&regions, Phase::Move, 200.0, 400.0, 50 * MS);
    let held = c.offset(1).1;
    assert_eq!(
        c.pointer(&regions, Phase::Up, 200.0, 400.0, 300 * MS),
        Routed::Swallow
    );
    assert!(!c.is_active());
    assert_eq!(c.offset(1).1, held);
}

#[test]
fn a_fling_into_the_end_springs_back_and_settles_on_it() {
    let regions = list();
    let mut c = Compositor::new();
    c.sync(&regions);
    c.scroll_to(&regions, 1, 0.0, 1300.0).unwrap();
    // 4 pt/ms up: far more than the 100 pt left.
    let up = swipe(&mut c, &regions, 200.0, (600.0, 200.0), 0, 100);
    let mut peak: f32 = 0.0;
    for k in 1..=400u64 {
        c.advance(&regions, up + k * 5 * MS);
        peak = peak.max(c.offset(1).1);
    }
    // It went past the end (a bounce) but not by more than the viewport, and
    // it ends exactly on the end.
    assert!(peak > 1400.0 + 5.0, "peak {peak}");
    assert!(peak < 1400.0 + 600.0, "peak {peak}");
    assert!(!c.is_active());
    assert_eq!(c.offset(1).1, 1400.0);
}

// MARK: drag and rubber band

#[test]
fn dragging_past_the_top_shows_the_rubber_band_and_springs_back() {
    let regions = list();
    let mut c = Compositor::new();
    c.sync(&regions);
    assert_eq!(
        c.pointer(&regions, Phase::Down, 200.0, 300.0, 0),
        Routed::Pass
    );
    // 30 pt down claims the gesture; from there the content follows.
    assert_eq!(
        c.pointer(&regions, Phase::Move, 200.0, 330.0, 10 * MS),
        Routed::Claim
    );
    assert_eq!(c.offset(1), (0.0, 0.0));
    assert_eq!(
        c.pointer(&regions, Phase::Move, 200.0, 430.0, 20 * MS),
        Routed::Swallow
    );
    // 100 pt past the top shows 50.38 pt of it (above the top, so negative).
    near(c.offset(1).1, -50.38, 0.01);
    // Held still, then released: no fling, a spring back.
    c.pointer(&regions, Phase::Move, 200.0, 430.0, 400 * MS);
    assert_eq!(
        c.pointer(&regions, Phase::Up, 200.0, 430.0, 500 * MS),
        Routed::Swallow
    );
    assert!(c.is_active());
    let mut last = c.offset(1).1;
    assert!(last < 0.0);
    for k in 1..=60u64 {
        c.advance(&regions, (500 + k * 20) * MS);
        let now = c.offset(1).1;
        assert!(now >= last && now <= 0.0, "{now} after {last}");
        last = now;
    }
    assert!(!c.is_active());
    assert_eq!(c.offset(1), (0.0, 0.0));
}

#[test]
fn flatten_shows_the_overscroll() {
    let regions = list();
    let mut c = Compositor::new();
    c.sync(&regions);
    c.pointer(&regions, Phase::Down, 200.0, 300.0, 0);
    c.pointer(&regions, Phase::Move, 200.0, 330.0, 10 * MS);
    c.pointer(&regions, Phase::Move, 200.0, 430.0, 20 * MS);
    let frame = Frame {
        list: DisplayList {
            width: 400.0,
            height: 800.0,
            background: [255, 255, 255, 255],
            ops: vec![Op::PushScroll { region: 1 }, Op::PopScroll],
        },
        regions: regions.clone(),
    };
    let flat = c.flatten(&frame, 0);
    let Some(Op::PushTranslate { dy, .. }) = flat
        .ops
        .iter()
        .find(|op| matches!(op, Op::PushTranslate { .. }))
    else {
        panic!("{:?}", flat.ops)
    };
    near(*dy, 50.38, 0.01);
}

#[test]
fn a_press_stops_a_fling_and_its_release_is_no_tap() {
    let regions = list();
    let mut c = Compositor::new();
    c.sync(&regions);
    c.scroll_to(&regions, 1, 0.0, 100.0).unwrap();
    let up = swipe(&mut c, &regions, 200.0, (500.0, 400.0), 0, 100);
    c.advance(&regions, up + 200 * MS);
    let at = c.offset(1).1;
    assert_eq!(
        c.pointer(&regions, Phase::Down, 200.0, 300.0, up + 200 * MS),
        Routed::Swallow
    );
    assert!(!c.is_active());
    assert_eq!(c.offset(1).1, at);
    assert_eq!(
        c.pointer(&regions, Phase::Move, 200.0, 305.0, up + 210 * MS),
        Routed::Swallow
    );
    assert_eq!(
        c.pointer(&regions, Phase::Up, 200.0, 305.0, up + 220 * MS),
        Routed::Swallow
    );
    // The next press is a normal one again.
    assert_eq!(
        c.pointer(&regions, Phase::Down, 200.0, 300.0, up + 500 * MS),
        Routed::Pass
    );
}

#[test]
fn drags_that_are_not_scrolls_pass_to_the_app() {
    let regions = list();
    let mut c = Compositor::new();
    c.sync(&regions);
    // Under the slop.
    c.pointer(&regions, Phase::Down, 200.0, 300.0, 0);
    assert_eq!(
        c.pointer(&regions, Phase::Move, 200.0, 306.0, MS),
        Routed::Pass
    );
    // Sideways in a view that only scrolls vertically: the app keeps it, even
    // when the pointer later moves up and down.
    assert_eq!(
        c.pointer(&regions, Phase::Move, 260.0, 306.0, 2 * MS),
        Routed::Pass
    );
    assert_eq!(
        c.pointer(&regions, Phase::Move, 260.0, 500.0, 3 * MS),
        Routed::Pass
    );
    assert_eq!(
        c.pointer(&regions, Phase::Up, 260.0, 500.0, 4 * MS),
        Routed::Pass
    );
    assert_eq!(c.offset(1), (0.0, 0.0));
    // Outside every region, and a region whose content fits, and a disabled
    // one, claim nothing.
    let fits = vec![region(1, true, false, (400.0, 500.0))];
    let mut disabled = list();
    disabled[0].disabled = true;
    for (regions, y) in [(&regions, 50.0), (&fits, 300.0), (&disabled, 300.0)] {
        let mut c = Compositor::new();
        c.sync(regions);
        c.pointer(regions, Phase::Down, 200.0, y, 0);
        assert_eq!(
            c.pointer(regions, Phase::Move, 200.0, y + 60.0, MS),
            Routed::Pass
        );
        assert_eq!(
            c.pointer(regions, Phase::Up, 200.0, y + 60.0, 2 * MS),
            Routed::Pass
        );
        assert!(!c.is_active());
    }
    // A move without a press is the app's.
    assert_eq!(
        c.pointer(&regions, Phase::Move, 10.0, 10.0, 9 * MS),
        Routed::Pass
    );
}

#[test]
fn a_cancelled_drag_springs_back_without_a_fling() {
    let regions = list();
    let mut c = Compositor::new();
    c.sync(&regions);
    c.pointer(&regions, Phase::Down, 200.0, 300.0, 0);
    c.pointer(&regions, Phase::Move, 200.0, 330.0, 10 * MS);
    c.pointer(&regions, Phase::Move, 200.0, 400.0, 20 * MS);
    assert!(c.offset(1).1 < 0.0);
    assert_eq!(
        c.pointer(&regions, Phase::Cancel, 200.0, 400.0, 30 * MS),
        Routed::Swallow
    );
    c.advance(&regions, 2000 * MS);
    assert!(!c.is_active());
    assert_eq!(c.offset(1), (0.0, 0.0));
}

#[test]
fn a_two_axis_region_scrolls_both_ways_and_the_dominant_axis_claims() {
    let both = vec![region(1, true, true, (1200.0, 2000.0))];
    let mut c = Compositor::new();
    c.sync(&both);
    c.pointer(&both, Phase::Down, 300.0, 400.0, 0);
    assert_eq!(
        c.pointer(&both, Phase::Move, 270.0, 395.0, 10 * MS),
        Routed::Claim
    );
    c.pointer(&both, Phase::Move, 200.0, 380.0, 20 * MS);
    // The content follows the pointer on both axes from the claim point.
    assert_eq!(c.offset(1), (70.0, 15.0));
}

// MARK: wheel

#[test]
fn the_wheel_eases_over_120_ms_and_steps_add_up() {
    let regions = list();
    let mut c = Compositor::new();
    c.sync(&regions);
    // Three notches at once: 180 after the ease.
    for _ in 0..3 {
        assert_eq!(c.wheel_at(&regions, 200.0, 300.0, (0.0, 60.0), 0), Some(1));
    }
    assert!(c.is_active());
    c.advance(&regions, 60 * MS);
    let mid = c.offset(1).1;
    assert!(mid > 90.0 && mid < 180.0, "{mid}");
    c.advance(&regions, 120 * MS);
    assert_eq!(c.offset(1).1, 180.0);
    assert!(!c.is_active());
    // 30 notches clamp to the end, with no bounce.
    for k in 0..30u64 {
        c.wheel_at(&regions, 200.0, 300.0, (0.0, 60.0), 200 * MS + k);
    }
    c.advance(&regions, 400 * MS);
    assert_eq!(c.offset(1).1, 1400.0);
    assert!(!c.is_active());
    // Past the end nothing moves; sideways nothing moves; outside nothing.
    assert_eq!(
        c.wheel_at(&regions, 200.0, 300.0, (0.0, 60.0), 500 * MS),
        None
    );
    assert_eq!(
        c.wheel_at(&regions, 200.0, 300.0, (60.0, 0.0), 500 * MS),
        None
    );
    assert_eq!(
        c.wheel_at(&regions, 200.0, 10.0, (0.0, -60.0), 500 * MS),
        None
    );
    // Back up: negative steps ease down.
    assert_eq!(
        c.wheel_at(&regions, 200.0, 300.0, (0.0, -60.0), 600 * MS),
        Some(1)
    );
    c.advance(&regions, 800 * MS);
    assert_eq!(c.offset(1).1, 1340.0);
}

#[test]
fn the_wheel_hands_over_to_the_region_around() {
    let mut outer = region(1, true, false, (400.0, 3000.0));
    outer.viewport.h = 700.0;
    outer.max_offset.1 = 2300.0;
    let mut inner = region(2, true, false, (400.0, 800.0));
    inner.parent = Some(1);
    inner.viewport = Rect {
        x: 0.0,
        y: 100.0,
        w: 400.0,
        h: 300.0,
    };
    inner.max_offset.1 = 500.0;
    let regions = vec![outer, inner];
    let mut c = Compositor::new();
    c.sync(&regions);
    // The inner view takes the step until it is at its end ...
    assert_eq!(c.wheel_at(&regions, 200.0, 200.0, (0.0, 500.0), 0), Some(2));
    c.advance(&regions, 200 * MS);
    assert_eq!(c.offset(2).1, 500.0);
    // ... then the outer one moves.
    assert_eq!(
        c.wheel_at(&regions, 200.0, 200.0, (0.0, 60.0), 300 * MS),
        Some(1)
    );
    c.advance(&regions, 500 * MS);
    assert_eq!(c.offset(1).1, 60.0);
}

// MARK: reports and sync

#[test]
fn the_app_is_told_when_a_region_settles_or_before_a_press() {
    let regions = list();
    let mut c = Compositor::new();
    c.sync(&regions);
    assert!(c.take_reports(&regions, false).is_empty());
    c.wheel_at(&regions, 200.0, 300.0, (0.0, 60.0), 0);
    // Moving: left out ...
    assert!(c.take_reports(&regions, false).is_empty());
    // ... unless a pointer event is about to follow.
    c.advance(&regions, 60 * MS);
    let forced = c.take_reports(&regions, true);
    assert_eq!(forced.len(), 1);
    assert_eq!(forced[0].region, 1);
    assert_eq!(forced[0].key_hash, 101);
    // Settled at 60: reported once, then nothing new.
    c.advance(&regions, 500 * MS);
    let settled = c.take_reports(&regions, false);
    assert_eq!(settled.len(), 1);
    assert_eq!(settled[0].offset, (0.0, 60.0));
    assert!(c.take_reports(&regions, true).is_empty());
    // A new app knows nothing: the next call lists the region again.
    c.forget_reports();
    assert_eq!(c.take_reports(&regions, false).len(), 1);
}

#[test]
fn a_restarted_app_gets_the_offsets_back_by_key_hash() {
    let regions = list();
    let mut c = Compositor::new();
    c.sync(&regions);
    c.scroll_to(&regions, 1, 0.0, 700.0).unwrap();
    // The same view under a new node id, plus one that never scrolled.
    let mut renamed = region(7, true, false, (400.0, 2000.0));
    renamed.key_hash = 101;
    let mut other = region(8, true, false, (400.0, 2000.0));
    other.key_hash = 555;
    c.sync(&[renamed, other]);
    assert_eq!(c.offset(7), (0.0, 700.0));
    assert_eq!(c.offset(8), (0.0, 0.0));
    assert_eq!(c.offset(1), (0.0, 0.0));
}

#[test]
fn shrunken_content_clamps_a_resting_region_and_a_gone_region_ends_the_gesture() {
    let regions = list();
    let mut c = Compositor::new();
    c.sync(&regions);
    c.scroll_to(&regions, 1, 0.0, 1200.0).unwrap();
    let mut shorter = regions.clone();
    shorter[0].content.1 = 1000.0;
    shorter[0].max_offset.1 = 400.0;
    c.sync(&shorter);
    assert_eq!(c.offset(1).1, 400.0);
    // A drag whose region is gone ends: nothing moves, input passes again.
    c.pointer(&shorter, Phase::Down, 200.0, 300.0, 0);
    c.pointer(&shorter, Phase::Move, 200.0, 330.0, MS);
    assert!(c.is_active());
    c.sync(&[]);
    assert!(!c.is_active());
    assert_eq!(
        c.pointer(&[], Phase::Move, 200.0, 360.0, 2 * MS),
        Routed::Pass
    );
}

// MARK: SCRL codec

fn nested() -> Vec<ScrollRegion> {
    let outer = region(1, true, false, (400.0, 2000.0));
    let mut inner = region(5, true, true, (900.0, 1500.0));
    inner.parent = Some(1);
    inner.disabled = true;
    inner.indicators = false;
    inner.viewport.x = -3.5;
    vec![outer, inner]
}

#[test]
fn regions_round_trip() {
    let regions = nested();
    let bytes = encode_regions(&regions);
    assert_eq!(bytes.len(), 4 + 2 * 57);
    assert_eq!(decode_regions(&bytes), Ok(regions));
    assert_eq!(decode_regions(&encode_regions(&[])), Ok(vec![]));
}

#[test]
fn bad_region_bytes_are_errors_never_panics() {
    let good = encode_regions(&nested());
    // Every truncation, and every trailing byte.
    for n in 0..good.len() {
        assert!(decode_regions(&good[..n]).is_err(), "{n}");
    }
    let mut longer = good.clone();
    longer.push(0);
    assert_eq!(decode_regions(&longer), Err(RegionsError::Trailing));
    // A count that does not match, and one over the limit.
    let mut count = good.clone();
    count[0] = 3;
    assert_eq!(decode_regions(&count), Err(RegionsError::Truncated));
    let huge = u32::MAX.to_le_bytes();
    assert_eq!(
        decode_regions(&huge),
        Err(RegionsError::TooMany(u32::MAX as usize))
    );
    // Bad values: id 0, a duplicate id, a parent that is not an earlier
    // region, a NaN, a negative size, unknown flag bits.
    let patch = |at: usize, with: &[u8]| {
        let mut b = good.clone();
        b[at..at + with.len()].copy_from_slice(with);
        b
    };
    let second = 4 + 57;
    assert!(decode_regions(&patch(4, &0u64.to_le_bytes())).is_err());
    assert!(decode_regions(&patch(second, &1u64.to_le_bytes())).is_err());
    assert!(decode_regions(&patch(second + 16, &9u64.to_le_bytes())).is_err());
    assert!(decode_regions(&patch(4 + 24 + 8, &f32::NAN.to_le_bytes())).is_err());
    assert!(decode_regions(&patch(4 + 24 + 8, &(-1.0f32).to_le_bytes())).is_err());
    assert!(decode_regions(&patch(4 + 56, &[0x80])).is_err());
    // Garbage of any shape.
    let mut seed = 0x1234_5678_9abc_def0u64;
    for len in 0..400 {
        let bytes: Vec<u8> = (0..len)
            .map(|_| {
                seed = seed
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                (seed >> 56) as u8
            })
            .collect();
        let _ = decode_regions(&bytes);
    }
}
