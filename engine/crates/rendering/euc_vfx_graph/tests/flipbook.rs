//! Flipbooks and sprite materials (VFX-07): which frames a particle shows, how the `Sprite` and
//! `Flipbook` modules round-trip through both formats, the values they refuse, and how they pack
//! into the parameter block the sprite stage reads.

use euc_vfx_graph::*;

fn grid(mode: FlipbookMode, end: FlipbookEnd) -> Flipbook {
    Flipbook {
        columns: 4,
        rows: 2,
        frames: 7,
        mode,
        cycles: 1.0,
        fps: 0.0,
        end,
        random_start: false,
        blend: true,
    }
}

fn frame(a: u32, b: u32, blend: f32) -> FlipbookFrame {
    FlipbookFrame { a, b, blend }
}

#[track_caller]
fn near(got: FlipbookFrame, want: FlipbookFrame) {
    assert!(
        got.a == want.a && got.b == want.b && (got.blend - want.blend).abs() < 1e-4,
        "{got:?} != {want:?}"
    );
}

#[test]
fn flipbook_frame_at_time() {
    use FlipbookEnd::{Hold, Loop};
    use FlipbookMode::{OverLife, Rate};

    // OverLife, Hold, one cycle over a 2 s life.
    let f = grid(OverLife, Hold);
    assert_eq!(f.frame_count(), 7);
    near(f.frame_at(0.0, 2.0, 0.0), frame(0, 1, 0.0));
    near(f.frame_at(0.5, 2.0, 0.0), frame(1, 2, 0.75));
    let late = f.frame_at(1.999, 2.0, 0.0);
    assert_eq!((late.a, late.b), (6, 6));
    near(f.frame_at(2.0, 2.0, 0.0), frame(6, 6, 0.0));
    near(f.frame_at(3.0, 2.0, 0.0), frame(6, 6, 0.0));

    // OverLife, Loop, two cycles.
    let f = Flipbook {
        cycles: 2.0,
        ..grid(OverLife, Loop)
    };
    near(f.frame_at(1.0, 2.0, 0.0), frame(0, 1, 0.0));
    let wrap = f.frame_at(1.9, 2.0, 0.0);
    assert_eq!((wrap.a, wrap.b), (6, 0));

    // Rate, Loop, 10 fps.
    let f = Flipbook {
        fps: 10.0,
        ..grid(Rate, Loop)
    };
    near(f.frame_at(0.75, 2.0, 0.0), frame(0, 1, 0.5));
    near(f.frame_at(1.35, 2.0, 0.0), frame(6, 0, 0.5));

    // Rate, Hold, 10 fps; 0 fps holds the start frame.
    let f = Flipbook {
        fps: 10.0,
        ..grid(Rate, Hold)
    };
    near(f.frame_at(5.0, 2.0, 0.0), frame(6, 6, 0.0));
    let still = grid(Rate, Hold);
    near(still.frame_at(5.0, 2.0, 0.0), frame(0, 1, 0.0));

    // A random start frame.
    for end in [Loop, Hold] {
        let f = Flipbook {
            random_start: true,
            ..grid(Rate, end)
        };
        near(f.frame_at(1.0, 2.0, 0.5), frame(3, 4, 0.0));
    }
    let f = Flipbook {
        random_start: true,
        ..grid(OverLife, Hold)
    };
    assert_eq!(f.frame_at(0.5, 2.0, 0.99).a, 6);

    // Without blending, the blend is 0 everywhere.
    let f = Flipbook {
        blend: false,
        fps: 10.0,
        ..grid(Rate, Loop)
    };
    for i in 0..100 {
        assert_eq!(f.frame_at(i as f32 * 0.037, 2.0, 0.3).blend, 0.0);
    }

    // frames 0 uses the whole grid.
    let f = Flipbook {
        frames: 0,
        ..grid(OverLife, Hold)
    };
    assert_eq!(f.frame_count(), 8);
    near(f.frame_at(2.0, 2.0, 0.0), frame(7, 7, 0.0));

    assert_eq!(f.frame_rect(5), [0.25, 0.5, 0.25, 0.5]);
    assert_eq!(f.frame_rect(0), [0.0, 0.0, 0.25, 0.5]);

    // The frame depends only on age, and never goes back under Hold.
    for f in [
        grid(OverLife, Hold),
        Flipbook {
            fps: 12.0,
            random_start: true,
            ..grid(Rate, Hold)
        },
    ] {
        let mut last = 0;
        for i in 0..200 {
            let age = i as f32 / 144.0;
            let x = f.frame_at(age, 1.2, 0.41);
            assert_eq!(x, f.frame_at(age, 1.2, 0.41));
            assert!(x.a >= last, "{f:?} at {age}");
            last = x.a;
        }
    }
}

