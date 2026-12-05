//! GAME-53: prediction steps sprint stamina. A pawn that carries `SprintStamina` has its meter
//! in its predicted mirrors (`NetSprint`, its params in `NetSprintParams`), gated in the pawn
//! step on the server and on its owner's client as `gameplay.movement` gates it offline; a bot's
//! meter carries on when a player takes the pawn over, and back again. A game sets a pawn's
//! meter on the server with `SetSprintMeter` (GAME-55), predicted or not.

mod common;

use common::*;
use euc_ecs::{Entity, World};
use euc_gameplay::{
    CharacterMovement, ControllerInput, MoveIntent, MovementMode, PlayerController, SetSprintMeter,
    SprintStamina, Stamina, StaminaParams,
};
use euc_gameplay_net::{NetMode, NetSprint, NetSprintParams};
use euc_math::Vec2;
use euc_replication::Owner;

/// Empties in half a second of sprint, waits a quarter second, refills at 1 a second and is
/// usable again at half.
const DRAINING: StaminaParams = StaminaParams {
    max: 1.0,
    drain: 2.0,
    regen: 1.0,
    regen_delay_s: 0.25,
    recover_fraction: 0.5,
};

/// Never refills: a meter only moves while it is used, so a hand-over shows where it went.
const NO_REGEN: StaminaParams = StaminaParams {
    max: 1.0,
    drain: 0.5,
    regen: 0.0,
    regen_delay_s: 0.0,
    recover_fraction: 0.5,
};

fn draining(world: &mut World, _: &euc_replication::ReplicationRegistry, pawns: &[Entity]) {
    for &p in pawns {
        world.insert(p, SprintStamina::full(DRAINING)).unwrap();
    }
}

fn no_regen(world: &mut World, _: &euc_replication::ReplicationRegistry, pawns: &[Entity]) {
    for &p in pawns {
        world.insert(p, SprintStamina::full(NO_REGEN)).unwrap();
    }
}

/// Sprints forward for 90 ticks, then stands for the rest.
fn sprint_then_rest(t: u64) -> &'static [&'static str] {
    match t {
        0..90 => &["move_forward", "sprint"],
        _ => &[],
    }
}

fn meter(world: &World, e: Entity) -> Stamina {
    world.get::<SprintStamina>(e).unwrap().meter
}

/// Sets the bot controlling `pawn` sprinting forward, or idle.
fn bot_sprints(world: &mut World, pawn: Entity, sprint: bool) {
    let controller = world
        .query::<(Entity, &PlayerController)>()
        .iter(world)
        .find(|(_, pc)| pc.pawn == Some(pawn))
        .map(|(c, _)| c)
        .unwrap();
    let yaw = world
        .get::<CharacterMovement>(pawn)
        .map_or(0.0, |m| m.facing_yaw);
    let intent = if sprint {
        MoveIntent {
            move_axis: Vec2::new(0.0, 1.0),
            look_yaw: yaw,
            sprint: true,
            ..MoveIntent::default()
        }
    } else {
        MoveIntent::default()
    };
    world.insert(controller, ControllerInput(intent)).unwrap();
}

/// Steps until the server's pawn stands on the ground, so a bot's sprint is one the gate grants.
fn settle(scene: &mut Scene, pawn: Entity) {
    for _ in 0..240 {
        let walking = scene
            .server_world
            .lock()
            .unwrap()
            .get::<CharacterMovement>(pawn)
            .is_some_and(|m| m.grounded && m.mode == MovementMode::Walking);
        if walking {
            return;
        }
        scene.frame();
    }
    panic!("the pawn never landed");
}

/// A meter's value and exhausted flag: what a hand-over carries. The time since its last use
/// keeps counting at rest, so two reads a few ticks apart differ there.
fn level(m: Option<&NetSprint>) -> Option<(f32, bool)> {
    m.map(|m| (m.value, m.exhausted))
}

/// Restarts client 0's script a few ticks ahead of its newest predicted tick.
fn restart_script(scene: &Scene) {
    let now = scene.clients[0].netcode.newest_tick().unwrap();
    *scene.clients[0].start.lock().unwrap() = Some(now + 5);
}

