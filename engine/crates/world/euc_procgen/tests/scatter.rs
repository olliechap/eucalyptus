//! PROC-08: scatter nodes. (They also run through the tiling gate with every other built-in
//! node, in `tests/nodes.rs`.)

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_kernel::JobSystem;
use euc_procgen::gate::check_tiling;
use euc_procgen::{
    compile, CompileOptions, Edge, EvalConfig, EvalMode, EvalRequest, Evaluator, Field, GenContext,
    GenOutput, GridRect, NodeDesc, NodeInputs, NodeInstance, NodeOutputs, NodeRegistry,
    NodeStableId, NodeTypeName, OutputElementId, ParamDesc, ParamValue, Params, PinData, PinDesc,
    PinRef, PinType, PlacementSet, PointSet, ProcCache, ProcError, ProcGraph, ProcNode,
};

const SEED: u64 = 0x73_6361_7474;

fn ty(name: &str) -> NodeTypeName {
    NodeTypeName::parse(name).expect("node type")
}

/// `test.half@1`: a mask that is `left` where world x < 0 and `right` elsewhere.
struct Half;

impl ProcNode for Half {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: ty("test.half@1"),
            category: "test".into(),
            inputs: vec![],
            outputs: vec![PinDesc::new("mask", PinType::Mask)],
            params: vec![
                ParamDesc::new("left", ParamValue::Float(0.0), ""),
                ParamDesc::new("right", ParamValue::Float(1.0), ""),
            ],
        }
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        _: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let (left, right) = (params.f32("left")?, params.f32("right")?);
        let field = Field::from_fn(ctx.region, |x, _| if x < 0 { left } else { right });
        Ok(NodeOutputs::new().with("mask", PinData::Mask(Arc::new(field))))
    }
}

/// `test.plane@1`: the height `a·x + b·z + c` in world metres.
struct Plane;

impl ProcNode for Plane {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: ty("test.plane@1"),
            category: "test".into(),
            inputs: vec![],
            outputs: vec![PinDesc::new("height", PinType::Heightfield)],
            params: vec![
                ParamDesc::new("a", ParamValue::Float(0.0), ""),
                ParamDesc::new("b", ParamValue::Float(0.0), ""),
                ParamDesc::new("c", ParamValue::Float(0.0), ""),
            ],
        }
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        _: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let (a, b, c) = (params.f64("a")?, params.f64("b")?, params.f64("c")?);
        let field = Field::from_fn(ctx.region, |x, z| {
            let [wx, wz] = GridRect::world(x, z, ctx.resolution_m);
            (a * wx + b * wz + c) as f32
        });
        Ok(NodeOutputs::new().with("height", PinData::Heightfield(Arc::new(field))))
    }
}

fn registry() -> NodeRegistry {
    let mut registry = NodeRegistry::new();
    euc_procgen::nodes::register(&mut registry).expect("registers");
    registry.register(Box::new(Half)).expect("registers");
    registry.register(Box::new(Plane)).expect("registers");
    registry
}

fn node(id: u64, node_type: &str, params: &[(&str, ParamValue)]) -> NodeInstance {
    let mut set = Params::new();
    for (name, value) in params {
        set.set(name, value.clone());
    }
    NodeInstance {
        stable_id: NodeStableId(id),
        node_type: ty(node_type),
        params: set,
    }
}

fn edge(from: (u64, &str), to: (u64, &str)) -> Edge {
    Edge {
        from: pin(from.0, from.1),
        to: pin(to.0, to.1),
    }
}

fn pin(node: u64, name: &str) -> PinRef {
    PinRef::new(NodeStableId(node), name)
}

fn f(value: f64) -> ParamValue {
    ParamValue::Float(value)
}

fn int(value: i64) -> ParamValue {
    ParamValue::Int(value)
}

fn graph(nodes: Vec<NodeInstance>, edges: Vec<Edge>) -> ProcGraph {
    ProcGraph {
        nodes,
        edges,
        ..ProcGraph::default()
    }
}

fn try_run(
    graph: &ProcGraph,
    output: PinRef,
    region: GridRect,
    resolution_m: f32,
    seed: u64,
) -> Result<GenOutput, ProcError> {
    let registry = registry();
    let options = CompileOptions {
        resolution_m,
        ..CompileOptions::default()
    };
    let compiled = compile(graph, &registry, &options)?;
    let request = EvalRequest {
        outputs: vec![output],
        region,
        seed,
        mode: EvalMode::Offline,
    };
    Evaluator::new(
        &registry,
        ProcCache::new(),
        EvalConfig { tile_size_m: 32.0 },
    )
    .evaluate(&JobSystem::new(2), &compiled, &request)
}

