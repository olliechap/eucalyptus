//! Pursuit: a chaser that is driven by `pursue` follows a vehicle and gets ahead of it (VEH-24).

#[path = "support/chase.rs"]
mod chase;
mod support;

use chase::*;
use euc_math::{Quat, Vec3, WorldPos};
use euc_vehicles::{
    capabilities, drive_towards, examples, pursue, Body, BoxSlot, Chaser, ChassisKinematics,
    DamageEffects, Fidelity, Neighbour, Pursuit, PursuitGoal, PursuitState, PursuitTuning, Quarry,
    TyreModelKind, Vehicle, VehicleCapabilities, VehicleDesc, VehicleInput, VehicleModel, WayPoint,
};
use support::DT;

/// Drives until the gap is within `off` of what is asked, then for `seconds` more in which it stays
/// there. How long it took, and how far off it was at most.
fn catches_up(
    chase: &mut Chase,
    speed: f32,
    within_s: f32,
    seconds: [f32; 2],
    off: f32,
) -> (f32, f32) {
    let mut took = f32::INFINITY;
    let (mut worst, mut settled) = (0.0f32, 0.0f32);
    let mut tick = 0;
    loop {
        let now = tick as f32 * DT;
        let since = now - took;
        if took == f32::INFINITY && (chase.gap() - asked(chase)).abs() <= off {
            took = now;
        }
        if since >= seconds[0] + seconds[1] || took == f32::INFINITY && now > 2.0 * within_s {
            break;
        }
        let steer = if since > seconds[0] {
            slalom(tick, speed)
        } else {
            0.0
        };
        let input = holds(chase, speed, steer);
        chase.step(input);
        assert!(!lying(chase), "it lies after {now} s");
        if took < f32::INFINITY {
            let off = (chase.gap() - asked(chase)).abs();
            worst = worst.max(off);
            if now - took > 4.0 {
                settled = settled.max(off);
            }
        }
        tick += 1;
    }
    println!("after 4 s {settled:.2} m off at most");
    (took, worst)
}

#[test]
fn follows_at_its_gap() {
    for tyres in TyreModelKind::ALL {
        for (from, within_s) in [(20.0, 10.0), (0.0, 20.0)] {
            let mut chase = Chase::cars([from, 20.0], 64.2, tyres);
            let (took, worst) = catches_up(&mut chase, 20.0, within_s, [10.0, 15.0], 3.0);
            println!("{tyres:?} from {from}: {took:.1} s, then {worst:.2} m off");
            assert!(took <= within_s && worst <= 3.0 && chase.nearest > 0.5);
        }
        let car = examples::car().unwrap();
        for rolls in [false, true] {
            let mut chase = Chase::on((&car, 20.0), (&car, 20.0), 64.2, tyres, 1e6, rolls);
            if !rolls {
                let entity = chase.cars[0].0;
                chase.world.get_mut::<Vehicle>(entity).unwrap().fidelity = Fidelity::Reduced;
            }
            let (took, worst) = catches_up(&mut chase, 20.0, 10.0, [10.0, 15.0], 5.0);
            println!("{tyres:?} rolling {rolls}: {took:.1} s, then {worst:.2} m off");
            assert!(took <= 10.0 && worst <= 5.0 && chase.nearest > 0.5);
        }
    }
}

fn others() -> [(VehicleDesc, f32); 6] {
    [
        (examples::hatchback().unwrap(), 15.0),
        (examples::sports_car().unwrap(), 15.0),
        (examples::suv().unwrap(), 15.0),
        (examples::truck().unwrap(), 25.0),
        (examples::motorbike().unwrap(), 15.0),
        (examples::bicycle().unwrap(), 40.0),
    ]
}

/// 0.6 of the top speed of the slower of a vehicle and the example car.
fn chased_at(desc: &VehicleDesc) -> f32 {
    let top = |desc: &VehicleDesc| {
        let model = VehicleModel::new(desc.clone()).unwrap();
        capabilities(&model, &DamageEffects::default(), 1.0).max_speed_mps
    };
    0.6 * top(desc).min(top(&examples::car().unwrap()))
}

#[test]
fn every_wheeled_example_follows() {
    let car = examples::car().unwrap();
    for (desc, within_s) in others() {
        let speed = chased_at(&desc);
        for tyres in TyreModelKind::ALL {
            let mut chase = Chase::new((&desc, speed), (&car, speed), 65.0, tyres, 1e6);
            let (took, worst) = catches_up(&mut chase, speed, within_s, [8.0, 12.0], 5.0);
            println!(
                "{} {tyres:?} at {speed:.1}: {took:.1} s, then {worst:.2} m off, slid {:.1}",
                desc.name, chase.slid
            );
            assert!(took <= within_s && worst <= 5.0 && chase.nearest > 0.5);
        }
    }
}

#[test]
fn stops_behind_a_quarry_that_brakes() {
    let car = examples::car().unwrap();
    let mut drives: Vec<_> = others()
        .into_iter()
        .map(|(desc, _)| (chased_at(&desc), desc))
        .collect();
    drives.push((30.0, car.clone()));
    drives.push((20.0, car.clone()));
    for (speed, desc) in drives {
        for tyres in TyreModelKind::ALL {
            let reach = desc.chassis.half_extents_m[2] + car.chassis.half_extents_m[2];
            let behind = reach + 5.0 + speed;
            let mut chase = Chase::new((&desc, speed), (&car, speed), behind, tyres, 1e6);
            for tick in 0..1200 {
                let input = if tick < 240 {
                    holds(&chase, speed, 0.0)
                } else {
                    VehicleInput {
                        brake: 1.0,
                        ..VehicleInput::default()
                    }
                };
                chase.step(input);
                assert!(!lying(&chase));
            }
            println!(
                "{} {tyres:?} from {speed:.1}: nearest {:.2}, stands at {:.2}",
                desc.name,
                chase.nearest,
                chase.gap()
            );
            assert!(chase.nearest > 0.05 && chase.speed(0) < 0.5);
        }
    }
}

