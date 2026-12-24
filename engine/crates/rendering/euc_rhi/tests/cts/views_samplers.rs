//! Texture views and samplers: view ranges as render targets and shader bindings, array,
//! cube and depth-aspect views, and sampler filtering, addressing and comparison as the GPU
//! applies them.

use crate::target::*;
use crate::util::*;

const USAGE: TextureUsage = TextureUsage::SAMPLED
    .union(TextureUsage::COPY_DST)
    .union(TextureUsage::COPY_SRC)
    .union(TextureUsage::COLOR_TARGET);

#[test]
fn single_views_name_one_mip_and_one_layer() {
    let desc = TextureViewDesc::single(2, 3);
    assert_eq!((desc.base_mip, desc.mip_count), (2, Some(1)));
    assert_eq!((desc.base_layer, desc.layer_count), (3, Some(1)));
    assert_eq!(desc.aspect, TextureAspect::All);
    let whole = TextureViewDesc::default();
    assert_eq!(
        (
            whole.base_mip,
            whole.mip_count,
            whole.base_layer,
            whole.layer_count
        ),
        (0, None, 0, None)
    );
    assert_eq!((whole.format, whole.dimension), (None, None));
}

#[test]
fn a_view_knows_its_texture_until_destroyed() {
    let Some(device) = device() else { return };
    let texture = target(&device, 4, 4, Format::Rgba8Unorm);
    let before = device.memory_report().views;
    let view = device
        .create_texture_view(texture, &TextureViewDesc::default())
        .unwrap();
    assert_eq!(device.view_texture(view), Some(texture));
    assert_eq!(device.memory_report().views, before + 1);
    device.destroy_texture_view(view);
    assert_eq!(device.view_texture(view), None);
}

#[test]
fn views_of_destroyed_textures_are_refused() {
    let Some(device) = device() else { return };
    let texture = target(&device, 4, 4, Format::Rgba8Unorm);
    device.destroy_texture(texture);
    let result = device.create_texture_view(texture, &TextureViewDesc::default());
    assert!(
        matches!(result, Err(RhiError::InvalidHandle(_))),
        "{:?}",
        result.err()
    );
}

#[test]
fn views_past_the_last_mip_or_layer_are_errors() {
    let Some(device) = device() else { return };
    let texture = device
        .create_texture(
            &TextureDesc::d2("cts.view", 4, 4, Format::Rgba8Unorm, USAGE)
                .with_mips(2)
                .with_layers(2),
        )
        .unwrap();
    assert!(device
        .create_texture_view(texture, &TextureViewDesc::single(2, 0))
        .is_err());
    assert!(device
        .create_texture_view(texture, &TextureViewDesc::single(0, 2))
        .is_err());
    let too_many = TextureViewDesc {
        mip_count: Some(3),
        ..TextureViewDesc::default()
    };
    assert!(device.create_texture_view(texture, &too_many).is_err());
    assert!(device
        .create_texture_view(texture, &TextureViewDesc::single(1, 1))
        .is_ok());
}

