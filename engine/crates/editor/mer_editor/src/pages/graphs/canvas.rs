//! The graph canvas: pan and zoom, nodes, pins and wires, selection, comments, reroutes, the
//! palette pop-up, connection checks while dragging and a minimap.
//!
//! The canvas never keeps a copy of the graph. It reads the open document from `GraphDocs`
//! into a cache keyed by the document's change counter, and every change it makes is a
//! `graph.*` command the page runs after the frame, so each is one undo step.

use std::collections::BTreeSet;

use egui::{
    pos2, vec2, Align2, Color32, CornerRadius, CursorIcon, Key, Modifiers, PointerButton, Pos2,
    Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, UiBuilder,
};
use mer_editor_graph::geometry::{self, near_wire, wire, Layouts, NodeShape, Rect2, View};
use mer_editor_graph::palette::{self, UsageStats};
use mer_editor_graph::{
    clipboard, Compat, CompatCache, DocNode, EditOp, Graph, GraphDiagnostic, GraphDocs, GraphEdit,
    GraphStyle, Link, NodeDesc, NodeId, PinDir, PinRef, PinShape, PinType, Severity, REROUTE, TOP,
};

use crate::theme::{self, size, Palette};
use crate::widgets;

/// How far from a pin, in screen points, a press still hits it.
const PIN_HIT: f32 = 9.0;
/// The minimap's size.
const MINIMAP: egui::Vec2 = vec2(176.0, 116.0);

/// The open document as the canvas reads it, rebuilt when the document changes.
pub struct Cache {
    pub generation: u64,
    pub subgraph: String,
    pub graph: Graph,
    pub layouts: Layouts,
    pub diagnostics: Vec<GraphDiagnostic>,
}

impl Cache {
    pub fn errors_on(&self, id: NodeId) -> impl Iterator<Item = &GraphDiagnostic> {
        self.diagnostics.iter().filter(move |d| d.node == Some(id))
    }
}

#[derive(Clone, Debug, Default)]
enum Drag {
    #[default]
    None,
    Nodes {
        ids: Vec<NodeId>,
        start: [f32; 2],
        offset: [f32; 2],
    },
    Wire {
        from: PinRef,
    },
    Marquee {
        start: [f32; 2],
        now: [f32; 2],
    },
    Comment {
        id: NodeId,
        resize: bool,
        start: [f32; 2],
        offset: [f32; 2],
        inside: Vec<NodeId>,
    },
}

/// The palette that opens on the canvas: right click, Tab, or a wire dropped on nothing.
#[derive(Clone, Debug)]
pub struct Popup {
    /// Where new nodes go, in graph space.
    pub at: [f32; 2],
    pub screen: Pos2,
    /// The pin a wire was dragged from: the list shows kinds that fit it, and links the new
    /// node to it.
    pub from: Option<PinRef>,
    pub query: String,
    pub selected: usize,
    pub focused: bool,
}

/// One open graph's view: pan and zoom, the subgraph shown, the selection and what the
/// pointer is doing.
pub struct ViewState {
    pub view: View,
    /// The subgraph shown; [`TOP`] for the top graph.
    pub graph: String,
    /// Selected nodes and comment boxes.
    pub selection: BTreeSet<NodeId>,
    pub selected_link: Option<Link>,
    pub cache: Option<Cache>,
    pub popup: Option<Popup>,
    /// Frame the graph at the next draw.
    pub frame_all: bool,
    pub frame_selection: bool,
    drag: Drag,
    compat: CompatCache,
    sent_selection: BTreeSet<NodeId>,
    /// Where the canvas was drawn last frame, on screen.
    pub screen: Rect,
}

impl Default for ViewState {
    fn default() -> Self {
        Self {
            view: View::default(),
            graph: TOP.into(),
            selection: BTreeSet::new(),
            selected_link: None,
            cache: None,
            popup: None,
            frame_all: true,
            frame_selection: false,
            drag: Drag::None,
            compat: CompatCache::default(),
            sent_selection: BTreeSet::new(),
            screen: Rect::NOTHING,
        }
    }
}

impl ViewState {
    /// Rebuilds the cache when the document changed. Validation runs here, once per change.
    pub fn refresh(&mut self, docs: &GraphDocs, asset: &str) -> Result<(), String> {
        let generation = docs.generation(asset);
        let fresh = self
            .cache
            .as_ref()
            .is_some_and(|c| c.generation == generation && c.subgraph == self.graph);
        if fresh {
            return Ok(());
        }
        let graph = docs.graph(asset).map_err(|e| e.to_string())?;
        if self.graph != TOP && !graph.doc.subgraphs.iter().any(|s| s.id == self.graph) {
            self.graph = TOP.into();
        }
        let ids = graph.doc.used_ids();
        self.selection.retain(|id| ids.contains(&id.0));
        if let Some(link) = &self.selected_link {
            if graph.doc.link_index(link).is_none() {
                self.selected_link = None;
            }
        }
        let layouts = Layouts::of(&graph, &self.graph);
        let diagnostics = graph.validate_all();
        self.cache = Some(Cache {
            generation,
            subgraph: self.graph.clone(),
            graph,
            layouts,
            diagnostics,
        });
        Ok(())
    }

    /// Shows a subgraph, such as a state machine.
    pub fn enter(&mut self, graph: &str) {
        self.graph = graph.to_string();
        self.selection.clear();
        self.selected_link = None;
        self.cache = None;
        self.frame_all = true;
    }

    /// Where a pin sits on screen, as of the last frame.
    pub fn pin_on_screen(&self, pin: &PinRef) -> Option<Pos2> {
        let at = self
            .cache
            .as_ref()?
            .layouts
            .get(pin.node)?
            .pin(pin.dir, &pin.pin)?;
        Some(to_pos(
            self.view
                .to_screen(at, [self.screen.min.x, self.screen.min.y]),
        ))
    }

    /// Selects one node and frames it.
    pub fn reveal(&mut self, id: NodeId) {
        if let Some(cache) = &self.cache {
            if let Some(node) = cache.graph.doc.node(id) {
                if node.graph != self.graph {
                    let graph = node.graph.clone();
                    self.enter(&graph);
                }
            }
        }
        self.selection = BTreeSet::from([id]);
        self.frame_selection = true;
    }
}

/// What drawing the canvas asks the page to do.
pub enum Action {
    Edit(GraphEdit),
    Failure(String),
    Copy(String),
    /// Mirror the selection into the shell's selection.
    Select(Vec<NodeId>),
    /// A node kind was added, after a node of another kind when a wire led to it.
    Used {
        after: Option<String>,
        kind: String,
    },
}

/// Settings and page state the canvas reads.
pub struct CanvasCtx<'a> {
    pub asset: &'a str,
    /// `graph.lod_zoom_threshold`.
    pub lod: f32,
    /// `graph.max_visible_wires`.
    pub max_wires: usize,
    /// `graph.documentation_mode`.
    pub documentation: bool,
    pub favourites: &'a BTreeSet<String>,
    pub recents: &'a [String],
    pub usage: Option<&'a UsageStats>,
    /// Node tints for a diff overlay: added, removed (ghosts drawn) and changed.
    pub overlay: Option<&'a super::Overlay>,
}

fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

fn to_pos(p: [f32; 2]) -> Pos2 {
    pos2(p[0], p[1])
}

fn arr(p: Pos2) -> [f32; 2] {
    [p.x, p.y]
}

struct Xf {
    view: View,
    origin: [f32; 2],
}

impl Xf {
    fn s(&self, p: [f32; 2]) -> Pos2 {
        to_pos(self.view.to_screen(p, self.origin))
    }

    fn g(&self, p: Pos2) -> [f32; 2] {
        self.view.to_graph(arr(p), self.origin)
    }

    fn rect(&self, r: &Rect2) -> Rect {
        Rect::from_min_max(self.s([r.x, r.y]), self.s([r.right(), r.bottom()]))
    }

    fn z(&self, v: f32) -> f32 {
        v * self.view.zoom
    }
}