/// A version 1 effect with a sprite material and a flipbook.
const SMOKE: &str = r#"(
    version: 1,
    name: "example_smoke",
    category: Ambient,
    bounds_m: 2.0,
    emitters: [
        (
            name: "puffs",
            max_particles: 64,
            modules: [
                SpawnRate(per_second: 10.0),
                Lifetime(min_s: 1.0, max_s: 2.0),
                Sprite(blend: Alpha, soft_m: 0.1, material: Some("smoke"), normal_bend: 0.7),
                Flipbook(columns: 4, rows: 2, frames: 7, mode: Rate, fps: 12.0, end: Loop, random_start: true),
            ],
        ),
    ],
)"#;

#[test]
fn sprite_material_and_flipbook_round_trip() {
    let registry = ModuleRegistry::builtin();
    let v1 = VfxSystem::from_ron(SMOKE).unwrap();
    let direct = v1.compile().unwrap();
    let e = &direct.emitters[0];
    assert_eq!(e.material.as_deref(), Some("smoke"));
    assert_eq!(
        e.flipbook,
        Some(Flipbook {
            columns: 4,
            rows: 2,
            frames: 7,
            mode: FlipbookMode::Rate,
            cycles: 1.0,
            fps: 12.0,
            end: FlipbookEnd::Loop,
            random_start: true,
            blend: true,
        })
    );

    // Version 1 to a graph, through RON, and lowered: the same compiled emitter.
    let text = VfxGraph::from_v1(&v1).to_ron().unwrap();
    let graph = load_mvfx(&text, &registry).unwrap();
    let lowered = graph.compile(&registry).unwrap();
    assert_eq!(lowered, direct);
    let bits = |e: &CompiledEmitter| e.params.map(f32::to_bits);
    assert_eq!(bits(&lowered.emitters[0]), bits(e));
    assert_eq!(system_from_mvfx(SMOKE).unwrap().compile().unwrap(), direct);

    // Files without the new fields load with no material, the default bend and no flipbook.
    let plain = SMOKE
        .replace(", material: Some(\"smoke\"), normal_bend: 0.7", "")
        .replace(
            "Flipbook(columns: 4, rows: 2, frames: 7, mode: Rate, fps: 12.0, end: Loop, random_start: true),",
            "",
        );
    for text in [plain.as_str(), EXAMPLE_EFFECT] {
        let compiled = system_from_mvfx(text).unwrap().compile().unwrap();
        let e = &compiled.emitters[0];
        assert_eq!(e.material, None);
        assert_eq!(e.flipbook, None);
        assert_eq!(e.params[61], DEFAULT_NORMAL_BEND);
        let v1 = VfxSystem::from_ron(text).unwrap();
        assert!(v1.emitters[0].modules.iter().any(|m| matches!(
            m,
            EmitterModule::Sprite {
                material: None,
                normal_bend: 0.5,
                ..
            }
        )));
    }
}

