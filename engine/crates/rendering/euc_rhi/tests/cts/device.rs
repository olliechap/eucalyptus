//! Device creation and its description: labels, frames in flight, BC opt-out, staging desc,
//! queues and encoders by kind, validation toggles and the error log, and thread safety.

use crate::target::*;

use crate::util::*;

fn assert_send_sync<T: Send + Sync>() {}

needs! {
    memory, staging, readback, pipelines;
    #[test]
    fn public_gpu_types_are_send_and_sync() {
        assert_send_sync::<Device>();
        assert_send_sync::<Queue>();
        assert_send_sync::<Fence>();
        assert_send_sync::<CommandList>();
        assert_send_sync::<PipelineCache>();
        assert_send_sync::<StagingRing>();
        assert_send_sync::<Buffer>();
        assert_send_sync::<Texture>();
        assert_send_sync::<Readback>();
    }
}

#[test]
fn headless_with_keeps_the_label() {
    let Some(device) = device_with(&DeviceDesc {
        label: "cts.labelled".into(),
        ..DeviceDesc::for_test()
    }) else {
        return;
    };
    assert_eq!(device.label(), "cts.labelled");
}

#[test]
fn frames_in_flight_come_from_the_desc() {
    for frames in 1..=3u8 {
        let Some(device) = device_with(&DeviceDesc {
            max_frames_in_flight: frames,
            ..DeviceDesc::for_test()
        }) else {
            return;
        };
        assert_eq!(device.max_frames_in_flight(), frames);
    }
}

#[test]
fn frames_in_flight_change_on_a_live_device() {
    let Some(device) = device() else { return };
    for frames in [1u8, 3, 2] {
        device.set_max_frames_in_flight(frames);
        assert_eq!(device.max_frames_in_flight(), frames);
    }
}

#[test]
fn frames_in_flight_stay_within_one_to_three() {
    let Some(device) = device() else { return };
    device.set_max_frames_in_flight(0);
    assert!((1..=3).contains(&device.max_frames_in_flight()));
    device.set_max_frames_in_flight(9);
    assert!((1..=3).contains(&device.max_frames_in_flight()));
}

needs! {
    memory, staging, readback;
    #[test]
    fn end_frame_with_one_frame_in_flight_keeps_working() {
        let Some(device) = device_with(&DeviceDesc {
            max_frames_in_flight: 1,
            ..DeviceDesc::for_test()
        }) else {
            return;
        };
        let target = storage(&device, 64);
        for frame in 0..10u64 {
            device
                .write_buffer(target, 0, &u32_bytes(&[frame as u32]))
                .unwrap();
            submit(&device, |_| {});
            device.end_frame(frame);
        }
        assert_eq!(read_words(&device, target, 1), [9]);
        no_errors(&device);
    }
}

#[test]
fn compressed_textures_false_turns_bc_off() {
    let Some(device) = device_with(&DeviceDesc {
        compressed_textures: false,
        ..DeviceDesc::for_test()
    }) else {
        return;
    };
    assert!(!device.caps().texture_compression_bc);
}

#[test]
fn compressed_textures_true_follows_the_adapter() {
    let Some(device) = device() else { return };
    let Some(adapter) = probe().into_iter().find(|a| a.name == device.info().name) else {
        return;
    };
    assert_eq!(
        device.caps().texture_compression_bc,
        adapter.caps.texture_compression_bc
    );
}

#[test]
fn queues_report_their_kind() {
    let Some(device) = device() else { return };
    for kind in [
        QueueKind::Graphics,
        QueueKind::AsyncCompute,
        QueueKind::Copy,
    ] {
        assert_eq!(device.queue(kind).kind(), kind);
        assert_eq!(device.encoder(kind).finish().queue(), kind);
        assert_eq!(
            device
                .encoder_labeled(kind, "cts.labelled")
                .finish()
                .queue(),
            kind
        );
    }
}

#[test]
fn an_encoder_knows_its_device() {
    let Some(device) = device_with(&DeviceDesc {
        label: "cts.owner".into(),
        ..DeviceDesc::for_test()
    }) else {
        return;
    };
    let encoder = device.encoder(QueueKind::Graphics);
    assert_eq!(encoder.device().label(), "cts.owner");
}

