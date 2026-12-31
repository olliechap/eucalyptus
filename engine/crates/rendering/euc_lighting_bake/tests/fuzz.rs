//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`): the bake steps'
//! inputs and outputs the cook cache stores. One test, so the counting allocator measures one
//! input at a time. `cargo test` runs a short smoke; the nightly `xtask fuzz` runs each target
//! for longer with a new seed.

use euc_lighting::{CaptureBox, CaptureDesc, CaptureEncoding};
use euc_lighting_bake::{
    generate_lightmap_uvs, static_capture, BakeMaterial, BakePoint, BakeScene, BakeSun,
    CaptureBakeSettings, LightmapInstance, LightmapMesh, LightmapReceivers, LightmapSettings,
    LightmapUvs, MeshSdfSettings, ProbeBakeSettings, StaticLight, StaticLightShape, StaticLighting,
    SunKeys, SurfaceCardSettings, UvSettings,
};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn room(face: u32) -> CaptureDesc {
    CaptureDesc::new(
        at(1.0, 2.0, 3.0),
        CaptureBox::axis_aligned(at(1.0, 2.0, 3.0), Vec3::new(2.0, 1.5, 3.0)),
    )
    .with_face_size(face)
    .with_blend(0.5)
}

/// A grid floor with lightmap UVs its author made: x and z over the side.
fn floor_with_uvs() -> LightmapMesh {
    let grid = LightmapMesh::grid([4.0, 4.0], 2);
    let uvs = grid
        .positions
        .iter()
        .map(|p| [p[0] / 4.0, p[2] / 4.0])
        .collect();
    grid.with_uvs(uvs)
}

fn probe_settings() -> Vec<Vec<u8>> {
    let mut seeded = ProbeBakeSettings::new(at(-1.0, 0.5, 1.0e5), 0.5, [3, 1, 2]).with_rays(16);
    seeded.seed = 9;
    [
        ProbeBakeSettings::new(WorldPos::ORIGIN, 1.0, [1, 1, 1]),
        seeded,
    ]
    .iter()
    .map(ProbeBakeSettings::encode)
    .collect()
}

fn receivers() -> Vec<Vec<u8>> {
    let one = LightmapReceivers {
        meshes: vec![floor_with_uvs()],
        instances: vec![LightmapInstance::at(0, [0.0, 0.0, 0.0])],
    };
    let mut two = one.clone();
    two.meshes.push(floor_with_uvs());
    two.instances
        .push(LightmapInstance::at(1, [5.0, 0.0, -2.0]));
    two.instances.push(LightmapInstance::at(0, [0.0, 3.0, 0.0]));
    [one, two].iter().map(LightmapReceivers::encode).collect()
}

fn lightmap_settings() -> Vec<Vec<u8>> {
    let mut small = LightmapSettings::new();
    small.texels_per_m = 16.0;
    small.max_size = 256;
    small.samples_per_texel = 4;
    small.seed = 3;
    [LightmapSettings::new(), small]
        .iter()
        .map(LightmapSettings::encode)
        .collect()
}

fn static_lighting() -> Vec<Vec<u8>> {
    let light = |shape, intensity, two_sided| StaticLight {
        position: at(1.0, 2.5, -3.0),
        rotation: Quat::IDENTITY,
        color: [1.0, 0.9, 0.8],
        intensity,
        shape,
        two_sided,
    };
    let full = StaticLighting::new(
        vec![
            light(StaticLightShape::Point, 800.0, false),
            light(
                StaticLightShape::Rect {
                    width: 1.0,
                    height: 0.5,
                },
                200.0,
                true,
            ),
            light(StaticLightShape::Disc { radius: 0.25 }, 50.0, false),
        ],
        vec![static_capture(&room(64)), static_capture(&room(128))],
    );
    [StaticLighting::default(), full]
        .iter()
        .map(|s| s.encode().unwrap())
        .collect()
}

