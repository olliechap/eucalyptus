//! Graphs: material, animation and script graphs on one canvas (graph tools, GRAPH-D1).
//!
//! The page holds open graph documents as tabs. The palette and problems sit on the left, the
//! canvas fills the page, and the preview and the selected node's details are the detail panel.
//! Every change is a `graph.*` command run after the frame, so it is one undo step under
//! `Ctrl Z` while the page is open.

mod canvas;
mod overlay;
mod preview;
pub(crate) mod requests;
mod values;

use std::collections::{BTreeMap, BTreeSet};

use egui::{pos2, vec2, Align2, Key, Modifiers, Rect, Sense, Ui, UiBuilder};
use euc_editor_graph::commands::NodeRef;
use euc_editor_graph::json::value_to_json;
use euc_editor_graph::palette::{self, UsageStats};
use euc_editor_graph::settings as keys;
use euc_editor_graph::{
    graph_document, EditOp, GraphDiagnostic, GraphDocs, GraphEdit, NodeDesc, NodeId, Severity,
};
use euc_reflect::settings::{Scope, SettingValue};
use euc_reflect::Value;
use serde_json::json;

use crate::icons::{self, Icon};
use crate::shell;
use crate::studio::{Command, Page, Studio};
use crate::theme::{self, size, Palette};
use crate::widgets::{self, Tone};

pub use canvas::ViewState;
use euc_editor_graph::request as requests_types;
use overlay::{draw_ghosts, tint_colour, Overlay, Tint};

/// The Graphs page's state.
pub struct State {
    /// The open documents: the shell store graph commands change.
    pub docs: GraphDocs,
    /// Open graphs, by project path, in tab order.
    pub tabs: Vec<String>,
    pub active: Option<String>,
    views: BTreeMap<String, ViewState>,
    /// The palette's search.
    pub filter: String,
    /// Favourites, recent picks and usage counts, from `.eucalyptus/graph_usage.ron`.
    usage: Option<UsageStats>,
    /// Draw what changed since the file was saved over the graph.
    pub show_changes: bool,
    pub(crate) overlay: Option<(String, u64, Overlay)>,
    /// Each node's description under it, for reviewers (`graph.documentation_mode`).
    pub documentation: bool,
    pub detail_hidden: bool,
    /// The material preview at the top of the detail panel.
    pub(crate) preview: preview::Panel,
    /// Explain and generate requests, and proposals waiting for review.
    pub(crate) requests: requests::Requests,
}

impl Default for State {
    fn default() -> Self {
        Self {
            docs: GraphDocs::new(None),
            tabs: Vec::new(),
            active: None,
            views: BTreeMap::new(),
            filter: String::new(),
            usage: None,
            show_changes: false,
            overlay: None,
            documentation: false,
            detail_hidden: false,
            preview: preview::Panel::default(),
            requests: requests::Requests::default(),
        }
    }
}

impl State {
    /// The view of an open graph.
    pub fn view(&mut self, asset: &str) -> &mut ViewState {
        self.views.entry(asset.to_string()).or_default()
    }
}

fn ensure_root(studio: &mut Studio) {
    if studio.graphs.docs.root() != Some(&studio.project.root) {
        let root = studio.project.root.clone();
        studio.graphs.docs.set_root(Some(root));
    }
}

/// Opens a graph file on the Graphs page.
pub fn open(studio: &mut Studio, path: &str) {
    ensure_root(studio);
    if let Err(error) = studio.graphs.docs.load(path) {
        studio.toast_failure(format!("{path} did not open as a graph. {error}"));
        return;
    }
    if !studio.graphs.tabs.iter().any(|tab| tab == path) {
        studio.graphs.tabs.push(path.to_string());
    }
    studio.graphs.active = Some(path.to_string());
    studio.graphs.detail_hidden = false;
    studio.page = Page::Graphs;
}

/// Gives `Ctrl Z` back to the studio's settings when another page shows.
pub fn release_focus(studio: &mut Studio) {
    if studio.editing.focus.as_str().starts_with("graph:") {
        studio.editing.focus = crate::editing::settings_document();
    }
}

pub fn has_detail(studio: &Studio) -> bool {
    studio.graphs.active.is_some() && !studio.graphs.detail_hidden
}

pub fn close_detail(studio: &mut Studio) {
    studio.graphs.detail_hidden = true;
}

/// A setting's value: the person's for Studio settings, the project's saved one otherwise,
/// else its default.
fn setting(studio: &Studio, key: &str) -> Option<SettingValue> {
    let declared = studio.project.settings.setting(key)?;
    let value = match declared.scope {
        Scope::Studio => crate::editing::studio_value(&studio.settings, key),
        _ => studio.project.saved_values(studio.game()).get(key).cloned(),
    };
    Some(value.unwrap_or_else(|| declared.default.clone()))
}

fn float_setting(studio: &Studio, key: &str, default: f64) -> f64 {
    setting(studio, key)
        .and_then(|v| v.as_f64())
        .unwrap_or(default)
}

fn load_usage(studio: &mut Studio) {
    if studio.graphs.usage.is_some() {
        return;
    }
    let text =
        std::fs::read_to_string(studio.project.root.join(UsageStats::FILE)).unwrap_or_default();
    studio.graphs.usage = Some(UsageStats::from_ron(&text));
}

/// Saves the usage record. Tests write nothing.
fn save_usage(studio: &Studio) {
    if cfg!(test) {
        return;
    }
    let Some(usage) = &studio.graphs.usage else {
        return;
    };
    let path = studio.project.root.join(UsageStats::FILE);
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(error) = std::fs::write(&path, usage.to_ron()) {
        tracing::warn!(target: "euc.editor", %error, "The graph palette's usage record was not saved");
    }
}

