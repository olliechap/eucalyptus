//! Fidelity tiers (module spec, What to build 5 and 6, "Fidelity tiers"; POP-04): which tier an
//! agent should be in, with hysteresis, and the plan of promotions, tier changes and demotions
//! for one tick. Pure: it reads the store and the live agents and changes nothing.

use euc_math::{det, Vec3, WorldPos};
use euc_world::CellId;

use crate::{AgentId, PopTier, PopulationError, TrafficVehicles, VirtualAgentStore};

/// The spec's margin around a camera's field of view: spawns stay out of the view expanded by
/// 10° (Density and spawning).
pub const VIEW_MARGIN_RAD: f32 = 10.0 * std::f32::consts::PI / 180.0;

/// How long before a moving source is somewhere members come alive there, in s. The default of
/// `world.lookahead_s`, so the streets are loaded.
const LOOK_AHEAD_S: f32 = 4.0;
/// From this speed, members come and go further off in front of a source than behind it.
const FAST_MPS: f32 = 15.0;

/// Where each live tier ends, on the ground plane from the nearest source.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TierDistances {
    /// `pop.tier_distances_m.active`.
    pub active_m: f64,
    /// `pop.tier_distances_m.reduced`.
    pub reduced_m: f64,
    /// `pop.tier_distances_m.minimal`: beyond it, agents are virtual.
    pub minimal_m: f64,
}

impl Default for TierDistances {
    fn default() -> Self {
        Self {
            active_m: 50.0,
            reduced_m: 150.0,
            minimal_m: 400.0,
        }
    }
}

/// How agents move between tiers. The defaults are the module spec's.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TierRules {
    pub distances: TierDistances,
    /// A move to a lower tier waits until the distance passes the threshold by this share
    /// (0.2: the spec's 20 % band).
    pub band: f64,
    /// Ticks an agent stays in a tier before it may change again (the spec's 2 s).
    pub dwell_ticks: u64,
    /// `pop.min_spawn_dist_m.on_foot`: no promotion closer than this to any source.
    pub min_spawn_m: f64,
    /// `pop.min_spawn_dist_m.vehicle`: as `min_spawn_m`, in front of a source at 15 m/s or more.
    pub min_spawn_ahead_m: f64,
    /// `pop.spawns_per_tick`.
    pub spawns_per_tick: u32,
    /// `pop.despawns_per_tick`.
    pub despawns_per_tick: u32,
}

impl Default for TierRules {
    fn default() -> Self {
        Self {
            distances: TierDistances::default(),
            band: 0.2,
            dwell_ticks: 120,
            min_spawn_m: 25.0,
            min_spawn_ahead_m: 80.0,
            spawns_per_tick: 40,
            despawns_per_tick: 60,
        }
    }
}

impl TierRules {
    pub fn validate(&self) -> Result<(), PopulationError> {
        let d = &self.distances;
        let ok = [
            d.active_m,
            d.reduced_m,
            d.minimal_m,
            self.band,
            self.min_spawn_m,
            self.min_spawn_ahead_m,
        ]
        .iter()
        .all(|v| v.is_finite() && *v >= 0.0);
        if !ok {
            return Err(PopulationError::Invalid(
                "tier distances, band and spawn distances must be finite and not negative".into(),
            ));
        }
        if !(d.active_m < d.reduced_m && d.reduced_m < d.minimal_m) {
            return Err(PopulationError::Invalid(format!(
                "tier distances must rise: active {} < reduced {} < minimal {}",
                d.active_m, d.reduced_m, d.minimal_m
            )));
        }
        if self.band > 1.0 {
            return Err(PopulationError::Invalid(format!(
                "tier band {} is above 1",
                self.band
            )));
        }
        if self.spawns_per_tick == 0 || self.despawns_per_tick == 0 {
            return Err(PopulationError::Invalid(
                "spawns and despawns per tick must be at least 1".into(),
            ));
        }
        Ok(())
    }

