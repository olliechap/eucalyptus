//! Population on the fixed tick (module spec, "Data flow per tick"; POP-04): the virtual step,
//! then promotions, tier changes and demotions applied to the world through one command buffer.

use std::sync::{Arc, Mutex};

use euc_ecs::{CommandBuffer, Entity, Resource, World};
use euc_kernel::{App, EnginePlugin, FramePhase, JobSystem};
use euc_math::{Rng, WorldPos};
use euc_nav::LaneGraph;
use euc_reflect::settings::Resolved;
use euc_vehicles::make_vehicle;
use euc_world::GridDesc;

use crate::tiers::nearest;
use crate::traffic_density::MADE_TRIES_PER_TICK;
use crate::traffic_vehicles::{NewCar, Onlookers, COMES_PER_TICK, TRIES_PER_TICK};
use crate::{
    AgentId, CoarseRouter, Errand, LaneRouter, LaneRoutes, LiveMembers, LiveView, MemberHooks,
    MemberPose, NoRouter, ParkedCars, PopTier, PopulationError, PopulationMember, TierChange,
    TierPlanner, TierRules, TierSource, TrafficDensity, TrafficVehicles, TripEnd, VirtualAgent,
    VirtualAgentStore, VirtualFlags, VirtualMotion, VirtualPlanner, VirtualSim, VirtualSimConfig,
    VirtualStats,
};

/// The plugin's name in the app.
pub const POPULATION_PLUGIN: &str = "population";

/// The order of the population callback in `FramePhase::Tick`: after weather (-50), so the
/// tick's clock is set, and before netcode (-10) replicates what spawned.
pub const POPULATION_TICK_ORDER: i32 = -40;

/// The places population is measured from this tick, written by the game (players, cameras) or
/// a server (player clusters, POP-D7). A resource.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PopulationSources(pub Vec<TierSource>);

impl Resource for PopulationSources {}

/// The tier rules and the virtual simulation's configuration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopulationConfig {
    pub tiers: TierRules,
    pub virtual_sim: VirtualSimConfig,
    /// `pop.density_scale`: multiplies every density.
    pub density_scale: f32,
}

impl Default for PopulationConfig {
    fn default() -> Self {
        Self {
            tiers: TierRules::default(),
            virtual_sim: VirtualSimConfig::default(),
            density_scale: 1.0,
        }
    }
}

impl PopulationConfig {
    /// The defaults with a game's resolved `pop.*` settings over them, on a `tick_hz` tick: the
    /// tier distances, the virtual rates, the spawn and despawn caps, the two spawn distances
    /// and the density scale. A value of the wrong kind or out of range is refused.
    pub fn from_settings(values: &Resolved, tick_hz: u32) -> Result<Self, PopulationError> {
        let mut config = Self::default();
        let num = |key: &'static str, min: f64, max: f64| -> Result<Option<f64>, PopulationError> {
            match values.get(key) {
                None => Ok(None),
                Some(v) => match v.as_f64() {
                    Some(x) if x.is_finite() && (min..=max).contains(&x) => Ok(Some(x)),
                    _ => Err(PopulationError::Invalid(format!(
                        "setting {key} = {} is out of range",
                        v.to_json()
                    ))),
                },
            }
        };
        let d = &mut config.tiers.distances;
        if let Some(x) = num("pop.tier_distances_m.active", 10.0, 1000.0)? {
            d.active_m = x;
        }
        if let Some(x) = num("pop.tier_distances_m.reduced", 10.0, 2000.0)? {
            d.reduced_m = x;
        }
        if let Some(x) = num("pop.tier_distances_m.minimal", 10.0, 5000.0)? {
            d.minimal_m = x;
        }
        let v = &mut config.virtual_sim;
        v.tick_hz = tick_hz;
        if let Some(x) = num("pop.tier_distances_m.virtual_near", 100.0, 20000.0)? {
            v.near_radius_m = x;
        }
        if let Some(x) = num("pop.virtual_hz_near", 0.1, 10.0)? {
            v.near_hz = x as f32;
        }
        if let Some(x) = num("pop.virtual_hz_far", 0.01, 1.0)? {
            v.far_hz = x as f32;
        }
        let t = &mut config.tiers;
        if let Some(x) = num("pop.spawns_per_tick", 1.0, 60.0)? {
            t.spawns_per_tick = x as u32;
        }
        if let Some(x) = num("pop.despawns_per_tick", 1.0, 240.0)? {
            t.despawns_per_tick = x as u32;
        }
        if let Some(x) = num("pop.min_spawn_dist_m.on_foot", 0.0, 500.0)? {
            t.min_spawn_m = x;
        }
        if let Some(x) = num("pop.min_spawn_dist_m.vehicle", 0.0, 1000.0)? {
            t.min_spawn_ahead_m = x;
        }
        // The spec's 2 s dwell, in this tick's ticks.
        t.dwell_ticks = u64::from(tick_hz) * 2;
        if let Some(x) = num("pop.density_scale", 0.0, 2.0)? {
            config.density_scale = x as f32;
        }
        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> Result<(), PopulationError> {
        self.tiers.validate()?;
        if !(self.density_scale.is_finite() && self.density_scale >= 0.0) {
            return Err(PopulationError::Invalid(format!(
                "density_scale {} is not finite, or is negative",
                self.density_scale
            )));
        }
        VirtualSim::new(self.virtual_sim).map(|_| ())
    }
}

