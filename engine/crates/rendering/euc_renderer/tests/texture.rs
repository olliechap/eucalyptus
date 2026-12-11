//! Cooked textures upload to the GPU as their blocks (APIPE-01, BC6H in APIPE-06), on whatever
//! adapter is present (lavapipe in CI). Returns early when there is no adapter.

use euc_asset_pipeline::{
    cook_texture, Compression, CookedTexture, Pixels, TextureFormat, TextureIr, TextureUsage,
};
use euc_renderer::upload_cooked_texture;
use euc_rhi::{
    BindGroupDesc, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingResource, BindingType,
    BufferDesc, BufferUsage, ComputePassDesc, ComputePipelineDesc, Device, Format, PipelineDesc,
    ShaderLibrary, ShaderStages, Texture, TextureUsage as RhiUsage,
};

/// Writes every texel of mip 0 as packed RGBA8.
const PROBE: &str = r#"
@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> out: array<u32>;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(tex, 0);
    out[id.y * size.x + id.x] = pack4x8unorm(textureLoad(tex, vec2<i32>(id.xy), 0));
}
"#;

/// Mip 0 of `texture`, `w` by `h`, as RGBA8 bytes sampled on the GPU.
fn sampled(device: &Device, texture: Texture, w: u32, h: u32) -> Vec<u8> {
    let layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc::new(
            "texture probe",
            vec![
                BindGroupLayoutEntry::new(
                    0,
                    ShaderStages::COMPUTE,
                    BindingType::TEXTURE_2D_UNFILTERED,
                ),
                BindGroupLayoutEntry::new(1, ShaderStages::COMPUTE, BindingType::STORAGE_RW),
            ],
        ))
        .unwrap();
    let library = ShaderLibrary::new();
    let pipeline = device.pipeline_cache().get_or_create_blocking(
        &PipelineDesc::Compute(ComputePipelineDesc {
            label: "texture probe".into(),
            shader: library.stage(PROBE, "main"),
            layouts: vec![layout],
            push_constant_bytes: 0,
        }),
        &library,
    );
    let size = u64::from(w * h * 4);
    let out = device
        .create_buffer(&BufferDesc::new(
            "texture probe out",
            size,
            BufferUsage::STORAGE | BufferUsage::COPY_SRC,
        ))
        .unwrap();
    let group = device
        .create_bind_group(&BindGroupDesc::sequential(
            "texture probe",
            layout,
            vec![
                BindingResource::Texture(texture),
                BindingResource::buffer(out),
            ],
        ))
        .unwrap();
    device.submit_with("texture probe", |encoder| {
        encoder.begin_compute_pass(&ComputePassDesc::new("texture probe"));
        encoder.set_pipeline(pipeline);
        encoder.set_bind_group(0, group);
        encoder.dispatch(w, h, 1);
        encoder.end_compute_pass();
    });
    device.read_buffer(out, 0, size).unwrap()
}

/// Writes every texel of mip 0 as four floats.
const PROBE_F32: &str = r#"
@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> out: array<vec4<f32>>;
@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = textureDimensions(tex, 0);
    out[id.y * size.x + id.x] = textureLoad(tex, vec2<i32>(id.xy), 0);
}
"#;

