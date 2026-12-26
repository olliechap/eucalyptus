//! GPU tests. Each returns early when the machine has no adapter (CI without a GPU driver).

use std::time::Duration;

use euc_rhi::*;

fn device() -> Option<Device> {
    Device::headless_for_test()
}

fn readable(device: &Device, label: &str, size: u64) -> Buffer {
    device
        .create_buffer(&BufferDesc::new(
            label,
            size,
            BufferUsage::STORAGE | BufferUsage::COPY_SRC | BufferUsage::COPY_DST,
        ))
        .unwrap()
}

fn words(bytes: &[u8]) -> Vec<u32> {
    bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| u32::from_le_bytes(*b))
        .collect()
}

#[test]
fn adapters_report_caps_as_json() {
    let Some(device) = device() else { return };
    let info = device.info();
    assert!(!info.name.is_empty());
    let json = device.info_json();
    assert!(json.starts_with('{') && json.contains("\"caps\":{"));
    assert!(
        device.caps().compute,
        "every wgpu adapter we use runs compute"
    );
    assert_eq!(device.caps().tier, FeatureTier::T0);
    // The device asks for the WebGPU defaults or the adapter's better limits, so a storage
    // binding sees at least 128 MiB.
    let binding = device.caps().max_storage_buffer_binding_size;
    assert!(binding >= 128 << 20, "{binding}");
    assert!(json.contains(&format!("\"max_storage_buffer_binding_size\":{binding}")));
    assert!(!probe().is_empty());
}

/// RHI-33: the async constructor a page awaits makes, off the web, the device the blocking one
/// makes, and it draws.
#[test]
fn the_async_device_matches_the_blocking_one() {
    let Some(blocking) = device() else { return };
    let made = pollster::block_on(async {
        let instance = Instance::new_async(&InstanceDesc::default()).await?;
        let adapter = instance.best_adapter().ok_or(RhiError::NoAdapter)?;
        instance
            .create_device_async(adapter, &DeviceDesc::for_test())
            .await
    });
    let Some(device) = Device::for_test(made) else {
        return;
    };
    assert_eq!(device.info(), blocking.info());
    assert_eq!(device.caps(), blocking.caps());
    let buffer = readable(&device, "async", 8);
    device.write_buffer(buffer, 0, &[9, 8, 7, 6]).unwrap();
    assert_eq!(device.read_buffer(buffer, 0, 4).unwrap(), [9, 8, 7, 6]);
}

/// How many times a test waits for the GPU to go idle before it gives up on a readback. Each
/// wait blocks until the queue is empty, so this counts steps, not time.
const READBACK_ROUNDS: usize = 8;

#[test]
fn buffers_upload_and_read_back() {
    let Some(device) = device() else { return };
    let buffer = readable(&device, "bytes", 16);
    device.write_buffer(buffer, 0, &[1, 2, 3, 4, 5, 6]).unwrap();
    device.write_buffer(buffer, 8, &7u32.to_le_bytes()).unwrap();
    let back = device.read_buffer(buffer, 0, 12).unwrap();
    assert_eq!(&back[..6], &[1, 2, 3, 4, 5, 6]);
    assert_eq!(&back[6..8], &[0, 0], "short writes pad with zeros");
    assert_eq!(&back[8..12], &7u32.to_le_bytes());
    assert!(
        device.write_buffer(buffer, 12, &[0; 8]).is_err(),
        "overrun is an error"
    );

    let mut readback = device.read_buffer_async(buffer, 8, 4).unwrap();
    let mut bytes = None;
    for _ in 0..READBACK_ROUNDS {
        device.poll();
        if let Some(result) = readback.try_take() {
            bytes = Some(result.unwrap());
            break;
        }
        // Blocks until the GPU has finished, which is what the readback waits for.
        device.wait_idle().unwrap();
    }
    let Some(bytes) = bytes else {
        panic!("the readback did not land after {READBACK_ROUNDS} waits for idle")
    };
    assert_eq!(bytes, 7u32.to_le_bytes());
}

/// VER-40: a texture read without waiting gives the blocking read's texels, rows packed, once
/// the GPU has finished and the device has been polled.
#[test]
fn a_texture_reads_back_without_waiting() {
    let Some(device) = device() else { return };
    // Five texels a row: the copy's rows are padded to 256 bytes, the texels' are not.
    let (w, h) = (5u32, 3u32);
    let texture = device
        .create_texture(&TextureDesc::d2(
            "read async",
            w,
            h,
            Format::Bgra8Unorm,
            TextureUsage::COPY_SRC | TextureUsage::COPY_DST | TextureUsage::SAMPLED,
        ))
        .unwrap();
    let texels: Vec<u8> = (0..w * h * 4).map(|i| i as u8).collect();
    device
        .write_texture(
            texture,
            &TextureRegion {
                mip: 0,
                origin: [0, 0, 0],
                extent: [w, h, 1],
                aspect: TextureAspect::All,
            },
            &texels,
            None,
        )
        .unwrap();
    let blocking = device.read_texture(texture, 0, 0).unwrap();
    let mut read = device.read_texture_async(texture, 0, 0).unwrap();
    let mut data = None;
    for _ in 0..READBACK_ROUNDS {
        device.poll();
        if let Some(result) = read.try_take() {
            data = Some(result.unwrap());
            break;
        }
        device.wait_idle().unwrap();
    }
    let Some(data) = data else {
        panic!("the texture read did not land after {READBACK_ROUNDS} waits for idle")
    };
    assert_eq!(data, blocking);
    assert_eq!((data.width, data.height), (w, h));
    assert_eq!(data.bytes, texels);
    assert!(read.try_take().is_none(), "a read is taken once");
    // A texture that cannot be copied from is refused before anything is submitted.
    let sampled = device
        .create_texture(&TextureDesc::d2(
            "not readable",
            4,
            4,
            Format::Rgba8Unorm,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        ))
        .unwrap();
    assert!(device.read_texture_async(sampled, 0, 0).is_err());
}

const TRIANGLE: &str = r#"
struct Out { @builtin(position) clip: vec4<f32>, @location(0) color: vec4<f32> }
@vertex fn vs(@location(0) pos: vec2<f32>, @location(1) color: vec4<f32>) -> Out {
    var out: Out;
    out.clip = vec4<f32>(pos, 0.5, 1.0);
    out.color = color;
    return out;
}
@fragment fn fs(in: Out) -> @location(0) vec4<f32> { return in.color; }
"#;

