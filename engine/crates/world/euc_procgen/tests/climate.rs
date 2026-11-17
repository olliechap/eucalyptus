//! PROC-07: climate and biome nodes. (They also run through the tiling gate with every other
//! built-in node, in `tests/nodes.rs`.)

use std::sync::Arc;

use euc_kernel::JobSystem;
use euc_procgen::nodes::climate::{biome_table, DEFAULT_BIOMES};
use euc_procgen::{
    compile, CompileOptions, Edge, EvalConfig, EvalMode, EvalRequest, Evaluator, Field, GridRect,
    NodeInstance, NodeRegistry, NodeStableId, NodeTypeName, ParamValue, Params, PinData, PinRef,
    ProcCache, ProcError, ProcGraph,
};

fn node(id: u64, node_type: &str, params: &[(&str, ParamValue)]) -> NodeInstance {
    let mut set = Params::new();
    for (name, value) in params {
        set.set(name, value.clone());
    }
    NodeInstance {
        stable_id: NodeStableId(id),
        node_type: NodeTypeName::parse(node_type).expect("node type"),
        params: set,
    }
}

fn edge(from: (u64, &str), to: (u64, &str)) -> Edge {
    Edge {
        from: PinRef::new(NodeStableId(from.0), from.1),
        to: PinRef::new(NodeStableId(to.0), to.1),
    }
}

fn f(value: f64) -> ParamValue {
    ParamValue::Float(value)
}

fn height(id: u64, metres: f64) -> NodeInstance {
    node(id, "terrain.constant@1", &[("value_m", f(metres))])
}

fn mask(id: u64, value: f64) -> NodeInstance {
    node(id, "mask.constant@1", &[("value", f(value))])
}

/// Runs the graph and returns node `id`'s `pin` over a 4 × 3 region away from the origin.
fn try_run(
    nodes: Vec<NodeInstance>,
    edges: Vec<Edge>,
    id: u64,
    pin: &str,
) -> Result<Arc<Field>, ProcError> {
    let mut registry = NodeRegistry::new();
    euc_procgen::nodes::register(&mut registry).expect("registers");
    let graph = ProcGraph {
        nodes,
        edges,
        ..ProcGraph::default()
    };
    let compiled = compile(&graph, &registry, &CompileOptions::default())?;
    let output = PinRef::new(NodeStableId(id), pin);
    let request = EvalRequest {
        outputs: vec![output.clone()],
        region: GridRect::new(-2, 1000, 4, 3),
        seed: 1,
        mode: EvalMode::Offline,
    };
    let out = Evaluator::new(&registry, ProcCache::new(), EvalConfig::default()).evaluate(
        &JobSystem::new(0),
        &compiled,
        &request,
    )?;
    Ok(Arc::clone(
        out.get(&output).and_then(PinData::field).expect("a field"),
    ))
}

fn run(nodes: Vec<NodeInstance>, edges: Vec<Edge>, id: u64, pin: &str) -> Arc<Field> {
    try_run(nodes, edges, id, pin).expect("runs")
}

fn close(a: f32, b: f32) -> bool {
    (a - b).abs() < 1.0e-5
}

fn temperature(metres: f64, params: &[(&str, ParamValue)]) -> Arc<Field> {
    run(
        vec![height(1, metres), node(2, "climate.temperature@1", params)],
        vec![edge((1, "height"), (2, "height"))],
        2,
        "mask",
    )
}

#[test]
fn temperature_falls_with_height_and_changes_with_latitude() {
    // Defaults: 20 °C at sea level, −10..30 °C is 0..1, so sea level is 0.75.
    assert!(temperature(0.0, &[]).data().iter().all(|v| close(*v, 0.75)));
    // 2 km up is 13 °C cooler: 7 °C, 0.425.
    assert!(temperature(2000.0, &[])
        .data()
        .iter()
        .all(|v| close(*v, 0.425)));
    // Below sea level is no warmer than sea level.
    assert!(temperature(-500.0, &[])
        .data()
        .iter()
        .all(|v| close(*v, 0.75)));
    assert!(temperature(700.0, &[("sea_level_m", f(700.0))])
        .data()
        .iter()
        .all(|v| close(*v, 0.75)));
    // High enough is the coldest the range knows; a hot base is the warmest.
    assert!(temperature(9000.0, &[]).data().iter().all(|v| *v == 0.0));
    assert!(temperature(0.0, &[("base_c", f(45.0))])
        .data()
        .iter()
        .all(|v| *v == 1.0));
    // Latitude: −5 °C per km toward +z. The region's rows are at z = 1000, 1001, 1002 m.
    let north = temperature(0.0, &[("north_c_per_km", f(-5.0))]);
    for (row, z) in [1000.0f64, 1001.0, 1002.0].iter().enumerate() {
        let expected = ((20.0 - 5.0 * z / 1000.0 + 10.0) / 40.0) as f32;
        assert!(close(north.at(0, 1000 + row as i64), expected));
    }
    assert!(north.at(0, 1000) > north.at(0, 1002));
    // A range that is not a range is refused.
    let bad = try_run(
        vec![
            height(1, 0.0),
            node(
                2,
                "climate.temperature@1",
                &[("min_c", f(30.0)), ("max_c", f(30.0))],
            ),
        ],
        vec![edge((1, "height"), (2, "height"))],
        2,
        "mask",
    );
    assert!(matches!(bad, Err(ProcError::Param { name, .. }) if name == "max_c"));
}

