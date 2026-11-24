//! `bench_capture_1080p` (MCP-07): a 1080p colour frame read back from the renderer, encoded as
//! a PNG and put in the resource store, the row of the module's budgets (40 ms target, 100 ms
//! hard limit). The perf gate (`gate.perf`) judges the samples this records, under the name the
//! module's budget table gives it, `euc_agent_surface::bench_capture_1080p`. Run it by hand
//! optimised: `cargo test --release -p euc_engine_mcp --test bench_capture -- --ignored --nocapture`.

use euc_agent_surface::Resources;
use euc_math::{DVec3, WorldPos};
use euc_renderer::{FrameInput, InstanceDesc, MeshData, Renderer, RendererDesc, View, ViewId};
use euc_rhi::Device;

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_capture_1080p() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut renderer = Renderer::new(&device, RendererDesc::default()).expect("renderer");
    let mesh = {
        let meshes = renderer.scene_mut().meshes_mut();
        let mesh = meshes.upload(&device, &MeshData::cube(1.0)).unwrap();
        meshes.single(mesh).unwrap()
    };
    renderer
        .scene_mut()
        .spawn(InstanceDesc::new(
            mesh,
            WorldPos(DVec3::new(0.0, 0.0, -5.0)),
        ))
        .unwrap();
    let view = View::perspective(ViewId(0), WorldPos::ORIGIN, 1.0, 1920, 1080);
    renderer
        .render(&FrameInput {
            views: std::slice::from_ref(&view),
            time: 0.0,
        })
        .expect("frame");
    let dir = std::env::temp_dir().join(format!("euc-bench-capture-{}", std::process::id()));
    let store = Resources::on_disk(dir, 1 << 30).expect("store");
    let mut serial = 0u8;
    euc_verify_harness::bench::measure("euc_agent_surface::bench_capture_1080p", || {
        let mut rgba = renderer
            .capture(view.id)
            .expect("capture")
            .to_rgba8()
            .expect("rgba");
        // A new frame each time, so every sample writes rather than finding the last one.
        serial = serial.wrapping_add(1);
        rgba[0] = serial;
        let png = euc_asset_pipeline::encode_png(1920, 1080, &rgba).expect("png");
        store
            .put("frame", "bench frame", "image/png", &png)
            .expect("stored")
    });
}
