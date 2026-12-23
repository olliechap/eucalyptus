//! Buffers: descriptions, creation with data, CPU writes and their ordering, ranged reads,
//! memory locations, GPU copies and clears, and usage and range rules reported as errors.

use crate::target::*;

use crate::util::*;

needs! {
    memory;
    /// Rounding a size up to 4 bytes must not wrap it to an empty buffer.
    #[test]
    fn a_buffer_size_near_the_largest_number_is_refused() {
        let Some(device) = device() else { return };
        for size in [u64::MAX, u64::MAX - 2, u64::MAX - 3] {
            let refused = device.create_buffer(&BufferDesc::new("cts", size, BufferUsage::COPY_DST));
            assert!(
                matches!(refused, Err(RhiError::OutOfMemory { .. })),
                "{size}: {refused:?}"
            );
        }
    }
}

#[test]
fn buffer_desc_new_is_device_local_and_exclusive() {
    let desc = BufferDesc::new("cts", 64, BufferUsage::UNIFORM);
    assert_eq!(desc.label, "cts");
    assert_eq!(desc.size, 64);
    assert_eq!(desc.usage, BufferUsage::UNIFORM);
    assert_eq!(desc.memory, MemoryLocation::DeviceLocal);
    assert_eq!(desc.sharing, SharingMode::Exclusive);
    let upload = desc.with_memory(MemoryLocation::Upload);
    assert_eq!(upload.memory, MemoryLocation::Upload);
    assert_eq!(upload.size, 64);
}

#[test]
fn buffer_desc_reads_back_as_created() {
    let Some(device) = device() else { return };
    let mut desc = BufferDesc::new("cts.desc", 256, RW | BufferUsage::VERTEX);
    desc.sharing = SharingMode::Concurrent;
    let buffer = device.create_buffer(&desc).unwrap();
    assert_eq!(device.buffer_desc(buffer), Some(desc));
}

#[test]
fn created_buffers_have_distinct_handles() {
    let Some(device) = device() else { return };
    let a = storage(&device, 16);
    let b = storage(&device, 16);
    assert_ne!(a, b);
    assert_ne!(a.raw(), b.raw());
}

needs! {
    memory, staging, readback;
    #[test]
    fn create_buffer_init_holds_its_bytes() {
        let Some(device) = device() else { return };
        let data = Rng(1).bytes(1024);
        let buffer = init(&device, RW, &data);
        assert_eq!(device.read_buffer(buffer, 0, 1024).unwrap(), data);
    }
}

needs! {
    memory, staging, readback, commands, pipelines;
    #[test]
    fn create_buffer_init_with_uniform_usage_is_readable_by_shaders() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let uniform = init(&device, BufferUsage::UNIFORM, &u32_bytes(&[11, 22, 33, 44]));
        let out = storage(&device, 16);
        let layout = layout(
            &device,
            &[BindingType::UniformBuffer, BindingType::STORAGE_RW],
        );
        let pipeline = compute(
            &device,
            &library,
            r#"
@group(0) @binding(0) var<uniform> input: vec4<u32>;
@group(0) @binding(1) var<storage, read_write> out: array<u32>;
@compute @workgroup_size(1) fn main() {
    for (var i = 0u; i < 4u; i++) { out[i] = input[i] * 2u; }
}"#,
            vec![layout],
        );
        let group = group(
            &device,
            layout,
            vec![
                BindingResource::buffer(uniform),
                BindingResource::buffer(out),
            ],
        );
        dispatch(&device, pipeline, &[group], [1, 1, 1]);
        assert_eq!(read_words(&device, out, 4), [22, 44, 66, 88]);
    }
}

