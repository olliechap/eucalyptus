//! Loops that fade into each other by a parameter (AUD-07): `ContainerNode::Blend`.

use euc_audio::{
    AttenuationCurve, AudioConfig, AudioEngine, AudioError, ContainerNode, EmitterPose, ParamDesc,
    ParamId, SoundBank, SoundEvent, SoundEventId, SpatialMode, VoicePriority, BANK_VERSION,
};
use euc_math::{Rng, StreamId};

const RATE: usize = 48_000;
const RPM: ParamId = ParamId::from_name("rpm");
const LOAD: ParamId = ParamId::from_name("load");
const ENGINE: SoundEventId = SoundEventId::from_name("engine");

fn sample(media: &str) -> ContainerNode {
    ContainerNode::Sample {
        media: media.into(),
        volume_db: 0.0,
        pitch_semitones: 0.0,
        looping: true,
    }
}

fn blend(param: &str, follow_pitch: bool, children: Vec<(f32, ContainerNode)>) -> ContainerNode {
    ContainerNode::Blend {
        param: param.into(),
        children,
        follow_pitch,
    }
}

fn bank(root: ContainerNode) -> SoundBank {
    let param = |name: &str, default| ParamDesc {
        name: name.into(),
        min: 0.0,
        max: 10_000.0,
        default,
        interp_ms: 0,
    };
    let mut event = SoundEvent::simple("engine", "", "sfx");
    event.root = root;
    event.params = vec![param("rpm", 1000.0), param("load", 0.0)];
    SoundBank {
        version: BANK_VERSION,
        name: "test".into(),
        events: vec![event],
    }
}

fn engine() -> AudioEngine {
    AudioEngine::new(AudioConfig::default()).unwrap()
}

/// Left channel, `ms` long, as a game's frames of 10 ms make it.
fn hear(audio: &mut AudioEngine, ms: usize) -> Vec<f32> {
    let mut out = Vec::new();
    for _ in 0..ms / 10 {
        audio.update();
        out.extend(audio.mix(RATE / 100).chunks(2).map(|f| f[0]));
    }
    out
}

fn power(samples: &[f32]) -> f32 {
    samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32
}

/// Rising zero crossings a second.
fn pitch_hz(samples: &[f32]) -> f32 {
    let rises: Vec<f32> = samples
        .windows(2)
        .enumerate()
        .filter(|(_, w)| w[0] < 0.0 && w[1] >= 0.0)
        .map(|(i, w)| i as f32 + w[0] / (w[0] - w[1]))
        .collect();
    let (first, last) = (rises[0], rises[rises.len() - 1]);
    (rises.len() - 1) as f32 * RATE as f32 / (last - first)
}

/// Noise loops of one level, no two alike.
fn noises(audio: &mut AudioEngine, count: usize) -> Vec<(f32, ContainerNode)> {
    (0..count)
        .map(|i| {
            let mut rng = Rng::stream(7, StreamId(i as u64));
            let noise: Vec<f32> = (0..RATE).map(|_| rng.f32() * 0.2 - 0.1).collect();
            let name = format!("n{i}");
            audio.load_media(&name, &noise, 1, RATE as u32).unwrap();
            (1000.0 * (i + 1) as f32, sample(&name))
        })
        .collect()
}

#[test]
fn a_sweep_is_as_loud_all_the_way() {
    let mut audio = engine();
    let loops = noises(&mut audio, 6);
    audio.load_bank(&bank(blend("rpm", false, loops))).unwrap();
    let voice = audio.post(ENGINE, None, &[]);
    let alone = power(&hear(&mut audio, 500));
    for step in 0..=200 {
        // From below the first to beyond the last.
        audio.set_param(voice, RPM, 500.0 + step as f32 * 30.0, 0);
        hear(&mut audio, 20);
        let now = power(&hear(&mut audio, 100));
        let db = 10.0 * (now / alone).log10();
        assert!(db.abs() < 1.0, "{db} dB at step {step}");
    }
}

#[test]
fn a_loop_follows_in_pitch_between_a_half_and_twice() {
    let mut audio = engine();
    let tone: Vec<f32> = (0..RATE)
        .map(|i| (i as f32 * std::f32::consts::TAU * 100.0 / RATE as f32).sin() * 0.3)
        .collect();
    audio.load_media("tone", &tone, 1, RATE as u32).unwrap();
    let one = vec![(3000.0, sample("tone"))];
    audio.load_bank(&bank(blend("rpm", true, one))).unwrap();
    let voice = audio.post(ENGINE, None, &[]);
    for (rpm, want) in [
        (3000.0, 100.0),
        (1500.0, 50.0),
        (3300.0, 110.0),
        (6000.0, 200.0),
        (900.0, 50.0),
        (9000.0, 200.0),
    ] {
        audio.set_param(voice, RPM, rpm, 0);
        hear(&mut audio, 50);
        let hz = pitch_hz(&hear(&mut audio, 500));
        assert!((hz / want - 1.0).abs() < 0.005, "{hz} Hz at {rpm}");
    }
}

