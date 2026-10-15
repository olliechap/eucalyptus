//! Phase 1 slice of `mer_ui`: text, buttons, and a vertical layout.
//!
//! Screens, localisation, focus, and accessibility are still to do. This crate
//! does not draw the studio window.

#![forbid(unsafe_code)]

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct UiNodeId {
    pub index: u32,
    pub generation: u32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn contains(self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
}

enum Kind {
    Column,
    Text { text: String },
    Button { label: String, pressed: bool },
}

struct Node {
    generation: u32,
    alive: bool,
    children: Vec<u32>,
    kind: Kind,
    rect: Rect,
}

/// A small widget tree. Call [`UiTree::layout`] before reading rects or clicks.
pub struct UiTree {
    nodes: Vec<Node>,
    width: f32,
}

impl UiTree {
    pub fn new(width: f32) -> Self {
        Self {
            nodes: vec![Node {
                generation: 1,
                alive: true,
                children: Vec::new(),
                kind: Kind::Column,
                rect: Rect {
                    x: 0.0,
                    y: 0.0,
                    w: width,
                    h: 0.0,
                },
            }],
            width,
        }
    }

    pub fn root(&self) -> UiNodeId {
        UiNodeId {
            index: 0,
            generation: 1,
        }
    }

    pub fn text(&mut self, parent: UiNodeId, text: impl Into<String>) -> Option<UiNodeId> {
        self.insert(parent, Kind::Text { text: text.into() })
    }

    pub fn button(&mut self, parent: UiNodeId, label: impl Into<String>) -> Option<UiNodeId> {
        self.insert(
            parent,
            Kind::Button {
                label: label.into(),
                pressed: false,
            },
        )
    }

    pub fn label(&self, id: UiNodeId) -> Option<&str> {
        let node = self.node(id)?;
        match &node.kind {
            Kind::Text { text } | Kind::Button { label: text, .. } => Some(text),
            Kind::Column => None,
        }
    }

    pub fn layout_rect(&self, id: UiNodeId) -> Option<Rect> {
        self.node(id).map(|node| node.rect)
    }

    pub fn button_pressed(&self, id: UiNodeId) -> bool {
        matches!(
            self.node(id).map(|node| &node.kind),
            Some(Kind::Button { pressed: true, .. })
        )
    }

    /// Stack text (20px) and buttons (32px) under the root, with 8px between them.
    pub fn layout(&mut self) {
        const GAP: f32 = 8.0;
        let mut y = 0.0;
        let children = self.nodes[0].children.clone();
        for index in children {
            let height = match self.nodes[index as usize].kind {
                Kind::Text { .. } => 20.0,
                Kind::Button { .. } => 32.0,
                Kind::Column => 0.0,
            };
            self.nodes[index as usize].rect = Rect {
                x: 0.0,
                y,
                w: self.width,
                h: height,
            };
            y += height + GAP;
        }
        if y > 0.0 {
            y -= GAP;
        }
        self.nodes[0].rect = Rect {
            x: 0.0,
            y: 0.0,
            w: self.width,
            h: y,
        };
    }

    /// Press the front-most button under the point. Returns that button.
    pub fn click(&mut self, x: f32, y: f32) -> Option<UiNodeId> {
        let mut hit = None;
        for (index, node) in self.nodes.iter_mut().enumerate() {
            if !node.alive {
                continue;
            }
            if let Kind::Button { pressed, .. } = &mut node.kind {
                if node.rect.contains(x, y) {
                    *pressed = true;
                    hit = Some(UiNodeId {
                        index: index as u32,
                        generation: node.generation,
                    });
                }
            }
        }
        hit
    }

    fn insert(&mut self, parent: UiNodeId, kind: Kind) -> Option<UiNodeId> {
        let parent_index = self.index(parent)?;
        let id = UiNodeId {
            index: self.nodes.len() as u32,
            generation: 1,
        };
        self.nodes.push(Node {
            generation: 1,
            alive: true,
            children: Vec::new(),
            kind,
            rect: Rect {
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 0.0,
            },
        });
        self.nodes[parent_index as usize].children.push(id.index);
        Some(id)
    }

    fn index(&self, id: UiNodeId) -> Option<u32> {
        let node = self.nodes.get(id.index as usize)?;
        (node.alive && node.generation == id.generation).then_some(id.index)
    }

    fn node(&self, id: UiNodeId) -> Option<&Node> {
        let index = self.index(id)? as usize;
        self.nodes.get(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_and_button_layout_and_click() {
        let mut ui = UiTree::new(200.0);
        let root = ui.root();
        let title = ui.text(root, "Title").unwrap();
        let play = ui.button(root, "Play").unwrap();
        ui.layout();
        assert_eq!(ui.label(title), Some("Title"));
        assert_eq!(ui.layout_rect(title).unwrap().h, 20.0);
        let button = ui.layout_rect(play).unwrap();
        assert_eq!(button.y, 28.0);
        assert_eq!(button.h, 32.0);
        assert!(ui.click(10.0, 10.0).is_none());
        assert!(!ui.button_pressed(play));
        assert_eq!(ui.click(button.x + 4.0, button.y + 4.0), Some(play));
        assert!(ui.button_pressed(play));
    }
}
