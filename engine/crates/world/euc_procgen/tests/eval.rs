//! PROC-03: the tiled evaluator.

mod eval_toys;

use std::sync::Arc;

use euc_kernel::{JobMode, JobSystem};
use euc_math::{Rng, StreamId};
use euc_procgen::{
    compile, CancelToken, CompileOptions, CompiledGraph, EvalConfig, EvalMode, EvalRequest,
    Evaluator, Field, GenContext, GenOutput, GridRect, NodeRegistry, NodeStableId, ParamValue,
    Params, PinData, PinRef, ProcCache, ProcError, ProcGraph, TileKey,
};
use eval_toys::{blur, blur_at, edge, hash, hash_value, node, pin, registry, slope_at};

const SEED: u64 = 0x5eed;

fn compiled(graph: &ProcGraph, registry: &NodeRegistry) -> CompiledGraph {
    compile(graph, registry, &CompileOptions::default()).expect("compiles")
}

fn request(outputs: &[PinRef], region: GridRect) -> EvalRequest {
    EvalRequest {
        outputs: outputs.to_vec(),
        region,
        seed: SEED,
        mode: EvalMode::Offline,
    }
}

/// Runs `graph` with a fresh cache and tiles of `tile` samples (the resolution is 1 m).
fn run(
    graph: &ProcGraph,
    outputs: &[PinRef],
    region: GridRect,
    tile: u32,
    jobs: &JobSystem,
) -> Result<GenOutput, ProcError> {
    let registry = registry();
    let config = EvalConfig {
        tile_size_m: tile as f32,
    };
    Evaluator::new(&registry, ProcCache::new(), config).evaluate(
        jobs,
        &compiled(graph, &registry),
        &request(outputs, region),
    )
}

fn field(output: &GenOutput, pin: &PinRef) -> Arc<Field> {
    match output.get(pin).expect("requested pin") {
        PinData::Heightfield(field) | PinData::Mask(field) => Arc::clone(field),
        other => panic!("{pin} is {other:?}"),
    }
}

fn assert_same(a: &GenOutput, b: &GenOutput, what: &str) {
    assert_eq!(a.outputs.len(), b.outputs.len());
    for ((pin_a, data_a), (pin_b, data_b)) in a.outputs.iter().zip(&b.outputs) {
        assert_eq!(pin_a, pin_b);
        match (data_a, data_b) {
            (PinData::Heightfield(x), PinData::Heightfield(y))
            | (PinData::Mask(x), PinData::Mask(y)) => {
                assert!(x.same_bits(y), "{what}: {pin_a} differs")
            }
            (x, y) => assert_eq!(x, y, "{what}: {pin_a}"),
        }
    }
}

/// hash(1) → blur(2, r1) ─┬→ add(4) → blur(5, r2) → slope(6)
/// hash(3) ───────────────┘ (b)
fn stack(r1: i64, r2: i64) -> ProcGraph {
    ProcGraph {
        nodes: vec![
            hash(1, 100.0),
            blur(2, r1),
            hash(3, 7.0),
            node(4, "toy.add@1", Params::new()),
            blur(5, r2),
            node(6, "toy.slope@1", Params::new()),
        ],
        edges: vec![
            edge((1, "height"), (2, "height")),
            edge((2, "height"), (4, "a")),
            edge((3, "height"), (4, "b")),
            edge((4, "height"), (5, "height")),
            edge((5, "height"), (6, "height")),
        ],
        ..ProcGraph::default()
    }
}