fn points_of(graph: &ProcGraph, id: u64, region: GridRect) -> Arc<PointSet> {
    points_at(graph, id, region, 1.0, SEED)
}

fn points_at(
    graph: &ProcGraph,
    id: u64,
    region: GridRect,
    resolution_m: f32,
    seed: u64,
) -> Arc<PointSet> {
    let out = try_run(graph, pin(id, "points"), region, resolution_m, seed).expect("runs");
    match &out.outputs[0].1 {
        PinData::PointSet(set) => Arc::clone(set),
        other => panic!("{other:?}"),
    }
}

fn placements_of(graph: &ProcGraph, id: u64, region: GridRect) -> Arc<PlacementSet> {
    let out = try_run(graph, pin(id, "placements"), region, 1.0, SEED).expect("runs");
    match &out.outputs[0].1 {
        PinData::Placements(set) => Arc::clone(set),
        other => panic!("{other:?}"),
    }
}

fn poisson(id: u64, params: &[(&str, ParamValue)]) -> NodeInstance {
    node(id, "scatter.poisson@1", params)
}

/// The least distance between two points of the set (brute force).
fn least_distance(set: &PointSet) -> f64 {
    let points = set.items();
    let mut least = f64::INFINITY;
    for (index, a) in points.iter().enumerate() {
        for b in &points[index + 1..] {
            least = least.min(((a.x - b.x).powi(2) + (a.z - b.z).powi(2)).sqrt());
        }
    }
    least
}

const REGION: GridRect = GridRect::new(-60, -40, 120, 100);

// ---------- poisson ----------

#[test]
fn points_keep_their_spacing_and_fill_the_region() {
    for (spacing, seed) in [(2.0, 1u64), (3.7, 2), (9.0, 3)] {
        let scatter = graph(vec![poisson(1, &[("spacing_m", f(spacing))])], vec![]);
        let set = points_at(&scatter, 1, REGION, 1.0, seed);
        assert!(
            least_distance(&set) >= spacing,
            "spacing {spacing}: two points {} apart",
            least_distance(&set)
        );
        // Three rounds fill most of what a Poisson-disc scatter can: at least 0.45 points per
        // spacing², where the densest possible packing is 1.15.
        let per_disc = set.len() as f64 * spacing * spacing / (120.0 * 100.0);
        assert!(
            (0.45..1.15).contains(&per_disc),
            "spacing {spacing}: {per_disc} points per spacing²"
        );
        // Every point is inside the region and in canonical order with a unique id.
        let mut ids = std::collections::BTreeSet::new();
        for point in set.items() {
            assert!((-60.0..60.0).contains(&point.x) && (-40.0..60.0).contains(&point.z));
            assert!(ids.insert(point.id));
        }
    }
}

#[test]
fn more_rounds_fill_more_and_never_break_the_spacing() {
    let count = |rounds: i64| {
        let scatter = graph(
            vec![poisson(
                1,
                &[("spacing_m", f(3.0)), ("rounds", int(rounds))],
            )],
            vec![],
        );
        let set = points_of(&scatter, 1, REGION);
        assert!(least_distance(&set) >= 3.0, "rounds {rounds}");
        set
    };
    let (one, two, five) = (count(1), count(2), count(5));
    assert!(
        one.len() < two.len() && two.len() < five.len(),
        "{} {} {}",
        one.len(),
        two.len(),
        five.len()
    );
    // A later round only adds: every point of round one is still there, in place.
    let later: BTreeMap<OutputElementId, (u64, u64)> = five
        .items()
        .iter()
        .map(|p| (p.id, (p.x.to_bits(), p.z.to_bits())))
        .collect();
    for point in one.items() {
        assert_eq!(
            later.get(&point.id),
            Some(&(point.x.to_bits(), point.z.to_bits()))
        );
    }
}

