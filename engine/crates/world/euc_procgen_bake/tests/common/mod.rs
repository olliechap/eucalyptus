//! A small world for bake tests: a noise height field, a poisson scatter thinned by a noise
//! mask (its share an exposed parameter), placements on the ground, and two test splines.

#![allow(dead_code)]

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use euc_ddc::{DerivedDataCache, StepRunner};
use euc_procgen::{
    Edge, ExposedParam, GenContext, GenSpline, GridRect, NodeDesc, NodeInputs, NodeInstance,
    NodeOutputs, NodeRegistry, NodeStableId, NodeTypeName, OutputElementId, ParamDesc, ParamValue,
    Params, PinData, PinDesc, PinRef, PinType, ProcError, ProcGraph, ProcNode, SplineClass,
    SplineSet, SplineVertex,
};
use euc_procgen_bake::{BakeOutput, BakeSpec};

pub const HEIGHT: u64 = 1;
pub const DENSITY: u64 = 2;
pub const SCATTER: u64 = 3;
pub const PLACE: u64 = 4;
pub const LINES: u64 = 5;

/// `test.lines@1`: two fixed splines, a road and a river, whole wherever they reach.
pub struct Lines;

impl ProcNode for Lines {
    fn desc(&self) -> NodeDesc {
        NodeDesc {
            name: NodeTypeName::parse("test.lines@1").expect("type"),
            category: "test".into(),
            inputs: vec![],
            outputs: vec![PinDesc::new("splines", PinType::SplineSet)],
            params: vec![ParamDesc::new("width_m", ParamValue::Float(6.0), "")],
        }
    }

    fn evaluate(
        &self,
        ctx: &GenContext,
        params: &Params,
        _: &NodeInputs<'_>,
    ) -> Result<NodeOutputs, ProcError> {
        let width = params.f32("width_m")?;
        let line = |index: u32, class, from: [f64; 3], to: [f64; 3]| GenSpline {
            id: OutputElementId::in_cell(ctx.node, 0, 0, index),
            class,
            tag: "test".into(),
            lanes_each_way: 1,
            speed_limit_mps: 20.0,
            points: [from, to]
                .into_iter()
                .map(|pos| SplineVertex {
                    pos,
                    width_m: width,
                    bank_rad: 0.0,
                })
                .collect(),
        };
        let set = SplineSet::new(
            ctx.region,
            ctx.resolution_m,
            vec![
                line(0, SplineClass::Road, [-30.0, 1.0, -20.0], [60.0, 2.0, 25.0]),
                line(1, SplineClass::River, [10.0, 0.0, -30.0], [12.0, 0.0, 30.0]),
            ],
        )?;
        Ok(NodeOutputs::new().with("splines", PinData::SplineSet(Arc::new(set))))
    }
}

pub fn registry() -> NodeRegistry {
    let mut registry = NodeRegistry::new();
    euc_procgen::nodes::register(&mut registry).expect("registers");
    registry.register(Box::new(Lines)).expect("registers");
    registry
}

pub fn node(id: u64, node_type: &str, params: &[(&str, ParamValue)]) -> NodeInstance {
    let mut set = Params::new();
    for (name, value) in params {
        set.set(name, value.clone());
    }
    NodeInstance {
        stable_id: NodeStableId(id),
        node_type: NodeTypeName::parse(node_type).expect("type"),
        params: set,
    }
}

pub fn pin(node: u64, name: &str) -> PinRef {
    PinRef::new(NodeStableId(node), name)
}

fn edge(from: (u64, &str), to: (u64, &str)) -> Edge {
    Edge {
        from: pin(from.0, from.1),
        to: pin(to.0, to.1),
    }
}

