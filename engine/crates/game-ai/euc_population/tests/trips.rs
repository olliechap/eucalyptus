//! Cars that drive to a place (POP-23): over the junctions of their route, in the lane each turn
//! needs, with a stop at the end if they are told to, and without ever holding up a street.

#[path = "support/roads.rs"]
mod roads;
#[path = "support/town.rs"]
mod town;
#[path = "support/watch.rs"]
mod watch;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use euc_ecs::{Entity, World};
use euc_math::{Rng, StreamId, Vec3, WorldPos};
use euc_nav::{LaneChunk, SignalState};
use euc_population::{
    send_member, ActivityRef, AgentId, ArmSet, CarTrip, Errand, MemberHooks, MemberPose,
    PopulationMember, PopulationTiers, RoadUser, RoadUsers, SignalPhase, SignalPlan, TierRules,
    TrafficFlow, TrafficVehicles, TripEnd, VirtualAgentStore, VirtualMotion, MADE_IDS,
};
use euc_vehicles::{damage_vehicle, examples, DamageComponentId, Fidelity, Vehicle};
use roads::*;
use town::{anywhere, at, everywhere, profile, record, Town, HZ, MIX};
use watch::*;

const SECOND: u64 = HZ as u64;
const MINUTE: u64 = 60 * SECOND;

/// Whose trip ended, and how.
#[derive(Clone, Default)]
struct Told(Arc<Mutex<Vec<(u64, TripEnd)>>>);

impl MemberHooks for Told {
    fn arrived(&self, world: &mut World, entity: Entity, member: &PopulationMember, end: TripEnd) {
        assert!(world.get::<PopulationMember>(entity).is_some());
        self.0.lock().unwrap().push((member.id.0, end));
    }
}

impl Told {
    fn take(&self) -> Vec<(u64, TripEnd)> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

fn errand(to: WorldPos, dwell_s: f32) -> Errand {
    Errand {
        activity: ActivityRef(2),
        destination: to,
        dwell_s,
    }
}

/// A town of these streets in which cars come alive anywhere, near the middle.
fn town_of(roads: Roads, middle: (f64, f64)) -> (Town, Told) {
    let told = Told::default();
    let mut town = Town::new(roads.graph(), anywhere(), told.clone());
    town.sources(everywhere(middle.0, middle.1));
    (town, told)
}

fn lights_off(town: &mut Town) {
    let junctions: Vec<_> = town.lanes.junctions().map(|(id, _, _)| id).collect();
    let traffic = town.world.resource_mut::<TrafficVehicles>().unwrap();
    for id in junctions {
        traffic
            .signals_mut()
            .set_plan(id, SignalPlan::none())
            .unwrap();
    }
}

fn front(town: &Town, id: u64) -> ((f64, f64), (f64, f64)) {
    let pose = town.flow().pose(&town.lanes, AgentId(id)).unwrap();
    let ahead = (f64::from(pose.forward.x), f64::from(pose.forward.z));
    ((pose.pos.0.x, pose.pos.0.z), ahead)
}

/// How far the front is past the place, along its way.
fn past_m(town: &Town, id: u64, to: WorldPos) -> f64 {
    let (at, ahead) = front(town, id);
    (at.0 - to.0.x) * ahead.0 + (at.1 - to.0.z) * ahead.1
}

fn trip(town: &Town, id: u64) -> Option<CarTrip> {
    let traffic = town.world.resource::<TrafficVehicles>().unwrap();
    traffic.trip(AgentId(id))
}

fn stands(town: &Town, id: u64) -> bool {
    trip(town, id).is_some_and(|t| t.stands)
}

fn send(town: &mut Town, id: u64, to: WorldPos) {
    send_member(&mut town.world, AgentId(id), errand(to, 0.0), false).unwrap();
}

fn stop_at(town: &mut Town, id: u64, to: WorldPos, dwell_s: f32) {
    send_member(&mut town.world, AgentId(id), errand(to, dwell_s), true).unwrap();
}

/// Runs each case on a thread of its own.
fn side_by_side<T: Copy + Sync>(cases: &[T], run: impl Fn(T) + Sync) {
    std::thread::scope(|scope| {
        for case in cases {
            let run = &run;
            scope.spawn(move || run(*case));
        }
    });
}

fn between(rng: &mut Rng, least: f64, most: f64) -> f64 {
    least + (most - least) * f64::from(rng.f32())
}

/// A place beside a street of a grid of `side` by `side` junctions 100 m apart.
fn beside_a_street(rng: &mut Rng, side: u32) -> WorldPos {
    let along = 100.0 * f64::from(rng.range_u32(0..side - 1)) + between(rng, 20.0, 80.0);
    let street = 100.0 * f64::from(rng.range_u32(0..side));
    let off = if rng.range_u32(0..2) == 0 { -6.0 } else { 6.0 };
    if rng.range_u32(0..2) == 0 {
        at(along, street + off)
    } else {
        at(street + off, along)
    }
}

/// Ticks until a trip ends.
fn until_told(town: &mut Town, told: &Told, most: u64) -> (u64, Vec<(u64, TripEnd)>) {
    for tick in 1..=most {
        town.populate();
        let ended = told.take();
        if !ended.is_empty() {
            return (tick, ended);
        }
    }
    (most, Vec::new())
}

#[test]
fn a_car_drives_to_a_place() {
    let (mut town, told) = town_of(grid(6, 100.0), (250.0, 250.0));
    town.add(record(0, 1, at(150.0, 101.75), 1));
    town.populate();
    town.populate();
    let mut rng = Rng::stream(1, StreamId(1));
    let (mut longest, mut missed, mut furthest) = (0, 0, 0.0f64);
    for n in 0..100 {
        let (here, _) = front(&town, 0);
        let to = loop {
            let to = beside_a_street(&mut rng, 6);
            let far = (to.0.x - here.0).hypot(to.0.z - here.1);
            if (300.0..=700.0).contains(&far) {
                break to;
            }
        };
        send_member(&mut town.world, AgentId(0), errand(to, 0.0), false).unwrap();
        let mut left = None;
        let mut took = 0;
        let ended = loop {
            town.populate();
            took += 1;
            missed += town.flow().stats().missed;
            let ended = told.take();
            if !ended.is_empty() || took > 5 * MINUTE {
                break ended;
            }
            let now = trip(&town, 0).and_then(|t| t.junctions_left);
            if let (Some(before), Some(now)) = (left, now) {
                assert!(now == before || now + 1 == before, "{n}");
            }
            left = now.or(left);
        };
        assert_eq!(ended, [(0, TripEnd::There)], "{n} to {to:?}");
        assert_eq!(left, Some(0));
        let past = past_m(&town, 0, to);
        assert!((0.0..1.0).contains(&past), "{n}: {past} m");
        longest = longest.max(took);
        furthest = furthest.max(past);
    }
    println!(
        "100 trips, the longest {} s, at most {furthest:.2} m past, {missed} turns missed",
        longest / SECOND
    );

    // The place is behind it, and the street has one lane: round the block.
    let (mut town, told) = town_of(grid(3, 100.0), (100.0, 100.0));
    town.add(record(0, 1, at(150.0, 1.75), 1));
    town.populate();
    let to = at(front(&town, 0).0 .0 - 20.0, 6.0);
    send_member(&mut town.world, AgentId(0), errand(to, 0.0), false).unwrap();
    let (took, ended) = until_told(&mut town, &told, 5 * MINUTE);
    println!("20 m behind: after {} s", took / SECOND);
    assert_eq!(ended, [(0, TripEnd::There)]);
    assert!(took > 15 * SECOND);
    assert!((0.0..1.0).contains(&past_m(&town, 0, to)));
}

/// Every member gets another trip as soon as one ends.
#[derive(Clone, Default)]
struct Again {
    side: u32,
    seed: u64,
    /// Trips that ended there, and those given up, by member.
    ended: Arc<Mutex<BTreeMap<u64, [u32; 2]>>>,
}

impl Again {
    fn next(&self, id: u64, count: u32) -> WorldPos {
        let mut rng = Rng::stream(self.seed, StreamId(id << 32 | u64::from(count)));
        beside_a_street(&mut rng, self.side)
    }

