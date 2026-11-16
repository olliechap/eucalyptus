//! Property tests of the tile cook (TERR-01): neighbouring tiles agree on their shared edge
//! bit for bit, sampling is the LOD-0 triangle surface, and the cook does not depend on the
//! order or grouping of its work.

use std::collections::BTreeMap;

use euc_math::{DVec3, Rng, StreamId, WorldPos};
use euc_terrain::{HeightfieldTile, SamplePrecision, Terrain};
use euc_terrain_cook::{SourceSet, SourceTile};
use euc_world::{CellId, GridDesc};

fn grid() -> GridDesc {
    GridDesc::new(128.0, 3, 4, 64.0).unwrap()
}

/// A random region of up to 4 × 4 cells. Each tile has its own height range (from
/// centimetres to kilometres, so neighbours get different height steps), some tiles are
/// missing, some are hero tiles when `heroes` is set, and with `disagree` each tile adds its
/// own noise, so the sources differ on shared edges.
fn random_region(rng: &mut Rng, heroes: bool, disagree: bool) -> Vec<SourceTile> {
    let (x0, y0) = (rng.range_u32(0..12), rng.range_u32(0..12));
    let (w, h) = (rng.range_u32(2..5), rng.range_u32(2..5));
    // A smooth field over the region, so shared edges mostly agree, scaled per region.
    let (fx, fz) = (rng.f64() * 0.05, rng.f64() * 0.05);
    let amplitude = [0.02, 3.0, 40.0, 900.0][rng.range_u32(0..4) as usize];
    let base = (rng.f64() - 0.5) * 4000.0;
    let field = move |x_m: f64, z_m: f64| {
        base + amplitude * ((x_m * fx).sin() + (z_m * fz).cos()) + amplitude * 0.01 * x_m
    };
    let mut tiles = Vec::new();
    for cy in y0..y0 + h {
        for cx in x0..x0 + w {
            if rng.chance(0.15) {
                continue;
            }
            let resolution = if heroes && rng.chance(0.3) { 513 } else { 129 };
            let spacing = 128.0 / f64::from(resolution - 1);
            // Some tiles hold a cliff: a much larger range than their neighbours.
            let cliff = if rng.chance(0.3) {
                rng.f64() * 3000.0
            } else {
                0.0
            };
            let noise = if disagree { rng.f64() * 0.5 } else { 0.0 };
            let mut tile_rng = rng.split(StreamId::from_name("tile"));
            tiles.push(SourceTile::from_fn(
                CellId::new(0, cx, cy, 0).unwrap(),
                resolution,
                |i, j| {
                    let x = f64::from(cx) * 128.0 + i as f64 * spacing;
                    let z = f64::from(cy) * 128.0 + j as f64 * spacing;
                    let last = usize::from(resolution) - 1;
                    let inside = i > 0 && i < last && j > 0 && j < last;
                    let bump = if inside { cliff * tile_rng.f64() } else { 0.0 };
                    (field(x, z) + bump + noise * tile_rng.f64()) as f32
                },
            ));
        }
    }
    tiles
}

fn cook(tiles: Vec<SourceTile>) -> BTreeMap<CellId, HeightfieldTile> {
    SourceSet::new(grid(), tiles)
        .unwrap()
        .cook_all()
        .unwrap()
        .into_iter()
        .map(|tile| (tile.cell(), tile))
        .collect()
}

/// Sample indices of `tile` at fine-lattice point `(px, py)` (512 units per cell), if the
/// tile holds that point as a sample.
fn sample_at(tile: &HeightfieldTile, px: i64, py: i64) -> Option<(u16, u16)> {
    let step = 512 / i64::from(tile.quads_per_side());
    let lx = px - i64::from(tile.cell().x()) * 512;
    let ly = py - i64::from(tile.cell().y()) * 512;
    ((0..=512).contains(&lx) && (0..=512).contains(&ly) && lx % step == 0 && ly % step == 0)
        .then(|| ((lx / step) as u16, (ly / step) as u16))
}

