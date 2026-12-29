//! The graph model (VFX-03): `.mvfx` version 1 converts into graphs, graphs round-trip through
//! RON, user parameters bind module inputs, and lowering is deterministic.

use euc_vfx_graph::*;

/// A version 2 graph written by hand: a puff whose spawn count and colour are user parameters.
const PUFF: &str = r#"(
    version: 2,
    name: "example_puff",
    category: Ambient,
    bounds_m: 2.0,
    user_params: [
        (name: "count", default: Int(32)),
        (name: "tint", default: ColorCurve([(0.0, (0.6, 0.7, 1.0, 1.0)), (1.0, (0.6, 0.7, 1.0, 0.0))])),
    ],
    emitters: [
        (
            name: "puff",
            max_particles: 256,
            nodes: [
                (module: "SpawnBurst", stage: Spawn, inputs: {"count": User("count")}),
                (module: "Lifetime", stage: Init, inputs: {"min_s": Value(Float(0.5)), "max_s": Value(Float(0.9))}),
                (module: "VelocityRadial", stage: Init, inputs: {"min_mps": Value(Float(0.5)), "max_mps": Value(Float(1.0))}),
                (module: "Drag", stage: Update, inputs: {"per_second": Value(Float(2.0))}),
                (module: "ColorOverLife", stage: Update, inputs: {"keys": User("tint")}),
                (module: "Sprite", stage: Render, inputs: {"blend": Value(Choice("Additive"))}),
            ],
        ),
    ],
)"#;

#[test]
fn mvfx_v1_converts() {
    let registry = ModuleRegistry::builtin();
    let v1 = VfxSystem::example().unwrap();
    let graph = load_mvfx(EXAMPLE_EFFECT, &registry).unwrap();
    assert_eq!(graph.version, GRAPH_VERSION);
    assert_eq!(graph, VfxGraph::from_v1(&v1));
    let dots = &graph.emitters[0];
    assert_eq!(dots.nodes.len(), 13);
    // Nodes run in stage order, and keep their order within a stage.
    let stages: Vec<Stage> = dots.nodes.iter().map(|n| n.stage).collect();
    assert!(stages.windows(2).all(|w| w[0] <= w[1]), "{stages:?}");
    assert_eq!(dots.nodes[0].module, "SpawnBurst");
    assert_eq!(dots.nodes[12].module, "Sprite");
    // Lowered back, the graph packs the same parameter blocks as the version 1 file.
    let lowered = graph.lower(&registry).unwrap();
    let (a, b) = (v1.compile().unwrap(), lowered.compile().unwrap());
    assert_eq!(a, b);
    assert_eq!(
        system_from_mvfx(EXAMPLE_EFFECT).unwrap().compile().unwrap(),
        a
    );
}

#[test]
fn graphs_round_trip_through_ron() {
    let registry = ModuleRegistry::builtin();
    for graph in [
        VfxGraph::from_v1(&VfxSystem::example().unwrap()),
        VfxGraph::from_ron(PUFF).unwrap(),
    ] {
        graph.validate(&registry).unwrap();
        let text = graph.to_ron().unwrap();
        let back = load_mvfx(&text, &registry).unwrap();
        assert_eq!(back, graph);
        assert_eq!(back.to_ron().unwrap(), text);
    }
}

#[test]
fn user_parameters_bind_inputs_at_their_defaults() {
    let registry = ModuleRegistry::builtin();
    let graph = load_mvfx(PUFF, &registry).unwrap();
    let system = graph.lower(&registry).unwrap();
    let modules = &system.emitters[0].modules;
    assert!(modules.contains(&EmitterModule::SpawnBurst {
        at_s: 0.0,
        count: 32
    }));
    assert!(modules.contains(&EmitterModule::ColorOverLife {
        keys: vec![(0.0, [0.6, 0.7, 1.0, 1.0]), (1.0, [0.6, 0.7, 1.0, 0.0])],
    }));
    // Inputs left out take the module's defaults.
    assert!(modules.contains(&EmitterModule::Sprite {
        blend: SpriteBlend::Additive,
        soft_m: 0.0,
        material: None,
        normal_bend: 0.5,
    }));
    let compiled = graph.compile(&registry).unwrap();
    assert_eq!(compiled.emitters[0].bursts, vec![(0, 32)]);
}

