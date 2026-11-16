//! The assignment property (module spec, Testing): every object lands in exactly one cell,
//! whose loose bounds contain the object's streaming bounds. 100,000 seeded cases.

use euc_math::{DAabb, DVec3, Rng, StreamId, WorldPos};
use euc_world::{CellId, GridDesc};

fn random_bounds(rng: &mut Rng, grid: &GridDesc, max_extent: f64) -> DAabb {
    // Sizes spread across the levels, from a few centimetres to `max_extent`.
    let extent = |rng: &mut Rng| max_extent * 0.5f64.powf(rng.f64() * 18.0);
    let half = DVec3::new(extent(rng) * 0.5, rng.f64() * 500.0, extent(rng) * 0.5);
    let room = |h: f64| grid.world_half_extent_m - h;
    // One case in eight sits on a cell edge of some level, where rounding matters most.
    let coord = |rng: &mut Rng, h: f64| {
        let free = (rng.f64() * 2.0 - 1.0) * room(h);
        if rng.range_u32(0..8) == 0 {
            let size = grid.cell_size_m(rng.range_u32(0..u32::from(grid.levels)) as u8);
            ((free / size).round() * size).clamp(-room(h), room(h))
        } else {
            free
        }
    };
    let centre = WorldPos(DVec3::new(
        coord(rng, half.x),
        (rng.f64() * 2.0 - 1.0) * 1_000.0,
        coord(rng, half.z),
    ));
    DAabb::from_center_half_extents(centre, half)
}

fn check_grid(grid: &GridDesc, seed: u64, cases: u32) {
    let mut rng = Rng::stream(seed, StreamId(1));
    let top_size = grid.cell_size_m(grid.top_level());
    for case in 0..cases {
        let bounds = random_bounds(&mut rng, grid, top_size);
        let got = grid.assign(bounds);
        assert!(
            got.contained,
            "case {case}: {bounds:?} is not contained by {:?}",
            got.cell
        );
        assert!(grid.contains_cell(got.cell), "case {case}: {:?}", got.cell);
        assert_eq!(got.cell.slab(), 0);
        assert!(
            got.cell.loose_bounds(grid).contains(bounds),
            "case {case}: loose bounds of {:?} miss {bounds:?}",
            got.cell
        );
        // One cell: the answer depends on the bounds alone.
        assert_eq!(grid.assign(bounds), got);
        // The level is the lowest whose cells are large enough, or one above it when the
        // bounds sit on a cell edge and rounding pushes them a hair outside.
        let size = bounds.size();
        let extent = size.x.max(size.z);
        let level = got.cell.level();
        assert!(grid.cell_size_m(level) >= extent, "case {case}");
        if level >= 2 {
            assert!(
                grid.cell_size_m(level - 2) < extent,
                "case {case}: level {level} is too coarse for {extent} m"
            );
        }
        // The cell holds the centre.
        assert_eq!(
            got.cell,
            CellId::from_world(bounds.center(), level, grid),
            "case {case}"
        );
    }
}

#[test]
fn every_object_lands_in_one_cell_whose_loose_bounds_contain_it() {
    check_grid(&GridDesc::default(), 0x57A7_0001, 70_000);
    // A leaf size that is not a power of two, a small world and the largest world.
    check_grid(
        &GridDesc::new(100.0, 6, 9, 50.0).unwrap(),
        0x57A7_0002,
        10_000,
    );
    check_grid(
        &GridDesc::new(64.0, 1, 0, 16.0).unwrap(),
        0x57A7_0003,
        10_000,
    );
    check_grid(
        &GridDesc::new(1.0, 16, 27, 64.0).unwrap(),
        0x57A7_0004,
        10_000,
    );
}

#[test]
fn objects_no_cell_can_hold_are_reported() {
    let grid = GridDesc::default();
    let mut rng = Rng::stream(0x57A7_0005, StreamId(1));
    for _ in 0..10_000 {
        // Wider than a top-level cell's loose bounds, anywhere in the world.
        let half = grid.cell_size_m(grid.top_level()) * (1.01 + rng.f64());
        let centre = WorldPos(DVec3::new(
            (rng.f64() * 2.0 - 1.0) * grid.world_half_extent_m,
            0.0,
            (rng.f64() * 2.0 - 1.0) * grid.world_half_extent_m,
        ));
        let bounds = DAabb::from_center_half_extents(centre, DVec3::new(half, 1.0, half));
        let got = grid.assign(bounds);
        assert!(!got.contained);
        assert_eq!(got.cell.level(), grid.top_level());
        assert!(grid.contains_cell(got.cell));
    }
}
