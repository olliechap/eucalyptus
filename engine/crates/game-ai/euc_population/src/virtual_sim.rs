//! Coarse simulation of virtual agents (module spec, What to build 8, "Virtual simulation";
//! POP-03). Agents near a source are stepped at `pop.virtual_hz_near` and follow coarse routes;
//! the rest are stepped at `pop.virtual_hz_far` and only notice that a dwell or a trip has
//! ended. Each agent sits on its own slot of a timing wheel, so the work spreads evenly over
//! the ticks, and the result depends only on the records, the ticks and the sources.

use euc_ecs::Resource;
use euc_kernel::JobSystem;
use euc_math::{mix64, Rng, StreamId, WorldPos};

use crate::route::RouteKey;
use crate::{
    ActivityRef, AgentKind, CoarseRouter, PopTier, PopulationError, SpawnTile, VirtualAgent,
    VirtualAgentStore, VirtualMotion,
};

/// Most dwell or trip ends one step works through for an agent that fell behind (a far agent
/// whose short errands all ended between its checks); the rest wait for its next step.
pub const MAX_CHANGES_PER_STEP: u32 = 8;

/// Longest dwell an errand may ask for: a week. Longer or non-finite dwells are clamped.
pub const MAX_DWELL_S: f32 = 7.0 * 24.0 * 3600.0;

/// Agents a parallel job steps.
const CHUNK: usize = 64;

/// What an agent does once its activity ends: an activity at a place, and how long it stays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Errand {
    pub activity: ActivityRef,
    pub destination: WorldPos,
    /// Seconds at the destination once there; clamped to `0..=MAX_DWELL_S`.
    pub dwell_s: f32,
}

/// Chooses virtual agents' errands: a game's rules, or schedules (POP-08). It is called from
/// parallel jobs, so it reads only; any randomness comes from `rng`.
pub trait VirtualPlanner: Sync {
    /// What `agent`, whose activity has just ended at `agent.pos`, does next. `rng` is the
    /// agent's own stream for its cursor (its seed and how many errands it has started), so
    /// the choice does not depend on which other agents are stepped with it, or in what order.
    /// A destination that is not finite keeps the agent where it is for the dwell.
    fn next_errand(&self, agent: &VirtualAgent, rng: &mut Rng) -> Errand;
}

/// How the simulation runs. The defaults are the module spec's: 1 Hz within 1.5 km of a
/// source, 0.1 Hz beyond, on a 60 Hz tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VirtualSimConfig {
    /// The fixed tick's rate.
    pub tick_hz: u32,
    /// `pop.virtual_hz_near`.
    pub near_hz: f32,
    /// `pop.virtual_hz_far`.
    pub far_hz: f32,
    /// `pop.tier_distances_m.virtual_near`: ground distance to the nearest source within which
    /// an agent is in the near band.
    pub near_radius_m: f64,
    /// Most routes built in one step; trips past it go direct.
    pub routes_per_tick: u32,
    /// Direct trips: a pedestrian's (and an animal's) speed.
    pub walk_speed_mps: f32,
    /// Direct trips: a vehicle's mean speed through a city, stops included.
    pub drive_speed_mps: f32,
    /// Direct trips: the straight distance times this is the distance travelled.
    pub detour_factor: f32,
}

impl VirtualSimConfig {
    /// How long a direct trip takes: the straight distance stretched by the detour factor, at the
    /// kind's speed.
    pub(crate) fn direct_ticks(&self, kind: AgentKind, from: WorldPos, to: WorldPos) -> u64 {
        let speed = match kind {
            AgentKind::Vehicle | AgentKind::ServiceUnit => self.drive_speed_mps,
            AgentKind::Pedestrian | AgentKind::Wildlife => self.walk_speed_mps,
        };
        let seconds = from.distance(to) * f64::from(self.detour_factor) / f64::from(speed);
        self.ticks(seconds).max(1)
    }

    pub(crate) fn dwell_ticks(&self, seconds: f32) -> u64 {
        self.ticks(dwell_s(seconds))
    }

