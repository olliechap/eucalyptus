//! `telemetry.consent` before the player chooses (TELE-14): `unasked` is written only by a true
//! first launch, never offered, and gives way to every other path. A lost, reset, set-aside or
//! roamed value reads as `none`, the objection-safe default. Rules:
//! reviews/tele14-expansion-review.md, RC1.

use std::path::{Path, PathBuf};

use euc_reflect::settings::{Catalogue, ModuleSettings, Scope, SettingValue, Values};
use euc_settings::*;

const CONSENT: &str = "telemetry.consent";

fn text(v: &str) -> SettingValue {
    SettingValue::Text(v.into())
}

fn temp_dir(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("euc_settings_tele14_{name}_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn open(dir: &Path) -> (PlayerSettings, LoadReport) {
    PlayerSettings::open(PlayerSettingsDesc::rows(&[]), Some(dir))
}

fn consent(s: &PlayerSettings) -> Option<SettingValue> {
    s.store.get(CONSENT)
}

/// A first launch in `dir`, saved, as the game does once its first-launch card closes.
fn first_launch(dir: &Path) -> PlayerSettings {
    let (s, report) = open(dir);
    assert!(report.first_launch);
    s.store.save().unwrap();
    s
}

/// The consent row's options in the menu, as values.
fn menu_options(s: &PlayerSettings) -> Vec<String> {
    let pages = build_menu(
        &s.store,
        &MenuOptions {
            show_unbuilt: false,
            max_phase: 7,
        },
    );
    let row = pages
        .iter()
        .flat_map(|p| &p.rows)
        .find(|r| r.key == CONSENT)
        .expect("the consent row is listed");
    match &row.widget {
        RowWidget::Choice(options) => options.iter().map(|o| o.value.clone()).collect(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn first_launch_writes_unasked_once() {
    let dir = temp_dir("first");
    let s = first_launch(&dir);
    assert_eq!(consent(&s), Some(text("unasked")));
    assert!(
        !s.store
            .profile()
            .stamps
            .contains_key(Page::of(CONSENT).id()),
        "written without a roaming stamp"
    );
    // A restart before the player chooses keeps it.
    let (s, report) = open(&dir);
    assert!(!report.first_launch);
    assert_eq!(consent(&s), Some(text("unasked")));
    // Never again once the player chose: Nothing removes the row, and a restart reads none.
    let (mut s, _) = open(&dir);
    s.store.set(CONSENT, text("none")).unwrap();
    assert!(s.store.profile().values.get(CONSENT).is_none());
    let (s, _) = open(&dir);
    assert_eq!(consent(&s), Some(text("none")));
    let _ = std::fs::remove_dir_all(&dir);

    // Not after a file was set aside: the profile is unreadable, so this is not a first launch.
    let dir = temp_dir("aside");
    std::fs::write(dir.join(PROFILE_FILE), "not a document").unwrap();
    let (s, report) = open(&dir);
    assert!(!report.first_launch && !report.set_aside.is_empty());
    assert_eq!(consent(&s), Some(text("none")));
    let _ = std::fs::remove_dir_all(&dir);

    // A roaming copy from another device wins over it, choice or not.
    let home_dir = temp_dir("home");
    let (mut home, _) = open(&home_dir);
    home.store.set_clock(Some(100));
    home.store.set(CONSENT, text("crashes")).unwrap();
    let chose = home.store.export_roaming().unwrap();
    let away_dir = temp_dir("away");
    let mut away = first_launch(&away_dir);
    away.store.import_roaming(&chose).unwrap();
    assert_eq!(consent(&away), Some(text("crashes")));
    let _ = std::fs::remove_dir_all(&home_dir);
    let _ = std::fs::remove_dir_all(&away_dir);
}

#[test]
fn a_lost_or_reset_consent_reads_as_none() {
    // A missing row: the profile was deleted but the machine document is there.
    let dir = temp_dir("lost");
    let s = first_launch(&dir);
    assert_eq!(consent(&s), Some(text("unasked")));
    std::fs::remove_file(dir.join(PROFILE_FILE)).unwrap();
    let (s, report) = open(&dir);
    assert!(!report.first_launch);
    assert_eq!(consent(&s), Some(text("none")));
    let _ = std::fs::remove_dir_all(&dir);

    // Reset.
    let dir = temp_dir("reset");
    let mut s = first_launch(&dir);
    s.store.reset(CONSENT).unwrap();
    assert_eq!(consent(&s), Some(text("none")));
    let (s, _) = open(&dir);
    assert_eq!(consent(&s), Some(text("none")));
    let _ = std::fs::remove_dir_all(&dir);

    // A set-aside profile, after the player had chosen crash reports.
    let dir = temp_dir("corrupt");
    let mut s = first_launch(&dir);
    s.store.set(CONSENT, text("crashes")).unwrap();
    std::fs::write(dir.join(PROFILE_FILE), "(((").unwrap();
    let (s, report) = open(&dir);
    assert!(!report.set_aside.is_empty());
    assert_eq!(consent(&s), Some(text("none")));
    let _ = std::fs::remove_dir_all(&dir);

    // A roaming copy without the row, from an older build: the copy wins, so none.
    let dir = temp_dir("roam");
    let mut s = first_launch(&dir);
    let legacy = r#"(schema_version: 1, values: {}, stamps: {})"#;
    s.store.import_roaming(legacy).unwrap();
    assert_eq!(consent(&s), Some(text("none")));
    let _ = std::fs::remove_dir_all(&dir);

    // A backup that carries `unasked` is not a first launch: the value is dropped.
    let dir = temp_dir("backup");
    let (mut s, _) = open(&dir);
    let dropped = s
        .store
        .import_profile(r#"(schema_version: 1, values: { "telemetry.consent": "unasked" })"#)
        .unwrap();
    assert_eq!(dropped, [CONSENT]);
    assert_eq!(consent(&s), Some(text("none")));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unasked_is_never_offered() {
    let dir = temp_dir("offered");
    let mut s = first_launch(&dir);
    // The menu shows it while it is in force, so the player sees where they stand.
    assert_eq!(menu_options(&s), ["unasked", "none", "crashes", "full"]);
    // No write sets it.
    assert!(matches!(
        s.store.set(CONSENT, text("unasked")),
        Err(SettingsError::Invalid { .. })
    ));
    s.store.set(CONSENT, text("full")).unwrap();
    assert_eq!(menu_options(&s), ["none", "crashes", "full"]);
    assert!(matches!(
        s.store.set(CONSENT, text("unasked")),
        Err(SettingsError::Invalid { .. })
    ));
    assert_eq!(consent(&s), Some(text("full")));
    // A roaming copy never brings it: it is not exported and an incoming one is refused.
    let blob = s.store.export_roaming().unwrap();
    assert!(!blob.contains("unasked"));
    let incoming = r#"(schema_version: 1, values: { "telemetry.consent": "unasked" }, stamps: { "gameplay": 999999999999 })"#;
    let report = s.store.import_roaming(incoming).unwrap();
    assert!(report.rejected.contains(&CONSENT.to_string()), "{report:?}");
    assert_ne!(consent(&s), Some(text("unasked")));
    let _ = std::fs::remove_dir_all(&dir);

    // A game or project file that saves it is a settings check problem.
    let module = ModuleSettings::from_ron(include_str!(
        "../../../../../docs/game-engine/modules/build-ops/telemetry-liveops.settings.ron"
    ))
    .unwrap();
    let catalogue = Catalogue::new(vec![module]);
    let mut values = Values::new();
    values.set(CONSENT, text("unasked"));
    let problems = catalogue.value_problems(&values, Scope::Game);
    assert!(
        problems.iter().any(|p| p.message.contains("never offered")),
        "{problems:?}"
    );
    values.set(CONSENT, text("crashes"));
    assert!(catalogue.value_problems(&values, Scope::Game).is_empty());
    assert!(
        catalogue.problems().is_empty(),
        "{:?}",
        catalogue.problems()
    );
}