#[test]
fn bad_graphs_are_refused_with_a_reason() {
    let registry = ModuleRegistry::builtin();
    let refused = |from: &str, to: &str| {
        let text = PUFF.replace(from, to);
        assert_ne!(text, PUFF, "{from}");
        load_mvfx(&text, &registry)
            .and_then(|g| g.lower(&registry))
            .unwrap_err()
    };
    assert!(matches!(
        refused("\"Drag\"", "\"Wobble\""),
        VfxGraphError::UnknownModule { .. }
    ));
    assert!(matches!(
        refused(
            "module: \"Drag\", stage: Update",
            "module: \"Drag\", stage: Init"
        ),
        VfxGraphError::WrongStage { .. }
    ));
    assert!(matches!(
        refused(
            "(module: \"Lifetime\", stage: Init",
            "(module: \"Sprite\", stage: Render, inputs: {}),\n(module: \"Lifetime\", stage: Init"
        ),
        VfxGraphError::StageOrder { .. }
    ));
    assert!(matches!(
        refused("\"per_second\": Value", "\"per_minute\": Value"),
        VfxGraphError::UnknownInput { .. }
    ));
    assert!(matches!(
        refused("\"min_s\": Value(Float(0.5))", "\"min_s\": Value(Int(1))"),
        VfxGraphError::WrongType { .. }
    ));
    assert!(matches!(
        refused("User(\"count\")", "User(\"amount\")"),
        VfxGraphError::UnknownParam { .. }
    ));
    assert!(matches!(
        refused("default: Int(32)", "default: Float(32.0)"),
        VfxGraphError::WrongType { .. }
    ));
    assert!(matches!(
        refused("Choice(\"Additive\")", "Choice(\"Glow\")"),
        VfxGraphError::BadChoice { .. }
    ));
    assert!(matches!(
        refused("(name: \"tint\"", "(name: \"count\""),
        VfxGraphError::DuplicateParam(_)
    ));
    // Values are checked as version 1 checks them.
    assert!(matches!(
        refused("Value(Float(0.9))", "Value(Float(0.1))"),
        VfxGraphError::Asset(VfxAssetError::BadValue { .. })
    ));
    assert!(matches!(
        refused("default: Int(32)", "default: Int(-1)"),
        VfxGraphError::Asset(VfxAssetError::BadValue { .. })
    ));
    assert!(matches!(
        refused("version: 2", "version: 3"),
        VfxGraphError::Asset(VfxAssetError::UnsupportedVersion { found: 3 })
    ));
    // A registered module the shared kernel cannot run needs the compiler.
    let mut more = ModuleRegistry::builtin();
    more.register(&ModuleDesc {
        name: "Wobble",
        stage: Stage::Update,
        inputs: vec![InputDesc {
            name: "per_second",
            default: ParamValue::Float(0.0),
            choices: &[],
        }],
    });
    let graph = VfxGraph::from_ron(&PUFF.replace("\"Drag\"", "\"Wobble\"")).unwrap();
    graph.validate(&more).unwrap();
    assert!(matches!(
        graph.lower(&more),
        Err(VfxGraphError::NeedsCompiler { .. })
    ));
}

#[test]
fn compile_is_deterministic() {
    let registry = ModuleRegistry::builtin();
    for text in [EXAMPLE_EFFECT, PUFF] {
        let (a, b) = (
            load_mvfx(text, &registry).unwrap(),
            load_mvfx(text, &registry).unwrap(),
        );
        assert_eq!(a.to_ron().unwrap(), b.to_ron().unwrap());
        let (a, b) = (a.compile(&registry).unwrap(), b.compile(&registry).unwrap());
        for (x, y) in a.emitters.iter().zip(&b.emitters) {
            let bits = |e: &CompiledEmitter| e.params.map(f32::to_bits);
            assert_eq!(bits(x), bits(y));
            assert_eq!(x.bursts, y.bursts);
        }
    }
}

#[test]
fn the_builtin_registry_covers_every_v1_module() {
    let registry = ModuleRegistry::builtin();
    assert_eq!(registry.iter().count(), 25);
    for stage in Stage::ALL {
        assert!(registry.iter().any(|m| m.stage == stage), "{stage:?}");
    }
}

