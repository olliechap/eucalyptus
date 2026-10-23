//! Installs the weapon system.

use euc_ecs::{SystemDesc, World};
use euc_gameplay::{CombatPlugin, GAMEPLAY_ACCESS};
use euc_physics::PHYSICS_ACCESS;

use crate::weapon::run_weapons;
use crate::WeaponLibrary;

pub const WEAPONS: &str = "gameplay.weapons";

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
    }
}
