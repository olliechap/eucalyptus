//! ACHT-03: the visibility policy judged directly, over a real physics world.
//!
//! A viewer pawn at the origin looks along +X with its eye at 1.6 m; targets stand beyond walls.
//! With no lag compensator the policy's time budget is the cap (`netcode.server_rewind_ms`,
//! 350 ms), so the viewer's peek margin is 6.5 m/s × 0.35 s ≈ 2.3 m and its jump 1.2 m.

use std::sync::Arc;

use euc_anticheat::{
    install_visibility, visibility_gather, AntiCheatSettings, VisibilityConfig, VisibilityCounters,
    VisibilityError, VisibilityPolicy, VisibilityState, VisibilityTuning,
};
use euc_audio_types::{GameplayLoudness, LoudnessKind};
use euc_ecs::{Entity, World, WorldDesc};
use euc_math::{DVec3, Vec3, WorldPos};
use euc_netcode::{
    FireBucket, FireLimits, MovementEnvelope, ServerMotion, ServerRecord, ValidationLimits,
};
use euc_physics::{
    Collider, CollisionLayer, LayerMask, PhysicsPlugin, PhysicsWorldDesc, RigidBody, ShapeRef,
    WorldTransform,
};
use euc_replication::{
    ClientView, NetClass, NetClassDesc, NetEntity, NetRelevancyParent, NetTeam, Owner,
    RelevancyCandidate, RelevancyPolicy, RelevancyVerdict, RelevancyVerdicts, ReplicationRegistry,
    ViewPoint,
};
use euc_transport::ConnectionId;

const HZ: u32 = 60;
const ME: ConnectionId = ConnectionId(1);
const THEM: ConnectionId = ConnectionId(2);
/// The see-through layer the tests put glass and fences on.
const GLASS: u8 = 5;

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn walk() -> MovementEnvelope {
    MovementEnvelope {
        max_horizontal_mps: 6.5,
        max_up_mps: 5.0,
        max_down_mps: 50.0,
        max_accel_mps2: 100.0,
        step_up_m: 0.45,
        snap_down_m: 0.3,
        jump_apex_m: 1.2,
    }
}

struct Rig {
    world: World,
    pawn_class: NetClass,
    projectile_class: NetClass,
    prop_class: NetClass,
    viewer: Entity,
    policy: VisibilityPolicy,
    counters: Arc<VisibilityCounters>,
    state: VisibilityState,
    targets: Vec<(NetEntity, Entity, NetClass)>,
    eye: WorldPos,
    team: Option<NetTeam>,
}

impl Rig {
    fn new() -> Self {
        Self::tuned(VisibilityTuning::default())
    }

    fn tuned(tuning: VisibilityTuning) -> Self {
        let mut world = World::new(WorldDesc::default());
        PhysicsPlugin::new(PhysicsWorldDesc {
            deterministic: true,
            tick_hz: HZ,
            ..PhysicsWorldDesc::default()
        })
        .install(&mut world)
        .unwrap();
        let mut b = ReplicationRegistry::builder();
        b.register_class(NetClassDesc::new("pawn", 100.0)).unwrap();
        b.register_class(NetClassDesc::new("projectile", 100.0))
            .unwrap();
        b.register_class(NetClassDesc::new("prop", 100.0)).unwrap();
        let reg = b.finish(&mut world).unwrap();
        let mut limits = ValidationLimits::new(HZ);
        limits.set_movement(&[(0, walk())]);
        world.insert_resource(limits);
        let viewer = world.spawn();
        world.insert(viewer, Owner(ME)).unwrap();
        world.insert(viewer, motion(wp(0.0, 0.0, 0.0))).unwrap();
        let mut record = ServerRecord::default();
        record.add_pawn(viewer);
        world.insert_resource(record);
        let counters = Arc::new(VisibilityCounters::default());
        let policy = VisibilityPolicy::new(
            vec![reg.class("pawn").unwrap(), reg.class("projectile").unwrap()],
            vec![reg.class("projectile").unwrap()],
            LayerMask::ALL.without(CollisionLayer::new(GLASS).unwrap()),
            tuning,
            Arc::clone(&counters),
        );
        Self {
            world,
            pawn_class: reg.class("pawn").unwrap(),
            projectile_class: reg.class("projectile").unwrap(),
            prop_class: reg.class("prop").unwrap(),
            viewer,
            policy,
            counters,
            state: VisibilityState::default(),
            targets: Vec::new(),
            eye: wp(0.0, 1.6, 0.0),
            team: None,
        }
    }