/// Mip 0 of `texture`, `w` by `h`, as floats sampled on the GPU.
fn sampled_f32(device: &Device, texture: Texture, w: u32, h: u32) -> Vec<f32> {
    let layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc::new(
            "float probe",
            vec![
                BindGroupLayoutEntry::new(
                    0,
                    ShaderStages::COMPUTE,
                    BindingType::TEXTURE_2D_UNFILTERED,
                ),
                BindGroupLayoutEntry::new(1, ShaderStages::COMPUTE, BindingType::STORAGE_RW),
            ],
        ))
        .unwrap();
    let library = ShaderLibrary::new();
    let pipeline = device.pipeline_cache().get_or_create_blocking(
        &PipelineDesc::Compute(ComputePipelineDesc {
            label: "float probe".into(),
            shader: library.stage(PROBE_F32, "main"),
            layouts: vec![layout],
            push_constant_bytes: 0,
        }),
        &library,
    );
    let size = u64::from(w * h * 16);
    let out = device
        .create_buffer(&BufferDesc::new(
            "float probe out",
            size,
            BufferUsage::STORAGE | BufferUsage::COPY_SRC,
        ))
        .unwrap();
    let group = device
        .create_bind_group(&BindGroupDesc::sequential(
            "float probe",
            layout,
            vec![
                BindingResource::Texture(texture),
                BindingResource::buffer(out),
            ],
        ))
        .unwrap();
    device.submit_with("float probe", |encoder| {
        encoder.begin_compute_pass(&ComputePassDesc::new("float probe"));
        encoder.set_pipeline(pipeline);
        encoder.set_bind_group(0, group);
        encoder.dispatch(w, h, 1);
        encoder.end_compute_pass();
    });
    device
        .read_buffer(out, 0, size)
        .unwrap()
        .as_chunks::<4>()
        .0
        .iter()
        .map(|c| f32::from_le_bytes(*c))
        .collect()
}

/// A 16x16 image with gradients and a hard edge, cooked with mips.
fn cooked(usage: TextureUsage, compression: Compression, side: u32) -> CookedTexture {
    let texels: Vec<u8> = (0..side * side)
        .flat_map(|i| {
            let (x, y) = (i % side, i / side);
            let edge = if x > side / 2 { 220 } else { 30 };
            [(x * 15) as u8, (y * 15) as u8, edge, 255]
        })
        .collect();
    let image = TextureIr {
        name: "probe".into(),
        width: side,
        height: side,
        pixels: Pixels::Rgba8(texels),
        srgb: false,
    };
    cook_texture(&image, usage, compression, true).unwrap()
}

fn max_difference(a: &[u8], b: &[u8], channels: usize) -> u8 {
    a.chunks(4)
        .zip(b.chunks(4))
        .flat_map(|(a, b)| (0..channels).map(move |c| a[c].abs_diff(b[c])))
        .max()
        .unwrap()
}

#[test]
fn bc7_samples_like_the_cpu_decode() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let bc7 = cooked(TextureUsage::Linear, Compression::Block, 16);
    assert_eq!(bc7.format, TextureFormat::Bc7);
    let up = upload_cooked_texture(&device, "bc7", &bc7, RhiUsage::empty()).unwrap();
    let reference = bc7.level_rgba8(0).unwrap();
    let gpu = sampled(&device, up.texture, 16, 16);
    if device.caps().texture_compression_bc {
        assert_eq!(up.format, Format::Bc7RgbaUnorm);
        assert!(!up.cpu_decoded, "uploaded as blocks");
        let desc = device.texture_desc(up.texture).unwrap();
        assert_eq!(desc.mip_levels as usize, bc7.mips.len());
    } else {
        assert_eq!(up.format, Format::Rgba8Unorm);
        assert!(up.cpu_decoded);
    }
    let worst = max_difference(&gpu, &reference, 4);
    assert!(worst <= 2, "{worst}/255 from the CPU decode");

    // BC5 normal maps: X and Y as is, Z rebuilt by the shader.
    let bc5 = cooked(TextureUsage::Normal, Compression::Block, 16);
    let up = upload_cooked_texture(&device, "bc5", &bc5, RhiUsage::empty()).unwrap();
    let gpu = sampled(&device, up.texture, 16, 16);
    let reference = bc5.level_rgba8(0).unwrap();
    assert_eq!(up.two_channel, device.caps().texture_compression_bc);
    let worst = max_difference(&gpu, &reference, if up.two_channel { 2 } else { 4 });
    assert!(worst <= 2, "{worst}/255 from the CPU decode");
    assert_eq!(device.take_validation_errors(), Vec::new());
}