#[test]
fn an_empty_list_has_zero_stats_and_submits() {
    let Some(device) = device() else { return };
    let list = device.encoder(QueueKind::Graphics).finish();
    assert_eq!(list.stats(), EncoderStats::default());
    device
        .queue(QueueKind::Graphics)
        .submit(vec![list], &[], &[])
        .unwrap();
    no_errors(&device);
}

#[test]
fn validation_toggles() {
    let Some(device) = device() else { return };
    device.set_validation(false);
    assert!(!device.validation_enabled());
    device.set_validation(true);
    assert!(device.validation_enabled());
}

needs! {
    memory, staging, readback;
    #[test]
    fn clones_share_one_device() {
        let Some(device) = device() else { return };
        let clone = device.clone();
        let before = clone.memory_report().buffers;
        let buffer = storage(&device, 16);
        assert_eq!(clone.memory_report().buffers, before + 1);
        clone.write_buffer(buffer, 0, &[5; 16]).unwrap();
        assert_eq!(device.read_buffer(buffer, 0, 16).unwrap(), vec![5; 16]);
    }
}

needs! {
    commands;
    #[test]
    fn validation_errors_drain_on_take() {
        let Some(device) = device() else { return };
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.draw(3, 1, 0, 0);
        drop(encoder.finish());
        assert_eq!(error_kinds(&device), [ValidationKind::EncoderState]);
        assert!(device.take_validation_errors().is_empty());
        assert_eq!(device.validation_error_count(), 1);
    }
}

needs! {
    commands;
    #[test]
    fn the_error_log_keeps_at_most_256_but_counts_all() {
        let Some(device) = device() else { return };
        let mut encoder = device.encoder(QueueKind::Graphics);
        for _ in 0..300 {
            encoder.dispatch(1, 1, 1);
        }
        drop(encoder.finish());
        let kept = device.take_validation_errors();
        assert!(!kept.is_empty() && kept.len() <= 256, "{}", kept.len());
        assert!(kept.iter().all(|e| e.kind == ValidationKind::EncoderState));
        assert_eq!(device.validation_error_count(), 300);
    }
}

needs! {
    commands;
    #[test]
    fn devices_keep_separate_error_logs() {
        let (Some(a), Some(b)) = (device(), device()) else {
            return;
        };
        let mut encoder = a.encoder(QueueKind::Graphics);
        encoder.end_render_pass();
        drop(encoder.finish());
        assert_eq!(b.validation_error_count(), 0);
        assert_eq!(a.validation_error_count(), 1);
    }
}

needs! {
    memory, staging, readback;
    #[test]
    fn resources_can_be_created_from_many_threads() {
        let Some(device) = device() else { return };
        let before = device.memory_report().buffers;
        let buffers: Vec<Buffer> = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..8u8)
                .map(|t| {
                    let device = &device;
                    scope.spawn(move || {
                        (0..8u8)
                            .map(|k| {
                                let buffer = storage(device, 64);
                                device.write_buffer(buffer, 0, &[t * 8 + k; 64]).unwrap();
                                buffer
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect();
            handles
                .into_iter()
                .flat_map(|h| h.join().unwrap())
                .collect()
        });
        assert_eq!(device.memory_report().buffers, before + 64);
        let mut unique = buffers.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), 64, "every handle is distinct");
        for (i, buffer) in buffers.iter().enumerate() {
            assert_eq!(
                device.read_buffer(*buffer, 0, 64).unwrap(),
                vec![i as u8; 64]
            );
        }
    }
}

needs! {
    staging;
    #[test]
    fn staging_backing_follows_the_desc() {
        for backing in [StagingBacking::Mapped, StagingBacking::WriteThrough] {
            let Some(device) = device_on(backing) else {
                return;
            };
            assert_eq!(device.staging().backing(), backing);
        }
    }
}

needs! {
    staging;
    #[test]
    fn staging_cap_follows_the_desc() {
        let Some(device) = device_with(&DeviceDesc {
            staging: StagingDesc {
                cap_bytes: 32 << 20,
                backing: StagingBacking::Auto,
            },
            ..DeviceDesc::for_test()
        }) else {
            return;
        };
        assert_eq!(device.staging().stats().cap_bytes, 32 << 20);
    }
}

#[test]
fn info_json_parses() {
    let Some(device) = device() else { return };
    let json: serde_json::Value = serde_json::from_str(&device.info_json()).unwrap();
    assert!(json.is_object());
}
