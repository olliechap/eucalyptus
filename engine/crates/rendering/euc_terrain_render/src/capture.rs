//! A debug view drawn offscreen and read back as pixels (TERR-24): what an agent or a test looks
//! at beside the numbers of `euc_terrain`'s data views. The terrain is drawn alone, with its
//! debug view in place of the ground's colour, and the G-buffer's albedo is copied out after the
//! terrain pass, so no lighting, sky or post-processing changes the colours.

use std::sync::{Arc, Mutex};

use euc_materials::{MaterialError, MaterialFeature, MaterialRuntime, MaterialSettings};
use euc_math::WorldPos;
use euc_renderer::{
    BuildContext, FrameInput, InsertionPoint, PassKind, PrepareContext, RenderError, RenderFeature,
    RenderGraph, Renderer, RendererDesc, TextureRead, View, ViewId, GBUFFER_ALBEDO,
};
use euc_rhi::{Device, Format, Texture, TextureDesc, TextureRegion, TextureUsage};
use euc_terrain::Terrain;

use crate::{LodConfig, TerrainDebugView, TerrainFeature, TerrainRenderConfig};

/// Tiles the capture's GPU pool holds at most; tiles past it are not drawn.
pub const CAPTURE_POOL_SLOTS: u32 = 1024;

/// The least and most pixels a side of a capture has.
pub const CAPTURE_SIZE: std::ops::RangeInclusive<u32> = 16..=2048;

/// A camera and image size for [`capture_debug_view`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DebugCapture {
    pub view: TerrainDebugView,
    pub eye: WorldPos,
    pub target: WorldPos,
    /// Vertical field of view, radians.
    pub fov_y: f32,
    pub width: u32,
    pub height: u32,
    pub lod: LodConfig,
}

/// Why a capture was not drawn.
#[derive(Debug)]
pub enum CaptureError {
    /// A side outside [`CAPTURE_SIZE`].
    Size {
        width: u32,
        height: u32,
    },
    Materials(MaterialError),
    Render(RenderError),
}

impl std::fmt::Display for CaptureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CaptureError::Size { width, height } => write!(
                f,
                "a capture is {} to {} pixels a side, not {width} by {height}",
                CAPTURE_SIZE.start(),
                CAPTURE_SIZE.end()
            ),
            CaptureError::Materials(e) => write!(f, "the material runtime: {e}"),
            CaptureError::Render(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for CaptureError {}

impl From<RenderError> for CaptureError {
    fn from(e: RenderError) -> Self {
        CaptureError::Render(e)
    }
}

/// Draws `terrain`'s resident tiles from `capture`'s camera with its debug view, and returns
/// the pixels, opaque RGBA8 in sRGB, row by row from the top. Black where no ground was drawn.
pub fn capture_debug_view(
    device: &Device,
    terrain: &Terrain,
    capture: &DebugCapture,
) -> Result<Vec<u8>, CaptureError> {
    let (width, height) = (capture.width, capture.height);
    if !CAPTURE_SIZE.contains(&width) || !CAPTURE_SIZE.contains(&height) {
        return Err(CaptureError::Size { width, height });
    }
    let mut renderer = Renderer::new(device, RendererDesc::default())?;
    let runtime = MaterialRuntime::new(device, MaterialSettings::default())
        .map_err(CaptureError::Materials)?
        .shared();
    renderer.add_feature(Box::new(MaterialFeature::new(runtime.clone())))?;
    let slots = u32::try_from(terrain.tile_count())
        .unwrap_or(u32::MAX)
        .min(CAPTURE_POOL_SLOTS);
    let mut feature = TerrainFeature::new(
        runtime,
        TerrainRenderConfig {
            pool_slots: slots,
            lod: capture.lod,
            debug_view: capture.view,
            ..TerrainRenderConfig::default()
        },
    );
    feature.sync(terrain);
    renderer.add_feature(Box::new(feature))?;
    let target: Grabbed = Arc::default();
    renderer.add_feature(Box::new(Grab {
        target: Arc::clone(&target),
        width,
        height,
    }))?;
    let view = View::perspective(ViewId(0), capture.eye, capture.fov_y, width, height)
        .looking_at(capture.target);
    renderer.render(&FrameInput {
        views: std::slice::from_ref(&view),
        time: 0.0,
    })?;
    let texture = target.lock().ok().and_then(|t| *t).ok_or_else(|| {
        RenderError::UnknownHandle("the capture's target texture was not made".into())
    })?;
    let mut pixels = renderer
        .device()
        .read_texture_rgba8(texture)
        .map_err(RenderError::from)?;
    // The albedo target's alpha is not coverage: the picture is opaque, black where nothing drew.
    for alpha in pixels.iter_mut().skip(3).step_by(4) {
        *alpha = 255;
    }
    Ok(pixels)
}

type Grabbed = Arc<Mutex<Option<Texture>>>;

/// Copies the G-buffer's albedo out once the terrain has drawn.
struct Grab {
    target: Grabbed,
    width: u32,
    height: u32,
}

impl RenderFeature for Grab {
    fn name(&self) -> &'static str {
        "terrain.capture"
    }

    fn register(&mut self, ctx: &mut PrepareContext<'_>) -> Result<(), RenderError> {
        let texture = ctx.device.create_texture(&TextureDesc::d2(
            "terrain.capture",
            self.width,
            self.height,
            Format::Rgba8UnormSrgb,
            TextureUsage::COPY_SRC | TextureUsage::COPY_DST | TextureUsage::SAMPLED,
        ))?;
        if let Ok(mut target) = self.target.lock() {
            *target = Some(texture);
        }
        Ok(())
    }

    fn build(&mut self, _view: &View, graph: &mut RenderGraph, _ctx: &BuildContext<'_>) {
        let Some(target) = self.target.lock().ok().and_then(|t| *t) else {
            return;
        };
        let region = TextureRegion::full(self.width, self.height);
        graph.add_pass(
            "terrain.capture",
            InsertionPoint::PostOpaque,
            PassKind::Copy,
            move |pass| {
                let source = pass
                    .texture(GBUFFER_ALBEDO)
                    .map(|t| pass.read_texture(t, TextureRead::Copy));
                pass.side_effect();
                Box::new(move |ctx| {
                    if let Some(src) = source.and_then(|t| ctx.texture(t)) {
                        ctx.encoder.copy_texture(src, &region, target, &region);
                    }
                })
            },
        );
    }
}
