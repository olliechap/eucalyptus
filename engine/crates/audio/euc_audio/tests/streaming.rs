//! Streamed and ADPCM media (AUD-01): streams decode on kernel jobs into rings the mixer reads,
//! stay at least 200 ms ahead through game-thread hitches, and sound exactly like the same
//! media played from memory.

use std::sync::Arc;

use euc_audio::{decode_media, encode_media, AudioConfig, AudioEngine, AudioRenderer, MediaCodec};
use euc_kernel::{JobMode, JobSystem};

const RATE: u32 = 48_000;
const BLOCK_FRAMES: usize = 256;

/// A few seconds of tones and noise, different for each seed.
fn signal(frames: usize, channels: usize, seed: u32) -> Vec<f32> {
    let mut noise = seed.wrapping_mul(2_654_435_761) | 1;
    (0..frames * channels)
        .map(|i| {
            noise ^= noise << 13;
            noise ^= noise >> 17;
            noise ^= noise << 5;
            let t = (i / channels) as f32 / RATE as f32;
            let tone = (std::f32::consts::TAU * (200.0 + 60.0 * seed as f32) * t).sin();
            0.25 * tone + 0.05 * (noise as f32 / u32::MAX as f32 - 0.5)
        })
        .collect()
}

fn engine(max_streams: u16) -> (AudioEngine, AudioRenderer) {
    let config = AudioConfig {
        max_streams,
        ..AudioConfig::default()
    };
    let (mut audio, renderer) = AudioEngine::with_renderer(config).unwrap();
    let jobs = JobSystem::with_mode(
        0,
        JobMode::Deterministic {
            single_thread: true,
        },
    );
    audio.set_job_system(Some(Arc::new(jobs)));
    (audio, renderer)
}

/// Renders `blocks` blocks, updating the engine before each.
fn render(audio: &mut AudioEngine, renderer: &mut AudioRenderer, blocks: usize) -> Vec<f32> {
    let channels = renderer.channels();
    let mut all = Vec::with_capacity(blocks * BLOCK_FRAMES * channels);
    let mut out = vec![0.0; BLOCK_FRAMES * channels];
    for _ in 0..blocks {
        audio.update();
        renderer.process(&mut out);
        all.extend_from_slice(&out);
    }
    all
}

#[test]
fn streamed_and_adpcm_voices_sound_like_resident_media() {
    for codec in [MediaCodec::Pcm16, MediaCodec::ImaAdpcm] {
        let pcm = signal(RATE as usize * 3, 2, 1);
        let bytes = encode_media(codec, &pcm, 2, RATE).unwrap();
        let (decoded, _) = decode_media(&bytes).unwrap();
        let loop_start = 20_000;
        let play = |load: &dyn Fn(&mut AudioEngine) -> euc_audio::MediaId| {
            let (mut audio, mut renderer) = engine(4);
            let media = load(&mut audio);
            let music = audio.bus_named("music").unwrap();
            audio.play_media(media, music, 0.8, true).unwrap();
            // Ten seconds: the three-second media loops three times.
            render(&mut audio, &mut renderer, 10 * RATE as usize / BLOCK_FRAMES)
        };
        let resident = play(&|a| {
            a.load_media_looped("m", &decoded, 2, RATE, loop_start)
                .unwrap()
        });
        let streamed = play(&|a| {
            a.load_media_streamed("m", bytes.clone(), loop_start)
                .unwrap()
        });
        assert!(resident.iter().any(|s| s.abs() > 0.1));
        assert!(resident == streamed, "{codec:?}: streamed differs");
        if codec == MediaCodec::ImaAdpcm {
            let encoded = play(&|a| {
                a.load_media_encoded("m", bytes.clone(), loop_start)
                    .unwrap()
            });
            assert!(resident == encoded, "resident ADPCM differs");
        }
    }
}

/// Opus media as the cook makes it, at the music bitrate, with its loop entry prepared.
fn opus(pcm: &[f32], channels: usize, loop_start: Option<u64>) -> Vec<u8> {
    euc_audio_codec::encode_opus(
        pcm,
        channels,
        loop_start,
        euc_audio_codec::OpusEncodeSettings {
            kbps: 128,
            signal: euc_audio_codec::OpusSignal::Music,
            lsb_depth: 24,
        },
    )
    .unwrap()
}

#[test]
#[cfg_attr(miri, ignore)]
fn streamed_opus_sounds_like_resident_opus() {
    let pcm = signal(RATE as usize * 3, 2, 1);
    let loop_start = 20_000;
    let bytes = opus(&pcm, 2, Some(loop_start as u64));
    // Resident: decoded whole, through the same seek and loop-entry logic the stream uses.
    let resident_pcm = decode_media(&bytes).unwrap().0;
    let mut decoder = euc_audio::open_decoder(bytes.clone().into()).unwrap();
    decoder.seek(loop_start as u64).unwrap();
    let mut entry = vec![0.0; 4800 * 2];
    decoder.decode(&mut entry).unwrap();
    assert!(
        resident_pcm[loop_start * 2..loop_start * 2 + entry.len()] == entry[..],
        "the loop entry decodes as linear playback does"
    );
    let play = |load: &dyn Fn(&mut AudioEngine) -> euc_audio::MediaId| {
        let (mut audio, mut renderer) = engine(4);
        let media = load(&mut audio);
        let music = audio.bus_named("music").unwrap();
        audio.play_media(media, music, 0.8, true).unwrap();
        // Ten seconds: the three-second media loops three times.
        render(&mut audio, &mut renderer, 10 * RATE as usize / BLOCK_FRAMES)
    };
    let resident = play(&|a| {
        a.load_media_looped("m", &resident_pcm, 2, RATE, loop_start)
            .unwrap()
    });
    let streamed = play(&|a| {
        a.load_media_streamed("m", bytes.clone(), loop_start)
            .unwrap()
    });
    assert!(resident.iter().any(|s| s.abs() > 0.1));
    assert!(resident == streamed, "streamed Opus differs from resident");
}