    /// A fixed box from `min` to `max` on `layer`, or a kinematic one (a door).
    fn block(&mut self, min: WorldPos, max: WorldPos, layer: u8, kinematic: bool) -> Entity {
        let half = Vec3::new(
            ((max.0.x - min.0.x) / 2.0) as f32,
            ((max.0.y - min.0.y) / 2.0) as f32,
            ((max.0.z - min.0.z) / 2.0) as f32,
        );
        let centre = wp(
            (min.0.x + max.0.x) / 2.0,
            (min.0.y + max.0.y) / 2.0,
            (min.0.z + max.0.z) / 2.0,
        );
        let e = self.world.spawn();
        let mut collider = Collider::new(ShapeRef::cuboid(half));
        collider.layer = CollisionLayer::new(layer).unwrap();
        self.world.insert(e, WorldTransform::at(centre)).unwrap();
        self.world.insert(e, collider).unwrap();
        let body = if kinematic {
            RigidBody::kinematic()
        } else {
            RigidBody::fixed()
        };
        self.world.insert(e, body).unwrap();
        e
    }

    /// A pawn of `THEM` standing at `feet`.
    fn pawn(&mut self, feet: WorldPos) -> usize {
        let e = self.world.spawn();
        self.world.insert(e, Owner(THEM)).unwrap();
        self.world.insert(e, motion(feet)).unwrap();
        let mut record = self.world.remove_resource::<ServerRecord>().unwrap();
        record.add_pawn(e);
        self.world.insert_resource(record);
        self.add(e, self.pawn_class)
    }

    /// The viewer's pawn loses its owner: the policy cannot find it.
    fn disown_viewer(&mut self) {
        self.world.remove::<Owner>(self.viewer).unwrap();
    }

    /// The viewer's third-person shoulder offset.
    fn set_view_side(&mut self, side: f32) {
        self.world
            .get_mut::<ServerMotion>(self.viewer)
            .unwrap()
            .view_side_m = side;
    }

    fn add(&mut self, e: Entity, class: NetClass) -> usize {
        let net = NetEntity::new(self.targets.len() as u32 + 10, 0).unwrap();
        self.targets.push((net, e, class));
        self.targets.len() - 1
    }

    fn feet_of(&self, i: usize) -> WorldPos {
        let e = self.targets[i].1;
        self.world
            .get::<ServerMotion>(e)
            .map(|m| m.feet)
            .or_else(|| self.world.get::<WorldTransform>(e).map(|t| t.position))
            .unwrap()
    }

    /// One tick: the world schedule (physics syncs the colliders), the gather, then the policy
    /// over every target. Returns each target's verdict.
    fn tick(&mut self) -> Vec<RelevancyVerdict> {
        self.world.run_schedule();
        visibility_gather(&mut self.world);
        let mut cands: Vec<RelevancyCandidate> = self
            .targets
            .iter()
            .enumerate()
            .map(|(i, &(net, e, class))| {
                RelevancyCandidate::new(net, class, e, self.feet_of(i), Some(self.eye))
            })
            .collect();
        let mut out = RelevancyVerdicts::new(cands.len());
        let view = ClientView::new(
            ME,
            Some(ViewPoint {
                position: self.eye,
                direction: Vec3::new(1.0, 0.0, 0.0),
            }),
            self.team,
            &[],
        );
        self.policy
            .filter(&view, &self.world, &mut cands, &mut out, &mut self.state);
        // Verdicts are matched by entity: put them back in target order.
        let mut by_target = vec![RelevancyVerdict::Keep; self.targets.len()];
        for (i, c) in cands.iter().enumerate() {
            let t = self.targets.iter().position(|t| t.0 == c.entity).unwrap();
            by_target[t] = out.get(i).unwrap();
        }
        by_target
    }

