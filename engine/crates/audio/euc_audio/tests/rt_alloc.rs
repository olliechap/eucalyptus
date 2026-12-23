//! The audio thread's `process` must not allocate or free, whatever the game thread does.

use euc_audio::encode_media;
use euc_audio::{
    AcousticRay, AttenuationCurve, AudioConfig, AudioEngine, ContainerNode, DistanceBands,
    DuckRule, Echo, EmitterPose, MediaCodec, MixSettings, MusicSet, MusicStateId, OcclusionResult,
    OutputProfile, ParamId, ParamTarget, Quantise, SoundBank, SoundEvent, SoundEventId,
    SpatialMode, StingerId, VoicePriority, BANK_VERSION,
};
use euc_ecs::Entity;
use euc_math::{DVec3, WorldPos};
use euc_memory::CountingAllocator;

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

fn main() {
    let config = AudioConfig {
        max_real_voices: 4,
        ..AudioConfig::default()
    };
    let (mut audio, mut renderer) = AudioEngine::with_renderer(config).unwrap();
    audio.load_media("tone", &[0.2; 2400], 1, 48_000).unwrap();
    audio.load_media("burst", &[0.3; 4800], 2, 48_000).unwrap();
    // Resident ADPCM, decoded in the mixer, and a stream, read from its ring. With four real
    // voices they are stolen and promoted again, so streams also open and go back.
    let wave: Vec<f32> = (0..9600).map(|i| (i as f32 * 0.05).sin() * 0.2).collect();
    let adpcm = encode_media(MediaCodec::ImaAdpcm, &wave, 1, 48_000).unwrap();
    let adpcm = audio.load_media_encoded("adpcm", adpcm, 0).unwrap();
    let streamed = encode_media(MediaCodec::ImaAdpcm, &wave, 2, 48_000).unwrap();
    let streamed = audio.load_media_streamed("stream", streamed, 1200).unwrap();
    // An Opus stream too (APIPE-08): libopus decodes on the stream's job, never here.
    let opus = euc_audio_codec::encode_opus(
        &wave,
        1,
        Some(1200),
        euc_audio_codec::OpusEncodeSettings {
            kbps: 64,
            signal: euc_audio_codec::OpusSignal::Music,
            lsb_depth: 24,
        },
    )
    .unwrap();
    let opus = audio.load_media_streamed("opus", opus, 1200).unwrap();
    let music = audio.bus_named("music").unwrap();
    audio.play_media(adpcm, music, 0.3, true).unwrap();
    audio.play_media(streamed, music, 0.3, true).unwrap();
    audio.play_media(opus, music, 0.3, true).unwrap();
    let mut wind = SoundEvent::simple("wind", "tone", "ambience");
    wind.root = ContainerNode::Sample {
        media: "tone".into(),
        volume_db: 0.0,
        pitch_semitones: 0.0,
        looping: true,
    };
    let mut call = SoundEvent::simple("call", "burst", "sfx");
    call.spatial = SpatialMode::ThreeD { spread_deg: 10.0 };
    call.attenuation = AttenuationCurve::default();
    call.doppler = 1.0;
    let mut landing = SoundEvent::simple("landing", "burst", "sfx");
    landing.priority = VoicePriority::Critical;
    let bank = SoundBank {
        version: BANK_VERSION,
        name: "rt".into(),
        events: vec![wind, call, landing],
    };
    audio.load_bank(&bank).unwrap();
    let height = ParamId::from_name("height");
    let ambience = audio.bus_named("ambience").unwrap();
    audio
        .bind_bus_param(
            ambience,
            height,
            ParamTarget::LowpassHz,
            &[[0.0, 500.0], [50.0, 20_000.0]],
        )
        .unwrap();
    audio.post(SoundEventId::from_name("wind"), None, &[]);
    let emitter = Entity::from_bits(1 << 32).unwrap();
    let mut out = vec![0.0f32; 256 * 2];
    let mut rt_allocs = 0;
    let mut rt_frees = 0;
    for i in 0..2000u32 {
        // Game thread: move things, post more voices than are real, play and free transient media.
        let x = f64::from(i % 100) - 50.0;
        audio.set_emitter(
            emitter,
            EmitterPose {
                velocity: euc_math::Vec3::new(5.0, 0.0, 0.0),
                ..EmitterPose::at(WorldPos(DVec3::new(x, 2.0, -10.0)))
            },
        );
        audio.set_global_param(height, (i % 60) as f32);
        if i % 2 == 0 {
            audio.post(SoundEventId::from_name("call"), Some(emitter), &[]);
        }
        if i % 25 == 0 {
            audio.post(SoundEventId::from_name("landing"), None, &[]);
        }
        if i % 7 == 0 {
            audio.play(&[0.1; 200], audio.master(), 0.5).unwrap();
        }
        if i % 150 == 0 {
            audio.play_media(streamed, music, 0.2, false).unwrap();
        }
        audio.update();
        // Audio thread.
        let before = GLOBAL.report();
        renderer.process(&mut out);
        let after = GLOBAL.report();
        rt_allocs += after.allocations - before.allocations;
        rt_frees += after.frees - before.frees;
    }
    let stats = audio.stats();
    assert_eq!((rt_allocs, rt_frees), (0, 0), "process allocated or freed");
    assert!(
        stats.voices_stolen > 0,
        "the test should make voices compete"
    );
    println!(
        "rt_alloc: ok, {} callbacks, no allocations",
        stats.callbacks
    );
    follow_music();
    cue_bar();
    the_mixer_allocates_nothing();
}

