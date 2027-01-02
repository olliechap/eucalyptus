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

// ---------------------------------------------------------------- the cue bar

fn headphones(hrtf_voices: u16) -> AudioEngine {
    let config = AudioConfig {
        output: OutputProfile::Headphones,
        mix: MixSettings {
            hrtf: true,
            hrtf_voices,
            ..MixSettings::default()
        },
        ..AudioConfig::default()
    };
    AudioEngine::new(config).unwrap()
}

fn first_loud(out: &[f32], channel: usize) -> Option<usize> {
    out.chunks(2).position(|f| f[channel].abs() > 1e-3)
}

#[test]
fn hrtf_delays_the_far_ear_within_its_voice_budget() {
    let mut audio = headphones(1);
    audio.load_media("tone", &[0.5; 48_000], 1, 48_000).unwrap();
    let mut threat = spatial("threat", "tone");
    threat.priority = VoicePriority::Threat;
    audio
        .load_bank(&bank(vec![spatial("src", "tone"), threat]))
        .unwrap();
    let (right, left) = (ent(10), ent(11));
    audio.set_emitter(right, at(2.0, 0.0, 0.0));
    audio.set_emitter(left, at(-2.0, 0.0, 0.0));
    audio.post(SoundEventId::from_name("src"), Some(right), &[]);
    let out = audio.mix(256);
    let (l, r) = (first_loud(&out, 0).unwrap(), first_loud(&out, 1).unwrap());
    assert_eq!(r, 0, "the near ear hears it at once");
    assert!(
        (30..=33).contains(&l),
        "the far ear about 31 frames later: {l}"
    );
    let later = audio.mix(512);
    assert!(
        level(&later, 1) > 1.5 * level(&later, 0),
        "louder on the right"
    );
    assert_eq!(audio.stats().hrtf_voices, 1);
    // A threat cue takes the one HRTF voice; the other goes back to panning.
    audio.post(SoundEventId::from_name("threat"), Some(left), &[]);
    audio.mix(256);
    assert_eq!(audio.stats().hrtf_voices, 1);
    // Off: plain panning, both ears at once.
    let mut plain = headless();
    plain.load_media("tone", &[0.5; 4800], 1, 48_000).unwrap();
    plain
        .load_bank(&bank(vec![spatial("src", "tone")]))
        .unwrap();
    plain.set_emitter(right, at(2.0, 0.0, -2.0));
    plain.post(SoundEventId::from_name("src"), Some(right), &[]);
    let out = plain.mix(64);
    assert_eq!(first_loud(&out, 0), first_loud(&out, 1));
    assert_eq!(plain.stats().hrtf_voices, 0);
}

#[test]
fn occlusion_from_a_raycast_callback_dims_and_darkens() {
    let mut audio = headless();
    audio.load_media("tone", &[0.5; 96_000], 1, 48_000).unwrap();
    audio
        .load_bank(&bank(vec![spatial("src", "tone")]))
        .unwrap();
    let e = ent(12);
    audio.set_emitter(e, at(0.0, 0.0, -2.0));
    audio.post(SoundEventId::from_name("src"), Some(e), &[]);
    audio.mix(1024);
    let open = level(&audio.mix(256), 0);
    // A wall across every ray: a quarter gets through, under 1 kHz.
    let cast = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let counter = cast.clone();
    audio.set_acoustics(Some(Box::new(move |_ray: &AcousticRay| {
        counter.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        OcclusionResult {
            transmission: 0.25,
            lowpass_hz: 1_000.0,
            hits: 1,
        }
    })));
    for _ in 0..20 {
        audio.mix(512);
    }
    let occ = audio.occlusion(e).unwrap();
    assert!((occ.transmission - 0.25).abs() < 0.01, "{occ:?}");
    let blocked = level(&audio.mix(256), 0);
    assert!(blocked < open * 0.3, "{blocked} vs {open}");
    let rays = cast.load(std::sync::atomic::Ordering::Relaxed);
    // 20 x 512 frames is about 0.21 s: 30 Hz casts about 7 times, 5 rays each.
    assert!(
        rays.is_multiple_of(5) && (25..=45).contains(&rays),
        "{rays} rays"
    );
    assert_eq!(audio.stats().occlusion_rays, u64::from(rays));
}

#[test]
fn distance_bands_pick_the_sample_for_the_range() {
    let mut audio = headless();
    audio.load_media("near", &[0.8; 48_000], 1, 48_000).unwrap();
    audio.load_media("far", &[0.1; 48_000], 1, 48_000).unwrap();
    let mut shot = spatial("shot", "near");
    shot.attenuation = AttenuationCurve {
        min_m: 1000.0,
        max_m: 2000.0,
        shape: AttenuationShape::Inverse { rolloff: 1.0 },
        air_absorption: false,
    };
    let sample = |media: &str| ContainerNode::Sample {
        media: media.into(),
        volume_db: 0.0,
        pitch_semitones: 0.0,
        looping: true,
    };
    shot.root = ContainerNode::Switch {
        group: "distance_band".into(),
        cases: vec![
            ("near".into(), sample("near")),
            ("far".into(), sample("far")),
        ],
        default: None,
    };
    audio.load_bank(&bank(vec![shot])).unwrap();
    audio.set_distance_bands(Some(DistanceBands::default()));
    audio.mix_settings();
    let (close, distant) = (ent(13), ent(14));
    audio.set_emitter(close, at(0.0, 0.0, -10.0));
    audio.set_emitter(distant, at(0.0, 0.0, -200.0));
    let mut settings = audio.mix_settings().clone();
    settings.speed_of_sound_cap_ms = 0;
    audio.set_mix_settings(settings);
    let id = SoundEventId::from_name("shot");
    let a = audio.post(id, Some(close), &[]);
    let near_level = level(&audio.mix(256), 0);
    audio.stop(a, 0);
    audio.mix(64);
    audio.post(id, Some(distant), &[]);
    let far_level = level(&audio.mix(256), 0);
    assert!(near_level > 4.0 * far_level, "{near_level} {far_level}");
}

