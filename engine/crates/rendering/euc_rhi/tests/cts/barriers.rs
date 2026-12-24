//! Barriers and validation: flag sets, tracked texture states per mip, split, buffer, global
//! and aliasing barriers, the `rhi.validate` switch, stable error codes, and misuse logged or
//! returned as an error, never a panic.

use crate::target::*;
use crate::util::*;

fn texture_barrier(
    texture: Texture,
    range: SubresourceRange,
    before: TextureState,
    after: TextureState,
) -> Barrier {
    Barrier::Texture {
        texture,
        range,
        before,
        after,
        queue_transfer: None,
        split: SplitPhase::Full,
    }
}

fn mipped(device: &Device, mips: u16) -> Texture {
    device
        .create_texture(
            &TextureDesc::d2(
                "cts.barrier",
                8,
                8,
                Format::Rgba8Unorm,
                TextureUsage::SAMPLED
                    | TextureUsage::COLOR_TARGET
                    | TextureUsage::COPY_SRC
                    | TextureUsage::COPY_DST,
            )
            .with_mips(mips),
        )
        .unwrap()
}

#[test]
fn access_scopes_combine_as_sets() {
    let all = [
        AccessScope::VERTEX,
        AccessScope::INDEX,
        AccessScope::INDIRECT,
        AccessScope::UNIFORM,
        AccessScope::SHADER_READ,
        AccessScope::SHADER_WRITE,
        AccessScope::COPY_SRC,
        AccessScope::COPY_DST,
        AccessScope::HOST_READ,
        AccessScope::HOST_WRITE,
    ];
    assert!(AccessScope::NONE.is_empty());
    assert_eq!(AccessScope::default(), AccessScope::NONE);
    for (i, a) in all.iter().enumerate() {
        assert!(!a.is_empty());
        assert_eq!(a.names().len(), 1);
        for b in &all[i + 1..] {
            assert_ne!(a, b);
            let both = a.union(*b);
            assert_eq!(both, *a | *b);
            assert!(both.contains(*a) && both.contains(*b));
            assert!(!a.contains(both));
            assert_eq!(both.names().len(), 2);
        }
    }
}

#[test]
fn access_scope_writes() {
    for write in [
        AccessScope::SHADER_WRITE,
        AccessScope::COPY_DST,
        AccessScope::HOST_WRITE,
    ] {
        assert!(write.writes(), "{:?}", write.names());
        assert!(write.union(AccessScope::SHADER_READ).writes());
    }
    for read in [
        AccessScope::VERTEX,
        AccessScope::INDEX,
        AccessScope::INDIRECT,
        AccessScope::UNIFORM,
        AccessScope::SHADER_READ,
        AccessScope::COPY_SRC,
        AccessScope::HOST_READ,
    ] {
        assert!(!read.writes(), "{:?}", read.names());
    }
    assert!(!AccessScope::NONE.writes());
}

#[test]
fn usage_flags_are_distinct_bits() {
    let buffer = [
        BufferUsage::VERTEX,
        BufferUsage::INDEX,
        BufferUsage::STORAGE,
        BufferUsage::UNIFORM,
        BufferUsage::INDIRECT,
        BufferUsage::COPY_SRC,
        BufferUsage::COPY_DST,
        BufferUsage::QUERY_RESOLVE,
    ];
    let mut bits = 0u32;
    for flag in buffer {
        assert_eq!(flag.bits().count_ones(), 1);
        assert_eq!(bits & flag.bits(), 0);
        bits |= flag.bits();
        assert_eq!(flag.names().len(), 1);
    }
    let texture = [
        TextureUsage::SAMPLED,
        TextureUsage::STORAGE,
        TextureUsage::COLOR_TARGET,
        TextureUsage::DEPTH_STENCIL,
        TextureUsage::COPY_SRC,
        TextureUsage::COPY_DST,
    ];
    let mut bits = 0u32;
    for flag in texture {
        assert_eq!(flag.bits().count_ones(), 1);
        assert_eq!(bits & flag.bits(), 0);
        bits |= flag.bits();
    }
}