#[test]
fn a_cart_without_an_engine_holds_its_line_and_brakes() {
    let (cart, car) = (examples::gravity_cart().unwrap(), examples::car().unwrap());
    let mut chase = Chase::new((&cart, 10.0), (&car, 0.0), 60.0, TyreModelKind::Brush, 1e6);
    for _ in 0..900 {
        chase.step(VehicleInput {
            brake: 1.0,
            ..VehicleInput::default()
        });
        assert!(chase.at(0).x.abs() < 0.3 && !lying(&chase));
        assert_eq!(chase.last, chase.last.sanitised());
    }
    assert!(chase.nearest > 0.5);
}

#[test]
fn its_hands_and_feet_are_steady() {
    for tyres in TyreModelKind::ALL {
        let mut chase = Chase::cars([20.0, 20.0], 29.2, tyres);
        let (mut steer, mut jumps, mut feet) = (0.0f32, 0.0f32, 0);
        let (mut changed, mut worst) = (Vec::new(), 0);
        for tick in 0..1700 {
            // It wags its tail once first, there and back, so that there is something to come to rest
            // from.
            let wags = if tick < 314 { slalom(tick, 20.0) } else { 0.0 };
            let input = holds(&chase, 20.0, wags);
            chase.step(input);
            assert!(chase.last.throttle == 0.0 || chase.last.brake == 0.0);
            if tick < 434 {
                steer = chase.last.steer;
                continue;
            }
            jumps = jumps.max((chase.last.steer - steer).abs());
            steer = chase.last.steer;
            let now = i32::from(chase.last.throttle > 0.0) - i32::from(chase.last.brake > 0.0);
            if now != 0 && now != feet {
                if feet != 0 {
                    changed.push(tick);
                }
                feet = now;
            }
            worst = worst.max(changed.iter().filter(|t| **t + 60 > tick).count());
        }
        println!("{tyres:?}: steer {jumps:.4} a tick, {worst} changes in a second");
        assert!(jumps < 0.05 && worst <= 1);
    }
}

/// A straight way along -Z from 40 m behind the quarry.
fn straight(half_width_m: f32) -> Vec<WayPoint> {
    (0..25)
        .map(|k| WayPoint {
            at: pos(0.0, 0.0, 60.0 - 40.0 * k as f32),
            half_width_m,
        })
        .collect()
}

#[test]
fn gets_ahead_where_there_is_room() {
    for tyres in TyreModelKind::ALL {
        for (half, passes) in [(5.0, true), (2.0, false)] {
            let mut chase = Chase::cars([15.0, 15.0], 19.2, tyres);
            chase.goal = PursuitGoal::GetAhead;
            chase.corridor = straight(half);
            let (mut took, mut wide) = (f32::INFINITY, 0.0f32);
            for tick in 0..900 {
                let input = holds(&chase, 15.0, 0.0);
                chase.step(input);
                let ahead = chase.at(1).z - chase.at(0).z;
                let now = tick as f32 * DT;
                if ahead > 4.2 && took == f32::INFINITY {
                    took = now;
                }
                assert!(now < took || ahead > 4.2, "it falls back after {now} s");
                for corner in corners(&chase.body(0)) {
                    wide = wide.max(corner[0].abs());
                }
            }
            println!(
                "{tyres:?} {half}: {took:.1} s, nearest {:.2}, {wide:.2} from the middle, ends {:.1} ahead",
                chase.nearest,
                chase.at(1).z - chase.at(0).z
            );
            assert!(chase.nearest > 0.05 && wide < half);
            assert_eq!(took <= 8.0, passes);
            assert_eq!(took == f32::INFINITY, !passes);
        }
    }
}

/// A way 8 m wide that turns to the right by 90 degrees, 60 m ahead of the quarry's place, and its
/// walls. Round or as one corner.
fn bend(round: bool) -> (Vec<WayPoint>, Vec<Body>) {
    let mut middle = vec![[0.0, 100.0], [0.0, 60.0], [0.0, 0.0]];
    if round {
        for k in 0..=18 {
            let turned = (5.0 * k as f32).to_radians();
            middle.push([15.0 * (1.0 - turned.cos()), -45.0 - 15.0 * turned.sin()]);
        }
    } else {
        middle.push([0.0, -60.0]);
    }
    middle.extend([[60.0, -60.0], [140.0, -60.0]]);
    let mut walls = Vec::new();
    for side in [-1.0f32, 1.0] {
        // Where the lines at the way's edge meet.
        let edge: Vec<[f32; 2]> = (0..middle.len())
            .map(|k| {
                let way = |a: [f32; 2], b: [f32; 2]| {
                    let (x, z) = (b[0] - a[0], b[1] - a[1]);
                    [x / x.hypot(z), z / x.hypot(z)]
                };
                let into = way(middle[k.max(1) - 1], middle[k.max(1)]);
                let out = way(
                    middle[k.min(middle.len() - 2)],
                    middle[k.min(middle.len() - 2) + 1],
                );
                let normal = [-into[1] - out[1], into[0] + out[0]];
                let long = normal[0].hypot(normal[1]);
                let by = side * 4.0 / (0.5 * long * long);
                [middle[k][0] + normal[0] * by, middle[k][1] + normal[1] * by]
            })
            .collect();
        for pair in edge.windows(2) {
            let (x, z) = (pair[1][0] - pair[0][0], pair[1][1] - pair[0][1]);
            let turn = Quat::from_axis_angle(Vec3::Y, (-x).atan2(-z));
            let out = turn.rotate(Vec3::X) * (side * 0.1);
            let at = pos(
                0.5 * (pair[0][0] + pair[1][0]) + out.x,
                1.0,
                0.5 * (pair[0][1] + pair[1][1]) + out.z,
            );
            let motion = ChassisKinematics {
                position: at,
                rotation: turn,
                linear: Vec3::ZERO,
                angular: Vec3::ZERO,
                body: None,
            };
            walls.push(Body {
                motion,
                half_extents_m: [0.1, 1.0, 0.5 * x.hypot(z)],
            });
        }
    }
    let points = middle
        .iter()
        .map(|[x, z]| WayPoint {
            at: pos(*x, 0.0, *z),
            half_width_m: 4.0,
        })
        .collect();
    (points, walls)
}

