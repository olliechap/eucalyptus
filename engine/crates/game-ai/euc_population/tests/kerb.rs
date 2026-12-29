//! Cars that stop at the kerb (POP-25): they pull in where three spots in a row are free, stand there
//! in nobody's way, and pull out again, and no street locks for them.

#[path = "support/errands.rs"]
mod errands;
#[path = "support/roads.rs"]
mod roads;
#[path = "support/town.rs"]
mod town;
#[path = "support/watch.rs"]
mod watch;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use errands::*;
use euc_ecs::{Entity, World};
use euc_math::{Rng, StreamId, Vec3, WorldPos};
use euc_nav::LaneKind;
use euc_nav_build::LaneTravel;
use euc_population::{
    send_member, AgentId, ArchetypeId, ArmSet, DensityCurve, MemberHooks, MemberPose, ParkedCars,
    PopulationMember, PopulationProfile, RoadUser, RoadUsers, ShownCar, SignalPhase, SignalPlan,
    TierRules, TierSource, TrafficFlow, TrafficVehicles, TripEnd, ViewCone, VirtualAgentStore,
};
use euc_vehicles::{examples, spawn_standing_vehicle, Fidelity, VehicleModel, VehicleModels};
use roads::*;
use town::*;
use watch::Watch;

const SECOND: u64 = HZ as u64;
const MINUTE: u64 = 60 * SECOND;

/// A profile with this share of the spots taken all day, and no traffic.
fn share(name: &str, parked: f32) -> PopulationProfile {
    PopulationProfile {
        parked: DensityCurve::flat(parked),
        ..profile(name, 0.0, MIX)
    }
}

/// The vehicle of each archetype, as the traffic of the town has it.
fn vehicles() -> BTreeMap<ArchetypeId, euc_asset_db::AssetId> {
    models().into_iter().map(|(a, m)| (a, m.vehicle)).collect()
}

/// Gives a town parked cars in this share of its spots.
fn park(town: &mut Town, parked: f32) {
    ground(&mut town.world, 1_500.0);
    town.dense(share("town", parked), Vec::new(), 1);
    town.world.insert_resource(ParkedCars::new(5, vehicles()));
}

fn kerbs(roads: Roads, middle: (f64, f64), parked: f32) -> (Town, Told) {
    let (mut town, told) = town_of(roads, middle);
    park(&mut town, parked);
    (town, told)
}

/// A street of 480 m along x with parking lanes, and nothing else. Its cells meet at 160 and 320.
fn street(lanes: Lanes) -> Roads {
    let mut r = Roads::default();
    r.parking = true;
    r.street(End::Open(0.0, 0.0), End::Open(480.0, 0.0), lanes);
    r
}

fn list(town: &Town) -> Vec<ShownCar> {
    town.world
        .resource::<ParkedCars>()
        .unwrap()
        .shown()
        .to_vec()
}

/// The box of a car of the list.
fn slab_of(town: &Town, shown: &ShownCar) -> Slab {
    let models = town.world.resource::<VehicleModels>().unwrap();
    let desc = models.get(shown.vehicle).unwrap().desc();
    let [width, _, length] = desc.chassis.half_extents_m;
    let ahead = shown.rotation.rotate(-Vec3::Z);
    let flat = f64::from(ahead.x).hypot(f64::from(ahead.z));
    Slab {
        middle: (shown.pos.0.x, shown.pos.0.z),
        ahead: (f64::from(ahead.x) / flat, f64::from(ahead.z) / flat),
        half: (f64::from(width), f64::from(length)),
    }
}

fn is_at_kerb(town: &Town) -> bool {
    town.flow().stats().at_kerb > 0
}

/// Ticks until this is so.
fn until(town: &mut Town, most: u64, mut is: impl FnMut(&Town) -> bool) -> u64 {
    for tick in 1..=most {
        town.tick();
        if is(town) {
            return tick;
        }
    }
    panic!("not after {most} ticks");
}

/// A car on its way along a street of one lane to a stop at (`x`, 6).
fn sent(share: f32, archetype: u32, x: f64, dwell_s: f32) -> (Town, Told) {
    let (mut town, told) = kerbs(street(ONE_WAY), (240.0, 0.0), share);
    town.add(record(0, archetype, at(20.0, 0.0), 1));
    town.tick();
    town.tick();
    stop_at(&mut town, 0, at(x, 6.0), dwell_s);
    (town, told)
}

