//! `.mvfx` version 1: an effect as emitters, each a list of modules. Graphs (version 2) convert
//! to and from it ([`crate::VfxGraph`]).
//!
//! [`VfxSystem::compile`] checks the modules and packs each emitter into one fixed parameter
//! block that a single shared GPU kernel reads. A graph compiler that emits fused kernels per
//! effect is still to do (VFX-04).

use serde::{Deserialize, Serialize};

use crate::flipbook::{Flipbook, FlipbookEnd, FlipbookMode};

/// The module-list version: what [`VfxSystem`] reads and what graphs lower to.
pub const ASSET_VERSION: u32 = 1;

/// The neutral example effect, for tests and docs. It is not game content.
pub const EXAMPLE_EFFECT: &str = include_str!("../assets/example_fountain.mvfx");

/// Most particles one emitter may ask for.
pub const MAX_EMITTER_PARTICLES: u32 = 1 << 20;

/// Most keys in a colour or size curve.
pub const MAX_KEYS: usize = 4;

/// Bytes of one emitter's GPU parameter block.
pub const EMITTER_PARAMS_BYTES: usize = 304;

/// Fixed simulation steps per second. Every `Cosmetic` effect steps at this rate whatever the
/// frame rate, so two clients agree.
pub const STEP_HZ: u32 = 60;

/// Errors from reading or checking an effect asset.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum VfxAssetError {
    #[error("effect parse failed: {0}")]
    Parse(String),
    #[error("effect version {found} is not supported; this build reads version {ASSET_VERSION}")]
    UnsupportedVersion { found: u32 },
    #[error("effect has no name")]
    NoName,
    #[error("effect {0} has no emitters")]
    NoEmitters(String),
    #[error("emitter {emitter} asks for {asked} particles; the most is {MAX_EMITTER_PARTICLES}")]
    TooManyParticles { emitter: String, asked: u32 },
    #[error("emitter {emitter} has no {module} module")]
    MissingModule {
        emitter: String,
        module: &'static str,
    },
    #[error("emitter {emitter} has more than one {module} module")]
    DuplicateModule {
        emitter: String,
        module: &'static str,
    },
    #[error("emitter {emitter} never spawns: add SpawnRate or SpawnBurst")]
    NeverSpawns { emitter: String },
    #[error("emitter {emitter}: {module} has a bad value: {reason}")]
    BadValue {
        emitter: String,
        module: &'static str,
        reason: &'static str,
    },
}

/// Which budget an effect counts against.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VfxCategory {
    Weapons,
    Impacts,
    Explosions,
    Ambient,
    Weather,
    Cinematic,
    Ui,
}

impl VfxCategory {
    pub const ALL: [VfxCategory; 7] = [
        VfxCategory::Weapons,
        VfxCategory::Impacts,
        VfxCategory::Explosions,
        VfxCategory::Ambient,
        VfxCategory::Weather,
        VfxCategory::Cinematic,
        VfxCategory::Ui,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    /// The setting that caps this category's live particles. UI effects have none.
    pub fn budget_key(self) -> Option<&'static str> {
        match self {
            VfxCategory::Weapons => Some("vfx.budget.weapons.particles"),
            VfxCategory::Impacts => Some("vfx.budget.impacts.particles"),
            VfxCategory::Explosions => Some("vfx.budget.explosions.particles"),
            VfxCategory::Ambient => Some("vfx.budget.ambient.particles"),
            VfxCategory::Weather => Some("vfx.budget.weather.particles"),
            VfxCategory::Cinematic => Some("vfx.budget.cinematic.particles"),
            VfxCategory::Ui => None,
        }
    }
}

/// `Cosmetic` effects are seeded and sub-stepped so every client draws the same particles.
/// `Free` effects use the same path today; they may later trade that for cheaper stepping.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum VfxDeterminism {
    #[default]
    Cosmetic,
    Free,
}

/// How a sprite blends into the scene colour. All three draw in one premultiplied pass.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpriteBlend {
    #[default]
    Alpha,
    Additive,
    Premultiplied,
}

/// How an emitter's particles draw: the render module it has (`Sprite`, `Ribbon`, `Beam` or
/// `Mesh`; an emitter with none draws sprites).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum VfxRenderer {
    #[default]
    Sprite,
    Ribbon,
    Beam,
    Mesh,
}

impl VfxRenderer {
    pub const ALL: [VfxRenderer; 4] = [
        VfxRenderer::Sprite,
        VfxRenderer::Ribbon,
        VfxRenderer::Beam,
        VfxRenderer::Mesh,
    ];

    /// Its number in the parameter block's `renderer.x`.
    pub fn index(self) -> usize {
        self as usize
    }
}

/// The solid a `Mesh` particle is. Both are convex, so each draws its front faces only and
/// needs no depth of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MeshShape {
    /// A unit cube: debris.
    #[default]
    Box,
    /// A hexagonal prism of diameter 1 and length 1: shell casings.
    Prism,
}

