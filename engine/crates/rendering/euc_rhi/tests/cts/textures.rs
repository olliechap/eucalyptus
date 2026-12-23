//! Textures on the GPU: creation, uploads by region, every copyable format read back bit for
//! bit, mips, array layers, cubes and 3D textures, whole mip chains from levels, BC blocks
//! decoded by the GPU, texture copies, and the errors bad uploads return.

use crate::target::*;

use crate::util::*;

const RW_TEXTURE: TextureUsage = TextureUsage::SAMPLED
    .union(TextureUsage::COPY_DST)
    .union(TextureUsage::COPY_SRC);

fn texture(device: &Device, width: u32, height: u32, format: Format) -> Texture {
    device
        .create_texture(&TextureDesc::d2(
            "cts.texture",
            width,
            height,
            format,
            RW_TEXTURE,
        ))
        .unwrap()
}

needs! {
    memory, staging, readback;
    /// Uploads random texels to a 7×3 texture (rows not a multiple of 256 bytes) and reads them back.
    fn round_trip(format: Format) {
        let Some(device) = device() else { return };
        let (width, height) = (7, 3);
        let texture = texture(&device, width, height, format);
        let bytes = Rng(u64::from(format.block_bytes()) * 977 + 3)
            .bytes(format.image_bytes(width, height) as usize);
        device
            .write_texture(texture, &TextureRegion::full(width, height), &bytes, None)
            .unwrap();
        let data = device.read_texture(texture, 0, 0).unwrap();
        assert_eq!(
            (data.width, data.height, data.format),
            (width, height, format)
        );
        assert!(data.bytes == bytes, "{format:?} texels differ");
        no_errors(&device);
    }
}

macro_rules! round_trips {
    ($($name:ident: $format:expr,)*) => {
        $(
            #[test]
            fn $name() {
                round_trip($format);
            }
        )*
    };
}

needs! {
    memory, staging, readback;
    round_trips! {
        r8unorm_round_trips: Format::R8Unorm,
        rg8unorm_round_trips: Format::Rg8Unorm,
        rgba8unorm_round_trips: Format::Rgba8Unorm,
        rgba8unorm_srgb_round_trips_unconverted: Format::Rgba8UnormSrgb,
        bgra8unorm_round_trips: Format::Bgra8Unorm,
        bgra8unorm_srgb_round_trips_unconverted: Format::Bgra8UnormSrgb,
        r16uint_round_trips: Format::R16Uint,
        r16float_round_trips: Format::R16Float,
        rg16float_round_trips: Format::Rg16Float,
        rgba16float_round_trips: Format::Rgba16Float,
        r32uint_round_trips: Format::R32Uint,
        rg32uint_round_trips: Format::Rg32Uint,
        rgba32uint_round_trips: Format::Rgba32Uint,
        r32float_round_trips: Format::R32Float,
        rg32float_round_trips: Format::Rg32Float,
        rgba32float_round_trips: Format::Rgba32Float,
        rgb10a2unorm_round_trips: Format::Rgb10a2Unorm,
        rg11b10ufloat_round_trips: Format::Rg11b10Ufloat,
    }
}

#[test]
fn texture_desc_reads_back_as_created() {
    let Some(device) = device() else { return };
    let desc = TextureDesc::d2("cts.desc", 16, 8, Format::Rgba16Float, RW_TEXTURE)
        .with_mips(3)
        .with_layers(2);
    let texture = device.create_texture(&desc).unwrap();
    assert_eq!(device.texture_desc(texture), Some(desc));
}

