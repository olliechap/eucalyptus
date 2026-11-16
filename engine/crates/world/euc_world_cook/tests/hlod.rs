//! WPART-08's gates: every cell above an object gets a proxy that merges what is below it,
//! within its triangle budget, listed in the manifest, and the same bytes for any source order.

use std::collections::{BTreeMap, BTreeSet};

use euc_asset_db::{AssetId, ContentHash};
use euc_asset_pipeline::ir::Submesh;
use euc_asset_pipeline::{
    decode_cooked_mesh, decode_cooked_mesh_with_meshlets, encode_cooked_mesh, optimize_mesh, MeshIr,
};
use euc_math::{DVec3, Quat, Rng, StreamId, Vec3, WorldPos};
use euc_world::{
    hlod_origin, CellId, GridDesc, HlodDesc, WorldManifest, HLOD_DESC_KIND, HLOD_MESH_KIND,
};
use euc_world_cook::{
    build_hlod, hlod_asset_ids, HlodBuild, HlodError, HlodSettings, HlodSource, ManifestBuilder,
};

const WORLD: AssetId = AssetId(0xE0C4_1157);
const BOX: AssetId = AssetId(100);
const HOUSE: AssetId = AssetId(101);
const SPHERE: AssetId = AssetId(102);
const WALLS: AssetId = AssetId(900);
const ROOF: AssetId = AssetId(500);

/// A box of the given half extents about its origin, a vertex per face corner. With `roof`,
/// its top face is a second submesh with material index 1.
fn box_mesh(half: [f32; 3], roof: bool) -> MeshIr {
    let mut mesh = MeshIr {
        name: "box".into(),
        ..MeshIr::default()
    };
    // (normal axis, sign); the top face (+Y) last, so it can be its own submesh.
    let faces = [
        (0, 1.0),
        (0, -1.0),
        (2, 1.0),
        (2, -1.0),
        (1, -1.0),
        (1, 1.0),
    ];
    for (axis, sign) in faces {
        let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
        let mut normal = [0.0f32; 3];
        normal[axis] = sign;
        let base = mesh.positions.len() as u32;
        for (du, dv) in [(-1.0f32, -1.0f32), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let mut p = [0.0f32; 3];
            p[axis] = sign * half[axis];
            p[u] = du * half[u];
            p[v] = dv * half[v];
            mesh.positions.push(p);
            mesh.normals.push(normal);
            mesh.uv0.push([du * 0.5 + 0.5, dv * 0.5 + 0.5]);
        }
        // Counter-clockwise seen from outside.
        let quad = if sign > 0.0 {
            [0, 1, 2, 0, 2, 3]
        } else {
            [0, 2, 1, 0, 3, 2]
        };
        mesh.indices.extend(quad.iter().map(|i| base + i));
    }
    if roof {
        mesh.submeshes = vec![
            Submesh {
                first_index: 0,
                index_count: 30,
                material: Some(0),
            },
            Submesh {
                first_index: 30,
                index_count: 6,
                material: Some(1),
            },
        ];
    }
    mesh
}

/// A sphere of `rings` x `2 rings` quads: many triangles, none of them flat neighbours.
fn sphere_mesh(radius: f32, rings: u32) -> MeshIr {
    let mut mesh = MeshIr {
        name: "sphere".into(),
        ..MeshIr::default()
    };
    let around = rings * 2;
    for ring in 0..=rings {
        let polar = std::f32::consts::PI * ring as f32 / rings as f32;
        for step in 0..=around {
            let turn = std::f32::consts::TAU * step as f32 / around as f32;
            let n = [
                polar.sin() * turn.cos(),
                polar.cos(),
                polar.sin() * turn.sin(),
            ];
            mesh.positions.push(n.map(|c| c * radius));
            mesh.normals.push(n);
            mesh.uv0
                .push([step as f32 / around as f32, ring as f32 / rings as f32]);
        }
    }
    let at = |ring: u32, step: u32| ring * (around + 1) + step;
    for ring in 0..rings {
        for step in 0..around {
            mesh.indices.extend([
                at(ring, step),
                at(ring, step + 1),
                at(ring + 1, step + 1),
                at(ring, step),
                at(ring + 1, step + 1),
                at(ring + 1, step),
            ]);
        }
    }
    mesh
}

