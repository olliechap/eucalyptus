//! The upload staging ring through its public API: constants, backings, slice alignment and
//! size, frames, texture slices, padded copies, stats, the cap and its events, trimming, the
//! memory report's staging rows, and the published gauges. Tests that read the GPU's bytes back
//! need the `readback` area too (RHI-10c runs the rest on Vulkan).

use crate::target::*;

use crate::util::*;

#[test]
fn staging_constants_match_the_spec() {
    assert_eq!(STAGING_CHUNK_BYTES, 4 << 20);
    assert_eq!(STAGING_DEFAULT_CAP_BYTES, 256 << 20);
    assert_eq!(STAGING_TRIM_FRAMES, 300);
    assert_eq!(STAGING_MIN_ALIGN, 8);
    assert_eq!(STAGING_TEXTURE_ALIGN, 512);
}

#[test]
fn the_default_desc_is_the_default_cap_on_auto() {
    let desc = StagingDesc::default();
    assert_eq!(desc.cap_bytes, STAGING_DEFAULT_CAP_BYTES);
    assert_eq!(desc.backing, StagingBacking::Auto);
    assert_eq!(DeviceDesc::default().staging, desc);
}

#[test]
fn auto_resolves_to_a_real_backing() {
    let Some(device) = device() else { return };
    let backing = device.staging().backing();
    assert_ne!(backing, StagingBacking::Auto);
    assert_eq!(device.staging().stats().backing, backing);
    if matches!(
        device.info().backend,
        BackendKind::Vulkan | BackendKind::Dx12 | BackendKind::Metal
    ) {
        assert_eq!(backing, StagingBacking::Mapped);
    } else {
        assert_eq!(backing, StagingBacking::WriteThrough);
    }
}

#[test]
fn slices_honour_their_alignment() {
    for backing in [StagingBacking::Mapped, StagingBacking::WriteThrough] {
        let Some(device) = device_on(backing) else {
            return;
        };
        let ring = device.staging();
        for align in [8u64, 16, 64, 256, 1024, 4096] {
            ring.write(&[1; 3], 8).unwrap();
            let slice = ring.write(&[2; 12], align).unwrap();
            assert_eq!(slice.offset() % align, 0, "{backing:?} {align}");
        }
        for align in [1u64, 2, 4] {
            ring.write(&[1; 5], 1).unwrap();
            let slice = ring.write(&[2; 4], align).unwrap();
            assert_eq!(slice.offset() % STAGING_MIN_ALIGN, 0, "raised to 8");
        }
    }
}

#[test]
fn alignments_outside_the_rule_are_refused() {
    let Some(device) = device() else { return };
    let ring = device.staging();
    for align in [3u64, 12, 8192] {
        assert!(ring.alloc(16, align, |b| b.fill(0)).is_err(), "{align}");
    }
}

#[test]
fn slices_report_their_size_and_frame() {
    let Some(device) = device() else { return };
    let ring = device.staging();
    let frame = ring.frame();
    let slice = ring.write(&[9; 37], 8).unwrap();
    assert_eq!(slice.size(), 37);
    assert_eq!(slice.frame(), frame);
    let mut len = 0;
    let filled = ring.alloc(100, 16, |bytes| {
        len = bytes.len();
        bytes.fill(1);
    });
    assert_eq!(filled.unwrap().size(), 100);
    assert_eq!(len, 100);
}

#[test]
fn the_ring_frame_advances_at_end_frame() {
    let Some(device) = device() else { return };
    let ring = device.staging();
    let start = ring.frame();
    device.end_frame(0);
    assert_eq!(ring.frame(), start + 1);
    device.end_frame(1);
    assert_eq!(ring.frame(), start + 2);
    assert_eq!(ring.write(&[0; 4], 8).unwrap().frame(), start + 2);
}

needs! {
    staging, readback;
    #[test]
    fn odd_sized_slices_copy_with_a_zeroed_tail() {
        for backing in [StagingBacking::Mapped, StagingBacking::WriteThrough] {
            let Some(device) = device_on(backing) else {
                return;
            };
            let target = init(&device, RW, &[0xff; 16]);
            let slice = device.staging().write(&[1, 2, 3, 4, 5, 6], 8).unwrap();
            submit(&device, |encoder| {
                encoder.copy_from_staging(&slice, target, 4)
            });
            let back = device.read_buffer(target, 0, 16).unwrap();
            assert_eq!(
                back,
                [255, 255, 255, 255, 1, 2, 3, 4, 5, 6, 0, 0, 255, 255, 255, 255],
                "{backing:?}"
            );
        }
    }
}

