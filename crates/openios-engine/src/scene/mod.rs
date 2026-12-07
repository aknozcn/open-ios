//! The retained scene tree (the engine's input).
//!
//! A front-end changes the scene only through a [`Transaction`], which
//! [`Scene::commit`] validates and applies atomically. Layout and rendering
//! read a committed scene and never change it.
//!
//! Node kinds carry typed properties only; children are referenced by id.
//! The order of `children` is fixed per kind (see [`Kind`]).

use std::collections::{HashMap, HashSet};

use crate::style::{ColorValue, EnvValue};

mod anim;
mod chrome;
mod grid;
pub mod nested;
mod props;
mod scroll;

pub use anim::{AnimSpec, Curve, TransitionEffect};
pub use chrome::ModalStyle;
pub use grid::{GridSize, GridTrack};
pub use props::{Alignment, Axis, FrameDim, Insets, ShapeKind, Span};
pub use scroll::truncated_row_id;

/// Assigned by the front-end; unique within a scene. 0 is reserved for "no
/// node" (front-ends assign ids from 1) and is rejected by
/// [`Scene::commit`].
pub type NodeId = u64;

/// A modifier. Modifiers are wrapper nodes: the first child is the modified
/// view.
#[derive(Debug, Clone, PartialEq)]
pub enum Modifier {
    /// Children: `[child]`.
    Padding(Insets),
    /// Children: `[child]`.
    Frame {
        width: FrameDim,
        height: FrameDim,
        alignment: Alignment,
    },
    /// Children: `[child, decoration_view]`. A color passed without
    /// `alignment:` extends into the safe area (`bleeds`).
    Background { alignment: Alignment, bleeds: bool },
    /// Children: `[child, decoration_view]`.
    Overlay { alignment: Alignment, bleeds: bool },
    /// `.cornerRadius` and `.clipShape`. Children: `[child]`.
    Clip(ShapeKind),
    /// Group opacity, 0 to 1. Children: `[child]`.
    Opacity(f32),
    /// Moves drawing without affecting the layout around the view. Children:
    /// `[child]`.
    Offset { x: f32, y: f32 },
    /// An environment value; it has no layout node of its own. Children:
    /// `[child]`.
    Environment(EnvValue),
    /// `.layoutPriority(n)`: a layout value read by the enclosing stack. It has
    /// no layout node of its own. Children: `[child]`.
    LayoutPriority(f32),
    /// `.fixedSize()`: the child is proposed its ideal size on the fixed axes.
    /// Children: `[child]`.
    FixedSize { horizontal: bool, vertical: bool },
    /// `.ignoresSafeArea(_, edges:)`: grows the view over the safe area on
    /// the edges (a bit set, see [`edges`]) where it touches it. Children:
    /// `[child]`.
    IgnoresSafeArea { edges: u8 },
    /// `.alignmentGuide(_:computeValue:)` for a closure that is linear in the
    /// view's size: the guide `key` on `axis` is `offset + width * w + height * h`
    /// (`w`, `h` = the view's size). `key` is an alignment factor (zero, one
    /// half or one) or [`crate::scene::FIRST_BASELINE`] / [`crate::scene::LAST_BASELINE`].
    /// It has no layout node of its own. Children: `[child]`.
    AlignmentGuide {
        axis: Axis,
        key: f32,
        offset: f32,
        width: f32,
        height: f32,
    },
    /// `.scaleEffect`: draws the view scaled about `anchor` (factors of its
    /// frame) without changing its layout. Children: `[child]`.
    ScaleEffect { x: f32, y: f32, anchor: Alignment },
    /// `.rotationEffect`: draws the view turned clockwise by `degrees` about
    /// `anchor` without changing its layout. Children: `[child]`.
    RotationEffect { degrees: f32, anchor: Alignment },
    /// `.transition`: what the view does when it is inserted into the tree
    /// (`insertion`) or removed from it (`removal`) in an animated transaction.
    /// Children: `[child]`.
    Transition {
        insertion: TransitionEffect,
        removal: TransitionEffect,
    },
}