fn triangle_pipeline(device: &Device, library: &ShaderLibrary, depth: bool) -> PipelineHandle {
    let mut desc = GraphicsPipelineDesc::new("triangle", library.stage(TRIANGLE, "vs"));
    desc.fragment = Some(library.stage(TRIANGLE, "fs"));
    desc.vertex_buffers = vec![VertexBufferLayout {
        stride: 24,
        step: VertexStepMode::Vertex,
        attributes: vec![
            VertexAttribute {
                location: 0,
                format: VertexFormat::Float32x2,
                offset: 0,
            },
            VertexAttribute {
                location: 1,
                format: VertexFormat::Float32x4,
                offset: 8,
            },
        ],
    }];
    desc.color_targets = vec![ColorTarget::new(Format::Rgba8Unorm)];
    if depth {
        desc.depth = Some(DepthState::reverse_z(Format::Depth32Float, true));
    }
    let handle = device
        .pipeline_cache()
        .get_or_create_blocking(&PipelineDesc::Graphics(desc), library);
    assert_eq!(
        device.pipeline_cache().status(handle),
        PipelineStatus::Ready,
        "{:?}",
        device.pipeline_cache().error(handle)
    );
    handle
}

fn vertices(device: &Device, color: [f32; 4]) -> Buffer {
    let mut bytes = Vec::new();
    for [x, y] in [[-1.0f32, -1.0], [3.0, -1.0], [-1.0, 3.0]] {
        for v in [x, y].into_iter().chain(color) {
            bytes.extend(v.to_le_bytes());
        }
    }
    device
        .create_buffer_init(
            &BufferDesc::new("vertices", bytes.len() as u64, BufferUsage::VERTEX),
            &bytes,
        )
        .unwrap()
}

fn color_target(device: &Device, size: u32) -> Texture {
    device
        .create_texture(&TextureDesc::d2(
            "target",
            size,
            size,
            Format::Rgba8Unorm,
            TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
        ))
        .unwrap()
}

#[test]
fn render_pass_draws_and_reads_back() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let pipeline = triangle_pipeline(&device, &library, true);
    let target = color_target(&device, 8);
    let depth = device
        .create_texture(&TextureDesc::d2(
            "depth",
            8,
            8,
            Format::Depth32Float,
            TextureUsage::DEPTH_STENCIL | TextureUsage::COPY_SRC,
        ))
        .unwrap();
    let green = vertices(&device, [0.0, 1.0, 0.0, 1.0]);
    let queue = device.queue(QueueKind::Graphics);
    let mut encoder = device.encoder(QueueKind::Graphics);
    encoder.begin_marker("frame");
    encoder.begin_render_pass(&RenderPassDesc {
        label: "draw".into(),
        color: vec![ColorAttachment::clear(target, [1.0, 0.0, 0.0, 1.0])],
        depth: Some(DepthAttachment::clear(depth, 0.0)),
        timestamps: None,
    });
    encoder.set_pipeline(pipeline);
    encoder.set_vertex_buffer(0, green, 0);
    encoder.draw(3, 1, 0, 0);
    encoder.end_render_pass();
    encoder.end_marker();
    let list = encoder.finish();
    assert_eq!(list.stats().draws, 1);
    assert_eq!(list.stats().validation_errors, 0);
    queue.submit(vec![list], &[], &[]).unwrap();
    let rgba = device.read_texture_rgba8(target).unwrap();
    assert_eq!(&rgba[..4], &[0, 255, 0, 255]);
    let depth_values = device.read_texture_f32(depth).unwrap();
    assert!(
        (depth_values[0][0] - 0.5).abs() < 1e-6,
        "{:?}",
        depth_values[0]
    );
    assert!(device.take_validation_errors().is_empty());
}

#[test]
fn float_targets_read_back_as_floats() {
    let Some(device) = device() else { return };
    let hdr = device
        .create_texture(&TextureDesc::d2(
            "hdr",
            4,
            4,
            Format::Rgba16Float,
            TextureUsage::COLOR_TARGET | TextureUsage::COPY_SRC,
        ))
        .unwrap();
    device.submit_with("clear", |encoder| {
        encoder.begin_render_pass(&RenderPassDesc {
            label: "clear".into(),
            color: vec![ColorAttachment::clear(hdr, [2.5, -1.0, 0.25, 1.0])],
            ..RenderPassDesc::default()
        });
        encoder.end_render_pass();
    });
    let data = device.read_texture(hdr, 0, 0).unwrap();
    assert_eq!(data.texel(3, 3), Some([2.5, -1.0, 0.25, 1.0]));
    assert_eq!(data.to_rgba8().unwrap()[..4], [255, 0, 64, 255]);
}

const COMPUTE: &str = r#"
@group(0) @binding(0) var<storage, read_write> values: array<u32>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x < arrayLength(&values)) {
        values[id.x] = id.x * 3u + 1u;
    }
}
"#;

fn storage_layout(device: &Device) -> BindGroupLayout {
    device
        .create_bind_group_layout(&BindGroupLayoutDesc::new(
            "storage",
            vec![BindGroupLayoutEntry::new(
                0,
                ShaderStages::COMPUTE,
                BindingType::STORAGE_RW,
            )],
        ))
        .unwrap()
}

#[test]
fn compute_dispatch_and_indirect_dispatch_write_buffers() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let layout = storage_layout(&device);
    assert_eq!(
        layout,
        storage_layout(&device),
        "identical layouts share a handle"
    );
    let pipeline = device.pipeline_cache().get_or_create_blocking(
        &PipelineDesc::Compute(ComputePipelineDesc {
            label: "fill".into(),
            shader: library.stage(COMPUTE, "main"),
            layouts: vec![layout],
            push_constant_bytes: 0,
        }),
        &library,
    );
    let values = readable(&device, "values", 100 * 4);
    let group = device
        .create_bind_group(&BindGroupDesc::sequential(
            "values",
            layout,
            vec![BindingResource::buffer(values)],
        ))
        .unwrap();
    let args = device
        .create_buffer_init(
            &BufferDesc::new("args", 12, BufferUsage::INDIRECT),
            &[2u32, 1, 1]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect::<Vec<_>>(),
        )
        .unwrap();
    device.submit_with("compute", |encoder| {
        encoder.begin_compute_pass(&ComputePassDesc::new("fill"));
        encoder.set_pipeline(pipeline);
        encoder.set_bind_group(0, group);
        encoder.dispatch(1, 1, 1);
        encoder.end_compute_pass();
    });
    let first = words(&device.read_buffer(values, 0, 400).unwrap());
    assert_eq!(first[63], 190);
    assert_eq!(first[64], 0, "one group of 64 ran");
    device.submit_with("compute indirect", |encoder| {
        encoder.begin_compute_pass(&ComputePassDesc::new("fill"));
        encoder.set_pipeline(pipeline);
        encoder.set_bind_group(0, group);
        encoder.dispatch_indirect(args, 0);
        encoder.end_compute_pass();
    });
    let second = words(&device.read_buffer(values, 0, 400).unwrap());
    assert_eq!(second[99], 298, "two groups cover all 100 values");
}