fn record_use(studio: &mut Studio, after: Option<&str>, kind: &str) {
    studio
        .graphs
        .usage
        .get_or_insert_with(UsageStats::default)
        .record(after, kind);
    save_usage(studio);
}

/// Runs a canvas edit now, so a refused link says why and an inserted conversion says what it
/// added.
fn run_edit(ctx: &egui::Context, studio: &mut Studio, asset: &str, edit: &GraphEdit) {
    match studio.edit_command(Some(ctx), edit) {
        Ok(invoked) => {
            let converted: Vec<NodeId> = invoked.result["conversions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|id| id.as_u64().map(NodeId))
                .collect();
            if let (Some(id), Ok(graph)) = (converted.first(), studio.graphs.docs.graph(asset)) {
                if let Some(node) = graph.doc.node(*id) {
                    studio.toast(format!(
                        "Linked through a {} node, since the pins' types differ",
                        graph.title(node)
                    ));
                }
            }
        }
        Err(error) => {
            let text = error.to_string();
            let text = text.split_once(": ").map_or(text.as_str(), |(_, why)| why);
            studio.toast_failure(upper_first(text));
        }
    }
}

fn upper_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn queue(studio: &mut Studio, edit: GraphEdit) {
    studio.editing.queued.push(Box::new(edit));
}

/// Writes the graph's file through the project, so a lock someone else holds stops it.
fn save(studio: &mut Studio, asset: &str) {
    let text = match studio.graphs.docs.export(asset) {
        Ok(text) => text,
        Err(error) => {
            studio.toast_failure(format!("{asset} was not saved. {error}"));
            return;
        }
    };
    match studio.project.write_file(asset, text.as_bytes()) {
        Ok(()) => {
            studio.graphs.docs.mark_saved(asset);
            studio.toast(format!("Saved {}", file_name(asset)));
        }
        Err(error) => studio.toast_failure(format!("{asset} was not saved. {error}")),
    }
}

fn close_tab(studio: &mut Studio, asset: &str) {
    if studio.graphs.docs.is_dirty(asset) {
        studio.toast(format!(
            "Closed {} without saving. Its edits stay in the edit history until the studio closes.",
            file_name(asset)
        ));
    }
    studio.graphs.docs.close(asset);
    studio.graphs.views.remove(asset);
    let at = studio.graphs.tabs.iter().position(|tab| tab == asset);
    studio.graphs.tabs.retain(|tab| tab != asset);
    if studio.graphs.active.as_deref() == Some(asset) {
        studio.graphs.active = at
            .and_then(|at| studio.graphs.tabs.get(at.saturating_sub(1)))
            .or(studio.graphs.tabs.first())
            .cloned();
    }
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

fn stem(path: &str) -> &str {
    let name = file_name(path);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

pub fn show(ui: &mut Ui, studio: &mut Studio) {
    ensure_root(studio);
    load_usage(studio);
    let active =
        studio.graphs.active.clone().filter(|asset| {
            studio.graphs.tabs.contains(asset) && studio.graphs.docs.is_open(asset)
        });
    let Some(asset) = active else {
        studio.graphs.active = None;
        release_focus(studio);
        return empty(ui, studio);
    };
    studio.editing.focus = graph_document(&asset);
    let root = studio.project.root.clone();
    studio.graphs.requests.refresh(&root, false);
    let proposal = studio.graphs.requests.of_proposal(&asset).cloned();
    if ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::S)) {
        save(studio, &asset);
    }
    let refreshed = {
        let docs = &studio.graphs.docs;
        let view = studio.graphs.views.entry(asset.clone()).or_default();
        view.refresh(docs, &asset)
    };
    let dirty = studio.graphs.docs.is_dirty(&asset);
    let (domain, problems) = studio
        .graphs
        .views
        .get(&asset)
        .and_then(|v| v.cache.as_ref())
        .map_or((String::new(), 0), |c| {
            (
                c.graph.doc.domain.title().to_string(),
                c.diagnostics
                    .iter()
                    .filter(|d| d.severity != Severity::Info)
                    .count(),
            )
        });
    update_overlay(studio, &asset, proposal.as_ref());
    let subtitle = {
        let mut parts = match &proposal {
            Some(request) => vec![
                format!("Proposed by task #{}", request.record.task),
                format!("for {}", request.record.asset),
            ],
            None => vec![format!("{domain} graph"), asset.clone()],
        };
        if dirty {
            parts.push("not saved".into());
        }
        if let Some((_, _, overlay)) = &studio.graphs.overlay {
            let (added, removed, changed) = overlay.counts();
            let since = if proposal.is_some() {
                "against the graph now"
            } else {
                "since saved"
            };
            parts.push(if overlay.is_empty() {
                format!("no changes {since}")
            } else {
                format!("{added} added, {removed} removed, {changed} changed {since}")
            });
        }
        parts.join(" · ")
    };
    let mut do_save = false;
    let mut validate = false;
    let mut lay_out = false;
    let mut decide = None;
    let title = match &proposal {
        Some(request) => format!("Proposal for {}", stem(&request.record.asset)),
        None => stem(&asset).to_string(),
    };
    shell::header(ui, &title, &subtitle, |ui| {
        if proposal.is_some() {
            if widgets::button(ui, Tone::Primary, Some(Icon::Check), "Apply")
                .on_hover_text("Apply these changes to the graph as one undo step. Edits made to it since the request stay.")
                .clicked()
            {
                decide = Some(true);
            }
            if widgets::button(ui, Tone::Secondary, None, "Discard")
                .on_hover_text("Put the proposal aside without changing the graph")
                .clicked()
            {
                decide = Some(false);
            }
        }
        let tone = if dirty {
            Tone::Primary
        } else {
            Tone::Secondary
        };
        if ui
            .add_enabled_ui(dirty, |ui| widgets::button(ui, tone, None, "Save"))
            .inner
            .on_hover_text("Write the graph to its file (Ctrl S)")
            .clicked()
        {
            do_save = true;
        }
        if widgets::button(ui, Tone::Secondary, Some(Icon::Check), "Validate")
            .on_hover_text("Check the graph with its domain's rules")
            .clicked()
        {
            validate = true;
        }
        if widgets::button(ui, Tone::Secondary, Some(Icon::Layers), "Lay out")
            .on_hover_text("Arrange the selected nodes, or the whole graph when two or fewer are selected, so wires cross less")
            .clicked()
        {
            lay_out = true;
        }
        if proposal.is_none()
            && widgets::chip(ui, "Changes", studio.graphs.show_changes)
                .on_hover_text("Draw what changed since the file was saved over the graph")
                .clicked()
        {
            studio.graphs.show_changes = !studio.graphs.show_changes;
        }
        if widgets::chip(ui, "Descriptions", studio.graphs.documentation)
            .on_hover_text("Show each node's description under it, for reviewers")
            .clicked()
        {
            studio.graphs.documentation = !studio.graphs.documentation;
        }
    });
    if do_save {
        save(studio, &asset);
    }
    if lay_out {
        arrange(ui.ctx(), studio, &asset);
    }
    match decide {
        Some(true) => return requests::apply(ui.ctx(), studio, &asset),
        Some(false) => return requests::discard(studio, &asset),
        None => {}
    }
    if validate {
        if problems == 0 {
            studio.toast("No problems found");
        } else {
            studio.toast(format!(
                "{problems} {} in this graph. They are listed under Problems.",
                if problems == 1 { "problem" } else { "problems" }
            ));
        }
    }
    tabs(ui, studio);
    ui.add_space(6.0);

    let body = ui.available_rect_before_wrap();
    let left = Rect::from_min_max(
        body.min + vec2(20.0, 0.0),
        pos2(body.left() + 248.0, body.bottom() - 16.0),
    );
    let canvas_rect = Rect::from_min_max(
        pos2(left.right() + 12.0, body.top()),
        body.max - vec2(20.0, 16.0),
    );
    if let Err(error) = refreshed {
        let mut child = ui.new_child(UiBuilder::new().max_rect(canvas_rect));
        widgets::empty_state(&mut child, Icon::Branch, "This graph did not open", &error);
        ui.allocate_rect(body, Sense::hover());
        return;
    }
    let mut child = ui.new_child(UiBuilder::new().max_rect(left));
    sidebar(&mut child, studio, &asset);
    let mut child = ui.new_child(UiBuilder::new().max_rect(canvas_rect));
    draw_canvas(&mut child, studio, &asset);
    ui.allocate_rect(body, Sense::hover());
}

/// Lays out the shown graph, or the selection when more than two nodes are selected, with the
/// `graph.autolayout_sweeps` passes.
pub(crate) fn arrange(ctx: &egui::Context, studio: &mut Studio, asset: &str) {
    let sweeps = float_setting(studio, keys::AUTOLAYOUT_SWEEPS, 24.0).clamp(1.0, 100.0) as u32;
    let (graph, nodes) = {
        let view = studio.graphs.view(asset);
        let selected: Vec<NodeId> = view.selection.iter().copied().collect();
        let nodes = (selected.len() > 2).then_some(selected);
        (view.graph.clone(), nodes)
    };
    let mut command = euc_editor_graph::commands::LayOut::new(asset, graph, sweeps);
    let whole = nodes.is_none();
    command.nodes = nodes;
    match studio.edit_command(Some(ctx), &command) {
        Ok(_) => {
            // Frame the new positions, not this frame's cached ones.
            let docs = &studio.graphs.docs;
            let view = studio.graphs.views.entry(asset.to_string()).or_default();
            let _ = view.refresh(docs, asset);
            if whole {
                view.frame_all = true;
            }
        }
        Err(error) => studio.toast_failure(format!("The graph was not laid out. {error}")),
    }
}

/// The changes drawn over the graph: since its file was saved, or, for a proposal, against
/// the graph it proposes changes to.
fn update_overlay(studio: &mut Studio, asset: &str, proposal: Option<&requests_types::Request>) {
    if proposal.is_none() && !studio.graphs.show_changes {
        studio.graphs.overlay = None;
        return;
    }
    let target = proposal.map(|r| r.record.asset.clone());
    let mut generation = studio.graphs.docs.generation(asset);
    if let Some(target) = &target {
        let _ = studio.graphs.docs.load(target);
        generation = generation.wrapping_add(studio.graphs.docs.generation(target) << 32);
    }
    if studio
        .graphs
        .overlay
        .as_ref()
        .is_some_and(|(known, at, _)| known == asset && *at == generation)
    {
        return;
    }
    let before = match &target {
        Some(target) => studio.graphs.docs.graph(target).ok(),
        None => studio
            .graphs
            .docs
            .saved(asset)
            .and_then(|value| euc_editor_graph::Graph::from_value(asset, &value).ok()),
    };
    let now = studio.graphs.docs.graph(asset).ok();
    studio.graphs.overlay = match (before, now) {
        (Some(before), Some(now)) => Some((
            asset.to_string(),
            generation,
            Overlay::between(&before, &now),
        )),
        _ => None,
    };
}

fn tabs(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let mut pick = None;
    let mut close = None;
    ui.horizontal(|ui| {
        ui.add_space(20.0);
        for tab in &studio.graphs.tabs {
            let active = studio.graphs.active.as_deref() == Some(tab);
            let dirty = studio.graphs.docs.is_dirty(tab);
            let name = match studio.graphs.requests.of_proposal(tab) {
                Some(request) => format!("Proposal #{}", request.record.task),
                None => file_name(tab).to_string(),
            };
            let label = if dirty { format!("{name} •") } else { name };
            if widgets::chip(ui, &label, active)
                .on_hover_text(tab.as_str())
                .clicked()
            {
                pick = Some(tab.clone());
            }
            let (rect, response) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::click());
            let colour = if response.hovered() { p.text } else { p.text3 };
            icons::paint(ui.painter(), rect.shrink(3.0), Icon::Close, colour);
            if response.on_hover_text("Close").clicked() {
                close = Some(tab.clone());
            }
            ui.add_space(6.0);
        }
    });
    if let Some(tab) = pick {
        studio.graphs.active = Some(tab);
    }
    if let Some(tab) = close {
        close_tab(studio, &tab);
    }
}

