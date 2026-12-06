//! View tree produced by evaluation (spec §4).

use crate::style::{ColorValue, EnvValue};

/// Source position, 1-based.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Span {
    pub line: u32,
    pub col: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Axis {
    Horizontal,
    Vertical,
}

/// Alignment factors: 0 = leading/top, 0.5 = center, 1 = trailing/bottom.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Alignment {
    pub x: f32,
    pub y: f32,
}

impl Alignment {
    pub(crate) const CENTER: Alignment = Alignment { x: 0.5, y: 0.5 };
}

/// Padding amounts in points; negative values are legal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Insets {
    pub top: f32,
    pub leading: f32,
    pub bottom: f32,
    pub trailing: f32,
}

/// One dimension of a `.frame` modifier. Values are sanitized by evaluation:
/// everything is finite and non-negative except `max`, which may be infinite,
/// and `min <= max`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum FrameDim {
    Fixed(f32),
    /// All `None` passes the proposal through and takes the child's size.
    Flexible {
        min: Option<f32>,
        ideal: Option<f32>,
        max: Option<f32>,
    },
}

impl FrameDim {
    #[cfg(test)]
    pub(crate) const UNSET: FrameDim = FrameDim::Flexible {
        min: None,
        ideal: None,
        max: None,
    };
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ShapeKind {
    Rectangle,
    RoundedRectangle { radius: f32 },
    Circle,
    Capsule,
}

/// `.background` or `.overlay` content.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Decoration {
    pub view: Box<Node>,
    pub alignment: Alignment,
    /// A color passed without `alignment:` extends into the safe area.
    pub bleeds: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Modifier {
    Padding(Insets),
    Frame {
        width: FrameDim,
        height: FrameDim,
        alignment: Alignment,
    },
    Background(Decoration),
    Overlay(Decoration),
    /// `.cornerRadius` and `.clipShape`: clips drawing to a shape of the frame.
    Clip(ShapeKind),
    /// Group opacity, 0 to 1.
    Opacity(f32),
    /// Moves drawing without affecting the layout around the view.
    Offset {
        x: f32,
        y: f32,
    },
    /// An environment value; it has no layout node of its own.
    Environment(EnvValue),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Node {
    pub kind: NodeKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum NodeKind {
    Text {
        content: String,
    },
    /// `VStack` (vertical axis) or `HStack` (horizontal axis). Only the cross
    /// component of `alignment` is used.
    Stack {
        axis: Axis,
        spacing: Option<f32>,
        alignment: Alignment,
        children: Vec<Node>,
    },
    ZStack {
        alignment: Alignment,
        children: Vec<Node>,
    },
    Spacer {
        min_length: Option<f32>,
    },
    /// `fill: None` uses the foreground color.
    Shape {
        shape: ShapeKind,
        fill: Option<ColorValue>,
    },
    Color(ColorValue),
    /// The action is never run, so only the label is kept.
    Button {
        label: Box<Node>,
    },
    Divider,
    Modified {
        modifier: Modifier,
        child: Box<Node>,
    },
    /// Unsupported input, drawn as a visible dashed box.
    Placeholder {
        name: String,
    },
}