#[test]
fn ducking_is_capped_at_3_db_in_a_competitive_mix() {
    let mut audio = headless();
    audio.load_media("tone", &[0.5; 96_000], 1, 48_000).unwrap();
    let music = audio.bus_named("music").unwrap();
    let sfx = audio.bus_named("sfx").unwrap();
    audio
        .add_duck(DuckRule {
            trigger: sfx,
            target: music,
            depth_db: 9.0,
            attack_ms: 10.0,
            release_ms: 100.0,
        })
        .unwrap();
    let bed = audio.load_media("bed", &[0.5; 96_000], 1, 48_000).unwrap();
    audio.play_media(bed, music, 1.0, true).unwrap();
    audio.mix(1024);
    let before = level(&audio.mix(256), 0);
    let tone = audio.media_named("tone").unwrap();
    let shot = audio.play_media(tone, sfx, 0.0, true).unwrap();
    for _ in 0..16 {
        audio.mix(256);
    }
    assert!((audio.duck_db(music) - 9.0).abs() < 1e-3);
    let ducked = level(&audio.mix(256), 0);
    assert!(
        (20.0 * (ducked / before).log10() + 9.0).abs() < 0.3,
        "{before} -> {ducked}"
    );
    let mut competitive = audio.mix_settings().clone();
    competitive.competitive = true;
    audio.set_mix_settings(competitive);
    audio.mix(256);
    audio.mix(256);
    assert_eq!(audio.duck_db(music), 3.0);
    let capped = level(&audio.mix(256), 0);
    assert!(
        (20.0 * (capped / before).log10() + 3.0).abs() < 0.3,
        "{before} -> {capped}"
    );
    audio.stop(shot, 0);
    for _ in 0..40 {
        audio.mix(256);
    }
    assert!(audio.duck_db(music) < 1e-3, "released");
}

#[test]
fn the_latency_marker_measures_post_to_device() {
    let mut audio = headless();
    audio.load_media("tick", &[0.5; 4800], 1, 48_000).unwrap();
    audio
        .load_bank(&bank(vec![looping("tick", "tick", "sfx")]))
        .unwrap();
    assert_eq!(audio.latency_marker().count, 0);
    audio.post(SoundEventId::from_name("tick"), None, &[]);
    audio.mix(256);
    audio.mix(256);
    let m = audio.latency_marker();
    assert_eq!(m.count, 1);
    // One 256-frame buffer is 5.3 ms; the rest is this thread's own time.
    assert!(m.last_ms >= 5.3 && m.last_ms < LATENCY_BUDGET_MS, "{m:?}");
    assert!(m.within_budget());
}

#[test]
fn far_events_start_late_by_the_speed_of_sound() {
    let mut audio = headless();
    audio.load_media("tone", &[0.5; 48_000], 1, 48_000).unwrap();
    let mut far = spatial("far", "tone");
    far.attenuation = AttenuationCurve {
        min_m: 1000.0,
        max_m: 2000.0,
        shape: AttenuationShape::Inverse { rolloff: 1.0 },
        air_absorption: false,
    };
    audio.load_bank(&bank(vec![far])).unwrap();
    let e = ent(15);
    audio.set_emitter(e, at(0.0, 0.0, -68.6));
    audio.post(SoundEventId::from_name("far"), Some(e), &[]);
    let out = audio.mix(12_000);
    let onset = first_loud(&out, 0).unwrap();
    assert!(
        (9_500..=9_700).contains(&onset),
        "200 ms at 48 kHz: {onset}"
    );
    let s = MixSettings::from_settings(|k| match k {
        "snd.speed_of_sound_cap_ms" => Some(SettingValue::Int(0)),
        "snd.hrtf" => Some(SettingValue::Bool(true)),
        "snd.hrtf_voices" => Some(SettingValue::Int(500)),
        "snd.competitive_mix" => Some(SettingValue::Bool(true)),
        "snd.occlusion_rate_hz" => Some(SettingValue::Int(1)),
        _ => None,
    });
    assert_eq!(
        (
            s.speed_of_sound_cap_ms,
            s.hrtf,
            s.hrtf_voices,
            s.competitive,
            s.occlusion_rate_hz
        ),
        (0, true, 256, true, 5)
    );
}

#[test]
fn code_made_media_plays_as_a_placed_event_under_an_overhead_listener() {
    // A sound made in code (no file), loaded under a name and named by a bank event, so it
    // gets the event's spatial settings, variation and limits (AUD-13).
    let mut audio = headless();
    let pcm: Vec<f32> = (0..9600)
        .map(|i| if (i / 40) % 2 == 0 { 0.5 } else { -0.5 })
        .collect();
    audio.load_media("groan", &pcm, 1, 48_000).unwrap();
    let mut event = spatial("groan", "groan");
    event.root = ContainerNode::Random {
        children: vec![ContainerNode::Sample {
            media: "groan".into(),
            volume_db: 0.0,
            pitch_semitones: 0.0,
            looping: true,
        }],
        avoid_repeat: false,
        volume_jitter_db: 0.0,
        pitch_jitter_semitones: 2.0,
    };
    audio.load_bank(&bank(vec![event])).unwrap();
    // A top-down game: x right on the screen, y up it, z out of the ground.
    audio.set_listener(ListenerPose::overhead(
        WorldPos(DVec3::new(0.0, 0.0, 0.0)),
        euc_math::Vec3::new(0.0, 1.0, 0.0),
    ));
    let e = ent(9);
    let id = SoundEventId::from_name("groan");
    let mut sides = Vec::new();
    for x in [4.0, -4.0, 12.0] {
        audio.set_emitter(e, at(x, 0.0, 0.0));
        let instance = audio.post(id, Some(e), &[]);
        assert!(!instance.is_none());
        audio.mix(1024);
        let out = audio.mix(512);
        sides.push((level(&out, 0), level(&out, 1)));
        audio.stop(instance, 0);
        audio.mix(512);
    }
    let [(l_right, r_right), (l_left, r_left), (l_far, r_far)] = sides[..] else {
        unreachable!()
    };
    assert!(r_right > 4.0 * l_right, "{sides:?}");
    assert!(l_left > 4.0 * r_left, "{sides:?}");
    assert!(r_far < r_right * 0.5 && l_far < 1e-3, "{sides:?}");
    // Up the screen is straight ahead of the listener's ears: centred.
    let pose = ListenerPose::overhead(WorldPos::ORIGIN, euc_math::Vec3::new(0.0, 1.0, 0.0));
    let local = pose.to_local(euc_math::Vec3::new(0.0, 5.0, 0.0));
    assert!(local.x.abs() < 1e-5 && local.y > 4.9, "{local:?}");
    let right = pose.to_local(euc_math::Vec3::new(5.0, 0.0, 0.0));
    assert!(right.x > 4.9, "{right:?}");
}

