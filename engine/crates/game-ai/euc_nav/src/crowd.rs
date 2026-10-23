//! Crowd simulation: agents follow path corridors, avoid each other with ORCA (optimal
//! reciprocal collision avoidance, van den Berg et al. 2011) and avoid navmesh walls, and
//! stay on the mesh by moving along its surface. Off-mesh links are traversed as timed moves.
//!
//! Runs single-threaded in agent order, so the same inputs give the same positions.

use std::collections::BTreeMap;

use euc_math::{Vec2, Vec3, WorldPos};

use crate::geom::{closest_on_segment, dist_xz};
use crate::{
    CorridorEvent, LinkId, NavError, NavLayer, NavLinkKind, NavMesh, NavSettings, PathCorridor,
    PathFailure, PathGoal, PathPoll, PathPriority, PathQuery, PathRequests, PathStatus, PathTicket,
    PolyRef, QueryFilter, WaypointKind, DEFAULT_EXTENTS,
};

/// How much avoidance an agent gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum CrowdLod {
    /// ORCA against up to the configured neighbour count.
    #[default]
    Full,
    /// ORCA against up to 4 neighbours.
    Reduced,
    /// Pushes apart from overlapping neighbours only.
    SeparationOnly,
    /// No avoidance.
    None,
}

/// What an agent steers towards.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum MoveTarget {
    #[default]
    None,
    /// Plan a path to the point through [`PathRequests`] and follow it, re-planning as needed.
    Point(WorldPos),
    /// Follow the result of a query the caller made.
    FollowPath(PathTicket),
    /// Steer straight at the point, staying on the mesh.
    Direct(WorldPos),
    Stop,
}

/// What an agent is doing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AgentState {
    Idle,
    WaitingForPath,
    Walking,
    OnLink {
        link: LinkId,
        kind: NavLinkKind,
    },
    Arrived,
    /// The last path request failed; it is retried after the re-plan interval.
    Failed(PathFailure),
}

/// Handle of a crowd agent.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct CrowdAgentId(pub u32);

/// Per-agent settings, the fields of the spec's `Crowd` component.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrowdAgentParams {
    pub layer: NavLayer,
    pub radius_m: f32,
    pub height_m: f32,
    pub max_speed_mps: f32,
    pub max_accel_mps2: f32,
    /// Higher is yielded to.
    pub avoidance_priority: u8,
    pub lod: CrowdLod,
    pub filter: QueryFilter,
    pub path_priority: PathPriority,
    /// Distance from the goal that counts as arrived.
    pub arrive_radius_m: f32,
}

