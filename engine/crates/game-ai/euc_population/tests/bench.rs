//! The traffic and parking benches the perf gate reads (POP-02, POP-13, POP-17, POP-23, POP-27 to
//! POP-30),
//! against `verify/baselines/reference/euc_population.json` and the module spec's budget table. Run
//! them by hand optimised:
//! `cargo test --release -p euc_population --test bench -- --ignored --nocapture`.
//!
//! Each fixture is also checked in plain `cargo test`, so a bench never times something that
//! has quietly stopped doing its work.
// A benchmark reads the wall clock.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

#[path = "support/roads.rs"]
mod roads;
#[path = "support/town.rs"]
mod town;

use std::time::Instant;

use euc_ecs::{Component, Entity, World};
use euc_math::{DVec3, Quat, Rng, StreamId, Vec3, WorldPos};
use euc_nav::{LaneGraph, LaneKind, SignalState};
use euc_physics::{Velocity, WorldTransform};
use euc_population::{
    population_tick_on_lanes, send_member, ActivityRef, AgentId, AgentKind, ArchetypeId,
    DensityCurve, DriverParams, Errand, LaneRouter, LaneRoutes, MemberHooks, NoHooks, ParkedCars,
    ParkedStats, PopulationMember, PopulationProfile, PopulationTiers, RoadUser, RoadUsers,
    TierRules, TierSource, Traffic, TrafficCar, TrafficFlow, TrafficVehicles, TripEnd, ViewCone,
    VirtualAgent, VirtualAgentStore, VirtualPlanner, VirtualSim, VirtualSimConfig,
};
use euc_reflect::Reflect;
use euc_vehicles::{has_path_body, spawn_vehicle, Fidelity, KinematicPath, Vehicle, VehicleSpawn};
use euc_verify_harness::bench;
use town::Town;

const HZ: u32 = 60;
/// Ticks timed together: a tick when nothing changes would be all a single one measured.
const TICKS: u32 = 1_000;

/// 150 cars on the grid of 16 junctions, a minute in.
fn town() -> (LaneGraph, Traffic) {
    town_on(roads::grid(4, 100.0))
}

fn town_on(roads: roads::Roads) -> (LaneGraph, Traffic) {
    let mut g = roads.graph();
    let mut traffic = Traffic::new(HZ).unwrap();
    let mut id = 0;
    for step in 0..12 {
        let s_m = 5.5 + 12.0 * step as f32;
        for (lane, l) in g.lanes() {
            let car = TrafficCar {
                id: AgentId(id),
                seed: id,
                lane,
                s_m,
                speed_mps: 0.0,
                length_m: 4.5,
                width_m: 1.8,
                driver: DriverParams::default(),
            };
            if id < 150 && s_m < l.length_m() && traffic.flow.insert(&g, car).is_ok() {
                id += 1;
            }
        }
    }
    for _ in 0..60 * HZ {
        traffic.step(&mut g);
    }
    (g, traffic)
}

/// The signals of `side * side` junctions, most of four arms.
fn signals(side: usize) -> (LaneGraph, Traffic) {
    let mut g = roads::grid(side, 100.0).graph();
    let mut traffic = Traffic::new(HZ).unwrap();
    traffic.signals.update(&mut g, &traffic.flow);
    (g, traffic)
}

/// Types that a game has registered, each with one field.
macro_rules! registered {
    ($($name:ident)*) => {
        $(
            #[derive(Clone, Copy, Debug, PartialEq, Reflect)]
            struct $name {
                amount: f32,
            }
            impl Component for $name {}
        )*
        fn register_others(world: &mut World) {
            $(world.register_reflect::<$name>();)*
        }
    };
}
registered!(
    A0 A1 A2 A3 A4 A5 A6 A7 A8 A9 A10 A11 A12 A13 A14 A15 A16 A17 A18 A19
    B0 B1 B2 B3 B4 B5 B6 B7 B8 B9 B10 B11 B12 B13 B14 B15 B16 B17 B18 B19);

/// Puts four of them on each car.
struct Paint;

impl MemberHooks for Paint {
    fn spawned(&self, world: &mut World, entity: Entity, _: &PopulationMember, _: WorldPos) {
        world.insert(entity, A0 { amount: 1.0 }).unwrap();
        world.insert(entity, A9 { amount: 2.0 }).unwrap();
        world.insert(entity, B9 { amount: 3.0 }).unwrap();
        world.insert(entity, B19 { amount: 4.0 }).unwrap();
    }
}

/// [`town`]'s streets with 150 cars that are vehicles of three models.
fn town_of_vehicles() -> Town {
    let mut town = Town::new(roads::grid(4, 100.0).graph(), town::anywhere(), Paint);
    register_others(&mut town.world);
    town.fill(150, 16.0, 1);
    town.sources(town::everywhere(150.0, 150.0));
    // A record beside a busy line waits for its gap, so this is a minute or a little more.
    while town.tick < u64::from(60 * HZ) || town.live().len() < 150 {
        assert!(
            town.tick < u64::from(600 * HZ),
            "{} cars",
            town.live().len()
        );
        town.tick();
    }
    town
}

/// 2,025 junctions whose traffic is made, seen from a car that goes to and fro along a street in
/// the middle at 120 km/h.
struct Drive {
    town: Town,
    made: u32,
}

impl Drive {
    fn new() -> Self {
        let mut town = Town::new(roads::grid(45, 100.0).graph(), TierRules::default(), Paint);
        register_others(&mut town.world);
        town.dense(town::profile("all", 12.0, town::MIX), Vec::new(), 1);
        town.sources(town::everywhere(1_000.0, 2_200.0));
        for _ in 0..5 * HZ {
            town.tick();
        }
        let mut drive = Self { town, made: 0 };
        for _ in 0..5 * HZ {
            drive.look();
            drive.town.tick();
        }
        drive
    }

    fn look(&mut self) {
        let there_and_back = 33.0 * self.town.tick as f64 / f64::from(HZ) % 4_800.0;
        let (x, way) = if there_and_back < 2_400.0 {
            (1_000.0 + there_and_back, Vec3::X)
        } else {
            (5_800.0 - there_and_back, -Vec3::X)
        };
        self.town.sources(vec![TierSource {
            pos: town::at(x, 2_200.0),
            view: Some(ViewCone::from_fov(way, 1.4, 350.0)),
            velocity_mps: way * 33.0,
        }]);
    }