fn cook(mesh: &MeshIr) -> Vec<u8> {
    encode_cooked_mesh(&optimize_mesh(mesh).unwrap().0).unwrap()
}

/// The cooked meshes every test places.
fn meshes() -> BTreeMap<AssetId, Vec<u8>> {
    BTreeMap::from([
        (BOX, cook(&box_mesh([1.0, 1.0, 1.0], false))),
        (HOUSE, cook(&box_mesh([5.0, 10.0, 5.0], true))),
        (SPHERE, cook(&sphere_mesh(8.0, 24))),
    ])
}

fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// An object of `mesh` at `position`, in the level 0 cell that holds it.
fn source(
    grid: &GridDesc,
    lib: &BTreeMap<AssetId, Vec<u8>>,
    guid: u64,
    mesh: AssetId,
    position: WorldPos,
) -> HlodSource {
    HlodSource {
        guid,
        cell: CellId::from_world(position, 0, grid),
        mesh,
        mesh_hash: ContentHash::of(&lib[&mesh]),
        position,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
        materials: vec![WALLS, ROOF],
    }
}

fn scaled(mut source: HlodSource, scale: [f32; 3]) -> HlodSource {
    source.scale = Vec3::new(scale[0], scale[1], scale[2]);
    source
}

fn build(grid: &GridDesc, sources: &[HlodSource], settings: &HlodSettings) -> HlodBuild {
    build_hlod(grid, WORLD, sources, &meshes(), settings).unwrap()
}

fn cell(level: u8, x: u32, y: u32) -> CellId {
    CellId::new(level, x, y, 0).unwrap()
}

/// The proxy's vertices in world space.
fn world_positions(grid: &GridDesc, build: &HlodBuild, cell: CellId) -> Vec<[f64; 3]> {
    let mesh = decode_cooked_mesh(&build.proxy(cell).unwrap().mesh).unwrap();
    let origin = hlod_origin(cell, grid).0;
    mesh.positions
        .iter()
        .map(|p| {
            [
                f64::from(p[0]) + origin.x,
                f64::from(p[1]) + origin.y,
                f64::from(p[2]) + origin.z,
            ]
        })
        .collect()
}

fn bounds_of(points: &[[f64; 3]]) -> ([f64; 3], [f64; 3]) {
    let mut low = [f64::INFINITY; 3];
    let mut high = [f64::NEG_INFINITY; 3];
    for p in points {
        for axis in 0..3 {
            low[axis] = low[axis].min(p[axis]);
            high[axis] = high[axis].max(p[axis]);
        }
    }
    (low, high)
}

fn close(a: [f64; 3], b: [f64; 3], within: f64) -> bool {
    (0..3).all(|axis| (a[axis] - b[axis]).abs() <= within)
}

/// Every triangle's face normal points the way its vertices' normals do.
fn faces_agree_with_normals(mesh: &MeshIr) -> bool {
    mesh.indices.as_chunks::<3>().0.iter().all(|t| {
        let p = |i: usize| mesh.positions[t[i] as usize];
        let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let (e1, e2) = (sub(p(1), p(0)), sub(p(2), p(0)));
        let face = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        t.iter().all(|i| {
            let n = mesh.normals[*i as usize];
            face[0] * n[0] + face[1] * n[1] + face[2] * n[2] > 0.0
        })
    })
}

