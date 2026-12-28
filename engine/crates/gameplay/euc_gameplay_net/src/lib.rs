//! Gameplay's networked declarations (GAME-13): the wire mirrors of a pawn's state, and one
//! registration that runs the same pawn step on the server and in each client's prediction.
//!
//! `euc_gameplay` and `euc_gameplay_weapons` stay free of networking; this crate depends on
//! them, never the other way, and never on `euc_gameplay_camera`, so camera shake and other
//! cosmetic layers cannot reach predicted state.
//!
//! Its systems take these places in `euc_gameplay`'s tick order (ECS-12e), on either side and
//! whichever plugin was installed first: `gameplay_net.no_root_motion`, `gameplay_net.hand_over`
//! and `gameplay_net.publish_limits` before `gameplay.root_motion`;
//! `gameplay_net.drop_sprint_requests` between `gameplay.riders` and `gameplay.movement`;
//! `gameplay_net.publish_rigs`, `gameplay_net.follow_pawns`, `gameplay_net.follow_sight_blockers`,
//! `gameplay_net.bot_frames` and `netcode.server.before` after `gameplay.warped_starts` and before
//! `physics.pose_colliders`; `gameplay_net.publish_interest` after `physics.sync_out` and before the
//! tick's weapons and combat; `gameplay_net.record_before_respawn` after `gameplay.checkpoints`,
//! then `gameplay.respawn`, `gameplay_net.respawn_mirrors` and `gameplay_net.record_motion`, before
//! `gameplay.weapon_loudness`; `gameplay_net.anim_lod_focus` between `gameplay.camera_shake` and
//! `gameplay.camera`; `gameplay_net.anim_lod_pin` after `gameplay.anim_lod_pin`, then networked
//! animation's systems before `anim.evaluate`, and its publishing after `anim.sockets`.
//!
//! How a networked pawn runs:
//! - On the server, the game spawns a pawn as usual (`spawn_player`) and calls
//!   [`make_networked`] with its replication class, then gives it an `Owner`. Its mirrors
//!   ([`NetPawn`], [`NetPawnMotion`], [`NetAimStance`], [`NetPawnRig`]) are now its state, and
//!   `ExternalStep` keeps `gameplay.movement` off it. Its `MovementParams` stay the server's to
//!   change: [`NetMovementParams`] carries them to every client when they change (GAME-40).
//! - [`GameplayNetPlugin::register`] adds the predicted mirrors and the `gameplay_net.pawn`
//!   step to the `Prediction` both sides' netcode plugins take, so the server steps owned pawns
//!   with their owners' input and each client predicts its own. The step loads the mirrors into
//!   `CharacterMovement` and `AimStance` (probing the ground body again), advances the stance,
//!   runs `step_movement` and stores the result back, with the pawn's transform, movement and
//!   `PawnInput` as caches the rest of gameplay reads.
//! - On a client, `gameplay_net.follow_pawns` gives each replicated pawn its gameplay
//!   components the first time, applies its eye and aim rig, and moves each pawn it does not
//!   predict to its newest server state. So `eye_of` and the aim solve read, through those
//!   caches, only `NetPawn`, `NetAimStance` and `NetPawnRig`, which is what NETC-06 rewinds.
//!
//! - Weapons (GAME-38, [`make_networked_weapon`]): a weapon entity owned by its pawn's
//!   controller mirrors its fire state ([`NetWeapon`], predicted) and configuration
//!   ([`NetWeaponBinding`], [`NetWeaponSeed`]); the pawn's [`NetLoadout`] names the slot it fires.
//!   `gameplay_net.weapons` steps them after the pawns on both sides; a client's cosmetic fire is
//!   tied to the server's verdict by [`PredictionKey`] in [`PredictedEffects`].
//! - Projectiles (GAME-39): a networked projectile weapon's projectiles spawn under prediction
//!   keys through `PredictionContext::spawn` on both sides, carry [`NetProjectile`] and
//!   [`NetProjectileSpec`], and fly in `gameplay_net.projectiles` after the physics step. Melee
//!   weapons network too: a swing's start and length are predicted, its hits are the server's.
//! - Interpolation (NETC-05): [`NetPawn`] and [`NetProjectile`] are registered as interpolated,
//!   so a client draws other players' pawns and projectiles between their received states at
//!   its render time, through their `VisualOffset`, while `WorldTransform` stays at the newest
//!   state; `follow_pawns` gives each remote projectile that `WorldTransform`.
//!
//! - Interest management (GAME-41): after the physics step the server writes each replicated
//!   entity's `NetOrigin` and each owning client's view (its pawn's eye and look) and team (its
//!   pawn's `NetTeam`) into `NetViews`, so replication's spatial relevancy works with no setup.
//!
//! - Anti-cheat data (GAME-14, ACHT-02): before movement the server fills netcode's
//!   `ValidationLimits` and each pawn's `NetValidation`; after the step and respawns it writes
//!   each pawn's `ServerMotion` ([`RECORD_MOTION`]), and each server shot spends its weapon's
//!   `FireBucket`, a shot that overdraws it being refused (`HitRejectReason::FireRate`).
//!
//! - Server bot fill (BEH-10): a fill bot is a pawn owned by one of the server's local seats
//!   ([`seat_bot`]); [`BOT_FRAMES`] turns its bot controller's intent into the seat's input
//!   frame, so the one server step moves and fires it as a player, and [`hand_to_client`] gives
//!   its pawn to a human who takes its place.
//!
//! - Vehicles (VEH-17): [`NetVehiclePlugin`], a plugin of its own, and [`make_networked_vehicle`].
//!   The player in whose hands a vehicle is predicts it with `euc_vehicles`' own step; everybody
//!   else sees its chassis interpolated and its telemetry as the driver's. A player's
//!   pawn gets in and out by `use` (GAME-73, [`NetSeat`]), and whoever takes the wheel is given the
//!   vehicle; or the game gives it an `Owner` itself.
//!
//! - Weather (WTHR-06): [`NetWeatherPlugin`], a plugin of its own. The server sends its clock, each
//!   region's chain, the fronts and the overrides; a client's grid goes on from them by itself.
//!
//! - Recording a game with no network (GAME-79): [`SessionRecordPlugin`]. While a file is written,
//!   the pawns and vehicles named by [`record_pawn`] and [`record_vehicle`] have the same mirrors as
//!   a server's, and the game plays as it would without them.
//!
//! The server stays authoritative: clients only predict, and every outcome comes from the
//! server's state.

