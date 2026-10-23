//! ECS systems: `anim.evaluate` on the fixed tick and `anim.palette` in extract.
//!
//! `anim.evaluate` runs after physics, so it sees where the capsule ended up this tick. For each
//! entity with an [`AnimGraphInstance`] and a [`Pose`], in entity order:
//!
//! 1. Evaluate the graph (kernel jobs, or the calling thread with `anim.deterministic`). The
//!    root motion goes to the entity's [`RootMotionDelta`] for gameplay's next movement step,
//!    and notifies are sent as [`AnimNotifyEvent`]s.
//! 2. Gather foot probes for entities with a [`FootIk`] (within `anim.ik_budget_per_tick`) and
//!    raycast them through physics as one batch ([`cast_foot_probes`]), before any solve.
//! 3. Solve foot IK on the gathered hits (kernel jobs again), keeping the goals as [`IkGoals`].
//!
//! Each step is a profiler zone on the simulation job pool: [`SPAN_EVALUATE`],
//! [`SPAN_FOOT_PROBES`] and [`SPAN_IK`].
//!
//! The pose sits on the capsule: its model space is the entity's `WorldTransform`, so the
//! capsule is authoritative and animation follows it.

use std::sync::Arc;

use euc_ecs::{Component, Entity, Event, Resource, ScheduleLabel, SystemDesc, World};
use euc_kernel::JobSystem;
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{
    PhysicsWorld, QueryFilter, Ray, RayHit, SceneQuery, SimJobs, WorldTransform, PHYSICS_ACCESS,
    TRANSFORM_ACCESS,
};

use crate::clip::AnimNotify;
use crate::debug::IkGoals;
use crate::ik::{FootIk, FootProbe, GroundHit};
use crate::pose::{Placement, SkinningPalette};
use crate::{AnimConfig, AnimError, AnimGraphInstance, Pose};

/// System names, for ordering other systems around them.
pub const EVALUATE: &str = "anim.evaluate";
pub const PALETTE: &str = "anim.palette";
/// Access name the animation systems write.
pub const ANIM_ACCESS: &str = "euc_animation::Poses";
/// Profiler zones `anim.evaluate` opens on the simulation job pool, one per step.
pub const SPAN_EVALUATE: &str = "euc.animation.evaluate";
pub const SPAN_FOOT_PROBES: &str = "euc.animation.foot_probes";
pub const SPAN_IK: &str = "euc.animation.ik";
/// Characters per evaluation job.
const BATCH: usize = 32;

/// A notify one entity's graph emitted this tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AnimNotifyEvent {
    pub entity: Entity,
    pub notify: AnimNotify,
}

impl Event for AnimNotifyEvent {}

/// The notifies an entity's graph emitted on the last tick. Unlike [`AnimNotifyEvent`]s,
/// which a schedule run clears, these stay until the next evaluation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnimNotifies(pub Vec<AnimNotify>);

impl Component for AnimNotifies {}

/// Counters from the last `anim.evaluate`, for debug views and tests.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnimStats {
    pub evaluated: u32,
    pub ik_solves: u32,
    /// Characters skipped this tick because of a content error (they keep last tick's pose).
    pub errors: u32,
    pub last_error: Option<String>,
}

impl Resource for AnimStats {}

/// The camera position `anim.palette` writes palettes relative to. The renderer sets it
/// before extract; without it palettes are relative to the world origin.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PaletteCamera(pub WorldPos);

impl Resource for PaletteCamera {}

/// Installs the animation systems. Install it after `euc_physics::PhysicsPlugin` (and after
/// gameplay, so evaluation sees this tick's movement). A game's system that writes parameters
/// goes `add_system_before(EVALUATE, …)`; one that adjusts the evaluated pose goes
/// `add_system_after(EVALUATE, …)`.
#[derive(Clone, Copy, Debug, Default)]
pub struct AnimationPlugin {
    pub config: AnimConfig,
}

impl AnimationPlugin {
    pub fn install(&self, world: &mut World) {
        world.insert_resource(self.config);
        world.add_system_with(
            SystemDesc {
                name: EVALUATE,
                reads: &[PHYSICS_ACCESS, TRANSFORM_ACCESS],
                writes: &[ANIM_ACCESS],
            },
            evaluate_system,
        );
        world.add_scheduled_system(
            ScheduleLabel::Extract,
            SystemDesc {
                name: PALETTE,
                reads: &[TRANSFORM_ACCESS],
                writes: &[ANIM_ACCESS],
            },
            palette_system,
        );
    }
}