#[test]
fn takes_a_bend_between_walls() {
    for tyres in TyreModelKind::ALL {
        for round in [true, false] {
            let mut chase = Chase::cars([20.0, 0.0], 60.0, tyres);
            let (points, walls) = bend(round);
            for wall in &walls {
                let [x, y, z] = wall.half_extents_m;
                let half = Vec3::new(x, y, z);
                let motion = &wall.motion;
                block(&mut chase.world, motion.position, half, motion.rotation, 0);
            }
            chase.corridor = points;
            // The second car is out of the way; the quarry goes on ahead round the bend.
            let entity = chase.cars[1].0;
            chase.world.despawn(entity).unwrap();
            let mut quarry = chase.body(0);
            quarry.motion.rotation = Quat::from_axis_angle(Vec3::Y, -std::f32::consts::FRAC_PI_2);
            quarry.motion.linear = Vec3::X * 20.0;
            quarry.motion.position = pos(-30.0, 0.6, -60.0);
            let (mut near, mut slowest, mut out) = (f32::INFINITY, f32::INFINITY, f32::INFINITY);
            for tick in 0..1200 {
                let along = (30.0 + 20.0 * tick as f32 * DT).min(130.0);
                quarry.motion.position = pos(along, 0.6, -60.0);
                chase.ghost = Some(quarry);
                chase.step_alone();
                let at = chase.at(0);
                near = walls
                    .iter()
                    .fold(near, |near, wall| near.min(apart(&chase.body(0), wall)));
                if at.x > 25.0 {
                    out = tick as f32 * DT;
                    break;
                }
                slowest = slowest.min(chase.speed(0));
            }
            println!(
                "{tyres:?} round {round}: {near:.2} m from a wall, {slowest:.1} m/s, {out:.1} s"
            );
            assert!(near > 0.0 && out < 20.0);
            assert!(!round || slowest >= 9.0);
        }
    }
}

#[test]
fn turns_after_a_quarry_that_passes_the_other_way() {
    let car = examples::car().unwrap();
    for tyres in TyreModelKind::ALL {
        let mut chase = Chase::cars([15.0, 0.0], 60.0, tyres);
        let mut quarry = chase.body(1);
        quarry.motion.rotation = Quat::from_axis_angle(Vec3::Y, std::f32::consts::PI);
        quarry.motion.linear = Vec3::Z * 15.0;
        quarry.half_extents_m = car.chassis.half_extents_m;
        let entity = chase.cars[1].0;
        chase.world.despawn(entity).unwrap();
        let mut took = f32::INFINITY;
        for tick in 0..720 {
            quarry.motion.position = pos(5.0, 0.6, 40.0 + 15.0 * tick as f32 * DT);
            chase.ghost = Some(quarry);
            chase.step_alone();
            let to = chase.body(0).motion.linear;
            let off = to.x.atan2(to.z).abs().to_degrees();
            // From when they are side by side.
            let since = tick as f32 * DT - 20.0 / 30.0;
            if off < 20.0 && to.z > 1.0 && took == f32::INFINITY {
                took = since;
            }
        }
        println!("{tyres:?}: {took:.1} s, slid {:.1}", chase.slid);
        assert!(took <= 8.0);
    }
}

#[test]
fn never_drives_into_one_that_stands_or_backs() {
    let still = VehicleInput {
        brake: 1.0,
        ..VehicleInput::default()
    };
    for tyres in TyreModelKind::ALL {
        let mut chase = Chase::cars([15.0, 0.0], 60.0, tyres);
        for _ in 0..1200 {
            chase.step(still);
        }
        println!(
            "{tyres:?}: stands at {:.2}, nearest {:.2}",
            chase.gap(),
            chase.nearest
        );
        assert!((chase.gap() - 5.0).abs() < 1.0 && chase.speed(0) < 0.1);
        // It backs at 3 m/s, and the chaser waits where it is.
        let mut quarry = chase.body(1);
        let entity = chase.cars[1].0;
        chase.world.despawn(entity).unwrap();
        quarry.motion.linear = Vec3::Z * 3.0;
        while chase.gap() > 0.1 {
            quarry.motion.position = quarry.motion.position.offset(Vec3::Z * (3.0 * DT));
            chase.ghost = Some(quarry);
            chase.step_alone();
            assert!(chase.speed(0) < 0.1 && chase.last.throttle == 0.0);
        }
    }
}

#[test]
fn goes_on_after_one_it_does_not_see() {
    for tyres in TyreModelKind::ALL {
        let mut chase = Chase::cars([15.0, 15.0], 24.2, tyres);
        let mut back = f32::INFINITY;
        for tick in 0..1500 {
            // Unseen from 6 s to 7 s, in a bend.
            chase.unseen_s = match tick {
                360..420 => (tick - 359) as f32 * DT,
                _ => 0.0,
            };
            let steer = if tick > 240 { 0.12 } else { 0.0 };
            let input = holds(&chase, 15.0, steer);
            chase.step(input);
            let off = (chase.gap() - asked(&chase)).abs();
            if tick >= 420 {
                back = if off > 3.0 {
                    f32::INFINITY
                } else {
                    back.min((tick - 420) as f32 * DT)
                };
            }
            assert!(!chase.state.has_lost());
        }
        println!(
            "{tyres:?}: back after {back:.1} s, nearest {:.2}",
            chase.nearest
        );
        assert!(back <= 5.0 && chase.nearest > 0.5);

        // Never seen again: on a straight it was 3 s further on.
        let mut chase = Chase::cars([15.0, 15.0], 24.2, tyres);
        let mut ends = Vec3::ZERO;
        for tick in 0..1500 {
            if tick >= 120 {
                chase.unseen_s = (tick - 119) as f32 * DT;
            } else {
                ends = chase.at(1) + chase.body(1).motion.linear * 3.0;
            }
            // It turned off to the side where nobody saw it.
            let steer = if tick > 130 { 0.4 } else { 0.0 };
            let input = holds(&chase, 15.0, steer);
            chase.step(input);
        }
        let off = (chase.at(0) - ends).length();
        println!(
            "{tyres:?}: stands {off:.2} m off, at {:.2} m/s",
            chase.speed(0)
        );
        assert!(chase.state.has_lost() && off <= 3.0 && chase.speed(0) < 0.1);
    }
}

