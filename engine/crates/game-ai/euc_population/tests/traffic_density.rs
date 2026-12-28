//! Traffic made to the density of the districts (POP-11): the streets round the player hold the
//! cars a district wants, they come and go out of view, and the game's own members stay.

#[path = "support/roads.rs"]
mod roads;
#[path = "support/town.rs"]
mod town;

use std::collections::{BTreeMap, BTreeSet};

use euc_ecs::Entity;
use euc_math::{Vec3, WorldPos};
use euc_nav::LaneKind;
use euc_population::{
    AgentId, ArchetypeId, ArchetypeRole, CapacityMap, DistrictMap, NoHooks, PopTier,
    PopulationMember, PopulationTables, PopulationTiers, TierRules, TierSource, TrafficDensity,
    TrafficDensityStats, TrafficVehicles, ViewCone, VirtualAgentStore, WeightedArchetype, MADE_IDS,
};
use euc_weather::WorldClock;
use town::*;

/// Streets of 2.4 km by 1 km with 5 cars a km in the middle 500 m and 2 beside them.
fn long_town(workers: usize, seed: u64) -> Town {
    let lanes = roads::long_grid(25, 11, 100.0).graph();
    let mut town = Town::with_workers(lanes, TierRules::default(), NoHooks, workers);
    let band = (profile("band", 5.0, MIX), [-50.0, 250.0, 2_450.0, 750.0]);
    town.dense(profile("beside", 2.0, MIX), vec![band], seed);
    town
}

