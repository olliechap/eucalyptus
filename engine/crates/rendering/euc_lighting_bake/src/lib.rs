//! The lighting module's bake side (lighting spec, "Baked fallback"; LGT-07): probe volumes
//! path-traced on the CPU as a cached cook step, and lightmaps (LGT-20): lightmap UVs laid out
//! by `euc.lighting.lightmap_uvs` and atlases baked by `euc.lighting.lightmap_bake` with the
//! same tracer and the same determinism (see `uv.rs` and `lightmap.rs`). LGT-21 reads them at
//! run time (`euc_lighting::lightmap`), and `euc.lighting.lightmap_mesh` writes generated UVs
//! into a cooked mesh's second UV set (`mesh.rs`). Reflection captures (LGT-17) are baked by
//! `euc.lighting.capture_bake` with the same tracer and the same determinism (`capture.rs`).
//!
//! A [`BakeScene`] is the static scene: triangles with Lambertian materials, a two-hemisphere
//! sky, a sun and point lights, in physical units. [`bake_probe_volume`] fills a
//! [`ProbeVolume`] (the format `euc_lighting` loads with `ProbeVolume::from_bytes` and
//! `LightingHandle::set_probes`): from each probe, [`ProbeBakeSettings::rays_per_probe`]
//! directions uniform on the sphere, each traced as a full path (every bounce, the sun, the
//! point lights and the emissive triangles sampled by shadow rays at every bounce, Russian
//! roulette), projected onto L2 spherical harmonics. A probe holds all the light arriving at it
//! except the direct sun and point lights, which the resolve adds itself: the same quantity the
//! path-traced reference (LGT-03) sees through a camera, which is what the goldens compare.
//!
//! The bake is [`euc_ddc::Determinism::Strict`]: the tracer uses only correctly rounded `f32`
//! arithmetic and integer hashing (see `trace.rs`), each probe is traced alone with its own
//! random numbers, and the probes are made through [`CookCtx::par_map`] and joined in order, so
//! the bytes never depend on the machine or the worker count. [`ProbeBakeStep`]
//! (`euc.lighting.probe_bake`) takes two inputs, `scene` ([`BakeScene::encode`]) and `probes`
//! ([`ProbeBakeSettings::encode`]), and gives `ProbeVolume::to_bytes`; [`ProbeBaker`] runs it
//! on a cook's step runner (`euc_asset_pipeline::Cooker::step_runner`), so a volume is baked
//! once and then read from the derived-data cache, local or shared.
//!
//! Bakes from cooked content (LGT-22): [`cell_scene`] builds a leaf cell's scene from a cooked
//! world (its `static_meshes` and `static_lighting` payloads, cooked meshes and materials) and
//! [`CellBaker`] bakes its probe volumes, lightmaps and captures through the steps above
//! (`cell.rs`); `eucalyptus-cook light bake` runs it on a folder `eucalyptus-cook world
//! hlod` wrote, and with `--list` lists what it made in the world's manifest (LGT-66).
//!
//! `euc_lighting::bake_probes`, which renders cube maps through the live renderer, stays in
//! `euc_lighting` as the in-editor preview bake: it shades with everything the renderer has
//! (every material and light kind), but its bytes depend on the GPU and driver, so it is not a
//! cook step.

#![forbid(unsafe_code)]

#[cfg(feature = "tools")]
mod agent_tool;
mod capture;
mod cards;
mod cell;
mod cell_payloads;
mod command;
mod lighting_payload;
mod lightmap;
mod mesh;
mod mesh_cook;
mod scene;
mod sdf;
mod trace;
mod uv;

use euc_ddc::{CacheKey, CookCtx, CookStep, StepError, StepInputs, StepRunner};
use euc_lighting::probes::{ShL2, MAX_PROBES};
use euc_lighting::{LightingError, ProbeVolume};
use euc_math::{DVec3, Vec3, WorldPos};

pub use scene::{
    BakeMaterial, BakePoint, BakeScene, BakeSun, MAX_MATERIALS, MAX_POINT_LIGHTS, MAX_TRIANGLES,
};

