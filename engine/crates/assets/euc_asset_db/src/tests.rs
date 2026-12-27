use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use euc_reflect::settings::{SettingValue, Values};

use super::*;

/// A fresh folder under the system temp dir, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("euc_asset_db_{name}_{}", std::process::id()));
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
fn read_only_open_writes_nothing() {
    let dir = Scratch::new("read_only");
    dir.file("one.png", b"1");
    dir.file("two.png", b"2");
    let id = AssetId::new_v7();
    let meta = MetaFile::new(id, types::TEXTURE, importer("png"));
    meta.write(&dir.0.join("one.png.meta")).unwrap();
    meta.write(&dir.0.join("two.png.meta")).unwrap();
    let before = std::fs::read(dir.0.join("two.png.meta")).unwrap();
    let db = AssetDb::open_read_only(&dir.0, DbSettings::default()).unwrap();
    assert_eq!(db.by_path("one.png"), Some(id));
    assert_ne!(db.by_path("two.png"), Some(id), "a fresh id in memory");
    assert_eq!(db.problems().len(), 1, "{:?}", db.problems());
    assert_eq!(std::fs::read(dir.0.join("two.png.meta")).unwrap(), before);
    assert!(!dir.0.join(CACHE_PATH).exists());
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
            (name: "prop.large", asset_types: ["euc.mesh"], limits: [("triangles", 100.0)]),
            (name: "texture.hero", asset_types: ["euc.texture"], limits: [("texture_px", 2048.0)], severity: Warning),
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

/// Extracted metadata is searchable, and both search indexes follow every kind of change
/// (ADB-11).
#[test]
fn search_follows_metadata_moves_and_deletes() {
    let dir = Scratch::new("search-follows");
    dir.file("art/HDRDawnSky.png", b"png");
    dir.file("art/StoneWall_LOD0.glb", b"glb");
    let mut db = AssetDb::open(&dir.0, DbSettings::default()).unwrap();
    let by_path = db.assign_path("art/HDRDawnSky.png");
    let sky = db
        .ensure_source("art/HDRDawnSky.png", types::TEXTURE, importer("png"))
        .unwrap();
    assert_ne!(by_path, sky, "the sidecar's id takes the path id's place");
    let wall = db
        .ensure_source("art/StoneWall_LOD0.glb", types::SCENE, importer("gltf"))
        .unwrap();
    let text = |db: &AssetDb, words: &str| -> Vec<AssetId> {
        let hits = db.search_text(words, &AssetQuery::default(), 10);
        hits.iter().map(|hit| hit.id).collect()
    };
    let fuzzy = |db: &AssetDb, words: &str| -> Vec<AssetId> {
        let hits = db.search_fuzzy(words, &AssetQuery::default(), 10);
        hits.iter().map(|hit| hit.id).collect()
    };
    assert_eq!(text(&db, "hdr sky"), [sky]);
    assert_eq!(text(&db, "stone lod0"), [wall]);
    assert_eq!(fuzzy(&db, "hdrdwnsky"), [sky]);
    assert_eq!(fuzzy(&db, "stonewal"), [wall]);

    let metadata = |px: i64| {
        MetadataMap::from([
            (metrics::TEXTURE_PX.to_string(), SettingValue::Int(px)),
            (metrics::WIDTH.to_string(), SettingValue::Float(px as f64)),
            (metrics::HEIGHT.to_string(), SettingValue::Int(512)),
            (metrics::SOURCE_BYTES.to_string(), SettingValue::Int(77_777)),
            (
                "projection".to_string(),
                SettingValue::Text("latlong".into()),
            ),
            ("tiled".to_string(), SettingValue::Bool(true)),
            ("cut".to_string(), SettingValue::Bool(false)),
        ])
    };
    db.set_metadata(sky, metadata(2048));
    for words in ["sky 2048px", "2k sky", "2048x512", "latlong", "tiled"] {
        assert_eq!(text(&db, words), [sky], "{words}");
    }
    for words in ["77777", "cut", "projection"] {
        assert!(text(&db, words).is_empty(), "{words}");
    }
    db.set_metadata(sky, metadata(1000));
    assert!(text(&db, "2048px").is_empty());
    assert_eq!(text(&db, "1000px"), [sky]);
    db.set_metadata(
        wall,
        MetadataMap::from([
            (metrics::TRIANGLES.to_string(), SettingValue::Int(1200)),
            (metrics::CLIP_SECONDS.to_string(), SettingValue::Float(11.6)),
            (metrics::BONES.to_string(), SettingValue::Float(f64::NAN)),
        ]),
    );
    assert_eq!(text(&db, "1200 triangles 12s"), [wall]);
    assert!(text(&db, "bones").is_empty());

    let mut txn = db.write();
    txn.move_to(wall, "art/BrickArch.glb");
    txn.commit().unwrap();
    assert!(text(&db, "stone").is_empty());
    assert!(fuzzy(&db, "stonewall").is_empty());
    assert_eq!(fuzzy(&db, "brikarch"), [wall]);
    assert_eq!(text(&db, "arch 1200"), [wall], "metadata stays");
    let only_textures = AssetQuery {
        types: vec![types::TEXTURE.into()],
        ..Default::default()
    };
    assert!(db.search_fuzzy("brickarch", &only_textures, 10).is_empty());
    let mut txn = db.write();
    txn.delete(wall, DeletePolicy::Forbid);
    txn.commit().unwrap();
    assert!(text(&db, "brick").is_empty() && fuzzy(&db, "brickarch").is_empty());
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

fn third_party(bytes: &[u8], url: &str, licence: &str) -> ProvenanceEntry {
    let mut entry = ProvenanceEntry::new(
        ContentHash::of(bytes),
        Origin::ThirdParty {
            source_url: url.into(),
            vendor: vendor_of(url),
        },
        licence,
    );
    entry.attribution = Some("Kenney".into());
    entry
}

#[test]
fn third_party_content_needs_a_source_a_licence_and_an_approval_to_ship() {
    let dir = Scratch::new("third_party");
    let bytes = b"downloaded chair";
    dir.file("props/chair.glb", bytes);
    dir.file("props/stool.glb", b"stool");
    let mut db = AssetDb::open(&dir.0, DbSettings::default()).unwrap();
    let mut txn = db.write();
    let chair = txn.create(NewAsset {
        path: "props/chair.glb".into(),
        type_id: types::SCENE.into(),
        importer: importer("gltf"),
        provenance: vec![third_party(
            bytes,
            "https://kenney.nl/assets/furniture-kit",
            "CC0-1.0",
        )],
        ..Default::default()
    });
    let stool = txn.create(NewAsset {
        path: "props/stool.glb".into(),
        type_id: types::SCENE.into(),
        importer: importer("gltf"),
        provenance: vec![third_party(b"stool", " ", "free to use")],
        ..Default::default()
    });
    txn.commit().unwrap();
    db.set_source_hash(chair, ContentHash::of(bytes));
    db.set_source_hash(stool, ContentHash::of(b"stool"));

    let rule = |report: &ValidationReport, id: AssetId| -> Vec<(Severity, String)> {
        report
            .for_asset(id)
            .filter(|r| r.rule == "provenance.third_party")
            .map(|r| (r.severity, r.message.clone()))
            .collect()
    };
    let dev = db.validate_assets(Trigger::PreCook, None);
    let chair_dev = rule(&dev, chair);
    assert_eq!(chair_dev.len(), 1, "{chair_dev:?}");
    assert_eq!(chair_dev[0].0, Severity::Info);
    let stool_dev = rule(&dev, stool);
    assert!(stool_dev
        .iter()
        .any(|(s, m)| *s == Severity::Error && m.contains("source URL")));
    assert!(stool_dev
        .iter()
        .any(|(s, m)| *s == Severity::Error && m.contains("SPDX")));

    let ship = db.check(Trigger::PreShip, Some(&[chair]));
    assert!(ship.blocks());
    assert_eq!(rule(&ship, chair)[0].0, Severity::ShipBlocker);

    // A person approves the downloaded bytes; then they ship.
    let mut txn = db.write();
    txn.approve(chair, ContentHash::of(bytes), UserId::new("Ollie"));
    txn.commit().unwrap();
    assert!(!db.check(Trigger::PreShip, Some(&[chair])).blocks());
    let reopened = AssetDb::open(&dir.0, DbSettings::default()).unwrap();
    let entry = &reopened.get(chair).unwrap().provenance.entries[0];
    assert_eq!(entry.approved_by, Some(UserId::new("Ollie")));
    assert!(entry.approved_at_unix_ms.is_some());

    // A person's own work has nothing to approve.
    dir.file("art/sketch.png", b"sketch");
    let mut txn = db.write();
    let sketch = txn.create(NewAsset {
        path: "art/sketch.png".into(),
        type_id: types::TEXTURE.into(),
        importer: importer("png"),
        provenance: vec![human(b"sketch")],
        ..Default::default()
    });
    txn.commit().unwrap();
    let mut txn = db.write();
    txn.approve(sketch, ContentHash::of(b"sketch"), UserId::new("Ollie"));
    assert!(matches!(txn.commit(), Err(AssetDbError::Approval(_))));
}

#[test]
fn budget_profiles_select_by_type_and_path() {
    let profiles = parse_budget_profiles(
        r#"[
            (name: "character.hero", asset_types: ["euc.scene"], paths: ["meshes/hero/"], limits: [("triangles", 100.0), ("bones", 70.0)]),
            (name: "sound", asset_types: ["euc.audio"], limits: [("audio_seconds", 30.0)]),
            (name: "anything.under.ui", paths: ["ui/"], limits: [("source_bytes", 10.0)], severity: Warning),
            (name: "named.only", limits: [("source_bytes", 1.0)]),
        ]"#,
        "budget_profiles.ron",
    )
    .unwrap();
    let hero = &profiles[0];
    assert!(hero.selects(types::SCENE, Some("meshes/hero/hero.glb")));
    assert!(!hero.selects(types::SCENE, Some("meshes/crowd/a.glb")));
    assert!(!hero.selects(types::TEXTURE, Some("meshes/hero/skin.png")));
    assert!(profiles[1].selects(types::AUDIO, None));
    assert!(profiles[2].selects(types::DATA, Some("ui/strings.ron")));
    assert!(!profiles[3].selects(types::DATA, Some("ui/strings.ron")));

    let mut db = AssetDb::new();
    db.set_budget_profiles(profiles);
    let mut txn = db.write();
    let mut create = |path: &str, type_id: &str| {
        txn.create(NewAsset {
            path: path.into(),
            type_id: type_id.into(),
            importer: importer("x"),
            ..Default::default()
        })
    };
    let man = create("meshes/hero/hero.glb", types::SCENE);
    let crowd = create("meshes/crowd/a.glb", types::SCENE);
    let wind = create("sounds/wind.wav", types::AUDIO);
    let strings = create("ui/strings.ron", types::DATA);
    txn.commit().unwrap();
    let set = |db: &mut AssetDb, id, key: &str, value: f64| {
        let mut map = db.get(id).unwrap().metadata.clone();
        map.insert(key.into(), SettingValue::Float(value));
        db.set_metadata(id, map);
    };
    set(&mut db, man, metrics::TRIANGLES, 500.0);
    set(&mut db, man, metrics::BONES, 65.0);
    set(&mut db, crowd, metrics::TRIANGLES, 500.0);
    set(&mut db, wind, metrics::AUDIO_SECONDS, 31.5);
    set(&mut db, strings, metrics::SOURCE_BYTES, 40.0);
    let report = db.check(Trigger::PreCook, None);
    let over = |id| -> Vec<String> {
        report
            .for_asset(id)
            .filter(|r| r.rule == "budget.profile")
            .map(|r| r.message.clone())
            .collect()
    };
    let hero_over = over(man);
    assert_eq!(hero_over.len(), 1, "{hero_over:?}");
    assert!(hero_over[0].contains("character.hero"));
    assert!(over(crowd).is_empty());
    assert!(over(wind)[0].contains("audio_seconds 31.5 is over 30"));
    assert_eq!(over(strings).len(), 1);
}

#[test]
fn a_source_list_imports_as_third_party_provenance_and_stays_consistent() {
    let dir = Scratch::new("source_list");
    dir.file("meshes/chair.glb", b"chair bytes");
    dir.file("fonts/Display.ttf", b"font bytes");
    let sha = |bytes: &[u8]| -> String {
        use sha2::Digest;
        sha2::Sha256::digest(bytes)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    };
    let list_text = format!(
        r#"{{
        "generated": "2026-10-16",
        "set": "test set",
        "files": [
          {{"path": "meshes/chair.glb", "kind": "model", "what": "a deck chair",
            "source_url": "https://kenney.nl/assets/furniture-kit", "download_url": "https://kenney.nl/x.zip",
            "author": "Kenney (www.kenney.nl)", "licence": "CC0 1.0 Universal", "licence_stated": "License.txt",
            "sha256": "{}", "bytes": 11, "changes": "", "notes": "", "triangles": 12}},
          {{"path": "fonts/Display.ttf", "kind": "font", "what": "display font",
            "source_url": "https://fonts.google.com/specimen/Barlow", "author": "The Barlow Project Authors",
            "licence": "SIL Open Font License 1.1", "sha256": "{}", "bytes": 10}}
        ]}}"#,
        sha(b"chair bytes"),
        sha(b"font bytes")
    );
    let list = SourceList::parse(&list_text, "assets.json").unwrap();
    let mut db = AssetDb::open(&dir.0, DbSettings::default()).unwrap();
    assert_eq!(db.check_source_list(&list).len(), 2, "no .meta yet");
    let type_of = |path: &str| -> (String, ImporterMeta) {
        if path.ends_with(".glb") {
            (types::SCENE.into(), importer("gltf"))
        } else {
            (types::FILE.into(), importer("file"))
        }
    };
    let import = db.import_source_list(&list, &type_of).unwrap();
    assert_eq!(import.created.len(), 2);
    assert!(db.check_source_list(&list).is_empty());

    let chair = db.by_path("meshes/chair.glb").unwrap();
    let record = db.get(chair).unwrap();
    assert_eq!(record.description.as_deref(), Some("a deck chair"));
    assert_eq!(record.tags, ["model", "third-party"]);
    let entry = &record.provenance.entries[0];
    assert_eq!(entry.licence, "CC0-1.0");
    assert_eq!(entry.attribution.as_deref(), Some("Kenney (www.kenney.nl)"));
    assert_eq!(entry.at_unix_ms, 1_792_108_800_000);
    assert_eq!(
        entry.origin,
        Origin::ThirdParty {
            source_url: "https://kenney.nl/assets/furniture-kit".into(),
            vendor: Some("kenney.nl".into()),
        }
    );
    let font = db.by_path("fonts/Display.ttf").unwrap();
    assert_eq!(
        db.get(font).unwrap().provenance.entries[0].licence,
        "OFL-1.1"
    );

    // A second import changes nothing; the .meta files read back the same.
    let meta = std::fs::read(dir.0.join("meshes/chair.glb.meta")).unwrap();
    let again = db.import_source_list(&list, &type_of).unwrap();
    assert_eq!(again.unchanged, 2);
    assert!(again.created.is_empty() && again.appended.is_empty());
    let reopened = AssetDb::open(&dir.0, DbSettings::default()).unwrap();
    assert!(reopened.check_source_list(&list).is_empty());
    assert_eq!(
        std::fs::read(dir.0.join("meshes/chair.glb.meta")).unwrap(),
        meta
    );

    // The list and the database disagree: a changed licence, changed bytes, an unlisted file.
    let mut relicensed = list.clone();
    relicensed.files[0].licence = "CC BY 4.0".into();
    let problems = reopened.check_source_list(&relicensed);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("CC-BY-4.0"), "{}", problems[0]);
    let mut short = list.clone();
    short.files.remove(1);
    let problems = reopened.check_source_list(&short);
    assert!(problems[0].contains("fonts/Display.ttf has third-party provenance but is not in"));
    dir.file("meshes/chair.glb", b"chair bytes, edited");
    let problems = reopened.check_source_list(&list);
    assert!(
        problems[0].contains("bytes; the list says 11"),
        "{problems:?}"
    );
    let mut db = AssetDb::open(&dir.0, DbSettings::default()).unwrap();
    assert!(db.import_source_list(&list, &type_of).is_err());
    let mut unknown = list.clone();
    unknown.files[1].licence = "free for any use".into();
    dir.file("meshes/chair.glb", b"chair bytes");
    assert!(db.import_source_list(&unknown, &type_of).is_err());
}

