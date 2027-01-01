//! ANIM-22: an offline world gets an animation LOD viewer from its camera, and its simulation
//! does not depend on where the camera is. Every pawn `gameplay.movement` steps and every
//! character a hit zone is posed from is pinned at Full, so over 600 ticks the swinging pawn's
//! movement, its melee hits and damage, and the notifies of both pinned characters are
//! bit-identical with no viewer, with the camera 20 m away and with it 60 m away, while a
//! cosmetic character drops a rate. A character that loses what pinned it loses the pin; a
//! game's own pin is never removed.

use std::collections::BTreeMap;
use std::sync::Arc;

use euc_animation::fixture::{biped, biped_cycle};
use euc_animation::{
    AnimClip, AnimGraph, AnimGraphInstance, AnimLod, AnimLodPin, AnimLodState, AnimLodViewer,
    AnimNotifies, AnimNotifyEvent, AnimationPlugin, BoundGraph, Pose, Skeleton,
};
use euc_ecs::{Entity, World};
use euc_gameplay::camera::{CameraMode, CameraView};
use euc_gameplay::harness::{wp, TraversalHarness, FACE_PLUS_X};
use euc_gameplay::*;
use euc_gameplay_weapons::*;
use euc_math::{Quat, Vec3, WorldPos};
use euc_physics::{Collider, RigidBody, ShapeRef, WorldTransform};

const RIFLE: &str = include_str!("../examples/neutral.weapon.ron");

const SET: &str = r#"(name: "target", attributes: [
    (name: "health", default: 100000.0, min: Some(0.0), max: Some(100000.0))])"#;

/// The pawn's graph: a looping clip that makes root motion and opens and closes the melee
/// window once a second, with a footstep between.
const SWINGER: &str = r#"(
    version: 1,
    name: "swinger",
    nodes: [(name: "swing", node: Clip((clip: "swing", root_motion: true, notifies: [
        (time: 0.2, kind: Cue("melee.open")),
        (time: 0.4, kind: Cue("melee.close")),
        (time: 0.7, kind: Footstep("foot_l")),
    ])))],
    root: "swing",
)"#;

/// A standing character's graph: a walk cycle with footsteps and no root motion.
const WALKER: &str = r#"(
    version: 1,
    name: "walker",
    nodes: [(name: "walk", node: Clip((clip: "walk", notifies: [
        (time: 0.25, kind: Footstep("foot_l")),
        (time: 0.75, kind: Footstep("foot_r")),
    ])))],
    root: "walk",
)"#;

const TICKS: u32 = 600;

fn graph(text: &str) -> Arc<BoundGraph> {
    let skel = Arc::new(Skeleton::from_ir(&biped()).unwrap());
    let clips: BTreeMap<String, Arc<AnimClip>> = [
        // Five centimetres forward a second: the pawn stays within reach of its target.
        biped_cycle("swing", 1.0, 0.3, 0.05),
        biped_cycle("walk", 0.9, 0.5, 0.0),
    ]
    .iter()
    .map(|c| {
        (
            c.name.clone(),
            Arc::new(AnimClip::from_ir(c, &skel).unwrap()),
        )
    })
    .collect();
    AnimGraph::from_ron(text)
        .unwrap()
        .bind(skel, |n| clips.get(n).cloned())
        .unwrap()
}

fn sword(d: &mut WeaponDef) {
    d.name = "example_blade".into();
    d.fire_mode = FireMode::Single;
    d.delivery = Delivery::Melee {
        reach_m: 2.0,
        radius_m: 0.3,
        swing_secs: 0.6,
        window_s: (0.2, 0.4),
        max_targets: 4,
    };
    d.damage.base = 50.0;
    d.damage.falloff.clear();
    d.recoil = RecoilPattern::default();
    d.spread = SpreadModel::default();
}

fn look(fire: bool) -> MoveIntent {
    MoveIntent {
        look_yaw: FACE_PLUS_X,
        actions: PawnActions {
            fire,
            ..PawnActions::default()
        },
        ..MoveIntent::default()
    }
}