    /// The tier the distance gives, with every threshold scaled by `scale`.
    fn tier_at(&self, distance: f64, scale: f64) -> PopTier {
        let d = &self.distances;
        if distance < d.active_m * scale {
            PopTier::Active
        } else if distance < d.reduced_m * scale {
            PopTier::Reduced
        } else if distance < d.minimal_m * scale {
            PopTier::Minimal
        } else {
            PopTier::Virtual
        }
    }
}

/// A view: everything within `half_angle_rad` of `forward` and within `range_m` of the source.
/// A cheap stand-in for a frustum test; what a building hides counts as seen (POP-18).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewCone {
    pub forward: Vec3,
    pub half_angle_rad: f32,
    pub range_m: f64,
}

impl ViewCone {
    /// A camera's cone: half its horizontal field of view plus [`VIEW_MARGIN_RAD`].
    pub fn from_fov(forward: Vec3, horizontal_fov_rad: f32, range_m: f64) -> Self {
        Self {
            forward,
            half_angle_rad: horizontal_fov_rad * 0.5 + VIEW_MARGIN_RAD,
            range_m,
        }
    }

    /// Whether `pos` is in the cone from `eye`. The eye's own point counts as seen; a cone
    /// with no direction or a non-finite field sees everything within range. The edge is
    /// `det::cos(half_angle_rad)` (POP-12), so in strict mode the same points are seen on every
    /// platform; outside it that is the platform's `cos`, as before.
    pub fn sees(&self, eye: WorldPos, pos: WorldPos) -> bool {
        let v = pos.relative_to(eye);
        let dist = eye.distance(pos);
        // NaN distances fail this too.
        let in_range = dist <= self.range_m;
        if !in_range {
            return false;
        }
        let f = self.forward.normalize_or_zero();
        if dist == 0.0 || f == Vec3::ZERO || !self.half_angle_rad.is_finite() {
            return true;
        }
        if self.half_angle_rad >= std::f32::consts::PI {
            return true;
        }
        let cos = v.normalize_or_zero().dot(f);
        cos >= det::cos(self.half_angle_rad)
    }
}

/// A place tiers are measured from: a player, a camera, a cluster of players on a server.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TierSource {
    pub pos: WorldPos,
    /// What it sees; none for a source with no view (a server's cluster centre).
    pub view: Option<ViewCone>,
    /// How it moves. Members come alive round where it will be in 4 s too. Zero for one that
    /// stands.
    pub velocity_mps: Vec3,
}

impl TierSource {
    fn sees(&self, pos: WorldPos) -> bool {
        self.view.is_some_and(|v| v.sees(self.pos, pos))
    }

    /// Its velocity over the ground; zero for one that is not a number.
    pub(crate) fn ground_velocity(&self) -> Vec3 {
        let v = self.velocity_mps;
        if v.x.is_finite() && v.z.is_finite() {
            Vec3::new(v.x, 0.0, v.z)
        } else {
            Vec3::ZERO
        }
    }

    /// Where it will be in [`LOOK_AHEAD_S`], at most `minimal_m` off. None for one that stands.
    pub(crate) fn ahead(&self, rules: &TierRules) -> Option<WorldPos> {
        let way = self.ground_velocity() * LOOK_AHEAD_S;
        let length = way.length();
        let longest = rules.distances.minimal_m as f32;
        (length > 0.0).then(|| self.pos.offset(way * (longest / length).min(1.0)))
    }

    /// Where it is, and where it will be.
    pub(crate) fn places(&self, rules: &TierRules) -> impl Iterator<Item = WorldPos> {
        [Some(self.pos), self.ahead(rules)].into_iter().flatten()
    }
}

