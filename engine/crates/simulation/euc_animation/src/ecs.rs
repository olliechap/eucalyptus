//! ECS systems: `anim.evaluate` on the fixed tick and `anim.palette` in extract.
//!
//! `anim.evaluate` runs after `physics.sync_out` in every world (ANIM-21), so it sees where the
//! capsule ended up this tick and reads this tick's movement. For each entity with an
//! [`AnimGraphInstance`] and a [`Pose`], in entity order:
//!
//! 1. Evaluate the graph (kernel jobs, or the calling thread with `anim.deterministic`). The
//!    root motion goes to the entity's [`RootMotionDelta`] for gameplay's next movement step,
//!    and notifies are sent as [`AnimNotifyEvent`]s. A character at a reduced rate
//!    ([`crate::AnimLod`]) runs only on its turn and blends between evaluations otherwise.
//!    Before that, crowd characters move between a clip phase and a graph and their
//!    [`crate::PhaseOnly`] phases advance (`crowd.rs`, ANIM-11).
//! 2. Gather foot probes for entities with a [`FootIk`] (within `anim.ik_budget_per_tick`) and
//!    raycast them through physics as one batch ([`cast_foot_probes`]), before any solve.
//! 3. Solve foot IK on the gathered hits (kernel jobs again), keeping the goals as [`IkGoals`].
//!
//! An entity with an [`AnimExternalStep`] has its graph's logic stepped elsewhere (gameplay's
//! prediction step, ANIM-20a): step 1 only poses it, at Full, from its current logic state
//! ([`AnimGraphInstance::pose_drawn`]), and writes no [`RootMotionDelta`] or notifies for it.
//! Steps 2 and 3, the previous pose and `anim.sockets` run for it as for any other.
//!
//! `anim.mounts`, `anim.aim` ([`crate::AimLayers`]) and `anim.sockets` follow it in that order.
//!
//! Each step is a profiler zone on the simulation job pool: [`SPAN_EVALUATE`],
//! [`SPAN_FOOT_PROBES`] and [`SPAN_IK`].
//!
//! The pose sits on the capsule: its model space is the entity's `WorldTransform`, so the
//! capsule is authoritative and animation follows it.
//!
//! A collider posed from a bone (`physics.pose_colliders` runs before `physics.sync_in`) reads
//! the pose of tick T−1 on tick T, on servers and clients alike, because the tick's
//! evaluation comes after the step.

use std::sync::Arc;

use euc_ecs::{Component, Entity, Event, Resource, ScheduleLabel, SystemDesc, World};
use euc_kernel::JobSystem;
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{
    drawn_snaps, drawn_transform, PhysicsWorld, QueryFilter, Ray, RayHit, SceneQuery, SimJobs,
    WorldTransform, PHYSICS_ACCESS, SYNC_OUT, TRANSFORM_ACCESS,
};

use crate::clip::{AnimNotify, RootMotionDelta};
use crate::debug::IkGoals;
use crate::graph::BoundGraph;
use crate::ik::{FootIk, FootProbe, GroundHit};
use crate::instance::HotReloadReport;
use crate::pose::{Placement, SkinningPalette};
use crate::tick_pose::{drawn_parts, record_poses, register_previous_pose};
use crate::{
    AnimConfig, AnimError, AnimExternalStep, AnimGraphInstance, AnimLod, AnimLodClock, AnimLodPin,
    AnimLodState, AnimLodViewer, MotionWarp, Pose,
};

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

/// An edited graph for an entity, swapped in by the next `anim.evaluate` before it evaluates
/// ([`AnimGraphInstance::hot_reload`]), so the swap falls on a tick boundary. The component is
/// removed and the report left as an [`AnimHotReloaded`].
#[derive(Clone, Debug)]
pub struct AnimGraphReload(pub Arc<BoundGraph>);

impl Component for AnimGraphReload {}

/// What the last hot reload of an entity's graph could not carry over.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnimHotReloaded(pub HotReloadReport);

impl Component for AnimHotReloaded {}