    /// A whole tick, and what population's part of it took in ms.
    fn tick(&mut self) -> f64 {
        self.look();
        let start = Instant::now();
        let stats = self.town.populate();
        let ms = start.elapsed().as_secs_f64() * 1_000.0;
        self.made += stats.made;
        self.town.world.run_schedule();
        ms
    }
}

/// Cars that are alive, and those of them whose vehicle moves.
fn moving(town: &Town) -> (usize, usize) {
    let live = town.live();
    let goes = |l: &&(AgentId, Entity)| {
        let path = town.world.get::<KinematicPath>(l.1);
        path.is_some_and(|p| p.speed_mps > 0.1)
    };
    (live.len(), live.iter().filter(goes).count())
}

#[test]
fn the_fixtures_do_their_work() {
    let (mut g, mut traffic) = town();
    assert_eq!(traffic.flow.stats().cars, 150);
    let before = traffic.flow.state_hash();
    traffic.step(&mut g);
    assert_ne!(traffic.flow.state_hash(), before);

    let (mut g, mut traffic) = signals(4);
    let slots: Vec<_> = g.signal_slots().collect();
    let state =
        |g: &LaneGraph| -> Vec<SignalState> { slots.iter().map(|s| g.signal_state(*s)).collect() };
    // Every arm of the 16 junctions has had green and red.
    let mut had = vec![(false, false); slots.len()];
    for _ in 0..40 * HZ {
        traffic.signals.update(&mut g, &traffic.flow);
        for (had, now) in had.iter_mut().zip(state(&g)) {
            had.0 |= now == SignalState::Green;
            had.1 |= now == SignalState::Red;
        }
    }
    assert!(had.iter().all(|h| *h == (true, true)), "{had:?}");
}

#[test]
fn the_vehicles_of_the_bench_drive() {
    let town = town_of_vehicles();
    let (live, moving) = moving(&town);
    assert_eq!(live, 150);
    assert!(moving > 40, "{moving}");
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_traffic_vehicles() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = bench::exclusive();
    let mut town = town_of_vehicles();
    // What bodies cost is `bench_traffic_bodies`'.
    set_most(&mut town, 0);
    town.tick();
    assert_eq!(bodies(&town), 0);
    let follow = |town: &Town| {
        let took = town.world.system_timings();
        took.iter().find(|t| t.0 == "vehicles.follow").unwrap().1
    };
    let (mut worst, mut ticks, before) = (0.0f64, 0u32, follow(&town));
    let samples: Vec<f64> = (0..bench::sample_count())
        .map(|_| {
            let mut spent = 0.0;
            for _ in 0..TICKS {
                town.tick += 1;
                let start = Instant::now();
                population_tick_on_lanes(&mut town.world, town.tick, &mut town.lanes, None);
                let ms = start.elapsed().as_secs_f64() * 1_000.0;
                worst = worst.max(ms);
                spent += ms;
                town.world.run_schedule();
                ticks += 1;
            }
            spent / f64::from(TICKS)
        })
        .collect();
    assert_eq!(moving(&town).0, 150);
    assert_eq!(bodies(&town), 0);
    bench::record("euc_population::bench_traffic_vehicles", "ms", &samples);
    let follow = (follow(&town) - before) as f64 / f64::from(ticks) * 1.0e-6;
    println!("worst tick {worst:.4} ms; beside it vehicles.follow takes {follow:.4} ms");

    // As a game has it. Not a budget.
    set_most(
        &mut town,
        TrafficVehicles::new(HZ, town::models()).unwrap().max_bodies,
    );
    for _ in 0..5 * HZ {
        town.tick();
    }
    let mut spent = 0.0;
    for _ in 0..5 * TICKS {
        town.tick += 1;
        let start = Instant::now();
        population_tick_on_lanes(&mut town.world, town.tick, &mut town.lanes, None);
        spent += start.elapsed().as_secs_f64() * 1_000.0;
        town.world.run_schedule();
    }
    assert!(bodies(&town) > 0);
    println!("{:.4} ms with bodies", spent / f64::from(5 * TICKS));
}

fn set_most(town: &mut Town, most: u32) {
    let traffic = town.world.resource_mut::<TrafficVehicles>();
    traffic.unwrap().max_bodies = most;
}

fn bodies(town: &Town) -> u32 {
    let traffic = town.world.resource::<TrafficVehicles>();
    traffic.unwrap().bodies()
}

/// [`town_of_vehicles`] on a floor twice, with bodies for the cars near two sources and without any.
struct Solid {
    with: Town,
    without: Town,
}

impl Solid {
    fn new() -> Self {
        let [with, without] = [64, 0].map(|most| {
            let mut town = town_of_vehicles();
            town::ground(&mut town.world, 1_000.0);
            set_most(&mut town, most);
            let near = [(90.0, 90.0), (210.0, 210.0)];
            town.sources(
                near.iter()
                    .flat_map(|at| town::everywhere(at.0, at.1))
                    .collect(),
            );
            for _ in 0..5 * HZ {
                town.tick();
            }
            town
        });
        Self { with, without }
    }

    /// What a whole tick took in ms, with bodies and without, the one or the other first.
    fn tick(&mut self) -> [f64; 2] {
        let mut took = [0.0; 2];
        let mut towns = [(0, &mut self.with), (1, &mut self.without)];
        if towns[0].1.tick % 2 == 0 {
            towns.reverse();
        }
        for (i, town) in towns {
            let start = Instant::now();
            town.tick();
            took[i] = start.elapsed().as_secs_f64() * 1_000.0;
        }
        took
    }
}

#[test]
fn the_bodies_of_the_bench_go_with_the_cars() {
    let solid = Solid::new();
    assert_eq!(bodies(&solid.without), 0);
    assert!(
        (20..=45).contains(&bodies(&solid.with)),
        "{}",
        bodies(&solid.with)
    );
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_traffic_bodies() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = bench::exclusive();
    let mut solid = Solid::new();
    let (mut worst, mut ticks, mut having) = ([0.0f64; 2], 0u32, 0);
    let samples: Vec<f64> = (0..bench::sample_count())
        .map(|_| {
            let mut spent = 0.0;
            for _ in 0..TICKS {
                let [with, without] = solid.tick();
                worst = [worst[0].max(with), worst[1].max(without)];
                spent += with - without;
                having += bodies(&solid.with);
                ticks += 1;
            }
            spent / f64::from(TICKS)
        })
        .collect();
    bench::record("euc_population::bench_traffic_bodies", "ms", &samples);
    let having = f64::from(having) / f64::from(ticks);
    let ms = samples.iter().sum::<f64>() / samples.len() as f64;
    println!(
        "{having:.1} bodies, {:.5} ms each; worst tick {:.4} ms with them, {:.4} ms without",
        ms / having,
        worst[0],
        worst[1]
    );
}

