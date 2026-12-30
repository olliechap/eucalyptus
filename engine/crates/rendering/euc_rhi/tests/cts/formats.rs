//! Texel formats and half floats on the CPU: format properties, block sizes, image sizes,
//! texture description helpers, and `TextureData`'s conversions of hand-built texels.

use crate::target::*;

const ALL: [Format; 30] = [
    Format::R8Unorm,
    Format::Rg8Unorm,
    Format::Rgba8Unorm,
    Format::Rgba8UnormSrgb,
    Format::Bgra8Unorm,
    Format::Bgra8UnormSrgb,
    Format::R16Uint,
    Format::R16Float,
    Format::Rg16Float,
    Format::Rgba16Float,
    Format::R32Uint,
    Format::Rg32Uint,
    Format::Rgba32Uint,
    Format::R32Float,
    Format::Rg32Float,
    Format::Rgba32Float,
    Format::Rgb10a2Unorm,
    Format::Rg11b10Ufloat,
    Format::Depth16Unorm,
    Format::Depth32Float,
    Format::Depth24PlusStencil8,
    Format::Bc1RgbaUnorm,
    Format::Bc1RgbaUnormSrgb,
    Format::Bc3RgbaUnorm,
    Format::Bc3RgbaUnormSrgb,
    Format::Bc4RUnorm,
    Format::Bc5RgUnorm,
    Format::Bc6hRgbUfloat,
    Format::Bc7RgbaUnorm,
    Format::Bc7RgbaUnormSrgb,
];

#[test]
fn depth_and_stencil_flags() {
    for format in ALL {
        let depth = matches!(
            format,
            Format::Depth16Unorm | Format::Depth32Float | Format::Depth24PlusStencil8
        );
        assert_eq!(format.is_depth(), depth, "{format:?}");
        assert_eq!(
            format.has_stencil(),
            format == Format::Depth24PlusStencil8,
            "{format:?}"
        );
    }
}

#[test]
fn srgb_flags() {
    for format in ALL {
        let srgb = format!("{format:?}").ends_with("Srgb");
        assert_eq!(format.is_srgb(), srgb, "{format:?}");
    }
}

#[test]
fn compressed_flags_and_class() {
    for format in ALL {
        let bc = format!("{format:?}").starts_with("Bc");
        assert_eq!(format.is_compressed(), bc, "{format:?}");
        assert_eq!(format.class() == FormatClass::Compressed, bc, "{format:?}");
    }
}

#[test]
fn block_sizes_of_bc_formats() {
    for (format, bytes) in [
        (Format::Bc1RgbaUnorm, 8),
        (Format::Bc1RgbaUnormSrgb, 8),
        (Format::Bc4RUnorm, 8),
        (Format::Bc3RgbaUnorm, 16),
        (Format::Bc3RgbaUnormSrgb, 16),
        (Format::Bc5RgUnorm, 16),
        (Format::Bc6hRgbUfloat, 16),
        (Format::Bc7RgbaUnorm, 16),
        (Format::Bc7RgbaUnormSrgb, 16),
    ] {
        assert_eq!(format.block_size(), (4, 4, bytes), "{format:?}");
        assert_eq!(format.block_bytes(), bytes, "{format:?}");
    }
}

#[test]
fn block_sizes_of_uncompressed_formats() {
    for (format, bytes) in [
        (Format::R8Unorm, 1),
        (Format::Rg8Unorm, 2),
        (Format::Rgba8Unorm, 4),
        (Format::Rgba8UnormSrgb, 4),
        (Format::Bgra8Unorm, 4),
        (Format::Bgra8UnormSrgb, 4),
        (Format::R16Uint, 2),
        (Format::R16Float, 2),
        (Format::Rg16Float, 4),
        (Format::Rgba16Float, 8),
        (Format::R32Uint, 4),
        (Format::Rg32Uint, 8),
        (Format::Rgba32Uint, 16),
        (Format::R32Float, 4),
        (Format::Rg32Float, 8),
        (Format::Rgba32Float, 16),
        (Format::Rgb10a2Unorm, 4),
        (Format::Rg11b10Ufloat, 4),
    ] {
        assert_eq!(format.block_size(), (1, 1, bytes), "{format:?}");
        assert_eq!(format.block_bytes(), bytes, "{format:?}");
    }
}