/// Music on the audio thread (AUD-08): layers fading as the intensity moves, streamed and resident,
/// segments following each other, changes of state and stingers.
fn follow_music() {
    let (mut audio, mut renderer) = AudioEngine::with_renderer(AudioConfig::default()).unwrap();
    let wave: Vec<f32> = (0..24_000).map(|i| (i as f32 * 0.05).sin() * 0.2).collect();
    audio.load_media("a", &wave, 1, 48_000).unwrap();
    let adpcm = encode_media(MediaCodec::ImaAdpcm, &wave, 1, 48_000).unwrap();
    audio.load_media_streamed("b", adpcm, 0).unwrap();
    let set = r#"(version: 1, name: "rt",
        segments: [(name: "s", tempo: (bpm: 480.0), layers: [
            (media: "a"), (media: "b", level: [(0.2, 0.0), (0.8, 1.0)], fade_in_ms: 30),
        ])],
        states: [(name: "one", segments: ["s"]), (name: "two", segments: ["s"])],
        stingers: [(name: "hit", media: "a", duck_db: 6.0)])"#;
    audio.load_music(&MusicSet::from_ron(set).unwrap()).unwrap();
    let states = ["one", "two"].map(MusicStateId::from_name);
    let mut out = vec![0.0f32; 256 * 2];
    let (mut allocs, mut frees) = (0, 0);
    for i in 0..2000usize {
        let music = audio.music_mut();
        music.set_intensity((i % 100) as f32 / 100.0);
        music.request(states[(i / 60) % 2], Quantise::Beat);
        if i % 90 == 0 {
            music.stinger(StingerId::from_name("hit"));
        }
        audio.update();
        let before = GLOBAL.report();
        renderer.process(&mut out);
        let after = GLOBAL.report();
        allocs += after.allocations - before.allocations;
        frees += after.frees - before.frees;
    }
    assert!(audio.music().state().is_some());
    assert_eq!((allocs, frees), (0, 0), "music allocated or freed");
    println!("rt_alloc: music ok");
}

