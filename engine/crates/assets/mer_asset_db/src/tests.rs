use std::path::PathBuf;

use mer_reflect::settings::{SettingValue, Values};

use super::*;

/// A fresh folder under the system temp dir, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("mer_asset_db_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self, rel: &str, bytes: &[u8]) {
        let path = self.0.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn importer(name: &str) -> ImporterMeta {
    ImporterMeta {
        name: name.into(),
        version: 1,
        ..Default::default()
    }
}

fn generated(bytes: &[u8], task: &str) -> ProvenanceEntry {
    ProvenanceEntry::new(
        ContentHash::of(bytes),
        Origin::Generated {
            model: "test-model".into(),
            model_version: "1".into(),
            prompt_hash: ContentHash::of(b"a prompt"),
            backend: "claude-code".into(),
            task: Some(task.into()),
            run: None,
        },
        "LicenseRef-Studio-Internal",
    )
}

fn human(bytes: &[u8]) -> ProvenanceEntry {
    ProvenanceEntry::new(
        ContentHash::of(bytes),
        Origin::Human {
            user: UserId::new("u:alice"),
            tool: Some("blender".into()),
        },
        "CC0-1.0",
    )
}

#[test]
fn path_ids_are_stable_and_lookup_waits_for_assignment() {
    let mut db = AssetDb::new();
    assert_eq!(db.lookup_path("sprites/coin.png"), None);
    let id = db.assign_path("sprites/coin.png");
    assert_ne!(id, AssetId::NONE);
    assert_eq!(id, AssetId::from_path("sprites/coin.png"));
    assert_eq!(db.lookup_path("sprites/coin.png"), Some(id));
    assert_eq!(db.assign_path("sprites/coin.png"), id);
    assert_ne!(AssetId::from_path("sprites/other.png"), id);
}

#[test]
fn legacy_dependencies_search_and_validate() {
    let mut db = AssetDb::new();
    let parent = db.assign_path("meshes/box.gltf");
    let child = db.assign_path("meshes/box.bin");
    db.set_dependencies(parent, vec![child]);
    assert_eq!(db.dependencies(parent), [child]);
    assert!(db.validate().is_empty());
    db.set_dependencies(parent, vec![AssetId(99)]);
    assert!(matches!(
        db.validate().as_slice(),
        [ValidationIssue::MissingDependency { .. }]
    ));
    db.assign_path("");
    assert!(db.validate().contains(&ValidationIssue::EmptyPath));
    assert_eq!(db.search("box"), ["meshes/box.bin", "meshes/box.gltf"]);
}

#[test]
fn sidecars_round_trip_through_open() {
    let dir = Scratch::new("open");
    dir.file("props/crane_jib.glb", b"glb bytes");
    dir.file("sfx/splash.wav", b"wav bytes");
    let mut db = AssetDb::open(&dir.0, DbSettings::default()).unwrap();
    assert!(db.is_empty());
    let mut txn = db.write();
    let jib = txn.create(NewAsset {
        path: "props/crane_jib.glb".into(),
        type_id: types::SCENE.into(),
        importer: importer("gltf"),
        tags: vec!["steel".into(), "crane".into()],
        description: Some("The jib of a test crane".into()),
        budget: Some("prop.large".into()),
        provenance: vec![human(b"glb bytes")],
    });
    let splash = txn.create(NewAsset {
        path: "sfx/splash.wav".into(),
        type_id: types::AUDIO.into(),
        importer: importer("wav"),
        ..Default::default()
    });
    txn.set_references(
        jib,
        &[DeclaredRef {
            id: splash,
            kind: EdgeKind::Soft,
        }],
    );
    let info = txn.commit().unwrap();
    assert_eq!(info.metas_written, 2);
    assert!(dir.0.join("props/crane_jib.glb.meta").is_file());
    assert_eq!(db.graph().dependencies(jib, EdgeMask::SOFT), [splash]);

    let again = AssetDb::open(&dir.0, DbSettings::default()).unwrap();
    assert!(again.problems().is_empty(), "{:?}", again.problems());
    assert_eq!(again.by_path("props/crane_jib.glb"), Some(jib));
    let record = again.get(jib).unwrap();
    assert_eq!(record.tags, ["crane", "steel"]);
    assert_eq!(record.budget.as_deref(), Some("prop.large"));
    assert_eq!(record.provenance.entries.len(), 1);
    assert_eq!(again.graph().dependents(splash, EdgeMask::ALL), [jib]);
    assert_eq!(
        again.search_text("jib", &AssetQuery::default(), 5)[0].id,
        jib
    );
}

