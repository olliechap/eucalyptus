//! The accessibility tree of a [`UiTree`], and the screen reader's requests applied as input
//! (UI-12).
//!
//! The tree's root is the [`UiTree::root`] with role `Window`. Its children are the visible
//! screens (the HUD screens, the top menu and every modal), never the `World` layer. A
//! `display: none` or [`UiTree::set_a11y_hidden`] subtree is left out, and so is a decorative
//! node: a non-focusable image or group with no label, no value and nothing included under it
//! (a crosshair, a hit marker, a damage arc).

use euc_platform::a11y::{
    A11yAction, A11yActions, A11yNodeId, A11yRect, A11yRequest, A11yRole, A11yUpdate,
    AccessibilityNode,
};

use super::{ScreenLayer, UiCommand, UiNodeId, UiTree};
use crate::geom::Rect;
use crate::style::Display;
use crate::widget::{TextSource, UiEvent};

/// The accessibility id of a node: its generation in the high half, its slot in the low half.
fn id_from(node: UiNodeId) -> A11yNodeId {
    A11yNodeId((u64::from(node.generation) << 32) | u64::from(node.index))
}

fn rect(r: Rect) -> A11yRect {
    A11yRect {
        x: r.x,
        y: r.y,
        w: r.w,
        h: r.h,
    }
}

impl UiTree {
    /// The accessibility id of `node`. It holds for the node's life; a reused slot gets a new
    /// one.
    pub fn a11y_id(&self, node: UiNodeId) -> A11yNodeId {
        id_from(node)
    }

    /// The live node an accessibility id names, `None` for a stale one.
    pub fn a11y_node(&self, id: A11yNodeId) -> Option<UiNodeId> {
        let node = UiNodeId {
            index: (id.0 & u64::from(u32::MAX)) as u32,
            generation: (id.0 >> 32) as u32,
        };
        self.index(node).map(|_| node)
    }

    /// Rises whenever the accessibility tree may have changed: a frame that repaints, lays out
    /// or moves focus, a new strings revision, and every `set_a11y_*` call. An `A11yTracker`
    /// builds nothing while it holds.
    pub fn a11y_revision(&self) -> u64 {
        self.a11y_revision
    }

    /// The name a screen reader reads for `node`, over its widget's label; `None` goes back to
    /// the widget's. UI copy is a `Loc` key: label icon-only buttons and images that carry
    /// meaning.
    pub fn set_a11y_label(&mut self, node: UiNodeId, label: Option<TextSource>) {
        if let Some(n) = self.node_mut(node) {
            n.a11y_label = label;
            self.a11y_revision += 1;
        }
    }

    /// Leaves `node` and everything under it out of the accessibility tree (or puts it back).
    pub fn set_a11y_hidden(&mut self, node: UiNodeId, hidden: bool) {
        if let Some(n) = self.node_mut(node) {
            n.a11y_hidden = hidden;
            self.a11y_revision += 1;
        }
    }

    /// Whether [`UiTree::set_a11y_hidden`] hid `node`.
    pub fn is_a11y_hidden(&self, node: UiNodeId) -> bool {
        self.node(node).is_some_and(|n| n.a11y_hidden)
    }

    /// The whole accessibility tree, parents before children (tree order is reading order).
    pub fn accessibility_tree(&self) -> A11yUpdate {
        let mut focus = vec![false; self.nodes.len()];
        for i in self.candidates() {
            focus[i as usize] = true;
        }
        let mut pointer = vec![false; self.nodes.len()];
        for i in self.pointer_candidates() {
            pointer[i as usize] = true;
        }
        let scope = Scope {
            focus: &focus,
            pointer: &pointer,
        };
        let root = self.root();
        let root_id = id_from(root);
        let mut nodes = vec![AccessibilityNode {
            id: root_id,
            role: A11yRole::Window,
            name: None,
            label: String::new(),
            value: None,
            range: None,
            checked: None,
            disabled: false,
            modal: false,
            live: Default::default(),
            spoken: false,
            bounds: rect(self.nodes[0].rect),
            actions: A11yActions::NONE,
            children: Vec::new(),
        }];
        let mut children = Vec::new();
        for (layer, s) in self.visible_screens_by_layer() {
            if layer == ScreenLayer::World {
                continue;
            }
            if let Some(id) = self.build(s, layer == ScreenLayer::Modal, &scope, &mut nodes) {
                children.push(id);
            }
        }
        nodes[0].children = children;
        let focused = self
            .focus
            .map(|f| id_from(self.id_of(f)))
            .filter(|f| nodes.iter().any(|n| n.id == *f))
            .unwrap_or(root_id);
        A11yUpdate {
            root: root_id,
            focus: focused,
            language: self.strings.locale().to_string(),
            nodes,
            full: true,
        }
    }

