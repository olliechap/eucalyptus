//! Docked workspaces: a page's panels in tabs and splits the person can drag, split, tab and
//! close, kept per person in `studio.json`.
//!
//! The layout is stored in the shell's own format ([`Layout`] in `mer_editor_core`) and
//! converted to `egui_dock` here, at the edge, so a saved layout survives a toolkit change
//! (EDSHELL-D3). Only this file names `egui_dock`. A panel in a saved layout that the studio no
//! longer has is kept and drawn as a placeholder.

use std::collections::BTreeMap;

use egui::{Id, Ui, WidgetText};
use egui_dock::{
    AllowedSplits, DockArea, DockState, Node, NodeIndex, Split, TabIndex, TabViewer, Tree,
};
use mer_editor_core::{Axis, DockNode, Layout, Panel, PanelCtx, PanelId, Requested};

use crate::icons::Icon;
use crate::studio::{Command, Studio};
use crate::theme::size;
use crate::widgets::{self, Tone};

/// The panels the World page can show, with their titles.
pub const WORLD_PANELS: [(&str, &str); 7] = [
    ("world.viewport", "Viewport"),
    ("world.outliner", "Outliner"),
    ("core.inspector", "Inspector"),
    ("core.content", "Content"),
    ("core.log", "Output log"),
    ("core.cvars", "Cvars"),
    ("core.history", "Edit history"),
];

/// A page's layout before the person changes it. `None` for pages without docked panels.
pub fn default_layout(page: &str) -> Option<Layout> {
    (page == "world").then(|| {
        Layout::new(DockNode::split(
            Axis::Horizontal,
            0.19,
            DockNode::tabs(&["world.outliner"]),
            DockNode::split(
                Axis::Horizontal,
                0.66,
                DockNode::split(
                    Axis::Vertical,
                    0.66,
                    DockNode::tabs(&["world.viewport"]),
                    DockNode::tabs(&["core.content", "core.log", "core.history"]),
                ),
                DockNode::tabs(&["core.inspector", "core.cvars"]),
            ),
        ))
    })
}

/// The open docks and plugin panel instances.
#[derive(Default)]
pub struct Docks {
    states: BTreeMap<String, DockState<PanelId>>,
    /// Plugin panels, created when first shown.
    instances: BTreeMap<PanelId, Box<dyn Panel>>,
}

/// A panel's title: a studio panel's, a plugin panel's, or its id.
fn title(studio: &Studio, panel: &PanelId) -> String {
    WORLD_PANELS
        .iter()
        .find(|(id, _)| *id == panel.as_str())
        .map(|(_, title)| title.to_string())
        .or_else(|| {
            studio
                .editing
                .core
                .panels
                .desc(panel.as_str())
                .map(|desc| desc.title.clone())
        })
        .unwrap_or_else(|| panel.to_string())
}

/// The first leaf's tabs, which an `egui_dock` split needs before it can place the rest.
fn leftmost(node: &DockNode) -> Vec<PanelId> {
    match node {
        DockNode::Tabs { panels, .. } => panels.clone(),
        DockNode::Split { first, .. } => leftmost(first),
    }
}

fn build(tree: &mut Tree<PanelId>, at: NodeIndex, node: &DockNode) {
    match node {
        DockNode::Tabs { panels, active } => {
            if let Ok(leaf) = tree.leaf_mut(at) {
                leaf.tabs = panels.clone();
                leaf.active = TabIndex((*active).min(panels.len().saturating_sub(1)));
            }
        }
        DockNode::Split {
            axis,
            fraction,
            first,
            second,
        } => {
            if let Ok(leaf) = tree.leaf_mut(at) {
                leaf.tabs = leftmost(first);
                leaf.active = TabIndex(0);
            }
            let split = match axis {
                Axis::Horizontal => Split::Right,
                Axis::Vertical => Split::Below,
            };
            let [a, b] = tree.split(
                at,
                split,
                fraction.clamp(0.05, 0.95),
                Node::leaf_with(leftmost(second)),
            );
            build(tree, a, first);
            build(tree, b, second);
        }
    }
}

