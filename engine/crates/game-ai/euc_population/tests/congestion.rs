//! Trips keep out of full, blocked and closed streets, if a game asks for it (POP-20), and every
//! town is as before if it does not.

#[path = "support/again.rs"]
mod again;
#[path = "support/errands.rs"]
mod errands;
#[path = "support/roads.rs"]
mod roads;
#[path = "support/town.rs"]
mod town;
#[path = "support/watch.rs"]
mod watch;

use again::*;
use errands::*;
use euc_math::{Rng, StreamId, Vec3, WorldPos};
use euc_nav::{LaneId, LaneKind, LaneKindMask};
use euc_population::{
    AgentId, Errand, PopulationDriver, PopulationStats, RoadUser, RoadUsers, TrafficFlow,
    TrafficVehicles, VirtualAgent, VirtualAgentStore, VirtualPlanner,
};
use roads::*;
use town::{anywhere, at, everywhere, Town, HZ};

const SECOND: u64 = HZ as u64;
const MINUTE: u64 = 60 * SECOND;

/// A town of `grid(4)` without lights whose cars get one trip after the other, or none.
fn town_on_trips(count: u64, seed: u64, trips: bool, people: &[(f64, f64)]) -> (Town, Again) {
    let again = Again {
        side: 4,
        seed,
        ..Again::default()
    };
    let lanes = grid(4, 100.0).graph();
    let mut town = Town::new(lanes, anywhere(), again.clone());
    town.sources(everywhere(150.0, 150.0));
    lights_off(&mut town);
    let people = people
        .iter()
        .map(|(x, z)| RoadUser::person(at(*x, *z), Vec3::ZERO));
    town.world.insert_resource(RoadUsers(people.collect()));
    put(&mut town, count, 12.0, seed);
    if trips {
        for id in 0..count {
            send(&mut town, id, again.next(id, 0));
        }
    }
    (town, again)
}

fn set_delay(town: &mut Town, lanes: &[LaneId], seconds: f32) {
    let traffic = town.world.resource_mut::<TrafficVehicles>().unwrap();
    for lane in lanes {
        traffic.set_delay(*lane, seconds);
    }
}

/// The lanes of the street from (100, 200) to (200, 200), which has one each way.
fn middle_street(town: &Town) -> Vec<LaneId> {
    let lanes = town.lanes.lanes().filter(|(_, lane)| {
        let p = lane.point_at(lane.length_m() * 0.5).0;
        in_middle_street(p.x, p.z)
    });
    lanes.map(|(id, _)| id).collect()
}

fn in_middle_street(x: f64, z: f64) -> bool {
    (x - 150.0).abs() < 36.0 && (z - 200.0).abs() < 5.0
}

/// Cars that came into the middle street, by their ids, since the last look.
struct Came(Vec<bool>);

impl Came {
    fn new(town: &Town, count: u64) -> Self {
        let mut came = Self(vec![false; count as usize]);
        came.look(town);
        came
    }

    fn look(&mut self, town: &Town) -> Vec<u64> {
        let mut new = Vec::new();
        for (id, was) in (0..).zip(&mut self.0) {
            let pose = town.flow().pose(&town.lanes, AgentId(id));
            let now = pose.is_some_and(|p| in_middle_street(p.pos.0.x, p.pos.0.z));
            if now && !std::mem::replace(was, now) {
                new.push(id);
            }
            *was = now;
        }
        new
    }
}

fn is_free(town: &Town) -> bool {
    let (lanes, flow) = (&town.lanes, town.flow());
    lanes
        .lanes()
        .all(|(id, _)| lanes.congestion(id) == 0.0 && flow.congestion(id) == 0.0)
}

/// Not asked for, it does nothing, though a game set a delay; on and off again, it leaves nothing.
#[test]
fn off_is_as_before() {
    side_by_side(&[true, false], |trips| {
        let [mut plain, mut other] = [(); 2].map(|()| town_on_trips(150, 7, trips, &[]).0);
        let street = middle_street(&other);
        assert!(street.len() >= 2);
        set_delay(&mut other, &street, 300.0);
        let state = |town: &Town| {
            let store = town.world.resource::<VirtualAgentStore>().unwrap();
            (town.flow().state_hash(), store.state_hash())
        };
        let paths = |town: &Town| -> Vec<_> {
            let live = town.live();
            live.iter().map(|(_, e)| town.slab(*e).middle).collect()
        };
        for tick in 0..5 * MINUTE {
            plain.tick();
            other.tick();
            assert_eq!(state(&plain), state(&other), "{trips} at tick {tick}");
            if tick % SECOND == 0 {
                assert_eq!(paths(&plain), paths(&other));
                assert!(is_free(&other));
            }
        }
        measure(&mut other, true);
        for _ in 0..MINUTE {
            other.populate();
        }
        assert!(street.iter().all(|l| other.lanes.congestion(*l) >= 300.0));
        let full = other.lanes.lanes();
        let full = full.filter(|(id, _)| other.flow().congestion(*id) > 0.1);
        assert!(full.count() > 10);
        measure(&mut other, false);
        other.populate();
        assert!(is_free(&other));
    });
}

