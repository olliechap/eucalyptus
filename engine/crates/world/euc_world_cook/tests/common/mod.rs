//! What the HLOD tests share: generated meshes and seeded worlds. No game content.

#![allow(dead_code)]

use std::collections::BTreeMap;

use euc_asset_db::{AssetId, ContentHash};
use euc_asset_pipeline::cook::encode_material;
use euc_asset_pipeline::ir::{Submesh, TextureRef};
use euc_asset_pipeline::{
    cook_texture, encode_cooked_mesh, optimize_mesh, Compression, CookedTexture, MaterialIr,
    MeshIr, Pixels, TextureIr, TextureUsage,
};
use euc_math::{DVec3, Quat, Rng, StreamId, Vec3, WorldPos};
use euc_world::{CellId, GridDesc};
use euc_world_cook::{HlodMaterialBytes, HlodSource};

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
        material_hashes: Vec::new(),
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

// --- WPART-16: generated materials and textures for the atlas bake. No game content. ---

pub const WALL_PAINT: AssetId = AssetId(910);
pub const CHECKER_ROOF: AssetId = AssetId(911);
pub const CHECKER_TEXTURE: AssetId = AssetId(912);
pub const GLOWING: AssetId = AssetId(913);
pub const ATLAS_HOUSE: AssetId = AssetId(103);

/// The wall colour, as 8-bit sRGB.
pub const WALL_SRGB: [u8; 3] = [180, 120, 90];
/// The checker's two colours, as 8-bit sRGB.
pub const CHECKER_SRGB: [[u8; 3]; 2] = [[230, 220, 200], [40, 60, 110]];

/// The linear value of an 8-bit sRGB value: geometry's sampler table.
pub fn linear(v: u8) -> f32 {
    euc_geometry_build::sample::srgb_table()[usize::from(v)]
}

/// A constant material: `srgb` base colour, the given metallic, roughness and emission.
pub fn constant_material(
    srgb: [u8; 3],
    metallic: f32,
    roughness: f32,
    emissive: [f32; 3],
) -> HlodMaterialBytes {
    let material = MaterialIr {
        name: "constant".into(),
        base_color: [linear(srgb[0]), linear(srgb[1]), linear(srgb[2]), 1.0],
        metallic,
        roughness,
        emissive,
        ..MaterialIr::default()
    };
    HlodMaterialBytes {
        material: encode_material(&material, &[]),
        textures: Vec::new(),
    }
}

/// A material whose base colour is a two-colour checker of 2 x 2 squares over its UV square,
/// stored uncompressed so its colours are exact.
pub fn checker_material() -> HlodMaterialBytes {
    let side = 64u32;
    let mut rgba = Vec::new();
    for y in 0..side {
        for x in 0..side {
            let c = CHECKER_SRGB[((x / 32 + y / 32) % 2) as usize];
            rgba.extend([c[0], c[1], c[2], 255]);
        }
    }
    let texture = TextureIr {
        name: "checker".into(),
        width: side,
        height: side,
        pixels: Pixels::Rgba8(rgba),
        srgb: true,
    };
    let cooked = cook_texture(
        &texture,
        TextureUsage::Color,
        Compression::Uncompressed,
        true,
    )
    .unwrap()
    .encode();
    let material = MaterialIr {
        name: "checker".into(),
        base_color_texture: Some(TextureRef {
            texture: 0,
            uv_set: 0,
        }),
        metallic: 0.0,
        roughness: 0.5,
        ..MaterialIr::default()
    };
    HlodMaterialBytes {
        material: encode_material(&material, &[CHECKER_TEXTURE]),
        textures: vec![(CHECKER_TEXTURE, cooked)],
    }
}

/// The materials the atlas tests place.
pub fn atlas_materials() -> BTreeMap<AssetId, HlodMaterialBytes> {
    BTreeMap::from([
        (WALL_PAINT, constant_material(WALL_SRGB, 0.0, 0.9, [0.0; 3])),
        (CHECKER_ROOF, checker_material()),
        (
            GLOWING,
            constant_material([200, 200, 60], 0.25, 0.75, [2.0, 1.0, 0.0]),
        ),
    ])
}

/// A house 12 m square and `height` tall standing on its origin: four walls (material 0) and a
/// flat roof (material 1) whose UVs are its x and z over 8 m, so the checker's squares are
/// 4 m wide wherever the house stands on a multiple of 8 m. No floor.
pub fn atlas_house(height: f32) -> MeshIr {
    let mut mesh = box_mesh([6.0, height * 0.5, 6.0], true);
    // Stand it on its origin.
    for p in &mut mesh.positions {
        p[1] += height * 0.5;
    }
    // Drop the floor (the fifth face: indices 24..30) and give the roof its UVs.
    let mut indices = mesh.indices[..24].to_vec();
    indices.extend_from_slice(&mesh.indices[30..]);
    mesh.indices = indices;
    mesh.submeshes[0].index_count = 24;
    mesh.submeshes[1].first_index = 24;
    for (p, uv) in mesh.positions.iter().zip(mesh.uv0.iter_mut()) {
        if p[1] >= height - 1e-4 {
            *uv = [(p[0] + 6.0) / 8.0, (p[2] + 6.0) / 8.0];
        }
    }
    mesh
}

