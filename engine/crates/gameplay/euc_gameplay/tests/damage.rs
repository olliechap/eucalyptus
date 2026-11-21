//! The damage pipeline and hit zones (GAME-06).

use euc_ecs::{Entity, World, WorldDesc};
use euc_gameplay::*;
use euc_math::Vec3;

const SET: &str = r#"(
    name: "character",
    attributes: [
        (name: "health", default: 100.0, min: Some(0.0), max: Some(100.0)),
        (name: "armour", default: 0.0, min: Some(0.0)),
    ],
)"#;

fn world() -> World {
    let mut world = World::new(WorldDesc::default());
    let table = TagTable {
        tags: [
            "Damage",
            "Damage.Bullet",
            "Damage.Fire",
            "Damage.Fire.Napalm",
            "Damage.Fall",
        ]
        .iter()
        .map(|t| t.to_string())
        .collect(),
        redirects: Vec::new(),
    };
    world.insert_resource(TagRegistry::from_table(&table).unwrap());
    CombatPlugin.install(&mut world);
    world
}

fn tag(w: &World, name: &str) -> TagId {
    w.resource::<TagRegistry>().unwrap().get(name).unwrap()
}

fn body(w: &mut World, taker: DamageTaker) -> Entity {
    let e = w.spawn();
    w.insert(
        e,
        AttributeSet::new(&AttributeSetDef::from_ron(SET).unwrap()),
    )
    .unwrap();
    w.insert(e, taker).unwrap();
    e
}

fn hit(
    w: &World,
    instigator: Option<Entity>,
    target: Entity,
    amount: f32,
    ty: &str,
    zone: HitZone,
    shot: u32,
) -> DamageRequest {
    DamageRequest {
        instigator,
        target,
        amount,
        damage_type: tag(w, ty),
        hit_zone: zone,
        impulse: Vec3::new(0.0, 0.0, -1.0),
        source: DamageSource::Weapon { shot_seq: shot },
    }
}

fn health(w: &World, e: Entity) -> f32 {
    w.get::<AttributeSet>(e).unwrap().current("health").unwrap()
}

#[test]
fn headshot_multiplier_applies() {
    let mut w = world();
    let target = body(&mut w, DamageTaker::default());
    let r = hit(&w, None, target, 20.0, "Damage.Bullet", HitZone::Head, 1);
    send_damage(&mut w, r);
    w.run_fixed_ticks(1);
    assert_eq!(health(&w, target), 60.0);
    let r = hit(&w, None, target, 20.0, "Damage.Bullet", HitZone::Torso, 2);
    send_damage(&mut w, r);
    w.run_fixed_ticks(1);
    assert_eq!(health(&w, target), 40.0);
}

#[test]
fn events_in_order() {
    let mut w = world();
    let shooter = w.spawn();
    let target = body(
        &mut w,
        DamageTaker {
            downed_health: Some(30.0),
            ..DamageTaker::default()
        },
    );
    // Sent out of order: the pass sorts by shot.
    for (shot, amount) in [(3, 50.0), (1, 60.0), (2, 50.0)] {
        let r = hit(
            &w,
            Some(shooter),
            target,
            amount,
            "Damage.Bullet",
            HitZone::Body,
            shot,
        );
        send_damage(&mut w, r);
    }
    w.run_fixed_ticks(1);
    let damaged = w.read_events::<Damaged>();
    let shots: Vec<_> = damaged.iter().map(|d| d.source).collect();
    assert_eq!(
        shots,
        [1, 2, 3]
            .map(|s| DamageSource::Weapon { shot_seq: s })
            .to_vec()
    );
    // 100 - 60 = 40; -50 downs at 30 health; -50 kills.
    assert_eq!(
        damaged.iter().map(|d| d.health_after).collect::<Vec<_>>(),
        [40.0, 30.0, 0.0]
    );
    let downed = w.read_events::<Downed>();
    let killed = w.read_events::<Killed>();
    assert_eq!(downed.len(), 1);
    assert_eq!(downed[0].source, DamageSource::Weapon { shot_seq: 2 });
    assert_eq!(killed.len(), 1);
    assert_eq!(killed[0].killer, Some(shooter));
    assert_eq!(killed[0].source, DamageSource::Weapon { shot_seq: 3 });
    assert_eq!(w.get::<DamageTaker>(target).unwrap().state, LifeState::Dead);
    let log: Vec<_> = w
        .resource::<DamageLog>()
        .unwrap()
        .entries()
        .map(|e| e.state_after)
        .collect();
    assert_eq!(log, [LifeState::Alive, LifeState::Downed, LifeState::Dead]);
    // The dead take no more.
    let r = hit(
        &w,
        Some(shooter),
        target,
        5.0,
        "Damage.Bullet",
        HitZone::Body,
        4,
    );
    send_damage(&mut w, r);
    w.run_fixed_ticks(1);
    assert_eq!(w.resource::<DamageLog>().unwrap().len(), 3);
    assert!(revive(&mut w, target, 50.0));
    assert_eq!(health(&w, target), 50.0);
    assert_eq!(
        w.get::<DamageTaker>(target).unwrap().state,
        LifeState::Alive
    );
}