#[test]
fn indexed_indirect_and_count_draws_render() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let pipeline = triangle_pipeline(&device, &library, false);
    let blue = vertices(&device, [0.0, 0.0, 1.0, 1.0]);
    let indices = device
        .create_buffer_init(
            &BufferDesc::new("indices", 12, BufferUsage::INDEX),
            &[0u32, 1, 2]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect::<Vec<_>>(),
        )
        .unwrap();
    // Two indexed draws: the first draws, the second has zero instances.
    let args: Vec<u8> = [3u32, 1, 0, 0, 0, 3, 0, 0, 0, 0]
        .iter()
        .flat_map(|v| v.to_le_bytes())
        .collect();
    let args = device
        .create_buffer_init(&BufferDesc::new("args", 40, BufferUsage::INDIRECT), &args)
        .unwrap();
    let count = device
        .create_buffer_init(
            &BufferDesc::new("count", 4, BufferUsage::INDIRECT),
            &1u32.to_le_bytes(),
        )
        .unwrap();
    for mode in 0..3 {
        let target = color_target(&device, 4);
        device.submit_with("indirect", |encoder| {
            encoder.begin_render_pass(&RenderPassDesc {
                label: "indirect".into(),
                color: vec![ColorAttachment::clear(target, [0.0, 0.0, 0.0, 1.0])],
                ..RenderPassDesc::default()
            });
            encoder.set_pipeline(pipeline);
            encoder.set_vertex_buffer(0, blue, 0);
            encoder.set_index_buffer(indices, 0, IndexFormat::U32);
            match mode {
                0 => encoder.draw_indexed_indirect(args, 0),
                1 => encoder.multi_draw_indexed_indirect(args, 0, 2),
                _ => encoder.draw_indexed_indirect_count(args, 0, count, 0, 2),
            }
            encoder.end_render_pass();
        });
        let rgba = device.read_texture_rgba8(target).unwrap();
        assert_eq!(&rgba[..4], &[0, 0, 255, 255], "mode {mode}");
    }
    assert!(device.take_validation_errors().is_empty());
}

/// POST-22: a feature's own resources, summed by the label prefix it gives them.
#[test]
fn labelled_bytes_sum_live_resources_by_label_prefix() {
    let Some(device) = device() else { return };
    let before = device.labelled_bytes("feature.");
    let buffer = readable(&device, "feature.buffer", 256);
    let texture = device
        .create_texture(&TextureDesc::d2(
            "feature.texture",
            4,
            4,
            Format::Rgba16Float,
            TextureUsage::SAMPLED,
        ))
        .unwrap();
    let other = readable(&device, "other.buffer", 64);
    assert_eq!(device.labelled_bytes("feature.") - before, 256 + 4 * 4 * 8);
    device.destroy_buffer(buffer);
    device.destroy_texture(texture);
    device.destroy_buffer(other);
    device.wait_idle().unwrap();
    assert_eq!(device.labelled_bytes("feature."), before);
    assert!(device.take_validation_errors().is_empty());
}

#[test]
fn destroyed_resources_free_after_the_gpu_finishes() {
    let Some(device) = device() else { return };
    let before = device.memory_report();
    let buffer = readable(&device, "short-lived", 256);
    let texture = color_target(&device, 4);
    assert_eq!(device.memory_report().buffers, before.buffers + 1);
    device.destroy_buffer(buffer);
    device.destroy_texture(texture);
    assert!(
        device.buffer_desc(buffer).is_none(),
        "a destroyed handle fails lookup at once"
    );
    assert!(matches!(
        device.read_buffer(buffer, 0, 4),
        Err(RhiError::InvalidHandle(_))
    ));
    device.wait_idle().unwrap();
    let after = device.memory_report();
    assert_eq!(after.pending_destroy, 0);
    assert_eq!(after.buffers, before.buffers);
    let reused = readable(&device, "reused", 4);
    assert_ne!(reused, buffer, "a new handle never equals a destroyed one");
    device.destroy_buffer(buffer);
    let errors = device.take_validation_errors();
    assert_eq!(
        errors.last().map(|e| e.kind),
        Some(ValidationKind::InvalidHandle)
    );
}

#[test]
fn broken_shaders_fail_without_panicking() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let desc = PipelineDesc::Compute(ComputePipelineDesc {
        label: "broken".into(),
        shader: library.stage("@compute @workgroup_size(1) fn main( {", "main"),
        layouts: Vec::new(),
        push_constant_bytes: 0,
    });
    let handle = device
        .pipeline_cache()
        .get_or_create_blocking(&desc, &library);
    assert_eq!(
        device.pipeline_cache().status(handle),
        PipelineStatus::Failed
    );
    assert!(device.pipeline_cache().error(handle).is_some());
    device.take_validation_errors();
    let list = {
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.begin_compute_pass(&ComputePassDesc::new("broken"));
        encoder.set_pipeline(handle);
        encoder.dispatch(1, 1, 1);
        encoder.end_compute_pass();
        encoder.finish()
    };
    assert_eq!(list.stats().skipped, 1);
    assert_eq!(list.stats().dispatches, 0);
    let errors = device.take_validation_errors();
    assert!(errors
        .iter()
        .any(|e| e.kind == ValidationKind::PipelineNotReady));
    device
        .queue(QueueKind::Graphics)
        .submit(vec![list], &[], &[])
        .unwrap();
    device.wait_idle().unwrap();
}

#[test]
fn background_compiles_become_ready() {
    let Some(device) = device() else { return };
    let library = ShaderLibrary::new();
    let desc = PipelineDesc::Compute(ComputePipelineDesc {
        label: "background".into(),
        shader: library.stage("@compute @workgroup_size(8) fn main() { }", "main"),
        layouts: Vec::new(),
        push_constant_bytes: 0,
    });
    let handle = device.pipeline_cache().get_or_create(&desc, &library);
    assert_eq!(
        device
            .pipeline_cache()
            .wait(handle, Duration::from_secs(60)),
        PipelineStatus::Ready
    );
    let again = device.pipeline_cache().get_or_create(&desc, &library);
    assert_eq!(handle, again);
    let stats = device.pipeline_cache().stats();
    assert!(
        stats.hits >= 1 && stats.background_compiles >= 1,
        "{stats:?}"
    );
}

