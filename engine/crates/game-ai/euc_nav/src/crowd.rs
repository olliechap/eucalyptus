//! Crowd simulation: agents follow path corridors, avoid each other with ORCA (optimal
//! reciprocal collision avoidance, van den Berg et al. 2011) and avoid navmesh walls, and
//! stay on the mesh by moving along its surface. Off-mesh links are traversed as timed moves.
//!
//! Enough agents heading for one goal share a [`FlowField`] instead of planning a path each: the
//! crowd groups them by the polygon their goals are on, refreshes the field as the goal moves,
//! and each follower reads its way from it (NAV-24). Smaller groups plan their own paths.
//!
//! Grouping, field searches and path bookkeeping run in agent order on the caller's thread.
//! Steering, avoidance and movement read what the step started with and write only their own
//! agent, so they run on jobs when [`Crowd::update_with`] is given them, and the same inputs
//! give the same positions and events at any worker count.

use std::collections::BTreeMap;

use euc_kernel::JobSystem;
use euc_math::{Vec2, Vec3, WorldPos};

use crate::flow::{sees, FlowAim};
use crate::geom::{closest_on_segment, dist_xz};
use crate::path::steps_out_to;
use crate::travel::{ClimbSpeeds, Fall, LinkMotion, LinkTravel, LinkWay, Travel};
use crate::{
    CorridorEvent, FlowField, LinkId, NavError, NavLayer, NavLinkKind, NavMesh, NavSettings,
    PathCorridor, PathFailure, PathGoal, PathPoll, PathPriority, PathQuery, PathRequests,
    PathStatus, PathTicket, PolyRef, QueryFilter, Waypoint, WaypointKind, DEFAULT_EXTENTS,
};

/// An agent plans again once its goal has moved this fraction of its distance to it since it
/// last planned: a far goal's small moves do not change the way there.
const REPLAN_DRIFT: f64 = 0.1;

/// While followers' goal is off the mesh (a player in mid-jump), they keep heading for where it
/// last was on it, as long as it stays this close to there on the ground plane.
const GOAL_HOLD_M: f32 = 10.0;

/// Followers this close to the goal check every few ticks whether they can walk straight at it.
const SIGHT_RANGE_M: f32 = 32.0;

/// Agents one job steps.
const AGENTS_PER_JOB: usize = 32;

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
    /// Go to the point, planning again as needed. To chase something, set this to where it is as
    /// often as you like: small moves cost nothing, and when enough agents head for the same
    /// place ([`CrowdConfig::flow_min_agents`]) one flow field serves them all. Otherwise the
    /// agent plans its own path through [`PathRequests`].
    Point(WorldPos),
    /// Follow the result of a query the caller made.
    FollowPath(PathTicket),
    /// Steer straight at the point, staying on the mesh, and brake in time to stop there. An agent that
    /// gets a way corner by corner like this slows down at each: give it the way as a path.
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
    /// Knocked off a link and in the air ([`Crowd::knock_off_link`]).
    Falling,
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
    /// Speed on climb and ladder links; see [`Crowd::set_climb_speed`].
    pub climb_speed_mps: Option<f32>,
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
            climb_speed_mps: None,
        }
    }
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
    /// The link it is on, or its fall from one.
    travel: Option<Travel>,
    retry_s: f32,
    walls: Vec<(Vec3, Vec3)>,
    walls_at: Option<WorldPos>,
    ticks: u32,
    arrived_sent: bool,
    /// Distance to the next corner; nearer agents go first through narrow places.
    corner_dist: f32,
    repairs: u32,
    /// Its filter's place in [`Crowd::filters`].
    filter_id: u32,
    /// The goal was set since it was last snapped to the mesh.
    goal_dirty: bool,
    /// The goal was set since `Arrived` was last armed against it.
    goal_moved: bool,
    /// The goal snapped to the mesh, and its polygon; crowds big enough for fields only.
    goal_at: Option<(PolyRef, WorldPos)>,
    /// How fast its point moves.
    goal_pace: GoalPace,
    /// How long it has walked at under half the speed it wants.
    held_s: f32,
    /// `goal_at` is where the goal last was on the mesh: it is off it now.
    goal_held: bool,
    /// The goal of the pending request, and of the last plan that came back.
    asked_goal: Option<WorldPos>,
    planned_goal: Option<WorldPos>,
    /// The shared field it belongs to, by slot.
    field: Option<u32>,
    /// It walks by that field; it has no corridor while it does.
    following: bool,
    aim: Option<FlowAim>,
    /// The goal was in plain sight when last checked.
    in_sight: bool,
    /// This step's velocity, between avoidance and movement.
    next_vel: Vec2,
    /// What happened to it since the step last collected events.
    outbox: Vec<CrowdEvent>,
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

    /// The path it planned for itself; `None` while it follows a flow field.
    pub fn corridor(&self) -> Option<&PathCorridor> {
        self.corridor.as_ref()
    }

    /// True while it walks by a flow field it shares with others.
    pub fn follows_flow_field(&self) -> bool {
        self.following
    }

    /// How it is moving along the link it is on, to play and turn a climbing animation by.
    pub fn link_motion(&self) -> Option<LinkMotion> {
        match self.travel.as_ref()? {
            Travel::Link(l) => Some(l.motion(self.pos)),
            Travel::Fall(_) => None,
        }
    }

    /// The state of an agent off a link with no path in hand.
    fn between_paths(&self) -> AgentState {
        match self.target {
            MoveTarget::Point(_) | MoveTarget::FollowPath(_) => AgentState::WaitingForPath,
            _ => AgentState::Idle,
        }
    }

    fn leave_field(&mut self) {
        self.field = None;
        self.following = false;
        self.aim = None;
        self.in_sight = false;
    }
}

/// Things that happened during an update, for gameplay and brains.
#[derive(Clone, Debug, PartialEq)]
pub enum CrowdEvent {
    /// The agent has a way to its goal: its own path, or a flow field it has just joined. A
    /// field that is refreshed as its goal moves sends nothing.
    PathReady {
        agent: CrowdAgentId,
        partial: bool,
    },
    PathFailed {
        agent: CrowdAgentId,
        failure: PathFailure,
    },
    /// The agent reached its goal. Sent once; moving a [`MoveTarget::Point`] goal arms it again
    /// only when the new point is beyond the arrive radius.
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
    /// The agent was knocked off a link and is falling; sent in place of `LinkFinished`.
    KnockedOff {
        agent: CrowdAgentId,
        link: LinkId,
    },
    /// A falling agent landed, `fell_m` below where it was hit, at `speed_mps` downwards. It
    /// walks on at once; to keep it down, stop it here.
    Landed {
        agent: CrowdAgentId,
        fell_m: f32,
        speed_mps: f32,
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
    /// Agents whose [`MoveTarget::Point`] goals are on one polygon, with the same layer and
    /// filter, from which they share a flow field (`nav.flowfield_min_agents`). They keep it
    /// until fewer than half as many are left. `usize::MAX` turns fields off.
    pub flow_min_agents: usize,
    /// Steps the crowd's field searches take in one step of the crowd, over all of them
    /// (`nav.flowfield_nodes_per_tick`).
    pub flow_nodes_per_tick: usize,
    /// The path cost a field reaches out to (`nav.flowfield_max_cost_m`); agents beyond it plan
    /// their own paths.
    pub flow_max_cost_m: f32,
    /// Pull on agents knocked off links.
    pub gravity_mps2: f32,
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
            flow_min_agents: 32,
            flow_nodes_per_tick: 2048,
            flow_max_cost_m: 300.0,
            gravity_mps2: 9.81,
        }
    }
}