fn set_fidelity(town: &mut Town, all: &[Entity], fidelity: Fidelity) {
    for vehicle in all {
        let vehicle = town.world.get_mut::<Vehicle>(*vehicle);
        vehicle.unwrap().fidelity = fidelity;
    }
}

/// [`town_of_vehicles`] with 64 bodies twice, and 16 vehicles that pass close by. In one of the two
/// they are real ones while population runs, that may strike a car.
struct Passing {
    towns: [Town; 2],
    strikers: [Vec<Entity>; 2],
}

impl Passing {
    fn new() -> Self {
        let mut strikers = [Vec::new(), Vec::new()];
        let towns = [0, 1].map(|i: usize| {
            let mut town = town_of_vehicles();
            town::ground(&mut town.world, 1_000.0);
            let near = [(70.0, 70.0), (230.0, 230.0), (70.0, 230.0), (230.0, 70.0)];
            let near = near.iter().flat_map(|at| town::everywhere(at.0, at.1));
            town.sources(near.collect());
            for k in 0..16 {
                let spawn = VehicleSpawn {
                    fidelity: Fidelity::Kinematic,
                    ..VehicleSpawn::at(town::HATCHBACK, town::at(-90.0, 10.0 * f64::from(k)))
                };
                strikers[i].push(spawn_vehicle(&mut town.world, &spawn).unwrap());
            }
            for _ in 0..5 * HZ {
                town.tick();
            }
            town
        });
        Self { towns, strikers }
    }

    /// Puts each striker 0.4 m from the side of a car that has a body, as fast as that goes.
    fn pass(&mut self) {
        for (town, strikers) in self.towns.iter_mut().zip(&self.strikers) {
            let live = town.live().into_iter();
            let having = live.filter(|car| has_path_body(&town.world, car.1));
            let cars: Vec<Entity> = having.map(|car| car.1).step_by(4).collect();
            for (car, striker) in cars.into_iter().zip(strikers) {
                let slab = town.slab(car);
                let (x, z) = slab.middle;
                let ahead = Vec3::new(slab.ahead.0 as f32, 0.0, slab.ahead.1 as f32);
                let off = slab.half.0 + town.slab(*striker).half.0 + 0.4;
                let velocity = *town.world.get::<Velocity>(car).unwrap();
                let pos = town::at(x, z).offset(ahead.cross(Vec3::Y) * off as f32);
                let turn = (-ahead.x).atan2(-ahead.z);
                let place = WorldTransform {
                    position: pos,
                    rotation: Quat::from_axis_angle(Vec3::Y, turn),
                };
                town.world.insert(*striker, place).unwrap();
                town.world.insert(*striker, velocity).unwrap();
            }
        }
    }

    /// By how many ms those who may strike make population's tick longer.
    fn tick(&mut self) -> f64 {
        self.pass();
        let mut took = [0.0; 2];
        let first = self.towns[0].tick as usize % 2;
        for i in [first, 1 - first] {
            let town = &mut self.towns[i];
            if i == 0 {
                set_fidelity(town, &self.strikers[0], Fidelity::Full);
            }
            let start = Instant::now();
            town.populate();
            took[i] = start.elapsed().as_secs_f64() * 1_000.0;
            if i == 0 {
                set_fidelity(town, &self.strikers[0], Fidelity::Kinematic);
            }
            town.world.run_schedule();
        }
        took[0] - took[1]
    }

    /// One of them turns into the car beside it and strikes it: what population's tick takes in ms.
    fn crash(&mut self) -> f64 {
        self.pass();
        let town = &mut self.towns[0];
        let before = town.flow().ids().count();
        let striker = self.strikers[0][3];
        let ahead = town.slab(striker).ahead;
        let aside = Vec3::new(ahead.0 as f32, 0.0, ahead.1 as f32).cross(Vec3::Y);
        let turns = Velocity {
            linear: aside * -20.0,
            ..Velocity::default()
        };
        town.world.insert(striker, turns).unwrap();
        set_fidelity(town, &[striker], Fidelity::Full);
        let start = Instant::now();
        town.populate();
        let ms = start.elapsed().as_secs_f64() * 1_000.0;
        assert_eq!(town.flow().ids().count(), before - 1);
        ms
    }
}

#[test]
fn the_strikers_of_the_bench_pass_by() {
    let mut passing = Passing::new();
    for _ in 0..5 * HZ {
        passing.tick();
    }
    let [with, without] = &passing.towns;
    assert!(bodies(with) >= 60, "{}", bodies(with));
    assert_eq!(with.flow().state_hash(), without.flow().state_hash());
    passing.crash();
}

#[test]
#[ignore = "bench: run by hand in release"]
fn bench_crash_watch() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = bench::exclusive();
    let mut passing = Passing::new();
    let (mut worst, mut ticks, mut having) = (0.0f64, 0u32, 0);
    let samples: Vec<f64> = (0..bench::sample_count())
        .map(|_| {
            let mut spent = 0.0;
            for _ in 0..TICKS {
                let ms = passing.tick();
                worst = worst.max(ms);
                spent += ms;
                having += bodies(&passing.towns[0]);
                ticks += 1;
            }
            spent / f64::from(TICKS)
        })
        .collect();
    bench::record("euc_population::bench_crash_watch", "ms", &samples);
    println!(
        "{:.1} bodies and 16 who pass, worst tick {worst:.4} ms more; one with a crash {:.4} ms",
        f64::from(having) / f64::from(ticks),
        passing.crash()
    );
}

/// Sends each car on as soon as it is there.
struct Tour;

impl Tour {
    /// A place beside a street of the big town, 1 to 2 km from another.
    fn next(from: WorldPos, seed: u64, count: u32) -> Errand {
        let mut rng = Rng::stream(seed, StreamId(u64::from(count)));
        loop {
            let mut street = || f64::from(rng.range_u32(0..44)) * 100.0;
            let to = town::at(street() + 50.0, street() + 6.0);
            if (1_000.0..2_000.0).contains(&to.distance(from)) {
                return Errand {
                    activity: ActivityRef(2),
                    destination: to,
                    dwell_s: 0.0,
                };
            }
        }
    }
}