#[test]
fn a_taxi_pulls_in_and_out() {
    // How far another car comes past the place in 40 s, with the taxi there and without it.
    let passes = |with: bool| {
        let (mut town, told) = sent(0.0, 1, 240.0, 90.0);
        if !with {
            let store = town.world.resource_mut::<VirtualAgentStore>().unwrap();
            store.remove(AgentId(0)).unwrap();
        }
        for _ in 0..60 * SECOND {
            town.tick();
        }
        assert_eq!(told.take().len(), usize::from(with));
        assert_eq!(is_at_kerb(&town), with);
        town.add(record(1, 2, at(100.0, 0.0), 2));
        let mut fronts = Vec::new();
        for _ in 0..18 * SECOND {
            town.tick();
            fronts.push(town.entity(1).map(|_| front(&town, 1).0));
        }
        assert_eq!(is_at_kerb(&town), with);
        fronts
    };
    let fronts = passes(true);
    assert!(fronts.last().unwrap().unwrap().0 > 280.0);
    assert!(
        fronts == passes(false),
        "it drives by as if nobody were there"
    );

    let (mut town, told) = sent(0.0, 1, 240.0, 90.0);
    let mut took = 0;
    let there = until(&mut town, MINUTE, |town| {
        took += u64::from(town.flow().stats().pulling > 0);
        is_at_kerb(town)
    });
    assert!(trip(&town, 0).unwrap().at_kerb);
    let entity = town.entity(0).unwrap();
    let car = town.slab(entity);
    let ((x, z), _) = front(&town, 0);
    let turned_deg = car.ahead.1.abs().asin().to_degrees();
    println!(
        "there after {:.1} s, {:.1} s on the way over, {:.1} m from the place, {turned_deg:.2} degrees askew",
        there as f64 / 60.0,
        took as f64 / 60.0,
        (x - 240.0).abs()
    );
    assert!((x - 240.0).abs() <= 30.0 && (z - 2.9).abs() < 0.01);
    assert!(turned_deg < 2.0);
    let side = (-car.ahead.1, car.ahead.0);
    for (along, aside) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
        let corner = car.along(along * car.half.1).1 + side.1 * aside * car.half.0;
        assert!((1.75..4.05).contains(&corner), "{corner}");
    }
    // It is there after a second, and stands for the whole time.
    let stood = until(&mut town, 100 * SECOND, |town| {
        if town.flow().stats().pulling == 0 {
            let now = town.slab(entity);
            assert!((now.middle.0 - car.middle.0).abs() < 0.001);
        }
        trip(town, 0).is_none()
    });
    assert!(stood.abs_diff(90 * SECOND) <= 1, "{stood}");
    assert_eq!(told.take(), [(0, TripEnd::There)]);
    assert!(until(&mut town, SECOND, |t| t.flow().stats().pulling == 1) <= 15);
    let out = until(&mut town, MINUTE, |t| t.flow().stats().pulling == 0);
    println!("out in {:.1} s", out as f64 / 60.0);
    assert!(out < 7 * SECOND && front(&town, 0).0 .1.abs() < 0.01);
    assert!(told.take().is_empty());

    // Sent on, it leaves at once. Sent to where it is, it stays.
    let (mut town, told) = sent(0.0, 1, 240.0, 90.0);
    until(&mut town, MINUTE, |town| stands(town, 0));
    told.take();
    for _ in 0..10 * SECOND {
        town.tick();
    }
    stop_at(&mut town, 0, at(250.0, 6.0), 20.0);
    let again = until(&mut town, 5 * SECOND, |town| stands(town, 0));
    assert!(again.abs_diff(SECOND) <= 2, "{again}");
    assert_eq!(told.take(), [(0, TripEnd::There)]);
    stop_at(&mut town, 0, at(420.0, 6.0), 20.0);
    assert!(until(&mut town, SECOND, |t| t.flow().stats().pulling == 1) <= 16);
    until(&mut town, MINUTE, |town| stands(town, 0));
    assert!(is_at_kerb(&town) && (front(&town, 0).0 .0 - 420.0).abs() <= 30.0);
}

/// The least distance between two boxes, or a little less.
fn apart_m(a: &Slab, b: &Slab) -> f64 {
    let dot = |a: (f64, f64), b: (f64, f64)| a.0 * b.0 + a.1 * b.1;
    let side = |s: &Slab| (-s.ahead.1, s.ahead.0);
    let off = (b.middle.0 - a.middle.0, b.middle.1 - a.middle.1);
    let reach =
        |s: &Slab, axis| s.half.1 * dot(s.ahead, axis).abs() + s.half.0 * dot(side(s), axis).abs();
    [a.ahead, side(a), b.ahead, side(b)]
        .iter()
        .map(|axis| dot(off, *axis).abs() - reach(a, *axis) - reach(b, *axis))
        .fold(f64::NEG_INFINITY, f64::max)
}

/// Makes every car of the town this long and wide.
fn all_of_size(town: &mut Town, length_m: f32, width_m: f32) {
    let models = town.world.resource_mut::<VehicleModels>().unwrap();
    for id in [HATCHBACK, SUV, TRUCK] {
        let mut desc = examples::suv().unwrap();
        let longer = length_m / (2.0 * desc.chassis.half_extents_m[2]);
        desc.chassis.half_extents_m[0] = width_m / 2.0;
        desc.chassis.half_extents_m[2] *= longer;
        for axle in &mut desc.axles {
            axle.position[2] *= longer;
        }
        models.insert(id, VehicleModel::new(desc).unwrap());
    }
}

