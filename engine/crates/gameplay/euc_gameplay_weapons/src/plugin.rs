//! Installs the weapon system.

use euc_ecs::{SystemDesc, World};
use euc_gameplay::{CombatPlugin, GAMEPLAY_ACCESS};
use euc_physics::PHYSICS_ACCESS;

use crate::weapon::run_weapons;
use crate::{Weapon, WeaponFired, WeaponLibrary, WeaponNoiseDefaults};

pub const WEAPONS: &str = "gameplay.weapons";
/// Each shot's noise as `GameplayLoudness` (GAME-42), from last tick's `WeaponFired`.
pub const WEAPON_LOUDNESS: &str = "gameplay.weapon_loudness";

/// Installs `gameplay.weapons` before `gameplay.effects`, so this tick's hits are damage this
/// tick. Installs [`CombatPlugin`] first if the world has no combat systems yet.
#[derive(Clone, Copy, Debug, Default)]
pub struct WeaponsPlugin;

impl WeaponsPlugin {
    pub fn install(&self, world: &mut World) {
        if world.resource::<euc_gameplay::GameplayClock>().is_none() {
            CombatPlugin.install(world);
        }
        if world.resource::<WeaponLibrary>().is_none() {
            world.insert_resource(WeaponLibrary::new());
        }
        world.add_system_before(
            euc_gameplay::EFFECTS,
            SystemDesc {
                name: WEAPONS,
                reads: &[PHYSICS_ACCESS],
                writes: &[GAMEPLAY_ACCESS],
            },
            run_weapons,
        );
        // Before gameplay's own loudness, so a reader pinned after `gameplay.loudness` (anti-cheat's
        // visibility gather) sees every noise of the tick.
        world.add_system_between(
            WEAPONS,
            euc_gameplay::LOUDNESS,
            SystemDesc {
                name: WEAPON_LOUDNESS,
                reads: &[],
                writes: &[GAMEPLAY_ACCESS],
            },
            weapon_loudness,
        );
        // Shots after the step, on this tick's bodies; their noise after the tick's respawns
        // (ECS-12e; the order is `euc_gameplay`'s plugin doc).
        world.chain(
            euc_ecs::ScheduleLabel::Tick,
            &[euc_physics::SYNC_OUT, WEAPONS, euc_gameplay::EFFECTS],
        );
        world.chain(
            euc_ecs::ScheduleLabel::Tick,
            &[
                euc_gameplay::RESPAWN,
                WEAPON_LOUDNESS,
                euc_gameplay::LOUDNESS,
            ],
        );
    }
}

/// [`WEAPON_LOUDNESS`]: each `WeaponFired` the last tick sent (the server's shots, a client's
/// first predictions; never a resimulation's) as a noise at the shot's origin, made by the
/// weapon's owner, with the def's [`crate::ShotNoise`].
fn weapon_loudness(world: &mut World) {
    let fired = world.read_events::<WeaponFired>();
    if fired.is_empty() {
        return;
    }
    let defaults = world
        .resource::<WeaponNoiseDefaults>()
        .copied()
        .unwrap_or_default();
    let mut noises = Vec::new();
    if let Some(library) = world.resource::<WeaponLibrary>() {
        for f in &fired {
            let Some(def) = world
                .get::<Weapon>(f.weapon)
                .and_then(|w| library.get(w.def))
            else {
                continue;
            };
            if let Some((kind, radius)) = def.shot_noise(&defaults) {
                noises.push((kind, f.origin, radius, f.owner));
            }
        }
    }
    for (kind, at, radius, owner) in noises {
        euc_gameplay::emit_loudness(world, kind, at, radius, Some(owner));
    }
}
