//! Node tree → frames in points (docs/design/layout-algorithm.md).
//!
//! Sizing runs on unrounded values; frames are snapped to device pixels only
//! when a [`LayoutNode`] is emitted.

mod chrome;
#[cfg(test)]
mod chrome_tests;
pub(crate) mod controls;
#[cfg(test)]
mod controls_tests;
mod custom;
mod forms;
#[cfg(test)]
mod forms_tests;
mod grid;
mod guides;
mod scroll;
#[cfg(test)]
pub(crate) mod scroll_tests;
mod stack;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_custom;
#[cfg(test)]
mod tests_guides;

use std::collections::HashMap;

use crate::device::DeviceInfo;
use crate::diag::{self, Diagnostics};
use crate::scene::{
    edges, Alignment, Axis, FrameDim, Insets, Kind, Modifier, NodeId, Scene, SceneError, SceneNode,
    ShapeKind, Span,
};
use crate::style::{Color, Env, Font};
use crate::text::{TextBlock, TextOptions, TextSystem};
use crate::EngineError;
pub use chrome::{Chrome, Deco};
pub use custom::{LayoutAccess, LayoutCallbacks};
pub use scroll::ScrollInfo;
use stack::Stack;

/// Inner margin around a placeholder's label.
const PLACEHOLDER_PADDING: f32 = 8.0;
/// Size of a shape or color in an unspecified dimension.
const UNSPECIFIED_LENGTH: f32 = 10.0;
const DEFAULT_SPACER_LENGTH: f32 = 8.0;
/// Tolerance for comparing lengths and edges, in points.
const EDGE_SLACK: f32 = 0.01;

/// `None` = ideal, 0 = minimum, infinity = maximum.
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Proposal {
    pub w: Option<f32>,
    pub h: Option<f32>,
}

#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Size {
    pub w: f32,
    pub h: f32,
}

/// A frame in points, in absolute screen coordinates.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    /// Where a child of `size` goes when aligned inside `self`.
    fn aligned(self, size: Size, alignment: Alignment) -> (f32, f32) {
        // Baseline keys (negative) are handled by `guides`; here they centre.
        let (fx, fy) = (guides::plain(alignment.x), guides::plain(alignment.y));
        (
            self.x + (self.w - size.w) * fx,
            self.y + (self.h - size.h) * fy,
        )
    }

    /// Rounds each edge to the nearest device pixel.
    fn snapped(self, scale: f32) -> Rect {
        let snap = |v: f32| (v * scale).round() / scale;
        let (x, y) = (snap(self.x), snap(self.y));
        Rect {
            x,
            y,
            w: snap(self.x + self.w) - x,
            h: snap(self.y + self.h) - y,
        }
    }
}

/// A placed view.
#[derive(Debug, Clone)]
pub struct LayoutNode {
    /// View or modifier kind, e.g. `VStack`, `Text` or `Padding`.
    pub kind: &'static str,
    /// Snapped to device pixels.
    pub frame: Rect,
    /// 1-based source line.
    pub line: u32,
    /// The scene node that was placed. Not part of any serialized output.
    pub node: NodeId,
    /// In draw order.
    pub children: Vec<LayoutNode>,
    #[doc(hidden)]
    pub content: Content,
}

impl LayoutNode {
    /// The placed node of scene node `id`, if it has one (environment
    /// modifiers add no layout node).
    pub fn find(&self, id: NodeId) -> Option<&LayoutNode> {
        if self.node == id {
            return Some(self);
        }
        self.children.iter().find_map(|child| child.find(id))
    }

    /// The id of the innermost button whose frame contains the point (screen
    /// points); later siblings are on top and win. `None` if there is none.
    pub fn hit_button(&self, x: f32, y: f32) -> Option<NodeId> {
        // A modal is on top of everything: only the presented view (the second
        // child) takes taps, and a tap outside it may dismiss the modal.
        if let Content::Chrome(chrome) = &self.content {
            if let Some(dismiss) = chrome.modal {
                let hit = self.children.get(1).and_then(|view| view.hit_button(x, y));
                return hit.or(dismiss.then_some(self.node));
            }
        }
        // What a scroll view scrolled out of its viewport cannot be hit.
        if let Content::Scroll(info) = &self.content {
            let v = info.viewport;
            if !(x >= v.x && x < v.x + v.w && y >= v.y && y < v.y + v.h) {
                return None;
            }
        }
        for child in self.children.iter().rev() {
            if let Some(id) = child.hit_button(x, y) {
                return Some(id);
            }
        }
        let f = self.frame;
        let inside = x >= f.x && x < f.x + f.w && y >= f.y && y < f.y + f.h;
        (self.kind == "Button" && inside).then_some(self.node)
    }
}

