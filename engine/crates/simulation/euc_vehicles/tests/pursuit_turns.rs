//! A chaser whose way was turned about comes round on it (VEH-31).

#[path = "support/chase.rs"]
mod chase;
mod support;

use chase::*;
use euc_math::{Quat, Vec3};
use euc_vehicles::{Body, Neighbour, PursuitGoal, PursuitState};
use support::DT;

const CAR: [f32; 3] = [0.9, 0.5, 2.1];

/// The quarry drives back past it, on a way that is given in the other order.
#[test]
fn comes_round_alone() {
    let mut cases = Vec::new();
    for (name, desc) in some(&["car", "suv", "truck", "motorbike"]) {
        for half in [3.5f32, 5.0, 7.0] {
            if name == "truck" && half < 5.0 {
                continue;
            }
            cases.extend([0.0f32, 8.0, 15.0].map(|speed| (name, desc.clone(), half, speed)));
        }
    }
    let found = each(&cases, |(_, desc, half, speed)| {
        let track = Track::new(&[(900.0, 0.0)]);
        let mut chase = alone(desc, *speed, 0.5 * half, -200.0);
        chase.corridor = track.way(*half);
        chase.corridor.reverse();
        let (mut wide, mut took, mut stuck) = (0.0f32, None, false);
        for tick in 0..1800 {
            let now = tick as f32 * DT;
            let mut quarry = track.body(190.0 - 10.0 * now, 0.0, 0.0, CAR);
            quarry.motion.linear = Vec3::Z * 10.0;
            quarry.motion.rotation = Quat::from_axis_angle(Vec3::Y, std::f32::consts::PI);
            chase.ghost = Some(quarry);
            chase.step_alone();
            stuck |= chase.state.is_stuck();
            let body = chase.body(0);
            wide = wide.max(track.off(&body));
            let nose = body.motion.rotation.rotate(-Vec3::Z);
            if nose.z > 0.95 {
                took = took.or(Some(now));
            }
        }
        (wide - half, took, lying(&chase) || stuck, chase.gap())
    });
    let mut bad = 0;
    for ((name, _, half, speed), (off, took, lies, gap)) in cases.iter().zip(&found) {
        println!("{name}, way {half}, from {speed}: {off:.2} m past the edge, round after {took:.1?}, stuck or lying {lies}, gap {gap:.1}");
        let most = if *name == "truck" { 25.0 } else { 15.0 };
        bad += usize::from(*off > 0.0 || *lies || took.is_none_or(|took| took > most));
    }
    assert_eq!(bad, 0);
}