/// A table of requests and what each comes to: resistances by type (most specific wins), armour
/// and zones together.
#[test]
fn golden_damage_scenarios() {
    struct Case {
        amount: f32,
        ty: &'static str,
        zone: HitZone,
        armour: f32,
        expect_applied: f32,
    }
    let cases = [
        Case {
            amount: 10.0,
            ty: "Damage.Bullet",
            zone: HitZone::Body,
            armour: 0.0,
            expect_applied: 10.0,
        },
        Case {
            amount: 10.0,
            ty: "Damage.Bullet",
            zone: HitZone::Head,
            armour: 0.0,
            expect_applied: 20.0,
        },
        Case {
            amount: 10.0,
            ty: "Damage.Bullet",
            zone: HitZone::Leg,
            armour: 0.0,
            expect_applied: 7.5,
        },
        Case {
            amount: 10.0,
            ty: "Damage.Bullet",
            zone: HitZone::Body,
            armour: 100.0,
            expect_applied: 5.0,
        },
        Case {
            amount: 10.0,
            ty: "Damage.Fire",
            zone: HitZone::Body,
            armour: 0.0,
            expect_applied: 5.0,
        },
        Case {
            amount: 10.0,
            ty: "Damage.Fire.Napalm",
            zone: HitZone::Body,
            armour: 0.0,
            expect_applied: 5.0,
        },
        Case {
            amount: 10.0,
            ty: "Damage.Fall",
            zone: HitZone::Head,
            armour: 0.0,
            expect_applied: 0.0,
        },
        Case {
            amount: -10.0,
            ty: "Damage.Bullet",
            zone: HitZone::Body,
            armour: 0.0,
            expect_applied: 0.0,
        },
    ];
    let mut w = world();
    for (i, c) in cases.iter().enumerate() {
        let target = body(
            &mut w,
            DamageTaker {
                armour: Some("armour".into()),
                zone_multipliers: vec![(HitZone::Head, 2.0), (HitZone::Leg, 0.75)],
                resistances: vec![("Damage.Fire".into(), 0.5), ("Damage.Fall".into(), 0.0)],
                ..DamageTaker::default()
            },
        );
        let set = w.get_mut::<AttributeSet>(target).unwrap();
        let armour = set.id("armour").unwrap();
        set.set_base(armour, c.armour).unwrap();
        // Environment damage takes the same path as a shot.
        let source = if i % 2 == 0 {
            DamageSource::Environment
        } else {
            DamageSource::Weapon { shot_seq: i as u32 }
        };
        let r = DamageRequest {
            source,
            ..hit(&w, None, target, c.amount, c.ty, c.zone, 0)
        };
        send_damage(&mut w, r);
        w.run_fixed_ticks(1);
        assert_eq!(health(&w, target), 100.0 - c.expect_applied, "case {i}");
    }
}

#[test]
fn hit_zones_resolve_from_colliders() {
    let mut w = world();
    let pawn = body(&mut w, DamageTaker::default());
    let head = w.spawn();
    w.insert(
        head,
        HitZoneCollider {
            owner: pawn,
            zone: HitZone::Head,
        },
    )
    .unwrap();
    let wall = w.spawn();
    assert_eq!(resolve_hit(&w, head), Some((pawn, HitZone::Head)));
    assert_eq!(resolve_hit(&w, pawn), Some((pawn, HitZone::Body)));
    assert_eq!(resolve_hit(&w, wall), None);
}

#[test]
fn effects_and_damage_share_the_tick() {
    // Four hand-built requests marked `DamageSource::Effect` in one tick: resistances apply to
    // each and they all land that tick. This does not show that effects use the pipeline:
    // GAME-05's effects change attributes directly and send no request.
    let mut w = world();
    let target = body(
        &mut w,
        DamageTaker {
            resistances: vec![("Damage.Fire".into(), 0.5)],
            ..DamageTaker::default()
        },
    );
    let fire = tag(&w, "Damage.Fire");
    for _ in 0..4 {
        send_damage(
            &mut w,
            DamageRequest {
                instigator: None,
                target,
                amount: 10.0,
                damage_type: fire,
                hit_zone: HitZone::Body,
                impulse: Vec3::ZERO,
                source: DamageSource::Effect,
            },
        );
    }
    w.run_fixed_ticks(1);
    assert_eq!(health(&w, target), 80.0);
}
