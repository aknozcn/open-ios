//! A nested description of a view tree, for front-ends that build whole
//! trees (the preview interpreter) and for tests.
//!
//! It is only a convenience: [`Node::to_transaction`] lowers it to one
//! [`Transaction`] with ids assigned in pre-order, starting at 1.

use super::grid::GridTrack;
use super::props::{Alignment, Axis, FrameDim, Insets, ShapeKind, Span};
use super::{
    Kind, Modifier as SceneModifier, NodeId, Op, Scene, SceneError, SceneNode, Transaction,
};
use crate::style::{ColorValue, EnvValue};

/// `.background` or `.overlay` content.
#[derive(Debug, Clone, PartialEq)]
pub struct Decoration {
    pub view: Box<Node>,
    pub alignment: Alignment,
    /// A color passed without `alignment:` extends into the safe area.
    pub bleeds: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Modifier {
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
    /// `.layoutPriority(n)`.
    LayoutPriority(f32),
    FixedSize {
        horizontal: bool,
        vertical: bool,
    },
    /// Edges as a bit set (`scene::edges`).
    IgnoresSafeArea {
        edges: u8,
    },
    /// `.alignmentGuide`; see `scene::Modifier::AlignmentGuide`.
    AlignmentGuide {
        axis: Axis,
        key: f32,
        offset: f32,
        width: f32,
        height: f32,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub kind: NodeKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq)]
pub enum NodeKind {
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
    /// `ViewThatFits(in:)`.
    ViewThatFits {
        horizontal: bool,
        vertical: bool,
        children: Vec<Node>,
    },
    /// `ScrollView(axes)`; `content` is one view (several are grouped by the
    /// front-end).
    ScrollView {
        horizontal: bool,
        vertical: bool,
        /// The `showsIndicators` argument.
        indicators: bool,
        /// Hash of the view's identity path (see `Kind::Scroll`).
        key_hash: u64,
        content: Box<Node>,
    },
    /// `LazyVStack` or `LazyHStack`.
    LazyStack {
        axis: Axis,
        spacing: Option<f32>,
        alignment: Alignment,
        children: Vec<Node>,
    },
    /// `LazyVGrid` or `LazyHGrid`.
    Grid {
        axis: Axis,
        tracks: Vec<GridTrack>,
        spacing: Option<f32>,
        alignment: Alignment,
        children: Vec<Node>,
    },
    /// `GeometryReader`; the children were built for one proxy value.
    GeometryReader {
        children: Vec<Node>,
    },
    /// A view with a front-end `Layout` (see `Kind::CustomLayout`).
    CustomLayout {
        name: String,
        epoch: u64,
        children: Vec<Node>,
    },
    /// A navigation or presentation node (`Kind::NavPage`, `Kind::TabView`,
    /// `Kind::Modal`, ...) with its children in scene order. `kind` must be one
    /// of those kinds; its child count is checked when the scene is committed.
    Chrome {
        kind: Kind,
        children: Vec<Node>,
    },
    /// `Image(systemName:)`; see `Kind::Symbol`.
    Symbol {
        name: String,
        mode: u8,
        resizable: bool,
    },
    /// The switch of a `Toggle`.
    Switch {
        on: bool,
    },
    Slider {
        fraction: f32,
    },
    /// Linear for `Some`, a spinner for `None`.
    Progress {
        fraction: Option<f32>,
    },
    Stepper,
}

impl Node {
    /// Creates every node of the tree in pre-order (ids 1, 2, ...) and makes
    /// the first one the root.
    pub fn to_transaction(&self) -> Transaction {
        let mut ops = Vec::new();
        let mut next: NodeId = 1;
        let root = self.lower(&mut next, &mut ops);
        ops.push(Op::SetRoot(root));
        Transaction { ops }
    }

    /// A fresh scene holding this tree.
    pub fn to_scene(&self) -> Result<Scene, SceneError> {
        let mut scene = Scene::new();
        scene.commit(self.to_transaction())?;
        Ok(scene)
    }

