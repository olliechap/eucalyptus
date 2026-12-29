//! Gameplay framework v1: players and pawns, character movement, checkpoints and saves.
//!
//! - [`PlayerController`] links a player to the [`Pawn`] it possesses. Its [`ControllerInput`]
//!   holds one plain [`MoveIntent`] per tick, from [`intent_from_actions`] or the tick's
//!   `InputFrame` ([`intent_from_frame`], the `euc_input` adapters), a bot, a replay or a test script.
//! - [`CharacterMovement`] is a kinematic controller over `euc_physics` scene queries. Modes:
//!   walk, sprint, crouch, slide, jump and fall (with coyote time and a jump buffer), vault and
//!   mantle, climb (stamina, hang when empty, over the top edge) and ladder.
//! - Every feel number is a field of [`MovementParams`]: a RON asset (`.move.ron`), cvars named
//!   `gameplay.move.<field>` and the `gameplay.move.step_height_m` setting. The numbers in
//!   `Default` are engine template defaults from the feel spec, not rules.
//! - The camera rigs (third person with an over-the-shoulder aim, and first person) live in
//!   `euc_gameplay_camera`, re-exported as [`camera`]; the `gameplay.camera` system runs them on
//!   each controller's pawn each tick, or the game runs them each frame with input's late-latched
//!   look ([`present_cameras`], [`CameraPresentation::Frame`]).
//! - Root motion is a per-tick displacement on [`RootMotion`], consumed by movement. With
//!   `euc_animation`, [`anim`] turns the graph's root motion into it and writes movement state
//!   into the graph's parameters; the capsule stays authoritative.
//! - [`Checkpoint`] trigger volumes set a pawn's [`RespawnPoint`]; pawns respawn on request or
//!   below the kill height in [`RespawnRules`].
//! - [`SaveGame`] files are versioned, migrated, checksummed with blake3 and written atomically.
//! - [`harness`] is a public scripted-input harness and greybox builder for movement tests.
//! - [`scenario`] runs `.scenario.ron` assets on the harness and checks what they expect.
//!
//! - Gameplay tags ([`TagRegistry`], [`TagSet`]) are hierarchical interned names; attributes
//!   ([`AttributeSet`]) have a base and a current value aggregated from modifiers in a fixed
//!   order. They are the base for effects, abilities and damage.
//!
//! - Effects ([`GameplayEffect`], [`apply_effect`]) change attributes and grant tags, instantly,
//!   for a time, for ever or every period, stacking by rule and expiring on the tick
//!   ([`CombatPlugin`] runs them).
//! - Damage ([`DamageRequest`], [`send_damage`]) is one pipeline for players, bots and the world:
//!   resistances, armour and hit zone, then health, with [`Damaged`], [`Downed`] and [`Killed`].
//! - Interaction ([`Interactor`], [`Interactable`]) focuses what a pawn looks at and uses it on
//!   the pawn's use action: toggles, pickups into [`Carried`], or the game's own use.
//!
//! Install [`GameplayPlugin`] after `euc_physics::PhysicsPlugin`. Stakes, pots and other game
//! rules are game content and do not live here.

#![forbid(unsafe_code)]

mod abilities;
mod ability_trace;
#[cfg(feature = "tools")]
mod agent_surface;
mod aim;
pub mod anim;
mod anim_lod;
mod attributes;
mod bots;
mod breath;
/// The camera rigs, from `euc_gameplay_camera`.
pub mod camera {
    pub use euc_gameplay_camera::*;
}
mod checkpoint;
mod combat;
mod damage;
mod effects;
mod error;
mod exits;
mod frame_plugin;
pub mod harness;
mod intent;
mod interaction;
mod inventory;
mod loot;
mod loudness;
mod movement;
pub mod order;
mod params;
mod photo;
mod place;
mod player;
mod plugin;
mod present;
mod riding;
mod save;
/// The [`CellStore`] over world partition (GAME-45): a streamed world's cell deltas in saves.
#[cfg(feature = "world")]
pub mod save_world;
mod save_writer;
mod saved_items;
pub mod scenario;
pub mod script_api;
mod seat_camera;
mod seat_shots;
mod shake;
mod sight;
mod surroundings;
mod tags;
#[cfg(feature = "vehicles")]
mod vehicle_seats;
#[cfg(feature = "vehicles")]
mod vehicle_sounds;
#[cfg(feature = "vehicles")]
mod vehicles;
mod warped;

