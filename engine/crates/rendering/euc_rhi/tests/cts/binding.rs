//! Bind groups and layouts: layout sharing and descriptions, buffer ranges, uniform, storage,
//! storage-texture and per-mip bindings, transient groups, bindless texture arrays where the
//! caps allow them, and bad groups refused as errors.

use crate::target::*;
use crate::util::*;

#[test]
fn binding_type_constants_name_their_shapes() {
    assert_eq!(
        BindingType::TEXTURE_2D,
        BindingType::SampledTexture {
            sample: SampleKind::Float { filterable: true },
            dimension: ViewDimension::D2,
            multisampled: false,
        }
    );
    assert_eq!(
        BindingType::TEXTURE_2D_UNFILTERED,
        BindingType::SampledTexture {
            sample: SampleKind::Float { filterable: false },
            dimension: ViewDimension::D2,
            multisampled: false,
        }
    );
    assert_eq!(
        BindingType::TEXTURE_2D_UINT,
        BindingType::SampledTexture {
            sample: SampleKind::Uint,
            dimension: ViewDimension::D2,
            multisampled: false,
        }
    );
    assert_eq!(
        BindingType::DEPTH_2D,
        BindingType::SampledTexture {
            sample: SampleKind::Depth,
            dimension: ViewDimension::D2,
            multisampled: false,
        }
    );
    assert_eq!(
        BindingType::STORAGE_READ,
        BindingType::StorageBuffer { read_only: true }
    );
    assert_eq!(
        BindingType::STORAGE_RW,
        BindingType::StorageBuffer { read_only: false }
    );
}

#[test]
fn layout_entries_and_descs_build_plainly() {
    let entry = BindGroupLayoutEntry::new(3, ShaderStages::FRAGMENT, BindingType::UniformBuffer);
    assert_eq!(
        (entry.binding, entry.visibility, entry.ty, entry.count),
        (3, ShaderStages::FRAGMENT, BindingType::UniformBuffer, None)
    );
    let desc = BindGroupLayoutDesc::new("cts", vec![entry]);
    assert_eq!(desc.label, "cts");
    assert_eq!(desc.entries, [entry]);
}

#[test]
fn whole_buffer_resources_have_no_range() {
    let Some(device) = device() else { return };
    let buffer = storage(&device, 64);
    assert_eq!(
        BindingResource::buffer(buffer),
        BindingResource::Buffer {
            buffer,
            offset: 0,
            size: None
        }
    );
}

#[test]
fn sequential_groups_number_from_zero() {
    let Some(device) = device() else { return };
    let (a, b, c) = (
        storage(&device, 16),
        storage(&device, 16),
        storage(&device, 16),
    );
    let layout = layout(&device, &[BindingType::STORAGE_RW; 3]);
    let desc = BindGroupDesc::sequential(
        "cts.seq",
        layout,
        vec![
            BindingResource::buffer(a),
            BindingResource::buffer(b),
            BindingResource::buffer(c),
        ],
    );
    assert_eq!(desc.label, "cts.seq");
    assert_eq!(desc.layout, layout);
    let bindings: Vec<u32> = desc.entries.iter().map(|e| e.binding).collect();
    assert_eq!(bindings, [0, 1, 2]);
    assert_eq!(desc.entries[1].resource, BindingResource::buffer(b));
}

#[test]
fn different_layouts_get_different_handles() {
    let Some(device) = device() else { return };
    let a = layout(&device, &[BindingType::STORAGE_RW]);
    let b = layout(&device, &[BindingType::STORAGE_READ]);
    let c = layout_for(&device, ShaderStages::ALL, &[BindingType::STORAGE_READ]);
    assert_ne!(b, c);
    assert_ne!(a, b);
    assert_ne!(a, c);
    assert_eq!(a, layout(&device, &[BindingType::STORAGE_RW]));
}

