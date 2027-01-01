//! Weapons for the gameplay framework (GAME-07): weapon data assets, fire modes, hitscan traces
//! through the physics query snapshot, ammo and reload, and fire events for VFX and audio;
//! seeded recoil and spread (GAME-08); projectiles under gravity and drag on batched sweeps and
//! melee swings on animation notifies (GAME-09).
//!
//! A [`WeaponDef`] is game data (`.weapon.ron`); [`WeaponLibrary`] resolves its damage type. A
//! [`Weapon`] entity belongs to an owner pawn and fires when it is the owner's
//! [`ActiveWeapon`], from the owner's `PawnInput` actions and view: a bot's fire is the same
//! request as a player's. Hits go through `euc_gameplay`'s damage pipeline with the shot's
//! sequence number. Install [`WeaponsPlugin`] after `GameplayPlugin` and `CombatPlugin`.
//! `examples/neutral.weapon.ron` is the engine's neutral example; a game's weapons are its own.

#![forbid(unsafe_code)]

mod ballistics;
mod def;
mod plugin;
mod recoil;
mod weapon;

pub use ballistics::{
    fly_projectiles, fly_projectiles_seen, projectile_impact, projectile_life, projectile_shot,
    run_projectiles, run_swing, step_ballistic, swing_is_open, ImpactAuthority, ProjectileExpired,
    ProjectileFate, ProjectileShot, ProjectileSight, ShotImpact, Swing, SwingHits,
    MAX_SWING_TARGETS, MELEE_CLOSE, MELEE_OPEN,
};
pub use def::{
    DamageProfile, Delivery, FireMode, ShotNoise, WeaponDef, WeaponId, WeaponLibrary,
    WeaponNoiseDefaults,
};
pub use plugin::{WeaponsPlugin, WEAPONS, WEAPON_LOUDNESS};
pub use recoil::{pellet_seed, shot_direction, shot_rng, RecoilPattern, RecoilState, SpreadModel};
pub use weapon::{
    aim_of, apply_weapon_step, apply_weapon_step_with, bullet_filter, hit_owner, hold_fire,
    look_from_eye, pellet_line, pellet_line_in, reserve_for, run_weapons, seat_holds_fire,
    shot_line, step_weapon, trace_hitscan, trace_hitscan_drawn, trace_hitscan_drawn_in,
    weapon_actions, ActiveWeapon, DrawnBodies, HitscanTrace, HitscanTraces, Launch, ShotHit,
    StepShot, Weapon, WeaponEvent, WeaponFired, WeaponState, WeaponStep,
};
#[allow(deprecated)]
pub use weapon::{AimOrigin, CoverTest, HitscanView};
