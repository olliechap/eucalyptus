//! Incremental accessibility updates and the accessibility audit (UI-12).
//!
//! [`A11yTracker`] turns a [`UiTree`]'s accessibility tree into the updates a screen-reader
//! bridge sends: the whole tree first, then only the nodes that changed. It builds nothing while
//! the tree's [`UiTree::a11y_revision`] holds, and a client calls it only while an assistive
//! technology is connected, so with no screen reader the UI does no accessibility work at all.
//!
//! [`a11y_audit`] names what a screen reader would miss: an unnamed control or meaningful image,
//! a control with no area, a slider or meter without a value.

use std::collections::BTreeMap;

use euc_platform::a11y::{A11yActions, A11yNodeId, A11yRole, A11yUpdate, AccessibilityNode};

use crate::tree::UiTree;

/// Sends a tree's accessibility changes: the whole tree after [`A11yTracker::new`] or
/// [`A11yTracker::reset`], then the changed nodes. A parent whose children changed is a changed
/// node; a removed node drops out by leaving its parent, as AccessKit expects.
#[derive(Debug, Default)]
pub struct A11yTracker {
    /// The nodes of the last tree sent.
    sent: BTreeMap<A11yNodeId, AccessibilityNode>,
    focus: A11yNodeId,
    language: String,
    /// The tree's revision when it was last read.
    revision: Option<u64>,
    /// The next update is the whole tree.
    stale: bool,
}

impl A11yTracker {
    pub fn new() -> Self {
        Self {
            stale: true,
            ..Self::default()
        }
    }

    /// Makes the next update full: an assistive technology connected or asked for the tree.
    pub fn reset(&mut self) {
        self.stale = true;
        self.revision = None;
    }

    /// The changes since the last update, the whole tree when it is the first or after a
    /// reset, `None` when nothing changed.
    pub fn update(&mut self, tree: &UiTree) -> Option<A11yUpdate> {
        let revision = tree.a11y_revision();
        if !self.stale && self.revision == Some(revision) {
            return None;
        }
        self.revision = Some(revision);
        let snapshot = tree.accessibility_tree();
        if std::mem::take(&mut self.stale) {
            self.remember(&snapshot);
            return Some(snapshot);
        }
        let language_changed = snapshot.language != self.language;
        let nodes: Vec<AccessibilityNode> = snapshot
            .nodes
            .iter()
            .filter(|n| {
                self.sent.get(&n.id) != Some(*n) || (language_changed && n.id == snapshot.root)
            })
            .cloned()
            .collect();
        let focus_changed = snapshot.focus != self.focus;
        self.remember(&snapshot);
        if nodes.is_empty() && !focus_changed {
            return None;
        }
        Some(A11yUpdate {
            nodes,
            full: false,
            ..snapshot
        })
    }

    fn remember(&mut self, snapshot: &A11yUpdate) {
        self.sent = snapshot.nodes.iter().map(|n| (n.id, n.clone())).collect();
        self.focus = snapshot.focus;
        self.language.clone_from(&snapshot.language);
    }
}

/// What a screen reader would miss at a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum A11yIssueKind {
    /// A control, or an image that carries meaning, with no name.
    MissingName,
    /// A control a screen reader can focus or press, with no area to point at.
    EmptyBounds,
    /// A slider, choice or progress bar without a value or range.
    MissingValue,
}

impl A11yIssueKind {
    /// The issue's name in tools and reports.
    pub fn name(self) -> &'static str {
        match self {
            A11yIssueKind::MissingName => "missing_name",
            A11yIssueKind::EmptyBounds => "empty_bounds",
            A11yIssueKind::MissingValue => "missing_value",
        }
    }
}

/// One finding of [`a11y_audit`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct A11yIssue {
    pub node: A11yNodeId,
    pub kind: A11yIssueKind,
}

/// The controls of each role a player works.
fn is_control(role: A11yRole) -> bool {
    matches!(
        role,
        A11yRole::Button
            | A11yRole::CheckBox
            | A11yRole::Slider
            | A11yRole::ComboBox
            | A11yRole::TextField
    )
}

/// Checks a full accessibility tree: every control and every image left in the tree (one with
/// a value, so not decorative) has a name; every focusable or pressable node has an area; every
/// slider, choice and progress bar has a value. Contrast waits for the high-contrast theme.
pub fn a11y_audit(update: &A11yUpdate) -> Vec<A11yIssue> {
    let mut out = Vec::new();
    for n in update.nodes.iter().filter(|n| n.id != update.root) {
        let reachable =
            n.actions.contains(A11yActions::FOCUS) || n.actions.contains(A11yActions::ACTIVATE);
        let mut issue = |kind| out.push(A11yIssue { node: n.id, kind });
        if n.label.trim().is_empty()
            && (reachable || is_control(n.role) || n.role == A11yRole::Image)
        {
            issue(A11yIssueKind::MissingName);
        }
        if reachable && n.bounds.is_empty() {
            issue(A11yIssueKind::EmptyBounds);
        }
        if matches!(
            n.role,
            A11yRole::Slider | A11yRole::ComboBox | A11yRole::ProgressBar
        ) && n.value.is_none()
            && n.range.is_none()
        {
            issue(A11yIssueKind::MissingValue);
        }
    }
    out
}
