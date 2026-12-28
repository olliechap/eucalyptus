//! GPU tests of ground cover (TERR-09) on whatever adapter is present (lavapipe in CI). They
//! return early without an adapter.
//!
//! The scatter is checked on numbers: every chunk the GPU scattered equals the CPU twin's,
//! bit for bit, and the determinism gate's scene (integer ground, a road, every kind of rule)
//! scatters to a fixed checksum, so a run on any adapter compares with every other (TERR-19).
//! `bench_ground_cover` (GPU time on hardware) is ignored. The draw is checked on the G-buffer's albedo: grass where it should be near,
//! none past the distance, and leaning with the wind. The material and shadows (TERR-21) are
//! checked on numbers too: a Foliage material's colour and alpha cut in the G-buffer, and the
//! shadow depth's covered texels, turned back into world points, against the CPU scatter's
//! tufts.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use euc_ecs::{World, WorldDesc};
use euc_materials::{
    standard_foliage_material, Material, MaterialDomain, MaterialFeature, MaterialGraph,
    MaterialInstance, MaterialRuntime, MaterialSettings, NodeOp, ParameterDecl, ParameterValue,
    SharedRuntime,
};
use euc_math::{DVec3, OctNormal16, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    BuildContext, FrameInput, InsertionPoint, MaterialId, PassKind, PrepareContext, RenderError,
    RenderFeature, RenderGraph, Renderer, RendererDesc, TextureRead, View, ViewId, GBUFFER_ALBEDO,
};
use euc_rhi::{
    Device, Format, Texture, TextureDesc, TextureDimension, TextureRegion, TextureUsage,
};
use euc_terrain::{
    scatter_ground_cover, DensityCurve, FoliageTier, FoliageType, GroundCoverChunk,
    GroundCoverRules, GroundCoverSpline, GroundCoverSplines, GroundCoverTile, HeightfieldTile,
    ScatterNoise, ScatterRule, ShadowMode, SplineKind, Terrain, TerrainLayerId, TileParts,
};
use euc_terrain_render::{
    GroundCoverFeature, GroundCoverHandle, GroundCoverMesh, GroundCoverShape, GroundCoverTypeDraw,
    GroundCoverWind, GroundWindVolume, InteractionField, InteractionStamp, LodConfig,
    TerrainDebugView, TerrainFeature, TerrainRenderConfig, GROUND_COVER_DENSITY,
    GROUND_COVER_DISTANCE, GROUND_COVER_PASS, GROUND_COVER_SHADOW_DISTANCE, INTERACTION_DECAY,
    MAX_SCATTERS_PER_FRAME, SCATTER_PASS,
};
use euc_world::{CellId, GridDesc};

const SIZE: u32 = 128;

/// Copies `gbuffer.albedo` out after the opaque passes.
struct Grab(Arc<Mutex<Option<Texture>>>);

impl RenderFeature for Grab {
    fn name(&self) -> &'static str {
        "test.grab"
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        *self.0.lock().unwrap() = Some(ctx.device.create_texture(&TextureDesc::d2(
            "test.grab",
            SIZE,
            SIZE,
            Format::Rgba8UnormSrgb,
            TextureUsage::COPY_SRC | TextureUsage::COPY_DST | TextureUsage::SAMPLED,
        ))?);
        Ok(())
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        let Some(target) = *self.0.lock().unwrap() else {
            return;
        };
        graph.add_pass(
            "test.grab",
            InsertionPoint::PostOpaque,
            PassKind::Copy,
            move |pass| {
                let source = pass
                    .texture(GBUFFER_ALBEDO)
                    .map(|t| pass.read_texture(t, TextureRead::Copy));
                pass.side_effect();
                Box::new(move |ctx| {
                    if let Some(src) = source.and_then(|t| ctx.texture(t)) {
                        let region = TextureRegion::full(SIZE, SIZE);
                        ctx.encoder.copy_texture(src, &region, target, &region);
                    }
                })
            },
        );
    }
}

fn grid() -> GridDesc {
    GridDesc::new(128.0, 3, 4, 64.0).unwrap()
}

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// The tile of cell (cx, cz): heights from `height(x, z)` in world metres, layer 0's weight
/// from `paint(x, z)` (layer 1 has the rest), holes where `hole(x, z)`.
fn tile(
    cx: u32,
    cz: u32,
    height: &dyn Fn(f64, f64) -> f64,
    paint: &dyn Fn(f64, f64) -> f64,
    hole: &dyn Fn(f64, f64) -> bool,
) -> HeightfieldTile {
    let (x0, z0) = (
        f64::from(cx) * 128.0 - 1024.0,
        f64::from(cz) * 128.0 - 1024.0,
    );
    let (scale_log2, offset_steps) = (-5i8, -64 * 32);
    let mut heights = Vec::with_capacity(129 * 129);
    let mut weights = vec![[0u8; 4]; 2 * 129 * 129];
    for j in 0..129 {
        for i in 0..129 {
            let (x, z) = (x0 + f64::from(i), z0 + f64::from(j));
            heights.push((height(x, z) * 32.0 - f64::from(offset_steps)).round() as u16);
            let w = (paint(x, z).clamp(0.0, 1.0) * 255.0).round() as u8;
            weights[(j * 129 + i) as usize] = [w, 255 - w, 0, 0];
        }
    }
    let mut holes = vec![0u8; 128 * 128 / 8];
    for qz in 0..128usize {
        for qx in 0..128usize {
            if hole(x0 + qx as f64 + 0.5, z0 + qz as f64 + 0.5) {
                holes[(qz * 128 + qx) / 8] |= 1 << ((qz * 128 + qx) % 8);
            }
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
        weights,
        layer_ids: vec![TerrainLayerId(0), TerrainLayerId(1)],
        holes,
        quad_material: vec![0; 128 * 128],
    })
    .unwrap()
}

fn hills(x: f64, z: f64) -> f64 {
    9.0 * ((x * 0.023).sin() + (z * 0.019).cos()) + 2.5 * (x * 0.11 + z * 0.07).sin()
}

fn types() -> Vec<FoliageType> {
    vec![
        FoliageType {
            scale_range: (0.8, 1.2),
            ..FoliageType::new(0, "grass", FoliageTier::GroundCover, 0.25)
        },
        FoliageType::new(1, "flowers", FoliageTier::GroundCover, 0.25),
        FoliageType::new(2, "tree", FoliageTier::Persistent, 4.0),
    ]
}

/// Grass on layer 0, off steep and high ground; patches of flowers by noise; trees left to the
/// cook.
fn mixed_rules() -> Vec<ScatterRule> {
    let mut grass = ScatterRule::new(0, 2.5, 1);
    grass.layer_weights = vec![(TerrainLayerId(0), DensityCurve::rising(0.1, 0.9).unwrap())];
    grass.slope_deg = DensityCurve::falling(15.0, 30.0).unwrap();
    grass.altitude_m = DensityCurve::falling(8.0, 14.0).unwrap();
    let mut flowers = ScatterRule::new(1, 1.0, 2);
    flowers.noise = Some(ScatterNoise {
        seed: 5,
        scale_m: 13.0,
        curve: DensityCurve::rising(0.0, 0.4).unwrap(),
    });
    vec![grass, flowers, ScatterRule::new(2, 0.05, 3)]
}

fn green_draw(height_m: f32) -> GroundCoverTypeDraw {
    GroundCoverTypeDraw {
        height_m,
        width_m: height_m * 0.12,
        scale_range: (1.0, 1.0),
        base_colour: [0.0, 0.6, 0.0],
        tip_colour: [0.0, 0.9, 0.0],
        stiffness_m_s: 4.0,
        cull_distance_m: 0.0,
        shadows: ShadowMode::All,
        shape: GroundCoverShape::Tuft,
        interaction: 1.0,
    }
}

struct Rig {
    r: Renderer,
    world: World,
    handle: GroundCoverHandle,
    grab: Arc<Mutex<Option<Texture>>>,
    runtime: SharedRuntime,
}

impl Rig {
    /// A renderer with ground cover over `terrain` (and the terrain drawn, when `draw_ground`).
    fn new(
        terrain: Terrain,
        rules: &[ScatterRule],
        draw: Vec<Option<GroundCoverTypeDraw>>,
        settings: &[(&str, f64)],
        draw_ground: bool,
    ) -> Option<Rig> {
        Rig::with_meshes(terrain, rules, draw, Vec::new(), settings, draw_ground)
    }

    /// [`Rig::new`] with the feature's meshes (TERR-22).
    fn with_meshes(
        terrain: Terrain,
        rules: &[ScatterRule],
        draw: Vec<Option<GroundCoverTypeDraw>>,
        meshes: Vec<GroundCoverMesh>,
        settings: &[(&str, f64)],
        draw_ground: bool,
    ) -> Option<Rig> {
        Rig::with_types(
            &types(),
            terrain,
            rules,
            draw,
            meshes,
            settings,
            draw_ground,
        )
    }

    /// [`Rig::with_meshes`] over the foliage table `types` in place of [`types`].
    fn with_types(
        types: &[FoliageType],
        terrain: Terrain,
        rules: &[ScatterRule],
        draw: Vec<Option<GroundCoverTypeDraw>>,
        meshes: Vec<GroundCoverMesh>,
        settings: &[(&str, f64)],
        draw_ground: bool,
    ) -> Option<Rig> {
        let device = Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let shared = MaterialRuntime::new(&device, MaterialSettings::default())
            .expect("materials")
            .shared();
        r.add_feature(Box::new(MaterialFeature::new(shared.clone())))
            .expect("materials");
        if draw_ground {
            let ground = TerrainFeature::new(
                shared.clone(),
                TerrainRenderConfig {
                    pool_slots: 32,
                    lod: LodConfig::new(&[300.0, 600.0], 0.3).unwrap(),
                    debug_view: TerrainDebugView::Off,
                    layer_map_size: 64,
                    ..TerrainRenderConfig::default()
                },
            );
            r.add_feature(Box::new(ground)).expect("terrain");
        }
        let rules = GroundCoverRules::new(42, types, rules).unwrap();
        let mut feature = GroundCoverFeature::new(shared.clone(), grid(), rules, draw)
            .unwrap()
            .with_meshes(meshes)
            .unwrap();
        for (key, value) in settings {
            assert!(feature.apply_setting(key, &SettingValue::Float(*value)));
        }
        let handle = feature.handle();
        r.add_feature(Box::new(feature)).expect("ground cover");
        let grab = Arc::default();
        r.add_feature(Box::new(Grab(Arc::clone(&grab))))
            .expect("grab");
        let mut world = World::new(WorldDesc::default());
        world.insert_resource(terrain);
        shared.lock().unwrap().wait_idle(Duration::from_secs(300));
        Some(Rig {
            r,
            world,
            handle,
            grab,
            runtime: shared,
        })
    }