fn far(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

const FOV: f32 = 1.4;

/// What a drive along the band found.
#[derive(Debug, Default)]
struct Drive {
    worst_error: f32,
    ahead: f64,
    worst_ahead: f64,
    short_in_view: u32,
    made: u32,
    unmade: u32,
    seen_to_change: Vec<String>,
}

/// `mps` along the band for 2.2 km after 20 s in which the streets fill. The source says it goes
/// at `says_mps`.
fn drive(mps: f64, says_mps: f64) -> Drive {
    let mut town = long_town(0, 11);
    let mut found = Drive {
        worst_ahead: f64::INFINITY,
        ..Drive::default()
    };
    let (mut cars, mut wanted) = (0.0, 0.0);
    let mut was: BTreeMap<AgentId, Slab> = BTreeMap::new();
    let fills = u64::from(20 * HZ);
    let ticks = fills + (2_200.0 / mps * f64::from(HZ)) as u64;
    for tick in 0..ticks {
        let drives = tick >= fills;
        let x = 100.0 + mps * tick.saturating_sub(fills) as f64 / f64::from(HZ);
        let eye = at(x, 500.0);
        town.sources(vec![TierSource {
            pos: eye,
            view: drives.then(|| ViewCone::from_fov(Vec3::X, FOV, 400.0)),
            velocity_mps: Vec3::X * if drives { says_mps as f32 } else { 0.0 },
        }]);
        let stats = town.tick();
        found.made += stats.made;
        found.unmade += stats.unmade;

        let now: BTreeMap<AgentId, Slab> = town
            .live()
            .into_iter()
            .map(|(id, entity)| (id, town.slab(entity)))
            .collect();
        if drives {
            // A camera's own field, without the margin.
            let narrow = ViewCone {
                forward: Vec3::X,
                half_angle_rad: FOV / 2.0,
                range_m: 395.0,
            };
            let hidden = |slab: &Slab| {
                [slab.half.1, -slab.half.1].iter().all(|m| {
                    let (x, z) = slab.along(*m);
                    let least = if says_mps >= 15.0 && x > eye.0.x {
                        80.0
                    } else {
                        25.0
                    };
                    !narrow.sees(eye, at(x, z)) && far((x, z), (eye.0.x, 500.0)) > least - 1.0
                })
            };
            for (what, some, others) in [("comes", &now, &was), ("goes", &was, &now)] {
                for (id, slab) in some.iter().filter(|(id, _)| !others.contains_key(id)) {
                    if !hidden(slab) {
                        found
                            .seen_to_change
                            .push(format!("{id:?} {what} at {tick}: {slab:?}, eye {x}"));
                    }
                }
            }
        }
        was = now;

        let density = town.density();
        let stats = density.stats();
        found.short_in_view = found.short_in_view.max(stats.short_in_view);
        let Some(error) = stats.density_error else {
            continue;
        };
        found.worst_error = found.worst_error.max(error);
        if tick % 30 == 0 {
            let (there, wants) = ahead(&town, eye);
            cars += there;
            wanted += wants;
            found.worst_ahead = found.worst_ahead.min(there / wants);
        }
    }
    found.ahead = cars / wanted;
    found
}

/// Cars in the view along x within 300 m, and those the field wants there.
fn ahead(town: &Town, eye: WorldPos) -> (f64, f64) {
    let cone = ViewCone::from_fov(Vec3::X, FOV, 300.0);
    let flow = town.flow();
    let fronts = flow
        .ids()
        .filter_map(|id| flow.pose(&town.lanes, id))
        .filter(|pose| cone.sees(eye, pose.pos));
    let grid = euc_world::GridDesc::default();
    let field = town.density().field().targets().iter();
    let wanted = field
        .filter(|t| cone.sees(eye, t.tile.center(&grid)))
        .map(|t| f64::from(t.vehicles));
    (fronts.count() as f64, wanted.sum())
}

/// The gate of the density row at P5.
#[test]
fn the_density_holds_on_a_drive() {
    for mps in [14.0, 33.0] {
        let found = drive(mps, mps);
        println!("{mps} m/s: {found:?}");
        assert!(found.worst_error <= 0.15, "{mps} m/s: {found:?}");
        assert!(found.ahead >= 0.5, "{mps} m/s: {found:?}");
        assert!(found.seen_to_change.is_empty(), "{found:?}");
        assert!(found.made > 200 && found.unmade > 100, "{found:?}");
    }
}

#[test]
fn a_source_that_hides_its_speed_drives_into_an_empty_road() {
    for mps in [14.0, 33.0] {
        let found = drive(mps, 0.0);
        println!("{mps} m/s: {found:?}");
        // The count alone does not show it.
        assert!(found.worst_error <= 0.15, "{mps} m/s: {found:?}");
        assert!(found.ahead < 0.2 && found.short_in_view > 0, "{found:?}");
    }
}

/// `short_in_view` is about the view: a full town whose source sees nothing is short nowhere.
#[test]
fn short_in_view_is_about_the_view() {
    let most = |view: Option<ViewCone>, mps: f64| {
        let mut town = long_town(0, 11);
        let mut most = 0;
        for tick in 0..80 * HZ {
            let drives = tick >= 20 * HZ;
            let x = 300.0 + mps * f64::from(tick.saturating_sub(20 * HZ)) / f64::from(HZ);
            town.sources(vec![TierSource {
                pos: at(x, 500.0),
                view: view.filter(|_| drives),
                velocity_mps: Vec3::ZERO,
            }]);
            town.tick();
            if drives {
                most = most.max(town.density().stats().short_in_view);
            }
        }
        most
    };
    let unseen = most(None, 0.0);
    let seen = most(Some(ViewCone::from_fov(Vec3::X, FOV, 500.0)), 14.0);
    println!("without a view {unseen}, with one {seen}");
    assert!(unseen <= 3, "{unseen}");
    assert!(seen >= 5, "{seen}");
}

/// A source that stands at (x, z) and looks along x.
fn standing(x: f64, z: f64) -> Vec<TierSource> {
    vec![TierSource {
        pos: at(x, z),
        view: Some(ViewCone::from_fov(Vec3::X, FOV, 350.0)),
        velocity_mps: Vec3::ZERO,
    }]
}

fn set_scale(town: &mut Town, scale: f32) {
    let tiers = town.world.resource_mut::<PopulationTiers>().unwrap();
    tiers.density_scale = scale;
}

/// The members that were made, by id, with whether their record is there.
fn made(town: &Town) -> BTreeMap<AgentId, Entity> {
    let live = town.live().into_iter();
    live.filter(|(id, _)| id.0 >= MADE_IDS).collect()
}

fn made_records(town: &Town) -> BTreeSet<AgentId> {
    let store = town.world.resource::<VirtualAgentStore>().unwrap();
    store.ids().filter(|id| id.0 >= MADE_IDS).collect()
}

#[test]
fn a_dense_district_stays_dense() {
    let lanes = roads::long_grid(9, 9, 100.0).graph();
    let mut town = Town::new(lanes, TierRules::default(), NoHooks);
    let east = (profile("east", 8.0, MIX), [400.0, -50.0, 850.0, 850.0]);
    town.dense(profile("west", 2.0, MIX), vec![east], 3);
    town.sources(everywhere(400.0, 400.0));
    for _ in 0..10 * HZ {
        town.tick();
    }
    town.sources(standing(400.0, 400.0));
    let grid = euc_world::GridDesc::default();
    let (mut worst, mut cars, mut wanted) = (0.0f32, 0.0, 0.0);
    for tick in 0..5 * 60 * HZ {
        town.tick();
        if tick >= 2 * 60 * HZ && tick % 30 == 0 {
            worst = worst.max(town.density().stats().density_error.unwrap());
            // And counted here, on the dense side of the line.
            let in_field = |x: f64, z: f64| far((x, z), (400.0, 400.0)) < 400.0;
            let slabs = town.live().into_iter().map(|(_, e)| town.slab(e).nose());
            cars += slabs
                .filter(|(x, z)| *x > 400.0 && in_field(*x, *z))
                .count() as f32;
            let field = town.density().field().targets().iter();
            let east = field.filter(|t| t.tile.center(&grid).0.x > 400.0);
            wanted += east.map(|t| t.vehicles).sum::<f32>();
        }
    }
    let share = cars / wanted;
    println!("worst {worst}, {share} of the cars wanted in the east");
    assert!(worst <= 0.15, "{worst}");
    assert!((share - 1.0).abs() <= 0.15, "{share}");
}

#[test]
fn the_games_members_stay() {
    let mut town = Town::new(roads::grid(5, 100.0).graph(), anywhere(), NoHooks);
    town.dense(profile("all", 30.0, MIX), vec![], 5);
    let density = town.world.resource_mut::<TrafficDensity>().unwrap();
    density.max_cars = 50;
    town.fill(40, 20.0, 5);
    town.sources(everywhere(200.0, 200.0));
    for _ in 0..30 * HZ {
        town.tick();
    }
    let (all, new) = (town.live().len(), made(&town).len());
    println!("{all} cars, {new} of them made");
    assert_eq!(all - new, 40);
    assert!((9..=15).contains(&new), "{new}");

    set_scale(&mut town, 0.0);
    let mut unmade = 0;
    for _ in 0..2 * 60 * HZ {
        unmade += town.tick().unmade as usize;
    }
    assert_eq!(unmade, new);
    assert!(made(&town).is_empty() && made_records(&town).is_empty());
    let store = town.world.resource::<VirtualAgentStore>().unwrap();
    let ids: Vec<u64> = store.ids().map(|id| id.0).collect();
    assert_eq!(ids, (0..40).collect::<Vec<u64>>());
    let before: Vec<Slab> = (0..40)
        .map(|id| town.slab(town.entity(id).unwrap()))
        .collect();
    for _ in 0..20 * HZ {
        town.tick();
    }
    let drove = (0..40).filter(|id| {
        let slab = town.slab(town.entity(*id).unwrap());
        far(slab.middle, before[*id as usize].middle) > 10.0
    });
    assert!(drove.count() > 25);
}

#[test]
fn a_made_record_goes_with_its_car() {
    let mut town = Town::new(roads::grid(5, 100.0).graph(), TierRules::default(), NoHooks);
    town.dense(profile("all", 5.0, MIX), vec![], 6);
    town.sources(everywhere(200.0, 200.0));
    let check = |town: &Town| {
        let live: BTreeSet<AgentId> = made(town).into_keys().collect();
        assert_eq!(live, made_records(town));
        live
    };
    for _ in 0..20 * HZ {
        town.tick();
        check(&town);
    }
    let live = check(&town);
    assert!(live.len() > 20, "{}", live.len());
    let kept = *live.iter().nth(3).unwrap();
    let store = town.world.resource_mut::<VirtualAgentStore>().unwrap();
    store.mark_notable(kept);
    let seed = store.get(kept).unwrap().seed;

    town.sources(everywhere(5_000.0, 200.0));
    let unmade: u32 = (0..10 * HZ).map(|_| town.tick().unmade).sum();
    assert_eq!(unmade as usize, live.len() - 1);
    assert!(town.live().is_empty());
    assert_eq!(made_records(&town), BTreeSet::from([kept]));

    town.sources(everywhere(200.0, 200.0));
    for _ in 0..20 * HZ {
        town.tick();
    }
    let entity = *made(&town).get(&kept).expect("it comes back");
    let member = town.world.get::<PopulationMember>(entity).unwrap();
    assert!(member.notable && member.appearance_seed == seed);
    let again: BTreeSet<AgentId> = made_records(&town);
    assert_eq!(again.intersection(&live).count(), 1, "the others are new");
}

#[test]
fn less_density_empties_out_of_view() {
    // The cars there are a minute on, those that went, and those of them that were seen to.
    let minute = |scale: f32| {
        let lanes = roads::long_grid(9, 9, 100.0).graph();
        let mut town = Town::new(lanes, TierRules::default(), NoHooks);
        town.dense(profile("all", 5.0, MIX), vec![], 7);
        town.sources(everywhere(400.0, 400.0));
        for _ in 0..20 * HZ {
            town.tick();
        }
        town.sources(standing(400.0, 400.0));
        set_scale(&mut town, scale);
        let (eye, mut went, mut seen) = (at(400.0, 400.0), 0, 0);
        let narrow = ViewCone {
            forward: Vec3::X,
            half_angle_rad: FOV / 2.0,
            range_m: 345.0,
        };
        for _ in 0..60 * HZ {
            let was: Vec<(AgentId, Slab)> = town
                .live()
                .into_iter()
                .map(|(id, entity)| (id, town.slab(entity)))
                .collect();
            town.tick();
            for (id, slab) in was {
                if town.entity(id.0).is_none() {
                    went += 1;
                    let ends = [slab.along(slab.half.1), slab.along(-slab.half.1)];
                    seen += usize::from(ends.iter().any(|p| narrow.sees(eye, at(p.0, p.1))));
                }
            }
        }
        (town.density().stats(), went, seen)
    };
    let (stats, went, seen) = minute(0.3);
    println!("{stats:?}, {went} went");
    assert!(stats.target > 25.0 && stats.target < 40.0, "{stats:?}");
    assert!(
        (stats.live as f32) <= (1.1 * stats.target).ceil(),
        "{stats:?}"
    );
    assert!((stats.live as f32) >= 0.85 * stats.target, "{stats:?}");
    assert!(went > 60);
    assert_eq!(seen, 0);
    let (stats, few, _) = minute(1.0);
    println!("{stats:?}, {few} went");
    assert!(few * 2 < went, "{few} of {went}");
}

#[test]
fn hour_and_mix() {
    let mut town = Town::new(roads::long_grid(9, 5, 100.0).graph(), anywhere(), NoHooks);
    let mut west = profile("west", 20.0, &[(1, 3.0), (2, 1.0)]);
    west.vehicles.hourly.samples[13..].fill(0.2);
    let mut east = profile("east", 20.0, &[(1, 1.0), (2, 3.0), (77, 1.0)]);
    east.vehicles.hourly = west.vehicles.hourly.clone();
    town.dense(west, vec![(east, [416.0, -200.0, 1_000.0, 600.0])], 8);
    town.sources(everywhere(400.0, 200.0));
    // Cars of each archetype, by where they came.
    let mut mix = [[0u32; 2]; 2];
    let mut known = BTreeSet::new();
    let mut run = |town: &mut Town, hour: f32, seconds: u32| {
        town.world.insert_resource(WorldClock::at(0, 1, hour));
        for _ in 0..seconds * HZ {
            town.tick();
            for (id, entity) in made(town) {
                if known.insert(id) {
                    let member = town.world.get::<PopulationMember>(entity).unwrap();
                    let x = town.slab(entity).middle.0;
                    if (x - 416.0).abs() > 40.0 {
                        mix[usize::from(x > 416.0)][member.archetype.0 as usize - 1] += 1;
                    }
                }
            }
        }
        town.density().stats()
    };
    let near = |stats: TrafficDensityStats| (stats.live as f32 / stats.target - 1.0).abs() < 0.15;
    for round in 0..4 {
        let noon = run(&mut town, 12.0, 15);
        assert!(noon.target > 100.0 && near(noon), "{round}: {noon:?}");
        let night = run(&mut town, 20.0, 15);
        let share = night.target / noon.target;
        assert!(
            (0.19..0.35).contains(&share) && near(night),
            "{round}: {night:?}"
        );
    }
    println!("{mix:?}");
    let share = |[a, b]: [u32; 2]| f64::from(a) / f64::from(a + b);
    assert!(mix.iter().flatten().sum::<u32>() > 200, "{mix:?}");
    assert!((0.65..=0.85).contains(&share(mix[0])), "{mix:?}");
    assert!((0.15..=0.35).contains(&share(mix[1])), "{mix:?}");
}

#[test]
fn streets_are_never_packed() {
    let after = |max_cars: u32| {
        let mut town = Town::new(roads::grid(4, 100.0).graph(), anywhere(), NoHooks);
        town.dense(profile("all", 1_000.0, MIX), vec![], 9);
        let density = town.world.resource_mut::<TrafficDensity>().unwrap();
        density.max_cars = max_cars;
        town.sources(everywhere(150.0, 150.0));
        for _ in 0..5 * 60 * HZ {
            town.tick();
        }
        let km = town
            .lanes
            .lanes()
            .filter(|(_, l)| l.kind() == LaneKind::Car)
            .map(|(_, l)| l.length_m() / 1_000.0)
            .sum::<f32>();
        let speeds = town.flow().ids().map(|id| {
            let pose = town.flow().pose(&town.lanes, id);
            pose.map_or(0.0, |p| p.speed_mps)
        });
        let moves = speeds.filter(|v| *v > 0.1).count();
        (town.live().len(), moves, km)
    };
    let (cars, moves, km) = after(1_000);
    println!("{cars} cars on {km} km, {moves} move");
    assert!(cars as f32 <= 44.0 * km && cars as f32 > 20.0 * km);
    assert!(moves * 5 >= cars, "{moves} of {cars}");
    let (cars, ..) = after(30);
    assert!((27..=33).contains(&cars), "{cars}");
}

#[test]
fn the_same_seed_the_same_cars() {
    let run = |workers: usize, seed: u64| {
        let mut town = long_town(workers, seed);
        let mut ids = Vec::new();
        for tick in 0..2 * 60 * HZ {
            let drives = tick >= 10 * HZ;
            let x = 100.0 + 14.0 * f64::from(tick.saturating_sub(10 * HZ)) / f64::from(HZ);
            town.sources(vec![TierSource {
                pos: at(x, 500.0),
                view: drives.then(|| ViewCone::from_fov(Vec3::X, FOV, 400.0)),
                velocity_mps: Vec3::X * if drives { 14.0 } else { 0.0 },
            }]);
            town.tick();
            if tick % 600 == 0 {
                ids.push(town.live().len());
            }
        }
        let store = town.world.resource::<VirtualAgentStore>().unwrap();
        let live: Vec<AgentId> = town.live().into_iter().map(|(id, _)| id).collect();
        (store.state_hash(), town.flow().state_hash(), ids, live)
    };
    let one = run(0, 11);
    assert!(one.3.len() > 50);
    assert_eq!(one, run(3, 11));
    assert_ne!(one.1, run(0, 12).1);
}

#[test]
fn an_id_that_is_taken() {
    let mut town = Town::new(roads::grid(4, 100.0).graph(), anywhere(), NoHooks);
    town.dense(profile("all", 10.0, MIX), vec![], 10);
    // Records in the middle of a block: they are not near a lane, so they wait.
    for id in [MADE_IDS, MADE_IDS + 1] {
        town.add(record(id, 2, at(50.0, 50.0), 1));
    }
    town.sources(everywhere(150.0, 150.0));
    for _ in 0..10 * HZ {
        town.tick();
    }
    let store = town.world.resource::<VirtualAgentStore>().unwrap();
    for id in [MADE_IDS, MADE_IDS + 1] {
        assert_eq!(store.get(AgentId(id)).unwrap().tier, PopTier::Virtual);
    }
    let live = made(&town);
    assert!(live.len() > 20 && live.keys().all(|id| id.0 >= MADE_IDS + 2));
}

#[test]
fn nobody_is_made_unasked() {
    let cars = |change: &dyn Fn(&mut Town)| {
        let mut town = Town::new(roads::grid(3, 100.0).graph(), anywhere(), NoHooks);
        town.dense(profile("all", 10.0, MIX), vec![], 12);
        town.sources(everywhere(100.0, 100.0));
        change(&mut town);
        (0..5 * HZ).map(|_| town.tick().made).sum::<u32>()
    };
    assert!(cars(&|_| ()) > 10);
    assert_eq!(
        cars(&|t| drop(t.world.remove_resource::<TrafficDensity>())),
        0
    );
    assert_eq!(
        cars(&|t| drop(t.world.remove_resource::<TrafficVehicles>())),
        0
    );
    assert_eq!(
        cars(&|t| drop(t.world.remove_resource::<PopulationTables>())),
        0
    );
    assert_eq!(cars(&|t| drop(t.world.remove_resource::<DistrictMap>())), 0);
    assert_eq!(cars(&|t| drop(t.world.remove_resource::<CapacityMap>())), 0);
    let people = |t: &mut Town| {
        let mut walkers = profile("all", 0.0, MIX);
        walkers.pedestrians.base = 50.0;
        walkers.archetypes.push(WeightedArchetype {
            archetype: ArchetypeId(1),
            role: ArchetypeRole::Pedestrian,
            weight: 1.0,
        });
        t.dense(walkers, vec![], 12);
    };
    assert_eq!(cars(&people), 0);
}
