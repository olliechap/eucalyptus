//! Inputs the VER-07 fuzz targets (`tests/fuzz.rs`) found, kept as plain tests.

use euc_asset_pipeline::ir::Submesh;
use euc_asset_pipeline::{decode_cooked_mesh, encode_cooked_mesh_with, MeshIr};

/// A skinned triangle whose first vertex has `weights`, as unorm16 values.
fn triangle(weights: [u16; 4]) -> MeshIr {
    MeshIr {
        name: "tri".into(),
        positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.5]],
        joints: vec![[0, 1, 2, 3], [1, 0, 0, 0], [0, 0, 0, 0]],
        weights: vec![
            weights.map(|w| f32::from(w) / 65535.0),
            [1.0, 0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 0.0],
        ],
        indices: vec![0, 1, 2],
        submeshes: vec![Submesh {
            first_index: 0,
            index_count: 3,
            material: None,
        }],
        ..MeshIr::default()
    }
}

/// `pipeline_mesh_msh2`: a cooked mesh whose skin weights sum to past 2 decoded, and writing it
/// clamped only the largest weight, so the written weights did not sum to one and writing the
/// decoded mesh again gave other bytes. The writer now scales such weights down first.
#[test]
fn skin_weights_that_sum_past_two_are_written_summing_to_one() {
    for weights in [
        [49151, 16384, 64768, 65535],
        [65535, 0, 65534, 65535],
        [49151, 65024, 65535, 255],
        [65535; 4],
        [0; 4],
        [49151, 16384, 0, 0],
    ] {
        let first = encode_cooked_mesh_with(&triangle(weights), None).unwrap();
        let mesh = decode_cooked_mesh(&first).unwrap();
        let again = encode_cooked_mesh_with(&mesh, None).unwrap();
        assert_eq!(first, again, "{weights:?}");
        for w in &mesh.weights {
            let sum: f32 = w.iter().sum();
            assert!((sum - 1.0).abs() < 1e-4, "{weights:?} decoded to {w:?}");
        }
    }
    // Weights that already sum to one are written as before.
    let mesh = decode_cooked_mesh(
        &encode_cooked_mesh_with(&triangle([49151, 16384, 0, 0]), None).unwrap(),
    )
    .unwrap();
    assert_eq!(
        mesh.weights[0],
        [49151.0 / 65535.0, 16384.0 / 65535.0, 0.0, 0.0]
    );
}

/// A decoded scene's texture of u32::MAX × u32::MAX: the texel count times four overflowed in
/// `TextureIr::validate` (seed 20786, case 59887 of `pipeline_scene_ir`). It is refused instead.
#[test]
fn a_texture_too_large_to_count_is_refused() {
    let texture = euc_asset_pipeline::TextureIr {
        name: "huge".into(),
        width: u32::MAX,
        height: u32::MAX,
        pixels: euc_asset_pipeline::Pixels::Rgba8(vec![0; 4]),
        srgb: true,
    };
    assert!(texture.validate().is_err());
    let small = euc_asset_pipeline::TextureIr {
        width: 1,
        height: 1,
        ..texture
    };
    assert!(small.validate().is_ok());
}
