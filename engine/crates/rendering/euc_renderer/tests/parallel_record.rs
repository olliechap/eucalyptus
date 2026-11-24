//! Parallel pass recording (REND-02) on whatever adapter is present (lavapipe in CI): the
//! command lists submitted in order record the same frame as one encoder. Returns early without
//! an adapter.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use euc_kernel::JobSystem;
use euc_renderer::{
    CompileOptions, FrameContext, GraphTextureDesc, InsertionPoint, PassKind, RenderGraph,
    ResourcePool, TextureRead, TextureWrite,
};
use euc_rhi::{
    Device, Format, LoadOp, QueueKind, StoreOp, TextureAspect, TextureRegion, TextureState,
};

const SIDE: u32 = 8;
const TEXTURES: usize = 6;

/// Twelve passes: six textures each cleared to its own colour, and six copies of them into
/// six more. Each executor waits `delay(i)` first, so jobs finish out of order.
fn graph(delay: Arc<dyn Fn(usize) -> Duration + Send + Sync>) -> RenderGraph {
    let mut graph = RenderGraph::new();
    let names: Vec<String> = (0..TEXTURES).map(|i| format!("t{i}")).collect();
    for name in names
        .iter()
        .chain(&(0..TEXTURES).map(|i| format!("u{i}")).collect::<Vec<_>>())
    {
        let t = graph.create_texture(name, GraphTextureDesc::new(SIDE, SIDE, Format::Rgba8Unorm));
        graph.export_texture(t, TextureState::CopySrc);
    }
    let mut index = 0;
    for (i, name) in names.iter().enumerate() {
        let colour = [i as f64 / 6.0, 1.0 - i as f64 / 6.0, 0.25, 1.0];
        let (target, wait, at) = (name.clone(), Arc::clone(&delay), index);
        graph.add_pass(
            &format!("clear{i}"),
            InsertionPoint::Post,
            PassKind::Raster,
            move |pass| {
                let t = pass.texture(&target).unwrap();
                pass.color_target(0, t, LoadOp::Clear(colour), StoreOp::Store);
                Box::new(move |ctx| {
                    std::thread::sleep(wait(at));
                    if ctx.begin_render_pass() {
                        ctx.end_render_pass();
                    }
                })
            },
        );
        index += 1;
        if i == 0 {
            continue;
        }
        let (src, dst, delay, at) = (
            names[i - 1].clone(),
            format!("u{i}"),
            Arc::clone(&delay),
            index,
        );
        graph.add_pass(
            &format!("copy{i}"),
            InsertionPoint::Post,
            PassKind::Copy,
            move |pass| {
                let src = pass.texture(&src).unwrap();
                let dst = pass.texture(&dst).unwrap();
                let src = pass.read_texture(src, TextureRead::Copy);
                let dst = pass.write_texture(dst, TextureWrite::Copy);
                Box::new(move |ctx| {
                    std::thread::sleep(delay(at));
                    let (Some(src), Some(dst)) = (ctx.texture(src), ctx.texture(dst)) else {
                        return;
                    };
                    let region = TextureRegion {
                        mip: 0,
                        origin: [0, 0, 0],
                        extent: [SIDE, SIDE, 1],
                        aspect: TextureAspect::All,
                    };
                    ctx.encoder.copy_texture(src, &region, dst, &region);
                })
            },
        );
        index += 1;
    }
    // The twelfth: the last texture into the sixth copy.
    graph.add_pass("wrap", InsertionPoint::Debug, PassKind::Copy, move |pass| {
        let src = pass.texture("t5").unwrap();
        let dst = pass.texture("u0").unwrap();
        let src = pass.read_texture(src, TextureRead::Copy);
        let dst = pass.write_texture(dst, TextureWrite::Copy);
        Box::new(move |ctx| {
            let (Some(src), Some(dst)) = (ctx.texture(src), ctx.texture(dst)) else {
                return;
            };
            let region = TextureRegion {
                mip: 0,
                origin: [0, 0, 0],
                extent: [SIDE, SIDE, 1],
                aspect: TextureAspect::All,
            };
            ctx.encoder.copy_texture(src, &region, dst, &region);
        })
    });
    graph
}