    fn lower(&self, next: &mut NodeId, ops: &mut Vec<Op>) -> NodeId {
        let id = *next;
        *next += 1;
        let slot = ops.len();
        ops.push(Op::Create(SceneNode {
            id,
            kind: Kind::Divider,
            children: Vec::new(),
            span: self.span,
            view_name: None,
        }));
        let (kind, views): (Kind, Vec<&Node>) = match &self.kind {
            NodeKind::Text { content } => (
                Kind::Text {
                    content: content.clone(),
                },
                Vec::new(),
            ),
            NodeKind::Stack {
                axis,
                spacing,
                alignment,
                children,
            } => (
                Kind::Stack {
                    axis: *axis,
                    spacing: *spacing,
                    alignment: *alignment,
                },
                children.iter().collect(),
            ),
            NodeKind::ZStack {
                alignment,
                children,
            } => (
                Kind::ZStack {
                    alignment: *alignment,
                },
                children.iter().collect(),
            ),
            NodeKind::Spacer { min_length } => (
                Kind::Spacer {
                    min_length: *min_length,
                },
                Vec::new(),
            ),
            NodeKind::Shape { shape, fill } => (
                Kind::Shape {
                    shape: *shape,
                    fill: *fill,
                },
                Vec::new(),
            ),
            NodeKind::Color(color) => (Kind::Color(*color), Vec::new()),
            NodeKind::Button { label } => (Kind::Button, vec![&**label]),
            NodeKind::Divider => (Kind::Divider, Vec::new()),
            NodeKind::Modified { modifier, child } => {
                let (props, decoration) = modifier.lower();
                let mut views: Vec<&Node> = vec![&**child];
                views.extend(decoration);
                (Kind::Modified(props), views)
            }
            NodeKind::Placeholder { name } => {
                (Kind::Placeholder { name: name.clone() }, Vec::new())
            }
            NodeKind::ViewThatFits {
                horizontal,
                vertical,
                children,
            } => (
                Kind::ViewThatFits {
                    horizontal: *horizontal,
                    vertical: *vertical,
                },
                children.iter().collect(),
            ),
            NodeKind::ScrollView {
                horizontal,
                vertical,
                indicators,
                key_hash,
                content,
            } => (
                Kind::Scroll {
                    horizontal: *horizontal,
                    vertical: *vertical,
                    indicators: *indicators,
                    key_hash: *key_hash,
                },
                vec![&**content],
            ),
            NodeKind::LazyStack {
                axis,
                spacing,
                alignment,
                children,
            } => (
                Kind::LazyStack {
                    axis: *axis,
                    spacing: *spacing,
                    alignment: *alignment,
                },
                children.iter().collect(),
            ),
            NodeKind::Grid {
                axis,
                tracks,
                spacing,
                alignment,
                children,
            } => (
                Kind::Grid {
                    axis: *axis,
                    tracks: tracks.clone(),
                    spacing: *spacing,
                    alignment: *alignment,
                },
                children.iter().collect(),
            ),
            NodeKind::Chrome { kind, children } => (kind.clone(), children.iter().collect()),
            NodeKind::GeometryReader { children } => {
                (Kind::GeometryReader, children.iter().collect())
            }
            NodeKind::CustomLayout {
                name,
                epoch,
                children,
            } => (
                Kind::CustomLayout {
                    name: name.clone(),
                    epoch: *epoch,
                },
                children.iter().collect(),
            ),
            NodeKind::Symbol {
                name,
                mode,
                resizable,
            } => (
                Kind::Symbol {
                    name: name.clone(),
                    mode: *mode,
                    resizable: *resizable,
                },
                Vec::new(),
            ),
            NodeKind::Switch { on } => (Kind::Switch { on: *on }, Vec::new()),
            NodeKind::Slider { fraction } => (
                Kind::Slider {
                    fraction: *fraction,
                },
                Vec::new(),
            ),
            NodeKind::Progress { fraction } => (
                Kind::Progress {
                    fraction: *fraction,
                },
                Vec::new(),
            ),
            NodeKind::Stepper => (Kind::Stepper, Vec::new()),
        };
        let children: Vec<NodeId> = views.iter().map(|v| v.lower(next, ops)).collect();
        if let Some(Op::Create(node)) = ops.get_mut(slot) {
            node.kind = kind;
            node.children = children;
        }
        id
    }
}

impl Modifier {
    /// The scene properties and, for a background or overlay, the decoration
    /// view that becomes the second child.
    fn lower(&self) -> (SceneModifier, Option<&Node>) {
        match self {
            Modifier::Padding(insets) => (SceneModifier::Padding(*insets), None),
            Modifier::Frame {
                width,
                height,
                alignment,
            } => (
                SceneModifier::Frame {
                    width: *width,
                    height: *height,
                    alignment: *alignment,
                },
                None,
            ),
            Modifier::Background(d) => (
                SceneModifier::Background {
                    alignment: d.alignment,
                    bleeds: d.bleeds,
                },
                Some(&*d.view),
            ),
            Modifier::Overlay(d) => (
                SceneModifier::Overlay {
                    alignment: d.alignment,
                    bleeds: d.bleeds,
                },
                Some(&*d.view),
            ),
            Modifier::Clip(shape) => (SceneModifier::Clip(*shape), None),
            Modifier::Opacity(opacity) => (SceneModifier::Opacity(*opacity), None),
            Modifier::Offset { x, y } => (SceneModifier::Offset { x: *x, y: *y }, None),
            Modifier::Environment(value) => (SceneModifier::Environment(*value), None),
            Modifier::LayoutPriority(value) => (SceneModifier::LayoutPriority(*value), None),
            Modifier::FixedSize {
                horizontal,
                vertical,
            } => (
                SceneModifier::FixedSize {
                    horizontal: *horizontal,
                    vertical: *vertical,
                },
                None,
            ),
            Modifier::AlignmentGuide {
                axis,
                key,
                offset,
                width,
                height,
            } => (
                SceneModifier::AlignmentGuide {
                    axis: *axis,
                    key: *key,
                    offset: *offset,
                    width: *width,
                    height: *height,
                },
                None,
            ),
            Modifier::IgnoresSafeArea { edges } => {
                (SceneModifier::IgnoresSafeArea { edges: *edges }, None)
            }
        }
    }
}
