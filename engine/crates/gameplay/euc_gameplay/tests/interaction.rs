//! Interaction and pickups (GAME-10).

use euc_ecs::{Entity, World, WorldDesc};
use euc_gameplay::harness::wp;
use euc_gameplay::*;
use euc_math::{Quat, Rng, StreamId};
use euc_physics::WorldTransform;
use euc_reflect::LocKey;

fn world() -> World {
    let mut world = World::new(WorldDesc::default());
    CombatPlugin.install(&mut world);
    world
}

fn at(w: &mut World, e: Entity, x: f64, y: f64, z: f64) {
    w.insert(
        e,
        WorldTransform {
            position: wp(x, y, z),
            rotation: Quat::IDENTITY,
        },
    )
    .unwrap();
}

/// A pawn at the origin looking down -Z.
fn user(w: &mut World) -> Entity {
    let e = w.spawn();
    at(w, e, 0.0, 0.0, 0.0);
    w.insert(e, Interactor::default()).unwrap();
    w.insert(e, PawnInput::default()).unwrap();
    e
}

fn press_use(w: &mut World, e: Entity, down: bool) {
    w.get_mut::<PawnInput>(e).unwrap().0.actions.use_ = down;
}

fn thing(w: &mut World, z: f64, action: InteractAction, hold_secs: f32) -> Entity {
    let e = w.spawn();
    at(w, e, 0.0, 1.6, z);
    w.insert(
        e,
        Interactable {
            prompt: LocKey::from_id("prompt.use"),
            hold_secs,
            range_m: 2.0,
            required_tags: Vec::new(),
            action,
            enabled: true,
        },
    )
    .unwrap();
    e
}

#[test]
fn use_request_reaches_interactable() {
    let mut w = world();
    let pawn = user(&mut w);
    let near = thing(&mut w, -1.5, InteractAction::Toggle { on: false }, 0.0);
    let _far = thing(&mut w, -5.0, InteractAction::Toggle { on: false }, 0.0);
    let _behind = thing(&mut w, 1.0, InteractAction::Toggle { on: false }, 0.0);
    w.run_fixed_ticks(1);
    assert_eq!(w.get::<Interactor>(pawn).unwrap().focus, Some(near));
    press_use(&mut w, pawn, true);
    w.run_fixed_ticks(1);
    let events = w.read_events::<Interacted>();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].target, near);
    assert_eq!(events[0].outcome, InteractOutcome::Toggled { on: true });
    // Holding is not pressing again.
    w.run_fixed_ticks(3);
    assert_eq!(
        w.get::<Interactable>(near).unwrap().action,
        InteractAction::Toggle { on: true }
    );
    press_use(&mut w, pawn, false);
    w.run_fixed_ticks(1);
    press_use(&mut w, pawn, true);
    w.run_fixed_ticks(1);
    assert_eq!(
        w.get::<Interactable>(near).unwrap().action,
        InteractAction::Toggle { on: false }
    );
}

#[test]
fn hold_interactables_need_the_hold() {
    let mut w = world();
    let pawn = user(&mut w);
    let door = thing(&mut w, -1.0, InteractAction::Use, 0.5);
    press_use(&mut w, pawn, true);
    w.run_fixed_ticks(29);
    assert!(w.read_events::<Interacted>().is_empty());
    w.run_fixed_ticks(1);
    let events = w.read_events::<Interacted>();
    assert_eq!(events.len(), 1);
    assert_eq!(
        (events[0].target, &events[0].outcome),
        (door, &InteractOutcome::Used)
    );
}

#[test]
fn out_of_reach_and_missing_tags_are_refused() {
    let mut w = world();
    let table = TagTable {
        tags: vec!["Key.Red".into()],
        redirects: Vec::new(),
    };
    w.insert_resource(TagRegistry::from_table(&table).unwrap());
    let pawn = user(&mut w);
    let far = thing(&mut w, -10.0, InteractAction::Use, 0.0);
    request_use(&mut w, pawn, far);
    w.run_fixed_ticks(1);
    assert_eq!(
        w.read_events::<Interacted>()[0].outcome,
        InteractOutcome::Refused
    );
    let locked = thing(&mut w, -1.0, InteractAction::Use, 0.0);
    w.get_mut::<Interactable>(locked).unwrap().required_tags = vec!["Key.Red".into()];
    request_use(&mut w, pawn, locked);
    w.run_fixed_ticks(1);
    assert_eq!(
        w.read_events::<Interacted>()[0].outcome,
        InteractOutcome::Refused
    );
    let registry = w.resource::<TagRegistry>().unwrap().clone();
    let mut tags = TagSet::new();
    tags.insert(registry.get("Key.Red").unwrap(), &registry);
    w.insert(pawn, tags).unwrap();
    request_use(&mut w, pawn, locked);
    w.run_fixed_ticks(1);
    assert_eq!(
        w.read_events::<Interacted>()[0].outcome,
        InteractOutcome::Used
    );
}