#[test]
fn the_way_in_and_out_is_free() {
    let sizes = [(4.5, 1.8), (5.2, 2.1)];
    let cases: Vec<_> = (28..49u32)
        .flat_map(|first| sizes.map(|size| (first, size)))
        .collect();
    let least = Mutex::new([[f64::INFINITY; 2]; 2]);
    let quarters: Vec<_> = cases.chunks(cases.len().div_ceil(4)).collect();
    side_by_side(&quarters, |cases| {
        for (first, (length_m, width_m)) in cases {
            let (mut town, _) = town_of(street(ONE_WAY), (240.0, 0.0));
            // Nobody has a body so far off.
            town.sources(everywhere(240.0, 130.0));
            park(&mut town, 1.0);
            all_of_size(&mut town, *length_m, *width_m);
            let x = f64::from(*first) * 6.0;
            let three = [x + 0.5, 0.0, x + 17.5, 20.0];
            let free = share("free", 0.0);
            town.dense(share("town", 1.0), vec![(free, three)], 1);
            town.add(record(0, 1, at(20.0, 0.0), 1));
            town.tick();
            town.tick();
            stop_at(&mut town, 0, at(x + 10.0, 6.0), 5.0);
            let mut out = 0;
            let mut nearest = [f64::INFINITY; 2];
            let mut parked = Vec::new();
            for tick in 0..2 * MINUTE {
                town.tick();
                if tick % 30 == 0 {
                    parked = list(&town).iter().map(|s| slab_of(&town, s)).collect();
                }
                let stats = town.flow().stats();
                if stats.at_kerb > 0 {
                    out = 1;
                } else if stats.pulling > 0 {
                    let car = town.slab(town.entity(0).unwrap());
                    let all = parked.iter().map(|other| apart_m(&car, other));
                    nearest[out] = all.fold(nearest[out], f64::min);
                } else if out > 0 {
                    break;
                }
            }
            assert_eq!(out, 1, "no place in the spots from {first} on");
            let mut least = least.lock().unwrap();
            let least = &mut least[usize::from(*length_m > 5.0)];
            for (least, nearest) in least.iter_mut().zip(nearest) {
                *least = least.min(nearest);
            }
        }
    });
    let least = least.into_inner().unwrap();
    println!(
        "4.5 m, in and out: {:.2?} m; 5.2 m: {:.2?} m",
        least[0], least[1]
    );
    assert!(least.iter().flatten().all(|m| *m >= 0.1), "{least:?}");
}

/// Two minutes of green for one arm of a junction of two, and then for the other.
fn lights(town: &mut Town, arms: [u8; 2]) {
    let id = town.lanes.junctions().next().unwrap().0;
    let phase = |arm: u8| SignalPhase {
        arms: ArmSet::of(&[arm]).unwrap(),
        green_s: 120.0,
    };
    let plan = SignalPlan {
        phases: arms.map(phase).into(),
    };
    let traffic = town.world.resource_mut::<TrafficVehicles>().unwrap();
    traffic.signals_mut().set_plan(id, plan).unwrap();
}

#[test]
fn a_queue_beside_the_place() {
    let mut r = Roads::default();
    r.parking = true;
    let j = r.junction(300.0, 0.0);
    r.street(End::Open(0.0, 0.0), End::At(j), TWO_WAY);
    r.street(End::At(j), End::Open(600.0, 0.0), TWO_WAY);
    let (mut town, told) = kerbs(r, (240.0, 0.0), 0.0);
    // Red for the street from the west.
    lights(&mut town, [0, 1]);
    for _ in 0..10 * SECOND {
        town.tick();
    }
    for id in 1..=12 {
        town.add(record(id, 1, at(272.0 - 14.0 * id as f64, 1.75), id));
    }
    for _ in 0..40 * SECOND {
        town.tick();
    }
    let queue = (1..=12).filter(|id| town.entity(*id).is_some());
    let tail = queue
        .map(|id| front(&town, id).0 .0)
        .fold(f64::INFINITY, f64::min);
    assert!(tail < 240.0, "{tail}");
    town.add(record(0, 1, at(120.0, 1.75), 1));
    town.tick();
    town.tick();
    let begins = tail - 3.9 - 2.0;
    stop_at(&mut town, 0, at(begins + 14.0, 6.0), 20.0);
    let (mut waits, mut had) = (0, false);
    for _ in 0..60 * SECOND {
        town.tick();
        let has = trip(&town, 0).is_some_and(|t| t.at_kerb);
        had |= has;
        let ((_, z), ahead) = front(&town, 0);
        assert!(
            (z - 1.75).abs() < 0.001 && ahead.1.abs() < 0.001,
            "straight in its lane"
        );
        let pose = town.flow().pose(&town.lanes, AgentId(0)).unwrap();
        waits += u64::from(has && pose.speed_mps < 0.1);
    }
    println!(
        "it had a place {had}, waited {:.1} s beside it",
        waits as f64 / 60.0
    );
    assert!(
        had && waits > 2 * SECOND && waits <= 8 * SECOND,
        "{had} {waits}"
    );
    assert!(!trip(&town, 0).is_some_and(|t| t.at_kerb));
    told.take();
    let gone = until(&mut town, 4 * MINUTE, |town| {
        (0..=12).all(|id| town.entity(id).is_none() || front(town, id).0 .0 > 320.0)
    });
    println!("all through {} s later", gone / SECOND);
}

/// A town in which car 0 is half way in, or half way out.
fn half_way(goes_out: bool) -> (Town, Told) {
    let (mut town, told) = sent(0.0, 1, 240.0, 5.0);
    if goes_out {
        until(&mut town, MINUTE, is_at_kerb);
    }
    until(&mut town, MINUTE, |town| {
        let z = front(town, 0).0 .1;
        town.flow().stats().pulling == 1 && (0.9..2.0).contains(&z)
    });
    told.take();
    (town, told)
}

/// Puts somebody this far ahead of car 0.
fn stand_before(town: &mut Town, ahead_m: f64) -> (f64, f64) {
    let ((x, z), ahead) = front(town, 0);
    let p = (x + ahead.0 * ahead_m, z + ahead.1 * ahead_m);
    let person = RoadUser::person(at(p.0, p.1), Vec3::ZERO);
    town.world.insert_resource(RoadUsers(vec![person]));
    p
}