/// A drawing effect on a group of views: `.scaleEffect`, `.rotationEffect`,
/// and what the animator applies for a transition. The matrix turns the group
/// about the anchor, then moves it by `(dx, dy)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Effect {
    pub dx: f32,
    pub dy: f32,
    pub sx: f32,
    pub sy: f32,
    /// Clockwise.
    pub degrees: f32,
    pub opacity: f32,
    /// The point the group turns and scales about, as factors of the frame.
    pub anchor: (f32, f32),
}

impl Effect {
    pub const IDENTITY: Effect = Effect {
        dx: 0.0,
        dy: 0.0,
        sx: 1.0,
        sy: 1.0,
        degrees: 0.0,
        opacity: 1.0,
        anchor: (0.5, 0.5),
    };

    pub fn is_identity(&self) -> bool {
        self.is_untransformed() && self.opacity >= 1.0
    }

    /// True if the group is not moved, scaled or turned (it may be faded).
    pub fn is_untransformed(&self) -> bool {
        self.dx == 0.0 && self.dy == 0.0 && self.sx == 1.0 && self.sy == 1.0 && self.degrees == 0.0
    }

    /// True if the group is only moved (and maybe faded).
    pub fn is_translation(&self) -> bool {
        self.sx == 1.0 && self.sy == 1.0 && self.degrees == 0.0
    }

    /// The transform for a group whose frame is `frame`: `[sx, ky, kx, sy, tx,
    /// ty]` (`x' = sx*x + kx*y + tx`).
    pub fn matrix(&self, frame: Rect) -> [f32; 6] {
        let (ax, ay) = (
            frame.x + self.anchor.0 * frame.w,
            frame.y + self.anchor.1 * frame.h,
        );
        let (sin, cos) = self.degrees.to_radians().sin_cos();
        let (a, b, c, d) = (cos * self.sx, sin * self.sx, -sin * self.sy, cos * self.sy);
        [
            a,
            b,
            c,
            d,
            self.dx + ax - (a * ax + c * ay),
            self.dy + ay - (b * ax + d * ay),
        ]
    }
}

/// What a node draws itself, before its children.
#[doc(hidden)]
#[derive(Debug, Clone)]
pub enum Content {
    Nothing,
    Text {
        block: TextBlock,
        color: Color,
    },
    Placeholder {
        label: TextBlock,
    },
    Shape {
        shape: ShapeKind,
        color: Color,
    },
    /// A color view. `paint` is larger than the frame if it bleeds into the
    /// safe area.
    Fill {
        color: Color,
        paint: Rect,
    },
    /// Children are clipped to this shape of the frame.
    Clip(ShapeKind),
    /// Children are composited as one group with this opacity.
    Opacity(f32),
    /// Children are drawn as one group moved, scaled, turned and faded (see
    /// [`Effect`]); layout is not affected.
    Effect(Effect),
    /// A scroll view: children are in content coordinates (see `compose`).
    Scroll(ScrollInfo),
    /// Bars, cards and glyphs that navigation and presentation nodes draw
    /// themselves.
    Chrome(Box<Chrome>),
    /// A stand-in icon in the frame's largest centred square.
    Symbol {
        name: String,
        weight: crate::icons::Weight,
        color: Color,
    },
    Switch {
        on: bool,
        /// The color of the track.
        track: Color,
    },
    Slider {
        fraction: f32,
        tint: Color,
    },
    /// `None` is the spinner.
    Progress {
        fraction: Option<f32>,
        tint: Color,
    },
    Stepper {
        color: Color,
    },
}

/// Lays out the root view of `scene`, centered in the device's safe area. The
/// scene is only read; results go to the returned tree. A scene with a
/// `CustomLayout` needs [`layout_root_with`].
pub fn layout_root(
    scene: &Scene,
    device: &DeviceInfo,
    text: &mut TextSystem,
    diags: &mut Diagnostics,
) -> Result<LayoutNode, EngineError> {
    layout_root_with(scene, device, text, diags, None)
}

/// Like [`layout_root`], with the callbacks that run the front-end's custom
/// layouts. The scene is frozen for the pass: the callbacks cannot change it.
pub fn layout_root_with(
    scene: &Scene,
    device: &DeviceInfo,
    text: &mut TextSystem,
    diags: &mut Diagnostics,
    callbacks: Option<&dyn LayoutCallbacks>,
) -> Result<LayoutNode, EngineError> {
    let root = scene.root().ok_or(EngineError::EmptyScene)?;
    let mut layout = Layout::new(scene, device, text, diags);
    layout.callbacks = callbacks;
    let safe = layout.safe;
    let env = Env::default();
    let proposal = Proposal {
        w: Some(safe.w),
        h: Some(safe.h),
    };
    let size = layout.size_that_fits(root, proposal, &env)?;
    if size.w > safe.w + EDGE_SLACK || size.h > safe.h + EDGE_SLACK {
        let span = layout.node(root)?.span;
        layout.diags.warning(
            diag::CONTENT_OVERFLOW,
            span,
            "content does not fit the safe area (it overflows)",
        );
    }
    let origin = safe.aligned(size, Alignment::CENTER);
    layout.place(root, origin, proposal, &env)
}

