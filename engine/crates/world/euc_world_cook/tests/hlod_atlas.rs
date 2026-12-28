//! WPART-16's gates: a proxy with a mesh can carry a material atlas baked on the CPU from
//! what it stands for, whose texels match the materials they were baked from, at every level,
//! and the same bytes for any source order and worker count. Generated houses only.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use euc_asset_db::{AssetId, ContentHash};
use euc_asset_pipeline::{decode_cooked_mesh, MeshIr};
use euc_ddc::{DerivedDataCache, StepRunner};
use euc_world::{
    hlod_origin, CellId, GridDesc, HlodAtlas, WorldManifest, HLOD_ATLAS_KIND, HLOD_MESH_KIND,
};
use euc_world_cook::{
    build_hlod, hlod_atlas_id, HlodBuild, HlodCooker, HlodError, HlodMaterialBytes, HlodMaterials,
    HlodProxy, HlodSettings, HlodSource, ManifestBuilder, NoHlodMaterials,
};

mod common;
use common::*;

/// A grid of three levels: leaves of 128 m, level 1 of 256 m, level 2 of 512 m at the top.
fn small_grid() -> GridDesc {
    GridDesc::new(128.0, 3, 6, 64.0).unwrap()
}

fn atlas(px: u16) -> HlodSettings {
    HlodSettings {
        atlas_px: px,
        ..HlodSettings::default()
    }
}

/// The materials, counting reads.
struct Counted {
    materials: BTreeMap<AssetId, HlodMaterialBytes>,
    reads: AtomicU32,
}

impl HlodMaterials for Counted {
    fn cooked_material(&self, id: AssetId) -> Result<HlodMaterialBytes, String> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        self.materials.cooked_material(id)
    }
}

/// Houses on a 32 m spacing, each on a multiple of 8 m: `rows` x `rows` from `(x0, z0)`.
fn houses(
    grid: &GridDesc,
    lib: &BTreeMap<AssetId, Vec<u8>>,
    materials: &BTreeMap<AssetId, HlodMaterialBytes>,
    first_guid: u64,
    (x0, z0): (f64, f64),
    rows: u32,
) -> Vec<HlodSource> {
    let mut out = Vec::new();
    for j in 0..rows {
        for i in 0..rows {
            let guid = first_guid + u64::from(j * rows + i);
            let position = at(x0 + 32.0 * f64::from(i), 0.0, z0 + 32.0 * f64::from(j));
            out.push(atlas_source(grid, lib, materials, guid, position));
        }
    }
    out
}

fn proxy_mesh(proxy: &HlodProxy) -> MeshIr {
    decode_cooked_mesh(&proxy.mesh).unwrap()
}

fn parsed(proxy: &HlodProxy) -> HlodAtlas<'_> {
    HlodAtlas::parse(&proxy.atlas).unwrap()
}

/// The share of `texels` within `tolerance` of the colour `expect` gives each, over those
/// `expect` gives one for: `(matching, counted)`.
fn agreement(
    rgba: &[u8],
    px: u32,
    texels: &[AtlasTexel],
    tolerance: u8,
    expect: &dyn Fn(&AtlasTexel) -> Option<[u8; 3]>,
) -> (u32, u32) {
    let (mut good, mut counted) = (0, 0);
    for texel in texels {
        let Some(want) = expect(texel) else {
            continue;
        };
        counted += 1;
        let at = ((texel.y * px + texel.x) * 4) as usize;
        let got = &rgba[at..at + 3];
        if (0..3).all(|k| got[k].abs_diff(want[k]) <= tolerance) {
            good += 1;
        }
    }
    (good, counted)
}

/// The colour a wall texel should have: walls are the faces whose normal is level.
fn wall(texel: &AtlasTexel) -> Option<[u8; 3]> {
    (texel.face[1].abs() < 0.3).then_some(WALL_SRGB)
}

