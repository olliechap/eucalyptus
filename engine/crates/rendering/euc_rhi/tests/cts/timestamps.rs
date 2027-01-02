//! Timestamps and timed passes: pools and slots, pass and encoder timestamps where the caps
//! allow them, per-frame timed passes resolved on the CPU clock, and the canned timed pass.

use std::time::Duration;

use crate::target::*;

use crate::util::*;

fn timestamp_device() -> Option<Device> {
    let device = device()?;
    if device.caps().timestamps {
        Some(device)
    } else {
        assert!(matches!(
            device.create_timestamp_pool(2),
            Err(RhiError::Unsupported(_))
        ));
        assert!(device.timed_pass("cts", 0).is_none());
        None
    }
}

#[test]
fn timing_constants_match_the_spec() {
    assert_eq!(MAX_TIMED_PASSES, 64);
    assert_eq!(CALIBRATION_INTERVAL_NS, 1_000_000_000);
    assert_eq!(FRAME_PIXELS_1080P, 1920.0 * 1080.0);
}

#[test]
fn pool_slots_name_their_pool_and_index() {
    let Some(device) = timestamp_device() else {
        return;
    };
    let pool = device.create_timestamp_pool(8).unwrap();
    for index in 0..8 {
        assert_eq!(pool.at(index), GpuTimestamp { pool, index });
    }
    let other = device.create_timestamp_pool(8).unwrap();
    assert_ne!(pool, other);
}

#[test]
fn compute_pass_timestamps_are_ordered() {
    let Some(device) = timestamp_device() else {
        return;
    };
    let library = ShaderLibrary::new();
    let pipeline = compute(
        &device,
        &library,
        "@compute @workgroup_size(64) fn main() {}",
        Vec::new(),
    );
    let pool = device.create_timestamp_pool(2).unwrap();
    submit(&device, |encoder| {
        encoder.begin_compute_pass(&ComputePassDesc {
            label: "cts.timed".into(),
            timestamps: Some(PassTimestamps {
                begin: Some(pool.at(0)),
                end: Some(pool.at(1)),
            }),
        });
        encoder.set_pipeline(pipeline);
        encoder.dispatch(64, 1, 1);
        encoder.end_compute_pass();
        encoder.resolve_timestamps(pool, 0, 2);
    });
    let times = device.read_timestamps(pool, 0, 2).unwrap();
    assert_eq!(times.len(), 2);
    assert!(times[0] <= times[1], "{times:?}");
    no_errors(&device);
}

#[test]
fn a_pass_may_time_only_its_end() {
    let Some(device) = timestamp_device() else {
        return;
    };
    let texture = target(&device, 4, 4, Format::Rgba8Unorm);
    let pool = device.create_timestamp_pool(2).unwrap();
    submit(&device, |encoder| {
        encoder.begin_render_pass(&RenderPassDesc {
            label: "cts.end_only".into(),
            color: vec![ColorAttachment::clear(texture, [0.0; 4])],
            depth: None,
            timestamps: Some(PassTimestamps {
                begin: None,
                end: Some(pool.at(1)),
            }),
        });
        encoder.end_render_pass();
        encoder.resolve_timestamps(pool, 0, 2);
    });
    // Resolving from a non-zero `first` fails on wgpu's alignment rule (findings.md F5).
    let times = device.read_timestamps(pool, 0, 2).unwrap();
    assert_eq!(times.len(), 2);
    assert!(times[1].is_finite());
    no_errors(&device);
}

#[test]
fn encoder_timestamps_bracket_passes() {
    let Some(device) = timestamp_device() else {
        return;
    };
    if !device.caps().timestamps_in_encoders {
        return;
    }
    let texture = target(&device, 16, 16, Format::Rgba8Unorm);
    let pool = device.create_timestamp_pool(3).unwrap();
    submit(&device, |encoder| {
        encoder.write_timestamp(pool.at(0));
        clear_in(encoder, texture);
        encoder.write_timestamp(pool.at(1));
        clear_in(encoder, texture);
        encoder.write_timestamp(pool.at(2));
        encoder.resolve_timestamps(pool, 0, 3);
    });
    let times = device.read_timestamps(pool, 0, 3).unwrap();
    assert!(times[0] <= times[1] && times[1] <= times[2], "{times:?}");
    no_errors(&device);
}

