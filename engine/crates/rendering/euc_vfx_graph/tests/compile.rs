//! The graph compiler (VFX-04): every module compiles, a kernel fuses an effect's emitters with
//! their inputs as constants, and errors name the emitter, module and input.

use std::sync::Arc;

use euc_vfx_graph::*;

/// A one-emitter graph with `nodes` (RON node entries), and a `Lifetime`, which every emitter
/// needs, unless `nodes` has one, and a burst unless it spawns.
fn graph(nodes: &str) -> VfxGraph {
    let mut g = VfxGraph::from_ron(&format!(
        r#"(
    version: 2,
    name: "probe",
    category: Ambient,
    bounds_m: 2.0,
    emitters: [(name: "e", max_particles: 64, nodes: [{nodes}])],
)"#
    ))
    .unwrap();
    let nodes = &mut g.emitters[0].nodes;
    if !nodes.iter().any(|n| n.module == "Lifetime") {
        let at = nodes.iter().filter(|n| n.stage == Stage::Spawn).count();
        nodes.insert(
            at,
            Node {
                module: "Lifetime".into(),
                stage: Stage::Init,
                inputs: [("max_s".to_string(), Input::Value(ParamValue::Float(1.0)))].into(),
            },
        );
    }
    if !nodes
        .iter()
        .any(|n| matches!(n.module.as_str(), "SpawnBurst" | "SpawnRate"))
    {
        nodes.insert(
            0,
            Node {
                module: "SpawnBurst".into(),
                stage: Stage::Spawn,
                inputs: [("count".to_string(), Input::Value(ParamValue::Int(8)))].into(),
            },
        );
    }
    g
}

fn compile(nodes: &str) -> Result<FusedKernel, VfxCompileError> {
    compile_kernel(&graph(nodes), &ModuleRegistry::builtin())
}

