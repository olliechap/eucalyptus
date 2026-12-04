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

use euc_asset_pipeline::{bc6h_encode_block, TEXTURE_PROCESSOR_VERSION};
use euc_ddc::{CacheKey, CookCtx, CookStep, StepInputs, StepRunner};
use euc_lighting::captures::{
    block_texels, cube_face_dir, CaptureBox, CaptureDesc, Prefilter, FIXED_TERMS, MAX_SUN_KEYS,
};
use euc_lighting::{CaptureEncoding, CaptureLight, CaptureTerms, ReflectionCapture};
use euc_math::{DVec3, Quat, Vec3, WorldPos};

use crate::scene::{Reader, Writer};
use crate::trace::{Rng, Tracer};
use crate::{BakeError, BakeScene};

/// The name of the capture bake step in cache keys and cook reports.
pub const CAPTURE_BAKE_STEP: &str = "euc.lighting.capture_bake";
/// The step's version: bump it whenever the same inputs would bake different bytes. The step's
/// version in cache keys also carries the texture cook's ([`TEXTURE_PROCESSOR_VERSION`]), whose
/// BC6H encoder writes the capture's blocks, so an encoder change re-keys the bake (APIPE-40).
pub const CAPTURE_BAKE_STEP_VERSION: u32 = 3;
/// Most paths a texel may trace.
pub const MAX_SAMPLES_PER_CAPTURE_TEXEL: u32 = 1 << 16;

const SETTINGS_MAGIC: [u8; 4] = *b"MBKC";
const SETTINGS_VERSION: u16 = 2;
/// The settings with light terms (LGT-31); written only when [`CaptureBakeSettings::relight`]
/// is set, so every other capture keeps its bytes and its cache key.
const SETTINGS_VERSION_RELIGHT: u16 = 3;

/// The sun directions a relightable capture bakes a sun term for (LGT-31): up to
/// [`MAX_SUN_KEYS`] unit directions toward the sun, in order. A game bakes the directions its
/// sun takes (for a day arc, every hour or two of it); none relights the sky only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SunKeys {
    keys: [[f32; 3]; MAX_SUN_KEYS],
    count: u8,
}

impl SunKeys {
    /// `keys`, each made unit (one within 1e-6 of unit length is kept as given); refused when there are more than [`MAX_SUN_KEYS`] or one is not a
    /// finite non-zero direction.
    pub fn new(keys: &[[f32; 3]]) -> Result<Self, BakeError> {
        if keys.len() > MAX_SUN_KEYS {
            return Err(BakeError::BadSettings(format!(
                "at most {MAX_SUN_KEYS} sun keys"
            )));
        }
        let mut out = [[0.0; 3]; MAX_SUN_KEYS];
        for (o, k) in out.iter_mut().zip(keys) {
            let len = (k[0] * k[0] + k[1] * k[1] + k[2] * k[2]).sqrt();
            if !len.is_finite() || len <= 0.0 {
                return Err(BakeError::BadSettings(
                    "a sun key is not a direction".into(),
                ));
            }
            // A unit key is kept as it is, so decoding the settings gives the same bits.
            *o = if (len - 1.0).abs() > 1e-6 {
                k.map(|c| c / len)
            } else {
                *k
            };
            // A key so short that its length underflows does not come out unit, and would be
            // made unit again on every read: refused, so the settings keep one encoding.
            let unit = (o[0] * o[0] + o[1] * o[1] + o[2] * o[2]).sqrt();
            if (unit - 1.0).abs() > 1e-6 {
                return Err(BakeError::BadSettings(
                    "a sun key is too short to be a direction".into(),
                ));
            }
        }
        Ok(Self {
            keys: out,
            count: keys.len() as u8,
        })
    }

    /// No sun key: the capture follows the sky and the sun's colour is ignored.
    pub fn none() -> Self {
        Self {
            keys: [[0.0; 3]; MAX_SUN_KEYS],
            count: 0,
        }
    }

