//! Ribbon, beam and mesh render modules (VFX-06): what they pack, how they convert to graph
//! nodes and back, how they widen an emitter's bounds, and what they refuse.

use euc_vfx_graph::*;

fn effect(render: &str) -> String {
    format!(
        "(version: 1, name: \"r\", category: Weapons, bounds_m: 4.0, emitters: [(name: \"e\", \
         max_particles: 64, modules: [SpawnBurst(at_s: 0.0, count: 8), \
         Lifetime(min_s: 1.0, max_s: 1.0), VelocityCone(direction: (1.0, 0.0, 0.0), \
         angle_deg: 0.0, min_mps: 50.0, max_mps: 50.0), InitSize(min_m: 0.1, max_m: 0.1), \
         {render}])])"
    )
}

fn compiled(render: &str) -> CompiledEmitter {
    VfxSystem::from_ron(&effect(render))
        .unwrap_or_else(|e| panic!("{render}: {e}"))
        .compile()
        .unwrap()
        .emitters
        .remove(0)
}

#[test]
fn render_modules_pack_their_renderer() {
    let sprite = compiled("Sprite(blend: Alpha, soft_m: 0.0)");
    assert_eq!(sprite.renderer, VfxRenderer::Sprite);
    assert_eq!(sprite.params[64..68], [0.0; 4]);
    // No render module draws sprites.
    assert_eq!(
        VfxSystem::from_ron(&effect("Drag(per_second: 0.0)"))
            .unwrap()
            .compile()
            .unwrap()
            .emitters[0]
            .renderer,
        VfxRenderer::Sprite
    );

    let ribbon = compiled("Ribbon(blend: Additive, material: Some(\"fx.trail\"))");
    assert_eq!(ribbon.renderer, VfxRenderer::Ribbon);
    assert_eq!(ribbon.blend, SpriteBlend::Additive);
    assert_eq!(ribbon.material.as_deref(), Some("fx.trail"));
    assert_eq!(ribbon.params[64], 1.0);

    let beam = compiled("Beam(blend: Additive, length_s: 0.05)");
    assert_eq!(beam.renderer, VfxRenderer::Beam);
    assert_eq!(beam.params[64..66], [2.0, 0.05]);
    let short = compiled("Beam(blend: Alpha)");
    assert_eq!(short.params[65], DEFAULT_BEAM_LENGTH_S);

    let mesh = compiled("Mesh(shape: Prism, stretch: 2.5, spin_rps: -3.0)");
    assert_eq!(mesh.renderer, VfxRenderer::Mesh);
    assert_eq!(mesh.params[64..68], [3.0, 2.5, 1.0, -3.0]);
    assert_eq!(mesh.material, None);
    let cube = compiled("Mesh()");
    assert_eq!(cube.params[64..68], [3.0, 1.0, 0.0, 0.0]);
}

#[test]
fn render_modules_widen_the_bounds_by_what_they_draw() {
    let reach = |e: &CompiledEmitter| e.local_bounds().1[1];
    let sprite = compiled("Sprite(blend: Alpha, soft_m: 0.0)");
    // 50 m/s for 1 s, and half a 10 cm sprite.
    assert!((reach(&sprite) - 50.05).abs() < 1e-3, "{}", reach(&sprite));
    // A beam's tail is 50 m/s × 0.2 s back.
    let beam = compiled("Beam(blend: Alpha, length_s: 0.2)");
    assert!((reach(&beam) - 60.0).abs() < 1e-3, "{}", reach(&beam));
    // A box 4 times as long as it is wide reaches √18 / 2 of its width.
    let mesh = compiled("Mesh(stretch: 4.0)");
    let corner = 0.1 * 0.5 * 18f32.sqrt();
    assert!(
        (reach(&mesh) - (50.0 + corner)).abs() < 1e-3,
        "{}",
        reach(&mesh)
    );
}

#[test]
fn render_modules_convert_to_graph_nodes_and_back() {
    let registry = ModuleRegistry::builtin();
    for render in [
        "Ribbon(blend: Premultiplied, material: Some(\"fx.trail\"))",
        "Beam(blend: Additive, length_s: 0.03)",
        "Mesh(shape: Prism, material: Some(\"fx.brass\"), stretch: 3.0, spin_rps: 2.0)",
    ] {
        let system = VfxSystem::from_ron(&effect(render)).unwrap();
        let graph = VfxGraph::from_v1(&system);
        let text = graph.to_ron().unwrap();
        let back = load_mvfx(&text, &registry).unwrap();
        assert_eq!(back, graph, "{render}");
        assert_eq!(
            back.compile(&registry).unwrap(),
            system.compile().unwrap(),
            "{render}"
        );
    }
}

#[test]
fn bad_render_modules_are_refused() {
    let refused = |render: &str| VfxSystem::from_ron(&effect(render)).unwrap_err();
    assert!(matches!(
        refused("Sprite(blend: Alpha, soft_m: 0.0), Beam(blend: Alpha)"),
        VfxAssetError::DuplicateModule { module: "Beam", .. }
    ));
    assert!(matches!(
        refused("Ribbon(blend: Alpha), Flipbook(columns: 2, rows: 2)"),
        VfxAssetError::BadValue {
            module: "Flipbook",
            ..
        }
    ));
    assert!(matches!(
        refused("Mesh(), Flipbook(columns: 2, rows: 2)"),
        VfxAssetError::BadValue {
            module: "Flipbook",
            ..
        }
    ));
    // A beam may play a flipbook.
    compiled("Beam(blend: Alpha), Flipbook(columns: 2, rows: 2)");
    for bad in [
        "Mesh(stretch: 0.0)",
        "Mesh(spin_rps: 5000.0)",
        "Beam(blend: Alpha, length_s: -1.0)",
        "Ribbon(blend: Alpha, material: Some(\"has space\"))",
    ] {
        assert!(
            matches!(refused(bad), VfxAssetError::BadValue { .. }),
            "{bad}"
        );
    }
}