#[test]
fn a_town_that_wanders_does_not_care() {
    let [mut plain, mut other] = [(); 2].map(|()| town_on_trips(150, 7, false, &[]).0);
    measure(&mut other, true);
    let mut full = 0.0f32;
    for tick in 0..10 * MINUTE {
        plain.populate();
        other.populate();
        for id in 0..150 {
            let place = |town: &Town| {
                let pose = town.flow().pose(&town.lanes, AgentId(id)).unwrap();
                (pose.pos.0, pose.speed_mps)
            };
            assert_eq!(place(&plain), place(&other), "{id} at tick {tick}");
        }
        for (id, _) in other.lanes.lanes() {
            full = full.max(other.flow().congestion(id));
        }
    }
    assert!(full > 0.5, "{full}");
}

/// Somebody stands in both lanes of a street for good. Those who drive round it get there, and those
/// who want to go through it wait.
#[test]
fn they_keep_out_of_a_blocked_street() {
    let count = 100;
    let people = [(150.0, 198.25), (150.0, 201.75)];
    let there = std::sync::Mutex::new([0; 2]);
    side_by_side(&[true, false], |on| {
        let (mut town, again) = town_on_trips(count, 7, true, &people);
        measure(&mut town, on);
        for _ in 0..20 * MINUTE {
            town.populate();
        }
        let [came, gave_up] = again.sums();
        println!("on {on}: {came} there, {gave_up} gave up");
        there.lock().unwrap()[usize::from(on)] = came;
        if !on {
            return;
        }
        town.world.insert_resource(RoadUsers(Vec::new()));
        for _ in 0..6 * MINUTE {
            town.populate();
        }
        let mut came = Came::new(&town, count);
        let mut new = 0;
        for _ in 0..4 * MINUTE {
            town.populate();
            new += came.look(&town).len();
        }
        println!("{new} came into it in 4 minutes once it was free");
        assert!(new > 20, "{new}");
    });
    let [off, on] = there.into_inner().unwrap();
    // 880 and 1,107 when it was measured, less a third of the gain.
    assert!(on >= off + 151, "{on} against {off}");
}

/// A game closes a street: no plan leads through it any more, but to a place in it.
#[test]
fn a_closed_street() {
    let count = 100;
    let (mut town, _) = town_on_trips(count, 8, true, &[]);
    measure(&mut town, true);
    let street = middle_street(&town);
    set_delay(&mut town, &street, 600.0);
    for _ in 0..2 * SECOND {
        town.populate();
    }
    // Everybody is sent anew, so that every plan is a new one.
    let mut rng = Rng::stream(8, StreamId(1 << 40));
    for id in 0..count {
        send(&mut town, id, beside_a_street(&mut rng, 4));
    }
    let is_in_it = |town: &Town, to: WorldPos| {
        let cars = LaneKindMask::of(LaneKind::Car);
        let (lane, _) = town.lanes.nearest_lane(to, Vec3::ZERO, cars).unwrap();
        street.contains(&lane)
    };
    let mut came = Came::new(&town, count);
    // By a plan to it, by a plan that leads through it, and by none.
    let mut ways = [0; 3];
    for _ in 0..10 * MINUTE {
        // Where each went before the tick: a trip may end with it.
        let trips: Vec<_> = (0..count).map(|id| trip(&town, id)).collect();
        town.populate();
        for id in came.look(&town) {
            let planned = trips[id as usize].filter(|trip| trip.junctions_left.is_some());
            let way = match planned {
                Some(trip) if is_in_it(&town, trip.to) => 0,
                Some(_) => 1,
                // It waits for a plan, or has missed a turn, and goes on until it has one.
                None => 2,
            };
            ways[way] += 1;
        }
    }
    let [to_it, through, unplanned] = ways;
    println!("{to_it} came to it, {through} through it, {unplanned} without a plan");
    assert!(to_it > 5, "{to_it}");
    assert_eq!(through, 0);

    set_delay(&mut town, &street, 0.0);
    let mut new = 0;
    for _ in 0..4 * MINUTE {
        town.populate();
        new += came.look(&town).len();
    }
    println!("{new} in 4 minutes once it was open");
    assert!(new > 20, "{new}");
}