/// The fixture for the credits: third-party sources (one with two versions), a person's asset, a
/// generated one, a CC-BY download an agent then edited, an author spelt in two cases, and a
/// carriage return inside a source URL.
fn credits_fixture(dir: &Scratch) -> AssetDb {
    let mut db = AssetDb::open(&dir.0, DbSettings::default()).unwrap();
    let mut txn = db.write();
    let mut font = third_party(
        b"font",
        "https://fonts.google.com/specimen/Barlow",
        "OFL-1.1",
    );
    font.attribution = Some("The Barlow Project Authors".into());
    let mut old_chair = third_party(b"chair v1", "https://kenney.nl/assets/old-kit", "CC0-1.0");
    old_chair.at_unix_ms = 1;
    let mut tree = third_party(b"tree", "https://quaternius.itch.io/trees", "CC0-1.0");
    tree.attribution = None;
    // A CC-BY download, then an agent's edit of it as `eucalyptus-cook provenance agent` records
    // one: the licence carried over, no attribution, and an agent origin.
    let mut banner = third_party(b"banner", "https://example.org/banners", "CC-BY-4.0");
    banner.attribution = Some("Ada Banner".into());
    banner.at_unix_ms = 1;
    let banner_edit = ProvenanceEntry::new(
        ContentHash::of(b"banner, recoloured"),
        Origin::Agent {
            role: "art".into(),
            run: "run-1".into(),
            task: Some("T-2".into()),
        },
        "CC-BY-4.0",
    );
    // The same author in lower case.
    let mut crate_ = third_party(b"crate", "https://kenney.nl/assets/crates", "CC0-1.0");
    crate_.attribution = Some("kenney".into());
    for (path, provenance) in [
        (
            "props/chair.glb",
            vec![
                old_chair,
                third_party(
                    b"chair v2",
                    "https://kenney.nl/assets/furniture-kit",
                    "CC0-1.0",
                ),
            ],
        ),
        ("fonts/Barlow.ttf", vec![font]),
        (
            "props/table.glb",
            vec![third_party(
                b"table",
                "https://kenney.nl/assets/furniture-kit\r| table",
                "CC0-1.0",
            )],
        ),
        ("nature/tree.glb", vec![tree]),
        ("ui/banner.png", vec![banner, banner_edit]),
        ("props/crate.glb", vec![crate_]),
        ("props/lamp.glb", vec![human(b"lamp")]),
        ("props/sign.png", vec![generated(b"sign", "T-1")]),
    ] {
        dir.file(path, path.as_bytes());
        txn.create(NewAsset {
            path: path.into(),
            type_id: types::SCENE.into(),
            importer: importer("gltf"),
            provenance,
            ..Default::default()
        });
    }
    txn.commit().unwrap();
    db
}

