//! `bench_frame_steady_state` (REND-30): heap allocations per frame of the deferred pipeline
//! with translucent instances, once frames repeat, counted by phase of [`Renderer::render`]
//! through the renderer's `euc.render.*` profiler zones.
//!
//! Its own test binary without libtest's harness, so nothing else allocates on another thread
//! while the counting allocator counts. The renderer records on the calling thread (a job system
//! without workers carries the zones), and every frame waits for the GPU before the next, so a
//! driver thread finishing the last frame does not count against this one.
//!
//! The hard limits:
//! - `euc.render.build`, `euc.render.compile` and `euc.render.record` allocate the same number
//!   of times on each of the 100 frames: no list grows and nothing is rebuilt from time to time.
//!   (The zones that upload and submit vary by a few allocations from frame to frame with the
//!   backend's own retiring of staging and submitted work.)
//! - No bind group is made during them: every executor binds groups kept across frames
//!   ([`euc_renderer::BindGroupCache`]), and none falls back to a transient group.
//! - Every zone stays within its figure in [`LIMITS`], measured on lavapipe in debug, the larger
//!   build (REND-53). The figures, and what is left in each:
//!   - prepare 85 (13 in release): the RHI's staging writes for the scene and view uniforms;
//!     the rest of debug's are `wgpu`'s debug-build bookkeeping.
//!   - build 14 (6 in release): the graph's closure shape, a boxed setup per pass, and the
//!     translucent queue's setup box. The graph's lists and names are last frame's
//!     ([`euc_renderer::RenderGraph::reusing`]).
//!   - compile 22: a boxed executor per pass, the passes' colour target lists, the frame's
//!     origin and executor lists, and the [`euc_renderer::FrameReport`] the frame returns by
//!     value, whose pass names are new strings each frame. The schedule, its alias report and
//!     its dump are the cache's (REND-11).
//!   - record 33: all `wgpu`'s, for each render pass: its attachment lists, the label's copy,
//!     the boxed pass and the growth of its fresh command list (RHI-32's trace). Removing them
//!     needs `wgpu` to keep a pass's lists across passes, or the native backends.
//!   - execute 138, record included: `wgpu`'s `CommandEncoder::finish` (about 60), the
//!     encoder's creation and debug groups, and the graph's own per-frame execution: the
//!     resolved handle maps, each pass's barrier list, the recorded names
//!     ([`euc_renderer::ExecutedGraph::recorded`]) and the exported map.
//!   - submit 75..85 (47..57 in release): the RHI's submit, its staging and breadcrumbs, and
//!     the backend's retiring of finished work, which varies from frame to frame; its limit
//!     leaves that range room.
//!
//! The graph's schedule is reused from REND-11's topology cache, which every measured frame
//! must hit. Run it optimised by hand with
//! `cargo test --release -p euc_renderer --test bench_frame_steady_state`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use euc_kernel::{JobSystem, ProfilerHooks};
use euc_math::{DVec3, Quat, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_renderer::{
    FrameInput, InstanceDesc, MaterialParams, MeshData, Renderer, RendererDesc, View, ViewId,
    FLAG_CAST_SHADOW, MATERIAL_FLAG_TRANSLUCENT, MATERIAL_FLAG_TWO_SIDED,
};
use euc_rhi::Device;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const WARM_FRAMES: u32 = 20;
const FRAMES: usize = 100;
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
/// measured in debug (REND-53; the module docs say what is left in each). Record's are all
/// `wgpu`'s (RHI-32; 171 before): a `wgpu` upgrade that changes a figure moves it with a new
/// trace.
const LIMITS: [u64; ZONES.len()] = [85, 14, 22, 138, 33, 95];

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

/// 96 boxes: opaque ones, one-sided glass in two materials and two-sided glass, so the
/// translucent pass sorts, batches and draws back faces.
fn scene(r: &mut Renderer, device: &Device) {
    let scene = r.scene_mut();
    let mesh = scene
        .meshes_mut()
        .upload(device, &MeshData::cube(0.5))
        .unwrap();
    let geometry = scene.meshes_mut().single(mesh).unwrap();
    let opaque = scene.add_material(MaterialParams::default());
    let glass = |scene: &mut euc_renderer::GpuScene, base: [f32; 4], flags: u32| {
        let material = scene.add_material(MaterialParams {
            base_color: base,
            ..MaterialParams::default()
        });
        scene.set_material_flags(material, flags).unwrap();
        material
    };
    let materials = [
        opaque,
        glass(scene, [0.2, 0.5, 0.9, 0.4], MATERIAL_FLAG_TRANSLUCENT),
        glass(scene, [0.9, 0.4, 0.2, 0.6], MATERIAL_FLAG_TRANSLUCENT),
        glass(
            scene,
            [0.3, 0.9, 0.4, 0.5],
            MATERIAL_FLAG_TRANSLUCENT | MATERIAL_FLAG_TWO_SIDED,
        ),
    ];
    for i in 0..96u32 {
        let (x, z) = (
            f64::from(i % 12) * 1.25 - 7.0,
            f64::from(i / 12) * 1.25 - 5.0,
        );
        let mut desc = InstanceDesc::new(geometry, at(x, f64::from(i % 3) * 0.4, z));
        desc.material = materials[(i % 4) as usize];
        desc.rotation = Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), i as f32 * 0.3);
        desc.scale = Vec3::new(1.0, 0.8, 1.0);
        desc.flags = FLAG_CAST_SHADOW;
        scene.spawn(desc).unwrap();
    }
}

