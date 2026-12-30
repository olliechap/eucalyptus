//! Readback, blocking and asynchronous: what work a read sees, its serial, many reads in
//! flight, reads on other threads, dropped reads, and texture reads in RGBA8 and floats.

use crate::target::*;

use crate::util::*;

/// Polls until the readback lands, bounded by [`READBACK_ROUNDS`] (RHI-29).
fn take(device: &Device, readback: &mut Readback) -> Vec<u8> {
    until_landed(device, "the readback", || readback.try_take()).unwrap()
}

needs! {
    memory, staging, readback, compute, pipelines;
    #[test]
    fn a_blocking_read_waits_for_all_submitted_work() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let layout = layout(&device, &[BindingType::STORAGE_RW]);
        let step = compute(
            &device,
            &library,
            "@group(0) @binding(0) var<storage, read_write> v: array<u32>;\n@compute @workgroup_size(1) fn main() { v[0] = v[0] + 3u; }",
            vec![layout],
        );
        let buffer = storage(&device, 4);
        let group = group(&device, layout, vec![BindingResource::buffer(buffer)]);
        for _ in 0..20 {
            dispatch(&device, step, &[group], [1, 1, 1]);
        }
        assert_eq!(read_words(&device, buffer, 1), [60]);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn an_async_read_carries_its_submit_serial() {
        let Some(device) = device() else { return };
        let buffer = init(&device, RW, &[1; 16]);
        let before = device.submitted_serial();
        let mut readback = device.read_buffer_async(buffer, 0, 16).unwrap();
        assert!(readback.serial() > before);
        assert!(readback.serial() <= device.submitted_serial());
        assert_eq!(take(&device, &mut readback), vec![1; 16]);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn an_async_read_sees_uploads_queued_before_it() {
        let Some(device) = device() else { return };
        let buffer = storage(&device, 16);
        device.write_buffer(buffer, 0, &[3; 16]).unwrap();
        let readback = device.read_buffer_async(buffer, 0, 16).unwrap();
        assert_eq!(readback.wait(&device).unwrap(), vec![3; 16]);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn an_async_read_does_not_see_later_work() {
        let Some(device) = device() else { return };
        let buffer = init(&device, RW, &[5; 16]);
        let mut readback = device.read_buffer_async(buffer, 0, 16).unwrap();
        device.write_buffer(buffer, 0, &[6; 16]).unwrap();
        submit(&device, |encoder| encoder.clear_buffer(buffer, 0, None));
        assert_eq!(take(&device, &mut readback), vec![5; 16]);
        assert_eq!(device.read_buffer(buffer, 0, 16).unwrap(), vec![0; 16]);
    }
}

needs! {
    memory, staging, readback, compute, pipelines;
    #[test]
    fn an_async_read_sees_gpu_results() {
        let Some(device) = device() else { return };
        let library = ShaderLibrary::new();
        let layout = layout(&device, &[BindingType::STORAGE_RW]);
        let pipeline = compute(
            &device,
            &library,
            "@group(0) @binding(0) var<storage, read_write> v: array<u32>;\n@compute @workgroup_size(8) fn main(@builtin(global_invocation_id) id: vec3<u32>) { v[id.x] = id.x * id.x; }",
            vec![layout],
        );
        let buffer = storage(&device, 32);
        let group = group(&device, layout, vec![BindingResource::buffer(buffer)]);
        dispatch(&device, pipeline, &[group], [1, 1, 1]);
        let readback = device.read_buffer_async(buffer, 8, 16).unwrap();
        assert_eq!(words(&readback.wait(&device).unwrap()), [4, 9, 16, 25]);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn many_async_reads_in_flight_each_get_their_range() {
        let Some(device) = device() else { return };
        let values: Vec<u32> = (0..256).collect();
        let buffer = init(&device, RW, &u32_bytes(&values));
        let mut reads: Vec<(u64, Readback)> = (0..16u64)
            .map(|k| (k, device.read_buffer_async(buffer, k * 64, 64).unwrap()))
            .collect();
        let serials: Vec<u64> = reads.iter().map(|(_, r)| r.serial()).collect();
        assert!(
            serials.windows(2).all(|w| w[0] <= w[1]),
            "serials follow call order: {serials:?}"
        );
        for (k, readback) in reads.iter_mut().rev() {
            let got = words(&take(&device, readback));
            let want: Vec<u32> = (*k as u32 * 16..*k as u32 * 16 + 16).collect();
            assert_eq!(got, want);
        }
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn an_async_read_can_finish_on_another_thread() {
        let Some(device) = device() else { return };
        let buffer = init(&device, RW, &[8; 64]);
        let readback = device.read_buffer_async(buffer, 0, 64).unwrap();
        let worker = device.clone();
        let bytes = std::thread::spawn(move || readback.wait(&worker))
            .join()
            .unwrap()
            .unwrap();
        assert_eq!(bytes, vec![8; 64]);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn dropping_an_unfinished_read_is_harmless() {
        let Some(device) = device() else { return };
        let buffer = init(&device, RW, &[2; 64]);
        for _ in 0..8 {
            drop(device.read_buffer_async(buffer, 0, 64).unwrap());
        }
        device.wait_idle().unwrap();
        device.poll();
        assert_eq!(device.read_buffer(buffer, 0, 64).unwrap(), vec![2; 64]);
        no_errors(&device);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn reads_of_destroyed_resources_are_invalid_handles() {
        let Some(device) = device() else { return };
        let buffer = storage(&device, 16);
        let texture = target(&device, 2, 2, Format::Rgba8Unorm);
        device.destroy_buffer(buffer);
        device.destroy_texture(texture);
        assert!(matches!(
            device.read_buffer_async(buffer, 0, 16),
            Err(RhiError::InvalidHandle(_))
        ));
        assert!(matches!(
            device.read_texture(texture, 0, 0),
            Err(RhiError::InvalidHandle(_))
        ));
        assert!(matches!(
            device.read_texture_rgba8(texture),
            Err(RhiError::InvalidHandle(_))
        ));
    }
}

needs! {
    memory, staging, readback, commands;
    #[test]
    fn texture_reads_in_floats_fill_missing_channels() {
        let Some(device) = device() else { return };
        let texture = target(&device, 2, 2, Format::Rg8Unorm);
        clear(&device, texture, [1.0, 0.2, 0.7, 0.3]);
        for texel in device.read_texture_f32(texture).unwrap() {
            assert!(
                (texel[0] - 1.0).abs() < 1e-6 && (texel[1] - 0.2).abs() < 0.003,
                "{texel:?}"
            );
            assert_eq!((texel[2], texel[3]), (0.0, 1.0));
        }
    }
}

needs! {
    memory, staging, readback, commands;
    #[test]
    fn texture_reads_in_rgba8_scale_floats() {
        let Some(device) = device() else { return };
        let texture = target(&device, 2, 2, Format::Rgba16Float);
        clear(&device, texture, [0.5, 4.0, -2.0, 1.0]);
        let rgba = device.read_texture_rgba8(texture).unwrap();
        assert_eq!(rgba.len(), 16);
        let p = pixel(&rgba, 2, 1, 1);
        assert!(
            p[0].abs_diff(128) <= 1 && p[1] == 255 && p[2] == 0 && p[3] == 255,
            "{p:?}"
        );
    }
}

needs! {
    memory, staging, readback, commands;
    #[test]
    fn texture_reads_of_uint_targets() {
        let Some(device) = device() else { return };
        let texture = target(&device, 3, 1, Format::Rg32Uint);
        clear(&device, texture, [12.0, 34.0, 0.0, 0.0]);
        let data = device.read_texture(texture, 0, 0).unwrap();
        assert_eq!(data.to_u32().unwrap(), [12, 34, 12, 34, 12, 34]);
        assert_eq!(
            device.read_texture_f32(texture).unwrap()[2],
            [12.0, 34.0, 0.0, 1.0]
        );
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn readback_memory_buffers_read_back() {
        let Some(device) = device() else {
            return;
        };
        let source = init(&device, RW, &u32_bytes(&[1, 2, 3, 4, 5, 6, 7, 8]));
        let mut desc = BufferDesc::new("cts.readback", 32, BufferUsage::COPY_DST);
        desc.memory = MemoryLocation::Readback;
        let readback = device.create_buffer(&desc).unwrap();
        submit(&device, |encoder| {
            encoder.copy_buffer(source, 0, readback, 0, 32)
        });
        assert_eq!(read_words(&device, readback, 8), [1, 2, 3, 4, 5, 6, 7, 8]);
        let mut pending = device.read_buffer_async(readback, 8, 8).unwrap();
        assert_eq!(words(&take(&device, &mut pending)), [3, 4]);
        // Again after more work: the buffer is unmapped between reads.
        submit(&device, |encoder| {
            encoder.copy_buffer(source, 16, readback, 0, 16)
        });
        assert_eq!(read_words(&device, readback, 4), [5, 6, 7, 8]);
        no_errors(&device);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn r16_uint_reads_back_as_u32() {
        let Some(device) = device() else {
            return;
        };
        let texture = device
            .create_texture(&TextureDesc::d2(
                "cts.r16",
                2,
                1,
                Format::R16Uint,
                TextureUsage::COPY_SRC | TextureUsage::COPY_DST,
            ))
            .unwrap();
        device
            .write_texture(
                texture,
                &TextureRegion::full(2, 1),
                &u16_bytes(&[513, 65535]),
                None,
            )
            .unwrap();
        let data = device.read_texture(texture, 0, 0).unwrap();
        assert_eq!(data.to_u32().unwrap(), [513, 65535]);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn readback_memory_reads_at_any_four_byte_offset() {
        let Some(device) = device() else {
            return;
        };
        let source = init(&device, RW, &u32_bytes(&[1, 2, 3, 4, 5, 6, 7, 8]));
        let mut desc = BufferDesc::new("cts.readback", 32, BufferUsage::COPY_DST);
        desc.memory = MemoryLocation::Readback;
        let readback = device.create_buffer(&desc).unwrap();
        submit(&device, |encoder| {
            encoder.copy_buffer(source, 0, readback, 0, 32)
        });
        assert_eq!(words(&device.read_buffer(readback, 4, 8).unwrap()), [2, 3]);
        assert_eq!(words(&device.read_buffer(readback, 12, 4).unwrap()), [4]);
        let mut pending = device.read_buffer_async(readback, 20, 12).unwrap();
        assert_eq!(words(&take(&device, &mut pending)), [6, 7, 8]);
        no_errors(&device);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn a_dropped_readback_leaves_the_buffer_usable() {
        let Some(device) = device() else {
            return;
        };
        let source = init(&device, RW, &u32_bytes(&[1, 2, 3, 4]));
        let mut desc = BufferDesc::new("cts.readback", 16, BufferUsage::COPY_DST);
        desc.memory = MemoryLocation::Readback;
        let readback = device.create_buffer(&desc).unwrap();
        submit(&device, |encoder| {
            encoder.copy_buffer(source, 0, readback, 0, 16)
        });
        drop(device.read_buffer_async(readback, 0, 16).unwrap());
        device.wait_idle().unwrap();
        let other = init(&device, RW, &u32_bytes(&[9, 8, 7, 6]));
        submit(&device, |encoder| {
            encoder.copy_buffer(other, 0, readback, 0, 16)
        });
        assert_eq!(read_words(&device, readback, 4), [9, 8, 7, 6]);
        no_errors(&device);
    }
}

/// Counts its wakes.
struct WakeCount(std::sync::atomic::AtomicU32);

impl std::task::Wake for WakeCount {
    fn wake(self: std::sync::Arc<Self>) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Sixty-four bytes to 4 KiB at a time, four reads a frame taken one frame later, for 2,000
/// frames: after ten, the ring grows no more. `each_frame` adds a frame's other reads.
fn reads_reuse_chunks(device: &Device, mut each_frame: impl FnMut(&Device)) {
    let values: Vec<u32> = (0..1024).collect();
    let buffer = init(device, RW, &u32_bytes(&values));
    let buffers = device.memory_report().buffers;
    let mut held: Vec<(u64, u64, Readback)> = Vec::new();
    let mut grows_at_10 = None;
    for frame in 0..2_000u64 {
        // Last frame's reads, taken one frame later.
        for (offset, size, mut readback) in held.drain(..) {
            let want: Vec<u32> = (offset as u32 / 4..(offset + size) as u32 / 4).collect();
            assert_eq!(words(&take(device, &mut readback)), want, "frame {frame}");
        }
        for k in 0..4u64 {
            let size = 64 << ((frame + k) % 7);
            let offset = (frame * 4 + k) * 64 % (4096 - size + 4) / 4 * 4;
            held.push((
                offset,
                size,
                device.read_buffer_async(buffer, offset, size).unwrap(),
            ));
        }
        each_frame(device);
        device.end_frame(frame);
        if frame == 10 {
            grows_at_10 = Some(device.readback_stats().grows);
        }
        if frame > 10 {
            assert_eq!(
                Some(device.readback_stats().grows),
                grows_at_10,
                "frame {frame}"
            );
        }
        assert_eq!(device.memory_report().buffers, buffers, "frame {frame}");
    }
    let stats = device.readback_stats();
    assert!(
        stats.pooled_chunks > 0 && stats.dedicated_chunks == 0,
        "{stats:?}"
    );
    no_errors(device);
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn readbacks_reuse_chunks() {
        let Some(device) = device() else { return };
        reads_reuse_chunks(&device, |_| {});
    }
}

needs! {
    memory, staging, readback, commands, timestamps;
    #[test]
    fn readbacks_with_timestamps_reuse_chunks() {
        let Some(device) = device() else { return };
        if !device.caps().timestamps {
            return;
        }
        let pool = device.create_timestamp_pool(2).unwrap();
        let mut times: Option<TimestampReadback> = None;
        reads_reuse_chunks(&device, |device| {
            if let Some(mut read) = times.take() {
                let result = until_landed(device, "the timestamp read", || read.try_take());
                assert_eq!(result.unwrap().len(), 2);
            }
            submit(device, |encoder| {
                encoder.write_timestamp(pool.at(0));
                encoder.write_timestamp(pool.at(1));
                encoder.resolve_timestamps(pool, 0, 2);
            });
            times = Some(device.read_timestamps_async(pool, 0, 2).unwrap());
        });
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn dropped_reads_release_their_chunks() {
        let Some(device) = device() else { return };
        let buffer = init(&device, RW, &[3; 256]);
        let mut grows_at_10 = None;
        for frame in 0..100u64 {
            let mut keep = device.read_buffer_async(buffer, 0, 64).unwrap();
            // Dropped before its map lands.
            drop(device.read_buffer_async(buffer, 64, 64).unwrap());
            let late = device.read_buffer_async(buffer, 128, 64).unwrap();
            assert_eq!(take(&device, &mut keep), vec![3; 64], "frame {frame}");
            device.wait_idle().unwrap();
            device.poll();
            // Dropped after its map landed.
            drop(late);
            device.end_frame(frame);
            device.wait_idle().unwrap();
            let grows = device.readback_stats().grows;
            match frame {
                10 => grows_at_10 = Some(grows),
                11.. => assert_eq!(Some(grows), grows_at_10, "frame {frame}"),
                _ => {}
            }
        }
        no_errors(&device);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn readback_future_wakes_on_poll() {
        use std::future::Future;
        use std::sync::atomic::Ordering;
        let Some(device) = device() else { return };
        let buffer = init(&device, RW, &[7; 32]);
        let count = std::sync::Arc::new(WakeCount(Default::default()));
        let waker = std::task::Waker::from(std::sync::Arc::clone(&count));
        let mut cx = std::task::Context::from_waker(&waker);
        let mut read = device.read_buffer_async(buffer, 0, 32).unwrap();
        // No poll has run the map callback yet.
        assert!(std::pin::Pin::new(&mut read).poll(&mut cx).is_pending());
        assert_eq!(count.0.load(Ordering::Relaxed), 0);
        device.wait_idle().unwrap();
        device.poll();
        assert!(
            count.0.load(Ordering::Relaxed) >= 1,
            "the map callback woke it"
        );
        match std::pin::Pin::new(&mut read).poll(&mut cx) {
            std::task::Poll::Ready(bytes) => assert_eq!(bytes.unwrap(), vec![7; 32]),
            std::task::Poll::Pending => panic!("still pending after its serial completed"),
        }
        // Taken once: a later poll is an error, and try_take has nothing.
        assert!(matches!(
            std::pin::Pin::new(&mut read).poll(&mut cx),
            std::task::Poll::Ready(Err(RhiError::Readback(_)))
        ));
        assert!(read.try_take().is_none());
        no_errors(&device);
    }
}

/// A `MemoryLocation::Readback` buffer of `size` bytes holding 1, 2, 3, ….
fn in_place_buffer(device: &Device, size: u64) -> (Buffer, Buffer) {
    let words: Vec<u32> = (1..=size as u32 / 4).collect();
    let source = init(device, RW, &u32_bytes(&words));
    let mut desc = BufferDesc::new("cts.readback", size, BufferUsage::COPY_DST);
    desc.memory = MemoryLocation::Readback;
    let readback = device.create_buffer(&desc).unwrap();
    submit(device, |encoder| {
        encoder.copy_buffer(source, 0, readback, 0, size)
    });
    (source, readback)
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn readback_ranges_that_overflow_are_refused() {
        let Some(device) = device() else { return };
        let (source, readback) = in_place_buffer(&device, 64);
        // Both pairs wrap past an unchecked `offset + size > len` (RHI-27).
        let pairs = [(u64::MAX - 3, 8), (4, u64::MAX - 3)];
        for buffer in [source, readback] {
            for (offset, size) in pairs {
                assert!(
                    matches!(
                        device.read_buffer(buffer, offset, size),
                        Err(RhiError::Validation(_))
                    ),
                    "read_buffer {offset} {size}"
                );
                assert!(
                    matches!(
                        device.read_buffer_async(buffer, offset, size),
                        Err(RhiError::Validation(_))
                    ),
                    "read_buffer_async {offset} {size}"
                );
            }
        }
        // The buffers still read.
        assert_eq!(read_words(&device, readback, 2), [1, 2]);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn a_write_during_an_in_place_read_is_skipped_and_the_submit_runs() {
        let Some(device) = device() else { return };
        let (source, readback) = in_place_buffer(&device, 16);
        let other = init(&device, RW, &u32_bytes(&[0; 4]));
        // A list recorded before the read: refused at submit, alone.
        let early = {
            let mut encoder = device.encoder_labeled(QueueKind::Graphics, "cts.early");
            encoder.copy_buffer(source, 0, readback, 0, 16);
            encoder.finish()
        };
        let mut read = device.read_buffer_async(readback, 0, 16).unwrap();
        let before = device.validation_error_count();
        let bystander = {
            let mut encoder = device.encoder_labeled(QueueKind::Graphics, "cts.bystander");
            encoder.copy_buffer(source, 4, other, 0, 4);
            encoder.finish()
        };
        // A list recorded during the read: the write is skipped as it is recorded, and the rest of
        // the list runs.
        let during = {
            let mut encoder = device.encoder_labeled(QueueKind::Graphics, "cts.during");
            encoder.copy_buffer(source, 0, readback, 0, 16);
            encoder.clear_buffer(readback, 0, None);
            encoder.copy_buffer(source, 8, other, 4, 4);
            encoder.finish()
        };
        device
            .queue(QueueKind::Graphics)
            .submit(vec![early, bystander, during], &[], &[])
            .unwrap();
        let kinds = error_kinds(&device);
        assert_eq!(device.validation_error_count() - before, 3, "{kinds:?}");
        assert!(kinds.iter().all(|k| *k == ValidationKind::EncoderState));
        assert_eq!(words(&take(&device, &mut read)), [1, 2, 3, 4]);
        // The other lists' copies ran.
        assert_eq!(read_words(&device, other, 2), [2, 3]);
        // A queued write is refused while the read is outstanding, and lands once it is taken.
        let mut again = device.read_buffer_async(readback, 0, 4).unwrap();
        assert!(matches!(
            device.write_buffer(readback, 0, &[0; 4]),
            Err(RhiError::Validation(_))
        ));
        assert_eq!(words(&take(&device, &mut again)), [1]);
        submit(&device, |encoder| {
            encoder.copy_buffer(other, 0, readback, 0, 4)
        });
        assert_eq!(read_words(&device, readback, 1), [2]);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn a_second_in_place_read_is_refused_and_the_first_lands() {
        let Some(device) = device() else { return };
        let (_source, readback) = in_place_buffer(&device, 16);
        let mut first = device.read_buffer_async(readback, 0, 16).unwrap();
        assert!(matches!(
            device.read_buffer_async(readback, 4, 4),
            Err(RhiError::Validation(_))
        ));
        assert!(matches!(
            device.read_buffer(readback, 0, 4),
            Err(RhiError::Validation(_))
        ));
        assert_eq!(words(&take(&device, &mut first)), [1, 2, 3, 4]);
        // Taken, the buffer reads again.
        assert_eq!(read_words(&device, readback, 2), [1, 2]);
    }
}

needs! {
    memory, staging, readback, copies;
    /// RHI-36: the second-read guard is one locked step. Two threads start an in-place read of one
    /// buffer at once, 1,000 times: each round exactly one read starts, the other is refused, and the
    /// one lands with the buffer's bytes.
    #[test]
    fn two_threads_racing_for_one_in_place_read_start_exactly_one() {
        let Some(device) = device() else { return };
        let (_source, readback) = in_place_buffer(&device, 16);
        let gate = std::sync::Barrier::new(2);
        for round in 0..1000 {
            let results: Vec<Result<Readback, RhiError>> = std::thread::scope(|scope| {
                let racers: Vec<_> = (0..2)
                    .map(|_| {
                        scope.spawn(|| {
                            gate.wait();
                            device.read_buffer_async(readback, 0, 16)
                        })
                    })
                    .collect();
                racers.into_iter().map(|r| r.join().unwrap()).collect()
            });
            let (mut started, refused): (Vec<_>, Vec<_>) = results.into_iter().partition(Result::is_ok);
            assert_eq!(
                started.len(),
                1,
                "round {round}: {} reads started",
                started.len()
            );
            assert!(
                matches!(refused[0], Err(RhiError::Validation(_))),
                "round {round}: {:?}",
                refused[0].as_ref().err()
            );
            let mut read = started.pop().unwrap().unwrap();
            assert_eq!(
                words(&take(&device, &mut read)),
                [1, 2, 3, 4],
                "round {round}"
            );
        }
        no_errors(&device);
    }
}

needs! {
    memory, staging, readback, copies;
    /// RHI-38 (the RHI-36 review's F1): a staged write and an in-place read of one buffer on two
    /// threads behind a barrier, 1,000 times, the write alternating between `write_buffer` and
    /// `write_buffer_with` so both entry points are raced (reviews/p4m-pr1033-review.md C3). Each
    /// round the write's copy is queued before the read's flush or the write is refused, and the
    /// read starts or is refused; nothing is submitted into the mapped buffer, so the backend
    /// refuses no submit, and a write that returned `Ok` lands.
    #[test]
    fn a_staged_write_and_an_in_place_read_on_two_threads_exclude_each_other() {
        let Some(device) = device() else { return };
        let (_source, readback) = in_place_buffer(&device, 16);
        let gate = std::sync::Barrier::new(2);
        let mut landed = [1, 2, 3, 4];
        for round in 0..1000u32 {
            let next = [round + 10; 4];
            let bytes = u32_bytes(&next);
            let (wrote, read) = std::thread::scope(|scope| {
                let writer = scope.spawn(|| {
                    gate.wait();
                    if round % 2 == 0 {
                        device.write_buffer(readback, 0, &bytes)
                    } else {
                        device.write_buffer_with(readback, 0, 16, |out| out.copy_from_slice(&bytes))
                    }
                });
                let reader = scope.spawn(|| {
                    gate.wait();
                    device.read_buffer_async(readback, 0, 16)
                });
                (writer.join().unwrap(), reader.join().unwrap())
            });
            for refused in [wrote.as_ref().err(), read.as_ref().err()]
                .into_iter()
                .flatten()
            {
                assert!(
                    matches!(refused, RhiError::Validation(_)),
                    "round {round}: {refused:?}"
                );
            }
            // Any copy still queued is submitted while the read, if it started, holds the buffer
            // mapped: a copy queued after the read's flush would make the backend refuse this.
            device.flush_uploads();
            let errors = device.take_validation_errors();
            assert!(errors.is_empty(), "round {round}: {errors:?}");
            if let Ok(mut read) = read {
                let seen = words(&take(&device, &mut read));
                let expected = if wrote.is_ok() { next } else { landed };
                assert_eq!(
                    seen, expected,
                    "round {round}: the read saw the wrong bytes"
                );
            }
            if wrote.is_ok() {
                landed = next;
            }
            let mut check = device.read_buffer_async(readback, 0, 16).unwrap();
            assert_eq!(
                words(&take(&device, &mut check)),
                landed,
                "round {round}: a write that returned Ok was lost"
            );
            let errors = device.take_validation_errors();
            assert!(errors.is_empty(), "round {round}: {errors:?}");
        }
    }
}

// ---------- In-stream reads from command encoders (RHI-26) ----------

needs! {
    memory, staging, readback, copies;
    #[test]
    fn an_in_stream_read_sees_work_recorded_before_it_and_not_after() {
        let Some(device) = device() else { return };
        let buffer = storage(&device, 16);
        let a = init(&device, RW, &[1; 16]);
        let b = init(&device, RW, &[2; 16]);
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.copy_buffer(a, 0, buffer, 0, 16);
        let mut first = encoder.read_buffer(buffer, 0, 16).unwrap();
        encoder.copy_buffer(b, 0, buffer, 0, 16);
        let mut second = encoder.read_buffer(buffer, 4, 8).unwrap();
        assert!(
            first.try_take().is_none(),
            "nothing lands before the submit"
        );
        // Another list's submit and a frame's end close the reads' chunk before their own list
        // is submitted: neither may map it under the copies.
        submit(&device, |_| {});
        device.end_frame(0);
        device.wait_idle().unwrap();
        assert!(
            first.try_take().is_none(),
            "nothing lands before its own submit"
        );
        device
            .queue(QueueKind::Graphics)
            .submit(vec![encoder.finish()], &[], &[])
            .unwrap();
        assert_eq!(take(&device, &mut first), vec![1; 16]);
        assert_eq!(take(&device, &mut second), vec![2; 8]);
        no_errors(&device);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn an_in_stream_read_adds_no_submit() {
        let Some(device) = device() else { return };
        let buffer = init(&device, RW, &u32_bytes(&[7, 8, 9, 10]));
        let before = device.submitted_serial();
        let mut encoder = device.encoder(QueueKind::Graphics);
        let mut reads: Vec<Readback> = (0..3)
            .map(|k| encoder.read_buffer(buffer, k * 4, 4).unwrap())
            .collect();
        assert_eq!(
            device.submitted_serial(),
            before,
            "recording a read submits nothing"
        );
        assert!(reads.iter().all(|r| r.serial() == 0));
        let serial = device
            .queue(QueueKind::Graphics)
            .submit(vec![encoder.finish()], &[], &[])
            .unwrap();
        assert_eq!(
            serial,
            before + 1,
            "one submit carries the list and its reads"
        );
        assert!(reads.iter().all(|r| r.serial() == serial));
        let got: Vec<u32> = reads
            .iter_mut()
            .flat_map(|r| words(&take(&device, r)))
            .collect();
        assert_eq!(got, [7, 8, 9]);
        // Waiting blocks only on the read's own submit, and a later read waits as well.
        let mut encoder = device.encoder(QueueKind::Graphics);
        let read = encoder.read_buffer(buffer, 12, 4).unwrap();
        device
            .queue(QueueKind::Graphics)
            .submit(vec![encoder.finish()], &[], &[])
            .unwrap();
        assert_eq!(words(&read.wait(&device).unwrap()), [10]);
        no_errors(&device);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn a_read_in_a_dropped_or_refused_list_fails_without_waiting() {
        let Some(device) = device() else { return };
        let buffer = init(&device, RW, &[3; 64]);
        let queue = device.queue(QueueKind::Graphics);
        let is_abandoned = |result: Option<Result<Vec<u8>, RhiError>>| {
            matches!(result, Some(Err(RhiError::Readback(_))))
        };
        // An encoder dropped before `finish`.
        let mut encoder = device.encoder(QueueKind::Graphics);
        let mut dropped_encoder = encoder.read_buffer(buffer, 0, 16).unwrap();
        drop(encoder);
        assert!(is_abandoned(dropped_encoder.try_take()));
        // A list dropped after `finish`; waiting on it returns at once.
        let mut encoder = device.encoder(QueueKind::Graphics);
        let dropped_list = encoder.read_buffer(buffer, 0, 16).unwrap();
        let unsubmitted = encoder.read_buffer(buffer, 16, 16).unwrap();
        let list = encoder.finish();
        assert!(
            matches!(unsubmitted.wait(&device), Err(RhiError::Validation(_))),
            "a wait before the submit is refused, not a hang"
        );
        drop(list);
        assert!(matches!(
            dropped_list.wait(&device),
            Err(RhiError::Readback(_))
        ));
        // A whole submit refused: the list copied a staging slice from a frame that has ended.
        let slice = device.staging().write(&[9; 64], 4).unwrap();
        let target = storage(&device, 64);
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.copy_from_staging(&slice, target, 0);
        let mut refused = encoder.read_buffer(buffer, 0, 16).unwrap();
        let list = encoder.finish();
        device.end_frame(0);
        assert!(queue.submit(vec![list], &[], &[]).is_err());
        assert!(is_abandoned(refused.try_take()));
        assert_eq!(refused.serial(), 0);
        let _ = device.take_validation_errors();
        // Their chunk is mapped by the frame's end and freed: nothing stays in flight.
        device.end_frame(1);
        device.wait_idle().unwrap();
        device.poll();
        device.collect_garbage();
        assert_eq!(device.readback_stats().in_flight_bytes, 0);
        // The ring still serves reads.
        let mut encoder = device.encoder(QueueKind::Graphics);
        let mut read = encoder.read_buffer(buffer, 0, 4).unwrap();
        queue.submit(vec![encoder.finish()], &[], &[]).unwrap();
        assert_eq!(take(&device, &mut read), vec![3; 4]);
        no_errors(&device);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn a_dropped_list_wakes_its_waiting_future() {
        let Some(device) = device() else { return };
        let buffer = init(&device, RW, &[3; 16]);
        let mut encoder = device.encoder(QueueKind::Graphics);
        let mut read = encoder.read_buffer(buffer, 0, 16).unwrap();
        let woken = std::sync::Arc::new(Counter::default());
        let waker = std::task::Waker::from(std::sync::Arc::clone(&woken));
        let mut cx = std::task::Context::from_waker(&waker);
        use std::future::Future;
        assert!(std::pin::Pin::new(&mut read).poll(&mut cx).is_pending());
        drop(encoder);
        assert!(woken.0.load(std::sync::atomic::Ordering::SeqCst) > 0);
        assert!(matches!(
            std::pin::Pin::new(&mut read).poll(&mut cx),
            std::task::Poll::Ready(Err(RhiError::Readback(_)))
        ));
    }
}

#[derive(Default)]
struct Counter(std::sync::atomic::AtomicU32);

impl std::task::Wake for Counter {
    fn wake(self: std::sync::Arc<Self>) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn in_stream_reads_reuse_chunks() {
        let Some(device) = device() else { return };
        let values: Vec<u32> = (0..1024).collect();
        let buffer = init(&device, RW, &u32_bytes(&values));
        let queue = device.queue(QueueKind::Graphics);
        let buffers = device.memory_report().buffers;
        let mut held: Vec<(u64, Readback)> = Vec::new();
        let mut grows_at_10 = None;
        for frame in 0..1_000u64 {
            for (offset, mut read) in held.drain(..) {
                let want: Vec<u32> = (offset as u32 / 4..offset as u32 / 4 + 64).collect();
                assert_eq!(words(&take(&device, &mut read)), want, "frame {frame}");
            }
            // Two lists of two reads each, submitted in the reverse of their recording order.
            let mut lists = Vec::new();
            for list in 0..2u64 {
                let mut encoder = device.encoder(QueueKind::Graphics);
                for k in 0..2u64 {
                    let offset = ((frame * 4 + list * 2 + k) * 256) % (4096 - 256);
                    held.push((offset, encoder.read_buffer(buffer, offset, 256).unwrap()));
                }
                lists.push(encoder.finish());
            }
            while let Some(list) = lists.pop() {
                queue.submit(vec![list], &[], &[]).unwrap();
            }
            device.end_frame(frame);
            device.collect_garbage();
            if frame == 10 {
                grows_at_10 = Some(device.readback_stats().grows);
            }
            if frame > 10 {
                assert_eq!(
                    Some(device.readback_stats().grows),
                    grows_at_10,
                    "frame {frame}"
                );
            }
            assert_eq!(device.memory_report().buffers, buffers, "frame {frame}");
        }
        no_errors(&device);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn in_stream_reads_validate() {
        let Some(device) = device() else { return };
        let buffer = init(&device, RW, &[4; 64]);
        let uniform = buffer_without_copy_src(&device);
        let gone = storage(&device, 16);
        device.destroy_buffer(gone);
        let queue = device.queue(QueueKind::Graphics);
        let mut encoder = device.encoder(QueueKind::Graphics);
        let refused = |r: Result<Readback, RhiError>| matches!(r, Err(RhiError::Validation(_)));
        assert!(
            refused(encoder.read_buffer(buffer, 2, 4)),
            "misaligned offset"
        );
        assert!(
            refused(encoder.read_buffer(buffer, 0, 6)),
            "misaligned size"
        );
        assert!(refused(encoder.read_buffer(buffer, 0, 0)), "empty");
        assert!(refused(encoder.read_buffer(buffer, 60, 8)), "past the end");
        assert!(
            refused(encoder.read_buffer(buffer, u64::MAX - 3, 8)),
            "an overflowing range"
        );
        assert!(refused(encoder.read_buffer(uniform, 0, 4)), "no COPY_SRC");
        assert!(matches!(
            encoder.read_buffer(gone, 0, 4),
            Err(RhiError::InvalidHandle(_))
        ));
        let kinds = error_kinds(&device);
        assert!(!kinds.is_empty());
        assert!(kinds.iter().all(|k| matches!(
            k,
            ValidationKind::EncoderState | ValidationKind::InvalidHandle
        )));
        // The list still submits, and a good read in it lands.
        let mut good = encoder.read_buffer(buffer, 0, 4).unwrap();
        queue.submit(vec![encoder.finish()], &[], &[]).unwrap();
        assert_eq!(take(&device, &mut good), vec![4; 4]);
        no_errors(&device);
    }
}

needs! {
    memory, staging, readback, commands, timestamps;
    #[test]
    fn in_stream_reads_validate_passes_and_timestamps() {
        let Some(device) = device() else { return };
        let buffer = init(&device, RW, &[4; 64]);
        let target = target(&device, 4, 4, Format::Rgba8Unorm);
        let mut encoder = device.encoder(QueueKind::Graphics);
        let refused = |r: Result<Readback, RhiError>| matches!(r, Err(RhiError::Validation(_)));
        encoder.begin_render_pass(&RenderPassDesc {
            label: "cts.read_in_pass".into(),
            color: vec![ColorAttachment::clear(target, [0.0; 4])],
            depth: None,
            timestamps: None,
        });
        assert!(refused(encoder.read_buffer(buffer, 0, 4)), "inside a pass");
        encoder.end_render_pass();
        if device.caps().timestamps {
            let pool = device.create_timestamp_pool(2).unwrap();
            for (first, count) in [(1, 2), (0, 0), (u32::MAX, 2)] {
                assert!(
                    matches!(
                        encoder.read_timestamps(pool, first, count),
                        Err(RhiError::Validation(_))
                    ),
                    "slots {first} + {count}"
                );
            }
        }
        let kinds = error_kinds(&device);
        assert!(!kinds.is_empty());
        assert!(kinds.iter().all(|k| *k == ValidationKind::EncoderState));
        let mut good = encoder.read_buffer(buffer, 0, 4).unwrap();
        device
            .queue(QueueKind::Graphics)
            .submit(vec![encoder.finish()], &[], &[])
            .unwrap();
        assert_eq!(take(&device, &mut good), vec![4; 4]);
        no_errors(&device);
    }
}

/// A uniform buffer: no `COPY_SRC`.
fn buffer_without_copy_src(device: &Device) -> Buffer {
    device
        .create_buffer(&BufferDesc::new(
            "cts.uniform",
            16,
            BufferUsage::UNIFORM | BufferUsage::COPY_DST,
        ))
        .unwrap()
}

wgpu_only! {
    #[test]
    fn a_list_handed_to_wgpu_settles_its_reads_at_the_next_submit() {
        let Some(device) = device() else { return };
        let buffer = init(&device, RW, &[6; 16]);
        let mut encoder = device.encoder(QueueKind::Graphics);
        let mut read = encoder.read_buffer(buffer, 0, 16).unwrap();
        let raw = encoder.finish().into_wgpu();
        // A frame's end before the submit must not map the chunk under the copy.
        device.end_frame(0);
        let serial = device.submit_wgpu(vec![raw]);
        assert_eq!(read.serial(), serial);
        assert_eq!(take(&device, &mut read), vec![6; 16]);
        no_errors(&device);
    }
}

needs! {
    memory, staging, readback, copies;
    #[test]
    fn a_read_sharing_a_chunk_with_an_unsubmitted_list_lands_after_it() {
        let Some(device) = device() else { return };
        let buffer = init(&device, RW, &[8; 16]);
        let queue = device.queue(QueueKind::Graphics);
        let mut a = device.encoder(QueueKind::Graphics);
        let mut b = device.encoder(QueueKind::Graphics);
        let read_a = a.read_buffer(buffer, 0, 8).unwrap();
        let mut read_b = b.read_buffer(buffer, 8, 8).unwrap();
        queue.submit(vec![a.finish()], &[], &[]).unwrap();
        // `b`'s copy into the shared chunk is still owed: a wait is refused, not a hang.
        assert!(matches!(read_a.wait(&device), Err(RhiError::Validation(_))));
        queue.submit(vec![b.finish()], &[], &[]).unwrap();
        assert_eq!(take(&device, &mut read_b), vec![8; 8]);
        no_errors(&device);
    }
}
