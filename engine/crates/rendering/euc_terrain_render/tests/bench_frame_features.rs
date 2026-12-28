//! `bench_frame_features` (REND-53): heap allocations per frame of the deferred pipeline with
//! the shipped 3D features on (materials, lighting with the sun's shadows, the sky and fog,
//! particles, post, terrain and its ground cover), once frames repeat, counted by phase of
//! [`Renderer::render`] through the renderer's `euc.render.*` profiler zones. It lives here
//! because this crate's tests may link every feature crate; `euc_renderer`'s own
//! `bench_frame_steady_state` measures the deferred frame alone.
//!
//! Its own test binary without libtest's harness, so nothing else allocates on another thread
//! while the counting allocator counts. The renderer records on the calling thread and every
//! frame waits for the GPU before the next.
//!
//! The hard limits:
//! - Every executor binds through [`euc_renderer::PassContext::bind`]: no bind group is made once
//!   frames repeat and none falls back to a transient one ([`euc_renderer::BindGroupCache`]'s
//!   counts), and no feature crate's pass executor calls `CommandEncoder::bind_transient`
//!   ([`executors_bind_kept_groups`] reads their sources; what is left is named there, with
//!   why).
//! - `euc.render.build`, `euc.render.compile` and `euc.render.record` allocate the same number
//!   of times on each of the frames: no list grows and nothing is rebuilt from time to time.
//! - Every zone stays within its figure in [`LIMITS`], measured on lavapipe in debug and in
//!   `--release`, which count the same figures (REND-56, on wgpu 31 with TERR-06's virtual
//!   texture composing in the scene).
//!   What is left is the features' own: their boxed setups and executors (the graph's closure
//!   shape), executors building `BindGroupDesc`s and uniform bytes each frame, and their GPU
//!   timers; and `wgpu`'s recording, `CommandEncoder::finish` and submit. REND-57 owns them.
//!
//! The figures each zone allocates are printed. Run it optimised by hand with
//! `cargo test --release -p euc_terrain_render --test bench_frame_features`.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use euc_ecs::{World, WorldDesc};
use euc_env_render::EnvironmentFeature;
use euc_kernel::{JobSystem, ProfilerHooks};
use euc_lighting::{LightDesc, LightingFeature, SkyLight};
use euc_materials::{MaterialFeature, MaterialRuntime, MaterialSettings};
use euc_math::{DVec3, OctNormal16, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_post::PostFeature;
use euc_renderer::{FrameInput, Renderer, RendererDesc, View, ViewId};
use euc_rhi::Device;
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

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const WARM_FRAMES: u32 = 40;
const FRAMES: usize = 60;
const SIZE: (u32, u32) = (160, 96);
const ZONES: [&str; 6] = [
    "euc.render.prepare",
    "euc.render.build",
    "euc.render.compile",
    "euc.render.execute",
    "euc.render.record",
    "euc.render.submit",
];
const BUILD: usize = 1;
const COMPILE: usize = 2;
const RECORD: usize = 4;
/// The most allocations each zone may make in a frame, in [`ZONES`]' order: the figures
/// measured in debug and in `--release`, which agree (REND-56; TERR-06's composing passes add
/// prepare's 21st and build's 269th to 272nd). Submit's range is the RHI's breadcrumb ring filling and
/// `wgpu`'s retiring, which vary from frame to frame.
const LIMITS: [u64; ZONES.len()] = [21, 272, 67, 1113, 604, 118];

/// Source files under `crates/` that still call `bind_transient`, and why none of them is a
/// pass executor of a steady frame. Each is recorded outside a render graph frame.
const TRANSIENT_ALLOWED: [(&str, &str); 8] = [
    (
        "rendering/euc_renderer/src/bind_cache.rs",
        "the kept-group cache's own fallback for binding arrays, and `Recorder` on a bare encoder",
    ),
    (
        "rendering/euc_lighting/src/runtime_captures.rs",
        "`gpu_bc6h_encode_nudging`, the encode tool's own submit",
    ),
    (
        "rendering/euc_env_render/src/atmosphere_gpu.rs",
        "the transmittance and multi-scatter tables, baked in their own submit when the medium moves",
    ),
    (
        "rendering/euc_env_render/src/clouds_gpu.rs",
        "the noise bake and the cloud shadow map: prepare-time submits of their own",
    ),
    (
        "rendering/euc_env_render/src/wind_gpu.rs",
        "the GPU wind volume: a prepare-time submit of its own",
    ),
    (
        "rendering/euc_terrain_render/src/ground_cover.rs",
        "the scatter and the interaction field: prepare-time submits of their own",
    ),
    (
        "rendering/euc_iso/",
        "the isometric renderer's own submits, outside the render graph",
    ),
    (
        "rendering/euc_rhi",
        "the RHI itself",
    ),
];

fn allocations() -> u64 {
    GLOBAL.report().allocations
}

/// Allocations inside each zone (inclusive of zones nested in it), summed until taken.
#[derive(Default)]
struct ZoneCounts {
    totals: [AtomicU64; ZONES.len()],
    /// Open zones: which and the count when it opened. Fixed, so the hooks never allocate.
    open: Mutex<([(usize, u64); 8], usize)>,
}

impl ZoneCounts {
    fn take(&self) -> [u64; ZONES.len()] {
        std::array::from_fn(|i| self.totals[i].swap(0, Ordering::Relaxed))
    }
}

impl ProfilerHooks for ZoneCounts {
    fn zone_begin(&self, name: &'static str) {
        let now = allocations();
        let index = ZONES.iter().position(|z| *z == name).unwrap_or(usize::MAX);
        let mut open = self.open.lock().unwrap();
        let depth = open.1;
        open.0[depth] = (index, now);
        open.1 += 1;
    }

    fn zone_end(&self, _name: &'static str) {
        let now = allocations();
        let mut open = self.open.lock().unwrap();
        open.1 -= 1;
        let (index, start) = open.0[open.1];
        if let Some(total) = self.totals.get(index) {
            total.fetch_add(now - start, Ordering::Relaxed);
        }
    }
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

/// Every feature crate's source under `crates/`: a `bind_transient` call outside
/// [`TRANSIENT_ALLOWED`] is an executor that makes a bind group on every frame.
fn executors_bind_kept_groups(crates: &Path) {
    fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("read dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    for group in ["rendering", "gameplay"] {
        for krate in std::fs::read_dir(crates.join(group)).expect("crates") {
            let src = krate.expect("crate").path().join("src");
            if src.is_dir() {
                walk(&src, &mut files);
            }
        }
    }
    let mut offenders = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).expect("source");
        let calls = text
            .lines()
            .filter(|l| l.contains("bind_transient(") && !l.trim_start().starts_with("//"))
            .count();
        let name = file
            .strip_prefix(crates)
            .expect("under crates")
            .to_string_lossy()
            .replace('\\', "/");
        if calls > 0 && !TRANSIENT_ALLOWED.iter().any(|(p, _)| name.starts_with(p)) {
            offenders.push(format!("{name} ({calls})"));
        }
    }
    assert!(
        offenders.is_empty(),
        "pass executors bind through PassContext::bind, not bind_transient: {offenders:?}"
    );
}

