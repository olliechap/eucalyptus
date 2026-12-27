//! Photo mode (GAME-75): a camera the player flies while a single-player world is paused.
//!
//! - [`add_photo_camera`] makes the camera once, as the world is set up, so taking a photo makes
//!   no entity and changes no later id.
//! - [`open_photo_mode`] starts it at the view drawn now, [`update_photo_mode`] flies it once a
//!   frame, and [`close_photo_mode`] gives the view back. Each change is one cut.
//! - The [`PhotoMode`] resource is in the world while it is open: a HUD hides by it.
//!
//! The pause is the client's: `client.time_flow.pause()` (`euc_kernel::TimeFlow`). A world that
//! ticks on while photo mode is open keeps the photo view. Nothing simulated is changed, but the
//! camera's [`ViewCandidate`] is part of a state hash, so hashes are compared with photo mode
//! closed.

use euc_ecs::{Entity, Resource, World};
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{PhysicsWorld, QueryFilter, ShapeRef};

use crate::camera::{
    resolve_views, ActiveView, CameraError, CameraMode, CameraRig, CameraView, FreeCamera,
    FreeCameraInput, FreeCameraParams, FreeCameraRange, ViewArbiter, ViewArbitration, ViewBlend,
    ViewCandidate, ViewKind,
};
use crate::{HitZoneCollider, NetworkedAnimLod};

/// The view's middle nearer than this to something solid is in it, metres.
const INSIDE_M: f32 = 1e-3;

/// Why photo mode did not open.
#[derive(thiserror::Error, Debug, Clone, PartialEq)]
pub enum PhotoError {
    #[error("the world has no photo camera: call `add_photo_camera` as it is set up")]
    NoCamera,
    #[error("the world has no `ViewArbiter` to give the photo camera the view")]
    NoArbiter,
    #[error("no camera has the view yet, so there is nowhere to start")]
    NoView,
    #[error("photo mode is open")]
    Open,
    #[error("the view is outside the range the photo camera may fly in")]
    OutsideRange,
    #[error("the view is inside something solid, and the photo camera could not leave it")]
    InsideSolid,
    #[error("a networked world does not stop for a photo")]
    Networked,
    #[error("a camera of a higher priority has the view")]
    Outranked,
    #[error("the world has no physics to keep the camera out of walls")]
    NoPhysics,
    #[error(transparent)]
    Camera(#[from] CameraError),
}

/// The world's photo camera.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PhotoCamera(Entity);

impl Resource for PhotoCamera {}

/// In the world while photo mode is open: a HUD that finds it draws nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhotoMode {
    /// The entity whose view is drawn.
    pub entity: Entity,
    pub camera: FreeCamera,
    pub params: FreeCameraParams,
    pub range: FreeCameraRange,
    /// Leaves out the player it started in the head of, and what that player sits in.
    filter: QueryFilter,
}

impl Resource for PhotoMode {}

/// Makes the world's photo camera, off: call it once as the world is set up, like the player.
/// With one there already, gives that one. Never save it (`Persistent`): a loaded world is set
/// up again.
pub fn add_photo_camera(world: &mut World) -> Entity {
    if let Some(camera) = photo_camera(world) {
        return camera;
    }
    let camera = world.spawn();
    let view = CameraView::looking_at(
        WorldPos::ORIGIN,
        WorldPos::ORIGIN.offset(-Vec3::Z),
        CameraRig::default().params.fov_deg,
    );
    let off = ViewCandidate {
        enabled: false,
        // Whatever the game's table says: a blend would not move while the world is paused.
        blend_in: Some(ViewBlend::CUT),
        ..ViewCandidate::new(ViewKind::Photo)
    };
    // A fresh entity takes any component.
    let _ = world.insert(camera, view);
    let _ = world.insert(camera, off);
    world.insert_resource(PhotoCamera(camera));
    camera
}

fn photo_camera(world: &World) -> Option<Entity> {
    let camera = world.resource::<PhotoCamera>()?.0;
    world.get::<ViewCandidate>(camera).map(|_| camera)
}

/// Turns the camera on or off and lets the arbiter choose, at no time passed: a paused world
/// runs no tick to choose on.
fn enable(world: &mut World, camera: Entity, on: bool) {
    if let Some(candidate) = world.get_mut::<ViewCandidate>(camera) {
        candidate.enabled = on;
    }
    ViewArbitration::new().run(world, 0.0);
}