#[test]
fn usage_flag_operations() {
    let rw = BufferUsage::STORAGE | BufferUsage::COPY_DST;
    assert!(rw.contains(BufferUsage::STORAGE));
    assert!(!rw.contains(BufferUsage::STORAGE | BufferUsage::VERTEX));
    assert!(rw.intersects(BufferUsage::COPY_DST | BufferUsage::VERTEX));
    assert!(!rw.intersects(BufferUsage::VERTEX));
    assert_eq!(rw & BufferUsage::COPY_DST, BufferUsage::COPY_DST);
    assert!(BufferUsage::empty().is_empty());
    assert_eq!(BufferUsage::default(), BufferUsage::empty());
    assert_eq!(BufferUsage::from_bits_truncate(rw.bits()), rw);
    assert_eq!(rw.names().len(), 2);
    let mut usage = TextureUsage::SAMPLED;
    usage |= TextureUsage::COPY_DST;
    assert_eq!(usage, TextureUsage::SAMPLED.union(TextureUsage::COPY_DST));
}

#[test]
fn shader_stage_sets() {
    assert_eq!(
        ShaderStages::VERTEX_FRAGMENT,
        ShaderStages::VERTEX | ShaderStages::FRAGMENT
    );
    assert_eq!(
        ShaderStages::ALL,
        ShaderStages::VERTEX | ShaderStages::FRAGMENT | ShaderStages::COMPUTE
    );
    assert!(!ShaderStages::VERTEX_FRAGMENT.contains(ShaderStages::COMPUTE));
}

#[test]
fn subresource_range_helpers() {
    let all = SubresourceRange::ALL;
    assert_eq!(
        (all.base_mip, all.mip_count, all.base_layer, all.layer_count),
        (0, None, 0, None)
    );
    let mip = SubresourceRange::mip(3);
    assert_eq!((mip.base_mip, mip.mip_count), (3, Some(1)));
    assert_eq!(SplitPhase::default(), SplitPhase::Full);
}

#[test]
fn a_valid_chain_tracks_each_state() {
    let Some(device) = device() else { return };
    let texture = mipped(&device, 1);
    let mut encoder = device.encoder(QueueKind::Graphics);
    assert_eq!(encoder.tracked_state(texture, 0), None);
    let chain = [
        TextureState::Undefined,
        TextureState::CopyDst,
        TextureState::ShaderRead,
        TextureState::ColorTarget,
        TextureState::CopySrc,
        TextureState::ShaderRead,
    ];
    for pair in chain.windows(2) {
        encoder.barriers(&[texture_barrier(
            texture,
            SubresourceRange::ALL,
            pair[0],
            pair[1],
        )]);
        assert_eq!(encoder.tracked_state(texture, 0), Some(pair[1]));
    }
    let list = encoder.finish();
    assert_eq!(list.stats().barriers, 5);
    assert_eq!(list.stats().validation_errors, 0);
    no_errors(&device);
}

#[test]
fn barriers_in_one_call_apply_in_order() {
    let Some(device) = device() else { return };
    let texture = mipped(&device, 1);
    let mut encoder = device.encoder(QueueKind::Graphics);
    encoder.barriers(&[
        texture_barrier(
            texture,
            SubresourceRange::ALL,
            TextureState::Undefined,
            TextureState::CopyDst,
        ),
        texture_barrier(
            texture,
            SubresourceRange::ALL,
            TextureState::CopyDst,
            TextureState::ShaderRead,
        ),
    ]);
    assert_eq!(
        encoder.tracked_state(texture, 0),
        Some(TextureState::ShaderRead)
    );
    drop(encoder.finish());
    no_errors(&device);
}