/// The palette and the problems list.
fn sidebar(ui: &mut Ui, studio: &mut Studio, asset: &str) {
    let p = studio.palette;
    let Some(view) = studio.graphs.views.get(asset) else {
        return;
    };
    let Some(cache) = view.cache.as_ref() else {
        return;
    };
    let descs: Vec<NodeDesc> = cache
        .graph
        .palette(&cache.subgraph)
        .into_iter()
        .cloned()
        .collect();
    let diagnostics: Vec<GraphDiagnostic> = cache.diagnostics.clone();
    let titles: BTreeMap<NodeId, String> = cache
        .graph
        .doc
        .nodes
        .iter()
        .map(|n| (n.id, cache.graph.title(n)))
        .collect();
    let centre = view.view.visible([800.0, 600.0]).center();
    let subgraph = cache.subgraph.clone();

    let total = ui.available_height();
    let problems_height = if diagnostics.is_empty() {
        72.0
    } else {
        (total * 0.34).clamp(120.0, 260.0)
    };
    widgets::search_field(
        ui,
        &mut studio.graphs.filter,
        "Search nodes",
        ui.available_width(),
    );
    ui.add_space(6.0);
    let usage = studio.graphs.usage.clone().unwrap_or_default();
    let refs: Vec<&NodeDesc> = descs.iter().collect();
    let mut add: Option<String> = None;
    let mut star: Option<String> = None;
    egui::ScrollArea::vertical()
        .id_salt("graph-palette")
        .max_height((ui.available_height() - problems_height).max(80.0))
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let filter = studio.graphs.filter.trim().to_string();
            let mut row = |ui: &mut Ui, desc: &NodeDesc| {
                let favourite = usage.favourites.contains(&desc.kind);
                if let Some(kind) = palette_row(ui, desc, favourite, &p, &mut star) {
                    add = Some(kind);
                }
            };
            if filter.is_empty() {
                let lists = [
                    (
                        "Favourites",
                        usage.favourites.iter().cloned().collect::<Vec<_>>(),
                    ),
                    ("Recent", usage.recents.iter().take(5).cloned().collect()),
                ];
                for (title, kinds) in lists {
                    let shown: Vec<&NodeDesc> = kinds
                        .iter()
                        .filter_map(|kind| descs.iter().find(|d| &d.kind == kind))
                        .collect();
                    if shown.is_empty() {
                        continue;
                    }
                    widgets::section(ui, title);
                    for desc in shown {
                        row(ui, desc);
                    }
                    ui.add_space(6.0);
                }
                let mut groups: BTreeMap<String, Vec<&NodeDesc>> = BTreeMap::new();
                for desc in &descs {
                    let group = desc
                        .category
                        .first()
                        .cloned()
                        .unwrap_or_else(|| "Other".into());
                    groups.entry(group).or_default().push(desc);
                }
                for (group, mut list) in groups {
                    list.sort_by(|a, b| a.title.cmp(&b.title));
                    widgets::section(ui, &group);
                    for desc in list {
                        row(ui, desc);
                    }
                    ui.add_space(6.0);
                }
            } else {
                let hits = palette::search(
                    &refs,
                    &filter,
                    &palette::Context {
                        favourites: Some(&usage.favourites),
                        recents: &usage.recents,
                        usage: Some(&usage),
                        after: None,
                    },
                );
                if hits.is_empty() {
                    widgets::text(ui, "No node kind matches.", size::SMALL, p.text3);
                }
                for hit in hits {
                    if let Some(desc) = descs.iter().find(|d| d.kind == hit.kind) {
                        row(ui, desc);
                    }
                }
            }
        });
    if let Some(kind) = star {
        let usage = studio.graphs.usage.get_or_insert_with(UsageStats::default);
        usage.toggle_favourite(&kind);
        save_usage(studio);
    }
    if let Some(kind) = add {
        if let Some(desc) = descs.iter().find(|d| d.kind == kind) {
            record_use(studio, None, &kind);
            queue(
                studio,
                GraphEdit::new(
                    asset,
                    vec![EditOp::AddNode {
                        kind: kind.clone(),
                        pos: [centre[0] - 80.0, centre[1] - 30.0],
                        graph: subgraph.clone(),
                        params: None,
                        name: None,
                    }],
                )
                .labelled(format!("Add {}", desc.title)),
            );
        }
    }

    ui.add_space(8.0);
    widgets::divider(ui);
    ui.add_space(8.0);
    let label = if diagnostics.is_empty() {
        "Problems".to_string()
    } else {
        format!("Problems · {}", diagnostics.len())
    };
    widgets::section(ui, &label);
    if diagnostics.is_empty() {
        widgets::text(ui, "No problems.", size::SMALL, p.text3);
        return;
    }
    let mut reveal = None;
    egui::ScrollArea::vertical()
        .id_salt("graph-problems")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            for diagnostic in &diagnostics {
                let colour = match diagnostic.severity {
                    Severity::Error => p.danger,
                    Severity::Warning => p.review,
                    Severity::Info => p.text3,
                };
                let title = diagnostic
                    .node
                    .and_then(|id| titles.get(&id))
                    .cloned()
                    .unwrap_or_else(|| "Graph".into());
                let galley = ui.painter().layout(
                    diagnostic.message.clone(),
                    theme::body(size::SMALL),
                    p.text2,
                    ui.available_width() - 24.0,
                );
                let height = galley.size().y + 26.0;
                let (rect, response) = widgets::row(ui, height, false);
                ui.painter()
                    .circle_filled(rect.left_top() + vec2(10.0, 13.0), 3.5, colour);
                ui.painter().text(
                    rect.left_top() + vec2(20.0, 5.0),
                    Align2::LEFT_TOP,
                    &title,
                    theme::strong(size::SMALL),
                    p.text,
                );
                ui.painter()
                    .galley(rect.left_top() + vec2(20.0, 22.0), galley, p.text2);
                if response.on_hover_text("Show the node").clicked() {
                    reveal = diagnostic.node;
                }
            }
        });
    if let Some(id) = reveal {
        if let Some(view) = studio.graphs.views.get_mut(asset) {
            view.reveal(id);
        }
    }
}