#[test]
fn credits_lists_every_third_party_asset_once() {
    let dir = Scratch::new("credits");
    let db = credits_fixture(&dir);
    let list = credits(&db);
    let assets: Vec<&str> = list.iter().map(|c| c.asset.as_str()).collect();
    assert_eq!(
        assets,
        [
            "ui/banner.png",
            "props/chair.glb",
            "props/table.glb",
            "props/crate.glb",
            "nature/tree.glb",
            "fonts/Barlow.ttf"
        ],
        "by author ignoring case, then its spelling, then path; no person's or generated asset"
    );
    // The agent's edit of the CC-BY banner keeps the download's credit, marked adapted.
    assert_eq!(list[0].author, "Ada Banner");
    assert_eq!(list[0].licence, "CC-BY-4.0");
    assert_eq!(list[0].source_url, "https://example.org/banners");
    assert!(list[0].adapted);
    assert!(list[1..].iter().all(|credit| !credit.adapted));
    // The chair's latest version credits its current page.
    assert_eq!(list[1].source_url, "https://kenney.nl/assets/furniture-kit");
    // "Kenney" and "kenney" sit together, the exact spelling breaking the tie.
    assert_eq!(list[3].author, "kenney");
    // No attribution: the vendor is the author.
    assert_eq!(list[4].author, "quaternius.itch.io");
}

/// An asset downloaded twice (a new version of the pack) and then edited is credited from the
/// later download, marked adapted.
#[test]
fn an_edited_asset_is_credited_from_its_latest_download() {
    let dir = Scratch::new("credits_latest");
    let mut db = AssetDb::open(&dir.0, DbSettings::default()).unwrap();
    let mut txn = db.write();
    let mut v1 = third_party(b"rock v1", "https://example.org/rocks-1", "CC-BY-3.0");
    v1.attribution = Some("Old Name".into());
    v1.at_unix_ms = 1;
    let mut v2 = third_party(b"rock v2", "https://example.org/rocks-2", "CC-BY-4.0");
    v2.attribution = Some("New Name".into());
    v2.at_unix_ms = 2;
    let mut edit = human(b"rock, edited");
    edit.at_unix_ms = 3;
    dir.file("nature/rock.glb", b"nature/rock.glb");
    txn.create(NewAsset {
        path: "nature/rock.glb".into(),
        type_id: types::SCENE.into(),
        importer: importer("gltf"),
        provenance: vec![v1, v2, edit],
        ..Default::default()
    });
    txn.commit().unwrap();
    let list = credits(&db);
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].author, "New Name");
    assert_eq!(list[0].licence, "CC-BY-4.0");
    assert_eq!(list[0].source_url, "https://example.org/rocks-2");
    assert!(list[0].adapted);
}

#[test]
fn credits_markdown_matches_its_golden() {
    let dir = Scratch::new("credits_golden");
    let db = credits_fixture(&dir);
    let md = credits_markdown("Test Game", &credits(&db));
    let golden = "# Credits

Test Game uses 6 third-party assets by 4 authors. This file is generated from the asset database by `eucalyptus-cook provenance credits`; do not edit it by hand.

## Ada Banner

| Asset | Licence | Source |
|---|---|---|
| ui/banner.png (adapted) | CC-BY-4.0 | https://example.org/banners |

## Kenney

| Asset | Licence | Source |
|---|---|---|
| props/chair.glb | CC0-1.0 | https://kenney.nl/assets/furniture-kit |
| props/table.glb | CC0-1.0 | https://kenney.nl/assets/furniture-kit \\| table |
| props/crate.glb | CC0-1.0 | https://kenney.nl/assets/crates |

## quaternius.itch.io

| Asset | Licence | Source |
|---|---|---|
| nature/tree.glb | CC0-1.0 | https://quaternius.itch.io/trees |

## The Barlow Project Authors

| Asset | Licence | Source |
|---|---|---|
| fonts/Barlow.ttf | OFL-1.1 | https://fonts.google.com/specimen/Barlow |
";
    assert_eq!(md, golden);
    // One line per row: no CR or LF from provenance gets into a cell.
    assert!(!md.contains('\r'));
    // Reopening the database gives the same bytes.
    let reopened = AssetDb::open(&dir.0, DbSettings::default()).unwrap();
    assert_eq!(credits_markdown("Test Game", &credits(&reopened)), md);
}

// ----- the index cache -----

/// An old modification time, so a file written by the test reads as older than any cache.
fn age(path: &std::path::Path, secs: u64) {
    let file = std::fs::File::options().write(true).open(path).unwrap();
    file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
        .unwrap();
}

/// A source file and its sidecar with `tag`, both made old.
fn sidecar(scratch: &Scratch, rel: &str, id: AssetId, tag: &str, secs: u64) {
    scratch.file(rel, rel.as_bytes());
    let mut meta = MetaFile::new(id, "texture", importer("png"));
    meta.tags = vec![tag.to_string()];
    let path = scratch.0.join(format!("{rel}.{META_EXTENSION}"));
    meta.write(&path).unwrap();
    age(&path, secs);
}

/// Everything an open builds that callers can see, in a comparable form.
fn snapshot(db: &AssetDb) -> Vec<(String, AssetId, Vec<String>)> {
    db.records()
        .map(|r| {
            (
                r.source_path.clone().unwrap_or_default(),
                r.id,
                r.tags.clone(),
            )
        })
        .collect()
}

fn rebuilt(root: &std::path::Path) -> AssetDb {
    let _ = std::fs::remove_file(root.join(CACHE_PATH));
    let db = AssetDb::open(root, DbSettings::default()).unwrap();
    assert!(!db.open_stats().cache_valid);
    db
}

#[test]
fn cached_open_equals_rebuild() {
    let scratch = Scratch::new("cache_property");
    let root = scratch.0.clone();
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = move |n: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % n
    };
    let mut live: Vec<String> = Vec::new();
    for i in 0..8 {
        let rel = format!("t/{i}.png");
        sidecar(&scratch, &rel, AssetId::new_v7(), "a", 1_000 + i);
        live.push(rel);
    }
    let mut made = 8;
    for round in 0..40u64 {
        // Open with the cache from the last round, then rebuild from the sidecars alone.
        let cached = AssetDb::open(&root, DbSettings::default()).unwrap();
        let fresh = snapshot(&cached);
        assert_eq!(fresh, snapshot(&rebuilt(&root)), "round {round}");
        // Put the cache back as the cached open wrote it, then edit at random.
        AssetDb::open(&root, DbSettings::default()).unwrap();
        match next(4) {
            0 if !live.is_empty() => {
                // Retag: same size, a different modification time.
                let rel = live[next(live.len() as u64) as usize].clone();
                let path = root.join(format!("{rel}.{META_EXTENSION}"));
                let mut meta = MetaFile::read(&path).unwrap();
                meta.tags = vec![["b", "c", "d"][next(3) as usize].to_string()];
                meta.write(&path).unwrap();
                age(&path, 5_000 + round);
            }
            1 if !live.is_empty() => {
                let rel = live.remove(next(live.len() as u64) as usize);
                std::fs::remove_file(root.join(format!("{rel}.{META_EXTENSION}"))).unwrap();
            }
            2 => {
                let rel = format!("t/new{made}.png");
                made += 1;
                sidecar(&scratch, &rel, AssetId::new_v7(), "n", 7_000 + round);
                live.push(rel);
            }
            _ => {
                // A retag that keeps the size and is written now, in the cache's clock tick.
                if let Some(rel) = live.first().cloned() {
                    let path = root.join(format!("{rel}.{META_EXTENSION}"));
                    let mut meta = MetaFile::read(&path).unwrap();
                    meta.tags = vec![["x", "y"][next(2) as usize].to_string()];
                    meta.write(&path).unwrap();
                }
            }
        }
    }
}

