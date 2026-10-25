//! The upload staging ring (RHI-06) on whatever adapter is present (lavapipe here). Every test
//! runs on both backings, `Mapped` and `WriteThrough`, so the web's path runs natively too, and
//! returns early when the machine has no adapter.

use std::collections::HashSet;

use euc_rhi::*;

const BACKINGS: [StagingBacking; 2] = [StagingBacking::Mapped, StagingBacking::WriteThrough];

fn device_on(backing: StagingBacking, frames: u8) -> Option<Device> {
    let desc = DeviceDesc {
        max_frames_in_flight: frames,
        staging: StagingDesc {
            backing,
            ..StagingDesc::default()
        },
        ..DeviceDesc::default()
    };
    match Device::headless_with(&desc) {
        Ok(device) => {
            assert_eq!(device.staging().backing(), backing);
            Some(device)
        }
        Err(RhiError::NoAdapter) => None,
        Err(err) => panic!("device: {err}"),
    }
}

/// Runs `body` on a device of each backing.
fn each_backing(body: impl Fn(&Device)) {
    for backing in BACKINGS {
        let Some(device) = device_on(backing, 2) else {
            return;
        };
        body(&device);
    }
}

fn buffer(device: &Device, size: u64) -> Buffer {
    device
        .create_buffer(&BufferDesc::new(
            "staging.test",
            size,
            BufferUsage::STORAGE | BufferUsage::COPY_SRC | BufferUsage::COPY_DST,
        ))
        .unwrap()
}

fn texture(device: &Device, format: Format, usage: TextureUsage) -> Texture {
    device
        .create_texture(&TextureDesc::d2("staging.texture", 64, 32, format, usage))
        .unwrap()
}

/// xorshift64*.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }

    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}

fn no_errors(device: &Device) {
    let errors = device.take_validation_errors();
    assert!(errors.is_empty(), "{errors:?}");
}

#[test]
fn write_buffer_goes_through_the_ring() {
    each_backing(|device| {
        let target = buffer(device, 512 << 10);
        let mut rng = Rng(11);
        let mut cpu = vec![0u8; 512 << 10];
        let (mut offset, mut sum) = (0usize, 0u64);
        for _ in 0..1000 {
            let len = 4 * (4 + rng.below(61)) as usize;
            let data = rng.bytes(len);
            device.write_buffer(target, offset as u64, &data).unwrap();
            cpu[offset..offset + len].copy_from_slice(&data);
            offset += len;
            sum += len as u64;
        }
        let stats = device.staging().stats();
        assert!(stats.total_slices >= 1000, "{stats:?}");
        assert!(stats.total_bytes >= sum, "{stats:?}");
        assert!(
            stats.pooled_chunks >= 1 && stats.dedicated_bytes == 0,
            "{stats:?}"
        );
        assert_eq!(device.read_buffer(target, 0, 512 << 10).unwrap(), cpu);
        device.wait_idle().unwrap();
        assert_eq!(device.staging().stats().in_flight_bytes, 0);
        no_errors(device);
    });
}

#[test]
fn in_stream_copies_land_between_commands() {
    each_backing(|device| {
        let (x, y) = (buffer(device, 256), buffer(device, 256));
        let ring = device.staging();
        let a = ring.write(&[0x11; 256], 4).unwrap();
        let b = ring.alloc(256, 4, |bytes| bytes.fill(0x22)).unwrap();
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.copy_from_staging(&a, x, 0);
        encoder.copy_buffer(x, 0, y, 0, 256);
        encoder.copy_from_staging(&b, x, 0);
        device
            .queue(QueueKind::Graphics)
            .submit(vec![encoder.finish()], &[], &[])
            .unwrap();
        assert_eq!(device.read_buffer(y, 0, 256).unwrap(), vec![0x11; 256]);
        assert_eq!(device.read_buffer(x, 0, 256).unwrap(), vec![0x22; 256]);
        no_errors(device);
    });
}

