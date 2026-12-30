//! Resource lifetime: destruction deferred past in-flight work, `collect_garbage` and
//! `end_frame` freeing it, generational handles that refuse stale use after slot reuse, and
//! the memory report's object counts.

use crate::target::*;

use crate::util::*;

#[test]
fn raw_handles_round_trip_through_bits() {
    for (index, generation) in [
        (0u32, 0u32),
        (1, 0),
        (0, 1),
        (7, 3),
        (u32::MAX, u32::MAX),
        (12345, 678),
    ] {
        let raw = RawHandle { index, generation };
        assert_eq!(RawHandle::from_bits(raw.to_bits()), raw);
    }
    let a = RawHandle {
        index: 1,
        generation: 2,
    };
    let b = RawHandle {
        index: 2,
        generation: 1,
    };
    assert_ne!(a.to_bits(), b.to_bits());
}

needs! {
    memory, pipelines;
    #[test]
    fn handles_expose_their_slot() {
        let Some(device) = device() else { return };
        let buffer = storage(&device, 16);
        let copy = buffer;
        assert_eq!(copy.raw(), buffer.raw());
        let texture = target(&device, 2, 2, Format::Rgba8Unorm);
        let view = device
            .create_texture_view(texture, &TextureViewDesc::default())
            .unwrap();
        let sampler = device.create_sampler(&SamplerDesc::nearest("cts")).unwrap();
        // Distinct live objects of one kind have distinct slots.
        let other = storage(&device, 16);
        assert_ne!(other.raw(), buffer.raw());
        let _ = (view.raw(), sampler.raw());
    }
}

needs! {
    memory, staging, readback, compute, pipelines;
    #[test]
    fn work_in_flight_survives_its_inputs_being_destroyed() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let layout = layout(
            &device,
            &[BindingType::STORAGE_READ, BindingType::STORAGE_RW],
        );
        let pipeline = compute(
            &device,
            &library,
            "@group(0) @binding(0) var<storage, read> a: array<u32>;\n@group(0) @binding(1) var<storage, read_write> b: array<u32>;\n@compute @workgroup_size(64) fn main(@builtin(global_invocation_id) id: vec3<u32>) { b[id.x] = a[id.x] + 1u; }",
            vec![layout],
        );
        let values: Vec<u32> = (0..256).collect();
        let input = init(&device, RW, &u32_bytes(&values));
        let output = storage(&device, 1024);
        let group = group(
            &device,
            layout,
            vec![
                BindingResource::buffer(input),
                BindingResource::buffer(output),
            ],
        );
        dispatch(&device, pipeline, &[group], [4, 1, 1]);
        device.destroy_buffer(input);
        device.destroy_bind_group(group);
        assert_eq!(
            read_words(&device, output, 256),
            (1..=256).collect::<Vec<u32>>()
        );
        no_errors(&device);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn a_texture_destroyed_after_its_draw_still_draws() {
        let Some(device) = device() else { return };
        let source = device
            .create_texture(&TextureDesc::d2(
                "cts.source",
                2,
                2,
                Format::Rgba8Unorm,
                TextureUsage::COPY_SRC | TextureUsage::COPY_DST | TextureUsage::SAMPLED,
            ))
            .unwrap();
        device
            .write_texture(
                source,
                &TextureRegion::full(2, 2),
                &[0, 200, 0, 255].repeat(4),
                None,
            )
            .unwrap();
        let dst = target(&device, 2, 2, Format::Rgba8Unorm);
        submit(&device, |encoder| {
            encoder.copy_texture(
                source,
                &TextureRegion::full(2, 2),
                dst,
                &TextureRegion::full(2, 2),
            );
        });
        device.destroy_texture(source);
        assert_eq!(
            device.read_texture_rgba8(dst).unwrap(),
            [0, 200, 0, 255].repeat(4)
        );
    }
}