impl MemberHooks for Tour {
    fn arrived(&self, world: &mut World, _: Entity, member: &PopulationMember, _: TripEnd) {
        let store = world.resource::<VirtualAgentStore>().unwrap();
        let agent = store.get(member.id).unwrap();
        let errand = Self::next(agent.pos, agent.seed, agent.cursor);
        send_member(world, member.id, errand, false).unwrap();
    }
}

/// 150 cars in the middle of 2,025 junctions twice: on trips, and wandering.
struct Tours {
    towns: [Town; 2],
    /// What each car had left of its way, and since which tick it has none.
    left: Vec<(Option<u32>, u64)>,
    plans: u32,
    waited: u64,
}

impl Tours {
    fn new() -> Self {
        let mut towns = [true, false].map(|trips| {
            // However far they go, they stay alive.
            let mut rules = town::anywhere();
            rules.distances.minimal_m = 5_000.0;
            let mut town = Town::new(roads::grid(45, 100.0).graph(), rules, Tour);
            for id in 0..150 {
                let row = (id / 15) as f64;
                let place = town::at(1_550.0 + 100.0 * (id % 15) as f64, 1_801.75 + 100.0 * row);
                town.add(town::record(id, 1 + id as u32 % 3, place, id));
            }
            town.sources(town::everywhere(2_200.0, 2_200.0));
            set_most(&mut town, 0);
            while town.live().len() < 150 {
                assert!(town.tick < u64::from(60 * HZ));
                town.tick();
            }
            for (id, entity) in town.live() {
                let (x, z) = town.slab(entity).middle;
                let errand = Tour::next(town::at(x, z), id.0, 0);
                if trips {
                    send_member(&mut town.world, id, errand, false).unwrap();
                }
            }
            town
        });
        for town in &mut towns {
            for _ in 0..60 * HZ {
                town.tick();
            }
        }
        let tick = towns[0].tick;
        Self {
            towns,
            left: vec![(None, tick); 150],
            plans: 0,
            waited: 0,
        }
    }

    /// A whole tick, what population's part of it took in both in ms, and how many planned.
    fn tick(&mut self) -> ([f64; 2], u32) {
        let took = self.towns.each_mut().map(|town| {
            let start = Instant::now();
            town.populate();
            let ms = start.elapsed().as_secs_f64() * 1_000.0;
            town.world.run_schedule();
            ms
        });
        let traffic = self.towns[0].world.resource::<TrafficVehicles>().unwrap();
        let (tick, mut plans) = (self.towns[0].tick, 0);
        for (id, (was, since)) in self.left.iter_mut().enumerate() {
            let trip = traffic.trip(AgentId(id as u64));
            let now = trip.and_then(|trip| trip.junctions_left);
            plans += u32::from(now > *was);
            if now.is_some() {
                *since = tick;
            }
            self.waited = self.waited.max(tick - *since);
            *was = now;
        }
        self.plans += plans;
        (took, plans)
    }
}

#[test]
fn the_trips_of_the_bench_go_on() {
    let mut tours = Tours::new();
    for _ in 0..30 * HZ {
        tours.tick();
    }
    let [with, without] = tours.towns.each_ref().map(|town| {
        let stats = town.flow().stats();
        (stats.cars, stats.trips)
    });
    assert!(with.0 >= 148 && with.1 >= 145, "{with:?}");
    assert!(without.0 >= 148 && without.1 == 0, "{without:?}");
    assert!(tours.plans > 100, "{}", tours.plans);
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_trips() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = bench::exclusive();
    let mut tours = Tours::new();
    tours.tick();
    (tours.plans, tours.waited) = (0, 0);
    let (mut ticks, mut worst) = (0u32, [0.0f64; 2]);
    // What a tick in which one planned took more than the same tick of those that wander.
    let (mut planned, mut others) = (Vec::new(), Vec::new());
    let samples: Vec<f64> = (0..bench::sample_count())
        .map(|_| {
            let mut spent = 0.0;
            for _ in 0..TICKS {
                let (took, plans) = tours.tick();
                worst = [worst[0].max(took[0]), worst[1].max(took[1])];
                let more = took[0] - took[1];
                spent += more;
                ticks += 1;
                if plans > 0 {
                    planned.push(more);
                } else {
                    others.push(more);
                }
            }
            spent / f64::from(TICKS)
        })
        .collect();
    bench::record("euc_population::bench_trips", "ms", &samples);
    planned.sort_unstable_by(f64::total_cmp);
    others.sort_unstable_by(f64::total_cmp);
    let usual = others[others.len() / 2];
    println!(
        "{:.1} plans a second: median {:.4} ms, worst {:.4}; longest without a plan {:.2} s; worst tick {:.4} ms against {:.4}; other ticks {usual:.4} ms more",
        f64::from(tours.plans) / f64::from(ticks) * f64::from(HZ),
        planned[planned.len() / 2] - usual,
        planned[planned.len() - 1] - usual,
        tours.waited as f64 / f64::from(HZ),
        worst[0],
        worst[1],
    );
    print_congestion(tours);
    print_kerbs();
    print_in_vain();
}

/// The search for a way to a street that no way leads to, in the town of the bench (POP-33). The best
/// of five for each tick, for a single one may be the machine's. Not a budget.
fn print_in_vain() {
    let mut r = roads::grid(45, 100.0);
    let ends = [2_000.0, 2_500.0].map(|x| roads::End::Open(x, -200.0));
    r.street(ends[0], ends[1], roads::TWO_WAY);
    let mut town = Town::new(r.graph(), town::anywhere(), NoHooks);
    town.sources(town::everywhere(2_250.0, 1.75));
    town.add(town::record(0, 1, town::at(2_230.0, 1.75), 0));
    town.populate();
    town.populate();
    let errand = Errand {
        activity: ActivityRef(2),
        destination: town::at(2_250.0, -205.0),
        dwell_s: 0.0,
    };
    send_member(&mut town.world, AgentId(0), errand, false).unwrap();
    town.populate();
    let mut best = vec![f64::INFINITY; 60 * HZ as usize];
    for _ in 0..5 {
        let mut traffic = Traffic::new(HZ).unwrap();
        let mut lanes = town.lanes.clone();
        // The first step of all looks at every junction.
        traffic.step(&mut lanes);
        traffic.flow = town.flow().clone();
        for best in &mut best {
            let start = Instant::now();
            traffic.step(&mut lanes);
            *best = best.min(start.elapsed().as_secs_f64() * 1_000.0);
        }
    }
    best.sort_unstable_by(f64::total_cmp);
    let usual = best[best.len() / 2];
    let searched: Vec<f64> = best
        .iter()
        .copied()
        .filter(|ms| *ms > usual + 0.1)
        .collect();
    println!(
        "a place that no way leads to: {} ticks of searching, median {:.4} ms, worst {:.4}; other ticks {usual:.4}",
        searched.len(),
        searched[searched.len() / 2],
        best[best.len() - 1],
    );
}