/// Counters from the last `anim.evaluate`, for debug views and tests.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnimStats {
    pub evaluated: u32,
    pub ik_solves: u32,
    /// Characters skipped this tick because of a content error (they keep last tick's pose).
    pub errors: u32,
    pub last_error: Option<String>,
    /// Characters at each rate this tick, by [`AnimLod::index`] (PhaseOnly counts crowds).
    pub lods: [u32; 4],
    /// Reduced-rate characters that blended this tick instead of evaluating.
    pub interpolated: u32,
    /// Graphs swapped by an [`AnimGraphReload`] this tick.
    pub hot_reloads: u32,
    /// Socket followers `anim.sockets` could not place this tick (they keep their last
    /// transform; [`crate::SocketFollower`]).
    pub socket_errors: u32,
    /// Riders `anim.mounts` could not seat or lean this tick (they keep their last transform;
    /// [`crate::RiderSeat`]).
    pub mount_errors: u32,
    /// Characters `anim.aim` could not aim this tick (they keep their animated pose;
    /// [`crate::AimLayers`]).
    pub aim_errors: u32,
    /// Crowd characters given a graph this tick ([`crate::CrowdAnim`], ANIM-11).
    pub crowd_promoted: u32,
    /// Crowd characters returned to a phase this tick.
    pub crowd_demoted: u32,
    /// Crowd characters due a graph but over `anim.crowd_promotions_per_tick`; they wait.
    pub crowd_promotions_deferred: u32,
    /// Crowd characters due a phase whose graph is not settled yet; they wait.
    pub crowd_demotions_waiting: u32,
    /// Matched characters `anim.motion_match` played this tick ([`crate::MotionMatcher`],
    /// ANIM-10). They are not counted in `lods`.
    pub motion_matched: u32,
    /// Motion-matching searches this tick (at most `anim.motion_queries_per_tick`).
    pub motion_queries: u32,
    /// Searches that switched clip or time.
    pub motion_switches: u32,
    /// Matched characters due a search but over the cap; they wait.
    pub motion_queries_deferred: u32,
    /// PhaseOnly characters (with or without a [`crate::CrowdAnim`]) crossfading after this
    /// tick's advance ([`crate::PhaseOnly::crossfade_to`], ANIM-27).
    pub crowd_fading: u32,
    /// Crowd characters promoted this tick while their PhaseOnly crossfaded: the fade goes with
    /// the PhaseOnly (ANIM-27).
    pub crowd_fades_dropped: u32,
}

impl Resource for AnimStats {}

/// The camera position `anim.palette` writes palettes relative to. The renderer sets it
/// before extract; without it palettes are relative to the world origin.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PaletteCamera(pub WorldPos);

impl Resource for PaletteCamera {}

/// Installs the animation systems. `anim.evaluate` is anchored after `physics.sync_out`, so it
/// sees this tick's movement whatever order the plugins are installed in. A game's system that
/// writes parameters from movement goes `add_system_between(SYNC_OUT, EVALUATE, …)`; one that
/// adjusts the evaluated pose goes `add_system_after(EVALUATE, …)`, ordered after
/// [`crate::MOTION_MATCH`] (`anim.motion_match`, between `anim.evaluate` and `anim.mounts`), so
/// it sees matched characters' poses too.
#[derive(Clone, Copy, Debug, Default)]
pub struct AnimationPlugin {
    pub config: AnimConfig,
}

impl AnimationPlugin {
    pub fn install(&self, world: &mut World) {
        world.insert_resource(self.config);
        register_previous_pose(world);
        world.add_system_after(
            SYNC_OUT,
            SystemDesc {
                name: EVALUATE,
                reads: &[PHYSICS_ACCESS, TRANSFORM_ACCESS],
                writes: &[ANIM_ACCESS],
            },
            {
                let mut crowd = crate::crowd::CrowdStep::default();
                move |world: &mut World| evaluate_system(world, &mut crowd)
            },
        );
        world.add_system_between(
            EVALUATE,
            crate::socket::SOCKETS,
            SystemDesc {
                name: crate::mount::MOUNTS,
                reads: &[PHYSICS_ACCESS],
                writes: &[ANIM_ACCESS, TRANSFORM_ACCESS],
            },
            {
                let mut mounts = crate::mount::Mounts::default();
                move |world: &mut World| mounts.run(world)
            },
        );
        world.add_system_between(
            crate::mount::MOUNTS,
            crate::socket::SOCKETS,
            SystemDesc {
                name: crate::aim_layers::AIM,
                reads: &[PHYSICS_ACCESS, TRANSFORM_ACCESS],
                writes: &[ANIM_ACCESS],
            },
            {
                let mut aims = crate::aim_layers::Aims::default();
                move |world: &mut World| aims.run(world)
            },
        );
        world.add_system_between(
            EVALUATE,
            crate::mount::MOUNTS,
            SystemDesc {
                name: crate::matcher::MOTION_MATCH,
                reads: &[PHYSICS_ACCESS],
                writes: &[ANIM_ACCESS, TRANSFORM_ACCESS],
            },
            {
                let mut step = crate::matcher::MotionMatchStep::default();
                move |world: &mut World| step.run(world)
            },
        );
        world.add_system_after(
            EVALUATE,
            SystemDesc {
                name: crate::socket::SOCKETS,
                reads: &[PHYSICS_ACCESS],
                writes: &[ANIM_ACCESS, TRANSFORM_ACCESS],
            },
            {
                let mut sockets = crate::socket::Sockets::default();
                move |world: &mut World| sockets.run(world)
            },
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
    dt: f32,
    lod: Option<AnimLodState>,
    instance: AnimGraphInstance,
    pose: Pose,
    placement: Placement,
    foot: Option<FootIk>,
    /// [`AnimExternalStep`]: pose only, from the logic state the prediction step left.
    external: bool,
    /// A [`MotionWarp`] with its target in the entity's model frame, and the montage's clip
    /// time before the tick (ANIM-09).
    warp: Option<(MotionWarp, Vec3, Option<f32>, Option<f32>)>,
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
            Placement::new(t.position, t.rotation * turn)
        })
}