/// Property: however many pickups and however full the pawn, every item ends up either carried
/// or still on a pickup.
#[test]
fn pickup_conserves_items() {
    let mut rng = Rng::stream(0x5eed, StreamId(7));
    for case in 0..64 {
        let mut w = world();
        let pawn = user(&mut w);
        let mut carried = Carried::default();
        let ammo_limit = rng.range_u32(0..60);
        carried.limits.insert("ammo".into(), ammo_limit);
        let start_ammo = rng.range_u32(0..ammo_limit + 1);
        carried.add("ammo", start_ammo);
        w.insert(pawn, carried).unwrap();
        let mut total_ammo = start_ammo;
        let mut total_health = 0;
        let mut pickups = Vec::new();
        for _ in 0..rng.range_u32(1..6) {
            let ammo = rng.range_u32(0..40);
            let health = rng.range_u32(0..3);
            total_ammo += ammo;
            total_health += health;
            let p = thing(
                &mut w,
                -1.0,
                InteractAction::Pickup {
                    items: vec![("ammo".into(), ammo), ("health_pack".into(), health)],
                },
                0.0,
            );
            pickups.push(p);
        }
        for &p in &pickups {
            request_use(&mut w, pawn, p);
        }
        w.run_fixed_ticks(1);
        let mut on_pickups = (0, 0);
        for &p in &pickups {
            if let Some(Interactable {
                action: InteractAction::Pickup { items },
                ..
            }) = w.get::<Interactable>(p)
            {
                for (item, n) in items {
                    match item.as_str() {
                        "ammo" => on_pickups.0 += n,
                        _ => on_pickups.1 += n,
                    }
                }
            }
        }
        let c = w.get::<Carried>(pawn).unwrap();
        assert!(c.count("ammo") <= ammo_limit, "case {case}");
        assert_eq!(c.count("ammo") + on_pickups.0, total_ammo, "case {case}");
        assert_eq!(
            c.count("health_pack") + on_pickups.1,
            total_health,
            "case {case}"
        );
    }
}

#[test]
fn bots_use_through_their_input() {
    // A bot presses use through PawnCommand like any controller; nothing else is needed.
    let mut w = world();
    let pawn = user(&mut w);
    let switch = thing(&mut w, -1.0, InteractAction::Toggle { on: false }, 0.0);
    let intent = PawnCommand {
        actions: PawnActions {
            use_: true,
            ..PawnActions::default()
        },
        ..PawnCommand::default()
    }
    .to_intent(&MoveIntent::default());
    w.insert(pawn, PawnInput(intent)).unwrap();
    w.run_fixed_ticks(1);
    assert_eq!(
        w.get::<Interactable>(switch).unwrap().action,
        InteractAction::Toggle { on: true }
    );
}

/// GAME-27: focus starts at the pawn's eye, so a crouched pawn focuses what is under its
/// crosshair at its crouched eye, not what a standing eye would look at.
#[test]
fn a_crouched_pawn_focuses_what_its_crosshair_is_on() {
    let mut w = world();
    let pawn = user(&mut w);
    let drop = AimRig::default().crouch_drop;
    // Straight ahead of a standing eye, and straight ahead of a crouched one.
    let standing = thing(&mut w, -1.5, InteractAction::Use, 0.0);
    let crouched = thing(&mut w, -1.5, InteractAction::Use, 0.0);
    at(&mut w, crouched, 0.0, 1.6 - f64::from(drop), -1.5);
    w.run_fixed_ticks(1);
    assert_eq!(w.get::<Interactor>(pawn).unwrap().focus, Some(standing));
    w.insert(
        pawn,
        CharacterMovement {
            crouched: true,
            ..CharacterMovement::new(&MovementParams::default(), 0.0)
        },
    )
    .unwrap();
    w.run_fixed_ticks(1);
    assert_eq!(w.get::<Interactor>(pawn).unwrap().focus, Some(crouched));
}
