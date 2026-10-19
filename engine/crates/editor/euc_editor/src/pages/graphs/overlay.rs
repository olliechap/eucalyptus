//! The diff overlay: what changed between two states of a graph, drawn over the newer one.
//! Added nodes and links are green, changed nodes amber, moved nodes faint, and removed nodes
//! and links are drawn as red ghosts where they were, so removals need no tint of their own.

use std::collections::BTreeMap;

use egui::{Align2, Color32, Pos2, Shape, Stroke};
use euc_editor_graph::geometry::{node_shape, value_text, Rect2};
use euc_editor_graph::{Graph, Link, NodeId, PinDir};
use euc_reflect::PatchOp;

use crate::theme::{self, size, Palette};

/// How a node or link changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tint {
    Added,
    Changed,
    /// Only its position changed.
    Moved,
}

/// A removed node, drawn where it was.
#[derive(Clone, Debug)]
pub struct Ghost {
    pub rect: Rect2,
    pub title: String,
    pub graph: String,
}

/// A removed link, drawn between where its ends were.
#[derive(Clone, Debug)]
pub struct GhostLink {
    pub from: [f32; 2],
    pub to: [f32; 2],
    pub graph: String,
}

/// What changed from one graph to another, ready to draw over the newer one.
#[derive(Clone, Debug, Default)]
pub struct Overlay {
    pub nodes: BTreeMap<NodeId, Tint>,
    pub links: Vec<(Link, Tint)>,
    pub ghosts: Vec<Ghost>,
    pub ghost_links: Vec<GhostLink>,
    /// Each changed node's field changes, one line each: `params/alpha: 0.3 → 0.6`.
    pub changes: BTreeMap<NodeId, Vec<String>>,
}

impl Overlay {
    /// Compares `before` and `after` by node id and link ends ([`euc_editor_graph::diff`]).
    pub fn between(before: &Graph, after: &Graph) -> Self {
        let d = euc_editor_graph::diff(&before.doc, &after.doc);
        let mut overlay = Overlay::default();
        for node in &d.added {
            overlay.nodes.insert(node.id, Tint::Added);
        }
        for moved in &d.moved {
            overlay.nodes.insert(moved.id, Tint::Moved);
        }
        for change in &d.changed {
            overlay.nodes.insert(change.id, Tint::Changed);
            let old = before.doc.node(change.id).map(|n| n.to_value());
            let lines = change
                .patch
                .ops
                .iter()
                .map(|op| {
                    let path = op.path().to_string();
                    let was = old
                        .as_ref()
                        .and_then(|v| op.path().get(v))
                        .map_or("nothing".into(), shown);
                    match op {
                        PatchOp::Set { value, .. } | PatchOp::Replace { value, .. } => {
                            format!("{}: {was} → {}", &path[1..], shown(value))
                        }
                        PatchOp::Insert { value, .. } => {
                            format!("{}: added {}", &path[1..], shown(value))
                        }
                        PatchOp::Remove { index, .. } => {
                            format!("{}: removed item {index}", &path[1..])
                        }
                    }
                })
                .collect();
            overlay.changes.insert(change.id, lines);
        }
        for node in &d.removed {
            overlay.ghosts.push(Ghost {
                rect: node_shape(before, node).rect,
                title: before.title(node),
                graph: node.graph.clone(),
            });
        }
        for link in &d.links_added {
            overlay.links.push((link.link(), Tint::Added));
        }
        for change in &d.links_changed {
            overlay.links.push((change.link.clone(), Tint::Changed));
        }
        for link in &d.links_removed {
            let (Some(a), Some(b)) = (before.doc.node(link.from), before.doc.node(link.to)) else {
                continue;
            };
            let (sa, sb) = (node_shape(before, a), node_shape(before, b));
            let from = sa
                .pin(PinDir::Out, &link.from_pin)
                .unwrap_or(sa.rect.center());
            let to = sb.pin(PinDir::In, &link.to_pin).unwrap_or(sb.rect.center());
            overlay.ghost_links.push(GhostLink {
                from,
                to,
                graph: a.graph.clone(),
            });
        }
        overlay
    }

    pub fn tint(&self, id: NodeId) -> Option<Tint> {
        self.nodes.get(&id).copied()
    }

    pub fn link_tint(&self, link: &Link) -> Option<Tint> {
        self.links
            .iter()
            .find(|(known, _)| known == link)
            .map(|(_, tint)| *tint)
    }

