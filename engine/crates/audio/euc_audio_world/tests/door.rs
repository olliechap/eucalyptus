//! The door fixture with real physics: a wall with a doorway, a door in it, a listener on one
//! side and an emitter on the other. Shut, every ray crosses the door; open, the sound comes
//! through the doorway.

use std::sync::Arc;

use euc_audio::{
    AttenuationCurve, AttenuationShape, AudioConfig, AudioEngine, ContainerNode, SoundBank,
    SoundEvent, SoundEventId, SpatialMode, BANK_VERSION,
};
use euc_audio_world::{
    AudioEmitter, AudioListener, AudioWorld, SurfaceTransmission, TransmissionTable, RAYS_PER_JOB,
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
    me: Entity,
    shot: Entity,
}

/// A body for a person: a capsule 1.7 m tall around `at`.
fn body(world: &mut World, e: Entity) {
    world
        .insert(e, Collider::new(ShapeRef::capsule(0.6, 0.25)))
        .unwrap();
}

/// The wall is the plane z = -3, 0.2 m thick, with a doorway 1.2 m wide and 2.2 m tall
/// centred on x = 0. The listener stands 3 m in front of it at head height, the emitter 1 m
/// behind it. Both have bodies, which their own rays must not count.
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
    body(&mut world, me);
    let shot = world.spawn();
    world.insert(shot, AudioEmitter::default()).unwrap();
    world
        .insert(shot, WorldTransform::at(wp(0.0, 1.0, -4.0)))
        .unwrap();
    body(&mut world, shot);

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
        me,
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

/// Standing 0.3 m from the shut door or a wall, on either side, still hears through it.
#[test]
fn hugging_the_door_or_wall_stays_occluded() {
    let mut f = fixture(None);
    let place = |f: &mut Fixture, me: WorldPos, shot: WorldPos| {
        f.world.get_mut::<WorldTransform>(f.me).unwrap().position = me;
        f.world.get_mut::<WorldTransform>(f.shot).unwrap().position = shot;
    };
    // The door's faces are at z = -2.95 and -3.05, the wall's at -2.9 and -3.1.
    place(&mut f, wp(0.0, 1.6, -2.65), wp(0.0, 1.0, -3.35));
    f.audio
        .post(SoundEventId::from_name("src"), Some(f.shot), &[]);
    f.settle();
    let door = f.audio.occlusion(f.shot).unwrap();
    assert!((door.transmission - 0.5).abs() < 0.02, "{door:?}");
    assert_eq!(door.hits, 1);
    place(&mut f, wp(3.0, 1.6, -2.6), wp(3.0, 1.0, -3.4));
    f.settle();
    let wall = f.audio.occlusion(f.shot).unwrap();
    assert!((wall.transmission - 0.25).abs() < 0.02, "{wall:?}");
    assert_eq!(wall.hits, 1);
}

/// Nine emitters cast 45 rays a batch (within the 64-ray budget), more than [`RAYS_PER_JOB`],
/// so the batch runs on jobs: each emitter's occlusion matches the inline run. The rounds are
/// timed by a timer that never moves, so no round is halved, whatever the machine (AUD-16).
#[test]
fn door_fixture_on_jobs_matches() {
    let run = |jobs: Option<Arc<JobSystem>>| {
        let mut f = fixture(jobs);
        f.audio.set_occlusion_timer(Some(Box::new(|| 0.0)));
        let mut emitters = vec![f.shot];
        for i in 0..8 {
            let e = f.world.spawn();
            f.world.insert(e, AudioEmitter::default()).unwrap();
            let x = -4.0 + f64::from(i);
            f.world
                .insert(e, WorldTransform::at(wp(x, 1.0, -4.5)))
                .unwrap();
            emitters.push(e);
        }
        f.frame();
        for e in &emitters {
            f.audio.post(SoundEventId::from_name("src"), Some(*e), &[]);
        }
        let before = f.audio.stats().occlusion_rays;
        f.settle();
        let cast = f.audio.stats().occlusion_rays - before;
        // All nine emitters, five rays each, every round.
        assert!(cast >= 45 && cast.is_multiple_of(45), "{cast} rays");
        const { assert!(45 > RAYS_PER_JOB) };
        emitters
            .iter()
            .map(|e| f.audio.occlusion(*e).unwrap())
            .collect::<Vec<_>>()
    };
    let inline = run(None);
    assert_eq!(inline, run(Some(Arc::new(JobSystem::new(2)))));
    // Behind the door and behind the wall both occlude, by different amounts.
    let door = inline
        .iter()
        .filter(|o| (o.transmission - 0.5).abs() < 0.02)
        .count();
    let wall = inline
        .iter()
        .filter(|o| (o.transmission - 0.25).abs() < 0.02)
        .count();
    assert!(door >= 1 && wall >= 1, "{inline:?}");
}