#[test]
fn stream_soak_keeps_lead() {
    let (mut audio, mut renderer) = engine(8);
    let music = audio.bus_named("music").unwrap();
    for i in 0..8u32 {
        let channels = 1 + (i % 2) as usize;
        let frames = RATE as usize * 3 + 977 * i as usize;
        let pcm = signal(frames, channels, i + 2);
        // Three of each codec, and two Opus streams (APIPE-08).
        let bytes = match i {
            0..3 => encode_media(MediaCodec::Pcm16, &pcm, channels, RATE).unwrap(),
            3..6 => encode_media(MediaCodec::ImaAdpcm, &pcm, channels, RATE).unwrap(),
            _ => opus(&pcm, channels, Some(frames as u64 / 3)),
        };
        let media = audio
            .load_media_streamed(&format!("loop{i}"), bytes, frames / 3)
            .unwrap();
        audio.play_media(media, music, 0.1, true).unwrap();
    }
    audio.update();
    assert_eq!(audio.stats().streams, 8);
    // Ten minutes of audio. The game thread updates every 16.7 ms, but now and then it stalls
    // for up to 150 ms and runs no update at all.
    let channels = renderer.channels();
    let mut out = vec![0.0; BLOCK_FRAMES * channels];
    let total = 10 * 60 * RATE as u64;
    let (mut frame, mut next_update, mut hitches) = (0u64, 0u64, 0);
    let mut seed = 0x51ab_u64;
    while frame < total {
        if frame >= next_update {
            audio.update();
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            let mut wait = 800;
            if (seed >> 33).is_multiple_of(50) {
                wait += (seed >> 40) % 7_200;
                hitches += 1;
            }
            next_update = frame + wait;
        }
        renderer.process(&mut out);
        frame += BLOCK_FRAMES as u64;
    }
    let stats = audio.stats();
    assert!(hitches > 100, "{hitches} hitches");
    assert_eq!(stats.stream_underruns, 0);
    let lead = stats.stream_min_lead_ms.unwrap();
    println!("least lead {lead} ms over {hitches} hitches");
    assert!(lead >= 200.0, "least lead {lead} ms");
    assert_eq!(stats.streams, 8);
}

#[test]
fn rings_count_against_the_audio_budget() {
    let stereo = encode_media(MediaCodec::ImaAdpcm, &signal(RATE as usize, 2, 5), 2, RATE).unwrap();
    let encoded = stereo.len() as u64;
    // 500 ms of 48 kHz stereo is 48,000 samples, which the ring rounds up to 65,536 slots,
    // plus the 1,024-frame decode scratch, as f32: what the stream allocates.
    let ring = (65_536 + 1024 * 2) * 4;
    let config = AudioConfig {
        max_streams: 8,
        memory_budget_bytes: encoded * 2 + ring + ring / 2,
        ..AudioConfig::default()
    };
    let (mut audio, _renderer) = AudioEngine::with_renderer(config).unwrap();
    let music = audio.bus_named("music").unwrap();
    let media = audio.load_media_streamed("loop", stereo, 0).unwrap();
    audio.play_media(media, music, 0.5, true).unwrap();
    audio.play_media(media, music, 0.5, true).unwrap();
    audio.update();
    let stats = audio.stats();
    // One ring fits beside the media; the second voice waits virtual, not open.
    assert_eq!((stats.streams, stats.virtual_voices), (1, 1), "{stats:?}");
    assert_eq!(stats.stream_bytes, ring);
    assert!(stats.media_bytes + stats.stream_bytes <= encoded * 2 + ring + ring / 2);
    // With the ring open, a resident load that would only have fit without it is refused.
    let tight = vec![0.0f32; (ring as usize) / 4];
    assert!(audio.load_media("tight", &tight, 1, RATE).is_err());
}

#[test]
fn streams_past_the_cap_wait_virtual_and_one_shots_end() {
    let (mut audio, mut renderer) = engine(2);
    let music = audio.bus_named("music").unwrap();
    let short = encode_media(
        MediaCodec::ImaAdpcm,
        &signal(RATE as usize / 2, 1, 3),
        1,
        RATE,
    )
    .unwrap();
    let media = audio.load_media_streamed("short", short, 0).unwrap();
    for _ in 0..3 {
        audio.play_media(media, music, 0.5, false).unwrap();
    }
    audio.update();
    let stats = audio.stats();
    assert_eq!((stats.streams, stats.real_voices), (2, 2));
    assert_eq!(stats.virtual_voices, 1);
    // Half a second each: after a second and a bit all three have played out or lapsed.
    render(
        &mut audio,
        &mut renderer,
        (RATE as usize * 6 / 5) / BLOCK_FRAMES,
    );
    let stats = audio.stats();
    assert_eq!(
        (stats.streams, stats.real_voices, stats.virtual_voices),
        (0, 0, 0)
    );
    assert_eq!(stats.stream_underruns, 0);
    assert!(audio.load_media_streamed("bad", vec![1, 2, 3], 0).is_err());
}