#[test]
fn texture_slices_describe_their_rows() {
    let Some(device) = device() else { return };
    let ring = device.staging();
    for (format, extent) in [
        (Format::Rgba8Unorm, [5u32, 3, 1]),
        (Format::R8Unorm, [300, 2, 1]),
        (Format::Rgba32Float, [17, 4, 1]),
    ] {
        let bytes = format.image_bytes(extent[0], extent[1]) as usize;
        let slice = ring
            .write_texture(format, extent, &vec![7; bytes], None)
            .unwrap();
        assert_eq!(slice.format(), format);
        assert_eq!(slice.extent(), extent);
        assert_eq!(slice.rows_per_image(), extent[1]);
        assert_eq!(slice.bytes_per_row() % 256, 0);
        assert!(u64::from(slice.bytes_per_row()) >= format.image_bytes(extent[0], 1));
        assert_eq!(slice.slice().offset() % STAGING_TEXTURE_ALIGN, 0);
    }
}

#[test]
fn texture_slices_of_the_wrong_length_are_refused() {
    let Some(device) = device() else { return };
    let ring = device.staging();
    assert!(ring
        .write_texture(Format::Rgba8Unorm, [4, 4, 1], &[0; 60], None)
        .is_err());
    assert!(ring
        .write_texture(Format::Rgba8Unorm, [4, 4, 1], &[0; 64], Some(8))
        .is_err());
    assert!(ring
        .write_texture(Format::Rgba8Unorm, [4, 4, 1], &[0; 96], Some(24))
        .is_ok());
}

needs! {
    staging, readback;
    #[test]
    fn texture_slices_with_padded_rows_land_tightly() {
        let Some(device) = device() else { return };
        let texture = device
            .create_texture(&TextureDesc::d2(
                "cts.staged",
                3,
                2,
                Format::R8Unorm,
                TextureUsage::SAMPLED | TextureUsage::COPY_DST | TextureUsage::COPY_SRC,
            ))
            .unwrap();
        let data = [1, 2, 3, 0xee, 4, 5, 6, 0xee];
        let slice = device
            .staging()
            .write_texture(Format::R8Unorm, [3, 2, 1], &data, Some(4))
            .unwrap();
        submit(&device, |encoder| {
            encoder.copy_staging_to_texture(&slice, texture, &TextureRegion::full(3, 2))
        });
        assert_eq!(
            device.read_texture(texture, 0, 0).unwrap().bytes,
            [1, 2, 3, 4, 5, 6]
        );
    }
}

needs! {
    staging, readback;
    #[test]
    fn mismatched_texture_extents_are_reported() {
        let Some(device) = device() else { return };
        let texture = device
            .create_texture(&TextureDesc::d2(
                "cts.staged",
                8,
                8,
                Format::Rgba8Unorm,
                TextureUsage::SAMPLED | TextureUsage::COPY_DST | TextureUsage::COPY_SRC,
            ))
            .unwrap();
        let slice = device
            .staging()
            .write_texture(Format::Rgba8Unorm, [4, 4, 1], &[3; 64], None)
            .unwrap();
        let errors = errors_during(&device, || {
            submit(&device, |encoder| {
                encoder.copy_staging_to_texture(&slice, texture, &TextureRegion::full(8, 8))
            });
        });
        assert!(errors >= 1);
        assert_eq!(
            device.read_texture(texture, 0, 0).unwrap().bytes,
            vec![0; 256]
        );
    }
}

#[test]
fn totals_count_every_slice() {
    let Some(device) = device() else { return };
    let ring = device.staging();
    let before = ring.stats();
    for len in [10usize, 20, 30, 40] {
        ring.write(&vec![1; len], 8).unwrap();
    }
    let target = storage(&device, 64);
    device.write_buffer(target, 0, &[2; 64]).unwrap();
    let after = ring.stats();
    assert_eq!(after.total_slices, before.total_slices + 5);
    assert!(after.total_bytes >= before.total_bytes + 164);
}

#[test]
fn frame_stats_describe_the_frame_that_ended() {
    let Some(device) = device() else { return };
    device.wait_idle().unwrap();
    let ring = device.staging();
    for len in [100usize, 200, 300] {
        ring.write(&vec![1; len], 8).unwrap();
    }
    device.end_frame(0);
    let stats = ring.stats();
    assert_eq!(stats.frame_slices, 3);
    assert!(stats.frame_bytes >= 600, "{stats:?}");
    device.end_frame(1);
    assert_eq!(ring.stats().frame_slices, 0, "an empty frame");
}

#[test]
fn the_first_chunk_is_a_growth_event() {
    let Some(device) = device() else { return };
    device.staging().write(&[1; 64], 8).unwrap();
    let events = device.staging().take_events();
    assert!(
        events
            .iter()
            .any(|e| matches!(e, StagingEvent::Grew { chunk_bytes, .. } if *chunk_bytes == STAGING_CHUNK_BYTES)),
        "{events:?}"
    );
    assert!(device.staging().take_events().is_empty(), "events drain");
    assert!(device.staging().stats().grows >= 1);
}