/// The scatter is laid out in world metres: the tile size, the worker count and the lattice
/// resolution change nothing.
#[test]
fn the_scatter_is_the_same_for_any_tiling_and_resolution() {
    let registry = registry();
    let scatter = graph(
        vec![poisson(
            1,
            &[
                ("spacing_m", f(2.5)),
                ("scale_min", f(0.5)),
                ("scale_max", f(2.0)),
                ("variants", int(4)),
            ],
        )],
        vec![],
    );
    let request = EvalRequest {
        outputs: vec![pin(1, "points")],
        region: GridRect::new(-31, -17, 70, 53),
        seed: SEED,
        mode: EvalMode::Offline,
    };
    check_tiling(
        &registry,
        &JobSystem::new(3),
        &scatter,
        &CompileOptions::default(),
        &request,
        &[4096.0, 5.0, 16.0, 11.0],
    )
    .unwrap_or_else(|failure| panic!("{failure}"));

    // An avoid radius much larger than the spacing: a point near a tile edge depends on a
    // candidate across the edge, which depends on an avoid point further out still.
    for rounds in [1, 3] {
        let both = graph(
            vec![
                poisson(1, &[("spacing_m", f(9.0))]),
                poisson(
                    2,
                    &[
                        ("spacing_m", f(1.2)),
                        ("rounds", int(rounds)),
                        ("avoid_radius_m", f(7.0)),
                    ],
                ),
            ],
            vec![edge((1, "points"), (2, "avoid"))],
        );
        let request = EvalRequest {
            outputs: vec![pin(2, "points")],
            ..request.clone()
        };
        check_tiling(
            &registry,
            &JobSystem::new(3),
            &both,
            &CompileOptions::default(),
            &request,
            &[4096.0, 4.0, 7.0, 16.0],
        )
        .unwrap_or_else(|failure| panic!("rounds {rounds}: {failure}"));
    }

    // The same world rectangle on a 1 m and a 0.25 m lattice: the same points, to the bit.
    let coarse = points_at(&scatter, 1, GridRect::new(-20, -10, 40, 30), 1.0, SEED);
    let fine = points_at(&scatter, 1, GridRect::new(-80, -40, 160, 120), 0.25, SEED);
    assert_eq!(coarse.len(), fine.len());
    for (a, b) in coarse.items().iter().zip(fine.items()) {
        assert_eq!(a, b);
    }
}

#[test]
fn a_point_set_stitched_from_a_window_is_the_whole_sets_window() {
    // A small region is exactly the part of a large region's scatter that lies inside it.
    let scatter = graph(vec![poisson(1, &[("spacing_m", f(3.0))])], vec![]);
    let whole = points_of(&scatter, 1, REGION);
    let window = GridRect::new(-7, 3, 30, 25);
    let part = points_of(&scatter, 1, window);
    let expected: Vec<_> = whole
        .items()
        .iter()
        .filter(|p| (-7.0..23.0).contains(&p.x) && (3.0..28.0).contains(&p.z))
        .copied()
        .collect();
    assert!(!expected.is_empty());
    assert_eq!(part.items(), expected.as_slice());
}

#[test]
fn points_get_a_rotation_a_scale_and_a_variant() {
    let scatter = graph(
        vec![poisson(
            1,
            &[
                ("spacing_m", f(2.0)),
                ("scale_min", f(0.8)),
                ("scale_max", f(1.6)),
                ("variants", int(3)),
            ],
        )],
        vec![],
    );
    let set = points_of(&scatter, 1, REGION);
    let mut variants = [0usize; 3];
    let (mut least, mut most) = (f32::MAX, f32::MIN);
    for point in set.items() {
        assert!((0.0..std::f32::consts::TAU + 1.0e-5).contains(&point.yaw));
        assert!((0.8..=1.6).contains(&point.scale));
        least = least.min(point.scale);
        most = most.max(point.scale);
        variants[point.variant as usize] += 1;
    }
    // The range is used, and the variants are dealt about evenly.
    assert!(least < 0.9 && most > 1.5);
    for count in variants {
        assert!(
            count * 3 > set.len() / 2 && count * 3 < set.len() * 2,
            "{variants:?}"
        );
    }
    let yaws: std::collections::BTreeSet<u32> =
        set.items().iter().map(|p| p.yaw.to_bits()).collect();
    assert!(yaws.len() > set.len() / 2);
    // A scale range the wrong way round is refused.
    let bad = graph(
        vec![poisson(1, &[("scale_min", f(2.0)), ("scale_max", f(1.0))])],
        vec![],
    );
    assert!(matches!(
        try_run(&bad, pin(1, "points"), REGION, 1.0, SEED),
        Err(ProcError::Param { name, .. }) if name == "scale_max"
    ));
}

