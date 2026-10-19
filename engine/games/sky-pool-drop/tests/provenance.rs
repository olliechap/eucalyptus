//! The asset database holds where every content file came from, and agrees with the
//! per-file list beside the files (`content/assets.json`, read with `content/CREDITS.md`).
//! Every source the pipeline cooks falls under a budget profile.

use std::path::{Path, PathBuf};

use euc_asset_db::{
    is_spdx_expression, parse_budget_profiles, AssetDb, ContentHash, DbSettings, Origin,
    SourceList, BUDGET_PROFILES_PATH, SOURCE_LIST_FILE,
};
use euc_asset_pipeline::{importer_for, scan_assets};

fn game() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).to_path_buf()
}

fn content() -> PathBuf {
    game().join("content")
}

fn db() -> AssetDb {
    let db = AssetDb::open(&content(), DbSettings::default()).unwrap();
    assert!(db.problems().is_empty(), "{:?}", db.problems());
    db
}

#[test]
fn the_database_agrees_with_the_source_list() {
    let list = SourceList::load(&content().join(SOURCE_LIST_FILE)).unwrap();
    assert!(content().join("CREDITS.md").is_file());
    let problems = db().check_source_list(&list);
    assert!(
        problems.is_empty(),
        "the .meta files and {SOURCE_LIST_FILE} disagree; after changing a listed file, update \
         its row and run `eucalyptus-cook provenance import --project games/sky-pool-drop`:\n{}",
        problems.join("\n")
    );
}

#[test]
fn every_source_says_where_it_came_from() {
    let db = db();
    let mut sources = 0;
    for record in db.records().filter(|r| r.parent.is_none()) {
        let path = record.source_path.clone().unwrap_or_default();
        let bytes = std::fs::read(content().join(&path)).unwrap();
        // The entry for the file's current bytes: a changed file needs a new one, or a
        // release cook refuses it for want of a licence.
        let entry = record
            .provenance
            .for_hash(ContentHash::of(&bytes))
            .unwrap_or_else(|| {
                panic!(
                    "{path} has no provenance for its current bytes; for the game's own data run \
                     `eucalyptus-cook provenance agent --project games/sky-pool-drop --role \
                     \"game developer\" --run \"commit <sha>\" --licence CC0-1.0 {path}`"
                )
            });
        assert!(
            is_spdx_expression(&entry.licence),
            "{path}: {}",
            entry.licence
        );
        match &entry.origin {
            // Downloaded: CC0 throughout, and the display font under the OFL.
            Origin::ThirdParty { source_url, .. } => {
                assert!(source_url.starts_with("https://"), "{path}: {source_url}");
                let allowed = if path.starts_with("fonts/") {
                    "OFL-1.1"
                } else {
                    "CC0-1.0"
                };
                assert_eq!(entry.licence, allowed, "{path}");
            }
            // The game's own data, written for it.
            Origin::Agent { run, .. } => {
                assert!(!run.is_empty(), "{path}");
                assert_eq!(entry.licence, "CC0-1.0", "{path}");
            }
            other => panic!("{path}: unexpected origin {other:?}"),
        }
        sources += 1;
    }
    // Every file the pipeline imports has a .meta, so nothing cooks without provenance.
    for file in scan_assets(&content()).files {
        let rel = euc_asset_db::relative(&content(), &file).unwrap();
        if importer_for(&rel).is_some() {
            assert!(db.by_path(&rel).is_some(), "{rel} has no .meta");
        }
    }
    assert!(sources >= 138, "{sources}");
}

#[test]
fn every_cooked_source_has_a_budget_profile() {
    let path = game().join(BUDGET_PROFILES_PATH);
    let text = std::fs::read_to_string(&path).unwrap();
    let profiles = parse_budget_profiles(&text, &path.display().to_string()).unwrap();
    let db = db();
    for record in db.records().filter(|r| r.parent.is_none()) {
        let path = record.source_path.as_deref().unwrap_or_default();
        if importer_for(path).is_none() {
            continue;
        }
        let covered: Vec<&str> = profiles
            .iter()
            .filter(|p| p.selects(&record.type_id, Some(path)))
            .map(|p| p.name.as_str())
            .collect();
        assert_eq!(covered.len(), 1, "{path} is under {covered:?}");
    }
}