needs! {
    commands;
    #[test]
    fn a_mip_view_as_render_target_writes_only_that_mip() {
        let Some(device) = device() else { return };
        let texture = device
            .create_texture(&TextureDesc::d2("cts.mips", 4, 4, Format::Rgba8Unorm, USAGE).with_mips(2))
            .unwrap();
        let view = device
            .create_texture_view(texture, &TextureViewDesc::single(1, 0))
            .unwrap();
        clear(&device, view, [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(
            device.read_texture(texture, 1, 0).unwrap().bytes,
            [0, 255, 0, 255].repeat(4)
        );
        assert_eq!(
            device.read_texture(texture, 0, 0).unwrap().bytes,
            vec![0; 64]
        );
        no_errors(&device);
    }
}

needs! {
    commands;
    #[test]
    fn view_ref_mip_targets_one_layer() {
        let Some(device) = device() else { return };
        let texture = device
            .create_texture(
                &TextureDesc::d2("cts.layers", 2, 2, Format::Rgba8Unorm, USAGE).with_layers(3),
            )
            .unwrap();
        clear(
            &device,
            ViewRef::Mip {
                texture,
                mip: 0,
                layer: 2,
            },
            [0.0, 0.0, 1.0, 1.0],
        );
        assert_eq!(
            device.read_texture(texture, 0, 2).unwrap().bytes,
            [0, 0, 255, 255].repeat(4)
        );
        assert_eq!(
            device.read_texture(texture, 0, 0).unwrap().bytes,
            vec![0; 16]
        );
        assert_eq!(
            device.read_texture(texture, 0, 1).unwrap().bytes,
            vec![0; 16]
        );
    }
}

needs! {
    commands;
    #[test]
    fn view_ref_texture_is_mip_zero_layer_zero() {
        let Some(device) = device() else { return };
        let texture = device
            .create_texture(
                &TextureDesc::d2("cts.layers", 2, 2, Format::Rgba8Unorm, USAGE)
                    .with_mips(2)
                    .with_layers(2),
            )
            .unwrap();
        clear(&device, ViewRef::Texture(texture), [1.0, 1.0, 0.0, 1.0]);
        assert_eq!(
            device.read_texture(texture, 0, 0).unwrap().bytes,
            [255, 255, 0, 255].repeat(4)
        );
        assert_eq!(
            device.read_texture(texture, 0, 1).unwrap().bytes,
            vec![0; 16]
        );
        assert_eq!(
            device.read_texture(texture, 1, 0).unwrap().bytes,
            vec![0; 4]
        );
    }
}

/// Layers of 2×2 `R32Uint`, layer `k` filled with `k * 10 + 1`.
fn layered_uint(device: &Device, layers: u32) -> Texture {
    let texture = device
        .create_texture(
            &TextureDesc::d2("cts.layers", 2, 2, Format::R32Uint, USAGE).with_layers(layers as u16),
        )
        .unwrap();
    for layer in 0..layers {
        let region = TextureRegion {
            mip: 0,
            origin: [0, 0, layer],
            extent: [2, 2, 1],
            aspect: TextureAspect::All,
        };
        device
            .write_texture(texture, &region, &u32_bytes(&[layer * 10 + 1; 4]), None)
            .unwrap();
    }
    texture
}

#[test]
fn array_views_bind_every_layer() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let texture = layered_uint(&device, 3);
    let view = device
        .create_texture_view(
            texture,
            &TextureViewDesc {
                dimension: Some(ViewDimension::D2Array),
                ..TextureViewDesc::default()
            },
        )
        .unwrap();
    let layout = layout(
        &device,
        &[
            BindingType::SampledTexture {
                sample: SampleKind::Uint,
                dimension: ViewDimension::D2Array,
                multisampled: false,
            },
            BindingType::STORAGE_RW,
        ],
    );
    let pipeline = compute(
        &device,
        &library,
        r#"
@group(0) @binding(0) var tex: texture_2d_array<u32>;
@group(0) @binding(1) var<storage, read_write> out: array<u32>;
@compute @workgroup_size(1) fn main() {
    out[0] = textureNumLayers(tex);
    for (var i = 0u; i < 3u; i++) { out[i + 1u] = textureLoad(tex, vec2<i32>(1, 1), i32(i), 0).x; }
}"#,
        vec![layout],
    );
    let out = storage(&device, 16);
    let group = group(
        &device,
        layout,
        vec![BindingResource::View(view), BindingResource::buffer(out)],
    );
    dispatch(&device, pipeline, &[group], [1, 1, 1]);
    assert_eq!(read_words(&device, out, 4), [3, 1, 11, 21]);
}

#[test]
fn a_one_layer_view_binds_as_2d() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let texture = layered_uint(&device, 3);
    let view = device
        .create_texture_view(
            texture,
            &TextureViewDesc {
                dimension: Some(ViewDimension::D2),
                ..TextureViewDesc::single(0, 2)
            },
        )
        .unwrap();
    let layout = layout(
        &device,
        &[BindingType::TEXTURE_2D_UINT, BindingType::STORAGE_RW],
    );
    let pipeline = compute(
        &device,
        &library,
        r#"
@group(0) @binding(0) var tex: texture_2d<u32>;
@group(0) @binding(1) var<storage, read_write> out: array<u32>;
@compute @workgroup_size(1) fn main() { out[0] = textureLoad(tex, vec2<i32>(0, 1), 0).x; }"#,
        vec![layout],
    );
    let out = storage(&device, 4);
    let group = group(
        &device,
        layout,
        vec![BindingResource::View(view), BindingResource::buffer(out)],
    );
    dispatch(&device, pipeline, &[group], [1, 1, 1]);
    assert_eq!(read_words(&device, out, 1), [21]);
}