/// One palette entry: click adds the node in the middle of the view, drag drops it where
/// it lands, right click stars it.
fn palette_row(
    ui: &mut Ui,
    desc: &NodeDesc,
    favourite: bool,
    p: &Palette,
    star: &mut Option<String>,
) -> Option<String> {
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click_and_drag());
    if response.hovered() || response.dragged() {
        ui.painter()
            .rect_filled(rect, theme::radius::CONTROL, p.hover);
    }
    let colour = egui::Color32::from_rgb(desc.colour[0], desc.colour[1], desc.colour[2]);
    ui.painter()
        .circle_filled(rect.left_center() + vec2(10.0, 0.0), 4.0, colour);
    widgets::paint_truncated_centered(
        ui.painter(),
        rect.left_center() + vec2(22.0, 0.0),
        &desc.title,
        theme::body(size::SMALL + 0.5),
        p.text,
        rect.width() - 44.0,
    );
    if favourite {
        ui.painter().text(
            rect.right_center() - vec2(8.0, 0.0),
            Align2::RIGHT_CENTER,
            "★",
            theme::body(size::SMALL),
            p.review,
        );
    }
    response.dnd_set_drag_payload(desc.kind.clone());
    let mut hover = desc.docs.clone();
    if hover.is_empty() {
        hover = desc.title.clone();
    }
    let response = response
        .on_hover_text(format!(
            "{hover}\n\nClick to add, or drag onto the canvas. Right click to star."
        ))
        .on_hover_cursor(egui::CursorIcon::Grab);
    response.context_menu(|ui| {
        let label = if favourite {
            "Remove from favourites"
        } else {
            "Add to favourites"
        };
        if ui.button(label).clicked() {
            *star = Some(desc.kind.clone());
            ui.close();
        }
    });
    response.clicked().then(|| desc.kind.clone())
}