    /// Ticks until the hold has run out, and returns the last verdicts.
    fn settle(&mut self) -> Vec<RelevancyVerdict> {
        let mut last = Vec::new();
        for _ in 0..20 {
            last = self.tick();
        }
        last
    }
}

fn motion(feet: WorldPos) -> ServerMotion {
    ServerMotion {
        tick: 0,
        feet,
        mode: 0,
        eye_height_m: 1.6,
        view_side_m: 0.0,
        noise_radius_m: 0.0,
        discontinuity_tick: None,
        pushed: euc_math::DVec3::default(),
    }
}

use RelevancyVerdict::{Drop, Keep};

/// A wall 3 m tall across +X at x = 30, from z = -20 to 20.
fn wall(r: &mut Rig) -> Entity {
    r.block(wp(30.0, 0.0, -20.0), wp(31.0, 3.0, 20.0), 0, false)
}

#[test]
fn a_wall_hides_a_pawn_and_open_ground_shows_it() {
    let mut r = Rig::new();
    let _hidden = r.pawn(wp(40.0, 0.0, 0.0));
    let _open = r.pawn(wp(25.0, 0.0, 0.0));
    wall(&mut r);
    assert_eq!(r.settle(), vec![Drop, Keep]);
    assert!(r.counters.drops() > 0);
}

#[test]
fn glass_and_a_fence_do_not_hide_a_pawn_and_a_door_does() {
    let mut r = Rig::new();
    let behind_glass = r.pawn(wp(40.0, 0.0, 0.0));
    let behind_fence = r.pawn(wp(40.0, 0.0, 30.0));
    let behind_door = r.pawn(wp(40.0, 0.0, -30.0));
    let _ = (behind_glass, behind_fence, behind_door);
    // Glass and a fence on the see-through layer; a door (kinematic) on the default one.
    r.block(wp(30.0, 0.0, -5.0), wp(30.2, 3.0, 5.0), GLASS, false);
    r.block(wp(25.0, 0.0, 10.0), wp(25.2, 3.0, 40.0), GLASS, false);
    r.block(wp(25.0, 0.0, -40.0), wp(25.2, 3.0, -10.0), 0, true);
    assert_eq!(r.settle(), vec![Keep, Keep, Drop]);
}

#[test]
fn a_target_round_a_corner_is_kept_within_the_peek_margin() {
    let mut r = Rig::new();
    // The viewer stands by a corner: a wall at x = 3 from z = 0.5 out to its left. A pawn the
    // eye cannot see past the edge, but an eye moved 2.3 m right can, is kept; one further
    // round is not.
    r.block(wp(3.0, 0.0, 0.5), wp(4.0, 3.0, 60.0), 0, false);
    let near = r.pawn(wp(40.0, 0.0, 10.0));
    let far = r.pawn(wp(40.0, 0.0, 40.0));
    let _ = (near, far);
    assert_eq!(r.settle(), vec![Keep, Drop]);
}

#[test]
fn a_jump_peek_over_a_low_wall_is_kept() {
    // A crate 2 m tall in front of the viewer: the eye (1.6 m) cannot see over it, the upper eye
    // (2.8 m) can see a head 30 m away.
    let mut r = Rig::new();
    r.block(wp(2.0, 0.0, -20.0), wp(3.0, 2.0, 20.0), 0, false);
    r.pawn(wp(30.0, 0.0, 0.0));
    assert_eq!(r.settle(), vec![Keep]);
    // A pawn that cannot jump has no upper eye.
    let mut r = Rig::new();
    let still = MovementEnvelope {
        jump_apex_m: 0.0,
        ..walk()
    };
    r.world
        .resource_mut::<ValidationLimits>()
        .unwrap()
        .set_movement(&[(0, still)]);
    r.block(wp(2.0, 0.0, -20.0), wp(3.0, 2.0, 20.0), 0, false);
    r.pawn(wp(30.0, 0.0, 0.0));
    assert_eq!(r.settle(), vec![Drop]);
}