#[test]
fn layouts_return_their_description() {
    let Some(device) = device() else { return };
    let desc = BindGroupLayoutDesc::new(
        "cts.desc",
        vec![
            BindGroupLayoutEntry::new(0, ShaderStages::VERTEX_FRAGMENT, BindingType::UniformBuffer),
            BindGroupLayoutEntry::new(2, ShaderStages::FRAGMENT, BindingType::TEXTURE_2D),
            BindGroupLayoutEntry::new(
                5,
                ShaderStages::FRAGMENT,
                BindingType::Sampler(SamplerKind::Filtering),
            ),
        ],
    );
    let layout = device.create_bind_group_layout(&desc).unwrap();
    let back = device.bind_group_layout_desc(layout).unwrap();
    assert_eq!(back.entries, desc.entries);
}

#[test]
fn identical_layouts_count_once() {
    let Some(device) = device() else { return };
    let before = device.memory_report().bind_group_layouts;
    let types = [
        BindingType::STORAGE_READ,
        BindingType::UniformBuffer,
        BindingType::STORAGE_RW,
    ];
    let a = layout(&device, &types);
    let b = layout(&device, &types);
    assert_eq!(a, b);
    assert_eq!(device.memory_report().bind_group_layouts, before + 1);
}

#[test]
fn bind_groups_are_counted_and_destroyed() {
    let Some(device) = device() else { return };
    let layout = layout(&device, &[BindingType::STORAGE_RW]);
    let buffer = storage(&device, 16);
    let before = device.memory_report().bind_groups;
    let group = group(&device, layout, vec![BindingResource::buffer(buffer)]);
    assert_eq!(device.memory_report().bind_groups, before + 1);
    device.destroy_bind_group(group);
    device.wait_idle().unwrap();
    device.collect_garbage();
    assert_eq!(device.memory_report().bind_groups, before);
}

/// Copies `n` words from binding 0 to binding 1.
const COPY_WORDS: &str = r#"
@group(0) @binding(0) var<storage, read> src: array<u32>;
@group(0) @binding(1) var<storage, read_write> dst: array<u32>;
@compute @workgroup_size(1) fn main() {
    dst[0] = arrayLength(&src);
    for (var i = 0u; i < arrayLength(&src); i++) { dst[i + 1u] = src[i]; }
}"#;

#[test]
fn buffer_ranges_bind_only_their_bytes() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let values: Vec<u32> = (0..128).collect();
    let src = init(&device, RW, &u32_bytes(&values));
    let dst = storage(&device, 64);
    let layout = layout(
        &device,
        &[BindingType::STORAGE_READ, BindingType::STORAGE_RW],
    );
    let pipeline = compute(&device, &library, COPY_WORDS, vec![layout]);
    let group = group(
        &device,
        layout,
        vec![
            BindingResource::Buffer {
                buffer: src,
                offset: 256,
                size: Some(16),
            },
            BindingResource::buffer(dst),
        ],
    );
    dispatch(&device, pipeline, &[group], [1, 1, 1]);
    assert_eq!(read_words(&device, dst, 5), [4, 64, 65, 66, 67]);
}

#[test]
fn a_range_without_a_size_reaches_the_end() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let values: Vec<u32> = (0..68).collect();
    let src = init(&device, RW, &u32_bytes(&values));
    let dst = storage(&device, 64);
    let layout = layout(
        &device,
        &[BindingType::STORAGE_READ, BindingType::STORAGE_RW],
    );
    let pipeline = compute(&device, &library, COPY_WORDS, vec![layout]);
    let group = group(
        &device,
        layout,
        vec![
            BindingResource::Buffer {
                buffer: src,
                offset: 256,
                size: None,
            },
            BindingResource::buffer(dst),
        ],
    );
    dispatch(&device, pipeline, &[group], [1, 1, 1]);
    assert_eq!(read_words(&device, dst, 5), [4, 64, 65, 66, 67]);
}

#[test]
fn a_range_past_the_end_is_refused() {
    let Some(device) = device() else { return };
    let src = storage(&device, 256);
    let layout = layout(&device, &[BindingType::STORAGE_READ]);
    let result = device.create_bind_group(&BindGroupDesc::sequential(
        "cts.range",
        layout,
        vec![BindingResource::Buffer {
            buffer: src,
            offset: 0,
            size: Some(512),
        }],
    ));
    assert!(result.is_err());
}