    fn frame(&mut self, view: &View, time: f32) {
        self.r.extract(&self.world);
        self.r
            .render(&FrameInput {
                views: std::slice::from_ref(view),
                time,
            })
            .expect("frame");
    }

    fn counter(&self, name: &str) -> u64 {
        self.r
            .feature_counters(GroundCoverFeature::NAME)
            .into_iter()
            .find(|(k, _)| *k == name)
            .map_or(0, |(_, v)| v)
    }

    fn albedo(&mut self) -> Vec<[u8; 4]> {
        let texture = self.grab.lock().unwrap().expect("grab");
        let bytes = self.r.device().read_texture_rgba8(texture).expect("read");
        bytes.as_chunks::<4>().0.to_vec()
    }

    fn terrain(&self) -> &Terrain {
        self.world.resource::<Terrain>().unwrap()
    }

    /// Every chunk the GPU holds, checked against the CPU twin; returns them.
    fn check_against_cpu(&self, rules: &GroundCoverRules) -> Vec<GroundCoverChunk> {
        self.check_against_cpu_with(rules, &GroundCoverSplines::default())
    }

    /// [`Rig::check_against_cpu`] with the tile views measuring distance from `splines`.
    fn check_against_cpu_with(
        &self,
        rules: &GroundCoverRules,
        splines: &GroundCoverSplines,
    ) -> Vec<GroundCoverChunk> {
        let device = self.r.device();
        let g = grid();
        let mut cpu = Vec::new();
        let chunks = self.handle.chunks();
        for &chunk in &chunks {
            let gpu = self
                .handle
                .read_instances(device, chunk)
                .expect("read back");
            let tile = self.terrain().tile(chunk.cell(&g)).expect("tile");
            let view = GroundCoverTile::new(tile, &g)
                .unwrap()
                .with_splines(splines, &g);
            scatter_ground_cover(&view, rules, chunk, &g, &mut cpu);
            cpu.sort_unstable();
            assert_eq!(gpu.len(), cpu.len(), "{chunk:?}: instance counts");
            assert!(
                gpu == cpu,
                "{chunk:?}: the GPU's instances differ from the CPU's"
            );
        }
        chunks
    }
}

/// Looking straight up from `eye`: nothing on the ground is in view, so nothing is drawn.
fn sky_view(eye: WorldPos) -> View {
    View::perspective(ViewId(0), eye, 1.0, SIZE, SIZE).looking_at(at(
        eye.0.x + 0.01,
        eye.0.y + 100.0,
        eye.0.z,
    ))
}

/// 5 × 5 tiles over cells 6..11: 640 m from (-256, -256).
fn hilly_terrain() -> Terrain {
    let paint = |x: f64, z: f64| 0.5 + 0.5 * (x * 0.031 - z * 0.017).sin();
    let hole = |x: f64, z: f64| (x - 40.0).abs() < 6.0 && (z + 100.0).abs() < 9.0;
    let mut terrain = Terrain::new(grid());
    for cz in 6..11 {
        for cx in 6..11 {
            terrain
                .insert_tile(tile(cx, cz, &hills, &paint, &hole))
                .unwrap();
        }
    }
    terrain
}

#[test]
fn the_gpu_scatter_equals_the_cpu_scatter() {
    let rules = mixed_rules();
    let Some(mut rig) = Rig::new(
        hilly_terrain(),
        &rules,
        vec![None, None],
        &[(GROUND_COVER_DISTANCE, 250.0)],
        false,
    ) else {
        return;
    };
    let cpu_rules = GroundCoverRules::new(42, &types(), &rules).unwrap();
    let mut checked = BTreeSet::new();
    // The ring reaches 266 m; the centre and the four corners cover the block's 100 chunks.
    let eyes = [
        (64.0, 64.0),
        (-192.0, -192.0),
        (320.0, 320.0),
        (-192.0, 320.0),
        (320.0, -192.0),
    ];
    for eye in eyes.map(|(x, z)| at(x, 60.0, z)) {
        for _ in 0..24 {
            rig.frame(&sky_view(eye), 0.0);
        }
        for chunk in rig.check_against_cpu(&cpu_rules) {
            checked.insert(chunk);
        }
    }
    let g = grid();
    let block: BTreeSet<GroundCoverChunk> = checked
        .iter()
        .filter(|c| {
            let cell = c.cell(&g);
            (6..11).contains(&cell.x()) && (6..11).contains(&cell.y())
        })
        .copied()
        .collect();
    assert_eq!(block.len(), 100, "every chunk of the 25 tiles was checked");
    assert_eq!(rig.counter("ground_cover.drawn"), 0);
}

#[test]
fn a_still_camera_keeps_its_ground_cover() {
    let rules = mixed_rules();
    let Some(mut rig) = Rig::new(
        hilly_terrain(),
        &rules,
        vec![None, None],
        &[(GROUND_COVER_DISTANCE, 40.0)],
        false,
    ) else {
        return;
    };
    let view = sky_view(at(10.0, 40.0, 10.0));
    for _ in 0..8 {
        rig.frame(&view, 0.0);
    }
    let scatters = rig.counter("ground_cover.scatters");
    let chunks = rig.handle.chunks();
    let before: Vec<_> = chunks
        .iter()
        .map(|c| rig.handle.read_instances(rig.r.device(), *c).unwrap())
        .collect();
    assert!(scatters > 0 && !chunks.is_empty());
    for k in 0..6 {
        rig.frame(&view, k as f32 * 0.5);
    }
    assert_eq!(
        rig.counter("ground_cover.scatters"),
        scatters,
        "nothing scattered again"
    );
    assert_eq!(rig.handle.chunks(), chunks);
    let after: Vec<_> = chunks
        .iter()
        .map(|c| rig.handle.read_instances(rig.r.device(), *c).unwrap())
        .collect();
    assert_eq!(before, after);

    // The density scale scatters again in place: a subset, about half as many.
    let mut thinned = GroundCoverRules::new(42, &types(), &rules).unwrap();
    thinned.set_density_scale(0.5);
    rig.r
        .apply_settings(&|key| (key == GROUND_COVER_DENSITY).then_some(SettingValue::Float(0.5)));
    for _ in 0..4 {
        rig.frame(&view, 0.0);
    }
    rig.check_against_cpu(&thinned);
    let (all, half): (usize, usize) = chunks
        .iter()
        .zip(&before)
        .map(|(c, b)| {
            (
                b.len(),
                rig.handle.read_instances(rig.r.device(), *c).unwrap().len(),
            )
        })
        .fold((0, 0), |(a, h), (x, y)| (a + x, h + y));
    assert!(
        half * 10 > all * 3 && half * 10 < all * 7,
        "{half} of {all}"
    );
}

#[test]
fn the_ring_follows_the_camera() {
    let rules = vec![ScatterRule::new(0, 1.0, 9)];
    let Some(mut rig) = Rig::new(
        hilly_terrain(),
        &rules,
        vec![None],
        &[(GROUND_COVER_DISTANCE, 40.0)],
        false,
    ) else {
        return;
    };
    let g = grid();
    let distance = |c: &GroundCoverChunk, x: f64, z: f64| {
        let m = c.min_corner(&g).0;
        let dx = (m.x - x).max(x - m.x - 64.0).max(0.0);
        let dz = (m.z - z).max(z - m.z - 64.0).max(0.0);
        (dx * dx + dz * dz).sqrt()
    };
    // The first frame finds the eye, the second copies the tiles in and scatters the eight
    // nearest chunks, the third the rest.
    let view = sky_view(at(-100.0, 40.0, -100.0));
    rig.frame(&view, 0.0);
    assert_eq!(rig.counter("ground_cover.scatters"), 0);
    rig.frame(&view, 0.0);
    assert_eq!(
        rig.counter("ground_cover.scatters"),
        MAX_SCATTERS_PER_FRAME as u64
    );
    let nearest = rig.handle.chunks();
    assert!(nearest.contains(&GroundCoverChunk::containing(at(-100.0, 0.0, -100.0), &g)));
    for _ in 0..6 {
        rig.frame(&sky_view(at(-100.0, 40.0, -100.0)), 0.0);
    }
    let here = rig.handle.chunks();
    assert!(here.iter().all(|c| distance(c, -100.0, -100.0) <= 56.0));
    let mut wanted = 0;
    for cz in 0..64u32 {
        for cx in 0..64u32 {
            let c = GroundCoverChunk { x: cx, z: cz };
            if distance(&c, -100.0, -100.0) <= 56.0 {
                wanted += 1;
                assert!(here.contains(&c), "{c:?} is missing");
            }
        }
    }
    assert_eq!(here.len(), wanted);
    // 250 m away: the old chunks go, the new ones come.
    for _ in 0..8 {
        rig.frame(&sky_view(at(150.0, 40.0, 150.0)), 0.0);
    }
    let there = rig.handle.chunks();
    assert!(!there.is_empty());
    assert!(
        there.iter().all(|c| distance(c, 150.0, 150.0) <= 56.0),
        "{there:?}"
    );
    assert!(here.iter().all(|c| !there.contains(c)));
}

fn flat_terrain() -> Terrain {
    let mut terrain = Terrain::new(grid());
    for cz in 6..10 {
        for cx in 6..10 {
            terrain
                .insert_tile(tile(cx, cz, &|_, _| 0.0, &|_, _| 1.0, &|_, _| false))
                .unwrap();
        }
    }
    terrain
}

fn grassy(p: &[u8; 4]) -> bool {
    p[1] > 40 && u16::from(p[1]) > 2 * u16::from(p[0]) && u16::from(p[1]) > 2 * u16::from(p[2])
}

