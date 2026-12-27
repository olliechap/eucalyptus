//! GAME-77: a frame of the viewer allocates nothing, playing, paused or flying. Its own test binary
//! without libtest's harness, so nothing else allocates while it counts.

mod scene;

use euc_gameplay::camera::{FreeCameraParams, FreeCameraRange};
use euc_memory::CountingAllocator;
use scene::cars::at;
use scene::common::DT;
use scene::*;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn main() {
    let mut watch = Watching::new();
    // On foot. Physics' sweeps beside a vehicle's hull allocate, whoever makes them.
    watch.viewer.seek(watch.viewer.first_tick() + PUT + 5);
    watch.frames(10);
    let count = |watch: &mut Watching, what: &str| {
        let mut used = 0;
        for _ in 0..60 {
            let due = watch.clock.advance(DT);
            let ran = watch.viewer.ticks(due);
            watch.play.app.step_ticks(ran);
            let mut w = watch.play.world.lock().unwrap();
            euc_physics::publish_tick_alpha(&mut w, watch.clock.alpha(), ran, due);
            let before = GLOBAL.report().allocations;
            let (presenter, input) = (&mut watch.presenter, &watch.input);
            watch.viewer.update(&mut w, presenter, input, DT as f32);
            used += GLOBAL.report().allocations - before;
        }
        println!("{what}: {used} allocations in 60 frames");
        assert_eq!(used, 0, "{what}");
    };
    count(&mut watch, "playing");
    watch.viewer.pause();
    watch.frames(2);
    count(&mut watch, "paused");
    let range = FreeCameraRange::Sphere {
        centre: at(30.0, 0.0, 0.0),
        radius_m: 200.0,
    };
    let mut w = watch.play.world.lock().unwrap();
    let flies = watch.viewer.fly(&mut w, range, FreeCameraParams::default());
    drop(w);
    flies.unwrap();
    watch.input.up = 1.0;
    watch.frames(2);
    count(&mut watch, "flying");
}
