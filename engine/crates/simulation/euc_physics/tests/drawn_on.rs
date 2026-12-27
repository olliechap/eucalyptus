//! GAME-73: an entity drawn on another ([`DrawnOn`]) is where that one is drawn, whatever moves it.

use std::f32::consts::{FRAC_PI_2, PI};

use euc_ecs::{ChildOf, Entity, World, WorldDesc};
use euc_math::{DVec3, Quat, Transform, Vec3, WorldPos};
use euc_physics::*;

fn at(x: f64, y: f64, z: f64) -> WorldTransform {
    WorldTransform::at(WorldPos(DVec3::new(x, y, z)))
}

fn turned(by: f32) -> Quat {
    Quat::from_axis_angle(Vec3::UP, by)
}

fn seat() -> Transform {
    Transform {
        translation: Vec3::new(1.0, 0.5, 0.0),
        rotation: turned(FRAC_PI_2),
        ..Transform::IDENTITY
    }
}

/// A carrier at x = 10, and a rider that the simulation has somewhere else.
fn pair() -> (World, Entity, Entity) {
    let mut world = World::new(WorldDesc::default());
    register_tick_interpolation(&mut world);
    let (carrier, rider) = (world.spawn(), world.spawn());
    world.insert(carrier, at(10.0, 0.0, 0.0)).unwrap();
    world.insert(rider, at(-3.0, 0.0, 0.0)).unwrap();
    (world, carrier, rider)
}

#[track_caller]
fn assert_at(world: &World, entity: Entity, want: [f64; 3], yaw: f32) {
    let is = drawn_transform(world, entity).unwrap();
    let p = is.position.0;
    let off = [p.x - want[0], p.y - want[1], p.z - want[2]];
    assert!(off.iter().all(|d| d.abs() < 1e-5), "{is:?}, not {want:?}");
    let (a, b) = (is.rotation.rotate(Vec3::X), turned(yaw).rotate(Vec3::X));
    assert!((a - b).length() < 1e-5, "{is:?}, not turned {yaw}");
}

#[test]
fn it_is_drawn_in_the_others_drawn_frame() {
    let (mut world, carrier, rider) = pair();
    // Its own offset, as netcode writes for a pawn that stands still, does not count.
    let own = VisualOffset {
        translation: Vec3::new(0.0, 9.0, 0.0),
        ..VisualOffset::default()
    };
    world.insert(rider, own).unwrap();
    DrawnOn::attach(&mut world, rider, carrier, seat(), false);
    assert_at(&world, rider, [11.0, 0.5, 0.0], FRAC_PI_2);
    // A correction being smoothed, with a turn.
    let smoothed = VisualOffset {
        translation: Vec3::new(0.0, 0.0, 2.0),
        rotation: turned(PI),
    };
    world.insert(carrier, smoothed).unwrap();
    assert_at(&world, rider, [9.0, 0.5, 2.0], PI + FRAC_PI_2);
    // The simulation's place is untouched, and it is drawn there again once off.
    assert_eq!(
        world.get::<WorldTransform>(rider),
        Some(&at(-3.0, 0.0, 0.0))
    );
    DrawnOn::detach(&mut world, rider, false);
    assert_at(&world, rider, [-3.0, 9.0, 0.0], 0.0);
}

#[test]
fn between_two_ticks_it_goes_with_the_other() {
    let (mut world, carrier, rider) = pair();
    assert!(PreviousTransform::track(&mut world, carrier));
    assert!(PreviousTransform::track(&mut world, rider));
    DrawnOn::attach(&mut world, rider, carrier, seat(), false);
    record_previous(&mut world);
    world.insert(carrier, at(14.0, 0.0, 0.0)).unwrap();
    // A tick behind, as a rider that is placed before its vehicle moves.
    world.insert(rider, at(11.0, 0.5, 0.0)).unwrap();
    for alpha in [0.0, 0.25, 0.5, 1.0] {
        publish_tick_alpha(&mut world, alpha, 1, 1);
        let x = 11.0 + 4.0 * f64::from(alpha);
        assert_at(&world, rider, [x, 0.5, 0.0], FRAC_PI_2);
    }
}