#[test]
fn moves_keep_ids_and_redirect_old_paths() {
    let dir = Scratch::new("move");
    dir.file("a/truck.png", b"png");
    let mut db = AssetDb::open(&dir.0, DbSettings::default()).unwrap();
    let id = db
        .ensure_source("a/truck.png", types::TEXTURE, importer("png"))
        .unwrap();
    assert_eq!(
        db.ensure_source("a/truck.png", types::TEXTURE, importer("png"))
            .unwrap(),
        id,
        "a second call finds the sidecar"
    );
    let mut txn = db.write();
    txn.move_to(id, "b/lorry.png");
    txn.commit().unwrap();
    assert!(dir.0.join("b/lorry.png").is_file());
    assert!(dir.0.join("b/lorry.png.meta").is_file());
    assert!(!dir.0.join("a/truck.png.meta").exists());
    assert_eq!(db.by_path("b/lorry.png"), Some(id));
    assert_eq!(db.by_path("a/truck.png"), Some(id), "redirect");
    assert_eq!(db.get(id).unwrap().name, "lorry.png");
    let reopened = AssetDb::open(&dir.0, DbSettings::default()).unwrap();
    assert_eq!(reopened.by_path("b/lorry.png"), Some(id));
    assert!(db
        .take_changes()
        .iter()
        .any(|change| matches!(change, AssetRecordChanged::Moved { .. })));
}

#[test]
fn duplicate_ids_get_a_new_id_and_a_warning() {
    let dir = Scratch::new("dupe");
    dir.file("one.png", b"1");
    dir.file("two.png", b"2");
    let id = AssetId::new_v7();
    let meta = MetaFile::new(id, types::TEXTURE, importer("png"));
    meta.write(&dir.0.join("one.png.meta")).unwrap();
    meta.write(&dir.0.join("two.png.meta")).unwrap();
    dir.file("orphan.png.meta", meta.to_text().unwrap().as_bytes());
    let db = AssetDb::open(&dir.0, DbSettings::default()).unwrap();
    assert_eq!(db.by_path("one.png"), Some(id));
    let other = db.by_path("two.png").unwrap();
    assert_ne!(other, id);
    assert_eq!(db.problems().len(), 2, "{:?}", db.problems());
    assert_eq!(db.get(other).unwrap().validation[0].rule, "ids.duplicate");
    let rewritten = MetaFile::read(&dir.0.join("two.png.meta")).unwrap();
    assert_eq!(rewritten.id, other);
}

#[test]
fn unapproved_generated_content_blocks_release_until_approved() {
    let dir = Scratch::new("approve");
    let bytes = b"generated mesh bytes";
    dir.file("props/hook.glb", bytes);
    let mut db = AssetDb::open(&dir.0, DbSettings::default()).unwrap();
    let mut txn = db.write();
    let id = txn.create(NewAsset {
        path: "props/hook.glb".into(),
        type_id: types::SCENE.into(),
        importer: importer("gltf"),
        provenance: vec![generated(bytes, "T-12")],
        ..Default::default()
    });
    txn.commit().unwrap();
    db.set_source_hash(id, ContentHash::of(bytes));

    let dev = db.validate_assets(Trigger::PreCook, None);
    assert!(!dev.blocks(), "dev cooks warn: {:?}", dev.results);
    assert_eq!(dev.worst(), Some(Severity::Warning));
    let ship = db.validate_assets(Trigger::PreShip, None);
    assert!(ship.blocks());
    let blocker = ship
        .results
        .iter()
        .find(|result| result.rule == "generated.approval")
        .unwrap();
    assert_eq!(blocker.severity, Severity::ShipBlocker);
    assert!(blocker.message.contains("T-12"), "{}", blocker.message);

    // Approving other bytes is refused; approving these clears the gate.
    let mut txn = db.write();
    txn.approve(id, ContentHash::of(b"other"), UserId::new("u:bob"));
    assert!(matches!(txn.commit(), Err(AssetDbError::Approval(_))));
    let mut txn = db.write();
    txn.approve(id, ContentHash::of(bytes), UserId::new("u:bob"));
    txn.commit().unwrap();
    assert!(!db.validate_assets(Trigger::PreShip, None).blocks());
    let reopened = AssetDb::open(&dir.0, DbSettings::default()).unwrap();
    let entry = &reopened.get(id).unwrap().provenance.entries[0];
    assert_eq!(entry.approved_by, Some(UserId::new("u:bob")));

    // A second approver cannot replace the first.
    let mut txn = db.write();
    txn.approve(id, ContentHash::of(bytes), UserId::new("u:carol"));
    assert!(txn.commit().is_err());

    // Editing the bytes after approval needs a new approval.
    let changed = b"edited by hand";
    db.set_source_hash(id, ContentHash::of(changed));
    assert!(db.validate_assets(Trigger::PreShip, None).blocks());
    let mut txn = db.write();
    txn.append_provenance(id, human(changed));
    txn.commit().unwrap();
    assert!(!db.validate_assets(Trigger::PreShip, None).blocks());
}