#[test]
fn gets_away_from_a_wall() {
    let still = VehicleInput {
        brake: 1.0,
        ..VehicleInput::default()
    };
    let (car, bike) = (examples::car().unwrap(), examples::motorbike().unwrap());
    for tyres in TyreModelKind::ALL {
        let mut chase = Chase::new((&car, 0.0), (&car, 0.0), -40.0, tyres, 1e6);
        let nose = -40.0 - 2.1;
        let wall = pos(0.0, 1.0, nose - 0.6);
        block(
            &mut chase.world,
            wall,
            Vec3::new(10.0, 1.0, 0.5),
            Quat::IDENTITY,
            0,
        );
        let mut away = f32::INFINITY;
        for tick in 0..900 {
            chase.step(still);
            let gear = chase.telemetry(0).gear;
            let body = chase.body(0).motion;
            let ahead = body.linear.dot(body.rotation.rotate(-Vec3::Z));
            if ahead > 2.0 && gear > 0 && away == f32::INFINITY {
                away = tick as f32 * DT;
            }
        }
        println!(
            "{tyres:?}: under way after {away:.1} s, ends {:.1} m off",
            chase.gap()
        );
        assert!(away <= 6.0 && chase.gap() < 8.0);

        // One without a reverse gear waits, and says so.
        let mut chase = Chase::new((&bike, 0.0), (&car, 0.0), -40.0, tyres, 1e6);
        let reach = bike.chassis.half_extents_m[2].max(1.1);
        let wall = pos(0.0, 1.0, -40.0 - reach - 0.6);
        block(
            &mut chase.world,
            wall,
            Vec3::new(10.0, 1.0, 0.5),
            Quat::IDENTITY,
            0,
        );
        for _ in 0..360 {
            chase.step(still);
        }
        println!(
            "{tyres:?}: the motorbike is stuck: {}",
            chase.state.is_stuck()
        );
        assert!(chase.state.is_stuck());
    }
}

#[test]
fn does_not_spin_on_ice() {
    let car = examples::car().unwrap();
    for tyres in TyreModelKind::ALL {
        // All of it ice, and then from the dry onto it, which the chaser finds out late.
        for ice_m in [-1e6, 100.0] {
            let start = if ice_m < 0.0 { 10.0 } else { 20.0 };
            let behind = 4.2 + 5.0 + start;
            let mut chase = Chase::new((&car, start), (&car, start), behind, tyres, ice_m);
            let slippery = capabilities(&chase.cars[0].1, &DamageEffects::default(), 0.2);
            let mut on_ice = 0;
            for tick in 0..1800 {
                on_ice += i32::from(-chase.at(0).z > ice_m);
                if on_ice > 30 {
                    chase.able = slippery;
                }
                let steer = if tick > 300 {
                    0.5 * slalom(tick, 20.0)
                } else {
                    0.0
                };
                let input = holds(&chase, 10.0, steer);
                chase.step(input);
            }
            println!(
                "{tyres:?} ice from {ice_m}: slid {:.1}, nearest {:.2}, gap {:.1}",
                chase.slid,
                chase.nearest,
                chase.gap()
            );
            assert!(chase.slid < 15.0 && chase.nearest > 0.05);
        }
    }
}

#[test]
fn drives_round_what_stands_in_the_way() {
    for tyres in TyreModelKind::ALL {
        let mut chase = Chase::cars([15.0, 15.0], 24.2, tyres);
        let mut wreck = chase.body(0);
        wreck.motion.linear = Vec3::ZERO;
        wreck.motion.position = pos(0.3, 0.6, -80.0);
        chase.neighbours = vec![wreck];
        let mut near = f32::INFINITY;
        for tick in 0..1200 {
            // The quarry goes round it too.
            let steer = 0.15
                * (f32::from(u8::from((120..180).contains(&tick)))
                    - f32::from(u8::from((180..240).contains(&tick))));
            let input = holds(&chase, 15.0, steer);
            chase.step(input);
            near = near.min(apart(&chase.body(0), &wreck));
        }
        println!(
            "{tyres:?}: {near:.2} m from it, gap {:.1} of {:.1}",
            chase.gap(),
            asked(&chase)
        );
        assert!(near > 0.1 && (chase.gap() - asked(&chase)).abs() < 3.0);
    }
}

fn moving(at: WorldPos, speed: f32) -> ChassisKinematics {
    ChassisKinematics {
        position: at,
        rotation: Quat::from_axis_angle(Vec3::Y, 0.2),
        linear: Vec3::new(-0.2 * speed, 0.0, -0.98 * speed),
        angular: Vec3::new(0.0, 0.1, 0.0),
        body: None,
    }
}