needs! {
    staging, readback;
    #[test]
    fn uploads_past_the_cap_succeed_and_are_reported() {
        let Some(device) = device_with(&DeviceDesc {
            staging: StagingDesc {
                cap_bytes: STAGING_CHUNK_BYTES,
                backing: StagingBacking::Auto,
            },
            ..DeviceDesc::for_test()
        }) else {
            return;
        };
        let size = 3 << 20;
        let (a, b) = (storage(&device, size), storage(&device, size));
        let data_a = Rng(1).bytes(size as usize);
        let data_b = Rng(2).bytes(size as usize);
        device.write_buffer(a, 0, &data_a).unwrap();
        device.write_buffer(b, 0, &data_b).unwrap();
        let stats = device.staging().stats();
        assert!(stats.over_cap >= 1, "{stats:?}");
        let events = device.staging().take_events();
        assert!(
            events
                .iter()
                .any(|e| matches!(e, StagingEvent::OverCap { cap_bytes, .. } if *cap_bytes == STAGING_CHUNK_BYTES)),
            "{events:?}"
        );
        assert!(device.read_buffer(a, 0, size).unwrap() == data_a);
        assert!(device.read_buffer(b, 0, size).unwrap() == data_b);
    }
}

#[test]
fn over_cap_chunks_go_once_the_gpu_is_done() {
    let Some(device) = device_with(&DeviceDesc {
        staging: StagingDesc {
            cap_bytes: STAGING_CHUNK_BYTES,
            backing: StagingBacking::Auto,
        },
        ..DeviceDesc::for_test()
    }) else {
        return;
    };
    let target = storage(&device, 3 << 20);
    for _ in 0..3 {
        device.write_buffer(target, 0, &vec![5; 3 << 20]).unwrap();
    }
    device.wait_idle().unwrap();
    device.collect_garbage();
    let stats = device.staging().stats();
    assert!(
        stats.pooled_bytes + stats.dedicated_bytes <= STAGING_CHUNK_BYTES,
        "{stats:?}"
    );
}

needs! {
    staging, readback;
    #[test]
    fn trim_frees_every_free_chunk_and_the_ring_still_works() {
        let Some(device) = device() else { return };
        let target = storage(&device, 1 << 20);
        device.write_buffer(target, 0, &[3; 1 << 20]).unwrap();
        device.wait_idle().unwrap();
        device.collect_garbage();
        let pooled = device.staging().stats().pooled_chunks;
        assert!(pooled >= 1);
        assert_eq!(device.staging().trim(), pooled);
        let stats = device.staging().stats();
        assert_eq!((stats.pooled_chunks, stats.pooled_bytes), (0, 0));
        assert!(stats.trims >= 1);
        device.write_buffer(target, 0, &[4; 1 << 20]).unwrap();
        assert_eq!(device.read_buffer(target, 0, 16).unwrap(), vec![4; 16]);
    }
}

#[test]
fn the_memory_report_counts_staging_alive() {
    let Some(device) = device() else { return };
    let target = storage(&device, 6 << 20);
    device.write_buffer(target, 0, &[1; 64]).unwrap();
    device
        .write_buffer(target, 1 << 20, &vec![2; 5 << 20])
        .unwrap();
    let stats = device.staging().stats();
    let report = device.memory_report();
    assert_eq!(
        report.staging_bytes,
        stats.pooled_bytes + stats.dedicated_bytes
    );
    assert!(report.staging_bytes >= 5 << 20);
    assert!(stats.peak_bytes >= stats.pooled_bytes + stats.dedicated_bytes);
}

#[test]
fn nothing_is_in_flight_after_the_gpu_is_idle() {
    let Some(device) = device() else { return };
    let target = storage(&device, 1 << 16);
    for k in 0..8u64 {
        device
            .write_buffer(target, k * 1024, &[k as u8; 1024])
            .unwrap();
        submit(&device, |_| {});
    }
    device.wait_idle().unwrap();
    device.collect_garbage();
    assert_eq!(device.staging().stats().in_flight_bytes, 0);
    assert_eq!(device.memory_report().staging_in_flight_bytes, 0);
}

#[test]
fn staging_gauges_are_named_under_one_prefix() {
    let mut names: Vec<&str> = STAGING_METRICS.iter().map(|m| m.name).collect();
    assert!(!names.is_empty());
    assert!(
        names.iter().all(|n| n.starts_with("euc.rhi.staging.")),
        "{names:?}"
    );
    names.sort_unstable();
    let len = names.len();
    names.dedup();
    assert_eq!(names.len(), len, "unique names");
}