/// Checks every sample two tiles of `cooked` share. Returns how many pairs it compared.
fn check_shared_samples(cooked: &BTreeMap<CellId, HeightfieldTile>) -> usize {
    let mut compared = 0;
    for a in cooked.values() {
        for (dx, dy) in [(1i64, 0i64), (0, 1), (1, 1), (-1, 1)] {
            let (bx, by) = (i64::from(a.cell().x()) + dx, i64::from(a.cell().y()) + dy);
            if bx < 0 || by < 0 {
                continue;
            }
            let Some(b) = CellId::new(0, bx as u32, by as u32, 0).and_then(|c| cooked.get(&c))
            else {
                continue;
            };
            let same_resolution = a.resolution() == b.resolution();
            let step = 512 / i64::from(a.quads_per_side());
            let n = i64::from(a.resolution());
            for j in 0..n {
                for i in 0..n {
                    if i != 0 && j != 0 && i != n - 1 && j != n - 1 {
                        continue;
                    }
                    let px = i64::from(a.cell().x()) * 512 + i * step;
                    let py = i64::from(a.cell().y()) * 512 + j * step;
                    let Some((bi, bj)) = sample_at(b, px, py) else {
                        continue;
                    };
                    let ha = a.height(i as u16, j as u16).unwrap();
                    let hb = b.height(bi, bj).unwrap();
                    assert_eq!(
                        ha.to_bits(),
                        hb.to_bits(),
                        "{} sample ({i}, {j}) vs {}: {ha} != {hb}",
                        a.cell(),
                        b.cell()
                    );
                    if same_resolution {
                        let na = a.normals()[(j * n + i) as usize];
                        let nb = b.normals()[usize::from(bj) * n as usize + usize::from(bi)];
                        assert_eq!(na, nb, "normals of {} and {}", a.cell(), b.cell());
                    }
                    compared += 1;
                }
            }
        }
    }
    compared
}

#[test]
fn shared_edge_samples_decode_to_the_same_bits() {
    let mut rng = Rng::stream(0x7E44_0001, StreamId::from_name("edge_agreement"));
    let mut compared = 0;
    let mut scales = std::collections::BTreeSet::new();
    for case in 0..100 {
        let cooked = cook(random_region(&mut rng, false, case % 2 == 1));
        scales.extend(cooked.values().map(|t| t.height_scale_log2()));
        compared += check_shared_samples(&cooked);
    }
    // The cases must exercise neighbours with different height steps.
    assert!(scales.len() >= 5, "{scales:?}");
    assert!(compared > 100_000, "{compared}");
}

#[test]
fn hero_and_standard_tiles_agree_on_their_shared_edge() {
    let mut rng = Rng::stream(0x7E44_0002, StreamId::from_name("edge_agreement"));
    let mut compared = 0;
    let mut seams = 0;
    for case in 0..12 {
        let cooked = cook(random_region(&mut rng, true, case % 2 == 1));
        compared += check_shared_samples(&cooked);
        // Along a hero/standard seam, the hero tile's extra edge samples lie on the straight
        // line between the shared samples, to within half a hero height step.
        for hero in cooked.values().filter(|t| t.resolution() == 513) {
            for (dx, dy) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
                let (bx, by) = (
                    i64::from(hero.cell().x()) + dx,
                    i64::from(hero.cell().y()) + dy,
                );
                if bx < 0 || by < 0 {
                    continue;
                }
                let Some(standard) = CellId::new(0, bx as u32, by as u32, 0)
                    .and_then(|c| cooked.get(&c))
                    .filter(|t| t.resolution() == 129)
                else {
                    continue;
                };
                seams += 1;
                for k in 0..=512u16 {
                    // The hero tile's edge that faces the standard tile, and the same points
                    // in the standard tile's own sample units.
                    let (hi, hj) = match (dx, dy) {
                        (-1, 0) => (0, k),
                        (1, 0) => (512, k),
                        (0, -1) => (k, 0),
                        _ => (k, 512),
                    };
                    let along = f64::from(k) / 4.0;
                    let (gx, gz) = match (dx, dy) {
                        (-1, 0) => (128.0, along),
                        (1, 0) => (0.0, along),
                        (0, -1) => (along, 128.0),
                        _ => (along, 0.0),
                    };
                    let hero_height = hero.height(hi, hj).unwrap();
                    let standard_height = standard.sample_grid(gx, gz).height_m;
                    assert!(
                        (hero_height - standard_height).abs() <= hero.height_scale_m() / 2.0,
                        "{} vs {} at {k}: {hero_height} vs {standard_height}",
                        hero.cell(),
                        standard.cell()
                    );
                }
            }
        }
    }
    assert!(compared > 10_000, "{compared}");
    assert!(seams >= 10, "{seams}");
}

#[test]
fn cooked_heights_stay_within_the_coarsest_neighbours_half_step_of_the_source() {
    let mut rng = Rng::stream(0x7E44_0003, StreamId::from_name("edge_agreement"));
    for _ in 0..20 {
        // Sources that agree on edges, so the source value of a sample is unambiguous.
        let sources = random_region(&mut rng, false, false);
        let cooked = cook(sources.clone());
        let coarsest = cooked
            .values()
            .map(|t| t.height_scale_m())
            .fold(0.0, f64::max);
        for source in &sources {
            let tile = &cooked[&source.cell];
            for j in 0..129u16 {
                for i in 0..129u16 {
                    let want = f64::from(source.heights[usize::from(j) * 129 + usize::from(i)]);
                    let got = tile.height(i, j).unwrap();
                    let edge = i == 0 || j == 0 || i == 128 || j == 128;
                    let limit = if edge {
                        coarsest
                    } else {
                        tile.height_scale_m()
                    } / 2.0;
                    assert!((got - want).abs() <= limit, "{} ({i}, {j})", source.cell);
                }
            }
        }
    }
}