/// What drives a game's population: its errands and what its live members are. A resource.
pub struct PopulationDriver {
    planner: Box<dyn VirtualPlanner + Send>,
    hooks: Arc<dyn MemberHooks>,
}

impl Resource for PopulationDriver {}

impl std::fmt::Debug for PopulationDriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PopulationDriver")
    }
}

impl PopulationDriver {
    pub fn new(
        planner: impl VirtualPlanner + Send + 'static,
        hooks: impl MemberHooks + 'static,
    ) -> Self {
        Self {
            planner: Box::new(planner),
            hooks: Arc::new(hooks),
        }
    }
}

/// The tier rules, the density scale and the planner's scratch. A resource.
#[derive(Debug)]
pub struct PopulationTiers {
    pub rules: TierRules,
    /// Multiplies every density [`TrafficDensity`] fills the streets to.
    pub density_scale: f32,
    planner: TierPlanner,
}

impl Resource for PopulationTiers {}

/// What the last tick did. A resource.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PopulationStats {
    pub virtual_step: VirtualStats,
    pub promoted: u32,
    pub retiered: u32,
    pub demoted: u32,
    /// Live members a source sees that would otherwise be virtual.
    pub held_in_view: u32,
    /// Promotions and demotions the caps held back.
    pub deferred: u32,
    /// Live members whose entity was gone (removed, or virtual again if notable).
    pub lost: u32,
    /// Traffic members that found no lane, no room or no hidden place, and stay virtual for now.
    pub put_off: u32,
    /// Traffic members [`TrafficDensity`] made, and made ones whose record went with their car.
    pub made: u32,
    pub unmade: u32,
}

impl Resource for PopulationStats {}

/// Puts population's resources into `world`: an empty store on `grid`, the virtual simulation,
/// the tier rules, the live set, empty sources and `driver`. Resources already there are
/// replaced.
pub fn install_population(
    world: &mut World,
    grid: GridDesc,
    config: PopulationConfig,
    driver: PopulationDriver,
) -> Result<(), PopulationError> {
    config.validate()?;
    let sim = VirtualSim::new(config.virtual_sim)?;
    world.insert_resource(VirtualAgentStore::new(grid));
    world.insert_resource(sim);
    world.insert_resource(PopulationTiers {
        rules: config.tiers,
        density_scale: config.density_scale,
        planner: TierPlanner::new(),
    });
    world.insert_resource(LiveMembers::default());
    world.insert_resource(PopulationSources::default());
    world.insert_resource(PopulationStats::default());
    world.insert_resource(driver);
    Ok(())
}

struct DynPlanner<'a>(&'a (dyn VirtualPlanner + Send));

