//! SET-06's rows: view distance, foliage, volumetrics, shadow distance, motion blur, depth of
//! field, dynamic resolution and HDR on the Graphics page.

use euc_input::DeviceFamily;
use euc_reflect::settings::{Cond, PlayerScope as Player, SettingValue, Tier};
use euc_reflect::LocKey;
use euc_settings::*;

/// The P4 rows of the spec's "Pages by phase" table.
const ROWS: [&str; 14] = [
    "foliage.impostor_distance_m",
    "geo.error_threshold_px",
    "foliage.groundcover_distance_m",
    "foliage.groundcover_density_scale",
    "r.env.cloud_mode",
    "r.env.fog_far_m",
    "r.shadow.distance_m",
    "r.post.mblur",
    "r.post.dof",
    "r.post.drs",
    "r.post.hdr_mode",
    "r.post.paper_white",
    "r.post.hdr_peak_nits",
    QUALITY_PRESET_KEY,
];

/// The rows SET-06 made player rows, with their value at Low and at Ultra.
fn tiered() -> [(&'static str, SettingValue, SettingValue); 5] {
    [
        (
            "foliage.impostor_distance_m",
            SettingValue::Int(200),
            SettingValue::Int(800),
        ),
        (
            "geo.error_threshold_px",
            SettingValue::Float(2.0),
            SettingValue::Float(0.75),
        ),
        ("r.env.cloud_mode", text("flat"), text("volumetric")),
        (
            "r.env.fog_far_m",
            SettingValue::Int(1000),
            SettingValue::Int(3000),
        ),
        (
            "r.shadow.distance_m",
            SettingValue::Int(60),
            SettingValue::Int(250),
        ),
    ]
}

fn open() -> PlayerSettings {
    PlayerSettings::open(PlayerSettingsDesc::rows(&ROWS), None).0
}

fn text(v: &str) -> SettingValue {
    SettingValue::Text(v.into())
}

fn graphics(s: &PlayerSettings) -> Vec<String> {
    s.view(Some(Page::Graphics), &[])
        .rows
        .into_iter()
        .map(|r| r.key)
        .collect()
}

#[test]
fn every_open_world_row_is_a_live_machine_row_on_the_graphics_page() {
    let mut s = open();
    s.set_display_hdr(true);
    let shown = graphics(&s);
    for key in ROWS.iter().filter(|k| **k != QUALITY_PRESET_KEY) {
        assert_eq!(Page::of(key), Page::Graphics, "{key}");
        let setting = s.store.catalogue().setting(key).unwrap();
        // Machine rows stay on the machine: roaming never carries them.
        assert_eq!(setting.player, Some(Player::Machine), "{key}");
        assert!(setting.live, "{key}");
        assert!(shown.iter().any(|k| k == key), "{key} is not shown");
    }
}

#[test]
fn geometry_and_terrain_rows_belong_on_the_graphics_page() {
    assert_eq!(Page::of("geo.error_threshold_px"), Page::Graphics);
    assert_eq!(Page::of("terrain.lod_ranges_m"), Page::Graphics);
    // Time of day and streaming are not graphics rows.
    assert_eq!(Page::of("env.time_scale"), Page::Gameplay);
    assert_eq!(Page::of("world.load_radius_l0_m"), Page::Gameplay);
}

#[test]
fn motion_blur_and_depth_of_field_start_off() {
    let s = open();
    for key in ["r.post.mblur", "r.post.dof"] {
        assert_eq!(s.store.get(key), Some(SettingValue::Bool(false)), "{key}");
    }
}

#[test]
fn each_preset_sets_the_view_distance_shadow_and_volumetric_rows() {
    let mut s = open();
    // High is the default preset, and each row's default is its High value.
    for (key, _, _) in tiered() {
        let setting = s.store.catalogue().setting(key).unwrap();
        assert_eq!(s.store.get(key), Some(setting.default.clone()), "{key}");
        assert!(setting.tiers.is_some(), "{key}");
    }
    s.store.apply_preset(Tier::Low).unwrap();
    for (key, low, _) in tiered() {
        assert_eq!(s.store.get(key), Some(low), "{key} at Low");
    }
    s.store.apply_preset(Tier::Ultra).unwrap();
    for (key, _, ultra) in tiered() {
        assert_eq!(s.store.get(key), Some(ultra), "{key} at Ultra");
    }
    // Editing one row keeps the rest at Ultra and makes the preset Custom.
    s.store
        .set("r.shadow.distance_m", SettingValue::Int(120))
        .unwrap();
    assert_eq!(
        s.store.preset(),
        QualityPreset::Custom { base: Tier::Ultra }
    );
    assert_eq!(
        s.store.get("r.env.fog_far_m"),
        Some(SettingValue::Int(3000))
    );
}

#[test]
fn hdr_rows_show_only_when_the_display_reports_hdr() {
    let mut s = open();
    assert!(!s.display_hdr());
    let shown = graphics(&s);
    for key in HDR_KEYS {
        assert!(!shown.iter().any(|k| k == key), "{key} shown on SDR");
    }
    // The rest of the page is still there.
    assert!(shown.iter().any(|k| k == "r.post.drs"));
    s.set_display_hdr(true);
    let shown = graphics(&s);
    for key in HDR_KEYS {
        assert!(shown.iter().any(|k| k == key), "{key} hidden on HDR");
    }
}

#[test]
fn settings_applied_reports_hdr_only_for_an_hdr_mode() {
    let mut s = open();
    s.set_display_hdr(true);
    let hdr = |s: &PlayerSettings| s.applied(&[], DeviceFamily::KeyboardMouse).hdr;
    assert!(!hdr(&s), "SDR is the default and is not HDR");
    s.store.set("r.post.hdr_mode", text("hdr10")).unwrap();
    assert!(hdr(&s));
    s.store.set("r.post.hdr_mode", text("scrgb")).unwrap();
    assert!(hdr(&s));
    s.store.set("r.post.hdr_mode", text("sdr")).unwrap();
    assert!(!hdr(&s));
}

#[test]
fn competitive_rules_still_pin_the_cloud_row() {
    let mut s = open();
    s.store.apply_preset(Tier::Ultra).unwrap();
    let reason = LocKey::from_id("mode.competitive.locked");
    let competitive = Cond::On("gameplay.competitive".into());
    let locks = SessionLocks::from_rules(s.store.catalogue(), |c| *c == competitive, reason);
    s.set_locks(locks);
    let row = s
        .view(Some(Page::Graphics), &[])
        .rows
        .into_iter()
        .find(|r| r.key == "r.env.cloud_mode")
        .unwrap();
    assert!(row.locked);
    assert_eq!(s.store.get("r.env.cloud_mode"), Some(text("flat")));
    assert!(s.store.set("r.env.cloud_mode", text("volumetric")).is_err());
    // The player's Ultra choice comes back when the mode ends.
    s.store.clear_locks();
    assert_eq!(s.store.get("r.env.cloud_mode"), Some(text("volumetric")));
}

#[test]
fn a_phone_gets_its_own_values_in_rows_the_game_shows_and_rows_it_does_not() {
    const SCALE: &str = "r.post.scale";
    let hidden = PlayerSettingsDesc::rows(&[QUALITY_PRESET_KEY]);
    let mut s = PlayerSettings::open(hidden, None).0;
    assert_eq!(s.value(SCALE), None, "its owner keeps its default");
    s.store.apply_preset(Tier::Phone).unwrap();
    assert_eq!(s.value(SCALE), Some(SettingValue::Float(0.5)));
    assert_eq!(s.value("r.gi.ao"), Some(text("off")));
    assert_eq!(
        s.value("r.shadow.keep_still"),
        Some(SettingValue::Bool(true))
    );
    // A row with no phone value stays its owner's, which runs at Low.
    assert_eq!(s.value("r.env.cloud_mode"), None);
    assert_eq!(renderer_tier(s.quality()), renderer_tier(Tier::Low));

    // The desktop's default is a choice of its own on a phone, and the phone's is not saved.
    let rows = [QUALITY_PRESET_KEY, SCALE];
    let mut s = PlayerSettings::open(PlayerSettingsDesc::rows(&rows), None).0;
    s.store.apply_preset(Tier::Phone).unwrap();
    s.store.set(SCALE, SettingValue::Float(0.67)).unwrap();
    assert_eq!(s.value(SCALE), Some(SettingValue::Float(0.67)));
    s.store.set(SCALE, SettingValue::Float(0.5)).unwrap();
    s.store.apply_preset(Tier::High).unwrap();
    assert_eq!(s.value(SCALE), Some(SettingValue::Float(0.67)));
}

#[test]
fn a_first_launch_on_a_phone_starts_on_phone() {
    let mut s = open();
    let facts = AdapterFacts {
        phone: true,
        ..AdapterFacts::default()
    };
    assert_eq!(s.first_launch(Some(&facts)).unwrap(), Some(Tier::Phone));
    assert_eq!(s.quality(), Tier::Phone);
}

#[test]
fn a_hidden_row_phone_gave_a_value_follows_the_next_preset() {
    const DISTANCE: &str = "r.shadow.distance_m";
    let hidden = PlayerSettingsDesc::rows(&[QUALITY_PRESET_KEY]);
    let mut s = PlayerSettings::open(hidden, None).0;
    s.store.apply_preset(Tier::Phone).unwrap();
    assert_eq!(s.value(DISTANCE), Some(SettingValue::Int(40)));
    s.store.apply_preset(Tier::High).unwrap();
    assert_eq!(s.value(DISTANCE), Some(SettingValue::Int(150)));
    // One Phone never gave a value stays its owner's.
    assert_eq!(s.value("r.env.cloud_mode"), None);
}

#[test]
fn choosing_phone_again_clears_edits_to_the_rows_it_gives_values() {
    const SCALE: &str = "r.post.scale";
    let mut s = open();
    s.store.set(SCALE, SettingValue::Float(0.9)).unwrap();
    let before = s.store.quality_edits();
    s.store.apply_preset(Tier::Phone).unwrap();
    assert_eq!(s.store.get(SCALE), Some(SettingValue::Float(0.5)));
    // On Phone the row is part of the quality chosen.
    s.store.set(SCALE, SettingValue::Float(0.8)).unwrap();
    s.store.reset(SCALE).unwrap();
    assert_eq!(s.store.quality_edits(), before + 3);
    s.store.apply_preset(Tier::High).unwrap();
    s.store.set(SCALE, SettingValue::Float(0.8)).unwrap();
    assert_eq!(s.store.quality_edits(), before + 4);
}
