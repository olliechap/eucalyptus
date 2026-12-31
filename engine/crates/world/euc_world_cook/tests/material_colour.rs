//! LGT-68: a cooked material's one colour for a light bake.

mod common;

use common::{checker_material, constant_material, linear, CHECKER_SRGB};
use euc_asset_db::AssetId;
use euc_asset_pipeline::cook::encode_material;
use euc_asset_pipeline::ir::{AlphaMode, TextureRef};
use euc_asset_pipeline::{cook_texture, Compression, MaterialIr, Pixels, TextureIr, TextureUsage};
use euc_world_cook::{bake_colour, HlodMaterialBytes};

/// A texture `side` texels a side, its left half one colour and its right half another, as a
/// cook compresses it.
fn halves(side: u32, left: [u8; 4], right: [u8; 4]) -> Vec<u8> {
    let rgba = (0..side * side)
        .flat_map(|i| if i % side < side / 2 { left } else { right })
        .collect();
    let texture = TextureIr {
        name: "halves".into(),
        width: side,
        height: side,
        pixels: Pixels::Rgba8(rgba),
        srgb: true,
    };
    cook_texture(&texture, TextureUsage::Color, Compression::Block, true)
        .unwrap()
        .encode()
}

fn slot(texture: u32) -> Option<TextureRef> {
    Some(TextureRef { texture, uv_set: 0 })
}

fn material(ir: &MaterialIr, textures: Vec<Vec<u8>>) -> HlodMaterialBytes {
    let ids: Vec<AssetId> = (1..=textures.len() as u128).map(AssetId).collect();
    HlodMaterialBytes {
        material: encode_material(ir, &ids),
        textures: ids.into_iter().zip(textures).collect(),
    }
}

fn near(got: [f32; 3], want: [f32; 3]) {
    let close = got.iter().zip(want).all(|(a, b)| (a - b).abs() < 0.02);
    assert!(close, "{got:?}, not {want:?}");
}

const BLACK: [u8; 4] = [0, 0, 0, 255];
const WHITE: [u8; 4] = [255; 4];

#[test]
fn a_materials_one_colour() {
    // Its factors alone, as they are.
    let plain = bake_colour(&constant_material([200, 100, 0], 1.0, 0.2, [2.0, 0.5, 0.0])).unwrap();
    assert_eq!(plain.albedo, [linear(200), linear(100), 0.0]);
    assert_eq!(plain.emission, [2.0, 0.5, 0.0]);
    assert!(plain.one_sided);
    let ron = "(albedo: (0.25, 1.0, 0.0), emission: Some((2.0, 0.5, 0.0)), one_sided: false)\n";
    let written = euc_world_cook::BakeColour {
        albedo: [0.25, 1.0, 0.0],
        emission: [2.0, 0.5, 0.0],
        one_sided: false,
    };
    assert_eq!(written.to_ron(), ron);

    // The mean is of the light, not of the stored bytes: those give 0.21.
    let half = MaterialIr {
        base_color: [1.0, 0.5, 1.0, 1.0],
        base_color_texture: slot(0),
        ..MaterialIr::default()
    };
    for side in [4, 64, 256] {
        let colour = bake_colour(&material(&half, vec![halves(side, BLACK, WHITE)])).unwrap();
        near(colour.albedo, [0.5, 0.25, 0.5]);
        assert_eq!(colour.emission, [0.0; 3]);
    }
    let checker = bake_colour(&checker_material()).unwrap();
    let mean = |i: usize| (linear(CHECKER_SRGB[0][i]) + linear(CHECKER_SRGB[1][i])) * 0.5;
    near(checker.albedo, [mean(0), mean(1), mean(2)]);

    // Leaves: what is cut away has no colour, and what is all clear has its own.
    let green = [0, 255, 0, 255];
    let mut leaf = MaterialIr {
        base_color_texture: slot(0),
        alpha_mode: AlphaMode::Mask(0.5),
        double_sided: true,
        ..MaterialIr::default()
    };
    let cut = vec![halves(64, green, [0, 0, 0, 0])];
    let colour = bake_colour(&material(&leaf, cut.clone())).unwrap();
    near(colour.albedo, [0.0, 1.0, 0.0]);
    assert!(!colour.one_sided);
    let clear = vec![halves(64, [255, 0, 0, 0], [255, 0, 0, 0])];
    near(
        bake_colour(&material(&leaf, clear)).unwrap().albedo,
        [1.0, 0.0, 0.0],
    );
    leaf.alpha_mode = AlphaMode::Opaque;
    near(
        bake_colour(&material(&leaf, cut)).unwrap().albedo,
        [0.0, 0.5, 0.0],
    );

    // Emission has a texture of its own.
    let sign = MaterialIr {
        base_color_texture: slot(0),
        emissive: [400.0, 400.0, 0.0],
        emissive_texture: slot(1),
        ..MaterialIr::default()
    };
    let textures = vec![halves(64, WHITE, WHITE), halves(64, BLACK, WHITE)];
    let colour = bake_colour(&material(&sign, textures)).unwrap();
    near(colour.albedo, [1.0; 3]);
    near(colour.emission.map(|v| v / 400.0), [0.5, 0.5, 0.0]);
}

#[test]
fn what_gives_no_colour_says_why() {
    let sign = MaterialIr {
        emissive_texture: slot(0),
        ..MaterialIr::default()
    };
    let err = bake_colour(&material(&sign, vec![b"no texture".to_vec()])).unwrap_err();
    assert!(err.starts_with("texture "), "{err}");
    let mut nothing = material(&sign, Vec::new());
    nothing.material = b"no material".to_vec();
    assert!(bake_colour(&nothing).is_err());
    let mut wild = MaterialIr::default();
    wild.base_color[1] = f32::NAN;
    assert!(bake_colour(&material(&wild, Vec::new())).is_err());
}