/// What was measured and set goes with the cell.
#[test]
fn a_cell_goes_and_comes() {
    let (mut town, _) = town_on_trips(100, 7, true, &[]);
    measure(&mut town, true);
    let street = middle_street(&town);
    set_delay(&mut town, &street, 600.0);
    for _ in 0..MINUTE {
        town.populate();
    }
    let key = chunk_at(150.0, 200.0);
    let here = |town: &Town| -> Vec<LaneId> {
        let all = middle_street(town).into_iter();
        let is_here = |id: &LaneId| {
            let p = town.lanes.lane(*id).unwrap().point_at(1.0).0;
            chunk_at(p.x as f32, p.z as f32) == key
        };
        all.filter(is_here).collect()
    };
    let old = here(&town);
    assert!(!old.is_empty());
    assert!(old.iter().all(|id| town.lanes.congestion(*id) >= 600.0));
    let chunks = grid(4, 100.0).chunks();
    let chunk = chunks.into_iter().find(|c| c.key == key).unwrap();
    assert!(town.lanes.remove_chunk(key));
    town.lanes.insert_chunk(chunk).unwrap();
    for _ in 0..2 * SECOND {
        town.populate();
    }
    let new = here(&town);
    assert_eq!(new.len(), old.len());
    for id in new {
        assert!(!old.contains(&id));
        assert!(town.lanes.congestion(id) < 120.0);
    }
    assert!(old.iter().all(|id| town.flow().congestion(*id) == 0.0));
}

/// Two loops to turn round in, and between them two ways of the same length.
fn two_ways() -> Roads {
    let mut r = Roads::default();
    let places = [
        (0.0, 0.0),
        (0.0, -80.0),
        (300.0, -80.0),
        (300.0, 0.0),
        (300.0, 80.0),
        (0.0, 80.0),
        // The loop on the left, and the one on the right.
        (-80.0, 0.0),
        (-80.0, -80.0),
        (-200.0, -80.0),
        (-200.0, 80.0),
        (-80.0, 80.0),
        (380.0, 0.0),
        (380.0, -80.0),
        (500.0, -80.0),
        (500.0, 80.0),
        (380.0, 80.0),
    ];
    let j: Vec<_> = places.iter().map(|(x, z)| r.junction(*x, *z)).collect();
    let streets = [
        (0, 1),
        (1, 2),
        (2, 3),
        (0, 5),
        (5, 4),
        (4, 3),
        (6, 0),
        (6, 7),
        (7, 8),
        (8, 9),
        (9, 10),
        (10, 6),
        (3, 11),
        (11, 12),
        (12, 13),
        (13, 14),
        (14, 15),
        (15, 11),
    ];
    for (from, to) in streets {
        r.street(End::At(j[from]), End::At(j[to]), TWO_WAY);
    }
    r
}

