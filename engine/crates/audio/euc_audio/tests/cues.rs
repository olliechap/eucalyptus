//! The competitive cue bar in the slice (AUD-06): a headless bot names the sector of an enemy
//! shot on headphones while its own weapon fires, and the own weapon ducks the enemy by at most
//! 3 dB in a competitive mix.

use euc_audio::{
    AttenuationCurve, AttenuationShape, AudioConfig, AudioEngine, BusId, DuckRule, EmitterPose,
    MixSettings, OutputProfile, SoundBank, SoundEvent, SoundEventId, SpatialMode, VoicePriority,
    BANK_VERSION,
};
use euc_ecs::Entity;
use euc_math::{DVec3, WorldPos};

const RATE: f32 = 48_000.0;
/// The enemy shot: 150 ms of decaying noise.
const SHOT_FRAMES: usize = 7_200;
const SHOT_DISTANCE_M: f64 = 20.0;

/// Decaying white noise: a shot's crack, all frequencies.
fn shot() -> Vec<f32> {
    let mut state = 0x9e37_79b9u32;
    (0..SHOT_FRAMES)
        .map(|i| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            let noise = state as f32 / u32::MAX as f32 * 2.0 - 1.0;
            noise * (-(i as f32) / 2_400.0).exp()
        })
        .collect()
}

/// The player's own weapon: a loud low thump, looping, that never stops during the test.
fn own_fire() -> Vec<f32> {
    (0..48_000)
        .map(|i| {
            let t = i as f32 / RATE;
            let body = [90.0f32, 180.0, 340.0, 610.0]
                .iter()
                .map(|f| (std::f32::consts::TAU * f * t).sin())
                .sum::<f32>();
            0.15 * body
        })
        .collect()
}

struct Slice {
    audio: AudioEngine,
    own_bus: BusId,
    enemy: Entity,
}

fn slice(competitive: bool) -> Slice {
    slice_with(MixSettings {
        hrtf: true,
        competitive,
        ..MixSettings::default()
    })
}

fn slice_with(mix: MixSettings) -> Slice {
    let config = AudioConfig {
        output: OutputProfile::Headphones,
        mix,
        ..AudioConfig::default()
    };
    let mut audio = AudioEngine::new(config).unwrap();
    audio.load_media("shot", &shot(), 1, 48_000).unwrap();
    audio.load_media("own", &own_fire(), 1, 48_000).unwrap();
    let mut enemy_shot = SoundEvent::simple("enemy_shot", "shot", "sfx");
    enemy_shot.spatial = SpatialMode::ThreeD { spread_deg: 0.0 };
    enemy_shot.priority = VoicePriority::Threat;
    enemy_shot.attenuation = AttenuationCurve {
        min_m: 1.0,
        max_m: 300.0,
        shape: AttenuationShape::Inverse { rolloff: 1.0 },
        air_absorption: false,
    };
    audio
        .load_bank(&SoundBank {
            version: BANK_VERSION,
            name: "slice".into(),
            events: vec![enemy_shot],
        })
        .unwrap();
    let own_bus = audio.add_bus(Some(audio.master()), 0.0).unwrap();
    let sfx = audio.bus_named("sfx").unwrap();
    // The design asks for 9 dB; the competitive mix allows 3.
    audio
        .add_duck(DuckRule {
            trigger: own_bus,
            target: sfx,
            depth_db: 9.0,
            attack_ms: 10.0,
            release_ms: 200.0,
        })
        .unwrap();
    Slice {
        audio,
        own_bus,
        enemy: Entity::from_bits((1u64 << 32) | 7).unwrap(),
    }
}

/// Where a sector's shot comes from: 45 degree steps clockwise from straight ahead (world -Z)
/// with the listener at the origin facing forward.
fn sector_position(sector: usize) -> WorldPos {
    let azimuth = (sector as f64) * std::f64::consts::FRAC_PI_4;
    WorldPos(DVec3::new(
        azimuth.sin() * SHOT_DISTANCE_M,
        0.0,
        -azimuth.cos() * SHOT_DISTANCE_M,
    ))
}

/// Mixes one take: the own weapon (when `own`) for 200 ms, then the enemy shot (when `shot_at`
/// names a sector) while it keeps firing. Returns the 200 ms of stereo from the shot's post.
fn take(competitive: bool, own: bool, shot_at: Option<usize>) -> Vec<f32> {
    take_in(slice(competitive), own, shot_at)
}

fn take_in(mut s: Slice, own: bool, shot_at: Option<usize>) -> Vec<f32> {
    if own {
        let media = s.audio.media_named("own").unwrap();
        s.audio.play_media(media, s.own_bus, 1.0, true).unwrap();
    }
    for _ in 0..40 {
        s.audio.mix(240);
    }
    if let Some(sector) = shot_at {
        s.audio
            .set_emitter(s.enemy, EmitterPose::at(sector_position(sector)));
        s.audio
            .post(SoundEventId::from_name("enemy_shot"), Some(s.enemy), &[]);
    }
    let mut out = Vec::new();
    for _ in 0..40 {
        out.extend(s.audio.mix(240));
    }
    out
}

/// The `order`th difference: each pass halves what is left below a few kHz, so the own weapon's
/// thump drops out and the crack stays.
fn difference(x: &[f32], order: usize) -> Vec<f32> {
    let mut y = x.to_vec();
    for _ in 0..order {
        y = y.windows(2).map(|w| w[1] - w[0]).collect();
    }
    y
}

fn energy(x: &[f32]) -> f64 {
    x.iter().map(|v| f64::from(*v) * f64::from(*v)).sum()
}