/// Paints a pin's shape. Colour and shape always go together.
pub fn paint_pin(
    painter: &egui::Painter,
    at: Pos2,
    r: f32,
    ty: &PinType,
    linked: bool,
    p: &Palette,
) {
    let colour = rgb(ty.colour());
    let fill = if linked { colour } else { p.surface };
    let stroke = Stroke::new((r * 0.35).clamp(1.0, 2.0), colour);
    match ty.shape() {
        PinShape::Circle => {
            painter.circle(at, r, fill, stroke);
        }
        PinShape::Ring => {
            painter.circle(at, r, p.surface, stroke);
            painter.circle_filled(at, r * 0.45, colour);
        }
        PinShape::Square => {
            let rect = Rect::from_center_size(at, vec2(r * 1.8, r * 1.8));
            painter.rect(rect, 1, fill, stroke, StrokeKind::Middle);
        }
        PinShape::Triangle => {
            let points = vec![
                at + vec2(-r * 0.8, -r),
                at + vec2(r, 0.0),
                at + vec2(-r * 0.8, r),
            ];
            painter.add(Shape::convex_polygon(points, fill, stroke));
        }
        PinShape::Diamond => {
            let points = vec![
                at + vec2(0.0, -r * 1.1),
                at + vec2(r * 1.1, 0.0),
                at + vec2(0.0, r * 1.1),
                at + vec2(-r * 1.1, 0.0),
            ];
            painter.add(Shape::convex_polygon(points, fill, stroke));
        }
    }
}

fn pin_type(cache: &Cache, pin: &PinRef) -> PinType {
    cache.graph.pin(pin).map_or(PinType::Any, |desc| desc.ty)
}

fn hit_comment(cache: &Cache, subgraph: &str, p: [f32; 2], zoom: f32) -> Option<(NodeId, bool)> {
    let header = 26.0 / zoom.max(0.2);
    for comment in cache.graph.doc.comments.iter().rev() {
        if comment.graph != subgraph {
            continue;
        }
        let [x, y, w, h] = comment.rect;
        let handle = 14.0 / zoom.max(0.2);
        if (p[0] - (x + w)).abs() <= handle && (p[1] - (y + h)).abs() <= handle {
            return Some((comment.id, true));
        }
        if p[0] >= x && p[0] <= x + w && p[1] >= y && p[1] <= y + header.min(h) {
            return Some((comment.id, false));
        }
    }
    None
}

fn hit_link(cache: &Cache, p: [f32; 2], tolerance: f32) -> Option<Link> {
    let style = cache.graph.doc.graph_domain(&cache.subgraph).style();
    for link in cache.graph.doc.links.iter().rev() {
        let (Some(a), Some(b)) = (cache.layouts.get(link.from), cache.layouts.get(link.to)) else {
            continue;
        };
        let hit = match style {
            GraphStyle::StateMachine => {
                let (from, to) = state_arrow(a, b, has_reverse(cache, link.from, link.to));
                segment_hit(from, to, p, tolerance)
            }
            GraphStyle::Dataflow => {
                let (Some(from), Some(to)) = (
                    a.pin(PinDir::Out, &link.from_pin),
                    b.pin(PinDir::In, &link.to_pin),
                ) else {
                    continue;
                };
                near_wire(from, to, p, tolerance)
            }
        };
        if hit {
            return Some(link.link());
        }
    }
    None
}

fn segment_hit(a: [f32; 2], b: [f32; 2], p: [f32; 2], tolerance: f32) -> bool {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = dx * dx + dy * dy;
    let t = if len > 0.0 {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ((p[0] - a[0] - t * dx).powi(2) + (p[1] - a[1] - t * dy).powi(2)).sqrt() <= tolerance
}

fn has_reverse(cache: &Cache, from: NodeId, to: NodeId) -> bool {
    cache
        .graph
        .doc
        .links
        .iter()
        .any(|l| l.from == to && l.to == from)
}

/// Where a state machine transition's arrow runs: between the two boxes' edges, shifted
/// sideways when there is a transition back.
pub fn state_arrow(a: &NodeShape, b: &NodeShape, shifted: bool) -> ([f32; 2], [f32; 2]) {
    let (ca, cb) = (a.rect.center(), b.rect.center());
    let (dx, dy) = (cb[0] - ca[0], cb[1] - ca[1]);
    let len = (dx * dx + dy * dy).sqrt().max(1.0);
    let (nx, ny) = (dx / len, dy / len);
    let shift = if shifted { 8.0 } else { 0.0 };
    let (sx, sy) = (-ny * shift, nx * shift);
    let edge = |r: &Rect2, c: [f32; 2], dir: f32| {
        // Distance from the centre to the box edge along the direction.
        let tx = if nx.abs() > 1e-4 {
            r.w * 0.5 / nx.abs()
        } else {
            f32::MAX
        };
        let ty = if ny.abs() > 1e-4 {
            r.h * 0.5 / ny.abs()
        } else {
            f32::MAX
        };
        let t = tx.min(ty);
        [c[0] + nx * t * dir + sx, c[1] + ny * t * dir + sy]
    };
    (edge(&a.rect, ca, 1.0), edge(&b.rect, cb, -1.0))
}

/// The kinds the pop-up offers: all of the subgraph's, or those with a pin that fits `from`.
fn offered<'a>(cache: &'a Cache, from: Option<&PinRef>) -> Vec<&'a NodeDesc> {
    let graph = &cache.graph;
    let domain = graph.doc.graph_domain(&cache.subgraph);
    let mut descs = graph.palette(&cache.subgraph);
    if let Some(from) = from {
        let ty = pin_type(cache, from);
        descs.retain(|desc| match from.dir {
            PinDir::Out => desc
                .inputs
                .iter()
                .any(|pin| graph.adapter().compat(domain, &ty, &pin.ty).allowed()),
            PinDir::In => desc
                .outputs
                .iter()
                .any(|pin| graph.adapter().compat(domain, &pin.ty, &ty).allowed()),
        });
    }
    descs
}

/// The pin of a new `desc` node a wire from `from` links to.
fn fitting_pin(cache: &Cache, desc: &NodeDesc, from: &PinRef) -> Option<String> {
    let graph = &cache.graph;
    let domain = graph.doc.graph_domain(&cache.subgraph);
    let ty = pin_type(cache, from);
    let ok = |c: Compat| matches!(c, Compat::Ok);
    let fits = |c: Compat| c.allowed();
    match from.dir {
        PinDir::Out => desc
            .inputs
            .iter()
            .find(|pin| ok(graph.adapter().compat(domain, &ty, &pin.ty)))
            .or_else(|| {
                desc.inputs
                    .iter()
                    .find(|pin| fits(graph.adapter().compat(domain, &ty, &pin.ty)))
            })
            .map(|pin| pin.name.clone()),
        PinDir::In => desc
            .outputs
            .iter()
            .find(|pin| ok(graph.adapter().compat(domain, &pin.ty, &ty)))
            .or_else(|| {
                desc.outputs
                    .iter()
                    .find(|pin| fits(graph.adapter().compat(domain, &pin.ty, &ty)))
            })
            .map(|pin| pin.name.clone()),
    }
}

/// The edit that adds `desc` at the pop-up's point, linked to the pin a wire came from.
fn add_from_popup(cache: &Cache, popup: &Popup, desc: &NodeDesc, asset: &str) -> GraphEdit {
    let mut at = popup.at;
    if popup.from.as_ref().is_some_and(|f| f.dir == PinDir::In) {
        // Coming from an input: put the new node to the left of the point.
        let probe = DocNode::new(NodeId(0), desc.kind.clone(), [0.0, 0.0]);
        let width = geometry::node_shape(&cache.graph, &probe).rect.w;
        at[0] -= width;
    }
    at[1] -= geometry::HEADER * 0.5;
    let mut ops = vec![EditOp::AddNode {
        kind: desc.kind.clone(),
        pos: at,
        graph: cache.subgraph.clone(),
        params: None,
        name: Some("new".into()),
    }];
    if let Some(from) = &popup.from {
        if let Some(pin) = fitting_pin(cache, desc, from) {
            let new = mer_editor_graph::commands::NodeRef::Name("new".into());
            let old = mer_editor_graph::commands::NodeRef::Id(from.node);
            ops.push(match from.dir {
                PinDir::Out => EditOp::Link {
                    from: old,
                    from_pin: from.pin.clone(),
                    to: new,
                    to_pin: pin,
                },
                PinDir::In => EditOp::Link {
                    from: new,
                    from_pin: pin,
                    to: old,
                    to_pin: from.pin.clone(),
                },
            });
        }
    }
    GraphEdit::new(asset, ops).labelled(format!("Add {}", desc.title))
}

fn add_at(cache: &Cache, kind: &str, at: [f32; 2], asset: &str) -> Option<GraphEdit> {
    let desc = cache.graph.desc(kind)?;
    Some(
        GraphEdit::new(
            asset,
            vec![EditOp::AddNode {
                kind: kind.to_string(),
                pos: at,
                graph: cache.subgraph.clone(),
                params: None,
                name: None,
            }],
        )
        .labelled(format!("Add {}", desc.title)),
    )
}

