//! Hitscan weapons: fire rate, hits through the damage pipeline, reload, and bots on the same
//! path (GAME-07).

use euc_ecs::{Entity, World};
use euc_gameplay::harness::{wp, TraversalHarness, FACE_PLUS_X};
use euc_gameplay::*;
use euc_gameplay_weapons::*;
use euc_math::Vec3;
use euc_physics::{Collider, RigidBody, ShapeRef, WorldTransform};

const RIFLE: &str = include_str!("../examples/neutral.weapon.ron");

const SET: &str = r#"(name: "target", attributes: [
    (name: "health", default: 1000.0, min: Some(0.0), max: Some(1000.0))])"#;

struct Range {
    h: TraversalHarness,
    weapon: Entity,
}

fn fire() -> MoveIntent {
    MoveIntent {
        look_yaw: FACE_PLUS_X,
        actions: PawnActions {
            fire: true,
            ..PawnActions::default()
        },
        ..MoveIntent::default()
    }
}

fn idle() -> MoveIntent {
    MoveIntent {
        look_yaw: FACE_PLUS_X,
        ..MoveIntent::default()
    }
}

fn with_reload() -> MoveIntent {
    MoveIntent {
        actions: PawnActions {
            reload: true,
            ..PawnActions::default()
        },
        ..idle()
    }
}

/// The shooter on lane E facing +X, with the given weapon edits and ammo carried.
fn range(edit: impl FnOnce(&mut WeaponDef), carried_ammo: Option<u32>) -> Range {
    let (mut h, course) =
        TraversalHarness::on_course(0, MovementParams::default(), |c| c.short_wall).unwrap();
    let table = TagTable {
        tags: vec!["Damage.Bullet".into()],
        redirects: Vec::new(),
    };
    h.world
        .insert_resource(TagRegistry::from_table(&table).unwrap());
    CombatPlugin.install(&mut h.world);
    WeaponsPlugin.install(&mut h.world);
    let mut def = WeaponDef::from_ron(RIFLE).unwrap();
    edit(&mut def);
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
    if let Some(n) = carried_ammo {
        let mut c = Carried::default();
        c.add("ammo", n);
        h.world.insert(h.pawn, c).unwrap();
    }
    assert_eq!(course.short_wall, wp(0.0, 0.0, 18.0));
    Range { h, weapon }
}

/// A target box 5 m in front of the shooter, with a head-zone box on top.
fn target(world: &mut World) -> (Entity, Entity) {
    target_at(world, 18.0, false)
}