#[test]
fn ground_cover_draws_near_and_fades_out_far() {
    let Some(mut rig) = Rig::new(
        flat_terrain(),
        &[ScatterRule::new(0, 4.0, 11)],
        vec![Some(green_draw(0.5))],
        &[(GROUND_COVER_DISTANCE, 40.0)],
        true,
    ) else {
        return;
    };
    let eye = at(0.0, 6.0, 0.0);
    let view = View::perspective(ViewId(0), eye, 1.2, SIZE, SIZE).looking_at(at(0.0, 0.0, 30.0));
    for _ in 0..10 {
        rig.frame(&view, 0.0);
    }
    assert!(rig.counter("ground_cover.drawn") > 0);
    let albedo = rig.albedo();
    // Each pixel's ray to the flat ground.
    let origin = rig.r.scene_mut().origin();
    let inv = view.view_proj(origin).inverse().expect("invertible");
    let (mut near, mut near_grass, mut far, mut far_grass) = (0, 0, 0, 0);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let ndc = [
                (x as f32 + 0.5) / SIZE as f32 * 2.0 - 1.0,
                1.0 - (y as f32 + 0.5) / SIZE as f32 * 2.0,
            ];
            let a = inv.project_point(Vec3::new(ndc[0], ndc[1], 1.0));
            let b = inv.project_point(Vec3::new(ndc[0], ndc[1], 0.5));
            let dir = b - a;
            if dir.y >= -1e-6 {
                continue;
            }
            let t = -a.y / dir.y;
            let hit = a + dir * t;
            let d = (f64::from(hit.x) + origin.0.x - eye.0.x)
                .hypot(f64::from(hit.z) + origin.0.z - eye.0.z);
            let grass = grassy(&albedo[(y * SIZE + x) as usize]);
            if d < 15.0 {
                near += 1;
                near_grass += usize::from(grass);
            } else if d > 52.0 {
                far += 1;
                far_grass += usize::from(grass);
            }
        }
    }
    assert!(near > 200 && far > 200, "{near} near, {far} far pixels");
    // Thin blades from above: a tenth of the near ground or more.
    assert!(
        near_grass * 10 > near,
        "{near_grass} of {near} near pixels are grass"
    );
    assert_eq!(far_grass, 0, "{far_grass} of {far} far pixels are grass");
}

/// Looking down at the meadow around the origin from 8 m.
fn top_view() -> View {
    View::perspective(ViewId(0), at(0.0, 8.0, 0.0), 1.4, SIZE, SIZE).looking_at(at(0.0, 0.0, 0.5))
}

/// The mean screen x of grass pixels in the left and right halves of the image.
fn lean(rig: &mut Rig, wind: GroundCoverWind) -> (f64, f64) {
    rig.handle.set_wind(wind);
    for _ in 0..2 {
        rig.frame(&top_view(), 0.0);
    }
    let albedo = rig.albedo();
    let mut sums = [(0.0, 0usize); 2];
    for y in 0..SIZE {
        for x in 0..SIZE {
            if grassy(&albedo[(y * SIZE + x) as usize]) {
                let half = usize::from(x >= SIZE / 2);
                sums[half].0 += f64::from(x);
                sums[half].1 += 1;
            }
        }
    }
    assert!(sums.iter().all(|s| s.1 > 30), "{sums:?}");
    (sums[0].0 / sums[0].1 as f64, sums[1].0 / sums[1].1 as f64)
}

#[test]
fn ground_cover_leans_with_the_wind() {
    // A meadow of tall blades under the camera.
    let Some(mut rig) = Rig::new(
        flat_terrain(),
        &[ScatterRule::new(0, 1.0, 12)],
        vec![Some(green_draw(1.2))],
        &[(GROUND_COVER_DISTANCE, 20.0)],
        true,
    ) else {
        return;
    };
    for _ in 0..8 {
        rig.frame(&top_view(), 0.0);
    }
    // Which way world +X runs on screen.
    let origin = rig.r.scene_mut().origin();
    let vp = top_view().view_proj(origin);
    let screen_x = |p: WorldPos| vp.project_point(p.relative_to(origin)).x;
    let east_on_screen =
        (screen_x(at(1.0, 0.0, 0.0)) - screen_x(at(0.0, 0.0, 0.0))).signum() as f64;

    let calm = lean(&mut rig, GroundCoverWind::default());
    let blow = |x: f32| GroundCoverWind {
        velocity_m_s: Vec3::new(x, 0.0, 0.0),
        volume: None,
    };
    let east = lean(&mut rig, blow(12.0));
    let west = lean(&mut rig, blow(-12.0));
    let shift = |a: (f64, f64)| ((a.0 - calm.0) + (a.1 - calm.1)) / 2.0 * east_on_screen;
    assert!(
        shift(east) > 1.0 && shift(west) < -1.0,
        "{calm:?} {east:?} {west:?}"
    );

    // A volume blowing east over world -X and west over world +X: both halves move in.
    let device = rig.r.device().clone();
    let mut desc = TextureDesc::d2(
        "test.wind",
        2,
        1,
        Format::Rgba32Float,
        TextureUsage::SAMPLED | TextureUsage::COPY_DST,
    );
    desc.dimension = TextureDimension::D3;
    let texture = device.create_texture(&desc).unwrap();
    let texels: Vec<u8> = [[12.0f32, 0.0, 0.0, 0.0], [-12.0, 0.0, 0.0, 0.0]]
        .iter()
        .flatten()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    device
        .write_texture(texture, &TextureRegion::full(2, 1), &texels, Some(32))
        .unwrap();
    let split = lean(
        &mut rig,
        GroundCoverWind {
            velocity_m_s: Vec3::ZERO,
            volume: Some(GroundWindVolume {
                texture,
                min_corner: at(-16.0, -10.0, -16.0),
                extent_m: Vec3::new(32.0, 40.0, 32.0),
            }),
        },
    );
    // Screen left and right halves both move toward the middle.
    assert!(split.0 - calm.0 > 0.5, "left half {split:?} {calm:?}");
    assert!(split.1 - calm.1 < -0.5, "right half {split:?} {calm:?}");
}

// ---------- TERR-10: the interaction field ----------

#[test]
fn the_gpu_interaction_field_equals_the_cpu_twin() {
    let Some(mut rig) = Rig::new(
        flat_terrain(),
        &[ScatterRule::new(0, 1.0, 12)],
        vec![Some(green_draw(0.5))],
        &[(GROUND_COVER_DISTANCE, 20.0)],
        false,
    ) else {
        return;
    };
    let mut cpu = InteractionField::new();
    // A walker crossing the window and a car driving through, while the camera moves east and
    // north, over 12 frames of 1/30 s; the decay is short so it shows within them.
    let decay = 2.0f32;
    assert!(rig
        .r
        .apply_settings(&|key| (key == INTERACTION_DECAY).then_some(SettingValue::Float(2.0)))
        .iter()
        .any(|k| k == INTERACTION_DECAY));
    let mut car = at(-12.0, 0.0, 4.0);
    for frame in 0..12u32 {
        let t = f64::from(frame) / 30.0;
        let eye = at(f64::from(frame) * 0.7, 6.0, f64::from(frame) * 0.3);
        let view = View::perspective(ViewId(0), eye, 1.2, SIZE, SIZE).looking_at(at(
            eye.0.x,
            0.0,
            eye.0.z + 10.0,
        ));
        let walker = at(-3.0 + f64::from(frame) * 0.4, 0.0, -2.0);
        let next_car = at(car.0.x + 1.1, 0.0, car.0.z + 0.2);
        let stamps = [
            InteractionStamp::at(walker, 0.4, 0.4),
            InteractionStamp {
                from: car,
                to: next_car,
                radius_m: 1.2,
                strength: 1.0,
            },
        ];
        car = next_car;
        rig.handle.set_interactions(t, &stamps);
        rig.frame(&view, t as f32);
        let dt = if frame == 0 { 0.0 } else { 1.0 / 30.0 };
        cpu.step(eye, 64.0, dt as f32, decay, &stamps);
    }
    let (origin, gpu) = rig
        .handle
        .read_interaction(rig.r.device())
        .expect("read back");
    assert_eq!(origin, cpu.origin());
    let bent = cpu.texels().iter().filter(|&&t| t != 0).count();
    assert!(bent > 300, "{bent} texels bent");
    let differ = gpu.iter().zip(cpu.texels()).filter(|(a, b)| a != b).count();
    assert_eq!(differ, 0, "{differ} texels differ from the CPU twin");
    assert!(rig.counter("ground_cover.interaction_steps") >= 12);
}

#[test]
fn ground_cover_flattens_where_a_stamp_passes() {
    // A meadow of tall blades seen from above: a strong stamp along world x = -3 lays the
    // blades near it over, so from above they cover more of the ground (a laid blade shows its
    // length), on that side of the screen only.
    let Some(mut rig) = Rig::new(
        flat_terrain(),
        &[ScatterRule::new(0, 1.0, 12)],
        vec![Some(green_draw(1.2))],
        &[(GROUND_COVER_DISTANCE, 20.0)],
        true,
    ) else {
        return;
    };
    let view = top_view();
    for _ in 0..8 {
        rig.frame(&view, 0.0);
    }
    let count = |rig: &mut Rig| {
        let albedo = rig.albedo();
        let mut halves = [0usize; 2];
        for y in 0..SIZE {
            for x in 0..SIZE {
                if grassy(&albedo[(y * SIZE + x) as usize]) {
                    halves[usize::from(x >= SIZE / 2)] += 1;
                }
            }
        }
        halves
    };
    let before = count(&mut rig);
    let wheel = InteractionStamp {
        from: at(-3.0, 0.0, -6.0),
        to: at(-3.0, 0.0, 6.0),
        radius_m: 2.5,
        strength: 1.0,
    };
    rig.handle.set_interactions(0.0, &[wheel]);
    rig.frame(&view, 0.0);
    rig.handle.set_interactions(0.0, &[]);
    rig.frame(&view, 0.0);
    let after = count(&mut rig);
    // Which half of the screen world x = -3 is in.
    let origin = rig.r.scene_mut().origin();
    let vp = view.view_proj(origin);
    let ndc = vp.project_point(at(-3.0, 0.0, 0.0).relative_to(origin)).x;
    let (hit, other) = if ndc < 0.0 { (0, 1) } else { (1, 0) };
    assert!(
        after[hit] * 100 > before[hit] * 115,
        "{before:?} {after:?}: laid grass covers more"
    );
    assert!(
        after[other].abs_diff(before[other]) * 100 < before[other] * 5,
        "{before:?} {after:?}: the other side is as it was"
    );
    // A type that does not respond stays as it was.
    let Some(mut still) = Rig::new(
        flat_terrain(),
        &[ScatterRule::new(0, 1.0, 12)],
        vec![Some(GroundCoverTypeDraw {
            interaction: 0.0,
            ..green_draw(1.2)
        })],
        &[(GROUND_COVER_DISTANCE, 20.0)],
        true,
    ) else {
        return;
    };
    for _ in 0..8 {
        still.frame(&view, 0.0);
    }
    let calm = count(&mut still);
    still.handle.set_interactions(0.0, &[wheel]);
    still.frame(&view, 0.0);
    assert_eq!(count(&mut still), calm);
}

