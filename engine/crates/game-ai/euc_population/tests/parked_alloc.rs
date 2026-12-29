//! A tick in which no parked car comes or goes and no lane loads allocates nothing for them
//! (POP-17). Its own test binary without libtest's harness, so nothing else allocates while the
//! counting allocator counts.

#[path = "support/roads.rs"]
mod roads;
#[path = "support/town.rs"]
mod town;

use euc_math::Vec3;
use euc_memory::CountingAllocator;
use euc_nav::LaneKind;
use euc_population::{
    DensityCurve, NoHooks, ParkedCars, PopulationProfile, PopulationTiers, RoadUser, RoadUsers,
};
use town::*;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const TICKS: usize = 600;

fn main() {
    let (mut with, mut without) = (street(true), street(false));
    let shown = |town: &Town| town.world.resource::<ParkedCars>().unwrap().stats();
    let before = shown(&with);
    let parked = allocations(&mut with);
    assert_eq!(shown(&with), before);
    assert!(before.shown > 300 && before.bodies > 20, "{before:?}");
    // The rest of a population tick does.
    assert_eq!(parked, allocations(&mut without), "a warm tick allocated");

    // The count sees cars that come.
    with.sources(everywhere(350.0, 150.0));
    without.sources(everywhere(350.0, 150.0));
    let parked = allocations(&mut with);
    assert!(shown(&with).shown > before.shown);
    assert!(parked > allocations(&mut without), "cars came unseen");
    none_leaves();
    println!("parked_alloc: ok, {TICKS} ticks, {before:?}");
}

/// Cars that wish to drive off (POP-31) and are refused at the last question, whether there is a gap in
/// the traffic: somebody stands in every lane.
fn none_leaves() {
    let (mut with, mut without) = (street(true), street(false));
    let mut people = Vec::new();
    for (_, lane) in with.lanes.lanes().filter(|l| l.1.kind() == LaneKind::Car) {
        let mut s_m = 1.0;
        while s_m < lane.length_m() {
            people.push(RoadUser::person(lane.point_at(s_m), Vec3::ZERO));
            s_m += 3.0;
        }
    }
    let wishes = |town: &mut Town, per_h| {
        let profile = PopulationProfile {
            parked: DensityCurve::flat(0.4),
            parked_leave_per_h: per_h,
            ..profile("town", 20.0, MIX)
        };
        town.dense(profile, Vec::new(), 1);
    };
    // The fewer cars that the hour wants now have to go first.
    for (town, rate) in [(&mut with, 12.0), (&mut without, 12.0)] {
        town.world.insert_resource(RoadUsers(people.clone()));
        town.sources(everywhere(150.0, 150.0));
        wishes(town, rate);
        // Nobody comes alive.
        let tiers = town.world.resource_mut::<PopulationTiers>().unwrap();
        tiers.rules.min_spawn_m = 1.0e6;
        for _ in 0..60 * HZ {
            town.tick();
        }
    }
    let stats = |town: &Town| town.world.resource::<ParkedCars>().unwrap().stats();
    let before = stats(&with);
    let parked = allocations(&mut with);
    assert_eq!(stats(&with), before);
    assert_eq!(before.drove_off, 0);
    assert_eq!(
        parked,
        allocations(&mut without),
        "a refused wish allocated"
    );
    // With nobody in the way they go.
    with.world.insert_resource(RoadUsers::default());
    for _ in 0..60 * HZ {
        with.tick();
    }
    let after = stats(&with);
    assert!(after.drove_off > 0, "{after:?}");
    println!(
        "wishes: {} of {} left once they may",
        after.drove_off, before.shown
    );
}

/// A minute in: all are there, and asleep.
fn street(parks: bool) -> Town {
    let mut rules = anywhere();
    rules.distances.minimal_m = 250.0;
    let mut town = Town::new(roads::parked_grid(8, 4, 100.0).graph(), rules, NoHooks);
    ground(&mut town.world, 1_000.0);
    let profile = PopulationProfile {
        parked: DensityCurve::flat(0.8),
        ..profile("town", 0.0, MIX)
    };
    town.dense(profile, Vec::new(), 1);
    // With no model nothing parks and nothing is done. The other town has the resource too, for how
    // much it costs to put a resource back into the world depends on which others there are.
    let vehicles = models().into_iter().filter(|_| parks);
    let vehicles = vehicles.map(|(a, m)| (a, m.vehicle)).collect();
    town.world.insert_resource(ParkedCars::new(5, vehicles));
    town.sources(everywhere(150.0, 150.0));
    for _ in 0..10 * HZ {
        town.tick();
    }
    town
}

fn allocations(town: &mut Town) -> u64 {
    let before = GLOBAL.report().allocations;
    for _ in 0..TICKS {
        town.populate();
    }
    GLOBAL.report().allocations - before
}
