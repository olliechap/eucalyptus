//! Reflection captures baked by the CPU path tracer (LGT-17): `euc.lighting.capture_bake`.
//!
//! Each texel of each of the six faces at the capture's face size traces
//! [`CaptureBakeSettings::samples_per_texel`] paths from the capture's position through jittered
//! points of the texel with the same tracer as the probe bake (`Tracer::radiance`: every bounce,
//! the sky, emitters; the direct sun and point lights are never seen, as in a probe), seeded by
//! the texel and the sample. The radiance is then prefiltered into the GGX mip chain by
//! `euc_lighting::captures::Prefilter`, which uses only `+ − × ÷ √`, and, by default, encoded
//! as BC6H by the texture cook's encoder (`euc_asset_pipeline::bc6h_encode_block`, LGT-25), as
//! LGT-20's lightmaps are. Texels are traced and
//! prefiltered through [`CookCtx::par_map`] and joined in order, so the bytes never depend on
//! the machine or the worker count. [`CaptureBakeStep`] takes `scene` ([`BakeScene::encode`])
//! and `capture` ([`CaptureBakeSettings::encode`]) and gives `ReflectionCapture::to_bytes`
//! (`MRCP`), which the run time loads with `ReflectionCapture::from_bytes` and places with
//! `LightingHandle::set_reflection_capture`.

use euc_asset_pipeline::bc6h_encode_block;
use euc_ddc::{CacheKey, CookCtx, CookStep, StepInputs, StepRunner};
use euc_lighting::captures::{block_texels, cube_face_dir, CaptureBox, CaptureDesc, Prefilter};
use euc_lighting::{CaptureEncoding, ReflectionCapture};
use euc_math::{DVec3, Quat, Vec3, WorldPos};

use crate::scene::{Reader, Writer};
use crate::trace::{Rng, Tracer};
use crate::{BakeError, BakeScene};

/// The name of the capture bake step in cache keys and cook reports.
pub const CAPTURE_BAKE_STEP: &str = "euc.lighting.capture_bake";
/// The step's version: bump it whenever the same inputs would bake different bytes.
pub const CAPTURE_BAKE_STEP_VERSION: u32 = 2;
/// Most paths a texel may trace.
pub const MAX_SAMPLES_PER_CAPTURE_TEXEL: u32 = 1 << 16;

const SETTINGS_MAGIC: [u8; 4] = *b"MBKC";
const SETTINGS_VERSION: u16 = 2;

/// A capture to bake: where and what it covers ([`CaptureDesc`]), and how hard to trace it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CaptureBakeSettings {
    pub desc: CaptureDesc,
    /// Paths traced through each texel at the face size. The noise in a texel falls as one over
    /// the square root of this; the prefiltered mips average many texels and are smoother.
    pub samples_per_texel: u32,
    /// Bounces after which every path ends (Russian roulette ends almost all sooner).
    pub max_bounces: u32,
    /// Picks the random numbers; the same seed bakes the same bytes.
    pub seed: u32,
    /// How the mips are stored: BC6H (the default, an eighth of the GPU memory) or halves.
    pub encoding: CaptureEncoding,
}

impl CaptureBakeSettings {
    /// 64 paths a texel, 64 bounces, seed 0, BC6H.
    pub fn new(desc: CaptureDesc) -> Self {
        Self {
            desc,
            samples_per_texel: 64,
            max_bounces: 64,
            seed: 0,
            encoding: CaptureEncoding::Bc6h,
        }
    }

    pub fn with_encoding(mut self, encoding: CaptureEncoding) -> Self {
        self.encoding = encoding;
        self
    }

    pub fn with_samples(mut self, samples_per_texel: u32) -> Self {
        self.samples_per_texel = samples_per_texel;
        self
    }

    /// Why these settings cannot bake, if they cannot.
    pub fn check(&self) -> Result<(), BakeError> {
        self.desc
            .check()
            .map_err(|e| BakeError::BadSettings(e.to_string()))?;
        if self.samples_per_texel == 0 || self.samples_per_texel > MAX_SAMPLES_PER_CAPTURE_TEXEL {
            return Err(BakeError::BadSettings(
                "samples per texel must be 1 to 2^16".into(),
            ));
        }
        if self.max_bounces == 0 {
            return Err(BakeError::BadSettings(
                "a path needs at least one bounce".into(),
            ));
        }
        Ok(())
    }