/// What `stack` gives over `region`, computed with plain loops over one big rectangle: each
/// stage over the region grown by everything downstream of it.
fn stack_reference(r1: i64, r2: i64, region: GridRect) -> (Field, Field) {
    let ctx = |node: u64, rect: GridRect| GenContext {
        seed: SEED,
        node: NodeStableId(node),
        region: rect,
        tile: None,
        resolution_m: 1.0,
        mode: EvalMode::Offline,
        sources: None,
    };
    let after_blur2 = region.expand(1);
    let after_add = after_blur2.expand(r2 as u32);
    let source = after_add.expand(r1 as u32);
    let h1 = Field::from_fn(source, |x, z| hash_value(&ctx(1, source), x, z, 100.0));
    let b2 = Field::from_fn(after_add, |x, z| blur_at(&h1, x, z, r1));
    let h3 = Field::from_fn(after_add, |x, z| hash_value(&ctx(3, after_add), x, z, 7.0));
    let a4 = Field::from_fn(after_add, |x, z| b2.at(x, z) + h3.at(x, z) * 1.0);
    let b5 = Field::from_fn(after_blur2, |x, z| blur_at(&a4, x, z, r2));
    let s6 = Field::from_fn(region, |x, z| slope_at(&b5, x, z));
    (b5.crop(region).expect("inside"), s6)
}

/// The gate of this work package: a graph run tile by tile gives the bits it gives run whole.
#[test]
fn tiled_output_equals_whole_domain_output() {
    let jobs = JobSystem::new(3);
    let mut rng = Rng::stream(SEED, StreamId::from_name("tiled_vs_whole"));
    let outputs = [pin(6, "mask"), pin(5, "height")];
    for round in 0..24 {
        let (r1, r2) = (
            i64::from(rng.range_u32(0..4)),
            i64::from(rng.range_u32(0..3)),
        );
        let region = GridRect::new(
            i64::from(rng.range_u32(0..120)) - 60,
            i64::from(rng.range_u32(0..120)) - 60,
            1 + rng.range_u32(0..40),
            1 + rng.range_u32(0..40),
        );
        let graph = stack(r1, r2);
        // Tiles far larger than the region: at most the four that meet at the origin.
        let whole = run(&graph, &outputs, region, 1 << 12, &jobs).expect("whole");
        assert!(
            whole.stats.nodes.iter().all(|n| n.pieces <= 4),
            "round {round}"
        );
        // The untiled truth: plain loops over one rectangle, with no evaluator at all.
        let (height, mask) = stack_reference(r1, r2, region);
        assert!(
            field(&whole, &outputs[0]).same_bits(&mask),
            "round {round}: mask"
        );
        assert!(
            field(&whole, &outputs[1]).same_bits(&height),
            "round {round}: height"
        );
        for _ in 0..3 {
            let tile = 1 + rng.range_u32(0..48);
            let tiled = run(&graph, &outputs, region, tile, &jobs).expect("tiled");
            assert_same(
                &tiled,
                &whole,
                &format!("round {round}, tile {tile}, {region:?}, r {r1} {r2}"),
            );
        }
    }
}

#[test]
fn output_is_the_same_for_any_worker_count_and_job_order() {
    let graph = stack(2, 1);
    let outputs = [pin(6, "mask"), pin(5, "height")];
    let region = GridRect::new(-21, 9, 50, 37);
    let base = run(&graph, &outputs, region, 8, &JobSystem::new(0)).expect("runs");
    let systems = [
        JobSystem::new(1),
        JobSystem::new(7),
        JobSystem::with_mode(
            4,
            JobMode::Deterministic {
                single_thread: false,
            },
        ),
        JobSystem::with_mode(
            0,
            JobMode::Deterministic {
                single_thread: true,
            },
        ),
        JobSystem::with_mode(0, JobMode::Shuffle { seed: 1 }),
        JobSystem::with_mode(0, JobMode::Shuffle { seed: 0xfeed }),
    ];
    for (index, jobs) in systems.iter().enumerate() {
        let other = run(&graph, &outputs, region, 8, jobs).expect("runs");
        assert_same(&other, &base, &format!("job system {index}"));
        assert_eq!(other.stats, base.stats, "job system {index}");
    }
}