#[test]
fn an_owned_pawn_drains_and_recovers_the_same_on_both_sides() {
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            script: sprint_then_rest,
            server: draining,
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    let start = script_start(&scene);
    scene.frames(300);
    assert_eq!(scene.rollbacks(0), 0, "a clean link mispredicts nothing");
    let shared: Vec<_> = scene
        .shared_sprint(0)
        .into_iter()
        .filter(|(tick, _, _)| *tick >= start)
        .collect();
    assert!(shared.len() >= 250, "{} shared ticks", shared.len());
    for (tick, c, s) in &shared {
        assert!(c.is_some(), "tick {tick}: the client has no meter");
        assert_eq!(c, s, "tick {tick}: the meters differ");
    }
    // The server's meter and mode each tick: it sprinted, emptied, walked while exhausted and
    // refilled.
    let pawns = scene.server_record.lock().unwrap();
    let sprint = scene.server_sprint.lock().unwrap();
    let rows: Vec<(NetMode, NetSprint)> = sprint
        .range(start..)
        .filter_map(|(tick, rows)| Some((pawns.get(tick)?.first()?.0.mode, (*rows.first()?)?)))
        .collect();
    assert!(
        rows.iter().any(|(mode, _)| *mode == NetMode::Sprinting),
        "the pawn never sprinted"
    );
    assert!(
        rows.iter().any(|(_, m)| m.exhausted),
        "the meter never emptied"
    );
    // The tick that empties the meter is the last one it grants; a tick that starts exhausted
    // walks.
    let mut walked = 0;
    for pair in rows.windows(2) {
        let ((_, before), (mode, after)) = (pair[0], pair[1]);
        if before.exhausted {
            assert_ne!(
                mode,
                NetMode::Sprinting,
                "sprinted while exhausted: {after:?}"
            );
            walked += 1;
        }
    }
    assert!(walked > 0, "no tick started exhausted");
    let (_, last) = rows.last().unwrap();
    assert_eq!(
        (last.value, last.exhausted),
        (DRAINING.max, false),
        "the meter refilled at rest"
    );
    drop((pawns, sprint));
    // The pawn's own `SprintStamina` follows on both sides, and the owner holds the params.
    let server = meter(&scene.server_world.lock().unwrap(), scene.pawns[0]);
    let own = scene.own_pawn(0).unwrap();
    let w = scene.clients[0].world.lock().unwrap();
    let client = meter(&w, own);
    assert_eq!(
        (client.value(), client.exhausted()),
        (server.value(), server.exhausted())
    );
    assert_eq!(
        w.get::<NetSprintParams>(own),
        Some(&NetSprintParams::capture(&DRAINING))
    );
}

#[test]
fn a_correction_restores_the_meter() {
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            script: sprint_then_rest,
            server: draining,
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    scene.frames(15);
    assert_eq!(scene.rollbacks(0), 0);
    // Mid-sprint, the client's meter is knocked off the server's.
    let own = scene.own_pawn(0).unwrap();
    {
        let mut w = scene.clients[0].world.lock().unwrap();
        let mut m = *w.get::<NetSprint>(own).unwrap();
        m.value = 0.05;
        w.insert(own, m).unwrap();
    }
    scene.frames(120);
    assert!(scene.rollbacks(0) >= 1, "the wrong meter was not corrected");
    let shared = scene.shared_sprint(0);
    for (tick, c, s) in shared.iter().rev().take(60) {
        assert!(c.is_some(), "tick {tick}");
        assert_eq!(
            c, s,
            "tick {tick}: the correction did not restore the meter"
        );
    }
}