#[test]
fn depth_block_bytes_are_the_depth_aspect() {
    assert_eq!(Format::Depth16Unorm.block_bytes(), 2);
    assert_eq!(Format::Depth32Float.block_bytes(), 4);
}

#[test]
fn channel_counts() {
    for (format, channels) in [
        (Format::R8Unorm, 1),
        (Format::Rg8Unorm, 2),
        (Format::Rgba8Unorm, 4),
        (Format::Bgra8UnormSrgb, 4),
        (Format::R16Uint, 1),
        (Format::R16Float, 1),
        (Format::Rg16Float, 2),
        (Format::Rgba16Float, 4),
        (Format::R32Uint, 1),
        (Format::Rg32Uint, 2),
        (Format::Rgba32Uint, 4),
        (Format::R32Float, 1),
        (Format::Rg32Float, 2),
        (Format::Rgba32Float, 4),
        (Format::Rgb10a2Unorm, 4),
        (Format::Rg11b10Ufloat, 3),
    ] {
        assert_eq!(format.channels(), channels, "{format:?}");
    }
}

#[test]
fn format_classes() {
    for (format, class) in [
        (Format::R8Unorm, FormatClass::Unorm8),
        (Format::Rgba8UnormSrgb, FormatClass::Unorm8),
        (Format::Bgra8Unorm, FormatClass::Unorm8),
        (Format::R16Float, FormatClass::Float16),
        (Format::Rgba16Float, FormatClass::Float16),
        (Format::R32Float, FormatClass::Float32),
        (Format::Rgba32Float, FormatClass::Float32),
        (Format::R16Uint, FormatClass::Uint),
        (Format::R32Uint, FormatClass::Uint),
        (Format::Rgba32Uint, FormatClass::Uint),
        (Format::Depth16Unorm, FormatClass::Depth),
        (Format::Depth32Float, FormatClass::Depth),
        (Format::Bc6hRgbUfloat, FormatClass::Compressed),
    ] {
        assert_eq!(format.class(), class, "{format:?}");
    }
}

#[test]
fn image_bytes_pack_texels_tightly() {
    assert_eq!(Format::Rgba8Unorm.image_bytes(3, 5), 60);
    assert_eq!(Format::R8Unorm.image_bytes(7, 3), 21);
    assert_eq!(Format::Rgba32Float.image_bytes(2, 2), 64);
    assert_eq!(Format::Rg16Float.image_bytes(1, 1), 4);
}

#[test]
fn image_bytes_round_bc_up_to_whole_blocks() {
    assert_eq!(Format::Bc1RgbaUnorm.image_bytes(4, 4), 8);
    assert_eq!(Format::Bc7RgbaUnorm.image_bytes(8, 8), 64);
    assert_eq!(Format::Bc7RgbaUnorm.image_bytes(5, 5), 64);
    assert_eq!(Format::Bc1RgbaUnorm.image_bytes(2, 2), 8);
}

#[test]
fn compressed_and_depth_formats_are_not_storage_capable() {
    for format in ALL {
        if format.is_compressed() || format.is_depth() || format.is_srgb() {
            assert!(!format.storage_capable(), "{format:?}");
        }
    }
}

#[test]
fn texture_desc_d2_is_one_mip_one_layer() {
    let desc = TextureDesc::d2("cts", 32, 16, Format::Rgba8Unorm, TextureUsage::SAMPLED);
    assert_eq!(desc.label, "cts");
    assert_eq!(desc.dimension, TextureDimension::D2);
    assert_eq!(desc.extent, [32, 16, 1]);
    assert_eq!(
        (desc.mip_levels, desc.array_layers, desc.samples),
        (1, 1, 1)
    );
    assert_eq!(desc.format, Format::Rgba8Unorm);
    assert_eq!(desc.usage, TextureUsage::SAMPLED);
    assert_eq!(desc.sharing, SharingMode::Exclusive);
    let more = desc.clone().with_mips(4).with_layers(3);
    assert_eq!((more.mip_levels, more.array_layers), (4, 3));
    assert_eq!(more.extent, desc.extent);
}

