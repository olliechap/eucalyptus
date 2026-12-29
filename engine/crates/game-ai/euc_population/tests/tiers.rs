//! Tiers on a world (POP-04): virtual agents come alive out of view near a source and go back
//! when it leaves, keeping their identity, place, activity and trip; a 20 % band and a 2 s
//! dwell stop flips; agents in view are never despawned; caps take the nearest spawns and the
//! farthest despawns. The gate is `promote_then_demote_keeps_id_position_and_activity`.

use std::sync::{Arc, Mutex};

use euc_ecs::{Component, Entity, World, WorldDesc};
use euc_kernel::{App, AppDesc, AppMode};
use euc_math::{DVec3, Rng, Vec3, WorldPos};
use euc_population::{
    agent_seed, install_population, population_tick, ActivityRef, AgentId, AgentKind, ArchetypeId,
    Errand, LiveMembers, MemberHooks, MemberPose, NoRouter, PopTier, PopulationConfig,
    PopulationDriver, PopulationMember, PopulationPlugin, PopulationSources, PopulationStats,
    TierRules, TierSource, ViewCone, VirtualAgent, VirtualAgentStore, VirtualMotion,
    VirtualPlanner,
};
use euc_world::GridDesc;

const SEED: u64 = 77;

fn at(x: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, 0.0, z))
}

/// Stays where it is for a long time.
struct Stay;

impl VirtualPlanner for Stay {
    fn next_errand(&self, agent: &VirtualAgent, _: &mut Rng) -> Errand {
        Errand {
            activity: agent.activity,
            destination: agent.pos,
            dwell_s: 100_000.0,
        }
    }
}

/// The game's body for a member: which tier it was built or last changed for.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Body(PopTier);

impl Component for Body {}

struct Bodies;

impl MemberHooks for Bodies {
    fn spawned(&self, world: &mut World, entity: Entity, member: &PopulationMember, _: WorldPos) {
        let _ = world.insert(entity, Body(member.tier));
    }

    fn tier_changed(&self, world: &mut World, entity: Entity, member: &PopulationMember) {
        let _ = world.insert(entity, Body(member.tier));
    }
}

fn world_with(rules: TierRules) -> World {
    let mut world = World::new(WorldDesc::default());
    let config = PopulationConfig {
        tiers: rules,
        ..PopulationConfig::default()
    };
    install_population(
        &mut world,
        GridDesc::default(),
        config,
        PopulationDriver::new(Stay, Bodies),
    )
    .unwrap();
    world
}

fn world() -> World {
    world_with(TierRules::default())
}

fn add(world: &mut World, agent: VirtualAgent) {
    world
        .resource_mut::<VirtualAgentStore>()
        .unwrap()
        .insert(agent)
        .unwrap();
}

fn dweller(id: u64, pos: WorldPos) -> VirtualAgent {
    VirtualAgent::new(
        AgentId(id),
        AgentKind::Pedestrian,
        ArchetypeId(2),
        SEED,
        pos,
        ActivityRef(3),
        u64::MAX,
    )
}

fn source(pos: WorldPos) -> TierSource {
    TierSource {
        pos,
        view: None,
        velocity_mps: Vec3::ZERO,
    }
}

/// A source at `pos` looking along `forward` with a 90° field of view, 5 km deep.
fn looking(pos: WorldPos, forward: Vec3) -> TierSource {
    TierSource {
        pos,
        view: Some(ViewCone::from_fov(forward, 90f32.to_radians(), 5000.0)),
        velocity_mps: Vec3::ZERO,
    }
}

fn set_sources(world: &mut World, sources: Vec<TierSource>) {
    world.resource_mut::<PopulationSources>().unwrap().0 = sources;
}

fn tick(world: &mut World, t: u64) -> PopulationStats {
    population_tick(world, t, &mut NoRouter, None);
    *world.resource::<PopulationStats>().unwrap()
}

fn run(world: &mut World, ticks: std::ops::Range<u64>) -> PopulationStats {
    let mut total = PopulationStats::default();
    for t in ticks {
        let s = tick(world, t);
        total.promoted += s.promoted;
        total.retiered += s.retiered;
        total.demoted += s.demoted;
        total.held_in_view += s.held_in_view;
        total.deferred += s.deferred;
        total.lost += s.lost;
    }
    total
}

