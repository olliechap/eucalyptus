//! REND-52: a renderer, its GPU scene and its graph pool free every GPU resource they made when
//! they are dropped, so tools and the studio can build renderers on one shared device without
//! leaking memory per renderer. GPU tests return early when there is no adapter.

use euc_renderer::test_scene::SharedScene;
use euc_renderer::{
    FrameInput, GpuScene, PipelineKind, Renderer, RendererDesc, RendererSettings, ResourcePool,
};
use euc_rhi::{BufferDesc, BufferUsage, Device, RhiMemoryReport};

/// What the device holds once the GPU is done and destroys have run: the bytes of every live
/// texture and buffer, and the counts of each kind of resource.
#[derive(Debug, PartialEq, Eq)]
struct Held {
    bytes: u64,
    textures: u32,
    buffers: u32,
    views: u32,
    samplers: u32,
    bind_groups: u32,
}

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

fn renderer(device: &Device, pipeline: PipelineKind) -> Renderer {
    let desc = RendererDesc {
        settings: RendererSettings {
            pipeline,
            ..RendererSettings::default()
        },
        ..RendererDesc::default()
    };
    Renderer::new(device, desc).expect("renderer")
}

/// Draws a few frames of the shared scene at two sizes, with pass and frame timing on, so the
/// renderer, its scene and its pool have made all they make.
fn draw(device: &Device, r: &mut Renderer) {
    let scene = SharedScene::build(device, r.scene_mut()).expect("scene");
    r.set_pass_timing(true);
    r.set_frame_timing(true);
    for frame in 0..4 {
        scene.pose(r.scene_mut(), frame).expect("pose");
        let mut first = SharedScene::view(frame);
        let mut second = SharedScene::view(frame + 1);
        second.id = euc_renderer::ViewId(3);
        if frame >= 2 {
            first.width /= 2;
            first.height /= 2;
        }
        second.width = first.width;
        second.height = first.height;
        r.render(&FrameInput {
            views: &[first, second],
            time: frame as f32,
        })
        .expect("frame");
    }
    let _ = r.wait_pass_timings();
}

#[test]
fn dropped_renderers_return_the_device_to_where_it_was() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    // A buffer of the caller's own that outlives every renderer: what is not theirs stays.
    let keep = device
        .create_buffer(&BufferDesc::new("test.keep", 256, BufferUsage::UNIFORM))
        .expect("buffer");
    let before = held(&device);
    for pipeline in [
        PipelineKind::Forward2d,
        PipelineKind::Deferred,
        PipelineKind::VisBuffer,
    ] {
        for round in 0..3 {
            let mut r = renderer(&device, pipeline);
            draw(&device, &mut r);
            assert!(
                held(&device).bytes > before.bytes,
                "{pipeline:?}: it made something"
            );
            drop(r);
            assert_eq!(held(&device), before, "{pipeline:?} round {round}");
        }
    }
    // Several at once on the one device, dropped in another order than made.
    let mut all: Vec<Renderer> = [PipelineKind::Deferred, PipelineKind::VisBuffer]
        .into_iter()
        .map(|p| renderer(&device, p))
        .collect();
    for r in &mut all {
        draw(&device, r);
    }
    all.reverse();
    drop(all);
    assert_eq!(held(&device), before, "several renderers");
    assert_eq!(device.labelled_bytes("test.keep"), 256);
    device.destroy_buffer(keep);
    assert_eq!(device.take_validation_errors(), Vec::new());
}

#[test]
fn a_dropped_scene_and_pool_free_what_they_made() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let before = held(&device);
    for _ in 0..3 {
        let mut scene = GpuScene::new(&device, 64).expect("scene");
        SharedScene::build(&device, &mut scene).expect("shared scene");
        scene.upload(&device).expect("upload");
        assert!(held(&device).bytes > before.bytes);
        drop(scene);
        assert_eq!(held(&device), before, "scene");
    }
    // A pool that never made anything drops without a device.
    drop(ResourcePool::new());
    assert_eq!(device.take_validation_errors(), Vec::new());
}
