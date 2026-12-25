//! PHYS-37 on a networked session: a client predicts how its pawn meets the others by the same choice as the server
//! runs, and a change of that choice reaches it.

mod common;

use common::*;
use euc_gameplay::MovementParams;

/// A 100 ms round trip, no loss.
const LINK: Link = Link {
    latency_ms: 50.0,
    loss: 0.0,
};

/// Two pawns on one line, facing each other, 8 m apart.
fn head_on(i: usize) -> (euc_math::WorldPos, f32) {
    let wp = |x, z| euc_math::WorldPos(euc_math::DVec3::new(x, 0.0, z));
    let east = euc_gameplay::harness::FACE_PLUS_X;
    match i {
        0 => (wp(-14.0, 10.0), east),
        _ => (wp(-6.0, 10.0), east + std::f32::consts::PI),
    }
}

/// Both walk forward for 3 s, then stand.
fn walk(_: usize, t: u64) -> &'static [&'static str] {
    if t < 180 {
        &["move_forward"]
    } else {
        &[]
    }
}

/// Another choice for the first `pawns` of the two, on the server.
fn set_contact(scene: &Scene, contact: u32, pawns: usize) {
    let mut w = scene.server_world.lock().unwrap();
    for &pawn in &scene.pawns[..pawns] {
        let mut params = w.get::<MovementParams>(pawn).unwrap().clone();
        params.contact_other = contact;
        params.contact_same = contact;
        w.insert(pawn, params).unwrap();
    }
}

struct Run {
    /// Each client's furthest pose from the server's at the same tick, over the ticks looked at, metres.
    worst: [f64; 2],
    /// Where the server's pawns end along the line.
    ends: [f64; 2],
}

fn run(contact: u32, change: Option<(u64, u32)>, from: u64) -> Run {
    run_at(
        head_on,
        contact,
        change.map(|(at, contact)| (at, contact, 2)),
        from,
    )
}

/// Two pawns start at `place` and walk; `contact` holds from the start, and from script tick `change.0` on
/// `change.1` does for the first `change.2` of them. Poses are compared from script tick `from` on.
fn run_at(
    place: fn(usize) -> (euc_math::WorldPos, f32),
    contact: u32,
    change: Option<(u64, u32, usize)>,
    from: u64,
) -> Run {
    let setup = Setup {
        place: Some(place),
        script_for: Some(walk),
        ..Setup::pawn()
    };
    let mut scene = Scene::with(2, LINK, false, setup);
    set_contact(&scene, contact, 2);
    scene.connect_and_own();
    let start = script_start(&scene);
    if let Some((at, contact, pawns)) = change {
        until_server_before(&mut scene, start + at);
        set_contact(&scene, contact, pawns);
    }
    scene.frames(270);
    // The capsules others meet have the choice too, not only the pawns' own params.
    let w = scene.server_world.lock().unwrap();
    for (i, &pawn) in scene.pawns.iter().enumerate() {
        let now = match change {
            Some((_, now, pawns)) if i < pawns => now,
            _ => contact,
        };
        let capsule = w.get::<euc_physics::Collider>(pawn).unwrap();
        assert_eq!(capsule.contacts.other as u32, now, "pawn {i}");
    }
    drop(w);
    let mut out = Run {
        worst: [0.0; 2],
        ends: [0.0; 2],
    };
    for i in 0..2 {
        let shared = scene.shared_ticks(i);
        let mut compared = 0;
        for (tick, (client, ..), (server, ..)) in shared {
            if tick >= start + from {
                let off = client.feet().relative_to(server.feet()).length();
                out.worst[i] = out.worst[i].max(f64::from(off));
                compared += 1;
            }
            out.ends[i] = server.feet().0.x;
        }
        assert!(compared > 60, "{compared} ticks compared");
    }
    println!("{contact} {change:?}: {:?}, ends {:?}", out.worst, out.ends);
    out
}

fn within(worst: [f64; 2], most: f64) -> bool {
    worst.iter().all(|w| *w < most)
}