/// A layout as an `egui_dock` state. The layout must be valid.
pub fn to_dock(layout: &Layout) -> DockState<PanelId> {
    let mut state = DockState::new(leftmost(&layout.root));
    build(state.main_surface_mut(), NodeIndex::root(), &layout.root);
    state
}

fn read(tree: &Tree<PanelId>, at: NodeIndex) -> Option<DockNode> {
    if at.0 >= tree.len() {
        return None;
    }
    match &tree[at] {
        Node::Empty => None,
        Node::Leaf(leaf) if leaf.tabs.is_empty() => None,
        Node::Leaf(leaf) => Some(DockNode::Tabs {
            panels: leaf.tabs.clone(),
            active: leaf.active.0.min(leaf.tabs.len() - 1),
        }),
        Node::Horizontal(split) | Node::Vertical(split) => {
            let axis = if matches!(tree[at], Node::Horizontal(_)) {
                Axis::Horizontal
            } else {
                Axis::Vertical
            };
            match (read(tree, at.left()), read(tree, at.right())) {
                (Some(first), Some(second)) => Some(DockNode::split(
                    axis,
                    split.fraction.clamp(0.05, 0.95),
                    first,
                    second,
                )),
                (Some(only), None) | (None, Some(only)) => Some(only),
                (None, None) => None,
            }
        }
    }
}

/// An `egui_dock` state as a layout. `None` when every panel is closed.
pub fn from_dock(state: &DockState<PanelId>) -> Option<Layout> {
    read(state.main_surface(), NodeIndex::root()).map(Layout::new)
}

/// The page's layout: the person's saved one when it is valid, else the default.
fn layout_for(studio: &Studio, page: &str) -> Option<Layout> {
    studio
        .settings
        .layouts
        .get(page)
        .filter(|layout| layout.validate().is_ok())
        .cloned()
        .or_else(|| default_layout(page))
}

/// Puts a page's panels back where they started.
pub fn reset(studio: &mut Studio, page: &str) {
    studio.docks.states.remove(page);
    if studio.settings.layouts.remove(page).is_some() {
        studio.settings_changed(None);
    }
    tracing::info!(target: "mer.editor.layout", page, "Reset the layout");
}

/// Panels of the page's set that are closed, for the Panels menu.
pub fn closed(studio: &Studio, page: &str) -> Vec<(PanelId, String)> {
    let open: Vec<PanelId> = studio
        .docks
        .states
        .get(page)
        .map(|state| state.iter_all_tabs().map(|(_, tab)| tab.clone()).collect())
        .unwrap_or_default();
    let mut all: Vec<PanelId> = WORLD_PANELS
        .iter()
        .map(|(id, _)| PanelId::new(*id))
        .collect();
    all.extend(
        studio
            .editing
            .core
            .panels
            .descs()
            .map(|desc| desc.id.clone()),
    );
    all.into_iter()
        .filter(|id| !open.contains(id))
        .map(|id| {
            let name = title(studio, &id);
            (id, name)
        })
        .collect()
}

/// Opens a closed panel in the focused tab group.
pub fn open(studio: &mut Studio, page: &str, panel: PanelId) {
    if let Some(state) = studio.docks.states.get_mut(page) {
        if state.find_tab(&panel).is_none() {
            state.push_to_focused_leaf(panel);
        }
    }
}

/// Opens a panel and makes it the shown tab, for "Edit history" in the finder.
pub fn focus(studio: &mut Studio, page: &str, panel: &str) {
    let panel = PanelId::new(panel);
    if !studio.docks.states.contains_key(page) {
        if let Some(layout) = layout_for(studio, page) {
            studio
                .docks
                .states
                .insert(page.to_string(), to_dock(&layout));
        }
    }
    let Some(state) = studio.docks.states.get_mut(page) else {
        return;
    };
    match state.find_tab(&panel) {
        Some(path) => {
            let _ = state.set_active_tab(path);
        }
        None => state.push_to_focused_leaf(panel),
    }
}

