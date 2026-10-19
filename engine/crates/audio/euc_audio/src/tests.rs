use super::*;

fn headless() -> AudioEngine {
    AudioEngine::new(AudioConfig::default()).unwrap()
}

#[test]
fn playback_follows_bus_volume_and_stop() {
    let mut audio = headless();
    let sfx = audio.add_bus(Some(audio.master()), -6.0206).unwrap();
    let instance = audio.play(&[1.0, 1.0, 1.0, 1.0], sfx, 0.5).unwrap();
    let mixed = audio.mix(2);
    assert_eq!(mixed.len(), 4);
    assert!((mixed[0] - 0.25).abs() < 0.02, "{}", mixed[0]);
    assert!((mixed[1] - 0.25).abs() < 0.02);
    audio.stop(instance, 0);
    let after = audio.mix(2);
    assert!(after.iter().all(|s| s.abs() < 1e-6), "{after:?}");
}

#[test]
fn master_plays_the_buffer() {
    let mut audio = headless();
    audio.play(&[0.25, -0.25], audio.master(), 1.0).unwrap();
    let out = audio.mix(2);
    assert_eq!(out, vec![0.25, 0.25, -0.25, -0.25]);
    assert_eq!(audio.mix(1), vec![0.0, 0.0]);
}

#[test]
fn looped_media_plays_its_intro_once() {
    let mut audio = headless();
    // Mono frames 1, 2 (intro), then 3, 4 looping.
    let id = audio
        .load_media_looped("song", &[0.1, 0.2, 0.3, 0.4], 1, 48_000, 2)
        .unwrap();
    audio.play_media(id, audio.master(), 1.0, true).unwrap();
    let out = audio.mix(8);
    let left: Vec<f32> = out.iter().step_by(2).copied().collect();
    let want = [0.1, 0.2, 0.3, 0.4, 0.3, 0.4, 0.3, 0.4];
    for (got, want) in left.iter().zip(want) {
        assert!((got - want).abs() < 1e-4, "{left:?}");
    }
}

#[test]
fn a_chip_song_loads_as_looping_media() {
    let mut song = ChipSong::new("beep");
    song.events = vec![
        ChipEvent::NoteType {
            speed: 1,
            volume: 15,
            fade: 0,
        },
        ChipEvent::Octave(4),
        ChipEvent::Note {
            pitch: 9,
            length: 6,
        },
        ChipEvent::Loop {
            count: 0,
            target: 2,
        },
    ];
    song.tracks = vec![ChipTrack {
        channel: ChipChannel::Pulse1,
        start: 0,
        tempo: None,
    }];
    let mut audio = headless();
    let (id, loops) = audio.load_chip_song("beep", &song).unwrap();
    assert!(loops);
    audio.play_media(id, audio.master(), 1.0, true).unwrap();
    // Well past the 0.1 s loop body, it still plays.
    audio.mix(48_000);
    let late = audio.mix(4_800);
    let energy: f32 = late.iter().map(|s| s * s).sum();
    assert!(energy > 1.0, "{energy}");
}

#[test]
fn centered_source_pans_evenly() {
    let (left, right) = stereo_gains(0.0, 0.0, 1.0);
    assert!((left - right).abs() < 0.001);
    let (left, right) = stereo_gains(0.0, 2.0, 2.0);
    assert!(right > left);
    let level = spatial_gains([0.0, 0.0, 0.0], [4.0, 0.0, 0.0]);
    let above = spatial_gains([0.0, 0.0, 0.0], [0.0, 4.0, 0.0]);
    assert!(level.0 + level.1 > above.0 + above.1);
    assert!(height_gain(0.0, 0.0) > height_gain(0.0, 8.0));
}

use euc_ecs::Entity;
use euc_math::{DVec3, WorldPos};
use euc_reflect::settings::SettingValue;

fn ent(i: u32) -> Entity {
    Entity::from_bits((1u64 << 32) | u64::from(i)).unwrap()
}

fn at(x: f64, y: f64, z: f64) -> EmitterPose {
    EmitterPose::at(WorldPos(DVec3::new(x, y, z)))
}

fn looping(name: &str, media: &str, bus: &str) -> SoundEvent {
    let mut event = SoundEvent::simple(name, media, bus);
    event.root = ContainerNode::Sample {
        media: media.into(),
        volume_db: 0.0,
        pitch_semitones: 0.0,
        looping: true,
    };
    event
}