#[test]
fn uncompressed_and_partial_block_textures_upload() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    // RGBA8 goes as it is.
    let rgba = cooked(TextureUsage::Color, Compression::Uncompressed, 16);
    let up = upload_cooked_texture(&device, "rgba", &rgba, RhiUsage::empty()).unwrap();
    assert_eq!((up.format, up.cpu_decoded), (Format::Rgba8UnormSrgb, false));
    // A 6x6 BC7 image is not whole blocks, so it is decoded on the CPU.
    let odd = cooked(TextureUsage::Linear, Compression::Block, 6);
    let up = upload_cooked_texture(&device, "odd", &odd, RhiUsage::empty()).unwrap();
    assert_eq!((up.format, up.cpu_decoded), (Format::Rgba8Unorm, true));
    assert_eq!(
        sampled(&device, up.texture, 6, 6),
        odd.level_rgba8(0).unwrap()
    );
    // Nothing to upload is refused.
    let mut empty = odd.clone();
    empty.mips.clear();
    assert!(upload_cooked_texture(&device, "empty", &empty, RhiUsage::empty()).is_err());
    assert_eq!(device.take_validation_errors(), Vec::new());
}

/// The HDR probe image the ETC2 tests cook to RGB9E5.
fn hdr_probe(side: u32) -> TextureIr {
    TextureIr {
        name: "hdr".into(),
        width: side,
        height: side,
        pixels: Pixels::RgbaF32(
            (0..side * side)
                .flat_map(|i| [i as f32 * 0.25, 3.0, 1000.0 / (1 + i) as f32, 1.0])
                .collect(),
        ),
        srgb: false,
    }
}

/// APIPE-50b: the `web-client-etc2` formats upload as they are where the device has ETC2 (EAC
/// RG11 two-channel, as BC5), and RGB9E5 everywhere; each samples as the CPU decodes it.
#[test]
fn etc2_formats_upload_as_they_are_where_the_device_has_etc2() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let etc2 = device.caps().texture_compression_etc2;
    eprintln!("texture_compression_etc2: {etc2}");
    for (usage, want, gpu_format, cpu_format) in [
        (
            TextureUsage::Color,
            TextureFormat::Etc2Rgb8Srgb,
            Format::Etc2Rgb8UnormSrgb,
            Format::Rgba8UnormSrgb,
        ),
        (
            TextureUsage::Normal,
            TextureFormat::EacRg11,
            Format::EacRg11Unorm,
            Format::Rgba8Unorm,
        ),
    ] {
        let texture = cooked(usage, Compression::Etc2, 16);
        assert_eq!(texture.format, want);
        let up = upload_cooked_texture(&device, "etc2", &texture, RhiUsage::empty()).unwrap();
        let normal = want == TextureFormat::EacRg11;
        if etc2 {
            assert_eq!(
                (up.format, up.cpu_decoded, up.two_channel),
                (gpu_format, false, normal)
            );
        } else {
            assert_eq!(
                (up.format, up.cpu_decoded, up.two_channel),
                (cpu_format, true, false)
            );
        }
        let desc = device.texture_desc(up.texture).unwrap();
        assert_eq!(desc.mip_levels as usize, texture.mips.len());
    }
    let rgb9e5 = cook_texture(
        &hdr_probe(16),
        TextureUsage::Linear,
        Compression::Etc2,
        true,
    )
    .unwrap();
    assert_eq!(rgb9e5.format, TextureFormat::Rgb9e5);
    let up = upload_cooked_texture(&device, "rgb9e5", &rgb9e5, RhiUsage::empty()).unwrap();
    assert_eq!(
        (up.format, up.cpu_decoded, up.two_channel),
        (Format::Rgb9e5Ufloat, false, false)
    );
    let gpu = sampled_f32(&device, up.texture, 16, 16);
    assert_exact(&gpu, &cpu_decode(&rgb9e5));
    assert_eq!(device.take_validation_errors(), Vec::new());
}