/// What it costs to measure how full the lanes are (POP-20): the town of the bench beside itself.
/// The ways that the cars take change with it. Not a budget.
fn print_congestion(tours: Tours) {
    const TICKS: usize = 1_800;
    let [plain, _] = tours.towns;
    let flows = [false, true].map(|on| {
        let mut traffic = Traffic::new(HZ).unwrap();
        traffic.flow = plain.flow().clone();
        traffic.flow.measure_congestion(on);
        (traffic, plain.lanes.clone(), Vec::with_capacity(TICKS))
    });
    let mut flows = flows;
    for _ in 0..TICKS {
        for (traffic, lanes, took) in &mut flows {
            let start = Instant::now();
            traffic.step(lanes);
            took.push(start.elapsed().as_secs_f64() * 1_000.0);
        }
    }
    let [off, on] = flows.map(|(_, _, mut took)| {
        took.sort_unstable_by(f64::total_cmp);
        let mean = took.iter().sum::<f64>() / took.len() as f64;
        (took[took.len() / 2], mean)
    });
    println!(
        "congestion measured: median tick {:.4} ms against {:.4}, mean {:.4} against {:.4}",
        on.0, off.0, on.1, off.1
    );
}

/// What cars at the kerb cost (POP-25): 150 cars in a town with parking lanes, with some that
/// drive from one stop to the next and without. Not a budget.
fn print_kerbs() {
    const STOPPING: u64 = 70;
    let mut towns = [(); 2].map(|()| {
        let lanes = roads::parked_grid(12, 12, 100.0).graph();
        let mut town = Town::new(lanes, town::anywhere(), NoHooks);
        town.dense(town::profile("empty", 0.0, town::MIX), Vec::new(), 1);
        let vehicles = town::models().into_iter().map(|(a, m)| (a, m.vehicle));
        let parked = ParkedCars::new(5, vehicles.collect());
        town.world.insert_resource(parked);
        town.fill(150, 40.0, 1);
        let near = [150.0, 550.0, 950.0];
        let near = near.iter().flat_map(|x| near.map(|z| (*x, z)));
        let all = near.flat_map(|(x, z)| town::everywhere(x, z));
        town.sources(all.collect());
        town
    });
    let mut rng = Rng::stream(1, StreamId(2));
    let (mut spent, mut worst, mut stood, mut ticks) = ([0.0f64; 2], [0.0f64; 2], 0, 0);
    for tick in 0..150 * HZ {
        if tick % 10 == 0 {
            let town = &mut towns[0];
            let traffic = town.world.resource::<TrafficVehicles>().unwrap();
            let is_free = |id: &AgentId| traffic.trip(*id).is_none();
            let idle: Vec<AgentId> = (0..STOPPING).map(AgentId).filter(is_free).collect();
            for id in idle {
                let Some(entity) = town.entity(id.0) else {
                    continue;
                };
                // Up to 100 m each way, beside a street.
                let (x, z) = town.slab(entity).middle;
                let to = (x + 200.0 * f64::from(rng.f32()) - 100.0).clamp(0.0, 1_100.0);
                let errand = Errand {
                    activity: ActivityRef(2),
                    destination: town::at(to, (z / 100.0).round() * 100.0 + 6.0),
                    dwell_s: 30.0,
                };
                send_member(&mut town.world, id, errand, true).unwrap();
            }
        }
        for (i, town) in towns.iter_mut().enumerate() {
            let start = Instant::now();
            town.populate();
            let ms = start.elapsed().as_secs_f64() * 1_000.0;
            town.world.run_schedule();
            if tick >= 60 * HZ {
                spent[i] += ms;
                worst[i] = worst[i].max(ms);
            }
        }
        if tick >= 60 * HZ {
            let stats = towns[0].flow().stats();
            stood += stats.at_kerb + stats.pulling;
            ticks += 1;
        }
    }
    println!(
        "{} cars, {:.1} at the kerb: {:.4} ms a tick against {:.4}, worst {:.4} against {:.4}",
        towns[0].flow().stats().cars,
        f64::from(stood) / f64::from(ticks),
        spent[0] / f64::from(ticks),
        spent[1] / f64::from(ticks),
        worst[0],
        worst[1],
    );
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_minimal_traffic() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = bench::exclusive();
    let (mut g, mut traffic) = town();
    let mut worst = 0.0f64;
    let samples: Vec<f64> = (0..bench::sample_count())
        .map(|_| {
            let mut spent = 0.0;
            for _ in 0..TICKS {
                traffic.signals.update(&mut g, &traffic.flow);
                let start = Instant::now();
                traffic.flow.step(&g);
                let ms = start.elapsed().as_secs_f64() * 1_000.0;
                worst = worst.max(ms);
                spent += ms;
            }
            spent / f64::from(TICKS)
        })
        .collect();
    bench::record("euc_population::bench_minimal_traffic", "ms", &samples);

    // The tick after a street comes or goes looks every way up again.
    let mut again = traffic.flow.clone();
    let key = g.chunk_keys().last().unwrap();
    assert!(g.remove_chunk(key));
    let start = Instant::now();
    again.step(&g);
    let after = start.elapsed().as_secs_f64() * 1_000.0;
    println!("worst tick {worst:.4} ms, the tick after a chunk went {after:.4} ms");

    // Where lanes end at every side of the town. Not a budget.
    let (mut g, mut traffic) = town_on(roads::wide_grid(4, 100.0));
    let (mut spent, mut worst, mut changes, mut changing) = (0.0, 0.0f64, 0, 0);
    const MINUTES: u32 = 10;
    for _ in 0..MINUTES * 60 * HZ {
        traffic.signals.update(&mut g, &traffic.flow);
        let start = Instant::now();
        traffic.flow.step(&g);
        let ms = start.elapsed().as_secs_f64() * 1_000.0;
        (spent, worst) = (spent + ms, worst.max(ms));
        let now = traffic.flow.stats().changing;
        changes += now.saturating_sub(changing);
        changing = now;
    }
    let tick = spent / f64::from(MINUTES * 60 * HZ);
    println!(
        "where lanes end: {tick:.4} ms a tick, worst {worst:.4} ms, {} changes a minute",
        changes / MINUTES
    );
}