#[test]
fn mip_extents_halve_and_stop_at_one() {
    let desc = TextureDesc::d2("cts", 16, 4, Format::Rgba8Unorm, TextureUsage::SAMPLED);
    assert_eq!(desc.mip_extent(0), [16, 4]);
    assert_eq!(desc.mip_extent(1), [8, 2]);
    assert_eq!(desc.mip_extent(2), [4, 1]);
    assert_eq!(desc.mip_extent(3), [2, 1]);
    assert_eq!(desc.mip_extent(4), [1, 1]);
    assert_eq!(desc.mip_extent(10), [1, 1]);
}

#[test]
fn full_mip_counts() {
    assert_eq!(TextureDesc::full_mip_count(1, 1), 1);
    assert_eq!(TextureDesc::full_mip_count(2, 2), 2);
    assert_eq!(TextureDesc::full_mip_count(16, 16), 5);
    assert_eq!(TextureDesc::full_mip_count(17, 3), 5);
    assert_eq!(TextureDesc::full_mip_count(1, 1024), 11);
    assert_eq!(TextureDesc::full_mip_count(4096, 4096), 13);
}

#[test]
fn size_bytes_counts_every_mip_and_layer() {
    let desc = TextureDesc::d2("cts", 4, 4, Format::Rgba8Unorm, TextureUsage::SAMPLED).with_mips(3);
    assert_eq!(desc.size_bytes(), 64 + 16 + 4);
    assert_eq!(desc.clone().with_layers(6).size_bytes(), 6 * 84);
    let plain = TextureDesc::d2("cts", 10, 3, Format::R32Float, TextureUsage::SAMPLED);
    assert_eq!(plain.size_bytes(), 120);
}

#[test]
fn size_bytes_rounds_bc_mips_to_blocks() {
    let desc =
        TextureDesc::d2("cts", 16, 16, Format::Bc7RgbaUnorm, TextureUsage::SAMPLED).with_mips(5);
    // 4×4 blocks, 2×2 blocks, then three mips of one block each.
    assert_eq!(desc.size_bytes(), (16 + 4 + 1 + 1 + 1) * 16);
}

#[test]
fn half_floats_convert_known_values() {
    for (value, bits) in [
        (0.0f32, 0x0000u16),
        (-0.0, 0x8000),
        (1.0, 0x3c00),
        (0.5, 0x3800),
        (-2.0, 0xc000),
        (65504.0, 0x7bff),
        (f32::INFINITY, 0x7c00),
        (f32::NEG_INFINITY, 0xfc00),
        (2.0f32.powi(-14), 0x0400),
        (2.0f32.powi(-24), 0x0001),
    ] {
        assert_eq!(f32_to_f16(value), bits, "{value}");
        assert_eq!(f16_to_f32(bits).to_bits(), value.to_bits(), "{bits:#x}");
    }
}

#[test]
fn every_finite_half_round_trips() {
    for bits in 0..=u16::MAX {
        let value = f16_to_f32(bits);
        if value.is_nan() {
            continue;
        }
        assert_eq!(f32_to_f16(value), bits, "{bits:#06x}");
    }
}

#[test]
fn half_floats_round_to_nearest() {
    // One half ulp at 1.0 is 2^-11; values clear of the midpoint pick the closer neighbour.
    assert_eq!(f32_to_f16(1.0 + 0.0004), 0x3c00);
    assert_eq!(f32_to_f16(1.0 + 0.0007), 0x3c01);
    assert_eq!(f32_to_f16(1.0 - 0.0002), 0x3c00);
    assert_eq!(f32_to_f16(1.0e6), 0x7c00, "overflow rounds to infinity");
}

#[test]
fn half_nan_stays_nan() {
    assert!(f16_to_f32(0x7e00).is_nan());
    let bits = f32_to_f16(f32::NAN);
    assert_eq!(bits & 0x7c00, 0x7c00);
    assert_ne!(bits & 0x03ff, 0);
}

fn data(format: Format, width: u32, height: u32, bytes: Vec<u8>) -> TextureData {
    TextureData {
        width,
        height,
        format,
        bytes,
    }
}

