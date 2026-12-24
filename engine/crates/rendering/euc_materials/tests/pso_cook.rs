//! The device-free PSO cook: a build machine with no GPU writes the payload a runtime with the
//! same materials and cull states would, entry for entry.

mod common;

use std::collections::BTreeSet;

use euc_materials::{
    standard_decal_material, standard_material, standard_particle_flipbook_material,
    standard_particle_material, BlobLibrary, Material, MaterialDomain, MaterialError,
    MaterialGraph, MaterialInstance, MaterialLibrary, MaterialRuntime, MaterialSettings, NodeOp,
    ParticleLighting, PipelineSpec, PsoCook, PsoManifest, ShaderDiagnostic, ShadingModelId,
    StaticSwitchDecl, PSO_MANIFEST_FILE, STANDARD_OPAQUE, STANDARD_TRANSLUCENT,
};
use euc_renderer::{Renderer, RendererDesc};
use euc_rhi::Device;

fn settings() -> MaterialSettings {
    MaterialSettings {
        param_buffer_mb: 16,
        ..MaterialSettings::default()
    }
}

fn cook() -> PsoCook {
    let mut cook = PsoCook::new(settings());
    for domain in [
        MaterialDomain::Surface,
        MaterialDomain::Masked,
        // Translucent draws in the renderer's translucency pass.
        MaterialDomain::Translucent,
    ] {
        cook.add_material(standard_material(domain)).unwrap();
    }
    cook.add_cull(STANDARD_OPAQUE, true).unwrap();
    cook
}