fn draw_canvas(ui: &mut Ui, studio: &mut Studio, asset: &str) {
    let lod = float_setting(studio, keys::LOD_ZOOM_THRESHOLD, 0.35) as f32;
    let max_wires = float_setting(studio, keys::MAX_VISIBLE_WIRES, 20_000.0).max(1.0) as usize;
    let usage = studio.graphs.usage.clone().unwrap_or_default();
    let overlay = studio
        .graphs
        .overlay
        .as_ref()
        .filter(|(known, _, _)| known == asset)
        .map(|(_, _, overlay)| overlay.clone());
    let documentation = studio.graphs.documentation;
    let Some(view) = studio.graphs.views.get_mut(asset) else {
        return;
    };
    let ctx = canvas::CanvasCtx {
        asset,
        lod,
        max_wires,
        documentation,
        favourites: &usage.favourites,
        recents: &usage.recents,
        usage: Some(&usage),
        overlay: overlay.as_ref(),
    };
    let actions = canvas::show(ui, view, &ctx);
    for action in actions {
        match action {
            canvas::Action::Edit(edit) => run_edit(ui.ctx(), studio, asset, &edit),
            canvas::Action::Failure(why) => studio.toast_failure(upper_first(&why)),
            canvas::Action::Copy(text) => {
                ui.ctx().copy_text(text);
                studio.toast("Copied nodes");
            }
            canvas::Action::Select(ids) => {
                let items: Vec<serde_json::Value> = ids
                    .iter()
                    .map(|id| json!({"kind": "graph_node", "graph": asset, "node": id.0}))
                    .collect();
                studio.run(Command::Edit(
                    "selection.set".into(),
                    json!({"items": items}),
                ));
            }
            canvas::Action::Used { after, kind } => record_use(studio, after.as_deref(), &kind),
        }
    }
}

