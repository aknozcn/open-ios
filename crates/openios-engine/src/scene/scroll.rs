//! Nodes the engine derives from the tree itself.
//!
//! The scroll offset is deliberately not here: it is not part of the scene.
//! See `compose::Compositor`.

use std::collections::HashMap;

use super::{Kind, NodeId, Scene, SceneNode, Span, ENGINE_ID_BIT, MAX_LAZY_CHILDREN};

/// The id of the engine's "more items" row of the lazy container `id`.
pub fn truncated_row_id(id: NodeId) -> NodeId {
    id | ENGINE_ID_BIT
}

impl Scene {
    /// Rebuilds the derived nodes. Called after every successful commit.
    pub(super) fn refresh_derived(&mut self) {
        let nodes = &self.nodes;
        let mut derived = HashMap::new();
        for node in nodes.values() {
            let lazy = matches!(node.kind, Kind::LazyStack { .. } | Kind::Grid { .. });
            if lazy && node.children.len() > MAX_LAZY_CHILDREN {
                let hidden = node.children.len() - MAX_LAZY_CHILDREN;
                let id = truncated_row_id(node.id);
                derived.insert(
                    id,
                    SceneNode {
                        id,
                        kind: Kind::Placeholder {
                            name: format!("{hidden} more items not shown"),
                        },
                        children: Vec::new(),
                        span: Span {
                            line: node.span.line,
                            col: node.span.col,
                        },
                        view_name: None,
                    },
                );
            }
        }
        self.derived = derived;
    }
}