#[test]
fn a_proxy_merges_the_objects_below_its_cell() {
    let grid = GridDesc::default();
    let lib = meshes();
    // Two houses in two leaf cells of one level 1 cell.
    let sources = [
        source(&grid, &lib, 2, HOUSE, at(200.0, 3.0, 100.0)),
        source(&grid, &lib, 1, HOUSE, at(10.0, 0.0, 20.0)),
    ];
    assert_eq!(sources[0].cell, cell(0, 513, 512));
    assert_eq!(sources[1].cell, cell(0, 512, 512));
    let built = build(&grid, &sources, &HlodSettings::default());
    let parent = cell(1, 256, 256);
    let proxy = built.proxy(parent).unwrap();
    assert_eq!(proxy.desc.cell, parent);
    assert_eq!(proxy.desc.source_count, 2);
    assert_eq!(proxy.desc.triangle_count, 24);
    assert_eq!(proxy.desc.error_m, 0.0);
    assert_eq!(proxy.stats.direct_sources, 2);
    assert_eq!(proxy.stats.child_proxies, 0);
    assert_eq!(
        (proxy.stats.triangles_in, proxy.stats.triangles_out),
        (24, 24)
    );
    // Both houses are where they were placed: the proxy's corners are the houses' corners.
    let got: BTreeSet<[i64; 3]> = world_positions(&grid, &built, parent)
        .iter()
        .map(|p| p.map(|c| (c * 1000.0).round() as i64))
        .collect();
    let mut expected = BTreeSet::new();
    for centre in [[10.0, 0.0, 20.0], [200.0, 3.0, 100.0]] {
        for corner in 0..8 {
            let sign = |bit: u32| if corner >> bit & 1 == 0 { -1.0 } else { 1.0 };
            expected.insert([
                ((centre[0] + sign(0) * 5.0) * 1000.0) as i64,
                ((centre[1] + sign(1) * 10.0) * 1000.0) as i64,
                ((centre[2] + sign(2) * 5.0) * 1000.0) as i64,
            ]);
        }
    }
    assert_eq!(got, expected);
    // The descriptor's bounds are the mesh's, from the cell centre on the ground.
    assert_eq!(proxy.desc.bounds_min, [5.0 - 128.0, -10.0, 15.0 - 128.0]);
    assert_eq!(proxy.desc.bounds_max, [205.0 - 128.0, 13.0, 105.0 - 128.0]);
    // The mesh is a regular cooked mesh with meshlets, normals and UVs.
    let (mesh, meshlets) = decode_cooked_mesh_with_meshlets(&proxy.mesh).unwrap();
    assert!(meshlets.is_some_and(|m| !m.meshlets.is_empty()));
    assert_eq!(mesh.normals.len(), mesh.positions.len());
    assert_eq!(mesh.uv0.len(), mesh.positions.len());
    assert!(mesh.tangents.is_empty() && mesh.colors.is_empty());
    assert!(faces_agree_with_normals(&mesh));
}

#[test]
fn sources_are_turned_scaled_and_mirrored_into_place() {
    let grid = GridDesc::default();
    let lib = meshes();
    let quarter = Quat::from_axis_angle(Vec3::Y, std::f32::consts::FRAC_PI_2);
    let mut turned = scaled(
        source(&grid, &lib, 1, BOX, at(50.0, 7.0, 60.0)),
        [8.0, 2.0, 12.0],
    );
    turned.rotation = quarter;
    let built = build(
        &grid,
        std::slice::from_ref(&turned),
        &HlodSettings::default(),
    );
    let parent = cell(1, 256, 256);
    // A 16 x 4 x 24 box turned a quarter about Y is 24 along X and 16 along Z.
    let (low, high) = bounds_of(&world_positions(&grid, &built, parent));
    assert!(close(low, [38.0, 5.0, 52.0], 1e-3), "{low:?}");
    assert!(close(high, [62.0, 9.0, 68.0], 1e-3), "{high:?}");
    let mesh = decode_cooked_mesh(&built.proxy(parent).unwrap().mesh).unwrap();
    assert!(faces_agree_with_normals(&mesh));

    // Mirrored: the same box, still facing outwards.
    let mut mirrored = turned;
    mirrored.scale = Vec3::new(-8.0, 2.0, 12.0);
    let built = build(&grid, &[mirrored], &HlodSettings::default());
    let (low, high) = bounds_of(&world_positions(&grid, &built, parent));
    assert!(close(low, [38.0, 5.0, 52.0], 1e-3) && close(high, [62.0, 9.0, 68.0], 1e-3));
    let mesh = decode_cooked_mesh(&built.proxy(parent).unwrap().mesh).unwrap();
    assert_eq!(mesh.triangle_count(), 12);
    assert!(faces_agree_with_normals(&mesh));
    // Each face's normal is still a unit axis: scale did not skew it.
    assert!(mesh.normals.iter().all(|n| {
        let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        (len - 1.0).abs() < 1e-3 && n.iter().filter(|c| c.abs() > 0.5).count() == 1
    }));
}

