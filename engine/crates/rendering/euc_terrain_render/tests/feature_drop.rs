//! REND-55: a renderer with the shipped 3D features (the set `bench_frame_features` builds:
//! materials, lighting with the sun's shadows, the sky and fog, particles, post, terrain and
//! its ground cover), built, drawn and dropped three times on one device, returns the device's
//! labelled bytes and its counts of textures, buffers, views, samplers and bind groups to where
//! they were. GPU tests return early when there is no adapter.

use euc_ecs::{World, WorldDesc};
use euc_env_render::EnvironmentFeature;
use euc_lighting::{LightDesc, LightingFeature, SkyLight};
use euc_materials::{MaterialFeature, MaterialRuntime, MaterialSettings};
use euc_math::{DVec3, OctNormal16, Vec3, WorldPos};
use euc_post::PostFeature;
use euc_renderer::{FrameInput, Renderer, RendererDesc, View, ViewId};
use euc_rhi::{Device, RhiMemoryReport};
use euc_terrain::{
    DensityCurve, FoliageTier, FoliageType, GroundCoverRules, HeightfieldTile, ScatterRule,
    ShadowMode, Terrain, TerrainLayerId, TileParts,
};
use euc_terrain_render::{
    GroundCoverFeature, GroundCoverShape, GroundCoverTypeDraw, LodConfig, TerrainDebugView,
    TerrainFeature, TerrainRenderConfig,
};
use euc_vfx::{SpawnVfx, VfxFeature, VfxSeed, VfxSystem};
use euc_world::{CellId, GridDesc};

/// What the device holds once the GPU is done and destroys have run.
#[derive(Debug, PartialEq, Eq)]
struct Held {
    bytes: u64,
    textures: u32,
    buffers: u32,
    views: u32,
    samplers: u32,
    bind_groups: u32,
}

/// The label prefixes of the feature crates' own resources, to name what leaked.
const PREFIXES: [&str; 12] = [
    "lighting.",
    "shadows.",
    "gi.",
    "env.",
    "post.",
    "vfx.",
    "material.",
    "materials.",
    "terrain",
    "ground_cover.",
    "foliage",
    "renderer.",
];

fn held(device: &Device) -> Held {
    device.wait_idle().expect("idle");
    device.collect_garbage();
    let RhiMemoryReport {
        textures,
        buffers,
        views,
        samplers,
        bind_groups,
        ..
    } = device.memory_report();
    Held {
        bytes: device.labelled_bytes(""),
        textures,
        buffers,
        views,
        samplers,
        bind_groups,
    }
}

fn by_prefix(device: &Device) -> Vec<(&'static str, u64)> {
    PREFIXES
        .iter()
        .map(|p| (*p, device.labelled_bytes(p)))
        .filter(|(_, b)| *b > 0)
        .collect()
}

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn grid() -> GridDesc {
    GridDesc::new(128.0, 3, 4, 64.0).unwrap()
}

/// Cell (cx, cz) of gentle hills, all of it layer 0.
fn tile(cx: u32, cz: u32) -> HeightfieldTile {
    let (x0, z0) = (
        f64::from(cx) * 128.0 - 1024.0,
        f64::from(cz) * 128.0 - 1024.0,
    );
    let (scale_log2, offset_steps) = (-5i8, -64 * 32);
    let mut heights = Vec::with_capacity(129 * 129);
    for j in 0..129 {
        for i in 0..129 {
            let (x, z) = (x0 + f64::from(i), z0 + f64::from(j));
            let h = 1.5 * ((x * 0.05).sin() + (z * 0.04).cos());
            heights.push((h * 32.0 - f64::from(offset_steps)).round() as u16);
        }
    }
    HeightfieldTile::new(TileParts {
        cell: CellId::new(0, cx, cz, 0).unwrap(),
        resolution: 129,
        spacing_m: 1.0,
        height_scale_log2: scale_log2,
        height_offset_steps: offset_steps,
        heights,
        normals: vec![OctNormal16::encode(Vec3::Y); 129 * 129],
        weights: vec![[255, 0, 0, 0]; 2 * 129 * 129],
        layer_ids: vec![TerrainLayerId(0), TerrainLayerId(1)],
        holes: vec![0; 128 * 128 / 8],
        quad_material: vec![0; 128 * 128],
    })
    .unwrap()
}

fn terrain() -> Terrain {
    let mut terrain = Terrain::new(grid());
    for (cx, cz) in [(7, 7), (8, 7), (7, 8), (8, 8)] {
        terrain.insert_tile(tile(cx, cz)).unwrap();
    }
    terrain
}