#[test]
fn moisture_adds_water_and_rain_and_dries_with_height() {
    let moisture = |water: Option<f64>, rain: Option<f64>, metres: Option<f64>| {
        let mut nodes = vec![node(9, "climate.moisture@1", &[])];
        let mut edges = vec![];
        if let Some(value) = water {
            nodes.push(mask(1, value));
            edges.push(edge((1, "mask"), (9, "water")));
        }
        if let Some(value) = rain {
            nodes.push(mask(2, value));
            edges.push(edge((2, "mask"), (9, "rain")));
        }
        if let Some(value) = metres {
            nodes.push(height(3, value));
            edges.push(edge((3, "height"), (9, "height")));
        }
        run(nodes, edges, 9, "mask").at(0, 1000)
    };
    // Nothing connected: the base.
    assert!(close(moisture(None, None, None), 0.3));
    // Water beside it adds half; average rain adds nothing; wet and dry years move it.
    assert!(close(moisture(Some(1.0), None, None), 0.8));
    assert!(close(moisture(None, Some(0.5), None), 0.3));
    assert!(close(moisture(None, Some(0.9), None), 0.5));
    assert!(close(moisture(None, Some(0.1), None), 0.1));
    // 2 km up dries by 0.2; everything together; and the result stays in 0..1.
    assert!(close(moisture(None, None, Some(2000.0)), 0.1));
    assert!(close(
        moisture(Some(0.5), Some(0.7), Some(1000.0)),
        0.3 + 0.25 + 0.1 - 0.1
    ));
    assert_eq!(moisture(Some(1.0), Some(1.0), None), 1.0);
    assert_eq!(moisture(None, Some(0.0), Some(5000.0)), 0.0);
}

fn classify(
    t: f64,
    m: f64,
    slope: Option<f64>,
    water: Option<f64>,
    params: &[(&str, ParamValue)],
) -> Result<f32, ProcError> {
    let mut nodes = vec![mask(1, t), mask(2, m), node(9, "biome.classify@1", params)];
    let mut edges = vec![
        edge((1, "mask"), (9, "temperature")),
        edge((2, "mask"), (9, "moisture")),
    ];
    if let Some(value) = slope {
        nodes.push(mask(3, value));
        edges.push(edge((3, "mask"), (9, "slope")));
    }
    if let Some(value) = water {
        nodes.push(mask(4, value));
        edges.push(edge((4, "mask"), (9, "water")));
    }
    try_run(nodes, edges, 9, "biome").map(|field| field.at(0, 1000))
}

fn biome_name(index: f32) -> &'static str {
    DEFAULT_BIOMES[index as usize].0
}

#[test]
fn the_default_table_is_whittakers_diagram() {
    let cases = [
        (0.1, 0.9, "tundra"),
        (0.1, 0.0, "tundra"),
        (0.3, 0.1, "cold_steppe"),
        (0.3, 0.6, "boreal_forest"),
        (0.5, 0.05, "desert"),
        (0.9, 0.1, "desert"),
        (0.5, 0.3, "grassland"),
        (0.5, 0.5, "temperate_forest"),
        (0.5, 0.9, "temperate_rainforest"),
        (0.9, 0.3, "savanna"),
        (0.9, 0.5, "tropical_seasonal_forest"),
        (0.9, 0.9, "tropical_rainforest"),
    ];
    for (t, m, expected) in cases {
        let index = classify(t, m, None, None, &[]).expect("runs");
        assert_eq!(biome_name(index), expected, "temperature {t}, moisture {m}");
    }
    // On a boundary the earlier row wins.
    assert_eq!(
        biome_name(classify(0.2, 0.5, None, None, &[]).expect("runs")),
        "tundra"
    );
    assert_eq!(
        biome_name(classify(0.4, 0.5, None, None, &[]).expect("runs")),
        "boreal_forest"
    );
    // The table covers every climate: no pair falls through to the fallback.
    for t in 0..=20 {
        for m in 0..=20 {
            let index = classify(
                f64::from(t) / 20.0,
                f64::from(m) / 20.0,
                None,
                None,
                &[("fallback", ParamValue::Int(99))],
            )
            .expect("runs");
            assert!(
                index < 10.0,
                "temperature {t}/20, moisture {m}/20 is uncovered"
            );
        }
    }
    let names: Vec<&str> = DEFAULT_BIOMES.iter().map(|row| row.0).collect();
    let mut unique = names.clone();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), names.len());
}