#[test]
fn the_meter_carries_on_across_every_hand_over() {
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            server: no_regen,
            ..Setup::pawn()
        },
    );
    let pawn = scene.pawns[0];
    // A bot: `gameplay.movement` steps the meter, and nothing of it goes on the wire.
    settle(&mut scene, pawn);
    bot_sprints(&mut scene.server_world.lock().unwrap(), pawn, true);
    scene.frames(20);
    bot_sprints(&mut scene.server_world.lock().unwrap(), pawn, false);
    scene.frames(2);
    let bot = {
        let w = scene.server_world.lock().unwrap();
        assert!(w.get::<NetSprint>(pawn).is_none(), "a bot's meter was sent");
        meter(&w, pawn)
    };
    assert!(
        bot.value() < 0.9 && bot.value() > 0.0,
        "the bot did not sprint: {bot:?}"
    );

    // A player takes it: the bot's meter carries on, on both sides.
    scene.connect_and_own();
    let own = scene.own_pawn(0).unwrap();
    {
        let w = scene.server_world.lock().unwrap();
        let carried = Some((bot.value(), bot.exhausted()));
        assert_eq!(level(w.get::<NetSprint>(pawn)), carried);
        let c = scene.clients[0].world.lock().unwrap();
        assert_eq!(level(c.get::<NetSprint>(own)), carried);
    }
    // The script sprints for its first 20 ticks.
    scene.frames(60);
    let player = meter(&scene.server_world.lock().unwrap(), pawn);
    assert!(
        player.value() < bot.value() - 0.1,
        "the player's sprint did not move the meter: {bot:?} to {player:?}"
    );
    assert_eq!(
        meter(&scene.clients[0].world.lock().unwrap(), own).value(),
        player.value(),
        "the owner predicted another meter"
    );

    // Back to a bot: the mirror goes, and `gameplay.movement` steps on from prediction's meter.
    let conn = {
        let mut w = scene.server_world.lock().unwrap();
        let conn = *w.get::<Owner>(pawn).unwrap();
        w.remove::<Owner>(pawn).unwrap();
        conn
    };
    scene.frames(2);
    {
        let w = scene.server_world.lock().unwrap();
        assert!(w.get::<NetSprint>(pawn).is_none(), "a stale meter stayed");
        assert_eq!(meter(&w, pawn).value(), player.value());
    }
    settle(&mut scene, pawn);
    bot_sprints(&mut scene.server_world.lock().unwrap(), pawn, true);
    scene.frames(10);

    bot_sprints(&mut scene.server_world.lock().unwrap(), pawn, false);
    scene.frames(2);
    let bot_again = meter(&scene.server_world.lock().unwrap(), pawn);
    assert!(
        bot_again.value() < player.value() - 0.05,
        "the bot did not carry on from prediction's meter: {player:?} to {bot_again:?}"
    );

    // A player again: the meter is captured afresh, not the one prediction left before.
    scene
        .server_world
        .lock()
        .unwrap()
        .insert(pawn, conn)
        .unwrap();
    scene.frames(2);
    assert_eq!(
        level(scene.server_world.lock().unwrap().get::<NetSprint>(pawn)),
        Some((bot_again.value(), bot_again.exhausted())),
        "the second hand-over kept a stale meter"
    );
    for _ in 0..200 {
        if scene.own_pawn(0).is_some() {
            break;
        }
        scene.frame();
    }
    let own = scene
        .own_pawn(0)
        .expect("the client predicts its pawn again");
    scene.frames(60);
    restart_script(&scene);
    let from = scene.clients[0].netcode.newest_tick().unwrap();
    scene.frames(60);
    let again = meter(&scene.server_world.lock().unwrap(), pawn);
    assert!(
        again.value() < bot_again.value() - 0.1,
        "the second player's sprint did not move the meter: {bot_again:?} to {again:?}"
    );
    assert_eq!(
        meter(&scene.clients[0].world.lock().unwrap(), own).value(),
        again.value()
    );
    let shared: Vec<_> = scene
        .shared_sprint(0)
        .into_iter()
        .filter(|(tick, _, _)| *tick > from)
        .collect();
    assert!(shared.len() >= 40, "{} shared ticks", shared.len());
    for (tick, c, s) in shared {
        assert!(c.is_some(), "tick {tick}");
        assert_eq!(c, s, "tick {tick}");
    }
}

#[test]
fn a_pawn_without_sprint_stamina_carries_no_meter() {
    let mut scene = Scene::new(1, CLEAN, false);
    scene.connect_and_own();
    scene.frames(60);
    for (tick, c, s) in scene.shared_sprint(0) {
        assert_eq!((c, s), (None, None), "tick {tick}");
    }
    let w = scene.server_world.lock().unwrap();
    let pawn = scene.pawns[0];
    assert!(w.get::<NetSprint>(pawn).is_none());
    assert!(w.get::<NetSprintParams>(pawn).is_none());
    assert!(w.get::<SprintStamina>(pawn).is_none());
    drop(w);
    let own = scene.own_pawn(0).unwrap();
    let w = scene.clients[0].world.lock().unwrap();
    assert!(w.get::<NetSprint>(own).is_none());
    assert!(w.get::<SprintStamina>(own).is_none());
}