fn style(ui: &Ui, studio: &Studio) -> egui_dock::Style {
    let p = studio.palette;
    let mut style = egui_dock::Style::from_egui(ui.style());
    style.main_surface_border_stroke = egui::Stroke::NONE;
    style.separator.width = 1.0;
    style.separator.extra = 6.0;
    style.separator.color_idle = p.border;
    style.separator.color_hovered = p.border_strong;
    style.separator.color_dragged = p.accent;
    style.tab_bar.bg_fill = p.canvas;
    style.tab_bar.hline_color = p.border;
    style.tab_bar.height = 30.0;
    style.tab.tab_body.bg_fill = p.surface;
    style.tab.tab_body.stroke = egui::Stroke::new(1.0, p.border);
    style.tab.tab_body.inner_margin = egui::Margin::same(10);
    style.tab.active.bg_fill = p.surface;
    style.tab.active.text_color = p.text;
    style.tab.active.outline_color = p.border;
    style.tab.focused.bg_fill = p.surface;
    style.tab.focused.text_color = p.text;
    style.tab.focused.outline_color = p.border;
    style.tab.inactive.bg_fill = p.canvas;
    style.tab.inactive.text_color = p.text3;
    style.tab.inactive.outline_color = egui::Color32::TRANSPARENT;
    style.tab.hovered.bg_fill = p.hover;
    style.tab.hovered.text_color = p.text2;
    style.tab.hline_below_active_tab_name = false;
    style.overlay.selection_color = p.accent.gamma_multiply(0.3);
    style
}

struct Viewer<'a> {
    studio: &'a mut Studio,
    instances: &'a mut BTreeMap<PanelId, Box<dyn Panel>>,
}

impl TabViewer for Viewer<'_> {
    type Tab = PanelId;

    fn id(&mut self, tab: &mut PanelId) -> Id {
        Id::new(("dock_tab", tab.as_str().to_string()))
    }

    fn title(&mut self, tab: &mut PanelId) -> WidgetText {
        title(self.studio, tab).into()
    }

    fn ui(&mut self, ui: &mut Ui, tab: &mut PanelId) {
        let studio = &mut *self.studio;
        match tab.as_str() {
            "world.viewport" => crate::pages::world::viewport(ui, studio),
            "world.outliner" => crate::pages::world::outliner(ui, studio),
            "core.inspector" => crate::panels::inspector::show(ui, studio),
            "core.content" => crate::panels::content::show(ui, studio),
            "core.log" => crate::panels::log::show(ui, studio),
            "core.cvars" => crate::panels::cvars::show(ui, studio),
            "core.history" => crate::panels::history::show(ui, studio),
            other => plugin_panel(ui, studio, self.instances, other),
        }
    }

    fn is_closeable(&self, tab: &PanelId) -> bool {
        tab.as_str() != "world.viewport"
    }

    fn allowed_in_windows(&self, _tab: &mut PanelId) -> bool {
        false
    }

    fn scroll_bars(&self, _tab: &PanelId) -> [bool; 2] {
        [false, false]
    }
}

/// A panel a plugin registered, drawn through the toolkit-free `PanelCtx`; or a placeholder
/// when no plugin has it.
fn plugin_panel(
    ui: &mut Ui,
    studio: &mut Studio,
    instances: &mut BTreeMap<PanelId, Box<dyn Panel>>,
    id: &str,
) {
    let key = PanelId::new(id);
    if !instances.contains_key(&key) {
        match studio.editing.core.panels.open(id) {
            Some(panel) => {
                instances.insert(key.clone(), panel);
            }
            None => {
                widgets::empty_state(
                    ui,
                    Icon::Layers,
                    "This panel is not loaded",
                    &format!(
                        "{id} came from a plugin the studio does not have now. The layout keeps its place; close the tab or reset the layout to remove it."
                    ),
                );
                return;
            }
        }
    }
    let Some(panel) = instances.get_mut(&key) else {
        return;
    };
    let selection = studio.editing.core.selection().clone();
    let theme = mer_editor_core::Theme {
        dark: studio.palette.dark,
        ..Default::default()
    };
    let mut ctx = PanelCtx::new(ui, &selection, &theme);
    panel.ui(&mut ctx);
    for request in ctx.take_requested() {
        match request {
            Requested::ById { id, args } => studio.run(Command::Edit(id, args)),
            Requested::Command(command) => studio.editing.queued.push(command),
        }
    }
}

