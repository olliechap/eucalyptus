//! Projectiles and melee: the ballistic arc, hits through the damage pipeline, the melee hit
//! window from time and from animation notifies, and hit registration replayed offline (GAME-09).

use euc_animation::{AnimNotifies, AnimNotify};
use euc_ecs::{Entity, World};
use euc_gameplay::harness::{wp, TraversalHarness, FACE_PLUS_X};
use euc_gameplay::*;
use euc_gameplay_weapons::*;
use euc_math::Vec3;
use euc_physics::{Collider, RigidBody, ShapeRef, WorldTransform};

const RIFLE: &str = include_str!("../examples/neutral.weapon.ron");

const SET: &str = r#"(name: "target", attributes: [
    (name: "health", default: 1000.0, min: Some(0.0), max: Some(1000.0))])"#;

const GRAVITY: f32 = 9.81;
const DT: f32 = 1.0 / 60.0;

fn launcher(speed: f32, gravity_scale: f32, drag: f32) -> impl FnOnce(&mut WeaponDef) {
    move |d| {
        d.name = "example_launcher".into();
        d.fire_mode = FireMode::Single;
        d.delivery = Delivery::Projectile {
            speed_mps: speed,
            gravity_scale,
            drag,
            radius_m: 0.05,
            lifetime_s: 3.0,
            inherits: 0.0,
        };
        d.damage.falloff.clear();
        d.recoil = RecoilPattern::default();
        d.spread = SpreadModel::default();
        d.ammo_item = None;
    }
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

fn view(pitch: f32, fire: bool) -> MoveIntent {
    MoveIntent {
        look_yaw: FACE_PLUS_X,
        look_pitch: pitch,
        actions: PawnActions {
            fire,
            ..PawnActions::default()
        },
        ..MoveIntent::default()
    }
}

fn shooter(edit: impl FnOnce(&mut WeaponDef)) -> (TraversalHarness, Entity) {
    let (mut h, _) =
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
    h.step(view(0.0, false));
    (h, weapon)
}

/// A target box `x` metres in front of the shooter, with a head-zone box on top.
fn target(world: &mut World, x: f32) -> (Entity, Entity) {
    let body = world.spawn();
    world
        .insert(body, WorldTransform::at(wp(f64::from(x), 0.9, 18.0)))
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
    let head = world.spawn();
    world
        .insert(head, WorldTransform::at(wp(f64::from(x), 2.0, 18.0)))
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

fn projectiles(world: &mut World) -> Vec<ProjectileShot> {
    world
        .query::<Entity>()
        .iter(world)
        .filter_map(|e| world.get::<ProjectileShot>(e).copied())
        .collect()
}

#[test]
fn ballistic_arc() {
    // With no drag one step is exact for constant gravity, so many steps match the closed form.
    let g = Vec3::new(0.0, -GRAVITY, 0.0);
    let (mut v, mut p) = (Vec3::new(20.0, 15.0, 0.0), Vec3::ZERO);
    for _ in 0..90 {
        let (nv, d) = step_ballistic(v, g, 0.0, DT);
        v = nv;
        p += d;
    }
    let t = 90.0 * DT;
    assert!((p.x - 20.0 * t).abs() < 1e-3, "{p:?}");
    assert!(
        (p.y - (15.0 * t - 0.5 * GRAVITY * t * t)).abs() < 1e-3,
        "{p:?}"
    );
    // Drag only slows it.
    let (dv, _) = step_ballistic(Vec3::new(20.0, 0.0, 0.0), Vec3::ZERO, 0.5, DT);
    assert!(dv.x < 20.0 && dv.x > 19.8);

    // A projectile in the world follows the same arc from the eye.
    let pitch = 1.2f32;
    let (mut h, _) = shooter(launcher(30.0, 1.0, 0.0));
    h.step(view(pitch, true));
    let start = projectiles(&mut h.world);
    assert_eq!(start.len(), 1, "fired and in flight");
    let origin = h.world.read_events::<WeaponFired>()[0].origin;
    let v0 = Vec3::new(0.0, pitch.sin(), 0.0) * 30.0;
    for tick in 2..30u32 {
        h.step(view(pitch, false));
        let p = projectiles(&mut h.world)[0];
        let t = tick as f32 * DT;
        let rise = p.position.relative_to(origin).y;
        let expected = v0.y * t - 0.5 * GRAVITY * t * t;
        assert!(
            (rise - expected).abs() < 2e-3,
            "tick {tick}: {rise} vs {expected}"
        );
    }
}

#[test]
fn projectile_hits_through_the_damage_pipeline() {
    let (mut h, w) = shooter(launcher(120.0, 0.0, 0.0));
    let (body, _) = target(&mut h.world, 8.2);
    let mut impacts = Vec::new();
    for t in 0..20 {
        h.step(view(0.0, t == 0));
        impacts.extend(h.world.read_events::<ShotImpact>());
    }
    assert_eq!(impacts.len(), 1);
    assert_eq!(impacts[0].target, Some(body));
    assert_eq!(impacts[0].weapon, w);
    assert_eq!(impacts[0].shot_seq, 0);
    assert!(projectiles(&mut h.world).is_empty(), "spent on the hit");
    let health = h.world.get::<AttributeSet>(body).unwrap().current("health");
    assert_eq!(health, Some(980.0));
}

#[test]
fn gravity_drops_a_slow_shot_off_the_head() {
    // Aimed at the head 8 m out: a flat shot hits the head, a slow one under gravity drops onto
    // the body.
    let pitch = (2.0f32 - 1.6).atan2(8.0);
    let zone_hit = |speed: f32, gravity: f32| {
        let (mut h, _) = shooter(launcher(speed, gravity, 0.0));
        let (body, head) = target(&mut h.world, 8.2);
        for _ in 0..10 {
            h.step(view(pitch, false));
        }
        let mut impacts = Vec::new();
        for t in 0..120 {
            h.step(view(pitch, t == 0));
            impacts.extend(h.world.read_events::<ShotImpact>());
        }
        let e = impacts[0].hit.entity.unwrap();
        assert_eq!(impacts[0].target, Some(body));
        e == head
    };
    assert!(zone_hit(200.0, 0.0), "a flat shot hits the head");
    assert!(!zone_hit(20.0, 1.0), "a slow shot drops onto the body");
}

#[test]
fn projectiles_expire() {
    let (mut h, _) = shooter(|d| {
        launcher(10.0, 0.0, 0.0)(d);
        if let Delivery::Projectile { lifetime_s, .. } = &mut d.delivery {
            *lifetime_s = 0.5;
        }
    });
    let mut expired = 0;
    for t in 0..60 {
        h.step(view(1.4, t == 0));
        expired += h.world.read_events::<ProjectileExpired>().len();
        if t == 28 {
            assert_eq!(projectiles(&mut h.world).len(), 1);
        }
    }
    assert_eq!(expired, 1);
    assert!(projectiles(&mut h.world).is_empty());
}

/// Swings at a target 1.2 m away and returns the ticks it took damage on.
fn swing_damage_ticks(
    h: &mut TraversalHarness,
    body: Entity,
    notify: impl Fn(u32) -> Vec<AnimNotify>,
    animated: bool,
) -> Vec<u32> {
    let mut ticks = Vec::new();
    for t in 0..60u32 {
        if animated {
            h.world.insert(h.pawn, AnimNotifies(notify(t))).unwrap();
        }
        h.step(view(0.0, t == 0));
        if h.world
            .read_events::<Damaged>()
            .iter()
            .any(|d| d.target == body)
        {
            ticks.push(t);
        }
    }
    ticks
}

#[test]
fn melee_hits_once_inside_its_window() {
    let (mut h, _) = shooter(sword);
    let (body, _) = target(&mut h.world, 1.2);
    let ticks = swing_damage_ticks(&mut h, body, |_| Vec::new(), false);
    // The window opens 0.2 s into the swing: tick 12. One hit per target per swing.
    assert_eq!(ticks, vec![12]);
    let health = h.world.get::<AttributeSet>(body).unwrap().current("health");
    assert_eq!(health, Some(950.0));
    // Out of reach, nothing.
    let (mut h, _) = shooter(sword);
    let (far, _) = target(&mut h.world, 3.0);
    assert!(swing_damage_ticks(&mut h, far, |_| Vec::new(), false).is_empty());
}

/// A window that falls between two ticks still hits, at the tick after it opens: also one inside the
/// swing's last tick, and one that an animation opens and closes in the same tick.
#[test]
fn a_window_between_ticks_still_hits() {
    fn flash(d: &mut WeaponDef, window: (f32, f32)) {
        sword(d);
        if let Delivery::Melee { window_s, .. } = &mut d.delivery {
            *window_s = window;
        }
    }
    let none = |_| Vec::new();
    let (mut h, _) = shooter(|d| flash(d, (0.205, 0.212)));
    let (body, _) = target(&mut h.world, 1.2);
    assert_eq!(swing_damage_ticks(&mut h, body, none, false), vec![13]);
    let (mut h, _) = shooter(|d| flash(d, (0.59, 0.6)));
    let (body, _) = target(&mut h.world, 1.2);
    assert_eq!(swing_damage_ticks(&mut h, body, none, false), vec![36]);

    let cue = |name| AnimNotify::Generic {
        id: AnimNotify::cue_id(name),
    };
    let both = |t| match t {
        4 => vec![cue(MELEE_OPEN), cue(MELEE_CLOSE)],
        _ => Vec::new(),
    };
    let (mut h, _) = shooter(sword);
    let (body, _) = target(&mut h.world, 1.2);
    assert_eq!(swing_damage_ticks(&mut h, body, both, true), vec![4]);
}

#[test]
fn melee_hit_window_from_notifies() {
    let open = AnimNotify::Generic {
        id: AnimNotify::cue_id(MELEE_OPEN),
    };
    let close = AnimNotify::Generic {
        id: AnimNotify::cue_id(MELEE_CLOSE),
    };
    // The animation opens the window at tick 4, well before the timed 0.2 s.
    let (mut h, _) = shooter(sword);
    let (body, _) = target(&mut h.world, 1.2);
    let ticks = swing_damage_ticks(
        &mut h,
        body,
        |t| match t {
            4 => vec![open],
            8 => vec![close],
            _ => Vec::new(),
        },
        true,
    );
    assert_eq!(ticks, vec![4]);
    // An animation that never opens the window never hits, whatever the timing says.
    let (mut h, _) = shooter(sword);
    let (body, _) = target(&mut h.world, 1.2);
    assert!(swing_damage_ticks(&mut h, body, |_| Vec::new(), true).is_empty());
    // A target that steps in after the window closes is not hit.
    let (mut h, _) = shooter(sword);
    let mut late = None;
    let mut hits = 0;
    for t in 0..60u32 {
        let n = match t {
            2 => vec![open],
            5 => vec![close],
            _ => Vec::new(),
        };
        h.world.insert(h.pawn, AnimNotifies(n)).unwrap();
        if t == 6 {
            late = Some(target(&mut h.world, 1.2).0);
        }
        h.step(view(0.0, t == 0));
        hits += h
            .world
            .read_events::<Damaged>()
            .iter()
            .filter(|d| Some(d.target) == late)
            .count();
    }
    assert_eq!(hits, 0);
}

#[test]
fn hit_registration_offline() {
    // The server replays the client's inputs with the same sweep code and registers the same
    // hits: shot, target and impact point to the bit.
    let run = || {
        let (mut h, _) = shooter(|d| {
            launcher(60.0, 1.0, 0.05)(d);
            d.fire_mode = FireMode::Auto;
            d.rpm = 300.0;
        });
        let (a, _) = target(&mut h.world, 8.2);
        h.world
            .insert(a, WorldTransform::at(wp(8.2, 0.9, 18.3)))
            .unwrap();
        let (b, _) = target(&mut h.world, 6.2);
        h.world
            .insert(b, WorldTransform::at(wp(6.2, 0.9, 17.4)))
            .unwrap();
        let mut log = Vec::new();
        for t in 0..180u32 {
            let yaw = ((t % 23) as f32 - 11.0) * 0.004;
            let mut i = view(0.02 + (t % 7) as f32 * 0.003, t % 60 < 40);
            i.look_yaw += yaw;
            h.step(i);
            for s in h.world.read_events::<ShotImpact>() {
                let p = s.hit.position.relative_to(wp(0.0, 0.0, 0.0));
                log.push((
                    t,
                    s.shot_seq,
                    s.target.map(|e| e.to_bits()),
                    p.x.to_bits(),
                    p.y.to_bits(),
                    p.z.to_bits(),
                ));
            }
        }
        log
    };
    let client = run();
    assert!(client.len() > 10, "{}", client.len());
    assert!(client.iter().any(|l| l.2.is_some()));
    assert_eq!(client, run());
}

#[test]
fn bad_projectiles_and_swings_are_refused() {
    let base = WeaponDef::from_ron(RIFLE).unwrap();
    let mut good = base.clone();
    launcher(50.0, 1.0, 0.0)(&mut good);
    assert!(good.validate().is_ok());
    let mut good_sword = base.clone();
    sword(&mut good_sword);
    assert!(good_sword.validate().is_ok());
    for delivery in [
        Delivery::Projectile {
            speed_mps: 10.0,
            gravity_scale: 1.0,
            drag: 0.0,
            radius_m: 0.0,
            lifetime_s: 1.0,
            inherits: -0.1,
        },
        Delivery::Projectile {
            speed_mps: 10.0,
            gravity_scale: 1.0,
            drag: 0.0,
            radius_m: 0.0,
            lifetime_s: 1.0,
            inherits: 1.1,
        },
        Delivery::Projectile {
            speed_mps: 10.0,
            gravity_scale: 1.0,
            drag: 0.0,
            radius_m: 0.0,
            lifetime_s: 1.0,
            inherits: f32::NAN,
        },
        Delivery::Projectile {
            speed_mps: 0.0,
            gravity_scale: 1.0,
            drag: 0.0,
            radius_m: 0.0,
            lifetime_s: 1.0,
            inherits: 0.0,
        },
        Delivery::Projectile {
            speed_mps: 10.0,
            gravity_scale: f32::NAN,
            drag: 0.0,
            radius_m: 0.0,
            lifetime_s: 1.0,
            inherits: 0.0,
        },
        Delivery::Projectile {
            speed_mps: 10.0,
            gravity_scale: 1.0,
            drag: -1.0,
            radius_m: 0.0,
            lifetime_s: 1.0,
            inherits: 0.0,
        },
        Delivery::Melee {
            reach_m: 2.0,
            radius_m: 0.3,
            swing_secs: 0.5,
            window_s: (0.3, 0.2),
            max_targets: 4,
        },
        Delivery::Melee {
            reach_m: 2.0,
            radius_m: 0.3,
            swing_secs: 0.5,
            window_s: (0.2, 0.8),
            max_targets: 4,
        },
    ] {
        let mut d = base.clone();
        d.delivery = delivery;
        assert!(d.validate().is_err(), "{delivery:?}");
    }
}

#[test]
fn pellets_spread_apart_and_pellet_zero_is_the_shot() {
    // A one-pellet launcher and an eight-pellet one with the same seed and spread.
    let spread = |d: &mut WeaponDef| {
        d.spread = SpreadModel {
            base_deg: 4.0,
            max_deg: 4.0,
            ..SpreadModel::default()
        };
    };
    let fire = |pellets: u8| {
        let (mut h, _) = shooter(|d| {
            launcher(10.0, 0.0, 0.0)(d);
            spread(d);
            d.pellets = pellets;
        });
        h.step(view(1.2, true));
        let mut shots = projectiles(&mut h.world);
        shots.sort_by_key(|s| s.pellet);
        let fired = h.world.read_events::<WeaponFired>();
        (shots, fired)
    };
    let (one, one_fired) = fire(1);
    let (eight, eight_fired) = fire(8);
    assert_eq!((one.len(), one_fired.len()), (1, 1));
    assert_eq!((eight.len(), eight_fired.len()), (8, 8));
    assert_eq!(
        eight.iter().map(|s| s.pellet).collect::<Vec<_>>(),
        (0..8).collect::<Vec<u8>>()
    );
    assert!(eight.iter().all(|s| s.shot_seq == 0), "one shot");
    assert_eq!(eight[0].velocity, one[0].velocity, "pellet 0 is the shot");
    for (i, a) in eight.iter().enumerate() {
        for b in &eight[i + 1..] {
            assert_ne!(a.velocity, b.velocity, "each pellet draws its own spread");
        }
    }
    // Pellets past the most a key holds are refused.
    let mut def = WeaponDef::from_ron(RIFLE).unwrap();
    def.pellets = 33;
    assert!(def.validate().is_err());
    def.pellets = 0;
    assert!(def.validate().is_err());
}
