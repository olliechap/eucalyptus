//! Docking layouts in the shell's own format (EDSHELL-D3), converted to and from the docking
//! crate at the studio's edge so a layout survives a toolkit change.
//!
//! A layout is a tree: a split holds two children side by side or one above the other, and a
//! leaf holds tabs. Floating windows are not in v1. A panel the editor no longer has (its plugin
//! was removed) stays in the layout, and the studio draws a placeholder for it.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::error::EditorError;

/// A panel's stable id: `core.inspector`, `world.viewport`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PanelId(pub String);

impl PanelId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for PanelId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Which way a split divides its space.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Axis {
    /// Side by side.
    Horizontal,
    /// One above the other.
    Vertical,
}

/// One node of a layout.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "node", rename_all = "snake_case")]
pub enum DockNode {
    /// Tabs; `active` is the one shown.
    Tabs { panels: Vec<PanelId>, active: usize },
    /// Two children; `fraction` of the space goes to `first`.
    Split {
        axis: Axis,
        fraction: f32,
        first: Box<DockNode>,
        second: Box<DockNode>,
    },
}

impl DockNode {
    pub fn tabs(panels: &[&str]) -> Self {
        DockNode::Tabs {
            panels: panels.iter().map(|p| PanelId::new(*p)).collect(),
            active: 0,
        }
    }

    pub fn split(axis: Axis, fraction: f32, first: DockNode, second: DockNode) -> Self {
        DockNode::Split {
            axis,
            fraction,
            first: Box::new(first),
            second: Box::new(second),
        }
    }

    fn panels_into<'a>(&'a self, out: &mut Vec<&'a PanelId>) {
        match self {
            DockNode::Tabs { panels, .. } => out.extend(panels),
            DockNode::Split { first, second, .. } => {
                first.panels_into(out);
                second.panels_into(out);
            }
        }
    }

    /// The node without `panel`; `None` when nothing is left. A split with one empty side
    /// becomes its other side.
    fn without(&self, panel: &PanelId) -> Option<DockNode> {
        match self {
            DockNode::Tabs { panels, active } => {
                let kept: Vec<PanelId> = panels.iter().filter(|p| *p != panel).cloned().collect();
                if kept.is_empty() {
                    return None;
                }
                let active = (*active).min(kept.len() - 1);
                Some(DockNode::Tabs {
                    panels: kept,
                    active,
                })
            }
            DockNode::Split {
                axis,
                fraction,
                first,
                second,
            } => match (first.without(panel), second.without(panel)) {
                (Some(a), Some(b)) => Some(DockNode::split(*axis, *fraction, a, b)),
                (Some(only), None) | (None, Some(only)) => Some(only),
                (None, None) => None,
            },
        }
    }

    /// Adds `panel` as a tab beside `near`; false when `near` is not here.
    fn add_beside(&mut self, panel: &PanelId, near: &PanelId) -> bool {
        match self {
            DockNode::Tabs { panels, active } => {
                if panels.contains(near) {
                    panels.push(panel.clone());
                    *active = panels.len() - 1;
                    true
                } else {
                    false
                }
            }
            DockNode::Split { first, second, .. } => {
                first.add_beside(panel, near) || second.add_beside(panel, near)
            }
        }
    }

    fn same_as(&self, other: &DockNode) -> bool {
        match (self, other) {
            (
                DockNode::Tabs { panels, active },
                DockNode::Tabs {
                    panels: other_panels,
                    active: other_active,
                },
            ) => panels == other_panels && active == other_active,
            (
                DockNode::Split {
                    axis,
                    fraction,
                    first,
                    second,
                },
                DockNode::Split {
                    axis: other_axis,
                    fraction: other_fraction,
                    first: other_first,
                    second: other_second,
                },
            ) => {
                axis == other_axis
                    && (fraction - other_fraction).abs() < Layout::FRACTION_TOLERANCE
                    && first.same_as(other_first)
                    && second.same_as(other_second)
            }
            _ => false,
        }
    }

    fn first_tabs(&mut self) -> &mut DockNode {
        match self {
            DockNode::Split { first, .. } => first.first_tabs(),
            tabs => tabs,
        }
    }

    fn check(&self) -> Result<(), EditorError> {
        match self {
            DockNode::Tabs { panels, active } => {
                if panels.is_empty() {
                    return Err(EditorError::Layout("a tab group has no panels".into()));
                }
                if *active >= panels.len() {
                    return Err(EditorError::Layout(format!(
                        "tab {active} is open but the group has {} tabs",
                        panels.len()
                    )));
                }
                Ok(())
            }
            DockNode::Split {
                fraction,
                first,
                second,
                ..
            } => {
                if !(fraction.is_finite() && *fraction > 0.0 && *fraction < 1.0) {
                    return Err(EditorError::Layout(format!(
                        "a split gives {fraction} of its space to one side; it must be between 0 and 1"
                    )));
                }
                first.check()?;
                second.check()
            }
        }
    }
}

