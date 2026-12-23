//! The motion matcher (ANIM-10): when a matched character searches, when it switches, how it
//! plays and crossfades, its goal, and `anim.motion_match`. `reviews/p5/anim10-ruling.md` (R6
//! to R9).

use std::sync::Arc;

use euc_ecs::{Component, Entity, QueryState, With, World};
use euc_physics::PhysicsWorld;

use crate::motion::{MatchHit, MotionClipId, MotionDatabase, MotionQuery, MOTION_GOAL_START};
use crate::{
    placement_of, AnimConfig, AnimError, AnimGraphInstance, AnimLod, AnimLodPin, AnimLodViewer,
    AnimStats, Pose, RootMotionDelta, MOTION_FEATURES,
};

/// System name, for ordering other systems around it.
pub const MOTION_MATCH: &str = "anim.motion_match";

/// A matched character's tuning, like a graph's crossfade times.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionMatchConfig {
    /// Seconds between searches.
    pub search_interval_s: f32,
    /// A new match must lower the cost by this fraction to switch.
    pub min_gain: f32,
    /// A one-shot with less than this left must switch at its next search.
    pub end_margin_s: f32,
    /// A hit this close to the playing time in the playing clip keeps it.
    pub same_clip_window_s: f32,
    /// Crossfade length.
    pub blend_s: f32,
}

impl Default for MotionMatchConfig {
    fn default() -> Self {
        Self {
            search_interval_s: 0.1,
            min_gain: 0.10,
            end_margin_s: 0.2,
            same_clip_window_s: 0.2,
            blend_s: 0.2,
        }
    }
}

/// Whether a matcher wants to search.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionSearchNeed {
    No,
    /// The search interval has passed.
    Due,
    /// The playing one-shot is ending.
    Forced,
}

/// What a search decided.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MatchDecision {
    /// The database has no candidate for the query; playing on.
    NoCandidate,
    /// The playing clip stays.
    Keep { current_cost: f32 },
    /// The matcher crossfades to the hit.
    Switch {
        to: MatchHit,
        gain: f32,
        forced: bool,
    },
}

/// The desired future trajectory, in the matched character's model frame (`placement_of`), at
/// [`crate::MOTION_FUTURE_S`]. A game writes it before `anim.evaluate`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionGoal {
    /// xz positions.
    pub positions: [[f32; 2]; 3],
    /// xz unit forward vectors.
    pub facings: [[f32; 2]; 3],
}

impl Component for MotionGoal {}

impl MotionGoal {
    /// The goal with each facing made a unit vector (a zero or non-finite one becomes +Z) and
    /// each non-finite position made 0.
    pub fn new(positions: [[f32; 2]; 3], facings: [[f32; 2]; 3]) -> Self {
        Self {
            positions: positions.map(|p| {
                if p[0].is_finite() && p[1].is_finite() {
                    p
                } else {
                    [0.0, 0.0]
                }
            }),
            facings: facings.map(|f| {
                let len = (f[0] * f[0] + f[1] * f[1]).sqrt();
                if len.is_finite() && len > 0.0 {
                    [f[0] / len, f[1] / len]
                } else {
                    [0.0, 1.0]
                }
            }),
        }
    }

    /// A steady velocity (model xz, m/s) turning at `turn_rate` rad/s about +Y, integrated in
    /// 1/60 s steps from the origin, the facing turning from +Z at the same rate. A positive
    /// rate turns as a fixture clip's positive `turn` does.
    pub fn steady(velocity: [f32; 2], turn_rate: f32) -> Self {
        let v = if velocity[0].is_finite() && velocity[1].is_finite() {
            velocity
        } else {
            [0.0, 0.0]
        };
        let w = if turn_rate.is_finite() {
            turn_rate
        } else {
            0.0
        };
        const H: f32 = 1.0 / 60.0;
        const MARKS: [usize; 3] = [12, 30, 60];
        let (mut x, mut z) = (0.0f32, 0.0f32);
        let mut positions = [[0.0; 2]; 3];
        let mut facings = [[0.0, 1.0]; 3];
        let mut next = 0;
        for step in 0..60 {
            let yaw = w * H * (step as f32 + 0.5);
            let (s, c) = (euc_math::det::sin(yaw), euc_math::det::cos(yaw));
            x += (v[0] * c + v[1] * s) * H;
            z += (v[1] * c - v[0] * s) * H;
            if step + 1 == MARKS[next] {
                let at = w * H * MARKS[next] as f32;
                positions[next] = [x, z];
                facings[next] = [euc_math::det::sin(at), euc_math::det::cos(at)];
                next += 1;
            }
        }
        Self::new(positions, facings)
    }
}

