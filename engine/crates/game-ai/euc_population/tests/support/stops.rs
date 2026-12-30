//! A town whose cars drive to one stop at the kerb after another, for the tests of POP-25 and POP-31.
// Each test program uses some of it.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use euc_asset_db::AssetId;
use euc_ecs::{Entity, World};
use euc_math::{Rng, StreamId, WorldPos};
use euc_nav::LaneKind;
use euc_population::{
    send_member, AgentId, ArchetypeId, DensityCurve, MemberHooks, MemberPose, ParkedCars,
    PopulationMember, PopulationProfile, TrafficVehicles, TripEnd, VirtualAgentStore,
};

use super::errands::{between, errand};
use super::roads::parked_grid;
use super::town::{anywhere, at, everywhere, ground, models, profile, record, Town, HZ, MIX};

const SECOND: u64 = HZ as u64;

/// A place beside a street of a grid of `side` by `side` junctions 100 m apart, this far from both
/// of its ends at least.
pub fn beside_a_street(rng: &mut Rng, side: u32, least_m: f64) -> WorldPos {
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
pub fn aside((x, z): (f64, f64), (dx, _): (f64, f64)) -> (f64, bool) {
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
pub struct StopsAgain {
    pub seed: u64,
    pub stops_s: (f64, f64),
    /// No nearer to a junction than this.
    pub least_m: f64,
    /// Whether it only drives past.
    pub passes: bool,
    pub count: Arc<Mutex<BTreeMap<u64, u32>>>,
    /// At the kerb, in the lane, and given up.
    pub ended: Arc<Mutex<[u32; 3]>>,
}

impl StopsAgain {
    pub fn next(&self, world: &mut World, id: AgentId) {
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
pub fn town_of_stops(stops: &StopsAgain, count: u64, parked: Option<f32>, workers: usize) -> Town {
    town_of_stops_told(stops, stops.clone(), count, parked, workers)
}

/// The same with other hooks, which have to call those of the stops.
pub fn town_of_stops_told(
    stops: &StopsAgain,
    hooks: impl MemberHooks + 'static,
    count: u64,
    parked: Option<f32>,
    workers: usize,
) -> Town {
    let lanes = parked_grid(4, 4, 100.0).graph();
    let mut town = Town::with_workers(lanes, anywhere(), hooks, workers);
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
pub fn send_on(town: &mut Town, stops: &StopsAgain) {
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

pub fn share(name: &str, parked: f32) -> PopulationProfile {
    PopulationProfile {
        parked: DensityCurve::flat(parked),
        ..profile(name, 0.0, MIX)
    }
}

/// The vehicle of each archetype, as the traffic of the town has it.
pub fn vehicles() -> BTreeMap<ArchetypeId, AssetId> {
    models().into_iter().map(|(a, m)| (a, m.vehicle)).collect()
}

/// Gives a town parked cars in this share of its spots.
pub fn park(town: &mut Town, parked: f32) {
    ground(&mut town.world, 1_500.0);
    town.dense(share("town", parked), Vec::new(), 1);
    town.world.insert_resource(ParkedCars::new(5, vehicles()));
}