fn grass() -> GroundCoverTypeDraw {
    GroundCoverTypeDraw {
        height_m: 0.4,
        width_m: 0.05,
        scale_range: (1.0, 1.0),
        base_colour: [0.1, 0.4, 0.05],
        tip_colour: [0.3, 0.7, 0.1],
        stiffness_m_s: 4.0,
        cull_distance_m: 0.0,
        shadows: ShadowMode::All,
        shape: GroundCoverShape::Tuft,
        interaction: 1.0,
    }
}

/// Builds the shipped 3D features on `device`, draws a few frames, and drops it all.
fn round(device: &Device) {
    let mut r = Renderer::new(device, RendererDesc::default()).expect("renderer");
    let runtime = MaterialRuntime::new(device, MaterialSettings::default())
        .expect("materials")
        .shared();
    r.add_feature(Box::new(MaterialFeature::new(runtime.clone())))
        .expect("materials");
    let lighting = LightingFeature::new();
    let light = lighting.handle();
    light.set_light(
        1,
        LightDesc::directional(Vec3::new(-0.4, -0.8, 0.3).normalize_or_zero(), 80_000.0),
    );
    light.set_sky(SkyLight {
        intensity_scale: 1.0,
        upper_hemisphere_color: [0.4, 0.5, 0.7],
        lower_hemisphere_color: [0.2, 0.2, 0.15],
    });
    let environment = EnvironmentFeature::new().with_lighting(light.clone());
    r.add_feature(Box::new(lighting)).expect("lighting");
    r.add_feature(Box::new(environment)).expect("environment");
    r.add_feature(Box::new(TerrainFeature::new(
        runtime.clone(),
        TerrainRenderConfig {
            pool_slots: 32,
            lod: LodConfig::new(&[300.0, 600.0], 0.3).unwrap(),
            debug_view: TerrainDebugView::Off,
            layer_map_size: 64,
            ..TerrainRenderConfig::default()
        },
    )))
    .expect("terrain");
    let types = [FoliageType::new(0, "grass", FoliageTier::GroundCover, 0.25)];
    let mut rule = ScatterRule::new(0, 2.0, 1);
    rule.layer_weights = vec![(TerrainLayerId(0), DensityCurve::rising(0.1, 0.9).unwrap())];
    let rules = GroundCoverRules::new(42, &types, &[rule]).unwrap();
    let cover = GroundCoverFeature::new(runtime.clone(), grid(), rules, vec![Some(grass())])
        .expect("ground cover");
    r.add_feature(Box::new(cover)).expect("ground cover");
    let vfx_feature = VfxFeature::new(runtime.clone());
    let vfx = vfx_feature.vfx();
    r.add_feature(Box::new(vfx_feature)).expect("vfx");
    r.add_feature(Box::new(PostFeature::new())).expect("post");
    let system = vfx
        .load(
            &VfxSystem::from_ron(
                "(version: 1, name: \"fountain\", category: Ambient, bounds_m: 4.0, emitters: \
                 [(name: \"e\", max_particles: 512, modules: [SpawnRate(per_second: 400.0), \
                 Lifetime(min_s: 0.25, max_s: 0.25), ShapeSphere(radius_m: 0.3), \
                 InitSize(min_m: 0.1, max_m: 0.1), ColorOverLife(keys: [(0.0, (2.0, 1.0, 0.5, \
                 1.0))]), Sprite(blend: Alpha, soft_m: 0.0)])])",
            )
            .expect("effect"),
        )
        .expect("load");
    vfx.spawn(SpawnVfx::new(system, at(0.0, 1.5, 0.0), VfxSeed(1)))
        .expect("spawn");
    let mut world = World::new(WorldDesc::default());
    world.insert_resource(terrain());
    let view = View::perspective(ViewId(0), at(0.0, 4.0, -12.0), 1.0, 160, 96)
        .looking_at(at(0.0, 0.0, 0.0));
    for frame in 0..6 {
        r.extract(&world);
        r.render(&FrameInput {
            views: std::slice::from_ref(&view),
            time: frame as f32 / 60.0,
        })
        .expect("frame");
    }
    assert!(held(device).bytes > 0, "it made something");
    drop(r);
    drop(vfx);
    drop(light);
    drop(runtime);
}

#[test]
fn the_shipped_features_free_what_they_made_when_the_renderer_drops() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let before = held(&device);
    for n in 0..3 {
        round(&device);
        let after = held(&device);
        assert_eq!(after, before, "round {n}: left {:?}", by_prefix(&device));
    }
    assert_eq!(device.take_validation_errors(), Vec::new());
}