#[test]
fn encoder_misuse_is_logged_not_panicking() {
    let Some(device) = device() else { return };
    let target = color_target(&device, 4);
    let sampled_only = device
        .create_texture(&TextureDesc::d2(
            "sampled",
            4,
            4,
            Format::Rgba8Unorm,
            TextureUsage::SAMPLED,
        ))
        .unwrap();
    let mut encoder = device.encoder(QueueKind::Graphics);
    encoder.draw(3, 1, 0, 0);
    encoder.barriers(&[
        Barrier::Texture {
            texture: target,
            range: SubresourceRange::ALL,
            before: TextureState::Undefined,
            after: TextureState::ColorTarget,
            queue_transfer: None,
            split: SplitPhase::Full,
        },
        Barrier::Texture {
            texture: target,
            range: SubresourceRange::ALL,
            before: TextureState::ShaderRead,
            after: TextureState::CopySrc,
            queue_transfer: None,
            split: SplitPhase::Full,
        },
        Barrier::Texture {
            texture: target,
            range: SubresourceRange::mip(3),
            before: TextureState::CopySrc,
            after: TextureState::ShaderRead,
            queue_transfer: None,
            split: SplitPhase::Full,
        },
        Barrier::Texture {
            texture: sampled_only,
            range: SubresourceRange::ALL,
            before: TextureState::Undefined,
            after: TextureState::ColorTarget,
            queue_transfer: None,
            split: SplitPhase::Begin,
        },
    ]);
    assert_eq!(
        encoder.tracked_state(target, 0),
        Some(TextureState::CopySrc)
    );
    encoder.begin_render_pass(&RenderPassDesc {
        label: "bad target".into(),
        color: vec![ColorAttachment::clear(sampled_only, [0.0; 4])],
        ..RenderPassDesc::default()
    });
    encoder.draw(3, 1, 0, 0);
    encoder.end_render_pass();
    encoder.end_marker();
    let list = encoder.finish();
    let kinds: Vec<ValidationKind> = device
        .take_validation_errors()
        .into_iter()
        .map(|e| e.kind)
        .collect();
    assert_eq!(
        kinds,
        vec![
            ValidationKind::EncoderState,    // draw outside a pass
            ValidationKind::BarrierMismatch, // ShaderRead expected, ColorTarget tracked
            ValidationKind::BarrierMismatch, // mip 3 of a one-mip texture
            ValidationKind::BarrierMismatch, // ColorTarget on a texture without COLOR_TARGET
            ValidationKind::EncoderState,    // attachment without COLOR_TARGET
            ValidationKind::EncoderState,    // end_marker without begin
            ValidationKind::BarrierMismatch, // split barrier never ended
        ]
    );
    assert_eq!(list.stats().skipped, 1, "the draw in the skipped pass");
    assert_eq!(list.stats().barriers, 4);
    device
        .queue(QueueKind::Graphics)
        .submit(vec![list], &[], &[])
        .unwrap();
    assert!(
        device.take_validation_errors().is_empty(),
        "the skipped commands never reached wgpu"
    );
}

#[test]
fn fences_follow_submissions() {
    let Some(device) = device() else { return };
    let fence = device.create_fence(0).unwrap();
    let queue = device.queue(QueueKind::Graphics);
    let compute = device.queue(QueueKind::AsyncCompute);
    let buffer = readable(&device, "fence", 4);
    let mut encoder = device.encoder(QueueKind::Graphics);
    encoder.clear_buffer(buffer, 0, None);
    queue
        .submit(vec![encoder.finish()], &[], &[(fence.clone(), 1)])
        .unwrap();
    let waited = compute.submit(
        vec![device.encoder(QueueKind::AsyncCompute).finish()],
        &[(fence.clone(), 1)],
        &[(fence.clone(), 2)],
    );
    assert!(waited.is_ok());
    fence.wait(2, Duration::from_secs(30)).unwrap();
    assert_eq!(fence.completed_value(), 2);
    let early = queue.submit(Vec::new(), &[(fence.clone(), 5)], &[]);
    assert!(matches!(early, Err(RhiError::Validation(e)) if e.kind == ValidationKind::FenceOrder));
    assert!(matches!(
        fence.wait(9, Duration::from_millis(1)),
        Err(RhiError::Validation(_))
    ));
    let lower = queue.submit(Vec::new(), &[], &[(fence.clone(), 1)]);
    assert!(lower.is_err(), "a fence value must rise");
}

#[test]
fn timestamps_measure_passes_when_supported() {
    let Some(device) = device() else { return };
    if !device.caps().timestamps {
        assert!(matches!(
            device.create_timestamp_pool(2),
            Err(RhiError::Unsupported(_))
        ));
        return;
    }
    let pool = device.create_timestamp_pool(4).unwrap();
    let library = ShaderLibrary::new();
    let pipeline = triangle_pipeline(&device, &library, false);
    let target = color_target(&device, 64);
    let red = vertices(&device, [1.0, 0.0, 0.0, 1.0]);
    device.submit_with("timed", |encoder| {
        encoder.begin_render_pass(&RenderPassDesc {
            label: "timed".into(),
            color: vec![ColorAttachment::clear(target, [0.0; 4])],
            depth: None,
            timestamps: Some(PassTimestamps {
                begin: Some(pool.at(0)),
                end: Some(pool.at(1)),
            }),
        });
        encoder.set_pipeline(pipeline);
        encoder.set_vertex_buffer(0, red, 0);
        encoder.draw(3, 1, 0, 0);
        encoder.end_render_pass();
        encoder.resolve_timestamps(pool, 0, 2);
    });
    let times = device.read_timestamps(pool, 0, 2).unwrap();
    assert!(times[1] >= times[0], "{times:?}");
}

