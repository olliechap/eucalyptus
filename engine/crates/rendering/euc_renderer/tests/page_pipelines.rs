//! REND-47: on a page a pipeline is `Pending` until a later poll (RHI-34). The renderer is made
//! with its pipelines pending, says when it is ready, and leaves a feature whose pipelines have
//! not settled out of the frame whole. A native device under `Device::simulate_page` keeps a
//! WebGPU page's rules. Each test returns early when there is no adapter.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use euc_math::{DVec3, WorldPos};
use euc_renderer::deferred::create_pipeline;
use euc_renderer::feature::{BuildContext, PrepareContext, RenderFeature, ResourceUse, UseKind};
use euc_renderer::graph::{InsertionPoint, RenderGraph};
use euc_renderer::{
    InstanceDesc, MaterialParams, MeshData, Renderer, RendererDesc, View, ViewId, OUTPUT,
};
use euc_rhi::{ComputePipelineDesc, Device, PipelineDesc};

const SIZE: u32 = 48;

fn scene(r: &mut Renderer) {
    let device = r.device().clone();
    let scene = r.scene_mut();
    let mesh = scene
        .meshes_mut()
        .upload(&device, &MeshData::cube(0.5))
        .unwrap();
    let geometry = scene.meshes_mut().single(mesh).unwrap();
    let material = scene.add_material(MaterialParams::default());
    let mut desc = InstanceDesc::new(geometry, WorldPos::ORIGIN);
    desc.material = material;
    scene.spawn(desc).unwrap();
}

fn view() -> View {
    View::perspective(
        ViewId(0),
        WorldPos(DVec3::new(1.6, 1.0, 1.6)),
        1.0,
        SIZE,
        SIZE,
    )
    .looking_at(WorldPos::ORIGIN)
}

/// A frame's output, read without waiting: the page's way (RHI-35).
fn capture_on_page(r: &Renderer) -> Vec<u8> {
    let mut readback = r.start_capture(ViewId(0)).expect("start capture");
    for _ in 0..10_000 {
        r.device().poll();
        if let Some(data) = readback.try_take() {
            return data.expect("readback").to_rgba8().expect("rgba8");
        }
        std::thread::yield_now();
    }
    panic!("the capture never landed");
}

/// A feature whose one pipeline is its own (a shader no other test compiles, so it is a cache
/// miss and `Pending` on a page), and that counts the frames it builds in.
struct Late {
    name: &'static str,
    shader: &'static str,
    uses: Vec<ResourceUse>,
    built: Arc<AtomicU32>,
}

impl RenderFeature for Late {
    fn name(&self) -> &'static str {
        self.name
    }

    fn uses(&self) -> Vec<ResourceUse> {
        self.uses.clone()
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), euc_renderer::RenderError> {
        if self.shader.is_empty() {
            return Ok(());
        }
        create_pipeline(
            ctx.device,
            ctx.shaders,
            PipelineDesc::Compute(ComputePipelineDesc {
                label: format!("{}.compute", self.name),
                shader: ctx.shaders.stage(self.shader, "main"),
                layouts: Vec::new(),
                push_constant_bytes: 0,
            }),
        )?;
        Ok(())
    }

    fn build(&mut self, _view: &View, _graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        self.built.fetch_add(1, Ordering::Relaxed);
    }
}

#[test]
fn a_page_renderer_is_ready_after_a_poll_and_draws_the_native_frame() {
    let Some(native) = Device::headless_for_test() else {
        return;
    };
    let mut r = Renderer::new(&native, RendererDesc::default()).expect("native renderer");
    assert!(r.ready(), "natively every pipeline is ready when made");
    scene(&mut r);
    let expected = r
        .render_and_capture(&[view()], ViewId(0))
        .expect("native frame")
        .to_rgba8()
        .expect("rgba8");
    assert!(r.last_report().pending_features.is_empty());

    let Some(device) = Device::headless_for_test() else {
        return;
    };
    device.simulate_page(true);
    let mut r = Renderer::new(&device, RendererDesc::default())
        .expect("a page makes its renderer with its pipelines pending");
    assert!(!r.ready(), "a page's pipelines settle on a later poll");
    scene(&mut r);
    // A frame before it is ready draws nothing: every feature is held, none pass by pass.
    let report = r
        .render(&euc_renderer::FrameInput {
            views: &[view()],
            time: 0.0,
        })
        .expect("a frame before the renderer is ready");
    assert!(
        report
            .pending_features
            .contains(&euc_renderer::DeferredFeature::NAME),
        "{:?}",
        report.pending_features
    );
    assert!(report.passes.is_empty(), "{:?}", report.passes);
    device.poll();
    assert!(r.ready(), "after a poll every pipeline has settled");
    r.render(&euc_renderer::FrameInput {
        views: &[view()],
        time: 0.0,
    })
    .expect("the first frame once ready");
    assert!(r.last_report().pending_features.is_empty());
    assert_eq!(
        capture_on_page(&r),
        expected,
        "the first frame drawn on the page is the native frame"
    );
    assert_eq!(device.take_validation_errors(), Vec::new());
}

