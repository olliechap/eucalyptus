//! Auto-layout (GRAPH-D6): layered (Sugiyama) layout for dataflow graphs and stress layout for
//! state machines.
//!
//! Layered layout breaks cycles, puts each node one layer right of its furthest input (then
//! pulls sources toward their first use), adds a dummy point for each layer a long link
//! crosses, orders each layer by the barycentre of its neighbours for `sweeps` passes and
//! keeps the order with the fewest crossings, then sets heights so links run as straight as
//! node sizes allow. Coordinates come from alternating median passes with packing, which is
//! simpler than Brandes–Köpf and gives straight chains.
//!
//! Stress layout places states so their distances on screen match their link distances in the
//! graph (localised stress majorisation), then pushes overlapping boxes apart.
//!
//! Both are deterministic: the same graph gives the same positions, and the result keeps the
//! old top-left corner so the graph does not jump.

use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

use crate::doc::{GraphDoc, REROUTE, TOP};
use crate::geometry::node_shape;
use crate::model::{Graph, GraphDomainAdapter, GraphModel};
use crate::types::{GraphStyle, NodeId};

/// Crossing-reduction passes when no setting says otherwise (`graph.autolayout_sweeps`).
pub const DEFAULT_SWEEPS: u32 = 24;
/// Space between layers and between nodes in a layer.
const LAYER_GAP: f32 = 90.0;
const NODE_GAP: f32 = 36.0;
/// Height a long link's dummy point takes in its layer.
const DUMMY: f32 = 14.0;

/// A box to place: its size, and whether it is a real node.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Item {
    pub size: [f32; 2],
}

/// New positions for the nodes of `subgraph`, by the subgraph's style: all of them, or only
/// `only` (a selection) with the links between them, keeping every other node where it is.
/// Positions are what [`DocNode::pos`](crate::doc::DocNode) holds.
pub fn layout(
    graph: &Graph,
    subgraph: &str,
    only: Option<&[NodeId]>,
    sweeps: u32,
) -> BTreeMap<NodeId, [f32; 2]> {
    let nodes: Vec<&crate::doc::DocNode> = graph
        .doc
        .nodes_in(subgraph)
        .filter(|n| only.is_none_or(|ids| ids.contains(&n.id)))
        .collect();
    if nodes.is_empty() {
        return BTreeMap::new();
    }
    let index: BTreeMap<NodeId, usize> = nodes.iter().enumerate().map(|(i, n)| (n.id, i)).collect();
    let mut items = Vec::with_capacity(nodes.len());
    let mut old_min = [f32::MAX, f32::MAX];
    for node in &nodes {
        let shape = node_shape(graph, node);
        items.push(Item {
            size: [shape.rect.w, shape.rect.h],
        });
        old_min[0] = old_min[0].min(shape.rect.x);
        old_min[1] = old_min[1].min(shape.rect.y);
    }
    let edges: Vec<(usize, usize)> = graph
        .doc
        .links
        .iter()
        .filter_map(|l| Some((*index.get(&l.from)?, *index.get(&l.to)?)))
        .collect();
    let placed = match graph.doc.graph_domain(subgraph).style() {
        GraphStyle::Dataflow => layered(&items, &edges, sweeps),
        GraphStyle::StateMachine => stress(&items, &edges, 60 + sweeps * 10),
    };
    let min = placed.iter().fold([f32::MAX, f32::MAX], |m, p| {
        [m[0].min(p[0]), m[1].min(p[1])]
    });
    nodes
        .iter()
        .zip(placed)
        .map(|(node, p)| {
            let mut pos = [
                (p[0] - min[0] + old_min[0]).round(),
                (p[1] - min[1] + old_min[1]).round(),
            ];
            if node.kind == REROUTE {
                // A reroute's position is its centre.
                let r = items[index[&node.id]].size[0] / 2.0;
                pos = [pos[0] + r, pos[1] + r];
            }
            (node.id, pos)
        })
        .collect()
}

