//! Traffic's cars as vehicles in a world (POP-13): they are where the flow says, they come and
//! go out of view, and what the game takes is the game's.

#[path = "support/roads.rs"]
mod roads;
#[path = "support/town.rs"]
mod town;

use std::collections::{BTreeMap, BTreeSet};

use euc_ecs::{Component, Entity, ScheduleLabel, World};
use euc_math::{Vec3, WorldPos};
use euc_nav::{LaneGraph, LaneKind, LaneKindMask, LaneSettings};
use euc_physics::WorldTransform;
use euc_population::{
    population_tick, population_tick_on_lanes, ActivityRef, AgentId, AgentKind, ArchetypeId,
    LiveMembers, MemberHooks, NoHooks, NoRouter, PopTier, PopulationMember, PopulationSources,
    PopulationStats, SignalPlan, TierRules, TierSource, TrafficVehicles, ViewCone, VirtualAgent,
    VirtualAgentStore,
};
use euc_vehicles::{Fidelity, KinematicPath, Vehicle, VehicleLod};
use roads::*;
use town::*;

const MINUTE: u64 = 60 * HZ as u64;

fn points(world: &World, entity: Entity) -> Option<Vec<WorldPos>> {
    let path = world.get::<KinematicPath>(entity)?;
    Some(path.points().collect())
}