#[test]
fn a_feature_added_later_is_left_out_whole_until_it_settles() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    device.simulate_page(true);
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    scene(&mut r);
    device.poll();
    assert!(r.ready());
    let frame = |r: &mut Renderer| {
        r.render(&euc_renderer::FrameInput {
            views: &[view()],
            time: 0.0,
        })
        .expect("frame")
        .clone()
    };
    let full = frame(&mut r).passes;
    assert!(!full.is_empty());

    // Added in play: a pipeline of its own, `Pending` until the next poll, and a feature that
    // reads what it creates, which is held with it.
    const LATE_OUT: &str = "test.late.out";
    let late_built = Arc::new(AtomicU32::new(0));
    let reader_built = Arc::new(AtomicU32::new(0));
    r.add_feature(Box::new(Late {
        name: "test.late",
        shader: "@compute @workgroup_size(2) fn main() { _ = 47u; }",
        uses: vec![
            ResourceUse::creates(LATE_OUT),
            ResourceUse::new(InsertionPoint::PostOpaque, LATE_OUT, UseKind::Write),
        ],
        built: late_built.clone(),
    }))
    .expect("a feature added on a page");
    r.add_feature(Box::new(Late {
        name: "test.late_reader",
        shader: "",
        uses: vec![
            ResourceUse::new(InsertionPoint::Overlay, LATE_OUT, UseKind::Read),
            ResourceUse::new(InsertionPoint::Overlay, OUTPUT, UseKind::Modify),
        ],
        built: reader_built.clone(),
    }))
    .expect("its reader");
    assert!(!r.ready());
    let held = frame(&mut r);
    assert_eq!(held.pending_features, ["test.late", "test.late_reader"]);
    assert_eq!(late_built.load(Ordering::Relaxed), 0, "left out whole");
    assert_eq!(reader_built.load(Ordering::Relaxed), 0, "its reader too");
    assert_eq!(held.passes, full, "the rest of the frame draws as before");

    device.poll();
    assert!(r.ready());
    let settled = frame(&mut r);
    assert!(settled.pending_features.is_empty());
    assert_eq!(late_built.load(Ordering::Relaxed), 1);
    assert_eq!(reader_built.load(Ordering::Relaxed), 1);
    assert_eq!(device.take_validation_errors(), Vec::new());
}

#[test]
fn a_pipeline_that_fails_after_its_poll_is_the_next_frames_error() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    device.simulate_page(true);
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    device.poll();
    r.add_feature(Box::new(Late {
        name: "test.broken",
        // Larger than any device allows: a pipeline creation error, seen at the poll.
        shader: "@compute @workgroup_size(100000) fn main() {}",
        uses: Vec::new(),
        built: Arc::new(AtomicU32::new(0)),
    }))
    .expect("pending when made");
    device.poll();
    let err = r
        .render(&euc_renderer::FrameInput {
            views: &[view()],
            time: 0.0,
        })
        .expect_err("a failed pipeline is an error");
    assert!(err.to_string().contains("test.broken"), "{err}");
    let _ = device.take_validation_errors();
}

/// The #908 review's G2 (amending Q6): a rebuild of pipelines a feature already draws with
/// keeps the last settled ones until the new ones are ready. Here a shading model arrives
/// mid-run, which rebuilds the deferred lighting and debug pipelines.
#[test]
fn a_rebuild_draws_with_the_last_pipelines_until_the_new_ones_settle() {
    let Some(native) = Device::headless_for_test() else {
        return;
    };
    let mut r = Renderer::new(&native, RendererDesc::default()).expect("native renderer");
    scene(&mut r);
    let expected = r
        .render_and_capture(&[view()], ViewId(0))
        .expect("native frame")
        .to_rgba8()
        .expect("rgba8");

    let Some(device) = Device::headless_for_test() else {
        return;
    };
    device.simulate_page(true);
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    scene(&mut r);
    let frame = |r: &mut Renderer| {
        r.render(&euc_renderer::FrameInput {
            views: &[view()],
            time: 0.0,
        })
        .expect("frame")
        .clone()
    };
    for _ in 0..10 {
        if r.settled() {
            break;
        }
        device.poll();
        if r.ready() {
            frame(&mut r);
        }
    }
    assert!(r.settled());
    let passes = frame(&mut r).passes;

    // A model that reads the metallic slot as metallic changes the lighting shader's mask.
    r.scene_mut()
        .set_shading_models(vec![euc_renderer::ShadingModelDesc {
            id: 5,
            name: "late".into(),
            uses_metallic_slot: false,
            param_bits: 4,
            lit_from_behind: false,
            weather: euc_renderer::ModelWeather::DRY,
            extra_gbuffer_bytes: 0,
            wgsl: "fn late_direct() {}".into(),
            direct_entry: "late_direct".into(),
            resources: Vec::new(),
        }]);
    let entries = device.pipeline_cache().stats().entries;
    // The replacements are made in this frame's prepare or build and are pending while it
    // draws: its own end-of-frame poll settles them, and the next frame swaps them in.
    let held = frame(&mut r);
    assert!(
        device.pipeline_cache().stats().entries > entries,
        "the replacements were made"
    );
    assert!(
        held.pending_features.is_empty(),
        "{:?}",
        held.pending_features
    );
    assert_eq!(
        held.passes, passes,
        "every pass draws, with the last pipelines"
    );
    assert!(
        r.ready() && r.settled(),
        "a replacement does not hold the feature"
    );
    assert_eq!(
        capture_on_page(&r),
        expected,
        "the frame drawn with the last pipelines is whole"
    );
    // Then the new pipelines are ready and swapped in; the image is the same, since no
    // material writes the new model.
    device.poll();
    frame(&mut r);
    assert_eq!(device.pipeline_cache().stats().pending, 0);
    assert!(r.last_report().pending_features.is_empty());
    assert_eq!(capture_on_page(&r), expected);
    assert_eq!(device.take_validation_errors(), Vec::new());
}
