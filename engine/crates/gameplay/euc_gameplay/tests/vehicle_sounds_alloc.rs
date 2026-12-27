//! AUD-07: with 400 vehicles in reach that move about, so that others are the nearest from frame
//! to frame, `VehicleSounds` allocates nothing once warm. Its own test binary without libtest's
//! harness, so nothing else allocates on another thread while the counting allocator counts.
//!
//! With `--bench` it prints what an update costs over a sink that does nothing; the package's
//! bound is 0.1 ms in a release build.

use euc_asset_db::AssetId;
use euc_audio_types::{EventInstance, ParamId, SoundEventId, SoundSink, SwitchId};
use euc_ecs::{Entity, World, WorldDesc};
use euc_gameplay::{VehicleSoundSet, VehicleSoundSets, VehicleSounds};
use euc_math::{DVec3, WorldPos};
use euc_memory::CountingAllocator;
use euc_physics::WorldTransform;
use euc_vehicles::{Fidelity, Vehicle, VehicleTelemetry};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const VEHICLES: usize = 400;

#[derive(Default)]
struct Null {
    posts: u64,
}

impl SoundSink for Null {
    fn post(&mut self, _: SoundEventId, _: Entity, _: &[(ParamId, f32)]) -> EventInstance {
        self.posts += 1;
        EventInstance(self.posts)
    }

    fn post_faded(
        &mut self,
        event: SoundEventId,
        on: Entity,
        params: &[(ParamId, f32)],
        _: u16,
    ) -> EventInstance {
        self.post(event, on, params)
    }

    fn set_param(&mut self, _: EventInstance, _: ParamId, _: f32, _: u16) {}

    fn set_switch(&mut self, _: Entity, _: SwitchId, _: SwitchId) {}

    fn stop(&mut self, _: EventInstance, _: u16) {}

    fn is_playing(&self, _: EventInstance) -> bool {
        true
    }
}

fn main() {
    let mut world = World::new(WorldDesc::default());
    let set = VehicleSoundSet::from_ron(
        r#"(version: 1, engine: Some("engine"), roll: Some("roll"), gear: Some("gear"))"#,
    )
    .unwrap();
    let model = AssetId(1);
    let mut sets = VehicleSoundSets::default();
    sets.insert(model, &set).unwrap();
    world.insert_resource(sets);
    let cars: Vec<Entity> = (0..VEHICLES)
        .map(|_| {
            let e = world.spawn();
            let fidelity = Fidelity::Full;
            world.insert(e, Vehicle { model, fidelity }).unwrap();
            world.insert(e, VehicleTelemetry::default()).unwrap();
            world.insert(e, WorldTransform::default()).unwrap();
            e
        })
        .collect();
    let drive = |world: &mut World, frame: usize| {
        for (i, e) in cars.iter().enumerate() {
            // Round and round, each passing the listener in its turn.
            let along = ((i * 7 + frame) % VEHICLES) as f64;
            let at = WorldPos(DVec3::new(along * 0.3, 0.0, 0.0));
            world.get_mut::<WorldTransform>(*e).unwrap().position = at;
            let is = world.get_mut::<VehicleTelemetry>(*e).unwrap();
            is.speed_mps = 10.0;
            is.engine_rpm = 1000.0 + ((i * 40 + frame * 7) % 5000) as f32;
            is.gear = 1 + (frame / 50 % 4) as i8;
        }
    };
    let (mut sounds, mut sink) = (VehicleSounds::default(), Null::default());
    let ear = Some(WorldPos(DVec3::new(0.0, 0.0, 0.0)));
    // Twice round: each has been heard and has its emitter.
    for frame in 0..2 * VEHICLES {
        drive(&mut world, frame);
        sounds.update(&mut world, ear, 1.0 / 60.0, &mut sink);
    }
    let (mut allocations, posts) = (0, sink.posts);
    for frame in 0..VEHICLES {
        drive(&mut world, frame);
        let before = GLOBAL.report().allocations;
        sounds.update(&mut world, ear, 1.0 / 60.0, &mut sink);
        allocations += GLOBAL.report().allocations - before;
    }
    assert!(sink.posts > posts + 400, "others were never the nearest");
    assert_eq!(sounds.heard(), 24);
    assert_eq!(allocations, 0, "VehicleSounds allocated once warm");

    if std::env::args().any(|arg| arg == "--bench") {
        let _alone = euc_verify_harness::bench::exclusive();
        let mut rpm = 1000.0;
        let near = |e: &Entity| world.get::<WorldTransform>(*e).unwrap().position.0.x < 8.0;
        let heard: Vec<Entity> = cars.iter().copied().filter(near).collect();
        euc_verify_harness::bench::measure("euc_gameplay::vehicle_sounds_400", || {
            // Every parameter of those that are heard is sent.
            rpm += 1.0;
            for e in &heard {
                world.get_mut::<VehicleTelemetry>(*e).unwrap().engine_rpm = rpm;
            }
            sounds.update(&mut world, ear, 1.0 / 60.0, &mut sink);
        });
    }
    println!("vehicle_sounds_alloc: ok");
}