fn far(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// How far a vehicle's nose is from where the flow has its front; none for one in a bend.
fn off_the_flow(town: &Town, id: AgentId, entity: Entity) -> Option<f64> {
    let pose = town.flow().pose(&town.lanes, id)?;
    let slab = town.slab(entity);
    let ahead = (f64::from(pose.forward.x), f64::from(pose.forward.z));
    let straight = |m: f64| {
        let (x, z) = slab.along(m);
        let on = town
            .lanes
            .nearest_lane(at(x, z), pose.forward, LaneKindMask::of(LaneKind::Car));
        let (lane, offset) = on.unwrap();
        let lane = town.lanes.lane(lane).unwrap();
        let goes = lane.direction_at(offset);
        lane.point_at(offset).distance(at(x, z)) < 0.03 && goes.dot(pose.forward) > 0.999_99
    };
    let turned = slab.ahead.0 * ahead.0 + slab.ahead.1 * ahead.1;
    let is_straight = turned > 0.999_999 && straight(0.0) && straight(-slab.half.1);
    is_straight.then(|| far(slab.nose(), (pose.pos.0.x, pose.pos.0.z)))
}

#[test]
fn a_car_is_where_the_flow_says() {
    let mut town = Town::new(grid(3, 100.0).graph(), anywhere(), NoHooks);
    town.fill(40, 20.0, 3);
    town.sources(everywhere(100.0, 100.0));
    let mut worst = [0.0f64; 5];
    let mut seen = 0;
    for tick in 0..5 * MINUTE {
        town.tick();
        if tick % 7 != 0 {
            continue;
        }
        for (id, entity) in town.live() {
            if let Some(off) = off_the_flow(&town, id, entity) {
                let minute = &mut worst[(tick / MINUTE) as usize];
                *minute = minute.max(off);
                seen += 1;
            }
        }
    }
    println!("nose from front, by minute: {worst:.4?} m in {seen} looks");
    assert_eq!(town.live().len(), 40);
    assert!(seen > 40_000, "{seen}");
    assert!(worst.iter().all(|off| *off < 0.05), "{worst:?}");
    assert!(worst[4] < worst[0] + 0.01, "{worst:?}");
}

#[test]
fn a_change_is_driven_where_the_flow_says() {
    // Two lanes one way, over a cell edge at 160 m, with one of them out to the left at the end:
    // a truck and an SUV stop in the other lane and leave it from there. The nose lies straight
    // ahead of the front axle, which is what the path leads, so it is a little beside the curve.
    let mut roads = Roads::default();
    let j = roads.junction(236.0, 0.0);
    roads.street(End::Open(100.0, 0.0), End::At(j), TWO_ONE_WAY);
    roads.street(End::At(j), End::Open(236.0, -300.0), ONE_WAY);
    let mut town = Town::new(roads.graph(), anywhere(), NoHooks);
    for (id, archetype, x) in [(0, 3, 150.0), (1, 2, 125.0)] {
        town.add(record(id, archetype, at(x, 1.75), 1));
    }
    town.sources(everywhere(200.0, 0.0));
    let mut worst = [(0.0f64, 0.0f64); 2];
    let mut over = [0; 2];
    for _ in 0..90 * HZ {
        town.tick();
        for (id, entity) in town.live() {
            let pose = town.flow().pose(&town.lanes, id).unwrap();
            let (x, z) = (pose.pos.0.x, pose.pos.0.z);
            if x < 221.0 {
                let k = id.0 as usize;
                let nose = town.slab(entity).nose();
                let ahead = (f64::from(pose.forward.x), f64::from(pose.forward.z));
                let off = (nose.0 - x, nose.1 - z);
                worst[k].0 = worst[k].0.max((off.0 * ahead.0 + off.1 * ahead.1).abs());
                worst[k].1 = worst[k].1.max((off.0 * ahead.1 - off.1 * ahead.0).abs());
                over[k] += u32::from(z.abs() < 1.7);
            }
        }
    }
    println!(
        "noses from fronts, along and across: {worst:.3?} m, ticks between the lanes {over:?}"
    );
    assert!(over.iter().all(|ticks| *ticks > 60), "{over:?}");
    assert!(
        worst.iter().all(|off| off.0 < 0.1 && off.1 < 0.15),
        "{worst:?}"
    );
}

#[test]
fn a_new_path_moves_nothing() {
    new_paths(grid(3, 100.0));
    new_paths(wide_grid(3, 100.0));
}

fn new_paths(roads: Roads) {
    let mut town = Town::new(roads.graph(), anywhere(), NoHooks);
    town.fill(40, 20.0, 4);
    town.sources(everywhere(100.0, 100.0));
    for _ in 0..HZ {
        town.tick();
    }
    #[derive(Clone, Copy)]
    struct Step {
        moved: f64,
        turned: f64,
        fresh: bool,
    }
    let mut last: BTreeMap<AgentId, (Slab, Vec<Step>)> = BTreeMap::new();
    let (mut looked, mut worst) = (0, (0.0f64, 0.0f64));
    for _ in 0..2 * MINUTE {
        let live = town.live();
        let before: Vec<_> = live.iter().map(|l| points(&town.world, l.1)).collect();
        town.populate();
        let after: Vec<_> = live.iter().map(|l| points(&town.world, l.1)).collect();
        town.world.run_schedule();
        for (k, (id, entity)) in live.iter().enumerate() {
            let now = town.slab(*entity);
            let (was, steps) = last.entry(*id).or_insert((now, Vec::new()));
            let cross = was.ahead.0 * now.ahead.1 - was.ahead.1 * now.ahead.0;
            let fresh = before[k] != after[k];
            if fresh {
                // It is begun where the car was, not caught up with from somewhere else.
                let goes = town.world.get::<KinematicPath>(*entity).unwrap().speed_mps;
                let speed = town.flow().pose(&town.lanes, *id).unwrap().speed_mps;
                assert!((goes - speed).abs() < 0.5, "{id:?}: {goes} for {speed}");
            }
            steps.push(Step {
                moved: far(was.middle, now.middle),
                turned: cross.asin().to_degrees(),
                fresh,
            });
            *was = now;
            let [.., a, b, c] = steps[..] else {
                continue;
            };
            if steps.len() > 3 && b.fresh {
                let beside = |of: fn(&Step) -> f64| {
                    let (x, y) = (of(&a), of(&c));
                    (x.min(y), x.max(y))
                };
                let over = |v: f64, (least, most): (f64, f64)| (least - v).max(v - most).max(0.0);
                worst.0 = worst.0.max(over(b.moved, beside(|s| s.moved)));
                worst.1 = worst.1.max(over(b.turned, beside(|s| s.turned)));
                looked += 1;
            }
        }
    }
    println!("{looked} new paths, off by {worst:.4?} m and degrees at most");
    assert!(looked > 300, "{looked}");
    assert!(worst.0 < 0.01 && worst.1 < 1.0, "{worst:?}");
}

#[test]
fn another_way_is_taken() {
    // Cars full of hurry on little streets: some wait for room behind a junction.
    let mut town = Town::new(grid(3, 60.0).graph(), anywhere(), NoHooks);
    town.fill(60, 9.0, 5);
    town.sources(everywhere(60.0, 60.0));
    let mut again = BTreeSet::new();
    let mut checked = 0;
    for tick in 0..6 * MINUTE {
        let live = town.live();
        let before: Vec<_> = live.iter().map(|l| points(&town.world, l.1)).collect();
        town.tick();
        for (k, (id, entity)) in live.iter().enumerate() {
            let pose = town.flow().pose(&town.lanes, *id).unwrap();
            if pose.speed_mps == 0.0 && points(&town.world, *entity) != before[k] {
                again.insert(*id);
            }
            if tick % 7 == 0
                && again.contains(id)
                && let Some(off) = off_the_flow(&town, *id, *entity)
            {
                assert!(off < 0.05, "{id:?} is {off} m off at {tick}");
                checked += 1;
            }
        }
    }
    println!("{} cars drew again, {checked} looks", again.len());
    assert!(!again.is_empty() && checked > 100, "{checked}");
}

/// The deepest any two vehicles are in each other, and who.
fn touches(town: &Town) -> Option<(f64, AgentId, AgentId)> {
    let live = town.live();
    let slabs: Vec<Slab> = live.iter().map(|l| town.slab(l.1)).collect();
    let mut worst: Option<(f64, AgentId, AgentId)> = None;
    for (i, a) in slabs.iter().enumerate() {
        for (j, b) in slabs.iter().enumerate().skip(i + 1) {
            if far(a.middle, b.middle) > a.half.1 + b.half.1 + 3.0 {
                continue;
            }
            let deep = a.overlap(b);
            if deep > 0.0 && worst.is_none_or(|w| deep > w.0) {
                worst = Some((deep, live[i].0, live[j].0));
            }
        }
    }
    worst
}

#[test]
fn vehicles_do_not_touch() {
    std::thread::scope(|scope| {
        for lights in [true, false] {
            scope.spawn(move || no_two_touch(grid(4, 100.0), lights));
            scope.spawn(move || {
                let changes = no_two_touch(wide_grid(4, 100.0), lights);
                assert!(changes >= 25, "{changes} changes");
            });
        }
    });
}

/// Gives how often a change of lanes began.
fn no_two_touch(roads: Roads, lights: bool) -> u32 {
    let mut town = Town::new(roads.graph(), anywhere(), NoHooks);
    if !lights {
        let junctions: Vec<_> = town.lanes.junctions().map(|(id, _, _)| id).collect();
        let traffic = town.world.resource_mut::<TrafficVehicles>().unwrap();
        for id in junctions {
            traffic
                .signals_mut()
                .set_plan(id, SignalPlan::none())
                .unwrap();
        }
    }
    town.fill(100, 18.0, 6);
    town.sources(everywhere(150.0, 150.0));
    let mut found: BTreeMap<(AgentId, AgentId), (f64, u64, Slab, Slab)> = BTreeMap::new();
    let (mut changes, mut changing) = (0, 0);
    for tick in 0..5 * MINUTE {
        town.tick();
        let now = town.flow().stats().changing;
        changes += now.saturating_sub(changing);
        changing = now;
        if tick % 5 != 0 {
            continue;
        }
        if let Some((deep, a, b)) = touches(&town) {
            let of = |id: AgentId| town.slab(town.entity(id.0).unwrap());
            let worst = found.entry((a, b)).or_insert((deep, tick, of(a), of(b)));
            if deep > worst.0 {
                *worst = (deep, tick, of(a), of(b));
            }
        }
    }
    assert_eq!(town.live().len(), 100);
    for ((a, b), (deep, tick, x, y)) in &found {
        println!("lights {lights}: {a:?} and {b:?} by {deep:.2} m at {tick}: {x:.1?} {y:.1?}");
    }
    assert!(found.is_empty(), "{} pairs touch", found.len());

    // The check sees two that are in each other.
    let live = town.live();
    let place = *town.world.get::<WorldTransform>(live[0].1).unwrap();
    town.world.insert(live[1].1, place).unwrap();
    assert!(touches(&town).is_some());
    println!("lights {lights}: {changes} changes");
    changes
}

/// What a camera sees; the planner's own cone is wider.
fn looking(pos: WorldPos, forward: Vec3) -> TierSource {
    TierSource {
        pos,
        view: Some(ViewCone::from_fov(forward, 1.2, 350.0)),
        velocity_mps: Vec3::ZERO,
    }
}

#[test]
fn cars_come_and_go_out_of_view() {
    let mut r = Roads::default();
    r.street(End::Open(0.0, 0.0), End::Open(2_400.0, 0.0), TWO_WAY);
    let mut town = Town::new(r.graph(), TierRules::default(), NoHooks);
    town.fill(120, 30.0, 7);
    let seeds: BTreeMap<AgentId, u64> = {
        let store = town.world.resource::<VirtualAgentStore>().unwrap();
        store
            .ids()
            .map(|id| (id, store.get(id).unwrap().seed))
            .collect()
    };
    let min_spawn_m = TierRules::default().min_spawn_m;
    let mut was: BTreeMap<AgentId, Slab> = BTreeMap::new();
    let mut came: BTreeMap<AgentId, u32> = BTreeMap::new();
    let mut went = 0;
    for tick in 0..5 * MINUTE {
        // Out for half the time, and back.
        let t = tick as f64 / f64::from(HZ);
        let (x, forward) = if t < 150.0 {
            (200.0 + 13.0 * t, Vec3::X)
        } else {
            (200.0 + 13.0 * (300.0 - t), -Vec3::X)
        };
        let eye = at(x, 0.0);
        town.sources(vec![looking(eye, forward)]);
        town.tick();
        // A camera's own field, without the margin.
        let narrow = ViewCone {
            forward,
            half_angle_rad: 0.6,
            range_m: 345.0,
        };
        let hidden = |slab: &Slab| {
            [slab.half.1, -slab.half.1].iter().all(|m| {
                let (x, z) = slab.along(*m);
                !narrow.sees(eye, at(x, z)) && far((x, z), (eye.0.x, 0.0)) >= min_spawn_m - 0.5
            })
        };
        let mut now = BTreeMap::new();
        for (id, entity) in town.live() {
            let slab = town.slab(entity);
            if !was.contains_key(&id) {
                assert!(hidden(&slab), "{id:?} comes in view at {tick}: {slab:?}");
                let member = town.world.get::<PopulationMember>(entity).unwrap();
                assert_eq!((member.id, member.appearance_seed), (id, seeds[&id]));
                *came.entry(id).or_default() += 1;
            }
            now.insert(id, slab);
        }
        for (id, slab) in was.iter().filter(|(id, _)| !now.contains_key(id)) {
            assert!(hidden(slab), "{id:?} goes in view at {tick}: {slab:?}");
            went += 1;
        }
        was = now;
    }
    let twice = came.values().filter(|n| **n > 1).count();
    println!("{} came, {twice} more than once, {went} went", came.len());
    assert!(came.len() > 60 && went > 40 && twice > 5);
}

#[test]
fn the_end_of_the_road() {
    let mut town = Town::new(cross(150.0).graph(), TierRules::default(), NoHooks);
    // On its way to the junction, and out of it to the end of one of three arms.
    town.add(record(0, 1, at(-60.0, 1.75), 1));
    let sees = |town: &mut Town, seen: bool| {
        let view = seen.then_some(ViewCone {
            forward: Vec3::Z,
            half_angle_rad: 4.0,
            range_m: 1_000.0,
        });
        let pos = WorldPos(euc_math::DVec3::new(0.0, 60.0, 260.0));
        town.sources(vec![TierSource {
            pos,
            view,
            velocity_mps: Vec3::ZERO,
        }]);
    };
    sees(&mut town, false);
    town.tick();
    let entity = town.entity(0).unwrap();
    sees(&mut town, true);
    for _ in 0..MINUTE {
        town.tick();
    }
    assert_eq!(town.flow().at_end(), [AgentId(0)]);
    assert_eq!(town.entity(0), Some(entity), "it stands while it is seen");
    let slab = town.slab(entity);
    assert!(far(slab.nose(), (0.0, 0.0)) > 140.0, "{slab:?}");

    sees(&mut town, false);
    let stats = town.tick();
    assert_eq!(stats.demoted, 1);
    assert!(town.world.get::<Vehicle>(entity).is_none());
    assert_eq!(town.flow().ids().count(), 0);
    let mut put_off = 0;
    for _ in 0..10 * HZ {
        put_off += town.tick().put_off;
    }
    assert!(town.live().is_empty(), "it is not put back there");
    assert!(put_off >= 4, "but tried each dwell: {put_off}");
}

#[test]
fn a_piece_of_street_too_short_for_a_car() {
    // The cells meet at 320, 6 m before the junction's line.
    let mut town = Town::new(grid(5, 100.0).graph(), anywhere(), NoHooks);
    let (lane, _) = lane_at(&town.lanes, 101.75, 316.0, 0.0, -1.0);
    assert!(town.lanes.lane(lane).unwrap().length_m() < 7.0);
    town.add(record(0, 3, at(101.75, 316.0), 1));
    town.sources(everywhere(200.0, 200.0));
    town.tick();
    let truck = town
        .entity(0)
        .expect("it comes on the lane behind the junction");
    let (_, z) = town.slab(truck).nose();
    assert!((270.0..280.0).contains(&z), "{z}");
}

#[test]
fn a_truck_goes_when_its_tail_is_out_of_view_too() {
    let mut r = Roads::default();
    r.street(End::Open(0.0, 0.0), End::Open(300.0, 0.0), ONE_WAY);
    let mut town = Town::new(r.graph(), TierRules::default(), NoHooks);
    town.add(record(0, 3, at(100.0, 0.0), 1));
    town.sources(everywhere(200.0, 60.0));
    town.tick();
    let entity = town.entity(0).unwrap();
    // It is within `min_spawn_m` of this one, who sees nothing.
    town.sources(everywhere(300.0, 5.0));
    for _ in 0..MINUTE {
        town.tick();
    }
    assert_eq!(town.flow().at_end(), [AgentId(0)]);
    let slab = town.slab(entity);
    let (nose, tail) = (slab.nose(), slab.along(-slab.half.1));
    assert!(far(nose, tail) > 8.0, "{slab:?}");

    // Across the road from its nose. The edge of the cone is `edge` round towards the tail.
    let eye = at(nose.0, nose.1 + 40.0);
    let to_tail = (nose.0 - tail.0).atan2(40.0) as f32;
    let look = |town: &mut Town, edge: f32| {
        let middle = edge + 0.3;
        let cone = ViewCone {
            forward: Vec3::new(-middle.sin(), 0.0, -middle.cos()),
            half_angle_rad: 0.3,
            range_m: 350.0,
        };
        town.sources(vec![TierSource {
            pos: eye,
            view: Some(cone),
            velocity_mps: Vec3::ZERO,
        }]);
        let sees = |p: (f64, f64)| cone.sees(eye, at(p.0, p.1));
        (sees(nose), sees(tail))
    };
    assert_eq!(look(&mut town, 0.5 * to_tail), (false, true));
    for _ in 0..10 * HZ {
        town.tick();
    }
    assert_eq!(town.entity(0), Some(entity), "its tail is seen");
    assert_eq!(look(&mut town, 1.2 * to_tail), (false, false));
    assert_eq!(town.tick().demoted, 1);
    assert_eq!(town.entity(0), None);
}

#[test]
fn a_street_unloads() {
    let mut town = Town::new(grid(3, 100.0).graph(), anywhere(), NoHooks);
    town.fill(40, 20.0, 8);
    let see = |town: &mut Town, seen: bool| {
        let view = seen.then_some(ViewCone {
            forward: Vec3::Z,
            half_angle_rad: 4.0,
            range_m: 1_000.0,
        });
        let pos = at(100.0, 100.0);
        town.sources(vec![TierSource {
            pos,
            view,
            velocity_mps: Vec3::ZERO,
        }]);
    };
    see(&mut town, false);
    for _ in 0..10 * HZ {
        town.tick();
    }
    see(&mut town, true);
    let all: BTreeSet<AgentId> = town.live().iter().map(|l| l.0).collect();
    assert_eq!(all.len(), 40);
    assert!(town.lanes.remove_chunk(chunk_at(100.0, 200.0)));
    town.tick();
    let left: BTreeSet<AgentId> = town.flow().ids().collect();
    let lost: Vec<AgentId> = all.difference(&left).copied().collect();
    assert!(!lost.is_empty() && !left.is_empty(), "{lost:?}");
    let places = |town: &Town, ids: &[AgentId]| -> Vec<(f64, f64)> {
        ids.iter()
            .map(|id| town.slab(town.entity(id.0).unwrap()).middle)
            .collect()
    };
    let rest: Vec<AgentId> = left.iter().copied().collect();
    let (stood, drove) = (places(&town, &lost), places(&town, &rest));
    for _ in 0..20 * HZ {
        town.tick();
    }
    assert_eq!(places(&town, &lost), stood, "seen, they stand");
    let moved = places(&town, &rest);
    let on = moved
        .iter()
        .zip(&drove)
        .filter(|(a, b)| far(**a, **b) > 10.0);
    assert!(on.count() * 2 > rest.len(), "the others drive on");
    see(&mut town, false);
    town.tick();
    for id in &lost {
        assert_eq!(town.entity(id.0), None, "{id:?} is a record again");
        let store = town.world.resource::<VirtualAgentStore>().unwrap();
        assert_eq!(store.get(*id).unwrap().tier, PopTier::Virtual);
    }
}

#[test]
fn the_game_takes_a_car() {
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Takes {
        Nothing,
        ItsFidelity,
        Its,
        ItsPath,
    }
    for takes in [
        Takes::Nothing,
        Takes::ItsFidelity,
        Takes::Its,
        Takes::ItsPath,
    ] {
        // One street with an end. The first car stands there, the second behind it.
        let mut r = Roads::default();
        r.street(End::Open(0.0, 0.0), End::Open(300.0, 0.0), ONE_WAY);
        let mut town = Town::new(r.graph(), anywhere(), NoHooks);
        ground(&mut town.world, 1_000.0);
        town.add(record(0, 1, at(100.0, 0.0), 1));
        town.add(record(1, 1, at(80.0, 0.0), 1));
        let seen = TierSource {
            pos: at(150.0, 50.0),
            view: Some(ViewCone {
                forward: Vec3::X,
                half_angle_rad: 4.0,
                range_m: 1_000.0,
            }),
            velocity_mps: Vec3::ZERO,
        };
        town.sources(everywhere(150.0, 50.0));
        town.tick();
        town.sources(vec![seen]);
        for _ in 0..MINUTE {
            town.tick();
        }
        assert_eq!(town.flow().ids().count(), 2);
        let first = town.entity(0).unwrap();
        match takes {
            Takes::Nothing => {}
            Takes::ItsFidelity => {
                town.world.get_mut::<Vehicle>(first).unwrap().fidelity = Fidelity::Full;
            }
            Takes::Its => {
                town.world.despawn(first).unwrap();
            }
            Takes::ItsPath => {
                town.world.remove::<KinematicPath>(first).unwrap();
            }
        }
        let second = town.entity(1).unwrap();
        let x = town.slab(second).middle.0;
        for _ in 0..10 * HZ {
            town.tick();
        }
        let moved = town.slab(second).middle.0 - x;
        if takes == Takes::Nothing {
            assert_eq!(town.flow().ids().count(), 2);
            assert!(moved.abs() < 0.01, "{moved}");
            continue;
        }
        let left: Vec<AgentId> = town.flow().ids().collect();
        assert_eq!(left, [AgentId(1)], "{takes:?}");
        assert!(town.world.get::<KinematicPath>(first).is_none());
        // It drives on when the first is gone, and not into it while it stands there.
        if takes == Takes::Its {
            assert!(moved > 4.0, "{moved}");
        } else {
            assert!(moved.abs() < 0.5, "{takes:?}: {moved}");
        }
        assert_eq!(town.entity(0).is_some(), takes != Takes::Its);
    }
}

#[test]
fn other_vehicles_are_as_before() {
    let mut town = Town::new(grid(3, 100.0).graph(), anywhere(), NoHooks);
    let (x, z) = (50.0, 1.75);
    town.add(record(0, 9, at(x, z), 1));
    town.add(record(1, 2, at(x, z + 100.0), 1));
    town.sources(everywhere(100.0, 100.0));
    town.tick();
    let [other, car] = [0, 1].map(|id| town.entity(id).unwrap());
    assert!(town.world.get::<Vehicle>(other).is_none());
    let vehicle = town.world.get::<Vehicle>(car).unwrap();
    assert_eq!(
        (vehicle.model, vehicle.fidelity),
        (SUV, Fidelity::Kinematic)
    );
    assert!(town.world.get::<VehicleLod>(car).is_none());

    // With no table and no lanes the two calls are one.
    let run = |on_lanes: bool| {
        let mut town = Town::new(LaneGraph::new(LaneSettings::default()), anywhere(), NoHooks);
        town.world.remove_resource::<TrafficVehicles>().unwrap();
        for id in 0..200 {
            let mut agent = record(id, 1, at(3.0 * id as f64, 40.0), 1);
            agent.motion = euc_population::VirtualMotion::Travel {
                from: agent.pos,
                to: at(600.0 - 3.0 * id as f64, 0.0),
                depart_tick: 0,
                arrive_tick: 400 + id,
                dwell_ticks: 50,
                route: None,
            };
            town.add(agent);
        }
        let mut hashes = Vec::new();
        for tick in 1..=600u64 {
            let pos = at(tick as f64 * 2.0 - 500.0, 0.0);
            town.world
                .insert_resource(PopulationSources(vec![TierSource {
                    pos,
                    view: None,
                    velocity_mps: Vec3::ZERO,
                }]));
            if on_lanes {
                population_tick_on_lanes(&mut town.world, tick, &mut town.lanes, None);
            } else {
                population_tick(&mut town.world, tick, &mut NoRouter, None);
            }
            let store = town.world.resource::<VirtualAgentStore>().unwrap();
            let live = town.world.resource::<LiveMembers>().unwrap();
            let stats = *town.world.resource::<PopulationStats>().unwrap();
            hashes.push((store.state_hash(), live.iter().collect::<Vec<_>>(), stats));
        }
        hashes
    };
    let lanes = run(true);
    assert!(lanes.iter().any(|(_, live, _)| live.len() > 50));
    assert_eq!(lanes, run(false));
}

#[test]
fn no_road_no_car() {
    let mut r = Roads::default();
    r.street(End::Open(0.0, 0.0), End::Open(600.0, 0.0), TWO_WAY);
    let mut town = Town::new(r.graph(), anywhere(), NoHooks);
    for id in 0..400 {
        town.add(record(id, 1, at(50.0 + id as f64 * 0.5, 22.0), 1));
    }
    let walks = |id: u64| {
        VirtualAgent::new(
            AgentId(id),
            AgentKind::Pedestrian,
            ArchetypeId(4),
            1,
            at(50.0 + (id - 1_000) as f64 * 0.5, 60.0),
            ActivityRef(1),
            u64::MAX,
        )
    };
    for id in 1_000..1_400 {
        town.add(walks(id));
    }
    town.sources(everywhere(170.0, 0.0));
    let dwell = TierRules::default().dwell_ticks;
    let mut put_off = 0;
    for tick in 1..=3 * dwell {
        let stats = town.tick();
        if tick <= 10 {
            assert_eq!(stats.promoted, 40, "at {tick}");
        }
        put_off += stats.put_off;
        if tick % dwell == 0 {
            assert_eq!(u64::from(put_off), 400 * (tick / dwell));
        }
    }
    assert_eq!(town.live().len(), 400);
    assert_eq!(town.flow().ids().count(), 0);
}

#[test]
fn without_lanes_cars_stand() {
    let mut town = Town::new(grid(3, 100.0).graph(), anywhere(), NoHooks);
    town.fill(30, 20.0, 9);
    town.sources(everywhere(100.0, 100.0));
    for _ in 0..10 * HZ {
        town.tick();
    }
    let speeds = |town: &Town| -> Vec<f32> {
        let of = |l: &(AgentId, Entity)| town.world.get::<KinematicPath>(l.1).unwrap().speed_mps;
        town.live().iter().map(of).collect()
    };
    let places =
        |town: &Town| -> Vec<Slab> { town.live().iter().map(|l| town.slab(l.1)).collect() };
    let driving = speeds(&town);
    assert!(driving.iter().filter(|v| **v > 1.0).count() > 5);
    let before = places(&town);
    town.add(record(99, 1, at(50.0, 1.75), 1));
    for _ in 0..HZ {
        town.tick += 1;
        population_tick(&mut town.world, town.tick, &mut NoRouter, None);
        town.world.run_schedule();
        assert!(speeds(&town).iter().all(|v| *v == 0.0));
    }
    assert_eq!(town.entity(99), None, "none comes without a road");
    for (a, b) in before.iter().zip(places(&town)) {
        assert!(far(a.middle, b.middle) < 1.0e-6);
    }
    let mut was = places(&town);
    for _ in 0..5 {
        town.tick();
        let now = places(&town);
        for (k, (a, b)) in was.iter().zip(&now).enumerate().take(30) {
            let speed = f64::from(driving[k]);
            assert!(far(a.middle, b.middle) < (speed + 1.5) / f64::from(HZ) + 0.01);
        }
        was = now;
    }
    assert!(speeds(&town).iter().filter(|v| **v > 0.1).count() > 5);
}

#[test]
fn nothing_is_added_to_the_schedule() {
    let names = |world: &World| -> Vec<String> {
        let order = world.planned_order(ScheduleLabel::Tick);
        order.iter().map(|n| n.to_string()).collect()
    };
    let bare = names(&world_of_vehicles(0));
    assert!(!bare.is_empty());
    let mut town = Town::new(grid(3, 100.0).graph(), anywhere(), NoHooks);
    town.fill(10, 20.0, 1);
    town.sources(everywhere(100.0, 100.0));
    for _ in 0..HZ {
        town.tick();
    }
    assert_eq!(town.live().len(), 10);
    assert_eq!(names(&town.world), bare);
}

#[test]
fn the_same_seed_the_same_town() {
    let run = |workers: usize, seed: u64| {
        let mut town = Town::with_workers(grid(3, 100.0).graph(), anywhere(), NoHooks, workers);
        town.fill(40, 20.0, seed);
        town.sources(everywhere(100.0, 100.0));
        for _ in 0..40 * HZ {
            town.tick();
        }
        let store = town.world.resource::<VirtualAgentStore>().unwrap();
        let bits = |(id, entity): &(AgentId, Entity)| {
            let at = town.world.get::<WorldTransform>(*entity).unwrap();
            let (p, q) = (at.position.0, at.rotation);
            (
                *id,
                [p.x, p.y, p.z].map(f64::to_bits),
                [q.x, q.y, q.z, q.w].map(f32::to_bits),
            )
        };
        let places: Vec<_> = town.live().iter().map(bits).collect();
        (town.flow().state_hash(), store.state_hash(), places)
    };
    let one = run(0, 11);
    assert_eq!(one.2.len(), 40);
    assert_eq!(one, run(3, 11));
    assert_ne!(one.0, run(0, 12).0);
}

/// What the hook found on the entity.
struct Found(bool);

impl Component for Found {}

struct Looks;

impl MemberHooks for Looks {
    fn spawned(&self, world: &mut World, entity: Entity, _: &PopulationMember, pos: WorldPos) {
        let has = world.get::<Vehicle>(entity).is_some()
            && world.get::<KinematicPath>(entity).is_some()
            && world
                .get::<WorldTransform>(entity)
                .is_some_and(|at| at.position.distance(pos) < 6.0);
        world.insert(entity, Found(has)).unwrap();
    }
}

#[test]
fn the_hook_runs_with_the_car_there() {
    let lanes = grid(3, 100.0).graph();
    let (lane, _) = lane_at(&lanes, 50.0, 1.75, 1.0, 0.0);
    assert!(lanes.lane(lane).is_some());
    let mut town = Town::new(lanes, anywhere(), Looks);
    town.fill(10, 20.0, 2);
    town.sources(everywhere(100.0, 100.0));
    for _ in 0..5 {
        town.tick();
    }
    assert_eq!(town.live().len(), 10);
    for (_, entity) in town.live() {
        assert!(town.world.get::<Found>(entity).unwrap().0);
    }
}

#[test]
fn a_model_that_does_not_fit_brings_nobody() {
    let mut town = Town::new(grid(3, 100.0).graph(), anywhere(), NoHooks);
    let mut table = models();
    table.get_mut(&ArchetypeId(2)).unwrap().vehicle = euc_asset_db::AssetId(77);
    town.world
        .insert_resource(TrafficVehicles::new(HZ, table.clone()).unwrap());
    town.fill(10, 20.0, 2);
    town.sources(everywhere(100.0, 100.0));
    for _ in 0..10 {
        town.tick();
    }
    assert_eq!(
        town.live().len(),
        6,
        "all but the four of the model nobody has"
    );
    table.get_mut(&ArchetypeId(1)).unwrap().driver.min_gap_m = 0.0;
    assert!(TrafficVehicles::new(HZ, table).is_err());
    assert!(TrafficVehicles::new(0, models()).is_err());
}