impl VirtualPlanner for DynPlanner<'_> {
    fn next_errand(&self, agent: &VirtualAgent, rng: &mut Rng) -> Errand {
        self.0.next_errand(agent, rng)
    }
}

/// One fixed tick of population on `world`: the virtual simulation steps (from the sources'
/// positions, routes from `router`), then live members are read, the tier plan is made, and
/// promotions, tier changes and demotions are applied through one command buffer. Does nothing
/// until [`install_population`] has run.
///
/// Without lanes there is no traffic: where the world has [`TrafficVehicles`], its cars stand
/// and none comes. [`ParkedCars`] stay as they are. Use [`population_tick_on_lanes`] there.
pub fn population_tick(
    world: &mut World,
    tick: u64,
    router: &mut impl CoarseRouter,
    jobs: Option<&JobSystem>,
) {
    let mut traffic = world.remove_resource::<TrafficVehicles>();
    if let Some(traffic) = &mut traffic {
        with_live(world, |world, live| traffic.stand(world, live));
    }
    tick_with(world, tick, router, jobs, traffic.as_mut(), None);
    if let Some(traffic) = traffic {
        world.insert_resource(traffic);
    }
    step_parked(world, None);
}

/// [`population_tick`], with routes on `lanes` and, if the world has [`TrafficVehicles`], the
/// traffic on them, made to the density of the districts if it has [`TrafficDensity`] too, and the
/// [`ParkedCars`] beside them. Call it
/// once a tick, before the world's schedule or before [`euc_vehicles::VehicleSet::PREPARE`] in it.
pub fn population_tick_on_lanes(
    world: &mut World,
    tick: u64,
    lanes: &mut LaneGraph,
    jobs: Option<&JobSystem>,
) {
    let mut traffic = world.remove_resource::<TrafficVehicles>();
    if let Some(traffic) = &mut traffic {
        with_live(world, |world, live| {
            traffic.step(world, live, lanes);
        });
        // With the live members in the world, for a hook that sends one on.
        tell_of_crashes(world, traffic);
        tell_of_trips(world, traffic, tick);
    }
    let lanes = &*lanes;
    let mut routes = world.remove_resource::<LaneRoutes>().unwrap_or_default();
    let mut router = LaneRouter::kept(lanes, &mut routes);
    tick_with(
        world,
        tick,
        &mut router,
        jobs,
        traffic.as_mut(),
        Some(lanes),
    );
    world.insert_resource(routes);
    if let Some(traffic) = traffic {
        world.insert_resource(traffic);
    }
    step_parked(world, Some(lanes));
}

fn live_entity(world: &World, id: AgentId) -> Option<Entity> {
    world.resource::<LiveMembers>()?.entity(id)
}

fn tell_of_crashes(world: &mut World, traffic: &mut TrafficVehicles) {
    let crashed = traffic.take_crashed();
    if crashed.is_empty() {
        return;
    }
    let Some(driver) = world.resource::<PopulationDriver>() else {
        return;
    };
    let hooks = Arc::clone(&driver.hooks);
    for id in crashed {
        if let Some(entity) = live_entity(world, id)
            && let Some(member) = world.get::<PopulationMember>(entity).copied()
        {
            hooks.crashed(world, entity, &member);
        }
    }
}

fn tell_of_trips(world: &mut World, traffic: &TrafficVehicles, tick: u64) {
    let ended = traffic.flow().ended();
    if ended.is_empty() {
        return;
    }
    let Some(driver) = world.resource::<PopulationDriver>() else {
        return;
    };
    let hooks = Arc::clone(&driver.hooks);
    for (id, end) in ended {
        let Some(entity) = live_entity(world, *id) else {
            continue;
        };
        if let (TripEnd::There, Some(at)) = (end, world.get::<MemberPose>(entity).copied())
            && let Some(store) = world.resource_mut::<VirtualAgentStore>()
        {
            store.arrive(*id, at.pos, tick);
        }
        if let Some(member) = world.get::<PopulationMember>(entity).copied() {
            hooks.arrived(world, entity, &member, *end);
        }
    }
}

