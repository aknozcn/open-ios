//! `GeometryReader` rounds (P6d, rule R21).
//!
//! What a `GeometryReader` draws depends on its own size, which only layout
//! knows. So the front-end builds the reader's content for a proxy value, the
//! engine lays out, and a [`Tracker`] reports the readers whose proxy differs
//! from the one their content was built for. The front-end rebuilds those
//! subtrees (a normal transaction), the engine lays out again, and so on until
//! nothing changes. G1 measured two rounds for the usual case; the cap is
//! [`MAX_ROUNDS`], after which a diagnostic is the result, never a loop.
//!
//! The tracker only reads layouts. It never touches the scene, and it is not
//! called during a layout pass.

use std::collections::HashMap;
use std::hash::Hash;

use crate::device::DeviceInfo;
use crate::diag::{self, Diagnostics};
use crate::layout::LayoutNode;
use crate::scene::{Insets, NodeId, Span};

/// Most rebuild rounds one front-end update may need.
pub const MAX_ROUNDS: u32 = 8;

/// Two proxy values closer than this (points) are the same.
const SAME: f32 = 1e-3;

/// What a `GeometryProxy` reports, in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Proxy {
    /// `proxy.size`: the frame of the reader.
    pub size: (f32, f32),
    /// The top leading corner of the frame in screen space
    /// (`proxy.frame(in: .global).origin`). Measured with every scroll view
    /// at offset zero, as layout leaves them.
    pub origin: (f32, f32),
    /// `proxy.safeAreaInsets`: how far the device's safe area reaches into
    /// the frame on each edge. A reader that lies inside the safe area has
    /// none; one that ignores the safe area sees the device's insets.
    pub safe: Insets,
}

impl Proxy {
    /// What a front-end builds the content with before the first report.
    pub const ZERO: Proxy = Proxy {
        size: (0.0, 0.0),
        origin: (0.0, 0.0),
        safe: Insets {
            top: 0.0,
            leading: 0.0,
            bottom: 0.0,
            trailing: 0.0,
        },
    };

    fn same_as(&self, other: &Proxy) -> bool {
        let close = |a: f32, b: f32| (a - b).abs() <= SAME;
        close(self.size.0, other.size.0)
            && close(self.size.1, other.size.1)
            && close(self.origin.0, other.origin.0)
            && close(self.origin.1, other.origin.1)
            && close(self.safe.top, other.safe.top)
            && close(self.safe.leading, other.safe.leading)
            && close(self.safe.bottom, other.safe.bottom)
            && close(self.safe.trailing, other.safe.trailing)
    }
}

/// The proxy of one reader.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Report {
    pub id: NodeId,
    pub line: u32,
    pub proxy: Proxy,
}

/// The proxy of every `GeometryReader` in a layout, in tree order.
pub fn proxies(layout: &LayoutNode, device: &DeviceInfo) -> Vec<Report> {
    let screen = (device.width_pt as f32, device.height_pt as f32);
    let safe_top = device.safe_top as f32;
    let safe_bottom = screen.1 - device.safe_bottom as f32;
    let mut out = Vec::new();
    collect(layout, (screen.0, safe_top, safe_bottom), &mut out);
    out
}

fn collect(node: &LayoutNode, safe: (f32, f32, f32), out: &mut Vec<Report>) {
    if node.kind == "GeometryReader" {
        let f = node.frame;
        let (width, top, bottom) = safe;
        out.push(Report {
            id: node.node,
            line: node.line,
            proxy: Proxy {
                size: (f.w, f.h),
                origin: (f.x, f.y),
                safe: Insets {
                    top: (top - f.y).max(0.0),
                    leading: 0.0_f32.max(-f.x),
                    bottom: (f.y + f.h - bottom).max(0.0),
                    trailing: (f.x + f.w - width).max(0.0),
                },
            },
        });
    }
    for child in &node.children {
        collect(child, safe, out);
    }
}

/// Remembers which proxy each reader's content was built for. Readers are
/// identified by node id, or by anything else the front-end can keep stable
/// across rebuilds (the interpreter rebuilds the whole scene and uses the
/// source position).
#[derive(Debug)]
pub struct Tracker<K = NodeId> {
    seen: HashMap<K, Proxy>,
    rounds: u32,
}

impl<K> Default for Tracker<K> {
    fn default() -> Self {
        Tracker {
            seen: HashMap::new(),
            rounds: 0,
        }
    }
}

impl Tracker<NodeId> {
    pub fn new() -> Self {
        Self::default()
    }

    /// [`Tracker::changed_by`] with the node id as the key.
    pub fn changed(
        &mut self,
        layout: &LayoutNode,
        device: &DeviceInfo,
        diags: &mut Diagnostics,
    ) -> Vec<Report> {
        self.changed_by(layout, device, diags, |report| report.id)
    }
}

impl<K: Hash + Eq + Copy> Tracker<K> {
    /// The readers of `layout` whose proxy differs from the one the front-end
    /// last got (a reader seen for the first time counts as [`Proxy::ZERO`]).
    /// The front-end is expected to rebuild their content from the returned
    /// values and lay out again; they count as delivered.
    ///
    /// Returns nothing when everything is settled, and after
    /// [`MAX_ROUNDS`] rounds in a row that still changed something: then a
    /// diagnostic is added and the latest values are kept as they are.
    pub fn changed_by(
        &mut self,
        layout: &LayoutNode,
        device: &DeviceInfo,
        diags: &mut Diagnostics,
        key: impl Fn(&Report) -> K,
    ) -> Vec<Report> {
        let now = proxies(layout, device);
        let keys: Vec<K> = now.iter().map(&key).collect();
        self.seen.retain(|k, _| keys.contains(k));
        let changed: Vec<Report> = now
            .iter()
            .zip(&keys)
            .filter(|(r, k)| !self.seen.get(k).unwrap_or(&Proxy::ZERO).same_as(&r.proxy))
            .map(|(r, _)| *r)
            .collect();
        if changed.is_empty() {
            self.rounds = 0;
            return changed;
        }
        for r in &changed {
            self.seen.insert(key(r), r.proxy);
        }
        if self.rounds >= MAX_ROUNDS {
            self.rounds = 0;
            let first = changed[0];
            diags.warning(
                diag::GEOMETRY_UNSETTLED,
                Span {
                    line: first.line,
                    col: 1,
                },
                format!(
                    "a GeometryReader did not settle after {MAX_ROUNDS} rounds \
                     (its content changes its own size); showing the last result"
                ),
            );
            return Vec::new();
        }
        self.rounds += 1;
        changed
    }
}
