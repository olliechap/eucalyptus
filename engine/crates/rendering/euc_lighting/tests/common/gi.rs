//! SDF GI for the shared rig's boxes (LGT-42): each block as a GI mesh, its distance field and
//! cards made as the cook's defaults make them (LGT-08's 8 samples a metre along the longest
//! side, at most 64 cells; LGT-29's 16 card texels a metre, each side a power of two in 4..128),
//! from the analytic box instead of a mesh, as `tests/sdf_gi.rs` does.

use euc_lighting::surface_cache::{capture_cards, card_albedo, GiInstance, GiMeshDesc};
use euc_lighting::{CardAxis, LightingHandle, MeshCard, MeshCards, MeshSdf};
use euc_math::Quat;

use super::{at, stored, Block, Setup};

/// The cook's default samples a metre along a mesh's longest side (`r.gi.mesh_sdf_voxels_per_m`).
pub const SDF_VOXELS_PER_M: f32 = 8.0;
/// The cook's default cap on cells along the longest side (`r.gi.mesh_sdf_max_resolution`).
pub const SDF_MAX_RESOLUTION: f32 = 64.0;
/// The cook's default card texels a metre (`r.gi.mesh_card_texels_per_m`).
pub const CARD_TEXELS_PER_M: f32 = 16.0;

/// The GI instance key of block `i`.
pub fn gi_key(i: usize) -> u64 {
    1000 + i as u64
}

/// The field's voxel the cook would choose for a box of half extents `h`.
pub fn cooked_voxel(h: [f32; 3]) -> f32 {
    let longest = 2.0 * h[0].max(h[1]).max(h[2]);
    (1.0 / SDF_VOXELS_PER_M).max(longest / SDF_MAX_RESOLUTION)
}

fn box_mesh(h: [f32; 3]) -> (Vec<[f32; 3]>, Vec<u32>) {
    let p = (0..8)
        .map(|i| {
            [
                if i & 1 == 0 { -h[0] } else { h[0] },
                if i & 2 == 0 { -h[1] } else { h[1] },
                if i & 4 == 0 { -h[2] } else { h[2] },
            ]
        })
        .collect();
    #[rustfmt::skip]
    let idx = vec![
        1, 3, 7, 1, 7, 5,
        0, 4, 6, 0, 6, 2,
        2, 6, 7, 2, 7, 3,
        0, 1, 5, 0, 5, 4,
        4, 5, 7, 4, 7, 6,
        0, 2, 3, 0, 3, 1,
    ];
    (p, idx)
}

fn box_distance(h: [f32; 3], p: [f32; 3]) -> f32 {
    let q = [0, 1, 2].map(|k| p[k].abs() - h[k]);
    let outside = q.map(|v| v.max(0.0));
    (outside[0] * outside[0] + outside[1] * outside[1] + outside[2] * outside[2]).sqrt()
        + q[0].max(q[1]).max(q[2]).min(0.0)
}