/// `CollideScene` (VFX-20) goes through version 1, the graph and back unchanged.
#[test]
fn scene_collision_lowers_both_ways() {
    let registry = ModuleRegistry::builtin();
    let v1 = VfxSystem::from_ron(
        "(version: 1, name: \"snow\", category: Weather, bounds_m: 12.0, emitters: [(name: \
         \"flakes\", max_particles: 512, modules: [SpawnRate(per_second: 100.0), \
         Lifetime(min_s: 2.0, max_s: 2.0), Gravity(acceleration: (0.0, -1.0, 0.0)), \
         CollideScene(bounce: 0.1, friction: 0.9, kill: true)])])",
    )
    .unwrap();
    let graph = VfxGraph::from_v1(&v1);
    let lowered = graph.lower(&registry).unwrap();
    assert_eq!(lowered, v1);
    assert_eq!(VfxGraph::from_ron(&graph.to_ron().unwrap()).unwrap(), graph);
    assert!(v1.compile().unwrap().emitters[0].collides_with_scene());
}

/// The weather modules (VFX-12) go through version 1, the graph and back unchanged, and a
/// wrapped emitter's bounds are its box.
#[test]
fn wind_and_wrap_lower_both_ways() {
    let registry = ModuleRegistry::builtin();
    let v1 = VfxSystem::from_ron(
        "(version: 1, name: \"drizzle\", category: Weather, bounds_m: 12.0, emitters: [(name: \
         \"drops\", max_particles: 512, modules: [SpawnRate(per_second: 100.0), \
         Lifetime(min_s: 2.0, max_s: 2.0), ShapeBox(half_extents_m: (8.0, 5.0, 8.0)), \
         InitSize(min_m: 0.25, max_m: 0.5), \
         Gravity(acceleration: (0.0, -9.81, 0.0)), Wind(response_per_s: 1.2), \
         WrapVolume(half_extents_m: (8.0, 5.0, 8.0))])])",
    )
    .unwrap();
    let graph = VfxGraph::from_v1(&v1);
    let names: Vec<&str> = graph.emitters[0]
        .nodes
        .iter()
        .map(|n| n.module.as_str())
        .collect();
    assert!(
        names.contains(&"Wind") && names.contains(&"WrapVolume"),
        "{names:?}"
    );
    let lowered = graph.lower(&registry).unwrap();
    assert_eq!(lowered, v1);
    let compiled = v1.compile().unwrap();
    assert_eq!(lowered.compile().unwrap(), compiled);
    assert_eq!(VfxGraph::from_ron(&graph.to_ron().unwrap()).unwrap(), graph);

    // The block: the wind's flag and response, then the box and its flag.
    let p = &compiled.emitters[0].params;
    assert_eq!(p.len() * 4, EMITTER_PARAMS_BYTES);
    assert_eq!(p[68..70], [1.0, 1.2]);
    assert_eq!(p[72..76], [8.0, 5.0, 8.0, 1.0]);
    // Unwrapped, a drop could fall 20 m in its two seconds; wrapped it stays in the box,
    // plus half its largest sprite.
    let (min, max) = compiled.emitters[0].local_bounds();
    assert_eq!(max, [8.25, 5.25, 8.25]);
    assert_eq!(min, [-8.25, -5.25, -8.25]);

    // An emitter without them has neither flag set.
    let plain = VfxSystem::example().unwrap().compile().unwrap();
    assert_eq!(plain.emitters[0].params[68], 0.0);
    assert_eq!(plain.emitters[0].params[75], 0.0);
    // One of each an emitter.
    let twice = "(version: 1, name: \"x\", category: Weather, bounds_m: 1.0, emitters: [(name: \
         \"e\", max_particles: 8, modules: [SpawnRate(per_second: 1.0), \
         Lifetime(min_s: 1.0, max_s: 1.0), Wind(response_per_s: 1.0), Wind(response_per_s: 2.0)])])";
    assert!(VfxSystem::from_ron(twice).is_err());
}