/// No graph open: the graph files in the project, to open one.
fn empty(ui: &mut Ui, studio: &mut Studio) {
    let p = studio.palette;
    let files: Vec<String> = studio
        .project
        .assets
        .iter()
        .filter(|a| euc_editor_graph::is_graph_path(&a.path))
        .map(|a| a.path.clone())
        .collect();
    shell::header(
        ui,
        "Graphs",
        &format!(
            "{} graph {} in the project.",
            files.len(),
            if files.len() == 1 { "file" } else { "files" }
        ),
        |ui| {
            if widgets::icon_button(ui, Icon::Refresh, "Scan again").clicked() {
                studio.project.refresh_assets();
            }
        },
    );
    if files.is_empty() {
        let kinds: Vec<String> = euc_editor_graph::registered()
            .iter()
            .flat_map(|a| a.extensions().iter().map(|e| format!(".{e}")))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        widgets::empty_state(
            ui,
            Icon::Branch,
            "No graphs yet",
            &format!(
                "Material, animation and script graphs open here. Open one from the Content page, or add a graph file ({}) to the project.",
                kinds.join(", ")
            ),
        );
        return;
    }
    let mut open_path = None;
    egui::Frame::new()
        .inner_margin(egui::Margin {
            left: 28,
            right: 20,
            top: 0,
            bottom: 0,
        })
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt("graph-files")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    for path in &files {
                        let (rect, response) = widgets::row(ui, 40.0, false);
                        let icon = Rect::from_center_size(
                            rect.left_center() + vec2(18.0, 0.0),
                            vec2(16.0, 16.0),
                        );
                        icons::paint(ui.painter(), icon, Icon::Branch, p.text2);
                        ui.painter().text(
                            rect.left_center() + vec2(38.0, -7.0),
                            Align2::LEFT_CENTER,
                            file_name(path),
                            theme::strong(size::BODY - 0.5),
                            p.text,
                        );
                        ui.painter().text(
                            rect.left_center() + vec2(38.0, 9.0),
                            Align2::LEFT_CENTER,
                            path,
                            theme::body(size::TINY),
                            p.text3,
                        );
                        if response.on_hover_text("Open in the graph editor").clicked() {
                            open_path = Some(path.clone());
                        }
                    }
                });
        });
    if let Some(path) = open_path {
        open(studio, &path);
    }
}

/// The detail panel: the preview, then what is selected.
pub fn detail(ui: &mut Ui, studio: &mut Studio) {
    let Some(asset) = studio.graphs.active.clone() else {
        return;
    };
    let p = studio.palette;
    let Some(view) = studio.graphs.views.get(&asset) else {
        return;
    };
    let Some(cache) = view.cache.as_ref() else {
        return;
    };
    let graph = cache.graph.clone();
    let generation = cache.generation;
    let subgraph = cache.subgraph.clone();
    let diagnostics = cache.diagnostics.clone();
    let selection: Vec<NodeId> = view.selection.iter().copied().collect();
    let selected_link = view.selected_link.clone();
    let changes = studio
        .graphs
        .overlay
        .as_ref()
        .filter(|(known, _, _)| *known == asset)
        .map(|(_, _, overlay)| overlay.changes.clone())
        .unwrap_or_default();
    if crate::pages::detail_header(ui, "Preview and details", &graph.subgraph_title(&subgraph)) {
        studio.graphs.detail_hidden = true;
        return;
    }
    let proposal = studio.graphs.requests.of_proposal(&asset).cloned();
    preview(ui, studio, &asset, generation, &graph);
    ui.add_space(12.0);
    let mut edits = Vec::new();
    let mut requests = std::mem::take(&mut studio.graphs.requests);
    let mut asked = None;
    egui::ScrollArea::vertical()
        .id_salt("graph-detail")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            match (selection.as_slice(), &selected_link) {
                ([id], _) => {
                    if let Some(node) = graph.doc.node(*id) {
                        let changes = changes.get(id).map(Vec::as_slice);
                        node_details(
                            ui,
                            &graph,
                            node,
                            &diagnostics,
                            changes,
                            &asset,
                            &mut edits,
                            &p,
                        );
                    } else if let Some(comment) = graph.doc.comments.iter().find(|c| c.id == *id) {
                        widgets::section(ui, "Comment");
                        let mut text = comment.text.clone();
                        if widgets::text_box(ui, &mut text, "What this group does", 3).changed() {
                            edits.push(
                                GraphEdit::new(
                                    &asset,
                                    vec![EditOp::Comment {
                                        id: Some(comment.id),
                                        text: Some(text),
                                        rect: None,
                                        graph: comment.graph.clone(),
                                    }],
                                )
                                .labelled("Edit comment")
                                .merging(&["comment", &comment.id.to_string()]),
                            );
                        }
                    }
                }
                ([], Some(link)) => {
                    widgets::section(ui, "Link");
                    let end = |pin: &euc_editor_graph::PinRef| {
                        let title = graph
                            .doc
                            .node(pin.node)
                            .map_or("?".into(), |n| graph.title(n));
                        format!("{title}.{}", pin.pin)
                    };
                    widgets::fact(ui, "From", &end(&link.from));
                    widgets::fact(ui, "To", &end(&link.to));
                    if let Some(doc_link) = graph.doc.links.iter().find(|l| l.matches(link)) {
                        if !matches!(doc_link.params, Value::Unit) {
                            ui.add_space(6.0);
                            let mut params = doc_link.params.clone();
                            if values::edit(
                                ui,
                                egui::Id::new(("graph-link", link.to_string())),
                                "params",
                                &mut params,
                                &[],
                            ) {
                                edits.push(
                                    GraphEdit::new(
                                        &asset,
                                        vec![EditOp::SetLink {
                                            from: NodeRef::Id(link.from.node),
                                            from_pin: link.from.pin.clone(),
                                            to: NodeRef::Id(link.to.node),
                                            to_pin: link.to.pin.clone(),
                                            params: value_to_json(&params),
                                        }],
                                    )
                                    .labelled("Set transition")
                                    .merging(&["link", &link.to_string()]),
                                );
                            }
                        }
                    }
                }
                ([], None) => graph_facts(ui, &graph, &asset, &diagnostics, &mut edits, &p),
                (many, _) => {
                    widgets::section(ui, "Selection");
                    widgets::text(
                        ui,
                        &format!("{} items selected.", many.len()),
                        size::BODY,
                        p.text2,
                    );
                    ui.add_space(8.0);
                    if widgets::button(ui, Tone::Secondary, None, "Delete").clicked() {
                        edits.push(
                            GraphEdit::new(
                                &asset,
                                vec![EditOp::Remove {
                                    nodes: many.iter().map(|id| NodeRef::Id(*id)).collect(),
                                }],
                            )
                            .labelled("Delete"),
                        );
                    }
                }
            }
            ui.add_space(18.0);
            match &proposal {
                Some(request) => proposal_facts(ui, request, &p),
                None => asked = requests::section(ui, &mut requests, &asset, &selection, &p),
            }
        });
    studio.graphs.requests = requests;
    for edit in edits {
        queue(studio, edit);
    }
    if let Some(action) = asked {
        requests::act(studio, &asset, &selection, action);
    }
}

