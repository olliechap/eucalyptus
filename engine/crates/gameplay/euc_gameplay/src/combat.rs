//! The combat systems: effects, abilities, damage and interaction, in that order each tick, after whatever
//! the game runs before them (weapons install themselves before [`EFFECTS`]).
//!
//! They need no physics, so a headless rules test can install [`CombatPlugin`] alone.

use euc_ecs::{SystemDesc, World};
use euc_physics::PhysicsWorld;

use crate::damage::{apply_damage, mark_hit_zones};
use crate::effects::tick_effects;
use crate::interaction::run_interaction;
use crate::{DamageLog, DamageQueue, EffectLibrary, GameplayClock, TagRegistry, GAMEPLAY_ACCESS};

pub const EFFECTS: &str = "gameplay.effects";
pub const ABILITIES: &str = "gameplay.abilities";
pub const DAMAGE: &str = "gameplay.damage";
pub const INTERACTION: &str = "gameplay.interaction";
pub const HIT_ZONES: &str = "gameplay.hit_zones";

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
        if world.resource::<DamageQueue>().is_none() {
            world.insert_resource(DamageQueue::default());
        }
        if world.resource::<DamageLog>().is_none() {
            world.insert_resource(DamageLog::default());
        }
        world.add_system_with(desc(EFFECTS), effects);
        let mut abilities = crate::AbilityRunner::new();
        // A `TraceTarget` task looks at the tick's physics and transforms (GAME-66).
        let abilities_desc = SystemDesc {
            reads: &[euc_physics::PHYSICS_ACCESS, euc_physics::TRANSFORM_ACCESS],
            ..desc(ABILITIES)
        };
        world.add_system_after(EFFECTS, abilities_desc, move |w: &mut World| {
            abilities.run(w)
        });
        world.add_system_after(ABILITIES, desc(DAMAGE), apply_damage);
        world.add_system_after(DAMAGE, desc(INTERACTION), run_interaction);
        if world.resource::<PhysicsWorld>().is_some() {
            world.add_system_between(
                euc_physics::POSE_COLLIDERS,
                euc_physics::SYNC_IN,
                SystemDesc {
                    name: HIT_ZONES,
                    reads: &[],
                    writes: &[GAMEPLAY_ACCESS, euc_physics::TRANSFORM_ACCESS],
                },
                mark_hit_zones,
            );
        }
        // After the step and before the tick's checkpoints and respawns, in every world
        // (ECS-12e; the order is `crate::plugin`'s).
        world.chain(
            euc_ecs::ScheduleLabel::Tick,
            &[euc_physics::SYNC_OUT, EFFECTS],
        );
        world.chain(
            euc_ecs::ScheduleLabel::Tick,
            &[INTERACTION, crate::CHECKPOINTS],
        );
        // Abilities trace from where the tick's movement left everyone, before riders are put on
        // their seats, with or without the gameplay plugin (GAME-66).
        world.chain(
            euc_ecs::ScheduleLabel::Tick,
            &[ABILITIES, euc_animation::EVALUATE],
        );
        #[cfg(feature = "vehicles")]
        world.chain(
            euc_ecs::ScheduleLabel::Tick,
            &[euc_vehicles::TELEMETRY, euc_vehicles::DAMAGE, EFFECTS],
        );
    }
}

fn effects(world: &mut World) {
    if let Some(clock) = world.resource_mut::<GameplayClock>() {
        clock.tick += 1;
    }
    tick_effects(world);
}