/// The colour a roof texel should have, from where it is in the world, when it is a texel clear
/// of a checker square's edge and of the roof's edge; the houses stand on multiples of 8 m.
fn roof(origin: [f64; 3], height: f32) -> impl Fn(&AtlasTexel) -> Option<[u8; 3]> {
    move |texel: &AtlasTexel| {
        if texel.face[1] < 0.7 || (texel.position[1] - height).abs() > 0.5 {
            return None;
        }
        let world = [
            f64::from(texel.position[0]) + origin[0],
            f64::from(texel.position[2]) + origin[2],
        ];
        // Within the house: 6 m either side of its centre on the 32 m spacing.
        let local = world.map(|w| (w + 6.0).rem_euclid(32.0));
        let clear = f64::from(texel.size_m) * 1.5;
        if local.iter().any(|l| *l < clear || *l > 12.0 - clear) {
            return None;
        }
        let square = local.map(|l| l / 4.0);
        if square.iter().any(|s| (s - s.round()).abs() * 4.0 < clear) {
            return None;
        }
        let parity = (square[0].floor() as i64 + square[1].floor() as i64).rem_euclid(2);
        Some(CHECKER_SRGB[parity as usize])
    }
}

fn origin_of(grid: &GridDesc, cell: CellId) -> [f64; 3] {
    let o = hlod_origin(cell, grid).0;
    [o.x, o.y, o.z]
}

#[test]
fn an_atlas_proxy_is_one_submesh_with_its_charts_inside_the_square() {
    let grid = small_grid();
    let (lib, materials) = (atlas_meshes(), atlas_materials());
    let sources = houses(&grid, &lib, &materials, 1, (8.0, 8.0), 2);
    let built = build_hlod(&grid, WORLD, &sources, &lib, &materials, &atlas(128)).unwrap();
    let l1 = CellId::from_world(at(8.0, 0.0, 8.0), 1, &grid);
    let proxy = built.proxy(l1).unwrap();
    assert!(proxy.desc.materials.is_empty());
    assert_eq!(proxy.desc.atlas, hlod_atlas_id(WORLD, l1));
    assert_eq!(proxy.atlas_id, proxy.desc.atlas);
    assert_eq!(proxy.desc.atlas_px, 128);
    assert!(proxy.stats.charts >= 5, "{:?}", proxy.stats);
    assert!(proxy.stats.texels_baked > 0);
    let mesh = proxy_mesh(proxy);
    assert_eq!(mesh.submeshes.len(), 1);
    assert_eq!(mesh.submeshes[0].index_count as usize, mesh.indices.len());
    assert_eq!(mesh.uv0.len(), mesh.positions.len());
    assert!(mesh.uv0.iter().flatten().all(|v| (0.0..=1.0).contains(v)));
    let (texels, twice) = atlas_texels(&mesh, 128);
    assert_eq!(twice, 0, "no texel is claimed twice");
    assert!(texels.len() > 128 * 128 / 4, "{}", texels.len());
    let parsed = parsed(proxy);
    assert_eq!(parsed.px, 128);
    assert!(parsed.emissive.is_none());
    assert_eq!(top_level(parsed.albedo).0, 128);
    // The manifest lists the atlas, and no material.
    let mut builder = ManifestBuilder::new(grid);
    built.add_to_manifest(&mut builder);
    let manifest = WorldManifest::open(builder.finish().unwrap()).unwrap();
    let record = manifest.find(l1).unwrap();
    let kinds: Vec<u64> = manifest.payloads(&record).map(|p| p.kind).collect();
    assert!(kinds.contains(&HLOD_ATLAS_KIND) && kinds.contains(&HLOD_MESH_KIND));
    assert!(!manifest
        .dependencies(&record)
        .any(|d| d == WALL_PAINT || d == CHECKER_ROOF));
}

/// The gate: the atlas is the materials it was baked from, where the proxy's surface is.
#[test]
fn the_atlas_matches_the_materials_it_was_baked_from() {
    let grid = small_grid();
    let (lib, materials) = (atlas_meshes(), atlas_materials());
    // Two level 1 cells of houses under one level 2 cell.
    let mut sources = houses(&grid, &lib, &materials, 1, (8.0, 8.0), 3);
    sources.extend(houses(&grid, &lib, &materials, 100, (264.0, 8.0), 3));
    let built = build_hlod(&grid, WORLD, &sources, &lib, &materials, &atlas(256)).unwrap();
    let check = |cell: CellId, wall_tolerance: u8, wall_share: f64, roof_share: Option<f64>| {
        let proxy = built.proxy(cell).unwrap();
        let mesh = proxy_mesh(proxy);
        let (texels, _) = atlas_texels(&mesh, 256);
        let (_, albedo) = top_level(parsed(proxy).albedo);
        let (good, counted) = agreement(&albedo, 256, &texels, wall_tolerance, &wall);
        let share = f64::from(good) / f64::from(counted.max(1));
        assert!(counted > 1000, "{cell}: {counted} wall texels");
        assert!(
            share >= wall_share,
            "{cell}: {share} of {counted} wall texels"
        );
        if let Some(roof_share) = roof_share {
            let (good, counted) = agreement(
                &albedo,
                256,
                &texels,
                12,
                &roof(origin_of(&grid, cell), 10.0),
            );
            let share = f64::from(good) / f64::from(counted.max(1));
            assert!(counted > 300, "{cell}: {counted} roof texels");
            assert!(
                share >= roof_share,
                "{cell}: {share} of {counted} roof texels"
            );
        }
        share
    };
    for x0 in [8.0, 264.0] {
        check(
            CellId::from_world(at(x0, 0.0, 8.0), 1, &grid),
            6,
            0.98,
            Some(0.90),
        );
    }
    check(
        CellId::from_world(at(8.0, 0.0, 8.0), 2, &grid),
        10,
        0.95,
        None,
    );
}

