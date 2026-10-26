//! The decal pool on the GPU (VFX-08): marks the pool places draw exactly as the same decals
//! put in materials' table by hand (whose pass `euc_materials/tests/decals.rs` checks against
//! its CPU twin), a recycled mark leaves the frame, a fading mark sits between none and full,
//! and a surface that takes no decals is left alone. Each test returns early without an adapter.

mod common;

use common::rig::{at, Rig};
use euc_materials::{Material, MaterialDomain, MaterialGraph, MaterialInstance, NodeOp};
use euc_math::Vec3;
use euc_renderer::{MaterialId, FLAG_CAST_SHADOW, FLAG_NO_DECALS};
use euc_vfx::decal::place;
use euc_vfx::{DecalPool, DecalSet, DecalVariant, VfxSeed};

fn constant(g: &mut MaterialGraph, value: &[f32]) -> euc_materials::NodeId {
    g.add(NodeOp::Constant {
        value: value.to_vec(),
    })
}

/// A flat dark-red Decal-domain material, fully opaque.
fn scorch(rig: &mut Rig) -> MaterialId {
    let mut g = MaterialGraph::new(MaterialDomain::Decal);
    let base = constant(&mut g, &[0.6, 0.05, 0.02]);
    g.connect_output(base, "out", "base_color");
    let roughness = constant(&mut g, &[0.9]);
    g.connect_output(roughness, "out", "roughness");
    let metallic = constant(&mut g, &[0.0]);
    g.connect_output(metallic, "out", "metallic");
    let opacity = constant(&mut g, &[1.0]);
    g.connect_output(opacity, "out", "opacity");
    let mut rt = rig.runtime.lock().unwrap();
    rt.add_material(Material::new("test.scorch", g)).unwrap();
    rt.add_instance(
        rig.r.scene_mut(),
        MaterialInstance::new("test.scorch.i", "test.scorch"),
    )
    .unwrap()
}

/// The floor and wall, the scorch material, and the frame with no decals.
fn scene() -> Option<(Rig, DecalSet, Vec<[f32; 4]>)> {
    let mut rig = Rig::new(Vec::new())?;
    rig.floor_and_wall();
    let material = scorch(&mut rig);
    rig.wait();
    let set = DecalSet::one(DecalVariant::new(material, Vec3::new(0.6, 0.6, 0.4)));
    let pre = render(&mut rig);
    Some((rig, set, pre))
}

fn render(rig: &mut Rig) -> Vec<[f32; 4]> {
    rig.frame(0);
    rig.read().hdr()
}

const UP: Vec3 = Vec3::new(0.0, 1.0, 0.0);

/// Three marks on the floor and one on the wall, as (position, normal, seed).
fn hits() -> [(euc_math::WorldPos, Vec3, u64); 4] {
    [
        (at(0.0, 1.3, -2.0), Vec3::new(0.0, 0.0, 1.0), 4),
        (at(-0.6, 0.0, 0.6), UP, 1),
        (at(0.0, 0.0, 0.0), UP, 2),
        (at(0.6, 0.0, 0.6), UP, 3),
    ]
}

fn changed(a: &[[f32; 4]], b: &[[f32; 4]]) -> usize {
    a.iter()
        .zip(b)
        .filter(|(x, y)| (0..3).any(|c| (x[c] - y[c]).abs() > 1e-3))
        .count()
}

#[test]
fn pooled_decals_draw_as_the_table_draws_them() {
    let Some((mut rig, set, pre)) = scene() else {
        return;
    };
    let decals = rig.runtime.lock().unwrap().decals();
    let mut pool = DecalPool::new(decals.clone(), 64);
    for (p, n, seed) in hits() {
        pool.spawn(&set, p, n, VfxSeed(seed)).unwrap();
    }
    let pooled = render(&mut rig);
    let marked = changed(&pre, &pooled);
    assert!(marked > 40, "{marked} pixels show the marks");

    pool.clear();
    assert!(decals.is_empty());
    assert_eq!(
        changed(&pre, &render(&mut rig)),
        0,
        "cleared marks leave no trace"
    );
    for (p, n, seed) in hits() {
        decals
            .add(place(&set, p, n, VfxSeed(seed)).unwrap())
            .unwrap();
    }
    assert_eq!(
        changed(&pooled, &render(&mut rig)),
        0,
        "the pool's frame is the table's frame"
    );
}