needs! {
    memory, staging, readback;
    #[test]
    fn write_texture_honours_bytes_per_row() {
        let Some(device) = device() else { return };
        let texture = texture(&device, 8, 8, Format::R8Unorm);
        // New texels are not zero on every backend.
        device
            .write_texture(texture, &TextureRegion::full(8, 8), &[0; 64], None)
            .unwrap();
        let region = TextureRegion {
            mip: 0,
            origin: [2, 1, 0],
            extent: [5, 3, 1],
            aspect: TextureAspect::All,
        };
        // 16-byte rows, of which 5 are texels.
        let mut data = vec![0xaa; 16 * 3];
        for y in 0..3 {
            for x in 0..5 {
                data[y * 16 + x] = (y * 10 + x + 1) as u8;
            }
        }
        device
            .write_texture(texture, &region, &data, Some(16))
            .unwrap();
        let back = device.read_texture(texture, 0, 0).unwrap().bytes;
        for y in 0..8usize {
            for x in 0..8usize {
                let want = if (2..7).contains(&x) && (1..4).contains(&y) {
                    ((y - 1) * 10 + (x - 2) + 1) as u8
                } else {
                    0
                };
                assert_eq!(back[y * 8 + x], want, "({x}, {y})");
            }
        }
    }
}

needs! {
    memory, staging, readback;
    #[test]
    fn each_mip_uploads_and_reads_back_alone() {
        let Some(device) = device() else { return };
        let desc = TextureDesc::d2("cts.mips", 8, 4, Format::Rgba8Unorm, RW_TEXTURE).with_mips(4);
        let texture = device.create_texture(&desc).unwrap();
        for mip in 0..4u32 {
            let [w, h] = desc.mip_extent(mip);
            let region = TextureRegion {
                mip,
                origin: [0, 0, 0],
                extent: [w, h, 1],
                aspect: TextureAspect::All,
            };
            device
                .write_texture(
                    texture,
                    &region,
                    &vec![mip as u8 + 1; (w * h * 4) as usize],
                    None,
                )
                .unwrap();
        }
        for mip in 0..4u32 {
            let [w, h] = desc.mip_extent(mip);
            let data = device.read_texture(texture, mip, 0).unwrap();
            assert_eq!((data.width, data.height), (w, h));
            assert_eq!(
                data.bytes,
                vec![mip as u8 + 1; (w * h * 4) as usize],
                "mip {mip}"
            );
        }
    }
}

needs! {
    memory, readback;
    #[test]
    fn reading_a_missing_mip_or_layer_is_an_error() {
        let Some(device) = device() else { return };
        let texture = device
            .create_texture(
                &TextureDesc::d2("cts.missing", 4, 4, Format::Rgba8Unorm, RW_TEXTURE).with_mips(2),
            )
            .unwrap();
        assert!(device.read_texture(texture, 2, 0).is_err());
        assert!(device.read_texture(texture, 0, 1).is_err());
        assert!(device.read_texture(texture, 1, 0).is_ok());
    }
}

needs! {
    memory, staging, readback;
    #[test]
    fn array_layers_are_addressed_by_origin_z() {
        let Some(device) = device() else { return };
        let texture = device
            .create_texture(
                &TextureDesc::d2("cts.layers", 4, 4, Format::R32Uint, RW_TEXTURE).with_layers(3),
            )
            .unwrap();
        for layer in 0..3u32 {
            let region = TextureRegion {
                mip: 0,
                origin: [0, 0, layer],
                extent: [4, 4, 1],
                aspect: TextureAspect::All,
            };
            device
                .write_texture(texture, &region, &u32_bytes(&[layer * 100 + 7; 16]), None)
                .unwrap();
        }
        for layer in 0..3u32 {
            let data = device.read_texture(texture, 0, layer).unwrap();
            assert_eq!(data.to_u32().unwrap(), vec![layer * 100 + 7; 16]);
        }
    }
}

needs! {
    memory, staging, readback;
    #[test]
    fn cube_textures_have_six_layers() {
        let Some(device) = device() else { return };
        let mut desc = TextureDesc::d2("cts.cube", 4, 4, Format::Rgba8Unorm, RW_TEXTURE).with_layers(6);
        desc.dimension = TextureDimension::Cube;
        let cube = device.create_texture(&desc).unwrap();
        for face in 0..6u32 {
            let region = TextureRegion {
                mip: 0,
                origin: [0, 0, face],
                extent: [4, 4, 1],
                aspect: TextureAspect::All,
            };
            device
                .write_texture(cube, &region, &[face as u8 * 40; 64], None)
                .unwrap();
        }
        for face in 0..6u32 {
            assert_eq!(
                device.read_texture(cube, 0, face).unwrap().bytes,
                vec![face as u8 * 40; 64]
            );
        }
    }
}

