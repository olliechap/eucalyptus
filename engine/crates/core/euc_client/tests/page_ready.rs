//! REND-47 (the #908 review's F2 and F4): the client's whole 3D feature set on a page. A native
//! device under `Device::simulate_page` keeps a WebGPU page's rules, where a pipeline is
//! `Pending` until a later poll. Returns early when there is no adapter.

use euc_client::Features;
use euc_math::{DVec3, WorldPos};
use euc_renderer::{
    FrameInput, InstanceDesc, MaterialParams, MeshData, PipelineKind, Renderer, RendererDesc, View,
    ViewId,
};
use euc_rhi::Device;

#[test]
fn the_client_features_draw_whole_once_settled() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    device.simulate_page(true);
    let mut r = Renderer::new(&device, RendererDesc::default()).expect("renderer on a page");
    Features::add(&mut r, PipelineKind::Deferred, true).expect("the client's features");
    // The materials feature's pinned fallbacks were made before it was added, and count (F2).
    let waiting = r.pending_features();
    assert!(
        waiting.contains(&euc_materials::MaterialFeature::NAME),
        "{waiting:?}"
    );
    assert!(!r.ready());
    {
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
    let view = View::perspective(ViewId(0), WorldPos(DVec3::new(2.0, 1.5, 2.0)), 1.0, 64, 48)
        .looking_at(WorldPos::ORIGIN);
    let frame = |r: &mut Renderer| {
        r.render(&FrameInput {
            views: std::slice::from_ref(&view),
            time: 0.0,
        })
        .expect("frame")
        .clone()
    };
    // As the client does (F4): poll until ready, then draw off screen until a frame holds
    // nothing. The client's features make pipelines in their first frame (lighting's clustered
    // passes), which `ready` cannot know before it.
    let mut warm = Vec::new();
    for _ in 0..100 {
        if r.settled() {
            break;
        }
        device.poll();
        if r.ready() {
            let report = frame(&mut r);
            warm.push((report.pending_features, report.rebuilding_features));
        }
    }
    assert!(r.settled(), "still waiting for {:?}", r.pending_features());
    // The first frame off screen held a feature, or drew one with pipelines it was replacing
    // (the #908 review's G2 and H1), so the window must not show it.
    assert!(
        warm.first()
            .is_some_and(|(held, rebuilding)| !held.is_empty() || !rebuilding.is_empty()),
        "the first ready frame was whole, so nothing needed drawing off screen: {warm:?}"
    );
    let report = frame(&mut r);
    assert!(
        report.pending_features.is_empty(),
        "the first frame once settled held {:?}",
        report.pending_features
    );
    assert!(!report.passes.is_empty());
}