#[test]
fn the_seed_moves_the_points_and_other_nodes_do_not() {
    let scatter = graph(vec![poisson(1, &[("spacing_m", f(3.0))])], vec![]);
    let base = points_of(&scatter, 1, REGION);
    // Another seed is another scatter.
    let other = points_at(&scatter, 1, REGION, 1.0, SEED + 1);
    assert!(!base.same_bits(&other));
    // Another node in the graph changes nothing; the same node under another id is another
    // scatter with other ids.
    let mut more = scatter.clone();
    more.nodes.push(poisson(2, &[("spacing_m", f(5.0))]));
    assert!(points_of(&more, 1, REGION).same_bits(&base));
    let second = points_of(&more, 2, REGION);
    let ids: std::collections::BTreeSet<_> = base.items().iter().map(|p| p.id).collect();
    assert!(second.items().iter().all(|p| !ids.contains(&p.id)));
}

#[test]
fn a_density_mask_thins_the_scatter() {
    let with_density = |left: f64, right: f64, share: f64| {
        let scatter = graph(
            vec![
                node(2, "test.half@1", &[("left", f(left)), ("right", f(right))]),
                poisson(1, &[("spacing_m", f(2.0)), ("density", f(share))]),
            ],
            vec![edge((2, "mask"), (1, "density"))],
        );
        let set = points_of(&scatter, 1, REGION);
        assert!(least_distance(&set) >= 2.0);
        let left = set.items().iter().filter(|p| p.x < 0.0).count();
        (left, set.len() - left)
    };
    // No density on the left: no points there. Full on the right.
    let (left, right) = with_density(0.0, 1.0, 1.0);
    assert_eq!(left, 0);
    assert!(right > 500);
    // A tenth of the candidates on the left: far fewer points than on the right.
    let (left, right) = with_density(0.1, 1.0, 1.0);
    assert!(left > 20 && left * 3 < right, "{left} vs {right}");
    // The parameter scales the mask; zero is nothing at all.
    let (left_half, right_half) = with_density(1.0, 1.0, 0.2);
    assert!(left_half + right_half < (left + right) && left_half > 50);
    assert_eq!(with_density(1.0, 1.0, 0.0), (0, 0));
}

#[test]
fn excluded_ground_and_the_surroundings_of_other_points_stay_empty() {
    // An exclude mask: nothing on the right half.
    let scatter = graph(
        vec![
            node(2, "test.half@1", &[("left", f(0.0)), ("right", f(1.0))]),
            poisson(1, &[("spacing_m", f(2.0))]),
        ],
        vec![edge((2, "mask"), (1, "exclude"))],
    );
    let set = points_of(&scatter, 1, REGION);
    assert!(set.len() > 500 && set.items().iter().all(|p| p.x < 0.0));
    // The level decides: a mask of 0.4 excludes only below a level of 0.4.
    let level = |level: f64| {
        let scatter = graph(
            vec![
                node(2, "test.half@1", &[("left", f(0.4)), ("right", f(0.4))]),
                poisson(1, &[("spacing_m", f(2.0)), ("exclude_level", f(level))]),
            ],
            vec![edge((2, "mask"), (1, "exclude"))],
        );
        points_of(&scatter, 1, REGION).len()
    };
    assert_eq!(level(0.3), 0);
    assert!(level(0.5) > 1000);

    // Avoid: small things keep 4 m clear of big things, and are still dense elsewhere.
    let both = graph(
        vec![
            poisson(1, &[("spacing_m", f(12.0))]),
            poisson(2, &[("spacing_m", f(1.5)), ("avoid_radius_m", f(4.0))]),
        ],
        vec![edge((1, "points"), (2, "avoid"))],
    );
    let (big, small) = (points_of(&both, 1, REGION), points_of(&both, 2, REGION));
    assert!(big.len() > 20 && small.len() > 1000);
    for a in big.items() {
        for b in small.items() {
            let distance = ((a.x - b.x).powi(2) + (a.z - b.z).powi(2)).sqrt();
            assert!(distance >= 4.0, "a small point {distance} m from a big one");
        }
    }
    assert!(least_distance(&small) >= 1.5);
}

#[test]
fn ids_name_lattice_cells_and_survive_a_parameter_change() {
    let at = |params: &[(&str, ParamValue)]| -> BTreeMap<OutputElementId, (u64, u64)> {
        let scatter = graph(vec![poisson(1, params)], vec![]);
        points_of(&scatter, 1, REGION)
            .items()
            .iter()
            .map(|p| (p.id, (p.x.to_bits(), p.z.to_bits())))
            .collect()
    };
    let full = at(&[("spacing_m", f(3.0))]);
    let thinned = at(&[("spacing_m", f(3.0)), ("density", f(0.5))]);
    let rescaled = at(&[("spacing_m", f(3.0)), ("scale_max", f(3.0))]);
    // A change that does not move points keeps every id.
    assert_eq!(rescaled, full);
    // Thinning removes and adds points, but an id that is in both runs is the same place.
    let shared: Vec<_> = thinned.keys().filter(|id| full.contains_key(id)).collect();
    assert!(
        shared.len() > thinned.len() / 4,
        "{} of {} ids survived",
        shared.len(),
        thinned.len()
    );
    for id in shared {
        assert_eq!(thinned[id], full[id]);
    }
}