needs! {
    memory, staging, readback;
    #[test]
    fn levels_fill_every_mip_and_layer() {
        let Some(device) = device() else { return };
        let desc = TextureDesc::d2(
            "cts.levels",
            4,
            4,
            Format::Rgba8Unorm,
            TextureUsage::SAMPLED | TextureUsage::COPY_SRC,
        )
        .with_mips(3)
        .with_layers(2);
        // Each level holds layer 0 then layer 1; texel bytes are mip * 16 + layer.
        let levels: Vec<Vec<u8>> = (0..3u32)
            .map(|mip| {
                let [w, h] = desc.mip_extent(mip);
                (0..2u32)
                    .flat_map(|layer| vec![(mip * 16 + layer) as u8; (w * h * 4) as usize])
                    .collect()
            })
            .collect();
        let slices: Vec<&[u8]> = levels.iter().map(Vec::as_slice).collect();
        let texture = device.create_texture_with_levels(&desc, &slices).unwrap();
        for mip in 0..3u32 {
            let [w, h] = desc.mip_extent(mip);
            for layer in 0..2u32 {
                let data = device.read_texture(texture, mip, layer).unwrap();
                assert_eq!(
                    data.bytes,
                    vec![(mip * 16 + layer) as u8; (w * h * 4) as usize],
                    "mip {mip} layer {layer}"
                );
            }
        }
    }
}

needs! {
    memory, staging;
    #[test]
    fn levels_add_copy_dst() {
        let Some(device) = device() else { return };
        let desc = TextureDesc::d2(
            "cts.levels",
            2,
            2,
            Format::Rgba8Unorm,
            TextureUsage::SAMPLED,
        );
        let texture = device
            .create_texture_with_levels(&desc, &[&[1; 16]])
            .unwrap();
        let usage = device.texture_desc(texture).unwrap().usage;
        assert!(usage.contains(TextureUsage::COPY_DST | TextureUsage::SAMPLED));
    }
}

needs! {
    memory, staging;
    #[test]
    fn a_wrong_level_size_makes_nothing() {
        let Some(device) = device() else { return };
        let desc = TextureDesc::d2(
            "cts.levels",
            4,
            4,
            Format::Rgba8Unorm,
            TextureUsage::SAMPLED,
        )
        .with_layers(2);
        let before = device.memory_report().textures;
        // One layer's worth where two are needed.
        assert!(device
            .create_texture_with_levels(&desc, &[&[0; 64]])
            .is_err());
        // Too many levels for one mip.
        assert!(device
            .create_texture_with_levels(&desc, &[&[0; 128], &[0; 32]])
            .is_err());
        // Too few.
        assert!(device
            .create_texture_with_levels(&desc.clone().with_mips(2), &[&[0; 128]])
            .is_err());
        assert_eq!(device.memory_report().textures, before);
        assert!(device
            .create_texture_with_levels(&desc, &[&[0; 128]])
            .is_ok());
    }
}