fn entity(world: &World, id: u64) -> Option<Entity> {
    world.resource::<LiveMembers>().unwrap().entity(AgentId(id))
}

fn record(world: &World, id: u64) -> VirtualAgent {
    world
        .resource::<VirtualAgentStore>()
        .unwrap()
        .get(AgentId(id))
        .unwrap()
}

#[test]
fn promote_then_demote_keeps_id_position_and_activity() {
    let mut world = world();
    add(&mut world, dweller(1, at(300.0, 0.0)));
    set_sources(&mut world, vec![source(at(0.0, 0.0))]);

    // 300 m: Minimal, at once (a new record has no dwell to wait out).
    assert_eq!(tick(&mut world, 0).promoted, 1);
    let e = entity(&world, 1).unwrap();
    let member = *world.get::<PopulationMember>(e).unwrap();
    assert_eq!(member.id, AgentId(1));
    assert_eq!(member.tier, PopTier::Minimal);
    assert_eq!(member.appearance_seed, agent_seed(SEED, AgentId(1)));
    assert_eq!(member.activity, ActivityRef(3));
    assert_eq!(world.get::<MemberPose>(e).unwrap().pos, at(300.0, 0.0));
    assert_eq!(world.get::<Body>(e), Some(&Body(PopTier::Minimal)));
    assert_eq!(record(&world, 1).tier, PopTier::Minimal);

    // The game moves it and gives it something else to do.
    world.get_mut::<MemberPose>(e).unwrap().pos = at(312.5, 4.25);
    world.get_mut::<PopulationMember>(e).unwrap().activity = ActivityRef(9);

    // The source leaves; the 2 s dwell holds it until tick 120.
    set_sources(&mut world, vec![source(at(-2000.0, 0.0))]);
    assert_eq!(run(&mut world, 1..120).demoted, 0);
    assert!(world.is_alive(e));
    assert_eq!(tick(&mut world, 120).demoted, 1);
    assert!(!world.is_alive(e));
    assert_eq!(entity(&world, 1), None);
    let r = record(&world, 1);
    assert_eq!(r.id, AgentId(1));
    assert_eq!(r.seed, agent_seed(SEED, AgentId(1)));
    assert_eq!(r.tier, PopTier::Virtual);
    assert_eq!(r.pos, at(312.5, 4.25));
    assert_eq!(r.activity, ActivityRef(9));

    // Back again past its dwell: alive where it was left, doing what it was doing.
    set_sources(&mut world, vec![source(at(0.0, 0.0))]);
    assert_eq!(run(&mut world, 121..240).promoted, 0);
    assert_eq!(tick(&mut world, 240).promoted, 1);
    let e = entity(&world, 1).unwrap();
    assert_eq!(world.get::<MemberPose>(e).unwrap().pos, at(312.5, 4.25));
    let m = world.get::<PopulationMember>(e).unwrap();
    assert_eq!((m.id, m.activity), (AgentId(1), ActivityRef(9)));
}

#[test]
fn a_trip_continues_across_promotion_and_demotion() {
    let mut world = world();
    let mut a = dweller(1, at(300.0, 0.0));
    a.motion = VirtualMotion::Travel {
        from: at(300.0, 0.0),
        to: at(300.0, 1000.0),
        depart_tick: 0,
        arrive_tick: 1000,
        dwell_ticks: 100_000,
        route: None,
    };
    add(&mut world, a);
    set_sources(&mut world, vec![source(at(0.0, 0.0))]);
    run(&mut world, 0..100);
    let e = entity(&world, 1).unwrap();
    // Promoted at tick 0 where the trip had it.
    assert_eq!(world.get::<MemberPose>(e).unwrap().pos, at(300.0, 0.0));
    world.get_mut::<MemberPose>(e).unwrap().pos = at(300.0, 50.0);
    set_sources(&mut world, vec![source(at(-5000.0, 0.0))]);
    assert_eq!(run(&mut world, 100..200).demoted, 1);
    let r = record(&world, 1);
    assert_eq!(
        r.motion,
        VirtualMotion::Travel {
            from: at(300.0, 50.0),
            to: at(300.0, 1000.0),
            depart_tick: 120,
            arrive_tick: 1000,
            dwell_ticks: 100_000,
            route: None,
        }
    );
    // Virtual again, it arrives on time and dwells.
    run(&mut world, 200..1700);
    let r = record(&world, 1);
    assert_eq!(r.pos, at(300.0, 1000.0));
    assert_eq!(
        r.motion,
        VirtualMotion::Dwell {
            until_tick: 101_000
        }
    );
}