/// Opens photo mode at the view drawn now, for a camera that stays in `range`. Call it between
/// ticks. On an error nothing has changed.
///
/// It refuses a view inside a solid, which the camera could not leave. A closed mesh is hollow to
/// it: a camera that starts in one flies about inside.
///
/// It refuses a networked world, which cannot pause. Pause the client's `TimeFlow` with it.
pub fn open_photo_mode(
    world: &mut World,
    range: FreeCameraRange,
    params: FreeCameraParams,
) -> Result<(), PhotoError> {
    if world.resource::<NetworkedAnimLod>().is_some() {
        return Err(PhotoError::Networked);
    }
    if world.resource::<PhotoMode>().is_some() {
        return Err(PhotoError::Open);
    }
    params.validate()?;
    range.validate()?;
    let entity = photo_camera(world).ok_or(PhotoError::NoCamera)?;
    let arbiter = world
        .resource::<ViewArbiter>()
        .ok_or(PhotoError::NoArbiter)?
        .clone();
    let active = *world.resource::<ActiveView>().ok_or(PhotoError::NoView)?;
    let query = world
        .resource::<PhysicsWorld>()
        .ok_or(PhotoError::NoPhysics)?
        .query();
    if !range.contains(active.view.position) {
        return Err(PhotoError::OutsideRange);
    }
    let filter = if active.view.mode == CameraMode::FirstPerson {
        seen_through(world, active.source, &active.view, params.collision_radius)
    } else {
        QueryFilter::default()
    };
    let solids = filter.layers(params.collision_layers);
    let (middle, mut inside) = (ShapeRef::sphere(INSIDE_M), Vec::new());
    let at = active.view.position;
    query.overlap(&middle, at, Quat::IDENTITY, &solids, &mut inside);
    if !inside.is_empty() {
        return Err(PhotoError::InsideSolid);
    }
    enable(world, entity, true);
    let won = world
        .resource::<ViewArbiter>()
        .and_then(ViewArbiter::active)
        .is_some_and(|(camera, _)| camera == entity);
    if !won {
        if let Some(candidate) = world.get_mut::<ViewCandidate>(entity) {
            candidate.enabled = false;
        }
        world.insert_resource(arbiter);
        return Err(PhotoError::Outranked);
    }
    world.insert_resource(PhotoMode {
        entity,
        camera: FreeCamera::from_view(&active.view),
        params,
        range,
        filter,
    });
    update_photo_mode(world, &FreeCameraInput::default(), 0.0);
    Ok(())
}

/// Flies the photo camera one frame of `dt` real seconds (`begin_frame`'s, not `game_dt`) and
/// resolves the view again. Does nothing while photo mode is closed.
pub fn update_photo_mode(world: &mut World, input: &FreeCameraInput, dt: f32) {
    let Some(mut photo) = world.resource::<PhotoMode>().copied() else {
        return;
    };
    if let Some(query) = world.resource::<PhysicsWorld>().map(PhysicsWorld::query) {
        let (params, range) = (photo.params, photo.range);
        let view = photo
            .camera
            .update(&query, &photo.filter, &params, &range, input, dt);
        if let Some(drawn) = world.get_mut::<CameraView>(photo.entity) {
            *drawn = view;
        }
        world.insert_resource(photo);
    }
    resolve_views(world);
}

/// Closes photo mode: the camera that has the view without it is drawn again, in one cut.
/// Returns whether it was open. A blend that ran as it opened is over.
pub fn close_photo_mode(world: &mut World) -> bool {
    let Some(photo) = world.remove_resource::<PhotoMode>() else {
        return false;
    };
    enable(world, photo.entity, false);
    if let Some(arbiter) = world.resource_mut::<ViewArbiter>() {
        arbiter.cut();
    }
    resolve_views(world);
    true
}

/// What the first person view from `source` looks through: the pawn, what it sits in, and as
/// many of its hit zones round the eye as a filter has room for.
fn seen_through(world: &World, source: Entity, view: &CameraView, radius: f32) -> QueryFilter {
    let none = QueryFilter::default();
    let (Some(physics), Some(rig)) = (
        world.resource::<PhysicsWorld>(),
        world.get::<CameraRig>(source),
    ) else {
        return none;
    };
    let query = physics.query();
    let Some(follow) = crate::plugin::follow_pose(world, &query, rig, source, None) else {
        return none;
    };
    let mut filter = follow.filter;
    let mut touched = Vec::new();
    // The zones that hold the eye first: with one of those left in, nothing opens.
    for reach in [INSIDE_M, radius] {
        let ball = ShapeRef::sphere(reach);
        query.overlap(&ball, view.position, view.rotation, &filter, &mut touched);
        for hit in &touched {
            let own = hit
                .entity
                .and_then(|e| world.get::<HitZoneCollider>(e))
                .is_some_and(|zone| zone.owner == follow.target);
            if own && filter.exclude.iter().any(Option::is_none) {
                filter = filter.exclude_body(hit.body);
            }
        }
    }
    filter
}