#[test]
fn a_level_2_atlas_is_baked_from_its_childrens_atlases() {
    let grid = small_grid();
    let lib = atlas_meshes();
    let materials = Counted {
        materials: atlas_materials(),
        reads: AtomicU32::new(0),
    };
    let mut sources = houses(&grid, &lib, &materials.materials, 1, (8.0, 8.0), 2);
    sources.extend(houses(
        &grid,
        &lib,
        &materials.materials,
        100,
        (264.0, 8.0),
        2,
    ));
    let built = build_hlod(&grid, WORLD, &sources, &lib, &materials, &atlas(128)).unwrap();
    let level_1 = built.proxies.iter().filter(|p| p.cell.level() == 1).count() as u32;
    assert_eq!(level_1, 2);
    // Each level 1 proxy read its two materials once; the level 2 proxy read none.
    assert_eq!(materials.reads.load(Ordering::Relaxed), 2 * level_1);
    let top = built
        .proxy(CellId::from_world(at(8.0, 0.0, 8.0), 2, &grid))
        .unwrap();
    assert_eq!(top.stats.child_proxies, 2);
    assert_eq!(top.stats.direct_sources, 0);
    assert!(top.stats.texels_baked > 0);
    // And it bakes the same without any material to read.
    let again = build_hlod(&grid, WORLD, &sources, &lib, &materials, &atlas(128)).unwrap();
    assert_eq!(again, built);
}

#[test]
fn the_normal_atlas_keeps_the_shape_the_simplifier_took_away() {
    let grid = small_grid();
    let mut lib = atlas_meshes();
    let ball = sphere_mesh(20.0, 35);
    assert!(ball.triangle_count() >= 4800, "{}", ball.triangle_count());
    lib.insert(SPHERE, cook(&ball));
    let materials = atlas_materials();
    let centre = at(64.0, 30.0, 64.0);
    let sources = [HlodSource {
        materials: vec![WALL_PAINT],
        material_hashes: vec![materials[&WALL_PAINT].content_hash()],
        ..source(&grid, &lib, 1, SPHERE, centre)
    }];
    let settings = HlodSettings {
        max_triangles: 200,
        ..atlas(128)
    };
    let built = build_hlod(&grid, WORLD, &sources, &lib, &materials, &settings).unwrap();
    let cell = CellId::from_world(centre, 1, &grid);
    let proxy = built.proxy(cell).unwrap();
    assert!(proxy.desc.triangle_count <= 200);
    assert!(
        proxy.desc.triangle_count >= 100,
        "{}",
        proxy.desc.triangle_count
    );
    let mesh = proxy_mesh(proxy);
    let (texels, _) = atlas_texels(&mesh, 128);
    let (_, normals) = top_level(parsed(proxy).normal);
    let origin = origin_of(&grid, cell);
    let c = [
        (centre.0.x - origin[0]) as f32,
        (centre.0.y - origin[1]) as f32,
        (centre.0.z - origin[2]) as f32,
    ];
    let angle = |a: [f32; 3], b: [f32; 3]| {
        let d = (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]).clamp(-1.0, 1.0);
        f64::from(d.acos().to_degrees())
    };
    let unit = |v: [f32; 3]| {
        let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        v.map(|x| x / l)
    };
    let (mut atlas_sum, mut face_sum) = (0.0f64, 0.0f64);
    for texel in &texels {
        let radial = unit([
            texel.position[0] - c[0],
            texel.position[1] - c[1],
            texel.position[2] - c[2],
        ]);
        let at = ((texel.y * 128 + texel.x) * 4) as usize;
        let baked = unit([0, 1, 2].map(|k| f32::from(normals[at + k]) / 255.0 * 2.0 - 1.0));
        atlas_sum += angle(baked, radial);
        face_sum += angle(texel.face, radial);
    }
    let count = texels.len() as f64;
    let (atlas_mean, face_mean) = (atlas_sum / count, face_sum / count);
    assert!(atlas_mean <= 3.0, "atlas {atlas_mean}°, faces {face_mean}°");
    assert!(
        atlas_mean <= face_mean * 0.5,
        "atlas {atlas_mean}°, faces {face_mean}°"
    );
}

