//! Animation data a front-end puts in the scene (docs/design/animation-and-scroll.md,
//! R3): how an animated transaction moves, and what a view does when it is
//! inserted or removed. The engine's `anim` module runs it.

/// How progress goes from 0 to 1. Durations and times are in seconds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Curve {
    /// No animation: the end state at once (`.animation(nil)`).
    None,
    Linear {
        duration: f32,
    },
    /// Cubic Bezier with the control points (0.42, 0) and (1, 1).
    EaseIn {
        duration: f32,
    },
    /// Cubic Bezier with the control points (0, 0) and (0.58, 1).
    EaseOut {
        duration: f32,
    },
    /// Cubic Bezier with the control points (0.42, 0) and (0.58, 1).
    EaseInOut {
        duration: f32,
    },
    /// A damped spring that starts at rest. `response` is the period of the
    /// undamped oscillation; `damping` is the damping ratio (1 = critical).
    Spring {
        response: f32,
        damping: f32,
    },
    /// A spring with a physical description (mass, stiffness, damping
    /// coefficient), started at rest. Approximated: the end is where the
    /// motion is within a thousandth of the target.
    InterpolatingSpring {
        mass: f32,
        stiffness: f32,
        damping: f32,
    },
}

/// One animation, as `Animation` of SwiftUI describes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnimSpec {
    pub curve: Curve,
    /// Seconds to wait before it starts (`.delay`).
    pub delay: f32,
    /// How many times the curve plays; 0 and 1 mean once (`.repeatCount`).
    pub repeat_count: u32,
    /// Plays for ever (`.repeatForever`); `repeat_count` is ignored.
    pub forever: bool,
    /// Every second play goes backwards.
    pub autoreverses: bool,
    /// Playback speed (`.speed`); 1 is normal.
    pub speed: f32,
}

impl AnimSpec {
    pub fn new(curve: Curve) -> Self {
        Self {
            curve,
            delay: 0.0,
            repeat_count: 1,
            forever: false,
            autoreverses: false,
            speed: 1.0,
        }
    }
}

/// What a transition does to a view while it is not in place: all of it at
/// once. Several transitions combined (`.combined(with:)`) merge into one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransitionEffect {
    /// Fades the view in or out.
    pub opacity: bool,
    /// Moves the view by its own size towards an edge: 0 none, 1 top,
    /// 2 leading, 3 bottom, 4 trailing.
    pub edge: u8,
    /// Scale of the view while it is away (1 = unchanged).
    pub scale: f32,
    /// A further shift in points (`.offset(x:y:)`).
    pub offset_x: f32,
    pub offset_y: f32,
}

impl TransitionEffect {
    /// The transition that does nothing: the view appears at once.
    pub const IDENTITY: TransitionEffect = TransitionEffect {
        opacity: false,
        edge: 0,
        scale: 1.0,
        offset_x: 0.0,
        offset_y: 0.0,
    };

    /// The default of SwiftUI: a fade.
    pub const FADE: TransitionEffect = TransitionEffect {
        opacity: true,
        ..Self::IDENTITY
    };

    /// True if the transition changes nothing.
    pub fn is_identity(&self) -> bool {
        *self == Self::IDENTITY
    }
}