pub use abilities::{
    can_activate, cancel_ability, grant_ability, install_abilities, revoke_ability, try_activate,
    AbilityActivated, AbilityCtx, AbilityDef, AbilityEndReason, AbilityEnded, AbilityId,
    AbilityLibrary, AbilityLogic, AbilityLogicRegistry, AbilityNetPolicy, AbilityRunner,
    AbilitySignal, AbilitySystem, AbilityTask, AbilityTaskEvent, AbilityWait, ActivationFailure,
    ActivationKey, ActiveAbility, AppliedEffect, EffectTarget, ABILITY_EXTENSION, MAX_ABILITIES,
    MAX_ABILITY_EFFECTS, MAX_ABILITY_TASKS, MAX_ACTIVE_ABILITIES, MAX_GRANTED_ABILITIES,
};
pub use ability_trace::{
    preview_target, TargetTrace, TraceMiss, MAX_TRACE_RADIUS_M, MAX_TRACE_REACH_M,
};
#[cfg(feature = "tools")]
pub use agent_surface::{GameplaySurface, GAMEPLAY_CONTENT_DIR};
pub use aim::{
    eye_of, look_angles_to, look_dir, look_of, look_rotation, shoulder_pose, solve_aim,
    solve_aim_with, AimPose, AimRig, AimSolve, AimStance, PawnEye, Shoulder, ShoulderPose,
};
pub use anim_lod::{CameraLodViewer, NetworkedAnimLod, ANIM_LOD_PIN};
pub use attributes::{
    aggregate, Attribute, AttributeDef, AttributeId, AttributeModifier, AttributeSet,
    AttributeSetDef, AttributeSlot, ModOp,
};
pub use bots::{
    pull_against, run_bot_controllers, sync_bot_eyes, view_dir, BotSteering, BotsPlugin, ViewKick,
    BLOCKED_TICKS, BOT_CONTROLLERS, BOT_EYES,
};
pub use breath::Breath;
pub use checkpoint::{
    Checkpoint, CheckpointReached, RespawnPoint, RespawnRequest, RespawnRules, Respawned,
};
pub use combat::{CombatPlugin, ABILITIES, DAMAGE, EFFECTS, HIT_ZONES, INTERACTION};
pub use damage::{
    apply_damage, hit_zone_collider, mitigate, resolve_hit, revive, send_damage, DamageLog,
    DamageLogEntry, DamageQueue, DamageRequest, DamageSource, DamageTaker, Damaged, Downed,
    HitZone, HitZoneCollider, Killed, LifeState,
};
pub use effects::{
    apply_effect, remove_effect, tick_effects, ActiveEffect, ActiveEffectHandle, ActiveEffects,
    EffectContext, EffectDuration, EffectEvent, EffectId, EffectLibrary, EffectModifier,
    GameplayClock, GameplayEffect, StackingPolicy, EFFECT_SOURCE_BIT,
};
pub use error::GameplayError;
/// The shared stamina meter (GAME-51), the type `euc_gameplay_topdown` uses too.
pub use euc_gameplay_stamina::{Stamina, StaminaParams};
pub use frame_plugin::{
    look_rig, present_frame, FramePresentationPlugin, FramePresenter, PresentWatch,
    FRAME_PRESENTATION_PLUGIN, PRESENT_ORDER,
};
pub use intent::{
    frame_from_intent, intent_from_actions, intent_from_frame, look_angles, IntentBindings,
    MoveIntent, PawnActions, PawnCommand,
};
pub use interaction::{
    find_focus, request_use, run_interaction, Carried, InteractAction, InteractOutcome,
    Interactable, Interacted, Interactor, UseRequest, UseRequests,
};
pub use inventory::{
    apply_queued_txns, apply_txn, give, submit_txn, take, Inventory, InventoryError,
    InventoryLayout, InventoryOp, InventoryTxn, InventoryTxnResult, InventoryTxns, ItemCatalog,
    ItemConsumed, ItemDef, ItemEquipped, ItemId, ItemUsed, SlotKind, Stack, TxnApplied,
    DROP_PROMPT, DROP_RANGE_M, INVENTORY_LAYOUT_EXTENSION, ITEM_EXTENSION,
};
pub use loot::{
    loot_rng, simulate_loot, LootCtx, LootDrop, LootEntryDef, LootKind, LootTableDef, LootTables,
    LOOT_EXTENSION, MAX_LOOT_DEPTH, MAX_LOOT_ROLLS,
};
pub use loudness::{emit_loudness, movement_noise_radius, FootstepState, MOVING_MPS};
pub use movement::{
    contact_clear, pawn_capsule, step_movement, CharacterMovement, ExternalStep, LadderGrip,
    Mantle, MovementMode, PawnStep, RootMotion, SetSprintMeter, SprintStamina, WallGrip,
};
pub use params::{MovementParams, SETTING_KEYS};
pub use photo::{
    add_photo_camera, close_photo_mode, open_photo_mode, update_photo_mode, PhotoError, PhotoMode,
};
pub use place::{place_pawn, standing_place};
pub use player::{
    possess, spawn_player, unpossess, ActiveGameMode, ControllerInput, ControllerKind, FreeRoam,
    GameMode, MatchState, Pawn, PawnInput, PawnKind, PlayerController, PlayerId,
};
pub use plugin::{
    GameplayPlugin, CAMERA, CAMERA_SHAKE, CHECKPOINTS, CONTROLLERS, GAMEPLAY_ACCESS, LOUDNESS,
    MOVEMENT, RESPAWN, SAVES, VIEW,
};
pub use present::{
    camera_follow_pose, present_cameras, record_presentation, reticle, CameraPresentation,
    PresentationRecorder, PreviousAimPose, RECORD_PRESENTATION_ORDER,
};
pub use riding::{
    bail_out, change_seat, dismount_point, end_followed_ride, follow_ride, may_sit,
    request_dismount, riders_of, seat_at_once, start_mount, start_mount_on, DismountRefusal,
    Dismounted, MountRefusal, MountSeat, Mountable, Mounted, RidePhase, Riding, SeatCamera,
    SeatLean, RIDERS,
};
pub use save::{
    apply_tombstones, capture_save, capture_save_with, destroy, engine_migrations, persist,
    persist_unidentified, restore_save, restore_save_with, CapturedSave, CellDelta, CellStore,
    DirSaveStorage, FinishedCells, GlobalSave, MemorySaveStorage, Migration, PawnSave, Persistent,
    ReadCells, Restored, RideSave, SaveCodec, SaveError, SaveGame, SaveHeader, SaveKind,
    SaveOutcome, SaveParticipant, SaveStorage, SaveTicket, SavedCells, Saves, SubsystemBlob,
    Tombstones, MAX_SAVE_PAYLOAD, MIGRATE_ADD_ITEMS, MIGRATE_ADD_TOMBSTONES,
    MIGRATE_CELL_TOMBSTONES, MIGRATE_SAVE_IDS_TO_GUIDS, SAVE_CHUNK, SAVE_FORMAT, SAVE_MINTER_ID,
    SAVE_SCHEMA,
};
pub use saved_items::{place_saved_items, ItemCount, ItemsSave, SavedItems, SlotSave};
pub use scenario::{
    run_scenario, validate_gameplay_assets, AssetFinding, Expect, Lane, Scenario, ScenarioReport,
    ScenarioStep,
};
pub use script_api::register_script_api;
pub use seat_camera::seat_view;
pub use seat_shots::{
    may_shoot, seat_velocity, LeftSeat, SeatShot, ShootArc, ShootsFrom, ShotPasses,
};
pub use shake::{CameraClock, KickAt, ShakeAt, ShakeSettingsFeed, ShakeTriggers, ViewAspect};
pub use sight::{
    follow_sight_blocker, live_sight_blockers, sight_blocked, sight_blockers_at, sight_tick,
    smoke_volume, smoke_volumes_at, spawn_sight_blocker, SightBlocker, SightBlockerStats,
    SightBlocking, SmokeShape, SmokeSpawn, SIGHT_BLOCKERS,
};
pub use surroundings::{
    MoveEnvironment, MovementPush, MovementVolume, SurfaceMovement, SurfaceResponse,
};
pub use tags::{TagBits, TagId, TagRegistry, TagSet, TagTable, INLINE_TAGS, MAX_TAGS};
#[cfg(feature = "vehicles")]
pub use vehicle_seats::{
    control_mode, drive_seated, seat_of, seats_of, NetworkedSeats, SeatFit, VEHICLE_SEATS,
};
#[cfg(feature = "vehicles")]
pub use vehicle_sounds::{
    VehicleSoundError, VehicleSoundSet, VehicleSoundSets, VehicleSoundState, VehicleSounds,
    VEHICLE_SOUNDS_MAX_KEY, VEHICLE_SOUND_SET_VERSION,
};
#[cfg(feature = "vehicles")]
pub use vehicles::{VehicleBindings, VehicleIntent};
pub use warped::{
    start_warped_move, use_stand_point, TraversalMontages, WarpRefusal, WarpedMontage, WarpedMove,
    WarpedMoveEnd, WarpedMoveEnded, WarpedMoveKind, WarpedUse, WARPED_MOVES, WARPED_STARTS,
};