#[test]
fn mips_are_tracked_separately() {
    let Some(device) = device() else { return };
    let texture = mipped(&device, 3);
    let mut encoder = device.encoder(QueueKind::Graphics);
    encoder.barriers(&[texture_barrier(
        texture,
        SubresourceRange::ALL,
        TextureState::Undefined,
        TextureState::CopyDst,
    )]);
    encoder.barriers(&[texture_barrier(
        texture,
        SubresourceRange::mip(1),
        TextureState::CopyDst,
        TextureState::ShaderRead,
    )]);
    assert_eq!(
        encoder.tracked_state(texture, 0),
        Some(TextureState::CopyDst)
    );
    assert_eq!(
        encoder.tracked_state(texture, 1),
        Some(TextureState::ShaderRead)
    );
    assert_eq!(
        encoder.tracked_state(texture, 2),
        Some(TextureState::CopyDst)
    );
    // Mip 1 is no longer CopyDst, so a whole-range barrier from CopyDst mismatches.
    encoder.barriers(&[texture_barrier(
        texture,
        SubresourceRange::ALL,
        TextureState::CopyDst,
        TextureState::ShaderRead,
    )]);
    drop(encoder.finish());
    assert!(error_kinds(&device).contains(&ValidationKind::BarrierMismatch));
}

#[test]
fn mip_ranges_cover_their_count() {
    let Some(device) = device() else { return };
    let texture = mipped(&device, 4);
    let mut encoder = device.encoder(QueueKind::Graphics);
    let range = SubresourceRange {
        base_mip: 1,
        mip_count: Some(2),
        base_layer: 0,
        layer_count: None,
    };
    encoder.barriers(&[texture_barrier(
        texture,
        range,
        TextureState::Undefined,
        TextureState::ShaderRead,
    )]);
    let states: Vec<_> = (0..4).map(|m| encoder.tracked_state(texture, m)).collect();
    assert_eq!(states[1], Some(TextureState::ShaderRead));
    assert_eq!(states[2], Some(TextureState::ShaderRead));
    assert_ne!(states[0], Some(TextureState::ShaderRead));
    assert_ne!(states[3], Some(TextureState::ShaderRead));
    drop(encoder.finish());
    no_errors(&device);
}

#[test]
fn tracking_is_per_encoder() {
    let Some(device) = device() else { return };
    let texture = mipped(&device, 1);
    let mut first = device.encoder(QueueKind::Graphics);
    first.barriers(&[texture_barrier(
        texture,
        SubresourceRange::ALL,
        TextureState::Undefined,
        TextureState::CopySrc,
    )]);
    let second = device.encoder(QueueKind::Graphics);
    assert_eq!(second.tracked_state(texture, 0), None);
    drop(first.finish());
    drop(second.finish());
}

#[test]
fn a_mismatched_before_state_is_reported() {
    let Some(device) = device() else { return };
    let texture = mipped(&device, 1);
    let mut encoder = device.encoder(QueueKind::Graphics);
    encoder.barriers(&[
        texture_barrier(
            texture,
            SubresourceRange::ALL,
            TextureState::Undefined,
            TextureState::CopyDst,
        ),
        texture_barrier(
            texture,
            SubresourceRange::ALL,
            TextureState::ColorTarget,
            TextureState::ShaderRead,
        ),
    ]);
    let list = encoder.finish();
    assert_eq!(error_kinds(&device), [ValidationKind::BarrierMismatch]);
    assert_eq!(list.stats().validation_errors, 1);
}

#[test]
fn split_barriers_begin_and_end() {
    let Some(device) = device() else { return };
    let texture = mipped(&device, 1);
    let split = |phase| Barrier::Texture {
        texture,
        range: SubresourceRange::ALL,
        before: TextureState::Undefined,
        after: TextureState::ShaderRead,
        queue_transfer: None,
        split: phase,
    };
    let mut encoder = device.encoder(QueueKind::Graphics);
    encoder.barriers(&[split(SplitPhase::Begin)]);
    encoder.barriers(&[split(SplitPhase::End)]);
    assert_eq!(
        encoder.tracked_state(texture, 0),
        Some(TextureState::ShaderRead)
    );
    drop(encoder.finish());
    no_errors(&device);
}

#[test]
fn a_split_barrier_left_open_is_reported() {
    let Some(device) = device() else { return };
    let texture = mipped(&device, 1);
    let mut encoder = device.encoder(QueueKind::Graphics);
    encoder.barriers(&[Barrier::Texture {
        texture,
        range: SubresourceRange::ALL,
        before: TextureState::Undefined,
        after: TextureState::CopySrc,
        queue_transfer: None,
        split: SplitPhase::Begin,
    }]);
    drop(encoder.finish());
    assert_eq!(error_kinds(&device).len(), 1);
}

