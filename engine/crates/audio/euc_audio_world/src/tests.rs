//! Against a fake physics world: walls across X with an optional doorway.

use euc_audio::{
    AttenuationCurve, AttenuationShape, AudioConfig, ContainerNode, SoundBank, SoundEvent,
    SoundEventId, SpatialMode, BANK_VERSION,
};
use euc_ecs::WorldDesc;
use euc_math::{DVec3, Quat};

use super::*;

/// A wall in the plane `x`, with a doorway (`z` in `door.0..door.1`) where no surface is.
struct Wall {
    x: f64,
    surface: SurfaceType,
    door: Option<(f64, f64)>,
}

struct FakeWalls(Vec<Wall>);

impl SurfaceHits for FakeWalls {
    fn surfaces(&self, ray: &AcousticRay, out: &mut Vec<SurfaceType>) {
        out.clear();
        let (a, b) = (ray.from.0, ray.to.0);
        let mut crossed: Vec<(f64, SurfaceType)> = self
            .0
            .iter()
            .filter_map(|w| {
                let t = (w.x - a.x) / (b.x - a.x);
                if !(0.0..=1.0).contains(&t) {
                    return None;
                }
                let z = a.z + (b.z - a.z) * t;
                match w.door {
                    Some((lo, hi)) if (lo..hi).contains(&z) => None,
                    _ => Some((t, w.surface)),
                }
            })
            .collect();
        crossed.sort_by(|p, q| p.0.total_cmp(&q.0));
        out.extend(crossed.into_iter().map(|(_, s)| s));
    }
}

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

const BRICK: SurfaceType = SurfaceType(1);
const GLASS: SurfaceType = SurfaceType(2);

fn table() -> TransmissionTable {
    let mut table = TransmissionTable::default();
    table.set(
        GLASS,
        SurfaceTransmission {
            transmission: 0.6,
            lowpass_hz: 6_000.0,
        },
    );
    table
}

fn tone_engine() -> AudioEngine {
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
            name: "test".into(),
            events: vec![event],
        })
        .unwrap();
    audio
}

#[test]
fn surfaces_multiply_and_the_lowest_lowpass_wins() {
    let table = table();
    assert_eq!(table.combine(&[]), OcclusionResult::CLEAR);
    let both = table.combine(&[BRICK, GLASS]);
    assert!((both.transmission - 0.25 * 0.6).abs() < 1e-6, "{both:?}");
    assert_eq!(both.lowpass_hz, 1_500.0);
    assert_eq!(both.hits, 2);
    assert_eq!(table.get(SurfaceType(99)), table.default);
}

#[test]
fn rays_through_a_fake_world() {
    let walls = FakeWalls(vec![
        Wall {
            x: 2.0,
            surface: BRICK,
            door: Some((-1.0, 1.0)),
        },
        Wall {
            x: 4.0,
            surface: GLASS,
            door: None,
        },
    ]);
    let mut acoustics = PhysicsAcoustics::new(walls, Arc::new(table()), None);
    let rays = [
        // Through the doorway, then the glass.
        AcousticRay {
            from: wp(0.0, 0.0, 0.0),
            to: wp(5.0, 0.0, 0.0),
            emitter: None,
        },
        // Through the brick beside the doorway, then the glass.
        AcousticRay {
            from: wp(0.0, 0.0, 3.0),
            to: wp(5.0, 0.0, 3.0),
            emitter: None,
        },
        // Short of every wall.
        AcousticRay {
            from: wp(0.0, 0.0, 0.0),
            to: wp(1.0, 0.0, 0.0),
            emitter: None,
        },
    ];
    let mut out = [OcclusionResult::CLEAR; 3];
    acoustics.occlusion_batch(&rays, &mut out);
    assert!((out[0].transmission - 0.6).abs() < 1e-6, "{:?}", out[0]);
    assert_eq!(out[0].hits, 1);
    assert!((out[1].transmission - 0.15).abs() < 1e-6, "{:?}", out[1]);
    assert_eq!(out[1].lowpass_hz, 1_500.0);
    assert_eq!(out[2], OcclusionResult::CLEAR);
}

