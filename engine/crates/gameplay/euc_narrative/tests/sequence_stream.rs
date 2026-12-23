//! NARR-08: a sequence is a streaming source, so the cells of a shot are asked for before the
//! cut into it. Sequences here are generated.

use std::sync::Arc;

use euc_math::{DVec3, WorldPos};
use euc_narrative::stream::{
    CinematicStreaming, SETTING_CINEMATIC_LOOKAHEAD_S, SETTING_CINEMATIC_SAMPLE_STEP_S,
};
use euc_narrative::tracks::{CameraRail, RailKind};
use euc_narrative::{CameraShot, Sequence, Sequencer, SEQUENCE_VERSION};
use euc_reflect::settings::SettingValue;
use euc_world::{
    lookahead_samples, MotionModel, PlannerConfig, SourcePriority, MAX_LOOKAHEAD_SAMPLES,
};

fn shot(start_s: f64, x: f32, cut: bool) -> CameraShot {
    CameraShot {
        start_s,
        position: [x, 2.0, 0.0],
        look_at: [x, 0.0, -10.0],
        fov_deg: 60.0,
        cut,
    }
}

/// A 10 s sequence: a held shot at x = 0, a cut at 3 s to a shot 2 km away, and a rail from
/// 6 s to 9 s running from x = 4000 to x = 4300.
fn sequence() -> Sequence {
    Sequence {
        version: SEQUENCE_VERSION,
        overrides: vec![],
        name: "test.stream".into(),
        length_s: 10.0,
        shots: vec![shot(0.0, 0.0, false), shot(3.0, 2000.0, true)],
        checkpoints: vec![],
        rails: vec![CameraRail {
            start_s: 6.0,
            end_s: 9.0,
            kind: RailKind::Through,
            points: vec![[4000.0, 2.0, 0.0], [4150.0, 2.0, 0.0], [4300.0, 2.0, 0.0]],
            look_at: None,
            fov_deg: 50.0,
            cut: true,
        }],
        tracks: vec![],
    }
}

fn anchor() -> WorldPos {
    WorldPos(DVec3::new(10_000.0, 0.0, -5_000.0))
}

fn how() -> CinematicStreaming {
    CinematicStreaming::default().at(anchor())
}

fn x_of(p: WorldPos) -> f64 {
    p.0.x - anchor().0.x
}

#[test]
fn the_source_follows_the_camera_and_looks_ahead_to_the_cut() {
    let seq = sequence();
    let source = seq.streaming_source(1.0, &how());
    assert_eq!(source.priority, SourcePriority::Cinematic);
    assert_eq!(source.motion, MotionModel::Scripted);
    assert_eq!(x_of(source.position), 0.0);
    assert_eq!(source.position.0.z, -5_000.0);
    // The cut at 3 s is 2 s ahead, at the far shot.
    let cut = source
        .future
        .iter()
        .find(|(t, _)| (*t - 2.0).abs() < 1e-6)
        .expect("the cut is in the future");
    assert_eq!(x_of(cut.1), 2000.0);
    // Every 0.5 s up to 6 s ahead, in time order, within the planner's sample count.
    assert!(source.future.len() <= MAX_LOOKAHEAD_SAMPLES);
    assert!(source.future.windows(2).all(|w| w[0].0 < w[1].0));
    assert!((source.future.last().unwrap().0 - 6.0).abs() < 1e-6);
    // Before the cut the camera holds still.
    assert!(source
        .future
        .iter()
        .filter(|(t, _)| *t < 2.0)
        .all(|(_, p)| x_of(*p) == 0.0));
}