/// One call, everything moved by `by`, changed as `change` says.
fn asks(by: Vec3, state: &mut PursuitState, change: impl FnOnce(&mut Pursuit<'_>)) -> VehicleInput {
    let model = VehicleModel::new(examples::car().unwrap()).unwrap();
    let half_extents_m = model.desc().chassis.half_extents_m;
    let place = |x: f32, z: f32| pos(x, 0.6, z).offset(by);
    let tuning = PursuitTuning::default();
    let corridor = [100.0, 40.0, -30.0, -90.0].map(|z| WayPoint {
        at: place(-0.05 * z, z),
        half_width_m: 5.0,
    });
    let neighbours = [Neighbour::from(Body {
        motion: moving(place(1.0, -18.0), 8.0),
        half_extents_m,
    })];
    let mut pursuit = Pursuit {
        chaser: Chaser {
            desc: model.desc(),
            able: capabilities(&model, &DamageEffects::default(), 1.0),
            motion: moving(place(0.0, 0.0), 18.0),
            gear: 3,
            shifting: false,
        },
        quarry: Quarry {
            body: Body {
                motion: moving(place(2.0, -40.0), 15.0),
                half_extents_m,
            },
            seen_s_ago: 0.3,
        },
        goal: PursuitGoal::Follow,
        corridor: &corridor,
        neighbours: &neighbours,
        tuning: &tuning,
    };
    change(&mut pursuit);
    pursue(&pursuit, state, DT)
}

#[test]
fn is_the_same_far_from_the_origin_and_under_a_bridge() {
    for goal in GOALS {
        let near = asks(Vec3::ZERO, &mut PursuitState::default(), |p| p.goal = goal);
        let by = Vec3::new(150_000.0, 0.0, -150_000.0);
        let far = asks(by, &mut PursuitState::default(), |p| p.goal = goal);
        let off = [
            near.steer - far.steer,
            near.throttle - far.throttle,
            near.brake - far.brake,
        ];
        println!("{near:?}\n{off:?}");
        assert!(off.iter().all(|off| off.abs() < 1e-3));
    }
    let alone = asks(Vec3::ZERO, &mut PursuitState::default(), |p| {
        p.neighbours = &[]
    });
    let under = asks(Vec3::ZERO, &mut PursuitState::default(), |p| {
        let mut over = p.neighbours[0];
        over.body.motion.position = over.body.motion.position.offset(Vec3::Y * 6.0);
        p.neighbours = Box::leak(Box::new([over]));
    });
    let beside = asks(Vec3::ZERO, &mut PursuitState::default(), |_| ());
    assert_eq!(alone, under);
    assert_ne!(alone, beside);
}

#[test]
fn pushes_for_a_while_and_keeps_to_its_side() {
    // Beside its tail, and then further behind it.
    let half = examples::car().unwrap().chassis.half_extents_m;
    let at = |state: &mut PursuitState, ahead: f32| {
        asks(Vec3::ZERO, state, |p| {
            let (way, right) = (Vec3::new(-0.2, 0.0, -0.98), Vec3::new(0.98, 0.0, -0.2));
            let to = way * (2.0 * half[2] + ahead) - right * (2.0 * half[0] + 0.5);
            p.goal = PursuitGoal::Stop;
            (p.corridor, p.neighbours) = (&[], &[]);
            p.quarry.body.motion = p.chaser.motion;
            p.quarry.body.motion.position = p.chaser.motion.position.offset(to);
            p.quarry.seen_s_ago = 0.0;
        })
    };
    let mut state = PursuitState::default();
    at(&mut state, -0.6);
    let fresh = at(&mut PursuitState::default(), 3.0);
    assert_ne!(at(&mut state, 3.0), fresh);
    for _ in 0..180 {
        at(&mut state, 3.0);
    }
    assert_eq!(at(&mut state, 3.0), fresh);
    // One that may not touch it goes to its own side or follows.
    let side = |goal: PursuitGoal| {
        let tuning = PursuitTuning {
            most_ram_mps: 0.0,
            ..PursuitTuning::default()
        };
        asks(Vec3::ZERO, &mut PursuitState::default(), |p| {
            let motion = &mut p.quarry.body.motion;
            motion.position = motion.position.offset(Vec3::X * 2.0);
            // Along the way: one that goes across it leaves no room on either side.
            motion.linear = Vec3::new(0.75, 0.0, -15.0);
            p.goal = goal;
            p.neighbours = &[];
            p.tuning = Box::leak(Box::new(tuning));
        })
    };
    let follows = side(PursuitGoal::Follow);
    assert_eq!(side(PursuitGoal::Box(BoxSlot::Right)), follows);
    assert_ne!(side(PursuitGoal::Box(BoxSlot::Left)), follows);
}

/// One call for a chaser that stands where `at` is, a quarry that goes `goes` of 5 m/s along -Z with its
/// nose that way or, if it is `turned`, against it, on a way along -Z or on open ground. The second of
/// `turned` is the chaser's nose.
fn holds_it(
    at: Vec3,
    goes: f32,
    turned: [bool; 2],
    on_way: bool,
    slot: BoxSlot,
    ram: f32,
) -> VehicleInput {
    let tuning = PursuitTuning {
        most_ram_mps: ram,
        ..PursuitTuning::default()
    };
    let corridor = [100.0, 0.0, -100.0].map(|z| WayPoint {
        at: pos(0.0, 0.0, z),
        half_width_m: 9.0,
    });
    asks(Vec3::ZERO, &mut PursuitState::default(), |p| {
        let [turn, own] = turned.map(|turned| {
            let by = if turned { std::f32::consts::PI } else { 0.0 };
            Quat::from_axis_angle(Vec3::Y, by)
        });
        let motion = ChassisKinematics {
            position: pos(0.0, 0.6, 0.0),
            rotation: turn,
            linear: Vec3::new(0.0, 0.0, -5.0 * goes),
            angular: Vec3::ZERO,
            body: None,
        };
        p.quarry.body.motion = motion;
        p.quarry.seen_s_ago = 0.0;
        p.chaser.motion = ChassisKinematics {
            position: motion.position.offset(at),
            rotation: own,
            // One that does not face as the quarry does goes on along -Z.
            linear: if turn == own {
                motion.linear
            } else {
                Vec3::new(0.0, 0.0, -5.0)
            },
            ..motion
        };
        p.goal = PursuitGoal::Box(slot);
        p.neighbours = &[];
        p.corridor = if on_way {
            Box::leak(Box::new(corridor))
        } else {
            &[]
        };
        p.tuning = Box::leak(Box::new(tuning));
    })
}

#[test]
fn keeps_its_place_when_the_quarry_backs_or_comes_against_the_way() {
    let half = examples::car().unwrap().chassis.half_extents_m;
    let (beside, long) = (2.0 * half[0] + 0.1, 2.0 * half[2] + 0.4);
    // Forwards, backing, and against the way, on which a chaser goes as it leads.
    for (goes, turned) in [(1.0, false), (-1.0, false), (1.0, true), (-0.18, false)] {
        for on_way in [false, true] {
            // The nose and the right of the quarry, along -Z and to +X.
            let nose = if turned { -1.0 } else { 1.0 };
            let goes = if turned { -goes } else { goes };
            for (slot, right, ahead) in [
                (BoxSlot::Ahead, 0.0, long),
                (BoxSlot::Behind, 0.0, -long),
                (BoxSlot::Left, -beside, 0.0),
                (BoxSlot::Right, beside, 0.0),
            ] {
                let at = Vec3::new(right * nose, 0.0, -ahead * nose);
                let steer =
                    holds_it(at, goes, [turned, turned && !on_way], on_way, slot, 4.0).steer;
                println!("goes {goes} turned {turned} way {on_way} {slot:?}: {steer:.2}");
                // It leans a little on what it is beside; to cross over takes most of the lock.
                assert!(steer.abs() < 0.4 && (right != 0.0 || steer.abs() < 0.05));
            }
        }
    }
    // From far behind one that goes backwards along -Z, and from there without a touch: its left is to
    // the right.
    for ram in [4.0, 0.0] {
        for on_way in [false, true] {
            let at = Vec3::new(0.0, 0.0, 20.0);
            let [left, right] = [BoxSlot::Left, BoxSlot::Right]
                .map(|slot| holds_it(at, 1.0, [true, false], on_way, slot, ram).steer);
            println!("ram {ram} way {on_way}: left {left:.2}, right {right:.2}");
            assert!(left > 0.01 && right < -0.01);
        }
    }
}

/// It minds what crosses only if the two would meet.
#[test]
fn goes_first_where_it_is_past_in_time() {
    let with = |comes_in_s: Option<f32>| {
        asks(Vec3::ZERO, &mut PursuitState::default(), |p| {
            let mut other = p.neighbours[0];
            if let Some(comes_in_s) = comes_in_s {
                // Across the way 20 m ahead of a chaser at 18 m/s, that is there after 1.1 s.
                other.body.motion = ChassisKinematics {
                    position: pos(1.0 - 8.0 * comes_in_s, 0.6, -20.0),
                    rotation: Quat::from_axis_angle(Vec3::Y, -std::f32::consts::FRAC_PI_2),
                    linear: Vec3::X * 8.0,
                    angular: Vec3::ZERO,
                    body: None,
                };
            }
            p.neighbours = match comes_in_s {
                Some(_) => Box::leak(Box::new([other])),
                None => &[],
            };
            p.quarry.body.motion = moving(pos(4.0, 0.6, -80.0), 15.0);
        })
    };
    let free = with(None);
    assert!(free.throttle > 0.0);
    assert!(with(Some(1.1)).brake > 0.0);
    assert_eq!(with(Some(5.0)), free);
}

/// Its nose to the north, wherever it goes.
fn north(x: f32, z: f32, speed: f32) -> ChassisKinematics {
    ChassisKinematics {
        position: pos(x, 0.6, z),
        rotation: Quat::IDENTITY,
        linear: Vec3::new(0.0, 0.0, -speed),
        angular: Vec3::ZERO,
        body: None,
    }
}

/// One that comes on the far leg of a hairpin goes the same way over the ground as the chaser.
#[test]
fn minds_what_comes_round_a_hairpin() {
    let side = |comes: bool| {
        let mut state = PursuitState::default();
        asks(Vec3::ZERO, &mut state, |p| {
            let there = |x: f32, z: f32| WayPoint {
                at: pos(x, 0.0, z),
                half_width_m: 4.0,
            };
            let way = [
                there(0.0, 20.0),
                there(0.0, -40.0),
                there(20.0, -40.0),
                there(20.0, 200.0),
            ];
            p.goal = PursuitGoal::GetAhead;
            p.corridor = Box::leak(Box::new(way));
            p.chaser.motion = north(0.0, 0.0, 12.0);
            p.quarry.body.motion = north(2.0, -12.0, 10.0);
            p.quarry.seen_s_ago = 0.0;
            // In the lane that the pass takes there, beside where the way comes back.
            let mut other = p.neighbours[0];
            other.body.motion = north(22.0, 10.0, 12.0);
            p.neighbours = if comes {
                Box::leak(Box::new([other]))
            } else {
                &[]
            };
        });
        serde_json::to_value(state).unwrap()["side"].as_i64()
    };
    assert_eq!(side(false), Some(-1));
    assert_eq!(side(true), Some(0));
}

/// What it was about on one way it does not go on with on another.
#[test]
fn begins_anew_on_another_way() {
    let mut turns = PursuitState::default();
    let at = |state: &mut PursuitState, way: &'static [(f32, f32)]| {
        asks(Vec3::ZERO, state, |p| {
            let point = |(x, z): &(f32, f32)| WayPoint {
                at: pos(*x, 0.0, *z),
                half_width_m: 5.0,
            };
            p.corridor = Box::leak(way.iter().map(point).collect());
            p.neighbours = &[];
            p.chaser.motion = north(0.0, 0.0, 0.0);
        })
    };
    let back = at(&mut turns, &[(0.0, -100.0), (0.0, 100.0)]);
    assert!(back.steer.abs() == 1.0);
    at(&mut turns, &[]);
    // It goes to the north-east.
    let aside = &[(-70.0, 70.0), (70.0, -70.0)];
    let anew = at(&mut PursuitState::default(), aside);
    assert_eq!(at(&mut turns, aside), anew);
}