#[test]
fn the_device_free_cook_writes_a_payload() {
    let dir = std::env::temp_dir().join(format!("euc_materials_pso_cook_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let manifest = cook().cook(&dir).unwrap();
    // Opaque: one-sided and two-sided; masked: one-sided and its shadow depth pipeline. The
    // G-buffer pipelines in all four draw bins, the shadow pipeline on both vertex paths;
    // translucent: its forward pipelines in all four draw bins.
    let labels: Vec<&str> = manifest.records.iter().map(|r| r.label.as_str()).collect();
    assert_eq!(manifest.records.len(), 18, "{labels:?}");
    for label in [
        "materials.standard.opaque.two_sided.gbuffer.static",
        "materials.standard.masked.shadow.static",
        "materials.standard.masked.shadow.skinned",
    ] {
        assert!(labels.contains(&label), "{labels:?}");
    }
    let text = std::fs::read_to_string(dir.join(PSO_MANIFEST_FILE)).unwrap();
    assert_eq!(text, manifest.to_ron().unwrap());
    let back = PsoManifest::from_ron(&text).unwrap();
    for (a, b) in manifest.records.iter().zip(&back.records) {
        assert_eq!(a.id().unwrap(), b.id().unwrap());
    }
    // Every shader the manifest names has its blob.
    BlobLibrary::load(&dir).unwrap();
    let blobs = std::fs::read_dir(dir.join("blobs")).unwrap().count();
    assert_eq!(blobs, manifest.shaders().len());

    let mut cook = cook();
    assert!(matches!(
        cook.add_cull("standard.nothing", true),
        Err(MaterialError::Unknown(_))
    ));
    assert!(matches!(
        cook.add_material(standard_material(MaterialDomain::Surface)),
        Err(MaterialError::Duplicate(_))
    ));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_device_free_cook_matches_the_runtime() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut renderer = Renderer::new(&device, RendererDesc::default()).unwrap();
    let mut runtime = MaterialRuntime::new(&device, settings()).unwrap();
    for domain in [
        MaterialDomain::Surface,
        MaterialDomain::Masked,
        MaterialDomain::Translucent,
    ] {
        runtime.add_material(standard_material(domain)).unwrap();
    }
    let instance = MaterialInstance {
        two_sided: Some(true),
        ..MaterialInstance::new("two", STANDARD_OPAQUE)
    };
    runtime
        .add_instance(renderer.scene_mut(), instance)
        .unwrap();
    let from_runtime = runtime.pso_manifest().unwrap().to_ron().unwrap();
    let from_cook = cook().manifest().unwrap().to_ron().unwrap();
    assert_eq!(from_cook, from_runtime);
}

#[test]
fn the_cook_matches_the_runtime_with_translucent_materials() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut renderer = Renderer::new(&device, RendererDesc::default()).unwrap();
    let mut runtime = MaterialRuntime::new(&device, settings()).unwrap();
    runtime
        .add_material(standard_material(MaterialDomain::Translucent))
        .unwrap();
    for (name, two_sided) in [("glass", false), ("bottle", true)] {
        let instance = MaterialInstance {
            two_sided: Some(two_sided),
            ..MaterialInstance::new(name, STANDARD_TRANSLUCENT)
        };
        runtime
            .add_instance(renderer.scene_mut(), instance)
            .unwrap();
    }
    let from_runtime = runtime.pso_manifest().unwrap();
    let mut cook = PsoCook::new(settings());
    cook.add_material(standard_material(MaterialDomain::Translucent))
        .unwrap();
    cook.add_cull(STANDARD_TRANSLUCENT, true).unwrap();
    let from_cook = cook.manifest().unwrap();
    assert_eq!(from_cook.records.len(), from_runtime.records.len());
    for (a, b) in from_cook.records.iter().zip(&from_runtime.records) {
        assert_eq!(a, b);
    }
    let labels: Vec<&str> = from_cook.records.iter().map(|r| r.label.as_str()).collect();
    let count = |prefix: &str| labels.iter().filter(|l| l.starts_with(prefix)).count();
    assert_eq!(
        count("materials.standard.translucent.forward."),
        4,
        "{labels:?}"
    );
    assert_eq!(
        count("materials.standard.translucent.two_sided.forward."),
        4,
        "{labels:?}"
    );
    assert_eq!(
        count("materials.standard.translucent.two_sided.forward_back."),
        4,
        "{labels:?}"
    );
    assert_eq!(labels.len(), 12, "{labels:?}");
}

#[test]
fn masked_shadow_pipelines_do_not_count_against_the_permutation_budget() {
    // One permutation, two vertex paths: exactly the budget. Mirrored winding variants and
    // shadow pipelines come on top.
    let mut cook = PsoCook::new(MaterialSettings {
        max_permutations: 2,
        ..settings()
    });
    cook.add_material(standard_material(MaterialDomain::Masked))
        .unwrap();
    let manifest = cook.manifest().unwrap();
    assert_eq!(manifest.records.len(), 6);
    assert_eq!(
        manifest.shaders().len(),
        1,
        "one module for G-buffer and shadow"
    );
}

/// A decal whose base colour and opacity each take a switch: four permutations.
fn two_switch_decal() -> Material {
    let mut g = MaterialGraph::new(MaterialDomain::Decal);
    g.static_switches = ["warm", "faint"]
        .map(|name| StaticSwitchDecl {
            name: name.into(),
            default: false,
        })
        .to_vec();
    for (switch, on, off, pin) in [
        (
            "warm",
            vec![0.9, 0.4, 0.1],
            vec![0.1, 0.4, 0.9],
            "base_color",
        ),
        ("faint", vec![0.3], vec![1.0], "opacity"),
    ] {
        let on = g.add(NodeOp::Constant { value: on });
        let off = g.add(NodeOp::Constant { value: off });
        let s = g.add(NodeOp::StaticSwitch {
            name: switch.into(),
        });
        g.connect(on, "out", s, "on");
        g.connect(off, "out", s, "off");
        g.connect_output(s, "out", pin);
    }
    Material::new("two_switch.decal", g)
}

/// The decal and particle records, with resolve off or on.
fn cook_with_decals_and_particles(resolve: bool) -> (PsoManifest, PsoManifest) {
    let materials = || {
        [
            standard_material(MaterialDomain::Surface),
            standard_material(MaterialDomain::Masked),
            standard_decal_material(),
            two_switch_decal(),
            standard_particle_material(),
        ]
    };
    let mut cook = PsoCook::new(settings());
    cook.set_resolve(resolve);
    for material in materials() {
        cook.add_material(material).unwrap();
    }
    cook.add_particle_stage(common::rig::test_quads()).unwrap();
    let from_cook = cook.manifest().unwrap();

    let device = Device::headless_for_test().expect("adapter");
    let mut runtime = MaterialRuntime::new(&device, settings()).unwrap();
    runtime.set_resolve(resolve);
    for material in materials() {
        runtime.add_material(material).unwrap();
    }
    runtime
        .add_particle_stage(common::rig::test_quads())
        .unwrap();
    (from_cook, runtime.pso_manifest().unwrap())
}

#[test]
fn the_cook_matches_the_runtime_with_decals_and_particles() {
    if Device::headless_for_test().is_none() {
        return;
    }
    let (cook, runtime) = cook_with_decals_and_particles(false);
    assert_eq!(cook.to_ron().unwrap(), runtime.to_ron().unwrap());
    let labels =
        |m: &PsoManifest| -> Vec<String> { m.records.iter().map(|r| r.label.clone()).collect() };
    let off = labels(&cook);
    for label in [
        "materials.standard.decal.decal",
        "materials.two_switch.decal.decal",
        "materials.standard.particle.particle.test_quads",
        "materials.fallback.particle.test_quads",
    ] {
        assert!(off.iter().any(|l| l == label), "{label}: {off:?}");
    }
    // Four permutations of the two-switch decal, one module each.
    let decal_records = |labels: &[String]| -> Vec<String> {
        labels
            .iter()
            .filter(|l| l.ends_with(".decal") || l.contains(".particle."))
            .cloned()
            .collect()
    };
    assert_eq!(
        off.iter()
            .filter(|l| *l == "materials.two_switch.decal.decal")
            .count(),
        4,
        "{off:?}"
    );

    // Resolve on: equal entry for entry, resolve records only for Surface materials, and the
    // same decal, particle and fallback records.
    let (cook_on, runtime_on) = cook_with_decals_and_particles(true);
    assert_eq!(cook_on.to_ron().unwrap(), runtime_on.to_ron().unwrap());
    let on = labels(&cook_on);
    let resolve: Vec<&String> = on.iter().filter(|l| l.ends_with(".resolve")).collect();
    assert!(!resolve.is_empty());
    for label in &resolve {
        assert!(label.starts_with("materials.standard.opaque."), "{label}");
    }
    let records = |m: &PsoManifest, keep: &[String]| {
        m.records
            .iter()
            .filter(|r| keep.contains(&r.label))
            .map(|r| r.to_owned())
            .collect::<Vec<_>>()
    };
    let kept = decal_records(&off);
    assert_eq!(records(&cook, &kept), records(&cook_on, &kept));
    assert_eq!(decal_records(&on), kept);
}

/// VFX-17: a per-pixel material's second pipeline cooks as the runtime builds it.
#[test]
fn the_cook_matches_the_runtime_with_a_pixel_part() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let materials = || {
        [
            vertex_colour_particle("test.px", ParticleLighting::LitPerPixel),
            vertex_colour_particle("test.lit", ParticleLighting::Lit),
        ]
    };
    let mut cook = PsoCook::new(settings());
    let mut runtime = MaterialRuntime::new(&device, settings()).unwrap();
    for material in materials() {
        cook.add_material(material).unwrap();
    }
    for material in materials() {
        runtime.add_material(material).unwrap();
    }
    for stage in [
        common::rig::lit_test_quads(),
        common::rig::pixel_test_quads(),
    ] {
        cook.add_particle_stage(stage.clone()).unwrap();
        runtime.add_particle_stage(stage).unwrap();
    }
    let from_cook = cook.manifest().unwrap();
    let from_runtime = runtime.pso_manifest().unwrap();
    assert_eq!(from_cook.to_ron().unwrap(), from_runtime.to_ron().unwrap());
    let pixel: Vec<&str> = from_cook
        .records
        .iter()
        .map(|r| r.label.as_str())
        .filter(|l| l.ends_with("_pixel"))
        .collect();
    assert_eq!(
        pixel,
        ["materials.test.px.particle.test_quads_turned_pixel"]
    );
}