#[test]
fn a_rail_is_sampled_ahead() {
    let seq = sequence();
    let source = seq.streaming_source(5.0, &how());
    // The rail starts 1 s ahead, at its first point, and moves along it after.
    let start = source
        .future
        .iter()
        .find(|(t, _)| (*t - 1.0).abs() < 1e-6)
        .unwrap();
    assert!((x_of(start.1) - 4000.0).abs() < 1e-3);
    let later: Vec<f64> = source
        .future
        .iter()
        .filter(|(t, _)| *t > 1.0 && *t < 4.0)
        .map(|(_, p)| x_of(*p))
        .collect();
    assert!(later.len() >= 4);
    assert!(later.windows(2).all(|w| w[0] < w[1]));
    // The look-ahead stops at the end of the sequence.
    assert!(source
        .future
        .iter()
        .all(|(t, _)| f64::from(*t) <= 5.0 + 1e-6));
}

#[test]
fn before_play_the_source_prefetches_the_opening() {
    let seq = Arc::new(sequence());
    let source = seq.streaming_source(0.0, &how());
    assert_eq!(x_of(source.position), 0.0);
    assert!(source.future.iter().any(|(_, p)| x_of(*p) == 2000.0));
    // The sequencer gives the same source at its time, and none once it stops.
    let mut sequencer = Sequencer::new();
    assert!(sequencer.streaming_source(&how()).is_none());
    sequencer.play(seq.clone());
    assert_eq!(sequencer.streaming_source(&how()), Some(source));
    for _ in 0..60 {
        sequencer.tick(1.0 / 60.0);
    }
    assert_eq!(
        sequencer.streaming_source(&how()),
        Some(seq.streaming_source(sequencer.time_s(), &how()))
    );
    sequencer.stop();
    assert!(sequencer.streaming_source(&how()).is_none());
}

#[test]
fn cuts_go_first_when_samples_run_short() {
    // Twenty cuts in four seconds and a short step: every cut the planner can take is kept.
    let mut seq = sequence();
    seq.rails.clear();
    seq.shots = (0..20)
        .map(|i| shot(f64::from(i) * 0.2, i as f32 * 100.0, true))
        .collect();
    let mut how = how();
    how.step_s = 0.05;
    let source = seq.streaming_source(0.0, &how);
    assert_eq!(source.future.len(), MAX_LOOKAHEAD_SAMPLES);
    for (i, (t, p)) in source.future.iter().enumerate() {
        assert!((f64::from(*t) - 0.2 * (i + 1) as f64).abs() < 1e-5);
        assert_eq!(x_of(*p), 100.0 * (i + 1) as f64);
    }
}

#[test]
fn the_planner_looks_at_the_cut_before_the_cut() {
    let seq = sequence();
    let config = PlannerConfig::default();
    let source = seq.streaming_source(0.5, &how()).planner_source();
    let mut samples = Vec::new();
    lookahead_samples(&source, &config, 64.0, &mut samples);
    // The planner samples where the camera is now and where it will be after the cut, with
    // the time to the cut, which it turns into the cells' due tick.
    assert_eq!(x_of(samples[0].position), 0.0);
    let cut = samples
        .iter()
        .find(|s| x_of(s.position) == 2000.0)
        .expect("the far shot is planned for");
    assert!((cut.time_s - 2.5).abs() < 1e-6);
}

#[test]
fn settings_set_the_look_ahead() {
    let how = CinematicStreaming::from_values(|key| match key {
        SETTING_CINEMATIC_LOOKAHEAD_S => Some(SettingValue::Float(2.0)),
        SETTING_CINEMATIC_SAMPLE_STEP_S => Some(SettingValue::Float(0.25)),
        _ => None,
    });
    assert_eq!(how.lookahead_s, 2.0);
    assert_eq!(how.step_s, 0.25);
    let source = sequence().streaming_source(0.0, &how);
    assert_eq!(source.future.len(), 8);
    // Bad values keep the defaults.
    let how = CinematicStreaming::from_values(|key| match key {
        SETTING_CINEMATIC_LOOKAHEAD_S => Some(SettingValue::Float(-1.0)),
        SETTING_CINEMATIC_SAMPLE_STEP_S => Some(SettingValue::Float(0.0)),
        _ => None,
    });
    assert_eq!(how, CinematicStreaming::default());
}