/// What a proposal is and what its buttons do.
fn proposal_facts(ui: &mut Ui, request: &requests_types::Request, p: &Palette) {
    widgets::section(ui, "Proposal");
    widgets::fact(ui, "For", &request.record.asset);
    widgets::fact(ui, "Task", &format!("#{}", request.record.task));
    if !request.record.ask.is_empty() {
        widgets::fact(ui, "Asked", &request.record.ask);
    }
    ui.add_space(6.0);
    widgets::paragraph(
        ui,
        "Your agent's graph, drawn as changes to the graph as it is now: added nodes are green, changed ones amber, removed ones dashed red. Nothing changes until you press Apply, which is one undo step. You can edit the proposal first.",
        p.text3,
    );
}

/// The preview area. Domains with a preview fill it in their own module.
/// The preview panel; a shape picked there is saved as the person's setting.
fn preview(
    ui: &mut Ui,
    studio: &mut Studio,
    asset: &str,
    generation: u64,
    graph: &euc_editor_graph::Graph,
) {
    let shape = setting(studio, SHAPE)
        .and_then(|v| v.as_str().map(str::to_string))
        .unwrap_or_default();
    let debounce = float_setting(studio, DEBOUNCE, 150.0).max(0.0);
    let debounce = std::time::Duration::from_millis(debounce as u64);
    let picked = preview::show(
        ui,
        &mut studio.graphs.preview,
        asset,
        generation,
        graph,
        &shape,
        debounce,
    );
    if let Some(shape) = picked {
        let args = json!({"key": SHAPE, "value": shape, "label": "Set material preview shape"});
        if let Err(error) = studio.edit(Some(ui.ctx()), "settings.set", args) {
            studio.toast_failure(format!("The preview shape was not saved. {error}"));
        }
    }
}

const SHAPE: &str = keys::PREVIEW_MATERIAL_SHAPE;
const DEBOUNCE: &str = keys::PREVIEW_DEBOUNCE_MS;

#[allow(clippy::too_many_arguments)]
fn node_details(
    ui: &mut Ui,
    graph: &euc_editor_graph::Graph,
    node: &euc_editor_graph::DocNode,
    diagnostics: &[GraphDiagnostic],
    changes: Option<&[String]>,
    asset: &str,
    edits: &mut Vec<GraphEdit>,
    p: &Palette,
) {
    let title = graph.title(node);
    let desc = graph.desc(&node.kind);
    widgets::strong(ui, &title, size::HEADING);
    widgets::text(ui, &node.kind, size::TINY, p.text3);
    if let Some(desc) = &desc {
        if !desc.docs.is_empty() {
            ui.add_space(4.0);
            widgets::paragraph(ui, &desc.docs, p.text2);
        }
    }
    let mine: Vec<&GraphDiagnostic> = diagnostics
        .iter()
        .filter(|d| d.node == Some(node.id))
        .collect();
    if let Some(changes) = changes.filter(|c| !c.is_empty()) {
        ui.add_space(10.0);
        widgets::section(ui, "Changed since saved");
        for line in changes {
            widgets::text(ui, line, size::SMALL, p.review);
        }
    }
    if !mine.is_empty() {
        ui.add_space(8.0);
        for diagnostic in mine {
            let colour = if diagnostic.severity == Severity::Error {
                p.danger
            } else {
                p.review
            };
            widgets::text(ui, &diagnostic.message, size::SMALL, colour);
        }
    }
    let set = |path: String, value: &Value, label: String| {
        GraphEdit::new(
            asset,
            vec![EditOp::SetValue {
                node: NodeRef::Id(node.id),
                path: path.clone(),
                value: value_to_json(value),
            }],
        )
        .labelled(label)
        .merging(&[&node.id.to_string(), &path])
    };
    if let Value::Struct { fields, .. } = &node.params {
        if !fields.is_empty() {
            ui.add_space(10.0);
            widgets::section(ui, "Settings");
            for (name, value) in fields {
                let mut value = value.clone();
                let choices = graph.adapter().param_choices(&graph.doc, node, name);
                let mut changed = false;
                ui.horizontal(|ui| {
                    ui.add_sized(
                        vec2(96.0, 22.0),
                        egui::Label::new(
                            egui::RichText::new(name.replace('_', " "))
                                .color(p.text2)
                                .size(size::SMALL),
                        )
                        .truncate(),
                    );
                    changed = values::edit(
                        ui,
                        egui::Id::new(("graph-param", node.id.0, name.as_str())),
                        name,
                        &mut value,
                        &choices,
                    );
                });
                if changed {
                    edits.push(set(
                        format!("/params/{name}"),
                        &value,
                        format!("Set {title} {}", name.replace('_', " ")),
                    ));
                }
            }
        }
    }
    // Values for inputs nothing is linked to.
    let pins = graph.pins(node);
    let open_inputs: Vec<_> = pins
        .inputs
        .iter()
        .filter(|pin| pin.default.is_some())
        .filter(|pin| {
            !graph
                .doc
                .links
                .iter()
                .any(|l| l.to == node.id && l.to_pin == pin.name)
        })
        .collect();
    if !open_inputs.is_empty() {
        ui.add_space(10.0);
        widgets::section(ui, "Inputs");
        for pin in open_inputs {
            let mut value = node
                .defaults
                .field(&pin.name)
                .cloned()
                .or_else(|| pin.default.clone())
                .unwrap_or(Value::Unit);
            let mut changed = false;
            ui.horizontal(|ui| {
                ui.add_sized(
                    vec2(96.0, 22.0),
                    egui::Label::new(
                        egui::RichText::new(pin.name.replace('_', " "))
                            .color(p.text2)
                            .size(size::SMALL),
                    )
                    .truncate(),
                );
                changed = values::edit(
                    ui,
                    egui::Id::new(("graph-default", node.id.0, pin.name.as_str())),
                    &pin.name,
                    &mut value,
                    &[],
                );
            });
            if changed {
                edits.push(set(
                    format!("/defaults/{}", pin.name),
                    &value,
                    format!("Set {title} {}", pin.name.replace('_', " ")),
                ));
            }
        }
    }
    let linked = graph
        .doc
        .links
        .iter()
        .filter(|l| l.to == node.id || l.from == node.id)
        .count();
    ui.add_space(10.0);
    widgets::section(ui, "Note");
    let mut note = node.comment.clone();
    if widgets::text_box(ui, &mut note, "A note shown above the node", 2).changed() {
        edits.push(set(
            "/comment".into(),
            &Value::Str(note),
            format!("Edit {title} note"),
        ));
    }
    ui.add_space(10.0);
    widgets::fact(ui, "Id", &node.id.to_string());
    widgets::fact(ui, "Links", &linked.to_string());
}