#[test]
fn a_spacing_too_fine_for_the_piece_is_refused() {
    let scatter = graph(vec![poisson(1, &[("spacing_m", f(0.05))])], vec![]);
    // One 512 m tile at 0.05 m spacing is two hundred million cells.
    let registry = registry();
    let compiled = compile(&scatter, &registry, &CompileOptions::default()).expect("compiles");
    let request = EvalRequest {
        outputs: vec![pin(1, "points")],
        region: GridRect::new(0, 0, 512, 512),
        seed: SEED,
        mode: EvalMode::Offline,
    };
    let result = Evaluator::new(&registry, ProcCache::new(), EvalConfig::default()).evaluate(
        &JobSystem::new(0),
        &compiled,
        &request,
    );
    assert!(
        matches!(&result, Err(ProcError::Param { name, .. }) if name == "spacing_m"),
        "{result:?}"
    );
}

/// Pinned output: a change to this hash moves every scattered thing in every world, and
/// needs a person's approval and a version bump of the node.
#[test]
fn scatter_output_is_pinned() {
    let scatter = graph(
        vec![poisson(
            1,
            &[
                ("spacing_m", f(3.0)),
                ("scale_max", f(2.0)),
                ("variants", int(5)),
            ],
        )],
        vec![],
    );
    let set = points_of(&scatter, 1, GridRect::new(-32, -32, 64, 64));
    let hex: String = set
        .content_hash()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(
        (set.len(), hex.as_str()),
        (
            229,
            "75593e457665fd4dbcba5f34910d383bb8cc9004e51f6d2b58cdc743815f66f4"
        )
    );
}

// ---------- filter, exclude, merge ----------

#[test]
fn filter_keeps_the_points_a_mask_allows() {
    let filtered = |left: f64, right: f64, params: &[(&str, ParamValue)]| {
        let scatter = graph(
            vec![
                poisson(1, &[("spacing_m", f(2.0))]),
                node(2, "test.half@1", &[("left", f(left)), ("right", f(right))]),
                node(3, "scatter.filter@1", params),
            ],
            vec![
                edge((1, "points"), (3, "points")),
                edge((2, "mask"), (3, "mask")),
            ],
        );
        (
            points_of(&scatter, 1, REGION),
            points_of(&scatter, 3, REGION),
        )
    };
    // Default: keep where the mask is at least 0.5.
    let (all, kept) = filtered(0.2, 0.9, &[]);
    let expected: Vec<_> = all.items().iter().filter(|p| p.x >= 0.0).copied().collect();
    assert_eq!(kept.items(), expected.as_slice());
    // A band: 0.1 to 0.3 keeps the left only.
    let (all, kept) = filtered(0.2, 0.9, &[("min", f(0.1)), ("max", f(0.3))]);
    assert_eq!(kept.len(), all.items().iter().filter(|p| p.x < 0.0).count());
    assert!(kept.items().iter().all(|p| p.x < 0.0));
    // By chance: about a fifth survive on the left and nine tenths on the right, and the same
    // ones every time.
    let (all, kept) = filtered(
        0.2,
        0.9,
        &[("min", f(0.0)), ("by_chance", ParamValue::Bool(true))],
    );
    let share = |keep_left: bool| {
        let total = all
            .items()
            .iter()
            .filter(|p| (p.x < 0.0) == keep_left)
            .count() as f64;
        kept.items()
            .iter()
            .filter(|p| (p.x < 0.0) == keep_left)
            .count() as f64
            / total
    };
    assert!((share(true) - 0.2).abs() < 0.06, "{}", share(true));
    assert!((share(false) - 0.9).abs() < 0.06, "{}", share(false));
    let (_, again) = filtered(
        0.2,
        0.9,
        &[("min", f(0.0)), ("by_chance", ParamValue::Bool(true))],
    );
    assert!(again.same_bits(&kept));
    // Kept points are unchanged: same id, place, rotation.
    let by_id: BTreeMap<_, _> = all.items().iter().map(|p| (p.id, *p)).collect();
    assert!(kept.items().iter().all(|p| by_id.get(&p.id) == Some(p)));
}