/// The cue bar on the audio thread: HRTF voices with moving delays, occluded voices, ducked
/// buses and latency markers, still with no allocation in `process`.
fn cue_bar() {
    let config = AudioConfig {
        max_real_voices: 6,
        output: OutputProfile::Headphones,
        mix: MixSettings {
            hrtf: true,
            hrtf_voices: 3,
            competitive: true,
            ..MixSettings::default()
        },
        ..AudioConfig::default()
    };
    let (mut audio, mut renderer) = AudioEngine::with_renderer(config).unwrap();
    audio.load_media("burst", &[0.3; 4800], 2, 48_000).unwrap();
    let mut shot = SoundEvent::simple("shot", "burst", "sfx");
    shot.spatial = SpatialMode::ThreeD { spread_deg: 0.0 };
    shot.priority = VoicePriority::Threat;
    let mut step = SoundEvent::simple("step", "burst", "ambience");
    step.spatial = SpatialMode::ThreeD { spread_deg: 0.0 };
    let bank = SoundBank {
        version: BANK_VERSION,
        name: "cue".into(),
        events: vec![shot, step],
    };
    audio.load_bank(&bank).unwrap();
    let (sfx, ambience) = (
        audio.bus_named("sfx").unwrap(),
        audio.bus_named("ambience").unwrap(),
    );
    audio
        .add_duck(DuckRule {
            trigger: sfx,
            target: ambience,
            depth_db: 9.0,
            attack_ms: 5.0,
            release_ms: 50.0,
        })
        .unwrap();
    audio.set_distance_bands(Some(DistanceBands::default()));
    audio.set_acoustics(Some(Box::new(|ray: &AcousticRay| {
        if ray.to.0.x > 0.0 {
            OcclusionResult {
                transmission: 0.3,
                lowpass_hz: 900.0,
                hits: 1,
            }
        } else {
            OcclusionResult::CLEAR
        }
    })));
    let emitters: Vec<Entity> = (0..4)
        .map(|i| Entity::from_bits((1 << 32) | (10 + i)).unwrap())
        .collect();
    let mut out = vec![0.0f32; 256 * 2];
    let (mut allocs, mut frees) = (0, 0);
    for i in 0..1500u32 {
        for (k, e) in emitters.iter().enumerate() {
            let angle = f64::from(i) * 0.05 + k as f64;
            audio.set_emitter(
                *e,
                EmitterPose::at(WorldPos(DVec3::new(
                    angle.cos() * 8.0,
                    0.0,
                    angle.sin() * 8.0,
                ))),
            );
        }
        if i % 3 == 0 {
            let e = emitters[(i as usize / 3) % emitters.len()];
            audio.post(SoundEventId::from_name("shot"), Some(e), &[]);
        }
        if i % 5 == 0 {
            audio.post(SoundEventId::from_name("step"), Some(emitters[0]), &[]);
        }
        audio.update();
        let before = GLOBAL.report();
        renderer.process(&mut out);
        let after = GLOBAL.report();
        allocs += after.allocations - before.allocations;
        frees += after.frees - before.frees;
    }
    audio.update();
    let stats = audio.stats();
    assert_eq!(
        (allocs, frees),
        (0, 0),
        "the cue bar allocated or freed in process"
    );
    assert!(stats.occlusion_rays > 0 && audio.latency_marker().count > 0);
    println!(
        "rt_alloc: cue bar ok, {} HRTF voices at the end, {} occlusion rays, {} markers",
        stats.hrtf_voices,
        stats.occlusion_rays,
        audio.latency_marker().count
    );
}

/// Bus echoes (AUD-24): an echo on the music bus, changed, grown, turned off and on again while
/// music plays, so delay lines are sent to the audio thread and replaced ones come back. The
/// audio thread still neither allocates nor frees.
fn the_mixer_allocates_nothing() {
    let (mut audio, mut renderer) = AudioEngine::with_renderer(AudioConfig::default()).unwrap();
    let wave: Vec<f32> = (0..9600).map(|i| (i as f32 * 0.05).sin() * 0.2).collect();
    let tone = audio.load_media("tone", &wave, 1, 48_000).unwrap();
    let music = audio.bus_named("music").unwrap();
    let master = audio.master();
    audio.play_media(tone, music, 0.5, true).unwrap();
    let mut out = vec![0.0f32; 256 * 2];
    let (mut allocs, mut frees) = (0, 0);
    for i in 0..1500u32 {
        if i % 10 == 0 {
            // Delays from 50 ms up to 1.95 s, so the line is grown again and again.
            let k = (i / 10) % 40;
            let echo = (k % 7 != 6).then_some(Echo {
                delay_s: 0.05 * (k + 1) as f32,
                feedback: 0.35,
                lowpass_hz: 2_200.0,
                wet: 0.5,
            });
            audio.set_bus_echo(music, echo).unwrap();
        }
        if i % 75 == 0 {
            // The master's echo changes too, with no new line when it shrinks.
            let echo = Echo {
                delay_s: 0.3 - 0.001 * (i % 100) as f32,
                feedback: 0.35,
                lowpass_hz: 2_200.0,
                wet: 0.2,
            };
            audio.set_bus_echo(master, Some(echo)).unwrap();
        }
        audio.update();
        let before = GLOBAL.report();
        renderer.process(&mut out);
        let after = GLOBAL.report();
        allocs += after.allocations - before.allocations;
        frees += after.frees - before.frees;
    }
    assert_eq!(
        (allocs, frees),
        (0, 0),
        "an echo allocated or freed in process"
    );
    assert!(out.iter().any(|s| s.abs() > 1e-3), "the music should play");
    println!("rt_alloc: bus echoes ok");
}