fn main() {
    let Some(device) = Device::headless_for_test() else {
        println!("bench_frame_steady_state: no adapter, skipped");
        return;
    };
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let counts = Arc::new(ZoneCounts::default());
    let jobs = Arc::new(JobSystem::new(0));
    jobs.set_profiler(counts.clone());
    r.set_jobs(Some(jobs));
    scene(&mut r, &device);
    let view = View::perspective(ViewId(0), at(0.0, 7.0, -15.0), 1.0, 160, 96)
        .looking_at(at(0.0, 0.0, 0.0));
    let views = [view];
    let input = FrameInput {
        views: &views,
        time: 0.0,
    };
    for _ in 0..WARM_FRAMES {
        r.render(&input).expect("frame");
        device.wait_idle().expect("idle");
    }
    let passes = r.last_report().passes.clone();
    assert!(
        passes.iter().any(|p| p.ends_with("renderer.translucency")),
        "the translucent pass runs: {passes:?}"
    );
    counts.take();
    let made = r.pool().bind_groups().stats();
    let mut frames = Vec::with_capacity(FRAMES);
    let mut totals = Vec::with_capacity(FRAMES);
    let mut times = Vec::with_capacity(FRAMES);
    for _ in 0..FRAMES {
        let before = allocations();
        let start = std::time::Instant::now();
        r.render(&input).expect("frame");
        times.push(start.elapsed());
        let after = allocations();
        frames.push(counts.take());
        totals.push(after - before);
        device.wait_idle().expect("idle");
    }
    println!("bench_frame_steady_state: {FRAMES} frames after {WARM_FRAMES}, passes {passes:?}");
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
    times.sort_unstable();
    println!(
        "  CPU time of Renderer::render, median {:?} (fastest {:?})",
        times[FRAMES / 2],
        times[0]
    );
    let stats = r.pool().bind_groups().stats();
    println!(
        "  kept bind groups: {} live, {} created, {} hits, {} transient",
        stats.live, stats.created, stats.hits, stats.transient
    );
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
    assert!(stats.hits > 0, "executors bind kept groups");
    assert_eq!(
        stats.created, made.created,
        "no bind group is made once frames repeat"
    );
    assert_eq!(stats.transient, 0, "no group fell back to a transient one");
    // REND-11: every measured frame reuses the warm-up's compiled schedule.
    let graphs = r.graph_cache_stats();
    println!(
        "  graph cache: {} hits, {} misses",
        graphs.hits, graphs.misses
    );
    assert!(
        graphs.hits >= FRAMES as u64,
        "every steady frame reuses its schedule"
    );
}
