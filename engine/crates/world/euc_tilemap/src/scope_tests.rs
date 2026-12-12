//! TILE-14 and TILE-15: scoped blockers, and streamed regions over a collision world's chunks.

use euc_math::Vec2;

use crate::{
    Blocker, BlockerScope, CellClass, CellClasses, CellGrid, CollisionWorld, ConvexBlocker,
    StreamedRegions,
};

const OPEN: u8 = 0;
const WALL: u8 = 1;

/// 1 m cells in 8x8 chunks; outside the loaded chunks is wall.
fn world() -> CollisionWorld {
    let mut classes = CellClasses::new();
    classes
        .set(OPEN, CellClass::OPEN)
        .set(WALL, CellClass::SOLID);
    CollisionWorld::new(classes, 1.0, (8, 8), WALL)
}

fn open_chunks(world: &mut CollisionWorld, keys: &[(i32, i32)]) {
    for &key in keys {
        world
            .insert_chunk(key, CellGrid::filled(8, 8, OPEN))
            .unwrap();
    }
}

fn post(at: Vec2) -> Blocker {
    Blocker {
        center: at,
        half_extents: Vec2::splat(0.5),
        angle: 0.0,
        blocks_rays: true,
    }
}

/// True when a ray along +x from `origin` is stopped within 3 m.
fn ray_blocked(world: &CollisionWorld, origin: Vec2) -> bool {
    world.raycast(origin, Vec2::new(1.0, 0.0), 3.0).is_some()
}

#[test]
fn chunk_blockers_leave_with_their_chunk() {
    let mut world = world();
    open_chunks(&mut world, &[(0, 0), (1, 0)]);
    // A prop of chunk (0, 0) drawn past its edge into (1, 0), and one of (1, 0) itself.
    let over = world.add_blocker_in(BlockerScope::Chunk((0, 0)), post(Vec2::new(9.0, 4.0)));
    let own = world.add_blocker_in(BlockerScope::Chunk((1, 0)), post(Vec2::new(12.0, 4.0)));
    let global = world.add_blocker(post(Vec2::new(4.0, 2.0)));
    assert_eq!(world.blocker_scope(over), Some(BlockerScope::Chunk((0, 0))));
    assert_eq!(world.blocker_scope(global), None);
    assert!(ray_blocked(&world, Vec2::new(7.0, 4.0)));
    // Dropping chunk (0, 0) takes its prop, even the part past its edge; the rest stay.
    assert!(world.remove_chunk((0, 0)).is_some());
    assert!(!world.has_chunk((0, 0)));
    assert_eq!(world.blocker_scope(over), None);
    assert!(!world.remove_blocker(over), "the id is stale");
    assert!(!ray_blocked(&world, Vec2::new(8.1, 4.0)));
    assert!(ray_blocked(&world, Vec2::new(10.5, 4.0)));
    assert_eq!(world.blocker_scope(own), Some(BlockerScope::Chunk((1, 0))));
    assert_eq!(world.blocker_scope(global), None);
    assert!(world.remove_blocker(global));
    // A chunk's blockers go with it even when its cells were never loaded.
    world.add_blocker_in(BlockerScope::Chunk((5, 5)), post(Vec2::new(44.0, 44.0)));
    assert_eq!(world.remove_chunk((5, 5)), None);
    assert_eq!(world.scope_len(BlockerScope::Chunk((5, 5))), 0);
}

#[test]
fn removing_a_scope_removes_only_its_blockers() {
    let mut world = world();
    open_chunks(&mut world, &[(0, 0)]);
    let door = BlockerScope::Group(7);
    let a = world.add_blocker_in(door, post(Vec2::new(2.0, 2.0)));
    let tri = ConvexBlocker::new(
        &[
            Vec2::new(5.0, 5.0),
            Vec2::new(6.0, 5.0),
            Vec2::new(5.0, 6.0),
        ],
        true,
    )
    .unwrap();
    let b = world.add_convex_in(door, tri);
    let other = world.add_blocker_in(BlockerScope::Group(8), post(Vec2::new(2.0, 6.0)));
    assert_eq!(world.scope_len(door), 2);
    assert!(world.remove_blocker(a));
    assert_eq!(world.scope_len(door), 1);
    assert_eq!(world.remove_scope(door), 1);
    assert_eq!(world.remove_scope(door), 0);
    assert_eq!(world.blocker_scope(b), None);
    assert_eq!(world.blocker_scope(other), Some(BlockerScope::Group(8)));
    assert!(!ray_blocked(&world, Vec2::new(0.5, 2.0)));
    assert!(ray_blocked(&world, Vec2::new(0.5, 6.0)));
    // A freed slot is reused unscoped.
    let plain = world.add_blocker(post(Vec2::new(2.0, 2.0)));
    assert_eq!(world.blocker_scope(plain), None);
    assert_eq!(world.scope_len(door), 0);
}

