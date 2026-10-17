//! Where nodes, pins and wires sit in graph space, and hit testing over them. Toolkit-free, so
//! the studio's canvas, layout and tests agree on sizes.
//!
//! A node's position is its top-left corner. Inputs sit on its left edge and outputs on its
//! right, one row each under the title; a few parameter values follow. A uniform grid over the
//! node rectangles answers culling and hit tests without walking every node.

use std::collections::BTreeMap;

use mer_reflect::Value;

use crate::doc::{DocNode, REROUTE};
use crate::model::Graph;
use crate::types::{NodeId, PinDir, PinRef};

/// Width of a node with short names.
pub const NODE_WIDTH: f32 = 176.0;
/// Title band height.
pub const HEADER: f32 = 30.0;
/// One pin or parameter row.
pub const ROW: f32 = 22.0;
/// Space under the last row.
pub const PAD: f32 = 8.0;
/// Radius of a reroute point.
pub const REROUTE_RADIUS: f32 = 7.0;
/// Most parameter rows a node shows; the detail panel shows them all.
pub const PARAM_ROWS: usize = 3;
/// Grid cell size for the spatial index.
const CELL: f32 = 320.0;

/// An axis-aligned rectangle: `[x, y, width, height]`.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect2 {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect2 {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    /// The rectangle between two corners in any order.
    pub fn from_corners(a: [f32; 2], b: [f32; 2]) -> Self {
        Self {
            x: a[0].min(b[0]),
            y: a[1].min(b[1]),
            w: (a[0] - b[0]).abs(),
            h: (a[1] - b[1]).abs(),
        }
    }

    pub fn right(&self) -> f32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }

    pub fn center(&self) -> [f32; 2] {
        [self.x + self.w * 0.5, self.y + self.h * 0.5]
    }

    pub fn contains(&self, p: [f32; 2]) -> bool {
        p[0] >= self.x && p[0] <= self.right() && p[1] >= self.y && p[1] <= self.bottom()
    }

    pub fn intersects(&self, other: &Rect2) -> bool {
        self.x <= other.right()
            && other.x <= self.right()
            && self.y <= other.bottom()
            && other.y <= self.bottom()
    }

    pub fn union(&self, other: &Rect2) -> Rect2 {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        Rect2::new(
            x,
            y,
            self.right().max(other.right()) - x,
            self.bottom().max(other.bottom()) - y,
        )
    }

    pub fn expand(&self, by: f32) -> Rect2 {
        Rect2::new(
            self.x - by,
            self.y - by,
            self.w + 2.0 * by,
            self.h + 2.0 * by,
        )
    }
}

/// One node's shape in graph space.
#[derive(Clone, Debug, PartialEq)]
pub struct NodeShape {
    pub id: NodeId,
    pub rect: Rect2,
    pub reroute: bool,
    /// Input pins and where they sit.
    pub inputs: Vec<(String, [f32; 2])>,
    pub outputs: Vec<(String, [f32; 2])>,
    /// Parameter rows the node shows: name and value as text.
    pub params: Vec<(String, String)>,
}

impl NodeShape {
    pub fn pin(&self, dir: PinDir, name: &str) -> Option<[f32; 2]> {
        let list = match dir {
            PinDir::In => &self.inputs,
            PinDir::Out => &self.outputs,
        };
        list.iter().find(|(n, _)| n == name).map(|(_, p)| *p)
    }
}

/// A short text for a parameter value: `0.30`, `(1, 0, 0)`, `on`, `rock.png`.
pub fn value_text(value: &Value) -> String {
    match value {
        Value::Unit => "-".into(),
        Value::Bool(v) => if *v { "on" } else { "off" }.into(),
        Value::I32(v) => v.to_string(),
        Value::I64(v) => v.to_string(),
        Value::F32(v) => trim_float(f64::from(*v)),
        Value::F64(v) => trim_float(*v),
        Value::Str(text) => text.rsplit('/').next().unwrap_or(text).to_string(),
        Value::List(items) => {
            let shown: Vec<String> = items.iter().take(4).map(value_text).collect();
            format!(
                "({}{})",
                shown.join(", "),
                if items.len() > 4 { ", …" } else { "" }
            )
        }
        Value::Struct { fields, .. } => match fields.as_slice() {
            [] => "-".into(),
            [(_, only)] => value_text(only),
            many => format!("{} values", many.len()),
        },
        Value::Enum { variant, .. } => variant.clone(),
    }
}