#[test]
fn a_far_cell_keeps_its_precision() {
    let grid = GridDesc::default();
    let lib = meshes();
    let far = scaled(
        source(&grid, &lib, 1, BOX, at(60_000.25, 12.5, -60_000.5)),
        [4.0, 4.0, 4.0],
    );
    let built = build(&grid, std::slice::from_ref(&far), &HlodSettings::default());
    let parent = far.cell.parent().unwrap();
    let (low, high) = bounds_of(&world_positions(&grid, &built, parent));
    assert_eq!(low, [59_996.25, 8.5, -60_004.5]);
    assert_eq!(high, [60_004.25, 16.5, -59_996.5]);
}

#[test]
fn a_proxy_has_one_submesh_per_material_in_id_order() {
    let grid = GridDesc::default();
    let lib = meshes();
    let mut second = source(&grid, &lib, 2, HOUSE, at(60.0, 0.0, 20.0));
    // Its walls are the first house's roof material, and its roof has no material.
    second.materials = vec![ROOF];
    let sources = [source(&grid, &lib, 1, HOUSE, at(10.0, 0.0, 20.0)), second];
    let built = build(&grid, &sources, &HlodSettings::default());
    let proxy = built.proxy(cell(1, 256, 256)).unwrap();
    assert_eq!(proxy.desc.materials, [AssetId::NONE, ROOF, WALLS]);
    let mesh = decode_cooked_mesh(&proxy.mesh).unwrap();
    let triangles: Vec<(Option<u32>, u32)> = mesh
        .submeshes
        .iter()
        .map(|s| (s.material, s.index_count / 3))
        .collect();
    // The default material draws the second roof; ROOF the first roof and the second walls;
    // WALLS the first walls.
    assert_eq!(triangles, [(Some(0), 2), (Some(1), 12), (Some(2), 10)]);
    // The second roof is the highest face of the house at x = 60.
    let roof = mesh.submeshes[0];
    let range = roof.first_index as usize..(roof.first_index + roof.index_count) as usize;
    assert!(mesh.indices[range].iter().all(|i| {
        let p = mesh.positions[*i as usize];
        p[1] == 10.0 && (p[0] + 128.0 - 60.0).abs() <= 5.0
    }));
}