#[cfg(feature = "tools")]
pub use agent_tool::ProjectBaker;
pub use capture::{
    bake_reflection_capture, CaptureBakeCook, CaptureBakeSettings, CaptureBakeStep, CaptureBaker,
    SunKeys, CAPTURE_BAKE_STEP, CAPTURE_BAKE_STEP_VERSION, MAX_SAMPLES_PER_CAPTURE_TEXEL,
};
pub use cards::{
    place_surface_cards, SurfaceCardBaker, SurfaceCardCook, SurfaceCardSettings, SurfaceCardStep,
    MAX_COVERAGE_SAMPLES, SURFACE_CARD_STEP, SURFACE_CARD_STEP_VERSION,
};
pub use cell::{
    capture_scene, cell_scene, interior_scene, keys as cell_bake_keys, BakeContent, CellBake,
    CellBakeSettings, CellBaker, CellScene, InteriorBake, InteriorScene, TimeKey, MAX_TIME_KEYS,
};
pub use cell_payloads::{
    baked_cell_payloads, baked_interior_payloads, baked_lighting_asset, baked_lighting_key_asset,
    capture_part_asset, capture_payloads, interior_baked_lighting_asset,
    interior_baked_lighting_key_asset, key_directions, reflection_captures_asset, CellPayload,
    InteriorPayload,
};
pub use command::{
    cook_light_bake, cook_light_bake_at, parse_cell, BakePayloads, BakeQuality, LightBakeReport,
    ListedPayloads,
};
/// The `static_lighting` payload the bake reads; its format is the world's.
pub use euc_world::{
    StaticCapture, StaticLight, StaticLightShape, StaticLighting, MAX_STATIC_LIGHTS,
    STATIC_LIGHTING_KIND, STATIC_LIGHTING_MAGIC, STATIC_LIGHTING_NAME, STATIC_LIGHTING_VERSION,
};
pub use lighting_payload::{area_light, capture_desc, point_light, static_capture};
pub use lightmap::{
    bake_lightmap, BakedLightmap, Lightmap, LightmapBakeStep, LightmapBaker, LightmapCook,
    LightmapInstance, LightmapReceivers, LightmapSettings, LightmapUvCook, LightmapUvStep,
    TexelState, LIGHTMAP_BAKE_STEP, LIGHTMAP_BAKE_STEP_VERSION, LIGHTMAP_UV_STEP,
    LIGHTMAP_UV_STEP_VERSION, MAX_RECEIVER_INSTANCES, MAX_RECEIVER_MESHES, MAX_SAMPLES_PER_TEXEL,
    SHADOW_MASK_LIGHTS,
};
pub use mesh::{
    lightmap_cooked_mesh, LightmapMeshCook, LightmapMeshStep, LIGHTMAP_MESH_STEP,
    LIGHTMAP_MESH_STEP_VERSION,
};
pub use mesh_cook::{
    importer_keys, keys as mesh_gi_keys, MeshGiAssetSettings, MeshGiMode, MeshGiProcessor,
    MeshGiSettings, CARDS_KIND, MESH_GI_PROCESSOR, MESH_GI_PROCESSOR_VERSION, SDF_KIND,
};
pub use sdf::{
    bake_mesh_sdf, MeshSdfBaker, MeshSdfCook, MeshSdfSettings, MeshSdfStep,
    MAX_MESH_SDF_RESOLUTION, MESH_SDF_STEP, MESH_SDF_STEP_VERSION, SIGN_RAYS,
};
pub use uv::{
    generate_lightmap_uvs, LightmapMesh, LightmapUvs, UvSettings, MAX_LIGHTMAP_SIZE,
    MAX_MESH_VERTICES, MAX_PADDING,
};

use scene::{Reader, Writer};
use trace::{Rng, Tracer};

/// The name of the probe bake step in cache keys and cook reports.
pub const PROBE_BAKE_STEP: &str = "euc.lighting.probe_bake";
/// The step's version: bump it whenever the same inputs would bake different bytes.
pub const PROBE_BAKE_STEP_VERSION: u32 = 2;
/// Most rays a probe may trace.
pub const MAX_RAYS_PER_PROBE: u32 = 1 << 20;

const SETTINGS_MAGIC: [u8; 4] = *b"MBKP";
const SETTINGS_VERSION: u16 = 1;