/// The tier for an agent `distance` metres from the nearest source, now in `current`: a higher
/// tier at its threshold, a lower one only past the threshold × (1 + band). In view, one tier
/// higher than that, so never virtual.
pub fn tier_for(distance: f64, current: PopTier, visible: bool, rules: &TierRules) -> PopTier {
    let raw = rules.tier_at(distance, 1.0);
    let tier = if raw < current {
        raw
    } else {
        rules.tier_at(distance, 1.0 + rules.band).max(current)
    };
    if visible {
        match tier {
            PopTier::Virtual => PopTier::Minimal,
            PopTier::Minimal => PopTier::Reduced,
            PopTier::Reduced | PopTier::Active => PopTier::Active,
        }
    } else {
        tier
    }
}

/// A live agent as the planner reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LiveView {
    pub id: AgentId,
    pub pos: WorldPos,
    pub tier: PopTier,
    /// The tick of its last tier change.
    pub since_tick: u64,
}

/// One change of tier.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TierChange {
    pub id: AgentId,
    pub from: PopTier,
    pub to: PopTier,
    pub pos: WorldPos,
    /// Ground distance to the nearest source.
    pub distance_m: f64,
    /// Whether some source sees it.
    pub visible: bool,
}

/// What should change this tick.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TierPlan {
    /// Virtual to live, nearest first, at most `spawns_per_tick`.
    pub promote: Vec<TierChange>,
    /// Between live tiers, in id order.
    pub retier: Vec<TierChange>,
    /// Live to virtual, farthest first, at most `despawns_per_tick`.
    pub demote: Vec<TierChange>,
    /// Live agents whose tier would drop to virtual but that a source sees.
    pub held_in_view: u32,
    /// Promotions and demotions the caps held back to a later tick.
    pub deferred: u32,
    /// Live agents in view, by id (for `last_seen_tick`).
    pub seen: Vec<AgentId>,
}

/// Plans tier changes; keeps its vectors from tick to tick.
#[derive(Clone, Debug, Default)]
pub struct TierPlanner {
    plan: TierPlan,
    cells: Vec<CellId>,
    candidates: Vec<AgentId>,
    /// Traffic that would come alive, nearest first.
    traffic: Vec<TierChange>,
}

impl TierPlanner {
    pub fn new() -> Self {
        Self::default()
    }

    /// The plan for `tick`. `live` are the agents in a live tier, in any order.
    pub fn plan(
        &mut self,
        tick: u64,
        sources: &[TierSource],
        rules: &TierRules,
        store: &VirtualAgentStore,
        live: &[LiveView],
    ) -> &TierPlan {
        self.plan_with_traffic(tick, sources, rules, store, live, None)
            .0
    }