#[test]
fn a_barrier_to_a_state_the_usage_forbids_is_reported() {
    let Some(device) = device() else { return };
    let sampled = device
        .create_texture(&TextureDesc::d2(
            "cts.sampled",
            4,
            4,
            Format::Rgba8Unorm,
            TextureUsage::SAMPLED,
        ))
        .unwrap();
    let mut encoder = device.encoder(QueueKind::Graphics);
    encoder.barriers(&[texture_barrier(
        sampled,
        SubresourceRange::ALL,
        TextureState::Undefined,
        TextureState::StorageWrite,
    )]);
    drop(encoder.finish());
    assert_eq!(error_kinds(&device).len(), 1);
}

#[test]
fn buffer_global_and_aliasing_barriers_are_counted() {
    let Some(device) = device() else { return };
    let buffer = storage(&device, 64);
    let (a, b) = (mipped(&device, 1), mipped(&device, 1));
    let mut encoder = device.encoder(QueueKind::Graphics);
    encoder.barriers(&[
        Barrier::Buffer {
            buffer,
            before: AccessScope::COPY_DST,
            after: AccessScope::SHADER_READ | AccessScope::UNIFORM,
            queue_transfer: None,
        },
        Barrier::Global {
            before: AccessScope::SHADER_WRITE,
            after: AccessScope::INDIRECT,
        },
        Barrier::Aliasing {
            before: None,
            after: a.into(),
        },
        Barrier::Aliasing {
            before: Some(a.into()),
            after: b.into(),
        },
    ]);
    let list = encoder.finish();
    assert_eq!(list.stats().barriers, 4);
    no_errors(&device);
}

#[test]
fn barriers_on_destroyed_resources_are_invalid_handles() {
    let Some(device) = device() else { return };
    let buffer = storage(&device, 64);
    let texture = mipped(&device, 1);
    device.destroy_buffer(buffer);
    device.destroy_texture(texture);
    let mut encoder = device.encoder(QueueKind::Graphics);
    encoder.barriers(&[
        Barrier::Buffer {
            buffer,
            before: AccessScope::COPY_DST,
            after: AccessScope::SHADER_READ,
            queue_transfer: None,
        },
        texture_barrier(
            texture,
            SubresourceRange::ALL,
            TextureState::Undefined,
            TextureState::CopyDst,
        ),
    ]);
    drop(encoder.finish());
    assert_eq!(
        error_kinds(&device),
        [ValidationKind::InvalidHandle, ValidationKind::InvalidHandle]
    );
}

#[test]
fn turning_validation_off_skips_state_checks() {
    let Some(device) = device() else { return };
    device.set_validation(false);
    let texture = mipped(&device, 1);
    let mut encoder = device.encoder(QueueKind::Graphics);
    encoder.barriers(&[
        texture_barrier(
            texture,
            SubresourceRange::ALL,
            TextureState::Undefined,
            TextureState::CopyDst,
        ),
        texture_barrier(
            texture,
            SubresourceRange::ALL,
            TextureState::ColorTarget,
            TextureState::ShaderRead,
        ),
    ]);
    drop(encoder.finish());
    assert!(!error_kinds(&device).contains(&ValidationKind::BarrierMismatch));
}

#[test]
fn handle_checks_stay_on_without_validation() {
    let Some(device) = device() else { return };
    device.set_validation(false);
    let buffer = storage(&device, 16);
    device.destroy_buffer(buffer);
    assert!(matches!(
        device.write_buffer(buffer, 0, &[0; 4]),
        Err(RhiError::InvalidHandle(_))
    ));
    let mut encoder = device.encoder(QueueKind::Graphics);
    encoder.clear_buffer(buffer, 0, None);
    drop(encoder.finish());
    assert!(error_kinds(&device).contains(&ValidationKind::InvalidHandle));
}