impl CrowdConfig {
    /// The defaults with navigation's settings applied.
    pub fn from_settings(settings: &NavSettings) -> Self {
        Self {
            max_neighbours: settings.orca_max_neighbours.clamp(1, 32) as usize,
            lod_distances_m: settings.crowd_lod_distances_m,
            flow_min_agents: settings.flowfield_min_agents.max(2) as usize,
            flow_nodes_per_tick: settings.flowfield_nodes_per_tick.max(1) as usize,
            flow_max_cost_m: settings.flowfield_max_cost_m,
            ..Self::default()
        }
    }
}

/// What the crowd's flow fields are doing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CrowdFlowStats {
    /// Shared fields now.
    pub fields: usize,
    /// Agents walking by one.
    pub followers: usize,
    /// Search steps taken in the last step of the crowd, over every field.
    pub nodes: usize,
    /// Search steps taken since the crowd was made.
    pub total_nodes: u64,
    /// Times a field was replaced by one built for where its goal had moved, or for a changed
    /// mesh.
    pub refreshes: u64,
}

/// A flow field and the agents' shared goal it follows.
#[derive(Clone, Debug)]
struct SharedField {
    filter_id: u32,
    goal: (PolyRef, WorldPos),
    /// What followers read. It may still be reaching out to some of them.
    live: FlowField,
    /// The next one, for a goal or a mesh that has changed since `live` was started.
    next: Option<FlowField>,
    /// The last one replaced, for its buffers.
    spare: Option<FlowField>,
    /// The search under way (`next`, else `live`) has members' polygons left to reach.
    busy: bool,
    /// When the search under way began; the oldest is served first.
    began: u64,
    /// Members' polygons the search under way has not reached.
    wanted: Vec<PolyRef>,
}

impl SharedField {
    fn stale(&self, mesh: &NavMesh) -> bool {
        self.live.mesh_version() != mesh.version() || self.live.goal_poly() != self.goal.0
    }

    /// The search that is under way or would carry on.
    fn search(&self) -> &FlowField {
        self.next.as_ref().unwrap_or(&self.live)
    }

    /// True when a polygon the live field does not cover may yet be: a search is under way, one
    /// is due, or the live field can reach further.
    fn pending(&self, mesh: &NavMesh) -> bool {
        self.next.is_some() || self.stale(mesh) || !self.live.is_complete()
    }
}

/// Agents whose goals are on one polygon: layer and polygon, and filter.
type GoalKey = (PolyRef, u32);