#[test]
fn somebody_steps_in_between() {
    for goes_out in [false, true] {
        let (mut town, _) = half_way(goes_out);
        let p = stand_before(&mut town, 3.5);
        let person = Slab {
            middle: p,
            ahead: (1.0, 0.0),
            half: (0.3, 0.3),
        };
        let entity = town.entity(0).unwrap();
        for tick in 0..15 * SECOND {
            town.tick();
            let far = apart_m(&town.slab(entity), &person);
            assert!(far > 0.3, "out {goes_out}: {far} m");
            if tick > 3 * SECOND {
                assert_eq!(town.flow().stats().blocked, 1);
            }
        }
        town.world.insert_resource(RoadUsers(vec![]));
        let on = until(&mut town, 10 * SECOND, |t| t.flow().stats().pulling == 0);
        assert_eq!(is_at_kerb(&town), !goes_out);
        println!("out {goes_out}: over {:.1} s later", on as f64 / 60.0);

        // For good: while somebody looks it stays, and then it goes.
        for sees in [false, true] {
            let (mut town, _) = half_way(goes_out);
            stand_before(&mut town, 3.5);
            if sees {
                let rules = TierRules::default();
                let range_m = rules.distances.minimal_m * 7.0 / 8.0;
                town.sources(vec![TierSource {
                    pos: at(200.0, 0.0).offset(Vec3::Y * 1.7),
                    view: Some(ViewCone::from_fov(Vec3::X, 1.4, range_m)),
                    velocity_mps: Vec3::ZERO,
                }]);
            }
            let entity = town.entity(0).unwrap();
            let mut went = None;
            for tick in 0..40 * SECOND {
                town.tick();
                if !town.world.is_alive(entity) {
                    went = Some(tick);
                    break;
                }
            }
            println!(
                "out {goes_out}, seen {sees}: went after {:?} s",
                went.map(|t| t / SECOND)
            );
            assert_eq!(went.is_none(), sees);
            if let Some(went) = went {
                assert!((20 * SECOND..24 * SECOND).contains(&went));
            }
            let store = town.world.resource::<VirtualAgentStore>().unwrap();
            assert!(store.get(AgentId(0)).is_some());
        }
    }
}

#[test]
fn the_player_parks_in_front() {
    let (mut town, _) = sent(0.0, 1, 240.0, 10.0);
    until(&mut town, MINUTE, is_at_kerb);
    let ((x, z), _) = front(&town, 0);
    let place = at(x + 1.5 + 1.95, z);
    let yaw = -std::f32::consts::FRAC_PI_2;
    let own =
        spawn_standing_vehicle(&mut town.world, HATCHBACK, place, yaw, Fidelity::Reduced).unwrap();
    town.add(record(1, 1, at(100.0, 0.0), 2));
    let mut slowest = f32::INFINITY;
    for tick in 0..40 * SECOND {
        town.tick();
        assert!(is_at_kerb(&town));
        if tick > SECOND
            && let Some(pose) = town.flow().pose(&town.lanes, AgentId(1))
            && pose.pos.0.x < 400.0
        {
            slowest = slowest.min(pose.speed_mps);
        }
    }
    assert!(slowest > 10.0, "{slowest}");
    town.world.despawn(own).unwrap();
    until(&mut town, 2 * SECOND, |t| t.flow().stats().pulling == 1);
    until(&mut town, 10 * SECOND, |t| t.flow().stats().pulling == 0);
}

#[test]
fn somebody_parks_where_one_comes() {
    // A car of the game stands in the first, the second or the third spot before the one that has
    // chosen them is there: it drives on to another place.
    for spot in 0..3 {
        let (mut town, _) = sent(0.0, 1, 240.0, 5.0);
        until(&mut town, MINUTE, |town| {
            trip(town, 0).is_some_and(|trip| trip.at_kerb) && front(town, 0).0 .0 > 214.0
        });
        // The nearest place is the one that it takes when nobody comes.
        let x = 231.0 + 6.0 * f64::from(spot);
        let yaw = -std::f32::consts::FRAC_PI_2;
        let full = Fidelity::Reduced;
        spawn_standing_vehicle(&mut town.world, HATCHBACK, at(x, 2.9), yaw, full).unwrap();
        let took = until(&mut town, MINUTE, |town| {
            is_at_kerb(town) || stands(town, 0)
        });
        let ((stood, _), _) = front(&town, 0);
        println!(
            "spot {spot}: stands at {stood:.1} after {:.1} s, at the kerb: {}",
            took as f64 / 60.0,
            is_at_kerb(&town)
        );
        // The next three spots after that one are free.
        assert!(is_at_kerb(&town) && stood < 270.0);
    }
}

#[test]
fn no_car_of_the_list_comes_into_a_wreck_at_the_kerb() {
    // In whichever of its turns the list is when the traffic lets the car go.
    for phase in 0..30 {
        let (mut town, _) = sent(0.0, 1, 240.0, 600.0);
        until(&mut town, MINUTE, is_at_kerb);
        for _ in 0..phase {
            town.tick();
        }
        let entity = town.entity(0).unwrap();
        town.world.remove::<PopulationMember>(entity).unwrap();
        town.dense(share("town", 1.0), Vec::new(), 1);
        for tick in 0..SECOND {
            town.tick();
            let car = town.slab(entity);
            for shown in list(&town) {
                let overlap = slab_of(&town, &shown).overlap(&car);
                assert!(overlap == 0.0, "phase {phase}, tick {tick}");
            }
        }
    }
}