    fn ticks(&self, seconds: f64) -> u64 {
        (seconds * f64::from(self.tick_hz)).ceil().max(0.0) as u64
    }
}

impl Default for VirtualSimConfig {
    fn default() -> Self {
        Self {
            tick_hz: 60,
            near_hz: 1.0,
            far_hz: 0.1,
            near_radius_m: 1500.0,
            routes_per_tick: 4,
            walk_speed_mps: 1.4,
            drive_speed_mps: 10.0,
            detour_factor: 1.3,
        }
    }
}

impl VirtualSimConfig {
    fn validate(&self) -> Result<(), PopulationError> {
        let bad = |what: &str| Err(PopulationError::Invalid(format!("virtual sim {what}")));
        if self.tick_hz == 0 {
            return bad("tick_hz must be at least 1");
        }
        let tick = self.tick_hz as f32;
        for (name, hz) in [("near_hz", self.near_hz), ("far_hz", self.far_hz)] {
            if !hz.is_finite() || hz <= 0.0 || hz > tick {
                return bad(&format!("{name} must be in (0, tick_hz], not {hz}"));
            }
        }
        if self.far_hz > self.near_hz {
            return bad("far_hz must not exceed near_hz");
        }
        if !self.near_radius_m.is_finite() || self.near_radius_m < 0.0 {
            return bad("near_radius_m must be finite and not negative");
        }
        for (name, v) in [
            ("walk_speed_mps", self.walk_speed_mps),
            ("drive_speed_mps", self.drive_speed_mps),
        ] {
            if !v.is_finite() || v <= 0.0 {
                return bad(&format!("{name} must be finite and positive"));
            }
        }
        if !self.detour_factor.is_finite() || self.detour_factor < 1.0 {
            return bad("detour_factor must be finite and at least 1");
        }
        Ok(())
    }
}

/// Which rate an agent was stepped at, by its distance to the nearest source.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum VirtualBand {
    Near,
    Far,
}

/// What the last step did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VirtualStats {
    pub stepped_near: u32,
    pub stepped_far: u32,
    /// Agents in a live tier, only rescheduled.
    pub live: u32,
    /// Errands started (dwells that ended).
    pub errands: u32,
    /// Trips that ended.
    pub arrivals: u32,
    /// Trips given a route (cached or built).
    pub routed: u32,
    /// Routes built.
    pub routes_built: u32,
    /// Trips started without a route.
    pub direct: u32,
}

/// One agent's next state, worked out in the parallel pass.
#[derive(Clone, Copy, Debug)]
struct Outcome {
    slot: u32,
    generation: u32,
    live: bool,
    band: VirtualBand,
    pos: WorldPos,
    activity: ActivityRef,
    cursor: u32,
    motion: VirtualMotion,
    /// A trip started this step, still under way, near a source: worth a route.
    wants_route: bool,
    errands: u32,
    arrivals: u32,
    direct: u32,
}

impl Default for Outcome {
    fn default() -> Self {
        Self {
            slot: 0,
            generation: 0,
            live: false,
            band: VirtualBand::Far,
            pos: WorldPos::ORIGIN,
            activity: ActivityRef::NONE,
            cursor: 0,
            motion: VirtualMotion::Dwell { until_tick: 0 },
            wants_route: false,
            errands: 0,
            arrivals: 0,
            direct: 0,
        }
    }
}

/// Steps the [`VirtualAgentStore`]'s agents on the fixed tick. An ECS resource.
#[derive(Debug)]
pub struct VirtualSim {
    config: VirtualSimConfig,
    near_period: u64,
    far_period: u64,
    /// Bucket `t % len` holds (slot, generation) of the agents due at tick `t`.
    wheel: Vec<Vec<(u32, u32)>>,
    last_tick: Option<u64>,
    added: Vec<(u32, u32)>,
    due: Vec<(u32, u32)>,
    outcomes: Vec<Outcome>,
    stats: VirtualStats,
}

