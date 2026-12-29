//! Rigid bodies, colliders, joints, scene queries and character-controller primitives.
//!
//! v1 runs on `rapier3d` in its enhanced-determinism build, wrapped here so no backend type
//! appears in the public API. Positions cross the API as `WorldPos` (`f64`); inside, each world
//! works in `f32` offsets from one fixed origin (README D11). Stepping uses the fixed tick, and
//! the same inputs give bit-identical state on the same build whatever the worker count.
//!
//! - [`PhysicsWorld`]: bodies, colliders, joints, the step, events, snapshots and hashes.
//! - [`CookedShapeRef`] and [`ShapeRef::Cooked`]: cooked `.mphys` colliders, one backend shape
//!   per content hash in a world.
//! - [`SceneQuery`]: raycast, sweep, overlap, closest point and batched rays over a snapshot.
//! - [`move_and_slide`]: the pure capsule controller used by gameplay movement.
//! - [`PhysicsPlugin`]: ECS components and the `physics.sync_in`, `physics.step` and
//!   `physics.sync_out` systems.
//! - [`RagdollDesc`] and [`PhysicsWorld::spawn_ragdoll`]: capsule-per-bone ragdolls with
//!   limited ball joints, spawned from a pose with its velocities.
//! - [`DebugView`]: debug draw of colliders, contacts and query rays through `DebugDraw`.
//! - [`planar`]: the phase-1 stub (`Scene`, `Scene3`), kept working.

#![forbid(unsafe_code)]

#[cfg(feature = "tools")]
mod agent_surface;
mod ball_cast;
mod capsule_pair;
mod character;
mod cloth;
mod convert;
mod cooked;
mod debris;
mod debug;
mod detect;
mod drawn_on;
mod ecs;
#[cfg(feature = "test-faults")]
#[doc(hidden)]
pub mod faults;
mod local_frame;
mod narrow;
pub mod planar;
mod pool;
mod query;
mod query_regions;
mod ragdoll;
mod region;
mod rewind;
pub mod serde_math;
pub mod snapshot;
// Nothing in the step calls it until PHYS-10b.
#[cfg_attr(not(test), allow(dead_code))]
mod solve;
mod static_batch;
mod tick_interp;
mod types;
mod unreached;
mod world;

/// Whether this build of `euc_physics` has the `test-faults` feature: the shipped-build cost bin
/// (`euc_verify_bots`' `mover-cost`, R172(1)) refuses to measure a build that has it.
#[doc(hidden)]
pub const TEST_FAULTS: bool = cfg!(feature = "test-faults");

#[cfg(feature = "tools")]
pub use agent_surface::PhysicsSurface;
pub use character::{
    move_and_slide, take_mover_counters, CharacterShape, GroundInfo, KinematicCharacter, MoveHits,
    MoveResult, MoveSettings, MoverCounters,
};
pub use cloth::{
    ClothAttachment, ClothCollider, ClothDesc, ClothMesh, ClothPlane, ClothQuality, ClothShape,
    ClothSim, CLOTH_CARRY_DISTANCE_M, CLOTH_QUALITY_SETTING, MAX_CLOTH_COLLIDERS, MAX_CLOTH_DT,
    MAX_CLOTH_PLANES, MAX_CLOTH_SPEED, MAX_CLOTH_SUBSTEPS, MAX_CLOTH_VERTICES,
};
pub use cooked::CookedShapeRef;
pub use debris::DebrisLod;
pub use debug::{DebugCounts, DebugView, CONTACT_NORMAL_LENGTH};
pub use drawn_on::DrawnOn;
pub use ecs::{
    drawn_transform, sync_in_entity, Collider, Joint, PhysicsPlugin, RigidBody, SimJobs, StepMode,
    Velocity, VisualOffset, WorldTransform, PHYSICS_ACCESS, POSE_COLLIDERS, STEP, SYNC_IN,
    SYNC_OUT, TRANSFORM_ACCESS,
};
pub use euc_physics_format::{PartShape, StaticBatchData, StaticBatchPart};
#[cfg(feature = "test-faults")]
#[doc(hidden)]
pub use narrow::probe as narrow_probe;
pub use query::query_errors;
pub use query::{
    BodyMove, CharacterQuery, ColliderInfo, ColliderTriangle, OverlapHit, PointHit, Projectile,
    QueryFilter, Ray, RayHit, SceneQuery, SweepHit, SweepShape, NO_PART,
};
pub use ragdoll::{
    Ragdoll, RagdollBone, RagdollDesc, RagdollDrive, RagdollLimits, RagdollPose, MAX_RAGDOLL_BONES,
    MAX_RAGDOLL_DRIVE_HZ,
};
pub use region::{RegionGrid, RegionId, SEAM_MARGIN_M};
pub use rewind::{RewindBuffer, RewindStats, RewoundView};
pub use snapshot::{
    BodySelection, BodyState, PhysicsSnapshotFilter, MAX_SNAPSHOT_BODIES, SNAPSHOT_MAGIC,
    SNAPSHOT_VERSION,
};
#[cfg(feature = "test-faults")]
#[doc(hidden)]
pub use solve::probe as solve_probe;
pub use static_batch::{HeightFieldBatch, PreparedStaticBatch};
pub use tick_interp::{
    drawn_snaps, publish_tick_alpha, record_previous, register_tick_interpolation,
    reset_tick_alpha, DrawnCuts, NoTickInterpolation, PreviousTransform, TickAlpha,
    TickInterpolationPlugin, TickRecorder, PUBLISH_ALPHA_ORDER, RECORD_PREVIOUS_ORDER,
    RESET_ALPHA_ORDER,
};
pub use types::{
    AxisDrive, AxisMotion, BodyDesc, BodyHandle, BodyKind, BodyMotion, Ccd, CharacterContact,
    CharacterContacts, ColliderDesc, ColliderHandle, CollisionLayer, CollisionMatrix, CombineMode,
    D6Desc, JointDesc, JointDrive, JointHandle, JointKind, LayerMask, MassProps, MaterialTable,
    PhysicsError, PhysicsMaterial, PhysicsMaterialId, ShapeRef, StaticBatchId, SurfaceType,
};
pub use world::{
    BodyParts, CollisionEvent, GeometryChanged, PhysicsSnapshot, PhysicsStats, PhysicsWorld,
    PhysicsWorldDesc, MAX_REWIND_TICKS, SETTING_KEYS,
};

#[cfg(test)]
mod tests {
    /// This crate is optimised in debug builds too (BUILD-52), and overflow still panics in them.
    #[test]
    fn a_debug_build_keeps_its_checks() {
        let exe = std::env::current_exe().unwrap();
        if !exe.components().any(|part| part.as_os_str() == "debug") {
            return;
        }
        assert!(std::hint::black_box(cfg!(debug_assertions)));
        let adds = || std::hint::black_box(u8::MAX) + std::hint::black_box(1);
        assert!(std::panic::catch_unwind(adds).is_err());
    }
}