/// A client does nothing with a refill request: one inserted on the owner's pawn is removed
/// unread on the next frame, and the owner's meter stays the server's.
#[test]
fn a_client_refill_request_is_dropped_unread() {
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            script: sprint_then_rest,
            server: no_regen,
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    scene.frames(150);
    let own = scene.own_pawn(0).unwrap();
    let low = meter(&scene.clients[0].world.lock().unwrap(), own);
    assert!(low.value() < 0.5, "the sprint drained the meter: {low:?}");
    scene.clients[0]
        .world
        .lock()
        .unwrap()
        .insert(own, SetSprintMeter(Stamina::full(&NO_REGEN)))
        .unwrap();
    scene.frame();
    let w = scene.clients[0].world.lock().unwrap();
    assert!(w.get::<SetSprintMeter>(own).is_none(), "the request stayed");
    assert_eq!(
        meter(&w, own).value(),
        low.value(),
        "the client set its own meter"
    );
    drop(w);
    assert_eq!(scene.rollbacks(0), 0);
}

#[test]
fn a_server_refill_reaches_the_owner_as_one_correction() {
    // The script sprints for 90 ticks and rests; the meter never refills on its own.
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            script: sprint_then_rest,
            server: no_regen,
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    scene.frames(150);
    let pawn = scene.pawns[0];
    let own = scene.own_pawn(0).unwrap();
    let low = meter(&scene.server_world.lock().unwrap(), pawn);
    assert!(low.value() < 0.5, "the sprint drained the meter: {low:?}");
    assert_eq!(scene.rollbacks(0), 0, "a clean link mispredicts nothing");
    // A pickup on the server fills the owned pawn's meter.
    let full = Stamina::full(&NO_REGEN);
    let from = server_tick(&scene);
    scene
        .server_world
        .lock()
        .unwrap()
        .insert(pawn, SetSprintMeter(full))
        .unwrap();
    // One round trip at 30 ms each way is under 4 ticks at 60 Hz; the snapshot carrying the
    // refill leaves on the server's next tick.
    let round_trip = (2.0 * f64::from(CLEAN.latency_ms) * f64::from(HZ) / 1000.0).ceil() as u64;
    let mut frames = 0;
    while meter(&scene.clients[0].world.lock().unwrap(), own).value() != full.value() {
        assert!(
            frames <= round_trip + 1,
            "the refill did not reach the owner within a round trip"
        );
        scene.frame();
        frames += 1;
    }
    {
        let w = scene.server_world.lock().unwrap();
        assert!(w.get::<SetSprintMeter>(pawn).is_none(), "read once");
        assert_eq!(meter(&w, pawn).value(), full.value());
    }
    scene.frames(60);
    // The owner cannot predict a refill, so reaching the full meter took exactly one.
    assert_eq!(scene.rollbacks(0), 1, "corrections for one refill");
    // The tick the server refilled at. The correction loads the server's state at a snapshot's
    // tick and re-simulates the ticks after it, so every tick after the refill agrees.
    let refilled = scene
        .server_sprint
        .lock()
        .unwrap()
        .range(from..)
        .find(|(_, rows)| rows.first().copied().flatten().map(|m| m.value) == Some(full.value()))
        .map(|(tick, _)| *tick)
        .expect("the server refilled");
    let shared: Vec<_> = scene
        .shared_sprint(0)
        .into_iter()
        .filter(|(tick, _, _)| *tick > refilled)
        .collect();
    assert!(shared.len() >= 50, "{} shared ticks", shared.len());
    for (tick, c, s) in shared {
        assert!(c.is_some(), "tick {tick}");
        assert_eq!(c, s, "tick {tick}: the meters differ after the refill");
    }
}

#[test]
fn a_bots_refill_sets_its_meter() {
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            server: no_regen,
            ..Setup::pawn()
        },
    );
    let pawn = scene.pawns[0];
    settle(&mut scene, pawn);
    bot_sprints(&mut scene.server_world.lock().unwrap(), pawn, true);
    scene.frames(20);
    bot_sprints(&mut scene.server_world.lock().unwrap(), pawn, false);
    scene.frames(2);
    let low = meter(&scene.server_world.lock().unwrap(), pawn);
    assert!(low.value() < 0.95, "the bot did not sprint: {low:?}");
    let full = Stamina::full(&NO_REGEN);
    scene
        .server_world
        .lock()
        .unwrap()
        .insert(pawn, SetSprintMeter(full))
        .unwrap();
    scene.frames(2);
    let w = scene.server_world.lock().unwrap();
    assert!(w.get::<SetSprintMeter>(pawn).is_none(), "read once");
    assert!(w.get::<NetSprint>(pawn).is_none(), "a bot's meter was sent");
    assert_eq!(meter(&w, pawn).value(), full.value());
}