/// AUD-16: a round over the 0.40 ms hard limit halves the next round's rays, never below one
/// emitter's five; a round within the 0.20 ms target doubles them back to 64.
#[test]
fn the_ray_budget_halves_and_recovers() {
    use crate::engine::{RayBudget, OCCLUSION_RAY_BUDGET};
    let mut budget = RayBudget::default();
    assert_eq!(
        (budget.rays(), budget.emitters()),
        (OCCLUSION_RAY_BUDGET, 12)
    );
    let mut seen = Vec::new();
    for _ in 0..5 {
        budget.after_job(0.5e-3);
        seen.push(budget.rays());
    }
    assert_eq!(seen, [32, 16, 8, 5, 5]);
    assert_eq!(budget.emitters(), 1);
    // Between the target and the hard limit nothing changes.
    budget.after_job(0.3e-3);
    assert_eq!(budget.rays(), 5);
    let mut seen = Vec::new();
    for _ in 0..5 {
        budget.after_job(0.1e-3);
        seen.push(budget.rays());
    }
    assert_eq!(seen, [10, 20, 40, 64, 64]);
}

/// Thirty playing 3D emitters, each cast to by an acoustics callback that records who it saw,
/// with occlusion rounds timed by `timer`. The first round is cast on the first mix.
fn thirty_emitters(
    timer: OcclusionTimer,
) -> (
    AudioEngine,
    std::sync::Arc<std::sync::Mutex<std::collections::BTreeSet<u64>>>,
) {
    let mut audio = headless();
    audio
        .load_media("tone", &[0.5; 480_000], 1, 48_000)
        .unwrap();
    audio
        .load_bank(&bank(vec![spatial("src", "tone")]))
        .unwrap();
    let emitters: Vec<Entity> = (0..30).map(|i| ent(100 + i)).collect();
    for (i, e) in emitters.iter().enumerate() {
        audio.set_emitter(*e, at(i as f64, 0.0, -2.0));
        audio.post(SoundEventId::from_name("src"), Some(*e), &[]);
    }
    let cast = std::sync::Arc::new(std::sync::Mutex::new(std::collections::BTreeSet::new()));
    let seen = cast.clone();
    audio.set_acoustics(Some(Box::new(move |ray: &AcousticRay| {
        if let Some(e) = ray.emitter {
            seen.lock().unwrap().insert(e.to_bits());
        }
        OcclusionResult::CLEAR
    })));
    audio.set_occlusion_timer(Some(timer));
    let playing = {
        audio.mix(16);
        audio.stats().real_voices + audio.stats().virtual_voices
    };
    assert_eq!(playing, 30, "{playing} voices");
    (audio, cast)
}

/// The rays the next occlusion round casts. A 30 Hz round is due every 1,600 frames at 48 kHz.
fn next_round(audio: &mut AudioEngine) -> u64 {
    let before = audio.stats().occlusion_rays;
    for _ in 0..3 {
        audio.mix(1_600);
        let cast = audio.stats().occlusion_rays - before;
        if cast > 0 {
            return cast;
        }
    }
    panic!("no occlusion round in 4,800 frames");
}

/// The rays the first round cast and each of the next `n` after it.
fn rounds_cast(audio: &mut AudioEngine, first: u64, n: usize) -> Vec<u64> {
    std::iter::once(first)
        .chain((0..n).map(|_| next_round(audio)))
        .collect()
}

/// AUD-16: with more emitters than the budget holds, each round casts twelve emitters' 60
/// rays, inside the 64-ray budget, and the round robin reaches all thirty in exactly three
/// rounds. A timer that never moves keeps the full budget, so this does not depend on the
/// machine.
#[test]
fn occlusion_rounds_stay_in_the_budget_and_take_turns() {
    let (mut audio, cast) = thirty_emitters(Box::new(|| 0.0));
    let mut seen = vec![(audio.stats().occlusion_rays, cast.lock().unwrap().len())];
    for _ in 0..2 {
        let rays = next_round(&mut audio);
        seen.push((rays, cast.lock().unwrap().len()));
    }
    assert_eq!(seen, [(60, 12), (60, 24), (60, 30)]);
    assert_eq!(audio.stats().occlusion_ray_budget, 64);
}

/// AUD-16 at the engine: rounds that take longer than the hard limit halve the next round's
/// rays down to one emitter's, and rounds within the target double them back to the budget.
#[test]
fn a_slow_round_halves_the_ray_budget_and_a_fast_one_restores_it() {
    use std::sync::atomic::{AtomicU64, Ordering};
    // Each call to the timer moves it on by `step` microseconds: a millisecond a round, over
    // the 0.4 ms hard limit.
    let step = std::sync::Arc::new(AtomicU64::new(1_000));
    let (now, by) = (std::sync::Arc::new(AtomicU64::new(0)), step.clone());
    let (mut audio, _) = thirty_emitters(Box::new(move || {
        let t = now.fetch_add(by.load(Ordering::Relaxed), Ordering::Relaxed);
        t as f64 * 1e-6
    }));
    const { assert!(1e-3 > OCCLUSION_HARD_LIMIT_S) };
    let first = audio.stats().occlusion_rays;
    assert_eq!(rounds_cast(&mut audio, first, 4), [60, 30, 15, 5, 5]);
    assert_eq!(audio.stats().occlusion_ray_budget, 5);
    // Free rounds, within the 0.2 ms target.
    step.store(0, Ordering::Relaxed);
    let first = next_round(&mut audio);
    assert_eq!(rounds_cast(&mut audio, first, 5), [5, 10, 20, 40, 60, 60]);
    assert_eq!(audio.stats().occlusion_ray_budget, 64);
}