#[test]
fn batches_on_jobs_match_inline() {
    let walls = || {
        FakeWalls(vec![Wall {
            x: 2.0,
            surface: BRICK,
            door: Some((-0.2, 0.2)),
        }])
    };
    let rays: Vec<AcousticRay> = (0..200)
        .map(|i| AcousticRay {
            from: wp(0.0, 0.0, 0.0),
            to: wp(5.0, 0.0, f64::from(i) * 0.01 - 1.0),
            emitter: None,
        })
        .collect();
    let mut inline = vec![OcclusionResult::CLEAR; rays.len()];
    PhysicsAcoustics::new(walls(), Arc::new(table()), None).occlusion_batch(&rays, &mut inline);
    let mut pooled = vec![OcclusionResult::CLEAR; rays.len()];
    let jobs = Arc::new(JobSystem::new(3));
    PhysicsAcoustics::new(walls(), Arc::new(table()), Some(jobs))
        .occlusion_batch(&rays, &mut pooled);
    assert_eq!(inline, pooled);
    assert!(inline.iter().any(|r| r.hits == 0) && inline.iter().any(|r| r.hits == 1));
}

#[test]
fn listener_and_emitters_follow_their_entities() {
    let mut world = World::new(WorldDesc::default());
    let mut audio = tone_engine();
    let mut sync = AudioWorld::new(None);

    let low = world.spawn();
    world.insert(low, AudioListener::default()).unwrap();
    world
        .insert(low, WorldTransform::at(wp(9.0, 0.0, 0.0)))
        .unwrap();
    let player = world.spawn();
    world
        .insert(
            player,
            AudioListener {
                priority: 5,
                split_screen_slot: 0,
            },
        )
        .unwrap();
    let turned = WorldTransform {
        position: wp(1.0, 2.0, 3.0),
        rotation: Quat::from_axis_angle(Vec3::UP, std::f32::consts::FRAC_PI_2),
    };
    world.insert(player, turned).unwrap();
    let radio = world.spawn();
    world.insert(radio, AudioEmitter { size_m: 2.0 }).unwrap();
    world
        .insert(radio, WorldTransform::at(wp(0.0, 0.0, -4.0)))
        .unwrap();

    sync.update(&world, &mut audio, 0.1);
    assert_eq!(sync.listener(), Some(player));
    let pose = audio.listener();
    assert_eq!(pose.position, turned.position);
    let expect = turned.rotation.rotate(Vec3::FORWARD);
    assert!((pose.forward - expect).length() < 1e-6);
    assert_eq!(pose.velocity, Vec3::ZERO, "no velocity on the first update");
    assert_eq!(audio.emitter(radio).unwrap().size_m, 2.0);

    // Moving 1 m in 0.1 s without a Velocity component: 10 m/s by difference.
    world.get_mut::<WorldTransform>(radio).unwrap().position = wp(1.0, 0.0, -4.0);
    sync.update(&world, &mut audio, 0.1);
    let v = audio.emitter(radio).unwrap().velocity;
    assert!((v - Vec3::new(10.0, 0.0, 0.0)).length() < 1e-4, "{v:?}");
    // A Velocity component wins.
    world
        .insert(
            radio,
            Velocity {
                linear: Vec3::new(0.0, 3.0, 0.0),
                angular: Vec3::ZERO,
            },
        )
        .unwrap();
    sync.update(&world, &mut audio, 0.1);
    assert_eq!(
        audio.emitter(radio).unwrap().velocity,
        Vec3::new(0.0, 3.0, 0.0)
    );

    world.despawn(radio).unwrap();
    world.despawn(player).unwrap();
    sync.update(&world, &mut audio, 0.1);
    assert!(audio.emitter(radio).is_none());
    assert_eq!(sync.listener(), Some(low));
}