/// Where an entity's pose is drawn this frame: [`placement_of`] at its drawn transform
/// (`euc_physics::drawn_transform`: between ticks at the frame's alpha, plus any visual offset).
/// The palette uses it, so the skin's root follows the instance the character feature draws.
pub fn drawn_placement_of(world: &World, entity: Entity) -> Placement {
    let facing = world.get::<ModelFacing>(entity).map_or(0.0, |f| f.0);
    let turn = Quat::from_axis_angle(Vec3::UP, facing);
    drawn_transform(world, entity).map_or_else(Placement::default, |t| {
        Placement::new(t.position, t.rotation * turn)
    })
}

/// Where an entity's pose sits in the entity's own space: at the origin, turned by
/// [`ModelFacing`]. A palette written at it is in model space, the space a renderer's instance
/// placed at the entity draws in, and that instance times the palette is the palette written
/// at [`drawn_placement_of`] (CHAR-18: what `euc_client` writes into character rendering's
/// `CharacterPose`).
pub fn model_placement_of(world: &World, entity: Entity) -> Placement {
    let facing = world.get::<ModelFacing>(entity).map_or(0.0, |f| f.0);
    Placement::new(WorldPos::ORIGIN, Quat::from_axis_angle(Vec3::UP, facing))
}

// `entities_with` is deprecated for typed queries (ECS-02); this crate moves later.
#[allow(deprecated)]
fn evaluate_system(world: &mut World, crowd_step: &mut crate::crowd::CrowdStep) {
    // Before anything writes this tick's pose: the last tick's becomes the previous one, for
    // drawn characters only (ANIM-16).
    record_poses(world);
    crate::aim_layers::restore_animated(world);
    let config = world.resource::<AnimConfig>().copied().unwrap_or_default();
    let dt = world
        .resource::<PhysicsWorld>()
        .map_or(1.0 / 60.0, |p| p.desc().tick_dt());
    let tick = world.resource::<AnimLodClock>().map_or(0, |c| c.0);
    world.insert_resource(AnimLodClock(tick + 1));
    let viewer = world.resource::<AnimLodViewer>().map(|v| v.0);
    let mut stats = AnimStats::default();

    // Crowd characters first: a promoted one is evaluated below on this tick (ANIM-11).
    crowd_step.run(world, &config, dt, viewer, &mut stats);

    let mut reloads = world.entities_with::<AnimGraphReload>();
    reloads.sort_by_key(|e| e.to_bits());
    for entity in reloads {
        let graph = world.get::<AnimGraphReload>(entity).map(|r| r.0.clone());
        let _ = world.remove::<AnimGraphReload>(entity);
        let report = match (graph, world.get_mut::<AnimGraphInstance>(entity)) {
            (Some(graph), Some(instance)) => instance.hot_reload(graph),
            _ => continue,
        };
        stats.hot_reloads += 1;
        let _ = world.insert(entity, AnimHotReloaded(report));
    }

    let mut entities = world.entities_with::<AnimGraphInstance>();
    entities.sort_by_key(|e| e.to_bits());
    let mut jobs = Vec::with_capacity(entities.len());
    for entity in entities {
        let Some(instance) = world.get::<AnimGraphInstance>(entity) else {
            continue;
        };
        let mut instance = instance.clone();
        instance.root_motion_enabled = config.root_motion;
        let external = world.get::<AnimExternalStep>(entity).is_some();
        // A character with a graph never drops below Quarter; one whose logic steps elsewhere
        // is always posed at Full (ANIM-20a, R12).
        let lod = world
            .get::<AnimLodPin>(entity)
            .map(|p| p.0)
            .filter(|_| !external)
            .or_else(|| {
                if external {
                    return Some(AnimLod::Full);
                }
                let at = placement_of(world, entity).position;
                viewer.map(|v| config.lod.lod_at(at.relative_to(v).length() as f64))
            })
            .unwrap_or(AnimLod::Full)
            .min(AnimLod::Quarter);
        stats.lods[lod.index()] += 1;
        let state = world.get::<AnimLodState>(entity).cloned();
        let (job_dt, lod_state) = if lod == AnimLod::Full {
            if state.is_some() {
                let _ = world.remove::<AnimLodState>(entity);
            }
            let pending = if external {
                0.0
            } else {
                state.map_or(0.0, |s| s.pending_dt)
            };
            (dt + pending, None)
        } else {
            let mut state = state.unwrap_or_default();
            if state.lod != lod {
                state.lod = lod;
            }
            state.pending_dt += dt;
            if !state.due(entity, tick) {
                // Not this character's turn: blend toward the latest evaluation.
                state.since += 1;
                let mut pose = world.get::<Pose>(entity).cloned().unwrap_or_default();
                state.shown(&mut pose);
                let _ = world.insert(entity, pose);
                let _ = world.insert(entity, RootMotionDelta::default());
                let _ = world.insert(entity, AnimNotifies::default());
                let _ = world.insert(entity, state);
                stats.interpolated += 1;
                continue;
            }
            (state.pending_dt, Some(state))
        };
        jobs.push(Job {
            entity,
            dt: job_dt,
            foot: if lod_state.is_none() {
                world.get::<FootIk>(entity).cloned()
            } else {
                None
            },
            lod: lod_state,
            warp: if external {
                None
            } else {
                world.get::<MotionWarp>(entity).map(|w| {
                    let yaw = world
                        .get::<WorldTransform>(entity)
                        .map_or(0.0, |t| crate::warp::det_yaw(t.rotation));
                    let (target, target_yaw) = w.in_frame(placement_of(world, entity), yaw);
                    let before = instance.montage_time(&w.montage);
                    (w.clone(), target, target_yaw, before)
                })
            },
            external,
            instance,
            pose: world.get::<Pose>(entity).cloned().unwrap_or_default(),
            placement: placement_of(world, entity),
        });
    }
    if jobs.is_empty() {
        world.insert_resource(stats);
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
                let error = if job.external {
                    job.instance.pose_drawn(job.dt, &mut job.pose).err()
                } else {
                    let error = job
                        .instance
                        .evaluate(job.dt, &mut job.pose, &mut notifies)
                        .err();
                    if let (None, Some((warp, target, yaw, before))) = (&error, &job.warp) {
                        job.instance.warp_root_motion(warp, *before, *target, *yaw);
                    }
                    error
                };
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

    stats.ik_solves = config.ik_budget_per_tick - budget;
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
        let mut pose = e.job.pose;
        if let Some(mut state) = e.job.lod {
            let current = world.get::<Pose>(entity).cloned().unwrap_or_default();
            state.push(&pose, &current);
            state.shown(&mut pose);
            let _ = world.insert(entity, state);
        }
        let _ = world.insert(entity, pose);
        if let Some(foot) = e.job.foot {
            let _ = world.insert(entity, foot);
        }
        if let Some(goals) = e.goals {
            let _ = world.insert(entity, goals);
        }
        let _ = world.insert(entity, e.job.instance);
        if e.job.external {
            // The prediction step writes the root delta and sends the notifies.
            continue;
        }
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
    let mut scratch = world
        .remove_resource::<DrawnPoseScratch>()
        .unwrap_or_default();
    let mut entities = world.entities_with::<Pose>();
    entities.sort_by_key(|e| e.to_bits());
    for entity in entities {
        // A matched character without a graph takes its database's skeleton (ANIM-10).
        let Some(skeleton) = world
            .get::<AnimGraphInstance>(entity)
            .map(|i| Arc::clone(&i.graph().skeleton))
            .or_else(|| {
                world
                    .get::<crate::MotionMatcher>(entity)
                    .map(|m| Arc::clone(m.database().skeleton()))
            })
        else {
            continue;
        };
        // Drawn between ticks (ANIM-16): the root at the drawn transform, the joints at the
        // drawn pose, both at the frame's alpha.
        let placement = drawn_placement_of(world, entity);
        let snaps = drawn_snaps(world, entity);
        let mut palette = world
            .get_mut::<SkinningPalette>(entity)
            .map(std::mem::take)
            .unwrap_or_default();
        if let Some(drawn) = drawn_parts(world, entity) {
            drawn
                .pose(&mut scratch.0)
                .write_palette(&skeleton, placement, camera, &mut palette);
        }
        // A snap is no motion for the joints on the frame that draws it (REND-28).
        if palette.snaps != snaps {
            palette.previous.clone_from(&palette.current);
            palette.snaps = snaps;
        }
        match world.get_mut::<SkinningPalette>(entity) {
            Some(slot) => *slot = palette,
            None => {
                let _ = world.insert(entity, palette);
            }
        }
    }
    world.insert_resource(scratch);
}

/// The blended pose `anim.palette` writes from, kept across frames.
#[derive(Debug, Default)]
struct DrawnPoseScratch(Pose);

impl Resource for DrawnPoseScratch {}
