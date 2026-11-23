//! GAME-32: sight-blocking volumes block bots' perception and server line of sight while they
//! are dense enough, at the threshold whose opacity VFX draws at floor 1.

use euc_behavior::{
    FactionId, Perceivable, Perception, PerceptionMemory, SenseKind, SightBlockers,
};
use euc_ecs::{Entity, World, WorldDesc};
use euc_gameplay::harness::wp;
use euc_gameplay::*;
use euc_math::{SightShape, SightVolume, Vec3, WorldPos};
use euc_physics::{PhysicsPlugin, PhysicsWorld, PhysicsWorldDesc, WorldTransform};

/// Smoke 5 m in front of the bot: a 2 m sphere, full core depth 6 (opacity 0.9975 through its
/// middle), one tick to grow, held to tick 40, then thinning to nothing by tick 100.
fn smoke() -> SmokeSpawn {
    SmokeSpawn {
        centre: wp(5.0, 1.3, 0.0),
        shape: SmokeShape::Sphere { radius: 2.0 },
        core_depth: 6.0,
        start_tick: 0,
        grow_ticks: 1,
        hold_ticks: 40,
        fade_ticks: 60,
    }
}

/// A bot at the origin looking along +X and a target 10 m out, with smoke between.
fn arena() -> (World, Entity, Entity) {
    let mut w = World::new(WorldDesc::default());
    PhysicsPlugin::new(PhysicsWorldDesc {
        deterministic: true,
        ..PhysicsWorldDesc::default()
    })
    .install(&mut w)
    .unwrap();
    BotsPlugin.install(&mut w);
    let bot = w.spawn();
    w.insert(bot, WorldTransform::at(wp(0.0, 0.0, 0.0)))
        .unwrap();
    w.insert(
        bot,
        Perception {
            look_dir: Vec3::new(1.0, 0.0, 0.0),
            ..Perception::default()
        },
    )
    .unwrap();
    let target = w.spawn();
    w.insert(target, WorldTransform::at(wp(10.0, 0.0, 0.0)))
        .unwrap();
    w.insert(
        target,
        Perceivable {
            faction: FactionId(1),
            ..Perceivable::default()
        },
    )
    .unwrap();
    let cloud = w.spawn();
    w.insert(cloud, SightBlocker { spawn: smoke() }).unwrap();
    (w, bot, target)
}

fn sees(w: &World, bot: Entity, target: Entity) -> bool {
    w.get::<PerceptionMemory>(bot).is_some_and(|m| {
        m.records
            .iter()
            .any(|r| r.target == target && r.sense == SenseKind::Sight)
    })
}

fn tick(w: &World) -> u64 {
    w.resource::<PhysicsWorld>().unwrap().tick()
}

#[test]
fn a_bot_behind_smoke_does_not_see_its_target_until_it_thins() {
    let (mut w, bot, target) = arena();
    w.run_fixed_ticks(30);
    assert!(!sees(&w, bot, target), "the smoke hides the target");
    let eye = wp(0.0, 1.6, 0.0);
    let chest = wp(10.0, 1.2, 0.0);
    assert!(sight_blocked(&w, eye, chest), "server line of sight agrees");

    // Thinning: blocked until the depth through the middle falls below the threshold.
    let mut first_seen = None;
    while tick(&w) < smoke().end_tick() + 5 {
        w.run_fixed_ticks(1);
        if first_seen.is_none() && sees(&w, bot, target) {
            first_seen = Some(tick(&w));
        }
    }
    let first_seen = first_seen.expect("the bot sees the target once the smoke thins");
    assert!(
        first_seen > 41 && first_seen < smoke().end_tick(),
        "seen at tick {first_seen}, while the smoke is thinning"
    );
    assert!(!sight_blocked(&w, eye, chest), "gone, it blocks nothing");

    // Without smoke the bot sees at once.
    let (mut w, bot, target) = arena();
    let clouds: Vec<Entity> = w
        .query::<(Entity, &SightBlocker)>()
        .iter(&w)
        .map(|(e, _)| e)
        .collect();
    for c in clouds {
        w.despawn(c).unwrap();
    }
    w.run_fixed_ticks(3);
    assert!(sees(&w, bot, target));
}