/// Twelve loops, whatever the event's priority: heard are two, or four for load over rpm.
#[test]
fn only_what_is_heard_takes_a_voice() {
    for priority in [VoicePriority::Normal, VoicePriority::Critical] {
        let mut audio = engine();
        let loops = noises(&mut audio, 12);
        let (off, on) = (loops[..6].to_vec(), loops[6..].to_vec());
        let places = |list: Vec<(f32, ContainerNode)>| -> Vec<_> {
            let nodes = list.into_iter().map(|(_, node)| node);
            nodes
                .enumerate()
                .map(|(i, n)| (1000.0 * (i + 1) as f32, n))
                .collect()
        };
        let engine = blend(
            "load",
            false,
            vec![
                (0.0, blend("rpm", true, places(off))),
                (1.0, blend("rpm", true, places(on))),
            ],
        );
        for (root, most) in [(blend("rpm", true, loops), 2), (engine, 4)] {
            let mut bank = bank(root);
            bank.events[0].priority = priority;
            audio.load_bank(&bank).unwrap();
            let voice = audio.post(ENGINE, None, &[(LOAD, 0.4)]);
            let stolen = audio.stats().voices_stolen;
            for step in 0..60 {
                audio.set_param(voice, RPM, 1050.0 + step as f32 * 80.0, 0);
                // The fades of 10 ms, and the slot after them.
                hear(&mut audio, 40);
                let real = audio.stats().real_voices;
                assert_eq!(real, most, "{priority:?} at step {step}");
            }
            assert_eq!(audio.stats().voices_stolen, stolen, "nobody stole them");
            audio.stop(voice, 0);
            hear(&mut audio, 40);
        }
    }
}

/// The second loop is a ramp, so that a sample says where in the loop it is.
#[test]
fn a_loop_comes_back_in_its_place_without_a_click() {
    let mut audio = engine();
    let ramp: Vec<f32> = (0..RATE)
        .map(|i| {
            let half = i as f32 / (RATE / 2) as f32;
            0.8 * (1.0 - (half - 1.0).abs()) - 0.4
        })
        .collect();
    audio
        .load_media("quiet", &vec![0.0; RATE], 1, RATE as u32)
        .unwrap();
    audio.load_media("ramp", &ramp, 1, RATE as u32).unwrap();
    let pair = vec![(1000.0, sample("quiet")), (2000.0, sample("ramp"))];
    audio.load_bank(&bank(blend("rpm", false, pair))).unwrap();
    let voice = audio.post(ENGINE, None, &[(RPM, 2000.0)]);
    let mut out = hear(&mut audio, 700);
    audio.set_param(voice, RPM, 1000.0, 60);
    out.extend(hear(&mut audio, 2000));
    audio.set_param(voice, RPM, 2000.0, 60);
    out.extend(hear(&mut audio, 1300));
    for i in out.len() - RATE / 4..out.len() {
        let near = |d: usize| (out[i] - ramp[(i + d) % RATE]).abs();
        // Two updates of 10 ms move the ramp by 0.032.
        assert!(near(0) < 0.033, "at {i}: {} for {}", out[i], ramp[i % RATE]);
    }
    let step = out
        .windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max);
    assert!(step < 0.005, "a step of {step}");
}

#[test]
fn bad_blends_are_refused_by_name() {
    let mut audio = engine();
    let loops = noises(&mut audio, 2);
    let node = |i: usize| loops[i].1.clone();
    let nan = f32::NAN;
    let cases = [
        (blend("rpm", false, vec![]), "no children"),
        (blend("rps", false, loops.clone()), "does not declare"),
        (
            blend("rpm", false, vec![(2.0, node(0)), (1.0, node(1))]),
            "rise",
        ),
        (
            blend("rpm", false, vec![(1.0, node(0)), (1.0, node(1))]),
            "rise",
        ),
        (blend("rpm", false, vec![(nan, node(0))]), "finite"),
        (blend("rpm", true, vec![(0.0, node(0))]), "over 0"),
        (
            blend("rpm", true, vec![(1.0, blend("rpm", true, loops.clone()))]),
            "a blend above follows",
        ),
        (
            ContainerNode::Layer {
                children: vec![blend("rpm", false, vec![])],
            },
            "no children",
        ),
    ];
    for (root, says) in cases {
        let Err(AudioError::BankLoad(_, msg)) = audio.load_bank(&bank(root)) else {
            panic!("{says}: accepted");
        };
        assert!(msg.contains("event engine") && msg.contains(says), "{msg}");
    }
    // The same parameter twice, but followed once.
    let fine = blend("rpm", true, vec![(1.0, blend("rpm", false, loops.clone()))]);
    audio.load_bank(&bank(fine)).unwrap();
}