#[test]
fn somebody_stands_before_the_place() {
    let person = |x: f64, z: f64| RoadUsers(vec![RoadUser::person(at(x, z), Vec3::ZERO)]);
    let mut late = Vec::new();
    for case in 1..=3 {
        let lanes = if case == 3 { ONE_WAY } else { TWO_ONE_WAY };
        let (mut town, told) = kerbs(street(lanes), (240.0, 0.0), 0.0);
        let z = if case == 3 { 0.0 } else { 1.75 };
        if case == 3 {
            // The only free spots begin 18 m past where it is sent.
            let free = [258.5, 0.0, 275.5, 20.0];
            town.dense(share("town", 1.0), vec![(share("free", 0.0), free)], 1);
            for _ in 0..SECOND {
                town.tick();
            }
        }
        town.add(record(0, 1, at(90.0, z), 1));
        town.tick();
        town.tick();
        match case {
            1 => {
                town.world.insert_resource(person(170.0, z));
            }
            3 => {
                town.world.insert_resource(person(245.0, z));
            }
            _ => {}
        }
        stop_at(&mut town, 0, at(240.0, 6.0), 30.0);
        if case == 2 {
            until(&mut town, MINUTE, |town| {
                trip(town, 0).is_some_and(|trip| trip.at_kerb)
            });
            town.world.insert_resource(person(200.0, z));
        }
        let mut there = None;
        for tick in 0..MINUTE {
            town.tick();
            if told.take() == [(0, TripEnd::There)] {
                there = Some(tick / SECOND);
                break;
            }
        }
        let ((x, _), _) = front(&town, 0);
        println!(
            "case {case}: there after {there:?} s, at {x:.1}, at the kerb: {}",
            is_at_kerb(&town)
        );
        if there.is_none() || is_at_kerb(&town) != (case != 3) {
            late.push(case);
        }
    }
    assert!(late.is_empty(), "{late:?}");
}

#[test]
fn two_that_are_sent_to_one_place_stand_in_two() {
    let (mut town, _) = kerbs(street(ONE_WAY), (240.0, 0.0), 0.0);
    for (id, x) in [(0, 60.0), (1, 40.0), (2, 20.0)] {
        town.add(record(id, 1, at(x, 0.0), id));
    }
    town.tick();
    town.tick();
    for id in 0..3 {
        stop_at(&mut town, id, at(240.0, 6.0), 90.0);
    }
    until(&mut town, MINUTE, |town| town.flow().stats().at_kerb == 3);
    let mut fronts = [0, 1, 2].map(|id| front(&town, id).0);
    println!("they stand at {fronts:?}");
    // Each can drive off before the one ahead does.
    fronts.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    assert!(fronts.iter().all(|at| (at.0 - 240.0).abs() <= 30.0));
    for side in [1.0, -1.0] {
        let there = fronts.iter().filter(|at| at.1 * side > 0.0);
        let there: Vec<f64> = there.map(|at| at.0).collect();
        assert!(there.windows(2).all(|two| two[1] - two[0] >= 11.9));
    }
}

#[test]
fn it_stands_on_the_side_that_it_was_sent_to() {
    for z in [6.0, -6.0] {
        let (mut town, _) = sent(0.0, 1, 240.0, 90.0);
        stop_at(&mut town, 0, at(240.0, z), 90.0);
        until(&mut town, MINUTE, is_at_kerb);
        let (_, stands_z) = front(&town, 0).0;
        assert!((stands_z - 2.9 * z.signum()).abs() < 0.01, "{stands_z}");
    }
}

#[test]
fn the_list_and_the_traffic() {
    let fills = |town: &mut Town| {
        town.dense(share("town", 1.0), Vec::new(), 1);
        for _ in 0..3 * SECOND {
            town.tick();
        }
        list(town).len()
    };
    let mut full = kerbs(street(ONE_WAY), (240.0, 0.0), 0.0).0;
    let all = fills(&mut full);
    assert!(all > 60, "{all}");
    // Of a car that stands the first spot is free again, if its back is not in it.
    let ways = |stands| [("coming", 3), ("standing", stands), ("leaving", stands)];
    let small = ways(2).map(|(way, spots)| (way, spots, None));
    let long = ways(3).map(|(way, spots)| (way, spots, Some((5.2, 2.1))));
    for (way, spots, size) in small.into_iter().chain(long) {
        let (mut town, _) = sent(0.0, 1, 240.0, 600.0);
        if let Some((length_m, width_m)) = size {
            let lanes = street(ONE_WAY);
            town = kerbs(lanes, (240.0, 0.0), 0.0).0;
            all_of_size(&mut town, length_m, width_m);
            town.add(record(0, 1, at(20.0, 0.0), 1));
            town.tick();
            town.tick();
            stop_at(&mut town, 0, at(240.0, 6.0), 600.0);
        }
        until(&mut town, MINUTE, |town| match way {
            "coming" => town.flow().stats().pulling > 0,
            _ => is_at_kerb(town),
        });
        if way == "leaving" {
            stop_at(&mut town, 0, at(420.0, 6.0), 600.0);
            until(&mut town, SECOND, |town| town.flow().stats().pulling > 0);
        }
        // In one turn of the list.
        town.dense(share("town", 1.0), Vec::new(), 1);
        for _ in 0..SECOND * 6 / 10 {
            town.tick();
        }
        assert_eq!(list(&town).len(), all - spots, "{way} {size:?}");
        for _ in 0..10 * SECOND {
            town.tick();
            let car = town.slab(town.entity(0).unwrap());
            for shown in list(&town) {
                assert!(
                    slab_of(&town, &shown).overlap(&car) == 0.0,
                    "{way} {size:?}"
                );
            }
        }
        // Where it went there is no room any more, so nothing keeps a spot but one that stands.
        let kept = match (way, size) {
            ("leaving", _) => 0,
            (_, None) => 2,
            (_, Some(_)) => 3,
        };
        assert_eq!(list(&town).len(), all - kept, "{way} {size:?}");
    }
    // However it goes, its spots fill again.
    for way in ["crashes", "is taken", "goes back"] {
        let (mut town, _) = sent(0.0, 1, 240.0, 600.0);
        until(&mut town, MINUTE, is_at_kerb);
        assert_eq!(fills(&mut town), all - 2);
        let entity = town.entity(0).unwrap();
        match way {
            "goes back" => {
                town.sources(everywhere(240.0, 2_000.0));
                until(&mut town, SECOND, |town| town.entity(0).is_none());
                town.sources(everywhere(240.0, 0.0));
            }
            _ => {
                town.world.remove::<PopulationMember>(entity).unwrap();
                town.tick();
                assert_eq!(town.flow().stats().cars, 0);
                // It stands there still.
                assert_eq!(fills(&mut town), all - 1, "{way}");
                town.world.despawn(entity).unwrap();
            }
        }
        assert_eq!(fills(&mut town), all, "{way}");
    }
}

