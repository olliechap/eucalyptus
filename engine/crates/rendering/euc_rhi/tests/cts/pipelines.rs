//! Pipelines and the in-memory pipeline cache: content hashes, the shader library, pipeline
//! keys, blocking and background compiles, reuse by key, failures reported as status, stats,
//! prewarm, and push constants where the caps allow them.

use std::hash::Hasher;

use crate::target::*;
use crate::util::*;

const EMPTY: &str = "@compute @workgroup_size(1) fn main() {}";

fn compute_desc(library: &ShaderLibrary, label: &str, source: &str) -> PipelineDesc {
    PipelineDesc::Compute(ComputePipelineDesc {
        label: label.into(),
        shader: library.stage(source, "main"),
        layouts: Vec::new(),
        push_constant_bytes: 0,
    })
}

#[test]
fn content_hashes_are_fnv1a_64() {
    assert_eq!(ContentHash::of(b"").0, 0xcbf2_9ce4_8422_2325);
    assert_eq!(ContentHash::of(b"a").0, 0xaf63_dc4c_8601_ec8c);
    assert_eq!(ContentHash::of(b"foobar").0, 0x8594_4171_f739_67e8);
    let text = b"@compute @workgroup_size(1) fn main() {}";
    assert_eq!(ContentHash::of(text).0, fnv1a(text));
}

#[test]
fn the_stable_hasher_is_fnv1a_64() {
    let mut hasher = StableHasher::default();
    hasher.write(b"foo");
    hasher.write(b"bar");
    assert_eq!(hasher.finish(), fnv1a(b"foobar"));
    assert_eq!(StableHasher::default().finish(), fnv1a(b""));
}

#[test]
fn the_library_dedupes_sources() {
    let library = ShaderLibrary::new();
    assert!(library.is_empty());
    let a = library.add_wgsl(EMPTY);
    let again = library.add_wgsl(EMPTY);
    let b = library.add_wgsl("@compute @workgroup_size(2) fn main() {}");
    assert_eq!(a, again);
    assert_ne!(a, b);
    assert_eq!(library.len(), 2);
    assert!(!library.is_empty());
}

#[test]
fn the_library_serves_wgsl_bytes_by_hash() {
    let library = ShaderLibrary::new();
    let hash = library.add_wgsl(EMPTY);
    let bytes = library.bytecode(hash, BytecodeTarget::Wgsl).unwrap();
    assert_eq!(&bytes[..], EMPTY.as_bytes());
    assert!(library
        .bytecode(ContentHash(hash.0 ^ 1), BytecodeTarget::Wgsl)
        .is_none());
}

#[test]
fn stages_name_the_added_source_and_entry() {
    let library = ShaderLibrary::new();
    let stage = library.stage(EMPTY, "main");
    assert_eq!(stage.bytecode, library.add_wgsl(EMPTY));
    assert_eq!(stage.entry, "main");
    assert_eq!(library.len(), 1);
}

#[test]
fn graphics_desc_new_starts_bare() {
    let library = ShaderLibrary::new();
    let vertex = library.stage(&fullscreen_source([1.0; 4], 0.5), "vs");
    let desc = GraphicsPipelineDesc::new("cts.bare", vertex.clone());
    assert_eq!(desc.label, "cts.bare");
    assert_eq!(desc.vertex, vertex);
    assert_eq!(desc.fragment, None);
    assert!(desc.vertex_buffers.is_empty());
    assert_eq!(desc.raster.topology, PrimitiveTopology::TriangleList);
    assert_eq!(desc.depth, None);
    assert!(desc.color_targets.is_empty());
    assert!(desc.layouts.is_empty());
    assert_eq!(desc.push_constant_bytes, 0);
}

#[test]
fn state_defaults() {
    let raster = RasterState::default();
    assert_eq!(raster.topology, PrimitiveTopology::TriangleList);
    assert_eq!(raster.cull, CullMode::None);
    assert_eq!(raster.front_face, FrontFace::Ccw);
    assert_eq!(raster.polygon, PolygonMode::Fill);
    let target = ColorTarget::new(Format::Rgba16Float);
    assert_eq!(
        (target.format, target.blend, target.write_mask),
        (Format::Rgba16Float, None, 0b1111)
    );
    let blended = ColorTarget::blended(Format::Rgba8Unorm, BlendMode::Additive);
    assert_eq!(blended.blend, Some(BlendMode::Additive));
    assert_eq!(blended.write_mask, 0b1111);
}

