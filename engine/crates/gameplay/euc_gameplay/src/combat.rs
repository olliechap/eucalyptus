//! The combat systems: effects, damage and interaction, in that order each tick, after whatever
//! the game runs before them (weapons install themselves before [`EFFECTS`]).
//!
//! They need no physics, so a headless rules test can install [`CombatPlugin`] alone.

use euc_ecs::{SystemDesc, World};
use euc_physics::PhysicsWorld;

use crate::effects::tick_effects;
use crate::{EffectLibrary, GameplayClock, TagRegistry, GAMEPLAY_ACCESS};

pub const EFFECTS: &str = "gameplay.effects";

const ACCESS: &[&str] = &[GAMEPLAY_ACCESS];

/// Installs the combat systems and their resources (an empty [`TagRegistry`] and
/// [`EffectLibrary`] unless the game inserted its own first).
#[derive(Clone, Copy, Debug, Default)]
pub struct CombatPlugin;

impl CombatPlugin {
    pub fn install(&self, world: &mut World) {
        let tick_dt = world
            .resource::<PhysicsWorld>()
            .map_or(1.0 / 60.0, |p| p.desc().tick_dt());
        if world.resource::<GameplayClock>().is_none() {
            world.insert_resource(GameplayClock { tick: 0, tick_dt });
        }
        if world.resource::<TagRegistry>().is_none() {
            world.insert_resource(TagRegistry::new());
        }
        if world.resource::<EffectLibrary>().is_none() {
            world.insert_resource(EffectLibrary::new());
        }
        let desc = |name| SystemDesc {
            name,
            reads: &[],
            writes: ACCESS,
        };
        world.add_system_with(desc(EFFECTS), effects);
    }
}

fn effects(world: &mut World) {
    if let Some(clock) = world.resource_mut::<GameplayClock>() {
        clock.tick += 1;
    }
    tick_effects(world);
}
