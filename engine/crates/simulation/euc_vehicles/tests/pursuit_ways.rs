//! Where a chaser's driver is at its limits (VEH-24): long bends, passing in them, oncoming traffic,
//! others beside it, a crawling quarry and the end of the way.

#[path = "support/chase.rs"]
mod chase;
mod support;

use chase::*;
use euc_math::{Quat, Vec3};
use euc_vehicles::{
    capabilities, examples, Body, DamageEffects, GearRequest, PursuitGoal, PursuitState,
    TyreModelKind, VehicleDesc, VehicleInput, VehicleModel, WayPoint,
};
use support::DT;

const CAR: [f32; 3] = [0.9, 0.5, 2.1];

fn wheeled() -> [(&'static str, VehicleDesc); 7] {
    [
        ("car", examples::car().unwrap()),
        ("hatchback", examples::hatchback().unwrap()),
        ("sports car", examples::sports_car().unwrap()),
        ("suv", examples::suv().unwrap()),
        ("truck", examples::truck().unwrap()),
        ("motorbike", examples::motorbike().unwrap()),
        ("bicycle", examples::bicycle().unwrap()),
    ]
}

fn some(names: &[&str]) -> Vec<(&'static str, VehicleDesc)> {
    let all = wheeled().into_iter();
    all.filter(|(name, _)| names.contains(name)).collect()
}

/// A chaser that goes at `speed`, alone, with its middle so far behind the origin.
fn alone(desc: &VehicleDesc, speed: f32, behind: f32, tyres: TyreModelKind) -> Chase {
    let car = examples::car().unwrap();
    let mut chase = Chase::new((desc, speed), (&car, 0.0), behind, tyres, 1e6);
    chase.without_a_quarry();
    chase
}

fn top_speed(desc: &VehicleDesc) -> f32 {
    let model = VehicleModel::new(desc.clone()).unwrap();
    capabilities(&model, &DamageEffects::default(), 1.0).max_speed_mps
}

/// From half a metre beside the line of a quarry that goes straight on.
#[test]
fn hands_come_to_rest_whatever_it_drives() {
    let mut bad = Vec::new();
    for tyres in TyreModelKind::ALL {
        for (name, desc) in wheeled() {
            for speed in [3.0f32, 5.0, 8.0, 12.0, 20.0, 30.0] {
                if speed > 0.8 * top_speed(&desc) {
                    continue;
                }
                let track = Track::new(&[(1500.0, 0.0)]);
                let behind = 5.0 + speed + 2.1 + desc.chassis.half_extents_m[2];
                let mut chase = alone(&desc, speed, behind, tyres);
                let (mut jumps, mut last, mut off) = (0.0f32, 0.0f32, 0.0f32);
                for tick in 0..1500 {
                    let along = speed * tick as f32 * DT;
                    chase.ghost = Some(track.body(along, 0.5, speed, CAR));
                    chase.step_alone();
                    if lying(&chase) {
                        off = 99.0;
                        break;
                    }
                    if tick > 600 {
                        jumps = jumps.max((chase.last.steer - last).abs());
                        off = off.max((chase.at(0).x - 0.5).abs());
                    }
                    last = chase.last.steer;
                }
                println!("{tyres:?} {name} at {speed}: steer {jumps:.3} a tick, {off:.2} m off");
                if jumps >= 0.05 || off > 0.3 {
                    bad.push((tyres, name, speed, jumps, off));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// One long bend, and two that wind.
fn bends(side: f32) -> [(&'static str, Track); 3] {
    let winds = |radius: f32, long: f32| {
        let turn = side / radius;
        let mut to = vec![(40.0, 0.0), (0.5 * long, turn)];
        for k in 0..12 {
            to.push((long, if k % 2 == 0 { -turn } else { turn }));
        }
        to.push((60.0, 0.0));
        Track::new(&to)
    };
    [
        (
            "60 m",
            Track::new(&[(40.0, 0.0), (150.0, side / 60.0), (100.0, 0.0)]),
        ),
        ("winding 30 m", winds(30.0, 47.0)),
        ("winding 15 m", winds(15.0, 23.0)),
    ]
}

#[test]
fn stays_on_its_way_through_long_and_winding_bends() {
    let mut bad = Vec::new();
    for tyres in TyreModelKind::ALL {
        for (name, desc) in some(&["car", "truck", "motorbike"]) {
            for side in [-1.0, 1.0] {
                for (bend, track) in bends(side) {
                    // As fast as it goes.
                    let speed = (0.8 * top_speed(&desc)).min(30.0);
                    let mut chase = alone(&desc, speed, 60.0, tyres);
                    chase.corridor = track.way(3.9);
                    let (mut wide, mut slow, mut took) = (0.0f32, f32::INFINITY, f32::INFINITY);
                    let ends = track.0.len() as f32 - 100.0;
                    for tick in 0..3600 {
                        let along = 20.0 * tick as f32 * DT;
                        chase.ghost = Some(track.body(along.min(ends - 10.0), 0.0, 20.0, CAR));
                        chase.step_alone();
                        wide = wide.max(track.off(&chase.body(0)));
                        slow = slow.min(chase.speed(0));
                        assert!(!lying(&chase), "{name} lies in {bend} {side}");
                        let to = track.body(ends - 40.0, 0.0, 0.0, CAR);
                        if apart(&chase.body(0), &to) < 4.0 {
                            took = tick as f32 * DT;
                            break;
                        }
                    }
                    println!(
                        "{tyres:?} {name} {bend} {side}: {:.2} beyond the edge, {slow:.1} m/s, {took:.1} s",
                        wide - 3.9
                    );
                    if wide > 3.9 || took > 60.0 {
                        bad.push((tyres, name, bend, side, wide - 3.9));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn passes_in_a_bend_or_stays_behind() {
    let (mut bad, mut passed) = (Vec::new(), 0);
    let tyres = TyreModelKind::Brush;
    for (name, desc) in some(&["car", "sports car", "suv", "truck", "motorbike"]) {
        for side in [-1.0, 1.0] {
            for radius in [40.0f32, 80.0, 160.0] {
                for speed in [8.0f32, 12.0] {
                    for half in [0.0, 5.0, 7.0] {
                        // As far as it stays within 110 m of where it began.
                        let turned = (1.0 - 110.0 / radius).max(-1.0).acos();
                        let long = radius * if radius > 55.0 { turned } else { 3.0 };
                        let track = Track::new(&[(20.0, 0.0), (long, side / radius), (100.0, 0.0)]);
                        let mut chase = alone(&desc, speed, 16.0, tyres);
                        chase.goal = PursuitGoal::GetAhead;
                        if half > 0.0 {
                            chase.corridor = track.way(half);
                        }
                        let (mut wide, mut hit) = (0.0f32, None);
                        for tick in 0..((long + 20.0) / speed * 60.0) as usize {
                            let along = speed * tick as f32 * DT;
                            chase.ghost = Some(track.body(along, 0.0, speed, CAR));
                            chase.step_alone();
                            if chase.nearest <= 0.0 {
                                let by = chase.body(0).motion.linear - chase.quarry().motion.linear;
                                hit = Some((tick as f32 * DT, by.length()));
                                break;
                            }
                            wide = wide.max(track.off(&chase.body(0)));
                        }
                        let quarry = chase.quarry().motion;
                        let ahead = chase.body(0).motion.position.relative_to(quarry.position);
                        let ahead = ahead.dot(quarry.rotation.rotate(-Vec3::Z));
                        passed += i32::from(hit.is_none() && ahead > 4.0);
                        println!(
                            "{name} {side} {radius} m at {speed}, way {half}: nearest {:.2}, {:.1} ahead, {wide:.1} wide {hit:?}",
                            chase.nearest, ahead
                        );
                        if hit.is_some() || lying(&chase) || half > 0.0 && wide > half {
                            bad.push((name, side, radius, speed, half, hit, wide));
                        }
                    }
                }
            }
        }
    }
    println!("{passed} passed it");
    assert!(bad.is_empty(), "{} {bad:#?}", bad.len());
    assert!(passed >= 140);
}

/// Past one that is driven, in a steady bend and in a slalom.
#[test]
fn passes_one_that_is_driven_without_a_touch() {
    let mut bad = Vec::new();
    let car = examples::car().unwrap();
    for (name, desc) in some(&["car", "sports car", "suv", "truck", "motorbike"]) {
        for steers in [-0.15f32, 0.15, 0.0] {
            let mut chase =
                Chase::new((&desc, 12.0), (&car, 12.0), 20.0, TyreModelKind::Brush, 1e6);
            chase.goal = PursuitGoal::GetAhead;
            for tick in 0..1200 {
                let steer = if steers != 0.0 {
                    steers
                } else {
                    0.5 * slalom(tick, 12.0)
                };
                let input = holds(&chase, 12.0, steer);
                chase.step(input);
            }
            println!("{name} {steers}: nearest {:.2}", chase.nearest);
            if chase.nearest <= 0.0 {
                bad.push((name, steers));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn is_not_stuck_behind_one_that_crawls() {
    let mut bad = Vec::new();
    for (name, desc) in some(&["car", "truck", "motorbike", "bicycle"]) {
        for speed in [0.2f32, 0.5, 0.8, 0.95, 1.05, 1.3, 2.0] {
            let track = Track::new(&[(400.0, 0.0)]);
            let behind = 5.0 + speed + 2.1 + desc.chassis.half_extents_m[2];
            let mut chase = alone(&desc, speed, behind, TyreModelKind::Brush);
            let (mut stuck, mut backs, mut off) = (0, 0, 0.0f32);
            for tick in 0..3600 {
                chase.ghost = Some(track.body(speed * tick as f32 * DT, 0.0, speed, CAR));
                chase.step_alone();
                stuck += i32::from(chase.state.is_stuck());
                backs += i32::from(chase.telemetry(0).gear < 0);
                if tick > 300 {
                    off = off.max((chase.gap() - 5.0 - speed).abs());
                }
            }
            println!("{name} at {speed}: stuck {stuck}, in reverse {backs}, {off:.2} m off");
            if stuck > 0 || backs > 0 || off > 1.5 {
                bad.push((name, speed, stuck, backs, off));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

#[test]
fn is_not_stuck_when_it_starts_on_ice() {
    let car = examples::car().unwrap();
    for (name, desc) in some(&["car", "truck", "sports car", "motorbike"]) {
        for tyres in TyreModelKind::ALL {
            let mut chase = Chase::new((&desc, 0.0), (&car, 0.0), 60.0, tyres, -1e6);
            let mut quarry = chase.body(1);
            chase.without_a_quarry();
            quarry.motion.linear = Vec3::Z * -10.0;
            let mut stuck = 0;
            for _ in 0..900 {
                quarry.motion.position = quarry.motion.position.offset(Vec3::Z * (-10.0 * DT));
                chase.ghost = Some(quarry);
                chase.step_alone();
                stuck += i32::from(chase.state.is_stuck() || chase.telemetry(0).gear < 0);
            }
            println!("{name} {tyres:?}: stuck {stuck}, {:.1} m/s", chase.speed(0));
            assert!(stuck == 0 && chase.speed(0) > 3.0);
        }
    }
}

#[test]
fn stops_before_its_way_ends() {
    let mut bad = Vec::new();
    for tyres in TyreModelKind::ALL {
        for (name, desc) in some(&["car", "truck", "motorbike"]) {
            for goal in [PursuitGoal::Follow, PursuitGoal::GetAhead] {
                for speed in [8.0f32, 15.0] {
                    let track = Track::new(&[(400.0, 0.0)]);
                    let mut chase = alone(&desc, speed, 20.0, tyres);
                    chase.goal = goal;
                    chase.corridor = Track::new(&[(120.0, 0.0)]).way(5.0);
                    let mut furthest = f32::NEG_INFINITY;
                    for tick in 0..1500 {
                        let along = speed * tick as f32 * DT;
                        chase.ghost = Some(track.body(along, 0.0, speed, CAR));
                        chase.step_alone();
                        for [_, z] in corners(&chase.body(0)) {
                            furthest = furthest.max(-z - 120.0);
                        }
                    }
                    println!("{tyres:?} {name} {goal:?} {speed}: {furthest:.2} m past the end");
                    if furthest > 0.0 || furthest < -3.0 || chase.speed(0) > 0.2 {
                        bad.push((tyres, name, goal, speed, furthest));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Another comes the other way at 12 m/s, near to the chaser's line. A dead-centre one is met by
/// nobody where there is no room beside it.
#[test]
fn gets_out_of_the_way_of_what_comes_towards_it() {
    let mut bad = Vec::new();
    for tyres in TyreModelKind::ALL {
        for (name, desc) in some(&["car", "suv", "truck", "motorbike"]) {
            for right in [-1.5f32, -1.0, -0.5, 0.0, 0.5, 1.0, 1.5] {
                for half in [0.0, 5.0, 7.0] {
                    let track = Track::new(&[(900.0, 0.0)]);
                    let mut chase = alone(&desc, 15.0, 30.0, tyres);
                    if half > 0.0 {
                        chase.corridor = track.way(half);
                    }
                    let mut near = f32::INFINITY;
                    let mut wide = 0.0f32;
                    for tick in 0..900 {
                        let now = tick as f32 * DT;
                        chase.ghost = Some(track.body(15.0 * now, 0.0, 15.0, CAR));
                        let mut comes = track.body(150.0 - 12.0 * now, right, 0.0, CAR);
                        comes.motion.linear = Vec3::Z * 12.0;
                        comes.motion.rotation =
                            Quat::from_axis_angle(Vec3::Y, std::f32::consts::PI);
                        chase.neighbours = vec![comes];
                        chase.step_alone();
                        near = near.min(apart(&chase.body(0), &comes));
                        wide = wide.max(track.off(&chase.body(0)));
                    }
                    println!("{tyres:?} {name} {right} way {half}: {near:.2} m, {wide:.1} wide");
                    if near <= 0.0 || half > 0.0 && wide > half {
                        bad.push((tyres, name, right, half, near, wide));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Three that follow, side by side or loose, on a way.
#[test]
fn followers_do_not_touch() {
    let car = examples::car().unwrap();
    let mut bad = Vec::new();
    for half in [4.0f32, 5.0, 6.0] {
        for (k, places) in [
            [[-2.4f32, 25.0f32], [0.0, 25.0], [2.4, 25.0]],
            [[-1.5, 25.0], [1.5, 26.0], [-1.5, 34.0]],
            [[-1.8, 25.0], [1.8, 28.0], [0.0, 33.0]],
        ]
        .into_iter()
        .enumerate()
        {
            for bends in [0.0f32, 1.0 / 80.0, -1.0 / 80.0] {
                let track = Track::new(&[(60.0, 0.0), (200.0, bends), (200.0, 0.0)]);
                let mut chase = alone(&car, 15.0, 300.0, TyreModelKind::Brush);
                chase.corridor = track.way(half);
                let cars = places.map(|[x, z]| chase.joins(&car, x, z, 15.0));
                let mut states = [PursuitState::default(); 3];
                let (mut near, mut wide) = (f32::INFINITY, 0.0f32);
                let mut first = None;
                for tick in 0..1200 {
                    chase.known = Some(track.body(15.0 * tick as f32 * DT, 0.0, 15.0, CAR));
                    let bodies = cars.map(|car| chase.body(car));
                    for a in 0..3 {
                        for b in 0..a {
                            near = near.min(apart(&bodies[a], &bodies[b]));
                            if near <= 0.0 && first.is_none() {
                                let by = bodies[a].motion.linear - bodies[b].motion.linear;
                                first = Some((tick as f32 * DT, by.length()));
                            }
                        }
                        wide = wide.max(track.off(&bodies[a]));
                    }
                    let inputs: Vec<_> = (0..3)
                        .map(|a| {
                            let others: Vec<Body> =
                                (0..3).filter(|b| *b != a).map(|b| bodies[b]).collect();
                            chase.driver_of(cars[a], chase.able, &others, &mut states[a])
                        })
                        .collect();
                    for (car, input) in cars.iter().zip(inputs) {
                        let entity = chase.cars[*car].0;
                        *chase.world.get_mut(entity).unwrap() = input;
                    }
                    chase.world.run_schedule();
                }
                println!("way {half}, start {k}, bend {bends}: nearest {near:.2}, {wide:.1} wide, {first:?}");
                if near <= 0.0 || wide > half {
                    bad.push((half, k, bends, first, wide));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// A wreck on its line, and a quarry that goes straight on, so that nothing leads it round.
#[test]
fn finds_its_own_way_round_a_wreck() {
    let mut bad = Vec::new();
    for tyres in TyreModelKind::ALL {
        for (name, desc) in some(&["car", "truck", "motorbike"]) {
            for right in [-0.6f32, 0.0, 0.6] {
                for half in [0.0, 5.0] {
                    let track = Track::new(&[(900.0, 0.0)]);
                    let mut chase = alone(&desc, 15.0, 28.0, tyres);
                    if half > 0.0 {
                        chase.corridor = track.way(half);
                    }
                    let wreck = track.body(80.0, right, 0.0, CAR);
                    chase.neighbours = vec![wreck];
                    let mut near = f32::INFINITY;
                    for tick in 0..1200 {
                        let along = 15.0 * tick as f32 * DT;
                        chase.ghost = Some(track.body(along, 0.0, 15.0, CAR));
                        chase.step_alone();
                        near = near.min(apart(&chase.body(0), &wreck));
                    }
                    let off = (chase.gap() - 20.0).abs();
                    println!("{tyres:?} {name} {right} way {half}: {near:.2} m from it, {off:.1} m off its gap");
                    if near <= 0.1 || off > 5.0 {
                        bad.push((tyres, name, right, half, near, off));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Out of sight in a bend it goes on round the bend, not straight on: as if it saw it.
#[test]
fn takes_an_unseen_quarry_round_its_bend() {
    let car = examples::car().unwrap();
    let track = Track::new(&[(10.0, 0.0), (220.0, 1.0 / 40.0)]);
    let [seen, unseen] = [false, true].map(|hides| {
        let mut chase = alone(&car, 12.0, 20.0, TyreModelKind::Brush);
        let mut places = Vec::new();
        for tick in 0..600 {
            let since = tick as f32 * DT - 6.0;
            let out = hides && since > 0.0 && since <= 2.8;
            chase.unseen_s = if out { since } else { 0.0 };
            chase.ghost = Some(track.body(12.0 * tick as f32 * DT, 0.0, 12.0, CAR));
            chase.step_alone();
            places.push(chase.at(0));
        }
        places
    });
    let off = seen.iter().zip(&unseen).map(|(a, b)| (*a - *b).length());
    let off = off.fold(0.0, f32::max);
    println!("{off:.2} m from where it would be at most");
    assert!(off < 0.5);
}

/// A gearbox without an automatic: up through the gears, down again, and no hunting.
#[test]
fn shifts_by_hand() {
    let mut car = examples::car().unwrap();
    car.gearbox.as_mut().unwrap().automatic = false;
    let bike = examples::motorbike().unwrap();
    assert!(!bike.gearbox.as_ref().unwrap().automatic);
    for desc in [car, bike] {
        let track = Track::new(&[(1200.0, 0.0)]);
        let mut chase = alone(&desc, 0.0, 30.0, TyreModelKind::Brush);
        let (mut along, mut highest, mut asked) = (0.0f32, 0, [0; 2]);
        for tick in 0..2700 {
            let speed = if tick < 1500 { 25.0 } else { 4.0 };
            along += speed * DT;
            chase.ghost = Some(track.body(along, 0.0, speed, CAR));
            chase.step_alone();
            highest = highest.max(chase.telemetry(0).gear);
            asked[usize::from(tick >= 1500)] +=
                i32::from(chase.last.gear_request != GearRequest::None);
        }
        let ends = chase.telemetry(0).gear;
        println!(
            "{}: up to {highest}, ends in {ends}, asked {asked:?}",
            desc.name
        );
        assert!(highest >= 3 && ends < highest && ends >= 1);
        assert!(asked[0] < 12 && asked[1] < 12);
    }
}

/// With another at its tail and a wall at its nose it stays, and says that it is stuck.
#[test]
fn does_not_back_into_what_is_behind_it() {
    let car = examples::car().unwrap();
    for has_room in [false, true] {
        let mut chase = alone(&car, 0.0, 0.0, TyreModelKind::Brush);
        let track = Track::new(&[(400.0, 0.0)]);
        let half = Vec3::new(10.0, 1.0, 0.5);
        block(
            &mut chase.world,
            pos(0.0, 1.0, -3.0),
            half,
            Quat::IDENTITY,
            0,
        );
        chase.ghost = Some(track.body(60.0, 0.0, 0.0, CAR));
        let behind = if has_room { -30.0 } else { -4.5 };
        chase.neighbours = vec![track.body(behind, 0.0, 0.0, CAR)];
        let (mut stuck, mut backs) = (0, 0);
        for _ in 0..600 {
            chase.step_alone();
            stuck += i32::from(chase.state.is_stuck());
            backs += i32::from(chase.telemetry(0).gear < 0);
        }
        println!("room {has_room}: stuck {stuck}, in reverse {backs}");
        assert!(stuck > 60 && (backs > 0) == has_room);
    }
}

/// Half the share is a gentler driver: slower round a bend, and he brakes earlier.
#[test]
fn uses_the_share_of_the_grip_that_it_is_given() {
    let car = examples::car().unwrap();
    let mut across = Vec::new();
    let mut brakes = Vec::new();
    for share in [0.4, 0.8] {
        // Round a bend, and then to the end of the way.
        let track = Track::new(&[(60.0, 0.0), (90.0, 1.0 / 40.0), (90.0, 0.0)]);
        let mut chase = alone(&car, 18.0, 30.0, TyreModelKind::Brush);
        chase.tuning.share_of_grip = share;
        chase.corridor = track.way(4.5);
        let (mut fast, mut hard, mut speed) = (0.0f32, 0.0f32, 18.0f32);
        for tick in 0..2400 {
            chase.ghost = Some(track.body(20.0 * tick as f32 * DT, 0.0, 20.0, CAR));
            if tick > 480 {
                chase.ghost = Some(track.body(1e3, 0.0, 0.0, CAR));
                chase.goal = PursuitGoal::GetAhead;
            }
            chase.step_alone();
            let motion = chase.body(0).motion;
            if tick < 480 {
                fast = fast.max(motion.angular.y.abs() * chase.speed(0));
            }
            if tick % 60 == 59 {
                hard = hard.max(speed - chase.speed(0));
                speed = chase.speed(0);
            }
        }
        println!("share {share}: {fast:.1} m/s2 across, brakes with {hard:.1}");
        across.push(fast);
        brakes.push(hard);
    }
    assert!(across[0] < 0.75 * across[1] && brakes[0] < 0.75 * brakes[1]);
}

/// Of a way of many points it sees a part at a time, wherever on it it is.
#[test]
fn drives_a_way_of_many_points() {
    let car = examples::car().unwrap();
    let track = Track::new(&[(700.0, 0.0)]);
    let goes_on = Track::new(&[(1200.0, 0.0)]);
    let mut chase = alone(&car, 20.0, 40.0, TyreModelKind::Brush);
    let points = track.0.iter().step_by(2);
    chase.corridor = points
        .map(|([x, z], _)| WayPoint {
            at: pos(*x, 0.0, *z),
            half_width_m: 4.0,
        })
        .collect();
    assert!(chase.corridor.len() > 350);
    let mut slowest = f32::INFINITY;
    for tick in 0..3000 {
        chase.ghost = Some(goes_on.body(20.0 * tick as f32 * DT, 0.0, 20.0, CAR));
        chase.step_alone();
        if chase.at(0).z > -550.0 {
            slowest = slowest.min(chase.speed(0));
        }
    }
    let left = 700.0 + chase.at(0).z;
    println!("never under {slowest:.1} m/s, stands {left:.1} m from the end");
    assert!(slowest > 18.0 && left > 2.1 && left < 5.0 && chase.speed(0) < 0.2);
}

/// Follows until both stand, and then is to get ahead. And from rest, too near to a wreck to simply
/// drive round it: it gets past, or says that it does not.
#[test]
fn gets_out_from_behind_what_stands() {
    let mut bad = Vec::new();
    let car = examples::car().unwrap();
    for (name, desc) in some(&["car", "sports car", "suv", "truck", "motorbike"]) {
        for half in [0.0f32, 5.0, 8.0] {
            let track = Track::new(&[(900.0, 0.0)]);
            let mut chase =
                Chase::new((&desc, 12.0), (&car, 12.0), 25.0, TyreModelKind::Brush, 1e6);
            if half > 0.0 {
                chase.corridor = track.way(half);
            }
            let mut took = f32::INFINITY;
            for tick in 0..2100 {
                let now = tick as f32 * DT;
                if now > 15.0 {
                    chase.goal = PursuitGoal::GetAhead;
                }
                let input = if now < 4.0 {
                    holds(&chase, 12.0, 0.0)
                } else {
                    VehicleInput {
                        brake: 1.0,
                        ..VehicleInput::default()
                    }
                };
                chase.step(input);
                let reach = desc.chassis.half_extents_m[2] + 2.1;
                if chase.at(1).z - chase.at(0).z > reach && took == f32::INFINITY {
                    took = now - 15.0;
                }
            }
            println!(
                "{name} way {half}: in front after {took:.1} s, nearest {:.2}",
                chase.nearest
            );
            if took > 20.0 || chase.nearest <= 0.0 {
                bad.push((name, half, 0.0, took, chase.nearest));
            }
        }
    }
    for (name, desc) in some(&["car", "truck", "motorbike"]) {
        for half in [0.0f32, 5.0, 8.0] {
            for gap in [0.7f32, 1.0, 2.0, 3.0, 5.0, 8.0] {
                for goal in [PursuitGoal::Follow, PursuitGoal::GetAhead] {
                    let behind = desc.chassis.half_extents_m[2] + 2.1 + gap;
                    let track = Track::new(&[(900.0, 0.0)]);
                    let mut chase = alone(&desc, 0.0, behind, TyreModelKind::Brush);
                    chase.goal = goal;
                    if half > 0.0 {
                        chase.corridor = track.way(half);
                    }
                    let wreck = track.body(0.0, 0.0, 0.0, CAR);
                    if goal == PursuitGoal::Follow {
                        chase.neighbours = vec![wreck];
                    }
                    let (mut says, mut near) = (f32::INFINITY, f32::INFINITY);
                    let mut stood = 0.0;
                    for tick in 0..1800 {
                        let now = tick as f32 * DT;
                        chase.ghost = Some(if goal == PursuitGoal::Follow {
                            track.body(20.0 + 10.0 * now, 0.0, 10.0, CAR)
                        } else {
                            wreck
                        });
                        chase.step_alone();
                        // From when it stands.
                        if chase.speed(0) > chase.tuning.stuck_mps {
                            stood = now;
                        }
                        if chase.state.is_stuck() {
                            says = says.min(now - stood);
                        }
                        near = near.min(apart(&chase.body(0), &wreck));
                    }
                    let past = -chase.at(0).z > 4.0;
                    println!("{goal:?} {name} way {half} from {gap} m: past it {past}, stuck after {says:.1} s, {near:.2} m from it");
                    if near <= 0.0 || !past && says > chase.tuning.stuck_s + 1.0 {
                        bad.push((name, half, gap, says, near));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} {bad:#?}", bad.len());
}

/// On a road of two lanes, everybody in his own, it passes when nothing comes.
#[test]
fn does_not_pass_into_what_comes_towards_it() {
    let (mut bad, mut runs, mut passed) = (Vec::new(), 0, 0);
    for (name, desc) in some(&["car", "sports car", "suv", "truck", "motorbike"]) {
        for half in [3.5f32, 4.0] {
            for speed in [10.0f32, 15.0] {
                for k in 0..12 {
                    let starts = 50.0 + 15.0 * k as f32;
                    let track = Track::new(&[(1500.0, 0.0)]);
                    let mut chase = alone(&desc, 12.0, 20.0, TyreModelKind::Brush);
                    chase.goal = PursuitGoal::GetAhead;
                    chase.corridor = track.way(half);
                    let mut near = f32::INFINITY;
                    for tick in 0..1650 {
                        let now = tick as f32 * DT;
                        chase.ghost = Some(track.body(12.0 * now, 0.5 * half, 12.0, CAR));
                        let mut comes = track.body(starts - speed * now, -0.5 * half, 0.0, CAR);
                        comes.motion.linear = Vec3::Z * speed;
                        comes.motion.rotation =
                            Quat::from_axis_angle(Vec3::Y, std::f32::consts::PI);
                        chase.neighbours = vec![comes];
                        chase.step_alone();
                        near = near.min(apart(&chase.body(0), &comes));
                    }
                    runs += 1;
                    let ahead = -chase.at(0).z - 330.0 > 4.0;
                    passed += i32::from(ahead);
                    // In the quarry's lane, not between the two.
                    let lane = chase.at(0).x > 0.25 * half;
                    if near <= 0.0 || chase.nearest <= 0.0 || ahead && !lane {
                        bad.push((
                            name,
                            half,
                            speed,
                            starts,
                            near,
                            chase.nearest,
                            chase.at(0).x,
                        ));
                    }
                }
            }
        }
    }
    println!("{passed} of {runs} in front");
    assert!(bad.is_empty(), "{} {bad:#?}", bad.len());
    assert!(passed >= 200);
}

/// Behind traffic that brakes, on a way too narrow to go round it or just wide enough.
#[test]
fn keeps_its_distance_from_traffic_that_brakes() {
    let mut bad = Vec::new();
    for (name, desc) in wheeled() {
        for half in [2.2f32, 3.0, 3.5] {
            for brakes in [4.0f32, 6.0, 8.0] {
                for from in [15.0f32, 20.0] {
                    let speed = if name == "bicycle" { 6.0 } else { 15.0 };
                    let track = Track::new(&[(900.0, 0.0)]);
                    let mut chase = alone(&desc, speed, from, TyreModelKind::Brush);
                    chase.corridor = track.way(half);
                    let (mut along, mut goes, mut near) = (0.0f32, speed, f32::INFINITY);
                    let mut hit = 0.0f32;
                    for tick in 0..1200 {
                        let now = tick as f32 * DT;
                        if now > 8.0 {
                            goes = (goes - brakes * DT).max(0.0);
                        }
                        along += goes * DT;
                        chase.ghost = Some(track.body(40.0 + speed * now, 0.0, speed, CAR));
                        let other = track.body(along, 0.0, goes, CAR);
                        chase.neighbours = vec![other];
                        chase.step_alone();
                        near = near.min(apart(&chase.body(0), &other));
                        if near <= 0.0 && hit == 0.0 {
                            hit = chase.speed(0) - goes;
                        }
                    }
                    println!("{name} way {half} brakes {brakes} from {from}: {near:.2} m from it");
                    if near <= 0.0 {
                        bad.push((name, half, brakes, from, hit));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} {bad:#?}", bad.len());
}

/// Another crosses its way at 60 m, sooner or later. Some it still hits: a floor, not a promise.
#[test]
fn minds_what_crosses_its_way() {
    let (mut runs, mut hits) = (0, 0);
    for (name, desc) in some(&["car", "truck", "motorbike"]) {
        for half in [0.0f32, 5.0] {
            for speed in [6.0f32, 12.0] {
                for k in 0..12 {
                    let from = speed * (2.0 + 0.6 * k as f32);
                    let track = Track::new(&[(900.0, 0.0)]);
                    let mut chase = alone(&desc, 15.0, 28.0, TyreModelKind::Brush);
                    if half > 0.0 {
                        chase.corridor = track.way(half);
                    }
                    let mut near = f32::INFINITY;
                    for tick in 0..900 {
                        let now = tick as f32 * DT;
                        chase.ghost = Some(track.body(15.0 * now, 0.0, 15.0, CAR));
                        let mut other = track.body(60.0, 0.0, 0.0, CAR);
                        other.motion.position = pos(speed * now - from, 0.6, -60.0);
                        other.motion.linear = Vec3::X * speed;
                        other.motion.rotation =
                            Quat::from_axis_angle(Vec3::Y, -std::f32::consts::FRAC_PI_2);
                        chase.neighbours = vec![other];
                        chase.step_alone();
                        near = near.min(apart(&chase.body(0), &other));
                    }
                    runs += 1;
                    if near <= 0.0 {
                        hits += 1;
                        println!("{name} way {half} at {speed}, {k}: hit");
                    }
                }
            }
        }
    }
    println!("{hits} of {runs} hit");
    assert!(hits <= 10);
}

/// Beside another that comes over to its side, with no room to give, it drops back. So it does beside
/// its quarry, where it gives up a pass because something comes the other way.
#[test]
fn drops_back_where_there_is_no_room_beside() {
    let mut bad = Vec::new();
    for (name, desc) in some(&["car", "suv", "truck", "motorbike"]) {
        for ahead in [1.5f32, 3.0] {
            let track = Track::new(&[(900.0, 0.0)]);
            let mut chase = alone(&desc, 12.0, 0.0, TyreModelKind::Brush);
            chase.corridor = track.way(3.0);
            let mut near = f32::INFINITY;
            for tick in 0..900 {
                let now = tick as f32 * DT;
                let right = 2.4 - 2.4 * ((now - 1.0) / 5.0).clamp(0.0, 1.0);
                let mut other = track.body(ahead + 12.0 * now, right, 12.0, CAR);
                if right > 0.0 && now > 1.0 {
                    other.motion.linear.x = -0.48;
                }
                chase.neighbours = vec![other];
                chase.ghost = Some(track.body(30.0 + 12.0 * now, 0.0, 12.0, CAR));
                chase.step_alone();
                near = near.min(apart(&chase.body(0), &other));
            }
            println!("{name} {ahead} behind: {near:.2} m from it");
            if near <= 0.0 {
                bad.push((name, ahead, near));
            }
        }
        for starts in [40.0f32, 50.0, 60.0, 80.0] {
            let track = Track::new(&[(900.0, 0.0)]);
            let mut chase = alone(&desc, 12.0, 0.0, TyreModelKind::Brush);
            chase.goal = PursuitGoal::GetAhead;
            chase.corridor = track.way(3.5);
            let mut near = f32::INFINITY;
            for tick in 0..900 {
                let now = tick as f32 * DT;
                chase.ghost = Some(track.body(2.0 + 12.0 * now, 2.4, 12.0, CAR));
                let mut comes = track.body(starts - 12.0 * now, -2.5, 0.0, CAR);
                comes.motion.linear = Vec3::Z * 12.0;
                chase.neighbours = vec![comes];
                chase.step_alone();
                near = near.min(apart(&chase.body(0), &comes));
            }
            println!(
                "{name} {starts}: {near:.2} m, {:.2} from the quarry",
                chase.nearest
            );
            if near <= 0.0 || chase.nearest <= 0.1 {
                bad.push((name, starts, near.min(chase.nearest)));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