/// Draws the canvas in the space left in `ui` and handles its input.
pub fn show(ui: &mut Ui, state: &mut ViewState, ctx: &CanvasCtx<'_>) -> Vec<Action> {
    let mut actions = Vec::new();
    let p = theme::palette(ui.ctx());
    let rect = ui.available_rect_before_wrap();
    state.screen = rect;
    let response = ui.allocate_rect(rect, Sense::click_and_drag());
    let Some(cache) = state.cache.take() else {
        return actions;
    };
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(theme::radius::CARD), p.raised);
    let size = [rect.width(), rect.height()];

    if state.frame_all || state.frame_selection {
        let target = if state.frame_selection {
            state
                .selection
                .iter()
                .filter_map(|id| cache.layouts.get(*id).map(|s| s.rect))
                .reduce(|a, b| a.union(&b))
        } else {
            None
        }
        .or_else(|| cache.layouts.bounds());
        if let Some(bounds) = target {
            let mut framed = View::framing(&bounds, size);
            if state.frame_selection {
                framed.zoom = framed.zoom.min(1.0);
                framed = View {
                    pan: [
                        size[0] * 0.5 / framed.zoom - bounds.center()[0],
                        size[1] * 0.5 / framed.zoom - bounds.center()[1],
                    ],
                    ..framed
                };
            }
            state.view = framed;
        }
        state.frame_all = false;
        state.frame_selection = false;
    }

    let origin = [rect.min.x, rect.min.y];
    let pointer = ui.input(|i| i.pointer.hover_pos());
    let modifiers = ui.input(|i| i.modifiers);
    let minimap_rect =
        Rect::from_min_size(rect.right_bottom() - MINIMAP - vec2(12.0, 12.0), MINIMAP);

    // Zoom with the wheel or a pinch, around the pointer.
    if response.hovered() && state.popup.is_none() {
        let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
        let factor = pinch * (scroll.y * 0.0018).exp();
        if (factor - 1.0).abs() > 1e-4 {
            if let Some(at) = pointer {
                state.view.zoom_at(factor, arr(at), origin);
            }
        }
    }
    // Pan with the middle or right button.
    if response.dragged_by(PointerButton::Middle) || response.dragged_by(PointerButton::Secondary) {
        let delta = response.drag_delta();
        state.view.pan[0] += delta.x / state.view.zoom;
        state.view.pan[1] += delta.y / state.view.zoom;
    }
    let xf = Xf {
        view: state.view,
        origin,
    };
    let lod = state.view.zoom < ctx.lod;
    let style = cache.graph.doc.graph_domain(&cache.subgraph).style();
    let pin_radius = PIN_HIT / state.view.zoom;

    // Pointer presses.
    let press = ui.input(|i| i.pointer.press_origin());
    if response.drag_started_by(PointerButton::Primary) {
        if let Some(at) = press.filter(|at| !minimap_rect.contains(*at)) {
            let g = xf.g(at);
            if let Some(pin) = (!lod)
                .then(|| cache.layouts.hit_pin(g, pin_radius))
                .flatten()
                .filter(|pin| {
                    // A reroute's body moves it; only its edge starts a wire.
                    cache.layouts.get(pin.node).is_none_or(|s| !s.reroute) || modifiers.alt
                })
            {
                state.drag = Drag::Wire { from: pin };
            } else if let Some(id) = cache.layouts.hit_node(g) {
                if !state.selection.contains(&id) {
                    if !(modifiers.shift || modifiers.command) {
                        state.selection.clear();
                    }
                    state.selection.insert(id);
                }
                let ids: Vec<NodeId> = state
                    .selection
                    .iter()
                    .copied()
                    .filter(|id| cache.graph.doc.node(*id).is_some())
                    .collect();
                state.drag = Drag::Nodes {
                    ids,
                    start: g,
                    offset: [0.0, 0.0],
                };
            } else if let Some((id, resize)) =
                hit_comment(&cache, &cache.subgraph, g, state.view.zoom)
            {
                let inside = cache
                    .graph
                    .doc
                    .comments
                    .iter()
                    .find(|c| c.id == id)
                    .map(|c| {
                        let r = Rect2::new(c.rect[0], c.rect[1], c.rect[2], c.rect[3]);
                        cache
                            .layouts
                            .shapes
                            .iter()
                            .filter(|s| {
                                r.contains([s.rect.x, s.rect.y])
                                    && r.contains([s.rect.right(), s.rect.bottom()])
                            })
                            .map(|s| s.id)
                            .collect()
                    })
                    .unwrap_or_default();
                state.selection = BTreeSet::from([id]);
                state.drag = Drag::Comment {
                    id,
                    resize,
                    start: g,
                    offset: [0.0, 0.0],
                    inside,
                };
            } else {
                state.drag = Drag::Marquee { start: g, now: g };
            }
        }
    }
    if response.dragged_by(PointerButton::Primary) {
        if let Some(at) = pointer {
            let g = xf.g(at);
            match &mut state.drag {
                Drag::Nodes { start, offset, .. } | Drag::Comment { start, offset, .. } => {
                    *offset = [g[0] - start[0], g[1] - start[1]];
                }
                Drag::Marquee { now, .. } => *now = g,
                _ => {}
            }
        }
    }
    let released = response.drag_stopped_by(PointerButton::Primary)
        || (!ui.input(|i| i.pointer.primary_down()) && !matches!(state.drag, Drag::None));
    if released {
        let drag = std::mem::take(&mut state.drag);
        let g = pointer.map(|at| xf.g(at));
        match drag {
            Drag::Nodes { ids, offset, .. } if offset != [0.0, 0.0] => {
                let ops: Vec<EditOp> = ids
                    .iter()
                    .filter_map(|id| cache.graph.doc.node(*id))
                    .map(|node| EditOp::Move {
                        node: mer_editor_graph::commands::NodeRef::Id(node.id),
                        pos: [node.pos[0] + offset[0], node.pos[1] + offset[1]].map(f32::round),
                    })
                    .collect();
                if !ops.is_empty() {
                    let label = if ops.len() == 1 {
                        "Move node".to_string()
                    } else {
                        format!("Move {} nodes", ops.len())
                    };
                    actions.push(Action::Edit(GraphEdit::new(ctx.asset, ops).labelled(label)));
                }
            }
            Drag::Comment {
                id,
                resize,
                offset,
                inside,
                ..
            } if offset != [0.0, 0.0] => {
                if let Some(comment) = cache.graph.doc.comments.iter().find(|c| c.id == id) {
                    let mut rect = comment.rect;
                    let mut ops = Vec::new();
                    if resize {
                        rect[2] = (rect[2] + offset[0]).max(80.0);
                        rect[3] = (rect[3] + offset[1]).max(48.0);
                    } else {
                        rect[0] += offset[0];
                        rect[1] += offset[1];
                        for node in inside.iter().filter_map(|id| cache.graph.doc.node(*id)) {
                            ops.push(EditOp::Move {
                                node: mer_editor_graph::commands::NodeRef::Id(node.id),
                                pos: [node.pos[0] + offset[0], node.pos[1] + offset[1]],
                            });
                        }
                    }
                    ops.push(EditOp::Comment {
                        id: Some(id),
                        text: None,
                        rect: Some(rect.map(f32::round)),
                        graph: cache.subgraph.clone(),
                    });
                    let label = if resize {
                        "Resize comment"
                    } else {
                        "Move comment"
                    };
                    actions.push(Action::Edit(GraphEdit::new(ctx.asset, ops).labelled(label)));
                }
            }
            Drag::Marquee { start, now } => {
                let area = Rect2::from_corners(start, now);
                let mut hits: BTreeSet<NodeId> = cache.layouts.in_rect(&area).into_iter().collect();
                for comment in &cache.graph.doc.comments {
                    let r = Rect2::new(
                        comment.rect[0],
                        comment.rect[1],
                        comment.rect[2],
                        comment.rect[3],
                    );
                    if comment.graph == cache.subgraph
                        && area.contains([r.x, r.y])
                        && area.contains([r.right(), r.bottom()])
                    {
                        hits.insert(comment.id);
                    }
                }
                if modifiers.command {
                    for id in hits {
                        if !state.selection.remove(&id) {
                            state.selection.insert(id);
                        }
                    }
                } else if modifiers.shift {
                    state.selection.extend(hits);
                } else {
                    state.selection = hits;
                }
                state.selected_link = None;
            }
            Drag::Wire { from } => {
                let target = g.and_then(|g| cache.layouts.hit_pin(g, pin_radius));
                match target {
                    Some(to) if to.dir != from.dir => {
                        let (out, inp) = if from.dir == PinDir::Out {
                            (from, to)
                        } else {
                            (to, from)
                        };
                        match cache.graph.can_connect(&out, &inp) {
                            Compat::Incompatible(reason) => actions.push(Action::Failure(reason)),
                            _ => actions.push(Action::Edit(
                                GraphEdit::new(
                                    ctx.asset,
                                    vec![EditOp::Link {
                                        from: mer_editor_graph::commands::NodeRef::Id(out.node),
                                        from_pin: out.pin,
                                        to: mer_editor_graph::commands::NodeRef::Id(inp.node),
                                        to_pin: inp.pin,
                                    }],
                                )
                                .labelled("Connect"),
                            )),
                        }
                    }
                    Some(_) => actions.push(Action::Failure(
                        "Links go from an output to an input.".into(),
                    )),
                    None => {
                        if let (Some(g), Some(at)) = (g, pointer) {
                            if rect.contains(at) {
                                state.popup = Some(Popup {
                                    at: g,
                                    screen: at,
                                    from: Some(from),
                                    query: String::new(),
                                    selected: 0,
                                    focused: false,
                                });
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    // Clicks.
    if let Some(at) = pointer.filter(|at| !minimap_rect.contains(*at)) {
        let g = xf.g(at);
        if response.clicked() {
            state.popup = None;
            if let Some(pin) = (!lod)
                .then(|| cache.layouts.hit_pin(g, pin_radius))
                .flatten()
            {
                if modifiers.alt {
                    let ops: Vec<EditOp> = cache
                        .graph
                        .doc
                        .links
                        .iter()
                        .filter(|l| match pin.dir {
                            PinDir::In => l.to == pin.node && l.to_pin == pin.pin,
                            PinDir::Out => l.from == pin.node && l.from_pin == pin.pin,
                        })
                        .map(|l| unlink_op(&l.link()))
                        .collect();
                    if !ops.is_empty() {
                        actions.push(Action::Edit(
                            GraphEdit::new(ctx.asset, ops).labelled("Break links"),
                        ));
                    }
                }
            } else if let Some(id) = cache.layouts.hit_node(g) {
                if modifiers.command {
                    if !state.selection.remove(&id) {
                        state.selection.insert(id);
                    }
                } else if modifiers.shift {
                    state.selection.insert(id);
                } else {
                    state.selection = BTreeSet::from([id]);
                }
                state.selected_link = None;
            } else if let Some((id, _)) = hit_comment(&cache, &cache.subgraph, g, state.view.zoom) {
                state.selection = BTreeSet::from([id]);
                state.selected_link = None;
            } else if let Some(link) = hit_link(&cache, g, 5.0 / state.view.zoom) {
                if modifiers.alt {
                    actions.push(Action::Edit(
                        GraphEdit::new(ctx.asset, vec![unlink_op(&link)]).labelled("Disconnect"),
                    ));
                } else {
                    state.selection.clear();
                    state.selected_link = Some(link);
                }
            } else if !(modifiers.shift || modifiers.command) {
                state.selection.clear();
                state.selected_link = None;
            }
        }
        if response.double_clicked() {
            if let Some(id) = cache.layouts.hit_node(g) {
                if let Some(node) = cache.graph.doc.node(id) {
                    if let Some(sub) = cache.graph.adapter().opens(&cache.graph.doc, node) {
                        if !cache.graph.doc.subgraphs.iter().any(|s| s.id == sub.id) {
                            let label = format!("Add {}", sub.title);
                            actions.push(Action::Edit(
                                GraphEdit::new(
                                    ctx.asset,
                                    vec![EditOp::AddSubgraph { sub: sub.clone() }],
                                )
                                .labelled(label),
                            ));
                        }
                        state.enter(&sub.id);
                    }
                }
            } else if style == GraphStyle::Dataflow {
                if let Some(link) = hit_link(&cache, g, 5.0 / state.view.zoom) {
                    actions.push(Action::Edit(insert_reroute(&cache, &link, g, ctx.asset)));
                }
            }
        }
        if response.secondary_clicked() {
            state.popup = Some(Popup {
                at: g,
                screen: at,
                from: None,
                query: String::new(),
                selected: 0,
                focused: false,
            });
        }
    }

    // Palette entries dropped on the canvas.
    if let Some(kind) = response.dnd_release_payload::<String>() {
        if let Some(at) = pointer {
            if let Some(edit) = add_at(&cache, &kind, xf.g(at), ctx.asset) {
                actions.push(Action::Used {
                    after: None,
                    kind: kind.to_string(),
                });
                actions.push(Action::Edit(edit));
            }
        }
    }

    keys(
        ui,
        state,
        &cache,
        ctx,
        &response,
        pointer.map(|at| xf.g(at)),
        &mut actions,
    );

    // ---------- Drawing ----------
    let visible = state.view.visible(size).expand(40.0);
    if state.view.zoom > 0.35 {
        let step = 24.0;
        let dot = p.border_strong;
        let (x0, y0) = (
            (visible.x / step).floor() as i64,
            (visible.y / step).floor() as i64,
        );
        let (x1, y1) = (
            (visible.right() / step).ceil() as i64,
            (visible.bottom() / step).ceil() as i64,
        );
        if (x1 - x0) * (y1 - y0) < 12_000 {
            for gx in x0..=x1 {
                for gy in y0..=y1 {
                    painter.circle_filled(xf.s([gx as f32 * step, gy as f32 * step]), 0.9, dot);
                }
            }
        }
    }

    draw_comments(&painter, &xf, &cache, state, &p);
    let overlay = ctx.overlay;
    let wires_drawn = draw_links(&painter, &xf, &cache, state, ctx, &visible, &p);

    // Compatible targets while a wire is dragged.
    let dragging_from = match &state.drag {
        Drag::Wire { from } => Some(from.clone()),
        _ => None,
    };
    let targets = dragging_from.as_ref().map(|from| {
        state
            .compat
            .targets(&cache.graph, cache.generation, from)
            .clone()
    });

    let shown = cache.layouts.visible(&visible);
    for at in &shown {
        let shape = &cache.layouts.shapes[*at];
        let Some(node) = cache.graph.doc.node(shape.id) else {
            continue;
        };
        let moved = match &state.drag {
            Drag::Nodes { ids, offset, .. } if ids.contains(&shape.id) => *offset,
            Drag::Comment {
                inside,
                offset,
                resize: false,
                ..
            } if inside.contains(&shape.id) => *offset,
            _ => [0.0, 0.0],
        };
        draw_node(
            &painter,
            &xf,
            &cache,
            node,
            shape,
            moved,
            NodeLook {
                selected: state.selection.contains(&shape.id),
                lod,
                documentation: ctx.documentation,
                tint: overlay.and_then(|o| o.tint(shape.id)),
            },
            targets.as_ref(),
            &p,
        );
    }
    if let Some(overlay) = overlay {
        super::draw_ghosts(&painter, &xf_to_fn(&xf), overlay, &cache.subgraph, &p);
    }

    // The wire being dragged.
    if let (Some(from), Some(at)) = (&dragging_from, pointer) {
        if let Some(shape) = cache.layouts.get(from.node) {
            if let Some(start) = shape.pin(from.dir, &from.pin) {
                let ty = pin_type(&cache, from);
                let (a, b) = match from.dir {
                    PinDir::Out => (start, xf.g(at)),
                    PinDir::In => (xf.g(at), start),
                };
                paint_wire(&painter, &xf, a, b, rgb(ty.colour()), 2.0);
            }
        }
        // Say why a pin under the pointer does not fit.
        if let Some(pin) = cache.layouts.hit_pin(xf.g(at), pin_radius) {
            let key = pin.clone();
            if let Some(Compat::Incompatible(reason)) = targets.as_ref().and_then(|t| t.get(&key)) {
                tip(ui, rect, at, reason, &p);
            } else if let Some(Compat::Convert(kind)) = targets.as_ref().and_then(|t| t.get(&key)) {
                let title = cache.graph.desc(kind).map_or(kind.clone(), |d| d.title);
                tip(
                    ui,
                    rect,
                    at,
                    &format!("Adds a {title} node between them"),
                    &p,
                );
            }
        }
    }

    if let Drag::Marquee { start, now } = &state.drag {
        let area = Rect::from_two_pos(xf.s(*start), xf.s(*now));
        painter.rect(
            area,
            2,
            p.accent_soft,
            Stroke::new(1.0, p.accent),
            StrokeKind::Inside,
        );
    }

    // Hover help: a node's problems, a pin's type.
    if dragging_from.is_none() && state.popup.is_none() {
        if let Some(at) = pointer.filter(|at| rect.contains(*at)) {
            let g = xf.g(at);
            if let Some(pin) = (!lod)
                .then(|| cache.layouts.hit_pin(g, pin_radius))
                .flatten()
            {
                let ty = pin_type(&cache, &pin);
                tip(
                    ui,
                    rect,
                    at,
                    &format!("{}: {}", pin.pin.replace('_', " "), ty.name()),
                    &p,
                );
            } else if let Some(id) = cache.layouts.hit_node(g) {
                let messages: Vec<String> =
                    cache.errors_on(id).map(|d| d.message.clone()).collect();
                if !messages.is_empty() {
                    tip(ui, rect, at, &messages.join("\n"), &p);
                }
            }
        }
    }

    // Overlays: where you are, what is on the canvas, and the minimap.
    status(&painter, rect, &cache, state, wires_drawn, ctx, &p);
    breadcrumb(ui, rect, &cache, state, &p);
    minimap(ui, minimap_rect, &cache, state, size, &p);
    if response.hovered() {
        let cursor = match &state.drag {
            Drag::Nodes { .. } | Drag::Comment { .. } => CursorIcon::Grabbing,
            _ if ui.input(|i| i.pointer.button_down(PointerButton::Middle)) => CursorIcon::Grabbing,
            _ => CursorIcon::Default,
        };
        ui.ctx().set_cursor_icon(cursor);
    }

    popup(ui, state, &cache, ctx, &mut actions);

    if state.selection != state.sent_selection {
        state.sent_selection = state.selection.clone();
        actions.push(Action::Select(state.selection.iter().copied().collect()));
    }
    state.cache = Some(cache);
    actions
}

fn xf_to_fn(xf: &Xf) -> impl Fn([f32; 2]) -> Pos2 + '_ {
    move |p| xf.s(p)
}

fn unlink_op(link: &Link) -> EditOp {
    EditOp::Unlink {
        from: mer_editor_graph::commands::NodeRef::Id(link.from.node),
        from_pin: link.from.pin.clone(),
        to: mer_editor_graph::commands::NodeRef::Id(link.to.node),
        to_pin: link.to.pin.clone(),
    }
}

/// Puts a reroute point on a wire, as one edit.
fn insert_reroute(cache: &Cache, link: &Link, at: [f32; 2], asset: &str) -> GraphEdit {
    use mer_editor_graph::commands::NodeRef;
    GraphEdit::new(
        asset,
        vec![
            EditOp::AddNode {
                kind: REROUTE.into(),
                pos: at,
                graph: cache.subgraph.clone(),
                params: None,
                name: Some("r".into()),
            },
            unlink_op(link),
            EditOp::Link {
                from: NodeRef::Id(link.from.node),
                from_pin: link.from.pin.clone(),
                to: NodeRef::Name("r".into()),
                to_pin: "in".into(),
            },
            EditOp::Link {
                from: NodeRef::Name("r".into()),
                from_pin: "out".into(),
                to: NodeRef::Id(link.to.node),
                to_pin: link.to.pin.clone(),
            },
        ],
    )
    .labelled("Add reroute")
}

fn keys(
    ui: &Ui,
    state: &mut ViewState,
    cache: &Cache,
    ctx: &CanvasCtx<'_>,
    response: &Response,
    pointer: Option<[f32; 2]>,
    actions: &mut Vec<Action>,
) {
    if !response.hovered() || ui.ctx().egui_wants_keyboard_input() || state.popup.is_some() {
        return;
    }
    let events = ui.input(|i| i.events.clone());
    for event in events {
        match event {
            egui::Event::Copy | egui::Event::Cut if !state.selection.is_empty() => {
                actions.push(Action::Copy(clipboard::copy(
                    &cache.graph.doc,
                    &state.selection,
                )));
                if matches!(event, egui::Event::Cut) {
                    actions.push(Action::Edit(remove_selection(state, ctx.asset, "Cut")));
                }
            }
            egui::Event::Paste(text) => {
                if clipboard::is_snippet(&text) {
                    let at = pointer.unwrap_or_else(|| state.view.visible([400.0, 300.0]).center());
                    actions.push(Action::Edit(
                        GraphEdit::new(
                            ctx.asset,
                            vec![EditOp::Paste {
                                text,
                                at,
                                graph: cache.subgraph.clone(),
                            }],
                        )
                        .labelled("Paste"),
                    ));
                } else {
                    actions.push(Action::Failure(
                        "The clipboard does not hold graph nodes.".into(),
                    ));
                }
            }
            _ => {}
        }
    }
    let pressed = |key: Key, modifiers: Modifiers| ui.input_mut(|i| i.consume_key(modifiers, key));
    if pressed(Key::Delete, Modifiers::NONE) || pressed(Key::Backspace, Modifiers::NONE) {
        if !state.selection.is_empty() {
            actions.push(Action::Edit(remove_selection(state, ctx.asset, "Delete")));
        } else if let Some(link) = state.selected_link.take() {
            actions.push(Action::Edit(
                GraphEdit::new(ctx.asset, vec![unlink_op(&link)]).labelled("Disconnect"),
            ));
        }
    }
    if pressed(Key::A, Modifiers::COMMAND) {
        state.selection = cache.layouts.shapes.iter().map(|s| s.id).collect();
    }
    if pressed(Key::D, Modifiers::COMMAND) && !state.selection.is_empty() {
        let text = clipboard::copy(&cache.graph.doc, &state.selection);
        let bounds = state
            .selection
            .iter()
            .filter_map(|id| cache.layouts.get(*id).map(|s| s.rect))
            .reduce(|a, b| a.union(&b));
        if let Some(bounds) = bounds {
            actions.push(Action::Edit(
                GraphEdit::new(
                    ctx.asset,
                    vec![EditOp::Paste {
                        text,
                        at: [bounds.x + 32.0, bounds.y + 32.0],
                        graph: cache.subgraph.clone(),
                    }],
                )
                .labelled("Duplicate"),
            ));
        }
    }
    if pressed(Key::F, Modifiers::NONE) {
        if state.selection.is_empty() {
            state.frame_all = true;
        } else {
            state.frame_selection = true;
        }
    }
    if pressed(Key::Home, Modifiers::NONE) {
        state.frame_all = true;
    }
    if pressed(Key::Escape, Modifiers::NONE) {
        state.selection.clear();
        state.selected_link = None;
    }
    if pressed(Key::Tab, Modifiers::NONE) || pressed(Key::Space, Modifiers::NONE) {
        if let Some(at) = pointer {
            state.popup = Some(Popup {
                at,
                screen: ui.input(|i| i.pointer.hover_pos()).unwrap_or_default(),
                from: None,
                query: String::new(),
                selected: 0,
                focused: false,
            });
        }
    }
    if pressed(Key::C, Modifiers::NONE) {
        let bounds = state
            .selection
            .iter()
            .filter_map(|id| cache.layouts.get(*id).map(|s| s.rect))
            .reduce(|a, b| a.union(&b));
        let rect = match bounds {
            Some(b) => b.expand(24.0),
            None => {
                let at = pointer.unwrap_or([0.0, 0.0]);
                Rect2::new(at[0], at[1], 280.0, 160.0)
            }
        };
        actions.push(Action::Edit(
            GraphEdit::new(
                ctx.asset,
                vec![EditOp::Comment {
                    id: None,
                    text: Some("Comment".into()),
                    rect: Some(
                        [rect.x - 0.0, rect.y - 28.0, rect.w, rect.h + 28.0].map(f32::round),
                    ),
                    graph: cache.subgraph.clone(),
                }],
            )
            .labelled("Add comment"),
        ));
    }
}

fn remove_selection(state: &mut ViewState, asset: &str, label: &str) -> GraphEdit {
    let nodes = state
        .selection
        .iter()
        .map(|id| mer_editor_graph::commands::NodeRef::Id(*id))
        .collect();
    state.selection.clear();
    GraphEdit::new(asset, vec![EditOp::Remove { nodes }]).labelled(label)
}

fn tip(ui: &Ui, area: Rect, at: Pos2, text: &str, p: &Palette) {
    let painter = ui.painter_at(area).with_layer_id(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::new("graph-tip"),
    ));
    let galley = painter.layout(text.to_string(), theme::body(size::SMALL), p.text, 280.0);
    let mut box_rect = Rect::from_min_size(at + vec2(14.0, 16.0), galley.size() + vec2(16.0, 10.0));
    if box_rect.right() > area.right() {
        box_rect = box_rect.translate(vec2(area.right() - box_rect.right() - 4.0, 0.0));
    }
    if box_rect.bottom() > area.bottom() {
        box_rect = box_rect.translate(vec2(0.0, -(box_rect.height() + 28.0)));
    }
    painter.rect(
        box_rect,
        theme::radius::CONTROL,
        p.surface,
        Stroke::new(1.0, p.border_strong),
        StrokeKind::Inside,
    );
    painter.galley(box_rect.min + vec2(8.0, 5.0), galley, p.text);
}

fn paint_wire(
    painter: &egui::Painter,
    xf: &Xf,
    a: [f32; 2],
    b: [f32; 2],
    colour: Color32,
    width: f32,
) {
    let c = wire(a, b);
    let points = [xf.s(c[0]), xf.s(c[1]), xf.s(c[2]), xf.s(c[3])];
    painter.add(Shape::CubicBezier(
        egui::epaint::CubicBezierShape::from_points_stroke(
            points,
            false,
            Color32::TRANSPARENT,
            Stroke::new((width * xf.view.zoom).clamp(1.0, 4.0), colour),
        ),
    ));
}

fn draw_comments(painter: &egui::Painter, xf: &Xf, cache: &Cache, state: &ViewState, p: &Palette) {
    for comment in cache
        .graph
        .doc
        .comments
        .iter()
        .filter(|c| c.graph == cache.subgraph)
    {
        let mut r = Rect2::new(
            comment.rect[0],
            comment.rect[1],
            comment.rect[2],
            comment.rect[3],
        );
        if let Drag::Comment {
            id, resize, offset, ..
        } = &state.drag
        {
            if *id == comment.id {
                if *resize {
                    r.w = (r.w + offset[0]).max(80.0);
                    r.h = (r.h + offset[1]).max(48.0);
                } else {
                    r.x += offset[0];
                    r.y += offset[1];
                }
            }
        }
        let rect = xf.rect(&r);
        let selected = state.selection.contains(&comment.id);
        painter.rect(
            rect,
            CornerRadius::same(theme::radius::CONTROL),
            p.hover,
            Stroke::new(
                if selected { 1.5 } else { 1.0 },
                if selected { p.accent } else { p.border_strong },
            ),
            StrokeKind::Inside,
        );
        let header =
            Rect::from_min_size(rect.min, vec2(rect.width(), xf.z(26.0).min(rect.height())));
        painter.rect_filled(
            header,
            CornerRadius {
                nw: theme::radius::CONTROL,
                ne: theme::radius::CONTROL,
                sw: 0,
                se: 0,
            },
            p.selected,
        );
        if xf.view.zoom > 0.25 {
            let font = theme::strong((size::SMALL + 1.0) * xf.view.zoom.max(0.6));
            widgets::paint_truncated_centered(
                painter,
                header.left_center() + vec2(8.0, 0.0),
                &comment.text,
                font,
                p.text,
                header.width() - 16.0,
            );
        }
        let handle = rect.right_bottom();
        painter.line_segment(
            [handle - vec2(10.0, 0.0), handle - vec2(0.0, 10.0)],
            Stroke::new(1.0, p.text3),
        );
    }
}

/// Draws links. Returns how many were drawn and how many the wire limit hid.
fn draw_links(
    painter: &egui::Painter,
    xf: &Xf,
    cache: &Cache,
    state: &ViewState,
    ctx: &CanvasCtx<'_>,
    visible: &Rect2,
    p: &Palette,
) -> (usize, usize) {
    let style = cache.graph.doc.graph_domain(&cache.subgraph).style();
    let offset_of = |id: NodeId| match &state.drag {
        Drag::Nodes { ids, offset, .. } if ids.contains(&id) => *offset,
        Drag::Comment {
            inside,
            offset,
            resize: false,
            ..
        } if inside.contains(&id) => *offset,
        _ => [0.0, 0.0],
    };
    let shift = |p: [f32; 2], o: [f32; 2]| [p[0] + o[0], p[1] + o[1]];
    let mut drawn = 0;
    let mut hidden = 0;
    for link in &cache.graph.doc.links {
        let (Some(a), Some(b)) = (cache.layouts.get(link.from), cache.layouts.get(link.to)) else {
            continue;
        };
        let (oa, ob) = (offset_of(link.from), offset_of(link.to));
        let bounds = a.rect.union(&b.rect);
        if !bounds.intersects(visible) {
            continue;
        }
        if drawn >= ctx.max_wires {
            hidden += 1;
            continue;
        }
        drawn += 1;
        let selected = state
            .selected_link
            .as_ref()
            .is_some_and(|l| link.matches(l));
        let touches_selection =
            state.selection.contains(&link.from) || state.selection.contains(&link.to);
        let tint = ctx.overlay.and_then(|o| o.link_tint(&link.link()));
        match style {
            GraphStyle::Dataflow => {
                let (Some(from), Some(to)) = (
                    a.pin(PinDir::Out, &link.from_pin),
                    b.pin(PinDir::In, &link.to_pin),
                ) else {
                    continue;
                };
                let ty = pin_type(cache, &PinRef::output(link.from, link.from_pin.clone()));
                let mut colour = rgb(ty.colour());
                if !touches_selection && !state.selection.is_empty() {
                    colour = colour.gamma_multiply(0.55);
                }
                let width = if ty == PinType::Exec { 3.0 } else { 2.0 };
                if let Some(t) = tint {
                    paint_wire(
                        painter,
                        xf,
                        shift(from, oa),
                        shift(to, ob),
                        super::tint_colour(t, p),
                        width + 4.0,
                    );
                }
                if selected {
                    paint_wire(
                        painter,
                        xf,
                        shift(from, oa),
                        shift(to, ob),
                        p.accent,
                        width + 3.0,
                    );
                }
                paint_wire(painter, xf, shift(from, oa), shift(to, ob), colour, width);
            }
            GraphStyle::StateMachine => {
                let mut a2 = a.clone();
                a2.rect.x += oa[0];
                a2.rect.y += oa[1];
                let mut b2 = b.clone();
                b2.rect.x += ob[0];
                b2.rect.y += ob[1];
                let (from, to) = state_arrow(&a2, &b2, has_reverse(cache, link.from, link.to));
                let colour = if selected {
                    p.accent
                } else if let Some(t) = tint {
                    super::tint_colour(t, p).gamma_multiply(4.0)
                } else if touches_selection {
                    p.text
                } else {
                    p.text2
                };
                let (sa, sb) = (xf.s(from), xf.s(to));
                let stroke = Stroke::new(if selected { 2.5 } else { 1.6 }, colour);
                painter.line_segment([sa, sb], stroke);
                let dir = (sb - sa).normalized();
                let mid = sa + (sb - sa) * 0.55;
                let n = vec2(-dir.y, dir.x);
                let size = xf.z(9.0).clamp(4.0, 12.0);
                painter.add(Shape::convex_polygon(
                    vec![
                        mid + dir * size,
                        mid - dir * size * 0.6 + n * size * 0.7,
                        mid - dir * size * 0.6 - n * size * 0.7,
                    ],
                    colour,
                    Stroke::NONE,
                ));
            }
        }
    }
    (drawn, hidden)
}

/// How a node is drawn this frame.
pub struct NodeLook {
    pub selected: bool,
    pub lod: bool,
    pub documentation: bool,
    pub tint: Option<super::Tint>,
}

#[allow(clippy::too_many_arguments)]
fn draw_node(
    painter: &egui::Painter,
    xf: &Xf,
    cache: &Cache,
    node: &DocNode,
    shape: &NodeShape,
    moved: [f32; 2],
    look: NodeLook,
    targets: Option<&std::collections::BTreeMap<PinRef, Compat>>,
    p: &Palette,
) {
    let mut r = shape.rect;
    r.x += moved[0];
    r.y += moved[1];
    let rect = xf.rect(&r);
    let errors: Vec<&GraphDiagnostic> = cache.errors_on(node.id).collect();
    let worst = errors.iter().map(|d| d.severity).min();
    let desc = cache.graph.desc(&node.kind);
    let accent = desc.as_ref().map_or(p.text3, |d| rgb(d.colour));
    if shape.reroute {
        let ty = pin_type(cache, &PinRef::output(node.id, "out"));
        let c = rect.center();
        if look.selected {
            painter.circle_stroke(
                c,
                xf.z(geometry::REROUTE_RADIUS + 3.0),
                Stroke::new(1.5, p.accent),
            );
        }
        paint_pin(
            painter,
            c,
            xf.z(geometry::REROUTE_RADIUS).max(3.0),
            &ty,
            true,
            p,
        );
        return;
    }
    let corner = CornerRadius::same((8.0 * xf.view.zoom).clamp(2.0, 8.0) as u8);
    let title = cache.graph.title(node);
    if let Some(t) = look.tint {
        painter.rect_filled(rect.expand(xf.z(5.0)), corner, super::tint_colour(t, p));
    }
    if look.lod {
        painter.rect(
            rect,
            corner,
            accent.gamma_multiply(0.55),
            Stroke::new(if look.selected { 2.0 } else { 0.0 }, p.accent),
            StrokeKind::Outside,
        );
        let font = theme::strong((13.0 * xf.view.zoom * 1.6).clamp(6.0, 14.0));
        if rect.width() > 24.0 {
            let galley = widgets::truncated(painter, &title, font, p.text, rect.width() - 6.0);
            painter.galley(rect.center() - galley.size() / 2.0, galley, p.text);
        }
        if worst == Some(Severity::Error) {
            painter.circle_filled(rect.right_top(), 4.0, p.danger);
        }
        return;
    }
    painter.rect_filled(
        rect.translate(vec2(0.0, xf.z(3.0))),
        corner,
        p.shadow.gamma_multiply(0.5),
    );
    painter.rect_filled(rect, corner, p.surface);
    let header = Rect::from_min_size(rect.min, vec2(rect.width(), xf.z(geometry::HEADER)));
    painter.rect_filled(
        header,
        CornerRadius {
            nw: corner.nw,
            ne: corner.ne,
            sw: 0,
            se: 0,
        },
        accent.gamma_multiply(if p.dark { 0.28 } else { 0.22 }),
    );
    painter.rect_filled(
        Rect::from_min_size(header.min, vec2(xf.z(4.0).max(2.0), header.height())),
        CornerRadius {
            nw: corner.nw,
            ne: 0,
            sw: 0,
            se: 0,
        },
        accent,
    );
    let border = match (look.selected, worst) {
        (true, _) => Stroke::new(2.0, p.accent),
        (false, Some(Severity::Error)) => Stroke::new(1.5, p.danger),
        (false, Some(Severity::Warning)) => Stroke::new(1.5, p.review),
        _ => Stroke::new(1.0, p.border_strong),
    };
    painter.rect_stroke(rect, corner, border, StrokeKind::Outside);
    let zoom = xf.view.zoom;
    let title_font = theme::strong((size::SMALL + 0.5) * zoom);
    let small = theme::body(size::SMALL * zoom);
    let tiny = theme::body(size::TINY * zoom);
    let room = header.width() - xf.z(30.0);
    widgets::paint_truncated_centered(
        painter,
        header.left_center() + vec2(xf.z(12.0), 0.0),
        &title,
        title_font,
        p.text,
        room,
    );
    if !errors.is_empty() {
        let c = header.right_center() - vec2(xf.z(14.0), 0.0);
        let colour = if worst == Some(Severity::Error) {
            p.danger
        } else {
            p.review
        };
        painter.circle_filled(c, xf.z(7.0), colour);
        painter.text(
            c,
            Align2::CENTER_CENTER,
            "!",
            theme::strong(size::TINY * zoom),
            p.on_accent,
        );
    }

    let pins = cache.graph.pins(node);
    let linked_in: BTreeSet<&str> = cache
        .graph
        .doc
        .links
        .iter()
        .filter(|l| l.to == node.id)
        .map(|l| l.to_pin.as_str())
        .collect();
    let linked_out: BTreeSet<&str> = cache
        .graph
        .doc
        .links
        .iter()
        .filter(|l| l.from == node.id)
        .map(|l| l.from_pin.as_str())
        .collect();
    let pin_r = xf.z(5.0).max(2.0);
    for (dir, list, linked) in [
        (PinDir::In, &pins.inputs, &linked_in),
        (PinDir::Out, &pins.outputs, &linked_out),
    ] {
        for pin in list.iter() {
            let Some(at) = shape.pin(dir, &pin.name) else {
                continue;
            };
            let at = xf.s([at[0] + moved[0], at[1] + moved[1]]);
            let key = PinRef {
                node: node.id,
                pin: pin.name.clone(),
                dir,
            };
            let compat = targets.and_then(|t| t.get(&key));
            match compat {
                Some(Compat::Ok) => {
                    painter.circle_stroke(at, pin_r + xf.z(4.0), Stroke::new(2.0, p.accent));
                }
                Some(Compat::Convert(_)) => {
                    painter.circle_stroke(at, pin_r + xf.z(4.0), Stroke::new(2.0, p.review));
                }
                _ => {}
            }
            let dim = matches!(compat, Some(Compat::Incompatible(_)));
            paint_pin(
                painter,
                at,
                pin_r,
                &pin.ty,
                linked.contains(pin.name.as_str()),
                p,
            );
            if dim {
                painter.circle_filled(at, pin_r + 2.0, p.surface.gamma_multiply(0.75));
            }
            let label = pin.name.replace('_', " ");
            let colour = if dim {
                p.text3.gamma_multiply(0.6)
            } else {
                p.text2
            };
            match dir {
                PinDir::In => painter.text(
                    at + vec2(xf.z(10.0), 0.0),
                    Align2::LEFT_CENTER,
                    label,
                    small.clone(),
                    colour,
                ),
                PinDir::Out => painter.text(
                    at - vec2(xf.z(10.0), 0.0),
                    Align2::RIGHT_CENTER,
                    label,
                    small.clone(),
                    colour,
                ),
            };
        }
    }
    let rows = pins.inputs.len().max(pins.outputs.len());
    for (at, (name, value)) in shape.params.iter().enumerate() {
        let y = r.y + geometry::HEADER + geometry::ROW * ((rows + at) as f32 + 0.5);
        let left = xf.s([r.x + 12.0, y]);
        let right = xf.s([r.right() - 12.0, y]);
        painter.text(left, Align2::LEFT_CENTER, name, tiny.clone(), p.text3);
        painter.text(
            right,
            Align2::RIGHT_CENTER,
            value,
            theme::mono(size::TINY * zoom),
            p.text,
        );
    }
    if look.documentation {
        if let Some(desc) = &desc {
            if !desc.docs.is_empty() {
                let galley = painter.layout(
                    desc.docs.clone(),
                    theme::body(size::TINY * zoom),
                    p.text2,
                    rect.width().max(40.0),
                );
                painter.galley(rect.left_bottom() + vec2(0.0, xf.z(6.0)), galley, p.text2);
            }
        }
    }
    if !node.comment.is_empty() {
        painter.text(
            rect.left_top() - vec2(0.0, xf.z(6.0)),
            Align2::LEFT_BOTTOM,
            &node.comment,
            theme::body(size::TINY * zoom),
            p.text2,
        );
    }
}

fn status(
    painter: &egui::Painter,
    rect: Rect,
    cache: &Cache,
    state: &ViewState,
    wires: (usize, usize),
    ctx: &CanvasCtx<'_>,
    p: &Palette,
) {
    let nodes = cache.layouts.shapes.len();
    let errors = cache
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .count();
    let mut parts = vec![
        format!("{:.0}%", state.view.zoom * 100.0),
        format!("{nodes} {}", if nodes == 1 { "node" } else { "nodes" }),
    ];
    if errors > 0 {
        parts.push(format!(
            "{errors} {}",
            if errors == 1 { "error" } else { "errors" }
        ));
    }
    if wires.1 > 0 {
        parts.push(format!("{} wires hidden by the wire limit", wires.1));
    }
    if state.view.zoom < ctx.lod {
        parts.push("simple nodes".into());
    }
    painter.text(
        rect.left_bottom() + vec2(14.0, -12.0),
        Align2::LEFT_BOTTOM,
        parts.join(" · "),
        theme::body(size::TINY),
        p.text3,
    );
}

fn breadcrumb(ui: &mut Ui, rect: Rect, cache: &Cache, state: &mut ViewState, p: &Palette) {
    if cache.subgraph == TOP {
        return;
    }
    let area = Rect::from_min_size(rect.min + vec2(12.0, 10.0), vec2(rect.width() - 24.0, 28.0));
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(area)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let top = cache.graph.subgraph_title(TOP);
    if widgets::chip(&mut child, &top, false)
        .on_hover_text("Back to the top graph")
        .clicked()
    {
        state.enter(TOP);
    }
    widgets::text(&mut child, "›", size::BODY, p.text3);
    widgets::chip(
        &mut child,
        &cache.graph.subgraph_title(&cache.subgraph),
        true,
    );
}

fn minimap(
    ui: &mut Ui,
    area: Rect,
    cache: &Cache,
    state: &mut ViewState,
    size: [f32; 2],
    p: &Palette,
) {
    let Some(bounds) = cache.layouts.bounds() else {
        return;
    };
    if cache.layouts.shapes.len() < 2 {
        return;
    }
    let response = ui.allocate_rect(area, Sense::click_and_drag());
    let painter = ui.painter_at(area);
    painter.rect(
        area,
        theme::radius::CONTROL,
        p.surface,
        Stroke::new(1.0, p.border_strong),
        StrokeKind::Inside,
    );
    let view = state.view.visible(size);
    let world = bounds.union(&view).expand(40.0);
    let scale = ((area.width() - 12.0) / world.w).min((area.height() - 12.0) / world.h);
    let to = |g: [f32; 2]| {
        area.center()
            + vec2(
                (g[0] - world.center()[0]) * scale,
                (g[1] - world.center()[1]) * scale,
            )
    };
    for shape in &cache.layouts.shapes {
        let r = Rect::from_min_max(
            to([shape.rect.x, shape.rect.y]),
            to([shape.rect.right(), shape.rect.bottom()]),
        );
        let colour = if state.selection.contains(&shape.id) {
            p.accent
        } else {
            p.text3
        };
        painter.rect_filled(r, 1, colour);
    }
    let shown = Rect::from_min_max(to([view.x, view.y]), to([view.right(), view.bottom()]));
    painter.rect_stroke(shown, 2, Stroke::new(1.5, p.accent), StrokeKind::Inside);
    if response.clicked() || response.dragged() {
        if let Some(at) = response.interact_pointer_pos() {
            let d = at - area.center();
            let g = [
                world.center()[0] + d.x / scale,
                world.center()[1] + d.y / scale,
            ];
            state.view.pan = [
                size[0] * 0.5 / state.view.zoom - g[0],
                size[1] * 0.5 / state.view.zoom - g[1],
            ];
        }
    }
    response.on_hover_text("Minimap: click or drag to move the view");
}

fn popup(
    ui: &mut Ui,
    state: &mut ViewState,
    cache: &Cache,
    ctx: &CanvasCtx<'_>,
    actions: &mut Vec<Action>,
) {
    let Some(mut pop) = state.popup.take() else {
        return;
    };
    let p = theme::palette(ui.ctx());
    let descs = offered(cache, pop.from.as_ref());
    let after = pop
        .from
        .as_ref()
        .and_then(|f| cache.graph.doc.node(f.node))
        .map(|n| n.kind.clone());
    let hits = palette::search(
        &descs,
        &pop.query,
        &palette::Context {
            favourites: Some(ctx.favourites),
            recents: ctx.recents,
            usage: ctx.usage,
            after: after.as_deref(),
        },
    );
    let mut close = false;
    let mut chosen: Option<String> = None;
    let area = egui::Area::new(egui::Id::new("graph-palette-popup"))
        .order(egui::Order::Foreground)
        .fixed_pos(pop.screen)
        .show(ui.ctx(), |ui| {
            egui::Frame::new()
                .fill(p.surface)
                .stroke(Stroke::new(1.0, p.border_strong))
                .corner_radius(theme::radius::CARD)
                .shadow(p.float_shadow())
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_width(280.0);
                    let field = ui.add(
                        egui::TextEdit::singleline(&mut pop.query)
                            .hint_text(if pop.from.is_some() {
                                "Add a node that fits"
                            } else {
                                "Add a node"
                            })
                            .desired_width(f32::INFINITY),
                    );
                    if !pop.focused {
                        field.request_focus();
                        pop.focused = true;
                    }
                    if field.changed() {
                        pop.selected = 0;
                    }
                    let (down, up, enter, escape) = ui.input_mut(|i| {
                        (
                            i.consume_key(Modifiers::NONE, Key::ArrowDown),
                            i.consume_key(Modifiers::NONE, Key::ArrowUp),
                            i.consume_key(Modifiers::NONE, Key::Enter),
                            i.consume_key(Modifiers::NONE, Key::Escape),
                        )
                    });
                    let count = hits.len().min(12);
                    if down && count > 0 {
                        pop.selected = (pop.selected + 1) % count;
                    }
                    if up && count > 0 {
                        pop.selected = (pop.selected + count - 1) % count;
                    }
                    if escape {
                        close = true;
                    }
                    if enter {
                        chosen = hits.get(pop.selected).map(|h| h.kind.clone());
                    }
                    ui.add_space(4.0);
                    if hits.is_empty() {
                        widgets::text(ui, "No node kind matches.", size::SMALL, p.text3);
                    }
                    for (at, hit) in hits.iter().take(12).enumerate() {
                        let Some(desc) = descs.iter().find(|d| d.kind == hit.kind) else {
                            continue;
                        };
                        let (row, response) = widgets::row(ui, 30.0, at == pop.selected);
                        let painter = ui.painter();
                        painter.circle_filled(
                            row.left_center() + vec2(12.0, 0.0),
                            4.0,
                            rgb(desc.colour),
                        );
                        painter.text(
                            row.left_center() + vec2(24.0, 0.0),
                            Align2::LEFT_CENTER,
                            &desc.title,
                            theme::body(size::SMALL + 0.5),
                            p.text,
                        );
                        painter.text(
                            row.right_center() - vec2(8.0, 0.0),
                            Align2::RIGHT_CENTER,
                            desc.category.join(" / "),
                            theme::body(size::TINY),
                            p.text3,
                        );
                        if response.clicked() {
                            chosen = Some(hit.kind.clone());
                        }
                        if response.hovered() {
                            pop.selected = at;
                        }
                    }
                });
        });
    let clicked_outside = ui.input(|i| i.pointer.any_pressed())
        && ui
            .input(|i| i.pointer.interact_pos())
            .is_some_and(|at| !area.response.rect.contains(at));
    if let Some(kind) = chosen {
        if let Some(desc) = descs.iter().find(|d| d.kind == kind) {
            actions.push(Action::Used {
                after,
                kind: kind.clone(),
            });
            actions.push(Action::Edit(add_from_popup(cache, &pop, desc, ctx.asset)));
        }
        close = true;
    }
    if !close && !clicked_outside {
        state.popup = Some(pop);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mer_editor_graph::{GraphDoc, GraphDomain};

    fn cache() -> (Cache, NodeId, NodeId) {
        let mut doc = GraphDoc::new(GraphDomain::TestMath);
        doc.nodes = vec![
            DocNode::new(NodeId(1), "math.vector", [0.0, 0.0]),
            DocNode::new(NodeId(2), "math.output", [400.0, 0.0]),
        ];
        let graph = Graph::from_value("a.mtestgraph", &doc.to_value()).unwrap();
        let layouts = Layouts::of(&graph, TOP);
        let diagnostics = graph.validate_all();
        (
            Cache {
                generation: 1,
                subgraph: TOP.into(),
                graph,
                layouts,
                diagnostics,
            },
            NodeId(1),
            NodeId(2),
        )
    }

    #[test]
    fn a_wire_dropped_on_nothing_offers_kinds_that_fit_and_links_the_new_node() {
        let (cache, vector, output) = cache();
        let from = PinRef::output(vector, "value");
        let kinds: Vec<&str> = offered(&cache, Some(&from))
            .iter()
            .map(|d| d.kind.as_str())
            .collect();
        assert!(kinds.contains(&"math.length"), "{kinds:?}");
        assert!(kinds.contains(&"math.output"));
        assert!(
            !kinds.contains(&"math.round"),
            "no input of Round takes a vector: {kinds:?}"
        );
        let length = cache.graph.desc("math.length").unwrap();
        assert_eq!(fitting_pin(&cache, &length, &from).as_deref(), Some("v"));
        let popup = Popup {
            at: [200.0, 0.0],
            screen: Pos2::ZERO,
            from: Some(from),
            query: String::new(),
            selected: 0,
            focused: false,
        };
        let edit = add_from_popup(&cache, &popup, &length, "a.mtestgraph");
        assert!(matches!(&edit.ops[1], EditOp::Link { to_pin, .. } if to_pin == "v"));

        // From an input, the new node goes left of the point and links its output.
        let into = PinRef::input(output, "result");
        let kinds: Vec<&str> = offered(&cache, Some(&into))
            .iter()
            .map(|d| d.kind.as_str())
            .collect();
        assert!(
            kinds.contains(&"math.add") && kinds.contains(&"math.int"),
            "{kinds:?}"
        );
        let int = cache.graph.desc("math.int").unwrap();
        let popup = Popup {
            from: Some(into),
            ..popup
        };
        let edit = add_from_popup(&cache, &popup, &int, "a.mtestgraph");
        match &edit.ops[0] {
            EditOp::AddNode { pos, .. } => assert!(pos[0] < 200.0),
            other => panic!("{other:?}"),
        }
        assert!(matches!(&edit.ops[1], EditOp::Link { from_pin, .. } if from_pin == "value"));
    }

    #[test]
    fn state_arrows_meet_box_edges_and_part_when_both_ways() {
        let (cache, vector, output) = cache();
        let a = cache.layouts.get(vector).unwrap();
        let b = cache.layouts.get(output).unwrap();
        let (from, to) = state_arrow(a, b, false);
        assert!((from[0] - a.rect.right()).abs() < 1.0, "{from:?}");
        assert!((to[0] - b.rect.x).abs() < 1.0, "{to:?}");
        let (shifted, _) = state_arrow(a, b, true);
        assert!((shifted[1] - from[1]).abs() > 4.0);
        assert!(segment_hit(
            from,
            to,
            [(from[0] + to[0]) * 0.5, from[1] + 2.0],
            3.0
        ));
        assert!(!segment_hit(from, to, [from[0], from[1] + 40.0], 3.0));
    }
}
