//! Editor-only data kept in a graph file's `editor` section: comment boxes, reroute points
//! and, for domains whose nodes have no position, node positions (GRAPH-D5).
//!
//! Domain crates ignore the section when they load, so layouts merge with the content they
//! belong to and cooking drops them. Reroutes are folded into direct links for the domain and
//! put back on load.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::doc::{DocComment, DocLink, DocNode, GraphDoc, REROUTE};
use crate::types::{GraphError, NodeId};

/// A reroute point.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RerouteEntry {
    pub id: u64,
    pub pos: [f32; 2],
    #[serde(default)]
    pub graph: String,
}

/// A comment box.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CommentEntry {
    pub id: u64,
    pub text: String,
    pub rect: [f32; 4],
    #[serde(default)]
    pub graph: String,
}

/// The `editor` section.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct EditorSection {
    /// Node positions, by id, for domains that do not store them.
    #[serde(default)]
    pub positions: Vec<(u64, [f32; 2])>,
    #[serde(default)]
    pub reroutes: Vec<RerouteEntry>,
    /// Links with a reroute at one end: `(from, from_pin, to, to_pin)`.
    #[serde(default)]
    pub links: Vec<(u64, String, u64, String)>,
    #[serde(default)]
    pub comments: Vec<CommentEntry>,
    /// Node ids by the names a domain gives its nodes, for domains with no ids of their own,
    /// so a renamed node keeps its id and its place.
    #[serde(default)]
    pub ids: Vec<(String, u64)>,
}

#[derive(Deserialize)]
struct OnlyEditor {
    #[serde(default)]
    editor: EditorSection,
}