/// A flat 32 m square of `n` x `n` quads facing up, its left half material 0 and its right
/// half material 1, sharing the vertices down the middle.
fn two_material_floor(n: u32) -> MeshIr {
    let mut mesh = MeshIr {
        name: "floor".into(),
        ..MeshIr::default()
    };
    for j in 0..=n {
        for i in 0..=n {
            mesh.positions.push([
                32.0 * i as f32 / n as f32 - 16.0,
                0.0,
                32.0 * j as f32 / n as f32 - 16.0,
            ]);
            mesh.normals.push([0.0, 1.0, 0.0]);
            mesh.uv0.push([i as f32 / n as f32, j as f32 / n as f32]);
        }
    }
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for j in 0..n {
        for i in 0..n {
            let a = j * (n + 1) + i;
            let quad = [a, a + n + 1, a + n + 2, a, a + n + 2, a + 1];
            if i < n / 2 { &mut left } else { &mut right }.extend(quad);
        }
    }
    let first = left.len() as u32;
    mesh.indices = left;
    mesh.indices.extend(right);
    mesh.submeshes = vec![
        euc_asset_pipeline::ir::Submesh {
            first_index: 0,
            index_count: first,
            material: Some(0),
        },
        euc_asset_pipeline::ir::Submesh {
            first_index: first,
            index_count: mesh.indices.len() as u32 - first,
            material: Some(1),
        },
    ];
    mesh
}

#[test]
fn materials_share_edges_once_the_atlas_is_on() {
    let grid = small_grid();
    let mut lib = atlas_meshes();
    let floor = AssetId(104);
    lib.insert(floor, cook(&two_material_floor(16)));
    let materials = atlas_materials();
    let placed = at(64.0, 0.0, 64.0);
    let sources = [HlodSource {
        materials: vec![WALL_PAINT, GLOWING],
        material_hashes: vec![
            materials[&WALL_PAINT].content_hash(),
            materials[&GLOWING].content_hash(),
        ],
        ..source(&grid, &lib, 1, floor, placed)
    }];
    let cell = CellId::from_world(placed, 1, &grid);
    let tight = |px| HlodSettings {
        max_triangles: 2,
        max_error: 0.01,
        ..atlas(px)
    };
    // Without an atlas each material is cut down on its own to its share of the budget, one
    // triangle each, and the square does not survive as one surface.
    let apart = build_hlod(&grid, WORLD, &sources, &lib, &NoHlodMaterials, &tight(0)).unwrap();
    assert!(apart
        .proxy(cell)
        .is_none_or(|p| proxy_mesh(p).submeshes.len() == 2 && p.desc.triangle_count < 2));
    // With one, the halves weld into one surface the simplifier cuts as a whole: the whole
    // square in two triangles, one submesh, one chart.
    let built = build_hlod(&grid, WORLD, &sources, &lib, &materials, &tight(64)).unwrap();
    let proxy = built.proxy(cell).unwrap();
    let mesh = proxy_mesh(proxy);
    assert_eq!(mesh.submeshes.len(), 1);
    assert_eq!(proxy.desc.triangle_count, 2, "{:?}", proxy.stats);
    assert_eq!(proxy.stats.charts, 1);
    let area: f32 = mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| {
            let p = t.map(|i| mesh.positions[i as usize]);
            0.5 * ((p[1][0] - p[0][0]) * (p[2][2] - p[0][2])
                - (p[2][0] - p[0][0]) * (p[1][2] - p[0][2]))
                .abs()
        })
        .sum();
    assert!((area - 1024.0).abs() < 1.0, "{area}");
    // Both materials are in its atlas: the left half wall paint, the right half glowing.
    let (texels, _) = atlas_texels(&mesh, 64);
    let (_, albedo) = top_level(parsed(proxy).albedo);
    let origin = origin_of(&grid, cell);
    let side = |texel: &AtlasTexel| f64::from(texel.position[0]) + origin[0] - 64.0;
    let (good, counted) = agreement(&albedo, 64, &texels, 6, &|t| {
        let x = side(t);
        if x < -1.5 {
            Some(WALL_SRGB)
        } else if x > 1.5 {
            Some([200, 200, 60])
        } else {
            None
        }
    });
    assert!(
        f64::from(good) >= 0.98 * f64::from(counted),
        "{good} of {counted}"
    );
}

