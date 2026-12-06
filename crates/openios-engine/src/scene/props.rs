//! Typed property values shared by the scene tree and the nested builder.

/// Source position, 1-based.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub line: u32,
    pub col: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

/// Alignment factors: 0 = leading/top, 0.5 = center, 1 = trailing/bottom.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Alignment {
    pub x: f32,
    pub y: f32,
}

impl Alignment {
    pub const CENTER: Alignment = Alignment { x: 0.5, y: 0.5 };
}

/// Padding amounts in points; negative values are legal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Insets {
    pub top: f32,
    pub leading: f32,
    pub bottom: f32,
    pub trailing: f32,
}

/// One dimension of a `.frame` modifier. Values are sanitized by the
/// front-end: everything is finite and non-negative except `max`, which may
/// be infinite, and `min <= max`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FrameDim {
    Fixed(f32),
    /// All `None` passes the proposal through and takes the child's size.
    Flexible {
        min: Option<f32>,
        ideal: Option<f32>,
        max: Option<f32>,
    },
}

impl FrameDim {
    #[doc(hidden)]
    pub const UNSET: FrameDim = FrameDim::Flexible {
        min: None,
        ideal: None,
        max: None,
    };
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ShapeKind {
    Rectangle,
    RoundedRectangle { radius: f32 },
    Circle,
    Capsule,
}