#[test]
fn uploads_reuse_chunks_after_the_gpu_finishes() {
    for backing in BACKINGS {
        let Some(device) = device_on(backing, 2) else {
            return;
        };
        let target = buffer(&device, 4 << 20);
        let queue = device.queue(QueueKind::Graphics);
        for frame in 0..30u64 {
            let fill = |k: u64| (frame as u8).wrapping_mul(31).wrapping_add(k as u8);
            for k in 0..48u64 {
                device
                    .write_buffer(target, k * (64 << 10), &[fill(k); 64 << 10])
                    .unwrap();
            }
            let list = device.encoder(QueueKind::Graphics).finish();
            queue.submit(vec![list], &[], &[]).unwrap();
            if frame % 5 == 4 {
                let back = device.read_buffer(target, 0, 3 << 20).unwrap();
                for (k, chunk) in back.chunks(64 << 10).enumerate() {
                    assert!(chunk.iter().all(|&b| b == fill(k as u64)), "frame {frame}");
                }
            }
            device.end_frame(frame);
        }
        let stats = device.staging().stats();
        assert!(stats.pooled_chunks <= 4 && stats.grows <= 4, "{stats:?}");
        no_errors(&device);
    }
}

#[test]
fn large_uploads_use_a_dedicated_chunk() {
    each_backing(|device| {
        let pooled = device.staging().stats().pooled_chunks;
        let target = buffer(device, 10 << 20);
        let data = Rng(14).bytes(10 << 20);
        device.write_buffer(target, 0, &data).unwrap();
        assert_eq!(device.staging().stats().dedicated_bytes, 10 << 20);
        assert_eq!(device.read_buffer(target, 0, 10 << 20).unwrap(), data);
        device.wait_idle().unwrap();
        let stats = device.staging().stats();
        assert_eq!(stats.dedicated_bytes, 0, "{stats:?}");
        assert_eq!(stats.pooled_chunks, pooled);
        no_errors(device);
    });
}

/// Writes a 37 × 19 region at (5, 3) of a 64 × 32 `format` texture three ways and checks each.
fn region_round_trip(device: &Device, format: Format, bytes_per_row: Option<u32>) {
    let texel = format.block_bytes() as usize;
    let row = bytes_per_row.map_or(37 * texel, |r| r as usize);
    let data = Rng(15).bytes(row * 19);
    let region = TextureRegion {
        mip: 0,
        origin: [5, 3, 0],
        extent: [37, 19, 1],
        aspect: TextureAspect::All,
    };
    let usage = TextureUsage::SAMPLED | TextureUsage::COPY_DST | TextureUsage::COPY_SRC;
    let check = |texture: Texture| {
        let back = device.read_texture(texture, 0, 0).unwrap();
        for y in 0..32usize {
            for x in 0..64usize {
                let got = &back.bytes[(y * 64 + x) * texel..][..texel];
                let inside = (5..42).contains(&x) && (3..22).contains(&y);
                if inside {
                    let want = &data[(y - 3) * row + (x - 5) * texel..][..texel];
                    assert_eq!(got, want, "{format:?} ({x}, {y})");
                } else {
                    assert!(got.iter().all(|&b| b == 0), "{format:?} ({x}, {y})");
                }
            }
        }
    };
    let direct = texture(device, format, usage);
    device
        .write_texture(direct, &region, &data, bytes_per_row)
        .unwrap();
    check(direct);
    let in_stream = texture(device, format, usage);
    let slice = device
        .staging()
        .write_texture(format, region.extent, &data, bytes_per_row)
        .unwrap();
    assert!(slice.bytes_per_row().is_multiple_of(256));
    assert!(slice.slice().offset().is_multiple_of(512));
    let mut encoder = device.encoder(QueueKind::Graphics);
    encoder.copy_staging_to_texture(&slice, in_stream, &region);
    device
        .queue(QueueKind::Graphics)
        .submit(vec![encoder.finish()], &[], &[])
        .unwrap();
    check(in_stream);
}

#[test]
fn textures_upload_through_the_ring() {
    each_backing(|device| {
        region_round_trip(device, Format::Rgba8Unorm, None);
        region_round_trip(device, Format::Rgba16Float, Some(400));
        no_errors(device);
    });
}

#[test]
fn destroy_after_upload_before_submit_is_safe() {
    each_backing(|device| {
        let before = device.memory_report().buffers;
        let target = buffer(device, 4096);
        device.write_buffer(target, 0, &[7; 4096]).unwrap();
        device.destroy_buffer(target);
        assert_ne!(device.flush_uploads(), 0);
        device.wait_idle().unwrap();
        no_errors(device);
        let report = device.memory_report();
        assert_eq!(report.pending_destroy, 0);
        assert_eq!(report.buffers, before);
    });
}