fn spatial(name: &str, media: &str) -> SoundEvent {
    let mut event = looping(name, media, "sfx");
    event.spatial = SpatialMode::ThreeD { spread_deg: 0.0 };
    event.attenuation = AttenuationCurve {
        min_m: 1.0,
        max_m: 100.0,
        shape: AttenuationShape::Inverse { rolloff: 1.0 },
        air_absorption: false,
    };
    event
}

fn bank(events: Vec<SoundEvent>) -> SoundBank {
    SoundBank {
        version: BANK_VERSION,
        name: "test".into(),
        events,
    }
}

/// Mean absolute level of one channel of interleaved stereo.
fn level(out: &[f32], channel: usize) -> f32 {
    let frames = out.len() / 2;
    out.chunks(2).map(|f| f[channel].abs()).sum::<f32>() / frames as f32
}

#[test]
fn spatial_gains_follow_position_and_distance() {
    let mut audio = headless();
    audio.load_media("tone", &[0.5; 4800], 1, 48_000).unwrap();
    audio
        .load_bank(&bank(vec![spatial("src", "tone")]))
        .unwrap();
    let e = ent(1);
    audio.set_emitter(e, at(5.0, 0.0, 0.0));
    let id = SoundEventId::from_name("src");
    assert!(!audio.post(id, Some(e), &[]).is_none());
    audio.mix(512);
    let out = audio.mix(64);
    // 1/r at 5 m, panned hard right.
    assert!((level(&out, 1) - 0.1).abs() < 0.005, "{}", level(&out, 1));
    assert!(level(&out, 0) < 0.005);

    // 20 m straight ahead: equal power on both sides.
    audio.set_emitter(e, at(0.0, 0.0, -20.0));
    audio.mix(1024);
    let out = audio.mix(64);
    let expect = 0.5 * 0.05 * std::f32::consts::FRAC_1_SQRT_2;
    assert!((level(&out, 0) - level(&out, 1)).abs() < 1e-3);
    assert!(
        (level(&out, 0) - expect).abs() < 0.002,
        "{}",
        level(&out, 0)
    );

    // Past the curve's max distance it is silent.
    audio.set_emitter(e, at(0.0, 0.0, -200.0));
    audio.mix(2048);
    let out = audio.mix(64);
    assert!(level(&out, 0) < 1e-4 && level(&out, 1) < 1e-4);
}

#[test]
fn listener_turning_moves_the_source() {
    let mut audio = headless();
    audio.load_media("tone", &[0.5; 4800], 1, 48_000).unwrap();
    audio
        .load_bank(&bank(vec![spatial("src", "tone")]))
        .unwrap();
    let e = ent(2);
    audio.set_emitter(e, at(0.0, 0.0, -2.0));
    audio.post(SoundEventId::from_name("src"), Some(e), &[]);
    // Face +x: the source at -z is now on the left.
    audio.set_listener(ListenerPose {
        forward: euc_math::Vec3::new(1.0, 0.0, 0.0),
        ..ListenerPose::default()
    });
    audio.mix(1024);
    let out = audio.mix(64);
    assert!(level(&out, 0) > 4.0 * level(&out, 1));
}

#[test]
fn voice_stealing_keeps_the_most_important() {
    let config = AudioConfig {
        max_real_voices: 2,
        ..AudioConfig::default()
    };
    let mut audio = AudioEngine::new(config).unwrap();
    audio.load_media("quiet", &[0.1; 4800], 1, 48_000).unwrap();
    audio.load_media("loud", &[0.5; 4800], 1, 48_000).unwrap();
    let mut low = looping("low", "quiet", "sfx");
    low.priority = VoicePriority::Low;
    let mut crit = looping("crit", "loud", "sfx");
    crit.priority = VoicePriority::Critical;
    audio.load_bank(&bank(vec![low, crit])).unwrap();
    let low = SoundEventId::from_name("low");
    for _ in 0..3 {
        audio.post(low, None, &[]);
    }
    audio.mix(256);
    let stats = audio.stats();
    assert_eq!((stats.real_voices, stats.virtual_voices), (2, 1));
    assert!((level(&audio.mix(64), 0) - 0.2).abs() < 0.01);

    let crit = audio.post(SoundEventId::from_name("crit"), None, &[]);
    audio.mix(1024);
    audio.mix(1024);
    let stats = audio.stats();
    assert_eq!((stats.real_voices, stats.virtual_voices), (2, 2));
    assert!(stats.voices_stolen >= 1);
    assert!((level(&audio.mix(64), 0) - 0.6).abs() < 0.01);

    // The stolen voice comes back when there is room again.
    audio.stop(crit, 0);
    audio.mix(1024);
    audio.mix(1024);
    assert_eq!(audio.stats().real_voices, 2);
    assert!((level(&audio.mix(64), 0) - 0.2).abs() < 0.01);
}

