//! DEST-01's gate: connectivity against a breadth-first-search oracle on random graphs
//! (destruction spec, Testing and acceptance criteria: "Random bond removals on random graphs:
//! connectivity matches a BFS oracle; removing bonds never re-anchors an island", 10k graphs per
//! PR). `EUC_DEST_PROP_GRAPHS` raises the count for the nightly run (1M).

use euc_destruction::{Bond, BondId, BrokenBonds, Connectivity, NodeId, SupportGraph, SupportNode};
use euc_math::{Rng, StreamId};

const GRAPHS: u64 = 10_000;

fn graph_count() -> u64 {
    std::env::var("EUC_DEST_PROP_GRAPHS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(GRAPHS)
}

/// A random graph: 1 to 64 nodes, up to three bonds per node (duplicates allowed), some anchors.
fn random_graph(rng: &mut Rng) -> SupportGraph {
    let n = rng.range_u32(1..65);
    let anchor_odds = [0.0, 0.05, 0.2, 0.5][rng.range_u32(0..4) as usize];
    let nodes = (0..n)
        .map(|_| SupportNode {
            mass_kg: rng.range_u32(1..1_000) as f32,
            anchored: rng.chance(anchor_odds),
        })
        .collect();
    let bonds = if n < 2 {
        Vec::new()
    } else {
        let count = rng.range_u32(0..n * 3 + 1);
        (0..count)
            .map(|_| {
                let a = rng.range_u32(0..n);
                let mut b = rng.range_u32(0..n - 1);
                if b >= a {
                    b += 1;
                }
                Bond {
                    a: NodeId(a),
                    b: NodeId(b),
                    area_m2: 1.0,
                    strength: 1.0,
                }
            })
            .collect()
    };
    SupportGraph::new(nodes, bonds).unwrap()
}

/// The oracle: plain BFS over whole bonds. Returns each node's component label (its lowest
/// node) and whether the component holds an anchor.
fn bfs_oracle(graph: &SupportGraph, broken: &BrokenBonds) -> (Vec<u32>, Vec<bool>) {
    let n = graph.node_count() as usize;
    let mut label = vec![u32::MAX; n];
    let mut anchored = vec![false; n];
    // The oracle's own adjacency of whole bonds, not the graph's.
    let mut adjacent = vec![Vec::new(); n];
    for (i, bond) in graph.bonds().iter().enumerate() {
        if !broken.is_broken(BondId(i as u32)) {
            adjacent[bond.a.0 as usize].push(bond.b.0 as usize);
            adjacent[bond.b.0 as usize].push(bond.a.0 as usize);
        }
    }
    for start in 0..n {
        if label[start] != u32::MAX {
            continue;
        }
        let mut members = vec![start];
        label[start] = start as u32;
        let mut head = 0;
        while head < members.len() {
            let at = members[head];
            head += 1;
            for &next in &adjacent[at] {
                if label[next] == u32::MAX {
                    label[next] = start as u32;
                    members.push(next);
                }
            }
        }
        let any = members.iter().any(|&m| graph.nodes()[m].anchored);
        for m in members {
            anchored[m] = any;
        }
    }
    (label, anchored)
}

fn supported(conn: &Connectivity, n: u32) -> Vec<bool> {
    (0..n)
        .map(|i| conn.is_supported(NodeId(i)).unwrap())
        .collect()
}

#[test]
fn connectivity_matches_a_bfs_oracle_and_never_re_anchors() {
    let mut rng = Rng::stream(0xDE57_0001, StreamId(1));
    let mut conn = Connectivity::new();
    let mut checked_breaks = 0u64;
    for _ in 0..graph_count() {
        let graph = random_graph(&mut rng);
        let n = graph.node_count();
        let mut broken = BrokenBonds::for_graph(&graph);
        let mut was_supported = vec![true; n as usize];
        // Break the bonds one at a time in a random order, checking after each step.
        let mut order: Vec<u32> = (0..graph.bond_count()).collect();
        for i in (1..order.len()).rev() {
            let j = rng.range_u32(0..i as u32 + 1) as usize;
            order.swap(i, j);
        }
        let steps = order
            .len()
            .min(rng.range_u32(0..order.len() as u32 + 1) as usize);
        for step in 0..=steps {
            if step > 0 {
                assert!(broken.break_bond(BondId(order[step - 1])).unwrap());
            }
            conn.compute(&graph, &broken).unwrap();
            let (label, anchored) = bfs_oracle(&graph, &broken);
            // Same partition: two nodes share an island exactly when BFS joins them, and the
            // island's first node is the component's lowest node.
            for a in 0..n {
                let island = conn.island_of(NodeId(a)).unwrap();
                let info = conn.island(island).unwrap();
                assert_eq!(
                    info.first.0, label[a as usize],
                    "first node of {a}'s island"
                );
                assert_eq!(info.anchored, anchored[a as usize], "anchor of node {a}");
            }
            let mut components: Vec<u32> = label.clone();
            components.sort_unstable();
            components.dedup();
            assert_eq!(conn.island_count() as usize, components.len());
            // Ids run in order of each island's lowest node, and counts add up.
            let firsts: Vec<u32> = conn.islands().iter().map(|i| i.first.0).collect();
            assert_eq!(firsts, components);
            let total: u32 = conn.islands().iter().map(|i| i.node_count).sum();
            assert_eq!(total, n);
            // Breaking a bond never re-anchors a node that had lost its anchor.
            let now = supported(&conn, n);
            for (i, (&before, &after)) in was_supported.iter().zip(&now).enumerate() {
                assert!(before || !after, "node {i} re-anchored after a break");
            }
            was_supported = now;
            checked_breaks += 1;
        }
    }
    assert!(checked_breaks >= graph_count());
}

#[test]
fn the_result_does_not_depend_on_bond_order() {
    let mut rng = Rng::stream(0xDE57_0002, StreamId(2));
    let mut a = Connectivity::new();
    let mut b = Connectivity::new();
    for _ in 0..1_000 {
        let graph = random_graph(&mut rng);
        let mut bonds = graph.bonds().to_vec();
        let mut broken_flags: Vec<bool> = (0..bonds.len()).map(|_| rng.chance(0.3)).collect();
        let mut broken = BrokenBonds::for_graph(&graph);
        for (i, &f) in broken_flags.iter().enumerate() {
            if f {
                broken.break_bond(BondId(i as u32)).unwrap();
            }
        }
        a.compute(&graph, &broken).unwrap();
        // The same bonds in another order, with each bond's broken flag moved with it.
        for i in (1..bonds.len()).rev() {
            let j = rng.range_u32(0..i as u32 + 1) as usize;
            bonds.swap(i, j);
            broken_flags.swap(i, j);
        }
        let shuffled = SupportGraph::new(graph.nodes().to_vec(), bonds).unwrap();
        let mut broken2 = BrokenBonds::for_graph(&shuffled);
        for (i, &f) in broken_flags.iter().enumerate() {
            if f {
                broken2.break_bond(BondId(i as u32)).unwrap();
            }
        }
        b.compute(&shuffled, &broken2).unwrap();
        assert_eq!(a.islands(), b.islands());
        for n in 0..graph.node_count() {
            assert_eq!(a.island_of(NodeId(n)), b.island_of(NodeId(n)));
        }
    }
}