/// Sends a member somewhere: its record goes on `errand`, whatever it was doing. If it has a car in
/// the traffic, that drives there. Without `stops` it only passes. [`MemberHooks::arrived`] tells
/// when a car is there.
///
/// With `stops` it pulls in to the kerb within 30 m of the place if there are three free spots in a
/// row and it fits. There it stands for the whole `errand.dwell_s`, and then pulls out when there is
/// a gap. Else it stands in its lane, 60 s at most. The kerb needs [`crate::ParkedCars`] with at
/// least one model in the world; no spot need be taken.
///
/// Refuses a member without a record, and a place or a time that is not a number.
pub fn send_member(
    world: &mut World,
    id: AgentId,
    errand: Errand,
    stops: bool,
) -> Result<(), PopulationError> {
    let to = errand.destination;
    if ![to.0.x, to.0.y, to.0.z].iter().all(|v| v.is_finite()) || !errand.dwell_s.is_finite() {
        return Err(PopulationError::Invalid(format!(
            "{id:?} cannot be sent to {to:?} for {} s",
            errand.dwell_s
        )));
    }
    let (config, tick) = world
        .resource::<VirtualSim>()
        .map(|sim| (*sim.config(), sim.tick()))
        .unwrap_or_default();
    let entity = live_entity(world, id);
    let pose = entity.and_then(|entity| world.get::<MemberPose>(entity).copied());
    let store = world.resource_mut::<VirtualAgentStore>();
    let store = store.ok_or(PopulationError::UnknownAgent(id))?;
    let agent = store.get(id).ok_or(PopulationError::UnknownAgent(id))?;
    let from = match pose {
        Some(pose) => pose.pos,
        None => store.position_at(id, tick).unwrap_or(agent.pos),
    };
    let motion = VirtualMotion::Travel {
        from,
        to,
        depart_tick: tick,
        arrive_tick: tick + config.direct_ticks(agent.kind, from, to),
        dwell_ticks: config.dwell_ticks(errand.dwell_s),
        route: None,
    };
    store.send(id, from, errand.activity, motion, stops);
    // Its record takes what the entity does when it goes back.
    if let Some(member) = entity.and_then(|e| world.get_mut::<PopulationMember>(e)) {
        member.activity = errand.activity;
    }
    Ok(())
}

/// The parked cars, after everything else and on the world itself. Without lanes those that are
/// there stay, but one that was taken is let go of.
fn step_parked(world: &mut World, lanes: Option<&LaneGraph>) {
    let Some(driver) = world.resource::<PopulationDriver>() else {
        return;
    };
    let hooks = Arc::clone(&driver.hooks);
    let Some(mut parked) = world.resource_mut::<ParkedCars>().map(std::mem::take) else {
        return;
    };
    parked.step(world, lanes, &*hooks);
    if let Some(slot) = world.resource_mut::<ParkedCars>() {
        *slot = parked;
    }
}

fn with_live(world: &mut World, go: impl FnOnce(&mut World, &LiveMembers)) {
    if let Some(live) = world.remove_resource::<LiveMembers>() {
        go(world, &live);
        world.insert_resource(live);
    }
}