/// One module of an emitter. Each kind may appear once per emitter, except `SpawnBurst`; an
/// emitter has at most one of `Sprite`, `Ribbon`, `Beam` and `Mesh`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub enum EmitterModule {
    /// Particles per second while the emitter spawns.
    SpawnRate { per_second: f32 },
    /// `count` particles at `at_s` seconds after the effect starts.
    SpawnBurst { at_s: f32, count: u32 },
    /// The rate stops after this many seconds. Without it, the rate runs until stopped.
    SpawnDuration { seconds: f32 },
    /// Each particle lives a random time in the range.
    Lifetime { min_s: f32, max_s: f32 },
    /// Start positions in a ball around the effect origin.
    ShapeSphere { radius_m: f32 },
    /// Start positions in a box around the effect origin, in effect space.
    ShapeBox { half_extents_m: [f32; 3] },
    /// Start velocity inside a cone around `direction`, in effect space.
    VelocityCone {
        direction: [f32; 3],
        angle_deg: f32,
        min_mps: f32,
        max_mps: f32,
    },
    /// Start velocity away from the effect origin.
    VelocityRadial { min_mps: f32, max_mps: f32 },
    /// Start diameter.
    InitSize { min_m: f32, max_m: f32 },
    /// Constant acceleration in world space.
    Gravity { acceleration: [f32; 3] },
    /// Fraction of velocity lost per second.
    Drag { per_second: f32 },
    /// Bounce off the main view's depth buffer. Off-screen particles do not collide.
    CollideDepth { bounce: f32, friction: f32 },
    /// Collides with the runtime's scene field (VFX-20): the highest surface physics reports
    /// below each spot around the camera, on screen or off it. A particle that crosses it this
    /// step lands on it, or dies when `kill`. One that starts under it (indoors) is left alone.
    /// With `CollideDepth` in the same emitter, both take the same bounce and friction.
    CollideScene {
        bounce: f32,
        friction: f32,
        #[serde(default)]
        kill: bool,
    },
    /// Pulls the velocity toward the wind where the particle is (VFX-12): after a time `t`
    /// the difference is `exp(-response_per_s * t)` of what it was. With gravity `g` the
    /// particle settles at `wind + g / response_per_s`. The wind is the runtime's: one
    /// velocity or the environment's wind volume. `gust` is how much further than the air the
    /// particle takes a gust (VFX-23): the wind is multiplied by `1 + gust × g`, where `g` is
    /// the volume's gust, the share of the mean wind the gust adds there. 0 ignores it, and one
    /// velocity has none.
    Wind {
        response_per_s: f32,
        #[serde(default)]
        gust: f32,
    },
    /// Keeps particles in a box of these half-extents about the effect's origin, in world
    /// axes (VFX-12): one that leaves comes back in on the far side. The box moves with the
    /// effect, so an effect that follows the camera keeps its density.
    WrapVolume { half_extents_m: [f32; 3] },
    /// Falls from the sky (VFX-23): a particle that something keeps the rain off dies, and none
    /// starts there. What covers it is the environment's rain occlusion map (ENV-34); without
    /// one nothing is covered.
    RainCover,
    /// Starts where rain meets a surface (VFX-23): the start position keeps its x and z in the
    /// world and takes the height of the topmost surface there, from the environment's rain
    /// occlusion map (ENV-34). One whose surface is further than `reach_m` above or below the
    /// effect's origin does not start, nor any without a map.
    RainSurface { reach_m: f32 },
    /// Linear colour and alpha over normalised age, up to four keys.
    ColorOverLife { keys: Vec<(f32, [f32; 4])> },
    /// Size multiplier over normalised age, up to four keys.
    SizeOverLife { keys: Vec<(f32, f32)> },
    /// Camera-facing sprite. `soft_m` fades it where it nears opaque surfaces.
    Sprite {
        blend: SpriteBlend,
        soft_m: f32,
        /// The Particle-domain material instance the sprites draw with. None: VFX's built-in
        /// soft dot in `blend`. With a material, `blend` is ignored: the material's options win.
        #[serde(default)]
        material: Option<String>,
        /// Lit materials: how far each corner's normal bends from facing the camera toward the
        /// corner (0 a flat card, 1 a sphere's silhouette). 0 to 1.
        #[serde(default = "default_normal_bend")]
        normal_bend: f32,
    },
    /// Trail: the emitter's particles joined oldest to newest into one camera-facing strip per
    /// emitter instance, as wide as each particle. Wants a rate-spawned emitter with a fixed
    /// lifetime. `u` runs along it by each particle's
    /// normalised age, `v` across it.
    Ribbon {
        blend: SpriteBlend,
        /// The Particle-domain material instance it draws with. None: VFX's built-in strip,
        /// soft across its width, in `blend`.
        #[serde(default)]
        material: Option<String>,
    },
    /// Tracer: each particle a camera-facing strip along its velocity, from where it was
    /// `length_s` seconds ago to where it is (at least as long as it is wide), as wide as the
    /// particle. `u` runs from tail to head, `v` across.
    Beam {
        blend: SpriteBlend,
        /// The Particle-domain material instance it draws with. None: VFX's built-in soft dot
        /// in `blend`, stretched along the beam.
        #[serde(default)]
        material: Option<String>,
        #[serde(default = "default_beam_length")]
        length_s: f32,
    },
    /// Each particle a small solid (shell casings, debris) of the particle's size, its long
    /// axis `stretch` times that along its velocity, turning `spin_rps` times a second about
    /// that axis from a seeded start angle.
    Mesh {
        #[serde(default)]
        shape: MeshShape,
        /// The Particle-domain material instance it draws with. None: VFX's built-in flat
        /// colour, unlit.
        #[serde(default)]
        material: Option<String>,
        #[serde(default = "one")]
        stretch: f32,
        #[serde(default)]
        spin_rps: f32,
    },
    /// Sub-UV flipbook: the material's texture is a grid of `columns` × `rows` frames,
    /// row-major from the top-left. Applies to the emitter's sprites or beams.
    /// Smoke in the fog (ENV-18): each particle adds a soft ball of medium, as wide as the
    /// particle, to the environment's volumetric fog, which lights, shadows and blends it like
    /// fog. At the centre its extinction is `density_per_m` times the particle's alpha
    /// (`ColorOverLife`), falling to 0 at its edge as `(1 − (d/r)²)²`; `albedo` is the share
    /// of the light it scatters. The particle still draws as its renderer says.
    FogMedium {
        density_per_m: f32,
        albedo: [f32; 3],
    },
    Flipbook {
        columns: u32,
        rows: u32,
        /// Frames used, from frame 0; 0 means columns × rows.
        #[serde(default)]
        frames: u32,
        #[serde(default)]
        mode: FlipbookMode,
        /// OverLife: plays per lifetime.
        #[serde(default = "one")]
        cycles: f32,
        /// Rate: frames per second. 0 holds the start frame.
        #[serde(default)]
        fps: f32,
        #[serde(default)]
        end: FlipbookEnd,
        /// Start at frame floor(random · frames), from the particle's seeded random value.
        #[serde(default)]
        random_start: bool,
        /// Blend toward the next frame (`frame_blend`); off, frame_blend is 0 and uv1 = uv.
        #[serde(default = "yes")]
        blend: bool,
    },
}