#[test]
fn rules_cover_licence_consent_cycles_and_dev_references() {
    let mut db = AssetDb::new();
    let a = db.assign_path("dev/debug_cube.png");
    let b = db.assign_path("art/hero.png");
    let c = db.assign_path("art/voice.wav");
    let mut txn = db.write();
    let voice = txn.create(NewAsset {
        path: "art/voice.wav".into(),
        type_id: types::AUDIO.into(),
        importer: importer("wav"),
        tags: vec!["voice".into()],
        provenance: vec![human(b"voice")],
        ..Default::default()
    });
    let hero = txn.create(NewAsset {
        path: "art/hero.png".into(),
        type_id: types::TEXTURE.into(),
        importer: importer("png"),
        ..Default::default()
    });
    txn.commit().unwrap();
    assert_ne!(voice, c, "a sidecar replaces the path id");
    assert_ne!(hero, b);
    db.set_source_hash(hero, ContentHash::of(b"hero"));
    db.set_source_hash(voice, ContentHash::of(b"voice"));
    db.set_edges(hero, &[(a, EdgeKind::Hard), (voice, EdgeKind::Hard)]);
    db.set_edges(voice, &[(hero, EdgeKind::Hard)]);
    let report = db.validate_assets(Trigger::PreShip, None);
    let rules = |id| -> Vec<String> {
        report
            .for_asset(id)
            .map(|result| result.rule.clone())
            .collect()
    };
    let hero_rules = rules(hero);
    assert!(hero_rules.contains(&"licence.required".to_string()));
    assert!(hero_rules.contains(&"deps.dev_only".to_string()));
    assert!(hero_rules.contains(&"deps.hard_cycle".to_string()));
    assert!(rules(voice).contains(&"consent.required".to_string()));
    let page = db.query(&AssetQuery {
        validation: Some(Severity::ShipBlocker),
        ..Default::default()
    });
    assert_eq!(page.items, [hero]);
}

#[test]
fn budget_profiles_check_metrics_and_sub_assets() {
    let profiles = parse_budget_profiles(
        r#"[
            (name: "prop.large", asset_types: ["mer.mesh"], limits: [("triangles", 100.0)]),
            (name: "texture.hero", asset_types: ["mer.texture"], limits: [("texture_px", 2048.0)], severity: Warning),
        ]"#,
        "budget_profiles.ron",
    )
    .unwrap();
    assert!(
        parse_budget_profiles(r#"[(name: "a", limits: []), (name: "a", limits: [])]"#, "x")
            .is_err()
    );
    let mut db = AssetDb::new();
    db.set_budget_profiles(profiles);
    let mut txn = db.write();
    let scene = txn.create(NewAsset {
        path: "props/crane.glb".into(),
        type_id: types::SCENE.into(),
        importer: importer("gltf"),
        budget: Some("prop.large".into()),
        ..Default::default()
    });
    let tex = txn.create(NewAsset {
        path: "props/crane.png".into(),
        type_id: types::TEXTURE.into(),
        importer: importer("png"),
        ..Default::default()
    });
    txn.commit().unwrap();
    let sub = db.sub_path("mesh", 0, "Body", true);
    assert_eq!(sub, "mesh/Body");
    let mesh = db.upsert_sub_asset(scene, &sub, types::MESH, "Body");
    assert_eq!(mesh, AssetId::derive(scene, "mesh/Body"));
    assert_eq!(db.display_path(mesh), "props/crane.glb#mesh/Body");
    let mut metrics = MetadataMap::new();
    metrics.insert(metrics::TRIANGLES.into(), SettingValue::Int(500));
    db.set_metadata(mesh, metrics);
    let mut px = MetadataMap::new();
    px.insert(metrics::TEXTURE_PX.into(), SettingValue::Int(4096));
    db.set_metadata(tex, px);
    let report = db.validate_assets(Trigger::OnImport, None);
    let over: Vec<_> = report
        .results
        .iter()
        .filter(|result| result.rule == "budget.profile")
        .collect();
    assert_eq!(over.len(), 2, "{over:?}");
    assert!(over
        .iter()
        .any(|r| r.asset == mesh && r.severity == Severity::Error));
    assert!(over
        .iter()
        .any(|r| r.asset == tex && r.severity == Severity::Warning));
    assert_eq!(db.children(scene), [mesh]);
    db.retain_sub_assets(scene, &Default::default());
    assert!(db.get(mesh).is_none());
}

