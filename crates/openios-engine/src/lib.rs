//! OpenIOS engine: owns everything that produces a number or a pixel.
//!
//! A front-end builds a [`scene::Scene`] through transactions; the engine
//! lays it out and renders it. Output is an approximation of SwiftUI, not
//! real iOS.

pub mod compose;
pub mod device;
pub mod diag;
pub mod display;
pub mod dump;
pub mod fonts;
pub mod layout;
pub mod render;
pub mod scene;
pub mod style;
pub mod text;
pub mod wire;

pub use device::{Device, DeviceInfo};
pub use diag::{Diagnostic, Diagnostics, Severity};
pub use layout::{LayoutNode, Rect};

/// Why layout or rendering failed.
#[derive(Debug, thiserror::Error)]
pub enum EngineError {
    /// Rasterizing, PNG encoding or text shaping failed.
    #[error("{0}")]
    Render(String),
    /// The scene to lay out is unusable.
    #[error("invalid scene: {0}")]
    Scene(#[from] scene::SceneError),
    /// There is nothing to lay out.
    #[error("the scene has no root")]
    EmptyScene,
}