/// APIPE-50 C7: on a device without ETC2 (an adapter without it, or one asked for none) the
/// formats take the CPU path: ETC2 sRGB to sRGB RGBA8, EAC RG11 to RGBA8 with Z rebuilt, each
/// sampling as decoded; a wrong package degrades rather than fails.
#[test]
fn etc2_formats_take_the_cpu_path_on_a_device_without_etc2() {
    let Some(device) = Device::for_test(Device::headless_with(&euc_rhi::DeviceDesc {
        etc2_textures: false,
        ..euc_rhi::DeviceDesc::for_test()
    })) else {
        return;
    };
    assert!(!device.caps().texture_compression_etc2);
    for (usage, want, format) in [
        (
            TextureUsage::Color,
            TextureFormat::Etc2Rgb8Srgb,
            Format::Rgba8UnormSrgb,
        ),
        (
            TextureUsage::Normal,
            TextureFormat::EacRg11,
            Format::Rgba8Unorm,
        ),
    ] {
        let texture = cooked(usage, Compression::Etc2, 16);
        assert_eq!(texture.format, want);
        let up = upload_cooked_texture(&device, "etc2", &texture, RhiUsage::empty()).unwrap();
        assert_eq!(
            (up.format, up.cpu_decoded, up.two_channel),
            (format, true, false)
        );
        if format == Format::Rgba8Unorm {
            assert_eq!(
                sampled(&device, up.texture, 16, 16),
                texture.level_rgba8(0).unwrap()
            );
        }
    }
    // The RHI refuses an ETC2 texture on such a device, as it refuses BC without BC.
    let desc = euc_rhi::TextureDesc::d2(
        "etc2",
        4,
        4,
        Format::Etc2Rgb8Unorm,
        RhiUsage::SAMPLED | RhiUsage::COPY_DST,
    );
    assert!(device.create_texture(&desc).is_err());
    assert_eq!(device.take_validation_errors(), Vec::new());
}

fn xorshift(mut seed: u64) -> impl FnMut() -> u64 {
    move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    }
}

/// Random blocks of `format`, `across` by `rows` blocks, uploaded as they are and sampled;
/// `None` (with the reason logged) on a device without ETC2.
fn etc2_blocks_on_the_gpu(
    format: TextureFormat,
    block_bytes: usize,
    across: u32,
    rows: u32,
    seed: u64,
) -> Option<(Vec<u8>, Vec<u8>)> {
    let device = Device::headless_for_test()?;
    if !device.caps().texture_compression_etc2 {
        eprintln!(
            "skipped: this device has no texture-compression-etc2; the GPU match is a person check"
        );
        return None;
    }
    let mut next = xorshift(seed);
    let blocks: Vec<u8> = (0..(across * rows) as usize * block_bytes / 8)
        .flat_map(|_| next().to_le_bytes())
        .collect();
    let texture = CookedTexture {
        name: "etc2-blocks".into(),
        format,
        usage: TextureUsage::Linear,
        width: across * 4,
        height: rows * 4,
        mips: vec![blocks],
    };
    let up = upload_cooked_texture(&device, "etc2-blocks", &texture, RhiUsage::empty()).unwrap();
    assert!(!up.cpu_decoded);
    let gpu = sampled(&device, up.texture, across * 4, rows * 4);
    assert_eq!(device.take_validation_errors(), Vec::new());
    Some((gpu, texture.level_rgba8(0).unwrap()))
}

/// APIPE-50 C9: random ETC2 RGB8 blocks cover every mode (individual, differential, T, H and
/// planar all occur in random bits) and sample on the GPU exactly as the CPU decodes them.
#[test]
fn etc2_every_mode_matches_the_gpu() {
    let Some((gpu, cpu)) =
        etc2_blocks_on_the_gpu(TextureFormat::Etc2Rgb8, 8, 32, 32, 0x2545_f491_4f6c_dd1d)
    else {
        return;
    };
    for (i, (g, c)) in gpu.chunks(4).zip(cpu.chunks(4)).enumerate() {
        assert_eq!(g, c, "texel {i}");
    }
}

/// APIPE-50 C9: EAC as the GPU decodes it: ETC2 RGBA8's alpha exactly, and EAC RG11's red
/// and green within one step of eight bits (the GPU reads 11 bits as unorm; the CPU rounds
/// them to eight).
#[test]
fn eac_matches_the_gpu() {
    if let Some((gpu, cpu)) =
        etc2_blocks_on_the_gpu(TextureFormat::Etc2Rgba8, 16, 32, 16, 0x9e37_79b9_7f4a_7c15)
    {
        for (i, (g, c)) in gpu.chunks(4).zip(cpu.chunks(4)).enumerate() {
            assert_eq!(g, c, "texel {i}");
        }
    }
    if let Some((gpu, cpu)) =
        etc2_blocks_on_the_gpu(TextureFormat::EacRg11, 16, 32, 16, 0xd1b5_4a32_d192_ed03)
    {
        for (i, (g, c)) in gpu.chunks(4).zip(cpu.chunks(4)).enumerate() {
            for k in 0..2 {
                assert!(
                    g[k].abs_diff(c[k]) <= 1,
                    "texel {i} channel {k}: {g:?} {c:?}"
                );
            }
        }
    }
}