needs! {
    memory, staging, readback;
    #[test]
    fn write_buffer_lands_at_its_offset() {
        let Some(device) = device() else { return };
        let buffer = init(&device, RW, &[0xee; 64]);
        device
            .write_buffer(buffer, 16, &[1, 2, 3, 4, 5, 6, 7, 8])
            .unwrap();
        let back = device.read_buffer(buffer, 0, 64).unwrap();
        assert_eq!(&back[..16], &[0xee; 16]);
        assert_eq!(&back[16..24], &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(&back[24..], &[0xee; 40]);
    }
}

needs! {
    memory, staging, readback;
    #[test]
    fn later_writes_to_one_range_win() {
        let Some(device) = device() else { return };
        let buffer = storage(&device, 32);
        device.write_buffer(buffer, 0, &[1; 32]).unwrap();
        device.write_buffer(buffer, 8, &[2; 8]).unwrap();
        device.write_buffer(buffer, 8, &[3; 4]).unwrap();
        let back = device.read_buffer(buffer, 0, 32).unwrap();
        assert_eq!(&back[..8], &[1; 8]);
        assert_eq!(&back[8..12], &[3; 4]);
        assert_eq!(&back[12..16], &[2; 4]);
        assert_eq!(&back[16..], &[1; 16]);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn writes_land_before_the_next_submit_and_not_before_earlier_ones() {
        let Some(device) = device() else { return };
        let source = storage(&device, 16);
        let first_copy = storage(&device, 16);
        device.write_buffer(source, 0, &[1; 16]).unwrap();
        submit(&device, |encoder| {
            encoder.copy_buffer(source, 0, first_copy, 0, 16)
        });
        device.write_buffer(source, 0, &[2; 16]).unwrap();
        assert_eq!(device.read_buffer(first_copy, 0, 16).unwrap(), vec![1; 16]);
        assert_eq!(device.read_buffer(source, 0, 16).unwrap(), vec![2; 16]);
    }
}

needs! {
    memory, staging, readback;
    #[test]
    fn write_buffer_with_fills_exactly_size_bytes() {
        let Some(device) = device() else { return };
        let buffer = init(&device, RW, &[0; 64]);
        let mut seen = 0;
        device
            .write_buffer_with(buffer, 8, 24, |bytes| {
                seen = bytes.len();
                for (i, b) in bytes.iter_mut().enumerate() {
                    *b = i as u8 + 1;
                }
            })
            .unwrap();
        assert_eq!(seen, 24);
        let back = device.read_buffer(buffer, 0, 64).unwrap();
        assert_eq!(&back[..8], &[0; 8]);
        assert_eq!(back[8..32], (1..=24).collect::<Vec<u8>>());
        assert_eq!(&back[32..], &[0; 32]);
    }
}

needs! {
    memory, staging;
    #[test]
    fn write_buffer_past_the_end_is_an_error() {
        let Some(device) = device() else { return };
        let buffer = storage(&device, 16);
        assert!(device.write_buffer(buffer, 16, &[0; 4]).is_err());
        assert!(device.write_buffer(buffer, 0, &[0; 20]).is_err());
        assert!(device.write_buffer(buffer, u64::MAX - 2, &[0; 4]).is_err());
        assert!(device.write_buffer_with(buffer, 8, 16, |_| {}).is_err());
    }
}

needs! {
    memory, staging, readback;
    #[test]
    fn a_refused_write_changes_nothing() {
        let Some(device) = device() else { return };
        let buffer = init(&device, RW, &[9; 16]);
        assert!(device.write_buffer(buffer, 8, &[1; 12]).is_err());
        assert_eq!(device.read_buffer(buffer, 0, 16).unwrap(), vec![9; 16]);
    }
}

needs! {
    memory, staging, readback;
    #[test]
    fn read_buffer_returns_the_requested_range() {
        let Some(device) = device() else { return };
        let data: Vec<u8> = (0..=255).collect();
        let buffer = init(&device, RW, &data);
        assert_eq!(device.read_buffer(buffer, 0, 256).unwrap(), data);
        assert_eq!(device.read_buffer(buffer, 4, 8).unwrap(), data[4..12]);
        assert_eq!(device.read_buffer(buffer, 248, 8).unwrap(), data[248..]);
    }
}

needs! {
    memory, readback;
    #[test]
    fn read_buffer_past_the_end_is_an_error() {
        let Some(device) = device() else { return };
        let buffer = storage(&device, 64);
        assert!(device.read_buffer(buffer, 0, 68).is_err());
        assert!(device.read_buffer(buffer, 64, 4).is_err());
        assert!(device.read_buffer_async(buffer, 60, 8).is_err());
    }
}

needs! {
    memory, staging, readback, commands, pipelines;
    #[test]
    fn upload_memory_buffers_serve_as_uniforms() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let uniform = device
            .create_buffer(
                &BufferDesc::new("cts.upload", 16, BufferUsage::UNIFORM)
                    .with_memory(MemoryLocation::Upload),
            )
            .unwrap();
        device
            .write_buffer(uniform, 0, &u32_bytes(&[7, 8, 9, 10]))
            .unwrap();
        let out = storage(&device, 16);
        let layout = layout(
            &device,
            &[BindingType::UniformBuffer, BindingType::STORAGE_RW],
        );
        let pipeline = compute(
            &device,
            &library,
            r#"
@group(0) @binding(0) var<uniform> input: vec4<u32>;
@group(0) @binding(1) var<storage, read_write> out: array<u32>;
@compute @workgroup_size(1) fn main() { for (var i = 0u; i < 4u; i++) { out[i] = input[i]; } }"#,
            vec![layout],
        );
        let group = group(
            &device,
            layout,
            vec![
                BindingResource::buffer(uniform),
                BindingResource::buffer(out),
            ],
        );
        dispatch(&device, pipeline, &[group], [1, 1, 1]);
        assert_eq!(read_words(&device, out, 4), [7, 8, 9, 10]);
    }
}

needs! {
    memory, readback;
    #[test]
    fn readback_memory_refuses_other_usages() {
        let Some(device) = device() else { return };
        let desc = BufferDesc::new(
            "cts.readback",
            32,
            BufferUsage::STORAGE | BufferUsage::COPY_DST,
        )
        .with_memory(MemoryLocation::Readback);
        assert!(device.create_buffer(&desc).is_err());
    }
}

needs! {
    memory, staging, readback;
    #[test]
    fn device_upload_memory_behaves_as_device_local() {
        let Some(device) = device() else { return };
        let buffer = device
            .create_buffer(
                &BufferDesc::new("cts.rebar", 64, RW).with_memory(MemoryLocation::DeviceUpload),
            )
            .unwrap();
        device.write_buffer(buffer, 0, &[3; 64]).unwrap();
        assert_eq!(device.read_buffer(buffer, 0, 64).unwrap(), vec![3; 64]);
    }
}

#[test]
fn a_buffer_larger_than_the_device_allows_is_an_error() {
    let Some(device) = device() else { return };
    let size = device.caps().max_buffer_size.saturating_add(1 << 20);
    let before = device.memory_report().buffers;
    assert!(device
        .create_buffer(&BufferDesc::new("cts.huge", size, BufferUsage::STORAGE))
        .is_err());
    assert_eq!(device.memory_report().buffers, before);
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn copy_buffer_moves_a_range() {
        let Some(device) = device() else { return };
        let data: Vec<u8> = (0..64).collect();
        let src = init(&device, RW, &data);
        let dst = init(&device, RW, &[0xff; 64]);
        submit(&device, |encoder| encoder.copy_buffer(src, 8, dst, 32, 16));
        let back = device.read_buffer(dst, 0, 64).unwrap();
        assert_eq!(&back[..32], &[0xff; 32]);
        assert_eq!(back[32..48], data[8..24]);
        assert_eq!(&back[48..], &[0xff; 16]);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn copies_in_one_list_run_in_order() {
        let Some(device) = device() else { return };
        let a = init(&device, RW, &[1; 16]);
        let b = init(&device, RW, &[2; 16]);
        let c = storage(&device, 16);
        submit(&device, |encoder| {
            encoder.copy_buffer(a, 0, c, 0, 16);
            encoder.copy_buffer(c, 0, b, 0, 8);
            encoder.copy_buffer(b, 8, c, 0, 8);
        });
        let back_b = device.read_buffer(b, 0, 16).unwrap();
        let back_c = device.read_buffer(c, 0, 16).unwrap();
        assert_eq!(back_b, [[1u8; 8], [2; 8]].concat());
        assert_eq!(back_c, [[2u8; 8], [1; 8]].concat());
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn clear_buffer_zeroes_a_range() {
        let Some(device) = device() else { return };
        let buffer = init(&device, RW, &[7; 64]);
        submit(&device, |encoder| {
            encoder.clear_buffer(buffer, 16, Some(16))
        });
        let back = device.read_buffer(buffer, 0, 64).unwrap();
        assert_eq!(&back[..16], &[7; 16]);
        assert_eq!(&back[16..32], &[0; 16]);
        assert_eq!(&back[32..], &[7; 32]);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn clear_buffer_without_a_size_reaches_the_end() {
        let Some(device) = device() else { return };
        let buffer = init(&device, RW, &[7; 64]);
        submit(&device, |encoder| encoder.clear_buffer(buffer, 40, None));
        let back = device.read_buffer(buffer, 0, 64).unwrap();
        assert_eq!(&back[..40], &[7; 40]);
        assert_eq!(&back[40..], &[0; 24]);
    }
}

needs! {
    memory, staging, copies;
    #[test]
    fn clear_buffer_off_four_bytes_is_reported() {
        let Some(device) = device() else { return };
        let buffer = init(&device, RW, &[7; 64]);
        let errors = errors_during(&device, || {
            submit(&device, |encoder| {
                encoder.clear_buffer(buffer, 2, Some(8));
                encoder.clear_buffer(buffer, 0, Some(6));
            });
        });
        assert!(errors >= 1, "{errors}");
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn update_buffer_lands_in_stream_order() {
        let Some(device) = device() else { return };
        let buffer = storage(&device, 16);
        let snapshot = storage(&device, 16);
        submit(&device, |encoder| {
            encoder.update_buffer(buffer, 0, &[1; 16]);
            encoder.copy_buffer(buffer, 0, snapshot, 0, 16);
            encoder.update_buffer(buffer, 4, &[2; 8]);
        });
        assert_eq!(device.read_buffer(snapshot, 0, 16).unwrap(), vec![1; 16]);
        assert_eq!(
            device.read_buffer(buffer, 0, 16).unwrap(),
            [[1u8; 4], [2; 4], [2; 4], [1; 4]].concat()
        );
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn update_buffer_off_four_bytes_is_reported() {
        let Some(device) = device() else { return };
        let buffer = init(&device, RW, &[5; 16]);
        let errors = errors_during(&device, || {
            submit(&device, |encoder| {
                encoder.update_buffer(buffer, 0, &[1; 6]);
                encoder.update_buffer(buffer, 2, &[1; 4]);
            });
        });
        assert!(errors >= 1, "{errors}");
        assert_eq!(device.read_buffer(buffer, 0, 16).unwrap(), vec![5; 16]);
    }
}

needs! {
    memory, staging, copies;
    #[test]
    fn copy_buffer_out_of_range_is_reported() {
        let Some(device) = device() else { return };
        let src = init(&device, RW, &[1; 16]);
        let dst = init(&device, RW, &[9; 16]);
        let errors = errors_during(&device, || {
            submit(&device, |encoder| {
                encoder.copy_buffer(src, 8, dst, 0, 16);
                encoder.copy_buffer(src, 0, dst, 12, 8);
            });
        });
        assert!(errors >= 1, "{errors}");
    }
}

needs! {
    memory, staging, copies;
    #[test]
    fn copy_buffer_needs_copy_usages() {
        let Some(device) = device() else { return };
        let no_src = init(
            &device,
            BufferUsage::STORAGE | BufferUsage::COPY_DST,
            &[1; 16],
        );
        let no_dst = init(
            &device,
            BufferUsage::STORAGE | BufferUsage::COPY_SRC,
            &[2; 16],
        );
        let ok = init(&device, RW, &[3; 16]);
        let errors = errors_during(&device, || {
            submit(&device, |encoder| {
                encoder.copy_buffer(no_src, 0, ok, 0, 16);
                encoder.copy_buffer(ok, 0, no_dst, 0, 16);
            });
            device.wait_idle().unwrap();
        });
        assert!(errors >= 1, "{errors}");
    }
}

needs! {
    memory, pipelines;
    #[test]
    fn storage_bindings_need_storage_usage() {
        let Some(device) = device() else { return };
        let plain = buffer(&device, 64, BufferUsage::COPY_DST | BufferUsage::COPY_SRC);
        let layout = layout(&device, &[BindingType::STORAGE_RW]);
        let result = device.create_bind_group(&BindGroupDesc::sequential(
            "cts.bad",
            layout,
            vec![BindingResource::buffer(plain)],
        ));
        assert!(result.is_err());
    }
}

needs! {
    memory, commands, pipelines;
    #[test]
    fn vertex_buffers_need_vertex_usage() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let not_vertex = storage(&device, 64);
        let errors = errors_during(&device, || {
            let pipeline = points_pipeline(&device, &library);
            let target = target(&device, 8, 8, Format::Rgba8Unorm);
            submit(&device, |encoder| {
                encoder.begin_render_pass(&RenderPassDesc {
                    label: "cts.vb".into(),
                    color: vec![ColorAttachment::clear(target, [0.0; 4])],
                    ..RenderPassDesc::default()
                });
                encoder.set_pipeline(pipeline);
                encoder.set_vertex_buffer(0, not_vertex, 0);
                encoder.end_render_pass();
            });
            device.wait_idle().unwrap();
        });
        assert!(errors >= 1);
    }
}
