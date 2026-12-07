//! Animation between committed scene states (docs/design/animation-and-scroll.md,
//! R3).
//!
//! Layout is **not** run again for each frame. A commit lays out the scene once
//! (the end state, L1). The [`Animator`] then keeps, per scene node id, a record
//! `{from, to, timing}` for every animatable property that changed in an
//! animated transaction, and [`Animator::present`] paints
//! `lerp(from, to, curve(t))` onto a copy of L1. Text is not shaped again and
//! `GeometryReader` closures do not run again mid-animation (a known difference
//! from SwiftUI, which lays out with the interpolated values).
//!
//! Time is a number the caller passes in (microseconds); the module never reads a
//! clock, and every value is a closed-form function of the time since the
//! animation started, so a result does not depend on how often it was asked for.
//!
//! What animates: the frame of a node (position and size), the opacity of an
//! `.opacity` group, fill, shape and text colors, the corner radius of a clip or
//! a rounded shape, and the scale and rotation of `.scaleEffect` and
//! `.rotationEffect`. Insertions and removals use the `.transition` of the view
//! (a fade without one): the inserted subtree animates in; a removed one is kept
//! as a ghost at its old frame until its transition is over.

//!
//! # Known differences from SwiftUI
//!
//! - Layout is not run per frame: a node moves and scales between its old and its
//!   new frame, but its neighbours jump to their end positions when the commit
//!   happens, and text keeps its end-state line breaks.
//! - Hit tests and `scrollTo` use the end state (L1), also while it plays, and
//!   they ignore `.scaleEffect` and `.rotationEffect`.
//! - `.scaleEffect` and `.rotationEffect` resample text and shapes through a
//!   transform; chrome (navigation bars, tab bars) only translates with its node.
//! - `.interpolatingSpring` is a closed-form spring started at rest; the initial
//!   velocity is ignored, as is the blend duration of every `Animation`.
//! - `matchedGeometryEffect` is not animated: the Swift runtime reports it
//!   (`unsupported-animation`) and the view jumps.
//! - The interpreter (front-end A) draws the end state and reports `OI3070`.

mod curve;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};

pub use curve::{eval, lerp, Sample, Timing};

use crate::layout::{Chrome, Content, Deco, Effect, LayoutNode, Rect};
use crate::scene::{AnimSpec, Curve, Kind, Modifier, NodeId, Scene, ShapeKind, TransitionEffect};
use crate::style::Color;

/// Lengths closer than this are the same (points).
const SAME: f32 = 0.01;

/// The animatable properties of one placed node.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Props {
    frame: Rect,
    /// A color view's paint rectangle (it can be larger than the frame).
    paint: Option<Rect>,
    /// A scroll view's visible rectangle.
    viewport: Option<Rect>,
    opacity: Option<f32>,
    color: Option<Color>,
    radius: Option<f32>,
    /// Scale x, scale y and degrees of an effect node.
    spin: Option<(f32, f32, f32)>,
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < SAME
}

fn near_rect(a: &Rect, b: &Rect) -> bool {
    near(a.x, b.x) && near(a.y, b.y) && near(a.w, b.w) && near(a.h, b.h)
}

fn near_opt<T>(a: &Option<T>, b: &Option<T>, same: impl Fn(&T, &T) -> bool) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => same(a, b),
        (None, None) => true,
        _ => false,
    }
}

fn radius_of(shape: &ShapeKind) -> Option<f32> {
    match shape {
        ShapeKind::Rectangle => Some(0.0),
        ShapeKind::RoundedRectangle { radius } => Some(*radius),
        ShapeKind::Circle | ShapeKind::Capsule => None,
    }
}

fn with_radius(shape: &mut ShapeKind, radius: f32) {
    if matches!(
        shape,
        ShapeKind::Rectangle | ShapeKind::RoundedRectangle { .. }
    ) {
        *shape = if radius > 0.0 {
            ShapeKind::RoundedRectangle { radius }
        } else {
            ShapeKind::Rectangle
        };
    }
}

