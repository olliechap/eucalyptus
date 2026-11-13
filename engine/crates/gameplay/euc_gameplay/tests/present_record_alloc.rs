//! GAME-29: in steady state the presentation record at a tick's start allocates nothing. Its
//! own test binary without libtest's harness, so nothing else allocates on another thread
//! while the counting allocator counts.

use euc_ecs::{Entity, World, WorldDesc};
use euc_gameplay::camera::CameraRig;
use euc_gameplay::{AimRig, AimStance, PresentationRecorder, PreviousAimPose};
use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const RIGS: usize = 64;

fn main() {
    let mut world = World::new(WorldDesc::default());
    let pawns: Vec<Entity> = (0..RIGS)
        .map(|_| {
            let pawn = world.spawn();
            world.insert(pawn, AimRig::default()).unwrap();
            world.insert(pawn, AimStance::default()).unwrap();
            let rig = world.spawn();
            world
                .insert(
                    rig,
                    CameraRig {
                        target: Some(pawn),
                        ..CameraRig::default()
                    },
                )
                .unwrap();
            pawn
        })
        .collect();
    let mut recorder = PresentationRecorder::new();
    // Two ticks: the query exists and every followed pawn has its record.
    recorder.record(&mut world);
    recorder.record(&mut world);
    assert!(pawns
        .iter()
        .all(|&p| world.get::<PreviousAimPose>(p).is_some()));

    let before = GLOBAL.report().allocations;
    for tick in 0..120 {
        // A pawn whose aim moved is recorded again: a write, not an allocation.
        let stance = world.get_mut::<AimStance>(pawns[tick % RIGS]).unwrap();
        stance.aim_blend = if stance.aim_blend == 0.0 { 1.0 } else { 0.0 };
        recorder.record(&mut world);
    }
    let allocated = GLOBAL.report().allocations - before;
    assert_eq!(allocated, 0, "a steady presentation record allocated");
    println!("GAME-29: 120 presentation records over {RIGS} rigs allocated nothing");
}