/// Why a bake did not run.
#[derive(Debug, thiserror::Error)]
pub enum BakeError {
    #[error("bad bake scene: {0}")]
    BadScene(String),
    #[error("bad bake settings: {0}")]
    BadSettings(String),
    /// A lightmapped mesh or its UVs (LGT-20).
    #[error("bad lightmap mesh: {0}")]
    BadMesh(String),
    /// Lightmap receivers: meshes and instances (LGT-20).
    #[error("bad lightmap receivers: {0}")]
    BadReceivers(String),
    /// Bytes that are not a cooked lightmap (LGT-20).
    #[error("bad lightmap: {0}")]
    BadLightmap(String),
    #[error(transparent)]
    Step(#[from] StepError),
    /// The cache answered with bytes that are not a probe volume.
    #[error("the cached probe volume does not decode: {0}")]
    Decode(#[from] LightingError),
}

/// The probe grid and how hard to trace it. Probe `(x, y, z)` sits at
/// `origin + (x, y, z) * spacing_m`, as in [`ProbeVolume`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProbeBakeSettings {
    pub origin: WorldPos,
    pub spacing_m: f32,
    pub dims: [u32; 3],
    /// Paths traced from each probe. The noise in a probe's irradiance falls as one over the
    /// square root of this.
    pub rays_per_probe: u32,
    /// Bounces after which every path ends; Russian roulette ends almost all sooner, so the
    /// default (64) leaves the bake unbiased in practice.
    pub max_bounces: u32,
    /// A probe is invalid (buried) when more than this share of its rays first hit the back of
    /// a one-sided surface or something closer than a tenth of the spacing.
    pub buried_fraction: f32,
    /// Picks the random numbers; the same seed bakes the same bytes.
    pub seed: u32,
}

impl ProbeBakeSettings {
    pub fn new(origin: WorldPos, spacing_m: f32, dims: [u32; 3]) -> Self {
        Self {
            origin,
            spacing_m,
            dims,
            rays_per_probe: 4096,
            max_bounces: 64,
            buried_fraction: 0.25,
            seed: 0,
        }
    }

    pub fn with_rays(mut self, rays_per_probe: u32) -> Self {
        self.rays_per_probe = rays_per_probe;
        self
    }

    /// The number of probes; `u64::MAX` when that does not fit.
    pub fn count(&self) -> u64 {
        self.dims
            .iter()
            .try_fold(1u64, |n, d| n.checked_mul(u64::from(*d)))
            .unwrap_or(u64::MAX)
    }

    /// Why these settings cannot bake, if they cannot.
    pub fn check(&self) -> Result<(), BakeError> {
        let bad = |why: &str| Err(BakeError::BadSettings(why.to_string()));
        let count = self.count();
        if count == 0 || count > u64::from(MAX_PROBES) {
            return bad("a volume needs at least one probe and at most 2^20");
        }
        if !(self.spacing_m.is_finite() && self.spacing_m > 0.0) {
            return bad("the spacing must be positive");
        }
        let o = self.origin.0;
        if ![o.x, o.y, o.z].iter().all(|v| v.is_finite()) {
            return bad("the origin is not finite");
        }
        if self.rays_per_probe == 0 || self.rays_per_probe > MAX_RAYS_PER_PROBE {
            return bad("rays per probe must be 1 to 2^20");
        }
        if self.max_bounces == 0 {
            return bad("a path needs at least one bounce");
        }
        if !(0.0..=1.0).contains(&self.buried_fraction) {
            return bad("the buried fraction must be 0 to 1");
        }
        Ok(())
    }

    /// The step input: `magic "MBKP", version u16`, the origin (3 × f64), spacing f32, dims
    /// 3 × u32, rays u32, max bounces u32, buried fraction f32, seed u32; little-endian.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer(Vec::with_capacity(62));
        w.0.extend_from_slice(&SETTINGS_MAGIC);
        w.0.extend_from_slice(&SETTINGS_VERSION.to_le_bytes());
        for v in [self.origin.0.x, self.origin.0.y, self.origin.0.z] {
            w.0.extend_from_slice(&v.to_le_bytes());
        }
        w.f32(self.spacing_m);
        for d in self.dims {
            w.u32(d);
        }
        w.u32(self.rays_per_probe);
        w.u32(self.max_bounces);
        w.f32(self.buried_fraction);
        w.u32(self.seed);
        w.0
    }

