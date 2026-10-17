//! Graph diffs by node id and link ends.
//!
//! A [`GraphDiff`] says how one state of a graph became another: nodes added and removed,
//! nodes moved (position only), node changes as reflected field patches, links added, removed
//! and changed, comment boxes, and anything else in the document (subgraphs, the domain's own
//! sections) as one patch. [`diff`] makes one, [`apply`] replays it, and the two agree:
//! `diff(a, &apply(a, &d)?) == d` for every `d` that [`diff`] made from `a`.

use mer_reflect::{patch, Patch, Value};
use serde_json::{json, Value as Json};

use crate::doc::{DocComment, DocLink, DocNode, GraphDoc};
use crate::json::value_to_json;
use crate::types::{GraphError, Link, NodeId};

/// A node that moved, and nothing else about it changed position-wise.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeMove {
    pub id: NodeId,
    pub from: [f32; 2],
    pub to: [f32; 2],
}

/// A node's changes besides its position, as a patch on the node's value.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeChange {
    pub id: NodeId,
    pub patch: Patch,
}

/// A link's parameter changes, such as a transition's duration.
#[derive(Clone, Debug, PartialEq)]
pub struct LinkChange {
    pub link: Link,
    pub patch: Patch,
}

/// How one graph state became another. Every list is sorted (nodes and comments by id, links
/// by their ends), so equal changes give equal diffs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GraphDiff {
    pub added: Vec<DocNode>,
    /// The removed nodes as they were.
    pub removed: Vec<DocNode>,
    pub moved: Vec<NodeMove>,
    pub changed: Vec<NodeChange>,
    pub links_added: Vec<DocLink>,
    pub links_removed: Vec<DocLink>,
    pub links_changed: Vec<LinkChange>,
    pub comments_added: Vec<DocComment>,
    pub comments_removed: Vec<DocComment>,
    /// Comment boxes whose text, place or size changed, as they are now.
    pub comments_changed: Vec<DocComment>,
    /// Everything else: the version, the domain, subgraphs and the domain's own sections.
    pub rest: Patch,
}

fn link_key(link: &DocLink) -> (u64, &str, u64, &str) {
    (link.from.0, &link.from_pin, link.to.0, &link.to_pin)
}

fn same_ends(a: &DocLink, b: &DocLink) -> bool {
    link_key(a) == link_key(b)
}

/// The document without nodes, links and comments.
fn rest_of(doc: &GraphDoc) -> Value {
    let mut rest = doc.clone();
    rest.nodes.clear();
    rest.links.clear();
    rest.comments.clear();
    rest.to_value()
}

/// The changes that turn `a` into `b`.
pub fn diff(a: &GraphDoc, b: &GraphDoc) -> GraphDiff {
    let mut d = GraphDiff::default();
    for new in &b.nodes {
        match a.node(new.id) {
            None => d.added.push(new.clone()),
            Some(old) => {
                if old.pos.map(f32::to_bits) != new.pos.map(f32::to_bits) {
                    d.moved.push(NodeMove {
                        id: new.id,
                        from: old.pos,
                        to: new.pos,
                    });
                }
                let mut placed = old.clone();
                placed.pos = new.pos;
                let patch = Patch::diff(&placed.to_value(), &new.to_value());
                if !patch.is_empty() {
                    d.changed.push(NodeChange { id: new.id, patch });
                }
            }
        }
    }
    d.removed = a
        .nodes
        .iter()
        .filter(|old| b.node(old.id).is_none())
        .cloned()
        .collect();
    for new in &b.links {
        match a.links.iter().find(|old| same_ends(old, new)) {
            None => d.links_added.push(new.clone()),
            Some(old) => {
                let patch = Patch::diff(&old.params, &new.params);
                if !patch.is_empty() {
                    d.links_changed.push(LinkChange {
                        link: new.link(),
                        patch,
                    });
                }
            }
        }
    }
    d.links_removed = a
        .links
        .iter()
        .filter(|old| !b.links.iter().any(|new| same_ends(old, new)))
        .cloned()
        .collect();
    for new in &b.comments {
        match a.comments.iter().find(|old| old.id == new.id) {
            None => d.comments_added.push(new.clone()),
            Some(old) if !patch::same(&old.to_value(), &new.to_value()) => {
                d.comments_changed.push(new.clone())
            }
            Some(_) => {}
        }
    }
    d.comments_removed = a
        .comments
        .iter()
        .filter(|old| !b.comments.iter().any(|new| new.id == old.id))
        .cloned()
        .collect();
    d.rest = Patch::diff(&rest_of(a), &rest_of(b));
    d.sort();
    d
}