#[test]
fn instance_limits_refuse_or_steal() {
    let mut audio = headless();
    audio.load_media("tone", &[0.1; 4800], 1, 48_000).unwrap();
    let mut once = looping("once", "tone", "sfx");
    once.limits = InstanceLimits {
        max_instances: 1,
        steal: StealPolicy::Refuse,
        ..InstanceLimits::default()
    };
    audio.load_bank(&bank(vec![once])).unwrap();
    let id = SoundEventId::from_name("once");
    assert!(!audio.post(id, None, &[]).is_none());
    assert!(audio.post(id, None, &[]).is_none());
    assert_eq!(
        audio.try_post(id, None, &[], None),
        Err(AudioError::Limited(id))
    );
    assert_eq!(audio.stats().posts_refused, 2);
}

#[test]
fn parameter_drives_bus_volume_by_height() {
    let mut audio = headless();
    audio.load_media("tone", &[0.5; 4800], 1, 48_000).unwrap();
    audio
        .load_bank(&bank(vec![looping("wind", "tone", "ambience")]))
        .unwrap();
    let ambience = audio.bus_named("ambience").unwrap();
    let height = ParamId::from_name("height");
    audio
        .bind_bus_param(
            ambience,
            height,
            ParamTarget::VolumeDb,
            &[[0.0, -40.0], [100.0, 0.0]],
        )
        .unwrap();
    audio.set_global_param(height, 0.0);
    audio.post(SoundEventId::from_name("wind"), None, &[]);
    audio.mix(512);
    assert!((level(&audio.mix(64), 0) - 0.005).abs() < 0.001);
    audio.set_global_param(height, 50.0);
    audio.mix(1024);
    assert!((level(&audio.mix(64), 0) - 0.05).abs() < 0.002);
    audio.set_global_param(height, 100.0);
    audio.mix(1024);
    assert!((level(&audio.mix(64), 0) - 0.5).abs() < 0.01);
}

#[test]
fn parameter_drives_event_volume() {
    let mut audio = headless();
    audio.load_media("tone", &[0.5; 4800], 1, 48_000).unwrap();
    let mut crowd = looping("crowd", "tone", "sfx");
    crowd.params.push(ParamDesc {
        name: "excitement".into(),
        min: 0.0,
        max: 1.0,
        default: 0.0,
        interp_ms: 0,
    });
    crowd.bindings.push(ParamBinding {
        param: "excitement".into(),
        target: ParamTarget::VolumeDb,
        curve: vec![[0.0, -20.0], [1.0, 0.0]],
    });
    audio.load_bank(&bank(vec![crowd])).unwrap();
    let excitement = ParamId::from_name("excitement");
    let instance = audio.post(SoundEventId::from_name("crowd"), None, &[(excitement, 1.0)]);
    audio.mix(256);
    assert!((level(&audio.mix(64), 0) - 0.5).abs() < 0.01);
    audio.set_param(instance, excitement, 0.0, 0);
    audio.mix(1024);
    assert!((level(&audio.mix(64), 0) - 0.05).abs() < 0.002);
}

fn variation_run(seed: u64) -> Vec<u32> {
    let config = AudioConfig {
        seed,
        ..AudioConfig::default()
    };
    let mut audio = AudioEngine::new(config).unwrap();
    let mut children = Vec::new();
    for (i, name) in ["a", "b", "c"].iter().enumerate() {
        let value = 0.1 * (i + 1) as f32;
        audio.load_media(name, &[value; 64], 1, 48_000).unwrap();
        children.push(ContainerNode::Sample {
            media: (*name).into(),
            volume_db: 0.0,
            pitch_semitones: 0.0,
            looping: false,
        });
    }
    let mut call = SoundEvent::simple("call", "a", "sfx");
    call.root = ContainerNode::Random {
        children,
        avoid_repeat: true,
        volume_jitter_db: 0.0,
        pitch_jitter_semitones: 0.0,
    };
    audio.load_bank(&bank(vec![call])).unwrap();
    let id = SoundEventId::from_name("call");
    (0..30)
        .map(|_| {
            audio.post(id, None, &[]);
            let out = audio.mix(128);
            (out[0] * 10.0).round() as u32
        })
        .collect()
}