fn lerp_rect(a: &Rect, b: &Rect, p: f32) -> Rect {
    Rect {
        x: lerp(a.x, b.x, p),
        y: lerp(a.y, b.y, p),
        w: lerp(a.w, b.w, p).max(0.0),
        h: lerp(a.h, b.h, p).max(0.0),
    }
}

fn lerp_color(a: Color, b: Color, p: f32) -> Color {
    let channel = |a: u8, b: u8| {
        lerp(f32::from(a), f32::from(b), p)
            .round()
            .clamp(0.0, 255.0) as u8
    };
    Color {
        r: channel(a.r, b.r),
        g: channel(a.g, b.g),
        b: channel(a.b, b.b),
        a: channel(a.a, b.a),
    }
}

/// Both values or, where one side has none, the end value.
fn mix<T: Copy>(a: Option<T>, b: Option<T>, f: impl Fn(T, T) -> T) -> Option<T> {
    match (a, b) {
        (Some(a), Some(b)) => Some(f(a, b)),
        (_, b) => b,
    }
}

impl Props {
    fn of(node: &LayoutNode) -> Self {
        let mut props = Props {
            frame: node.frame,
            paint: None,
            viewport: None,
            opacity: None,
            color: None,
            radius: None,
            spin: None,
        };
        match &node.content {
            Content::Fill { color, paint } => {
                props.color = Some(*color);
                props.paint = Some(*paint);
            }
            Content::Shape { shape, color } => {
                props.color = Some(*color);
                props.radius = radius_of(shape);
            }
            Content::Text { color, .. } | Content::Symbol { color, .. } => {
                props.color = Some(*color);
            }
            Content::Clip(shape) => props.radius = radius_of(shape),
            Content::Opacity(opacity) => props.opacity = Some(*opacity),
            Content::Scroll(info) => props.viewport = Some(info.viewport),
            Content::Effect(effect) => props.spin = Some((effect.sx, effect.sy, effect.degrees)),
            _ => {}
        }
        props
    }

    /// True if nothing differs by more than rounding noise.
    fn same(&self, other: &Props) -> bool {
        near_rect(&self.frame, &other.frame)
            && near_opt(&self.paint, &other.paint, near_rect)
            && near_opt(&self.viewport, &other.viewport, near_rect)
            && near_opt(&self.opacity, &other.opacity, |a, b| near(*a, *b))
            && self.color == other.color
            && near_opt(&self.radius, &other.radius, |a, b| near(*a, *b))
            && near_opt(&self.spin, &other.spin, |a, b| {
                near(a.0, b.0) && near(a.1, b.1) && near(a.2, b.2)
            })
    }

    fn lerp(from: &Props, to: &Props, p: f32) -> Props {
        Props {
            frame: lerp_rect(&from.frame, &to.frame, p),
            paint: mix(from.paint, to.paint, |a, b| lerp_rect(&a, &b, p)),
            viewport: mix(from.viewport, to.viewport, |a, b| lerp_rect(&a, &b, p)),
            opacity: mix(from.opacity, to.opacity, |a, b| {
                lerp(a, b, p).clamp(0.0, 1.0)
            }),
            color: mix(from.color, to.color, |a, b| lerp_color(a, b, p)),
            radius: mix(from.radius, to.radius, |a, b| lerp(a, b, p).max(0.0)),
            spin: mix(from.spin, to.spin, |a, b| {
                (lerp(a.0, b.0, p), lerp(a.1, b.1, p), lerp(a.2, b.2, p))
            }),
        }
    }