/// The way bends by 1 in 40 m to either side, and its nose points anywhere.
#[test]
fn comes_round_in_a_bend_from_any_heading() {
    let mut cases = Vec::new();
    for (name, desc) in some(&["car", "suv", "truck", "motorbike"]) {
        let half = if name == "truck" { 6.0f32 } else { 4.0 };
        for bend in [-1.0f32 / 40.0, 1.0 / 40.0] {
            for right in [-1.5f32, 0.0, 1.5] {
                // At right angles to a way it stands within, but for the truck, that is too long for it.
                for degrees in [100.0f32, 140.0, 180.0, 220.0, 260.0] {
                    cases.push((name, desc.clone(), half, bend, right, degrees.to_radians()));
                }
            }
        }
    }
    let found = each(&cases, |(_, desc, half, bend, right, heading)| {
        // It stands at the origin with its nose to the north, and the way is laid under it.
        let mut track = Track::new(&[(100.0, *bend), (400.0, 0.0)]);
        let (at, was) = track.0[150];
        let (sin, cos) = (heading - was).sin_cos();
        let beside = [right * heading.cos(), right * heading.sin()];
        for (point, turned) in &mut track.0 {
            let [x, z] = [point[0] - at[0], point[1] - at[1]];
            *point = [x * cos - z * sin - beside[0], x * sin + z * cos - beside[1]];
            *turned += heading - was;
        }
        let mut chase = alone(desc, 0.0, 0.0, 0.0);
        chase.corridor = track.way(*half);
        let begins = track.off(&chase.body(0));
        let (mut wide, mut took) = (0.0f32, None);
        for tick in 0..1800 {
            let now = tick as f32 * DT;
            let quarry: Body = track.body(90.0 + 8.0 * now, 0.0, 8.0, CAR);
            chase.ghost = Some(quarry);
            chase.step_alone();
            let body = chase.body(0);
            wide = wide.max(track.off(&body));
            // The middle of the way that is nearest, and which way it goes there.
            let at = chase.at(0);
            let far = |point: &[f32; 2]| (point[0] - at.x).hypot(point[1] - at.z);
            let near = track
                .0
                .iter()
                .min_by(|a, b| far(&a.0).total_cmp(&far(&b.0)));
            let (sin, cos) = near.unwrap().1.sin_cos();
            let nose = body.motion.rotation.rotate(-Vec3::Z);
            if nose.dot(Vec3::new(sin, 0.0, -cos)) > 0.95 && chase.speed(0) > 3.0 {
                took = took.or(Some(now));
            }
        }
        (wide - half.max(begins), took)
    });
    let mut bad = 0;
    for ((name, _, half, bend, right, heading), (off, took)) in cases.iter().zip(&found) {
        if *off > 0.01 || took.is_none() {
            println!("{name}, way {half}, bend {bend}, {right} aside, {:.0} degrees: {off:.2} m past the edge, there after {took:.1?}", heading.to_degrees());
            bad += 1;
        }
    }
    println!("{bad} of {}", cases.len());
    assert_eq!(bad, 0);
}

/// The way that it is given begins where it is, or a little behind it.
#[test]
fn comes_round_where_the_way_begins() {
    let mut cases = Vec::new();
    for (name, desc) in some(&["car", "truck", "motorbike"]) {
        for behind in [0usize, 10] {
            cases.extend([0.0f32, 15.0].map(|speed| (name, desc.clone(), behind, speed)));
        }
    }
    let found = each(&cases, |(_, desc, behind, speed)| {
        let track = Track::new(&[(900.0, 0.0)]);
        let mut chase = alone(desc, *speed, 2.5, -200.0);
        chase.corridor = track.way(5.0);
        chase.corridor.reverse();
        // The part that it has yet to go, seen from its side.
        let ahead = |point: &euc_vehicles::WayPoint| point.at.0.z >= -200.0 - *behind as f64;
        chase.corridor.retain(ahead);
        let (mut wide, mut took) = (0.0f32, None);
        for tick in 0..1800 {
            let now = tick as f32 * DT;
            let mut quarry = track.body(190.0 - 10.0 * now, 0.0, 0.0, CAR);
            quarry.motion.linear = Vec3::Z * 10.0;
            chase.ghost = Some(quarry);
            chase.step_alone();
            wide = wide.max(track.off(&chase.body(0)));
            if chase.body(0).motion.rotation.rotate(-Vec3::Z).z > 0.95 {
                took = took.or(Some(now));
            }
        }
        (wide - 5.0, took)
    });
    let mut bad = 0;
    for ((name, _, behind, speed), (off, took)) in cases.iter().zip(&found) {
        println!("{name}, from {speed}, the way begins {behind} m behind: {off:.2} m past the edge, round after {took:.1?}");
        let most = if *name == "truck" { 26.0 } else { 15.0 };
        bad += usize::from(*off > 0.0 || took.is_none_or(|took| took > most));
    }
    assert_eq!(bad, 0);
}