#[test]
fn no_room_no_kerb() {
    // It stops in its lane, for a minute at most.
    let stops_in_lane = |mut town: Town, told: Told, what: &str| {
        let there = until(&mut town, 2 * MINUTE, |t| {
            assert!(!trip(t, 0).is_some_and(|t| t.at_kerb), "{what}");
            stands(t, 0)
        });
        assert_eq!(told.take(), [(0, TripEnd::There)], "{what}");
        let stood = until(&mut town, 2 * MINUTE, |t| trip(t, 0).is_none());
        assert!(stood.abs_diff(59 * SECOND) <= 2, "{what}: {stood}");
        assert_eq!(town.flow().stats().pulling, 0);
        println!("{what}: there after {} s", there / SECOND);
    };
    for (share, archetype, what) in [(1.0, 1, "a full street"), (0.0, 3, "a lorry")] {
        let (town, told) = sent(share, archetype, 240.0, 90.0);
        stops_in_lane(town, told, what);
    }
    let mut r = Roads::default();
    let forward = LaneTravel::Forward;
    let lines = [
        Line(0.0, forward, LaneKind::Car, 3.5),
        Line(2.5, forward, LaneKind::Bike, 1.5),
        Line(4.4, forward, LaneKind::Parking, PARKING_M),
    ];
    r.lines(
        End::Open(0.0, 0.0),
        End::Open(480.0, 0.0),
        &lines,
        LIMIT_MPS,
    );
    let mut short = Roads::default();
    short.parking = true;
    let (j, k) = (short.junction(100.0, 0.0), short.junction(166.0, 0.0));
    short.street(End::Open(0.0, 0.0), End::At(j), ONE_WAY);
    short.street(End::At(j), End::At(k), ONE_WAY);
    short.street(End::At(k), End::Open(400.0, 0.0), ONE_WAY);
    for (roads, what, x) in [
        (r, "a bike lane between", 240.0),
        (short, "a short street", 135.0),
    ] {
        let (mut town, told) = kerbs(roads, (200.0, 0.0), 0.0);
        town.add(record(0, 1, at(20.0, 0.0), 1));
        town.tick();
        town.tick();
        stop_at(&mut town, 0, at(x, 6.0), 90.0);
        stops_in_lane(town, told, what);
    }
}

#[test]
fn nobody_waits_for_one_at_the_kerb() {
    // Where all the others are, tick for tick, until the one at the kerb goes.
    let run = |with: bool| {
        let (mut town, _) = sent(0.0, 1, 240.0, 120.0);
        if !with {
            // It drives on, to the end of the street.
            let store = town.world.resource_mut::<VirtualAgentStore>().unwrap();
            store.remove(AgentId(0)).unwrap();
        }
        for _ in 0..60 * SECOND {
            town.tick();
        }
        assert_eq!(is_at_kerb(&town), with);
        let mut rng = Rng::stream(3, StreamId(1));
        let (mut comes_at, mut id) = (0, 1);
        let mut seen: Vec<Vec<(u64, u64)>> = Vec::new();
        let (mut asked, mut began) = (None, None);
        for tick in 0..5 * MINUTE {
            if tick == comes_at {
                town.add(record(id, 1 + (id % 2) as u32, at(10.0, 0.0), id));
                id += 1;
                // 2 to 12 s from one to the next, 3.7 on average.
                let wait_s = 2.0 + 10.0 * rng.f32().powi(5);
                comes_at += (wait_s * HZ as f32) as u64;
            }
            town.populate();
            let flow = town.flow();
            let others = flow.ids().filter(|id| id.0 > 0);
            let here = others.map(|id| {
                let pose = flow.pose(&town.lanes, id).unwrap();
                (id.0, pose.pos.0.x.to_bits())
            });
            seen.push(here.collect());
            if with && asked.is_none() && trip(&town, 0).is_none() {
                asked = Some(tick);
            }
            if with && began.is_none() && town.flow().stats().pulling > 0 {
                began = Some(tick);
                break;
            }
        }
        (seen, asked, began)
    };
    let (with, asked, began) = run(true);
    let (without, ..) = run(false);
    let (asked, began) = (asked.unwrap(), began.expect("it gets out"));
    let most = with.iter().map(Vec::len).max().unwrap();
    println!(
        "{most} cars on 480 m of street; it waited {:.1} s for its gap",
        (began - asked) as f64 / 60.0
    );
    assert!(most >= 14 && began > asked + 2 * SECOND);
    let same = with.iter().zip(&without).take(began as usize);
    assert!(same.clone().count() == began as usize);
    for (tick, (with, without)) in same.enumerate() {
        assert_eq!(with, without, "at tick {tick}");
    }
}