/// The rain's modules (VFX-23) go through version 1, the graph and back unchanged, fill the
/// parameter block and refuse what they cannot do.
#[test]
fn rain_modules_lower_both_ways() {
    let registry = ModuleRegistry::builtin();
    let effect = |modules: &str| {
        VfxSystem::from_ron(&format!(
            "(version: 1, name: \"rain\", category: Weather, bounds_m: 12.0, emitters: [(name: \
             \"drops\", max_particles: 512, modules: [SpawnRate(per_second: 100.0), \
             Lifetime(min_s: 2.0, max_s: 2.0), {modules}])])"
        ))
    };
    let there_and_back = |v1: &VfxSystem| {
        let graph = VfxGraph::from_v1(v1);
        assert_eq!(&graph.lower(&registry).unwrap(), v1);
        assert_eq!(VfxGraph::from_ron(&graph.to_ron().unwrap()).unwrap(), graph);
        v1.compile().unwrap().emitters[0].clone()
    };
    // The cover's flag beside the scene's, whichever comes first.
    let scene = "CollideScene(bounce: 0.1, friction: 0.9)";
    for order in [format!("RainCover, {scene}"), format!("{scene}, RainCover")] {
        let e = there_and_back(&effect(&order).unwrap());
        assert_eq!(e.params[20..23], [6.0, 0.1, 0.9]);
        assert!(e.collides_with_scene());
    }
    let covered =
        there_and_back(&effect("RainCover, Wind(response_per_s: 2.0, gust: 0.5)").unwrap());
    assert!(!covered.collides_with_scene());
    assert_eq!(covered.params[68..72], [1.0, 2.0, 0.5, 0.0]);
    // A surface up to 8 m over or under the origin is inside the emitter's bounds.
    let box_m = "ShapeBox(half_extents_m: (3.0, 0.0, 4.0)), InitSize(min_m: 0.1, max_m: 0.5)";
    let on = there_and_back(&effect(&format!("{box_m}, RainSurface(reach_m: 8.0)")).unwrap());
    assert_eq!(on.params[71], 8.0);
    let (min, max) = on.local_bounds();
    assert_eq!((min[1], max[1], max[0]), (-13.25, 13.25, 5.25));

    let wrapped = "RainSurface(reach_m: 8.0), WrapVolume(half_extents_m: (8.0, 5.0, 8.0))";
    for refused in [
        wrapped,
        "RainSurface(reach_m: 0.0)",
        "RainSurface(reach_m: inf)",
        "Wind(response_per_s: 1.0, gust: -1.0)",
        "Wind(response_per_s: 1.0, gust: 11.0)",
        "RainCover, RainCover",
    ] {
        assert!(effect(refused).is_err(), "{refused}");
    }
}

/// `FogMedium` (ENV-18) goes through version 1, the graph and back unchanged, lands in the
/// compiled emitter and leaves the parameter block alone; bad values are refused.
#[test]
fn fog_medium_lowers_both_ways() {
    let registry = ModuleRegistry::builtin();
    let effect = |medium: &str| {
        format!(
            "(version: 1, name: \"plume\", category: Ambient, bounds_m: 12.0, emitters: [(name: \
             \"smoke\", max_particles: 256, modules: [SpawnRate(per_second: 20.0), \
             Lifetime(min_s: 4.0, max_s: 4.0), InitSize(min_m: 2.0, max_m: 3.0){medium}])])"
        )
    };
    let v1 = VfxSystem::from_ron(&effect(
        ", FogMedium(density_per_m: 0.4, albedo: (0.3, 0.35, 0.4))",
    ))
    .unwrap();
    let graph = VfxGraph::from_v1(&v1);
    assert!(graph.emitters[0]
        .nodes
        .iter()
        .any(|n| n.module == "FogMedium"));
    let lowered = graph.lower(&registry).unwrap();
    assert_eq!(lowered, v1);
    assert_eq!(VfxGraph::from_ron(&graph.to_ron().unwrap()).unwrap(), graph);
    let compiled = v1.compile().unwrap();
    assert_eq!(lowered.compile().unwrap(), compiled);
    assert_eq!(
        compiled.emitters[0].medium,
        Some(EmitterMedium {
            density_per_m: 0.4,
            albedo: [0.3, 0.35, 0.4],
        })
    );
    let plain = VfxSystem::from_ron(&effect("")).unwrap().compile().unwrap();
    assert_eq!(plain.emitters[0].medium, None);
    assert_eq!(plain.emitters[0].params, compiled.emitters[0].params);
    for bad in [
        ", FogMedium(density_per_m: -1.0, albedo: (0.5, 0.5, 0.5))",
        ", FogMedium(density_per_m: 1000.0, albedo: (0.5, 0.5, 0.5))",
        ", FogMedium(density_per_m: 1.0, albedo: (1.5, 0.5, 0.5))",
        ", FogMedium(density_per_m: 1.0, albedo: (0.5, 0.5, 0.5)), \
         FogMedium(density_per_m: 1.0, albedo: (0.5, 0.5, 0.5))",
    ] {
        assert!(VfxSystem::from_ron(&effect(bad)).is_err(), "{bad}");
    }
}