// ---------------------------------------------------------------- outputs that wait (AUD-19)

/// A stand-in for the system's output devices: what it lists now, how often a stream started,
/// the feed the last stream pulls from, and whether opening fails.
#[derive(Clone, Default)]
struct FakeOutput(std::sync::Arc<std::sync::Mutex<FakeState>>);

#[derive(Default)]
struct FakeState {
    /// Speakers and sample rate; `None` when nothing is plugged in.
    device: Option<(u16, u32)>,
    opened: usize,
    feed: Option<crate::OutputFeed>,
    fail: bool,
    paused: bool,
    /// The threads that looked for a device or closed one.
    used_on: Vec<std::thread::ThreadId>,
}

struct FakeStream(FakeOutput);

/// Updates `audio` as a game does each frame until `ready`, for a search on another thread.
fn update_until(audio: &mut AudioEngine, what: &str, ready: impl Fn(&AudioEngine) -> bool) {
    let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
    loop {
        audio.update();
        if ready(audio) {
            return;
        }
        assert!(std::time::Instant::now() < until, "{what}");
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
}

impl FakeOutput {
    fn with(channels: u16, rate: u32) -> Self {
        let fake = Self::default();
        fake.state().device = Some((channels, rate));
        fake
    }

    fn state(&self) -> std::sync::MutexGuard<'_, FakeState> {
        self.0.lock().unwrap()
    }

    fn opened(&self) -> usize {
        self.state().opened
    }

    /// Renders `frames` frames on the device's side, at its own channel count.
    fn render(&self, frames: usize) -> Vec<f32> {
        let mut state = self.state();
        let mut out = vec![0.0; frames * usize::from(state.device.unwrap().0)];
        state
            .feed
            .as_mut()
            .expect("a stream plays")
            .process(&mut out);
        out
    }

    /// The device goes away, and `next` is what the system has now.
    fn unplug(&self, next: Option<(u16, u32)>) {
        let mut state = self.state();
        state.device = next;
        state.feed.as_ref().expect("a stream plays").lost().set();
    }
}

impl crate::OutputHost for FakeOutput {
    fn find(&mut self, _: &AudioConfig) -> Result<OutputInfo, AudioError> {
        let mut state = self.state();
        state.used_on.push(std::thread::current().id());
        let (channels, sample_rate) = state.device.ok_or(AudioError::NoDevice)?;
        Ok(OutputInfo {
            device: format!("{channels} speakers"),
            sample_rate,
            channels,
            buffer_frames: None,
        })
    }

    fn start(
        &mut self,
        feed: crate::OutputFeed,
    ) -> Result<Box<dyn crate::OutputStream>, AudioError> {
        let mut state = self.state();
        if state.fail {
            return Err(AudioError::Device("the page refused the context".into()));
        }
        state.opened += 1;
        state.feed = Some(feed);
        Ok(Box::new(FakeStream(self.clone())))
    }
}

impl crate::OutputStream for FakeStream {
    fn set_paused(&self, paused: bool) -> Result<(), AudioError> {
        if self.0.state().device.is_none() {
            return Err(AudioError::Device("it has gone".into()));
        }
        self.0.state().paused = paused;
        Ok(())
    }
}

impl Drop for FakeStream {
    fn drop(&mut self) {
        let mut state = self.0.state();
        state.used_on.push(std::thread::current().id());
        let feed = state.feed.take();
        drop(state);
        drop(feed);
    }
}

/// An engine that holds its output until a gesture, as a browser's does, over a fake output.
fn held() -> (AudioEngine, FakeOutput) {
    let fake = FakeOutput::with(2, 48_000);
    let audio = AudioEngine::hold_host(AudioConfig::default(), fake.clone()).unwrap();
    (audio, fake)
}

/// A steady 0.5 on the left and 0.25 on the right, playing for `seconds` on a device.
fn steady(fake: &FakeOutput, seconds: usize) -> AudioEngine {
    let mut audio = AudioEngine::open_host(AudioConfig::default(), fake.clone()).unwrap();
    let samples = [0.5, 0.25].repeat(48_000 * seconds);
    let id = audio.load_media("steady", &samples, 2, 48_000).unwrap();
    audio.play_media(id, audio.master(), 1.0, false).unwrap();
    audio.update();
    audio
}

#[test]
fn a_device_plays_on_its_own_number_of_speakers() {
    for speakers in [2, 4, 6, 8] {
        let fake = FakeOutput::with(speakers, 48_000);
        let audio = steady(&fake, 1);
        assert!(!audio.mixes_here());
        assert_eq!(audio.output_device().unwrap().channels, speakers);
        assert_eq!(audio.channels(), 2);
        let out = fake.render(100);
        for frame in out.chunks(usize::from(speakers)) {
            assert_eq!(frame[..2], [0.5, 0.25], "{speakers}");
            assert!(frame[2..].iter().all(|s| *s == 0.0));
        }
    }
    let fake = FakeOutput::with(1, 48_000);
    let _audio = steady(&fake, 1);
    assert_eq!(fake.render(3), [0.375; 3]);
}

