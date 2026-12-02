//! What the Vulkan backend promises beyond the shared suite (RHI-10a): adapters and caps against
//! what `wgpu` reports for the same adapters, memory heaps, the queue plan, fences ordering work
//! across real queues, command pool recycling, foreign handles, and device loss; and memory
//! (RHI-10b): dedicated render targets, blocks, placed resources sharing a heap, every format,
//! and the driver's budget. On lavapipe
//! here; each test returns early without a Vulkan 1.3 adapter unless `EUC_REQUIRE_GPU=1`.

use std::time::Duration;

use euc_rhi::{
    gpu_required, BackendKind, BackendPreference, BufferDesc, BufferUsage, DeviceDesc, DeviceType,
    Format, HeapClass, InstanceDesc, QueueKind, RhiError, TextureDesc, TextureUsage,
    ValidationKind, REQUIRE_GPU_VAR,
};
use euc_rhi_vulkan::{Device, Instance};

const WAIT: Duration = Duration::from_secs(60);
const KINDS: [QueueKind; 3] = [
    QueueKind::Graphics,
    QueueKind::AsyncCompute,
    QueueKind::Copy,
];

fn instance() -> Option<Instance> {
    let instance = Instance::new(&InstanceDesc {
        api_validation: true,
        ..InstanceDesc::default()
    })
    .unwrap();
    if instance.adapters().is_empty() {
        assert!(
            !gpu_required(),
            "{REQUIRE_GPU_VAR}=1 but this machine has no Vulkan 1.3 adapter"
        );
        return None;
    }
    Some(instance)
}

fn device() -> Option<Device> {
    let instance = instance()?;
    Some(
        instance
            .create_device(instance.best_adapter()?, &DeviceDesc::for_test())
            .unwrap(),
    )
}

fn no_errors(device: &Device) {
    let errors = device.take_validation_errors();
    assert!(errors.is_empty(), "{errors:?}");
}

fn submit_empty(device: &Device, kind: QueueKind) -> u64 {
    device
        .queue(kind)
        .submit(vec![device.encoder(kind).finish()], &[], &[])
        .unwrap()
}

#[test]
fn public_types_are_send_and_sync() {
    fn check<T: Send + Sync>() {}
    check::<Instance>();
    check::<Device>();
    check::<euc_rhi_vulkan::Queue>();
    check::<euc_rhi_vulkan::Fence>();
    check::<euc_rhi_vulkan::CommandEncoder>();
    check::<euc_rhi_vulkan::CommandList>();
}

#[test]
fn another_backend_preference_lists_nothing() {
    for backend in [
        BackendPreference::Dx12,
        BackendPreference::Metal,
        BackendPreference::Gl,
    ] {
        let instance = Instance::new(&InstanceDesc {
            backend,
            api_validation: false,
        })
        .unwrap();
        assert!(instance.adapters().is_empty());
        assert_eq!(instance.best_adapter(), None);
        assert!(matches!(
            instance.create_device(euc_rhi::AdapterId(0), &DeviceDesc::for_test()),
            Err(RhiError::NoAdapter)
        ));
    }
}

#[test]
fn every_adapter_is_vulkan_and_wgpu_lists_it_too() {
    let Some(instance) = instance() else { return };
    let wgpu = euc_rhi::Instance::new(&InstanceDesc {
        backend: BackendPreference::Vulkan,
        api_validation: false,
    })
    .unwrap()
    .adapters();
    for adapter in instance.adapters() {
        assert_eq!(adapter.backend, BackendKind::Vulkan);
        assert!(
            wgpu.iter().any(|w| w.vendor_id == adapter.vendor_id
                && w.device_id == adapter.device_id
                && w.name == adapter.name),
            "{} is not in wgpu's Vulkan list",
            adapter.name
        );
    }
}