#[test]
fn validation_codes_are_distinct_and_carried() {
    let kinds = [
        ValidationKind::InvalidHandle,
        ValidationKind::EncoderState,
        ValidationKind::BarrierMismatch,
        ValidationKind::PushConstants,
        ValidationKind::FenceOrder,
        ValidationKind::PipelineNotReady,
        ValidationKind::Backend,
        ValidationKind::Unsupported,
    ];
    let mut codes: Vec<u32> = kinds.iter().map(|k| k.code()).collect();
    codes.sort_unstable();
    codes.dedup();
    assert_eq!(codes.len(), kinds.len());
    for kind in kinds {
        let error = RhiValidationError::new(kind, "cts message");
        assert_eq!(
            (error.kind, error.code, error.message.as_str()),
            (kind, kind.code(), "cts message")
        );
        assert_eq!(kind.code(), kind.code(), "stable within a run");
    }
}

needs! {
    commands;
    #[test]
    fn logged_errors_carry_their_kinds_code() {
        let Some(device) = device() else { return };
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.draw(1, 1, 0, 0);
        encoder.end_marker();
        drop(encoder.finish());
        for error in device.take_validation_errors() {
            assert_eq!(error.code, error.kind.code());
            assert!(!error.message.is_empty());
        }
    }
}

#[test]
fn errors_display_their_message() {
    let error = RhiValidationError::new(ValidationKind::FenceOrder, "cts fence");
    assert!(error.to_string().contains("cts fence"));
    assert!(RhiError::Validation(error)
        .to_string()
        .contains("cts fence"));
    assert!(!RhiError::NoAdapter.to_string().is_empty());
}

needs! {
    commands, pipelines;
    #[test]
    fn random_command_streams_never_panic() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let points = points_pipeline(&device, &library);
        let fill = compute(
            &device,
            &library,
            "@compute @workgroup_size(1) fn main() {}",
            Vec::new(),
        );
        let target = target(&device, 8, 8, Format::Rgba8Unorm);
        let live = storage(&device, 64);
        let dead = storage(&device, 64);
        let dead_texture = mipped(&device, 1);
        device.destroy_buffer(dead);
        device.destroy_texture(dead_texture);
        let buffers = [live, dead];
        let textures = [target, dead_texture];
        let mut rng = Rng(0x5eed);
        for round in 0..20 {
            let mut encoder = device.encoder(QueueKind::Graphics);
            for _ in 0..40 {
                let buffer = buffers[rng.below(2) as usize];
                let texture = textures[rng.below(2) as usize];
                let n = rng.below(5) as u32;
                match rng.below(16) {
                    0 => encoder.begin_render_pass(&RenderPassDesc {
                        label: "cts.fuzz".into(),
                        color: vec![ColorAttachment::clear(texture, [0.0; 4])],
                        ..RenderPassDesc::default()
                    }),
                    1 => encoder.end_render_pass(),
                    2 => encoder.begin_compute_pass(&ComputePassDesc::new("cts.fuzz")),
                    3 => encoder.end_compute_pass(),
                    4 => encoder.set_pipeline(points),
                    5 => encoder.set_pipeline(fill),
                    6 => encoder.draw(n, 1, 0, 0),
                    7 => encoder.dispatch(n, 1, 1),
                    8 => encoder.copy_buffer(buffer, 0, live, 0, 16),
                    9 => encoder.clear_buffer(buffer, 0, None),
                    10 => encoder.begin_marker("cts.fuzz"),
                    11 => encoder.end_marker(),
                    12 => encoder.set_vertex_buffer(0, buffer, 0),
                    13 => encoder.barriers(&[texture_barrier(
                        texture,
                        SubresourceRange::mip(n),
                        TextureState::Undefined,
                        TextureState::CopyDst,
                    )]),
                    14 => encoder.push_constants(&vec![0; n as usize * 40]),
                    _ => encoder.update_buffer(buffer, u64::from(n) * 4, &[1; 8]),
                }
            }
            let list = encoder.finish();
            let _ = device
                .queue(QueueKind::Graphics)
                .submit(vec![list], &[], &[]);
            if round % 5 == 4 {
                device.wait_idle().unwrap();
            }
        }
        device.wait_idle().unwrap();
        device.take_validation_errors();
        // The device still works afterwards.
        device.write_buffer(live, 0, &[4; 64]).unwrap();
        assert_eq!(device.read_buffer(live, 0, 64).unwrap(), vec![4; 64]);
        assert!(!device.is_lost());
    }
}
