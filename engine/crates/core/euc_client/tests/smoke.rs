//! GAME-44: a client draws networked smoke exactly where the server's sight stops.

use euc_ecs::{Entity, World};
use euc_gameplay::{sight_tick, smoke_volume, SightBlocker, SmokeShape, SmokeSpawn};
use euc_gameplay_net::harness::{Scene, Setup, CLEAN};
use euc_gameplay_net::make_networked_smoke;
use euc_math::{DVec3, WorldPos};
use euc_physics::WorldTransform;
use euc_replication::ReplicationRegistry;
use euc_vfx::{Emitter, Occluder, VfxImportance, VfxSeed, VfxSystemId};

fn spawn() -> SmokeSpawn {
    SmokeSpawn {
        centre: WorldPos(DVec3::new(3.123_456_789_012_3, 1.7, -2.9)),
        shape: SmokeShape::Sphere { radius: 4.3 },
        core_depth: 5.7,
        // The client reaches tick 236 by the time it has connected and owns its pawn.
        start_tick: 250,
        grow_ticks: 37,
        hold_ticks: 11,
        fade_ticks: 53,
    }
}

fn server(world: &mut World, reg: &ReplicationRegistry, _: &[Entity]) {
    let e = world.spawn();
    world.insert(e, WorldTransform::at(spawn().centre)).unwrap();
    world.insert(e, SightBlocker { spawn: spawn() }).unwrap();
    make_networked_smoke(world, e, reg.class("prop").unwrap()).unwrap();
}

#[allow(deprecated)]
fn the_smoke(world: &World) -> Entity {
    world.entities_with::<SightBlocker>()[0]
}

fn bits(v: euc_math::SightVolume) -> Vec<u64> {
    let euc_math::SightShape::Sphere { radius } = v.shape else {
        unreachable!()
    };
    vec![
        v.centre.0.x.to_bits(),
        v.centre.0.y.to_bits(),
        v.centre.0.z.to_bits(),
        u64::from(radius.to_bits()),
        u64::from(v.core_depth.to_bits()),
    ]
}

#[test]
fn client_smoke_occluder_matches_the_server_volume_at_the_drawn_tick() {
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
    scene.frames(20);
    let server_spawn = {
        let w = scene.server_world.lock().unwrap();
        w.get::<SightBlocker>(the_smoke(&w)).unwrap().spawn
    };
    let colour = [0.2, 0.3, 0.4];
    {
        let mut w = scene.clients[0].world.lock().unwrap();
        euc_client::install_smoke_occluders(&mut w);
        assert!(w.system_names().any(|n| n == euc_client::SMOKE_OCCLUDERS));
        let smoke = the_smoke(&w);
        let first = smoke_volume(&server_spawn, server_spawn.start_tick).unwrap();
        w.insert(
            smoke,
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
    }
    let (mut drawn, mut ended) = (0, 0);
    for _ in 0..14 {
        scene.frames(10);
        let mut w = scene.clients[0].world.lock().unwrap();
        let tick = sight_tick(&w);
        euc_client::draw_smoke(&mut w, tick);
        let Some(emitter) = w.get::<Emitter>(the_smoke(&w)) else {
            // Once the volume ends the emitter is removed, freeing its occluding slot (VFX-25).
            assert!(
                tick >= server_spawn.end_tick(),
                "tick {tick}: removed early"
            );
            ended += 1;
            continue;
        };
        let o = emitter.occluder.unwrap();
        assert_eq!(o.colour, colour, "the colour is kept");
        match smoke_volume(&server_spawn, tick) {
            Some(v) => {
                assert_eq!(bits(o.volume), bits(v), "tick {tick}");
                drawn += 1;
            }
            None => assert_eq!(
                o.volume.core_depth, 0.0,
                "tick {tick}: not started, it draws nothing"
            ),
        }
    }
    assert!(drawn > 5, "drawn at {drawn} ticks while the smoke lived");
    assert!(ended > 0, "the run reaches the volume's end");
}