/// Two beside each other, where the way begins where they are, or further behind them. What becomes of
/// one pair hangs on centimetres, so many are counted. reviews/veh34-ruling.md
#[test]
fn two_come_round_where_the_way_begins() {
    let mut cases = Vec::new();
    for (name, desc) in some(&["car", "suv", "motorbike"]) {
        for behind in [0usize, 60] {
            for speed in [0.0f32, 4.0, 8.0] {
                // How far the second is behind the first.
                let later = (0..20).map(|k| 0.05 + 0.2 * k as f32);
                cases.extend(later.map(|later| (name, desc.clone(), behind, speed, later)));
            }
        }
    }
    let found = each(&cases, |(_, desc, behind, speed, later)| {
        let track = Track::new(&[(900.0, 0.0)]);
        let mut chase = alone(desc, *speed, 2.0, -200.0);
        let cars = [0, chase.joins(desc, -2.0, -200.0 + later, *speed)];
        chase.corridor = track.way(5.0);
        chase.corridor.reverse();
        let begins = -200.0 - *behind as f32;
        chase
            .corridor
            .retain(|point| point.at.0.z >= f64::from(begins));
        let mut states = [PursuitState::default(); 2];
        // How far a corner gets off its side, and off its beginning.
        let (mut wide, mut before, mut took) = (0.0f32, 0.0f32, [None; 2]);
        for tick in 0..2700 {
            let now = tick as f32 * DT;
            let mut quarry = track.body(190.0 - 10.0 * now, 0.0, 0.0, CAR);
            quarry.motion.linear = Vec3::Z * 10.0;
            chase.known = Some(quarry);
            let bodies = cars.map(|car| chase.body(car));
            for k in 0..2 {
                let other = [Neighbour::from(bodies[1 - k])];
                let goal = PursuitGoal::Follow;
                let input = chase.driver_for(cars[k], chase.able, goal, &other, &mut states[k]);
                *chase.world.get_mut(chase.cars[cars[k]].0).unwrap() = input;
            }
            chase.world.run_schedule();
            for k in 0..2 {
                let body = chase.body(cars[k]);
                let nose = body.motion.rotation.rotate(-Vec3::Z).z;
                let long = body.half_extents_m[2] * nose.abs();
                let at = body.motion.position.0.z as f32;
                (wide, before) = (wide.max(track.off(&body)), before.max(begins - (at - long)));
                if nose > 0.95 {
                    took[k] = took[k].or(Some(now));
                }
            }
            if took
                .iter()
                .all(|took| took.is_some_and(|took| took < now - 3.0))
            {
                break;
            }
        }
        (wide - 5.0, before, took)
    });
    let mut bad = 0;
    for (cases, found) in cases.chunks(60).zip(found.chunks(60)) {
        let (name, _, behind, ..) = &cases[0];
        let (mut never, mut late, mut wide, mut early) = (0, 0, 0, 0.0f32);
        for (off, before, took) in found {
            let took = took.map(|took| took.unwrap_or(f32::INFINITY));
            let took = took[0].max(took[1]);
            never += usize::from(took.is_infinite());
            late += usize::from(took > 30.0);
            wide += usize::from(*off > 1.0);
            early = early.max(*before);
        }
        println!(
            "{name}, the way begins {behind} m behind, of {}: {never} never both round, {late} not \
             in 30 s, {wide} over 1 m past the edge; {early:.1} m before it begins",
            cases.len()
        );
        // A motorbike cannot back: one of the two waits. reviews/veh35-ruling.md
        bad += usize::from(match *name {
            "motorbike" => never > 4,
            _ => never > 1 || late > 6 || wide > 4,
        });
        bad += usize::from(early > if *behind == 0 { 15.0 } else { 1.0 });
    }
    assert_eq!(bad, 0);
}