#[test]
fn a_mip_range_view_sees_only_its_mips() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let desc = TextureDesc::d2("cts.mips", 4, 4, Format::R32Uint, USAGE).with_mips(3);
    let texture = device.create_texture(&desc).unwrap();
    for mip in 0..3u32 {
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
                &u32_bytes(&vec![100 + mip; (w * h) as usize]),
                None,
            )
            .unwrap();
    }
    let view = device
        .create_texture_view(
            texture,
            &TextureViewDesc {
                base_mip: 1,
                ..TextureViewDesc::default()
            },
        )
        .unwrap();
    let layout = layout(
        &device,
        &[BindingType::TEXTURE_2D_UINT, BindingType::STORAGE_RW],
    );
    let pipeline = compute(
        &device,
        &library,
        r#"
@group(0) @binding(0) var tex: texture_2d<u32>;
@group(0) @binding(1) var<storage, read_write> out: array<u32>;
@compute @workgroup_size(1) fn main() {
    out[0] = textureNumLevels(tex);
    out[1] = textureDimensions(tex, 0).x;
    out[2] = textureLoad(tex, vec2<i32>(0, 0), 0).x;
    out[3] = textureLoad(tex, vec2<i32>(0, 0), 1).x;
}"#,
        vec![layout],
    );
    let out = storage(&device, 16);
    let group = group(
        &device,
        layout,
        vec![BindingResource::View(view), BindingResource::buffer(out)],
    );
    dispatch(&device, pipeline, &[group], [1, 1, 1]);
    assert_eq!(read_words(&device, out, 4), [2, 2, 101, 102]);
}

#[test]
fn cube_views_sample_faces_in_axis_order() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let mut desc = TextureDesc::d2("cts.cube", 2, 2, Format::Rgba8Unorm, USAGE).with_layers(6);
    desc.dimension = TextureDimension::Cube;
    let cube = device.create_texture(&desc).unwrap();
    for face in 0..6u32 {
        let region = TextureRegion {
            mip: 0,
            origin: [0, 0, face],
            extent: [2, 2, 1],
            aspect: TextureAspect::All,
        };
        device
            .write_texture(
                cube,
                &region,
                &[face as u8 * 40 + 10, 0, 0, 255].repeat(4),
                None,
            )
            .unwrap();
    }
    let view = device
        .create_texture_view(
            cube,
            &TextureViewDesc {
                dimension: Some(ViewDimension::Cube),
                ..TextureViewDesc::default()
            },
        )
        .unwrap();
    let sampler = device
        .create_sampler(&SamplerDesc::nearest("cts.cube"))
        .unwrap();
    let layout = layout(
        &device,
        &[
            BindingType::SampledTexture {
                sample: SampleKind::Float { filterable: true },
                dimension: ViewDimension::Cube,
                multisampled: false,
            },
            BindingType::Sampler(SamplerKind::Filtering),
            BindingType::STORAGE_RW,
        ],
    );
    let pipeline = compute(
        &device,
        &library,
        r#"
@group(0) @binding(0) var tex: texture_cube<f32>;
@group(0) @binding(1) var smp: sampler;
@group(0) @binding(2) var<storage, read_write> out: array<u32>;
@compute @workgroup_size(1) fn main() {
    var dirs = array<vec3<f32>, 6>(
        vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(-1.0, 0.0, 0.0),
        vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(0.0, -1.0, 0.0),
        vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(0.0, 0.0, -1.0));
    for (var i = 0u; i < 6u; i++) {
        out[i] = pack4x8unorm(textureSampleLevel(tex, smp, dirs[i], 0.0)) & 0xffu;
    }
}"#,
        vec![layout],
    );
    let out = storage(&device, 24);
    let group = group(
        &device,
        layout,
        vec![
            BindingResource::View(view),
            BindingResource::Sampler(sampler),
            BindingResource::buffer(out),
        ],
    );
    dispatch(&device, pipeline, &[group], [1, 1, 1]);
    assert_eq!(read_words(&device, out, 6), [10, 50, 90, 130, 170, 210]);
}