#[test]
fn exclude_drops_points_near_another_set_and_merge_joins_two() {
    let nodes = vec![
        poisson(1, &[("spacing_m", f(2.0))]),
        poisson(2, &[("spacing_m", f(10.0))]),
        node(3, "scatter.exclude@1", &[("radius_m", f(3.0))]),
        node(4, "scatter.merge@1", &[]),
        node(5, "scatter.merge@1", &[]),
    ];
    let edges = vec![
        edge((1, "points"), (3, "points")),
        edge((2, "points"), (3, "other")),
        // Big points and the small points that keep clear of them.
        edge((2, "points"), (4, "a")),
        edge((3, "points"), (4, "b")),
        // A set merged with itself.
        edge((1, "points"), (5, "a")),
        edge((1, "points"), (5, "b")),
    ];
    let scene = graph(nodes, edges);
    // Big points just outside the region still push small points away from its edge.
    let (small, big) = (
        points_of(&scene, 1, REGION),
        points_of(&scene, 2, REGION.expand(4)),
    );
    let clear = points_of(&scene, 3, REGION);
    // Exactly the small points at least 3 m from every big point.
    let expected: Vec<_> = small
        .items()
        .iter()
        .filter(|p| {
            big.items()
                .iter()
                .all(|b| ((b.x - p.x).powi(2) + (b.z - p.z).powi(2)).sqrt() >= 3.0)
        })
        .copied()
        .collect();
    assert!(expected.len() < small.len() && expected.len() > small.len() / 2);
    assert_eq!(clear.items(), expected.as_slice());

    let merged = points_of(&scene, 4, REGION);
    assert_eq!(
        merged.len(),
        points_of(&scene, 2, REGION).len() + clear.len()
    );
    assert!(least_distance(&merged) >= 2.0);
    // A set merged with itself is itself.
    assert!(points_of(&scene, 5, REGION).same_bits(&small));
}

// ---------- place ----------

#[test]
fn place_puts_named_things_on_the_ground() {
    let scene = |templates: &[&str], sink: f64, with_height: bool| {
        let names = ParamValue::List(
            templates
                .iter()
                .map(|name| ParamValue::Text((*name).into()))
                .collect(),
        );
        let mut nodes = vec![
            poisson(1, &[("spacing_m", f(4.0)), ("variants", int(3))]),
            node(
                3,
                "scatter.place@1",
                &[("templates", names), ("sink_m", f(sink))],
            ),
        ];
        let mut edges = vec![edge((1, "points"), (3, "points"))];
        if with_height {
            nodes.push(node(
                2,
                "test.plane@1",
                &[("a", f(0.25)), ("b", f(-0.5)), ("c", f(10.0))],
            ));
            edges.push(edge((2, "height"), (3, "height")));
        }
        graph(nodes, edges)
    };
    let with_height = scene(&["oak", "birch", "rock"], 0.2, true);
    let points = points_of(&with_height, 1, REGION);
    let placed = placements_of(&with_height, 3, REGION);
    assert_eq!(placed.len(), points.len());
    let by_place: BTreeMap<(u64, u64), _> = points
        .items()
        .iter()
        .map(|p| ((p.x.to_bits(), p.z.to_bits()), *p))
        .collect();
    let mut ids = std::collections::BTreeSet::new();
    let mut used = std::collections::BTreeSet::new();
    for item in placed.items() {
        let point = by_place[&(item.pos[0].to_bits(), item.pos[2].to_bits())];
        // On the plane, less the sink: between samples a plane is exact.
        let ground = 0.25 * point.x - 0.5 * point.z + 10.0;
        assert!(
            (item.pos[1] - (ground - 0.2)).abs() < 1.0e-3,
            "{} vs {}",
            item.pos[1],
            ground - 0.2
        );
        assert_eq!(
            item.template,
            ["oak", "birch", "rock"][point.variant as usize]
        );
        assert_eq!((item.yaw, item.scale), (point.yaw, point.scale));
        // The placement's id is its own, derived from the point's.
        assert_eq!(item.id, point.id.derived(NodeStableId(3)));
        assert!(ids.insert(item.id));
        used.insert(item.template.clone());
    }
    assert_eq!(used.len(), 3);

    // No height connected: on the zero plane, less the sink. Fewer names than variants wrap.
    let flat = placements_of(&scene(&["bush"], 1.5, false), 3, REGION);
    assert!(flat
        .items()
        .iter()
        .all(|item| item.pos[1] == -1.5 && item.template == "bush"));

    // Template names must be names.
    for bad in [
        ParamValue::List(vec![]),
        ParamValue::List(vec![ParamValue::Int(1)]),
        ParamValue::List(vec![ParamValue::Text(String::new())]),
    ] {
        let graph = graph(
            vec![
                poisson(1, &[]),
                node(3, "scatter.place@1", &[("templates", bad)]),
            ],
            vec![edge((1, "points"), (3, "points"))],
        );
        assert!(matches!(
            try_run(&graph, pin(3, "placements"), REGION, 1.0, SEED),
            Err(ProcError::Param { name, .. }) if name == "templates"
        ));
    }
}