    /// Writes the values into a placed node of the kind they were read from.
    fn apply(&self, node: &mut LayoutNode) {
        let (dx, dy) = (self.frame.x - node.frame.x, self.frame.y - node.frame.y);
        node.frame = self.frame;
        match &mut node.content {
            Content::Fill { color, paint } => {
                if let Some(c) = self.color {
                    *color = c;
                }
                if let Some(p) = self.paint {
                    *paint = p;
                }
            }
            Content::Shape { shape, color } => {
                if let Some(c) = self.color {
                    *color = c;
                }
                if let Some(r) = self.radius {
                    with_radius(shape, r);
                }
            }
            Content::Text { color, .. } | Content::Symbol { color, .. } => {
                if let Some(c) = self.color {
                    *color = c;
                }
            }
            Content::Clip(shape) => {
                if let Some(r) = self.radius {
                    with_radius(shape, r);
                }
            }
            Content::Opacity(opacity) => {
                if let Some(o) = self.opacity {
                    *opacity = o;
                }
            }
            Content::Scroll(info) => {
                if let Some(v) = self.viewport {
                    info.viewport = v;
                }
            }
            Content::Effect(effect) => {
                if let Some((sx, sy, degrees)) = self.spin {
                    effect.sx = sx;
                    effect.sy = sy;
                    effect.degrees = degrees;
                }
            }
            Content::Chrome(chrome) => shift_decos(chrome, dx, dy),
            _ => {}
        }
    }
}

/// Moves what a chrome node draws itself with the node.
fn shift_decos(chrome: &mut Chrome, dx: f32, dy: f32) {
    if dx == 0.0 && dy == 0.0 {
        return;
    }
    for (_, deco) in &mut chrome.decos {
        match deco {
            Deco::Rect { rect, .. } => {
                rect.x += dx;
                rect.y += dy;
            }
            Deco::Text { origin, .. } | Deco::Icon { origin, .. } => {
                origin.0 += dx;
                origin.1 += dy;
            }
        }
    }
}

/// What one layout pass left, by scene node id.
#[derive(Debug, Clone, Default)]
struct Collected {
    props: HashMap<NodeId, Props>,
    /// The layout parent of a node (the root has none).
    parent: HashMap<NodeId, NodeId>,
    /// The place of a node among its parent's children.
    index: HashMap<NodeId, usize>,
    /// Pre-order.
    order: Vec<NodeId>,
    /// `.transition` of the nodes that carry one.
    transitions: HashMap<NodeId, (TransitionEffect, TransitionEffect)>,
}

impl Collected {
    fn new(root: &LayoutNode, scene: &Scene) -> Self {
        let mut out = Collected::default();
        out.visit(root, None, 0, scene);
        out
    }

    fn visit(&mut self, node: &LayoutNode, parent: Option<NodeId>, at: usize, scene: &Scene) {
        let id = node.node;
        let own = id != 0 && !self.props.contains_key(&id);
        if own {
            self.props.insert(id, Props::of(node));
            self.order.push(id);
            self.index.insert(id, at);
            if let Some(parent) = parent {
                self.parent.insert(id, parent);
            }
            if let Some(Kind::Modified(Modifier::Transition { insertion, removal })) =
                scene.node(id).map(|n| &n.kind)
            {
                self.transitions.insert(id, (*insertion, *removal));
            }
        }
        let below = if own { Some(id) } else { parent };
        for (i, child) in node.children.iter().enumerate() {
            self.visit(child, below, i, scene);
        }
    }
}

/// The animation for every node an `Animate` covers: the innermost wins.
fn timings(scene: &Scene, animations: &[(NodeId, AnimSpec)]) -> HashMap<NodeId, Timing> {
    fn subtree(scene: &Scene, id: NodeId, out: &mut Vec<NodeId>) {
        out.push(id);
        if let Some(node) = scene.node(id) {
            for &child in &node.children {
                subtree(scene, child, out);
            }
        }
    }
    let mut covered: Vec<(Vec<NodeId>, Timing)> = animations
        .iter()
        .map(|(id, spec)| {
            let mut ids = Vec::new();
            subtree(scene, *id, &mut ids);
            (ids, Timing::new(*spec))
        })
        .collect();
    // Larger subtrees first, so that the smaller ones inside them overwrite.
    covered.sort_by_key(|(ids, _)| std::cmp::Reverse(ids.len()));
    let mut map = HashMap::new();
    for (ids, timing) in covered {
        for id in ids {
            map.insert(id, timing);
        }
    }
    map
}

/// A property change in progress.
#[derive(Debug, Clone, Copy)]
struct Record {
    from: Props,
    to: Props,
    timing: Timing,
    /// When it started; `None` until the first tick in a live window.
    t0: Option<u64>,
}