/// The world graph, with the scatter's spacing as given.
pub fn graph_with_spacing(spacing_m: f64) -> ProcGraph {
    let f = ParamValue::Float;
    ProcGraph {
        params: vec![ExposedParam {
            name: "density".into(),
            default: f(1.0),
            range: Some((0.0, 1.0)),
            unit: String::new(),
        }],
        nodes: vec![
            node(
                HEIGHT,
                "terrain.noise@1",
                &[
                    ("wavelength_m", f(64.0)),
                    ("octaves", ParamValue::Int(3)),
                    ("amplitude_m", f(10.0)),
                ],
            ),
            node(
                DENSITY,
                "mask.noise@1",
                &[("wavelength_m", f(48.0)), ("octaves", ParamValue::Int(2))],
            ),
            node(
                SCATTER,
                "scatter.poisson@1",
                &[
                    ("spacing_m", f(spacing_m)),
                    ("density", ParamValue::Exposed("density".into())),
                    ("variants", ParamValue::Int(2)),
                    ("scale_min", f(0.8)),
                    ("scale_max", f(1.2)),
                ],
            ),
            node(
                PLACE,
                "scatter.place@1",
                &[(
                    "templates",
                    ParamValue::List(vec![
                        ParamValue::Text("oak".into()),
                        ParamValue::Text("pine".into()),
                    ]),
                )],
            ),
            node(LINES, "test.lines@1", &[]),
        ],
        edges: vec![
            edge((DENSITY, "mask"), (SCATTER, "density")),
            edge((SCATTER, "points"), (PLACE, "points")),
            edge((HEIGHT, "height"), (PLACE, "height")),
        ],
        ..ProcGraph::default()
    }
}

pub fn graph() -> ProcGraph {
    graph_with_spacing(4.0)
}

/// The bake of every output over a 96 m by 64 m region at 1 m.
pub fn spec() -> BakeSpec {
    let output = |name: &str, pin: PinRef| BakeOutput {
        name: name.into(),
        pin,
        drift_m: 4.0,
        terrain: None,
    };
    BakeSpec {
        version: 1,
        name: "test_zone".into(),
        graph: "world/test_zone.procgraph.ron".into(),
        seed: 0x5eed,
        resolution_m: 1.0,
        region: GridRect::new(-32, -32, 96, 64),
        exposed: Params::new(),
        outputs: vec![
            output("height", pin(HEIGHT, "height")),
            output("points", pin(SCATTER, "points")),
            output("trees", pin(PLACE, "placements")),
            output("roads", pin(LINES, "splines")),
        ],
    }
}

/// A scratch folder of its own for one derived-data cache, emptied first.
pub fn scratch(name: &str) -> PathBuf {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir()
        .join("euc_procgen_bake_tests")
        .join(format!("{name}-{}-{n}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch folder");
    dir
}

pub fn ddc(dir: &std::path::Path) -> Arc<DerivedDataCache> {
    Arc::new(DerivedDataCache::open(dir, 1 << 30).expect("opens"))
}

pub fn runner(name: &str, workers: usize) -> StepRunner {
    StepRunner::new(ddc(&scratch(name))).with_workers(workers)
}

pub const PAINT_NODE: u64 = 6;
pub const PAINTED_DENSITY: u64 = 7;
pub const PAINT: &str = "world/test_zone.paint.procfield";

/// A `.procfield` of `kind` over `rect` at `resolution_m`, sample `(x, z)` being `f(x, z)`.
pub fn field_file(
    kind: euc_procgen_bake::FieldKind,
    resolution_m: f32,
    rect: GridRect,
    f: impl FnMut(i64, i64) -> f32,
) -> Vec<u8> {
    euc_procgen_bake::BakedField {
        kind,
        resolution_m,
        field: euc_procgen::Field::from_fn(rect, f),
    }
    .encode()
}

/// A painted density mask at 2 m a sample over the region, brighter towards `+x`, shifted by
/// `salt`.
pub fn paint(salt: f32) -> Vec<u8> {
    field_file(
        euc_procgen_bake::FieldKind::Mask,
        2.0,
        GridRect::new(-16, -16, 48, 32),
        |x, z| ((x + 16) as f32 / 48.0 + (z & 3) as f32 * 0.05 + salt).min(1.0),
    )
}

/// The world graph with the scatter's density the noise mask times a painted mask, read by a
/// source node.
pub fn painted_graph() -> ProcGraph {
    let mut graph = graph();
    graph.nodes.push(node(
        PAINT_NODE,
        "source.mask@1",
        &[("asset", ParamValue::Text(PAINT.into()))],
    ));
    graph.nodes.push(node(
        PAINTED_DENSITY,
        "mask.blend@1",
        &[("mode", ParamValue::Text("multiply".into()))],
    ));
    graph
        .edges
        .retain(|e| !(e.from == pin(DENSITY, "mask") && e.to == pin(SCATTER, "density")));
    graph.edges.extend([
        edge((DENSITY, "mask"), (PAINTED_DENSITY, "a")),
        edge((PAINT_NODE, "mask"), (PAINTED_DENSITY, "b")),
        edge((PAINTED_DENSITY, "mask"), (SCATTER, "density")),
    ]);
    graph
}