/// `Sprite.normal_bend` when a file leaves it out.
pub const DEFAULT_NORMAL_BEND: f32 = 0.5;

/// `Beam.length_s` when a file leaves it out.
pub const DEFAULT_BEAM_LENGTH_S: f32 = 0.02;

/// Longest material instance name a render module may name, in bytes.
pub const MAX_MATERIAL_NAME: usize = 128;

fn default_normal_bend() -> f32 {
    DEFAULT_NORMAL_BEND
}

fn default_beam_length() -> f32 {
    DEFAULT_BEAM_LENGTH_S
}

fn one() -> f32 {
    1.0
}

fn yes() -> bool {
    true
}

/// Whether `name` may name a material instance: non-empty, at most [`MAX_MATERIAL_NAME`] bytes,
/// with no whitespace or control characters.
pub(crate) fn material_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_MATERIAL_NAME
        && !name.chars().any(|c| c.is_whitespace() || c.is_control())
}

impl EmitterModule {
    pub fn name(&self) -> &'static str {
        match self {
            EmitterModule::SpawnRate { .. } => "SpawnRate",
            EmitterModule::SpawnBurst { .. } => "SpawnBurst",
            EmitterModule::SpawnDuration { .. } => "SpawnDuration",
            EmitterModule::Lifetime { .. } => "Lifetime",
            EmitterModule::ShapeSphere { .. } => "ShapeSphere",
            EmitterModule::ShapeBox { .. } => "ShapeBox",
            EmitterModule::VelocityCone { .. } => "VelocityCone",
            EmitterModule::VelocityRadial { .. } => "VelocityRadial",
            EmitterModule::InitSize { .. } => "InitSize",
            EmitterModule::Gravity { .. } => "Gravity",
            EmitterModule::Drag { .. } => "Drag",
            EmitterModule::CollideDepth { .. } => "CollideDepth",
            EmitterModule::CollideScene { .. } => "CollideScene",
            EmitterModule::Wind { .. } => "Wind",
            EmitterModule::WrapVolume { .. } => "WrapVolume",
            EmitterModule::RainCover => "RainCover",
            EmitterModule::RainSurface { .. } => "RainSurface",
            EmitterModule::ColorOverLife { .. } => "ColorOverLife",
            EmitterModule::SizeOverLife { .. } => "SizeOverLife",
            EmitterModule::Sprite { .. } => "Sprite",
            EmitterModule::Ribbon { .. } => "Ribbon",
            EmitterModule::Beam { .. } => "Beam",
            EmitterModule::Mesh { .. } => "Mesh",
            EmitterModule::FogMedium { .. } => "FogMedium",
            EmitterModule::Flipbook { .. } => "Flipbook",
        }
    }

    /// Modules that set the same thing share a group; one per group is allowed.
    fn group(&self) -> &'static str {
        match self {
            EmitterModule::ShapeSphere { .. } | EmitterModule::ShapeBox { .. } => "Shape",
            EmitterModule::VelocityCone { .. } | EmitterModule::VelocityRadial { .. } => "Velocity",
            EmitterModule::Sprite { .. }
            | EmitterModule::Ribbon { .. }
            | EmitterModule::Beam { .. }
            | EmitterModule::Mesh { .. } => "Renderer",
            other => other.name(),
        }
    }
}

/// One emitter of an effect.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmitterDesc {
    pub name: String,
    pub max_particles: u32,
    pub modules: Vec<EmitterModule>,
}

/// An effect asset: what `SpawnVfx` names.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VfxSystem {
    pub version: u32,
    pub name: String,
    pub category: VfxCategory,
    #[serde(default)]
    pub determinism: VfxDeterminism,
    /// Radius around the origin that holds the effect, for culling and significance.
    pub bounds_m: f32,
    pub emitters: Vec<EmitterDesc>,
}

impl VfxSystem {
    /// Parses and checks an `.mvfx` file.
    pub fn from_ron(text: &str) -> Result<Self, VfxAssetError> {
        let system: VfxSystem =
            euc_reflect::from_ron(text).map_err(|err| VfxAssetError::Parse(err.to_string()))?;
        system.validate()?;
        Ok(system)
    }

    /// The neutral example effect.
    pub fn example() -> Result<Self, VfxAssetError> {
        Self::from_ron(EXAMPLE_EFFECT)
    }

    /// Checks the version, names, counts and every module's values.
    pub fn validate(&self) -> Result<(), VfxAssetError> {
        self.compile().map(|_| ())
    }

    /// Checks the asset and packs each emitter for the GPU.
    pub fn compile(&self) -> Result<CompiledSystem, VfxAssetError> {
        if self.version != ASSET_VERSION {
            return Err(VfxAssetError::UnsupportedVersion {
                found: self.version,
            });
        }
        if self.name.trim().is_empty() {
            return Err(VfxAssetError::NoName);
        }
        if self.emitters.is_empty() {
            return Err(VfxAssetError::NoEmitters(self.name.clone()));
        }
        let emitters = self
            .emitters
            .iter()
            .map(compile_emitter)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(CompiledSystem {
            name: self.name.clone(),
            category: self.category,
            determinism: self.determinism,
            bounds_m: self.bounds_m.max(0.0),
            emitters,
        })
    }
}