#[test]
fn reverse_z_lets_nearer_values_win() {
    let depth = DepthState::reverse_z(Format::Depth32Float, true);
    assert_eq!(depth.format, Format::Depth32Float);
    assert!(depth.write);
    assert!(matches!(
        depth.compare,
        CompareFunction::Greater | CompareFunction::GreaterEqual
    ));
    assert!(!DepthState::reverse_z(Format::Depth16Unorm, false).write);
}

#[test]
fn keys_ignore_the_label() {
    let library = ShaderLibrary::new();
    let a = compute_desc(&library, "a", EMPTY);
    let b = compute_desc(&library, "b", EMPTY);
    assert_eq!(a.label(), "a");
    assert_eq!(a.key(), b.key());
    assert_eq!(a.key(), compute_desc(&library, "a", EMPTY).key());
}

#[test]
fn keys_follow_compute_content() {
    let library = ShaderLibrary::new();
    let base = compute_desc(&library, "k", EMPTY);
    let other_source = compute_desc(&library, "k", "@compute @workgroup_size(2) fn main() {}");
    let PipelineDesc::Compute(mut push) = base.clone() else {
        unreachable!()
    };
    push.push_constant_bytes = 16;
    let PipelineDesc::Compute(mut entry) = base.clone() else {
        unreachable!()
    };
    entry.shader.entry = "other".into();
    let keys = [
        base.key(),
        other_source.key(),
        PipelineDesc::Compute(push).key(),
        PipelineDesc::Compute(entry).key(),
    ];
    for (i, a) in keys.iter().enumerate() {
        for b in &keys[i + 1..] {
            assert_ne!(a, b);
        }
    }
}

#[test]
fn keys_follow_graphics_state() {
    let library = ShaderLibrary::new();
    let base = fullscreen_desc(&library, [1.0; 4], 0.5, Format::Rgba8Unorm);
    let mut variants = vec![base.clone()];
    let mut v = base.clone();
    v.raster.cull = CullMode::Back;
    variants.push(v);
    let mut v = base.clone();
    v.raster.topology = PrimitiveTopology::LineList;
    variants.push(v);
    let mut v = base.clone();
    v.color_targets = vec![ColorTarget::blended(Format::Rgba8Unorm, BlendMode::Alpha)];
    variants.push(v);
    let mut v = base.clone();
    v.color_targets = vec![ColorTarget::new(Format::Rgba16Float)];
    variants.push(v);
    let mut v = base.clone();
    v.depth = Some(DepthState::reverse_z(Format::Depth32Float, true));
    variants.push(v);
    let mut v = base.clone();
    v.samples = 4;
    variants.push(v);
    let keys: Vec<PipelineKey> = variants
        .into_iter()
        .map(|d| PipelineDesc::Graphics(d).key())
        .collect();
    for (i, a) in keys.iter().enumerate() {
        for b in &keys[i + 1..] {
            assert_ne!(a, b);
        }
    }
}

#[test]
fn blocking_compiles_are_ready_with_their_key_and_label() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let desc = compute_desc(&library, "cts.blocking", EMPTY);
    let cache = device.pipeline_cache();
    let handle = cache.get_or_create_blocking(&desc, &library);
    assert_eq!(cache.status(handle), PipelineStatus::Ready);
    assert_eq!(cache.key(handle), Some(desc.key()));
    assert_eq!(cache.label(handle).as_deref(), Some("cts.blocking"));
    assert_eq!(cache.error(handle), None);
    assert!(cache.stats().blocking_compiles >= 1);
}

#[test]
fn background_compiles_leave_pending() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let desc = compute_desc(
        &library,
        "cts.background",
        "@compute @workgroup_size(3) fn main() {}",
    );
    let cache = device.pipeline_cache();
    let handle = cache.get_or_create(&desc, &library);
    assert_eq!(cache.wait(handle, WAIT), PipelineStatus::Ready);
    assert_eq!(cache.status(handle), PipelineStatus::Ready);
    let stats = cache.stats();
    assert!(stats.background_compiles >= 1, "{stats:?}");
    assert_eq!(stats.pending, 0);
}

#[test]
fn one_key_one_pipeline() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let cache = device.pipeline_cache();
    let first = cache.get_or_create_blocking(&compute_desc(&library, "one", EMPTY), &library);
    let before = cache.stats();
    let second = cache.get_or_create(&compute_desc(&library, "two", EMPTY), &library);
    let third = cache.get_or_create_blocking(&compute_desc(&library, "three", EMPTY), &library);
    assert_eq!(first, second);
    assert_eq!(first, third);
    let after = cache.stats();
    assert_eq!(after.entries, before.entries);
    assert_eq!(after.hits, before.hits + 2);
    assert_eq!(after.misses, before.misses);
}