/// Of two that are to turn round beside each other the one that is further on goes first: the
/// other drives on from it, and waits where its way begins too near for that.
#[test]
fn waits_for_one_that_is_further_on() {
    // For so long, with its nose to the north on a way to the south, and another there.
    let on = |begins: f32, x: f32, z: f32, south: bool, seconds: f32| {
        let mut state = PursuitState::default();
        let mut found = VehicleInput::default();
        for _ in 0..=(seconds / DT) as usize {
            found = asks(Vec3::ZERO, &mut state, |p| {
                let point = |z: f32| WayPoint {
                    at: pos(0.0, 0.0, z),
                    half_width_m: 5.0,
                };
                p.corridor = Box::leak(Box::new([point(begins), point(100.0)]));
                p.chaser.motion = north(0.0, 0.0, 0.0);
                let mut other = p.neighbours[0];
                other.body.motion = north(x, z, 0.0);
                if south {
                    other.body.motion.rotation =
                        Quat::from_axis_angle(Vec3::Y, std::f32::consts::PI);
                }
                p.neighbours = Box::leak(Box::new([other]));
            });
        }
        found
    };
    for seconds in [0.0, 2.4, 4.9] {
        let drives = on(-100.0, 4.0, 1.0, false, seconds);
        assert!(drives.brake == 0.0 && drives.throttle > 0.0 && drives.steer.abs() < 0.01);
    }
    assert_eq!(on(-100.0, 4.0, 1.0, false, 5.1).steer.abs(), 1.0);
    let after = |x: f32, z: f32, south: bool, seconds: f32| on(-5.0, x, z, south, seconds);
    for seconds in [0.0, 1.2, 2.4] {
        let waits = after(4.0, 1.0, false, seconds);
        assert_eq!((waits.brake, waits.steer), (1.0, 0.0), "after {seconds} s");
    }
    // But not for ever: that one may be a wreck.
    assert_eq!(after(4.0, 1.0, false, 2.6).steer.abs(), 1.0);
    // Not for one behind it, one that is round, or one that is far enough off.
    for (x, z, south) in [(4.0, -1.0, false), (4.0, 1.0, true), (0.0, 8.0, false)] {
        for begins in [-100.0, -5.0] {
            let turns = on(begins, x, z, south, 0.0);
            assert_eq!(turns.steer.abs(), 1.0, "{x}, {z}");
        }
    }
}