/// RHI-26: the slots are resolved and read in the encoder that wrote them, in one submit.
#[test]
fn in_stream_timestamps_land() {
    let Some(device) = timestamp_device() else {
        return;
    };
    if !device.caps().timestamps_in_encoders {
        return;
    }
    let texture = target(&device, 16, 16, Format::Rgba8Unorm);
    let pool = device.create_timestamp_pool(2).unwrap();
    let before = device.submitted_serial();
    let mut encoder = device.encoder(QueueKind::Graphics);
    encoder.write_timestamp(pool.at(0));
    clear_in(&mut encoder, texture);
    encoder.write_timestamp(pool.at(1));
    encoder.resolve_timestamps(pool, 0, 2);
    let mut read = encoder.read_timestamps(pool, 0, 2).unwrap();
    let serial = device
        .queue(QueueKind::Graphics)
        .submit(vec![encoder.finish()], &[], &[])
        .unwrap();
    assert_eq!(serial, before + 1);
    assert_eq!(read.serial(), serial);
    let times = until_landed(&device, "the in-stream timestamps", || read.try_take()).unwrap();
    assert_eq!(times.len(), 2);
    assert!(times[0] <= times[1], "{times:?}");
    no_errors(&device);
}

fn clear_in(encoder: &mut CommandEncoder, texture: Texture) {
    encoder.begin_render_pass(&RenderPassDesc {
        label: "cts.clear".into(),
        color: vec![ColorAttachment::clear(texture, [0.0, 1.0, 0.0, 1.0])],
        ..RenderPassDesc::default()
    });
    encoder.end_render_pass();
}

#[test]
fn reading_past_the_pool_is_an_error() {
    let Some(device) = timestamp_device() else {
        return;
    };
    let pool = device.create_timestamp_pool(4).unwrap();
    assert!(device.read_timestamps(pool, 2, 3).is_err());
    assert!(device.read_timestamps(pool, 4, 1).is_err());
}

#[test]
fn a_destroyed_pool_cannot_be_read() {
    let Some(device) = timestamp_device() else {
        return;
    };
    let pool = device.create_timestamp_pool(2).unwrap();
    device.destroy_timestamp_pool(pool);
    assert!(device.read_timestamps(pool, 0, 2).is_err());
}

#[test]
fn timed_passes_hand_out_both_slots() {
    let Some(device) = timestamp_device() else {
        return;
    };
    let timestamps = device.timed_pass("cts.pass", 1).unwrap();
    assert!(timestamps.begin.is_some() && timestamps.end.is_some());
    assert_ne!(timestamps.begin, timestamps.end);
    let next = device.timed_pass("cts.pass", 1).unwrap();
    assert_ne!(next.begin, timestamps.begin);
}

#[test]
fn nothing_resolves_before_end_frame() {
    let Some(device) = timestamp_device() else {
        return;
    };
    let texture = target(&device, 4, 4, Format::Rgba8Unorm);
    let timestamps = device.timed_pass("cts.unended", 3);
    submit(&device, |encoder| {
        encoder.begin_render_pass(&RenderPassDesc {
            label: "cts.unended".into(),
            color: vec![ColorAttachment::clear(texture, [0.0; 4])],
            depth: None,
            timestamps,
        });
        encoder.end_render_pass();
    });
    device.wait_idle().unwrap();
    device.poll();
    assert!(device.take_resolved_passes().is_empty());
}