#[test]
fn staging_misuse_is_reported_not_panicking() {
    each_backing(|device| {
        let target = buffer(device, 256);
        let queue = device.queue(QueueKind::Graphics);
        // A slice of frame N copied in frame N + 1: skipped.
        let old = device.staging().write(&[9; 64], 4).unwrap();
        device.end_frame(0);
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.copy_from_staging(&old, target, 0);
        queue.submit(vec![encoder.finish()], &[], &[]).unwrap();
        assert_eq!(device.read_buffer(target, 0, 64).unwrap(), vec![0; 64]);
        // A list that copied a slice, submitted after the frame ended: refused.
        let slice = device.staging().write(&[9; 64], 4).unwrap();
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.copy_from_staging(&slice, target, 0);
        let list = encoder.finish();
        device.end_frame(1);
        assert!(matches!(
            queue.submit(vec![list], &[], &[]),
            Err(RhiError::Validation(_))
        ));
        // A submit from inside a fill closure: refused.
        let mut inside = None;
        device
            .staging()
            .alloc(16, 4, |bytes| {
                bytes.fill(0);
                inside = Some(queue.submit(Vec::new(), &[], &[]));
            })
            .unwrap();
        assert!(matches!(
            inside,
            Some(Err(RhiError::Validation(RhiValidationError {
                kind: ValidationKind::EncoderState,
                ..
            })))
        ));
        // A texture without COPY_DST.
        let sampled = texture(device, Format::Rgba8Unorm, TextureUsage::SAMPLED);
        assert!(matches!(
            device.write_texture(sampled, &TextureRegion::full(4, 4), &[0; 64], None),
            Err(RhiError::Validation(_))
        ));
        // A destination offset that is not a multiple of 4.
        let slice = device.staging().write(&[1; 16], 4).unwrap();
        let mut encoder = device.encoder(QueueKind::Graphics);
        encoder.copy_from_staging(&slice, target, 2);
        drop(encoder.finish());
        // A bad alignment.
        assert!(device.staging().alloc(16, 3, |_| {}).is_err());
        let kinds: Vec<ValidationKind> = device
            .take_validation_errors()
            .into_iter()
            .map(|e| e.kind)
            .collect();
        assert_eq!(
            kinds,
            vec![
                ValidationKind::InvalidHandle,
                ValidationKind::EncoderState,
                ValidationKind::EncoderState,
                ValidationKind::EncoderState,
            ]
        );
    });
}

/// The same mixed uploads, as each destination's final bytes.
fn mixed_uploads(device: &Device) -> (Vec<u8>, Vec<u8>) {
    let target = buffer(device, 64 << 10);
    let image = texture(
        device,
        Format::Rgba8Unorm,
        TextureUsage::SAMPLED | TextureUsage::COPY_DST | TextureUsage::COPY_SRC,
    );
    let queue = device.queue(QueueKind::Graphics);
    let mut rng = Rng(18);
    let mut encoder = device.encoder(QueueKind::Graphics);
    for op in 0..500u64 {
        let len = 4 * (1 + rng.below(256)) as usize;
        let offset = 4 * rng.below(((64 << 10) - len as u64) / 4);
        let data = rng.bytes(len);
        match rng.below(6) {
            0 => device.write_buffer(target, offset, &data).unwrap(),
            1 => device
                .write_buffer_with(target, offset, len as u64, |b| b.copy_from_slice(&data))
                .unwrap(),
            2 => encoder.update_buffer(target, offset, &data),
            3 => {
                let slice = device.staging().write(&data, 4).unwrap();
                encoder.copy_from_staging(&slice, target, offset);
            }
            4 => {
                let (w, h) = (1 + rng.below(16) as u32, 1 + rng.below(16) as u32);
                let (x, y) = (
                    rng.below(u64::from(64 - w)) as u32,
                    rng.below(u64::from(32 - h)) as u32,
                );
                let texels = rng.bytes((w * h * 4) as usize);
                let region = TextureRegion {
                    mip: 0,
                    origin: [x, y, 0],
                    extent: [w, h, 1],
                    aspect: TextureAspect::All,
                };
                device.write_texture(image, &region, &texels, None).unwrap();
            }
            _ => {
                let list = std::mem::replace(&mut encoder, device.encoder(QueueKind::Graphics));
                queue.submit(vec![list.finish()], &[], &[]).unwrap();
                if op % 7 == 0 {
                    device.end_frame(op);
                }
            }
        }
    }
    queue.submit(vec![encoder.finish()], &[], &[]).unwrap();
    no_errors(device);
    (
        device.read_buffer(target, 0, 64 << 10).unwrap(),
        device.read_texture(image, 0, 0).unwrap().bytes,
    )
}

