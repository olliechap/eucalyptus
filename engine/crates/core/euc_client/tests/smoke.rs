//! GAME-44: a client draws networked smoke exactly where the server's sight stops.

use euc_ecs::{Entity, ScheduleLabel, World, WorldDesc};
use euc_gameplay::{
    sight_tick, smoke_volume, spawn_sight_blocker, SightBlocker, SmokeShape, SmokeSpawn,
};
use euc_gameplay_net::harness::{Scene, Setup, CLEAN};
use euc_gameplay_net::make_networked_smoke;
use euc_math::{DVec3, WorldPos};
use euc_physics::{PhysicsPlugin, PhysicsWorldDesc, WorldTransform};
use euc_replication::ReplicationRegistry;
use euc_vfx::{
    Emitter, Occluder, VfxGraph, VfxImportance, VfxSeed, VfxSettings, VfxSystemId, VfxWorld,
};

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
    make_networked_smoke(world, e, spawn(), reg.class("prop").unwrap()).unwrap();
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
        *w.get::<SightBlocker>(the_smoke(&w)).unwrap().spawn()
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
    let end = server_spawn.end_tick();
    for _ in 0..200 {
        // One frame at a time near the end, so the frame the volume ends is checked.
        let near =
            (end - 15..end + 5).contains(&sight_tick(&scene.clients[0].world.lock().unwrap()));
        scene.frames(if near { 1 } else { 10 });
        let mut w = scene.clients[0].world.lock().unwrap();
        let tick = sight_tick(&w);
        euc_client::draw_smoke(&mut w, tick);
        // Once the volume ends the emitter is removed at the first drawn tick from its end,
        // freeing its occluding slot (VFX-25), and not before.
        let present = w.get::<Emitter>(the_smoke(&w)).is_some();
        assert_eq!(present, tick < end, "tick {tick}");
        let Some(emitter) = w.get::<Emitter>(the_smoke(&w)) else {
            ended += 1;
            if ended > 3 {
                break;
            }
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

const SMOKE: &str = r#"(
    version: 2,
    name: "smoke",
    category: Ambient,
    bounds_m: 3.0,
    emitters: [
        (name: "puffs", max_particles: 64, nodes: [
            (module: "SpawnRate", stage: Spawn, inputs: {"per_second": Value(Float(30.0))}),
            (module: "Lifetime", stage: Init, inputs: {"min_s": Value(Float(1.0)), "max_s": Value(Float(1.0))}),
        ]),
    ],
)"#;

/// Smoke `k` of a row 3 m apart, from `start` for `ticks` ticks.
fn row(k: u32, start: u64, ticks: u32) -> SmokeSpawn {
    SmokeSpawn {
        centre: WorldPos(DVec3::new(3.0 * f64::from(k), 1.0, 20.0)),
        start_tick: start,
        grow_ticks: 1,
        hold_ticks: ticks - 2,
        fade_ticks: 1,
        ..spawn()
    }
}

/// Spawns `spawn` on a fresh entity with an `Occluding` emitter at its first volume.
fn smoke_with_emitter(w: &mut World, system: VfxSystemId, spawn: SmokeSpawn) -> Entity {
    let e = w.spawn();
    w.insert(e, WorldTransform::at(spawn.centre)).unwrap();
    spawn_sight_blocker(w, e, spawn).unwrap();
    w.insert(
        e,
        Emitter {
            importance: VfxImportance::Occluding,
            occluder: Some(Occluder {
                volume: smoke_volume(&spawn, spawn.start_tick).unwrap(),
                colour: [0.5; 3],
            }),
            ..Emitter::new(system, VfxSeed(e.to_bits()))
        },
    )
    .unwrap();
    e
}

/// VFX-25 review S2: with 64 smokes running, one ends on tick 4 as a 65th starts. One
/// `draw_smoke` then one `sync_ecs` ends the first's effect and admits the 65th in that frame,
/// with no refusal; without the `draw_smoke`, VFX refuses the 65th.
#[test]
fn an_ended_volume_frees_its_occluding_slot_in_the_same_frame() {
    let max = euc_math::MAX_LIVE_SIGHT_BLOCKERS as u32;
    for drawn in [true, false] {
        let mut w = World::new(WorldDesc::default());
        PhysicsPlugin::new(PhysicsWorldDesc {
            deterministic: true,
            ..PhysicsWorldDesc::default()
        })
        .install(&mut w)
        .unwrap();
        let mut vfx = VfxWorld::new(VfxSettings::default());
        let system = vfx.load_graph(&VfxGraph::from_ron(SMOKE).unwrap()).unwrap();
        let first = smoke_with_emitter(&mut w, system, row(0, 0, 4));
        for k in 1..max {
            smoke_with_emitter(&mut w, system, row(k, 0, 100));
        }
        w.run_label(ScheduleLabel::Frame);
        assert_eq!(vfx.sync_ecs(&w).spawned, max);
        assert_eq!(vfx.occluders().len(), max as usize);
        while sight_tick(&w) < 4 {
            w.run_fixed_ticks(1);
        }
        assert_eq!(sight_tick(&w), 4);
        let late = smoke_with_emitter(&mut w, system, row(max, 4, 100));
        let errors = vfx.stats().occluder_errors;
        if drawn {
            euc_client::draw_smoke(&mut w, 4);
            assert!(w.get::<Emitter>(first).is_none());
        }
        w.run_label(ScheduleLabel::Frame);
        vfx.sync_ecs(&w);
        if drawn {
            assert!(vfx.emitter_instance(late).is_some(), "the 65th runs");
            assert!(
                vfx.emitter_instance(first).is_none(),
                "the ended one stopped"
            );
            assert_eq!(vfx.occluders().len(), max as usize);
            assert_eq!(vfx.stats().occluder_errors, errors, "nothing refused");
        } else {
            assert!(vfx.emitter_instance(late).is_none(), "control: refused");
            assert_eq!(vfx.stats().occluder_errors, errors + 1);
        }
    }
}
