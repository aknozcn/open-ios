//! Animation curves as closed-form functions of time (R1 of
//! docs/design/animation-and-scroll.md): the value at a time never depends on
//! how often it was asked for before.

use crate::scene::{AnimSpec, Curve};

/// A spring or a duration curve counts as arrived when it is this close to
/// the end value.
const SETTLE: f32 = 0.001;
/// The longest a spring is followed, in seconds.
const MAX_SETTLE_S: f32 = 30.0;
/// Speed outside this range is clamped.
const MIN_SPEED: f32 = 0.01;
const MAX_SPEED: f32 = 100.0;

/// What a spec says at one moment.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sample {
    /// 0 is the start value, 1 the end value; springs overshoot 1.
    pub progress: f32,
    /// The animation is over: the view shows the end value for good.
    pub done: bool,
}

/// A spec with everything that needs computing done once.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Timing {
    spec: AnimSpec,
    /// Seconds one play of the curve takes (before `speed`).
    cycle: f32,
    speed: f32,
}

impl Timing {
    pub fn new(spec: AnimSpec) -> Self {
        let speed = if spec.speed.is_finite() {
            spec.speed.clamp(MIN_SPEED, MAX_SPEED)
        } else {
            1.0
        };
        Self {
            spec,
            cycle: cycle_length(spec.curve),
            speed,
        }
    }

    /// True for the curve that means "no animation".
    pub fn is_instant(&self) -> bool {
        matches!(self.spec.curve, Curve::None) || (self.cycle <= 0.0 && !self.spec.forever)
    }

    /// True if it never ends (`repeatForever`).
    pub fn forever(&self) -> bool {
        self.spec.forever && !self.is_instant()
    }

    /// The value `elapsed_us` microseconds after the animation started.
    pub fn at(&self, elapsed_us: u64) -> Sample {
        if self.is_instant() {
            return Sample {
                progress: 1.0,
                done: true,
            };
        }
        // Whole microseconds, so that a curve ends exactly at its duration.
        let delay_us = (f64::from(self.spec.delay.max(0.0)) * 1e6).round();
        let after_delay = elapsed_us as f64 - delay_us;
        if after_delay < 0.0 {
            return Sample {
                progress: 0.0,
                done: false,
            };
        }
        let t = after_delay * f64::from(self.speed);
        let cycle = (f64::from(self.cycle.max(1e-6)) * 1e6).round().max(1.0);
        let plays = if self.spec.forever {
            f64::INFINITY
        } else {
            f64::from(self.spec.repeat_count.max(1))
        };
        if t >= cycle * plays {
            return Sample {
                progress: 1.0,
                done: true,
            };
        }
        let play = (t / cycle).floor();
        let within = (t / cycle - play) as f32;
        let backwards = self.spec.autoreverses && (play as u64) % 2 == 1;
        let u = if backwards { 1.0 - within } else { within };
        Sample {
            progress: eval_in(self.spec.curve, u, self.cycle),
            done: false,
        }
    }

    /// Microseconds from the start until it is over; `None` if never.
    pub fn total_us(&self) -> Option<u64> {
        if self.is_instant() {
            return Some(0);
        }
        if self.spec.forever {
            return None;
        }
        let plays = f64::from(self.spec.repeat_count.max(1));
        let seconds = f64::from(self.spec.delay.max(0.0))
            + f64::from(self.cycle) * plays / f64::from(self.speed);
        Some((seconds * 1e6).round() as u64)
    }
}

/// How long one play of `curve` lasts, in seconds.
fn cycle_length(curve: Curve) -> f32 {
    let duration = |d: f32| if d.is_finite() { d.max(0.0) } else { 0.0 };
    match curve {
        Curve::None => 0.0,
        Curve::Linear { duration: d }
        | Curve::EaseIn { duration: d }
        | Curve::EaseOut { duration: d }
        | Curve::EaseInOut { duration: d } => duration(d),
        Curve::Spring { .. } | Curve::InterpolatingSpring { .. } => match spring_of(curve) {
            Some(spring) => spring.settle_time(),
            None => 0.0,
        },
    }
}

/// Progress of `curve` at `u`, the fraction (0 to 1) of one play that has
/// passed.
pub fn eval(curve: Curve, u: f32) -> f32 {
    eval_in(curve, u, cycle_length(curve))
}