#[test]
fn the_drive_of_the_bench_makes_cars() {
    let mut drive = Drive::new();
    for _ in 0..10 * HZ {
        drive.tick();
    }
    let live = drive.town.live().len();
    assert!(live > 120, "{live}");
    assert!(drive.made > 20, "{}", drive.made);
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_traffic_density() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = bench::exclusive();
    let mut drive = Drive::new();
    let mut worst = 0.0f64;
    let samples: Vec<f64> = (0..bench::sample_count())
        .map(|_| {
            let mut spent = 0.0;
            for _ in 0..TICKS {
                let ms = drive.tick();
                worst = worst.max(ms);
                spent += ms;
            }
            spent / f64::from(TICKS)
        })
        .collect();
    bench::record("euc_population::bench_traffic_density", "ms", &samples);
    println!("worst tick {worst:.4} ms, {} cars made", drive.made);
}

/// A drive at 14 m/s, there and back, through a town with cars parked in every street, beside the
/// same drive without them.
struct ParkedDrive {
    with: Town,
    without: Town,
    ticks: u32,
}

impl ParkedDrive {
    fn new(share: f32) -> Self {
        let town = |parks: bool| {
            let lanes = roads::parked_grid(21, 13, 100.0).graph();
            let mut town = Town::new(lanes, TierRules::default(), NoHooks);
            town::ground(&mut town.world, 2_500.0);
            let parked = PopulationProfile {
                parked: DensityCurve::flat(share),
                ..town::profile("town", 0.0, town::MIX)
            };
            town.dense(parked, Vec::new(), 1);
            if parks {
                let models = town::models().into_iter();
                let vehicles = models.map(|(a, m)| (a, m.vehicle)).collect();
                town.world.insert_resource(ParkedCars::new(5, vehicles));
            }
            town.sources(town::everywhere(500.0, 601.75));
            for _ in 0..10 * HZ {
                town.tick();
            }
            town
        };
        Self {
            with: town(true),
            without: town(false),
            ticks: 0,
        }
    }

    fn stats(&self) -> ParkedStats {
        self.with.world.resource::<ParkedCars>().unwrap().stats()
    }

    /// What the parked cars add to population's tick and to the world's own, in ms.
    fn tick(&mut self) -> (f64, f64) {
        let along = 14.0 * self.ticks as f32 / HZ as f32;
        self.ticks += 1;
        let (off, way) = match along % 2_000.0 {
            x if x < 1_000.0 => (x, Vec3::X),
            x => (2_000.0 - x, -Vec3::X),
        };
        let rules = TierRules::default();
        let source = TierSource {
            pos: town::at(500.0 + f64::from(off), 601.75),
            view: Some(ViewCone::from_fov(
                way,
                1.4,
                rules.distances.minimal_m * 0.875,
            )),
            velocity_mps: way * 14.0,
        };
        let mut spent = [(0.0, 0.0); 2];
        for (town, spent) in [&mut self.with, &mut self.without]
            .into_iter()
            .zip(&mut spent)
        {
            town.sources(vec![source]);
            let start = Instant::now();
            town.populate();
            spent.0 = start.elapsed().as_secs_f64() * 1_000.0;
            let start = Instant::now();
            town.world.run_schedule();
            spent.1 = start.elapsed().as_secs_f64() * 1_000.0;
        }
        (spent[0].0 - spent[1].0, spent[0].1 - spent[1].1)
    }
}

#[test]
fn the_drive_of_the_bench_passes_parked_cars() {
    // As many spots as the budget speaks of.
    let mut full = ParkedDrive::new(1.0);
    for _ in 0..5 * HZ {
        full.tick();
    }
    let full = full.stats();
    assert!(full.shown >= 2_000, "{full:?}");
    let mut drive = ParkedDrive::new(0.5);
    for _ in 0..10 * HZ {
        drive.tick();
    }
    let stats = drive.stats();
    assert!(stats.shown >= 500 && stats.bodies >= 20, "{stats:?}");
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_parked_cars() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = bench::exclusive();
    let mut drive = ParkedDrive::new(0.5);
    let (mut worst, mut world_ms, mut ticks) = (0.0f64, 0.0, 0u32);
    let samples: Vec<f64> = (0..bench::sample_count())
        .map(|_| {
            let mut spent = 0.0;
            for _ in 0..TICKS {
                let (ms, of_world) = drive.tick();
                worst = worst.max(ms);
                spent += ms;
                world_ms += of_world;
                ticks += 1;
            }
            spent / f64::from(TICKS)
        })
        .collect();
    bench::record("euc_population::bench_parked_cars", "ms", &samples);
    println!("worst tick {worst:.4} ms, {:?}", drive.stats());
    println!(
        "the bodies add {:.4} ms to the world's own tick",
        world_ms / f64::from(ticks)
    );

    // The slowest of the ticks after the cell the player is in comes again.
    let here = roads::chunk_at(600.0, 600.0);
    let chunks = roads::parked_grid(21, 13, 100.0).chunks();
    let chunk = chunks.into_iter().find(|c| c.key == here).unwrap();
    let mut after = [0.0f64; 2];
    for (slowest, change) in after.iter_mut().zip([None, Some(chunk)]) {
        for town in [&mut drive.with, &mut drive.without] {
            match change.clone() {
                None => assert!(town.lanes.remove_chunk(here)),
                Some(chunk) => town.lanes.insert_chunk(chunk).unwrap(),
            }
        }
        for _ in 0..HZ {
            *slowest = slowest.max(drive.tick().0);
        }
    }
    println!(
        "after a chunk went {:.4} ms, after it came {:.4} ms",
        after[0], after[1]
    );

    let [[none, none_worst], [four, four_worst]] = wishes_refused();
    println!(
        "a town that stands still: nobody wishes to leave {none:.4} ms, worst {none_worst:.4}; four wish and are refused {four:.4} ms, worst {four_worst:.4}"
    );
}