// GAME-22: the camera types used to be re-exported here. `#[deprecated]` has no effect on a
// `pub use`, so the old root paths are deprecated type aliases, which still build struct
// literals, enum variants and patterns. Three old uses fail without a warning, since an alias
// cannot be imported through or shadow a glob: `use euc_gameplay::CameraMode::ThirdPerson` (E0432),
// and `use euc_gameplay::*` beside `use euc_gameplay::camera::*` or `use euc_gameplay_camera::*`
// (E0659). Import from `euc_gameplay::camera` instead. Remove the aliases in a later release.
#[deprecated(
    since = "0.1.0",
    note = "use `euc_gameplay::camera::AimParams` or `euc_gameplay_camera::AimParams`"
)]
pub type AimParams = camera::AimParams;
#[deprecated(
    since = "0.1.0",
    note = "use `euc_gameplay::camera::CameraMode` or `euc_gameplay_camera::CameraMode`"
)]
pub type CameraMode = camera::CameraMode;
#[deprecated(
    since = "0.1.0",
    note = "use `euc_gameplay::camera::CameraParams` or `euc_gameplay_camera::CameraParams`"
)]
pub type CameraParams = camera::CameraParams;
#[deprecated(
    since = "0.1.0",
    note = "use `euc_gameplay::camera::CameraPose` or `euc_gameplay_camera::CameraPose`"
)]
pub type CameraPose = camera::CameraPose;
/// Deprecated root path of [`camera::CameraRig`]; the old path warns:
///
/// ```compile_fail
/// #![deny(deprecated)]
/// let _ = euc_gameplay::CameraRig::default();
/// ```
#[deprecated(
    since = "0.1.0",
    note = "use `euc_gameplay::camera::CameraRig` or `euc_gameplay_camera::CameraRig`"
)]
pub type CameraRig = camera::CameraRig;
#[deprecated(
    since = "0.1.0",
    note = "use `euc_gameplay::camera::CameraView` or `euc_gameplay_camera::CameraView`"
)]
pub type CameraView = camera::CameraView;