#[test]
fn a_volume_grows_holds_and_thins_by_tick() {
    let s = SmokeSpawn {
        grow_ticks: 4,
        hold_ticks: 2,
        fade_ticks: 4,
        start_tick: 100,
        ..smoke()
    };
    let radius = |t| {
        smoke_volume(&s, t).map(|v| match v.shape {
            SightShape::Sphere { radius } => radius,
            SightShape::Box { .. } => unreachable!(),
        })
    };
    let depth = |t| smoke_volume(&s, t).map(|v| v.core_depth);
    assert_eq!(radius(99), None);
    assert_eq!(radius(100), Some(0.5));
    assert_eq!(radius(103), Some(2.0));
    assert_eq!(depth(103), Some(6.0));
    assert_eq!(depth(105), Some(6.0));
    assert_eq!(depth(106), Some(6.0));
    assert_eq!(depth(107), Some(4.5));
    assert_eq!(depth(109), Some(1.5));
    assert_eq!(radius(110), None);
    assert_eq!(s.end_tick(), 110);
    // Growing keeps the density: depth scales with the core line.
    assert_eq!(depth(101), Some(3.0));
}

/// VFX-11's twin of a pixel's opacity: floor × (1 − exp(−τ)), τ summed over the volumes.
fn drawn_opacity(volumes: &[SightVolume], floor: f32, from: WorldPos, to: WorldPos) -> f32 {
    let tau: f32 = volumes.iter().map(|v| v.optical_depth(from, to)).sum();
    floor * (1.0 - (-tau).exp())
}

#[test]
fn the_threshold_line_matches_the_opacity_vfx_draws_at_floor_one() {
    for opacity in [0.5f32, 0.9, 0.99] {
        let blocking = SightBlocking { opacity };
        let volume = SightVolume {
            centre: wp(0.0, 0.0, 0.0),
            shape: SightShape::Sphere { radius: 3.0 },
            core_depth: 8.0,
        };
        let blockers = SightBlockers {
            volumes: vec![volume],
            blocking_depth: blocking.blocking_depth(),
        };
        // Sight lines along X at offsets from the core outward: the chord, and so the opacity,
        // falls as the line moves out; blocked must flip where the drawn opacity crosses.
        let mut flips = 0;
        let mut last = true;
        for k in 0..=300 {
            let y = 3.0 * f64::from(k) / 300.0;
            let (from, to) = (wp(-10.0, y, 0.0), wp(10.0, y, 0.0));
            let drawn = drawn_opacity(&blockers.volumes, 1.0, from, to);
            let blocked = blockers.blocks(from, to);
            // Away from the line itself the two agree exactly; at it, within float rounding.
            if (drawn - opacity).abs() > 1e-5 {
                assert_eq!(
                    blocked,
                    drawn >= opacity,
                    "opacity {opacity} at y {y}: drawn {drawn}"
                );
            }
            if blocked != last {
                flips += 1;
                last = blocked;
            }
        }
        assert_eq!(
            flips, 1,
            "opacity {opacity}: one edge between blocked and clear"
        );
    }
    // The setting is declared and read.
    use euc_reflect::settings::{Catalogue, ModuleSettings, SettingValue, Values};
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../../docs/game-engine/modules/gameplay/gameplay-framework.settings.ron"
    );
    let module = ModuleSettings::from_ron(&std::fs::read_to_string(path).unwrap()).unwrap();
    let catalogue = Catalogue::new(vec![module]);
    let defaults = catalogue.resolve(&Values::new(), None);
    assert_eq!(
        SightBlocking::from_resolved(&defaults),
        SightBlocking::default()
    );
    let mut values = Values::new();
    values.set("gameplay.sight_block_opacity", SettingValue::Float(0.75));
    let resolved = catalogue.resolve(&values, None);
    assert_eq!(SightBlocking::from_resolved(&resolved).opacity, 0.75);
}

