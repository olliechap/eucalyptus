//! Cooked textures upload to the GPU as their blocks (APIPE-01), on whatever adapter is present
//! (lavapipe in CI). Returns early when there is no adapter.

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
    let Ok(device) = Device::headless() else {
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
    let Ok(device) = Device::headless() else {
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