#[test]
fn flipbook_and_sprite_values_are_checked() {
    let refused = |from: &str, to: &str, module: &str| {
        let text = SMOKE.replace(from, to);
        assert_ne!(text, SMOKE, "{from}");
        match VfxSystem::from_ron(&text) {
            Err(VfxAssetError::BadValue { module: m, .. }) => assert_eq!(m, module, "{to}"),
            other => panic!("{to}: {other:?}"),
        }
    };
    refused("columns: 4", "columns: 0", "Flipbook");
    refused("rows: 2", "rows: 65", "Flipbook");
    refused(
        "columns: 4, rows: 2, frames: 7",
        "columns: 2, rows: 4, frames: 9",
        "Flipbook",
    );
    refused("mode: Rate,", "mode: OverLife, cycles: 0.0,", "Flipbook");
    refused("fps: 12.0", "fps: -1.0", "Flipbook");
    refused("normal_bend: 0.7", "normal_bend: 1.5", "Sprite");
    refused("Some(\"smoke\")", "Some(\"a b\")", "Sprite");
    refused("Some(\"smoke\")", "Some(\"\")", "Sprite");
    let long = format!("Some(\"{}\")", "m".repeat(129));
    refused("Some(\"smoke\")", &long, "Sprite");

    // A graph's material input is checked when it validates.
    let registry = ModuleRegistry::builtin();
    let mut graph = VfxGraph::from_v1(&VfxSystem::from_ron(SMOKE).unwrap());
    let sprite = graph.emitters[0]
        .nodes
        .iter_mut()
        .find(|n| n.module == "Sprite")
        .unwrap();
    sprite.inputs.insert(
        "material".into(),
        Input::Value(ParamValue::Material("m".repeat(129))),
    );
    assert!(matches!(
        graph.validate(&registry),
        Err(VfxGraphError::BadMaterial { ref module, ref input, .. })
            if module == "Sprite" && input == "material"
    ));
    sprite_input(&mut graph, ParamValue::Material("a\tb".into()));
    assert!(matches!(
        graph.validate(&registry),
        Err(VfxGraphError::BadMaterial { .. })
    ));
    // Empty is no material.
    sprite_input(&mut graph, ParamValue::Material(String::new()));
    let lowered = graph.compile(&registry).unwrap();
    assert_eq!(lowered.emitters[0].material, None);
}

fn sprite_input(graph: &mut VfxGraph, value: ParamValue) {
    let sprite = graph.emitters[0]
        .nodes
        .iter_mut()
        .find(|n| n.module == "Sprite")
        .unwrap();
    sprite.inputs.insert("material".into(), Input::Value(value));
}

#[test]
fn emitter_params_pack_the_flipbook_like_the_wgsl() {
    let compile = |text: &str| {
        VfxSystem::from_ron(text)
            .unwrap()
            .compile()
            .unwrap()
            .emitters[0]
            .clone()
    };

    // Rate + Loop + random_start + blend: flags 1 + 2 + 4 + 8.
    let e = compile(SMOKE);
    assert_eq!(
        &e.params[56..64],
        &[4.0, 2.0, 7.0, 15.0, 12.0, 0.7, 0.0, 0.0]
    );

    // OverLife + Hold + blend, frames 0: the whole grid, cycles in the rate slot.
    let text = SMOKE.replace(
        "Flipbook(columns: 4, rows: 2, frames: 7, mode: Rate, fps: 12.0, end: Loop, random_start: true)",
        "Flipbook(columns: 4, rows: 2, cycles: 1.5)",
    );
    let e = compile(&text);
    assert_eq!(&e.params[56..64], &[4.0, 2.0, 8.0, 8.0, 1.5, 0.7, 0.0, 0.0]);

    // No Flipbook module: columns 0. No Sprite module: the default bend.
    let text = SMOKE.replace(
        "Flipbook(columns: 4, rows: 2, frames: 7, mode: Rate, fps: 12.0, end: Loop, random_start: true),",
        "",
    );
    let e = compile(&text);
    assert_eq!(e.params[56], 0.0);
    assert_eq!(&e.params[60..62], &[0.0, 0.7]);
    let text = text.replace(
        "Sprite(blend: Alpha, soft_m: 0.1, material: Some(\"smoke\"), normal_bend: 0.7),",
        "",
    );
    let e = compile(&text);
    assert_eq!(e.params[56], 0.0);
    assert_eq!(e.params[61], DEFAULT_NORMAL_BEND);
}