#[derive(Clone, Copy, Debug)]
enum FadeFrom {
    Clip {
        clip: MotionClipId,
        time_s: f32,
    },
    /// The blended pose when a fade was interrupted, in `frozen`. It has no root motion.
    Frozen,
}

#[derive(Clone, Copy, Debug)]
struct Fade {
    from: FadeFrom,
    elapsed_s: f32,
}

/// One matched character: its database, the clip and time it plays, and its crossfade.
#[derive(Clone, Debug)]
pub struct MotionMatcher {
    database: Arc<MotionDatabase>,
    config: MotionMatchConfig,
    clip: MotionClipId,
    time_s: f32,
    since_search_s: f32,
    fade: Option<Fade>,
    /// Whether the last advance stripped the root (a frozen pose is made the same way).
    root_motion: bool,
    incoming: Pose,
    outgoing: Pose,
    frozen: Pose,
}

impl Component for MotionMatcher {}

fn step_time(time_s: f32, dt: f32, duration: f32, looping: bool) -> f32 {
    if duration <= 0.0 {
        return 0.0;
    }
    if looping {
        (time_s + dt).rem_euclid(duration)
    } else {
        (time_s + dt).min(duration)
    }
}

impl MotionMatcher {
    /// A matcher playing `clip` from `time_s`, due to search at once.
    pub fn new(
        database: Arc<MotionDatabase>,
        config: MotionMatchConfig,
        clip: MotionClipId,
        time_s: f32,
    ) -> Result<Self, AnimError> {
        let Some(c) = database.clip(clip) else {
            return Err(AnimError::Motion(format!("no clip {}", clip.0)));
        };
        let values = [
            config.search_interval_s,
            config.min_gain,
            config.end_margin_s,
            config.same_clip_window_s,
            config.blend_s,
        ];
        if values.iter().any(|v| !(v.is_finite() && *v >= 0.0)) || config.min_gain > 1.0 {
            return Err(AnimError::Motion(format!(
                "matcher config {config:?} has a value that is negative, not finite, or a gain over 1"
            )));
        }
        let time_s = if time_s.is_finite() { time_s } else { 0.0 };
        let time_s = step_time(time_s, 0.0, c.clip.duration_s, c.looping).max(0.0);
        let skeleton = Arc::clone(database.skeleton());
        Ok(Self {
            database,
            config,
            clip,
            time_s,
            since_search_s: f32::INFINITY,
            fade: None,
            root_motion: true,
            incoming: Pose::rest(&skeleton),
            outgoing: Pose::rest(&skeleton),
            frozen: Pose::rest(&skeleton),
        })
    }

    pub fn database(&self) -> &Arc<MotionDatabase> {
        &self.database
    }

    pub fn config(&self) -> &MotionMatchConfig {
        &self.config
    }

    /// The clip playing (the incoming one during a crossfade) and its time.
    pub fn current(&self) -> (MotionClipId, f32) {
        (self.clip, self.time_s)
    }

    /// Seconds since the last search; infinite before the first.
    pub fn since_search_s(&self) -> f32 {
        self.since_search_s
    }

    /// Incoming weight of a crossfade; 1 when none is running.
    pub fn fade_weight(&self) -> f32 {
        match self.fade {
            None => 1.0,
            Some(_) if self.config.blend_s <= 0.0 => 1.0,
            Some(f) => (f.elapsed_s / self.config.blend_s).min(1.0),
        }
    }