impl Record {
    fn progress(&self, now_us: u64) -> Sample {
        match self.t0 {
            Some(t0) => self.timing.at(now_us.saturating_sub(t0)),
            None => Sample {
                progress: 0.0,
                done: false,
            },
        }
    }

    fn value(&self, now_us: u64) -> Props {
        Props::lerp(&self.from, &self.to, self.progress(now_us).progress)
    }
}

/// A transition in progress on the subtree of `id`.
#[derive(Debug, Clone, Copy)]
struct Fade {
    id: NodeId,
    away: TransitionEffect,
    removing: bool,
    timing: Timing,
    t0: Option<u64>,
}

impl Fade {
    /// 0 when the view is in place, 1 when it is as far away as the transition
    /// takes it.
    fn amount(&self, now_us: u64) -> f32 {
        let p = match self.t0 {
            Some(t0) => self.timing.at(now_us.saturating_sub(t0)).progress,
            None => 0.0,
        };
        if self.removing {
            p
        } else {
            1.0 - p
        }
    }

    fn effect(&self, amount: f32, frame: Rect) -> Effect {
        let a = amount;
        let (mut dx, mut dy) = (self.away.offset_x * a, self.away.offset_y * a);
        match self.away.edge {
            1 => dy -= frame.h * a,
            2 => dx -= frame.w * a,
            3 => dy += frame.h * a,
            4 => dx += frame.w * a,
            _ => {}
        }
        let scale = lerp(1.0, self.away.scale, a).max(0.0);
        Effect {
            dx,
            dy,
            sx: scale,
            sy: scale,
            degrees: 0.0,
            opacity: if self.away.opacity {
                (1.0 - a).clamp(0.0, 1.0)
            } else {
                1.0
            },
            anchor: (0.5, 0.5),
        }
    }
}

/// A removed subtree that is still on screen while its transition runs.
#[derive(Debug, Clone)]
struct Ghost {
    parent: NodeId,
    index: usize,
    tree: LayoutNode,
    /// The nodes of `tree` that carry a transition.
    fades: Vec<NodeId>,
}

/// Runs the animations of a scene (see the module documentation).
#[derive(Debug, Clone, Default)]
pub struct Animator {
    /// The time of the last [`Animator::advance`] or [`Animator::sync_clock`].
    clock_us: u64,
    /// A window drives time: an animation starts at its first tick, and the
    /// frame before it shows the start values. Without a window (headless)
    /// an animation starts at the clock of its commit and nothing shows of
    /// it before the first advance (the screenshot of a script that never
    /// ticks is the end state).
    live: bool,
    /// The headless hold is over: time was advanced since the last commit.
    armed: bool,
    last: Collected,
    records: HashMap<NodeId, Record>,
    fades: Vec<Fade>,
    ghosts: Vec<Ghost>,
    /// What [`Animator::present`] returned last, to cut ghosts from.
    shown: Option<LayoutNode>,
    /// Something was animating at the last advance (the picture has to be
    /// drawn again, also when the last animation just ended).
    dirty: bool,
}

