//! Column and row descriptions of `LazyVGrid` and `LazyHGrid` (`GridItem`).

use super::props::Alignment;

/// `GridItem.Size`. Lengths are finite and non-negative; a flexible or
/// adaptive `max` may be infinite, and `min <= max`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum GridSize {
    /// `.fixed(n)`: exactly `n` points.
    Fixed(f32),
    /// `.flexible(minimum:maximum:)`: one track that takes a share of the
    /// space.
    Flexible { min: f32, max: f32 },
    /// `.adaptive(minimum:maximum:)`: as many tracks of at least `min` points
    /// as fit.
    Adaptive { min: f32, max: f32 },
}

/// One `GridItem`: a column of a `LazyVGrid` or a row of a `LazyHGrid`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GridTrack {
    pub size: GridSize,
    /// The space between this track and the next one (default 8).
    pub spacing: Option<f32>,
    /// How a view sits in its cell (default: the grid's alignment).
    pub alignment: Option<Alignment>,
}

impl GridTrack {
    /// The default `GridItem()`: flexible, minimum 10, no maximum.
    pub const DEFAULT: GridTrack = GridTrack {
        size: GridSize::Flexible {
            min: 10.0,
            max: f32::INFINITY,
        },
        spacing: None,
        alignment: None,
    };
}