/// Alignment key (in `Alignment::y`, `Modifier::AlignmentGuide::key`) of the
/// first text baseline. Ordinary alignments use the factors 0, 0.5 and 1.
pub const FIRST_BASELINE: f32 = -1.0;
/// Alignment key of the last text baseline.
pub const LAST_BASELINE: f32 = -2.0;

/// Bits of `Modifier::IgnoresSafeArea::edges`.
pub mod edges {
    pub const TOP: u8 = 1;
    pub const LEADING: u8 = 2;
    pub const BOTTOM: u8 = 4;
    pub const TRAILING: u8 = 8;
    pub const ALL: u8 = 15;
}

/// What a node is, with its typed properties.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    /// Children: none.
    Text { content: String },
    /// `VStack` (vertical axis) or `HStack` (horizontal axis). Only the cross
    /// component of `alignment` is used. Children: the views, in order.
    Stack {
        axis: Axis,
        spacing: Option<f32>,
        alignment: Alignment,
    },
    /// Children: the views, back to front.
    ZStack { alignment: Alignment },
    /// Children: none.
    Spacer { min_length: Option<f32> },
    /// `fill: None` uses the foreground color. Children: none.
    Shape {
        shape: ShapeKind,
        fill: Option<ColorValue>,
    },
    /// Children: none.
    Color(ColorValue),
    /// The action is never run, so only the label is kept. Children:
    /// `[label]`.
    Button,
    /// Children: none.
    Divider,
    /// Children: see [`Modifier`].
    Modified(Modifier),
    /// Unsupported input, drawn as a visible dashed box. Children: none.
    Placeholder { name: String },
    /// `ViewThatFits(in:)`: the first child whose ideal size fits the proposal
    /// on the checked axes, else the last. Only that child is placed.
    /// Children: the alternatives, in order.
    ViewThatFits { horizontal: bool, vertical: bool },
    /// `ScrollView(axes)`. The content is proposed its ideal size on the scroll
    /// axes. The scroll offset is not part of the scene: it lives in a
    /// `compose::Compositor`, which matches regions by node id. `indicators` is
    /// the `showsIndicators` argument; `key_hash` is a hash of the view's
    /// identity path (front-end supplied) for matching the region after a
    /// restart. Children: `[content]`.
    Scroll {
        horizontal: bool,
        vertical: bool,
        indicators: bool,
        key_hash: u64,
    },
    /// `LazyVStack` or `LazyHStack`: a stack that lays out at most
    /// [`MAX_LAZY_CHILDREN`] children. Children: the views, in order.
    LazyStack {
        axis: Axis,
        spacing: Option<f32>,
        alignment: Alignment,
    },
    /// `LazyVGrid` (`axis` vertical: the tracks are columns) or `LazyHGrid`
    /// (the tracks are rows). `spacing` separates the rows of a vertical grid,
    /// the columns of a horizontal one. Children: the views, in order.
    Grid {
        axis: Axis,
        tracks: Vec<GridTrack>,
        spacing: Option<f32>,
        alignment: Alignment,
    },
    /// A page of a `NavigationStack`: the engine draws the navigation bar
    /// (inline title, or a large title under the bar) and places the content
    /// below it. `leading` and `trailing` say whether bar item views follow
    /// the content in the children. Children: `[content, leading?, trailing?]`.
    NavPage {
        title: Option<String>,
        large: bool,
        leading: bool,
        trailing: bool,
    },
    /// The back button's chevron and label. It is drawn in the tint color; wrap
    /// it in a [`Kind::Button`] to make it tappable. Children: none.
    NavBack { label: Option<String> },
    /// `TabView`: the shown tab's content above a tab bar. Children:
    /// `[content, tab button 0, tab button 1, ...]` (buttons wrapping
    /// [`Kind::TabItem`]); `selected` is the index of the tab shown.
    TabView { selected: u32 },
    /// One entry of the tab bar. `icon` is an SF Symbol name (drawn with the
    /// stand-in icon set). Wrap it in a [`Kind::Button`]. Children: none.
    TabItem {
        title: String,
        icon: Option<String>,
        selected: bool,
    },
    /// A presentation (`sheet`, `fullScreenCover`, `alert`,
    /// `confirmationDialog`) over the whole screen. Taps never reach `base`
    /// while the modal is shown. `detent` is a sheet's height as a fraction
    /// of the screen (0 = the full height). With `dismiss`, a tap outside the
    /// presented view hits the modal node itself. Children: `[base,
    /// presented]`.
    Modal {
        style: ModalStyle,
        detent: f32,
        dismiss: bool,
    },
    /// The body of an alert or confirmation dialog: the engine draws the card,
    /// the separators and the button rows. Children: `[title?, message?,
    /// buttons...]`; the last button is the cancel button of an action sheet
    /// when `cancel_last` is set.
    Dialog {
        action_sheet: bool,
        title: bool,
        message: bool,
        cancel_last: bool,
    },
    /// `GeometryReader`: takes the whole proposal and proposes it to every
    /// child, which sit at its top leading corner (they overlap). What the
    /// children draw depends on the size, so the front-end rebuilds them from
    /// the proxy values the engine reports after layout (see
    /// [`crate::geometry`]). Children: the views.
    GeometryReader,
    /// A view with a front-end `Layout`: the front-end measures and places
    /// the children through callbacks (see `layout::LayoutCallbacks`). `name`
    /// is the type of the layout, for diagnostics. `epoch` is changed by the
    /// front-end whenever the layout value changed (the engine cannot compare
    /// it), so a change shows up as a changed node. Children: the subviews,
    /// in order.
    CustomLayout { name: String, epoch: u64 },
    /// `Image(systemName:)`: a stand-in icon (see `icons`), a square as large
    /// as the font plus a little air, drawn in the foreground color. A name
    /// without a stand-in is drawn as a labelled placeholder and reported.
    /// `mode` is the `.symbolRenderingMode` ([`symbol_mode`]); `resizable`
    /// makes the symbol take the (square) space it is offered. Children: none.
    Symbol {
        name: String,
        mode: u8,
        resizable: bool,
    },
    /// The switch of a `Toggle`, 51 x 31 points. Green when on unless a tint
    /// was set. Children: none.
    Switch { on: bool },
    /// A `Slider`, as wide as it is offered and 28 points tall. `fraction` is
    /// the position of the knob, 0 to 1. Children: none.
    Slider { fraction: f32 },
    /// A `ProgressView`: linear for `Some(fraction)` (0 to 1), a spinner (one
    /// static frame) for `None`. Children: none.
    Progress { fraction: Option<f32> },
    /// The pill of a `Stepper` with its minus and plus glyphs, 94 x 32 points.
    /// Children: none.
    Stepper,
    /// One section of a `List` or `Form`: the engine draws the header and
    /// footer text slots, the card (or full-width rows), and a hairline between
    /// the rows. `style` is a [`list_style`]. A child that is a button takes
    /// its whole row as its tap target. Children: `[header?, footer?, rows...]`.
    ListSection {
        style: u8,
        header: bool,
        footer: bool,
        dark: bool,
    },
    /// A segmented control (`Picker` with `.segmented`): the track and the
    /// thumb under segment `selected`; the segments are equally wide. Children:
    /// one button per segment, wrapping its label.
    Segmented { selected: u32, dark: bool },
    /// A popup menu (a menu-style `Picker` or a `Menu`) over the whole screen,
    /// anchored to the node `anchor` (a node of `base`). The card is placed
    /// under the anchor, or above it when there is no room; a tap outside it
    /// hits the node itself (to close the menu). Children: `[base, items...]`,
    /// the items being buttons.
    MenuPopup { anchor: NodeId, dark: bool },
    /// A `TextField`, `SecureField` or `TextEditor`: the text (or the
    /// placeholder while it is empty), and the caret when `focused`. `caret`
    /// is the caret position in characters. `bordered` draws the
    /// `.roundedBorder` look. Children: none; wrap it in a button to take taps.
    TextInput {
        text: String,
        placeholder: String,
        caret: u32,
        focused: bool,
        secure: bool,
        multiline: bool,
        bordered: bool,
    },
    /// The on-screen keyboard stand-in (an approximation, not Apple's): the
    /// content above, shrunk by the keyboard's height, and the keyboard
    /// drawn at the bottom of the screen. Children: `[content, keys...]`;
    /// the keys are buttons wrapping [`Kind::KeyCap`], in this order: three
    /// rows of 10, 9 and 7 character keys, shift, delete, then the mode key,
    /// space and return ([`KEYBOARD_KEYS`] in all).
    Keyboard { dark: bool },
    /// One key of the keyboard: a character, or a special key
    /// ([`key_special`]). `active` marks shift while it is on. Wrap it in a
    /// button. Children: none.
    KeyCap {
        label: String,
        special: u8,
        active: bool,
        dark: bool,
    },
}