    /// [`Self::plan`] with traffic: its cars that are leaving go back as soon as no source sees
    /// either end of them and both are `min_spawn_m` off. The virtual agents that are traffic are
    /// not in the plan's promotions; they come beside it, nearest first and with no cap.
    pub(crate) fn plan_with_traffic(
        &mut self,
        tick: u64,
        sources: &[TierSource],
        rules: &TierRules,
        store: &VirtualAgentStore,
        live: &[LiveView],
        traffic: Option<&TrafficVehicles>,
    ) -> (&TierPlan, &[TierChange]) {
        self.traffic.clear();
        let leaving = traffic.map_or(Vec::new(), TrafficVehicles::leaving);
        let plan = &mut self.plan;
        plan.promote.clear();
        plan.retier.clear();
        plan.demote.clear();
        plan.seen.clear();
        plan.held_in_view = 0;
        plan.deferred = 0;
        let dwelled = |since: u64| tick.saturating_sub(since) >= rules.dwell_ticks;

        // Live agents.
        for l in live {
            let distance = nearest(sources, rules, l.pos);
            let visible = sources.iter().any(|s| s.sees(l.pos));
            if visible {
                plan.seen.push(l.id);
            }
            let leaves = leaving
                .binary_search_by_key(&l.id, |(id, _)| *id)
                .is_ok_and(|at| {
                    [l.pos, leaving[at].1]
                        .iter()
                        .all(|p| unseen(sources, rules, *p))
                });
            let to = if leaves {
                PopTier::Virtual
            } else {
                tier_for(distance, l.tier, visible, rules)
            };
            if visible && tier_for(distance, l.tier, false, rules) == PopTier::Virtual {
                plan.held_in_view += 1;
            }
            if to == l.tier || !(leaves || dwelled(l.since_tick)) {
                continue;
            }
            let change = TierChange {
                id: l.id,
                from: l.tier,
                to,
                pos: l.pos,
                distance_m: distance,
                visible,
            };
            if to == PopTier::Virtual {
                plan.demote.push(change);
            } else {
                plan.retier.push(change);
            }
        }
        plan.seen.sort_unstable();
        plan.retier.sort_unstable_by_key(|c| c.id);
        plan.demote
            .sort_by(|a, b| b.distance_m.total_cmp(&a.distance_m).then(a.id.cmp(&b.id)));
        let cap = rules.despawns_per_tick as usize;
        if plan.demote.len() > cap {
            plan.deferred += (plan.demote.len() - cap) as u32;
            plan.demote.truncate(cap);
        }

        // Virtual agents in the cells around each source, and around where it will be.
        let grid = *store.grid();
        let reach = rules.distances.minimal_m + grid.leaf_size_m;
        self.cells.clear();
        for at in sources.iter().flat_map(|s| s.places(rules)) {
            if !finite(at) {
                continue;
            }
            let lo = CellId::from_world(
                WorldPos(euc_math::DVec3::new(at.0.x - reach, 0.0, at.0.z - reach)),
                0,
                &grid,
            );
            let hi = CellId::from_world(
                WorldPos(euc_math::DVec3::new(at.0.x + reach, 0.0, at.0.z + reach)),
                0,
                &grid,
            );
            for y in lo.y()..=hi.y() {
                for x in lo.x()..=hi.x() {
                    if let Some(cell) = CellId::new(0, x, y, 0) {
                        self.cells.push(cell);
                    }
                }
            }
        }
        self.cells.sort_unstable();
        self.cells.dedup();
        self.candidates.clear();
        for &cell in &self.cells {
            self.candidates.extend(store.in_cell(cell));
        }
        self.candidates.sort_unstable();
        for &id in &self.candidates {
            let Some(agent) = store.get(id) else {
                continue;
            };
            if agent.tier != PopTier::Virtual {
                continue;
            }
            let Some(pos) = store.position_at(id, tick) else {
                continue;
            };
            let distance = nearest(sources, rules, pos);
            let to = tier_for(distance, PopTier::Virtual, false, rules);
            if to == PopTier::Virtual
                || !unseen(sources, rules, pos)
                || !store.tier_since(id).is_none_or(dwelled)
            {
                continue;
            }
            let list = if traffic.is_some_and(|t| t.drives(&agent)) {
                &mut self.traffic
            } else {
                &mut plan.promote
            };
            list.push(TierChange {
                id,
                from: PopTier::Virtual,
                to,
                pos,
                distance_m: distance,
                visible: false,
            });
        }
        for list in [&mut plan.promote, &mut self.traffic] {
            list.sort_by(|a, b| a.distance_m.total_cmp(&b.distance_m).then(a.id.cmp(&b.id)));
        }
        let cap = rules.spawns_per_tick as usize;
        if plan.promote.len() > cap {
            plan.deferred += (plan.promote.len() - cap) as u32;
            plan.promote.truncate(cap);
        }
        (&self.plan, &self.traffic)
    }
}

