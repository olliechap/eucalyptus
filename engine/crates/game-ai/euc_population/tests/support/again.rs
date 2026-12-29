//! Towns whose cars get another trip as soon as one ends, for the tests of POP-23 and POP-20.
// Each test program uses some of it.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use euc_ecs::{Entity, World};
use euc_math::{Rng, StreamId, WorldPos};
use euc_population::{
    send_member, AgentId, MemberHooks, PopulationMember, TrafficVehicles, TripEnd,
    VirtualAgentStore,
};

use super::errands::{between, errand, lights_off};
use super::roads::Roads;
use super::town::{anywhere, at, everywhere, record, Town, HZ};
use super::watch::Watch;

const SECOND: u64 = HZ as u64;
const MINUTE: u64 = 60 * SECOND;

pub fn send(town: &mut Town, id: u64, to: WorldPos) {
    send_member(&mut town.world, AgentId(id), errand(to, 0.0), false).unwrap();
}

/// A place beside a street of a grid of `side` by `side` junctions 100 m apart.
pub fn beside_a_street(rng: &mut Rng, side: u32) -> WorldPos {
    let along = 100.0 * f64::from(rng.range_u32(0..side - 1)) + between(rng, 20.0, 80.0);
    let street = 100.0 * f64::from(rng.range_u32(0..side));
    let off = if rng.range_u32(0..2) == 0 { -6.0 } else { 6.0 };
    if rng.range_u32(0..2) == 0 {
        at(along, street + off)
    } else {
        at(street + off, along)
    }
}

/// Every member gets another trip as soon as one ends.
#[derive(Clone, Default)]
pub struct Again {
    pub side: u32,
    pub seed: u64,
    /// Trips that ended there, and those given up, by member.
    pub ended: Arc<Mutex<BTreeMap<u64, [u32; 2]>>>,
}

impl Again {
    pub fn next(&self, id: u64, count: u32) -> WorldPos {
        let mut rng = Rng::stream(self.seed, StreamId(id << 32 | u64::from(count)));
        beside_a_street(&mut rng, self.side)
    }

    pub fn sums(&self) -> [u32; 2] {
        let ended = self.ended.lock().unwrap();
        ended
            .values()
            .fold([0; 2], |a, b| [a[0] + b[0], a[1] + b[1]])
    }
}

impl MemberHooks for Again {
    fn arrived(&self, world: &mut World, _: Entity, member: &PopulationMember, end: TripEnd) {
        let mut ended = self.ended.lock().unwrap();
        let of = ended.entry(member.id.0).or_default();
        of[usize::from(end == TripEnd::GaveUp)] += 1;
        let to = self.next(member.id.0, of[0] + of[1]);
        send_member(world, member.id, errand(to, 0.0), false).unwrap();
    }
}

/// Puts `count` hatchbacks into the streets, `every` metres apart, and lets them all come alive.
pub fn put(town: &mut Town, count: u64, every: f32, seed: u64) {
    let mut places = Vec::new();
    let mut s_m = 16.0;
    while places.len() < count as usize {
        for (_, lane) in town.lanes.lanes() {
            if s_m < lane.length_m() {
                places.push(lane.point_at(s_m));
            }
        }
        s_m += every;
        assert!(s_m < 200.0);
    }
    let mut places = places.into_iter().cycle();
    for (id, place) in (0..count).zip(&mut places) {
        town.add(record(id, 1, place, seed));
    }
    // One that finds no room tries somewhere else.
    for _ in 0..60 {
        for _ in 0..5 * SECOND {
            town.populate();
        }
        for id in (0..count)
            .filter(|id| town.entity(*id).is_none())
            .collect::<Vec<_>>()
        {
            let store = town.world.resource_mut::<VirtualAgentStore>().unwrap();
            store.remove(AgentId(id)).unwrap();
            town.add(record(id, 1, places.next().unwrap(), seed));
        }
    }
    assert_eq!(town.flow().stats().cars, count as u32);
}

/// What the cars of a town do.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Goes {
    Wander,
    Trips,
    /// Trips that keep out of full streets.
    KeepClear,
}

pub fn measure(town: &mut Town, on: bool) {
    let traffic = town.world.resource_mut::<TrafficVehicles>().unwrap();
    traffic.measure_congestion(on);
}

pub struct Drove {
    pub ended: [u32; 2],
    /// Junctions they came through.
    pub turns: u32,
    pub missed: u32,
    pub longest_stand_s: u32,
    pub mean_mps: f32,
}

/// `count` cars for `minutes`, each on one trip after the other, or wandering.
pub fn drives(
    roads: Roads,
    lights: bool,
    seed: u64,
    count: u64,
    minutes: u64,
    goes: Goes,
) -> Drove {
    let again = Again {
        side: 4,
        seed,
        ..Again::default()
    };
    let mut town = Town::new(roads.graph(), anywhere(), again.clone());
    town.sources(everywhere(150.0, 150.0));
    if !lights {
        lights_off(&mut town);
    }
    put(&mut town, count, if count > 200 { 8.0 } else { 12.0 }, seed);
    measure(&mut town, goes == Goes::KeepClear);
    if goes != Goes::Wander {
        for id in 0..count {
            let to = again.next(id, 0);
            send(&mut town, id, to);
        }
    }
    let mut watch = Watch::default();
    let (mut missed, mut turns, mut mps) = (0, 0, 0.0);
    let mut inside = vec![false; count as usize];
    let from_street = |m: f64| (m - (m / 100.0).round() * 100.0).abs();
    for tick in 0..minutes * MINUTE {
        town.populate();
        watch.see(&town.lanes, town.flow());
        missed += town.flow().stats().missed;
        if tick % 6 == 0 {
            let touch = watch.touching(town.flow());
            assert_eq!(touch, None, "at tick {tick}");
            for (id, inside) in inside.iter_mut().enumerate() {
                let flow = town.flow();
                let Some(pose) = flow.pose(&town.lanes, AgentId(id as u64)) else {
                    continue;
                };
                mps += pose.speed_mps;
                let p = pose.pos.0;
                let was = std::mem::replace(inside, from_street(p.x).max(from_street(p.z)) < 14.0);
                turns += u32::from(was && !*inside);
            }
        }
    }
    assert_eq!(town.flow().stats().cars, count as u32);
    Drove {
        ended: again.sums(),
        turns,
        missed,
        longest_stand_s: watch.longest_stand / HZ,
        mean_mps: mps * 6.0 / (minutes * MINUTE * count) as f32,
    }
}