impl EditorSection {
    /// The section for a document. `positions` keeps every node's position too.
    pub fn of(doc: &GraphDoc, positions: bool) -> Self {
        let reroutes: BTreeSet<NodeId> = doc
            .nodes
            .iter()
            .filter(|n| n.kind == REROUTE)
            .map(|n| n.id)
            .collect();
        Self {
            positions: if positions {
                doc.nodes
                    .iter()
                    .filter(|n| n.kind != REROUTE)
                    .map(|n| (n.id.0, n.pos))
                    .collect()
            } else {
                Vec::new()
            },
            reroutes: doc
                .nodes
                .iter()
                .filter(|n| n.kind == REROUTE)
                .map(|n| RerouteEntry {
                    id: n.id.0,
                    pos: n.pos,
                    graph: n.graph.clone(),
                })
                .collect(),
            links: doc
                .links
                .iter()
                .filter(|l| reroutes.contains(&l.from) || reroutes.contains(&l.to))
                .map(|l| (l.from.0, l.from_pin.clone(), l.to.0, l.to_pin.clone()))
                .collect(),
            comments: doc
                .comments
                .iter()
                .map(|c| CommentEntry {
                    id: c.id.0,
                    text: c.text.clone(),
                    rect: c.rect,
                    graph: c.graph.clone(),
                })
                .collect(),
            ids: Vec::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.positions.is_empty()
            && self.reroutes.is_empty()
            && self.links.is_empty()
            && self.comments.is_empty()
            && self.ids.is_empty()
    }

    /// Reads the section from a domain file's RON text, ignoring everything else.
    pub fn read(text: &str) -> Option<EditorSection> {
        let section = mer_reflect::from_ron::<OnlyEditor>(text).ok()?.editor;
        (!section.is_empty()).then_some(section)
    }

    /// The domain's RON text with this section added as its last field.
    pub fn append(&self, text: &str) -> Result<String, GraphError> {
        if self.is_empty() {
            return Ok(text.to_string());
        }
        let body = text.trim_end();
        let Some(head) = body.strip_suffix(')') else {
            return Err(GraphError::Format(
                "the domain file does not end in a struct".into(),
            ));
        };
        let section = mer_reflect::to_ron(self).map_err(|e| GraphError::Format(e.to_string()))?;
        let section = section.replace('\n', "\n    ");
        let head = head.trim_end();
        let comma = if head.ends_with(',') || head.ends_with('(') {
            ""
        } else {
            ","
        };
        Ok(format!("{head}{comma}\n    editor: {section},\n)\n"))
    }

    /// Positions by node id.
    pub fn position_map(&self) -> BTreeMap<NodeId, [f32; 2]> {
        self.positions
            .iter()
            .map(|(id, pos)| (NodeId(*id), *pos))
            .collect()
    }

    /// Puts the reroutes and comments back into a document read from the domain's file.
    /// Reroute chains whose direct link is gone are dropped.
    pub fn restore(&self, doc: &mut GraphDoc) {
        let known: BTreeSet<NodeId> = doc.nodes.iter().map(|n| n.id).collect();
        let reroutes: BTreeMap<NodeId, &RerouteEntry> = self
            .reroutes
            .iter()
            .filter(|r| !known.contains(&NodeId(r.id)))
            .map(|r| (NodeId(r.id), r))
            .collect();
        let mut next: BTreeMap<NodeId, Vec<usize>> = BTreeMap::new();
        for (at, link) in self.links.iter().enumerate() {
            next.entry(NodeId(link.0)).or_default().push(at);
        }
        let mut used = BTreeSet::new();
        let mut folded = BTreeSet::new();
        for (at, link) in self.links.iter().enumerate() {
            let from = NodeId(link.0);
            if reroutes.contains_key(&from) || !known.contains(&from) {
                continue;
            }
            // Walk from a real source through reroutes to real targets.
            let mut stack = vec![(at, vec![at])];
            while let Some((step, path)) = stack.pop() {
                let to = NodeId(self.links[step].2);
                if reroutes.contains_key(&to) {
                    if path.len() > 64 {
                        continue;
                    }
                    for following in next.get(&to).into_iter().flatten() {
                        let mut longer = path.clone();
                        longer.push(*following);
                        stack.push((*following, longer));
                    }
                    continue;
                }
                let end = &self.links[step];
                let direct = doc.links.iter().position(|l| {
                    l.from == from && l.from_pin == link.1 && l.to == to && l.to_pin == end.3
                });
                if let Some(direct) = direct {
                    folded.insert(direct);
                    used.extend(path);
                }
            }
        }
        let mut params = BTreeMap::new();
        let mut kept = Vec::new();
        for (at, link) in doc.links.drain(..).enumerate() {
            if folded.contains(&at) {
                params.insert((link.from, link.from_pin.clone()), link.params.clone());
            } else {
                kept.push(link);
            }
        }
        doc.links = kept;
        let mut live = BTreeSet::new();
        for at in &used {
            let (from, from_pin, to, to_pin) = &self.links[*at];
            live.insert(NodeId(*from));
            live.insert(NodeId(*to));
            let mut link = DocLink::new(NodeId(*from), from_pin, NodeId(*to), to_pin);
            if let Some(p) = params.get(&(NodeId(*from), from_pin.clone())) {
                link.params = p.clone();
            }
            doc.links.push(link);
        }
        for (id, entry) in reroutes {
            if live.contains(&id) {
                doc.nodes
                    .push(DocNode::new(id, REROUTE, entry.pos).in_graph(entry.graph.clone()));
            }
        }
        let used_ids = doc.used_ids();
        for comment in &self.comments {
            if !used_ids.contains(&comment.id) {
                doc.comments.push(DocComment {
                    id: NodeId(comment.id),
                    text: comment.text.clone(),
                    rect: comment.rect,
                    graph: comment.graph.clone(),
                });
            }
        }
    }
}

/// The document's links with reroutes folded away: each chain from a real output through
/// reroutes to a real input becomes one direct link, as the domain sees it.
pub fn folded_links(doc: &GraphDoc) -> Vec<DocLink> {
    let reroutes: BTreeSet<NodeId> = doc
        .nodes
        .iter()
        .filter(|n| n.kind == REROUTE)
        .map(|n| n.id)
        .collect();
    if reroutes.is_empty() {
        return doc.links.clone();
    }
    let mut next: BTreeMap<NodeId, Vec<&DocLink>> = BTreeMap::new();
    for link in &doc.links {
        next.entry(link.from).or_default().push(link);
    }
    let mut out = Vec::new();
    for link in doc.links.iter().filter(|l| !reroutes.contains(&l.from)) {
        if !reroutes.contains(&link.to) {
            out.push(link.clone());
            continue;
        }
        let mut stack = vec![(link.to, 0usize)];
        let mut seen = BTreeSet::new();
        while let Some((at, depth)) = stack.pop() {
            if depth > 64 || !seen.insert(at) {
                continue;
            }
            for step in next.get(&at).into_iter().flatten() {
                if reroutes.contains(&step.to) {
                    stack.push((step.to, depth + 1));
                } else {
                    let mut direct = DocLink::new(link.from, &link.from_pin, step.to, &step.to_pin);
                    direct.params = step.params.clone();
                    out.push(direct);
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::TOP;
    use crate::types::GraphDomain;

    fn doc_with_reroute() -> GraphDoc {
        let mut doc = GraphDoc::new(GraphDomain::TestMath);
        doc.nodes
            .push(DocNode::new(NodeId(1), "math.constant", [0.0, 0.0]));
        doc.nodes
            .push(DocNode::new(NodeId(2), "math.output", [300.0, 0.0]));
        doc.nodes
            .push(DocNode::new(NodeId(5), REROUTE, [150.0, 40.0]));
        doc.links
            .push(DocLink::new(NodeId(1), "value", NodeId(5), "in"));
        doc.links
            .push(DocLink::new(NodeId(5), "out", NodeId(2), "result"));
        doc.comments.push(DocComment {
            id: NodeId(9),
            text: "Note".into(),
            rect: [0.0, 0.0, 10.0, 10.0],
            graph: TOP.into(),
        });
        doc
    }

    #[test]
    fn reroutes_fold_to_direct_links_and_come_back() {
        let doc = doc_with_reroute();
        let folded = folded_links(&doc);
        assert_eq!(
            folded,
            vec![DocLink::new(NodeId(1), "value", NodeId(2), "result")]
        );
        let section = EditorSection::of(&doc, false);
        let mut back = doc.clone();
        back.nodes.retain(|n| n.kind != REROUTE);
        back.links = folded;
        back.comments.clear();
        section.restore(&mut back);
        assert_eq!(back.nodes.len(), 3);
        assert_eq!(back.links.len(), 2);
        assert_eq!(back.comments, doc.comments);
    }

    #[test]
    fn a_stale_reroute_chain_is_dropped() {
        let doc = doc_with_reroute();
        let section = EditorSection::of(&doc, false);
        let mut back = doc.clone();
        back.nodes.retain(|n| n.kind != REROUTE);
        back.links.clear();
        section.restore(&mut back);
        assert_eq!(
            back.nodes.len(),
            2,
            "the reroute's link is gone, so is the reroute"
        );
        assert!(back.links.is_empty());
    }

    #[test]
    fn the_section_appends_to_ron_and_reads_back() {
        let doc = doc_with_reroute();
        let section = EditorSection::of(&doc, true);
        for text in ["(\n    a: 1,\n)\n", "(a: 1)", "()"] {
            let with = section.append(text).unwrap();
            assert_eq!(EditorSection::read(&with), Some(section.clone()), "{with}");
        }
        assert!(section.append("[1, 2]").is_err());
    }
}