/// [`eval`] for a curve whose play lasts `cycle` seconds (springs: the time
/// they take to settle).
fn eval_in(curve: Curve, u: f32, cycle: f32) -> f32 {
    let u = u.clamp(0.0, 1.0);
    match curve {
        Curve::None => 1.0,
        Curve::Linear { .. } => u,
        Curve::EaseIn { .. } => bezier(0.42, 0.0, 1.0, 1.0, u),
        Curve::EaseOut { .. } => bezier(0.0, 0.0, 0.58, 1.0, u),
        Curve::EaseInOut { .. } => bezier(0.42, 0.0, 0.58, 1.0, u),
        Curve::Spring { .. } | Curve::InterpolatingSpring { .. } => match spring_of(curve) {
            Some(spring) => spring.progress(u * cycle),
            None => 1.0,
        },
    }
}

/// The y of the cubic Bezier through (0,0), (x1,y1), (x2,y2), (1,1) at the
/// given x, found by bisection (the same answer every time).
fn bezier(x1: f32, y1: f32, x2: f32, y2: f32, x: f32) -> f32 {
    let at = |a: f32, b: f32, t: f32| {
        let s = 1.0 - t;
        3.0 * s * s * t * a + 3.0 * s * t * t * b + t * t * t
    };
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..32 {
        let mid = (lo + hi) / 2.0;
        if at(x1, x2, mid) < x {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    at(y1, y2, (lo + hi) / 2.0)
}

/// A spring that starts at rest and moves to 1.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Spring {
    /// Natural angular frequency, rad/s.
    omega: f32,
    /// Damping ratio.
    zeta: f32,
}

fn spring_of(curve: Curve) -> Option<Spring> {
    let (omega, zeta) = match curve {
        Curve::Spring { response, damping } => {
            if !(response.is_finite() && response > 0.0) {
                return None;
            }
            (std::f32::consts::TAU / response, damping)
        }
        Curve::InterpolatingSpring {
            mass,
            stiffness,
            damping,
        } => {
            if !(mass > 0.0 && stiffness > 0.0 && mass.is_finite() && stiffness.is_finite()) {
                return None;
            }
            (
                (stiffness / mass).sqrt(),
                damping / (2.0 * (stiffness * mass).sqrt()),
            )
        }
        _ => return None,
    };
    Some(Spring {
        omega,
        zeta: if zeta.is_finite() { zeta.max(0.0) } else { 1.0 },
    })
}

impl Spring {
    /// `1 - error(t)` for `t` seconds.
    fn progress(&self, t: f32) -> f32 {
        1.0 - self.error(t)
    }

    /// The distance from the end value (1 at the start).
    fn error(&self, t: f32) -> f32 {
        let (w, z) = (self.omega, self.zeta);
        if (z - 1.0).abs() < 1e-4 {
            return (1.0 + w * t) * (-w * t).exp();
        }
        if z < 1.0 {
            let wd = w * (1.0 - z * z).sqrt();
            return (-z * w * t).exp() * ((wd * t).cos() + (z * w / wd) * (wd * t).sin());
        }
        let s = (z * z - 1.0).sqrt();
        let (r1, r2) = (w * (-z + s), w * (-z - s));
        (r2 * (r1 * t).exp() - r1 * (r2 * t).exp()) / (r2 - r1)
    }

    /// When the error is below [`SETTLE`] for good.
    fn settle_time(&self) -> f32 {
        let (w, z) = (self.omega, self.zeta);
        let seconds = if z < 1e-3 {
            MAX_SETTLE_S
        } else if z < 1.0 - 1e-4 {
            // The envelope of the oscillation bounds the error.
            let amplitude = 1.0 / (1.0 - z * z).sqrt();
            (amplitude / SETTLE).ln() / (z * w)
        } else {
            // Critically damped and over-damped: the error only falls.
            let (mut lo, mut hi) = (0.0f32, MAX_SETTLE_S);
            for _ in 0..40 {
                let mid = (lo + hi) / 2.0;
                if self.error(mid) > SETTLE {
                    lo = mid;
                } else {
                    hi = mid;
                }
            }
            hi
        };
        seconds.clamp(0.0, MAX_SETTLE_S)
    }
}

/// Linear interpolation.
pub fn lerp(a: f32, b: f32, p: f32) -> f32 {
    a + (b - a) * p
}