    /// The step input: `magic "MBKC", version u16`, the position and the box's centre (3 × f64
    /// each), half extents (3 × f32), rotation (x, y, z, w f32), blend f32, face size u32,
    /// samples u32, max bounces u32, seed u32, encoding u8 (0 halves, 1 BC6H); little-endian.
    pub fn encode(&self) -> Vec<u8> {
        let d = &self.desc;
        let mut w = Writer(Vec::with_capacity(99));
        w.0.extend_from_slice(&SETTINGS_MAGIC);
        w.0.extend_from_slice(&SETTINGS_VERSION.to_le_bytes());
        for p in [d.position, d.bounds.centre] {
            for v in [p.0.x, p.0.y, p.0.z] {
                w.0.extend_from_slice(&v.to_le_bytes());
            }
        }
        let (h, r) = (d.bounds.half_extents, d.bounds.rotation);
        for v in [h.x, h.y, h.z, r.x, r.y, r.z, r.w, d.blend_m] {
            w.f32(v);
        }
        for v in [
            d.face_size,
            self.samples_per_texel,
            self.max_bounces,
            self.seed,
        ] {
            w.u32(v);
        }
        w.0.push(match self.encoding {
            CaptureEncoding::Half => 0,
            CaptureEncoding::Bc6h => 1,
        });
        w.0
    }

    /// Reads [`Self::encode`] and checks the settings; never panics.
    pub fn decode(bytes: &[u8]) -> Result<Self, BakeError> {
        let settings = (|| {
            let mut r = Reader { bytes, at: 0 };
            if r.take(4)? != SETTINGS_MAGIC || u16::from_le_bytes(r.array()?) != SETTINGS_VERSION {
                return Err(BakeError::BadSettings(String::new()));
            }
            let position = WorldPos(DVec3::new(r.f64()?, r.f64()?, r.f64()?));
            let centre = WorldPos(DVec3::new(r.f64()?, r.f64()?, r.f64()?));
            let half_extents = Vec3::new(r.f32()?, r.f32()?, r.f32()?);
            let rotation = Quat {
                x: r.f32()?,
                y: r.f32()?,
                z: r.f32()?,
                w: r.f32()?,
            };
            let blend_m = r.f32()?;
            let face_size = r.u32()?;
            let settings = Self {
                desc: CaptureDesc {
                    position,
                    bounds: CaptureBox {
                        centre,
                        half_extents,
                        rotation,
                    },
                    blend_m,
                    face_size,
                },
                samples_per_texel: r.u32()?,
                max_bounces: r.u32()?,
                seed: r.u32()?,
                encoding: match r.take(1)?[0] {
                    0 => CaptureEncoding::Half,
                    1 => CaptureEncoding::Bc6h,
                    _ => return Err(BakeError::BadSettings(String::new())),
                },
            };
            if r.at != bytes.len() {
                return Err(BakeError::BadSettings(String::new()));
            }
            Ok(settings)
        })()
        .map_err(|_| BakeError::BadSettings("not capture bake settings of this version".into()))?;
        settings.check()?;
        Ok(settings)
    }
}

/// Texel `index` (face-major, rows from the top) at the face size: the mean radiance of its
/// paths. Sample `k` passes through the texel at a point drawn by its own random numbers.
fn bake_texel(
    tracer: &Tracer<'_>,
    origin: [f32; 3],
    settings: &CaptureBakeSettings,
    index: u32,
) -> [f32; 3] {
    let size = settings.desc.face_size;
    let per_face = size * size;
    let face = (index / per_face) as usize;
    let (i, j) = (index % per_face % size, index % per_face / size);
    let n = settings.samples_per_texel;
    let mut sum = [0.0f32; 3];
    for k in 0..n {
        let mut rng = Rng::new(index, k, settings.seed);
        let u = (i as f32 + rng.next()) / size as f32 * 2.0 - 1.0;
        let v = (j as f32 + rng.next()) / size as f32 * 2.0 - 1.0;
        let d = cube_face_dir(face, u, v);
        let len = d.dot(d).sqrt();
        let dir = [d.x / len, d.y / len, d.z / len];
        let (radiance, _) = tracer.radiance(origin, dir, &mut rng);
        for c in 0..3 {
            sum[c] += radiance[c];
        }
    }
    let inv = 1.0 / n as f32;
    sum.map(|s| s * inv)
}

/// The capture's position in the scene's frame.
fn capture_origin(scene: &BakeScene, settings: &CaptureBakeSettings) -> [f32; 3] {
    let p = settings.desc.position.relative_to(scene.origin);
    [p.x, p.y, p.z]
}

/// Six faces of radiance from a flat list of texels.
fn faces_of(size: u32, texels: Vec<[f32; 3]>) -> [Vec<[f32; 3]>; 6] {
    let per_face = (size * size) as usize;
    let mut faces: [Vec<[f32; 3]>; 6] = Default::default();
    for (f, chunk) in texels.chunks(per_face).enumerate().take(6) {
        faces[f] = chunk.to_vec();
    }
    faces
}

/// Bakes a reflection capture on this thread. The same as the cook step's, bit for bit.
pub fn bake_reflection_capture(
    scene: &BakeScene,
    settings: &CaptureBakeSettings,
) -> Result<ReflectionCapture, BakeError> {
    scene.check()?;
    settings.check()?;
    let tracer = Tracer::new(scene, settings.max_bounces);
    let origin = capture_origin(scene, settings);
    let size = settings.desc.face_size;
    let texels = (0..6 * size * size)
        .map(|i| bake_texel(&tracer, origin, settings, i))
        .collect();
    let prefilter = Prefilter::new(size, &faces_of(size, texels));
    let levels = (0..prefilter.mips()).map(|m| prefilter.level(m)).collect();
    finish(settings, levels, |level, size, blocks| {
        blocks
            .iter()
            .map(|b| bc6h_encode_block(&block_texels(level, size, *b)))
            .collect()
    })
    .map_err(BakeError::from)
}