fn main() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let crates = crates.canonicalize().expect("crates folder");
    executors_bind_kept_groups(&crates);
    let Some(device) = Device::headless_for_test() else {
        println!("bench_frame_features: no adapter, skipped");
        return;
    };
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let runtime = MaterialRuntime::new(&device, MaterialSettings::default())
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
    let terrain_feature = TerrainFeature::new(
        runtime.clone(),
        TerrainRenderConfig {
            pool_slots: 32,
            lod: LodConfig::new(&[300.0, 600.0], 0.3).unwrap(),
            debug_view: TerrainDebugView::Off,
            layer_map_size: 64,
            ..TerrainRenderConfig::default()
        },
    );
    r.add_feature(Box::new(terrain_feature)).expect("terrain");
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
    let counts = Arc::new(ZoneCounts::default());
    let jobs = Arc::new(JobSystem::new(0));
    jobs.set_profiler(counts.clone());
    r.set_jobs(Some(jobs));

    // A fountain that keeps the same number of particles alive: a steady rate, a fixed life.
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
    let view = View::perspective(ViewId(0), at(0.0, 4.0, -12.0), 1.0, SIZE.0, SIZE.1)
        .looking_at(at(0.0, 0.0, 0.0));
    let views = [view];
    let mut frame = 0u32;
    let mut render = |r: &mut Renderer| {
        r.extract(&world);
        r.render(&FrameInput {
            views: &views,
            time: frame as f32 / 60.0,
        })
        .expect("frame");
        device.wait_idle().expect("idle");
        frame += 1;
    };
    render(&mut r);
    runtime.lock().unwrap().wait_idle(Duration::from_secs(300));
    for _ in 0..WARM_FRAMES {
        render(&mut r);
    }
    let passes = r.last_report().passes.clone();
    for wanted in [
        "lighting.",
        "env.",
        "vfx.",
        "post.",
        "terrain.",
        "ground_cover",
    ] {
        assert!(
            passes.iter().any(|p| p.contains(wanted)),
            "a {wanted} pass runs: {passes:?}"
        );
    }
    counts.take();
    let made = r.pool().bind_groups().stats();
    let mut frames = Vec::with_capacity(FRAMES);
    let mut totals = Vec::with_capacity(FRAMES);
    for _ in 0..FRAMES {
        let before = allocations();
        render(&mut r);
        totals.push(allocations() - before);
        frames.push(counts.take());
    }
    println!(
        "bench_frame_features: {FRAMES} frames after {WARM_FRAMES}, {} passes",
        passes.len()
    );
    println!("  allocations a frame, by zone (record is inside execute), fewest..most:");
    let range = |of: &dyn Fn(usize) -> u64| {
        let all = (0..FRAMES).map(of);
        (all.clone().min().unwrap_or(0), all.max().unwrap_or(0))
    };
    for (i, zone) in ZONES.iter().enumerate() {
        let (low, high) = range(&|f| frames[f][i]);
        println!("    {zone:<22} {low}..{high}");
    }
    let (low, high) = range(&|f| totals[f]);
    println!("    {:<22} {low}..{high}", "whole frame");
    let stats = r.pool().bind_groups().stats();
    println!(
        "  kept bind groups: {} live, {} created, {} hits, {} transient",
        stats.live, stats.created, stats.hits, stats.transient
    );
    if std::env::var_os("EUC_BENCH_FRAMES").is_some() {
        for (frame, zones) in frames.iter().enumerate() {
            println!("    frame {frame}: {zones:?}");
        }
    }
    let errors = device.take_validation_errors();
    assert!(errors.is_empty(), "{errors:?}");
    assert!(stats.hits > 0, "executors bind kept groups");
    assert_eq!(
        stats.created, made.created,
        "no bind group is made once frames repeat"
    );
    assert_eq!(stats.transient, 0, "no group fell back to a transient one");
    for (frame, zones) in frames.iter().enumerate() {
        for zone in [BUILD, COMPILE, RECORD] {
            assert_eq!(
                zones[zone], frames[0][zone],
                "frame {frame}: {} allocated a different number of times",
                ZONES[zone]
            );
        }
        for (zone, (&count, &limit)) in zones.iter().zip(&LIMITS).enumerate() {
            assert!(
                count <= limit,
                "frame {frame}: {} allocated {count} times, over its {limit}",
                ZONES[zone]
            );
        }
    }
}
