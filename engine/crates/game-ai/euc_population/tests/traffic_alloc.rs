//! A warm traffic tick allocates nothing (POP-02, POP-16): signals and cars, with lights
//! and without, cars that change lanes too, and 64 road users (POP-27), once the step's scratch
//! has grown to the cars; nor do the bodies of the cars near a source (POP-28), in a tick in which
//! none comes or goes, with vehicles beside them that might strike one (POP-29); nor do cars on
//! trips, in a tick in which none plans (POP-23), also while it is measured how full the lanes are
//! (POP-20). Cars at the kerb allocate no more than those that
//! change lanes (POP-25). Its own test
//! binary without libtest's harness, so nothing else allocates while the counting allocator counts.

#[path = "support/roads.rs"]
mod roads;
#[path = "support/town.rs"]
mod town;

use euc_math::{DVec3, Rng, StreamId, Vec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_nav::{LaneGraph, LaneId};
use euc_population::{
    send_member, ActivityRef, AgentId, DensityCurve, DriverParams, Errand, NoHooks, ParkedCars,
    PopulationProfile, RoadUser, SignalPlan, Traffic, TrafficCar, TrafficFlow, TrafficVehicles,
};
use euc_vehicles::{has_path_body, spawn_standing_vehicle, Fidelity};
use town::{anywhere, everywhere, ground, Town, HATCHBACK};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn main() {
    for lights in [true, false] {
        warm_ticks(lights, roads::grid(4, 100.0));
        warm_ticks(lights, roads::wide_grid(4, 100.0));
    }
    bodies();
    trips(false);
    trips(true);
    searches();
    kerbs();
}

/// Twenty cars that are sent where no way leads: a tick in which one's search only goes on, or ends
/// in vain, allocates nothing.
fn searches() {
    let mut r = roads::grid(20, 100.0);
    let (from, to) = (
        roads::End::Open(600.0, -200.0),
        roads::End::Open(1_200.0, -200.0),
    );
    r.street(from, to, roads::TWO_WAY);
    let mut rules = anywhere();
    rules.distances.minimal_m = 5_000.0;
    let mut town = Town::new(r.graph(), rules, NoHooks);
    for id in 0..20 {
        let place = town::at(
            450.0 + 100.0 * (id % 10) as f64,
            1.75 + 100.0 * (id / 10) as f64,
        );
        town.add(town::record(id, 1, place, id));
    }
    town.sources(everywhere(950.0, 950.0));
    for _ in 0..10 * town::HZ {
        town.populate();
    }
    for (id, _) in town.live() {
        let errand = Errand {
            activity: ActivityRef(2),
            destination: town::at(900.0, -205.0),
            dwell_s: 0.0,
        };
        send_member(&mut town.world, id, errand, false).unwrap();
    }
    town.populate();
    assert_eq!(town.live().len(), 20);
    let mut traffic = Traffic::new(town::HZ).unwrap();
    traffic.flow = town.flow().clone();
    let mut spent = Vec::with_capacity(40_000);
    // One that has come over 800 m from there finds a way for the first part, and a plan allocates.
    let place = town::at(900.0, -205.0);
    let is_far = |flow: &TrafficFlow, lanes: &LaneGraph| {
        let pose = |id| flow.pose(lanes, AgentId(id));
        (0..20).any(|id| pose(id).is_some_and(|p| p.pos.distance(place) > 790.0))
    };
    let mut far = 0;
    while traffic.flow.stats().trips > 0 || spent.is_empty() {
        let before = GLOBAL.report().allocations;
        traffic.step(&mut town.lanes);
        let took = GLOBAL.report().allocations - before;
        if took > 0 && is_far(&traffic.flow, &town.lanes) {
            far += 1;
            spent.push(0);
        } else {
            spent.push(took);
        }
        assert!(spent.len() < 40_000);
    }
    let late = &spent[spent.len() / 3..];
    let some = late.iter().filter(|n| **n > 0).count();
    println!(
        "traffic_alloc: ok, all gave up after {} ticks, {some} of the last {} allocated",
        spent.len(),
        late.len()
    );
    assert!(some == 0 && spent.len() > 1_000 && far < 10, "{far}");
}

/// Cars that pull in to the kerb, stand there and pull out allocate no more than cars that change
/// lanes do.
fn kerbs() {
    let mut town = Town::new(roads::parked_grid(4, 4, 100.0).graph(), anywhere(), NoHooks);
    ground(&mut town.world, 1_000.0);
    let empty = PopulationProfile {
        parked: DensityCurve::flat(0.0),
        ..town::profile("empty", 0.0, town::MIX)
    };
    town.dense(empty, Vec::new(), 1);
    let vehicles = town::models().into_iter().map(|(a, m)| (a, m.vehicle));
    let vehicles = vehicles.collect();
    town.world.insert_resource(ParkedCars::new(5, vehicles));
    town.fill(60, 16.0, 1);
    town.sources(everywhere(150.0, 150.0));
    for _ in 0..60 * town::HZ {
        town.tick();
    }
    let mut rng = Rng::stream(1, StreamId(1));
    // Of the ticks in which one pulls, one stands at the kerb, and one changes lanes.
    let mut spent: [Vec<u64>; 3] = Default::default();
    for tick in 0..4 * 60 * town::HZ {
        // Every 2 s one of twenty is sent to a stop in the street that it is in.
        if tick % (2 * town::HZ) == 0 {
            let id = AgentId(u64::from(tick / (2 * town::HZ) % 20));
            let free = town.world.resource::<TrafficVehicles>().unwrap().trip(id);
            if let (None, Some(entity)) = (free, town.entity(id.0)) {
                let (x, z) = town.slab(entity).middle;
                let errand = Errand {
                    activity: ActivityRef(2),
                    destination: town::at(x + 40.0 * f64::from(rng.f32()), z),
                    dwell_s: 5.0,
                };
                send_member(&mut town.world, id, errand, true).unwrap();
            }
        }
        let before = GLOBAL.report().allocations;
        town.populate();
        let took = GLOBAL.report().allocations - before;
        town.world.run_schedule();
        let stats = town.flow().stats();
        match (stats.pulling, stats.at_kerb, stats.changing) {
            (1.., ..) => spent[0].push(took),
            (0, 1.., _) => spent[1].push(took),
            (0, 0, 1..) => spent[2].push(took),
            _ => {}
        }
    }
    let [pulls, stands, changes] = spent.map(|mut of| {
        of.sort_unstable();
        (of.len(), of[of.len() / 2], of[of.len() - 1])
    });
    println!(
        "traffic_alloc: ok, {} ticks with cars on their way to or from the kerb",
        pulls.0
    );
    assert!(pulls.0 > 1_000 && stands.0 > 500 && changes.0 > 500);
    // As much as usual, and never more than the most in the others.
    assert!(pulls.1 == changes.1 && stands.1 == changes.1, "{changes:?}");
    assert!(pulls.2.max(stands.2) <= changes.2, "{pulls:?} {stands:?}");
}

/// Cars that are on trips: in one tick of three one may plan, and the others allocate nothing.
fn trips(keeps_clear: bool) {
    let mut town = Town::new(roads::grid(4, 100.0).graph(), anywhere(), NoHooks);
    town.fill(150, 16.0, 1);
    town.sources(everywhere(150.0, 150.0));
    for _ in 0..10 * town::HZ {
        town.populate();
    }
    // To the far side of the town, so that they are under way for long.
    let mut rng = Rng::stream(1, StreamId(1));
    for (id, entity) in town.live() {
        let (x, z) = town.slab(entity).middle;
        let across = |m: f64| if m < 150.0 { 300.0 } else { 0.0 };
        let along = 20.0 + 60.0 * f64::from(rng.f32());
        let errand = Errand {
            activity: ActivityRef(2),
            destination: town::at(across(x), (across(z) - along).abs()),
            dwell_s: 0.0,
        };
        send_member(&mut town.world, id, errand, false).unwrap();
    }
    town.populate();
    let mut traffic = Traffic::new(town::HZ).unwrap();
    traffic.flow = town.flow().clone();
    traffic.flow.measure_congestion(keeps_clear);
    traffic.step(&mut town.lanes);
    let sent = traffic.flow.stats().trips;
    assert!(sent > 100, "{sent}");
    for _ in 0..3_600 {
        traffic.step(&mut town.lanes);
    }
    // Which of three ticks in a row it is that plans is seen from what they allocate.
    let mut spent = [[0u64; 600]; 3];
    for i in 0..1_800 {
        let before = GLOBAL.report().allocations;
        traffic.step(&mut town.lanes);
        spent[i % 3][i / 3] = GLOBAL.report().allocations - before;
    }
    let left = traffic.flow.stats().trips;
    let mut planned = spent.map(|of| of.iter().filter(|n| **n > 0).count());
    println!("traffic_alloc: ok, keeps clear {keeps_clear}, {left} still on trips, {planned:?} ticks with a plan");
    planned.sort_unstable();
    assert!(left > 50 && planned[..2] == [0, 0] && planned[2] > 5);
}

/// The same streets with bodies and without: a tick in which no body comes or goes allocates as
/// much in both.
fn bodies() {
    let mut towns = [64, 0].map(|most| {
        let mut town = Town::new(roads::grid(4, 100.0).graph(), anywhere(), NoHooks);
        ground(&mut town.world, 1_000.0);
        town.fill(150, 16.0, 1);
        let traffic = town.world.resource_mut::<TrafficVehicles>().unwrap();
        traffic.max_bodies = most;
        let near = [(70.0, 70.0), (230.0, 230.0), (70.0, 230.0), (230.0, 70.0)];
        let near = near.iter().flat_map(|at| everywhere(at.0, at.1));
        town.sources(near.collect());
        town.tick();
        // Eight real ones at the kerbs, that everybody passes.
        for i in 0..8 {
            let (x, z) = (
                40.0 + 60.0 * f64::from(i % 4),
                5.0 + 100.0 * f64::from(i / 4),
            );
            let (full, turned) = (Fidelity::Full, std::f32::consts::FRAC_PI_2);
            let place = town::at(x, z);
            spawn_standing_vehicle(&mut town.world, HATCHBACK, place, turned, full).unwrap();
        }
        for _ in 0..60 * town::HZ {
            town.tick();
        }
        town
    });
    let having = |town: &Town| -> Vec<AgentId> {
        let live = town.live().into_iter();
        let live = live.filter(|l| has_path_body(&town.world, l.1));
        live.map(|l| l.0).collect()
    };
    let (mut still, mut came, mut most) = (0, 0, 0);
    for _ in 0..1_200 {
        let before = having(&towns[0]);
        let spent = towns.each_mut().map(|town| {
            let before = GLOBAL.report().allocations;
            town.populate();
            let spent = GLOBAL.report().allocations - before;
            town.world.run_schedule();
            spent
        });
        most = most.max(before.len());
        if having(&towns[0]) == before {
            assert_eq!(spent[0], spent[1], "a warm tick with bodies allocated");
            still += 1;
        } else {
            came += u32::from(spent[0] > spent[1]);
        }
    }
    println!("traffic_alloc: ok, {still} ticks with up to {most} bodies, 0 allocations");
    assert!(still > 400 && most == 64);
    // The count sees a body that comes.
    assert!(came > 0);
}

fn warm_ticks(lights: bool, roads: roads::Roads) {
    let mut g = roads.graph();
    let mut traffic = Traffic::new(60).unwrap();
    if !lights {
        for (junction, _, _) in g.junctions() {
            let none = SignalPlan::none();
            traffic.signals.set_plan(junction, none).unwrap();
        }
    }
    let lanes: Vec<LaneId> = g
        .lanes()
        .filter(|(_, l)| l.length_m() > 25.0)
        .map(|(id, _)| id)
        .collect();
    let car = |id: u64, lane: LaneId, s_m: f32| TrafficCar {
        id: AgentId(id),
        seed: id,
        lane,
        s_m,
        speed_mps: 0.0,
        length_m: 4.5,
        width_m: 1.8,
        driver: DriverParams::default(),
    };
    for (id, lane) in (0..).zip(&lanes) {
        traffic.flow.insert(&g, car(id, *lane, 20.0)).unwrap();
    }
    for _ in 0..3_600 {
        traffic.step(&mut g);
    }
    let turned = traffic.flow.state_hash();
    let before = GLOBAL.report();
    let mut changing = 0;
    for _ in 0..3_600 {
        traffic.step(&mut g);
        changing += traffic.flow.stats().changing;
    }
    let allocations = GLOBAL.report().allocations - before.allocations;
    assert_ne!(traffic.flow.state_hash(), turned, "nothing moved");
    assert_eq!(allocations, 0, "3,600 warm ticks allocated");
    assert!(changing > 0, "nobody changed lanes");

    // People who cross, 64 of them, in the streets along x and along z.
    let mut people = [RoadUser::person(WorldPos::default(), Vec3::ZERO); 64];
    let mut walk = |traffic: &mut Traffic, tick: u32| {
        for (i, person) in people.iter_mut().enumerate() {
            let across = f64::from((tick + 97 * i as u32) % 1_800) / 100.0 - 9.0;
            let along = 30.0 + 100.0 * (i % 3) as f64 + 5.0 * (i % 8) as f64;
            let street = 100.0 * (i / 2 % 4) as f64;
            let (x, z) = if i % 2 == 0 {
                (along, street + across)
            } else {
                (street + across, along)
            };
            let way = if i % 2 == 0 { Vec3::Z } else { Vec3::X };
            *person = RoadUser::person(WorldPos(DVec3::new(x, 0.0, z)), way * 0.6);
        }
        traffic.flow.set_road_users(&people);
    };
    for tick in 0..3_600 {
        walk(&mut traffic, tick);
        traffic.step(&mut g);
    }
    let before = GLOBAL.report();
    let mut blocked = 0;
    for tick in 0..3_600 {
        walk(&mut traffic, tick);
        traffic.step(&mut g);
        blocked += traffic.flow.stats().blocked;
    }
    let allocations = GLOBAL.report().allocations - before.allocations;
    assert_eq!(allocations, 0, "3,600 warm ticks with road users allocated");
    assert!(blocked > 0, "nobody stopped for them");
    traffic.flow.set_road_users(&[]);

    // The count sees a car more than there was room for.
    let mut allocations = 0;
    'more: for s_m in [5.0, 12.0, 19.0, 26.0] {
        for (id, lane) in (1_000 + s_m as u64 * 1_000..).zip(&lanes) {
            let before = GLOBAL.report();
            let put = traffic.flow.insert(&g, car(id, *lane, s_m)).is_ok();
            allocations += GLOBAL.report().allocations - before.allocations;
            if put && allocations > 0 {
                break 'more;
            }
        }
    }
    assert!(allocations > 0, "a new car was not counted");
    println!("traffic_alloc: ok, lights {lights}, 3,600 ticks, 0 allocations");
}