/// Renders the graph, serially or on `jobs`, and reads every texture back.
fn run(
    device: &Device,
    jobs: Option<&JobSystem>,
    delay: Arc<dyn Fn(usize) -> Duration + Send + Sync>,
) -> (Vec<Vec<u8>>, Vec<Vec<String>>, Vec<String>) {
    let compiled = graph(delay).compile(&CompileOptions::default()).unwrap();
    let order: Vec<String> = compiled
        .execution_order()
        .iter()
        .map(|s| s.to_string())
        .collect();
    assert_eq!(order.len(), 12, "{order:?}");
    let mut pool = ResourcePool::new();
    let frame = FrameContext::new(Vec::new(), 0, Vec::new());
    let (executed, lists) = match jobs {
        Some(jobs) => compiled
            .execute_parallel(device, &mut pool, &frame, jobs, 4)
            .unwrap(),
        None => {
            let mut encoder = device.encoder(QueueKind::Graphics);
            let executed = compiled
                .execute(device, &mut encoder, &mut pool, &frame, None)
                .unwrap();
            (executed, vec![encoder.finish()])
        }
    };
    device
        .queue(QueueKind::Graphics)
        .submit(lists, &[], &[])
        .unwrap();
    let images = (0..TEXTURES)
        .flat_map(|i| [format!("t{i}"), format!("u{i}")])
        .map(|name| {
            let texture = executed.exported(&name).unwrap();
            device.read_texture_rgba8(texture).unwrap()
        })
        .collect();
    (images, executed.recorded.clone(), order)
}

fn no_delay() -> Arc<dyn Fn(usize) -> Duration + Send + Sync> {
    Arc::new(|_| Duration::ZERO)
}

#[test]
fn parallel_record_matches_serial() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let jobs = JobSystem::new(3);
    let (serial, one, _) = run(&device, None, no_delay());
    assert_eq!(one.len(), 1);
    let (parallel, lists, _) = run(&device, Some(&jobs), no_delay());
    assert!(lists.len() > 1, "{lists:?}");
    assert_eq!(parallel, serial, "byte-identical");
    // Each copy holds its source's colour: u1 is t0's, u0 is t5's.
    assert_eq!(serial[3], serial[0]);
    assert_eq!(serial[1], serial[10]);
    assert_ne!(serial[0], serial[2]);
    assert_eq!(device.take_validation_errors(), Vec::new());
}

#[test]
fn record_order_is_graph_order() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let jobs = JobSystem::new(4);
    let (reference, _, _) = run(&device, None, no_delay());
    // Early passes wait longest, so later lists finish recording first.
    let seed = Arc::new(AtomicU64::new(1));
    for round in 0..4u64 {
        seed.store(round * 7 + 1, Ordering::Relaxed);
        let seed = Arc::clone(&seed);
        let delay: Arc<dyn Fn(usize) -> Duration + Send + Sync> = Arc::new(move |i| {
            let s = seed.load(Ordering::Relaxed);
            Duration::from_micros(((12 - i as u64) * 300 + s * 50) % 3000)
        });
        let (images, lists, order) = run(&device, Some(&jobs), delay);
        assert_eq!(lists.concat(), order, "round {round}");
        assert_eq!(images, reference, "round {round}");
    }
}

#[test]
fn renderer_frames_match_with_parallel_record() {
    use euc_math::{DVec3, WorldPos};
    use euc_renderer::{InstanceDesc, MeshData, Renderer, RendererDesc, View, ViewId};

    let capture = |jobs: Option<Arc<JobSystem>>| {
        // No adapter skips, unless EUC_REQUIRE_GPU=1; any other error fails (VER-21).
        let device = euc_rhi::Device::headless_for_test()?;
        let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
        r.set_jobs(jobs);
        let device = r.device().clone();
        let mesh = r
            .scene_mut()
            .meshes_mut()
            .upload(&device, &MeshData::cube(0.5))
            .unwrap();
        let cube = r.scene_mut().meshes_mut().single(mesh).unwrap();
        r.scene_mut()
            .spawn(InstanceDesc::new(cube, WorldPos::ORIGIN))
            .unwrap();
        let view = View::perspective(ViewId(0), WorldPos(DVec3::new(1.0, 1.0, 3.0)), 1.0, 32, 32)
            .looking_at(WorldPos::ORIGIN);
        let image = r
            .render_and_capture(&[view], ViewId(0))
            .unwrap()
            .to_rgba8()
            .unwrap();
        Some((image, r.last_report().command_lists))
    };
    let Some((serial, one)) = capture(None) else {
        return;
    };
    let (parallel, lists) = capture(Some(Arc::new(JobSystem::new(3)))).unwrap();
    assert_eq!(one, 1);
    assert!(lists > 1, "{lists} lists");
    assert_eq!(parallel, serial);
}