    /// Reads [`Self::encode`] and checks the settings; never panics.
    pub fn decode(bytes: &[u8]) -> Result<Self, BakeError> {
        let settings = (|| {
            let mut r = Reader { bytes, at: 0 };
            if r.take(4)? != SETTINGS_MAGIC || u16::from_le_bytes(r.array()?) != SETTINGS_VERSION {
                return Err(BakeError::BadScene(String::new()));
            }
            let origin = WorldPos(DVec3::new(r.f64()?, r.f64()?, r.f64()?));
            let settings = Self {
                origin,
                spacing_m: r.f32()?,
                dims: [r.u32()?, r.u32()?, r.u32()?],
                rays_per_probe: r.u32()?,
                max_bounces: r.u32()?,
                buried_fraction: r.f32()?,
                seed: r.u32()?,
            };
            if r.at != bytes.len() {
                return Err(BakeError::BadScene(String::new()));
            }
            Ok(settings)
        })()
        .map_err(|_| BakeError::BadSettings("not probe bake settings of this version".into()))?;
        settings.check()?;
        Ok(settings)
    }
}

/// One baked probe: its L2 SH radiance, whether it is valid, and its shadow channels.
type BakedProbe = (ShL2, bool, [f32; 4]);

/// The shadow channels a bake of `scene` holds (LGT-23): the sun's first when there is one,
/// then the first point lights, as many as a lightmap's shadow mask; the same lights a
/// lightmap bake of the scene puts in its mask.
fn shadow_channels(scene: &BakeScene) -> (bool, u32) {
    let sun = scene.sun.is_some();
    let points = (SHADOW_MASK_LIGHTS - usize::from(sun)).min(scene.points.len()) as u32;
    (sun, points)
}

/// One probe: its L2 SH radiance, whether it is valid, and the visibility of each shadow
/// channel's light from the probe's position (one shadow ray each, so 0 or 1; the run time
/// blends neighbouring probes). `index` is the probe's index in the volume (`x` fastest),
/// which also picks its random numbers.
fn bake_probe(
    tracer: &Tracer<'_>,
    scene: &BakeScene,
    settings: &ProbeBakeSettings,
    index: u32,
) -> BakedProbe {
    let [dx, dy, _] = settings.dims;
    let (x, y, z) = (index % dx, index / dx % dy, index / (dx * dy));
    let at = settings
        .origin
        .offset(Vec3::new(x as f32, y as f32, z as f32) * settings.spacing_m)
        .relative_to(scene.origin);
    let origin = [at.x, at.y, at.z];
    let rays = settings.rays_per_probe;
    let weight = 4.0 * std::f32::consts::PI / rays as f32;
    let near = settings.spacing_m * 0.1;
    let mut sh = ShL2::default();
    let mut buried = 0u32;
    for ray in 0..rays {
        let mut rng = Rng::new(index, ray, settings.seed);
        let dir = rng.sphere();
        let (radiance, first) = tracer.radiance(origin, dir, &mut rng);
        if let Some(hit) = first
            && (hit.inside || hit.distance < near)
        {
            buried += 1;
        }
        sh.add_sample(Vec3::new(dir[0], dir[1], dir[2]), radiance, weight);
    }
    let valid = buried as f32 <= settings.buried_fraction * rays as f32;
    let (_, points) = shadow_channels(scene);
    let mut shadow = [0.0f32; 4];
    let mut channel = 0;
    if let Some(s) = scene.sun {
        shadow[channel] = f32::from(u8::from(!tracer.occluded(origin, s.direction, f32::MAX)));
        channel += 1;
    }
    for light in &scene.points[..points as usize] {
        let to = trace::sub(light.position, origin);
        let dist = trace::dot(to, to).sqrt();
        let l = trace::scale(to, 1.0 / dist.max(1e-12));
        shadow[channel] = f32::from(u8::from(!tracer.occluded(origin, l, dist)));
        channel += 1;
    }
    (sh, valid, shadow)
}