/// Identifies one measurement: node id and proposal bits. A node's
/// environment follows from its position in the tree, so it is not part of it.
type CacheKey = (NodeId, Option<u32>, Option<u32>);

/// One layout pass over a frozen scene.
#[doc(hidden)]
pub struct Layout<'a> {
    scene: &'a Scene,
    text: &'a mut TextSystem,
    diags: &'a mut Diagnostics,
    scale: f32,
    screen: Size,
    safe: Rect,
    /// The safe area of the window (the device's), whatever the views being
    /// placed treat as theirs (a sheet's card has its own).
    window_safe: Rect,
    /// The rect a bar or a color may bleed into: the screen, or the card of a
    /// sheet while its content is placed.
    canvas: Rect,
    cache: HashMap<CacheKey, Size>,
    /// Runs custom layouts; `None` when the front-end has none.
    callbacks: Option<&'a dyn LayoutCallbacks>,
}

impl<'a> Layout<'a> {
    #[doc(hidden)]
    pub fn new(
        scene: &'a Scene,
        device: &DeviceInfo,
        text: &'a mut TextSystem,
        diags: &'a mut Diagnostics,
    ) -> Self {
        let screen = Size {
            w: device.width_pt as f32,
            h: device.height_pt as f32,
        };
        let safe = Rect {
            x: 0.0,
            y: device.safe_top as f32,
            w: screen.w,
            h: (device.height_pt - device.safe_top - device.safe_bottom) as f32,
        };
        Self {
            scene,
            text,
            diags,
            scale: device.scale as f32,
            screen,
            safe,
            window_safe: safe,
            canvas: Rect {
                x: 0.0,
                y: 0.0,
                w: screen.w,
                h: screen.h,
            },
            cache: HashMap::new(),
            callbacks: None,
        }
    }