#[test]
fn sampling_agrees_across_tile_edges() {
    let mut rng = Rng::stream(0x7E44_0004, StreamId::from_name("edge_agreement"));
    let mut checked = 0;
    for case in 0..20 {
        let cooked = cook(random_region(&mut rng, false, case % 2 == 1));
        let mut terrain = Terrain::new(grid());
        for tile in cooked.values() {
            terrain.insert_tile(tile.clone()).unwrap();
        }
        for a in cooked.values() {
            let Some(b) =
                CellId::new(0, a.cell().x() + 1, a.cell().y(), 0).and_then(|c| cooked.get(&c))
            else {
                continue;
            };
            for _ in 0..200 {
                // A point on the shared edge, read from each tile, and through the resource
                // a hair to each side.
                let along = rng.f64() * 128.0;
                let from_a = a.sample_grid(128.0, along).height_m;
                let from_b = b.sample_grid(0.0, along).height_m;
                assert!(
                    (from_a - from_b).abs() <= 1e-9,
                    "{} and {} at {along}: {from_a} vs {from_b}",
                    a.cell(),
                    b.cell()
                );
                let edge_x = (f64::from(b.cell().x()) - 8.0) * 128.0;
                let z = (f64::from(b.cell().y()) - 8.0) * 128.0 + along;
                let left = terrain.sample(WorldPos(DVec3::new(edge_x - 1e-9, 0.0, z)));
                let right = terrain.sample(WorldPos(DVec3::new(edge_x + 1e-9, 0.0, z)));
                let on = terrain.sample(WorldPos(DVec3::new(edge_x, 0.0, z)));
                assert_eq!(left.precision, SamplePrecision::Tile);
                assert_eq!(right.precision, SamplePrecision::Tile);
                // 0.1 mm, the module's limit, a nanometre apart on slopes of up to thousands.
                assert!((left.height_m - right.height_m).abs() <= 1e-4);
                assert!((on.height_m - from_b).abs() <= 1e-9);
                checked += 1;
            }
        }
    }
    assert!(checked > 5_000, "{checked}");
}

#[test]
fn sample_is_the_lod0_triangle_surface() {
    let mut rng = Rng::stream(0x7E44_0005, StreamId::from_name("edge_agreement"));
    for resolution in [129u16, 513] {
        let tile = &cook(vec![SourceTile::from_fn(
            CellId::new(0, 8, 8, 0).unwrap(),
            resolution,
            |_, _| (rng.f64() * 30.0) as f32,
        )])[&CellId::new(0, 8, 8, 0).unwrap()];
        let quads = u32::from(resolution) - 1;
        for _ in 0..20_000 {
            let (qx, qz) = (rng.range_u32(0..quads), rng.range_u32(0..quads));
            // A random point of a random triangle of the quad, by barycentric weights: the
            // mesh the renderer draws and the collider physics builds.
            let corner = |di: u32, dj: u32| {
                (
                    f64::from(qx + di),
                    f64::from(qz + dj),
                    tile.height((qx + di) as u16, (qz + dj) as u16).unwrap(),
                )
            };
            let triangle = if rng.chance(0.5) {
                [corner(0, 0), corner(1, 0), corner(0, 1)]
            } else {
                [corner(1, 0), corner(1, 1), corner(0, 1)]
            };
            let (mut wa, mut wb) = (rng.f64(), rng.f64());
            if wa + wb > 1.0 {
                (wa, wb) = (1.0 - wa, 1.0 - wb);
            }
            let wc = 1.0 - wa - wb;
            let mix = |f: fn(&(f64, f64, f64)) -> f64| {
                wa * f(&triangle[0]) + wb * f(&triangle[1]) + wc * f(&triangle[2])
            };
            let (gx, gz, want) = (mix(|p| p.0), mix(|p| p.1), mix(|p| p.2));
            let got = tile.sample_grid(gx, gz).height_m;
            assert!((got - want).abs() <= 1e-9, "({gx}, {gz}): {got} vs {want}");
        }
    }
}

#[test]
fn cooking_one_tile_matches_cooking_them_all_in_any_order() {
    let mut rng = Rng::stream(0x7E44_0006, StreamId::from_name("edge_agreement"));
    for case in 0..6 {
        let mut sources = random_region(&mut rng, case % 3 == 2, true);
        let all = cook(sources.clone());
        // Shuffle the sources: the set, not the order, decides the output.
        for at in (1..sources.len()).rev() {
            sources.swap(at, rng.range_u32(0..at as u32 + 1) as usize);
        }
        let set = SourceSet::new(grid(), sources).unwrap();
        for (cell, tile) in &all {
            let alone = set.cook(*cell).unwrap();
            assert_eq!(alone.encode(), tile.encode(), "{cell}");
        }
        assert_eq!(
            set.cook_all().unwrap(),
            all.values().cloned().collect::<Vec<_>>()
        );
    }
}