/// The crowd: agents, their corridors and flow fields, and their avoidance.
#[derive(Clone, Debug, Default)]
pub struct Crowd {
    config: CrowdConfig,
    agents: Vec<Option<CrowdAgent>>,
    events: Vec<CrowdEvent>,
    /// The distinct filters agents use, and how many use each.
    filters: Vec<(QueryFilter, u32)>,
    fields: Vec<Option<SharedField>>,
    /// Goals, agents or the mesh changed since agents were last grouped.
    regroup: bool,
    grouped_at: u64,
    flow_builds: u64,
    flow_stats: CrowdFlowStats,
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

/// How fast an agent may go at a wall that it is next to, in m/s. The mesh stops it there, and
/// without this the walls on both sides of a narrow gap leave no velocity through it that a float
/// can hold.
const SLACK_MPS: f32 = 0.1;
/// Two walls whose ends are this near are one wall with a bend.
const JOINED_M: f32 = 0.02;

/// The half-plane of velocities that keep an agent wanting `pref` clear of `walls[at]` for
/// `horizon_s`; none for a wall it cannot reach by then.
///
/// Three half-planes do: not up to the wall in that time, or past either of its ends. The one that
/// costs `pref` least is taken, or else what stands beside the way would brake the agent as what
/// stands on it does. The mesh is already shrunk by the agent's radius, so its edges bound the
/// agent's centre.
fn wall_line(
    walls: &[(Vec3, Vec3)],
    at: usize,
    pref: Vec2,
    max_speed_mps: f32,
    horizon_s: f32,
) -> Option<Line> {
    let line = |point: Vec2, n: Vec2| Line {
        point,
        dir: Vec2::new(n.y, -n.x),
    };
    let (a, b) = walls[at];
    let (c, _) = closest_on_segment(a, b, Vec3::ZERO);
    let d = Vec2::new(-c.x, -c.z);
    let dist = d.length();
    if dist < 1e-5 || dist > max_speed_mps * horizon_s + 0.1 {
        return None;
    }
    let (a, b) = (xz(a), xz(b));
    // A wall seen end on, as the next piece of one that the agent walks along, has no breadth to
    // walk into.
    let farther = a.length().max(b.length());
    if a.dot(b) > 0.0 && det(a, b).abs() <= JOINED_M * farther {
        return None;
    }
    let n = d * (1.0 / dist);
    // A small margin, so that nobody scrapes along.
    let speed = ((dist - 0.02) / horizon_s).max(SLACK_MPS);
    let mut cost = -speed - n.dot(pref);
    let mut best = line(n * -speed, n);
    for (end, other) in [(a, b), (b, a)] {
        let long = end.length();
        if cost <= 0.0 || long < 1e-4 {
            continue;
        }
        // Square to the line of sight to this end, and away from the wall.
        let mut n = Vec2::new(end.y, -end.x) * (1.0 / long);
        if n.dot(other) > 0.0 {
            n *= -1.0;
        }
        let keeps = n.dot(pref);
        if -keeps >= cost {
            continue;
        }
        // Where another wall goes on past the end, nobody can pass there.
        let goes_on = keeps < 0.01
            && walls.iter().enumerate().any(|(i, w)| {
                let (u, v) = (xz(w.0), xz(w.1));
                let near = |p: Vec2| (p - end).length() <= JOINED_M;
                i != at && ((near(u) && n.dot(v) > 1e-3) || (near(v) && n.dot(u) > 1e-3))
            });
        if !goes_on {
            cost = -keeps;
            best = line(n * -SLACK_MPS, n);
        }
    }
    Some(best)
}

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
            ..Self::default()
        }
    }

    /// What the crowd's flow fields are doing.
    pub fn flow_stats(&self) -> CrowdFlowStats {
        self.flow_stats
    }

    /// The field an agent shares, whether or not it has reached the agent yet. It answers
    /// [`FlowField::cost_from`] for anywhere it covers.
    pub fn flow_field(&self, id: CrowdAgentId) -> Option<&FlowField> {
        let field = self.agent(id)?.field?;
        Some(&self.fields.get(field as usize)?.as_ref()?.live)
    }

    fn filter_id(&mut self, filter: &QueryFilter) -> u32 {
        let at = self
            .filters
            .iter()
            .position(|(f, n)| *n > 0 && f == filter)
            .or_else(|| self.filters.iter().position(|(_, n)| *n == 0))
            .unwrap_or_else(|| {
                self.filters.push((*filter, 0));
                self.filters.len() - 1
            });
        self.filters[at].0 = *filter;
        self.filters[at].1 += 1;
        at as u32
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
        check_climb_speed(params.climb_speed_mps)?;
        let (poly, snapped) = mesh
            .nearest_poly(params.layer, pos, self.config.path_extents, &params.filter)
            .ok_or(NavError::OffMesh)?;
        let filter_id = self.filter_id(&params.filter);
        self.regroup = true;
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
            filter_id,
            goal_dirty: false,
            goal_moved: false,
            goal_pace: GoalPace::default(),
            held_s: 0.0,
            goal_at: None,
            goal_held: false,
            asked_goal: None,
            planned_goal: None,
            field: None,
            following: false,
            aim: None,
            in_sight: false,
            next_vel: Vec2::ZERO,
            outbox: Vec::new(),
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
        if let Some(gone) = slot.take()
            && let Some((_, uses)) = self.filters.get_mut(gone.filter_id as usize)
        {
            *uses = uses.saturating_sub(1);
        }
        self.regroup = true;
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

    /// Sets what the agent steers towards. A new point goal is planned on the next update. An
    /// agent that already heads for a point keeps walking while it, or its flow field, catches up
    /// with the new one.
    pub fn set_target(&mut self, id: CrowdAgentId, target: MoveTarget) -> Result<(), NavError> {
        let a = self
            .agents
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or(NavError::UnknownAgent(id))?;
        if a.target != target {
            let point = matches!(target, MoveTarget::Point(_));
            if point && matches!(a.target, MoveTarget::Point(_)) {
                a.goal_moved = true;
            } else {
                a.replan = point;
                a.arrived_sent = false;
                a.goal_moved = false;
                a.goal_at = None;
                a.leave_field();
            }
            a.target = target;
            a.goal_dirty = point;
            self.regroup = true;
            if let MoveTarget::FollowPath(t) = target {
                a.ticket = Some(t);
            }
            if matches!(target, MoveTarget::None | MoveTarget::Stop) {
                a.corridor = None;
                if a.travel.is_none() {
                    a.state = AgentState::Idle;
                }
            }
        }
        Ok(())
    }

    /// Sets how fast the agent goes on [`NavLinkKind::Climb`] and [`NavLinkKind::Ladder`] links,
    /// now and on later ones: up, over the top and down. 0 holds it where it is. A game can set
    /// it every tick from how far its climbing animation moves. `None` goes back to the pace its
    /// filter gives the kind, and to walking over the top.
    pub fn set_climb_speed(
        &mut self,
        id: CrowdAgentId,
        speed_mps: Option<f32>,
    ) -> Result<(), NavError> {
        check_climb_speed(speed_mps)?;
        self.agents
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or(NavError::UnknownAgent(id))?
            .params
            .climb_speed_mps = speed_mps;
        Ok(())
    }

    /// Knocks the agent off the link it is on: it falls from where it is, lands on the mesh and
    /// plans again. False when it is on no link, or already falling.
    ///
    /// `push` is a velocity in metres a second. Its horizontal part carries the agent along the
    /// ground below, stopping at walls and mesh edges there, so it does not carry it over a
    /// further ledge; a downward part speeds the fall and an upward one is ignored. A climber
    /// falls on the side of the wall it is on, and off the top to the side it is pushed. One
    /// that is jumping lands on floor below it, or else at the end of the jump it is nearer.
    ///
    /// A target set while it falls is kept. An agent on a path it was given
    /// ([`MoveTarget::FollowPath`]) goes on with it when it lands where the link began, and
    /// otherwise gets [`CrowdEvent::PathFailed`].
    pub fn knock_off_link(
        &mut self,
        mesh: &NavMesh,
        id: CrowdAgentId,
        push: Vec3,
    ) -> Result<bool, NavError> {
        if !(push.x.is_finite() && push.y.is_finite() && push.z.is_finite()) {
            return Err(NavError::BadProfile("a push must be finite".into()));
        }
        let extents = self.config.path_extents;
        let a = self
            .agents
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
            .ok_or(NavError::UnknownAgent(id))?;
        let Some(Travel::Link(on)) = &a.travel else {
            return Ok(false);
        };
        let link = on.link;
        let (layer, filter) = (a.params.layer, a.params.filter);
        let below = on
            .open_air()
            .then(|| mesh.floor_below(layer, a.pos, &filter))
            .flatten();
        let snap = |end: WorldPos| mesh.nearest_poly(layer, end, extents, &filter);
        let (first, second) = on.falls_to(a.pos, push);
        let (poly, ground) = below
            .or_else(|| snap(first))
            .or_else(|| snap(second))
            .ok_or(NavError::OffMesh)?;
        a.travel = Some(Travel::Fall(Fall::new(a.pos, poly, ground, push)));
        a.vel = Vec3::ZERO;
        a.aim = None;
        a.in_sight = false;
        a.state = AgentState::Falling;
        if matches!(a.target, MoveTarget::Point(_)) {
            a.corridor = None;
            a.replan = true;
        }
        self.events.push(CrowdEvent::KnockedOff { agent: id, link });
        Ok(true)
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
        if a.travel.take().is_some() {
            a.state = a.between_paths();
        }
        a.corridor = None;
        a.aim = None;
        a.in_sight = false;
        a.goal_moved = true;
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
        self.update_with(mesh, requests, dt, None);
    }

    /// [`Crowd::update`] with steering, avoidance and movement on `jobs` when given. The result
    /// is the same, bit for bit, at any worker count.
    pub fn update_with(
        &mut self,
        mesh: &NavMesh,
        requests: &mut PathRequests,
        dt: f32,
        jobs: Option<&JobSystem>,
    ) {
        let dt = if dt.is_finite() {
            dt.max(1e-4)
        } else {
            1.0 / 60.0
        };
        self.group(mesh);
        self.search_fields(mesh);
        let (config, fields) = (&self.config, &self.fields);
        let mut followers = 0;
        for (i, a) in live(&mut self.agents, 0) {
            let field = a.field.and_then(|f| fields.get(f as usize)?.as_ref());
            plan(a, CrowdAgentId(i), config, field, mesh, requests, dt);
            followers += usize::from(a.following);
        }
        self.flow_stats.followers = followers;
        each_agent(&mut self.agents, jobs, |offset, part| {
            let (mut polys, mut steps) = (Vec::new(), Vec::new());
            for (i, a) in live(part, offset) {
                let id = CrowdAgentId(i);
                match a.field.filter(|_| a.following) {
                    Some(f) => {
                        if let Some(Some(field)) = fields.get(f as usize) {
                            steer_by_field(a, id, &field.live, mesh, &mut polys, &mut steps);
                        }
                    }
                    None => steer(a, id, mesh),
                }
            }
        });
        self.collect_events();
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
        let config = &self.config;
        let range = config.neighbour_range_m.max(0.1);
        let reach = (f64::from(range) / cell).ceil() as i64;
        let extents = config.path_extents;
        let gravity = config.gravity_mps2;
        each_agent(&mut self.agents, jobs, |offset, part| {
            let mut neighbours: Vec<(f32, u32)> = Vec::new();
            let mut lines: Vec<Line> = Vec::new();
            for (id, agent) in live(part, offset) {
                let i = id as usize;
                agent.next_vel = Vec2::ZERO;
                let Some(me) = snapshot[i].as_ref().filter(|s| s.active) else {
                    continue;
                };
                refresh_walls(agent, mesh, config.obstacle_horizon_s);
                let p = &agent.params;
                let every = match p.lod {
                    CrowdLod::Reduced => 2,
                    CrowdLod::SeparationOnly => 4,
                    _ => 1,
                };
                if every > 1 && agent.ticks.wrapping_sub(1) % every != 0 {
                    agent.next_vel = me.vel;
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
                    CrowdLod::Full => config.max_neighbours,
                    CrowdLod::Reduced => config.max_neighbours.min(4),
                    CrowdLod::SeparationOnly => config.max_neighbours,
                    CrowdLod::None => 0,
                };
                neighbours.truncate(max_n);
                if matches!(p.lod, CrowdLod::None) {
                    agent.next_vel = pref;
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
                            v += away * (overlap / me.radius.max(0.05) * p.max_speed_mps);
                        }
                    }
                    let len = v.length();
                    agent.next_vel = if len > p.max_speed_mps {
                        v * (p.max_speed_mps / len)
                    } else {
                        v
                    };
                    continue;
                }
                lines.clear();
                let tau_o = config.obstacle_horizon_s.max(0.05);
                for wall in 0..agent.walls.len() {
                    lines.extend(wall_line(&agent.walls, wall, pref, p.max_speed_mps, tau_o));
                }
                let obstacles = lines.len();
                let inv_tau = 1.0 / config.time_horizon_s.max(0.05);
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
                agent.next_vel = if result.x.is_finite() && result.y.is_finite() {
                    result
                } else {
                    Vec2::ZERO
                };
            }
        });
        each_agent(&mut self.agents, jobs, |offset, part| {
            for (i, a) in live(part, offset) {
                integrate(a, CrowdAgentId(i), mesh, extents, gravity, dt);
            }
        });
        self.collect_events();
    }

    /// Moves what happened to each agent into the event list, in agent order.
    fn collect_events(&mut self) {
        for (_, a) in live(&mut self.agents, 0) {
            self.events.append(&mut a.outbox);
        }
    }

    /// Finds which agents share a goal: snaps new goals to the mesh, keeps each field with the
    /// polygon most of its agents now head for, drops fields too few agents use and starts one
    /// for each new group that is big enough.
    fn group(&mut self, mesh: &NavMesh) {
        let remeshed = self.grouped_at != mesh.version();
        if !self.regroup && !remeshed {
            return;
        }
        self.regroup = false;
        let min = self.config.flow_min_agents.max(2);
        if self.fields.iter().all(Option::is_none) {
            let heading = |a: &&CrowdAgent| matches!(a.target, MoveTarget::Point(_));
            if self.agents.iter().flatten().filter(heading).count() < min {
                // `grouped_at` stays behind, so goals are snapped again when there are enough.
                return;
            }
        }
        self.grouped_at = mesh.version();
        self.snap_goals(mesh, remeshed);

        let mut groups: BTreeMap<GoalKey, Vec<u32>> = BTreeMap::new();
        let mut tallies: Vec<BTreeMap<PolyRef, usize>> = vec![BTreeMap::new(); self.fields.len()];
        for (i, a) in live(&mut self.agents, 0) {
            let Some((poly, _)) = a.goal_at else {
                continue;
            };
            groups.entry((poly, a.filter_id)).or_default().push(i);
            if let Some(tally) = a.field.and_then(|f| tallies.get_mut(f as usize)) {
                *tally.entry(poly).or_insert(0) += 1;
            }
        }
        let goal_of = |agents: &[Option<CrowdAgent>], members: &[u32]| {
            let first = *members.first()?;
            agents.get(first as usize)?.as_ref()?.goal_at
        };
        let mut served: BTreeMap<GoalKey, u32> = BTreeMap::new();
        let mut dropped: Vec<usize> = Vec::new();
        for (slot, tally) in tallies.iter().enumerate() {
            let Some(field) = self.fields[slot].as_mut() else {
                continue;
            };
            let mut most: Option<(PolyRef, usize)> = None;
            for (&poly, &n) in tally {
                if most.is_none_or(|(_, m)| n > m) {
                    most = Some((poly, n));
                }
            }
            let kept = most.and_then(|(poly, _)| {
                let key = (poly, field.filter_id);
                let members = groups.get(&key)?;
                let enough = members.len() * 2 >= min && !served.contains_key(&key);
                enough.then_some((key, goal_of(&self.agents, members)?))
            });
            match kept {
                Some((key, goal)) => {
                    field.goal = goal;
                    served.insert(key, slot as u32);
                }
                None => dropped.push(slot),
            }
        }
        for (key, members) in &groups {
            if members.len() < min || served.contains_key(key) {
                continue;
            }
            let Some(goal) = goal_of(&self.agents, members) else {
                continue;
            };
            let mut field = FlowField::empty();
            let filter = &self.filters[key.1 as usize].0;
            field.reset_at(mesh, goal.0, goal.1, filter, self.config.flow_max_cost_m);
            self.flow_builds += 1;
            let shared = SharedField {
                filter_id: key.1,
                goal,
                live: field,
                next: None,
                spare: None,
                busy: true,
                began: self.flow_builds,
                wanted: Vec::new(),
            };
            let slot = match self.fields.iter().position(Option::is_none) {
                Some(slot) => {
                    self.fields[slot] = Some(shared);
                    slot
                }
                None => {
                    self.fields.push(Some(shared));
                    self.fields.len() - 1
                }
            };
            served.insert(*key, slot as u32);
        }
        for (_, a) in live(&mut self.agents, 0) {
            let want = a
                .goal_at
                .and_then(|(poly, _)| served.get(&(poly, a.filter_id)).copied());
            if want == a.field {
                continue;
            }
            if a.following {
                // Walk on by the way it had, until its own path or the next field is ready.
                let old = a.field.and_then(|f| self.fields.get(f as usize)?.as_ref());
                a.corridor = old
                    .filter(|_| a.travel.is_none())
                    .and_then(|f| Some((f, a.poly?)))
                    .and_then(|(f, poly)| f.live.corridor_from(mesh, poly, a.pos));
                a.partial = false;
                a.planned_goal = old.map(|f| f.live.goal());
                a.replan = a.corridor.is_none();
            }
            a.leave_field();
            a.field = want;
        }
        for slot in dropped {
            self.fields[slot] = None;
        }
    }

    /// Snaps the goals that changed, or every goal after the mesh did, each distinct one once.
    fn snap_goals(&mut self, mesh: &NavMesh, all: bool) {
        type Asked = (NavLayer, u32, [u64; 3]);
        let extents = self.config.path_extents;
        let mut memo: BTreeMap<Asked, Option<(PolyRef, WorldPos)>> = BTreeMap::new();
        for (_, a) in live(&mut self.agents, 0) {
            let MoveTarget::Point(goal) = a.target else {
                continue;
            };
            if !(a.goal_dirty || all) {
                continue;
            }
            a.goal_dirty = false;
            let (layer, filter) = (a.params.layer, &a.params.filter);
            let bits = [goal.0.x, goal.0.y, goal.0.z].map(f64::to_bits);
            let found = *memo
                .entry((layer, a.filter_id, bits))
                .or_insert_with(|| mesh.nearest_poly(layer, goal, extents, filter));
            a.goal_held = false;
            if found.is_none()
                && a.field.is_some()
                && let Some((poly, at)) = a.goal_at
                && dist_xz(goal.relative_to(at), Vec3::ZERO) <= GOAL_HOLD_M
            {
                a.goal_at = if mesh.is_valid(poly) {
                    Some((poly, at))
                } else {
                    mesh.nearest_poly(layer, at, extents, filter)
                };
                a.goal_held = a.goal_at.is_some();
                continue;
            }
            a.goal_at = found;
        }
    }

    /// Runs the fields' searches under the step's budget, the oldest first. A search is never
    /// restarted because its goal or the mesh changed under it: it finishes, serves, and the next
    /// starts from how things are then, so a fast goal cannot starve its followers.
    fn search_fields(&mut self, mesh: &NavMesh) {
        self.flow_stats.nodes = 0;
        self.flow_stats.fields = 0;
        for field in self.fields.iter_mut().flatten() {
            self.flow_stats.fields += 1;
            field.wanted.clear();
            if field.next.is_none() && !field.busy && field.stale(mesh) {
                let mut next = field.spare.take().unwrap_or_else(FlowField::empty);
                let filter = &self.filters[field.filter_id as usize].0;
                let (poly, goal) = field.goal;
                next.reset_at(mesh, poly, goal, filter, self.config.flow_max_cost_m);
                field.next = Some(next);
                field.busy = true;
                self.flow_builds += 1;
                field.began = self.flow_builds;
            }
        }
        if self.flow_stats.fields == 0 {
            return;
        }
        for (_, a) in live(&mut self.agents, 0) {
            let Some(Some(field)) = a.field.and_then(|f| self.fields.get_mut(f as usize)) else {
                continue;
            };
            let landing = a.travel.as_ref().and_then(Travel::landing);
            let Some(poly) = landing.or(a.poly) else {
                continue;
            };
            let search = field.search();
            if !search.covers(poly) && mesh.may_reach(poly, search.goal_poly()) {
                field.wanted.push(poly);
            }
        }
        let mut order: Vec<&mut SharedField> = self.fields.iter_mut().flatten().collect();
        order.sort_by_key(|f| f.began);
        let mut left = self.config.flow_nodes_per_tick.max(1);
        for field in order {
            field.wanted.sort_unstable();
            field.wanted.dedup();
            let search = field.next.as_mut().unwrap_or(&mut field.live);
            let ran = search.reach(mesh, &field.wanted, left);
            left -= ran;
            self.flow_stats.nodes += ran;
            field.busy = !search.has_reached(&field.wanted);
            if !field.busy
                && let Some(next) = field.next.take()
            {
                field.spare = Some(std::mem::replace(&mut field.live, next));
                self.flow_stats.refreshes += 1;
            }
        }
        self.flow_stats.total_nodes += self.flow_stats.nodes as u64;
    }
}

