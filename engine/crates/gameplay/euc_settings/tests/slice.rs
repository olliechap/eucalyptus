//! The slice's rows (SET-03): the look rows show and reach input's look, and the first-launch
//! card shows once.

use std::path::{Path, PathBuf};

use euc_input::{
    ActionMap, AimZoom, GyroMode, GyroSettings, InputRuntime, LookLatch, MouseSensitivity,
    PlayerSlot, GYRO_AIM_ONLY_KEY, GYRO_FLICK_STICK_KEY, GYRO_KEYS, GYRO_MODE_KEY,
    GYRO_SENSITIVITY_KEY,
};
use euc_reflect::settings::SettingValue;
use euc_reflect::LocKey;
use euc_settings::*;

const LOOK_ROWS: [&str; 4] = [CM_PER_360_KEY, DPI_KEY, AIM_RATIO_KEY, MONITOR_MATCH_KEY];

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("euc_settings_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn open(dir: &Path, rows: &[&str]) -> (PlayerSettings, LoadReport) {
    PlayerSettings::open(PlayerSettingsDesc::rows(rows), Some(dir))
}

fn input() -> InputRuntime {
    let mut input = InputRuntime::new(ActionMap::new(&[]));
    input.look = Some(LookLatch::new(PlayerSlot(0), 0.0));
    input
}

fn rate(input: &InputRuntime) -> f32 {
    input.look.as_ref().unwrap().radians_per_count
}