/// A place beside a street of a grid of `side` by `side` junctions 100 m apart, this far from both
/// of its ends at least.
fn beside_a_street(rng: &mut Rng, side: u32, least_m: f64) -> WorldPos {
    let along =
        100.0 * f64::from(rng.range_u32(0..side - 1)) + between(rng, least_m, 100.0 - least_m);
    let street = 100.0 * f64::from(rng.range_u32(0..side));
    let off = if rng.range_u32(0..2) == 0 { -6.0 } else { 6.0 };
    if rng.range_u32(0..2) == 0 {
        at(along, street + off)
    } else {
        at(street + off, along)
    }
}

/// How far a place in a grid of streets 100 m apart is from the middle of its street, and whether
/// that street, the second along x, has two lanes each way.
fn aside((x, z): (f64, f64), (dx, _): (f64, f64)) -> (f64, bool) {
    let off = |m: f64| (m - (m / 100.0).round() * 100.0).abs();
    if dx.abs() > 0.7 {
        let row = (z / 100.0).round() as i64;
        (off(z), row == 1)
    } else {
        (off(x), false)
    }
}

/// Sends every member to another stop as soon as it is at one.
#[derive(Clone, Default)]
struct StopsAgain {
    seed: u64,
    stops_s: (f64, f64),
    /// No nearer to a junction than this.
    least_m: f64,
    /// Whether it only drives past.
    passes: bool,
    count: Arc<Mutex<BTreeMap<u64, u32>>>,
    /// At the kerb, in the lane, and given up.
    ended: Arc<Mutex<[u32; 3]>>,
}

impl StopsAgain {
    fn next(&self, world: &mut World, id: AgentId) {
        let mut count = self.count.lock().unwrap();
        let count = count.entry(id.0).or_default();
        *count += 1;
        let mut rng = Rng::stream(self.seed, StreamId(id.0 << 32 | u64::from(*count)));
        let to = beside_a_street(&mut rng, 4, self.least_m);
        let stops_s = between(&mut rng, self.stops_s.0, self.stops_s.1);
        send_member(world, id, errand(to, stops_s as f32), !self.passes).unwrap();
    }
}

impl MemberHooks for StopsAgain {
    fn arrived(&self, world: &mut World, entity: Entity, member: &PopulationMember, end: TripEnd) {
        let pos = world.get::<MemberPose>(entity).unwrap().pos;
        let off = |m: f64| (m - (m / 100.0).round() * 100.0).abs();
        // It stands in the street that it is nearest to.
        let along = if off(pos.0.z) < off(pos.0.x) {
            1.0
        } else {
            0.0
        };
        let (off_m, wide) = aside((pos.0.x, pos.0.z), (along, 0.0));
        let at_kerb = off_m > if wide { 7.5 } else { 4.0 };
        let how = match end {
            TripEnd::GaveUp => 2,
            TripEnd::There => usize::from(!at_kerb),
        };
        self.ended.lock().unwrap()[how] += 1;
        // It goes on once it has stood there.
        if end == TripEnd::GaveUp || self.passes {
            self.next(world, member.id);
        }
    }
}

/// A grid of 4 by 4 junctions with parking lanes, in which `count` hatchbacks drive to one stop after
/// another.
fn town_of_stops(stops: &StopsAgain, count: u64, parked: Option<f32>, workers: usize) -> Town {
    let lanes = parked_grid(4, 4, 100.0).graph();
    let mut town = Town::with_workers(lanes, anywhere(), stops.clone(), workers);
    town.sources(everywhere(150.0, 150.0));
    if let Some(share) = parked {
        park(&mut town, share);
    }
    let every = if count > 200 { 8.0 } else { 12.0 };
    let mut places = Vec::new();
    let mut s_m = 16.0;
    while s_m < 70.0 {
        let cars = town.lanes.lanes().filter(|l| l.1.kind() == LaneKind::Car);
        places.extend(
            cars.filter(|l| s_m < l.1.length_m())
                .map(|l| l.1.point_at(s_m)),
        );
        s_m += every;
    }
    let mut places = places.into_iter().cycle();
    for (id, place) in (0..count).zip(&mut places) {
        town.add(record(id, 1, place, stops.seed));
    }
    // One that finds no room tries somewhere else.
    for _ in 0..60 {
        for _ in 0..5 * SECOND {
            town.populate();
        }
        let gone: Vec<u64> = (0..count).filter(|id| town.entity(*id).is_none()).collect();
        for id in gone {
            let store = town.world.resource_mut::<VirtualAgentStore>().unwrap();
            store.remove(AgentId(id)).unwrap();
            town.add(record(id, 1, places.next().unwrap(), stops.seed));
        }
    }
    assert_eq!(town.flow().stats().cars, count as u32);
    for id in 0..count {
        stops.next(&mut town.world, AgentId(id));
    }
    town
}

/// Sends those on that have stood their time.
fn send_on(town: &mut Town, stops: &StopsAgain) {
    let traffic = town.world.resource::<TrafficVehicles>().unwrap();
    let idle: Vec<AgentId> = traffic
        .flow()
        .ids()
        .filter(|id| traffic.trip(*id).is_none())
        .collect();
    for id in idle {
        stops.next(&mut town.world, id);
    }
}