    fn sums(&self) -> [u32; 2] {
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
fn put(town: &mut Town, count: u64, every: f32, seed: u64) {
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

/// Adds a car and waits until it is there.
fn add(town: &mut Town, id: u64, x: f64, z: f64, seed: u64) {
    town.add(record(id, 1, at(x, z), seed));
    for _ in 0..SECOND {
        if town.entity(id).is_some() {
            return;
        }
        town.populate();
    }
    panic!("no room for {id}");
}

struct Drove {
    ended: [u32; 2],
    /// Junctions they came through.
    turns: u32,
    missed: u32,
    longest_stand_s: u32,
    mean_mps: f32,
}

/// `count` cars for `minutes`, each on one trip after the other, or wandering.
fn drives(roads: Roads, lights: bool, seed: u64, count: u64, minutes: u64, trips: bool) -> Drove {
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
    if trips {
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

#[test]
fn a_full_town_of_trips_keeps_moving() {
    let runs = [
        (false, true, 7),
        (false, true, 8),
        (false, true, 9),
        (false, false, 7),
        (true, true, 7),
        (true, false, 7),
    ];
    let long = std::sync::atomic::AtomicU32::new(0);
    side_by_side(&runs, |(wide, lights, seed)| {
        let roads = if wide {
            wide_grid(4, 100.0)
        } else {
            grid(4, 100.0)
        };
        let drove = drives(roads, lights, seed, 250, 20, true);
        let [there, gave_up] = drove.ended;
        println!(
            "250 cars, wide {wide}, lights {lights}, seed {seed}: {there} there, {gave_up} gave up, {} of {} turns missed, longest stand {} s, {:.2} m/s",
            drove.missed, drove.turns, drove.longest_stand_s, drove.mean_mps
        );
        let most_s = if lights || wide { 360 } else { 240 };
        assert!(drove.longest_stand_s <= most_s, "{wide} {lights} {seed}");
        assert!(
            there >= 4 * gave_up && there > 500,
            "{wide} {lights} {seed}"
        );
        if lights && !wide && drove.longest_stand_s >= 240 {
            long.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    });
    assert!(long.into_inner() <= 1);
}

#[test]
fn a_town_of_trips_gets_there() {
    side_by_side(&[true, false], |lights| {
        let [trips, wander] =
            [true, false].map(|trips| drives(grid(4, 100.0), lights, 7, 150, 20, trips));
        let [there, gave_up] = trips.ended;
        println!(
            "150 cars, lights {lights}: {there} there, {gave_up} gave up, {} of {} turns missed, longest stand {} s, {:.2} m/s against {:.2}",
            trips.missed, trips.turns, trips.longest_stand_s, trips.mean_mps, wander.mean_mps
        );
        assert!(there > 500);
        assert!(there >= 19 * gave_up, "{lights}");
        // Cars on trips are slower than wandering ones: the shortest ways turn more often, and more
        // of them lead through the middle. Without lights 0.81 was measured, so the limit there
        // only catches a change for the worse. See reviews/pop23-speed-ruling.md.
        let least = if lights { 0.85 } else { 0.75 };
        assert!(trips.mean_mps >= least * wander.mean_mps, "{lights}");
    });
}

#[test]
fn it_gets_over_in_time() {
    for seed in 0..50 {
        let mut r = Roads::default();
        let j = r.junction(0.0, 0.0);
        r.street(End::Open(-300.0, 0.0), End::At(j), FOUR_LANES);
        for to in [(200.0, 0.0), (0.0, 200.0), (0.0, -200.0)] {
            r.street(End::At(j), End::Open(to.0, to.1), TWO_WAY);
        }
        let (mut town, told) = town_of(r, (0.0, 0.0));
        // To the left, which only the left lane does.
        town.add(record(0, 1, at(-134.0, 5.25), seed));
        town.populate();
        assert_eq!(front(&town, 0).0 .1, 5.25);
        send(&mut town, 0, at(6.0, -100.0));
        let (_, ended) = until_told(&mut town, &told, 2 * MINUTE);
        assert_eq!(ended, [(0, TripEnd::There)], "{seed}");
    }
}

#[test]
fn it_enters_in_the_lane_it_needs() {
    for seed in 0..50 {
        let mut r = Roads::default();
        let (j, k) = (r.junction(0.0, 0.0), r.junction(108.0, 0.0));
        r.street(End::Open(-300.0, 0.0), End::At(j), TWO_WAY);
        r.street(End::At(j), End::At(k), FOUR_LANES);
        r.street(End::At(k), End::Open(108.0, 200.0), TWO_WAY);
        r.street(End::At(k), End::Open(108.0, -200.0), TWO_WAY);
        let (mut town, _) = town_of(r, (0.0, 0.0));
        town.add(record(0, 1, at(-134.0, 1.75), seed));
        town.populate();
        let left = seed % 2 == 0;
        let to = if left {
            at(114.0, -100.0)
        } else {
            at(102.0, 100.0)
        };
        send(&mut town, 0, to);
        while front(&town, 0).0 .0 < 15.0 {
            town.populate();
        }
        let z = front(&town, 0).0 .1;
        assert!(
            (z - if left { 1.75 } else { 5.25 }).abs() < 0.2,
            "{seed}: {z}"
        );
    }
}

/// The tick in which each car crosses the line at x = 186 of the street along z = 100, and how
/// the trips of the two ended.
fn queue_of_two_lanes(trips: bool) -> (Vec<u64>, Vec<(u64, TripEnd)>) {
    let (mut town, told) = town_of(grid(4, 100.0), (150.0, 150.0));
    let junction = town
        .lanes
        .junctions()
        .find(|(_, p, _)| (p.0.x, p.0.z) == (200.0, 100.0));
    let junction = junction.unwrap().0;
    let west = town
        .lanes
        .signal_slot(junction, lane_at(&town.lanes, 180.0, 101.75, 1.0, 0.0).0)
        .unwrap()
        .arm;
    let others = town
        .lanes
        .signal_slots()
        .filter(|s| s.junction == junction && s.arm != west);
    let others: Vec<u8> = others.map(|s| s.arm).collect();
    let phase = |arms: &[u8], green_s| SignalPhase {
        arms: ArmSet::of(arms).unwrap(),
        green_s,
    };
    let plan = SignalPlan {
        phases: vec![phase(&others, 60.0), phase(&[west], 60.0)],
    };
    let traffic = town.world.resource_mut::<TrafficVehicles>().unwrap();
    traffic.signals_mut().set_plan(junction, plan).unwrap();
    let slot = town
        .lanes
        .signal_slots()
        .find(|s| s.junction == junction && s.arm == west);
    let shows = |town: &Town, state| town.lanes.signal_state(slot.unwrap()) == state;
    for state in [SignalState::Green, SignalState::Red] {
        while !shows(&town, state) {
            town.populate();
        }
    }
    // The fifth in each lane is far enough from the line to plan, and needs the other lane.
    for (lane, z) in [101.75, 105.25].into_iter().enumerate() {
        for k in 0..7 {
            let (id, x) = (lane as u64 * 7 + k, 184.0 - 9.0 * k as f64);
            add(&mut town, id, x, z, id);
        }
    }
    for _ in 0..20 * SECOND {
        town.populate();
    }
    assert!(shows(&town, SignalState::Red));
    assert_eq!(town.flow().stats().standing, 14);
    if trips {
        send(&mut town, 4, at(194.0, 150.0));
        send(&mut town, 11, at(206.0, 50.0));
        for _ in 0..SECOND {
            town.populate();
        }
        for id in [4, 11] {
            assert_eq!(trip(&town, id).unwrap().junctions_left, Some(1));
        }
    } else {
        for _ in 0..SECOND {
            town.populate();
        }
    }
    let mut crossed = vec![0; 14];
    let mut ended = Vec::new();
    for tick in 1..5 * MINUTE {
        town.populate();
        ended.extend(told.take());
        for (id, at) in crossed.iter_mut().enumerate() {
            if *at == 0 && front(&town, id as u64).0 .0 > 186.5 {
                *at = tick;
            }
        }
    }
    (crossed, ended)
}

#[test]
fn two_that_need_each_others_lane() {
    let (with, ended) = queue_of_two_lanes(true);
    let (without, _) = queue_of_two_lanes(false);
    println!("over the line at {with:?} with trips, {without:?} without");
    for (a, b) in with.iter().zip(&without) {
        assert!(*a > 0 && *a <= b + SECOND / 2);
    }
    let mut ended = ended;
    ended.sort_by_key(|e| e.0);
    assert_eq!(ended, [(4, TripEnd::There), (11, TripEnd::There)]);
}

#[test]
fn a_blocked_street_is_driven_round() {
    let (mut town, told) = town_of(grid(4, 100.0), (150.0, 150.0));
    lights_off(&mut town);
    // Somebody stands in the lane, and those behind them fill the street.
    let person = RoadUser::person(at(150.0, 1.75), Vec3::ZERO);
    town.world.insert_resource(RoadUsers(vec![person]));
    for id in 100..104 {
        add(&mut town, id, 142.0 - 7.5 * (id - 100) as f64, 1.75, id);
    }
    // The first still goes in, and then it is full.
    for id in 0..4 {
        add(&mut town, id, 60.0 - 12.0 * id as f64, 1.75, id);
        send(&mut town, id, at(250.0, 6.0));
    }
    let mut ended = Vec::new();
    for tick in 0..8 * MINUTE {
        town.populate();
        for one in told.take() {
            println!("{one:?} after {} s", tick / SECOND);
            ended.push(one);
        }
    }
    ended.sort_by_key(|e| e.0);
    let want: Vec<_> = (1..4).map(|id| (id, TripEnd::There)).collect();
    assert_eq!(ended, want);
}

/// Somebody stands for good in the lane that the next turn needs. Nobody gets half way over to it
/// and stays there, nor behind them for the sake of the turn.
#[test]
fn a_lane_that_is_blocked() {
    let to = at(194.0, 150.0);
    let mut longest = 0;
    for case in 0..48u32 {
        let is_car = case % 2 == 0;
        let (mut town, told) = town_of(grid(4, 100.0), (150.0, 150.0));
        lights_off(&mut town);
        if is_car {
            // A car whose trip ended there, sent there again and again.
            add(&mut town, 100, 120.0, 105.25, 1);
            stop_at(&mut town, 100, at(165.0, 106.0), 60.0);
            while !stands(&town, 100) {
                town.populate();
            }
        } else {
            let person = RoadUser::person(at(165.0, 105.25), Vec3::ZERO);
            town.world.insert_resource(RoadUsers(vec![person]));
        }
        // To the right at the end of that street, alone: one that others keep in the lane until it
        // has closed up cannot go round any more, trip or not.
        let z = if case / 2 % 2 == 0 { 101.75 } else { 105.25 };
        add(
            &mut town,
            0,
            20.0 + 5.0 * f64::from(case / 4),
            z,
            u64::from(case),
        );
        send(&mut town, 0, to);
        let mut watch = Watch::default();
        let mut ended = Vec::new();
        for tick in 0..5 * MINUTE {
            if is_car && tick % (20 * SECOND) == 0 {
                stop_at(&mut town, 100, at(165.0, 106.0), 60.0);
            }
            town.populate();
            watch.see(&town.lanes, town.flow());
            watch.stood.remove(&AgentId(100));
            ended.extend(told.take().into_iter().filter(|e| e.0 != 100));
            if !ended.is_empty() {
                break;
            }
        }
        longest = longest.max(watch.longest_stand);
        assert_eq!(ended, [(0, TripEnd::There)], "{case}");
        assert!(watch.longest_stand < 15 * HZ, "{case}");
    }
    println!("longest stand {} ticks", longest);
}

/// It goes round somebody who stands between it and the place where it is to stop.
#[test]
fn a_stop_behind_somebody() {
    let mut r = Roads::default();
    r.street(End::Open(0.0, 0.0), End::Open(700.0, 0.0), FOUR_LANES);
    let (mut town, told) = town_of(r, (300.0, 0.0));
    let person = RoadUser::person(at(280.0, 5.25), Vec3::ZERO);
    town.world.insert_resource(RoadUsers(vec![person]));
    add(&mut town, 0, 245.0, 5.25, 1);
    let to = at(300.0, 6.0);
    stop_at(&mut town, 0, to, 5.0);
    let (_, ended) = until_told(&mut town, &told, 2 * MINUTE);
    assert_eq!(ended, [(0, TripEnd::There)]);
    assert!(past_m(&town, 0, to).abs() < 2.0);
}

#[test]
fn no_way_there() {
    let mut r = grid(3, 100.0);
    // A street that only leads into the town.
    r.street(End::Open(100.0, -200.0), End::At(1), ONE_WAY);
    let (mut town, told) = town_of(r, (100.0, 0.0));
    town.add(record(0, 1, at(50.0, 1.75), 3));
    town.populate();
    send(&mut town, 0, at(100.0, -150.0));
    let mut trail = vec![0usize; 1];
    let centres: Vec<_> = town.lanes.junctions().map(|(_, p, _)| p.0).collect();
    let (mut took, mut ended) = (0, Vec::new());
    while ended.is_empty() {
        town.populate();
        took += 1;
        assert!(took < 10 * MINUTE);
        let (p, _) = front(&town, 0);
        let near = centres
            .iter()
            .position(|c| (c.x - p.0).hypot(c.z - p.1) < 10.0);
        if let Some(near) = near.filter(|n| trail.last() != Some(&(n + 1))) {
            trail.push(near + 1);
        }
        ended = told.take();
    }
    println!(
        "gave up after {} s and {} junctions",
        took / SECOND,
        trail.len() - 1
    );
    assert_eq!(ended, [(0, TripEnd::GaveUp)]);
    assert!(trail.len() - 1 <= 6);
    assert_eq!(trip(&town, 0), None);
    let store = town.world.resource::<VirtualAgentStore>().unwrap();
    let motion = store.get(AgentId(0)).unwrap().motion;
    assert!(matches!(motion, VirtualMotion::Travel { to, .. } if to == at(100.0, -150.0)));
    // It drives on and hears no more of it.
    let from = front(&town, 0).0;
    let mut far = 0.0f64;
    for _ in 0..MINUTE {
        town.populate();
        let p = front(&town, 0).0;
        far = far.max((p.0 - from.0).hypot(p.1 - from.1));
    }
    assert!(far > 80.0 && told.take().is_empty());
}

#[test]
fn it_stops_and_waits() {
    let (mut town, told) = town_of(grid(4, 100.0), (150.0, 150.0));
    lights_off(&mut town);
    add(&mut town, 0, 50.0, 1.75, 1);
    let to = at(250.0, 206.0);
    stop_at(&mut town, 0, to, 10.0);
    let is_still = |town: &Town, id| {
        let pose = town.flow().pose(&town.lanes, AgentId(id)).unwrap();
        pose.speed_mps < 0.1
    };
    // Until it stands near the place, and then until it goes.
    let come = |town: &mut Town, id| {
        for _ in 0..5 * MINUTE {
            town.populate();
            if is_still(town, id)
                && past_m(town, id, to).abs() < 15.0
                && trip(town, id).is_some_and(|t| t.junctions_left == Some(0))
            {
                return;
            }
        }
        panic!("it does not come");
    };
    come(&mut town, 0);
    let mut stood = 1u64;
    while trip(&town, 0).is_some() {
        town.populate();
        stood += 1;
        if stands(&town, 0) {
            assert!(past_m(&town, 0, to).abs() < 2.0, "{}", past_m(&town, 0, to));
        }
    }
    println!("it stood {stood} ticks");
    assert!(stood.abs_diff(10 * SECOND) <= 1);
    assert_eq!(told.take(), [(0, TripEnd::There)]);
    for _ in 0..5 * SECOND {
        town.populate();
    }
    assert!(past_m(&town, 0, to) > 5.0 || !is_still(&town, 0));

    // Sent on after 3 s it goes at once.
    stop_at(&mut town, 0, to, 3_600.0);
    come(&mut town, 0);
    for _ in 0..3 * SECOND {
        town.populate();
    }
    assert!(stands(&town, 0));
    let here = past_m(&town, 0, to);
    send(&mut town, 0, at(50.0, 6.0));
    for _ in 0..2 * SECOND {
        town.populate();
    }
    assert!(past_m(&town, 0, to) > here + 1.0);

    // Once it is far enough past the place to come round to it again.
    for _ in 0..5 * SECOND {
        town.populate();
    }
    // An hour is a minute. Another one that is to stop there does so behind it.
    stop_at(&mut town, 0, to, 3_600.0);
    come(&mut town, 0);
    told.take();
    add(&mut town, 1, 150.0, 201.75, 1);
    stop_at(&mut town, 1, to, 5.0);
    let mut stood = 1u64;
    let mut behind = None;
    while trip(&town, 0).is_some() {
        town.populate();
        stood += 1;
        if told.take().contains(&(1, TripEnd::There)) {
            behind = Some(past_m(&town, 1, to));
        }
    }
    println!("it stood {stood} ticks, and another one {behind:?} m past the place");
    assert!(stood.abs_diff(MINUTE) <= 1);
    assert!(behind.is_some_and(|m| (-15.0..-4.0).contains(&m)));
}

/// The mean time 20 cars take over a junction without lights, while one stops 6 m before it or
/// not.
fn over_a_junction(stops: bool) -> f64 {
    let (mut town, _) = town_of(cross(400.0), (0.0, 0.0));
    lights_off(&mut town);
    if stops {
        add(&mut town, 100, -200.0, 1.75, 1);
        stop_at(&mut town, 100, at(-20.0, 6.0), 3_600.0);
        while !stands(&town, 100) {
            town.populate();
        }
    }
    let mut times = Vec::new();
    for id in 0..20 {
        town.add(record(id, 1, at(-1.75, -100.0), id));
        let mut took = 0u32;
        // Those that turn off count where they leave it too.
        loop {
            town.populate();
            took += 1;
            let there = town.flow().pose(&town.lanes, AgentId(id));
            if there.is_some_and(|p| p.pos.0.z > -14.0) {
                break;
            }
            assert!(took < 1_200);
        }
        times.push(f64::from(took) / f64::from(HZ));
        for _ in 0..60 {
            town.populate();
        }
    }
    times.iter().sum::<f64>() / 20.0
}

#[test]
fn the_junction_is_free_meanwhile() {
    let (with, without) = (over_a_junction(true), over_a_junction(false));
    println!("{with:.2} s with one that stands before it, {without:.2} s without");
    assert!((with - without).abs() < 0.5);
}

#[test]
fn those_behind_it() {
    for (lanes, z) in [(TWO_WAY, 1.75), (FOUR_LANES, 5.25)] {
        let mut r = Roads::default();
        r.street(End::Open(0.0, 0.0), End::Open(700.0, 0.0), lanes);
        let (mut town, _) = town_of(r, (300.0, 0.0));
        for id in 0..8 {
            add(&mut town, id, 150.0 - 12.0 * id as f64, z, id);
        }
        stop_at(&mut town, 0, at(300.0, z), 3_600.0);
        while !stands(&town, 0) {
            town.populate();
        }
        let mut passed = 0;
        while trip(&town, 0).is_some() {
            town.populate();
            // One past the end of the road is gone.
            let is_past = |id: &u64| {
                let pose = town.flow().pose(&town.lanes, AgentId(*id));
                pose.is_none_or(|p| p.pos.0.x > 305.0)
            };
            passed = (1..8).filter(is_past).count();
        }
        for _ in 0..MINUTE {
            town.populate();
        }
        let on = (0..8).filter(|id| {
            town.flow()
                .pose(&town.lanes, AgentId(*id))
                .is_none_or(|p| p.pos.0.x > 400.0)
        });
        println!("{} lanes: {passed} of 7 went round it", lanes.len() / 2);
        assert_eq!(on.count(), 8);
        assert!(if lanes.len() == 2 {
            passed == 0
        } else {
            passed >= 4
        });
    }
}

/// One that is called as it drives by stops as soon as it can, further past the place than another
/// would stand behind it.
#[test]
fn one_called_at_speed_is_there() {
    for ahead_m in [2.0, -4.0] {
        let mut r = Roads::default();
        r.street(End::Open(0.0, 0.0), End::Open(900.0, 0.0), TWO_WAY);
        let (mut town, told) = town_of(r, (400.0, 0.0));
        add(&mut town, 0, 100.0, 1.75, 1);
        for _ in 0..15 * SECOND {
            town.populate();
        }
        let pose = town.flow().pose(&town.lanes, AgentId(0)).unwrap();
        assert!(pose.speed_mps > 11.0, "{}", pose.speed_mps);
        let to = at(pose.pos.0.x + ahead_m, 5.0);
        stop_at(&mut town, 0, to, 5.0);
        let (_, ended) = until_told(&mut town, &told, 20 * SECOND);
        let past = past_m(&town, 0, to);
        println!("{ahead_m} m ahead at {} m/s: {past} m past", pose.speed_mps);
        assert_eq!(ended, [(0, TripEnd::There)], "{ahead_m}");
        assert!(past > 15.0 && past < 45.0, "{past}");
        for _ in 0..15 * SECOND {
            town.populate();
        }
        assert!(past_m(&town, 0, to) > past + 50.0 && told.take().is_empty());
    }
}

/// Whoever called has stepped back: it stays, and says once more that it is there.
#[test]
fn sent_again_a_little_behind_it_stays() {
    let mut r = Roads::default();
    r.street(End::Open(0.0, 0.0), End::Open(700.0, 0.0), FOUR_LANES);
    let (mut town, told) = town_of(r, (300.0, 0.0));
    // In the inner lane, with the place beside the outer one.
    add(&mut town, 0, 100.0, 1.75, 1);
    stop_at(&mut town, 0, at(200.0, 8.0), 30.0);
    let (_, ended) = until_told(&mut town, &told, MINUTE);
    assert_eq!(ended, [(0, TripEnd::There)]);
    let (from, _) = front(&town, 0);
    stop_at(&mut town, 0, at(from.0 - 2.0, 8.0), 10.0);
    let (took, ended) = until_told(&mut town, &told, 5 * SECOND);
    assert_eq!(ended, [(0, TripEnd::There)], "{took}");
    assert!((front(&town, 0).0 .0 - from.0).abs() < 0.5);
}

/// A car that waits behind others for room in the next street has its place before the line, and
/// goes there although it cannot have its way behind it.
#[test]
fn a_place_in_a_queue() {
    let mut r = Roads::default();
    let j = r.junction(0.0, 0.0);
    r.street(End::Open(-300.0, 0.0), End::At(j), TWO_WAY);
    r.street(End::At(j), End::Open(300.0, 0.0), TWO_WAY);
    let (mut town, told) = town_of(r, (0.0, 0.0));
    lights_off(&mut town);
    let person = RoadUser::person(at(24.0, 1.75), Vec3::ZERO);
    town.world.insert_resource(RoadUsers(vec![person]));
    add(&mut town, 100, 20.0, 1.75, 1);
    add(&mut town, 101, -17.0, 1.75, 1);
    add(&mut town, 0, -90.0, 1.75, 1);
    let to = at(-18.0, 6.0);
    send(&mut town, 0, to);
    for _ in 0..30 * SECOND {
        town.populate();
    }
    assert_eq!(town.flow().stats().held_by_room, 2);
    let past = past_m(&town, 0, to);
    assert!(past < -0.5 && past > -8.0, "{past}");
    assert!(told.take().is_empty());
    town.world.insert_resource(RoadUsers(vec![]));
    let (_, ended) = until_told(&mut town, &told, 20 * SECOND);
    assert_eq!(ended, [(0, TripEnd::There)]);
    assert!(past_m(&town, 0, to).abs() < 1.0);
}

fn motion(town: &Town, id: u64) -> VirtualMotion {
    let store = town.world.resource::<VirtualAgentStore>().unwrap();
    store.get(AgentId(id)).unwrap().motion
}

fn is_going_to(town: &Town, id: u64, place: WorldPos) -> bool {
    matches!(motion(town, id), VirtualMotion::Travel { to, .. } if to == place)
}

#[test]
fn the_record_of_a_trip() {
    let (mut town, told) = town_of(grid(4, 100.0), (150.0, 150.0));
    lights_off(&mut town);
    let far_off = || everywhere(9_000.0, 9_000.0);
    // Under way as a record, it comes alive on its trip.
    town.sources(far_off());
    let to = at(270.0, 6.0);
    town.add(record(0, 1, at(20.0, 1.75), 5));
    town.populate();
    send_member(&mut town.world, AgentId(0), errand(to, 30.0), false).unwrap();
    for _ in 0..5 * SECOND {
        town.populate();
    }
    assert!(town.entity(0).is_none() && is_going_to(&town, 0, to));
    town.sources(everywhere(150.0, 150.0));
    for _ in 0..5 * SECOND {
        town.populate();
    }
    assert!(town.entity(0).is_some());
    assert_eq!(trip(&town, 0).unwrap().to, to);
    // Half way it is a record again, with the same trip.
    town.sources(far_off());
    for _ in 0..5 * SECOND {
        town.populate();
    }
    assert!(town.entity(0).is_none() && is_going_to(&town, 0, to));
    assert!(told.take().is_empty());
    // And alive, to the end of it. Then it dwells for what the errand said.
    town.sources(everywhere(150.0, 150.0));
    let (_, ended) = until_told(&mut town, &told, 3 * MINUTE);
    assert_eq!(ended, [(0, TripEnd::There)]);
    let until = VirtualMotion::Dwell {
        until_tick: town.tick + 30 * SECOND,
    };
    assert_eq!(motion(&town, 0), until);
    assert_eq!(trip(&town, 0), None);
    let store = town.world.resource::<VirtualAgentStore>().unwrap();
    let agent = store.get(AgentId(0)).unwrap();
    assert_eq!(agent.activity, ActivityRef(2));
    assert!(agent.pos.distance(to) < 10.0);

    // Sent to stop while it is a record, it stops.
    town.sources(far_off());
    let to = at(206.0, 150.0);
    town.add(record(1, 1, at(20.0, 101.75), 5));
    town.populate();
    stop_at(&mut town, 1, to, 20.0);
    town.sources(everywhere(150.0, 150.0));
    let (_, ended) = until_told(&mut town, &told, 3 * MINUTE);
    assert_eq!(ended, [(1, TripEnd::There)]);
    assert!(stands(&town, 1) && past_m(&town, 1, to).abs() < 2.0);
}

#[test]
fn who_is_told() {
    // Sent on from the hook: once for each trip, one after the other.
    let again = Again {
        side: 4,
        ..Again::default()
    };
    let mut town = Town::new(grid(4, 100.0).graph(), anywhere(), again.clone());
    town.sources(everywhere(150.0, 150.0));
    lights_off(&mut town);
    add(&mut town, 0, 50.0, 1.75, 1);
    let mut to = again.next(0, 0);
    send(&mut town, 0, to);
    let mut ended = 0;
    for _ in 0..10 * MINUTE {
        town.populate();
        let sums = again.sums();
        assert!(sums[1] == 0 && sums[0] <= ended + 1);
        if sums[0] > ended {
            ended += 1;
            assert!(is_going_to(&town, 0, again.next(0, ended)));
            assert!(past_m(&town, 0, to).abs() < 1.0);
            to = again.next(0, ended);
        }
    }
    assert!(ended >= 8, "{ended}");

    // Not of one that crashed, was taken or is a record again.
    for end in 0..4 {
        let (mut town, told) = town_of(grid(4, 100.0), (50.0, 50.0));
        town::ground(&mut town.world, 1_000.0);
        lights_off(&mut town);
        add(&mut town, 0, 50.0, 1.75, 1);
        send(&mut town, 0, at(250.0, 6.0));
        for _ in 0..2 * SECOND {
            town.tick();
        }
        assert!(trip(&town, 0).is_some());
        let car = town.entity(0).unwrap();
        match end {
            0 => {}
            1 => {
                let desc = examples::hatchback().unwrap();
                let mut parts = desc.damage.components.iter();
                let engine = parts.position(|c| c.name == "engine").unwrap();
                let engine = DamageComponentId(engine as u8);
                damage_vehicle(&mut town.world, car, engine, 1.0e4, None).unwrap();
            }
            2 => town.world.get_mut::<Vehicle>(car).unwrap().fidelity = Fidelity::Full,
            _ => town.sources(everywhere(9_000.0, 9_000.0)),
        }
        for _ in 0..MINUTE {
            town.tick();
        }
        let is_told = told.take() == [(0, TripEnd::There)];
        assert_eq!(is_told, end == 0, "{end}");
        assert_eq!(town.flow().ids().count(), usize::from(end == 0), "{end}");
    }
}

/// Sends a member on from the hook, on another errand.
#[derive(Clone, Default)]
struct Onward(Arc<Mutex<Vec<TripEnd>>>);

const ONWARD: ActivityRef = ActivityRef(7);

impl MemberHooks for Onward {
    fn arrived(&self, world: &mut World, _: Entity, member: &PopulationMember, end: TripEnd) {
        self.0.lock().unwrap().push(end);
        let errand = Errand {
            activity: ONWARD,
            ..errand(at(20.0, 306.0), 5.0)
        };
        send_member(world, member.id, errand, false).unwrap();
    }
}

#[test]
fn what_the_hook_sends_is_in_the_record() {
    for end in [TripEnd::There, TripEnd::GaveUp] {
        let mut r = grid(4, 100.0);
        // A street that only leads into the town.
        r.street(End::Open(100.0, -200.0), End::At(1), ONE_WAY);
        let hook = Onward::default();
        let mut town = Town::new(r.graph(), anywhere(), hook.clone());
        town.sources(everywhere(150.0, 150.0));
        lights_off(&mut town);
        add(&mut town, 0, 50.0, 1.75, 3);
        let to = if end == TripEnd::There {
            at(250.0, 6.0)
        } else {
            at(100.0, -150.0)
        };
        send(&mut town, 0, to);
        let mut ticks = 0;
        while hook.0.lock().unwrap().is_empty() {
            town.populate();
            ticks += 1;
            assert!(ticks < 10 * MINUTE);
        }
        assert_eq!(*hook.0.lock().unwrap(), [end]);
        let car = town.entity(0).unwrap();
        let place = town.world.get::<MemberPose>(car).unwrap().pos;
        let VirtualMotion::Travel { from, to, .. } = motion(&town, 0) else {
            panic!("{end:?}: it is not sent");
        };
        assert_eq!(to, at(20.0, 306.0));
        assert!(from.distance(place) < 1.0, "{end:?}: {from:?}, {place:?}");
        // It is a record again.
        town.sources(everywhere(9_000.0, 9_000.0));
        for _ in 0..5 * SECOND {
            town.populate();
        }
        assert!(town.entity(0).is_none());
        let store = town.world.resource::<VirtualAgentStore>().unwrap();
        assert_eq!(store.get(AgentId(0)).unwrap().activity, ONWARD, "{end:?}");
    }
}

#[test]
fn a_made_car_is_sent() {
    let told = Told::default();
    let lanes = long_grid(9, 9, 100.0).graph();
    let mut town = Town::new(lanes, TierRules::default(), told.clone());
    town.dense(profile("all", 5.0, MIX), vec![], 7);
    town.sources(everywhere(400.0, 400.0));
    for _ in 0..20 * SECOND {
        town.populate();
    }
    let made: Vec<AgentId> = town.live().iter().map(|l| l.0).collect();
    assert!(made.len() > 60 && made.iter().all(|id| id.0 >= MADE_IDS));
    // Those that are not so far off that they go for that.
    let is_near = |id: &u64| {
        let (x, z) = front(&town, *id).0;
        (x - 400.0).hypot(z - 400.0) < 250.0
    };
    let sent: Vec<u64> = made
        .iter()
        .map(|id| id.0)
        .filter(is_near)
        .step_by(4)
        .collect();
    assert!(sent.len() >= 5);
    for id in &sent {
        send(&mut town, *id, at(406.0, 350.0));
    }
    let tiers = town.world.resource_mut::<PopulationTiers>().unwrap();
    tiers.density_scale = 0.05;
    // Whoever is on a trip stays, while the others go.
    let mut there = 0;
    for _ in 0..4 * MINUTE {
        town.populate();
        there += told.take().len();
        let gone = sent.iter().filter(|id| town.entity(**id).is_none());
        assert!(gone.count() <= there);
    }
    let left = town.live().len();
    println!(
        "{} sent, {there} there, {left} of {} left",
        sent.len(),
        made.len()
    );
    assert_eq!(there, sent.len());
    assert!(left < 10);
    let gone = sent.iter().filter(|id| town.entity(**id).is_none());
    assert!(gone.count() * 2 > sent.len());
}

#[test]
fn the_same_with_workers() {
    // The hash of every tick.
    let run = |workers: usize, backwards: bool| -> Vec<u64> {
        let again = Again {
            side: 4,
            ..Again::default()
        };
        let lanes = grid(4, 100.0).graph();
        let mut town = Town::with_workers(lanes, anywhere(), again.clone(), workers);
        town.sources(everywhere(150.0, 150.0));
        let lanes: Vec<_> = town.lanes.lanes().map(|(_, l)| l.clone()).collect();
        let places = [16.0, 28.0, 40.0, 52.0].map(|s_m| lanes.iter().map(move |l| (l, s_m)));
        let places = places
            .into_iter()
            .flatten()
            .filter(|(l, s_m)| *s_m < l.length_m());
        let mut cars: Vec<_> = (0..150).zip(places).collect();
        assert_eq!(cars.len(), 150);
        if backwards {
            cars.reverse();
        }
        for (id, (lane, s_m)) in &cars {
            town.add(record(*id, 1, lane.point_at(*s_m), 3));
        }
        for (id, _) in &cars {
            send(&mut town, *id, again.next(*id, 0));
        }
        let hashes = (0..10 * MINUTE).map(|_| {
            town.populate();
            town.flow().state_hash()
        });
        let hashes = hashes.collect();
        assert!(again.sums()[0] > 200, "{:?}", again.sums());
        hashes
    };
    let first = run(0, false);
    side_by_side(&[(3, false), (0, true)], |(workers, backwards)| {
        let other = run(workers, backwards);
        let differs = first.iter().zip(&other).position(|(a, b)| a != b);
        assert_eq!(differs, None, "{workers} {backwards}");
    });
}

/// Three rows of streets along x with one car on the first, and its chunks to take out and put
/// back.
fn long_streets() -> (Town, Told, Vec<LaneChunk>) {
    let (mut town, told) = town_of(long_grid(8, 3, 100.0), (350.0, 100.0));
    lights_off(&mut town);
    add(&mut town, 0, 20.0, 1.75, 1);
    (town, told, long_grid(8, 3, 100.0).chunks())
}

#[test]
fn a_street_ahead_goes_and_comes() {
    let to = at(650.0, 6.0);
    // Out while the car is two streets before it, and in again: the way holds.
    let (mut town, told, chunks) = long_streets();
    send(&mut town, 0, to);
    for _ in 0..SECOND {
        town.populate();
    }
    assert_eq!(trip(&town, 0).unwrap().junctions_left, Some(6));
    let away = chunk_at(400.0, 0.0);
    assert!(town.lanes.remove_chunk(away));
    let mut ended = Vec::new();
    for tick in 0..3 * MINUTE {
        town.populate();
        if tick == 5 * SECOND {
            assert!(front(&town, 0).0 .0 < 200.0);
            let chunk = chunks.iter().find(|c| c.key == away).unwrap();
            town.lanes.insert_chunk(chunk.clone()).unwrap();
        }
        ended.extend(told.take());
        assert!(!ended.is_empty() || trip(&town, 0).unwrap().junctions_left.is_some());
        assert!(!ended.is_empty() || (front(&town, 0).0 .1 - 1.75).abs() < 0.01);
    }
    assert_eq!(ended, [(0, TripEnd::There)]);

    // Out for good: another way.
    let (mut town, told, _) = long_streets();
    send(&mut town, 0, to);
    for _ in 0..SECOND {
        town.populate();
    }
    assert!(town.lanes.remove_chunk(away));
    let (took, ended) = until_told(&mut town, &told, 5 * MINUTE);
    println!("round the hole in {} s", took / SECOND);
    assert_eq!(ended, [(0, TripEnd::There)]);

    // The place is not loaded: to the edge, and on when it is.
    let (mut town, told, chunks) = long_streets();
    let is_far = |c: &LaneChunk| c.origin.0.x > 320.0;
    let far: Vec<_> = chunks.into_iter().filter(is_far).collect();
    assert!(far.len() > 4);
    for chunk in &far {
        assert!(town.lanes.remove_chunk(chunk.key));
    }
    send(&mut town, 0, to);
    let mut took = 0;
    while front(&town, 0).0 .0 < 240.0 {
        town.populate();
        took += 1;
        assert!(took < MINUTE);
    }
    assert!(told.take().is_empty());
    for chunk in far {
        town.lanes.insert_chunk(chunk).unwrap();
    }
    let (_, ended) = until_told(&mut town, &told, 5 * MINUTE);
    assert_eq!(ended, [(0, TripEnd::There)]);
}
