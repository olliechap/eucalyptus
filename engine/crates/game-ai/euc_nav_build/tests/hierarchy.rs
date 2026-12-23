//! Hierarchical pathfinding (NAV-08): the cluster graph's paths against the plain polygon
//! search on generated maps (optimality), a synced hierarchy against a fresh build after every
//! kind of change (incremental), the long-path expansion budget, and determinism. Ruling:
//! `reviews/p5/nav08-ruling.md`.

use std::sync::Arc;

use euc_math::{DVec3, Rng, StreamId, Vec3, WorldPos};
use euc_nav::*;
use euc_nav_build::*;

const L: NavLayer = NavLayer(0);

const NEAR: Vec3 = Vec3 {
    x: 0.6,
    y: 1.0,
    z: 0.6,
};

fn wp(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

fn v(x: f32, y: f32, z: f32) -> Vec3 {
    Vec3::new(x, y, z)
}

fn config(tile: f32) -> NavBuildConfig {
    NavBuildConfig {
        voxel_size_m: 0.3,
        voxel_height_m: 0.1,
        tile_size_m: tile,
        ..NavBuildConfig::default()
    }
}

fn bake(input: &NavInput, tile: f32) -> NavMesh {
    bake_level(
        input,
        WorldPos::ORIGIN,
        &AgentProfile::default(),
        &config(tile),
    )
    .unwrap()
    .into_mesh()
    .unwrap()
}

/// A wall from `a` to `b` on the ground plane (axis-aligned), 0.3 m thick, with doorways.
fn wall(g: &mut NavGeometry, along_x: bool, at: f32, from: f32, to: f32, doors: &[(f32, f32)]) {
    let mut cuts = doors.to_vec();
    cuts.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut s = from;
    for (d0, d1) in cuts.into_iter().chain([(to, to)]) {
        if d0 > s {
            if along_x {
                g.add_box(v(s, 0.0, at - 0.15), v(d0, 3.0, at + 0.15));
            } else {
                g.add_box(v(at - 0.15, 0.0, s), v(at + 0.15, 3.0, d0));
            }
        }
        s = d1;
    }
}

/// Rooms 16 m square over `n` x `n` metres, each wall with one or two seeded doorways.
fn rooms_map(seed: u64, n: f32) -> NavInput {
    let mut input = NavInput::default();
    let g = &mut input.geometry;
    g.add_floor(0.0, 0.0, n, n, 0.0);
    let mut rng = Rng::stream(seed, StreamId::from_name("nav08.rooms"));
    let rooms = (n / 16.0) as i32;
    for i in 1..rooms {
        let at = i as f32 * 16.0;
        for along_x in [true, false] {
            let mut doors = Vec::new();
            for r in 0..rooms {
                let base = r as f32 * 16.0;
                let d = base + 2.0 + rng.f32() * 11.0;
                doors.push((d, d + 1.8));
                if rng.chance(0.3) {
                    let d = base + 2.0 + rng.f32() * 11.0;
                    if (d - doors.last().unwrap().0).abs() > 3.0 {
                        doors.push((d, d + 1.8));
                    }
                }
            }
            wall(g, along_x, at, 0.0, n, &doors);
        }
    }
    input
}

/// An open field `n` metres square with seeded boxes.
fn field_map(seed: u64, n: f32, boxes: usize) -> NavInput {
    let mut input = NavInput::default();
    let g = &mut input.geometry;
    g.add_floor(0.0, 0.0, n, n, 0.0);
    let mut rng = Rng::stream(seed, StreamId::from_name("nav08.field"));
    for _ in 0..boxes {
        let x = 1.0 + rng.f32() * (n - 6.0);
        let z = 1.0 + rng.f32() * (n - 6.0);
        let (w, d) = (0.8 + rng.f32() * 4.0, 0.8 + rng.f32() * 4.0);
        g.add_box(v(x, 0.0, z), v(x + w, 1.5, z + d));
    }
    input
}

/// A field with cheap and dear areas marked by volumes.
fn areas_map(seed: u64, n: f32) -> NavInput {
    let mut input = field_map(seed, n, 60);
    let mut rng = Rng::stream(seed, StreamId::from_name("nav08.areas"));
    for i in 0..24 {
        let x = rng.f32() * (n - 20.0);
        let z = rng.f32() * (n - 20.0);
        let (w, d) = (6.0 + rng.f32() * 14.0, 6.0 + rng.f32() * 14.0);
        input.volumes.push(AreaVolume {
            min: v(x, -1.0, z),
            max: v(x + w, 2.0, z + d),
            area: AreaId(if i % 2 == 0 { 2 } else { 3 }),
        });
    }
    input
}

fn area_filter() -> QueryFilter {
    let mut f = QueryFilter::default();
    f.area_cost[2] = 0.6;
    f.area_cost[3] = 3.0;
    f
}

/// Two-storey buildings (stairs and ramps) on a field, `cols` by `rows`.
fn storeys_map(cols: usize, rows: usize) -> NavInput {
    let mut input = NavInput::default();
    let one = test_maps::multi_storey().input.geometry;
    let (w, d) = (34.0, 14.0);
    input
        .geometry
        .add_floor(-8.0, -2.0, cols as f32 * w - 6.0, rows as f32 * d, 0.0);
    for r in 0..rows {
        for c in 0..cols {
            let (dx, dz) = (c as f32 * w, r as f32 * d);
            let base = input.geometry.vertices.len() as u32;
            input
                .geometry
                .vertices
                .extend(one.vertices.iter().map(|p| v(p.x + dx, p.y, p.z + dz)));
            input.geometry.triangles.extend(
                one.triangles
                    .iter()
                    .map(|t| [t[0] + base, t[1] + base, t[2] + base]),
            );
            let fill = input.geometry.triangles.len() - one.triangles.len();
            input.geometry.areas.resize(fill, AreaId::WALKABLE);
            input.geometry.areas.extend(
                (0..one.triangles.len())
                    .map(|i| one.areas.get(i).copied().unwrap_or(AreaId::WALKABLE)),
            );
        }
    }
    input
}

fn random_pairs(
    mesh: &NavMesh,
    filter: &QueryFilter,
    center: WorldPos,
    radius: f32,
    n: usize,
    seed: u64,
    min_m: f64,
) -> Vec<(WorldPos, WorldPos)> {
    let mut rng = Rng::stream(seed, StreamId::from_name("nav08.pairs"));
    let mut out = Vec::new();
    let mut tries = 0;
    while out.len() < n && tries < n * 50 {
        tries += 1;
        let Some((a, pa)) = mesh.random_point(L, center, radius, filter, &mut rng) else {
            continue;
        };
        let Some((b, pb)) = mesh.random_point(L, center, radius, filter, &mut rng) else {
            continue;
        };
        if !mesh.may_reach(a, b) || pa.distance(pb) < min_m {
            continue;
        }
        out.push((pa, pb));
    }
    assert_eq!(out.len(), n, "too few reachable pairs");
    out
}

struct Ratios {
    ratios: Vec<f64>,
}

impl Ratios {
    fn check(&self, name: &str) {
        let mut r = self.ratios.clone();
        r.sort_by(f64::total_cmp);
        let over = r.iter().filter(|x| **x > 1.10).count();
        let worst = *r.last().unwrap();
        println!(
            "{name}: {} pairs, median {:.4}, p99 {:.4}, worst {:.4}, over 1.10: {over}",
            r.len(),
            r[r.len() / 2],
            r[(r.len() * 99) / 100 - 1],
            worst
        );
        assert!(
            over * 100 <= r.len(),
            "{name}: {over} of {} over 1.10",
            r.len()
        );
        assert!(worst <= 1.25, "{name}: worst {worst}");
    }
}

/// Every pair forced to level 1 and to level 2, against the plain search.
fn optimality(
    name: &str,
    mesh: &NavMesh,
    filter: QueryFilter,
    pairs: &[(WorldPos, WorldPos)],
) -> (Ratios, Ratios) {
    let mut h = NavHierarchy::build(mesh, L, filter, HierarchyConfig::default());
    let mut q = HierarchicalQuery::new();
    let mut l1 = Vec::new();
    let mut l2 = Vec::new();
    let mut flat_nodes = 0usize;
    let mut worst_gap = 0.0f64;
    for &(a, b) in pairs {
        let (flat, expanded) = flat_path_cost(mesh, L, a, b, NEAR, &filter).unwrap();
        assert!(
            expanded < MAX_SEARCH_NODES,
            "{name}: the plain search reached its node limit"
        );
        flat_nodes = flat_nodes.max(expanded);
        // The plain search against Dijkstra's: the baseline the ratios divide by is optimal.
        let (exact, _) = dijkstra_path_cost(mesh, L, a, b, NEAR, &filter).unwrap();
        worst_gap = worst_gap.max((flat as f64 - exact as f64) / (exact as f64).max(1.0));
        for (level, out) in [(1u8, &mut l1), (2u8, &mut l2)] {
            let threshold = if level == 1 { f32::MAX } else { 0.0 };
            h.set_query_config(threshold, 4, false);
            let mut path = q.plan(&h, mesh, a, b, NEAR).unwrap();
            assert_eq!(
                path.level(),
                level,
                "{name}: the forced level was not searched"
            );
            while !path.is_complete() {
                q.refine_next(&h, mesh, &mut path).unwrap();
            }
            let cost = path.cost() as f64;
            out.push(if flat > 0.0 { cost / flat as f64 } else { 1.0 });
        }
    }
    assert_eq!(
        q.stats().flat_fallbacks,
        0,
        "{name}: restricted refinement failed"
    );
    println!(
        "{name}: most plain-search expansions {flat_nodes}; worst gap to Dijkstra {worst_gap:.2e}; {:?}",
        h.counts()
    );
    // The plain search is not exactly optimal on every map (ruling Q5: the worst gap is
    // recorded under the spec's Still open, and path.rs is not changed here). Dijkstra's is
    // never the dearer of the two, and the gap stays small.
    assert!(
        worst_gap >= -1e-4,
        "{name}: Dijkstra's search found the dearer path"
    );
    assert!(
        worst_gap <= 0.05,
        "{name}: the plain search is {worst_gap} over Dijkstra's"
    );
    (Ratios { ratios: l1 }, Ratios { ratios: l2 })
}

fn run_optimality(name: &str, mesh: &NavMesh, filter: QueryFilter, n: f32, seed: u64) {
    let c = wp(n as f64 / 2.0, 0.0, n as f64 / 2.0);
    let pairs = random_pairs(mesh, &filter, c, n * 0.75, 256, seed, 4.0);
    let (l1, l2) = optimality(name, mesh, filter, &pairs);
    l1.check(&format!("{name} level 1"));
    l2.check(&format!("{name} level 2"));
}

#[test]
fn hierarchical_paths_stay_near_optimal() {
    let rooms = bake(&rooms_map(1, 128.0), 8.0);
    run_optimality("rooms", &rooms, QueryFilter::default(), 128.0, 11);
    let field = bake(&field_map(2, 128.0, 220), 8.0);
    run_optimality("field", &field, QueryFilter::default(), 128.0, 12);
    let mut areas = bake(&areas_map(3, 128.0), 8.0);
    // A one-way drop and a gated door, both open.
    areas
        .add_link(
            L,
            NavLink::new(
                NavLinkKind::Drop,
                wp(20.0, 0.0, 20.0),
                wp(100.0, 0.0, 100.0),
                false,
            ),
        )
        .unwrap();
    let mut door = NavLink::new(
        NavLinkKind::Door,
        wp(100.0, 0.0, 20.0),
        wp(20.0, 0.0, 100.0),
        true,
    );
    door.gate = Some(GateId(1));
    areas.add_link(L, door).unwrap();
    run_optimality("areas", &areas, area_filter(), 128.0, 13);
    let storeys = bake(&storeys_map(2, 5), 8.0);
    run_optimality("storeys", &storeys, QueryFilter::default(), 64.0, 14);
}

#[test]
fn a_tiny_map_answers() {
    let mesh = bake(&rooms_map(5, 48.0), 8.0);
    let h = NavHierarchy::build(&mesh, L, QueryFilter::default(), HierarchyConfig::default());
    assert!(h.is_current(&mesh));
    let (n1, e1, n2, e2) = h.counts();
    assert!(n1 > 0 && e1 > 0 && n2 > 0 && e2 > 0, "{:?}", h.counts());
    let mut q = HierarchicalQuery::new();
    let (corridor, cost) = q
        .find_path(&h, &mesh, wp(2.0, 0.0, 2.0), wp(46.0, 0.0, 46.0), NEAR)
        .unwrap();
    assert!(cost > 44.0 * 1.41, "{cost}");
    assert!(corridor.polys().len() > 2);
}

// ---------- incremental sync ----------

/// The synced hierarchy against a fresh build on the same mesh: the same dump with costs, and
/// the same answer for `paths` seeded pairs.
fn same_as_fresh(h: &NavHierarchy, mesh: &NavMesh, paths: usize, seed: u64, what: &str) {
    let mut fresh = NavHierarchy::build(mesh, L, *h.filter(), *h.config());
    fresh.set_query_config(40.0, 4, false);
    let synced = h.canonical_dump(true);
    let built = fresh.canonical_dump(true);
    if synced != built {
        let first = synced
            .iter()
            .zip(&built)
            .position(|(a, b)| a != b)
            .unwrap_or(synced.len().min(built.len()));
        panic!(
            "{what}: the synced dump differs from a fresh build at line {first} ({} vs {} lines)\n  synced: {:?}\n  fresh:  {:?}",
            synced.len(),
            built.len(),
            synced.get(first),
            built.get(first)
        );
    }
    let mut rng = Rng::stream(seed, StreamId::from_name("nav08.incremental.pairs"));
    let (mut qa, mut qb) = (HierarchicalQuery::new(), HierarchicalQuery::new());
    let filter = *h.filter();
    let center = wp(48.0, 0.0, 48.0);
    let mut asked = 0;
    while asked < paths {
        let (Some((_, a)), Some((_, b))) = (
            mesh.random_point(L, center, 70.0, &filter, &mut rng),
            mesh.random_point(L, center, 70.0, &filter, &mut rng),
        ) else {
            break;
        };
        asked += 1;
        let one = qa.find_path(h, mesh, a, b, NEAR);
        let two = qb.find_path(&fresh, mesh, a, b, NEAR);
        match (one, two) {
            (Ok((ca, cost_a)), Ok((cb, cost_b))) => {
                assert_eq!(cost_a.to_bits(), cost_b.to_bits(), "{what}: costs differ");
                assert_eq!(ca.polys(), cb.polys(), "{what}: corridors differ");
            }
            (Err(ea), Err(eb)) => assert_eq!(ea, eb, "{what}"),
            (one, two) => panic!(
                "{what}: {:?} against {:?}",
                one.map(|r| r.1),
                two.map(|r| r.1)
            ),
        }
    }
    assert_eq!(
        qa.stats().stale_fallbacks,
        0,
        "{what}: the synced hierarchy was stale"
    );
}

fn cache_map(seed: u64) -> (TileCache, NavMesh, Vec<NavTileKey>) {
    let (cache, level) = TileCache::build(
        &rooms_map(seed, 96.0),
        WorldPos::ORIGIN,
        &AgentProfile::default(),
        &config(8.0),
    )
    .unwrap();
    let keys = level.tiles.iter().map(|t| t.key()).collect();
    (cache, level.into_mesh().unwrap(), keys)
}

#[test]
fn a_synced_hierarchy_matches_a_fresh_build() {
    let (mut cache, mut mesh, keys) = cache_map(21);
    let mut door = NavLink::new(
        NavLinkKind::Door,
        wp(10.0, 0.0, 10.0),
        wp(86.0, 0.0, 86.0),
        true,
    );
    door.gate = Some(GateId(1));
    mesh.add_link(L, door).unwrap();
    let mut h = NavHierarchy::build(&mesh, L, QueryFilter::default(), HierarchyConfig::default());
    h.set_query_config(40.0, 4, false);
    same_as_fresh(&h, &mesh, 64, 0, "start");

    let mut rng = Rng::stream(21, StreamId::from_name("nav08.incremental.ops"));
    let mut stash: Vec<Arc<NavTile>> = Vec::new();
    let mut obstacles = Vec::new();
    let mut links: Vec<LinkId> = Vec::new();
    let mut gate = true;
    let mut kinds = [0usize; 6];
    for op in 0..60 {
        let loaded: Vec<NavTileKey> = keys
            .iter()
            .copied()
            .filter(|k| mesh.tile(*k).is_some())
            .collect();
        let pick = |rng: &mut Rng| loaded[rng.range_u32(0..loaded.len() as u32) as usize];
        let kind = rng.range_u32(0..6) as usize;
        let what = match kind {
            0 if stash.len() < 6 => {
                let key = pick(&mut rng);
                stash.push(mesh.remove_tile(key).unwrap());
                format!("remove {key:?}")
            }
            1 if !stash.is_empty() => {
                let tile = stash.swap_remove(rng.range_u32(0..stash.len() as u32) as usize);
                let key = tile.key();
                mesh.add_tile(tile).unwrap();
                format!("add {key:?}")
            }
            2 => {
                let key = pick(&mut rng);
                if let Some(tile) = stash.pop() {
                    let back = tile.key();
                    stash.extend(mesh.swap_tiles(&[key], vec![tile]).unwrap());
                    format!("swap {key:?} out, {back:?} in")
                } else {
                    let again = Arc::new(mesh.tile(key).unwrap().clone());
                    mesh.swap_tiles(&[key], vec![again]).unwrap();
                    format!("swap {key:?} with itself")
                }
            }
            3 => {
                // The cache rebuilds only loaded tiles: bring every stashed tile back first.
                for tile in stash.drain(..) {
                    mesh.add_tile(tile).unwrap();
                }
                let at = v(4.0 + rng.f32() * 88.0, 0.0, 4.0 + rng.f32() * 88.0);
                let crate_at = Obstacle::Cylinder {
                    center: at,
                    radius: 1.2,
                    height: 1.5,
                };
                if obstacles.len() < 4 || rng.chance(0.4) {
                    obstacles.push(cache.add_obstacle(crate_at));
                } else if rng.chance(0.5) {
                    let id =
                        obstacles.swap_remove(rng.range_u32(0..obstacles.len() as u32) as usize);
                    cache.remove_obstacle(id).unwrap();
                } else {
                    let id = obstacles[rng.range_u32(0..obstacles.len() as u32) as usize];
                    cache.move_obstacle(id, crate_at).unwrap();
                }
                let rebuilt = cache.update(&mut mesh, 64).unwrap();
                format!("carve at {at:?}, {} tiles", rebuilt.len())
            }
            4 => {
                gate = !gate;
                mesh.set_gate_open(GateId(1), gate);
                format!("gate {gate}")
            }
            5 => {
                if links.len() < 3 || rng.chance(0.5) {
                    let f = QueryFilter::default();
                    let a = mesh.random_point(L, wp(48.0, 0.0, 48.0), 70.0, &f, &mut rng);
                    let b = mesh.random_point(L, wp(48.0, 0.0, 48.0), 70.0, &f, &mut rng);
                    match (a, b) {
                        (Some((_, a)), Some((_, b))) => {
                            let both = rng.chance(0.5);
                            links.push(
                                mesh.add_link(L, NavLink::new(NavLinkKind::Jump, a, b, both))
                                    .unwrap(),
                            );
                            format!("link {a:?} -> {b:?}")
                        }
                        _ => "no link".into(),
                    }
                } else {
                    let id = links.swap_remove(rng.range_u32(0..links.len() as u32) as usize);
                    mesh.remove_link(id).unwrap();
                    format!("unlink {id:?}")
                }
            }
            _ => continue,
        };
        kinds[kind] += 1;
        let stats = h.sync(&mesh);
        assert!(h.is_current(&mesh));
        same_as_fresh(&h, &mesh, 64, op, &format!("op {op}: {what}"));
        let _ = stats;
    }
    println!("ops by kind {kinds:?}");
    assert!(kinds.iter().sum::<usize>() >= 50, "{kinds:?}");
    assert!(
        kinds.iter().all(|n| *n > 0),
        "every kind of change ran: {kinds:?}"
    );
}

#[test]
fn an_interior_swap_rebuilds_little() {
    let mesh_input = rooms_map(9, 128.0);
    let mut mesh = bake(&mesh_input, 8.0);
    let mut h = NavHierarchy::build(&mesh, L, QueryFilter::default(), HierarchyConfig::default());
    let key = NavTileKey {
        x: 4,
        z: 4,
        layer: L,
    };
    let again = Arc::new(mesh.tile(key).unwrap().clone());
    mesh.swap_tiles(&[key], vec![again]).unwrap();
    assert!(!h.is_current(&mesh));
    let stats = h.sync(&mesh);
    println!("interior swap: {stats:?}");
    assert!(stats.tiles_rebuilt <= 5, "{stats:?}");
    assert!(stats.cells_rebuilt <= 3, "{stats:?}");
    h.set_query_config(40.0, 4, false);
    same_as_fresh(&h, &mesh, 16, 99, "interior swap");
    assert_eq!(
        h.sync(&mesh),
        HierarchySyncStats::default(),
        "a second sync does nothing"
    );
}

// ---------- the long-path budget ----------

const BLOCK_M: f32 = 128.0;

/// One 128 m block of four 32 m tiles a side: a room whose walls lie on the block's edges, so
/// blocks set side by side share them, with doorways placed to make paths zig-zag.
fn block_tiles() -> Vec<NavTile> {
    let mut input = NavInput::default();
    let g = &mut input.geometry;
    let (lo, hi) = (-16.0, BLOCK_M + 16.0);
    g.add_floor(lo, lo, hi, hi, 0.0);
    for at in [0.0, BLOCK_M] {
        // Walls across x (on z = 0 and 128) with a door at x 40..44; across z with one at z 20..24.
        wall(
            g,
            true,
            at,
            lo,
            hi,
            &[
                (40.0, 44.0),
                (40.0 - BLOCK_M, 44.0 - BLOCK_M),
                (40.0 + BLOCK_M, 44.0 + BLOCK_M),
            ],
        );
        wall(
            g,
            false,
            at,
            lo,
            hi,
            &[
                (20.0, 24.0),
                (20.0 - BLOCK_M, 24.0 - BLOCK_M),
                (20.0 + BLOCK_M, 24.0 + BLOCK_M),
            ],
        );
    }
    // A middle wall with its door at the far end.
    wall(g, false, 64.0, 0.0, BLOCK_M, &[(104.0, 108.0)]);
    let mut rng = Rng::stream(5, StreamId::from_name("nav08.block"));
    for _ in 0..24 {
        let x = if rng.chance(0.5) { 8.0 } else { 72.0 } + rng.f32() * 44.0;
        let z = 30.0 + rng.f32() * 64.0;
        let (w, d) = (0.8 + rng.f32() * 3.0, 0.8 + rng.f32() * 3.0);
        g.add_box(v(x, 0.0, z), v(x + w, 1.5, z + d));
    }
    let config = NavBuildConfig {
        voxel_size_m: 0.4,
        voxel_height_m: 0.1,
        tile_size_m: 32.0,
        ..NavBuildConfig::default()
    };
    let tiles = bake_block(
        &input,
        WorldPos::ORIGIN,
        (0, 0),
        (4, 4),
        &AgentProfile::default(),
        &config,
    )
    .unwrap();
    assert_eq!(tiles.len(), 16);
    tiles
}

/// `cols` x `rows` tiles of 32 m, made of re-keyed copies of [`block_tiles`].
fn block_map(block: &[NavTile], cols: i32, rows: i32) -> NavMesh {
    let mut mesh = NavMesh::new();
    for bz in 0..rows / 4 {
        for bx in 0..cols / 4 {
            for tile in block {
                let mut parts = tile.to_parts();
                let key = parts.key.unwrap();
                parts.key = Some(NavTileKey {
                    x: key.x + bx * 4,
                    z: key.z + bz * 4,
                    layer: key.layer,
                });
                let o = parts.origin.0;
                parts.origin = wp(
                    o.x + bx as f64 * BLOCK_M as f64,
                    o.y,
                    o.z + bz as f64 * BLOCK_M as f64,
                );
                mesh.add_tile(Arc::new(NavTile::from_parts(parts).unwrap()))
                    .unwrap();
            }
        }
    }
    mesh
}

/// Seeded pairs, one near each end of the map, at least `min_m` apart.
fn far_pairs(
    mesh: &NavMesh,
    width_m: f64,
    depth_m: f64,
    n: usize,
    min_m: f64,
    seed: u64,
) -> Vec<(WorldPos, WorldPos)> {
    let mut rng = Rng::stream(seed, StreamId::from_name("nav08.far"));
    let f = QueryFilter::default();
    let mut out = Vec::new();
    let mut tries = 0;
    while out.len() < n && tries < n * 100 {
        tries += 1;
        let za = rng.f64() * depth_m;
        let zb = rng.f64() * depth_m;
        let a = mesh.random_point(L, wp(100.0, 0.0, za), 90.0, &f, &mut rng);
        let b = mesh.random_point(L, wp(width_m - 100.0, 0.0, zb), 90.0, &f, &mut rng);
        let (Some((pa, a)), Some((pb, b))) = (a, b) else {
            continue;
        };
        if a.distance(b) >= min_m && mesh.may_reach(pa, pb) {
            out.push((a, b));
        }
    }
    assert_eq!(out.len(), n, "too few far pairs");
    out
}

#[test]
fn long_paths_expand_a_tenth_of_the_plain_search() {
    let block = block_tiles();
    let mesh = block_map(&block, 64, 16);
    let filter = QueryFilter::default();
    let h = NavHierarchy::build(&mesh, L, filter, HierarchyConfig::default());
    println!("long map: {:?}, {} KiB", h.counts(), h.heap_bytes() / 1024);
    let pairs = far_pairs(&mesh, 64.0 * 32.0, 16.0 * 32.0, 16, 1500.0, 31);
    let mut q = HierarchicalQuery::new();
    let (mut flat_total, mut plan_total, mut detour) = (0usize, 0usize, 0.0f64);
    let mut worst = 0.0f64;
    for &(a, b) in &pairs {
        let (flat, flat_nodes) = flat_path_cost(&mesh, L, a, b, NEAR, &filter).unwrap();
        assert!(
            flat_nodes < MAX_SEARCH_NODES,
            "the plain search reached its node limit"
        );
        detour += flat as f64 / a.distance(b);
        let path = q.plan(&h, &mesh, a, b, NEAR).unwrap();
        assert_eq!(path.level(), 2, "a 1.5 km path searches level 2");
        let planned = path.abstract_expansions() + path.poly_expansions();
        worst = worst.max(planned as f64 / flat_nodes as f64);
        flat_total += flat_nodes;
        plan_total += planned;
    }
    let detour = detour / pairs.len() as f64;
    let share = plan_total as f64 / flat_total as f64;
    println!("long paths: detour {detour:.3}, plan {plan_total} of {flat_total} expansions ({share:.4}), worst pair {worst:.4}");
    assert!(detour >= 1.10, "the map must make paths detour: {detour}");
    assert!(share <= 0.10, "plan expanded {share} of the plain search");
    assert!(
        worst <= 0.25,
        "one pair expanded {worst} of the plain search"
    );
    assert_eq!(q.stats().flat_fallbacks, 0);
}

#[test]
#[ignore = "bench: cargo test -p euc_nav_build --release --test hierarchy -- --ignored bench_path_long"]
fn bench_path_long() {
    // Alone in this process for the whole bench (VER-26).
    let _alone = euc_verify_harness::bench::exclusive();
    // A 5 km cross-map query on 160 x 32 tiles of 32 m, the first segment ready.
    let block = block_tiles();
    let mesh = block_map(&block, 160, 32);
    let h = NavHierarchy::build(&mesh, L, QueryFilter::default(), HierarchyConfig::default());
    let pairs = far_pairs(&mesh, 160.0 * 32.0, 32.0 * 32.0, 64, 4500.0, 41);
    let mut q = HierarchicalQuery::new();
    let mut i = 0;
    let samples = euc_verify_harness::bench::measure("euc_nav::bench_path_long", || {
        let (a, b) = pairs[i % pairs.len()];
        i += 1;
        q.plan(&h, &mesh, a, b, NEAR).unwrap().level()
    });
    let mut sorted = samples.clone();
    sorted.sort_by(f64::total_cmp);
    let median = sorted[sorted.len() / 2];
    assert!(
        median < 0.4,
        "bench_path_long median {median} ms over the 400 µs limit"
    );
}

// ---------- determinism ----------

fn costs_of(dump: &[String]) -> (Vec<String>, Vec<f32>) {
    let mut lines = Vec::new();
    let mut costs = Vec::new();
    for line in dump {
        match line.rsplit_once(' ') {
            Some((head, hex)) if !line.starts_with("node ") && hex.len() == 8 => {
                lines.push(head.to_string());
                costs.push(f32::from_bits(u32::from_str_radix(hex, 16).unwrap()));
            }
            _ => lines.push(line.clone()),
        }
    }
    (lines, costs)
}

#[test]
fn the_hierarchy_is_deterministic() {
    let input = areas_map(17, 96.0);
    let level = bake_level(
        &input,
        WorldPos::ORIGIN,
        &AgentProfile::default(),
        &config(8.0),
    )
    .unwrap();
    let tiles = level.tiles.clone();
    let mesh = level.into_mesh().unwrap();
    let filter = area_filter();
    let mut one = NavHierarchy::build(&mesh, L, filter, HierarchyConfig::default());
    let mut two = NavHierarchy::build(&mesh, L, filter, HierarchyConfig::default());
    assert_eq!(one.canonical_dump(true), two.canonical_dump(true));
    one.set_query_config(40.0, 4, false);
    two.set_query_config(40.0, 4, false);
    let pairs = random_pairs(&mesh, &filter, wp(48.0, 0.0, 48.0), 70.0, 64, 3, 4.0);
    let (mut qa, mut qb) = (HierarchicalQuery::new(), HierarchicalQuery::new());
    for &(a, b) in &pairs {
        let (ca, xa) = qa.find_path(&one, &mesh, a, b, NEAR).unwrap();
        let (cb, xb) = qb.find_path(&two, &mesh, a, b, NEAR).unwrap();
        assert_eq!(xa.to_bits(), xb.to_bits());
        assert_eq!(ca.polys(), cb.polys());
    }

    // The same tiles added in the reverse order: the same nodes and edges, costs within 1e-4.
    let mut reversed = NavMesh::new();
    for tile in tiles.into_iter().rev() {
        reversed.add_tile(Arc::new(tile)).unwrap();
    }
    let three = NavHierarchy::build(&reversed, L, filter, HierarchyConfig::default());
    assert_eq!(one.canonical_dump(false), three.canonical_dump(false));
    let (lines_a, costs_a) = costs_of(&one.canonical_dump(true));
    let (lines_b, costs_b) = costs_of(&three.canonical_dump(true));
    assert_eq!(lines_a, lines_b);
    assert_eq!(costs_a.len(), costs_b.len());
    for (a, b) in costs_a.iter().zip(&costs_b) {
        assert!((a - b).abs() <= 1e-4 * a.abs().max(1.0), "{a} against {b}");
    }
}