    /// A node of the scene. The scene is validated when committed, so a
    /// missing node means a bug in the caller.
    fn node(&self, id: NodeId) -> Result<&'a SceneNode, EngineError> {
        self.scene
            .node(id)
            .ok_or(EngineError::Scene(SceneError::UnknownNode(id)))
    }

    /// The `index`th child of `node`.
    fn child(&self, node: &SceneNode, index: usize) -> Result<NodeId, EngineError> {
        node.children
            .get(index)
            .copied()
            .ok_or(EngineError::Scene(SceneError::BadChildCount {
                id: node.id,
                expected: index + 1,
                found: node.children.len(),
            }))
    }

    /// Cached: stacks measure every child several times, at every depth.
    #[doc(hidden)]
    pub fn size_that_fits(
        &mut self,
        id: NodeId,
        proposal: Proposal,
        env: &Env,
    ) -> Result<Size, EngineError> {
        let key = (
            id,
            proposal.w.map(f32::to_bits),
            proposal.h.map(f32::to_bits),
        );
        if let Some(&size) = self.cache.get(&key) {
            return Ok(size);
        }
        let size = self.measure(id, proposal, env)?;
        self.cache.insert(key, size);
        Ok(size)
    }

    fn measure(&mut self, id: NodeId, proposal: Proposal, env: &Env) -> Result<Size, EngineError> {
        let node = self.node(id)?;
        let greedy = Size {
            w: proposal.w.unwrap_or(UNSPECIFIED_LENGTH),
            h: proposal.h.unwrap_or(UNSPECIFIED_LENGTH),
        };
        Ok(match &node.kind {
            Kind::Text { content } => {
                let block = self.text_block(content, proposal, env)?;
                let width = proposal.w.map_or(block.width, |w| block.width.min(w));
                Size {
                    w: self.round_up(width),
                    h: self.round_up(block.height),
                }
            }
            Kind::Placeholder { name } => {
                let label = self.placeholder_label(name, proposal)?;
                let width = label.width + 2.0 * PLACEHOLDER_PADDING;
                Size {
                    w: proposal.w.map_or(width, |w| width.min(w)),
                    h: label.height + 2.0 * PLACEHOLDER_PADDING,
                }
            }
            Kind::Shape {
                shape: ShapeKind::Circle,
                ..
            } => {
                let side = greedy.w.min(greedy.h);
                Size { w: side, h: side }
            }
            Kind::Shape { .. } | Kind::Color(_) => greedy,
            Kind::Symbol { .. }
            | Kind::Switch { .. }
            | Kind::Slider { .. }
            | Kind::Progress { .. }
            | Kind::Stepper => self.measure_control(&node.kind, proposal, env),
            Kind::Divider => {
                let line = 1.0 / self.scale;
                match env.stack_axis {
                    Some(Axis::Horizontal) => Size {
                        w: line,
                        h: greedy.h,
                    },
                    _ => Size {
                        w: greedy.w,
                        h: line,
                    },
                }
            }
            Kind::Button => {
                let label = self.child(node, 0)?;
                self.size_that_fits(label, proposal, &env.button_label())?
            }
            Kind::Spacer { min_length } => {
                let min = min_length.unwrap_or(DEFAULT_SPACER_LENGTH);
                let along = |p: Option<f32>| p.map_or(min, |v| v.max(min));
                let (w, h) = (along(proposal.w), along(proposal.h));
                match env.stack_axis {
                    Some(Axis::Horizontal) => Size { w, h: 0.0 },
                    Some(Axis::Vertical) => Size { w: 0.0, h },
                    None => Size { w, h },
                }
            }
            Kind::Stack {
                axis,
                spacing,
                alignment,
            } => {
                let stack = Stack {
                    axis: *axis,
                    spacing: *spacing,
                    alignment: *alignment,
                    children: &node.children,
                };
                self.allocate(stack, proposal, env)?.size
            }
            Kind::ViewThatFits {
                horizontal,
                vertical,
            } => match self.pick_fitting(node, (*horizontal, *vertical), proposal, env)? {
                Some(chosen) => self.size_that_fits(chosen, proposal, env)?,
                None => Size { w: 0.0, h: 0.0 },
            },
            Kind::LazyStack {
                axis,
                spacing,
                alignment,
            } => {
                let children = self.lazy_children(node);
                let stack = Stack {
                    axis: *axis,
                    spacing: *spacing,
                    alignment: *alignment,
                    children: &children,
                };
                self.allocate(stack, proposal, env)?.size
            }
            Kind::Grid {
                axis,
                tracks,
                spacing,
                ..
            } => self.measure_grid(node, *axis, tracks, *spacing, proposal, env)?,
            Kind::Scroll {
                horizontal,
                vertical,
                ..
            } => self.measure_scroll(node, (*horizontal, *vertical), proposal, env)?,
            Kind::GeometryReader => greedy,
            Kind::CustomLayout { name, .. } => self.measure_custom(node, name, proposal, env)?,
            Kind::ZStack { alignment } if self.zstack_needs_guides(node, *alignment) => {
                self.arrange_zstack(node, *alignment, proposal, env)?.size
            }
            Kind::ZStack { .. } => {
                let env = env.within(None);
                let mut size = Size { w: 0.0, h: 0.0 };
                for &child in &node.children {
                    let child = self.size_that_fits(child, proposal, &env)?;
                    size.w = size.w.max(child.w);
                    size.h = size.h.max(child.h);
                }
                size
            }
            Kind::NavPage { .. }
            | Kind::NavBack { .. }
            | Kind::TabView { .. }
            | Kind::TabItem { .. }
            | Kind::Modal { .. }
            | Kind::Dialog { .. } => self
                .measure_chrome(node, proposal, env)?
                .unwrap_or(Size { w: 0.0, h: 0.0 }),
            Kind::ListSection { .. }
            | Kind::Segmented { .. }
            | Kind::MenuPopup { .. }
            | Kind::TextInput { .. }
            | Kind::Keyboard { .. }
            | Kind::KeyCap { .. } => self.measure_form(node, proposal, env)?,
            Kind::Modified(modifier) => {
                let child = self.child(node, 0)?;
                match modifier {
                    Modifier::Padding(insets) => {
                        let inner = self.size_that_fits(child, deflate(proposal, *insets), env)?;
                        Size {
                            w: (inner.w + insets.leading + insets.trailing).max(0.0),
                            h: (inner.h + insets.top + insets.bottom).max(0.0),
                        }
                    }
                    Modifier::Frame { width, height, .. } => {
                        let inner = frame_proposal(*width, *height, proposal);
                        let inner = self.size_that_fits(child, inner, env)?;
                        Size {
                            w: frame_length(*width, proposal.w, inner.w),
                            h: frame_length(*height, proposal.h, inner.h),
                        }
                    }
                    Modifier::Background { .. }
                    | Modifier::Overlay { .. }
                    | Modifier::Clip(_)
                    | Modifier::Opacity(_)
                    | Modifier::ScaleEffect { .. }
                    | Modifier::RotationEffect { .. }
                    | Modifier::Transition { .. }
                    | Modifier::Offset { .. } => self.size_that_fits(child, proposal, env)?,
                    Modifier::Environment(value) => {
                        self.size_that_fits(child, proposal, &env.with(*value))?
                    }
                    Modifier::LayoutPriority(_)
                    | Modifier::IgnoresSafeArea { .. }
                    | Modifier::AlignmentGuide { .. } => {
                        self.size_that_fits(child, proposal, env)?
                    }
                    Modifier::FixedSize {
                        horizontal,
                        vertical,
                    } => {
                        let inner = fixed_proposal(proposal, *horizontal, *vertical);
                        self.size_that_fits(child, inner, env)?
                    }
                }
            }
        })
    }

    /// The alternative `ViewThatFits` shows: the first whose ideal size fits
    /// the proposal on the checked axes, else the last.
    fn pick_fitting(
        &mut self,
        node: &SceneNode,
        axes: (bool, bool),
        proposal: Proposal,
        env: &Env,
    ) -> Result<Option<NodeId>, EngineError> {
        let ideal = Proposal { w: None, h: None };
        for &child in &node.children {
            let size = self.size_that_fits(child, ideal, env)?;
            let fits = |checked: bool, length: f32, room: Option<f32>| {
                !checked || room.is_none_or(|room| length <= room + EDGE_SLACK)
            };
            if fits(axes.0, size.w, proposal.w) && fits(axes.1, size.h, proposal.h) {
                return Ok(Some(child));
            }
        }
        Ok(node.children.last().copied())
    }

    /// How far the safe area reaches in from each screen edge, in points:
    /// `(top, leading, bottom, trailing)`.
    fn safe_insets(&self) -> (f32, f32, f32, f32) {
        let (safe, canvas) = (self.safe, self.canvas);
        (
            safe.y - canvas.y,
            safe.x - canvas.x,
            canvas.y + canvas.h - safe.y - safe.h,
            canvas.x + canvas.w - safe.x - safe.w,
        )
    }

    /// Places node `id` at `origin` with the proposal it was measured with.
    fn place(
        &mut self,
        id: NodeId,
        origin: (f32, f32),
        proposal: Proposal,
        env: &Env,
    ) -> Result<LayoutNode, EngineError> {
        let node = self.node(id)?;
        let size = self.size_that_fits(id, proposal, env)?;
        debug_assert!(size.w.is_finite() && size.h.is_finite(), "{size:?}");
        let bounds = Rect {
            x: origin.0,
            y: origin.1,
            w: size.w,
            h: size.h,
        };
        let frame = bounds.snapped(self.scale);
        let mut children = Vec::new();
        let mut frame_override = None;
        let (kind, content) = match &node.kind {
            Kind::Text { content } => {
                let block = self.text_block(content, proposal, env)?;
                self.report_missing(&block, node.span);
                let color = env.foreground();
                ("Text", Content::Text { block, color })
            }
            Kind::Placeholder { name } => {
                let label = self.placeholder_label(name, proposal)?;
                self.report_missing(&label, node.span);
                ("Placeholder", Content::Placeholder { label })
            }
            Kind::Shape { shape, fill } => {
                let kind = match shape {
                    ShapeKind::Rectangle => "Rectangle",
                    ShapeKind::RoundedRectangle { .. } => "RoundedRectangle",
                    ShapeKind::Circle => "Circle",
                    ShapeKind::Capsule => "Capsule",
                };
                let content = Content::Shape {
                    shape: *shape,
                    color: fill.map_or(env.foreground(), |fill| fill.resolve(env)),
                };
                (kind, content)
            }
            Kind::Color(color) => {
                let content = Content::Fill {
                    color: color.resolve(env),
                    paint: frame,
                };
                ("Color", content)
            }
            Kind::Spacer { .. } => ("Spacer", Content::Nothing),
            Kind::Symbol { .. }
            | Kind::Switch { .. }
            | Kind::Slider { .. }
            | Kind::Progress { .. }
            | Kind::Stepper => self.place_control(&node.kind, proposal, env, node.span)?,
            Kind::Divider => {
                let content = Content::Shape {
                    shape: ShapeKind::Rectangle,
                    color: Color::DIVIDER,
                };
                ("Divider", content)
            }
            Kind::Button => {
                let label = self.child(node, 0)?;
                children.push(self.place(label, origin, proposal, &env.button_label())?);
                ("Button", Content::Nothing)
            }
            Kind::Stack {
                axis,
                spacing,
                alignment,
            } => {
                let stack = Stack {
                    axis: *axis,
                    spacing: *spacing,
                    alignment: *alignment,
                    children: &node.children,
                };
                children = self.place_stack(stack, bounds, proposal, env)?;
                let kind = match axis {
                    Axis::Horizontal => "HStack",
                    Axis::Vertical => "VStack",
                };
                (kind, Content::Nothing)
            }
            Kind::ViewThatFits {
                horizontal,
                vertical,
            } => {
                if let Some(chosen) =
                    self.pick_fitting(node, (*horizontal, *vertical), proposal, env)?
                {
                    children.push(self.place(chosen, origin, proposal, env)?);
                }
                ("ViewThatFits", Content::Nothing)
            }
            Kind::LazyStack {
                axis,
                spacing,
                alignment,
            } => {
                self.report_lazy(node);
                let kept = self.lazy_children(node);
                let stack = Stack {
                    axis: *axis,
                    spacing: *spacing,
                    alignment: *alignment,
                    children: &kept,
                };
                children = self.place_stack(stack, bounds, proposal, env)?;
                let kind = match axis {
                    Axis::Horizontal => "LazyHStack",
                    Axis::Vertical => "LazyVStack",
                };
                (kind, Content::Nothing)
            }
            Kind::Grid {
                axis,
                tracks,
                spacing,
                alignment,
            } => {
                self.report_lazy(node);
                children = self.place_grid(
                    node, *axis, tracks, *spacing, *alignment, bounds, proposal, env,
                )?;
                let kind = match axis {
                    Axis::Horizontal => "LazyHGrid",
                    Axis::Vertical => "LazyVGrid",
                };
                (kind, Content::Nothing)
            }
            Kind::Scroll {
                horizontal,
                vertical,
                indicators,
                key_hash,
            } => {
                let args = scroll::ScrollArgs {
                    axes: (*horizontal, *vertical),
                    indicators: *indicators,
                    key_hash: *key_hash,
                };
                let (placed, content) =
                    self.place_scroll(node, args, bounds, frame, proposal, env)?;
                children = placed;
                ("ScrollView", content)
            }
            Kind::GeometryReader => {
                // Every child gets the whole size and sits at the top
                // leading corner; they overlap.
                let env = env.within(None);
                let inner = Proposal {
                    w: Some(size.w),
                    h: Some(size.h),
                };
                for &view in &node.children {
                    children.push(self.place(view, origin, inner, &env)?);
                }
                ("GeometryReader", Content::Nothing)
            }
            Kind::CustomLayout { name, .. } => {
                children = self.place_custom(node, name, bounds, proposal, env)?;
                ("CustomLayout", Content::Nothing)
            }
            Kind::ZStack { alignment } if self.zstack_needs_guides(node, *alignment) => {
                let arranged = self.arrange_zstack(node, *alignment, proposal, env)?;
                let env = env.within(None);
                for (&view, offset) in node.children.iter().zip(&arranged.offsets) {
                    let origin = (bounds.x + offset.0, bounds.y + offset.1);
                    children.push(self.place(view, origin, proposal, &env)?);
                }
                ("ZStack", Content::Nothing)
            }
            Kind::ZStack { alignment } => {
                let env = env.within(None);
                for &view in &node.children {
                    let size = self.size_that_fits(view, proposal, &env)?;
                    let origin = bounds.aligned(size, *alignment);
                    children.push(self.place(view, origin, proposal, &env)?);
                }
                ("ZStack", Content::Nothing)
            }
            Kind::NavPage { .. }
            | Kind::NavBack { .. }
            | Kind::TabView { .. }
            | Kind::TabItem { .. }
            | Kind::Modal { .. }
            | Kind::Dialog { .. } => {
                let (kind, content, placed) = self.place_chrome(node, bounds, proposal, env)?;
                children = placed;
                (kind, content)
            }
            Kind::ListSection { .. }
            | Kind::Segmented { .. }
            | Kind::MenuPopup { .. }
            | Kind::TextInput { .. }
            | Kind::Keyboard { .. }
            | Kind::KeyCap { .. } => {
                let (kind, content, placed) = self.place_form(node, bounds, proposal, env)?;
                children = placed;
                (kind, content)
            }
            Kind::Modified(modifier) => {
                let child = self.child(node, 0)?;
                match modifier {
                    Modifier::Padding(insets) => {
                        let origin = (bounds.x + insets.leading, bounds.y + insets.top);
                        children.push(self.place(
                            child,
                            origin,
                            deflate(proposal, *insets),
                            env,
                        )?);
                        ("Padding", Content::Nothing)
                    }
                    Modifier::Frame {
                        width,
                        height,
                        alignment,
                    } => {
                        let inner = frame_proposal(*width, *height, proposal);
                        let size = self.size_that_fits(child, inner, env)?;
                        let origin =
                            self.frame_child_origin(child, bounds, size, inner, env, *alignment)?;
                        children.push(self.place(child, origin, inner, env)?);
                        ("Frame", Content::Nothing)
                    }
                    Modifier::Background { alignment, bleeds } => {
                        let view = self.child(node, 1)?;
                        let outer = (child, proposal);
                        children
                            .push(self.decorate(view, *alignment, *bleeds, bounds, outer, env)?);
                        children.push(self.place(child, origin, proposal, env)?);
                        ("Background", Content::Nothing)
                    }
                    Modifier::Overlay { alignment, bleeds } => {
                        let view = self.child(node, 1)?;
                        children.push(self.place(child, origin, proposal, env)?);
                        let outer = (child, proposal);
                        children
                            .push(self.decorate(view, *alignment, *bleeds, bounds, outer, env)?);
                        ("Overlay", Content::Nothing)
                    }
                    Modifier::Clip(shape) => {
                        children.push(self.place(child, origin, proposal, env)?);
                        ("ClipShape", Content::Clip(*shape))
                    }
                    Modifier::Opacity(opacity) => {
                        children.push(self.place(child, origin, proposal, env)?);
                        ("Opacity", Content::Opacity(*opacity))
                    }
                    Modifier::ScaleEffect { x, y, anchor } => {
                        children.push(self.place(child, origin, proposal, env)?);
                        let effect = Effect {
                            sx: *x,
                            sy: *y,
                            anchor: (anchor.x, anchor.y),
                            ..Effect::IDENTITY
                        };
                        ("ScaleEffect", Content::Effect(effect))
                    }
                    Modifier::RotationEffect { degrees, anchor } => {
                        children.push(self.place(child, origin, proposal, env)?);
                        let effect = Effect {
                            degrees: *degrees,
                            anchor: (anchor.x, anchor.y),
                            ..Effect::IDENTITY
                        };
                        ("RotationEffect", Content::Effect(effect))
                    }
                    // What a transition does is read from the scene by the
                    // animator; the node only marks where it sits.
                    Modifier::Transition { .. } => {
                        children.push(self.place(child, origin, proposal, env)?);
                        ("Transition", Content::Nothing)
                    }
                    Modifier::Offset { x, y } => {
                        let moved = (origin.0 + x, origin.1 + y);
                        children.push(self.place(child, moved, proposal, env)?);
                        ("Offset", Content::Nothing)
                    }
                    // Environment values add no node.
                    Modifier::Environment(value) => {
                        return self.place(child, origin, proposal, &env.with(*value));
                    }
                    // Layout values are read by the stack; they add no node either.
                    Modifier::LayoutPriority(_) | Modifier::AlignmentGuide { .. } => {
                        return self.place(child, origin, proposal, env);
                    }
                    Modifier::FixedSize {
                        horizontal,
                        vertical,
                    } => {
                        let inner = fixed_proposal(proposal, *horizontal, *vertical);
                        children.push(self.place(child, origin, inner, env)?);
                        ("FixedSize", Content::Nothing)
                    }
                    Modifier::IgnoresSafeArea { edges } => {
                        let (top, leading, bottom, trailing) = self.safe_insets();
                        let touches = |edge: f32, safe: f32| (edge - safe).abs() <= EDGE_SLACK;
                        let safe = self.safe;
                        let mut grown = bounds;
                        if edges & edges::TOP != 0 && touches(bounds.y, safe.y) {
                            grown.y -= top;
                            grown.h += top;
                        }
                        if edges & edges::LEADING != 0 && touches(bounds.x, safe.x) {
                            grown.x -= leading;
                            grown.w += leading;
                        }
                        if edges & edges::BOTTOM != 0
                            && touches(bounds.y + bounds.h, safe.y + safe.h)
                        {
                            grown.h += bottom;
                        }
                        if edges & edges::TRAILING != 0
                            && touches(bounds.x + bounds.w, safe.x + safe.w)
                        {
                            grown.w += trailing;
                        }
                        let inner = Proposal {
                            w: proposal.w.map(|_| grown.w),
                            h: proposal.h.map(|_| grown.h),
                        };
                        let size = self.size_that_fits(child, inner, env)?;
                        // A child that fills the grown rect starts at its edge; a
                        // smaller one stays where it would have been.
                        let kept = bounds.aligned(size, Alignment::CENTER);
                        let origin = (
                            if size.w >= grown.w - EDGE_SLACK {
                                grown.x
                            } else {
                                kept.0
                            },
                            if size.h >= grown.h - EDGE_SLACK {
                                grown.y
                            } else {
                                kept.1
                            },
                        );
                        children.push(self.place(child, origin, inner, env)?);
                        frame_override = Some(grown.snapped(self.scale));
                        ("IgnoresSafeArea", Content::Nothing)
                    }
                }
            }
        };
        Ok(LayoutNode {
            kind,
            frame: frame_override.unwrap_or(frame),
            line: node.span.line,
            node: id,
            children,
            content,
        })
    }

    /// Places the secondary view of a background or overlay over `primary`.
    fn decorate(
        &mut self,
        view: NodeId,
        alignment: Alignment,
        bleeds: bool,
        primary: Rect,
        outer: (NodeId, Proposal),
        env: &Env,
    ) -> Result<LayoutNode, EngineError> {
        let outer_env = env;
        let env = env.within(None);
        let proposal = Proposal {
            w: Some(primary.w),
            h: Some(primary.h),
        };
        let size = self.size_that_fits(view, proposal, &env)?;
        let origin =
            match self.decoration_origin(view, outer, alignment, primary, proposal, outer_env)? {
                Some(origin) => origin,
                None => primary.aligned(size, alignment),
            };
        let mut placed = self.place(view, origin, proposal, &env)?;
        if bleeds {
            let bled = self.bleed(primary).snapped(self.scale);
            if let Content::Fill { paint, .. } = &mut placed.content {
                *paint = bled;
            }
        }
        Ok(placed)
    }

    /// Extends every side of `rect` lying on a safe-area edge to the screen edge.
    fn bleed(&self, rect: Rect) -> Rect {
        let on = |a: f32, b: f32| (a - b).abs() <= EDGE_SLACK;
        let safe = self.safe;
        let (mut left, mut top) = (rect.x, rect.y);
        let (mut right, mut bottom) = (rect.x + rect.w, rect.y + rect.h);
        let canvas = self.canvas;
        if on(left, safe.x) {
            left = canvas.x;
        }
        if on(top, safe.y) {
            top = canvas.y;
        }
        if on(right, safe.x + safe.w) {
            right = canvas.x + canvas.w;
        }
        if on(bottom, safe.y + safe.h) {
            bottom = canvas.y + canvas.h;
        }
        Rect {
            x: left,
            y: top,
            w: right - left,
            h: bottom - top,
        }
    }

    /// Rounds a text length up to whole device pixels.
    fn round_up(&self, length: f32) -> f32 {
        ((length * self.scale - 0.01).ceil() / self.scale).max(0.0)
    }

    fn text_block(
        &mut self,
        content: &str,
        proposal: Proposal,
        env: &Env,
    ) -> Result<TextBlock, EngineError> {
        let mut options = TextOptions {
            font: env.text_font(),
            max_width: proposal.w,
            line_limit: env.line_limit,
            alignment: env.text_alignment,
        };
        let block = self.text.layout(content, options)?;
        // A proposed height below the wrapped height keeps only the lines
        // that fit (at least one), the last ending in an ellipsis.
        let lines = block.line_count();
        if let Some(room) = proposal.h.filter(|h| h.is_finite()) {
            if lines > 1 && block.height > room + EDGE_SLACK {
                let line_height = block.height / lines as f32;
                let fit = (((room + EDGE_SLACK) / line_height).floor() as usize).max(1);
                if fit < lines {
                    options.line_limit = Some(options.line_limit.map_or(fit, |l| l.min(fit)));
                    return self.text.layout(content, options);
                }
            }
        }
        Ok(block)
    }

    fn placeholder_label(
        &mut self,
        name: &str,
        proposal: Proposal,
    ) -> Result<TextBlock, EngineError> {
        let inner = proposal.w.map(|w| (w - 2.0 * PLACEHOLDER_PADDING).max(0.0));
        let options = TextOptions {
            max_width: inner,
            ..TextOptions::new(Font::CAPTION)
        };
        self.text.layout(name, options)
    }

    fn report_missing(&mut self, block: &TextBlock, span: Span) {
        if block.missing.is_empty() {
            return;
        }
        let list: Vec<String> = block
            .missing
            .iter()
            .map(|&c| format!("U+{:04X}", u32::from(c)))
            .collect();
        self.diags.warning(
            diag::MISSING_GLYPH,
            span,
            format!("no glyph in the bundled fonts for {}", list.join(", ")),
        );
    }
}