    fn playing(&self) -> (&crate::AnimClip, bool) {
        // `new` checked the id, and the database never changes.
        let c = &self.database.clips()[usize::from(self.clip.0)];
        (&c.clip, c.looping)
    }

    pub fn need(&self) -> MotionSearchNeed {
        let (clip, looping) = self.playing();
        if !looping && clip.duration_s - self.time_s < self.config.end_margin_s {
            MotionSearchNeed::Forced
        } else if self.since_search_s >= self.config.search_interval_s {
            MotionSearchNeed::Due
        } else {
            MotionSearchNeed::No
        }
    }

    fn current_row(&self) -> u32 {
        self.database.row_at(self.clip, self.time_s).unwrap_or(0)
    }

    /// The query: the current-state half of the row nearest the playing time, and the goal.
    pub fn query_for(&self, goal: &MotionGoal) -> MotionQuery {
        let mut features = self
            .database
            .features(self.current_row())
            .unwrap_or([0.0; MOTION_FEATURES]);
        for i in 0..3 {
            features[MOTION_GOAL_START + 2 * i] = goal.positions[i][0];
            features[MOTION_GOAL_START + 1 + 2 * i] = goal.positions[i][1];
            features[MOTION_GOAL_START + 6 + 2 * i] = goal.facings[i][0];
            features[MOTION_GOAL_START + 7 + 2 * i] = goal.facings[i][1];
        }
        MotionQuery { features }
    }

    /// Whether `hit` replaces what is playing: a hit in the playing clip near the playing time
    /// keeps it; a forced need switches; otherwise only a gain of at least `min_gain` does.
    pub fn decide(&self, query: &MotionQuery, hit: Option<MatchHit>) -> MatchDecision {
        let Some(hit) = hit else {
            return MatchDecision::NoCandidate;
        };
        let row = self.current_row();
        let c = self.database.cost(query, row);
        let (clip, looping) = self.playing();
        if hit.clip == self.clip {
            let mut gap = (hit.time_s - self.time_s).abs();
            if looping && clip.duration_s > 0.0 {
                gap = gap.min(clip.duration_s - gap);
            }
            if gap <= self.config.same_clip_window_s {
                return MatchDecision::Keep { current_cost: c };
            }
        }
        let gain = if c == 0.0 || !self.database.is_candidate(row) {
            1.0
        } else {
            (c - hit.cost) / c
        };
        if self.need() == MotionSearchNeed::Forced {
            return MatchDecision::Switch {
                to: hit,
                gain,
                forced: true,
            };
        }
        if hit.cost <= c * (1.0 - self.config.min_gain) {
            MatchDecision::Switch {
                to: hit,
                gain,
                forced: false,
            }
        } else {
            MatchDecision::Keep { current_cost: c }
        }
    }

    /// Searches toward `goal` and switches if [`MotionMatcher::decide`] says so. Restarts the
    /// search interval whatever it decides.
    pub fn search(&mut self, goal: &MotionGoal) -> MatchDecision {
        let query = self.query_for(goal);
        let hit = self.database.query(&query);
        let decision = self.decide(&query, hit);
        if let MatchDecision::Switch { to, .. } = decision {
            self.switch_to(to.clip, to.time_s);
        }
        self.since_search_s = 0.0;
        decision
    }

    /// Samples `clip` at `time_s` into `out`, stripping the root when `strip`.
    fn sample_into(
        database: &MotionDatabase,
        clip: MotionClipId,
        time_s: f32,
        strip: bool,
        out: &mut Pose,
    ) -> Result<(), AnimError> {
        let skeleton = database.skeleton();
        let c = &database.clips()[usize::from(clip.0)].clip;
        c.sample(skeleton, time_s, out)?;
        if strip {
            c.strip_root(skeleton, time_s, out);
        }
        Ok(())
    }