    pub fn keys(&self) -> &[[f32; 3]] {
        &self.keys[..self.count as usize]
    }
}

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
    /// Bake light terms beside the radiance, so the run time can relight the capture
    /// (LGT-31): the static sources, the two sky hemispheres and the sun at each key.
    pub relight: Option<SunKeys>,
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
            relight: None,
        }
    }

    /// The same settings, baking light terms for `keys` (LGT-31).
    pub fn with_relight(mut self, keys: SunKeys) -> Self {
        self.relight = Some(keys);
        self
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
    /// With [`Self::relight`] the version is 3 and the sun keys follow: a count u8, then
    /// 3 × f32 each (LGT-31).
    pub fn encode(&self) -> Vec<u8> {
        let d = &self.desc;
        let mut w = Writer(Vec::with_capacity(99));
        w.0.extend_from_slice(&SETTINGS_MAGIC);
        let version = if self.relight.is_some() {
            SETTINGS_VERSION_RELIGHT
        } else {
            SETTINGS_VERSION
        };
        w.0.extend_from_slice(&version.to_le_bytes());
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
        if let Some(keys) = &self.relight {
            w.0.push(keys.count);
            for v in keys.keys().iter().flatten() {
                w.f32(*v);
            }
        }
        w.0
    }

    /// Reads [`Self::encode`] and checks the settings; never panics.
    pub fn decode(bytes: &[u8]) -> Result<Self, BakeError> {
        let settings = (|| {
            let mut r = Reader { bytes, at: 0 };
            if r.take(4)? != SETTINGS_MAGIC {
                return Err(BakeError::BadSettings(String::new()));
            }
            let version = u16::from_le_bytes(r.array()?);
            if version != SETTINGS_VERSION && version != SETTINGS_VERSION_RELIGHT {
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
            let mut settings = Self {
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
                relight: None,
            };
            if version == SETTINGS_VERSION_RELIGHT {
                let count = r.take(1)?[0] as usize;
                if count > MAX_SUN_KEYS {
                    return Err(BakeError::BadSettings(String::new()));
                }
                let mut keys = Vec::with_capacity(count);
                for _ in 0..count {
                    keys.push([r.f32()?, r.f32()?, r.f32()?]);
                }
                settings.relight = Some(SunKeys::new(&keys)?);
            }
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

/// Texel `index` split by source (LGT-31): the radiance (bit for bit [`bake_texel`]'s), then
/// the static, upper sky, lower sky and sun-key terms' means, `4 + keys` values.
fn bake_texel_terms(
    tracer: &Tracer<'_>,
    origin: [f32; 3],
    settings: &CaptureBakeSettings,
    keys: &[[f32; 3]],
    index: u32,
) -> Vec<[f32; 3]> {
    let size = settings.desc.face_size;
    let per_face = size * size;
    let face = (index / per_face) as usize;
    let (i, j) = (index % per_face % size, index % per_face / size);
    let n = settings.samples_per_texel;
    let mut sum = [0.0f32; 3];
    let mut terms = vec![[0.0f32; 3]; FIXED_TERMS + keys.len()];
    for k in 0..n {
        let mut rng = Rng::new(index, k, settings.seed);
        let u = (i as f32 + rng.next()) / size as f32 * 2.0 - 1.0;
        let v = (j as f32 + rng.next()) / size as f32 * 2.0 - 1.0;
        let d = cube_face_dir(face, u, v);
        let len = d.dot(d).sqrt();
        let dir = [d.x / len, d.y / len, d.z / len];
        let radiance = tracer.radiance_terms(origin, dir, keys, &mut rng, &mut terms);
        for c in 0..3 {
            sum[c] += radiance[c];
        }
    }
    let inv = 1.0 / n as f32;
    let mut out = Vec::with_capacity(1 + terms.len());
    out.push(sum.map(|s| s * inv));
    out.extend(terms.iter().map(|t| t.map(|s| s * inv)));
    out
}

/// The light a scene's bake is under, as the run time describes a light (LGT-31).
fn bake_light(scene: &BakeScene) -> CaptureLight {
    CaptureLight {
        sun_direction: scene
            .sun
            .map(|s| Vec3::new(-s.direction[0], -s.direction[1], -s.direction[2])),
        sun: scene.sun.map_or([0.0; 3], |s| s.illuminance),
        sky: scene.sky_upper,
        sky_lower: scene.sky_lower,
    }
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
    let encode = |level: &[[f32; 3]], size: u32, blocks: &[usize]| -> Vec<[u8; 16]> {
        blocks
            .iter()
            .map(|b| bc6h_encode_block(&block_texels(level, size, *b)))
            .collect()
    };
    let prefiltered = |texels: Vec<[f32; 3]>| -> Vec<Vec<[f32; 3]>> {
        let prefilter = Prefilter::new(size, &faces_of(size, texels));
        (0..prefilter.mips()).map(|m| prefilter.level(m)).collect()
    };
    let Some(keys) = settings.relight else {
        let texels = (0..6 * size * size)
            .map(|i| bake_texel(&tracer, origin, settings, i))
            .collect();
        return finish(settings, prefiltered(texels), encode).map_err(BakeError::from);
    };
    let split: Vec<Vec<[f32; 3]>> = (0..6 * size * size)
        .map(|i| bake_texel_terms(&tracer, origin, settings, keys.keys(), i))
        .collect();
    let groups = (0..split[0].len())
        .map(|g| prefiltered(split.iter().map(|t| t[g]).collect()))
        .collect();
    assemble(scene, settings, &keys, groups, encode)
}

/// A relightable capture from its prefiltered groups: the radiance, then each term
/// (LGT-31), each stored as `settings` asks.
fn assemble(
    scene: &BakeScene,
    settings: &CaptureBakeSettings,
    keys: &SunKeys,
    groups: Vec<Vec<Vec<[f32; 3]>>>,
    mut encode: impl FnMut(&[[f32; 3]], u32, &[usize]) -> Vec<[u8; 16]>,
) -> Result<ReflectionCapture, BakeError> {
    let mut groups = groups.into_iter();
    let main = finish(settings, groups.next().unwrap_or_default(), &mut encode)?;
    let terms = groups
        .map(|levels| finish(settings, levels, &mut encode))
        .collect::<Result<Vec<_>, _>>()?;
    let sun_keys = keys
        .keys()
        .iter()
        .map(|k| Vec3::new(k[0], k[1], k[2]))
        .collect();
    Ok(main.with_terms(CaptureTerms {
        bake_light: bake_light(scene),
        sun_keys,
        terms,
    })?)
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
        // Either half changing changes the bytes.
        (TEXTURE_PROCESSOR_VERSION << 16) | CAPTURE_BAKE_STEP_VERSION
    }

    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
        let scene = BakeScene::decode(ctx.input("scene")?).map_err(|e| e.to_string())?;
        let settings =
            CaptureBakeSettings::decode(ctx.input("capture")?).map_err(|e| e.to_string())?;
        let tracer = Tracer::new(&scene, settings.max_bounces);
        let origin = capture_origin(&scene, &settings);
        let size = settings.desc.face_size;
        let indices: Vec<u32> = (0..6 * size * size).collect();
        let prefiltered = |ctx: &mut CookCtx<'_>, texels: Vec<[f32; 3]>| {
            let prefilter = Prefilter::new(size, &faces_of(size, texels));
            let mut levels = Vec::with_capacity(prefilter.mips() as usize);
            for m in 0..prefilter.mips() {
                let texels: Vec<usize> = (0..prefilter.texels(m)).collect();
                levels.push(ctx.par_map(&texels, |t| prefilter.texel(m, *t)));
            }
            levels
        };
        let Some(keys) = settings.relight else {
            let texels = ctx.par_map(&indices, |i| bake_texel(&tracer, origin, &settings, *i));
            let levels = prefiltered(ctx, texels);
            let capture = finish(&settings, levels, |level, size, blocks| {
                ctx.par_map(blocks, |b| {
                    bc6h_encode_block(&block_texels(level, size, *b))
                })
            })
            .map_err(|e| e.to_string())?;
            return Ok(capture.to_bytes());
        };
        let split = ctx.par_map(&indices, |i| {
            bake_texel_terms(&tracer, origin, &settings, keys.keys(), *i)
        });
        let mut groups = Vec::with_capacity(split[0].len());
        for g in 0..split[0].len() {
            let texels = split.iter().map(|t| t[g]).collect();
            groups.push(prefiltered(ctx, texels));
        }
        let capture = assemble(&scene, &settings, &keys, groups, |level, size, blocks| {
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