/// An atlas house at `position`, with its hashes.
pub fn atlas_source(
    grid: &GridDesc,
    lib: &BTreeMap<AssetId, Vec<u8>>,
    materials: &BTreeMap<AssetId, HlodMaterialBytes>,
    guid: u64,
    position: WorldPos,
) -> HlodSource {
    HlodSource {
        materials: vec![WALL_PAINT, CHECKER_ROOF],
        material_hashes: vec![
            materials[&WALL_PAINT].content_hash(),
            materials[&CHECKER_ROOF].content_hash(),
        ],
        ..source(grid, lib, guid, ATLAS_HOUSE, position)
    }
}

/// The meshes every test places, and the atlas house.
pub fn atlas_meshes() -> BTreeMap<AssetId, Vec<u8>> {
    let mut lib = meshes();
    lib.insert(ATLAS_HOUSE, cook(&atlas_house(10.0)));
    lib
}

/// One texel of a proxy's atlas inside a proxy triangle: where it is in the proxy's space,
/// its interpolated normal and its triangle's face normal.
#[derive(Clone, Copy, Debug)]
pub struct AtlasTexel {
    pub x: u32,
    pub y: u32,
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub face: [f32; 3],
    /// The texel's size in metres on this triangle.
    pub size_m: f32,
}

fn unit3(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len > 0.0 {
        v.map(|c| c / len)
    } else {
        v
    }
}

/// Every texel of a `px`-texel atlas whose centre is inside one of `mesh`'s UV triangles, the
/// first triangle that holds it, and how many texels more than one triangle holds strictly
/// inside.
pub fn atlas_texels(mesh: &MeshIr, px: u32) -> (Vec<AtlasTexel>, u32) {
    let mut owner = vec![u32::MAX; (px * px) as usize];
    let mut twice = 0;
    let mut out = Vec::new();
    for (t, tri) in mesh.indices.as_chunks::<3>().0.iter().enumerate() {
        let uv = tri.map(|i| mesh.uv0[i as usize].map(|c| c * px as f32));
        let area2 = (uv[1][0] - uv[0][0]) * (uv[2][1] - uv[0][1])
            - (uv[2][0] - uv[0][0]) * (uv[1][1] - uv[0][1]);
        if area2.abs() < 1e-9 {
            continue;
        }
        let p = tri.map(|i| mesh.positions[i as usize]);
        let n = tri.map(|i| mesh.normals[i as usize]);
        let sub = |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
        let (e1, e2) = (sub(p[1], p[0]), sub(p[2], p[0]));
        let cross = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        let world = 0.5 * (cross[0] * cross[0] + cross[1] * cross[1] + cross[2] * cross[2]).sqrt();
        let size_m = (world / (0.5 * area2.abs())).sqrt();
        let face = unit3(cross);
        let lo = |k: usize| {
            uv.iter()
                .map(|v| v[k])
                .fold(f32::MAX, f32::min)
                .floor()
                .max(0.0) as u32
        };
        let hi =
            |k: usize| (uv.iter().map(|v| v[k]).fold(f32::MIN, f32::max).ceil() as u32).min(px);
        for y in lo(1)..hi(1) {
            for x in lo(0)..hi(0) {
                let c = [x as f32 + 0.5, y as f32 + 0.5];
                let edge = |a: [f32; 2], b: [f32; 2]| {
                    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
                };
                let w0 = edge(uv[1], uv[2]) / area2;
                let w1 = edge(uv[2], uv[0]) / area2;
                let w2 = 1.0 - w0 - w1;
                if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                    continue;
                }
                let at = (y * px + x) as usize;
                if owner[at] != u32::MAX {
                    if w0 > 1e-3 && w1 > 1e-3 && w2 > 1e-3 {
                        twice += 1;
                    }
                    continue;
                }
                owner[at] = t as u32;
                let w = [w0, w1, w2];
                let mix = |v: [[f32; 3]; 3]| -> [f32; 3] {
                    std::array::from_fn(|k| w[0] * v[0][k] + w[1] * v[1][k] + w[2] * v[2][k])
                };
                out.push(AtlasTexel {
                    x,
                    y,
                    position: mix(p),
                    normal: unit3(mix(n)),
                    face,
                    size_m,
                });
            }
        }
    }
    (out, twice)
}

/// A cooked texture's top level as RGBA8.
pub fn top_level(mtex: &[u8]) -> (u32, Vec<u8>) {
    let cooked = CookedTexture::decode(mtex).unwrap();
    (cooked.width, cooked.level_rgba8(0).unwrap())
}
