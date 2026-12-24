//! GPU tests of materials on whatever adapter is present (lavapipe in CI). Each test returns
//! early when there is no adapter.

use std::collections::BTreeMap;
use std::time::Duration;

use euc_materials::material::{ALPHA_CUTOFF, BASE_COLOR_FACTOR, BASE_COLOR_MAP};
use euc_materials::{
    standard_material, Material, MaterialDomain, MaterialError, MaterialFeature, MaterialGraph,
    MaterialInstance, MaterialRuntime, MaterialSettings, NodeOp, ParameterDecl, ParameterValue,
    PbrAlphaMode, PbrMaterialData, PsoManifest, PsoPrewarmer, SharedRuntime, StaticSwitchDecl,
    TextureRef, ValueType, PSO_MANIFEST_FILE, STANDARD_MASKED, STANDARD_OPAQUE,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    DebugView, InstanceDesc, InstanceId, InstanceOverrides, Mat4, MaterialId, MeshData, Renderer,
    RendererDesc, View, ViewId,
};
use euc_rhi::Device;

const SIZE: u32 = 64;
const WAIT: Duration = Duration::from_secs(120);

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn settings() -> MaterialSettings {
    MaterialSettings {
        param_buffer_mb: 16,
        ..MaterialSettings::default()
    }
}

fn setup(settings: MaterialSettings) -> Option<(Renderer, SharedRuntime)> {
    let device = Device::headless_for_test()?;
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let runtime = MaterialRuntime::new(&device, settings)
        .expect("runtime")
        .shared();
    r.add_feature(Box::new(MaterialFeature::new(runtime.clone())))
        .expect("feature");
    Some((r, runtime))
}

fn spawn(r: &mut Renderer, mesh: &MeshData, material: MaterialId, x: f64) -> InstanceId {
    let device = r.device().clone();
    let scene = r.scene_mut();
    let mesh = scene.meshes_mut().upload(&device, mesh).unwrap();
    let geometry = scene.meshes_mut().single(mesh).unwrap();
    let mut desc = InstanceDesc::new(geometry, at(x, 0.0, 0.0));
    desc.material = material;
    scene.spawn(desc).unwrap()
}

fn cube(r: &mut Renderer, material: MaterialId) -> InstanceId {
    spawn(r, &MeshData::cube(0.5), material, 0.0)
}

fn views() -> [View; 1] {
    [
        View::perspective(ViewId(0), at(0.0, 0.0, 4.0), 1.0, SIZE, SIZE)
            .looking_at(WorldPos::ORIGIN),
    ]
}

fn frame(r: &mut Renderer) -> Vec<u8> {
    let views = views();
    r.render_and_capture(&views, views[0].id)
        .expect("frame")
        .to_rgba8()
        .expect("rgba8")
}

fn pixel(image: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * SIZE + x) * 4) as usize;
    [image[i], image[i + 1], image[i + 2]]
}

fn centre(r: &mut Renderer) -> [u8; 3] {
    pixel(&frame(r), SIZE / 2, SIZE / 2)
}

fn close(a: [u8; 3], b: [u8; 3], tolerance: u8) -> bool {
    (0..3).all(|i| a[i].abs_diff(b[i]) <= tolerance)
}

fn srgb(linear: f32) -> u8 {
    let c = if linear <= 0.003_130_8 {
        linear * 12.92
    } else {
        1.055 * linear.powf(1.0 / 2.4) - 0.055
    };
    (c * 255.0 + 0.5) as u8
}

/// Waits for pipelines, then renders two frames: the first sets the feature flag, the second
/// draws with it on the GPU.
fn settle(r: &mut Renderer, runtime: &SharedRuntime) -> [u8; 3] {
    runtime.lock().unwrap().wait_idle(WAIT);
    frame(r);
    centre(r)
}

fn colour_graph(rgb: [f32; 3]) -> MaterialGraph {
    let mut graph = MaterialGraph::new(MaterialDomain::Surface);
    let colour = graph.add(NodeOp::Color {
        value: [rgb[0], rgb[1], rgb[2], 1.0],
    });
    graph.connect_output(colour, "out", "base_color");
    graph
}