    /// Added, removed and changed counts, nodes and links together; moves are not counted.
    pub fn counts(&self) -> (usize, usize, usize) {
        let count = |tint: Tint| {
            self.nodes.values().filter(|t| **t == tint).count()
                + self.links.iter().filter(|(_, t)| *t == tint).count()
        };
        (
            count(Tint::Added),
            self.ghosts.len() + self.ghost_links.len(),
            count(Tint::Changed),
        )
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
            && self.links.is_empty()
            && self.ghosts.is_empty()
            && self.ghost_links.is_empty()
    }
}

/// A value for a change line; empty text reads as `empty`.
fn shown(value: &euc_reflect::Value) -> String {
    let text = value_text(value);
    if text.is_empty() {
        "empty".into()
    } else {
        text
    }
}

/// The fill behind a changed node or wire.
pub fn tint_colour(tint: Tint, p: &Palette) -> Color32 {
    match tint {
        Tint::Added => p.added.gamma_multiply(2.5),
        Tint::Changed => p.review.gamma_multiply(0.35),
        Tint::Moved => p.hover,
    }
}

/// Draws removed nodes and links of `subgraph` as dashed red outlines.
pub fn draw_ghosts(
    painter: &egui::Painter,
    to_screen: &dyn Fn([f32; 2]) -> Pos2,
    overlay: &Overlay,
    subgraph: &str,
    p: &Palette,
) {
    let stroke = Stroke::new(1.5, p.danger);
    for link in overlay.ghost_links.iter().filter(|l| l.graph == subgraph) {
        painter.add(Shape::dashed_line(
            &[to_screen(link.from), to_screen(link.to)],
            stroke,
            6.0,
            4.0,
        ));
    }
    for ghost in overlay.ghosts.iter().filter(|g| g.graph == subgraph) {
        let r = &ghost.rect;
        let corners = [
            to_screen([r.x, r.y]),
            to_screen([r.right(), r.y]),
            to_screen([r.right(), r.bottom()]),
            to_screen([r.x, r.bottom()]),
            to_screen([r.x, r.y]),
        ];
        painter.add(Shape::convex_polygon(
            corners[..4].to_vec(),
            p.removed,
            Stroke::NONE,
        ));
        painter.add(Shape::dashed_line(&corners, stroke, 6.0, 4.0));
        painter.text(
            corners[0] + egui::vec2(8.0, 8.0),
            Align2::LEFT_TOP,
            format!("{} (removed)", ghost.title),
            theme::body(size::SMALL),
            p.danger,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use euc_editor_graph::{DocLink, DocNode, GraphDoc, GraphDomain};
    use euc_reflect::Value;

    fn graph(doc: GraphDoc) -> Graph {
        Graph::from_value("a.mtestgraph", &doc.to_value()).unwrap()
    }

    #[test]
    fn the_overlay_finds_added_removed_changed_and_moved_nodes() {
        let mut before = GraphDoc::new(GraphDomain::TestMath);
        before.nodes = vec![
            DocNode::new(NodeId(1), "math.constant", [0.0, 0.0]),
            DocNode::new(NodeId(2), "math.constant", [0.0, 100.0]),
            DocNode::new(NodeId(3), "math.output", [300.0, 0.0]),
            DocNode::new(NodeId(4), "math.constant", [0.0, 200.0]),
        ];
        before.links = vec![DocLink::new(NodeId(1), "value", NodeId(3), "result")];
        let mut after = before.clone();
        after.nodes.retain(|n| n.id != NodeId(4));
        after.nodes[0].pos = [10.0, 0.0];
        after.nodes[1].comment = "two".into();
        after
            .nodes
            .push(DocNode::new(NodeId(5), "math.add", [150.0, 0.0]).with_params(Value::Unit));
        after.links = vec![DocLink::new(NodeId(2), "value", NodeId(3), "result")];
        let overlay = Overlay::between(&graph(before), &graph(after));
        assert_eq!(overlay.tint(NodeId(1)), Some(Tint::Moved));
        assert_eq!(overlay.tint(NodeId(2)), Some(Tint::Changed));
        assert_eq!(overlay.tint(NodeId(3)), None);
        assert_eq!(overlay.tint(NodeId(5)), Some(Tint::Added));
        assert_eq!(overlay.ghosts.len(), 1);
        assert_eq!(overlay.ghost_links.len(), 1);
        assert_eq!(
            overlay.link_tint(&Link::new(NodeId(2), "value", NodeId(3), "result")),
            Some(Tint::Added)
        );
        assert_eq!(overlay.counts(), (2, 2, 1));
        assert_eq!(
            overlay.changes[&NodeId(2)],
            vec!["comment: empty → two".to_string()]
        );
    }
}