/// A workspace's layout.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub version: u32,
    pub root: DockNode,
}

impl Layout {
    /// The format version this crate writes.
    pub const VERSION: u32 = 1;

    /// Splits closer than this are the same: a docking toolkit rounds fractions as it lays out.
    pub const FRACTION_TOLERANCE: f32 = 0.005;

    pub fn new(root: DockNode) -> Self {
        Self {
            version: Self::VERSION,
            root,
        }
    }

    /// Every panel in the layout, in tree order.
    pub fn panels(&self) -> Vec<&PanelId> {
        let mut out = Vec::new();
        self.root.panels_into(&mut out);
        out
    }

    pub fn contains(&self, panel: &str) -> bool {
        self.panels().iter().any(|p| p.as_str() == panel)
    }

    /// Checks the layout: a known version, no empty tab groups, splits within (0, 1), and
    /// each panel once.
    pub fn validate(&self) -> Result<(), EditorError> {
        if self.version != Self::VERSION {
            return Err(EditorError::Layout(format!(
                "version {} is not one this studio reads (it reads {})",
                self.version,
                Self::VERSION
            )));
        }
        self.root.check()?;
        let panels = self.panels();
        for (at, panel) in panels.iter().enumerate() {
            if panels[..at].contains(panel) {
                return Err(EditorError::Layout(format!("{panel} appears twice")));
            }
        }
        Ok(())
    }

    /// The same tree, tabs and versions, with splits within [`Self::FRACTION_TOLERANCE`].
    pub fn same_as(&self, other: &Layout) -> bool {
        self.version == other.version && self.root.same_as(&other.root)
    }

    /// The layout without `panel`. `None` when it was the only panel.
    pub fn without(&self, panel: &PanelId) -> Option<Layout> {
        self.root.without(panel).map(Layout::new)
    }

    /// Adds `panel` as a tab beside `near`, or in the first tab group.
    pub fn with_panel(mut self, panel: PanelId, near: Option<&PanelId>) -> Layout {
        if self.panels().contains(&&panel) {
            return self;
        }
        let placed = near.is_some_and(|near| self.root.add_beside(&panel, near));
        if !placed {
            if let DockNode::Tabs { panels, active } = self.root.first_tabs() {
                panels.push(panel);
                *active = panels.len() - 1;
            }
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world() -> Layout {
        Layout::new(DockNode::split(
            Axis::Horizontal,
            0.2,
            DockNode::tabs(&["world.outliner"]),
            DockNode::split(
                Axis::Horizontal,
                0.75,
                DockNode::split(
                    Axis::Vertical,
                    0.7,
                    DockNode::tabs(&["world.viewport"]),
                    DockNode::tabs(&["core.content", "core.log"]),
                ),
                DockNode::tabs(&["core.inspector", "core.history"]),
            ),
        ))
    }

    #[test]
    fn layouts_validate_and_round_trip_through_json() {
        let layout = world();
        layout.validate().unwrap();
        assert_eq!(layout.panels().len(), 6);
        let json = serde_json::to_string(&layout).unwrap();
        assert_eq!(serde_json::from_str::<Layout>(&json).unwrap(), layout);

        let mut bad = layout.clone();
        bad.version = 9;
        assert!(bad.validate().is_err());
        let twice = Layout::new(DockNode::split(
            Axis::Vertical,
            0.5,
            DockNode::tabs(&["a"]),
            DockNode::tabs(&["a"]),
        ));
        assert!(twice.validate().is_err());
        let squashed = Layout::new(DockNode::split(
            Axis::Vertical,
            1.0,
            DockNode::tabs(&["a"]),
            DockNode::tabs(&["b"]),
        ));
        assert!(squashed.validate().is_err());
    }

    #[test]
    fn closing_and_adding_panels_keeps_the_tree_tidy() {
        let layout = world();
        let closed = layout.without(&PanelId::new("world.outliner")).unwrap();
        closed.validate().unwrap();
        assert!(!closed.contains("world.outliner"));
        assert!(matches!(closed.root, DockNode::Split { fraction, .. } if fraction == 0.75));
        let back = closed.with_panel(
            PanelId::new("world.outliner"),
            Some(&PanelId::new("core.inspector")),
        );
        back.validate().unwrap();
        assert!(back.contains("world.outliner"));
        let only = Layout::new(DockNode::tabs(&["a"]));
        assert!(only.without(&PanelId::new("a")).is_none());

        let mut nudged = layout.clone();
        if let DockNode::Split { fraction, .. } = &mut nudged.root {
            *fraction += 0.001;
        }
        assert!(nudged.same_as(&layout));
        assert_ne!(nudged, layout);
        if let DockNode::Split { fraction, .. } = &mut nudged.root {
            *fraction += 0.05;
        }
        assert!(!nudged.same_as(&layout));
    }
}