needs! {
    memory, copies;
    #[test]
    fn collect_garbage_frees_what_was_pending() {
        let Some(device) = device() else { return };
        let before = device.memory_report();
        let buffers: Vec<Buffer> = (0..3).map(|_| storage(&device, 256)).collect();
        submit(&device, |encoder| {
            for buffer in &buffers {
                encoder.clear_buffer(*buffer, 0, None);
            }
        });
        for buffer in &buffers {
            device.destroy_buffer(*buffer);
        }
        let pending = device.memory_report().pending_destroy as usize;
        assert!(pending <= 3);
        let fence = device.create_fence(0).unwrap();
        device
            .queue(QueueKind::Graphics)
            .submit(Vec::new(), &[], &[(fence.clone(), 1)])
            .unwrap();
        fence.wait(1, WAIT).unwrap();
        let freed = device.collect_garbage();
        assert_eq!(freed, pending);
        let after = device.memory_report();
        assert_eq!(after.pending_destroy, 0);
        assert_eq!(after.buffers, before.buffers);
        assert_eq!(after.buffer_bytes, before.buffer_bytes);
        assert_eq!(device.collect_garbage(), 0, "nothing left");
    }
}

needs! {
    memory, commands;
    #[test]
    fn end_frame_frees_finished_destroys() {
        let Some(device) = device() else { return };
        let before = device.memory_report();
        let texture = target(&device, 8, 8, Format::Rgba8Unorm);
        clear(&device, texture, [1.0; 4]);
        device.destroy_texture(texture);
        device.wait_idle().unwrap();
        device.end_frame(0);
        let after = device.memory_report();
        assert_eq!(after.pending_destroy, 0);
        assert_eq!(
            (after.textures, after.texture_bytes),
            (before.textures, before.texture_bytes)
        );
    }
}

needs! {
    memory, staging, readback, pipelines;
    #[test]
    fn destroyed_handles_fail_at_once() {
        let Some(device) = device() else { return };
        let buffer = storage(&device, 64);
        let texture = target(&device, 4, 4, Format::Rgba8Unorm);
        let view = device
            .create_texture_view(texture, &TextureViewDesc::default())
            .unwrap();
        device.destroy_buffer(buffer);
        device.destroy_texture(texture);
        device.destroy_texture_view(view);
        assert_eq!(device.texture_desc(texture), None);
        assert_eq!(device.view_texture(view), None);
        assert!(matches!(
            device.write_buffer(buffer, 0, &[0; 4]),
            Err(RhiError::InvalidHandle(_))
        ));
        assert!(matches!(
            device.write_texture(texture, &TextureRegion::full(4, 4), &[0; 64], None),
            Err(RhiError::InvalidHandle(_))
        ));
        assert!(matches!(
            device.read_buffer(buffer, 0, 4),
            Err(RhiError::InvalidHandle(_))
        ));
    }
}

needs! {
    memory, readback;
    #[test]
    fn invalid_handle_errors_name_the_handle() {
        let Some(device) = device() else { return };
        let buffer = storage(&device, 64);
        device.destroy_buffer(buffer);
        match device.read_buffer(buffer, 0, 4) {
            Err(RhiError::InvalidHandle(raw)) => assert_eq!(raw, buffer.raw()),
            other => panic!("{other:?}"),
        }
    }
}

needs! {
    memory, staging, readback, commands, timestamps, pipelines;
    #[test]
    fn destroying_twice_is_not_fatal() {
        let Some(device) = device() else { return };
        let buffer = storage(&device, 64);
        let texture = target(&device, 2, 2, Format::Rgba8Unorm);
        let sampler = device.create_sampler(&SamplerDesc::linear("cts")).unwrap();
        let view = device
            .create_texture_view(texture, &TextureViewDesc::default())
            .unwrap();
        let pool = device.create_timestamp_pool(2).unwrap();
        for _ in 0..2 {
            device.destroy_texture_view(view);
            device.destroy_buffer(buffer);
            device.destroy_texture(texture);
            device.destroy_sampler(sampler);
            device.destroy_timestamp_pool(pool);
        }
        // Whatever is logged is a bad handle, and the device keeps working.
        assert!(error_kinds(&device)
            .iter()
            .all(|k| *k == ValidationKind::InvalidHandle));
        let fresh = init(&device, RW, &[5u8; 16]);
        assert_eq!(device.read_buffer(fresh, 0, 16).unwrap(), vec![5u8; 16]);
    }
}