#[test]
fn a_client_predicts_soft_and_pass_through_pawns_as_the_server_steps_them() {
    // Walked through: neither pawn's path knows of the other, so there is nothing to correct.
    let through = run(2, None, 0);
    assert!(within(through.worst, 0.01), "{:?}", through.worst);
    assert!(through.ends[0] > -5.0 && through.ends[1] < -15.0);
    // Pushed: the client runs the other pawn on from its newest state without the push the server gives it, so while
    // they are inside each other its own push can be a tick or two out, as with solid pawns. Then they agree.
    let soft = run(1, None, 0);
    assert!(within(soft.worst, 0.06), "{:?}", soft.worst);
    assert!(soft.ends[0] > -5.0 && soft.ends[1] < -15.0);
    let after = run(1, None, 90);
    assert!(within(after.worst, 0.01), "{:?}", after.worst);
}

/// Solid pawns that have walked into each other are let through at script tick 120: the owner has already predicted
/// some ticks past it with the old choice, rolls back over the change, and is where the server is.
#[test]
fn a_change_of_contacts_crosses_a_rollback() {
    let solid = run(0, None, 0);
    assert!(solid.ends[0] < solid.ends[1], "{:?}", solid.ends);
    // Soft pawns take a few ticks to part first.
    for (contact, from) in [(1, 150), (2, 121)] {
        let changed = run(0, Some((120, contact)), from);
        assert!(changed.ends[0] > changed.ends[1], "{:?}", changed.ends);
        assert!(within(changed.worst, 0.01), "{:?}", changed.worst);
    }
}

/// Soft pawns made solid at script tick 20, before they meet, are solid to each other on the server too.
#[test]
fn pawns_made_solid_before_they_meet_stop_at_each_other() {
    let changed = run(1, Some((20, 0)), 0);
    assert!(changed.ends[0] < changed.ends[1], "{:?}", changed.ends);
    assert!(within(changed.worst, 0.08), "{:?}", changed.worst);
}

/// One pawn made soft is soft to the other, whose own choice is still solid, and the other to it.
#[test]
fn one_pawns_change_holds_for_both() {
    let changed = run_at(head_on, 0, Some((20, 1, 1)), 0);
    assert!(
        changed.ends[0] > -5.0 && changed.ends[1] < -15.0,
        "{:?}",
        changed.ends
    );
    assert!(within(changed.worst, 0.06), "{:?}", changed.worst);
}

/// On lines 0.25 m apart a client runs the other pawn on through its own, as the server does: stopped there instead,
/// it would push the client's pawn from the wrong place, by 2.5 cm.
#[test]
fn a_led_proxy_does_not_stop_at_a_pawn_it_is_soft_to() {
    fn beside(i: usize) -> (euc_math::WorldPos, f32) {
        let (mut at, yaw) = head_on(i);
        at.0.z += 0.25 * i as f64;
        (at, yaw)
    }
    let soft = run_at(beside, 1, None, 0);
    assert!(within(soft.worst, 0.015), "{:?}", soft.worst);
}

/// A pawn made wider on the server is wider to the others there.
#[test]
fn a_change_of_size_reaches_the_servers_capsule() {
    let mut scene = Scene::with(2, LINK, false, Setup::pawn());
    scene.connect_and_own();
    scene.frames(10);
    let pawn = scene.pawns[0];
    let wider = {
        let mut w = scene.server_world.lock().unwrap();
        let mut params = w.get::<MovementParams>(pawn).unwrap().clone();
        params.radius = 0.4;
        w.insert(pawn, params.clone()).unwrap();
        params
    };
    scene.frames(5);
    let w = scene.server_world.lock().unwrap();
    let crouched = w
        .get::<euc_gameplay::CharacterMovement>(pawn)
        .unwrap()
        .crouched;
    let capsule = w.get::<euc_physics::Collider>(pawn).unwrap();
    assert_eq!(*capsule, euc_gameplay::pawn_capsule(&wider, crouched));
}