#[test]
fn a_recycled_decal_leaves_the_frame_and_a_fading_one_is_partway() {
    let Some((mut rig, set, pre)) = scene() else {
        return;
    };
    let decals = rig.runtime.lock().unwrap().decals();
    // A full pool of three takes the fourth hit in place of the wall's mark.
    let mut pool = DecalPool::new(decals.clone(), 3);
    for (p, n, seed) in hits() {
        pool.spawn(&set, p, n, VfxSeed(seed)).unwrap();
    }
    assert_eq!(pool.stats().recycled, 1);
    let pooled = render(&mut rig);
    drop(pool);
    for (p, n, seed) in &hits()[1..] {
        decals
            .add(place(&set, *p, *n, VfxSeed(*seed)).unwrap())
            .unwrap();
    }
    let floor_only = render(&mut rig);
    assert_eq!(changed(&pooled, &floor_only), 0, "the wall's mark is gone");
    decals.clear();

    // One mark at full opacity, then at half.
    let (p, n, seed) = hits()[2];
    let id = decals
        .add(place(&set, p, n, VfxSeed(seed)).unwrap())
        .unwrap();
    let full = render(&mut rig);
    decals.set_fade(id, 0.5).unwrap();
    let half = render(&mut rig);
    let mut between = 0;
    for i in 0..pre.len() {
        let (a, b, h) = (pre[i][0], full[i][0], half[i][0]);
        if (a - b).abs() > 1e-2 {
            let (lo, hi) = (a.min(b), a.max(b));
            assert!(
                h > lo - 2e-3 && h < hi + 2e-3 && (h - a).abs() > 1e-3 && (h - b).abs() > 1e-3,
                "pixel {i}: none {a}, half {h}, full {b}"
            );
            between += 1;
        }
    }
    assert!(between > 10, "{between} pixels under the mark");
}

#[test]
fn a_surface_that_takes_no_decals_is_left_alone() {
    let Some((mut rig, set, _)) = scene() else {
        return;
    };
    rig.frame(0);
    let floor_ids = rig.read().ids();
    // A block on the floor that opts out of decals.
    let block = rig.add_box(Vec3::new(0.0, 0.25, 0.0), Vec3::new(0.8, 0.5, 0.8));
    rig.r
        .scene_mut()
        .set_flags(block, FLAG_CAST_SHADOW | FLAG_NO_DECALS)
        .unwrap();
    let pre = render(&mut rig);
    // The block's pixels: where it hides the floor.
    let ids = rig.read().ids();
    let on_block: Vec<bool> = ids.iter().zip(&floor_ids).map(|(a, b)| a != b).collect();
    let decals = rig.runtime.lock().unwrap().decals();
    let mut pool = DecalPool::new(decals, 64);
    // A deep box from above covers the block's top and the floor around it.
    let mut big = set.variants[0];
    big.size_m = Vec3::new(1.4, 1.4, 1.2);
    pool.spawn(&DecalSet::one(big), at(0.0, 0.5, 0.0), UP, VfxSeed(9))
        .unwrap();
    let post = render(&mut rig);
    let (mut block_pixels, mut on_floor) = (0, 0);
    for i in 0..pre.len() {
        let moved = changed(&pre[i..=i], &post[i..=i]) == 1;
        if on_block[i] {
            block_pixels += 1;
            assert!(!moved, "pixel {i} of the block changed");
        } else if moved {
            on_floor += 1;
        }
    }
    assert!(block_pixels > 20, "{block_pixels} block pixels");
    assert!(on_floor > 10, "{on_floor} floor pixels marked");
}