#[test]
fn reused_slots_get_new_generations() {
    let Some(device) = device() else { return };
    let mut stale = Vec::new();
    for _ in 0..50 {
        let buffer = storage(&device, 16);
        device.destroy_buffer(buffer);
        stale.push(buffer);
        device.wait_idle().unwrap();
        device.collect_garbage();
    }
    let live: Vec<Buffer> = (0..50).map(|_| storage(&device, 16)).collect();
    for old in &stale {
        for new in &live {
            assert_ne!(old, new);
            if old.raw().index == new.raw().index {
                assert_ne!(old.raw().generation, new.raw().generation);
            }
        }
        assert_eq!(device.buffer_desc(*old), None);
    }
    for new in &live {
        assert!(device.buffer_desc(*new).is_some());
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn a_stale_handle_never_reaches_the_new_resource() {
        let Some(device) = device() else { return };
        let old = storage(&device, 64);
        device.write_buffer(old, 0, &[1; 64]).unwrap();
        device.destroy_buffer(old);
        device.wait_idle().unwrap();
        device.collect_garbage();
        let new = init(&device, RW, &[2; 64]);
        assert!(device.write_buffer(old, 0, &[9; 64]).is_err());
        submit(&device, |encoder| encoder.clear_buffer(old, 0, None));
        assert_eq!(device.read_buffer(new, 0, 64).unwrap(), vec![2; 64]);
        assert!(error_kinds(&device).contains(&ValidationKind::InvalidHandle));
    }
}

#[test]
fn memory_report_counts_buffers_and_bytes() {
    let Some(device) = device() else { return };
    let before = device.memory_report();
    let a = storage(&device, 1000);
    let b = storage(&device, 24);
    let after = device.memory_report();
    assert_eq!(after.buffers, before.buffers + 2);
    assert_eq!(after.buffer_bytes, before.buffer_bytes + 1024);
    device.destroy_buffer(a);
    device.destroy_buffer(b);
    device.wait_idle().unwrap();
    device.collect_garbage();
    assert_eq!(device.memory_report().buffers, before.buffers);
}

needs! {
    memory, pipelines;
    #[test]
    fn memory_report_counts_every_kind() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let before = device.memory_report();
        let texture = target(&device, 4, 4, Format::Rgba8Unorm);
        let _view = device
            .create_texture_view(texture, &TextureViewDesc::default())
            .unwrap();
        let _sampler = device.create_sampler(&SamplerDesc::nearest("cts")).unwrap();
        let layout = layout(
            &device,
            &[
                BindingType::STORAGE_RW,
                BindingType::STORAGE_READ,
                BindingType::UniformBuffer,
            ],
        );
        let buffer = storage(&device, 16);
        let uniform = buffer_uniform(&device);
        let _group = group(
            &device,
            layout,
            vec![
                BindingResource::buffer(buffer),
                BindingResource::buffer(buffer),
                BindingResource::buffer(uniform),
            ],
        );
        let _pipeline = compute(
            &device,
            &library,
            "@compute @workgroup_size(13) fn main() {}",
            Vec::new(),
        );
        let after = device.memory_report();
        assert_eq!(after.textures, before.textures + 1);
        assert_eq!(after.views, before.views + 1);
        assert_eq!(after.samplers, before.samplers + 1);
        assert_eq!(after.bind_group_layouts, before.bind_group_layouts + 1);
        assert_eq!(after.bind_groups, before.bind_groups + 1);
        assert_eq!(after.pipelines, before.pipelines + 1);
        assert_eq!(after.buffers, before.buffers + 2);
    }
}

fn buffer_uniform(device: &Device) -> Buffer {
    buffer(device, 16, BufferUsage::UNIFORM | BufferUsage::COPY_DST)
}

needs! {
    memory, staging, commands;
    #[test]
    fn churn_does_not_grow_the_tables() {
        let Some(device) = device() else { return };
        let start = device.memory_report();
        for frame in 0..20u64 {
            let buffer = storage(&device, 4096);
            let texture = target(&device, 16, 16, Format::Rgba8Unorm);
            device
                .write_buffer(buffer, 0, &[frame as u8; 4096])
                .unwrap();
            clear(&device, texture, [0.5; 4]);
            device.destroy_buffer(buffer);
            device.destroy_texture(texture);
            device.end_frame(frame);
        }
        device.wait_idle().unwrap();
        device.collect_garbage();
        let end = device.memory_report();
        assert_eq!(
            (end.buffers, end.textures, end.pending_destroy),
            (start.buffers, start.textures, 0)
        );
        assert_eq!(
            (end.buffer_bytes, end.texture_bytes),
            (start.buffer_bytes, start.texture_bytes)
        );
    }
}

