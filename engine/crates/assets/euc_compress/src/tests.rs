use super::*;

/// Data that compresses like cooked content: runs, a small alphabet and some noise.
fn sample(len: usize, seed: u32) -> Vec<u8> {
    let mut state = seed;
    (0..len)
        .map(|i| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
            if (state >> 16).is_multiple_of(4) {
                (state >> 24) as u8
            } else {
                b"euc.mesh vertex "[i % 16]
            }
        })
        .collect()
}

fn compress(src: &[u8], level: u8) -> Vec<u8> {
    let mut out = Vec::new();
    compress_zstd(src, level, None, &mut out).unwrap();
    out
}

fn decompress(frame: &[u8], len: usize) -> Result<Vec<u8>, CompressError> {
    let mut out = vec![0u8; len];
    BlockDecoder::new()?.decompress_zstd(frame, &mut out, None)?;
    Ok(out)
}

#[test]
#[cfg_attr(miri, ignore)]
fn zstd_version_is_pinned() {
    assert_eq!(zstd_version(), ZSTD_VERSION);
    assert_eq!(fingerprint() >> 32, u64::from(ZSTD_VERSION));
}

#[test]
#[cfg_attr(miri, ignore)]
fn round_trip_levels() {
    let mut decoder = BlockDecoder::new().unwrap();
    for level in [1, 9, 19] {
        for src in [
            Vec::new(),
            b"a".to_vec(),
            sample(100, 1),
            sample(64 * 1024, 2),
        ] {
            let frame = compress(&src, level);
            if src.len() > 1000 {
                assert!(
                    frame.len() < src.len() * 3 / 4,
                    "level {level}: {}",
                    frame.len()
                );
            }
            let mut out = vec![0xAA; src.len()];
            decoder.decompress_zstd(&frame, &mut out, None).unwrap();
            assert_eq!(out, src, "level {level}, {} bytes", src.len());
        }
    }
    let mut out = Vec::new();
    assert_eq!(
        compress_zstd(b"x", 0, None, &mut out),
        Err(CompressError::Level(0))
    );
    assert_eq!(
        compress_zstd(b"x", 20, None, &mut out),
        Err(CompressError::Level(20))
    );
    assert!(out.is_empty());
    // Frames append to what `out` holds.
    let mut out = b"head".to_vec();
    compress_zstd(b"tail", 3, None, &mut out).unwrap();
    assert_eq!(&out[..4], b"head");
    assert_eq!(decompress(&out[4..], 4).unwrap(), b"tail");
}

#[test]
#[cfg_attr(miri, ignore)]
fn output_size_is_exact() {
    let src = sample(5000, 3);
    let frame = compress(&src, 9);
    for len in [0, 4999, 5001, 10_000] {
        assert!(
            matches!(
                decompress(&frame, len),
                Err(CompressError::ContentSize { .. })
            ),
            "{len}"
        );
    }
    assert_eq!(decompress(&frame, 5000).unwrap(), src);
}

#[test]
#[cfg_attr(miri, ignore)]
fn trailing_and_skippable_frames_rejected() {
    let src = sample(3000, 4);
    let frame = compress(&src, 9);
    let mut trailing = frame.clone();
    trailing.push(0);
    assert!(matches!(
        decompress(&trailing, 3000),
        Err(CompressError::FrameSize { .. })
    ));
    let mut two = frame.clone();
    two.extend(&frame);
    assert!(decompress(&two, 3000).is_err());
    assert!(decompress(&two, 6000).is_err());
    // A skippable frame: magic 0x184D2A50, a length, and that many bytes.
    let mut skippable = 0x184D_2A50u32.to_le_bytes().to_vec();
    skippable.extend(4u32.to_le_bytes());
    skippable.extend([1, 2, 3, 4]);
    assert_eq!(decompress(&skippable, 0), Err(CompressError::NotAFrame));
    let mut after = frame.clone();
    after.extend(&skippable);
    assert!(matches!(
        decompress(&after, 3000),
        Err(CompressError::FrameSize { .. })
    ));
    // Cut short anywhere.
    for cut in [0, 3, 4, 5, frame.len() / 2, frame.len() - 1] {
        assert!(decompress(&frame[..cut], 3000).is_err(), "cut at {cut}");
    }
}

#[test]
#[cfg_attr(miri, ignore)]
fn legacy_frame_rejected() {
    // A zstd v0.7 frame: its magic 0xFD2FB527, a frame header with a 1-byte content size of 4,
    // a raw block of 4 bytes, and the end block.
    let mut legacy = 0xFD2F_B527u32.to_le_bytes().to_vec();
    legacy.extend([
        0x00, 0x04, 0x00, 0x00, 0x04, b'a', b'b', b'c', b'd', 0xC0, 0x00, 0x00,
    ]);
    assert_eq!(decompress(&legacy, 4), Err(CompressError::NotAFrame));
}