#[test]
fn a_target_that_steps_out_of_sight_is_held_then_dropped() {
    let mut r = Rig::new();
    let wall = wall(&mut r);
    // Move the wall away, see the target, then put it back.
    r.world
        .insert(wall, WorldTransform::at(wp(30.5, 1.5, 100.0)))
        .unwrap();
    let t = r.pawn(wp(40.0, 0.0, 0.0));
    assert_eq!(r.tick()[t], Keep);
    r.world
        .insert(wall, WorldTransform::at(wp(30.5, 1.5, 0.0)))
        .unwrap();
    // 150 ms at 60 Hz is 9 ticks.
    let mut kept = 0;
    for _ in 0..30 {
        if r.tick()[t] == Keep {
            kept += 1;
        } else {
            break;
        }
    }
    assert!((8..=11).contains(&kept), "held for {kept} ticks");
}

#[test]
fn a_target_within_the_hearing_floor_is_kept() {
    // The floor is close presence, 4 m (GAME-42): 3.5 m behind a wall is kept, 6 m is not.
    assert_eq!(VisibilityTuning::default().hearing_m, 4.0);
    let mut r = Rig::new();
    r.block(wp(2.0, 0.0, -20.0), wp(2.5, 3.0, 20.0), 0, false);
    let near = r.pawn(wp(3.5, 0.0, 0.0));
    let far = r.pawn(wp(6.0, 0.0, 0.0));
    let _ = (near, far);
    assert_eq!(r.settle(), vec![Keep, Drop]);
}

#[test]
fn a_shot_with_no_noise_does_not_keep_the_shooter() {
    // GAME-42: a shot is heard through its `GameplayLoudness`, with the weapon's radius; the fire
    // record alone (a silent weapon's shot) gives nothing away.
    let mut r = Rig::new();
    wall(&mut r);
    let t = r.pawn(wp(40.0, 0.0, 0.0));
    assert_eq!(r.settle()[t], Drop);
    // Its weapon fires: the weapon is parented to it, as `euc_gameplay_net` does.
    let shooter = r.targets[t].1;
    let weapon = r.world.spawn();
    r.world.insert(weapon, NetRelevancyParent(shooter)).unwrap();
    let mut bucket = FireBucket::default();
    let limits = FireLimits::derive(600.0, None, 1, (0.0, 0.0), 1.0, HZ);
    let tick = r
        .world
        .resource::<euc_anticheat::VisibilityFrame>()
        .unwrap()
        .tick
        + 1;
    assert!(bucket.spend(&limits, tick, HZ));
    r.world.insert(weapon, bucket).unwrap();
    let mut record = r.world.remove_resource::<ServerRecord>().unwrap();
    record.add_weapon(weapon);
    r.world.insert_resource(record);
    assert_eq!(r.tick()[t], Drop);
    assert_eq!(r.tick()[t], Drop);
}

/// GAME-42's review, C1: a moving pawn is heard continuously within its gait's radius
/// (`ServerMotion::noise_radius_m`), and a footstep event is not remembered on its own.
#[test]
fn a_moving_pawn_is_heard_within_its_movement_noise() {
    let mut r = Rig::new();
    wall(&mut r);
    let t = r.pawn(wp(40.0, 0.0, 0.0));
    assert_eq!(r.settle()[t], Drop);
    let source = r.targets[t].1;
    let set = |r: &mut Rig, radius: f32| {
        let mut m = *r.world.get::<ServerMotion>(source).unwrap();
        m.noise_radius_m = radius;
        r.world.insert(source, m).unwrap();
    };
    // A 45 m radius reaches the viewer 40 m away from the tick it is recorded.
    set(&mut r, 45.0);
    assert_eq!(r.tick()[t], Keep);
    for _ in 0..120 {
        assert_eq!(r.tick()[t], Keep);
    }
    // Stopped, it is hidden again once the hold runs out.
    set(&mut r, 0.0);
    assert_eq!(r.settle()[t], Drop);
    // A footstep event that reaches the view keeps nothing.
    r.world.send_event(GameplayLoudness {
        pos: wp(40.0, 0.0, 0.0),
        radius_m: 60.0,
        kind: LoudnessKind::Footstep,
        source: Some(source),
        tick: 0,
    });
    r.tick();
    assert_eq!(r.tick()[t], Drop);
}