#[test]
fn the_standard_material_draws_textures_and_parameters_into_the_gbuffer() {
    let Some((mut r, runtime)) = setup(settings()) else {
        return;
    };
    r.set_debug_view(DebugView::Albedo);
    let texel = [51u8, 153, 77, 255];
    let id = {
        let mut rt = runtime.lock().unwrap();
        rt.add_material(standard_material(MaterialDomain::Surface))
            .unwrap();
        rt.upload_texture("leaf", 2, 2, &texel.repeat(4), true)
            .unwrap();
        let data = PbrMaterialData {
            name: "leaf".into(),
            base_color: [1.0; 4],
            base_color_texture: Some("leaf".into()),
            metallic: 0.0,
            roughness: 0.8,
            ..PbrMaterialData::default()
        };
        let instance = data.to_instance().unwrap();
        assert_eq!(instance.parent, STANDARD_OPAQUE);
        rt.add_instance(r.scene_mut(), instance).unwrap()
    };
    cube(&mut r, id);
    // First frame: the pipelines compile in the background and the default material draws the
    // cube with the fallback parameters (white).
    let fallback = centre(&mut r);
    assert!(close(fallback, [255, 255, 255], 2), "fallback {fallback:?}");

    let drawn = settle(&mut r, &runtime);
    assert!(
        close(drawn, [texel[0], texel[1], texel[2]], 3),
        "textured {drawn:?}"
    );
    let counters = runtime.lock().unwrap().counters();
    assert_eq!((counters.drawn, counters.fallback), (1, 0));
    assert_eq!(counters.param_bytes, 256);

    // A parameter change reaches the pixels in the next frame.
    runtime
        .lock()
        .unwrap()
        .set_parameter(
            "leaf",
            BASE_COLOR_FACTOR,
            ParameterValue::Vec4([0.5, 0.5, 0.5, 1.0]),
        )
        .unwrap();
    let darker = centre(&mut r);
    let expected = |byte: u8| {
        let linear = ((f32::from(byte) / 255.0 + 0.055) / 1.055).powf(2.4);
        srgb(linear * 0.5)
    };
    assert!(
        close(
            darker,
            [expected(texel[0]), expected(texel[1]), expected(texel[2])],
            3
        ),
        "darker {darker:?}"
    );
    // Roughness and metallic land in the normal target's z and w.
    r.set_debug_view(DebugView::RoughnessMetal);
    let rough = centre(&mut r);
    assert!(close(rough, [srgb(0.8), 0, 0], 3), "roughness {rough:?}");
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

#[test]
fn gltf_occlusion_reaches_gbuffer() {
    let Some((mut r, runtime)) = setup(settings()) else {
        return;
    };
    r.set_debug_view(DebugView::Occlusion);
    // A 2x1 linear map: no occlusion on the left texel, a quarter of the light on the right.
    // UV set 0 reads the left texel and UV set 1 the right one, so the value shows which set
    // the map read.
    let map = [255u8, 0, 0, 255, 64, 0, 0, 255];
    let mut mesh = MeshData::cube(0.5);
    mesh.uvs = vec![[0.25, 0.5]; mesh.positions.len()];
    mesh.uv1 = vec![[0.75, 0.5]; mesh.positions.len()];
    let add =
        |rt: &mut MaterialRuntime, r: &mut Renderer, name: &str, uv_set: u32, strength: f32| {
            let data = PbrMaterialData {
                name: name.into(),
                occlusion_texture: Some("ao".into()),
                occlusion_strength: strength,
                occlusion_uv_set: uv_set,
                metallic: 0.0,
                ..PbrMaterialData::default()
            };
            rt.add_instance(r.scene_mut(), data.to_instance().unwrap())
                .unwrap()
        };
    let (set0, set1, half) = {
        let mut rt = runtime.lock().unwrap();
        rt.add_material(standard_material(MaterialDomain::Surface))
            .unwrap();
        rt.upload_texture("ao", 2, 1, &map, false).unwrap();
        (
            add(&mut rt, &mut r, "set0", 0, 1.0),
            add(&mut rt, &mut r, "set1", 1, 1.0),
            add(&mut rt, &mut r, "half", 1, 0.5),
        )
    };
    let occlusion = |r: &mut Renderer, mesh: &MeshData, material: MaterialId| {
        let instance = spawn(r, mesh, material, 0.0);
        let value = settle(r, &runtime)[0];
        r.scene_mut().despawn(instance);
        value
    };
    let quarter = 64.0 / 255.0;
    assert!(
        close([occlusion(&mut r, &mesh, set0); 3], [255; 3], 2),
        "UV set 0 reads no occlusion"
    );
    let got = occlusion(&mut r, &mesh, set1);
    assert!(close([got; 3], [srgb(quarter); 3], 3), "UV set 1: {got}");
    let got = occlusion(&mut r, &mesh, half);
    let want = srgb(1.0 + (quarter - 1.0) * 0.5);
    assert!(
        close([got; 3], [want; 3], 3),
        "half strength: {got} vs {want}"
    );
    // A mesh without a second UV set reads set 0 for set 1.
    mesh.uv1.clear();
    assert!(close([occlusion(&mut r, &mesh, set1); 3], [255; 3], 2));
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

#[test]
fn removed_instance_frees_block() {
    let Some((mut r, runtime)) = setup(settings()) else {
        return;
    };
    r.set_debug_view(DebugView::Albedo);
    let data = |name: &str| PbrMaterialData {
        name: name.into(),
        base_color: [0.2, 0.6, 0.3, 1.0],
        metallic: 0.0,
        ..PbrMaterialData::default()
    };
    let (keep, gone) = {
        let mut rt = runtime.lock().unwrap();
        rt.add_material(standard_material(MaterialDomain::Surface))
            .unwrap();
        let keep = rt
            .add_instance(r.scene_mut(), data("keep").to_instance().unwrap())
            .unwrap();
        let gone = rt
            .add_instance(r.scene_mut(), data("gone").to_instance().unwrap())
            .unwrap();
        (keep, gone)
    };
    cube(&mut r, keep);
    let placed = spawn(&mut r, &MeshData::cube(0.5), gone, 3.0);
    settle(&mut r, &runtime);
    let before = runtime.lock().unwrap().counters();
    assert_eq!(before.param_bytes, 512, "two blocks");
    let materials = r.scene_mut().material_count();
    {
        let mut rt = runtime.lock().unwrap();
        // Still drawn by an instance in the scene: refused, nothing freed.
        assert!(matches!(
            rt.remove_instance(r.scene_mut(), "gone"),
            Err(MaterialError::InUse { .. })
        ));
        assert_eq!(rt.counters().param_bytes, 512);
        // A material with instances cannot go either.
        assert!(matches!(
            rt.remove_material(STANDARD_OPAQUE),
            Err(MaterialError::InUse { .. })
        ));
    }
    r.scene_mut().despawn(placed);
    {
        let mut rt = runtime.lock().unwrap();
        rt.remove_instance(r.scene_mut(), "gone").unwrap();
        assert_eq!(rt.counters().param_bytes, 256, "its block is free");
        assert!(rt.instance("gone").is_none());
        assert!(matches!(
            rt.remove_instance(r.scene_mut(), "gone"),
            Err(MaterialError::Unknown(_))
        ));
    }
    assert_eq!(r.scene_mut().material_count(), materials - 1);
    // The kept instance still draws, and a new instance reuses the freed renderer material.
    let drawn = settle(&mut r, &runtime);
    assert!(
        close(drawn, [srgb(0.2), srgb(0.6), srgb(0.3)], 3),
        "{drawn:?}"
    );
    let again = runtime
        .lock()
        .unwrap()
        .add_instance(r.scene_mut(), data("again").to_instance().unwrap())
        .unwrap();
    assert_eq!(again, gone, "the freed entry is reused");
    assert_eq!(runtime.lock().unwrap().counters().param_bytes, 512);
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

#[test]
fn override_changes_one_entity_only() {
    let Some((mut r, runtime)) = setup(settings()) else {
        return;
    };
    r.set_debug_view(DebugView::Albedo);
    let id = {
        let mut rt = runtime.lock().unwrap();
        rt.add_material(standard_material(MaterialDomain::Surface))
            .unwrap();
        let data = PbrMaterialData {
            name: "shared".into(),
            base_color: [0.8, 0.8, 0.8, 1.0],
            metallic: 0.0,
            ..PbrMaterialData::default()
        };
        rt.add_instance(r.scene_mut(), data.to_instance().unwrap())
            .unwrap()
    };
    // Two boxes of one instance, side by side in view.
    let left = spawn(&mut r, &MeshData::cube(0.4), id, -0.6);
    let _right = spawn(&mut r, &MeshData::cube(0.4), id, 0.6);
    runtime.lock().unwrap().wait_idle(WAIT);
    frame(&mut r);
    let sides = |r: &mut Renderer| {
        let image = frame(r);
        (
            pixel(&image, SIZE / 2 - 10, SIZE / 2),
            pixel(&image, SIZE / 2 + 10, SIZE / 2),
        )
    };
    let (a, b) = sides(&mut r);
    assert!(close(a, b, 2), "same instance, same colour: {a:?} {b:?}");
    r.scene_mut()
        .set_overrides(
            left,
            InstanceOverrides {
                tint: [1.0, 0.25, 0.25, 1.0],
                emissive: [0.0, 0.0, 2.0],
            },
        )
        .unwrap();
    let (tinted, plain) = sides(&mut r);
    assert!(
        close(tinted, [srgb(0.8), srgb(0.2), srgb(0.2)], 3),
        "tinted {tinted:?}"
    );
    assert!(close(plain, b, 2), "the other box is unchanged: {plain:?}");
    r.set_debug_view(DebugView::Emissive);
    let (glow, dark) = sides(&mut r);
    assert!(
        glow[2] > 200 && dark == [0, 0, 0],
        "emission {glow:?} {dark:?}"
    );
    assert_eq!(
        runtime.lock().unwrap().counters().param_bytes,
        256,
        "no block of its own"
    );
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

#[test]
fn every_node_kind_compiles_to_wgsl_that_naga_accepts_in_every_permutation() {
    // With the fallback off, pipelines compile when the instance is added and draw at once.
    let Some((mut r, runtime)) = setup(MaterialSettings {
        uber_fallback: false,
        ..settings()
    }) else {
        return;
    };
    let mut graph = MaterialGraph::new(MaterialDomain::Masked);
    graph.parameters = vec![
        ParameterDecl::texture(
            "albedo",
            TextureRef::Builtin(euc_materials::BuiltinTexture::White),
        ),
        ParameterDecl::color("tint", [0.9, 0.5, 0.2, 1.0]),
        ParameterDecl::float("blend", 0.25),
        ParameterDecl::sampler("clamp", euc_materials::SamplerValue::default()),
    ];
    graph.static_switches = vec![StaticSwitchDecl {
        name: "detail".into(),
        default: false,
    }];
    let uv = graph.add(NodeOp::TexCoord);
    let tiling = graph.add(NodeOp::TilingOffset);
    graph.connect(uv, "out", tiling, "uv");
    let albedo = graph.add(NodeOp::Parameter {
        name: "albedo".into(),
    });
    let clamp = graph.add(NodeOp::Parameter {
        name: "clamp".into(),
    });
    let sample = graph.add(NodeOp::TextureSample);
    graph.connect(albedo, "out", sample, "texture");
    graph.connect(clamp, "out", sample, "sampler");
    graph.connect(tiling, "out", sample, "uv");
    let tint = graph.add(NodeOp::Parameter {
        name: "tint".into(),
    });
    let blend = graph.add(NodeOp::Parameter {
        name: "blend".into(),
    });
    let lerp = graph.add(NodeOp::Lerp);
    graph.connect(sample, "rgba", lerp, "a");
    graph.connect(tint, "out", lerp, "b");
    graph.connect(blend, "out", lerp, "t");
    let fresnel = graph.add(NodeOp::Fresnel);
    let rim = graph.add(NodeOp::Multiply);
    graph.connect(fresnel, "out", rim, "a");
    let half = graph.add(NodeOp::Constant { value: vec![0.5] });
    graph.connect(half, "out", rim, "b");
    let switch = graph.add(NodeOp::StaticSwitch {
        name: "detail".into(),
    });
    let with_rim = graph.add(NodeOp::Add);
    graph.connect(lerp, "out", with_rim, "a");
    graph.connect(rim, "out", with_rim, "b");
    graph.connect(with_rim, "out", switch, "on");
    graph.connect(lerp, "out", switch, "off");
    let saturate = graph.add(NodeOp::Saturate);
    graph.connect(switch, "out", saturate, "x");
    graph.connect_output(saturate, "out", "base_color");
    let normal = graph.add(NodeOp::NormalMapUnpack { two_channel: true });
    let flat = graph.add(NodeOp::Constant {
        value: vec![0.5, 0.5, 1.0],
    });
    graph.connect(flat, "out", normal, "texel");
    graph.connect_output(normal, "out", "normal");
    let rough = graph.add(NodeOp::Swizzle { mask: "g".into() });
    graph.connect(sample, "rgba", rough, "x");
    let one_minus = graph.add(NodeOp::OneMinus);
    graph.connect(rough, "out", one_minus, "x");
    graph.connect_output(one_minus, "out", "roughness");
    let world = graph.add(NodeOp::WorldPosition);
    let length = graph.add(NodeOp::Length);
    graph.connect(world, "out", length, "x");
    let step = graph.add(NodeOp::Step);
    graph.connect(half, "out", step, "edge");
    graph.connect(length, "out", step, "x");
    graph.connect_output(step, "out", "opacity_mask");
    let time = graph.add(NodeOp::Time);
    let sin = graph.add(NodeOp::Sin);
    graph.connect(time, "out", sin, "x");
    let pulse = graph.add(NodeOp::Combine);
    graph.connect(sin, "out", pulse, "x");
    graph.connect(half, "out", pulse, "y");
    graph.connect(half, "out", pulse, "z");
    let emissive = graph.add(NodeOp::Multiply);
    graph.connect(pulse, "out", emissive, "a");
    graph.connect(half, "out", emissive, "b");
    graph.connect_output(emissive, "out", "emissive");
    assert_eq!(graph.validate(&BTreeMap::new()), Vec::new());

    let id = {
        let mut rt = runtime.lock().unwrap();
        rt.add_material(Material::new("every_node", graph)).unwrap();
        let plain = rt
            .add_instance(r.scene_mut(), MaterialInstance::new("plain", "every_node"))
            .unwrap();
        rt.add_instance(
            r.scene_mut(),
            MaterialInstance::new("detailed", "every_node").with_switch("detail", true),
        )
        .unwrap();
        // naga accepted both modules and their static and skinned pipelines.
        for name in ["plain", "detailed"] {
            assert_eq!(
                rt.status(name),
                Some(euc_materials::InstanceStatus::Ready),
                "{name}: {:?}",
                rt.diagnostics("every_node")
            );
        }
        let wgsl = rt
            .wgsl(
                "every_node",
                &BTreeMap::from([("detail".to_string(), true)]),
            )
            .unwrap();
        assert!(wgsl.contains("discard"));
        assert_eq!(rt.counters().modules, 2);
        plain
    };
    cube(&mut r, id);
    r.set_debug_view(DebugView::Albedo);
    // The flag was set when the instance was added, so the first frame draws the material.
    let drawn = centre(&mut r);
    assert!(drawn[0] > drawn[2], "{drawn:?}");
    assert_eq!(runtime.lock().unwrap().counters().drawn, 2);
    assert_eq!(r.device().take_validation_errors(), Vec::new());

    // MAT-07: a Decal graph and a Particle graph with every node kind their domain allows, in
    // both permutations, the Particle one with a vertex stage. REND-07: a Translucent one.
    let mut rt = runtime.lock().unwrap();
    rt.add_particle_stage(test_quads()).unwrap();
    for (material, domain) in [
        ("every_node_decal", MaterialDomain::Decal),
        ("every_node_particle", MaterialDomain::Particle),
        ("every_node_translucent", MaterialDomain::Translucent),
    ] {
        let graph = every_node_in(domain);
        assert_eq!(graph.validate(&BTreeMap::new()), Vec::new(), "{material}");
        rt.add_material(Material::new(material, graph)).unwrap();
        for (suffix, on) in [("plain", false), ("detailed", true)] {
            rt.add_instance(
                r.scene_mut(),
                MaterialInstance::new(format!("{material}.{suffix}"), material)
                    .with_switch("detail", on),
            )
            .unwrap();
        }
    }
    rt.wait_idle(WAIT);
    for material in [
        "every_node_decal",
        "every_node_particle",
        "every_node_translucent",
    ] {
        for suffix in ["plain", "detailed"] {
            assert_eq!(
                rt.status(&format!("{material}.{suffix}")),
                Some(euc_materials::InstanceStatus::Ready),
                "{material}.{suffix}: {:?}",
                rt.diagnostics(material)
            );
        }
    }
    drop(rt);
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

/// Every node kind `domain` allows (`ParticleData` only in particles; no `Custom`), wired to
/// the pins the domain reads, with a `detail` switch.
fn every_node_in(domain: MaterialDomain) -> MaterialGraph {
    let mut g = MaterialGraph::new(domain);
    g.parameters = vec![
        ParameterDecl::texture(
            "albedo",
            TextureRef::Builtin(euc_materials::BuiltinTexture::White),
        ),
        ParameterDecl::float("blend", 0.25),
        ParameterDecl::sampler("clamp", euc_materials::SamplerValue::default()),
    ];
    g.static_switches = vec![StaticSwitchDecl {
        name: "detail".into(),
        default: false,
    }];
    let k = |g: &mut MaterialGraph, v: &[f32]| g.add(NodeOp::Constant { value: v.to_vec() });
    let bin = |g: &mut MaterialGraph, op: NodeOp, a, b| {
        let n = g.add(op);
        g.connect(a, "out", n, "a");
        g.connect(b, "out", n, "b");
        n
    };
    let un = |g: &mut MaterialGraph, op: NodeOp, x| {
        let n = g.add(op);
        g.connect(x, "out", n, "x");
        n
    };
    let swizzle = |g: &mut MaterialGraph, x, mask: &str| {
        let n = g.add(NodeOp::Swizzle { mask: mask.into() });
        g.connect(x, "out", n, "x");
        n
    };
    // The sample's uv: a chain through the math nodes, from both uv sets and the world.
    let uv = g.add(NodeOp::TexCoord);
    let uv1 = g.add(NodeOp::TexCoord1);
    let tiling = g.add(NodeOp::TilingOffset);
    g.connect(uv1, "out", tiling, "uv");
    let world = g.add(NodeOp::WorldPosition);
    let xz = swizzle(&mut g, world, "xz");
    let blend = g.add(NodeOp::Parameter {
        name: "blend".into(),
    });
    let lerp = g.add(NodeOp::Lerp);
    g.connect(uv, "out", lerp, "a");
    g.connect(xz, "out", lerp, "b");
    g.connect(blend, "out", lerp, "t");
    let two = k(&mut g, &[2.0]);
    let power = bin(&mut g, NodeOp::Power, lerp, two);
    let abs = un(&mut g, NodeOp::Abs, power);
    let three = k(&mut g, &[3.0]);
    let divide = bin(&mut g, NodeOp::Divide, abs, three);
    let low = k(&mut g, &[0.01]);
    let max = bin(&mut g, NodeOp::Max, divide, low);
    let high = k(&mut g, &[50.0]);
    let min = bin(&mut g, NodeOp::Min, max, high);
    let clamp = un(&mut g, NodeOp::Clamp, min);
    let smooth = un(&mut g, NodeOp::SmoothStep, clamp);
    let sqrt = un(&mut g, NodeOp::Sqrt, smooth);
    let cos = un(&mut g, NodeOp::Cos, sqrt);
    let sin = un(&mut g, NodeOp::Sin, cos);
    let floor = un(&mut g, NodeOp::Floor, sin);
    let fract = un(&mut g, NodeOp::Fract, sin);
    let stepped = bin(&mut g, NodeOp::Subtract, fract, floor);
    let coords = bin(&mut g, NodeOp::Add, stepped, tiling);
    let albedo = g.add(NodeOp::Parameter {
        name: "albedo".into(),
    });
    let sampler = g.add(NodeOp::Parameter {
        name: "clamp".into(),
    });
    let sample = g.add(NodeOp::TextureSample);
    g.connect(albedo, "out", sample, "texture");
    g.connect(sampler, "out", sample, "sampler");
    g.connect(coords, "out", sample, "uv");
    // Base colour: the sample tinted by the vertex colour, with a switched rim.
    let colour = g.add(NodeOp::VertexColor);
    let tint = g.add(NodeOp::Color {
        value: [0.9, 0.5, 0.2, 1.0],
    });
    let tinted = g.add(NodeOp::Multiply);
    g.connect(colour, "rgba", tinted, "a");
    g.connect(tint, "out", tinted, "b");
    let base = g.add(NodeOp::Multiply);
    g.connect(sample, "rgba", base, "a");
    g.connect(tinted, "out", base, "b");
    let fresnel = g.add(NodeOp::Fresnel);
    let rim = bin(&mut g, NodeOp::Multiply, fresnel, two);
    let with_rim = bin(&mut g, NodeOp::Add, base, rim);
    let switch = g.add(NodeOp::StaticSwitch {
        name: "detail".into(),
    });
    g.connect(with_rim, "out", switch, "on");
    g.connect(base, "out", switch, "off");
    let rgb = swizzle(&mut g, switch, "rgb");
    let saturated = un(&mut g, NodeOp::Saturate, rgb);
    g.connect_output(saturated, "out", "base_color");
    // Opacity: a step on the view-facing term, by the vertex colour's alpha.
    let normal_in = g.add(NodeOp::VertexNormal);
    let view = g.add(NodeOp::ViewDirection);
    let facing = bin(&mut g, NodeOp::Dot, normal_in, view);
    let length = un(&mut g, NodeOp::Length, view);
    let half = k(&mut g, &[0.5]);
    let step = g.add(NodeOp::Step);
    g.connect(half, "out", step, "edge");
    g.connect(length, "out", step, "x");
    let mut opacity = bin(&mut g, NodeOp::Multiply, step, facing);
    let alpha = g.add(NodeOp::Swizzle { mask: "w".into() });
    g.connect(colour, "rgba", alpha, "x");
    opacity = bin(&mut g, NodeOp::Multiply, opacity, alpha);
    let one_minus = un(&mut g, NodeOp::OneMinus, opacity);
    let opacity = un(&mut g, NodeOp::Saturate, one_minus);
    g.connect_output(opacity, "out", "opacity");
    // Emissive: a pulse in time, and in particles the age.
    let time = g.add(NodeOp::Time);
    let mut pulse = un(&mut g, NodeOp::Sin, time);
    if domain == MaterialDomain::Particle {
        let data = g.add(NodeOp::ParticleData);
        let age = g.add(NodeOp::Add);
        g.connect(pulse, "out", age, "a");
        g.connect(data, "age", age, "b");
        let random = g.add(NodeOp::Add);
        g.connect(age, "out", random, "a");
        g.connect(data, "random", random, "b");
        let blend = g.add(NodeOp::Add);
        g.connect(random, "out", blend, "a");
        g.connect(data, "frame_blend", blend, "b");
        pulse = blend;
    }
    let emissive = g.add(NodeOp::Combine);
    g.connect(pulse, "out", emissive, "x");
    g.connect(half, "out", emissive, "y");
    g.connect(half, "out", emissive, "z");
    g.connect_output(emissive, "out", "emissive");
    if domain == MaterialDomain::Decal {
        let normal = g.add(NodeOp::NormalMapUnpack { two_channel: true });
        g.connect(sample, "rgb", normal, "texel");
        let unit = un(&mut g, NodeOp::Normalize, normal);
        g.connect_output(unit, "out", "normal");
        let rough = g.add(NodeOp::Swizzle { mask: "g".into() });
        g.connect(sample, "rgba", rough, "x");
        g.connect_output(rough, "out", "roughness");
        g.connect_output(half, "out", "metallic");
    }
    g
}

/// `tests/common/rig.rs`'s particle stage, copied: camera-facing quads from a storage buffer.
const TEST_QUADS_WGSL: &str = r#"
struct TestParticle {
    centre_size: vec4<f32>,
    color: vec4<f32>,
    lighting_soft: vec4<f32>,
    misc: vec4<f32>,
};
@group(1) @binding(0) var<storage, read> test_particles: array<TestParticle>;

@vertex
fn vs_test_quads(@builtin(vertex_index) vi: u32, @builtin(instance_index) ii: u32) -> ParticleVarying {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-0.5, -0.5), vec2<f32>(0.5, -0.5), vec2<f32>(0.5, 0.5),
        vec2<f32>(-0.5, -0.5), vec2<f32>(0.5, 0.5), vec2<f32>(-0.5, 0.5));
    let c = corners[vi];
    let p = test_particles[ii];
    let right = vec3<f32>(u_view.view_m[0].x, u_view.view_m[1].x, u_view.view_m[2].x);
    let up = vec3<f32>(u_view.view_m[0].y, u_view.view_m[1].y, u_view.view_m[2].y);
    let back = vec3<f32>(u_view.view_m[0].z, u_view.view_m[1].z, u_view.view_m[2].z);
    let world = p.centre_size.xyz + (right * c.x + up * c.y) * p.centre_size.w;
    var out: ParticleVarying;
    out.clip = u_view.view_proj * vec4<f32>(world, 1.0);
    out.uv = vec2<f32>(c.x + 0.5, 0.5 - c.y);
    out.uv1 = out.uv;
    out.color = p.color;
    out.world = world;
    out.lighting = p.lighting_soft.xyz;
    out.misc = vec4<f32>(p.lighting_soft.w, p.misc.x, p.misc.y, p.misc.z);
    out.normal = back;
    return out;
}
"#;

fn test_quads() -> euc_materials::ParticleVertexStage {
    use euc_rhi::{BindGroupLayoutDesc, BindGroupLayoutEntry, BindingType, ShaderStages};
    euc_materials::ParticleVertexStage {
        name: "test_quads".into(),
        wgsl: TEST_QUADS_WGSL.into(),
        entry: "vs_test_quads".into(),
        lit_entry: None,
        volume_entries: None,
        pixel: None,
        layout: BindGroupLayoutDesc::new(
            "test.particles",
            vec![BindGroupLayoutEntry::new(
                0,
                ShaderStages::VERTEX,
                BindingType::STORAGE_READ,
            )],
        ),
        topology: euc_rhi::PrimitiveTopology::TriangleList,
        vertex_buffers: Vec::new(),
    }
}

#[test]
fn masked_materials_discard_below_the_cutoff() {
    let Some((mut r, runtime)) = setup(settings()) else {
        return;
    };
    r.set_debug_view(DebugView::Albedo);
    let id = {
        let mut rt = runtime.lock().unwrap();
        rt.add_material(standard_material(MaterialDomain::Masked))
            .unwrap();
        let data = PbrMaterialData {
            name: "glass".into(),
            base_color: [0.2, 0.4, 0.6, 0.3],
            alpha_mode: PbrAlphaMode::Mask(0.5),
            double_sided: true,
            ..PbrMaterialData::default()
        };
        let instance = data.to_instance().unwrap();
        assert_eq!(instance.parent, STANDARD_MASKED);
        rt.add_instance(r.scene_mut(), instance).unwrap()
    };
    cube(&mut r, id);
    let cut = settle(&mut r, &runtime);
    assert_eq!(cut, [0, 0, 0], "alpha 0.3 is below the cutoff");
    runtime
        .lock()
        .unwrap()
        .set_parameter("glass", ALPHA_CUTOFF, ParameterValue::Float(0.2))
        .unwrap();
    let kept = centre(&mut r);
    assert!(
        close(kept, [srgb(0.2), srgb(0.4), srgb(0.6)], 3),
        "kept {kept:?}"
    );
}

#[test]
fn skinned_meshes_draw_with_the_skinned_material_pipeline() {
    let Some((mut r, runtime)) = setup(settings()) else {
        return;
    };
    r.set_debug_view(DebugView::Albedo);
    let id = {
        let mut rt = runtime.lock().unwrap();
        rt.add_material(Material::new("green", colour_graph([0.1, 0.8, 0.1])))
            .unwrap();
        rt.add_instance(r.scene_mut(), MaterialInstance::new("g", "green"))
            .unwrap()
    };
    let mut mesh = MeshData::cube(0.5);
    mesh.joints = vec![[0; 4]; mesh.positions.len()];
    mesh.weights = vec![[1.0, 0.0, 0.0, 0.0]; mesh.positions.len()];
    let instance = spawn(&mut r, &mesh, id, 0.0);
    r.scene_mut().set_skin(instance, &[Mat4::IDENTITY]).unwrap();
    let drawn = settle(&mut r, &runtime);
    assert!(
        close(drawn, [srgb(0.1), srgb(0.8), srgb(0.1)], 3),
        "{drawn:?}"
    );
}

/// A normal map tilted towards the map's +X and +Y draws with glTF's convention: +X points where
/// U increases and +Y where V decreases. The cube's +Z face has U along +X and V along +Y, so the
/// normal leans to +X and -Y, with the mesh's stored tangents, without them (screen-derivative
/// frame), and on a skinned mesh. A flipped bitangent sign flips the Y lean.
#[test]
fn normal_maps_follow_stored_tangents_and_the_derivative_frame_agrees() {
    let Some((mut r, runtime)) = setup(settings()) else {
        return;
    };
    r.set_debug_view(DebugView::Normals);
    // Unpacks to about (0.4, 0.6, 0.7).
    let texel = [179u8, 204, 217, 255];
    let id = {
        let mut rt = runtime.lock().unwrap();
        rt.add_material(standard_material(MaterialDomain::Surface))
            .unwrap();
        rt.upload_texture("bump", 2, 2, &texel.repeat(4), false)
            .unwrap();
        let data = PbrMaterialData {
            name: "bumpy".into(),
            base_color: [1.0; 4],
            normal_texture: Some("bump".into()),
            ..PbrMaterialData::default()
        };
        rt.add_instance(r.scene_mut(), data.to_instance().unwrap())
            .unwrap()
    };
    let unpacked = texel.map(|c| f32::from(c) / 255.0 * 2.0 - 1.0);
    let len = (unpacked[0].powi(2) + unpacked[1].powi(2) + unpacked[2].powi(2)).sqrt();
    let [x, y, z] = [0, 1, 2].map(|i| unpacked[i] / len);
    // The debug view writes `n * 0.5 + 0.5`; `sign` is the world Y lean.
    let leaning = |sign: f32| [x, sign * y, z].map(|c| srgb(c * 0.5 + 0.5));

    let stored = MeshData::cube(0.5);
    assert!(stored.tangents.iter().all(|t| t[3] == -1.0));
    let instance = spawn(&mut r, &stored, id, 0.0);
    let drawn = settle(&mut r, &runtime);
    assert!(close(drawn, leaning(-1.0), 4), "stored {drawn:?}");

    let mut derived = MeshData::cube(0.5);
    derived.tangents.clear();
    r.scene_mut().despawn(instance);
    let instance = spawn(&mut r, &derived, id, 0.0);
    frame(&mut r);
    let drawn = centre(&mut r);
    assert!(close(drawn, leaning(-1.0), 4), "derived {drawn:?}");

    let mut flipped = MeshData::cube(0.5);
    for t in &mut flipped.tangents {
        t[3] = 1.0;
    }
    r.scene_mut().despawn(instance);
    let instance = spawn(&mut r, &flipped, id, 0.0);
    frame(&mut r);
    let drawn = centre(&mut r);
    assert!(close(drawn, leaning(1.0), 4), "flipped sign {drawn:?}");

    let mut skinned = MeshData::cube(0.5);
    skinned.joints = vec![[0; 4]; skinned.positions.len()];
    skinned.weights = vec![[1.0, 0.0, 0.0, 0.0]; skinned.positions.len()];
    r.scene_mut().despawn(instance);
    let instance = spawn(&mut r, &skinned, id, 0.0);
    r.scene_mut().set_skin(instance, &[Mat4::IDENTITY]).unwrap();
    let drawn = settle(&mut r, &runtime);
    assert!(close(drawn, leaning(-1.0), 4), "skinned {drawn:?}");
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

/// A skinned mesh's stored tangents skin with its normals (REND-05). The joint turns the cube
/// half a turn about the view axis, so U runs along -X and V along -Y. With the bitangent sign
/// flipped (+1), the stored frame leans the normal to -X and -Y; a frame from screen derivatives
/// would lean it to +Y, and an unskinned tangent to +X. Old skinned data without tangents still
/// draws, through the derivative frame.
#[test]
fn skinned_tangent_follows_rotation() {
    let Some((mut r, runtime)) = setup(settings()) else {
        return;
    };
    r.set_debug_view(DebugView::Normals);
    let texel = [179u8, 204, 217, 255];
    let id = {
        let mut rt = runtime.lock().unwrap();
        rt.add_material(standard_material(MaterialDomain::Surface))
            .unwrap();
        rt.upload_texture("bump", 2, 2, &texel.repeat(4), false)
            .unwrap();
        let data = PbrMaterialData {
            name: "bumpy".into(),
            base_color: [1.0; 4],
            normal_texture: Some("bump".into()),
            ..PbrMaterialData::default()
        };
        rt.add_instance(r.scene_mut(), data.to_instance().unwrap())
            .unwrap()
    };
    let unpacked = texel.map(|c| f32::from(c) / 255.0 * 2.0 - 1.0);
    let len = (unpacked[0].powi(2) + unpacked[1].powi(2) + unpacked[2].powi(2)).sqrt();
    let [x, y, z] = [0, 1, 2].map(|i| unpacked[i] / len);
    let leaning = |sx: f32, sy: f32| [sx * x, sy * y, z].map(|c| srgb(c * 0.5 + 0.5));
    let half_turn = Mat4::from_scale_rotation_translation(
        Vec3::ONE,
        Quat::from_axis_angle(Vec3::Z, std::f32::consts::PI),
        Vec3::ZERO,
    );

    let mut skinned = MeshData::cube(0.5);
    skinned.joints = vec![[0; 4]; skinned.positions.len()];
    skinned.weights = vec![[1.0, 0.0, 0.0, 0.0]; skinned.positions.len()];
    for t in &mut skinned.tangents {
        t[3] = 1.0;
    }
    let instance = spawn(&mut r, &skinned, id, 0.0);
    r.scene_mut().set_skin(instance, &[half_turn]).unwrap();
    let drawn = settle(&mut r, &runtime);
    assert!(close(drawn, leaning(-1.0, -1.0), 4), "skinned {drawn:?}");

    let mut old = skinned.clone();
    old.tangents.clear();
    r.scene_mut().despawn(instance);
    let instance = spawn(&mut r, &old, id, 0.0);
    r.scene_mut().set_skin(instance, &[half_turn]).unwrap();
    frame(&mut r);
    let drawn = centre(&mut r);
    assert!(
        close(drawn, leaning(-1.0, 1.0), 4),
        "without tangents {drawn:?}"
    );
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

#[test]
fn hot_reload_swaps_pipelines_and_errors_keep_the_last_good_one() {
    let Some((mut r, runtime)) = setup(settings()) else {
        return;
    };
    r.set_debug_view(DebugView::Albedo);
    let custom = |graph: &mut MaterialGraph| {
        let call = graph.add(NodeOp::Custom {
            include: "tint".into(),
            function: "tint".into(),
            inputs: vec![],
            output: ValueType::Vec3,
        });
        graph.connect_output(call, "out", "base_color");
    };
    let id = {
        let mut rt = runtime.lock().unwrap();
        rt.set_include(
            "tint",
            "fn tint() -> vec3<f32> {\n    return vec3<f32>(0.8, 0.1, 0.1);\n}\n",
        )
        .unwrap();
        let mut graph = MaterialGraph::new(MaterialDomain::Surface);
        custom(&mut graph);
        rt.add_material(Material::new("hot", graph)).unwrap();
        rt.add_instance(r.scene_mut(), MaterialInstance::new("hot.a", "hot"))
            .unwrap()
    };
    cube(&mut r, id);
    let red = settle(&mut r, &runtime);
    assert!(close(red, [srgb(0.8), srgb(0.1), srgb(0.1)], 3), "{red:?}");

    // A WGSL change recompiles and swaps at the next frame boundary.
    let include =
        std::env::temp_dir().join(format!("euc_materials_tint_{}.wgsl", std::process::id()));
    std::fs::write(
        &include,
        "fn tint() -> vec3<f32> {\n    return vec3<f32>(0.1, 0.1, 0.8);\n}\n",
    )
    .unwrap();
    runtime
        .lock()
        .unwrap()
        .watch_include_file("tint", &include)
        .unwrap();
    let blue = settle(&mut r, &runtime);
    assert!(
        close(blue, [srgb(0.1), srgb(0.1), srgb(0.8)], 3),
        "{blue:?}"
    );
    assert_eq!(runtime.lock().unwrap().counters().swaps, 2);

    // A WGSL error in the watched file: the last good pipeline keeps drawing and the error
    // names the include and line.
    std::fs::write(
        &include,
        "fn tint() -> vec3<f32> {\n    return vec3<f32>(0.1, 0.7);\n}\n",
    )
    .unwrap();
    bump_mtime(&include);
    frame(&mut r); // polls the file
    let kept = settle(&mut r, &runtime);
    assert_eq!(kept, blue);
    {
        let rt = runtime.lock().unwrap();
        let diagnostics = rt.diagnostics("hot");
        assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
        let error = &diagnostics[0];
        assert_eq!(error.include.as_deref(), Some("tint"), "{error}");
        assert_eq!(error.line, Some(2), "{error}");
        assert!(rt.counters().compile_errors >= 1);
    }
    let _ = std::fs::remove_file(&include);

    // A graph error: reported by node and pin, and the last good material stays.
    let mut broken = MaterialGraph::new(MaterialDomain::Surface);
    let multiply = broken.add(NodeOp::Multiply);
    let one = broken.add(NodeOp::Constant { value: vec![1.0] });
    broken.connect(one, "out", multiply, "a");
    broken.connect_output(multiply, "out", "roughness");
    let err = runtime
        .lock()
        .unwrap()
        .update_material(Material::new("hot", broken))
        .unwrap_err();
    let MaterialError::InvalidGraph { diagnostics } = &err else {
        panic!("{err}");
    };
    assert_eq!(diagnostics[0].node, Some(multiply), "{err}");
    assert_eq!(diagnostics[0].pin.as_deref(), Some("b"), "{err}");
    assert_eq!(centre(&mut r), blue);

    // A graph change swaps too.
    runtime
        .lock()
        .unwrap()
        .update_material(Material::new("hot", colour_graph([0.1, 0.8, 0.1])))
        .unwrap();
    let green = settle(&mut r, &runtime);
    assert!(
        close(green, [srgb(0.1), srgb(0.8), srgb(0.1)], 3),
        "{green:?}"
    );

    // Hot reload off refuses changes.
    let mut rt = runtime.lock().unwrap();
    assert!(rt.apply_setting("mat.hot_reload", &SettingValue::Bool(false)));
    assert_eq!(
        rt.update_material(Material::new("hot", colour_graph([1.0; 3]))),
        Err(MaterialError::HotReloadOff)
    );
}

fn bump_mtime(path: &std::path::Path) {
    let later = std::time::SystemTime::now() + Duration::from_secs(5);
    std::fs::File::options()
        .write(true)
        .open(path)
        .and_then(|f| f.set_modified(later))
        .unwrap();
}

#[test]
fn reverting_a_graph_hits_the_pso_cache() {
    let Some((mut r, runtime)) = setup(settings()) else {
        return;
    };
    let id = {
        let mut rt = runtime.lock().unwrap();
        rt.add_material(Material::new("flip", colour_graph([0.5, 0.5, 0.5])))
            .unwrap();
        rt.add_instance(r.scene_mut(), MaterialInstance::new("flip.a", "flip"))
            .unwrap()
    };
    cube(&mut r, id);
    settle(&mut r, &runtime);
    let rhi_before = r.device().pipeline_cache().stats();
    {
        let mut rt = runtime.lock().unwrap();
        assert_eq!((rt.counters().pso_hits, rt.counters().pso_misses), (0, 4));
        rt.update_material(Material::new("flip", colour_graph([0.9, 0.5, 0.5])))
            .unwrap();
        rt.update_material(Material::new("flip", colour_graph([0.5, 0.5, 0.5])))
            .unwrap();
        // The first edit compiled four pipelines, one per draw bin; going back found the
        // first four.
        assert_eq!((rt.counters().pso_hits, rt.counters().pso_misses), (4, 8));
    }
    let rhi_after = r.device().pipeline_cache().stats();
    assert_eq!(rhi_after.misses - rhi_before.misses, 4);
}

#[test]
fn the_cooked_pso_manifest_round_trips_and_prewarms_a_new_device() {
    let Some((mut r, runtime)) = setup(settings()) else {
        return;
    };
    let dir = std::env::temp_dir().join(format!("euc_materials_pso_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let manifest = {
        let mut rt = runtime.lock().unwrap();
        rt.add_material(standard_material(MaterialDomain::Surface))
            .unwrap();
        rt.add_material(standard_material(MaterialDomain::Masked))
            .unwrap();
        // Translucent has its forward pipelines in all four winding bins.
        rt.add_material(standard_material(MaterialDomain::Translucent))
            .unwrap();
        let instance = MaterialInstance::new("two", STANDARD_OPAQUE);
        let instance = MaterialInstance {
            two_sided: Some(true),
            ..instance
        };
        rt.add_instance(r.scene_mut(), instance).unwrap();
        rt.cook(&dir).unwrap()
    };
    // Opaque: one-sided and two-sided; masked: one-sided and its shadow depth pipeline. The
    // G-buffer pipelines come in all four winding bins (both vertex paths, mirrored or not); the
    // shadow pipeline in both vertex paths, as it culls nothing. It is the masked module's,
    // not another permutation. Translucent adds its four forward pipelines.
    let labels: Vec<&str> = manifest.records.iter().map(|r| r.label.as_str()).collect();
    assert_eq!(manifest.records.len(), 18, "{labels:?}");
    assert_eq!(
        labels.iter().filter(|l| l.contains(".shadow.")).count(),
        2,
        "{labels:?}"
    );
    let shadow = manifest
        .records
        .iter()
        .find(|r| r.label.contains(".shadow."))
        .unwrap();
    let gbuffer = manifest
        .records
        .iter()
        .find(|r| r.label == "materials.standard.masked.gbuffer.static")
        .unwrap();
    assert_eq!(shadow.shaders(), gbuffer.shaders(), "same module");
    let text = std::fs::read_to_string(dir.join(PSO_MANIFEST_FILE)).unwrap();
    let back = PsoManifest::from_ron(&text).unwrap();
    assert_eq!(back.records.len(), manifest.records.len());
    for (a, b) in manifest.records.iter().zip(&back.records) {
        assert_eq!(a.id().unwrap(), b.id().unwrap());
    }

    // Install-time warm-up on a fresh device, then the runtime finds every pipeline there.
    let device = Device::headless_for_test().unwrap();
    let prewarmer = PsoPrewarmer::from_payload(&device, &dir).unwrap();
    let (ready, errors) = prewarmer.prewarm_all(&back);
    assert_eq!((ready, errors), (18, Vec::new()));
    let mut renderer = Renderer::new(&device, RendererDesc::default()).unwrap();
    let mut runtime = MaterialRuntime::new(&device, settings()).unwrap();
    runtime
        .add_material(standard_material(MaterialDomain::Surface))
        .unwrap();
    let warmed = device.pipeline_cache().stats();
    runtime
        .add_instance(
            renderer.scene_mut(),
            MaterialInstance::new("one", STANDARD_OPAQUE),
        )
        .unwrap();
    let after = device.pipeline_cache().stats();
    assert_eq!(after.misses, warmed.misses, "no new compile");
    assert_eq!(after.hits - warmed.hits, 4);
    assert_eq!(
        runtime.status("one"),
        Some(euc_materials::InstanceStatus::Ready)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn debug_bins_colour_the_gbuffer_by_material_bin() {
    let Some((mut r, runtime)) = setup(settings()) else {
        return;
    };
    r.set_debug_view(DebugView::Albedo);
    let id = {
        let mut rt = runtime.lock().unwrap();
        rt.add_material(Material::new("grey", colour_graph([0.5, 0.5, 0.5])))
            .unwrap();
        rt.add_instance(r.scene_mut(), MaterialInstance::new("grey.a", "grey"))
            .unwrap()
    };
    cube(&mut r, id);
    let grey = settle(&mut r, &runtime);
    let used =
        r.apply_settings(&|key| (key == "r.mat.debug_bins").then_some(SettingValue::Bool(true)));
    assert_eq!(used, vec!["r.mat.debug_bins".to_string()]);
    // Applying settings also reads r.debug_view; show albedo again.
    r.set_debug_view(DebugView::Albedo);
    let binned = centre(&mut r);
    assert_ne!(binned, grey);
}

#[test]
fn instance_chains_inherit_and_are_limited() {
    let Some((mut r, runtime)) = setup(settings()) else {
        return;
    };
    let mut rt = runtime.lock().unwrap();
    rt.add_material(standard_material(MaterialDomain::Surface))
        .unwrap();
    let mut parent = STANDARD_OPAQUE.to_string();
    for depth in 0..4 {
        let name = format!("level{depth}");
        let mut instance = MaterialInstance::new(&name, &parent);
        if depth == 0 {
            instance = instance.with(
                BASE_COLOR_MAP,
                ParameterValue::Texture(TextureRef::Named("missing".into())),
            );
        }
        rt.define_instance(instance).unwrap();
        parent = name;
    }
    assert!(matches!(
        rt.define_instance(MaterialInstance::new("level4", &parent)),
        Err(MaterialError::ChainTooDeep(_))
    ));
    let id = rt
        .add_instance(r.scene_mut(), MaterialInstance::new("leaf", "level2"))
        .unwrap();
    assert_eq!(rt.material_id("leaf"), Some(id));
    assert!(
        rt.warnings("leaf")[0].contains("missing"),
        "{:?}",
        rt.warnings("leaf")
    );
    assert!(matches!(
        rt.add_instance(
            r.scene_mut(),
            MaterialInstance::new("bad", STANDARD_OPAQUE).with("nope", ParameterValue::Float(1.0))
        ),
        Err(MaterialError::UnknownParameter(_))
    ));
    assert!(matches!(
        rt.set_parameter("leaf", BASE_COLOR_FACTOR, ParameterValue::Float(f32::NAN)),
        Err(MaterialError::ParameterType { .. } | MaterialError::ParameterNotFinite(_))
    ));
}

#[test]
fn the_material_pass_is_timed_where_the_adapter_writes_timestamps() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut r = Renderer::new(&device, RendererDesc::default()).unwrap();
    let runtime = MaterialRuntime::new(&device, settings()).unwrap().shared();
    r.add_feature(Box::new(
        MaterialFeature::new(runtime.clone()).with_timestamps(true),
    ))
    .unwrap();
    let id = {
        let mut rt = runtime.lock().unwrap();
        rt.add_material(standard_material(MaterialDomain::Surface))
            .unwrap();
        rt.add_instance(
            r.scene_mut(),
            MaterialInstance::new("timed", STANDARD_OPAQUE),
        )
        .unwrap()
    };
    cube(&mut r, id);
    settle(&mut r, &runtime);
    // The pass ran last frame; this frame's prepare reads its timestamps.
    frame(&mut r);
    let counters = r.feature_counters(MaterialFeature::NAME);
    let gpu_us = counters
        .iter()
        .find(|(k, _)| *k == "gpu_us")
        .map(|(_, v)| *v);
    if device.caps().timestamps_in_encoders {
        let gpu_us = gpu_us.expect("timed");
        // A software rasteriser's time says nothing about a budget on real hardware.
        eprintln!("materials.gbuffer on {}: {gpu_us} us", device.info().name);
    } else {
        assert_eq!(gpu_us, None);
        eprintln!("no timestamps inside encoders on this adapter");
    }
}

#[test]
fn a_material_that_never_compiled_waits_for_a_fix_without_recompiling() {
    let Some((mut r, runtime)) = setup(settings()) else {
        return;
    };
    r.set_debug_view(DebugView::Albedo);
    let id = {
        let mut rt = runtime.lock().unwrap();
        rt.set_include("tint", "fn tint() -> vec3<f32> { return 1.0; }\n")
            .unwrap();
        let mut graph = MaterialGraph::new(MaterialDomain::Surface);
        let call = graph.add(NodeOp::Custom {
            include: "tint".into(),
            function: "tint".into(),
            inputs: vec![],
            output: ValueType::Vec3,
        });
        graph.connect_output(call, "out", "base_color");
        rt.add_material(Material::new("broken", graph)).unwrap();
        rt.add_instance(r.scene_mut(), MaterialInstance::new("broken.a", "broken"))
            .unwrap()
    };
    cube(&mut r, id);
    settle(&mut r, &runtime);
    frame(&mut r);
    let fallback = centre(&mut r);
    {
        let rt = runtime.lock().unwrap();
        assert!(matches!(
            rt.status("broken.a"),
            Some(euc_materials::InstanceStatus::Failed(d)) if d[0].include.as_deref() == Some("tint")
        ));
        assert_eq!(rt.counters().compile_errors, 1);
        assert_eq!(rt.counters().modules, 0);
    }
    // The default material drew it all along.
    assert!(
        close(fallback, [srgb(0.8), srgb(0.8), srgb(0.8)], 3),
        "{fallback:?}"
    );
    runtime
        .lock()
        .unwrap()
        .set_include(
            "tint",
            "fn tint() -> vec3<f32> { return vec3<f32>(0.1, 0.1, 0.8); }\n",
        )
        .unwrap();
    let fixed = settle(&mut r, &runtime);
    assert!(
        close(fixed, [srgb(0.1), srgb(0.1), srgb(0.8)], 3),
        "{fixed:?}"
    );
    assert!(runtime.lock().unwrap().diagnostics("broken").is_empty());
}

#[test]
fn every_node_kind_compiles_in_the_resolve_variant() {
    let Some((mut r, runtime)) = setup(MaterialSettings {
        uber_fallback: false,
        ..settings()
    }) else {
        return;
    };
    let mut g = MaterialGraph::new(MaterialDomain::Surface);
    g.parameters = vec![
        ParameterDecl::texture(
            "albedo",
            TextureRef::Builtin(euc_materials::BuiltinTexture::White),
        ),
        ParameterDecl::float("blend", 0.25),
    ];
    g.static_switches = vec![StaticSwitchDecl {
        name: "detail".into(),
        default: false,
    }];
    let k = |g: &mut MaterialGraph, v: &[f32]| g.add(NodeOp::Constant { value: v.to_vec() });
    let bin = |g: &mut MaterialGraph, op: NodeOp, a, b| {
        let n = g.add(op);
        g.connect(a, "out", n, "a");
        g.connect(b, "out", n, "b");
        n
    };
    let un = |g: &mut MaterialGraph, op: NodeOp, x| {
        let n = g.add(op);
        g.connect(x, "out", n, "x");
        n
    };
    // The sample's uv: a chain through every math node, from TexCoord and WorldPosition.
    let uv = g.add(NodeOp::TexCoord);
    let world = g.add(NodeOp::WorldPosition);
    let xz = un(&mut g, NodeOp::Swizzle { mask: "xz".into() }, world);
    let blend = g.add(NodeOp::Parameter {
        name: "blend".into(),
    });
    let lerp = g.add(NodeOp::Lerp);
    g.connect(uv, "out", lerp, "a");
    g.connect(xz, "out", lerp, "b");
    g.connect(blend, "out", lerp, "t");
    let two = k(&mut g, &[2.0]);
    let power = bin(&mut g, NodeOp::Power, lerp, two);
    let abs = un(&mut g, NodeOp::Abs, power);
    let three = k(&mut g, &[3.0]);
    let divide = bin(&mut g, NodeOp::Divide, abs, three);
    let low = k(&mut g, &[0.01]);
    let max = bin(&mut g, NodeOp::Max, divide, low);
    let high = k(&mut g, &[50.0]);
    let min = bin(&mut g, NodeOp::Min, max, high);
    let clamp = un(&mut g, NodeOp::Clamp, min);
    let saturate = un(&mut g, NodeOp::Saturate, clamp);
    let one_minus = un(&mut g, NodeOp::OneMinus, saturate);
    let smooth = un(&mut g, NodeOp::SmoothStep, one_minus);
    let sqrt = un(&mut g, NodeOp::Sqrt, smooth);
    let cos = un(&mut g, NodeOp::Cos, sqrt);
    let sin = un(&mut g, NodeOp::Sin, cos);
    let axis = k(&mut g, &[0.6, 0.8]);
    let dot = bin(&mut g, NodeOp::Dot, sin, axis);
    let length = un(&mut g, NodeOp::Length, sin);
    let normalize = un(&mut g, NodeOp::Normalize, sin);
    let nx = un(&mut g, NodeOp::Swizzle { mask: "x".into() }, normalize);
    let combine = g.add(NodeOp::Combine);
    let summed = bin(&mut g, NodeOp::Add, dot, nx);
    g.connect(summed, "out", combine, "x");
    g.connect(length, "out", combine, "y");
    let subtract = bin(&mut g, NodeOp::Subtract, combine, uv);
    let floor = un(&mut g, NodeOp::Floor, subtract);
    let fract = un(&mut g, NodeOp::Fract, subtract);
    let edge = k(&mut g, &[0.5]);
    let step = g.add(NodeOp::Step);
    g.connect(edge, "out", step, "edge");
    g.connect(fract, "out", step, "x");
    let stepped = bin(&mut g, NodeOp::Multiply, step, floor);
    let coords = bin(&mut g, NodeOp::Add, fract, stepped);
    let albedo = g.add(NodeOp::Parameter {
        name: "albedo".into(),
    });
    let sample = g.add(NodeOp::TextureSample);
    g.connect(albedo, "out", sample, "texture");
    g.connect(coords, "out", sample, "uv");
    let fresnel = g.add(NodeOp::Fresnel);
    let rim = bin(&mut g, NodeOp::Multiply, fresnel, edge);
    let with_rim = g.add(NodeOp::Add);
    g.connect(sample, "rgba", with_rim, "a");
    g.connect(rim, "out", with_rim, "b");
    let switch = g.add(NodeOp::StaticSwitch {
        name: "detail".into(),
    });
    g.connect(with_rim, "out", switch, "on");
    g.connect(sample, "rgba", switch, "off");
    g.connect_output(switch, "out", "base_color");
    let normal = g.add(NodeOp::NormalMapUnpack { two_channel: true });
    g.connect(sample, "rgb", normal, "texel");
    g.connect_output(normal, "out", "normal");
    assert_eq!(g.validate(&BTreeMap::new()), Vec::new());

    let mut rt = runtime.lock().unwrap();
    rt.set_resolve(true);
    rt.add_material(Material::new("every_node_resolve", g))
        .unwrap();
    for (name, on) in [("plain", false), ("detailed", true)] {
        rt.add_instance(
            r.scene_mut(),
            MaterialInstance::new(name, "every_node_resolve").with_switch("detail", on),
        )
        .unwrap();
    }
    rt.wait_idle(WAIT);
    for name in ["plain", "detailed"] {
        // naga accepted every derivative rule.
        assert_eq!(
            rt.resolve_status(name),
            Some(euc_materials::InstanceStatus::Ready),
            "{name}: {:?}",
            rt.resolve_diagnostics("every_node_resolve")
        );
    }
    let wgsl = rt
        .resolve_wgsl(
            "every_node_resolve",
            &BTreeMap::from([("detail".to_string(), true)]),
        )
        .unwrap();
    assert!(wgsl.contains("textureSampleGrad"));
    drop(rt);
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

/// RHI-25: the device's pipelines and the runtime's held pipelines after `settle`.
fn pipeline_counts(r: &Renderer, runtime: &SharedRuntime) -> (u32, u32) {
    (
        r.device().memory_report().pipelines,
        runtime.lock().unwrap().counters().pso_live,
    )
}

/// RHI-25: 100 hot reloads of a WGSL include each swap in a new pipeline; the superseded ones
/// are released, so the device's pipeline count stays flat, nothing logs an error, and the
/// last edit draws.
#[test]
fn hot_reload_releases_superseded_pipelines() {
    let Some((mut r, runtime)) = setup(settings()) else {
        return;
    };
    r.set_debug_view(DebugView::Albedo);
    let tint = |blue: u32| {
        format!(
            "fn tint() -> vec3<f32> {{\n    return vec3<f32>(0.1, 0.1, {:.3});\n}}\n",
            0.3 + blue as f32 * 0.005
        )
    };
    let id = {
        let mut rt = runtime.lock().unwrap();
        rt.set_include("tint", tint(0)).unwrap();
        let mut graph = MaterialGraph::new(MaterialDomain::Surface);
        let call = graph.add(NodeOp::Custom {
            include: "tint".into(),
            function: "tint".into(),
            inputs: vec![],
            output: ValueType::Vec3,
        });
        graph.connect_output(call, "out", "base_color");
        rt.add_material(Material::new("hot", graph)).unwrap();
        rt.add_instance(r.scene_mut(), MaterialInstance::new("hot.a", "hot"))
            .unwrap()
    };
    cube(&mut r, id);
    settle(&mut r, &runtime);
    let mut warm = None;
    for edit in 1..=100u32 {
        runtime
            .lock()
            .unwrap()
            .set_include("tint", tint(edit))
            .unwrap();
        settle(&mut r, &runtime);
        frame(&mut r);
        if edit == 10 {
            warm = Some(pipeline_counts(&r, &runtime));
        }
    }
    assert_eq!(Some(pipeline_counts(&r, &runtime)), warm);
    let counters = runtime.lock().unwrap().counters();
    assert_eq!(counters.swaps, 101);
    assert!(counters.pso_released >= 100, "{counters:?}");
    let drawn = centre(&mut r);
    assert!(
        close(drawn, [srgb(0.1), srgb(0.1), srgb(0.8)], 3),
        "{drawn:?}"
    );
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}

/// RHI-25: material changes (a new graph each time, then the material's instance moved to
/// another material and back) release what they supersede; the device's pipeline count
/// returns to where it was.
#[test]
fn material_changes_release_superseded_pipelines() {
    let Some((mut r, runtime)) = setup(settings()) else {
        return;
    };
    r.set_debug_view(DebugView::Albedo);
    let id = {
        let mut rt = runtime.lock().unwrap();
        rt.add_material(Material::new("paint", colour_graph([0.8, 0.1, 0.1])))
            .unwrap();
        rt.add_instance(r.scene_mut(), MaterialInstance::new("paint.a", "paint"))
            .unwrap()
    };
    cube(&mut r, id);
    settle(&mut r, &runtime);
    frame(&mut r);
    let start = pipeline_counts(&r, &runtime);
    for step in 1..=30u32 {
        let green = step as f32 / 40.0;
        runtime
            .lock()
            .unwrap()
            .update_material(Material::new("paint", colour_graph([0.1, green, 0.8])))
            .unwrap();
        settle(&mut r, &runtime);
        frame(&mut r);
        assert_eq!(pipeline_counts(&r, &runtime), start, "after change {step}");
    }
    let drawn = centre(&mut r);
    assert!(
        close(drawn, [srgb(0.1), srgb(0.75), srgb(0.8)], 3),
        "{drawn:?}"
    );
    // Back to an earlier graph: its pipelines were freed, so it compiles again and the count
    // is unchanged.
    runtime
        .lock()
        .unwrap()
        .update_material(Material::new("paint", colour_graph([0.8, 0.1, 0.1])))
        .unwrap();
    settle(&mut r, &runtime);
    frame(&mut r);
    assert_eq!(pipeline_counts(&r, &runtime), start);
    let counters = runtime.lock().unwrap().counters();
    assert!(counters.pso_released >= 31, "{counters:?}");
    assert_eq!(r.device().take_validation_errors(), Vec::new());
}