#[test]
fn timed_compute_passes_resolve_in_recording_order() {
    let Some(device) = timestamp_device() else {
        return;
    };
    let names = ["cts.a", "cts.b", "cts.c"];
    submit(&device, |encoder| {
        for name in names {
            encoder.begin_compute_pass(&ComputePassDesc {
                label: name.into(),
                timestamps: device.timed_pass(name, 9),
            });
            encoder.end_compute_pass();
        }
    });
    device.end_frame(9);
    device.wait_idle().unwrap();
    let after = device.cpu_clock_ns();
    let mut passes = Vec::new();
    until_landed(&device, "the resolved passes", || {
        passes.extend(device.take_resolved_passes());
        (passes.len() >= 3).then_some(())
    });
    let got: Vec<_> = passes.iter().map(|p| (p.name, p.frame)).collect();
    assert_eq!(got, [("cts.a", 9), ("cts.b", 9), ("cts.c", 9)]);
    for pass in &passes {
        assert!(pass.begin_ns <= pass.end_ns, "{pass:?}");
        // On the CPU clock, whose offset was measured at the frame's end: it is off by no more than
        // the submit took to reach the GPU.
        assert!(
            pass.end_ns <= after && after - pass.end_ns < 5_000_000_000,
            "{pass:?} at {after}"
        );
    }
    assert!(
        device.take_resolved_passes().is_empty(),
        "each pass comes once"
    );
}

#[test]
fn the_cpu_clock_never_goes_back() {
    let Some(device) = device() else { return };
    let mut last = device.cpu_clock_ns();
    for _ in 0..100 {
        let now = device.cpu_clock_ns();
        assert!(now >= last);
        last = now;
    }
}

#[test]
fn no_spans_without_timed_passes() {
    let Some(device) = device() else { return };
    let profiler = euc_diagnostics::TracyProfiler::new();
    assert_eq!(device.record_gpu_spans(&profiler), 0);
}

fn timed(width: u32, height: u32, passes: u32, budget: Duration) -> TimedPassDesc {
    TimedPassDesc {
        width,
        height,
        warmup_passes: 1,
        passes,
        budget,
    }
}

#[test]
fn the_canned_pass_runs_at_least_once_on_no_budget() {
    let Some(device) = device() else { return };
    let pass = run_timed_pass(&device, &timed(32, 18, 4, Duration::ZERO)).unwrap();
    assert!((1..=4).contains(&pass.passes), "{pass:?}");
    assert_eq!((pass.width, pass.height), (32, 18));
    assert!(
        pass.median_ms >= pass.fastest_ms && pass.fastest_ms >= 0.0,
        "{pass:?}"
    );
}

#[test]
fn the_canned_pass_never_runs_more_than_asked() {
    let Some(device) = device() else { return };
    let pass = run_timed_pass(&device, &timed(16, 16, 2, Duration::from_secs(30))).unwrap();
    assert!((1..=2).contains(&pass.passes), "{pass:?}");
    if device.caps().timestamps {
        assert_eq!(pass.clock, PassClock::GpuTimestamps);
    }
}

#[test]
fn the_canned_pass_runs_headless_when_an_adapter_exists() {
    let Some(_device) = device() else { return };
    let pass = run_timed_pass_headless(&timed(16, 9, 1, Duration::ZERO)).unwrap();
    assert!(pass.is_some());
}

#[test]
fn frame_ms_scales_the_median_to_1080p() {
    let pass = TimedPass {
        adapter: "cts".into(),
        width: 960,
        height: 540,
        passes: 3,
        median_ms: 1.5,
        fastest_ms: 1.0,
        clock: PassClock::WallClock,
        elapsed: Duration::from_millis(10),
    };
    assert!((pass.frame_ms() - 6.0).abs() < 1e-9);
    assert_eq!(pass.frame_us(), 6000);
    let full = TimedPass {
        width: 1920,
        height: 1080,
        median_ms: 2.3454,
        ..pass
    };
    assert!((full.frame_ms() - 2.3454).abs() < 1e-9);
    assert_eq!(full.frame_us(), 2345);
}