needs! {
    commands;
    #[test]
    fn depth_only_views_of_depth_stencil_bind_their_depth() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let depth = device
            .create_texture(&TextureDesc::d2(
                "cts.ds",
                2,
                2,
                Format::Depth24PlusStencil8,
                TextureUsage::DEPTH_STENCIL | TextureUsage::SAMPLED,
            ))
            .unwrap();
        submit(&device, |encoder| {
            encoder.begin_render_pass(&RenderPassDesc {
                label: "cts.ds".into(),
                depth: Some(DepthAttachment {
                    stencil: Some((LoadOp::Clear(7), StoreOp::Store)),
                    ..DepthAttachment::clear(depth, 0.5)
                }),
                ..RenderPassDesc::default()
            });
            encoder.end_render_pass();
        });
        let view = device
            .create_texture_view(
                depth,
                &TextureViewDesc {
                    aspect: TextureAspect::DepthOnly,
                    ..TextureViewDesc::default()
                },
            )
            .unwrap();
        let layout = layout(&device, &[BindingType::DEPTH_2D, BindingType::STORAGE_RW]);
        let pipeline = compute(
            &device,
            &library,
            r#"
    @group(0) @binding(0) var tex: texture_depth_2d;
    @group(0) @binding(1) var<storage, read_write> out: array<f32>;
    @compute @workgroup_size(1) fn main() { out[0] = textureLoad(tex, vec2<i32>(1, 1), 0); }"#,
            vec![layout],
        );
        let out = storage(&device, 4);
        let group = group(
            &device,
            layout,
            vec![BindingResource::View(view), BindingResource::buffer(out)],
        );
        dispatch(&device, pipeline, &[group], [1, 1, 1]);
        let value = floats(&device.read_buffer(out, 0, 4).unwrap())[0];
        assert!((value - 0.5).abs() < 1e-4, "{value}");
        no_errors(&device);
    }
}

#[test]
fn sampler_desc_constructors_set_filters() {
    let linear = SamplerDesc::linear("cts.linear");
    assert_eq!(linear.label, "cts.linear");
    assert_eq!(
        (linear.mag_filter, linear.min_filter),
        (FilterMode::Linear, FilterMode::Linear)
    );
    assert_eq!(linear.compare, None);
    let nearest = SamplerDesc::nearest("cts.nearest");
    assert_eq!(
        (nearest.mag_filter, nearest.min_filter),
        (FilterMode::Nearest, FilterMode::Nearest)
    );
    assert_eq!(nearest.compare, None);
}

#[test]
fn samplers_are_counted_and_destroyed() {
    let Some(device) = device() else { return };
    let before = device.memory_report().samplers;
    let sampler = device
        .create_sampler(&SamplerDesc::linear("cts.count"))
        .unwrap();
    assert_eq!(device.memory_report().samplers, before + 1);
    device.destroy_sampler(sampler);
    let layout = layout(&device, &[BindingType::Sampler(SamplerKind::Filtering)]);
    let result = device.create_bind_group(&BindGroupDesc::sequential(
        "cts.stale",
        layout,
        vec![BindingResource::Sampler(sampler)],
    ));
    assert!(
        matches!(result, Err(RhiError::InvalidHandle(_))),
        "{:?}",
        result.err()
    );
}

#[test]
fn anisotropic_samplers_are_created() {
    let Some(device) = device() else { return };
    let desc = SamplerDesc {
        anisotropy: 16,
        mip_filter: FilterMode::Linear,
        ..SamplerDesc::linear("cts.aniso")
    };
    assert!(device.create_sampler(&desc).is_ok());
}

/// Samples a 4×1 texture whose red bytes are 10, 20, 30, 40 at each `u`, returning red bytes.
fn sample_row(device: &Device, desc: &SamplerDesc, us: &[f32]) -> Vec<u32> {
    let library = ShaderLibrary::new();
    let texture = device
        .create_texture(&TextureDesc::d2("cts.row", 4, 1, Format::Rgba8Unorm, USAGE))
        .unwrap();
    let texels: Vec<u8> = [10u8, 20, 30, 40]
        .iter()
        .flat_map(|r| [*r, 0, 0, 255])
        .collect();
    device
        .write_texture(texture, &TextureRegion::full(4, 1), &texels, None)
        .unwrap();
    let sampler = device.create_sampler(desc).unwrap();
    let layout = layout(
        device,
        &[
            BindingType::TEXTURE_2D,
            BindingType::Sampler(SamplerKind::Filtering),
            BindingType::STORAGE_RW,
        ],
    );
    let list = us.iter().map(|u| lit(*u)).collect::<Vec<_>>().join(", ");
    let source = format!(
        "@group(0) @binding(0) var tex: texture_2d<f32>;\n\
         @group(0) @binding(1) var smp: sampler;\n\
         @group(0) @binding(2) var<storage, read_write> out: array<u32>;\n\
         @compute @workgroup_size(1) fn main() {{\n\
         var us = array<f32, {n}>({list});\n\
         for (var i = 0u; i < {n}u; i++) {{\n\
         out[i] = pack4x8unorm(textureSampleLevel(tex, smp, vec2<f32>(us[i], 0.5), 0.0)) & 0xffu;\n\
         }}\n\
         }}\n",
        n = us.len(),
    );
    let pipeline = compute(device, &library, &source, vec![layout]);
    let out = storage(device, 4 * us.len() as u64);
    let group = group(
        device,
        layout,
        vec![
            BindingResource::Texture(texture),
            BindingResource::Sampler(sampler),
            BindingResource::buffer(out),
        ],
    );
    dispatch(device, pipeline, &[group], [1, 1, 1]);
    read_words(device, out, us.len() as u64)
}

