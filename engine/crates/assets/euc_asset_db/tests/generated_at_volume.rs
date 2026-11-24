//! ADB-06: a task's batch of thousands of generated props and foliage sources, through
//! creation, source hashes, duplicate detection, budget classes and one batch approval.

use std::path::PathBuf;

use euc_asset_db::{
    metrics, types, AssetDb, AssetId, ContentHash, DbSettings, ImporterMeta, MetadataMap, NewAsset,
    Origin, ProvenanceEntry, Severity, Trigger, UserId, SOURCE_HASH_CACHE_PATH,
};
use euc_reflect::settings::SettingValue;

/// Sources in the batch.
const BATCH: usize = 5_000;
/// Every 100th source is a byte-for-byte copy of the one before it.
const COPY_EVERY: usize = 100;
/// Every 250th source is over its budget class.
const OVER_EVERY: usize = 250;

struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("euc_adb06_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn bytes(i: usize) -> Vec<u8> {
    let source = if i.is_multiple_of(COPY_EVERY) {
        i - 1
    } else {
        i
    };
    format!("glTF stand-in for generated asset {source}\n").into_bytes()
}

fn path(i: usize) -> String {
    let folder = if i.is_multiple_of(2) {
        "props"
    } else {
        "foliage"
    };
    format!("{folder}/{i:04}.glb")
}

fn class(i: usize) -> &'static str {
    if i.is_multiple_of(2) {
        "prop.small"
    } else {
        "foliage.tree"
    }
}

/// Writes the batch's files and records them in one transaction, as a harness import would.
fn make_batch(root: &std::path::Path) -> AssetDb {
    for i in 1..=BATCH {
        let file = root.join(path(i));
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, bytes(i)).unwrap();
    }
    let mut db = AssetDb::open(root, DbSettings::default()).unwrap();
    let mut txn = db.write();
    for i in 1..=BATCH {
        let entry = ProvenanceEntry::new(
            ContentHash::of(&bytes(i)),
            Origin::Generated {
                model: "mesh-gen".into(),
                model_version: "1".into(),
                prompt_hash: ContentHash::of(format!("prompt {i}").as_bytes()),
                backend: "test-harness".into(),
                task: Some("T-77".into()),
                run: None,
            },
            "LicenseRef-Studio-Internal",
        );
        txn.create(NewAsset {
            path: path(i),
            type_id: types::SCENE.into(),
            importer: ImporterMeta {
                name: "gltf".into(),
                version: 1,
                ..Default::default()
            },
            budget: Some(class(i).into()),
            provenance: vec![entry],
            ..NewAsset::default()
        });
    }
    let info = txn.commit().unwrap();
    assert_eq!(info.metas_written, BATCH);
    assert_eq!(info.changed.len(), BATCH);
    db
}

fn triangles(db: &mut AssetDb) {
    for i in 1..=BATCH {
        let id = db.by_path(&path(i)).unwrap();
        let count = if i.is_multiple_of(OVER_EVERY) {
            6_000
        } else {
            1_000
        };
        let mut metadata = MetadataMap::new();
        metadata.insert(metrics::TRIANGLES.into(), SettingValue::Int(count));
        db.set_metadata(id, metadata);
    }
}

#[test]
fn a_generated_batch_at_volume() {
    let scratch = Scratch::new("batch");
    let root = scratch.0.as_path();
    drop(make_batch(root));

    // The sidecars and the sources: read and hashed once, then from the caches.
    let mut db = AssetDb::open(root, DbSettings::default()).unwrap();
    assert_eq!(db.len(), BATCH);
    let first = db.refresh_source_hashes();
    assert_eq!((first.hashed, first.cached, first.missing), (BATCH, 0, 0));
    assert!(root.join(SOURCE_HASH_CACHE_PATH).is_file());
    let mut db = AssetDb::open(root, DbSettings::default()).unwrap();
    assert_eq!(db.open_stats().cached, BATCH);
    let second = db.refresh_source_hashes();
    assert_eq!((second.hashed, second.cached), (0, BATCH));

    // Byte-identical copies: one group per copy, the older id kept.
    let groups = db.duplicates();
    assert_eq!(groups.len(), BATCH / COPY_EVERY);
    for group in &groups {
        assert_eq!(group.ids.len(), 2);
        assert!(group.ids[0] < group.ids[1]);
        assert_eq!(db.same_bytes(group.ids[1]), vec![group.ids[0]]);
    }
    let report = db.check(Trigger::OnImport, None);
    let copies: Vec<_> = report
        .results
        .iter()
        .filter(|r| r.rule == "content.duplicate")
        .collect();
    assert_eq!(copies.len(), BATCH / COPY_EVERY);
    assert!(copies.iter().all(|r| r.severity == Severity::Warning));
    let kept: Vec<AssetId> = groups.iter().map(|g| g.ids[0]).collect();
    assert!(copies.iter().all(|r| !kept.contains(&r.asset)));

    // The engine's budget classes, named in each `.meta`, with no project profiles.
    triangles(&mut db);
    let report = db.check(Trigger::PreCook, None);
    let over: Vec<_> = report
        .results
        .iter()
        .filter(|r| r.rule == "budget.profile")
        .collect();
    assert_eq!(over.len(), BATCH / OVER_EVERY, "{over:?}");
    assert!(over
        .iter()
        .all(|r| r.message.contains("prop.small") && r.severity == Severity::Warning));

    // Nothing ships before a person approves the batch; one transaction approves it all.
    let gaps = |db: &AssetDb| {
        db.check(Trigger::PreShip, None)
            .results
            .iter()
            .filter(|r| r.rule == "generated.approval")
            .count()
    };
    assert_eq!(gaps(&db), BATCH);
    let pending: Vec<(AssetId, ContentHash)> = db
        .records()
        .filter(|r| r.parent.is_none())
        .map(|r| (r.id, r.source_hash.unwrap()))
        .collect();
    let mut txn = db.write();
    for (id, hash) in &pending {
        txn.approve(*id, *hash, UserId::new("reviewer"));
    }
    assert_eq!(txn.commit().unwrap().metas_written, BATCH);
    assert_eq!(gaps(&db), 0);

    // Approvals are in the `.meta` files; a changed file is hashed again and unapproved.
    let mut db = AssetDb::open(root, DbSettings::default()).unwrap();
    let changed = path(7);
    std::fs::write(root.join(&changed), b"regenerated").unwrap();
    let third = db.refresh_source_hashes();
    assert_eq!((third.hashed, third.cached), (1, BATCH - 1));
    let report = db.check(Trigger::PreShip, None);
    let unapproved: Vec<_> = report
        .results
        .iter()
        .filter(|r| r.rule == "generated.approval")
        .collect();
    assert_eq!(unapproved.len(), 1);
    assert_eq!(unapproved[0].asset, db.by_path(&changed).unwrap());
}