#[test]
fn hysteresis_holds_inside_the_band_and_for_the_dwell() {
    let mut world = world();
    add(&mut world, dweller(1, at(0.0, 0.0)));
    set_sources(&mut world, vec![source(at(45.0, 0.0))]);
    assert_eq!(tick(&mut world, 0).promoted, 1);
    let e = entity(&world, 1).unwrap();
    assert_eq!(
        world.get::<PopulationMember>(e).unwrap().tier,
        PopTier::Active
    );
    // 10 s with the distance moving between 45 and 58 m, inside 50 m × 1.2: no flips.
    let mut flips = 0;
    for t in 1..600 {
        let d = if (t / 10) % 2 == 0 { 45.0 } else { 58.0 };
        set_sources(&mut world, vec![source(at(d, 0.0))]);
        flips += tick(&mut world, t).retiered;
    }
    assert_eq!(flips, 0);
    // Past the band: Reduced at once (the last change is long ago).
    set_sources(&mut world, vec![source(at(65.0, 0.0))]);
    assert_eq!(tick(&mut world, 600).retiered, 1);
    assert_eq!(
        world.get::<PopulationMember>(e).unwrap().tier,
        PopTier::Reduced
    );
    assert_eq!(world.get::<Body>(e), Some(&Body(PopTier::Reduced)));
    // Back inside 50 m: Active again only after 2 s in Reduced.
    set_sources(&mut world, vec![source(at(45.0, 0.0))]);
    assert_eq!(run(&mut world, 601..720).retiered, 0);
    assert_eq!(tick(&mut world, 720).retiered, 1);
    assert_eq!(
        world.get::<PopulationMember>(e).unwrap().tier,
        PopTier::Active
    );
}

#[test]
fn spawns_happen_out_of_view_and_past_the_minimum_distance() {
    let mut world = world();
    add(&mut world, dweller(1, at(200.0, 0.0)));
    add(&mut world, dweller(2, at(-10.0, 0.0)));
    // Looking at agent 1, with agent 2 behind and too close.
    set_sources(
        &mut world,
        vec![looking(at(0.0, 0.0), Vec3::new(1.0, 0.0, 0.0))],
    );
    assert_eq!(run(&mut world, 0..300).promoted, 0);
    // Turned away: agent 1 comes alive; agent 2 is still within 25 m.
    set_sources(
        &mut world,
        vec![looking(at(0.0, 0.0), Vec3::new(0.0, 0.0, 1.0))],
    );
    assert_eq!(tick(&mut world, 300).promoted, 1);
    assert!(entity(&world, 1).is_some());
    assert_eq!(run(&mut world, 301..400).promoted, 0);
    // Stepped back 30 m: past the minimum, and Active.
    set_sources(
        &mut world,
        vec![looking(at(30.0, 0.0), Vec3::new(0.0, 0.0, 1.0))],
    );
    assert_eq!(tick(&mut world, 400).promoted, 1);
    let e = entity(&world, 2).unwrap();
    assert_eq!(
        world.get::<PopulationMember>(e).unwrap().tier,
        PopTier::Active
    );
}

#[test]
fn agents_in_view_are_never_despawned() {
    let mut world = world();
    add(&mut world, dweller(1, at(300.0, 0.0)));
    set_sources(
        &mut world,
        vec![looking(at(0.0, 0.0), Vec3::new(-1.0, 0.0, 0.0))],
    );
    assert_eq!(tick(&mut world, 0).promoted, 1);
    let e = entity(&world, 1).unwrap();
    // 2 km back, looking at it: held at Minimal (one tier above virtual), for a minute.
    set_sources(
        &mut world,
        vec![looking(at(-2000.0, 0.0), Vec3::new(1.0, 0.0, 0.0))],
    );
    let s = run(&mut world, 1..3600);
    assert_eq!(s.demoted, 0);
    assert_eq!(s.held_in_view, 3599);
    assert_eq!(
        world.get::<PopulationMember>(e).unwrap().last_seen_tick,
        3599
    );
    assert_eq!(
        world.get::<PopulationMember>(e).unwrap().tier,
        PopTier::Minimal
    );
    // Looking away, it goes.
    set_sources(
        &mut world,
        vec![looking(at(-2000.0, 0.0), Vec3::new(-1.0, 0.0, 0.0))],
    );
    assert_eq!(tick(&mut world, 3600).demoted, 1);
    assert!(!world.is_alive(e));
}