/// A checked effect, ready for the runtime.
#[derive(Clone, Debug, PartialEq)]
pub struct CompiledSystem {
    pub name: String,
    pub category: VfxCategory,
    pub determinism: VfxDeterminism,
    pub bounds_m: f32,
    pub emitters: Vec<CompiledEmitter>,
}

/// One emitter's spawn schedule and GPU parameter block.
#[derive(Clone, Debug, PartialEq)]
pub struct CompiledEmitter {
    pub name: String,
    pub max_particles: u32,
    /// Particles per second; zero when the emitter only bursts.
    pub rate_per_s: f64,
    /// `(step, count)` pairs, sorted by step.
    pub bursts: Vec<(u32, u32)>,
    /// Steps the rate runs for; `None` runs until stopped.
    pub rate_steps: Option<u32>,
    /// The longest a particle lives, in steps.
    pub max_life_steps: u32,
    pub blend: SpriteBlend,
    /// How its particles draw.
    pub renderer: VfxRenderer,
    /// The Particle-domain material instance its particles draw with; None draws the
    /// renderer's built-in material in `blend`.
    pub material: Option<String>,
    pub flipbook: Option<Flipbook>,
    /// The medium its particles add to the fog (`FogMedium`, ENV-18).
    pub medium: Option<EmitterMedium>,
    pub params: [f32; EMITTER_PARAMS_BYTES / 4],
}

/// An emitter's `FogMedium`: the extinction per metre at a particle's centre at full alpha,
/// and the albedo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EmitterMedium {
    pub density_per_m: f32,
    pub albedo: [f32; 3],
}

/// Most extinction per metre a `FogMedium` may ask for.
pub const MAX_FOG_MEDIUM_DENSITY: f32 = 100.0;

impl CompiledEmitter {
    /// Whether it collides with the runtime's scene field (`CollideScene`, VFX-20).
    pub fn collides_with_scene(&self) -> bool {
        (self.params[COLLIDE] as u32) & (COLLIDE_SCENE as u32) != 0
    }

    /// A box around the effect origin, in world axes, that holds every particle of this
    /// emitter: the spawn shape, the fastest start speed over the longest life, gravity, and
    /// the largest sprite. Drag and collision only shrink what it holds. Returns `(min, max)`.
    pub fn local_bounds(&self) -> ([f32; 3], [f32; 3]) {
        let p = &self.params;
        let shape = if p[SHAPE] < 0.5 {
            p[SHAPE + 1]
        } else {
            (p[SHAPE + 1].powi(2) + p[SHAPE + 2].powi(2) + p[SHAPE + 3].powi(2)).sqrt()
        };
        // VELOCITY is 2 when no velocity module is set.
        let speed = if p[VELOCITY] < 1.5 {
            p[VELOCITY + 2]
        } else {
            0.0
        };
        let life = self.max_life_steps as f32 / STEP_HZ as f32;
        let keys = (p[RENDER + 3] as usize).clamp(1, MAX_KEYS);
        let grow = p[SIZES..SIZES + keys]
            .iter()
            .copied()
            .fold(0.0f32, f32::max);
        let size = p[LIFE + 3] * grow;
        let gravity = (p[FORCES].powi(2) + p[FORCES + 1].powi(2) + p[FORCES + 2].powi(2)).sqrt();
        // How far a particle's drawing reaches from its centre.
        let draw = match self.renderer {
            VfxRenderer::Sprite | VfxRenderer::Ribbon => size * 0.5,
            // The tail, `length_s` back along the fastest velocity and at least one width.
            VfxRenderer::Beam => size.max((speed + gravity * life) * p[RENDERER + 1]),
            // The far corner of a box `stretch` long.
            VfxRenderer::Mesh => size * 0.5 * (2.0 + p[RENDERER + 1].powi(2)).sqrt(),
        };
        // A wrapped emitter's particles never leave its box.
        if p[WRAP + 3] > 0.5 {
            let reach = |axis: usize| p[WRAP + axis] + draw;
            let max = [reach(0), reach(1), reach(2)];
            return (max.map(|v| -v), max);
        }
        let reach = shape + speed * life + draw;
        let mut min = [-reach; 3];
        let mut max = [reach; 3];
        for axis in 0..3 {
            let fall = 0.5 * p[FORCES + axis] * life * life;
            min[axis] += fall.min(0.0);
            max[axis] += fall.max(0.0);
        }
        min[1] -= p[WIND + 3];
        max[1] += p[WIND + 3];
        (min, max)
    }

    /// Particles to spawn on local step `step`, with spawn counts scaled by `scale` (tier and
    /// LOD). The count depends only on the step, never on frame timing.
    pub fn spawn_count(&self, step: u32, scale: f64) -> u32 {
        let mut count = 0u64;
        for (at, n) in &self.bursts {
            if *at == step {
                count += (*n as f64 * scale).round() as u64;
            }
        }
        if self.rate_per_s > 0.0 && self.rate_steps.is_none_or(|steps| step < steps) {
            let per_step = self.rate_per_s * scale / STEP_HZ as f64;
            let before = (step as f64 * per_step).floor() as u64;
            let after = ((step as f64 + 1.0) * per_step).floor() as u64;
            count += after - before;
        }
        count.min(u32::MAX as u64) as u32
    }