/// NETC-15: a smoothed entity is heard where it is drawn, and so is a socket on it; the
/// listener hears from its drawn pose too.
#[test]
fn an_emitter_is_heard_at_its_drawn_pose() {
    use euc_ecs::ChildOf;
    use euc_physics::VisualOffset;
    let mut world = World::new(WorldDesc::default());
    let mut audio = tone_engine();
    let mut sync = AudioWorld::new(None);
    let me = world.spawn();
    world.insert(me, AudioListener::default()).unwrap();
    world
        .insert(me, WorldTransform::at(wp(0.0, 0.0, 0.0)))
        .unwrap();
    let pawn = world.spawn();
    world.insert(pawn, AudioEmitter::default()).unwrap();
    world
        .insert(pawn, WorldTransform::at(wp(0.0, 0.0, -4.0)))
        .unwrap();
    let gun = world.spawn();
    world.insert(gun, AudioEmitter::default()).unwrap();
    world
        .insert(gun, WorldTransform::at(wp(0.5, 1.0, -4.0)))
        .unwrap();
    world.insert(gun, ChildOf(pawn)).unwrap();
    let offset = Vec3::new(0.25, 0.0, 0.5);
    for e in [me, pawn] {
        world
            .insert(
                e,
                VisualOffset {
                    translation: offset,
                    rotation: Quat::IDENTITY,
                },
            )
            .unwrap();
    }
    sync.update(&world, &mut audio, 0.1);
    assert_eq!(audio.listener().position, wp(0.25, 0.0, 0.5));
    assert_eq!(audio.emitter(pawn).unwrap().position, wp(0.25, 0.0, -3.5));
    assert_eq!(audio.emitter(gun).unwrap().position, wp(0.75, 1.0, -3.5));
    // Simulation keeps its pose.
    assert_eq!(
        world.get::<WorldTransform>(pawn).unwrap().position,
        wp(0.0, 0.0, -4.0)
    );

    // The offset easing out is not motion: speed by difference comes from the simulated pose,
    // so a still pawn whose drawn pose moves 0.25 m in 0.1 s has no Doppler.
    world.get_mut::<VisualOffset>(pawn).unwrap().translation = Vec3::ZERO;
    world.get_mut::<VisualOffset>(me).unwrap().translation = Vec3::ZERO;
    sync.update(&world, &mut audio, 0.1);
    assert_eq!(audio.emitter(pawn).unwrap().position, wp(0.0, 0.0, -4.0));
    assert_eq!(audio.emitter(pawn).unwrap().velocity, Vec3::ZERO);
    assert_eq!(audio.listener().velocity, Vec3::ZERO);
    // A simulated move still is.
    world.get_mut::<WorldTransform>(pawn).unwrap().position = wp(1.0, 0.0, -4.0);
    sync.update(&world, &mut audio, 0.1);
    let v = audio.emitter(pawn).unwrap().velocity;
    assert!((v - Vec3::new(10.0, 0.0, 0.0)).length() < 1e-4, "{v:?}");
}

#[test]
fn engine_occlusion_from_the_fake_world() {
    let mut world = World::new(WorldDesc::default());
    let mut audio = tone_engine();
    let mut sync = AudioWorld::new(None);
    let me = world.spawn();
    world.insert(me, AudioListener::default()).unwrap();
    world.insert(me, WorldTransform::default()).unwrap();
    let shot = world.spawn();
    world.insert(shot, AudioEmitter::default()).unwrap();
    world
        .insert(shot, WorldTransform::at(wp(5.0, 0.0, 0.0)))
        .unwrap();
    sync.update(&world, &mut audio, 0.0);
    // A brick wall with no doorway between them.
    audio.set_acoustics(Some(Box::new(PhysicsAcoustics::new(
        FakeWalls(vec![Wall {
            x: 2.5,
            surface: BRICK,
            door: None,
        }]),
        Arc::new(table()),
        None,
    ))));
    audio.post(SoundEventId::from_name("src"), Some(shot), &[]);
    for _ in 0..20 {
        audio.mix(512);
    }
    let occ = audio.occlusion(shot).unwrap();
    assert!((occ.transmission - 0.25).abs() < 0.01, "{occ:?}");
    assert!(occ.lowpass_hz < 1_600.0, "{occ:?}");
}
