//! Closed-form scroll motion (docs/design/animation-and-scroll.md, R1, R2).
//!
//! Everything here is a pure function of the time since a motion started, never
//! a per-frame integration, so the result does not depend on how often it is
//! asked for. Time is microseconds on one clock that the caller supplies;
//! nothing here reads a clock.
//!
//! Lengths are points; speeds in `pt/ms` for deceleration (the unit of the
//! deceleration rate) and `pt/s` for the spring.

/// Deceleration after a fling: the speed is multiplied by this every
/// millisecond (`UIScrollView.DecelerationRate.normal`, BELIEVED).
pub const DECEL_PER_MS: f64 = 0.998;
/// A fling stops when its speed drops below this (10 pt/s, in pt/ms).
pub const STOP_SPEED: f64 = 0.01;
/// The fastest fling that is honoured (pt/ms); faster ones are clamped.
pub const MAX_SPEED: f64 = 8.0;
/// Rubber-band constant of an overscroll while dragging (BELIEVED).
pub const RUBBER_BAND: f64 = 0.55;
/// Response of the spring that brings an overscroll back (seconds).
pub const SPRING_RESPONSE_S: f64 = 0.5;
/// A spring is done when it is this close to its rest point (points) and
/// slower than [`SPRING_DONE_SPEED`] (points per second).
const SPRING_DONE_DISTANCE: f64 = 0.05;
const SPRING_DONE_SPEED: f64 = 5.0;
/// How long one wheel step is eased over.
pub const WHEEL_EASE_US: u64 = 120_000;
/// Only the last this-many microseconds of a drag decide the fling speed.
pub const FLING_WINDOW_US: u64 = 100_000;
/// A drag becomes a scroll once the pointer moved this far (points).
pub const DRAG_SLOP: f32 = 10.0;
/// A fling that crosses a bound enters the rubber band with at most this speed
/// (pt/s), so one hard flick never throws the content far off.
const MAX_BOUNCE_SPEED: f64 = 3000.0;

fn ln_decel() -> f64 {
    DECEL_PER_MS.ln()
}

/// Position of a fling at `t_ms` after release: `x0 + v0 (d^t - 1) / ln d`.
pub fn decel_position(x0: f64, v0: f64, t_ms: f64) -> f64 {
    x0 + v0 * (DECEL_PER_MS.powf(t_ms) - 1.0) / ln_decel()
}

/// Speed of a fling at `t_ms` after release.
pub fn decel_speed(v0: f64, t_ms: f64) -> f64 {
    v0 * DECEL_PER_MS.powf(t_ms)
}

/// When a fling of speed `v0` stops (ms after release); 0 if it never starts.
pub fn decel_stop_ms(v0: f64) -> f64 {
    let speed = v0.abs();
    if speed <= STOP_SPEED {
        0.0
    } else {
        (STOP_SPEED / speed).ln() / ln_decel()
    }
}

/// When a fling from `x0` with speed `v0` reaches `target` (ms after release),
/// if it ever does: it must move towards the target and have enough reach.
pub fn decel_reach_ms(x0: f64, v0: f64, target: f64) -> Option<f64> {
    let dist = target - x0;
    if v0 == 0.0 || dist == 0.0 || dist.signum() != v0.signum() {
        return None;
    }
    // d^t = 1 + ln d * dist / v0 must stay positive.
    let base = 1.0 + ln_decel() * dist / v0;
    (base > 0.0).then(|| base.ln() / ln_decel())
}

/// Offset past a bound while the pointer drags: `raw` is how far the pointer
/// asks beyond it, `dim` the viewport length on that axis. Grows more slowly
/// the further it goes and never exceeds `dim`.
pub fn rubber_band(raw: f64, dim: f64) -> f64 {
    if raw <= 0.0 || dim <= 0.0 {
        return 0.0;
    }
    (1.0 - 1.0 / (raw * RUBBER_BAND / dim + 1.0)) * dim
}

/// A critically damped spring that starts `u0` points from rest with speed
/// `v0` (pt/s), `t_s` seconds ago: `(distance, speed)`.
pub fn spring(u0: f64, v0: f64, t_s: f64) -> (f64, f64) {
    let w = std::f64::consts::TAU / SPRING_RESPONSE_S;
    let a = u0;
    let b = v0 + w * u0;
    let e = (-w * t_s).exp();
    ((a + b * t_s) * e, (b - w * (a + b * t_s)) * e)
}

fn spring_done(u: f64, du: f64) -> bool {
    u.abs() < SPRING_DONE_DISTANCE && du.abs() < SPRING_DONE_SPEED
}

/// Eases out: fast at first, slow at the end.
pub fn ease_out(p: f64) -> f64 {
    let q = 1.0 - p.clamp(0.0, 1.0);
    1.0 - q * q * q
}

/// Which end of the content an overscroll returns to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bound {
    Start,
    End,
}

impl Bound {
    fn at(self, max: f32) -> f32 {
        match self {
            Self::Start => 0.0,
            Self::End => max,
        }
    }
}

/// What one axis of a scroll region is doing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AxisMotion {
    Rest,
    /// Dragged: `raw` is the offset the pointer asks for, possibly outside
    /// the content (shown with a rubber band).
    Drag {
        raw: f32,
    },
    /// A fling from `x0` at `v0` pt/ms, started at `t0`.
    Decel {
        t0: u64,
        x0: f32,
        v0: f32,
    },
    /// A return to `bound`: `u0` points away at `t0`, `v0` pt/s.
    Spring {
        t0: u64,
        bound: Bound,
        u0: f32,
        v0: f32,
    },
    /// A wheel step eased from `from` to `to`.
    Ease {
        t0: u64,
        from: f32,
        to: f32,
    },
}