/// Values of `Kind::ListSection::style`.
pub mod list_style {
    /// `.plain`: full-width white rows.
    pub const PLAIN: u8 = 0;
    /// `.insetGrouped` (the default of `List` and `Form`): rounded cards.
    pub const INSET_GROUPED: u8 = 1;
    /// `.grouped`: full-width cards on the gray page.
    pub const GROUPED: u8 = 2;
}

/// Values of `Kind::KeyCap::special`.
pub mod key_special {
    pub const CHARACTER: u8 = 0;
    pub const SHIFT: u8 = 1;
    pub const DELETE: u8 = 2;
    pub const MODE: u8 = 3;
    pub const SPACE: u8 = 4;
    pub const RETURN: u8 = 5;
}

/// How many keys a `Kind::Keyboard` has as children after its content.
pub const KEYBOARD_KEYS: usize = 31;

/// Values of `Kind::Symbol::mode`.
pub mod symbol_mode {
    pub const MONOCHROME: u8 = 0;
    pub const HIERARCHICAL: u8 = 1;
    pub const PALETTE: u8 = 2;
    pub const MULTICOLOR: u8 = 3;
}

/// A lazy container lays out this many children at most (v1 is eager).
pub const MAX_LAZY_CHILDREN: usize = 2000;

/// Ids with this bit set belong to the engine (the "truncated" row of a lazy
/// container, see [`Scene::node`]); front-ends cannot create them.
pub const ENGINE_ID_BIT: NodeId = 1 << 63;