/// Shut in at both ends, whether it is told of it or not, it says that it is stuck.
#[test]
fn says_that_it_is_shut_in() {
    let track = Track::new(&[(900.0, 0.0)]);
    let mut cases = Vec::new();
    for (name, desc) in some(&["car", "truck", "motorbike"]) {
        cases.extend([true, false].map(|told| (name, desc.clone(), told)));
    }
    let found = each(&cases, |(_, desc, told)| {
        let mut chase = alone(desc, 0.0, 0.0, -200.0);
        chase.corridor = track.way(5.0);
        chase.corridor.reverse();
        let long = desc.chassis.half_extents_m[2] + 1.0;
        for ahead in [200.0 - long - 1.0, 200.0 + long + 1.0] {
            let wall = [5.0, 1.0, 1.0];
            if *told {
                chase.neighbours.push(track.body(ahead, 0.0, 0.0, wall));
            }
            let at = pos(0.0, 1.0, -ahead);
            block(
                &mut chase.world,
                at,
                Vec3::new(5.0, 1.0, 1.0),
                Quat::IDENTITY,
                0,
            );
        }
        chase.ghost = Some(track.body(100.0, 0.0, 0.0, CAR));
        let (mut since, mut held) = (None, 0);
        for tick in 0..2400 {
            chase.step_alone();
            if chase.state.is_stuck() {
                since = since.or(Some(tick as f32 * DT));
                held += 1;
            }
        }
        (since, held as f32 * DT)
    });
    let mut bad = 0;
    for ((name, _, told), (since, held)) in cases.iter().zip(&found) {
        println!("{name}, told {told}: stuck after {since:.1?}, for {held:.1} s");
        bad += usize::from(since.is_none_or(|since| since > 20.0) || *held < 15.0);
    }
    assert_eq!(bad, 0);
}

/// A two-wheeler cannot back: it stands before what is ahead of it, and says so.
#[test]
fn a_two_wheeler_stands_before_what_is_ahead() {
    let track = Track::new(&[(900.0, 0.0)]);
    let (_, bike) = some(&["motorbike"]).remove(0);
    let mut cases = Vec::new();
    for speed in [0.0f32, 5.0] {
        for gap in [2.0f32, 2.5, 3.5, 5.0, 7.0] {
            cases.extend([CAR, [5.0, 1.0, 1.0]].map(|half| (speed, gap, half)));
        }
    }
    let found = each(&cases, |(speed, gap, half)| {
        let mut chase = alone(&bike, *speed, 0.0, -200.0);
        chase.corridor = track.way(3.5);
        chase.corridor.reverse();
        let ahead = 200.0 + bike.chassis.half_extents_m[2] + gap + half[2];
        let stands = track.body(ahead, 0.0, 0.0, *half);
        chase.neighbours = vec![stands];
        // Before that it has no body, and no speed to go by.
        chase.world.run_schedule();
        let (mut nearest, mut took, mut stuck) = (f32::INFINITY, None, false);
        for tick in 0..1200 {
            let now = tick as f32 * DT;
            let mut quarry = track.body(190.0 - 10.0 * now, 0.0, 0.0, CAR);
            quarry.motion.linear = Vec3::Z * 10.0;
            chase.ghost = Some(quarry);
            chase.step_alone();
            nearest = nearest.min(apart(&chase.body(0), &stands));
            stuck = chase.state.is_stuck() && chase.speed(0) < 0.1;
            if chase.body(0).motion.rotation.rotate(-Vec3::Z).z > 0.95 {
                took = took.or(Some(now));
            }
        }
        (nearest, took, stuck)
    });
    let mut bad = 0;
    for ((speed, gap, half), (nearest, took, stuck)) in cases.iter().zip(&found) {
        println!("from {speed}, {half:?} at {gap} m: {nearest:.2} m, round after {took:.1?}, stuck {stuck}");
        bad += usize::from(*nearest <= 0.0 || took.is_none() && !stuck);
    }
    assert_eq!(bad, 0);
}

/// A way too narrow for it to come round on: it leaves it by no more than it must.
#[test]
fn comes_round_where_the_way_is_too_narrow() {
    for (name, desc) in some(&["car", "truck", "motorbike"]) {
        let [x, _, z] = desc.chassis.half_extents_m;
        let half = if name == "motorbike" { 2.0 } else { 0.8 * z };
        let track = Track::new(&[(900.0, 0.0)]);
        let mut chase = alone(&desc, 5.0, 0.0, -200.0);
        chase.corridor = track.way(half);
        chase.corridor.reverse();
        let (mut wide, mut took) = (0.0f32, None);
        for tick in 0..2400 {
            let now = tick as f32 * DT;
            let mut quarry = track.body(190.0 - 10.0 * now, 0.0, 0.0, CAR);
            quarry.motion.linear = Vec3::Z * 10.0;
            chase.ghost = Some(quarry);
            chase.step_alone();
            wide = wide.max(track.off(&chase.body(0)));
            if chase.body(0).motion.rotation.rotate(-Vec3::Z).z > 0.95 {
                took = took.or(Some(now));
            }
        }
        println!("{name}, way {half}: {wide:.2} from its middle, round after {took:.1?}");
        let least = if name == "motorbike" {
            4.6
        } else {
            x.hypot(z) + 0.5
        };
        assert!(wide < least && took.is_some());
    }
}

