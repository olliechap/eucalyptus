//! GPU tests of ground cover (TERR-09) on whatever adapter is present (lavapipe in CI). They
//! return early without an adapter.
//!
//! The scatter is checked on numbers: every chunk the GPU scattered equals the CPU twin's,
//! bit for bit, and the determinism gate's scene (integer ground, a road, every kind of rule)
//! scatters to a fixed checksum, so a run on any adapter compares with every other (TERR-19).
//! `bench_ground_cover` (GPU time on hardware) is ignored. The draw is checked on the G-buffer's albedo: grass where it should be near,
//! none past the distance, and leaning with the wind.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use euc_ecs::{World, WorldDesc};
use euc_materials::{MaterialFeature, MaterialRuntime, MaterialSettings, SharedRuntime};
use euc_math::{DVec3, OctNormal16, Vec3, WorldPos};
use euc_reflect::settings::SettingValue;
use euc_renderer::{
    BuildContext, FrameInput, InsertionPoint, PassKind, PrepareContext, RenderError, RenderFeature,
    RenderGraph, Renderer, RendererDesc, TextureRead, View, ViewId, GBUFFER_ALBEDO,
};
use euc_rhi::{
    Device, Format, Texture, TextureDesc, TextureDimension, TextureRegion, TextureUsage,
};
use euc_terrain::{
    scatter_ground_cover, DensityCurve, FoliageTier, FoliageType, GroundCoverChunk,
    GroundCoverRules, GroundCoverSpline, GroundCoverSplines, GroundCoverTile, HeightfieldTile,
    ScatterNoise, ScatterRule, SplineKind, Terrain, TerrainLayerId, TileParts,
};
use euc_terrain_render::{
    GroundCoverFeature, GroundCoverHandle, GroundCoverTypeDraw, GroundCoverWind, GroundWindVolume,
    LodConfig, TerrainDebugView, TerrainFeature, TerrainRenderConfig, GROUND_COVER_DENSITY,
    GROUND_COVER_DISTANCE, GROUND_COVER_PASS, MAX_SCATTERS_PER_FRAME, SCATTER_PASS,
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
            ..FoliageType::new("grass", FoliageTier::GroundCover, 0.25)
        },
        FoliageType::new("flowers", FoliageTier::GroundCover, 0.25),
        FoliageType::new("tree", FoliageTier::Persistent, 4.0),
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
    }
}

struct Rig {
    r: Renderer,
    world: World,
    handle: GroundCoverHandle,
    grab: Arc<Mutex<Option<Texture>>>,
    _runtime: Option<SharedRuntime>,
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
        let device = Device::headless().ok()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        let mut runtime = None;
        if draw_ground {
            let shared = MaterialRuntime::new(&device, MaterialSettings::default())
                .expect("materials")
                .shared();
            r.add_feature(Box::new(MaterialFeature::new(shared.clone())))
                .expect("materials");
            let ground = TerrainFeature::new(
                shared.clone(),
                TerrainRenderConfig {
                    pool_slots: 32,
                    lod: LodConfig::new(&[300.0, 600.0], 0.3).unwrap(),
                    debug_view: TerrainDebugView::Off,
                    layer_map_size: 64,
                },
            );
            r.add_feature(Box::new(ground)).expect("terrain");
            runtime = Some(shared);
        }
        let rules = GroundCoverRules::new(42, &types(), rules).unwrap();
        let mut feature = GroundCoverFeature::new(grid(), rules, draw).unwrap();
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
        if let Some(runtime) = &runtime {
            runtime.lock().unwrap().wait_idle(Duration::from_secs(300));
        }
        Some(Rig {
            r,
            world,
            handle,
            grab,
            _runtime: runtime,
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

/// GPU milliseconds of `foliage.scatter` and `foliage.ground_cover` per frame over a dense
/// meadow at the default 80 m, at 1440p, with the camera moving at 300 km/h so chunks are
/// scattered every frame: the budget row (at most 1.2 ms, hard 2.0 ms).
#[test]
#[ignore = "a benchmark"]
fn bench_ground_cover() {
    const NAME: &str = "euc_terrain::bench_ground_cover";
    let Ok(device) = Device::headless() else {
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
    // The densest meadow: every point of the point tile grows a tuft.
    let mut terrain = Terrain::new(grid());
    for cz in 4..12 {
        for cx in 4..12 {
            terrain
                .insert_tile(tile(cx, cz, &|_, _| 0.0, &|_, _| 1.0, &|_, _| false))
                .unwrap();
        }
    }
    let Some(mut rig) = Rig::new(
        terrain,
        &[ScatterRule::new(0, 4.0, 11)],
        vec![Some(green_draw(0.5))],
        &[],
        true,
    ) else {
        return;
    };
    rig.r.set_pass_timing(true);
    let mut samples = Vec::new();
    for f in 0..16 + euc_verify_harness::bench::sample_count() {
        // 300 km/h at 60 fps: 1.39 m a frame along X.
        let x = -200.0 + 1.39 * f as f64;
        let eye = at(x, 1.7, 0.0);
        let view =
            View::perspective(ViewId(0), eye, 1.2, 2560, 1440).looking_at(at(x + 30.0, 0.0, 0.0));
        rig.frame(&view, f as f32 / 60.0);
        if f >= 16
            && let Some((_, passes)) = rig.r.wait_pass_timings()
        {
            let ms: f64 = passes
                .iter()
                .filter(|(name, _)| {
                    name.ends_with(&format!("/{SCATTER_PASS}"))
                        || name.ends_with(&format!("/{GROUND_COVER_PASS}"))
                })
                .map(|(_, ms)| ms)
                .sum();
            samples.push(ms);
        }
    }
    euc_verify_harness::bench::record(NAME, "ms", &samples);
}
