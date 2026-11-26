//! GAME-32: smoke replicates as spawn data, and a client's sight-blocking volume at a tick is the
//! server's bit for bit.

mod common;

use common::*;
use euc_ecs::{Entity, World};
use euc_gameplay::{
    sight_tick, smoke_volume, GameplayError, SightBlocker, SightBlockerStats, SmokeShape,
    SmokeSpawn,
};
use euc_gameplay_net::{make_networked_smoke, NetSightBlocker};
use euc_math::{DVec3, Quat, SightShape, SightVolume, Vec3, WorldPos, MAX_LIVE_SIGHT_BLOCKERS};
use euc_physics::WorldTransform;
use euc_replication::ReplicationRegistry;

fn spawns() -> [SmokeSpawn; 2] {
    [
        SmokeSpawn {
            centre: WorldPos(DVec3::new(3.123_456_789_012_3, 1.7, -2.9)),
            shape: SmokeShape::Sphere { radius: 4.3 },
            core_depth: 5.7,
            start_tick: 20,
            grow_ticks: 37,
            hold_ticks: 11,
            fade_ticks: 53,
        },
        SmokeSpawn {
            centre: WorldPos(DVec3::new(-7.25, 0.4, 12.000_000_1)),
            shape: SmokeShape::Box {
                half_extents: Vec3::new(2.1, 1.3, 3.7),
                rotation: Quat {
                    x: 0.0,
                    y: 0.382_683_43,
                    z: 0.0,
                    w: 0.923_879_5,
                },
            },
            core_depth: 3.3,
            start_tick: 5,
            grow_ticks: 13,
            hold_ticks: 0,
            fade_ticks: 29,
        },
    ]
}

fn server(world: &mut World, reg: &ReplicationRegistry, _: &[Entity]) {
    for spawn in spawns() {
        let e = world.spawn();
        world.insert(e, WorldTransform::at(spawn.centre)).unwrap();
        make_networked_smoke(world, e, spawn, reg.class("prop").unwrap()).unwrap();
    }
}

/// A server that tries to spawn two more networked smokes than the cap (VFX-25).
fn crowded_server(world: &mut World, reg: &ReplicationRegistry, _: &[Entity]) {
    let max = MAX_LIVE_SIGHT_BLOCKERS as u32;
    let now = sight_tick(world);
    for k in 0..max + 2 {
        let spawn = SmokeSpawn {
            centre: WorldPos(DVec3::new(0.25 * f64::from(k), 1.0, 0.0)),
            start_tick: now,
            ..spawns()[0]
        };
        let e = world.spawn();
        world.insert(e, WorldTransform::at(spawn.centre)).unwrap();
        let made = make_networked_smoke(world, e, spawn, reg.class("prop").unwrap());
        if k < max {
            made.unwrap();
        } else {
            assert_eq!(
                made,
                Err(GameplayError::TooManySightBlockers {
                    max: MAX_LIVE_SIGHT_BLOCKERS
                }),
                "smoke {k}"
            );
            assert!(world.get::<SightBlocker>(e).is_none());
            assert!(world.get::<NetSightBlocker>(e).is_none());
        }
    }
}

/// Every bit of a volume.
fn bits(v: Option<SightVolume>) -> Vec<u64> {
    let Some(v) = v else {
        return vec![u64::MAX];
    };
    let mut out = vec![
        v.centre.0.x.to_bits(),
        v.centre.0.y.to_bits(),
        v.centre.0.z.to_bits(),
        u64::from(v.core_depth.to_bits()),
    ];
    match v.shape {
        SightShape::Sphere { radius } => out.push(u64::from(radius.to_bits())),
        SightShape::Box {
            half_extents: h,
            rotation: r,
        } => out.extend(
            [h.x, h.y, h.z, r.x, r.y, r.z, r.w]
                .iter()
                .map(|f| u64::from(f.to_bits())),
        ),
    }
    out
}

fn blockers(world: &mut World) -> Vec<SmokeSpawn> {
    let mut found: Vec<(Entity, SmokeSpawn)> = world
        .query::<(Entity, &SightBlocker)>()
        .iter(world)
        .map(|(e, b)| (e, *b.spawn()))
        .collect();
    found.sort_by_key(|(_, s)| s.start_tick);
    found.into_iter().map(|(_, s)| s).collect()
}

#[test]
fn server_and_client_volumes_are_bit_equal_at_a_tick() {
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            server,
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    scene.frames(30);
    let on_server = blockers(&mut scene.server_world.lock().unwrap());
    let on_client = blockers(&mut scene.clients[0].world.lock().unwrap());
    assert_eq!(on_server.len(), 2);
    assert_eq!(on_client.len(), 2, "the client has both smokes");
    for (s, c) in on_server.iter().zip(&on_client) {
        let mut seen = 0;
        for tick in 0..s.end_tick() + 3 {
            let (sv, cv) = (smoke_volume(s, tick), smoke_volume(c, tick));
            assert_eq!(bits(sv), bits(cv), "tick {tick}");
            seen += usize::from(sv.is_some());
        }
        assert!(seen > 0);
    }
}

#[test]
fn smoke_spawn_data_round_trips_exactly() {
    for s in spawns() {
        assert_eq!(NetSightBlocker::capture(&s).spawn(), Some(s));
    }
    let bad = NetSightBlocker {
        shape: 7,
        ..NetSightBlocker::capture(&spawns()[0])
    };
    assert_eq!(bad.spawn(), None);
    // A volume that fails `SightVolume::is_valid` comes back as no spawn (GAME-47).
    let infinite = NetSightBlocker {
        core_depth: f32::INFINITY,
        ..NetSightBlocker::capture(&spawns()[0])
    };
    assert_eq!(infinite.spawn(), None);
    let skewed = NetSightBlocker {
        shape: 1,
        rot_w: 2.0,
        ..NetSightBlocker::capture(&spawns()[0])
    };
    assert_eq!(skewed.spawn(), None);
}

/// VFX-25: the engine's networked smoke path goes through the cap, so the server refuses smoke
/// 65 and 66, replicates none of it, and the client holds exactly the 64 it accepted.
#[test]
fn networked_smoke_past_the_cap_is_refused_on_the_server() {
    let mut scene = Scene::with(
        1,
        CLEAN,
        false,
        Setup {
            server: crowded_server,
            ..Setup::pawn()
        },
    );
    scene.connect_and_own();
    scene.frames(30);
    let max = MAX_LIVE_SIGHT_BLOCKERS;
    let mut server = scene.server_world.lock().unwrap();
    assert_eq!(blockers(&mut server).len(), max);
    assert_eq!(
        server.resource::<SightBlockerStats>().unwrap().refused_full,
        2
    );
    drop(server);
    let mut client = scene.clients[0].world.lock().unwrap();
    assert_eq!(
        blockers(&mut client).len(),
        max,
        "the client follows the 64"
    );
    assert!(client
        .resource::<SightBlockerStats>()
        .is_none_or(|s| s.followed_past_cap == 0));
}