/// A quarry on the far leg of a hairpin is ahead of the chaser, though it is level with it.
#[test]
fn does_not_fall_in_with_one_that_is_round_a_hairpin() {
    let found = asks(Vec3::ZERO, &mut PursuitState::default(), |p| {
        let there = |x: f32, z: f32| WayPoint {
            at: pos(x, 0.0, z),
            half_width_m: 4.0,
        };
        let way = [
            there(0.0, 20.0),
            there(0.0, -60.0),
            there(20.0, -60.0),
            there(20.0, 200.0),
        ];
        p.corridor = Box::leak(Box::new(way));
        p.neighbours = &[];
        p.chaser.motion = north(0.0, 0.0, 12.0);
        p.quarry.seen_s_ago = 0.0;
        // It goes south.
        p.quarry.body.motion = north(20.0, -10.0, -12.0);
        p.quarry.body.motion.rotation = Quat::from_axis_angle(Vec3::Y, std::f32::consts::PI);
    });
    assert!(
        found.throttle > 0.0 && found.steer.abs() < 0.01,
        "{found:?}"
    );
}

#[test]
fn follows_a_quarry_that_it_has_lost() {
    for on_way in [false, true] {
        for goal in GOALS {
            let lost = |goal: PursuitGoal| {
                asks(Vec3::ZERO, &mut PursuitState::default(), |p| {
                    (p.goal, p.quarry.seen_s_ago) = (goal, 5.0);
                    if !on_way {
                        p.corridor = &[];
                    }
                })
            };
            assert_eq!(lost(goal), lost(PursuitGoal::Follow), "{goal:?}");
        }
    }
}

#[test]
fn keeps_nothing_of_what_it_did_before() {
    let half = examples::car().unwrap().chassis.half_extents_m;
    let state = |change: &[(&str, serde_json::Value)]| -> PursuitState {
        let mut kept = serde_json::to_value(PursuitState::default()).unwrap();
        for (name, value) in change {
            kept[*name] = value.clone();
        }
        serde_json::from_value(kept).unwrap()
    };
    let at = |state: &mut PursuitState, goal: PursuitGoal, x: f32, ahead: f32| {
        asks(Vec3::ZERO, state, |p| {
            p.chaser.motion.rotation = Quat::IDENTITY;
            p.chaser.motion.linear = Vec3::new(0.0, 0.0, -10.0);
            p.chaser.motion.angular = Vec3::ZERO;
            p.quarry.body.motion = p.chaser.motion;
            let to = Vec3::new(-x, 0.0, ahead);
            p.quarry.body.motion.position = p.chaser.motion.position.offset(to);
            p.quarry.seen_s_ago = 0.0;
            (p.goal, p.corridor, p.neighbours) = (goal, &[], &[]);
        })
    };
    // Whoever touches the quarry is not stuck.
    let behind = PursuitGoal::Box(BoxSlot::Behind);
    let mut stuck = state(&[("stuck", true.into()), ("backs_s", 1.0.into())]);
    at(&mut stuck, behind, 0.0, -2.0 * half[2] - 0.2);
    assert!(!stuck.is_stuck());
    assert_eq!(serde_json::to_value(stuck).unwrap()["backs_s"], 0.0);
    // Another goal ends a push.
    let mut pushed = state(&[("pushes_s", 2.0.into())]);
    at(&mut pushed, PursuitGoal::GetAhead, 0.0, -20.0);
    assert_eq!(serde_json::to_value(pushed).unwrap()["pushes_s"], 0.0);
    // Once ahead of it, it chooses its side anew.
    let ahead = PursuitGoal::Box(BoxSlot::Ahead);
    let mut passed = state(&[("side", (-1).into())]);
    at(&mut passed, ahead, 0.0, 2.0 * half[2] + 5.0);
    assert_eq!(serde_json::to_value(passed).unwrap()["side"], 0);
}

const GOALS: [PursuitGoal; 7] = [
    PursuitGoal::Follow,
    PursuitGoal::GetAhead,
    PursuitGoal::Stop,
    PursuitGoal::Box(BoxSlot::Ahead),
    PursuitGoal::Box(BoxSlot::Behind),
    PursuitGoal::Box(BoxSlot::Left),
    PursuitGoal::Box(BoxSlot::Right),
];

const EXTREMES: [f32; 8] = [
    f32::NAN,
    f32::INFINITY,
    f32::NEG_INFINITY,
    f32::MAX,
    f32::MIN,
    f32::MIN_POSITIVE,
    0.0,
    -1.0,
];