struct Job {
    entity: Entity,
    instance: AnimGraphInstance,
    pose: Pose,
    placement: Placement,
    foot: Option<FootIk>,
}

struct Evaluated {
    job: Job,
    notifies: Vec<AnimNotify>,
    probes: Option<[FootProbe; 2]>,
    goals: Option<IkGoals>,
    error: Option<AnimError>,
}

/// Turns a character's model about +Y relative to its entity, in radians. A glTF rig faces
/// +Z while engine entities face -Z (`Vec3::FORWARD`), so such a rig on a pawn uses `PI`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ModelFacing(pub f32);

impl Component for ModelFacing {}

/// Where an entity's pose sits: its `WorldTransform` (the capsule's feet and facing), turned by
/// its [`ModelFacing`]. Palettes, foot probes and root motion all use this.
pub fn placement_of(world: &World, entity: Entity) -> Placement {
    let facing = world.get::<ModelFacing>(entity).map_or(0.0, |f| f.0);
    let turn = Quat::from_axis_angle(Vec3::UP, facing);
    world
        .get::<WorldTransform>(entity)
        .map_or_else(Placement::default, |t| {
            Placement::new(t.position, crate::math::qmul(t.rotation, turn))
        })
}

// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
#[allow(deprecated)]
fn evaluate_system(world: &mut World) {
    let config = world.resource::<AnimConfig>().copied().unwrap_or_default();
    let dt = world
        .resource::<PhysicsWorld>()
        .map_or(1.0 / 60.0, |p| p.desc().tick_dt());
    let mut entities = world.entities_with::<AnimGraphInstance>();
    entities.sort_by_key(|e| e.to_bits());
    let jobs: Vec<Job> = entities
        .into_iter()
        .filter_map(|entity| {
            let mut instance = world.get::<AnimGraphInstance>(entity)?.clone();
            instance.root_motion_enabled = config.root_motion;
            Some(Job {
                entity,
                instance,
                pose: world.get::<Pose>(entity).cloned().unwrap_or_default(),
                placement: placement_of(world, entity),
                foot: world.get::<FootIk>(entity).cloned(),
            })
        })
        .collect();
    if jobs.is_empty() {
        return;
    }
    let pool = world
        .resource::<SimJobs>()
        .map(|j| Arc::clone(&j.0))
        .unwrap_or_else(|| Arc::new(JobSystem::new(0)));

    // 1. Graphs.
    let zone = pool.zone(SPAN_EVALUATE);
    let mut evaluated = pool.for_each_chunk(jobs, BATCH, config.deterministic, move |chunk| {
        chunk
            .into_iter()
            .map(|mut job| {
                let mut notifies = Vec::new();
                let error = job
                    .instance
                    .evaluate(dt, &mut job.pose, &mut notifies)
                    .err();
                let skeleton = &job.instance.graph().skeleton;
                let probes = match (&job.foot, &error) {
                    (Some(f), None) => Some(f.probes(&job.pose, skeleton, job.placement)),
                    _ => None,
                };
                Evaluated {
                    job,
                    notifies,
                    probes,
                    goals: None,
                    error,
                }
            })
            .collect()
    });
    drop(zone);

    // 2. Foot probes, gathered and cast before any solve, inside the IK budget: one batch a
    //    tick, a kernel-job raycast per group of probes that share a filter.
    let zone = pool.zone(SPAN_FOOT_PROBES);
    let mut budget = config.ik_budget_per_tick;
    let mut hits: Vec<Option<[Option<GroundHit>; 2]>> = vec![None; evaluated.len()];
    if let Some(physics) = world.resource::<PhysicsWorld>() {
        let down = Vec3::new(0.0, -1.0, 0.0);
        let mut casters = Vec::new();
        let mut requests = Vec::new();
        for (i, e) in evaluated.iter().enumerate() {
            let Some(probes) = e.probes else {
                continue;
            };
            if budget < 2 {
                continue;
            }
            budget -= 2;
            let mut filter = QueryFilter::default();
            if let Some(body) = physics.body_of(e.job.entity) {
                filter = filter.exclude_body(body);
            }
            casters.push(i);
            for p in probes {
                requests.push((Ray::new(p.origin, down, p.max_dist), filter));
            }
        }
        let cast = cast_foot_probes(&physics.query(), &pool, &requests);
        for (k, i) in casters.into_iter().enumerate() {
            let placement = evaluated[i].job.placement;
            hits[i] = Some(std::array::from_fn(|f| {
                cast[2 * k + f]
                    .as_ref()
                    .map(|h| FootIk::ground_hit(placement, h.position, h.normal))
            }));
        }
    }

    drop(zone);

    // 3. Foot IK on the gathered hits.
    let zone = pool.zone(SPAN_IK);
    let work: Vec<(Evaluated, Option<[Option<GroundHit>; 2]>)> =
        evaluated.drain(..).zip(hits).collect();
    let solved = pool.for_each_chunk(work, BATCH, config.deterministic, move |chunk| {
        chunk
            .into_iter()
            .map(|(mut e, hit)| {
                if let (Some(foot), Some(ground)) = (e.job.foot.as_mut(), hit) {
                    let skeleton = Arc::clone(&e.job.instance.graph().skeleton);
                    let placement = e.job.placement;
                    match foot.solve(&mut e.job.pose, &skeleton, placement, &ground, dt) {
                        Ok(report) => e.goals = Some(IkGoals(report.targets)),
                        Err(err) => {
                            e.error.get_or_insert(err);
                        }
                    }
                }
                e
            })
            .collect()
    });
    drop(zone);

    let mut stats = AnimStats {
        ik_solves: config.ik_budget_per_tick - budget,
        ..AnimStats::default()
    };
    for e in solved {
        let entity = e.job.entity;
        stats.evaluated += 1;
        if let Some(err) = e.error {
            // A content error keeps last tick's pose; it never panics the tick.
            stats.errors += 1;
            stats.last_error = Some(format!("{entity:?}: {err}"));
            let _ = world.insert(entity, e.job.instance);
            continue;
        }
        let delta = e.job.instance.root_motion();
        let _ = world.insert(entity, e.job.pose);
        if let Some(foot) = e.job.foot {
            let _ = world.insert(entity, foot);
        }
        if let Some(goals) = e.goals {
            let _ = world.insert(entity, goals);
        }
        let _ = world.insert(entity, e.job.instance);
        let _ = world.insert(entity, delta);
        for notify in &e.notifies {
            world.send_event(AnimNotifyEvent {
                entity,
                notify: *notify,
            });
        }
        let _ = world.insert(entity, AnimNotifies(e.notifies));
    }
    world.insert_resource(stats);
}