#[test]
fn a_loudness_that_reaches_the_view_keeps_its_source() {
    let mut r = Rig::new();
    wall(&mut r);
    let t = r.pawn(wp(40.0, 0.0, 0.0));
    assert_eq!(r.settle()[t], Drop);
    let source = r.targets[t].1;
    // Events are read a run after they are sent.
    r.world.send_event(GameplayLoudness {
        pos: wp(40.0, 0.0, 0.0),
        radius_m: 60.0,
        kind: LoudnessKind::Gunshot,
        source: Some(source),
        tick: 0,
    });
    r.tick();
    assert_eq!(r.tick()[t], Keep);
    // Heard for `anticheat.visibility_noise_memory_ms` (0.5 s), then held, then hidden.
    let mut kept = 1;
    while r.tick()[t] == Keep {
        kept += 1;
        assert!(kept < 120, "never hidden again");
    }
    let memory = (500 * HZ / 1000) as usize;
    assert!((memory..=memory + 12).contains(&kept), "kept {kept} ticks");
    // One that does not reach it changes nothing.
    assert_eq!(r.settle()[t], Drop);
    r.world.send_event(GameplayLoudness {
        pos: wp(40.0, 0.0, 0.0),
        radius_m: 5.0,
        kind: LoudnessKind::Gunshot,
        source: Some(source),
        tick: 0,
    });
    r.tick();
    assert_eq!(r.tick()[t], Drop);
}

#[test]
fn the_own_pawn_a_teammate_and_other_classes_are_never_dropped() {
    let mut r = Rig::new();
    wall(&mut r);
    let mine = r.world.spawn();
    r.world.insert(mine, Owner(ME)).unwrap();
    r.world.insert(mine, motion(wp(40.0, 0.0, 0.0))).unwrap();
    let mine = r.add(mine, r.pawn_class);
    let mate = r.pawn(wp(40.0, 0.0, 2.0));
    let mate_e = r.targets[mate].1;
    r.world.insert(mate_e, NetTeam(3)).unwrap();
    r.team = Some(NetTeam(3));
    let prop = r.world.spawn();
    r.world
        .insert(prop, WorldTransform::at(wp(40.0, 0.0, 4.0)))
        .unwrap();
    let prop = r.add(prop, r.prop_class);
    let enemy = r.pawn(wp(40.0, 0.0, -2.0));
    let v = r.settle();
    assert_eq!(
        (v[mine], v[mate], v[prop], v[enemy]),
        (Keep, Keep, Keep, Drop)
    );
}

#[test]
fn a_client_with_no_view_gets_everything() {
    let mut r = Rig::new();
    wall(&mut r);
    r.pawn(wp(40.0, 0.0, 0.0));
    r.world.run_schedule();
    visibility_gather(&mut r.world);
    let (net, e, class) = r.targets[0];
    let mut cands = vec![RelevancyCandidate::new(
        net,
        class,
        e,
        wp(40.0, 0.0, 0.0),
        None,
    )];
    let mut out = RelevancyVerdicts::new(1);
    let view = ClientView::new(ME, None, None, &[]);
    r.policy
        .filter(&view, &r.world, &mut cands, &mut out, &mut r.state);
    assert_eq!(out.get(0), Some(Keep));
}

#[test]
fn with_no_frame_or_no_physics_everything_is_kept_and_counted() {
    let mut r = Rig::new();
    wall(&mut r);
    r.pawn(wp(40.0, 0.0, 0.0));
    r.world.run_schedule();
    // No gather frame.
    let (net, e, class) = r.targets[0];
    let mut cands = vec![RelevancyCandidate::new(
        net,
        class,
        e,
        wp(40.0, 0.0, 0.0),
        Some(r.eye),
    )];
    let mut out = RelevancyVerdicts::new(1);
    let view = ClientView::new(
        ME,
        Some(ViewPoint {
            position: r.eye,
            direction: Vec3::ZERO,
        }),
        None,
        &[],
    );
    r.policy
        .filter(&view, &r.world, &mut cands, &mut out, &mut r.state);
    assert_eq!(out.get(0), Some(Keep));
    assert_eq!(r.counters.fail_open(), 1);
    // A frame, but no physics.
    visibility_gather(&mut r.world);
    r.world.remove_resource::<euc_physics::PhysicsWorld>();
    let mut out = RelevancyVerdicts::new(1);
    r.policy
        .filter(&view, &r.world, &mut cands, &mut out, &mut r.state);
    assert_eq!(out.get(0), Some(Keep));
    assert_eq!(r.counters.fail_open(), 2);
}