fn animate(world: &mut World, e: Entity, text: &str) {
    world
        .insert(e, AnimGraphInstance::new(graph(text)))
        .unwrap();
    world.insert(e, Pose::default()).unwrap();
}

/// A character with a graph and nothing else: the camera may slow it.
fn cosmetic(world: &mut World, at: WorldPos) -> Entity {
    let e = world.spawn();
    world.insert(e, WorldTransform::at(at)).unwrap();
    animate(world, e, WALKER);
    e
}

/// An animated target box `x` metres in front of the pawn with a head zone on top, which pins it.
fn target(world: &mut World, x: f64) -> (Entity, Entity) {
    let body = world.spawn();
    world
        .insert(body, WorldTransform::at(wp(x, 0.9, 18.0)))
        .unwrap();
    world.insert(body, RigidBody::fixed()).unwrap();
    world
        .insert(
            body,
            Collider::new(ShapeRef::cuboid(Vec3::new(0.2, 0.9, 0.4))),
        )
        .unwrap();
    world
        .insert(
            body,
            AttributeSet::new(&AttributeSetDef::from_ron(SET).unwrap()),
        )
        .unwrap();
    world.insert(body, DamageTaker::default()).unwrap();
    animate(world, body, WALKER);
    let head = world.spawn();
    world
        .insert(head, WorldTransform::at(wp(x, 2.0, 18.0)))
        .unwrap();
    world.insert(head, RigidBody::fixed()).unwrap();
    world
        .insert(
            head,
            hit_zone_collider(ShapeRef::cuboid(Vec3::new(0.2, 0.2, 0.2))),
        )
        .unwrap();
    world
        .insert(
            head,
            HitZoneCollider {
                owner: body,
                zone: HitZone::Head,
            },
        )
        .unwrap();
    (body, head)
}

struct Scene {
    h: TraversalHarness,
    /// The pawn's target, pinned by its hit zone.
    body: Entity,
    head: Entity,
    cosmetic: Entity,
}

/// The shooter on lane E with a sword and the swinging graph, its target 1.2 m ahead, a
/// cosmetic character 3 m to its side, and a camera `camera` metres above the pawn (none for
/// `None`).
fn scene(camera: Option<f64>) -> Scene {
    let (mut h, _) =
        TraversalHarness::on_course(0, MovementParams::default(), |c| c.short_wall).unwrap();
    // Pawns spawn falling; let this one land first.
    for _ in 0..30 {
        if h.movement().is_some_and(|m| m.grounded) {
            break;
        }
        h.step(look(false));
    }
    assert!(h.movement().is_some_and(|m| m.grounded));
    let table = TagTable {
        tags: vec!["Damage.Bullet".into()],
        redirects: Vec::new(),
    };
    h.world
        .insert_resource(TagRegistry::from_table(&table).unwrap());
    CombatPlugin.install(&mut h.world);
    WeaponsPlugin.install(&mut h.world);
    AnimationPlugin::default().install(&mut h.world);
    let mut def = WeaponDef::from_ron(RIFLE).unwrap();
    sword(&mut def);
    let tags = h.world.resource::<TagRegistry>().unwrap().clone();
    let id = h
        .world
        .resource_mut::<WeaponLibrary>()
        .unwrap()
        .add(def, &tags)
        .unwrap();
    let library = h.world.resource::<WeaponLibrary>().unwrap().clone();
    let weapon = h.world.spawn();
    h.world
        .insert(weapon, Weapon::new(id, h.pawn, &library))
        .unwrap();
    h.world.insert(h.pawn, ActiveWeapon(weapon)).unwrap();
    let pawn = h.pawn;
    animate(&mut h.world, pawn, SWINGER);
    let feet = h.position();
    let (body, head) = target(&mut h.world, feet.0.x + 1.2);
    let cosmetic = cosmetic(&mut h.world, feet.offset(Vec3::new(0.0, 0.0, 3.0)));
    if let Some(up) = camera {
        let e = h.world.spawn();
        h.world
            .insert(
                e,
                CameraView {
                    position: feet.offset(Vec3::new(0.0, up as f32, 0.0)),
                    rotation: Quat::IDENTITY,
                    fov_deg: 70.0,
                    mode: CameraMode::ThirdPerson,
                },
            )
            .unwrap();
    }
    Scene {
        h,
        body,
        head,
        cosmetic,
    }
}