#[test]
fn new_keys_count_as_misses_and_entries() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let cache = device.pipeline_cache();
    let before = cache.stats();
    let pipelines_before = device.memory_report().pipelines;
    for n in 1..=3 {
        let source = format!("@compute @workgroup_size({n}, 2) fn main() {{}}");
        cache.get_or_create_blocking(&compute_desc(&library, "miss", &source), &library);
    }
    let after = cache.stats();
    assert_eq!(after.entries, before.entries + 3);
    assert_eq!(after.misses, before.misses + 3);
    assert_eq!(after.ready, before.ready + 3);
    assert_eq!(device.memory_report().pipelines, pipelines_before + 3);
}

#[test]
fn many_threads_asking_for_one_pipeline_share_it() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let desc = compute_desc(
        &library,
        "cts.shared",
        "@compute @workgroup_size(5) fn main() {}",
    );
    let handles: Vec<PipelineHandle> = std::thread::scope(|scope| {
        let joins: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    device
                        .pipeline_cache()
                        .get_or_create_blocking(&desc, &library)
                })
            })
            .collect();
        joins.into_iter().map(|j| j.join().unwrap()).collect()
    });
    assert!(handles.iter().all(|h| *h == handles[0]));
    assert_eq!(
        device.pipeline_cache().status(handles[0]),
        PipelineStatus::Ready
    );
}

fn failed(device: &Device, library: &ShaderLibrary, desc: &PipelineDesc) {
    let cache = device.pipeline_cache();
    let handle = cache.get_or_create_blocking(desc, library);
    assert_eq!(cache.status(handle), PipelineStatus::Failed);
    let message = cache.error(handle).expect("a failed pipeline says why");
    assert!(!message.is_empty());
}

#[test]
fn an_unknown_entry_point_fails() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let PipelineDesc::Compute(mut desc) = compute_desc(&library, "cts.entry", EMPTY) else {
        unreachable!()
    };
    desc.shader.entry = "missing".into();
    failed(&device, &library, &PipelineDesc::Compute(desc));
}

#[test]
fn missing_bytecode_fails() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let empty = ShaderLibrary::new();
    // The stage names a hash the source passed to the cache does not hold.
    let desc = compute_desc(
        &library,
        "cts.missing",
        "@compute @workgroup_size(7) fn main() {}",
    );
    failed(&device, &empty, &desc);
}

#[test]
fn a_shader_using_bindings_its_layouts_lack_fails() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let desc = compute_desc(
        &library,
        "cts.layout",
        "@group(0) @binding(0) var<storage, read_write> d: array<u32>;\n@compute @workgroup_size(1) fn main() { d[0] = 1u; }",
    );
    failed(&device, &library, &desc);
}

needs! {
    commands;
    #[test]
    fn a_broken_graphics_pipeline_fails() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let source = "@vertex fn vs() -> @builtin(position) vec4<f32> { return 1.0; }";
        let desc = GraphicsPipelineDesc::new("cts.broken", library.stage(source, "vs"));
        failed(&device, &library, &PipelineDesc::Graphics(desc));
    }
}

#[test]
fn failures_are_counted_and_waits_return_failed() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let cache = device.pipeline_cache();
    let before = cache.stats().failed;
    let handle = cache.get_or_create(&compute_desc(&library, "cts.fail", "fn main( {"), &library);
    assert_eq!(cache.wait(handle, WAIT), PipelineStatus::Failed);
    assert_eq!(cache.stats().failed, before + 1);
}

#[test]
fn prewarm_counts_the_ready_ones() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let descs = vec![
        compute_desc(&library, "p1", "@compute @workgroup_size(9) fn main() {}"),
        compute_desc(&library, "p2", "@compute @workgroup_size(10) fn main() {}"),
        compute_desc(&library, "broken", "@compute fn main( {"),
        compute_desc(&library, "p3", "@compute @workgroup_size(11) fn main() {}"),
    ];
    assert_eq!(device.pipeline_cache().prewarm(&descs, &library), 3);
    for desc in &descs[..2] {
        let handle = device.pipeline_cache().get_or_create(desc, &library);
        assert_eq!(
            device.pipeline_cache().status(handle),
            PipelineStatus::Ready
        );
    }
}