#[test]
fn two_groups_bind_at_their_indices() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let input = init(&device, RW, &u32_bytes(&[5, 6]));
    let output = storage(&device, 8);
    let read = layout(&device, &[BindingType::STORAGE_READ]);
    let write = layout(&device, &[BindingType::STORAGE_RW]);
    let pipeline = compute(
        &device,
        &library,
        r#"
@group(0) @binding(0) var<storage, read> src: array<u32>;
@group(1) @binding(0) var<storage, read_write> dst: array<u32>;
@compute @workgroup_size(1) fn main() { dst[0] = src[1] * 10u; dst[1] = src[0] * 10u; }"#,
        vec![read, write],
    );
    let groups = [
        group(&device, read, vec![BindingResource::buffer(input)]),
        group(&device, write, vec![BindingResource::buffer(output)]),
    ];
    dispatch(&device, pipeline, &groups, [1, 1, 1]);
    assert_eq!(read_words(&device, output, 2), [60, 50]);
}

#[test]
fn rebinding_a_group_between_dispatches_switches_resources() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let layout = layout(&device, &[BindingType::STORAGE_RW]);
    let pipeline = compute(
        &device,
        &library,
        r#"
@group(0) @binding(0) var<storage, read_write> dst: array<u32>;
@compute @workgroup_size(1) fn main() { dst[0] = dst[0] + 1u; }"#,
        vec![layout],
    );
    let (a, b) = (storage(&device, 4), storage(&device, 4));
    let (ga, gb) = (
        group(&device, layout, vec![BindingResource::buffer(a)]),
        group(&device, layout, vec![BindingResource::buffer(b)]),
    );
    submit(&device, |encoder| {
        encoder.begin_compute_pass(&ComputePassDesc::new("cts.rebind"));
        encoder.set_pipeline(pipeline);
        encoder.set_bind_group(0, ga);
        encoder.dispatch(1, 1, 1);
        encoder.set_bind_group(0, gb);
        encoder.dispatch(1, 1, 1);
        encoder.dispatch(1, 1, 1);
        encoder.end_compute_pass();
    });
    assert_eq!(read_words(&device, a, 1), [1]);
    assert_eq!(read_words(&device, b, 1), [2]);
}

#[test]
fn storage_textures_take_compute_writes() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let texture = device
        .create_texture(&TextureDesc::d2(
            "cts.storage",
            4,
            4,
            Format::R32Float,
            TextureUsage::STORAGE | TextureUsage::COPY_SRC,
        ))
        .unwrap();
    let layout = layout(
        &device,
        &[BindingType::StorageTexture {
            format: Format::R32Float,
            access: StorageAccess::WriteOnly,
            dimension: ViewDimension::D2,
        }],
    );
    let pipeline = compute(
        &device,
        &library,
        r#"
@group(0) @binding(0) var img: texture_storage_2d<r32float, write>;
@compute @workgroup_size(4, 4) fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    textureStore(img, vec2<i32>(id.xy), vec4<f32>(f32(id.x) + f32(id.y) * 4.0, 0.0, 0.0, 1.0));
}"#,
        vec![layout],
    );
    let group = group(&device, layout, vec![BindingResource::Texture(texture)]);
    dispatch(&device, pipeline, &[group], [1, 1, 1]);
    let data = device.read_texture(texture, 0, 0).unwrap();
    let values: Vec<f32> = floats(&data.bytes);
    assert_eq!(values, (0..16).map(|v| v as f32).collect::<Vec<_>>());
}