impl Animator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Switches between a driven clock (a window sends ticks) and the headless
    /// one (see the field `live`).
    pub fn set_live(&mut self, live: bool) {
        self.live = live;
    }

    /// Moves the clock on without starting anything: what a commit made now
    /// counts as its start. The clock never goes back.
    pub fn sync_clock(&mut self, now_us: u64) {
        self.clock_us = self.clock_us.max(now_us);
    }

    /// The clock, microseconds.
    pub fn clock(&self) -> u64 {
        self.clock_us
    }

    /// True while something animates (a window should keep sending ticks).
    pub fn has_work(&self) -> bool {
        !self.records.is_empty() || !self.fades.is_empty()
    }

    /// True if the picture should be painted again: something animated at the
    /// last advance. Reading it clears it.
    pub fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    /// Forgets everything in flight (the first frame after a restore, a new
    /// app): the end state shows at once.
    pub fn reset(&mut self) {
        self.records.clear();
        self.fades.clear();
        self.ghosts.clear();
        self.shown = None;
        self.dirty = true;
    }

    fn start(&self) -> Option<u64> {
        if self.live {
            None
        } else {
            Some(self.clock_us)
        }
    }

    /// Takes the new layout `target` (the end state of the commit) and starts
    /// animating whatever the commit asked to animate.
    ///
    /// `animations` are the `Animate` operations since the last call. A node
    /// whose properties changed and is covered by one gets a record from the
    /// value it shows now to its new value; one that changed without being
    /// covered snaps. Nodes that stay as they are keep their records. A node
    /// that appeared (and a removed one) animates its transition.
    pub fn begin(&mut self, target: &LayoutNode, scene: &Scene, animations: &[(NodeId, AnimSpec)]) {
        let new = Collected::new(target, scene);
        let old = std::mem::replace(&mut self.last, new);
        let new = &self.last;
        let covers = timings(scene, animations);
        let now = self.clock_us;
        let start = self.start();
        let mut started = false;
        let animating = |covers: &HashMap<NodeId, Timing>, id: NodeId| {
            covers.get(&id).copied().filter(|t| !t.is_instant())
        };

        // Properties of nodes that were there before.
        for &id in &new.order {
            let (Some(before), Some(now_props)) = (old.props.get(&id), new.props.get(&id)) else {
                continue;
            };
            if before.same(now_props) {
                if self.records.get(&id).is_some_and(|r| !r.to.same(now_props)) {
                    self.records.remove(&id);
                }
                continue;
            }
            match animating(&covers, id) {
                Some(timing) => {
                    let from = self
                        .records
                        .get(&id)
                        .map_or(*before, |record| record.value(now));
                    self.records.insert(
                        id,
                        Record {
                            from,
                            to: *now_props,
                            timing,
                            t0: start,
                        },
                    );
                    started = true;
                }
                None => {
                    self.records.remove(&id);
                }
            }
        }
        self.records.retain(|id, _| new.props.contains_key(id));

        // Transitions in progress on nodes that are gone, or on ghosts whose
        // parent is gone, end.
        self.fades.retain(|fade| {
            new.props.contains_key(&fade.id)
                || self
                    .ghosts
                    .iter()
                    .any(|ghost| ghost.fades.contains(&fade.id))
        });
        self.ghosts
            .retain(|ghost| new.props.contains_key(&ghost.parent));

        if !old.props.is_empty() {
            // Insertions: the topmost new nodes.
            for &id in &new.order {
                let Some(parent) = new.parent.get(&id) else {
                    continue;
                };
                if old.props.contains_key(&id) || !old.props.contains_key(parent) {
                    continue;
                }
                let Some(timing) = animating(&covers, id) else {
                    continue;
                };
                let Some(subtree) = target.find(id) else {
                    continue;
                };
                for (fade, effect) in transition_nodes(subtree, &new.transitions, false) {
                    if !effect.is_identity() {
                        self.fades.push(Fade {
                            id: fade,
                            away: effect,
                            removing: false,
                            timing,
                            t0: start,
                        });
                        started = true;
                    }
                }
            }
            // Removals: the topmost nodes that are gone while their parent stays.
            for &id in &old.order {
                let Some(&parent) = old.parent.get(&id) else {
                    continue;
                };
                if new.props.contains_key(&id) || !new.props.contains_key(&parent) {
                    continue;
                }
                let Some(timing) = animating(&covers, parent) else {
                    continue;
                };
                let Some(tree) = self.shown.as_ref().and_then(|shown| shown.find(id)) else {
                    continue;
                };
                let tree = tree.clone();
                let mut ghost_fades = Vec::new();
                for (fade, effect) in transition_nodes(&tree, &old.transitions, true) {
                    if !effect.is_identity() {
                        self.fades.push(Fade {
                            id: fade,
                            away: effect,
                            removing: true,
                            timing,
                            t0: start,
                        });
                        ghost_fades.push(fade);
                    }
                }
                if !ghost_fades.is_empty() {
                    self.ghosts.push(Ghost {
                        parent,
                        index: old.index.get(&id).copied().unwrap_or(usize::MAX),
                        tree,
                        fades: ghost_fades,
                    });
                    started = true;
                }
            }
        }
        if started && !self.live {
            self.armed = false;
        }
    }

    /// Moves time to `now_us` (never back). Animations that start with the
    /// first tick start now; finished ones end. Returns true while something
    /// still animates.
    pub fn advance(&mut self, now_us: u64) -> bool {
        self.clock_us = self.clock_us.max(now_us);
        let now = self.clock_us;
        self.armed = true;
        if self.has_work() {
            self.dirty = true;
        }
        for record in self.records.values_mut() {
            record.t0.get_or_insert(now);
        }
        for fade in &mut self.fades {
            fade.t0.get_or_insert(now);
        }
        self.records.retain(|_, r| !r.progress(now).done);
        self.fades.retain(|f| {
            let t0 = f.t0.unwrap_or(now);
            !f.timing.at(now.saturating_sub(t0)).done
        });
        let alive: HashSet<NodeId> = self.fades.iter().map(|f| f.id).collect();
        self.ghosts
            .retain(|ghost| ghost.fades.iter().any(|id| alive.contains(id)));
        self.has_work()
    }

    /// The tree to paint: `target` with every animation applied at the clock.
    /// Without animations, and in a headless run before the first advance, it
    /// is the target itself.
    pub fn present(&mut self, target: &LayoutNode) -> LayoutNode {
        let shown = if self.armed || self.live {
            self.build(target)
        } else {
            target.clone()
        };
        self.shown = Some(shown.clone());
        shown
    }

    fn build(&self, node: &LayoutNode) -> LayoutNode {
        let mut out = LayoutNode {
            kind: node.kind,
            frame: node.frame,
            line: node.line,
            node: node.node,
            children: Vec::new(),
            content: node.content.clone(),
        };
        if let Some(record) = self.records.get(&node.node) {
            record.value(self.clock_us).apply(&mut out);
        }
        out.children = node
            .children
            .iter()
            .map(|child| self.build(child))
            .collect();
        for ghost in self.ghosts.iter().filter(|g| g.parent == node.node) {
            let at = ghost.index.min(out.children.len());
            out.children.insert(at, self.build(&ghost.tree));
        }
        let mut result = out;
        for fade in self.fades.iter().filter(|f| f.id == node.node) {
            let effect = fade.effect(fade.amount(self.clock_us), result.frame);
            result = LayoutNode {
                kind: "Transition",
                frame: result.frame,
                line: result.line,
                node: 0,
                children: vec![result],
                content: Content::Effect(effect),
            };
        }
        result
    }
}