/// A target at `z`, its body's collider hit-relevant (rewound on a server) or not.
fn target_at(world: &mut World, z: f64, hit_relevant: bool) -> (Entity, Entity) {
    let body = world.spawn();
    world
        .insert(body, WorldTransform::at(wp(5.2, 0.9, z)))
        .unwrap();
    world.insert(body, RigidBody::fixed()).unwrap();
    world
        .insert(
            body,
            Collider {
                hit_relevant,
                ..Collider::new(ShapeRef::cuboid(Vec3::new(0.2, 0.9, 0.4)))
            },
        )
        .unwrap();
    world
        .insert(
            body,
            AttributeSet::new(&AttributeSetDef::from_ron(SET).unwrap()),
        )
        .unwrap();
    world.insert(body, DamageTaker::default()).unwrap();
    let head = world.spawn();
    world
        .insert(head, WorldTransform::at(wp(5.2, 2.0, z)))
        .unwrap();
    world.insert(head, RigidBody::fixed()).unwrap();
    world
        .insert(
            head,
            Collider::new(ShapeRef::cuboid(Vec3::new(0.2, 0.2, 0.2))),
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

fn health(world: &World, e: Entity) -> f32 {
    world
        .get::<AttributeSet>(e)
        .unwrap()
        .current("health")
        .unwrap()
}

fn shots(world: &World) -> Vec<WeaponFired> {
    world.read_events::<WeaponFired>()
}

#[test]
fn fire_rate_matches_asset() {
    for rpm in [600.0, 700.0, 450.0] {
        let mut r = range(
            |d| {
                d.rpm = rpm;
                d.mag_size = 10_000;
                d.ammo_item = None;
            },
            None,
        );
        let mut fired = 0;
        for _ in 0..600 {
            r.h.step(fire());
            fired += shots(&r.h.world).len();
        }
        // Ten seconds at the asset's rate, within one shot.
        let expected = rpm / 6.0;
        assert!(
            (fired as f32 - expected).abs() <= 1.0,
            "rpm {rpm}: {fired} shots, expected {expected}"
        );
        let w = r.h.world.get::<Weapon>(r.weapon).unwrap();
        assert_eq!(w.shot_seq as usize, fired);
    }
}

#[test]
fn single_and_burst_follow_the_trigger() {
    let mut r = range(|d| d.fire_mode = FireMode::Single, None);
    let mut fired = 0;
    for _ in 0..60 {
        r.h.step(fire());
        fired += shots(&r.h.world).len();
    }
    assert_eq!(fired, 1, "single fires once per press");
    let mut r = range(|d| d.fire_mode = FireMode::Burst { count: 3 }, None);
    r.h.step(fire());
    let mut fired = shots(&r.h.world).len();
    for _ in 0..60 {
        r.h.step(idle());
        fired += shots(&r.h.world).len();
    }
    assert_eq!(fired, 3, "a tap fires the whole burst");
}

#[test]
fn hitscan_hits_target() {
    let mut r = range(|d| d.damage.falloff.clear(), None);
    let (body, head) = target(&mut r.h.world);
    r.h.step(idle());
    r.h.step(fire());
    let s = shots(&r.h.world);
    assert_eq!(s.len(), 1);
    let hit = s[0].hit.expect("the target is in front");
    assert_eq!(hit.entity, Some(body));
    assert!((hit.distance - 5.0).abs() < 0.05, "{}", hit.distance);
    assert_eq!(s[0].owner, r.h.pawn);
    assert_eq!(health(&r.h.world, body), 980.0);
    let damaged = r.h.world.read_events::<Damaged>();
    assert_eq!(damaged[0].source, DamageSource::Weapon { shot_seq: 0 });
    assert_eq!(damaged[0].instigator, Some(r.h.pawn));
    // Aim up at the head box: the head zone doubles it.
    let pitch = (2.0f32 - 1.6).atan2(5.0);
    r.h.step(MoveIntent {
        look_pitch: pitch,
        ..idle()
    });
    for _ in 0..10 {
        r.h.step(MoveIntent {
            look_pitch: pitch,
            ..idle()
        });
    }
    r.h.step(MoveIntent {
        look_pitch: pitch,
        ..fire()
    });
    let s = shots(&r.h.world);
    assert_eq!(s[0].hit.and_then(|h| h.entity), Some(head));
    assert_eq!(health(&r.h.world, body), 940.0);
}

#[test]
fn falloff_scales_damage_by_distance() {
    let def = WeaponDef::from_ron(RIFLE).unwrap();
    assert_eq!(def.damage.falloff_at(5.0), 1.0);
    assert_eq!(def.damage.falloff_at(65.0), 0.75);
    assert_eq!(def.damage.falloff_at(500.0), 0.5);
}

#[test]
fn reload_state_machine() {
    let mut r = range(
        |d| {
            d.mag_size = 5;
            d.reload_secs = 0.5;
        },
        Some(7),
    );
    for _ in 0..120 {
        r.h.step(fire());
    }
    let w = *r.h.world.get::<Weapon>(r.weapon).unwrap();
    assert_eq!(
        (w.ammo_in_mag, w.shot_seq),
        (0, 5),
        "the magazine empties and stops"
    );
    // Pressing fire on an empty magazine starts a reload, as does pressing reload.
    r.h.step(idle());
    r.h.step(fire());
    let events = r.h.world.read_events::<WeaponEvent>();
    assert!(events.contains(&WeaponEvent::ReloadStarted { weapon: r.weapon }));
    assert!(matches!(
        r.h.world.get::<Weapon>(r.weapon).unwrap().state,
        WeaponState::Reloading { left: 30 }
    ));
    // No shots while reloading, even with fire held.
    let mut fired = 0;
    let mut reloaded_at = None;
    for t in 0..30 {
        r.h.step(fire());
        fired += shots(&r.h.world).len();
        if reloaded_at.is_none()
            && r.h
                .world
                .read_events::<WeaponEvent>()
                .iter()
                .any(|e| matches!(e, WeaponEvent::Reloaded { .. }))
        {
            reloaded_at = Some(t);
        }
    }
    assert_eq!(reloaded_at, Some(29), "0.5 s is 30 ticks");
    // The held trigger fires once on the tick the reload ends, not before.
    assert_eq!(fired, 1);
    let w = r.h.world.get::<Weapon>(r.weapon).unwrap();
    assert_eq!(w.ammo_in_mag, 4);
    assert_eq!(r.h.world.get::<Carried>(r.h.pawn).unwrap().count("ammo"), 2);
    // Empty it again; the last two rounds come in, then there is nothing to reload.
    for _ in 0..60 {
        r.h.step(fire());
    }
    r.h.step(with_reload());
    for _ in 0..40 {
        r.h.step(idle());
    }
    assert_eq!(r.h.world.get::<Weapon>(r.weapon).unwrap().ammo_in_mag, 2);
    assert_eq!(r.h.world.get::<Carried>(r.h.pawn).unwrap().count("ammo"), 0);
    r.h.step(idle());
    r.h.step(with_reload());
    assert_eq!(
        r.h.world.get::<Weapon>(r.weapon).unwrap().state,
        WeaponState::Idle,
        "no reserve, no reload"
    );
}

#[test]
fn bot_fires_through_the_same_path() {
    let mut r = range(|_| {}, None);
    let (body, _) = target(&mut r.h.world);
    r.h.step(idle());
    let intent = PawnCommand {
        look_at: Some(Vec3::new(5.0, 0.0, 0.0)),
        actions: PawnActions {
            fire: true,
            ..PawnActions::default()
        },
        ..PawnCommand::default()
    }
    .to_intent(&MoveIntent::default());
    r.h.step(intent);
    assert_eq!(shots(&r.h.world).len(), 1);
    assert!(health(&r.h.world, body) < 1000.0);
}

#[test]
fn weapons_are_deterministic() {
    let run = || {
        let mut r = range(|d| d.mag_size = 7, Some(100));
        target(&mut r.h.world);
        let mut log = Vec::new();
        for t in 0..240u32 {
            let mut i = if t % 50 < 30 { fire() } else { idle() };
            i.look_yaw += ((t % 17) as f32 - 8.0) * 0.002;
            r.h.step(i);
            for s in shots(&r.h.world) {
                log.push((t, s.shot_seq, s.hit.map(|h| h.distance.to_bits())));
            }
        }
        log
    };
    assert_eq!(run(), run());
}

#[test]
fn bad_weapons_are_refused() {
    let base = WeaponDef::from_ron(RIFLE).unwrap();
    for edit in [
        (|d: &mut WeaponDef| d.rpm = 0.0) as fn(&mut WeaponDef),
        |d| d.mag_size = 0,
        |d| d.fire_mode = FireMode::Burst { count: 0 },
        |d| d.damage.falloff = vec![(10.0, 1.0), (5.0, 0.5)],
        |d| d.delivery = Delivery::Hitscan { range_m: -1.0 },
    ] {
        let mut d = base.clone();
        edit(&mut d);
        assert!(d.validate().is_err());
    }
    let mut lib = WeaponLibrary::new();
    assert!(
        lib.add(base, &TagRegistry::new()).is_err(),
        "unknown damage type"
    );
}

#[test]
fn a_hitscan_view_replaces_the_live_world_for_its_shooter() {
    let mut r = range(|d| d.damage.falloff.clear(), None);
    r.h.step(idle());
    // The world before the target stood: what a rewound view would show.
    let before = euc_physics::SceneQuery::clone(
        &r.h.world
            .resource::<euc_physics::PhysicsWorld>()
            .unwrap()
            .query(),
    );
    let (body, _) = target(&mut r.h.world);
    r.h.step(idle());
    let fire_once = |r: &mut Range| {
        for _ in 0..10 {
            r.h.step(idle());
        }
        r.h.step(fire());
        shots(&r.h.world)[0].hit.and_then(|h| h.entity)
    };
    r.h.world.insert_resource(HitscanView {
        owner: r.h.pawn,
        query: Some(before),
        cover: None,
    });
    assert_ne!(fire_once(&mut r), Some(body), "traced in the view");
    assert_eq!(health(&r.h.world, body), 1000.0);
    // A view for another shooter leaves this one in the live world.
    let other = r.h.world.spawn();
    r.h.world.insert_resource(HitscanView {
        owner: other,
        query: None,
        cover: None,
    });
    assert_eq!(fire_once(&mut r), Some(body));
    // No view: the shot is rejected and hits nothing.
    r.h.world.insert_resource(HitscanView {
        owner: r.h.pawn,
        query: None,
        cover: None,
    });
    assert_eq!(fire_once(&mut r), None);
    assert_eq!(health(&r.h.world, body), 980.0);
    // A cover rule that refuses the hit (NETC-07): traced, but no damage, and asked once.
    let asked = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let count = std::sync::Arc::clone(&asked);
    let live =
        r.h.world
            .resource::<euc_physics::PhysicsWorld>()
            .unwrap()
            .query();
    r.h.world.insert_resource(HitscanView {
        owner: r.h.pawn,
        query: Some(euc_physics::SceneQuery::clone(&live)),
        cover: Some(std::sync::Arc::new(move |_: &World, target, _, _| {
            count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            target == body
        })),
    });
    assert_eq!(fire_once(&mut r), Some(body));
    assert_eq!(health(&r.h.world, body), 980.0, "no damage through cover");
    assert_eq!(asked.load(std::sync::atomic::Ordering::Relaxed), 1);
}

#[test]
fn a_drawn_trace_hits_targets_where_they_are_drawn() {
    let mut r = range(|_| {}, None);
    // Hit-relevant, as a pawn's hit zones are: the server rewinds it.
    let (body, _) = target_at(&mut r.h.world, 18.0, true);
    // Not hit-relevant (a door, a prop): the server traces it live (NETC-17).
    let (door, _) = target_at(&mut r.h.world, 30.0, false);
    r.h.step(idle());
    // The door is drawn 2 m along +z, but traced where it is simulated, on both traces.
    let w = &mut r.h.world;
    w.insert(
        door,
        euc_physics::VisualOffset {
            translation: Vec3::new(0.0, 0.0, 2.0),
            rotation: euc_math::Quat::IDENTITY,
        },
    )
    .unwrap();
    let (o, d) = (wp(1.0, 0.9, 30.0), Vec3::new(1.0, 0.0, 0.0));
    assert_eq!(
        trace_hitscan_drawn(w, r.h.pawn, o, d, 50.0).and_then(|h| h.entity),
        Some(door)
    );
    let (o, d) = (wp(1.0, 0.9, 32.0), Vec3::new(1.0, 0.0, 0.0));
    assert!(trace_hitscan_drawn(w, r.h.pawn, o, d, 50.0).is_none_or(|h| h.entity != Some(door)));
    let ray = |z: f64| (wp(1.0, 0.9, z), Vec3::new(1.0, 0.0, 0.0));
    let w = &mut r.h.world;
    let (o, d) = ray(18.0);
    // Undrawn: the drawn trace and the simulated one agree.
    let live = trace_hitscan(w, r.h.pawn, o, d, 50.0).unwrap();
    assert_eq!(live.entity, Some(body));
    assert_eq!(trace_hitscan_drawn(w, r.h.pawn, o, d, 50.0), Some(live));
    // Drawn 2 m along +z and turned a quarter about y: hit there, not where it is simulated.
    w.insert(
        body,
        euc_physics::VisualOffset {
            translation: Vec3::new(0.0, 0.0, 2.0),
            rotation: euc_math::Quat::from_axis_angle(Vec3::new(0.0, 1.0, 0.0), 0.5),
        },
    )
    .unwrap();
    assert_eq!(
        trace_hitscan(w, r.h.pawn, o, d, 50.0).unwrap().entity,
        Some(body)
    );
    assert_ne!(
        trace_hitscan_drawn(w, r.h.pawn, o, d, 50.0).and_then(|h| h.entity),
        Some(body)
    );
    let (o, d) = ray(20.0);
    let hit = trace_hitscan_drawn(w, r.h.pawn, o, d, 50.0).unwrap();
    assert_eq!(hit.entity, Some(body));
    // The box (half 0.2 in x) turned 0.5 rad about y, drawn at x 5.2, z 20: a ray through its
    // centre meets the turned face at 5.2 − 0.2 / cos 0.5 ≈ 4.97.
    let near = 5.2 - 0.2 / 0.5f64.cos();
    assert!((hit.position.0.x - near).abs() < 0.01, "{:?}", hit.position);
    assert!((hit.position.0.z - 20.0).abs() < 1e-3);
    assert!(trace_hitscan(w, r.h.pawn, o, d, 50.0).is_none_or(|h| h.entity != Some(body)));
}