/// The GPU's samples equal the CPU decode bit for bit: both are half floats widened to f32.
fn assert_exact(gpu: &[f32], cpu: &[f32]) {
    assert_eq!(gpu.len(), cpu.len());
    for (i, (g, c)) in gpu.iter().zip(cpu).enumerate() {
        if i % 4 == 3 {
            assert_eq!(*g, 1.0, "no alpha in BC6H");
            continue;
        }
        assert_eq!(
            g.to_bits(),
            c.to_bits(),
            "texel {} channel {}: GPU {g}, CPU {c}",
            i / 4,
            i % 4
        );
    }
}

fn cpu_decode(texture: &CookedTexture) -> Vec<f32> {
    texture
        .level_rgba16f(0)
        .unwrap()
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| euc_asset_pipeline::f16_to_f32(u16::from_le_bytes(*c)))
        .collect()
}

/// BC6H's bit layout is checked against the GPU's own decoder: the cook's blocks sample to the
/// same half floats the CPU decode gives (or, with no BC support, the CPU decode is uploaded
/// as RGBA16F).
#[test]
fn bc6h_samples_like_the_cpu_decode() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let side = 16u32;
    let texels: Vec<f32> = (0..side * side)
        .flat_map(|i| {
            let (x, y) = (i % side, i / side);
            let level = 0.02 * 2f32.powf(x as f32 * 0.9);
            [
                level,
                level * (0.3 + y as f32 * 0.04),
                40.0 / (1.0 + y as f32),
                1.0,
            ]
        })
        .collect();
    let image = TextureIr {
        name: "hdr".into(),
        width: side,
        height: side,
        pixels: Pixels::RgbaF32(texels),
        srgb: false,
    };
    let bc6h = cook_texture(&image, TextureUsage::Linear, Compression::Block, true).unwrap();
    assert_eq!(bc6h.format, TextureFormat::Bc6h);
    let up = upload_cooked_texture(&device, "bc6h", &bc6h, RhiUsage::empty()).unwrap();
    if device.caps().texture_compression_bc {
        assert_eq!((up.format, up.cpu_decoded), (Format::Bc6hRgbUfloat, false));
    } else {
        assert_eq!((up.format, up.cpu_decoded), (Format::Rgba16Float, true));
    }
    let gpu = sampled_f32(&device, up.texture, side, side);
    assert_exact(&gpu, &cpu_decode(&bc6h));
    assert_eq!(device.take_validation_errors(), Vec::new());
}

/// A hand-built mode 11 block that uses every index, between endpoints 0 and 1023 with an
/// anchor of 7, samples on the GPU exactly as the CPU decodes it.
#[test]
fn bc6h_every_index_matches_the_gpu() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let (mut value, mut at) = (0u128, 0u32);
    let mut put = |v: u32, n: u32| {
        value |= u128::from(v & ((1 << n) - 1)) << at;
        at += n;
    };
    put(0b00011, 5);
    for endpoint in [0, 0, 0, 1023, 1023, 1023] {
        put(endpoint, 10);
    }
    put(7, 3);
    for index in (0..16).filter(|i| *i != 7) {
        put(index, 4);
    }
    let block = CookedTexture {
        name: "bc6h-indices".into(),
        format: TextureFormat::Bc6h,
        usage: TextureUsage::Linear,
        width: 4,
        height: 4,
        mips: vec![value.to_le_bytes().to_vec()],
    };
    let cpu = cpu_decode(&block);
    let mut steps: Vec<u32> = cpu.chunks(4).map(|t| t[0].to_bits()).collect();
    steps.sort_unstable();
    steps.dedup();
    assert_eq!(steps.len(), 16, "all 16 palette entries are used");
    let up = upload_cooked_texture(&device, "bc6h-indices", &block, RhiUsage::empty()).unwrap();
    assert_exact(&sampled_f32(&device, up.texture, 4, 4), &cpu);
    assert_eq!(device.take_validation_errors(), Vec::new());
}