#[test]
fn a_proxy_stays_within_its_triangle_budget() {
    let grid = GridDesc::default();
    let lib = meshes();
    let mut sources = Vec::new();
    for i in 0..16u64 {
        let (x, z) = ((i % 4) as f64 * 60.0 + 20.0, (i / 4) as f64 * 60.0 + 20.0);
        sources.push(source(&grid, &lib, i + 1, SPHERE, at(x, 8.0, z)));
    }
    let per_sphere = decode_cooked_mesh(&lib[&SPHERE]).unwrap().triangle_count() as u32;
    assert_eq!(per_sphere, 2 * 24 * 48);
    let settings = HlodSettings {
        max_triangles: 500,
        ..HlodSettings::default()
    };
    let built = build(&grid, &sources, &settings);
    let parent = cell(1, 256, 256);
    let proxy = built.proxy(parent).unwrap();
    assert_eq!(proxy.stats.triangles_in, 16 * per_sphere);
    assert!(
        proxy.desc.triangle_count <= 500,
        "{}",
        proxy.desc.triangle_count
    );
    assert!(
        proxy.desc.triangle_count >= 100,
        "{}",
        proxy.desc.triangle_count
    );
    assert_eq!(proxy.stats.triangles_out, proxy.desc.triangle_count);
    assert!(proxy.desc.error_m > 0.0);
    // What is left still spans the field of spheres, and no vertex left it.
    let (low, high) = bounds_of(&world_positions(&grid, &built, parent));
    assert!(low[0] >= 12.0 - 1e-3 && high[0] <= 208.0 + 1e-3);
    assert!(high[0] - low[0] > 150.0 && high[2] - low[2] > 150.0);
    // Every level above holds the same budget, and its error is at least its child's.
    let mut below = proxy;
    let mut up = parent.parent();
    let mut levels = 1;
    while let Some(cell) = up.filter(|c| grid.contains_cell(*c)) {
        let proxy = built.proxy(cell).unwrap();
        assert!(proxy.desc.triangle_count <= 500);
        assert!(proxy.desc.triangle_count > 0);
        assert!(proxy.desc.error_m >= below.desc.error_m);
        assert_eq!(proxy.desc.source_count, 16);
        assert_eq!(proxy.stats.child_proxies, 1);
        below = proxy;
        up = cell.parent();
        levels += 1;
    }
    assert_eq!(levels, 7);
    assert_eq!(built.proxies.len(), 7);
    // The default budget.
    let built = build(&grid, &sources, &HlodSettings::default());
    assert!(built
        .proxies
        .iter()
        .all(|p| p.desc.triangle_count <= 20_000));
    assert!(built.proxy(parent).unwrap().desc.triangle_count > 19_000);
}

#[test]
fn objects_too_small_for_a_level_are_left_out() {
    let grid = GridDesc::default();
    let lib = meshes();
    // At level 1 the cell is 256 m and the default floor is 1/128 of it: 2 m.
    let small = scaled(source(&grid, &lib, 1, BOX, at(10.0, 0.0, 10.0)), [0.9; 3]);
    let big = scaled(source(&grid, &lib, 2, BOX, at(30.0, 0.0, 10.0)), [1.0; 3]);
    let built = build(&grid, &[small.clone(), big], &HlodSettings::default());
    let proxy = built.proxy(cell(1, 256, 256)).unwrap();
    assert_eq!(proxy.desc.source_count, 1);
    assert_eq!(proxy.stats.skipped_small, 1);
    assert_eq!(proxy.desc.triangle_count, 12);
    assert_eq!(proxy.desc.bounds_min[0], 29.0 - 128.0);
    // Nothing but small objects: no proxy at any level.
    let built = build(
        &grid,
        std::slice::from_ref(&small),
        &HlodSettings::default(),
    );
    assert!(built.proxies.is_empty());
    // With no floor it is kept.
    let keep_all = HlodSettings {
        min_size_ratio: 0.0,
        ..HlodSettings::default()
    };
    let built = build(&grid, &[small], &keep_all);
    assert_eq!(built.proxies.len(), 7);
    // An object placed in a level 1 cell is measured against the level 2 cell above it: 4 m.
    let mut wide = scaled(source(&grid, &lib, 3, BOX, at(10.0, 0.0, 10.0)), [1.5; 3]);
    wide.cell = cell(1, 256, 256);
    let built = build(&grid, std::slice::from_ref(&wide), &HlodSettings::default());
    assert!(built.proxies.is_empty());
    wide.scale = Vec3::new(2.0, 2.0, 2.0);
    let built = build(&grid, &[wide], &HlodSettings::default());
    assert_eq!(built.proxies[0].cell, cell(2, 128, 128));
}