/// A bank loaded over one that plays: what plays goes on by the blends it began with.
#[test]
fn a_bank_loaded_anew_leaves_what_plays() {
    let mut audio = engine();
    let loops = noises(&mut audio, 3);
    audio
        .load_bank(&bank(blend("rpm", false, loops.clone())))
        .unwrap();
    let voice = audio.post(ENGINE, None, &[(RPM, 2500.0)]);
    hear(&mut audio, 50);
    audio.load_bank(&bank(loops[0].1.clone())).unwrap();
    hear(&mut audio, 50);
    assert_eq!(audio.stats().real_voices, 2);
    audio.set_param(voice, RPM, 1000.0, 0);
    hear(&mut audio, 50);
    assert_eq!(audio.stats().real_voices, 1);
}

#[test]
fn a_blend_is_written_and_read_and_old_banks_load() {
    let text = r#"(
        version: 2, name: "car",
        events: [(
            name: "engine", params: [(name: "rpm", max: 7000.0, default: 900.0)],
            root: Blend(param: "rpm", follow_pitch: true, children: [
                (900.0, Sample(media: "idle", looping: true)),
                (3000.0, Sample(media: "mid", looping: true)),
            ]),
        )],
    )"#;
    let bank = SoundBank::from_ron(text).unwrap();
    assert_eq!(SoundBank::from_ron(&bank.to_ron().unwrap()).unwrap(), bank);
    let media: Vec<_> = bank.media().into_iter().collect();
    assert_eq!(media, ["idle", "mid"]);
    let old = r#"(version: 1, name: "old", events: [(name: "a", root: Sample(media: "a"))])"#;
    assert_eq!(SoundBank::from_ron(old).unwrap().events.len(), 1);
}

/// Fades take their time however often the game updates, and wherever the sound is: far away it is
/// heard late, and rises from when it is.
#[test]
fn a_fade_takes_its_time() {
    let mut audio = engine();
    let level = vec![0.3; RATE];
    audio.load_media("level", &level, 1, RATE as u32).unwrap();
    let mut sounds = bank(sample("level"));
    let event = &mut sounds.events[0];
    event.spatial = SpatialMode::ThreeD { spread_deg: 0.0 };
    event.attenuation = AttenuationCurve {
        min_m: 200.0,
        max_m: 400.0,
        ..AttenuationCurve::default()
    };
    audio.load_bank(&sounds).unwrap();
    let e = euc_ecs::World::new(euc_ecs::WorldDesc::default()).spawn();
    for (away_m, late_ms) in [(0.0, 0), (100.0, 290)] {
        let position = euc_math::WorldPos(euc_math::DVec3::new(0.0, 0.0, -away_m));
        audio.set_emitter(
            e,
            EmitterPose {
                position,
                ..EmitterPose::default()
            },
        );
        let on = audio.post_faded(ENGINE, Some(e), &[], 100);
        // `hear` updates twice a block.
        hear(&mut audio, late_ms);
        let rises = hear(&mut audio, 110);
        let full = hear(&mut audio, 50).iter().fold(0.0, |a: f32, b| a.max(*b));
        assert!(full > 0.05, "{full} at {away_m} m");
        let half = rises.iter().position(|s| *s > full * 0.5).unwrap();
        let ms = half * 1000 / RATE;
        assert!(
            (35..=75).contains(&ms),
            "half way after {ms} ms at {away_m} m"
        );
        audio.stop(on, 0);
        hear(&mut audio, 50);
    }
}

#[test]
fn a_parameter_takes_its_time() {
    let mut audio = engine();
    let children = vec![(1.0, sample("low")), (2.0, sample("high"))];
    audio
        .load_media("low", &[0.0; 4800], 1, RATE as u32)
        .unwrap();
    audio
        .load_media("high", &[0.3; 4800], 1, RATE as u32)
        .unwrap();
    audio
        .load_bank(&bank(blend("rpm", false, children)))
        .unwrap();
    let on = audio.post(ENGINE, None, &[(RPM, 1.0)]);
    hear(&mut audio, 50);
    audio.set_param(on, RPM, 2.0, 60);
    let rises = hear(&mut audio, 100);
    let full = rises[rises.len() - 1];
    let half = rises.iter().position(|s| *s > full * 0.7).unwrap() * 1000 / RATE;
    assert!((20..=55).contains(&half), "{half} ms");
}
