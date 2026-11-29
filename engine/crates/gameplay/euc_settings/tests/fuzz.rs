//! VER-07: fuzz targets for this crate's decoders (`euc_verify_harness::fuzz`). One test, so the
//! counting allocator measures one input at a time. `cargo test` runs a short smoke; the nightly
//! `xtask fuzz` runs each target for longer with a new seed.
//!
//! The texts read from outside the game: a game's `config/<module>.ron` values (read from a
//! folder by `GameValues::read_dir`, whose text half is `GameValues::from_files`), a roaming copy
//! of the profile from the player's account, and a profile backup.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use euc_memory::CountingAllocator;
use euc_reflect::settings::{Catalogue, ModuleSettings, SettingValue};
use euc_settings::{GameValues, SettingsStore};
use euc_verify_harness::fuzz::{round_trip, AllocProbe, Fuzzer, Target};

#[global_allocator]
static GLOBAL: CountingAllocator = CountingAllocator::new();

const PROBE: AllocProbe = AllocProbe {
    reset: || GLOBAL.reset_largest(),
    largest: || GLOBAL.largest_allocation(),
};

/// Every module's settings file under `docs/game-engine/modules/`, as tests/settings.rs reads it.
fn catalogue() -> Catalogue {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../../docs/game-engine/modules");
    let mut groups: Vec<PathBuf> = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.is_dir())
        .collect();
    groups.sort();
    let mut modules = Vec::new();
    for group in groups {
        let mut files: Vec<PathBuf> = std::fs::read_dir(group)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.to_string_lossy().ends_with(".settings.ron"))
            .collect();
        files.sort();
        for file in files {
            let text = std::fs::read_to_string(&file).unwrap();
            modules.push(ModuleSettings::from_ron(&text).unwrap());
        }
    }
    Catalogue::new(modules)
}

fn text(bytes: &[u8]) -> std::borrow::Cow<'_, str> {
    String::from_utf8_lossy(bytes)
}

fn store(catalogue: &Catalogue) -> SettingsStore {
    let mut store = SettingsStore::new(catalogue.clone());
    store.set_clock(Some(100));
    store
}

fn seeds(texts: &[&str]) -> Vec<Vec<u8>> {
    texts.iter().map(|t| t.as_bytes().to_vec()).collect()
}

#[test]
fn fuzz_decoders() {
    let catalogue = catalogue();
    let game_values = seeds(&[
        "{}",
        include_str!("fixtures/game_config/online-services.ron"),
        r#"// saved by the studio
{
    "ui.scale": 1.25,
    "snd.music_db": -6.0,
    "ui.subtitles.speaker_names": false,
    "plat.window_mode": "windowed",
}"#,
    ]);
    // A roaming copy as `export_roaming` writes it, and one carrying rows that do not roam.
    let mut home = store(&catalogue);
    home.set("ui.subtitles.size", SettingValue::Int(150))
        .unwrap();
    home.set("snd.music_db", SettingValue::Float(-6.0)).unwrap();
    let exported = home.export_roaming().unwrap();
    let roaming = seeds(&[
        "(schema_version: 1, values: {}, stamps: {})",
        &exported,
        r#"(
            schema_version: 1,
            resolution: "3840x2160",
            values: { "plat.resolution": "3840x2160", "r.post.sharpen": 1.0, "ui.subtitles.speaker_names": false },
            stamps: { "accessibility": 999, "display": 999, "graphics": 999 },
        )"#,
    ]);
    let profiles = seeds(&[
        "(schema_version: 1, values: {})",
        &home.export_profile().unwrap(),
        r#"(schema_version: 1, values: { "telemetry.consent": "unasked", "ui.scale": 2.0 })"#,
    ]);
    for seed in &game_values {
        assert!(GameValues::from_files(&[("a.ron", &text(seed))]).is_ok());
    }
    for seed in &roaming {
        assert!(store(&catalogue).import_roaming(&text(seed)).is_ok());
    }
    for seed in &profiles {
        assert!(store(&catalogue).import_profile(&text(seed)).is_ok());
    }
    // One store, shared: a store is costly to make (its catalogue), and every import below
    // starts from an empty profile, so each input sees the same store.
    let shared = RefCell::new(store(&catalogue));
    let empty = "(schema_version: 1, values: {})";
    let shared = Rc::new(shared);
    let (r1, r2, r3) = (shared.clone(), shared.clone(), shared);
    Fuzzer::new(Some(PROBE))
        .target(Target::new(
            "settings_game_values",
            game_values,
            move |bytes| {
                // The same text as two module files: a key in both is an error, not a panic.
                let t = text(bytes);
                let _ = GameValues::from_files(&[("a.ron", &t), ("b.ron", &t)]);
                if let Ok(values) = GameValues::from_files(&[("a.ron", &t)]) {
                    let mut store = r1.borrow_mut();
                    let _ = store.set_game_values(values.values());
                    let _ = store.resolved();
                    store.set_game_values(&Default::default());
                }
            },
        ))
        .target(Target::new("settings_roaming", roaming, move |bytes| {
            let mut store = r2.borrow_mut();
            store.import_profile(empty).unwrap();
            if store.import_roaming(&text(bytes)).is_ok() {
                let again = store.export_roaming().unwrap();
                assert!(store.import_roaming(&again).is_ok());
            }
        }))
        .target(Target::new("settings_profile", profiles, move |bytes| {
            round_trip(
                bytes,
                |b| {
                    let mut store = r3.borrow_mut();
                    store
                        .import_profile(&text(b))
                        .map(|_| store.export_profile().unwrap())
                },
                |exported| exported.clone().into_bytes(),
            );
        }))
        .run_or_panic();
}
