//! Traffic sees what is in the road (POP-27): it stops for the player, for people and for vehicles
//! that are not its own, follows them, goes round them where it can, and drives on afterwards.

#[path = "support/roads.rs"]
mod roads;
#[path = "support/town.rs"]
mod town;

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use euc_asset_db::AssetId;
use euc_ecs::{Entity, World};
use euc_math::{DVec3, Quat, Rng, StreamId, Vec3, WorldPos};
use euc_nav::{LaneGraph, LaneId, LaneKind, SignalState};
use euc_physics::{Velocity, WorldTransform};
use euc_population::{
    AgentId, ArmSet, DensityCurve, DriverParams, NoHooks, ParkedCars, PopulationProfile, RoadUser,
    RoadUsers, SignalPhase, SignalPlan, Traffic, TrafficCar, TrafficController, TrafficFlow,
    TrafficPose, TrafficVehicles,
};
use euc_vehicles::{spawn_vehicle, Fidelity, KinematicPath, Vehicle, VehicleInput, VehicleSpawn};
use roads::*;
use town::{anywhere, at, everywhere, ground, record, Slab, Town, HATCHBACK, HZ, MIX, SUV, TRUCK};

const SECOND: u64 = HZ as u64;
const MINUTE: u64 = 60 * SECOND;
const CAR_M: f32 = 4.5;
/// Half as wide as a car's strip is.
const STRIP_M: f64 = 1.2;

fn car(id: u64, (lane, s_m): (LaneId, f32)) -> TrafficCar {
    TrafficCar {
        id: AgentId(id),
        seed: id,
        lane,
        s_m,
        speed_mps: 0.0,
        length_m: CAR_M,
        width_m: 1.8,
        driver: DriverParams::default(),
    }
}

/// A car's box.
fn hatchback(pos: WorldPos, ahead: Vec3, velocity_mps: Vec3) -> RoadUser {
    RoadUser {
        pos,
        ahead: ahead * (CAR_M / 2.0),
        aside: ahead.cross(Vec3::Y) * 0.9,
        velocity_mps,
    }
}

fn slab_of(user: &RoadUser) -> Slab {
    let long = f64::from(user.ahead.length());
    Slab {
        middle: (user.pos.0.x, user.pos.0.z),
        ahead: (
            f64::from(user.ahead.x) / long,
            f64::from(user.ahead.z) / long,
        ),
        half: (f64::from(user.aside.length()), long),
    }
}

/// One straight street along x from 0, and its cars.
struct Street {
    lanes: LaneGraph,
    flow: TrafficFlow,
    users: Vec<RoadUser>,
}

impl Street {
    fn new(long_m: f32, lanes: Lanes, limit_mps: f32) -> Self {
        let mut roads = Roads::default();
        let ends = (End::Open(0.0, 0.0), End::Open(long_m, 0.0));
        roads.street_of(ends.0, ends.1, lanes, limit_mps);
        Self {
            lanes: roads.graph(),
            flow: TrafficFlow::new(HZ).unwrap(),
            users: Vec::new(),
        }
    }

    /// A car on the lane at `z` that goes along x.
    fn add(&mut self, id: u64, (x, z): (f32, f32), mps: f32) {
        let place = lane_at(&self.lanes, x, z, 1.0, 0.0);
        let new = TrafficCar {
            speed_mps: mps,
            ..car(id, place)
        };
        self.flow.insert(&self.lanes, new).unwrap();
    }

    fn step(&mut self) {
        self.flow.set_road_users(&self.users);
        self.flow.step(&self.lanes);
    }

    /// Where its front is along x, and its speed.
    fn front(&self, id: u64) -> (f64, f32) {
        let pose = self.flow.pose(&self.lanes, AgentId(id)).unwrap();
        (pose.pos.0.x, pose.speed_mps)
    }

    fn body(&self, id: AgentId) -> Slab {
        let pose = self.flow.pose(&self.lanes, id).unwrap();
        let middle = pose.pos.offset(pose.forward * (-CAR_M / 2.0));
        slab_of(&hatchback(middle, pose.forward, Vec3::ZERO))
    }

    /// How deep a car is in a road user.
    fn touch(&self) -> f64 {
        let users: Vec<Slab> = self.users.iter().map(slab_of).collect();
        let bodies = self.flow.ids().map(|id| self.body(id));
        let pairs = bodies.flat_map(|b| users.iter().map(move |u| b.overlap(u)));
        pairs.fold(0.0, f64::max)
    }

    /// The speeds of its cars after each of these ticks.
    fn speeds(&mut self, ticks: u64, mut before: impl FnMut(&mut Self, u64)) -> Vec<u32> {
        let mut out = Vec::new();
        for tick in 0..ticks {
            before(self, tick);
            self.step();
            for id in self.flow.ids() {
                let pose = self.flow.pose(&self.lanes, id).unwrap();
                out.push(pose.speed_mps.to_bits());
            }
        }
        out
    }
}

#[test]
fn a_car_stops_for_a_person() {
    for (mps, away_m) in [(8.0f32, 120.0), (14.0, 120.0), (25.0, 180.0)] {
        let new = || {
            let mut street = Street::new(1_500.0, ONE_WAY, mps);
            street.add(0, (165.0, 0.0), mps);
            street
        };
        let mut street = new();
        street.users = vec![RoadUser::person(at(165.0 + away_m, 0.0), Vec3::ZERO)];
        let (mut hardest, mut before) = (0.0f32, mps);
        for _ in 0..MINUTE {
            street.step();
            let now = street.front(0).1;
            hardest = hardest.max((before - now) * HZ as f32);
            before = now;
            assert_eq!(street.touch(), 0.0);
        }
        let gap = 164.7 + away_m - street.front(0).0;
        println!("{mps} m/s: stands {gap} m before them, braked at {hardest} m/s²");
        assert!(before < 0.01 && (1.0..4.0).contains(&gap) && hardest <= 4.0);
        let blocked: Vec<_> = street.flow.blocked().collect();
        assert!(blocked.len() == 1 && blocked[0].1 > 10.0, "{blocked:?}");
        assert_eq!(street.flow.stats().blocked, 1);
        street.users.clear();
        for _ in 0..20 * SECOND {
            street.step();
        }
        assert!(street.front(0).1 > 0.9 * mps);
        assert_eq!(street.flow.blocked().count(), 0);

        // Whom nobody names it does not see.
        let mut street = new();
        for _ in 0..MINUTE / 2 {
            street.step();
        }
        assert!(street.front(0).0 > 175.0 + away_m);
    }
}

