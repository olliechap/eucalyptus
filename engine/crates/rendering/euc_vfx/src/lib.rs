//! Visual effects: GPU particles and the effect asset format.
//!
//! An effect is a versioned RON asset ([`VfxSystem`]) of emitters, each a list of modules. Load
//! it into the [`Vfx`] handle of a [`VfxFeature`], then spawn it with [`SpawnVfx`] and a
//! [`VfxSeed`]. The CPU [`VfxWorld`] keeps the page heap, budgets and the fixed 60 Hz spawn
//! schedule. The feature simulates particles in compute (spawn, update, free list, depth
//! collision) and draws them as sorted soft sprites in the translucent slot, each emitter
//! through its Particle-domain material ([`sprite`]): lit materials light each sprite corner
//! from the renderer's forward lighting (LitPerPixel ones each pixel, along a normal map), and
//! flipbooks play frames of an atlas. Emitters may draw as ribbons (trails), beams (tracers) or
//! small solids (casings, debris) instead ([`renderers`]).
//! A hit becomes an effect, a pooled decal and a sound cue through the impact table
//! ([`impact`]).
//!
//! The CPU 2D [`Particles`] stay for simple tools. This crate does not author glints.

#![forbid(unsafe_code)]

#[cfg(feature = "tools")]
mod agent_surface;
mod attach;
pub mod collision;
mod debug;
pub mod decal;
pub mod draw;
mod feature;
pub mod fog_media;
pub mod impact;
mod occluder;
mod params;
pub mod renderers;
mod settings;
pub mod sprite;
mod timing;
pub mod weather;
mod world;

#[cfg(feature = "tools")]
pub use agent_surface::{VfxSurface, MAX_VFX_FRAMES, VFX_DIR, VFX_VIEW_SIZE};
pub use attach::{AttachReport, Emitter, SpawnVfx, VfxAttach, VfxPlugin};
pub use collision::{PhysicsCollision, SceneField, VfxCollisionQuery, VfxRay, VfxRayHit};
pub use debug::{budget_rows, BudgetRow, VfxDebugView, DEBUG_VIEW};
pub use decal::{
    DecalPool, DecalPoolStats, DecalSet, DecalVariant, DECAL_FADE_S, DEFAULT_DECAL_POOL,
};
pub use draw::{
    plan_runs, ribbon_key, sort_key, DrawKey, RunInput, RunPlan, MAX_DRAW_RUNS, NO_SLOT,
    RIBBON_SLOT,
};
pub use euc_vfx_graph::{
    system_from_mvfx, ParamId, VfxGraph, VfxGraphError, VfxParamValue, MAX_USER_PARAMS,
};
pub use occluder::{Occluder, MAX_OCCLUDERS};
pub use params::{ParamInfo, VfxParams, MAX_SPAWN_PARAMS};

/// A neutral example impact effect (`impact.example`, `.mvfx` version 2): its size and particle
/// count follow the `energy_scale` user parameter the impact table sets (VFX-18).
pub const EXAMPLE_IMPACT_EFFECT: &str = include_str!("../assets/impact_example.mvfx");
/// A neutral example effect (`volume.example`, `.mvfx` version 2) whose particles start in a
/// box of half-extents `volume_extent` (VFX-18).
pub const EXAMPLE_VOLUME_EFFECT: &str = include_str!("../assets/volume_example.mvfx");
pub use euc_vfx_graph::{
    CompiledEmitter, CompiledSystem, EmitterDesc, EmitterModule, Flipbook, FlipbookEnd,
    FlipbookFrame, FlipbookMode, MeshShape, SpriteBlend, VfxAssetError, VfxCategory,
    VfxDeterminism, VfxRenderer, VfxSystem, ASSET_VERSION, EMITTER_PARAMS_BYTES, EXAMPLE_EFFECT,
    MAX_EMITTER_PARTICLES, MAX_KEYS, STEP_HZ,
};
pub use feature::{
    heap_page_limit, interpolated_position, ParticleSample, Vfx, VfxFeature, VfxKernelStats,
    MAX_SIM_GROUPS, MAX_STEPS_PER_FRAME, SMOKE_SKY_M,
};
pub use impact::{
    physics_surfaces, ImpactCue, ImpactEntrySource, ImpactEvent, ImpactHandle, ImpactKind,
    ImpactOutcome, ImpactPlugin, ImpactResult, ImpactSound, ImpactStats, ImpactTable,
    ImpactTableError, ImpactTableIssue, ImpactTableSource, Impacts, ENERGY_SCALE,
    EXAMPLE_IMPACT_TABLE, IMPACT_TABLE_VERSION, MAX_IMPACT_TABLE_ENTRIES,
};
pub use renderers::{
    beam_stage, mesh_stage, particle_stages, renderer_stage, ribbon_stage, BEAM_STAGE, MESH_STAGE,
    RIBBON_STAGE,
};
pub use settings::{VfxSettings, VfxTier, DEFAULT_OCCLUDING_PARTICLES, SETTING_KEYS};
pub use sprite::{
    default_sprite_instance_name, default_sprite_material_name, default_sprite_materials,
    sprite_stage, SPRITE_STAGE,
};
pub use timing::PassTimings;
pub use weather::{
    terminal_velocity, weather_intensity, wind_response, wrap_volume, VfxWind, WeatherDrive,
    WeatherEffects, WeatherLayer, WeatherVfx, WindVolumeRef, EXAMPLE_DUST_EFFECT,
    EXAMPLE_RAIN_EFFECT, EXAMPLE_SNOW_EFFECT, EXAMPLE_SPLASH_EFFECT, RAIN_FULL_MM_PER_H,
    SNOW_FULL_MM_PER_H,
};
pub use world::{
    EmitterBounds, StepJob, StopMode, VfxBudgets, VfxImportance, VfxInstanceId, VfxInstanceInfo,
    VfxSeed, VfxState, VfxStats, VfxSystemId, VfxWorld, ViewFrustum, BYTES_PER_PARTICLE,
    MAX_RECORDS, MAX_SPAWN_SCALE, OFFSCREEN_GRACE_STEPS, PAGE_PARTICLES, PARTICLE_BYTES,
};