/// Replays `d` on `a`. Kept nodes, links and comments stay in `a`'s order; added ones follow in
/// the diff's order. Fails when `d` does not fit `a`: removing or changing what is not there,
/// or adding what is.
pub fn apply(a: &GraphDoc, d: &GraphDiff) -> Result<GraphDoc, GraphError> {
    let mut out = a.clone();
    for gone in &d.removed {
        let at = out
            .node_index(gone.id)
            .ok_or(GraphError::UnknownNode(gone.id))?;
        out.nodes.remove(at);
    }
    for moved in &d.moved {
        let at = out
            .node_index(moved.id)
            .ok_or(GraphError::UnknownNode(moved.id))?;
        out.nodes[at].pos = moved.to;
    }
    for change in &d.changed {
        let at = out
            .node_index(change.id)
            .ok_or(GraphError::UnknownNode(change.id))?;
        let mut value = out.nodes[at].to_value();
        change
            .patch
            .apply(&mut value)
            .map_err(|e| GraphError::Domain(format!("node {}: {e}", change.id)))?;
        let node = DocNode::from_value(&value)?;
        if node.id != change.id {
            return Err(GraphError::Domain(format!(
                "a change may not give node {} a new id",
                change.id
            )));
        }
        out.nodes[at] = node;
    }
    for node in &d.added {
        if out.node(node.id).is_some() {
            return Err(GraphError::Domain(format!(
                "node {} is already in the graph",
                node.id
            )));
        }
        out.nodes.push(node.clone());
    }
    for gone in &d.links_removed {
        let at = out
            .links
            .iter()
            .position(|l| same_ends(l, gone))
            .ok_or_else(|| GraphError::UnknownLink(gone.link().to_string()))?;
        out.links.remove(at);
    }
    for change in &d.links_changed {
        let link = out
            .links
            .iter_mut()
            .find(|l| l.matches(&change.link))
            .ok_or_else(|| GraphError::UnknownLink(change.link.to_string()))?;
        change
            .patch
            .apply(&mut link.params)
            .map_err(|e| GraphError::Domain(format!("link {}: {e}", change.link)))?;
    }
    for link in &d.links_added {
        if out.links.iter().any(|l| same_ends(l, link)) {
            return Err(GraphError::Domain(format!(
                "link {} is already in the graph",
                link.link()
            )));
        }
        out.links.push(link.clone());
    }
    for gone in &d.comments_removed {
        let at = out
            .comment_index(gone.id)
            .ok_or(GraphError::UnknownNode(gone.id))?;
        out.comments.remove(at);
    }
    for changed in &d.comments_changed {
        let at = out
            .comment_index(changed.id)
            .ok_or(GraphError::UnknownNode(changed.id))?;
        out.comments[at] = changed.clone();
    }
    for comment in &d.comments_added {
        if out.comment_index(comment.id).is_some() {
            return Err(GraphError::Domain(format!(
                "comment {} is already in the graph",
                comment.id
            )));
        }
        out.comments.push(comment.clone());
    }
    if !d.rest.is_empty() {
        let mut rest = rest_of(&out);
        d.rest
            .apply(&mut rest)
            .map_err(|e| GraphError::Domain(e.to_string()))?;
        let rest = GraphDoc::from_value(&rest)?;
        out.graph_version = rest.graph_version;
        out.domain = rest.domain;
        out.subgraphs = rest.subgraphs;
        out.extra = rest.extra;
    }
    Ok(out)
}