fn assemble(
    scene: &BakeScene,
    settings: &ProbeBakeSettings,
    probes: Vec<BakedProbe>,
) -> ProbeVolume {
    let mut volume = ProbeVolume::new(settings.origin, settings.spacing_m, settings.dims);
    let (sun, points) = shadow_channels(scene);
    volume.shadow_sun = sun;
    volume.shadow_points = points;
    let channels = volume.shadow_channels() > 0;
    for (i, (sh, valid, shadow)) in probes.into_iter().enumerate() {
        volume.probes[i] = sh;
        volume.valid[i] = valid;
        if channels {
            volume.shadow.push(shadow);
        }
    }
    volume
}

/// Bakes a probe volume on this thread. The same as the cook step's volume, bit for bit.
pub fn bake_probe_volume(
    scene: &BakeScene,
    settings: &ProbeBakeSettings,
) -> Result<ProbeVolume, BakeError> {
    scene.check()?;
    settings.check()?;
    let tracer = Tracer::new(scene, settings.max_bounces);
    let probes = (0..settings.count() as u32)
        .map(|i| bake_probe(&tracer, scene, settings, i))
        .collect();
    Ok(assemble(scene, settings, probes))
}

/// The probe bake cook step: `scene` and `probes` in, `ProbeVolume::to_bytes` out.
#[derive(Clone, Copy, Debug, Default)]
pub struct ProbeBakeStep;

impl CookStep for ProbeBakeStep {
    fn name(&self) -> &'static str {
        PROBE_BAKE_STEP
    }

    fn version(&self) -> u32 {
        PROBE_BAKE_STEP_VERSION
    }

    fn run(&self, ctx: &mut CookCtx<'_>) -> Result<Vec<u8>, String> {
        let scene = BakeScene::decode(ctx.input("scene")?).map_err(|e| e.to_string())?;
        let settings =
            ProbeBakeSettings::decode(ctx.input("probes")?).map_err(|e| e.to_string())?;
        let tracer = Tracer::new(&scene, settings.max_bounces);
        let indices: Vec<u32> = (0..settings.count() as u32).collect();
        let probes = ctx.par_map(&indices, |i| bake_probe(&tracer, &scene, &settings, *i));
        let volume = assemble(&scene, &settings, probes);
        let invalid = volume.valid.iter().filter(|v| !**v).count();
        if invalid == volume.len() {
            ctx.warn("every probe is buried in geometry; the volume lights nothing");
        }
        Ok(volume.to_bytes())
    }
}

/// A baked volume.
#[derive(Clone, Debug)]
pub struct ProbeBakeCook {
    pub volume: ProbeVolume,
    /// The volume in the `MPRB` format, as the cache holds it.
    pub bytes: Vec<u8>,
    pub key: CacheKey,
    pub cache_hit: bool,
    /// `Some(true)` when the double-cook sample baked the step again and found the same bytes.
    pub verified: Option<bool>,
}

/// Bakes probe volumes through the derived-data cache.
#[derive(Clone, Copy)]
pub struct ProbeBaker<'a> {
    /// The cook's step runner (`Cooker::step_runner`): its cache, local and shared, its workers
    /// and its double-cook sample.
    pub runner: &'a StepRunner,
}

impl ProbeBaker<'_> {
    /// The volume `scene` and `settings` name: from the cache when it holds it, baked otherwise.
    pub fn bake(
        &self,
        scene: &BakeScene,
        settings: &ProbeBakeSettings,
    ) -> Result<ProbeBakeCook, BakeError> {
        scene.check()?;
        settings.check()?;
        let (scene_bytes, settings_bytes) = (scene.encode(), settings.encode());
        let inputs = StepInputs::new()
            .with("scene", &scene_bytes)
            .with("probes", &settings_bytes);
        let out = self.runner.run(&ProbeBakeStep, &inputs)?;
        let volume = ProbeVolume::from_bytes(&out.bytes)?;
        Ok(ProbeBakeCook {
            volume,
            bytes: out.bytes,
            key: out.key,
            cache_hit: out.cache_hit,
            verified: out.verified,
        })
    }

    /// The key the volume is cached under.
    pub fn key(&self, scene: &BakeScene, settings: &ProbeBakeSettings) -> CacheKey {
        let (scene_bytes, settings_bytes) = (scene.encode(), settings.encode());
        self.runner.key(
            &ProbeBakeStep,
            &StepInputs::new()
                .with("scene", &scene_bytes)
                .with("probes", &settings_bytes),
        )
    }
}