needs! {
    memory, staging, readback, commands, pipelines;
    #[test]
    fn levels_fill_3d_textures_slice_by_slice() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let desc = TextureDesc {
            label: "cts.3d".into(),
            dimension: TextureDimension::D3,
            extent: [4, 4, 2],
            mip_levels: 1,
            array_layers: 1,
            samples: 1,
            format: Format::Rgba8Unorm,
            usage: TextureUsage::SAMPLED,
            sharing: SharingMode::Exclusive,
        };
        let level: Vec<u8> = [[10u8, 20, 30, 40]; 16]
            .concat()
            .into_iter()
            .chain([[50u8, 60, 70, 80]; 16].concat())
            .collect();
        let texture = device.create_texture_with_levels(&desc, &[&level]).unwrap();
        let layout = layout(
            &device,
            &[
                BindingType::SampledTexture {
                    sample: SampleKind::Float { filterable: true },
                    dimension: ViewDimension::D3,
                    multisampled: false,
                },
                BindingType::STORAGE_RW,
            ],
        );
        let pipeline = compute(
            &device,
            &library,
            r#"
@group(0) @binding(0) var tex: texture_3d<f32>;
@group(0) @binding(1) var<storage, read_write> out: array<u32>;
@compute @workgroup_size(1) fn main() {
    out[0] = pack4x8unorm(textureLoad(tex, vec3<i32>(1, 2, 0), 0));
    out[1] = pack4x8unorm(textureLoad(tex, vec3<i32>(3, 0, 1), 0));
}"#,
            vec![layout],
        );
        let out = storage(&device, 8);
        let group = group(
            &device,
            layout,
            vec![
                BindingResource::Texture(texture),
                BindingResource::buffer(out),
            ],
        );
        dispatch(&device, pipeline, &[group], [1, 1, 1]);
        assert_eq!(
            read_words(&device, out, 2),
            [
                u32::from_le_bytes([10, 20, 30, 40]),
                u32::from_le_bytes([50, 60, 70, 80])
            ]
        );
    }
}

needs! {
    memory, readback, commands, pipelines;
    /// Reads texel (0, 0) of mip 0 of a float texture through `textureLoad`, packed as RGBA8.
    fn load_texel(device: &Device, texture: Texture) -> u32 {
        let library = ShaderLibrary::new();
        let layout = layout(
            device,
            &[BindingType::TEXTURE_2D_UNFILTERED, BindingType::STORAGE_RW],
        );
        let pipeline = compute(
            device,
            &library,
            r#"
@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> out: array<u32>;
@compute @workgroup_size(1) fn main() { out[0] = pack4x8unorm(textureLoad(tex, vec2<i32>(0, 0), 0)); }"#,
            vec![layout],
        );
        let out = storage(device, 4);
        let group = group(
            device,
            layout,
            vec![
                BindingResource::Texture(texture),
                BindingResource::buffer(out),
            ],
        );
        dispatch(device, pipeline, &[group], [1, 1, 1]);
        read_words(device, out, 1)[0]
    }
}

needs! {
    memory, staging;
    fn bc_texture(device: &Device, format: Format, block: &[u8]) -> Texture {
        let desc = TextureDesc::d2("cts.bc", 4, 4, format, TextureUsage::SAMPLED);
        device.create_texture_with_levels(&desc, &[block]).unwrap()
    }
}

needs! {
    memory, staging, readback, commands, pipelines;
    #[test]
    fn a_solid_bc1_block_decodes_to_its_colour() {
        let Some(device) = device() else { return };
        if !device.caps().texture_compression_bc {
            return;
        }
        // Both endpoints pure red in RGB565, every index 0.
        let block = [0x00, 0xf8, 0x00, 0xf8, 0, 0, 0, 0];
        let texture = bc_texture(&device, Format::Bc1RgbaUnorm, &block);
        assert_eq!(
            load_texel(&device, texture),
            u32::from_le_bytes([255, 0, 0, 255])
        );
    }
}

needs! {
    memory, staging, readback, commands, pipelines;
    #[test]
    fn a_bc4_block_decodes_its_first_endpoint() {
        let Some(device) = device() else { return };
        if !device.caps().texture_compression_bc {
            return;
        }
        let block = [200, 100, 0, 0, 0, 0, 0, 0];
        let texture = bc_texture(&device, Format::Bc4RUnorm, &block);
        assert_eq!(
            load_texel(&device, texture),
            u32::from_le_bytes([200, 0, 0, 255])
        );
    }
}