#[test]
fn somebody_who_crosses() {
    let new = || {
        let mut street = Street::new(1_500.0, ONE_WAY, LIMIT_MPS);
        street.add(0, (100.0, 0.0), LIMIT_MPS);
        street
    };
    let alone = new().speeds(60 * SECOND, |_, _| {});
    // They come into the strip 3 s before the car's front would be there.
    let x = 100.0 + 6.0 * f64::from(LIMIT_MPS);
    let z = |tick: u64| -(STRIP_M + 0.3) - 1.4 * (3.0 - tick as f64 / f64::from(HZ));
    let mut street = new();
    let mut fronts = Vec::new();
    let speeds = street.speeds(60 * SECOND, |street, tick| {
        assert_eq!(street.touch(), 0.0);
        street.users = vec![RoadUser::person(at(x, z(tick)), Vec3::Z * 1.4)];
        fronts.push(street.front(0));
    });
    let seen = (0..speeds.len()).find(|i| speeds[*i] != alone[*i]).unwrap() as u64;
    println!(
        "seen {:.2} m from the strip, at tick {seen}",
        -z(seen) - STRIP_M - 0.3
    );
    assert!((1.9..2.1).contains(&(seen as f64 / f64::from(HZ))));
    let slowest = fronts.iter().map(|f| f.1).fold(f32::MAX, f32::min);
    assert!(slowest < 0.8 * LIMIT_MPS, "{slowest}");
    // They are off its strip after 3 s and 2 * 1.5 m.
    let off = (0..).find(|t| z(*t) > STRIP_M + 0.3).unwrap() as usize;
    let later = fronts[off + 6 * HZ as usize];
    assert!(later.1 > 0.8 * LIMIT_MPS, "it drives on: {later:?}");

    // One who walks along the kerb, a metre from the strip.
    let walks = |street: &mut Street, tick: u64| {
        let x = 150.0 + 1.4 * tick as f64 / f64::from(HZ);
        let person = |x, z| RoadUser::person(at(x, z), Vec3::X * 1.4);
        street.users = vec![person(x, STRIP_M + 1.3), person(x + 40.0, -STRIP_M - 1.3)];
    };
    assert_eq!(new().speeds(60 * SECOND, walks), alone);
}

/// A vehicle of the game's own, which the test moves.
fn own_vehicle(world: &mut World, model: AssetId, pos: WorldPos, ahead: Vec3) -> Entity {
    let spawn = VehicleSpawn {
        fidelity: Fidelity::Kinematic,
        rotation: facing(ahead),
        ..VehicleSpawn::at(model, pos)
    };
    spawn_vehicle(world, &spawn).unwrap()
}

/// The rotation that takes -Z to `ahead` on the ground.
fn facing(ahead: Vec3) -> Quat {
    Quat::from_axis_angle(Vec3::Y, (-ahead.x).atan2(-ahead.z))
}

fn drive(world: &mut World, entity: Entity, pos: WorldPos, ahead: Vec3, mps: f32) {
    let place = world.get_mut::<WorldTransform>(entity).unwrap();
    (place.position, place.rotation) = (pos, facing(ahead));
    let velocity = Velocity {
        linear: ahead * mps,
        ..Velocity::default()
    };
    world.insert(entity, velocity).unwrap();
}

/// What the tests ask of a town.
trait Sees {
    /// The boxes of the cars of its traffic.
    fn bodies(&self) -> Vec<(AgentId, Slab)>;
    fn mps(&self, id: AgentId) -> f32;
    fn touch(&self, others: &[Slab]) -> f64;
    fn name(&mut self, users: Vec<RoadUser>);
}

impl Sees for Town {
    fn bodies(&self) -> Vec<(AgentId, Slab)> {
        let live = self.live().into_iter();
        live.map(|(id, entity)| (id, self.slab(entity))).collect()
    }

    fn mps(&self, id: AgentId) -> f32 {
        let pose = self.flow().pose(&self.lanes, id);
        pose.map_or(0.0, |pose| pose.speed_mps)
    }

    fn touch(&self, others: &[Slab]) -> f64 {
        let bodies = self.bodies().into_iter();
        let pairs = bodies.flat_map(|(_, b)| others.iter().map(move |o| b.overlap(o)));
        pairs.fold(0.0, f64::max)
    }

    fn name(&mut self, users: Vec<RoadUser>) {
        self.world.insert_resource(RoadUsers(users));
    }
}

fn street_town(long_m: f32, lanes: Lanes) -> Town {
    let mut roads = Roads::default();
    roads.street(End::Open(0.0, 0.0), End::Open(long_m, 0.0), lanes);
    let mut town = Town::new(roads.graph(), anywhere(), NoHooks);
    ground(&mut town.world, 2_000.0);
    town.sources(everywhere(f64::from(long_m) / 2.0, 0.0));
    town
}

#[test]
fn it_follows_a_slow_player() {
    let mut town = street_town(900.0, ONE_WAY);
    town.add(record(0, 1, at(100.0, 0.0), 1));
    let player = own_vehicle(&mut town.world, SUV, at(160.0, 0.0), Vec3::X);
    let mut gaps = Vec::new();
    for tick in 0..100 * SECOND {
        let x = 160.0 + 5.0 * tick as f64 / f64::from(HZ);
        drive(&mut town.world, player, at(x, 0.0), Vec3::X, 5.0);
        town.tick();
        let (own, other) = (town.slab(town.entity(0).unwrap()), town.slab(player));
        assert_eq!(own.overlap(&other), 0.0);
        gaps.push(other.along(-other.half.1).0 - own.nose().0);
    }
    // (2 + 5 T) / sqrt(1 - (5 / v)^4) for the driver of the hatchback.
    let driver = town::models()[&euc_population::ArchetypeId(1)].driver;
    let v = LIMIT_MPS * driver.desired_speed_factor;
    let wanted =
        (driver.min_gap_m + 5.0 * driver.time_headway_s) / (1.0 - (5.0 / v).powi(4)).sqrt();
    let minute = &gaps[40 * HZ as usize..];
    let (least, most) = minute
        .iter()
        .fold((f64::MAX, 0.0f64), |(a, b), g| (a.min(*g), b.max(*g)));
    println!("wants {wanted} m, keeps {least} to {most} m");
    let wanted = f64::from(wanted);
    assert!(least > 0.93 * wanted && most < 1.07 * wanted);
}