#[test]
fn duplicates_follow_settings_edits_and_deletes() {
    let scratch = Scratch::new("dups");
    let root = scratch.0.as_path();
    for (name, body) in [
        ("a.png", "same"),
        ("b.png", "same"),
        ("c.png", "other"),
        ("e1.png", ""),
        ("e2.png", ""),
    ] {
        std::fs::write(root.join(name), body).unwrap();
    }
    let settings = DbSettings {
        duplicate_severity: Severity::Error,
        ..DbSettings::default()
    };
    let mut db = AssetDb::open(root, settings).unwrap();
    let mut txn = db.write();
    for name in ["a.png", "b.png", "c.png", "e1.png", "e2.png"] {
        txn.create(NewAsset {
            path: name.into(),
            type_id: types::TEXTURE.into(),
            ..NewAsset::default()
        });
    }
    txn.commit().unwrap();
    db.refresh_source_hashes();
    // Empty files are not duplicates.
    let groups = db.duplicates();
    assert_eq!(groups.len(), 1);
    let [kept, copy] = groups[0].ids[..] else {
        panic!("{groups:?}")
    };
    let report = db.check(Trigger::PreCook, None);
    let found: Vec<_> = report
        .results
        .iter()
        .filter(|r| r.rule == "content.duplicate")
        .collect();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].asset, copy);
    assert_eq!(found[0].severity, Severity::Error);
    assert!(report.blocks());
    assert!(found[0].message.contains(&db.display_path(kept)));

    // Editing the copy ends the group; deleting the kept one would too.
    std::fs::write(root.join(db.display_path(copy)), "edited").unwrap();
    db.refresh_source_hashes();
    assert!(db.duplicates().is_empty());
    db.set_source_hash(copy, db.get(kept).unwrap().source_hash.unwrap());
    assert_eq!(db.duplicates().len(), 1);
    let mut txn = db.write();
    txn.delete(kept, euc_asset_db::DeletePolicy::Forbid);
    txn.commit().unwrap();
    assert!(db.duplicates().is_empty());
    assert!(db.same_bytes(copy).is_empty());

    // A read-only open hashes but writes no cache.
    std::fs::remove_file(root.join(SOURCE_HASH_CACHE_PATH)).unwrap();
    let mut read_only = AssetDb::open_read_only(root, DbSettings::default()).unwrap();
    assert_eq!(read_only.refresh_source_hashes().hashed, 4);
    assert!(!root.join(SOURCE_HASH_CACHE_PATH).exists());
}

#[test]
fn project_profiles_replace_a_builtin_class() {
    let mut db = AssetDb::new();
    let id = {
        let mut txn = db.write();
        let id = txn.create(NewAsset {
            path: "rock.glb".into(),
            type_id: types::SCENE.into(),
            budget: Some("foliage.rock".into()),
            ..NewAsset::default()
        });
        txn.commit().unwrap();
        id
    };
    let mut metadata = MetadataMap::new();
    metadata.insert(metrics::TRIANGLES.into(), SettingValue::Int(5_000));
    db.set_metadata(id, metadata);
    let over = |db: &AssetDb| {
        db.check(Trigger::PreCook, None)
            .results
            .into_iter()
            .filter(|r| r.rule == "budget.profile")
            .collect::<Vec<_>>()
    };
    // The engine's class: 4,000 triangles.
    assert_eq!(over(&db).len(), 1);
    // The project's own `foliage.rock` allows more and is the only one checked.
    db.set_budget_profiles(
        euc_asset_db::parse_budget_profiles(
            r#"[(name: "foliage.rock", limits: [("triangles", 8000.0)], severity: Error)]"#,
            "budget_profiles.ron",
        )
        .unwrap(),
    );
    assert!(over(&db).is_empty());
    // An unknown class is still reported as missing.
    let mut txn = db.write();
    txn.set_budget(id, Some("foliage.unknown".into()));
    txn.commit().unwrap();
    let found = over(&db);
    assert_eq!(found.len(), 1);
    assert!(found[0].message.contains("foliage.unknown"));
    assert_eq!(
        euc_asset_db::builtin_budget_profiles()
            .iter()
            .map(|p| p.name.as_str())
            .collect::<Vec<_>>(),
        [
            "prop.small",
            "prop.medium",
            "prop.large",
            "foliage.tree",
            "foliage.bush",
            "foliage.rock",
            "foliage.ground_cover"
        ]
    );
}