#[test]
fn a_town_of_stops_never_locks() {
    let mut runs = Vec::new();
    for count in [150u64, 250] {
        for lights in [true, false] {
            for seed in 7..10u64 {
                runs.push((count, lights, seed));
            }
        }
    }
    // Unoptimised this takes long.
    let minutes = if cfg!(debug_assertions) {
        runs.retain(|run| run.2 == 7);
        5
    } else {
        20
    };
    let next = AtomicU32::new(0);
    side_by_side(&[(); 4], |()| loop {
        let at = next.fetch_add(1, Ordering::Relaxed) as usize;
        let Some((count, lights, seed)) = runs.get(at).copied() else {
            break;
        };
        let stops = StopsAgain {
            seed,
            stops_s: (5.0, 40.0),
            least_m: 20.0,
            ..StopsAgain::default()
        };
        let mut town = town_of_stops(&stops, count, Some(0.3), 0);
        if !lights {
            lights_off(&mut town);
        }
        let mut watch = Watch::default();
        let mut askew: BTreeMap<AgentId, u32> = BTreeMap::new();
        let mut longest_askew = 0;
        for tick in 0..minutes * MINUTE {
            town.populate();
            if tick % 10 == 0 {
                send_on(&mut town, &stops);
            }
            let flow = town.flow();
            watch.see(&town.lanes, flow);
            for id in flow.ids() {
                let (at, ahead) = front(&town, id.0);
                let (off_m, wide) = aside(at, ahead);
                let off_m = off_m - if wide { 3.5 } else { 0.0 };
                if off_m > 4.0 {
                    watch.stood.insert(id, 0);
                }
                let half_way = askew.entry(id).or_default();
                // Not one that turns at a junction.
                let to_junction = |m: f64| (m - (m / 100.0).round() * 100.0).abs();
                let stands = watch.stood[&id] > 0
                    && to_junction(at.0).max(to_junction(at.1)) > f64::from(roads::RADIUS_M);
                *half_way = if stands && (2.1..4.6).contains(&off_m) {
                    *half_way + 1
                } else {
                    0
                };
                longest_askew = longest_askew.max(*half_way);
            }
            if tick % 6 == 0 {
                assert_eq!(watch.touching(flow), None, "at tick {tick}");
            }
        }
        // One that stood at the kerb counted for a tick.
        watch.longest_stand = watch.stood.values().copied().max().unwrap_or(0);
        let [kerb, lane, gave_up] = *stops.ended.lock().unwrap();
        println!(
            "{count} cars, lights {lights}, seed {seed}: {kerb} stops at the kerb, {lane} in the lane, {gave_up} gave up, longest stand {} s, half way over {} s",
            watch.longest_stand / HZ,
            longest_askew / HZ
        );
        assert_eq!(town.flow().stats().cars, count as u32);
        assert!(longest_askew <= 15 * HZ);
        assert!(kerb * 3 > lane && u64::from(kerb) > 5 * minutes);
    });
}

#[test]
fn at_the_kerb() {
    side_by_side(&[0.0, 0.2, 0.4, 0.6], |parked| {
        let stops = StopsAgain {
            seed: 3,
            stops_s: (1.0, 3.0),
            least_m: 35.0,
            ..StopsAgain::default()
        };
        let mut town = town_of_stops(&stops, 10, Some(parked), 0);
        for tick in 0..40 * MINUTE {
            town.populate();
            if tick % 10 == 0 {
                send_on(&mut town, &stops);
            }
            if stops.ended.lock().unwrap().iter().sum::<u32>() >= 200 {
                break;
            }
        }
        let [kerb, lane, gave_up] = *stops.ended.lock().unwrap();
        println!("share {parked}: {kerb} at the kerb, {lane} in the lane, {gave_up} gave up");
        assert!(kerb + lane + gave_up >= 200);
        assert!(
            parked > 0.0 || kerb >= 9 * (lane + gave_up),
            "{kerb} {lane}"
        );
    });
}

#[test]
fn towns_without_a_kerb_are_as_before() {
    // With a list of parked cars and without one, cars that stop nowhere drive the same.
    let run = |parked: Option<f32>| {
        let stops = StopsAgain {
            seed: 4,
            stops_s: (0.0, 0.0),
            least_m: 20.0,
            passes: true,
            ..StopsAgain::default()
        };
        let mut town = town_of_stops(&stops, 100, parked, 0);
        let hashes: Vec<u64> = (0..5 * MINUTE)
            .map(|_| {
                town.populate();
                town.flow().state_hash()
            })
            .collect();
        assert!(stops.ended.lock().unwrap().iter().sum::<u32>() > 100);
        hashes
    };
    let (with, without) = (run(Some(0.3)), run(None));
    assert_eq!(with.iter().zip(&without).position(|(a, b)| a != b), None);
}

#[test]
fn the_same_with_workers_at_the_kerb() {
    let run = |workers: usize| {
        let stops = StopsAgain {
            seed: 5,
            stops_s: (5.0, 40.0),
            least_m: 20.0,
            ..StopsAgain::default()
        };
        let mut town = town_of_stops(&stops, 100, Some(0.3), workers);
        let mut all = Vec::new();
        let mut stood = 0;
        for tick in 0..5 * MINUTE {
            town.populate();
            if tick % 10 == 0 {
                send_on(&mut town, &stops);
            }
            stood = stood.max(town.flow().stats().at_kerb);
            let store = town.world.resource::<VirtualAgentStore>().unwrap();
            all.push((town.flow().state_hash(), store.state_hash()));
        }
        assert!(stood > 10, "{stood}");
        (all, list(&town))
    };
    let (one, other) = (run(0), run(3));
    assert_eq!(one.0.iter().zip(&other.0).position(|(a, b)| a != b), None);
    assert!(one.1 == other.1);
}