// ---------- TERR-19: splines, the determinism gate and the budget ----------

/// The determinism gate's ground, from integer arithmetic only (no `sin`, so every machine
/// builds the same tiles): ridges of triangle waves in 1/8 m, painted bands, a hole.
fn gate_terrain() -> Terrain {
    let tri = |v: i64, period: i64| ((v.rem_euclid(period)) - period / 2).abs();
    let height = |x: f64, z: f64| {
        let (x, z) = (x as i64, z as i64);
        (tri(7 * x + 3 * z, 400) + tri(2 * x - 5 * z, 260) / 2) as f64 * 0.125 - 20.0
    };
    let paint = |x: f64, z: f64| tri(x as i64 - 2 * z as i64, 128) as f64 / 64.0;
    let hole = |x: f64, z: f64| (x - 40.0).abs() < 6.0 && (z + 100.0).abs() < 9.0;
    let mut terrain = Terrain::new(grid());
    for cz in 6..11 {
        for cx in 6..11 {
            terrain
                .insert_tile(tile(cx, cz, &height, &paint, &hole))
                .unwrap();
        }
    }
    terrain
}

/// A road across the gate's block and a path along it.
fn gate_splines() -> GroundCoverSplines {
    GroundCoverSplines::new(vec![
        GroundCoverSpline {
            kind: SplineKind::Road,
            points: vec![[-300.0, -40.0], [0.0, 10.0], [120.0, 30.0], [400.0, 200.0]],
            half_widths_m: vec![3.5, 3.5, 4.0, 4.0],
        },
        GroundCoverSpline {
            kind: SplineKind::Path,
            points: vec![[-200.0, 300.0], [300.0, -250.0]],
            half_widths_m: vec![1.0, 1.0],
        },
    ])
    .unwrap()
}

/// [`mixed_rules`] with the grass kept 2 to 5 m off the road, and stones only along the path.
fn gate_rules() -> Vec<ScatterRule> {
    let mut rules = mixed_rules();
    rules[0].spline_distance = Some((SplineKind::Road, DensityCurve::rising(2.0, 5.0).unwrap()));
    let mut stones = ScatterRule::new(1, 0.6, 9);
    stones.spline_distance = Some((SplineKind::Path, DensityCurve::falling(0.0, 3.0).unwrap()));
    rules.push(stones);
    rules
}