impl Kind {
    /// The number of children the kind requires, or `None` if any number is
    /// allowed.
    pub fn child_count(&self) -> Option<usize> {
        match self {
            Kind::Stack { .. }
            | Kind::ZStack { .. }
            | Kind::ViewThatFits { .. }
            | Kind::LazyStack { .. }
            | Kind::Grid { .. }
            | Kind::GeometryReader
            | Kind::CustomLayout { .. } => None,
            Kind::Button | Kind::Scroll { .. } => Some(1),
            Kind::NavPage {
                leading, trailing, ..
            } => Some(1 + usize::from(*leading) + usize::from(*trailing)),
            Kind::Modal { .. } => Some(2),
            Kind::TabView { .. }
            | Kind::Dialog { .. }
            | Kind::ListSection { .. }
            | Kind::Segmented { .. }
            | Kind::MenuPopup { .. }
            | Kind::Keyboard { .. } => None,
            Kind::NavBack { .. } | Kind::TabItem { .. } | Kind::KeyCap { .. } => Some(0),
            Kind::Modified(Modifier::Background { .. } | Modifier::Overlay { .. }) => Some(2),
            Kind::Modified(_) => Some(1),
            Kind::Text { .. }
            | Kind::Spacer { .. }
            | Kind::Shape { .. }
            | Kind::Color(_)
            | Kind::Divider
            | Kind::Placeholder { .. }
            | Kind::Symbol { .. }
            | Kind::Switch { .. }
            | Kind::Slider { .. }
            | Kind::Progress { .. }
            | Kind::TextInput { .. }
            | Kind::Stepper => Some(0),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SceneNode {
    pub id: NodeId,
    pub kind: Kind,
    pub children: Vec<NodeId>,
    pub span: Span,
    /// The name of the view struct that produced the node, if known.
    pub view_name: Option<String>,
}

/// One change to the scene.
#[derive(Debug, Clone, PartialEq)]
pub enum Op {
    /// Adds a node. Its children may be created later in the same transaction.
    Create(SceneNode),
    /// Replaces the kind, span and view name of a node; its children stay.
    SetProps {
        id: NodeId,
        kind: Kind,
        span: Span,
        view_name: Option<String>,
    },
    /// Replaces the children of a node.
    SetChildren { id: NodeId, children: Vec<NodeId> },
    /// Deletes one node (not its descendants). Nothing may reference it once
    /// the transaction is complete.
    Remove(NodeId),
    /// Makes a node the root.
    SetRoot(NodeId),
    /// The changes of this transaction animate with `spec`: for `id` and all
    /// the nodes below it (the innermost `Animate` wins). It does not change
    /// the scene; the engine's animator reads it (`Scene::animations`).
    Animate { id: NodeId, spec: AnimSpec },
}

/// Operations applied together or not at all.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Transaction {
    pub ops: Vec<Op>,
}

/// Why a transaction was rejected. The scene is unchanged.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SceneError {
    #[error("node id 0 and ids with the top bit set are reserved")]
    ReservedId,
    #[error("unknown node {0}")]
    UnknownNode(NodeId),
    #[error("node {0} already exists")]
    DuplicateNode(NodeId),
    #[error("node {id} needs {expected} children, found {found}")]
    BadChildCount {
        id: NodeId,
        expected: usize,
        found: usize,
    },
    #[error("node {parent} refers to missing node {child}")]
    DanglingChild { parent: NodeId, child: NodeId },
    #[error("node {child} has more than one parent")]
    MultipleParents { child: NodeId },
    #[error("node {0} is its own ancestor")]
    Cycle(NodeId),
}

#[derive(Debug, Clone, Default)]
pub struct Scene {
    nodes: HashMap<NodeId, SceneNode>,
    root: Option<NodeId>,
    version: u64,
    /// Nodes the engine makes from the tree (the "more items" row of a lazy
    /// container), by id with [`ENGINE_ID_BIT`].
    derived: HashMap<NodeId, SceneNode>,
    /// The `Animate` operations of the last commit.
    animations: Vec<(NodeId, AnimSpec)>,
}

impl Scene {
    pub fn new() -> Self {
        Self::default()
    }