#[test]
fn bc_formats_are_unsupported_when_turned_off() {
    let Some(device) = device_with(&DeviceDesc {
        compressed_textures: false,
        ..DeviceDesc::for_test()
    }) else {
        return;
    };
    for format in [
        Format::Bc1RgbaUnorm,
        Format::Bc3RgbaUnorm,
        Format::Bc5RgUnorm,
        Format::Bc7RgbaUnorm,
    ] {
        let result = device.create_texture(&TextureDesc::d2(
            "cts.bc",
            4,
            4,
            format,
            TextureUsage::SAMPLED,
        ));
        assert!(
            matches!(result, Err(RhiError::Unsupported(_))),
            "{format:?}: {:?}",
            result.err()
        );
    }
    assert!(device
        .create_texture(&TextureDesc::d2(
            "cts.rgba",
            4,
            4,
            Format::Rgba8Unorm,
            TextureUsage::SAMPLED
        ))
        .is_ok());
}

needs! {
    memory, staging;
    #[test]
    fn bc_uploads_take_whole_blocks() {
        let Some(device) = device() else { return };
        if !device.caps().texture_compression_bc {
            return;
        }
        let texture = device
            .create_texture(&TextureDesc::d2(
                "cts.bc",
                8,
                8,
                Format::Bc1RgbaUnorm,
                RW_TEXTURE,
            ))
            .unwrap();
        // Four blocks of eight bytes.
        assert!(device
            .write_texture(texture, &TextureRegion::full(8, 8), &[0; 32], None)
            .is_ok());
        assert!(device
            .write_texture(texture, &TextureRegion::full(8, 8), &[0; 24], None)
            .is_err());
    }
}

needs! {
    memory, staging, readback;
    #[test]
    fn bad_uploads_are_errors() {
        let Some(device) = device() else { return };
        let texture = texture(&device, 4, 4, Format::Rgba8Unorm);
        // New texels are not zero on every backend.
        device
            .write_texture(texture, &TextureRegion::full(4, 4), &[0; 64], None)
            .unwrap();
        let outside = TextureRegion {
            mip: 0,
            origin: [2, 2, 0],
            extent: [4, 4, 1],
            aspect: TextureAspect::All,
        };
        assert!(device
            .write_texture(texture, &outside, &[0; 64], None)
            .is_err());
        assert!(device
            .write_texture(texture, &TextureRegion::full(4, 4), &[0; 60], None)
            .is_err());
        assert!(device
            .write_texture(texture, &TextureRegion::full(4, 4), &[0; 64], Some(8))
            .is_err());
        let missing_mip = TextureRegion {
            mip: 1,
            ..TextureRegion::full(2, 2)
        };
        assert!(device
            .write_texture(texture, &missing_mip, &[0; 16], None)
            .is_err());
        assert_eq!(
            device.read_texture(texture, 0, 0).unwrap().bytes,
            vec![0; 64]
        );
    }
}

#[test]
fn a_texture_larger_than_the_device_allows_is_an_error() {
    let Some(device) = device() else { return };
    let side = device.caps().max_texture_dimension_2d + 1;
    let result = device.create_texture(&TextureDesc::d2(
        "cts.huge",
        side,
        1,
        Format::R8Unorm,
        TextureUsage::SAMPLED,
    ));
    assert!(result.is_err());
}