#[test]
fn both_backings_upload_the_same_bytes() {
    let (Some(mapped), Some(through)) = (
        device_on(StagingBacking::Mapped, 2),
        device_on(StagingBacking::WriteThrough, 2),
    ) else {
        return;
    };
    let (a, b) = (mixed_uploads(&mapped), mixed_uploads(&through));
    assert!(a.0 == b.0, "the buffers differ");
    assert!(a.1 == b.1, "the textures differ");
    assert!(a.0.iter().any(|&b| b != 0) && a.1.iter().any(|&b| b != 0));
}

#[test]
fn wait_idle_flushes_pending_uploads() {
    each_backing(|device| {
        let target = buffer(device, 256);
        device.write_buffer(target, 0, &[3; 128]).unwrap();
        assert_ne!(device.flush_uploads(), 0);
        assert_eq!(device.flush_uploads(), 0);
        device.write_buffer(target, 128, &[4; 128]).unwrap();
        let frame = device.staging().frame();
        device.wait_idle().unwrap();
        assert_eq!(device.staging().frame(), frame + 1);
        assert_eq!(device.staging().stats().in_flight_bytes, 0);
        let back = device.read_buffer(target, 0, 256).unwrap();
        assert_eq!(&back[..128], &[3; 128]);
        assert_eq!(&back[128..], &[4; 128]);
        no_errors(device);
    });
}

#[test]
fn parallel_writers_share_the_ring() {
    each_backing(|device| {
        let target = buffer(device, 256 << 10);
        std::thread::scope(|scope| {
            for t in 0..8u64 {
                scope.spawn(move || {
                    for k in 0..500u64 {
                        let at = (t * 500 + k) * 64;
                        let byte = (t * 31 + k) as u8;
                        if k % 2 == 0 {
                            device.write_buffer(target, at, &[byte; 64]).unwrap();
                        } else {
                            device
                                .write_buffer_with(target, at, 64, |b| b.fill(byte))
                                .unwrap();
                        }
                    }
                });
            }
        });
        device.flush_uploads();
        let back = device.read_buffer(target, 0, 8 * 500 * 64).unwrap();
        let mut seen = HashSet::new();
        for (i, chunk) in back.chunks(64).enumerate() {
            let (t, k) = (i as u64 / 500, i as u64 % 500);
            assert!(chunk.iter().all(|&b| b == (t * 31 + k) as u8), "range {i}");
            seen.insert(i);
        }
        assert_eq!(seen.len(), 4000);
        no_errors(device);
    });
}

#[test]
fn fills_may_upload_again() {
    each_backing(|device| {
        let target = buffer(device, 1024);
        device
            .write_buffer_with(target, 0, 256, |outer| {
                device.write_buffer(target, 256, &[2; 256]).unwrap();
                device
                    .write_buffer_with(target, 512, 256, |inner| inner.fill(3))
                    .unwrap();
                outer.fill(1);
            })
            .unwrap();
        // Larger than a chunk: the scratch it grows is freed, and the next fill still works.
        let big = 5 << 20;
        let large = buffer(device, big);
        device
            .write_buffer_with(large, 0, big, |b| b.fill(5))
            .unwrap();
        device
            .write_buffer_with(target, 768, 256, |b| b.fill(4))
            .unwrap();
        let back = device.read_buffer(target, 0, 1024).unwrap();
        for (i, want) in [1u8, 2, 3, 4].into_iter().enumerate() {
            assert!(
                back[i * 256..(i + 1) * 256].iter().all(|&b| b == want),
                "{i}"
            );
        }
        let back = device.read_buffer(large, big - 64, 64).unwrap();
        assert!(back.iter().all(|&b| b == 5));
        no_errors(device);
    });
}