/// The capture from its prefiltered `levels`, stored as `settings` asks: halves, or BC6H
/// blocks that `encode` makes for a level, its size and its block numbers, in order.
fn finish(
    settings: &CaptureBakeSettings,
    levels: Vec<Vec<[f32; 3]>>,
    mut encode: impl FnMut(&[[f32; 3]], u32, &[usize]) -> Vec<[u8; 16]>,
) -> Result<ReflectionCapture, euc_lighting::LightingError> {
    match settings.encoding {
        CaptureEncoding::Half => ReflectionCapture::from_levels(settings.desc, levels),
        CaptureEncoding::Bc6h => {
            let blocks = levels
                .iter()
                .enumerate()
                .map(|(m, level)| {
                    let size = settings.desc.face_size >> m;
                    let numbers: Vec<usize> = (0..level.len() / 16).collect();
                    encode(level, size, &numbers).concat()
                })
                .collect();
            ReflectionCapture::from_bc6h(settings.desc, blocks)
        }
    }
}

/// The capture bake cook step: `scene` and `capture` in, `ReflectionCapture::to_bytes` out.
#[derive(Clone, Copy, Debug, Default)]
pub struct CaptureBakeStep;

impl CookStep for CaptureBakeStep {
    fn name(&self) -> &'static str {
        CAPTURE_BAKE_STEP
    }

    fn version(&self) -> u32 {
        CAPTURE_BAKE_STEP_VERSION
    }

    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
        let scene = BakeScene::decode(ctx.input("scene")?).map_err(|e| e.to_string())?;
        let settings =
            CaptureBakeSettings::decode(ctx.input("capture")?).map_err(|e| e.to_string())?;
        let tracer = Tracer::new(&scene, settings.max_bounces);
        let origin = capture_origin(&scene, &settings);
        let size = settings.desc.face_size;
        let indices: Vec<u32> = (0..6 * size * size).collect();
        let texels = ctx.par_map(&indices, |i| bake_texel(&tracer, origin, &settings, *i));
        let prefilter = Prefilter::new(size, &faces_of(size, texels));
        let mut levels = Vec::with_capacity(prefilter.mips() as usize);
        for m in 0..prefilter.mips() {
            let texels: Vec<usize> = (0..prefilter.texels(m)).collect();
            levels.push(ctx.par_map(&texels, |t| prefilter.texel(m, *t)));
        }
        let capture = finish(&settings, levels, |level, size, blocks| {
            ctx.par_map(blocks, |b| {
                bc6h_encode_block(&block_texels(level, size, *b))
            })
        })
        .map_err(|e| e.to_string())?;
        Ok(capture.to_bytes())
    }
}

/// A baked capture.
#[derive(Clone, Debug)]
pub struct CaptureBakeCook {
    pub capture: ReflectionCapture,
    /// The capture in the `MRCP` format, as the cache holds it.
    pub bytes: Vec<u8>,
    pub key: CacheKey,
    pub cache_hit: bool,
    /// `Some(true)` when the double-cook sample baked the step again and found the same bytes.
    pub verified: Option<bool>,
}

/// Bakes reflection captures through the derived-data cache.
#[derive(Clone, Copy)]
pub struct CaptureBaker<'a> {
    /// The cook's step runner (`Cooker::step_runner`).
    pub runner: &'a StepRunner,
}

impl CaptureBaker<'_> {
    /// The capture `scene` and `settings` name: from the cache when it holds it, baked
    /// otherwise.
    pub fn bake(
        &self,
        scene: &BakeScene,
        settings: &CaptureBakeSettings,
    ) -> Result<CaptureBakeCook, BakeError> {
        scene.check()?;
        settings.check()?;
        let (scene_bytes, settings_bytes) = (scene.encode(), settings.encode());
        let inputs = StepInputs::new()
            .with("scene", &scene_bytes)
            .with("capture", &settings_bytes);
        let out = self.runner.run(&CaptureBakeStep, &inputs)?;
        let capture = ReflectionCapture::from_bytes(&out.bytes)?;
        Ok(CaptureBakeCook {
            capture,
            bytes: out.bytes,
            key: out.key,
            cache_hit: out.cache_hit,
            verified: out.verified,
        })
    }

    /// The key the capture is cached under.
    pub fn key(&self, scene: &BakeScene, settings: &CaptureBakeSettings) -> CacheKey {
        let (scene_bytes, settings_bytes) = (scene.encode(), settings.encode());
        self.runner.key(
            &CaptureBakeStep,
            &StepInputs::new()
                .with("scene", &scene_bytes)
                .with("capture", &settings_bytes),
        )
    }
}
