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
    run_projectiles, step_ballistic, ProjectileExpired, ProjectileShot, ShotImpact, Swing,
    MELEE_CLOSE, MELEE_OPEN,
};
pub use def::{DamageProfile, Delivery, FireMode, WeaponDef, WeaponId, WeaponLibrary};
pub use plugin::{WeaponsPlugin, WEAPONS};
pub use recoil::{shot_direction, shot_rng, RecoilPattern, RecoilState, SpreadModel};
#[allow(deprecated)]
pub use weapon::AimOrigin;
pub use weapon::{
    aim_of, apply_weapon_step, look_from_eye, reserve_for, run_weapons, shot_line, step_weapon,
    trace_hitscan, weapon_actions, ActiveWeapon, ShotHit, StepShot, Weapon, WeaponEvent,
    WeaponFired, WeaponState, WeaponStep,
};