fn tick_with(
    world: &mut World,
    tick: u64,
    router: &mut impl CoarseRouter,
    jobs: Option<&JobSystem>,
    mut traffic: Option<&mut TrafficVehicles>,
    lanes: Option<&LaneGraph>,
) {
    let Some(mut store) = world.remove_resource::<VirtualAgentStore>() else {
        return;
    };
    let (Some(mut sim), Some(mut tiers), Some(driver), Some(mut live)) = (
        world.remove_resource::<VirtualSim>(),
        world.remove_resource::<PopulationTiers>(),
        world.remove_resource::<PopulationDriver>(),
        world.remove_resource::<LiveMembers>(),
    ) else {
        world.insert_resource(store);
        return;
    };
    let sources = world
        .resource::<PopulationSources>()
        .map(|s| s.0.clone())
        .unwrap_or_default();
    let positions: Vec<WorldPos> = sources.iter().map(|s| s.pos).collect();
    let mut stats = PopulationStats::default();

    sim.step(
        tick,
        &positions,
        &mut store,
        &DynPlanner(&*driver.planner),
        router,
        jobs,
    );
    stats.virtual_step = sim.stats();

    // Live members as they are now; entities gone since last tick leave.
    let mut views = Vec::with_capacity(live.len());
    let mut lost = Vec::new();
    for (id, entity) in live.iter() {
        let Some(member) = world.get::<PopulationMember>(entity).copied() else {
            lost.push(id);
            continue;
        };
        let record = store.get(id);
        let pos = world
            .get::<MemberPose>(entity)
            .map(|p| p.pos)
            .or(record.map(|r| r.pos))
            .unwrap_or(WorldPos::ORIGIN);
        views.push(LiveView {
            id,
            pos,
            tier: member.tier,
            since_tick: store.tier_since(id).unwrap_or(0),
        });
    }
    for id in lost {
        live.remove(id);
        stats.lost += 1;
        match store.get(id) {
            Some(a) if a.is_notable() => {
                store.demote(id, a.pos, a.activity, tick);
            }
            Some(a) => {
                store.remove(id);
                stats.unmade += u32::from(a.is_passing());
            }
            None => {}
        }
    }

    let rules = tiers.rules;
    let (plan, drivers) =
        tiers
            .planner
            .plan_with_traffic(tick, &sources, &rules, &store, &views, traffic.as_deref());
    stats.held_in_view = plan.held_in_view;
    stats.deferred = plan.deferred;
    let mut commands = CommandBuffer::new();

    for &id in &plan.seen {
        if let Some(e) = live.entity(id)
            && let Some(m) = world.get_mut::<PopulationMember>(e)
        {
            m.last_seen_tick = tick;
        }
    }
    for change in &plan.retier {
        let Some(entity) = live.entity(change.id) else {
            continue;
        };
        store.set_tier(change.id, change.to, tick);
        let hooks = Arc::clone(&driver.hooks);
        let to = change.to;
        commands.push(move |w: &mut World| {
            let Some(m) = w.get_mut::<PopulationMember>(entity) else {
                return;
            };
            m.tier = to;
            let member = *m;
            hooks.tier_changed(w, entity, &member);
        });
        stats.retiered += 1;
    }
    for change in &plan.demote {
        let Some(entity) = live.remove(change.id) else {
            continue;
        };
        let activity = world
            .get::<PopulationMember>(entity)
            .map(|m| m.activity)
            .unwrap_or(crate::ActivityRef::NONE);
        if store.get(change.id).is_some_and(|a| a.is_passing()) {
            store.remove(change.id);
            stats.unmade += 1;
        } else {
            store.demote(change.id, change.pos, activity, tick);
        }
        if let Some(traffic) = &mut traffic {
            traffic.forget(change.id);
        }
        let hooks = Arc::clone(&driver.hooks);
        commands.push(move |w: &mut World| {
            if let Some(member) = w.get::<PopulationMember>(entity).copied() {
                hooks.despawning(w, entity, &member);
            }
            let _ = w.despawn(entity);
        });
        stats.demoted += 1;
    }
    // Traffic first, for a car that finds no place leaves its turn to others. One that comes
    // takes the turn of the farthest of them, if there is none to spare and it is nearer.
    let mut comes: Vec<(TierChange, Option<NewCar>)> = Vec::new();
    let mut others = plan.promote.as_slice();
    let mut makes = world.remove_resource::<TrafficDensity>();
    if let (Some(traffic), Some(lanes)) = (&mut traffic, lanes) {
        let onlookers = Onlookers {
            sources: &sources,
            rules: &rules,
        };
        let mut tries = 0;
        for change in drivers {
            let spare = others.len() + comes.len() < rules.spawns_per_tick as usize;
            let nearer = |other: &TierChange| change.distance_m < other.distance_m;
            if comes.len() == COMES_PER_TICK as usize
                || tries == TRIES_PER_TICK
                || !(spare || others.last().is_some_and(nearer))
            {
                stats.deferred += 1;
                continue;
            }
            let Some(agent) = store.get(change.id) else {
                continue;
            };
            if agent.flags.contains(VirtualFlags::PARKED) {
                continue;
            }
            tries += 1;
            match traffic.come(world, lanes, onlookers, &agent, change.pos) {
                None => {
                    store.put_off(change.id, tick);
                    stats.put_off += 1;
                }
                car => {
                    if !spare {
                        others = &others[..others.len() - 1];
                        stats.deferred += 1;
                    }
                    comes.push((*change, car));
                }
            }
        }
        // Then those that fill the streets, with what is left over.
        if let Some(makes) = &mut makes
            && makes.count(
                world,
                &store,
                traffic,
                lanes,
                onlookers,
                tiers.density_scale,
            )
        {
            for _ in 0..MADE_TRIES_PER_TICK {
                if comes.len() == COMES_PER_TICK as usize
                    || others.len() + comes.len() >= rules.spawns_per_tick as usize
                {
                    break;
                }
                let Some(made) = makes.make(world, &store, traffic, lanes, onlookers) else {
                    break;
                };
                let Some((agent, to, car)) = made else {
                    continue;
                };
                let change = TierChange {
                    id: agent.id,
                    from: PopTier::Virtual,
                    to,
                    pos: agent.pos,
                    distance_m: nearest(&sources, &rules, agent.pos),
                    visible: false,
                };
                if store.insert(agent).is_err() {
                    traffic.forget(agent.id);
                    continue;
                }
                stats.made += 1;
                comes.push((change, Some(car)));
            }
        }
    }
    if let Some(makes) = makes {
        world.insert_resource(makes);
    }
    comes.extend(others.iter().map(|change| (*change, None)));
    for (change, car) in comes {
        let Some(agent) = store.promote(change.id, change.to, tick) else {
            continue;
        };
        let member = PopulationMember {
            id: agent.id,
            kind: agent.kind,
            tier: change.to,
            archetype: agent.archetype,
            notable: agent.is_notable(),
            appearance_seed: agent.seed,
            activity: agent.activity,
            last_seen_tick: 0,
        };
        let pos = car.as_ref().map_or(agent.pos, |car| car.pos);
        let hooks = Arc::clone(&driver.hooks);
        commands.push(move |w: &mut World| {
            let entity: Entity = w.spawn();
            let _ = w.insert(entity, member);
            let _ = w.insert(entity, MemberPose { pos });
            if let Some(car) = car {
                if let Err(why) = make_vehicle(w, entity, &car.spawn) {
                    tracing::warn!("traffic: {:?} has no vehicle: {why}", member.id);
                }
                let _ = w.insert(entity, car.path);
            }
            hooks.spawned(w, entity, &member, pos);
            if let Some(live) = w.resource_mut::<LiveMembers>() {
                live.insert(member.id, entity);
            }
        });
        stats.promoted += 1;
    }

    world.insert_resource(store);
    world.insert_resource(sim);
    world.insert_resource(tiers);
    world.insert_resource(driver);
    world.insert_resource(live);
    world.insert_resource(stats);
    commands.apply(world);
}