/// Draws a page's docked panels in the rest of `ui`, and keeps the layout when it changes.
pub fn show(ui: &mut Ui, studio: &mut Studio, page: &str) {
    if !studio.docks.states.contains_key(page) {
        let Some(layout) = layout_for(studio, page) else {
            return;
        };
        studio
            .docks
            .states
            .insert(page.to_string(), to_dock(&layout));
    }
    let Some(mut state) = studio.docks.states.remove(page) else {
        return;
    };
    let mut instances = std::mem::take(&mut studio.docks.instances);
    let style = style(ui, studio);
    {
        let mut viewer = Viewer {
            studio,
            instances: &mut instances,
        };
        DockArea::new(&mut state)
            .id(Id::new(("dock", page.to_string())))
            .style(style)
            .show_close_buttons(true)
            .draggable_tabs(true)
            .show_add_buttons(false)
            .show_leaf_collapse_buttons(false)
            .show_leaf_close_all_buttons(false)
            .tab_context_menus(false)
            .allowed_splits(AllowedSplits::All)
            .show_inside(ui, &mut viewer);
    }
    studio.docks.instances = instances;
    // Keep the layout once a drag ends, not on every frame of it.
    let dragging = ui.ctx().input(|i| i.pointer.any_down());
    if !dragging {
        let layout = from_dock(&state);
        let saved = studio.settings.layouts.get(page);
        let changed = match (&layout, saved) {
            (Some(layout), Some(saved)) => !layout.same_as(saved),
            (Some(layout), None) => {
                !default_layout(page).is_some_and(|default| layout.same_as(&default))
            }
            (None, _) => false,
        };
        if changed {
            if let Some(layout) = layout {
                studio.settings.layouts.insert(page.to_string(), layout);
                studio.settings_changed(None);
            }
        }
    }
    if from_dock(&state).is_none() {
        // Every panel was closed: start again from the default rather than show nothing.
        studio.settings.layouts.remove(page);
    } else {
        studio.docks.states.insert(page.to_string(), state);
    }
}

/// The Panels menu: closed panels to open again, and Reset layout.
pub fn menu(ui: &mut Ui, studio: &mut Studio, page: &str) {
    let closed = closed(studio, page);
    let p = studio.palette;
    let response = widgets::button(ui, Tone::Secondary, Some(Icon::Layers), "Panels")
        .on_hover_text("Open a closed panel, or put every panel back where it started");
    egui::Popup::menu(&response).width(240.0).show(|ui| {
        ui.set_min_width(240.0);
        ui.spacing_mut().item_spacing.y = 2.0;
        widgets::section(ui, "CLOSED PANELS");
        ui.add_space(2.0);
        if closed.is_empty() {
            widgets::text(ui, "Every panel is open.", size::SMALL, p.text3);
        }
        for (id, name) in closed {
            if ui.button(format!("Open {name}")).clicked() {
                open(studio, page, id);
            }
        }
        ui.add_space(4.0);
        widgets::divider(ui);
        ui.add_space(4.0);
        if ui
            .button("Reset layout")
            .on_hover_text("Put every panel back where it started")
            .clicked()
        {
            studio.run(Command::Edit(
                "layout.reset".into(),
                serde_json::json!({"page": page}),
            ));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_survive_the_trip_through_egui_dock() {
        let layout = default_layout("world").unwrap();
        layout.validate().unwrap();
        let state = to_dock(&layout);
        assert_eq!(from_dock(&state), Some(layout.clone()));
        let tabs: Vec<&PanelId> = state.iter_all_tabs().map(|(_, tab)| tab).collect();
        assert_eq!(tabs.len(), WORLD_PANELS.len());
        // A closed tab leaves a tidy tree.
        let mut state = state;
        let path = state.find_tab(&PanelId::new("world.outliner")).unwrap();
        state.remove_tab(path);
        let closed = from_dock(&state).unwrap();
        closed.validate().unwrap();
        assert!(!closed.contains("world.outliner"));
        assert!(default_layout("home").is_none());
    }
}