impl AxisMotion {
    pub fn is_rest(&self) -> bool {
        matches!(self, Self::Rest)
    }
}

/// The geometry an axis is evaluated against.
#[derive(Debug, Clone, Copy)]
pub struct AxisSpec {
    /// Largest offset (0 where the content fits).
    pub max: f32,
    /// Viewport length on this axis.
    pub dim: f32,
    /// Device pixels per point: the offset at rest is snapped to a pixel.
    pub scale: f32,
}

impl AxisSpec {
    /// The offset on screen for a dragged `raw` offset.
    pub fn dragged(&self, raw: f32) -> f32 {
        if self.max <= 0.0 {
            return 0.0;
        }
        if raw < 0.0 {
            -(rubber_band(f64::from(-raw), f64::from(self.dim)) as f32)
        } else if raw > self.max {
            self.max + rubber_band(f64::from(raw - self.max), f64::from(self.dim)) as f32
        } else {
            raw
        }
    }

    fn snap(&self, value: f32) -> f32 {
        let scale = if self.scale > 0.0 { self.scale } else { 1.0 };
        ((value * scale).round() / scale).clamp(0.0, self.max.max(0.0))
    }
}

fn seconds(from: u64, to: u64) -> f64 {
    to.saturating_sub(from) as f64 / 1e6
}

fn millis(from: u64, to: u64) -> f64 {
    to.saturating_sub(from) as f64 / 1e3
}

/// The offset of an axis at time `t` and what the axis does next (a motion
/// that ended becomes [`AxisMotion::Rest`], a fling that hit a bound becomes
/// the spring that brings it back). `t` before the start of a motion counts as
/// its start.
pub fn axis_at(motion: AxisMotion, t: u64, spec: AxisSpec) -> (f32, AxisMotion) {
    let mut motion = motion;
    // A fling that crossed a bound turns into a spring, which may itself be
    // over: at most two steps.
    for _ in 0..2 {
        match motion {
            AxisMotion::Rest => return (f32::NAN, AxisMotion::Rest),
            AxisMotion::Drag { raw } => return (spec.dragged(raw), motion),
            AxisMotion::Ease { t0, from, to } => {
                let to = to.clamp(0.0, spec.max.max(0.0));
                let p = t.saturating_sub(t0) as f64 / WHEEL_EASE_US as f64;
                if p >= 1.0 {
                    return (to, AxisMotion::Rest);
                }
                let v = f64::from(from) + (f64::from(to) - f64::from(from)) * ease_out(p);
                return (v as f32, motion);
            }
            AxisMotion::Spring { t0, bound, u0, v0 } => {
                let (u, du) = spring(f64::from(u0), f64::from(v0), seconds(t0, t));
                if spring_done(u, du) {
                    return (bound.at(spec.max), AxisMotion::Rest);
                }
                return (bound.at(spec.max) + u as f32, motion);
            }
            AxisMotion::Decel { t0, x0, v0 } => {
                let (x0f, v0f) = (f64::from(x0), f64::from(v0));
                let t_ms = millis(t0, t);
                let bound = if v0 > 0.0 { spec.max } else { 0.0 };
                let hit = decel_reach_ms(x0f, v0f, f64::from(bound));
                let stop = decel_stop_ms(v0f);
                match hit {
                    // Reaches the bound before it would stop: from there the
                    // rest of the speed goes into the rubber band.
                    Some(hit_ms) if hit_ms < stop => {
                        if t_ms < hit_ms {
                            return (decel_position(x0f, v0f, t_ms) as f32, motion);
                        }
                        let into = (decel_speed(v0f, hit_ms) * 1000.0)
                            .clamp(-MAX_BOUNCE_SPEED, MAX_BOUNCE_SPEED);
                        let started = t0 + (hit_ms * 1000.0).round() as u64;
                        motion = AxisMotion::Spring {
                            t0: started,
                            bound: if v0 > 0.0 { Bound::End } else { Bound::Start },
                            u0: 0.0,
                            v0: into as f32,
                        };
                    }
                    _ => {
                        if t_ms >= stop {
                            let end = decel_position(x0f, v0f, stop) as f32;
                            return (spec.snap(end), AxisMotion::Rest);
                        }
                        return (decel_position(x0f, v0f, t_ms) as f32, motion);
                    }
                }
            }
        }
    }
    (f32::NAN, AxisMotion::Rest)
}

/// What an axis does when the pointer lets go at offset `shown` (where
/// `raw` was asked for): a fling at `speed` pt/ms (content direction), a
/// spring back when it is out of bounds, else rest.
pub fn release(raw: f32, shown: f32, speed: f64, t: u64, spec: AxisSpec) -> AxisMotion {
    if spec.max <= 0.0 {
        return AxisMotion::Rest;
    }
    if raw < 0.0 || raw > spec.max {
        let bound = if raw < 0.0 { Bound::Start } else { Bound::End };
        return AxisMotion::Spring {
            t0: t,
            bound,
            u0: shown - bound.at(spec.max),
            v0: 0.0,
        };
    }
    let speed = speed.clamp(-MAX_SPEED, MAX_SPEED);
    if speed.abs() <= STOP_SPEED {
        return AxisMotion::Rest;
    }
    AxisMotion::Decel {
        t0: t,
        x0: raw,
        v0: speed as f32,
    }
}