    /// Starts a crossfade to `clip` at `time_s`. During a fade, the pose drawn now is frozen
    /// and faded out of.
    fn switch_to(&mut self, clip: MotionClipId, time_s: f32) {
        let w = self.fade_weight();
        let from = match self.fade {
            Some(fade) if w < 1.0 => {
                let strip = self.root_motion;
                let frozen = Self::sample_into(
                    &self.database,
                    self.clip,
                    self.time_s,
                    strip,
                    &mut self.incoming,
                )
                .and_then(|()| match fade.from {
                    FadeFrom::Clip { clip, time_s } => {
                        Self::sample_into(&self.database, clip, time_s, strip, &mut self.outgoing)
                            .map(|()| self.frozen.copy_from(&self.outgoing))
                    }
                    FadeFrom::Frozen => Ok(()),
                });
                if frozen.is_ok() {
                    self.frozen.blend_toward(&self.incoming, w);
                }
                FadeFrom::Frozen
            }
            _ => FadeFrom::Clip {
                clip: self.clip,
                time_s: self.time_s,
            },
        };
        self.fade = Some(Fade {
            from,
            elapsed_s: 0.0,
        });
        self.clip = clip;
        self.time_s = time_s;
    }

    /// Advances by `dt`, writes the pose and returns the tick's root motion (zero with
    /// `root_motion` off, when nothing is stripped). Allocates nothing once `out` has the
    /// skeleton's joint count.
    pub fn advance(
        &mut self,
        dt: f32,
        root_motion: bool,
        out: &mut Pose,
    ) -> Result<RootMotionDelta, AnimError> {
        let dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };
        self.root_motion = root_motion;
        let db = Arc::clone(&self.database);
        let skeleton = db.skeleton();
        let span = |clip: MotionClipId, time_s: f32| -> (RootMotionDelta, f32) {
            let c = &db.clips()[usize::from(clip.0)];
            let delta = if root_motion {
                c.clip.root_delta_span(skeleton, time_s, dt, c.looping)
            } else {
                RootMotionDelta::default()
            };
            (delta, step_time(time_s, dt, c.clip.duration_s, c.looping))
        };
        let (delta_in, time_in) = span(self.clip, self.time_s);
        self.time_s = time_in;
        let mut delta_out = RootMotionDelta::default();
        if let Some(fade) = &mut self.fade {
            fade.elapsed_s += dt;
            if let FadeFrom::Clip { clip, time_s } = &mut fade.from {
                let (d, t) = span(*clip, *time_s);
                delta_out = d;
                *time_s = t;
            }
        }
        self.since_search_s += dt;
        let w = self.fade_weight();
        Self::sample_into(&db, self.clip, self.time_s, root_motion, &mut self.incoming)?;
        if w >= 1.0 {
            self.fade = None;
            out.copy_from(&self.incoming);
            return Ok(delta_in);
        }
        match self.fade.map(|f| f.from) {
            Some(FadeFrom::Clip { clip, time_s }) => {
                Self::sample_into(&db, clip, time_s, root_motion, &mut self.outgoing)?;
                out.copy_from(&self.outgoing);
            }
            _ => out.copy_from(&self.frozen),
        }
        out.blend_toward(&self.incoming, w);
        let mut delta = RootMotionDelta::default();
        delta.add_scaled(&delta_out, 1.0 - w);
        delta.add_scaled(&delta_in, w);
        Ok(delta)
    }
}

/// `anim.motion_match`: plays every matched character and searches for at most
/// `anim.motion_queries_per_tick` of them, Full-rate only. Keeps its query and lists between
/// ticks.
#[derive(Default)]
pub(crate) struct MotionMatchStep {
    matched: Option<QueryState<Entity, With<MotionMatcher>>>,
    list: Vec<Entity>,
    /// Due searches: entity, forced, seconds since the last search.
    due: Vec<(Entity, bool, f32)>,
}