#[test]
fn corrupt_cache_rebuilds() {
    let scratch = Scratch::new("cache_corrupt");
    for i in 0..5 {
        sidecar(
            &scratch,
            &format!("t/{i}.png"),
            AssetId::new_v7(),
            "a",
            100 + i,
        );
    }
    let first = AssetDb::open(&scratch.0, DbSettings::default()).unwrap();
    let cache = scratch.0.join(CACHE_PATH);
    let mut bytes = std::fs::read(&cache).unwrap();
    let last = bytes.len() - 2;
    bytes[last] ^= 0x55;
    std::fs::write(&cache, &bytes).unwrap();
    let again = AssetDb::open(&scratch.0, DbSettings::default()).unwrap();
    let stats = again.open_stats();
    assert!(!stats.cache_valid);
    assert_eq!((stats.cached, stats.read), (0, 5));
    assert_eq!(snapshot(&first), snapshot(&again));
    // The open wrote a good cache again; a cache of another version is ignored too.
    let mut bytes = std::fs::read(&cache).unwrap();
    assert!(
        AssetDb::open(&scratch.0, DbSettings::default())
            .unwrap()
            .open_stats()
            .cache_valid
    );
    bytes[8] = 99;
    std::fs::write(&cache, &bytes).unwrap();
    assert!(
        !AssetDb::open(&scratch.0, DbSettings::default())
            .unwrap()
            .open_stats()
            .cache_valid
    );
    std::fs::write(&cache, b"short").unwrap();
    let short = AssetDb::open(&scratch.0, DbSettings::default()).unwrap();
    assert_eq!(snapshot(&short), snapshot(&first));
}

#[test]
fn changed_meta_is_reread() {
    let scratch = Scratch::new("cache_changed");
    let ids: Vec<AssetId> = (0..4).map(|_| AssetId::new_v7()).collect();
    for (i, id) in ids.iter().enumerate() {
        sidecar(&scratch, &format!("t/{i}.png"), *id, "a", 100 + i as u64);
    }
    let first = AssetDb::open(&scratch.0, DbSettings::default()).unwrap();
    assert_eq!(first.open_stats().read, 4);
    let second = AssetDb::open(&scratch.0, DbSettings::default()).unwrap();
    assert_eq!(
        (second.open_stats().cached, second.open_stats().read),
        (4, 0)
    );
    // Same size, a new tag and a new time: read again, and the new tag is what the index has.
    let path = scratch.0.join(format!("t/2.png.{META_EXTENSION}"));
    let mut meta = MetaFile::read(&path).unwrap();
    meta.tags = vec!["z".into()];
    meta.write(&path).unwrap();
    age(&path, 900);
    let third = AssetDb::open(&scratch.0, DbSettings::default()).unwrap();
    assert_eq!((third.open_stats().cached, third.open_stats().read), (3, 1));
    assert_eq!(third.get(ids[2]).unwrap().tags, vec!["z".to_string()]);
}

/// ADB-15: metadata a cook extracted is in the index cache with the hash of the bytes it came
/// from, and an open has it, searchable, for as long as the source has those bytes.
#[test]
fn extracted_metadata_is_cached_until_its_source_changes() {
    let scratch = Scratch::new("cache_metadata");
    let root = scratch.0.clone();
    let rel = |name: &str| format!("t/{name}.png");
    let names = [
        "same",
        "touched",
        "edited",
        "retagged",
        "reimported",
        "racy",
    ];
    let ids: Vec<AssetId> = names.iter().map(|_| AssetId::new_v7()).collect();
    for (name, id) in names.iter().zip(&ids) {
        sidecar(&scratch, &rel(name), *id, "a", 100);
        std::fs::write(root.join(rel(name)), name).unwrap();
        age(&root.join(rel(name)), 100);
    }
    // One whose time is not yet over, so a later write could leave it as it is.
    let ahead = 10_000_000_000;
    age(&root.join(rel("racy")), ahead);
    let metadata = |px: i64| {
        MetadataMap::from([
            (metrics::TEXTURE_PX.to_string(), SettingValue::Int(px)),
            (metrics::WIDTH.to_string(), SettingValue::Float(px as f64)),
            (metrics::AUDIO_SECONDS.to_string(), SettingValue::Float(0.1)),
            ("projection".to_string(), SettingValue::Text("a b".into())),
        ])
    };
    let mut db = AssetDb::open(&root, DbSettings::default()).unwrap();
    for (name, id) in names.iter().zip(&ids) {
        db.hash_source_file(*id, &root.join(rel(name))).unwrap();
        db.set_metadata(*id, metadata(2048));
    }
    let part = db.upsert_sub_asset(ids[0], "part", types::TEXTURE, "part");
    db.set_metadata(part, metadata(512));
    db.save_index();
    let written = std::fs::read(root.join(CACHE_PATH)).unwrap();
    db.save_index();
    assert!(written == std::fs::read(root.join(CACHE_PATH)).unwrap());

    let found = |db: &AssetDb| -> BTreeSet<AssetId> {
        let hits = db.search_text("2048px", &AssetQuery::default(), 10);
        hits.iter().map(|hit| hit.id).collect()
    };
    let of = |picked: &[usize]| -> BTreeSet<AssetId> { picked.iter().map(|i| ids[*i]).collect() };
    let again = AssetDb::open_read_only(&root, DbSettings::default()).unwrap();
    assert_eq!((again.open_stats().cached, again.open_stats().read), (6, 0));
    assert_eq!(found(&again), of(&[0, 1, 2, 3, 4, 5]));
    assert_eq!(again.get(ids[0]).unwrap().metadata, metadata(2048));

    age(&root.join(rel("touched")), 200);
    std::fs::write(root.join(rel("edited")), "EDITED").unwrap();
    age(&root.join(rel("edited")), 200);
    std::fs::write(root.join(rel("racy")), "RACY").unwrap();
    age(&root.join(rel("racy")), ahead);
    sidecar(&scratch, &rel("retagged"), ids[3], "b", 200);
    std::fs::write(root.join(rel("retagged")), "retagged").unwrap();
    age(&root.join(rel("retagged")), 200);
    let path = root.join(format!("{}.{META_EXTENSION}", rel("reimported")));
    let mut meta = MetaFile::read(&path).unwrap();
    meta.importer
        .settings
        .insert("max_px".into(), SettingValue::Int(256));
    meta.write(&path).unwrap();
    age(&path, 200);
    // Twice: the first open writes what it settled.
    for _ in 0..2 {
        let db = AssetDb::open(&root, DbSettings::default()).unwrap();
        assert_eq!(found(&db), of(&[0, 1, 3]));
        assert!(db.get(ids[2]).unwrap().metadata.is_empty());
        assert_eq!(db.get(ids[3]).unwrap().tags, ["b"]);
    }

    // In one session too: other bytes drop it, a rename does not, and a refresh saves both.
    let mut db = AssetDb::open(&root, DbSettings::default()).unwrap();
    db.set_source_hash(ids[0], ContentHash::of(b"same"));
    assert_eq!(found(&db), of(&[0, 1, 3]), "the bytes it came from");
    std::fs::write(root.join(rel("same")), "other").unwrap();
    for ext in ["", ".meta"] {
        let at = |name: &str| root.join(format!("{}{ext}", rel(name)));
        std::fs::rename(at("touched"), at("renamed")).unwrap();
    }
    db.refresh_paths(&[rel("same"), rel("renamed"), rel("touched")]);
    assert_eq!(found(&db), of(&[1, 3]));
    let again = AssetDb::open_read_only(&root, DbSettings::default()).unwrap();
    assert_eq!(again.open_stats().read, 0);
    assert_eq!(found(&again), of(&[1, 3]));
    db.set_source_hash(ids[1], ContentHash::of(b"new bytes"));
    assert_eq!(found(&db), of(&[3]));

    // Nobody knows what bytes this came from, so it is not saved.
    let mut db = AssetDb::open(&root, DbSettings::default()).unwrap();
    db.set_metadata(ids[4], metadata(2048));
    assert_eq!(found(&db), of(&[1, 3, 4]));
    db.save_index();
    let again = AssetDb::open_read_only(&root, DbSettings::default()).unwrap();
    assert_eq!(found(&again), of(&[1, 3]));
}

#[test]
fn agent_write_records_agent_provenance() {
    let dir = Scratch::new("agent_write");
    dir.file("data/items.ron", b"(items: [])");
    let mut db = AssetDb::open(&dir.0, DbSettings::default()).unwrap();
    let agent = || Origin::Agent {
        role: "claude-code".into(),
        run: "run-1".into(),
        task: Some("GAME-07".into()),
    };
    let asset = || NewAsset {
        path: "data/items.ron".into(),
        type_id: types::DATA.into(),
        importer: importer("ron"),
        ..NewAsset::default()
    };
    let first = ContentHash::of(b"(items: [])");
    let (id, added) = db
        .record_write(asset(), first, agent(), "LicenseRef-Studio-Internal")
        .unwrap();
    assert!(added);
    let record = db.get(id).unwrap();
    let entry = record.provenance.latest().unwrap();
    assert_eq!(entry.produced, first);
    assert_eq!(entry.origin, agent());
    assert_eq!(
        entry.approved_by, None,
        "recording a write never approves it"
    );
    // The same bytes again add nothing; new bytes add an entry to the same record.
    assert_eq!(
        db.record_write(asset(), first, agent(), "LicenseRef-Studio-Internal")
            .unwrap(),
        (id, false)
    );
    let second = ContentHash::of(b"(items: [1])");
    assert_eq!(
        db.record_write(asset(), second, agent(), "LicenseRef-Studio-Internal")
            .unwrap(),
        (id, true)
    );
    // The `.meta` holds both entries for the next open.
    let reopened = AssetDb::open(&dir.0, DbSettings::default()).unwrap();
    let entries = &reopened.get(id).unwrap().provenance.entries;
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1].produced, second);
}