use euc_math::Vec2;

/// Errors from the effect runtime.
#[derive(Debug, thiserror::Error)]
pub enum VfxError {
    #[error(transparent)]
    Asset(#[from] VfxAssetError),
    #[error("no effect {0:?} is loaded")]
    UnknownSystem(VfxSystemId),
    #[error("effect instance {0:?} is not running")]
    UnknownInstance(VfxInstanceId),
    #[error("the GPU side is not ready: render a frame first")]
    NotReady,
    #[error(transparent)]
    Render(#[from] euc_renderer::RenderError),
    #[error(transparent)]
    Rhi(#[from] euc_rhi::RhiError),
    /// An effect graph that does not load (VFX-18).
    #[error(transparent)]
    Graph(Box<VfxGraphError>),
    #[error("effect {system:?} has no user parameter {param:?}")]
    UnknownParam { system: VfxSystemId, param: ParamId },
    #[error("user parameter {param:?} takes a {expected:?}")]
    ParamType {
        param: ParamId,
        expected: euc_vfx_graph::ParamType,
    },
    /// A curve, choice or material, or a parameter a module folds (named).
    #[error("user parameter {param:?} cannot be set on a running effect: {reason}")]
    ParamNotSettable { param: ParamId, reason: String },
    /// A value its parameter cannot take, such as one that is not finite.
    #[error("user parameter {param:?}: {reason}")]
    BadParamValue { param: ParamId, reason: String },
    #[error("a spawn carries at most {} parameter values", MAX_SPAWN_PARAMS)]
    TooManyParams,
    #[error("user parameters {first} and {second} have one id")]
    ParamIdCollision { first: String, second: String },
    #[error("the effect's kernel reads {found} user parameters; at most {max} are allowed")]
    TooManyUserParams { found: usize, max: usize },
    /// `Occluding` with no `occluder`, or an occluder on another importance (VFX-11).
    #[error("an occluding effect needs an occluder, and only an occluding effect takes one")]
    OccluderMismatch,
    #[error("effect instance {0:?} is not an occluding effect")]
    NotOccluding(VfxInstanceId),
    /// An occluder whose volume fails `SightVolume::is_valid` or whose colour is not finite
    /// and non-negative (VFX-22).
    #[error("an occluder needs a finite centre, a finite non-negative size, core depth and colour, and a unit rotation")]
    InvalidOccluder,
    /// More occluding effects at once than the composite draws (VFX-22).
    #[error("at most {max} occluding effects may run at once")]
    TooManyOccluders { max: usize },
    /// A spawn scale that is not a number (VFX-12).
    #[error("a spawn scale must be a number")]
    BadSpawnScale,
    /// A wind volume the simulation cannot read (VFX-23).
    #[error("a wind volume must be a sampled 3D Rgba32Float texture")]
    BadWindVolume,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Particle {
    pub position: Vec2,
    pub velocity: Vec2,
    pub life: f32,
}

#[derive(Clone, Debug, Default)]
pub struct Particles {
    pub items: Vec<Particle>,
}

impl Particles {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn emit(&mut self, particle: Particle) {
        self.items.push(particle);
    }

    /// Evenly spaced directions. The count is the particle count, not a GPU dispatch.
    pub fn burst(&mut self, origin: Vec2, count: usize, speed: f32, life: f32) {
        let count = count.max(1);
        for index in 0..count {
            let angle = index as f32 / count as f32 * std::f32::consts::TAU;
            self.emit(Particle {
                position: origin,
                velocity: Vec2::new(angle.cos() * speed, angle.sin() * speed),
                life,
            });
        }
    }

    pub fn step(&mut self, dt: f32) {
        let dt = dt.max(0.0);
        for particle in &mut self.items {
            particle.position += particle.velocity * dt;
            particle.life -= dt;
        }
        self.items.retain(|particle| particle.life > 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn particles_move_and_expire() {
        let mut particles = Particles::new();
        particles.emit(Particle {
            position: Vec2::ZERO,
            velocity: Vec2::new(1.0, 0.0),
            life: 0.5,
        });
        particles.step(0.25);
        assert!((particles.items[0].position.x - 0.25).abs() < 1e-5);
        particles.step(0.3);
        assert!(particles.items.is_empty());
        let mut burst = Particles::new();
        burst.burst(Vec2::ZERO, 4, 1.0, 1.0);
        assert_eq!(burst.items.len(), 4);
        burst.step(0.5);
        assert!(burst.items.iter().any(|particle| particle.position.x > 0.0));
    }
}