    /// The step after which this emitter spawns no more, or `None` while a rate runs forever.
    pub fn last_spawn_step(&self) -> Option<u32> {
        let burst = self.bursts.last().map(|(step, _)| *step);
        if self.rate_per_s > 0.0 {
            let rate_end = self.rate_steps?.saturating_sub(1);
            Some(burst.map_or(rate_end, |b| b.max(rate_end)))
        } else {
            Some(burst.unwrap_or(0))
        }
    }
}

fn bad(emitter: &EmitterDesc, module: &EmitterModule, reason: &'static str) -> VfxAssetError {
    VfxAssetError::BadValue {
        emitter: emitter.name.clone(),
        module: module.name(),
        reason,
    }
}

fn finite(values: &[f32]) -> bool {
    values.iter().all(|v| v.is_finite())
}

fn steps(seconds: f32) -> u32 {
    (seconds as f64 * STEP_HZ as f64)
        .round()
        .clamp(0.0, u32::MAX as f64) as u32
}

fn range(e: &EmitterDesc, m: &EmitterModule, min: f32, max: f32) -> Result<(), VfxAssetError> {
    if !finite(&[min, max]) {
        return Err(bad(e, m, "not a finite number"));
    }
    if min < 0.0 || max < min {
        return Err(bad(e, m, "needs 0 <= min <= max"));
    }
    Ok(())
}

// Parameter block layout, in vec4 slots (the WGSL `Emitter` struct matches it).
const SHAPE: usize = 0;
const VELOCITY: usize = 4;
const DIRECTION: usize = 8;
const LIFE: usize = 12;
const FORCES: usize = 16;
/// x: flags ([`COLLIDE_DEPTH`], [`COLLIDE_SCENE`], [`COLLIDE_COVER`]), y: bounce, z: friction, w: 1 when the
/// scene field kills (VFX-20).
const COLLIDE: usize = 20;
/// Collide-slot flags: the depth buffer, and the scene field (VFX-20).
const COLLIDE_DEPTH: f32 = 1.0;
const COLLIDE_SCENE: f32 = 2.0;
/// `RainCover` (VFX-23).
const COLLIDE_COVER: f32 = 4.0;
const COLORS: usize = 24;
const COLOR_T: usize = 40;
const SIZES: usize = 44;
const SIZE_T: usize = 48;
const RENDER: usize = 52;
const FLIPBOOK: usize = 56;
const SPRITE: usize = 60;
/// x: the renderer (`VfxRenderer::index`), y: a beam's `length_s` or a mesh's `stretch`, z: a
/// mesh's shape (0 box, 1 prism), w: a mesh's `spin_rps`.
const RENDERER: usize = 64;
/// x: 1 when the emitter follows the wind, y: its response per second, z: its gust share, w:
/// `RainSurface`'s reach, 0 without one (VFX-23).
const WIND: usize = 68;
/// xyz: the wrap box's half-extents, w: 1 when the emitter wraps.
const WRAP: usize = 72;

/// Adds a collision module's flag and its bounce and friction, which every collision module of
/// one emitter shares (the parameter block holds one pair).
fn collide_pair(
    e: &EmitterDesc,
    m: &EmitterModule,
    p: &mut [f32],
    flag: f32,
    bounce: f32,
    friction: f32,
) -> Result<(), VfxAssetError> {
    range(e, m, 0.0, bounce)?;
    range(e, m, 0.0, friction)?;
    if bounce > 1.0 || friction > 1.0 {
        return Err(bad(e, m, "bounce and friction must be 0 to 1"));
    }
    let collides = p[COLLIDE] as u32 & (COLLIDE_DEPTH as u32 | COLLIDE_SCENE as u32) != 0;
    if collides && (p[COLLIDE + 1], p[COLLIDE + 2]) != (bounce, friction) {
        return Err(bad(
            e,
            m,
            "CollideDepth and CollideScene share one bounce and friction",
        ));
    }
    p[COLLIDE] += flag;
    p[COLLIDE + 1] = bounce;
    p[COLLIDE + 2] = friction;
    Ok(())
}

