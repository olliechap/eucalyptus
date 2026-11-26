//! The bake as a cook step: keyed on the bake file and its images, cached in the derived-data
//! cache, its chunks meshed on the runner's workers and joined in order.

use euc_asset_pipeline::{decode_pixel_texture, Pixels};
use euc_ddc::{CacheKey, CookCtx, CookStep, StepInputs, StepRunner};
use euc_voxel::{bake_field, HeightField, PixelImage, VoxelParams};

use crate::spec::{HeightSource, VoxelBakeSpec};
use crate::VoxelBakeError;

/// The step's name in the cache.
pub const BAKE_STEP: &str = "euc.voxel.bake";
/// Bump when the same inputs bake to different bytes (the mesher or the `MVXB` writer changed).
pub const BAKE_STEP_VERSION: u32 = 1;

/// The bake file in its canonical form.
const SPEC: &str = "spec";
/// The colour image's bytes.
const IMAGE: &str = "image";
/// The height image's bytes, for `HeightSource::Map`.
const HEIGHTS: &str = "heights";

/// A baked field's bytes (`MVXB`) and how the step ran.
#[derive(Clone, Debug, PartialEq)]
pub struct BakedFile {
    pub bytes: Vec<u8>,
    /// The step's cache key: every input bound in.
    pub key: CacheKey,
    pub cache_hit: bool,
    pub warnings: Vec<String>,
}

/// Runs voxel bakes through a [`StepRunner`]: cached in its derived-data cache and, when its
/// sample picks a bake, cooked twice with different worker counts.
pub struct VoxelBaker<'a> {
    runner: &'a StepRunner,
}

struct BakeStep;

impl CookStep for BakeStep {
    fn name(&self) -> &'static str {
        BAKE_STEP
    }

    fn version(&self) -> u32 {
        BAKE_STEP_VERSION
    }

    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
        let text = std::str::from_utf8(ctx.input(SPEC)?).map_err(|_| "the bake is not UTF-8")?;
        let spec = VoxelBakeSpec::from_ron(text).map_err(|e| e.to_string())?;
        let (w, h, rgba) = decode(&spec.image, ctx.input(IMAGE)?)?;
        let region = spec.region.unwrap_or([0, 0, w, h]);
        let [rx, ry, rw, rh] = region;
        let inside = u64::from(rx) + u64::from(rw) <= u64::from(w)
            && u64::from(ry) + u64::from(rh) <= u64::from(h);
        if !inside {
            return Err(format!(
                "region {region:?} is outside the {w}x{h} image {}",
                spec.image
            ));
        }
        let image = PixelImage::new(w, h, &rgba).map_err(|e| e.to_string())?;
        let field = match &spec.heights {
            HeightSource::Alpha { height } => {
                HeightField::from_alpha(&image, region, *height).map_err(|e| e.to_string())?
            }
            HeightSource::Map {
                image: path,
                channel,
                scale,
                hole,
            } => {
                let (mw, mh, map) = decode(path, ctx.input(HEIGHTS)?)?;
                if [mw, mh] != [w, h] {
                    return Err(format!(
                        "the height image {path} is {mw}x{mh}; the colour image {} is {w}x{h}",
                        spec.image
                    ));
                }
                let c = channel.index();
                HeightField::from_fn(rw, rh, |x, y| {
                    let i = ((ry + y) as usize * w as usize + (rx + x) as usize) * 4 + c;
                    let v = map[i];
                    (Some(v) != *hole).then_some(u16::from(v) * *scale)
                })
            }
        };
        // The region's texels, row by row: the field's own image.
        let mut texels = Vec::with_capacity(rw as usize * rh as usize * 4);
        for y in ry..ry + rh {
            let start = (y as usize * w as usize + rx as usize) * 4;
            texels.extend_from_slice(&rgba[start..start + rw as usize * 4]);
        }
        let texels = PixelImage::new(rw, rh, &texels).map_err(|e| e.to_string())?;
        let params = VoxelParams {
            voxel_size: spec.voxel_size,
            step: spec.step,
            bottom: spec.bottom,
            merge_faces: spec.merge_faces,
        };
        let baked = bake_field(
            field,
            &texels,
            spec.chunk_size,
            spec.lod_levels,
            &params,
            |chunks, build| ctx.par_map(chunks, build),
        )
        .map_err(|e| e.to_string())?;
        if baked.chunks.iter().all(|c| c.meshes[0].indices.is_empty()) {
            ctx.warn(format!("{}: the field has no columns", spec.name));
        }
        baked.encode().map_err(|e| e.to_string())
    }
}

/// An 8-bit image's size and RGBA texels, exactly as stored.
fn decode(path: &str, bytes: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    let texture = decode_pixel_texture(bytes).map_err(|e| format!("{path}: {e}"))?;
    match texture.pixels {
        Pixels::Rgba8(rgba) => Ok((texture.width, texture.height, rgba)),
        Pixels::RgbaF32(_) => Err(format!("{path}: not an 8-bit image")),
    }
}

/// Everything a bake is keyed on.
struct Inputs {
    spec: String,
    image: Vec<u8>,
    heights: Option<Vec<u8>>,
}

impl Inputs {
    fn read(
        spec: &VoxelBakeSpec,
        read: &dyn Fn(&str) -> Result<Vec<u8>, String>,
    ) -> Result<Self, VoxelBakeError> {
        spec.check()?;
        let load =
            |path: &str| read(path).map_err(|e| VoxelBakeError::Input(format!("{path}: {e}")));
        let heights = match &spec.heights {
            HeightSource::Map { image, .. } => Some(load(image)?),
            HeightSource::Alpha { .. } => None,
        };
        Ok(Self {
            spec: spec.to_ron(),
            image: load(&spec.image)?,
            heights,
        })
    }

    fn step(&self) -> StepInputs<'_> {
        let inputs = StepInputs::new()
            .with(SPEC, self.spec.as_bytes())
            .with(IMAGE, &self.image);
        match &self.heights {
            Some(bytes) => inputs.with(HEIGHTS, bytes),
            None => inputs,
        }
    }
}

impl<'a> VoxelBaker<'a> {
    pub fn new(runner: &'a StepRunner) -> Self {
        Self { runner }
    }

    /// Bakes `spec`, reading its images by content path through `read`.
    pub fn bake(
        &self,
        spec: &VoxelBakeSpec,
        read: &dyn Fn(&str) -> Result<Vec<u8>, String>,
    ) -> Result<BakedFile, VoxelBakeError> {
        let inputs = Inputs::read(spec, read)?;
        let out = self
            .runner
            .run(&BakeStep, &inputs.step())
            .map_err(|e| VoxelBakeError::Step(format!("{}: {e}", spec.name)))?;
        Ok(BakedFile {
            bytes: out.bytes,
            key: out.key,
            cache_hit: out.cache_hit,
            warnings: out.warnings,
        })
    }

    /// Bakes `spec` twice past the cache, with one worker and with several, and says whether the
    /// bytes matched.
    pub fn double_cook(
        &self,
        spec: &VoxelBakeSpec,
        read: &dyn Fn(&str) -> Result<Vec<u8>, String>,
    ) -> Result<bool, VoxelBakeError> {
        let inputs = Inputs::read(spec, read)?;
        self.runner
            .double_cook(&BakeStep, &inputs.step())
            .map(|d| d.same())
            .map_err(|e| VoxelBakeError::Step(format!("{}: {e}", spec.name)))
    }
}
