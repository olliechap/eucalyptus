//! Towns whose cars are sent somewhere, for the tests of POP-23 and POP-25.
// Each test program uses some of it.
#![allow(dead_code)]

use std::sync::{Arc, Mutex};

use euc_ecs::{Entity, World};
use euc_math::{Rng, WorldPos};
use euc_population::{
    send_member, ActivityRef, AgentId, CarTrip, Errand, MemberHooks, PopulationMember, SignalPlan,
    TrafficVehicles, TripEnd,
};

use super::roads::Roads;
use super::town::{anywhere, everywhere, Town};

/// Whose trip ended, and how.
#[derive(Clone, Default)]
pub struct Told(pub Arc<Mutex<Vec<(u64, TripEnd)>>>);

impl MemberHooks for Told {
    fn arrived(&self, world: &mut World, entity: Entity, member: &PopulationMember, end: TripEnd) {
        assert!(world.get::<PopulationMember>(entity).is_some());
        self.0.lock().unwrap().push((member.id.0, end));
    }
}

impl Told {
    pub fn take(&self) -> Vec<(u64, TripEnd)> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

pub fn errand(to: WorldPos, dwell_s: f32) -> Errand {
    Errand {
        activity: ActivityRef(2),
        destination: to,
        dwell_s,
    }
}

/// A town of these streets in which cars come alive anywhere, near the middle.
pub fn town_of(roads: Roads, middle: (f64, f64)) -> (Town, Told) {
    let told = Told::default();
    let mut town = Town::new(roads.graph(), anywhere(), told.clone());
    town.sources(everywhere(middle.0, middle.1));
    (town, told)
}

pub fn lights_off(town: &mut Town) {
    let junctions: Vec<_> = town.lanes.junctions().map(|(id, _, _)| id).collect();
    let traffic = town.world.resource_mut::<TrafficVehicles>().unwrap();
    for id in junctions {
        traffic
            .signals_mut()
            .set_plan(id, SignalPlan::none())
            .unwrap();
    }
}

pub fn front(town: &Town, id: u64) -> ((f64, f64), (f64, f64)) {
    let pose = town.flow().pose(&town.lanes, AgentId(id)).unwrap();
    let ahead = (f64::from(pose.forward.x), f64::from(pose.forward.z));
    ((pose.pos.0.x, pose.pos.0.z), ahead)
}

pub fn trip(town: &Town, id: u64) -> Option<CarTrip> {
    let traffic = town.world.resource::<TrafficVehicles>().unwrap();
    traffic.trip(AgentId(id))
}

pub fn stands(town: &Town, id: u64) -> bool {
    trip(town, id).is_some_and(|t| t.stands)
}

pub fn stop_at(town: &mut Town, id: u64, to: WorldPos, dwell_s: f32) {
    send_member(&mut town.world, AgentId(id), errand(to, dwell_s), true).unwrap();
}

/// Runs each case on a thread of its own.
pub fn side_by_side<T: Copy + Sync>(cases: &[T], run: impl Fn(T) + Sync) {
    std::thread::scope(|scope| {
        for case in cases {
            let run = &run;
            scope.spawn(move || run(*case));
        }
    });
}

pub fn between(rng: &mut Rng, least: f64, most: f64) -> f64 {
    least + (most - least) * f64::from(rng.f32())
}