#[test]
fn variations_avoid_repeats_and_are_seeded() {
    let picks = variation_run(7);
    assert!(picks.windows(2).all(|w| w[0] != w[1]), "{picks:?}");
    for want in 1..=3 {
        assert!(picks.contains(&want), "{picks:?}");
    }
    assert_eq!(picks, variation_run(7));
}

#[test]
fn post_at_tick_starts_on_the_tick_frame() {
    let mut audio = headless();
    audio.load_media("click", &[0.5; 32], 1, 48_000).unwrap();
    audio
        .load_bank(&bank(vec![SoundEvent::simple("click", "click", "sfx")]))
        .unwrap();
    // 120 Hz ticks at 48 kHz: tick 1 is frame 400.
    audio.post_at_tick(SoundEventId::from_name("click"), None, 1, &[]);
    let out = audio.mix(1024);
    let first = out.iter().position(|s| s.abs() > 0.0).unwrap();
    assert_eq!(first / 2, 400);
}

#[test]
fn bank_needs_its_media_and_buses() {
    let mut audio = headless();
    let missing = audio.load_bank(&bank(vec![SoundEvent::simple("x", "nope", "sfx")]));
    assert!(matches!(missing, Err(AudioError::BankLoad(..))));
    audio.load_media("m", &[0.0; 4], 1, 48_000).unwrap();
    let no_bus = audio.load_bank(&bank(vec![SoundEvent::simple("x", "m", "nowhere")]));
    assert!(matches!(no_bus, Err(AudioError::BankLoad(..))));
    let config = AudioConfig {
        memory_budget_bytes: 16,
        ..AudioConfig::default()
    };
    let mut small = AudioEngine::new(config).unwrap();
    assert_eq!(
        small.load_media("big", &[0.0; 1000], 1, 48_000),
        Err(AudioError::BudgetExceeded)
    );
}

#[test]
fn settings_are_read_and_clamped() {
    let get = |key: &str| match key {
        "snd.max_voices" => Some(SettingValue::Int(5000)),
        "snd.output" => Some(SettingValue::Text("surround_51".into())),
        "snd.mono" => Some(SettingValue::Bool(true)),
        "snd.dynamic_range" => Some(SettingValue::Text("night".into())),
        "snd.sfx_db" => Some(SettingValue::Float(-6.0)),
        "snd.memory_budget_mb" => Some(SettingValue::Int(64)),
        _ => None,
    };
    let config = AudioConfig::from_settings(get);
    assert_eq!(config.max_real_voices, 1024);
    assert_eq!(config.output, OutputProfile::Surround51);
    assert_eq!(config.memory_budget_bytes, 64 * 1024 * 1024);
    assert!(config.mix.mono && config.mix.night && config.mix.mute_unfocused);
    assert_eq!(config.mix.bus_db[2], -6.0);
    let audio = AudioEngine::new(config).unwrap();
    assert_eq!(audio.channels(), 6);
}

#[test]
fn unfocused_window_mutes() {
    let mut audio = headless();
    audio.load_media("tone", &[0.5; 48_000], 1, 48_000).unwrap();
    audio
        .load_bank(&bank(vec![looping("bed", "tone", "music")]))
        .unwrap();
    audio.post(SoundEventId::from_name("bed"), None, &[]);
    audio.mix(256);
    assert!(level(&audio.mix(64), 0) > 0.4);
    audio.set_focused(false);
    audio.mix(4800);
    assert!(level(&audio.mix(64), 0) < 1e-4);
}

#[cfg(feature = "device")]
#[test]
fn device_runs_the_audio_thread_or_skips() {
    let config = AudioConfig {
        output_device: "null".into(),
        ..AudioConfig::default()
    };
    let mut audio = match AudioEngine::open_device(config) {
        Ok(audio) => audio,
        Err(err) => {
            eprintln!("skipping: no output device ({err})");
            return;
        }
    };
    assert!(audio.output_device().is_ok());
    audio.play(&[0.1; 480], audio.master(), 1.0).unwrap();
    for _ in 0..200 {
        audio.update();
        if audio.stats().callbacks > 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert!(audio.stats().callbacks > 0);
    assert_eq!(audio.mix_into(&mut [0.0; 4]), Err(AudioError::NotHeadless));
}