#[test]
fn the_canned_timed_pass_measures_the_adapter() {
    let desc = TimedPassDesc {
        width: 160,
        height: 90,
        warmup_passes: 1,
        passes: 3,
        budget: Duration::from_millis(200),
    };
    let Some(device) = device() else {
        assert!(matches!(run_timed_pass_headless(&desc), Ok(None)));
        return;
    };
    let pass = run_timed_pass(&device, &desc).unwrap();
    assert_eq!(pass.adapter, device.info().name);
    assert!((1..=3).contains(&pass.passes), "{pass:?}");
    assert!(
        pass.median_ms > 0.0 && pass.fastest_ms <= pass.median_ms,
        "{pass:?}"
    );
    // 160×90 is 1/144 of a 1080p frame.
    assert!((pass.frame_ms() / pass.median_ms - 144.0).abs() < 1e-6);
    assert_eq!(pass.frame_us(), (pass.frame_ms() * 1000.0).round() as u32);
    if device.caps().timestamps {
        assert_eq!(pass.clock, PassClock::GpuTimestamps);
    }
    let errors = device.take_validation_errors();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn resolved_passes_are_ordered_and_on_frame() {
    let Some(device) = device() else { return };
    if !device.caps().timestamps {
        assert!(device.timed_pass("clear", 1).is_none());
        return;
    }
    let target = color_target(&device, 16);
    let started = device.cpu_clock_ns();
    for frame in 1..=3u64 {
        for name in ["opaque", "post"] {
            let timestamps = device.timed_pass(name, frame);
            assert!(timestamps.is_some());
            device.submit_with(name, |encoder| {
                encoder.begin_render_pass(&RenderPassDesc {
                    label: name.into(),
                    color: vec![ColorAttachment::clear(target, [0.0, 0.0, 1.0, 1.0])],
                    depth: None,
                    timestamps,
                });
                encoder.end_render_pass();
            });
        }
        device.end_frame(frame);
    }
    let mut passes = Vec::new();
    for _ in 0..READBACK_ROUNDS {
        // Blocks until the GPU has finished what is queued; the readback's copy and its map
        // each take a round.
        device.wait_idle().unwrap();
        passes.extend(device.take_resolved_passes());
        if passes.len() >= 6 {
            break;
        }
    }
    let finished = device.cpu_clock_ns();
    let names: Vec<_> = passes.iter().map(|p| (p.frame, p.name)).collect();
    assert_eq!(
        passes.len(),
        6,
        "{} of 6 passes resolved after {READBACK_ROUNDS} waits for idle: {names:?}",
        passes.len()
    );
    assert_eq!(
        names,
        [
            (1, "opaque"),
            (1, "post"),
            (2, "opaque"),
            (2, "post"),
            (3, "opaque"),
            (3, "post")
        ]
    );
    for pair in passes.windows(2) {
        assert!(pair[0].end_ns <= pair[1].begin_ns, "{pair:?}");
    }
    for pass in &passes {
        assert!(pass.begin_ns <= pass.end_ns, "{pass:?}");
        // The offset is measured at a submit, so a pass may read up to one queue latency early.
        assert!(
            pass.begin_ns + 1_000_000_000 >= started,
            "{pass:?} began before {started}"
        );
        assert!(pass.end_ns <= finished, "{pass:?} ended after {finished}");
    }
    assert!(device.take_resolved_passes().is_empty());

    // Past the per-frame limit the device stops handing out slots, until the frame ends.
    for _ in 0..MAX_TIMED_PASSES {
        assert!(device.timed_pass("many", 4).is_some());
    }
    assert!(device.timed_pass("one too many", 4).is_none());
    device.submit_with("many", |encoder| {
        for _ in 0..MAX_TIMED_PASSES {
            encoder.begin_compute_pass(&ComputePassDesc::new("many"));
            encoder.end_compute_pass();
        }
    });
    device.end_frame(4);
    assert!(device.timed_pass("next frame", 5).is_some());
    assert!(device.take_validation_errors().is_empty());
}

#[test]
fn timed_passes_become_gpu_spans_on_the_profiler_timeline() {
    let Some(device) = device() else { return };
    if !device.caps().timestamps {
        return;
    }
    let profiler = euc_diagnostics::TracyProfiler::new();
    device.use_profiler_clock(&profiler);
    let target = color_target(&device, 16);
    let before = profiler.clock().now_ns();
    let timestamps = device.timed_pass("euc.gpu.clear", 7);
    device.submit_with("clear", |encoder| {
        encoder.begin_render_pass(&RenderPassDesc {
            label: "clear".into(),
            color: vec![ColorAttachment::clear(target, [0.0; 4])],
            depth: None,
            timestamps,
        });
        encoder.end_render_pass();
    });
    device.end_frame(7);
    let mut recorded = 0;
    for _ in 0..READBACK_ROUNDS {
        device.wait_idle().unwrap();
        recorded += device.record_gpu_spans(&profiler);
        if recorded > 0 {
            break;
        }
    }
    assert_eq!(
        recorded, 1,
        "{recorded} of 1 timed pass became a span after {READBACK_ROUNDS} waits for idle"
    );
    let trace: serde_json::Value = serde_json::from_str(&profiler.trace_json()).unwrap();
    let span = trace["traceEvents"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "euc.gpu.clear")
        .unwrap_or_else(|| panic!("{trace}"))
        .clone();
    assert_eq!(span["ph"], "X");
    assert_eq!(span["args"]["frame"], 7);
    assert_eq!(span["tid"], euc_diagnostics::GPU_TRACE_TID);
    // On the profiler's clock: within a second (one queue latency) of when the frame began.
    let ts_ns = span["ts"].as_u64().unwrap() * 1_000;
    assert!(ts_ns + 1_000_000_000 >= before, "{span} vs {before}");
    assert!(ts_ns <= profiler.clock().now_ns(), "{span}");
}

/// One BC7 mode 6 block (a single subset, every index 0) from `seed`'s endpoint bits. The test
/// compares decoded texels with the same blocks written one mip at a time, so it does not
/// depend on a driver's decoder.
fn bc7_block(seed: u8) -> [u8; 16] {
    let mut bits: u128 = 1 << 6; // mode 6
    for channel in 0..8u32 {
        let endpoint = u128::from(seed.rotate_left(channel) >> 1);
        bits |= endpoint << (7 + 7 * channel);
    }
    bits.to_le_bytes()
}

const BC_PROBE: &str = r#"
@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> out: array<u32>;
@compute @workgroup_size(1)
fn main() {
    for (var mip = 0u; mip < textureNumLevels(tex); mip = mip + 1u) {
        out[mip] = pack4x8unorm(textureLoad(tex, vec2<i32>(0, 0), i32(mip)));
    }
}
"#;

fn bc7_desc(size: u32, mips: u16) -> TextureDesc {
    let mut desc = TextureDesc::d2(
        "bc7",
        size,
        size,
        Format::Bc7RgbaUnorm,
        TextureUsage::SAMPLED,
    );
    desc.mip_levels = mips;
    desc
}

#[test]
fn bc7_texture_with_mips_uploads() {
    assert_eq!(Format::Bc7RgbaUnorm.block_size(), (4, 4, 16));
    assert_eq!(Format::Bc1RgbaUnorm.block_size(), (4, 4, 8));
    assert_eq!(Format::Rgba8Unorm.block_size(), (1, 1, 4));
    let Some(device) = device() else { return };
    if !device.caps().texture_compression_bc {
        return;
    }
    // 16×16 with five mips: 4×4, 2×2, then three mips of one block each.
    let seeds = [0x93u8, 0x2c, 0xf1, 0x47, 0xb8];
    let blocks = [16, 4, 1, 1, 1];
    let levels: Vec<Vec<u8>> = seeds
        .iter()
        .zip(blocks)
        .map(|(seed, n)| bc7_block(*seed).repeat(n))
        .collect();
    let slices: Vec<&[u8]> = levels.iter().map(Vec::as_slice).collect();
    let texture = device
        .create_texture_with_levels(&bc7_desc(16, 5), &slices)
        .unwrap();
    assert!(device
        .texture_desc(texture)
        .unwrap()
        .usage
        .contains(TextureUsage::COPY_DST));
    // The same blocks, one write_texture per mip with its block-rounded extent.
    let mut by_mip = bc7_desc(16, 5);
    by_mip.usage |= TextureUsage::COPY_DST;
    let reference = device.create_texture(&by_mip).unwrap();
    for (mip, level) in levels.iter().enumerate() {
        let side = (16u32 >> mip).max(4);
        device
            .write_texture(
                reference,
                &TextureRegion {
                    mip: mip as u32,
                    origin: [0, 0, 0],
                    extent: [side, side, 1],
                    aspect: TextureAspect::All,
                },
                level,
                None,
            )
            .unwrap();
    }

    let layout = device
        .create_bind_group_layout(&BindGroupLayoutDesc::new(
            "bc probe",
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
            label: "bc probe".into(),
            shader: library.stage(BC_PROBE, "main"),
            layouts: vec![layout],
            push_constant_bytes: 0,
        }),
        &library,
    );
    let probe = |texture: Texture| {
        let out = readable(&device, "bc probe out", 5 * 4);
        let group = device
            .create_bind_group(&BindGroupDesc::sequential(
                "bc probe",
                layout,
                vec![
                    BindingResource::Texture(texture),
                    BindingResource::buffer(out),
                ],
            ))
            .unwrap();
        device.submit_with("bc probe", |encoder| {
            encoder.begin_compute_pass(&ComputePassDesc::new("bc probe"));
            encoder.set_pipeline(pipeline);
            encoder.set_bind_group(0, group);
            encoder.dispatch(1, 1, 1);
            encoder.end_compute_pass();
        });
        words(&device.read_buffer(out, 0, 20).unwrap())
    };
    let texels = probe(texture);
    assert_eq!(texels, probe(reference));
    // Each mip holds its own block, so each reads differently.
    let mut distinct = texels.clone();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(distinct.len(), 5, "{texels:x?}");
    assert!(device.take_validation_errors().is_empty());
}

