//! The spatial index against a brute-force scan (WPART-12): every query over tens of thousands
//! of seeded random entries returns exactly what testing every entry returns, through rounds of
//! moves, removals and re-inserts, and the result does not depend on the order of the changes.

use euc_ecs::Entity;
use euc_math::{DAabb, DVec3, Rng, StreamId, WorldPos};
use euc_world::{
    distance_squared_to_bounds, CellId, GridDesc, QueryMask, SpatialIndex, SpatialQuery,
    WorldFrustum,
};

fn entity(index: u32, generation: u32) -> Entity {
    Entity::from_bits((u64::from(generation) << 32) | u64::from(index)).unwrap()
}

fn signed(rng: &mut Rng) -> f64 {
    rng.f64() * 2.0 - 1.0
}

/// A point near one of a few "towns", or anywhere in the world.
fn random_point(rng: &mut Rng, grid: &GridDesc) -> WorldPos {
    let half = grid.world_half_extent_m;
    let (x, z) = if rng.range_u32(0..4) == 0 {
        (signed(rng) * half, signed(rng) * half)
    } else {
        // Three towns, one of them across the world origin where cell edges of every level meet.
        let town = f64::from(rng.range_u32(0..3)) * 0.37 * half;
        let spread = half * 0.02;
        (town + signed(rng) * spread, -town + signed(rng) * spread)
    };
    WorldPos(DVec3::new(x, signed(rng) * 200.0, z))
}

/// Bounds of every size from centimetres to wider than a top-level cell, a few outside the
/// world or on a cell edge.
fn random_bounds(rng: &mut Rng, grid: &GridDesc) -> DAabb {
    let top = grid.cell_size_m(grid.top_level());
    let mut centre = random_point(rng, grid);
    let pick = rng.range_u32(0..100);
    let extent = |rng: &mut Rng| match pick {
        // Mostly prop to building size; some span many cells; a few are too big for any cell.
        0..=79 => 0.1 + rng.f64() * rng.f64() * 60.0,
        80..=96 => top * 0.5f64.powf(rng.f64() * 10.0),
        _ => top * (1.0 + rng.f64()),
    };
    let half = DVec3::new(extent(rng) * 0.5, rng.f64() * 30.0, extent(rng) * 0.5);
    if rng.range_u32(0..50) == 0 {
        centre.0.x += grid.world_half_extent_m * 2.5;
    }
    if rng.range_u32(0..8) == 0 {
        let size = grid.leaf_size_m;
        centre.0.x = (centre.0.x / size).round() * size;
        centre.0.z = (centre.0.z / size).round() * size;
    }
    DAabb::from_center_half_extents(centre, half)
}

fn random_mask(rng: &mut Rng) -> QueryMask {
    match rng.range_u32(0..10) {
        0 => QueryMask::NONE,
        1 => QueryMask::ALL,
        2 => QueryMask(rng.next_u32()),
        n => QueryMask::bit(n % 4),
    }
}

/// The reference: every entry by entity index.
#[derive(Clone)]
struct Model {
    entries: Vec<Option<(Entity, DAabb, QueryMask)>>,
}

impl Model {
    fn scan(&self, filter: QueryMask, test: impl Fn(DAabb) -> bool) -> Vec<Entity> {
        // Index order is entity order here: every live entity has a distinct index, and the
        // sort below settles the generations.
        let mut out: Vec<Entity> = self
            .entries
            .iter()
            .flatten()
            .filter(|(_, bounds, mask)| mask.matches(filter) && test(*bounds))
            .map(|(e, _, _)| *e)
            .collect();
        out.sort_unstable_by_key(|e| e.to_bits());
        out
    }

    fn nearest(&self, pos: WorldPos, filter: QueryMask, max: f32) -> Option<Entity> {
        let max = f64::from(max);
        self.entries
            .iter()
            .flatten()
            .filter(|(_, _, mask)| mask.matches(filter))
            .map(|(e, bounds, _)| (distance_squared_to_bounds(pos, *bounds), e.to_bits(), *e))
            .filter(|(d2, _, _)| *d2 <= max * max)
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
            .map(|(_, _, e)| e)
    }

    fn live(&self) -> usize {
        self.entries.iter().flatten().count()
    }
}

fn random_frustum(rng: &mut Rng, grid: &GridDesc) -> WorldFrustum {
    let eye = random_point(rng, grid);
    let forward = DVec3::new(signed(rng), signed(rng) * 0.4, signed(rng) + 1.0e-3);
    WorldFrustum::perspective(
        eye,
        forward,
        DVec3::new(0.0, 1.0, 0.0),
        0.3 + rng.f64() * 1.2,
        1.0 + rng.f64(),
        0.1 + rng.f64() * 2.0,
        // From a room to the horizon.
        20.0 * 10.0f64.powf(rng.f64() * 3.0),
    )
}

