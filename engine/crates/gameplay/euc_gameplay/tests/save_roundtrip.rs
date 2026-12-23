//! GAME-16's round-trip gate (gameplay spec, Testing: "Round-trip every persistent component"):
//! seeded worlds of persistent entities, with every part a pawn save holds (transform, movement,
//! respawn point), authored and minted guids, tombstones and a participant's blob, are captured,
//! written, read, restored into a fresh world and captured again: the two saves are equal. The
//! cell part of the round trip is in `tests/save_cells.rs` (feature `world`).

use std::sync::{Arc, Mutex};

use euc_ecs::{Entity, EntityGuid, World, WorldDesc};
use euc_gameplay::harness::wp;
use euc_gameplay::*;
use euc_math::{Quat, Rng, StreamId, Vec3};
use euc_physics::WorldTransform;

const WORLDS: u32 = 300;

fn header() -> SaveHeader {
    SaveHeader {
        game_version: "roundtrip".into(),
        timestamp_unix_secs: 1_700_000_000,
        playtime_secs: 1.0,
        kind: SaveKind::Auto,
    }
}

/// A participant whose state is a byte string outside the world.
struct Notes(Arc<Mutex<Vec<u8>>>);

impl SaveParticipant for Notes {
    fn key(&self) -> String {
        "notes".into()
    }
    fn version(&self) -> u32 {
        2
    }
    fn save(&self, _: &World) -> Result<Vec<u8>, SaveError> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn load(&self, _: &mut World, version: u32, data: &[u8]) -> Result<(), SaveError> {
        assert_eq!(version, 2);
        *self.0.lock().unwrap() = data.to_vec();
        Ok(())
    }
}

fn coord(rng: &mut Rng) -> f64 {
    (rng.f64() - 0.5) * 2.0e4
}

fn unit(rng: &mut Rng) -> f32 {
    rng.f32() * 2.0 - 1.0
}

fn random_movement(rng: &mut Rng) -> CharacterMovement {
    let mut m = CharacterMovement::new(&MovementParams::default(), unit(rng) * 3.0);
    m.mode = [
        MovementMode::Walking,
        MovementMode::Sprinting,
        MovementMode::Crouching,
        MovementMode::Falling,
    ][rng.range_u32(0..4) as usize];
    m.velocity = Vec3::new(unit(rng) * 9.0, unit(rng) * 9.0, unit(rng) * 9.0);
    m.grounded = rng.chance(0.5);
    m.mode_time = rng.f32() * 10.0;
    m.stamina = rng.f32() * 100.0;
    m.crouched = rng.chance(0.3);
    m.coyote_left = rng.f32() * 0.1;
    m
}

/// A random world: authored and minted persistent entities, some destroyed, and notes.
fn random_world(rng: &mut Rng, notes: &Arc<Mutex<Vec<u8>>>) -> World {
    let mut world = World::new(WorldDesc::default());
    let count = rng.range_u32(0..24);
    let mut authored: Vec<Entity> = Vec::new();
    for i in 0..count {
        let e = world.spawn();
        let rotation = Quat::from_axis_angle(Vec3::Y, unit(rng) * 3.0);
        world
            .insert(
                e,
                WorldTransform {
                    position: wp(coord(rng), coord(rng) * 0.01, coord(rng)),
                    rotation,
                },
            )
            .unwrap();
        if rng.chance(0.5) {
            world.insert(e, random_movement(rng)).unwrap();
        }
        if rng.chance(0.4) {
            let checkpoint = rng.chance(0.5).then(|| rng.range_u32(0..9));
            world
                .insert(
                    e,
                    RespawnPoint {
                        position: wp(coord(rng), 0.0, coord(rng)),
                        yaw: unit(rng) * 3.0,
                        checkpoint,
                    },
                )
                .unwrap();
        }
        if rng.chance(0.5) {
            // Authored: a level's guid.
            world
                .assign_guid(e, EntityGuid(u64::from(i) + 100))
                .unwrap();
            world.insert(e, Persistent).unwrap();
            authored.push(e);
        } else {
            persist(&mut world, e).unwrap();
        }
    }
    for e in authored {
        if rng.chance(0.2) {
            assert!(destroy(&mut world, e).unwrap());
        }
    }
    let len = rng.range_u32(0..64) as usize;
    *notes.lock().unwrap() = (0..len).map(|_| rng.range_u32(0..256) as u8).collect();
    world
}

#[test]
fn every_saved_part_round_trips_through_a_file_and_a_fresh_world() {
    let mut rng = Rng::stream(0x5A7E_0016, StreamId(16));
    let codec = SaveCodec::default();
    for round in 0..WORLDS {
        let notes = Arc::new(Mutex::new(Vec::new()));
        let world = random_world(&mut rng, &notes);
        let participants: Vec<Arc<dyn SaveParticipant>> = vec![Arc::new(Notes(Arc::clone(&notes)))];
        let saved = capture_save(&world, &participants, header()).unwrap();
        let bytes = codec.encode(&saved).unwrap();
        let read = codec.decode(&bytes).unwrap();
        assert_eq!(read, saved, "round {round}: the file reads back as written");

        let notes_back = Arc::new(Mutex::new(Vec::new()));
        let back_participants: Vec<Arc<dyn SaveParticipant>> =
            vec![Arc::new(Notes(Arc::clone(&notes_back)))];
        let mut fresh = World::new(WorldDesc::default());
        restore_save(&mut fresh, &read, &back_participants).unwrap();
        assert_eq!(*notes_back.lock().unwrap(), *notes.lock().unwrap());
        let again = capture_save(&fresh, &back_participants, header()).unwrap();
        assert_eq!(
            again, saved,
            "round {round}: the restored world saves the same"
        );
        assert_eq!(
            codec.encode(&again).unwrap(),
            bytes,
            "round {round}: same bytes"
        );
    }
}