#[test]
fn past_the_ray_cap_the_rest_are_kept_nearest_first() {
    let mut r = Rig::tuned(VisibilityTuning {
        max_rays: 8,
        ..VisibilityTuning::default()
    });
    wall(&mut r);
    // Ten hidden pawns, nearest first at 40 m; each costs 5 rays, so the cap judges two.
    for i in 0..10 {
        r.pawn(wp(40.0 + 2.0 * i as f64, 0.0, 0.0));
    }
    let v = r.tick();
    assert_eq!(&v[..2], &[Drop, Drop], "{v:?}");
    assert!(v[2..].iter().all(|&x| x == Keep), "{v:?}");
    assert_eq!(r.counters.fail_open(), 8);
    assert!(r.counters.rays() <= 8 + 4);
    // Over later ticks the cap reaches further targets on off-stagger ticks. A target is only
    // ever dropped by a cast: each tick's new drops are at most the drops it counted, so a
    // capped target never serves a stale `Drop`.
    let mut last = v;
    for _ in 0..24 {
        let drops = r.counters.drops();
        let v = r.tick();
        let new = v
            .iter()
            .zip(&last)
            .filter(|(now, was)| **now == Drop && **was == Keep)
            .count() as u64;
        assert!(new <= r.counters.drops() - drops, "{last:?} -> {v:?}");
        last = v;
    }
}

#[test]
fn a_dropped_target_the_cap_keeps_is_never_dropped_again_unjudged() {
    let mut r = Rig::tuned(VisibilityTuning {
        max_rays: 8,
        hearing_m: 0.0,
        ..VisibilityTuning::default()
    });
    wall(&mut r);
    r.pawn(wp(60.0, 0.0, 0.0));
    assert_eq!(r.settle(), vec![Drop]);
    // Eight pawns in plain sight nearer the viewer spend the whole ray budget every tick (one
    // ray each), so the hidden one is past the cap: kept, unjudged, on every tick, never its
    // old `Drop`.
    for i in 0..8 {
        r.pawn(wp(10.0 + i as f64, 0.0, -4.0 + i as f64));
    }
    for _ in 0..8 {
        assert_eq!(r.tick()[0], Keep);
    }
}

#[test]
fn a_hidden_target_is_cast_again_only_every_k_ticks() {
    let mut r = Rig::tuned(VisibilityTuning {
        rejudge_ticks: 2,
        ..VisibilityTuning::default()
    });
    wall(&mut r);
    r.pawn(wp(40.0, 0.0, 0.0));
    r.settle();
    let before = r.counters.rays();
    for _ in 0..20 {
        assert_eq!(r.tick(), vec![Drop]);
    }
    // 5 rays every other tick.
    assert_eq!(r.counters.rays() - before, 50);
}

#[test]
fn the_same_world_gives_the_same_verdicts() {
    let run = || {
        let mut r = Rig::new();
        r.block(wp(30.0, 0.0, 0.5), wp(31.0, 3.0, 30.0), 0, false);
        for i in 0..12 {
            r.pawn(wp(35.0 + i as f64, 0.0, -6.0 + i as f64 * 1.5));
        }
        (0..30).map(|_| r.tick()).collect::<Vec<_>>()
    };
    assert_eq!(run(), run());
}

#[test]
fn install_refuses_a_world_with_no_physics_or_no_class() {
    let mut world = World::new(WorldDesc::default());
    let mut b = ReplicationRegistry::builder();
    b.register_class(NetClassDesc::new("pawn", 100.0)).unwrap();
    let reg = b.finish(&mut world).unwrap();
    let settings = AntiCheatSettings::default();
    assert_eq!(
        install_visibility(&mut world, &reg, &settings, VisibilityConfig::default()).err(),
        Some(VisibilityError::NoPhysics)
    );
    PhysicsPlugin::new(PhysicsWorldDesc::default())
        .install(&mut world)
        .unwrap();
    let none = VisibilityConfig {
        classes: vec!["vehicle".to_string()],
        ..VisibilityConfig::default()
    };
    assert!(matches!(
        install_visibility(&mut world, &reg, &settings, none),
        Err(VisibilityError::NoClasses(_))
    ));
    assert!(install_visibility(&mut world, &reg, &settings, VisibilityConfig::default()).is_ok());
}

