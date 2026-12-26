//! What a chaser's driver could not do at first (VEH-30): traffic that crosses, a way that narrows,
//! fast passes, one that comes where there is no other lane, and following from beside the quarry.
//! What is chased and what is met goes as it is told.

#[path = "support/chase.rs"]
mod chase;
mod support;

use chase::*;
use euc_math::{Quat, Vec3};
use euc_vehicles::{examples, Body, PursuitGoal, TyreModelKind, VehicleDesc, WayPoint};
use support::DT;

const CAR: [f32; 3] = [0.9, 0.5, 2.1];

fn some(names: &[&'static str]) -> Vec<(&'static str, VehicleDesc)> {
    let desc = |name: &str| match name {
        "car" => examples::car(),
        "sports car" => examples::sports_car(),
        "suv" => examples::suv(),
        "truck" => examples::truck(),
        _ => examples::motorbike(),
    };
    let all = names.iter().map(|name| (*name, desc(name).unwrap()));
    all.collect()
}

/// Runs them all, four at a time.
fn each<C: Sync, T: Send>(cases: &[C], run: impl Fn(&C) -> T + Sync) -> Vec<T> {
    let mut found = Vec::new();
    for four in cases.chunks(4) {
        std::thread::scope(|scope| {
            let run = &run;
            let threads: Vec<_> = four.iter().map(|c| scope.spawn(move || run(c))).collect();
            found.extend(threads.into_iter().map(|t| t.join().unwrap()));
        });
    }
    found
}

/// A chaser that goes at `speed`, alone, with its middle `x` to the right and `behind` the origin.
fn alone(desc: &VehicleDesc, speed: f32, x: f32, behind: f32) -> Chase {
    let car = examples::car().unwrap();
    let brush = TyreModelKind::Brush;
    let mut chase = Chase::new((desc, speed), (&car, 0.0), 300.0, brush, 1e6);
    chase.without_a_quarry();
    chase.widens();
    let joined = chase.joins(desc, x, behind, speed);
    let first = chase.cars[0].0;
    chase.world.despawn(first).unwrap();
    chase.cars.swap(0, joined);
    chase
}

fn count(all: impl IntoIterator<Item = bool>) -> usize {
    all.into_iter().filter(|is| *is).count()
}

/// Another crosses at 60 m, sooner or later: about when the chaser gets there.
#[test]
fn lets_pass_what_crosses_its_way() {
    let mut cases = Vec::new();
    for (name, desc) in some(&["car", "sports car", "suv", "truck", "motorbike"]) {
        for half in [None, Some(5.0f32)] {
            for own in [10.0f32, 15.0, 20.0] {
                for speed in [4.0f32, 8.0, 12.0, 16.0] {
                    cases.extend((0..8).map(|k| (name, desc.clone(), half, own, speed, k)));
                }
            }
        }
    }
    let found = each(&cases, |(_, desc, half, own, speed, k)| {
        let track = Track::new(&[(900.0, 0.0)]);
        let mut chase = alone(desc, *own, 0.0, 28.0);
        if let Some(half) = half {
            chase.corridor = track.way(*half);
        }
        let from = speed * (88.0 / own - 2.5 + 0.7 * *k as f32);
        for tick in 0..1800 {
            let now = tick as f32 * DT;
            chase.ghost = Some(track.body(own * now, 0.0, *own, CAR));
            let mut other = track.body(60.0, 0.0, 0.0, CAR);
            other.motion.position = pos(speed * now - from, 0.6, -60.0);
            other.motion.linear = Vec3::X * *speed;
            other.motion.rotation = Quat::from_axis_angle(Vec3::Y, -std::f32::consts::FRAC_PI_2);
            chase.neighbours = vec![other];
            chase.step_alone();
            if apart(&chase.body(0), &other) <= 0.0 {
                return (true, 0.0);
            }
        }
        (false, chase.gap() - asked_at(*own))
    });
    for ((name, _, half, own, speed, k), (hit, off)) in cases.iter().zip(&found) {
        if *hit || off.abs() > 5.0 && *own < 20.0 {
            println!("  {name} at {own}, way {half:?}, crosser at {speed}, {k}: {hit}, {off:.1} m");
        }
    }
    let hits = count(found.iter().map(|(hit, _)| *hit));
    let slow = || cases.iter().zip(&found).filter(|(case, _)| case.3 < 20.0);
    let back = count(slow().map(|(_, (hit, off))| !hit && off.abs() < 5.0));
    let of = slow().count();
    println!(
        "{hits} of {} hit it, {back} of {of} are back at the gap",
        cases.len()
    );
    assert!(hits == 0 && back * 100 >= of * 95);
}

fn asked_at(speed: f32) -> f32 {
    5.0 + speed
}

/// A way 10 m wide that narrows to 4 or 5 m over 15 m, somewhere in the pass.
#[test]
fn does_not_pass_where_its_way_narrows() {
    let mut cases = Vec::new();
    for (name, desc) in some(&["car", "sports car", "truck", "motorbike"]) {
        for speed in [8.0f32, 12.0, 15.0] {
            for to in [2.0f32, 2.5] {
                let at = (0..12).map(|k| 20.0 + 15.0 * k as f32);
                cases.extend(at.map(|at| (name, desc.clone(), speed, to, at)));
            }
        }
    }
    let found = each(&cases, |(_, desc, speed, to, at)| {
        let track = Track::new(&[(900.0, 0.0)]);
        let mut chase = alone(desc, *speed, 0.0, 20.0);
        chase.goal = PursuitGoal::GetAhead;
        let half = |ahead: f32| 5.0 + (to - 5.0) * ((ahead - at) / 15.0).clamp(0.0, 1.0);
        let points = track.0.iter().step_by(5);
        let points = points.map(|([x, z], _)| WayPoint {
            at: pos(*x, 0.0, *z),
            half_width_m: half(-z),
        });
        chase.corridor = points.collect();
        let mut over = f32::NEG_INFINITY;
        for tick in 0..1500 {
            chase.ghost = Some(track.body(speed * tick as f32 * DT, 0.0, *speed, CAR));
            chase.step_alone();
            for [x, z] in corners(&chase.body(0)) {
                over = over.max(x.abs() - half(-z));
            }
        }
        (chase.nearest <= 0.0, over, is_in_front(&chase))
    });
    for ((name, _, speed, to, at), (hit, over, _)) in cases.iter().zip(&found) {
        if *hit || *over > 0.0 {
            println!("  {name} at {speed}, to {to} at {at}: hit {hit}, {over:.2} m over");
        }
    }
    let hits = count(found.iter().map(|(hit, ..)| *hit));
    let off = count(found.iter().map(|(_, over, _)| *over > 0.0));
    let front = count(found.iter().map(|(.., front)| *front));
    println!(
        "{} runs: {hits} hit, {off} off the way, {front} in front",
        cases.len()
    );
    assert!(hits == 0 && off == 0 && front >= 100);
}

fn is_in_front(chase: &Chase) -> bool {
    let to = chase.body(0).motion.position;
    to.relative_to(chase.quarry().motion.position).z < 0.0
}

/// To 25 m/s, on ways 7 to 10 m wide and on open ground, by a quarry that weaves.
#[test]
fn passes_fast_and_one_that_weaves() {
    let mut cases = Vec::new();
    for (name, desc) in some(&["car", "sports car", "suv", "motorbike"]) {
        for speed in [12.0f32, 20.0, 25.0] {
            for half in [None, Some(3.5f32), Some(4.0), Some(5.0)] {
                for (by, over_s) in [
                    (0.0f32, 3.0f32),
                    (0.5, 3.0),
                    (0.5, 5.0),
                    (1.0, 3.0),
                    (1.0, 5.0),
                    (1.5, 3.0),
                    (1.5, 5.0),
                ] {
                    cases.push((name, desc.clone(), speed, half, by, over_s));
                }
            }
        }
    }
    let found = each(&cases, |(_, desc, speed, half, by, over_s)| {
        let track = Track::new(&[(2100.0, 0.0)]);
        let mut chase = alone(desc, *speed, 0.0, 20.0);
        chase.goal = PursuitGoal::GetAhead;
        if let Some(half) = half {
            chase.corridor = track.way(*half);
        }
        let (mut wide, mut front) = (0.0f32, false);
        let turns = std::f32::consts::TAU / over_s;
        for tick in 0..1800 {
            let now = tick as f32 * DT;
            let (sin, cos) = (turns * now).sin_cos();
            let mut quarry = track.body(speed * now, by * sin, *speed, CAR);
            quarry.motion.linear.x = by * turns * cos;
            let heads = quarry.motion.linear.x.atan2(*speed);
            quarry.motion.rotation = Quat::from_axis_angle(Vec3::Y, -heads);
            quarry.motion.angular.y = by * turns * turns * sin / speed;
            chase.ghost = Some(quarry);
            chase.step_alone();
            wide = wide.max(track.off(&chase.body(0)));
            front |= -chase.at(0).z > speed * now + 4.5;
        }
        (
            chase.nearest <= 0.0,
            half.is_some_and(|half| wide > half),
            front,
            wide,
        )
    });
    for wilder in [false, true] {
        let some = || {
            let all = cases.iter().zip(&found);
            all.filter(|(case, _)| (case.4 > 1.0) == wilder)
        };
        for ((name, _, speed, half, by, over_s), (hit, off, _, wide)) in some() {
            if *hit || *off {
                println!(
                    "  {name} at {speed}, way {half:?}, {by} over {over_s}: hit {hit}, {wide:.1}"
                );
            }
        }
        let hits = count(some().map(|(_, (hit, ..))| *hit));
        let off = count(some().map(|(_, (_, off, ..))| *off));
        let front = count(some().map(|(_, (_, _, front, _))| *front));
        let of = some().count();
        println!("wilder {wilder}, {of} runs: {hits} hit, {off} off the way, {front} in front");
        // By 1.5 m to each side it is reported.
        assert!(wilder || off == 0 && hits <= 2 && front >= 120);
    }
}

/// One comes at 12 m/s and there is no room for two: it stands before they meet, and says so.
#[test]
fn stands_for_what_comes_where_there_is_no_other_lane() {
    let mut cases = Vec::new();
    for (name, desc) in some(&["car", "suv", "truck", "motorbike"]) {
        for half in [1.8f32, 2.0, 3.0] {
            if name == "motorbike" && half > 2.0 {
                continue;
            }
            for own in [10.0f32, 15.0] {
                cases.extend([false, true].map(|brakes| (name, desc.clone(), half, own, brakes)));
            }
        }
    }
    let found = each(&cases, |(_, desc, half, own, brakes)| {
        let track = Track::new(&[(900.0, 0.0)]);
        let mut chase = alone(desc, *own, 0.0, 30.0);
        chase.corridor = track.way(*half);
        let (mut at, mut speed, mut stuck) = (170.0f32, 12.0f32, false);
        for tick in 0..1200 {
            chase.ghost = Some(track.body(own * tick as f32 * DT, 0.0, *own, CAR));
            if *brakes && at + chase.at(0).z < 50.0 {
                speed = (speed - 4.0 * DT).max(0.0);
            }
            at -= speed * DT;
            let mut other: Body = track.body(at, 0.0, 0.0, CAR);
            other.motion.linear = Vec3::Z * speed;
            other.motion.rotation = Quat::from_axis_angle(Vec3::Y, std::f32::consts::PI);
            chase.neighbours = vec![other];
            let before = chase.speed(0);
            chase.step_alone();
            stuck |= chase.state.is_stuck();
            if apart(&chase.body(0), &other) <= 0.0 {
                return (Some(before), stuck);
            }
        }
        (None, stuck)
    });
    let mut bad = Vec::new();
    for ((name, _, half, own, brakes), (hit, stuck)) in cases.iter().zip(&found) {
        println!("{name} at {own}, way {half}, brakes {brakes}: hit at {hit:.1?}, stuck {stuck}");
        let good = if *brakes {
            hit.is_none() && *stuck
        } else {
            hit.is_none_or(|speed| speed <= 1.0)
        };
        if !good {
            bad.push((name, half, own, brakes));
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

/// Told to follow while it is beside the quarry or in front of it.
#[test]
fn falls_in_from_beside_and_in_front() {
    let mut cases = Vec::new();
    for (name, desc) in some(&["car", "sports car", "suv", "truck", "motorbike"]) {
        for speed in [8.0f32, 15.0, 25.0] {
            if name == "truck" && speed > 15.0 {
                continue;
            }
            for half in [None, Some(5.0f32)] {
                for place in [
                    (2.6f32, -3.0f32),
                    (2.6, 0.0),
                    (2.6, 3.0),
                    (-2.6, -3.0),
                    (-2.6, 0.0),
                    (-2.6, 3.0),
                    (3.5, 0.0),
                    (2.6, 10.0),
                    (0.0, 9.0),
                    (0.0, 15.0),
                    (0.0, 25.0),
                ] {
                    cases.push((name, desc.clone(), speed, half, place, 0.0));
                }
            }
        }
    }
    // In front of it in its lane, where only the other lane has room to let it past.
    let (name, car) = some(&["car"]).remove(0);
    for half in [3.5f32, 4.0, 5.0] {
        for lane in [-0.5 * half, 0.5 * half] {
            for ahead in [10.0, 20.0] {
                for aside in [-0.1, 0.0, 0.1] {
                    let place = (lane + aside, ahead);
                    cases.push((name, car.clone(), 15.0, Some(half), place, lane));
                }
            }
        }
    }
    let found = each(&cases, |(_, desc, speed, half, (x, ahead), lane)| {
        let track = Track::new(&[(1500.0, 0.0)]);
        let mut chase = alone(desc, *speed, *x, -ahead);
        if let Some(half) = half {
            chase.corridor = track.way(*half);
        }
        let (mut wide, mut took) = (0.0f32, None);
        for tick in 0..2400 {
            let now = tick as f32 * DT;
            chase.ghost = Some(track.body(speed * now, *lane, *speed, CAR));
            chase.step_alone();
            wide = wide.max(track.off(&chase.body(0)));
            let good = !is_in_front(&chase) && (chase.gap() - asked_at(*speed)).abs() < 3.0;
            took = if good { took.or(Some(now)) } else { None };
        }
        (
            chase.nearest <= 0.0,
            half.is_some_and(|half| wide > half),
            took,
        )
    });
    let mut bad = 0;
    for ((name, _, speed, half, place, lane), (hit, off, took)) in cases.iter().zip(&found) {
        let most = if *name == "truck" { 40.0 } else { 25.0 };
        if *hit || *off || took.is_none_or(|took| took > most) {
            println!("  {name} at {speed}, way {half:?}, lane {lane}, from {place:?}: {hit}, {off}, {took:.1?}");
            bad += 1;
        }
    }
    let hits = count(found.iter().map(|(hit, ..)| *hit));
    println!("{} runs: {hits} hit, {bad} not as asked", cases.len());
    assert_eq!(bad, 0);
}
