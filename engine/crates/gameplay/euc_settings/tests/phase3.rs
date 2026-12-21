//! Phase 3 rows: session locks, look units, roaming and the `settings.applied` props.

use euc_input::DeviceFamily;
use euc_platform::{MonitorInfo, VideoMode};
#[cfg(feature = "post")]
use euc_post::PostProfileRules;
use euc_reflect::settings::SettingValue;
use euc_reflect::LocKey;
use euc_settings::*;

fn open(rows: &[&str]) -> PlayerSettings {
    PlayerSettings::open(PlayerSettingsDesc::rows(rows), None).0
}

fn reason() -> LocKey {
    LocKey::from_id("mode.competitive.locked")
}

#[cfg(feature = "post")]
#[test]
fn a_competitive_lock_refuses_the_write_and_keeps_the_stored_value() {
    let mut s = open(&[]);
    s.store
        .set("r.post.framegen", SettingValue::Bool(true))
        .unwrap();
    s.store
        .set("r.post.exposure_compensation", SettingValue::Float(3.0))
        .ok();
    s.set_locks(SessionLocks::from_post_rules(
        &PostProfileRules::competitive(),
        reason(),
    ));
    assert_eq!(
        s.store.get("r.post.framegen"),
        Some(SettingValue::Bool(false))
    );
    let err = s
        .store
        .set("r.post.framegen", SettingValue::Bool(true))
        .unwrap_err();
    assert_eq!(
        err,
        SettingsError::Locked {
            key: "r.post.framegen".into(),
            reason: reason()
        }
    );
    assert_eq!(
        s.store.machine().values.get("r.post.framegen"),
        Some(&SettingValue::Bool(true)),
        "the player's value stays saved"
    );
    s.store.clear_locks();
    assert_eq!(
        s.store.get("r.post.framegen"),
        Some(SettingValue::Bool(true))
    );
}

#[test]
fn locked_rows_are_greyed_narrowed_or_filtered_with_the_reason() {
    let mut s = open(&[
        "r.post.flash_limiter",
        "r.post.sharpen",
        "r.post.colorblind_filter",
    ]);
    let mut locks = SessionLocks::new();
    locks.pin("r.post.flash_limiter", SettingValue::Bool(true), reason());
    locks.add(
        "r.post.sharpen",
        LockRule::Range { min: 0.0, max: 0.5 },
        reason(),
    );
    locks.add(
        "r.post.colorblind_filter",
        LockRule::Forbid(vec![SettingValue::Text("tritan".into())]),
        reason(),
    );
    let access = Some(Page::Accessibility);
    let before = s.view(access, &[]);
    s.set_locks(locks);
    let view = s.view(access, &[]);
    assert!(
        !before.same_layout(&view),
        "the screen rebuilds when locks arrive"
    );
    let graphics = s.view(Some(Page::Graphics), &[]);
    let row = |key: &str| {
        view.rows
            .iter()
            .chain(&graphics.rows)
            .find(|r| r.key == key)
            .cloned()
            .unwrap()
    };
    let flash = row("r.post.flash_limiter");
    assert!(flash.locked);
    assert_eq!(flash.note, Some(euc_ui::TextSource::from(reason())));
    assert!(s.edit(&flash, RowInput::Bool(false)).is_err());
    match row("r.post.sharpen").control {
        RowControl::Slider { min, max, .. } => assert_eq!((min, max), (0.0, 0.5)),
        other => panic!("{other:?}"),
    }
    match row("r.post.colorblind_filter").control {
        RowControl::Choice { options, .. } => assert_eq!(options.len(), 3, "tritan left out"),
        other => panic!("{other:?}"),
    }
    assert!(
        !row("r.post.sharpen").locked,
        "a range keeps the row usable"
    );

    // Drawn: the pinned row is disabled on the screen.
    let mut ui = euc_ui::UiTree::new(euc_ui::UiRootDesc::default());
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../content/fonts/Ubuntu-Light.ttf");
    ui.text_system()
        .add_font("ui", std::fs::read(path).unwrap())
        .unwrap();
    let mut screen = SettingsScreen::new(ScreenStyle::default());
    let state = s.screen_state(access, &[], [Default::default(); 2]);
    screen.show(&mut ui, &state).unwrap();
    let i = state.view.rows.iter().position(|r| r.locked).unwrap();
    let node = screen.row_node(i).unwrap();
    let label = ui.label(node).unwrap();
    assert!(ui
        .accessibility_tree()
        .nodes
        .iter()
        .any(|n| n.label == label && n.disabled));
}