fn trim_float(v: f64) -> String {
    let text = format!("{v:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" {
        "0".into()
    } else {
        text.to_string()
    }
}

/// The parameter rows a node shows on the canvas.
pub fn param_rows(node: &DocNode) -> Vec<(String, String)> {
    match &node.params {
        Value::Struct { fields, .. } => fields
            .iter()
            .filter(|(_, v)| !matches!(v, Value::Struct { .. } | Value::Unit))
            .take(PARAM_ROWS)
            .map(|(name, value)| (name.replace('_', " "), value_text(value)))
            .collect(),
        Value::Unit => Vec::new(),
        other => vec![(String::new(), value_text(other))],
    }
}

/// Rough text width at the canvas's base size, for sizing nodes without a font.
pub fn text_width(text: &str) -> f32 {
    text.chars().count() as f32 * 7.2
}

/// A node's shape.
pub fn node_shape(graph: &Graph, node: &DocNode) -> NodeShape {
    if node.kind == REROUTE {
        let r = REROUTE_RADIUS;
        return NodeShape {
            id: node.id,
            rect: Rect2::new(node.pos[0] - r, node.pos[1] - r, 2.0 * r, 2.0 * r),
            reroute: true,
            inputs: vec![("in".into(), node.pos)],
            outputs: vec![("out".into(), node.pos)],
            params: Vec::new(),
        };
    }
    let pins = graph.pins(node);
    let params = param_rows(node);
    let title = graph.title(node);
    let rows = pins.inputs.len().max(pins.outputs.len());
    let mut width = NODE_WIDTH.max(text_width(&title) + 48.0);
    for at in 0..rows {
        let left = pins.inputs.get(at).map_or(0.0, |p| text_width(&p.name));
        let right = pins.outputs.get(at).map_or(0.0, |p| text_width(&p.name));
        width = width.max(left + right + 56.0);
    }
    for (name, value) in &params {
        width = width.max(text_width(name) + text_width(value) + 40.0);
    }
    let width = width.min(360.0).round();
    let height = HEADER + (rows + params.len()) as f32 * ROW + PAD;
    let [x, y] = node.pos;
    let row_y = |at: usize| y + HEADER + ROW * (at as f32 + 0.5);
    NodeShape {
        id: node.id,
        rect: Rect2::new(x, y, width, height),
        reroute: false,
        inputs: pins
            .inputs
            .iter()
            .enumerate()
            .map(|(at, p)| (p.name.clone(), [x, row_y(at)]))
            .collect(),
        outputs: pins
            .outputs
            .iter()
            .enumerate()
            .map(|(at, p)| (p.name.clone(), [x + width, row_y(at)]))
            .collect(),
        params,
    }
}

/// The shapes of one subgraph's nodes, with a spatial index.
#[derive(Clone, Debug, Default)]
pub struct Layouts {
    pub shapes: Vec<NodeShape>,
    by_id: BTreeMap<NodeId, usize>,
    grid: BTreeMap<(i32, i32), Vec<usize>>,
}

fn cells(rect: &Rect2) -> impl Iterator<Item = (i32, i32)> {
    let (x0, y0) = (
        (rect.x / CELL).floor() as i32,
        (rect.y / CELL).floor() as i32,
    );
    let (x1, y1) = (
        (rect.right() / CELL).floor() as i32,
        (rect.bottom() / CELL).floor() as i32,
    );
    // Clamp huge rectangles so a stray coordinate cannot make millions of cells.
    let x1 = x1.min(x0 + 256);
    let y1 = y1.min(y0 + 256);
    (x0..=x1).flat_map(move |x| (y0..=y1).map(move |y| (x, y)))
}

impl Layouts {
    /// Shapes for the nodes of `subgraph`, in document order (later ones draw on top).
    pub fn of(graph: &Graph, subgraph: &str) -> Self {
        let mut out = Layouts::default();
        for node in graph.doc.nodes_in(subgraph) {
            let shape = node_shape(graph, node);
            let at = out.shapes.len();
            for cell in cells(&shape.rect) {
                out.grid.entry(cell).or_default().push(at);
            }
            out.by_id.insert(node.id, at);
            out.shapes.push(shape);
        }
        out
    }

    pub fn get(&self, id: NodeId) -> Option<&NodeShape> {
        self.by_id.get(&id).map(|at| &self.shapes[*at])
    }

    /// Indexes of shapes that may touch `rect`, in drawing order.
    pub fn visible(&self, rect: &Rect2) -> Vec<usize> {
        let mut found: Vec<usize> = cells(rect)
            .filter_map(|cell| self.grid.get(&cell))
            .flatten()
            .copied()
            .filter(|at| self.shapes[*at].rect.intersects(rect))
            .collect();
        found.sort_unstable();
        found.dedup();
        found
    }

    /// The topmost node under a point.
    pub fn hit_node(&self, p: [f32; 2]) -> Option<NodeId> {
        let probe = Rect2::new(p[0], p[1], 0.0, 0.0);
        self.visible(&probe)
            .into_iter()
            .rev()
            .map(|at| &self.shapes[at])
            .find(|s| s.rect.contains(p))
            .map(|s| s.id)
    }

    /// The pin nearest a point within `radius`.
    pub fn hit_pin(&self, p: [f32; 2], radius: f32) -> Option<PinRef> {
        let probe = Rect2::new(p[0], p[1], 0.0, 0.0).expand(radius + 2.0);
        let mut best: Option<(f32, PinRef)> = None;
        for at in self.visible(&probe) {
            let shape = &self.shapes[at];
            let sides = [(PinDir::In, &shape.inputs), (PinDir::Out, &shape.outputs)];
            for (dir, pins) in sides {
                for (name, pos) in pins {
                    let d = ((pos[0] - p[0]).powi(2) + (pos[1] - p[1]).powi(2)).sqrt();
                    if d <= radius && best.as_ref().is_none_or(|(b, _)| d < *b) {
                        let pin = PinRef {
                            node: shape.id,
                            pin: name.clone(),
                            dir,
                        };
                        best = Some((d, pin));
                    }
                }
            }
        }
        best.map(|(_, pin)| pin)
    }

    /// Nodes whose rectangle touches `rect`.
    pub fn in_rect(&self, rect: &Rect2) -> Vec<NodeId> {
        self.visible(rect)
            .into_iter()
            .map(|at| self.shapes[at].id)
            .collect()
    }

    /// The box around every node.
    pub fn bounds(&self) -> Option<Rect2> {
        self.shapes
            .iter()
            .map(|s| s.rect)
            .reduce(|a, b| a.union(&b))
    }
}

/// The control points of a wire from an output at `a` to an input at `b`.
pub fn wire(a: [f32; 2], b: [f32; 2]) -> [[f32; 2]; 4] {
    let dx = ((b[0] - a[0]).abs() * 0.5).clamp(40.0, 200.0);
    [a, [a[0] + dx, a[1]], [b[0] - dx, b[1]], b]
}

/// A point on a cubic Bézier.
pub fn bezier_at(c: &[[f32; 2]; 4], t: f32) -> [f32; 2] {
    let u = 1.0 - t;
    let (a, b, cc, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
    [
        a * c[0][0] + b * c[1][0] + cc * c[2][0] + d * c[3][0],
        a * c[0][1] + b * c[1][1] + cc * c[2][1] + d * c[3][1],
    ]
}

/// True when `p` is within `tolerance` of the wire from `a` to `b`.
pub fn near_wire(a: [f32; 2], b: [f32; 2], p: [f32; 2], tolerance: f32) -> bool {
    let c = wire(a, b);
    let mut last = c[0];
    for step in 1..=24 {
        let next = bezier_at(&c, step as f32 / 24.0);
        if segment_distance(last, next, p) <= tolerance {
            return true;
        }
        last = next;
    }
    false
}

fn segment_distance(a: [f32; 2], b: [f32; 2], p: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len = dx * dx + dy * dy;
    let t = if len > 0.0 {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (x, y) = (a[0] + t * dx, a[1] + t * dy);
    ((p[0] - x).powi(2) + (p[1] - y).powi(2)).sqrt()
}

/// A pan and zoom: `screen = (graph + pan) * zoom + origin`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub pan: [f32; 2],
    pub zoom: f32,
}

impl Default for View {
    fn default() -> Self {
        Self {
            pan: [40.0, 40.0],
            zoom: 1.0,
        }
    }
}

impl View {
    pub const MIN_ZOOM: f32 = 0.1;
    pub const MAX_ZOOM: f32 = 2.5;

    pub fn to_screen(&self, p: [f32; 2], origin: [f32; 2]) -> [f32; 2] {
        [
            (p[0] + self.pan[0]) * self.zoom + origin[0],
            (p[1] + self.pan[1]) * self.zoom + origin[1],
        ]
    }

    pub fn to_graph(&self, s: [f32; 2], origin: [f32; 2]) -> [f32; 2] {
        [
            (s[0] - origin[0]) / self.zoom - self.pan[0],
            (s[1] - origin[1]) / self.zoom - self.pan[1],
        ]
    }

    /// Zooms by `factor`, keeping the graph point under `at` (screen space) where it is.
    pub fn zoom_at(&mut self, factor: f32, at: [f32; 2], origin: [f32; 2]) {
        let before = self.to_graph(at, origin);
        self.zoom = (self.zoom * factor).clamp(Self::MIN_ZOOM, Self::MAX_ZOOM);
        let after = self.to_graph(at, origin);
        self.pan[0] += after[0] - before[0];
        self.pan[1] += after[1] - before[1];
    }

    /// The view that fits `rect` into a `size` screen area with a margin.
    pub fn framing(rect: &Rect2, size: [f32; 2]) -> View {
        let margin = 48.0;
        let zoom = ((size[0] - 2.0 * margin) / rect.w.max(1.0))
            .min((size[1] - 2.0 * margin) / rect.h.max(1.0))
            .clamp(Self::MIN_ZOOM, 1.2);
        let center = rect.center();
        View {
            zoom,
            pan: [
                size[0] * 0.5 / zoom - center[0],
                size[1] * 0.5 / zoom - center[1],
            ],
        }
    }

    /// The graph-space rectangle a `size` screen area shows.
    pub fn visible(&self, size: [f32; 2]) -> Rect2 {
        let a = self.to_graph([0.0, 0.0], [0.0, 0.0]);
        Rect2::new(a[0], a[1], size[0] / self.zoom, size[1] / self.zoom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::GraphDoc;
    use crate::math::MathAdapter;
    use crate::types::GraphDomain;
    use std::sync::Arc;

    fn graph() -> Graph {
        let mut doc = GraphDoc::new(GraphDomain::TestMath);
        doc.nodes
            .push(DocNode::new(NodeId(1), "math.add", [0.0, 0.0]));
        doc.nodes
            .push(DocNode::new(NodeId(2), "math.split", [400.0, 0.0]));
        doc.nodes
            .push(DocNode::new(NodeId(3), REROUTE, [300.0, 300.0]));
        Graph::new("g", doc, Arc::new(MathAdapter::new()))
    }

    #[test]
    fn pins_sit_on_the_edges_in_rows() {
        let g = graph();
        let layouts = Layouts::of(&g, "");
        let add = layouts.get(NodeId(1)).unwrap();
        assert_eq!(add.inputs[0].1, [0.0, HEADER + ROW * 0.5]);
        assert_eq!(add.inputs[1].1[1], HEADER + ROW * 1.5);
        assert_eq!(add.outputs[0].1[0], add.rect.w);
        assert_eq!(add.rect.h, HEADER + 2.0 * ROW + PAD);
        let split = layouts.get(NodeId(2)).unwrap();
        assert_eq!(split.outputs.len(), 3);
    }

    #[test]
    fn hits_find_the_top_node_the_nearest_pin_and_marquee_nodes() {
        let g = graph();
        let layouts = Layouts::of(&g, "");
        assert_eq!(layouts.hit_node([10.0, 10.0]), Some(NodeId(1)));
        assert_eq!(layouts.hit_node([300.0, 300.0]), Some(NodeId(3)));
        assert_eq!(layouts.hit_node([1000.0, 1000.0]), None);
        let pin = layouts
            .hit_pin([1.0, HEADER + ROW * 0.5 + 2.0], 8.0)
            .unwrap();
        assert_eq!(pin, PinRef::input(NodeId(1), "a"));
        let mut hits = layouts.in_rect(&Rect2::from_corners([-10.0, -10.0], [420.0, 40.0]));
        hits.sort();
        assert_eq!(hits, vec![NodeId(1), NodeId(2)]);
        assert!(layouts.bounds().unwrap().contains([300.0, 300.0]));
    }

    #[test]
    fn views_map_screen_and_graph_space_both_ways() {
        let mut view = View::default();
        let origin = [100.0, 50.0];
        let p = [12.0, -7.0];
        let s = view.to_screen(p, origin);
        let back = view.to_graph(s, origin);
        assert!((back[0] - p[0]).abs() < 1e-4 && (back[1] - p[1]).abs() < 1e-4);
        let anchor = view.to_graph([300.0, 200.0], origin);
        view.zoom_at(1.7, [300.0, 200.0], origin);
        let after = view.to_graph([300.0, 200.0], origin);
        assert!(
            (anchor[0] - after[0]).abs() < 1e-3,
            "zoom keeps the point under the cursor"
        );
        let framed = View::framing(&Rect2::new(0.0, 0.0, 1000.0, 500.0), [800.0, 600.0]);
        let shown = framed.visible([800.0, 600.0]);
        assert!(shown.contains([0.0, 0.0]) && shown.contains([1000.0, 500.0]));
    }

    #[test]
    fn wires_are_hit_near_their_curve_only() {
        assert!(near_wire([0.0, 0.0], [200.0, 0.0], [100.0, 2.0], 4.0));
        assert!(!near_wire([0.0, 0.0], [200.0, 0.0], [100.0, 40.0], 4.0));
        assert_eq!(value_text(&Value::F32(0.1 + 0.2)), "0.3");
        assert_eq!(
            value_text(&Value::Str("textures/rock.png".into())),
            "rock.png"
        );
    }
}