impl GraphDiff {
    fn sort(&mut self) {
        self.added.sort_by_key(|n| n.id);
        self.removed.sort_by_key(|n| n.id);
        self.moved.sort_by_key(|m| m.id);
        self.changed.sort_by_key(|c| c.id);
        self.links_added
            .sort_by(|a, b| link_key(a).cmp(&link_key(b)));
        self.links_removed
            .sort_by(|a, b| link_key(a).cmp(&link_key(b)));
        self.links_changed.sort_by(|a, b| {
            (
                a.link.from.node,
                &a.link.from.pin,
                a.link.to.node,
                &a.link.to.pin,
            )
                .cmp(&(
                    b.link.from.node,
                    &b.link.from.pin,
                    b.link.to.node,
                    &b.link.to.pin,
                ))
        });
        self.comments_added.sort_by_key(|c| c.id);
        self.comments_removed.sort_by_key(|c| c.id);
        self.comments_changed.sort_by_key(|c| c.id);
    }

    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.removed.is_empty()
            && self.moved.is_empty()
            && self.changed.is_empty()
            && self.links_added.is_empty()
            && self.links_removed.is_empty()
            && self.links_changed.is_empty()
            && self.comments_added.is_empty()
            && self.comments_removed.is_empty()
            && self.comments_changed.is_empty()
            && self.rest.is_empty()
    }

    /// Nodes changed besides moving.
    pub fn changed_ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.changed.iter().map(|c| c.id)
    }

    /// One line, such as `2 nodes added, 3 nodes changed, 1 node moved, 2 links added`.
    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        let mut part = |count: usize, what: &str| {
            if count > 0 {
                // "nodes added" reads "1 node added" for one.
                let what = if count == 1 {
                    what.replacen("nodes", "node", 1)
                        .replacen("links", "link", 1)
                        .replacen("changes", "change", 1)
                } else {
                    what.to_string()
                };
                parts.push(format!("{count} {what}"));
            }
        };
        part(self.added.len(), "nodes added");
        part(self.removed.len(), "nodes removed");
        part(self.changed.len(), "nodes changed");
        part(self.moved.len(), "nodes moved");
        part(self.links_added.len(), "links added");
        part(self.links_removed.len(), "links removed");
        part(self.links_changed.len(), "links changed");
        part(
            self.comments_added.len() + self.comments_removed.len() + self.comments_changed.len(),
            "comment changes",
        );
        if !self.rest.is_empty() {
            parts.push("graph settings changed".into());
        }
        if parts.is_empty() {
            "no changes".into()
        } else {
            parts.join(", ")
        }
    }

    /// The diff as agents read it: nodes and links in the common form, node changes as
    /// patches with `/field` paths relative to the node.
    pub fn to_json(&self) -> Json {
        let nodes = |list: &[DocNode]| -> Vec<Json> {
            list.iter().map(|n| value_to_json(&n.to_value())).collect()
        };
        let links = |list: &[DocLink]| -> Vec<Json> {
            list.iter().map(|l| value_to_json(&l.to_value())).collect()
        };
        let comments = |list: &[DocComment]| -> Vec<Json> {
            list.iter().map(|c| value_to_json(&c.to_value())).collect()
        };
        json!({
            "summary": self.summary(),
            "added": nodes(&self.added),
            "removed": nodes(&self.removed),
            "moved": self.moved.iter().map(|m| json!({"id": m.id.0, "from": m.from, "to": m.to})).collect::<Vec<_>>(),
            "changed": self.changed.iter().map(|c| json!({"id": c.id.0, "patch": c.patch.to_json()})).collect::<Vec<_>>(),
            "links_added": links(&self.links_added),
            "links_removed": links(&self.links_removed),
            "links_changed": self.links_changed.iter().map(|c| json!({"link": c.link.to_string(), "patch": c.patch.to_json()})).collect::<Vec<_>>(),
            "comments_added": comments(&self.comments_added),
            "comments_removed": comments(&self.comments_removed),
            "comments_changed": comments(&self.comments_changed),
            "rest": self.rest.to_json(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::TOP;
    use crate::types::GraphDomain;

    /// A small deterministic generator, so failures repeat.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: usize) -> usize {
            if n == 0 {
                0
            } else {
                (self.next() % n as u64) as usize
            }
        }
        fn float(&mut self) -> f32 {
            (self.below(2001) as f32 - 1000.0) * 0.25
        }
        fn chance(&mut self, percent: usize) -> bool {
            self.below(100) < percent
        }
    }

    const KINDS: [&str; 4] = ["math.constant", "math.add", "math.multiply", "math.output"];
    const PINS: [&str; 3] = ["value", "a", "b"];

    fn random_node(rng: &mut Rng, id: u64) -> DocNode {
        let kind = KINDS[rng.below(KINDS.len())];
        let params = if kind == "math.constant" {
            crate::json::object(vec![("value", Value::F32(rng.float()))])
        } else {
            Value::Unit
        };
        let mut node =
            DocNode::new(NodeId(id), kind, [rng.float(), rng.float()]).with_params(params);
        if rng.chance(20) {
            node.comment = format!("note {}", rng.below(9));
        }
        node
    }

    fn random_graph(rng: &mut Rng) -> GraphDoc {
        let mut doc = GraphDoc::new(GraphDomain::TestMath);
        let count = rng.below(9);
        let mut next = 1;
        for _ in 0..count {
            next += 1 + rng.below(4) as u64;
            doc.nodes.push(random_node(rng, next));
        }
        for _ in 0..rng.below(10) {
            if doc.nodes.len() < 2 {
                break;
            }
            let from = doc.nodes[rng.below(doc.nodes.len())].id;
            let to = doc.nodes[rng.below(doc.nodes.len())].id;
            let link = DocLink::new(from, PINS[rng.below(3)], to, PINS[rng.below(3)]);
            if !doc.links.iter().any(|l| same_ends(l, &link)) {
                doc.links.push(link);
            }
        }
        for at in 0..rng.below(3) {
            doc.comments.push(DocComment {
                id: NodeId(1000 + at as u64),
                text: format!("group {at}"),
                rect: [rng.float(), rng.float(), 200.0, 120.0],
                graph: TOP.into(),
            });
        }
        doc
    }

    /// A random edit of `a`: remove, add, move, change and relink.
    fn mutate(rng: &mut Rng, a: &GraphDoc) -> GraphDoc {
        let mut b = a.clone();
        b.nodes.retain(|_| !rng.chance(20));
        let ids: Vec<NodeId> = b.nodes.iter().map(|n| n.id).collect();
        b.links
            .retain(|l| ids.contains(&l.from) && ids.contains(&l.to) && !rng.chance(20));
        for node in &mut b.nodes {
            if rng.chance(30) {
                node.pos = [rng.float(), rng.float()];
            }
            if rng.chance(25) {
                if let Value::Struct { fields, .. } = &mut node.params {
                    fields[0].1 = Value::F32(rng.float());
                } else {
                    node.comment = "changed".into();
                }
            }
            if rng.chance(5) {
                node.kind = KINDS[rng.below(KINDS.len())].into();
            }
        }
        for _ in 0..rng.below(4) {
            let id = 5000 + rng.below(1000) as u64;
            if !b.nodes.iter().any(|n| n.id.0 == id) {
                let node = random_node(rng, id);
                b.nodes.push(node);
            }
        }
        for _ in 0..rng.below(4) {
            if b.nodes.len() < 2 {
                break;
            }
            let from = b.nodes[rng.below(b.nodes.len())].id;
            let to = b.nodes[rng.below(b.nodes.len())].id;
            let mut link = DocLink::new(from, PINS[rng.below(3)], to, PINS[rng.below(3)]);
            if rng.chance(30) {
                link.params = crate::json::object(vec![("weight", Value::F32(rng.float()))]);
            }
            if let Some(known) = b.links.iter_mut().find(|l| same_ends(l, &link)) {
                known.params = link.params;
            } else {
                b.links.push(link);
            }
        }
        b.comments.retain(|_| !rng.chance(25));
        for comment in &mut b.comments {
            if rng.chance(30) {
                comment.rect[0] = rng.float();
            }
        }
        if rng.chance(15) {
            b.comments.push(DocComment {
                id: NodeId(9000 + rng.below(50) as u64),
                text: "new".into(),
                rect: [0.0, 0.0, 100.0, 80.0],
                graph: TOP.into(),
            });
            b.comments.dedup_by_key(|c| c.id);
        }
        if rng.chance(10) {
            b.extra = crate::json::object(vec![("blend", Value::Str("masked".into()))]);
        }
        b
    }

    /// The same graph, nodes, links and comments compared by id whatever their order.
    fn same_graph(a: &GraphDoc, b: &GraphDoc) -> bool {
        let sorted = |doc: &GraphDoc| {
            let mut doc = doc.clone();
            doc.nodes.sort_by_key(|n| n.id);
            doc.links.sort_by(|x, y| link_key(x).cmp(&link_key(y)));
            doc.comments.sort_by_key(|c| c.id);
            doc.to_value()
        };
        patch::same(&sorted(a), &sorted(b))
    }

    #[test]
    fn diff_then_apply_gives_the_same_diff_for_random_graphs() {
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for case in 0..2000 {
            let a = random_graph(&mut rng);
            let b = mutate(&mut rng, &a);
            let d = diff(&a, &b);
            let applied = apply(&a, &d).unwrap_or_else(|e| panic!("case {case}: {e}\n{d:#?}"));
            assert!(
                same_graph(&applied, &b),
                "case {case}: apply(a, diff(a, b)) is b"
            );
            assert_eq!(
                diff(&a, &applied),
                d,
                "case {case}: diff(a, apply(a, d)) == d"
            );
            assert_eq!(diff(&a, &a), GraphDiff::default());
            assert_eq!(d.is_empty(), same_graph(&a, &b), "case {case}");
        }
    }

    #[test]
    fn a_move_alone_is_not_a_change_and_a_diff_that_does_not_fit_is_refused() {
        let mut a = GraphDoc::new(GraphDomain::TestMath);
        a.nodes
            .push(DocNode::new(NodeId(1), "math.add", [0.0, 0.0]));
        let mut b = a.clone();
        b.nodes[0].pos = [10.0, 0.0];
        let d = diff(&a, &b);
        assert_eq!(d.moved.len(), 1);
        assert!(d.changed.is_empty(), "position only");
        assert_eq!(d.summary(), "1 node moved");
        let empty = GraphDoc::new(GraphDomain::TestMath);
        assert!(
            apply(&empty, &d).is_err(),
            "moving a node that is not there"
        );
        b.nodes
            .push(DocNode::new(NodeId(2), "math.add", [0.0, 0.0]));
        let d = diff(&a, &b);
        assert!(apply(&b, &d).is_err(), "adding a node that is there");
        let json = d.to_json();
        assert_eq!(json["added"].as_array().unwrap().len(), 1);
        assert_eq!(json["moved"][0]["to"][0], 10.0);
    }
}
