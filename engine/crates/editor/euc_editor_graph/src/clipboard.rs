//! Copy and paste as text, with new ids for every pasted node.
//!
//! A copy holds the selected nodes, the links between them and the selected comment boxes, in
//! the common form. Pasting gives each node and comment a fresh id, rewires the copied links to
//! the new ids and moves the group to where it lands. Pasting into another document or domain
//! works when every node kind exists there.

use std::collections::{BTreeMap, BTreeSet};

use euc_reflect::{Patch, PatchOp, Path};
use serde_json::{json, Value as Json};

use crate::doc::{DocComment, DocLink, DocNode, GraphDoc, REROUTE};
use crate::json::{json_to_value, value_to_json};
use crate::model::Graph;
use crate::types::{GraphError, NodeId};

/// The marker field a copied snippet carries.
pub const MARKER: &str = "euc_graph_snippet";

/// The selected nodes and comments as text (RON).
pub fn copy(doc: &GraphDoc, ids: &BTreeSet<NodeId>) -> String {
    let nodes: Vec<Json> = doc
        .nodes
        .iter()
        .filter(|n| ids.contains(&n.id))
        .map(|n| value_to_json(&n.to_value()))
        .collect();
    let links: Vec<Json> = doc
        .links
        .iter()
        .filter(|l| ids.contains(&l.from) && ids.contains(&l.to))
        .map(|l| value_to_json(&l.to_value()))
        .collect();
    let comments: Vec<Json> = doc
        .comments
        .iter()
        .filter(|c| ids.contains(&c.id))
        .map(|c| value_to_json(&c.to_value()))
        .collect();
    let snippet = json!({
        MARKER: 1,
        "domain": doc.domain.as_str(),
        "nodes": nodes,
        "links": links,
        "comments": comments,
    });
    euc_reflect::to_ron(&snippet).unwrap_or_else(|_| snippet.to_string())
}

/// True when `text` looks like a copied graph snippet.
pub fn is_snippet(text: &str) -> bool {
    parse(text).is_ok()
}

fn parse(text: &str) -> Result<Json, GraphError> {
    let json: Json = serde_json::from_str(text)
        .or_else(|_| euc_reflect::from_ron::<Json>(text))
        .map_err(|_| GraphError::Format("the clipboard does not hold graph nodes".into()))?;
    if json.get(MARKER).is_none() {
        return Err(GraphError::Format(
            "the clipboard does not hold graph nodes".into(),
        ));
    }
    Ok(json)
}

/// What a paste adds, with the new ids in the order the snippet listed its nodes.
#[derive(Clone, Debug, PartialEq)]
pub struct Pasted {
    pub patch: Patch,
    pub nodes: Vec<NodeId>,
    pub comments: Vec<NodeId>,
}