/// A seeded town: houses in leaf cells over a few square kilometres, a few objects placed in
/// larger cells, one at the top of the grid.
fn town(
    grid: &GridDesc,
    lib: &BTreeMap<AssetId, Vec<u8>>,
    seed: u64,
    count: u64,
) -> Vec<HlodSource> {
    let mut rng = Rng::stream(seed, StreamId(8));
    let mut sources = Vec::new();
    for guid in 1..=count {
        let x = f64::from(rng.f32()) * 3000.0 - 1500.0;
        let z = f64::from(rng.f32()) * 3000.0 - 1500.0;
        let mesh = [HOUSE, BOX, SPHERE][rng.range_u32(0..3) as usize];
        let mut placed = source(grid, lib, guid, mesh, at(x, f64::from(rng.f32()) * 20.0, z));
        placed.rotation = Quat::from_axis_angle(Vec3::Y, rng.f32() * 6.0);
        let size = 2.0 + rng.f32() * 3.0;
        placed.scale = Vec3::new(size, size * (0.5 + rng.f32()), size);
        // One in eight sits in a larger cell, as a wide object would.
        if rng.range_u32(0..8) == 0 {
            let level = rng.range_u32(1..8) as u8;
            placed.cell = CellId::from_world(placed.position, level, grid);
        }
        sources.push(placed);
    }
    sources
}

fn is_ancestor(ancestor: CellId, mut cell: CellId) -> bool {
    while let Some(parent) = cell.parent() {
        if parent == ancestor {
            return true;
        }
        cell = parent;
    }
    false
}

#[test]
fn every_cell_above_an_object_gets_a_proxy_of_everything_below_it() {
    let grid = GridDesc::default();
    let lib = meshes();
    let sources = town(&grid, &lib, 0x70_77_6E, 300);
    assert!(sources.iter().any(|s| s.cell.level() == 7));
    assert!(sources.iter().any(|s| s.cell.level() == 3));
    let settings = HlodSettings {
        min_size_ratio: 0.0,
        ..HlodSettings::default()
    };
    let built = build(&grid, &sources, &settings);
    // The cells with a proxy are the ancestors of the cells with an object.
    let mut expected = BTreeSet::new();
    for source in &sources {
        let mut up = source.cell.parent();
        while let Some(cell) = up.filter(|c| grid.contains_cell(*c)) {
            expected.insert(cell);
            up = cell.parent();
        }
    }
    let got: BTreeSet<CellId> = built.proxies.iter().map(|p| p.cell).collect();
    assert_eq!(got, expected);
    assert_eq!(got.len(), built.proxies.len());
    assert!(got.iter().all(|c| c.level() >= 1));
    // In manifest order.
    assert!(built
        .proxies
        .windows(2)
        .all(|w| w[0].cell.morton_key() < w[1].cell.morton_key()));
    for proxy in &built.proxies {
        // Each stands for every object in a cell below it, and no other.
        let below = sources
            .iter()
            .filter(|s| is_ancestor(proxy.cell, s.cell))
            .count() as u32;
        assert_eq!(proxy.desc.source_count, below, "{}", proxy.cell);
        let direct = sources
            .iter()
            .filter(|s| s.cell.parent() == Some(proxy.cell))
            .count() as u32;
        assert_eq!(proxy.stats.direct_sources, direct);
        let children = proxy.cell.children().filter(|c| got.contains(c)).count() as u32;
        assert_eq!(proxy.stats.child_proxies, children);
        // Its ids are the world's sub-assets, and its descriptor reads back.
        assert_eq!(
            (proxy.mesh_id, proxy.desc_id),
            hlod_asset_ids(WORLD, proxy.cell)
        );
        assert_ne!(proxy.mesh_id, proxy.desc_id);
        assert_eq!(HlodDesc::decode(&proxy.desc_bytes).unwrap(), proxy.desc);
        assert_eq!(proxy.desc.mesh, proxy.mesh_id);
        assert!(proxy.desc.triangle_count <= 20_000);
        // It lies within its cell's loose bounds, given the largest object's reach.
        let reach = 40.0 + grid.cell_size_m(proxy.cell.level() - 1) * 0.5;
        let half = grid.cell_size_m(proxy.cell.level()) * 0.5 + reach;
        for axis in [0, 2] {
            assert!(f64::from(proxy.desc.bounds_min[axis]) >= -half);
            assert!(f64::from(proxy.desc.bounds_max[axis]) <= half);
        }
    }
    // One proxy at the top holds the whole town but what is placed at the top.
    let top: Vec<_> = built
        .proxies
        .iter()
        .filter(|p| p.cell.level() == 7)
        .collect();
    assert!(!top.is_empty());
    let at_top = sources.iter().filter(|s| s.cell.level() == 7).count() as u32;
    let total: u32 = top.iter().map(|p| p.desc.source_count).sum();
    assert_eq!(total, 300 - at_top);
}