impl Resource for VirtualSim {}

impl VirtualSim {
    pub fn new(config: VirtualSimConfig) -> Result<Self, PopulationError> {
        config.validate()?;
        let (near_period, far_period) = periods(&config);
        Ok(Self {
            config,
            near_period,
            far_period,
            wheel: vec![Vec::new(); far_period as usize + 1],
            last_tick: None,
            added: Vec::new(),
            due: Vec::new(),
            outcomes: Vec::new(),
            stats: VirtualStats::default(),
        })
    }

    pub fn config(&self) -> &VirtualSimConfig {
        &self.config
    }

    /// Ticks between steps of a near and of a far agent.
    pub fn periods(&self) -> (u64, u64) {
        (self.near_period, self.far_period)
    }

    /// The last tick it stepped, 0 before the first.
    pub(crate) fn tick(&self) -> u64 {
        self.last_tick.unwrap_or(0)
    }

    /// What the last step did.
    pub fn stats(&self) -> VirtualStats {
        self.stats
    }

    /// Steps the agents due at `tick`, and at every tick since the last step (at most one turn
    /// of the wheel: after a longer gap every agent is due once). A tick at or before the last
    /// one steps nothing. Agents inserted into `store` since the last step are first due
    /// within one near period. `sources` are the streaming sources (players, cameras) the
    /// bands are measured from. With `jobs`, the per-agent work runs in parallel; the result is
    /// the same at any worker count.
    pub fn step(
        &mut self,
        tick: u64,
        sources: &[WorldPos],
        store: &mut VirtualAgentStore,
        planner: &impl VirtualPlanner,
        router: &mut impl CoarseRouter,
        jobs: Option<&JobSystem>,
    ) {
        self.stats = VirtualStats::default();
        let len = self.wheel.len() as u64;

        // New agents, spread over the first near period by id.
        self.added.clear();
        store.drain_added(&mut self.added);
        for i in 0..self.added.len() {
            let (slot, generation) = self.added[i];
            let phase = mix64(store.id_at(slot).0) % self.near_period;
            let due = tick + 1 + phase;
            self.wheel[(due % len) as usize].push((slot, generation));
        }

        if self.last_tick.is_some_and(|last| tick <= last) {
            return;
        }
        let first = match self.last_tick {
            Some(last) if tick - last < len => last + 1,
            Some(_) => tick + 1 - len,
            None => tick,
        };
        self.last_tick = Some(tick);

        self.due.clear();
        for t in first..=tick {
            let bucket = &mut self.wheel[(t % len) as usize];
            for &(slot, generation) in bucket.iter() {
                if store.is_current(slot, generation) {
                    self.due.push((slot, generation));
                }
            }
            bucket.clear();
        }
        self.due
            .sort_unstable_by_key(|&(slot, _)| store.id_at(slot));

        // Parallel: each agent's next state from its own record.
        self.outcomes.clear();
        self.outcomes.resize(self.due.len(), Outcome::default());
        let ctx = StepCtx {
            tick,
            sources,
            config: &self.config,
            store,
            planner,
            due: &self.due,
        };
        let work = |offset: usize, part: &mut [Outcome]| {
            for (i, out) in part.iter_mut().enumerate() {
                *out = ctx.outcome(ctx.due[offset + i]);
            }
        };
        match jobs {
            Some(jobs) => jobs.parallel_chunks_mut(&mut self.outcomes, CHUNK, work),
            None => work(0, &mut self.outcomes),
        }

        // Serial, in id order: routes, writes and the next due tick.
        let mut routes_left = self.config.routes_per_tick;
        for i in 0..self.outcomes.len() {
            let mut o = self.outcomes[i];
            if o.live {
                self.stats.live += 1;
            } else {
                match o.band {
                    VirtualBand::Near => self.stats.stepped_near += 1,
                    VirtualBand::Far => self.stats.stepped_far += 1,
                }
                self.stats.errands += o.errands;
                self.stats.arrivals += o.arrivals;
                if o.wants_route && self.route_trip(tick, &mut o, store, router, &mut routes_left) {
                    o.direct -= 1;
                }
                self.stats.direct += o.direct;
                store.apply(o.slot, o.pos, o.activity, o.cursor, o.motion);
                if o.errands > 0 {
                    // That was for the trip it was sent on.
                    store.set_stops(o.slot, false);
                }
                store.set_band(o.slot, o.band);
            }
            let period = if o.live || o.band == VirtualBand::Far {
                self.far_period
            } else {
                self.near_period
            };
            let due = tick + period;
            self.wheel[(due % len) as usize].push((o.slot, o.generation));
        }
    }

