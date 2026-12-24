//! Helpers that build pipelines and bind groups through the public API and dispatch them. They take
//! their types from `target`, so a native backend's suite includes this file as it is.

#![allow(dead_code)]

use crate::target::*;
use crate::util::submit;

pub fn i32_bytes(values: &[i32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

pub fn f32_bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

pub fn floats(bytes: &[u8]) -> Vec<f32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect()
}

/// Compiles `desc` on the caller and checks it is ready.
pub fn ready(device: &Device, library: &ShaderLibrary, desc: PipelineDesc) -> PipelineHandle {
    let cache = device.pipeline_cache();
    let handle = cache.get_or_create_blocking(&desc, library);
    assert_eq!(
        cache.status(handle),
        PipelineStatus::Ready,
        "{:?}",
        cache.error(handle)
    );
    handle
}

/// A ready compute pipeline running `main` of `source`.
pub fn compute(
    device: &Device,
    library: &ShaderLibrary,
    source: &str,
    layouts: Vec<BindGroupLayout>,
) -> PipelineHandle {
    ready(
        device,
        library,
        PipelineDesc::Compute(ComputePipelineDesc {
            label: "cts.compute".into(),
            shader: library.stage(source, "main"),
            layouts,
            push_constant_bytes: 0,
        }),
    )
}

/// A layout of compute-visible bindings numbered 0, 1, 2...
pub fn layout(device: &Device, types: &[BindingType]) -> BindGroupLayout {
    layout_for(device, ShaderStages::COMPUTE, types)
}

pub fn layout_for(device: &Device, stages: ShaderStages, types: &[BindingType]) -> BindGroupLayout {
    let entries = types
        .iter()
        .enumerate()
        .map(|(i, ty)| BindGroupLayoutEntry::new(i as u32, stages, *ty))
        .collect();
    device
        .create_bind_group_layout(&BindGroupLayoutDesc::new("cts.layout", entries))
        .unwrap()
}

pub fn group(
    device: &Device,
    layout: BindGroupLayout,
    resources: Vec<BindingResource>,
) -> BindGroup {
    device
        .create_bind_group(&BindGroupDesc::sequential("cts.group", layout, resources))
        .unwrap()
}

/// Dispatches `pipeline` once with `groups` bound in order.
pub fn dispatch(device: &Device, pipeline: PipelineHandle, groups: &[BindGroup], size: [u32; 3]) {
    submit(device, |encoder| {
        encoder.begin_compute_pass(&ComputePassDesc::new("cts.dispatch"));
        encoder.set_pipeline(pipeline);
        for (i, group) in groups.iter().enumerate() {
            encoder.set_bind_group(i as u32, *group);
        }
        encoder.dispatch(size[0], size[1], size[2]);
        encoder.end_compute_pass();
    });
}

/// The RGBA bytes of pixel `(x, y)` in a tightly packed RGBA8 image `width` wide.
pub fn pixel(rgba: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
    let at = ((y * width + x) * 4) as usize;
    [rgba[at], rgba[at + 1], rgba[at + 2], rgba[at + 3]]
}

/// FNV-1a 64 over `bytes`, as the docs name it.
pub fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// A WGSL float literal.
pub fn lit(value: f32) -> String {
    format!("{value:?}")
}

/// A full-screen triangle at depth `z` whose fragments are `color`.
pub fn fullscreen_source(color: [f32; 4], z: f32) -> String {
    format!(
        "@vertex fn vs(@builtin(vertex_index) v: u32) -> @builtin(position) vec4<f32> {{\n\
         let x = f32(i32(v & 1u) * 4 - 1);\n\
         let y = f32(i32(v >> 1u) * 4 - 1);\n\
         return vec4<f32>(x, y, {z}, 1.0);\n\
         }}\n\
         @fragment fn fs() -> @location(0) vec4<f32> {{ return vec4<f32>({r}, {g}, {b}, {a}); }}\n",
        z = lit(z),
        r = lit(color[0]),
        g = lit(color[1]),
        b = lit(color[2]),
        a = lit(color[3]),
    )
}

/// A graphics description for [`fullscreen_source`], one `format` target, no depth.
pub fn fullscreen_desc(
    library: &ShaderLibrary,
    color: [f32; 4],
    z: f32,
    format: Format,
) -> GraphicsPipelineDesc {
    let source = fullscreen_source(color, z);
    let mut desc = GraphicsPipelineDesc::new("cts.fullscreen", library.stage(&source, "vs"));
    desc.fragment = Some(library.stage(&source, "fs"));
    desc.color_targets = vec![ColorTarget::new(format)];
    desc
}