#[test]
fn resolves_from_any_first_slot_land_in_place() {
    let Some(device) = timestamp_device() else {
        return;
    };
    if !device.caps().timestamps_in_encoders {
        return;
    }
    let texture = target(&device, 16, 16, Format::Rgba8Unorm);
    let marker = init(&device, RW, &[7; 64]);
    let pool = device.create_timestamp_pool(8).unwrap();
    submit(&device, |encoder| {
        encoder.write_timestamp(pool.at(3));
        clear_in(encoder, texture);
        encoder.write_timestamp(pool.at(4));
        encoder.write_timestamp(pool.at(5));
        encoder.resolve_timestamps(pool, 3, 2);
        encoder.resolve_timestamps(pool, 5, 1);
    });
    let times = device.read_timestamps(pool, 3, 3).unwrap();
    assert!(times[0] > 0.0, "{times:?}");
    assert!(times[0] <= times[1] && times[1] <= times[2], "{times:?}");
    // The rest of the submit ran: the upload before it landed.
    assert_eq!(device.read_buffer(marker, 0, 64).unwrap(), [7; 64]);
    no_errors(&device);
}

#[test]
fn async_timestamp_reads_match_the_blocking_read() {
    let Some(device) = timestamp_device() else {
        return;
    };
    let pool = device.create_timestamp_pool(4).unwrap();
    let timed = |encoder: &mut CommandEncoder| {
        for pass in 0..2 {
            encoder.begin_compute_pass(&ComputePassDesc {
                label: format!("cts.async.{pass}").into(),
                timestamps: Some(PassTimestamps {
                    begin: Some(pool.at(pass * 2)),
                    end: Some(pool.at(pass * 2 + 1)),
                }),
            });
            encoder.end_compute_pass();
        }
        encoder.resolve_timestamps(pool, 0, 4);
    };
    submit(&device, timed);
    let sync = device.read_timestamps(pool, 1, 3).unwrap();
    let mut read = device.read_timestamps_async(pool, 1, 3).unwrap();
    let async_ns = until_landed(&device, "the timestamp read", || read.try_take()).unwrap();
    assert_eq!(async_ns, sync);
    assert!(read.try_take().is_none(), "a read is taken once");

    // A read dropped unread leaves the pool free to be written, resolved and read again.
    drop(device.read_timestamps_async(pool, 0, 4).unwrap());
    submit(&device, timed);
    let again = device
        .read_timestamps_async(pool, 0, 4)
        .unwrap()
        .wait(&device)
        .unwrap();
    assert_eq!(again.len(), 4);
    assert!(again[0] <= again[1] && again[2] <= again[3], "{again:?}");

    // The same range checks as the blocking read, and a freed pool is an invalid handle.
    for (first, count) in [(0, 0), (3, 2), (u32::MAX, 2)] {
        assert!(
            matches!(
                device.read_timestamps_async(pool, first, count),
                Err(RhiError::Validation(_))
            ),
            "{first}+{count}"
        );
    }
    device.destroy_timestamp_pool(pool);
    assert!(matches!(
        device.read_timestamps_async(pool, 0, 1),
        Err(RhiError::InvalidHandle(_))
    ));
    no_errors(&device);
}

#[test]
fn pass_timer_makes_no_buffers() {
    let Some(device) = timestamp_device() else {
        return;
    };
    let mut after_first = None;
    for frame in 0..300u64 {
        let before = device.submitted_serial();
        submit(&device, |encoder| {
            for name in ["cts.first", "cts.second"] {
                encoder.begin_compute_pass(&ComputePassDesc {
                    label: name.into(),
                    timestamps: device.timed_pass(name, frame),
                });
                encoder.end_compute_pass();
            }
        });
        device.end_frame(frame);
        // The test's own submit plus one for the frame's resolve and its readback copy.
        assert_eq!(device.submitted_serial(), before + 2, "frame {frame}");
        // Retire the frame's chunk before the next frame: the copy completes and its map
        // lands, taking the timings releases and unmaps it, and the next wait retires it.
        device.wait_idle().unwrap();
        assert_eq!(device.take_resolved_passes().len(), 2, "frame {frame}");
        device.wait_idle().unwrap();
        assert_eq!(device.readback_stats().grows, 1, "frame {frame}");
        let buffers = device.memory_report().buffers;
        assert_eq!(
            *after_first.get_or_insert(buffers),
            buffers,
            "frame {frame}"
        );
    }
    no_errors(&device);
}