/// What a tick takes, and the slowest, in a town in which no parked car wishes to drive off, and in one
/// in which four do all the time and are refused at the last question: somebody stands in every lane
/// (POP-31).
fn wishes_refused() -> [[f64; 2]; 2] {
    let mut towns = [0.0, 12.0].map(|per_h| {
        let mut town = Town::new(
            roads::parked_grid(21, 13, 100.0).graph(),
            TierRules::default(),
            NoHooks,
        );
        town::ground(&mut town.world, 2_500.0);
        let models = town::models().into_iter();
        let vehicles = models.map(|(a, m)| (a, m.vehicle)).collect();
        town.world.insert_resource(ParkedCars::new(5, vehicles));
        let tiers = town.world.resource_mut::<PopulationTiers>().unwrap();
        tiers.rules.min_spawn_m = 0.0;
        town.sources(town::everywhere(500.0, 601.75));
        // More than the hour wants later, so that the street keeps its cars.
        for (share, s) in [(0.5, 10), (0.4, 60)] {
            let profile = PopulationProfile {
                parked: DensityCurve::flat(share),
                parked_leave_per_h: per_h,
                ..town::profile("town", if share < 0.5 { 20.0 } else { 0.0 }, town::MIX)
            };
            town.dense(profile, Vec::new(), 1);
            if share < 0.5 {
                let mut people = Vec::new();
                for (_, lane) in town.lanes.lanes().filter(|l| l.1.kind() == LaneKind::Car) {
                    let steps = (0..60).map(|k| 1.0 + 3.0 * k as f32);
                    for s_m in steps.take_while(|s_m| *s_m < lane.length_m()) {
                        let pos = lane.point_at(s_m);
                        if pos.relative_to(town::at(500.0, 601.75)).length() < 330.0 {
                            people.push(RoadUser::person(pos, Vec3::ZERO));
                        }
                    }
                }
                town.world.insert_resource(RoadUsers(people));
                let tiers = town.world.resource_mut::<PopulationTiers>().unwrap();
                tiers.rules.min_spawn_m = 1.0e6;
            }
            for _ in 0..s * HZ {
                town.tick();
            }
        }
        town
    });
    let mut spent = [[0.0f64; 2]; 2];
    for _ in 0..TICKS {
        for (town, spent) in towns.iter_mut().zip(&mut spent) {
            let start = Instant::now();
            town.populate();
            let ms = start.elapsed().as_secs_f64() * 1_000.0;
            *spent = [spent[0] + ms / f64::from(TICKS), spent[1].max(ms)];
        }
    }
    for town in &towns {
        let stats = town.world.resource::<ParkedCars>().unwrap().stats();
        assert!(stats.shown > 500 && stats.drove_off == 0, "{stats:?}");
    }
    spent
}

/// The town of [`town`] with 64 road users: 8 that drive in the lanes, 16 that cross and 40 on the
/// pavement. Beside it the same town without them.
struct Crowded {
    lanes: LaneGraph,
    with: Traffic,
    without: TrafficFlow,
    /// The way that those who drive go.
    drivers: TrafficFlow,
    users: Vec<RoadUser>,
    ticks: u32,
}

impl Crowded {
    fn new() -> Self {
        let (lanes, with) = town();
        let mut drivers = TrafficFlow::new(HZ).unwrap();
        let long = lanes.lanes().filter(|(_, l)| l.length_m() > 30.0);
        for (id, (lane, _)) in long.step_by(5).take(8).enumerate() {
            let car = TrafficCar {
                id: AgentId(id as u64),
                seed: id as u64,
                lane,
                s_m: 20.0,
                speed_mps: 0.0,
                length_m: 4.5,
                width_m: 1.8,
                driver: DriverParams::default(),
            };
            drivers.insert(&lanes, car).unwrap();
        }
        let without = with.flow.clone();
        Self {
            lanes,
            with,
            without,
            drivers,
            users: Vec::new(),
            ticks: 0,
        }
    }

    fn move_users(&mut self) {
        self.ticks += 1;
        self.drivers.step(&self.lanes);
        self.users.clear();
        for id in self.drivers.ids() {
            let pose = self.drivers.pose(&self.lanes, id).unwrap();
            self.users.push(RoadUser {
                pos: pose.pos.offset(pose.forward * -2.25),
                ahead: pose.forward * 2.25,
                aside: pose.forward.cross(Vec3::Y) * 0.9,
                velocity_mps: pose.forward * pose.speed_mps,
            });
        }
        // To and fro between -1 and 1 at 1.4 m/s over `m`, and which way.
        let sways = |i: u32, m: f32| {
            let gone = (self.ticks + 211 * i) as f32 * 1.4 / HZ as f32 / m % 4.0;
            if gone < 2.0 {
                (gone - 1.0, 1.0)
            } else {
                (3.0 - gone, -1.0)
            }
        };
        for i in 0..56 {
            let crosses = i < 16;
            let (at, way) = sways(i, if crosses { 9.0 } else { 25.0 });
            let street = 100.0 * (i / 2 % 4) as f32;
            let middle = 50.0 + 100.0 * (i / 8 % 3) as f32;
            let (along, across) = if crosses {
                (middle + 3.0 * (i % 5) as f32, 9.0 * at)
            } else {
                (middle + 25.0 * at, 9.0)
            };
            let on_x = i % 2 == 0;
            let (x, z) = if on_x {
                (along, street + across)
            } else {
                (street + across, along)
            };
            let goes = if on_x == crosses { Vec3::Z } else { Vec3::X };
            let pos = WorldPos(DVec3::new(f64::from(x), 0.0, f64::from(z)));
            self.users.push(RoadUser::person(pos, goes * (1.4 * way)));
        }
    }

    /// A tick, and by how many ms the road users made it longer.
    fn tick(&mut self) -> f64 {
        self.move_users();
        self.with.signals.update(&mut self.lanes, &self.with.flow);
        let start = Instant::now();
        self.with.flow.set_road_users(&self.users);
        self.with.flow.step(&self.lanes);
        let with = start.elapsed();
        let start = Instant::now();
        self.without.step(&self.lanes);
        (with.as_secs_f64() - start.elapsed().as_secs_f64()) * 1_000.0
    }
}

