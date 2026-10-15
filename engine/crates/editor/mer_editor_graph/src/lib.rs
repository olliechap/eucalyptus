//! One graph document for material, animation, and visual-script nodes.

#![forbid(unsafe_code)]

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphKind {
    Material,
    Animation,
    VisualScript,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GraphNode {
    pub id: u32,
    pub title: String,
    pub kind: GraphKind,
}

#[derive(Clone, Debug, Default)]
pub struct GraphDocument {
    pub nodes: Vec<GraphNode>,
    pub links: Vec<(u32, u32)>,
}

impl GraphDocument {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(&mut self, title: impl Into<String>, kind: GraphKind) -> u32 {
        let id = self.nodes.len() as u32;
        self.nodes.push(GraphNode {
            id,
            title: title.into(),
            kind,
        });
        id
    }

    pub fn link(&mut self, from: u32, to: u32) -> bool {
        let known = |id| self.nodes.iter().any(|node| node.id == id);
        if !known(from) || !known(to) {
            return false;
        }
        self.links.push((from, to));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_document_links_three_kinds() {
        let mut graph = GraphDocument::new();
        let material = graph.add("albedo", GraphKind::Material);
        let anim = graph.add("clip", GraphKind::Animation);
        let script = graph.add("gate", GraphKind::VisualScript);
        assert!(graph.link(material, script));
        assert!(graph.link(anim, script));
        assert!(!graph.link(9, script));
        assert_eq!(graph.links.len(), 2);
    }
}
