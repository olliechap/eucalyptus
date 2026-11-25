//! A game's saved values on the client (SET-11): fixed rows take them, untiered player rows
//! start at them, tiered rows follow the preset, and what a game may not save is reported.

use std::path::PathBuf;

use euc_reflect::settings::{Catalogue, Scope, SettingValue, Values};
use euc_settings::{
    engine_modules, game_values, GameValues, PlayerSettings, PlayerSettingsDesc, SettingsError,
};

const PING: &str = "online.max_rtt_ms";
const UI_SCALE: &str = "ui.scale";

fn values(pairs: &[(&str, SettingValue)]) -> GameValues {
    let mut v = Values::new();
    for (k, value) in pairs {
        v.set(*k, value.clone());
    }
    GameValues::from(v)
}

fn open(rows: &[&str], game: GameValues) -> PlayerSettings {
    let (settings, report) =
        PlayerSettings::open(PlayerSettingsDesc::rows(rows).with_game_values(game), None);
    assert!(report.game_values.is_empty(), "{:?}", report.game_values);
    settings
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "euc_settings_game_values_{name}_{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_fixed_row_takes_the_games_value() {
    let game = values(&[(PING, SettingValue::Int(90))]);
    for rows in [&[][..], &[UI_SCALE][..], &[PING][..]] {
        let mut settings = open(rows, game.clone());
        assert_eq!(
            settings.value(PING),
            Some(SettingValue::Int(90)),
            "rows {rows:?}"
        );
        // The player cannot change it.
        assert_eq!(
            settings.store.set(PING, SettingValue::Int(400)),
            Err(SettingsError::NotPlayer(PING.into()))
        );
        assert_eq!(settings.value(PING), Some(SettingValue::Int(90)));
    }
}

#[test]
fn a_game_that_saves_nothing_gets_the_default() {
    let settings = open(&[UI_SCALE], GameValues::new());
    assert_eq!(settings.value(PING), Some(SettingValue::Int(150)));
    assert_eq!(settings.value(UI_SCALE), Some(SettingValue::Float(1.0)));
    // A missing folder is a game that saves nothing.
    let missing = scratch("missing").join("config");
    assert_eq!(GameValues::read_dir(&missing).unwrap(), GameValues::new());
}