#[test]
fn orm_is_baked_and_emission_only_where_a_source_emits() {
    let grid = small_grid();
    let lib = atlas_meshes();
    let materials = atlas_materials();
    let painted = |guid, x: f64, material: AssetId| HlodSource {
        materials: vec![material, material],
        material_hashes: vec![materials[&material].content_hash(); 2],
        ..source(&grid, &lib, guid, ATLAS_HOUSE, at(x, 0.0, 8.0))
    };
    // No source emits: no emissive texture, a scale of 0.
    let cell = CellId::from_world(at(8.0, 0.0, 8.0), 1, &grid);
    let plain = build_hlod(
        &grid,
        WORLD,
        &[painted(1, 8.0, WALL_PAINT)],
        &lib,
        &materials,
        &atlas(64),
    )
    .unwrap();
    let proxy = plain.proxy(cell).unwrap();
    assert!(parsed(proxy).emissive.is_none());
    assert_eq!(proxy.desc.emissive_scale, 0.0);

    // One house paints, one glows.
    let sources = [painted(1, 8.0, WALL_PAINT), painted(2, 72.0, GLOWING)];
    let built = build_hlod(&grid, WORLD, &sources, &lib, &materials, &atlas(128)).unwrap();
    let proxy = built.proxy(cell).unwrap();
    let parsed = parsed(proxy);
    let scale = proxy.desc.emissive_scale;
    assert!((scale - 2.0).abs() < 0.05, "{scale}");
    let (_, emissive) = top_level(parsed.emissive.unwrap());
    let (_, orm) = top_level(parsed.orm);
    let (texels, _) = atlas_texels(&proxy_mesh(proxy), 128);
    let origin = origin_of(&grid, cell);
    let (mut checked, mut wrong) = ([0u32; 2], [0u32; 2]);
    for texel in &texels {
        let x = f64::from(texel.position[0]) + origin[0];
        // Clear of each house's edges.
        let glowing = if (3.0..13.0).contains(&x) {
            false
        } else if (67.0..77.0).contains(&x) {
            true
        } else {
            continue;
        };
        let at = ((texel.y * 128 + texel.x) * 4) as usize;
        let e = [0, 1, 2].map(|k| linear(emissive[at + k]) * scale);
        let o = [0, 1, 2].map(|k| f32::from(orm[at + k]) / 255.0);
        let (want_e, want_o) = if glowing {
            ([2.0, 1.0, 0.0], [1.0, 0.75, 0.25])
        } else {
            ([0.0; 3], [1.0, 0.9, 0.0])
        };
        let i = usize::from(glowing);
        checked[i] += 1;
        let close =
            (0..3).all(|k| (e[k] - want_e[k]).abs() <= 0.08 && (o[k] - want_o[k]).abs() <= 0.03);
        wrong[i] += u32::from(!close);
        // The orm alpha is kept clear for the night mask.
        assert_eq!(orm[at + 3], 0);
    }
    for i in 0..2 {
        assert!(checked[i] > 200, "{checked:?}");
        assert!(wrong[i] * 50 <= checked[i], "{wrong:?} of {checked:?}");
    }
}