#[test]
fn one_close_behind_does_not_stop_it() {
    // 3 m behind a car that goes 14 m/s.
    let new = || {
        let mut street = Street::new(1_500.0, ONE_WAY, 14.0);
        street.add(0, (100.0, 0.0), 14.0);
        street
    };
    let close = |street: &mut Street, _: u64| {
        let middle = street.front(0).0 - f64::from(CAR_M) * 1.5 - 3.0;
        street.users = vec![hatchback(at(middle, 0.0), Vec3::X, Vec3::X * 14.0)];
    };
    let alone = new().speeds(MINUTE, |_, _| {});
    assert_eq!(new().speeds(MINUTE, close), alone);

    // One comes the other way through a bend, a few metres apart each time they meet.
    let bend = || {
        let mut roads = Roads::default();
        roads.bend((10.0, 70.0), 30.0, TWO_WAY);
        roads.graph()
    };
    let ends = |g: &LaneGraph| {
        let mut starts: Vec<(LaneId, Vec3)> = Vec::new();
        for (id, lane) in g.lanes() {
            starts.push((id, lane.direction_at(0.0)));
        }
        starts.sort_by(|a, b| a.1.z.total_cmp(&b.1.z));
        // The one that ends going along x, and the one that goes along z.
        (starts[0].0, starts[1].0)
    };
    for later in 0..8u64 {
        let run = |meets: bool| {
            let g = bend();
            let (there, here) = ends(&g);
            let mut flow = TrafficFlow::new(HZ).unwrap();
            let mut other = TrafficFlow::new(HZ).unwrap();
            flow.insert(&g, car(0, (here, 5.0))).unwrap();
            let mut met = f64::MAX;
            let mut speeds = Vec::new();
            for tick in 0..15 * SECOND {
                if tick == later * 20 {
                    other.insert(&g, car(1, (there, 5.0))).unwrap();
                }
                other.step(&g);
                let mut users = Vec::new();
                if let Some(pose) = other.pose(&g, AgentId(1)) {
                    let middle = pose.pos.offset(pose.forward * (-CAR_M / 2.0));
                    users.push(hatchback(
                        middle,
                        pose.forward,
                        pose.forward * pose.speed_mps,
                    ));
                    let own = flow.pose(&g, AgentId(0)).unwrap();
                    met = met.min(f64::from(own.pos.relative_to(pose.pos).length()));
                }
                if meets {
                    flow.set_road_users(&users);
                }
                flow.step(&g);
                speeds.push(flow.pose(&g, AgentId(0)).unwrap().speed_mps.to_bits());
            }
            assert!(met < 4.0, "they meet at {met} m");
            speeds
        };
        assert_eq!(run(true), run(false));
    }
}

#[test]
fn a_player_across_the_road() {
    let mut town = street_town(400.0, TWO_WAY);
    for (id, x, z) in [
        (0, 60.0, 1.75),
        (1, 40.0, 1.75),
        (2, 340.0, -1.75),
        (3, 360.0, -1.75),
    ] {
        town.add(record(id, 1, at(x, z), 1));
    }
    let player = own_vehicle(&mut town.world, SUV, at(200.0, 0.0), Vec3::Z);
    let mut before = 0.0;
    for tick in 0..MINUTE {
        town.tick();
        assert_eq!(town.touch(&[town.slab(player)]), 0.0);
        if tick > 40 * SECOND {
            let blocked: Vec<_> = town.flow().blocked().collect();
            let ids: Vec<u64> = blocked.iter().map(|b| b.0 .0).collect();
            assert_eq!(ids, [0, 2], "only those in front");
            assert_eq!(town.flow().stats().blocked, 2);
            let least = blocked[0].1.min(blocked[1].1);
            assert!(least > before);
            before = least;
        }
    }
    assert!(before > 15.0, "{before} s");
}

#[test]
fn round_one_that_stands() {
    // Of 20 cars that come, those that have passed in five minutes.
    let passed = |lanes: Lanes, z: f32| {
        let mut street = Street::new(1_000.0, lanes, LIMIT_MPS);
        let stands = hatchback(at(500.0, f64::from(z)), Vec3::X, Vec3::ZERO);
        street.users = vec![stands];
        let mut id = 0;
        for tick in 0..5 * MINUTE {
            if id < 20 && tick % (3 * SECOND) == 0 {
                let z = if id % 2 == 0 { z } else { -z };
                street.add(id, (20.0, z), 8.0);
                id += 1;
            }
            street.step();
            assert_eq!(street.touch(), 0.0);
        }
        assert_eq!(id, 20);
        let on = (0..20).filter(|id| street.front(*id).0 > 510.0);
        on.count()
    };
    let two = passed(TWO_ONE_WAY, 1.75);
    println!("{two} of 20 passed");
    assert!(two >= 15);
    assert_eq!(passed(ONE_WAY, 0.0), 0);
}

#[test]
fn no_change_into_a_player() {
    // A slow car ahead makes the other lane worth it.
    // From the car's back to the player's front, and the player's speed.
    for (gap_m, mps) in [
        (-5.0, 12.0),
        (-2.0, 12.0),
        (0.5, 12.0),
        (3.0, 12.5),
        (15.0, 25.0),
        (40.0, 25.0),
    ] {
        let mut street = Street::new(3_000.0, TWO_ONE_WAY, LIMIT_MPS);
        street.add(0, (170.0, 1.75), 12.0);
        let mut x = street.front(0).0 - f64::from(CAR_M) * 1.5 - gap_m;
        let mut began = None;
        for tick in 0..40 * SECOND {
            // Beside it as long as it may; the fast one goes on.
            let own = street.front(0);
            let goes = if mps < 13.0 { own.1 } else { mps };
            x += f64::from(goes) / f64::from(HZ);
            let slow = 230.0 + 5.5 * tick as f64 / f64::from(HZ);
            street.users = vec![
                hatchback(at(x, -1.75), Vec3::X, Vec3::X * goes),
                hatchback(at(slow, 1.75), Vec3::X, Vec3::X * 5.5),
            ];
            street.step();
            if street.flow.stats().changing == 0 {
                continue;
            }
            let (front, own_mps) = street.front(0);
            let gap = front - f64::from(CAR_M) * 1.5 - x;
            let closes = f64::from(goes - own_mps).max(0.0);
            let brakes = if front < x - f64::from(CAR_M) / 2.0 {
                0.0
            } else {
                assert!(gap > 0.0, "{gap_m} m, {mps} m/s: into its side, {gap} m");
                closes * closes / (2.0 * gap)
            };
            assert!(brakes <= 3.0, "{gap_m} m: it must brake at {brakes}");
            began = Some((tick, gap, brakes));
            break;
        }
        println!("{gap_m} m behind at {mps} m/s: {began:?}");
        assert_eq!(began.is_none(), gap_m < 2.0, "{gap_m} m, {began:?}");
    }
}