#[test]
fn a_device_that_goes_away_is_followed_by_the_next_and_the_sound_goes_on() {
    let fake = FakeOutput::with(2, 48_000);
    let mut audio = steady(&fake, 3);
    fake.render(480);
    fake.state().used_on.clear();
    // The headphones come out; the speakers have six channels and another rate.
    fake.unplug(Some((6, 44_100)));
    update_until(&mut audio, "the next device", |a| a.output_device().is_ok());
    assert_eq!(fake.opened(), 2);
    // AUD-32: the game's thread neither closed the old one nor looked.
    let here = std::thread::current().id();
    let used_on = fake.state().used_on.clone();
    assert!(used_on.len() >= 2 && !used_on.contains(&here));
    let info = audio.output_device().unwrap();
    assert_eq!((info.channels, info.sample_rate), (6, 44_100));
    let out = fake.render(441);
    let last = &out[440 * 6..];
    assert!((last[0] - 0.5).abs() < 1e-4 && (last[1] - 0.25).abs() < 1e-4);
    assert_eq!(last[2..], [0.0; 4]);
    // 441 frames at 44 100 Hz are 480 of the mixer's, which renders 256 at a time.
    let mixed = audio.stats().frames_rendered;
    assert!((480 + 480..=480 + 768).contains(&mixed), "{mixed}");
    // Nothing is left to play on: the engine mixes where it is asked, so time goes on.
    audio.set_output_paused(true).unwrap();
    fake.unplug(None);
    // The stream that has just gone refuses, and what the game asked holds all the same.
    assert!(audio.set_output_paused(false).is_err());
    audio.update();
    assert!(audio.output_device().is_err());
    assert!(audio.mixes_here() && audio.looks_for_device());
    update_until(&mut audio, "the old stream closes", |_| {
        fake.state().feed.is_none()
    });
    audio.set_output_paused(true).unwrap();
    assert!(!audio.mixes_here(), "paused, voices hold");
    audio.set_output_paused(false).unwrap();
    assert!(audio.mixes_here());
    assert_eq!(audio.mix(2), [0.5, 0.25, 0.5, 0.25]);
    // Something is plugged in again.
    fake.state().device = Some((2, 48_000));
    update_until(&mut audio, "the third device", |a| {
        a.output_device().is_ok()
    });
    assert_eq!(fake.opened(), 3);
    assert_eq!(fake.render(1), [0.5, 0.25]);
}

#[test]
fn a_game_that_starts_without_an_output_plays_on_the_first_that_appears() {
    let fake = FakeOutput::default();
    let config = AudioConfig::default();
    assert!(AudioEngine::open_host(config.clone(), fake.clone()).is_err());
    let mut audio = AudioEngine::wait_for_host(config, fake.clone()).unwrap();
    assert!(audio.mixes_here() && audio.looks_for_device());
    let samples = [0.5, 0.25].repeat(48_000);
    let id = audio.load_media("steady", &samples, 2, 48_000).unwrap();
    audio.play_media(id, audio.master(), 1.0, false).unwrap();
    // Time goes on meanwhile.
    assert_eq!(audio.mix(480)[958..], [0.5, 0.25]);
    fake.state().device = Some((2, 48_000));
    update_until(&mut audio, "the device", |a| a.output_device().is_ok());
    assert!(!audio.mixes_here() && !audio.looks_for_device());
    assert_eq!(fake.render(1), [0.5, 0.25]);
    assert_eq!(audio.stats().frames_rendered, 481);
}

#[test]
fn an_engine_that_looks_for_a_device_closes_at_once() {
    let mut audio = AudioEngine::wait_for_host(AudioConfig::default(), FakeOutput::default());
    let began = std::time::Instant::now();
    audio.as_mut().unwrap().update();
    drop(audio);
    assert!(began.elapsed() < std::time::Duration::from_millis(900));
}