/// Whether an agent may appear or go at `pos`: no source sees it, and it is `min_spawn_m` off
/// each, or `min_spawn_ahead_m` in front of a fast one.
pub(crate) fn unseen(sources: &[TierSource], rules: &TierRules, pos: WorldPos) -> bool {
    sources.iter().all(|s| {
        let v = s.ground_velocity();
        let in_front = v.length() >= FAST_MPS && v.dot(pos.relative_to(s.pos)) > 0.0;
        let least_m = if in_front {
            rules.min_spawn_ahead_m.max(rules.min_spawn_m)
        } else {
            rules.min_spawn_m
        };
        // A source that is nowhere keeps nobody off.
        let near = ground_m(s.pos, pos) < least_m;
        !near && !s.sees(pos)
    })
}

/// Ground distance to the nearest source with a finite position; infinite with none. An agent
/// near where a source will be counts as near enough to be Minimal, and never as nearer.
pub(crate) fn nearest(sources: &[TierSource], rules: &TierRules, pos: WorldPos) -> f64 {
    let d = &rules.distances;
    // Past the band too, or a Reduced agent would stay so; but short of virtual.
    let minimal_from_m = (d.reduced_m * (1.0 + rules.band)).min((d.reduced_m + d.minimal_m) / 2.0);
    let mut best = f64::INFINITY;
    for s in sources {
        let ahead = s.ahead(rules);
        let to_ahead = ahead.map(|at| ground_m(at, pos).max(minimal_from_m));
        for m in [Some(ground_m(s.pos, pos)), to_ahead].into_iter().flatten() {
            if m < best {
                best = m;
            }
        }
    }
    best
}

fn ground_m(a: WorldPos, b: WorldPos) -> f64 {
    let (dx, dz) = (a.0.x - b.0.x, a.0.z - b.0.z);
    (dx * dx + dz * dz).sqrt()
}

fn finite(p: WorldPos) -> bool {
    p.0.x.is_finite() && p.0.y.is_finite() && p.0.z.is_finite()
}

#[cfg(test)]
mod tests {
    use euc_math::DVec3;

    use super::*;

    fn at(x: f64, z: f64) -> WorldPos {
        WorldPos(DVec3::new(x, 0.0, z))
    }

    #[test]
    fn tier_follows_distance_with_a_band() {
        let r = TierRules::default();
        use PopTier::*;
        // Up at the threshold.
        assert_eq!(tier_for(399.0, Virtual, false, &r), Minimal);
        assert_eq!(tier_for(149.0, Minimal, false, &r), Reduced);
        assert_eq!(tier_for(10.0, Virtual, false, &r), Active);
        // Down only past threshold × 1.2.
        assert_eq!(tier_for(55.0, Active, false, &r), Active);
        assert_eq!(tier_for(61.0, Active, false, &r), Reduced);
        assert_eq!(tier_for(470.0, Minimal, false, &r), Minimal);
        assert_eq!(tier_for(481.0, Minimal, false, &r), Virtual);
        assert_eq!(tier_for(481.0, Active, false, &r), Virtual);
        assert_eq!(tier_for(170.0, Active, false, &r), Reduced);
        assert_eq!(tier_for(f64::INFINITY, Reduced, false, &r), Virtual);
    }

    #[test]
    fn in_view_is_one_tier_higher() {
        let r = TierRules::default();
        use PopTier::*;
        assert_eq!(tier_for(10_000.0, Minimal, true, &r), Minimal);
        assert_eq!(tier_for(300.0, Minimal, true, &r), Reduced);
        assert_eq!(tier_for(100.0, Reduced, true, &r), Active);
        assert_eq!(tier_for(10.0, Active, true, &r), Active);
    }