    /// Gives a trip started this step a route, from the cache or built within the budget, and
    /// times the trip by it. False if it stays direct.
    fn route_trip(
        &mut self,
        tick: u64,
        o: &mut Outcome,
        store: &mut VirtualAgentStore,
        router: &mut impl CoarseRouter,
        routes_left: &mut u32,
    ) -> bool {
        let VirtualMotion::Travel {
            from,
            to,
            depart_tick,
            dwell_ticks,
            ..
        } = o.motion
        else {
            return false;
        };
        let kind = store.agent_at(o.slot).kind;
        let grid = *store.grid();
        let key = RouteKey {
            kind,
            from: SpawnTile::from_world(from, &grid),
            to: SpawnTile::from_world(to, &grid),
        };
        let cache = store.routes_mut();
        let route = match cache.find(&key) {
            Some(route) => route,
            None if *routes_left > 0 => {
                *routes_left -= 1;
                let Some(route) = cache.build(key, from, to, router) else {
                    return false;
                };
                self.stats.routes_built += 1;
                route
            }
            None => return false,
        };
        let duration = f64::from(cache.duration_s(route));
        let ticks = (duration * f64::from(self.config.tick_hz)).ceil().max(1.0) as u64;
        o.motion = VirtualMotion::Travel {
            from,
            to,
            depart_tick,
            arrive_tick: depart_tick + ticks,
            dwell_ticks,
            route: Some(route),
        };
        o.pos = store.motion_position(o.pos, o.motion, tick);
        self.stats.routed += 1;
        true
    }
}

struct StepCtx<'a, P> {
    tick: u64,
    sources: &'a [WorldPos],
    config: &'a VirtualSimConfig,
    store: &'a VirtualAgentStore,
    planner: &'a P,
    due: &'a [(u32, u32)],
}

impl<P: VirtualPlanner> StepCtx<'_, P> {
    fn outcome(&self, (slot, generation): (u32, u32)) -> Outcome {
        let agent = self.store.agent_at(slot);
        let mut o = Outcome {
            slot,
            generation,
            live: agent.tier != PopTier::Virtual,
            band: self.band_at(agent.pos),
            pos: agent.pos,
            activity: agent.activity,
            cursor: agent.cursor,
            motion: agent.motion,
            ..Outcome::default()
        };
        if o.live {
            return o;
        }
        let now = self.tick;
        let mut started = false;
        for _ in 0..MAX_CHANGES_PER_STEP {
            match o.motion {
                VirtualMotion::Dwell { until_tick } => {
                    if now < until_tick {
                        break;
                    }
                    let view = VirtualAgent {
                        pos: o.pos,
                        activity: o.activity,
                        cursor: o.cursor,
                        motion: o.motion,
                        ..agent
                    };
                    let mut rng = Rng::stream(agent.seed, StreamId(u64::from(o.cursor)));
                    let errand = self.planner.next_errand(&view, &mut rng);
                    o.cursor = o.cursor.wrapping_add(1);
                    o.errands += 1;
                    o.activity = errand.activity;
                    let dwell_ticks = self.config.dwell_ticks(errand.dwell_s);
                    let to = errand.destination;
                    if !finite(to) {
                        o.motion = VirtualMotion::Dwell {
                            until_tick: until_tick + dwell_ticks.max(1),
                        };
                        started = false;
                        continue;
                    }
                    let travel = self.config.direct_ticks(agent.kind, o.pos, to);
                    o.motion = VirtualMotion::Travel {
                        from: o.pos,
                        to,
                        depart_tick: until_tick,
                        arrive_tick: until_tick + travel,
                        dwell_ticks,
                        route: None,
                    };
                    o.direct += 1;
                    started = true;
                }
                VirtualMotion::Travel {
                    to,
                    arrive_tick,
                    dwell_ticks,
                    ..
                } => {
                    if now < arrive_tick {
                        break;
                    }
                    o.pos = to;
                    o.motion = VirtualMotion::Dwell {
                        until_tick: arrive_tick + dwell_ticks,
                    };
                    o.arrivals += 1;
                    started = false;
                }
            }
        }
        if matches!(o.motion, VirtualMotion::Travel { .. }) {
            o.pos = self.store.motion_position(o.pos, o.motion, now);
        }
        o.wants_route = started && o.band == VirtualBand::Near;
        o
    }

    fn band_at(&self, pos: WorldPos) -> VirtualBand {
        let r2 = self.config.near_radius_m * self.config.near_radius_m;
        let near = self.sources.iter().any(|s| {
            let dx = s.0.x - pos.0.x;
            let dz = s.0.z - pos.0.z;
            dx * dx + dz * dz <= r2
        });
        if near {
            VirtualBand::Near
        } else {
            VirtualBand::Far
        }
    }
}

