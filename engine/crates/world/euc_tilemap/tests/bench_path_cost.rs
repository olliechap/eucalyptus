//! `bench_path_cost_500_blockers`: `path_cost` on every cell of a 128 x 128 map with 500
//! blockers, as a path search calls it once per cell (TILE-07). The tilemap spec's budget is a
//! 2 ms target and a 10 ms hard limit for the 16,384 calls; the perf gate judges the samples this
//! records. Run it by hand optimised:
//! `cargo test --release -p euc_tilemap --test bench_path_cost -- --ignored --nocapture`.

use euc_math::{Rng, StreamId, Vec2};
use euc_tilemap::{Blocker, CellClass, CellClasses, CellGrid, CollisionWorld};

const SIDE: u32 = 128;

fn world() -> CollisionWorld {
    let mut classes = CellClasses::new();
    classes.set(0, CellClass::OPEN);
    let mut world = CollisionWorld::single(classes, 1.0, CellGrid::filled(SIDE, SIDE, 0), 1);
    let mut rng = Rng::stream(1, StreamId::from_name("bench_path_cost"));
    for _ in 0..500 {
        world.add_blocker(Blocker {
            center: Vec2::new(rng.f32() * SIDE as f32, rng.f32() * SIDE as f32),
            half_extents: Vec2::new(0.25 + rng.f32() * 1.5, 0.25 + rng.f32() * 1.5),
            angle: rng.f32() * std::f32::consts::TAU,
            blocks_rays: true,
        });
    }
    world
}

fn every_cell(world: &CollisionWorld) -> u32 {
    let mut open = 0;
    for row in 0..SIDE as i32 {
        for col in 0..SIDE as i32 {
            open += u32::from(world.path_cost((col, row)).is_some());
        }
    }
    open
}

#[test]
fn the_bench_map_has_covered_and_open_cells() {
    let open = every_cell(&world());
    assert!(open > 12_000 && open < SIDE * SIDE, "{open}");
}

#[test]
#[ignore = "a benchmark: run it with --release -- --ignored"]
fn bench_path_cost_500_blockers() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    let world = world();
    euc_verify_harness::bench::measure("euc_tilemap::bench_path_cost_500_blockers", || {
        every_cell(&world)
    });
}