// ---------- alignment and clusters (PROC-18) ----------

#[test]
fn an_aligned_placement_leans_toward_the_ground_by_its_weight() {
    // A plane rising 0.5 m a metre along X: its normal is (-0.5, 1, 0) normalised.
    let scene = |align: f64| {
        graph(
            vec![
                poisson(1, &[("spacing_m", f(5.0))]),
                node(2, "test.plane@1", &[("a", f(0.5)), ("c", f(3.0))]),
                node(3, "scatter.place@1", &[("align_to_normal", f(align))]),
            ],
            vec![
                edge((1, "points"), (3, "points")),
                edge((2, "height"), (3, "height")),
            ],
        )
    };
    let tilt = |up: [f32; 3]| f64::from(up[1]).clamp(-1.0, 1.0).acos().to_degrees();
    let slope = 0.5f64.atan().to_degrees();
    let mut last = -1.0;
    for align in [0.0, 0.25, 0.5, 0.75, 1.0] {
        let placed = placements_of(&scene(align), 3, REGION);
        assert!(!placed.is_empty());
        let first = placed.items()[0].up;
        for item in placed.items() {
            let up = item.up;
            let len = up.iter().map(|v| v * v).sum::<f32>().sqrt();
            assert!((len - 1.0).abs() < 1e-6, "{up:?}");
            // On a plane every placement leans the same way: downhill, along -X.
            assert_eq!(up, first);
            assert!(up[0] <= 0.0 && up[2] == 0.0, "{up:?}");
        }
        let t = tilt(first);
        assert!(t > last, "{align}: {t} after {last}");
        last = t;
        if align == 0.0 {
            assert_eq!(first, euc_procgen::Placement::UPRIGHT);
        }
        if align == 1.0 {
            assert!((t - slope).abs() < 1e-4, "{t} vs {slope}");
        }
        if align == 0.5 {
            // The normalised blend: half of the way in the vector, a little under in angle.
            assert!(t > slope * 0.4 && t < slope * 0.5, "{t}");
        }
    }
}

#[test]
fn upright_placements_hash_as_before_and_alignment_passes_the_tiling_gate() {
    let registry = registry();
    let scene = graph(
        vec![
            poisson(1, &[("spacing_m", f(3.0))]),
            node(2, "test.plane@1", &[("a", f(0.3)), ("b", f(-0.2))]),
            node(3, "scatter.place@1", &[("align_to_normal", f(0.7))]),
        ],
        vec![
            edge((1, "points"), (3, "points")),
            edge((2, "height"), (3, "height")),
        ],
    );
    let request = EvalRequest {
        outputs: vec![pin(3, "placements")],
        region: GridRect::new(-31, -17, 70, 53),
        seed: SEED,
        mode: EvalMode::Offline,
    };
    check_tiling(
        &registry,
        &JobSystem::new(3),
        &scene,
        &CompileOptions::default(),
        &request,
        &[4096.0, 5.0, 16.0],
    )
    .unwrap_or_else(|failure| panic!("{failure}"));

    // An upright placement's content hash leaves the up axis out, as it was before the field.
    let upright = euc_procgen::Placement {
        id: OutputElementId(7),
        template: "rock".into(),
        pos: [1.0, 2.0, 3.0],
        yaw: 0.5,
        scale: 1.25,
        up: euc_procgen::Placement::UPRIGHT,
    };
    let leaning = euc_procgen::Placement {
        up: [0.6, 0.8, 0.0],
        ..upright.clone()
    };
    let hash = |p: &euc_procgen::Placement| {
        PlacementSet::new(GridRect::new(0, 0, 8, 8), 1.0, vec![p.clone()])
            .unwrap()
            .content_hash()
    };
    assert_ne!(hash(&upright), hash(&leaning));
}

fn clustered(params: &[(&str, ParamValue)]) -> ProcGraph {
    let mut all = vec![("spacing_m", f(9.0))];
    all.extend(params.iter().cloned());
    graph(vec![poisson(1, &all)], vec![])
}