/// Something stands where it would turn: a wreck that it is told of, or a wall that it is not.
#[test]
fn comes_round_beside_what_stands_there() {
    let track = Track::new(&[(900.0, 0.0)]);
    let (_, car) = some(&["car"]).remove(0);
    // Ahead of it to the left, and close beside it.
    for (right, ahead, told) in [
        (-2.5f32, 206.0f32, true),
        (0.05, 201.0, true),
        (-2.5, 206.0, false),
    ] {
        let mut chase = alone(&car, 0.0, 2.0, -200.0);
        chase.corridor = track.way(5.0);
        chase.corridor.reverse();
        let wreck = track.body(ahead, right, 0.0, CAR);
        if told {
            chase.neighbours = vec![wreck];
        } else {
            let [x, _, z] = CAR;
            let half = Vec3::new(x, 1.0, z);
            block(
                &mut chase.world,
                pos(right, 1.0, -ahead),
                half,
                Quat::IDENTITY,
                0,
            );
        }
        let (mut nearest, mut took) = (f32::INFINITY, None);
        for tick in 0..1200 {
            let now = tick as f32 * DT;
            let mut quarry = track.body(190.0 - 10.0 * now, 4.0, 0.0, CAR);
            quarry.motion.linear = Vec3::Z * 10.0;
            chase.ghost = Some(quarry);
            chase.step_alone();
            let gap = apart(&chase.body(0), &wreck);
            nearest = nearest.min(gap);
            if chase.body(0).motion.rotation.rotate(-Vec3::Z).z > 0.95 {
                took = took.or(Some(now));
            }
        }
        println!(
            "one stands at {right}, {ahead}, told {told}: {nearest:.2} m, round after {took:.1?}"
        );
        assert!((nearest > 0.0 || !told) && took.is_some());
    }
}

