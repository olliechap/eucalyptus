//! Players, controllers, pawns, possession and the game mode.

use euc_ecs::{Component, Entity, Resource, World};
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{serde_math, RigidBody, WorldTransform};
use serde::{Deserialize, Serialize};

use crate::{
    pawn_capsule, CharacterMovement, GameplayError, MoveIntent, MovementParams, RespawnPoint,
    RootMotion,
};

/// Stable for the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct PlayerId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ControllerKind {
    LocalHuman,
    RemoteHuman,
    Bot,
    NpcBrain,
}

/// Who is playing and what they control.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlayerController {
    pub player: PlayerId,
    pub kind: ControllerKind,
    #[serde(with = "serde_math::opt_entity")]
    pub pawn: Option<Entity>,
    #[serde(with = "serde_math::opt_entity")]
    pub camera_rig: Option<Entity>,
}

impl Component for PlayerController {}

/// This tick's intent for a controller: movement, view and actions (fire, aim, reload, use,
/// melee). Whatever drives the controller writes it: the `euc_input` adapter, a bot or NPC
/// brain (often through [`crate::PawnCommand`]), a replay or a test script. There is no other
/// way in, so weapons and movement see the same request whoever sent it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ControllerInput(pub MoveIntent);

impl Component for ControllerInput {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PawnKind {
    Character,
    Vehicle,
    Spectator,
    Drone,
}

/// Something a controller can possess.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pawn {
    #[serde(with = "serde_math::opt_entity")]
    pub controller: Option<Entity>,
    pub kind: PawnKind,
}

impl Component for Pawn {}

/// The intent the pawn acts on this tick, copied from its controller. An unpossessed pawn
/// gets an empty intent, so it stops.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PawnInput(pub MoveIntent);

impl Component for PawnInput {}

/// Gives `controller` the `pawn`. A pawn already held by another controller is refused; the
/// controller's old pawn is released.
pub fn possess(world: &mut World, controller: Entity, pawn: Entity) -> Result<(), GameplayError> {
    let current = world
        .get::<PlayerController>(controller)
        .ok_or(GameplayError::NotAController(controller))?
        .pawn;
    let holder = world
        .get::<Pawn>(pawn)
        .ok_or(GameplayError::NotAPawn(pawn))?
        .controller;
    if let Some(by) = holder.filter(|by| *by != controller) {
        return Err(GameplayError::AlreadyPossessed { pawn, by });
    }
    if let Some(old) = current.filter(|old| *old != pawn) {
        if let Some(p) = world.get_mut::<Pawn>(old) {
            p.controller = None;
        }
    }
    if let Some(p) = world.get_mut::<Pawn>(pawn) {
        p.controller = Some(controller);
    }
    if let Some(c) = world.get_mut::<PlayerController>(controller) {
        c.pawn = Some(pawn);
    }
    Ok(())
}

/// Releases the controller's pawn and returns it.
pub fn unpossess(world: &mut World, controller: Entity) -> Result<Option<Entity>, GameplayError> {
    let pawn = world
        .get_mut::<PlayerController>(controller)
        .ok_or(GameplayError::NotAController(controller))?
        .pawn
        .take();
    if let Some(p) = pawn.and_then(|pawn| world.get_mut::<Pawn>(pawn)) {
        p.controller = None;
    }
    Ok(pawn)
}

/// Spawns a controller and a character pawn standing at `feet`, facing `yaw`, and possesses
/// it. Returns `(controller, pawn)`.
pub fn spawn_player(
    world: &mut World,
    player: PlayerId,
    kind: ControllerKind,
    params: MovementParams,
    feet: WorldPos,
    yaw: f32,
) -> Result<(Entity, Entity), GameplayError> {
    params.validate()?;
    let pawn = world.spawn();
    let dead = |_| GameplayError::Dead(pawn);
    world
        .insert(
            pawn,
            WorldTransform {
                position: feet,
                rotation: Quat::from_axis_angle(Vec3::UP, yaw),
            },
        )
        .map_err(dead)?;
    world.insert(pawn, RigidBody::kinematic()).map_err(dead)?;
    world
        .insert(pawn, pawn_capsule(&params, false))
        .map_err(dead)?;
    world
        .insert(pawn, CharacterMovement::new(&params, yaw))
        .map_err(dead)?;
    world.insert(pawn, params).map_err(dead)?;
    world.insert(pawn, PawnInput::default()).map_err(dead)?;
    world.insert(pawn, RootMotion::default()).map_err(dead)?;
    world
        .insert(
            pawn,
            RespawnPoint {
                position: feet,
                yaw,
                checkpoint: None,
            },
        )
        .map_err(dead)?;
    world
        .insert(
            pawn,
            Pawn {
                controller: None,
                kind: PawnKind::Character,
            },
        )
        .map_err(dead)?;
    let controller = world.spawn();
    let dead = |_| GameplayError::Dead(controller);
    world
        .insert(
            controller,
            PlayerController {
                player,
                kind,
                pawn: None,
                camera_rig: None,
            },
        )
        .map_err(dead)?;
    world
        .insert(
            controller,
            ControllerInput(MoveIntent {
                look_yaw: yaw,
                ..MoveIntent::default()
            }),
        )
        .map_err(dead)?;
    possess(world, controller, pawn)?;
    Ok((controller, pawn))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MatchState {
    WaitingToStart,
    InProgress,
    Ended,
}

/// The rules of the current session. A game implements this; [`FreeRoam`] is the default.
pub trait GameMode: Send + Sync + 'static {
    fn name(&self) -> &str;

    /// Asked before a pawn respawns at its checkpoint. Return false to leave it where it is.
    fn allow_respawn(&self, _pawn: Entity) -> bool {
        true
    }
}

/// No rules: every pawn may move and respawn.
#[derive(Clone, Copy, Debug, Default)]
pub struct FreeRoam;

impl GameMode for FreeRoam {
    fn name(&self) -> &str {
        "free_roam"
    }
}

/// The game mode resource.
pub struct ActiveGameMode {
    pub mode: Box<dyn GameMode>,
    pub state: MatchState,
}

impl ActiveGameMode {
    pub fn new(mode: impl GameMode) -> Self {
        Self {
            mode: Box::new(mode),
            state: MatchState::InProgress,
        }
    }
}

impl Resource for ActiveGameMode {}