#[test]
fn publishing_stats_sets_the_gauges() {
    let metrics = euc_diagnostics::Metrics::new();
    let stats = StagingStats {
        backing: StagingBacking::Mapped,
        cap_bytes: 256 << 20,
        pooled_chunks: 3,
        pooled_bytes: 12 << 20,
        dedicated_bytes: 5 << 20,
        cpu_bytes: 0,
        in_flight_bytes: 4 << 20,
        peak_bytes: 20 << 20,
        frame_bytes: 1 << 20,
        frame_slices: 17,
        total_bytes: 99 << 20,
        total_slices: 1234,
        grows: 4,
        over_cap: 1,
        trims: 2,
        lost: 0,
        events_dropped: 0,
        direct_writes: 0,
    };
    publish_staging(&metrics, &stats);
    let first: Vec<i64> = STAGING_METRICS
        .iter()
        .map(|m| metrics.gauge(m.name))
        .collect();
    assert!(first.iter().any(|v| *v != 0), "{first:?}");
    publish_staging(&metrics, &StagingStats::default());
    publish_staging(&metrics, &stats);
    let again: Vec<i64> = STAGING_METRICS
        .iter()
        .map(|m| metrics.gauge(m.name))
        .collect();
    assert_eq!(first, again, "the gauges follow the stats");
}

needs! {
    staging, readback;
    #[test]
    fn a_panicking_fill_uploads_no_stale_bytes() {
        for backing in [StagingBacking::Mapped, StagingBacking::WriteThrough] {
            let Some(device) = device_on(backing) else {
                return;
            };
            // A known pattern goes through the ring, then the ring's chunk is retired for reuse.
            let first = buffer(&device, 256, RW);
            device
                .write_buffer_with(first, 0, 256, |bytes| bytes.fill(0xab))
                .unwrap();
            submit(&device, |_| {});
            for frame in 1..=4 {
                device.end_frame(frame);
                device.wait_idle().unwrap();
            }
            // A second fill to a fresh buffer panics: no copy of the chunk's old bytes is made.
            let second = buffer(&device, 256, RW);
            let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                device.write_buffer_with(second, 0, 256, |_| panic!("the fill fails"))
            }));
            assert!(panicked.is_err(), "{backing:?}");
            let slice = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                device.staging().alloc(64, 8, |_| panic!("the fill fails"))
            }));
            assert!(slice.is_err(), "{backing:?}");
            submit(&device, |_| {});
            let back = device.read_buffer(second, 0, 256).unwrap();
            assert!(!back.contains(&0xab), "{backing:?}: {back:?}");
            // The ring still works.
            device.write_buffer(second, 0, &[1, 2, 3, 4]).unwrap();
            assert_eq!(&device.read_buffer(second, 0, 4).unwrap(), &[1, 2, 3, 4]);
        }
    }
}

#[test]
fn absurd_sizes_are_errors_not_panics() {
    let Some(device) = device() else { return };
    let target = buffer(&device, 64, RW);
    let invalid = |r: Result<(), RhiError>, what: &str| {
        assert!(matches!(r, Err(RhiError::Validation(_))), "{what}: {r:?}");
    };
    invalid(
        device.write_buffer(target, u64::MAX - 3, &[1, 2, 3, 4]),
        "write_buffer offset",
    );
    invalid(
        device.write_buffer_with(target, u64::MAX - 3, 4, |b| b.fill(1)),
        "write_buffer_with offset",
    );
    invalid(
        device.write_buffer_with(target, 4, u64::MAX, |b| b.fill(1)),
        "write_buffer_with size",
    );
    invalid(
        device.write_buffer_with(target, 0, u64::MAX - 2, |b| b.fill(1)),
        "write_buffer_with size rounding",
    );
    invalid(
        device
            .staging()
            .alloc(u64::MAX, 8, |b| b.fill(1))
            .map(|_| ()),
        "alloc size",
    );
    invalid(
        device
            .staging()
            .alloc(u64::MAX - 2, 8, |b| b.fill(1))
            .map(|_| ()),
        "alloc size rounding",
    );
    invalid(
        device
            .staging()
            .write_texture(
                Format::Rgba8Unorm,
                [u32::MAX, u32::MAX, u32::MAX],
                &[0; 16],
                None,
            )
            .map(|_| ()),
        "write_texture extent",
    );
    invalid(
        device
            .staging()
            .write_texture(Format::Rgba8Unorm, [1, 1, 1], &[0; 16], Some(u32::MAX))
            .map(|_| ()),
        "write_texture pitch",
    );
    // A staging copy at an offset near the top is skipped and logged, not wrapped.
    let slice = device.staging().write(&[1, 2, 3, 4], 8).unwrap();
    let errors = errors_during(&device, || {
        submit(&device, |encoder| {
            encoder.copy_from_staging(&slice, target, u64::MAX - 3)
        });
    });
    assert_eq!(errors, 1);
    let _ = device.take_validation_errors();
}