#[test]
fn texture_mip_bindings_write_one_mip() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let texture = device
        .create_texture(
            &TextureDesc::d2(
                "cts.mip",
                4,
                4,
                Format::R32Float,
                TextureUsage::STORAGE | TextureUsage::COPY_SRC,
            )
            .with_mips(2),
        )
        .unwrap();
    let layout = layout(
        &device,
        &[BindingType::StorageTexture {
            format: Format::R32Float,
            access: StorageAccess::WriteOnly,
            dimension: ViewDimension::D2,
        }],
    );
    let pipeline = compute(
        &device,
        &library,
        r#"
@group(0) @binding(0) var img: texture_storage_2d<r32float, write>;
@compute @workgroup_size(1) fn main() {
    let size = textureDimensions(img);
    for (var y = 0u; y < size.y; y++) {
        for (var x = 0u; x < size.x; x++) { textureStore(img, vec2<u32>(x, y), vec4<f32>(f32(size.x) * 10.0)); }
    }
}"#,
        vec![layout],
    );
    let group = group(
        &device,
        layout,
        vec![BindingResource::TextureMip { texture, mip: 1 }],
    );
    dispatch(&device, pipeline, &[group], [1, 1, 1]);
    assert_eq!(
        floats(&device.read_texture(texture, 1, 0).unwrap().bytes),
        [20.0; 4]
    );
    assert_eq!(
        floats(&device.read_texture(texture, 0, 0).unwrap().bytes),
        [0.0; 16]
    );
}

#[test]
fn transient_groups_bind_for_one_pass() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let layout = layout(
        &device,
        &[BindingType::STORAGE_READ, BindingType::STORAGE_RW],
    );
    let pipeline = compute(&device, &library, COPY_WORDS, vec![layout]);
    let src = init(&device, RW, &u32_bytes(&[8, 9]));
    let dst = storage(&device, 12);
    let groups_before = device.memory_report().bind_groups;
    submit(&device, |encoder| {
        encoder.begin_compute_pass(&ComputePassDesc::new("cts.transient"));
        encoder.set_pipeline(pipeline);
        encoder.bind_transient(
            0,
            &BindGroupDesc::sequential(
                "cts.transient",
                layout,
                vec![BindingResource::buffer(src), BindingResource::buffer(dst)],
            ),
        );
        encoder.dispatch(1, 1, 1);
        encoder.end_compute_pass();
    });
    assert_eq!(read_words(&device, dst, 3), [2, 8, 9]);
    device.wait_idle().unwrap();
    device.collect_garbage();
    assert_eq!(
        device.memory_report().bind_groups,
        groups_before,
        "nothing to destroy"
    );
    no_errors(&device);
}

#[test]
fn a_group_missing_an_entry_is_refused() {
    let Some(device) = device() else { return };
    let layout = layout(
        &device,
        &[BindingType::STORAGE_READ, BindingType::STORAGE_RW],
    );
    let buffer = storage(&device, 16);
    let result = device.create_bind_group(&BindGroupDesc::sequential(
        "cts.missing",
        layout,
        vec![BindingResource::buffer(buffer)],
    ));
    assert!(result.is_err());
}

#[test]
fn a_resource_of_the_wrong_kind_is_refused() {
    let Some(device) = device() else { return };
    let layout = layout(&device, &[BindingType::STORAGE_RW]);
    let sampler = device.create_sampler(&SamplerDesc::nearest("cts")).unwrap();
    let texture = target(&device, 4, 4, Format::Rgba8Unorm);
    for resource in [
        BindingResource::Sampler(sampler),
        BindingResource::Texture(texture),
    ] {
        let result = device.create_bind_group(&BindGroupDesc::sequential(
            "cts.kind",
            layout,
            vec![resource],
        ));
        assert!(result.is_err());
    }
}

#[test]
fn a_destroyed_buffer_cannot_join_a_group() {
    let Some(device) = device() else { return };
    let layout = layout(&device, &[BindingType::STORAGE_RW]);
    let buffer = storage(&device, 16);
    device.destroy_buffer(buffer);
    let result = device.create_bind_group(&BindGroupDesc::sequential(
        "cts.stale",
        layout,
        vec![BindingResource::buffer(buffer)],
    ));
    assert!(
        matches!(result, Err(RhiError::InvalidHandle(_))),
        "{:?}",
        result.err()
    );
}