#[test]
fn caps_agree_with_wgpu_on_the_same_adapter() {
    let Some(device) = device() else { return };
    let info = device.info();
    let wgpu_instance = euc_rhi::Instance::new(&InstanceDesc {
        backend: BackendPreference::Vulkan,
        api_validation: false,
    })
    .unwrap();
    let Some(wgpu) = wgpu_instance
        .adapters()
        .into_iter()
        .find(|w| w.vendor_id == info.vendor_id && w.device_id == info.device_id)
    else {
        return;
    };
    // A device's caps, since an adapter's carry no timestamp period on wgpu.
    let wgpu_device = wgpu_instance
        .create_device(wgpu.id, &DeviceDesc::for_test())
        .unwrap();
    let (ours, theirs) = (device.caps(), wgpu_device.caps());
    assert_eq!(ours.texture_compression_bc, theirs.texture_compression_bc);
    assert_eq!(ours.timestamps, theirs.timestamps);
    assert_eq!(ours.wireframe, theirs.wireframe);
    assert_eq!(ours.indirect_first_instance, theirs.indirect_first_instance);
    assert_eq!(ours.float32_filterable, theirs.float32_filterable);
    assert_eq!(ours.rg11b10_renderable, theirs.rg11b10_renderable);
    if ours.timestamps {
        assert_eq!(ours.timestamp_period_ns, theirs.timestamp_period_ns);
    }
    // wgpu may hold limits below the driver's; the native backend reports the driver's.
    assert!(ours.max_texture_dimension_2d >= theirs.max_texture_dimension_2d);
    assert!(ours.max_storage_buffer_binding_size >= theirs.max_storage_buffer_binding_size);
    assert!(ours.max_color_attachments >= theirs.max_color_attachments);
    assert!(ours.compute && ours.shader_depth_loads);
    assert_eq!(info.device_type, wgpu.device_type);
    assert_eq!(info.vendor, wgpu.vendor);
}

#[test]
fn memory_heaps_back_the_dedicated_memory_figure() {
    let Some(instance) = instance() else { return };
    for adapter in instance.adapters() {
        let heaps = instance.memory_heaps(adapter.id).unwrap();
        assert!(
            heaps.iter().any(|h| h.device_local && h.size > 0),
            "{heaps:?}"
        );
        let local: u64 = heaps
            .iter()
            .filter(|h| h.device_local)
            .map(|h| h.size)
            .sum();
        match adapter.device_type {
            DeviceType::Integrated | DeviceType::Cpu => {
                assert_eq!(adapter.dedicated_memory_bytes, 0)
            }
            _ => assert_eq!(adapter.dedicated_memory_bytes, local),
        }
    }
    assert!(instance.memory_heaps(euc_rhi::AdapterId(99)).is_none());
}

#[test]
fn the_queue_plan_names_a_queue_for_every_kind() {
    let Some(device) = device() else { return };
    let plan = device.queue_plan();
    assert!(!plan.queues.is_empty());
    for kind in KINDS {
        assert!(plan.for_kind(kind) < plan.queues.len());
    }
    assert_eq!(device.caps().async_compute, plan.async_compute());
    // Each Vulkan queue is created once.
    let mut slots = plan.queues.clone();
    slots.sort_by_key(|s| (s.family, s.index));
    slots.dedup();
    assert_eq!(slots.len(), plan.queues.len());
}

#[test]
fn fences_chain_work_across_every_queue() {
    let Some(device) = device() else { return };
    let fence = device.create_fence(0).unwrap();
    let mut serials = Vec::new();
    for (step, kind) in KINDS.into_iter().cycle().take(9).enumerate() {
        let value = step as u64 + 1;
        let waits = if step == 0 {
            Vec::new()
        } else {
            vec![(fence.clone(), value - 1)]
        };
        serials.push(
            device
                .queue(kind)
                .submit(
                    vec![device.encoder(kind).finish()],
                    &waits,
                    &[(fence.clone(), value)],
                )
                .unwrap(),
        );
    }
    assert!(serials.windows(2).all(|w| w[0] < w[1]), "{serials:?}");
    fence.wait(9, WAIT).unwrap();
    assert_eq!(fence.completed_value(), 9);
    device.wait_idle().unwrap();
    assert_eq!(device.completed_serial(), device.submitted_serial());
    no_errors(&device);
}

#[test]
fn completed_never_passes_submitted_under_load_from_many_threads() {
    let Some(device) = device() else { return };
    std::thread::scope(|scope| {
        for kind in KINDS {
            let device = &device;
            scope.spawn(move || {
                for _ in 0..50 {
                    submit_empty(device, kind);
                    assert!(device.completed_serial() <= device.submitted_serial());
                }
            });
        }
    });
    device.wait_idle().unwrap();
    assert_eq!(device.submitted_serial(), 150);
    assert_eq!(device.completed_serial(), 150);
    no_errors(&device);
}