/// Texels equal within a unorm rounding step.
fn close(got: &[[f32; 4]], want: &[[f32; 4]]) {
    assert_eq!(got.len(), want.len());
    for (g, w) in got.iter().zip(want) {
        assert!(
            g.iter().zip(w).all(|(a, b)| (a - b).abs() < 1e-5),
            "{got:?} vs {want:?}"
        );
    }
}

#[test]
fn unorm_texels_read_as_floats_with_missing_channels_filled() {
    let r8 = data(Format::R8Unorm, 2, 1, vec![0, 255]);
    close(
        &r8.to_f32().unwrap(),
        &[[0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0]],
    );
    let rg8 = data(Format::Rg8Unorm, 1, 1, vec![255, 51]);
    close(&rg8.to_f32().unwrap(), &[[1.0, 0.2, 0.0, 1.0]]);
    let rgba = data(Format::Rgba8Unorm, 1, 1, vec![0, 255, 0, 102]);
    close(&rgba.to_f32().unwrap(), &[[0.0, 1.0, 0.0, 0.4]]);
}

#[test]
fn float_texels_read_as_stored() {
    let bytes: Vec<u8> = [2.5f32, -1.0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let rg32 = data(Format::Rg32Float, 1, 1, bytes);
    assert_eq!(rg32.to_f32().unwrap(), [[2.5, -1.0, 0.0, 1.0]]);
    let halves: Vec<u8> = [1.5f32, 0.25, -3.0, 0.5]
        .iter()
        .flat_map(|v| f32_to_f16(*v).to_le_bytes())
        .collect();
    let rgba16 = data(Format::Rgba16Float, 1, 1, halves);
    assert_eq!(rgba16.to_f32().unwrap(), [[1.5, 0.25, -3.0, 0.5]]);
    let r32 = data(Format::R32Float, 1, 1, 7.25f32.to_le_bytes().to_vec());
    assert_eq!(r32.texel(0, 0), Some([7.25, 0.0, 0.0, 1.0]));
}

#[test]
fn unsigned_texels_convert_to_floats_and_read_as_integers() {
    let bytes: Vec<u8> = [7u32, 9].iter().flat_map(|v| v.to_le_bytes()).collect();
    let rg32 = data(Format::Rg32Uint, 1, 1, bytes);
    assert_eq!(rg32.to_f32().unwrap(), [[7.0, 9.0, 0.0, 1.0]]);
    assert_eq!(rg32.to_u32().unwrap(), [7, 9]);
    let r16 = data(
        Format::R16Uint,
        2,
        1,
        [513u16, 65535]
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect(),
    );
    assert_eq!(
        r16.to_f32().unwrap(),
        [[513.0, 0.0, 0.0, 1.0], [65535.0, 0.0, 0.0, 1.0]]
    );
}

#[test]
fn bgra_texels_swizzle_to_rgba_bytes() {
    let bgra = data(Format::Bgra8Unorm, 1, 1, vec![10, 20, 30, 40]);
    assert_eq!(bgra.to_rgba8().unwrap(), [30, 20, 10, 40]);
    let rgba = data(Format::Rgba8Unorm, 1, 1, vec![10, 20, 30, 40]);
    assert_eq!(rgba.to_rgba8().unwrap(), [10, 20, 30, 40]);
}

#[test]
fn float_texels_clamp_into_rgba_bytes() {
    let bytes: Vec<u8> = [2.0f32, -1.0, 0.0, 1.0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let rgba32 = data(Format::Rgba32Float, 1, 1, bytes);
    assert_eq!(rgba32.to_rgba8().unwrap(), [255, 0, 0, 255]);
}

#[test]
fn texel_addresses_rows_tightly() {
    let bytes: Vec<u8> = (0..6u8).map(|v| v * 51).collect();
    let r8 = data(Format::R8Unorm, 3, 2, bytes);
    let at = |x, y| [r8.texel(x, y).unwrap()];
    close(&at(0, 0), &[[0.0, 0.0, 0.0, 1.0]]);
    close(&at(2, 0), &[[0.4, 0.0, 0.0, 1.0]]);
    close(&at(0, 1), &[[0.6, 0.0, 0.0, 1.0]]);
    close(&at(2, 1), &[[1.0, 0.0, 0.0, 1.0]]);
    assert_eq!(r8.texel(3, 0), None);
    assert_eq!(r8.texel(0, 2), None);
}