struct Counts {
    queries: u32,
    results: u64,
    nearest_found: u32,
}

/// Runs every kind of query against the scan.
fn check_queries(
    index: &SpatialIndex,
    model: &Model,
    rng: &mut Rng,
    per_kind: u32,
    counts: &mut Counts,
) {
    let grid = *index.grid();
    let mut out = Vec::new();
    let filter = |rng: &mut Rng| match rng.range_u32(0..3) {
        0 => QueryMask::ALL,
        _ => QueryMask::bit(rng.range_u32(0..4)),
    };
    for case in 0..per_kind {
        // Radii from a point to kilometres.
        let centre = random_point(rng, &grid);
        let radius = match rng.range_u32(0..10) {
            0 => 0.0,
            1 => 3_000.0 * rng.f32(),
            _ => 200.0 * rng.f32() * rng.f32(),
        };
        let mask = filter(rng);
        index.entities_in_sphere(centre, radius, mask, &mut out);
        let r2 = f64::from(radius) * f64::from(radius);
        let want = model.scan(mask, |b| distance_squared_to_bounds(centre, b) <= r2);
        assert_eq!(out, want, "sphere {case}: {centre:?} r {radius} {mask:?}");
        counts.results += out.len() as u64;

        let query = random_bounds(rng, &grid);
        let mask = filter(rng);
        index.entities_in_box(query, mask, &mut out);
        let want = model.scan(mask, |b| b.intersects(query));
        assert_eq!(out, want, "box {case}: {query:?} {mask:?}");
        counts.results += out.len() as u64;

        let pos = random_point(rng, &grid);
        let max = match rng.range_u32(0..4) {
            0 => 1.0e6,
            _ => 100.0 * rng.f32(),
        };
        let mask = filter(rng);
        let got = index.nearest(pos, mask, max);
        assert_eq!(
            got,
            model.nearest(pos, mask, max),
            "nearest {case}: {pos:?} within {max} {mask:?}"
        );
        counts.nearest_found += u32::from(got.is_some());
        counts.queries += 3;

        if case % 8 == 0 {
            let frustum = random_frustum(rng, &grid);
            let mask = filter(rng);
            index.entities_in_frustum(&frustum, mask, &mut out);
            let want = model.scan(mask, |b| frustum.intersects(b));
            assert_eq!(out, want, "frustum {case}: {frustum:?} {mask:?}");
            counts.results += out.len() as u64;
            counts.queries += 1;
        }
    }
}

fn check_index_against_scan(grid: GridDesc, subdivisions: u8, seed: u64, entities: u32) {
    let mut rng = Rng::stream(seed, StreamId::from_name("spatial_property"));
    let mut index = SpatialIndex::with_subdivisions(grid, subdivisions).unwrap();
    let mut model = Model {
        entries: vec![None; entities as usize],
    };
    for i in 0..entities {
        let (bounds, mask) = (random_bounds(&mut rng, &grid), random_mask(&mut rng));
        let e = entity(i, 1);
        assert!(index.insert(e, bounds, mask));
        model.entries[i as usize] = Some((e, bounds, mask));
    }
    let mut counts = Counts {
        queries: 0,
        results: 0,
        nearest_found: 0,
    };
    for round in 0..6u32 {
        assert_eq!(index.len(), model.live(), "round {round}");
        check_queries(&index, &model, &mut rng, 400, &mut counts);
        // Change a third of the entries: nudges, teleports, mask changes, removals, and
        // re-inserts under a new generation (the ECS reusing an index).
        for _ in 0..entities / 3 {
            let i = rng.range_u32(0..entities);
            let slot = &mut model.entries[i as usize];
            match (rng.range_u32(0..10), *slot) {
                (0..=4, Some((e, bounds, mask))) => {
                    let step = DVec3::new(signed(&mut rng) * 20.0, 0.5, signed(&mut rng) * 20.0);
                    let moved = DAabb {
                        min: WorldPos(DVec3::new(
                            bounds.min.0.x + step.x,
                            bounds.min.0.y,
                            bounds.min.0.z + step.z,
                        )),
                        max: WorldPos(DVec3::new(
                            bounds.max.0.x + step.x,
                            bounds.max.0.y + step.y,
                            bounds.max.0.z + step.z,
                        )),
                    };
                    assert!(index.update(e, moved));
                    *slot = Some((e, moved, mask));
                }
                (5, Some((e, _, mask))) => {
                    let bounds = random_bounds(&mut rng, &grid);
                    assert!(index.update(e, bounds));
                    *slot = Some((e, bounds, mask));
                }
                (6, Some((e, bounds, _))) => {
                    let mask = random_mask(&mut rng);
                    assert!(index.set_mask(e, mask));
                    *slot = Some((e, bounds, mask));
                }
                (7, Some((e, _, _))) => {
                    let (bounds, mask) = (random_bounds(&mut rng, &grid), random_mask(&mut rng));
                    assert!(!index.insert(e, bounds, mask));
                    *slot = Some((e, bounds, mask));
                }
                (_, Some((e, _, _))) => {
                    assert!(index.remove(e));
                    assert!(!index.contains(e));
                    *slot = None;
                }
                (_, None) => {
                    let e = entity(i, round + 2);
                    let (bounds, mask) = (random_bounds(&mut rng, &grid), random_mask(&mut rng));
                    assert!(index.insert(e, bounds, mask));
                    *slot = Some((e, bounds, mask));
                }
            }
        }
    }
    check_queries(&index, &model, &mut rng, 400, &mut counts);
    for slot in model.entries.iter().flatten() {
        let got = index.get(slot.0).unwrap();
        assert_eq!((got.entity, got.bounds, got.mask), *slot);
    }
    // The cases are not vacuous: queries return entries, and some entries are outliers.
    assert!(counts.queries > 8_000, "{}", counts.queries);
    assert!(
        counts.results > 5 * u64::from(entities),
        "{}",
        counts.results
    );
    assert!(counts.nearest_found > 500, "{}", counts.nearest_found);
    let stats = index.stats();
    assert!(
        stats.outliers > entities / 200 && stats.outliers < entities / 5,
        "{stats:?}"
    );
    assert!(stats.nodes > 0);
}