#[test]
fn command_pools_are_recycled_once_their_submit_completes() {
    let Some(device) = device() else { return };
    for _ in 0..20 {
        submit_empty(&device, QueueKind::Graphics);
    }
    device.wait_idle().unwrap();
    let (in_flight, free) = device.command_pools();
    assert_eq!(in_flight, 0);
    assert!(free >= 1);
    // Steady recording reuses the free pools instead of making new ones.
    for _ in 0..20 {
        submit_empty(&device, QueueKind::Graphics);
        device.wait_idle().unwrap();
    }
    assert_eq!(device.command_pools(), (0, free));
    no_errors(&device);
}

#[test]
fn a_list_dropped_unsubmitted_gives_its_pool_back() {
    let Some(device) = device() else { return };
    device.wait_idle().unwrap();
    let (_, before) = device.command_pools();
    drop(device.encoder(QueueKind::Graphics).finish());
    drop(device.encoder(QueueKind::Graphics));
    let (in_flight, after) = device.command_pools();
    assert_eq!(in_flight, 0);
    assert_eq!(after, before.max(1));
    no_errors(&device);
}

#[test]
fn end_frame_with_one_frame_in_flight_drains_the_queue() {
    let Some(device) = device() else { return };
    device.set_max_frames_in_flight(1);
    for frame in 0..5 {
        submit_empty(&device, QueueKind::Graphics);
        device.end_frame(frame);
        assert_eq!(device.completed_serial(), device.submitted_serial());
    }
    no_errors(&device);
}

#[test]
fn a_fence_dropped_in_flight_outlives_its_submit() {
    let Some(device) = device() else { return };
    for _ in 0..10 {
        let fence = device.create_fence(0).unwrap();
        device
            .queue(QueueKind::Graphics)
            .submit(Vec::new(), &[], &[(fence, 1)])
            .unwrap();
    }
    device.wait_idle().unwrap();
    device.poll();
    // The validation layer, when installed, reports a semaphore destroyed while in use.
    no_errors(&device);
}

#[test]
fn a_list_for_another_kind_is_reported() {
    let Some(device) = device() else { return };
    let list = device.encoder(QueueKind::Graphics).finish();
    let serial = device
        .queue(QueueKind::Copy)
        .submit(vec![list], &[], &[])
        .unwrap();
    assert!(serial > 0);
    let errors = device.take_validation_errors();
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert_eq!(errors[0].kind, ValidationKind::EncoderState);
    device.wait_idle().unwrap();
    no_errors(&device);
}

#[test]
fn another_devices_fence_is_refused_and_takes_no_serial() {
    let (Some(a), Some(b)) = (device(), device()) else {
        return;
    };
    let foreign = b.create_fence(0).unwrap();
    let before = a.submitted_serial();
    let result = a
        .queue(QueueKind::Graphics)
        .submit(Vec::new(), &[], &[(foreign.clone(), 1)]);
    assert!(
        matches!(result, Err(RhiError::Validation(ref e)) if e.kind == ValidationKind::InvalidHandle)
    );
    assert_eq!(a.submitted_serial(), before);
    assert_eq!(foreign.signalled_value(), 0);
    let list = b.encoder(QueueKind::Graphics).finish();
    assert!(a
        .queue(QueueKind::Graphics)
        .submit(vec![list], &[], &[])
        .is_err());
    assert_eq!(b.validation_error_count(), 0);
}

#[test]
fn a_lost_device_refuses_everything_and_never_panics() {
    let Some(device) = device() else { return };
    let fence = device.create_fence(0).unwrap();
    device
        .queue(QueueKind::Graphics)
        .submit(Vec::new(), &[], &[(fence.clone(), 1)])
        .unwrap();
    device.wait_idle().unwrap();
    let completed = device.completed_serial();
    device.take_validation_errors();
    device.simulate_loss("test");
    device.simulate_loss("again");
    assert!(device.is_lost());
    let errors = device.take_validation_errors();
    assert_eq!(errors.len(), 1, "one report for the loss: {errors:?}");
    assert!(matches!(device.wait_idle(), Err(RhiError::DeviceLost(ref r)) if r == "test"));
    assert!(matches!(
        device.create_fence(0),
        Err(RhiError::DeviceLost(_))
    ));
    assert!(matches!(
        device
            .queue(QueueKind::Graphics)
            .submit(Vec::new(), &[], &[]),
        Err(RhiError::DeviceLost(_))
    ));
    assert!(matches!(fence.wait(2, WAIT), Err(RhiError::DeviceLost(_))));
    assert_eq!(fence.completed_value(), 1);
    assert_eq!(device.submit_with("lost", |_| {}), 0);
    let list = device.encoder(QueueKind::Copy).finish();
    drop(list);
    device.poll();
    device.end_frame(7);
    assert_eq!(device.completed_serial(), completed);
}