/// Two passes of a pairwise sum: a gentle low-pass with a zero at the top of the band.
fn smooth(x: &[f32]) -> Vec<f32> {
    let once: Vec<f32> = x.windows(2).map(|w| w[0] + w[1]).collect();
    once.windows(2).map(|w| w[0] + w[1]).collect()
}

/// High-frequency tilt: the crack's energy near the top of the band (third difference) over
/// its energy around a quarter of the sample rate (second difference, smoothed). Both bands sit
/// far above the own weapon's thump. Open ears keep white noise near 10 / 3; the pinna's shadow
/// on sources behind lowers it.
fn tilt(x: &[f32]) -> f64 {
    energy(&difference(x, 3)) / energy(&smooth(&difference(x, 2))).max(1e-30)
}

/// A headless bot's ears: the sector of a shot in a binaural mix, from the interaural delay of
/// the crack (which side, and how far round), then the near ear's high-frequency tilt against
/// the shot's own (front or back). The bot knows what a shot sounds like, as a player does.
fn hear_sector(out: &[f32]) -> usize {
    let left: Vec<f32> = out.chunks(2).map(|f| f[0]).collect();
    let right: Vec<f32> = out.chunks(2).map(|f| f[1]).collect();
    let (hl, hr) = (difference(&left, 2), difference(&right, 2));
    // Lag of the right ear behind the left: negative when the right ear hears it first.
    let corr = |lag: i64| -> f64 {
        (0..hl.len() as i64)
            .filter_map(|n| {
                let m = n + lag;
                (m >= 0 && (m as usize) < hr.len())
                    .then(|| f64::from(hl[n as usize]) * f64::from(hr[m as usize]))
            })
            .sum()
    };
    let lag = (-40..=40)
        .max_by(|a, b| corr(*a).total_cmp(&corr(*b)))
        .unwrap();
    let round = match lag.unsigned_abs() {
        0..=7 => 0,
        8..=25 => 1,
        _ => 2,
    };
    // The near ear has no head shadow; straight ahead or behind, the brighter ear.
    let open = match (round, lag < 0) {
        (0, _) => tilt(&left).max(tilt(&right)),
        (_, true) => tilt(&right),
        (_, false) => tilt(&left),
    };
    let behind = open < 0.75 * tilt(&shot());
    let quarter = match (round, behind) {
        (0, false) => 0,
        (1, false) => 1,
        (2, _) => 2,
        (1, true) => 3,
        _ => 4,
    };
    if lag < 0 || quarter == 0 || quarter == 4 {
        quarter
    } else {
        8 - quarter
    }
}

#[test]
fn cue_sector_identified_under_fire() {
    for sector in 0..8 {
        let heard = hear_sector(&take(true, true, Some(sector)));
        assert_eq!(
            heard, sector,
            "a shot from sector {sector} heard as {heard}"
        );
    }
}

/// In the competitive mix a threat cue keeps its HRTF with the voice budget at 0, and
/// occlusion keeps casting with its rate at 0 (clamped to 5 Hz).
#[test]
fn no_setting_turns_competitive_cues_off() {
    let starved = || MixSettings {
        hrtf: true,
        hrtf_voices: 0,
        occlusion_rate_hz: 0,
        competitive: true,
        ..MixSettings::default()
    };
    for sector in [1, 3, 6] {
        let heard = hear_sector(&take_in(slice_with(starved()), true, Some(sector)));
        assert_eq!(
            heard, sector,
            "sector {sector} heard as {heard} with no HRTF budget"
        );
    }
    let mut s = slice_with(starved());
    s.audio
        .set_acoustics(Some(Box::new(|_: &euc_audio::AcousticRay| {
            euc_audio::OcclusionResult::CLEAR
        })));
    s.audio
        .set_emitter(s.enemy, EmitterPose::at(sector_position(2)));
    s.audio
        .post(SoundEventId::from_name("enemy_shot"), Some(s.enemy), &[]);
    for _ in 0..20 {
        s.audio.mix(240);
    }
    assert_eq!(s.audio.stats().hrtf_voices, 1);
    assert!(s.audio.stats().occlusion_rays >= 5);
    // Outside the competitive mix the budget holds: no HRTF voices.
    let mut casual = starved();
    casual.competitive = false;
    let mut s = slice_with(casual);
    s.audio
        .set_emitter(s.enemy, EmitterPose::at(sector_position(2)));
    s.audio
        .post(SoundEventId::from_name("enemy_shot"), Some(s.enemy), &[]);
    s.audio.mix(240);
    assert_eq!(s.audio.stats().hrtf_voices, 0);
}

/// The largest absolute sample.
fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0f32, |m, v| m.max(v.abs()))
}

/// The enemy shot's peak with the own weapon firing, against the same shot alone, in dB. The
/// mix is linear, so the shot under fire is the take with both less the take with only the own
/// weapon.
fn enemy_duck_db(competitive: bool) -> f32 {
    let alone = take(competitive, false, Some(2));
    let both = take(competitive, true, Some(2));
    let own = take(competitive, true, None);
    let under_fire: Vec<f32> = both.iter().zip(&own).map(|(b, o)| b - o).collect();
    20.0 * (peak(&under_fire) / peak(&alone)).log10()
}

#[test]
fn own_fire_ducks_enemy_cues_at_most_3_db() {
    let competitive = enemy_duck_db(true);
    assert!(
        (-3.1..=-2.5).contains(&competitive),
        "competitive duck {competitive} dB"
    );
    // Outside the competitive mix the design's 9 dB applies.
    let casual = enemy_duck_db(false);
    assert!((-9.3..=-8.5).contains(&casual), "casual duck {casual} dB");
}