/// What a run's simulation produced, tick by tick, as exact text (`{:?}` of an `f32` round-trips
/// its bits).
#[derive(Debug, Default, PartialEq)]
struct Record {
    movement: Vec<String>,
    combat: Vec<String>,
    notifies: Vec<String>,
}

fn run(camera: Option<f64>) -> (Record, Vec<AnimLod>) {
    let mut s = scene(camera);
    let (pawn, body) = (s.h.pawn, s.body);
    let mut record = Record::default();
    let mut cosmetic = Vec::new();
    for t in 0..TICKS {
        // A press every second; each swing's window opens on the graph's notify.
        s.h.step(look(t % 60 == 0));
        let w = &s.h.world;
        assert_eq!(
            w.resource::<AnimLodViewer>().is_some(),
            camera.is_some(),
            "tick {t}: the viewer does not follow the camera"
        );
        for e in [pawn, body] {
            assert_eq!(w.get::<AnimLodPin>(e), Some(&AnimLodPin(AnimLod::Full)));
            assert!(w.get::<AnimLodState>(e).is_none(), "tick {t}: left Full");
        }
        record.movement.push(format!(
            "{:?} {:?}",
            w.get::<WorldTransform>(pawn),
            w.get::<CharacterMovement>(pawn)
        ));
        let mut combat = String::new();
        for d in w.read_events::<Damaged>() {
            combat += &format!("{d:?};");
        }
        for i in w.read_events::<ShotImpact>() {
            combat += &format!("{i:?};");
        }
        for f in w.read_events::<WeaponFired>() {
            combat += &format!("{f:?};");
        }
        record.combat.push(combat);
        let mut notifies = format!(
            "{:?} {:?}",
            w.get::<AnimNotifies>(pawn),
            w.get::<AnimNotifies>(body)
        );
        for n in w.read_events::<AnimNotifyEvent>() {
            if n.entity == pawn || n.entity == body {
                notifies += &format!(" {n:?}");
            }
        }
        record.notifies.push(notifies);
        cosmetic.push(
            w.get::<AnimLodState>(s.cosmetic)
                .map_or(AnimLod::Full, |st| st.lod),
        );
    }
    let health =
        s.h.world
            .get::<AttributeSet>(body)
            .and_then(|a| a.current("health"))
            .unwrap();
    assert!(health < 100000.0, "the swings never hit");
    (record, cosmetic)
}

#[test]
fn pinned_characters_simulate_the_same_wherever_the_camera_is() {
    let (none, cosmetic_none) = run(None);
    let (near, cosmetic_near) = run(Some(20.0));
    let (far, cosmetic_far) = run(Some(60.0));
    // The run is not trivial: it moved, swung, hit and heard its notifies.
    let hits = none.combat.iter().filter(|c| c.contains("Damaged")).count();
    assert!(hits >= 9, "{hits} hits in {TICKS} ticks");
    assert!(none.notifies.iter().any(|n| n.contains("Footstep")));
    assert_ne!(none.movement.first(), none.movement.last());
    for (what, a, b) in [
        ("movement", &none.movement, &near.movement),
        ("combat", &none.combat, &near.combat),
        ("notifies", &none.notifies, &near.notifies),
        ("movement", &none.movement, &far.movement),
        ("combat", &none.combat, &far.combat),
        ("notifies", &none.notifies, &far.notifies),
    ] {
        if let Some(t) = (0..a.len()).find(|&t| a[t] != b[t]) {
            panic!("{what} differs at tick {t}:\n{}\n{}", a[t], b[t]);
        }
    }
    assert_eq!(none, near);
    assert_eq!(none, far);
    // The cosmetic character is not pinned: Full with no viewer, Half at 20 m, Quarter at 60 m.
    assert!(cosmetic_none.iter().all(|&l| l == AnimLod::Full));
    assert!(cosmetic_near.iter().all(|&l| l == AnimLod::Half));
    assert!(cosmetic_far.iter().all(|&l| l == AnimLod::Quarter));
}