#[test]
fn atlas_px_zero_builds_todays_proxies() {
    let grid = GridDesc::default();
    let lib = meshes();
    let sources = town(&grid, &lib, 0xA7_1A5, 60);
    let none = build_hlod(
        &grid,
        WORLD,
        &sources,
        &lib,
        &NoHlodMaterials,
        &HlodSettings::default(),
    )
    .unwrap();
    // The materials are not read and the hashes not checked: wrong ones change nothing.
    let mut hashed = sources.clone();
    for source in &mut hashed {
        source.material_hashes = vec![ContentHash([7; 32]); 5];
    }
    let with = build_hlod(
        &grid,
        WORLD,
        &hashed,
        &lib,
        &atlas_materials(),
        &HlodSettings::default(),
    )
    .unwrap();
    assert_eq!(with, none);
    for proxy in &none.proxies {
        assert!(proxy.atlas.is_empty());
        assert_eq!(proxy.desc.atlas, AssetId::NONE);
        assert_eq!((proxy.desc.atlas_px, proxy.desc.emissive_scale), (0, 0.0));
        assert_eq!(proxy.stats.charts, 0);
        if !proxy.mesh.is_empty() {
            // One submesh per material, as before WPART-16.
            assert!(!proxy.desc.materials.is_empty());
            assert_eq!(
                proxy_mesh(proxy).submeshes.len(),
                proxy.desc.materials.len()
            );
        }
    }
    let mut builder = ManifestBuilder::new(grid);
    none.add_to_manifest(&mut builder);
    let manifest = WorldManifest::open(builder.finish().unwrap()).unwrap();
    assert!(manifest.cells().all(|record| manifest
        .payloads(&record)
        .all(|p| p.kind != HLOD_ATLAS_KIND)));
}