#[test]
fn queries_filter_and_page() {
    let mut db = AssetDb::new();
    let mut txn = db.write();
    let mut ids = Vec::new();
    for n in 0..5 {
        ids.push(txn.create(NewAsset {
            path: format!("sfx/hit_{n}.wav"),
            type_id: types::AUDIO.into(),
            importer: importer("wav"),
            tags: if n % 2 == 0 {
                vec!["loud".into()]
            } else {
                vec![]
            },
            provenance: vec![if n == 4 {
                generated(b"x", "T-1")
            } else {
                human(b"x")
            }],
            ..Default::default()
        }));
    }
    txn.create(NewAsset {
        path: "art/hit.png".into(),
        type_id: types::TEXTURE.into(),
        importer: importer("png"),
        ..Default::default()
    });
    txn.commit().unwrap();
    let page = db.query(&AssetQuery {
        types: vec![types::AUDIO.into()],
        limit: 2,
        ..Default::default()
    });
    assert_eq!(page.total, 5);
    assert_eq!(page.items, ids[..2]);
    assert_eq!(page.next_offset, Some(2));
    let loud = db.query(&AssetQuery {
        tags_all: vec!["loud".into()],
        ..Default::default()
    });
    assert_eq!(loud.total, 3);
    let made = db.query(&AssetQuery {
        origin: Some(OriginKind::Generated),
        ..Default::default()
    });
    assert_eq!(made.items, [ids[4]]);
    let words = db.search_text(
        "hit",
        &AssetQuery {
            path_prefix: Some("art/".into()),
            ..Default::default()
        },
        10,
    );
    assert_eq!(words.len(), 1);
    assert_eq!(db.query(&AssetQuery::default()).total, 6);
}

#[test]
fn deletes_refuse_referenced_assets_unless_forced() {
    let dir = Scratch::new("delete");
    dir.file("a.png", b"a");
    dir.file("b.mat", b"b");
    let mut db = AssetDb::open(&dir.0, DbSettings::default()).unwrap();
    let a = db
        .ensure_source("a.png", types::TEXTURE, importer("png"))
        .unwrap();
    let b = db
        .ensure_source("b.mat", types::MATERIAL, importer("mat"))
        .unwrap();
    db.set_edges(b, &[(a, EdgeKind::Hard)]);
    let mut txn = db.write();
    txn.delete(a, DeletePolicy::Forbid);
    assert!(matches!(
        txn.commit(),
        Err(AssetDbError::StillReferenced(_, 1))
    ));
    assert!(db.get(a).is_some(), "a failed commit changes nothing");
    let mut txn = db.write();
    txn.delete(a, DeletePolicy::Force);
    txn.commit().unwrap();
    assert!(db.get(a).is_none());
    assert!(!dir.0.join("a.png.meta").exists());
    let report = db.validate_assets(Trigger::OnSave, Some(&[b]));
    assert_eq!(report.results[0].rule, "deps.missing");
}

#[test]
fn settings_come_from_saved_values() {
    let values = Values::from_ron(
        r#"{ "assetdb.sub_asset_id_policy": "stable_index", "assetdb.validate_on_save": false }"#,
    )
    .unwrap();
    let settings = DbSettings::from_values(&values);
    assert_eq!(settings.sub_asset_id_policy, SubAssetIdPolicy::StableIndex);
    assert!(!settings.validate_on_save);
    assert_eq!(
        settings
            .sub_asset_id_policy
            .sub_path("mesh", 3, "Body", true),
        "mesh/#3"
    );
    assert_eq!(
        SubAssetIdPolicy::NodeName.sub_path("mesh", 3, "Body", false),
        "mesh/#3",
        "duplicate names fall back to the index"
    );
    let mut db = AssetDb::new();
    db.settings = settings;
    let mut txn = db.write();
    txn.create(NewAsset {
        path: "x.wav".into(),
        type_id: types::AUDIO.into(),
        importer: importer("wav"),
        ..Default::default()
    });
    assert_eq!(txn.commit().unwrap().on_save, None);
}