#[test]
fn a_character_that_loses_its_hit_zones_loses_its_pin_but_a_games_pin_stays() {
    let mut s = scene(Some(20.0));
    let pawn = s.h.pawn;
    // A second character with a hit zone that the game pins itself, and one it pins at Quarter.
    let feet = s.h.position();
    let (own_full, own_full_head) = target(&mut s.h.world, feet.0.x - 1.5);
    s.h.world
        .insert(own_full, AnimLodPin(AnimLod::Full))
        .unwrap();
    let (own_quarter, _) = target(&mut s.h.world, feet.0.x - 3.0);
    s.h.world
        .insert(own_quarter, AnimLodPin(AnimLod::Quarter))
        .unwrap();
    for _ in 0..10 {
        s.h.step(look(false));
    }
    let w = &s.h.world;
    for e in [pawn, s.body, own_full] {
        assert_eq!(w.get::<AnimLodPin>(e), Some(&AnimLodPin(AnimLod::Full)));
        assert!(w.get::<AnimLodState>(e).is_none());
    }
    // A game's pin at another rate is left alone.
    assert_eq!(
        w.get::<AnimLodPin>(own_quarter),
        Some(&AnimLodPin(AnimLod::Quarter))
    );
    assert_eq!(
        w.get::<AnimLodState>(s.cosmetic).map(|st| st.lod),
        Some(AnimLod::Half)
    );

    // Both lose their hit zones: the engine's pin goes, the game's stays.
    s.h.world.despawn(s.head).unwrap();
    s.h.world.remove::<HitZoneCollider>(own_full_head).unwrap();
    for _ in 0..10 {
        s.h.step(look(false));
    }
    let w = &s.h.world;
    assert!(w.get::<AnimLodPin>(s.body).is_none(), "the pin stayed");
    assert_eq!(
        w.get::<AnimLodState>(s.body).map(|st| st.lod),
        Some(AnimLod::Half),
        "the target did not drop to its distance rate"
    );
    assert_eq!(
        w.get::<AnimLodPin>(own_full),
        Some(&AnimLodPin(AnimLod::Full)),
        "the game's pin was removed"
    );
    assert_eq!(w.get::<AnimLodPin>(pawn), Some(&AnimLodPin(AnimLod::Full)));

    // A pawn stepped elsewhere is not one `gameplay.movement` steps: it loses its pin too.
    s.h.world.insert(pawn, ExternalStep).unwrap();
    s.h.step(look(false));
    assert!(s.h.world.get::<AnimLodPin>(pawn).is_none());
    // And gets it back when movement steps it again.
    s.h.world.remove::<ExternalStep>(pawn).unwrap();
    s.h.step(look(false));
    assert_eq!(
        s.h.world.get::<AnimLodPin>(pawn),
        Some(&AnimLodPin(AnimLod::Full))
    );

    // A world that removes its `CameraLodViewer` has no viewer, and the pins stay.
    s.h.world.remove_resource::<CameraLodViewer>().unwrap();
    s.h.world.remove_resource::<AnimLodViewer>().unwrap();
    s.h.step(look(false));
    assert!(s.h.world.resource::<AnimLodViewer>().is_none());
    assert_eq!(
        s.h.world.get::<AnimLodPin>(pawn),
        Some(&AnimLodPin(AnimLod::Full))
    );
}