#[test]
fn every_query_matches_a_brute_force_scan_as_entities_move_and_go() {
    check_index_against_scan(
        GridDesc::default(),
        SpatialIndex::DEFAULT_SUBDIVISIONS,
        1,
        20_000,
    );
}

#[test]
fn queries_match_the_scan_on_other_grids_and_subdivisions() {
    // The world's grid itself, an odd leaf size, and a one-level grid where the tree is flat.
    check_index_against_scan(GridDesc::default(), 0, 2, 4_000);
    check_index_against_scan(GridDesc::new(100.0, 4, 5, 50.0).unwrap(), 2, 3, 4_000);
    check_index_against_scan(GridDesc::new(64.0, 1, 6, 64.0).unwrap(), 0, 4, 4_000);
    check_index_against_scan(GridDesc::new(1.0, 16, 20, 64.0).unwrap(), 5, 5, 4_000);
}

fn shuffle<T>(items: &mut [T], rng: &mut Rng) {
    for i in (1..items.len()).rev() {
        items.swap(i, rng.range_u32(0..i as u32 + 1) as usize);
    }
}

#[test]
fn results_do_not_depend_on_the_order_of_changes() {
    let grid = GridDesc::default();
    let mut rng = Rng::stream(7, StreamId::from_name("spatial_order"));
    let mut entries: Vec<(Entity, DAabb, QueryMask)> = (0..5_000)
        .map(|i| {
            (
                entity(i, 1 + i % 3),
                random_bounds(&mut rng, &grid),
                random_mask(&mut rng),
            )
        })
        .collect();
    let mut indexes = Vec::new();
    // In order, reversed, and shuffled twice.
    for order in 0..4 {
        match order {
            0 => {}
            1 => entries.reverse(),
            _ => shuffle(&mut entries, &mut rng),
        }
        let mut index = SpatialIndex::new(grid).unwrap();
        for &(e, bounds, mask) in &entries {
            index.insert(e, bounds, mask);
        }
        indexes.push(index);
    }
    // By a detour: every entry starts somewhere else under another mask and is moved into
    // place, among entries that come and go.
    let mut detour = SpatialIndex::new(grid).unwrap();
    for &(e, _, _) in &entries {
        detour.insert(e, random_bounds(&mut rng, &grid), QueryMask::bit(9));
        detour.insert(
            entity(10_000 + e.index(), 1),
            random_bounds(&mut rng, &grid),
            QueryMask::ALL,
        );
    }
    shuffle(&mut entries, &mut rng);
    for &(e, bounds, mask) in &entries {
        assert!(detour.update(e, bounds));
        assert!(detour.set_mask(e, mask));
        assert!(detour.remove(entity(10_000 + e.index(), 1)));
    }
    indexes.push(detour);

    let (first, rest) = indexes.split_first().unwrap();
    for other in rest {
        assert_eq!(other.len(), first.len());
        assert_eq!(other.stats().nodes, first.stats().nodes);
        assert_eq!(other.stats().outliers, first.stats().outliers);
    }
    let (mut want, mut got) = (Vec::new(), Vec::new());
    let mut results = 0;
    for _ in 0..300 {
        let centre = random_point(&mut rng, &grid);
        let radius = 400.0 * rng.f32();
        let query = random_bounds(&mut rng, &grid);
        let frustum = random_frustum(&mut rng, &grid);
        let mask = QueryMask::bit(rng.range_u32(0..4));
        for kind in 0..3 {
            let run = |index: &SpatialIndex, out: &mut Vec<Entity>| match kind {
                0 => index.entities_in_sphere(centre, radius, mask, out),
                1 => index.entities_in_box(query, mask, out),
                _ => index.entities_in_frustum(&frustum, mask, out),
            };
            run(first, &mut want);
            assert!(want.windows(2).all(|w| w[0].to_bits() < w[1].to_bits()));
            results += want.len();
            for other in rest {
                run(other, &mut got);
                assert_eq!(got, want);
            }
        }
        let nearest = first.nearest(centre, mask, 1.0e6);
        assert!(nearest.is_some());
        for other in rest {
            assert_eq!(other.nearest(centre, mask, 1.0e6), nearest);
        }
    }
    assert!(results > 5_000, "{results}");
}