impl Default for CrowdAgentParams {
    fn default() -> Self {
        Self {
            layer: NavLayer(0),
            radius_m: 0.4,
            height_m: 1.8,
            max_speed_mps: 3.5,
            max_accel_mps2: 10.0,
            avoidance_priority: 0,
            lod: CrowdLod::Full,
            filter: QueryFilter::default(),
            path_priority: PathPriority::Ambient,
            arrive_radius_m: 0.3,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct LinkTravel {
    link: LinkId,
    from: WorldPos,
    to: WorldPos,
    t: f32,
    duration: f32,
}

/// An agent in the crowd.
#[derive(Clone, Debug, PartialEq)]
pub struct CrowdAgent {
    params: CrowdAgentParams,
    pos: WorldPos,
    poly: Option<PolyRef>,
    vel: Vec3,
    pref_vel: Vec3,
    target: MoveTarget,
    replan: bool,
    partial: bool,
    corridor: Option<PathCorridor>,
    ticket: Option<PathTicket>,
    state: AgentState,
    travel: Option<LinkTravel>,
    retry_s: f32,
    walls: Vec<(Vec3, Vec3)>,
    walls_at: Option<WorldPos>,
    ticks: u32,
    arrived_sent: bool,
    /// Distance to the next corner; nearer agents go first through narrow places.
    corner_dist: f32,
    repairs: u32,
}

impl CrowdAgent {
    pub fn params(&self) -> &CrowdAgentParams {
        &self.params
    }

    /// Times its corridor was mended in place after the tiles under it changed.
    pub fn repairs(&self) -> u32 {
        self.repairs
    }

    pub fn position(&self) -> WorldPos {
        self.pos
    }

    /// The polygon the agent stands on.
    pub fn poly(&self) -> Option<PolyRef> {
        self.poly
    }

    /// The velocity the crowd moved the agent with last tick.
    pub fn velocity(&self) -> Vec3 {
        self.vel
    }

    /// The output `CharacterMovement` reads: the collision-free velocity for this tick.
    pub fn desired_velocity(&self) -> Vec3 {
        self.vel
    }

    /// The velocity the agent wanted before avoidance.
    pub fn preferred_velocity(&self) -> Vec3 {
        self.pref_vel
    }

    pub fn state(&self) -> AgentState {
        self.state
    }

    pub fn target(&self) -> MoveTarget {
        self.target
    }

    pub fn corridor(&self) -> Option<&PathCorridor> {
        self.corridor.as_ref()
    }
}

/// Things that happened during an update, for gameplay and brains.
#[derive(Clone, Debug, PartialEq)]
pub enum CrowdEvent {
    PathReady {
        agent: CrowdAgentId,
        partial: bool,
    },
    PathFailed {
        agent: CrowdAgentId,
        failure: PathFailure,
    },
    Arrived {
        agent: CrowdAgentId,
    },
    /// The agent started a link; play `anim_tag` if there is one.
    LinkStarted {
        agent: CrowdAgentId,
        link: LinkId,
        kind: NavLinkKind,
        anim_tag: Option<String>,
    },
    LinkFinished {
        agent: CrowdAgentId,
        link: LinkId,
    },
}

/// Crowd-wide settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CrowdConfig {
    /// Neighbours each agent avoids at full LOD (`nav.orca_max_neighbours`).
    pub max_neighbours: usize,
    /// Agents farther than this are ignored.
    pub neighbour_range_m: f32,
    /// ORCA look-ahead against agents.
    pub time_horizon_s: f32,
    /// ORCA look-ahead against walls.
    pub obstacle_horizon_s: f32,
    /// Neighbour grid cell size.
    pub grid_cell_m: f32,
    /// Half-extents for snapping agents and goals.
    pub path_extents: Vec3,
    /// Wait before re-planning a failed or partial path.
    pub replan_interval_s: f32,
    /// Distances from the nearest viewer out to which [`Crowd::assign_lods`] gives full,
    /// reduced and separation-only avoidance (`nav.crowd_lod_distances.*`); beyond the last,
    /// none.
    pub lod_distances_m: [f32; 3],
}

impl Default for CrowdConfig {
    fn default() -> Self {
        Self {
            max_neighbours: 10,
            neighbour_range_m: 6.0,
            time_horizon_s: 2.0,
            obstacle_horizon_s: 0.5,
            grid_cell_m: 4.0,
            path_extents: DEFAULT_EXTENTS,
            replan_interval_s: 1.0,
            lod_distances_m: [40.0, 120.0, 300.0],
        }
    }
}

impl CrowdConfig {
    /// The defaults with navigation's settings applied.
    pub fn from_settings(settings: &NavSettings) -> Self {
        Self {
            max_neighbours: settings.orca_max_neighbours.clamp(1, 32) as usize,
            lod_distances_m: settings.crowd_lod_distances_m,
            ..Self::default()
        }
    }
}

/// The crowd: agents, their corridors and their avoidance.
#[derive(Clone, Debug, Default)]
pub struct Crowd {
    config: CrowdConfig,
    agents: Vec<Option<CrowdAgent>>,
    events: Vec<CrowdEvent>,
}

#[derive(Clone, Copy, Debug)]
struct Line {
    point: Vec2,
    dir: Vec2,
}

fn det(a: Vec2, b: Vec2) -> f32 {
    a.x * b.y - a.y * b.x
}

fn xz(v: Vec3) -> Vec2 {
    Vec2::new(v.x, v.z)
}

const RVO_EPS: f32 = 1e-5;

fn lp1(lines: &[Line], n: usize, radius: f32, opt: Vec2, dir_opt: bool, result: &mut Vec2) -> bool {
    let line = lines[n];
    let dot = line.point.dot(line.dir);
    let disc = dot * dot + radius * radius - line.point.dot(line.point);
    if disc < 0.0 {
        return false;
    }
    let s = disc.sqrt();
    let (mut t_left, mut t_right) = (-dot - s, -dot + s);
    for other in &lines[..n] {
        let denom = det(line.dir, other.dir);
        let numer = det(other.dir, line.point - other.point);
        if denom.abs() <= RVO_EPS {
            if numer < 0.0 {
                return false;
            }
            continue;
        }
        let t = numer / denom;
        if denom >= 0.0 {
            t_right = t_right.min(t);
        } else {
            t_left = t_left.max(t);
        }
        if t_left > t_right {
            return false;
        }
    }
    *result = if dir_opt {
        if opt.dot(line.dir) > 0.0 {
            line.point + line.dir * t_right
        } else {
            line.point + line.dir * t_left
        }
    } else {
        let t = line.dir.dot(opt - line.point);
        line.point + line.dir * t.clamp(t_left, t_right)
    };
    true
}

fn lp2(lines: &[Line], radius: f32, opt: Vec2, dir_opt: bool, result: &mut Vec2) -> usize {
    *result = if dir_opt {
        opt * radius
    } else if opt.dot(opt) > radius * radius {
        opt.normalize_or_zero() * radius
    } else {
        opt
    };
    for i in 0..lines.len() {
        if det(lines[i].dir, lines[i].point - *result) > 0.0 {
            let keep = *result;
            if !lp1(lines, i, radius, opt, dir_opt, result) {
                *result = keep;
                return i;
            }
        }
    }
    lines.len()
}

fn lp3(lines: &[Line], obstacles: usize, begin: usize, radius: f32, result: &mut Vec2) {
    let mut distance = 0.0f32;
    let mut proj: Vec<Line> = Vec::with_capacity(lines.len());
    for i in begin..lines.len() {
        if det(lines[i].dir, lines[i].point - *result) > distance {
            proj.clear();
            proj.extend_from_slice(&lines[..obstacles.min(i)]);
            for j in obstacles..i {
                let d = det(lines[i].dir, lines[j].dir);
                let point = if d.abs() <= RVO_EPS {
                    if lines[i].dir.dot(lines[j].dir) > 0.0 {
                        continue;
                    }
                    (lines[i].point + lines[j].point) * 0.5
                } else {
                    lines[i].point
                        + lines[i].dir * (det(lines[j].dir, lines[i].point - lines[j].point) / d)
                };
                proj.push(Line {
                    point,
                    dir: (lines[j].dir - lines[i].dir).normalize_or_zero(),
                });
            }
            let keep = *result;
            let opt = Vec2::new(-lines[i].dir.y, lines[i].dir.x);
            if lp2(&proj, radius, opt, true, result) < proj.len() {
                *result = keep;
            }
            distance = det(lines[i].dir, lines[i].point - *result);
        }
    }
}

struct Snapshot {
    pos: WorldPos,
    vel: Vec2,
    radius: f32,
    priority: u8,
    corner_dist: f32,
    active: bool,
}

impl Crowd {
    pub fn new(config: CrowdConfig) -> Self {
        Self {
            config,
            agents: Vec::new(),
            events: Vec::new(),
        }
    }

    pub fn config(&self) -> &CrowdConfig {
        &self.config
    }

    /// Adds an agent at `pos`, snapped to the mesh.
    pub fn add_agent(
        &mut self,
        mesh: &NavMesh,
        pos: WorldPos,
        params: CrowdAgentParams,
    ) -> Result<CrowdAgentId, NavError> {
        let (poly, snapped) = mesh
            .nearest_poly(params.layer, pos, self.config.path_extents, &params.filter)
            .ok_or(NavError::OffMesh)?;
        let agent = CrowdAgent {
            params,
            pos: snapped,
            poly: Some(poly),
            vel: Vec3::ZERO,
            pref_vel: Vec3::ZERO,
            target: MoveTarget::None,
            replan: false,
            partial: false,
            corridor: None,
            ticket: None,
            state: AgentState::Idle,
            travel: None,
            retry_s: 0.0,
            walls: Vec::new(),
            walls_at: None,
            ticks: 0,
            arrived_sent: false,
            corner_dist: f32::MAX,
            repairs: 0,
        };
        let id = match self.agents.iter().position(Option::is_none) {
            Some(i) => {
                self.agents[i] = Some(agent);
                i
            }
            None => {
                self.agents.push(Some(agent));
                self.agents.len() - 1
            }
        };
        Ok(CrowdAgentId(id as u32))
    }

    /// Removes an agent; its pending path request is left to finish and be dropped.
    pub fn remove_agent(&mut self, id: CrowdAgentId) -> Result<(), NavError> {
        let slot = self
            .agents
            .get_mut(id.0 as usize)
            .filter(|a| a.is_some())
            .ok_or(NavError::UnknownAgent(id))?;
        *slot = None;
        Ok(())
    }

    pub fn agent(&self, id: CrowdAgentId) -> Option<&CrowdAgent> {
        self.agents.get(id.0 as usize)?.as_ref()
    }

    /// Live agents in id order.
    pub fn agents(&self) -> impl Iterator<Item = (CrowdAgentId, &CrowdAgent)> {
        self.agents
            .iter()
            .enumerate()
            .filter_map(|(i, a)| a.as_ref().map(|a| (CrowdAgentId(i as u32), a)))
    }

    /// Sets what the agent steers towards. A new point goal is planned on the next update.
    pub fn set_target(&mut self, id: CrowdAgentId, target: MoveTarget) -> Result<(), NavError> {
        let a = self
            .agents
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or(NavError::UnknownAgent(id))?;
        if a.target != target {
            a.target = target;
            a.replan = matches!(target, MoveTarget::Point(_));
            a.arrived_sent = false;
            if let MoveTarget::FollowPath(t) = target {
                a.ticket = Some(t);
            }
            if matches!(target, MoveTarget::None | MoveTarget::Stop) {
                a.corridor = None;
                a.state = AgentState::Idle;
            }
        }
        Ok(())
    }

    /// Moves an agent instantly, snapped to the mesh; its corridor is re-planned.
    pub fn teleport(
        &mut self,
        mesh: &NavMesh,
        id: CrowdAgentId,
        pos: WorldPos,
    ) -> Result<(), NavError> {
        let extents = self.config.path_extents;
        let a = self
            .agents
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or(NavError::UnknownAgent(id))?;
        let (poly, snapped) = mesh
            .nearest_poly(a.params.layer, pos, extents, &a.params.filter)
            .ok_or(NavError::OffMesh)?;
        a.pos = snapped;
        a.poly = Some(poly);
        a.vel = Vec3::ZERO;
        a.travel = None;
        a.corridor = None;
        a.replan = matches!(a.target, MoveTarget::Point(_));
        Ok(())
    }

    /// Sets every agent's avoidance LOD from its distance to the nearest of `viewers` (the
    /// cameras, or the players): within `lod_distances_m[0]` full, then reduced, then
    /// separation only, and none beyond. Reduced agents avoid every second tick and
    /// separation-only agents every fourth, keeping their velocity in between. With no viewers
    /// nothing changes.
    pub fn assign_lods(&mut self, viewers: &[WorldPos]) {
        if viewers.is_empty() {
            return;
        }
        let [full, reduced, separation] = self.config.lod_distances_m;
        for agent in self.agents.iter_mut().flatten() {
            let d = viewers
                .iter()
                .map(|v| agent.pos.distance(*v) as f32)
                .fold(f32::INFINITY, f32::min);
            agent.params.lod = if d <= full {
                CrowdLod::Full
            } else if d <= reduced {
                CrowdLod::Reduced
            } else if d <= separation {
                CrowdLod::SeparationOnly
            } else {
                CrowdLod::None
            };
        }
    }

    /// Takes the events since the last call.
    pub fn drain_events(&mut self) -> Vec<CrowdEvent> {
        std::mem::take(&mut self.events)
    }

    /// One crowd step: path bookkeeping, steering, avoidance, movement.
    pub fn update(&mut self, mesh: &NavMesh, requests: &mut PathRequests, dt: f32) {
        let dt = if dt.is_finite() {
            dt.max(1e-4)
        } else {
            1.0 / 60.0
        };
        for i in 0..self.agents.len() {
            self.plan(i, mesh, requests, dt);
            self.steer(i, mesh);
        }
        let snapshot: Vec<Option<Snapshot>> = self
            .agents
            .iter()
            .map(|a| {
                a.as_ref().map(|a| Snapshot {
                    pos: a.pos,
                    vel: xz(a.vel),
                    radius: a.params.radius_m,
                    priority: a.params.avoidance_priority,
                    corner_dist: a.corner_dist,
                    active: a.travel.is_none(),
                })
            })
            .collect();
        let cell = self.config.grid_cell_m.max(0.5) as f64;
        let key = |p: WorldPos| ((p.0.x / cell).floor() as i64, (p.0.z / cell).floor() as i64);
        let mut grid: BTreeMap<(i64, i64), Vec<u32>> = BTreeMap::new();
        for (i, s) in snapshot.iter().enumerate() {
            if let Some(s) = s.as_ref().filter(|s| s.active) {
                grid.entry(key(s.pos)).or_default().push(i as u32);
            }
        }
        let mut new_vel = vec![Vec2::ZERO; self.agents.len()];
        let mut neighbours: Vec<(f32, u32)> = Vec::new();
        let mut lines: Vec<Line> = Vec::new();
        let range = self.config.neighbour_range_m.max(0.1);
        let reach = (f64::from(range) / cell).ceil() as i64;
        for i in 0..self.agents.len() {
            let Some(me) = snapshot[i].as_ref().filter(|s| s.active) else {
                continue;
            };
            self.refresh_walls(i, mesh);
            let Some(agent) = self.agents[i].as_ref() else {
                continue;
            };
            let p = &agent.params;
            let every = match p.lod {
                CrowdLod::Reduced => 2,
                CrowdLod::SeparationOnly => 4,
                _ => 1,
            };
            if every > 1 && agent.ticks.wrapping_sub(1) % every != 0 {
                new_vel[i] = me.vel;
                continue;
            }
            neighbours.clear();
            let (cx, cz) = key(me.pos);
            for gx in cx - reach..=cx + reach {
                for gz in cz - reach..=cz + reach {
                    let Some(list) = grid.get(&(gx, gz)) else {
                        continue;
                    };
                    for &j in list {
                        if j as usize == i {
                            continue;
                        }
                        if let Some(o) = &snapshot[j as usize] {
                            let d = dist_xz(o.pos.relative_to(me.pos), Vec3::ZERO);
                            if d < range {
                                neighbours.push((d, j));
                            }
                        }
                    }
                }
            }
            neighbours.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let pref = xz(agent.pref_vel);
            let max_n = match p.lod {
                CrowdLod::Full => self.config.max_neighbours,
                CrowdLod::Reduced => self.config.max_neighbours.min(4),
                CrowdLod::SeparationOnly => self.config.max_neighbours,
                CrowdLod::None => 0,
            };
            neighbours.truncate(max_n);
            if matches!(p.lod, CrowdLod::None) {
                new_vel[i] = pref;
                continue;
            }
            if matches!(p.lod, CrowdLod::SeparationOnly) {
                let mut v = pref;
                for &(d, j) in &neighbours {
                    let Some(o) = &snapshot[j as usize] else {
                        continue;
                    };
                    let overlap = me.radius + o.radius - d;
                    if overlap > 0.0 && d > 1e-4 {
                        let away = xz(me.pos.relative_to(o.pos)) * (1.0 / d);
                        v = v + away * (overlap / me.radius.max(0.05) * p.max_speed_mps);
                    }
                }
                let len = v.length();
                new_vel[i] = if len > p.max_speed_mps {
                    v * (p.max_speed_mps / len)
                } else {
                    v
                };
                continue;
            }
            lines.clear();
            let tau_o = self.config.obstacle_horizon_s.max(0.05);
            for &(a, b) in &agent.walls {
                let (c, _) = closest_on_segment(a, b, Vec3::ZERO);
                // The mesh is already shrunk by the agent radius, so its edges bound the
                // agent's centre: keep a small margin rather than the radius.
                let d = Vec2::new(-c.x, -c.z);
                let dist = d.length();
                if dist < 1e-5 || dist > p.max_speed_mps * tau_o + 0.1 {
                    continue;
                }
                let n = d * (1.0 / dist);
                let k = -(dist - 0.02).max(0.0) / tau_o;
                lines.push(Line {
                    point: n * k,
                    dir: Vec2::new(n.y, -n.x),
                });
            }
            let obstacles = lines.len();
            let inv_tau = 1.0 / self.config.time_horizon_s.max(0.05);
            for &(_, j) in &neighbours {
                let Some(o) = &snapshot[j as usize] else {
                    continue;
                };
                let rel_pos = xz(o.pos.relative_to(me.pos));
                let rel_vel = me.vel - o.vel;
                let dist_sq = rel_pos.dot(rel_pos);
                let r = me.radius + o.radius;
                let r_sq = r * r;
                let (dir, u);
                if dist_sq > r_sq {
                    let w = rel_vel - rel_pos * inv_tau;
                    let w_len_sq = w.dot(w);
                    let dot1 = w.dot(rel_pos);
                    if dot1 < 0.0 && dot1 * dot1 > r_sq * w_len_sq {
                        let w_len = w_len_sq.sqrt();
                        let unit = w * (1.0 / w_len.max(RVO_EPS));
                        dir = Vec2::new(unit.y, -unit.x);
                        u = unit * (r * inv_tau - w_len);
                    } else {
                        let leg = (dist_sq - r_sq).sqrt();
                        dir = if det(rel_pos, w) > 0.0 {
                            Vec2::new(
                                rel_pos.x * leg - rel_pos.y * r,
                                rel_pos.x * r + rel_pos.y * leg,
                            ) * (1.0 / dist_sq)
                        } else {
                            Vec2::new(
                                rel_pos.x * leg + rel_pos.y * r,
                                -rel_pos.x * r + rel_pos.y * leg,
                            ) * (-1.0 / dist_sq)
                        };
                        u = dir * rel_vel.dot(dir) - rel_vel;
                    }
                } else {
                    let inv_dt = 1.0 / dt;
                    let w = rel_vel - rel_pos * inv_dt;
                    let w_len = w.length();
                    let unit = if w_len > RVO_EPS {
                        w * (1.0 / w_len)
                    } else {
                        // Exactly on top of each other: split by index so they part.
                        if (i as u32) < j {
                            Vec2::new(1.0, 0.0)
                        } else {
                            Vec2::new(-1.0, 0.0)
                        }
                    };
                    dir = Vec2::new(unit.y, -unit.x);
                    u = unit * (r * inv_dt - w_len);
                }
                let share = match me.priority.cmp(&o.priority) {
                    std::cmp::Ordering::Less => 0.9,
                    std::cmp::Ordering::Equal if me.corner_dist + 0.3 < o.corner_dist => 0.2,
                    std::cmp::Ordering::Equal if o.corner_dist + 0.3 < me.corner_dist => 0.8,
                    std::cmp::Ordering::Equal => 0.5,
                    std::cmp::Ordering::Greater => 0.1,
                };
                lines.push(Line {
                    point: me.vel + u * share,
                    dir,
                });
            }
            let mut result = Vec2::ZERO;
            let failed = lp2(&lines, p.max_speed_mps, pref, false, &mut result);
            if failed < lines.len() {
                lp3(&lines, obstacles, failed, p.max_speed_mps, &mut result);
            }
            new_vel[i] = if result.x.is_finite() && result.y.is_finite() {
                result
            } else {
                Vec2::ZERO
            };
        }
        for (i, v) in new_vel.into_iter().enumerate() {
            self.integrate(i, mesh, v, dt);
        }
    }

    fn plan(&mut self, i: usize, mesh: &NavMesh, requests: &mut PathRequests, dt: f32) {
        let extents = self.config.path_extents;
        let replan_interval = self.config.replan_interval_s;
        let Some(a) = self.agents[i].as_mut() else {
            return;
        };
        let id = CrowdAgentId(i as u32);
        a.ticks = a.ticks.wrapping_add(1);
        a.retry_s = (a.retry_s - dt).max(0.0);
        if a.poly.is_none_or(|p| !mesh.is_valid(p)) && a.travel.is_none() {
            a.poly = mesh
                .nearest_poly(a.params.layer, a.pos, extents, &a.params.filter)
                .map(|(p, _)| p);
        }
        if let Some(t) = a.ticket {
            match requests.poll(t) {
                PathPoll::Done(_) => {
                    let res = requests.take(t);
                    a.ticket = None;
                    if let Some(res) = res {
                        match (res.status, res.corridor) {
                            (PathStatus::Complete | PathStatus::Partial, Some(mut c)) => {
                                let partial = res.status == PathStatus::Partial;
                                if a.travel.is_none() {
                                    let _ = c.advance(mesh, a.pos, &a.params.filter);
                                }
                                a.corridor = Some(c);
                                a.partial = partial;
                                a.state = AgentState::Walking;
                                a.arrived_sent = false;
                                self.events
                                    .push(CrowdEvent::PathReady { agent: id, partial });
                            }
                            _ => {
                                let f = match res.status {
                                    PathStatus::Failed(f) => f,
                                    _ => PathFailure::Unreachable,
                                };
                                a.corridor = None;
                                a.state = AgentState::Failed(f);
                                a.retry_s = replan_interval;
                                self.events.push(CrowdEvent::PathFailed {
                                    agent: id,
                                    failure: f,
                                });
                            }
                        }
                    }
                }
                PathPoll::Pending => {}
                PathPoll::Unknown => a.ticket = None,
            }
        }
        let MoveTarget::Point(goal) = a.target else {
            return;
        };
        if a.travel.is_some() {
            return;
        }
        // Tiles under the corridor were swapped: mend it in place so the agent keeps walking,
        // and plan from scratch only when that fails.
        let filter = a.params.filter;
        if let Some(c) = a.corridor.as_mut().filter(|c| !c.is_valid(mesh)) {
            if c.repair(mesh, &filter, extents) {
                a.repairs += 1;
                a.walls_at = None;
            }
        }
        let invalid = a.corridor.as_ref().is_some_and(|c| !c.is_valid(mesh));
        let stale_partial = a.partial
            && a.retry_s <= 0.0
            && a.corridor.as_ref().is_some_and(|c| {
                c.steps().is_empty() && dist_xz(c.target().relative_to(a.pos), Vec3::ZERO) < 1.0
            });
        let failed_retry = matches!(a.state, AgentState::Failed(_)) && a.retry_s <= 0.0;
        let need = a.replan
            || invalid
            || stale_partial
            || failed_retry
            || (a.corridor.is_none() && !matches!(a.state, AgentState::Failed(_)));
        if a.replan {
            if let Some(t) = a.ticket.take() {
                requests.cancel(t);
            }
        }
        if a.ticket.is_none() && (a.replan || (need && a.state != AgentState::Arrived)) {
            let mut q = PathQuery::new(
                u64::from(id.0),
                a.params.layer,
                a.pos,
                PathGoal::Point(goal),
            );
            q.filter = a.params.filter;
            q.priority = a.params.path_priority;
            q.extents = extents;
            a.ticket = Some(requests.request(q));
            a.replan = false;
            if stale_partial {
                a.retry_s = replan_interval;
            }
            if invalid {
                a.corridor = None;
            }
            if a.corridor.is_none() {
                a.state = AgentState::WaitingForPath;
            }
        }
    }

    fn steer(&mut self, i: usize, mesh: &NavMesh) {
        let Some(a) = self.agents[i].as_mut() else {
            return;
        };
        let id = CrowdAgentId(i as u32);
        a.pref_vel = Vec3::ZERO;
        a.corner_dist = f32::MAX;
        if a.travel.is_some() {
            return;
        }
        let speed = a.params.max_speed_mps;
        let toward = |a: &CrowdAgent, p: WorldPos, slow: bool| {
            let d = p.relative_to(a.pos);
            let d = Vec3::new(d.x, 0.0, d.z);
            let len = d.length();
            if len < 1e-4 {
                return Vec3::ZERO;
            }
            let scale = if slow {
                (len / (a.params.radius_m * 2.0).max(0.2)).min(1.0)
            } else {
                1.0
            };
            d * (speed * scale / len)
        };
        match a.target {
            MoveTarget::None | MoveTarget::Stop => {}
            MoveTarget::Direct(p) => {
                if dist_xz(p.relative_to(a.pos), Vec3::ZERO) <= a.params.arrive_radius_m {
                    if !a.arrived_sent {
                        a.arrived_sent = true;
                        a.state = AgentState::Arrived;
                        self.events.push(CrowdEvent::Arrived { agent: id });
                    }
                } else {
                    a.state = AgentState::Walking;
                    a.pref_vel = toward(a, p, true);
                }
            }
            MoveTarget::Point(_) | MoveTarget::FollowPath(_) => {
                let Some(corridor) = a.corridor.as_mut() else {
                    return;
                };
                if !corridor.is_valid(mesh) {
                    return;
                }
                if a.ticks % 4 == 0 {
                    let corners = corridor.corners(mesh, 2);
                    if let Some(w) = corners
                        .iter()
                        .rev()
                        .find(|w| matches!(w.kind, WaypointKind::Corner | WaypointKind::Goal))
                    {
                        corridor.optimise_visibility(mesh, w.pos, &a.params.filter);
                    }
                }
                let corners = corridor.corners(mesh, 3);
                let Some(mut next) = corners.first().copied() else {
                    return;
                };
                if dist_xz(next.pos.relative_to(a.pos), Vec3::ZERO) < 0.05
                    && corners.len() > 1
                    && matches!(next.kind, WaypointKind::Corner)
                {
                    next = corners[1];
                }
                let d = dist_xz(next.pos.relative_to(a.pos), Vec3::ZERO);
                a.corner_dist = d;
                match next.kind {
                    WaypointKind::LinkStart { link, kind } => {
                        let trigger = (a.params.radius_m * 1.5).max(0.3);
                        if d <= trigger {
                            if !mesh.link_passable(link, &a.params.filter) {
                                a.replan = true;
                                return;
                            }
                            let Some((_, s, _, e)) = mesh.link_ends(link) else {
                                a.replan = true;
                                return;
                            };
                            let reverse = corridor.next_link().is_some_and(|(_, _, r)| r);
                            let to = if reverse { s } else { e };
                            let length = a.pos.distance(to) as f32;
                            let cost = a.params.filter.link_costs.get(kind);
                            let duration = length / (speed * cost.pace).max(0.1) + cost.settle_s;
                            a.travel = Some(LinkTravel {
                                link,
                                from: a.pos,
                                to,
                                t: 0.0,
                                duration: duration.max(1e-3),
                            });
                            a.state = AgentState::OnLink { link, kind };
                            self.events.push(CrowdEvent::LinkStarted {
                                agent: id,
                                link,
                                kind,
                                anim_tag: mesh.link(link).and_then(|l| l.anim_tag.clone()),
                            });
                        } else {
                            a.pref_vel = toward(a, next.pos, false);
                        }
                    }
                    WaypointKind::Goal => {
                        if d <= a.params.arrive_radius_m {
                            if !a.arrived_sent && !a.partial {
                                a.arrived_sent = true;
                                a.state = AgentState::Arrived;
                                self.events.push(CrowdEvent::Arrived { agent: id });
                            }
                        } else {
                            a.state = AgentState::Walking;
                            a.pref_vel = toward(a, next.pos, true);
                        }
                    }
                    _ => {
                        a.state = AgentState::Walking;
                        a.pref_vel = toward(a, next.pos, false);
                    }
                }
            }
        }
    }

    fn refresh_walls(&mut self, i: usize, mesh: &NavMesh) {
        let tau_o = self.config.obstacle_horizon_s;
        let Some(a) = self.agents[i].as_mut() else {
            return;
        };
        let Some(poly) = a.poly else {
            a.walls.clear();
            return;
        };
        let moved = a
            .walls_at
            .is_none_or(|w| dist_xz(w.relative_to(a.pos), Vec3::ZERO) > 0.25);
        if moved || a.ticks % 8 == 0 {
            let range = a.params.radius_m + a.params.max_speed_mps * tau_o + 1.0;
            let mut walls = std::mem::take(&mut a.walls);
            mesh.walls_near(poly, a.pos, range, &a.params.filter, &mut walls);
            a.walls = walls;
            a.walls_at = Some(a.pos);
        } else if let Some(at) = a.walls_at {
            let shift = at.relative_to(a.pos);
            for w in &mut a.walls {
                w.0 = w.0 + shift;
                w.1 = w.1 + shift;
            }
            a.walls_at = Some(a.pos);
        }
    }

    fn integrate(&mut self, i: usize, mesh: &NavMesh, v: Vec2, dt: f32) {
        let extents = self.config.path_extents;
        let Some(a) = self.agents[i].as_mut() else {
            return;
        };
        let id = CrowdAgentId(i as u32);
        if let Some(travel) = a.travel.as_mut() {
            travel.t += dt;
            let f = (travel.t / travel.duration).min(1.0);
            let from = travel.from;
            let to = travel.to;
            let d = to.relative_to(from);
            a.pos = from.offset(d * f);
            a.vel = d * (1.0 / travel.duration);
            if f >= 1.0 {
                let link = travel.link;
                a.travel = None;
                a.pos = to;
                a.vel = Vec3::ZERO;
                let landed = a.corridor.as_mut().and_then(|c| c.finish_link(mesh));
                if landed.is_some() {
                    a.poly = a.corridor.as_ref().and_then(|c| c.polys().first().copied());
                    a.state = AgentState::Walking;
                } else {
                    a.corridor = None;
                    a.replan = true;
                    a.poly = mesh
                        .nearest_poly(a.params.layer, a.pos, extents, &a.params.filter)
                        .map(|(p, _)| p);
                }
                self.events
                    .push(CrowdEvent::LinkFinished { agent: id, link });
            }
            return;
        }
        let want = Vec3::new(v.x, 0.0, v.y);
        let dv = want - a.vel;
        let max_dv = a.params.max_accel_mps2 * dt;
        let len = dv.length();
        let vel = if len > max_dv && len > 0.0 {
            a.vel + dv * (max_dv / len)
        } else {
            want
        };
        let target = a.pos.offset(vel * dt);
        let before = a.pos;
        let filter = a.params.filter;
        let mut moved = false;
        if let Some(c) = a.corridor.as_mut().filter(|c| c.is_valid(mesh)) {
            match c.advance(mesh, target, &filter) {
                CorridorEvent::Invalidated => a.replan = true,
                CorridorEvent::Moved | CorridorEvent::ReachedGoal => {
                    a.pos = c.pos();
                    a.poly = c.polys().first().copied();
                    moved = true;
                }
            }
        }
        if !moved {
            if let Some(poly) = a.poly.filter(|p| mesh.is_valid(*p)) {
                if let Ok((p, pos, _)) = mesh.move_along_surface(poly, a.pos, target, &filter) {
                    a.pos = pos;
                    a.poly = Some(p);
                }
            }
        }
        let actual = a.pos.relative_to(before) * (1.0 / dt);
        a.vel = Vec3::new(actual.x, 0.0, actual.z);
    }
}
