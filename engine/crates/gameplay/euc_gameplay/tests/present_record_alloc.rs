//! GAME-29: in steady state the presentation record at a tick's start allocates nothing.
//! GAME-52: nor do 600 presented frames, with the tick's present watch, the look rig's lookup
//! and shake settings published while they run. Its own test binary without libtest's harness,
//! so nothing else allocates on another thread while the counting allocator counts.

use euc_ecs::{Entity, World, WorldDesc};
use euc_gameplay::camera::{CameraRig, CameraView, ShakeSettings};
use euc_gameplay::harness::{TraversalHarness, FACE_PLUS_X};
use euc_gameplay::{
    AimRig, AimStance, CameraPresentation, ControllerKind, FramePresenter, MoveIntent,
    MovementParams, PlayerController, PresentWatch, PresentationRecorder, PreviousAimPose,
    ShakeSettingsFeed,
};
use euc_input::{LookLatch, PlayerSlot, ViewAngles};
use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const RIGS: usize = 64;

fn main() {
    record_allocates_nothing();
    frames_allocate_nothing();
}

fn record_allocates_nothing() {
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

const FRAMES: usize = 600;

fn frames_allocate_nothing() {
    let (mut h, _) =
        TraversalHarness::on_course(0, MovementParams::default(), |c| c.vault).unwrap();
    let controller = h.controller;
    h.world.insert(controller, CameraRig::default()).unwrap();
    let mut player = h.world.get::<PlayerController>(controller).unwrap().clone();
    player.kind = ControllerKind::LocalHuman;
    h.world.insert(controller, player).unwrap();
    for _ in 0..4 {
        h.step(MoveIntent::idle_at(FACE_PLUS_X));
    }
    let world = &mut h.world;
    let start = *world.get::<CameraView>(controller).unwrap();
    world.insert_resource(CameraPresentation::Frame);
    let mut look = LookLatch::new(PlayerSlot(0), 0.001);
    look.set_view(ViewAngles {
        yaw: FACE_PLUS_X,
        pitch: 0.0,
    });
    look.add_turn(0.25, 0.0);
    look.latch(&[], 0);
    let latched = look.latched();
    let feed = ShakeSettingsFeed::new();
    feed.publish(ShakeSettings::default());
    let mut presenter = FramePresenter::new();
    // Two frames: the queries exist and every resource the driver writes is in the world.
    for _ in 0..2 {
        PresentWatch::count_tick(world, 60);
        presenter.apply_shake_settings(world, &feed);
        presenter.present(world, 1.0 / 240.0, Some((PlayerSlot(0), latched)));
    }

    let before = GLOBAL.report().allocations;
    for frame in 0..FRAMES {
        // Four frames a tick, as at 240 Hz over 60: the tick counts, the frame clears it.
        if frame % 4 == 0 {
            PresentWatch::count_tick(world, 60);
        }
        // A settings change mid-run is written in place.
        if frame % 100 == 50 {
            feed.publish(ShakeSettings {
                scale: (frame / 100) as f32 * 0.25,
                reduced_motion: false,
            });
        }
        presenter.apply_shake_settings(world, &feed);
        presenter.present(world, 1.0 / 240.0, Some((PlayerSlot(0), latched)));
    }
    let allocated = GLOBAL.report().allocations - before;
    assert_eq!(allocated, 0, "a presented frame allocated");
    // The frames did present: the view turned to the latched look, and the watch was cleared.
    assert_ne!(*world.get::<CameraView>(controller).unwrap(), start);
    assert_eq!(
        world.resource::<PresentWatch>().map(|w| w.warned),
        Some(false)
    );
    assert_eq!(
        world.resource::<ShakeSettings>().map(|s| s.scale),
        Some(1.25)
    );
    println!("GAME-52: {FRAMES} presented frames allocated nothing");
}