/// ADB-10: `content_write_target`'s plain cases, on every platform.
#[test]
fn content_write_target_keeps_writes_in_the_content_folder() {
    let dir = Scratch::new("write_target");
    let root = dir.0.join("content");
    std::fs::create_dir_all(root.join("props")).unwrap();
    // Inside, in a folder that exists and in folders still to make.
    content_write_target(&root, &root.join("props/a.glb.meta")).unwrap();
    content_write_target(&root, &root.join("new/deeper/a.glb.meta")).unwrap();
    // Out through `..`, and a path not under the root at all.
    for full in [root.join("../escaped.meta"), dir.0.join("elsewhere.meta")] {
        match content_write_target(&root, &full) {
            Err(AssetDbError::WriteRefused { reason, .. }) => {
                assert!(reason.contains("leads out"), "{reason}")
            }
            other => panic!("{} was not refused: {other:?}", full.display()),
        }
    }
    // `..` below a folder that does not exist yet (#751 review B1), and below one that does.
    // (A `.` part never reaches the check: `Path` drops it, and it leads nowhere.)
    for rel in ["nope/../../x.meta", "nope/../x.meta", "props/../../x.meta"] {
        assert!(
            matches!(
                content_write_target(&root, &root.join(rel)),
                Err(AssetDbError::WriteRefused { .. })
            ),
            "{rel} was not refused"
        );
    }
    // A root that does not exist refuses rather than guessing.
    assert!(matches!(
        content_write_target(&dir.0.join("missing"), &dir.0.join("missing/a.meta")),
        Err(AssetDbError::WriteRefused { .. })
    ));
}

/// ADB-10: a source under a folder that links out of the content gets no `.meta` written
/// outside, and a folder that links to another folder inside still saves.
#[cfg(unix)]
#[test]
fn a_meta_is_never_written_through_a_folder_linked_out_of_the_content() {
    let dir = Scratch::new("meta_link");
    let root = dir.0.join("content");
    let outside = dir.0.join("outside");
    std::fs::create_dir_all(root.join("real")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("crate.png"), b"png").unwrap();
    std::fs::write(root.join("real/ok.png"), b"png").unwrap();
    std::os::unix::fs::symlink(&outside, root.join("out")).unwrap();
    std::os::unix::fs::symlink(root.join("real"), root.join("in")).unwrap();

    let mut db = AssetDb::open(&root, DbSettings::default()).unwrap();
    let mut txn = db.write();
    txn.create(NewAsset {
        path: "out/crate.png".into(),
        type_id: types::TEXTURE.into(),
        importer: importer("png"),
        ..Default::default()
    });
    match txn.commit() {
        Err(AssetDbError::WriteRefused { reason, .. }) => {
            assert!(reason.contains("leads out"), "{reason}")
        }
        other => panic!("the linked-out sidecar was not refused: {other:?}"),
    }
    let written: Vec<_> = std::fs::read_dir(&outside)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(written, ["crate.png"], "nothing new outside the content");

    let mut db = AssetDb::open(&root, DbSettings::default()).unwrap();
    let mut txn = db.write();
    let ok = txn.create(NewAsset {
        path: "in/ok.png".into(),
        type_id: types::TEXTURE.into(),
        importer: importer("png"),
        ..Default::default()
    });
    txn.commit().unwrap();
    assert!(root.join("real/ok.png.meta").is_file());

    // A move out through the link is refused before anything on disk changes.
    let mut db = AssetDb::open(&root, DbSettings::default()).unwrap();
    let mut txn = db.write();
    txn.move_to(ok, "out/moved.png");
    assert!(matches!(
        txn.commit(),
        Err(AssetDbError::WriteRefused { .. })
    ));
    assert!(root.join("real/ok.png").is_file());
    assert!(root.join("real/ok.png.meta").is_file());
    assert!(!outside.join("moved.png").exists());
}

/// ADB-10: a link where the sidecar goes, live or dangling, is not replaced.
#[cfg(unix)]
#[test]
fn a_meta_never_replaces_a_link() {
    let dir = Scratch::new("meta_over_link");
    let root = dir.0.join("content");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.png"), b"png").unwrap();
    std::fs::write(dir.0.join("victim"), b"keep").unwrap();
    for target in [dir.0.join("victim"), dir.0.join("nowhere")] {
        let _ = std::fs::remove_file(root.join("a.png.meta"));
        std::os::unix::fs::symlink(&target, root.join("a.png.meta")).unwrap();
        assert!(matches!(
            content_write_target(&root, &root.join("a.png.meta")),
            Err(AssetDbError::WriteRefused { .. })
        ));
    }
    assert_eq!(std::fs::read(dir.0.join("victim")).unwrap(), b"keep");
}