#[test]
fn look_units_follow_the_saved_rows() {
    let mut s = open(&[]);
    s.store
        .set(CM_PER_360_KEY, SettingValue::Float(40.0))
        .unwrap();
    s.store.set(DPI_KEY, SettingValue::Int(1600)).unwrap();
    let look = s.look();
    assert_eq!((look.cm_per_360, look.dpi), (40.0, 1600.0));
    assert!((look.counts_per_turn() - 40.0 / 2.54 * 1600.0).abs() < 1e-9);
    assert!((look.hip_degrees_per_count() - degrees_per_count(40.0, 1600.0)).abs() < 1e-15);
}

#[test]
fn the_profile_roams_newest_category_wins_and_machine_rows_stay_home() {
    let mut home = open(&[]);
    home.store.set_clock(Some(100));
    home.store
        .set("ui.subtitles.size", SettingValue::Int(150))
        .unwrap();
    home.store
        .set("snd.music_db", SettingValue::Float(-6.0))
        .unwrap();
    home.store
        .set("r.post.sharpen", SettingValue::Float(0.8))
        .unwrap();
    let blob = home.store.export_roaming().unwrap();
    assert!(
        !blob.contains("r.post.sharpen"),
        "machine rows do not leave"
    );

    let mut away = open(&[]);
    away.store.set_clock(Some(200));
    away.store
        .set("snd.music_db", SettingValue::Float(-20.0))
        .unwrap();
    let report = away.store.import_roaming(&blob).unwrap();
    assert!(
        report.taken.contains(&"accessibility".to_string()),
        "{report:?}"
    );
    assert!(
        report.kept.contains(&"audio".to_string()),
        "newer here: {report:?}"
    );
    assert_eq!(
        away.store.get("ui.subtitles.size"),
        Some(SettingValue::Int(150))
    );
    assert_eq!(
        away.store.get("snd.music_db"),
        Some(SettingValue::Float(-20.0))
    );

    // A copy that carries graphics: they are ignored; profile rows still apply.
    let hostile = r#"(
        schema_version: 1,
        resolution: "3840x2160",
        values: { "plat.resolution": "3840x2160", "r.post.sharpen": 1.0, "ui.subtitles.speaker_names": false },
        stamps: { "accessibility": 999, "display": 999, "graphics": 999 },
    )"#;
    let report = away.store.import_roaming(hostile).unwrap();
    assert!(report.rejected.contains(&"plat.resolution".to_string()));
    assert!(report.rejected.contains(&"r.post.sharpen".to_string()));
    assert_eq!(
        away.store.get("r.post.sharpen"),
        Some(SettingValue::Float(0.2))
    );
    assert_eq!(
        away.store.get("ui.subtitles.speaker_names"),
        Some(SettingValue::Bool(false))
    );
    assert!(away.store.machine().values.get("plat.resolution").is_none());

    away.store
        .set(ROAMING_KEY, SettingValue::Bool(false))
        .unwrap();
    assert_eq!(away.store.export_roaming(), Err(SettingsError::RoamingOff));
}

#[test]
fn settings_applied_carries_only_the_allowed_props() {
    let mut s = open(&[]);
    let monitors = [MonitorInfo {
        name: "Desk".into(),
        width: 2560,
        height: 1440,
        refresh_mhz: Some(144_000),
        scale_factor: 1.0,
        modes: vec![VideoMode {
            width: 2560,
            height: 1440,
            refresh_mhz: 144_000,
            bit_depth: 32,
        }],
    }];
    assert!(
        s.take_applied(&monitors, DeviceFamily::Gamepad).is_none(),
        "nothing committed"
    );
    s.store
        .set(CM_PER_360_KEY, SettingValue::Float(31.0))
        .unwrap();
    let applied = s
        .take_applied(&monitors, DeviceFamily::KeyboardMouse)
        .unwrap();
    assert!(s
        .take_applied(&monitors, DeviceFamily::KeyboardMouse)
        .is_none());
    assert_eq!((applied.width, applied.height), (2560, 1440));
    assert_eq!(applied.device_kind, "keyboard_mouse");
    let props = applied.props();
    let names: Vec<&str> = props.iter().map(|(n, _)| *n).collect();
    assert_eq!(names, SettingsApplied::PROPS);
    for (_, v) in &props {
        if let SettingValue::Text(t) = v {
            assert!(!t.contains("31"), "no centimetres in the payload");
        }
    }
}