/// What each built-in module puts in the kernel, given one module of it.
#[test]
fn every_builtin_module_compiles() {
    let cases: &[(&str, &str)] = &[
        (
            r#"(module: "SpawnRate", stage: Spawn, inputs: {"per_second": Value(Float(10.0))})"#,
            "",
        ),
        (
            r#"(module: "SpawnBurst", stage: Spawn, inputs: {"count": Value(Int(4))})"#,
            "",
        ),
        (r#"(module: "SpawnDuration", stage: Spawn)"#, ""),
        (
            r#"(module: "Lifetime", stage: Init, inputs: {"min_s": Value(Float(0.5)), "max_s": Value(Float(2.0))})"#,
            "life = max(mix(0.5f, 2.0f, rand(key, serial, 8u)), 0.001);",
        ),
        (
            r#"(module: "ShapeSphere", stage: Init, inputs: {"radius_m": Value(Float(0.25))})"#,
            "pos = unit(key, serial, 0u) * 0.25f",
        ),
        (
            r#"(module: "ShapeBox", stage: Init, inputs: {"half_extents_m": Value(Vec3((1.0, 2.0, 3.0)))})"#,
            "pos = (u * 2.0 - 1.0) * vec3<f32>(1.0f, 2.0f, 3.0f);",
        ),
        (
            r#"(module: "VelocityCone", stage: Init, inputs: {"direction": Value(Vec3((0.0, 2.0, 0.0))), "angle_deg": Value(Float(0.0)), "max_mps": Value(Float(3.0))})"#,
            "let d = vec3<f32>(0.0f, 1.0f, 0.0f);",
        ),
        (
            r#"(module: "VelocityRadial", stage: Init, inputs: {"min_mps": Value(Float(1.0)), "max_mps": Value(Float(2.0))})"#,
            "vel = d * speed;",
        ),
        (
            r#"(module: "InitSize", stage: Init, inputs: {"min_m": Value(Float(0.2)), "max_m": Value(Float(0.3))})"#,
            "size = mix(0.2f, 0.3f, rand(key, serial, 9u));",
        ),
        (
            r#"(module: "Gravity", stage: Update)"#,
            "*v = *v + vec3<f32>(0.0f, -9.81f, 0.0f) * dt;",
        ),
        (
            r#"(module: "Drag", stage: Update, inputs: {"per_second": Value(Float(1.5))})"#,
            "*v = *v * max(0.0, 1.0 - 1.5f * dt);",
        ),
        (
            r#"(module: "CollideDepth", stage: Update, inputs: {"bounce": Value(Float(0.5))})"#,
            "collide(x, v, 0.5f, 0.0f, dt);",
        ),
        (
            r#"(module: "CollideScene", stage: Update, inputs: {"bounce": Value(Float(0.25)), "kill": Value(Bool(true))})"#,
            "collide_scene(x, v, 0.25f, 0.0f, true, dt);",
        ),
        (
            r#"(module: "Wind", stage: Update, inputs: {"response_per_s": Value(Float(1.2))})"#,
            "*v = *v + (vfx_wind(*x) - *v) * (1.0 - exp(-1.2f * dt));",
        ),
        (
            r#"(module: "WrapVolume", stage: Update, inputs: {"half_extents_m": Value(Vec3((12.0, 8.0, 12.0)))})"#,
            "*x = o + d - 2.0 * h * floor((d + h) / (2.0 * h));",
        ),
        (r#"(module: "RainCover", stage: Update)"#, ""),
        (r#"(module: "RainSurface", stage: Init)"#, ""),
        (r#"(module: "ColorOverLife", stage: Update)"#, ""),
        (r#"(module: "SizeOverLife", stage: Update)"#, ""),
        (r#"(module: "Sprite", stage: Render)"#, ""),
        (r#"(module: "Ribbon", stage: Render)"#, ""),
        (r#"(module: "Beam", stage: Render)"#, ""),
        (r#"(module: "Mesh", stage: Render)"#, ""),
        (r#"(module: "FogMedium", stage: Render)"#, ""),
        (
            r#"(module: "Flipbook", stage: Render, inputs: {"columns": Value(Int(2)), "rows": Value(Int(2))})"#,
            "",
        ),
    ];
    let registry = ModuleRegistry::builtin();
    assert_eq!(cases.len(), registry.iter().count());
    for desc in registry.iter() {
        assert!(
            registry.module(desc.name).is_some(),
            "{} has no code",
            desc.name
        );
    }
    let bare = compile("").unwrap().wgsl;
    for (node, snippet) in cases {
        let kernel = compile(node).unwrap_or_else(|e| panic!("{node}: {e}"));
        assert_eq!(kernel.emitters.len(), 1);
        if snippet.is_empty() {
            // Spawn and Render modules leave the simulation as it is.
            assert_eq!(kernel.wgsl, bare, "{node}");
        } else {
            assert!(kernel.wgsl.contains(snippet), "{node}:\n{}", kernel.wgsl);
        }
    }
    // With no Init modules, the slots take the shared kernel's defaults.
    assert!(bare.contains("pos = vec3<f32>(0.0);"));
    assert!(bare.contains("size = mix(0.1f, 0.1f, rand(key, serial, 9u));"));
    assert!(bare.contains("*x = *x + *v * dt;"));
}

#[test]
fn a_kernel_fuses_every_emitter_and_switches_on_its_index() {
    let registry = ModuleRegistry::builtin();
    let g = load_mvfx(EXAMPLE_EFFECT, &registry).unwrap();
    let kernel = compile_kernel(&g, &registry).unwrap();
    assert_eq!(kernel.emitters.len(), g.emitters.len());
    for k in 0..g.emitters.len() {
        assert!(kernel.wgsl.contains(&format!("fn vfx_init_e{k}(")));
        assert!(kernel.wgsl.contains(&format!("fn vfx_update_e{k}(")));
    }
    assert!(kernel
        .wgsl
        .contains("fn vfx_init(job: Job, key: vec2<u32>, serial: u32) -> VfxInit"));
    assert!(kernel.wgsl.contains("switch job.c.w"));
    // The same graph always gives the same kernel.
    assert_eq!(compile_kernel(&g, &registry).unwrap(), kernel);

    // Drag written before gravity still runs after it, as the shared kernel applies them.
    let k = compile(
        r#"(module: "Drag", stage: Update, inputs: {"per_second": Value(Float(1.0))}),
           (module: "Gravity", stage: Update)"#,
    )
    .unwrap();
    let (gravity, drag) = (
        k.wgsl.find("-9.81f").unwrap(),
        k.wgsl.find("max(0.0, 1.0 -").unwrap(),
    );
    assert!(gravity < drag);
    let (step, collide) = (
        k.wgsl.find("*x = *x + *v * dt;").unwrap(),
        compile(r#"(module: "CollideDepth", stage: Update)"#)
            .unwrap()
            .wgsl
            .find("collide(")
            .unwrap(),
    );
    assert!(step > 0 && collide > 0);
}

#[test]
fn user_parameters_read_the_user_block() {
    let text = r#"(
    version: 2,
    name: "param",
    category: Ambient,
    bounds_m: 2.0,
    user_params: [
        (name: "pull", default: Vec3((0.0, -2.0, 0.0))),
        (name: "speed", default: Float(3.0)),
        (name: "cone", default: Float(10.0)),
    ],
    emitters: [(name: "e", max_particles: 64, nodes: [
        (module: "SpawnBurst", stage: Spawn, inputs: {"count": Value(Int(8))}),
        (module: "Lifetime", stage: Init),
        (module: "VelocityCone", stage: Init, inputs: {
            "angle_deg": User("cone"), "min_mps": User("speed"), "max_mps": User("speed"),
        }),
        (module: "Gravity", stage: Update, inputs: {"acceleration": User("pull")}),
    ])],
)"#;
    let kernel = compile_kernel(
        &VfxGraph::from_ron(text).unwrap(),
        &ModuleRegistry::builtin(),
    )
    .unwrap();
    // Slots in order of first use; one parameter read twice takes one slot.
    assert_eq!(kernel.user_params, ["speed", "pull"]);
    assert!(
        kernel.wgsl.contains("vfx_user(ub, 1u).xyz * dt"),
        "{}",
        kernel.wgsl
    );
    assert!(kernel
        .wgsl
        .contains("mix(vfx_user(ub, 0u).x, vfx_user(ub, 0u).x"));
    // The cone's angle is packed as a cosine on the CPU, so the module folds it.
    assert_eq!(
        kernel.folded,
        [("cone".to_string(), "VelocityCone".to_string())]
    );
    assert!(kernel.wgsl.contains("let ub = vfx_user_base(job);"));
}

#[test]
fn accessors_give_literals_reads_and_folds() {
    struct Probe;
    impl VfxModule for Probe {
        fn desc(&self) -> ModuleDesc {
            let input = |name, default| InputDesc {
                name,
                default,
                choices: &[],
            };
            ModuleDesc {
                name: "Probe",
                stage: Stage::Update,
                inputs: vec![
                    input("a", ParamValue::Float(1.0)),
                    input("b", ParamValue::Float(2.0)),
                    input("c", ParamValue::Float(3.0)),
                    input("tint", ParamValue::Color((1.0, 0.5, 0.25, 1.0))),
                ],
            }
        }
        fn emit_gpu(&self, ctx: &mut GpuEmitContext<'_>) -> Result<(), VfxCompileError> {
            let a = ctx.float_expr("a")?;
            let b = ctx.float_expr("b")?;
            let c = ctx.float("c")?;
            let tint = ctx.color_expr("tint")?;
            assert!(ctx.vec3_expr("a").is_err(), "a float is not a vec3");
            ctx.force(
                force_order::ACCELERATION,
                format!("// a={a} b={b} c={} tint={tint}", lit(c)),
            );
            Ok(())
        }
    }
    let mut registry = ModuleRegistry::builtin();
    registry.register_module(Arc::new(Probe));
    let mut g = graph(
        r#"(module: "Probe", stage: Update, inputs: {
            "b": User("bee"), "c": User("sea"), "tint": User("tint"),
        })"#,
    );
    for (name, default) in [
        ("bee", ParamValue::Float(5.0)),
        ("sea", ParamValue::Float(6.0)),
        ("tint", ParamValue::Color((0.0, 1.0, 0.0, 1.0))),
    ] {
        g.user_params.push(ParamDecl {
            name: name.into(),
            default,
        });
    }
    let kernel = compile_kernel(&g, &registry).unwrap();
    // A constant gives a literal; a user-bound input gives a read of the user block.
    assert!(
        kernel
            .wgsl
            .contains("// a=1.0f b=vfx_user(ub, 0u).x c=6.0f tint=vfx_user(ub, 1u)"),
        "{}",
        kernel.wgsl
    );
    assert_eq!(kernel.user_params, ["bee", "tint"]);
    // `float` on a user-bound input folds the default and marks the parameter.
    assert_eq!(kernel.folded, [("sea".to_string(), "Probe".to_string())]);
}

struct Wobble;

impl VfxModule for Wobble {
    fn desc(&self) -> ModuleDesc {
        ModuleDesc {
            name: "Wobble",
            stage: Stage::Update,
            inputs: vec![InputDesc {
                name: "amount",
                default: ParamValue::Float(1.0),
                choices: &[],
            }],
        }
    }

    fn emit_gpu(&self, ctx: &mut GpuEmitContext<'_>) -> Result<(), VfxCompileError> {
        let amount = ctx.float("amount")?;
        if amount < 0.0 {
            return Err(ctx.bad_input("amount", "must not be negative"));
        }
        ctx.force(
            force_order::ACCELERATION,
            format!("*v = *v + vec3<f32>(sin(*x.y) * {}) * dt;", lit(amount)),
        );
        Ok(())
    }
}

#[test]
fn registered_modules_emit_their_own_code_and_errors_name_where() {
    let mut registry = ModuleRegistry::builtin();
    registry.register_module(Arc::new(Wobble));
    let g = graph(r#"(module: "Wobble", stage: Update, inputs: {"amount": Value(Float(0.5))})"#);
    let kernel = compile_kernel(&g, &registry).unwrap();
    assert!(kernel.wgsl.contains("sin(*x.y) * 0.5f"));

    let g = graph(r#"(module: "Wobble", stage: Update, inputs: {"amount": Value(Float(-1.0))})"#);
    let err = compile_kernel(&g, &registry).unwrap_err();
    let text = err.to_string();
    assert!(
        text.contains("emitter e") && text.contains("Wobble.amount"),
        "{text}"
    );

    // A module registered by its description alone has no code.
    let mut registry = ModuleRegistry::builtin();
    registry.register(&Wobble.desc());
    let g = graph(r#"(module: "Wobble", stage: Update)"#);
    let err = compile_kernel(&g, &registry).unwrap_err();
    assert!(
        matches!(err, VfxCompileError::NoGpuCode { ref module, .. } if module == "Wobble"),
        "{err}"
    );

    // A built-in input out of range is refused, naming the module.
    let err =
        compile(r#"(module: "Drag", stage: Update, inputs: {"per_second": Value(Float(-1.0))})"#)
            .unwrap_err();
    assert!(err.to_string().contains("Drag"), "{err}");

    // The CPU target is not built.
    let mut g = graph(r#"(module: "Gravity", stage: Update)"#);
    g.emitters[0].sim = SimTarget::Cpu;
    assert!(matches!(
        compile_kernel(&g, &ModuleRegistry::builtin()),
        Err(VfxCompileError::CpuTarget { .. })
    ));

    // Two modules setting one slot.
    let mut registry = ModuleRegistry::builtin();
    struct Point;
    impl VfxModule for Point {
        fn desc(&self) -> ModuleDesc {
            ModuleDesc {
                name: "Point",
                stage: Stage::Init,
                inputs: vec![],
            }
        }
        fn emit_gpu(&self, ctx: &mut GpuEmitContext<'_>) -> Result<(), VfxCompileError> {
            ctx.set_init(InitSlot::Position, "pos = vec3<f32>(1.0);".into())
        }
    }
    registry.register_module(Arc::new(Point));
    let g = graph(
        r#"(module: "ShapeSphere", stage: Init, inputs: {"radius_m": Value(Float(1.0))}),
           (module: "Point", stage: Init)"#,
    );
    let err = compile_kernel(&g, &registry).unwrap_err();
    assert!(
        matches!(
            err,
            VfxCompileError::SlotTaken {
                slot: "position",
                ..
            }
        ),
        "{err}"
    );
}

#[test]
fn floats_are_written_exactly() {
    for v in [0.1f32, -9.81, 1.0 / 3.0, 1e-7, 3.4e38, 0.0, -0.0, 123456.79] {
        let text = lit(v);
        let back: f32 = text.trim_end_matches('f').parse().unwrap();
        assert_eq!(back.to_bits(), v.to_bits(), "{text}");
    }
}

/// The weather modules (VFX-12): the wind's pull runs after the accelerations and before the
/// damping, and the wrap after every other constraint, whatever order the nodes come in.
#[test]
fn wind_and_wrap_run_in_their_places() {
    let kernel = compile(
        r#"(module: "WrapVolume", stage: Update, inputs: {"half_extents_m": Value(Vec3((4.0, 2.0, 4.0)))}),
           (module: "Drag", stage: Update, inputs: {"per_second": Value(Float(0.5))}),
           (module: "Wind", stage: Update, inputs: {"response_per_s": Value(Float(9.0))}),
           (module: "CollideDepth", stage: Update),
           (module: "Gravity", stage: Update)"#,
    )
    .unwrap();
    let at = |snippet: &str| {
        kernel
            .wgsl
            .find(snippet)
            .unwrap_or_else(|| panic!("{snippet}:\n{}", kernel.wgsl))
    };
    let gravity = at("*v = *v + vec3<f32>(0.0f, -9.81f, 0.0f) * dt;");
    let wind = at("vfx_wind(*x)");
    let drag = at("*v = *v * max(0.0, 1.0 - 0.5f * dt);");
    let step = at("*x = *x + *v * dt;");
    let collide = at("collide(x, v, ");
    let wrap = at("let h = vec3<f32>(4.0f, 2.0f, 4.0f);");
    assert!(gravity < wind && wind < drag && drag < step && step < collide && collide < wrap);
    // The update takes the effect's origin, which the wrap is about.
    assert!(kernel.wgsl.contains("dt: f32, ub: u32, o: vec3<f32>) {"));
    assert!(kernel
        .wgsl
        .contains("vfx_update_e0(x, v, dt, ub, job.origin.xyz);"));
    // A response bound to a user parameter stays live.
    let graph = VfxGraph::from_ron(
        r#"(version: 2, name: "gusty", category: Weather, bounds_m: 4.0,
            user_params: [(name: "response", default: Float(2.0))],
            emitters: [(name: "e", max_particles: 64, nodes: [
                (module: "SpawnRate", stage: Spawn, inputs: {"per_second": Value(Float(8.0))}),
                (module: "Lifetime", stage: Init),
                (module: "Wind", stage: Update, inputs: {"response_per_s": User("response")}),
            ])])"#,
    )
    .unwrap();
    let kernel = compile_kernel(&graph, &ModuleRegistry::builtin()).unwrap();
    assert_eq!(kernel.user_params, ["response"]);
    assert!(kernel.wgsl.contains("exp(-vfx_user(ub, 0u).x * dt)"));

    // Values the runtime could not use are refused.
    for bad in [
        r#"(module: "Wind", stage: Update, inputs: {"response_per_s": Value(Float(-1.0))})"#,
        r#"(module: "Wind", stage: Update, inputs: {"response_per_s": Value(Float(5000.0))})"#,
        r#"(module: "WrapVolume", stage: Update, inputs: {"half_extents_m": Value(Vec3((4.0, 0.0, 4.0)))})"#,
    ] {
        assert!(compile(bad).is_err(), "{bad}");
    }
}