/// A Particle material that shades its vertex colour, with `lighting`.
fn vertex_colour_particle(name: &str, lighting: ParticleLighting) -> Material {
    let mut g = MaterialGraph::new(MaterialDomain::Particle);
    let colour = g.add(NodeOp::VertexColor);
    g.connect_output(colour, "rgb", "base_color");
    g.connect_output(colour, "a", "opacity");
    let mut material = Material::new(name, g);
    material.particle.lighting = lighting;
    material
}

#[test]
fn the_cook_matches_the_runtime_with_lit_particle_stages() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let materials = || {
        [
            standard_particle_material(),
            standard_particle_flipbook_material(),
            vertex_colour_particle("test.lit", ParticleLighting::Lit),
            vertex_colour_particle("test.unlit", ParticleLighting::Unlit),
        ]
    };
    let stage = common::rig::lit_test_quads;
    let mut cook = PsoCook::new(settings());
    for material in materials() {
        cook.add_material(material).unwrap();
    }
    cook.add_particle_stage(stage()).unwrap();
    let from_cook = cook.manifest().unwrap();
    let mut runtime = MaterialRuntime::new(&device, settings()).unwrap();
    for material in materials() {
        runtime.add_material(material).unwrap();
    }
    runtime.add_particle_stage(stage()).unwrap();
    let from_runtime = runtime.pso_manifest().unwrap();
    assert_eq!(from_cook.records.len(), from_runtime.records.len());
    for (a, b) in from_cook.records.iter().zip(&from_runtime.records) {
        assert_eq!(a, b);
    }
    assert_eq!(from_cook.to_ron().unwrap(), from_runtime.to_ron().unwrap());

    let record = |label: &str| {
        from_cook
            .records
            .iter()
            .find(|r| r.label == label)
            .unwrap_or_else(|| panic!("{label}"))
    };
    let group2 = |label: &str| match &record(label).spec {
        PipelineSpec::Graphics { layouts, .. } => layouts[2].clone(),
        other => panic!("{other:?}"),
    };
    record("materials.fallback.particle.test_quads_lit");
    assert_eq!(
        group2("materials.fallback.particle.test_quads_lit.lit"),
        euc_materials::particle_lit_inputs_layout_desc()
    );
    assert_eq!(
        group2("materials.test.lit.particle.test_quads_lit"),
        euc_materials::particle_lit_inputs_layout_desc()
    );
    assert_eq!(
        group2("materials.test.unlit.particle.test_quads_lit"),
        euc_materials::particle_inputs_layout_desc()
    );
    record("materials.standard.particle_flipbook.particle.test_quads_lit");
}