#[test]
fn wrong_level_size_is_an_error() {
    let Some(device) = device() else { return };
    if !device.caps().texture_compression_bc {
        return;
    }
    let block = bc7_block(7);
    let full = block.repeat(4);
    let short = block.repeat(3);
    let err = |levels: &[&[u8]], desc: &TextureDesc| {
        device
            .create_texture_with_levels(desc, levels)
            .unwrap_err()
            .to_string()
    };
    let message = err(&[&short, &block], &bc7_desc(8, 2));
    assert!(message.contains("mip 0 needs 64 bytes"), "{message}");
    let message = err(&[&full, &block, &block], &bc7_desc(8, 2));
    assert!(message.contains("2 mips but 3 levels"), "{message}");
    let message = err(&[&block], &bc7_desc(6, 1));
    assert!(message.contains("multiple of 4x4"), "{message}");
    let before = device.memory_report().textures;
    // Nothing was made for the refused ones; the right sizes work.
    device
        .create_texture_with_levels(&bc7_desc(8, 2), &[&full, &block])
        .unwrap();
    assert_eq!(device.memory_report().textures, before + 1);
    // Uncompressed formats pack texels.
    let mut rgba = TextureDesc::d2("rgba", 2, 2, Format::Rgba8Unorm, TextureUsage::SAMPLED);
    rgba.mip_levels = 2;
    device
        .create_texture_with_levels(&rgba, &[&[0; 16], &[0; 4]])
        .unwrap();
    let message = err(&[&[0; 16], &[0; 8]], &rgba);
    assert!(message.contains("mip 1 needs 4 bytes"), "{message}");
}

#[test]
fn unsupported_bc_reports_unsupported() {
    let desc = DeviceDesc {
        compressed_textures: false,
        ..DeviceDesc::for_test()
    };
    let Some(device) = Device::for_test(Device::headless_with(&desc)) else {
        return;
    };
    assert!(!device.caps().texture_compression_bc);
    let block = bc7_block(9);
    let result = device.create_texture_with_levels(&bc7_desc(4, 1), &[&block]);
    assert!(
        matches!(result, Err(RhiError::Unsupported(_))),
        "{:?}",
        result.err()
    );
}

/// A device whose pipelines persist in `path` (RHI-05).
fn cached_device(path: &std::path::Path) -> Option<Device> {
    let desc = DeviceDesc {
        pso_cache: Some(path.to_path_buf()),
        ..DeviceDesc::for_test()
    };
    Device::for_test(Device::headless_with(&desc))
}

