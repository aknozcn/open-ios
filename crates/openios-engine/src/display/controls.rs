//! Paints symbols and the basic controls (see `layout::controls`).
//!
//! Everything here is a preview approximation of the iOS look: plain shapes,
//! no shadows or materials, and only the light appearance.

use tiny_skia::{PathBuilder, Transform};

use super::Op;
use crate::icons;
use crate::layout::controls::{SLIDER_HEIGHT, SWITCH_OFF, TRACK};
use crate::layout::{Content, Rect};
use crate::style::Color;

fn rgba(color: Color) -> [u8; 4] {
    [color.r, color.g, color.b, color.a]
}

fn rect(frame: Rect) -> [f32; 4] {
    [frame.x, frame.y, frame.w, frame.h]
}

/// A pill: `FillRRect` with the radius of half its height.
fn pill(frame: Rect, color: Color) -> Op {
    Op::FillRRect {
        rect: rect(frame),
        radius: frame.w.min(frame.h) / 2.0,
        rgba: rgba(color),
    }
}

fn disc(cx: f32, cy: f32, d: f32, color: Color) -> Op {
    Op::FillRRect {
        rect: [cx - d / 2.0, cy - d / 2.0, d, d],
        radius: d / 2.0,
        rgba: rgba(color),
    }
}

/// The knob of a switch or slider: a faint ring for depth, then white.
fn knob(ops: &mut Vec<Op>, cx: f32, cy: f32, d: f32) {
    ops.push(disc(
        cx,
        cy + 0.5,
        d + 1.5,
        Color {
            a: 40,
            ..Color::BLACK
        },
    ));
    ops.push(disc(cx, cy, d, Color::WHITE));
}

/// Pushes the ops of a symbol or control; `false` if `content` is neither.
pub(super) fn push(content: &Content, frame: Rect, ops: &mut Vec<Op>) -> bool {
    match content {
        Content::Symbol {
            name,
            weight,
            color,
        } => {
            let side = frame.w.min(frame.h);
            let x = frame.x + (frame.w - side) / 2.0;
            let y = frame.y + (frame.h - side) / 2.0;
            if let Some(path) = icons::lookup(name, *weight).and_then(|i| i.to_path_at(x, y, side))
            {
                ops.push(Op::FillPath {
                    path,
                    rgba: rgba(*color),
                });
            }
        }
        Content::Switch { on, track } => {
            ops.push(pill(frame, *track));
            let d = frame.h - 4.0;
            let cx = if *on {
                frame.x + frame.w - 2.0 - d / 2.0
            } else {
                frame.x + 2.0 + d / 2.0
            };
            knob(ops, cx, frame.y + frame.h / 2.0, d);
        }
        Content::Slider { fraction, tint } => {
            let r = SLIDER_HEIGHT / 2.0;
            let cy = frame.y + frame.h / 2.0;
            let track = Rect {
                x: frame.x,
                y: cy - TRACK / 2.0,
                w: frame.w,
                h: TRACK,
            };
            ops.push(pill(track, SWITCH_OFF));
            let cx = frame.x + r + (frame.w - 2.0 * r).max(0.0) * fraction;
            let done = Rect {
                w: (cx - frame.x).max(0.0),
                ..track
            };
            if done.w > 0.0 {
                ops.push(pill(done, *tint));
            }
            knob(ops, cx, cy, SLIDER_HEIGHT - 2.0);
        }
        Content::Progress {
            fraction: Some(fraction),
            tint,
        } => {
            let track = Rect {
                y: frame.y + (frame.h - TRACK) / 2.0,
                h: TRACK,
                ..frame
            };
            ops.push(pill(track, SWITCH_OFF));
            let done = Rect {
                w: track.w * fraction,
                ..track
            };
            if done.w >= 1.0 {
                ops.push(pill(
                    Rect {
                        w: done.w.max(TRACK),
                        ..done
                    },
                    *tint,
                ));
            }
        }
        Content::Progress {
            fraction: None,
            tint: _,
        } => spinner(frame, ops),
        Content::Stepper { color } => stepper(frame, *color, ops),
        _ => return false,
    }
    true
}

/// One frame of the activity indicator: eight petals fading out.
fn spinner(frame: Rect, ops: &mut Vec<Op>) {
    let (cx, cy) = (frame.x + frame.w / 2.0, frame.y + frame.h / 2.0);
    let side = frame.w.min(frame.h);
    let (len, thick) = (side * 0.27, side * 0.1);
    let inner = side * 0.22;
    for k in 0..8u32 {
        // The brightest petal is at 12 o'clock and the rest trail it.
        let alpha = (255.0 * (1.0 - k as f32 * 0.115)).round() as u8;
        let color = Color {
            r: 60,
            g: 60,
            b: 67,
            a: (f32::from(alpha) * 0.6).round() as u8,
        };
        let angle = -(k as f32) * 45.0;
        let Some(petal) = capsule(cx - thick / 2.0, cy - inner - len, thick, len) else {
            continue;
        };
        let turned = petal.transform(Transform::from_rotate_at(angle, cx, cy));
        if let Some(path) = turned {
            ops.push(Op::FillPath {
                path,
                rgba: rgba(color),
            });
        }
    }
}

/// A capsule as a path (the rasterizer only has capsules of axis-aligned frames).
fn capsule(x: f32, y: f32, w: f32, h: f32) -> Option<tiny_skia::Path> {
    let r = w / 2.0;
    let k = r * 0.552_284_8;
    let mut p = PathBuilder::new();
    p.move_to(x, y + r);
    p.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    p.cubic_to(x + r + k, y, x + w, y + r - k, x + w, y + r);
    p.line_to(x + w, y + h - r);
    p.cubic_to(x + w, y + h - r + k, x + r + k, y + h, x + r, y + h);
    p.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    p.close();
    p.finish()
}

fn stepper(frame: Rect, color: Color, ops: &mut Vec<Op>) {
    ops.push(Op::FillRRect {
        rect: rect(frame),
        radius: 8.0,
        rgba: rgba(SWITCH_OFF.faded(0.8)),
    });
    let cy = frame.y + frame.h / 2.0;
    let half = frame.w / 2.0;
    // The divider between the halves.
    ops.push(Op::FillRRect {
        rect: [frame.x + half - 0.5, cy - 10.0, 1.0, 20.0],
        radius: 0.5,
        rgba: rgba(Color {
            r: 60,
            g: 60,
            b: 67,
            a: 77,
        }),
    });
    let bar = |ops: &mut Vec<Op>, x: f32, y: f32, w: f32, h: f32| {
        ops.push(Op::FillRRect {
            rect: [x, y, w, h],
            radius: h.min(w) / 2.0,
            rgba: rgba(color),
        });
    };
    let (left, right) = (frame.x + half / 2.0, frame.x + half * 1.5);
    bar(ops, left - 7.0, cy - 1.0, 14.0, 2.0);
    bar(ops, right - 7.0, cy - 1.0, 14.0, 2.0);
    bar(ops, right - 1.0, cy - 7.0, 2.0, 14.0);
}