#[test]
fn atlases_do_not_depend_on_source_order_or_worker_count() {
    let grid = small_grid();
    let (lib, materials) = (atlas_meshes(), atlas_materials());
    let mut sources = houses(&grid, &lib, &materials, 1, (8.0, 8.0), 2);
    sources.extend(houses(&grid, &lib, &materials, 50, (264.0, 136.0), 2));
    let settings = atlas(64);
    let first = build_hlod(&grid, WORLD, &sources, &lib, &materials, &settings).unwrap();
    assert!(first.proxies.iter().all(|p| !p.atlas.is_empty()));
    let mut shuffled = sources.clone();
    shuffled.reverse();
    shuffled.rotate_left(3);
    assert_eq!(
        build_hlod(&grid, WORLD, &shuffled, &lib, &materials, &settings).unwrap(),
        first
    );
    let scratch =
        std::env::temp_dir().join(format!("euc-hlod-atlas-workers-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    for (workers, dir) in [(1, "one"), (4, "four")] {
        let runner = StepRunner::new(Arc::new(
            DerivedDataCache::open(&scratch.join(dir), 1 << 30).unwrap(),
        ));
        let cooker = HlodCooker {
            grid: &grid,
            world: WORLD,
            meshes: &lib,
            materials: &materials,
            settings,
            runner: &runner,
            workers,
        };
        assert_eq!(cooker.cook(&sources).unwrap().build, first);
        assert!(cooker.double_cook(&sources).unwrap().is_empty());
    }
    let _ = std::fs::remove_dir_all(&scratch);
}

#[test]
fn a_material_whose_bytes_changed_is_refused() {
    let grid = small_grid();
    let (lib, mut materials) = (atlas_meshes(), atlas_materials());
    let sources = houses(&grid, &lib, &materials, 1, (8.0, 8.0), 1);
    // The checker was cooked again after the house's hashes were taken.
    materials.get_mut(&CHECKER_ROOF).unwrap().textures[0]
        .1
        .push(0);
    let err = build_hlod(&grid, WORLD, &sources, &lib, &materials, &atlas(64)).unwrap_err();
    assert_eq!(
        err,
        HlodError::StaleMaterial {
            guid: 1,
            material: CHECKER_ROOF
        }
    );
    // A material the cook does not have is refused too.
    materials.remove(&CHECKER_ROOF);
    let err = build_hlod(&grid, WORLD, &sources, &lib, &materials, &atlas(64)).unwrap_err();
    assert!(matches!(err, HlodError::Atlas { .. }), "{err}");
}

#[test]
fn bad_atlas_settings_are_refused() {
    let grid = small_grid();
    for px in [1, 32, 63, 100, 768, 8192, u16::MAX] {
        let err = build_hlod(
            &grid,
            WORLD,
            &[],
            &BTreeMap::new(),
            &NoHlodMaterials,
            &atlas(px),
        )
        .unwrap_err();
        assert!(matches!(err, HlodError::BadSettings(_)), "{px}: {err}");
    }
    for px in [0, 64, 512, 4096] {
        let built = build_hlod(
            &grid,
            WORLD,
            &[],
            &BTreeMap::new(),
            &NoHlodMaterials,
            &atlas(px),
        )
        .unwrap();
        assert_eq!(built, HlodBuild::default());
    }
}

#[test]
fn an_atlas_at_512_is_about_a_megabyte() {
    let grid = small_grid();
    let (lib, materials) = (atlas_meshes(), atlas_materials());
    let painted = |guid, x: f64, material: AssetId| HlodSource {
        materials: vec![material, material],
        material_hashes: vec![materials[&material].content_hash(); 2],
        ..source(&grid, &lib, guid, ATLAS_HOUSE, at(x, 0.0, 8.0))
    };
    let cell = CellId::from_world(at(8.0, 0.0, 8.0), 1, &grid);
    let plain = build_hlod(
        &grid,
        WORLD,
        &[painted(1, 8.0, WALL_PAINT)],
        &lib,
        &materials,
        &atlas(512),
    )
    .unwrap();
    let plain = plain.proxy(cell).unwrap();
    assert!(plain.atlas.len() <= 1_100_000, "{}", plain.atlas.len());
    assert!(plain.atlas.len() >= 1_000_000, "{}", plain.atlas.len());
    let glowing = build_hlod(
        &grid,
        WORLD,
        &[painted(1, 8.0, WALL_PAINT), painted(2, 72.0, GLOWING)],
        &lib,
        &materials,
        &atlas(512),
    )
    .unwrap();
    let glowing = glowing.proxy(cell).unwrap();
    let more = glowing.atlas.len() - plain.atlas.len();
    assert!(more <= 360_000, "{more}");
}

// ----- crowded atlases (WPART-45) -----

/// The colours of [`crowd`]'s boxes, as 8-bit sRGB.
const CROWD_SRGB: [[u8; 3]; 4] = [[200, 60, 50], [60, 170, 80], [70, 90, 200], [220, 200, 90]];

/// The proxy of a level 1 cell with `n` x `n` boxes of five sizes and four colours, its atlas
/// asked for at 256 texels a side: six charts a box.
fn crowd(n: u32) -> HlodProxy {
    let grid = small_grid();
    let lib = meshes();
    let paints: BTreeMap<AssetId, HlodMaterialBytes> = CROWD_SRGB
        .iter()
        .enumerate()
        .map(|(i, srgb)| {
            let paint = constant_material(*srgb, 0.0, 0.9, [0.0; 3]);
            (AssetId(920 + i as u128), paint)
        })
        .collect();
    let spacing = 256.0 / f64::from(n);
    let sources: Vec<HlodSource> = (0..n * n)
        .map(|i| {
            let paint = AssetId(920 + u128::from(crowd_colour(n, i)));
            let position = at(
                (f64::from(i % n) + 0.5) * spacing,
                8.0,
                (f64::from(i / n) + 0.5) * spacing,
            );
            // The largest is near three times the smallest, whose charts are then well under a
            // texel where the largest's are one.
            let size = 1.1 + 0.5 * (i % 5) as f32;
            HlodSource {
                materials: vec![paint],
                material_hashes: vec![paints[&paint].content_hash()],
                ..scaled(
                    source(&grid, &lib, u64::from(i) + 1, BOX, position),
                    [size; 3],
                )
            }
        })
        .collect();
    let built = build_hlod(&grid, WORLD, &sources, &lib, &paints, &atlas(256)).unwrap();
    let cell = CellId::from_world(at(8.0, 0.0, 8.0), 1, &grid);
    built.proxy(cell).unwrap().clone()
}

/// The colour of box `i` of `n` x `n`: no neighbour along a row or a column has the same.
fn crowd_colour(n: u32, i: u32) -> u32 {
    (i % n + 2 * (i / n)) % 4
}

/// The `n` of each crowd, and the side, padding and levels its atlas takes: six charts a box, of
/// 1 + twice the padding texels a side at the least.
const CROWDS: [(u32, u16, u32, usize); 4] = [
    (11, 256, 4, 3),
    (12, 256, 2, 2),
    (22, 256, 1, 1),
    (36, 512, 2, 2),
];

/// The proxy of each of [`CROWDS`], built once for the tests that read them.
fn crowds() -> &'static [HlodProxy; 4] {
    static CROWD: std::sync::OnceLock<[HlodProxy; 4]> = std::sync::OnceLock::new();
    CROWD.get_or_init(|| CROWDS.map(|(n, ..)| crowd(n)))
}