needs! {
    commands;
    #[test]
    fn a_failed_pipeline_skips_its_draws() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let mut desc = GraphicsPipelineDesc::new("cts.bad", library.stage("@vertex fn vs( {", "vs"));
        desc.color_targets = vec![ColorTarget::new(Format::Rgba8Unorm)];
        let handle = device
            .pipeline_cache()
            .get_or_create_blocking(&PipelineDesc::Graphics(desc), &library);
        let target = target(&device, 4, 4, Format::Rgba8Unorm);
        device.take_validation_errors();
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.begin_render_pass(&RenderPassDesc {
            label: "cts.bad".into(),
            color: vec![ColorAttachment::clear(target, [0.0, 0.0, 1.0, 1.0])],
            ..RenderPassDesc::default()
        });
        encoder.set_pipeline(handle);
        encoder.draw(3, 1, 0, 0);
        encoder.draw(3, 1, 0, 0);
        encoder.end_render_pass();
        let list = encoder.finish();
        assert_eq!((list.stats().draws, list.stats().skipped), (0, 2));
        assert!(error_kinds(&device).contains(&ValidationKind::PipelineNotReady));
        device
            .queue(QueueKind::Graphics)
            .submit(vec![list], &[], &[])
            .unwrap();
        assert_eq!(
            pixel(&device.read_texture_rgba8(target).unwrap(), 4, 1, 1),
            [0, 0, 255, 255]
        );
    }
}

needs! {
    commands;
    #[test]
    fn vertex_only_pipelines_write_depth() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let source = fullscreen_source([0.0; 4], 0.75);
        let mut desc = GraphicsPipelineDesc::new("cts.depth_only", library.stage(&source, "vs"));
        desc.depth = Some(DepthState {
            format: Format::Depth32Float,
            write: true,
            compare: CompareFunction::Always,
            bias: 0,
            bias_slope_scale: 0.0,
        });
        let pipeline = ready(&device, &library, PipelineDesc::Graphics(desc));
        let depth = device
            .create_texture(&TextureDesc::d2(
                "cts.depth",
                4,
                4,
                Format::Depth32Float,
                TextureUsage::DEPTH_STENCIL | TextureUsage::COPY_SRC,
            ))
            .unwrap();
        submit(&device, |encoder| {
            encoder.begin_render_pass(&RenderPassDesc {
                label: "cts.depth_only".into(),
                depth: Some(DepthAttachment::clear(depth, 0.0)),
                ..RenderPassDesc::default()
            });
            encoder.set_pipeline(pipeline);
            encoder.draw(3, 1, 0, 0);
            encoder.end_render_pass();
        });
        for v in device.read_texture_f32(depth).unwrap() {
            assert!((v[0] - 0.75).abs() < 1e-6, "{v:?}");
        }
    }
}

const PUSH: &str = r#"
var<immediate> pc: vec4<u32>;
@group(0) @binding(0) var<storage, read_write> out: array<u32>;
@compute @workgroup_size(1) fn main() { out[0] = pc.x + pc.y; out[1] = pc.z * pc.w; }"#;

fn push_pipeline(
    device: &Device,
    library: &ShaderLibrary,
    layout: BindGroupLayout,
) -> PipelineHandle {
    ready(
        device,
        library,
        PipelineDesc::Compute(ComputePipelineDesc {
            label: "cts.push".into(),
            shader: library.stage(PUSH, "main"),
            layouts: vec![layout],
            push_constant_bytes: 16,
        }),
    )
}

#[test]
fn push_constants_reach_the_shader() {
    let Some(device) = device() else { return };
    if device.caps().push_constant_bytes < 16 {
        return;
    }
    let library = ShaderLibrary::new();
    let layout = layout(&device, &[BindingType::STORAGE_RW]);
    let pipeline = push_pipeline(&device, &library, layout);
    let out = storage(&device, 8);
    let group = group(&device, layout, vec![BindingResource::buffer(out)]);
    submit(&device, |encoder| {
        encoder.begin_compute_pass(&ComputePassDesc::new("cts.push"));
        encoder.set_pipeline(pipeline);
        encoder.set_bind_group(0, group);
        encoder.push_constants(&u32_bytes(&[3, 4, 5, 6]));
        encoder.dispatch(1, 1, 1);
        encoder.end_compute_pass();
    });
    assert_eq!(read_words(&device, out, 2), [7, 30]);
    no_errors(&device);
}

#[test]
fn push_constants_past_the_declared_size_are_reported() {
    let Some(device) = device() else { return };
    if device.caps().push_constant_bytes < 16 {
        return;
    }
    let library = ShaderLibrary::new();
    let layout = layout(&device, &[BindingType::STORAGE_RW]);
    let pipeline = push_pipeline(&device, &library, layout);
    let mut encoder = device.encoder(QueueKind::Graphics);
    encoder.begin_compute_pass(&ComputePassDesc::new("cts.push"));
    encoder.set_pipeline(pipeline);
    encoder.push_constants(&[0; 32]);
    encoder.push_constants(&[0; 132]);
    encoder.end_compute_pass();
    drop(encoder.finish());
    assert_eq!(
        error_kinds(&device),
        [ValidationKind::PushConstants, ValidationKind::PushConstants]
    );
}