impl Graph {
    /// Pastes a snippet into `subgraph`, its top-left corner at `at`. Every node and comment
    /// gets a new id; links between pasted nodes follow them.
    pub fn paste(&self, text: &str, at: [f32; 2], subgraph: &str) -> Result<Pasted, GraphError> {
        let json = parse(text)?;
        let list = |name: &str| -> Vec<Json> {
            json.get(name)
                .and_then(Json::as_array)
                .cloned()
                .unwrap_or_default()
        };
        let mut nodes: Vec<DocNode> = list("nodes")
            .iter()
            .map(|n| DocNode::from_value(&json_to_value(n)))
            .collect::<Result<_, _>>()?;
        let links: Vec<DocLink> = list("links")
            .iter()
            .map(|l| DocLink::from_value(&json_to_value(l)))
            .collect::<Result<_, _>>()?;
        let mut comments: Vec<DocComment> = list("comments")
            .iter()
            .map(|c| DocComment::from_value(&json_to_value(c)))
            .collect::<Result<_, _>>()?;
        if nodes.is_empty() && comments.is_empty() {
            return Err(GraphError::Format("the snippet is empty".into()));
        }
        let domain = self.doc.graph_domain(subgraph);
        for node in &nodes {
            if node.kind == REROUTE {
                if !self.adapter().allows_reroutes(domain) {
                    return Err(GraphError::Domain(format!(
                        "{} graphs have no reroutes",
                        domain.title()
                    )));
                }
                continue;
            }
            match self.desc(&node.kind) {
                Some(desc) if desc.domain == domain => {}
                _ => {
                    return Err(GraphError::Domain(format!(
                        "{} is not a node kind of {} graphs",
                        node.kind,
                        domain.title().to_lowercase()
                    )))
                }
            }
        }
        // Move the group so its top-left corner lands at `at`.
        let min_x = nodes
            .iter()
            .map(|n| n.pos[0])
            .chain(comments.iter().map(|c| c.rect[0]))
            .fold(f32::INFINITY, f32::min);
        let min_y = nodes
            .iter()
            .map(|n| n.pos[1])
            .chain(comments.iter().map(|c| c.rect[1]))
            .fold(f32::INFINITY, f32::min);
        let (dx, dy) = (at[0] - min_x, at[1] - min_y);
        let mut used = self.doc.used_ids();
        let mut remap = BTreeMap::new();
        let fresh = |used: &mut BTreeSet<u64>| {
            let id = crate::doc::fresh_id(used);
            used.insert(id.0);
            id
        };
        for node in &mut nodes {
            let id = fresh(&mut used);
            remap.insert(node.id, id);
            node.id = id;
            node.pos = [node.pos[0] + dx, node.pos[1] + dy];
            node.graph = subgraph.to_string();
            self.adapter()
                .check_node(node)
                .map_err(GraphError::Domain)?;
        }
        for comment in &mut comments {
            comment.id = fresh(&mut used);
            comment.rect[0] += dx;
            comment.rect[1] += dy;
            comment.graph = subgraph.to_string();
        }
        let mut ops = Vec::new();
        let nodes_path = Path::root().field("nodes");
        for (offset, node) in nodes.iter().enumerate() {
            ops.push(PatchOp::Insert {
                path: nodes_path.clone(),
                index: (self.doc.nodes.len() + offset) as u32,
                value: node.to_value(),
            });
        }
        let mut added = 0;
        for link in &links {
            let (Some(from), Some(to)) = (remap.get(&link.from), remap.get(&link.to)) else {
                continue;
            };
            let mut link = link.clone();
            link.from = *from;
            link.to = *to;
            ops.push(PatchOp::Insert {
                path: Path::root().field("links"),
                index: (self.doc.links.len() + added) as u32,
                value: link.to_value(),
            });
            added += 1;
        }
        for (offset, comment) in comments.iter().enumerate() {
            ops.push(PatchOp::Insert {
                path: Path::root().field("comments"),
                index: (self.doc.comments.len() + offset) as u32,
                value: comment.to_value(),
            });
        }
        Ok(Pasted {
            patch: Patch::new(ops),
            nodes: nodes.iter().map(|n| n.id).collect(),
            comments: comments.iter().map(|c| c.id).collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::Session;
    use serde_json::json;

    #[test]
    fn paste_gives_new_ids_and_keeps_internal_links() {
        let mut s = Session::new();
        let a = s.add("math.constant", [0.0, 0.0]);
        let m = s.add("math.multiply", [200.0, 0.0]);
        let out = s.output();
        s.link(a, "value", m, "a");
        s.link(m, "product", out, "result");
        let doc = s.graph().doc;
        let text = copy(&doc, &BTreeSet::from([a, m]));
        assert!(is_snippet(&text));
        let result = s.ok("graph.paste", json!({"text": text, "at": [0.0, 400.0]}));
        let new: Vec<NodeId> = result["new_node_ids"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| NodeId(v.as_u64().unwrap()))
            .collect();
        assert_eq!(new.len(), 2);
        assert!(!new.contains(&a) && !new.contains(&m), "ids are remapped");
        let doc = s.graph().doc;
        assert_eq!(doc.node(new[0]).unwrap().pos, [0.0, 400.0]);
        assert_eq!(doc.node(new[1]).unwrap().pos, [200.0, 400.0]);
        assert!(
            doc.links.iter().any(|l| l.from == new[0] && l.to == new[1]),
            "the link between copied nodes follows them"
        );
        assert_eq!(
            doc.links.iter().filter(|l| l.to == out).count(),
            1,
            "links to nodes outside the copy are not pasted"
        );
        s.undo();
        assert!(
            s.graph().doc.node(new[0]).is_none(),
            "a paste is one undo step"
        );

        // Pasting the same text twice gives two different sets of ids.
        let first = s.graph().paste(&text, [0.0, 0.0], "").unwrap();
        let second = s.graph().paste(&text, [0.0, 0.0], "").unwrap();
        assert_ne!(first.nodes, second.nodes);
    }

    #[test]
    fn paste_refuses_text_that_is_not_a_snippet_or_kinds_the_domain_lacks() {
        let s = Session::new();
        let graph = s.graph();
        assert!(graph.paste("hello", [0.0, 0.0], "").is_err());
        let foreign = json!({MARKER: 1, "domain": "material", "nodes": [
            {"id": 3, "kind": "material.lerp", "pos": [0.0, 0.0], "params": null, "defaults": {}, "comment": "", "graph": ""}
        ], "links": [], "comments": []})
        .to_string();
        let error = graph.paste(&foreign, [0.0, 0.0], "").unwrap_err();
        assert!(error.to_string().contains("material.lerp"), "{error}");
    }
}