#[test]
fn what_hangs_from_it_goes_along_rigidly() {
    let (mut world, carrier, rider) = pair();
    let hand = world.spawn();
    world.insert(hand, at(-2.0, 1.0, 0.0)).unwrap();
    world.insert(hand, ChildOf(rider)).unwrap();
    DrawnOn::attach(&mut world, rider, carrier, seat(), false);
    // A metre before the rider and one up, turned with it: along -Z.
    assert_at(&world, hand, [11.0, 1.5, -1.0], FRAC_PI_2);
    // One with an offset of its own is drawn by that, as before.
    world.insert(hand, VisualOffset::default()).unwrap();
    assert_at(&world, hand, [-2.0, 1.0, 0.0], 0.0);
}

#[test]
fn without_the_other_or_in_a_circle_it_is_drawn_by_itself() {
    let (mut world, carrier, rider) = pair();
    DrawnOn::attach(&mut world, rider, carrier, seat(), false);
    // One on another on a third.
    let ship = world.spawn();
    world.insert(ship, at(0.0, 0.0, 50.0)).unwrap();
    DrawnOn::attach(&mut world, carrier, ship, seat(), false);
    assert_at(&world, rider, [1.0, 1.0, 49.0], PI);
    DrawnOn::attach(&mut world, ship, rider, seat(), false);
    assert_at(&world, rider, [-3.0, 0.0, 0.0], 0.0);
    assert_at(&world, carrier, [10.0, 0.0, 0.0], 0.0);
    assert_eq!(drawn_snaps(&world, rider), 0);
    DrawnOn::detach(&mut world, ship, false);
    world.despawn(carrier).unwrap();
    assert_at(&world, rider, [-3.0, 0.0, 0.0], 0.0);
    assert_eq!(drawn_snaps(&world, rider), 0);
}

/// Neither getting on nor off is one, unless it is asked for; the other's are the rider's too.
#[test]
fn it_shares_the_others_discontinuities() {
    for tracked in [false, true] {
        let (mut world, carrier, rider) = pair();
        PreviousTransform::track(&mut world, carrier);
        PreviousTransform::snap(&mut world, carrier);
        PreviousTransform::snap(&mut world, carrier);
        if tracked {
            PreviousTransform::track(&mut world, rider);
        }
        DrawnCuts::bump(&mut world, rider);
        let had = drawn_snaps(&world, rider);
        let counted = |world: &World| drawn_snaps(world, rider).wrapping_sub(had);
        DrawnOn::attach(&mut world, rider, carrier, seat(), false);
        assert_eq!(counted(&world), 0);
        PreviousTransform::snap(&mut world, carrier);
        assert_eq!(counted(&world), 1);
        // To another place on it: `local` is all that changes.
        DrawnOn::attach(&mut world, rider, carrier, Transform::IDENTITY, false);
        assert_eq!(counted(&world), 1);
        // A correction snaps the pawn itself, which nobody sees on its seat.
        PreviousTransform::snap(&mut world, rider);
        DrawnCuts::bump(&mut world, rider);
        assert_eq!(counted(&world), 1);
        DrawnOn::detach(&mut world, rider, false);
        assert_eq!(counted(&world), 1);
        PreviousTransform::snap(&mut world, carrier);
        assert_eq!(counted(&world), 1);
        DrawnOn::attach(&mut world, rider, carrier, seat(), true);
        assert_eq!(counted(&world), 2);
        DrawnOn::detach(&mut world, rider, true);
        assert_eq!(counted(&world), 3);
    }
}

#[test]
fn a_teleported_carrier_takes_its_rider_with_no_blend() {
    let (mut world, carrier, rider) = pair();
    assert!(PreviousTransform::track(&mut world, carrier));
    DrawnOn::attach(&mut world, rider, carrier, seat(), false);
    record_previous(&mut world);
    world.insert(carrier, at(500.0, 0.0, 0.0)).unwrap();
    PreviousTransform::snap(&mut world, carrier);
    publish_tick_alpha(&mut world, 0.5, 1, 1);
    assert_at(&world, rider, [501.0, 0.5, 0.0], FRAC_PI_2);
}
