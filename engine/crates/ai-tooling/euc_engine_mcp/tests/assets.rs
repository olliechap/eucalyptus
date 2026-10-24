//! The `asset_*` surface as this server registers it (APIPE-13): mesh previews come from the
//! renderer's CPU preview.

use std::path::Path;

use euc_agent_surface::{AgentSurface, Args, CallContext};
use euc_asset_pipeline::decode_png;
use euc_engine_mcp::asset_surface;
use serde_json::json;

#[test]
fn previews_a_mesh_as_png() {
    let mut surface = asset_surface(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../.."));
    let args = json!({ "path": "engine/content/meshes/box.gltf", "size": 96, "yaw": 30 });
    let out = surface
        .call("asset_preview", Args(&args), &CallContext::new("test"))
        .unwrap();
    assert_eq!(out.value["width"], 96);
    let png = &out.images[0];
    assert_eq!(png.mime, "image/png");
    let image = decode_png(&png.bytes).unwrap();
    assert_eq!((image.width, image.height), (96, 96));
    let lit = image
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|pixel| **pixel != euc_renderer::MESH_CLEAR)
        .count();
    assert!(lit > 96 * 96 / 10, "the box covers part of the frame");
}
