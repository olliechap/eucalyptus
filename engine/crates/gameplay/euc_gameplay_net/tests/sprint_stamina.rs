//! GAME-51 (review B-S3): prediction does not step `SprintStamina`, so a pawn that carries it
//! warns once when it becomes predicted, on the server and on its owner's client, and an
//! unowned server pawn (stepped by `gameplay.movement`, which honours the meter) does not.

mod common;

use common::*;
use euc_ecs::{Entity, World};
use euc_gameplay::{SprintStamina, StaminaParams};
use euc_gameplay_net::SprintStaminaUnpredicted;
use euc_replication::Owner;

fn stamina(world: &mut World, _: &euc_replication::ReplicationRegistry, pawns: &[Entity]) {
    for &p in pawns {
        world
            .insert(p, SprintStamina::full(StaminaParams::default()))
            .unwrap();
    }
}

fn warned(world: &World, e: Entity) -> bool {
    world.get::<SprintStaminaUnpredicted>(e).is_some()
}

#[test]
fn a_predicted_pawn_with_sprint_stamina_warns_once_on_each_side() {
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            server: stamina,
            ..Setup::pawn()
        },
    );
    let pawn = scene.pawns[0];
    scene.frames(5);
    assert!(
        !warned(&scene.server_world.lock().unwrap(), pawn),
        "an unowned bot is limited by its meter: no warning"
    );
    scene.connect_and_own();
    scene.frames(2);
    assert!(
        warned(&scene.server_world.lock().unwrap(), pawn),
        "the server's owned pawn did not warn"
    );
    let own = scene.own_pawn(0).unwrap();
    {
        let mut w = scene.clients[0].world.lock().unwrap();
        assert!(!warned(&w, own), "a client pawn without the meter warned");
        w.insert(own, SprintStamina::full(StaminaParams::default()))
            .unwrap();
    }
    scene.frames(2);
    assert!(
        warned(&scene.clients[0].world.lock().unwrap(), own),
        "the client's predicted pawn did not warn"
    );
    // Back to a bot and owned again: the marker stays, so the pawn warns once in its life.
    scene
        .server_world
        .lock()
        .unwrap()
        .remove::<Owner>(pawn)
        .unwrap();
    scene.frames(3);
    let w = scene.server_world.lock().unwrap();
    assert!(warned(&w, pawn), "the marker went with the owner");
}