    /// A committed node, or an engine-made one (see [`ENGINE_ID_BIT`]).
    pub fn node(&self, id: NodeId) -> Option<&SceneNode> {
        self.nodes.get(&id).or_else(|| self.derived.get(&id))
    }

    pub fn root(&self) -> Option<NodeId> {
        self.root
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// What the last commit asked to animate: the node and how. Empty when the
    /// last commit had no `Op::Animate`.
    pub fn animations(&self) -> &[(NodeId, AnimSpec)] {
        &self.animations
    }

    /// Counts successful commits.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// Applies `tx` if the resulting scene is valid: every id known, no
    /// duplicate ids, every node has the child count its kind requires, every
    /// child exists and has one parent, there are no cycles, and the root
    /// exists. On error the scene is unchanged.
    pub fn commit(&mut self, tx: Transaction) -> Result<(), SceneError> {
        let mut nodes = self.nodes.clone();
        let mut root = self.root;
        let mut animations = Vec::new();
        for op in tx.ops {
            match op {
                Op::Animate { id, spec } => animations.push((id, spec)),
                Op::Create(node) => {
                    if node.id == 0 || node.id & ENGINE_ID_BIT != 0 {
                        return Err(SceneError::ReservedId);
                    }
                    if nodes.contains_key(&node.id) {
                        return Err(SceneError::DuplicateNode(node.id));
                    }
                    nodes.insert(node.id, node);
                }
                Op::SetProps {
                    id,
                    kind,
                    span,
                    view_name,
                } => {
                    let node = nodes.get_mut(&id).ok_or(SceneError::UnknownNode(id))?;
                    node.kind = kind;
                    node.span = span;
                    node.view_name = view_name;
                }
                Op::SetChildren { id, children } => {
                    let node = nodes.get_mut(&id).ok_or(SceneError::UnknownNode(id))?;
                    node.children = children;
                }
                Op::Remove(id) => {
                    nodes.remove(&id).ok_or(SceneError::UnknownNode(id))?;
                }
                Op::SetRoot(id) => {
                    if id == 0 {
                        return Err(SceneError::ReservedId);
                    }
                    if !nodes.contains_key(&id) {
                        return Err(SceneError::UnknownNode(id));
                    }
                    root = Some(id);
                }
            }
        }
        if let Some(id) = root {
            if !nodes.contains_key(&id) {
                return Err(SceneError::UnknownNode(id));
            }
        }
        validate(&nodes)?;
        if let Some(&(id, _)) = animations.iter().find(|(id, _)| !nodes.contains_key(id)) {
            return Err(SceneError::UnknownNode(id));
        }
        self.nodes = nodes;
        self.animations = animations;
        self.root = root;
        self.version += 1;
        self.refresh_derived();
        Ok(())
    }
}

fn validate(nodes: &HashMap<NodeId, SceneNode>) -> Result<(), SceneError> {
    let mut parents: HashMap<NodeId, NodeId> = HashMap::new();
    for node in nodes.values() {
        if let Some(expected) = node.kind.child_count() {
            if node.children.len() != expected {
                return Err(SceneError::BadChildCount {
                    id: node.id,
                    expected,
                    found: node.children.len(),
                });
            }
        }
        for &child in &node.children {
            if child == 0 {
                return Err(SceneError::ReservedId);
            }
            if !nodes.contains_key(&child) {
                return Err(SceneError::DanglingChild {
                    parent: node.id,
                    child,
                });
            }
            if parents.insert(child, node.id).is_some() {
                return Err(SceneError::MultipleParents { child });
            }
        }
    }
    // Every node has at most one parent, so a cycle shows when walking up.
    let mut finished: HashSet<NodeId> = HashSet::new();
    for &start in nodes.keys() {
        let mut path: HashSet<NodeId> = HashSet::new();
        let mut current = start;
        while !finished.contains(&current) {
            if !path.insert(current) {
                return Err(SceneError::Cycle(current));
            }
            match parents.get(&current) {
                Some(&parent) => current = parent,
                None => break,
            }
        }
        finished.extend(path);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPAN: Span = Span { line: 1, col: 1 };

    fn node(id: NodeId, kind: Kind, children: &[NodeId]) -> SceneNode {
        SceneNode {
            id,
            kind,
            children: children.to_vec(),
            span: SPAN,
            view_name: None,
        }
    }

    fn text(id: NodeId) -> SceneNode {
        node(
            id,
            Kind::Text {
                content: format!("t{id}"),
            },
            &[],
        )
    }

    fn stack(id: NodeId, children: &[NodeId]) -> SceneNode {
        let kind = Kind::Stack {
            axis: Axis::Vertical,
            spacing: None,
            alignment: Alignment::CENTER,
        };
        node(id, kind, children)
    }

    fn tx(ops: Vec<Op>) -> Transaction {
        Transaction { ops }
    }

    /// Root stack 1 with the texts 2 and 3.
    fn live() -> Scene {
        let mut scene = Scene::new();
        scene
            .commit(tx(vec![
                Op::Create(stack(1, &[2, 3])),
                Op::Create(text(2)),
                Op::Create(text(3)),
                Op::SetRoot(1),
            ]))
            .unwrap();
        scene
    }

    #[test]
    fn commit_builds_a_scene_and_bumps_the_version() {
        let mut scene = Scene::new();
        assert_eq!((scene.version(), scene.root(), scene.len()), (0, None, 0));
        assert!(scene.is_empty());
        scene = live();
        assert_eq!(
            (scene.version(), scene.root(), scene.len()),
            (1, Some(1), 3)
        );
        assert_eq!(scene.node(1).unwrap().children, [2, 3]);
        scene.commit(tx(vec![])).unwrap();
        assert_eq!(scene.version(), 2);
    }

    #[test]
    fn set_props_keeps_the_children() {
        let mut scene = live();
        let kind = Kind::ZStack {
            alignment: Alignment::CENTER,
        };
        let span = Span { line: 4, col: 2 };
        scene
            .commit(tx(vec![Op::SetProps {
                id: 1,
                kind: kind.clone(),
                span,
                view_name: Some("V".into()),
            }]))
            .unwrap();
        let node = scene.node(1).unwrap();
        assert_eq!(node.kind, kind);
        assert_eq!(node.span, span);
        assert_eq!(node.view_name.as_deref(), Some("V"));
        assert_eq!(node.children, [2, 3]);
    }

    #[test]
    fn set_children_reorders_and_replaces() {
        let mut scene = live();
        scene
            .commit(tx(vec![Op::SetChildren {
                id: 1,
                children: vec![3, 2],
            }]))
            .unwrap();
        assert_eq!(scene.node(1).unwrap().children, [3, 2]);
        scene
            .commit(tx(vec![
                Op::Create(text(4)),
                Op::SetChildren {
                    id: 1,
                    children: vec![4],
                },
                Op::Remove(2),
                Op::Remove(3),
            ]))
            .unwrap();
        assert_eq!(scene.len(), 2);
        assert_eq!(scene.node(1).unwrap().children, [4]);
    }

    #[test]
    fn remove_deletes_an_unreferenced_node() {
        let mut scene = live();
        scene
            .commit(tx(vec![
                Op::SetChildren {
                    id: 1,
                    children: vec![2],
                },
                Op::Remove(3),
            ]))
            .unwrap();
        assert!(scene.node(3).is_none());
        assert_eq!(scene.version(), 2);
    }

    #[test]
    fn rejects_unknown_ids() {
        let mut scene = live();
        let kind = Kind::Divider;
        let ops = [
            Op::SetProps {
                id: 9,
                kind,
                span: SPAN,
                view_name: None,
            },
            Op::SetChildren {
                id: 9,
                children: vec![],
            },
            Op::Remove(9),
            Op::SetRoot(9),
        ];
        for op in ops {
            assert_eq!(scene.commit(tx(vec![op])), Err(SceneError::UnknownNode(9)));
        }
    }

    #[test]
    fn id_zero_is_reserved() {
        let mut scene = live();
        assert_eq!(
            scene.commit(tx(vec![Op::Create(text(0))])),
            Err(SceneError::ReservedId)
        );
        assert_eq!(
            scene.commit(tx(vec![Op::SetRoot(0)])),
            Err(SceneError::ReservedId)
        );
        let children = |children: Vec<NodeId>| Op::SetChildren { id: 1, children };
        assert_eq!(
            scene.commit(tx(vec![children(vec![2, 0])])),
            Err(SceneError::ReservedId)
        );
        assert_eq!(
            scene.commit(tx(vec![Op::Create(stack(4, &[0]))])),
            Err(SceneError::ReservedId)
        );
        assert_eq!(scene.version(), 1);
    }

    #[test]
    fn rejects_duplicate_creates() {
        let mut scene = live();
        assert_eq!(
            scene.commit(tx(vec![Op::Create(text(2))])),
            Err(SceneError::DuplicateNode(2))
        );
        assert_eq!(
            scene.commit(tx(vec![Op::Create(text(7)), Op::Create(text(7))])),
            Err(SceneError::DuplicateNode(7))
        );
    }

    #[test]
    fn rejects_the_wrong_child_count() {
        let mut scene = live();
        let button = node(5, Kind::Button, &[]);
        assert_eq!(
            scene.commit(tx(vec![Op::Create(button)])),
            Err(SceneError::BadChildCount {
                id: 5,
                expected: 1,
                found: 0
            })
        );
        let leaf = node(
            6,
            Kind::Text {
                content: String::new(),
            },
            &[2],
        );
        assert_eq!(
            scene.commit(tx(vec![Op::Create(leaf)])),
            Err(SceneError::BadChildCount {
                id: 6,
                expected: 0,
                found: 1
            })
        );
        let background = Kind::Modified(Modifier::Background {
            alignment: Alignment::CENTER,
            bleeds: false,
        });
        assert_eq!(
            scene.commit(tx(vec![Op::Create(node(7, background, &[2]))])),
            Err(SceneError::BadChildCount {
                id: 7,
                expected: 2,
                found: 1
            })
        );
        // Changing the kind without fixing the children is also rejected.
        assert_eq!(
            scene.commit(tx(vec![Op::SetProps {
                id: 1,
                kind: Kind::Button,
                span: SPAN,
                view_name: None,
            }])),
            Err(SceneError::BadChildCount {
                id: 1,
                expected: 1,
                found: 2
            })
        );
    }

    #[test]
    fn rejects_cycles() {
        let mut scene = live();
        // The reported id depends on hash order, so only the kind is checked.
        let result = scene.commit(tx(vec![
            Op::Create(stack(4, &[5])),
            Op::Create(stack(5, &[4])),
        ]));
        assert!(
            matches!(result, Err(SceneError::Cycle(4 | 5))),
            "{result:?}"
        );
        let result = scene.commit(tx(vec![Op::Create(stack(6, &[6]))]));
        assert_eq!(result, Err(SceneError::Cycle(6)));
        // A cycle through an existing node.
        let result = scene.commit(tx(vec![
            Op::SetChildren {
                id: 2,
                children: vec![1],
            },
            Op::SetProps {
                id: 2,
                kind: Kind::ZStack {
                    alignment: Alignment::CENTER,
                },
                span: SPAN,
                view_name: None,
            },
        ]));
        assert!(matches!(result, Err(SceneError::Cycle(_))), "{result:?}");
        assert_eq!(scene.version(), 1);
    }

    #[test]
    fn removed_nodes_must_not_stay_referenced() {
        let mut scene = live();
        assert_eq!(
            scene.commit(tx(vec![Op::Remove(2)])),
            Err(SceneError::DanglingChild {
                parent: 1,
                child: 2
            })
        );
        assert_eq!(
            scene.commit(tx(vec![Op::Remove(1)])),
            Err(SceneError::UnknownNode(1))
        );
        assert_eq!(
            scene.commit(tx(vec![Op::SetChildren {
                id: 1,
                children: vec![2, 8],
            }])),
            Err(SceneError::DanglingChild {
                parent: 1,
                child: 8
            })
        );
    }

    #[test]
    fn rejects_shared_children() {
        let mut scene = live();
        assert_eq!(
            scene.commit(tx(vec![Op::Create(stack(4, &[2]))])),
            Err(SceneError::MultipleParents { child: 2 })
        );
        assert_eq!(
            scene.commit(tx(vec![Op::SetChildren {
                id: 1,
                children: vec![2, 2],
            }])),
            Err(SceneError::MultipleParents { child: 2 })
        );
    }

    #[test]
    fn a_failed_commit_changes_nothing() {
        let mut scene = live();
        let before = scene.clone();
        let result = scene.commit(tx(vec![
            Op::Create(text(10)),
            Op::SetChildren {
                id: 1,
                children: vec![10],
            },
            Op::Remove(2),
            Op::Create(text(3)),
        ]));
        assert_eq!(result, Err(SceneError::DuplicateNode(3)));
        assert_eq!(scene.version(), before.version());
        assert_eq!(scene.root(), before.root());
        assert_eq!(scene.len(), 3);
        for id in [1, 2, 3] {
            assert_eq!(scene.node(id), before.node(id));
        }
        assert!(scene.node(10).is_none());
        // A failure found only after every op was applied rolls back too.
        let result = scene.commit(tx(vec![Op::Create(text(10)), Op::Remove(2)]));
        assert!(result.is_err());
        assert!(scene.node(10).is_none());
        assert!(scene.node(2).is_some());
        assert_eq!(scene.version(), 1);
    }

    #[test]
    fn nested_trees_lower_in_pre_order() {
        use nested::{Decoration, Modifier as M, Node, NodeKind};
        let leaf = |content: &str| Node {
            kind: NodeKind::Text {
                content: content.into(),
            },
            span: SPAN,
        };
        let tree = Node {
            kind: NodeKind::Modified {
                modifier: M::Background(Decoration {
                    view: Box::new(leaf("deco")),
                    alignment: Alignment::CENTER,
                    bleeds: false,
                }),
                child: Box::new(Node {
                    kind: NodeKind::Stack {
                        axis: Axis::Vertical,
                        spacing: None,
                        alignment: Alignment::CENTER,
                        children: vec![leaf("a"), leaf("b")],
                    },
                    span: SPAN,
                }),
            },
            span: SPAN,
        };
        let scene = tree.to_scene().unwrap();
        assert_eq!(scene.root(), Some(1));
        assert_eq!(scene.len(), 5);
        assert_eq!(scene.node(1).unwrap().children, [2, 5]);
        assert_eq!(scene.node(2).unwrap().children, [3, 4]);
    }
}