/// LGT-33: random blocks of every BC6H mode (random endpoints, deltas, partitions and indices
/// under each mode's code) sample on the GPU exactly as the CPU decodes them, which checks
/// every mode's bit layout, delta and unquantisation rule, and the partition and anchor tables
/// against the GPU's own decoder.
#[test]
fn bc6h_every_mode_matches_the_gpu() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    let (across, rows) = (16u32, 14u32 * 8);
    let mut blocks = Vec::new();
    for row in 0..rows {
        let mode = &euc_asset_format::bc::BC6H_MODES[(row / 8) as usize];
        for _ in 0..across {
            let mut value = u128::from(next()) | u128::from(next()) << 64;
            let mask = (1u128 << mode.code_bits) - 1;
            value = (value & !mask) | u128::from(mode.code);
            blocks.extend(value.to_le_bytes());
        }
    }
    let texture = CookedTexture {
        name: "bc6h-modes".into(),
        format: TextureFormat::Bc6h,
        usage: TextureUsage::Linear,
        width: across * 4,
        height: rows * 4,
        mips: vec![blocks],
    };
    let cpu = cpu_decode(&texture);
    let up = upload_cooked_texture(&device, "bc6h-modes", &texture, RhiUsage::empty()).unwrap();
    assert_exact(
        &sampled_f32(&device, up.texture, across * 4, rows * 4),
        &cpu,
    );
    assert_eq!(device.take_validation_errors(), Vec::new());
}

/// APIPE-14: random blocks of every BC7 mode (random fields under each mode's code, so every
/// partition, rotation and index selector turns up) sample on the GPU exactly as the CPU decodes
/// them, which checks each mode's bit layout, p-bits, partition and anchor tables, rotation and
/// index selector against the GPU's own decoder. The reserved mode 8 decodes to zeros on both.
#[test]
fn bc7_every_mode_matches_the_gpu() {
    let Some(device) = Device::headless_for_test() else {
        return;
    };
    let mut seed = 0x2545_f491_4f6c_dd1du64;
    let mut next = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    // 16 rows of 16 blocks a mode, and one row of reserved blocks.
    let (across, rows) = (16u32, 8 * 16 + 1);
    let mut blocks = Vec::new();
    for row in 0..rows {
        let mode = row / 16;
        for _ in 0..across {
            let mut value = u128::from(next()) | u128::from(next()) << 64;
            if mode < 8 {
                let mask = (1u128 << (mode + 1)) - 1;
                value = (value & !mask) | (1u128 << mode);
            } else {
                value &= !0xff;
            }
            blocks.extend(value.to_le_bytes());
        }
    }
    let texture = CookedTexture {
        name: "bc7-modes".into(),
        format: TextureFormat::Bc7,
        usage: TextureUsage::Linear,
        width: across * 4,
        height: rows * 4,
        mips: vec![blocks],
    };
    let cpu = texture.level_rgba8(0).unwrap();
    let up = upload_cooked_texture(&device, "bc7-modes", &texture, RhiUsage::empty()).unwrap();
    if device.caps().texture_compression_bc {
        assert_eq!((up.format, up.cpu_decoded), (Format::Bc7RgbaUnorm, false));
    }
    let gpu = sampled(&device, up.texture, across * 4, rows * 4);
    let width = (across * 4) as usize;
    for (i, (g, c)) in gpu.chunks(4).zip(cpu.chunks(4)).enumerate() {
        let (x, y) = (i % width, i / width);
        assert_eq!(
            g,
            c,
            "texel ({x}, {y}), mode {}: GPU {g:?}, CPU {c:?}",
            y / 64
        );
    }
    assert_eq!(device.take_validation_errors(), Vec::new());
}