/// Population under the kernel's frame loop: installs the resources and runs
/// [`population_tick`] once a fixed tick, with no router (trips go direct). A game that routes
/// on lanes runs [`population_tick`] itself with a [`crate::LaneRouter`].
pub struct PopulationPlugin {
    world: Arc<Mutex<World>>,
    grid: GridDesc,
    config: PopulationConfig,
    driver: Mutex<Option<PopulationDriver>>,
}

impl PopulationPlugin {
    pub fn new(
        world: Arc<Mutex<World>>,
        grid: GridDesc,
        config: PopulationConfig,
        driver: PopulationDriver,
    ) -> Self {
        Self {
            world,
            grid,
            config,
            driver: Mutex::new(Some(driver)),
        }
    }
}

impl EnginePlugin for PopulationPlugin {
    fn name(&self) -> &'static str {
        POPULATION_PLUGIN
    }

    fn build(&self, app: &mut App) {
        let driver = self.driver.lock().ok().and_then(|mut d| d.take());
        if let (Some(driver), Ok(mut world)) = (driver, self.world.lock()) {
            // The config was checked when it was made; a bad one installs nothing.
            let _ = install_population(&mut world, self.grid, self.config, driver);
        }
        let world = Arc::clone(&self.world);
        app.frame_loop_mut().add_phase_callback(
            FramePhase::Tick,
            POPULATION_TICK_ORDER,
            "population.tick",
            move |ctx| {
                // A poisoned lock means a panic elsewhere this tick; skip it.
                if let Ok(mut world) = world.lock() {
                    population_tick(&mut world, ctx.tick.0, &mut NoRouter, None);
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use euc_reflect::settings::{Catalogue, ModuleSettings, SettingValue, Values};

    use super::*;
    use crate::TierDistances;

    fn resolved(saved: &[(&str, SettingValue)]) -> Resolved {
        let text =
            include_str!("../../../../../docs/game-engine/modules/game-ai/population.settings.ron");
        let module = ModuleSettings::from_ron(text).unwrap();
        let mut values = Values::new();
        for (key, value) in saved {
            values.set(*key, value.clone());
        }
        Catalogue::new(vec![module]).resolve(&values, None)
    }

    #[test]
    fn config_reads_the_settings() {
        // The file's defaults are the spec's, which are the code's.
        let c = PopulationConfig::from_settings(&resolved(&[]), 60).unwrap();
        assert_eq!(c, PopulationConfig::default());
        let c = PopulationConfig::from_settings(
            &resolved(&[
                ("pop.tier_distances_m.active", SettingValue::Int(30)),
                ("pop.tier_distances_m.reduced", SettingValue::Int(90)),
                ("pop.tier_distances_m.minimal", SettingValue::Int(240)),
                ("pop.tier_distances_m.virtual_near", SettingValue::Int(1000)),
                ("pop.virtual_hz_near", SettingValue::Float(2.0)),
                ("pop.virtual_hz_far", SettingValue::Float(0.2)),
                ("pop.spawns_per_tick", SettingValue::Int(10)),
                ("pop.despawns_per_tick", SettingValue::Int(20)),
                ("pop.min_spawn_dist_m.on_foot", SettingValue::Int(40)),
            ]),
            30,
        )
        .unwrap();
        assert_eq!(
            c.tiers.distances,
            TierDistances {
                active_m: 30.0,
                reduced_m: 90.0,
                minimal_m: 240.0
            }
        );
        assert_eq!(c.tiers.dwell_ticks, 60);
        assert_eq!(
            (c.tiers.spawns_per_tick, c.tiers.despawns_per_tick),
            (10, 20)
        );
        assert_eq!(c.tiers.min_spawn_m, 40.0);
        let v = c.virtual_sim;
        assert_eq!(
            (v.tick_hz, v.near_hz, v.far_hz, v.near_radius_m),
            (30, 2.0, 0.2, 1000.0)
        );
        let c = PopulationConfig::from_settings(
            &resolved(&[
                ("pop.min_spawn_dist_m.vehicle", SettingValue::Int(120)),
                ("pop.density_scale", SettingValue::Float(0.5)),
            ]),
            60,
        )
        .unwrap();
        assert_eq!((c.tiers.min_spawn_ahead_m, c.density_scale), (120.0, 0.5));
        for density_scale in [-0.5, f32::NAN] {
            let bad = PopulationConfig {
                density_scale,
                ..PopulationConfig::default()
            };
            assert!(bad.validate().is_err());
        }
        // Distances that do not rise are refused.
        let bad = resolved(&[("pop.tier_distances_m.active", SettingValue::Int(500))]);
        assert!(PopulationConfig::from_settings(&bad, 60).is_err());
        assert!(PopulationConfig::from_settings(&resolved(&[]), 0).is_err());
    }
}