/// FNV-1a over every chunk's sorted instances, in chunk order.
fn checksum(sets: &[(GroundCoverChunk, Vec<euc_terrain::GroundCoverInstance>)]) -> (u64, usize) {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut count = 0;
    for (chunk, set) in sets {
        for word in [chunk.x, chunk.z, set.len() as u32]
            .into_iter()
            .chain(set.iter().flat_map(|i| i.words()))
        {
            for byte in word.to_le_bytes() {
                h = (h ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        count += set.len();
    }
    (h, count)
}

/// The checksum and instance count of the gate scene's 100 chunks on the CPU. A change to the
/// scatter that moves a plant changes it: the person check of the determinism rules.
const GATE_CHECKSUM: (u64, usize) = (34_471_878_904_926_925, 158_098);

/// The cross-vendor determinism gate (module spec, Testing): the gate scene's 100 chunks
/// scatter to [`GATE_CHECKSUM`] on the CPU, and the GPU's instances equal the CPU's bit for
/// bit. Run on two GPU vendors and wgpu backends, it shows they grow the same set.
#[test]
fn the_determinism_gate_scatters_to_a_fixed_set_on_this_adapter() {
    let g = grid();
    let terrain = gate_terrain();
    let splines = gate_splines();
    let cpu_rules = GroundCoverRules::new(42, &types(), &gate_rules()).unwrap();
    let mut sets = Vec::new();
    for cz in 6..11 {
        for cx in 6..11 {
            let cell = CellId::new(0, cx, cz, 0).unwrap();
            let view = GroundCoverTile::new(terrain.tile(cell).unwrap(), &g)
                .unwrap()
                .with_splines(&splines, &g);
            for (dx, dz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let chunk = GroundCoverChunk {
                    x: cx * 2 + dx,
                    z: cz * 2 + dz,
                };
                let mut out = Vec::new();
                scatter_ground_cover(&view, &cpu_rules, chunk, &g, &mut out);
                out.sort_unstable();
                sets.push((chunk, out));
            }
        }
    }
    sets.sort_by_key(|(c, _)| (c.z, c.x));
    assert_eq!(checksum(&sets), GATE_CHECKSUM);

    let Some(mut rig) = Rig::new(
        gate_terrain(),
        &gate_rules(),
        vec![None, None],
        &[(GROUND_COVER_DISTANCE, 250.0)],
        false,
    ) else {
        return;
    };
    rig.handle.set_splines(gate_splines());
    let mut checked = BTreeSet::new();
    let eyes = [
        (64.0, 64.0),
        (-192.0, -192.0),
        (320.0, 320.0),
        (-192.0, 320.0),
        (320.0, -192.0),
    ];
    for eye in eyes.map(|(x, z)| at(x, 60.0, z)) {
        for _ in 0..24 {
            rig.frame(&sky_view(eye), 0.0);
        }
        for chunk in rig.check_against_cpu_with(&cpu_rules, &splines) {
            checked.insert(chunk);
        }
    }
    let block = checked
        .iter()
        .filter(|c| {
            let cell = c.cell(&g);
            (6..11).contains(&cell.x()) && (6..11).contains(&cell.y())
        })
        .count();
    assert_eq!(block, 100, "every chunk of the 25 tiles was checked");
}

/// Splines set after the chunks exist scatter them again with the distances.
#[test]
fn setting_splines_scatters_the_chunks_again() {
    let mut road_rule = ScatterRule::new(0, 3.0, 4);
    road_rule.spline_distance = Some((SplineKind::Road, DensityCurve::rising(3.0, 6.0).unwrap()));
    let rules = vec![road_rule];
    let Some(mut rig) = Rig::new(flat_terrain(), &rules, vec![None], &[], false) else {
        return;
    };
    let cpu_rules = GroundCoverRules::new(42, &types(), &rules).unwrap();
    let eye = at(0.0, 30.0, 0.0);
    for _ in 0..16 {
        rig.frame(&sky_view(eye), 0.0);
    }
    let count = |rig: &Rig| -> usize {
        let device = rig.r.device();
        rig.handle
            .chunks()
            .iter()
            .map(|c| rig.handle.read_instances(device, *c).unwrap().len())
            .sum()
    };
    let before = count(&rig);
    rig.check_against_cpu(&cpu_rules);
    let road = GroundCoverSplines::new(vec![GroundCoverSpline {
        kind: SplineKind::Road,
        points: vec![[-500.0, 0.0], [500.0, 0.0]],
        half_widths_m: vec![4.0, 4.0],
    }])
    .unwrap();
    rig.handle.set_splines(road.clone());
    for _ in 0..16 {
        rig.frame(&sky_view(eye), 0.0);
    }
    rig.check_against_cpu_with(&cpu_rules, &road);
    let after = count(&rig);
    assert!(
        after < before,
        "{after} plants with the road, {before} without"
    );
    // Nothing within 3 m of the road's edge.
    for chunk in rig.handle.chunks() {
        let corner = chunk.min_corner(&grid()).0;
        for p in rig.handle.read_instances(rig.r.device(), chunk).unwrap() {
            let z = corner.z + f64::from(p.offset_m().z);
            assert!(z.abs() - 4.0 > 2.8, "a plant at z = {z}");
        }
    }
}

/// The bench's meadow: 8 × 8 flat tiles over cells 4..12, all layer 0.
fn meadow_terrain() -> Terrain {
    let mut terrain = Terrain::new(grid());
    for cz in 4..12 {
        for cx in 4..12 {
            terrain
                .insert_tile(tile(cx, cz, &|_, _| 0.0, &|_, _| 1.0, &|_, _| false))
                .unwrap();
        }
    }
    terrain
}

/// The mesh meadow's foliage table: grass, a pebble and a flower, all ground cover.
fn meadow_types() -> Vec<FoliageType> {
    vec![
        FoliageType::new(0, "grass", FoliageTier::GroundCover, 0.25),
        FoliageType {
            scale_range: (0.7, 1.3),
            ..FoliageType::new(1, "pebble", FoliageTier::GroundCover, 0.25)
        },
        FoliageType {
            scale_range: (0.8, 1.2),
            ..FoliageType::new(2, "flower", FoliageTier::GroundCover, 0.25)
        },
    ]
}

/// The mesh meadow's rules: the pebble and the flower take an eighth of the point tile each,
/// the grass every point left (TERR-35: about a quarter of the density as meshes).
fn meadow_mesh_rules() -> Vec<ScatterRule> {
    let eighth = (euc_terrain::GroundCoverPoints::get().per_m2() / 8.0) as f32;
    vec![
        ScatterRule::new(1, eighth, 12),
        ScatterRule::new(2, eighth, 13),
        ScatterRule::new(0, 4.0, 11),
    ]
}

/// A pebble 0.16 m wide and 7 cm tall: a squashed sphere of 16 segments and 8 rings (224
/// triangles), with its normals.
fn pebble_mesh() -> GroundCoverMesh {
    const SEGMENTS: u32 = 16;
    const RINGS: u32 = 8;
    let (radius, height) = (0.08f32, 0.07f32);
    let mut mesh = GroundCoverMesh::default();
    for ring in 0..=RINGS {
        let polar = std::f32::consts::PI * ring as f32 / RINGS as f32;
        for seg in 0..=SEGMENTS {
            let azimuth = std::f32::consts::TAU * seg as f32 / SEGMENTS as f32;
            let n = [
                polar.sin() * azimuth.cos(),
                polar.cos(),
                polar.sin() * azimuth.sin(),
            ];
            mesh.positions
                .push([n[0] * radius, (n[1] + 1.0) * 0.5 * height, n[2] * radius]);
            mesh.normals.push(n);
        }
    }
    let row = SEGMENTS + 1;
    for ring in 0..RINGS {
        for seg in 0..SEGMENTS {
            let (a, b) = (ring * row + seg, (ring + 1) * row + seg);
            if ring != 0 {
                mesh.indices.extend([a, a + 1, b]);
            }
            if ring != RINGS - 1 {
                mesh.indices.extend([a + 1, b + 1, b]);
            }
        }
    }
    mesh
}

/// A flower 0.3 m tall: an eight-sided stem of four sections (64 triangles), and a head of six
/// petals, each a fan of 24 triangles drawn from both sides (288 triangles), round a centre of
/// 16 (368 in all). Its colours are white on the stem and the petals, yellow in the centre.
fn flower_mesh() -> GroundCoverMesh {
    let mut mesh = GroundCoverMesh::default();
    let vertex = |mesh: &mut GroundCoverMesh, p: [f32; 3], colour: [f32; 4]| {
        mesh.positions.push(p);
        mesh.colours.push(colour);
        mesh.positions.len() as u32 - 1
    };
    let (white, yellow) = ([1.0; 4], [1.0, 0.85, 0.1, 1.0]);
    // The stem.
    const SIDES: u32 = 8;
    const SECTIONS: u32 = 4;
    let (stem_r, stem_h) = (0.006f32, 0.3f32);
    let base = mesh.positions.len() as u32;
    for level in 0..=SECTIONS {
        for side in 0..SIDES {
            let a = std::f32::consts::TAU * side as f32 / SIDES as f32;
            let y = stem_h * level as f32 / SECTIONS as f32;
            vertex(&mut mesh, [a.cos() * stem_r, y, a.sin() * stem_r], white);
        }
    }
    for level in 0..SECTIONS {
        for side in 0..SIDES {
            let (s0, s1) = (side, (side + 1) % SIDES);
            let (a0, a1) = (base + level * SIDES + s0, base + level * SIDES + s1);
            let (b0, b1) = (a0 + SIDES, a1 + SIDES);
            mesh.indices.extend([a0, b0, a1, a1, b0, b1]);
        }
    }
    // The centre: a fan of 16 round the top of the stem.
    const CENTRE: u32 = 16;
    let centre = vertex(&mut mesh, [0.0, stem_h + 0.01, 0.0], yellow);
    let rim = mesh.positions.len() as u32;
    for k in 0..CENTRE {
        let a = std::f32::consts::TAU * k as f32 / CENTRE as f32;
        vertex(
            &mut mesh,
            [a.cos() * 0.015, stem_h + 0.005, a.sin() * 0.015],
            yellow,
        );
    }
    for k in 0..CENTRE {
        mesh.indices
            .extend([centre, rim + (k + 1) % CENTRE, rim + k]);
    }
    // Six petals, each a fan of 12 round its own middle, drawn from both sides.
    const PETALS: u32 = 6;
    const PETAL_FAN: u32 = 24;
    for petal in 0..PETALS {
        let a = std::f32::consts::TAU * petal as f32 / PETALS as f32;
        let (dx, dz) = (a.cos(), a.sin());
        let mid = vertex(&mut mesh, [dx * 0.04, stem_h + 0.01, dz * 0.04], white);
        let edge = mesh.positions.len() as u32;
        for k in 0..PETAL_FAN {
            let t = std::f32::consts::TAU * k as f32 / PETAL_FAN as f32;
            // An ellipse 6 cm along the petal and 2.4 cm across, its outer end tipped up.
            let (along, across) = (t.cos() * 0.03, t.sin() * 0.012);
            let r = 0.04 + along;
            vertex(
                &mut mesh,
                [
                    dx * r - dz * across,
                    stem_h + 0.01 + along * 0.3,
                    dz * r + dx * across,
                ],
                white,
            );
        }
        for k in 0..PETAL_FAN {
            let (e0, e1) = (edge + k, edge + (k + 1) % PETAL_FAN);
            mesh.indices.extend([mid, e0, e1, mid, e1, e0]);
        }
    }
    mesh
}

/// A tuft draw for the mesh meadow's grass, and mesh draws for its pebble and flower.
fn meadow_mesh_draws() -> Vec<Option<GroundCoverTypeDraw>> {
    let types = meadow_types();
    vec![
        Some(green_draw(0.5)),
        Some(GroundCoverTypeDraw {
            base_colour: [0.45, 0.43, 0.4],
            tip_colour: [0.45, 0.43, 0.4],
            stiffness_m_s: f32::INFINITY,
            interaction: 0.0,
            ..GroundCoverTypeDraw::mesh(&types[1], 0)
        }),
        Some(GroundCoverTypeDraw {
            base_colour: [0.9, 0.3, 0.6],
            tip_colour: [0.9, 0.3, 0.6],
            ..GroundCoverTypeDraw::mesh(&types[2], 1)
        }),
    ]
}

/// The bench's two meadows (TERR-35): every point of the point tile grows a tuft; or a quarter
/// of the points grow the two meshes (a pebble and a flower) and the rest tufts.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Meadow {
    Tufts,
    Meshes,
}

impl Meadow {
    fn rig(self) -> Option<Rig> {
        match self {
            Meadow::Tufts => Rig::new(
                meadow_terrain(),
                &[ScatterRule::new(0, 4.0, 11)],
                vec![Some(green_draw(0.5))],
                &[],
                true,
            ),
            Meadow::Meshes => Rig::with_types(
                &meadow_types(),
                meadow_terrain(),
                &meadow_mesh_rules(),
                meadow_mesh_draws(),
                vec![pebble_mesh(), flower_mesh()],
                &[],
                true,
            ),
        }
    }
}

#[test]
fn the_mesh_meadow_grows_and_draws_its_meshes() {
    // The bench's meshes are a few hundred triangles each.
    for (mesh, triangles) in [(pebble_mesh(), 224), (flower_mesh(), 368)] {
        mesh.validate().unwrap();
        assert_eq!(mesh.indices.len() / 3, triangles);
    }
    let Some(mut rig) = Meadow::Meshes.rig() else {
        return;
    };
    let rules = GroundCoverRules::new(42, &meadow_types(), &meadow_mesh_rules()).unwrap();
    // Looking along the meadow from inside it, as the bench does, at the test's size.
    let view = View::perspective(ViewId(0), at(0.0, 1.7, 0.0), 1.2, SIZE, SIZE)
        .looking_at(at(30.0, 0.0, 0.0));
    for f in 0..24 {
        rig.frame(&view, f as f32 / 60.0);
    }
    let chunks = rig.check_against_cpu(&rules);
    assert!(!chunks.is_empty());
    let mut by_type = [0usize; 3];
    for chunk in chunks {
        for (ty, list) in rig
            .handle
            .read_mesh_instances(rig.r.device(), chunk)
            .expect("mesh lists")
        {
            by_type[usize::from(ty)] += list.len();
        }
        let tile = rig.terrain().tile(chunk.cell(&grid())).unwrap();
        let mut cpu = Vec::new();
        scatter_ground_cover(
            &GroundCoverTile::new(tile, &grid()).unwrap(),
            &rules,
            chunk,
            &grid(),
            &mut cpu,
        );
        by_type[0] += cpu.iter().filter(|i| i.type_index() == 0).count();
    }
    // An eighth of the points each for the pebble and the flower, the rest grass.
    let all = by_type.iter().sum::<usize>() as f64;
    for (ty, want) in [(0, 0.75), (1, 0.125), (2, 0.125)] {
        let got = by_type[ty] as f64 / all;
        assert!((got - want).abs() < 0.01, "{by_type:?}");
    }
    assert!(rig.counter("ground_cover.drawn") > 0);
    assert!(rig.counter("ground_cover.mesh_drawn") > 0);
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

/// GPU milliseconds of `foliage.scatter` and `foliage.ground_cover` per frame over a dense
/// meadow at the default 80 m, at 1440p, with the camera moving at 300 km/h so chunks are
/// scattered every frame: the budget row (at most 1.2 ms, hard 2.0 ms). Two meadows (TERR-35):
/// all tufts, recorded under the budget row's name; and a quarter of the points as two meshes
/// (the scatter then includes the compaction, the ground cover the mesh draws), recorded as
/// `bench_ground_cover_meshes`, which no budget row names, for the reference run to read
/// against the same row. Each prints both passes' medians.
#[test]
#[ignore = "a benchmark"]
fn bench_ground_cover() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    const NAME: &str = "euc_terrain::bench_ground_cover";
    let Some(device) = Device::headless_for_test() else {
        println!("{NAME}: not measured: no GPU adapter");
        return;
    };
    let info = device.info();
    if info.is_software() {
        println!(
            "{NAME}: not measured: {} is a software rasteriser",
            info.name
        );
        return;
    }
    if device.caps().timestamp_period_ns <= 0.0 || !device.caps().timestamps_in_encoders {
        println!("{NAME}: not measured: no timestamps inside encoders");
        return;
    }
    for (meadow, name) in [
        (Meadow::Tufts, NAME.to_string()),
        (Meadow::Meshes, format!("{NAME}_meshes")),
    ] {
        let Some(mut rig) = meadow.rig() else {
            return;
        };
        rig.r.set_pass_timing(true);
        let (mut samples, mut scatter, mut cover) = (Vec::new(), Vec::new(), Vec::new());
        for f in 0..16 + euc_verify_harness::bench::sample_count() {
            // 300 km/h at 60 fps: 1.39 m a frame along X.
            let x = -200.0 + 1.39 * f as f64;
            let eye = at(x, 1.7, 0.0);
            let view = View::perspective(ViewId(0), eye, 1.2, 2560, 1440).looking_at(at(
                x + 30.0,
                0.0,
                0.0,
            ));
            rig.frame(&view, f as f32 / 60.0);
            if f >= 16
                && let Some((_, passes)) = rig.r.wait_pass_timings()
            {
                let pass_ms = |pass: &str| -> f64 {
                    passes
                        .iter()
                        .filter(|(name, _)| name.ends_with(&format!("/{pass}")))
                        .map(|(_, ms)| ms)
                        .sum()
                };
                let (s, c) = (pass_ms(SCATTER_PASS), pass_ms(GROUND_COVER_PASS));
                scatter.push(s);
                cover.push(c);
                samples.push(s + c);
            }
        }
        let median = |v: &[f64]| {
            let mut sorted = v.to_vec();
            sorted.sort_by(f64::total_cmp);
            sorted.get(sorted.len() / 2).copied().unwrap_or(f64::NAN)
        };
        println!(
            "{name} ({meadow:?}): {SCATTER_PASS} {:.3} ms, {GROUND_COVER_PASS} {:.3} ms (medians)",
            median(&scatter),
            median(&cover)
        );
        euc_verify_harness::bench::record(&name, "ms", &samples);
    }
}

// ---------- TERR-21: the material and shadows ----------

/// A Foliage material of one colour, whatever the stage's colour.
fn flat_colour_material(name: &str, colour: [f32; 4]) -> Material {
    let mut graph = MaterialGraph::new(MaterialDomain::Foliage);
    graph.parameters = vec![ParameterDecl::color("colour", colour)];
    let c = graph.add(NodeOp::Parameter {
        name: "colour".into(),
    });
    let rgb = graph.add(NodeOp::Swizzle { mask: "rgb".into() });
    graph.connect(c, "out", rgb, "x");
    graph.connect_output(rgb, "out", "base_color");
    Material::new(name, graph)
}

impl Rig {
    /// Adds `material` (unless the runtime has it) and an instance of it with `values`; waits
    /// for its pipelines.
    fn instance(
        &mut self,
        material: Material,
        instance: &str,
        values: &[(&str, ParameterValue)],
    ) -> MaterialId {
        let mut runtime = self.runtime.lock().unwrap();
        let name = material.name.clone();
        let _ = runtime.add_material(material);
        let mut desc = MaterialInstance::new(instance, &name);
        for (key, value) in values {
            desc = desc.with(*key, value.clone());
        }
        let id = runtime.add_instance(self.r.scene_mut(), desc).unwrap();
        runtime.wait_idle(Duration::from_secs(300));
        id
    }
}

fn is_red(p: &[u8; 4]) -> bool {
    p[0] > 200 && p[1] < 30 && p[2] < 30
}

fn near_view() -> View {
    View::perspective(ViewId(0), at(0.0, 6.0, 0.0), 1.2, SIZE, SIZE).looking_at(at(0.0, 0.0, 30.0))
}

#[test]
fn the_grass_material_shades_the_ground_cover() {
    let Some(mut rig) = Rig::new(
        flat_terrain(),
        &[ScatterRule::new(0, 4.0, 11)],
        vec![Some(green_draw(0.5))],
        &[(GROUND_COVER_DISTANCE, 40.0)],
        false,
    ) else {
        return;
    };
    let view = near_view();
    for _ in 0..10 {
        rig.frame(&view, 0.0);
    }
    // standard.foliage: the type's greens.
    let green = rig.albedo();
    let grass: Vec<bool> = green.iter().map(grassy).collect();
    let n = grass.iter().filter(|g| **g).count();
    assert!(n > 500, "{n} grass pixels");
    assert_eq!(green.iter().filter(|p| is_red(p)).count(), 0);
    // A red Foliage material: the same blades, red.
    let red = rig.instance(
        flat_colour_material("grass.flat", [1.0, 0.0, 0.0, 1.0]),
        "grass.red",
        &[],
    );
    rig.handle.set_material(Some(red));
    rig.frame(&view, 0.0);
    let shaded = rig.albedo();
    let reds: Vec<bool> = shaded.iter().map(is_red).collect();
    assert_eq!(reds, grass, "the red blades cover the green ones' pixels");
    assert_eq!(rig.counter("ground_cover.fallback"), 0);
    // A parameter reaches the blades at the next frame.
    rig.runtime
        .lock()
        .unwrap()
        .set_parameter(
            "grass.red",
            "colour",
            ParameterValue::Vec4([0.0, 0.0, 1.0, 1.0]),
        )
        .unwrap();
    rig.frame(&view, 0.0);
    let blue = rig.albedo();
    assert_eq!(
        blue.iter().filter(|p| p[2] > 200 && p[0] < 30).count(),
        n,
        "blue blades"
    );
    // An id of another domain draws nothing, and says so.
    let opaque = {
        let mut runtime = rig.runtime.lock().unwrap();
        runtime
            .add_material(euc_materials::standard_material(MaterialDomain::Surface))
            .unwrap();
        runtime
            .add_instance(
                rig.r.scene_mut(),
                MaterialInstance::new("wall", euc_materials::STANDARD_OPAQUE),
            )
            .unwrap()
    };
    rig.handle.set_material(Some(opaque));
    rig.frame(&view, 0.0);
    assert!(rig.counter("ground_cover.unshaded") > 0);
    assert_eq!(rig.albedo().iter().filter(|p| grassy(p)).count(), 0);
    // Back to standard.foliage: the greens again, pixel for pixel.
    rig.handle.set_material(None);
    rig.frame(&view, 0.0);
    assert_eq!(rig.albedo(), green);
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

const SHADOW: u32 = 256;
const SHADOW_EXTENT: f32 = 16.0;
const SHADOW_DEPTH_M: f32 = 200.0;

/// The main view: the eye 6 m over the origin, looking over the square (0..16, 0..16).
fn caster_view() -> View {
    View::perspective(ViewId(0), at(0.0, 6.0, 0.0), 1.2, SIZE, SIZE).looking_at(at(8.0, 0.0, 8.0))
}

/// A shadow view of the square (0..16, 0..16), the light slanting down so blades cast area.
fn shadow_view() -> View {
    let target = at(8.0, 0.0, 8.0);
    View::shadow(
        ViewId(1),
        target.offset(Vec3::new(-40.0, 80.0, -25.0)),
        SHADOW_EXTENT,
        SHADOW_DEPTH_M,
        SHADOW,
    )
    .looking_at(target)
}

impl Rig {
    /// The shadow view's covered texels (nothing but ground cover is drawn into it) as points
    /// on its plane in metres from its centre, after a few frames of the main and shadow views.
    /// Depth is left out: the shadow bias moves it, not the coverage.
    fn shadow_texels(&mut self, main: &View, shadow: &View) -> Vec<[f32; 2]> {
        for _ in 0..6 {
            self.r.extract(&self.world);
            self.r
                .render(&FrameInput {
                    views: &[main.clone(), shadow.clone()],
                    time: 0.0,
                })
                .expect("frame");
        }
        assert_eq!(self.r.device().take_validation_errors(), Vec::new());
        let data = self.r.capture(shadow.id).unwrap().to_f32().unwrap();
        let half = SHADOW_EXTENT / 2.0;
        data.iter()
            .enumerate()
            .filter(|(_, t)| t[0] > 0.0)
            .map(|(k, _)| {
                let (i, j) = ((k as u32 % SHADOW) as f32, (k as u32 / SHADOW) as f32);
                [
                    ((i + 0.5) / SHADOW as f32 * 2.0 - 1.0) * half,
                    (1.0 - (j + 0.5) / SHADOW as f32 * 2.0) * half,
                ]
            })
            .collect()
    }

    /// The CPU scatter's tufts (world x and z of each root) in the nine 64 m chunks around the
    /// origin's.
    fn tufts(&self, rules: &[ScatterRule]) -> Vec<[f64; 2]> {
        let g = grid();
        let rules = GroundCoverRules::new(42, &types(), rules).unwrap();
        let mut out = Vec::new();
        for (x, z) in [-56.0, 8.0, 72.0]
            .into_iter()
            .flat_map(|x| [-56.0, 8.0, 72.0].map(|z| (x, z)))
        {
            let chunk = GroundCoverChunk::containing(at(x, 0.0, z), &g);
            let tile = self.terrain().tile(chunk.cell(&g)).unwrap();
            let view = GroundCoverTile::new(tile, &g).unwrap();
            let mut found = Vec::new();
            scatter_ground_cover(&view, &rules, chunk, &g, &mut found);
            let corner = chunk.min_corner(&g).0;
            out.extend(found.iter().map(|i| {
                let o = i.offset_m();
                [corner.x + f64::from(o.x), corner.z + f64::from(o.z)]
            }));
        }
        out
    }
}

/// A tuft as the shadow view sees it: its root and its top (0.6 m up) on the view's plane, in
/// metres from the centre.
struct Shade {
    root: [f32; 2],
    top: [f32; 2],
}

fn shades(shadow: &View, origin: WorldPos, tufts: &[[f64; 2]]) -> Vec<Shade> {
    let vp = shadow.view_proj(origin);
    let half = SHADOW_EXTENT / 2.0;
    let on_plane = |x: f64, y: f64, z: f64| {
        let q = vp.project_point(at(x, y, z).relative_to(origin));
        [q.x * half, q.y * half]
    };
    tufts
        .iter()
        .map(|t| Shade {
            root: on_plane(t[0], 0.0, t[1]),
            top: on_plane(t[0], 0.6, t[1]),
        })
        .collect()
}

/// Distance in metres on the shadow plane from `p` to the segment `a`..`b`.
fn to_segment(p: [f32; 2], a: [f32; 2], b: [f32; 2]) -> f32 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (((p[0] - a[0]) * dx + (p[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    (p[0] - a[0] - t * dx).hypot(p[1] - a[1] - t * dy)
}

fn dist2(a: [f32; 2], b: [f32; 2]) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Whether a tuft's root lies in the shadow view's inner part, `margin` metres in from each
/// edge.
fn inside(shade: &Shade, margin: f32) -> bool {
    let half = SHADOW_EXTENT / 2.0 - margin;
    shade.root[0].abs() < half && shade.root[1].abs() < half
}

/// Blades 0.6 m tall (7 cm wide at the root, up to 11 cm from the tuft's centre).
fn caster(shadows: ShadowMode) -> GroundCoverTypeDraw {
    GroundCoverTypeDraw {
        shadows,
        ..green_draw(0.6)
    }
}

/// On the shadow plane: blades lie within this of their tuft's root-to-top segment (the
/// spread of 11 cm, half a blade's width and a texel).
const BLADE_REACH_M: f32 = 0.22;
/// A tuft casts when a covered texel lies this near its root's shadow.
const ROOT_REACH_M: f32 = 0.15;

#[test]
fn ground_cover_casts_shadows_where_its_tufts_stand() {
    let rules = [ScatterRule::new(0, 1.0, 13)];
    let Some(mut rig) = Rig::new(
        flat_terrain(),
        &rules,
        vec![Some(caster(ShadowMode::All))],
        &[(GROUND_COVER_DISTANCE, 40.0)],
        false,
    ) else {
        return;
    };
    let (main, shadow) = (caster_view(), shadow_view());
    let texels = rig.shadow_texels(&main, &shadow);
    let origin = rig.r.scene_mut().origin();
    let shades = shades(&shadow, origin, &rig.tufts(&rules));
    assert!(rig.counter("ground_cover.shadow_drawn") > 0);
    // Every covered texel is on some tuft's blades.
    assert!(texels.len() > 1000, "{} covered texels", texels.len());
    for p in &texels {
        let near = shades
            .iter()
            .map(|s| to_segment(*p, s.root, s.top))
            .fold(f32::MAX, f32::min);
        assert!(
            near < BLADE_REACH_M,
            "{p:?} is {near} m from every tuft's shadow"
        );
    }
    // Every tuft well inside the view casts at its root.
    let seen: Vec<&Shade> = shades.iter().filter(|s| inside(s, 1.0)).collect();
    assert!(seen.len() > 100, "{} tufts in view", seen.len());
    let cast = seen
        .iter()
        .filter(|s| texels.iter().any(|p| dist2(*p, s.root) < ROOT_REACH_M))
        .count();
    assert!(
        cast * 100 >= seen.len() * 95,
        "{cast} of {} tufts cast at their roots",
        seen.len()
    );
}

#[test]
fn near_shadows_end_at_the_shadow_distance() {
    let rules = [ScatterRule::new(0, 1.0, 13)];
    let Some(mut rig) = Rig::new(
        flat_terrain(),
        &rules,
        vec![Some(caster(ShadowMode::Near))],
        &[
            (GROUND_COVER_DISTANCE, 40.0),
            (GROUND_COVER_SHADOW_DISTANCE, 9.0),
        ],
        false,
    ) else {
        return;
    };
    let (main, shadow) = (caster_view(), shadow_view());
    let texels = rig.shadow_texels(&main, &shadow);
    let origin = rig.r.scene_mut().origin();
    let tufts = rig.tufts(&rules);
    let from_eye: Vec<f64> = tufts.iter().map(|t| t[0].hypot(t[1])).collect();
    let shades = shades(&shadow, origin, &tufts);
    // Covered texels only on tufts within 9 m of the camera (the eye is over the origin).
    assert!(texels.len() > 200, "{} covered texels", texels.len());
    for p in &texels {
        let near = shades
            .iter()
            .zip(&from_eye)
            .filter(|(_, d)| **d < 9.05)
            .map(|(s, _)| to_segment(*p, s.root, s.top))
            .fold(f32::MAX, f32::min);
        assert!(
            near < BLADE_REACH_M,
            "{p:?} casts from beyond the shadow distance"
        );
    }
    // Those within 8 m cast at their roots.
    let near: Vec<bool> = shades
        .iter()
        .zip(&from_eye)
        .filter(|(s, d)| **d < 8.0 && inside(s, 1.0))
        .map(|(s, _)| texels.iter().any(|p| dist2(*p, s.root) < ROOT_REACH_M))
        .collect();
    assert!(near.len() > 20, "{} near tufts in view", near.len());
    assert!(near.iter().filter(|c| **c).count() * 100 >= near.len() * 95);

    // A type that casts no shadow draws nothing into shadow views.
    let Some(mut none) = Rig::new(
        flat_terrain(),
        &rules,
        vec![Some(caster(ShadowMode::None))],
        &[(GROUND_COVER_DISTANCE, 40.0)],
        false,
    ) else {
        return;
    };
    assert!(none.shadow_texels(&main, &shadow).is_empty());
    assert_eq!(none.counter("ground_cover.shadow_drawn"), 0);
    assert!(none.counter("ground_cover.drawn") > 0);
}

#[test]
fn an_alpha_cut_material_draws_and_casts_nothing() {
    let rules = [ScatterRule::new(0, 1.0, 13)];
    let Some(mut rig) = Rig::new(
        flat_terrain(),
        &rules,
        vec![Some(caster(ShadowMode::All))],
        &[(GROUND_COVER_DISTANCE, 40.0)],
        false,
    ) else {
        return;
    };
    let (main, shadow) = (caster_view(), shadow_view());
    // standard.foliage with its cutoff over the mask's 1: every blade is cut.
    let cut = rig.instance(
        standard_foliage_material(),
        "grass.cut",
        &[("alpha_cutoff", ParameterValue::Float(2.0))],
    );
    rig.handle.set_material(Some(cut));
    assert!(rig.shadow_texels(&main, &shadow).is_empty());
    assert_eq!(rig.albedo().iter().filter(|p| grassy(p)).count(), 0);
    assert!(rig.counter("ground_cover.shadow_drawn") > 0 && rig.counter("ground_cover.drawn") > 0);
    // At the default cutoff the blades are back, in both views.
    rig.runtime
        .lock()
        .unwrap()
        .set_parameter("grass.cut", "alpha_cutoff", ParameterValue::Float(0.5))
        .unwrap();
    assert!(!rig.shadow_texels(&main, &shadow).is_empty());
    assert!(rig.albedo().iter().filter(|p| grassy(p)).count() > 50);
}

// ---------- TERR-22: ground cover drawn as meshes ----------

/// A 0.2 m pyramid on a 0.3 m square.
fn pyramid() -> GroundCoverMesh {
    GroundCoverMesh {
        positions: vec![
            [-0.15, 0.0, -0.15],
            [0.15, 0.0, -0.15],
            [0.15, 0.0, 0.15],
            [-0.15, 0.0, 0.15],
            [0.0, 0.2, 0.0],
        ],
        indices: vec![0, 1, 4, 1, 2, 4, 2, 3, 4, 3, 0, 4],
        ..GroundCoverMesh::default()
    }
}

/// Half the side of [`plate`].
const PLATE_HALF_M: f32 = 0.2;
const PLATE_Y_M: f32 = 0.05;

/// A flat square 0.4 m wide, 5 cm over the ground.
fn plate() -> GroundCoverMesh {
    let (h, y) = (PLATE_HALF_M, PLATE_Y_M);
    GroundCoverMesh {
        positions: vec![[-h, y, -h], [h, y, -h], [h, y, h], [-h, y, h]],
        normals: vec![[0.0, 1.0, 0.0]; 4],
        uv0: vec![[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
        indices: vec![0, 1, 2, 0, 2, 3],
        ..GroundCoverMesh::default()
    }
}

/// Mesh `mesh` for `types()[ty]`, coloured `colour`, still in any wind.
fn mesh_draw(ty: usize, mesh: u16, colour: [f32; 3]) -> GroundCoverTypeDraw {
    GroundCoverTypeDraw {
        base_colour: colour,
        tip_colour: colour,
        stiffness_m_s: f32::INFINITY,
        ..GroundCoverTypeDraw::mesh(&types()[ty], mesh)
    }
}

#[test]
fn the_compaction_sorts_each_chunks_mesh_instances_by_type() {
    // Grass as tufts, flowers as pyramids, trees left to the cook.
    let rules = mixed_rules();
    let Some(mut rig) = Rig::with_meshes(
        hilly_terrain(),
        &rules,
        vec![Some(green_draw(0.5)), Some(mesh_draw(1, 0, [1.0; 3]))],
        vec![pyramid()],
        &[(GROUND_COVER_DISTANCE, 120.0)],
        false,
    ) else {
        return;
    };
    let cpu_rules = GroundCoverRules::new(42, &types(), &rules).unwrap();
    for _ in 0..24 {
        rig.frame(&sky_view(at(64.0, 60.0, 64.0)), 0.0);
    }
    // What grows is unchanged: every chunk equals the CPU twin.
    let chunks = rig.check_against_cpu(&cpu_rules);
    assert!(chunks.len() > 20, "{} chunks", chunks.len());
    let g = grid();
    let (mut flowers, mut grass) = (0, 0);
    for chunk in chunks {
        let tile = rig.terrain().tile(chunk.cell(&g)).unwrap();
        let mut cpu = Vec::new();
        scatter_ground_cover(
            &GroundCoverTile::new(tile, &g).unwrap(),
            &cpu_rules,
            chunk,
            &g,
            &mut cpu,
        );
        cpu.sort_unstable();
        let want: Vec<_> = cpu
            .iter()
            .filter(|i| i.type_index() == 1)
            .copied()
            .collect();
        grass += cpu.len() - want.len();
        let lists = rig
            .handle
            .read_mesh_instances(rig.r.device(), chunk)
            .expect("mesh lists");
        assert_eq!(lists.len(), 1, "one mesh type");
        assert_eq!(lists[0].0, 1);
        assert!(
            lists[0].1 == want,
            "{chunk:?}: the flowers' list differs from the CPU's"
        );
        flowers += want.len();
    }
    assert!(
        flowers > 1000 && grass > 10_000,
        "{flowers} flowers, {grass} grass"
    );
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

impl Rig {
    /// The CPU scatter's instances (type, world x and z) in the nine 64 m chunks around the
    /// origin's.
    fn plants(&self, rules: &[ScatterRule]) -> Vec<(u16, [f64; 2])> {
        let g = grid();
        let rules = GroundCoverRules::new(42, &types(), rules).unwrap();
        let mut out = Vec::new();
        for (x, z) in [-56.0, 8.0, 72.0]
            .into_iter()
            .flat_map(|x| [-56.0, 8.0, 72.0].map(|z| (x, z)))
        {
            let chunk = GroundCoverChunk::containing(at(x, 0.0, z), &g);
            let tile = self.terrain().tile(chunk.cell(&g)).unwrap();
            let mut found = Vec::new();
            scatter_ground_cover(
                &GroundCoverTile::new(tile, &g).unwrap(),
                &rules,
                chunk,
                &g,
                &mut found,
            );
            let corner = chunk.min_corner(&g).0;
            out.extend(found.iter().map(|i| {
                let o = i.offset_m();
                (
                    i.type_index(),
                    [corner.x + f64::from(o.x), corner.z + f64::from(o.z)],
                )
            }));
        }
        out
    }

    /// The world (x, z) where each pixel of `view` that `keep` accepts meets the plane
    /// `y = PLATE_Y_M`.
    fn pixels_on_plates(&mut self, view: &View, keep: &dyn Fn(&[u8; 4]) -> bool) -> Vec<[f64; 2]> {
        let albedo = self.albedo();
        let origin = self.r.scene_mut().origin();
        let inv = view.view_proj(origin).inverse().expect("invertible");
        let mut out = Vec::new();
        for y in 0..SIZE {
            for x in 0..SIZE {
                if !keep(&albedo[(y * SIZE + x) as usize]) {
                    continue;
                }
                let ndc = [
                    (x as f32 + 0.5) / SIZE as f32 * 2.0 - 1.0,
                    1.0 - (y as f32 + 0.5) / SIZE as f32 * 2.0,
                ];
                let a = inv.project_point(Vec3::new(ndc[0], ndc[1], 1.0));
                let b = inv.project_point(Vec3::new(ndc[0], ndc[1], 0.5));
                let dir = b - a;
                let plane = (f64::from(PLATE_Y_M) - origin.0.y) as f32;
                let t = (plane - a.y) / dir.y;
                let hit = a + dir * t;
                out.push([f64::from(hit.x) + origin.0.x, f64::from(hit.z) + origin.0.z]);
            }
        }
        out
    }
}

/// Looking straight down at the origin from 8 m.
fn plate_view() -> View {
    View::perspective(ViewId(0), at(0.0, 8.0, 0.0), 1.2, SIZE, SIZE).looking_at(at(0.0, 0.0, 0.01))
}

/// The nearest plant of `ty` to `p`, in metres.
fn nearest(plants: &[(u16, [f64; 2])], ty: u16, p: [f64; 2]) -> f64 {
    plants
        .iter()
        .filter(|(t, _)| *t == ty)
        .map(|(_, q)| (q[0] - p[0]).hypot(q[1] - p[1]))
        .fold(f64::MAX, f64::min)
}

/// A pixel on a plate lies within its half-diagonal (0.28 m, 0.34 m at type 0's largest scale
/// of 1.2) and a pixel's width (9 cm at 8 m) of the plant.
const ON_PLATE_M: f64 = 0.45;

#[test]
fn mesh_ground_cover_draws_where_the_scatter_put_it() {
    let rules = [ScatterRule::new(1, 0.4, 17)];
    let Some(mut rig) = Rig::with_meshes(
        flat_terrain(),
        &rules,
        vec![None, Some(mesh_draw(1, 0, [1.0, 0.0, 0.0]))],
        vec![plate()],
        &[(GROUND_COVER_DISTANCE, 40.0)],
        false,
    ) else {
        return;
    };
    let view = plate_view();
    for _ in 0..10 {
        rig.frame(&view, 0.0);
    }
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
    assert!(rig.counter("ground_cover.mesh_drawn") > 0);
    let plants = rig.plants(&rules);
    let red = rig.pixels_on_plates(&view, &|p: &[u8; 4]| is_red(p));
    assert!(red.len() > 300, "{} red pixels", red.len());
    for p in &red {
        let d = nearest(&plants, 1, *p);
        assert!(d < ON_PLATE_M, "{p:?} is {d} m from every plate");
    }
    // Every plate well inside the view covers pixels at its centre.
    let seen: Vec<[f64; 2]> = plants
        .iter()
        .filter(|(_, q)| q[0].abs() < 4.0 && q[1].abs() < 4.0)
        .map(|(_, q)| *q)
        .collect();
    assert!(seen.len() > 10, "{} plates in view", seen.len());
    let drawn = seen
        .iter()
        .filter(|q| red.iter().any(|p| (p[0] - q[0]).hypot(p[1] - q[1]) < 0.12))
        .count();
    assert!(
        drawn * 100 >= seen.len() * 95,
        "{drawn} of {} plates drawn",
        seen.len()
    );
}

fn is_blue(p: &[u8; 4]) -> bool {
    p[2] > 200 && p[0] < 30 && p[1] < 30
}

fn is_white(p: &[u8; 4]) -> bool {
    p[0] > 180 && p[1] > 180 && p[2] > 180
}

#[test]
fn each_mesh_type_draws_with_its_own_material() {
    let rules = [ScatterRule::new(0, 0.3, 21), ScatterRule::new(1, 0.3, 22)];
    let Some(mut rig) = Rig::with_meshes(
        flat_terrain(),
        &rules,
        vec![
            Some(mesh_draw(0, 0, [1.0; 3])),
            Some(mesh_draw(1, 0, [1.0; 3])),
        ],
        vec![plate()],
        &[(GROUND_COVER_DISTANCE, 40.0)],
        false,
    ) else {
        return;
    };
    let view = plate_view();
    let plants = rig.plants(&rules);
    let on = |rig: &mut Rig, keep: &dyn Fn(&[u8; 4]) -> bool, ty: u16| -> usize {
        rig.frame(&view, 0.0);
        let pixels = rig.pixels_on_plates(&view, keep);
        for p in &pixels {
            assert!(
                nearest(&plants, ty, *p) < ON_PLATE_M,
                "{p:?} is off type {ty}'s plates"
            );
        }
        pixels.len()
    };
    for _ in 0..10 {
        rig.frame(&view, 0.0);
    }
    // standard.foliage: white plates of both types.
    let white = rig.pixels_on_plates(&view, &is_white).len();
    assert!(white > 300, "{white} white pixels");
    let red = rig.instance(
        flat_colour_material("plate.flat", [1.0, 0.0, 0.0, 1.0]),
        "plate.red",
        &[],
    );
    let blue = rig.instance(
        flat_colour_material("plate.flat", [1.0, 0.0, 0.0, 1.0]),
        "plate.blue",
        &[("colour", ParameterValue::Vec4([0.0, 0.0, 1.0, 1.0]))],
    );
    rig.handle.set_type_material(0, Some(red));
    rig.handle.set_type_material(1, Some(blue));
    assert_eq!(rig.handle.type_material(1), Some(blue));
    let reds = on(&mut rig, &is_red, 0);
    let blues = on(&mut rig, &is_blue, 1);
    assert!(reds > 100 && blues > 100, "{reds} red, {blues} blue pixels");
    // Cleared: type 1 falls back to the ground cover's material, standard.foliage here...
    rig.handle.set_type_material(1, None);
    assert_eq!(on(&mut rig, &is_blue, 1), 0);
    assert!(on(&mut rig, &is_white, 1) > 100);
    assert_eq!(on(&mut rig, &is_red, 0), reds);
    // ...or the one the handle names.
    rig.handle.set_material(Some(blue));
    assert_eq!(on(&mut rig, &is_blue, 1), blues);
    assert_eq!(on(&mut rig, &is_red, 0), reds);
    assert_eq!(rig.counter("ground_cover.fallback"), 0);
    assert_eq!(rig.r.device().take_validation_errors(), Vec::new());
}

#[test]
fn mesh_ground_cover_casts_shadows_by_its_shadow_mode() {
    let rules = [ScatterRule::new(1, 1.0, 13)];
    let caster_mesh = |shadows| {
        Some(GroundCoverTypeDraw {
            shadows,
            ..mesh_draw(1, 0, [1.0; 3])
        })
    };
    let Some(mut rig) = Rig::with_meshes(
        flat_terrain(),
        &rules,
        vec![None, caster_mesh(ShadowMode::All)],
        vec![pyramid()],
        &[(GROUND_COVER_DISTANCE, 40.0)],
        false,
    ) else {
        return;
    };
    let (main, shadow) = (caster_view(), shadow_view());
    let texels = rig.shadow_texels(&main, &shadow);
    let origin = rig.r.scene_mut().origin();
    let roots: Vec<[f64; 2]> = rig.plants(&rules).into_iter().map(|(_, q)| q).collect();
    let shades = shades(&shadow, origin, &roots);
    assert!(rig.counter("ground_cover.shadow_drawn") > 0);
    // Every covered texel is on some pyramid (0.2 m tall, 0.21 m from its axis).
    assert!(texels.len() > 300, "{} covered texels", texels.len());
    for p in &texels {
        let near = shades
            .iter()
            .map(|s| to_segment(*p, s.root, s.top))
            .fold(f32::MAX, f32::min);
        assert!(near < 0.3, "{p:?} is {near} m from every pyramid's shadow");
    }
    // Every pyramid well inside the view casts at its root.
    let seen: Vec<&Shade> = shades.iter().filter(|s| inside(s, 1.0)).collect();
    assert!(seen.len() > 100, "{} pyramids in view", seen.len());
    let cast = seen
        .iter()
        .filter(|s| texels.iter().any(|p| dist2(*p, s.root) < ROOT_REACH_M))
        .count();
    assert!(
        cast * 100 >= seen.len() * 95,
        "{cast} of {} pyramids cast",
        seen.len()
    );

    // A mesh type that casts no shadow draws nothing into shadow views, but is drawn.
    let Some(mut none) = Rig::with_meshes(
        flat_terrain(),
        &rules,
        vec![None, caster_mesh(ShadowMode::None)],
        vec![pyramid()],
        &[(GROUND_COVER_DISTANCE, 40.0)],
        false,
    ) else {
        return;
    };
    assert!(none.shadow_texels(&main, &shadow).is_empty());
    assert_eq!(none.counter("ground_cover.shadow_drawn"), 0);
    assert!(none.counter("ground_cover.mesh_drawn") > 0);
}