#[test]
fn rock_and_water_follow_the_table_and_water_wins() {
    // Steep is rock (index 10), wet is water (index 11), both is water.
    assert_eq!(classify(0.5, 0.5, Some(0.9), None, &[]), Ok(10.0));
    assert_eq!(classify(0.5, 0.5, Some(0.7), None, &[]), Ok(10.0));
    assert_eq!(classify(0.5, 0.5, Some(0.69), None, &[]), Ok(5.0));
    assert_eq!(classify(0.5, 0.5, None, Some(0.5), &[]), Ok(11.0));
    assert_eq!(classify(0.5, 0.5, Some(1.0), Some(1.0), &[]), Ok(11.0));
    assert_eq!(classify(0.5, 0.5, Some(0.2), Some(0.2), &[]), Ok(5.0));
    // The thresholds are parameters.
    assert_eq!(
        classify(0.5, 0.5, Some(0.3), None, &[("rock_slope", f(0.25))]),
        Ok(10.0)
    );
    assert_eq!(
        classify(0.5, 0.5, None, Some(0.3), &[("water_level", f(0.25))]),
        Ok(11.0)
    );
}

fn row(name: &str, bounds: [f64; 4]) -> ParamValue {
    let mut cells = vec![ParamValue::Text(name.into())];
    cells.extend(bounds.iter().map(|v| f(*v)));
    ParamValue::List(cells)
}

#[test]
fn a_custom_table_replaces_the_default() {
    let table = ParamValue::List(vec![
        row("ice", [0.0, 0.3, 0.0, 1.0]),
        row("moss", [0.3, 1.0, 0.5, 1.0]),
    ]);
    let with =
        |extra: &[(&'static str, ParamValue)]| [&[("biomes", table.clone())][..], extra].concat();
    assert_eq!(classify(0.1, 0.9, None, None, &with(&[])), Ok(0.0));
    assert_eq!(classify(0.6, 0.9, None, None, &with(&[])), Ok(1.0));
    // No row covers warm and dry: the fallback, 0 unless set.
    assert_eq!(classify(0.6, 0.1, None, None, &with(&[])), Ok(0.0));
    assert_eq!(
        classify(
            0.6,
            0.1,
            None,
            None,
            &with(&[("fallback", ParamValue::Int(7))])
        ),
        Ok(7.0)
    );
    // Rock and water follow this table's two rows.
    assert_eq!(classify(0.6, 0.9, Some(1.0), None, &with(&[])), Ok(2.0));
    assert_eq!(classify(0.6, 0.9, None, Some(1.0), &with(&[])), Ok(3.0));

    let rows = biome_table(&[row("ice", [0.0, 0.3, 0.0, 1.0])]).expect("reads");
    assert_eq!(
        (rows[0].name.as_str(), rows[0].temperature, rows[0].moisture),
        ("ice", (0.0, 0.3), (0.0, 1.0))
    );
    assert_eq!(biome_table(&[]).expect("default").len(), 10);
}

#[test]
fn a_bad_table_is_refused_with_the_row() {
    let bad_tables = [
        vec![f(1.0)],
        vec![ParamValue::List(vec![f(0.0), f(1.0), f(0.0), f(1.0)])],
        vec![ParamValue::List(vec![
            ParamValue::Text("a".into()),
            f(0.0),
            f(1.0),
            f(0.0),
        ])],
        vec![ParamValue::List(vec![
            ParamValue::Text("a".into()),
            f(0.0),
            f(1.0),
            f(0.0),
            ParamValue::Text("x".into()),
        ])],
        vec![row("a", [0.5, 0.1, 0.0, 1.0])],
        vec![row("a", [0.0, 1.0, 0.9, 0.1])],
        vec![
            row("a", [0.0, 1.0, 0.0, 1.0]),
            row("a", [0.0, 1.0, 0.0, 1.0]),
        ],
    ];
    for (index, table) in bad_tables.iter().enumerate() {
        let result = classify(
            0.5,
            0.5,
            None,
            None,
            &[("biomes", ParamValue::List(table.clone()))],
        );
        assert!(
            matches!(&result, Err(ProcError::Param { name, reason }) if name == "biomes" && reason.starts_with("row ")),
            "table {index}: {result:?}"
        );
    }
}

#[test]
fn weight_selects_one_biome() {
    let weight = |index: i64| {
        run(
            vec![
                mask(1, 0.5),
                mask(2, 0.5),
                node(8, "biome.classify@1", &[]),
                node(9, "biome.weight@1", &[("index", ParamValue::Int(index))]),
            ],
            vec![
                edge((1, "mask"), (8, "temperature")),
                edge((2, "mask"), (8, "moisture")),
                edge((8, "biome"), (9, "biome")),
            ],
            9,
            "mask",
        )
    };
    // 0.5, 0.5 is temperate forest, index 5.
    assert!(weight(5).data().iter().all(|v| *v == 1.0));
    assert!(weight(4).data().iter().all(|v| *v == 0.0));
    assert!(weight(0).data().iter().all(|v| *v == 0.0));
}