#[test]
fn takes_any_number() {
    type Change = fn(&mut Pursuit<'_>, f32);
    let changes: [Change; 21] = [
        |p, v| p.chaser.able.max_accel_mps2 = v,
        |p, v| p.chaser.able.max_decel_mps2 = v,
        |p, v| p.chaser.able.max_lateral_g = v,
        |p, v| p.chaser.able.min_turn_radius_m = Some(v),
        |p, v| p.chaser.able.max_speed_mps = v,
        |p, v| p.quarry.seen_s_ago = v,
        |p, v| p.quarry.body.motion.linear.x = v,
        |p, v| p.quarry.body.motion.angular.y = v,
        |p, v| p.quarry.body.motion.position.0.z = f64::from(v),
        |p, v| p.quarry.body.motion.rotation.y = v,
        |p, v| p.quarry.body.half_extents_m = [v; 3],
        |p, v| p.chaser.motion.linear.z = v,
        |p, v| p.chaser.motion.angular.y = v,
        |p, v| p.chaser.motion.position.0.x = f64::from(v),
        |p, v| p.chaser.motion.rotation.w = v,
        |p, v| {
            let mut body = p.neighbours[0];
            body.body.motion.position.0.z = f64::from(v);
            p.neighbours = Box::leak(Box::new([body]));
        },
        |p, v| {
            let mut body = p.neighbours[0];
            body.body.motion.linear.z = v;
            body.body.half_extents_m[0] = v;
            p.neighbours = Box::leak(Box::new([body]));
        },
        |p, v| {
            let mut points = p.corridor.to_vec();
            points[2].at.0.x = f64::from(v);
            p.corridor = points.leak();
        },
        |p, v| {
            let mut points = p.corridor.to_vec();
            points[1].half_width_m = v;
            p.corridor = points.leak();
        },
        |p, v| {
            p.tuning = Box::leak(Box::new(PursuitTuning {
                gap_m: v,
                side_gap_m: v,
                look_s: v,
                stuck_mps: v,
                back_out_s: v,
                ..PursuitTuning::default()
            }));
        },
        |p, v| {
            p.tuning = Box::leak(Box::new(PursuitTuning {
                gap_s: v,
                share_of_grip: v,
                forgets_s: v,
                stuck_s: v,
                most_ram_mps: v,
                ..PursuitTuning::default()
            }));
        },
    ];
    for goal in GOALS {
        let mut state = PursuitState::default();
        asks(Vec3::ZERO, &mut state, |p| p.goal = goal);
        let good = asks(Vec3::ZERO, &mut state.clone(), |p| p.goal = goal);
        for (k, change) in changes.iter().enumerate() {
            for value in EXTREMES {
                let mut now = state;
                let input = asks(Vec3::ZERO, &mut now, |p| {
                    p.goal = goal;
                    change(p, value);
                });
                assert_eq!(input, input.sanitised(), "{k} with {value}");
                if value.is_nan() {
                    if (11..15).contains(&k) {
                        assert!(input.brake == 1.0 && input.steer == 0.0, "{k}: {input:?}");
                    }
                    let after = asks(Vec3::ZERO, &mut now, |p| p.goal = goal);
                    assert_eq!(after, good, "{k} is remembered");
                }
                let mut state = state;
                for dt in EXTREMES {
                    let model = VehicleModel::new(examples::motorbike().unwrap()).unwrap();
                    let chaser = Chaser {
                        desc: model.desc(),
                        able: VehicleCapabilities {
                            max_lateral_g: value,
                            ..VehicleCapabilities::default()
                        },
                        motion: moving(WorldPos::ORIGIN, 10.0),
                        gear: value as i8,
                        shifting: false,
                    };
                    let tuning = PursuitTuning::default();
                    let point = pos(value, 0.0, -30.0);
                    let input = drive_towards(&chaser, point, dt, &tuning);
                    assert_eq!(input, input.sanitised());
                    let _ = &mut state;
                }
            }
        }
    }
}

#[test]
fn is_the_same_twice_and_from_a_saved_state() {
    let run = |goal: PursuitGoal, saves: bool| {
        let mut chase = Chase::cars([10.0, 15.0], 30.0, TyreModelKind::Brush);
        chase.goal = goal;
        let mut inputs = Vec::new();
        for tick in 0..600 {
            if saves && tick % 50 == 0 {
                let saved = serde_json::to_string(&chase.state).unwrap();
                chase.state = serde_json::from_str(&saved).unwrap();
            }
            let input = holds(&chase, 15.0, slalom(tick, 15.0));
            chase.step(input);
            let VehicleInput {
                steer,
                throttle,
                brake,
                ..
            } = chase.last;
            inputs.push([steer, throttle, brake].map(f32::to_bits));
        }
        inputs
    };
    for goal in [PursuitGoal::GetAhead, PursuitGoal::Stop] {
        let once = run(goal, false);
        assert!(once == run(goal, false) && once == run(goal, true));
    }
}

/// `drive_towards` alone: round four corners of a square, at the speed asked for.
#[test]
fn drives_to_a_place() {
    let bike = examples::motorbike().unwrap();
    for desc in [examples::car().unwrap(), bike] {
        let mut chase = Chase::new((&desc, 0.0), (&desc, 0.0), 0.0, TyreModelKind::Brush, 1e6);
        let entity = chase.cars[1].0;
        chase.world.despawn(entity).unwrap();
        let mut places = [(0.0, -80.0), (80.0, -80.0), (80.0, 0.0), (0.0, 0.0)]
            .into_iter()
            .map(|(x, z)| pos(x, 0.6, z));
        let mut to = places.next().unwrap();
        let mut fastest = 0.0f32;
        for tick in 0.. {
            let telemetry = chase.telemetry(0);
            let motion = chase.body(0).motion;
            let left = to.relative_to(motion.position);
            if left.x.hypot(left.z) < 6.0 {
                let Some(next) = places.next() else {
                    println!("{}: {:.1} s, {fastest:.1} m/s", desc.name, tick as f32 * DT);
                    break;
                };
                to = next;
            }
            let chaser = Chaser {
                desc: &desc,
                able: chase.able,
                motion,
                gear: telemetry.gear,
                shifting: telemetry.shifting,
            };
            let input = drive_towards(&chaser, to, 12.0, &chase.tuning);
            *chase.world.get_mut(chase.cars[0].0).unwrap() = input;
            chase.world.run_schedule();
            fastest = fastest.max(chase.speed(0));
            assert!(tick < 3600 && !lying(&chase));
        }
        assert!((11.0..13.0).contains(&fastest));
    }
}