/// The gate has teeth: a node that draws from the per-tile stream fails it.
#[test]
fn a_tile_dependent_node_is_caught_by_the_gate() {
    let graph = ProcGraph {
        nodes: vec![node(1, "toy.tile_rng@1", Params::new())],
        ..ProcGraph::default()
    };
    let outputs = [pin(1, "height")];
    let region = GridRect::new(0, 0, 16, 16);
    let jobs = JobSystem::new(0);
    let whole = run(&graph, &outputs, region, 64, &jobs).expect("whole");
    let tiled = run(&graph, &outputs, region, 4, &jobs).expect("tiled");
    assert!(!field(&whole, &outputs[0]).same_bits(&field(&tiled, &outputs[0])));
    // It is still deterministic for one tiling.
    let again = run(&graph, &outputs, region, 4, &jobs).expect("tiled");
    assert_same(&again, &tiled, "same tiling");
}

/// A node that reads further than the halo it declares fails, with the reason.
#[test]
fn an_under_declared_halo_fails_the_run() {
    let mut graph = stack(2, 1);
    graph.nodes[1].params.set("declared", ParamValue::Int(1));
    let result = run(
        &graph,
        &[pin(6, "mask")],
        GridRect::new(0, 0, 8, 8),
        4,
        &JobSystem::new(0),
    );
    match result {
        Err(ProcError::NodeFailed { node, reason }) => {
            assert_eq!(node.name(), "toy.blur");
            assert!(
                reason.contains("node 2") && reason.contains("larger halo"),
                "{reason}"
            );
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_second_run_comes_from_the_cache_and_a_change_recomputes_only_what_reads_it() {
    let registry = registry();
    let evaluator = Evaluator::new(&registry, ProcCache::new(), EvalConfig { tile_size_m: 8.0 });
    let jobs = JobSystem::new(2);
    let outputs = [pin(6, "mask")];
    let region = GridRect::new(0, 0, 32, 32);
    let graph = stack(2, 1);
    let first = evaluator
        .evaluate(
            &jobs,
            &compiled(&graph, &registry),
            &request(&outputs, region),
        )
        .expect("runs");
    assert_eq!(first.stats.cache_hits(), 0);
    assert!(first.stats.computed() >= 6 * 16);
    assert!(evaluator.cache().len() as u64 == first.stats.computed());
    assert!(evaluator.cache().bytes() > 0);

    let second = evaluator
        .evaluate(
            &jobs,
            &compiled(&graph, &registry),
            &request(&outputs, region),
        )
        .expect("runs");
    assert_eq!(second.stats.computed(), 0);
    // Every piece of the output node was a hit, so nothing upstream was run or loaded
    // (PROC-04): the run touched exactly the output node's pieces.
    let output_pieces = first.stats.nodes.last().expect("stats").pieces;
    assert_eq!(second.stats.nodes.len(), 1);
    assert_eq!(second.stats.nodes[0].node, NodeStableId(6));
    assert_eq!(second.stats.cache_hits(), u64::from(output_pieces));
    assert_same(&second, &first, "cached");

    // Change the second blur: nodes 1 to 4 come from the cache, 5 and 6 are computed. The
    // larger halo also asks nodes 1 to 4 for a wider margin, so a few of their edge pieces
    // are new; the pieces they share with the first run are hits.
    let changed = stack(2, 2);
    let third = evaluator
        .evaluate(
            &jobs,
            &compiled(&changed, &registry),
            &request(&outputs, region),
        )
        .expect("runs");
    for stats in &third.stats.nodes {
        if stats.node.0 >= 5 {
            assert_eq!(stats.cache_hits, 0, "node {}", stats.node);
        } else {
            assert!(stats.cache_hits >= 9, "node {}: {stats:?}", stats.node);
        }
    }
    let fresh = run(&changed, &outputs, region, 8, &jobs).expect("runs");
    assert_same(&third, &fresh, "after a change");

    // Another seed shares nothing.
    let mut reseeded = request(&outputs, region);
    reseeded.seed ^= 1;
    let fourth = evaluator
        .evaluate(&jobs, &compiled(&graph, &registry), &reseeded)
        .expect("runs");
    assert_eq!(fourth.stats.cache_hits(), 0);
    assert!(!field(&fourth, &outputs[0]).same_bits(&field(&first, &outputs[0])));

    evaluator.cache().clear();
    assert!(evaluator.cache().is_empty());
}

#[test]
fn a_cache_limit_drops_old_results_and_changes_no_output() {
    let registry = registry();
    let jobs = JobSystem::new(0);
    let outputs = [pin(6, "mask")];
    let region = GridRect::new(0, 0, 24, 24);
    let graph = compiled(&stack(1, 1), &registry);
    let unlimited = Evaluator::new(&registry, ProcCache::new(), EvalConfig { tile_size_m: 8.0 });
    let base = unlimited
        .evaluate(&jobs, &graph, &request(&outputs, region))
        .expect("runs");
    let held = unlimited.cache().bytes();

    let none = Evaluator::new(
        &registry,
        ProcCache::with_limit(0),
        EvalConfig { tile_size_m: 8.0 },
    );
    let out = none
        .evaluate(&jobs, &graph, &request(&outputs, region))
        .expect("runs");
    assert_same(&out, &base, "no cache");
    assert!(none.cache().is_empty());

    let half = Evaluator::new(
        &registry,
        ProcCache::with_limit(held / 2),
        EvalConfig { tile_size_m: 8.0 },
    );
    let out = half
        .evaluate(&jobs, &graph, &request(&outputs, region))
        .expect("runs");
    assert_same(&out, &base, "half cache");
    assert!(half.cache().bytes() <= held / 2 && !half.cache().is_empty());
    // The newest results are the ones kept: the last node's pieces are all still there.
    let again = half
        .evaluate(&jobs, &graph, &request(&outputs, region))
        .expect("runs");
    let last = again.stats.nodes.last().expect("stats");
    assert_eq!((last.node, last.cache_hits), (NodeStableId(6), last.pieces));
    assert_same(&again, &base, "half cache, second run");
}

/// Seed stability: a node's output depends on its own stable id, never on what else is in
/// the graph.
#[test]
fn adding_an_unrelated_node_changes_no_output() {
    let jobs = JobSystem::new(0);
    let outputs = [pin(6, "mask"), pin(5, "height")];
    let region = GridRect::new(-5, -5, 20, 20);
    let graph = stack(1, 1);
    let base = run(&graph, &outputs, region, 8, &jobs).expect("runs");

    let mut more = graph.clone();
    more.nodes.insert(0, hash(0, 3.0));
    more.nodes.push(blur(9, 3));
    more.edges.push(edge((0, "height"), (9, "height")));
    let with_more = run(&more, &outputs, region, 8, &jobs).expect("runs");
    assert_same(&with_more, &base, "with unrelated nodes");
    // The unrelated nodes did not run.
    assert_eq!(with_more.stats, base.stats);

    // The same node under another id is a different stream.
    let mut renamed = graph.clone();
    renamed.nodes[0].stable_id = NodeStableId(77);
    renamed.edges[0] = edge((77, "height"), (2, "height"));
    let other = run(&renamed, &outputs, region, 8, &jobs).expect("runs");
    assert!(!field(&other, &outputs[0]).same_bits(&field(&base, &outputs[0])));
}

#[test]
fn a_global_node_runs_once_over_the_region_and_its_readers_margin() {
    // hash(1) → level(2, global) → blur(3, r = 2) ; level.lowest → add(4).weight
    let graph = ProcGraph {
        nodes: vec![
            hash(1, 10.0),
            node(2, "toy.level@1", Params::new()),
            blur(3, 2),
            node(4, "toy.add@1", Params::new()),
        ],
        edges: vec![
            edge((1, "height"), (2, "height")),
            edge((2, "height"), (3, "height")),
            edge((3, "height"), (4, "a")),
            edge((2, "height"), (4, "b")),
            edge((2, "lowest"), (4, "weight")),
        ],
        ..ProcGraph::default()
    };
    let jobs = JobSystem::new(2);
    let outputs = [pin(4, "height"), pin(2, "lowest")];
    let region = GridRect::new(3, -7, 20, 13);
    let whole = run(&graph, &outputs, region, 1 << 12, &jobs).expect("whole");

    // By hand: the global node sees the region grown by the blur's halo.
    let domain = region.expand(2);
    let ctx = GenContext {
        seed: SEED,
        node: NodeStableId(1),
        region: domain,
        tile: None,
        resolution_m: 1.0,
        mode: EvalMode::Offline,
        sources: None,
    };
    let source = Field::from_fn(domain, |x, z| hash_value(&ctx, x, z, 10.0));
    let lowest = source.data().iter().copied().fold(f32::INFINITY, f32::min);
    let levelled = Field::from_fn(domain, |x, z| source.at(x, z) - lowest);
    let expected = Field::from_fn(region, |x, z| {
        blur_at(&levelled, x, z, 2) + levelled.at(x, z) * lowest
    });
    assert!(field(&whole, &outputs[0]).same_bits(&expected));
    assert_eq!(
        whole.get(&outputs[1]),
        Some(&PinData::Scalar(f64::from(lowest)))
    );

    for tile in [1, 3, 5, 16] {
        let tiled = run(&graph, &outputs, region, tile, &jobs).expect("tiled");
        assert_same(&tiled, &whole, &format!("tile {tile}"));
        let level = tiled
            .stats
            .nodes
            .iter()
            .find(|n| n.node == NodeStableId(2))
            .expect("level");
        assert_eq!(level.pieces, 1, "the global node ran once");
    }
}

/// A global node's result depends on the domain it ran over, so what is cached downstream of
/// it must not be reused when the domain changes.
#[test]
fn the_cache_tells_one_global_domain_from_another() {
    // hash(1) → level(2, global: subtracts the lowest sample of its domain) → blur(3).
    let graph = ProcGraph {
        nodes: vec![
            hash(1, 10.0),
            node(2, "toy.level@1", Params::new()),
            blur(3, 1),
        ],
        edges: vec![
            edge((1, "height"), (2, "height")),
            edge((2, "height"), (3, "height")),
        ],
        ..ProcGraph::default()
    };
    let registry = registry();
    let evaluator = Evaluator::new(&registry, ProcCache::new(), EvalConfig { tile_size_m: 8.0 });
    let jobs = JobSystem::new(0);
    let compiled = compiled(&graph, &registry);
    let outputs = [pin(3, "height")];
    let (small, wide) = (GridRect::new(0, 0, 16, 16), GridRect::new(0, 0, 64, 16));
    evaluator
        .evaluate(&jobs, &compiled, &request(&outputs, small))
        .expect("runs");
    // The wider run shares tiles with the first, but the level node saw more ground.
    let warm = evaluator
        .evaluate(&jobs, &compiled, &request(&outputs, wide))
        .expect("runs");
    let cold = run(&graph, &outputs, wide, 8, &jobs).expect("runs");
    assert_same(&warm, &cold, "a warm cache after another domain");
    // The source upstream of the global node does not depend on the domain and is reused.
    let source = warm
        .stats
        .nodes
        .iter()
        .find(|n| n.node == NodeStableId(1))
        .expect("ran");
    assert!(source.cache_hits > 0);
    let blurred = warm
        .stats
        .nodes
        .iter()
        .find(|n| n.node == NodeStableId(3))
        .expect("ran");
    assert_eq!(blurred.cache_hits, 0);
    // The same domain again is all hits.
    let again = evaluator
        .evaluate(&jobs, &compiled, &request(&outputs, wide))
        .expect("runs");
    assert_eq!(again.stats.computed(), 0);
}

#[test]
fn scalars_flow_between_tiled_nodes() {
    let graph = ProcGraph {
        nodes: vec![
            hash(1, 1.0),
            hash(2, 1.0),
            node(
                3,
                "toy.const@1",
                Params::new().with("value", ParamValue::Float(-2.5)),
            ),
            node(4, "toy.add@1", Params::new()),
        ],
        edges: vec![
            edge((1, "height"), (4, "a")),
            edge((2, "height"), (4, "b")),
            edge((3, "value"), (4, "weight")),
        ],
        ..ProcGraph::default()
    };
    let jobs = JobSystem::new(0);
    let region = GridRect::new(0, 0, 9, 9);
    let out = run(
        &graph,
        &[pin(4, "height"), pin(3, "value")],
        region,
        4,
        &jobs,
    )
    .expect("runs");
    let a = run(&graph, &[pin(1, "height")], region, 4, &jobs).expect("runs");
    let b = run(&graph, &[pin(2, "height")], region, 4, &jobs).expect("runs");
    let (a, b) = (field(&a, &pin(1, "height")), field(&b, &pin(2, "height")));
    let expected = Field::from_fn(region, |x, z| a.at(x, z) + b.at(x, z) * -2.5);
    assert!(field(&out, &pin(4, "height")).same_bits(&expected));
    assert_eq!(out.get(&pin(3, "value")), Some(&PinData::Scalar(-2.5)));
}

#[test]
fn only_the_nodes_an_output_depends_on_run() {
    let jobs = JobSystem::new(0);
    let out = run(
        &stack(1, 1),
        &[pin(2, "height")],
        GridRect::new(0, 0, 8, 8),
        8,
        &jobs,
    )
    .expect("runs");
    let ran: Vec<u64> = out.stats.nodes.iter().map(|n| n.node.0).collect();
    assert_eq!(ran, [1, 2]);
    // The blur's source covers one sample more on each side: 4 tiles of 8 touch it... the
    // region 0..8 grown by 1 is -1..9, which touches three tiles a side.
    assert_eq!(out.stats.nodes[0].pieces, 9);
    assert_eq!(out.stats.nodes[1].pieces, 1);
}

fn broken(how: &str, from_tile_x: i64) -> ProcGraph {
    ProcGraph {
        nodes: vec![node(
            1,
            "toy.broken@1",
            Params::new()
                .with("how", ParamValue::Text(how.into()))
                .with("from_tile_x", ParamValue::Int(from_tile_x)),
        )],
        ..ProcGraph::default()
    }
}

#[test]
fn a_failing_node_fails_the_run_with_its_reason() {
    let jobs = JobSystem::new(3);
    let region = GridRect::new(0, 0, 32, 8);
    let outputs = [pin(1, "height")];
    let reason = |how: &str| match run(&broken(how, i64::MIN), &outputs, region, 8, &jobs) {
        Err(ProcError::NodeFailed { node, reason }) => {
            assert_eq!(node.to_string(), "toy.broken@1");
            reason
        }
        other => panic!("{how}: {other:?}"),
    };
    assert!(reason("panic").contains("asked to panic at tile 0"));
    assert!(reason("rect").contains("not the region asked for"));
    assert!(reason("missing").contains("no value for output `height`"));
    assert!(reason("type").contains("declared Heightfield"));
    assert!(reason("extra").contains("does not declare"));
    // A node's own error comes back as it is.
    assert!(matches!(
        run(&broken("error", i64::MIN), &outputs, region, 8, &jobs),
        Err(ProcError::Param { reason, .. }) if reason.ends_with("tile 0")
    ));
    // Tiles 2 and 3 both fail: the error is tile 2's whichever job finishes first.
    for _ in 0..20 {
        assert!(matches!(
            run(&broken("error", 2), &outputs, region, 8, &jobs),
            Err(ProcError::Param { reason, .. }) if reason.ends_with("tile 2")
        ));
    }
    assert!(run(&broken("none", 0), &outputs, region, 8, &jobs).is_ok());
}

#[test]
fn bad_requests_are_refused() {
    let jobs = JobSystem::new(0);
    let graph = stack(1, 1);
    // An empty region, an unknown pin, an input pin.
    assert_eq!(
        run(
            &graph,
            &[pin(6, "mask")],
            GridRect::new(0, 0, 0, 4),
            8,
            &jobs
        ),
        Err(ProcError::EmptyRegion)
    );
    assert!(matches!(
        run(
            &graph,
            &[pin(6, "height")],
            GridRect::new(0, 0, 4, 4),
            8,
            &jobs
        ),
        Err(ProcError::Pin { .. })
    ));
    // A region too large for one piece to hold: a global node over 2^15 squared samples.
    let global = ProcGraph {
        nodes: vec![hash(1, 1.0), node(2, "toy.level@1", Params::new())],
        edges: vec![edge((1, "height"), (2, "height"))],
        ..ProcGraph::default()
    };
    assert!(matches!(
        run(
            &global,
            &[pin(2, "height")],
            GridRect::new(0, 0, 1 << 15, 1 << 15),
            64,
            &jobs
        ),
        Err(ProcError::TooLarge {
            node: NodeStableId(2),
            ..
        })
    ));
    // A requested output too large to stitch into one value, even though each tile is small.
    assert!(matches!(
        run(
            &graph,
            &[pin(2, "height")],
            GridRect::new(0, 0, 1 << 15, 1 << 15),
            64,
            &jobs
        ),
        Err(ProcError::TooLarge {
            node: NodeStableId(2),
            ..
        })
    ));
    // Regions at the ends of the lattice are refused, not overflowed.
    for region in [
        GridRect::new(i64::MAX - 2, 0, 8, 8),
        GridRect::new(0, i64::MIN, 8, 8),
        GridRect::new(0, 0, u32::MAX, u32::MAX),
    ] {
        assert!(
            run(&graph, &[pin(2, "height")], region, 8, &jobs).is_err(),
            "{region:?}"
        );
    }
    // A runtime run of a graph that holds an offline-only node.
    let registry = registry();
    let evaluator = Evaluator::new(&registry, ProcCache::new(), EvalConfig::default());
    let mut runtime = request(&[pin(1, "height")], GridRect::new(0, 0, 4, 4));
    runtime.mode = EvalMode::Runtime { budget_us: 1000 };
    assert!(matches!(
        evaluator.evaluate(&jobs, &compiled(&broken("none", 0), &registry), &runtime),
        Err(ProcError::OfflineNodeAtRuntime(_))
    ));
    // No outputs: nothing runs.
    let nothing = run(&graph, &[], GridRect::new(0, 0, 4, 4), 8, &jobs).expect("runs");
    assert!(nothing.outputs.is_empty() && nothing.stats.nodes.is_empty());
}

#[test]
fn a_cancelled_run_stops() {
    let registry = registry();
    let evaluator = Evaluator::new(&registry, ProcCache::new(), EvalConfig { tile_size_m: 4.0 });
    let jobs = JobSystem::new(2);
    let graph = compiled(&stack(1, 1), &registry);
    let req = request(&[pin(6, "mask")], GridRect::new(0, 0, 32, 32));
    let cancel = CancelToken::new();
    assert!(!cancel.is_cancelled());
    cancel.cancel();
    assert_eq!(
        evaluator.evaluate_with_cancel(&jobs, &graph, &req, &cancel),
        Err(ProcError::Cancelled)
    );
    assert!(evaluator.cache().is_empty());
    // The evaluator is still usable.
    assert!(evaluator.evaluate(&jobs, &graph, &req).is_ok());
}

#[test]
fn the_tile_size_setting_sets_the_tile_in_samples() {
    use euc_reflect::settings::SettingValue;
    assert_eq!(euc_procgen::TILE_SIZE_M, "procgen.tile_size_m");
    let config = EvalConfig::default();
    assert_eq!(config.tile_size_m, 512.0);
    assert_eq!(config.tile_samples(1.0), 512);
    assert_eq!(config.tile_samples(2.0), 256);
    assert_eq!(config.tile_samples(0.5), 1024);
    // Not a whole number of samples: the nearest; never less than one.
    assert_eq!(config.tile_samples(3.0), 171);
    assert_eq!(config.tile_samples(4096.0), 1);
    assert_eq!(
        config.with_tile_size(&SettingValue::Int(64)).tile_size_m,
        64.0
    );
    assert_eq!(
        config.with_tile_size(&SettingValue::Bool(true)).tile_size_m,
        512.0
    );
    assert_eq!(
        config.with_tile_size(&SettingValue::Int(0)).tile_size_m,
        512.0
    );
    // The context a node sees names its tile on that grid.
    let _ = TileKey::new(0, 0);
}