const MIB: u64 = 1 << 20;

#[test]
fn dedicated_for_large_render_targets() {
    let Some(device) = device() else { return };
    // 2048 x 2048 RGBA16F is 32 MiB: the module spec's threshold for a render target.
    let big = device
        .create_texture(&TextureDesc::d2(
            "big.target",
            2048,
            2048,
            Format::Rgba16Float,
            TextureUsage::COLOR_TARGET | TextureUsage::SAMPLED,
        ))
        .unwrap();
    assert_eq!(device.texture_is_dedicated(big), Some(true));
    let small = device
        .create_texture(&TextureDesc::d2(
            "small.target",
            256,
            256,
            Format::Rgba8Unorm,
            TextureUsage::COLOR_TARGET | TextureUsage::SAMPLED,
        ))
        .unwrap();
    assert_eq!(device.texture_is_dedicated(small), Some(false));
    // A sampled texture as large stays in a block when the driver does not ask otherwise.
    let sampled = device
        .create_texture(&TextureDesc::d2(
            "big.sampled",
            2048,
            2048,
            Format::Rgba16Float,
            TextureUsage::SAMPLED | TextureUsage::COPY_DST,
        ))
        .unwrap();
    let stats = device.memory_stats();
    assert!(
        stats.dedicated >= 1 && stats.dedicated_bytes >= 32 * MIB,
        "{stats:?}"
    );
    device.destroy_texture(big);
    device.destroy_texture(sampled);
    device.wait_idle().unwrap();
    assert_eq!(
        device.memory_stats().dedicated,
        stats.dedicated - 1,
        "the large target's own memory is freed with it"
    );
    no_errors(&device);
}

#[test]
fn small_resources_share_blocks_and_one_empty_block_is_kept() {
    let Some(device) = device() else { return };
    let base = device.memory_stats();
    let buffers: Vec<_> = (0..200)
        .map(|i| {
            device
                .create_buffer(&BufferDesc::new(
                    "small",
                    1024 + i * 16,
                    BufferUsage::STORAGE,
                ))
                .unwrap()
        })
        .collect();
    let full = device.memory_stats();
    assert_eq!(
        full.blocks,
        base.blocks + 1,
        "200 small buffers fit one block: {full:?}"
    );
    assert_eq!(full.dedicated, base.dedicated);
    assert!(full.block_used_bytes >= 200 * 1024);
    for buffer in buffers {
        device.destroy_buffer(buffer);
    }
    device.wait_idle().unwrap();
    let empty = device.memory_stats();
    assert_eq!(
        empty.blocks, full.blocks,
        "the type's one empty block is kept"
    );
    assert_eq!(empty.block_used_bytes, base.block_used_bytes);
    no_errors(&device);
}

#[test]
fn placed_textures_share_their_heaps_memory() {
    let Some(device) = device() else { return };
    let heap = device.create_transient_heap(8 * MIB).unwrap();
    let base = device.memory_stats();
    let desc = TextureDesc::d2(
        "placed.target",
        512,
        512,
        Format::Rgba8Unorm,
        TextureUsage::COLOR_TARGET | TextureUsage::SAMPLED,
    );
    let placement = device.texture_placement(&desc).unwrap();
    assert!(placement.size >= 512 * 512 * 4);
    let a = device.place_texture(heap, 0, &desc).unwrap();
    let b = device.place_texture(heap, 0, &desc).unwrap();
    let c = device
        .place_buffer(
            heap,
            4 * MIB,
            &BufferDesc::new("placed.buffer", MIB, BufferUsage::STORAGE),
        )
        .unwrap();
    assert_eq!(device.memory_stats(), base, "placing allocates nothing");
    assert_eq!(device.texture_is_dedicated(a), None, "placed, not owned");
    device.destroy_texture(a);
    device.destroy_texture(b);
    device.destroy_buffer(c);
    device.destroy_transient_heap(heap);
    device.wait_idle().unwrap();
    assert_eq!(
        device.memory_stats().dedicated,
        base.dedicated - 1,
        "the heap's memory is freed"
    );
    no_errors(&device);
}