/// #751 review B1, S2: a created or moved path with `..` below a folder that does not exist is
/// refused before anything is staged, and a commit whose second op is refused moves and writes
/// nothing for its first. On every platform: no links needed.
#[test]
fn dot_dot_paths_are_refused_before_a_commit_touches_anything() {
    let dir = Scratch::new("dot_dot");
    let root = dir.0.join("content");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("a.png"), b"png").unwrap();
    let mut db = AssetDb::open(&root, DbSettings::default()).unwrap();
    let mut txn = db.write();
    let a = txn.create(NewAsset {
        path: "a.png".into(),
        type_id: types::TEXTURE.into(),
        importer: importer("png"),
        ..Default::default()
    });
    txn.commit().unwrap();
    let outside = || {
        let mut names: Vec<_> = std::fs::read_dir(&dir.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    let content = || {
        let mut names: Vec<_> = std::fs::read_dir(&root)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    let (outside_before, content_before) = (outside(), content());

    let mut txn = db.write();
    txn.create(NewAsset {
        path: "zz/../../created.png".into(),
        type_id: types::TEXTURE.into(),
        importer: importer("png"),
        ..Default::default()
    });
    assert!(matches!(
        txn.commit(),
        Err(AssetDbError::WriteRefused { .. })
    ));

    let mut txn = db.write();
    txn.move_to(a, "nope/../../moved.png");
    assert!(matches!(
        txn.commit(),
        Err(AssetDbError::WriteRefused { .. })
    ));

    // Two ops: a good move first, a refused create second. Neither happens.
    let mut txn = db.write();
    txn.move_to(a, "b/a.png");
    txn.create(NewAsset {
        path: "../escaped.png".into(),
        type_id: types::TEXTURE.into(),
        importer: importer("png"),
        ..Default::default()
    });
    assert!(matches!(
        txn.commit(),
        Err(AssetDbError::WriteRefused { .. })
    ));

    assert_eq!(
        outside(),
        outside_before,
        "nothing new beside the content folder"
    );
    assert_eq!(
        content(),
        content_before,
        "nothing moved or made in the content folder"
    );
    assert!(root.join("a.png.meta").is_file());
    assert_eq!(
        db.get(a).and_then(|r| r.source_path.clone()).as_deref(),
        Some("a.png")
    );
}

// ----- cycle upkeep (ADB-07) -----

/// Whether `deps.hard_cycle` is reported on `id` by a fresh on-save check.
fn on_hard_cycle(db: &AssetDb, id: AssetId) -> bool {
    db.check(Trigger::OnSave, None)
        .for_asset(id)
        .any(|result| result.rule == "deps.hard_cycle")
}

#[test]
fn open_and_commit_keep_the_cycle_index() {
    let scratch = Scratch::new("cycle_index");
    let root = scratch.0.clone();
    let ids: Vec<AssetId> = (0..4).map(|_| AssetId::new_v7()).collect();
    // a → b hard, b → c build, c → a hard: a cycle through declared references; d → a soft
    // and outside it.
    let refs = [
        vec![(ids[1], EdgeKind::Hard)],
        vec![(ids[2], EdgeKind::Build)],
        vec![(ids[0], EdgeKind::Hard)],
        vec![(ids[0], EdgeKind::Soft)],
    ];
    for (n, (id, refs)) in ids.iter().zip(&refs).enumerate() {
        let rel = format!("c/{n}.png");
        scratch.file(&rel, rel.as_bytes());
        let mut meta = MetaFile::new(*id, "texture", importer("png"));
        meta.references = refs
            .iter()
            .map(|(id, kind)| DeclaredRef {
                id: *id,
                kind: *kind,
            })
            .collect();
        let path = root.join(format!("{rel}.{META_EXTENSION}"));
        meta.write(&path).unwrap();
        age(&path, 1_000 + n as u64);
    }
    let cycle = vec![ids[0], ids[1], ids[2]];
    let mut sorted = cycle.clone();
    sorted.sort();
    let expect_cycle = |db: &AssetDb, what: &str| {
        assert_eq!(db.graph().cook_cycles(), [sorted.clone()], "{what}");
        assert_eq!(db.graph().cook_cycles(), db.graph().cycles(EdgeMask::COOK));
        for id in &cycle {
            assert!(on_hard_cycle(db, *id), "{what}");
        }
        assert!(!on_hard_cycle(db, ids[3]), "{what}");
    };

    let first = AssetDb::open(&root, DbSettings::default()).unwrap();
    assert!(!first.open_stats().cache_valid);
    expect_cycle(&first, "an open");
    expect_cycle(
        &AssetDb::open_read_only(&root, DbSettings::default()).unwrap(),
        "a read-only open",
    );
    let mut db = AssetDb::open(&root, DbSettings::default()).unwrap();
    assert_eq!(db.open_stats().cached, 4, "{:?}", db.open_stats());
    expect_cycle(&db, "a reopen from the cache");

    // A commit that breaks the cycle clears it, and its on-save check says so.
    let mut txn = db.write();
    txn.set_references(ids[2], &[]);
    let info = txn.commit().unwrap();
    assert!(db.graph().cook_cycles().is_empty());
    assert!(!db.graph().on_cook_cycle(ids[0]));
    let on_save = info.on_save.expect("on-save checks run");
    assert!(!on_save.results.iter().any(|r| r.rule == "deps.hard_cycle"));
    assert!(!on_hard_cycle(&db, ids[0]));
    // A commit that closes it again finds it.
    let mut txn = db.write();
    txn.set_references(
        ids[2],
        &[DeclaredRef {
            id: ids[0],
            kind: EdgeKind::Hard,
        }],
    );
    let info = txn.commit().unwrap();
    expect_cycle(&db, "a commit that closes it");
    assert!(info
        .on_save
        .expect("on-save checks run")
        .for_asset(ids[2])
        .any(|r| r.rule == "deps.hard_cycle"));
    // And a reopen agrees with the commits.
    expect_cycle(
        &AssetDb::open(&root, DbSettings::default()).unwrap(),
        "a reopen after the commits",
    );
}

/// A database opened before a sidecar for `path` arrived, and the sidecar's bytes.
fn arrived_after_open(dir: &Scratch, path: &str, meta: &MetaFile) -> (AssetDb, Vec<u8>) {
    dir.file(path, b"bytes");
    let db = AssetDb::open(&dir.0, DbSettings::default()).unwrap();
    let file = meta_path_for(&dir.0.join(path));
    meta.write(&file).unwrap();
    (db, std::fs::read(file).unwrap())
}

fn theirs() -> MetaFile {
    let mut meta = MetaFile::new(AssetId::new_v7(), types::TEXTURE, importer("png"));
    meta.tags = vec!["theirs".into()];
    meta.description = Some("their words".into());
    meta.provenance = vec![human(b"bytes")];
    meta
}

/// ADB-16: a `.meta` that arrived after the open keeps its id through every write that would
/// have made a new one.
#[test]
fn writes_adopt_a_sidecar_that_arrived_after_the_open() {
    let dir = Scratch::new("adopt");
    let on_disk = |path: &str| MetaFile::read(&meta_path_for(&dir.0.join(path))).unwrap();

    let meta = theirs();
    let (mut db, bytes) = arrived_after_open(&dir, "a.png", &meta);
    assert!(db.has_unread_sidecar("a.png") && !db.sidecar_is_current("a.png"));
    let id = db
        .ensure_source("a.png", types::FILE, importer("other"))
        .unwrap();
    assert_eq!(id, meta.id);
    assert!(!db.has_unread_sidecar("a.png") && db.sidecar_is_current("a.png"));
    let record = db.get(id).unwrap();
    assert_eq!(
        (record.type_id.as_str(), record.tags.len()),
        (types::TEXTURE, 1)
    );
    assert_eq!(
        std::fs::read(meta_path_for(&dir.0.join("a.png"))).unwrap(),
        bytes
    );

    // `record_write` appends to what was there.
    let meta = theirs();
    let (mut db, _) = arrived_after_open(&dir, "b.png", &meta);
    let asset = || NewAsset {
        path: "b.png".into(),
        type_id: types::FILE.into(),
        importer: importer("other"),
        ..NewAsset::default()
    };
    let origin = human(b"").origin;
    let known = db.record_write(
        asset(),
        ContentHash::of(b"bytes"),
        origin.clone(),
        "CC0-1.0",
    );
    assert_eq!(known, Ok((meta.id, false)));
    let new = db.record_write(asset(), ContentHash::of(b"more"), origin, "CC0-1.0");
    assert_eq!(new, Ok((meta.id, true)));
    assert_eq!(on_disk("b.png").id, meta.id);
    assert_eq!(on_disk("b.png").provenance.len(), 2);

    // `create` gives the sidecar's id and adds to it, replacing nothing it says.
    let meta = theirs();
    let (mut db, _) = arrived_after_open(&dir, "c.png", &meta);
    let mut txn = db.write();
    let id = txn.create(NewAsset {
        path: "c.png".into(),
        type_id: types::FILE.into(),
        importer: importer("other"),
        tags: vec!["ours".into()],
        description: Some("our words".into()),
        budget: Some("prop.small".into()),
        provenance: vec![human(b"bytes"), generated(b"more", "T-1")],
    });
    let info = txn.commit().unwrap();
    assert_eq!((id, info.changed), (meta.id, vec![meta.id]));
    let merged = on_disk("c.png");
    assert_eq!(merged.id, meta.id);
    assert_eq!(merged.type_id, types::TEXTURE);
    assert_eq!(merged.importer, meta.importer);
    assert_eq!(merged.tags, ["ours", "theirs"]);
    assert_eq!(merged.description, meta.description);
    assert_eq!(merged.budget.as_deref(), Some("prop.small"));
    assert_eq!(merged.provenance.len(), 2);
    assert_eq!(db.get(id).unwrap().provenance.entries, merged.provenance);
}

/// ADB-16: a `.meta` that does not parse is never written over, and the refusal names it.
#[test]
fn writes_refuse_a_sidecar_that_does_not_parse() {
    let dir = Scratch::new("unread");
    let conflict = b"<<<<<<< ours\n(id: 1)\n=======\n(id: 2)\n>>>>>>> theirs\n";
    dir.file("a.png", b"bytes");
    dir.file("a.png.meta", conflict);
    dir.file("free.png", b"bytes");
    let mut db = AssetDb::open(&dir.0, DbSettings::default()).unwrap();
    assert_eq!(db.problems().len(), 1);
    let asset = || NewAsset {
        path: "a.png".into(),
        ..NewAsset::default()
    };
    let refused = |err: AssetDbError| match err {
        AssetDbError::SidecarUnread { path, .. } => assert_eq!(path, "a.png.meta"),
        other => panic!("{other:?}"),
    };
    refused(
        db.ensure_source("a.png", types::TEXTURE, importer("png"))
            .unwrap_err(),
    );
    refused(
        db.record_write(
            asset(),
            ContentHash::of(b"bytes"),
            human(b"").origin,
            "CC0-1.0",
        )
        .unwrap_err(),
    );
    // The whole transaction is refused, with nothing of it written.
    let mut txn = db.write();
    txn.create(NewAsset {
        path: "free.png".into(),
        ..NewAsset::default()
    });
    txn.create(asset());
    refused(txn.commit().unwrap_err());
    assert!(!dir.0.join("free.png.meta").exists());
    // Nor does a move land on it.
    let free = db
        .ensure_source("free.png", types::TEXTURE, importer("png"))
        .unwrap();
    let mut txn = db.write();
    txn.move_to(free, "a.png");
    refused(txn.commit().unwrap_err());

    assert_eq!(std::fs::read(dir.0.join("a.png.meta")).unwrap(), conflict);
    assert_eq!(std::fs::read(dir.0.join("free.png")).unwrap(), b"bytes");
    assert_eq!(db.by_path("a.png"), None);
    assert_eq!(db.problems().len(), 1, "listed once: {:?}", db.problems());
}

/// ADB-16: a source in a folder no open enters keeps its id from one database to the next,
/// where each used to write a new one.
#[test]
fn a_sidecar_outside_the_scan_keeps_its_id() {
    let dir = Scratch::new("adopt_hidden");
    dir.file(".shared/a.bin", b"bytes");
    let ensure = || {
        let mut db = AssetDb::open(&dir.0, DbSettings::default()).unwrap();
        assert_eq!(db.by_path(".shared/a.bin"), None);
        db.ensure_source(".shared/a.bin", types::FILE, importer("file"))
            .unwrap()
    };
    assert_eq!(ensure(), ensure());
}

const CONFLICT: &[u8] = b"<<<<<<< ours\n(id: 1)\n=======\n(id: 2)\n>>>>>>> theirs\n";

/// A database that has made records for `paths`, in order.
fn with_sources(dir: &Scratch, paths: &[&str]) -> (AssetDb, Vec<AssetId>) {
    let mut db = AssetDb::open(&dir.0, DbSettings::default()).unwrap();
    let ids = paths
        .iter()
        .map(|path| {
            dir.file(path, b"bytes");
            db.ensure_source(path, types::TEXTURE, importer("png"))
                .unwrap()
        })
        .collect();
    (db, ids)
}

/// Edits the `.meta` of `path` as a person with a text editor would, and returns what it says.
fn edit_outside(dir: &Scratch, path: &str, edit: impl FnOnce(&mut MetaFile)) -> MetaFile {
    let file = meta_path_for(&dir.0.join(path));
    let mut meta = MetaFile::read(&file).unwrap();
    edit(&mut meta);
    meta.write(&file).unwrap();
    meta
}

fn with_usage(meta: &mut MetaFile, usage: &str) {
    let usage = SettingValue::Text(usage.into());
    meta.importer.settings.insert("usage".into(), usage);
}

/// ADB-17: a change to an asset goes on top of what its `.meta` says now, not of what it said
/// when the database read it.
#[test]
fn a_commit_keeps_what_was_edited_outside() {
    let dir = Scratch::new("edit_kept");
    let paths = ["a.png", "b.png", "c.png"];
    let (mut db, ids) = with_sources(&dir, &paths);
    let edit = |meta: &mut MetaFile| {
        meta.tags = vec!["outside".into()];
        meta.description = Some("by hand".into());
        with_usage(meta, "data");
        meta.references = vec![DeclaredRef {
            id: ids[1],
            kind: EdgeKind::Soft,
        }];
        meta.provenance.push(generated(b"bytes", "T-1"));
    };
    let on_disk = |path: &str| MetaFile::read(&meta_path_for(&dir.0.join(path))).unwrap();

    // One field each: the rest of the edit stays, in the file and in the record.
    let edited = edit_outside(&dir, "a.png", edit);
    let mut txn = db.write();
    txn.set_tags(ids[0], &["ours".to_string()]);
    txn.commit().unwrap();
    let expected = MetaFile {
        tags: vec!["ours".into()],
        ..edited
    };
    assert_eq!(on_disk("a.png"), expected);
    assert!(db.sidecar_is_current("a.png"));
    assert_eq!(db.dependencies(ids[0]), [ids[1]]);

    // An approval finds the entry the edit added, and `record_write` appends after it.
    edit_outside(&dir, "b.png", edit);
    let mut txn = db.write();
    txn.approve(ids[1], ContentHash::of(b"bytes"), UserId::new("u:bob"));
    txn.commit().unwrap();
    assert_eq!(on_disk("b.png").description.as_deref(), Some("by hand"));
    assert!(on_disk("b.png").provenance[0].approved_by.is_some());
    edit_outside(&dir, "b.png", |meta| meta.tags.push("again".into()));
    let asset = NewAsset {
        path: "b.png".into(),
        ..NewAsset::default()
    };
    let origin = human(b"").origin;
    let known = db.record_write(
        asset.clone(),
        ContentHash::of(b"bytes"),
        origin.clone(),
        "CC0-1.0",
    );
    assert_eq!(known, Ok((ids[1], false)));
    let new = db.record_write(asset, ContentHash::of(b"more"), origin, "CC0-1.0");
    assert_eq!(new, Ok((ids[1], true)));
    assert_eq!(on_disk("b.png").tags, ["again", "outside"]);
    assert_eq!(on_disk("b.png").provenance.len(), 2);

    // A move takes the edit along.
    let edited = edit_outside(&dir, "c.png", edit);
    let mut txn = db.write();
    txn.move_to(ids[2], "d.png");
    txn.commit().unwrap();
    assert_eq!(on_disk("d.png"), edited);
    // A `.meta` that is gone is written again.
    std::fs::remove_file(dir.0.join("d.png.meta")).unwrap();
    let mut txn = db.write();
    txn.set_budget(ids[2], Some("prop.small".into()));
    txn.commit().unwrap();
    assert_eq!(on_disk("d.png").id, ids[2]);
}

/// ADB-17: a `.meta` that stopped parsing, or that now names another asset, is not written over
/// or removed, and nothing else in the transaction is written.
#[test]
fn a_commit_refuses_a_sidecar_it_cannot_apply_to() {
    let dir = Scratch::new("edit_refused");
    let (mut db, ids) = with_sources(&dir, &["a.png", "b.png"]);
    let bytes = |path: &str| std::fs::read(meta_path_for(&dir.0.join(path))).unwrap();
    let refused = |err: AssetDbError| match err {
        AssetDbError::SidecarUnread { path, reason } => {
            assert_eq!(path, "a.png.meta");
            reason
        }
        other => panic!("{other:?}"),
    };
    let b = bytes("b.png");
    let tag_both = |db: &mut AssetDb| {
        let mut txn = db.write();
        txn.set_tags(ids[1], &["x".to_string()]);
        txn.set_tags(ids[0], &["x".to_string()]);
        txn.commit()
    };

    let good = bytes("a.png");
    dir.file("a.png.meta", CONFLICT);
    refused(tag_both(&mut db).unwrap_err());
    let mut txn = db.write();
    txn.delete(ids[0], DeletePolicy::Force);
    refused(txn.commit().unwrap_err());
    assert_eq!(bytes("a.png"), CONFLICT);
    assert_eq!(bytes("b.png"), b);
    assert!(db.get(ids[1]).unwrap().tags.is_empty());
    // Mended, the same change goes through.
    dir.file("a.png.meta", &good);
    tag_both(&mut db).unwrap();

    // Another asset's sidecar is there now: the refusal names it, and the database holds it.
    let new_id = AssetId::new_v7();
    edit_outside(&dir, "a.png", |meta| meta.id = new_id);
    let theirs = bytes("a.png");
    let reason = refused(tag_both(&mut db).unwrap_err());
    assert!(reason.contains(&new_id.to_string()), "{reason}");
    assert_eq!(bytes("a.png"), theirs);
    assert_eq!(db.by_path("a.png"), Some(new_id));
    assert!(db.get(ids[0]).is_none());
    assert_eq!(db.take_reimports(), [new_id]);
}

/// ADB-17: a sidecar that is a link is refused, and nothing it points at gets in.
#[cfg(unix)]
#[test]
fn an_edit_is_not_taken_in_through_a_link() {
    let dir = Scratch::new("edit_link");
    let (mut db, ids) = with_sources(&dir, &["a.png"]);
    let meta = dir.0.join("a.png.meta");
    edit_outside(&dir, "a.png", |meta| meta.tags = vec!["linked".into()]);
    std::fs::rename(&meta, dir.0.join("elsewhere")).unwrap();
    std::os::unix::fs::symlink(dir.0.join("elsewhere"), &meta).unwrap();
    let mut txn = db.write();
    txn.set_budget(ids[0], None);
    let err = txn.commit().unwrap_err();
    assert!(matches!(err, AssetDbError::WriteRefused { .. }), "{err:?}");
    assert!(db.get(ids[0]).unwrap().tags.is_empty());
}

/// ADB-17: only an outside edit of how a source is imported asks for another import, however it
/// reaches the database.
#[test]
fn only_outside_importer_edits_ask_for_a_reimport() {
    let dir = Scratch::new("reimport");
    let (mut db, ids) = with_sources(&dir, &["a.png", "b.png"]);
    let listed = ["a.png.meta".to_string()];
    let mut txn = db.write();
    txn.create(NewAsset {
        path: "new.png".into(),
        importer: importer("png"),
        tags: vec!["z".into(), "a".into(), "z".into()],
        ..NewAsset::default()
    });
    txn.set_tags(ids[0], &["ours".to_string()]);
    txn.commit().unwrap();
    assert!(db.sidecar_is_current("new.png"), "its tags are in order");
    edit_outside(&dir, "a.png", |meta| meta.tags.clear());
    db.refresh_paths(&listed);
    assert_eq!(db.take_reimports(), []);

    // By a refresh, by a commit that found the edit first, and by an adopt.
    edit_outside(&dir, "a.png", |meta| with_usage(meta, "data"));
    db.refresh_paths(&listed);
    assert_eq!(db.take_reimports(), [ids[0]]);
    assert_eq!(db.take_reimports(), []);
    edit_outside(&dir, "b.png", |meta| with_usage(meta, "data"));
    let mut txn = db.write();
    txn.set_tags(ids[1], &["ours".to_string()]);
    txn.commit().unwrap();
    assert_eq!(db.take_reimports(), [ids[1]]);
    edit_outside(&dir, "b.png", |meta| with_usage(meta, "normal"));
    assert!(db.adopt_sidecars(&["b.png".to_string()]).is_empty());
    assert_eq!(db.take_reimports(), [ids[1]]);

    // A conflict drops the record. Mended as it was, nothing is out of date; mended with other
    // settings, it is.
    let same = std::fs::read(dir.0.join("a.png.meta")).unwrap();
    for (usage, expected) in [("data", vec![]), ("normal", vec![ids[0]])] {
        dir.file("a.png.meta", CONFLICT);
        if usage == "data" {
            db.refresh_paths(&listed);
        } else {
            assert_eq!(db.adopt_sidecars(&["a.png".to_string()]).len(), 1);
        }
        assert_eq!(db.by_path("a.png"), None);
        dir.file("a.png.meta", &same);
        edit_outside(&dir, "a.png", |meta| with_usage(meta, usage));
        db.refresh_paths(&listed);
        assert_eq!(db.by_path("a.png"), Some(ids[0]));
        assert_eq!(db.take_reimports(), expected);
    }
}

/// ADB-18: a field the database does not know is refused by its name, wherever in the file it
/// is, and the file is left as it was: read past, it would be gone at the next write.
#[test]
fn a_sidecar_with_an_unknown_field_is_refused_by_its_name() {
    let dir = Scratch::new("unknown_field");
    let (mut db, ids) = with_sources(&dir, &["a.png"]);
    let mut txn = db.write();
    txn.set_references(
        ids[0],
        &[DeclaredRef {
            id: ids[0],
            kind: EdgeKind::Soft,
        }],
    );
    txn.append_provenance(ids[0], generated(b"bytes", "T-1"));
    txn.commit().unwrap();
    let file = dir.0.join("a.png.meta");
    let good = std::fs::read_to_string(&file).unwrap();
    // One in each part: the file, its importer, a reference, a provenance entry and its origin.
    for (field, before) in [
        ("tagz", "tags:"),
        ("verzion", "version:"),
        ("knd", "kind:"),
        ("licens", "licence:"),
        ("bakend", "backend:"),
    ] {
        let text = good.replacen(before, &format!("{field}: \"x\", {before}"), 1);
        assert_ne!(text, good, "{before}");
        dir.file("a.png.meta", text.as_bytes());
        let mut txn = db.write();
        txn.set_tags(ids[0], &["ours".to_string()]);
        let err = txn.commit().unwrap_err();
        assert!(matches!(err, AssetDbError::SidecarUnread { .. }), "{err:?}");
        assert!(err.to_string().contains(&format!("`{field}`")), "{err}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        // An open says so too, and makes no record.
        let opened = AssetDb::open(&dir.0, DbSettings::default()).unwrap();
        assert_eq!(opened.by_path("a.png"), None);
        let problems = opened.problems();
        assert!(problems.iter().any(|p| p.contains(field)), "{problems:?}");
    }
    // An importer's settings are its own: any name is kept.
    dir.file("a.png.meta", good.as_bytes());
    edit_outside(&dir, "a.png", |meta| {
        let value = SettingValue::Bool(true);
        meta.importer.settings.insert("anything".into(), value);
    });
    let mut txn = db.write();
    txn.set_tags(ids[0], &["ours".to_string()]);
    txn.commit().unwrap();
    let kept = MetaFile::read(&file).unwrap();
    assert!(kept.importer.settings.contains_key("anything"));
    // A newer format is refused as that, not for the fields it has.
    let newer =
        good.replacen("format: 1", "format: 2", 1)
            .replacen("tags:", "groups: [], tags:", 1);
    let err = MetaFile::parse(&newer, "a.meta").unwrap_err().to_string();
    assert!(err.contains("format 2 is newer"), "{err}");
}

/// The files of `dir`, with what is in them.
fn files(dir: &Scratch) -> BTreeMap<std::path::PathBuf, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![dir.0.clone()];
    while let Some(at) = stack.pop() {
        for entry in std::fs::read_dir(at).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                out.insert(path.clone(), Vec::new());
                stack.push(path);
            } else {
                let bytes = std::fs::read(&path).unwrap();
                out.insert(path, bytes);
            }
        }
    }
    out
}