#[test]
#[cfg_attr(miri, ignore)]
fn window_over_limit_rejected() {
    // A frame whose window (256 KiB) is smaller than its content (300 KiB) is not single
    // segment, so it names its window; that is over the 128 KiB limit.
    let src = sample(300 * 1024, 5);
    let mut cctx = CCtx::create();
    cctx.set_parameter(CParameter::CompressionLevel(3)).unwrap();
    cctx.set_parameter(CParameter::WindowLog(18)).unwrap();
    cctx.set_pledged_src_size(Some(src.len() as u64)).unwrap();
    let mut frame = vec![0u8; zstd_safe::compress_bound(src.len())];
    let n = cctx.compress2(&mut frame[..], &src).unwrap();
    frame.truncate(n);
    assert_eq!(window_size(&frame), Some(256 * 1024));
    assert_eq!(
        decompress(&frame, src.len()),
        Err(CompressError::Window(256 * 1024))
    );
    // The writer's own frames are single segment: they name no window.
    let block = compress(&src[..64 * 1024], 19);
    assert_eq!(window_size(&block), None);
}

#[test]
#[cfg_attr(miri, ignore)]
fn dictionary_round_trip() {
    // A raw-content dictionary: bytes the blocks share.
    let dictionary = sample(16 * 1024, 6);
    let mut src = dictionary[100..900].to_vec();
    src.extend(&dictionary[5000..5400]);
    let encoder = EncoderDict::new(&dictionary, 9).unwrap();
    let decoder = DecoderDict::new(&dictionary).unwrap();
    let mut with = Vec::new();
    compress_zstd(&src, 9, Some(&encoder), &mut with).unwrap();
    let without = compress(&src, 9);
    assert!(
        with.len() * 4 < without.len(),
        "{} vs {}",
        with.len(),
        without.len()
    );
    let mut out = vec![0u8; src.len()];
    let mut block = BlockDecoder::new().unwrap();
    block
        .decompress_zstd(&with, &mut out, Some(&decoder))
        .unwrap();
    assert_eq!(out, src);
    // Without the dictionary the frame does not decode to the source.
    assert_ne!(decompress(&with, src.len()).ok(), Some(src.clone()));
    // The dictionary's level must be the level asked for.
    assert_eq!(
        compress_zstd(&src, 3, Some(&encoder), &mut Vec::new()),
        Err(CompressError::Level(3))
    );
    // Undictionaried frames still decode on the same decoder afterwards.
    block.decompress_zstd(&without, &mut out, None).unwrap();
    assert_eq!(out, src);
}

#[test]
#[cfg_attr(miri, ignore)]
fn compression_is_reproducible() {
    let blocks: Vec<Vec<u8>> = (0..8).map(|i| sample(64 * 1024, 10 + i)).collect();
    let one: Vec<Vec<u8>> = blocks.iter().map(|b| compress(b, 9)).collect();
    assert_eq!(
        one,
        blocks.iter().map(|b| compress(b, 9)).collect::<Vec<_>>()
    );
    // The same blocks compressed on several threads at once, put together in block order.
    let parallel: Vec<Vec<u8>> = std::thread::scope(|scope| {
        let handles: Vec<_> = blocks
            .iter()
            .map(|b| scope.spawn(move || compress(b, 9)))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(parallel, one);
}

#[test]
fn frame_content_size_reads_the_header() {
    for len in [0, 1, 1000, 300_000] {
        let src = sample(len, 9);
        let frame = compress(&src, 3);
        assert_eq!(zstd_frame_content_size(&frame), Ok(len as u64));
        // The size read, a decode into exactly that many bytes works; 300 KB is a single
        // segment, so it needs no window beyond the output.
        assert_eq!(decompress(&frame, len).unwrap(), src);
    }
    let frame = compress(&sample(5000, 1), 3);
    assert_eq!(
        zstd_frame_content_size(&frame[..3]),
        Err(CompressError::NotAFrame)
    );
    assert_eq!(
        zstd_frame_content_size(b"nope"),
        Err(CompressError::NotAFrame)
    );
    assert!(zstd_frame_content_size(&frame[..frame.len() - 1]).is_err());
    let mut trailing = frame.clone();
    trailing.push(0);
    assert!(matches!(
        zstd_frame_content_size(&trailing),
        Err(CompressError::FrameSize { .. })
    ));
    // A skippable frame is not a zstd frame.
    let mut skippable = 0x184D_2A50u32.to_le_bytes().to_vec();
    skippable.extend_from_slice(&4u32.to_le_bytes());
    skippable.extend_from_slice(&[1, 2, 3, 4]);
    assert_eq!(
        zstd_frame_content_size(&skippable),
        Err(CompressError::NotAFrame)
    );
    // A frame that does not state its size.
    let mut cctx = CCtx::create();
    cctx.set_parameter(CParameter::ContentSizeFlag(false))
        .unwrap();
    let src = sample(1000, 7);
    let mut unsized_frame = vec![0u8; zstd_safe::compress_bound(src.len())];
    let n = cctx.compress2(&mut unsized_frame[..], &src).unwrap();
    unsized_frame.truncate(n);
    assert!(matches!(
        zstd_frame_content_size(&unsized_frame),
        Err(CompressError::ContentSize { content: None, .. })
    ));
}