fn compile_emitter(e: &EmitterDesc) -> Result<CompiledEmitter, VfxAssetError> {
    if e.name.trim().is_empty() {
        return Err(VfxAssetError::NoName);
    }
    if e.max_particles == 0 || e.max_particles > MAX_EMITTER_PARTICLES {
        return Err(VfxAssetError::TooManyParticles {
            emitter: e.name.clone(),
            asked: e.max_particles,
        });
    }
    let mut seen: Vec<&'static str> = Vec::new();
    let mut p = [0.0f32; EMITTER_PARAMS_BYTES / 4];
    // Defaults: a point, no velocity, 10 cm white dots that keep their size.
    p[LIFE + 2] = 0.1;
    p[LIFE + 3] = 0.1;
    p[VELOCITY] = 2.0;
    p[COLORS..COLORS + 4].copy_from_slice(&[1.0; 4]);
    p[SIZES] = 1.0;
    p[RENDER + 2] = 1.0;
    p[RENDER + 3] = 1.0;
    p[SPRITE + 1] = DEFAULT_NORMAL_BEND;
    let mut rate = 0.0f64;
    let mut bursts = Vec::new();
    let mut rate_steps = None;
    let mut lifetime = None;
    let mut blend = SpriteBlend::Alpha;
    let mut material = None;
    let mut flipbook = None;
    let mut medium = None;
    let mut renderer = VfxRenderer::Sprite;
    let name_ok = |mat: &Option<String>, m: &EmitterModule| match mat {
        Some(name) if !material_name_ok(name) => Err(bad(
            e,
            m,
            "material must be a name of 1 to 128 bytes with no spaces",
        )),
        _ => Ok(()),
    };
    for m in &e.modules {
        let group = m.group();
        if !matches!(m, EmitterModule::SpawnBurst { .. }) {
            if seen.contains(&group) {
                return Err(VfxAssetError::DuplicateModule {
                    emitter: e.name.clone(),
                    module: m.name(),
                });
            }
            seen.push(group);
        }
        match m {
            EmitterModule::SpawnRate { per_second } => {
                range(e, m, 0.0, *per_second)?;
                rate = *per_second as f64;
            }
            EmitterModule::SpawnBurst { at_s, count } => {
                range(e, m, 0.0, *at_s)?;
                bursts.push((steps(*at_s), *count));
            }
            EmitterModule::SpawnDuration { seconds } => {
                range(e, m, 0.0, *seconds)?;
                rate_steps = Some(steps(*seconds));
            }
            EmitterModule::Lifetime { min_s, max_s } => {
                range(e, m, *min_s, *max_s)?;
                if *max_s <= 0.0 {
                    return Err(bad(e, m, "particles must live longer than zero"));
                }
                p[LIFE] = *min_s;
                p[LIFE + 1] = *max_s;
                lifetime = Some(*max_s);
            }
            EmitterModule::ShapeSphere { radius_m } => {
                range(e, m, 0.0, *radius_m)?;
                p[SHAPE..SHAPE + 4].copy_from_slice(&[0.0, *radius_m, 0.0, 0.0]);
            }
            EmitterModule::ShapeBox { half_extents_m: h } => {
                range(e, m, 0.0, h[0].min(h[1]).min(h[2]))?;
                p[SHAPE..SHAPE + 4].copy_from_slice(&[1.0, h[0], h[1], h[2]]);
            }
            EmitterModule::VelocityCone {
                direction: d,
                angle_deg,
                min_mps,
                max_mps,
            } => {
                range(e, m, *min_mps, *max_mps)?;
                let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                if !finite(&[len, *angle_deg]) || len < 1e-6 {
                    return Err(bad(e, m, "direction must be a non-zero vector"));
                }
                if !(0.0..=180.0).contains(angle_deg) {
                    return Err(bad(e, m, "angle_deg must be 0 to 180"));
                }
                let cos = angle_deg.to_radians().cos();
                p[VELOCITY..VELOCITY + 4].copy_from_slice(&[0.0, *min_mps, *max_mps, cos]);
                p[DIRECTION..DIRECTION + 3].copy_from_slice(&[d[0] / len, d[1] / len, d[2] / len]);
            }
            EmitterModule::VelocityRadial { min_mps, max_mps } => {
                range(e, m, *min_mps, *max_mps)?;
                p[VELOCITY..VELOCITY + 4].copy_from_slice(&[1.0, *min_mps, *max_mps, 0.0]);
            }
            EmitterModule::InitSize { min_m, max_m } => {
                range(e, m, *min_m, *max_m)?;
                p[LIFE + 2] = *min_m;
                p[LIFE + 3] = *max_m;
            }
            EmitterModule::Gravity { acceleration: a } => {
                if !finite(a) {
                    return Err(bad(e, m, "not a finite number"));
                }
                p[FORCES..FORCES + 3].copy_from_slice(a);
            }
            EmitterModule::Drag { per_second } => {
                range(e, m, 0.0, *per_second)?;
                p[FORCES + 3] = *per_second;
            }
            EmitterModule::CollideDepth { bounce, friction } => {
                collide_pair(e, m, &mut p, COLLIDE_DEPTH, *bounce, *friction)?;
            }
            EmitterModule::CollideScene {
                bounce,
                friction,
                kill,
            } => {
                collide_pair(e, m, &mut p, COLLIDE_SCENE, *bounce, *friction)?;
                p[COLLIDE + 3] = if *kill { 1.0 } else { 0.0 };
            }
            EmitterModule::Wind {
                response_per_s,
                gust,
            } => {
                range(e, m, 0.0, *response_per_s)?;
                if *response_per_s > 1000.0 {
                    return Err(bad(e, m, "response_per_s must be 0 to 1000"));
                }
                if !(0.0..=10.0).contains(gust) {
                    return Err(bad(e, m, "gust must be 0 to 10"));
                }
                p[WIND..WIND + 3].copy_from_slice(&[1.0, *response_per_s, *gust]);
            }
            EmitterModule::WrapVolume { half_extents_m: h } => {
                if !finite(h) || h.iter().any(|v| *v < 0.01) {
                    return Err(bad(
                        e,
                        m,
                        "half_extents_m must be at least 0.01 on every axis",
                    ));
                }
                p[WRAP..WRAP + 4].copy_from_slice(&[h[0], h[1], h[2], 1.0]);
            }
            EmitterModule::RainCover => p[COLLIDE] += COLLIDE_COVER,
            EmitterModule::RainSurface { reach_m } => {
                if !(0.01..=512.0).contains(reach_m) {
                    return Err(bad(e, m, "reach_m must be 0.01 to 512"));
                }
                p[WIND + 3] = *reach_m;
            }
            EmitterModule::ColorOverLife { keys } => {
                check_keys(e, m, keys.iter().map(|k| k.0))?;
                for (i, (t, c)) in keys.iter().enumerate() {
                    if !finite(c) || c.iter().any(|v| *v < 0.0) {
                        return Err(bad(e, m, "colours must be finite and not negative"));
                    }
                    p[COLORS + i * 4..COLORS + i * 4 + 4].copy_from_slice(c);
                    p[COLOR_T + i] = *t;
                }
                p[RENDER + 2] = keys.len() as f32;
            }
            EmitterModule::SizeOverLife { keys } => {
                check_keys(e, m, keys.iter().map(|k| k.0))?;
                for (i, (t, s)) in keys.iter().enumerate() {
                    if !s.is_finite() || *s < 0.0 {
                        return Err(bad(e, m, "sizes must be finite and not negative"));
                    }
                    p[SIZES + i] = *s;
                    p[SIZE_T + i] = *t;
                }
                p[RENDER + 3] = keys.len() as f32;
            }
            EmitterModule::Sprite {
                blend: b,
                soft_m,
                material: mat,
                normal_bend,
            } => {
                range(e, m, 0.0, *soft_m)?;
                if !normal_bend.is_finite() || !(0.0..=1.0).contains(normal_bend) {
                    return Err(bad(e, m, "normal_bend must be 0 to 1"));
                }
                name_ok(mat, m)?;
                blend = *b;
                material = mat.clone();
                p[RENDER + 1] = *soft_m;
                p[SPRITE + 1] = *normal_bend;
            }
            EmitterModule::Ribbon {
                blend: b,
                material: mat,
            } => {
                name_ok(mat, m)?;
                blend = *b;
                material = mat.clone();
                renderer = VfxRenderer::Ribbon;
            }
            EmitterModule::Beam {
                blend: b,
                material: mat,
                length_s,
            } => {
                name_ok(mat, m)?;
                range(e, m, 0.0, *length_s)?;
                blend = *b;
                material = mat.clone();
                renderer = VfxRenderer::Beam;
                p[RENDERER + 1] = *length_s;
            }
            EmitterModule::Mesh {
                shape,
                material: mat,
                stretch,
                spin_rps,
            } => {
                name_ok(mat, m)?;
                if !stretch.is_finite() || !(0.01..=100.0).contains(stretch) {
                    return Err(bad(e, m, "stretch must be 0.01 to 100"));
                }
                if !spin_rps.is_finite() || spin_rps.abs() > 1000.0 {
                    return Err(bad(e, m, "spin_rps must be -1000 to 1000"));
                }
                material = mat.clone();
                renderer = VfxRenderer::Mesh;
                p[RENDERER + 1] = *stretch;
                p[RENDERER + 2] = match shape {
                    MeshShape::Box => 0.0,
                    MeshShape::Prism => 1.0,
                };
                p[RENDERER + 3] = *spin_rps;
            }
            EmitterModule::Flipbook {
                columns,
                rows,
                frames,
                mode,
                cycles,
                fps,
                end,
                random_start,
                blend: frame_blend,
            } => {
                if !(1..=64).contains(columns) || !(1..=64).contains(rows) {
                    return Err(bad(e, m, "columns and rows must be 1 to 64"));
                }
                if *frames > columns * rows {
                    return Err(bad(e, m, "frames must be at most columns × rows"));
                }
                if !cycles.is_finite() || *cycles <= 0.0 {
                    return Err(bad(e, m, "cycles must be greater than 0"));
                }
                if !fps.is_finite() || *fps < 0.0 {
                    return Err(bad(e, m, "fps must be 0 or more"));
                }
                flipbook = Some(Flipbook {
                    columns: *columns,
                    rows: *rows,
                    frames: *frames,
                    mode: *mode,
                    cycles: *cycles,
                    fps: *fps,
                    end: *end,
                    random_start: *random_start,
                    blend: *frame_blend,
                });
            }
            EmitterModule::FogMedium {
                density_per_m,
                albedo,
            } => {
                if !density_per_m.is_finite()
                    || !(0.0..=MAX_FOG_MEDIUM_DENSITY).contains(density_per_m)
                {
                    return Err(bad(e, m, "density_per_m must be 0 to 100"));
                }
                if !finite(albedo) || albedo.iter().any(|a| !(0.0..=1.0).contains(a)) {
                    return Err(bad(e, m, "albedo must be 0 to 1"));
                }
                medium = Some(EmitterMedium {
                    density_per_m: *density_per_m,
                    albedo: *albedo,
                });
            }
        }
    }
    let Some(max_life) = lifetime else {
        return Err(VfxAssetError::MissingModule {
            emitter: e.name.clone(),
            module: "Lifetime",
        });
    };
    if rate <= 0.0 && bursts.iter().all(|(_, count)| *count == 0) {
        return Err(VfxAssetError::NeverSpawns {
            emitter: e.name.clone(),
        });
    }
    if flipbook.is_some() && matches!(renderer, VfxRenderer::Ribbon | VfxRenderer::Mesh) {
        return Err(VfxAssetError::BadValue {
            emitter: e.name.clone(),
            module: "Flipbook",
            reason: "a flipbook plays on sprites and beams, not ribbons or meshes",
        });
    }
    if p[WIND + 3] > 0.0 && p[WRAP + 3] > 0.0 {
        return Err(VfxAssetError::BadValue {
            emitter: e.name.clone(),
            module: "RainSurface",
            reason: "a wrapped emitter's particles start in its box, not on a surface",
        });
    }
    bursts.sort_unstable();
    p[RENDERER] = renderer.index() as f32;
    p[RENDER] = match blend {
        SpriteBlend::Alpha => 0.0,
        SpriteBlend::Additive => 1.0,
        SpriteBlend::Premultiplied => 2.0,
    };
    if let Some(f) = &flipbook {
        p[FLIPBOOK..FLIPBOOK + 4].copy_from_slice(&[
            f.columns as f32,
            f.rows as f32,
            f.frame_count() as f32,
            f.flags(),
        ]);
        p[SPRITE] = f.rate();
    }
    Ok(CompiledEmitter {
        name: e.name.clone(),
        max_particles: e.max_particles,
        rate_per_s: rate,
        bursts,
        rate_steps,
        max_life_steps: steps(max_life).max(1),
        blend,
        renderer,
        material,
        flipbook,
        medium,
        params: p,
    })
}