fn sdf_settings() -> Vec<Vec<u8>> {
    let two_sided = MeshSdfSettings {
        two_sided: true,
        min_resolution: 1,
        max_resolution: 1,
        band_voxels: 1.0,
        ..MeshSdfSettings::default()
    };
    [MeshSdfSettings::default(), two_sided]
        .iter()
        .map(MeshSdfSettings::encode)
        .collect()
}

fn capture_settings() -> Vec<Vec<u8>> {
    let keys = SunKeys::new(&[[0.0, 1.0, 0.0], [0.6, 0.8, 0.0], [1.0, 1.0, 0.0]]).unwrap();
    [
        CaptureBakeSettings::new(room(8)),
        CaptureBakeSettings::new(room(16))
            .with_encoding(CaptureEncoding::Half)
            .with_samples(4),
        CaptureBakeSettings::new(room(8)).with_relight(SunKeys::none()),
        CaptureBakeSettings::new(room(32)).with_relight(keys),
    ]
    .iter()
    .map(CaptureBakeSettings::encode)
    .collect()
}

fn scenes() -> Vec<Vec<u8>> {
    let mut scene = BakeScene::new(at(10.0, 0.0, -10.0)).with_sky([0.5, 0.6, 0.7]);
    let grey = scene.material(BakeMaterial::diffuse([0.5; 3]));
    let lamp = scene.material(BakeMaterial::emissive([4.0, 3.0, 2.0]).solid());
    scene.cuboid([0.0; 3], [1.0, 2.0, 1.0], grey);
    scene.triangle([[0.0, 3.0, 0.0], [1.0, 3.0, 0.0], [0.0, 3.0, 1.0]], lamp);
    scene.sun = Some(BakeSun {
        direction: [0.0, 1.0, 0.0],
        illuminance: [1000.0; 3],
    });
    scene.points.push(BakePoint {
        position: [0.5, 1.0, 0.5],
        intensity: [10.0, 20.0, 30.0],
    });
    [BakeScene::default(), scene]
        .iter()
        .map(BakeScene::encode)
        .collect()
}

fn card_settings() -> Vec<Vec<u8>> {
    let two_sided = SurfaceCardSettings {
        two_sided: true,
        min_resolution_log2: 0,
        max_resolution_log2: 0,
        coverage_samples: 1,
        ..SurfaceCardSettings::default()
    };
    [SurfaceCardSettings::default(), two_sided]
        .iter()
        .map(SurfaceCardSettings::encode)
        .collect()
}

fn meshes() -> Vec<Vec<u8>> {
    let tri = LightmapMesh::new(
        vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        vec![0, 2, 1],
    );
    [tri, LightmapMesh::grid([2.0, 3.0], 2), floor_with_uvs()]
        .iter()
        .map(LightmapMesh::encode)
        .collect()
}

fn uv_settings() -> Vec<Vec<u8>> {
    let mut tight = UvSettings::new(64.0);
    tight.padding = 0;
    tight.max_resolution = 16;
    [UvSettings::default(), tight]
        .iter()
        .map(UvSettings::encode)
        .collect()
}

fn uvs() -> Vec<Vec<u8>> {
    let empty = LightmapUvs {
        resolution: 0,
        charts: 0,
        remap: Vec::new(),
        indices: Vec::new(),
        uvs: Vec::new(),
    };
    let laid =
        generate_lightmap_uvs(&LightmapMesh::grid([2.0, 2.0], 2), &UvSettings::new(8.0)).unwrap();
    [empty, laid].iter().map(LightmapUvs::encode).collect()
}