#[test]
fn nearest_sampling_picks_the_texel_under_the_coordinate() {
    let Some(device) = device() else { return };
    let got = sample_row(&device, &SamplerDesc::nearest("cts"), &[0.1, 0.3, 0.6, 0.9]);
    assert_eq!(got, [10, 20, 30, 40]);
}

#[test]
fn linear_sampling_blends_neighbours() {
    let Some(device) = device() else { return };
    let got = sample_row(
        &device,
        &SamplerDesc::linear("cts"),
        &[0.125, 0.25, 0.5, 0.875],
    );
    let want = [10, 15, 25, 40];
    for (g, w) in got.iter().zip(want) {
        assert!(g.abs_diff(w) <= 1, "{got:?} vs {want:?}");
    }
}

#[test]
fn clamp_to_edge_holds_the_edge_texel() {
    let Some(device) = device() else { return };
    let desc = SamplerDesc {
        address: AddressMode::ClampToEdge,
        ..SamplerDesc::nearest("cts")
    };
    assert_eq!(sample_row(&device, &desc, &[-0.6, 1.1, 1.9]), [10, 40, 40]);
}

#[test]
fn repeat_wraps_coordinates() {
    let Some(device) = device() else { return };
    let desc = SamplerDesc {
        address: AddressMode::Repeat,
        ..SamplerDesc::nearest("cts")
    };
    assert_eq!(
        sample_row(&device, &desc, &[1.1, 1.6, -0.1, 2.35]),
        [10, 30, 40, 20]
    );
}

#[test]
fn mirror_repeat_reflects_coordinates() {
    let Some(device) = device() else { return };
    let desc = SamplerDesc {
        address: AddressMode::MirrorRepeat,
        ..SamplerDesc::nearest("cts")
    };
    // 1.1 mirrors to 0.9, 1.4 to 0.6, 2.1 to 0.1.
    assert_eq!(sample_row(&device, &desc, &[1.1, 1.4, 2.1]), [40, 30, 10]);
}

needs! {
    commands;
    #[test]
    fn comparison_samplers_compare_against_depth() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let depth = device
            .create_texture(&TextureDesc::d2(
                "cts.shadow",
                2,
                2,
                Format::Depth32Float,
                TextureUsage::DEPTH_STENCIL | TextureUsage::SAMPLED,
            ))
            .unwrap();
        submit(&device, |encoder| {
            encoder.begin_render_pass(&RenderPassDesc {
                label: "cts.shadow".into(),
                depth: Some(DepthAttachment::clear(depth, 0.5)),
                ..RenderPassDesc::default()
            });
            encoder.end_render_pass();
        });
        let sampler = device
            .create_sampler(&SamplerDesc {
                compare: Some(CompareFunction::Less),
                ..SamplerDesc::nearest("cts.shadow")
            })
            .unwrap();
        let layout = layout(
            &device,
            &[
                BindingType::DEPTH_2D,
                BindingType::Sampler(SamplerKind::Comparison),
                BindingType::STORAGE_RW,
            ],
        );
        let pipeline = compute(
            &device,
            &library,
            r#"
    @group(0) @binding(0) var tex: texture_depth_2d;
    @group(0) @binding(1) var smp: sampler_comparison;
    @group(0) @binding(2) var<storage, read_write> out: array<f32>;
    @compute @workgroup_size(1) fn main() {
        out[0] = textureSampleCompareLevel(tex, smp, vec2<f32>(0.5, 0.5), 0.25);
        out[1] = textureSampleCompareLevel(tex, smp, vec2<f32>(0.5, 0.5), 0.75);
    }"#,
            vec![layout],
        );
        let out = storage(&device, 8);
        let group = group(
            &device,
            layout,
            vec![
                BindingResource::Texture(depth),
                BindingResource::Sampler(sampler),
                BindingResource::buffer(out),
            ],
        );
        dispatch(&device, pipeline, &[group], [1, 1, 1]);
        assert_eq!(floats(&device.read_buffer(out, 0, 8).unwrap()), [1.0, 0.0]);
    }
}