    #[test]
    fn a_moving_source_reaches_ahead() {
        let r = TierRules::default();
        let mut store = VirtualAgentStore::new(euc_world::GridDesc::default());
        for (id, x) in [(1, 480.0), (2, -480.0), (3, 1_000.0)] {
            let agent = crate::VirtualAgent::new(
                AgentId(id),
                crate::AgentKind::Vehicle,
                crate::ArchetypeId(1),
                1,
                at(x, 0.0),
                crate::ActivityRef(1),
                u64::MAX,
            );
            store.insert(agent).unwrap();
        }
        let going = |mps: f32| TierSource {
            pos: at(0.0, 0.0),
            view: None,
            velocity_mps: Vec3::X * mps,
        };
        let comes = |source: TierSource| -> Vec<(u64, PopTier)> {
            let mut planner = TierPlanner::new();
            let plan = planner.plan(1_000, &[source], &r, &store, &[]);
            plan.promote.iter().map(|c| (c.id.0, c.to)).collect()
        };
        assert_eq!(comes(going(0.0)), []);
        assert_eq!(comes(going(33.0)), [(1, PopTier::Minimal)]);
        assert_eq!(comes(going(f32::NAN)), []);
        // It stays, Minimal: also one that was Reduced, far from where the source is.
        for (x, was, is) in [
            (480.0, PopTier::Minimal, None),
            (520.0, PopTier::Minimal, None),
            (300.0, PopTier::Reduced, Some(PopTier::Minimal)),
        ] {
            let live = LiveView {
                id: AgentId(9),
                pos: at(x, 0.0),
                tier: was,
                since_tick: 0,
            };
            let mut planner = TierPlanner::new();
            let plan = planner.plan(1_000, &[going(33.0)], &r, &store, &[live]);
            assert!(plan.demote.is_empty(), "{x}");
            assert_eq!(plan.retier.first().map(|c| c.to), is, "{x}");
        }
        assert_eq!(going(300.0).ahead(&r), Some(at(400.0, 0.0)));
        assert_eq!(going(0.0).ahead(&r), None);

        // How far off it must be, in front and behind.
        let hidden = |mps, x| unseen(&[going(mps)], &r, at(x, 0.0));
        assert!(!hidden(33.0, 60.0) && hidden(33.0, 81.0) && hidden(33.0, -60.0));
        assert!(hidden(14.0, 60.0) && hidden(14.0, -60.0) && !hidden(14.0, 24.0));
    }

    #[test]
    fn rules_refuse_bad_values() {
        let ok = TierRules::default();
        assert!(ok.validate().is_ok());
        let d = ok.distances;
        for bad in [
            TierRules {
                distances: TierDistances {
                    active_m: 200.0,
                    ..d
                },
                ..ok
            },
            TierRules {
                distances: TierDistances {
                    minimal_m: f64::NAN,
                    ..d
                },
                ..ok
            },
            TierRules { band: -0.1, ..ok },
            TierRules { band: 2.0, ..ok },
            TierRules {
                min_spawn_m: f64::INFINITY,
                ..ok
            },
            TierRules {
                min_spawn_ahead_m: -1.0,
                ..ok
            },
            TierRules {
                spawns_per_tick: 0,
                ..ok
            },
            TierRules {
                despawns_per_tick: 0,
                ..ok
            },
        ] {
            assert!(bad.validate().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn view_cones_see_inside_their_angle_and_range() {
        let cone = ViewCone::from_fov(Vec3::new(1.0, 0.0, 0.0), 90f32.to_radians(), 500.0);
        let eye = at(0.0, 0.0);
        // 45° + 10° each side.
        assert!(cone.sees(eye, at(100.0, 0.0)));
        assert!(cone.sees(eye, at(100.0, 140.0))); // 54.5°
        assert!(!cone.sees(eye, at(100.0, 150.0))); // 56.3°
        assert!(!cone.sees(eye, at(-100.0, 0.0)));
        assert!(!cone.sees(eye, at(600.0, 0.0)));
        assert!(!cone.sees(eye, at(f64::NAN, 0.0)));
        assert!(cone.sees(eye, eye));
        let all = ViewCone {
            forward: Vec3::ZERO,
            half_angle_rad: 0.1,
            range_m: 50.0,
        };
        assert!(all.sees(eye, at(-30.0, 0.0)));
    }
}