/// The nodes of `tree` that carry a `.transition` and are not inside another
/// one, with the effect that applies (`removal` picks the removal half). A tree
/// without any gets its root with the default transition, a fade.
fn transition_nodes(
    tree: &LayoutNode,
    transitions: &HashMap<NodeId, (TransitionEffect, TransitionEffect)>,
    removal: bool,
) -> Vec<(NodeId, TransitionEffect)> {
    fn walk(
        node: &LayoutNode,
        transitions: &HashMap<NodeId, (TransitionEffect, TransitionEffect)>,
        removal: bool,
        out: &mut Vec<(NodeId, TransitionEffect)>,
    ) {
        if let Some((insertion, away)) = transitions.get(&node.node) {
            out.push((node.node, if removal { *away } else { *insertion }));
            return;
        }
        for child in &node.children {
            walk(child, transitions, removal, out);
        }
    }
    let mut found = Vec::new();
    walk(tree, transitions, removal, &mut found);
    if found.is_empty() && tree.node != 0 {
        found.push((tree.node, TransitionEffect::FADE));
    }
    found
}

/// The default animation of `withAnimation` without arguments in the Swift
/// runtime: a critically damped spring with a response of 0.5 s.
pub fn default_spec() -> AnimSpec {
    AnimSpec::new(Curve::Spring {
        response: 0.5,
        damping: 1.0,
    })
}