#[test]
fn caps_take_the_nearest_promotions_and_farthest_demotions() {
    let mut world = world_with(TierRules {
        spawns_per_tick: 40,
        despawns_per_tick: 30,
        ..TierRules::default()
    });
    for i in 0..100u64 {
        // Ids against distance, so order by distance is not order by id.
        add(&mut world, dweller(1000 - i, at(200.0 + i as f64, 0.0)));
    }
    set_sources(&mut world, vec![source(at(0.0, 0.0))]);
    let s = tick(&mut world, 0);
    assert_eq!((s.promoted, s.deferred), (40, 60));
    let live: Vec<u64> = world
        .resource::<LiveMembers>()
        .unwrap()
        .iter()
        .map(|(id, _)| id.0)
        .collect();
    assert_eq!(live, (961..=1000).collect::<Vec<_>>());
    assert_eq!(tick(&mut world, 1).promoted, 40);
    assert_eq!(tick(&mut world, 2).promoted, 20);
    // Long after every dwell, the source jumps east past them: the farthest from it (smallest
    // x, largest id) go first.
    run(&mut world, 3..200);
    set_sources(&mut world, vec![source(at(10_000.0, 0.0))]);
    let s = tick(&mut world, 200);
    assert_eq!((s.demoted, s.deferred), (30, 70));
    let live = world.resource::<LiveMembers>().unwrap();
    assert!(live.entity(AgentId(1000)).is_none());
    assert!(live.entity(AgentId(971)).is_none());
    assert!(live.entity(AgentId(970)).is_some());
    assert_eq!(tick(&mut world, 201).demoted, 30);
    assert_eq!(tick(&mut world, 202).demoted, 30);
    assert_eq!(tick(&mut world, 203).demoted, 10);
    assert!(world.resource::<LiveMembers>().unwrap().is_empty());
}

#[test]
fn a_killed_member_leaves_unless_notable() {
    let mut world = world();
    add(&mut world, dweller(1, at(300.0, 0.0)));
    let mut notable = dweller(2, at(310.0, 0.0));
    notable.flags = notable.flags.with(euc_population::VirtualFlags::NOTABLE);
    add(&mut world, notable);
    set_sources(&mut world, vec![source(at(0.0, 0.0))]);
    assert_eq!(tick(&mut world, 0).promoted, 2);
    assert!(
        world
            .get::<PopulationMember>(entity(&world, 2).unwrap())
            .unwrap()
            .notable
    );
    for id in [1, 2] {
        let e = entity(&world, id).unwrap();
        world.despawn(e).unwrap();
    }
    // Gameplay killed both. Out of reach so neither comes straight back.
    set_sources(&mut world, vec![source(at(-5000.0, 0.0))]);
    assert_eq!(tick(&mut world, 1).lost, 2);
    let store = world.resource::<VirtualAgentStore>().unwrap();
    assert!(!store.contains(AgentId(1)));
    let r = store.get(AgentId(2)).unwrap();
    assert_eq!((r.tier, r.pos), (PopTier::Virtual, at(310.0, 0.0)));
    assert!(world.resource::<LiveMembers>().unwrap().is_empty());
}

#[test]
fn the_plugin_runs_population_on_the_tick() {
    let world = Arc::new(Mutex::new(World::new(WorldDesc::default())));
    let mut app = App::new(AppDesc {
        mode: AppMode::Headless,
        workers: Some(1),
        ..AppDesc::default()
    })
    .unwrap();
    app.add_plugin(&PopulationPlugin::new(
        Arc::clone(&world),
        GridDesc::default(),
        PopulationConfig::default(),
        PopulationDriver::new(Stay, Bodies),
    ))
    .unwrap();
    {
        let mut w = world.lock().unwrap();
        add(&mut w, dweller(1, at(100.0, 0.0)));
        set_sources(&mut w, vec![source(at(0.0, 0.0))]);
    }
    app.step_ticks(3);
    let w = world.lock().unwrap();
    let e = entity(&w, 1).unwrap();
    assert_eq!(w.get::<PopulationMember>(e).unwrap().tier, PopTier::Reduced);
    assert_eq!(w.get::<Body>(e), Some(&Body(PopTier::Reduced)));
}