#[test]
fn clusters_put_children_around_their_parents() {
    let cluster = [
        ("cluster_min", int(3)),
        ("cluster_max", int(5)),
        ("cluster_radius_m", f(2.5)),
    ];
    let parents = points_of(&clustered(&[]), 1, REGION);
    let all = points_of(&clustered(&cluster), 1, REGION);
    let parent_ids: BTreeMap<OutputElementId, (f64, f64)> =
        parents.items().iter().map(|p| (p.id, (p.x, p.z))).collect();
    // The parents are all still there, in place.
    for point in all.items() {
        if let Some(&(x, z)) = parent_ids.get(&point.id) {
            assert_eq!((point.x, point.z), (x, z));
        }
    }
    let cell = 9.0 / std::f64::consts::SQRT_2;
    let mut children_of: BTreeMap<OutputElementId, usize> = BTreeMap::new();
    for child in all
        .items()
        .iter()
        .filter(|p| !parent_ids.contains_key(&p.id))
    {
        // Within the radius of a parent, named by the parent's lattice cell and its index.
        let parent = parents
            .items()
            .iter()
            .filter(|p| ((p.x - child.x).powi(2) + (p.z - child.z).powi(2)).sqrt() <= 2.5 + 1e-9)
            .find(|p| {
                let (cx, cz) = ((p.x / cell).floor() as i64, (p.z / cell).floor() as i64);
                (1..=5).any(|i| OutputElementId::in_cell(NodeStableId(1), cx, cz, i) == child.id)
            })
            .unwrap_or_else(|| panic!("{child:?} has no parent"));
        *children_of.entry(parent.id).or_default() += 1;
    }
    // Parents well inside the region have all their children: 3 to 5.
    for parent in parents.items() {
        let inner = (-57.0..57.0).contains(&parent.x) && (-37.0..57.0).contains(&parent.z);
        let n = children_of.get(&parent.id).copied().unwrap_or(0);
        assert!(n <= 5, "{n}");
        if inner {
            assert!((3..=5).contains(&n), "{parent:?}: {n} children");
        }
    }
    let counts: std::collections::BTreeSet<usize> = children_of.values().copied().collect();
    assert!(counts.len() >= 2, "the count varies: {counts:?}");

    // Without the parents: only the children.
    let mut without = cluster.to_vec();
    without.push(("cluster_keep_parent", ParamValue::Bool(false)));
    let children = points_of(&clustered(&without), 1, REGION);
    assert_eq!(children.len(), all.len() - parents.len());
    assert!(children
        .items()
        .iter()
        .all(|p| !parent_ids.contains_key(&p.id)));

    // Fewer most than least is refused.
    let bad = clustered(&[
        ("cluster_min", int(4)),
        ("cluster_max", int(2)),
        ("cluster_radius_m", f(1.0)),
    ]);
    assert!(try_run(&bad, pin(1, "points"), REGION, 1.0, SEED).is_err());
}

#[test]
fn clusters_pass_the_tiling_gate() {
    let registry = registry();
    // Clusters wider than the spacing and the tiles, kept off a mask and another set.
    let scene = graph(
        vec![
            poisson(2, &[("spacing_m", f(11.0))]),
            node(3, "test.half@1", &[("left", f(0.0)), ("right", f(1.0))]),
            poisson(
                1,
                &[
                    ("spacing_m", f(6.0)),
                    ("cluster_min", int(2)),
                    ("cluster_max", int(7)),
                    ("cluster_radius_m", f(8.0)),
                    ("avoid_radius_m", f(1.5)),
                    ("exclude_level", f(0.5)),
                ],
            ),
        ],
        vec![
            edge((2, "points"), (1, "avoid")),
            edge((3, "mask"), (1, "exclude")),
        ],
    );
    let request = EvalRequest {
        outputs: vec![pin(1, "points")],
        region: GridRect::new(-31, -17, 70, 53),
        seed: SEED,
        mode: EvalMode::Offline,
    };
    check_tiling(
        &registry,
        &JobSystem::new(3),
        &scene,
        &CompileOptions::default(),
        &request,
        &[4096.0, 4.0, 7.0, 16.0],
    )
    .unwrap_or_else(|failure| panic!("{failure}"));
    // Children keep off the excluded half and the avoided points.
    let set = points_of(&scene, 1, GridRect::new(-31, -17, 70, 53));
    assert!(!set.is_empty());
    assert!(set.items().iter().all(|p| p.x < 0.0));
}