fn check_keys(
    e: &EmitterDesc,
    m: &EmitterModule,
    times: impl ExactSizeIterator<Item = f32>,
) -> Result<(), VfxAssetError> {
    if times.len() == 0 || times.len() > MAX_KEYS {
        return Err(bad(e, m, "needs one to four keys"));
    }
    let mut last = -1.0f32;
    for t in times {
        if !t.is_finite() || !(0.0..=1.0).contains(&t) || t < last {
            return Err(bad(e, m, "key times must rise from 0 to 1"));
        }
        last = t;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_example_effect_compiles() {
        let system = VfxSystem::example().unwrap();
        let compiled = system.compile().unwrap();
        let dots = &compiled.emitters[0];
        assert_eq!(compiled.category, VfxCategory::Ambient);
        assert_eq!(dots.bursts, vec![(0, 64)]);
        assert_eq!(dots.rate_steps, Some(60));
        assert_eq!(dots.max_life_steps, 72);
        assert_eq!(dots.last_spawn_step(), Some(59));
        // 64 from the burst plus 120 per second for one second.
        let total: u32 = (0..200).map(|s| dots.spawn_count(s, 1.0)).sum();
        assert_eq!(total, 64 + 120);
        let half: u32 = (0..200).map(|s| dots.spawn_count(s, 0.5)).sum();
        assert_eq!(half, 32 + 60);
    }

    /// `text` without the module call that starts with `start` and the comma after it.
    fn regex_free_strip(text: &str, start: &str) -> String {
        let Some(a) = text.find(start) else {
            return text.to_string();
        };
        let close = a + text[a..].find(')').expect("a closing bracket");
        let end = close
            + 1
            + text[close + 1..]
                .find(|c: char| c != ',' && c != ' ')
                .unwrap_or(0);
        format!("{}{}", &text[..a], &text[end..])
    }

    #[test]
    fn scene_collision_packs_flags_and_shares_its_pair() {
        // The fountain's own `CollideDepth` goes, so each case sets its own pair.
        let bare = regex_free_strip(EXAMPLE_EFFECT, "CollideDepth(");
        let with = |modules: &str| {
            let text = bare.replace(
                "Lifetime(min_s: 0.8, max_s: 1.2),",
                &format!("Lifetime(min_s: 0.8, max_s: 1.2), {modules}"),
            );
            VfxSystem::from_ron(&text).and_then(|s| s.compile())
        };
        let scene = with("CollideScene(bounce: 0.3, friction: 0.5, kill: true),").unwrap();
        let e = &scene.emitters[0];
        assert_eq!(e.params[COLLIDE..COLLIDE + 4], [2.0, 0.3, 0.5, 1.0]);
        assert!(e.collides_with_scene());
        // `kill` defaults to false.
        let rest = with("CollideScene(bounce: 0.0, friction: 1.0),").unwrap();
        assert_eq!(
            rest.emitters[0].params[COLLIDE..COLLIDE + 4],
            [2.0, 0.0, 1.0, 0.0]
        );
        let both = with(
            "CollideDepth(bounce: 0.3, friction: 0.5), CollideScene(bounce: 0.3, friction: 0.5),",
        )
        .unwrap();
        assert_eq!(
            both.emitters[0].params[COLLIDE..COLLIDE + 3],
            [3.0, 0.3, 0.5]
        );
        let depth = with("CollideDepth(bounce: 0.3, friction: 0.5),").unwrap();
        assert!(!depth.emitters[0].collides_with_scene());
        assert_eq!(depth.emitters[0].params[COLLIDE], 1.0);
        // One pair per emitter, and each in 0..=1.
        assert!(matches!(
            with("CollideDepth(bounce: 0.3, friction: 0.5), CollideScene(bounce: 0.2, friction: 0.5),"),
            Err(VfxAssetError::BadValue { .. })
        ));
        assert!(matches!(
            with("CollideScene(bounce: 1.5, friction: 0.5),"),
            Err(VfxAssetError::BadValue { .. })
        ));
    }

    #[test]
    fn bad_assets_are_refused_with_a_reason() {
        let text = EXAMPLE_EFFECT.replace("version: 1", "version: 2");
        assert_eq!(
            VfxSystem::from_ron(&text),
            Err(VfxAssetError::UnsupportedVersion { found: 2 })
        );
        let text = EXAMPLE_EFFECT.replace("Lifetime(min_s: 0.8, max_s: 1.2),", "");
        assert!(matches!(
            VfxSystem::from_ron(&text),
            Err(VfxAssetError::MissingModule {
                module: "Lifetime",
                ..
            })
        ));
        let text = EXAMPLE_EFFECT.replace("min_s: 0.8", "min_s: 2.0");
        assert!(matches!(
            VfxSystem::from_ron(&text),
            Err(VfxAssetError::BadValue { .. })
        ));
        let text = EXAMPLE_EFFECT.replace(
            "ShapeSphere(radius_m: 0.1),",
            "ShapeSphere(radius_m: 0.1), ShapeBox(half_extents_m: (1.0, 1.0, 1.0)),",
        );
        assert!(matches!(
            VfxSystem::from_ron(&text),
            Err(VfxAssetError::DuplicateModule {
                module: "ShapeBox",
                ..
            })
        ));
        assert!(matches!(
            VfxSystem::from_ron("(version: 1"),
            Err(VfxAssetError::Parse(_))
        ));
        let text = EXAMPLE_EFFECT
            .replace("SpawnBurst(at_s: 0.0, count: 64),", "")
            .replace("SpawnRate(per_second: 120.0),", "");
        assert!(matches!(
            VfxSystem::from_ron(&text),
            Err(VfxAssetError::NeverSpawns { .. })
        ));
    }
}