fn cache_file(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("euc_rhi_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir.join("pipelines.mpso")
}

/// Two pipelines, so a second run has more than one key to find.
fn cached_pipelines(library: &ShaderLibrary) -> Vec<PipelineDesc> {
    (1..=2)
        .map(|n| {
            PipelineDesc::Compute(ComputePipelineDesc {
                label: format!("cached {n}"),
                shader: library.stage(
                    &format!("@compute @workgroup_size({n}) fn main() {{}}"),
                    "main",
                ),
                layouts: Vec::new(),
                push_constant_bytes: 0,
            })
        })
        .collect()
}

#[test]
fn second_run_hits_cache() {
    let path = cache_file("second_run");
    let library = ShaderLibrary::new();
    let descs = cached_pipelines(&library);
    {
        let Some(first) = cached_device(&path) else {
            return;
        };
        let report = first.pipeline_cache().disk_report().unwrap();
        assert_eq!((report.loaded_keys, report.dropped), (0, None));
        assert_eq!(first.pipeline_cache().prewarm(&descs, &library), 2);
        let stats = first.pipeline_cache().stats();
        assert_eq!((stats.disk_hits, stats.disk_misses), (0, 2));
        // Dropping the device writes the file.
    }
    assert!(path.exists(), "the first run saved its pipelines");
    let second = cached_device(&path).unwrap();
    let report = second.pipeline_cache().disk_report().unwrap();
    assert_eq!(report.loaded_keys, 2);
    assert_eq!(report.dropped, None);
    // Only Vulkan keeps a driver blob; every backend keeps the keys.
    if report.driver_cache {
        assert_eq!(second.info().backend, BackendKind::Vulkan);
        assert!(report.blob_bytes > 0, "the driver blob was handed back");
    }
    for desc in &descs {
        let handle = second.pipeline_cache().get_or_create(desc, &library);
        assert_eq!(
            second
                .pipeline_cache()
                .wait(handle, Duration::from_secs(30)),
            PipelineStatus::Ready
        );
    }
    let stats = second.pipeline_cache().stats();
    assert_eq!((stats.disk_hits, stats.disk_misses), (2, 0));
    assert_eq!(stats.blocking_compiles, 0, "nothing compiled on the caller");
    // Nothing new compiled, so saving again keeps the same keys.
    assert!(second.pipeline_cache().save_to_disk().unwrap() > 0);
    drop(second);
    let third = cached_device(&path).unwrap();
    assert_eq!(third.pipeline_cache().disk_report().unwrap().loaded_keys, 2);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn corrupt_cache_is_dropped() {
    let path = cache_file("corrupt");
    let library = ShaderLibrary::new();
    let descs = cached_pipelines(&library);
    {
        let Some(first) = cached_device(&path) else {
            return;
        };
        first.pipeline_cache().prewarm(&descs, &library);
    }
    let mut bytes = std::fs::read(&path).unwrap();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0x5a;
    std::fs::write(&path, &bytes).unwrap();
    let device = cached_device(&path).unwrap();
    let report = device.pipeline_cache().disk_report().unwrap();
    assert_eq!(report.dropped, Some(PsoCacheDrop::Checksum));
    assert_eq!((report.loaded_keys, report.blob_bytes), (0, 0));
    assert!(
        device
            .take_validation_errors()
            .iter()
            .any(|e| e.message.contains("pipeline cache")),
        "the drop is reported"
    );
    // The device still works and the next save replaces the damaged file.
    assert_eq!(device.pipeline_cache().prewarm(&descs, &library), 2);
    drop(device);
    let again = cached_device(&path).unwrap();
    let report = again.pipeline_cache().disk_report().unwrap();
    assert_eq!((report.loaded_keys, report.dropped), (2, None));
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_device_without_a_cache_path_writes_nothing() {
    let Some(device) = device() else { return };
    assert!(device.pipeline_cache().disk_report().is_none());
    assert!(device.pipeline_cache().save_to_disk().is_err());
    let library = ShaderLibrary::new();
    device
        .pipeline_cache()
        .prewarm(&cached_pipelines(&library), &library);
    let stats = device.pipeline_cache().stats();
    assert_eq!((stats.disk_hits, stats.disk_misses), (0, 0));
}

/// The crash marker beside a cache file.
fn marker_of(path: &std::path::Path) -> std::path::PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(".loading");
    name.into()
}

/// Writes a cache file with two pipelines; `None` without an adapter or a driver blob.
fn cache_with_blob(name: &str) -> Option<std::path::PathBuf> {
    let path = cache_file(name);
    let library = ShaderLibrary::new();
    let first = cached_device(&path)?;
    assert_eq!(
        first
            .pipeline_cache()
            .prewarm(&cached_pipelines(&library), &library),
        2
    );
    let driver_cache = first.pipeline_cache().disk_report().unwrap().driver_cache;
    drop(first);
    driver_cache.then_some(path)
}

#[test]
fn a_left_marker_skips_the_blob() {
    let Some(path) = cache_with_blob("left_marker") else {
        return;
    };
    // A launch that crashed inside the driver leaves its marker behind.
    std::fs::write(marker_of(&path), b"").unwrap();
    let second = cached_device(&path).unwrap();
    let report = second.pipeline_cache().disk_report().unwrap();
    assert_eq!(report.dropped, Some(PsoCacheDrop::CrashMarker));
    assert_eq!(report.loaded_keys, 2, "the keys are kept");
    assert_eq!(report.blob_bytes, 0, "the blob is not handed over");
    assert!(
        !marker_of(&path).exists(),
        "no blob was handed over, so no marker"
    );
    let errors = second.take_validation_errors();
    assert!(
        errors.iter().any(|e| e.message.contains("CrashMarker")),
        "the drop is reported: {errors:?}"
    );
    // The skip lasts one launch: the file is rewritten with a fresh blob.
    drop(second);
    let third = cached_device(&path).unwrap();
    let report = third.pipeline_cache().disk_report().unwrap();
    assert_eq!(report.dropped, None);
    assert!(report.blob_bytes > 0);
    drop(third);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn the_marker_clears_after_the_first_frame() {
    let Some(path) = cache_with_blob("marker_clears") else {
        return;
    };
    let second = cached_device(&path).unwrap();
    assert!(second.pipeline_cache().disk_report().unwrap().blob_bytes > 0);
    assert!(
        marker_of(&path).exists(),
        "the marker is down while the driver holds the blob"
    );
    second.pipeline_cache().mark_first_frame();
    assert!(!marker_of(&path).exists());
    second.pipeline_cache().mark_first_frame();
    // A launch that is never told about a frame clears it when it closes cleanly.
    drop(second);
    let third = cached_device(&path).unwrap();
    assert!(marker_of(&path).exists());
    drop(third);
    assert!(!marker_of(&path).exists());
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_lost_first_frame_keeps_the_marker() {
    let Some(path) = cache_with_blob("lost_first_frame") else {
        return;
    };
    let second = cached_device(&path).unwrap();
    assert!(marker_of(&path).exists());
    // The blob reset the driver on frame 1: the frame "presents" on a lost device, and the
    // device is dropped as recovery drops it (RHI-31).
    second.simulate_loss("the driver reset on frame 1");
    second.pipeline_cache().mark_first_frame();
    assert!(marker_of(&path).exists(), "a lost frame proves nothing");
    drop(second);
    assert!(
        marker_of(&path).exists(),
        "a lost device's close is not clean"
    );
    let next = cached_device(&path).unwrap();
    let report = next.pipeline_cache().disk_report().unwrap();
    assert_eq!(report.dropped, Some(PsoCacheDrop::CrashMarker));
    assert_eq!(report.blob_bytes, 0, "the blob is not handed over again");
    drop(next);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// A machine whose best adapter fails tries it first at every launch (KERN-58): lost before it
/// presents, it must not replace what the adapter that works keeps in the shared file.
#[test]
fn a_device_lost_before_its_first_frame_leaves_the_cache_file_alone() {
    let path = cache_file("never_drew");
    let Some(failing) = cached_device(&path) else {
        return;
    };
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, b"the working adapter's").unwrap();
    let library = ShaderLibrary::new();
    failing
        .pipeline_cache()
        .prewarm(&cached_pipelines(&library), &library);
    failing.simulate_loss("the driver refused a shader");
    drop(failing);
    assert_eq!(std::fs::read(&path).unwrap(), b"the working adapter's");
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn the_marker_clears_on_the_first_frames_fence() {
    let Some(path) = cache_with_blob("first_frame_fence") else {
        return;
    };
    let device = cached_device(&path).unwrap();
    let mut encoder = device.encoder(QueueKind::Graphics);
    encoder.insert_marker("frame 1");
    let serial = device
        .queue(QueueKind::Graphics)
        .submit(vec![encoder.finish()], &[], &[])
        .unwrap();
    device.pipeline_cache().mark_first_frame();
    if device.completed_serial() < serial {
        assert!(marker_of(&path).exists(), "frame 1 has not finished");
    }
    device.wait_idle().unwrap();
    device.pipeline_cache().mark_first_frame();
    assert!(!marker_of(&path).exists(), "frame 1's fence completed");
    drop(device);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

#[test]
fn a_killed_skip_launch_does_not_bring_the_blob_back() {
    let Some(path) = cache_with_blob("killed_skip") else {
        return;
    };
    std::fs::write(marker_of(&path), b"").unwrap();
    let skip = cached_device(&path).unwrap();
    assert_eq!(
        skip.pipeline_cache().disk_report().unwrap().dropped,
        Some(PsoCacheDrop::CrashMarker)
    );
    // Killed before it saves or closes.
    std::mem::forget(skip);
    let next = cached_device(&path).unwrap();
    let report = next.pipeline_cache().disk_report().unwrap();
    assert_eq!(report.loaded_keys, 2, "the keys survive");
    assert_eq!(report.blob_bytes, 0, "the blob that crashed is gone");
    drop(next);
    let _ = std::fs::remove_dir_all(path.parent().unwrap());
}

/// A pacing clock on which no real time passes. `now_ns` counts up a microsecond a call, and
/// `sleep_ns` waits for the device to finish everything submitted, with no deadline, then adds
/// the time asked for. So what a sleep sees of the GPU does not depend on how fast the GPU is.
struct DeviceClock {
    device: Device,
    now: std::sync::atomic::AtomicU64,
}

impl PacingClock for DeviceClock {
    fn now_ns(&self) -> u64 {
        self.now
            .fetch_add(1_000, std::sync::atomic::Ordering::SeqCst)
            + 1_000
    }

    fn sleep_ns(&self, ns: u64) {
        self.device.wait_idle().unwrap();
        self.now.fetch_add(ns, std::sync::atomic::Ordering::SeqCst);
    }
}

#[test]
fn the_fallback_provider_reports_gpu_done_on_a_real_device() {
    use euc_kernel::{FramePacingHook, LatencyLog, LatencyPoint};
    use std::sync::Arc;

    let Some(device) = device() else { return };
    // The device's own serials, on a clock that waits for the device: a slow GPU can make this
    // test slow, never make a sleep time out.
    let clock = Arc::new(DeviceClock {
        device: device.clone(),
        now: std::sync::atomic::AtomicU64::new(0),
    });
    let provider = Arc::new(FallbackLatency::new(
        Arc::new(device.clone()),
        clock.clone(),
    ));
    provider.set_enabled(true);
    let mut log = LatencyLog::new();
    log.set_pacing_hook(Some(provider.clone()));
    let buffer = readable(&device, "pacing", 256);
    let queue = device.queue(QueueKind::Graphics);
    for _ in 0..5 {
        log.pace();
        for (frame, t) in provider.take_gpu_done() {
            log.mark_gpu_done(frame, t);
        }
        log.mark(LatencyPoint::InputSample, clock.now_ns());
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.clear_buffer(buffer, 0, None);
        log.mark(LatencyPoint::RenderSubmit, clock.now_ns());
        queue.submit(vec![encoder.finish()], &[], &[]).unwrap();
        log.mark(LatencyPoint::Present, clock.now_ns());
    }
    // The sleep before the next frame waits for the queue, so the frame before it is done.
    provider.sleep(log.next_frame());
    for (frame, t) in provider.take_gpu_done() {
        log.mark_gpu_done(frame, t);
    }
    let done = log.last_gpu_done();
    assert!(done.frame >= 4, "{done:?}");
    assert!(done.get(LatencyPoint::GpuDone) >= done.get(LatencyPoint::Present));
    let report = provider.report();
    assert_eq!(report.frames, 6);
    assert!(report.in_flight <= 1, "{report:?}");
    assert_eq!(report.timeouts, 0);
}

/// On a page the timed pass refuses at once and logs nothing: the settings probe asks for it on a
/// page's first launch, and a WebGPU page on real hardware counted it as a validation error
/// (VER-40 on Windows; SwiftShader is a software adapter, which the probe never times).
#[test]
fn a_page_has_no_timed_pass_and_logs_no_error() {
    let Some(device) = device() else {
        return;
    };
    device.simulate_page(true);
    let desc = TimedPassDesc {
        width: 16,
        height: 16,
        warmup_passes: 1,
        passes: 1,
        budget: Duration::from_millis(50),
    };
    assert!(matches!(
        run_timed_pass(&device, &desc),
        Err(RhiError::WouldBlock(_))
    ));
    assert_eq!(device.validation_error_count(), 0);
}

/// SET-14: a page times the canned pass without waiting. The probe answers on a later poll, with
/// GPU timestamps, and logs no validation error; a pipeline still pending on the page holds the
/// submit until it settles.
#[test]
fn a_page_times_the_canned_pass_without_waiting() {
    let Some(device) = device() else {
        return;
    };
    device.simulate_page(true);
    let desc = TimedPassDesc {
        width: 64,
        height: 64,
        warmup_passes: 1,
        passes: 4,
        budget: Duration::ZERO,
    };
    let mut probe = match start_timed_pass(&device, &desc) {
        Ok(probe) => probe,
        // An adapter without timestamps has nothing to time without waiting. Under
        // EUC_REQUIRE_GPU=1 that is a failure, not a skip (SET-15 L1).
        Err(RhiError::Unsupported(_)) if !device.caps().timestamps => {
            assert!(
                !euc_rhi::gpu_required(),
                "{}: no GPU timestamps, so SET-14's page probe cannot run, and EUC_REQUIRE_GPU=1",
                device.info().name
            );
            return;
        }
        Err(err) => panic!("{err}"),
    };
    let mut answer = None;
    for _ in 0..1_000 {
        if let Some(done) = probe.poll() {
            answer = Some(done);
            break;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    let pass = answer
        .expect("the probe answered")
        .expect("the probe timed the pass");
    assert_eq!(pass.clock, PassClock::GpuTimestamps);
    assert_eq!((pass.width, pass.height), (64, 64));
    assert!(pass.passes >= 1 && pass.passes <= 4, "{pass:?}");
    assert!(
        pass.median_ms > 0.0 && pass.fastest_ms <= pass.median_ms,
        "{pass:?}"
    );
    assert!(probe.poll().is_none(), "the probe answers once");
    // SET-15 M1: spread over polls, never more than two passes a submit.
    assert!(
        probe.most_passes_in_a_submit() <= 2,
        "{}",
        probe.most_passes_in_a_submit()
    );
    assert_eq!(device.validation_error_count(), 0);
}
