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
    focus: Option<u32>,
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
            focus: None,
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

    fn button_indexes(&self) -> Vec<u32> {
        self.nodes
            .iter()
            .enumerate()
            .filter_map(|(index, node)| match node.kind {
                Kind::Button { .. } if node.alive => Some(index as u32),
                _ => None,
            })
            .collect()
    }

    /// Move controller focus among buttons. `delta` is -1 or 1.
    pub fn move_focus(&mut self, delta: i32) -> Option<UiNodeId> {
        let buttons = self.button_indexes();
        if buttons.is_empty() {
            self.focus = None;
            return None;
        }
        let current = self
            .focus
            .and_then(|index| buttons.iter().position(|button| *button == index));
        let next = match current {
            Some(pos) => (pos as i32 + delta).rem_euclid(buttons.len() as i32) as usize,
            None => {
                if delta < 0 {
                    buttons.len() - 1
                } else {
                    0
                }
            }
        };
        let index = buttons[next];
        self.focus = Some(index);
        let generation = self.nodes[index as usize].generation;
        Some(UiNodeId { index, generation })
    }

    pub fn activate_focused(&mut self) -> Option<UiNodeId> {
        let index = self.focus?;
        let node = self.nodes.get_mut(index as usize)?;
        let id = UiNodeId {
            index,
            generation: node.generation,
        };
        if let Kind::Button { pressed, .. } = &mut node.kind {
            *pressed = true;
            Some(id)
        } else {
            None
        }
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

    #[test]
    fn controller_moves_and_activates_focus() {
        let mut ui = UiTree::new(200.0);
        let root = ui.root();
        let first = ui.button(root, "One").unwrap();
        let second = ui.button(root, "Two").unwrap();
        assert_eq!(ui.move_focus(1), Some(first));
        assert_eq!(ui.move_focus(1), Some(second));
        assert_eq!(ui.activate_focused(), Some(second));
        assert!(ui.button_pressed(second));
        assert!(!ui.button_pressed(first));
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Menu {
    pub title: String,
    pub items: Vec<String>,
    pub selected: usize,
}

impl Menu {
    pub fn new(title: impl Into<String>, items: Vec<String>) -> Self {
        Self {
            title: title.into(),
            items,
            selected: 0,
        }
    }

    pub fn move_selection(&mut self, delta: i32) {
        if self.items.is_empty() {
            return;
        }
        let len = self.items.len() as i32;
        self.selected = (self.selected as i32 + delta).rem_euclid(len) as usize;
    }

    pub fn selected_label(&self) -> Option<&str> {
        self.items.get(self.selected).map(String::as_str)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HudValue {
    pub key: String,
    pub text: String,
}

#[derive(Clone, Debug, Default)]
pub struct Bindings {
    values: std::collections::BTreeMap<String, String>,
}

impl Bindings {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&mut self, key: impl Into<String>, value: impl Into<String>) {
        self.values.insert(key.into(), value.into());
    }

    /// The bound string when `hud.key` is set, otherwise the value's own text.
    pub fn resolve(&self, hud: &HudValue) -> String {
        self.values
            .get(&hud.key)
            .cloned()
            .unwrap_or_else(|| hud.text.clone())
    }
}

#[cfg(test)]
mod menu_tests {
    use super::*;

    #[test]
    fn menu_wraps_and_hud_binds_a_value() {
        let mut menu = Menu::new("Pause", vec!["Resume".into(), "Leave".into()]);
        menu.move_selection(-1);
        assert_eq!(menu.selected_label(), Some("Leave"));
        let hud = HudValue {
            key: "height".into(),
            text: "12".into(),
        };
        assert_eq!(hud.key, "height");
        let mut bindings = Bindings::new();
        assert_eq!(bindings.resolve(&hud), "12");
        bindings.set("height", "40");
        assert_eq!(bindings.resolve(&hud), "40");
    }
}