#[test]
fn look_rows_round_trip_through_input() {
    let dir = temp_dir("look");
    let (mut s, _) = open(&dir, &LOOK_ROWS);
    // Input reads all four, so all four show.
    let view = s.view(Some(Page::Controls), &[]);
    let shown: Vec<&str> = view.rows.iter().map(|r| r.key.as_str()).collect();
    for key in LOOK_ROWS {
        assert!(shown.contains(&key), "{key}: {shown:?}");
    }
    for (key, value) in [
        (CM_PER_360_KEY, SettingValue::Float(34.5)),
        (DPI_KEY, SettingValue::Int(1600)),
        (AIM_RATIO_KEY, SettingValue::Float(0.8)),
        (MONITOR_MATCH_KEY, SettingValue::Int(50)),
    ] {
        s.store.set(key, value).unwrap();
    }
    let mut runtime = input();
    s.apply_input(&mut runtime).unwrap();
    let want = MouseSensitivity {
        cm_per_360: 34.5,
        dpi: 1600.0,
        aim_ratio: 0.8,
        monitor_match: 0.5,
    };
    assert_eq!(runtime.mouse(), want);
    assert_eq!(rate(&runtime), want.radians_per_count());
    // Aiming through a zoom turns at the player's aim rate, and the hip again after.
    let zoom = AimZoom {
        hip_fov_deg: 90.0,
        zoom_fov_deg: 40.0,
    };
    runtime.set_aim(Some(zoom));
    assert_eq!(rate(&runtime), want.radians_per_count_for(Some(zoom)));
    assert!(rate(&runtime) < want.radians_per_count());
    runtime.set_aim(None);
    assert_eq!(rate(&runtime), want.radians_per_count());
    // Settings and input give the same zoomed rate.
    let look = s.look();
    assert!(
        (look.zoom_degrees_per_count(90.0, 40.0) - want.aim_degrees_per_count(90.0, 40.0)).abs()
            < 1e-12
    );

    // The next launch reads the same rows back into input.
    drop(s);
    let (mut again, report) = open(&dir, &LOOK_ROWS);
    assert!(!report.first_launch);
    let mut runtime = input();
    again.apply_input(&mut runtime).unwrap();
    assert_eq!(runtime.mouse(), want);
    assert_eq!(rate(&runtime), want.radians_per_count());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn gyro_rows_reach_input_and_only_flick_stick_shows() {
    let dir = temp_dir("gyro");
    let (mut s, _) = open(&dir, &GYRO_KEYS);
    let shown: Vec<String> = Page::ALL
        .iter()
        .flat_map(|page| s.view(Some(*page), &[]).rows)
        .map(|r| r.key)
        .collect();
    // Flick stick works with any pad, so its row shows. The motion rows wait for a backend
    // that reports pad motion, so they stay hidden even when the game lists them.
    assert!(shown.iter().any(|k| k == GYRO_FLICK_STICK_KEY), "{shown:?}");
    for key in [GYRO_MODE_KEY, GYRO_SENSITIVITY_KEY, GYRO_AIM_ONLY_KEY] {
        assert!(!shown.iter().any(|k| k == key), "{key}: {shown:?}");
    }
    let mut runtime = input();
    s.apply_input(&mut runtime).unwrap();
    assert_eq!(
        runtime.gyro.settings,
        GyroSettings::default(),
        "off by default"
    );
    for (key, value) in [
        (GYRO_MODE_KEY, SettingValue::Text("on".into())),
        (GYRO_SENSITIVITY_KEY, SettingValue::Float(2.0)),
        (GYRO_FLICK_STICK_KEY, SettingValue::Bool(true)),
    ] {
        s.store.set(key, value).unwrap();
    }
    s.apply_input(&mut runtime).unwrap();
    let want = GyroSettings {
        mode: GyroMode::On,
        sensitivity: 2.0,
        flick_stick: true,
        ..GyroSettings::default()
    };
    assert_eq!(runtime.gyro.settings, want);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rows_input_does_not_read_stay_hidden() {
    let dir = temp_dir("hidden");
    // Brightness is stored but nothing reads it yet, so its row stays off the Display page
    // even when the game lists it.
    let (s, _) = open(&dir, &[BRIGHTNESS_KEY, CM_PER_360_KEY]);
    let all: Vec<String> = Page::ALL
        .iter()
        .flat_map(|page| s.view(Some(*page), &[]).rows)
        .map(|r| r.key)
        .collect();
    assert!(!all.iter().any(|k| k == BRIGHTNESS_KEY), "{all:?}");
    assert!(all.iter().any(|k| k == CM_PER_360_KEY), "{all:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn first_launch_shows_the_card_once() {
    let dir = temp_dir("card");
    let line = LocKey::from_id("game.photosensitivity");
    let (mut s, report) = open(&dir, &[]);
    assert!(report.first_launch);
    let card = s.first_launch_card(Some(line)).expect("the card");
    assert_eq!(card.brightness, 0.5);
    assert_eq!(card.photosensitivity, Some(line));
    // At the default the pattern is drawn as is: one square just visible, one not.
    assert_eq!(card.pattern, BrightnessPattern::at(0.5));
    assert_eq!(card.pattern.visible, PATTERN_VISIBLE);
    assert_eq!(card.pattern.hidden, PATTERN_HIDDEN);
    assert_eq!(card.pattern.background, 0.0);

    // The player quits before confirming, after something else saved: the card waits.
    s.store
        .set(CM_PER_360_KEY, SettingValue::Float(30.0))
        .unwrap();
    drop(s);
    let (mut s, report) = open(&dir, &[]);
    assert!(!report.first_launch);
    assert!(s.first_launch_card(None).is_some());

    // Brighter lifts both squares and keeps black black; confirming writes it once.
    let bright = BrightnessPattern::at(0.7);
    assert!(bright.visible > PATTERN_VISIBLE && bright.hidden > PATTERN_HIDDEN);
    assert_eq!(bright.background, 0.0);
    s.finish_first_launch(0.7).unwrap();
    assert!(s.first_launch_card(None).is_none());
    drop(s);
    let (s, _) = open(&dir, &[]);
    assert!(s.first_launch_card(Some(line)).is_none());
    let stored = s
        .store
        .get(BRIGHTNESS_KEY)
        .and_then(|v| v.as_f64())
        .unwrap();
    assert!((stored - 0.7).abs() < 1e-6, "{stored}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_install_from_before_the_card_never_shows_it() {
    let dir = temp_dir("old");
    // A machine document written before the card existed has no marker.
    std::fs::write(
        dir.join(MACHINE_FILE),
        format!("(schema_version: {SCHEMA_VERSION}, values: {{}})"),
    )
    .unwrap();
    let (s, report) = open(&dir, &[]);
    assert!(!report.first_launch);
    assert!(s.first_launch_card(None).is_none());
    let _ = std::fs::remove_dir_all(&dir);
}