impl MotionMatchStep {
    pub(crate) fn run(&mut self, world: &mut World) {
        let matched = self.matched.get_or_insert_with(|| QueryState::new(world));
        self.list.clear();
        self.list.extend(matched.iter(world));
        if self.list.is_empty() {
            return;
        }
        self.list.sort_unstable_by_key(|e| e.to_bits());
        let config = world.resource::<AnimConfig>().copied().unwrap_or_default();
        let dt = world
            .resource::<PhysicsWorld>()
            .map_or(1.0 / 60.0, |p| p.desc().tick_dt());
        let viewer = world.resource::<AnimLodViewer>().map(|v| v.0);
        let mut counts = Counts::default();

        self.due.clear();
        for &entity in &self.list {
            if world.get::<AnimGraphInstance>(entity).is_some() {
                counts.errors += 1;
                counts.last_error = Some(entity);
                continue;
            }
            let lod = world.get::<AnimLodPin>(entity).map(|p| p.0).or_else(|| {
                let at = placement_of(world, entity).position;
                viewer.map(|v| config.lod.lod_at(at.relative_to(v).length() as f64))
            });
            if lod.unwrap_or(AnimLod::Full) != AnimLod::Full
                || world.get::<MotionGoal>(entity).is_none()
            {
                continue;
            }
            let Some(m) = world.get::<MotionMatcher>(entity) else {
                continue;
            };
            match m.need() {
                MotionSearchNeed::No => {}
                need => {
                    self.due
                        .push((entity, need == MotionSearchNeed::Forced, m.since_search_s()))
                }
            }
        }
        // Forced first, then the longest waiting, then entity order.
        self.due.sort_unstable_by(|a, b| {
            b.1.cmp(&a.1)
                .then(b.2.total_cmp(&a.2))
                .then(a.0.to_bits().cmp(&b.0.to_bits()))
        });
        let cap = config.motion_queries_per_tick as usize;
        for (i, &(entity, _, _)) in self.due.iter().enumerate() {
            if i >= cap {
                counts.deferred += 1;
                continue;
            }
            let Some(goal) = world.get::<MotionGoal>(entity).copied() else {
                continue;
            };
            let Some(m) = world.get_mut::<MotionMatcher>(entity) else {
                continue;
            };
            counts.queries += 1;
            if let MatchDecision::Switch { .. } = m.search(&goal) {
                counts.switches += 1;
            }
        }

        for &entity in &self.list {
            if world.get::<AnimGraphInstance>(entity).is_some() {
                continue;
            }
            let mut pose = world
                .get_mut::<Pose>(entity)
                .map(std::mem::take)
                .unwrap_or_default();
            let Some(m) = world.get_mut::<MotionMatcher>(entity) else {
                continue;
            };
            counts.matched += 1;
            match m.advance(dt, config.root_motion, &mut pose) {
                Ok(delta) => {
                    put(world, entity, pose);
                    put(world, entity, delta);
                }
                Err(err) => {
                    counts.advance_errors += 1;
                    counts.advance_error = Some((entity, err));
                    put(world, entity, pose);
                    put(world, entity, RootMotionDelta::default());
                }
            }
        }

        if world.resource::<AnimStats>().is_none() {
            world.insert_resource(AnimStats::default());
        }
        if let Some(stats) = world.resource_mut::<AnimStats>() {
            stats.motion_matched += counts.matched;
            stats.motion_queries += counts.queries;
            stats.motion_switches += counts.switches;
            stats.motion_queries_deferred += counts.deferred;
            stats.errors += counts.errors + counts.advance_errors;
            if let Some(entity) = counts.last_error {
                stats.last_error = Some(format!(
                    "{entity:?}: a MotionMatcher beside an AnimGraphInstance is refused; the \
                     graph runs"
                ));
            }
            if let Some((entity, err)) = counts.advance_error {
                stats.last_error = Some(format!("{entity:?}: MotionMatcher: {err}"));
            }
        }
    }
}

#[derive(Default)]
struct Counts {
    matched: u32,
    queries: u32,
    switches: u32,
    deferred: u32,
    errors: u32,
    last_error: Option<Entity>,
    advance_errors: u32,
    advance_error: Option<(Entity, AnimError)>,
}

/// Writes a component in place when the entity has one, so its buffers are reused.
fn put<T: Component>(world: &mut World, entity: Entity, value: T) {
    match world.get_mut::<T>(entity) {
        Some(slot) => *slot = value,
        None => {
            let _ = world.insert(entity, value);
        }
    }
}