/// A client's frame: each smoke's `Occluding` emitter takes the smoke's volume at `tick`,
/// keeping its colour.
fn draw_smoke(w: &mut World, tick: u64) {
    for (e, volume) in smoke_volumes_at(w, tick) {
        if let Some(emitter) = w.get::<euc_vfx::Emitter>(e) {
            let mut emitter = emitter.clone();
            if let Some(o) = emitter.occluder.as_mut() {
                o.volume = volume;
            }
            w.insert(e, emitter).unwrap();
        }
    }
}

#[test]
fn a_smoke_emitter_follows_its_volume() {
    use euc_vfx::{Emitter, Occluder, VfxImportance, VfxSeed, VfxSystemId};
    let (mut w, _, _) = arena();
    let cloud = w
        .query::<(Entity, &SightBlocker)>()
        .iter(&w)
        .map(|(e, _)| e)
        .next()
        .unwrap();
    let colour = [0.2, 0.3, 0.4];
    let first = smoke_volume(&smoke(), 0).unwrap();
    w.insert(
        cloud,
        Emitter {
            importance: VfxImportance::Occluding,
            occluder: Some(Occluder {
                volume: first,
                colour,
            }),
            ..Emitter::new(VfxSystemId(0), VfxSeed(7))
        },
    )
    .unwrap();
    for tick in [0, 20, 50, 70, smoke().end_tick() + 1] {
        draw_smoke(&mut w, tick);
        let o = w.get::<Emitter>(cloud).unwrap().occluder.unwrap();
        assert_eq!(o.colour, colour, "the colour is kept");
        match smoke_volume(&smoke(), tick) {
            Some(v) => assert_eq!(o.volume, v, "tick {tick}"),
            None => assert_eq!(o.volume.core_depth, 0.0, "gone, it draws nothing"),
        }
    }
}

#[test]
fn an_invalid_spawn_blocks_nothing_and_draws_nothing() {
    let infinite = SmokeSpawn {
        core_depth: f32::INFINITY,
        ..smoke()
    };
    let skewed = SmokeSpawn {
        shape: SmokeShape::Box {
            half_extents: Vec3::new(2.0, 2.0, 2.0),
            rotation: euc_math::Quat {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 2.0,
            },
        },
        ..smoke()
    };
    // Finite, but its square would overflow: past `SIGHT_MAX_SIZE` (GAME-47 review).
    let huge = SmokeSpawn {
        shape: SmokeShape::Sphere { radius: 2.0e19 },
        ..smoke()
    };
    let deep = SmokeSpawn {
        core_depth: euc_math::SIGHT_MAX_SIZE * 2.0,
        ..smoke()
    };
    for bad in [infinite, skewed, huge, deep] {
        assert!(!bad.is_valid());
        assert_eq!(smoke_volume(&bad, 10), None);
        let (mut w, bot, target) = arena();
        let clouds: Vec<Entity> = w
            .query::<(Entity, &SightBlocker)>()
            .iter(&w)
            .map(|(e, _)| e)
            .collect();
        for c in &clouds {
            w.insert(*c, SightBlocker { spawn: bad }).unwrap();
        }
        w.run_fixed_ticks(5);
        assert!(sees(&w, bot, target), "perception: {bad:?}");
        assert!(w.resource::<SightBlockers>().unwrap().volumes.is_empty());
        assert!(!sight_blocked(&w, wp(0.0, 1.6, 0.0), wp(10.0, 1.2, 0.0)));
        for (_, volume) in smoke_volumes_at(&w, tick(&w)) {
            assert_eq!(volume.core_depth, 0.0, "{bad:?}");
            assert_eq!(volume.extinction(), 0.0);
        }
    }
    // A unit rotation within the tolerance is valid.
    let near = SmokeSpawn {
        shape: SmokeShape::Box {
            half_extents: Vec3::new(2.0, 2.0, 2.0),
            rotation: euc_math::Quat {
                x: 0.0,
                y: 0.0,
                z: 0.0,
                w: 1.0004,
            },
        },
        ..smoke()
    };
    assert!(near.is_valid());
}