    /// Appends node `i` and what is included under it to `out`; `None` when it is left out.
    fn build(
        &self,
        i: u32,
        modal: bool,
        scope: &Scope,
        out: &mut Vec<AccessibilityNode>,
    ) -> Option<A11yNodeId> {
        let n = &self.nodes[i as usize];
        if n.style.display == Display::None || n.a11y_hidden {
            return None;
        }
        let at = out.len();
        let source = n.a11y_label.as_ref().or(n.widget.label());
        let role = n.widget.role();
        out.push(AccessibilityNode {
            id: id_from(self.id_of(i)),
            role,
            name: source.and_then(TextSource::loc_key),
            label: source.map(|t| t.resolve(&self.strings)).unwrap_or_default(),
            value: n.widget.value(),
            range: n.widget.range(),
            checked: n.widget.checked(),
            disabled: n.disabled,
            modal,
            live: n.widget.live(),
            spoken: n.widget.spoken(),
            bounds: rect(n.rect),
            actions: A11yActions::NONE,
            children: Vec::new(),
        });
        out[at].actions = self.actions_of(i, scope.focus[i as usize], scope.pointer[i as usize]);
        let mut children = Vec::new();
        for &c in &n.children {
            if let Some(id) = self.build(c, false, scope, out) {
                children.push(id);
            }
        }
        let node = &mut out[at];
        let decorative = matches!(role, A11yRole::Image | A11yRole::Group)
            && !n.widget.focusable()
            && node.label.is_empty()
            && node.value.is_none()
            && node.range.is_none()
            && children.is_empty();
        if decorative {
            out.truncate(at);
            return None;
        }
        node.children = children;
        Some(node.id)
    }

    /// The actions node `i` takes: focus and scroll for a focus candidate, activate for what
    /// the pointer can reach, steps for sliders and choices, a value where there is a range.
    fn actions_of(&self, i: u32, in_focus: bool, in_pointer: bool) -> A11yActions {
        let n = &self.nodes[i as usize];
        let mut actions = A11yActions::NONE;
        if in_focus {
            actions.insert(A11yActions::FOCUS | A11yActions::SCROLL_INTO_VIEW);
            if matches!(n.widget.role(), A11yRole::Slider | A11yRole::ComboBox) {
                actions.insert(A11yActions::INCREMENT | A11yActions::DECREMENT);
            }
            if n.widget.range().is_some() {
                actions.insert(A11yActions::SET_VALUE);
            }
        }
        if in_pointer {
            actions.insert(A11yActions::ACTIVATE);
        }
        actions
    }

    /// True when `i` or a node above it is hidden from screen readers.
    fn a11y_hidden_at(&self, i: u32) -> bool {
        let mut cur = Some(i);
        while let Some(n) = cur {
            if self.nodes[n as usize].a11y_hidden {
                return true;
            }
            cur = self.nodes[n as usize].parent;
        }
        false
    }

    /// Applies one screen-reader request as the matching key or click would: the same focus
    /// move and the same [`UiCommand`]. A stale id, a hidden or covered node, a disabled one or
    /// one without the action is ignored.
    pub(super) fn apply_a11y(&mut self, request: A11yRequest) -> Option<UiCommand> {
        let i = self.a11y_node(request.target)?.index;
        if self.a11y_hidden_at(i) {
            return None;
        }
        let in_focus = self.candidates().contains(&i);
        let in_pointer = self.pointer_candidates().contains(&i);
        let actions = self.actions_of(i, in_focus, in_pointer);
        let allowed = match request.action {
            A11yAction::Focus => A11yActions::FOCUS,
            A11yAction::Activate => A11yActions::ACTIVATE,
            A11yAction::Adjust(d) if d > 0 => A11yActions::INCREMENT,
            A11yAction::Adjust(d) if d < 0 => A11yActions::DECREMENT,
            A11yAction::Adjust(_) => return None,
            A11yAction::SetValue(v) if v.is_finite() => A11yActions::SET_VALUE,
            A11yAction::SetValue(_) => return None,
            A11yAction::ScrollIntoView => A11yActions::SCROLL_INTO_VIEW,
        };
        if !actions.contains(allowed) {
            return None;
        }
        match request.action {
            A11yAction::Focus => {
                self.set_focus(Some(i));
                None
            }
            A11yAction::Activate => {
                // As a click: a menu widget takes focus, a HUD one never does (UI-21).
                if in_focus {
                    self.set_focus(Some(i));
                }
                self.send(i, UiEvent::Activate)
            }
            A11yAction::Adjust(d) => {
                self.set_focus(Some(i));
                self.send(i, UiEvent::Adjust(d))
            }
            A11yAction::SetValue(v) => {
                self.set_focus(Some(i));
                self.send(i, UiEvent::SetValue(v as f32))
            }
            A11yAction::ScrollIntoView => {
                self.scroll_into_view(i);
                None
            }
        }
    }
}

/// Which nodes are in the focus scope and which the pointer can reach.
struct Scope<'a> {
    focus: &'a [bool],
    pointer: &'a [bool],
}
