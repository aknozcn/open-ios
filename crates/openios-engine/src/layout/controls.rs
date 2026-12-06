//! Symbols and the basic controls: `Image(systemName:)`, the switch of a
//! `Toggle`, `Slider`, `ProgressView` and the pill of a `Stepper`.
//!
//! These are leaves with a fixed look. The engine only draws them (see
//! `display::controls`); what a tap or a drag does belongs to the front-end,
//! which wraps them in a `Button` and updates its own state. Sizes follow the
//! iOS controls, a preview approximation.

use super::{Content, Layout, Proposal, Size};
use crate::diag;
use crate::icons::{self, Weight};
use crate::scene::{symbol_mode, Kind, Span};
use crate::style::{Color, Env};
use crate::EngineError;

/// A symbol is a square a little larger than its font size.
const SYMBOL_SCALE: f32 = 1.2;
/// The switch of a `Toggle`.
pub(crate) const SWITCH: (f32, f32) = (51.0, 31.0);
/// Height of a slider, which is also the diameter of its knob.
pub(crate) const SLIDER_HEIGHT: f32 = 28.0;
/// Width of a slider that is offered no width.
const SLIDER_IDEAL_WIDTH: f32 = 120.0;
/// Thickness of the track of a slider or a linear progress view.
pub(crate) const TRACK: f32 = 4.0;
/// Width of a linear progress view that is offered no width.
const PROGRESS_IDEAL_WIDTH: f32 = 120.0;
/// Side of the spinner.
pub(crate) const SPINNER: f32 = 20.0;
/// The pill of a stepper.
pub(crate) const STEPPER: (f32, f32) = (94.0, 32.0);

impl Layout<'_> {
    /// The size of a symbol or control (`kind` is one of those kinds).
    pub(super) fn measure_control(&self, kind: &Kind, proposal: Proposal, env: &Env) -> Size {
        match kind {
            Kind::Symbol { resizable, .. } => {
                let natural = self.round_up(env.text_font().size * SYMBOL_SCALE);
                if *resizable {
                    // A resizable image takes what it is offered.
                    Size {
                        w: proposal.w.unwrap_or(natural),
                        h: proposal.h.unwrap_or(natural),
                    }
                } else {
                    Size {
                        w: natural,
                        h: natural,
                    }
                }
            }
            Kind::Switch { .. } => Size {
                w: SWITCH.0,
                h: SWITCH.1,
            },
            Kind::Slider { .. } => Size {
                w: proposal.w.unwrap_or(SLIDER_IDEAL_WIDTH),
                h: SLIDER_HEIGHT,
            },
            Kind::Progress { fraction: None } => Size {
                w: SPINNER,
                h: SPINNER,
            },
            Kind::Progress { .. } => Size {
                w: proposal.w.unwrap_or(PROGRESS_IDEAL_WIDTH),
                h: TRACK,
            },
            _ => Size {
                w: STEPPER.0,
                h: STEPPER.1,
            },
        }
    }

    /// The layout kind name and what a symbol or control draws.
    pub(super) fn place_control(
        &mut self,
        kind: &Kind,
        proposal: Proposal,
        env: &Env,
        span: Span,
    ) -> Result<(&'static str, Content), EngineError> {
        Ok(match kind {
            Kind::Symbol { name, mode, .. } => {
                let font = env.text_font();
                let weight = if font.weight >= 600 {
                    Weight::Bold
                } else {
                    Weight::Regular
                };
                let content = if icons::lookup(name, weight).is_some() {
                    if matches!(*mode, symbol_mode::PALETTE | symbol_mode::MULTICOLOR) {
                        self.diags.warning(
                            diag::SYMBOL_MODE_APPROXIMATED,
                            span,
                            format!("symbol '{name}': palette and multicolor rendering are drawn in one color"),
                        );
                    }
                    Content::Symbol {
                        name: name.clone(),
                        weight,
                        color: env.foreground(),
                    }
                } else {
                    self.diags.warning(
                        diag::UNKNOWN_SYMBOL,
                        span,
                        format!("no stand-in icon for symbol '{name}' (drawn as a placeholder)"),
                    );
                    let label = self.placeholder_label("?", Proposal { w: None, h: None })?;
                    Content::Placeholder { label }
                };
                ("Symbol", content)
            }
            Kind::Switch { on } => {
                let track = if !*on {
                    SWITCH_OFF
                } else if env.tint_set() {
                    env.tint()
                } else {
                    Color::GREEN
                };
                ("Switch", Content::Switch { on: *on, track })
            }
            Kind::Slider { fraction } => (
                "Slider",
                Content::Slider {
                    fraction: fraction.clamp(0.0, 1.0),
                    tint: env.tint(),
                },
            ),
            Kind::Progress { fraction } => {
                let _ = proposal;
                (
                    "ProgressView",
                    Content::Progress {
                        fraction: fraction.map(|f| f.clamp(0.0, 1.0)),
                        tint: env.tint(),
                    },
                )
            }
            _ => (
                "Stepper",
                Content::Stepper {
                    color: env.foreground(),
                },
            ),
        })
    }
}

/// The track of a switch that is off, and the empty part of a slider or
/// progress track: the system fill color.
pub(crate) const SWITCH_OFF: Color = Color {
    r: 120,
    g: 120,
    b: 128,
    a: 41,
};