fn dwell_s(s: f32) -> f64 {
    if s.is_finite() {
        f64::from(s.clamp(0.0, MAX_DWELL_S))
    } else {
        f64::from(MAX_DWELL_S)
    }
}

fn finite(p: WorldPos) -> bool {
    p.0.x.is_finite() && p.0.y.is_finite() && p.0.z.is_finite()
}

fn periods(config: &VirtualSimConfig) -> (u64, u64) {
    let tick = f64::from(config.tick_hz);
    let near = (tick / f64::from(config.near_hz)).round().max(1.0) as u64;
    let far = ((tick / f64::from(config.far_hz)).round() as u64).max(near);
    (near, far)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_refuses_bad_rates() {
        let ok = VirtualSimConfig::default();
        assert!(VirtualSim::new(ok).is_ok());
        let cases = [
            VirtualSimConfig { tick_hz: 0, ..ok },
            VirtualSimConfig { near_hz: 0.0, ..ok },
            VirtualSimConfig {
                near_hz: f32::NAN,
                ..ok
            },
            VirtualSimConfig {
                near_hz: 120.0,
                ..ok
            },
            VirtualSimConfig { far_hz: -1.0, ..ok },
            VirtualSimConfig { far_hz: 2.0, ..ok },
            VirtualSimConfig {
                near_radius_m: f64::INFINITY,
                ..ok
            },
            VirtualSimConfig {
                walk_speed_mps: 0.0,
                ..ok
            },
            VirtualSimConfig {
                drive_speed_mps: f32::NAN,
                ..ok
            },
            VirtualSimConfig {
                detour_factor: 0.5,
                ..ok
            },
        ];
        for c in cases {
            assert!(VirtualSim::new(c).is_err(), "{c:?}");
        }
    }

    #[test]
    fn periods_follow_the_rates() {
        let sim = VirtualSim::new(VirtualSimConfig::default()).unwrap();
        assert_eq!(sim.periods(), (60, 600));
        assert_eq!(sim.wheel.len(), 601);
        let fast = VirtualSim::new(VirtualSimConfig {
            tick_hz: 30,
            near_hz: 30.0,
            far_hz: 0.25,
            ..VirtualSimConfig::default()
        })
        .unwrap();
        assert_eq!(fast.periods(), (1, 120));
        // A far rate that rounds to the near period stays at it.
        let same = VirtualSim::new(VirtualSimConfig {
            near_hz: 1.0,
            far_hz: 0.999,
            ..VirtualSimConfig::default()
        })
        .unwrap();
        assert_eq!(same.periods(), (60, 60));
    }
}