/// ACHT-03's cost against the spec's row (Performance budgets, person check 2026-11-09):
/// "Visibility policy, per client, per tick: ≤ 0.02 ms target, 0.05 ms hard". A 16-player match:
/// one viewer and 15 opponents spread across a field of 3 m walls, the hearing floor off so every
/// opponent is cast at, and the default re-judge stagger. Each tick times the policy's pass for
/// the viewer only (not the physics step or the gather) over every candidate, an upper bound on
/// a tick (replication passes kept targets only on its cadence). It also prints the sum of each
/// `cadence_ticks` consecutive passes. Ignored and run by hand in release; it asserts no time.
#[test]
#[ignore = "a benchmark"]
fn bench_visibility_16() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let mut r = Rig::tuned(VisibilityTuning {
        hearing_m: 0.0,
        ..VisibilityTuning::default()
    });
    // Walls every 12 m across +X, staggered so some opponents are seen and some are not.
    for i in 0..6 {
        let x = 8.0 + 12.0 * f64::from(i);
        let z = if i % 2 == 0 { -30.0 } else { 2.0 };
        r.block(wp(x, 0.0, z), wp(x + 1.0, 3.0, z + 28.0), 0, false);
    }
    for i in 0..15 {
        let x = 10.0 + 5.0 * f64::from(i);
        let z = -20.0 + 3.0 * f64::from(i);
        r.pawn(wp(x, 0.0, z));
    }
    for _ in 0..60 {
        r.tick();
    }
    let (rays0, mut times) = (r.counters.rays(), Vec::new());
    let passes = 6000;
    for _ in 0..passes {
        r.world.run_schedule();
        visibility_gather(&mut r.world);
        let mut cands: Vec<RelevancyCandidate> = r
            .targets
            .iter()
            .enumerate()
            .map(|(i, &(net, e, class))| {
                RelevancyCandidate::new(net, class, e, r.feet_of(i), Some(r.eye))
            })
            .collect();
        let mut out = RelevancyVerdicts::new(cands.len());
        let view = ClientView::new(
            ME,
            Some(ViewPoint {
                position: r.eye,
                direction: Vec3::new(1.0, 0.0, 0.0),
            }),
            None,
            &[],
        );
        // Wall time measures the policy; it never steers anything.
        #[allow(clippy::disallowed_methods)]
        let start = std::time::Instant::now();
        r.policy
            .filter(&view, &r.world, &mut cands, &mut out, &mut r.state);
        // The same wall-time measurement.
        #[allow(clippy::disallowed_methods)]
        times.push(start.elapsed().as_secs_f64() * 1000.0);
        std::hint::black_box(&out);
    }
    let cadence = r.policy.cadence_ticks() as usize;
    let mut sums: Vec<f64> = times.chunks(cadence).map(|c| c.iter().sum()).collect();
    times.sort_by(f64::total_cmp);
    sums.sort_by(f64::total_cmp);
    let pick = |v: &[f64]| (v[v.len() / 2], v[v.len() * 99 / 100]);
    let ((median, p99), (c_median, c_p99)) = (pick(&times), pick(&sums));
    let rays = (r.counters.rays() - rays0) as f64 / f64::from(passes);
    println!(
        "bench_visibility_16: one client over 15 opponents, {rays:.1} rays a tick: per tick \
         median {median:.4} ms, p99 {p99:.4} ms (row: 0.02 ms target, 0.05 ms hard); per \
         cadence of {cadence} ticks median {c_median:.4} ms, p99 {c_p99:.4} ms"
    );
    assert_eq!(r.counters.fail_open(), 0);
}

/// A capsule as gameplay's `pawn_capsule` builds it: hit-relevant, on a kinematic body.
fn bystander(r: &mut Rig, feet: WorldPos) {
    let e = r.world.spawn();
    let collider = Collider {
        hit_relevant: true,
        ..Collider::new(ShapeRef::capsule(0.55, 0.35))
    };
    r.world
        .insert(
            e,
            WorldTransform::at(wp(feet.0.x, feet.0.y + 0.9, feet.0.z)),
        )
        .unwrap();
    r.world.insert(e, collider).unwrap();
    r.world.insert(e, RigidBody::kinematic()).unwrap();
}