/// ADB-18: an edit made while a commit writes its files is found before anything is replaced,
/// and the commit starts over with it.
#[test]
fn an_edit_during_a_commit_is_kept() {
    let dir = Scratch::new("edit_during");
    let (mut db, ids) = with_sources(&dir, &["a.png", "b.png", "c.png"]);
    let mut txn = db.write();
    txn.set_tags(ids[0], &["ours".to_string()]);
    txn.move_to(ids[1], "far/away/b.png");
    txn.delete(ids[2], DeletePolicy::Force);
    let mut tries = 0;
    let info = txn
        .commit_with(&mut || {
            tries += 1;
            if tries == 1 {
                for path in ["a.png", "b.png"] {
                    edit_outside(&dir, path, |meta| meta.description = Some("late".into()));
                }
            }
        })
        .unwrap();
    assert_eq!((tries, info.metas_written), (2, 2));
    let a = MetaFile::read(&dir.0.join("a.png.meta")).unwrap();
    assert_eq!(
        (a.tags, a.description),
        (vec!["ours".into()], Some("late".into()))
    );
    let b = MetaFile::read(&dir.0.join("far/away/b.png.meta")).unwrap();
    assert_eq!(b.description.as_deref(), Some("late"));
    let there = files(&dir);
    assert!(!there.contains_key(&dir.0.join("b.png.meta")));
    assert!(!there.contains_key(&dir.0.join("c.png.meta")));
    assert!(there
        .keys()
        .all(|path| !path.to_string_lossy().contains(".tmp")));
    assert!(db.sidecar_is_current("a.png") && db.sidecar_is_current("far/away/b.png"));
}