#[test]
fn a_streamed_sound_plays_on_while_the_game_draws_nothing() {
    struct Steady;
    impl crate::SoundSource for Steady {
        fn read(&mut self, out: &mut [f32]) -> usize {
            out.fill(0.5);
            out.len()
        }
        fn seek(&mut self, _: u64) {}
    }
    let fake = FakeOutput::with(2, 48_000);
    let config = AudioConfig {
        stream_buffer_ms: 100,
        ..AudioConfig::default()
    };
    let mut audio = AudioEngine::open_host(config, fake.clone()).unwrap();
    // A level loads on every worker of the job pool meanwhile.
    let jobs = std::sync::Arc::new(euc_kernel::JobSystem::new(1));
    audio.set_job_system(Some(std::sync::Arc::clone(&jobs)));
    let (loaded, loading) = std::sync::mpsc::channel::<()>();
    let level = jobs.spawn(
        euc_kernel::JobDesc {
            name: "a long load",
            priority: euc_kernel::TaskPriority::High,
            tag: euc_memory::MemTag::Audio,
        },
        move || {
            let _ = loading.recv();
        },
    );
    let format = crate::SourceFormat {
        channels: 1,
        sample_rate: 48_000,
        frames: None,
    };
    let id = audio
        .load_sound_source("music", format, || Box::new(Steady))
        .unwrap();
    audio.play_media(id, audio.master(), 1.0, true).unwrap();
    audio.update();
    // Six times what a stream keeps ready. A pass waits for the refill, up to 5 seconds, so a
    // busy computer cannot fail it.
    let feed = audio.first_feed().unwrap();
    for pass in 0..12 {
        // A slow frame every 200 ms, twice what is kept ready.
        if pass % 4 == 3 {
            audio.update();
        }
        let out = fake.render(2_400);
        assert!(out.iter().all(|s| *s != 0.0), "pass {pass}");
        let until = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while feed.lead_frames() < 2_400 && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    assert_eq!(audio.stats().stream_underruns, 0);
    drop(loaded);
    level.wait();
}

#[test]
fn a_held_output_waits_for_a_gesture_then_plays() {
    let (mut audio, output) = held();
    assert!(audio.output_waiting());
    // Before the gesture nothing opens, and the engine mixes on the game thread: the voice
    // plays (into nothing, in a client) and ends.
    audio.play(&[0.25, -0.25], audio.master(), 1.0).unwrap();
    assert_eq!(audio.mix(2), vec![0.25, 0.25, -0.25, -0.25]);
    assert_eq!(audio.mix(1), vec![0.0, 0.0]);
    assert_eq!(output.opened(), 0);
    // The gesture opens the output and hands it the renderer.
    audio.user_gesture().unwrap();
    assert_eq!(output.opened(), 1);
    assert!(!audio.output_waiting());
    assert_eq!(audio.mix_into(&mut [0.0; 4]), Err(AudioError::NotHeadless));
    audio.play(&[0.5, -0.5], audio.master(), 1.0).unwrap();
    audio.update();
    assert_eq!(output.render(2), vec![0.5, 0.5, -0.5, -0.5]);
    // Later gestures open nothing more.
    audio.user_gesture().unwrap();
    assert_eq!(output.opened(), 1);
}

#[test]
fn a_failed_open_keeps_the_output_waiting() {
    let (mut audio, output) = held();
    output.state().fail = true;
    assert!(matches!(audio.user_gesture(), Err(AudioError::Device(_))));
    assert!(audio.output_waiting());
    // The renderer is still the engine's: it mixes as before.
    audio.play(&[0.25], audio.master(), 1.0).unwrap();
    assert_eq!(audio.mix(1), vec![0.25, 0.25]);
    // The next gesture opens it.
    output.state().fail = false;
    audio.user_gesture().unwrap();
    assert_eq!(output.opened(), 1);
    assert!(!audio.output_waiting());
    audio.play(&[0.5], audio.master(), 1.0).unwrap();
    audio.update();
    assert_eq!(output.render(1), vec![0.5, 0.5]);
}

#[test]
fn user_gesture_without_a_held_output_does_nothing() {
    let mut audio = headless();
    assert!(!audio.output_waiting());
    audio.user_gesture().unwrap();
    audio.play(&[0.25], audio.master(), 1.0).unwrap();
    assert_eq!(audio.mix(1), vec![0.25, 0.25]);
    let (mut split, _renderer) = AudioEngine::with_renderer(AudioConfig::default()).unwrap();
    split.user_gesture().unwrap();
    assert!(!split.output_waiting());
}

// ---------------------------------------------------------------- bus echo (AUD-24)

/// The left channel of `frames` frames after one sample on `bus`, scaled so the sample is 1.
/// The sample is played at half scale, under the master limiter's ceiling.
fn impulse_response(audio: &mut AudioEngine, bus: BusId, frames: usize) -> Vec<f32> {
    audio.play(&[0.5], bus, 1.0).unwrap();
    audio
        .mix(frames)
        .iter()
        .step_by(2)
        .map(|s| s * 2.0)
        .collect()
}

fn echo(delay_s: f32, feedback: f32, lowpass_hz: f32, wet: f32) -> Echo {
    Echo {
        delay_s,
        feedback,
        lowpass_hz,
        wet,
    }
}

#[test]
fn an_impulse_repeats_at_the_delay_and_decays_by_the_feedback() {
    let mut audio = headless();
    let bus = audio.add_named_bus("space", None, 0.0).unwrap();
    // 10 ms at 48 kHz is 480 frames; a cutoff above the Nyquist limit leaves the loop open.
    audio
        .set_bus_echo(bus, Some(echo(0.01, 0.5, 30_000.0, 0.6)))
        .unwrap();
    let left = impulse_response(&mut audio, bus, 2400);
    for (i, s) in left.iter().enumerate() {
        let want = match i {
            0 => 1.0,
            i if i % 480 == 0 => 0.6 * 0.5f32.powi(i as i32 / 480 - 1),
            _ => 0.0,
        };
        assert!((s - want).abs() < 1e-5, "frame {i}: {s}, want {want}");
    }
    // The bus reports the echo it has.
    assert_eq!(audio.buses()[bus.0 as usize].echo.unwrap().feedback, 0.5);
}

#[test]
fn the_loop_darkens_each_repeat() {
    let mut audio = headless();
    let bus = audio.add_named_bus("space", None, 0.0).unwrap();
    audio
        .set_bus_echo(bus, Some(echo(0.01, 0.5, 2_000.0, 1.0)))
        .unwrap();
    let left = impulse_response(&mut audio, bus, 480 * 5);
    // Each repeat goes through the low-pass once more: its level (the sum, the low-pass's gain at
    // DC is 1) falls by the feedback, and its share of high frequencies falls too.
    let mut last_brightness = f32::INFINITY;
    for k in 1..4 {
        let repeat = &left[480 * k..480 * (k + 1)];
        let level: f32 = repeat.iter().sum();
        let want = 0.5f32.powi(k as i32 - 1);
        assert!((level - want).abs() < 0.01 * want, "repeat {k}: {level}");
        let energy: f32 = repeat.iter().map(|s| s * s).sum();
        let edges: f32 = repeat.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum();
        let brightness = edges / energy;
        assert!(
            brightness < last_brightness,
            "repeat {k} is not darker: {brightness} after {last_brightness}"
        );
        last_brightness = brightness;
    }
}

#[test]
fn no_echo_is_bit_identical() {
    let noise: Vec<f32> = (0..4000u32)
        .map(|i| ((i.wrapping_mul(2_654_435_761) >> 16) as f32 / 65_536.0 - 0.5) * 0.4)
        .collect();
    let render = |setup: &dyn Fn(&mut AudioEngine, BusId)| {
        let mut audio = headless();
        let sfx = audio.bus_named("sfx").unwrap();
        // A bus low-pass too, so the split passes over the bus are covered.
        let param = ParamId::from_name("cutoff");
        audio
            .bind_bus_param(sfx, param, ParamTarget::LowpassHz, &[[0.0, 3_000.0]])
            .unwrap();
        setup(&mut audio, sfx);
        audio.play(&noise, sfx, 0.7).unwrap();
        audio.mix(6000)
    };
    let plain = render(&|_, _| {});
    // An echo taken off again.
    let removed = render(&|audio, sfx| {
        audio
            .set_bus_echo(sfx, Some(echo(0.05, 0.6, 2_000.0, 0.5)))
            .unwrap();
        audio.mix(64);
        audio.set_bus_echo(sfx, None).unwrap();
    });
    // An echo on a bus where nothing plays.
    let elsewhere = render(&|audio, _| {
        let ui = audio.bus_named("ui").unwrap();
        audio
            .set_bus_echo(ui, Some(echo(0.05, 0.6, 2_000.0, 0.5)))
            .unwrap();
    });
    assert!(plain.iter().any(|s| s.abs() > 0.01));
    assert_eq!(plain, removed);
    assert_eq!(plain, elsewhere);
}

#[test]
fn an_echo_is_clamped_regrown_and_refused_when_not_finite() {
    let mut audio = headless();
    let bus = audio.add_named_bus("space", None, 0.0).unwrap();
    audio
        .set_bus_echo(bus, Some(echo(5.0, 1.5, 2_000.0, 2.0)))
        .unwrap();
    let set = audio.buses()[bus.0 as usize].echo.unwrap();
    assert_eq!(
        (set.delay_s, set.feedback, set.wet),
        (MAX_ECHO_DELAY_S, MAX_ECHO_FEEDBACK, 1.0)
    );
    assert!(audio
        .set_bus_echo(bus, Some(echo(f32::NAN, 0.5, 2_000.0, 0.5)))
        .is_err());
    assert!(audio
        .set_bus_echo(BusId(99), Some(echo(0.1, 0.5, 2_000.0, 0.5)))
        .is_err());
    // A short line, then a longer delay: the line is replaced and the repeat moves.
    audio
        .set_bus_echo(bus, Some(echo(0.005, 0.5, 30_000.0, 1.0)))
        .unwrap();
    audio.mix(64);
    audio
        .set_bus_echo(bus, Some(echo(0.02, 0.5, 30_000.0, 1.0)))
        .unwrap();
    let left = impulse_response(&mut audio, bus, 1000);
    assert!(left[240].abs() < 1e-6, "{}", left[240]);
    assert!((left[960] - 1.0).abs() < 1e-5, "{}", left[960]);
}

/// A ramp of `n` mono frames, so a voice's output says where it is in its media.
fn ramp(audio: &mut AudioEngine, n: usize) -> crate::MediaId {
    let samples: Vec<f32> = (0..n).map(|i| i as f32 / n as f32).collect();
    audio.load_media("ramp", &samples, 1, 48_000).unwrap()
}

#[test]
fn a_slowed_bus_plays_its_voices_slower_and_leaves_the_others() {
    let mut audio = headless();
    let id = ramp(&mut audio, 48_000);
    let world = audio.add_bus(None, 0.0).unwrap();
    let steps = audio.add_bus(Some(world), 0.0).unwrap();
    let music = audio.add_bus(None, 0.0).unwrap();
    // The last frame of a tenth of a second on a bus: how far its voice got, in media frames.
    let mut far = |bus: BusId, speed: f32| {
        audio.set_bus_speed(world, speed).unwrap();
        let voice = audio.play_media(id, bus, 1.0, false).unwrap();
        audio.update();
        let out = audio.mix(4_800);
        audio.stop(voice, 0);
        audio.mix(480);
        out[out.len() - 2] * 48_000.0
    };
    assert!((far(steps, 1.0) - 4_800.0).abs() < 20.0);
    assert!((far(steps, 0.5) - 2_400.0).abs() < 20.0, "under the bus");
    assert!((far(world, 0.25) - 1_200.0).abs() < 20.0);
    assert!((far(music, 0.25) - 4_800.0).abs() < 20.0, "another bus");
    // Out of range and not a number are made safe.
    audio.set_bus_speed(world, 0.001).unwrap();
    assert_eq!(
        audio.buses()[world.0 as usize].speed,
        *crate::BUS_SPEED_RANGE.start()
    );
    audio.set_bus_speed(world, f32::NAN).unwrap();
    assert_eq!(audio.buses()[world.0 as usize].speed, 1.0);
    assert!(audio.set_bus_speed(BusId(999), 1.0).is_err());
}

#[test]
fn a_bus_at_speed_zero_is_silent_and_goes_on_from_where_it_was() {
    let mut audio = headless();
    let id = ramp(&mut audio, 48_000);
    let bus = audio.add_bus(None, 0.0).unwrap();
    let voice = audio.play_media(id, bus, 1.0, false).unwrap();
    audio.update();
    audio.mix(4_800);
    audio.set_bus_speed(bus, 0.0).unwrap();
    audio.update();
    // Longer than the sound: it neither drones nor runs out.
    for _ in 0..12 {
        audio.mix(4_800);
        audio.update();
    }
    let held = audio.mix(480);
    assert!(held.iter().all(|s| s.abs() < 1e-4), "silent while held");
    assert!(audio.is_playing(voice));
    audio.set_bus_speed(bus, 1.0).unwrap();
    audio.update();
    let out = audio.mix(4_800);
    let at = out[out.len() - 2] * 48_000.0;
    // Exact but for the 10 ms fade out as it was held, and the last update's 10 ms before it went
    // on, which counts at the new speed.
    assert!(
        (9_600.0..=10_600.0).contains(&at),
        "went on from there: {at}"
    );
}

#[test]
fn a_slowed_virtual_voice_keeps_slow_time() {
    let mut audio = headless();
    let id = ramp(&mut audio, 4_800);
    let bus = audio.add_bus(None, 0.0).unwrap();
    // Silent, so it stays virtual; a tenth of a second long, so two at half speed.
    let voice = audio.play_media(id, bus, 0.0, false).unwrap();
    audio.set_bus_speed(bus, 0.5).unwrap();
    audio.update();
    audio.mix(7_200);
    audio.update();
    assert!(audio.is_playing(voice));
    audio.mix(4_800);
    audio.update();
    assert!(!audio.is_playing(voice));
}

/// A game's own source: a ramp of 1/1000 a frame, `frames` long.
struct Ramp {
    at: u64,
    frames: u64,
}

impl SoundSource for Ramp {
    fn read(&mut self, out: &mut [f32]) -> usize {
        let n = out.len().min((self.frames - self.at) as usize);
        for s in &mut out[..n] {
            *s = self.at as f32 / 1000.0;
            self.at += 1;
        }
        n
    }

    fn seek(&mut self, frame: u64) {
        self.at = frame.min(self.frames);
    }
}

#[test]
fn a_sound_source_plays_each_voice_from_its_start_loops_and_ends() {
    let mut audio = headless();
    let format = SourceFormat {
        channels: 1,
        sample_rate: 48_000,
        frames: Some(400),
    };
    let id = audio
        .load_sound_source("ramp", format, || Box::new(Ramp { at: 0, frames: 400 }))
        .unwrap();
    assert_eq!(audio.media_named("ramp"), Some(id));
    let left = |mixed: Vec<f32>| mixed.iter().step_by(2).copied().collect::<Vec<f32>>();
    let once = audio.play_media(id, audio.master(), 1.0, false).unwrap();
    let heard = left(audio.mix(600));
    for (i, s) in heard.iter().enumerate() {
        let want = if i < 400 { i as f32 / 1000.0 } else { 0.0 };
        assert!((s - want).abs() < 1e-4, "frame {i}: {s}");
    }
    audio.update();
    assert!(!audio.is_playing(once));
    // A second voice has a source of its own, and a looping one starts over.
    audio.play_media(id, audio.master(), 1.0, true).unwrap();
    let heard = left(audio.mix(600));
    assert!((heard[100] - 0.1).abs() < 1e-4 && (heard[500] - 0.1).abs() < 1e-4);
    // What no source can be is refused.
    let three = SourceFormat {
        channels: 3,
        ..format
    };
    assert!(audio
        .load_sound_source("bad", three, || Box::new(Ramp { at: 0, frames: 1 }))
        .is_err());
}

#[test]
fn a_live_sound_that_is_stopped_while_nothing_comes_ends() {
    let mut audio = AudioEngine::new(AudioConfig::default()).unwrap();
    let (id, live) = audio.load_live_sound("synth", 1, 48_000, 100).unwrap();
    let playing = audio.play_media(id, audio.master(), 1.0, false).unwrap();
    live.push(&[0.5; 480]);
    for _ in 0..5 {
        audio.update();
        audio.mix(480);
    }
    assert!(audio.is_playing(playing), "it waits for more");
    audio.stop(playing, 15);
    for _ in 0..3 {
        audio.update();
        audio.mix(480);
    }
    audio.update();
    assert!(!audio.is_playing(playing));
    assert_eq!(audio.stats().streams, 0);
}

#[test]
fn a_live_sound_plays_what_is_pushed_waits_and_ends_when_closed() {
    let mut audio = headless();
    let (id, live) = audio.load_live_sound("synth", 1, 48_000, 10).unwrap();
    // 10 ms of room: 480 frames, and the rest is refused.
    assert_eq!(live.push(&[0.5; 500]), 480);
    assert_eq!(live.queued(), 480);
    let voice = audio.play_media(id, audio.master(), 1.0, false).unwrap();
    let left = |mixed: Vec<f32>| mixed.iter().step_by(2).copied().collect::<Vec<f32>>();
    let heard = left(audio.mix(960));
    assert!((heard[300] - 0.5).abs() < 1e-4, "{}", heard[300]);
    assert!(heard[700].abs() < 1e-6, "silence while it waits");
    audio.update();
    assert!(audio.is_playing(voice), "waiting is not the end");
    // Pushed later, played later; a sample that is no number is silence.
    assert_eq!(live.push(&[0.25, f32::NAN]), 2);
    live.push(&[0.25; 300]);
    audio.update();
    let heard = left(audio.mix(480));
    assert!(heard.iter().all(|s| s.is_finite()));
    assert!(heard.iter().any(|s| (s - 0.25).abs() < 1e-4));
    live.close();
    assert_eq!(live.push(&[1.0; 4]), 0);
    for _ in 0..4 {
        audio.update();
        audio.mix(480);
    }
    audio.update();
    assert!(!audio.is_playing(voice));
    // One too long for the audio budget is refused before it is made.
    let long = audio.load_live_sound("long", 2, 192_000, u32::MAX);
    assert!(matches!(long, Err(AudioError::BudgetExceeded)));
}

/// A sound of `frames` whose first tenth of a second is 0.5 and the rest silence, as a shot is.
fn shot(audio: &mut AudioEngine, frames: usize) -> crate::MediaId {
    let samples: Vec<f32> = (0..frames)
        .map(|i| if i < 4_800 { 0.5 } else { 0.0 })
        .collect();
    audio.load_media("shot", &samples, 1, 48_000).unwrap()
}

#[test]
fn a_sound_asked_for_early_in_a_slow_frame_starts_at_its_first_sample() {
    // The device plays on while the frame runs: a fifth of a second here, twice the shot.
    let fake = FakeOutput::with(2, 48_000);
    let mut audio = AudioEngine::open_host(AudioConfig::default(), fake.clone()).unwrap();
    let id = shot(&mut audio, 48_000);
    audio.play_media(id, audio.master(), 1.0, false).unwrap();
    fake.render(9_600);
    audio.update();
    let out = fake.render(9_600);
    let heard = out.chunks(2).filter(|f| f[0] > 0.1).count();
    assert!((4_700..=4_900).contains(&heard), "{heard} of 4800 frames");
    // One that ends within the frame is heard whole too.
    let short = audio.load_media("tick", &[0.5; 480], 1, 48_000).unwrap();
    audio.play_media(short, audio.master(), 1.0, false).unwrap();
    fake.render(9_600);
    audio.update();
    let out = fake.render(9_600);
    let heard = out.chunks(2).filter(|f| f[0] > 0.1).count();
    assert!((400..=500).contains(&heard), "{heard} of 480 frames");
}

#[test]
fn a_sound_nobody_hears_still_ends_in_its_own_time() {
    let fake = FakeOutput::with(2, 48_000);
    let mut audio = AudioEngine::open_host(AudioConfig::default(), fake.clone()).unwrap();
    let id = shot(&mut audio, 9_600);
    let voice = audio.play_media(id, audio.master(), 0.0, false).unwrap();
    fake.render(48_000);
    audio.update();
    assert!(audio.is_playing(voice), "it starts now");
    fake.render(9_600);
    audio.update();
    assert!(!audio.is_playing(voice));
}

#[test]
fn a_sound_that_takes_a_voice_waits_at_its_start_while_the_other_fades() {
    let fake = FakeOutput::with(2, 48_000);
    let config = AudioConfig {
        max_real_voices: 1,
        ..AudioConfig::default()
    };
    let mut audio = AudioEngine::open_host(config, fake.clone()).unwrap();
    let quiet = audio
        .load_media("quiet", &[0.2; 480_000], 1, 48_000)
        .unwrap();
    let id = shot(&mut audio, 48_000);
    audio.play_media(quiet, audio.master(), 0.1, false).unwrap();
    audio.update();
    fake.render(4_800);
    audio.play_media(id, audio.master(), 1.0, false).unwrap();
    // The quiet one takes a slow frame to fade out, and the shot has its voice after it.
    let mut heard = 0;
    for _ in 0..4 {
        audio.update();
        let out = fake.render(4_800);
        heard += out.chunks(2).filter(|f| f[0] > 0.1).count();
    }
    assert_eq!(audio.stats().voices_stolen, 1);
    assert!((4_600..=4_900).contains(&heard), "{heard} of 4800 frames");
}
