//! `terrain_capture_debug_view`'s pictures (TERR-24): the terrain surface lives in the cook
//! crate, which links no renderer, so the server gives it this, which draws a session's terrain
//! with `euc_terrain_render`'s feature on a headless device and encodes the pixels as a PNG.

use euc_asset_pipeline::encode_png;
use euc_rhi::Device;
use euc_terrain::Terrain;
use euc_terrain_cook::{CaptureRequest, CaptureView, DebugViewCapture};
use euc_terrain_render::{capture_debug_view, DebugCapture, LodConfig, TerrainDebugView};

/// Draws on the best adapter there is, opened for each capture.
pub struct TerrainGpuCapture;

impl DebugViewCapture for TerrainGpuCapture {
    fn capture(&self, terrain: &Terrain, request: &CaptureRequest) -> Result<Vec<u8>, String> {
        let device = Device::headless().map_err(|e| format!("no GPU adapter to draw with: {e}"))?;
        let capture = DebugCapture {
            view: match request.view {
                CaptureView::Lod => TerrainDebugView::Lod,
                CaptureView::Weights => TerrainDebugView::Weights,
            },
            eye: request.eye,
            target: request.target,
            fov_y: request.fov_y_deg.to_radians(),
            width: request.width,
            height: request.height,
            lod: LodConfig::default(),
        };
        let pixels = capture_debug_view(&device, terrain, &capture).map_err(|e| e.to_string())?;
        encode_png(request.width, request.height, &pixels).map_err(|e| e.to_string())
    }
}