#[test]
fn a_pawn_standing_in_between_does_not_hide_the_target() {
    let mut r = Rig::new();
    r.pawn(wp(40.0, 0.0, 0.0));
    // Squarely on the line of sight, eye height and chest height both.
    bystander(&mut r, wp(20.0, 0.0, 0.0));
    bystander(&mut r, wp(30.0, 0.0, 0.0));
    assert_eq!(r.settle(), vec![Keep]);
    assert_eq!(r.counters.drops(), 0);
}

#[test]
fn a_judged_pawn_with_no_record_is_kept_and_a_projectile_is_judged_at_its_origin() {
    let mut r = Rig::new();
    wall(&mut r);
    // A pawn-class entity behind the wall with no ServerMotion: it cannot be aimed at.
    let ghost = r.world.spawn();
    r.world
        .insert(ghost, WorldTransform::at(wp(40.0, 0.0, 0.0)))
        .unwrap();
    let pawn_class = r.pawn_class;
    r.add(ghost, pawn_class);
    // A projectile behind the wall: a point, judged where it is.
    let shot = r.world.spawn();
    r.world
        .insert(shot, WorldTransform::at(wp(40.0, 1.5, 3.0)))
        .unwrap();
    let projectile = r.projectile_class;
    r.add(shot, projectile);
    let before = r.counters.fail_open();
    assert_eq!(r.settle(), vec![Keep, Drop]);
    assert!(r.counters.fail_open() > before);
}

#[test]
fn a_viewer_with_no_pawn_uses_the_widest_envelope_and_none_at_all_keeps_everything() {
    // The corner case of `a_target_round_a_corner_is_kept_within_the_peek_margin`, with the
    // viewer's pawn unknown: the match's walk envelope still gives the peek margin.
    let mut r = Rig::new();
    r.block(wp(3.0, 0.0, 0.5), wp(4.0, 3.0, 60.0), 0, false);
    r.pawn(wp(40.0, 0.0, 10.0));
    r.disown_viewer();
    assert_eq!(r.settle(), vec![Keep]);
    // With no envelope anywhere, nothing is judged for the client.
    let mut r = Rig::new();
    wall(&mut r);
    r.pawn(wp(40.0, 0.0, 0.0));
    r.world.remove_resource::<ValidationLimits>();
    let before = r.counters.fail_open();
    assert_eq!(r.settle(), vec![Keep]);
    assert!(r.counters.fail_open() > before);
}

#[test]
fn a_third_person_view_widens_the_peek_by_the_shoulder_on_both_sides() {
    // The far target round the corner is past the first-person peek (2.3 m at walk speed and
    // the cap); a side offset as wide as the corner keeps it, whichever side it is on.
    let corner = |side: f32| {
        let mut r = Rig::new();
        r.block(wp(3.0, 0.0, 0.5), wp(4.0, 3.0, 60.0), 0, false);
        r.pawn(wp(40.0, 0.0, 40.0));
        r.set_view_side(side);
        r.settle()
    };
    assert_eq!(corner(0.0), vec![Drop]);
    assert_eq!(corner(30.0), vec![Keep]);
}

#[test]
fn a_noise_from_a_carried_entity_keeps_its_carrier() {
    let mut r = Rig::tuned(VisibilityTuning {
        hearing_m: 0.0,
        ..VisibilityTuning::default()
    });
    wall(&mut r);
    let i = r.pawn(wp(40.0, 0.0, 0.0));
    let carrier = r.targets[i].1;
    let weapon = r.world.spawn();
    r.world.insert(weapon, NetRelevancyParent(carrier)).unwrap();
    assert_eq!(r.settle(), vec![Drop]);
    r.world.send_event(GameplayLoudness {
        pos: wp(40.0, 1.5, 0.0),
        radius_m: 60.0,
        kind: LoudnessKind::Gunshot,
        source: Some(weapon),
        tick: 0,
    });
    // The tick's schedule run makes the event readable; the gather reads it.
    assert_eq!(r.tick(), vec![Keep]);
}