fn check_climb_speed(speed: Option<f32>) -> Result<(), NavError> {
    match speed {
        Some(v) if !(v.is_finite() && v >= 0.0) => {
            Err(NavError::BadProfile("climb speed must be 0 or more".into()))
        }
        _ => Ok(()),
    }
}

/// The agents in a part of the crowd's list, with their ids.
pub(crate) fn live<T>(
    part: &mut [Option<T>],
    offset: usize,
) -> impl Iterator<Item = (u32, &mut T)> {
    part.iter_mut()
        .enumerate()
        .filter_map(move |(i, a)| Some(((offset + i) as u32, a.as_mut()?)))
}

/// Runs `f` over the list in parts, on `jobs` when given.
pub(crate) fn each_agent<T: Send>(
    agents: &mut [Option<T>],
    jobs: Option<&JobSystem>,
    f: impl Fn(usize, &mut [Option<T>]) + Sync,
) {
    match jobs {
        Some(jobs) => jobs.parallel_chunks_mut(agents, AGENTS_PER_JOB, f),
        None => f(0, agents),
    }
}

/// Keeps one agent's way to its goal: joins its flow field once that reaches it, takes finished
/// path requests, and asks for a path when it needs one of its own.
fn plan(
    a: &mut CrowdAgent,
    id: CrowdAgentId,
    config: &CrowdConfig,
    field: Option<&SharedField>,
    mesh: &NavMesh,
    requests: &mut PathRequests,
    dt: f32,
) {
    let extents = config.path_extents;
    let replan_interval = config.replan_interval_s;
    a.ticks = a.ticks.wrapping_add(1);
    let point = match a.target {
        MoveTarget::Point(p) | MoveTarget::Direct(p) => Some(p),
        _ => None,
    };
    a.goal_pace.step(point, a.params.max_speed_mps, dt);
    a.held_s = if a.vel.length() < 0.5 * a.pref_vel.length() {
        a.held_s + dt
    } else {
        0.0
    };
    a.retry_s = (a.retry_s - dt).max(0.0);
    if a.poly.is_none_or(|p| !mesh.is_valid(p)) && a.travel.is_none() {
        a.poly = mesh
            .nearest_poly(a.params.layer, a.pos, extents, &a.params.filter)
            .map(|(p, _)| p);
    }
    if let (Some(field), true) = (field, a.travel.is_none()) {
        let covered = a.poly.is_some_and(|p| {
            field.live.covers(p) || field.live.cost_from(mesh, p, a.pos).is_some()
        });
        // The search may still reach it, or it stands on a tile that has just been swapped. An
        // agent a finished field does not cover is out of reach and plans for itself.
        let waiting = a.poly.is_some_and(|p| mesh.may_reach(p, field.goal.0))
            && field.pending(mesh)
            && (!field.live.is_complete()
                || (a.following && field.live.mesh_version() != mesh.version()));
        if covered || waiting {
            a.replan = false;
            if let Some(t) = a.ticket.take() {
                requests.cancel(t);
            }
        }
        if covered {
            if !a.following {
                a.following = true;
                a.corridor = None;
                a.partial = false;
                a.outbox.push(CrowdEvent::PathReady {
                    agent: id,
                    partial: false,
                });
                if a.state != AgentState::Arrived {
                    a.state = AgentState::Walking;
                }
            }
            return;
        }
        if waiting {
            if !a.following && a.corridor.is_none() && a.state != AgentState::Arrived {
                a.state = AgentState::WaitingForPath;
            }
            return;
        }
        if a.following {
            a.following = false;
            a.aim = None;
            a.in_sight = false;
            a.replan = true;
        }
    }
    if let Some(t) = a.ticket {
        match requests.poll(t) {
            PathPoll::Done(_) => {
                let res = requests.take(t);
                a.ticket = None;
                a.planned_goal = a.asked_goal.take();
                if let Some(res) = res {
                    match (res.status, res.corridor) {
                        (PathStatus::Complete | PathStatus::Partial, Some(mut c)) => {
                            let partial = res.status == PathStatus::Partial;
                            if a.travel.is_none() {
                                let _ = c.advance(mesh, a.pos, &a.params.filter);
                            }
                            a.corridor = Some(c);
                            a.partial = partial;
                            if a.travel.is_none() {
                                a.state = AgentState::Walking;
                            }
                            // A new path to a point it has arrived at does not arrive again.
                            if matches!(a.target, MoveTarget::Point(_)) {
                                a.goal_moved = true;
                            } else {
                                a.arrived_sent = false;
                            }
                            a.outbox.push(CrowdEvent::PathReady { agent: id, partial });
                        }
                        _ => {
                            let f = match res.status {
                                PathStatus::Failed(f) => f,
                                _ => PathFailure::Unreachable,
                            };
                            a.corridor = None;
                            if a.travel.is_none() {
                                a.state = AgentState::Failed(f);
                            }
                            a.retry_s = replan_interval;
                            a.outbox.push(CrowdEvent::PathFailed {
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
    if let Some(c) = a.corridor.as_mut().filter(|c| !c.is_valid(mesh))
        && c.repair(mesh, &filter, extents)
    {
        a.repairs += 1;
        a.walls_at = None;
    }
    let invalid = a.corridor.as_ref().is_some_and(|c| !c.is_valid(mesh));
    // A goal that moved: point the waiting request at it, or the end of the corridor when it
    // is still on the same polygon.
    if let Some(t) = a.ticket
        && !a.replan
        && a.asked_goal != Some(goal)
        && requests.retarget(t, a.pos, PathGoal::Point(goal))
    {
        a.asked_goal = Some(goal);
    }
    if a.planned_goal != Some(goal)
        && !a.partial
        && !a.replan
        && !invalid
        && let Some(c) = a.corridor.as_mut()
        && c.move_end(mesh, goal, f64::from(a.params.height_m) * 0.5)
    {
        a.planned_goal = Some(goal);
    }
    let drifted = a.state != AgentState::Arrived
        && a.planned_goal
            .is_some_and(|g| g.distance(goal) > REPLAN_DRIFT * a.pos.distance(goal));
    let stale_partial = a.partial
        && a.retry_s <= 0.0
        && a.corridor.as_ref().is_some_and(|c| {
            c.steps().is_empty() && dist_xz(c.target().relative_to(a.pos), Vec3::ZERO) < 1.0
        });
    let failed_retry = matches!(a.state, AgentState::Failed(_)) && a.retry_s <= 0.0;
    let need = invalid
        || drifted
        || stale_partial
        || failed_retry
        || (a.corridor.is_none() && !matches!(a.state, AgentState::Failed(_)));
    if a.replan
        && let Some(t) = a.ticket.take()
    {
        requests.cancel(t);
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
        a.asked_goal = Some(goal);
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

/// How fast a goal moves that a game sets again and again, such as a player that is chased.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct GoalPace {
    /// Where it was last seen to move to, how long ago, and how long it had stood before.
    at: Option<WorldPos>,
    age_s: f32,
    every_s: f32,
    /// On the ground plane, metres a second; zero for a goal that stands or has jumped.
    vel: Vec3,
}

impl GoalPace {
    /// A goal that stands for longer is a new one each time it is set, not one that moves. A game may
    /// well say only once a second where a player is.
    const STANDS_S: f32 = 1.05;
    /// Its speed is kept for at least so long: a game may say where it is at uneven times.
    const KEPT_S: f32 = 0.25;

    fn step(&mut self, goal: Option<WorldPos>, max_speed: f32, dt: f32) {
        self.age_s += dt;
        if self.at == goal {
            if self.age_s > (1.5 * self.every_s).max(Self::KEPT_S) {
                self.vel = Vec3::ZERO;
            }
            return;
        }
        self.vel = match (self.at, goal) {
            (Some(was), Some(now)) if self.age_s <= Self::STANDS_S => {
                let d = now.relative_to(was);
                let vel = Vec3::new(d.x, 0.0, d.z) * (1.0 / self.age_s.max(1e-4));
                // What is much faster than the agent has jumped.
                if vel.length() <= 2.0 * max_speed {
                    vel
                } else {
                    Vec3::ZERO
                }
            }
            _ => Vec3::ZERO,
        };
        (self.at, self.every_s, self.age_s) = (goal, self.age_s, 0.0);
    }
}

/// The velocity that takes the agent towards `p` at full speed, or slowing down to stop there: over the
/// last two radii, and from as far off as it needs to brake (NAV-36). It brakes less for a goal that
/// moves away, or it would hang back behind one that it chases.
fn toward(a: &CrowdAgent, p: WorldPos, slow: bool) -> Vec3 {
    /// The part of its acceleration that it means to brake with. The rest makes up for the tick that it
    /// is behind.
    const BRAKE: f32 = 0.8;
    let d = p.relative_to(a.pos);
    let d = Vec3::new(d.x, 0.0, d.z);
    let len = d.length();
    if len < 1e-4 {
        return Vec3::ZERO;
    }
    let full = a.params.max_speed_mps;
    let speed = if slow {
        let near = (len / (a.params.radius_m * 2.0).max(0.2)).min(1.0);
        let away = a.goal_pace.vel.dot(d * (1.0 / len)).max(0.0);
        (full * near).min(away + (2.0 * BRAKE * a.params.max_accel_mps2.max(0.0) * len).sqrt())
    } else {
        full
    };
    d * (speed / len)
}

/// Whether the agent is held up in a press of others. It then does not step out of dear ground: a press gets
/// loose by those who go round it there, and when all turn back to the road between two walls they stand
/// for good (NAV-38).
fn held_up(a: &CrowdAgent) -> bool {
    /// It is no press while an agent only turns or sets off, which takes longer with little acceleration.
    const PRESS_S: f32 = 0.3;
    let sets_off = 0.75 * a.params.max_speed_mps / a.params.max_accel_mps2.max(1e-3);
    a.held_s > PRESS_S.max(sets_off)
}

/// The velocity towards `p`, a corner of the way or a step out of dear ground: at full speed, but where
/// its `goal` comes right after, no faster than it may be that far from it.
fn out_of(a: &CrowdAgent, p: WorldPos, goal: Option<WorldPos>) -> Vec3 {
    let full = toward(a, p, false);
    let Some(goal) = goal else {
        return full;
    };
    let most = toward(a, goal, true).length();
    full * (most / full.length().max(1e-6)).min(1.0)
}

/// Close enough to a link's start to take it.
fn at_link(a: &CrowdAgent, distance: f32) -> bool {
    distance <= (a.params.radius_m * 1.5).max(0.3)
}

/// Sets the agent off along a link. False when the link cannot be taken now.
fn start_link(
    a: &mut CrowdAgent,
    id: CrowdAgentId,
    mesh: &NavMesh,
    (link, kind, reverse): (LinkId, NavLinkKind, bool),
    land: Option<PolyRef>,
) -> bool {
    if !mesh.link_passable(link, &a.params.filter) {
        return false;
    }
    let Some((_, s, _, e)) = mesh.link_ends(link) else {
        return false;
    };
    let (start, to) = if reverse { (e, s) } else { (s, e) };
    let cost = a.params.filter.link_costs.get(kind);
    let lip = mesh.link(link).map_or(0.0, |l| l.lip_m);
    let snap = mesh.link(link).map_or(0.0, |l| l.radius_m);
    let way = match kind {
        NavLinkKind::Climb => LinkWay::upright(a.pos, start, to, lip, snap.min(a.params.radius_m)),
        NavLinkKind::Ladder => LinkWay::upright(a.pos, start, to, 0.0, 0.0),
        _ => {
            let length = a.pos.distance(to) as f32;
            let duration = length / (a.params.max_speed_mps * cost.pace).max(0.1) + cost.settle_s;
            LinkWay::slide(a.pos, duration.max(1e-3))
        }
    };
    a.travel = Some(Travel::Link(LinkTravel {
        link,
        kind,
        reverse,
        start,
        to,
        land,
        way,
    }));
    a.state = AgentState::OnLink { link, kind };
    a.outbox.push(CrowdEvent::LinkStarted {
        agent: id,
        link,
        kind,
        anim_tag: mesh.link(link).and_then(|l| l.anim_tag.clone()),
    });
    true
}

fn arrive(a: &mut CrowdAgent, id: CrowdAgentId) {
    a.state = AgentState::Arrived;
    if !a.arrived_sent {
        a.arrived_sent = true;
        a.outbox.push(CrowdEvent::Arrived { agent: id });
    }
}

/// Steers an agent along its own corridor, or straight at a direct target.
fn steer(a: &mut CrowdAgent, id: CrowdAgentId, mesh: &NavMesh) {
    a.pref_vel = Vec3::ZERO;
    a.corner_dist = f32::MAX;
    if a.travel.is_some() {
        return;
    }
    match a.target {
        MoveTarget::None | MoveTarget::Stop => {}
        MoveTarget::Direct(p) => {
            if dist_xz(p.relative_to(a.pos), Vec3::ZERO) <= a.params.arrive_radius_m {
                if !a.arrived_sent {
                    arrive(a, id);
                }
            } else {
                a.state = AgentState::Walking;
                a.pref_vel = toward(a, p, true);
            }
        }
        MoveTarget::Point(_) | MoveTarget::FollowPath(_) => {
            let held = held_up(a);
            let Some(corridor) = a.corridor.as_mut() else {
                return;
            };
            if !corridor.is_valid(mesh) {
                return;
            }
            if a.ticks.is_multiple_of(4) {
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
            let reverse = corridor.next_link().is_some_and(|(_, _, r)| r);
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
            // The corridor may end where the goal was when it was planned; arriving is measured
            // against where the goal is now.
            let goal_d = match (a.target, a.planned_goal) {
                (MoveTarget::Point(now), Some(then)) => {
                    let end = next.pos.offset(now.relative_to(then));
                    dist_xz(end.relative_to(a.pos), Vec3::ZERO)
                }
                _ => d,
            };
            let there = next.kind == WaypointKind::Goal && goal_d <= a.params.arrive_radius_m;
            if std::mem::take(&mut a.goal_moved) && !there {
                a.arrived_sent = false;
            }
            if !there
                && !held
                && let Some(out) = steps_out_to(
                    mesh,
                    a.pos,
                    corridor.polys(),
                    corridor.steps(),
                    next.pos,
                    &a.params.filter,
                )
            {
                a.state = AgentState::Walking;
                a.corner_dist = dist_xz(out.relative_to(a.pos), Vec3::ZERO);
                let goal = (next.kind == WaypointKind::Goal).then_some(next.pos);
                a.pref_vel = out_of(a, out, goal);
                return;
            }
            match next.kind {
                WaypointKind::LinkStart { link, kind } => {
                    if !at_link(a, d) {
                        a.pref_vel = toward(a, next.pos, false);
                    } else if !start_link(a, id, mesh, (link, kind, reverse), None) {
                        a.replan = true;
                    }
                }
                WaypointKind::Goal => {
                    if !there {
                        a.state = AgentState::Walking;
                        a.pref_vel = toward(a, next.pos, true);
                    } else if !a.partial {
                        arrive(a, id);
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

/// Steers an agent by the flow field it shares: straight at its own goal when that is in plain
/// sight, else at the next corner of the field's way.
fn steer_by_field(
    a: &mut CrowdAgent,
    id: CrowdAgentId,
    field: &FlowField,
    mesh: &NavMesh,
    polys: &mut Vec<PolyRef>,
    steps: &mut Vec<crate::CorridorStep>,
) {
    a.pref_vel = Vec3::ZERO;
    a.corner_dist = f32::MAX;
    if a.travel.is_some() {
        return;
    }
    let (Some(poly), Some((goal_poly, goal))) = (a.poly, a.goal_at) else {
        return;
    };
    // Spread the dearer checks over the crowd.
    let turn = a.ticks.wrapping_add(id.0);
    let d = dist_xz(goal.relative_to(a.pos), Vec3::ZERO);
    if poly == goal_poly {
        a.in_sight = true;
    } else if d > SIGHT_RANGE_M {
        a.in_sight = false;
    } else if turn.is_multiple_of(8) {
        a.in_sight = sees(mesh, &a.params.filter, poly, a.pos, (goal_poly, goal)).is_some();
    }
    if !a.in_sight {
        let reached = |w: &Waypoint| dist_xz(w.pos.relative_to(a.pos), Vec3::ZERO) < 0.3;
        if turn.is_multiple_of(4) || a.aim.is_none_or(|aim| reached(&aim.waypoint)) {
            // Where the field has a gap (a tile just swapped) the agent holds its course.
            if let Some(aim) = field.aim(mesh, poly, a.pos, goal, !held_up(a), polys, steps) {
                a.aim = Some(aim);
            }
        }
    }
    let to_goal = a.in_sight || a.aim.is_some_and(|aim| aim.at_goal);
    let there =
        (to_goal || a.aim.is_some_and(|aim| aim.goal_next)) && d <= a.params.arrive_radius_m;
    if std::mem::take(&mut a.goal_moved) && !there {
        a.arrived_sent = false;
    }
    if there {
        a.corner_dist = d;
        // Where the goal left the mesh is not the goal: wait there without arriving.
        if a.goal_held {
            a.state = AgentState::Walking;
        } else {
            arrive(a, id);
        }
        return;
    }
    a.state = AgentState::Walking;
    if to_goal {
        a.corner_dist = d;
        a.pref_vel = toward(a, goal, true);
        return;
    }
    let Some(aim) = a.aim else {
        return;
    };
    let next = aim.waypoint;
    let d = dist_xz(next.pos.relative_to(a.pos), Vec3::ZERO);
    a.corner_dist = d;
    if let (WaypointKind::LinkStart { link, kind }, Some((reverse, land))) = (next.kind, aim.link)
        && at_link(a, d)
    {
        a.aim = None;
        start_link(a, id, mesh, (link, kind, reverse), Some(land));
        return;
    }
    a.pref_vel = out_of(a, next.pos, aim.goal_next.then_some(goal));
}

fn refresh_walls(a: &mut CrowdAgent, mesh: &NavMesh, tau_o: f32) {
    let Some(poly) = a.poly else {
        a.walls.clear();
        return;
    };
    let moved = a
        .walls_at
        .is_none_or(|w| dist_xz(w.relative_to(a.pos), Vec3::ZERO) > 0.25);
    if moved || a.ticks.is_multiple_of(8) {
        let range = a.params.radius_m + a.params.max_speed_mps * tau_o + 1.0;
        let mut walls = std::mem::take(&mut a.walls);
        mesh.walls_near(poly, a.pos, range, &a.params.filter, &mut walls);
        a.walls = walls;
        a.walls_at = Some(a.pos);
    } else if let Some(at) = a.walls_at {
        let shift = at.relative_to(a.pos);
        for w in &mut a.walls {
            w.0 += shift;
            w.1 += shift;
        }
        a.walls_at = Some(a.pos);
    }
}

/// Takes an agent on a link, or falling from one, a step along.
fn travel(
    a: &mut CrowdAgent,
    id: CrowdAgentId,
    mesh: &NavMesh,
    extents: Vec3,
    gravity: f32,
    dt: f32,
) {
    match a.travel.as_mut() {
        None => {}
        Some(Travel::Link(on)) => {
            let cost = a.params.filter.link_costs.get(on.kind);
            let speeds = ClimbSpeeds {
                walk: a.params.max_speed_mps.max(0.1),
                pace: (a.params.max_speed_mps * cost.pace).max(0.1),
                settle_s: cost.settle_s,
                set: a.params.climb_speed_mps,
            };
            let done = on.step(&mut a.pos, &mut a.vel, &speeds, dt);
            if !done {
                return;
            }
            let (link, reverse, to, land) = (on.link, on.reverse, on.to, on.land);
            a.travel = None;
            a.pos = to;
            a.vel = Vec3::ZERO;
            let nearest = || {
                mesh.nearest_poly(a.params.layer, to, extents, &a.params.filter)
                    .map(|(p, _)| p)
            };
            // A path that came in on the way may start with another link, or none.
            let step = crate::CorridorStep::Link { link, reverse };
            if a.corridor
                .as_mut()
                .filter(|c| c.steps().first() == Some(&step))
                .and_then(|c| c.finish_link(mesh))
                .is_some()
            {
                a.poly = a.corridor.as_ref().and_then(|c| c.polys().first().copied());
                a.state = AgentState::Walking;
            } else if a.following {
                a.poly = land.filter(|p| mesh.is_valid(*p)).or_else(nearest);
                a.state = AgentState::Walking;
            } else {
                a.poly = nearest();
                a.corridor = None;
                a.replan = true;
                a.state = a.between_paths();
            }
            a.outbox.push(CrowdEvent::LinkFinished { agent: id, link });
        }
        Some(Travel::Fall(fall)) => {
            let p = &a.params;
            let Some(landing) = fall.step(
                mesh,
                p.layer,
                &p.filter,
                extents,
                (p.max_speed_mps, gravity),
                dt,
                &mut a.pos,
                &mut a.vel,
            ) else {
                return;
            };
            a.travel = None;
            a.poly = landing.poly;
            a.vel = Vec3::ZERO;
            a.walls_at = None;
            a.outbox.push(CrowdEvent::Landed {
                agent: id,
                fell_m: landing.fell_m,
                speed_mps: landing.speed_mps,
            });
            a.state = a.between_paths();
            if matches!(a.target, MoveTarget::FollowPath(_)) && a.ticket.is_none() {
                let kept = a.corridor.as_mut().is_some_and(|c| {
                    c.polys().first().copied() == landing.poly
                        && c.is_valid(mesh)
                        && c.advance(mesh, a.pos, &a.params.filter) != CorridorEvent::Invalidated
                });
                if kept {
                    a.state = AgentState::Walking;
                } else {
                    let failure = PathFailure::Unreachable;
                    a.corridor = None;
                    a.state = AgentState::Failed(failure);
                    a.outbox.push(CrowdEvent::PathFailed { agent: id, failure });
                }
            }
        }
    }
}

/// Moves the agent by its new velocity, or along the link it is on.
fn integrate(
    a: &mut CrowdAgent,
    id: CrowdAgentId,
    mesh: &NavMesh,
    extents: Vec3,
    gravity: f32,
    dt: f32,
) {
    if a.travel.is_some() {
        travel(a, id, mesh, extents, gravity, dt);
        return;
    }
    let want = Vec3::new(a.next_vel.x, 0.0, a.next_vel.y);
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
    if !moved
        && let Some(poly) = a.poly.filter(|p| mesh.is_valid(*p))
        && let Ok((p, pos, _)) = mesh.move_along_surface(poly, a.pos, target, &filter)
    {
        a.pos = pos;
        a.poly = Some(p);
    }
    let actual = a.pos.relative_to(before) * (1.0 / dt);
    a.vel = Vec3::new(actual.x, 0.0, actual.z);
}
