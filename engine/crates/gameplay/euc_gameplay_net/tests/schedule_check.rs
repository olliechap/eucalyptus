//! ECS-12e: every engine world a test can build here leaves nothing unsaid in its schedules. A
//! Deterministic world refuses a schedule with an ambiguity or an order cycle, so each world is
//! checked in every schedule, with its plugins in either install order where the order is free.
//! Netcode's server systems and bot seats are in the scene tests' worlds, which run Deterministic.
//! Worlds with vehicles, weapons and races are in `race_order.rs` (GAME-84).

use euc_animation::AnimationPlugin;
use euc_ecs::{World, SCHEDULES};
use euc_gameplay::{BotsPlugin, CombatPlugin};
use euc_gameplay_net::harness::{game_world, plugin};
use euc_gameplay_net::{NetAnimPlugin, NetAnimSide, NetSide};
use euc_gameplay_weapons::WeaponsPlugin;

fn assert_clean(world: &World, what: &str) {
    for label in SCHEDULES {
        let report = world.schedule_report(label);
        assert!(
            report.ambiguities.is_empty() && report.cycles.is_empty(),
            "{what}, {label:?}: {:?}",
            world.check_schedule(label)
        );
    }
}

fn combat(world: &mut World) {
    CombatPlugin.install(world);
    WeaponsPlugin.install(world);
    BotsPlugin.install(world);
}

#[test]
fn engine_worlds_have_no_ambiguity() {
    let (offline, _) = game_world(None);
    assert_clean(&offline, "offline gameplay");

    // Every offline plugin, animation first or last.
    for anim_first in [true, false] {
        let (mut world, _) = game_world(None);
        if anim_first {
            AnimationPlugin::default().install(&mut world);
        }
        combat(&mut world);
        if !anim_first {
            AnimationPlugin::default().install(&mut world);
        }
        assert_clean(
            &world,
            &format!("offline with everything, anim first {anim_first}"),
        );
    }

    // Both sides of networked gameplay, with networked animation, combat and bots.
    for (side, anim) in [
        (NetSide::Server, NetAnimSide::Server),
        (NetSide::Client, NetAnimSide::Client),
    ] {
        for combat_first in [true, false] {
            let (mut world, _) = game_world(None);
            if combat_first {
                combat(&mut world);
            }
            plugin(side).install(&mut world);
            AnimationPlugin::default().install(&mut world);
            NetAnimPlugin { side: anim }.install(&mut world);
            if !combat_first {
                combat(&mut world);
            }
            assert_clean(
                &world,
                &format!("{side:?} with everything, combat first {combat_first}"),
            );
        }
    }
}