wgpu_only! {
    #[test]
    fn gpu_resources_wrap_the_basics() {
        let Some(device) = device() else { return };
        let resources = GpuResources::new(device.clone());
        assert_eq!(resources.device().label(), device.label());
        let buffer = resources.create_buffer("cts.gpu_buffer", 64).unwrap();
        assert_eq!((buffer.label.as_str(), buffer.size), ("cts.gpu_buffer", 64));
        device.write_buffer(buffer.buffer, 0, &[6; 64]).unwrap();
        assert_eq!(
            device.read_buffer(buffer.buffer, 0, 64).unwrap(),
            vec![6; 64]
        );
        let texture = resources.create_texture("cts.gpu_texture", 8, 4).unwrap();
        assert_eq!((texture.width, texture.height), (8, 4));
        let desc = device.texture_desc(texture.texture).unwrap();
        assert_eq!(desc.extent, [8, 4, 1]);
        assert!(matches!(
            desc.format,
            Format::Rgba8Unorm | Format::Rgba8UnormSrgb
        ));
        assert!(desc
            .usage
            .contains(TextureUsage::SAMPLED | TextureUsage::COPY_DST));
        let (raw_buffer, raw_texture) = (buffer.buffer, texture.texture);
        resources.destroy_buffer(buffer);
        resources.destroy_texture(texture);
        assert_eq!(device.buffer_desc(raw_buffer), None);
        assert_eq!(device.texture_desc(raw_texture), None);
    }
}

wgpu_only! {
    #[test]
    fn gpu_resources_build_raster_pipelines() {
        let Some(device) = device() else { return };
        let resources = GpuResources::new(device.clone());
        let pipeline = resources
            .create_pipeline("cts.gpu_pipeline", &fullscreen_source([1.0; 4], 0.5))
            .unwrap();
        assert_eq!(pipeline.label, "cts.gpu_pipeline");
        assert_eq!(
            device.pipeline_cache().status(pipeline.pipeline),
            PipelineStatus::Ready
        );
        assert!(resources
            .create_pipeline("cts.broken", "@vertex fn vs( {")
            .is_err());
    }
}

wgpu_only! {
    #[test]
    fn gpu_resources_open_headless() {
        if let Some(device) = Device::headless_for_test() {
            let resources = GpuResources::new(device);
            assert!(!resources.device().is_lost());
        }
    }
}

needs! {
    memory, commands, timestamps, pipelines;
    /// One of each kind the RHI can destroy (RHI-24), and the destroy call's name for each.
    struct Six {
        buffer: Buffer,
        texture: Texture,
        view: TextureView,
        sampler: Sampler,
        group: BindGroup,
        pool: TimestampPool,
    }
}

needs! {
    memory, commands, timestamps, pipelines;
    const SIX_CALLS: [&str; 6] = [
        "destroy_buffer",
        "destroy_texture",
        "destroy_texture_view",
        "destroy_sampler",
        "destroy_bind_group",
        "destroy_timestamp_pool",
    ];
}

needs! {
    memory, commands, timestamps, pipelines;
    fn six(device: &Device) -> Six {
        let buffer = storage(device, 64);
        let texture = target(device, 2, 2, Format::Rgba8Unorm);
        let view = device
            .create_texture_view(texture, &TextureViewDesc::default())
            .unwrap();
        let sampler = device.create_sampler(&SamplerDesc::linear("cts")).unwrap();
        let layout = layout(device, &[BindingType::STORAGE_RW]);
        let group = group(device, layout, vec![BindingResource::buffer(buffer)]);
        let pool = device.create_timestamp_pool(2).unwrap();
        Six {
            buffer,
            texture,
            view,
            sampler,
            group,
            pool,
        }
    }
}

needs! {
    memory, commands, timestamps, pipelines;
    fn destroy_six(device: &Device, s: &Six) {
        device.destroy_buffer(s.buffer);
        device.destroy_texture(s.texture);
        device.destroy_texture_view(s.view);
        device.destroy_sampler(s.sampler);
        device.destroy_bind_group(s.group);
        device.destroy_timestamp_pool(s.pool);
    }
}