// The harness and the scenarios name this crate by its own name, as its tests do.
extern crate self as euc_gameplay_net;

// The camera's presentation record (GAME-28) must run before netcode's prediction steps the
// local pawn, or a client's own pawn would never blend its crouch, aim or shoulder.
const _: () = assert!(euc_gameplay::RECORD_PRESENTATION_ORDER < euc_netcode::NETCODE_TICK_ORDER);

mod anim;
mod anim_lod;

mod cover;
#[cfg(feature = "tools")]
pub mod harness;
#[cfg(feature = "tools")]
pub mod hitreg;
mod interest;
mod late;
#[cfg(feature = "tools")]
pub use late::LateClaimProbe;
mod mirror;
mod outcome;
#[cfg(feature = "tools")]
pub use outcome::SwingImpactProbe;
mod plugin;
mod projectile;
mod record;
mod ride;
mod riders;
mod seat_shot;
mod seats;
mod session_record;
mod sight;
mod validation;
mod vehicle;
mod vehicle_mirror;
mod weapon;
mod weather;

pub use anim::{
    root_motion_of, NetAnim, NetAnimGraph, NetAnimLibrary, NetAnimMotion, NetAnimPlugin,
    NetAnimPredict, NetAnimSide, NetAnimStats, NetMotionWarp, ANIM_FROM_MIRRORS, ANIM_PREDICT,
    ANIM_RELEASE, FOLLOW_ANIM, NET_ANIM_PRIORITY, PUBLISH_ANIM,
};
pub use anim_lod::{ANIM_LOD_FOCUS, ANIM_LOD_PIN};
pub use interest::{NetViewKind, PUBLISH_INTEREST};
pub use mirror::{
    load_movement, NetAimStance, NetCarried, NetMode, NetMovementParams, NetPawn, NetPawnMotion,
    NetPawnRig, NetShoulder, NetSprint, NetSprintParams,
};
pub use outcome::{PendingOutcomes, MAX_PENDING_PER_CLIENT};
pub use plugin::{
    make_networked, GameplayNetPlugin, NetIntent, NetPawnParams, NetSide, DROP_SPRINT_REQUESTS,
    FOLLOW_PAWNS, HAND_OVER, NO_ROOT_MOTION, PAWN_STEP, PROJECTILE_STEP, PUBLISH_RIGS, WEAPON_STEP,
};
pub use projectile::{NetProjectile, NetProjectileClass, NetProjectileSpec};
pub use record::{
    mark_discontinuity, MotionDiscontinuity, RECORD_BEFORE_RESPAWN, RECORD_MOTION, RESPAWN_MIRRORS,
};
pub use ride::{
    NetSeat, NetSeatFit, FOLLOW_RIDES, PLACE_RIDER, PLACE_RIDERS, SYNC_RIDES, SYNC_RIDES_LATE,
};
pub use riders::{NetRiderSeat, FOLLOW_SEATS, PUBLISH_SEATS};
pub use seats::{
    bot_frames, hand_to_client, hand_to_seat, seat_bot, unseat_bot, BotSeatsPlugin, SeatDevice,
    BOT_FRAMES,
};
pub use session_record::{
    record_pawn, record_vehicle, stop_recording, SessionRecordError, SessionRecordPlugin,
    SESSION_RECORD,
};
pub use sight::{make_networked_smoke, NetSightBlocker, FOLLOW_SIGHT_BLOCKERS};
pub use validation::{
    envelope, envelopes, fire_limits, mode_code, validation_coverage, MODES, PUBLISH_LIMITS,
};
// They were this crate's before INPUT-10.
pub use euc_gameplay::{VehicleBindings, VehicleIntent as NetVehicleIntent};
pub use vehicle::{
    make_networked_vehicle, place_networked_vehicle, repair_networked_vehicle, NetVehiclePlugin,
    NetVehicleStats, FOLLOW_VEHICLES, HAND_OVER_VEHICLES, PUBLISH_VEHICLES, SHOW_VEHICLES,
    VEHICLE_STEP, VEHICLE_STORE,
};
pub use vehicle_mirror::{
    NetVehicle, NetVehicleDamage, NetVehicleModel, NetVehicleRules, NetVehicleShown,
    NetVehicleWheels,
};
pub use weapon::{
    make_networked_weapon, HitClaim, HitClaims, KeyState, LedgerRecord, NetLoadout, NetWeapon,
    NetWeaponBinding, NetWeaponError, NetWeaponOf, NetWeaponSeed, PredictedEffects,
    PredictedFireCancelled, PredictedShot, PredictionKey, ResimFirstShot, FIRED_HISTORY_TICKS,
    LEDGER_TICKS, MAX_PELLET, MAX_WEAPON_SLOT,
};
pub use weather::{
    AuthoredState, ClockState, NetChain, NetFront, NetLook, NetOverride, NetWeatherAuthored,
    NetWeatherClock, NetWeatherPlugin, NetWeatherRegions, NetWetness, RegionsState, WeatherSync,
    FOLLOW_WEATHER, MAX_NET_OVERRIDES, PUBLISH_WEATHER, REGIONS_PER_ENTITY, WEATHER_CLASS,
    WEATHER_PRIORITY,
};