/// The proposal for the child of `.fixedSize`: ideal (`None`) on the fixed axes.
fn fixed_proposal(proposal: Proposal, horizontal: bool, vertical: bool) -> Proposal {
    Proposal {
        w: if horizontal { None } else { proposal.w },
        h: if vertical { None } else { proposal.h },
    }
}

/// The proposal for the child of a padding.
fn deflate(proposal: Proposal, insets: Insets) -> Proposal {
    let shrink = |p: Option<f32>, by: f32| p.map(|v| (v - by).max(0.0));
    Proposal {
        w: shrink(proposal.w, insets.leading + insets.trailing),
        h: shrink(proposal.h, insets.top + insets.bottom),
    }
}

/// `value` limited to the bounds that exist; `min <= max` is guaranteed.
fn clamp(mut value: f32, min: Option<f32>, max: Option<f32>) -> f32 {
    if let Some(min) = min {
        value = value.max(min);
    }
    if let Some(max) = max {
        value = value.min(max);
    }
    value
}

/// The proposal for the child of a frame, one dimension.
fn child_length(dim: FrameDim, proposed: Option<f32>) -> Option<f32> {
    match dim {
        FrameDim::Fixed(length) => Some(length),
        FrameDim::Flexible { min, ideal, max } => proposed.or(ideal).map(|v| clamp(v, min, max)),
    }
}

fn frame_proposal(width: FrameDim, height: FrameDim, proposal: Proposal) -> Proposal {
    Proposal {
        w: child_length(width, proposal.w),
        h: child_length(height, proposal.h),
    }
}

/// The size of a frame in one dimension (memo R5).
fn frame_length(dim: FrameDim, proposed: Option<f32>, child: f32) -> f32 {
    let target = child_length(dim, proposed);
    match dim {
        FrameDim::Fixed(length) => length,
        FrameDim::Flexible { min, ideal, max } => {
            if let (None, Some(_), Some(target)) = (proposed, ideal, target) {
                return target;
            }
            let mut length = child;
            if let Some(min) = min {
                length = min.max(target.map_or(length, |t| length.min(t)));
            }
            if let Some(max) = max {
                length = max.min(target.map_or(length, |t| length.max(t)));
            }
            length
        }
    }
}