/// A box's distance field quantised as LGT-08's step stores one: 8³ bricks overlapping by a
/// sample, a narrow band of four voxels, far bricks as a bound.
pub fn box_sdf(h: [f32; 3], voxel: f32) -> MeshSdf {
    let band = 4.0f32;
    let lo = h.map(|v| -v - (band + 1.0) * voxel);
    let cells = h.map(|v| ((2.0 * v + 2.0 * (band + 1.0) * voxel) / voxel).ceil() as u32);
    let bricks = cells.map(|c| c.div_ceil(7));
    let mut index = Vec::new();
    let mut data = Vec::new();
    for bz in 0..bricks[2] {
        for by in 0..bricks[1] {
            for bx in 0..bricks[0] {
                let b = [bx, by, bz];
                let mut samples = Vec::with_capacity(512);
                let mut near = false;
                for z in 0..8 {
                    for y in 0..8 {
                        for x in 0..8 {
                            let s = [x, y, z];
                            let p = [0, 1, 2].map(|k| lo[k] + (b[k] * 7 + s[k]) as f32 * voxel);
                            let d = box_distance(h, p);
                            near |= d.abs() <= band * voxel;
                            samples.push(((d / (band * voxel)).clamp(-1.0, 1.0) * 127.0).round() as i8);
                        }
                    }
                }
                if near {
                    index.push((data.len() / 512) as u32);
                    data.extend(samples);
                } else {
                    let c = [0, 1, 2].map(|k| lo[k] + (b[k] * 7) as f32 * voxel + 3.5 * voxel);
                    let d = box_distance(h, c);
                    let half_diag = 3.5 * voxel * 3f32.sqrt();
                    let bound = ((d.abs() - half_diag).max(0.0) / voxel).floor() as u32;
                    let inside = if d < 0.0 { 1 << 30 } else { 0 };
                    index.push((1 << 31) | inside | bound.min(0xFFFF));
                }
            }
        }
    }
    MeshSdf {
        mesh_min: h.map(|v| -v),
        mesh_max: h,
        lattice_min: lo,
        voxel,
        band_voxels: band,
        two_sided: false,
        bricks,
        index,
        data,
    }
}

fn pow2_res(side: f32) -> u8 {
    let n = (side * CARD_TEXELS_PER_M).ceil().clamp(4.0, 128.0) as u32;
    n.next_power_of_two().trailing_zeros() as u8
}

/// A box's six cards, as LGT-29's step places them on a box.
pub fn box_cards(h: [f32; 3]) -> MeshCards {
    let cards = CardAxis::ALL
        .iter()
        .map(|&axis| {
            let k = axis.component();
            let (ua, va) = axis.uv_axes();
            let mut lo = h.map(|v| -v);
            let mut hi = h;
            if axis.positive() {
                lo[k] = h[k];
            } else {
                hi[k] = -h[k];
            }
            MeshCard {
                axis,
                obb_min: lo,
                obb_max: hi,
                resolution_log2: [pow2_res(2.0 * h[ua]), pow2_res(2.0 * h[va])],
            }
        })
        .collect();
    MeshCards {
        mesh_min: h.map(|v| -v),
        mesh_max: h,
        coverage: 1.0,
        sdf_fallback: false,
        cards,
    }
}

/// Block `block` as a GI mesh: its card albedo ([`card_albedo`]), its emission.
pub fn block_desc(block: &Block) -> GiMeshDesc {
    let h = [block.size.x * 0.5, block.size.y * 0.5, block.size.z * 0.5];
    let (p, idx) = box_mesh(h);
    let cards = box_cards(h);
    let n = idx.len() / 3;
    let s = block.surface;
    // The albedo a card captures for the engine's BRDF: the base colour as the G-buffer stores
    // it, and the specular lobe's share (LGT-44).
    let albedo = card_albedo([stored(s.base); 3], s.roughness, s.metallic);
    let captures =
        capture_cards(&p, &idx, &vec![albedo; n], &vec![s.emissive; n], &cards).expect("capture");
    GiMeshDesc {
        cards,
        sdf: box_sdf(h, cooked_voxel(h)),
        captures,
        gpu: None,
    }
}

/// Holds every block of `setup` in the GI caches, block `i` under [`gi_key`]`(i)`.
pub fn add_gi(lighting: &LightingHandle, setup: &Setup) {
    for (i, block) in setup.blocks.iter().enumerate() {
        add_gi_block(lighting, i, block);
    }
}

/// Holds one block in the GI caches under [`gi_key`]`(i)`.
pub fn add_gi_block(lighting: &LightingHandle, i: usize, block: &Block) {
    let mesh = lighting.add_gi_mesh(block_desc(block)).expect("gi mesh");
    lighting
        .set_gi_instance(
            gi_key(i),
            GiInstance {
                mesh,
                position: at(block.centre),
                rotation: Quat::IDENTITY,
                scale: 1.0,
            },
        )
        .expect("gi instance");
}