#[test]
fn binding_a_destroyed_group_is_an_invalid_handle() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let layout = layout(&device, &[BindingType::STORAGE_RW]);
    let pipeline = compute(
        &device,
        &library,
        "@group(0) @binding(0) var<storage, read_write> d: array<u32>;\n@compute @workgroup_size(1) fn main() { d[0] = 1u; }",
        vec![layout],
    );
    let buffer = storage(&device, 4);
    let group = group(&device, layout, vec![BindingResource::buffer(buffer)]);
    device.destroy_bind_group(group);
    device.take_validation_errors();
    dispatch(&device, pipeline, &[group], [1, 1, 1]);
    assert!(error_kinds(&device).contains(&ValidationKind::InvalidHandle));
    assert_eq!(read_words(&device, buffer, 1), [0]);
}

const BINDLESS: &str = r#"
enable wgpu_binding_array;
@group(0) @binding(0) var textures: binding_array<texture_2d<u32>>;
@group(0) @binding(1) var<storage, read_write> out: array<u32>;
@compute @workgroup_size(4) fn main(@builtin(local_invocation_index) i: u32) {
    out[i] = textureLoad(textures[i], vec2<i32>(0, 0), 0).x;
}"#;

fn bindless_textures(device: &Device, n: u32) -> Vec<Texture> {
    (0..n)
        .map(|k| {
            let texture = device
                .create_texture(&TextureDesc::d2(
                    "cts.bindless",
                    1,
                    1,
                    Format::R32Uint,
                    TextureUsage::SAMPLED | TextureUsage::COPY_DST,
                ))
                .unwrap();
            device
                .write_texture(
                    texture,
                    &TextureRegion::full(1, 1),
                    &u32_bytes(&[1000 + k]),
                    None,
                )
                .unwrap();
            texture
        })
        .collect()
}

fn bindless_layout(device: &Device, count: u32) -> BindGroupLayout {
    device
        .create_bind_group_layout(&BindGroupLayoutDesc::new(
            "cts.bindless",
            vec![
                BindGroupLayoutEntry {
                    count: Some(count),
                    ..BindGroupLayoutEntry::new(
                        0,
                        ShaderStages::COMPUTE,
                        BindingType::TEXTURE_2D_UINT,
                    )
                },
                BindGroupLayoutEntry::new(1, ShaderStages::COMPUTE, BindingType::STORAGE_RW),
            ],
        ))
        .unwrap()
}

#[test]
fn bindless_arrays_index_textures_per_invocation() {
    let Some(device) = device() else { return };
    if !device.caps().bindless {
        return;
    }
    let library = ShaderLibrary::new();
    let layout = bindless_layout(&device, 4);
    let pipeline = compute(&device, &library, BINDLESS, vec![layout]);
    let out = storage(&device, 16);
    let group = group(
        &device,
        layout,
        vec![
            BindingResource::TextureArray(bindless_textures(&device, 4)),
            BindingResource::buffer(out),
        ],
    );
    dispatch(&device, pipeline, &[group], [1, 1, 1]);
    assert_eq!(read_words(&device, out, 4), [1000, 1001, 1002, 1003]);
}

#[test]
fn bindless_arrays_may_be_partly_bound() {
    let Some(device) = device() else { return };
    if !device.caps().bindless {
        return;
    }
    let library = ShaderLibrary::new();
    let layout = bindless_layout(&device, 64);
    let pipeline = compute(&device, &library, BINDLESS, vec![layout]);
    let out = storage(&device, 16);
    let group = group(
        &device,
        layout,
        vec![
            BindingResource::TextureArray(bindless_textures(&device, 4)),
            BindingResource::buffer(out),
        ],
    );
    dispatch(&device, pipeline, &[group], [1, 1, 1]);
    assert_eq!(read_words(&device, out, 4), [1000, 1001, 1002, 1003]);
}

#[test]
fn bindless_capacity_fits_the_constant() {
    let Some(device) = device() else { return };
    if !device.caps().bindless {
        return;
    }
    assert_eq!(MAX_BINDLESS_TEXTURES, 16_384);
    // A layout as large as the device allows is created.
    bindless_layout(
        &device,
        device
            .caps()
            .max_bindless_resources
            .min(MAX_BINDLESS_TEXTURES),
    );
}