/// The defaults of the graph's named values: every list in the graph's own sections whose
/// items have a `name` and a `default`, such as a material's parameters and static switches.
/// A change is a `set_extra` edit; a drag is one undo step.
fn named_defaults(
    ui: &mut Ui,
    graph: &euc_editor_graph::Graph,
    asset: &str,
    edits: &mut Vec<GraphEdit>,
    p: &Palette,
) {
    let Value::Struct { fields, .. } = &graph.doc.extra else {
        return;
    };
    for (section, items) in fields {
        let Value::List(items) = items else {
            continue;
        };
        let named: Vec<(usize, &str, &Value, bool)> = items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| {
                let Value::Str(name) = item.field("name")? else {
                    return None;
                };
                let colour = item.field("ty").is_some_and(
                    |ty| matches!(ty, Value::Str(ty) if ty.eq_ignore_ascii_case("color")),
                );
                Some((i, name.as_str(), item.field("default")?, colour))
            })
            .collect();
        if named.is_empty() {
            continue;
        }
        ui.add_space(10.0);
        widgets::section(ui, &upper_first(&section.replace('_', " ")));
        for (i, name, default, colour) in named {
            // A serde enum reads as a struct with one field, the variant: edit what it holds.
            let (path, mut value) = match default {
                Value::Struct { fields, .. } if fields.len() == 1 => (
                    format!("/{section}/{i}/default/{}", fields[0].0),
                    fields[0].1.clone(),
                ),
                // A unit variant, such as an event parameter, has no value to set.
                Value::Str(kind) => {
                    widgets::fact(ui, &name.replace('_', " "), kind);
                    continue;
                }
                other => (format!("/{section}/{i}/default"), other.clone()),
            };
            let mut changed = false;
            ui.horizontal(|ui| {
                ui.add_sized(
                    vec2(96.0, 22.0),
                    egui::Label::new(
                        egui::RichText::new(name.replace('_', " "))
                            .color(p.text2)
                            .size(size::SMALL),
                    )
                    .truncate(),
                );
                let hint = if colour { "colour" } else { name };
                changed = values::edit(
                    ui,
                    egui::Id::new(("graph-default", asset, path.as_str())),
                    hint,
                    &mut value,
                    &[],
                );
            });
            if changed {
                edits.push(
                    GraphEdit::new(
                        asset,
                        vec![EditOp::SetExtra {
                            path: path.clone(),
                            value: value_to_json(&value),
                        }],
                    )
                    .labelled(format!("Set {} default", name.replace('_', " ")))
                    .merging(&["extra", &path]),
                );
            }
        }
    }
}

fn graph_facts(
    ui: &mut Ui,
    graph: &euc_editor_graph::Graph,
    asset: &str,
    diagnostics: &[GraphDiagnostic],
    edits: &mut Vec<GraphEdit>,
    p: &Palette,
) {
    widgets::section(ui, "Graph");
    widgets::fact(ui, "Kind", graph.doc.domain.title());
    widgets::fact(ui, "File", asset);
    widgets::fact(ui, "Nodes", &graph.doc.nodes.len().to_string());
    widgets::fact(ui, "Links", &graph.doc.links.len().to_string());
    if !graph.doc.subgraphs.is_empty() {
        widgets::fact(ui, "Subgraphs", &graph.doc.subgraphs.len().to_string());
    }
    let errors = diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .count();
    widgets::fact(ui, "Errors", &errors.to_string());
    named_defaults(ui, graph, asset, edits, p);
    ui.add_space(10.0);
    widgets::paragraph(
        ui,
        "Select a node to edit it. Drag from a pin to connect, right click or Tab to add a node, C to box the selection in a comment, F to frame.",
        p.text3,
    );
}