needs! {
    memory, staging, readback, commands, timestamps, pipelines;
    /// The second destroys log exactly six `InvalidHandle`s, in call order, and change nothing else.
    fn second_destroys_report(device: &Device) {
        let s = six(device);
        no_errors(device);
        let count = device.validation_error_count();
        destroy_six(device, &s);
        no_errors(device);
        assert_eq!(device.validation_error_count(), count);
        let pending = device.memory_report().pending_destroy;
        destroy_six(device, &s);
        let errors = device.take_validation_errors();
        assert_eq!(errors.len(), 6, "{errors:?}");
        for (error, call) in errors.iter().zip(SIX_CALLS) {
            assert_eq!(error.kind, ValidationKind::InvalidHandle);
            assert!(error.message.starts_with(call), "{}", error.message);
        }
        assert_eq!(device.validation_error_count(), count + 6);
        assert_eq!(device.memory_report().pending_destroy, pending);
        let fresh = init(device, RW, &[5u8; 16]);
        assert_eq!(device.read_buffer(fresh, 0, 16).unwrap(), vec![5u8; 16]);
    }
}

needs! {
    memory, staging, readback, commands, timestamps, pipelines;
    #[test]
    fn every_handle_kind_reports_a_second_destroy() {
        let Some(device) = device() else { return };
        second_destroys_report(&device);
    }
}

needs! {
    memory, staging, readback, commands, timestamps, pipelines;
    #[test]
    fn stale_destroys_report_with_validation_off() {
        let Some(device) = device() else { return };
        device.set_validation(false);
        second_destroys_report(&device);
    }
}

needs! {
    memory, readback, commands, timestamps, pipelines;
    #[test]
    fn stale_destroy_after_reuse_spares_the_new_resource() {
        let Some(device) = device() else { return };
        let settle = |device: &Device| {
            device.wait_idle().unwrap();
            device.collect_garbage();
        };
        let texture = target(&device, 2, 2, Format::Rgba8Unorm);
        let layout = layout(&device, &[BindingType::STORAGE_RW]);
        let buffer = storage(&device, 64);

        let old = device
            .create_texture_view(texture, &TextureViewDesc::default())
            .unwrap();
        device.destroy_texture_view(old);
        settle(&device);
        let new = device
            .create_texture_view(texture, &TextureViewDesc::default())
            .unwrap();
        device.destroy_texture_view(old);
        assert_eq!(error_kinds(&device), [ValidationKind::InvalidHandle]);
        clear(&device, new, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(device.view_texture(new), Some(texture));
        no_errors(&device);

        let old = device.create_sampler(&SamplerDesc::linear("cts")).unwrap();
        device.destroy_sampler(old);
        settle(&device);
        let new = device.create_sampler(&SamplerDesc::linear("cts")).unwrap();
        device.destroy_sampler(old);
        assert_eq!(error_kinds(&device), [ValidationKind::InvalidHandle]);
        let sampled = layout_for(
            &device,
            ShaderStages::COMPUTE,
            &[BindingType::Sampler(SamplerKind::Filtering)],
        );
        group(&device, sampled, vec![BindingResource::Sampler(new)]);
        no_errors(&device);

        let old = group(&device, layout, vec![BindingResource::buffer(buffer)]);
        device.destroy_bind_group(old);
        settle(&device);
        let new = group(&device, layout, vec![BindingResource::buffer(buffer)]);
        device.destroy_bind_group(old);
        assert_eq!(error_kinds(&device), [ValidationKind::InvalidHandle]);
        let library = ShaderLibrary::new();
        let pipeline = compute(&device, &library, WRITE_SEVEN, vec![layout]);
        dispatch(&device, pipeline, &[new], [1, 1, 1]);
        assert_eq!(read_words(&device, buffer, 1), [7]);
        no_errors(&device);

        let old = device.create_timestamp_pool(2).unwrap();
        device.destroy_timestamp_pool(old);
        settle(&device);
        let new = device.create_timestamp_pool(2).unwrap();
        device.destroy_timestamp_pool(old);
        assert_eq!(error_kinds(&device), [ValidationKind::InvalidHandle]);
        submit(&device, |encoder| encoder.resolve_timestamps(new, 0, 2));
        assert!(device.read_timestamps(new, 0, 2).is_ok());
        no_errors(&device);
    }
}

needs! {
    memory, pipelines;
    const WRITE_SEVEN: &str = r#"
@group(0) @binding(0) var<storage, read_write> out: array<u32>;
@compute @workgroup_size(1) fn main() { out[0] = 7u; }
"#;
}