#[test]
fn a_player_row_starts_at_the_games_value() {
    let dir = scratch("player_row");
    let desc = || {
        PlayerSettingsDesc::rows(&[])
            .with_game_values(values(&[(UI_SCALE, SettingValue::Float(1.25))]))
    };
    let (mut settings, report) = PlayerSettings::open(desc(), Some(&dir));
    assert!(report.game_values.is_empty());
    assert_eq!(settings.value(UI_SCALE), Some(SettingValue::Float(1.25)));
    // The player's value wins, and is saved.
    settings
        .store
        .set(UI_SCALE, SettingValue::Float(1.5))
        .unwrap();
    assert_eq!(settings.value(UI_SCALE), Some(SettingValue::Float(1.5)));
    // The catalogue default is a choice of its own when the game's value differs.
    settings
        .store
        .set(UI_SCALE, SettingValue::Float(1.0))
        .unwrap();
    assert_eq!(settings.value(UI_SCALE), Some(SettingValue::Float(1.0)));
    let (reopened, _) = PlayerSettings::open(desc(), Some(&dir));
    assert_eq!(reopened.value(UI_SCALE), Some(SettingValue::Float(1.0)));
    // Picking the game's value saves nothing; a reset returns to it.
    settings
        .store
        .set(UI_SCALE, SettingValue::Float(1.25))
        .unwrap();
    assert!(settings.store.profile().values.get(UI_SCALE).is_none());
    settings
        .store
        .set(UI_SCALE, SettingValue::Float(0.75))
        .unwrap();
    settings.store.reset(UI_SCALE).unwrap();
    assert_eq!(settings.value(UI_SCALE), Some(SettingValue::Float(1.25)));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_tiered_row_follows_the_preset() {
    let catalogue = Catalogue::new(engine_modules());
    let tiered = catalogue
        .settings()
        .map(|(_, s)| s)
        .find(|s| s.live && s.scope == Scope::Game && s.player.is_some() && s.tiers.is_some())
        .expect("a live tiered player row");
    let before = open(&[], GameValues::new()).value(&tiered.key);
    // Any value the row accepts other than the one it resolves to now.
    let low = tiered
        .tiers
        .as_ref()
        .unwrap()
        .get(euc_settings::Tier::Low)
        .clone();
    let high = tiered
        .tiers
        .as_ref()
        .unwrap()
        .get(euc_settings::Tier::High)
        .clone();
    let other = if Some(&low) == before.as_ref() {
        high
    } else {
        low
    };
    let (settings, report) = PlayerSettings::open(
        PlayerSettingsDesc::rows(&[]).with_game_values(values(&[(&tiered.key, other)])),
        None,
    );
    assert_eq!(settings.value(&tiered.key), before, "{}", tiered.key);
    assert_eq!(report.game_values.len(), 1);
    assert_eq!(
        report.game_values[0].key.as_deref(),
        Some(tiered.key.as_str())
    );
    assert!(settings.store.game_values().is_empty());
}

#[test]
fn values_a_game_may_not_save_are_dropped_and_reported() {
    let catalogue = Catalogue::new(engine_modules());
    let not_live = catalogue
        .settings()
        .map(|(_, s)| s)
        .find(|s| !s.live && s.scope == Scope::Game)
        .expect("a game row not built yet");
    let other_scope = catalogue
        .settings()
        .map(|(_, s)| s)
        .find(|s| s.live && s.scope != Scope::Game)
        .expect("a live row of another scope");
    let game = values(&[
        ("game.no_such_row", SettingValue::Int(1)),
        (PING, SettingValue::Int(9000)),
        (&not_live.key, not_live.default.clone()),
        (&other_scope.key, other_scope.default.clone()),
        (UI_SCALE, SettingValue::Float(1.25)),
    ]);
    let (settings, report) =
        PlayerSettings::open(PlayerSettingsDesc::rows(&[]).with_game_values(game), None);
    let mut keys: Vec<&str> = report
        .game_values
        .iter()
        .filter_map(|p| p.key.as_deref())
        .collect();
    keys.sort();
    keys.dedup();
    let mut expected = vec!["game.no_such_row", PING, &not_live.key, &other_scope.key];
    expected.sort();
    assert_eq!(keys, expected);
    // Dropped values resolve as if unsaved; the rest still apply.
    assert_eq!(settings.value(PING), Some(SettingValue::Int(150)));
    assert_eq!(settings.value(UI_SCALE), Some(SettingValue::Float(1.25)));
    assert_eq!(settings.store.game_values().len(), 1);
}

#[test]
fn the_macro_reads_files_at_build_time() {
    let built = game_values!(
        "fixtures/game_config/online-services.ron",
        "fixtures/game_config/ui-runtime.ron",
    );
    assert_eq!(built.values().get(PING), Some(&SettingValue::Int(90)));
    assert_eq!(
        built.values().get(UI_SCALE),
        Some(&SettingValue::Float(1.25))
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/game_config");
    assert_eq!(GameValues::read_dir(&dir).unwrap(), built);
    let settings = open(&[], built);
    assert_eq!(settings.value(PING), Some(SettingValue::Int(90)));
}

#[test]
fn bad_files_name_themselves() {
    let err = GameValues::from_files(&[("config/a.ron", "{ not ron")]).unwrap_err();
    assert!(err.starts_with("config/a.ron:"), "{err}");
    let err = GameValues::from_files(&[
        ("config/a.ron", "{ \"online.max_rtt_ms\": 90 }"),
        ("config/b.ron", "{ \"online.max_rtt_ms\": 120 }"),
    ])
    .unwrap_err();
    assert!(
        err.contains("config/b.ron") && err.contains("config/a.ron"),
        "{err}"
    );
}