/// ADB-18: an asset may pass through a folder that nothing else is in and that is not where it
/// ends up, by a second move or by a delete, and no other asset in the commit loses its sidecar.
#[test]
fn a_move_through_a_new_folder_commits() {
    let dir = Scratch::new("move_through");
    let (mut db, ids) = with_sources(&dir, &["a.png", "b.png", "c.png"]);
    let mut txn = db.write();
    txn.move_to(ids[0], "one/a.png");
    txn.move_to(ids[1], "x/b.png");
    txn.move_to(ids[1], "y/c.png");
    txn.move_to(ids[2], "gone/c.png");
    txn.delete(ids[2], DeletePolicy::Force);
    assert_eq!(txn.commit().unwrap().metas_written, 2);
    let mut there: Vec<_> = files(&dir).into_keys().collect();
    there.retain(|path| path.is_file() && !path.ends_with("index.bin"));
    let want = [
        "gone/c.png",
        "one/a.png",
        "one/a.png.meta",
        "y/c.png",
        "y/c.png.meta",
    ];
    assert_eq!(there, want.map(|path| dir.0.join(path)));
    assert_eq!(db.by_path("one/a.png"), Some(ids[0]));
    assert_eq!(db.by_path("y/c.png"), Some(ids[1]));
    // The place in between is a redirect, like any path an asset has left.
    assert_eq!(db.by_path("x/b.png"), Some(ids[1]));
}

/// ADB-18: what comes during a commit and cannot be taken in refuses it, with no file changed,
/// no temporary file left and no folder made; and so does a file that never keeps still.
#[test]
fn a_commit_refused_during_its_writes_leaves_nothing_behind() {
    let dir = Scratch::new("refused_during");
    let (mut db, ids) = with_sources(&dir, &["a.png", "b.png"]);
    let change = |db: &mut AssetDb, during: &mut dyn FnMut()| {
        let mut txn = db.write();
        txn.set_tags(ids[0], &["ours".to_string()]);
        txn.move_to(ids[1], "far/away/b.png");
        txn.commit_with(during)
    };
    let good = std::fs::read(dir.0.join("a.png.meta")).unwrap();
    let mut before = files(&dir);
    let err = change(&mut db, &mut || dir.file("a.png.meta", CONFLICT)).unwrap_err();
    assert!(matches!(err, AssetDbError::SidecarUnread { .. }), "{err:?}");
    before.insert(dir.0.join("a.png.meta"), CONFLICT.to_vec());
    assert_eq!(files(&dir), before);
    dir.file("a.png.meta", &good);

    // Edited again on every try.
    let mut tries = 0;
    let err = change(&mut db, &mut || {
        tries += 1;
        let tag = format!("edit {tries}");
        edit_outside(&dir, "a.png", |meta| meta.tags = vec![tag]);
    })
    .unwrap_err();
    assert!(
        err.to_string().contains("edited during each of 4 tries"),
        "{err}"
    );
    assert_eq!(tries, 4);
    let a = MetaFile::read(&dir.0.join("a.png.meta")).unwrap();
    assert_eq!(a.tags, ["edit 4"]);
    assert!(!dir.0.join("far").exists());
    assert_eq!(files(&dir).len(), before.len());
    assert_eq!(db.by_path("b.png"), Some(ids[1]));

    // A sidecar that arrives where one is about to be made is not written over.
    let theirs = std::fs::read(dir.0.join("b.png.meta")).unwrap();
    dir.file("new.png", b"new");
    let mut txn = db.write();
    txn.create(NewAsset {
        path: "new.png".into(),
        importer: importer("png"),
        ..NewAsset::default()
    });
    let err = txn
        .commit_with(&mut || dir.file("new.png.meta", &theirs))
        .unwrap_err();
    assert!(matches!(err, AssetDbError::SidecarUnread { .. }), "{err:?}");
    assert_eq!(std::fs::read(dir.0.join("new.png.meta")).unwrap(), theirs);
    // Left alone, the first change goes through.
    change(&mut db, &mut || {}).unwrap();
    assert_eq!(db.by_path("far/away/b.png"), Some(ids[1]));
}
