//! The door fixture with real physics: a wall with a doorway, a door in it, a listener on one
//! side and an emitter on the other. Shut, every ray crosses the door; open, the sound comes
//! through the doorway.

use std::sync::Arc;

use euc_audio::{
    AttenuationCurve, AttenuationShape, AudioConfig, AudioEngine, ContainerNode, SoundBank,
    SoundEvent, SoundEventId, SpatialMode, BANK_VERSION,
};
use euc_audio_world::{
    AudioEmitter, AudioListener, AudioWorld, SurfaceTransmission, TransmissionTable,
};
use euc_ecs::{Entity, World, WorldDesc};
use euc_kernel::JobSystem;
use euc_math::{DVec3, Vec3, WorldPos};
use euc_physics::{
    Collider, MaterialTable, PhysicsMaterial, PhysicsMaterialId, PhysicsPlugin, PhysicsWorldDesc,
    ShapeRef, SurfaceType, WorldTransform,
};

const WOOD: SurfaceType = SurfaceType(3);

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn block(world: &mut World, centre: WorldPos, half: Vec3, material: PhysicsMaterialId) -> Entity {
    let e = world.spawn();
    world.insert(e, WorldTransform::at(centre)).unwrap();
    let mut collider = Collider::new(ShapeRef::cuboid(half));
    collider.material = material;
    world.insert(e, collider).unwrap();
    e
}

struct Fixture {
    world: World,
    audio: AudioEngine,
    sync: AudioWorld,
    door: Entity,
    shot: Entity,
}

/// The wall is the plane z = -3, 0.2 m thick, with a doorway 1.2 m wide and 2.2 m tall
/// centred on x = 0. The listener stands 3 m in front of it at head height, the emitter 1 m
/// behind it.
fn fixture(jobs: Option<Arc<JobSystem>>) -> Fixture {
    let mut materials = MaterialTable::new();
    let wood = materials
        .add(PhysicsMaterial {
            name: "wood".into(),
            surface: WOOD,
            ..PhysicsMaterial::default()
        })
        .unwrap();
    let mut world = World::new(WorldDesc::default());
    PhysicsPlugin::new(PhysicsWorldDesc {
        materials,
        ..PhysicsWorldDesc::default()
    })
    .install(&mut world)
    .unwrap();
    let wall = PhysicsMaterialId::DEFAULT;
    // Either side of the doorway, and the lintel over it.
    block(
        &mut world,
        wp(-5.6, 1.5, -3.0),
        Vec3::new(5.0, 1.5, 0.1),
        wall,
    );
    block(
        &mut world,
        wp(5.6, 1.5, -3.0),
        Vec3::new(5.0, 1.5, 0.1),
        wall,
    );
    block(
        &mut world,
        wp(0.0, 2.6, -3.0),
        Vec3::new(0.6, 0.4, 0.1),
        wall,
    );
    let door = block(
        &mut world,
        wp(0.0, 1.1, -3.0),
        Vec3::new(0.6, 1.1, 0.05),
        wood,
    );

    let me = world.spawn();
    world.insert(me, AudioListener::default()).unwrap();
    world
        .insert(me, WorldTransform::at(wp(0.0, 1.6, 0.0)))
        .unwrap();
    let shot = world.spawn();
    world.insert(shot, AudioEmitter::default()).unwrap();
    world
        .insert(shot, WorldTransform::at(wp(0.0, 1.0, -4.0)))
        .unwrap();

    let mut audio = AudioEngine::new(AudioConfig::default()).unwrap();
    audio.load_media("tone", &[0.5; 96_000], 1, 48_000).unwrap();
    let mut event = SoundEvent::simple("src", "tone", "sfx");
    event.root = ContainerNode::Sample {
        media: "tone".into(),
        volume_db: 0.0,
        pitch_semitones: 0.0,
        looping: true,
    };
    event.spatial = SpatialMode::ThreeD { spread_deg: 0.0 };
    event.attenuation = AttenuationCurve {
        min_m: 1.0,
        max_m: 100.0,
        shape: AttenuationShape::Inverse { rolloff: 1.0 },
        air_absorption: false,
    };
    audio
        .load_bank(&SoundBank {
            version: BANK_VERSION,
            name: "door".into(),
            events: vec![event],
        })
        .unwrap();

    let mut table = TransmissionTable::default();
    table.set(
        WOOD,
        SurfaceTransmission {
            transmission: 0.5,
            lowpass_hz: 3_000.0,
        },
    );
    let mut sync = AudioWorld::new(jobs);
    sync.table = Arc::new(table);
    Fixture {
        world,
        audio,
        sync,
        door,
        shot,
    }
}

impl Fixture {
    /// One game frame: physics steps, the adapter syncs, the engine mixes a frame of sound.
    fn frame(&mut self) {
        self.world.run_schedule();
        self.sync.update(&self.world, &mut self.audio, 1.0 / 60.0);
        self.audio.mix(800);
    }

    fn settle(&mut self) {
        for _ in 0..30 {
            self.frame();
        }
    }
}

#[test]
fn door_fixture_shut_then_open() {
    let mut f = fixture(None);
    f.audio
        .post(SoundEventId::from_name("src"), Some(f.shot), &[]);
    f.settle();
    let shut = f.audio.occlusion(f.shot).unwrap();
    // Every ray crosses the wooden door and nothing else.
    assert!((shut.transmission - 0.5).abs() < 0.02, "{shut:?}");
    assert!((shut.lowpass_hz - 3_000.0).abs() < 50.0, "{shut:?}");
    assert_eq!(shut.hits, 1);

    f.world.despawn(f.door).unwrap();
    f.settle();
    let open = f.audio.occlusion(f.shot).unwrap();
    assert!(open.transmission > 0.98, "{open:?}");
    assert_eq!(open.hits, 0);
    assert!(f.audio.stats().occlusion_rays > 0);

    // Move the emitter behind the solid wall beside the doorway.
    f.world.get_mut::<WorldTransform>(f.shot).unwrap().position = wp(4.0, 1.0, -4.0);
    f.settle();
    let wall = f.audio.occlusion(f.shot).unwrap();
    assert!((wall.transmission - 0.25).abs() < 0.02, "{wall:?}");
    assert!(wall.lowpass_hz < 1_600.0, "{wall:?}");
}

#[test]
fn door_fixture_on_jobs_matches() {
    let run = |jobs: Option<Arc<JobSystem>>| {
        let mut f = fixture(jobs);
        f.audio
            .post(SoundEventId::from_name("src"), Some(f.shot), &[]);
        f.settle();
        f.audio.occlusion(f.shot).unwrap()
    };
    assert_eq!(run(None), run(Some(Arc::new(JobSystem::new(2)))));
}
