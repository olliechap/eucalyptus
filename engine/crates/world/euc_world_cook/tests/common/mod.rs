//! What the HLOD tests share: generated meshes and seeded worlds. No game content.

#![allow(dead_code)]

use std::collections::BTreeMap;

use euc_asset_db::{AssetId, ContentHash};
use euc_asset_pipeline::ir::Submesh;
use euc_asset_pipeline::{encode_cooked_mesh, optimize_mesh, MeshIr};
use euc_math::{DVec3, Quat, Rng, StreamId, Vec3, WorldPos};
use euc_world::{CellId, GridDesc};
use euc_world_cook::HlodSource;

pub const WORLD: AssetId = AssetId(0xE0C4_1157);
pub const BOX: AssetId = AssetId(100);
pub const HOUSE: AssetId = AssetId(101);
pub const SPHERE: AssetId = AssetId(102);
pub const WALLS: AssetId = AssetId(900);
pub const ROOF: AssetId = AssetId(500);

/// A box of the given half extents about its origin, a vertex per face corner. With `roof`,
/// its top face is a second submesh with material index 1.
pub fn box_mesh(half: [f32; 3], roof: bool) -> MeshIr {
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
pub fn sphere_mesh(radius: f32, rings: u32) -> MeshIr {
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

pub fn cook(mesh: &MeshIr) -> Vec<u8> {
    encode_cooked_mesh(&optimize_mesh(mesh).unwrap().0).unwrap()
}

/// The cooked meshes every test places.
pub fn meshes() -> BTreeMap<AssetId, Vec<u8>> {
    BTreeMap::from([
        (BOX, cook(&box_mesh([1.0, 1.0, 1.0], false))),
        (HOUSE, cook(&box_mesh([5.0, 10.0, 5.0], true))),
        (SPHERE, cook(&sphere_mesh(8.0, 24))),
    ])
}

pub fn at(x: f64, y: f64, z: f64) -> WorldPos {
    WorldPos(DVec3::new(x, y, z))
}

/// An object of `mesh` at `position`, in the level 0 cell that holds it.
pub fn source(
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
        impostor: None,
    }
}

pub fn scaled(mut source: HlodSource, scale: [f32; 3]) -> HlodSource {
    source.scale = Vec3::new(scale[0], scale[1], scale[2]);
    source
}

pub fn cell(level: u8, x: u32, y: u32) -> CellId {
    CellId::new(level, x, y, 0).unwrap()
}

/// A seeded town: houses in leaf cells over a few square kilometres, a few objects placed in
/// larger cells, one at the top of the grid.
pub fn town(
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

pub fn is_ancestor(ancestor: CellId, mut cell: CellId) -> bool {
    while let Some(parent) = cell.parent() {
        if parent == ancestor {
            return true;
        }
        cell = parent;
    }
    false
}