#[test]
fn placed_buffers_must_be_device_local() {
    let Some(device) = device() else { return };
    let heap = device.create_transient_heap(MIB).unwrap();
    let desc = BufferDesc::new("placed.upload", 256, BufferUsage::UNIFORM)
        .with_memory(euc_rhi::MemoryLocation::Upload);
    assert!(matches!(
        device.place_buffer(heap, 0, &desc),
        Err(RhiError::Validation(e)) if e.kind == ValidationKind::Unsupported
    ));
}

#[test]
fn every_format_makes_a_texture_or_says_it_cannot() {
    let Some(device) = device() else { return };
    for format in [
        Format::R8Unorm,
        Format::Rg8Unorm,
        Format::Rgba8Unorm,
        Format::Rgba8UnormSrgb,
        Format::Bgra8Unorm,
        Format::Bgra8UnormSrgb,
        Format::R16Uint,
        Format::R16Float,
        Format::Rg16Float,
        Format::Rgba16Float,
        Format::R32Uint,
        Format::Rg32Uint,
        Format::Rgba32Uint,
        Format::R32Float,
        Format::Rg32Float,
        Format::Rgba32Float,
        Format::Rgb10a2Unorm,
        Format::Rg11b10Ufloat,
        Format::Depth16Unorm,
        Format::Depth32Float,
        Format::Depth24PlusStencil8,
        Format::Bc1RgbaUnorm,
        Format::Bc7RgbaUnormSrgb,
    ] {
        let usage = if format.is_depth() {
            TextureUsage::DEPTH_STENCIL | TextureUsage::SAMPLED
        } else {
            TextureUsage::SAMPLED | TextureUsage::COPY_DST
        };
        match device.create_texture(&TextureDesc::d2("format", 16, 16, format, usage)) {
            Ok(texture) => device.destroy_texture(texture),
            Err(RhiError::Unsupported(_)) if format.is_compressed() => {}
            Err(err) => panic!("{format:?}: {err}"),
        }
    }
    let cube = TextureDesc {
        dimension: euc_rhi::TextureDimension::Cube,
        array_layers: 6,
        ..TextureDesc::d2("cube", 16, 16, Format::Rgba8Unorm, TextureUsage::SAMPLED)
    };
    device.create_texture(&cube).unwrap();
    let flat = TextureDesc {
        extent: [16, 8, 1],
        ..cube.clone()
    };
    assert!(
        device.create_texture(&flat).is_err(),
        "a cube's faces are square"
    );
    let volume = TextureDesc {
        dimension: euc_rhi::TextureDimension::D3,
        extent: [8, 8, 8],
        ..TextureDesc::d2("volume", 8, 8, Format::R16Float, TextureUsage::SAMPLED)
    };
    device.create_texture(&volume).unwrap();
    // Storage on a format the adapter cannot store to is refused, not made.
    let refused = device.create_texture(&TextureDesc::d2(
        "srgb.storage",
        16,
        16,
        Format::Rgba8UnormSrgb,
        TextureUsage::STORAGE,
    ));
    assert!(refused.is_err());
    no_errors(&device);
}

#[test]
fn the_budget_is_non_zero_and_moves_with_allocations() {
    let Some(device) = device() else { return };
    let before = device.memory_budget();
    let local = |budget: &[euc_rhi::RhiMemoryBudget]| {
        *budget
            .iter()
            .find(|b| b.class == HeapClass::DeviceLocal)
            .unwrap()
    };
    assert!(local(&before).budget > 0, "{before:?}");
    // Over half a 256 MiB block, so a dedicated allocation, given back when it is freed (an
    // emptied block would be kept for the next allocation).
    let big = device
        .create_buffer(&BufferDesc::new("budget", 160 * MIB, BufferUsage::STORAGE))
        .unwrap();
    let after = local(&device.memory_budget());
    assert!(
        after.used >= local(&before).used + 160 * MIB,
        "{:?} then {after:?}",
        local(&before)
    );
    device.destroy_buffer(big);
    device.wait_idle().unwrap();
    assert!(local(&device.memory_budget()).used < after.used);
    no_errors(&device);
}