#[test]
fn a_ray_lists_exactly_the_cells_it_crosses() {
    // 32 leaves of 100 m per side, small enough to test every cell.
    let grid = GridDesc::new(100.0, 4, 5, 50.0).unwrap();
    let index = SpatialIndex::new(grid).unwrap();
    let mut rng = Rng::stream(11, StreamId::from_name("spatial_ray"));
    let mut hits = Vec::new();
    let mut listed = 0;
    for case in 0..4_000 {
        let level = (case % 4) as u8;
        // Origins inside and a little outside the world; one ray in eight along an axis.
        let reach = grid.world_half_extent_m * 1.3;
        let origin = WorldPos(DVec3::new(
            signed(&mut rng) * reach,
            signed(&mut rng) * 500.0,
            signed(&mut rng) * reach,
        ));
        let mut dir = DVec3::new(signed(&mut rng), signed(&mut rng) * 0.3, signed(&mut rng));
        match rng.range_u32(0..16) {
            0 => dir.x = 0.0,
            1 => dir.z = 0.0,
            _ => {}
        }
        let scale = 0.1 + rng.f64() * 10.0;
        let dir = DVec3::new(dir.x * scale, dir.y * scale, dir.z * scale);
        let max_dist = rng.f64() * 6_000.0;
        index.cells_along_ray(origin, dir, max_dist, level, &mut hits);
        listed += hits.len();

        let len = dir.length();
        let unit = DVec3::new(dir.x / len, dir.y / len, dir.z / len);
        let at = |t: f64| (origin.0.x + unit.x * t, origin.0.z + unit.z * t);
        for pair in hits.windows(2) {
            assert_eq!(pair[0].exit_m, pair[1].enter_m, "case {case}: a gap");
            let (a, b) = (pair[0].cell, pair[1].cell);
            assert!(
                a != b && a.x().abs_diff(b.x()) <= 1 && a.y().abs_diff(b.y()) <= 1,
                "case {case}: {a} then {b}"
            );
        }
        for hit in &hits {
            assert!(grid.contains_cell(hit.cell) && hit.cell.level() == level);
            assert!(0.0 <= hit.enter_m && hit.enter_m <= hit.exit_m && hit.exit_m <= max_dist);
            // The middle of the span is inside the cell (to a tenth of a millimetre).
            let (x, z) = at((hit.enter_m + hit.exit_m) * 0.5);
            let b = hit.cell.bounds(&grid);
            let eps = 1.0e-4;
            assert!(
                x >= b.min.0.x - eps
                    && x <= b.max.0.x + eps
                    && z >= b.min.0.z - eps
                    && z <= b.max.0.z + eps,
                "case {case}: {} at {x}, {z}",
                hit.cell
            );
        }
        // Against every cell of the level: one the ray spends a millimetre in is listed.
        let side = grid.cells_per_side(level);
        let world = grid.world_bounds();
        for y in 0..side {
            for x in 0..side {
                let cell = CellId::new(level, x, y, 0).unwrap();
                let b = cell.bounds(&grid);
                let (mut t0, mut t1) = (0.0f64, max_dist);
                for (o, d, lo, hi) in [
                    (origin.0.x, unit.x, b.min.0.x, b.max.0.x),
                    (origin.0.y, unit.y, world.min.0.y, world.max.0.y),
                    (origin.0.z, unit.z, b.min.0.z, b.max.0.z),
                ] {
                    if d == 0.0 {
                        if o < lo || o > hi {
                            t1 = -1.0;
                        }
                    } else {
                        let (a, b) = ((lo - o) / d, (hi - o) / d);
                        t0 = t0.max(a.min(b));
                        t1 = t1.min(a.max(b));
                    }
                }
                if t1 - t0 > 1.0e-3 {
                    assert!(
                        hits.iter().any(|h| h.cell == cell),
                        "case {case}: {cell} is crossed for {} m and not listed",
                        t1 - t0
                    );
                }
            }
        }
    }
    assert!(listed > 20_000, "{listed}");
}