#[test]
fn the_proxies_do_not_depend_on_the_order_of_the_sources() {
    let grid = GridDesc::default();
    let lib = meshes();
    let mut sources = town(&grid, &lib, 0x0D_E7, 120);
    // A budget small enough that the simplifier runs at every level.
    let settings = HlodSettings {
        max_triangles: 300,
        ..HlodSettings::default()
    };
    let expected = build(&grid, &sources, &settings);
    assert!(expected.proxies.iter().any(|p| p.stats.triangles_in > 300));
    let mut rng = Rng::stream(0x5A_FE, StreamId(3));
    for _ in 0..12 {
        for i in (1..sources.len()).rev() {
            sources.swap(i, rng.range_u32(0..i as u32 + 1) as usize);
        }
        assert_eq!(build(&grid, &sources, &settings), expected);
    }
    sources.reverse();
    assert_eq!(build(&grid, &sources, &settings), expected);
}

#[test]
fn proxies_are_listed_in_the_manifest_as_hlod_payloads() {
    let grid = GridDesc::default();
    let lib = meshes();
    let sources = town(&grid, &lib, 0x3A_41, 60);
    let built = build(&grid, &sources, &HlodSettings::default());
    assert!(!built.proxies.is_empty());
    let mut builder = ManifestBuilder::new(grid);
    built.add_to_manifest(&mut builder);
    let manifest = WorldManifest::open(builder.finish().unwrap()).unwrap();
    assert_eq!(manifest.cell_count() as usize, built.proxies.len());
    assert_eq!(manifest.payload_count() as usize, built.proxies.len() * 2);
    let kinds: Vec<u64> = manifest.kinds().collect();
    assert!(kinds.contains(&HLOD_MESH_KIND) && kinds.contains(&HLOD_DESC_KIND));
    for proxy in &built.proxies {
        let record = manifest.find(proxy.cell).unwrap();
        let payloads: Vec<_> = manifest.payloads(&record).collect();
        let mesh = payloads.iter().find(|p| p.kind == HLOD_MESH_KIND).unwrap();
        assert_eq!(mesh.asset, proxy.mesh_id);
        assert_eq!(mesh.stored_bytes as usize, proxy.mesh.len());
        assert_eq!(mesh.layer, None);
        let desc = payloads.iter().find(|p| p.kind == HLOD_DESC_KIND).unwrap();
        assert_eq!(desc.asset, proxy.desc_id);
        assert_eq!(desc.stored_bytes as usize, proxy.desc_bytes.len());
        let deps: Vec<AssetId> = manifest.dependencies(&record).collect();
        let materials: Vec<AssetId> = proxy
            .desc
            .materials
            .iter()
            .copied()
            .filter(|m| *m != AssetId::NONE)
            .collect();
        assert_eq!(deps, materials);
        assert_eq!(
            (record.min_y, record.max_y),
            (proxy.desc.bounds_min[1], proxy.desc.bounds_max[1])
        );
    }
    // Cooking the manifest again gives the same bytes.
    let mut again = ManifestBuilder::new(grid);
    build(&grid, &sources, &HlodSettings::default()).add_to_manifest(&mut again);
    assert_eq!(again.finish().unwrap(), manifest.as_bytes());
}