#[test]
fn a_registered_model_validates_compiles_and_cooks_off_the_runtime() {
    // A graph naming model 3, which the app registers with its runtime.
    let mut material = standard_material(MaterialDomain::Surface);
    material.name = "test.model3".into();
    material.graph.shading_model = ShadingModelId(3);
    let models: BTreeSet<ShadingModelId> = [ShadingModelId(3)].into();
    let includes = Default::default();
    let refused = |d: &[ShaderDiagnostic]| {
        d.iter()
            .any(|d| d.message.contains("shading model 3 is not registered"))
    };

    assert!(refused(&material.graph.validate(&includes)));
    assert!(!refused(
        &material.graph.validate_with_models(&includes, &models)
    ));

    let mut library = MaterialLibrary::new(settings());
    library.add_material(material.clone()).unwrap();
    let compiled = |library: &MaterialLibrary| {
        library
            .compile(&material, None)
            .unwrap()
            .iter()
            .all(|p| p.compiled.is_some())
    };
    assert!(!compiled(&library));
    library.set_shading_models(models.clone());
    assert_eq!(library.shading_models(), &models);
    assert!(compiled(&library));
    assert!(library.permutation_report().materials.len() == 1);

    let mut cook = PsoCook::new(settings());
    cook.add_material(material).unwrap();
    assert!(
        cook.manifest().is_err(),
        "unregistered, the cook refuses it"
    );
    cook.set_shading_models(models);
    assert!(!cook.manifest().unwrap().records.is_empty());
}

/// LGT-43: a cook with card capture on adds one `materials.<m>.card` record a Surface and
/// Masked permutation and changes no other record; off, the manifest is the one it was.
#[test]
fn card_capture_records_enter_the_manifest_only_when_on() {
    let off = cook().manifest().unwrap();
    let mut on_cook = cook();
    on_cook.set_card_capture(true);
    let on = on_cook.manifest().unwrap();
    assert!(off.records.iter().all(|r| !r.label.ends_with(".card")));
    let cards: Vec<String> = on
        .records
        .iter()
        .map(|r| r.label.clone())
        .filter(|l| l.ends_with(".card"))
        .collect();
    assert_eq!(
        cards,
        [
            "materials.standard.masked.card",
            "materials.standard.opaque.card"
        ]
    );
    let rest: Vec<_> = on
        .records
        .iter()
        .filter(|r| !r.label.ends_with(".card"))
        .cloned()
        .collect();
    assert_eq!(rest, off.records);
}