#[test]
fn crowded_charts_take_thinner_padding_then_a_larger_side() {
    for ((n, px, padding, levels), proxy) in CROWDS.into_iter().zip(crowds()) {
        assert_eq!(proxy.stats.charts, 6 * n * n);
        let atlas = parsed(proxy);
        assert_eq!(
            (proxy.desc.atlas_px, atlas.px, proxy.stats.atlas_padding),
            (px, px, padding),
            "{n} x {n}"
        );
        for texture in [atlas.albedo, atlas.normal, atlas.orm] {
            let texture = euc_asset_pipeline::CookedTexture::decode(texture).unwrap();
            assert_eq!(texture.mips.len(), levels, "{n} x {n}");
        }
    }
}

/// However small a chart is, what is drawn there is its own colour and normal.
#[test]
fn every_chart_is_baked() {
    let grid = small_grid();
    for ((n, px, ..), proxy) in CROWDS.into_iter().zip(crowds()) {
        let mesh = proxy_mesh(proxy);
        let (_, albedo) = top_level(parsed(proxy).albedo);
        let (_, normals) = top_level(parsed(proxy).normal);
        let origin = origin_of(&grid, proxy.cell);
        let spacing = 256.0 / f64::from(n);
        // As the renderer filters it: between the four texels round a place.
        let side = i64::from(px);
        let read = |rgba: &[u8], uv: [f32; 2]| -> [f32; 3] {
            let at = uv.map(|c| c * f32::from(px) - 0.5);
            let (x, y) = (at[0].floor(), at[1].floor());
            let (fx, fy) = (at[0] - x, at[1] - y);
            let mut out = [0.0; 3];
            for (dx, dy, w) in [
                (0, 0, (1.0 - fx) * (1.0 - fy)),
                (1, 0, fx * (1.0 - fy)),
                (0, 1, (1.0 - fx) * fy),
                (1, 1, fx * fy),
            ] {
                let (x, y) = (x as i64 + dx, y as i64 + dy);
                let i = (y.clamp(0, side - 1) * side + x.clamp(0, side - 1)) as usize * 4;
                for k in 0..3 {
                    out[k] += w * f32::from(rgba[i + k]);
                }
            }
            out
        };
        let (mut area_sum, mut off, mut error, mut angle) = (0.0f64, 0.0, 0.0, 0.0);
        for tri in mesh.indices.as_chunks::<3>().0 {
            let p = tri.map(|i| mesh.positions[i as usize]);
            let uv = tri.map(|i| mesh.uv0[i as usize]);
            let middle = |k: usize| f64::from((p[0][k] + p[1][k] + p[2][k]) / 3.0) + origin[k];
            let uv = [0, 1].map(|k| (uv[0][k] + uv[1][k] + uv[2][k]) / 3.0);
            let (i, j) = ((middle(0) / spacing) as u32, (middle(2) / spacing) as u32);
            let want = CROWD_SRGB[crowd_colour(n, j * n + i) as usize];
            let (e1, e2) = (
                [0, 1, 2].map(|k| p[1][k] - p[0][k]),
                [0, 1, 2].map(|k| p[2][k] - p[0][k]),
            );
            let cross = [
                e1[1] * e2[2] - e1[2] * e2[1],
                e1[2] * e2[0] - e1[0] * e2[2],
                e1[0] * e2[1] - e1[1] * e2[0],
            ];
            let len = |v: [f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
            let area = f64::from(len(cross)) / 2.0;
            let got = read(&albedo, uv);
            let differs = (0..3).map(|k| f64::from((got[k] - f32::from(want[k])).abs()));
            let differs = differs.sum::<f64>() / 3.0;
            let normal = read(&normals, uv).map(|c| c / 255.0 * 2.0 - 1.0);
            let cos = (0..3).map(|k| normal[k] * cross[k]).sum::<f32>() / len(normal) / len(cross);
            area_sum += area;
            error += area * differs;
            off += if differs > 20.0 { area } else { 0.0 };
            angle += area * f64::from(cos.clamp(-1.0, 1.0).acos().to_degrees());
        }
        let (error, off, angle) = (error / area_sum, off / area_sum, angle / area_sum);
        println!("{n} x {n}: colour {error:.2} of 255, {off:.4} of it far off, normal {angle:.2}");
        assert!(error <= 2.0, "{n} x {n}: colour off by {error} of 255");
        assert!(
            off <= 0.01,
            "{n} x {n}: {off} of the area is another colour"
        );
        assert!(angle <= 2.0, "{n} x {n}: normals off by {angle} degrees");
    }
}