/// The cars do not all take the one way until it is full, and then all the other.
#[test]
fn it_does_not_swing() {
    const CARS: u64 = 60;
    let run = |on: bool, seed: u64| {
        let (mut town, told) = town_of(two_ways(), (150.0, 0.0));
        lights_off(&mut town);
        put(&mut town, CARS, 12.0, seed);
        measure(&mut town, on);
        // To and fro between the far sides of the two loops, on this side of the street and that.
        let to = |id: u64, right: bool| {
            let side = if id.is_multiple_of(2) { 6.0 } else { -6.0 };
            at(if right { 500.0 } else { -200.0 } + side, 0.0)
        };
        let mut goes_right: Vec<bool> = (0..CARS).map(|id| id / 2 % 2 == 0).collect();
        for id in 0..CARS {
            send(&mut town, id, to(id, goes_right[id as usize]));
        }
        let mut was = vec![0.0; CARS as usize];
        // By the 5 minutes: cars over the middle of the upper way and of the lower one.
        let mut ways = vec![[0u32; 2]; 12];
        let mut trips = 0;
        for tick in 0..60 * MINUTE {
            town.populate();
            for (id, _) in told.take() {
                let goes = &mut goes_right[id as usize];
                *goes = !*goes;
                trips += 1;
                send(&mut town, id, to(id, goes_right[id as usize]));
            }
            for (id, was) in (0..).zip(&mut was) {
                let p = front(&town, id).0;
                let is_over = (p.0 - 150.0) * (*was - 150.0) < 0.0 && p.1.abs() > 60.0;
                if is_over && *was != 0.0 {
                    ways[(tick / (5 * MINUTE)) as usize][usize::from(p.1 > 0.0)] += 1;
                }
                *was = p.0;
            }
        }
        let shares: Vec<f32> = ways
            .iter()
            .map(|[a, b]| *a.max(b) as f32 / (a + b).max(1) as f32)
            .collect();
        println!("on {on}, seed {seed}: {trips} trips, {ways:?}, {shares:.2?}");
        shares
    };
    // Off as well, to compare by eye.
    side_by_side(
        &[(true, 7), (true, 8), (true, 9), (false, 7)],
        |(on, seed)| {
            let shares = run(on, seed);
            // After the first ten minutes.
            assert!(
                !on || shares[2..].iter().all(|share| *share <= 0.65),
                "{seed}: {shares:?}"
            );
        },
    );
}

/// As `a_full_town_of_trips_keeps_moving` in `trips.rs`, with its limits.
#[test]
fn a_town_of_trips_keeps_moving_with_it() {
    let runs = [
        (false, true, 7),
        (false, false, 7),
        (true, true, 7),
        (true, false, 7),
    ];
    side_by_side(&runs, |(wide, lights, seed)| {
        let roads = if wide {
            wide_grid(4, 100.0)
        } else {
            grid(4, 100.0)
        };
        let drove = drives(roads, lights, seed, 250, 20, Goes::KeepClear);
        let [there, gave_up] = drove.ended;
        println!(
            "250 cars, wide {wide}, lights {lights}: {there} there, {gave_up} gave up, {} of {} turns missed, longest stand {} s, {:.2} m/s",
            drove.missed, drove.turns, drove.longest_stand_s, drove.mean_mps
        );
        let most_s = if lights || wide { 360 } else { 240 };
        assert!(drove.longest_stand_s <= most_s, "{wide} {lights}");
        assert!(there >= 4 * gave_up && there > 500, "{wide} {lights}");
    });
}

/// Sends the records on, from one place in a town of `grid(8)` to the next.
struct Roam;

impl VirtualPlanner for Roam {
    fn next_errand(&self, _: &VirtualAgent, rng: &mut Rng) -> Errand {
        errand(beside_a_street(rng, 8), 1.0)
    }
}

/// Cars that drive on lanes near the corner and as records further out, whose routes are searched in
/// parts and read what the traffic measures.
#[test]
fn the_same_with_workers_and_congestion() {
    let run = |workers: usize| -> (Vec<[u64; 2]>, u32) {
        let again = Again {
            side: 8,
            seed: 3,
            ..Again::default()
        };
        let lanes = grid(8, 100.0).graph();
        let mut town = Town::with_workers(lanes, anywhere(), again.clone(), workers);
        town.sources(everywhere(0.0, 0.0));
        lights_off(&mut town);
        measure(&mut town, true);
        town.fill(300, 16.0, 1);
        let driver = PopulationDriver::new(Roam, again.clone());
        town.world.insert_resource(driver);
        for _ in 0..5 * SECOND {
            town.populate();
        }
        let mut routes = 0;
        let hashes = (0..10 * MINUTE).map(|tick| {
            if tick == 0 {
                for id in 0..300 {
                    send(&mut town, id, again.next(id, 0));
                }
            }
            let stats: PopulationStats = town.populate();
            routes += stats.virtual_step.routes_built;
            let store = town.world.resource::<VirtualAgentStore>().unwrap();
            [town.flow().state_hash(), store.state_hash()]
        });
        let hashes = hashes.collect();
        let cars = town.flow().stats().cars;
        println!("{cars} cars");
        assert!((50..250).contains(&cars), "{cars}");
        (hashes, routes)
    };
    let (first, routes) = run(0);
    println!("{routes} virtual routes");
    assert!(routes > 50);
    let (other, _) = run(3);
    let differs = first.iter().zip(&other).position(|(a, b)| a != b);
    assert_eq!(differs, None);
}