#[test]
fn a_masked_scope_blocks_nothing_until_unmasked() {
    let mut world = world();
    open_chunks(&mut world, &[(0, 0)]);
    let props = BlockerScope::Group(1);
    let id = world.add_blocker_in(props, post(Vec2::new(4.0, 4.0)));
    let start = Vec2::new(1.0, 4.0);
    let blocked = world.move_circle(start, 0.4, Vec2::new(5.0, 0.0));
    assert!(blocked.blocked);
    assert!(world.set_scope_enabled(props, false));
    assert!(!world.set_scope_enabled(props, false), "already masked");
    assert!(!world.scope_enabled(props));
    assert!(!world.move_circle(start, 0.4, Vec2::new(5.0, 0.0)).blocked);
    assert!(!ray_blocked(&world, Vec2::new(1.5, 4.0)));
    assert!(world.line_of_sight(Vec2::new(1.0, 4.0), Vec2::new(7.0, 4.0)));
    assert_eq!(world.path_cost((4, 4)), Some(1.0));
    // Masked blockers keep their ids: moved while masked, they show where they were moved.
    assert!(world.move_blocker(id, post(Vec2::new(4.0, 2.0))));
    assert!(!ray_blocked(&world, Vec2::new(1.5, 2.0)));
    // New blockers in a masked scope start masked.
    world.add_blocker_in(props, post(Vec2::new(4.0, 6.0)));
    assert!(!ray_blocked(&world, Vec2::new(1.5, 6.0)));
    assert!(world.set_scope_enabled(props, true));
    assert!(ray_blocked(&world, Vec2::new(1.5, 2.0)));
    assert!(ray_blocked(&world, Vec2::new(1.5, 6.0)));
    assert!(!ray_blocked(&world, Vec2::new(1.5, 4.0)));
    // Other scopes are untouched by a mask.
    let other = BlockerScope::Chunk((0, 0));
    world.add_blocker_in(other, post(Vec2::new(4.0, 4.0)));
    world.set_scope_enabled(props, false);
    assert!(ray_blocked(&world, Vec2::new(1.5, 4.0)));
    assert!(!ray_blocked(&world, Vec2::new(1.5, 2.0)));
}

#[test]
fn streamed_regions_lay_out_and_drop_chunks_with_their_blockers() {
    let mut world = world();
    let mut regions = StreamedRegions::new(&world, 6.0, 12.0).unwrap();
    assert_eq!(regions.grid().region_size(), 8.0);
    let mut laid = Vec::new();
    let mut dropped = Vec::new();
    let mut layout = |r: &mut crate::RegionLoad<'_>| {
        laid.push(r.key());
        r.set_cells(CellGrid::filled(8, 8, OPEN)).unwrap();
        let (min, _) = r.bounds();
        // One post in the middle, and one drawn past the far edge that gets no blocker.
        r.add_blocker(post(min + Vec2::splat(4.0)));
        let past = min + Vec2::new(8.5, 4.0);
        assert!(!r.contains(past));
        assert!(r.contains(min));
        assert!(r.world().has_chunk(r.key()));
    };
    let changes = regions
        .update(&mut world, Vec2::new(4.0, 4.0), &mut layout, |k| {
            dropped.push(k)
        })
        .clone();
    assert_eq!(changes.load[0], (0, 0));
    assert_eq!(changes.load.len(), 9);
    assert!(world.has_chunk((1, 1)) && world.has_chunk((-1, -1)));
    assert_eq!(world.scope_len(BlockerScope::Chunk((1, 0))), 1);
    // Walk far east: the west regions go, cells and blockers both, and the game hears of it.
    let changes = regions
        .update(&mut world, Vec2::new(60.0, 4.0), &mut layout, |k| {
            dropped.push(k)
        })
        .clone();
    assert_eq!(changes.unload.len(), 9);
    assert_eq!(dropped, changes.unload);
    for key in &changes.unload {
        assert!(!world.has_chunk(*key));
        assert_eq!(world.scope_len(BlockerScope::Chunk(*key)), 0);
    }
    assert_eq!(laid.len(), 9 + changes.load.len());
    // Unloading everything leaves no chunk and no scoped blocker.
    let loaded = regions.grid().loaded().count();
    assert!(loaded > 0);
    let mut gone = 0;
    regions.unload_all(&mut world, |_| gone += 1);
    assert_eq!(gone, loaded);
    assert_eq!(regions.grid().loaded().count(), 0);
    assert!(!world.has_chunk((7, 0)));
    for x in 6..=8 {
        for y in -1..=1 {
            assert_eq!(world.scope_len(BlockerScope::Chunk((x, y))), 0);
        }
    }
}

#[test]
fn streamed_regions_need_square_chunks() {
    let world = CollisionWorld::new(CellClasses::new(), 1.0, (8, 4), WALL);
    assert!(StreamedRegions::new(&world, 4.0, 12.0).is_err());
    assert!(StreamedRegions::new(&self::world(), 12.0, 4.0).is_err());
}