/// It cannot tell what stands askew beside it from another that turns: it goes over the edge a little
/// for either. reviews/veh34-ruling.md
#[test]
fn goes_a_little_over_the_edge_beside_what_stands_askew() {
    let track = Track::new(&[(900.0, 0.0)]);
    let (_, car) = some(&["car"]).remove(0);
    let mut cases = Vec::new();
    for half in [4.0f32, 5.0] {
        for degrees in (1..=11).map(|k| 15.0 * k as f32) {
            cases.extend([-1.0f32, -0.2, 0.5, 1.2, 2.0].map(|ahead| (half, degrees, ahead)));
        }
    }
    let found = each(&cases, |(half, degrees, ahead)| {
        let mut chase = alone(&car, 0.0, half - 1.2, -200.0);
        chase.corridor = track.way(*half);
        chase.corridor.reverse();
        let mut wreck = track.body(200.0 + ahead, -1.9, 0.0, CAR);
        wreck.motion.rotation = Quat::from_axis_angle(Vec3::Y, degrees.to_radians());
        chase.neighbours = vec![wreck];
        let (mut nearest, mut wide, mut took) = (f32::INFINITY, 0.0f32, None);
        // Whether it touched as it turned, and how fast it was at most as it did after that.
        let (mut brushes, mut nudges) = (false, 0.0f32);
        for tick in 0..1800 {
            let now = tick as f32 * DT;
            let mut quarry = track.body(190.0 - 10.0 * now, 0.0, 0.0, CAR);
            quarry.motion.linear = Vec3::Z * 10.0;
            chase.ghost = Some(quarry);
            chase.step_alone();
            let gap = apart(&chase.body(0), &wreck);
            nearest = nearest.min(gap);
            wide = wide.max(track.off(&chase.body(0)));
            if chase.body(0).motion.rotation.rotate(-Vec3::Z).z > 0.95 {
                took = took.or(Some(now));
            }
            if gap <= 0.0 && took.is_none() {
                brushes = true;
            } else if gap <= 0.0 {
                nudges = nudges.max(chase.speed(0));
            }
        }
        (nearest, wide - half, took, brushes, nudges)
    });
    for half in [4.0f32, 5.0] {
        let (mut brushed, mut nudged, mut wide, mut never) = (0, 0, 0, 0);
        let (mut fastest, mut most) = (0.0f32, f32::NEG_INFINITY);
        for ((_, degrees, ahead), (nearest, off, took, brushes, nudges)) in
            cases.iter().zip(&found).filter(|(case, _)| case.0 == half)
        {
            if *nearest <= 0.0 {
                println!(
                    "way {half}, {degrees} degrees, {ahead} m ahead: {off:.2} m past the edge, round \
                     after {took:.1?}, touches as it turns {brushes}, after it at {nudges:.2} m/s"
                );
            }
            brushed += usize::from(*brushes);
            nudged += usize::from(!brushes && *nearest <= 0.0);
            wide += usize::from(*off > 0.0);
            never += usize::from(took.is_none());
            (fastest, most) = (fastest.max(*nudges), most.max(*off));
        }
        println!(
            "way {half}, of {}: {brushed} brush it as they turn, {nudged} touch it after that, at \
             {fastest:.2} m/s at most, {wide} are over the edge, by {most:.2} m at most, {never} never \
             come round",
            cases.len() / 2
        );
        // That one is over the edge says only that it was shut in here: one that needs no more room is
        // no worse. On the narrow one the wreck may leave no room to come round, and one that has comes
        // up to it. reviews/veh35-ruling.md
        assert!(brushed <= 1 && nudged <= if half < 5.0 { 8 } else { 1 } && fastest < 1.0);
        assert!(wide > 0 && most <= 1.3);
        // There may be no room: about 4 in 10.
        assert!(never <= if half < 5.0 { 31 } else { 3 });
    }
}

/// One that drives on from another beside it does not drive into what stands ahead of it.
#[test]
fn stops_before_what_is_ahead_as_it_drives_on() {
    let track = Track::new(&[(900.0, 0.0)]);
    let mut cases = Vec::new();
    for (name, desc) in some(&["car", "suv", "motorbike"]) {
        // From 3 m/s it cannot stop in less than a metre.
        let gaps = [0.1f32, 0.3, 1.0, 3.0, 5.0, 6.5, 8.0, 9.3, 11.0];
        cases.extend(gaps.map(|gap| (name, desc.clone(), 0.0f32, gap)));
        cases.extend(gaps[2..].iter().map(|gap| (name, desc.clone(), 3.0, *gap)));
    }
    let found = each(&cases, |(_, desc, speed, gap)| {
        let mut chase = alone(desc, *speed, 0.0, -200.0);
        chase.corridor = track.way(5.0);
        chase.corridor.reverse();
        let long = desc.chassis.half_extents_m[2] + CAR[2];
        let ahead = track.body(200.0 + long + gap, 0.0, 0.0, CAR);
        chase.neighbours = vec![track.body(199.0, -2.8, 0.0, CAR), ahead];
        let mut nearest = f32::INFINITY;
        for tick in 0..1200 {
            let now = tick as f32 * DT;
            let mut quarry = track.body(190.0 - 10.0 * now, 4.0, 0.0, CAR);
            quarry.motion.linear = Vec3::Z * 10.0;
            chase.ghost = Some(quarry);
            chase.step_alone();
            for other in &chase.neighbours {
                nearest = nearest.min(apart(&chase.body(0), other));
            }
        }
        nearest
    });
    for ((name, _, speed, gap), nearest) in cases.iter().zip(&found) {
        println!("{name} from {speed}, one stands {gap} m ahead: {nearest:.2} m from it");
        assert!(*nearest > 0.0);
    }
}