/// The layout of [`layout`] as one patch of moves.
pub fn layout_patch(
    graph: &Graph,
    subgraph: &str,
    only: Option<&[NodeId]>,
    sweeps: u32,
) -> mer_reflect::Patch {
    let moves: Vec<(NodeId, [f32; 2])> =
        layout(graph, subgraph, only, sweeps).into_iter().collect();
    graph.move_nodes(&moves)
}

/// True when a node set's positions carry no layout: every node at one point.
pub fn unplaced(positions: &[[f32; 2]]) -> bool {
    positions.len() > 1 && positions.iter().all(|p| *p == positions[0])
}

/// Lays out each subgraph of a document whose nodes all sit at one point, as a file with no
/// saved positions does. Returns how many subgraphs it laid out.
pub fn place_unplaced(
    doc: &mut GraphDoc,
    adapter: Arc<dyn GraphDomainAdapter>,
    sweeps: u32,
) -> usize {
    let mut subgraphs = vec![TOP.to_string()];
    subgraphs.extend(doc.subgraphs.iter().map(|s| s.id.clone()));
    let todo: Vec<String> = subgraphs
        .into_iter()
        .filter(|sub| {
            let positions: Vec<[f32; 2]> = doc.nodes_in(sub).map(|n| n.pos).collect();
            unplaced(&positions)
        })
        .collect();
    if todo.is_empty() {
        return 0;
    }
    let mut graph = Graph::new(
        "",
        std::mem::replace(doc, GraphDoc::new(doc.domain)),
        adapter,
    );
    for sub in &todo {
        let placed = layout(&graph, sub, None, sweeps);
        for node in &mut graph.doc.nodes {
            if let Some(pos) = placed.get(&node.id) {
                node.pos = *pos;
            }
        }
    }
    *doc = graph.doc;
    todo.len()
}

// ---------- Layered layout ----------