fn no_lights(g: &LaneGraph, signals: &mut TrafficController, lights: Lights) {
    let mut arms: BTreeMap<_, Vec<u8>> = BTreeMap::new();
    for slot in g.signal_slots() {
        arms.entry(slot.junction).or_default().push(slot.arm);
    }
    for (junction, arms) in arms {
        let plan = match lights {
            Lights::Default => return,
            Lights::Off => SignalPlan::none(),
            Lights::AllGreen => SignalPlan {
                phases: vec![SignalPhase {
                    arms: ArmSet::of(&arms).unwrap(),
                    green_s: 12.0,
                }],
                ..SignalPlan::none()
            },
        };
        signals.set_plan(junction, plan).unwrap();
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Lights {
    Default,
    Off,
    AllGreen,
}

/// A town of `count` cars, a minute in.
fn town_of(roads: Roads, count: usize, lights: Lights) -> Town {
    let mut town = Town::new(roads.graph(), anywhere(), NoHooks);
    ground(&mut town.world, 1_500.0);
    let signals = town.world.resource_mut::<TrafficVehicles>().unwrap();
    no_lights(&town.lanes, signals.signals_mut(), lights);
    town.fill(count, 12.0, 1);
    town.sources(everywhere(150.0, 150.0));
    for _ in 0..MINUTE {
        town.tick();
    }
    assert!(town.live().len() * 10 > count * 9, "{}", town.live().len());
    town
}

fn inside(p: (f64, f64), (x, z): (f64, f64)) -> bool {
    let r = f64::from(RADIUS_M);
    (p.0 - x).abs() < r && (p.1 - z).abs() < r
}

#[test]
fn a_blocked_street_leaves_the_crossing_free() {
    // Into the street from (100, 100) to (100, 200), whose lane that way is at x = 98.25.
    let from = (100.0, 100.0);
    let run = |blocks: bool| {
        let mut town = town_of(grid(4, 100.0), 80, Lights::Default);
        let mut stands = Vec::new();
        if blocks {
            let place = at(98.25, 100.0 + f64::from(RADIUS_M) + 3.0 + 2.3);
            // Nobody is on the way there or on the crossing.
            let is_there = |b: &Slab| {
                let (x, z) = b.middle;
                (x - 98.25).abs() < 2.0 && (105.0..190.0).contains(&z)
            };
            while town.flow().occupies(junction(5))
                || town.bodies().iter().any(|(_, b)| is_there(b))
            {
                town.tick();
            }
            stands.push(own_vehicle(&mut town.world, SUV, place, Vec3::Z));
        }
        let (mut others, mut into) = (0u32, 0u32);
        let mut was: BTreeMap<AgentId, (f64, f64)> = BTreeMap::new();
        let mut stood: BTreeMap<AgentId, u64> = BTreeMap::new();
        let (mut longest, mut longest_inside) = (0, 0);
        for tick in 0..10 * MINUTE {
            town.tick();
            let bodies = town.bodies();
            for (id, body) in &bodies {
                let nose = body.nose();
                let before = was.insert(*id, nose).unwrap_or(nose);
                // Past the middle of a street, along z or along x.
                let half = |a: f64| ((a - 50.0) / 100.0).floor();
                let is_past = half(before.0) != half(nose.0) || half(before.1) != half(nose.1);
                if is_past {
                    let is_it = (nose.0 - 98.25).abs() < 1.0 && (149.0..151.0).contains(&nose.1);
                    into += u32::from(is_it);
                    others += u32::from(!is_it);
                }
                let s = stood.entry(*id).or_default();
                *s = if town.mps(*id) < 0.1 { *s + 1 } else { 0 };
                longest = longest.max(*s);
                if inside(nose, from) {
                    longest_inside = longest_inside.max(*s);
                }
            }
            if tick % 10 == 0 {
                let users: Vec<Slab> = stands.iter().map(|e| town.slab(*e)).collect();
                assert_eq!(town.touch(&users), 0.0);
            }
        }
        (
            others,
            into,
            longest / SECOND,
            longest_inside as f64 / f64::from(HZ),
        )
    };
    let (free, blocked) = (run(false), run(true));
    println!("others, into it, longest stand, inside: free {free:?}, blocked {blocked:?}");
    assert!(free.1 > 20 && blocked.1 == 0);
    assert!((f64::from(blocked.0) / f64::from(free.0) - 1.0).abs() < 0.2);
    // One that waits for a gap in the traffic may stand inside for a moment, as without.
    assert!(blocked.3 <= free.3.max(1.0), "somebody stands inside");
    assert!(blocked.2 < 90, "somebody waits for it for ever");
}

#[test]
fn one_in_the_middle_of_a_junction() {
    for lights in [Lights::Default, Lights::Off, Lights::AllGreen] {
        let mut town = town_of(grid(3, 100.0), 40, lights);
        let middle = (100.0, 100.0);
        let is_there = |(_, b): &(AgentId, Slab)| inside(b.middle, middle);
        while town.flow().occupies(junction(4)) || town.bodies().iter().any(is_there) {
            town.tick();
        }
        let stands = own_vehicle(&mut town.world, SUV, at(100.0, 100.0), Vec3::X);
        let (mut stood, mut through) = (0, BTreeSet::new());
        for tick in 0..2 * MINUTE {
            town.tick();
            for (id, b) in town.bodies() {
                if inside(b.nose(), middle) {
                    stood += u32::from(town.mps(id) < 0.1);
                    through.insert(id);
                }
            }
            if tick % 5 == 0 {
                let touch = town.touch(&[town.slab(stands)]);
                assert_eq!(touch, 0.0, "{lights:?} at tick {tick}");
            }
        }
        let bodies = town.bodies();
        let still = bodies.iter().filter(|(id, _)| town.mps(*id) < 0.1).count();
        town.world.despawn(stands).unwrap();
        let before: BTreeMap<_, _> = bodies.into_iter().collect();
        let mut moved = BTreeSet::new();
        for _ in 0..MINUTE {
            town.tick();
            for (id, b) in town.bodies() {
                let was = before[&id].middle;
                if (b.middle.0 - was.0).hypot(b.middle.1 - was.1) > 2.0 {
                    moved.insert(id);
                }
            }
        }
        println!(
            "{lights:?}: {still} of {} stood, {} went round it, {stood} ticks inside",
            before.len(),
            through.len()
        );
        assert_eq!(stood, 0, "{lights:?}: somebody stands inside");
        assert!(through.len() > 5, "{lights:?}");
        assert_eq!(moved.len(), before.len(), "{lights:?}");
    }
}

/// The lanes and cars of a graph that is not one street.
fn street_on(roads: Roads) -> Street {
    Street {
        lanes: roads.graph(),
        flow: TrafficFlow::new(HZ).unwrap(),
        users: Vec::new(),
    }
}

/// Three lanes to a junction at 0, of which only the left one goes on.
fn two_lanes_end() -> Street {
    let mut roads = Roads::default();
    let j = roads.junction(0.0, 0.0);
    roads.street(End::Open(-350.0, 0.0), End::At(j), THREE_ONE_WAY);
    roads.street(End::At(j), End::Open(0.0, -200.0), ONE_WAY);
    street_on(roads)
}

#[test]
fn one_that_waits_to_be_let_in_outlasts_a_player_beside_it() {
    let mut street = two_lanes_end();
    street.add(0, (-40.0, 0.0), 0.0);
    // It drives to the end of its lane and asks there.
    for _ in 0..20 * SECOND {
        let beside = hatchback(at(-150.0, -3.5), Vec3::X, Vec3::ZERO);
        let (x, _) = street.front(0);
        // Something beside it, so that it does not change on the way.
        street.users = vec![hatchback(at(x - 4.0, -3.5), Vec3::X, Vec3::X * 0.1), beside];
        street.step();
    }
    let (x, mps) = street.front(0);
    assert!(mps < 0.1);
    let z = |street: &Street| {
        let pose = street.flow.pose(&street.lanes, AgentId(0)).unwrap();
        pose.pos.0.z
    };
    assert!(z(&street).abs() < 0.1);
    // The player's car beside its back, and a car behind that one, which lets it in.
    street.users = vec![hatchback(at(x - 4.0, -3.5), Vec3::X, Vec3::ZERO)];
    street.add(1, ((x - 4.0 - 2.25 - 2.5) as f32, -3.5), 0.0);
    for _ in 0..30 * SECOND {
        street.step();
        assert!(z(&street).abs() < 0.1, "it changes into the player");
    }
    street.users.clear();
    let mut ticks = 0;
    while z(&street) > -3.4 {
        street.step();
        ticks += 1;
        assert!(ticks < 30 * SECOND, "it stays for good");
    }
    println!("over after {} s", ticks / SECOND);
}

#[test]
fn one_that_drives_ahead_hides_nobody() {
    // The player cuts in 5 m ahead at 25 m/s and goes round somebody 15 m ahead of the car.
    let mut street = Street::new(1_000.0, ONE_WAY, 14.0);
    street.add(0, (165.0, 0.0), 14.0);
    let stands = RoadUser::person(at(180.3, 0.0), Vec3::ZERO);
    let mut nearest = f64::INFINITY;
    for tick in 0..20 * SECOND {
        let t = tick as f64 / f64::from(HZ);
        let (x, z) = (172.25 + 25.0 * t, 12.0 * t);
        let v = Vec3::new(25.0, 0.0, 12.0);
        street.users = vec![stands, hatchback(at(x, z), Vec3::X, v)];
        street.step();
        assert_eq!(street.touch(), 0.0, "tick {tick}");
        nearest = nearest.min(180.0 - street.front(0).0);
    }
    println!("stands {nearest} m before them");
    assert!(nearest > 1.0);
}

#[test]
fn one_that_changes_lanes_minds_both() {
    // Once it begins, a player drives on fast from just ahead of it on its old lane, and somebody
    // stands on the new one a little further on.
    let mut ran = 0;
    for ahead_m in [12.0, 13.0, 14.0, 16.0, 20.0, 26.0] {
        let mut street = Street::new(3_000.0, TWO_ONE_WAY, LIMIT_MPS);
        street.add(0, (170.0, 1.75), 12.0);
        let (mut stands, mut fast, mut nearest) = (None, None, f64::INFINITY);
        for tick in 0..60 * SECOND {
            let slow = 230.0 + 5.5 * tick as f64 / f64::from(HZ);
            let player = if let Some(x) = &mut fast {
                *x += 20.0 / f64::from(HZ);
                hatchback(at(*x, 1.75), Vec3::X, Vec3::X * 20.0)
            } else {
                hatchback(at(slow, 1.75), Vec3::X, Vec3::X * 5.5)
            };
            street.users = vec![player];
            street.users.extend(stands);
            street.step();
            let (x, _) = street.front(0);
            if stands.is_none() && street.flow.stats().changing > 0 {
                fast = Some(x + 5.0);
                stands = Some(RoadUser::person(at(x + ahead_m + 0.3, -1.75), Vec3::ZERO));
                ran += 1;
            }
            if let Some(person) = &stands {
                nearest = nearest.min(person.pos.0.x - 0.3 - street.front(0).0);
            }
            assert_eq!(street.touch(), 0.0, "{ahead_m} m, tick {tick}");
        }
        println!("{ahead_m} m ahead: {nearest} m before them");
        assert!(nearest > 1.0);
    }
    assert_eq!(ran, 6);
}

#[test]
fn one_that_leaves_a_junction_does_not_hide_one_in_it() {
    let mut roads = Roads::default();
    let j = roads.junction(0.0, 0.0);
    roads.street(End::Open(-200.0, 0.0), End::At(j), ONE_WAY);
    roads.street(End::At(j), End::Open(200.0, 0.0), ONE_WAY);
    let mut street = street_on(roads);
    for slot in street.lanes.signal_slots().collect::<Vec<_>>() {
        street.lanes.set_signal_state(slot, SignalState::Green);
    }
    let line = -f64::from(RADIUS_M);
    street.add(0, (line as f32 - 30.0, 0.0), 8.0);
    // As it comes to the line the player cuts in and drives on fast, past somebody who steps into
    // the junction.
    let stands = RoadUser::person(at(8.0, 0.0), Vec3::ZERO);
    let mut player: Option<f64> = None;
    for _ in 0..30 * SECOND {
        let front = street.front(0).0;
        if player.is_none() && front > line - 18.0 {
            player = Some(front + 3.0 + 2.25);
        }
        if let Some(x) = &mut player {
            *x += 18.0 / f64::from(HZ);
            let ahead = hatchback(at(*x, 0.0), Vec3::X, Vec3::X * 18.0);
            street.users = vec![stands, ahead];
        }
        street.step();
        let (x, mps) = street.front(0);
        assert!(x <= line || mps > 0.1, "it stands inside, at {x}");
    }
    assert!((line - 3.0..=line).contains(&street.front(0).0));
}

#[test]
fn no_horn_at_a_red_light() {
    // The player first at the line, in a car and in a lorry.
    for half_m in [2.25f32, 6.0] {
        let mut street = street_on(cross(400.0));
        let slots: Vec<_> = street.lanes.signal_slots().collect();
        let light = |street: &mut Street, state: SignalState| {
            for slot in &slots {
                street.lanes.set_signal_state(*slot, state);
            }
        };
        light(&mut street, SignalState::Red);
        street.add(0, (-80.0, 1.75), 8.0);
        let middle = at(-f64::from(RADIUS_M + half_m) - 1.0, 1.75);
        let player = RoadUser {
            ahead: Vec3::X * half_m,
            ..hatchback(middle, Vec3::X, Vec3::ZERO)
        };
        street.users = vec![player];
        for _ in 0..40 * SECOND {
            street.step();
            assert_eq!(street.flow.blocked().count(), 0);
        }
        assert!(street.front(0).1 < 0.1);
        light(&mut street, SignalState::Green);
        for _ in 0..3 * SECOND {
            street.step();
        }
        let blocked: Vec<_> = street.flow.blocked().collect();
        assert_eq!(blocked.len(), 1, "half of it {half_m} m");
        assert!((2.9..3.1).contains(&blocked[0].1), "{blocked:?}");
    }
}

#[test]
fn a_pushed_parked_car() {
    let street = |parked: f32| {
        let mut roads = Roads::default();
        roads.parking = true;
        roads.street(End::Open(0.0, 0.0), End::Open(400.0, 0.0), TWO_WAY);
        let mut town = Town::new(roads.graph(), anywhere(), NoHooks);
        ground(&mut town.world, 1_500.0);
        let profile = PopulationProfile {
            parked: DensityCurve::flat(parked),
            ..town::profile("town", 0.0, MIX)
        };
        town.dense(profile, Vec::new(), 1);
        let vehicles = town::models().into_iter().map(|(a, m)| (a, m.vehicle));
        town.world
            .insert_resource(ParkedCars::new(5, vehicles.collect()));
        town.sources(everywhere(200.0, 0.0));
        for _ in 0..5 * SECOND {
            town.tick();
        }
        town.add(record(0, 1, at(40.0, 1.75), 1));
        town
    };
    let bodies = |town: &Town| -> Vec<(f64, f64, Entity)> {
        let shown = town.world.resource::<ParkedCars>().unwrap().shown();
        let body = |s: &euc_population::ShownCar| Some((s.pos.0.x, s.pos.0.z, s.entity?));
        shown.iter().filter_map(body).collect()
    };
    let run = |mut town: Town| {
        let mut speeds = Vec::new();
        for _ in 0..40 * SECOND {
            town.tick();
            speeds.push(town.mps(AgentId(0)).to_bits());
        }
        speeds
    };
    let full = street(1.0);
    assert!(bodies(&full).len() > 20);
    assert_eq!(run(full), run(street(0.0)), "the ones in their spots");

    let mut town = street(1.0);
    let on_side = |b: &&(f64, f64, Entity)| b.1 > 0.0 && b.0 > 200.0;
    let (x, _, pushed) = *bodies(&town).iter().find(on_side).unwrap();
    let place = town.world.get_mut::<WorldTransform>(pushed).unwrap();
    place.position = place.position.offset(Vec3::Z * -2.0);
    for _ in 0..40 * SECOND {
        town.tick();
        assert_eq!(town.touch(&[town.slab(pushed)]), 0.0);
    }
    let nose = town.slab(town.entity(0).unwrap()).nose().0;
    println!("stands {} m before it", x - nose);
    assert!(town.mps(AgentId(0)) < 0.01 && (1.0..9.0).contains(&(x - nose)));
    assert_eq!(town.flow().blocked().count(), 1);
}

#[test]
fn a_car_the_game_took() {
    let mut town = street_town(1_500.0, ONE_WAY);
    town.sources(everywhere(300.0, 0.0));
    for (id, x) in [(0, 200.0), (1, 160.0), (2, 120.0)] {
        town.add(record(id, 1, at(x, 0.0), 1));
    }
    for _ in 0..15 * SECOND {
        town.tick();
    }
    assert_eq!(town.flow().ids().count(), 3);
    let taken = town.entity(0).unwrap();
    town.world.remove::<KinematicPath>(taken).unwrap();
    town.world.get_mut::<Vehicle>(taken).unwrap().fidelity = Fidelity::Reduced;
    *town.world.get_mut::<VehicleInput>(taken).unwrap() = VehicleInput {
        brake: 1.0,
        ..VehicleInput::default()
    };
    for _ in 0..40 * SECOND {
        town.tick();
        assert_eq!(town.touch_others(taken), 0.0);
    }
    assert_eq!(town.flow().ids().count(), 2);
    for id in [1, 2] {
        assert!(town.mps(AgentId(id)) < 0.01, "car {id} goes on");
    }
    assert_eq!(
        town.flow().blocked().map(|b| b.0 .0).collect::<Vec<_>>(),
        [1]
    );
    town.world.despawn(taken).unwrap();
    for _ in 0..15 * SECOND {
        town.tick();
    }
    for id in [1, 2] {
        assert!(town.mps(AgentId(id)) > 8.0, "car {id} stands");
    }
}

trait TouchOthers {
    /// How deep a vehicle is in a car of the traffic.
    fn touch_others(&self, entity: Entity) -> f64;
}

impl TouchOthers for Town {
    fn touch_others(&self, entity: Entity) -> f64 {
        let own = self.slab(entity);
        let live = self
            .live()
            .into_iter()
            .filter(|(id, e)| *e != entity && self.flow().ids().any(|other| other == *id));
        live.map(|(_, e)| self.slab(e).overlap(&own))
            .fold(0.0, f64::max)
    }
}

/// A place in the streets, and the way of the lane there.
fn any_place(g: &LaneGraph, rng: &mut Rng) -> (WorldPos, Vec3) {
    let lanes: Vec<_> = g
        .lanes()
        .filter(|(_, l)| l.kind() == LaneKind::Car && l.length_m() > 10.0)
        .collect();
    let (_, lane) = lanes[rng.below(lanes.len() as u32) as usize];
    let s_m = rng.unit() * lane.length_m();
    (lane.point_at(s_m), lane.direction_at(s_m))
}

trait Draws {
    fn below(&mut self, n: u32) -> u32;
    fn unit(&mut self) -> f32;
}

impl Draws for Rng {
    fn below(&mut self, n: u32) -> u32 {
        (self.next_u64() % u64::from(n)) as u32
    }
    fn unit(&mut self) -> f32 {
        (self.next_u64() >> 40) as f32 / (1u64 << 24) as f32
    }
}

#[test]
fn nobody_comes_into_one() {
    let new_town = |seed: u64| {
        let mut town = Town::new(grid(4, 100.0).graph(), anywhere(), NoHooks);
        town.dense(town::profile("town", 40.0, MIX), Vec::new(), seed);
        town.sources(everywhere(150.0, 150.0));
        town
    };
    let mut town = new_town(0);
    let mut rng = Rng::stream(7, StreamId(1));
    let mut users: Vec<RoadUser> = Vec::new();
    let (mut seen, mut new, mut near) = (BTreeSet::new(), 0, 0);
    for tick in 0..8 * MINUTE {
        if tick % (5 * SECOND) == 0 {
            town = new_town(tick);
            seen.clear();
            users.clear();
            for i in 0..60 {
                let (pos, way) = any_place(&town.lanes, &mut rng);
                users.push(match i % 3 {
                    0 => RoadUser::person(pos, Vec3::ZERO),
                    1 => hatchback(pos.offset(way * -(CAR_M / 2.0)), way, Vec3::ZERO),
                    _ => hatchback(pos.offset(way * -(CAR_M / 2.0)), way, way * 10.0),
                });
            }
        }
        for user in &mut users {
            user.pos = user.pos.offset(user.velocity_mps * (1.0 / HZ as f32));
        }
        town.name(users.clone());
        town.tick();
        let slabs: Vec<Slab> = users.iter().map(slab_of).collect();
        for (id, entity) in town.live() {
            if !seen.insert(id) {
                continue;
            }
            new += 1;
            let own = town.slab(entity);
            let mps = f64::from(town.mps(id));
            for (user, slab) in users.iter().zip(&slabs) {
                assert_eq!(own.overlap(slab), 0.0, "{id:?} came into {user:?}");
                // One that comes along behind it in the same lane.
                let d = (own.middle.0 - slab.middle.0, own.middle.1 - slab.middle.1);
                let along = d.0 * slab.ahead.0 + d.1 * slab.ahead.1;
                let across = (d.0 * slab.ahead.1 - d.1 * slab.ahead.0).abs();
                let same = own.ahead.0 * slab.ahead.0 + own.ahead.1 * slab.ahead.1 > 0.9;
                let gap = along - own.half.1 - slab.half.1;
                let goes = f64::from(user.velocity_mps.length());
                if same && across < 1.0 && (0.0..60.0).contains(&gap) {
                    near += 1;
                    // As much as 3 m/s² for both.
                    let stops = (goes * goes - mps * mps).max(0.0) / 2.0;
                    assert!(
                        stops / gap <= 3.0,
                        "{id:?}: brakes at {} over {gap} m",
                        stops / gap
                    );
                }
            }
        }
    }
    println!("{new} new cars, {near} with one behind it");
    assert!(new > 2_000 && near > 200);
}

#[test]
fn over_and_under() {
    let new = || {
        let mut street = Street::new(800.0, ONE_WAY, LIMIT_MPS);
        street.add(0, (100.0, 0.0), LIMIT_MPS);
        street
    };
    let alone = new().speeds(40 * SECOND, |_, _| {});
    let place = |x: f64, y: f64| WorldPos(DVec3::new(x, y, 0.0));
    let sees = |users: Vec<RoadUser>| {
        new().speeds(40 * SECOND, |street, _| street.users.clone_from(&users)) != alone
    };
    let car = |pos| hatchback(pos, Vec3::X, Vec3::ZERO);
    assert!(sees(vec![car(place(300.0, 0.5))]));
    let nan = Vec3::new(f32::NAN, 0.0, 0.0);
    for user in [
        car(place(300.0, 5.0)),
        car(place(300.0, -5.0)),
        car(place(f64::NAN, 0.0)),
        RoadUser::person(place(300.0, 0.0), nan),
        RoadUser {
            ahead: nan,
            ..car(place(300.0, 0.0))
        },
    ] {
        assert!(!sees(vec![user]), "{user:?}");
    }
}

/// Somebody who crosses a street, waits at its other side and crosses another.
struct Walker {
    from: WorldPos,
    way: Vec3,
    across_m: f32,
    gone_m: f32,
    waits_s: f32,
}

impl Walker {
    fn new(g: &LaneGraph, rng: &mut Rng) -> Self {
        loop {
            let (pos, along) = any_place(g, rng);
            // The middle of the street, for they all lie on the hundreds.
            let near = |a: f64| (a / 100.0).round() * 100.0;
            let (x, z) = (pos.0.x, pos.0.z);
            let ((middle, off), way) = if along.x.abs() > 0.5 {
                ((at(x, near(z)), (x - near(x)).abs()), Vec3::Z)
            } else {
                ((at(near(x), z), (z - near(z)).abs()), Vec3::X)
            };
            // Anywhere but in a junction or right behind one.
            if off < f64::from(RADIUS_M) + 6.0 {
                continue;
            }
            let way = if rng.unit() < 0.5 { way } else { -way };
            return Self {
                from: middle.offset(way * -9.0),
                way,
                across_m: 18.0,
                gone_m: 0.0,
                waits_s: 1.0 + 10.0 * rng.unit(),
            };
        }
    }

    fn walk(&mut self, g: &LaneGraph, rng: &mut Rng, cars: &[TrafficPose]) -> RoadUser {
        let dt = 1.0 / HZ as f32;
        let mut mps = 0.0;
        if self.waits_s > 0.0 {
            self.waits_s -= dt;
        } else if self.gone_m > 0.0
            || cars.iter().all(|car| {
                // From the kerb: any car that comes and is nearer than its road to stop and 5 m.
                let middle = self.from.offset(self.way * (self.across_m / 2.0));
                let to = middle.relative_to(car.pos);
                let along = to.dot(car.forward);
                let beside = to.dot(car.forward.cross(Vec3::Y)).abs();
                let has_passed = along < -(CAR_M + 2.0);
                has_passed || beside > 9.0 || along > car.speed_mps.powi(2) / 6.0 + 5.0
            })
        {
            mps = 1.4;
            self.gone_m += mps * dt;
        }
        if self.gone_m >= self.across_m {
            *self = Self::new(g, rng);
            mps = 0.0;
        }
        RoadUser::person(self.from.offset(self.way * self.gone_m), self.way * mps)
    }
}

/// The player's car, which finds its way as the traffic does but obeys nobody.
struct Wanderer {
    flow: TrafficFlow,
    entity: Entity,
    pos: WorldPos,
    ahead: Vec3,
    stops_s: f32,
}

impl Wanderer {
    fn new(town: &mut Town) -> Self {
        let mut flow = TrafficFlow::new(HZ).unwrap();
        let place = lane_at(&town.lanes, 50.0, 1.75, 1.0, 0.0);
        let mut own = car(0, place);
        own.driver.desired_speed_factor = 10.0 / LIMIT_MPS;
        flow.insert(&town.lanes, own).unwrap();
        let entity = own_vehicle(&mut town.world, HATCHBACK, at(50.0, 1.75), Vec3::X);
        Self {
            flow,
            entity,
            pos: at(50.0, 1.75),
            ahead: Vec3::X,
            stops_s: 0.0,
        }
    }

    /// Moves it on. It stops for a car in front of it, but after 5 s it pushes on.
    fn drive(&mut self, town: &mut Town, dark: &LaneGraph, rng: &mut Rng, waited_s: &mut f32) {
        let cars: Vec<RoadUser> = town
            .bodies()
            .into_iter()
            .map(|(_, b)| {
                let ahead = Vec3::new(b.ahead.0 as f32, 0.0, b.ahead.1 as f32);
                hatchback(at(b.middle.0, b.middle.1), ahead, Vec3::ZERO)
            })
            .collect();
        let dt = 1.0 / HZ as f32;
        if self.stops_s > 0.0 {
            self.stops_s -= dt;
        } else if rng.unit() < dt / 40.0 {
            self.stops_s = 2.0 + 10.0 * rng.unit();
        }
        let mut mps = 0.0;
        if self.stops_s <= 0.0 {
            let pushes = *waited_s > 5.0;
            self.flow.set_road_users(if pushes { &[] } else { &cars });
            self.flow.step(dark);
            mps = self.flow.pose(dark, AgentId(0)).unwrap().speed_mps;
            *waited_s = if mps < 0.1 || (pushes && *waited_s < 8.0) {
                *waited_s + dt
            } else {
                0.0
            };
        }
        let pose = self.flow.pose(dark, AgentId(0)).unwrap();
        self.pos = pose.pos.offset(pose.forward * (-CAR_M / 2.0));
        self.ahead = pose.forward;
        drive(&mut town.world, self.entity, self.pos, self.ahead, mps);
    }
}

/// The last ten seconds of a car: its box and speed.
type Track = VecDeque<(Slab, f32)>;
const TRACK: usize = 10 * HZ as usize / LOOKS;
/// Ticks between two looks.
const LOOKS: usize = 2;

/// Whether the car could have stopped, at 6 m/s², for somebody whose boxes these were: they came
/// into its way at the last look from which on they were over what it still drove over.
fn could_stop(track: &Track, user: &VecDeque<Slab>) -> bool {
    let n = track.len().min(user.len());
    let (track, user): (Vec<_>, Vec<_>) = (
        track.iter().skip(track.len() - n).collect(),
        user.iter().skip(user.len() - n).collect(),
    );
    let is_in_way = |i: usize| (i..n).any(|k| track[k].0.overlap(user[i]) > 0.0);
    let since = (0..n).rev().take_while(|i| is_in_way(*i)).last();
    let Some(since) = since else {
        return false;
    };
    let gap: f64 = track[since..]
        .windows(2)
        .map(|w| f64::from(w[0].1) * LOOKS as f64 / f64::from(HZ))
        .sum();
    let v = f64::from(track[since].1);
    v * v / 12.0 + 0.5 < gap
}

#[test]
fn ten_minutes_with_a_wanderer() {
    // The roads, and how often somebody must have crossed.
    let towns: [(fn() -> Roads, u32); 2] =
        [(|| grid(4, 100.0), 300), (|| wide_grid(4, 100.0), 200)];
    std::thread::scope(|scope| {
        for (roads, crossings) in towns {
            scope.spawn(move || with_a_wanderer(roads, crossings));
        }
    });
}

fn with_a_wanderer(roads: fn() -> Roads, crossings: u32) {
    let mut town = town_of(roads(), 150, Lights::Default);
    // The player's way is over the same streets, with every light green.
    let mut dark = roads().graph();
    let mut signals = TrafficController::new(HZ).unwrap();
    no_lights(&dark, &mut signals, Lights::Off);
    signals.update(&mut dark, &TrafficFlow::new(HZ).unwrap());
    let mut rng = Rng::stream(11, StreamId(1));
    let mut player = Wanderer::new(&mut town);
    let mut waited_s = 0.0;
    let mut walkers: Vec<Walker> = (0..30)
        .map(|_| Walker::new(&town.lanes, &mut rng))
        .collect();
    let mut tracks: BTreeMap<AgentId, Track> = BTreeMap::new();
    let mut boxes: Vec<VecDeque<Slab>> = vec![VecDeque::new(); 31];
    let mut stood: BTreeMap<AgentId, u64> = BTreeMap::new();
    let mut touches: BTreeSet<(AgentId, usize)> = BTreeSet::new();
    let (mut late, mut crossed, mut longest, mut most_blocked) = (0, 0, 0, 0);
    let mut faults = Vec::new();
    for tick in 0..10 * MINUTE {
        let cars: Vec<TrafficPose> = town
            .flow()
            .ids()
            .filter_map(|id| town.flow().pose(&town.lanes, id))
            .collect();
        player.drive(&mut town, &dark, &mut rng, &mut waited_s);
        let mut people = Vec::new();
        for w in &mut walkers {
            let was = w.gone_m;
            people.push(w.walk(&town.lanes, &mut rng, &cars));
            crossed += u32::from(was > 0.0 && w.gone_m == 0.0);
        }
        town.name(people.clone());
        town.tick();
        most_blocked = most_blocked.max(town.flow().stats().blocked);
        let blocked: BTreeSet<AgentId> = town.flow().blocked().map(|b| b.0).collect();
        for id in town.flow().ids().collect::<Vec<_>>() {
            let s = stood.entry(id).or_default();
            let stands = town.mps(id) < 0.1 && !blocked.contains(&id);
            *s = if stands { *s + 1 } else { 0 };
            longest = longest.max(*s);
        }
        if !(tick as usize).is_multiple_of(LOOKS) {
            continue;
        }
        let mut users: Vec<Slab> = people.iter().map(slab_of).collect();
        users.push(town.slab(player.entity));
        for (own, user) in boxes.iter_mut().zip(&users) {
            // One that walks somewhere else now has no past.
            let jumps = own.back().is_some_and(|b| {
                (b.middle.0 - user.middle.0).hypot(b.middle.1 - user.middle.1) > 2.0
            });
            if jumps {
                own.clear();
            }
            own.push_back(*user);
            if own.len() > TRACK {
                own.pop_front();
            }
        }
        for (id, body) in town.bodies() {
            let mps = town.mps(id);
            let track = tracks.entry(id).or_default();
            track.push_back((body, mps));
            if track.len() > TRACK {
                track.pop_front();
            }
            for (i, user) in users.iter().enumerate() {
                let far = (body.middle.0 - user.middle.0).hypot(body.middle.1 - user.middle.1);
                if far > 12.0 || body.overlap(user) < 0.02 {
                    touches.remove(&(id, i));
                    continue;
                }
                // Into its side or its back, or while it stands, is the other's doing.
                let nose = body.nose();
                let (dx, dz) = (user.middle.0 - nose.0, user.middle.1 - nose.1);
                let ahead = dx * body.ahead.0 + dz * body.ahead.1;
                if !touches.insert((id, i)) || mps < 0.3 || ahead < 0.0 {
                    continue;
                }
                if could_stop(track, &boxes[i]) {
                    faults.push((tick, id, i, mps));
                } else {
                    late += 1;
                }
            }
        }
    }
    println!(
        "{crossed} crossed, {late} came too late to stop for, {} faults, {most_blocked} blocked \
         at once, longest stand {} s",
        faults.len(),
        longest / SECOND
    );
    assert!(faults.is_empty(), "{:?}", &faults[..faults.len().min(10)]);
    assert!(crossed > crossings && most_blocked > 1);
    assert!(longest < 3 * MINUTE);
}

/// 150 cars on 16 junctions without road users: the state after ten minutes is the one it was
/// before traffic knew of them, `0xebcaeff961db8c10`.
#[test]
fn the_same_town_without_them() {
    let run = |named: bool| {
        let mut g = grid(4, 100.0).graph();
        let mut traffic = Traffic::new(HZ).unwrap();
        let mut id = 0;
        for step in 0..12 {
            let s_m = 5.5 + 12.0 * step as f32;
            for (lane, l) in g.lanes() {
                if id < 150
                    && s_m < l.length_m()
                    && traffic.flow.insert(&g, car(id, (lane, s_m))).is_ok()
                {
                    id += 1;
                }
            }
        }
        // Beside the streets, where nobody drives.
        let users: Vec<RoadUser> = (0..100)
            .map(|i| {
                RoadUser::person(
                    at(50.0 + f64::from(i % 10) * 0.5, 40.0 + f64::from(i)),
                    Vec3::X,
                )
            })
            .filter(|u| (20.0..80.0).contains(&u.pos.0.z.rem_euclid(100.0)))
            .collect();
        if named {
            traffic.flow.set_road_users(&users);
        }
        for _ in 0..10 * MINUTE {
            traffic.step(&mut g);
        }
        assert_eq!(traffic.flow.blocked().count(), 0);
        traffic.flow.state_hash()
    };
    let hash = run(false);
    println!("{hash:#x}");
    assert_eq!(hash, run(true));

    let run = |workers: usize| {
        let lanes = grid(4, 100.0).graph();
        let mut town = Town::with_workers(lanes, anywhere(), NoHooks, workers);
        town.fill(100, 12.0, 1);
        town.sources(everywhere(150.0, 150.0));
        own_vehicle(&mut town.world, TRUCK, at(150.0, 101.75), Vec3::X);
        let mut rng = Rng::stream(3, StreamId(1));
        let place = |_| RoadUser::person(any_place(&town.lanes, &mut rng).0, Vec3::ZERO);
        let people: Vec<RoadUser> = (0..10).map(place).collect();
        town.name(people);
        let (mut hashes, mut most_blocked) = (Vec::new(), 0);
        for _ in 0..2 * MINUTE {
            town.tick();
            most_blocked = most_blocked.max(town.flow().stats().blocked);
            hashes.push(town.flow().state_hash());
        }
        println!("{most_blocked} blocked at once");
        assert!(most_blocked > 3);
        hashes
    };
    assert!(run(0) == run(3), "the same with workers");
}