#[test]
fn bad_sources_and_settings_are_refused_with_the_object_named() {
    let grid = GridDesc::default();
    let lib = meshes();
    let good = source(&grid, &lib, 9, HOUSE, at(10.0, 0.0, 20.0));
    let run = |sources: &[HlodSource]| {
        build_hlod(&grid, WORLD, sources, &lib, &HlodSettings::default()).unwrap_err()
    };
    assert_eq!(
        run(&[good.clone(), good.clone()]),
        HlodError::DuplicateGuid(9)
    );
    let mut outside = good.clone();
    outside.cell = cell(9, 0, 0);
    assert_eq!(
        run(&[outside]),
        HlodError::CellOutsideGrid {
            guid: 9,
            cell: cell(9, 0, 0)
        }
    );
    let mut nowhere = good.clone();
    nowhere.position = at(f64::NAN, 0.0, 0.0);
    let mut flat = good.clone();
    flat.scale = Vec3::new(1.0, 0.0, 1.0);
    let mut skewed = good.clone();
    skewed.rotation = Quat {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 2.0,
    };
    for bad in [nowhere, flat, skewed] {
        assert!(matches!(
            run(&[bad]),
            HlodError::BadTransform { guid: 9, .. }
        ));
    }
    let mut missing = good.clone();
    missing.mesh = AssetId(4242);
    let err = run(&[missing]);
    assert!(
        matches!(&err, HlodError::Mesh { guid: 9, mesh, reason } if *mesh == AssetId(4242) && reason == "no such mesh"),
        "{err}"
    );
    let mut stale = good.clone();
    stale.mesh_hash = ContentHash::of(b"an older cook");
    assert_eq!(
        run(&[stale]),
        HlodError::StaleMesh {
            guid: 9,
            mesh: HOUSE
        }
    );
    let mut garbage = lib.clone();
    garbage.insert(HOUSE, b"not a mesh".to_vec());
    let err = build_hlod(
        &grid,
        WORLD,
        std::slice::from_ref(&good),
        &garbage,
        &HlodSettings::default(),
    )
    .unwrap_err();
    assert!(matches!(err, HlodError::Mesh { guid: 9, .. }), "{err}");
    for settings in [
        HlodSettings {
            max_triangles: 0,
            ..HlodSettings::default()
        },
        HlodSettings {
            max_error: f32::NAN,
            ..HlodSettings::default()
        },
        HlodSettings {
            min_size_ratio: 2.0,
            ..HlodSettings::default()
        },
    ] {
        let err =
            build_hlod(&grid, WORLD, std::slice::from_ref(&good), &lib, &settings).unwrap_err();
        assert!(matches!(err, HlodError::BadSettings(_)), "{err}");
    }
    // An object at the top of the grid has no cell above it: no proxy, and no error.
    let mut top = good;
    top.cell = cell(7, 4, 4);
    let built = build_hlod(&grid, WORLD, &[top], &lib, &HlodSettings::default()).unwrap();
    assert!(built.proxies.is_empty());
    assert_eq!(
        build_hlod(&grid, WORLD, &[], &lib, &HlodSettings::default()).unwrap(),
        HlodBuild::default()
    );
}

#[test]
fn default_settings_match_the_settings_file() {
    let settings = HlodSettings::default();
    assert_eq!(settings.max_triangles, 20_000);
    assert_eq!(settings.max_error, 0.005);
    assert_eq!(settings.min_size_ratio, 0.0078125);
}