#[test]
fn texture_memory_follows_size_bytes() {
    let Some(device) = device() else { return };
    let desc = TextureDesc::d2("cts.memory", 16, 16, Format::Rgba8Unorm, RW_TEXTURE)
        .with_mips(5)
        .with_layers(2);
    let before = device.memory_report();
    let texture = device.create_texture(&desc).unwrap();
    let after = device.memory_report();
    assert_eq!(after.textures, before.textures + 1);
    assert_eq!(
        after.texture_bytes,
        before.texture_bytes + desc.size_bytes()
    );
    device.destroy_texture(texture);
    assert_eq!(device.texture_desc(texture), None);
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn copy_texture_moves_a_region_and_ignores_the_dst_extent() {
        let Some(device) = device() else { return };
        let src = texture(&device, 4, 4, Format::R32Uint);
        let dst = texture(&device, 4, 4, Format::R32Uint);
        // New texels are not zero on every backend.
        device
            .write_texture(dst, &TextureRegion::full(4, 4), &[0; 64], None)
            .unwrap();
        let values: Vec<u32> = (0..16).collect();
        device
            .write_texture(src, &TextureRegion::full(4, 4), &u32_bytes(&values), None)
            .unwrap();
        submit(&device, |encoder| {
            encoder.copy_texture(
                src,
                &TextureRegion {
                    mip: 0,
                    origin: [2, 1, 0],
                    extent: [2, 2, 1],
                    aspect: TextureAspect::All,
                },
                dst,
                &TextureRegion {
                    mip: 0,
                    origin: [0, 2, 0],
                    extent: [1, 1, 1],
                    aspect: TextureAspect::All,
                },
            );
        });
        let back = device.read_texture(dst, 0, 0).unwrap().to_u32().unwrap();
        let mut want = vec![0u32; 16];
        want[8] = 6;
        want[9] = 7;
        want[12] = 10;
        want[13] = 11;
        assert_eq!(back, want);
        no_errors(&device);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn copy_texture_between_mips() {
        let Some(device) = device() else { return };
        let desc = TextureDesc::d2("cts.mips", 4, 4, Format::Rgba8Unorm, RW_TEXTURE).with_mips(2);
        let texture = device.create_texture(&desc).unwrap();
        device
            .write_texture(texture, &TextureRegion::full(4, 4), &[9; 64], None)
            .unwrap();
        submit(&device, |encoder| {
            encoder.copy_texture(
                texture,
                &TextureRegion {
                    extent: [2, 2, 1],
                    ..TextureRegion::full(4, 4)
                },
                texture,
                &TextureRegion {
                    mip: 1,
                    ..TextureRegion::full(2, 2)
                },
            );
        });
        assert_eq!(
            device.read_texture(texture, 1, 0).unwrap().bytes,
            vec![9; 16]
        );
    }
}

needs! {
    memory, copies;
    #[test]
    fn copy_texture_across_formats_is_reported() {
        let Some(device) = device() else { return };
        let src = texture(&device, 4, 4, Format::Rgba8Unorm);
        let dst = texture(&device, 4, 4, Format::R32Float);
        let errors = errors_during(&device, || {
            submit(&device, |encoder| {
                encoder.copy_texture(
                    src,
                    &TextureRegion::full(4, 4),
                    dst,
                    &TextureRegion::full(4, 4),
                );
            });
            device.wait_idle().unwrap();
        });
        assert!(errors >= 1);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn buffer_to_texture_and_back_with_256_byte_rows() {
        let Some(device) = device() else { return };
        let texture = texture(&device, 3, 2, Format::Rgba8Unorm);
        let mut staged = vec![0u8; 256 + 2 * 256];
        for y in 0..2usize {
            for x in 0..12usize {
                staged[256 + y * 256 + x] = (y * 12 + x) as u8 + 1;
            }
        }
        let src = init(&device, RW, &staged);
        let dst = init(&device, RW, &vec![0xee; 1024]);
        let layout = BufferTextureLayout {
            offset: 256,
            bytes_per_row: 256,
            rows_per_image: 2,
        };
        submit(&device, |encoder| {
            encoder.copy_buffer_to_texture(src, &layout, texture, &TextureRegion::full(3, 2));
            encoder.copy_texture_to_buffer(
                texture,
                &TextureRegion::full(3, 2),
                dst,
                &BufferTextureLayout {
                    offset: 512,
                    ..layout
                },
            );
        });
        let texels = device.read_texture(texture, 0, 0).unwrap().bytes;
        assert_eq!(texels, (1..=24).collect::<Vec<u8>>());
        let back = device.read_buffer(dst, 0, 1024).unwrap();
        assert_eq!(&back[..512], &[0xee; 512]);
        assert_eq!(back[512..524], texels[..12]);
        assert_eq!(back[768..780], texels[12..]);
        no_errors(&device);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn buffer_texture_copies_need_256_byte_rows() {
        let Some(device) = device() else { return };
        let texture = texture(&device, 4, 4, Format::Rgba8Unorm);
        // New texels are not zero on every backend.
        device
            .write_texture(texture, &TextureRegion::full(4, 4), &[0; 64], None)
            .unwrap();
        let src = init(&device, RW, &[5; 1024]);
        let errors = errors_during(&device, || {
            submit(&device, |encoder| {
                encoder.copy_buffer_to_texture(
                    src,
                    &BufferTextureLayout {
                        offset: 0,
                        bytes_per_row: 16,
                        rows_per_image: 4,
                    },
                    texture,
                    &TextureRegion::full(4, 4),
                );
            });
            device.wait_idle().unwrap();
        });
        assert!(errors >= 1);
        assert_eq!(
            device.read_texture(texture, 0, 0).unwrap().bytes,
            vec![0; 64]
        );
    }
}

needs! {
    memory, readback, commands;
    #[test]
    fn depth_targets_read_back_their_clear() {
        let Some(device) = device() else { return };
        for (format, tolerance) in [
            (Format::Depth32Float, 1e-6),
            (Format::Depth16Unorm, 1.0 / 65535.0),
        ] {
            let depth = device
                .create_texture(&TextureDesc::d2(
                    "cts.depth",
                    4,
                    4,
                    format,
                    TextureUsage::DEPTH_STENCIL | TextureUsage::COPY_SRC,
                ))
                .unwrap();
            submit(&device, |encoder| {
                encoder.begin_render_pass(&RenderPassDesc {
                    label: "cts.depth".into(),
                    depth: Some(DepthAttachment::clear(depth, 0.25)),
                    ..RenderPassDesc::default()
                });
                encoder.end_render_pass();
            });
            let values = device.read_texture_f32(depth).unwrap();
            assert_eq!(values.len(), 16);
            for v in values {
                assert!((v[0] - 0.25).abs() <= tolerance, "{format:?} {v:?}");
            }
        }
    }
}

needs! {
    memory, readback, commands;
    #[test]
    fn srgb_targets_encode_their_clear() {
        let Some(device) = device() else { return };
        let srgb = target(&device, 2, 2, Format::Rgba8UnormSrgb);
        clear(&device, srgb, [0.5, 0.0, 1.0, 1.0]);
        let bytes = device.read_texture(srgb, 0, 0).unwrap().bytes;
        // sRGB(0.5) = 0.7354, 187.5 of 255.
        assert!((187..=188).contains(&bytes[0]), "{:?}", &bytes[..4]);
        assert_eq!(&bytes[1..4], &[0, 255, 255]);
    }
}

needs! {
    memory, readback, commands;
    #[test]
    fn bgra_targets_read_back_as_rgba() {
        let Some(device) = device() else { return };
        let bgra = target(&device, 2, 2, Format::Bgra8Unorm);
        clear(&device, bgra, [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(
            device.read_texture(bgra, 0, 0).unwrap().bytes[..4],
            [0, 0, 255, 255]
        );
        assert_eq!(
            device.read_texture_rgba8(bgra).unwrap()[..4],
            [255, 0, 0, 255]
        );
    }
}

#[test]
fn multisampled_textures_are_created() {
    let Some(device) = device() else { return };
    let mut desc = TextureDesc::d2(
        "cts.msaa",
        8,
        8,
        Format::Rgba8Unorm,
        TextureUsage::COLOR_TARGET,
    );
    desc.samples = 4;
    let texture = device.create_texture(&desc).unwrap();
    assert_eq!(device.texture_desc(texture).unwrap().samples, 4);
}

needs!(readback;
#[test]
fn reading_a_multisampled_texture_is_refused() {
    let Some(device) = device() else { return };
    let mut desc = TextureDesc::d2(
        "cts.msaa",
        8,
        8,
        Format::Rgba8Unorm,
        TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
    );
    desc.samples = 4;
    let texture = device.create_texture(&desc).unwrap();
    assert!(matches!(
        device.read_texture(texture, 0, 0),
        Err(RhiError::Validation(_))
    ));
    assert!(device.take_validation_errors().is_empty());
}
);