/// Breaks cycles: links that close a loop in a depth-first walk are turned around.
fn acyclic(n: usize, edges: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut next: Vec<Vec<usize>> = vec![Vec::new(); n];
    for &(a, b) in edges {
        if a != b && !next[a].contains(&b) {
            next[a].push(b);
        }
    }
    // 0 unseen, 1 on the stack, 2 done.
    let mut state = vec![0u8; n];
    let mut out = Vec::new();
    for start in 0..n {
        if state[start] != 0 {
            continue;
        }
        let mut stack = vec![(start, 0usize)];
        state[start] = 1;
        while let Some((v, at)) = stack.pop() {
            if at < next[v].len() {
                stack.push((v, at + 1));
                let w = next[v][at];
                match state[w] {
                    0 => {
                        out.push((v, w));
                        state[w] = 1;
                        stack.push((w, 0));
                    }
                    1 => out.push((w, v)),
                    _ => out.push((v, w)),
                }
            } else {
                state[v] = 2;
            }
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// Each node's layer: one right of its furthest input, then sources pulled up to just before
/// their nearest use.
fn layers(n: usize, edges: &[(usize, usize)]) -> Vec<usize> {
    let mut preds: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut succs: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut indegree = vec![0usize; n];
    for &(a, b) in edges {
        preds[b].push(a);
        succs[a].push(b);
        indegree[b] += 1;
    }
    let mut order = Vec::with_capacity(n);
    let mut ready: VecDeque<usize> = (0..n).filter(|v| indegree[*v] == 0).collect();
    while let Some(v) = ready.pop_front() {
        order.push(v);
        for &w in &succs[v] {
            indegree[w] -= 1;
            if indegree[w] == 0 {
                ready.push_back(w);
            }
        }
    }
    let mut layer = vec![0usize; n];
    for &v in &order {
        layer[v] = preds[v].iter().map(|p| layer[*p] + 1).max().unwrap_or(0);
    }
    for &v in order.iter().rev() {
        if let Some(nearest) = succs[v].iter().map(|s| layer[*s]).min() {
            layer[v] = layer[v].max(nearest.saturating_sub(1));
        }
    }
    layer
}

fn count_crossings(
    order: &[Vec<usize>],
    pos: &[usize],
    edges: &[(usize, usize)],
    layer: &[usize],
) -> usize {
    let mut total = 0;
    for l in 0..order.len().saturating_sub(1) {
        let mut between: Vec<(usize, usize)> = edges
            .iter()
            .filter(|(a, _)| layer[*a] == l)
            .map(|(a, b)| (pos[*a], pos[*b]))
            .collect();
        between.sort_unstable();
        for i in 0..between.len() {
            for j in i + 1..between.len() {
                if between[i].0 < between[j].0 && between[i].1 > between[j].1 {
                    total += 1;
                }
            }
        }
    }
    total
}

/// Layered positions (top-left corners) for `items` with links `edges`.
pub fn layered(items: &[Item], edges: &[(usize, usize)], sweeps: u32) -> Vec<[f32; 2]> {
    let real = items.len();
    let dag = acyclic(real, edges);
    let layer_of = layers(real, &dag);
    // Long links get a dummy point in every layer they cross.
    let mut layer = layer_of.clone();
    let mut sizes: Vec<[f32; 2]> = items.iter().map(|i| i.size).collect();
    let mut short: Vec<(usize, usize)> = Vec::new();
    for &(a, b) in &dag {
        let mut from = a;
        for l in layer[a] + 1..layer[b] {
            let dummy = sizes.len();
            sizes.push([0.0, DUMMY]);
            layer.push(l);
            short.push((from, dummy));
            from = dummy;
        }
        short.push((from, b));
    }
    let total = sizes.len();
    let depth = layer.iter().copied().max().unwrap_or(0) + 1;
    let mut order: Vec<Vec<usize>> = vec![Vec::new(); depth];
    for v in 0..total {
        order[layer[v]].push(v);
    }
    let mut preds: Vec<Vec<usize>> = vec![Vec::new(); total];
    let mut succs: Vec<Vec<usize>> = vec![Vec::new(); total];
    for &(a, b) in &short {
        preds[b].push(a);
        succs[a].push(b);
    }
    let positions = |order: &[Vec<usize>]| {
        let mut pos = vec![0usize; total];
        for row in order {
            for (i, v) in row.iter().enumerate() {
                pos[*v] = i;
            }
        }
        pos
    };
    let mut pos = positions(&order);
    let mut best = (count_crossings(&order, &pos, &short, &layer), order.clone());
    for sweep in 0..sweeps {
        let down = sweep % 2 == 0;
        let layers: Vec<usize> = if down {
            (1..depth).collect()
        } else {
            (0..depth.saturating_sub(1)).rev().collect()
        };
        for l in layers {
            let mut keyed: Vec<(f32, usize, usize)> = order[l]
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    let near = if down { &preds[*v] } else { &succs[*v] };
                    let key = if near.is_empty() {
                        i as f32
                    } else {
                        near.iter().map(|w| pos[*w] as f32).sum::<f32>() / near.len() as f32
                    };
                    (key, i, *v)
                })
                .collect();
            keyed.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            order[l] = keyed.into_iter().map(|(_, _, v)| v).collect();
            for (i, v) in order[l].iter().enumerate() {
                pos[*v] = i;
            }
        }
        let crossings = count_crossings(&order, &pos, &short, &layer);
        if crossings < best.0 {
            best = (crossings, order.clone());
        }
    }
    let order = best.1;
    // Columns: each layer as wide as its widest node.
    let mut x = vec![0.0f32; depth];
    let mut at = 0.0;
    for l in 0..depth {
        x[l] = at;
        let widest = order[l].iter().map(|v| sizes[*v][0]).fold(0.0, f32::max);
        at += widest + LAYER_GAP;
    }
    // Heights: stacked, then pulled toward the median of the neighbours' centres.
    let mut y = vec![0.0f32; total];
    for row in &order {
        let mut top = 0.0;
        for v in row {
            y[*v] = top;
            top += sizes[*v][1] + NODE_GAP;
        }
    }
    let centre = |y: &[f32], v: usize| y[v] + sizes[v][1] / 2.0;
    for pass in 0..8 {
        let down = pass % 2 == 0;
        let layers: Vec<usize> = if down {
            (0..depth).collect()
        } else {
            (0..depth).rev().collect()
        };
        for l in layers {
            let row = &order[l];
            let want: Vec<f32> = row
                .iter()
                .map(|v| {
                    let near = if down { &preds[*v] } else { &succs[*v] };
                    let mut centres: Vec<f32> = near.iter().map(|w| centre(&y, *w)).collect();
                    if centres.is_empty() {
                        return y[*v];
                    }
                    centres.sort_by(f32::total_cmp);
                    let m = centres.len() / 2;
                    let median = if centres.len() % 2 == 1 {
                        centres[m]
                    } else {
                        (centres[m - 1] + centres[m]) / 2.0
                    };
                    median - sizes[*v][1] / 2.0
                })
                .collect();
            // Pack in order: no overlaps, and as close to the wanted heights as the order
            // allows (least squares, so a run of nodes wanting one height centres on it).
            let gaps: Vec<f32> = row.iter().map(|v| sizes[*v][1] + NODE_GAP).collect();
            for (v, at) in row.iter().zip(pack(&want, &gaps)) {
                y[*v] = at;
            }
        }
    }
    let top = (0..real).map(|v| y[v]).fold(f32::MAX, f32::min);
    (0..real).map(|v| [x[layer[v]], y[v] - top]).collect()
}

/// Heights for a column of boxes in order, each at least `gaps[i]` below the one before, as
/// close to `want` as possible in the least-squares sense (pool adjacent violators).
fn pack(want: &[f32], gaps: &[f32]) -> Vec<f32> {
    // Shifting each wish up by the room above it turns the spacing rule into "not decreasing".
    let mut offset = 0.0;
    let shifted: Vec<f32> = want
        .iter()
        .enumerate()
        .map(|(i, w)| {
            if i > 0 {
                offset += gaps[i - 1];
            }
            w - offset
        })
        .collect();
    // Blocks of (sum, count), merged while a block sits above the next.
    let mut blocks: Vec<(f32, usize)> = Vec::with_capacity(want.len());
    for value in shifted {
        blocks.push((value, 1));
        while blocks.len() > 1 {
            let (s1, c1) = blocks[blocks.len() - 1];
            let (s0, c0) = blocks[blocks.len() - 2];
            if s0 / c0 as f32 <= s1 / c1 as f32 {
                break;
            }
            blocks.pop();
            let last = blocks.len() - 1;
            blocks[last] = (s0 + s1, c0 + c1);
        }
    }
    let mut out = Vec::with_capacity(want.len());
    let mut offset = 0.0;
    for (sum, count) in blocks {
        let level = sum / count as f32;
        for _ in 0..count {
            if !out.is_empty() {
                offset += gaps[out.len() - 1];
            }
            out.push(level + offset);
        }
    }
    out
}

/// Links that cross in a layered result, for tests and reports.
pub fn crossings(positions: &[[f32; 2]], items: &[Item], edges: &[(usize, usize)]) -> usize {
    let mut total = 0;
    let seg = |&(a, b): &(usize, usize)| {
        let pa = [
            positions[a][0] + items[a].size[0],
            positions[a][1] + items[a].size[1] / 2.0,
        ];
        let pb = [positions[b][0], positions[b][1] + items[b].size[1] / 2.0];
        (pa, pb)
    };
    let cross = |p: ([f32; 2], [f32; 2]), q: ([f32; 2], [f32; 2])| {
        let d = |a: [f32; 2], b: [f32; 2], c: [f32; 2]| {
            (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
        };
        let (d1, d2) = (d(p.0, p.1, q.0), d(p.0, p.1, q.1));
        let (d3, d4) = (d(q.0, q.1, p.0), d(q.0, q.1, p.1));
        d1 * d2 < 0.0 && d3 * d4 < 0.0
    };
    for i in 0..edges.len() {
        for j in i + 1..edges.len() {
            if cross(seg(&edges[i]), seg(&edges[j])) {
                total += 1;
            }
        }
    }
    total
}

// ---------- Stress layout ----------

/// Stress positions (top-left corners) for `items` with links `edges`, links counted both ways.
pub fn stress(items: &[Item], edges: &[(usize, usize)], iterations: u32) -> Vec<[f32; 2]> {
    let n = items.len();
    if n == 0 {
        return Vec::new();
    }
    let mut near: Vec<Vec<usize>> = vec![Vec::new(); n];
    for &(a, b) in edges {
        if a != b {
            near[a].push(b);
            near[b].push(a);
        }
    }
    // Link distances, breadth first; unconnected pairs one past the longest.
    let mut hops = vec![vec![usize::MAX; n]; n];
    for (s, row) in hops.iter_mut().enumerate() {
        row[s] = 0;
        let mut queue = VecDeque::from([s]);
        while let Some(v) = queue.pop_front() {
            for &w in &near[v] {
                if row[w] == usize::MAX {
                    row[w] = row[v] + 1;
                    queue.push_back(w);
                }
            }
        }
    }
    let longest = hops
        .iter()
        .flatten()
        .filter(|h| **h != usize::MAX)
        .copied()
        .max()
        .unwrap_or(1);
    let span = items
        .iter()
        .map(|i| i.size[0].max(i.size[1]))
        .fold(0.0, f32::max);
    // Room between linked states for a transition arrow and its label.
    let unit = span + 180.0;
    let target = |i: usize, j: usize| {
        let h = if hops[i][j] == usize::MAX {
            longest + 1
        } else {
            hops[i][j]
        };
        h as f32 * unit
    };
    // Start on a circle, in document order.
    let radius = unit * n as f32 / std::f32::consts::TAU;
    let mut p: Vec<[f32; 2]> = (0..n)
        .map(|i| {
            let a = std::f32::consts::TAU * i as f32 / n as f32;
            [radius * a.cos(), radius * a.sin()]
        })
        .collect();
    for _ in 0..iterations {
        for i in 0..n {
            let (mut sx, mut sy, mut sw) = (0.0f32, 0.0f32, 0.0f32);
            for j in 0..n {
                if i == j {
                    continue;
                }
                let d = target(i, j);
                let w = 1.0 / (d * d);
                let dx = p[i][0] - p[j][0];
                let dy = p[i][1] - p[j][1];
                let len = (dx * dx + dy * dy).sqrt().max(1e-3);
                sx += w * (p[j][0] + d * dx / len);
                sy += w * (p[j][1] + d * dy / len);
                sw += w;
            }
            if sw > 0.0 {
                p[i] = [sx / sw, sy / sw];
            }
        }
    }
    // Centres to corners, then push overlapping boxes apart.
    let mut corner: Vec<[f32; 2]> = (0..n)
        .map(|i| {
            [
                p[i][0] - items[i].size[0] / 2.0,
                p[i][1] - items[i].size[1] / 2.0,
            ]
        })
        .collect();
    for _ in 0..50 {
        let mut moved = false;
        for i in 0..n {
            for j in i + 1..n {
                let (a, b) = (corner[i], corner[j]);
                let ox = (a[0] + items[i].size[0] + NODE_GAP)
                    .min(b[0] + items[j].size[0] + NODE_GAP)
                    - a[0].max(b[0]);
                let oy = (a[1] + items[i].size[1] + NODE_GAP)
                    .min(b[1] + items[j].size[1] + NODE_GAP)
                    - a[1].max(b[1]);
                if ox > 0.0 && oy > 0.0 {
                    moved = true;
                    if ox < oy {
                        let s = if a[0] <= b[0] { -ox / 2.0 } else { ox / 2.0 };
                        corner[i][0] += s;
                        corner[j][0] -= s;
                    } else {
                        let s = if a[1] <= b[1] { -oy / 2.0 } else { oy / 2.0 };
                        corner[i][1] += s;
                        corner[j][1] -= s;
                    }
                }
            }
        }
        if !moved {
            break;
        }
    }
    corner
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxes(n: usize) -> Vec<Item> {
        (0..n)
            .map(|i| Item {
                size: [140.0 + (i % 3) as f32 * 20.0, 60.0 + (i % 2) as f32 * 30.0],
            })
            .collect()
    }

    fn overlaps(p: &[[f32; 2]], items: &[Item]) -> bool {
        for i in 0..p.len() {
            for j in i + 1..p.len() {
                let a = (p[i], items[i].size);
                let b = (p[j], items[j].size);
                if a.0[0] < b.0[0] + b.1[0]
                    && b.0[0] < a.0[0] + a.1[0]
                    && a.0[1] < b.0[1] + b.1[1]
                    && b.0[1] < a.0[1] + a.1[1]
                {
                    return true;
                }
            }
        }
        false
    }

    /// A dataflow graph whose input order tangles its links: two chains feeding crossed sums.
    fn tangled() -> (Vec<Item>, Vec<(usize, usize)>) {
        let edges = vec![
            (0, 5),
            (1, 4),
            (2, 5),
            (3, 4),
            (4, 6),
            (5, 6),
            (0, 7),
            (7, 6),
            (2, 4),
        ];
        (boxes(8), edges)
    }

    #[test]
    fn layered_layout_runs_left_to_right_without_overlaps_and_untangles() {
        let (items, edges) = tangled();
        let none = layered(&items, &edges, 0);
        let swept = layered(&items, &edges, DEFAULT_SWEEPS);
        assert!(!overlaps(&swept, &items));
        for &(a, b) in &edges {
            assert!(
                swept[a][0] + items[a].size[0] < swept[b][0],
                "{a} sits left of {b}"
            );
        }
        assert!(crossings(&swept, &items, &edges) <= crossings(&none, &items, &edges));
        assert_eq!(
            swept,
            layered(&items, &edges, DEFAULT_SWEEPS),
            "deterministic"
        );
    }

    #[test]
    fn packing_centres_nodes_that_want_one_height() {
        let at = pack(&[100.0, 100.0, 100.0], &[50.0, 50.0, 50.0]);
        assert_eq!(at, vec![50.0, 100.0, 150.0]);
        let at = pack(&[0.0, 300.0, 310.0], &[50.0, 50.0, 50.0]);
        assert_eq!(at, vec![0.0, 280.0, 330.0]);
    }

    #[test]
    fn cycles_are_broken_and_long_links_get_room() {
        let items = boxes(4);
        let edges = vec![(0, 1), (1, 2), (2, 0), (0, 3), (1, 3), (2, 3)];
        let p = layered(&items, &edges, 4);
        assert!(!overlaps(&p, &items));
        assert_eq!(p.len(), 4);
    }

    #[test]
    fn stress_layout_spaces_states_by_link_distance() {
        let items = boxes(5);
        // A ring of four with a fifth hanging off one state.
        let edges = vec![(0, 1), (1, 2), (2, 3), (3, 0), (1, 0), (2, 4)];
        let p = stress(&items, &edges, 200);
        assert!(!overlaps(&p, &items));
        let centre = |i: usize| {
            [
                p[i][0] + items[i].size[0] / 2.0,
                p[i][1] + items[i].size[1] / 2.0,
            ]
        };
        let dist = |a: usize, b: usize| {
            let (x, y) = (centre(a), centre(b));
            ((x[0] - y[0]).powi(2) + (x[1] - y[1]).powi(2)).sqrt()
        };
        assert!(
            dist(2, 4) < dist(0, 4),
            "a neighbour sits nearer than a state two links away"
        );
        assert_eq!(p, stress(&items, &edges, 200));
    }

    /// The layout golden: fixed graphs give the positions in `tests/golden/layout.txt`.
    /// `MER_WRITE_GOLDENS=1` writes the file again after a deliberate change.
    #[test]
    fn layouts_match_the_golden() {
        let (items, edges) = tangled();
        let dag = layered(&items, &edges, DEFAULT_SWEEPS);
        let ring = stress(&boxes(5), &[(0, 1), (1, 2), (2, 3), (3, 0), (2, 4)], 200);
        let mut text = String::from("# layered, tangled, 24 sweeps\n");
        for (i, p) in dag.iter().enumerate() {
            text.push_str(&format!("{i}: {} {}\n", p[0].round(), p[1].round()));
        }
        text.push_str("# stress, ring of four and one more, 200 iterations\n");
        for (i, p) in ring.iter().enumerate() {
            text.push_str(&format!("{i}: {} {}\n", p[0].round(), p[1].round()));
        }
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/layout.txt");
        if std::env::var_os("MER_WRITE_GOLDENS").is_some() {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, &text).unwrap();
        }
        let golden = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text, golden);
    }
}