#[test]
fn the_road_users_of_the_bench_are_seen() {
    let mut town = Crowded::new();
    let mut blocked = 0;
    for _ in 0..60 * HZ {
        town.tick();
        blocked += town.with.flow.stats().blocked;
    }
    assert_eq!(town.users.len(), 64);
    assert!(blocked > 0, "nobody stopped for them");
    assert!(town.with.flow.stats().standing < 140);
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_road_users() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = bench::exclusive();
    let mut town = Crowded::new();
    let mut worst = 0.0f64;
    let samples: Vec<f64> = (0..bench::sample_count())
        .map(|_| {
            // The two towns go apart; each sample begins with them alike.
            town.without = town.with.flow.clone();
            town.without.set_road_users(&[]);
            for _ in 0..10 {
                town.tick();
            }
            let mut spent = 0.0;
            for _ in 0..TICKS {
                let ms = town.tick();
                worst = worst.max(ms);
                spent += ms;
            }
            spent / f64::from(TICKS)
        })
        .collect();
    bench::record("euc_population::bench_road_users", "ms", &samples);
    println!("worst tick {worst:.4} ms, {:?}", town.with.flow.stats());

    // What finding them costs among 50 parked cars: the traffic's whole tick, with no car of its
    // own.
    let mut town = ParkedDrive::new(0.5).with;
    let stats = town.world.resource::<ParkedCars>().unwrap().stats();
    let mut populate = |without: bool| {
        if without {
            town.world.remove_resource::<TrafficVehicles>().unwrap();
        }
        let start = Instant::now();
        for _ in 0..TICKS {
            town.populate();
        }
        start.elapsed().as_secs_f64() * 1_000.0 / f64::from(TICKS)
    };
    let (with, without) = (populate(false), populate(true));
    let finds = with - without;
    println!("among {} parked cars: {finds:.5} ms", stats.bodies);
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_signals() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = bench::exclusive();
    let start = Instant::now();
    let (mut g, mut traffic) = signals(45);
    println!("cooked in {:.1} s", start.elapsed().as_secs_f64());
    let mut worst = 0.0f64;
    let samples: Vec<f64> = (0..bench::sample_count())
        .map(|_| {
            let mut spent = 0.0;
            for _ in 0..TICKS {
                let start = Instant::now();
                traffic.signals.update(&mut g, &traffic.flow);
                let ms = start.elapsed().as_secs_f64() * 1_000.0;
                worst = worst.max(ms);
                spent += ms;
            }
            spent / f64::from(TICKS)
        })
        .collect();
    bench::record("euc_population::bench_signals", "ms", &samples);

    let mut fresh = Traffic::new(HZ).unwrap();
    let none = TrafficFlow::new(HZ).unwrap();
    let start = Instant::now();
    fresh.signals.update(&mut g, &none);
    let after = start.elapsed().as_secs_f64() * 1_000.0;
    println!("worst tick {worst:.4} ms, the tick after a chunk came {after:.4} ms");
}

/// 5,000 cars near one source in the middle of a town of 2,025 junctions, whose stays end together:
/// all set out within a second, each to a place so far away.
struct SetOut<'a> {
    lanes: &'a LaneGraph,
    m: f64,
}

/// What a crowd took.
#[derive(Default)]
struct Took {
    /// The ticks in which some wait for a route.
    ms: Vec<f64>,
    routed: u32,
    /// From when all set out to the last route that came, in ticks.
    longest: u64,
}

impl VirtualPlanner for SetOut<'_> {
    fn next_errand(&self, agent: &VirtualAgent, rng: &mut Rng) -> Errand {
        let (sin, cos) = (rng.f64() * std::f64::consts::TAU).sin_cos();
        let DVec3 { x, z, .. } = agent.pos.0;
        let to = DVec3::new(x + cos * self.m, 0.0, z + sin * self.m);
        Errand {
            activity: ActivityRef(1),
            destination: WorldPos(to),
            dwell_s: 1.0e5,
        }
    }
}

impl SetOut<'_> {
    fn run(&self, routes: &mut LaneRoutes) -> Took {
        let mut store = VirtualAgentStore::new(Default::default());
        for id in 0..5_000u64 {
            let at = |k: u64| 1_200.0 + 28.0 * k as f64;
            let pos = WorldPos(DVec3::new(at(id % 71), 0.0, at(id / 71)));
            let kind = AgentKind::Vehicle;
            let car = VirtualAgent::new(
                AgentId(id),
                kind,
                ArchetypeId(1),
                id,
                pos,
                ActivityRef(1),
                60,
            );
            store.insert(car).unwrap();
        }
        let mut sim = VirtualSim::new(VirtualSimConfig::default()).unwrap();
        let source = [WorldPos(DVec3::new(2_200.0, 0.0, 2_200.0))];
        let mut took = Took::default();
        let mut tick = 0;
        while tick < 130 || sim.stats().waiting > 0 {
            let begun = Instant::now();
            let mut router = LaneRouter::kept(self.lanes, routes);
            sim.step(tick, &source, &mut store, self, &mut router, None);
            let ms = begun.elapsed().as_secs_f64() * 1_000.0;
            let stats = sim.stats();
            took.routed += stats.routed;
            if stats.waiting > 0 {
                took.ms.push(ms);
            }
            if stats.routed > 0 {
                took.longest = tick - 60;
            }
            tick += 1;
        }
        took
    }
}

#[test]
fn a_crowd_sets_out() {
    let lanes = roads::grid(45, 100.0).graph();
    let crowd = SetOut {
        lanes: &lanes,
        m: 2_000.0,
    };
    let took = crowd.run(&mut LaneRoutes::default());
    assert!(took.ms.len() > 60 && took.routed > 20, "{}", took.routed);
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_virtual_routes() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = bench::exclusive();
    let lanes = roads::grid(45, 100.0).graph();
    let mut routes = LaneRoutes::default();
    for m in [800.0, 2_000.0] {
        let crowd = SetOut { lanes: &lanes, m };
        let mut all = Vec::new();
        let mut last = Took::default();
        let samples: Vec<f64> = (0..bench::sample_count())
            .map(|_| {
                last = crowd.run(&mut routes);
                all.extend_from_slice(&last.ms);
                last.ms.iter().sum::<f64>() / last.ms.len() as f64
            })
            .collect();
        if m == 2_000.0 {
            bench::record("euc_population::bench_virtual_routes", "ms", &samples);
        }
        all.sort_unstable_by(f64::total_cmp);
        println!(
            "{m} m: median {:.4} ms, p95 {:.4}, worst {:.4}; {} of 5,000 got a route, the last after {} ticks",
            all[all.len() / 2],
            all[all.len() * 95 / 100],
            all[all.len() - 1],
            last.routed,
            last.longest,
        );
    }
}