#[test]
fn fuzz_decoders() {
    let probe_settings = probe_settings();
    let receivers = receivers();
    let lightmap_settings = lightmap_settings();
    let static_lighting = static_lighting();
    let sdf_settings = sdf_settings();
    let capture_settings = capture_settings();
    let scenes = scenes();
    let card_settings = card_settings();
    let meshes = meshes();
    let uv_settings = uv_settings();
    let uvs = uvs();
    for s in &probe_settings {
        ProbeBakeSettings::decode(s).unwrap();
    }
    for s in &receivers {
        LightmapReceivers::decode(s).unwrap();
    }
    for s in &lightmap_settings {
        LightmapSettings::decode(s).unwrap();
    }
    for s in &static_lighting {
        StaticLighting::decode(s).unwrap();
    }
    for s in &sdf_settings {
        MeshSdfSettings::decode(s).unwrap();
    }
    for s in &capture_settings {
        CaptureBakeSettings::decode(s).unwrap();
    }
    for s in &scenes {
        BakeScene::decode(s).unwrap();
    }
    for s in &card_settings {
        SurfaceCardSettings::decode(s).unwrap();
    }
    for s in &meshes {
        LightmapMesh::decode(s).unwrap();
    }
    for s in &uv_settings {
        UvSettings::decode(s).unwrap();
    }
    for s in &uvs {
        LightmapUvs::decode(s).unwrap();
    }

    Fuzzer::new(Some(PROBE))
        .target(Target::new(
            "light_bake_probe_settings",
            probe_settings,
            |bytes| {
                round_trip(bytes, ProbeBakeSettings::decode, ProbeBakeSettings::encode);
            },
        ))
        .target(Target::new("light_bake_receivers", receivers, |bytes| {
            round_trip(bytes, LightmapReceivers::decode, LightmapReceivers::encode);
            if let Ok(r) = LightmapReceivers::decode(bytes) {
                // What the bake does next with them.
                let mut scene = BakeScene::default();
                let grey = scene.material(BakeMaterial::diffuse([0.5; 3]));
                let _ = r.add_to_scene(&mut scene, &vec![grey; r.instances.len()]);
            }
        }))
        .target(Target::new(
            "light_bake_lightmap_settings",
            lightmap_settings,
            |bytes| {
                round_trip(bytes, LightmapSettings::decode, LightmapSettings::encode);
            },
        ))
        .target(Target::new(
            "light_bake_static_lighting",
            static_lighting,
            |bytes| {
                round_trip(bytes, StaticLighting::decode, |s| {
                    s.encode().expect("a decoded payload encodes")
                });
                if let Ok(s) = StaticLighting::decode(bytes) {
                    for l in &s.lights {
                        let _ = l.lumens();
                    }
                }
            },
        ))
        .target(Target::new(
            "light_bake_sdf_settings",
            sdf_settings,
            |bytes| {
                round_trip(bytes, MeshSdfSettings::decode, MeshSdfSettings::encode);
            },
        ))
        .target(Target::new(
            "light_bake_capture_settings",
            capture_settings,
            |bytes| {
                round_trip(
                    bytes,
                    CaptureBakeSettings::decode,
                    CaptureBakeSettings::encode,
                );
            },
        ))
        .target(Target::new("light_bake_scene", scenes, |bytes| {
            round_trip(bytes, BakeScene::decode, BakeScene::encode);
        }))
        .target(Target::new(
            "light_bake_card_settings",
            card_settings,
            |bytes| {
                round_trip(
                    bytes,
                    SurfaceCardSettings::decode,
                    SurfaceCardSettings::encode,
                );
            },
        ))
        .target(Target::new("light_bake_mesh", meshes, |bytes| {
            round_trip(bytes, LightmapMesh::decode, LightmapMesh::encode);
        }))
        .target(Target::new(
            "light_bake_uv_settings",
            uv_settings,
            |bytes| {
                round_trip(bytes, UvSettings::decode, UvSettings::encode);
            },
        ))
        .target(Target::new("light_bake_uvs", uvs, |bytes| {
            round_trip(bytes, LightmapUvs::decode, LightmapUvs::encode);
        }))
        .run_or_panic();
}