/// Casts foot probes as one batch: requests that share a filter go to one
/// [`SceneQuery::batch_raycast`] on kernel jobs, in the order each filter first appears.
/// Results come back in request order and match one [`SceneQuery::raycast`] per request.
pub fn cast_foot_probes(
    query: &SceneQuery,
    jobs: &JobSystem,
    requests: &[(Ray, QueryFilter)],
) -> Vec<Option<RayHit>> {
    let mut groups: Vec<(QueryFilter, Vec<usize>)> = Vec::new();
    for (i, (_, filter)) in requests.iter().enumerate() {
        match groups.iter_mut().find(|(f, _)| f == filter) {
            Some((_, members)) => members.push(i),
            None => groups.push((*filter, vec![i])),
        }
    }
    let mut out = vec![None; requests.len()];
    let mut results = Vec::new();
    for (filter, members) in groups {
        let rays: Vec<Ray> = members.iter().map(|i| requests[*i].0).collect();
        results.clear();
        results.resize(rays.len(), None);
        query.batch_raycast(jobs, &rays, &filter, &mut results);
        for (i, hit) in members.into_iter().zip(results.drain(..)) {
            out[i] = hit;
        }
    }
    out
}

// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
#[allow(deprecated)]
fn palette_system(world: &mut World) {
    let camera = world
        .resource::<PaletteCamera>()
        .copied()
        .unwrap_or_default()
        .0;
    let mut entities = world.entities_with::<Pose>();
    entities.sort_by_key(|e| e.to_bits());
    for entity in entities {
        let Some(skeleton) = world
            .get::<AnimGraphInstance>(entity)
            .map(|i| Arc::clone(&i.graph().skeleton))
        else {
            continue;
        };
        let placement = placement_of(world, entity);
        let mut palette = world
            .get::<SkinningPalette>(entity)
            .cloned()
            .unwrap_or_default();
        if let Some(pose) = world.get::<Pose>(entity) {
            pose.write_palette(&skeleton, placement, camera, &mut palette);
        }
        let _ = world.insert(entity, palette);
    }
}
